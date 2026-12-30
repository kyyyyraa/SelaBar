pub mod closed_strip;
pub mod companion;
pub mod d2d;
pub mod guide_overlay;
pub mod icons;
pub mod liquid_glass;
pub mod particles;
pub mod popups;
pub mod settings_window;
pub mod tabs;
pub mod top_bar;
pub mod tutorial;
#[cfg(test)]
mod tutorial_preview;
pub mod widgets;
pub mod window;

use crate::backend::{approval_gate, display, lrc, system, BackendServices};
use crate::events::{
    AiLimitItem, ApprovalRequest, BatteryState, LiveUsage, PhoneShareSnapshot, PrivacySnapshot,
    PttAbortReason, PttMode, SmtcSessionInfo, UiEvent, WeatherSnapshot,
};
use chrono::Timelike as _;
use std::collections::{HashMap, HashSet, VecDeque};
use crate::logic::executor;
use crate::logic::lyrics::LyricsState;
use crate::state::{
    now_unix_ms, CalendarEvent, ChatSession, ClipboardEntry, ConvoEntry, FileHit, FocusLogEntry,
    InterruptedCheckpoint, NotifEntry, ReminderItem, Settings, TodoItem,
};
use closed_strip::{
    draw_closed_strip, draw_focus_satellite, target_closed_width, ClosedStripState, HardwareMoment,
};
use companion::{CompanionRenderer, CompanionState};
use d2d::{Color, D2dEngine, Rect};
use particles::ParticleBuffers;
use popups::{draw_popup, popup_target_size, PopupState, PopupUiState};
use serde_json::{Map, Value};
use tabs::calendar::{draw_calendar, CalendarTabState};
use tabs::conversation::{draw_conversation, ConvoTabState};
use tabs::files::{draw_files, FilesSubTab, FilesTabState};
use tabs::home::{
    draw_desk, draw_desk_time_picker, draw_glance, target_desk_size, target_glance_size,
    HomeTabState,
};
use tabs::music::{
    draw_music, draw_music_expanded_backdrop, target_music_size, MusicTabState,
};
use tabs::notifs::{draw_notifs, NotifsTabState};
use tabs::settings::{draw_settings, SettingsSection, SettingsTabState};
use tabs::teleprompter::{
    draw_teleprompter, draw_teleprompter_bottom_pill, target_teleprompter_size, TeleprompterState,
};
use top_bar::{draw_island_bottom_bar, draw_top_bar, ActiveTab};
use widgets::{draw_tooltip, HitRegistry, UiInput};
use window::{FrameDirectives, UiApp};

#[derive(Debug, Clone, Copy)]
struct Spring {
    pos: f32,
    vel: f32,
}

impl Spring {
    fn new(v: f32) -> Self {
        Self { pos: v, vel: 0.0 }
    }

    /// Critically damped responsive spring (`stiffness=440, damping=40`) sub-stepped cleanly.
    fn step(&mut self, target: f32, dt: f32) -> bool {
        let mut rem = dt.clamp(0.001, 0.05);
        while rem > 0.0 {
            let h = rem.min(0.004);
            let accel = 440.0 * (target - self.pos) - 40.0 * self.vel;
            self.vel += accel * h;
            self.pos += self.vel * h;
            rem -= h;
        }
        if (target - self.pos).abs() < 0.35 && self.vel.abs() < 1.5 {
            self.pos = target;
            self.vel = 0.0;
            false
        } else {
            true
        }
    }

    /// Normalized `[0..1]` liquid spring with configurable elasticity & tight settle threshold.
    fn step_unit(&mut self, target: f32, dt: f32, stiffness: f32, damping: f32) -> bool {
        let mut rem = dt.clamp(0.001, 0.05);
        while rem > 0.0 {
            let h = rem.min(0.004);
            let accel = stiffness * (target - self.pos) - damping * self.vel;
            self.vel += accel * h;
            self.pos += self.vel * h;
            rem -= h;
        }
        if (target - self.pos).abs() < 0.004 && self.vel.abs() < 0.03 {
            self.pos = target;
            self.vel = 0.0;
            false
        } else {
            true
        }
    }
}

pub struct NotchApp {
    svc: BackendServices,

    // Store slices
    settings: Settings,
    todos: Vec<TodoItem>,
    reminders: Vec<ReminderItem>,
    calendar_events: Vec<CalendarEvent>,
    clips: Vec<ClipboardEntry>,
    pins: Vec<String>,
    shelf: Vec<String>,
    search_hits: Vec<FileHit>,
    chat_sessions: Vec<ChatSession>,
    active_session_id: String,
    convo: Vec<ConvoEntry>,
    notifs: Vec<NotifEntry>,
    focus_log: Vec<FocusLogEntry>,
    custom_photo: String,

    // Live desktop telemetry
    media: Option<SmtcSessionInfo>,
    lyrics: LyricsState,
    privacy: PrivacySnapshot,
    battery: BatteryState,
    live_usage: LiveUsage,
    ai_limits: Vec<AiLimitItem>,
    weather: Option<WeatherSnapshot>,
    weather_cache: HashMap<String, WeatherSnapshot>,
    phone_share: PhoneShareSnapshot,
    update_available: Option<crate::backend::updater::UpdateReleaseInfo>,
    last_notified_update_version: String,
    hotkey_failures: Vec<String>,
    convo_thinking: bool,
    convo_live_cmd: String,
    convo_live_running: bool,
    convo_live_ok: Option<bool>,
    voice_live: bool,
    voice_rms: [f32; 5],
    files_drag_over: bool,
    tucked: bool,
    hardware_moment: Option<HardwareMoment>,
    last_meeting_clip: String,
    alerted_cal_agent: HashSet<String>,

    // Shell navigation & interaction state
    active_tab: ActiveTab,
    tb_indicator_x: f32,
    island_bar_reveal: f32,
    island_dock_open: bool,
    swipe_accum_x: f32,
    swipe_cooldown_until_ms: u64,
    swipe_dots_until_ms: u64,
    tab_fade_start_ms: u64,
    tab_switch_dir: f32,
    prev_rendered_tab: Option<ActiveTab>,
    is_open: bool,
    pinned: bool,
    prev_open_before_approval: Option<(bool, ActiveTab)>,
    pending_approvals: VecDeque<(ApprovalRequest, u64)>,
    popup: PopupState,
    close_after_ms: Option<u64>,
    pointer_x: f32,
    pointer_y: f32,
    music_glow_alpha: f32,
    last_capture_at_ms: i64,
    suppress_clip_image_until_ms: u64,
    idle_since_ms: Option<u64>,
    idle_trimmed: bool,
    pending_cache_trim: bool,
    last_clock_minute: i64,
    last_sec_wall_ms: u64,
    last_now_ms: u64,
    last_interaction_ms: u64,
    wake_until_ms: u64,

    // Focus Pomodoro
    focus_running: bool,
    focus_remaining_sec: u32,
    focus_total_sec: u32,

    // Spring geometry
    sp_w: Spring,
    sp_h: Spring,
    sp_y: Spring,
    sp_br: Spring,
    sp_ear: Spring,
    sp_focus_sat_vis: Spring,
    sp_focus_sat_hover: Spring,
    focus_sat_hovered: bool,

    // Renderers & per-tab states
    hits: HitRegistry,
    settings_hits: HitRegistry,
    pending_open_settings: bool,
    settings_window_open: bool,
    comp_renderer: CompanionRenderer,
    comp_state: CompanionState,
    liquid_glass: liquid_glass::LiquidGlassEngine,
    particles: ParticleBuffers,
    home_state: HomeTabState,
    files_state: FilesTabState,
    music_state: MusicTabState,
    cal_state: CalendarTabState,
    convo_state: ConvoTabState,
    teleprompter_state: TeleprompterState,
    notifs_state: NotifsTabState,
    settings_state: SettingsTabState,
    tutorial_state: tutorial::TutorialState,
    tutorial_auto_checked: bool,
    popup_state: PopupUiState,
}

impl NotchApp {
    pub fn new(svc: BackendServices) -> Self {
        let mut settings = svc.store.get_settings();
        if let Some(b) = svc.store.get("lyricsOnClosed").as_bool() {
            settings.lyrics_on_closed = b;
        }
        let todos = serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
        let reminders = serde_json::from_value(svc.store.get("reminders")).unwrap_or_default();
        let calendar_events =
            serde_json::from_value(svc.store.get("calendarEvents")).unwrap_or_default();
        let clips = serde_json::from_value(svc.store.get("clipboardHistory")).unwrap_or_default();
        let pins = serde_json::from_value(svc.store.get("pins")).unwrap_or_default();
        let shelf = serde_json::from_value(svc.store.get("shelf")).unwrap_or_default();
        let search_hits =
            serde_json::from_value(svc.store.get("dnSearchResults")).unwrap_or_default();
        let chat_sessions = crate::logic::router::sessions_load(&svc.store);
        let active_session_id = crate::logic::router::active_session_id(&svc.store);
        let convo =
            crate::logic::router::convo_load_for_session(&svc.store, Some(&active_session_id));
        let notifs = serde_json::from_value(svc.store.get("dnNotifList")).unwrap_or_default();
        let focus_log = serde_json::from_value(svc.store.get("focusLog")).unwrap_or_default();
        let custom_photo = svc
            .store
            .get("photo")
            .as_str()
            .unwrap_or("")
            .to_string();

        let mut lyrics = LyricsState::default();
        lyrics.load_offsets_from_store(&svc.store);
        let focus_total = (settings.focus_minutes.max(1) as u32) * 60;
        display::set_notch_ui_scale(settings.notch_scale());
        if !settings.local_tts_dir.trim().is_empty() {
            crate::voice::local_tts::set_custom_tts_dir(&settings.local_tts_dir);
        }
        svc.voice.set_voice_preference(&settings.tts_voice);
        svc.voice.set_noise_suppression(&settings.mic_noise_suppression);

        // Silently warm up local Dexter-1 0.8B CUDA server (or finish missing runtime setup) on boot
        if settings.dexter_enabled && settings.dexter_auto_start {
            let dex_boot = std::sync::Arc::clone(&svc.dexter);
            let url_boot = settings.dexter_server_url.clone();
            let key_boot = svc.store.read_dexter_api_key(None);
            let ui_boot = svc.ui.clone();
            let rt_boot = svc.rt.clone();
            svc.rt.spawn_blocking(move || {
                if dex_boot.is_model_installed() && dex_boot.is_runtime_installed() {
                    let port = crate::backend::dexter::parse_dexter_port(&url_boot);
                    let notify = Some((ui_boot.clone(), url_boot.clone(), key_boot.clone()));
                    let _ = dex_boot.ensure_local_server_running_with_ui(port, notify);
                    let snap = dex_boot.snapshot_status(&url_boot, &key_boot);
                    ui_boot.send(UiEvent::DexterStatusUpdated(snap));
                } else if dex_boot.is_model_installed() && !dex_boot.is_runtime_installed() {
                    crate::backend::logfile::append(
                        "[dexter] Model sudah terunduh tetapi runtime server belum ada; menyiapkan runtime otomatis di latar belakang...",
                    );
                    dex_boot.start_download(ui_boot, &rt_boot);
                }
            });
        }

        let init_island = settings.is_island();
        Self {
            svc,
            settings,
            todos,
            reminders,
            calendar_events,
            clips,
            pins,
            shelf,
            search_hits,
            chat_sessions,
            active_session_id,
            convo,
            notifs,
            focus_log,
            custom_photo,
            media: None,
            lyrics,
            privacy: PrivacySnapshot::default(),
            battery: BatteryState::default(),
            live_usage: LiveUsage::default(),
            ai_limits: Vec::new(),
            weather: None,
            weather_cache: HashMap::new(),
            phone_share: PhoneShareSnapshot::default(),
            update_available: None,
            last_notified_update_version: String::new(),
            hotkey_failures: Vec::new(),
            convo_thinking: false,
            convo_live_cmd: String::new(),
            convo_live_running: false,
            convo_live_ok: None,
            voice_live: false,
            voice_rms: [0.0; 5],
            files_drag_over: false,
            tucked: false,
            hardware_moment: None,
            last_meeting_clip: String::new(),
            alerted_cal_agent: HashSet::new(),
            active_tab: ActiveTab::Glance,
            tb_indicator_x: 0.0,
            island_bar_reveal: 0.0,
            island_dock_open: false,
            swipe_accum_x: 0.0,
            swipe_cooldown_until_ms: 0,
            swipe_dots_until_ms: 0,
            tab_fade_start_ms: 0,
            tab_switch_dir: 1.0,
            prev_rendered_tab: None,
            is_open: false,
            pinned: false,
            prev_open_before_approval: None,
            pending_approvals: VecDeque::new(),
            popup: PopupState::Welcome {
                started_at_ms: 0,
                expires_at_ms: 3_600,
            },
            close_after_ms: None,
            pointer_x: -1000.0,
            pointer_y: -1000.0,
            music_glow_alpha: 0.0,
            last_capture_at_ms: 0,
            suppress_clip_image_until_ms: 0,
            idle_since_ms: None,
            idle_trimmed: false,
            pending_cache_trim: false,
            last_clock_minute: -1,
            last_sec_wall_ms: 0,
            last_now_ms: 0,
            last_interaction_ms: 0,
            wake_until_ms: 0,
            focus_running: false,
            focus_remaining_sec: focus_total,
            focus_total_sec: focus_total,
            sp_w: Spring::new(if init_island { 172.0 } else { 240.0 }),
            sp_h: Spring::new(30.0),
            sp_y: Spring::new(if init_island { 10.0 } else { 0.0 }),
            sp_br: Spring::new(if init_island { 15.0 } else { 14.0 }),
            sp_ear: Spring::new(if init_island { 0.0 } else { 8.0 }),
            sp_focus_sat_vis: Spring::new(0.0),
            sp_focus_sat_hover: Spring::new(0.0),
            focus_sat_hovered: false,
            hits: HitRegistry::new(),
            settings_hits: HitRegistry::new(),
            pending_open_settings: false,
            settings_window_open: false,
            comp_renderer: CompanionRenderer::new(),
            comp_state: CompanionState::default(),
            liquid_glass: liquid_glass::LiquidGlassEngine::new(),
            particles: ParticleBuffers::new(),
            home_state: HomeTabState::default(),
            files_state: FilesTabState::default(),
            music_state: MusicTabState::default(),
            cal_state: CalendarTabState::default(),
            convo_state: ConvoTabState::default(),
            teleprompter_state: TeleprompterState::default(),
            notifs_state: NotifsTabState::default(),
            settings_state: SettingsTabState::default(),
            tutorial_state: tutorial::TutorialState::default(),
            tutorial_auto_checked: false,
            popup_state: PopupUiState::default(),
        }
    }

    fn request_open_settings(&mut self, sec: Option<SettingsSection>) {
        self.settings_state.backups = None;
        if let Some(s) = sec {
            self.settings_state.section = s;
            self.settings_state.voice_dropdown_open = false;
            self.settings_state.model_dropdown_open = false;
            self.settings_state.scroll.offset = 0.0;
            self.settings_state.scroll.target = 0.0;
        }
        self.pending_open_settings = true;
        self.settings_window_open = true;
        self.refresh_saved_weather_cities(false);
        self.is_open = false;
        self.close_after_ms = None;
        self.hits.focused_input = None;
    }

    fn is_assistant_overlay_active(&self) -> bool {
        self.voice_live
            || matches!(
                self.popup,
                PopupState::Ask { .. }
                    | PopupState::Translate { .. }
                    | PopupState::Voice { .. }
                    | PopupState::Approval { .. }
            )
    }

    fn is_voice_busy(&self) -> bool {
        self.voice_live
            || self.svc.realtime_live.is_active()
            || matches!(self.popup, PopupState::Voice { .. })
            || self.svc.voice.is_recording()
            || self.svc.voice.is_speaking()
    }

    fn present_approval(&mut self, req: ApprovalRequest, arrived_ms: u64, now_ms: u64) {
        let is_internal = self.svc.approval.has_pending(&req.id);
        if is_internal {
            if let PopupState::Ask {
                inline_approval, ..
            } = &mut self.popup
            {
                if self.settings.dn_extras_ai && !self.settings.dnd {
                    std::thread::spawn(approval_gate::play_approval_chime);
                }
                self.svc.ask_ctrl.set_pending_approval(Some(req.id.clone()));
                *inline_approval = Some(req);
                return;
            }
        }
        if self.settings.dn_extras_ai && !self.settings.dnd {
            std::thread::spawn(approval_gate::play_approval_chime);
        }
        if self.is_open && self.prev_open_before_approval.is_none() {
            self.prev_open_before_approval = Some((true, self.active_tab));
        }
        self.popup = PopupState::Approval {
            req,
            expires_at_ms: arrived_ms
                .saturating_add(115_000)
                .max(now_ms.saturating_add(10_000)),
        };
    }

    fn approval_is_alive(&self, req: &ApprovalRequest) -> bool {
        approval_card_still_alive(
            self.svc.approval.has_pending(&req.id),
            self.svc.pipe.has_pending(&req.id),
            req.mirror_mode,
            self.svc.pipe.is_mirror_active(&req.id),
        )
    }

    fn prune_stale_approvals(&mut self, now_ms: u64) {
        self.pending_approvals.retain(|(req, arrived_ms)| {
            now_ms.saturating_sub(*arrived_ms) < 112_000
                && approval_card_still_alive(
                    self.svc.approval.has_pending(&req.id),
                    self.svc.pipe.has_pending(&req.id),
                    req.mirror_mode,
                    self.svc.pipe.is_mirror_active(&req.id),
                )
        });
        let active_dead = match &self.popup {
            PopupState::Approval { req, .. } => !self.approval_is_alive(req),
            _ => false,
        };
        if active_dead {
            self.popup = PopupState::None;
            self.flush_pending_approval(now_ms);
            if matches!(self.popup, PopupState::None) {
                if let Some((open, tab)) = self.prev_open_before_approval.take() {
                    self.is_open = open;
                    self.active_tab = tab;
                }
            }
        }
    }

    fn flush_pending_approval(&mut self, now_ms: u64) {
        if !matches!(self.popup, PopupState::None) || self.is_voice_busy() {
            return;
        }
        while let Some((req, arrived_ms)) = self.pending_approvals.pop_front() {
            if now_ms.saturating_sub(arrived_ms) >= 112_000 {
                continue;
            }
            if !self.approval_is_alive(&req) {
                continue;
            }
            self.present_approval(req, arrived_ms, now_ms);
            return;
        }
    }

    fn refresh_saved_weather_cities(&self, force: bool) {
        if !self.settings.show_weather {
            return;
        }
        let now_epoch_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let is_id = self.settings.is_id();
        let mut targets: Vec<String> = Vec::with_capacity(self.settings.weather_saved_cities.len() + 1);
        targets.push(String::new());
        for c in &self.settings.weather_saved_cities {
            let trimmed = c.trim();
            if !trimmed.is_empty() && !targets.iter().any(|t| t.eq_ignore_ascii_case(trimmed)) {
                targets.push(trimmed.to_string());
            }
        }
        for loc in targets {
            let key = loc.trim().to_lowercase();
            let is_stale = force
                || self
                    .weather_cache
                    .get(&key)
                    .map(|s| {
                        !s.error.is_empty()
                            || now_epoch_ms.saturating_sub(s.fetched_at_ms) > 15 * 60 * 1000
                    })
                    .unwrap_or(true);
            if !is_stale {
                continue;
            }
            let u = self.svc.ui.clone();
            self.svc.rt.spawn(async move {
                let snap = match crate::backend::web::fetch_weather_snapshot(&loc, is_id).await {
                    Ok(w) => w,
                    Err(err) => WeatherSnapshot {
                        city: crate::backend::web::clean_city_name(&loc),
                        error: err,
                        auto_detected: loc.trim().is_empty(),
                        ..Default::default()
                    },
                };
                u.send(UiEvent::WeatherCitySnapshot {
                    key,
                    snapshot: snap,
                });
            });
        }
    }

