pub mod events;
pub mod state;
pub mod backend;
pub mod voice;
pub mod logic;
pub mod ui;

use crate::backend::approval_gate::ApprovalGate;
use crate::backend::click_through::ClickThroughManager;
use crate::backend::clipboard::ClipboardWatcher;
use crate::backend::drop_target;
use crate::backend::notif::NotificationWatcher;
use crate::backend::ocr::WinRtOcr;
use crate::backend::pipe_server::PipeServerManager;
use crate::backend::privacy;
use crate::backend::screenshot::ScreenshotWatcher;
use crate::backend::smtc::{self, SmtcWatcher};
use crate::backend::store::StoreManager;
use crate::backend::system;
use crate::backend::win;
use crate::backend::window_watcher::WindowWatcher;
use crate::backend::{AskRunController, BackendServices};
use crate::events::{PrivacySnapshot, UiEvent, UiSender};
use crate::voice::{hotkey::HotkeyBindings, VoiceManager};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Ole::{IDropTarget, OleInitialize, OleUninitialize};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, ShowWindow, SW_SHOWNOACTIVATE};

struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn try_acquire_single_instance(mutex_name: &str) -> Option<SingleInstanceGuard> {
    let wide: Vec<u16> = mutex_name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let Ok(handle) = CreateMutexW(None, false, PCWSTR(wide.as_ptr())) else {
            return None;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard(handle))
    }
}

