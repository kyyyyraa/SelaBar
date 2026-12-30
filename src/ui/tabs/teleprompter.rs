use crate::backend::store::StoreManager;
use crate::events::UiSender;
use crate::state::Settings;
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::widgets::{
    draw_icon_btn, CursorKind, HitRegistry, TextInputState, TextInputStyle, UiInput, VK_DOWN,
    VK_ESCAPE, VK_UP,
};
use crate::voice::mic::MicCapture;
use crate::voice::vad::VoiceActivityDetector;
use serde_json::{Map, Value};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

const VOICE_HANG_TIME_MS: u64 = 680;
const SPEED_MIN: f32 = 10.0;
const SPEED_MAX: f32 = 160.0;
const FONT_MIN: f32 = 14.0;
const FONT_MAX: f32 = 32.0;

struct SimpleBiquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl SimpleBiquad {
    fn highpass(sr: f64, f0: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * f0 / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / std::f64::consts::SQRT_2;
        let inv_a0 = 1.0 / (1.0 + alpha);
        Self {
            b0: ((1.0 + cos_w0) * 0.5) * inv_a0,
            b1: -(1.0 + cos_w0) * inv_a0,
            b2: ((1.0 + cos_w0) * 0.5) * inv_a0,
            a1: (-2.0 * cos_w0) * inv_a0,
            a2: (1.0 - alpha) * inv_a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn lowpass(sr: f64, f0: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * f0 / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / std::f64::consts::SQRT_2;
        let inv_a0 = 1.0 / (1.0 + alpha);
        Self {
            b0: ((1.0 - cos_w0) * 0.5) * inv_a0,
            b1: (1.0 - cos_w0) * inv_a0,
            b2: ((1.0 - cos_w0) * 0.5) * inv_a0,
            a1: (-2.0 * cos_w0) * inv_a0,
            a2: (1.0 - alpha) * inv_a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn step(&mut self, inp: f64) -> f64 {
        let out = self.b0 * inp + self.z1;
        self.z1 = self.b1 * inp - self.a1 * out + self.z2;
        self.z2 = self.b2 * inp - self.a2 * out;
        out
    }
}

/// Lock-free atomic peak-hold so fast audio callbacks never overwrite a speech peak before UI polls.
fn atomic_store_max_f32(slot: &AtomicU32, val: f32) {
    if !val.is_finite() || val <= 0.0 {
        return;
    }
    let mut cur_bits = slot.load(Ordering::Relaxed);
    loop {
        let cur = f32::from_bits(cur_bits);
        if val <= cur {
            return;
        }
        match slot.compare_exchange_weak(
            cur_bits,
            val.to_bits(),
            Ordering::Release,
            Ordering::Relaxed,
        ) {
            Ok(_) => return,
            Err(actual) => cur_bits = actual,
        }
    }
}

pub struct TeleprompterState {
    pub playing: bool,
    pub editing: bool,
    pub voice_mode: bool,
    pub speed_px_s: f32,
    pub font_size: f32,
    pub scroll_y: f32,
    pub max_scroll: f32,
    pub current_vel: f32,
    pub pill_anim: f32,
    pub script_input: TextInputState,
    pub initialized: bool,
    pub voice_rms: f32,
    pub voice_speaking: bool,
    pub mic_error: Option<String>,
    voice_noise_floor: f32,
    voice_last_speech_ms: u64,
    rms_shared: Arc<AtomicU32>,
    mic: Option<MicCapture>,
}

impl Default for TeleprompterState {
    fn default() -> Self {
        let mut script_input = TextInputState::default();
        script_input.multiline = true;
        script_input.top_align = true;
        script_input.enter_inserts_newline = true;
        script_input.max_chars = Some(24_000);
        Self {
            playing: false,
            editing: false,
            voice_mode: false,
            speed_px_s: 40.0,
            font_size: 20.0,
            scroll_y: 0.0,
            max_scroll: 0.0,
            current_vel: 0.0,
            pill_anim: 0.0,
            script_input,
            initialized: false,
            voice_rms: 0.0,
            voice_speaking: false,
            mic_error: None,
            voice_noise_floor: 0.0032,
            voice_last_speech_ms: 0,
            rms_shared: Arc::new(AtomicU32::new(0)),
            mic: None,
        }
    }
}

impl Drop for TeleprompterState {
    fn drop(&mut self) {
        self.stop_mic();
    }
}

/// Pure voice-activity gate for teleprompter voice-follow mode:
/// uses dual-threshold hysteresis tuned for quiet built-in laptop mics, adapts ambient
/// noise floor only during silence, and holds scrolling open across natural inter-word pauses.
pub fn update_voice_gate(
    energy: f32,
    was_speaking: bool,
    now_ms: u64,
    noise_floor: &mut f32,
    last_speech_ms: &mut u64,
) -> bool {
    let e = if energy.is_finite() {
        energy.max(0.0)
    } else {
        0.0
    };
    let start_thresh = (*noise_floor * 1.75).max(0.0042);
    let keep_thresh = (*noise_floor * 1.30).max(0.0028);
    let active_thresh = if was_speaking { keep_thresh } else { start_thresh };

    if e >= active_thresh {
        *last_speech_ms = now_ms;
        return true;
    }
    // Adapt ambient noise floor slowly ONLY while clearly quiet (never let speech poison floor)
    if !was_speaking && e > 0.0 && e < start_thresh * 0.85 {
        let rate = if e < *noise_floor { 0.10 } else { 0.03 };
        *noise_floor = (*noise_floor + (e - *noise_floor) * rate).clamp(0.0018, 0.014);
    }
    *last_speech_ms > 0 && now_ms.saturating_sub(*last_speech_ms) <= VOICE_HANG_TIME_MS
}

/// Smoothly ramps teleprompter scroll velocity (px/s) for natural ease-in/ease-out starts and voice pauses.
pub fn step_scroll_velocity(current_vel: f32, target_vel: f32, dt: f32) -> f32 {
    let dt = dt.clamp(0.001, 0.1);
    let rate = if target_vel > current_vel { 11.5 } else { 6.5 };
    let k = (1.0 - (-rate * dt).exp()).clamp(0.0, 1.0);
    let next = current_vel + (target_vel - current_vel) * k;
    if (next - target_vel).abs() < 0.25 {
        target_vel
    } else {
        next
    }
}

impl TeleprompterState {
    pub fn sync_from_settings(&mut self, settings: &Settings) {
        if !self.initialized {
            self.initialized = true;
            self.speed_px_s = settings.teleprompter_speed.clamp(SPEED_MIN, SPEED_MAX);
            self.font_size = settings.teleprompter_font_size.clamp(FONT_MIN, FONT_MAX);
            self.voice_mode = settings.teleprompter_voice_mode;
            self.script_input.set_text(settings.teleprompter_script.clone());
        }
    }

    pub fn stop_mic(&mut self) {
        if self.mic.take().is_some() {
            self.rms_shared.store(0, Ordering::Relaxed);
        }
        self.voice_rms = 0.0;
        self.voice_speaking = false;
        self.voice_last_speech_ms = 0;
    }

    pub fn on_tab_inactive(&mut self) {
        self.stop_mic();
        self.playing = false;
        self.current_vel = 0.0;
        self.pill_anim = 0.0;
    }

    pub fn ensure_mic_state(&mut self, active_and_visible: bool) {
        let need_mic = active_and_visible && self.playing && self.voice_mode && !self.editing;
        if !need_mic {
            self.stop_mic();
            return;
        }
        if self.mic.is_none() {
            let rms_sink = Arc::clone(&self.rms_shared);
            let mut hp = SimpleBiquad::highpass(16_000.0, 175.0);
            let mut lp = SimpleBiquad::lowpass(16_000.0, 3_800.0);
            match MicCapture::start(move |chunk| {
                if chunk.is_empty() {
                    return;
                }
                let raw_rms = VoiceActivityDetector::calculate_rms(chunk);
                let mut sum_sq = 0.0f64;
                let mut peak = 0.0f32;
                for &s in chunk {
                    let a = s.abs();
                    if a > peak {
                        peak = a;
                    }
                    let bp = lp.step(hp.step(s as f64));
                    sum_sq += bp * bp;
                }
                let bp_rms = (sum_sq / chunk.len() as f64).sqrt() as f32;
                let energy = bp_rms.max(raw_rms * 0.85).max(peak * 0.24);
                atomic_store_max_f32(&rms_sink, energy);
            }) {
                Ok(cap) => {
                    self.mic = Some(cap);
                    self.mic_error = None;
                    self.voice_noise_floor = 0.0032;
                    self.voice_last_speech_ms = 0;
                }
                Err(e) => {
                    self.mic_error = Some(e);
                }
            }
        }
    }

    pub fn is_animating(&self) -> bool {
        self.playing
            || self.current_vel.abs() > 0.2
            || (self.pill_anim > 0.004 && self.pill_anim < 0.996)
    }

    fn persist_settings(&self, store: &StoreManager, ui: &UiSender, include_script: bool) {
        let mut p = Map::new();
        p.insert(
            "teleprompterSpeed".to_string(),
            Value::from(self.speed_px_s.round()),
        );
        p.insert(
            "teleprompterFontSize".to_string(),
            Value::from(self.font_size.round()),
        );
        p.insert(
            "teleprompterVoiceMode".to_string(),
            Value::Bool(self.voice_mode),
        );
        if include_script {
            p.insert(
                "teleprompterScript".to_string(),
                Value::String(self.script_input.text.clone()),
            );
        }
        store.patch_settings(Some(ui), p);
    }
}

pub fn target_teleprompter_size(state: &TeleprompterState) -> (f32, f32) {
    if state.editing {
        (600.0, 256.0)
    } else {
        (588.0, 232.0)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_teleprompter(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    settings: &Settings,
    accent: Color,
    state: &mut TeleprompterState,
    store: &StoreManager,
    ui: &UiSender,
    input: &UiInput,
) {
    state.sync_from_settings(settings);
    state.ensure_mic_state(true);

    let is_id = settings.is_id();
    let content = Rect::new(
        notch_rect.x + 18.0,
        notch_rect.y + 38.0,
        (notch_rect.w - 36.0).max(160.0),
        (notch_rect.h - 46.0).max(90.0),
    );

    // Animate bottom floating control pill slide-in
    let pill_k = (1.0 - (-14.0 * input.dt.max(0.001)).exp()).clamp(0.08, 1.0);
    state.pill_anim += (1.0 - state.pill_anim) * pill_k;
    if (1.0 - state.pill_anim).abs() < 0.003 {
        state.pill_anim = 1.0;
    }

    if state.editing {
        draw_script_editor(d2d, hits, content, is_id, accent, state, store, ui, input);
        return;
    }

    // Keyboard shortcuts while reading (Space: Play/Pause, Up/Down: Speed, R: Reset)
    if hits.focused_input.is_none() {
        for &c in &input.chars {
            if c == ' ' {
                if state.playing {
                    state.playing = false;
                } else {
                    if state.max_scroll > 4.0 && state.scroll_y >= state.max_scroll - 2.0 {
                        state.scroll_y = 0.0;
                    }
                    state.playing = true;
                }
                state.ensure_mic_state(true);
            } else if c == 'r' || c == 'R' {
                state.scroll_y = 0.0;
            }
        }
        for k in &input.keys {
            if k.vk == VK_UP {
                state.speed_px_s = (state.speed_px_s + 6.0).clamp(SPEED_MIN, SPEED_MAX);
                state.persist_settings(store, ui, false);
            } else if k.vk == VK_DOWN {
                state.speed_px_s = (state.speed_px_s - 6.0).clamp(SPEED_MIN, SPEED_MAX);
                state.persist_settings(store, ui, false);
            } else if k.vk == VK_ESCAPE && state.playing {
                state.playing = false;
                state.ensure_mic_state(true);
            }
        }
    }

    // Poll voice activity when Voice-Follow mode is active (atomic peak-hold swap so no burst is dropped)
    if state.playing && state.voice_mode {
        let energy = f32::from_bits(state.rms_shared.swap(0, Ordering::AcqRel));
        let visual_target = (energy * 26.0).clamp(0.0, 1.0);
        let rms_smooth_k = if visual_target > state.voice_rms {
            (1.0 - (-24.0 * input.dt.max(0.001)).exp()).clamp(0.15, 1.0)
        } else {
            (1.0 - (-9.0 * input.dt.max(0.001)).exp()).clamp(0.06, 1.0)
        };
        state.voice_rms += (visual_target - state.voice_rms) * rms_smooth_k;
        state.voice_speaking = update_voice_gate(
            energy,
            state.voice_speaking,
            input.now_ms,
            &mut state.voice_noise_floor,
            &mut state.voice_last_speech_ms,
        );
    } else {
        state.voice_rms *= 0.82;
        state.voice_speaking = false;
    }

    if state.script_input.text.trim().is_empty() {
        let empty_r = content;
        d2d.draw_icon(
            IconId::Teleprompter,
            Rect::new(empty_r.center_x() - 16.0, empty_r.center_y() - 32.0, 32.0, 32.0),
            Color::white(0.32),
            1.6,
            1.0,
        );
        d2d.draw_text(
            if is_id {
                "Belum ada naskah. Klik tombol Edit di pil bawah."
            } else {
                "No script yet. Click Edit in the pill below."
            },
            Rect::new(empty_r.x + 20.0, empty_r.center_y() + 6.0, empty_r.w - 40.0, 24.0),
            &TextStyle::default()
                .size(12.5)
                .color(Color::white(0.55))
                .center()
                .vcenter(),
        );
        return;
    }

    let stage = Rect::new(
        content.x,
        content.y + 2.0,
        content.w,
        (content.h - 8.0).max(76.0),
    );
    let stage_hit = hits.register(
        "teleprompter_stage",
        stage,
        CursorKind::Pointer,
        None,
        input,
    );
    if stage_hit.clicked {
        if state.playing {
            state.playing = false;
        } else {
            if state.max_scroll > 4.0 && state.scroll_y >= state.max_scroll - 2.0 {
                state.scroll_y = 0.0;
            }
            state.playing = true;
        }
        state.ensure_mic_state(true);
    }

    let text_pad_x = 26.0;
    let text_w = (stage.w - text_pad_x * 2.0).max(140.0);
    let line_h = (state.font_size * 1.46).round();
    let text_style = TextStyle::default()
        .size(state.font_size)
        .semibold()
        .color(Color::white(0.95))
        .center()
        .line_height(line_h);

    let (_, measured_h) = d2d.measure_text(state.script_input.text.trim(), text_w, &text_style);
    // Start first line right inside the upper eye-line guide (just under the laptop webcam)
    let eye_guide_y = stage.y + 30.0;
    let top_pad = 32.0;
    let bottom_pad = (stage.h - line_h * 1.4).max(36.0);
    state.max_scroll = (measured_h + top_pad + bottom_pad - stage.h).max(0.0);

    // Smooth mouse-wheel scrubbing
    if input.mouse_inside && stage.contains(input.mouse_x, input.mouse_y) && input.wheel_y.abs() > 0.01 {
        state.scroll_y = (state.scroll_y - input.wheel_y * 28.0).clamp(0.0, state.max_scroll);
    }

    // Advance scroll smoothly based on playback / voice gate
    let target_vel = if state.playing {
        if state.voice_mode {
            if state.voice_speaking {
                state.speed_px_s
            } else {
                0.0
            }
        } else {
            state.speed_px_s
        }
    } else {
        0.0
    };
    state.current_vel = step_scroll_velocity(state.current_vel, target_vel, input.dt);
    if state.current_vel.abs() > 0.05 && state.max_scroll > 0.5 {
        state.scroll_y += state.current_vel * input.dt.clamp(0.001, 0.08);
        if state.scroll_y >= state.max_scroll {
            state.scroll_y = state.max_scroll;
            state.playing = false;
            state.current_vel = 0.0;
            state.ensure_mic_state(true);
        }
    }
    state.scroll_y = state.scroll_y.clamp(0.0, state.max_scroll);

    // Eye-line reading guide band (subtle highlight right below webcam)
    let guide_h = (line_h * 1.12).clamp(26.0, 44.0);
    let guide_r = Rect::new(stage.x + 8.0, eye_guide_y - 2.0, stage.w - 16.0, guide_h);
    let guide_accent = if state.playing && state.voice_mode {
        if state.voice_speaking {
            Color::rgb(52, 211, 153)
        } else {
            Color::rgb(251, 191, 36)
        }
    } else if state.playing {
        accent
    } else {
        Color::white(0.50)
    };
    d2d.fill_rounded_rect(guide_r, 10.0, Color::white(0.038));
    // Crisp left & right eye-line pointer chevrons
    let tri_cy = guide_r.center_y();
    d2d.fill_triangle(
        (stage.x + 2.0, tri_cy - 4.5),
        (stage.x + 9.0, tri_cy),
        (stage.x + 2.0, tri_cy + 4.5),
        guide_accent.with_alpha(if state.playing { 0.90 } else { 0.42 }),
    );
    d2d.fill_triangle(
        (stage.right() - 2.0, tri_cy - 4.5),
        (stage.right() - 9.0, tri_cy),
        (stage.right() - 2.0, tri_cy + 4.5),
        guide_accent.with_alpha(if state.playing { 0.90 } else { 0.42 }),
    );

    // Clipped scrolling script text
    d2d.push_clip_rect(stage);
    let text_rect = Rect::new(
        stage.x + text_pad_x,
        stage.y + top_pad - state.scroll_y,
        text_w,
        measured_h + 24.0,
    );
    d2d.draw_text(state.script_input.text.trim(), text_rect, &text_style);

    // Top & bottom gradient fade masks so text enters/exits like a studio prompter
    let mask_col = if settings.notch_style == "glass" {
        Color::rgba(12, 14, 20, 1.0)
    } else {
        Color::rgba(3, 3, 5, 1.0)
    };
    let top_fade = Rect::new(stage.x, stage.y, stage.w, 26.0);
    d2d.fill_linear_rounded_rect(
        top_fade,
        0.0,
        (top_fade.x, top_fade.y),
        (top_fade.x, top_fade.bottom()),
        &[
            (0.0, mask_col.with_alpha(0.95)),
            (0.55, mask_col.with_alpha(0.45)),
            (1.0, mask_col.with_alpha(0.0)),
        ],
    );
    let bot_fade = Rect::new(stage.x, stage.bottom() - 34.0, stage.w, 34.0);
    d2d.fill_linear_rounded_rect(
        bot_fade,
        0.0,
        (bot_fade.x, bot_fade.y),
        (bot_fade.x, bot_fade.bottom()),
        &[
            (0.0, mask_col.with_alpha(0.0)),
            (0.55, mask_col.with_alpha(0.52)),
            (1.0, mask_col.with_alpha(0.96)),
        ],
    );
    d2d.pop_clip_rect();

    // Live Voice-Follow status indicator chip (top-right inside reading stage)
    if state.voice_mode && (state.playing || state.mic_error.is_some()) {
        let (label, dot_col) = if state.mic_error.is_some() {
            (
                if is_id { "Mikrofon tidak tersedia" } else { "Mic unavailable" },
                Color::rgb(248, 113, 113),
            )
        } else if state.voice_speaking {
            (
                if is_id { "Mengikuti suara" } else { "Following voice" },
                Color::rgb(52, 211, 153),
            )
        } else {
            (
                if is_id { "Diam • Jeda" } else { "Silent • Paused" },
                Color::rgb(251, 191, 36),
            )
        };
        let chip_st = TextStyle::default()
            .size(9.5)
            .semibold()
            .color(Color::white(0.86))
            .vcenter()
            .nowrap();
        let (lw, _) = d2d.measure_text(label, 160.0, &chip_st);
        let chip_w = lw + 24.0;
        let chip_r = Rect::new(stage.right() - chip_w - 4.0, stage.y + 2.0, chip_w, 19.0);
        d2d.fill_rounded_rect(chip_r, 9.5, Color::rgba(8, 10, 14, 0.78));
        d2d.stroke_rounded_rect(chip_r, 9.5, 0.85, dot_col.with_alpha(0.36));
        d2d.fill_circle(chip_r.x + 9.0, chip_r.center_y(), 3.0, dot_col);
        d2d.draw_text(
            label,
            Rect::new(chip_r.x + 16.0, chip_r.y, lw + 4.0, chip_r.h),
            &chip_st,
        );
    }

    // Subtle reading progress bar along bottom edge of stage
    if state.max_scroll > 1.0 {
        let prog = (state.scroll_y / state.max_scroll).clamp(0.0, 1.0);
        let bar_r = Rect::new(stage.x + 26.0, stage.bottom() + 2.0, stage.w - 52.0, 2.5);
        d2d.fill_rounded_rect(bar_r, 1.25, Color::white(0.10));
        if prog > 0.002 {
            d2d.fill_rounded_rect(
                Rect::new(bar_r.x, bar_r.y, bar_r.w * prog, bar_r.h),
                1.25,
                guide_accent.with_alpha(0.75),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_script_editor(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    content: Rect,
    is_id: bool,
    accent: Color,
    state: &mut TeleprompterState,
    store: &StoreManager,
    ui: &UiSender,
    input: &UiInput,
) {
    let hdr_h = 26.0;
    let hdr = Rect::new(content.x, content.y, content.w, hdr_h);
    let words = state.script_input.text.split_whitespace().count();
    let title = if is_id {
        format!("Naskah Teleprompter  ·  {} kata", words)
    } else {
        format!("Teleprompter Script  ·  {} words", words)
    };
    d2d.draw_text(
        &title,
        Rect::new(hdr.x + 2.0, hdr.y, hdr.w - 150.0, hdr.h),
        &TextStyle::default()
            .size(11.5)
            .semibold()
            .color(Color::white(0.86))
            .vcenter()
            .nowrap(),
    );

    // Clear button
    let clr_r = Rect::new(hdr.right() - 134.0, hdr.y + 2.0, 62.0, 22.0);
    let clr_hit = hits.register(
        "tp_edit_clear",
        clr_r,
        CursorKind::Pointer,
        None,
        input,
    );
    d2d.fill_rounded_rect(
        clr_r,
        11.0,
        Color::white(if clr_hit.hovered { 0.14 } else { 0.07 }),
    );
    d2d.draw_text(
        if is_id { "Hapus" } else { "Clear" },
        clr_r,
        &TextStyle::default()
            .size(10.0)
            .medium()
            .color(Color::white(if clr_hit.hovered { 0.94 } else { 0.72 }))
            .center()
            .vcenter(),
    );
    if clr_hit.clicked {
        state.script_input.clear();
        state.scroll_y = 0.0;
        state.persist_settings(store, ui, true);
    }

    // Done button
    let done_r = Rect::new(hdr.right() - 66.0, hdr.y + 2.0, 66.0, 22.0);
    let done_hit = hits.register(
        "tp_edit_done",
        done_r,
        CursorKind::Pointer,
        None,
        input,
    );
    d2d.fill_rounded_rect(
        done_r,
        11.0,
        accent.with_alpha(if done_hit.hovered { 0.95 } else { 0.82 }),
    );
    d2d.draw_text(
        if is_id { "Selesai" } else { "Done" },
        done_r,
        &TextStyle::default()
            .size(10.5)
            .bold()
            .color(Color::rgb(12, 14, 18))
            .center()
            .vcenter(),
    );
    if done_hit.clicked {
        state.editing = false;
        hits.focused_input = None;
        state.persist_settings(store, ui, true);
        return;
    }

    let box_r = Rect::new(
        content.x,
        hdr.bottom() + 6.0,
        content.w,
        (content.bottom() - hdr.bottom() - 8.0).max(80.0),
    );
    let box_style = TextInputStyle {
        radius: 12.0,
        bg: Color::white(0.055),
        focus_bg: Color::white(0.08),
        border: Color::white(0.12),
        focus_border: accent.with_alpha(0.55),
        pad_left: 12.0,
        pad_right: 12.0,
        ..Default::default()
    };

    let act = state.script_input.draw_styled(
        d2d,
        hits,
        "teleprompter_script",
        box_r,
        if is_id {
            "Tempel (Ctrl+V) atau tulis naskah presentasi di sini..."
        } else {
            "Paste (Ctrl+V) or type your presentation script here..."
        },
        false,
        Some(
            TextStyle::default()
                .size(12.5)
                .color(Color::white(0.94))
                .line_height(18.5),
        ),
        &box_style,
        input,
    );
    if act.changed {
        state.persist_settings(store, ui, true);
    }
    if act.escaped {
        state.editing = false;
        hits.focused_input = None;
        state.persist_settings(store, ui, true);
    }
}

/// Renders the floating Teleprompter control pill directly below `notch_rect` (outside notch clip).
/// Registers its own `hits.add_shell_rect(...)` so Windows click-through stays interactive.
#[allow(clippy::too_many_arguments)]
pub fn draw_teleprompter_bottom_pill(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    settings: &Settings,
    accent: Color,
    state: &mut TeleprompterState,
    store: &StoreManager,
    ui: &UiSender,
    input: &UiInput,
) -> Rect {
    let ease = 1.0 - (1.0 - state.pill_anim.clamp(0.0, 1.0)).powi(3);
    if ease <= 0.02 {
        return Rect::default();
    }
    let is_id = settings.is_id();
    let is_glass = settings.notch_style == "glass";

    let pill_w = 436.0_f32.min((notch_rect.w - 16.0).max(360.0));
    let pill_h = 36.0;
    let slide_y = (1.0 - ease) * -14.0;
    let pill_r = Rect::new(
        notch_rect.center_x() - pill_w * 0.5,
        notch_rect.bottom() + 8.0 + slide_y,
        pill_w,
        pill_h,
    );
    let rad = pill_h * 0.5;

    hits.add_shell_rect(pill_r.expand(5.0));

    // Surface matching Obsidian / Liquid Glass
    if is_glass {
        d2d.fill_rounded_rect(pill_r, rad, Color::rgba(14, 16, 24, 0.86 * ease));
        let sheen = Rect::new(pill_r.x + 10.0, pill_r.y + 1.0, pill_r.w - 20.0, pill_h * 0.42);
        d2d.fill_linear_rounded_rect(
            sheen,
            sheen.h * 0.5,
            (sheen.x, sheen.y),
            (sheen.x, sheen.bottom()),
            &[
                (0.0, Color::white(0.16 * ease)),
                (1.0, Color::white(0.0)),
            ],
        );
        d2d.stroke_rounded_rect(pill_r, rad, 1.0, Color::white(0.22 * ease));
    } else {
        d2d.fill_rounded_rect(pill_r, rad, Color::rgba(6, 6, 9, 0.96 * ease));
        d2d.stroke_rounded_rect(pill_r, rad, 1.0, Color::white(0.13 * ease));
    }

    let mut x = pill_r.x + 6.0;
    let cy = pill_r.center_y();

    // 1. Play / Pause primary pill button
    let play_w = 78.0;
    let play_r = Rect::new(x, cy - 13.0, play_w, 26.0);
    let play_hit = hits.register(
        "tp_pill_play",
        play_r,
        CursorKind::Pointer,
        Some(if state.playing {
            "Jeda teleprompter (Space)".to_string()
        } else {
            "Mulai teleprompter (Space)".to_string()
        }),
        input,
    );
    let play_bg = if state.playing {
        accent.with_alpha(if play_hit.hovered { 0.96 } else { 0.86 } * ease)
    } else {
        Color::white(if play_hit.hovered { 0.22 } else { 0.13 } * ease)
    };
    let play_fg = if state.playing {
        Color::rgba(10, 12, 16, 0.96 * ease)
    } else {
        Color::white(0.95 * ease)
    };
    d2d.fill_rounded_rect(play_r, 13.0, play_bg);
    d2d.draw_icon(
        if state.playing { IconId::Pause } else { IconId::Play },
        Rect::new(play_r.x + 10.0, cy - 6.0, 12.0, 12.0),
        play_fg,
        1.8,
        1.0,
    );
    let play_lbl = if state.playing {
        if is_id { "Jeda" } else { "Pause" }
    } else if is_id {
        "Mulai"
    } else {
        "Start"
    };
    d2d.draw_text(
        play_lbl,
        Rect::new(play_r.x + 24.0, play_r.y, play_r.w - 30.0, play_r.h),
        &TextStyle::default()
            .size(11.0)
            .bold()
            .color(play_fg)
            .center()
            .vcenter()
            .nowrap(),
    );
    if play_hit.clicked {
        if state.editing {
            state.editing = false;
            hits.focused_input = None;
            state.persist_settings(store, ui, true);
        }
        if state.playing {
            state.playing = false;
        } else {
            if state.max_scroll > 4.0 && state.scroll_y >= state.max_scroll - 2.0 {
                state.scroll_y = 0.0;
            }
            state.playing = true;
        }
        state.ensure_mic_state(true);
    }
    x = play_r.right() + 4.0;

    // 2. Rewind / Reset to top
    let rst_r = Rect::new(x, cy - 13.0, 26.0, 26.0);
    if draw_icon_btn(
        d2d,
        hits,
        "tp_pill_reset",
        rst_r,
        IconId::RotateCcw,
        13.5,
        Color::white(0.84 * ease),
        Color::white(0.12),
        Some(if is_id { "Ulang dari awal (R)" } else { "Reset to top (R)" }),
        input,
    ) {
        state.scroll_y = 0.0;
    }
    x = rst_r.right() + 6.0;

    // Divider 1
    d2d.fill_rounded_rect(Rect::new(x, cy - 8.0, 1.0, 16.0), 0.5, Color::white(0.12 * ease));
    x += 7.0;

    // 3. Speed stepper (- / speed / +)
    let spd_m = Rect::new(x, cy - 11.0, 22.0, 22.0);
    let spd_mh = hits.register(
        "tp_spd_minus",
        spd_m,
        CursorKind::Pointer,
        Some(if is_id { "Perlambat gulir" } else { "Slower scroll" }.to_string()),
        input,
    );
    d2d.fill_circle(
        spd_m.center_x(),
        spd_m.center_y(),
        10.5,
        Color::white(if spd_mh.hovered { 0.16 } else { 0.07 } * ease),
    );
    d2d.draw_text(
        "−",
        spd_m,
        &TextStyle::default()
            .size(13.0)
            .bold()
            .color(Color::white(0.90 * ease))
            .center()
            .vcenter(),
    );
    if spd_mh.clicked {
        state.speed_px_s = (state.speed_px_s - 6.0).clamp(SPEED_MIN, SPEED_MAX);
        state.persist_settings(store, ui, false);
    }

    let spd_lbl_r = Rect::new(spd_m.right() + 2.0, cy - 11.0, 44.0, 22.0);
    let speed_x = state.speed_px_s / 40.0;
    d2d.draw_text(
        &format!("{:.1}x", speed_x),
        spd_lbl_r,
        &TextStyle::default()
            .size(10.5)
            .semibold()
            .color(Color::white(0.86 * ease))
            .center()
            .vcenter()
            .nowrap(),
    );

    let spd_p = Rect::new(spd_lbl_r.right() + 2.0, cy - 11.0, 22.0, 22.0);
    let spd_ph = hits.register(
        "tp_spd_plus",
        spd_p,
        CursorKind::Pointer,
        Some(if is_id { "Percepat gulir" } else { "Faster scroll" }.to_string()),
        input,
    );
    d2d.fill_circle(
        spd_p.center_x(),
        spd_p.center_y(),
        10.5,
        Color::white(if spd_ph.hovered { 0.16 } else { 0.07 } * ease),
    );
    d2d.draw_text(
        "+",
        spd_p,
        &TextStyle::default()
            .size(13.0)
            .bold()
            .color(Color::white(0.90 * ease))
            .center()
            .vcenter(),
    );
    if spd_ph.clicked {
        state.speed_px_s = (state.speed_px_s + 6.0).clamp(SPEED_MIN, SPEED_MAX);
        state.persist_settings(store, ui, false);
    }
    x = spd_p.right() + 7.0;

    // Divider 2
    d2d.fill_rounded_rect(Rect::new(x, cy - 8.0, 1.0, 16.0), 0.5, Color::white(0.12 * ease));
    x += 7.0;

    // 4. Voice-Follow Mode Toggle ("Suara" / "Voice") with live audio reactivity
    let voice_w = 92.0;
    let voice_r = Rect::new(x, cy - 13.0, voice_w, 26.0);
    let voice_hit = hits.register(
        "tp_pill_voice",
        voice_r,
        CursorKind::Pointer,
        Some(if is_id {
            "Mode Suara: gulir otomatis saat bicara, berhenti saat diam".to_string()
        } else {
            "Voice Mode: scroll automatically while speaking, pause when silent".to_string()
        }),
        input,
    );
    let voice_active_col = if state.voice_mode && state.playing && state.voice_speaking {
        Color::rgb(52, 211, 153)
    } else if state.voice_mode {
        Color::rgb(96, 165, 250)
    } else {
        Color::white(1.0)
    };
    let voice_bg = if state.voice_mode {
        voice_active_col.with_alpha(if voice_hit.hovered { 0.28 } else { 0.20 } * ease)
    } else {
        Color::white(if voice_hit.hovered { 0.13 } else { 0.05 } * ease)
    };
    d2d.fill_rounded_rect(voice_r, 13.0, voice_bg);
    if state.voice_mode {
        d2d.stroke_rounded_rect(voice_r, 13.0, 0.95, voice_active_col.with_alpha(0.55 * ease));
    }
    d2d.draw_icon(
        if state.voice_mode { IconId::Mic } else { IconId::MicOff },
        Rect::new(voice_r.x + 9.0, cy - 6.0, 12.0, 12.0),
        if state.voice_mode {
            voice_active_col.with_alpha(0.98 * ease)
        } else {
            Color::white(0.68 * ease)
        },
        1.8,
        1.0,
    );
    d2d.draw_text(
        if is_id { "Suara" } else { "Voice" },
        Rect::new(voice_r.x + 23.0, voice_r.y, 44.0, voice_r.h),
        &TextStyle::default()
            .size(10.5)
            .semibold()
            .color(Color::white(if state.voice_mode { 0.96 } else { 0.72 } * ease))
            .center()
            .vcenter()
            .nowrap(),
    );
    // Mini 5-bar shared reactive voice spectrum on right end of Voice pill
    if state.voice_mode {
        let lvl = if state.playing { state.voice_rms } else { 0.0 };
        let rms5 = if state.playing && state.voice_speaking {
            [
                (lvl * 0.62).clamp(0.0, 1.0),
                (lvl * 0.90).clamp(0.0, 1.0),
                lvl.clamp(0.0, 1.0),
                (lvl * 0.84).clamp(0.0, 1.0),
                (lvl * 0.56).clamp(0.0, 1.0),
            ]
        } else {
            [lvl * 0.25; 5]
        };
        let spec_r = Rect::new(voice_r.right() - 25.0, cy - 6.0, 20.0, 12.0);
        crate::ui::widgets::draw_mic_spectrum(
            d2d,
            spec_r,
            &rms5,
            state.playing,
            voice_active_col.with_alpha(ease),
        );
    }
    if voice_hit.clicked {
        state.voice_mode = !state.voice_mode;
        state.persist_settings(store, ui, false);
        state.ensure_mic_state(true);
    }
    x = voice_r.right() + 6.0;

    // Divider 3
    d2d.fill_rounded_rect(Rect::new(x, cy - 8.0, 1.0, 16.0), 0.5, Color::white(0.12 * ease));
    x += 6.0;

    // 5. Font Size A- / A+
    let fm_r = Rect::new(x, cy - 11.0, 24.0, 22.0);
    let fm_h = hits.register(
        "tp_font_minus",
        fm_r,
        CursorKind::Pointer,
        Some(if is_id { "Kecilkan teks" } else { "Smaller text" }.to_string()),
        input,
    );
    if fm_h.hovered {
        d2d.fill_rounded_rect(fm_r, 8.0, Color::white(0.12 * ease));
    }
    d2d.draw_text(
        "A-",
        fm_r,
        &TextStyle::default()
            .size(9.5)
            .semibold()
            .color(Color::white(0.80 * ease))
            .center()
            .vcenter(),
    );
    if fm_h.clicked {
        state.font_size = (state.font_size - 2.0).clamp(FONT_MIN, FONT_MAX);
        state.persist_settings(store, ui, false);
    }

    let fp_r = Rect::new(fm_r.right() + 2.0, cy - 11.0, 24.0, 22.0);
    let fp_h = hits.register(
        "tp_font_plus",
        fp_r,
        CursorKind::Pointer,
        Some(if is_id { "Besarkan teks" } else { "Larger text" }.to_string()),
        input,
    );
    if fp_h.hovered {
        d2d.fill_rounded_rect(fp_r, 8.0, Color::white(0.12 * ease));
    }
    d2d.draw_text(
        "A+",
        fp_r,
        &TextStyle::default()
            .size(10.5)
            .bold()
            .color(Color::white(0.90 * ease))
            .center()
            .vcenter(),
    );
    if fp_h.clicked {
        state.font_size = (state.font_size + 2.0).clamp(FONT_MIN, FONT_MAX);
        state.persist_settings(store, ui, false);
    }

    // 6. Edit Script Toggle (far right of pill)
    let edit_r = Rect::new(pill_r.right() - 32.0, cy - 13.0, 26.0, 26.0);
    let edit_col = if state.editing {
        accent.with_alpha(0.96 * ease)
    } else {
        Color::white(0.84 * ease)
    };
    if draw_icon_btn(
        d2d,
        hits,
        "tp_pill_edit",
        edit_r,
        if state.editing { IconId::Check } else { IconId::Edit },
        13.5,
        edit_col,
        Color::white(if state.editing { 0.18 } else { 0.12 }),
        Some(if state.editing {
            if is_id { "Simpan naskah" } else { "Save script" }
        } else if is_id {
            "Edit naskah"
        } else {
            "Edit script"
        }),
        input,
    ) {
        if state.editing {
            state.editing = false;
            hits.focused_input = None;
            state.persist_settings(store, ui, true);
        } else {
            state.playing = false;
            state.editing = true;
            hits.focused_input = Some("input:teleprompter_script".to_string());
            state.ensure_mic_state(true);
        }
    }

    pill_r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_gate_triggers_on_quiet_speech_holds_pause_and_stops_on_silence() {
        let mut floor = 0.0028;
        let mut last_speech = 0;

        // Ambient quiet room stays paused
        assert!(!update_voice_gate(0.0020, false, 1000, &mut floor, &mut last_speech));

        // Normal/quiet laptop speech (0.0065 RMS) opens gate immediately
        assert!(update_voice_gate(0.0065, false, 1100, &mut floor, &mut last_speech));
        assert_eq!(last_speech, 1100);

        // Soft trailing syllable (0.0038 RMS) keeps gate open via hysteresis
        assert!(update_voice_gate(0.0038, true, 1250, &mut floor, &mut last_speech));
        assert_eq!(last_speech, 1250);

        // Brief 450ms pause between words keeps scrolling smoothly (hang-time 680ms)
        assert!(update_voice_gate(0.0015, true, 1700, &mut floor, &mut last_speech));

        // Sustained silence beyond hang-time stops scrolling
        assert!(!update_voice_gate(0.0015, true, 2050, &mut floor, &mut last_speech));
    }

    #[test]
    fn scroll_velocity_ramps_smoothly_up_and_down() {
        let v1 = step_scroll_velocity(0.0, 48.0, 0.016);
        assert!(v1 > 0.0 && v1 < 48.0);
        let v2 = step_scroll_velocity(48.0, 0.0, 0.016);
        assert!(v2 > 0.0 && v2 < 48.0);
        let v_settled = step_scroll_velocity(0.1, 0.0, 0.016);
        assert_eq!(v_settled, 0.0);
    }
}
