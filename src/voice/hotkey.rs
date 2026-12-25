use crate::events::{PttAbortReason, PttMode, UiEvent, UiSender};
use crate::state::Settings;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

static LAST_ESC_MS: AtomicU64 = AtomicU64::new(0);
static GUIDE_ESC_PINNED: AtomicBool = AtomicBool::new(false);
static HOTKEY_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static ESC_HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);
static ESC_KEY_HELD: AtomicBool = AtomicBool::new(false);
static ESC_HOOK_UI: std::sync::OnceLock<UiSender> = std::sync::OnceLock::new();
static ESC_HOOK_BUSY: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();

const WH_KEYBOARD_LL: i32 = 13;
const WM_KEYDOWN_LL: usize = 0x0100;
const WM_KEYUP_LL: usize = 0x0101;
const WM_SYSKEYDOWN_LL: usize = 0x0104;
const WM_SYSKEYUP_LL: usize = 0x0105;
const LLKHF_INJECTED: u32 = 0x0000_0010;

/// Returns true when a low-level `VK_ESCAPE` hook event is synthetic (injected by SelaBar's
/// own `press_key escape` / automation tools) and MUST pass through to the target app instead
/// of self-aborting SelaBar's active AI/Voice session.
pub fn should_ignore_escape_ll(flags: u32, extra_info: usize) -> bool {
    extra_info == crate::backend::ui_auto::SELABAR_SYNTHETIC_INPUT_TAG
        || (flags & LLKHF_INJECTED) != 0
}

/// Returns true when two Escape presses occur within 1000ms (emergency AI kill-switch).
pub fn check_double_esc(now_ms: u64, prev_ms: u64) -> bool {
    prev_ms > 0 && now_ms.saturating_sub(prev_ms) <= 1000
}

/// Evaluates an Escape event ignoring held-key repeats and returning `(triggered, next_prev_ms)`.
pub fn check_double_esc_event(now_ms: u64, prev_ms: u64, is_repeat: bool) -> (bool, u64) {
    if is_repeat {
        return (false, prev_ms);
    }
    if check_double_esc(now_ms, prev_ms) {
        (true, 0)
    } else {
        (false, now_ms)
    }
}

/// Returns whether bare `Esc` should stay globally captured.
/// Kept active while either UI/voice requests it OR the guide overlay/AI pointer is pinned on screen.
pub fn should_capture_escape(ui_or_voice_capture: bool, guide_pinned: bool) -> bool {
    ui_or_voice_capture || guide_pinned
}

/// Pins/unpins global bare-`Esc` capture on behalf of the guide overlay / live AI pointer so
/// `ui/window.rs` reconciliation or `cancel_all_voice()` after the 1st `Esc` cannot unregister
/// `HOTKEY_ESCAPE` before the 2nd `Esc` arrives.
pub fn set_guide_esc_pin(pinned: bool) {
    let prev = GUIDE_ESC_PINNED.swap(pinned, Ordering::SeqCst);
    if prev == pinned {
        return;
    }
    let tid = HOTKEY_THREAD_ID.load(Ordering::SeqCst);
    if tid != 0 {
        unsafe {
            PostThreadMessageW(tid, WM_APP_ESC_SET, if pinned { 1 } else { 0 }, 0);
        }
    }
}

