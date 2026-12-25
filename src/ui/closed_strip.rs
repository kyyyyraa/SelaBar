use crate::events::{PrivacySnapshot, SmtcSessionInfo};
use crate::logic::lyrics::LyricsState;
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::widgets::{CursorKind, HitRegistry, UiInput};
use chrono::Local;
use std::f32::consts::PI;

#[derive(Debug, Clone)]
pub struct HardwareMoment {
    pub kind: String,
    pub name: String,
    pub detail: String,
    pub accent: Color,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone)]
pub struct ClosedStripState<'a> {
    pub tucked: bool,
    pub hovered: bool,
    pub focus_running: bool,
    pub focus_remaining_sec: u32,
    pub focus_total_sec: u32,
    pub focus_progress: f32,
    pub avatar_color: Color,
    pub media: Option<&'a SmtcSessionInfo>,
    pub lyrics: &'a LyricsState,
    pub closed_lyrics_enabled: bool,
    pub privacy: &'a PrivacySnapshot,
    pub battery_pct: Option<u32>,
    pub battery_charging: bool,
    pub hardware_moment: Option<&'a HardwareMoment>,
    pub moment_now_ms: u64,
    pub is_24h: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ClosedStripAction {
    pub expand_clicked: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FocusSatelliteAction {
    pub hovered: bool,
    pub clicked: bool,
    pub rect: Rect,
}

/// Computes target closed shell width (`172px` compact Island baseline, `240px` Notch baseline, dynamically widened to `clamp(mid_px + 190, min_w, 1000)` when `#dn-lyr-mid` is active).
pub fn target_closed_width(
    d2d: &mut D2dEngine,
    state: &ClosedStripState<'_>,
    is_island: bool,
) -> f32 {
    if state.tucked {
        return if is_island { 120.0 } else { 240.0 };
    }
    if let Some(mom) = state.hardware_moment {
        if mom.kind == "phone_in" {
            return if is_island { 286.0 } else { 306.0 };
        }
        return if is_island { 244.0 } else { 264.0 };
    }
    if state.lyrics.mid_active(state.closed_lyrics_enabled) {
        if let Some(m) = state.media {
            if m.is_playing {
                let mid = state.lyrics.current_line_text();
                let st = TextStyle::default().size(11.0).medium().nowrap();
                let (tw, _) = d2d.measure_text(mid, 780.0, &st);
                let min_w = if is_island { 196.0 } else { 240.0 };
                return (tw + 190.0).clamp(min_w, 1000.0);
            }
        }
    }
    if is_island {
        if state.focus_running
            || state
                .media
                .is_some_and(|m| !m.title.trim().is_empty())
        {
            return 196.0;
        }
        let low_bat = state
            .battery_pct
            .is_some_and(|p| p <= 20 && !state.battery_charging);
        if !state.is_24h || low_bat {
            return 184.0;
        }
        return 172.0;
    }
    240.0
}

pub fn draw_closed_strip(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    bottom_radius: f32,
    ear_radius: f32,
    is_island: bool,
    state: &ClosedStripState<'_>,
    input: &UiInput,
) -> ClosedStripAction {
    let hit = hits.register(
        "closed_notch",
        notch_rect,
        CursorKind::Pointer,
        None,
        input,
    );
    let act = ClosedStripAction {
        expand_clicked: hit.clicked,
    };

    if state.tucked || notch_rect.h < 14.0 {
        return act;
    }

    d2d.push_notch_clip(notch_rect, bottom_radius, ear_radius, is_island);
    let pad_x = if notch_rect.w < 210.0 { 13.0 } else { 16.0 };
    let inner = Rect::new(
        notch_rect.x + pad_x,
        notch_rect.y,
        (notch_rect.w - pad_x * 2.0).max(40.0),
        notch_rect.h,
    );
    let t = input.now_ms as f32 / 1000.0;

    // 1. Transient Hardware / Privacy / Phone-Transfer Moment
    if let Some(mom) = state.hardware_moment {
        if state.moment_now_ms < mom.expires_at_ms {
            if mom.kind == "phone_in" {
                let total_ms = 3_200.0f32;
                let rem_ms = (mom.expires_at_ms - state.moment_now_ms) as f32;
                let el_ms = (total_ms - rem_ms).max(0.0);
                let el_s = el_ms / 1000.0;
                let fade_out = (rem_ms / 380.0).clamp(0.0, 1.0);

                // Smooth emerald sheen sweep across the pill on arrival
                let sweep_t = (el_s / 0.72).clamp(0.0, 1.0);
                if sweep_t < 1.0 {
                    let sweep_x = notch_rect.x - 36.0 + (notch_rect.w + 72.0) * sweep_t;
                    let sweep_a = (1.0 - sweep_t) * 0.24;
                    d2d.fill_radial_glow(
                        sweep_x,
                        inner.center_y(),
                        52.0,
                        inner.h * 0.9,
                        mom.accent.with_alpha(sweep_a),
                        mom.accent.with_alpha(0.0),
                    );
                }

                // Spring drop-in bounce for icon badge (0..380ms)
                let drop_t = (el_s / 0.38).clamp(0.0, 1.0);
                let drop_y = if drop_t < 1.0 {
                    -13.0 * (1.0 - drop_t).powi(2) * (drop_t * PI * 1.6).cos()
                } else {
                    0.0
                };
                let badge_cx = inner.x + 8.5;
                let badge_cy = inner.center_y() + drop_y;

                // Expanding emerald pulse ripple ring (0..750ms)
                let ring_t = (el_s / 0.75).clamp(0.0, 1.0);
                if ring_t < 1.0 {
                    let ring_r = 7.5 + 11.5 * (1.0 - (1.0 - ring_t).powi(3));
                    d2d.stroke_circle(
                        badge_cx,
                        inner.center_y(),
                        ring_r,
                        1.4,
                        mom.accent.with_alpha((1.0 - ring_t) * 0.65),
                    );
                }

                // Transition smoothly from falling Download icon into emerald Check badge
                if el_s < 0.36 {
                    d2d.fill_circle(
                        badge_cx,
                        badge_cy,
                        8.0,
                        mom.accent.with_alpha(0.22 * fade_out),
                    );
                    d2d.draw_icon(
                        IconId::Download,
                        Rect::new(badge_cx - 6.0, badge_cy - 6.0, 12.0, 12.0),
                        mom.accent.with_alpha(fade_out),
                        2.0,
                        1.0,
                    );
                } else {
                    let pop_t = ((el_s - 0.36) / 0.26).clamp(0.0, 1.0);
                    let pop_scale = 1.0 + 0.16 * (pop_t * PI).sin();
                    let r = 8.0 * pop_scale;
                    d2d.fill_circle(
                        badge_cx,
                        inner.center_y(),
                        r,
                        mom.accent.with_alpha(0.24 * fade_out),
                    );
                    d2d.stroke_circle(
                        badge_cx,
                        inner.center_y(),
                        r,
                        1.1,
                        mom.accent.with_alpha(0.75 * fade_out),
                    );
                    let isz = 10.5 * pop_scale;
                    d2d.draw_icon(
                        IconId::Check,
                        Rect::new(
                            badge_cx - isz * 0.5,
                            inner.center_y() - isz * 0.5,
                            isz,
                            isz,
                        ),
                        mom.accent.with_alpha(fade_out),
                        2.3,
                        1.0,
                    );
                }

                // File name slides slightly down into place
                let txt_y = (1.0 - drop_t).powi(2) * -4.0;
                let pill_w = 72.0;
                d2d.draw_text(
                    &mom.name,
                    Rect::new(
                        inner.x + 23.0,
                        inner.y + txt_y,
                        (inner.w - pill_w - 28.0).max(40.0),
                        inner.h,
                    ),
                    &TextStyle::default()
                        .size(10.5)
                        .semibold()
                        .color(Color::white(0.94 * fade_out))
                        .vcenter()
                        .nowrap()
                        .ellipsis(),
                );

                // Emerald status pill ("Masuk ✓" / "Received ✓")
                let pill_r = Rect::new(
                    inner.right() - pill_w,
                    inner.center_y() - 9.0,
                    pill_w,
                    18.0,
                );
                let pulse = 0.86 + 0.14 * (t * 5.0).sin();
                d2d.fill_rounded_rect(
                    pill_r,
                    9.0,
                    mom.accent.with_alpha(0.18 * fade_out * pulse),
                );
                d2d.stroke_rounded_rect(
                    pill_r,
                    9.0,
                    0.9,
                    mom.accent.with_alpha(0.45 * fade_out),
                );
                d2d.draw_text(
                    &mom.detail,
                    pill_r,
                    &TextStyle::default()
                        .size(9.5)
                        .semibold()
                        .color(Color::rgba(167, 243, 208, 0.96 * fade_out))
                        .center()
                        .vcenter()
                        .nowrap(),
                );

                // Subtle shrinking emerald progress underline along bottom edge
                let frac = (rem_ms / total_ms).clamp(0.0, 1.0);
                let bar_w = (notch_rect.w - 36.0).max(20.0) * frac;
                if bar_w > 2.0 {
                    d2d.fill_rounded_rect(
                        Rect::new(
                            notch_rect.center_x() - bar_w * 0.5,
                            notch_rect.bottom() - 2.4,
                            bar_w,
                            1.8,
                        ),
                        1.0,
                        mom.accent.with_alpha(0.55 * fade_out),
                    );
                }

                d2d.pop_layer();
                return act;
            }

            let icon = match mom.kind.as_str() {
                "cam" | "camera" => IconId::Camera,
                "mic" => IconId::Mic,
                "vol" | "volume" => IconId::Volume,
                "bt" | "bluetooth" => IconId::Bluetooth,
                "wifi" => IconId::Wifi,
                _ => IconId::Zap,
            };
            d2d.draw_icon(
                icon,
                Rect::new(inner.x, inner.center_y() - 7.0, 14.0, 14.0),
                mom.accent,
                1.9,
                1.0,
            );
            d2d.draw_text(
                &mom.name,
                Rect::new(inner.x + 20.0, inner.y, inner.w - 88.0, inner.h),
                &TextStyle::default()
                    .size(10.5)
                    .medium()
                    .color(Color::white(0.92))
                    .vcenter()
                    .nowrap()
                    .ellipsis(),
            );
            d2d.draw_text(
                &mom.detail,
                Rect::new(inner.right() - 68.0, inner.y, 68.0, inner.h),
                &TextStyle::default()
                    .size(10.0)
                    .medium()
                    .color(Color::white(0.55))
                    .right()
                    .vcenter()
                    .nowrap(),
            );
            d2d.pop_layer();
            return act;
        }
    }

    // 2. Active Media Strip (playing or paused <90s)
    // When music IS active alongside Focus, Focus detaches smoothly to the LEFT liquid orb.
    let has_active_media = state.media.is_some_and(|m| !m.title.trim().is_empty());

    // 2a. Focus Running Inside Shell ONLY when NO music is active (avoids lonely detached orb)
    if state.focus_running && !has_active_media {
        let total = state.focus_total_sec.max(1) as f32;
        let rem = state.focus_remaining_sec.min(state.focus_total_sec) as f32;
        let prog = if state.focus_progress >= 0.0 {
            state.focus_progress.clamp(0.0, 1.0)
        } else {
            1.0 - rem / total
        };
        let ring_cx = inner.x + 6.0;
        d2d.draw_ring_arc(
            ring_cx,
            inner.center_y(),
            5.0,
            prog,
            2.0,
            Color::white(0.18),
            state.avatar_color,
        );
        let mm = state.focus_remaining_sec / 60;
        let ss = state.focus_remaining_sec % 60;
        let timer_str = format!("{}:{:02}", mm, ss);
        d2d.draw_text(
            &timer_str,
            Rect::new(ring_cx + 11.0, inner.y, 46.0, inner.h),
            &TextStyle::default()
                .size(10.5)
                .semibold()
                .color(Color::white(0.88))
                .vcenter()
                .nowrap(),
        );
        let dots_on = state.privacy.mic || state.privacy.camera;
        let dots_end = draw_right_dots_only(d2d, hits, inner, state, input);
        if !dots_on {
            let _ = draw_clock(
                d2d,
                Rect::new(dots_end - 64.0, inner.y, 64.0, inner.h),
                false,
                state.is_24h,
            );
        }
        d2d.pop_layer();
        return act;
    }
    if let Some(m) = state.media {
        if !m.title.is_empty() {
            let art_r = Rect::new(inner.x, inner.center_y() - 8.0, 16.0, 16.0);
            if let Some(thumb) = m.thumbnail_bytes.as_deref().filter(|b| !b.is_empty()) {
                let key = format!("smtc:{}:{}:{}", m.artist, m.album, thumb.len());
                d2d.draw_image_bytes(&key, thumb, art_r, 4.0, 1.0, true);
            } else {
                d2d.fill_rounded_rect(art_r, 4.0, Color::white(0.10));
                d2d.draw_icon(
                    IconId::Music,
                    art_r.inset(3.0, 3.0),
                    Color::white(0.78),
                    1.8,
                    1.0,
                );
            }

            let eq_x = art_r.right() + 7.0;
            let bar_rgb = m.accent_tint.unwrap_or((255, 255, 255));
            let eq_col = Color::rgb(bar_rgb.0, bar_rgb.1, bar_rgb.2);
            if m.is_playing {
                // 3-bar equalizer (0.85s, 1.15s, 0.95s)
                for (i, period) in [(0, 0.85f32), (1, 1.15), (2, 0.95)] {
                    let h = 3.5 + ((t / period * 2.0 * PI + i as f32 * 1.1).sin() * 0.5 + 0.5) * 7.5;
                    let bx = eq_x + i as f32 * 3.5;
                    let by = inner.center_y() - h * 0.5;
                    d2d.fill_rounded_rect(Rect::new(bx, by, 2.0, h), 1.0, eq_col);
                }
            } else {
                // Paused 11x11 bars
                let py = inner.center_y() - 4.0;
                d2d.fill_rounded_rect(Rect::new(eq_x + 1.0, py, 2.2, 8.0), 1.0, Color::white(0.55));
                d2d.fill_rounded_rect(Rect::new(eq_x + 5.2, py, 2.2, 8.0), 1.0, Color::white(0.55));
            }

            // Right utility cluster: with privacy dots the clock yields its
            // space; otherwise the lyric stays centered in the middle strip.
            let lyric_on = state.lyrics.mid_active(state.closed_lyrics_enabled) && m.is_playing;
            let dots_on = state.privacy.mic || state.privacy.camera;
            let show_clock = !dots_on;
            let dots_end = draw_right_dots_only(d2d, hits, inner, state, input);
            let right_end = if show_clock {
                let clock_w = draw_clock(
                    d2d,
                    Rect::new(dots_end - 64.0, inner.y, 64.0, inner.h),
                    false,
                    state.is_24h,
                );
                dots_end - clock_w
            } else {
                dots_end
            };

            let mid_left = eq_x + 15.0;
            let mid_w = (right_end - mid_left - 6.0).max(0.0);
            if mid_w > 28.0 {
                if lyric_on {
                    let lyric = state.lyrics.current_line_text();
                    let st = TextStyle::default()
                        .size(11.0)
                        .semibold()
                        .color(Color::white(0.94))
                        .center()
                        .vcenter()
                        .ellipsis();
                    d2d.draw_text(
                        lyric,
                        Rect::new(mid_left, inner.y, mid_w, inner.h),
                        &st,
                    );
                } else if notch_rect.w > 260.0 {
                    d2d.draw_text(
                        &m.title,
                        Rect::new(mid_left, inner.y, mid_w, inner.h),
                        &TextStyle::default()
                            .size(10.5)
                            .medium()
                            .color(Color::white(0.68))
                            .center()
                            .vcenter()
                            .ellipsis(),
                    );
                }
            }

            d2d.pop_layer();
            return act;
        }
    }

    // 5. Standard Closed Strip (`22:15` or `10:15 PM` on left, battery <=20% + privacy dots on right)
    draw_clock(
        d2d,
        Rect::new(inner.x, inner.y, 76.0, inner.h),
        true,
        state.is_24h,
    );
    draw_right_dots_only(d2d, hits, inner, state, input);

    d2d.pop_layer();
    act
}

fn draw_clock(d2d: &mut D2dEngine, rect: Rect, align_left: bool, is_24h: bool) -> f32 {
    let now = Local::now();
    let (time_s, ampm_opt) = crate::state::format_clock_parts(&now, is_24h);

    let st_t = TextStyle::default()
        .size(10.5)
        .semibold()
        .color(Color::white(0.75))
        .vcenter()
        .nowrap();
    let (tw, _) = d2d.measure_text(&time_s, 80.0, &st_t);

    if let Some(ampm) = ampm_opt {
        let st_ap = TextStyle::default()
            .size(8.0)
            .semibold()
            .color(Color::white(0.45))
            .vcenter()
            .nowrap();
        let (aw, _) = d2d.measure_text(&ampm, 40.0, &st_ap);
        let total_w = tw + 3.0 + aw;
        let sx = if align_left {
            rect.x
        } else {
            rect.right() - total_w
        };
        d2d.draw_text(&time_s, Rect::new(sx, rect.y, tw + 2.0, rect.h), &st_t);
        d2d.draw_text(
            &ampm,
            Rect::new(sx + tw + 3.0, rect.y + 1.0, aw + 2.0, rect.h),
            &st_ap,
        );
        total_w
    } else {
        let total_w = tw;
        let sx = if align_left {
            rect.x
        } else {
            rect.right() - total_w
        };
        d2d.draw_text(&time_s, Rect::new(sx, rect.y, tw + 2.0, rect.h), &st_t);
        total_w
    }
}

fn draw_right_dots_only(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    inner: Rect,
    state: &ClosedStripState<'_>,
    input: &UiInput,
) -> f32 {
    let mut x = crate::ui::popups::draw_privacy_dots(
        d2d,
        hits,
        "closed_priv",
        inner.right(),
        inner.center_y(),
        state.privacy,
        input,
    );
    if let Some(pct) = state.battery_pct {
        if pct <= 20 && !state.battery_charging {
            let txt = format!("{}%", pct);
            let st = TextStyle::default()
                .size(9.5)
                .semibold()
                .color(Color::rgb(255, 69, 58))
                .right()
                .vcenter()
                .nowrap();
            let (bw, _) = d2d.measure_text(&txt, 40.0, &st);
            x -= bw + 4.0;
            d2d.draw_text(&txt, Rect::new(x, inner.y, bw + 2.0, inner.h), &st);
            x -= 5.0;
        }
    }
    x
}

/// Renders the detached Focus timer orb on the LEFT side of the closed Notch or Dynamic Island
/// whenever music is also active (so lyrics stay unobstructed).
/// Idle: compact circular progress ring with remaining minutes centered inside.
/// Hovered: liquid-morph stretches leftward to reveal exact `MM:SS` countdown.
#[allow(clippy::too_many_arguments)]
pub fn draw_focus_satellite(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    ear_radius: f32,
    is_island: bool,
    is_glass: bool,
    vis_t: f32,
    hover_t: f32,
    state: &ClosedStripState<'_>,
    input: &UiInput,
) -> FocusSatelliteAction {
    let vis = vis_t.clamp(0.0, 1.08);
    let vis_clamped = vis.clamp(0.0, 1.0);
    if vis_clamped <= 0.02 || state.tucked {
        return FocusSatelliteAction::default();
    }

    let hov = hover_t.clamp(0.0, 1.12);
    let hov_clamped = hov.clamp(0.0, 1.0);
    let base_h = if is_island {
        notch_rect.h.clamp(28.0, 32.0)
    } else {
        28.0
    };
    let mm = state.focus_remaining_sec / 60;
    let ss = state.focus_remaining_sec % 60;
    let timer_str = format!("{}:{:02}", mm, ss);
    let timer_style = TextStyle::default()
        .size(11.0)
        .semibold()
        .color(Color::white(0.94))
        .right()
        .vcenter()
        .nowrap();
    let (tw, _) = d2d.measure_text(&timer_str, 60.0, &timer_style);
    // Snug expanded capsule width fitted directly to the `MM:SS` text + progress ring
    let expanded_w = (9.0 + tw + 6.0 + base_h).clamp(62.0, 74.0);
    // Organic liquid vertical pinch while stretching out or expanding on hover
    let squeeze = (hov_clamped * PI).sin() * 2.0 + ((1.0 - vis_clamped) * vis_clamped * 4.0) * 1.6;
    let cur_h = (base_h - squeeze).max(20.0);
    let cur_w = (base_h + (expanded_w - base_h) * hov).max(cur_h);

    let gap = if is_island {
        11.0
    } else {
        ear_radius.max(8.0) + 9.0
    };
    // Emerges smoothly from inside the left shoulder of the shell (`anchor_right`) out to `target_right`
    let anchor_right = notch_rect.x + base_h;
    let target_right = notch_rect.x - gap;
    let sat_right = anchor_right + (target_right - anchor_right) * vis;
    let sat_x = sat_right - cur_w;
    let sat_cy = if is_island {
        notch_rect.center_y()
    } else {
        notch_rect.y + notch_rect.h * 0.5 + 0.5
    };
    let sat_rect = Rect::new(sat_x, sat_cy - cur_h * 0.5, cur_w, cur_h);
    let radius = cur_h * 0.5;

    hits.add_shell_rect(sat_rect.expand(4.0));
    let hit = hits.register(
        "focus_satellite",
        sat_rect,
        CursorKind::Pointer,
        None,
        input,
    );

    // Concave gooey metaball liquid neck (Foto 3 style) connecting orb to shell while separating/merging
    if vis_clamped > 0.05 && vis_clamped < 0.92 {
        let pinch = ((vis_clamped - 0.16) / 0.72).clamp(0.0, 1.0);
        let snap_fade = if vis_clamped > 0.78 {
            ((0.92 - vis_clamped) / 0.14).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let left_cx = sat_rect.right() - radius;
        let r_shell = (notch_rect.h * 0.5).clamp(13.0, 16.0);
        let right_cx = notch_rect.x + r_shell * 0.85;
        let fill_col = if is_glass {
            Color::rgba(14, 15, 22, 0.86 * snap_fade)
        } else {
            Color::rgba(3, 3, 5, 0.99 * snap_fade)
        };
        let rim_col = if is_glass {
            Some(Color::white(0.20 * snap_fade))
        } else {
            Some(Color::white(0.10 * snap_fade))
        };
        d2d.fill_metaball_bridge(
            left_cx,
            right_cx,
            sat_cy,
            radius,
            r_shell.min(radius + 1.5),
            pinch,
            fill_col,
            rim_col,
        );
    }

    // Surface background matching Obsidian or Liquid Glass.
    // Fade orb border in only as it snaps free so the orb + concave neck read as ONE fused liquid body.
    let detached_rim = ((vis_clamped - 0.62) / 0.34).clamp(0.0, 1.0);
    if is_glass {
        d2d.fill_rounded_rect(sat_rect, radius, Color::rgba(14, 15, 22, 0.84 * vis_clamped));
        let top_sheen = Rect::new(
            sat_rect.x + 3.0,
            sat_rect.y + 1.0,
            (sat_rect.w - 6.0).max(4.0),
            (sat_rect.h * 0.42).max(4.0),
        );
        d2d.fill_linear_rounded_rect(
            top_sheen,
            top_sheen.h * 0.5,
            (top_sheen.x, top_sheen.y),
            (top_sheen.x, top_sheen.bottom()),
            &[
                (0.0, Color::white(0.18 * vis_clamped)),
                (1.0, Color::white(0.0)),
            ],
        );
        if detached_rim > 0.02 {
            d2d.stroke_rounded_rect(
                sat_rect,
                radius,
                1.0,
                Color::white((0.22 + 0.10 * hov_clamped) * detached_rim),
            );
        }
    } else {
        d2d.fill_rounded_rect(sat_rect, radius, Color::rgba(3, 3, 5, 0.99 * vis_clamped));
        if detached_rim > 0.02 {
            d2d.stroke_rounded_rect(
                sat_rect,
                radius,
                1.0,
                Color::white((0.11 + 0.10 * hov_clamped) * detached_rim),
            );
        }
    }

    // Focus progress ring stays anchored on the right of the orb (under the user's cursor!) while pill stretches leftward
    let total = state.focus_total_sec.max(1) as f32;
    let rem = state.focus_remaining_sec.min(state.focus_total_sec) as f32;
    let prog = if state.focus_progress >= 0.0 {
        state.focus_progress.clamp(0.0, 1.0)
    } else {
        1.0 - rem / total
    };
    let content_vis = ((vis_clamped - 0.25) / 0.75).clamp(0.0, 1.0);
    let ring_cx = sat_rect.right() - cur_h * 0.5;
    let ring_r = (10.2 - 1.9 * hov_clamped) * (0.72 + 0.28 * content_vis);
    if content_vis > 0.02 {
        d2d.draw_ring_arc(
            ring_cx,
            sat_cy,
            ring_r,
            prog,
            2.1,
            Color::white(0.16 * content_vis),
            state.avatar_color.with_alpha(0.95 * content_vis),
        );
    }

    // Idle center minutes inside the progress ring (fades smoothly into full MM:SS on hover)
    let min_alpha = (1.0 - hov_clamped * 1.55).clamp(0.0, 1.0) * content_vis;
    if min_alpha > 0.03 {
        let (lbl, sz, col) = if state.focus_remaining_sec >= 60 {
            (
                format!("{}", state.focus_remaining_sec / 60),
                8.5,
                Color::white(0.92 * min_alpha),
            )
        } else {
            (
                format!("{}s", state.focus_remaining_sec),
                7.2,
                state.avatar_color.with_alpha(0.96 * min_alpha),
            )
        };
        d2d.draw_text(
            &lbl,
            Rect::new(ring_cx - 11.0, sat_cy - 8.0, 22.0, 16.0),
            &TextStyle::default()
                .size(sz)
                .bold()
                .color(col)
                .center()
                .vcenter()
                .nowrap(),
        );
    }

    // Subtle glowing center dot inside ring while expanded so ring reads as active timer
    let dot_a = ((hov_clamped - 0.35) / 0.65).clamp(0.0, 1.0) * content_vis;
    if dot_a > 0.03 {
        let pulse = 0.72 + 0.28 * ((input.now_ms as f32 / 1000.0) * 3.0).sin();
        d2d.fill_circle(ring_cx, sat_cy, 2.1, state.avatar_color.with_alpha(0.88 * dot_a * pulse));
    }

    // Expanded exact MM:SS countdown fitted snugly to the LEFT of the ring
    let txt_a = ((hov_clamped - 0.22) / 0.78).clamp(0.0, 1.0) * content_vis;
    if txt_a > 0.03 && sat_rect.w > cur_h + 12.0 {
        let slide_x = (1.0 - txt_a) * 5.0;
        let text_left = sat_rect.x + 8.0 + slide_x;
        let text_right = ring_cx - ring_r - 5.0;
        let text_w = (text_right - text_left).max(8.0);
        d2d.push_rounded_clip(sat_rect, radius);
        d2d.draw_text(
            &timer_str,
            Rect::new(text_left, sat_rect.y, text_w, sat_rect.h),
            &TextStyle::default()
                .size(11.0)
                .semibold()
                .color(Color::white(0.95 * txt_a))
                .right()
                .vcenter()
                .nowrap(),
        );
        d2d.pop_layer();
    }

    FocusSatelliteAction {
        hovered: hit.hovered,
        clicked: hit.clicked,
        rect: sat_rect,
    }
}