fn signal_existing_instance() {
    let class_w: Vec<u16> = "SelaBarOverlayWnd\0".encode_utf16().collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) {
            if !hwnd.0.is_null() {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = PostMessageW(Some(hwnd), crate::events::WM_APP_REVEAL, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--uninstall") || a.eq_ignore_ascii_case("/uninstall"))
    {
        let quiet = args
            .iter()
            .any(|a| a.eq_ignore_ascii_case("--quiet") || a.eq_ignore_ascii_case("/S"));
        let _ = crate::backend::installer::run_uninstaller(quiet);
        return;
    }

    let Some(_single_instance_guard) =
        try_acquire_single_instance("Local\\SelaBar_SingleInstance_Mutex_v1")
    else {
        signal_existing_instance();
        crate::backend::logfile::append(
            "[startup] duplicate instance detected; signaling existing SelaBar and exiting",
        );
        return;
    };

    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        crate::backend::logfile::append(&format!("[panic] at {}: {}", loc, msg));
    }));

    unsafe {
        let _ = OleInitialize(None);
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to initialize Tokio runtime");

    let (ui, rx) = UiSender::pair();
    let store = StoreManager::new();
    let click_through = ClickThroughManager::new();
    let pipe = PipeServerManager::new();
    let window_watcher = WindowWatcher::new();
    let approval = ApprovalGate::new();
    let ask_ctrl = Arc::new(AskRunController::new());
    let convo_ctrl = Arc::new(AskRunController::new());
    let ocr = WinRtOcr::new().ok().map(Arc::new);
    let voice = Arc::new(VoiceManager::new());
    let bridge = Arc::new(crate::backend::bridge_server::BridgeServerController::new());
    let phone_share = Arc::new(crate::backend::phone_share::PhoneShareController::new());
    let screen_ring = Arc::new(crate::backend::screen_ring::ScreenRingService::new());
    let dexter = Arc::new(crate::backend::dexter::DexterManager::new());
    let guide_overlay = Arc::new(crate::ui::guide_overlay::GuideOverlayController::new());
    let realtime_live = Arc::new(crate::voice::realtime_live::RealtimeLiveController::new());

    let svc = BackendServices {
        store: store.clone(),
        click_through: click_through.clone(),
        pipe: pipe.clone(),
        window_watcher: window_watcher.clone(),
        approval: approval.clone(),
        ask_ctrl,
        convo_ctrl,
        ocr,
        voice: Arc::clone(&voice),
        rt: rt.handle().clone(),
        ui: ui.clone(),
        bridge: Arc::clone(&bridge),
        phone_share: Arc::clone(&phone_share),
        screen_ring,
        dexter,
        guide_overlay,
        realtime_live,
    };

    // Start background OS watchers and hotkey daemon
    let initial_hotkeys = HotkeyBindings::from_settings(&svc.store.get_settings());
    svc.voice.hotkeys.start_listener(svc.ui.clone(), initial_hotkeys);
    svc.pipe.start(&svc.rt, svc.ui.clone());
    svc.bridge.sync(&svc);
    NotificationWatcher::new().start(svc.ui.clone());
    ScreenshotWatcher::new().start(svc.ui.clone());
    ClipboardWatcher::new().start(svc.ui.clone());
    SmtcWatcher::new().start(svc.ui.clone());
    let initial_start_on_boot = svc.store.get_settings().start_on_boot;
    std::thread::spawn(move || {
        system::ensure_app_registration();
        if let Err(e) = system::set_start_on_boot(initial_start_on_boot) {
            crate::backend::logfile::append(&format!(
                "[startup] sync start_on_boot={} gagal: {}",
                initial_start_on_boot, e
            ));
        }
        match crate::backend::agent_hooks::upgrade_installed_agent_hooks() {
            Ok(report) => {
                if !report.upgraded.is_empty() {
                    crate::backend::logfile::append(&format!(
                        "[startup] auto-upgraded active agent hooks: {:?}",
                        report.upgraded
                    ));
                }
                if !report.failed.is_empty() {
                    crate::backend::logfile::append(&format!(
                        "[startup] auto-upgrade agent hooks gagal sebagian: {:?}",
                        report.failed
                    ));
                }
            }
            Err(e) => {
                crate::backend::logfile::append(&format!(
                    "[startup] auto-upgrade agent hooks gagal: {}",
                    e
                ));
            }
        }
    });

    // Initial async hydration (active SMTC track)
    {
        let u = svc.ui.clone();
        std::thread::spawn(move || {
            let info = smtc::get_current_session_info();
            u.send(UiEvent::SmtcNowPlaying(info));
        });
    }

    // 2s live usage + 15s battery status + 4s connectivity poller
    {
        let u = svc.ui.clone();
        std::thread::spawn(move || {
            let mut ticks = 0u64;
            let mut last_connected: Option<bool> = None;
            let mut offline_hits = 0u32;
            let mut online_hits = 0u32;
            loop {
                u.send(UiEvent::LiveUsageUpdated(system::get_live_usage()));
                if ticks % 7 == 0 {
                    u.send(UiEvent::BatteryUpdated(win::battery_state()));
                }
                if ticks % 2 == 0 {
                    if let Some(connected) = system::internet_connected() {
                        // Debounce: two consecutive readings before reporting a
                        // transition, so a roaming blip does not flash a popup.
                        if connected {
                            online_hits += 1;
                            offline_hits = 0;
                        } else {
                            offline_hits += 1;
                            online_hits = 0;
                        }
                        let stable = if connected { online_hits >= 2 } else { offline_hits >= 2 };
                        if stable && last_connected != Some(connected) {
                            last_connected = Some(connected);
                            u.send(UiEvent::NetworkChanged { connected });
                        }
                    }
                }
                ticks = ticks.wrapping_add(1);
                std::thread::sleep(Duration::from_millis(2500));
            }
        });
    }

    // 1.1s Windows real-time privacy (CoreAudio + MediaFoundation + throttled ConsentStore) & VoIP call poller
    {
        let u = svc.ui.clone();
        std::thread::spawn(move || {
            let mut last = PrivacySnapshot::default();
            let mut last_call_key = String::new();
            let mut last_call_at = std::time::Instant::now() - Duration::from_secs(60);
            let mut call_tracker = system::VoipCallTracker::new();
            loop {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if let Some(snap) = privacy::poll_changed(&mut last) {
                        u.send(UiEvent::PrivacyChanged(snap));
                    }
                    if let Some(call_payload) = system::poll_voip_call_window() {
                        let key = format!("{}|{}", call_payload.app, call_payload.title);
                        call_tracker.observe(Some(&key));
                        if key != last_call_key
                            || last_call_at.elapsed() >= Duration::from_secs(12)
                        {
                            last_call_key = key;
                            last_call_at = std::time::Instant::now();
                            u.send(UiEvent::IncomingCallDetected(call_payload));
                        }
                    } else {
                        // The ringing title disappears on answer/decline/hangup;
                        // N consecutive empty polls mean the call is over even if
                        // the mic ConsentStore entry stays stale.
                        if call_tracker.observe(None) {
                            u.send(UiEvent::IncomingCallDismissed);
                        }
                        last_call_key.clear();
                    }
                }));
                std::thread::sleep(Duration::from_millis(1100));
            }
        });
    }

    // Startup + 20-second native AI CLI usage poller (Claude Code, Codex CLI, Gemini / Antigravity CLI)
    {
        let u = svc.ui.clone();
        let st = svc.store.clone();
        svc.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            loop {
                let s = st.get_settings();
                let items = crate::backend::ai_usage::collect_ai_usage_for_settings(
                    s.show_ai_usage,
                    &s.hidden_limits,
                )
                .await;
                u.send(UiEvent::AiLimitsUpdated(items));
                tokio::time::sleep(Duration::from_secs(20)).await;
            }
        });
    }

    if let Some(note) = svc.store.take_recovery_note() {
        svc.ui.send(UiEvent::NotifArrived(crate::backend::notif::internal_notice(
            "Data SelaBar dipulihkan",
            &note,
            crate::backend::notif::LINK_BACKUP,
        )));
    }

    // Startup + 1-minute background Google Calendar 2-way sync poller
    {
        let u = svc.ui.clone();
        let st = svc.store.clone();
        svc.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(4)).await;
            let mut delay = 60;
            loop {
                let s = st.get_settings();
                let mut ok = true;
                if s.gcal_enabled
                    && !s.gcal_needs_login
                    && !st.read_gcal_refresh_token(None).is_empty()
                {
                    ok = crate::backend::gcal::sync_events(&st, &u).await.is_ok();
                }
                delay = crate::backend::gcal::next_sync_delay_secs(delay, ok);
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
        });
    }

    // Startup + 20-minute background Weather poller for Companion card
    {
        let u = svc.ui.clone();
        let st = svc.store.clone();
        svc.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            loop {
                let s = st.get_settings();
                if s.show_weather {
                    let snap = match crate::backend::web::fetch_weather_snapshot(
                        &s.weather_location,
                        s.is_id(),
                    )
                    .await
                    {
                        Ok(w) => w,
                        Err(err) => crate::events::WeatherSnapshot {
                            city: s.weather_location.clone(),
                            error: err,
                            auto_detected: s.weather_location.trim().is_empty(),
                            ..Default::default()
                        },
                    };
                    u.send(UiEvent::WeatherUpdated(snap));
                }
                tokio::time::sleep(Duration::from_secs(20 * 60)).await;
            }
        });
    }

    // Startup + 6-hourly background GitHub release update check
    {
        let u = svc.ui.clone();
        svc.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(15)).await;
            loop {
                let outcome = crate::backend::updater::check_latest_release().await;
                u.send(UiEvent::UpdateCheckDone {
                    manual: false,
                    outcome,
                });
                tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
            }
        });
    }

    let app = ui::NotchApp::new(svc.clone());
    let drop_target_holder: Rc<RefCell<Option<IDropTarget>>> = Rc::new(RefCell::new(None));
    let dt_ref = Rc::clone(&drop_target_holder);
    let ui_ready = svc.ui.clone();
    let ct_ready = svc.click_through.clone();
    let ww_ready = svc.window_watcher.clone();
    let st_ready = svc.store.clone();
    let hk = svc.voice.hotkeys.clone();

    let res = ui::window::run_window(
        app,
        rx,
        svc.ui.clone(),
        svc.click_through.clone(),
        hk,
        svc.store.clone(),
        move |hwnd| {
            *dt_ref.borrow_mut() =
                drop_target::register_drop_target(hwnd, ui_ready.clone(), ct_ready.clone());
            ct_ready.start_polling(hwnd, ui_ready.clone());
            ww_ready.start_polling(hwnd, st_ready, ui_ready);

            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(250));
                if !hwnd.is_valid() {
                    break;
                }
                unsafe {
                    let raw = windows::Win32::Foundation::HWND(hwnd.0 as *mut _);
                    let _ = PostMessageW(
                        Some(raw),
                        crate::events::WM_APP_SYNC_ZORDER,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
        },
    );

    if let Err(e) = res {
        crate::backend::logfile::append(&format!("[main] window exited with error: {}", e));
    }

    svc.pipe.deny_all();
    svc.approval.deny_all();
    svc.phone_share.stop(&svc.ui);
    drop(drop_target_holder);
    unsafe {
        OleUninitialize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_mutex_blocks_second_acquire_while_held() {
        let name = format!("Local\\SelaBar_TestMutex_{}", std::process::id());
        let first = try_acquire_single_instance(&name);
        assert!(first.is_some());
        let second = try_acquire_single_instance(&name);
        assert!(second.is_none());
        drop(first);
        let third = try_acquire_single_instance(&name);
        assert!(third.is_some());
    }
}