pub fn is_guide_esc_pinned() -> bool {
    GUIDE_ESC_PINNED.load(Ordering::SeqCst)
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub const WM_HOTKEY: u32 = 0x0312;
pub const WM_APP_ESC_SET: u32 = 0x8002;
pub const WM_APP_HOTKEYS_RELOAD: u32 = 0x8003;
pub const WM_APP_HOTKEYS_PAUSE: u32 = 0x8004;
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

pub const HOTKEY_COMMAND: i32 = 1;
pub const HOTKEY_DICTATE: i32 = 2;
pub const HOTKEY_ESCAPE: i32 = 3;
pub const HOTKEY_LIVE: i32 = 4;
pub const HOTKEY_CHAT: i32 = 5;
pub const HOTKEY_SCREEN_AI: i32 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyBindings {
    pub voice: String,
    pub dictate: String,
    pub ask: String,
    pub chat: String,
    pub screen_ai: String,
}

impl Default for HotkeyBindings {
    fn default() -> Self {
        Self {
            voice: "Ctrl+Alt+V".to_string(),
            dictate: "Ctrl+Alt+D".to_string(),
            ask: "Ctrl+Alt+C".to_string(),
            chat: "Alt+C".to_string(),
            screen_ai: "Ctrl+Alt+Z".to_string(),
        }
    }
}

impl HotkeyBindings {
    pub fn from_settings(s: &Settings) -> Self {
        let def = Self::default();
        Self {
            voice: if s.hotkey_voice.trim().is_empty() { def.voice } else { s.hotkey_voice.clone() },
            dictate: if s.hotkey_dictate.trim().is_empty() { def.dictate } else { s.hotkey_dictate.clone() },
            ask: if s.hotkey_ask.trim().is_empty() { def.ask } else { s.hotkey_ask.clone() },
            chat: if s.hotkey_chat.trim().is_empty() { def.chat } else { s.hotkey_chat.clone() },
            screen_ai: if s.hotkey_screen_ai.trim().is_empty() { def.screen_ai } else { s.hotkey_screen_ai.clone() },
        }
    }
}

fn parse_key_token(tok: &str) -> Option<u32> {
    let up = tok.trim().to_uppercase();
    if up.len() == 1 {
        let b = up.as_bytes()[0];
        if b.is_ascii_alphabetic() || b.is_ascii_digit() {
            return Some(b as u32);
        }
        return match b {
            b'`' => Some(0xC0),
            b'-' => Some(0xBD),
            b'=' => Some(0xBB),
            b'[' => Some(0xDB),
            b']' => Some(0xDD),
            b'\\' => Some(0xDC),
            b';' => Some(0xBA),
            b'\'' => Some(0xDE),
            b',' => Some(0xBC),
            b'.' => Some(0xBE),
            b'/' => Some(0xBF),
            _ => None,
        };
    }
    match up.as_str() {
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        "SPACE" => Some(0x20),
        "TAB" => Some(0x09),
        "INSERT" | "INS" => Some(0x2D),
        "DELETE" | "DEL" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PGUP" | "PAGEUP" => Some(0x21),
        "PGDN" | "PAGEDOWN" => Some(0x22),
        "UP" => Some(0x26),
        "DOWN" => Some(0x28),
        "LEFT" => Some(0x25),
        "RIGHT" => Some(0x27),
        _ => None,
    }
}

fn vk_to_label(vk: u32) -> Option<String> {
    if (0x41..=0x5A).contains(&vk) || (0x30..=0x39).contains(&vk) {
        return Some((vk as u8 as char).to_string());
    }
    if (0x70..=0x7B).contains(&vk) {
        return Some(format!("F{}", vk - 0x70 + 1));
    }
    let s = match vk {
        0x20 => "Space",
        0x09 => "Tab",
        0x2D => "Insert",
        0x2E => "Delete",
        0x24 => "Home",
        0x23 => "End",
        0x21 => "PgUp",
        0x22 => "PgDn",
        0x26 => "Up",
        0x28 => "Down",
        0x25 => "Left",
        0x27 => "Right",
        0xC0 => "`",
        0xBD => "-",
        0xBB => "=",
        0xDB => "[",
        0xDD => "]",
        0xDC => "\\",
        0xBA => ";",
        0xDE => "'",
        0xBC => ",",
        0xBE => ".",
        0xBF => "/",
        _ => return None,
    };
    Some(s.to_string())
}

/// Parses `"Ctrl+Alt+V"`, `"Shift+F9"`, etc. into `(fsModifiers | MOD_NOREPEAT, vk)`.
/// Rejects bare non-function keys and `Esc`.
pub fn parse_hotkey(spec: &str) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    let mut vk: Option<u32> = None;
    for raw in spec.split('+') {
        let tok = raw.trim();
        if tok.is_empty() {
            return None;
        }
        match tok.to_uppercase().as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL,
            "ALT" | "MENU" => mods |= MOD_ALT,
            "SHIFT" => mods |= MOD_SHIFT,
            "WIN" | "SUPER" => mods |= MOD_WIN,
            _ => {
                if vk.is_some() {
                    return None;
                }
                vk = parse_key_token(tok);
                vk?;
            }
        }
    }
    let code = vk?;
    if mods == 0 && !(0x70..=0x7B).contains(&code) {
        return None;
    }
    Some((mods | MOD_NOREPEAT, code))
}

