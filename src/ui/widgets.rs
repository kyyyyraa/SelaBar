use crate::backend::clipboard;
use crate::ui::d2d::{Color, D2dEngine, Rect, TextAlign, TextStyle};
use crate::ui::icons::IconId;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static OS_ANIM_CACHED_VAL: AtomicBool = AtomicBool::new(true);
static OS_ANIM_CACHED_MS: AtomicU64 = AtomicU64::new(0);

/// Returns whether Windows client-area animations are enabled (`SPI_GETCLIENTAREAANIMATION`),
/// cached for 5 seconds to avoid per-frame Win32 syscalls.
pub fn os_animations_enabled() -> bool {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last = OS_ANIM_CACHED_MS.load(Ordering::Relaxed);
    if last != 0 && now_ms.saturating_sub(last) < 5_000 {
        return OS_ANIM_CACHED_VAL.load(Ordering::Relaxed);
    }
    let mut enabled: i32 = 1;
    let ok = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows_sys::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    let res = if ok != 0 { enabled != 0 } else { true };
    OS_ANIM_CACHED_VAL.store(res, Ordering::Relaxed);
    OS_ANIM_CACHED_MS.store(now_ms.max(1), Ordering::Relaxed);
    res
}

/// Scales a rectangle around its center point.
#[inline]
pub fn scale_rect_center(r: Rect, scale: f32) -> Rect {
    if (scale - 1.0).abs() < 0.0005 {
        return r;
    }
    let nw = r.w * scale;
    let nh = r.h * scale;
    Rect::new(r.center_x() - nw * 0.5, r.center_y() - nh * 0.5, nw, nh)
}

#[derive(Debug, Clone, Copy)]
pub struct LiquidSlide {
    pub pos: f32,
    pub vel: f32,
    pub target: f32,
    /// Frame that last drew this widget; one that is no longer drawn never keeps the window animating.
    seen: u32,
}

/// Critically damped spring, solved exactly: stable at any frame rate and it never overshoots.
fn spring_to(pos: f32, vel: f32, target: f32, dt: f32) -> (f32, f32) {
    const OMEGA: f32 = 34.0;
    let x = pos - target;
    let b = vel + OMEGA * x;
    let decay = (-OMEGA * dt).exp();
    (target + (x + b * dt) * decay, (vel - OMEGA * b * dt) * decay)
}

#[derive(Debug, Clone, Copy)]
struct BtnMotion {
    hover: f32,
    press: f32,
    seen: u32,
}

pub const VK_BACK: u32 = 0x08;
pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_END: u32 = 0x23;
pub const VK_HOME: u32 = 0x24;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_DELETE: u32 = 0x2E;

#[derive(Debug, Clone, Copy)]
pub struct KeyEvent {
    pub vk: u32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    Arrow,
    Pointer,
    Text,
}

#[derive(Debug, Clone)]
pub struct UiInput {
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub mouse_inside: bool,
    pub left_down: bool,
    pub left_pressed: bool,
    pub left_released: bool,
    pub right_pressed: bool,
    pub wheel_y: f32,
    pub wheel_x: f32,
    pub keys: Vec<KeyEvent>,
    pub chars: Vec<char>,
    pub now_ms: u64,
    pub dt: f32,
    pub win_x: i32,
    pub win_y: i32,
}

