use crate::backend::{audio_out, smtc};
use crate::backend::store::StoreManager;
use crate::events::{AudioDeviceKind, AudioOutputSnapshot, SmtcSessionInfo, UiSender};
use crate::logic::lyrics::LyricsState;
use crate::state::Settings;
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::widgets::{
    draw_frost_card, draw_icon_btn, draw_pill_btn, CursorKind, HitRegistry, ScrollState, UiInput,
};
use serde_json::{Map, Value};

#[derive(Default)]
pub struct MusicTabState {
    pub lyr_scroll: ScrollState,
    pub manual_scroll_until_ms: u64,
    pub last_idx: i32,
    pub scrub_frac: Option<f32>,
    pub audio_picker_open: bool,
    pub picker_anim: f32,
    pub art_expanded: bool,
    pub art_expand_anim: f32,
    pub audio_snapshot: AudioOutputSnapshot,
    pub audio_scroll: ScrollState,
    pub vol_scrub: Option<f32>,
    pub last_vol_send_ms: u64,
}

impl MusicTabState {
    pub fn step_art_expand(&mut self, dt: f32) {
        let art_target = if self.art_expanded { 1.0 } else { 0.0 };
        let art_k = (1.0 - (-12.5 * dt.max(0.001)).exp()).clamp(0.06, 1.0);
        self.art_expand_anim += (art_target - self.art_expand_anim) * art_k;
        if (art_target - self.art_expand_anim).abs() < 0.003 {
            self.art_expand_anim = art_target;
        }
    }

    pub fn is_animating(&self) -> bool {
        let art_t = if self.art_expanded { 1.0 } else { 0.0 };
        let pk_t = if self.audio_picker_open { 1.0 } else { 0.0 };
        (art_t - self.art_expand_anim).abs() > 0.004 || (pk_t - self.picker_anim).abs() > 0.004
    }
}

/// Renders the FULL-BLEED left-side expanded album artwork directly inside the shell clip (behind the
/// top bar & controls), fading its true alpha channel smoothly rightward into the lyrics background
/// via Direct2D's linear opacity mask — zero box border, zero frame, zero dark seam.
pub fn draw_music_expanded_backdrop(
    d2d: &mut D2dEngine,
    notch_rect: Rect,
    media: Option<&SmtcSessionInfo>,
    accent: Color,
    state: &MusicTabState,
    tab_alpha: f32,
) {
    if state.audio_picker_open {
        return;
    }
    let exp = state.art_expand_anim.clamp(0.0, 1.0);
    if exp <= 0.02 {
        return;
    }
    let Some(m) = media.filter(|s| !s.title.is_empty()) else {
        return;
    };

    let exp_ease = (1.0 - (1.0 - exp).powi(3)) * tab_alpha.clamp(0.0, 1.0);
    if exp_ease <= 0.01 {
        return;
    }

    let tint = m
        .accent_tint
        .map(|(r, g, b)| Color::rgb(r, g, b))
        .unwrap_or(accent);

    // Compact full-bleed left canvas flush against notch top, left, and bottom, fading smoothly into lyrics
    let hero_w = (notch_rect.w * 0.52).clamp(264.0, 340.0);
    let hero_r = Rect::new(notch_rect.x, notch_rect.y, hero_w, notch_rect.h);

    let pushed_mask = d2d.push_linear_alpha_mask_layer(
        hero_r,
        (hero_r.x + hero_r.w * 0.40, hero_r.center_y()),
        (hero_r.right(), hero_r.center_y()),
        &[
            (0.0, exp_ease),
            (0.32, 0.88 * exp_ease),
            (0.62, 0.42 * exp_ease),
            (0.84, 0.11 * exp_ease),
            (1.0, 0.0),
        ],
    );

    if let Some(thumb) = m.thumbnail_bytes.as_deref().filter(|b| !b.is_empty()) {
        let key = format!("smtc_hd:{}:{}:{}", m.artist, m.album, thumb.len());
        d2d.draw_image_bytes_hd(&key, thumb, hero_r, 0.0, 1.0, true);
    } else {
        d2d.fill_linear_rounded_rect(
            hero_r,
            0.0,
            (hero_r.x, hero_r.y),
            (hero_r.right(), hero_r.bottom()),
            &[
                (0.0, tint.with_alpha(0.34)),
                (1.0, Color::rgba(14, 15, 22, 0.92)),
            ],
        );
    }

    // Soft top scrim behind Notch top bar icons so navigation stays razor-sharp over bright covers
    let top_scrim = Rect::new(hero_r.x, hero_r.y, hero_r.w, 46.0);
    d2d.fill_linear_rounded_rect(
        top_scrim,
        0.0,
        (top_scrim.x, top_scrim.y),
        (top_scrim.x, top_scrim.bottom()),
        &[
            (0.0, Color::rgba(5, 6, 9, 0.72)),
            (0.55, Color::rgba(5, 6, 9, 0.30)),
            (1.0, Color::rgba(5, 6, 9, 0.0)),
        ],
    );

    // Lush Apple Music bottom atmospheric scrim (Foto 3 style) for Title, Artist, Seek, & Controls
    // Drawn INSIDE the alpha mask so it dissolves smoothly rightward into the lyrics too!
    let (tr, tg, tb) = m.accent_tint.unwrap_or((18, 22, 28));
    let scrim_base = Color::rgb(
        ((tr as f32) * 0.24).min(52.0) as u8,
        ((tg as f32) * 0.24).min(52.0) as u8,
        ((tb as f32) * 0.24).min(52.0) as u8,
    );
    let bot_scrim = Rect::new(
        hero_r.x,
        hero_r.y + hero_r.h * 0.28,
        hero_r.w,
        hero_r.h * 0.72 + 2.0,
    );
    d2d.fill_linear_rounded_rect(
        bot_scrim,
        0.0,
        (bot_scrim.x, bot_scrim.y),
        (bot_scrim.x, bot_scrim.bottom()),
        &[
            (0.0, scrim_base.with_alpha(0.0)),
            (0.34, scrim_base.with_alpha(0.34)),
            (0.64, scrim_base.with_alpha(0.76)),
            (0.88, Color::rgba(7, 8, 12, 0.88)),
            (1.0, Color::rgba(5, 6, 9, 0.94)),
        ],
    );

    if pushed_mask {
        d2d.pop_layer();
    }
}