/// Formats a live key press into a normalized shortcut string (`"Ctrl+Alt+V"`),
/// returning `None` for standalone modifiers, `Esc`, or unmodified letter/digit keys.
pub fn format_hotkey_key_event(vk: u32, ctrl: bool, alt: bool, shift: bool) -> Option<String> {
    if matches!(vk, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C | 0x1B) {
        return None;
    }
    if !(ctrl || alt || shift) && !(0x70..=0x7B).contains(&vk) {
        return None;
    }
    let key_lbl = vk_to_label(vk)?;
    let mut parts = Vec::with_capacity(4);
    if ctrl {
        parts.push("Ctrl".to_string());
    }
    if alt {
        parts.push("Alt".to_string());
    }
    if shift {
        parts.push("Shift".to_string());
    }
    parts.push(key_lbl);
    Some(parts.join("+"))
}

#[allow(clippy::upper_case_acronyms)]
type HWND = *mut c_void;
#[allow(clippy::upper_case_acronyms)]
type HHOOK = *mut c_void;
#[allow(clippy::upper_case_acronyms)]
type HMODULE = *mut c_void;
type LowLevelKeyboardProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

#[repr(C)]
#[allow(non_snake_case, clippy::upper_case_acronyms)]
struct KBDLLHOOKSTRUCT {
    vkCode: u32,
    scanCode: u32,
    flags: u32,
    time: u32,
    dwExtraInfo: usize,
}

#[repr(C)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[allow(non_snake_case)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: usize,
    pub lParam: isize,
    pub time: u32,
    pub pt: POINT,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterHotKey(hWnd: HWND, id: i32, fsModifiers: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hWnd: HWND, id: i32) -> i32;
    fn GetMessageW(lpMsg: *mut MSG, hWnd: HWND, wMsgFilterMin: u32, wMsgFilterMax: u32) -> i32;
    fn PostThreadMessageW(idThread: u32, msg: u32, wParam: usize, lParam: isize) -> i32;
    fn SetWindowsHookExW(
        idHook: i32,
        lpfn: LowLevelKeyboardProc,
        hmod: HMODULE,
        dwThreadId: u32,
    ) -> HHOOK;
    fn UnhookWindowsHookEx(hhk: HHOOK) -> i32;
    fn CallNextHookEx(hhk: HHOOK, nCode: i32, wParam: usize, lParam: isize) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetModuleHandleW(lpModuleName: *const u16) -> HMODULE;
}