    fn reload_store_key(&mut self, key: &str, val: &Value) {
        match key {
            "settings" => {
                let prev_mins = self.settings.focus_minutes;
                let prev_scale_tag = self.settings.notch_size.clone();
                let prev_voice = self.settings.tts_voice.clone();
                let prev_noise = self.settings.mic_noise_suppression.clone();
                let prev_tts_dir = self.settings.local_tts_dir.clone();
                let prev_weather_on = self.settings.show_weather;
                let prev_weather_loc = self.settings.weather_location.clone();
                let prev_saved_cities = self.settings.weather_saved_cities.clone();
                let prev_lang = self.settings.ui_language.clone();
                self.settings = Settings::from_value(val);
                if self.settings.show_weather
                    && (!prev_weather_on
                        || self.settings.weather_location != prev_weather_loc
                        || self.settings.ui_language != prev_lang)
                {
                    let loc = self.settings.weather_location.clone();
                    let cache_k = loc.trim().to_lowercase();
                    if self.settings.ui_language == prev_lang {
                        if let Some(cached) = self.weather_cache.get(&cache_k).filter(|s| s.error.is_empty()) {
                            self.weather = Some(cached.clone());
                        }
                    }
                    let is_id = self.settings.is_id();
                    let u = self.svc.ui.clone();
                    self.svc.rt.spawn(async move {
                        let snap = match crate::backend::web::fetch_weather_snapshot(&loc, is_id).await {
                            Ok(w) => w,
                            Err(err) => WeatherSnapshot {
                                city: crate::backend::web::clean_city_name(&loc),
                                error: err,
                                auto_detected: loc.trim().is_empty(),
                                ..Default::default()
                            },
                        };
                        u.send(UiEvent::WeatherUpdated(snap));
                    });
                }
                if self.settings.show_weather
                    && (!prev_weather_on
                        || self.settings.weather_saved_cities != prev_saved_cities
                        || self.settings.ui_language != prev_lang)
                {
                    self.refresh_saved_weather_cities(self.settings.ui_language != prev_lang);
                }
                if let Some(b) = self.svc.store.get("lyricsOnClosed").as_bool() {
                    self.settings.lyrics_on_closed = b;
                }
                if self.settings.notch_size != prev_scale_tag {
                    display::set_notch_ui_scale(self.settings.notch_scale());
                    display::sync_notch_window(self.svc.ui.get_hwnd(), &self.svc.store);
                }
                if self.settings.local_tts_dir != prev_tts_dir {
                    crate::voice::local_tts::set_custom_tts_dir(&self.settings.local_tts_dir);
                    self.svc.voice.rescan_local_tts();
                }
                if self.settings.tts_voice != prev_voice {
                    self.svc.voice.set_voice_preference(&self.settings.tts_voice);
                }
                if self.settings.mic_noise_suppression != prev_noise {
                    self.svc
                        .voice
                        .set_noise_suppression(&self.settings.mic_noise_suppression);
                }
                self.svc.voice.hotkeys.reload_bindings(
                    crate::voice::hotkey::HotkeyBindings::from_settings(&self.settings),
                );
                if !self.focus_running && self.settings.focus_minutes != prev_mins {
                    let next_tot = (self.settings.focus_minutes.max(1) as u32) * 60;
                    self.focus_total_sec = next_tot;
                    self.focus_remaining_sec = next_tot;
                }
                self.svc.bridge.sync(&self.svc);
            }
            "lyricsOnClosed" => {
                if let Some(b) = val.as_bool() {
                    self.settings.lyrics_on_closed = b;
                }
            }
            "todos" => self.todos = serde_json::from_value(val.clone()).unwrap_or_default(),
            "reminders" => {
                self.reminders = serde_json::from_value(val.clone()).unwrap_or_default()
            }
            "calendarEvents" => {
                self.calendar_events = serde_json::from_value(val.clone()).unwrap_or_default()
            }
            "clipboardHistory" => {
                self.clips = serde_json::from_value(val.clone()).unwrap_or_default()
            }
            "pins" => self.pins = serde_json::from_value(val.clone()).unwrap_or_default(),
            "shelf" => self.shelf = serde_json::from_value(val.clone()).unwrap_or_default(),
            "dnSearchResults" => {
                self.search_hits = serde_json::from_value(val.clone()).unwrap_or_default()
            }
            "dnSessions" | "dnActiveSessionId" => {
                self.chat_sessions = crate::logic::router::sessions_load(&self.svc.store);
                self.active_session_id = crate::logic::router::active_session_id(&self.svc.store);
                self.convo = crate::logic::router::convo_load_for_session(
                    &self.svc.store,
                    Some(&self.active_session_id),
                );
            }
            "dnConvo" => self.convo = serde_json::from_value(val.clone()).unwrap_or_default(),
            "dnNotifList" => {
                self.notifs = serde_json::from_value(val.clone()).unwrap_or_default()
            }
            "focusLog" => {
                self.focus_log = serde_json::from_value(val.clone()).unwrap_or_default()
            }
            "photo" => {
                self.custom_photo = val.as_str().unwrap_or("").to_string();
            }
            "lrcOffsets" => {
                self.lyrics.load_offsets_from_store(&self.svc.store);
            }
            _ => {}
        }
    }

    fn active_interrupted(&self) -> Option<&InterruptedCheckpoint> {
        self.chat_sessions
            .iter()
            .find(|s| s.id == self.active_session_id)
            .or_else(|| self.chat_sessions.first())
            .and_then(|s| s.interrupted.as_ref())
    }

    fn tab_target_size(&self, d2d: &mut D2dEngine) -> (f32, f32) {
        if self.popup.is_active() {
            return popup_target_size(
                &self.popup,
                &self.popup_state,
                self.active_interrupted().is_some(),
                d2d,
            );
        }
        match self.active_tab {
            ActiveTab::Glance => {
                target_glance_size(
                    &self.settings,
                    self.media.as_ref(),
                    &self.lyrics,
                    &self.ai_limits,
                    self.focus_running,
                    self.focus_remaining_sec,
                    self.focus_total_sec,
                )
            }
            ActiveTab::Desk => target_desk_size(d2d, &self.todos, &self.home_state),
            ActiveTab::Files => {
                if self.files_state.phone_open {
                    (580.0, 232.0)
                } else {
                    (580.0, 206.0)
                }
            }
            ActiveTab::Music => target_music_size(
                d2d,
                self.media.as_ref(),
                &self.lyrics,
                &self.music_state,
            ),
            ActiveTab::Calendar => (588.0, 268.0),
            ActiveTab::Conversation => (560.0, 308.0),
            ActiveTab::Teleprompter => target_teleprompter_size(&self.teleprompter_state),
            ActiveTab::Notifs => (430.0, 260.0),
            ActiveTab::Settings => (644.0, 370.0),
        }
    }

    fn tick_1s(&mut self, now_ms: u64, secs: u32) {
        // Auto-dismiss stale approval/question cards (active + queued) within ~1s once their
        // pipe waiter is gone (except active mirror cards tracked separately).
        self.prune_stale_approvals(now_ms);

        // Automatically show the What's New / Tutorial modal once on fresh install or every new version update
        if !self.tutorial_auto_checked
            && now_ms >= 3_900
            && !self.settings.dnd
            && !self.is_voice_busy()
            && !self.is_assistant_overlay_active()
            && !matches!(self.popup, PopupState::Welcome { .. } | PopupState::Approval { .. })
        {
            self.tutorial_auto_checked = true;
            if tutorial::should_show_tutorial(&self.settings.last_seen_version) {
                let is_update = !self.settings.last_seen_version.trim().is_empty();
                self.tutorial_state.show(is_update, now_ms);
                self.pending_open_settings = true;
                self.settings_window_open = true;
            }
        }

        if let Some(m) = self.media.as_ref() {
            self.lyrics.update_active_index(&m.artist, &m.title);
        }

        // Keep Settings Dexter card synced during cold post-reboot CUDA startup even while idle.
        if (self.settings_window_open || (self.is_open && self.active_tab == ActiveTab::Settings))
            && self.settings_state.dexter_status.server_starting
            && !self.settings_state.dexter_status.server_reachable
            && now_ms.saturating_sub(self.settings_state.dexter_last_poll_ms) >= 2_000
        {
            self.settings_state.dexter_last_poll_ms = now_ms;
            let dex_c = std::sync::Arc::clone(&self.svc.dexter);
            let url_c = self.settings.dexter_server_url.clone();
            let key_c = self.settings_state.dexter_key_inp.text.trim().to_string();
            let u_c = self.svc.ui.clone();
            self.svc.rt.spawn_blocking(move || {
                let snap = dex_c.snapshot_status(&url_c, &key_c);
                u_c.send(UiEvent::DexterStatusUpdated(snap));
            });
        }

        if self.focus_running {
            if self.focus_remaining_sec > secs {
                self.focus_remaining_sec -= secs;
            } else {
                self.focus_running = false;
                let mins = (self.focus_total_sec / 60).max(1) as i32;
                self.focus_remaining_sec = self.focus_total_sec;
                let mut log = self.focus_log.clone();
                log.push(FocusLogEntry {
                    at: now_unix_ms(),
                    minutes: mins,
                });
                if let Ok(v) = serde_json::to_value(&log) {
                    self.svc.store.set(Some(&self.svc.ui), "focusLog", v);
                }
                if !self.settings.dnd && !self.is_assistant_overlay_active() {
                    std::thread::spawn(approval_gate::play_done_chime);
                    self.popup = PopupState::Done {
                        duration_sec: self.focus_total_sec,
                        expires_at_ms: now_ms + 6500,
                    };
                }
            }
        }

        // Check due reminders (deferred while Ask/Voice/Approval overlay is active
        // so incoming alerts do not erase typed drafts or interrupt voice).
        let now_epoch = now_unix_ms();
        // One reminder at a time: several due together used to replace each other every second.
        let showing_reminder =
            matches!(self.popup, PopupState::Reminder { .. } | PopupState::Meeting { .. });
        if !self.is_assistant_overlay_active() && !showing_reminder {
            if let Some(idx) = self.reminders.iter().position(|r| r.at > 0 && r.at <= now_epoch) {
                let mut next = self.reminders.clone();
                let due = next.remove(idx);
                if let Ok(v) = serde_json::to_value(next) {
                    self.svc.store.set(Some(&self.svc.ui), "reminders", v);
                }
                if !self.settings.dnd {
                    std::thread::spawn(approval_gate::play_reminder_chime);
                }
                // A reminder mirrored from a calendar event with a meeting link
                // becomes a Join banner, not a plain reminder. The link may sit
                // in the message, the event title, or the event note.
                let cal_link = self
                    .calendar_events
                    .iter()
                    .find(|ev| ev.id == due.id)
                    .and_then(|ev| {
                        system::detect_meeting_link(&ev.note)
                            .or_else(|| system::detect_meeting_link(&ev.title))
                    });
                let meeting = system::detect_meeting_link(&due.message).or(cal_link);
                if let Some(link) = meeting {
                    self.popup = PopupState::Meeting {
                        title: due.message,
                        subtitle: "Meeting time — tap Join to enter".to_string(),
                        link,
                        expires_at_ms: now_ms + 60_000,
                    };
                } else {
                    self.popup = PopupState::Reminder {
                        message: due.message,
                        at_ms: if due.at > 0 { due.at } else { now_epoch },
                        start_ms: now_ms,
                        expires_at_ms: now_ms + 60_000,
                    };
                }
            }
        }

        // Pure AI Agent proactive calendar alert at 10 minutes and 5 minutes before event
        if !self.is_assistant_overlay_active()
            && !matches!(&self.popup, PopupState::Notif { payload, .. } if payload.is_call)
        {
            for ev in &self.calendar_events {
                let Some(ev_at_ms) = calendar_event_epoch_ms(ev) else {
                    continue;
                };
                let ev_key = if ev.id.trim().is_empty() {
                    format!("{}_{}", ev.date, ev.time)
                } else {
                    ev.id.clone()
                };
                let Some(mins) = due_calendar_agent_milestone(
                    ev_at_ms,
                    now_epoch,
                    &self.alerted_cal_agent,
                    &ev_key,
                ) else {
                    continue;
                };
                self.alerted_cal_agent.insert(format!("{}:10", ev_key));
                if mins == 5 {
                    self.alerted_cal_agent.insert(format!("{}:5", ev_key));
                }
                if !self.settings.dnd {
                    std::thread::spawn(approval_gate::play_agent_chime);
                    let link = system::detect_meeting_link(&ev.note)
                        .or_else(|| system::detect_meeting_link(&ev.title));
                    let t_lbl = if ev.time.trim().is_empty() {
                        crate::state::format_epoch_time(ev_at_ms, self.settings.is_24h())
                    } else {
                        crate::state::format_hhmm_str(&ev.time, self.settings.is_24h())
                    };
                    self.popup = PopupState::AgentCalendarAlert {
                        event_id: ev_key,
                        title: ev.title.clone(),
                        time_label: t_lbl,
                        minutes_before: mins,
                        note: ev.note.clone(),
                        meeting_link: link,
                        start_ms: now_ms,
                        expires_at_ms: now_ms + 22_000,
                    };
                }
                break;
            }
        }
    }
}

/// Seconds that passed since `last`, which keeps the remainder: the idle timer fires about once a
/// second, and dropping the leftover milliseconds made the focus countdown run slow. A long gap is
/// the laptop sleeping and counts as one second.
fn whole_seconds_since(last: &mut u64, now_ms: u64) -> Option<u32> {
    // Timers may fire a few milliseconds early.
    let elapsed = now_ms.saturating_sub(*last) + 20;
    if elapsed < 1000 {
        return None;
    }
    let secs = elapsed / 1000;
    if secs > 5 {
        *last = now_ms;
        return Some(1);
    }
    *last += secs * 1000;
    Some(secs as u32)
}

pub(crate) fn calendar_event_epoch_ms(ev: &CalendarEvent) -> Option<i64> {
    if ev.at > 0 {
        return Some(ev.at);
    }
    if ev.date.trim().is_empty() || ev.time.trim().is_empty() {
        return None;
    }
    let date = chrono::NaiveDate::parse_from_str(ev.date.trim(), "%Y-%m-%d").ok()?;
    let clean_t = ev.time.trim().replace('.', ":");
    let (h_s, m_s) = clean_t.split_once(':')?;
    let h: u32 = h_s.parse().ok()?;
    let m: u32 = m_s.parse().ok()?;
    let ndt = date.and_hms_opt(h, m, 0)?;
    chrono::TimeZone::from_local_datetime(&chrono::Local, &ndt)
        .single()
        .map(|dt| dt.timestamp_millis())
}

pub(crate) fn due_calendar_agent_milestone(
    ev_at_ms: i64,
    now_epoch_ms: i64,
    alerted: &HashSet<String>,
    ev_id: &str,
) -> Option<u32> {
    let diff = ev_at_ms - now_epoch_ms;
    if diff <= 0 || diff > 10 * 60_000 {
        return None;
    }
    if diff <= 5 * 60_000 {
        let key5 = format!("{}:5", ev_id);
        if !alerted.contains(&key5) {
            return Some(5);
        }
        return None;
    }
    let key10 = format!("{}:10", ev_id);
    if !alerted.contains(&key10) {
        Some(10)
    } else {
        None
    }
}