impl Default for UiInput {
    fn default() -> Self {
        Self {
            mouse_x: -1000.0,
            mouse_y: -1000.0,
            mouse_inside: false,
            left_down: false,
            left_pressed: false,
            left_released: false,
            right_pressed: false,
            wheel_y: 0.0,
            wheel_x: 0.0,
            keys: Vec::new(),
            chars: Vec::new(),
            now_ms: 0,
            dt: 0.016,
            win_x: 0,
            win_y: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct HitEntry {
    id: String,
    rect: Rect,
    cursor: CursorKind,
    tooltip: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct HitResult {
    pub hovered: bool,
    pub clicked: bool,
    pub right_clicked: bool,
    pub pressed: bool,
    pub down: bool,
}

pub struct HitRegistry {
    prev_hits: Vec<HitEntry>,
    curr_hits: Vec<HitEntry>,
    shell_rects: Vec<Rect>,
    clip_stack: Vec<Rect>,
    switch_anim: std::collections::HashMap<String, (f32, u32)>,
    frame_no: u32,
    segmented_anim: std::collections::HashMap<String, LiquidSlide>,
    liquid_px_anim: std::collections::HashMap<String, LiquidSlide>,
    btn_anim: std::collections::HashMap<String, BtnMotion>,
    copy_ok_until: std::collections::HashMap<String, u64>,
    /// Optional test/preview override for OS animation setting (`None` = query Windows).
    pub animations_override: Option<bool>,
    pub hovered_id: Option<String>,
    pub pressed_id: Option<String>,
    pub focused_input: Option<String>,
    pub prev_focused_input: Option<String>,
    hover_start_ms: u64,
    last_hovered_id: Option<String>,
}

impl HitRegistry {
    pub fn new() -> Self {
        Self {
            prev_hits: Vec::new(),
            curr_hits: Vec::new(),
            shell_rects: Vec::new(),
            clip_stack: Vec::new(),
            switch_anim: std::collections::HashMap::new(),
            frame_no: 0,
            segmented_anim: std::collections::HashMap::new(),
            liquid_px_anim: std::collections::HashMap::new(),
            btn_anim: std::collections::HashMap::new(),
            copy_ok_until: std::collections::HashMap::new(),
            animations_override: None,
            hovered_id: None,
            pressed_id: None,
            focused_input: None,
            prev_focused_input: None,
            hover_start_ms: 0,
            last_hovered_id: None,
        }
    }

    pub fn animations_enabled(&self) -> bool {
        self.animations_override.unwrap_or_else(os_animations_enabled)
    }

    pub fn begin(&mut self, input: &UiInput) {
        self.frame_no = self.frame_no.wrapping_add(1);
        self.curr_hits.clear();
        self.shell_rects.clear();
        self.clip_stack.clear();
        self.prev_focused_input = self.focused_input.clone();

        self.hovered_id = if input.left_down && self.pressed_id.is_some() {
            // Keep hover frozen on the pressed control while the button is
            // held: conditional buttons (card pin/x) must not lose their
            // hover mid-click when a re-render shifts layout under them.
            self.pressed_id.clone()
        } else if input.mouse_inside {
            self.prev_hits
                .iter()
                .rev()
                .find(|h| h.rect.contains(input.mouse_x, input.mouse_y))
                .map(|h| h.id.clone())
        } else {
            None
        };

        if self.hovered_id != self.last_hovered_id {
            self.last_hovered_id = self.hovered_id.clone();
            self.hover_start_ms = input.now_ms;
        }

        if input.left_pressed {
            self.pressed_id = self.hovered_id.clone();
            // Clear focused text input when clicking outside any text input; text input will re-claim focus if clicked.
            let clicked_is_input = self
                .hovered_id
                .as_deref()
                .map(|id| id.starts_with("input:"))
                .unwrap_or(false);
            if !clicked_is_input {
                self.focused_input = None;
            }
        }
    }

    pub fn end(&mut self, input: &UiInput) {
        if input.left_released {
            self.pressed_id = None;
        }
        std::mem::swap(&mut self.prev_hits, &mut self.curr_hits);
    }

    pub fn focus_changed(&self) -> (bool, bool) {
        let was = self.prev_focused_input.is_some();
        let now = self.focused_input.is_some();
        (was, now)
    }

    pub fn add_shell_rect(&mut self, r: Rect) {
        if r.w > 0.0 && r.h > 0.0 {
            self.shell_rects.push(r);
        }
    }

    pub fn shell_rects(&self) -> &[Rect] {
        &self.shell_rects
    }

    pub fn push_clip(&mut self, r: Rect) {
        let clipped = if let Some(parent) = self.clip_stack.last() {
            parent.intersect(r)
        } else {
            r
        };
        self.clip_stack.push(clipped);
    }

    pub fn pop_clip(&mut self) {
        self.clip_stack.pop();
    }

    pub fn get_switch_pos(&mut self, id: &str, checked: bool) -> f32 {
        let target = if checked { 1.0f32 } else { 0.0f32 };
        let now = self.frame_no;
        if !self.animations_enabled() {
            self.switch_anim.insert(id.to_string(), (target, now));
            return target;
        }
        let entry = self.switch_anim.entry(id.to_string()).or_insert((target, now));
        if now.wrapping_sub(entry.1) > 1 {
            entry.0 = target;
        }
        entry.1 = now;
        entry.0 += (target - entry.0) * 0.28;
        if (entry.0 - target).abs() < 0.004 {
            entry.0 = target;
        }
        entry.0
    }

    pub fn any_switch_animating(&self) -> bool {
        self.switch_anim
            .values()
            .any(|&(p, seen)| seen == self.frame_no && p > 0.005 && p < 0.995)
    }

    /// Advances a liquid index-space sliding pill (used by `draw_segmented`, sub-tabs, and tutorial dots).
    /// Snaps immediately on first appearance or when OS animations are disabled; smoothly retargets on rapid clicks.
    /// Returns `(current_pos, signed_stretch_ratio)` where `signed_stretch_ratio` is in `-0.28..=0.28`.
    pub fn step_segmented(&mut self, id: &str, target: f32, dt: f32) -> (f32, f32) {
        let anim_on = self.animations_enabled();
        let now = self.frame_no;
        let entry = self
            .segmented_anim
            .entry(id.to_string())
            .or_insert(LiquidSlide {
                pos: target,
                vel: 0.0,
                target,
                seen: now,
            });
        let reopened = now.wrapping_sub(entry.seen) > 1;
        entry.seen = now;
        entry.target = target;
        if !anim_on || reopened {
            entry.pos = target;
            entry.vel = 0.0;
            return (target, 0.0);
        }
        (entry.pos, entry.vel) = spring_to(entry.pos, entry.vel, target, dt.clamp(0.001, 0.05));
        if (target - entry.pos).abs() < 0.005 && entry.vel.abs() < 0.12 {
            entry.pos = target;
            entry.vel = 0.0;
        }
        let stretch = (entry.vel / 28.0).clamp(-0.28, 0.28);
        (entry.pos, stretch)
    }

    /// Directly seeds a segmented pill state (used by motion-frame previews and tests).
    pub fn seed_segmented_state(&mut self, id: &str, pos: f32, vel: f32, target: f32) {
        let seen = self.frame_no;
        self.segmented_anim.insert(
            id.to_string(),
            LiquidSlide { pos, vel, target, seen },
        );
    }

    /// Advances a liquid pixel-space indicator (used by notch top bar and island bottom dock).
    /// Snaps on first open, huge layout jump (>260px), or when OS animations are disabled.
    /// Returns `(current_x, signed_stretch_px)`.
    pub fn step_liquid_px(&mut self, id: &str, target_px: f32, dt: f32) -> (f32, f32) {
        let anim_on = self.animations_enabled();
        let now = self.frame_no;
        let entry = self
            .liquid_px_anim
            .entry(id.to_string())
            .or_insert(LiquidSlide {
                pos: target_px,
                vel: 0.0,
                target: target_px,
                seen: now,
            });
        let reopened = now.wrapping_sub(entry.seen) > 1;
        entry.seen = now;
        entry.target = target_px;
        if !anim_on || reopened || (target_px - entry.pos).abs() > 260.0 {
            entry.pos = target_px;
            entry.vel = 0.0;
            return (target_px, 0.0);
        }
        (entry.pos, entry.vel) = spring_to(entry.pos, entry.vel, target_px, dt.clamp(0.001, 0.05));
        if (target_px - entry.pos).abs() < 0.25 && entry.vel.abs() < 6.0 {
            entry.pos = target_px;
            entry.vel = 0.0;
        }
        let stretch_px = (entry.vel / 140.0).clamp(-7.5, 7.5);
        (entry.pos, stretch_px)
    }

    /// Advances smooth hover (`0..1`) and press (`0..1`, maps to `0.97` scale) micro-motion for a button.
    pub fn step_btn_motion(&mut self, id: &str, hovered: bool, down: bool, dt: f32) -> (f32, f32) {
        let ht = if hovered { 1.0f32 } else { 0.0f32 };
        let pt = if down { 1.0f32 } else { 0.0f32 };
        let anim_on = self.animations_enabled();
        let now = self.frame_no;
        let entry = self
            .btn_anim
            .entry(id.to_string())
            .or_insert(BtnMotion { hover: ht, press: pt, seen: now });
        let reopened = now.wrapping_sub(entry.seen) > 1;
        entry.seen = now;
        if !anim_on || reopened {
            entry.hover = ht;
            entry.press = pt;
            return (ht, pt);
        }
        let dt = dt.clamp(0.001, 0.05);
        let kh = (1.0 - (-18.0 * dt).exp()).clamp(0.08, 1.0);
        let kp = (1.0 - (-26.0 * dt).exp()).clamp(0.12, 1.0);
        entry.hover += (ht - entry.hover) * kh;
        entry.press += (pt - entry.press) * kp;
        if (ht - entry.hover).abs() < 0.005 {
            entry.hover = ht;
        }
        if (pt - entry.press).abs() < 0.005 {
            entry.press = pt;
        }
        (entry.hover, entry.press)
    }

    pub fn mark_copied(&mut self, id: &str, now_ms: u64) {
        self.copy_ok_until
            .insert(id.to_string(), now_ms.saturating_add(1_200));
    }

    pub fn is_copied(&self, id: &str, now_ms: u64) -> bool {
        self.copy_ok_until
            .get(id)
            .map(|&until| now_ms < until)
            .unwrap_or(false)
    }

    /// Returns `true` only while any switch, liquid segmented pill, indicator, button hover/press,
    /// or copy-check badge is actively transitioning. Returns `false` when completely idle.
    pub fn any_widget_animating(&self, now_ms: u64) -> bool {
        self.any_switch_animating()
            || self
                .segmented_anim
                .values()
                .any(|s| s.seen == self.frame_no && (s.pos != s.target || s.vel != 0.0))
            || self
                .liquid_px_anim
                .values()
                .any(|s| s.seen == self.frame_no && (s.pos != s.target || s.vel != 0.0))
            || self.btn_anim.values().any(|b| {
                b.seen == self.frame_no
                    && ((b.hover > 0.004 && b.hover < 0.996) || (b.press > 0.004 && b.press < 0.996))
            })
            || self.copy_ok_until.values().any(|&until| now_ms < until)
    }

    /// Returns `true` when the cursor is hovering a tooltipped widget whose tooltip delay hasn't elapsed yet.
    pub fn has_pending_tooltip(&self, now_ms: u64) -> bool {
        let Some(id) = self.hovered_id.as_deref() else {
            return false;
        };
        let has_tip = self
            .prev_hits
            .iter()
            .rev()
            .find(|h| h.id == id)
            .map(|h| h.tooltip.is_some())
            .unwrap_or(false);
        has_tip && now_ms.saturating_sub(self.hover_start_ms) < 490
    }

    pub fn register(
        &mut self,
        id: impl Into<String>,
        rect: Rect,
        cursor: CursorKind,
        tooltip: Option<String>,
        input: &UiInput,
    ) -> HitResult {
        let id = id.into();
        let eff_rect = if let Some(c) = self.clip_stack.last() {
            rect.intersect(*c)
        } else {
            rect
        };
        if eff_rect.w <= 0.5 || eff_rect.h <= 0.5 {
            return HitResult::default();
        }
        let hovered = self.hovered_id.as_deref() == Some(id.as_str())
            || (self.hovered_id.is_none()
                && input.mouse_inside
                && eff_rect.contains(input.mouse_x, input.mouse_y));
        let down = self.pressed_id.as_deref() == Some(id.as_str()) && input.left_down;
        let pressed = hovered && input.left_pressed;
        let clicked = hovered && input.left_released && self.pressed_id.as_deref() == Some(id.as_str());
        let right_clicked = hovered && input.right_pressed;

        self.curr_hits.push(HitEntry {
            id,
            rect: eff_rect,
            cursor,
            tooltip,
        });

        HitResult {
            hovered,
            clicked,
            right_clicked,
            pressed,
            down,
        }
    }

    pub fn active_cursor(&self) -> CursorKind {
        if let Some(id) = self.hovered_id.as_deref() {
            if let Some(h) = self.prev_hits.iter().rev().find(|h| h.id == id) {
                return h.cursor;
            }
        }
        CursorKind::Arrow
    }

    pub fn active_tooltip(&self, now_ms: u64) -> Option<(String, Rect)> {
        if now_ms.saturating_sub(self.hover_start_ms) < 480 {
            return None;
        }
        let id = self.hovered_id.as_deref()?;
        let entry = self.prev_hits.iter().rev().find(|h| h.id == id)?;
        entry.tooltip.clone().map(|t| (t, entry.rect))
    }
}

#[derive(Debug, Clone, Default)]
pub struct TextInputState {
    pub text: String,
    pub cursor: usize,
    pub sel_anchor: Option<usize>,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub multiline: bool,
    pub top_align: bool,
    pub enter_inserts_newline: bool,
    pub max_chars: Option<usize>,
    pub rich_paste: bool,
    pub focused: bool,
    undo_stack: Vec<(String, usize)>,
    redo_stack: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct TextInputAction {
    pub changed: bool,
    pub submitted: bool,
    pub escaped: bool,
    pub pasted_attachments: Vec<clipboard::PastedAttachment>,
}

#[derive(Debug, Clone, Copy)]
pub struct TextInputStyle {
    pub bg: Color,
    pub hover_bg: Color,
    pub focus_bg: Color,
    pub border: Color,
    pub focus_border: Color,
    pub radius: f32,
    pub pad_left: f32,
    pub pad_right: f32,
}

impl Default for TextInputStyle {
    fn default() -> Self {
        Self {
            bg: Color::white(0.048),
            hover_bg: Color::white(0.065),
            focus_bg: Color::white(0.085),
            border: Color::white(0.10),
            focus_border: Color::white(0.24),
            radius: 9.0,
            pad_left: 10.0,
            pad_right: 10.0,
        }
    }
}

impl TextInputStyle {
    pub fn capsule(height: f32) -> Self {
        Self {
            bg: Color::white(0.045),
            hover_bg: Color::white(0.068),
            focus_bg: Color::white(0.082),
            border: Color::white(0.10),
            focus_border: Color::white(0.24),
            radius: height * 0.5,
            pad_left: 14.0,
            pad_right: 14.0,
        }
    }

    pub fn borderless() -> Self {
        Self {
            bg: Color::white(0.0),
            hover_bg: Color::white(0.0),
            focus_bg: Color::white(0.0),
            border: Color::white(0.0),
            focus_border: Color::white(0.0),
            radius: 0.0,
            pad_left: 0.0,
            pad_right: 4.0,
        }
    }
}

impl TextInputState {
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        if let Some(limit) = self.max_chars {
            if self.text.chars().count() > limit {
                self.text = self.text.chars().take(limit).collect();
            }
        }
        self.cursor = self.text.len();
        self.sel_anchor = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.sel_anchor = None;
        self.scroll_x = 0.0;
        self.scroll_y = 0.0;
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn push_undo_snapshot(&mut self) {
        let cur = self.cursor.min(self.text.len());
        if self
            .undo_stack
            .last()
            .is_some_and(|(t, _)| t == &self.text)
        {
            return;
        }
        self.undo_stack.push((self.text.clone(), cur));
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some((prev_text, prev_cursor)) = self.undo_stack.pop() else {
            return false;
        };
        let cur_cursor = self.cursor.min(self.text.len());
        self.redo_stack.push((self.text.clone(), cur_cursor));
        self.text = prev_text;
        self.cursor = prev_cursor.min(self.text.len());
        self.sel_anchor = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((next_text, next_cursor)) = self.redo_stack.pop() else {
            return false;
        };
        let cur_cursor = self.cursor.min(self.text.len());
        self.undo_stack.push((self.text.clone(), cur_cursor));
        self.text = next_text;
        self.cursor = next_cursor.min(self.text.len());
        self.sel_anchor = None;
        true
    }

    pub fn insert_text_respecting_limit(&mut self, incoming: &str) -> bool {
        let has_sel = self.selected_range().is_some();
        let allowed = match self.max_chars {
            Some(limit) => {
                let after_del_count = if let Some((a, b)) = self.selected_range() {
                    self.text.chars().count().saturating_sub(self.text[a..b].chars().count())
                } else {
                    self.text.chars().count()
                };
                limit.saturating_sub(after_del_count)
            }
            None => usize::MAX,
        };
        if allowed == 0 && !has_sel {
            return false;
        }
        let clipped: String = if allowed == usize::MAX {
            incoming.to_string()
        } else {
            incoming.chars().take(allowed).collect()
        };
        if clipped.is_empty() && !has_sel {
            return false;
        }
        self.push_undo_snapshot();
        self.delete_selection();
        if !clipped.is_empty() {
            let c = self.cursor.min(self.text.len());
            self.text.insert_str(c, &clipped);
            self.cursor = c + clipped.len();
        }
        true
    }

    pub fn measure_composer_height(
        &self,
        d2d: &mut D2dEngine,
        total_w: f32,
        pad_left: f32,
        pad_right: f32,
        style: &TextStyle,
        min_h: f32,
        max_h: f32,
    ) -> f32 {
        if !self.multiline || self.text.is_empty() {
            return min_h;
        }
        let inner_w = (total_w - pad_left - pad_right).max(40.0);
        let mut wrap_style = style.clone();
        wrap_style.nowrap = false;
        wrap_style.valign = crate::ui::d2d::TextVAlign::Top;
        if wrap_style.line_height.is_none() {
            wrap_style.line_height = Some(16.5);
        }
        let measured_str = if self.text.ends_with('\n') {
            format!("{} ", self.text)
        } else {
            self.text.clone()
        };
        let (_, th) = d2d.measure_text(&measured_str, inner_w, &wrap_style);
        (th + 14.0).clamp(min_h, max_h)
    }

    fn selected_range(&self) -> Option<(usize, usize)> {
        let a = self.sel_anchor?;
        let c = self.cursor.min(self.text.len());
        let a = a.min(self.text.len());
        if a == c {
            None
        } else if a < c {
            Some((a, c))
        } else {
            Some((c, a))
        }
    }

    fn delete_selection(&mut self) -> bool {
        if let Some((start, end)) = self.selected_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.sel_anchor = None;
            true
        } else {
            false
        }
    }

    fn prev_char_boundary(&self, pos: usize) -> usize {
        let mut p = pos.min(self.text.len());
        if p == 0 {
            return 0;
        }
        p -= 1;
        while p > 0 && !self.text.is_char_boundary(p) {
            p -= 1;
        }
        p
    }

    fn next_char_boundary(&self, pos: usize) -> usize {
        let mut p = pos.min(self.text.len());
        if p >= self.text.len() {
            return self.text.len();
        }
        p += 1;
        while p < self.text.len() && !self.text.is_char_boundary(p) {
            p += 1;
        }
        p
    }

    pub fn draw(
        &mut self,
        d2d: &mut D2dEngine,
        hits: &mut HitRegistry,
        id: &str,
        rect: Rect,
        placeholder: &str,
        masked: bool,
        style_opt: Option<TextStyle>,
        input: &UiInput,
    ) -> TextInputAction {
        let mut box_style = TextInputStyle::default();
        box_style.radius = (rect.h * 0.34).min(12.0);
        self.draw_styled(d2d, hits, id, rect, placeholder, masked, style_opt, &box_style, input)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled(
        &mut self,
        d2d: &mut D2dEngine,
        hits: &mut HitRegistry,
        id: &str,
        rect: Rect,
        placeholder: &str,
        masked: bool,
        style_opt: Option<TextStyle>,
        box_style: &TextInputStyle,
        input: &UiInput,
    ) -> TextInputAction {
        let full_id = if id.starts_with("input:") {
            id.to_string()
        } else {
            format!("input:{}", id)
        };
        let hit = hits.register(full_id.clone(), rect, CursorKind::Text, None, input);

        if hit.pressed {
            hits.focused_input = Some(full_id.clone());
        }
        self.focused = hits.focused_input.as_deref() == Some(full_id.as_str());

        let base_style = style_opt.unwrap_or_else(|| {
            TextStyle::default()
                .size(11.5)
                .color(Color::white(0.92))
                .vcenter()
                .nowrap()
        });
        let is_centered = base_style.align == TextAlign::Center;
        let is_multiline = self.multiline && !masked && !is_centered;

        let inner = if is_multiline {
            Rect::new(
                rect.x + box_style.pad_left,
                rect.y + 6.0,
                (rect.w - box_style.pad_left - box_style.pad_right).max(8.0),
                (rect.h - 12.0).max(16.0),
            )
        } else {
            Rect::new(
                rect.x + box_style.pad_left,
                rect.y,
                (rect.w - box_style.pad_left - box_style.pad_right).max(4.0),
                rect.h,
            )
        };
        let layout_w = if is_centered || is_multiline { inner.w } else { 4096.0 };

        let mut wrap_style = base_style.clone();
        if is_multiline {
            wrap_style.nowrap = false;
            wrap_style.valign = crate::ui::d2d::TextVAlign::Top;
            if wrap_style.line_height.is_none() {
                wrap_style.line_height = Some(16.5);
            }
        }

        let display_str: String = if masked && !self.text.is_empty() {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };

        let pre_top_pad = if is_multiline && !self.top_align {
            let probe = if display_str.ends_with('\n') {
                format!("{} ", display_str)
            } else {
                display_str.clone()
            };
            let (_, ch) = if probe.is_empty() {
                (0.0, 0.0)
            } else {
                d2d.measure_text(&probe, inner.w, &wrap_style)
            };
            if !display_str.contains('\n') && ch > 0.0 && ch <= inner.h - 2.0 {
                ((inner.h - ch) * 0.5).max(0.0)
            } else {
                0.0
            }
        } else {
            0.0
        };

        if hit.pressed && !self.text.is_empty() && !masked {
            let idx = if is_multiline {
                let local_x = (input.mouse_x - inner.x).max(0.0);
                let local_y = (input.mouse_y - inner.y + self.scroll_y - pre_top_pad).max(0.0);
                d2d.hit_test_point(&display_str, inner.w, &wrap_style, local_x, local_y)
            } else {
                let local_x = (input.mouse_x - inner.x + self.scroll_x).max(0.0);
                d2d.hit_test_point(&display_str, layout_w, &base_style, local_x, rect.h * 0.5)
            };
            if input.keys.iter().any(|k| k.shift) {
                if self.sel_anchor.is_none() {
                    self.sel_anchor = Some(self.cursor);
                }
            } else {
                self.sel_anchor = None;
            }
            self.cursor = idx.min(self.text.len());
        } else if hit.pressed && masked {
            self.cursor = self.text.len();
            self.sel_anchor = None;
        }

        let mut act = TextInputAction::default();

        if self.focused {
            for k in &input.keys {
                match k.vk {
                    VK_RETURN => {
                        if is_multiline && (self.enter_inserts_newline || k.shift || k.alt) {
                            if self.enter_inserts_newline && k.ctrl {
                                act.submitted = true;
                            } else if self.insert_text_respecting_limit("\n") {
                                act.changed = true;
                            }
                        } else {
                            act.submitted = true;
                        }
                    }
                    VK_ESCAPE => {
                        act.escaped = true;
                        hits.focused_input = None;
                        self.focused = false;
                    }
                    VK_BACK => {
                        if self.selected_range().is_some() || self.cursor > 0 {
                            self.push_undo_snapshot();
                            if !self.delete_selection() && self.cursor > 0 {
                                let prev = self.prev_char_boundary(self.cursor);
                                self.text.replace_range(prev..self.cursor, "");
                                self.cursor = prev;
                            }
                            act.changed = true;
                        }
                    }
                    VK_DELETE => {
                        if self.selected_range().is_some() || self.cursor < self.text.len() {
                            self.push_undo_snapshot();
                            if !self.delete_selection() && self.cursor < self.text.len() {
                                let next = self.next_char_boundary(self.cursor);
                                self.text.replace_range(self.cursor..next, "");
                            }
                            act.changed = true;
                        }
                    }
                    VK_LEFT => {
                        let next_c = if k.ctrl {
                            let trimmed = self.text[..self.cursor].trim_end();
                            trimmed
                                .rfind(|c: char| c.is_whitespace())
                                .map(|i| i + 1)
                                .unwrap_or(0)
                        } else {
                            self.prev_char_boundary(self.cursor)
                        };
                        if k.shift {
                            if self.sel_anchor.is_none() {
                                self.sel_anchor = Some(self.cursor);
                            }
                        } else {
                            self.sel_anchor = None;
                        }
                        self.cursor = next_c;
                    }
                    VK_RIGHT => {
                        let next_c = if k.ctrl {
                            let rem = &self.text[self.cursor..];
                            let skip_ws = rem.len() - rem.trim_start().len();
                            let after_ws = &rem[skip_ws..];
                            let word_len = after_ws
                                .find(|c: char| c.is_whitespace())
                                .unwrap_or(after_ws.len());
                            self.cursor + skip_ws + word_len
                        } else {
                            self.next_char_boundary(self.cursor)
                        };
                        if k.shift {
                            if self.sel_anchor.is_none() {
                                self.sel_anchor = Some(self.cursor);
                            }
                        } else {
                            self.sel_anchor = None;
                        }
                        self.cursor = next_c;
                    }
                    VK_UP if is_multiline => {
                        let (cx, cy, lh) = d2d.caret_metrics(&self.text, inner.w, &wrap_style, self.cursor);
                        let next_c = if cy <= lh * 0.5 {
                            0
                        } else {
                            d2d.hit_test_point(
                                &self.text,
                                inner.w,
                                &wrap_style,
                                cx,
                                (cy - lh * 0.55).max(0.0),
                            )
                        };
                        if k.shift {
                            if self.sel_anchor.is_none() {
                                self.sel_anchor = Some(self.cursor);
                            }
                        } else {
                            self.sel_anchor = None;
                        }
                        self.cursor = next_c.min(self.text.len());
                    }
                    VK_DOWN if is_multiline => {
                        let (cx, cy, lh) = d2d.caret_metrics(&self.text, inner.w, &wrap_style, self.cursor);
                        let next_c = d2d.hit_test_point(
                            &self.text,
                            inner.w,
                            &wrap_style,
                            cx,
                            cy + lh * 1.45,
                        );
                        if k.shift {
                            if self.sel_anchor.is_none() {
                                self.sel_anchor = Some(self.cursor);
                            }
                        } else {
                            self.sel_anchor = None;
                        }
                        self.cursor = next_c.min(self.text.len());
                    }
                    VK_HOME => {
                        if k.shift {
                            if self.sel_anchor.is_none() {
                                self.sel_anchor = Some(self.cursor);
                            }
                        } else {
                            self.sel_anchor = None;
                        }
                        if is_multiline && !k.ctrl {
                            let c = self.cursor.min(self.text.len());
                            self.cursor = self.text[..c].rfind('\n').map(|i| i + 1).unwrap_or(0);
                        } else {
                            self.cursor = 0;
                        }
                    }
                    VK_END => {
                        if k.shift {
                            if self.sel_anchor.is_none() {
                                self.sel_anchor = Some(self.cursor);
                            }
                        } else {
                            self.sel_anchor = None;
                        }
                        if is_multiline && !k.ctrl {
                            let c = self.cursor.min(self.text.len());
                            self.cursor = self.text[c..]
                                .find('\n')
                                .map(|i| c + i)
                                .unwrap_or(self.text.len());
                        } else {
                            self.cursor = self.text.len();
                        }
                    }
                    0x41 if k.ctrl => {
                        // Ctrl+A
                        self.sel_anchor = Some(0);
                        self.cursor = self.text.len();
                    }
                    0x43 if k.ctrl => {
                        // Ctrl+C
                        if let Some((a, b)) = self.selected_range() {
                            if !masked {
                                let _ = clipboard::copy_text(&self.text[a..b]);
                            }
                        }
                    }
                    0x58 if k.ctrl => {
                        // Ctrl+X
                        if let Some((a, b)) = self.selected_range() {
                            self.push_undo_snapshot();
                            if !masked {
                                let _ = clipboard::copy_text(&self.text[a..b]);
                            }
                            self.delete_selection();
                            act.changed = true;
                        }
                    }
                    0x56 if k.ctrl => {
                        // Ctrl+V
                        if self.rich_paste {
                            if let Some(atts) = clipboard::read_clipboard_attachments() {
                                if !atts.is_empty() {
                                    act.pasted_attachments = atts;
                                    continue;
                                }
                            }
                        }
                        if let Some(clip) = clipboard::read_clipboard_text() {
                            let inserted = if is_multiline {
                                clip.replace("\r\n", "\n").replace('\r', "\n")
                            } else {
                                clip.replace(['\r', '\n'], " ")
                            };
                            if !inserted.is_empty() && self.insert_text_respecting_limit(&inserted) {
                                act.changed = true;
                            }
                        }
                    }
                    0x5A if k.ctrl && k.shift => {
                        // Ctrl+Shift+Z -> Redo
                        if self.redo() {
                            act.changed = true;
                        }
                    }
                    0x59 if k.ctrl => {
                        // Ctrl+Y -> Redo
                        if self.redo() {
                            act.changed = true;
                        }
                    }
                    0x5A if k.ctrl && !k.shift => {
                        // Ctrl+Z -> Undo
                        if self.undo() {
                            act.changed = true;
                        }
                    }
                    _ => {}
                }
            }

            for &ch in &input.chars {
                if !ch.is_control() {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    if self.insert_text_respecting_limit(s) {
                        act.changed = true;
                    }
                }
            }
        }

        // Visual shell: subtle recessed dark pill or borderless input
        let bg = if self.focused {
            box_style.focus_bg
        } else if hit.hovered {
            box_style.hover_bg
        } else {
            box_style.bg
        };
        let border = if self.focused {
            box_style.focus_border
        } else {
            box_style.border
        };
        if bg.a > 0.001 {
            d2d.fill_rounded_rect(rect, box_style.radius, bg);
        }
        if border.a > 0.001 {
            d2d.stroke_rounded_rect(rect, box_style.radius, 1.0, border);
        }

        let updated_display: String = if masked && !self.text.is_empty() {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };

        if is_multiline {
            self.scroll_x = 0.0;
            let probe = if updated_display.ends_with('\n') {
                format!("{} ", updated_display)
            } else {
                updated_display.clone()
            };
            let (_, content_h) = if probe.is_empty() {
                (0.0, 0.0)
            } else {
                d2d.measure_text(&probe, inner.w, &wrap_style)
            };
            let top_pad = if !self.top_align && !updated_display.contains('\n') && content_h > 0.0 && content_h <= inner.h - 2.0 {
                ((inner.h - content_h) * 0.5).max(0.0)
            } else {
                0.0
            };
            let max_scroll_y = (content_h - inner.h).max(0.0);
            if rect.contains(input.mouse_x, input.mouse_y) && input.wheel_y.abs() > 0.01 {
                self.scroll_y = (self.scroll_y - input.wheel_y * 24.0).clamp(0.0, max_scroll_y);
            }
            let c_byte = self.cursor.min(updated_display.len());
            let (cx_rel, cy_rel, lh) =
                d2d.caret_metrics(&updated_display, inner.w, &wrap_style, c_byte);
            if act.changed || !input.keys.is_empty() {
                if cy_rel + lh - self.scroll_y > inner.h {
                    self.scroll_y = cy_rel + lh - inner.h;
                } else if cy_rel - self.scroll_y < 0.0 {
                    self.scroll_y = cy_rel.max(0.0);
                }
            }
            self.scroll_y = self.scroll_y.clamp(0.0, max_scroll_y);

            d2d.push_clip_rect(inner);
            if updated_display.is_empty() {
                let mut ph_style = wrap_style.clone().color(Color::white(0.32));
                if self.top_align {
                    ph_style.valign = crate::ui::d2d::TextVAlign::Top;
                    ph_style.nowrap = false;
                    ph_style.ellipsis = false;
                } else {
                    ph_style.valign = crate::ui::d2d::TextVAlign::Center;
                    ph_style.nowrap = true;
                    ph_style.ellipsis = true;
                }
                d2d.draw_text(placeholder, inner, &ph_style);
            } else {
                if let Some((sa, sb)) = self.selected_range() {
                    let (x0, y0, lh0) = d2d.caret_metrics(&updated_display, inner.w, &wrap_style, sa);
                    let (x1, y1, _) = d2d.caret_metrics(&updated_display, inner.w, &wrap_style, sb);
                    let sel_col = Color::rgba(56, 189, 248, 0.30);
                    if (y1 - y0).abs() < 2.0 {
                        let sx = inner.x + x0.min(x1);
                        let sw = (x1 - x0).abs().max(2.0);
                        d2d.fill_rounded_rect(
                            Rect::new(sx, inner.y + top_pad + y0 - self.scroll_y, sw, lh0),
                            3.0,
                            sel_col,
                        );
                    } else {
                        let (sx_top, y_top, sx_bot, y_bot) = if y0 <= y1 {
                            (x0, y0, x1, y1)
                        } else {
                            (x1, y1, x0, y0)
                        };
                        d2d.fill_rounded_rect(
                            Rect::new(
                                inner.x + sx_top,
                                inner.y + top_pad + y_top - self.scroll_y,
                                (inner.w - sx_top).max(4.0),
                                lh0,
                            ),
                            3.0,
                            sel_col,
                        );
                        let mid_h = (y_bot - (y_top + lh0)).max(0.0);
                        if mid_h > 1.0 {
                            d2d.fill_rect(
                                Rect::new(
                                    inner.x,
                                    inner.y + top_pad + y_top + lh0 - self.scroll_y,
                                    inner.w,
                                    mid_h,
                                ),
                                sel_col,
                            );
                        }
                        d2d.fill_rounded_rect(
                            Rect::new(
                                inner.x,
                                inner.y + top_pad + y_bot - self.scroll_y,
                                sx_bot.max(4.0),
                                lh0,
                            ),
                            3.0,
                            sel_col,
                        );
                    }
                }
                let draw_rect = Rect::new(
                    inner.x,
                    inner.y + top_pad - self.scroll_y,
                    inner.w,
                    (content_h + 24.0).max(inner.h),
                );
                d2d.draw_text(&updated_display, draw_rect, &wrap_style);
            }

            if self.focused && (input.now_ms / 520) % 2 == 0 {
                let caret_x = (inner.x + cx_rel).min(inner.right() - 1.5);
                let (caret_y, caret_h) = if updated_display.is_empty() {
                    let h = (base_style.size * 1.3).min(inner.h - 2.0).max(12.0);
                    if self.top_align {
                        (inner.y + 1.0, h)
                    } else {
                        (inner.center_y() - h * 0.5, h)
                    }
                } else {
                    let h = lh.min(inner.h).max(12.0);
                    (inner.y + top_pad + cy_rel - self.scroll_y + 1.0, (h - 2.0).max(10.0))
                };
                d2d.draw_line(
                    caret_x,
                    caret_y,
                    caret_x,
                    caret_y + caret_h,
                    1.3,
                    Color::white(0.92),
                );
            }
            d2d.pop_clip_rect();
            return act;
        }

        let visual_cursor_byte = if masked {
            let char_idx = self.text[..self.cursor.min(self.text.len())].chars().count();
            char_idx * "•".len()
        } else {
            self.cursor.min(updated_display.len())
        };
        let cx_rel = if updated_display.is_empty() {
            if is_centered {
                inner.w * 0.5
            } else {
                0.0
            }
        } else {
            d2d.caret_x(&updated_display, layout_w, &base_style, visual_cursor_byte)
        };
        if is_centered {
            self.scroll_x = 0.0;
        } else {
            if cx_rel - self.scroll_x > inner.w - 4.0 {
                self.scroll_x = cx_rel - (inner.w - 4.0);
            } else if cx_rel - self.scroll_x < 0.0 {
                self.scroll_x = cx_rel.max(0.0);
            }
            let total_w = if updated_display.is_empty() {
                0.0
            } else {
                d2d.caret_x(&updated_display, layout_w, &base_style, updated_display.len())
            };
            let max_scroll = (total_w - (inner.w - 4.0)).max(0.0);
            self.scroll_x = self.scroll_x.clamp(0.0, max_scroll);
        }

        d2d.push_clip_rect(inner);
        if updated_display.is_empty() {
            let ph_style = base_style.clone().color(Color::white(0.32));
            d2d.draw_text(placeholder, inner, &ph_style);
        } else {
            if let Some((sa, sb)) = self.selected_range() {
                if !masked {
                    let x0 = d2d.caret_x(&updated_display, layout_w, &base_style, sa) - self.scroll_x;
                    let x1 = d2d.caret_x(&updated_display, layout_w, &base_style, sb) - self.scroll_x;
                    let sx = inner.x + x0.min(x1);
                    let sw = (x1 - x0).abs().max(2.0);
                    d2d.fill_rounded_rect(
                        Rect::new(sx, inner.y + 4.0, sw, inner.h - 8.0),
                        3.0,
                        Color::rgba(56, 189, 248, 0.30),
                    );
                }
            }
            let draw_rect = if is_centered {
                inner
            } else {
                Rect::new(
                    inner.x - self.scroll_x,
                    inner.y,
                    (inner.w + self.scroll_x + 400.0).max(400.0),
                    inner.h,
                )
            };
            d2d.draw_text(&updated_display, draw_rect, &base_style);
        }

        if self.focused && (input.now_ms / 520) % 2 == 0 {
            let caret_x = inner.x + cx_rel - self.scroll_x;
            let caret_h = (base_style.size * 1.3).min(inner.h - 6.0);
            let caret_y = inner.center_y() - caret_h * 0.5;
            d2d.draw_line(
                caret_x,
                caret_y,
                caret_x,
                caret_y + caret_h,
                1.3,
                Color::white(0.92),
            );
        }
        d2d.pop_clip_rect();

        act
    }
}

pub fn append_unique_attachments(
    dst: &mut Vec<clipboard::PastedAttachment>,
    incoming: Vec<clipboard::PastedAttachment>,
    max_count: usize,
) {
    for item in incoming {
        if dst.len() >= max_count {
            break;
        }
        let dup = dst
            .iter()
            .any(|existing| existing.path.eq_ignore_ascii_case(&item.path));
        if !dup {
            dst.push(item);
        }
    }
}

fn format_bytes_short(b: u64) -> String {
    if b < 1024 {
        format!("{} B", b)
    } else if b < 1024 * 1024 {
        format!("{:.1} KB", b as f64 / 1024.0)
    } else {
        format!("{:.1} MB", b as f64 / (1024.0 * 1024.0))
    }
}

fn attachment_chip_theme(att: &clipboard::PastedAttachment) -> (Color, String) {
    if att.kind == clipboard::AttachmentKind::Image {
        return (Color::rgb(167, 139, 250), "IMG".to_string());
    }
    let ext = std::path::Path::new(&att.name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => (Color::rgb(251, 146, 60), "PDF".to_string()),
        "doc" | "docx" => (Color::rgb(56, 189, 248), "DOC".to_string()),
        "xls" | "xlsx" | "csv" => (
            Color::rgb(52, 211, 153),
            if ext == "csv" { "CSV" } else { "XLS" }.to_string(),
        ),
        "ppt" | "pptx" => (Color::rgb(244, 114, 182), "PPT".to_string()),
        "" => (Color::rgb(56, 189, 248), "FILE".to_string()),
        other => {
            let tag: String = other.chars().take(4).collect::<String>().to_ascii_uppercase();
            (Color::rgb(56, 189, 248), tag)
        }
    }
}

fn truncate_filename_mid(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return name.to_string();
    }
    let keep_head = max_chars.saturating_sub(6).max(6);
    let head: String = chars[..keep_head].iter().collect();
    let tail: String = chars[chars.len() - 5..].iter().collect();
    format!("{}…{}", head, tail)
}

/// Draws harness-TUI-style colored filename attachment pills without showing image thumbnails.
pub fn draw_attachment_chips(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id_prefix: &str,
    rect: Rect,
    attachments: &mut Vec<clipboard::PastedAttachment>,
    input: &UiInput,
) {
    if attachments.is_empty() {
        return;
    }
    let mut cx = rect.x;
    let mut remove_idx: Option<usize> = None;
    let mut shown = 0usize;

    let badge_st = TextStyle::default().size(8.5).bold().center().vcenter();
    let name_st = TextStyle::default()
        .size(10.5)
        .medium()
        .color(Color::white(0.92))
        .vcenter()
        .nowrap();

    for (idx, att) in attachments.iter().enumerate() {
        let (accent, tag) = attachment_chip_theme(att);
        let short_name = truncate_filename_mid(&att.name, 20);
        let (tag_w, _) = d2d.measure_text(&tag, 48.0, &badge_st);
        let badge_w = (tag_w + 8.0).max(24.0);
        let (name_w, _) = d2d.measure_text(&short_name, 140.0, &name_st);
        let chip_w = (8.0 + badge_w + 5.0 + name_w.min(130.0) + 18.0).min(rect.w);

        if idx > 0 && cx + chip_w + 30.0 > rect.right() {
            let rem = attachments.len() - shown;
            let rem_lbl = format!("+{}", rem);
            let rem_r = Rect::new(cx, rect.y + 1.0, 26.0, rect.h - 2.0);
            d2d.fill_rounded_rect(rem_r, (rem_r.h * 0.5).min(9.0), Color::white(0.08));
            d2d.draw_text(
                &rem_lbl,
                rem_r,
                &TextStyle::default()
                    .size(9.5)
                    .semibold()
                    .color(Color::white(0.68))
                    .center()
                    .vcenter(),
            );
            break;
        }

        shown += 1;
        let chip_r = Rect::new(cx, rect.y, chip_w, rect.h);
        let tip = format!("{} ({})", att.path, format_bytes_short(att.size_bytes));
        let ch = hits.register(
            format!("{}_chip_{}", id_prefix, idx),
            chip_r,
            CursorKind::Arrow,
            Some(tip),
            input,
        );

        let bg = accent.with_alpha(if ch.hovered { 0.22 } else { 0.14 });
        let border = accent.with_alpha(if ch.hovered { 0.65 } else { 0.45 });
        let radius = (chip_r.h * 0.5).min(10.0);
        d2d.fill_rounded_rect(chip_r, radius, bg);
        d2d.stroke_rounded_rect(chip_r, radius, 1.0, border);

        let badge_r = Rect::new(chip_r.x + 5.0, chip_r.y + 3.0, badge_w, chip_r.h - 6.0);
        d2d.fill_rounded_rect(badge_r, (badge_r.h * 0.5).min(6.0), accent.with_alpha(0.28));
        d2d.draw_text(&tag, badge_r, &badge_st.clone().color(accent));

        let name_r = Rect::new(
            badge_r.right() + 5.0,
            chip_r.y,
            (chip_r.right() - 18.0 - (badge_r.right() + 5.0)).max(20.0),
            chip_r.h,
        );
        d2d.draw_text(&short_name, name_r, &name_st);

        let close_r = Rect::new(chip_r.right() - 17.0, chip_r.center_y() - 7.0, 14.0, 14.0);
        let xh = hits.register(
            format!("{}_rm_{}", id_prefix, idx),
            close_r,
            CursorKind::Pointer,
            Some("Remove attachment".to_string()),
            input,
        );
        if xh.hovered {
            d2d.fill_circle(close_r.center_x(), close_r.center_y(), 6.0, Color::white(0.16));
        }
        d2d.draw_icon(
            IconId::Close,
            Rect::new(close_r.center_x() - 3.5, close_r.center_y() - 3.5, 7.0, 7.0),
            Color::white(if xh.hovered { 0.96 } else { 0.65 }),
            1.6,
            1.0,
        );
        if xh.clicked {
            remove_idx = Some(idx);
        }

        cx += chip_w + 6.0;
    }

    if let Some(i) = remove_idx {
        if i < attachments.len() {
            attachments.remove(i);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScrollState {
    pub offset: f32,
    pub target: f32,
    pub content: f32,
    pub viewport: f32,
    pub last_scroll_ms: u64,
}

impl ScrollState {
    pub fn update_bounds(&mut self, viewport: f32, content: f32, input: &UiInput) {
        self.viewport = viewport.max(1.0);
        self.content = content.max(0.0);
        let max_off = (self.content - self.viewport).max(0.0);
        self.target = self.target.clamp(0.0, max_off);
        self.offset += (self.target - self.offset) * (1.0 - (-18.0 * input.dt).exp()).clamp(0.15, 1.0);
        self.offset = self.offset.clamp(0.0, max_off);
    }

    pub fn handle_wheel(&mut self, area: Rect, horizontal: bool, input: &UiInput) -> bool {
        if !input.mouse_inside || !area.contains(input.mouse_x, input.mouse_y) {
            return false;
        }
        let delta = if horizontal {
            if input.wheel_x.abs() > 0.01 {
                -input.wheel_x
            } else {
                input.wheel_y
            }
        } else {
            input.wheel_y
        };
        if delta.abs() < 0.01 {
            return false;
        }
        let max_off = (self.content - self.viewport).max(0.0);
        if max_off <= 0.5 {
            return false;
        }
        self.target = (self.target - delta * 34.0).clamp(0.0, max_off);
        self.last_scroll_ms = input.now_ms;
        true
    }

    pub fn scroll_to_end(&mut self) {
        let max_off = (self.content - self.viewport).max(0.0);
        self.target = max_off;
        self.offset = max_off;
    }

    pub fn draw_v_bar(&self, d2d: &mut D2dEngine, area: Rect, input: &UiInput) {
        if self.content <= self.viewport + 2.0 {
            return;
        }
        let active = area.contains(input.mouse_x, input.mouse_y)
            || input.now_ms.saturating_sub(self.last_scroll_ms) < 900;
        let alpha = if active { 0.24 } else { 0.09 };
        let max_off = (self.content - self.viewport).max(1.0);
        let ratio = (self.viewport / self.content).clamp(0.12, 1.0);
        let thumb_h = (area.h - 8.0) * ratio;
        let frac = (self.offset / max_off).clamp(0.0, 1.0);
        let thumb_y = area.y + 4.0 + (area.h - 8.0 - thumb_h) * frac;
        d2d.fill_rounded_rect(
            Rect::new(area.right() - 4.0, thumb_y, 2.5, thumb_h),
            1.5,
            Color::white(alpha),
        );
    }

    pub fn draw_h_bar(&self, d2d: &mut D2dEngine, area: Rect, input: &UiInput) {
        if self.content <= self.viewport + 2.0 {
            return;
        }
        let active = area.contains(input.mouse_x, input.mouse_y)
            || input.now_ms.saturating_sub(self.last_scroll_ms) < 900;
        let alpha = if active { 0.24 } else { 0.09 };
        let max_off = (self.content - self.viewport).max(1.0);
        let ratio = (self.viewport / self.content).clamp(0.12, 1.0);
        let thumb_w = (area.w - 8.0) * ratio;
        let frac = (self.offset / max_off).clamp(0.0, 1.0);
        let thumb_x = area.x + 4.0 + (area.w - 8.0 - thumb_w) * frac;
        d2d.fill_rounded_rect(
            Rect::new(thumb_x, area.bottom() - 4.0, thumb_w, 2.5),
            1.5,
            Color::white(alpha),
        );
    }
}

/// Draws DeskNotch's translucent frost card (`rounded-[24px]`).
pub fn draw_frost_card(d2d: &mut D2dEngine, rect: Rect, hovered: bool, border_tint: Option<Color>) {
    let fill = if hovered {
        Color::white(0.068)
    } else {
        Color::white(0.048)
    };
    let border = border_tint.unwrap_or_else(|| {
        if hovered {
            Color::white(0.13)
        } else {
            Color::white(0.085)
        }
    });
    d2d.fill_rounded_rect(rect, 24.0, fill);
    d2d.stroke_rounded_rect(rect, 24.0, 1.0, border);
}

/// Draws an Apple-style liquid monochrome switch visual (`30x18px`) with organic thumb stretch mid-transition.
pub fn draw_switch_visual(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    checked: bool,
    hovered: bool,
    disabled: bool,
) {
    let pos = hits.get_switch_pos(id, checked).clamp(0.0, 1.0);
    let alpha_mul = if disabled { 0.42 } else { 1.0 };
    let off_col = Color::white(if hovered && !disabled { 0.22 } else { 0.14 }).with_alpha(
        if hovered && !disabled { 0.22 } else { 0.14 } * alpha_mul,
    );
    let on_col = Color::white((if hovered && !disabled { 1.0 } else { 0.94 }) * alpha_mul);
    let track = off_col.lerp(on_col, pos);
    let r = rect.h * 0.5;
    d2d.fill_rounded_rect(rect, r, track);

    // Liquid droplet thumb stretch & slight vertical pinch during mid-transition
    let mid_wave = (pos * std::f32::consts::PI).sin();
    let knob_d = (rect.h - 4.0).max(8.0);
    let stretch = mid_wave * 4.8;
    let pinch = mid_wave * 1.1;
    let knob_w = (knob_d + stretch).min((rect.w - 4.0).max(knob_d));
    let knob_h = (knob_d - pinch).max(7.0);
    let travel = (rect.w - knob_w - 4.0).max(0.0);
    let knob_x = rect.x + 2.0 + pos * travel;
    let knob_y = rect.center_y() - knob_h * 0.5;
    let knob_r = Rect::new(knob_x, knob_y, knob_w, knob_h);

    let knob_off = Color::white(0.76 * alpha_mul);
    let knob_on = Color::rgba(12, 12, 14, 0.96 * alpha_mul);
    let knob_col = knob_off.lerp(knob_on, pos);
    d2d.fill_rounded_rect(knob_r, knob_h * 0.5, knob_col);
    if mid_wave > 0.08 {
        d2d.stroke_rounded_rect(
            knob_r,
            knob_h * 0.5,
            0.8,
            Color::white(0.24 * mid_wave * alpha_mul),
        );
    }
}

/// Draws an interactive monochrome pill switch (`30x18px`).
pub fn draw_switch(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    checked: bool,
    _accent: Color,
    input: &UiInput,
) -> bool {
    let h = hits.register(id, rect, CursorKind::Pointer, None, input);
    draw_switch_visual(d2d, hits, id, rect, checked, h.hovered, false);
    h.clicked
}

/// Draws a Tauri-style rounded-9 segmented pill group with liquid sliding & directional stretch.
/// Snaps immediately on first appearance and when Windows disables animations.
pub fn draw_segmented(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    prefix: &str,
    rect: Rect,
    options: &[(&str, &str)],
    active_id: &str,
    disabled_id: Option<&str>,
    input: &UiInput,
) -> Option<String> {
    if options.is_empty() {
        return None;
    }
    d2d.fill_rounded_rect(rect, 9.0, Color::white(0.07));
    let pad = 2.0;
    let inner_w = (rect.w - pad * 2.0).max(20.0);
    let cell_w = inner_w / options.len() as f32;
    let cell_h = (rect.h - pad * 2.0).max(16.0);

    let active_idx = options
        .iter()
        .position(|(id, _)| *id == active_id)
        .unwrap_or(0);
    let (slide_pos, signed_stretch) = hits.step_segmented(prefix, active_idx as f32, input.dt);

    // Register all cell hits first so hover pills render cleanly beneath the liquid active pill
    let mut cell_hits: Vec<HitResult> = Vec::with_capacity(options.len());
    let mut chosen = None;
    for (i, (id, _)) in options.iter().enumerate() {
        let cr = Rect::new(rect.x + pad + i as f32 * cell_w, rect.y + pad, cell_w, cell_h);
        let is_act = *id == active_id;
        let is_dis = disabled_id == Some(*id);
        let hit_id = format!("{}_{}", prefix, id);
        let h = hits.register(
            hit_id.clone(),
            cr,
            if is_dis { CursorKind::Arrow } else { CursorKind::Pointer },
            None,
            input,
        );
        let (hov_t, _) = hits.step_btn_motion(&hit_id, h.hovered && !is_dis && !is_act, false, input.dt);
        if hov_t > 0.01 {
            d2d.fill_rounded_rect(cr, 7.0, Color::white(0.06 * hov_t));
        }
        if h.clicked && !is_dis && !is_act {
            chosen = Some((*id).to_string());
        }
        cell_hits.push(h);
    }

    // Liquid gliding active pill with directional elongation and subtle vertical pinch mid-flight
    let mag = signed_stretch.abs();
    let extra_w = (mag * cell_w * 0.90).min(cell_w * 0.34);
    let pill_w = (cell_w + extra_w).min(inner_w);
    let pinch_h = (mag * 3.0).min(1.4);
    let pill_h = (cell_h - pinch_h).max(12.0);
    let base_cx = rect.x + pad + (slide_pos + 0.5) * cell_w;
    let lead_shift = signed_stretch * cell_w * 0.16;
    let min_x = rect.x + pad;
    let max_x = (rect.right() - pad - pill_w).max(min_x);
    let pill_x = (base_cx + lead_shift - pill_w * 0.5).clamp(min_x, max_x);
    let pill_y = rect.y + pad + (cell_h - pill_h) * 0.5;
    let pill_r = Rect::new(pill_x, pill_y, pill_w, pill_h);
    d2d.fill_rounded_rect(pill_r, 7.0, Color::white(0.165));
    if mag > 0.03 {
        d2d.stroke_rounded_rect(pill_r, 7.0, 0.85, Color::white((mag * 0.55).min(0.18)));
    }

    // Crisp text labels with smooth color transition following the sliding pill
    for (i, (id, lbl)) in options.iter().enumerate() {
        let cr = Rect::new(rect.x + pad + i as f32 * cell_w, rect.y + pad, cell_w, cell_h);
        let is_dis = disabled_id == Some(*id);
        let h = cell_hits[i];
        let act_w = (1.0 - (slide_pos - i as f32).abs()).clamp(0.0, 1.0);
        let base_col = if is_dis {
            Color::white(0.28)
        } else {
            let idle_col = if h.hovered {
                Color::white(0.84)
            } else {
                Color::white(0.58)
            };
            idle_col.lerp(Color::white(0.96), act_w)
        };
        d2d.draw_text(
            lbl,
            cr.inset(3.0, 0.0),
            &TextStyle::default()
                .size(10.5)
                .medium()
                .color(base_col)
                .center()
                .vcenter()
                .nowrap()
                .ellipsis(),
        );
    }
    chosen
}

/// Draws a pill button with smooth hover interpolation and subtle `0.97` press scale.
pub fn draw_pill_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    label: &str,
    active: bool,
    accent: Option<Color>,
    input: &UiInput,
) -> bool {
    let h = hits.register(id, rect, CursorKind::Pointer, None, input);
    let (hov, prs) = hits.step_btn_motion(id, h.hovered, h.down, input.dt);
    let draw_r = scale_rect_center(rect, 1.0 - 0.03 * prs);
    let bg = if active {
        let base = accent.unwrap_or(Color::white(0.16));
        base.with_alpha(0.18 + 0.08 * hov)
    } else {
        Color::white(0.05 + 0.05 * hov)
    };
    let border = if active {
        accent.unwrap_or(Color::white(0.28)).with_alpha(0.38 + 0.08 * hov)
    } else {
        Color::white(0.08 + 0.06 * hov)
    };
    let fg = if active {
        accent.unwrap_or(Color::white(0.95))
    } else {
        Color::white(0.68 + 0.22 * hov)
    };
    let r = (draw_r.h * 0.5).min(12.0);
    d2d.fill_rounded_rect(draw_r, r, bg);
    d2d.stroke_rounded_rect(draw_r, r, 1.0, border);
    d2d.draw_text(
        label,
        draw_r.inset(6.0, 0.0),
        &TextStyle::default()
            .size(11.0)
            .medium()
            .color(fg)
            .center()
            .vcenter()
            .nowrap()
            .ellipsis(),
    );
    h.clicked
}

/// Measures the exact width needed for a pill button with a leading icon and label.
pub fn measure_icon_pill_btn_width(
    d2d: &mut D2dEngine,
    label: &str,
    icon_size: f32,
    icon_gap: f32,
) -> f32 {
    let style = TextStyle::default().size(11.0).medium().nowrap();
    let (tw, _) = d2d.measure_text(label, 400.0, &style);
    let pad_l = 9.0;
    let pad_r = 11.0;
    (pad_l + icon_size + icon_gap + tw.ceil() + pad_r).ceil()
}

/// Draws a pill button with a leading icon to the left of the label, with smooth hover & `0.97` press scale.
#[allow(clippy::too_many_arguments)]
pub fn draw_icon_pill_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    icon: IconId,
    icon_size: f32,
    icon_gap: f32,
    label: &str,
    active: bool,
    accent: Option<Color>,
    input: &UiInput,
) -> bool {
    let h = hits.register(id, rect, CursorKind::Pointer, None, input);
    let (hov, prs) = hits.step_btn_motion(id, h.hovered, h.down, input.dt);
    let draw_r = scale_rect_center(rect, 1.0 - 0.03 * prs);
    let bg = if active {
        let base = accent.unwrap_or(Color::white(0.16));
        base.with_alpha(0.18 + 0.08 * hov)
    } else {
        Color::white(0.05 + 0.05 * hov)
    };
    let border = if active {
        accent.unwrap_or(Color::white(0.28)).with_alpha(0.38 + 0.08 * hov)
    } else {
        Color::white(0.08 + 0.06 * hov)
    };
    let fg = if active {
        accent.unwrap_or(Color::white(0.95))
    } else {
        Color::white(0.68 + 0.22 * hov)
    };
    let r = (draw_r.h * 0.5).min(12.0);
    d2d.fill_rounded_rect(draw_r, r, bg);
    d2d.stroke_rounded_rect(draw_r, r, 1.0, border);

    let pad_l = 9.0;
    let icon_rect = Rect::new(
        draw_r.x + pad_l,
        draw_r.y + (draw_r.h - icon_size) * 0.5,
        icon_size,
        icon_size,
    );
    d2d.draw_icon(icon, icon_rect, fg, 1.8, 1.0);

    let text_x = draw_r.x + pad_l + icon_size + icon_gap;
    let text_w = (draw_r.right() - text_x - 6.0).max(0.0);
    d2d.draw_text(
        label,
        Rect::new(text_x, draw_r.y, text_w, draw_r.h),
        &TextStyle::default()
            .size(11.0)
            .medium()
            .color(fg)
            .vcenter()
            .nowrap()
            .ellipsis(),
    );
    h.clicked
}

/// Draws an icon button with smooth hover background pill and subtle `0.97` press scale.
#[allow(clippy::too_many_arguments)]
pub fn draw_icon_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    icon: IconId,
    icon_size: f32,
    fg: Color,
    hover_bg: Color,
    tooltip: Option<&str>,
    input: &UiInput,
) -> bool {
    let h = hits.register(
        id,
        rect,
        CursorKind::Pointer,
        tooltip.map(|s| s.to_string()),
        input,
    );
    let (hov, prs) = hits.step_btn_motion(id, h.hovered, h.down, input.dt);
    let draw_r = scale_rect_center(rect, 1.0 - 0.03 * prs);
    let bg_a = hov.max(prs);
    if bg_a > 0.01 {
        d2d.fill_rounded_rect(
            draw_r,
            (draw_r.h * 0.5).min(9.0),
            hover_bg.with_alpha(hover_bg.a * bg_a),
        );
    }
    let ir = Rect::new(
        draw_r.center_x() - icon_size * 0.5,
        draw_r.center_y() - icon_size * 0.5,
        icon_size,
        icon_size,
    );
    d2d.draw_icon(icon, ir, fg, 1.85, fg.a);
    h.clicked
}

// ---------------------------------------------------------------------------
// Shared Async Process Button (`idle -> running -> success/failed -> idle`)
// ---------------------------------------------------------------------------

pub const ACTION_MIN_SPINNER_MS: u64 = 400;
pub const ACTION_SUCCESS_HOLD_MS: u64 = 1_200;
pub const ACTION_FAIL_HOLD_MS: u64 = 2_200;
pub const ACTION_RESULT_FADE_MS: u64 = 180;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ActionPhase {
    #[default]
    Idle,
    Running {
        started_ms: u64,
        timeout_ms: u64,
        pending: Option<(bool, String)>,
    },
    Success {
        finished_ms: u64,
        until_ms: u64,
    },
    Failed {
        finished_ms: u64,
        until_ms: u64,
        reason: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct ActionButtonState {
    phase: ActionPhase,
    last_finished_ms: u64,
}

impl ActionButtonState {
    pub fn phase(&self) -> &ActionPhase {
        &self.phase
    }

    pub fn is_running(&self) -> bool {
        matches!(self.phase, ActionPhase::Running { .. })
    }

    pub fn is_animating(&self, now_ms: u64) -> bool {
        match &self.phase {
            ActionPhase::Idle => {
                self.last_finished_ms > 0
                    && now_ms.saturating_sub(self.last_finished_ms) < ACTION_RESULT_FADE_MS
            }
            ActionPhase::Running { .. } => true,
            ActionPhase::Success { until_ms, .. } | ActionPhase::Failed { until_ms, .. } => {
                now_ms < *until_ms
            }
        }
    }

    /// Starts the async process if currently not running. Ignores duplicate clicks while running.
    pub fn try_start(&mut self, now_ms: u64, timeout_ms: u64) -> bool {
        if self.is_running() {
            return false;
        }
        self.phase = ActionPhase::Running {
            started_ms: now_ms,
            timeout_ms: timeout_ms.max(ACTION_MIN_SPINNER_MS + 500),
            pending: None,
        };
        true
    }

    /// Records a real completion. If less than `ACTION_MIN_SPINNER_MS` elapsed since start,
    /// holds the spinner until 400ms so fast local work does not flicker.
    pub fn finish(&mut self, ok: bool, reason: impl Into<String>, now_ms: u64) {
        let reason = reason.into();
        if let ActionPhase::Running {
            started_ms,
            pending,
            ..
        } = &mut self.phase
        {
            if now_ms.saturating_sub(*started_ms) < ACTION_MIN_SPINNER_MS {
                *pending = Some((ok, reason));
                return;
            }
        }
        self.commit_finish(ok, reason, now_ms);
    }

    pub fn finish_ok(&mut self, now_ms: u64) {
        self.finish(true, String::new(), now_ms);
    }

    pub fn finish_err(&mut self, reason: impl Into<String>, now_ms: u64) {
        self.finish(false, reason, now_ms);
    }

    pub fn cancel(&mut self) {
        self.phase = ActionPhase::Idle;
    }

    /// Advances queued finishes, timeout auto-recovery, and post-completion return to idle.
    /// Returns `Some((ok, reason))` on the frame a running process transitions to `Success` or `Failed`.
    pub fn tick(&mut self, now_ms: u64) -> Option<(bool, String)> {
        match &mut self.phase {
            ActionPhase::Idle => None,
            ActionPhase::Running {
                started_ms,
                timeout_ms,
                pending,
            } => {
                let elapsed = now_ms.saturating_sub(*started_ms);
                if let Some((ok, reason)) = pending.take() {
                    if elapsed >= ACTION_MIN_SPINNER_MS {
                        let out = (ok, reason.clone());
                        self.commit_finish(ok, reason, now_ms);
                        return Some(out);
                    } else {
                        *pending = Some((ok, reason));
                        return None;
                    }
                }
                if elapsed >= *timeout_ms {
                    let msg = "Timed out".to_string();
                    self.commit_finish(false, msg.clone(), now_ms);
                    return Some((false, msg));
                }
                None
            }
            ActionPhase::Success { until_ms, .. } | ActionPhase::Failed { until_ms, .. } => {
                if now_ms >= *until_ms {
                    self.phase = ActionPhase::Idle;
                }
                None
            }
        }
    }

    /// Short fade-in alpha (`0.0..=1.0`) for results revealed right after a process completes.
    pub fn result_alpha(&self, now_ms: u64) -> f32 {
        if self.last_finished_ms == 0 {
            return 1.0;
        }
        let elapsed = now_ms.saturating_sub(self.last_finished_ms);
        if elapsed >= ACTION_RESULT_FADE_MS {
            1.0
        } else {
            (elapsed as f32 / ACTION_RESULT_FADE_MS as f32).clamp(0.05, 1.0)
        }
    }

    /// Forces a phase directly for deterministic preview screenshots.
    pub fn set_phase_for_preview(&mut self, phase: ActionPhase) {
        self.phase = phase;
    }

    fn commit_finish(&mut self, ok: bool, reason: String, now_ms: u64) {
        self.last_finished_ms = now_ms;
        if ok {
            self.phase = ActionPhase::Success {
                finished_ms: now_ms,
                until_ms: now_ms.saturating_add(ACTION_SUCCESS_HOLD_MS),
            };
        } else {
            self.phase = ActionPhase::Failed {
                finished_ms: now_ms,
                until_ms: now_ms.saturating_add(ACTION_FAIL_HOLD_MS),
                reason,
            };
        }
    }
}

/// Computes a stable button width across all states (`idle`, `running`, `success`, `failed`)
/// so process buttons never jump width mid-transition.
pub fn measure_action_btn_width(
    d2d: &mut D2dEngine,
    labels: &[&str],
    icon_size: f32,
    icon_gap: f32,
) -> f32 {
    let style = TextStyle::default().size(11.0).medium().nowrap();
    let mut max_tw = 0.0f32;
    for lbl in labels {
        let (tw, _) = d2d.measure_text(lbl, 400.0, &style);
        if tw > max_tw {
            max_tw = tw;
        }
    }
    (10.0 + icon_size + icon_gap + max_tw.ceil() + 11.0).ceil()
}

/// Shared process button (`idle -> running -> success/failed -> idle`).
/// Width should be pre-measured with `measure_action_btn_width` so it never shifts across states.
#[allow(clippy::too_many_arguments)]
pub fn draw_action_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    state: &ActionButtonState,
    idle_icon: Option<IconId>,
    idle_label: &str,
    running_label: &str,
    primary: bool,
    input: &UiInput,
) -> bool {
    let running = state.is_running();
    let h = hits.register(
        id,
        rect,
        if running { CursorKind::Arrow } else { CursorKind::Pointer },
        None,
        input,
    );
    let (hov, prs) = hits.step_btn_motion(id, h.hovered && !running, h.down && !running, input.dt);
    let draw_r = scale_rect_center(rect, 1.0 - 0.03 * prs);
    let r = (draw_r.h * 0.5).min(12.0);

    let (bg, border, fg, label) = match state.phase() {
        ActionPhase::Idle => {
            if primary {
                (
                    Color::white(0.88 + 0.10 * hov),
                    Color::white(0.0),
                    Color::rgb(11, 12, 16),
                    idle_label,
                )
            } else {
                (
                    Color::white(0.05 + 0.05 * hov),
                    Color::white(0.08 + 0.06 * hov),
                    Color::white(0.72 + 0.20 * hov),
                    idle_label,
                )
            }
        }
        ActionPhase::Running { .. } => {
            if primary {
                (
                    Color::white(0.76),
                    Color::white(0.0),
                    Color::rgb(11, 12, 16),
                    running_label,
                )
            } else {
                (
                    Color::white(0.09),
                    Color::white(0.16),
                    Color::white(0.88),
                    running_label,
                )
            }
        }
        ActionPhase::Success { .. } => {
            if primary {
                (
                    Color::rgb(220, 252, 231),
                    Color::rgba(52, 211, 153, 0.35),
                    Color::rgb(6, 78, 59),
                    idle_label,
                )
            } else {
                (
                    Color::rgba(52, 211, 153, 0.14),
                    Color::rgba(52, 211, 153, 0.34),
                    Color::rgb(110, 231, 183),
                    idle_label,
                )
            }
        }
        ActionPhase::Failed { .. } => {
            if primary {
                (
                    Color::rgb(254, 226, 226),
                    Color::rgba(248, 113, 113, 0.35),
                    Color::rgb(127, 29, 29),
                    idle_label,
                )
            } else {
                (
                    Color::rgba(248, 113, 113, 0.14),
                    Color::rgba(248, 113, 113, 0.34),
                    Color::rgb(252, 165, 165),
                    idle_label,
                )
            }
        }
    };

    d2d.fill_rounded_rect(draw_r, r, bg);
    if border.a > 0.002 {
        d2d.stroke_rounded_rect(draw_r, r, 1.0, border);
    }

    let ico_sz = 11.5;
    let ico_gap = 5.5;
    let style = TextStyle::default()
        .size(11.0)
        .medium()
        .color(fg)
        .vcenter()
        .nowrap()
        .ellipsis();
    let style = if primary { style.semibold() } else { style };
    let show_icon = matches!(
        state.phase(),
        ActionPhase::Running { .. } | ActionPhase::Success { .. } | ActionPhase::Failed { .. }
    ) || idle_icon.is_some();

    let (tw, _) = d2d.measure_text(label, (draw_r.w - 16.0).max(20.0), &style);
    let content_w = if show_icon {
        (ico_sz + ico_gap + tw).min(draw_r.w - 14.0)
    } else {
        tw.min(draw_r.w - 14.0)
    };
    let start_x = draw_r.center_x() - content_w * 0.5;
    let cy = draw_r.center_y();

    let text_x = if show_icon {
        let ir = Rect::new(start_x, cy - ico_sz * 0.5, ico_sz, ico_sz);
        match state.phase() {
            ActionPhase::Running { .. } => {
                d2d.draw_spinner(
                    ir.center_x(),
                    ir.center_y(),
                    ico_sz * 0.44,
                    1.65,
                    fg,
                    input.now_ms,
                    hits.animations_enabled(),
                );
            }
            ActionPhase::Success { .. } => {
                d2d.draw_icon(IconId::Check, ir, fg, 2.2, 1.0);
            }
            ActionPhase::Failed { .. } => {
                d2d.draw_icon(IconId::AlertCircle, ir, fg, 1.9, 1.0);
            }
            ActionPhase::Idle => {
                if let Some(ic) = idle_icon {
                    d2d.draw_icon(ic, ir, fg, 1.85, 1.0);
                }
            }
        }
        start_x + ico_sz + ico_gap
    } else {
        start_x
    };
    let text_w = (draw_r.right() - text_x - 6.0).max(0.0);
    d2d.draw_text(label, Rect::new(text_x, draw_r.y, text_w, draw_r.h), &style);

    h.clicked && !running
}

/// Icon-only process button (`idle icon -> spinner -> check/fail -> idle icon`).
#[allow(clippy::too_many_arguments)]
pub fn draw_action_icon_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    state: &ActionButtonState,
    idle_icon: IconId,
    icon_size: f32,
    fg: Color,
    hover_bg: Color,
    tooltip: Option<&str>,
    input: &UiInput,
) -> bool {
    let running = state.is_running();
    let h = hits.register(
        id,
        rect,
        if running { CursorKind::Arrow } else { CursorKind::Pointer },
        tooltip.map(|s| s.to_string()),
        input,
    );
    let (hov, prs) = hits.step_btn_motion(id, h.hovered && !running, h.down && !running, input.dt);
    let draw_r = scale_rect_center(rect, 1.0 - 0.03 * prs);
    let r = (draw_r.h * 0.5).min(9.0);

    match state.phase() {
        ActionPhase::Success { .. } => {
            d2d.fill_rounded_rect(draw_r, r, Color::rgba(52, 211, 153, 0.16));
        }
        ActionPhase::Failed { .. } => {
            d2d.fill_rounded_rect(draw_r, r, Color::rgba(248, 113, 113, 0.16));
        }
        _ => {
            let bg_a = hov.max(prs);
            if bg_a > 0.01 {
                d2d.fill_rounded_rect(draw_r, r, hover_bg.with_alpha(hover_bg.a * bg_a));
            }
        }
    }

    let ir = Rect::new(
        draw_r.center_x() - icon_size * 0.5,
        draw_r.center_y() - icon_size * 0.5,
        icon_size,
        icon_size,
    );
    match state.phase() {
        ActionPhase::Running { .. } => {
            d2d.draw_spinner(
                ir.center_x(),
                ir.center_y(),
                icon_size * 0.44,
                1.6,
                Color::white(0.88),
                input.now_ms,
                hits.animations_enabled(),
            );
        }
        ActionPhase::Success { .. } => {
            d2d.draw_icon(IconId::Check, ir, Color::rgb(110, 231, 183), 2.1, 1.0);
        }
        ActionPhase::Failed { .. } => {
            d2d.draw_icon(IconId::AlertCircle, ir, Color::rgb(252, 165, 165), 1.9, 1.0);
        }
        ActionPhase::Idle => {
            d2d.draw_icon(idle_icon, ir, fg, 1.85, fg.a);
        }
    }
    h.clicked && !running
}

/// Shared copy pill button whose `IconId::Copy` turns into `IconId::Check` for ~1.2s after copying,
/// without changing width.
pub fn draw_copy_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    label: &str,
    input: &UiInput,
) -> bool {
    let copied = hits.is_copied(id, input.now_ms);
    let icon = if copied { IconId::Check } else { IconId::Copy };
    let accent = if copied {
        Some(Color::rgb(110, 231, 183))
    } else {
        None
    };
    draw_icon_pill_btn(
        d2d,
        hits,
        id,
        rect,
        icon,
        11.0,
        5.0,
        label,
        copied,
        accent,
        input,
    )
}

/// Shared 5-bar real-time microphone RMS spectrum component.
/// Driven directly by actual audio input (`rms` in `0.0..=1.0`): silence stays nearly flat,
/// quiet speech shows low bars, and louder speech rises cleanly without fake idle oscillation.
pub fn draw_mic_spectrum(
    d2d: &mut D2dEngine,
    rect: Rect,
    rms: &[f32; 5],
    active: bool,
    active_color: Color,
) {
    let n = rms.len();
    let bar_w = (rect.w / (n as f32 * 1.85)).clamp(2.2, 3.2);
    let gap = if n > 1 {
        ((rect.w - bar_w * n as f32) / (n - 1) as f32).clamp(1.6, 4.0)
    } else {
        0.0
    };
    let total_w = bar_w * n as f32 + gap * (n.saturating_sub(1) as f32);
    let x0 = rect.center_x() - total_w * 0.5;
    let cy = rect.center_y();
    let min_h = 2.6f32.min(rect.h);
    let max_h = rect.h.max(min_h);

    for (i, &raw) in rms.iter().enumerate() {
        let lvl = if active {
            // Suppress tiny floor noise (< 0.06) so silence renders nearly flat
            let v = raw.clamp(0.0, 1.0);
            if v <= 0.06 {
                0.04
            } else {
                // Lifts quiet speech so it is clearly different from silence.
                ((v - 0.05) / 0.95).powf(0.6).clamp(0.04, 1.0)
            }
        } else {
            0.0
        };
        let bh = (min_h + lvl * (max_h - min_h)).clamp(min_h, max_h);
        let bx = x0 + i as f32 * (bar_w + gap);
        let by = cy - bh * 0.5;
        let col = if !active {
            Color::white(0.32)
        } else {
            let tint_t = ((lvl - 0.10) / 0.55).clamp(0.0, 1.0);
            Color::white(0.62).lerp(active_color, tint_t)
        };
        d2d.fill_rounded_rect(Rect::new(bx, by, bar_w, bh), bar_w * 0.5, col);
    }
}

pub fn draw_tooltip(d2d: &mut D2dEngine, hits: &HitRegistry, now_ms: u64, max_w: f32) {
    let Some((text, anchor)) = hits.active_tooltip(now_ms) else {
        return;
    };
    let style = TextStyle::default()
        .size(10.0)
        .medium()
        .color(Color::white(0.92))
        .center()
        .vcenter()
        .nowrap();
    let (tw, _) = d2d.measure_text(&text, 240.0, &style);
    let pw = (tw + 14.0).max(36.0);
    let ph = 20.0;
    let tx = (anchor.center_x() - pw * 0.5).clamp(8.0, (max_w - pw - 8.0).max(8.0));
    let ty = anchor.bottom() + 4.0;
    let r = Rect::new(tx, ty, pw, ph);
    d2d.fill_rounded_rect(r, 6.0, Color::rgb(22, 22, 26));
    d2d.stroke_rounded_rect(r, 6.0, 1.0, Color::white(0.14));
    d2d.draw_text(&text, r, &style);
}

#[derive(Default)]
pub struct MultiInputMap {
    pub map: HashMap<String, TextInputState>,
}

impl MultiInputMap {
    pub fn get_mut(&mut self, key: &str) -> &mut TextInputState {
        self.map.entry(key.to_string()).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActionButtonState, ActionPhase, HitRegistry, TextInputState, ACTION_FAIL_HOLD_MS,
        ACTION_MIN_SPINNER_MS, ACTION_SUCCESS_HOLD_MS,
    };

    #[test]
    fn text_input_undo_redo_and_max_chars() {
        let mut st = TextInputState::default();
        st.max_chars = Some(5);
        assert!(st.insert_text_respecting_limit("abc"));
        assert!(st.insert_text_respecting_limit("defg"));
        assert_eq!(st.text, "abcde");
        assert!(!st.insert_text_respecting_limit("z"));

        assert!(st.undo());
        assert_eq!(st.text, "abc");
        assert!(st.undo());
        assert_eq!(st.text, "");
        assert!(!st.undo());

        assert!(st.redo());
        assert_eq!(st.text, "abc");
        assert!(st.redo());
        assert_eq!(st.text, "abcde");
        assert!(!st.redo());
    }

    #[test]
    fn segmented_snaps_on_first_open_and_settles_to_idle() {
        let mut hits = HitRegistry::new();
        hits.animations_override = Some(true);

        // First open at index 2 must snap immediately (never slide in from 0)
        let (pos0, stretch0) = hits.step_segmented("seg_first", 2.0, 0.016);
        assert!((pos0 - 2.0).abs() < 0.0001);
        assert!((stretch0).abs() < 0.0001);
        assert!(!hits.any_widget_animating(1_000));

        // Moving to index 0 animates smoothly with negative directional stretch and settles within ~320ms
        let mut saw_stretch = false;
        let mut settled_at_ms = None;
        for step in 1..=35 {
            let (p, s) = hits.step_segmented("seg_first", 0.0, 0.016);
            if s < -0.02 {
                saw_stretch = true;
            }
            if !hits.any_widget_animating(1_000 + step * 16) {
                assert!((p - 0.0).abs() < 0.001);
                settled_at_ms = Some(step * 16);
                break;
            }
        }
        assert!(saw_stretch, "segmented pill should stretch in travel direction mid-motion");
        let ms = settled_at_ms.expect("segmented pill must settle to idle");
        assert!(
            (180..=350).contains(&ms),
            "expected settle in ~180-320ms range, got {}ms",
            ms
        );
    }

    #[test]
    fn segmented_rapid_clicks_retarget_smoothly_without_jumping() {
        let mut hits = HitRegistry::new();
        hits.animations_override = Some(true);

        let (p0, _) = hits.step_segmented("seg_rapid", 0.0, 0.016);
        assert_eq!(p0, 0.0);

        // Start moving 0 -> 2 for 4 frames
        let mut last_p = p0;
        for _ in 0..4 {
            let (p, _) = hits.step_segmented("seg_rapid", 2.0, 0.016);
            assert!((p - last_p).abs() < 0.45, "must not teleport while accelerating");
            last_p = p;
        }
        assert!(last_p > 0.1 && last_p < 1.8);

        // Mid-flight rapid click back to 1 -> must continue smoothly from `last_p`, not jump
        let (p_mid, _) = hits.step_segmented("seg_rapid", 1.0, 0.016);
        assert!(
            (p_mid - last_p).abs() < 0.45,
            "rapid retarget jumped from {} to {}",
            last_p,
            p_mid
        );

        // Rapid click again to 0, then settle
        for _ in 0..3 {
            let (p, _) = hits.step_segmented("seg_rapid", 0.0, 0.016);
            assert!((p - last_p).abs() < 0.65);
            last_p = p;
        }
        for _ in 0..40 {
            let (p, _) = hits.step_segmented("seg_rapid", 0.0, 0.016);
            last_p = p;
        }
        assert!((last_p - 0.0).abs() < 0.001);
        assert!(!hits.any_widget_animating(5_000));
    }

    #[test]
    fn slide_never_overshoots_at_low_frame_rates() {
        for dt in [0.004, 0.016, 0.033, 0.05] {
            let mut hits = HitRegistry::new();
            hits.animations_override = Some(true);
            let _ = hits.step_segmented("seg_slow", 0.0, dt);
            let mut last = 0.0f32;
            for _ in 0..200 {
                let (p, _) = hits.step_segmented("seg_slow", 2.0, dt);
                assert!(p >= last - 0.0001 && p <= 2.0001, "dt={dt}: {last} -> {p}");
                last = p;
            }
            assert_eq!(last, 2.0);
        }
    }

    #[test]
    fn widgets_left_behind_mid_motion_do_not_keep_redrawing() {
        let input = super::UiInput::default();
        let mut hits = HitRegistry::new();
        hits.animations_override = Some(true);
        hits.begin(&input);
        let _ = hits.step_segmented("seg", 0.0, 0.016);
        let _ = hits.step_btn_motion("btn", false, false, 0.016);
        let _ = hits.get_switch_pos("sw", false);
        hits.begin(&input);
        let _ = hits.step_segmented("seg", 1.0, 0.016);
        let _ = hits.step_btn_motion("btn", true, false, 0.016);
        let _ = hits.get_switch_pos("sw", true);
        assert!(hits.any_widget_animating(1_000));
        // Another page is open now: none of them is drawn any more.
        hits.begin(&input);
        assert!(!hits.any_widget_animating(1_016));
        // Back on the first page they are already in place.
        hits.begin(&input);
        assert_eq!(hits.step_segmented("seg", 1.0, 0.016).0, 1.0);
        assert_eq!(hits.get_switch_pos("sw", true), 1.0);
    }

    #[test]
    fn segmented_and_switch_snap_immediately_when_os_animations_disabled() {
        let mut hits = HitRegistry::new();
        hits.animations_override = Some(false);

        let (p0, s0) = hits.step_segmented("seg_off", 0.0, 0.016);
        assert_eq!(p0, 0.0);
        assert_eq!(s0, 0.0);

        let (p1, s1) = hits.step_segmented("seg_off", 2.0, 0.016);
        assert_eq!(p1, 2.0);
        assert_eq!(s1, 0.0);
        assert_eq!(hits.get_switch_pos("sw_off", true), 1.0);
        assert_eq!(hits.get_switch_pos("sw_off", false), 0.0);
        assert!(!hits.any_widget_animating(1_000));
    }

    #[test]
    fn action_button_state_machine_success_fail_timeout_and_double_click() {
        let mut act = ActionButtonState::default();
        assert!(!act.is_running());
        assert!(!act.is_animating(1_000));

        // Start at t=1000; duplicate click while running is ignored
        assert!(act.try_start(1_000, 5_000));
        assert!(!act.try_start(1_050, 5_000));
        assert!(act.is_running());
        assert!(act.is_animating(1_050));

        // Real completion arrives quickly at t=1120 -> holds spinner until t=1400 (min 400ms)
        act.finish_ok(1_120);
        assert!(act.is_running(), "spinner should hold for min 400ms to prevent flicker");
        assert!(act.tick(1_350).is_none());
        assert!(act.is_running());

        // At t=1400 -> commits Success, shows checkmark for 1200ms, then returns to Idle
        let res = act.tick(1_000 + ACTION_MIN_SPINNER_MS);
        assert_eq!(res, Some((true, String::new())));
        assert!(matches!(act.phase(), ActionPhase::Success { .. }));
        assert!(act.is_animating(1_000 + ACTION_MIN_SPINNER_MS + 500));

        act.tick(1_000 + ACTION_MIN_SPINNER_MS + ACTION_SUCCESS_HOLD_MS);
        assert_eq!(act.phase(), &ActionPhase::Idle);
        assert!(!act.is_animating(1_000 + ACTION_MIN_SPINNER_MS + ACTION_SUCCESS_HOLD_MS + 300));

        // Failure case with clear reason
        assert!(act.try_start(5_000, 5_000));
        act.finish_err("Connection refused", 5_600);
        assert!(matches!(
            act.phase(),
            ActionPhase::Failed { reason, .. } if reason == "Connection refused"
        ));
        act.tick(5_600 + ACTION_FAIL_HOLD_MS);
        assert_eq!(act.phase(), &ActionPhase::Idle);

        // Stuck process auto-recovers after timeout
        assert!(act.try_start(10_000, 3_000));
        assert!(act.tick(12_500).is_none());
        let timed = act.tick(13_100);
        assert_eq!(timed, Some((false, "Timed out".to_string())));
        assert!(matches!(act.phase(), ActionPhase::Failed { .. }));
        act.tick(13_100 + ACTION_FAIL_HOLD_MS);
        assert_eq!(act.phase(), &ActionPhase::Idle);
        assert!(!act.is_animating(20_000));
    }

    #[test]
    fn idle_check_clears_after_copy_and_button_motion_settle() {
        let mut hits = HitRegistry::new();
        hits.animations_override = Some(true);

        hits.mark_copied("btn_copy", 2_000);
        assert!(hits.is_copied("btn_copy", 2_500));
        assert!(hits.any_widget_animating(2_500));
        assert!(!hits.is_copied("btn_copy", 3_250));
        assert!(!hits.any_widget_animating(3_250));

        // Hover transition settles to idle
        let _ = hits.step_btn_motion("btn_a", false, false, 0.016);
        let _ = hits.step_btn_motion("btn_a", true, false, 0.016);
        assert!(hits.any_widget_animating(4_000));
        for _ in 0..40 {
            let _ = hits.step_btn_motion("btn_a", true, false, 0.016);
        }
        assert!(!hits.any_widget_animating(5_000));
    }
}