unsafe extern "system" fn esc_ll_hook_proc(code: i32, wparam: usize, lparam: isize) -> isize {
    if code >= 0 && ESC_HOOK_ACTIVE.load(Ordering::Relaxed) && lparam != 0 {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        if kb.vkCode == 0x1B {
            if should_ignore_escape_ll(kb.flags, kb.dwExtraInfo) {
                return CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam);
            }
            if wparam == WM_KEYUP_LL || wparam == WM_SYSKEYUP_LL {
                ESC_KEY_HELD.store(false, Ordering::Relaxed);
                return CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam);
            }
            if wparam == WM_KEYDOWN_LL || wparam == WM_SYSKEYDOWN_LL {
                let is_repeat = ESC_KEY_HELD.swap(true, Ordering::Relaxed);
                if !is_repeat {
                    let now = now_epoch_ms();
                    let prev = LAST_ESC_MS.load(Ordering::Relaxed);
                    let (triggered, next_prev) = check_double_esc_event(now, prev, false);
                    LAST_ESC_MS.store(next_prev, Ordering::Relaxed);
                    if let Some(busy) = ESC_HOOK_BUSY.get() {
                        busy.store(false, Ordering::Relaxed);
                    }
                    if let Some(ui) = ESC_HOOK_UI.get() {
                        if triggered {
                            crate::backend::logfile::append(
                                "[hotkey] escape x2 -> AI kill switch",
                            );
                            ui.send(UiEvent::AiKillSwitchTriggered);
                        }
                        crate::backend::logfile::append("[hotkey] escape (physical) -> abort");
                        ui.send(UiEvent::HotkeyVoiceStop);
                        ui.send(UiEvent::HotkeyPttAbort {
                            mode: PttAbortReason::User,
                        });
                    }
                }
                return 1;
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

unsafe fn register_hotkey_bindings(b: &HotkeyBindings) -> Vec<String> {
    let mut failed = Vec::new();
    let entries = [
        (HOTKEY_COMMAND, b.voice.as_str(), "Voice AI"),
        (HOTKEY_DICTATE, b.dictate.as_str(), "Dikte"),
        (HOTKEY_CHAT, b.chat.as_str(), "Chat AI"),
        (HOTKEY_LIVE, b.ask.as_str(), "Ask AI"),
        (HOTKEY_SCREEN_AI, b.screen_ai.as_str(), "Layar ke AI"),
    ];
    for (id, spec, _) in entries {
        if let Some((mods, vk)) = parse_hotkey(spec) {
            if RegisterHotKey(std::ptr::null_mut(), id, mods, vk) == 0 {
                failed.push(spec.to_string());
            }
        } else {
            failed.push(format!("{} (invalid)", spec));
        }
    }
    failed
}

unsafe fn unregister_action_hotkeys() {
    UnregisterHotKey(std::ptr::null_mut(), HOTKEY_COMMAND);
    UnregisterHotKey(std::ptr::null_mut(), HOTKEY_DICTATE);
    UnregisterHotKey(std::ptr::null_mut(), HOTKEY_CHAT);
    UnregisterHotKey(std::ptr::null_mut(), HOTKEY_LIVE);
    UnregisterHotKey(std::ptr::null_mut(), HOTKEY_SCREEN_AI);
}

#[derive(Clone)]
pub struct HotkeyManager {
    is_busy: Arc<AtomicBool>,
    is_live: Arc<AtomicBool>,
    esc_captured: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    thread_id: Arc<AtomicU32>,
    bindings: Arc<Mutex<HotkeyBindings>>,
    reg_failed: Arc<Mutex<Vec<String>>>,
}

impl HotkeyManager {
    pub fn new() -> Self {
        Self {
            is_busy: Arc::new(AtomicBool::new(false)),
            is_live: Arc::new(AtomicBool::new(false)),
            esc_captured: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            thread_id: Arc::new(AtomicU32::new(0)),
            bindings: Arc::new(Mutex::new(HotkeyBindings::default())),
            reg_failed: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn registration_failures(&self) -> Vec<String> {
        self.reg_failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_busy(&self, busy: bool) {
        self.is_busy.store(busy, Ordering::Relaxed);
    }

    pub fn is_busy(&self) -> bool {
        self.is_busy.load(Ordering::Relaxed)
    }

    pub fn set_live(&self, live: bool) {
        self.is_live.store(live, Ordering::Relaxed);
    }

    pub fn is_live(&self) -> bool {
        self.is_live.load(Ordering::Relaxed)
    }

    pub fn is_escape_captured(&self) -> bool {
        should_capture_escape(
            self.esc_captured.load(Ordering::SeqCst),
            GUIDE_ESC_PINNED.load(Ordering::SeqCst),
        )
    }

    pub fn reload_bindings(&self, next: HotkeyBindings) {
        if let Ok(mut g) = self.bindings.lock() {
            if *g == next {
                return;
            }
            *g = next;
        }
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_APP_HOTKEYS_RELOAD, 0, 0);
            }
        }
    }

    pub fn set_paused(&self, pause: bool) {
        let prev = self.paused.swap(pause, Ordering::SeqCst);
        if prev == pause {
            return;
        }
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_APP_HOTKEYS_PAUSE, if pause { 1 } else { 0 }, 0);
            }
        }
    }

    /// Dynamically captures/releases bare `Esc` ONLY while voice/TTS/approval/ask overlay is active,
    /// so `Esc` in every other Windows application works normally when DeskNotch is idle.
    pub fn set_escape_captured(&self, enable: bool) {
        let prev = self.esc_captured.swap(enable, Ordering::SeqCst);
        if prev == enable {
            return;
        }
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_APP_ESC_SET, if enable { 1 } else { 0 }, 0);
            }
        }
    }

    pub fn start_listener(&self, ui: UiSender, initial: HotkeyBindings) {
        if let Ok(mut g) = self.bindings.lock() {
            *g = initial;
        }
        let is_busy = Arc::clone(&self.is_busy);
        let esc_captured = Arc::clone(&self.esc_captured);
        let paused = Arc::clone(&self.paused);
        let thread_id = Arc::clone(&self.thread_id);
        let bindings = Arc::clone(&self.bindings);
        let reg_failed = Arc::clone(&self.reg_failed);

        std::thread::spawn(move || {
            unsafe {
                let tid = GetCurrentThreadId();
                thread_id.store(tid, Ordering::SeqCst);
                HOTKEY_THREAD_ID.store(tid, Ordering::SeqCst);

                let init_b = bindings.lock().map(|g| g.clone()).unwrap_or_default();
                let failures = register_hotkey_bindings(&init_b);
                if let Ok(mut f) = reg_failed.lock() {
                    *f = failures.clone();
                }
                if !failures.is_empty() {
                    ui.send(UiEvent::HotkeyRegistrationFailures(failures));
                }

                let _ = ESC_HOOK_UI.set(ui.clone());
                let _ = ESC_HOOK_BUSY.set(Arc::clone(&is_busy));

                let mut esc_hook: HHOOK = std::ptr::null_mut();
                let mut esc_registered = false;
                let mut esc_fail_logged = false;
                let install_esc = |hook: &mut HHOOK, reg: &mut bool| -> bool {
                    if !hook.is_null() || *reg {
                        return true;
                    }
                    let hmod = GetModuleHandleW(std::ptr::null());
                    let h = SetWindowsHookExW(WH_KEYBOARD_LL, esc_ll_hook_proc, hmod, 0);
                    if !h.is_null() {
                        *hook = h;
                        ESC_KEY_HELD.store(false, Ordering::Relaxed);
                        ESC_HOOK_ACTIVE.store(true, Ordering::SeqCst);
                        return true;
                    }
                    if RegisterHotKey(std::ptr::null_mut(), HOTKEY_ESCAPE, MOD_NOREPEAT, 0x1B) != 0
                    {
                        *reg = true;
                        return true;
                    }
                    false
                };
                let uninstall_esc = |hook: &mut HHOOK, reg: &mut bool| {
                    ESC_HOOK_ACTIVE.store(false, Ordering::SeqCst);
                    ESC_KEY_HELD.store(false, Ordering::Relaxed);
                    if !hook.is_null() {
                        UnhookWindowsHookEx(*hook);
                        *hook = std::ptr::null_mut();
                    }
                    if *reg {
                        UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ESCAPE);
                        *reg = false;
                    }
                };
                let want_init = should_capture_escape(
                    esc_captured.load(Ordering::SeqCst),
                    GUIDE_ESC_PINNED.load(Ordering::SeqCst),
                );
                if want_init && !install_esc(&mut esc_hook, &mut esc_registered) {
                    esc_fail_logged = true;
                    crate::backend::logfile::append("[hotkey] register escape failed");
                }
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    if msg.message == WM_APP_HOTKEYS_PAUSE {
                        unregister_action_hotkeys();
                        let is_paused = paused.load(Ordering::SeqCst);
                        if !is_paused {
                            let cur = bindings.lock().map(|g| g.clone()).unwrap_or_default();
                            let fails = register_hotkey_bindings(&cur);
                            if let Ok(mut f) = reg_failed.lock() {
                                *f = fails.clone();
                            }
                            ui.send(UiEvent::HotkeyRegistrationFailures(fails));
                        }
                        continue;
                    }

                    if msg.message == WM_APP_HOTKEYS_RELOAD {
                        unregister_action_hotkeys();
                        if !paused.load(Ordering::SeqCst) {
                            let cur = bindings.lock().map(|g| g.clone()).unwrap_or_default();
                            let fails = register_hotkey_bindings(&cur);
                            if let Ok(mut f) = reg_failed.lock() {
                                *f = fails.clone();
                            }
                            ui.send(UiEvent::HotkeyRegistrationFailures(fails));
                        }
                        continue;
                    }

                    if msg.message == WM_APP_ESC_SET {
                        let want = should_capture_escape(
                            esc_captured.load(Ordering::SeqCst),
                            GUIDE_ESC_PINNED.load(Ordering::SeqCst),
                        );
                        if want && esc_hook.is_null() && !esc_registered {
                            if install_esc(&mut esc_hook, &mut esc_registered) {
                                esc_fail_logged = false;
                            } else {
                                if !GUIDE_ESC_PINNED.load(Ordering::SeqCst) {
                                    esc_captured.store(false, Ordering::SeqCst);
                                }
                                if !esc_fail_logged {
                                    esc_fail_logged = true;
                                    crate::backend::logfile::append(
                                        "[hotkey] register escape failed",
                                    );
                                }
                            }
                        } else if !want {
                            esc_fail_logged = false;
                            LAST_ESC_MS.store(0, Ordering::Relaxed);
                            uninstall_esc(&mut esc_hook, &mut esc_registered);
                        }
                        continue;
                    }

                    if msg.message == WM_HOTKEY {
                        match msg.wParam as i32 {
                            HOTKEY_COMMAND => {
                                let busy = is_busy.load(Ordering::Relaxed);
                                crate::backend::logfile::append(&format!(
                                    "[hotkey] cmd busy={} -> {}",
                                    busy,
                                    if busy { "finish" } else { "start" }
                                ));
                                if busy {
                                    is_busy.store(false, Ordering::Relaxed);
                                    ui.send(UiEvent::HotkeyFinishPtt);
                                } else {
                                    is_busy.store(true, Ordering::Relaxed);
                                    ui.send(UiEvent::HotkeyPttStart {
                                        mode: PttMode::Command,
                                    });
                                }
                            }
                            HOTKEY_DICTATE => {
                                let busy = is_busy.load(Ordering::Relaxed);
                                crate::backend::logfile::append(&format!(
                                    "[hotkey] dictate busy={} -> {}",
                                    busy,
                                    if busy { "finish" } else { "start" }
                                ));
                                if busy {
                                    is_busy.store(false, Ordering::Relaxed);
                                    ui.send(UiEvent::HotkeyFinishPtt);
                                } else {
                                    is_busy.store(true, Ordering::Relaxed);
                                    ui.send(UiEvent::HotkeyPttStart {
                                        mode: PttMode::Dictate,
                                    });
                                }
                            }
                            HOTKEY_ESCAPE => {
                                let now = now_epoch_ms();
                                let prev = LAST_ESC_MS.load(Ordering::Relaxed);
                                let (triggered, next_prev) =
                                    check_double_esc_event(now, prev, false);
                                LAST_ESC_MS.store(next_prev, Ordering::Relaxed);
                                if triggered {
                                    crate::backend::logfile::append(
                                        "[hotkey] escape x2 -> AI kill switch",
                                    );
                                    ui.send(UiEvent::AiKillSwitchTriggered);
                                }
                                is_busy.store(false, Ordering::Relaxed);
                                crate::backend::logfile::append("[hotkey] escape -> abort");
                                ui.send(UiEvent::HotkeyVoiceStop);
                                ui.send(UiEvent::HotkeyPttAbort {
                                    mode: PttAbortReason::User,
                                });
                            }
                            HOTKEY_CHAT => {
                                crate::backend::logfile::append("[hotkey] chat -> open chat");
                                ui.send(UiEvent::HotkeyOpenChat);
                            }
                            HOTKEY_LIVE => {
                                crate::backend::logfile::append("[hotkey] ask -> open ask");
                                ui.send(UiEvent::HotkeyOpenAsk);
                            }
                            HOTKEY_SCREEN_AI => {
                                crate::backend::logfile::append(
                                    "[hotkey] screen_ai -> capture fullscreen",
                                );
                                ui.send(UiEvent::HotkeyScreenAi);
                            }
                            _ => {}
                        }
                    }
                }

                unregister_action_hotkeys();
                uninstall_esc(&mut esc_hook, &mut esc_registered);
                HOTKEY_THREAD_ID.store(0, Ordering::SeqCst);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        check_double_esc, check_double_esc_event, format_hotkey_key_event, parse_hotkey,
        should_capture_escape, should_ignore_escape_ll, LLKHF_INJECTED, MOD_ALT, MOD_CONTROL,
        MOD_NOREPEAT, MOD_SHIFT,
    };

    #[test]
    fn parses_valid_and_rejects_bare_hotkeys() {
        assert_eq!(parse_hotkey("Ctrl+Alt+V"), Some((MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x56)));
        assert_eq!(parse_hotkey("alt + c"), Some((MOD_ALT | MOD_NOREPEAT, 0x43)));
        assert_eq!(parse_hotkey("Shift+Alt+Space"), Some((MOD_SHIFT | MOD_ALT | MOD_NOREPEAT, 0x20)));
        assert_eq!(parse_hotkey("F9"), Some((MOD_NOREPEAT, 0x78)));

        assert_eq!(parse_hotkey("V"), None);
        assert_eq!(parse_hotkey("Esc"), None);
        assert_eq!(parse_hotkey(""), None);
    }

    #[test]
    fn formats_key_events_safely() {
        assert_eq!(
            format_hotkey_key_event(0x56, true, true, false),
            Some("Ctrl+Alt+V".to_string())
        );
        assert_eq!(
            format_hotkey_key_event(0x78, false, false, false),
            Some("F9".to_string())
        );
        // Reject bare letters, Esc, and modifier-only keys
        assert_eq!(format_hotkey_key_event(0x56, false, false, false), None);
        assert_eq!(format_hotkey_key_event(0x1B, true, false, false), None);
        assert_eq!(format_hotkey_key_event(0x11, true, false, false), None);
    }

    #[test]
    fn double_esc_triggers_within_1000ms() {
        assert!(!check_double_esc(1000, 0));
        assert!(check_double_esc(1000, 900));
        assert!(check_double_esc(2000, 1000));
        assert!(!check_double_esc(2001, 1000));
        assert!(check_double_esc(500, 500));
    }

    #[test]
    fn double_esc_event_ignores_key_repeat_and_resets_after_trigger() {
        // First tap records timestamp
        assert_eq!(check_double_esc_event(1000, 0, false), (false, 1000));
        // Auto-repeat while holding Esc must NOT trigger and preserves first tap time
        assert_eq!(check_double_esc_event(1150, 1000, true), (false, 1000));
        assert_eq!(check_double_esc_event(1300, 1000, true), (false, 1000));
        // Real second tap within 1000ms triggers kill switch and resets prev_ms to 0
        assert_eq!(check_double_esc_event(1650, 1000, false), (true, 0));
        // A third tap right after reset starts a new sequence instead of firing again
        assert_eq!(check_double_esc_event(1800, 0, false), (false, 1800));
        // Slow tap beyond 1000ms replaces prev_ms without triggering
        assert_eq!(check_double_esc_event(3000, 1800, false), (false, 3000));
    }

    #[test]
    fn escape_stays_captured_while_guide_pinned_even_if_ui_releases() {
        assert!(!should_capture_escape(false, false));
        assert!(should_capture_escape(true, false));
        // Simulates ui/window.rs or cancel_all_voice() clearing ui_or_voice_capture after 1st Esc
        assert!(should_capture_escape(false, true));
        assert!(should_capture_escape(true, true));
    }

    #[test]
    fn synthetic_escape_is_ignored_while_physical_escape_is_captured() {
        assert!(!should_ignore_escape_ll(0, 0));
        assert!(should_ignore_escape_ll(LLKHF_INJECTED, 0));
        assert!(should_ignore_escape_ll(
            0,
            crate::backend::ui_auto::SELABAR_SYNTHETIC_INPUT_TAG
        ));
        assert!(should_ignore_escape_ll(
            LLKHF_INJECTED,
            crate::backend::ui_auto::SELABAR_SYNTHETIC_INPUT_TAG
        ));
    }
}