/// Draws a crisp circular app-origin badge (Spotify, YouTube Music, YouTube, Apple Music,
/// SoundCloud, Browser) overlapping the corner of album art.
pub fn draw_media_source_badge(
    d2d: &mut D2dEngine,
    cx: f32,
    cy: f32,
    radius: f32,
    source_service: &str,
) {
    if source_service.is_empty() || radius < 4.0 {
        return;
    }
    // Crisp dark halo so the badge stays unmistakable on bright album covers
    d2d.fill_circle(cx, cy, radius + 1.8, Color::rgba(5, 5, 8, 0.92));

    match source_service {
        "spotify" => {
            d2d.fill_circle(cx, cy, radius, Color::rgb(30, 215, 96));
            let ink = Color::rgba(8, 12, 10, 0.94);
            // Three curved Spotify sound-wave arcs (slightly tilted upward-left)
            d2d.stroke_quad_bezier(
                (cx - radius * 0.50, cy - radius * 0.24),
                (cx + radius * 0.04, cy - radius * 0.44),
                (cx + radius * 0.52, cy - radius * 0.14),
                (radius * 0.17).max(1.25),
                ink,
            );
            d2d.stroke_quad_bezier(
                (cx - radius * 0.42, cy + radius * 0.04),
                (cx + radius * 0.03, cy - radius * 0.13),
                (cx + radius * 0.43, cy + radius * 0.11),
                (radius * 0.15).max(1.15),
                ink,
            );
            d2d.stroke_quad_bezier(
                (cx - radius * 0.33, cy + radius * 0.30),
                (cx + radius * 0.02, cy + radius * 0.16),
                (cx + radius * 0.34, cy + radius * 0.35),
                (radius * 0.13).max(1.05),
                ink,
            );
        }
        "youtube_music" => {
            d2d.fill_circle(cx, cy, radius, Color::rgb(255, 0, 51));
            d2d.stroke_circle(
                cx,
                cy,
                radius * 0.60,
                (radius * 0.12).max(1.0),
                Color::white(0.95),
            );
            let px = cx + radius * 0.06;
            d2d.fill_triangle(
                (px - radius * 0.23, cy - radius * 0.26),
                (px + radius * 0.29, cy),
                (px - radius * 0.23, cy + radius * 0.26),
                Color::white(0.98),
            );
        }
        "youtube" => {
            d2d.fill_circle(cx, cy, radius, Color::rgb(255, 0, 0));
            let px = cx + radius * 0.07;
            d2d.fill_triangle(
                (px - radius * 0.28, cy - radius * 0.32),
                (px + radius * 0.36, cy),
                (px - radius * 0.28, cy + radius * 0.32),
                Color::white(0.98),
            );
        }
        "apple_music" => {
            d2d.fill_circle(cx, cy, radius, Color::rgb(250, 36, 60));
            let s = radius * 1.15;
            d2d.draw_icon(
                IconId::Music,
                Rect::new(cx - s * 0.5, cy - s * 0.5, s, s),
                Color::white(0.98),
                2.0,
                1.0,
            );
        }
        "soundcloud" => {
            d2d.fill_circle(cx, cy, radius, Color::rgb(255, 85, 0));
            let s = radius * 1.24;
            d2d.draw_icon(
                IconId::Cloud,
                Rect::new(cx - s * 0.5, cy - s * 0.5, s, s),
                Color::white(0.98),
                2.0,
                1.0,
            );
        }
        _ => {
            d2d.fill_circle(cx, cy, radius, Color::rgb(36, 42, 56));
            d2d.stroke_circle(cx, cy, radius, 1.0, Color::white(0.24));
            let s = radius * 1.15;
            d2d.draw_icon(
                IconId::Globe,
                Rect::new(cx - s * 0.5, cy - s * 0.5, s, s),
                Color::white(0.92),
                1.8,
                1.0,
            );
        }
    }
}

pub fn target_music_size(
    d2d: &mut D2dEngine,
    media: Option<&SmtcSessionInfo>,
    lyrics: &LyricsState,
    state: &MusicTabState,
) -> (f32, f32) {
    if state.audio_picker_open {
        let rows = state.audio_snapshot.devices.len().clamp(2, 4) as f32;
        let h = (96.0 + rows * 50.0).clamp(196.0, 296.0);
        return (540.0, h);
    }

    let has_song = media.map(|m| !m.title.is_empty()).unwrap_or(false);
    let expanded_h = if has_song && state.art_expanded {
        220.0
    } else {
        196.0
    };
    if !has_song || lyrics.status != "synced" || lyrics.lines.is_empty() {
        return (if has_song && state.art_expanded { 540.0 } else { 580.0 }, expanded_h);
    }

    let len = lyrics.lines.len();
    let center = if lyrics.cur_idx >= 0 {
        (lyrics.cur_idx as usize).min(len - 1)
    } else {
        0
    };
    let start = center.saturating_sub(1);
    let end = (center + 3).min(len - 1);

    let active_st = TextStyle::default().size(15.5).bold().nowrap();
    let other_st = TextStyle::default().size(13.5).medium().nowrap();

    let mut max_line_w = 0.0f32;
    for (idx, line) in lyrics.lines.iter().enumerate().take(end + 1).skip(start) {
        let txt = line.text.trim();
        if txt.is_empty() {
            continue;
        }
        // Pre-measure both current AND upcoming lyric at active bold size so the shell
        // expands smoothly ahead of transitions without clipping active bold glyphs.
        let is_active_or_next =
            lyrics.cur_idx >= 0 && (idx == center || idx == (center + 1).min(len - 1));
        let st = if is_active_or_next {
            &active_st
        } else {
            &other_st
        };
        let (tw, _) = d2d.measure_text(txt, 2000.0, st);
        if tw > max_line_w {
            max_line_w = tw;
        }
    }

    let base_w = if state.art_expanded { 306.0 } else { 318.0 };
    let min_w = if state.art_expanded { 540.0 } else { 580.0 };
    let max_w = if state.art_expanded { 820.0 } else { 920.0 };
    let target_w = (base_w + max_line_w).clamp(min_w, max_w);
    (target_w, expanded_h)
}