impl UiApp for NotchApp {
    fn on_event(&mut self, ev: UiEvent) -> bool {
        let now_ms = self.last_now_ms;
        let mut needs_redraw = true;
        match ev {
            UiEvent::StoreChanged { key, value } => self.reload_store_key(&key, &value),

            UiEvent::CursorMoved { x, y } => {
                self.pointer_x = x as f32;
                self.pointer_y = y as f32;
                let near_closed = !self.is_open
                    && !self.popup.is_active()
                    && self.pointer_y <= 44.0
                    && self.pointer_y >= -4.0;
                needs_redraw = self.is_open
                    || self.popup.is_active()
                    || self.close_after_ms.is_some()
                    || near_closed;
            }

            UiEvent::NotchTucked(tucked) => {
                self.tucked = tucked;
                if tucked {
                    self.is_open = false;
                }
            }

            UiEvent::PrivacyChanged(snap) => {
                let cam_on = snap.camera && !self.privacy.camera;
                let mic_on = snap.mic && !self.privacy.mic;
                self.privacy = snap.clone();
                if cam_on {
                    let app = snap.camera_apps.first().cloned().unwrap_or_else(|| "Camera".to_string());
                    self.hardware_moment = Some(HardwareMoment {
                        kind: "cam".to_string(),
                        name: app,
                        detail: "Camera active".to_string(),
                        accent: Color::rgb(48, 209, 88),
                        expires_at_ms: now_ms + 1600,
                    });
                } else if mic_on {
                    let app = snap.mic_apps.first().cloned().unwrap_or_else(|| "Microphone".to_string());
                    self.hardware_moment = Some(HardwareMoment {
                        kind: "mic".to_string(),
                        name: app,
                        detail: "Mic active".to_string(),
                        accent: Color::rgb(255, 159, 10),
                        expires_at_ms: now_ms + 1600,
                    });
                }
            }

            UiEvent::FilesDragEnter => {
                self.files_drag_over = true;
                self.is_open = true;
                self.active_tab = ActiveTab::Files;
                self.files_state.sub = FilesSubTab::Files;
                self.files_state.phone_open = false;
                self.close_after_ms = None;
            }
            UiEvent::FilesDragLeave => {
                self.files_drag_over = false;
            }
            UiEvent::ShelfDropped(paths) => {
                self.files_drag_over = false;
                let mut next = self.shelf.clone();
                for p in paths.into_iter().rev() {
                    if !p.is_empty() && !next.contains(&p) {
                        next.insert(0, p);
                    }
                }
                if next.len() > 40 {
                    next.truncate(40);
                }
                if let Ok(v) = serde_json::to_value(next) {
                    self.svc.store.set(Some(&self.svc.ui), "shelf", v);
                }
                self.active_tab = ActiveTab::Files;
                self.files_state.sub = FilesSubTab::Files;
                self.files_state.phone_open = false;
                self.is_open = true;
                self.close_after_ms = Some(now_ms + 3000);
            }
            UiEvent::FileDragOutFinished => {
                self.hits.pressed_id = None;
                self.files_state.drag_candidate = None;
                self.files_state.suppress_click_path = None;
            }

            UiEvent::ClipboardNew {
                text,
                image_bmp_data_url,
                kind,
                at_ms,
            } => {
                if !image_bmp_data_url.is_empty() && now_ms < self.suppress_clip_image_until_ms {
                    return false;
                }
                if kind == crate::backend::clipboard::KIND_SECRET
                    && !self.settings.clipboard_keep_secrets
                {
                    return false;
                }
                let detected_meeting = if image_bmp_data_url.is_empty() && !text.is_empty() {
                    system::detect_meeting_link(&text)
                } else {
                    None
                };
                let mut next = self.clips.clone();
                let existing_pos = next.iter().position(|c| {
                    if !image_bmp_data_url.is_empty() {
                        c.image == image_bmp_data_url
                    } else {
                        c.image.is_empty() && !text.is_empty() && c.text == text
                    }
                });
                match existing_pos {
                    Some(0) => {}
                    Some(idx) => {
                        let mut item = next.remove(idx);
                        item.at = at_ms as i64;
                        next.insert(0, item);
                        if let Ok(v) = serde_json::to_value(next) {
                            self.svc.store.set(Some(&self.svc.ui), "clipboardHistory", v);
                        }
                    }
                    None => {
                        next.insert(
                            0,
                            ClipboardEntry {
                                text,
                                image: image_bmp_data_url,
                                kind,
                                at: at_ms as i64,
                                read: false,
                            },
                        );
                        if next.len() > 40 {
                            next.truncate(40);
                        }
                        if let Ok(v) = serde_json::to_value(next) {
                            self.svc.store.set(Some(&self.svc.ui), "clipboardHistory", v);
                        }
                        if !self.settings.dnd && !self.is_assistant_overlay_active() {
                            if let Some(link) = detected_meeting {
                                if link.url != self.last_meeting_clip {
                                    self.last_meeting_clip = link.url.clone();
                                    self.popup = PopupState::Meeting {
                                        title: link.provider.label().to_string(),
                                        subtitle: "Tap Join to enter the meeting".to_string(),
                                        link,
                                        expires_at_ms: now_ms + 18_000,
                                    };
                                }
                            }
                        }
                    }
                }
            }

            UiEvent::NotifArrived(mut payload) => {
                if payload.is_call && payload.body.trim().is_empty() {
                    payload.body = format!("Incoming call • {}", payload.app);
                }
                let profile = crate::backend::notif::parse_profile(&payload.launch);
                let mut next = self.notifs.clone();
                next.insert(
                    0,
                    NotifEntry {
                        app: payload.app.clone(),
                        raw_app: payload.raw_app.clone(),
                        title: payload.title.clone(),
                        body: payload.body.clone(),
                        launch: payload.launch.clone(),
                        profile,
                        site: payload.site.clone(),
                        chat: payload.chat.clone(),
                        jid: payload.jid.clone(),
                        logo: payload.logo.clone(),
                        at: now_unix_ms(),
                        read: false,
                        actions: payload.actions.clone(),
                        inputs: payload.inputs.clone(),
                    },
                );
                if next.len() > 50 {
                    next.truncate(50);
                }
                if let Ok(v) = serde_json::to_value(next) {
                    self.svc.store.set(Some(&self.svc.ui), "dnNotifList", v);
                }
                if !self.settings.dnd && !self.is_assistant_overlay_active() {
                    self.popup = PopupState::Notif {
                        payload,
                        replying: false,
                        expires_at_ms: now_ms + 12_000,
                    };
                }
            }

            UiEvent::ScreenshotNew(path) => {
                if self.settings.catch_screenshots {
                    self.last_capture_at_ms = now_unix_ms();
                    let mut next = self.shelf.clone();
                    if !next.contains(&path) {
                        next.insert(0, path.clone());
                        if next.len() > 40 {
                            next.truncate(40);
                        }
                        if let Ok(v) = serde_json::to_value(next) {
                            self.svc.store.set(Some(&self.svc.ui), "shelf", v);
                        }
                    }
                    if !self.is_assistant_overlay_active() {
                        self.popup = PopupState::Capture {
                            path,
                            renaming: false,
                            flash_start_ms: now_ms,
                            status_msg: String::new(),
                            expires_at_ms: now_ms + 15_000,
                        };
                    }
                }
            }

            UiEvent::SmtcNowPlaying(info) => {
                let prev_key = self
                    .media
                    .as_ref()
                    .map(|m| format!("{}|{}", m.title.to_lowercase(), m.artist.to_lowercase()))
                    .unwrap_or_default();
                let next_key = info
                    .as_ref()
                    .map(|m| format!("{}|{}", m.title.to_lowercase(), m.artist.to_lowercase()))
                    .unwrap_or_default();
                let prev_hd_bytes = if !next_key.is_empty() && next_key == prev_key {
                    self.media
                        .as_ref()
                        .and_then(|m| m.thumbnail_bytes.as_ref().filter(|b| b.len() >= 45_000).cloned())
                        .map(|b| (b, self.media.as_ref().and_then(|m| m.accent_tint)))
                } else {
                    None
                };
                self.media = info.clone();
                if let (Some(cur), Some((hd_b, hd_t))) = (self.media.as_mut(), prev_hd_bytes) {
                    let cur_len = cur.thumbnail_bytes.as_ref().map(|b| b.len()).unwrap_or(0);
                    if hd_b.len() > cur_len {
                        cur.thumbnail_bytes = Some(hd_b);
                        if hd_t.is_some() {
                            cur.accent_tint = hd_t;
                        }
                    }
                }
                if let Some((key, title, artist, dur)) =
                    self.lyrics.on_smtc_session(info.as_ref())
                {
                    let u = self.svc.ui.clone();
                    let u_art = self.svc.ui.clone();
                    let t_art = title.clone();
                    let a_art = artist.clone();
                    let art_key = next_key.clone();
                    self.svc.rt.spawn(async move {
                        let res = lrc::fetch_lyrics(key, &title, &artist, dur).await;
                        u.send(UiEvent::LrcLoaded(res));
                    });
                    if !art_key.is_empty() {
                        self.svc.rt.spawn(async move {
                            if let Some((bytes, tint)) =
                                lrc::fetch_hd_artwork(art_key.clone(), &t_art, &a_art).await
                            {
                                u_art.send(UiEvent::SmtcHdArtLoaded {
                                    track_key: art_key,
                                    bytes,
                                    tint,
                                });
                            }
                        });
                    }
                }
            }

            UiEvent::SmtcHdArtLoaded {
                track_key,
                bytes,
                tint,
            } => {
                if let Some(m) = self.media.as_mut() {
                    let cur_key = format!("{}|{}", m.title.to_lowercase(), m.artist.to_lowercase());
                    if cur_key == track_key && !bytes.is_empty() {
                        m.thumbnail_bytes = Some(bytes);
                        if tint.is_some() {
                            m.accent_tint = tint;
                        }
                    }
                }
            }

            UiEvent::SmtcPosition {
                pos_ms,
                playing,
                raw_pos_ms,
                last_updated_ticks,
                dur_ms,
            } => {
                let prev_idx = self.lyrics.cur_idx;
                let prev_playing = self.media.as_ref().map(|m| m.is_playing).unwrap_or(false);
                self.lyrics.on_position_tick(
                    pos_ms,
                    playing,
                    raw_pos_ms,
                    last_updated_ticks,
                    dur_ms,
                );
                if let Some(m) = self.media.as_ref() {
                    self.lyrics.update_active_index(&m.artist, &m.title);
                }
                let lyric_changed = self.lyrics.cur_idx != prev_idx;
                let music_visible = self.is_open
                    && !self.popup.is_active()
                    && matches!(self.active_tab, ActiveTab::Music | ActiveTab::Glance);
                needs_redraw = music_visible || lyric_changed || playing != prev_playing;
            }

            UiEvent::LrcLoaded(res) => {
                self.lyrics.on_lrc_loaded(res);
                if let Some(m) = self.media.as_ref() {
                    self.lyrics.update_active_index(&m.artist, &m.title);
                }
            }
            UiEvent::AudioOutputsUpdated(snap) => {
                self.music_state.audio_snapshot = snap;
            }

            UiEvent::AiApprovalRequested(req) => {
                self.last_interaction_ms = now_ms;
                let is_internal = self.svc.approval.has_pending(&req.id);
                if is_internal && matches!(self.popup, PopupState::Ask { loading: true, .. }) {
                    self.present_approval(req, now_ms, now_ms);
                    return true;
                }
                if is_internal
                    && !self.convo_thinking
                    && !self.voice_live
                    && !matches!(self.popup, PopupState::Ask { loading: true, .. })
                    && !self.svc.ask_ctrl.is_running()
                {
                    let _ = self.svc.approval.respond(&req.id, "deny");
                    return false;
                }
                let defer = should_defer_approval(
                    matches!(self.popup, PopupState::Approval { .. }),
                    is_internal,
                    self.is_voice_busy(),
                    matches!(self.popup, PopupState::Ask { .. } | PopupState::Translate { .. }),
                );
                if defer {
                    self.pending_approvals.retain(|(r, _)| r.id != req.id);
                    self.pending_approvals.push_back((req, now_ms));
                } else {
                    self.present_approval(req, now_ms, now_ms);
                }
            }
            UiEvent::AiApprovalDismissed { id } => {
                self.pending_approvals.retain(|(r, _)| r.id != id);
                match &mut self.popup {
                    PopupState::Approval { req, .. } if req.id == id => {
                        self.popup = PopupState::None;
                        self.flush_pending_approval(now_ms);
                        if matches!(self.popup, PopupState::None) {
                            if let Some((open, tab)) = self.prev_open_before_approval.take() {
                                self.is_open = open;
                                self.active_tab = tab;
                            }
                        }
                    }
                    PopupState::Ask {
                        inline_approval, ..
                    } if inline_approval.as_ref().is_some_and(|r| r.id == id) => {
                        *inline_approval = None;
                    }
                    _ => {}
                }
            }
            UiEvent::AiConversationDismissed { conversation_id } => {
                if !conversation_id.is_empty() {
                    self.pending_approvals
                        .retain(|(r, _)| r.conversation_id != conversation_id);
                    let match_active = matches!(
                        &self.popup,
                        PopupState::Approval { req, .. } if req.conversation_id == conversation_id
                    );
                    if match_active {
                        self.popup = PopupState::None;
                        self.flush_pending_approval(now_ms);
                        if matches!(self.popup, PopupState::None) {
                            if let Some((open, tab)) = self.prev_open_before_approval.take() {
                                self.is_open = open;
                                self.active_tab = tab;
                            }
                        }
                    }
                }
            }
            UiEvent::AiApprovalPromotedToMirror { id } => {
                for (r, _) in &mut self.pending_approvals {
                    if r.id == id {
                        r.mirror_mode = true;
                    }
                }
                if let PopupState::Approval { req, .. } = &mut self.popup {
                    if req.id == id {
                        req.mirror_mode = true;
                    }
                }
            }
            UiEvent::AiApprovalMirrorStatus { id, status } => {
                for (r, _) in &mut self.pending_approvals {
                    if r.id == id {
                        r.mirror_status = status;
                    }
                }
                if let PopupState::Approval { req, .. } = &mut self.popup {
                    if req.id == id {
                        req.mirror_status = status;
                    }
                }
            }

            UiEvent::HotkeyPttStart { mode } => {
                self.last_interaction_ms = now_ms;
                self.svc.stop_all_voice();
                let is_live = matches!(mode, PttMode::Command);
                let use_realtime_duplex = is_live
                    && self
                        .settings
                        .live_voice_engine
                        .eq_ignore_ascii_case("realtime_duplex");
                if !use_realtime_duplex && !crate::voice::whisper::is_available() {
                    self.voice_live = false;
                    self.popup = PopupState::WhisperSetup {
                        expires_at_ms: now_ms + 15_000,
                    };
                    return true;
                }
                let svc = self.svc.clone();
                self.voice_live = is_live;
                executor::start_voice_session(svc, mode, is_live);
                self.popup = PopupState::Voice {
                    status: if use_realtime_duplex {
                        "thinking".to_string()
                    } else {
                        "listening".to_string()
                    },
                    text: if use_realtime_duplex {
                        "Menghubungkan Live Voice...".to_string()
                    } else {
                        String::new()
                    },
                    transcript: String::new(),
                    rms: [0.0; 5],
                    steps: Vec::new(),
                    live: is_live,
                    expires_at_ms: 0,
                };
            }
            UiEvent::HotkeyPttAbort { mode } => {
                if matches!(mode, PttAbortReason::User) {
                    if self.settings_state.recording_hotkey.is_some() {
                        self.settings_state.recording_hotkey = None;
                        self.settings_state.hotkey_err.clear();
                        self.hits.focused_input = None;
                        self.svc.voice.hotkeys.set_paused(false);
                        return true;
                    }
                    self.voice_live = false;
                    self.svc.stop_all_voice();
                    self.svc.voice.release_idle_memory();
                    self.pending_cache_trim = true;
                    if let PopupState::Approval { req, .. } = &self.popup {
                        if !self.svc.approval.respond(&req.id, "deny") {
                            self.svc.pipe.respond(&req.id, "dismiss");
                        }
                    }
                    if let PopupState::Ask {
                        run_id,
                        loading,
                        ok,
                        answer,
                        harness_cmd,
                        harness_running,
                        harness_ok,
                        inline_approval,
                        ..
                    } = &mut self.popup
                    {
                        if let Some(req) = inline_approval.take() {
                            if !self.svc.approval.respond(&req.id, "deny") {
                                self.svc.pipe.respond(&req.id, "deny");
                            }
                            self.svc.ask_ctrl.set_pending_approval(None);
                        } else if *loading {
                            self.svc.ask_ctrl.cancel_active(&self.svc.approval, &self.svc.pipe);
                            self.popup_state.next_run_id += 1;
                            *run_id = self.popup_state.next_run_id;
                            *loading = false;
                            *ok = true;
                            *harness_running = false;
                            if !harness_cmd.is_empty() && harness_ok.is_none() {
                                *harness_ok = Some(false);
                            }
                            if answer.trim().is_empty() {
                                *answer = crate::state::tr(
                                    self.settings.is_id(),
                                    "Stopped mid-task. Type a follow-up or press Esc again to close.",
                                    "Dihentikan. Ketik lanjutan atau tekan Esc lagi untuk menutup.",
                                )
                                .to_string();
                            }
                        } else {
                            self.svc.ask_ctrl.cancel_active(&self.svc.approval, &self.svc.pipe);
                            self.popup_state.next_run_id += 1;
                            self.popup = PopupState::None;
                            self.hits.focused_input = None;
                        }
                    } else if self.popup.is_active() {
                        let was_voice = matches!(self.popup, PopupState::Voice { .. });
                        self.popup = PopupState::None;
                        self.hits.focused_input = None;
                        if was_voice && self.svc.guide_overlay.is_pointer_active() {
                            if self.settings.dive_mode {
                                self.svc.guide_overlay.set_pointer_done_here(
                                    crate::state::tr(
                                        self.settings.is_id(),
                                        "Dive stopped",
                                        "Dive dihentikan",
                                    ),
                                    false,
                                );
                            } else {
                                self.svc.guide_overlay.hide_pointer();
                            }
                        }
                    } else if self.svc.ask_ctrl.is_running() {
                        // Dive mode hides the Ask popup while running; single Esc must abort it cleanly.
                        self.svc.ask_ctrl.cancel_active(&self.svc.approval, &self.svc.pipe);
                        self.popup_state.next_run_id += 1;
                        self.svc.guide_overlay.set_pointer_done_here(
                            crate::state::tr(
                                self.settings.is_id(),
                                "Dive stopped",
                                "Dive dihentikan",
                            ),
                            false,
                        );
                    } else if self.is_open {
                        self.is_open = false;
                        self.pinned = false;
                    }
                    self.flush_pending_approval(now_ms);
                    if matches!(self.popup, PopupState::None) {
                        if let Some((open, tab)) = self.prev_open_before_approval.take() {
                            self.is_open = open;
                            self.active_tab = tab;
                        }
                    }
                    std::thread::spawn(system::trim_process_working_set);
                } else {
                    self.svc.voice.abort_recording();
                }
            }
            UiEvent::HotkeyVoiceStop => {
                self.voice_live = false;
                self.svc.stop_all_voice();
                self.svc.voice.release_idle_memory();
                self.pending_cache_trim = true;
                std::thread::spawn(system::trim_process_working_set);
                if let PopupState::Voice { .. } = self.popup {
                    self.popup = PopupState::None;
                }
                self.flush_pending_approval(now_ms);
            }
            UiEvent::HotkeyOpenChat => {
                self.last_interaction_ms = now_ms;
                self.voice_live = false;
                self.svc.stop_all_voice();
                self.popup = PopupState::None;
                self.is_open = true;
                self.active_tab = ActiveTab::Conversation;
                self.convo_state.input.multiline = true;
                self.convo_state.input.rich_paste = true;
                self.hits.focused_input = Some("input:convo_inp".to_string());
                self.close_after_ms = None;
            }
            UiEvent::HotkeyOpenAsk => {
                self.last_interaction_ms = now_ms;
                // Hard-stop any running or finishing Voice / Realtime Live session so late events
                // can never hijack Mode Ask while the user is typing.
                self.voice_live = false;
                self.svc.stop_all_voice();
                // If an Ask run is currently in flight, keep its live progress/approval visible
                // and focus the input instead of wiping it behind a collapsed strip.
                if matches!(self.popup, PopupState::Ask { loading: true, .. }) {
                    self.hits.focused_input = Some("input:popup_ask_inp".to_string());
                    return true;
                }
                self.svc.ask_ctrl.cancel_active(&self.svc.approval, &self.svc.pipe);
                self.pending_approvals
                    .retain(|(r, _)| !self.svc.approval.has_pending(&r.id));
                // Warm Spotlight installed-app index asynchronously so bare app lookups are instant.
                self.svc.rt.spawn_blocking(|| {
                    let _ = system::list_installed_apps(false);
                });
                self.popup_state.ask_input.clear();
                self.popup_state.ask_input.multiline = true;
                self.popup_state.ask_input.rich_paste = true;
                self.popup_state.ask_attachments.clear();
                self.popup_state.ask_scroll.offset = 0.0;
                self.popup_state.next_run_id += 1;
                let rid = self.popup_state.next_run_id;
                self.hits.focused_input = Some("input:popup_ask_inp".to_string());
                self.popup = PopupState::Ask {
                    run_id: rid,
                    query: String::new(),
                    loading: false,
                    ok: true,
                    answer: String::new(),
                    proposal: None,
                    proposal_saved: false,
                    harness_cmd: String::new(),
                    harness_running: false,
                    harness_ok: None,
                    inline_approval: None,
                };
            }
            UiEvent::HotkeyScreenAi => {
                self.voice_live = false;
                self.svc.stop_all_voice();
                let u = self.svc.ui.clone();
                self.svc.rt.spawn_blocking(move || {
                    match crate::backend::screenshot::capture_fullscreen_silent() {
                        Ok((path, size_bytes)) => {
                            u.send(UiEvent::ScreenAiCaptured {
                                ok: true,
                                path,
                                size_bytes,
                                err: String::new(),
                            });
                        }
                        Err(err) => {
                            u.send(UiEvent::ScreenAiCaptured {
                                ok: false,
                                path: String::new(),
                                size_bytes: 0,
                                err,
                            });
                        }
                    }
                });
            }
            UiEvent::ScreenAiCaptured {
                ok,
                path,
                size_bytes,
                err,
            } => {
                self.voice_live = false;
                self.svc.stop_all_voice();
                self.convo_state.scroll_pending_bottom = true;

                let target_sid = self.active_session_id.clone();
                if !ok {
                    crate::logic::router::convo_remember_in_session(
                        &self.svc.store,
                        Some(&self.svc.ui),
                        Some(&target_sid),
                        "assistant",
                        &format!("Failed to capture full screen: {}", err),
                        "",
                        Some(false),
                    );
                    return false;
                }

                crate::logic::router::convo_remember_in_session(
                    &self.svc.store,
                    Some(&self.svc.ui),
                    Some(&target_sid),
                    "user",
                    "[IMG: screen.png] Analyze full screen & help solve.",
                    "",
                    None,
                );

                self.convo_state.next_run_id += 1;
                let rid = self.convo_state.next_run_id;
                let cancel =
                    self.svc
                        .convo_ctrl
                        .start_run(rid, &self.svc.approval, &self.svc.pipe);
                self.convo_thinking = true;

                let svc_c = self.svc.clone();
                let cancel_c = cancel.clone();
                let atts = vec![crate::backend::clipboard::PastedAttachment {
                    kind: crate::backend::clipboard::AttachmentKind::Image,
                    path,
                    name: "screen.png".to_string(),
                    size_bytes,
                }];
                let prompt = "Lihat screenshot layar penuh terlampir ini. Jelaskan isinya secara ringkas dan jelas dalam Bahasa Indonesia, atau langsung bantu jawab/selesaikan pertanyaan, kode, atau error yang sedang tampil di layar. Jangan ubah atau klik jendela desktop kecuali benar-benar diminta.".to_string();
                let jh = self.svc.rt.spawn(async move {
                    let res = executor::handle_text_command_for_session(
                        &svc_c,
                        &prompt,
                        &atts,
                        true,
                        crate::logic::router::RouterSurface::Conversation,
                        Some(target_sid.clone()),
                        Some(cancel_c.clone()),
                    )
                    .await;
                    if !cancel_c.load(std::sync::atomic::Ordering::Relaxed) {
                        let reply = if !res.text.trim().is_empty() {
                            res.text.clone()
                        } else {
                            "AI did not return a response for this screen.".to_string()
                        };
                        crate::logic::router::convo_remember_in_session(
                            &svc_c.store,
                            Some(&svc_c.ui),
                            Some(&target_sid),
                            "assistant",
                            &reply,
                            &res.cmd,
                            res.cmd_ok,
                        );
                        svc_c.ui.send(UiEvent::ConvoThinking(false));
                    }
                    svc_c.convo_ctrl.finish_run(rid);
                });
                self.svc.convo_ctrl.attach_abort(rid, jh.abort_handle());
            }
            UiEvent::HotkeyRegistrationFailures(list) => {
                self.hotkey_failures = list;
            }

            UiEvent::VoiceState { gen, status, text, steps } => {
                if gen != 0 && gen != self.svc.voice.current_generation() {
                    return false;
                }
                // Never allow a late/stale Voice status event to overwrite an active Ask or Translate popup.
                if matches!(self.popup, PopupState::Ask { .. } | PopupState::Translate { .. }) {
                    return false;
                }
                if gen == 0 && !self.voice_live && !matches!(self.popup, PopupState::Voice { .. }) {
                    return false;
                }
                let (prev_rms, prev_transcript) = if let PopupState::Voice {
                    rms,
                    transcript,
                    ..
                } = &self.popup
                {
                    (*rms, transcript.clone())
                } else {
                    ([0.0; 5], String::new())
                };
                if status == "idle" {
                    if self.svc.realtime_live.is_active() {
                        return false;
                    }
                    self.svc.voice.release_idle_memory();
                    self.pending_cache_trim = true;
                    std::thread::spawn(system::trim_process_working_set);
                    if let PopupState::Voice { .. } = self.popup {
                        self.popup = PopupState::None;
                    }
                    self.flush_pending_approval(now_ms);
                } else {
                    let is_listen_or_transcribe = status.eq_ignore_ascii_case("listening")
                        || status.eq_ignore_ascii_case("Mendengarkan")
                        || status.eq_ignore_ascii_case("transcribing")
                        || status.eq_ignore_ascii_case("Mentranskripsi");
                    let is_thinking =
                        status.eq_ignore_ascii_case("thinking") || status.eq_ignore_ascii_case("Menjawab");
                    let is_terminal = status.eq_ignore_ascii_case("done")
                        || status.eq_ignore_ascii_case("Selesai")
                        || status.eq_ignore_ascii_case("error")
                        || status.eq_ignore_ascii_case("Gagal");
                    // Do not resurrect a dismissed/stopped Voice popup with a late terminal message
                    // such as "Tidak ada suara terdeteksi.".
                    if is_terminal && !matches!(self.popup, PopupState::Voice { .. }) {
                        return false;
                    }

                    let is_err = status.eq_ignore_ascii_case("error")
                        || status.eq_ignore_ascii_case("Gagal");
                    let dive_compact = self.settings.dive_mode && !is_listen_or_transcribe;
                    let display_text = if dive_compact && !text.trim().is_empty() {
                        executor::format_dive_cursor_summary(&text, !is_err)
                    } else {
                        text
                    };
                    let next_transcript = if is_listen_or_transcribe {
                        String::new()
                    } else if is_thinking && steps.is_none() && !display_text.trim().is_empty() {
                        display_text.clone()
                    } else {
                        prev_transcript
                    };
                    let done_ttl = if executor::is_goodbye_reply(&display_text) {
                        2_800
                    } else if self.settings.dive_mode {
                        2_600
                    } else {
                        executor::voice_done_display_ms(
                            &display_text,
                            self.settings.dn_voice_enabled,
                        )
                    };
                    let next_steps = if self.settings.dive_mode {
                        Vec::new()
                    } else {
                        match steps {
                            Some(s) => s,
                            None if is_listen_or_transcribe => Vec::new(),
                            None if is_thinking && !display_text.trim().is_empty() => Vec::new(),
                            None => {
                                if let PopupState::Voice { steps: prev_steps, .. } = &self.popup {
                                    prev_steps.clone()
                                } else {
                                    Vec::new()
                                }
                            }
                        }
                    };
                    let realtime_active = self.svc.realtime_live.is_active();
                    self.popup = PopupState::Voice {
                        status: status.clone(),
                        text: display_text,
                        transcript: next_transcript,
                        rms: prev_rms,
                        steps: next_steps,
                        live: self.voice_live || realtime_active,
                        expires_at_ms: if realtime_active {
                            0
                        } else if is_terminal {
                            now_ms
                                + if self.voice_live {
                                    done_ttl + if self.settings.dive_mode { 400 } else { 2_000 }
                                } else {
                                    done_ttl
                                }
                        } else {
                            // Never auto-dismiss while listening, transcribing, thinking, executing, or speaking.
                            0
                        },
                    };
                }
            }
            UiEvent::VoiceRms(bars) => {
                self.voice_rms = bars;
                if let PopupState::Voice { rms, live, .. } = &mut self.popup {
                    *rms = bars;
                    *live = self.voice_live;
                }
                if self.settings_state.mic_testing {
                    self.settings_state.mic_test_raw_rms = bars;
                }
            }
            UiEvent::VoiceLiveActive(live) => {
                self.voice_live = live;
                if !live {
                    self.voice_rms = [0.0; 5];
                }
                if let PopupState::Voice { live: l, .. } = &mut self.popup {
                    *l = live;
                }
                if !live {
                    self.svc.voice.release_idle_memory();
                    self.pending_cache_trim = true;
                    std::thread::spawn(|| {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                        system::trim_process_working_set();
                    });
                }
            }
            UiEvent::VoiceMicTestResult { ok: _, text } => {
                self.settings_state.mic_testing = false;
                self.settings_state.mic_test_rms = [0.0; 5];
                self.settings_state.mic_test_raw_rms = [0.0; 5];
                self.settings_state.mic_test_finished_ms = now_ms;
                self.settings_state.mic_test_msg = text;
            }
            UiEvent::WhisperDownloadPrompt => {
                self.voice_live = false;
                self.popup = PopupState::WhisperSetup {
                    expires_at_ms: now_ms + 15_000,
                };
            }
            UiEvent::WhisperDownloadProgress {
                stage,
                downloaded_mb,
                total_mb,
                pct,
            } => {
                self.settings_state.whisper_dl_active = true;
                self.settings_state.whisper_dl_stage = stage;
                self.settings_state.whisper_dl_mb = downloaded_mb;
                self.settings_state.whisper_dl_total_mb = total_mb;
                self.settings_state.whisper_dl_pct = pct;
                self.settings_state.whisper_dl_msg.clear();
            }
            UiEvent::WhisperDownloadDone { ok, msg } => {
                self.settings_state.whisper_dl_active = false;
                self.settings_state.whisper_dl_stage.clear();
                self.settings_state.whisper_dl_pct = if ok { 1.0 } else { 0.0 };
                self.settings_state.whisper_dl_msg = msg.clone();
                self.settings_state.refresh_whisper_cache();
                if ok {
                    if matches!(self.popup, PopupState::WhisperSetup { .. }) {
                        self.popup = PopupState::None;
                    }
                    let mut m = Map::new();
                    m.insert("dnSttEnabled".to_string(), Value::Bool(true));
                    self.svc.store.patch_settings(Some(&self.svc.ui), m);
                }
                crate::backend::logfile::append(&format!(
                    "[whisper-dl] done ok={} available={} msg={}",
                    ok,
                    crate::voice::whisper::is_available(),
                    msg
                ));
            }

            UiEvent::AskResponse {
                run_id,
                ok,
                text,
                proposal,
            } => {
                if let PopupState::Ask {
                    run_id: cur_id,
                    loading,
                    ok: cur_ok,
                    answer,
                    proposal: cur_prop,
                    ..
                } = &mut self.popup
                {
                    if *cur_id == run_id {
                        *loading = false;
                        *cur_ok = ok;
                        let celebrate = ok && !text.trim().is_empty();
                        *answer = text;
                        *cur_prop = proposal;
                        if celebrate {
                            self.popup_state.ask_celebrate_until_ms = now_ms + 1_350;
                            self.comp_state.laugh_until_ms = now_ms + 1_350;
                        }
                    }
                }
            }
            UiEvent::TranslateResult {
                req_id,
                ok,
                translated,
                detected_lang,
                provider,
            } => {
                if let PopupState::Translate {
                    req_id: cur_id,
                    loading,
                    ok: cur_ok,
                    output,
                    detected_lang: cur_det,
                    provider: cur_prov,
                    ..
                } = &mut self.popup
                {
                    if *cur_id == req_id {
                        *loading = false;
                        *cur_ok = ok;
                        *output = translated;
                        *cur_det = detected_lang;
                        *cur_prov = provider;
                        self.popup_state.translate_out_scroll.offset = 0.0;
                    }
                }
            }

            UiEvent::ConvoThinking(t) => {
                self.convo_thinking = t;
                if t || !self.convo_live_running {
                    self.convo_live_cmd.clear();
                    self.convo_live_running = false;
                    self.convo_live_ok = None;
                }
            }
            UiEvent::ConvoHarnessStep { cmd, running, ok } => {
                self.convo_live_cmd = cmd;
                self.convo_live_running = running;
                self.convo_live_ok = ok;
            }
            UiEvent::NetworkChanged { connected } => {
                if !connected && !self.settings.dnd && !self.is_assistant_overlay_active() {
                    self.popup = PopupState::Offline {
                        expires_at_ms: now_ms + 10_000,
                    };
                } else if connected && matches!(self.popup, PopupState::Offline { .. }) {
                    // Back online: retire the offline banner right away.
                    self.popup = PopupState::None;
                }
            }

            UiEvent::ConvoAiDoneNotification { title, body } => {
                if !self.settings.dnd && !self.is_assistant_overlay_active() {
                    self.popup = PopupState::Notif {
                        payload: crate::events::NotifPayload {
                            app: "SelaBar AI".to_string(),
                            title,
                            body,
                            ..Default::default()
                        },
                        replying: false,
                        expires_at_ms: now_ms + 8000,
                    };
                }
            }

            UiEvent::RouterModelsResult {
                provider,
                ok,
                models,
                msg,
            } => {
                self.settings_state.ai_testing = false;
                if ok {
                    self.settings_state.act_ai_save_test.finish_ok(now_ms);
                } else {
                    self.settings_state.act_ai_save_test.finish_err(msg.clone(), now_ms);
                }
                match provider.as_str() {
                    "gemini" => {
                        if !models.is_empty() {
                            self.settings_state.gemini_models = models;
                        }
                    }
                    "openai" => {
                        if !models.is_empty() {
                            self.settings_state.openai_models = models;
                        }
                    }
                    _ => {
                        if !models.is_empty() {
                            self.settings_state.router_models = models;
                        }
                    }
                }
                self.settings_state.router_msg = msg;
            }
            UiEvent::OpenBotProbeResult { ok, agents, message } => {
                self.settings_state.openbot_testing = false;
                if ok {
                    self.settings_state.act_openbot_refresh.finish_ok(now_ms);
                } else {
                    self.settings_state.act_openbot_refresh.finish_err(message.clone(), now_ms);
                }
                self.settings_state.openbot_online = Some(ok);
                self.settings_state.openbot_agents = agents;
                self.settings_state.openbot_msg = message;
                let port = self.settings.bridge_server_port;
                let ui = self.svc.ui.clone();
                self.svc.rt.spawn_blocking(move || {
                    let ws = crate::backend::integrations::read_openbot_workspace();
                    let _ = crate::backend::integrations::read_openbot_mcp_connected(port);
                    ui.send(UiEvent::OpenBotWorkspaceLoaded {
                        agents: ws.agents,
                        channels: ws.channels,
                    });
                });
            }
            UiEvent::OpenBotWorkspaceLoaded { agents, channels } => {
                self.settings_state.ob_workspace_agents = agents.clone();
                self.settings_state.ob_workspace_channels = channels.clone();
                self.settings_state.ob_mcp_detected =
                    crate::backend::integrations::read_openbot_mcp_connected(
                        self.settings.bridge_server_port,
                    );
                self.convo_state.apply_openbot_workspace(
                    agents,
                    channels,
                    self.settings.openbot_enabled,
                    &self.settings.openbot_agent_id,
                    &self.svc,
                );
            }
            UiEvent::OpenBotHistoryLoaded {
                target_key,
                messages,
            } => {
                self.convo_state.ob_messages.insert(target_key, messages);
                self.convo_state.scroll_pending_bottom = true;
            }
            UiEvent::OpenBotReplyArrived {
                target_key,
                message,
            } => {
                self.convo_state
                    .ob_messages
                    .entry(target_key)
                    .or_default()
                    .push(message);
                self.convo_state.scroll_pending_bottom = true;
            }
            UiEvent::OpenBotTurnFinished { target_key, error } => {
                if self.convo_state.ob_thinking_key.as_deref() == Some(target_key.as_str()) {
                    self.convo_state.ob_thinking_key = None;
                }
                if let Some(err) = error {
                    self.convo_state.ob_error = err;
                }
            }
            UiEvent::AiWorkspaceDirPicked(dir) => {
                self.settings_state.ai_dir_inp.set_text(&dir);
                let mut m = serde_json::Map::new();
                m.insert("aiWorkspaceDir".to_string(), serde_json::Value::String(dir));
                self.svc.store.patch_settings(Some(&self.svc.ui), m);
            }
            UiEvent::AgentHooksSynced { ok: _, message } => {
                self.settings_state.hooks_syncing = false;
                self.settings_state.hooks_msg = message;
                let st = crate::backend::agent_hooks::inspect_agent_hooks_status();
                self.settings_state.hooks_status = st.summary_line();
                self.settings_state.hooks_detail = st;
            }
            UiEvent::LocalTtsRescanned { count: _, message } => {
                self.settings_state.local_tts_msg = message;
                self.settings_state.act_local_tts_scan.finish_ok(now_ms);
            }
            UiEvent::SoulMdReloaded {
                text,
                date_str,
                ok,
                err,
            } => {
                if ok {
                    self.settings_state.soul_inp.set_text(&text);
                    self.settings_state.soul_date_str = date_str;
                    self.settings_state.soul_msg = crate::state::tr(
                        self.settings.is_id(),
                        "SOUL.md reloaded.",
                        "SOUL.md dimuat ulang.",
                    )
                    .to_string();
                    self.settings_state.act_soul_reload.finish_ok(now_ms);
                } else {
                    self.settings_state.soul_msg = err.clone();
                    self.settings_state.act_soul_reload.finish_err(err, now_ms);
                }
            }
            UiEvent::LocalTtsDirPicked(dir) => {
                self.settings_state.local_tts_dir_inp.set_text(&dir);
                let mut m = serde_json::Map::new();
                m.insert("localTtsDir".to_string(), serde_json::Value::String(dir.clone()));
                self.svc.store.patch_settings(Some(&self.svc.ui), m);
                let vm = std::sync::Arc::clone(&self.svc.voice);
                let u = self.svc.ui.clone();
                self.svc.rt.spawn_blocking(move || {
                    crate::voice::local_tts::set_custom_tts_dir(&dir);
                    let count = vm.rescan_local_tts();
                    u.send(UiEvent::LocalTtsRescanned {
                        count,
                        message: format!("Scan selesai: {} model TTS lokal ditemukan.", count),
                    });
                });
            }
            UiEvent::GcalAuthLinkReady { url, auto_opened } => {
                self.settings_state.gcal_auth_url = url;
                self.settings_state.act_gcal_connect.finish_ok(now_ms);
                self.settings_state.gcal_msg = if auto_opened {
                    "Browser dibuka. Kamu juga bisa salin link di bawah ke browser lain.".to_string()
                } else {
                    "Link login disalin! Tempel di browser pilihanmu, pilih akun Google, lalu Allow."
                        .to_string()
                };
            }
            UiEvent::GcalAuthDone { ok, email: _, message } => {
                self.settings_state.gcal_busy = false;
                self.settings_state.gcal_auth_url.clear();
                self.settings_state.gcal_auth_cancel = None;
                if ok {
                    self.settings_state.act_gcal_connect.finish_ok(now_ms);
                    self.cal_state.syncing = true;
                } else {
                    self.settings_state.act_gcal_connect.finish_err(message.clone(), now_ms);
                }
                self.settings_state.gcal_msg = message;
            }
            UiEvent::GcalSyncDone { ok, count: _, message } => {
                self.settings_state.gcal_busy = false;
                if ok {
                    self.settings_state.act_gcal_sync.finish_ok(now_ms);
                } else {
                    self.settings_state.act_gcal_sync.finish_err(message.clone(), now_ms);
                }
                self.cal_state.syncing = false;
                self.cal_state.sync_ok = ok;
                self.cal_state.sync_status = if ok { String::new() } else { message.clone() };
                if !ok
                    || self.settings_state.gcal_msg.is_empty()
                    || self.settings_state.gcal_msg.starts_with("Menyinkron")
                    || self.settings_state.gcal_msg.starts_with("Syncing")
                    || self.settings_state.gcal_msg.starts_with("Sinkron")
                {
                    self.settings_state.gcal_msg = message;
                }
            }
            UiEvent::OpenIntegrationSettings { target, open_guide } => {
                match target.to_ascii_lowercase().as_str() {
                    "gcal" | "google" | "gmail" | "calendar" => {
                        self.request_open_settings(Some(SettingsSection::Integrations));
                        self.settings_state.selected_integration =
                            Some(crate::ui::tabs::settings::IntegrationPanel::GoogleCalendar);
                        if open_guide {
                            self.settings_state.gcal_show_guide = true;
                        }
                    }
                    "openbot" => {
                        self.request_open_settings(Some(SettingsSection::Integrations));
                        self.settings_state.selected_integration =
                            Some(crate::ui::tabs::settings::IntegrationPanel::OpenBot);
                    }
                    "assistant" | "apikey" | "soul" => {
                        self.request_open_settings(Some(SettingsSection::Assistant));
                    }
                    _ => {
                        self.request_open_settings(Some(SettingsSection::Integrations));
                        self.settings_state.selected_integration = None;
                    }
                }
            }
            UiEvent::UpdateCheckDone { manual, outcome } => {
                self.settings_state.update_checking = false;
                match outcome {
                    crate::backend::updater::UpdateCheckOutcome::UpdateAvailable(info) => {
                        if manual {
                            self.settings_state.act_update_check.finish_ok(now_ms);
                        }
                        crate::backend::logfile::append(&format!(
                            "[updater] update available: v{} ({})",
                            info.version, info.asset_name
                        ));
                        self.settings_state.update_status =
                            format!("New version v{} available on GitHub.", info.version);
                        self.settings_state.update_info = Some(info.clone());
                        self.update_available = Some(info.clone());
                        if self.last_notified_update_version != info.version {
                            self.last_notified_update_version = info.version.clone();
                            let is_id = self.settings.is_id();
                            let title = format!("SelaBar v{}", info.version);
                            let already_listed = self.notifs.iter().any(|n| {
                                n.launch == "selabar://update" && n.title == title
                            });
                            if !already_listed {
                                let mut next = self.notifs.clone();
                                next.insert(
                                    0,
                                    NotifEntry {
                                        app: "SelaBar".to_string(),
                                        raw_app: "SelaBar".to_string(),
                                        title,
                                        body: crate::state::tr(
                                            is_id,
                                            "New update is available on GitHub — click Open to install.",
                                            "Update baru tersedia di GitHub — klik Open untuk memasang.",
                                        )
                                        .to_string(),
                                        launch: "selabar://update".to_string(),
                                        profile: String::new(),
                                        site: String::new(),
                                        chat: String::new(),
                                        jid: String::new(),
                                        logo: String::new(),
                                        at: now_unix_ms(),
                                        read: false,
                                        actions: Vec::new(),
                                        inputs: Vec::new(),
                                    },
                                );
                                if next.len() > 50 {
                                    next.truncate(50);
                                }
                                if let Ok(v) = serde_json::to_value(next) {
                                    self.svc.store.set(Some(&self.svc.ui), "dnNotifList", v);
                                }
                            }
                            if !manual
                                && !self.settings.dnd
                                && !self.is_voice_busy()
                                && !self.is_assistant_overlay_active()
                                && matches!(self.popup, PopupState::None)
                            {
                                self.popup = PopupState::UpdateAvailable {
                                    info,
                                    expires_at_ms: now_ms + 14_000,
                                };
                            }
                        }
                    }
                    crate::backend::updater::UpdateCheckOutcome::UpToDate { current, latest } => {
                        self.update_available = None;
                        self.settings_state.update_info = None;
                        if manual {
                            self.settings_state.act_update_check.finish_ok(now_ms);
                            self.settings_state.update_status =
                                format!("Up to date (v{}, latest v{}).", current, latest);
                        } else {
                            self.settings_state.update_status.clear();
                        }
                    }
                    crate::backend::updater::UpdateCheckOutcome::Offline => {
                        if manual {
                            let msg = crate::state::tr(
                                self.settings.is_id(),
                                "No internet connection to check for updates.",
                                "Tidak ada koneksi internet untuk memeriksa pembaruan.",
                            );
                            self.settings_state.act_update_check.finish_err(msg, now_ms);
                            self.settings_state.update_status = msg.to_string();
                        }
                    }
                    crate::backend::updater::UpdateCheckOutcome::Error(err) => {
                        crate::backend::logfile::append(&format!("[updater] check failed: {}", err));
                        if manual {
                            self.settings_state.act_update_check.finish_err(err.clone(), now_ms);
                            self.settings_state.update_status = err;
                        }
                    }
                }
            }
            UiEvent::UpdateDownloadDone { ok, msg } => {
                self.settings_state.update_downloading = false;
                self.settings_state.update_status = msg;
                if ok {
                    crate::backend::logfile::append("[updater] installer spawned cleanly");
                }
            }
            UiEvent::OpenUpdateSettings => {
                self.popup = PopupState::None;
                self.request_open_settings(Some(SettingsSection::General));
            }

            UiEvent::BatteryUpdated(b) => {
                let changed = (self.battery.level - b.level).abs() >= 0.005
                    || self.battery.charging != b.charging
                    || self.battery.supported != b.supported;
                self.battery = b;
                needs_redraw = changed;
            }
            UiEvent::LiveUsageUpdated(u) => {
                self.live_usage = u;
                needs_redraw = self.is_open
                    && !self.popup.is_active()
                    && self.active_tab == ActiveTab::Glance
                    && self.settings.show_status;
            }
            UiEvent::AiLimitsUpdated(items) => {
                let changed = self.ai_limits != items;
                let was_refreshing = self.settings_state.act_ai_usage_refresh.is_running();
                if was_refreshing {
                    self.settings_state.act_ai_usage_refresh.finish_ok(now_ms);
                }
                self.ai_limits = items;
                needs_redraw = (changed || was_refreshing)
                    && ((self.is_open
                        && !self.popup.is_active()
                        && self.active_tab == ActiveTab::Glance
                        && self.settings.show_ai_usage)
                        || self.settings_window_open);
            }
            UiEvent::PhotoPicked(val) => {
                self.custom_photo = val.clone();
                self.svc.store.set(Some(&self.svc.ui), "photo", Value::String(val));
                let mut m = Map::new();
                m.insert("avatar".to_string(), Value::String("photo".to_string()));
                self.svc.store.patch_settings(Some(&self.svc.ui), m);
            }
            UiEvent::CaptureStatus(msg) => {
                if let PopupState::Capture { status_msg, .. } = &mut self.popup {
                    *status_msg = msg;
                }
            }
            UiEvent::SetClickThrough(_) => {
                needs_redraw = false;
            }
            UiEvent::HotkeyFinishPtt => {
                if self.svc.voice.is_recording() {
                    self.svc.voice.finish_recording();
                } else if self.voice_live && self.svc.voice.is_speaking() {
                    self.svc.voice.stop_speech();
                    executor::start_voice_session(self.svc.clone(), PttMode::Command, true);
                }
            }
            UiEvent::AskHarnessStep {
                run_id,
                step_label,
                cmd_display,
                done,
                ok,
            } => {
                if let PopupState::Ask {
                    run_id: cur_id,
                    harness_cmd,
                    harness_running,
                    harness_ok,
                    ..
                } = &mut self.popup
                {
                    if *cur_id == run_id {
                        *harness_cmd = cmd_display.unwrap_or(step_label);
                        *harness_running = !done;
                        *harness_ok = if done { Some(ok) } else { None };
                    }
                }
            }
            UiEvent::AskInlineApproval { run_id, req } => {
                if let PopupState::Ask {
                    run_id: cur_id,
                    inline_approval,
                    ..
                } = &mut self.popup
                {
                    if *cur_id == run_id {
                        *inline_approval = Some(req);
                    }
                }
            }
            UiEvent::IncomingCallDetected(mut payload) => {
                if !self.settings.dnd
                    && !self.is_assistant_overlay_active()
                    && !matches!(&self.popup, PopupState::Notif { payload: p, .. } if p.is_call)
                {
                    payload.is_call = true;
                    if payload.body.trim().is_empty() {
                        payload.body = format!("Incoming call • {}", payload.app);
                    }
                    self.popup = PopupState::Notif {
                        payload,
                        replying: false,
                        expires_at_ms: now_ms + 12_000,
                    };
                }
            }
            UiEvent::NotifRemoved(id) => {
                if let PopupState::Notif {
                    payload,
                    replying: false,
                    ..
                } = &self.popup
                {
                    if payload.id == id {
                        self.popup = PopupState::None;
                    }
                }
            }
            UiEvent::IncomingCallDismissed => {
                if let PopupState::Notif {
                    payload,
                    replying: false,
                    ..
                } = &self.popup
                {
                    if payload.is_call {
                        self.popup = PopupState::None;
                    }
                }
            }
            UiEvent::WeatherUpdated(w) => {
                if w.error.is_empty() {
                    if w.auto_detected {
                        self.weather_cache.insert(String::new(), w.clone());
                    } else {
                        let k = self.settings.weather_location.trim().to_lowercase();
                        if !k.is_empty() {
                            self.weather_cache.insert(k, w.clone());
                        }
                    }
                }
                self.weather = Some(w);
                needs_redraw = (self.is_open && self.active_tab == ActiveTab::Glance)
                    || self.settings_window_open;
            }
            UiEvent::WeatherCitySnapshot { key, snapshot } => {
                let active_key = self.settings.weather_location.trim().to_lowercase();
                if snapshot.error.is_empty() || !self.weather_cache.contains_key(&key) {
                    self.weather_cache.insert(key.clone(), snapshot.clone());
                }
                if key == active_key && snapshot.error.is_empty() {
                    self.weather = Some(snapshot);
                }
                needs_redraw = (self.is_open && self.active_tab == ActiveTab::Glance)
                    || self.settings_window_open;
            }
            UiEvent::WeatherCitySearchResult {
                query,
                results,
                error: _,
            } => {
                self.settings_state.weather_search_busy = false;
                if self
                    .settings_state
                    .weather_loc_inp
                    .text
                    .trim()
                    .eq_ignore_ascii_case(&query)
                {
                    self.settings_state.weather_search_results = results;
                }
                needs_redraw = self.settings_window_open
                    || (self.is_open && self.active_tab == ActiveTab::Settings);
            }
            UiEvent::PhoneShareUpdated(s) => {
                let newly_asking = !s.asking.is_empty() && self.phone_share.asking.is_empty();
                self.phone_share = s;
                if newly_asking && !self.is_assistant_overlay_active() {
                    self.tucked = false;
                    self.is_open = true;
                    self.active_tab = ActiveTab::Files;
                    self.files_state.sub = FilesSubTab::Files;
                    self.files_state.phone_open = true;
                    self.close_after_ms = None;
                    self.last_interaction_ms = now_ms;
                }
            }
            UiEvent::PhoneFileReceived { filename, path } => {
                let is_id = self.settings.is_id();
                self.tucked = false;
                self.hardware_moment = Some(HardwareMoment {
                    kind: "phone_in".into(),
                    name: filename.clone(),
                    detail: if is_id { "Masuk ✓" } else { "Received ✓" }.into(),
                    accent: Color::rgb(52, 211, 153),
                    expires_at_ms: now_ms + 3_200,
                });
                self.files_state.phone_arrived_path = Some(path);
                self.files_state.phone_arrived_name = filename;
                self.files_state.phone_arrived_at_ms = now_ms;
                self.files_state.phone_arrived_until_ms = now_ms + 3_600;
                self.files_state.scroll.target = 0.0;
                self.comp_state.laugh_until_ms = now_ms + 1_200;
                self.last_interaction_ms = now_ms;
                needs_redraw = true;
            }
            UiEvent::RevealRequested => {
                self.tucked = false;
                if !self.popup.is_active() {
                    self.is_open = true;
                    self.close_after_ms = None;
                    self.last_interaction_ms = now_ms;
                }
            }
            UiEvent::OutsideClick => {
                let mut changed = false;
                if self.hits.focused_input.take().is_some() {
                    changed = true;
                }
                if self.settings_state.recording_hotkey.take().is_some() {
                    self.settings_state.hotkey_err.clear();
                    self.svc.voice.hotkeys.set_paused(false);
                    changed = true;
                }
                if self.settings_state.voice_dropdown_open {
                    self.settings_state.voice_dropdown_open = false;
                    changed = true;
                }
                if self.settings_state.realtime_voice_dropdown_open {
                    self.settings_state.realtime_voice_dropdown_open = false;
                    changed = true;
                }
                if self.home_state.time_picker_open {
                    self.home_state.time_picker_open = false;
                    changed = true;
                }
                if self.convo_state.sessions_open {
                    self.convo_state.sessions_open = false;
                    changed = true;
                }
                if self.is_open
                    && !self.pinned
                    && !self.popup.is_active()
                    && !self.files_drag_over
                    && !(self.active_tab == ActiveTab::Conversation
                        && (self.convo_thinking || self.convo_live_running))
                {
                    self.is_open = false;
                    self.home_state.weather_expanded = false;
                    self.close_after_ms = None;
                    changed = true;
                }
                needs_redraw = changed;
            }
            UiEvent::DisplaysChanged(list) => {
                self.settings_state.displays = list;
                if self.settings_state.act_disp_rescan.is_running() {
                    self.settings_state.act_disp_rescan.finish_ok(now_ms);
                }
                needs_redraw = self.settings_window_open;
            }
            UiEvent::FollowDisplayChanged(_) => {
                needs_redraw = false;
            }
            UiEvent::WindowBoundsResynced | UiEvent::RequestRedraw => {}
            UiEvent::GuideOverlaySet(steps) => {
                self.svc.guide_overlay.ensure_window_started(self.svc.ui.clone());
                self.svc.guide_overlay.set_steps(steps);
                needs_redraw = false;
            }
            UiEvent::GuideOverlayClear => {
                self.svc.guide_overlay.clear();
                needs_redraw = false;
            }
            UiEvent::GuideStepCompleted { .. } => {
                self.comp_state.laugh_until_ms = now_ms + 1_100;
                needs_redraw = true;
            }
            UiEvent::RealtimeLiveState {
                active,
                provider,
                status,
                transcript,
            } => {
                // Drop stale queued `active: true` events after the user has already stopped Live Voice
                // so a stopped session can NEVER resurrect in the background (e.g. during Google Meet).
                if active && !self.svc.realtime_live.is_active() {
                    self.voice_live = false;
                    return false;
                }
                self.voice_live = active;
                if matches!(self.popup, PopupState::Ask { .. } | PopupState::Translate { .. }) {
                    needs_redraw = false;
                } else if !active
                    && (status.trim().is_empty()
                        || status.eq_ignore_ascii_case("idle")
                        || status.eq_ignore_ascii_case("Sesi suara selesai."))
                {
                    if let PopupState::Voice { .. } = self.popup {
                        self.popup = PopupState::None;
                    }
                    self.svc.voice.release_idle_memory();
                    self.pending_cache_trim = true;
                    self.flush_pending_approval(now_ms);
                } else {
                    let (prev_rms, prev_steps) = if let PopupState::Voice { rms, steps, .. } = &self.popup {
                        (*rms, steps.clone())
                    } else {
                        ([0.0; 5], Vec::new())
                    };
                    let st_low = status.trim().to_ascii_lowercase();
                    let is_err = st_low.starts_with("error")
                        || st_low.starts_with("gagal")
                        || st_low.contains("gagal:")
                        || st_low.contains("terputus")
                        || st_low.contains("404")
                        || st_low.contains("401")
                        || st_low.contains("429");
                    let is_speaking = st_low.starts_with("berbicara") || st_low.starts_with("speaking");
                    let is_running_tool = st_low.starts_with("menjalankan");
                    let is_thinking = is_running_tool
                        || st_low.starts_with("menghubungkan")
                        || st_low.starts_with("memproses")
                        || st_low.starts_with("menjawab")
                        || st_low.starts_with("thinking");
                    let is_listening = !is_err && !is_speaking && !is_thinking && active;

                    let prov_lbl = if provider.eq_ignore_ascii_case("openai") {
                        "OpenAI Realtime"
                    } else if provider.eq_ignore_ascii_case("gemini") {
                        "Gemini Live"
                    } else {
                        "Live Voice"
                    };
                    let display_text = if !transcript.trim().is_empty() {
                        transcript.clone()
                    } else if !status.trim().is_empty() {
                        format!("{} · {}", prov_lbl, status)
                    } else {
                        prov_lbl.to_string()
                    };
                    let popup_status = if is_err {
                        "error".to_string()
                    } else if !active {
                        "done".to_string()
                    } else if is_speaking {
                        "speaking".to_string()
                    } else if is_thinking {
                        "thinking".to_string()
                    } else {
                        "listening".to_string()
                    };
                    let next_steps = if is_listening || is_speaking || !active {
                        Vec::new()
                    } else if is_running_tool {
                        let lbl = status
                            .trim()
                            .trim_start_matches("Menjalankan:")
                            .trim_start_matches("Menjalankan")
                            .trim()
                            .trim_end_matches("...")
                            .trim()
                            .to_string();
                        if !prev_steps.is_empty() {
                            prev_steps
                        } else {
                            vec![crate::events::VoiceStepStatus {
                                label: if lbl.is_empty() {
                                    "Menjalankan aksi...".to_string()
                                } else {
                                    lbl
                                },
                                state: crate::events::StepProgress::Active,
                            }]
                        }
                    } else {
                        prev_steps
                    };
                    self.popup = PopupState::Voice {
                        status: popup_status,
                        text: display_text,
                        transcript,
                        rms: prev_rms,
                        steps: next_steps,
                        live: active,
                        expires_at_ms: if active {
                            0
                        } else if is_err {
                            now_ms + 6_500
                        } else {
                            now_ms + 3_500
                        },
                    };
                }
            }
            UiEvent::DexterDownloadProgress {
                stage,
                downloaded_mb,
                total_mb,
                pct,
            } => {
                self.settings_state.dexter_dl_active = true;
                self.settings_state.dexter_dl_stage = stage;
                self.settings_state.dexter_dl_mb = downloaded_mb;
                self.settings_state.dexter_dl_total_mb = total_mb;
                self.settings_state.dexter_dl_pct = pct;
                self.settings_state.dexter_dl_msg.clear();
                needs_redraw = self.settings_window_open
                    || (self.is_open && self.active_tab == ActiveTab::Settings);
            }
            UiEvent::DexterDownloadFinished { ok, msg } => {
                self.settings_state.dexter_dl_active = false;
                self.settings_state.dexter_dl_stage.clear();
                self.settings_state.dexter_dl_pct = if ok { 1.0 } else { 0.0 };
                self.settings_state.dexter_dl_msg = msg;
                if ok {
                    self.settings_state.dexter_status_loaded = false;
                    // Auto-enable Dexter-1 0.8B right after 1-click install completes!
                    let mut patch = serde_json::Map::new();
                    patch.insert("dexterEnabled".to_string(), serde_json::Value::Bool(true));
                    patch.insert("dexterAutoStart".to_string(), serde_json::Value::Bool(true));
                    self.svc.store.patch_settings(Some(&self.svc.ui), patch);
                }
                needs_redraw = self.settings_window_open
                    || (self.is_open && self.active_tab == ActiveTab::Settings);
            }
            UiEvent::DexterStatusUpdated(snap) => {
                let reachable = snap.server_reachable;
                let starting = snap.server_starting;
                let status_msg = snap.status_msg.clone();
                if reachable || !starting {
                    self.settings_state.dexter_probe_msg.clear();
                }
                if self.settings_state.act_dexter_refresh.is_running() {
                    self.settings_state.act_dexter_refresh.finish_ok(now_ms);
                }
                if self.settings_state.act_dexter_probe.is_running() {
                    if reachable {
                        self.settings_state.act_dexter_probe.finish_ok(now_ms);
                    } else {
                        self.settings_state.act_dexter_probe.finish_err(status_msg.clone(), now_ms);
                    }
                }
                if self.settings_state.act_dexter_start_stop.is_running() && !starting {
                    if reachable || status_msg.contains("dihentikan") || status_msg.contains("stopped") || status_msg.is_empty() {
                        self.settings_state.act_dexter_start_stop.finish_ok(now_ms);
                    } else {
                        self.settings_state.act_dexter_start_stop.finish_err(status_msg, now_ms);
                    }
                }
                self.settings_state.dexter_status = snap;
                self.settings_state.dexter_status_loaded = true;
                needs_redraw = self.settings_window_open
                    || (self.is_open && self.active_tab == ActiveTab::Settings);
            }
            UiEvent::AiKillSwitchTriggered => {
                crate::logic::executor::trigger_emergency_kill_switch(&self.svc);
                self.voice_live = false;
                self.convo_thinking = false;
                self.popup_state.next_run_id += 1;
                match &mut self.popup {
                    PopupState::Voice { .. } | PopupState::Approval { .. } => {
                        self.popup = PopupState::None;
                    }
                    PopupState::Ask {
                        run_id,
                        loading,
                        harness_running,
                        harness_cmd,
                        harness_ok,
                        inline_approval,
                        ..
                    } => {
                        *run_id = self.popup_state.next_run_id;
                        *loading = false;
                        *harness_running = false;
                        if !harness_cmd.is_empty() && harness_ok.is_none() {
                            *harness_ok = Some(false);
                        }
                        *inline_approval = None;
                    }
                    _ => {}
                }
                self.hardware_moment = Some(HardwareMoment {
                    kind: "ai_stop".to_string(),
                    name: "AI dihentikan".to_string(),
                    detail: "Esc×2".to_string(),
                    accent: Color::rgb(251, 191, 36),
                    expires_at_ms: now_ms + 1_800,
                });
            }
        }
        needs_redraw
    }

