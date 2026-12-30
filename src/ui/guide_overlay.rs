//! Native Direct2D Freefall-style Persistent AI Pointer, Countdown Pill & Guide Overlay.
//!
//! Renders on a dedicated Win32 layered message-pump thread (`WDA_EXCLUDEFROMCAPTURE`):
//! - Persistent live AI pointer cursor with spring glide (`Thinking`, `Acting`, `Paused`, `Confirming`)
//! - Freefall-style clickable Countdown Confirmation Pill (`[15] Action in 15 s | Cancel | Now`)
//!   using dynamic selective click-through (`WS_EX_TRANSPARENT` toggled ONLY while hovering the pill)
//! - Persistent multi-annotation drawing canvas (`rect`, `circle`, `pulse`, `arrow`, `underline`,
//!   `freehand` / scribble polylines, and `text` callout cards) with `append_steps`
//! - Auto-advance on click for interactive step-by-step guides
//! - 0% idle CPU/GPU overhead when both annotations and pointer are hidden.

use crate::events::{GuideAnnotation, UiEvent, UiSender};
use crate::ui::d2d::{Color, D2dEngine, Rect, TextAlign, TextStyle};
use crate::ui::window::DibSurface;
use std::cell::RefCell;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::oneshot;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, SetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetSystemMetrics, GetWindowDisplayAffinity, GetWindowLongPtrW, KillTimer, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor, SetPropW, SetTimer,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    UpdateLayeredWindow, UpdateLayeredWindowIndirect,
    CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_HAND,
    MA_NOACTIVATE, MSG, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, UPDATELAYEREDWINDOWINFO, WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_CLOSE,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_APP_GUIDE_WAKE: u32 = WM_APP + 41;
const TIMER_GUIDE_ID: usize = 7;
const GUIDE_TIMER_INTERVAL_MS: u32 = 16;
const CLICK_HIT_PAD_PX: i32 = 16;

// Calm Apple-inspired overlay palette (refined desaturated indicators, zero neon glow)
const ACCENT_SKY: Color = Color::rgb(56, 189, 248); // #38BDF8 (guide annotations)
const ACCENT_SKY_SOFT: Color = Color::rgb(125, 211, 252); // #7DD3FC
const ACCENT_AMBER: Color = Color::rgb(245, 158, 11); // #F59E0B (guide annotations)
const ACCENT_EMERALD: Color = Color::rgb(16, 185, 129); // #10B981
const ACCENT_ROSE: Color = Color::rgb(251, 113, 133); // #FB7185
const PILL_DOT_THINK: Color = Color::rgba(226, 232, 240, 0.88);
const PILL_DOT_ACT: Color = Color::rgba(236, 230, 216, 0.90);
const PILL_DOT_OK: Color = Color::rgb(138, 196, 165);
const PILL_DOT_ERR: Color = Color::rgb(218, 138, 144);
const CARD_BG: Color = Color::rgba(14, 16, 22, 0.93);
const CARD_BORDER: Color = Color::white(0.14);
const NOTE_BG: Color = Color::rgba(15, 20, 28, 0.80);
const NOTE_BORDER: Color = Color::white(0.16);
const PILL_BG: Color = Color::rgba(20, 22, 27, 0.92);
const PILL_BORDER: Color = Color::white(0.10);
const DISMISS_PILL_BG: Color = Color::rgba(18, 22, 30, 0.88);
const POINTER_SPRING_OMEGA: f32 = 17.5;
const SCROLL_ANIM_MS: u64 = 1100;
const DONE_OK_ANIM_MS: u64 = 2400;
const DONE_ERR_ANIM_MS: u64 = 3800;
const NOTE_STACK_GAP_PX: f32 = 10.0;

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn color_from_name(name: &str, default: Color) -> Color {
    match name.trim().to_ascii_lowercase().as_str() {
        "amber" | "orange" | "yellow" => ACCENT_AMBER,
        "sky" | "blue" | "cyan" => ACCENT_SKY,
        "emerald" | "green" => ACCENT_EMERALD,
        "rose" | "red" | "pink" => ACCENT_ROSE,
        "white" => Color::white(0.95),
        _ => default,
    }
}

fn normalize_scroll_dir(dir: &str) -> &'static str {
    match dir.trim().to_ascii_lowercase().as_str() {
        "up" | "atas" | "u" => "up",
        "left" | "kiri" | "l" => "left",
        "right" | "kanan" | "r" => "right",
        _ => "down",
    }
}

fn scroll_dir_label(dir: &str, amount: i32) -> String {
    let base = match normalize_scroll_dir(dir) {
        "up" => "Scroll atas",
        "left" => "Scroll kiri",
        "right" => "Scroll kanan",
        _ => "Scroll bawah",
    };
    let mag = amount.unsigned_abs();
    if mag > 1 {
        format!("{base} · {mag}")
    } else {
        base.to_string()
    }
}

/// Returns true for concise math/calculation expressions so whiteboard notes use tabular mono.
pub fn is_math_note(text: &str) -> bool {
    let has_digit = text.chars().any(|c| c.is_ascii_digit());
    let has_op = text.chars().any(|c| {
        matches!(
            c,
            '=' | '+' | '×' | '*' | '/' | '÷' | '−' | '^' | '%' | '≈' | '≤' | '≥'
        )
    });
    has_digit && has_op
}

/// Critically-damped pointer glide state (`zeta = 1.0`) with zero overshoot and zero oscillation.
#[derive(Debug, Clone, Copy, Default)]
pub struct PointerMotion {
    pub initialized: bool,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub target_x: f32,
    pub target_y: f32,
    pub arrived: bool,
}

impl PointerMotion {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn step(&mut self, tx: f32, ty: f32, dt: f32) -> bool {
        if !self.initialized {
            self.x = tx;
            self.y = ty;
            self.vx = 0.0;
            self.vy = 0.0;
            self.target_x = tx;
            self.target_y = ty;
            self.initialized = true;
            self.arrived = true;
            return true;
        }

        let target_changed =
            (tx - self.target_x).abs() > 0.5 || (ty - self.target_y).abs() > 0.5;
        if target_changed {
            self.target_x = tx;
            self.target_y = ty;
            let ndx = tx - self.x;
            let ndy = ty - self.y;
            let ndist = (ndx * ndx + ndy * ndy).sqrt();
            if ndist <= 0.75 {
                self.x = tx;
                self.y = ty;
                self.vx = 0.0;
                self.vy = 0.0;
                self.arrived = true;
                return true;
            }
            // Project existing velocity onto the new direction and clamp to [0, omega * ndist]
            // so mid-flight retargets never kick backwards or overshoot the target.
            let ux = ndx / ndist;
            let uy = ndy / ndist;
            let proj = (self.vx * ux + self.vy * uy).clamp(0.0, POINTER_SPRING_OMEGA * ndist);
            self.vx = ux * proj;
            self.vy = uy * proj;
            self.arrived = false;
        }

        if self.arrived {
            self.x = self.target_x;
            self.y = self.target_y;
            self.vx = 0.0;
            self.vy = 0.0;
            return true;
        }

        let safe_dt = dt.clamp(0.0005, 0.05);
        let omega = POINTER_SPRING_OMEGA;
        let dx = self.x - self.target_x;
        let dy = self.y - self.target_y;
        let e = (-omega * safe_dt).exp();
        let tx_step = (self.vx + omega * dx) * safe_dt;
        let ty_step = (self.vy + omega * dy) * safe_dt;
        self.x = self.target_x + (dx + tx_step) * e;
        self.y = self.target_y + (dy + ty_step) * e;
        self.vx = (self.vx - omega * tx_step) * e;
        self.vy = (self.vy - omega * ty_step) * e;

        let rem_dist = ((self.target_x - self.x).powi(2) + (self.target_y - self.y).powi(2)).sqrt();
        let speed = (self.vx.powi(2) + self.vy.powi(2)).sqrt();
        if rem_dist < 0.75 && speed < 10.0 {
            self.x = self.target_x;
            self.y = self.target_y;
            self.vx = 0.0;
            self.vy = 0.0;
            self.arrived = true;
        }
        self.arrived
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum AiPointerState {
    #[default]
    Hidden,
    Thinking {
        x: i32,
        y: i32,
        status: String,
        started_ms: u64,
    },
    Acting {
        x: i32,
        y: i32,
        label: String,
        started_ms: u64,
    },
    Scrolling {
        x: i32,
        y: i32,
        dir: String,
        amount: i32,
        started_ms: u64,
    },
    Paused {
        x: i32,
        y: i32,
        reason: String,
    },
    Confirming {
        id: String,
        x: i32,
        y: i32,
        label: String,
        total_secs: u32,
        auto_confirm_on_timeout: bool,
        created_ms: u64,
    },
    Done {
        x: i32,
        y: i32,
        status: String,
        ok: bool,
        started_ms: u64,
    },
}

impl AiPointerState {
    pub fn is_visible(&self) -> bool {
        !matches!(self, Self::Hidden)
    }

    pub fn coords(&self) -> Option<(i32, i32)> {
        match self {
            Self::Hidden => None,
            Self::Thinking { x, y, .. }
            | Self::Acting { x, y, .. }
            | Self::Scrolling { x, y, .. }
            | Self::Paused { x, y, .. }
            | Self::Confirming { x, y, .. }
            | Self::Done { x, y, .. } => Some((*x, *y)),
        }
    }
}

#[derive(Default)]
struct GuideOverlayState {
    steps: Vec<GuideAnnotation>,
    active_idx: usize,
    visible: bool,
    pointer: AiPointerState,
    last_xy: Option<(i32, i32)>,
    pending_confirm: Option<oneshot::Sender<bool>>,
    version: u64,
    clear_gen: u64,
}

impl GuideOverlayState {
    /// The "Dijeda" pill stays until the user answers it, whatever the agent wants to show.
    fn waits_for_user(&self) -> bool {
        self.pending_confirm.is_some() && matches!(self.pointer, AiPointerState::Paused { .. })
    }
}

fn sync_esc_pin(st: &GuideOverlayState) {
    let active = st.visible && (!st.steps.is_empty() || st.pointer.is_visible());
    crate::voice::hotkey::set_guide_esc_pin(active);
}

#[derive(Clone, Default)]
pub struct GuideOverlayController {
    state: Arc<Mutex<GuideOverlayState>>,
    overlay_hwnd: Arc<AtomicIsize>,
    started_thread: Arc<AtomicBool>,
}

impl GuideOverlayController {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lazily spawns ONE dedicated Win32 message-pump thread for the overlay.
    /// `D2dEngine` is created and owned exclusively inside that thread.
    pub fn ensure_window_started(&self, ui: UiSender) {
        if self
            .started_thread
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let controller = self.clone();
        let res = std::thread::Builder::new()
            .name("selabar-guide-overlay".into())
            .spawn(move || {
                if let Err(err) = run_overlay_thread(controller.clone(), ui) {
                    eprintln!("[guide_overlay] overlay thread exited with error: {err}");
                }
                controller.overlay_hwnd.store(0, Ordering::Release);
                controller.started_thread.store(false, Ordering::Release);
            });
        if let Err(err) = res {
            eprintln!("[guide_overlay] failed to spawn overlay thread: {err}");
            self.started_thread.store(false, Ordering::Release);
        }
    }