fn draw_marquee_text(
    d2d: &mut D2dEngine,
    text: &str,
    rect: Rect,
    style: &TextStyle,
    now_ms: u64,
) {
    let mut single = style.clone();
    single.nowrap = true;
    single.ellipsis = false;
    let (tw, _) = d2d.measure_text(text, 2400.0, &single);
    if tw <= rect.w + 1.0 {
        d2d.draw_text(text, rect, &single);
        return;
    }
    // Smooth ping-pong marquee so long track titles & artists never clip into "..."
    let overflow = (tw - rect.w + 6.0).max(0.0);
    let t_pause_start = 1.8_f32;
    let t_fwd = (overflow / 26.0).max(0.6);
    let t_pause_end = 1.4_f32;
    let t_rev = (overflow / 52.0).max(0.4);
    let cycle = t_pause_start + t_fwd + t_pause_end + t_rev;
    let phase = ((now_ms as f64 / 1000.0) % (cycle as f64)) as f32;
    let ease = |p: f32| -> f32 {
        let p = p.clamp(0.0, 1.0);
        if p < 0.5 {
            4.0 * p * p * p
        } else {
            1.0 - (-2.0 * p + 2.0).powi(3) * 0.5
        }
    };
    let prog = if phase < t_pause_start {
        0.0
    } else if phase < t_pause_start + t_fwd {
        ease((phase - t_pause_start) / t_fwd)
    } else if phase < t_pause_start + t_fwd + t_pause_end {
        1.0
    } else {
        1.0 - ease((phase - (t_pause_start + t_fwd + t_pause_end)) / t_rev)
    };
    let offset = overflow * prog;
    d2d.push_clip_rect(rect);
    d2d.draw_text(
        text,
        Rect::new(rect.x - offset, rect.y, tw + 16.0, rect.h),
        &single,
    );
    d2d.pop_clip_rect();
}

/// Renders a synced lyric line cleanly with zero `...` ellipsis truncation:
/// scales gently down for long lines and wraps cleanly into 2 tight lines if needed.
fn draw_lyric_line(d2d: &mut D2dEngine, txt: &str, lr: Rect, is_cur: bool, col: Color) {
    let candidates: &[f32] = if is_cur {
        &[15.5, 14.2, 13.0, 12.0]
    } else {
        &[13.5, 12.2, 11.2]
    };
    for &sz in candidates {
        let st = if is_cur {
            TextStyle::default()
                .size(sz)
                .bold()
                .color(col)
                .vcenter()
                .nowrap()
        } else {
            TextStyle::default()
                .size(sz)
                .medium()
                .color(col)
                .vcenter()
                .nowrap()
        };
        let (tw, _) = d2d.measure_text(txt, 2400.0, &st);
        if tw <= lr.w - 2.0 {
            d2d.draw_text(txt, lr, &st);
            return;
        }
    }
    // Extra-long lyric line: wrap cleanly without ellipsis truncation
    let wrap_st = if is_cur {
        TextStyle::default()
            .size(11.8)
            .semibold()
            .color(col)
            .line_height(14.5)
            .vcenter()
    } else {
        TextStyle::default()
            .size(10.8)
            .medium()
            .color(col)
            .line_height(13.5)
            .vcenter()
    };
    d2d.draw_text(txt, lr, &wrap_st);
}

fn fmt_mmss(ms: u64) -> String {
    let sec = ms / 1000;
    format!("{}:{:02}", sec / 60, sec % 60)
}

fn fmt_remaining(cur_ms: u64, dur_ms: u64) -> String {
    if dur_ms == 0 {
        "-:--".to_string()
    } else {
        let rem_sec = dur_ms.saturating_sub(cur_ms) / 1000;
        format!("-{}:{:02}", rem_sec / 60, rem_sec % 60)
    }
}