    fn on_idle_tick(&mut self, now_ms: u64) -> bool {
        self.last_now_ms = now_ms;
        let had_popup = self.popup.is_active();
        let had_moment = self.hardware_moment.is_some();
        let had_focus_sec = self.focus_remaining_sec;

        if let Some(secs) = whole_seconds_since(&mut self.last_sec_wall_ms, now_ms) {
            self.tick_1s(now_ms, secs);
        }

        if let Some(m) = &self.hardware_moment {
            if now_ms >= m.expires_at_ms {
                self.hardware_moment = None;
            }
        }
        if self.popup.is_expired(now_ms) {
            self.popup = PopupState::None;
        }
        self.flush_pending_approval(now_ms);

        let cur_min = chrono::Local::now().timestamp() / 60;
        let minute_changed = cur_min != self.last_clock_minute;

        let fully_idle = !self.is_open
            && !self.popup.is_active()
            && !self.voice_live
            && !self.svc.voice.is_recording()
            && !self.svc.voice.is_speaking()
            && !self.convo_thinking;
        let trim_due = if fully_idle {
            let idle_start = *self.idle_since_ms.get_or_insert(now_ms);
            !self.idle_trimmed && now_ms.saturating_sub(idle_start) >= 10_000
        } else {
            false
        };

        minute_changed
            || trim_due
            || self.popup.is_active() != had_popup
            || self.hardware_moment.is_some() != had_moment
            || (self.focus_running && self.focus_remaining_sec != had_focus_sec)
            || self.close_after_ms.is_some()
            || self.pending_open_settings
            || !self.pending_approvals.is_empty()
            || (self.settings.notch_style == "glass"
                && self.liquid_glass.needs_idle_refresh(now_ms))
    }