    pub fn set_steps(&self, steps: Vec<GuideAnnotation>) {
        {
            let mut st = self.lock_state();
            st.steps = steps;
            st.active_idx = 0;
            st.visible = !st.steps.is_empty() || st.pointer.is_visible();
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Appends annotations to the persistent canvas without wiping existing drawings.
    pub fn append_steps(&self, mut more: Vec<GuideAnnotation>) {
        if more.is_empty() {
            return;
        }
        {
            let mut st = self.lock_state();
            for s in &mut more {
                s.persistent = true;
            }
            st.steps.extend(more);
            if st.steps.len() > 24 {
                let drain = st.steps.len() - 24;
                st.steps.drain(0..drain);
                st.active_idx = st.active_idx.saturating_sub(drain);
            }
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Displays the live AI pointer in `Thinking` state at `(x, y)` (critically-damped glide).
    pub fn set_pointer_thinking(&self, x: i32, y: i32, status: impl Into<String>) {
        {
            let mut st = self.lock_state();
            if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(false);
            }
            st.last_xy = Some((x, y));
            st.pointer = AiPointerState::Thinking {
                x,
                y,
                status: status.into(),
                started_ms: now_epoch_ms(),
            };
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Displays compact cursor-attached `Thinking` pill anchored to the real OS cursor.
    pub fn set_pointer_thinking_here(&self, status: impl Into<String>) {
        let fallback = live_cursor_pos().unwrap_or_else(primary_screen_center);
        {
            let mut st = self.lock_state();
            if st.waits_for_user() {
                return;
            }
            if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(false);
            }
            let (x, y) = st.last_xy.unwrap_or(fallback);
            st.last_xy = Some((x, y));
            st.pointer = AiPointerState::Thinking {
                x,
                y,
                status: status.into(),
                started_ms: now_epoch_ms(),
            };
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Displays a brief DeskDive/Freefall completion or error pill beside the real OS cursor.
    pub fn set_pointer_done_here(&self, status: impl Into<String>, ok: bool) {
        let live_pos = live_cursor_pos();
        {
            let mut st = self.lock_state();
            if st.waits_for_user() {
                return;
            }
            if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(false);
            }
            let (x, y) = live_pos
                .or(st.last_xy)
                .unwrap_or_else(primary_screen_center);
            st.last_xy = Some((x, y));
            st.pointer = AiPointerState::Done {
                x,
                y,
                status: status.into(),
                ok,
                started_ms: now_epoch_ms(),
            };
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Displays the live AI pointer gliding smoothly to `(x, y)`, pulsing a click ripple on arrival,
    /// and staying parked at `(x, y)`.
    pub fn set_pointer_acting(&self, x: i32, y: i32, label: impl Into<String>) {
        {
            let mut st = self.lock_state();
            if st.waits_for_user() {
                return;
            }
            if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(false);
            }
            st.last_xy = Some((x, y));
            st.pointer = AiPointerState::Acting {
                x,
                y,
                label: label.into(),
                started_ms: now_epoch_ms(),
            };
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Glides the AI pointer to `(x, y)` and animates directional scroll chevron pulses (`up`/`down`/`left`/`right`).
    pub fn set_pointer_scrolling(&self, x: i32, y: i32, dir: &str, amount: i32) {
        let norm_dir = normalize_scroll_dir(dir).to_string();
        {
            let mut st = self.lock_state();
            if st.waits_for_user() {
                return;
            }
            if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(false);
            }
            st.last_xy = Some((x, y));
            st.pointer = AiPointerState::Scrolling {
                x,
                y,
                dir: norm_dir,
                amount: amount.clamp(-50, 50),
                started_ms: now_epoch_ms(),
            };
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Animates directional scroll chevron pulses right where the pointer last acted/clicked.
    pub fn set_pointer_scrolling_here(&self, dir: &str, amount: i32) {
        let norm_dir = normalize_scroll_dir(dir).to_string();
        let fallback = primary_screen_center();
        {
            let mut st = self.lock_state();
            if st.waits_for_user() {
                return;
            }
            if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(false);
            }
            let (x, y) = st.last_xy.unwrap_or(fallback);
            st.last_xy = Some((x, y));
            st.pointer = AiPointerState::Scrolling {
                x,
                y,
                dir: norm_dir,
                amount: amount.clamp(-50, 50),
                started_ms: now_epoch_ms(),
            };
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Pauses the AI pointer at `(x, y)` with an amber `||` badge and clickable `Lanjut | Batal` pill.
    pub fn set_pointer_paused(
        &self,
        x: i32,
        y: i32,
        reason: impl Into<String>,
    ) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        {
            let mut st = self.lock_state();
            if let Some(old) = st.pending_confirm.take() {
                let _ = old.send(false);
            }
            st.last_xy = Some((x, y));
            st.pending_confirm = Some(tx);
            st.pointer = AiPointerState::Paused {
                x,
                y,
                reason: reason.into(),
            };
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
        rx
    }

    /// Displays the Freefall-style Countdown Confirmation Pill right at `(x, y)` with clickable
    /// `Cancel` and `Now` buttons and returns a `oneshot::Receiver<bool>`.
    pub fn request_countdown_confirm(
        &self,
        x: i32,
        y: i32,
        label: impl Into<String>,
        total_secs: u32,
        auto_confirm_on_timeout: bool,
    ) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        let now = now_epoch_ms();
        {
            let mut st = self.lock_state();
            if let Some(old) = st.pending_confirm.take() {
                let _ = old.send(false);
            }
            st.last_xy = Some((x, y));
            st.pending_confirm = Some(tx);
            st.pointer = AiPointerState::Confirming {
                id: format!("confirm-{now}"),
                x,
                y,
                label: label.into(),
                total_secs: total_secs.clamp(3, 60),
                auto_confirm_on_timeout,
                created_ms: now,
            };
            st.visible = true;
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
        rx
    }

    /// Resolves any active `Confirming` or `Paused` prompt and returns to `Hidden` (preserving drawings & `last_xy`).
    pub fn resolve_pending_confirm(&self, allow: bool) -> bool {
        let resolved = {
            let mut st = self.lock_state();
            let had = if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(allow);
                true
            } else {
                false
            };
            if matches!(
                st.pointer,
                AiPointerState::Confirming { .. } | AiPointerState::Paused { .. }
            ) {
                st.pointer = AiPointerState::Hidden;
                st.visible = !st.steps.is_empty();
                st.version = st.version.wrapping_add(1);
                sync_esc_pin(&st);
            }
            had
        };
        if resolved {
            self.wake_overlay();
        }
        resolved
    }

    /// Hides ONLY the AI pointer cursor while preserving persistent guide drawings and `last_xy`.
    pub fn hide_pointer(&self) {
        {
            let mut st = self.lock_state();
            if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(false);
            }
            st.pointer = AiPointerState::Hidden;
            st.visible = !st.steps.is_empty();
            st.version = st.version.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Hides the pointer only if it is in an active/in-progress state (`Thinking`, `Acting`,
    /// `Scrolling`, `Paused`, `Confirming`), preserving any brief `Done` status pill that may have
    /// already been displayed (e.g., `"Dive dihentikan"` on single-Esc cancel).
    pub fn hide_pointer_unless_done(&self) {
        let changed = {
            let mut st = self.lock_state();
            if matches!(st.pointer, AiPointerState::Hidden | AiPointerState::Done { .. }) {
                false
            } else {
                if let Some(tx) = st.pending_confirm.take() {
                    let _ = tx.send(false);
                }
                st.pointer = AiPointerState::Hidden;
                st.visible = !st.steps.is_empty();
                st.version = st.version.wrapping_add(1);
                sync_esc_pin(&st);
                true
            }
        };
        if changed {
            self.wake_overlay();
        }
    }

    /// Returns `true` while an active in-progress pointer pill (`Thinking`/`Acting`/`Scrolling`/`Paused`/`Confirming`) is shown.
    pub fn is_pointer_active(&self) -> bool {
        let st = self.lock_state();
        st.visible
            && !matches!(
                st.pointer,
                AiPointerState::Hidden | AiPointerState::Done { .. }
            )
    }

    /// Clears EVERYTHING (annotations, pointer, `last_xy`, pending confirmations) and hides the overlay.
    pub fn clear(&self) {
        {
            let mut st = self.lock_state();
            if let Some(tx) = st.pending_confirm.take() {
                let _ = tx.send(false);
            }
            st.steps.clear();
            st.active_idx = 0;
            st.pointer = AiPointerState::Hidden;
            st.last_xy = None;
            st.visible = false;
            st.version = st.version.wrapping_add(1);
            st.clear_gen = st.clear_gen.wrapping_add(1);
            sync_esc_pin(&st);
        }
        self.wake_overlay();
    }

    /// Advances to the next non-persistent guide step; returns `Some(new_idx)` if more steps remain,
    /// or `None` (and auto-clears steps) once the sequence completes.
    pub fn advance_step(&self) -> Option<u32> {
        let next = {
            let mut st = self.lock_state();
            let res = if st.steps.is_empty() {
                st.active_idx = 0;
                st.visible = st.pointer.is_visible();
                st.version = st.version.wrapping_add(1);
                None
            } else if st.active_idx + 1 < st.steps.len() {
                st.active_idx += 1;
                st.version = st.version.wrapping_add(1);
                Some(st.active_idx as u32)
            } else {
                st.steps.clear();
                st.active_idx = 0;
                st.visible = st.pointer.is_visible();
                st.version = st.version.wrapping_add(1);
                None
            };
            sync_esc_pin(&st);
            res
        };
        self.wake_overlay();
        next
    }

    /// Expires transient `Scrolling` or `Done` cursor pill states once their display duration elapses,
    /// preserving `last_xy` and releasing `GUIDE_ESC_PINNED` if no annotations remain.
    pub fn expire_scrolling_if_due(&self, now_ms: u64) -> bool {
        let expired = {
            let mut st = self.lock_state();
            let due = match &st.pointer {
                AiPointerState::Scrolling { started_ms, .. } => {
                    now_ms.saturating_sub(*started_ms) >= SCROLL_ANIM_MS
                }
                AiPointerState::Done { started_ms, ok, .. } => {
                    let ttl = if *ok { DONE_OK_ANIM_MS } else { DONE_ERR_ANIM_MS };
                    now_ms.saturating_sub(*started_ms) >= ttl
                }
                _ => false,
            };
            if due {
                st.pointer = AiPointerState::Hidden;
                st.visible = !st.steps.is_empty();
                st.version = st.version.wrapping_add(1);
                sync_esc_pin(&st);
                true
            } else {
                false
            }
        };
        if expired {
            self.wake_overlay();
        }
        expired
    }

    pub fn last_pointer_xy(&self) -> Option<(i32, i32)> {
        self.lock_state().last_xy
    }

    pub fn is_active(&self) -> bool {
        let st = self.lock_state();
        st.visible && (!st.steps.is_empty() || st.pointer.is_visible())
    }

    pub fn active_step(&self) -> Option<GuideAnnotation> {
        let st = self.lock_state();
        if st.visible {
            st.steps.get(st.active_idx).cloned()
        } else {
            None
        }
    }

    pub fn pointer_state(&self) -> AiPointerState {
        self.lock_state().pointer.clone()
    }

    pub fn snapshot(&self) -> (Vec<GuideAnnotation>, usize, bool, u64) {
        let st = self.lock_state();
        (st.steps.clone(), st.active_idx, st.visible, st.version)
    }

    fn snapshot_full(&self) -> (Vec<GuideAnnotation>, usize, AiPointerState, bool, u64, u64) {
        let st = self.lock_state();
        (
            st.steps.clone(),
            st.active_idx,
            st.pointer.clone(),
            st.visible,
            st.version,
            st.clear_gen,
        )
    }

    pub fn shutdown(&self) {
        self.clear();
        let raw = self.overlay_hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, GuideOverlayState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wake_overlay(&self) {
        let raw = self.overlay_hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut _)),
                    WM_APP_GUIDE_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

/// Computes a non-overlapping, clamped `(x, y)` position for the guide step card or pill.
/// Tries below -> above -> right -> left -> clamped fallback inside `bounds`.
pub fn compute_card_placement(
    target: (i32, i32, i32, i32),
    card_w: f32,
    card_h: f32,
    bounds: (i32, i32, i32, i32),
) -> (f32, f32) {
    let (tx, ty, tw, th) = (
        target.0 as f32,
        target.1 as f32,
        target.2.max(0) as f32,
        target.3.max(0) as f32,
    );
    let (bx, by, bw, bh) = (
        bounds.0 as f32,
        bounds.1 as f32,
        bounds.2.max(1) as f32,
        bounds.3.max(1) as f32,
    );
    let cw = card_w.max(0.0);
    let ch = card_h.max(0.0);
    let margin = 16.0f32;
    let gap = 22.0f32;

    let pad_x = margin.min((bw - cw).max(0.0) * 0.5);
    let pad_y = margin.min((bh - ch).max(0.0) * 0.5);
    let min_x = bx + pad_x;
    let max_x = (bx + bw - cw - pad_x).max(min_x);
    let min_y = by + pad_y;
    let max_y = (by + bh - ch - pad_y).max(min_y);

    let t_cx = tx + tw * 0.5;
    let t_cy = ty + th * 0.5;
    let t_right = tx + tw;
    let t_bottom = ty + th;

    // 1. Below target
    let below_y = t_bottom + gap;
    if below_y <= max_y && below_y >= min_y {
        return (clamp_axis(t_cx - cw * 0.5, min_x, max_x), below_y);
    }

    // 2. Above target
    let above_y = ty - gap - ch;
    if above_y >= min_y && above_y <= max_y {
        return (clamp_axis(t_cx - cw * 0.5, min_x, max_x), above_y);
    }

    // 3. Right of target
    let right_x = t_right + gap;
    if right_x <= max_x && right_x >= min_x {
        return (right_x, clamp_axis(t_cy - ch * 0.5, min_y, max_y));
    }

    // 4. Left of target
    let left_x = tx - gap - cw;
    if left_x >= min_x && left_x <= max_x {
        return (left_x, clamp_axis(t_cy - ch * 0.5, min_y, max_y));
    }

    // 5. Fallback clamped inside bounds
    let space_below = (by + bh) - t_bottom;
    let space_above = ty - by;
    let fallback_y = if space_below >= space_above {
        below_y
    } else {
        above_y
    };
    (
        clamp_axis(t_cx - cw * 0.5, min_x, max_x),
        clamp_axis(fallback_y, min_y, max_y),
    )
}

/// Adjusts `(x, y)` for a floating note/card of size `(w, h)` so it never overlaps any
/// previously placed rectangle in `occupied`, cascading downward cleanly by `gap`.
pub fn resolve_non_overlapping_rect(
    desired: (f32, f32, f32, f32),
    occupied: &[(f32, f32, f32, f32)],
    bounds: (i32, i32, i32, i32),
    gap: f32,
) -> (f32, f32) {
    let (bx, by, bw, bh) = (
        bounds.0 as f32,
        bounds.1 as f32,
        bounds.2.max(1) as f32,
        bounds.3.max(1) as f32,
    );
    let (_, _, w, h) = desired;
    let margin = 12.0f32;
    let pad_x = margin.min((bw - w).max(0.0) * 0.5);
    let pad_y = margin.min((bh - h).max(0.0) * 0.5);
    let min_x = bx + pad_x;
    let max_x = (bx + bw - w - pad_x).max(min_x);
    let min_y = by + pad_y;
    let max_y = (by + bh - h - pad_y).max(min_y);

    let g = gap.max(4.0);
    let start_x = clamp_axis(desired.0, min_x, max_x);
    let mut x = start_x;
    let mut y = clamp_axis(desired.1, min_y, max_y);

    let overlaps = |cx: f32, cy: f32, occ: &(f32, f32, f32, f32)| -> bool {
        let (ox, oy, ow, oh) = *occ;
        cx < ox + ow + g && cx + w + g > ox && cy < oy + oh + g && cy + h + g > oy
    };

    for _col in 0..4 {
        let mut shifted = true;
        for _ in 0..occupied.len().saturating_add(4) {
            if !shifted {
                break;
            }
            shifted = false;
            for occ in occupied {
                if overlaps(x, y, occ) {
                    let next_y = occ.1 + occ.3 + g;
                    if next_y <= max_y {
                        y = next_y;
                        shifted = true;
                    } else {
                        // Column is full: wrap to a neat adjacent column and restart at min_y.
                        let try_right = x + w + g * 2.0;
                        let try_left = start_x - w - g * 2.0;
                        if try_right <= max_x {
                            x = try_right;
                            y = clamp_axis(desired.1, min_y, max_y);
                        } else if try_left >= min_x {
                            x = try_left;
                            y = clamp_axis(desired.1, min_y, max_y);
                        } else {
                            return (x, max_y);
                        }
                        shifted = true;
                    }
                    break;
                }
            }
        }
        if !occupied.iter().any(|o| overlaps(x, y, o)) {
            break;
        }
    }
    (clamp_axis(x, min_x, max_x), clamp_axis(y, min_y, max_y))
}

fn clamp_axis(val: f32, lo: f32, hi: f32) -> f32 {
    if hi < lo {
        lo
    } else {
        val.clamp(lo, hi)
    }
}

fn live_cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt).is_ok() } {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

fn primary_screen_center() -> (i32, i32) {
    unsafe {
        let sw = GetSystemMetrics(SM_CXSCREEN).max(640);
        let sh = GetSystemMetrics(SM_CYSCREEN).max(480);
        (sw / 2, sh / 2)
    }
}

fn virtual_screen_bounds() -> (i32, i32, i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        (vx, vy, vw, vh)
    }
}

fn monitor_work_and_dpi_with_hwnd(px: i32, py: i32, hwnd: Option<HWND>) -> ((i32, i32, i32, i32), f32) {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: px, y: py }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let rc = info.rcWork;
            (
                rc.left,
                rc.top,
                (rc.right - rc.left).max(1),
                (rc.bottom - rc.top).max(1),
            )
        } else {
            virtual_screen_bounds()
        };
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let dpi_scale =
            if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                && dpi_x > 0
            {
                (dpi_x as f32 / 96.0).clamp(0.75, 3.0)
            } else if let Some(hw) = hwnd {
                let win_dpi = GetDpiForWindow(hw);
                if win_dpi > 0 {
                    (win_dpi as f32 / 96.0).clamp(0.75, 3.0)
                } else {
                    1.0
                }
            } else {
                1.0
            };
        (work, dpi_scale)
    }
}

fn point_in_padded_rect(px: i32, py: i32, rect: (i32, i32, i32, i32), pad: i32) -> bool {
    let (x, y, w, h) = rect;
    let x0 = x.saturating_sub(pad);
    let y0 = y.saturating_sub(pad);
    let x1 = x.saturating_add(w.max(0)).saturating_add(pad);
    let y1 = y.saturating_add(h.max(0)).saturating_add(pad);
    px >= x0 && px <= x1 && py >= y0 && py <= y1
}

fn lbutton_is_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

#[derive(Debug, Clone, Copy, Default)]
struct InteractivePillHit {
    pill_screen: Rect,
    cancel_screen: Rect,
    now_screen: Rect,
}

#[derive(Debug, Clone, Copy, Default)]
struct DismissPillHit {
    pill_screen: Rect,
    close_screen: Rect,
}

struct OverlayHost {
    hwnd: HWND,
    controller: GuideOverlayController,
    ui: UiSender,
    d2d: D2dEngine,
    dib: DibSurface,
    start_time: Instant,
    last_frame: Instant,
    is_shown: bool,
    timer_running: bool,
    click_through_enabled: bool,
    last_version: u64,
    last_clear_gen: u64,
    last_vscreen: (i32, i32, i32, i32),
    prev_dirty: Option<RECT>,
    full_upload_needed: bool,
    prev_lbutton_down: bool,
    // Critically-damped AI pointer motion in physical screen pixels (preserved across hide_pointer)
    motion: PointerMotion,
    last_acting_key: Option<u64>,
    acting_ripple_ms: Option<u64>,
    // Interactive pill hit rects (in screen coords) when Confirming or Paused
    pill_hit: Option<InteractivePillHit>,
    // Single bottom-center dismiss pill for persistent annotations
    dismiss_pill_hit: Option<DismissPillHit>,
    hovered_btn: u8, // 0 = none, 1 = cancel, 2 = now, 3 = dismiss close (×)
}

impl OverlayHost {
    fn set_click_through(&mut self, transparent: bool) {
        if self.click_through_enabled == transparent {
            return;
        }
        self.click_through_enabled = transparent;
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let next = if transparent {
                ex | (WS_EX_TRANSPARENT.0 as isize)
            } else {
                ex & !(WS_EX_TRANSPARENT.0 as isize)
            };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
        }
    }

    fn hide_idle(&mut self) {
        self.set_click_through(true);
        unsafe {
            if self.timer_running {
                let _ = KillTimer(Some(self.hwnd), TIMER_GUIDE_ID);
                self.timer_running = false;
            }
            if self.is_shown {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                self.is_shown = false;
            }
        }
        self.dib = DibSurface::default();
        self.d2d.trim_idle_caches();
        self.prev_dirty = None;
        self.full_upload_needed = true;
        self.prev_lbutton_down = false;
        self.pill_hit = None;
        self.dismiss_pill_hit = None;
        self.hovered_btn = 0;
    }

    fn sync_and_render(&mut self) {
        let (steps, active_idx, pointer, visible, version, clear_gen) =
            self.controller.snapshot_full();
        if clear_gen != self.last_clear_gen {
            self.last_clear_gen = clear_gen;
            self.motion.reset();
            self.last_acting_key = None;
            self.acting_ripple_ms = None;
        }
        let has_content = visible && (!steps.is_empty() || pointer.is_visible());
        if !has_content {
            self.last_version = version;
            self.hide_idle();
            return;
        }

        let version_changed = version != self.last_version;
        if version_changed {
            self.last_version = version;
            self.full_upload_needed = true;
            self.prev_lbutton_down = lbutton_is_down();
        }

        // Track the REAL OS cursor position for live floating HUD pills (no fake/ghost cursor arrow).
        let now_inst = Instant::now();
        let _dt = (now_inst - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now_inst;
        let now_ms = now_epoch_ms();
        if let Some((tx, ty)) = pointer.coords() {
            let (anchor_x, anchor_y) = match &pointer {
                AiPointerState::Thinking { .. }
                | AiPointerState::Scrolling { .. }
                | AiPointerState::Done { .. } => live_cursor_pos().unwrap_or((tx, ty)),
                AiPointerState::Acting { .. } => (tx, ty),
                AiPointerState::Paused { .. } | AiPointerState::Confirming { .. } => (tx, ty),
                AiPointerState::Hidden => (tx, ty),
            };
            self.motion.x = anchor_x as f32;
            self.motion.y = anchor_y as f32;
            self.motion.target_x = anchor_x as f32;
            self.motion.target_y = anchor_y as f32;
            self.motion.initialized = true;
            self.motion.arrived = true;
            if let AiPointerState::Acting { started_ms, .. } = &pointer {
                if self.last_acting_key != Some(*started_ms) {
                    self.last_acting_key = Some(*started_ms);
                    self.acting_ripple_ms = Some(now_ms);
                }
            } else {
                self.last_acting_key = None;
                self.acting_ripple_ms = None;
            }
        } else {
            self.last_acting_key = None;
            self.acting_ripple_ms = None;
        }

        // Auto-expire transient Scrolling pointer feedback so instant scrolls never stick
        if self.controller.expire_scrolling_if_due(now_ms) {
            return;
        }

        // Check Countdown timeout on Confirming state
        if let AiPointerState::Confirming {
            total_secs,
            auto_confirm_on_timeout,
            created_ms,
            ..
        } = &pointer
        {
            let elapsed_ms = now_ms.saturating_sub(*created_ms);
            if elapsed_ms >= (*total_secs as u64) * 1000 {
                let allow = *auto_confirm_on_timeout;
                self.controller.resolve_pending_confirm(allow);
                return;
            }
        }

        let vscreen = virtual_screen_bounds();
        let (vx, vy, vw, vh) = vscreen;
        let vw_u = vw.max(1) as u32;
        let vh_u = vh.max(1) as u32;
        let dib_recreated = self.dib.mem_dc.is_invalid() || self.last_vscreen != vscreen;
        if !self.dib.ensure(vw_u, vh_u) {
            return;
        }
        if dib_recreated {
            self.last_vscreen = vscreen;
            self.full_upload_needed = true;
            self.prev_dirty = None;
        }

        let now_sec = self.start_time.elapsed().as_secs_f32();
        let (cur_dirty, new_pill_hit, new_dismiss_hit) = self.render_scene(
            &steps,
            if steps.is_empty() {
                0
            } else {
                active_idx.min(steps.len() - 1)
            },
            &pointer,
            vscreen,
            now_sec,
            now_ms,
        );
        self.pill_hit = new_pill_hit;
        self.dismiss_pill_hit = new_dismiss_hit;

        // Dynamic selective click-through: clickable ONLY while cursor hovers interactive pill!
        self.update_selective_click_through();

        let Some(cur_rc) = cur_dirty else {
            return;
        };

        let union_rc = match self.prev_dirty {
            Some(prev) => RECT {
                left: prev.left.min(cur_rc.left).max(0),
                top: prev.top.min(cur_rc.top).max(0),
                right: prev.right.max(cur_rc.right).min(vw),
                bottom: prev.bottom.max(cur_rc.bottom).min(vh),
            },
            None => cur_rc,
        };

        unsafe {
            let pt_dst = POINT { x: vx, y: vy };
            let sz = SIZE { cx: vw, cy: vh };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let used_partial = if !self.full_upload_needed
                && self.is_shown
                && union_rc.right > union_rc.left
                && union_rc.bottom > union_rc.top
            {
                let info = UPDATELAYEREDWINDOWINFO {
                    cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    hdcDst: HDC::default(),
                    pptDst: &pt_dst,
                    psize: &sz,
                    hdcSrc: self.dib.mem_dc,
                    pptSrc: &pt_src,
                    crKey: COLORREF(0),
                    pblend: &blend,
                    dwFlags: ULW_ALPHA,
                    prcDirty: &union_rc,
                };
                UpdateLayeredWindowIndirect(self.hwnd, &info).as_bool()
            } else {
                false
            };

            if !used_partial {
                let _ = UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    Some(&pt_dst),
                    Some(&sz),
                    Some(self.dib.mem_dc),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                self.full_upload_needed = false;
            }

            if !self.is_shown {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                self.is_shown = true;
            }
            if !self.timer_running {
                let _ = SetTimer(
                    Some(self.hwnd),
                    TIMER_GUIDE_ID,
                    GUIDE_TIMER_INTERVAL_MS,
                    None,
                );
                self.timer_running = true;
            }
        }
        self.prev_dirty = Some(cur_rc);
    }

    fn update_selective_click_through(&mut self) {
        if self.pill_hit.is_none() && self.dismiss_pill_hit.is_none() {
            self.hovered_btn = 0;
            self.set_click_through(true);
            return;
        }
        let mut pt = POINT::default();
        let ok = unsafe { GetCursorPos(&mut pt).is_ok() };
        if !ok {
            self.hovered_btn = 0;
            self.set_click_through(true);
            return;
        }
        let fx = pt.x as f32;
        let fy = pt.y as f32;
        if let Some(hit) = self.pill_hit {
            if hit.pill_screen.contains(fx, fy) {
                self.set_click_through(false);
                self.hovered_btn = if hit.now_screen.contains(fx, fy) {
                    2
                } else if hit.cancel_screen.contains(fx, fy) {
                    1
                } else {
                    0
                };
                return;
            }
        }
        if let Some(dhit) = self.dismiss_pill_hit {
            if dhit.pill_screen.contains(fx, fy) {
                self.set_click_through(false);
                self.hovered_btn = if dhit.close_screen.contains(fx, fy) {
                    3
                } else {
                    0
                };
                return;
            }
        }
        self.hovered_btn = 0;
        self.set_click_through(true);
    }

    fn handle_pill_click(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_err() } {
            return;
        }
        let fx = pt.x as f32;
        let fy = pt.y as f32;
        if let Some(hit) = self.pill_hit {
            if hit.now_screen.contains(fx, fy) {
                self.controller.resolve_pending_confirm(true);
                self.sync_and_render();
                return;
            } else if hit.cancel_screen.contains(fx, fy) {
                self.controller.resolve_pending_confirm(false);
                self.sync_and_render();
                return;
            }
        }
        if let Some(dhit) = self.dismiss_pill_hit {
            if dhit.close_screen.contains(fx, fy) || dhit.pill_screen.contains(fx, fy) {
                self.controller.clear();
                self.ui.send(UiEvent::GuideOverlayClear);
                self.sync_and_render();
            }
        }
    }

    fn on_timer_tick(&mut self) {
        if !self.controller.is_active() {
            self.hide_idle();
            return;
        }

        // Auto-advance check for non-persistent interactive guide steps
        let down = lbutton_is_down();
        let clicked = self.prev_lbutton_down && !down;
        self.prev_lbutton_down = down;

        if clicked && self.pill_hit.is_none() {
            if let Some(active) = self.controller.active_step() {
                if active.auto_advance_on_click && !active.persistent {
                    let mut pt = POINT::default();
                    let got_pos = unsafe { GetCursorPos(&mut pt).is_ok() };
                    if got_pos && point_in_padded_rect(pt.x, pt.y, active.rect, CLICK_HIT_PAD_PX) {
                        self.ui.send(UiEvent::GuideStepCompleted {
                            id: active.id.clone(),
                            step_index: active.step_index,
                        });
                        let _ = self.controller.advance_step();
                    }
                }
            }
        }

        self.sync_and_render();
    }

    fn render_scene(
        &mut self,
        steps: &[GuideAnnotation],
        active_idx: usize,
        pointer: &AiPointerState,
        vscreen: (i32, i32, i32, i32),
        t_sec: f32,
        now_ms: u64,
    ) -> (Option<RECT>, Option<InteractivePillHit>, Option<DismissPillHit>) {
        let (vx, vy, vw, vh) = vscreen;
        let vw_u = vw.max(1) as u32;
        let vh_u = vh.max(1) as u32;

        if !self.d2d.begin_frame_region(self.dib.mem_dc, vw_u, vh_u, 1.0) {
            return (None, None, None);
        }

        let mut dirty = DirtyTracker::new(vw as f32, vh as f32);
        let breath = (t_sec * 2.6).sin() * 0.5 + 0.5;
        let pulse = (t_sec * 0.85).fract();
        let pulse_eased = 1.0 - (1.0 - pulse).powi(3);
        let mut occupied_cards: Vec<(f32, f32, f32, f32)> = Vec::new();
        let mut dismiss_pill_hit = None;

        // --- PART A: Persistent & Step-by-Step Guide Annotations ("Coret-coret") ---
        if !steps.is_empty() {
            let has_persistent = steps.iter().any(|s| s.persistent);
            if has_persistent {
                for (idx, ann) in steps.iter().enumerate() {
                    let b = self.draw_single_annotation(
                        ann,
                        idx,
                        steps.len(),
                        vscreen,
                        breath,
                        pulse,
                        pulse_eased,
                        &mut occupied_cards,
                    );
                    dirty.include_rect(b.x, b.y, b.w, b.h);
                }

                // ONE compact floating dismiss pill at bottom-center (never overlapping the top notch)
                let (prim_work, prim_dpi) =
                    monitor_work_and_dpi_with_hwnd(0, 0, Some(self.hwnd));
                let work_local = (
                    prim_work.0 - vx,
                    prim_work.1 - vy,
                    prim_work.2,
                    prim_work.3,
                );
                let (db, dhit) = draw_persistent_dismiss_pill(
                    &mut self.d2d,
                    vx,
                    vy,
                    work_local,
                    self.hovered_btn == 3,
                    prim_dpi,
                );
                dirty.include_rect(db.x, db.y, db.w, db.h);
                dismiss_pill_hit = Some(dhit);
            } else {
                // Step-by-step mode: draw upcoming numbered dots + active step
                if steps.len() > 1 {
                    for (i, s) in steps.iter().enumerate() {
                        if i <= active_idx {
                            continue;
                        }
                        let (_, dpi) =
                            monitor_work_and_dpi_with_hwnd(s.rect.0, s.rect.1, Some(self.hwnd));
                        let cx = (s.rect.0 - vx) as f32 + s.rect.2.max(0) as f32 * 0.5;
                        let cy = (s.rect.1 - vy) as f32 + s.rect.3.max(0) as f32 * 0.5;
                        let r = 12.0 * dpi;
                        draw_upcoming_dot(&mut self.d2d, cx, cy, r, &format!("{}", i + 1), dpi);
                        dirty.include_rect(
                            cx - r - 4.0 * dpi,
                            cy - r - 4.0 * dpi,
                            (r + 4.0 * dpi) * 2.0,
                            (r + 4.0 * dpi) * 2.0,
                        );
                    }
                }
                let active = &steps[active_idx];
                let b = self.draw_single_annotation(
                    active,
                    active_idx,
                    steps.len(),
                    vscreen,
                    breath,
                    pulse,
                    pulse_eased,
                    &mut occupied_cards,
                );
                dirty.include_rect(b.x, b.y, b.w, b.h);
            }
        }

        // --- PART B: Persistent Freefall Live AI Pointer + Scroll Chevrons + Countdown Pill ---
        let mut pill_hit = None;
        if pointer.is_visible() {
            let px_screen = self.motion.x.round() as i32;
            let py_screen = self.motion.y.round() as i32;
            let (work_screen, dpi) =
                monitor_work_and_dpi_with_hwnd(px_screen, py_screen, Some(self.hwnd));
            let work_local = (
                work_screen.0 - vx,
                work_screen.1 - vy,
                work_screen.2,
                work_screen.3,
            );
            let plx = self.motion.x - vx as f32;
            let ply = self.motion.y - vy as f32;

            let (ptr_dirty, hit) = self.draw_live_pointer_and_pill(
                pointer,
                plx,
                ply,
                vx,
                vy,
                work_local,
                dpi,
                t_sec,
                now_ms,
            );
            dirty.include_rect(ptr_dirty.x, ptr_dirty.y, ptr_dirty.w, ptr_dirty.h);
            pill_hit = hit;
        }

        self.d2d.end_frame();
        (Some(dirty.to_rect()), pill_hit, dismiss_pill_hit)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_single_annotation(
        &mut self,
        ann: &GuideAnnotation,
        idx: usize,
        total_len: usize,
        vscreen: (i32, i32, i32, i32),
        breath: f32,
        pulse: f32,
        pulse_eased: f32,
        occupied_cards: &mut Vec<(f32, f32, f32, f32)>,
    ) -> Rect {
        let (vx, vy, vw, vh) = vscreen;
        let mut dirty = DirtyTracker::new(vw as f32, vh as f32);
        let accent = color_from_name(&ann.color, ACCENT_SKY);
        let kind = ann.kind.trim().to_ascii_lowercase();

        // Compute anchor target rect (from points if freehand/arrow with empty rect)
        let (tx, ty, tw_i, th_i) = if ann.rect.2 <= 0 && ann.rect.3 <= 0 && !ann.points.is_empty() {
            let mut min_x = i32::MAX;
            let mut min_y = i32::MAX;
            let mut max_x = i32::MIN;
            let mut max_y = i32::MIN;
            for &(px, py) in &ann.points {
                min_x = min_x.min(px);
                min_y = min_y.min(py);
                max_x = max_x.max(px);
                max_y = max_y.max(py);
            }
            (
                min_x,
                min_y,
                (max_x - min_x).max(24),
                (max_y - min_y).max(24),
            )
        } else {
            ann.rect
        };

        let center_x = tx + tw_i.max(0) / 2;
        let center_y = ty + th_i.max(0) / 2;
        let (work_screen, dpi) =
            monitor_work_and_dpi_with_hwnd(center_x, center_y, Some(self.hwnd));
        let work_local = (
            work_screen.0 - vx,
            work_screen.1 - vy,
            work_screen.2,
            work_screen.3,
        );

        let tw = (tw_i as f32).max(16.0);
        let th = (th_i as f32).max(16.0);
        let target_local = Rect::new((tx - vx) as f32, (ty - vy) as f32, tw, th);

        match kind.as_str() {
            "freehand" | "scribble" => {
                if ann.points.len() >= 2 {
                    let b = draw_freehand_stroke(&mut self.d2d, &ann.points, vx, vy, accent, dpi);
                    dirty.include_rect(b.x, b.y, b.w, b.h);
                } else {
                    let b = draw_target_highlight(
                        &mut self.d2d,
                        target_local,
                        true,
                        accent,
                        breath,
                        pulse,
                        pulse_eased,
                        dpi,
                    );
                    dirty.include_rect(b.x, b.y, b.w, b.h);
                }
            }
            "underline" => {
                let y = target_local.bottom() + 4.0 * dpi;
                let p0 = (target_local.x, y);
                let p2 = (target_local.right(), y);
                let p1 = (target_local.center_x(), y + 4.0 * dpi);
                self.d2d
                    .stroke_quad_bezier(p0, p1, p2, 6.0 * dpi, accent.with_alpha(0.22));
                self.d2d
                    .stroke_quad_bezier(p0, p1, p2, 2.8 * dpi, accent.with_alpha(0.95));
                dirty.include_rect(
                    target_local.x - 8.0 * dpi,
                    y - 8.0 * dpi,
                    target_local.w + 16.0 * dpi,
                    22.0 * dpi,
                );
            }
            "arrow" if ann.points.len() >= 2 => {
                let p0 = ((ann.points[0].0 - vx) as f32, (ann.points[0].1 - vy) as f32);
                let last = ann.points[ann.points.len() - 1];
                let p2 = ((last.0 - vx) as f32, (last.1 - vy) as f32);
                let b = draw_points_arrow(&mut self.d2d, p0, p2, accent, dpi);
                dirty.include_rect(b.x, b.y, b.w, b.h);
            }
            "text" => {
                // Rendered below as a clean translucent whiteboard / ink math note
            }
            _ => {
                let is_circle = kind == "circle" || kind == "pulse";
                let b = draw_target_highlight(
                    &mut self.d2d,
                    target_local,
                    is_circle,
                    accent,
                    breath,
                    pulse,
                    pulse_eased,
                    dpi,
                );
                dirty.include_rect(b.x, b.y, b.w, b.h);
            }
        }

        // Draw floating note / step card if label or detail is provided
        let has_label = !ann.label.trim().is_empty() || !ann.detail.trim().is_empty();
        if has_label {
            if kind == "text" {
                let caption = if !ann.detail.trim().is_empty() {
                    ann.label.trim()
                } else {
                    ""
                };
                let body = if !ann.detail.trim().is_empty() {
                    ann.detail.trim()
                } else {
                    ann.label.trim()
                };
                let layout = measure_whiteboard_note(&mut self.d2d, caption, body, dpi);
                let (nx, ny) = resolve_non_overlapping_rect(
                    (target_local.x, target_local.y, layout.w, layout.h),
                    occupied_cards,
                    work_local,
                    NOTE_STACK_GAP_PX * dpi,
                );
                let note_rect = Rect::new(nx, ny, layout.w, layout.h);
                occupied_cards.push((note_rect.x, note_rect.y, note_rect.w, note_rect.h));
                draw_whiteboard_note(&mut self.d2d, note_rect, caption, body, accent, &layout, dpi);
                let shadow_pad = 12.0 * dpi;
                dirty.include_rect(
                    note_rect.x - shadow_pad,
                    note_rect.y - shadow_pad,
                    note_rect.w + shadow_pad * 2.0,
                    note_rect.h + shadow_pad * 2.0,
                );
            } else {
                let total = ann.total_steps.max(total_len as u32).max(1);
                let step_num = if ann.step_index > 0 {
                    ann.step_index
                } else {
                    (idx as u32 + 1).min(total)
                };
                let header_text = if total > 1 && !ann.persistent {
                    if ann.label.trim().is_empty() {
                        format!("Langkah {step_num}/{total}")
                    } else {
                        format!("Langkah {step_num}/{total} · {}", ann.label.trim())
                    }
                } else if ann.label.trim().is_empty() {
                    "Catatan".to_string()
                } else {
                    ann.label.trim().to_string()
                };
                let detail_text = ann.detail.trim();
                let hint_text = if ann.auto_advance_on_click && !ann.persistent {
                    "Klik target · Esc×2 tutup"
                } else {
                    ""
                };

                let layout =
                    measure_card_layout(&mut self.d2d, &header_text, detail_text, hint_text, dpi);
                let (raw_x, raw_y) = compute_card_placement(
                    (
                        target_local.x.round() as i32,
                        target_local.y.round() as i32,
                        target_local.w.round() as i32,
                        target_local.h.round() as i32,
                    ),
                    layout.w,
                    layout.h,
                    work_local,
                );
                let (card_x, card_y) = resolve_non_overlapping_rect(
                    (raw_x, raw_y, layout.w, layout.h),
                    occupied_cards,
                    work_local,
                    NOTE_STACK_GAP_PX * dpi,
                );
                let card_rect = Rect::new(card_x, card_y, layout.w, layout.h);
                occupied_cards.push((card_rect.x, card_rect.y, card_rect.w, card_rect.h));

                if kind != "freehand" && kind != "scribble" {
                    let is_circle = kind == "circle" || kind == "pulse";
                    if let Some(arrow_dirty) = draw_directional_arrow(
                        &mut self.d2d,
                        card_rect,
                        target_local,
                        is_circle,
                        accent,
                        dpi,
                    ) {
                        dirty.include_rect(
                            arrow_dirty.x,
                            arrow_dirty.y,
                            arrow_dirty.w,
                            arrow_dirty.h,
                        );
                    }
                }

                draw_step_card(
                    &mut self.d2d,
                    card_rect,
                    &header_text,
                    detail_text,
                    hint_text,
                    accent,
                    &layout,
                    dpi,
                );
                let shadow_pad = 14.0 * dpi;
                dirty.include_rect(
                    card_rect.x - shadow_pad,
                    card_rect.y - shadow_pad,
                    card_rect.w + shadow_pad * 2.0,
                    card_rect.h + shadow_pad * 2.0,
                );
            }
        }

        let r = dirty.to_rect();
        Rect::new(
            r.left as f32,
            r.top as f32,
            (r.right - r.left).max(0) as f32,
            (r.bottom - r.top).max(0) as f32,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_live_pointer_and_pill(
        &mut self,
        pointer: &AiPointerState,
        plx: f32,
        ply: f32,
        vx: i32,
        vy: i32,
        work_local: (i32, i32, i32, i32),
        dpi: f32,
        t_sec: f32,
        now_ms: u64,
    ) -> (Rect, Option<InteractivePillHit>) {
        let mut dirty = DirtyTracker::new(
            (work_local.0 + work_local.2 + 4096) as f32,
            (work_local.1 + work_local.3 + 4096) as f32,
        );
        let mut pill_hit = None;

        match pointer {
            AiPointerState::Hidden => {}
            AiPointerState::Thinking { status, .. } => {
                // Compact borderless status pill beside the real OS cursor (no fake/ghost cursor arrow).
                let label = if status.trim().is_empty() {
                    "Berpikir..."
                } else {
                    status.trim()
                };
                let b = draw_compact_status_pill(
                    &mut self.d2d,
                    plx + 18.0 * dpi,
                    ply + 20.0 * dpi,
                    label,
                    PILL_DOT_THINK,
                    Some(t_sec),
                    work_local,
                    dpi,
                );
                dirty.include_rect(b.x, b.y, b.w, b.h);
            }
            AiPointerState::Acting { label, .. } => {
                // Crisp subtle white click ripple right at the real click target (non-neon).
                if let Some(rip_ms) = self.acting_ripple_ms {
                    let age_sec = now_ms.saturating_sub(rip_ms) as f32 / 1000.0;
                    let rip = (age_sec * 2.1).min(1.0);
                    if rip < 0.99 {
                        let eased = 1.0 - (1.0 - rip).powi(3);
                        let r = (6.0 + 22.0 * eased) * dpi;
                        self.d2d.stroke_circle(
                            plx,
                            ply,
                            r,
                            1.8 * dpi,
                            Color::white((1.0 - rip) * 0.72),
                        );
                        if rip < 0.65 {
                            let inner_r = (3.5 + 11.0 * eased) * dpi;
                            self.d2d.fill_circle(
                                plx,
                                ply,
                                inner_r,
                                Color::white((0.65 - rip) * 0.16),
                            );
                        }
                        dirty.include_rect(
                            plx - 34.0 * dpi,
                            ply - 34.0 * dpi,
                            68.0 * dpi,
                            68.0 * dpi,
                        );
                    }
                }
                if !label.trim().is_empty() {
                    let (pill_x, pill_y) = live_cursor_pos()
                        .map(|(cx, cy)| ((cx - vx) as f32, (cy - vy) as f32))
                        .unwrap_or((plx, ply));
                    let b = draw_compact_status_pill(
                        &mut self.d2d,
                        pill_x + 18.0 * dpi,
                        pill_y + 20.0 * dpi,
                        label.trim(),
                        PILL_DOT_ACT,
                        None,
                        work_local,
                        dpi,
                    );
                    dirty.include_rect(b.x, b.y, b.w, b.h);
                }
            }
            AiPointerState::Scrolling {
                dir,
                amount,
                started_ms,
                ..
            } => {
                let age_sec = now_ms.saturating_sub(*started_ms) as f32 / 1000.0;
                let sb = draw_scroll_chevron_indicator(
                    &mut self.d2d,
                    plx,
                    ply,
                    dir,
                    t_sec,
                    age_sec,
                    dpi,
                );
                dirty.include_rect(sb.x, sb.y, sb.w, sb.h);

                let lbl = scroll_dir_label(dir, *amount);
                let b = draw_compact_status_pill(
                    &mut self.d2d,
                    plx + 24.0 * dpi,
                    ply + 22.0 * dpi,
                    &lbl,
                    PILL_DOT_THINK,
                    None,
                    work_local,
                    dpi,
                );
                dirty.include_rect(b.x, b.y, b.w, b.h);
            }
            AiPointerState::Done { status, ok, .. } => {
                let lbl = if status.trim().is_empty() {
                    if *ok { "Selesai" } else { "Gagal" }
                } else {
                    status.trim()
                };
                let accent = if *ok { PILL_DOT_OK } else { PILL_DOT_ERR };
                let b = draw_compact_status_pill(
                    &mut self.d2d,
                    plx + 18.0 * dpi,
                    ply + 20.0 * dpi,
                    lbl,
                    accent,
                    None,
                    work_local,
                    dpi,
                );
                dirty.include_rect(b.x, b.y, b.w, b.h);
            }
            AiPointerState::Paused { reason, .. } => {
                let title = if reason.trim().is_empty() {
                    "AI Dijeda"
                } else {
                    reason.trim()
                };
                let (b, hit) = draw_countdown_or_pause_pill(
                    &mut self.d2d,
                    plx,
                    ply,
                    vx,
                    vy,
                    work_local,
                    title,
                    None,
                    1.0,
                    "Batal",
                    "Lanjut",
                    self.hovered_btn,
                    dpi,
                );
                dirty.include_rect(b.x, b.y, b.w, b.h);
                pill_hit = Some(hit);
            }
            AiPointerState::Confirming {
                label,
                total_secs,
                auto_confirm_on_timeout,
                created_ms,
                ..
            } => {
                let total_ms = (*total_secs as f32) * 1000.0;
                let elapsed = now_ms.saturating_sub(*created_ms) as f32;
                let rem_frac = (1.0 - elapsed / total_ms.max(1000.0)).clamp(0.0, 1.0);
                let rem_secs = ((total_ms - elapsed).max(0.0) / 1000.0).ceil() as u32;
                let sub = if *auto_confirm_on_timeout {
                    format!("dalam {rem_secs} dtk")
                } else {
                    format!("konfirmasi · {rem_secs} dtk")
                };
                let action_lbl = if label.trim().is_empty() {
                    "Jalankan aksi"
                } else {
                    label.trim()
                };
                let (b, hit) = draw_countdown_or_pause_pill(
                    &mut self.d2d,
                    plx,
                    ply,
                    vx,
                    vy,
                    work_local,
                    action_lbl,
                    Some((rem_secs, &sub)),
                    rem_frac,
                    "Batal",
                    "Sekarang",
                    self.hovered_btn,
                    dpi,
                );
                dirty.include_rect(b.x, b.y, b.w, b.h);
                pill_hit = Some(hit);
            }
        }

        let r = dirty.to_rect();
        (
            Rect::new(
                r.left as f32,
                r.top as f32,
                (r.right - r.left).max(0) as f32,
                (r.bottom - r.top).max(0) as f32,
            ),
            pill_hit,
        )
    }
}

/// Draws animated gliding directional chevrons beside the AI cursor during scroll actions.
fn draw_scroll_chevron_indicator(
    d2d: &mut D2dEngine,
    plx: f32,
    ply: f32,
    dir: &str,
    t_sec: f32,
    age_sec: f32,
    dpi: f32,
) -> Rect {
    let norm = normalize_scroll_dir(dir);
    let is_horiz = matches!(norm, "left" | "right");
    let sign = match norm {
        "up" | "left" => -1.0f32,
        _ => 1.0f32,
    };

    let track_cx = if is_horiz { plx + 26.0 * dpi } else { plx - 16.0 * dpi };
    let track_cy = if is_horiz { ply - 14.0 * dpi } else { ply + 16.0 * dpi };
    let track_w = if is_horiz { 44.0 * dpi } else { 20.0 * dpi };
    let track_h = if is_horiz { 20.0 * dpi } else { 44.0 * dpi };
    let track_r = Rect::new(
        track_cx - track_w * 0.5,
        track_cy - track_h * 0.5,
        track_w,
        track_h,
    );
    let rad = track_w.min(track_h) * 0.5;

    // Clean borderless frosted scroll pill (no drop shadow, no neon border)
    d2d.fill_rounded_rect(track_r, rad, PILL_BG);

    let travel = 14.0 * dpi;
    let half_span = 4.6 * dpi;
    let arm = 3.8 * dpi;
    let stroke_w = 1.8 * dpi;
    let phase_base = (t_sec * 1.45).fract();
    for k in 0..3 {
        let p = (phase_base + (k as f32) / 3.0).fract();
        let off = (p - 0.5) * 2.0 * travel * sign;
        let fade = (p * std::f32::consts::PI).sin().clamp(0.0, 1.0);
        let alpha = 0.22 + 0.72 * fade;
        let col = Color::white(alpha);
        if is_horiz {
            let tip_x = track_cx + off + sign * arm * 0.5;
            let back_x = tip_x - sign * arm;
            d2d.draw_line(back_x, track_cy - half_span, tip_x, track_cy, stroke_w, col);
            d2d.draw_line(back_x, track_cy + half_span, tip_x, track_cy, stroke_w, col);
        } else {
            let tip_y = track_cy + off + sign * arm * 0.5;
            let back_y = tip_y - sign * arm;
            d2d.draw_line(track_cx - half_span, back_y, track_cx, tip_y, stroke_w, col);
            d2d.draw_line(track_cx + half_span, back_y, track_cx, tip_y, stroke_w, col);
        }
    }

    // Brief directional wave pulse right near the cursor tip for quick scroll feedback
    if age_sec < 0.75 {
        let p = (age_sec / 0.75).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - p).powi(3);
        let dist = (10.0 + 24.0 * eased) * dpi * sign;
        let wc = Color::white((1.0 - p) * 0.65);
        if is_horiz {
            let tx = plx + dist;
            let bx = tx - sign * 5.0 * dpi;
            d2d.draw_line(bx, ply - 6.0 * dpi, tx, ply, 2.0 * dpi, wc);
            d2d.draw_line(bx, ply + 6.0 * dpi, tx, ply, 2.0 * dpi, wc);
        } else {
            let ty = ply + dist;
            let by = ty - sign * 5.0 * dpi;
            d2d.draw_line(plx - 6.0 * dpi, by, plx, ty, 2.0 * dpi, wc);
            d2d.draw_line(plx + 6.0 * dpi, by, plx, ty, 2.0 * dpi, wc);
        }
    }

    let pad = 16.0 * dpi;
    let min_x = track_r.x.min(plx - 42.0 * dpi) - pad;
    let min_y = track_r.y.min(ply - 42.0 * dpi) - pad;
    let max_x = track_r.right().max(plx + 42.0 * dpi) + pad;
    let max_y = track_r.bottom().max(ply + 42.0 * dpi) + pad;
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Draws ONE compact bottom-center pill for clearing all persistent drawings (`Esc×2` or `×` click).
fn draw_persistent_dismiss_pill(
    d2d: &mut D2dEngine,
    vx: i32,
    vy: i32,
    work_local: (i32, i32, i32, i32),
    close_hovered: bool,
    dpi: f32,
) -> (Rect, DismissPillHit) {
    let badge_text = "Esc×2";
    let label_text = "Hapus coretan";
    let badge_style = TextStyle::default()
        .size(10.5 * dpi)
        .semibold()
        .mono()
        .color(Color::white(0.90))
        .center()
        .vcenter()
        .nowrap();
    let label_style = TextStyle::default()
        .size(11.5 * dpi)
        .medium()
        .color(Color::white(0.84))
        .vcenter()
        .nowrap();

    let (badge_tw, _) = d2d.measure_text(badge_text, 80.0 * dpi, &badge_style);
    let (label_tw, _) = d2d.measure_text(label_text, 160.0 * dpi, &label_style);
    let badge_w = badge_tw + 12.0 * dpi;
    let badge_h = 20.0 * dpi;
    let close_sz = 22.0 * dpi;
    let pad_l = 8.0 * dpi;
    let pad_r = 6.0 * dpi;
    let gap = 8.0 * dpi;
    let pw = pad_l + badge_w + gap + label_tw + gap + close_sz + pad_r;
    let ph = 32.0 * dpi;

    let px = work_local.0 as f32 + (work_local.2 as f32 - pw) * 0.5;
    let py = (work_local.1 + work_local.3) as f32 - ph - 20.0 * dpi;
    let pill = Rect::new(px, py, pw, ph);
    let rad = ph * 0.5;

    d2d.fill_rounded_rect(
        Rect::new(pill.x - 2.0 * dpi, pill.y + 4.0 * dpi, pill.w + 4.0 * dpi, pill.h),
        rad + 2.0 * dpi,
        Color::black(0.26),
    );
    d2d.fill_rounded_rect(pill, rad, DISMISS_PILL_BG);
    d2d.stroke_rounded_rect(pill, rad, 1.0 * dpi, PILL_BORDER);

    let badge_r = Rect::new(pill.x + pad_l, pill.center_y() - badge_h * 0.5, badge_w, badge_h);
    d2d.fill_rounded_rect(badge_r, 5.0 * dpi, Color::white(0.11));
    d2d.stroke_rounded_rect(badge_r, 5.0 * dpi, 0.8 * dpi, Color::white(0.16));
    d2d.draw_text(badge_text, badge_r, &badge_style);

    let lbl_x = badge_r.right() + gap;
    d2d.draw_text(
        label_text,
        Rect::new(lbl_x, pill.y, label_tw + 4.0 * dpi, pill.h),
        &label_style,
    );

    let close_r = Rect::new(
        pill.right() - pad_r - close_sz,
        pill.center_y() - close_sz * 0.5,
        close_sz,
        close_sz,
    );
    d2d.fill_circle(
        close_r.center_x(),
        close_r.center_y(),
        close_sz * 0.5,
        if close_hovered {
            ACCENT_ROSE.with_alpha(0.28)
        } else {
            Color::white(0.10)
        },
    );
    let xr = 3.8 * dpi;
    let xc = Color::white(if close_hovered { 0.98 } else { 0.82 });
    d2d.draw_line(
        close_r.center_x() - xr,
        close_r.center_y() - xr,
        close_r.center_x() + xr,
        close_r.center_y() + xr,
        1.5 * dpi,
        xc,
    );
    d2d.draw_line(
        close_r.center_x() + xr,
        close_r.center_y() - xr,
        close_r.center_x() - xr,
        close_r.center_y() + xr,
        1.5 * dpi,
        xc,
    );

    let to_screen = |r: Rect| Rect::new(r.x + vx as f32, r.y + vy as f32, r.w, r.h);
    let hit = DismissPillHit {
        pill_screen: to_screen(pill),
        close_screen: to_screen(close_r),
    };
    let dirty = Rect::new(
        pill.x - 10.0 * dpi,
        pill.y - 8.0 * dpi,
        pill.w + 20.0 * dpi,
        pill.h + 18.0 * dpi,
    );
    (dirty, hit)
}

#[allow(clippy::too_many_arguments)]
fn draw_compact_status_pill(
    d2d: &mut D2dEngine,
    desired_x: f32,
    desired_y: f32,
    label: &str,
    accent: Color,
    pulse_sec: Option<f32>,
    work_local: (i32, i32, i32, i32),
    dpi: f32,
) -> Rect {
    let line_h = 15.5 * dpi;
    let max_text_w = 340.0 * dpi;
    let style = TextStyle::default()
        .size(11.5 * dpi)
        .medium()
        .color(Color::white(0.94))
        .line_height(line_h);
    let (tw_raw, th_raw) = d2d.measure_text(label, max_text_w, &style);
    let pad_x = 12.0 * dpi;
    let pad_y = 6.5 * dpi;
    let dot_w = 13.0 * dpi;
    let pw = (tw_raw + pad_x * 2.0 + dot_w + 10.0 * dpi).clamp(76.0 * dpi, 396.0 * dpi);
    let text_w = (pw - pad_x * 2.0 - dot_w).max(40.0 * dpi);
    let (_, th_exact) = d2d.measure_text(label, text_w, &style);
    let th = th_exact.max(th_raw).min(line_h * 3.0 + 4.0 * dpi);
    let is_multiline = th > line_h * 1.45;
    let ph = if is_multiline {
        (th + pad_y * 2.0 + 2.0 * dpi).clamp(40.0 * dpi, 84.0 * dpi)
    } else {
        28.0 * dpi
    };
    let min_x = work_local.0 as f32 + 10.0 * dpi;
    let max_x = (work_local.0 + work_local.2) as f32 - pw - 10.0 * dpi;
    let min_y = work_local.1 as f32 + 10.0 * dpi;
    let max_y = (work_local.1 + work_local.3) as f32 - ph - 10.0 * dpi;
    let r = Rect::new(
        clamp_axis(desired_x, min_x, max_x),
        clamp_axis(desired_y, min_y, max_y),
        pw,
        ph,
    );
    let rad = if is_multiline { 12.0 * dpi } else { ph * 0.5 };

    // Clean, borderless, shadowless dark frosted bubble (zero neon border!)
    d2d.fill_rounded_rect(r, rad, PILL_BG);

    let dot_cx = r.x + pad_x + 3.0 * dpi;
    let dot_cy = if is_multiline {
        r.y + pad_y + line_h * 0.5
    } else {
        r.center_y()
    };
    if let Some(t) = pulse_sec {
        let glow = (t * 3.2).sin() * 0.5 + 0.5;
        d2d.fill_circle(dot_cx, dot_cy, (4.8 + glow * 1.6) * dpi, accent.with_alpha(0.18));
    }
    d2d.fill_circle(dot_cx, dot_cy, 2.9 * dpi, accent);

    if is_multiline {
        d2d.draw_text(
            label,
            Rect::new(r.x + pad_x + dot_w, r.y + pad_y, text_w + 4.0 * dpi, ph - pad_y * 2.0 + 2.0 * dpi),
            &style,
        );
    } else {
        let single_style = style.vcenter();
        d2d.draw_text(
            label,
            Rect::new(r.x + pad_x + dot_w, r.y, text_w + 4.0 * dpi, r.h),
            &single_style,
        );
    }
    Rect::new(
        r.x - 4.0 * dpi,
        r.y - 4.0 * dpi,
        r.w + 8.0 * dpi,
        r.h + 8.0 * dpi,
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_countdown_or_pause_pill(
    d2d: &mut D2dEngine,
    plx: f32,
    ply: f32,
    vx: i32,
    vy: i32,
    work_local: (i32, i32, i32, i32),
    title: &str,
    countdown: Option<(u32, &str)>,
    rem_frac: f32,
    cancel_label: &str,
    now_label: &str,
    hovered_btn: u8,
    dpi: f32,
) -> (Rect, InteractivePillHit) {
    let title_style = TextStyle::default()
        .size(12.2 * dpi)
        .medium()
        .color(Color::white(0.95))
        .vcenter()
        .nowrap();
    let sub_style = TextStyle::default()
        .size(11.8 * dpi)
        .color(Color::white(0.54))
        .vcenter()
        .nowrap();
    let cancel_style = TextStyle::default()
        .size(12.0 * dpi)
        .medium()
        .color(Color::white(if hovered_btn == 1 { 0.96 } else { 0.70 }))
        .center()
        .vcenter()
        .nowrap();
    let now_style = TextStyle::default()
        .size(12.0 * dpi)
        .semibold()
        .color(Color::rgb(18, 20, 24))
        .center()
        .vcenter()
        .nowrap();

    let (title_w, _) = d2d.measure_text(title, 220.0 * dpi, &title_style);
    let sub_txt = countdown.map(|(_, s)| s).unwrap_or("");
    let (sub_w, _) = if sub_txt.is_empty() {
        (0.0, 0.0)
    } else {
        d2d.measure_text(sub_txt, 140.0 * dpi, &sub_style)
    };
    let (cancel_tw, _) = d2d.measure_text(cancel_label, 90.0 * dpi, &cancel_style);
    let (now_tw, _) = d2d.measure_text(now_label, 100.0 * dpi, &now_style);

    let ph = 40.0 * dpi;
    let ring_space = if countdown.is_some() { 32.0 * dpi } else { 28.0 * dpi };
    let pad_l = 10.0 * dpi;
    let pad_r = 8.0 * dpi;
    let sub_gap = if sub_w > 0.0 { 7.0 * dpi } else { 0.0 };
    let sep_gap = 10.0 * dpi;
    let cancel_w = cancel_tw + 18.0 * dpi;
    let now_w = now_tw + 22.0 * dpi;
    let pw = (pad_l + ring_space + title_w + sub_gap + sub_w + sep_gap * 2.0 + cancel_w + now_w + pad_r)
        .clamp(210.0 * dpi, 520.0 * dpi);

    let (px, py) = compute_card_placement(
        ((plx - 16.0 * dpi).round() as i32, (ply - 8.0 * dpi).round() as i32, (42.0 * dpi).round() as i32, (42.0 * dpi).round() as i32),
        pw,
        ph,
        work_local,
    );
    let pill = Rect::new(px, py, pw, ph);
    let rad = ph * 0.5;

    // Clean, shadowless Apple matte-obsidian pill (no heavy drop shadow, no neon accents)
    d2d.fill_rounded_rect(pill, rad, Color::rgba(20, 22, 27, 0.94));
    d2d.fill_linear_rounded_rect(
        pill,
        rad,
        (pill.x, pill.y),
        (pill.x, pill.y + pill.h * 0.5),
        &[(0.0, Color::white(0.05)), (1.0, Color::white(0.0))],
    );
    d2d.stroke_rounded_rect(pill, rad, 1.0 * dpi, Color::white(0.10));

    // Refined monochrome countdown ring OR minimal `||` pause emblem (zero neon orange/amber)
    let mut cx = pill.x + pad_l;
    if let Some((secs, _)) = countdown {
        let r = 11.0 * dpi;
        let ring_cx = cx + r;
        let ring_cy = pill.center_y();
        d2d.draw_ring_arc(
            ring_cx,
            ring_cy,
            r,
            rem_frac,
            2.1 * dpi,
            Color::white(0.14),
            Color::white(0.86),
        );
        let num_style = TextStyle::default()
            .size(10.0 * dpi)
            .semibold()
            .color(Color::white(0.94))
            .center()
            .vcenter()
            .nowrap();
        d2d.draw_text(
            &secs.to_string(),
            Rect::new(ring_cx - r, ring_cy - r, r * 2.0, r * 2.0),
            &num_style,
        );
        cx += ring_space;
    } else {
        let badge_r = 10.0 * dpi;
        let bx = cx + badge_r;
        let by = pill.center_y();
        d2d.fill_circle(bx, by, badge_r, Color::white(0.09));
        let bar_w = 2.1 * dpi;
        let bar_h = 8.4 * dpi;
        let bar_col = Color::white(0.84);
        d2d.fill_rounded_rect(
            Rect::new(bx - 3.3 * dpi, by - bar_h * 0.5, bar_w, bar_h),
            1.0 * dpi,
            bar_col,
        );
        d2d.fill_rounded_rect(
            Rect::new(bx + 1.2 * dpi, by - bar_h * 0.5, bar_w, bar_h),
            1.0 * dpi,
            bar_col,
        );
        cx += ring_space;
    }

    // Action title + muted countdown text
    d2d.draw_text(
        title,
        Rect::new(cx, pill.y, title_w + 4.0 * dpi, pill.h),
        &title_style,
    );
    cx += title_w + sub_gap;
    if sub_w > 0.0 {
        d2d.draw_text(
            sub_txt,
            Rect::new(cx, pill.y, sub_w + 4.0 * dpi, pill.h),
            &sub_style,
        );
        cx += sub_w;
    }

    // Hairline separator
    let sep_x = (pill.right() - pad_r - now_w - cancel_w - sep_gap * 0.6).max(cx + 6.0 * dpi);
    d2d.draw_line(
        sep_x,
        pill.y + 10.0 * dpi,
        sep_x,
        pill.bottom() - 10.0 * dpi,
        1.0 * dpi,
        Color::white(0.11),
    );

    // Clickable Cancel (ghost) & Primary Now/Lanjut (crisp Apple white pill, dark ink)
    let btn_y = pill.y + 5.5 * dpi;
    let btn_h = pill.h - 11.0 * dpi;
    let cancel_local = Rect::new(sep_x + 5.0 * dpi, btn_y, cancel_w, btn_h);
    let now_local = Rect::new(cancel_local.right() + 4.0 * dpi, btn_y, now_w, btn_h);

    if hovered_btn == 1 {
        d2d.fill_rounded_rect(cancel_local, btn_h * 0.5, Color::white(0.09));
    }
    d2d.draw_text(cancel_label, cancel_local, &cancel_style);

    d2d.fill_rounded_rect(
        now_local,
        btn_h * 0.5,
        Color::white(if hovered_btn == 2 { 1.0 } else { 0.90 }),
    );
    d2d.draw_text(now_label, now_local, &now_style);

    let to_screen = |r: Rect| Rect::new(r.x + vx as f32, r.y + vy as f32, r.w, r.h);
    let hit = InteractivePillHit {
        pill_screen: to_screen(pill),
        cancel_screen: to_screen(cancel_local),
        now_screen: to_screen(now_local),
    };
    let dirty = Rect::new(
        pill.x - 4.0 * dpi,
        pill.y - 4.0 * dpi,
        pill.w + 8.0 * dpi,
        pill.h + 8.0 * dpi,
    );
    (dirty, hit)
}

fn draw_freehand_stroke(
    d2d: &mut D2dEngine,
    points: &[(i32, i32)],
    vx: i32,
    vy: i32,
    accent: Color,
    dpi: f32,
) -> Rect {
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let local: Vec<(f32, f32)> = points
        .iter()
        .map(|&(px, py)| {
            let lx = (px - vx) as f32;
            let ly = (py - vy) as f32;
            min_x = min_x.min(lx);
            min_y = min_y.min(ly);
            max_x = max_x.max(lx);
            max_y = max_y.max(ly);
            (lx, ly)
        })
        .collect();

    let glow = accent.with_alpha(0.24);
    let core = accent.with_alpha(0.95);
    if local.len() == 2 {
        d2d.draw_line(
            local[0].0, local[0].1, local[1].0, local[1].1, 6.2 * dpi, glow,
        );
        d2d.draw_line(
            local[0].0, local[0].1, local[1].0, local[1].1, 2.8 * dpi, core,
        );
    } else {
        // Smooth quadratic midpoint interpolation for natural hand-drawn coret-coret look
        for i in 0..local.len() - 1 {
            let p0 = if i == 0 {
                local[0]
            } else {
                (
                    (local[i - 1].0 + local[i].0) * 0.5,
                    (local[i - 1].1 + local[i].1) * 0.5,
                )
            };
            let p1 = local[i];
            let p2 = if i + 1 == local.len() - 1 {
                local[i + 1]
            } else {
                (
                    (local[i].0 + local[i + 1].0) * 0.5,
                    (local[i].1 + local[i + 1].1) * 0.5,
                )
            };
            d2d.stroke_quad_bezier(p0, p1, p2, 6.4 * dpi, glow);
            d2d.stroke_quad_bezier(p0, p1, p2, 2.8 * dpi, core);
        }
    }
    let pad = 12.0 * dpi;
    Rect::new(
        min_x - pad,
        min_y - pad,
        (max_x - min_x).max(1.0) + pad * 2.0,
        (max_y - min_y).max(1.0) + pad * 2.0,
    )
}

fn draw_points_arrow(
    d2d: &mut D2dEngine,
    p0: (f32, f32),
    p2: (f32, f32),
    accent: Color,
    dpi: f32,
) -> Rect {
    let vx = p2.0 - p0.0;
    let vy = p2.1 - p0.1;
    let seg_len = (vx * vx + vy * vy).sqrt().max(1.0);
    let mid = ((p0.0 + p2.0) * 0.5, (p0.1 + p2.1) * 0.5);
    let nx = -vy / seg_len;
    let ny = vx / seg_len;
    let bend = (seg_len * 0.14).clamp(6.0 * dpi, 26.0 * dpi);
    let p1 = (mid.0 + nx * bend, mid.1 + ny * bend);

    d2d.stroke_quad_bezier(p0, p1, p2, 5.2 * dpi, accent.with_alpha(0.22));
    d2d.stroke_quad_bezier(p0, p1, p2, 2.4 * dpi, accent.with_alpha(0.95));
    d2d.fill_circle(p0.0, p0.1, 3.2 * dpi, accent.with_alpha(0.95));

    let tx = p2.0 - p1.0;
    let ty = p2.1 - p1.1;
    let ulen = (tx * tx + ty * ty).sqrt().max(1.0);
    let ux = tx / ulen;
    let uy = ty / ulen;
    let px = -uy;
    let py = ux;
    let head_len = 10.0 * dpi;
    let head_half = 5.5 * dpi;
    let base = (p2.0 - ux * head_len, p2.1 - uy * head_len);
    let tip = (p2.0 + ux * 1.5 * dpi, p2.1 + uy * 1.5 * dpi);
    d2d.fill_triangle(
        tip,
        (base.0 + px * head_half, base.1 + py * head_half),
        (base.0 - px * head_half, base.1 - py * head_half),
        accent,
    );

    let pad = head_len + 8.0 * dpi;
    let min_x = p0.0.min(p1.0).min(p2.0) - pad;
    let min_y = p0.1.min(p1.1).min(p2.1) - pad;
    let max_x = p0.0.max(p1.0).max(p2.0) + pad;
    let max_y = p0.1.max(p1.1).max(p2.1) + pad;
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

struct DirtyTracker {
    has_any: bool,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    limit_w: f32,
    limit_h: f32,
}

impl DirtyTracker {
    fn new(limit_w: f32, limit_h: f32) -> Self {
        Self {
            has_any: false,
            min_x: 0.0,
            min_y: 0.0,
            max_x: 0.0,
            max_y: 0.0,
            limit_w,
            limit_h,
        }
    }

    fn include_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let x0 = x.floor().max(0.0);
        let y0 = y.floor().max(0.0);
        let x1 = (x + w).ceil().min(self.limit_w);
        let y1 = (y + h).ceil().min(self.limit_h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        if !self.has_any {
            self.min_x = x0;
            self.min_y = y0;
            self.max_x = x1;
            self.max_y = y1;
            self.has_any = true;
        } else {
            self.min_x = self.min_x.min(x0);
            self.min_y = self.min_y.min(y0);
            self.max_x = self.max_x.max(x1);
            self.max_y = self.max_y.max(y1);
        }
    }

    fn to_rect(&self) -> RECT {
        if !self.has_any {
            return RECT::default();
        }
        RECT {
            left: self.min_x as i32,
            top: self.min_y as i32,
            right: self.max_x as i32,
            bottom: self.max_y as i32,
        }
    }
}

struct WhiteboardNoteLayout {
    w: f32,
    h: f32,
    caption_h: f32,
    body_h: f32,
    pad_l: f32,
    pad_r: f32,
    pad_y: f32,
    bar_w: f32,
    caption_style: TextStyle,
    body_style: TextStyle,
}

fn measure_whiteboard_note(
    d2d: &mut D2dEngine,
    caption: &str,
    body: &str,
    dpi: f32,
) -> WhiteboardNoteLayout {
    let min_w = 88.0 * dpi;
    let max_w = 480.0 * dpi;
    let bar_w = 3.0 * dpi;
    let pad_l = 12.0 * dpi + bar_w;
    let pad_r = 14.0 * dpi;
    let pad_y = 8.0 * dpi;

    let caption_style = TextStyle::default()
        .size(10.5 * dpi)
        .semibold()
        .color(Color::white(0.68));
    let mut body_style = TextStyle::default()
        .size(13.5 * dpi)
        .medium()
        .color(Color::white(0.97));
    if is_math_note(body) {
        body_style = body_style.mono();
    }

    let max_text_w = (max_w - pad_l - pad_r).max(40.0);
    let (cw, ch) = if caption.is_empty() {
        (0.0, 0.0)
    } else {
        d2d.measure_text(caption, max_text_w, &caption_style)
    };
    let (bw, _) = d2d.measure_text(body, max_text_w, &body_style);
    let w = (cw.max(bw) + pad_l + pad_r + 6.0 * dpi).clamp(min_w, max_w);
    let content_w = (w - pad_l - pad_r).max(32.0);
    let caption_h = if caption.is_empty() {
        0.0
    } else {
        ch.max(d2d.measure_text(caption, content_w, &caption_style).1)
    };
    let body_h = d2d.measure_text(body, content_w, &body_style).1;
    let gap = if caption.is_empty() { 0.0 } else { 2.0 * dpi };
    let h = pad_y * 2.0 + caption_h + gap + body_h;

    WhiteboardNoteLayout {
        w,
        h,
        caption_h,
        body_h,
        pad_l,
        pad_r,
        pad_y,
        bar_w,
        caption_style,
        body_style,
    }
}

fn draw_whiteboard_note(
    d2d: &mut D2dEngine,
    rect: Rect,
    caption: &str,
    body: &str,
    accent: Color,
    layout: &WhiteboardNoteLayout,
    dpi: f32,
) {
    let radius = 8.0 * dpi;
    // Soft shadow for readability over both bright clouds and dark backgrounds
    d2d.fill_rounded_rect(
        Rect::new(
            rect.x - 1.5 * dpi,
            rect.y + 3.0 * dpi,
            rect.w + 3.0 * dpi,
            rect.h + 1.0 * dpi,
        ),
        radius + 1.5 * dpi,
        Color::black(0.24),
    );
    d2d.fill_rounded_rect(rect, radius, NOTE_BG);
    d2d.stroke_rounded_rect(rect, radius, 1.0 * dpi, NOTE_BORDER);

    // Crisp left chalk/ink accent bar instead of bloated toast dot
    let bar_x = rect.x + 5.0 * dpi;
    let bar_y = rect.y + 6.0 * dpi;
    let bar_h = (rect.h - 12.0 * dpi).max(8.0 * dpi);
    d2d.fill_rounded_rect(
        Rect::new(bar_x, bar_y, layout.bar_w, bar_h),
        layout.bar_w * 0.5,
        accent.with_alpha(0.95),
    );

    let content_w = (rect.w - layout.pad_l - layout.pad_r).max(24.0);
    let mut y = rect.y + layout.pad_y;
    if !caption.is_empty() {
        let mut cap_style = layout.caption_style.clone();
        cap_style.color = accent.lerp(Color::white(0.95), 0.45);
        d2d.draw_text(
            caption,
            Rect::new(rect.x + layout.pad_l, y, content_w, layout.caption_h + 2.0 * dpi),
            &cap_style,
        );
        y += layout.caption_h + 2.0 * dpi;
    }
    d2d.draw_text(
        body,
        Rect::new(rect.x + layout.pad_l, y, content_w, layout.body_h + 2.0 * dpi),
        &layout.body_style,
    );
}

struct CardLayout {
    w: f32,
    h: f32,
    header_h: f32,
    detail_h: f32,
    hint_h: f32,
    pad_x: f32,
    pad_y: f32,
    dot_space: f32,
    header_style: TextStyle,
    detail_style: TextStyle,
    hint_style: TextStyle,
}

fn measure_card_layout(
    d2d: &mut D2dEngine,
    header: &str,
    detail: &str,
    hint: &str,
    dpi: f32,
) -> CardLayout {
    let min_w = 228.0 * dpi;
    let max_w = 360.0 * dpi;
    let pad_x = 14.0 * dpi;
    let pad_y = 11.0 * dpi;
    let dot_space = 15.0 * dpi;

    let header_style = TextStyle::default()
        .size(13.0 * dpi)
        .semibold()
        .color(Color::white(0.95));
    let detail_style = TextStyle::default()
        .size(11.5 * dpi)
        .color(Color::white(0.72));
    let hint_style = TextStyle::default()
        .size(10.0 * dpi)
        .color(Color::white(0.46))
        .align(TextAlign::Left);

    let max_text_w = max_w - pad_x * 2.0;
    let (hw_unwrapped, _) = d2d.measure_text(header, max_text_w - dot_space, &header_style);
    let (dw_unwrapped, _) = if detail.is_empty() {
        (0.0, 0.0)
    } else {
        d2d.measure_text(detail, max_text_w, &detail_style)
    };
    let (hint_w, hint_h) = if hint.is_empty() {
        (0.0, 0.0)
    } else {
        d2d.measure_text(hint, max_text_w, &hint_style)
    };

    let desired_w = (hw_unwrapped + dot_space)
        .max(dw_unwrapped)
        .max(hint_w)
        + pad_x * 2.0
        + 4.0 * dpi;
    let min_w = if hint.is_empty() && detail.is_empty() {
        120.0 * dpi
    } else {
        min_w
    };
    let w = desired_w.clamp(min_w, max_w);
    let content_w = (w - pad_x * 2.0).max(40.0);

    let (_, header_h) =
        d2d.measure_text(header, (content_w - dot_space).max(32.0), &header_style);
    let detail_h = if detail.is_empty() {
        0.0
    } else {
        d2d.measure_text(detail, content_w, &detail_style).1
    };

    let gap_detail = if detail.is_empty() { 0.0 } else { 4.0 * dpi };
    let gap_hint = if hint.is_empty() { 0.0 } else { 6.0 * dpi };
    let h = pad_y * 2.0 + header_h + gap_detail + detail_h + gap_hint + hint_h;

    CardLayout {
        w,
        h,
        header_h,
        detail_h,
        hint_h,
        pad_x,
        pad_y,
        dot_space,
        header_style,
        detail_style,
        hint_style,
    }
}

trait TextStyleAlignExt {
    fn align(self, align: TextAlign) -> Self;
}

impl TextStyleAlignExt for TextStyle {
    fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }
}

fn draw_upcoming_dot(d2d: &mut D2dEngine, cx: f32, cy: f32, r: f32, label: &str, dpi: f32) {
    d2d.fill_circle(cx, cy, r + 3.0 * dpi, ACCENT_SKY.with_alpha(0.10));
    d2d.fill_circle(cx, cy, r, Color::rgba(14, 16, 22, 0.80));
    d2d.stroke_circle(cx, cy, r, 1.3 * dpi, ACCENT_SKY.with_alpha(0.62));
    let style = TextStyle::default()
        .size(10.5 * dpi)
        .semibold()
        .color(ACCENT_SKY_SOFT.with_alpha(0.92))
        .center()
        .vcenter()
        .nowrap();
    d2d.draw_text(label, Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), &style);
}

#[allow(clippy::too_many_arguments)]
fn draw_target_highlight(
    d2d: &mut D2dEngine,
    target: Rect,
    is_circle: bool,
    accent: Color,
    breath: f32,
    pulse: f32,
    pulse_eased: f32,
    dpi: f32,
) -> Rect {
    let pad = 5.0 * dpi;
    let expand_max = 22.0 * dpi;
    if is_circle {
        let cx = target.center_x();
        let cy = target.center_y();
        let base_r = (target.w.max(target.h) * 0.5 + pad).max(16.0 * dpi);
        let pulse_r = base_r + expand_max * pulse_eased;

        d2d.fill_radial_glow(
            cx,
            cy,
            base_r + 12.0 * dpi,
            base_r + 12.0 * dpi,
            accent.with_alpha(0.12 + 0.05 * breath),
            accent.with_alpha(0.0),
        );
        d2d.stroke_circle(
            cx,
            cy,
            pulse_r,
            1.4 * dpi,
            accent.with_alpha((1.0 - pulse) * 0.55),
        );
        d2d.stroke_circle(
            cx,
            cy,
            base_r,
            2.2 * dpi,
            accent.with_alpha(0.76 + 0.22 * breath),
        );
        d2d.stroke_circle(
            cx,
            cy,
            (base_r - 1.5 * dpi).max(2.0),
            0.8 * dpi,
            Color::white(0.32),
        );

        let full_r = pulse_r + 16.0 * dpi;
        Rect::new(cx - full_r, cy - full_r, full_r * 2.0, full_r * 2.0)
    } else {
        let outer = Rect::new(
            target.x - pad,
            target.y - pad,
            target.w + pad * 2.0,
            target.h + pad * 2.0,
        );
        let radius = (10.0 * dpi).min(outer.w * 0.35).min(outer.h * 0.35);
        let pulse_pad = expand_max * 0.78 * pulse_eased;
        let pulse_rect = Rect::new(
            outer.x - pulse_pad,
            outer.y - pulse_pad,
            outer.w + pulse_pad * 2.0,
            outer.h + pulse_pad * 2.0,
        );

        d2d.fill_rounded_rect(outer, radius, accent.with_alpha(0.06 + 0.04 * breath));
        d2d.stroke_rounded_rect(
            pulse_rect,
            radius + pulse_pad * 0.45,
            1.3 * dpi,
            accent.with_alpha((1.0 - pulse) * 0.46),
        );
        d2d.stroke_rounded_rect(
            outer,
            radius,
            2.2 * dpi,
            accent.with_alpha(0.78 + 0.20 * breath),
        );
        d2d.stroke_rounded_rect(
            outer.inset(1.5 * dpi, 1.5 * dpi),
            (radius - 1.5 * dpi).max(1.0),
            0.8 * dpi,
            Color::white(0.28),
        );

        // Crisp Skydive-style corner ticks
        let tick = (10.0 * dpi)
            .min(outer.w * 0.22)
            .min(outer.h * 0.22)
            .max(5.0 * dpi);
        let tc = Color::white(0.82 + 0.14 * breath);
        let tw = 1.8 * dpi;
        let o = 3.0 * dpi;
        let x0 = outer.x - o;
        let y0 = outer.y - o;
        let x1 = outer.right() + o;
        let y1 = outer.bottom() + o;
        d2d.draw_line(x0, y0, x0 + tick, y0, tw, tc);
        d2d.draw_line(x0, y0, x0, y0 + tick, tw, tc);
        d2d.draw_line(x1 - tick, y0, x1, y0, tw, tc);
        d2d.draw_line(x1, y0, x1, y0 + tick, tw, tc);
        d2d.draw_line(x0, y1, x0 + tick, y1, tw, tc);
        d2d.draw_line(x0, y1 - tick, x0, y1, tw, tc);
        d2d.draw_line(x1 - tick, y1, x1, y1, tw, tc);
        d2d.draw_line(x1, y1 - tick, x1, y1, tw, tc);

        let extra = expand_max + 8.0 * dpi;
        Rect::new(
            outer.x - extra,
            outer.y - extra,
            outer.w + extra * 2.0,
            outer.h + extra * 2.0,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_step_card(
    d2d: &mut D2dEngine,
    rect: Rect,
    header: &str,
    detail: &str,
    hint: &str,
    accent: Color,
    layout: &CardLayout,
    dpi: f32,
) {
    let radius = 12.0 * dpi;

    for (off_y, spread, alpha) in [
        (6.0 * dpi, 6.0 * dpi, 0.14),
        (4.0 * dpi, 3.0 * dpi, 0.18),
        (2.0 * dpi, 1.0 * dpi, 0.22),
    ] {
        let sr = Rect::new(
            rect.x - spread,
            rect.y - spread * 0.5 + off_y,
            rect.w + spread * 2.0,
            rect.h + spread * 1.5,
        );
        d2d.fill_rounded_rect(sr, radius + spread * 0.5, Color::black(alpha));
    }

    d2d.fill_rounded_rect(rect, radius, CARD_BG);
    d2d.fill_linear_rounded_rect(
        rect,
        radius,
        (rect.x, rect.y),
        (rect.x, rect.y + rect.h * 0.55),
        &[(0.0, Color::white(0.06)), (1.0, Color::white(0.0))],
    );
    d2d.stroke_rounded_rect(rect, radius, 1.0 * dpi, CARD_BORDER);

    let dot_cx = rect.x + layout.pad_x + 4.0 * dpi;
    let dot_cy = rect.y + layout.pad_y + (layout.header_h * 0.5).min(9.0 * dpi);
    d2d.fill_circle(dot_cx, dot_cy, 6.0 * dpi, accent.with_alpha(0.22));
    d2d.fill_circle(dot_cx, dot_cy, 3.2 * dpi, accent);

    let content_w = (rect.w - layout.pad_x * 2.0).max(40.0);
    let mut y = rect.y + layout.pad_y;

    d2d.draw_text(
        header,
        Rect::new(
            rect.x + layout.pad_x + layout.dot_space,
            y,
            (content_w - layout.dot_space).max(32.0),
            layout.header_h + 2.0 * dpi,
        ),
        &layout.header_style,
    );
    y += layout.header_h;

    if !detail.is_empty() {
        y += 4.0 * dpi;
        d2d.draw_text(
            detail,
            Rect::new(
                rect.x + layout.pad_x,
                y,
                content_w,
                layout.detail_h + 2.0 * dpi,
            ),
            &layout.detail_style,
        );
        y += layout.detail_h;
    }

    if !hint.is_empty() {
        y += 6.0 * dpi;
        d2d.draw_text(
            hint,
            Rect::new(
                rect.x + layout.pad_x,
                y,
                content_w,
                layout.hint_h + 2.0 * dpi,
            ),
            &layout.hint_style,
        );
    }
}

fn draw_directional_arrow(
    d2d: &mut D2dEngine,
    card: Rect,
    target: Rect,
    is_circle: bool,
    accent: Color,
    dpi: f32,
) -> Option<Rect> {
    let c_cx = card.center_x();
    let c_cy = card.center_y();
    let t_cx = target.center_x();
    let t_cy = target.center_y();

    let dx_all = t_cx - c_cx;
    let dy_all = t_cy - c_cy;
    let dist_all = (dx_all * dx_all + dy_all * dy_all).sqrt();
    if dist_all < 10.0 * dpi {
        return None;
    }

    let (p0, is_vertical) = if card.bottom() <= target.y {
        (
            (
                c_cx.clamp(card.x + 20.0 * dpi, card.right() - 20.0 * dpi),
                card.bottom(),
            ),
            true,
        )
    } else if card.y >= target.bottom() {
        (
            (
                c_cx.clamp(card.x + 20.0 * dpi, card.right() - 20.0 * dpi),
                card.y,
            ),
            true,
        )
    } else if card.right() <= target.x {
        (
            (
                card.right(),
                c_cy.clamp(card.y + 14.0 * dpi, card.bottom() - 14.0 * dpi),
            ),
            false,
        )
    } else if card.x >= target.right() {
        (
            (
                card.x,
                c_cy.clamp(card.y + 14.0 * dpi, card.bottom() - 14.0 * dpi),
            ),
            false,
        )
    } else {
        return None;
    };

    let pad = 8.0 * dpi;
    let p2 = if is_circle {
        let base_r = (target.w.max(target.h) * 0.5 + 8.0 * dpi).max(19.0 * dpi);
        let vx = p0.0 - t_cx;
        let vy = p0.1 - t_cy;
        let len = (vx * vx + vy * vy).sqrt().max(1.0);
        (t_cx + vx / len * base_r, t_cy + vy / len * base_r)
    } else if is_vertical {
        let tx = t_cx.clamp(target.x + 8.0 * dpi, target.right() - 8.0 * dpi);
        let ty = if p0.1 < t_cy {
            target.y - pad
        } else {
            target.bottom() + pad
        };
        (tx, ty)
    } else {
        let tx = if p0.0 < t_cx {
            target.x - pad
        } else {
            target.right() + pad
        };
        let ty = t_cy.clamp(target.y + 8.0 * dpi, target.bottom() - 8.0 * dpi);
        (tx, ty)
    };

    let vx = p2.0 - p0.0;
    let vy = p2.1 - p0.1;
    let seg_len = (vx * vx + vy * vy).sqrt();
    if seg_len < 6.0 * dpi {
        return None;
    }

    let mid = ((p0.0 + p2.0) * 0.5, (p0.1 + p2.1) * 0.5);
    let nx = -vy / seg_len;
    let ny = vx / seg_len;
    let bend = (seg_len * 0.14).clamp(4.0 * dpi, 22.0 * dpi);
    let sign = if is_vertical {
        if vx >= 0.0 {
            1.0
        } else {
            -1.0
        }
    } else if vy >= 0.0 {
        -1.0
    } else {
        1.0
    };
    let p1 = (mid.0 + nx * bend * sign, mid.1 + ny * bend * sign);

    d2d.stroke_quad_bezier(p0, p1, p2, 4.8 * dpi, accent.with_alpha(0.18));
    d2d.stroke_quad_bezier(p0, p1, p2, 2.0 * dpi, accent.with_alpha(0.90));
    d2d.fill_circle(p0.0, p0.1, 3.0 * dpi, accent.with_alpha(0.90));

    let mut tx = p2.0 - p1.0;
    let mut ty = p2.1 - p1.1;
    if (tx * tx + ty * ty).sqrt() < 0.5 {
        tx = vx;
        ty = vy;
    }
    let ulen = (tx * tx + ty * ty).sqrt().max(1.0);
    let ux = tx / ulen;
    let uy = ty / ulen;
    let px = -uy;
    let py = ux;
    let head_len = 9.0 * dpi;
    let head_half = 5.0 * dpi;
    let base = (p2.0 - ux * head_len, p2.1 - uy * head_len);
    let tip = (p2.0 + ux * 1.5 * dpi, p2.1 + uy * 1.5 * dpi);
    let left = (base.0 + px * head_half, base.1 + py * head_half);
    let right = (base.0 - px * head_half, base.1 - py * head_half);
    d2d.fill_triangle(tip, left, right, accent);

    let min_x = p0.0.min(p1.0).min(p2.0) - head_len - 6.0 * dpi;
    let min_y = p0.1.min(p1.1).min(p2.1) - head_len - 6.0 * dpi;
    let max_x = p0.0.max(p1.0).max(p2.0) + head_len + 6.0 * dpi;
    let max_y = p0.1.max(p1.1).max(p2.1) + head_len + 6.0 * dpi;
    Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
}

unsafe fn host_from_hwnd(hwnd: HWND) -> Option<Rc<RefCell<OverlayHost>>> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<OverlayHost>;
    if ptr.is_null() {
        return None;
    }
    let rc = Rc::from_raw(ptr);
    let cloned = Rc::clone(&rc);
    std::mem::forget(rc);
    Some(cloned)
}

unsafe extern "system" fn guide_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            if let Some(rc) = host_from_hwnd(hwnd) {
                if let Ok(host) = rc.try_borrow() {
                    if host.hovered_btn != 0 {
                        let h = LoadCursorW(None, IDC_HAND).unwrap_or_default();
                        SetCursor(Some(h));
                        return LRESULT(1);
                    }
                }
            }
            let h = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            SetCursor(Some(h));
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            if let Some(rc) = host_from_hwnd(hwnd) {
                if let Ok(mut host) = rc.try_borrow_mut() {
                    host.update_selective_click_through();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => LRESULT(0),
        WM_LBUTTONUP => {
            if let Some(rc) = host_from_hwnd(hwnd) {
                if let Ok(mut host) = rc.try_borrow_mut() {
                    host.handle_pill_click();
                }
            }
            LRESULT(0)
        }
        WM_APP_GUIDE_WAKE | WM_DISPLAYCHANGE => {
            if let Some(rc) = host_from_hwnd(hwnd) {
                if let Ok(mut host) = rc.try_borrow_mut() {
                    if msg == WM_DISPLAYCHANGE {
                        host.full_upload_needed = true;
                    }
                    host.sync_and_render();
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_GUIDE_ID {
                if let Some(rc) = host_from_hwnd(hwnd) {
                    if let Ok(mut host) = rc.try_borrow_mut() {
                        host.on_timer_tick();
                    }
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), TIMER_GUIDE_ID);
            if let Some(rc) = host_from_hwnd(hwnd) {
                if let Ok(host) = rc.try_borrow() {
                    host.controller.overlay_hwnd.store(0, Ordering::Release);
                }
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run_overlay_thread(controller: GuideOverlayController, ui: UiSender) -> Result<(), String> {
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let hinst: HINSTANCE = GetModuleHandleW(None)
            .map(|h| HINSTANCE(h.0))
            .unwrap_or_default();

        let class_name: Vec<u16> = "SelaBarGuideOverlayWnd\0".encode_utf16().collect();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(guide_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (vx, vy, vw, vh) = virtual_screen_bounds();
        let ex_style = WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE;
        let title: Vec<u16> = "SelaBar Guide Overlay\0".encode_utf16().collect();

        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            vx,
            vy,
            vw,
            vh,
            None,
            None,
            Some(hinst),
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

        // Tag window with an explicit Win32 property so enumeration always excludes it (DeskDive pattern).
        let prop_name: Vec<u16> = "SelaBar.Overlay\0".encode_utf16().collect();
        let _ = SetPropW(
            hwnd,
            PCWSTR(prop_name.as_ptr()),
            Some(windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut())),
        );

        let excluded_set = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok();
        let mut actual_affinity = 0u32;
        let verified = excluded_set
            && GetWindowDisplayAffinity(hwnd, &mut actual_affinity).is_ok()
            && actual_affinity == WDA_EXCLUDEFROMCAPTURE.0;
        if !verified {
            crate::backend::logfile::append(&format!(
                "[guide_overlay] WARNING: WDA_EXCLUDEFROMCAPTURE not active (set_ok={} affinity={})",
                excluded_set, actual_affinity
            ));
        }

        let d2d = D2dEngine::new()?;
        let now = Instant::now();
        let host = Rc::new(RefCell::new(OverlayHost {
            hwnd,
            controller: controller.clone(),
            ui,
            d2d,
            dib: DibSurface::default(),
            start_time: now,
            last_frame: now,
            is_shown: false,
            timer_running: false,
            click_through_enabled: true,
            last_version: 0,
            last_vscreen: (vx, vy, vw, vh),
            prev_dirty: None,
            full_upload_needed: true,
            prev_lbutton_down: false,
            last_clear_gen: 0,
            motion: PointerMotion::default(),
            last_acting_key: None,
            acting_ripple_ms: None,
            pill_hit: None,
            dismiss_pill_hit: None,
            hovered_btn: 0,
        }));

        let raw_ptr = Rc::into_raw(host.clone());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
        controller
            .overlay_hwnd
            .store(hwnd.0 as isize, Ordering::Release);

        host.borrow_mut().sync_and_render();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<OverlayHost>;
        if !ptr.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Rc::from_raw(ptr));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_step(id: &str, idx: u32, total: u32) -> GuideAnnotation {
        GuideAnnotation {
            id: id.into(),
            label: format!("Klik {id}"),
            detail: "Langkah panduan".into(),
            step_index: idx,
            total_steps: total,
            rect: (200, 300, 120, 40),
            kind: "box".into(),
            auto_advance_on_click: true,
            ..Default::default()
        }
    }

    #[test]
    fn controller_state_transitions() {
        let ctrl = GuideOverlayController::new();
        assert!(!ctrl.is_active());
        assert!(ctrl.active_step().is_none());
        let (steps, idx, vis, v0) = ctrl.snapshot();
        assert!(steps.is_empty());
        assert_eq!(idx, 0);
        assert!(!vis);

        ctrl.set_steps(vec![
            sample_step("a", 0, 3),
            sample_step("b", 1, 3),
            sample_step("c", 2, 3),
        ]);
        assert!(ctrl.is_active());
        assert_eq!(ctrl.active_step().unwrap().id, "a");
        let (steps, idx, vis, v1) = ctrl.snapshot();
        assert_eq!(steps.len(), 3);
        assert_eq!(idx, 0);
        assert!(vis);
        assert!(v1 > v0);

        assert_eq!(ctrl.advance_step(), Some(1));
        assert_eq!(ctrl.active_step().unwrap().id, "b");
        assert_eq!(ctrl.advance_step(), Some(2));
        assert_eq!(ctrl.active_step().unwrap().id, "c");
        assert_eq!(ctrl.advance_step(), None);
        assert!(!ctrl.is_active());
        assert!(ctrl.active_step().is_none());

        ctrl.set_steps(vec![sample_step("x", 0, 1)]);
        assert!(ctrl.is_active());
        ctrl.clear();
        assert!(!ctrl.is_active());
    }

    #[test]
    fn pointer_lifecycle_and_persistent_append_work() {
        let ctrl = GuideOverlayController::new();
        ctrl.set_pointer_thinking(400, 300, "Menganalisis");
        assert!(ctrl.is_active());
        assert!(matches!(ctrl.pointer_state(), AiPointerState::Thinking { x: 400, y: 300, .. }));

        ctrl.append_steps(vec![GuideAnnotation {
            id: "draw-1".into(),
            label: "Bagian penting".into(),
            kind: "freehand".into(),
            points: vec![(100, 100), (200, 120), (260, 110)],
            color: "amber".into(),
            ..Default::default()
        }]);
        ctrl.hide_pointer();
        // Persistent drawing remains active even after pointer hides
        assert!(ctrl.is_active());
        assert_eq!(ctrl.pointer_state(), AiPointerState::Hidden);
        assert_eq!(ctrl.snapshot().0.len(), 1);
        assert!(ctrl.snapshot().0[0].persistent);

        // Countdown confirm resolves cleanly
        let mut rx = ctrl.request_countdown_confirm(500, 400, "Press Search", 15, true);
        assert!(matches!(ctrl.pointer_state(), AiPointerState::Confirming { .. }));
        assert!(ctrl.resolve_pending_confirm(true));
        assert_eq!(rx.try_recv(), Ok(true));

        ctrl.clear();
        assert!(!ctrl.is_active());
    }

    #[test]
    fn card_placement_near_bottom_places_above() {
        let bounds = (0, 0, 1920, 1080);
        let target = (900, 1000, 120, 48);
        let (x, y) = compute_card_placement(target, 300.0, 100.0, bounds);
        assert!(y + 100.0 <= target.1 as f32);
        assert!(x >= 0.0 && x + 300.0 <= 1920.0);
        assert!(y >= 0.0 && y + 100.0 <= 1080.0);
    }

    #[test]
    fn card_placement_near_top_places_below() {
        let bounds = (0, 0, 1920, 1080);
        let target = (900, 20, 120, 40);
        let (x, y) = compute_card_placement(target, 300.0, 100.0, bounds);
        assert!(y >= (target.1 + target.3) as f32);
        assert!(x >= 0.0 && x + 300.0 <= 1920.0);
    }

    #[test]
    fn card_placement_near_right_edge_clamps_cleanly() {
        let bounds = (0, 0, 1920, 1080);
        let target = (1860, 400, 50, 40);
        let (x, y) = compute_card_placement(target, 320.0, 96.0, bounds);
        assert!(x >= 0.0 && x + 320.0 <= 1920.0);
        assert!(y >= 0.0 && y + 96.0 <= 1080.0);
    }

    #[test]
    fn card_placement_huge_target_stays_in_bounds() {
        let bounds = (100, 50, 1280, 720);
        let target = (100, 50, 1280, 720);
        let (x, y) = compute_card_placement(target, 320.0, 120.0, bounds);
        assert!(x >= bounds.0 as f32 && x + 320.0 <= (bounds.0 + bounds.2) as f32);
        assert!(y >= bounds.1 as f32 && y + 120.0 <= (bounds.1 + bounds.3) as f32);
    }

    #[test]
    fn pointer_motion_glides_without_overshoot_or_jiggle() {
        let mut m = PointerMotion::default();
        // First sample initializes at starting coordinate
        assert!(m.step(200.0, 200.0, 0.016));
        assert_eq!((m.x, m.y), (200.0, 200.0));

        // Glide to (800, 500): strictly monotonic toward target, zero overshoot
        let mut prev_x = m.x;
        let mut prev_y = m.y;
        for _ in 0..80 {
            m.step(800.0, 500.0, 0.016);
            assert!(m.x >= prev_x - 0.001, "x moved backwards: {} -> {}", prev_x, m.x);
            assert!(m.y >= prev_y - 0.001, "y moved backwards: {} -> {}", prev_y, m.y);
            assert!(m.x <= 800.001, "x overshot: {}", m.x);
            assert!(m.y <= 500.001, "y overshot: {}", m.y);
            prev_x = m.x;
            prev_y = m.y;
        }
        assert!(m.arrived);
        assert_eq!((m.x, m.y), (800.0, 500.0));

        // Mid-flight reversal (right -> left) must not whip further right
        m.step(1200.0, 500.0, 0.016);
        let before_rev = m.x;
        m.step(400.0, 500.0, 0.016);
        assert!(m.x <= before_rev + 0.001, "reversal kicked backwards: {} -> {}", before_rev, m.x);
        assert!(m.x >= 399.999, "reversal overshot left: {}", m.x);
    }

    #[test]
    fn pointer_stays_parked_after_click_and_scroll_works() {
        let ctrl = GuideOverlayController::new();
        assert_eq!(ctrl.last_pointer_xy(), None);

        ctrl.set_pointer_acting(742, 388, "Klik tombol");
        assert_eq!(ctrl.last_pointer_xy(), Some((742, 388)));

        // Hiding pointer must preserve last clicked coordinates
        ctrl.hide_pointer();
        assert_eq!(ctrl.pointer_state(), AiPointerState::Hidden);
        assert_eq!(ctrl.last_pointer_xy(), Some((742, 388)));

        // Thinking_here stays parked right at (742, 388) instead of snapping to center
        ctrl.set_pointer_thinking_here("Menganalisis...");
        assert!(matches!(
            ctrl.pointer_state(),
            AiPointerState::Thinking { x: 742, y: 388, .. }
        ));

        // Scrolling_here stays parked at (742, 388) and normalizes direction
        ctrl.set_pointer_scrolling_here("atas", 4);
        assert!(matches!(
            ctrl.pointer_state(),
            AiPointerState::Scrolling { x: 742, y: 388, ref dir, amount: 4, .. } if dir == "up"
        ));

        // Scrolling at new position moves last_xy there
        ctrl.set_pointer_scrolling(510, 620, "down", 3);
        assert_eq!(ctrl.last_pointer_xy(), Some((510, 620)));

        // Clear resets last_xy for a brand-new session
        ctrl.clear();
        assert_eq!(ctrl.last_pointer_xy(), None);
    }

    #[test]
    fn overlapping_text_notes_cascade_downward_cleanly() {
        let bounds = (0, 0, 1920, 1080);
        let gap = 10.0;
        // Simulates Foto 6 where 4 math notes arrive at near-identical y coords
        let desired_notes = [
            (240.0, 420.0, 340.0, 36.0),
            (240.0, 435.0, 360.0, 36.0),
            (240.0, 450.0, 350.0, 36.0),
            (240.0, 465.0, 300.0, 36.0),
        ];
        let mut placed: Vec<(f32, f32, f32, f32)> = Vec::new();
        for d in desired_notes {
            let (x, y) = resolve_non_overlapping_rect(d, &placed, bounds, gap);
            placed.push((x, y, d.2, d.3));
        }
        assert_eq!(placed.len(), 4);
        for i in 1..placed.len() {
            assert!(
                placed[i].1 >= placed[i - 1].1 + placed[i - 1].3 + gap - 0.01,
                "note {} overlapped note {}: {:?} vs {:?}",
                i,
                i - 1,
                placed[i],
                placed[i - 1]
            );
        }
        // Pairwise non-overlap check
        for i in 0..placed.len() {
            for j in (i + 1)..placed.len() {
                let a = placed[i];
                let b = placed[j];
                let overlap = a.0 < b.0 + b.2 && a.0 + a.2 > b.0 && a.1 < b.1 + b.3 && a.1 + a.3 > b.1;
                assert!(!overlap, "notes {} and {} overlap: {:?} vs {:?}", i, j, a, b);
            }
        }
    }

    #[test]
    fn math_note_detection_distinguishes_equations_from_prose() {
        assert!(is_math_note("50 L / 10 mnt = 5 L/mnt"));
        assert!(is_math_note("32 × 5 = 160 L"));
        assert!(!is_math_note("Lihat bagian ini"));
        assert!(!is_math_note("Langkah awal"));
    }

    #[test]
    fn scrolling_auto_expires_and_preserves_last_xy() {
        let ctrl = GuideOverlayController::new();
        ctrl.set_pointer_scrolling(640, 480, "down", 3);
        let started_ms = match ctrl.pointer_state() {
            AiPointerState::Scrolling { started_ms, .. } => started_ms,
            other => panic!("expected Scrolling state, got {other:?}"),
        };

        assert!(!ctrl.expire_scrolling_if_due(started_ms + SCROLL_ANIM_MS - 1));
        assert!(matches!(ctrl.pointer_state(), AiPointerState::Scrolling { .. }));
        assert!(ctrl.is_active());

        assert!(ctrl.expire_scrolling_if_due(started_ms + SCROLL_ANIM_MS));
        assert_eq!(ctrl.pointer_state(), AiPointerState::Hidden);
        assert_eq!(ctrl.last_pointer_xy(), Some((640, 480)));
        assert!(!ctrl.is_active());

        // With persistent annotations present, expiring Scrolling keeps drawings visible
        ctrl.append_steps(vec![GuideAnnotation {
            id: "note-1".into(),
            label: "50 / 10 = 5".into(),
            kind: "text".into(),
            rect: (100, 120, 200, 36),
            ..Default::default()
        }]);
        ctrl.set_pointer_scrolling_here("up", 2);
        let started2 = match ctrl.pointer_state() {
            AiPointerState::Scrolling { started_ms, x, y, .. } => {
                assert_eq!((x, y), (640, 480));
                started_ms
            }
            other => panic!("expected Scrolling state, got {other:?}"),
        };
        assert!(ctrl.expire_scrolling_if_due(started2 + SCROLL_ANIM_MS));
        assert_eq!(ctrl.pointer_state(), AiPointerState::Hidden);
        assert_eq!(ctrl.last_pointer_xy(), Some((640, 480)));
        assert!(ctrl.is_active());
        assert_eq!(ctrl.snapshot().0.len(), 1);
    }

    #[test]
    fn dive_done_pill_auto_expires_and_ghost_cursor_removed() {
        let ctrl = GuideOverlayController::new();
        ctrl.set_pointer_done_here("Selesai 15/15", true);
        let started_ms = match ctrl.pointer_state() {
            AiPointerState::Done { started_ms, ok, ref status, .. } => {
                assert!(ok);
                assert_eq!(status, "Selesai 15/15");
                started_ms
            }
            other => panic!("expected Done state, got {other:?}"),
        };
        assert!(!ctrl.expire_scrolling_if_due(started_ms + DONE_OK_ANIM_MS - 1));
        assert!(ctrl.expire_scrolling_if_due(started_ms + DONE_OK_ANIM_MS));
        assert_eq!(ctrl.pointer_state(), AiPointerState::Hidden);

        // Guard against ghost cursor arrow reintroduction in production code
        let src = include_str!("guide_overlay.rs");
        let prod = &src[..src.find("#[cfg(test)]").unwrap_or(src.len())];
        assert!(!prod.contains("fn draw_ai_cursor_arrow("));
    }

    #[test]
    fn hide_pointer_unless_done_preserves_done_pill_and_clears_active_states() {
        let ctrl = GuideOverlayController::new();
        assert!(!ctrl.is_pointer_active());

        ctrl.set_pointer_thinking(320, 240, "Dive: klik tombol");
        assert!(ctrl.is_pointer_active());
        ctrl.hide_pointer_unless_done();
        assert_eq!(ctrl.pointer_state(), AiPointerState::Hidden);
        assert!(!ctrl.is_pointer_active());

        ctrl.set_pointer_done_here("Dive dihentikan", false);
        assert!(!ctrl.is_pointer_active());
        // Dropping an aborted task's PointerCleanupGuard must NOT erase the Done pill
        ctrl.hide_pointer_unless_done();
        assert!(matches!(ctrl.pointer_state(), AiPointerState::Done { ok: false, .. }));

        // Emergency kill switch clear() DOES wipe the Done pill completely
        ctrl.clear();
        assert_eq!(ctrl.pointer_state(), AiPointerState::Hidden);
    }
}