fn draw_three_dots(d2d: &mut D2dEngine, x: f32, cy: f32, active: bool, now_ms: u64) {
    let t = now_ms as f32 / 1000.0;
    for i in 0..3 {
        let pulse = if active {
            0.35 + ((t * 3.0 - i as f32 * 0.75).sin() * 0.5 + 0.5) * 0.45
        } else {
            0.38
        };
        d2d.fill_circle(x + i as f32 * 9.0, cy, 2.5, Color::white(pulse));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_audio_output_panel(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    content: Rect,
    state: &mut MusicTabState,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    // Top volume slider bar matching Apple Music / macOS HUD look (Volume icon + white track + % + back button)
    let vol_row = Rect::new(content.x + 2.0, content.y + 4.0, content.w - 4.0, 28.0);
    let mute_r = Rect::new(vol_row.x, vol_row.y + 2.0, 24.0, 24.0);
    let mute_col = if state.audio_snapshot.muted {
        Color::rgb(248, 113, 113)
    } else {
        Color::white(0.90)
    };
    if draw_icon_btn(
        d2d,
        hits,
        "music_audio_mute",
        mute_r,
        IconId::Volume,
        15.0,
        mute_col,
        Color::white(0.10),
        Some(if state.audio_snapshot.muted {
            "Unmute audio"
        } else {
            "Mute audio"
        }),
        input,
    ) {
        state.audio_snapshot.muted = !state.audio_snapshot.muted;
        audio_out::toggle_mute_and_refresh(rt, ui);
    }

    let back_r = Rect::new(vol_row.right() - 28.0, vol_row.y, 28.0, 28.0);
    let back_hit = hits.register(
        "music_audio_close",
        back_r,
        CursorKind::Pointer,
        Some("Back to music player".to_string()),
        input,
    );
    d2d.fill_circle(
        back_r.center_x(),
        back_r.center_y(),
        13.5,
        Color::white(if back_hit.hovered { 0.24 } else { 0.14 }),
    );
    d2d.fill_circle(
        back_r.center_x(),
        back_r.center_y(),
        9.5,
        Color::white(if back_hit.hovered { 1.0 } else { 0.92 }),
    );
    if back_hit.hovered {
        d2d.draw_icon(
            IconId::Music,
            Rect::new(back_r.center_x() - 5.5, back_r.center_y() - 5.5, 11.0, 11.0),
            Color::black(0.88),
            2.0,
            1.0,
        );
    }
    if back_hit.clicked {
        state.audio_picker_open = false;
        state.vol_scrub = None;
        return;
    }

    let pct_r = Rect::new(back_r.x - 42.0, vol_row.y, 36.0, 28.0);
    let slider_x = mute_r.right() + 10.0;
    let slider_w = (pct_r.x - 10.0 - slider_x).max(60.0);
    let slider_hit_r = Rect::new(slider_x, vol_row.y + 4.0, slider_w, 20.0);
    let sl_h = hits.register("music_audio_vol", slider_hit_r, CursorKind::Pointer, None, input);

    if sl_h.down || (state.vol_scrub.is_some() && input.left_down) {
        let f = ((input.mouse_x - slider_x) / slider_w).clamp(0.0, 1.0);
        state.vol_scrub = Some(f);
        state.audio_snapshot.volume_pct = (f * 100.0).round() as u8;
        if f > 0.01 {
            state.audio_snapshot.muted = false;
        }
        if input.now_ms.saturating_sub(state.last_vol_send_ms) >= 65 {
            state.last_vol_send_ms = input.now_ms;
            audio_out::set_volume_and_refresh(rt, ui, f);
        }
    } else if let Some(f) = state.vol_scrub.take() {
        state.audio_snapshot.volume_pct = (f * 100.0).round() as u8;
        audio_out::set_volume_and_refresh(rt, ui, f);
    } else if sl_h.clicked {
        let f = ((input.mouse_x - slider_x) / slider_w).clamp(0.0, 1.0);
        state.audio_snapshot.volume_pct = (f * 100.0).round() as u8;
        if f > 0.01 {
            state.audio_snapshot.muted = false;
        }
        audio_out::set_volume_and_refresh(rt, ui, f);
    }

    let vol_frac = state
        .vol_scrub
        .unwrap_or_else(|| (state.audio_snapshot.volume_pct as f32 / 100.0).clamp(0.0, 1.0));
    d2d.fill_rounded_rect(
        Rect::new(slider_x, slider_hit_r.center_y() - 2.0, slider_w, 4.0),
        2.0,
        Color::white(0.20),
    );
    if vol_frac > 0.005 {
        d2d.fill_rounded_rect(
            Rect::new(slider_x, slider_hit_r.center_y() - 2.0, slider_w * vol_frac, 4.0),
            2.0,
            if state.audio_snapshot.muted {
                Color::white(0.42)
            } else {
                Color::white(0.95)
            },
        );
    }
    if sl_h.hovered || state.vol_scrub.is_some() {
        d2d.fill_circle(
            slider_x + slider_w * vol_frac,
            slider_hit_r.center_y(),
            5.2,
            Color::white(0.98),
        );
    }

    let pct_label = if state.audio_snapshot.muted {
        "Mute".to_string()
    } else {
        format!("{}%", state.audio_snapshot.volume_pct)
    };
    d2d.draw_text(
        &pct_label,
        pct_r,
        &TextStyle::default()
            .size(11.0)
            .medium()
            .color(Color::white(0.76))
            .right()
            .vcenter(),
    );

    // Output devices list
    let list_r = Rect::new(
        content.x,
        vol_row.bottom() + 8.0,
        content.w,
        (content.bottom() - (vol_row.bottom() + 8.0)).max(56.0),
    );
    if state.audio_snapshot.devices.is_empty() {
        d2d.draw_text(
            "Scanning audio output devices...",
            list_r,
            &TextStyle::default()
                .size(12.0)
                .color(Color::white(0.50))
                .center()
                .vcenter(),
        );
        return;
    }

    let row_h = 48.0;
    let total_h = state.audio_snapshot.devices.len() as f32 * row_h;
    state.audio_scroll.update_bounds(list_r.h, total_h, input);
    state.audio_scroll.handle_wheel(list_r, false, input);

    d2d.push_clip_rect(list_r);
    hits.push_clip(list_r);
    let mut y = list_r.y - state.audio_scroll.offset;
    let mut clicked_id: Option<String> = None;

    for (idx, dev) in state.audio_snapshot.devices.iter().enumerate() {
        let rr = Rect::new(list_r.x, y, list_r.w - 6.0, row_h - 2.0);
        if rr.bottom() >= list_r.y && rr.y <= list_r.bottom() {
            let rh = hits.register(
                format!("music_audio_dev_{}", idx),
                rr,
                CursorKind::Pointer,
                Some("Set as default audio output".to_string()),
                input,
            );
            let bg_a = if rh.hovered {
                0.10
            } else if dev.is_default {
                0.05
            } else {
                0.0
            };
            if bg_a > 0.0 {
                d2d.fill_rounded_rect(rr, 10.0, Color::white(bg_a));
            }
            let icon = match dev.kind {
                AudioDeviceKind::Bluetooth | AudioDeviceKind::Headphones => IconId::Headphones,
                AudioDeviceKind::Monitor => IconId::Monitor,
                AudioDeviceKind::Speaker => IconId::Volume,
            };
            d2d.draw_icon(
                icon,
                Rect::new(rr.x + 10.0, rr.center_y() - 9.0, 18.0, 18.0),
                Color::white(if dev.is_default { 0.96 } else { 0.72 }),
                1.9,
                1.0,
            );

            let tx = rr.x + 38.0;
            let tw = (rr.w - 72.0).max(80.0);
            d2d.draw_text(
                &dev.title,
                Rect::new(tx, rr.y + 6.0, tw, 18.0),
                &TextStyle::default()
                    .size(12.5)
                    .semibold()
                    .color(Color::white(0.96))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                &dev.subtitle,
                Rect::new(tx, rr.y + 24.0, tw, 15.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(Color::white(0.48))
                    .vcenter()
                    .ellipsis(),
            );

            if dev.is_default {
                d2d.draw_icon(
                    IconId::Check,
                    Rect::new(rr.right() - 24.0, rr.center_y() - 7.0, 14.0, 14.0),
                    Color::white(0.94),
                    2.2,
                    1.0,
                );
            }
            if rh.clicked {
                clicked_id = Some(dev.id.clone());
            }
        }
        y += row_h;
    }

    if let Some(id) = clicked_id {
        for d in &mut state.audio_snapshot.devices {
            d.is_default = d.id == id;
        }
        audio_out::select_device_and_refresh(rt, ui, &id);
    }

    hits.pop_clip();
    d2d.pop_clip_rect();
    state.audio_scroll.draw_v_bar(d2d, list_r, input);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_music(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    settings: &Settings,
    media: Option<&SmtcSessionInfo>,
    lyrics: &mut LyricsState,
    accent: Color,
    state: &mut MusicTabState,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    let content = Rect::new(
        notch_rect.x + 16.0,
        notch_rect.y + 38.0,
        notch_rect.w - 32.0,
        (notch_rect.h - 48.0).max(96.0),
    );

    let pk_target = if state.audio_picker_open { 1.0 } else { 0.0 };
    let pk_k = (1.0 - (-14.0 * input.dt.max(0.001)).exp()).clamp(0.06, 1.0);
    state.picker_anim += (pk_target - state.picker_anim) * pk_k;
    if (pk_target - state.picker_anim).abs() < 0.002 {
        state.picker_anim = pk_target;
    }

    if state.audio_picker_open {
        let ease = 1.0 - (1.0 - state.picker_anim).powi(3);
        let anim_r = Rect::new(
            content.x,
            content.y + (1.0 - ease) * 8.0,
            content.w,
            content.h,
        );
        let pushed = d2d.push_opacity_layer(content, ease.max(0.04));
        draw_audio_output_panel(d2d, hits, anim_r, state, ui, rt, input);
        if pushed {
            d2d.pop_layer();
        }
        return;
    }

    let Some(m) = media.filter(|s| !s.title.is_empty()) else {
        draw_frost_card(d2d, content, false, None);
        d2d.draw_icon(
            IconId::Music,
            Rect::new(content.center_x() - 16.0, content.center_y() - 34.0, 32.0, 32.0),
            Color::white(0.28),
            1.6,
            1.0,
        );
        d2d.draw_text(
            "No media currently playing",
            Rect::new(content.x + 20.0, content.center_y() + 2.0, content.w - 40.0, 22.0),
            &TextStyle::default()
                .size(12.0)
                .color(Color::white(0.45))
                .center(),
        );
        if draw_pill_btn(
            d2d,
            hits,
            "music_empty_audio_out",
            Rect::new(content.center_x() - 56.0, content.center_y() + 28.0, 112.0, 22.0),
            "Output Audio",
            false,
            Some(accent),
            input,
        ) {
            state.audio_picker_open = true;
            audio_out::refresh_outputs_async(rt, ui);
        }
        return;
    };

    let tint = m
        .accent_tint
        .map(|(r, g, b)| Color::rgb(r, g, b))
        .unwrap_or(accent);

    let exp = state.art_expand_anim.clamp(0.0, 1.0);
    let exp_ease = 1.0 - (1.0 - exp).powi(3);

    let compact_left_w = 222.0_f32.min((content.w * 0.44).max(176.0));
    let expanded_left_w = 222.0_f32.min((content.w * 0.43).max(196.0));
    let left_w = compact_left_w + (expanded_left_w - compact_left_w) * exp_ease;
    let left = Rect::new(content.x, content.y, left_w, content.h);
    let right_gap = 24.0 - 4.0 * exp_ease;
    let right = Rect::new(
        left.right() + right_gap,
        content.y,
        (content.right() - (left.right() + right_gap)).max(120.0),
        content.h,
    );

    let eff_dur_ms = if m.duration_sec > 1.0 {
        (m.duration_sec * 1000.0) as u64
    } else if lyrics.dur_ms > 1000 {
        lyrics.dur_ms
    } else {
        lyrics
            .lines
            .last()
            .map(|l| l.t_ms.saturating_add(4_000))
            .unwrap_or(0)
    };
    let live_cur_ms = lyrics.cur_ms();
    let cur_ms = if eff_dur_ms > 0 {
        live_cur_ms.min(eff_dur_ms)
    } else {
        live_cur_ms
    };

    let (prog_y, ctrl_y, sb_left, sb_w, time_left, time_right_x) = if exp_ease > 0.35 {
        // Full-bleed cover artwork is already painted seamlessly by `draw_music_expanded_backdrop`
        // directly behind the top bar and fading into the lyrics with zero box border.
        // Here we render only the interactive collapse zone, source badge, and overlaid Foto-3 controls.
        let collapse_h = (content.h - 110.0).max(46.0);
        let collapse_r = Rect::new(notch_rect.x, content.y, left_w + 18.0, collapse_h);
        let collapse_hit = hits.register(
            "music_art_toggle",
            collapse_r,
            CursorKind::Pointer,
            None,
            input,
        );
        if collapse_hit.hovered {
            let hint_r = Rect::new(content.x + left_w * 0.5 - 31.0, content.y + 4.0, 62.0, 20.0);
            d2d.fill_rounded_rect(hint_r, 10.0, Color::rgba(6, 7, 10, 0.58));
            d2d.stroke_rounded_rect(hint_r, 10.0, 0.9, Color::white(0.20));
            d2d.draw_text(
                "Perkecil",
                hint_r,
                &TextStyle::default()
                    .size(9.5)
                    .medium()
                    .color(Color::white(0.94))
                    .center()
                    .vcenter(),
            );
        }
        if collapse_hit.clicked {
            state.art_expanded = false;
        }

        // Source app badge (Spotify / YouTube Music / YouTube) floating cleanly at top-left
        draw_media_source_badge(
            d2d,
            content.x + 12.0,
            content.y + 12.0,
            10.5,
            &m.source_service,
        );

        // Overlaid Title, Artist & Equalizer floating over the lower artwork gradient (Foto 3 style)
        let inner_x = content.x;
        let inner_w = left_w;
        let title_y = content.bottom() - 96.0;
        draw_marquee_text(
            d2d,
            &m.title,
            Rect::new(inner_x, title_y, (inner_w - 26.0).max(80.0), 21.0),
            &TextStyle::default()
                .size(15.0)
                .bold()
                .color(Color::white(0.98 * exp_ease))
                .vcenter(),
            input.now_ms,
        );

        // Compact 4-bar equalizer aligned right of Title
        let eq_base_y = title_y + 16.0;
        let eq_x0 = inner_x + inner_w - 18.0;
        let t = input.now_ms as f32 / 1000.0;
        let eq_col = if m.is_playing {
            Color::white(0.92 * exp_ease)
        } else {
            Color::white(0.45 * exp_ease)
        };
        for (i, period) in [(0, 0.82f32), (1, 1.12), (2, 0.72), (3, 0.98)] {
            let h = if m.is_playing {
                let osc = ((t / period) * std::f32::consts::TAU + i as f32 * 1.25).sin() * 0.5 + 0.5;
                3.5 + osc * 7.5
            } else {
                match i {
                    0 => 4.0,
                    1 => 6.0,
                    2 => 4.5,
                    _ => 3.5,
                }
            };
            d2d.fill_rounded_rect(Rect::new(eq_x0 + i as f32 * 4.2, eq_base_y - h, 2.1, h), 1.0, eq_col);
        }

        let artist_txt = if m.artist.is_empty() {
            if m.album.is_empty() { "Media" } else { &m.album }
        } else {
            &m.artist
        };
        draw_marquee_text(
            d2d,
            artist_txt,
            Rect::new(inner_x, title_y + 22.0, inner_w, 16.0),
            &TextStyle::default()
                .size(11.5)
                .medium()
                .color(Color::white(0.80 * exp_ease))
                .vcenter(),
            input.now_ms,
        );

        let p_y = title_y + 39.0;
        let c_y = (content.bottom() - 30.0).max(p_y + 20.0);
        (
            p_y,
            c_y,
            inner_x + 34.0,
            (inner_w - 74.0).max(40.0),
            inner_x,
            inner_x + inner_w - 38.0,
        )
    } else {
        // Compact View (Foto 4 layout) + Source App Badge on bottom-right corner of cover art
        let art_size = 58.0;
        let art_r = Rect::new(left.x, left.y + 2.0, art_size, art_size);
        let art_hit = hits.register(
            "music_art_toggle",
            art_r,
            CursorKind::Pointer,
            Some("Perbesar sampul album".to_string()),
            input,
        );
        if let Some(thumb) = m.thumbnail_bytes.as_deref().filter(|b| !b.is_empty()) {
            let key = format!("smtc:{}:{}:{}", m.artist, m.album, thumb.len());
            d2d.draw_image_bytes(&key, thumb, art_r, 11.0, 1.0, true);
        } else {
            d2d.fill_rounded_rect(art_r, 11.0, Color::white(0.09));
            d2d.draw_icon(IconId::Music, art_r.inset(16.0, 16.0), Color::white(0.65), 1.8, 1.0);
        }
        d2d.stroke_rounded_rect(
            art_r,
            11.0,
            1.0,
            Color::white(if art_hit.hovered { 0.30 } else { 0.10 }),
        );
        draw_media_source_badge(
            d2d,
            art_r.right() - 4.0,
            art_r.bottom() - 4.0,
            9.0,
            &m.source_service,
        );
        if art_hit.clicked {
            state.art_expanded = true;
        }

        let meta_x = art_r.right() + 12.0;
        let meta_w = (left.right() - meta_x).max(60.0);
        draw_marquee_text(
            d2d,
            &m.title,
            Rect::new(meta_x, art_r.y + 1.0, meta_w, 19.0),
            &TextStyle::default()
                .size(13.5)
                .bold()
                .color(Color::white(0.96))
                .vcenter(),
            input.now_ms,
        );
        let artist_txt = if m.artist.is_empty() {
            if m.album.is_empty() { "Media" } else { &m.album }
        } else {
            &m.artist
        };
        draw_marquee_text(
            d2d,
            artist_txt,
            Rect::new(meta_x, art_r.y + 20.0, meta_w, 16.0),
            &TextStyle::default()
                .size(11.0)
                .color(Color::white(0.56))
                .vcenter(),
            input.now_ms,
        );

        // Subtle 4-bar equalizer below Artist
        let eq_base_y = art_r.y + 49.0;
        let t = input.now_ms as f32 / 1000.0;
        let eq_col = if m.is_playing {
            Color::white(0.88)
        } else {
            Color::white(0.42)
        };
        for (i, period) in [(0, 0.82f32), (1, 1.12), (2, 0.72), (3, 0.98)] {
            let h = if m.is_playing {
                let osc = ((t / period) * std::f32::consts::TAU + i as f32 * 1.25).sin() * 0.5 + 0.5;
                3.5 + osc * 7.5
            } else {
                match i {
                    0 => 4.0,
                    1 => 6.0,
                    2 => 4.5,
                    _ => 3.5,
                }
            };
            let bx = meta_x + i as f32 * 4.5;
            d2d.fill_rounded_rect(Rect::new(bx, eq_base_y - h, 2.2, h), 1.1, eq_col);
        }

        let p_y = art_r.bottom() + 14.0;
        let c_y = (p_y + 24.0).min(left.bottom() - 32.0);
        (
            p_y,
            c_y,
            left.x + 36.0,
            (left.w - 78.0).max(40.0),
            left.x,
            left.right() - 40.0,
        )
    };

    // Inline Seek Row: elapsed  [========---]  -remaining
    let sb = Rect::new(sb_left, prog_y, sb_w, 16.0);
    let sb_h = hits.register("music_seek", sb, CursorKind::Pointer, None, input);
    if eff_dur_ms > 0 && (sb_h.down || (state.scrub_frac.is_some() && input.left_down)) {
        let f = ((input.mouse_x - sb.x) / sb.w.max(1.0)).clamp(0.0, 1.0);
        state.scrub_frac = Some(f);
    } else if let Some(f) = state.scrub_frac.take() {
        if eff_dur_ms > 0 {
            let target_ms = (f as f64 * eff_dur_ms as f64) as u64;
            let target_sec = target_ms as f64 / 1000.0;
            lyrics.seek_local(target_ms);
            lyrics.update_active_index(&m.artist, &m.title);
            smtc::seek_and_refresh(rt, ui, target_sec, &m.source_app_id, &m.title);
        }
    } else if sb_h.clicked && eff_dur_ms > 0 {
        let f = ((input.mouse_x - sb.x) / sb.w.max(1.0)).clamp(0.0, 1.0);
        let target_ms = (f as f64 * eff_dur_ms as f64) as u64;
        let target_sec = target_ms as f64 / 1000.0;
        lyrics.seek_local(target_ms);
        lyrics.update_active_index(&m.artist, &m.title);
        smtc::seek_and_refresh(rt, ui, target_sec, &m.source_app_id, &m.title);
    }

    let frac = if let Some(f) = state.scrub_frac {
        f
    } else if eff_dur_ms > 0 {
        (cur_ms as f32 / eff_dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let disp_cur_ms = if let Some(f) = state.scrub_frac {
        (f as f64 * eff_dur_ms as f64) as u64
    } else {
        cur_ms
    };

    d2d.draw_text(
        &fmt_mmss(disp_cur_ms),
        Rect::new(time_left, prog_y, 33.0, 16.0),
        &TextStyle::default()
            .size(10.0)
            .color(Color::white(if exp_ease > 0.35 { 0.72 } else { 0.56 }))
            .vcenter(),
    );
    d2d.fill_rounded_rect(
        Rect::new(sb.x, sb.center_y() - 1.75, sb.w, 3.5),
        1.75,
        Color::white(if exp_ease > 0.35 { 0.28 } else { 0.20 }),
    );
    if frac > 0.001 {
        d2d.fill_rounded_rect(
            Rect::new(sb.x, sb.center_y() - 1.75, sb.w * frac, 3.5),
            1.75,
            Color::white(0.95),
        );
    }
    if sb_h.hovered || state.scrub_frac.is_some() {
        d2d.fill_circle(sb.x + sb.w * frac, sb.center_y(), 4.8, Color::white(0.98));
    }
    d2d.draw_text(
        &fmt_remaining(disp_cur_ms, eff_dur_ms),
        Rect::new(time_right_x, prog_y, 40.0, 16.0),
        &TextStyle::default()
            .size(10.0)
            .color(Color::white(if exp_ease > 0.35 { 0.72 } else { 0.56 }))
            .right()
            .vcenter(),
    );

    // Compact 5-button Transport Row
    let ctrl_x = if exp_ease > 0.35 { time_left } else { left.x };
    let ctrl_w = if exp_ease > 0.35 {
        (time_right_x + 38.0 - time_left).max(160.0)
    } else {
        left.w
    };
    let slot_w = ctrl_w / 5.0;

    // 1. Closed-notch lyrics pill toggle
    let lyr_btn = Rect::new(ctrl_x + slot_w * 0.5 - 15.0, ctrl_y, 30.0, 30.0);
    let lyr_hit = hits.register(
        "music_lyr_closed_toggle",
        lyr_btn,
        CursorKind::Pointer,
        Some(if settings.lyrics_on_closed {
            "Lyrics on closed notch: On".to_string()
        } else {
            "Lyrics on closed notch: Off".to_string()
        }),
        input,
    );
    if settings.lyrics_on_closed || lyr_hit.hovered {
        let bg_a = if settings.lyrics_on_closed {
            if lyr_hit.hovered { 0.28 } else { 0.20 }
        } else {
            0.10
        };
        d2d.fill_circle(lyr_btn.center_x(), lyr_btn.center_y(), 15.0, Color::white(bg_a));
    }
    d2d.draw_icon(
        IconId::Chat,
        Rect::new(lyr_btn.center_x() - 7.0, lyr_btn.center_y() - 7.0, 14.0, 14.0),
        if settings.lyrics_on_closed {
            Color::white(0.96)
        } else {
            Color::white(0.54)
        },
        1.8,
        1.0,
    );
    if lyr_hit.clicked {
        let next = !settings.lyrics_on_closed;
        let mut p = Map::new();
        p.insert("lyricsOnClosed".to_string(), Value::Bool(next));
        store.patch_settings(Some(ui), p);
        store.set(Some(ui), "lyricsOnClosed", Value::Bool(next));
    }

    // 2. Previous track
    let prev_r = Rect::new(ctrl_x + slot_w * 1.5 - 14.0, ctrl_y + 1.0, 28.0, 28.0);
    if draw_icon_btn(
        d2d,
        hits,
        "music_prev",
        prev_r,
        IconId::SkipBack,
        16.0,
        Color::white(0.90),
        Color::white(0.10),
        Some("Previous"),
        input,
    ) {
        smtc::media_key_and_refresh(rt, ui, "prev", &m.source_app_id, &m.title);
    }

    // 3. Play / Pause
    let pp_r = Rect::new(ctrl_x + slot_w * 2.5 - 16.0, ctrl_y - 1.0, 32.0, 32.0);
    if draw_icon_btn(
        d2d,
        hits,
        "music_pp",
        pp_r,
        if m.is_playing { IconId::Pause } else { IconId::Play },
        19.0,
        Color::white(0.98),
        Color::white(0.12),
        Some(if m.is_playing { "Pause" } else { "Play" }),
        input,
    ) {
        smtc::media_key_and_refresh(rt, ui, "playpause", &m.source_app_id, &m.title);
    }

    // 4. Next track
    let next_r = Rect::new(ctrl_x + slot_w * 3.5 - 14.0, ctrl_y + 1.0, 28.0, 28.0);
    if draw_icon_btn(
        d2d,
        hits,
        "music_next",
        next_r,
        IconId::SkipForward,
        16.0,
        Color::white(0.90),
        Color::white(0.10),
        Some("Next"),
        input,
    ) {
        smtc::media_key_and_refresh(rt, ui, "next", &m.source_app_id, &m.title);
    }

    // 5. Sound Output & Volume switcher
    let foc_r = Rect::new(ctrl_x + slot_w * 4.5 - 14.0, ctrl_y + 1.0, 28.0, 28.0);
    if draw_icon_btn(
        d2d,
        hits,
        "music_audio_out_btn",
        foc_r,
        IconId::Headphones,
        15.5,
        Color::white(0.84),
        Color::white(0.12),
        Some("Output Audio & Volume"),
        input,
    ) {
        state.audio_picker_open = true;
        audio_out::refresh_outputs_async(rt, ui);
    }

    // Right: Unboxed Synced Lyrics Window
    let lyr_area = Rect::new(right.x, right.y + 4.0, right.w, (right.h - 6.0).max(60.0));
    if lyrics.status == "loading" {
        draw_three_dots(d2d, lyr_area.x + 8.0, lyr_area.center_y() - 10.0, true, input.now_ms);
        d2d.draw_text(
            "Searching LRCLIB for lyrics...",
            Rect::new(lyr_area.x, lyr_area.center_y() + 4.0, lyr_area.w, 20.0),
            &TextStyle::default()
                .size(11.5)
                .color(Color::white(0.42))
                .vcenter(),
        );
        return;
    }
    if lyrics.status == "instrumental" {
        draw_three_dots(d2d, lyr_area.x + 8.0, lyr_area.center_y() - 12.0, m.is_playing, input.now_ms);
        d2d.draw_text(
            "♪ Instrumental",
            Rect::new(lyr_area.x, lyr_area.center_y() + 4.0, lyr_area.w, 22.0),
            &TextStyle::default()
                .size(13.5)
                .medium()
                .color(Color::white(0.65))
                .vcenter(),
        );
        return;
    }
    if lyrics.status == "plain" {
        if let Some(plain) = lyrics.plain.as_deref() {
            let st = TextStyle::default()
                .size(12.5)
                .color(Color::white(0.76))
                .line_height(20.0);
            let (_, ch) = d2d.measure_text(plain, lyr_area.w - 10.0, &st);
            state.lyr_scroll.update_bounds(lyr_area.h, ch + 16.0, input);
            state.lyr_scroll.handle_wheel(lyr_area, false, input);
            d2d.push_clip_rect(lyr_area);
            d2d.draw_text(
                plain,
                Rect::new(
                    lyr_area.x,
                    lyr_area.y - state.lyr_scroll.offset,
                    lyr_area.w - 10.0,
                    ch + 16.0,
                ),
                &st,
            );
            d2d.pop_clip_rect();
            state.lyr_scroll.draw_v_bar(d2d, lyr_area, input);
            return;
        }
    }
    if lyrics.lines.is_empty() {
        d2d.draw_text(
            "Lyrics unavailable for this track",
            lyr_area,
            &TextStyle::default()
                .size(12.5)
                .color(Color::white(0.42))
                .vcenter(),
        );
        return;
    }

    let line_h = 35.0;
    let total_h = lyrics.lines.len() as f32 * line_h + lyr_area.h * 0.55;
    state.lyr_scroll.update_bounds(lyr_area.h, total_h, input);
    if state.lyr_scroll.handle_wheel(lyr_area, false, input) {
        state.manual_scroll_until_ms = input.now_ms + 4000;
    }

    // Auto-scroll so one dimmed previous line sits above the bold active line
    if lyrics.cur_idx >= 0
        && lyrics.cur_idx != state.last_idx
        && input.now_ms >= state.manual_scroll_until_ms
    {
        state.last_idx = lyrics.cur_idx;
        let desired = (lyrics.cur_idx as f32 * line_h - line_h).max(0.0);
        state.lyr_scroll.target = desired;
    }

    d2d.push_clip_rect(lyr_area);
    let mut jump_to_ms: Option<u64> = None;
    let mut y = lyr_area.y + 6.0 - state.lyr_scroll.offset;
    for (idx, line) in lyrics.lines.iter().enumerate() {
        let lr = Rect::new(lyr_area.x, y, lyr_area.w - 8.0, line_h);
        if lr.bottom() >= lyr_area.y && lr.y <= lyr_area.bottom() {
            let is_cur = idx as i32 == lyrics.cur_idx;
            let is_past = lyrics.cur_idx >= 0 && (idx as i32) < lyrics.cur_idx;
            let lh = hits.register(
                format!("lyr_line_{}", idx),
                lr,
                CursorKind::Pointer,
                Some("Click to jump to this line".to_string()),
                input,
            );
            let txt = line.text.trim();
            if txt.is_empty() {
                draw_three_dots(
                    d2d,
                    lr.x + 4.0,
                    lr.center_y(),
                    is_cur && m.is_playing,
                    input.now_ms,
                );
            } else {
                let col = if is_cur {
                    Color::white(0.98)
                } else if lh.hovered {
                    Color::white(0.84)
                } else if is_past {
                    Color::white(0.32)
                } else {
                    Color::white(0.46)
                };
                draw_lyric_line(d2d, txt, lr, is_cur, col);
            }
            if lh.clicked && eff_dur_ms > 0 {
                jump_to_ms = Some(line.t_ms);
                let sec = line.t_ms as f64 / 1000.0;
                smtc::seek_and_refresh(rt, ui, sec, &m.source_app_id, &m.title);
            }
        }
        y += line_h;
    }
    if let Some(ms) = jump_to_ms {
        lyrics.seek_local(ms);
        lyrics.update_active_index(&m.artist, &m.title);
    }
    d2d.pop_clip_rect();
    state.lyr_scroll.draw_v_bar(d2d, lyr_area, input);

    // Subtle sync offset controls shown on right-pane hover or when non-zero offset is active
    let off_ms = lyrics.cur_offset_ms(&m.artist, &m.title);
    let hover_lyr = input.mouse_inside && lyr_area.contains(input.mouse_x, input.mouse_y);
    if hover_lyr || off_ms != 0 {
        let pill_w = 96.0;
        let pill_r = Rect::new(lyr_area.right() - pill_w - 2.0, lyr_area.bottom() - 22.0, pill_w, 20.0);
        d2d.fill_rounded_rect(pill_r, 10.0, Color::rgba(14, 14, 18, 0.72));
        d2d.stroke_rounded_rect(pill_r, 10.0, 1.0, Color::white(0.10));
        if draw_pill_btn(
            d2d,
            hits,
            "music_off_m",
            Rect::new(pill_r.x + 2.0, pill_r.y + 1.0, 22.0, 18.0),
            "-",
            false,
            Some(tint),
            input,
        ) {
            lyrics.adjust_offset(&m.artist, &m.title, -500, store, Some(ui));
        }
        d2d.draw_text(
            &format!("{:+.1}s", off_ms as f32 / 1000.0),
            Rect::new(pill_r.x + 24.0, pill_r.y, 48.0, 20.0),
            &TextStyle::default()
                .size(9.5)
                .color(Color::white(0.70))
                .center()
                .vcenter(),
        );
        if draw_pill_btn(
            d2d,
            hits,
            "music_off_p",
            Rect::new(pill_r.right() - 24.0, pill_r.y + 1.0, 22.0, 18.0),
            "+",
            false,
            Some(tint),
            input,
        ) {
            lyrics.adjust_offset(&m.artist, &m.title, 500, store, Some(ui));
        }
    }
}