    fn predicted_dirty_bottom(&self, canvas_h: f32) -> f32 {
        if !self.is_open
            && !self.popup.is_active()
            && self.sp_h.pos <= 36.0
            && self.sp_h.vel.abs() < 0.5
        {
            let bottom: f32 = if self.settings.is_island() { 76.0 } else { 64.0 };
            bottom.min(canvas_h)
        } else {
            canvas_h
        }
    }

    fn render(
        &mut self,
        d2d: &mut D2dEngine,
        input: &UiInput,
        canvas_w: f32,
        _canvas_h: f32,
        scale: f32,
    ) -> FrameDirectives {
        self.last_now_ms = input.now_ms;
        if input.mouse_inside {
            self.pointer_x = input.mouse_x;
            self.pointer_y = input.mouse_y;
        }
        let interacted_now = input.left_pressed
            || input.right_pressed
            || !input.keys.is_empty()
            || !input.chars.is_empty()
            || input.wheel_y.abs() > 0.01;
        if interacted_now {
            self.last_interaction_ms = input.now_ms;
        }

        // Expire transient hardware moments & modal popup TTLs
        if let Some(m) = &self.hardware_moment {
            if input.now_ms >= m.expires_at_ms {
                self.hardware_moment = None;
            }
        }
        if input.mouse_inside {
            if let PopupState::Voice {
                status,
                expires_at_ms,
                ..
            } = &mut self.popup
            {
                let is_term = status.eq_ignore_ascii_case("done")
                    || status.eq_ignore_ascii_case("Selesai")
                    || status.eq_ignore_ascii_case("error")
                    || status.eq_ignore_ascii_case("Gagal");
                if is_term {
                    *expires_at_ms = (*expires_at_ms).max(input.now_ms + 3_000);
                }
            }
        }
        if self.popup.is_expired(input.now_ms) {
            self.popup = PopupState::None;
        }
        self.flush_pending_approval(input.now_ms);

        // 1-second timer tick for Focus countdown, lyrics index, and due calendar reminders
        if let Some(secs) = whole_seconds_since(&mut self.last_sec_wall_ms, input.now_ms) {
            self.tick_1s(input.now_ms, secs);
        }

        let is_popup = self.popup.is_active();
        let has_song = self.media.as_ref().map(|m| !m.title.is_empty()).unwrap_or(false);
        let playing_song = has_song && self.media.as_ref().map(|m| m.is_playing).unwrap_or(false);
        let companion_busy = playing_song
            || self.focus_running
            || self.voice_live
            || self.convo_thinking
            || self.convo_live_running
            || self.svc.voice.is_recording()
            || self.svc.voice.is_speaking()
            || matches!(
                self.popup,
                PopupState::Ask { .. }
                    | PopupState::Translate { .. }
                    | PopupState::Voice { .. }
                    | PopupState::Approval { .. }
            );
        let local_hour = chrono::Local::now().hour();
        let idle_ms = input.now_ms.saturating_sub(self.last_interaction_ms);
        let awake_override = input.now_ms < self.wake_until_ms;
        let companion_sleeping = should_companion_sleep(
            &self.settings.companion_mode,
            &self.settings.companion_sleeps,
            local_hour,
            idle_ms,
            awake_override,
            companion_busy,
        );
        let accent = if self.settings.album_tint {
            self.media
                .as_ref()
                .and_then(|m| m.accent_tint)
                .map(|(r, g, b)| Color::rgb(r, g, b))
                .unwrap_or_else(|| Color::from_hex(self.settings.accent_hex()))
        } else {
            Color::from_hex(self.settings.accent_hex())
        };
        let accent_rgb = [
            (accent.r * 255.0).round() as u8,
            (accent.g * 255.0).round() as u8,
            (accent.b * 255.0).round() as u8,
        ];

        // Compute closed strip snapshot + dynamic closed width
        let bat_pct = if self.battery.supported {
            Some((self.battery.level * 100.0).round() as u32)
        } else {
            None
        };
        let focus_progress = if self.focus_total_sec > 0 {
            1.0 - (self.focus_remaining_sec.min(self.focus_total_sec) as f32
                / self.focus_total_sec as f32)
        } else {
            0.0
        };
        let avatar_color = Color::from_hex(crate::state::avatar_hex(&self.settings.avatar));
        let closed_state = ClosedStripState {
            tucked: self.tucked,
            hovered: false,
            focus_running: self.focus_running,
            focus_remaining_sec: self.focus_remaining_sec,
            focus_total_sec: self.focus_total_sec,
            focus_progress,
            avatar_color,
            media: self
                .media
                .as_ref()
                .filter(|_| self.lyrics.show_player_state(has_song)),
            lyrics: &self.lyrics,
            closed_lyrics_enabled: self.settings.lyrics_on_closed,
            privacy: &self.privacy,
            battery_pct: bat_pct,
            battery_charging: self.battery.charging,
            hardware_moment: self.hardware_moment.as_ref(),
            moment_now_ms: input.now_ms,
            is_24h: self.settings.is_24h(),
        };

        // Target geometry dimensions (Notch top-flush vs Floating Dynamic Island)
        let is_island = self.settings.is_island();
        let is_ask_popup = matches!(self.popup, PopupState::Ask { .. });
        let use_island_shell = is_island;

        let mut island_base_h = 0.0_f32;
        if is_popup || !self.is_open || !is_island {
            self.island_dock_open = false;
        }

        let (target_w, target_h, target_y, target_br, target_ear) = if is_popup {
            let has_cont = self.active_interrupted().is_some();
            let (pw, ph) = popup_target_size(&self.popup, &self.popup_state, has_cont, d2d);
            let ear = if use_island_shell {
                0.0
            } else {
                match &self.popup {
                    PopupState::Ask { .. }
                    | PopupState::Translate { .. }
                    | PopupState::Voice { .. }
                    | PopupState::Welcome { .. } => 8.0,
                    _ => 0.0,
                }
            };
            let ty = if use_island_shell { 10.0 } else { 0.0 };
            let br = if use_island_shell && is_ask_popup && ph <= 56.0 {
                ph * 0.5
            } else if is_ask_popup {
                20.0
            } else if matches!(self.popup, PopupState::Translate { .. }) {
                if use_island_shell { 24.0 } else { 22.0 }
            } else if matches!(self.popup, PopupState::Welcome { .. }) {
                if use_island_shell { 26.0 } else { 24.0 }
            } else if use_island_shell {
                26.0
            } else {
                30.0
            };
            (pw, ph, ty, br, ear)
        } else if self.is_open {
            let (tw, th) = self.tab_target_size(d2d);
            let ty = if is_island { 10.0 } else { 0.0 };
            let br = if is_island { 28.0 } else { 30.0 };
            let base_island_h = (th - 20.0).clamp(146.0, 358.0);
            island_base_h = base_island_h;
            if is_island {
                let prev_w = self.sp_w.pos.max(120.0);
                let prev_x = (canvas_w - prev_w) * 0.5;
                let prev_y = self.sp_y.pos.max(0.0);
                let prev_bottom = prev_y + self.sp_h.pos.max(6.0);
                if self.island_dock_open {
                    let stay_band = Rect::new(
                        prev_x + 10.0,
                        prev_y + base_island_h - 26.0,
                        (prev_w - 20.0).max(80.0),
                        (prev_bottom + 10.0 - (prev_y + base_island_h - 26.0)).max(24.0),
                    );
                    self.island_dock_open =
                        input.mouse_inside && stay_band.contains(input.mouse_x, input.mouse_y);
                } else {
                    let trigger_band = Rect::new(
                        prev_x + 20.0,
                        prev_y + base_island_h - 22.0,
                        (prev_w - 40.0).max(80.0),
                        (prev_bottom + 8.0 - (prev_y + base_island_h - 22.0)).max(18.0),
                    );
                    self.island_dock_open =
                        input.mouse_inside && trigger_band.contains(input.mouse_x, input.mouse_y);
                }
            }
            let dock_extra_h = if is_island && self.island_dock_open {
                34.0
            } else {
                0.0
            };
            let adj_h = if is_island {
                base_island_h + dock_extra_h
            } else {
                th.min(392.0)
            };
            (tw.min((canvas_w - 32.0).max(560.0)), adj_h, ty, br, 0.0)
        } else if self.tucked {
            if is_island {
                // Flush 120x4px top-edge sliver so Chrome/browser tabs (y=5..38) stay 100% clickable
                (120.0, 4.0, 0.0, 2.0, 0.0)
            } else {
                (240.0, 6.0, 0.0, 3.0, 0.0)
            }
        } else {
            let cw = target_closed_width(d2d, &closed_state, is_island);
            if is_island {
                (cw.max(168.0), 30.0, 10.0, 15.0, 0.0)
            } else {
                (cw, 30.0, 0.0, 14.0, 8.0)
            }
        };

        // Animate springs
        let a1 = self.sp_w.step(target_w, input.dt);
        let a2 = self.sp_h.step(target_h, input.dt);
        let a3 = self.sp_br.step(target_br, input.dt);
        let a4 = self.sp_ear.step(target_ear, input.dt);
        let a5 = self.sp_y.step(target_y, input.dt);
        let spring_anim = a1 || a2 || a3 || a4 || a5;

        let cur_w = self.sp_w.pos.max(120.0);
        let cur_h = self.sp_h.pos.max(6.0);
        let cur_y = self.sp_y.pos.max(0.0);
        let notch_rect = Rect::new((canvas_w - cur_w) * 0.5, cur_y, cur_w, cur_h);

        self.hits.begin(input);
        let eff_ear = if use_island_shell { 0.0 } else { self.sp_ear.pos.max(0.0) };
        self.hits.add_shell_rect(Rect::new(
            notch_rect.x - eff_ear,
            if use_island_shell { 0.0 } else { notch_rect.y },
            notch_rect.w + eff_ear * 2.0,
            if use_island_shell { notch_rect.bottom() } else { notch_rect.h },
        ));

        let is_glass = self.settings.notch_style == "glass";
        let shown_open = is_popup || self.is_open;
        if !self.is_open || is_popup || self.active_tab != ActiveTab::Teleprompter {
            self.teleprompter_state.on_tab_inactive();
        }
        // Wait until the shell has settled closed (`cur_h <= 42`) before launching the gooey metaball
        // pop-out animation, so closing the notch doesn't swallow the liquid separation!
        let shell_settled_closed = !shown_open && !self.tucked && cur_h <= 42.0;
        if shown_open {
            self.sp_focus_sat_vis = Spring::new(0.0);
            self.sp_focus_sat_hover = Spring::new(0.0);
            self.focus_sat_hovered = false;
        }
        let focus_sat_target = if shell_settled_closed && self.focus_running && has_song {
            1.0
        } else {
            0.0
        };
        let sat_vis_anim = self
            .sp_focus_sat_vis
            .step_unit(focus_sat_target, input.dt, 95.0, 12.5);
        let sat_hov_target = if self.focus_sat_hovered && focus_sat_target > 0.5 {
            1.0
        } else {
            0.0
        };
        let sat_hov_anim = self
            .sp_focus_sat_hover
            .step_unit(sat_hov_target, input.dt, 155.0, 14.5);
        let focus_sat_anim = sat_vis_anim || sat_hov_anim;
        let mut teleprompter_pill_rect = Rect::default();
        let is_playing_song = has_song && self.media.as_ref().map(|m| m.is_playing).unwrap_or(false);
        let want_music_glow = self.settings.ambient_video
            && self.settings.show_music
            && self.is_open
            && !is_popup
            && is_playing_song
            && matches!(self.active_tab, ActiveTab::Glance | ActiveTab::Music);
        let target_music_glow = if want_music_glow {
            1.0
        } else if self.is_open
            && !is_popup
            && has_song
            && self.active_tab == ActiveTab::Music
            && (self.settings.ambient_video || self.settings.album_tint)
        {
            if is_playing_song { 0.85 } else { 0.55 }
        } else if self.settings.ambient_video
            && self.settings.show_music
            && self.is_open
            && !is_popup
            && has_song
            && matches!(self.active_tab, ActiveTab::Glance | ActiveTab::Music)
        {
            0.38
        } else {
            0.0
        };
        let glow_step = (input.dt * 1.4).clamp(0.01, 0.25);
        if self.music_glow_alpha < target_music_glow {
            self.music_glow_alpha = (self.music_glow_alpha + glow_step).min(target_music_glow);
        } else if self.music_glow_alpha > target_music_glow {
            self.music_glow_alpha = (self.music_glow_alpha - glow_step).max(target_music_glow);
        }
        let is_ai_popup = matches!(
            self.popup,
            PopupState::Ask { .. }
                | PopupState::Translate { .. }
                | PopupState::Voice { .. }
                | PopupState::WhisperSetup { .. }
                | PopupState::AgentCalendarAlert { .. }
                | PopupState::Approval { .. }
                | PopupState::Welcome { .. }
        );
        let is_chat_tab = self.is_open && !is_popup && self.active_tab == ActiveTab::Conversation;
        let glow = if self.voice_live || (is_chat_tab && self.convo_thinking) {
            0.75
        } else if is_ai_popup {
            0.62
        } else if self.settings.ambient_video && self.settings.album_tint && shown_open && has_song {
            0.68
        } else {
            0.0
        };
        let glass_backdrop = if is_glass {
            let shell_x = (notch_rect.x - eff_ear).floor();
            let shell_y = notch_rect.y.floor();
            let shell_w = (notch_rect.w + eff_ear * 2.0).ceil();
            let shell_h = notch_rect.h.ceil();
            let shell_rect = Rect::new(shell_x, shell_y, shell_w, shell_h);
            let spec = liquid_glass::GlassRenderSpec {
                shell_rect,
                body_inset_x: (notch_rect.x - shell_x).max(0.0),
                bottom_radius: self.sp_br.pos.max(2.0),
                is_island: use_island_shell,
                is_open: shown_open,
                win_x: input.win_x,
                win_y: input.win_y,
                scale,
                hover_x: input.mouse_inside.then_some(input.mouse_x),
                hover_y: input.mouse_inside.then_some(input.mouse_y),
            };
            if let Some((gw, gh, ggen, gbgra)) =
                self.liquid_glass
                    .update(spec, input.now_ms, spring_anim || shown_open)
            {
                d2d.update_dynamic_bgra(liquid_glass::LIQUID_GLASS_SLOT, gw, gh, ggen, gbgra);
                Some((liquid_glass::LIQUID_GLASS_SLOT, shell_rect))
            } else {
                None
            }
        } else {
            self.liquid_glass.release();
            None
        };
        d2d.draw_notch_shell(
            notch_rect,
            self.sp_br.pos.max(2.0),
            eff_ear,
            is_glass,
            glass_backdrop,
            shown_open,
            use_island_shell,
            accent,
            glow,
        );
        if self.music_glow_alpha > 0.004 {
            let glow_accent = self
                .media
                .as_ref()
                .and_then(|m| m.accent_tint)
                .map(|(r, g, b)| Color::rgb(r, g, b))
                .unwrap_or(accent);
            d2d.draw_music_ambient_glow(
                notch_rect,
                self.sp_br.pos.max(2.0),
                eff_ear,
                use_island_shell,
                glow_accent,
                input.now_ms as f32 / 1000.0,
                self.music_glow_alpha,
            );
        }
        if is_ai_popup {
            d2d.draw_ai_aurora_rim(
                notch_rect,
                self.sp_br.pos.max(2.0),
                eff_ear,
                use_island_shell,
                input.now_ms as f32 / 1000.0,
                false,
            );
        } else if is_chat_tab {
            d2d.draw_ai_aurora_rim(
                notch_rect,
                self.sp_br.pos.max(2.0),
                eff_ear,
                use_island_shell,
                input.now_ms as f32 / 1000.0,
                true,
            );
        }

        let mut want_escape = is_popup || self.svc.ask_ctrl.is_running();

        if is_popup {
            let active_interrupted = self
                .chat_sessions
                .iter()
                .find(|s| s.id == self.active_session_id)
                .or_else(|| self.chat_sessions.first())
                .and_then(|s| s.interrupted.clone());
            d2d.push_notch_clip(
                notch_rect,
                self.sp_br.pos.max(2.0),
                eff_ear,
                use_island_shell,
            );
            let pact = draw_popup(
                d2d,
                &mut self.hits,
                notch_rect,
                &mut self.popup,
                &mut self.popup_state,
                &self.settings,
                &self.custom_photo,
                accent,
                &self.privacy,
                active_interrupted.as_ref(),
                &mut self.comp_renderer,
                &mut self.comp_state,
                &self.svc,
                input,
            );
            d2d.pop_layer();
            if let Some(del_path) = pact.deleted_screenshot_path {
                let mut next_shelf = self.shelf.clone();
                let mut next_pins = self.pins.clone();
                let mut next_clips = self.clips.clone();
                let (s_chg, p_chg, c_chg) = purge_deleted_screenshot_state(
                    &mut next_shelf,
                    &mut next_pins,
                    &mut next_clips,
                    &del_path,
                    self.last_capture_at_ms,
                    now_unix_ms(),
                );
                self.files_state.file_info_cache.remove(&del_path);
                if s_chg {
                    if let Ok(v) = serde_json::to_value(next_shelf) {
                        self.svc.store.set(Some(&self.svc.ui), "shelf", v);
                    }
                }
                if p_chg {
                    if let Ok(v) = serde_json::to_value(next_pins) {
                        self.svc.store.set(Some(&self.svc.ui), "pins", v);
                    }
                }
                if c_chg {
                    if let Ok(v) = serde_json::to_value(next_clips) {
                        self.svc.store.set(Some(&self.svc.ui), "clipboardHistory", v);
                    }
                }
                self.suppress_clip_image_until_ms = input.now_ms + 3_000;
                std::thread::spawn(|| {
                    crate::backend::clipboard::clear_clipboard_if_image();
                });
            }
            if let Some((old_path, new_path)) = pact.renamed_screenshot {
                self.files_state.file_info_cache.remove(&old_path);
                let mut next_shelf = self.shelf.clone();
                let mut s_chg = false;
                for item in &mut next_shelf {
                    if item.eq_ignore_ascii_case(&old_path) {
                        *item = new_path.clone();
                        s_chg = true;
                    }
                }
                if s_chg {
                    if let Ok(v) = serde_json::to_value(next_shelf) {
                        self.svc.store.set(Some(&self.svc.ui), "shelf", v);
                    }
                }
            }
            if pact.restart_focus {
                self.focus_total_sec = (self.settings.focus_minutes.max(1) as u32) * 60;
                self.focus_remaining_sec = self.focus_total_sec;
                self.focus_running = true;
            }
            if let Some(img_path) = pact.ask_ai_image_path {
                self.popup = PopupState::None;
                self.hits.focused_input = None;
                self.is_open = true;
                self.active_tab = ActiveTab::Conversation;
                self.convo_state.scroll_pending_bottom = true;
                let ui_prompt = "Look at this screenshot, explain / help solve it.";
                let target_sid = self.active_session_id.clone();
                crate::logic::router::convo_remember_in_session(
                    &self.svc.store,
                    Some(&self.svc.ui),
                    Some(&target_sid),
                    "user",
                    ui_prompt,
                    "",
                    None,
                );
                self.convo_thinking = true;
                let svc_c = self.svc.clone();
                self.svc.rt.spawn(async move {
                    let p_clone = img_path.clone();
                    let ocr_opt = svc_c.ocr.clone();
                    let (data_url, ocr_txt) = tokio::task::spawn_blocking(move || {
                        let durl = image::open(&p_clone).ok().and_then(|img| {
                            let scaled = if img.width() > 1280 || img.height() > 1280 {
                                img.resize(1280, 1280, image::imageops::FilterType::Triangle)
                            } else {
                                img
                            };
                            let mut buf = Vec::new();
                            let mut cur = std::io::Cursor::new(&mut buf);
                            scaled
                                .write_to(&mut cur, image::ImageFormat::Jpeg)
                                .ok()?;
                            use base64::Engine as _;
                            Some(format!(
                                "data:image/jpeg;base64,{}",
                                base64::engine::general_purpose::STANDARD.encode(&buf)
                            ))
                        });
                        let txt = ocr_opt
                            .and_then(|eng| eng.recognize_file(&p_clone).ok())
                            .unwrap_or_default()
                            .trim()
                            .to_string();
                        (durl, txt)
                    })
                    .await
                    .unwrap_or((None, String::new()));

                    let full_prompt = if ocr_txt.is_empty() {
                        "Lihat screenshot terlampir ini, jawab atau jelaskan langsung dalam Bahasa Indonesia memakai pengetahuan dasarmu (jangan mencari folder lokal atau mengontrol browser; jika gambar kurang jelas, minta user mengirim ulang yang lebih jelas).".to_string()
                    } else {
                        format!(
                            "Lihat screenshot terlampir ini, jawab atau jelaskan langsung dalam Bahasa Indonesia memakai pengetahuan dasarmu (jangan mencari folder lokal atau mengontrol browser; jika gambar kurang jelas, minta user mengirim ulang yang lebih jelas).\n\n[Teks OCR dari screenshot]:\n{}",
                            ocr_txt
                        )
                    };
                    let reply = match crate::logic::router::ask(
                        &svc_c.store,
                        Some(&svc_c.ui),
                        &full_prompt,
                        data_url.as_deref(),
                        crate::logic::router::RouterSurface::Conversation,
                        true,
                    )
                    .await
                    {
                        Ok(res) if !res.text.trim().is_empty() => res.text,
                        Ok(_) => "AI tidak mengembalikan jawaban untuk screenshot ini.".to_string(),
                        Err(e) => format!("Failed to analyze screenshot: {}", e),
                    };
                    crate::logic::router::convo_remember_in_session(
                        &svc_c.store,
                        Some(&svc_c.ui),
                        Some(&target_sid),
                        "assistant",
                        &reply,
                        "",
                        None,
                    );
                    svc_c.ui.send(UiEvent::ConvoThinking(false));
                    let clean: String = reply.split_whitespace().collect::<Vec<_>>().join(" ");
                    let preview: String = clean.chars().take(140).collect();
                    svc_c.ui.send(UiEvent::ConvoAiDoneNotification {
                        title: "Analisis Screenshot".to_string(),
                        body: if clean.chars().count() > 140 {
                            format!("{}...", preview)
                        } else {
                            preview
                        },
                    });
                });
            } else if pact.open_chat {
                self.popup = PopupState::None;
                self.is_open = true;
                self.active_tab = ActiveTab::Conversation;
                self.convo_state.input.multiline = true;
                self.convo_state.input.rich_paste = true;
                self.hits.focused_input = Some("input:convo_inp".to_string());
                self.close_after_ms = None;
            } else if pact.open_voice_settings {
                self.popup = PopupState::None;
                self.request_open_settings(Some(SettingsSection::Voice));
            } else if pact.open_update_settings {
                self.popup = PopupState::None;
                self.request_open_settings(Some(SettingsSection::General));
            } else if pact.open_calendar {
                self.popup = PopupState::None;
                self.hits.focused_input = None;
                self.is_open = true;
                self.active_tab = ActiveTab::Calendar;
                self.close_after_ms = None;
            } else if pact.switch_to_translate {
                self.voice_live = false;
                self.svc.stop_all_voice();
                self.svc.ask_ctrl.cancel_active(&self.svc.approval, &self.svc.pipe);
                if self.popup_state.translate_src.is_empty() {
                    self.popup_state.translate_src = "auto".to_string();
                }
                if self.popup_state.translate_tgt.is_empty() {
                    self.popup_state.translate_tgt = "id".to_string();
                }
                self.popup_state.translate_input.multiline = true;
                self.popup_state.translate_input.top_align = true;
                self.popup_state.translate_input.rich_paste = false;
                self.popup_state.translate_input.max_chars = Some(800);
                self.popup_state.translate_out_scroll.offset = 0.0;
                self.hits.focused_input = Some("input:popup_translate_inp".to_string());
                let pending = if self.popup_state.translate_input.text.trim().is_empty() {
                    None
                } else {
                    Some(0)
                };
                self.popup = PopupState::Translate {
                    req_id: self.popup_state.next_translate_id,
                    src_lang: self.popup_state.translate_src.clone(),
                    tgt_lang: self.popup_state.translate_tgt.clone(),
                    detected_lang: None,
                    output: String::new(),
                    provider: "Google Translate".to_string(),
                    loading: false,
                    ok: true,
                    pending_since_ms: pending,
                };
            } else if pact.switch_to_ask {
                self.voice_live = false;
                self.svc.stop_all_voice();
                self.svc.rt.spawn_blocking(|| {
                    let _ = system::list_installed_apps(false);
                });
                self.popup_state.ask_input.clear();
                self.popup_state.ask_input.multiline = true;
                self.popup_state.ask_input.rich_paste = true;
                self.popup_state.ask_attachments.clear();
                self.popup_state.ask_scroll.offset = 0.0;
                self.hits.focused_input = Some("input:popup_ask_inp".to_string());
                self.popup = PopupState::Ask {
                    run_id: 0,
                    query: String::new(),
                    loading: false,
                    ok: true,
                    answer: String::new(),
                    proposal: None,
                    proposal_saved: false,
                    harness_cmd: String::new(),
                    harness_running: false,
                    harness_ok: None,
                    inline_approval: None,
                };
            } else if pact.dismiss {
                if matches!(self.popup, PopupState::Voice { .. }) {
                    self.voice_live = false;
                    self.svc.stop_all_voice();
                }
                self.popup = PopupState::None;
                self.hits.focused_input = None;
                self.flush_pending_approval(input.now_ms);
                if matches!(self.popup, PopupState::None) {
                    if let Some((open, tab)) = self.prev_open_before_approval.take() {
                        self.is_open = open;
                        self.active_tab = tab;
                    }
                }
            }
        } else if self.is_open && cur_h > 48.0 {
            self.focus_sat_hovered = false;
            d2d.push_notch_clip(notch_rect, self.sp_br.pos.max(2.0), 0.0, use_island_shell);

            fn tab_order(t: ActiveTab) -> u8 {
                match t {
                    ActiveTab::Glance => 0,
                    ActiveTab::Desk => 1,
                    ActiveTab::Files => 2,
                    ActiveTab::Music => 3,
                    ActiveTab::Calendar => 4,
                    ActiveTab::Conversation => 5,
                    ActiveTab::Teleprompter => 6,
                    ActiveTab::Notifs => 7,
                    ActiveTab::Settings => 8,
                }
            }
            if self.prev_rendered_tab != Some(self.active_tab) {
                self.tab_switch_dir = if let Some(prev) = self.prev_rendered_tab {
                    if tab_order(self.active_tab) >= tab_order(prev) {
                        1.0
                    } else {
                        -1.0
                    }
                } else {
                    1.0
                };
                self.prev_rendered_tab = Some(self.active_tab);
                self.tab_fade_start_ms = input.now_ms;
            }
            let fade_t =
                ((input.now_ms.saturating_sub(self.tab_fade_start_ms)) as f32 / 185.0).clamp(0.0, 1.0);
            let tab_alpha = 1.0 - (1.0 - fade_t).powi(3);
            let slide_x = (1.0 - tab_alpha) * 12.0 * self.tab_switch_dir;

            if self.active_tab == ActiveTab::Music {
                self.music_state.step_art_expand(input.dt);
                draw_music_expanded_backdrop(
                    d2d,
                    notch_rect,
                    self.media.as_ref(),
                    accent,
                    &self.music_state,
                    tab_alpha,
                );
            }

            let unread = self.notifs.iter().filter(|n| !n.read).count();
            let media_playing_now = self.media.as_ref().map(|m| m.is_playing).unwrap_or(false);
            let mut tb = if !is_island {
                draw_top_bar(
                    d2d,
                    &mut self.hits,
                    notch_rect,
                    self.active_tab,
                    &mut self.tb_indicator_x,
                    &self.settings.hidden_views,
                    self.pinned,
                    self.settings.dnd,
                    unread,
                    self.focus_running,
                    media_playing_now,
                    self.update_available.is_some(),
                    &self.privacy,
                    accent,
                    input,
                )
            } else {
                top_bar::TopBarAction::default()
            };

            // In Island Mode, keep tab cards pinned at `island_base_h + 20.0` so hovering the bottom
            // expands ONLY the Island shell downward by +34px to reveal logos cleanly beneath cards.
            let base_tab_rect = if is_island {
                Rect::new(notch_rect.x, notch_rect.y - 24.0, notch_rect.w, island_base_h + 20.0)
            } else {
                notch_rect
            };
            let tab_rect = Rect::new(
                base_tab_rect.x + slide_x,
                base_tab_rect.y,
                base_tab_rect.w,
                base_tab_rect.h,
            );

            let tab_bounds = Rect::new(
                base_tab_rect.x,
                base_tab_rect.y + 38.0,
                base_tab_rect.w,
                (base_tab_rect.h - 46.0).max(20.0),
            );
            let pushed_fade = d2d.push_opacity_layer(tab_bounds, tab_alpha);

            match self.active_tab {
                ActiveTab::Glance => {
                    let act = draw_glance(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        &self.settings,
                        &self.custom_photo,
                        accent,
                        accent_rgb,
                        self.media.as_ref(),
                        &mut self.lyrics,
                        &self.todos,
                        &self.calendar_events,
                        &self.live_usage,
                        &self.battery,
                        &self.ai_limits,
                        self.weather.as_ref(),
                        self.focus_running,
                        self.focus_remaining_sec,
                        self.focus_total_sec,
                        companion_sleeping,
                        &mut self.home_state,
                        &mut self.comp_renderer,
                        &mut self.comp_state,
                        &mut self.particles,
                        &self.svc.store,
                        &self.svc.ui,
                        &self.svc.rt,
                        input,
                    );
                    if let Some(tab) = act.switch_tab {
                        if tab == ActiveTab::Settings {
                            self.request_open_settings(None);
                        } else {
                            self.active_tab = tab;
                        }
                    }
                    if act.toggle_focus {
                        self.focus_running = !self.focus_running;
                    }
                    if act.reset_focus {
                        self.focus_running = false;
                        self.focus_remaining_sec = self.focus_total_sec;
                    }
                    if act.woke_companion {
                        self.wake_until_ms = input.now_ms + 120_000;
                        self.last_interaction_ms = input.now_ms;
                    }
                    if act.refresh_ai_usage {
                        let u = self.svc.ui.clone();
                        self.svc.rt.spawn(async move {
                            let items = crate::backend::ai_usage::collect_ai_usage_fresh().await;
                            u.send(UiEvent::AiLimitsUpdated(items));
                        });
                    }
                }
                ActiveTab::Desk => {
                    let act = draw_desk(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        &self.settings,
                        &self.custom_photo,
                        accent,
                        accent_rgb,
                        &self.todos,
                        &self.reminders,
                        &self.focus_log,
                        self.focus_running,
                        self.focus_remaining_sec,
                        self.focus_total_sec,
                        companion_sleeping,
                        &mut self.home_state,
                        &mut self.comp_renderer,
                        &mut self.comp_state,
                        &mut self.particles,
                        &self.svc.store,
                        &self.svc.ui,
                        input,
                    );
                    if act.toggle_focus {
                        self.focus_running = !self.focus_running;
                    }
                    if act.reset_focus {
                        self.focus_running = false;
                        self.focus_remaining_sec = self.focus_total_sec;
                    }
                    if act.woke_companion {
                        self.wake_until_ms = input.now_ms + 120_000;
                        self.last_interaction_ms = input.now_ms;
                    }
                    if let Some(secs) = act.set_focus_seconds {
                        let clamped = secs.clamp(10, 120 * 60);
                        self.focus_running = false;
                        self.focus_total_sec = clamped;
                        self.focus_remaining_sec = clamped;
                        if clamped % 60 == 0 {
                            let next_m = ((clamped / 60).clamp(1, 120)) as i32;
                            let mut p = Map::new();
                            p.insert("focusMinutes".to_string(), Value::from(next_m));
                            self.svc.store.patch_settings(Some(&self.svc.ui), p);
                        }
                    } else if act.adjust_focus_minutes != 0 && !self.focus_running {
                        let next_m = (self.settings.focus_minutes + act.adjust_focus_minutes)
                            .clamp(1, 120);
                        let mut p = Map::new();
                        p.insert("focusMinutes".to_string(), Value::from(next_m));
                        self.svc.store.patch_settings(Some(&self.svc.ui), p);
                        self.focus_total_sec = (next_m as u32) * 60;
                        self.focus_remaining_sec = self.focus_total_sec;
                    }
                }
                ActiveTab::Files => {
                    draw_files(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        &self.clips,
                        &self.pins,
                        &self.shelf,
                        &self.search_hits,
                        self.files_drag_over,
                        self.settings.is_id(),
                        accent,
                        &self.phone_share,
                        &self.svc.phone_share,
                        &mut self.files_state,
                        &self.svc.store,
                        &self.svc.ui,
                        &self.svc.rt,
                        input,
                    );
                }
                ActiveTab::Music => {
                    draw_music(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        &self.settings,
                        self.media.as_ref(),
                        &mut self.lyrics,
                        accent,
                        &mut self.music_state,
                        &self.svc.store,
                        &self.svc.ui,
                        &self.svc.rt,
                        input,
                    );
                }
                ActiveTab::Calendar => {
                    draw_calendar(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        self.settings.is_24h(),
                        self.settings.is_id(),
                        self.settings.gcal_enabled,
                        &self.calendar_events,
                        &self.reminders,
                        &mut self.cal_state,
                        &self.svc.store,
                        &self.svc.ui,
                        &self.svc.rt,
                        input,
                    );
                }
                ActiveTab::Conversation => {
                    draw_conversation(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        &self.settings,
                        &self.custom_photo,
                        &self.convo,
                        &self.chat_sessions,
                        &self.active_session_id,
                        self.convo_thinking,
                        &self.convo_live_cmd,
                        self.convo_live_running,
                        self.convo_live_ok,
                        self.voice_live,
                        self.voice_rms,
                        &mut self.convo_state,
                        &mut self.comp_renderer,
                        &mut self.comp_state,
                        &self.svc,
                        input,
                    );
                }
                ActiveTab::Teleprompter => {
                    draw_teleprompter(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        &self.settings,
                        accent,
                        &mut self.teleprompter_state,
                        &self.svc.store,
                        &self.svc.ui,
                        input,
                    );
                }
                ActiveTab::Notifs => {
                    draw_notifs(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        &self.settings,
                        &self.notifs,
                        &mut self.notifs_state,
                        &self.svc.store,
                        &self.svc.ui,
                        &self.svc.rt,
                        input,
                    );
                }
                ActiveTab::Settings => {
                    draw_settings(
                        d2d,
                        &mut self.hits,
                        tab_rect,
                        &self.settings,
                        &self.custom_photo,
                        accent,
                        &self.ai_limits,
                        self.weather.as_ref(),
                        &self.weather_cache,
                        &self.hotkey_failures,
                        &mut self.settings_state,
                        &mut self.comp_renderer,
                        &self.svc.store,
                        &self.svc.ui,
                        &self.svc.voice,
                        &self.svc.bridge,
                        &self.svc.dexter,
                        &self.svc.rt,
                        input,
                    );
                }
            }

            if pushed_fade {
                d2d.pop_layer();
            }

            // Two-finger trackpad horizontal slide (WM_MOUSEHWHEEL -> input.wheel_x) to switch tabs smoothly
            let files_max_off =
                (self.files_state.scroll.content - self.files_state.scroll.viewport).max(0.0);
            let files_scrolling_h = self.active_tab == ActiveTab::Files
                && files_max_off > 4.0
                && !((input.wheel_x < 0.0 && self.files_state.scroll.offset <= 1.0)
                    || (input.wheel_x > 0.0
                        && self.files_state.scroll.offset >= files_max_off - 1.0));
            if self.settings.two_finger_swipe
                && input.mouse_inside
                && notch_rect.contains(input.mouse_x, input.mouse_y)
                && !files_scrolling_h
            {
                if input.wheel_x.abs() > 0.001 {
                    if input.now_ms >= self.swipe_cooldown_until_ms {
                        self.swipe_accum_x += input.wheel_x;
                        if self.swipe_accum_x.abs() >= 0.42 {
                            let dir: isize = if self.swipe_accum_x > 0.0 { 1 } else { -1 };
                            let mut ordered: Vec<ActiveTab> = Vec::with_capacity(7);
                            for (t, k) in [
                                (ActiveTab::Glance, "glance"),
                                (ActiveTab::Desk, "desk"),
                                (ActiveTab::Files, "files"),
                                (ActiveTab::Music, "music"),
                                (ActiveTab::Calendar, "cal"),
                                (ActiveTab::Conversation, "conversation"),
                                (ActiveTab::Teleprompter, "teleprompter"),
                            ] {
                                if k == "glance"
                                    || !self
                                        .settings
                                        .hidden_views
                                        .iter()
                                        .any(|v| ActiveTab::from_enabled_key(v) == Some(t))
                                {
                                    ordered.push(t);
                                }
                            }
                            if !ordered.is_empty() {
                                let next_tab = match ordered.iter().position(|&t| t == self.active_tab) {
                                    Some(idx) => {
                                        let next_i = (idx as isize + dir)
                                            .clamp(0, (ordered.len() - 1) as isize)
                                            as usize;
                                        ordered[next_i]
                                    }
                                    None => {
                                        if dir < 0 {
                                            *ordered.last().unwrap()
                                        } else {
                                            ordered[0]
                                        }
                                    }
                                };
                                if next_tab != self.active_tab {
                                    self.active_tab = next_tab;
                                    self.swipe_dots_until_ms = input.now_ms + 900;
                                    if next_tab == ActiveTab::Music {
                                        crate::backend::audio_out::refresh_outputs_async(
                                            &self.svc.rt,
                                            &self.svc.ui,
                                        );
                                    }
                                }
                            }
                            self.swipe_accum_x = 0.0;
                            self.swipe_cooldown_until_ms = input.now_ms + 320;
                        }
                    }
                } else {
                    self.swipe_accum_x *= 0.78;
                    if self.swipe_accum_x.abs() < 0.02 {
                        self.swipe_accum_x = 0.0;
                    }
                }
            } else {
                self.swipe_accum_x = 0.0;
            }

            if is_island {
                let dock_open_frac = ((cur_h - island_base_h) / 34.0).clamp(0.0, 1.0);
                self.island_bar_reveal = dock_open_frac;
                let swipe_dots_alpha = if input.now_ms < self.swipe_dots_until_ms {
                    let rem = (self.swipe_dots_until_ms - input.now_ms) as f32;
                    (rem / 260.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                tb = draw_island_bottom_bar(
                    d2d,
                    &mut self.hits,
                    notch_rect,
                    self.active_tab,
                    &mut self.tb_indicator_x,
                    dock_open_frac,
                    swipe_dots_alpha,
                    &self.settings.hidden_views,
                    self.pinned,
                    self.settings.dnd,
                    unread,
                    self.focus_running,
                    media_playing_now,
                    self.update_available.is_some(),
                    &self.privacy,
                    accent,
                    input,
                );
            }

            if let Some(tab) = tb.select_tab {
                if tab == ActiveTab::Settings {
                    self.request_open_settings(None);
                } else {
                    self.active_tab = tab;
                    if tab == ActiveTab::Music {
                        crate::backend::audio_out::refresh_outputs_async(&self.svc.rt, &self.svc.ui);
                    }
                }
            }
            if tb.toggle_pin {
                self.pinned = !self.pinned;
            }
            if tb.toggle_dnd {
                let mut m = Map::new();
                m.insert("dnd".to_string(), Value::Bool(!self.settings.dnd));
                self.svc.store.patch_settings(Some(&self.svc.ui), m);
            }

            d2d.pop_layer();

            if self.active_tab == ActiveTab::Desk {
                draw_desk_time_picker(d2d, &mut self.hits, &mut self.home_state, input);
            } else if self.active_tab == ActiveTab::Teleprompter {
                teleprompter_pill_rect = draw_teleprompter_bottom_pill(
                    d2d,
                    &mut self.hits,
                    notch_rect,
                    &self.settings,
                    accent,
                    &mut self.teleprompter_state,
                    &self.svc.store,
                    &self.svc.ui,
                    input,
                );
            }
        } else {
            self.island_bar_reveal = 0.0;
            self.island_dock_open = false;
            let closed_act = draw_closed_strip(
                d2d,
                &mut self.hits,
                notch_rect,
                self.sp_br.pos.max(2.0),
                eff_ear,
                use_island_shell,
                &closed_state,
                input,
            );
            if closed_act.expand_clicked {
                self.is_open = true;
                self.close_after_ms = None;
                self.last_interaction_ms = input.now_ms;
            }
            if !is_popup && cur_h <= 42.0 && ((self.focus_running && has_song) || self.sp_focus_sat_vis.pos > 0.02) {
                let sat_act = draw_focus_satellite(
                    d2d,
                    &mut self.hits,
                    notch_rect,
                    eff_ear,
                    use_island_shell,
                    is_glass,
                    self.sp_focus_sat_vis.pos,
                    self.sp_focus_sat_hover.pos,
                    &closed_state,
                    input,
                );
                self.focus_sat_hovered = sat_act.hovered;
                if sat_act.clicked {
                    self.is_open = true;
                    self.active_tab = ActiveTab::Desk;
                    self.close_after_ms = None;
                    self.last_interaction_ms = input.now_ms;
                }
            } else {
                self.focus_sat_hovered = false;
            }
            self.home_state.weather_expanded = false;
        }

        draw_tooltip(d2d, &self.hits, input.now_ms, canvas_w);
        self.hits.end(input);

        let wants_focus = self.hits.focused_input.is_some();
        if wants_focus || self.pinned || self.is_open {
            want_escape = is_popup
                || self.svc.ask_ctrl.is_running()
                || wants_focus
                || self.svc.voice.is_speaking();
        }

        // Hover-to-open & 48px proximity + 450ms auto-close logic
        if !is_popup {
            let hover_trigger = Rect::new(
                notch_rect.x - 4.0,
                0.0,
                notch_rect.w + 8.0,
                if self.tucked {
                    if is_island { 7.0 } else { 10.0 }
                } else {
                    (notch_rect.bottom() + 4.0).max(32.0)
                },
            );
            if !self.is_open {
                if input.mouse_inside
                    && !self.focus_sat_hovered
                    && hover_trigger.contains(self.pointer_x, self.pointer_y)
                {
                    self.is_open = true;
                    self.close_after_ms = None;
                    self.last_interaction_ms = input.now_ms;
                }
            } else if !self.pinned
                && !wants_focus
                && !self.files_drag_over
                && !(self.active_tab == ActiveTab::Teleprompter
                    && (self.teleprompter_state.playing || self.teleprompter_state.editing))
            {
                let pad = 48.0;
                let near_shell = Rect::new(
                    notch_rect.x - pad,
                    0.0,
                    notch_rect.w + pad * 2.0,
                    notch_rect.bottom() + pad,
                )
                .contains(self.pointer_x, self.pointer_y);
                let near_picker = self.active_tab == ActiveTab::Desk
                    && self.home_state.rem_drawer_open
                    && self.home_state.time_picker_open
                    && self.home_state.tp_anchor.w > 0.0
                    && Rect::new(
                        self.home_state.tp_anchor.x - pad,
                        self.home_state.tp_anchor.bottom() - pad,
                        114.0 + pad * 2.0,
                        172.0 + pad * 2.0,
                    )
                    .contains(self.pointer_x, self.pointer_y);
                let near_teleprompter_pill = self.active_tab == ActiveTab::Teleprompter
                    && teleprompter_pill_rect.w > 0.0
                    && teleprompter_pill_rect
                        .expand(pad)
                        .contains(self.pointer_x, self.pointer_y);

                if near_shell || near_picker || near_teleprompter_pill {
                    self.close_after_ms = None;
                } else {
                    let deadline = *self.close_after_ms.get_or_insert(input.now_ms + 450);
                    if input.now_ms >= deadline {
                        self.is_open = false;
                        self.close_after_ms = None;
                    }
                }
            } else {
                self.close_after_ms = None;
            }
        }

        if self.settings_state.recording_hotkey.is_some()
            && (!self.settings_window_open
                || self.settings_state.section != tabs::settings::SettingsSection::Voice)
        {
            self.settings_state.recording_hotkey = None;
            self.settings_state.hotkey_err.clear();
            if self.settings_hits.focused_input.as_deref() == Some("hotkey_capture") {
                self.settings_hits.focused_input = None;
            }
            self.svc.voice.hotkeys.set_paused(false);
        }

        if self.pending_cache_trim {
            d2d.trim_idle_caches();
            self.liquid_glass.invalidate_upload();
            self.pending_cache_trim = false;
        }
        let fully_idle = !self.is_open
            && !is_popup
            && !self.voice_live
            && !self.svc.voice.is_recording()
            && !self.svc.voice.is_speaking()
            && !self.convo_thinking;
        if fully_idle {
            let idle_start = *self.idle_since_ms.get_or_insert(input.now_ms);
            if !self.idle_trimmed && input.now_ms.saturating_sub(idle_start) >= 10_000 {
                d2d.trim_idle_caches();
                self.liquid_glass.invalidate_upload();
                self.svc.voice.release_idle_memory();
                std::thread::spawn(system::trim_process_working_set);
                self.idle_trimmed = true;
            }
        } else {
            self.idle_since_ms = None;
            self.idle_trimmed = false;
        }

        self.last_clock_minute = chrono::Local::now().timestamp() / 60;

        let ask_active_anim = matches!(
            self.popup,
            PopupState::Ask { loading: true, .. }
                | PopupState::Ask { harness_running: true, .. }
                | PopupState::Translate { loading: true, .. }
                | PopupState::Translate {
                    pending_since_ms: Some(_),
                    ..
                }
                | PopupState::Welcome { .. }
        ) || (matches!(self.popup, PopupState::Ask { .. })
            && input.now_ms < self.popup_state.ask_celebrate_until_ms);
        // Keep full 60 FPS (16ms) whenever the notch is open or a popup/spring/interaction is active
        // so tab transitions, card drawers, Reminder bell/springs, clock pulse, and particles stay fluid.
        let fast_anim = shown_open
            || spring_anim
            || focus_sat_anim
            || (self.music_glow_alpha - target_music_glow).abs() > 0.004
            || self.hardware_moment.is_some()
            || self.hits.any_widget_animating(input.now_ms)
            || self.files_state.is_animating()
            || self.files_state.has_active_arrival(input.now_ms)
            || self.music_state.is_animating()
            || self.convo_state.is_animating()
            || self.teleprompter_state.is_animating()
            || self.convo_thinking
            || self.voice_live
            || self.svc.voice.is_recording()
            || self.svc.voice.is_speaking()
            || ask_active_anim
            || self.close_after_ms.is_some();

        // Optimize frame cadence ONLY when closed & idle/passive (e.g. during livestream):
        // - 55ms (~18 FPS) + 64 DIP top-strip dirty upload for closed equalizer / call / focus
        // - 1000ms + on_idle_tick full D2D skip (0% UI CPU) when completely idle
        let closed_passive_anim =
            !shown_open && (is_playing_song || self.focus_running);

        let frame_interval_ms = if fast_anim {
            16
        } else if closed_passive_anim {
            55
        } else if is_glass {
            480
        } else {
            1000
        };

        let start_file_drag = self.files_state.pending_drag_out.take();

        FrameDirectives {
            cursor: self.hits.active_cursor(),
            wants_focus,
            capture_escape: want_escape,
            interactive_bounds: self.hits.shell_rects().to_vec(),
            hide_in_screenshots: self.settings.hide_in_screenshots || is_glass,
            is_open: self.is_open,
            is_animating: fast_anim || closed_passive_anim,
            frame_interval_ms,
            target_display_id: self.settings.selected_display_id.clone(),
            request_redraw: self.convo_thinking || self.voice_live || ask_active_anim,
            start_file_drag,
        }
    }

    fn take_open_settings_request(&mut self) -> bool {
        let req = self.pending_open_settings;
        self.pending_open_settings = false;
        req
    }

    fn on_settings_window_closed(&mut self) {
        self.settings_window_open = false;
        self.settings_hits.focused_input = None;
        if self.tutorial_state.open {
            self.tutorial_state.close();
            let mut m = Map::new();
            m.insert(
                "lastSeenVersion".to_string(),
                Value::String(tutorial::CURRENT_VERSION.to_string()),
            );
            self.svc.store.patch_settings(Some(&self.svc.ui), m);
        }
        self.settings_state.voice_dropdown_open = false;
        self.settings_state.realtime_voice_dropdown_open = false;
        if self.settings_state.recording_hotkey.is_some() {
            self.settings_state.recording_hotkey = None;
            self.settings_state.hotkey_err.clear();
            self.svc.voice.hotkeys.set_paused(false);
        }
    }

    fn on_shutdown(&mut self) {
        self.teleprompter_state.stop_mic();
        self.svc.guide_overlay.shutdown();
        self.svc.realtime_live.stop();
        self.svc.screen_ring.stop_session();
        self.svc.dexter.stop_local_server();
    }

    fn render_settings_window(
        &mut self,
        d2d: &mut D2dEngine,
        input: &UiInput,
        canvas_w: f32,
        canvas_h: f32,
    ) -> (crate::ui::widgets::CursorKind, u32) {
        self.last_now_ms = self.last_now_ms.max(input.now_ms);
        self.settings_window_open = true;
        let full_rect = Rect::new(0.0, 0.0, canvas_w, canvas_h);
        d2d.fill_rect(full_rect, Color::rgb(11, 12, 16));

        let accent = crate::ui::d2d::Color::from_hex(self.settings.accent_hex());
        self.settings_hits.begin(input);
        let prev_nav = self.settings_state.nav_indicator_y;
        let prev_scroll = self.settings_state.scroll.offset;
        let prev_sec = self.settings_state.section;
        let prev_asst = self.settings_state.assistant_card;
        let prev_mdd = self.settings_state.model_dropdown_open;
        let prev_mcm = self.settings_state.model_custom_mode;
        let prev_vdd = self.settings_state.voice_dropdown_open;
        let prev_ptab = self.settings_state.ai_provider_tab;
        let prev_adv = self.settings_state.ob_show_advanced;
        let prev_mcp = self.settings_state.ob_show_mcp_copy;
        let prev_gcal_guide = self.settings_state.gcal_show_guide;
        let prev_gcal_link = !self.settings_state.gcal_auth_url.is_empty();
        let prev_sel_integ = self.settings_state.selected_integration;
        let prev_lt_path = self.settings_state.local_tts_path_open;
        let prev_mem_edit = self.settings_state.mem_editing_id.is_some();
        let prev_ws_cnt = self.settings_state.weather_search_results.len();
        let prev_ws_busy = self.settings_state.weather_search_busy;
        let prev_saved_cnt = self.settings.weather_saved_cities.len();
        let prev_rt_vdd = self.settings_state.realtime_voice_dropdown_open;
        let prev_dex_remote = self.settings_state.dexter_show_remote;
        let prev_dex_loaded = self.settings_state.dexter_status_loaded;
        let prev_search_len = self.settings_state.search_inp.text.len();
        let prev_hl_active = self.settings_state.search_highlight_until_ms > input.now_ms;
        draw_settings(
            d2d,
            &mut self.settings_hits,
            full_rect,
            &self.settings,
            &self.custom_photo,
            accent,
            &self.ai_limits,
            self.weather.as_ref(),
            &self.weather_cache,
            &self.hotkey_failures,
            &mut self.settings_state,
            &mut self.comp_renderer,
            &self.svc.store,
            &self.svc.ui,
            &self.svc.voice,
            &self.svc.bridge,
            &self.svc.dexter,
            &self.svc.rt,
            input,
        );
        if self.settings_state.open_tutorial_requested {
            self.settings_state.open_tutorial_requested = false;
            self.tutorial_state.show(false, input.now_ms);
        }
        if self.tutorial_state.open {
            let tut_act = tutorial::draw_tutorial_modal(
                d2d,
                &mut self.settings_hits,
                full_rect,
                self.settings.is_id(),
                &mut self.tutorial_state,
                &mut self.comp_renderer,
                input,
            );
            if tut_act.dismiss || tut_act.jump_to.is_some() {
                self.tutorial_state.close();
                let mut m = Map::new();
                m.insert(
                    "lastSeenVersion".to_string(),
                    Value::String(tutorial::CURRENT_VERSION.to_string()),
                );
                self.svc.store.patch_settings(Some(&self.svc.ui), m);
                if let Some(target) = tut_act.jump_to {
                    tutorial::apply_jump_to_settings(&mut self.settings_state, target, input.now_ms);
                }
            }
        }
        draw_tooltip(d2d, &self.settings_hits, input.now_ms, canvas_w);
        self.settings_hits.end(input);

        let nav_moving = (self.settings_state.nav_indicator_y - prev_nav).abs() > 0.15;
        let scroll_moving = (self.settings_state.scroll.offset - self.settings_state.scroll.target)
            .abs()
            > 0.25
            || (self.settings_state.scroll.offset - prev_scroll).abs() > 0.25;
        let layout_changed = self.settings_state.section != prev_sec
            || self.settings_state.assistant_card != prev_asst
            || self.settings_state.model_dropdown_open != prev_mdd
            || self.settings_state.model_custom_mode != prev_mcm
            || self.settings_state.voice_dropdown_open != prev_vdd
            || self.settings_state.ai_provider_tab != prev_ptab
            || self.settings_state.ob_show_advanced != prev_adv
            || self.settings_state.ob_show_mcp_copy != prev_mcp
            || self.settings_state.gcal_show_guide != prev_gcal_guide
            || (!self.settings_state.gcal_auth_url.is_empty()) != prev_gcal_link
            || self.settings_state.selected_integration != prev_sel_integ
            || self.settings_state.local_tts_path_open != prev_lt_path
            || self.settings_state.mem_editing_id.is_some() != prev_mem_edit
            || self.settings_state.weather_search_results.len() != prev_ws_cnt
            || self.settings_state.weather_search_busy != prev_ws_busy
            || self.settings_state.weather_search_dirty_ms.is_some()
            || self.settings.weather_saved_cities.len() != prev_saved_cnt
            || self.settings_state.realtime_voice_dropdown_open != prev_rt_vdd
            || self.settings_state.dexter_show_remote != prev_dex_remote
            || self.settings_state.dexter_status_loaded != prev_dex_loaded
            || self.settings_state.search_inp.text.len() != prev_search_len
            || (self.settings_state.search_highlight_until_ms > input.now_ms) != prev_hl_active
            || self.settings_state.pending_scroll_y.is_some();
        let anim = nav_moving
            || scroll_moving
            || layout_changed
            || self.tutorial_state.open
            || self.settings_state.is_animating(input.now_ms)
            || self.settings_hits.any_widget_animating(input.now_ms)
            || self.settings_state.mic_testing
            || self.svc.voice.is_speaking()
            || self.settings_state.whisper_dl_active
            || self.settings_state.dexter_dl_active
            || self.settings_state.search_highlight_until_ms > input.now_ms
            || self.settings_state.openbot_testing
            || self.settings_state.hooks_syncing
            || self.settings_state.gcal_busy
            || self.settings_state.update_checking
            || self.settings_state.update_downloading;
        let desired_timer_ms = if anim {
            16
        } else if self.settings_hits.has_pending_tooltip(input.now_ms) {
            200
        } else if self.settings_hits.focused_input.is_some() {
            500
        } else {
            // Picks up changes that arrive without an event, such as a model file that was just added.
            1000
        };
        (self.settings_hits.active_cursor(), desired_timer_ms)
    }
}

pub fn purge_deleted_screenshot_state(
    shelf: &mut Vec<String>,
    pins: &mut Vec<String>,
    clips: &mut Vec<ClipboardEntry>,
    deleted_path: &str,
    capture_at_ms: i64,
    now_epoch_ms: i64,
) -> (bool, bool, bool) {
    let trimmed = deleted_path.trim();
    if trimmed.is_empty() {
        return (false, false, false);
    }
    let old_shelf_len = shelf.len();
    shelf.retain(|p| !p.trim().eq_ignore_ascii_case(trimmed));
    let shelf_changed = shelf.len() != old_shelf_len;

    let pin_key = format!("file:{}", trimmed.to_lowercase());
    let old_pins_len = pins.len();
    pins.retain(|k| k != &pin_key);
    let pins_changed = pins.len() != old_pins_len;

    let old_clips_len = clips.len();
    let mut removed_one = false;
    clips.retain(|c| {
        if removed_one {
            return true;
        }
        let is_img = c.kind == "image" || !c.image.is_empty();
        if !is_img {
            return true;
        }
        let near_cap = capture_at_ms > 0 && (c.at - capture_at_ms).abs() <= 25_000;
        let near_now = (now_epoch_ms - c.at).abs() <= 25_000;
        if near_cap || near_now {
            removed_one = true;
            false
        } else {
            true
        }
    });
    let clips_changed = clips.len() != old_clips_len;
    (shelf_changed, pins_changed, clips_changed)
}

pub fn should_companion_sleep(
    companion_mode: &str,
    companion_sleeps: &str,
    hour: u32,
    idle_ms: u64,
    awake_override: bool,
    is_busy: bool,
) -> bool {
    if companion_mode == "sleep" {
        return true;
    }
    if is_busy || awake_override {
        return false;
    }
    let is_night = !(6..22).contains(&hour);
    let is_idle_long = idle_ms >= 300_000;
    match companion_sleeps {
        "never" | "off" => false,
        "night" | "time" => is_night,
        "idle" => is_idle_long,
        _ => is_night || is_idle_long,
    }
}

pub fn should_defer_approval(
    popup_is_approval: bool,
    is_internal: bool,
    voice_busy: bool,
    popup_is_ask: bool,
) -> bool {
    popup_is_approval || (!is_internal && (voice_busy || popup_is_ask))
}

pub fn ask_shell_uses_island(is_island_mode: bool) -> bool {
    is_island_mode
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_countdown_keeps_wall_clock_time() {
        // Idle wakes arrive a little early or late.
        let mut last = 0u64;
        let mut now = 0u64;
        let mut counted = 0u32;
        for i in 0..1500u64 {
            now += [996, 1004, 1012, 999, 1001][(i % 5) as usize];
            counted += super::whole_seconds_since(&mut last, now).unwrap_or(0);
        }
        assert!((counted as i64 - (now / 1000) as i64).abs() <= 1, "{counted} dari {}", now / 1000);
        // A closed laptop does not finish the session.
        assert_eq!(super::whole_seconds_since(&mut last, now + 3_600_000), Some(1));
    }

    #[test]
    fn calendar_agent_milestones_fire_at_10m_and_5m_without_duplicates() {
        let mut alerted = HashSet::new();
        let ev_at = 1_000_000_000i64;

        // > 10 minutes before: nothing
        assert_eq!(
            due_calendar_agent_milestone(ev_at, ev_at - 11 * 60_000, &alerted, "ev1"),
            None
        );

        // Exactly 10 minutes before -> fires 10
        assert_eq!(
            due_calendar_agent_milestone(ev_at, ev_at - 10 * 60_000, &alerted, "ev1"),
            Some(10)
        );
        alerted.insert("ev1:10".to_string());

        // Still between 5m and 10m -> no duplicate
        assert_eq!(
            due_calendar_agent_milestone(ev_at, ev_at - 6 * 60_000, &alerted, "ev1"),
            None
        );

        // At 5 minutes before -> fires 5
        assert_eq!(
            due_calendar_agent_milestone(ev_at, ev_at - 5 * 60_000, &alerted, "ev1"),
            Some(5)
        );
        alerted.insert("ev1:5".to_string());

        // No further duplicates
        assert_eq!(
            due_calendar_agent_milestone(ev_at, ev_at - 60_000, &alerted, "ev1"),
            None
        );
        // Past event -> nothing
        assert_eq!(
            due_calendar_agent_milestone(ev_at, ev_at, &alerted, "ev1"),
            None
        );
    }

    #[test]
    fn calendar_event_epoch_parses_date_time_fallback() {
        let ev = CalendarEvent {
            id: "e1".into(),
            title: "Standup".into(),
            at: 0,
            date: "2026-11-21".into(),
            time: "14:30".into(),
            end_time: String::new(),
            end_at: 0,
            note: String::new(),
            ..Default::default()
        };
        assert!(calendar_event_epoch_ms(&ev).is_some());
    }

    #[test]
    fn companion_auto_sleep_respects_night_idle_and_busy() {
        // Explicit sleep mode always sleeps even during activity
        assert!(should_companion_sleep("sleep", "never", 14, 0, false, true));

        // Night >= 22:00 or < 06:00 sleeps when idle & not busy
        assert!(should_companion_sleep("time", "auto", 22, 1_000, false, false));
        assert!(should_companion_sleep("time", "auto", 3, 1_000, false, false));
        assert!(should_companion_sleep("time", "night", 23, 0, false, false));

        // Daytime only sleeps in auto/idle mode after 5 min (300_000 ms) idle
        assert!(!should_companion_sleep("time", "auto", 14, 120_000, false, false));
        assert!(should_companion_sleep("time", "auto", 14, 300_000, false, false));
        assert!(should_companion_sleep("time", "idle", 14, 310_000, false, false));
        assert!(!should_companion_sleep("time", "night", 14, 600_000, false, false));

        // Music, focus, AI, or recent click wakes/keeps Companion awake
        assert!(!should_companion_sleep("time", "auto", 23, 600_000, false, true));
        assert!(!should_companion_sleep("time", "auto", 23, 600_000, true, false));
        assert!(!should_companion_sleep("time", "never", 23, 600_000, false, false));
    }

    #[test]
    fn approval_queue_defers_external_requests_during_voice_or_ask() {
        // External OpenCode/ZCode approval defers when Voice or Ask or another Approval is open
        assert!(should_defer_approval(false, false, true, false));
        assert!(should_defer_approval(false, false, false, true));
        assert!(should_defer_approval(true, false, false, false));
        assert!(!should_defer_approval(false, false, false, false));

        // Internal Voice approval displays immediately even while Voice overlay is active
        assert!(!should_defer_approval(false, true, true, false));
        // But queues if another ApprovalCard is currently on screen
        assert!(should_defer_approval(true, true, false, false));
    }

    #[test]
    fn ask_mode_shell_follows_notch_or_island_mode() {
        assert!(!ask_shell_uses_island(false));
        assert!(ask_shell_uses_island(true));
    }

    #[test]
    fn purge_deleted_screenshot_state_removes_shelf_pin_and_recent_image_clip() {
        let cap_path = r"C:\Users\Test\Pictures\Screenshots\Shot1.png";
        let mut shelf = vec![
            cap_path.to_string(),
            r"C:\Users\Test\Desktop\Notes.txt".to_string(),
        ];
        let mut pins = vec![
            format!("file:{}", cap_path.to_lowercase()),
            "file:other".to_string(),
        ];
        let mut clips = vec![
            ClipboardEntry {
                text: String::new(),
                image: "data:image/png;base64,RECENT".to_string(),
                kind: "image".to_string(),
                at: 1_000_500,
                read: false,
            },
            ClipboardEntry {
                text: "keep this text".to_string(),
                image: String::new(),
                kind: "text".to_string(),
                at: 1_000_600,
                read: false,
            },
            ClipboardEntry {
                text: String::new(),
                image: "data:image/png;base64,OLD".to_string(),
                kind: "image".to_string(),
                at: 500_000,
                read: false,
            },
        ];

        let (s, p, c) = purge_deleted_screenshot_state(
            &mut shelf,
            &mut pins,
            &mut clips,
            cap_path,
            1_000_000,
            1_002_000,
        );
        assert!((s, p, c) == (true, true, true));
        assert_eq!(shelf, vec![r"C:\Users\Test\Desktop\Notes.txt".to_string()]);
        assert_eq!(pins, vec!["file:other".to_string()]);
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].text, "keep this text");
        assert_eq!(clips[1].image, "data:image/png;base64,OLD");
    }

    #[test]
    fn stale_approval_card_liveness_distinguishes_blocking_dead_and_mirror() {
        // Active blocking pipe waiter -> keep
        assert!(approval_card_still_alive(false, true, false, false));
        // Dead pipe waiter (not mirror) -> auto-prune within ~1s
        assert!(!approval_card_still_alive(false, false, false, false));
        // Active mirror card (pipe already released with allow) -> keep
        assert!(approval_card_still_alive(false, false, true, true));
        // Mirror card whose PostToolUse/Stop finished -> auto-prune within ~1s
        assert!(!approval_card_still_alive(false, false, true, false));
        // Internal approval gate -> keep
        assert!(approval_card_still_alive(true, false, false, false));
    }
}

pub(crate) fn approval_card_still_alive(
    internal_pending: bool,
    pipe_pending: bool,
    mirror_mode: bool,
    mirror_active: bool,
) -> bool {
    internal_pending || pipe_pending || (mirror_mode && mirror_active)
}
