use crate::events::PrivacySnapshot;
use crate::ui::d2d::{Color, D2dEngine, Rect};
use crate::ui::icons::IconId;
use crate::ui::widgets::{draw_icon_btn, CursorKind, HitRegistry, UiInput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Glance,
    Desk,
    Files,
    Music,
    Calendar,
    Conversation,
    Teleprompter,
    Notifs,
    Settings,
}

impl ActiveTab {
    pub fn as_str(&self) -> &'static str {
        match self {
            ActiveTab::Glance => "glance",
            ActiveTab::Desk => "desk",
            ActiveTab::Files => "files",
            ActiveTab::Music => "music",
            ActiveTab::Calendar => "cal",
            ActiveTab::Conversation => "conversation",
            ActiveTab::Teleprompter => "teleprompter",
            ActiveTab::Notifs => "notifTab",
            ActiveTab::Settings => "settings",
        }
    }

    pub fn from_enabled_key(k: &str) -> Option<Self> {
        match k {
            "glance" | "home" => Some(ActiveTab::Glance),
            "desk" | "focus" | "tasks" => Some(ActiveTab::Desk),
            "files" | "clipboard" => Some(ActiveTab::Files),
            "music" | "media" => Some(ActiveTab::Music),
            "cal" | "calendar" => Some(ActiveTab::Calendar),
            "conversation" | "chat" | "ai" => Some(ActiveTab::Conversation),
            "teleprompter" | "prompter" => Some(ActiveTab::Teleprompter),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TopBarAction {
    pub select_tab: Option<ActiveTab>,
    pub toggle_pin: bool,
    pub toggle_dnd: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn draw_top_bar(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    active: ActiveTab,
    indicator_x: &mut f32,
    hidden_views: &[String],
    pinned: bool,
    dnd: bool,
    unread_notifs: usize,
    focus_running: bool,
    media_playing: bool,
    has_update: bool,
    privacy: &PrivacySnapshot,
    accent: Color,
    input: &UiInput,
) -> TopBarAction {
    let mut act = TopBarAction::default();
    let compact_bar = notch_rect.w < 306.0;
    let side_pad = if compact_bar { 10.0 } else { 14.0 };
    let bar = Rect::new(
        notch_rect.x + side_pad,
        notch_rect.y + 6.0,
        (notch_rect.w - side_pad * 2.0).max(160.0),
        26.0,
    );

    let all_tabs: [(ActiveTab, &str, IconId, &str); 7] = [
        (ActiveTab::Glance, "glance", IconId::Home, "Home"),
        (ActiveTab::Desk, "desk", IconId::Clock, "Focus & Tasks"),
        (ActiveTab::Files, "files", IconId::Folder, "Clipboard & Files"),
        (ActiveTab::Music, "music", IconId::Music, "Music & Lyrics"),
        (ActiveTab::Calendar, "cal", IconId::Calendar, "Calendar"),
        (ActiveTab::Conversation, "conversation", IconId::Chat, "Chat AI"),
        (ActiveTab::Teleprompter, "teleprompter", IconId::Teleprompter, "Teleprompter"),
    ];

    let btn_w = if compact_bar { 23.0 } else { 26.0 };
    let step_x = if compact_bar { 24.5 } else { 28.0 };
    let ico_sz = if compact_bar { 12.5 } else { 13.5 };
    let mut visible_tabs: Vec<(ActiveTab, &str, IconId, &str, Rect)> = Vec::with_capacity(7);
    let mut tx = bar.x;
    let mut active_target_x: Option<f32> = None;
    for (tab, key, icon, tip) in all_tabs {
        let hidden = key != "glance"
            && hidden_views
                .iter()
                .any(|v| ActiveTab::from_enabled_key(v) == Some(tab));
        if hidden {
            continue;
        }
        let btn = Rect::new(tx, bar.y, btn_w, 24.0);
        if active == tab {
            active_target_x = Some(btn.center_x() - 7.0);
        }
        visible_tabs.push((tab, key, icon, tip, btn));
        tx += step_x;
    }

    let mut stretch_px = 0.0f32;
    if let Some(target_x) = active_target_x {
        let (pos_x, s_px) = hits.step_liquid_px("tb_top_ind", target_x, input.dt);
        *indicator_x = pos_x;
        stretch_px = s_px;
        let mag = stretch_px.abs();
        let cap_w = btn_w + mag * 1.15;
        let cap_h = (24.0 - mag * 0.25).max(20.0);
        let cap_cx = pos_x + 7.0 + stretch_px * 0.25;
        let cap_r = Rect::new(cap_cx - cap_w * 0.5, bar.y + (24.0 - cap_h) * 0.5, cap_w, cap_h);
        d2d.fill_rounded_rect(cap_r, 8.0, Color::white(0.095));
        if mag > 0.6 {
            d2d.stroke_rounded_rect(cap_r, 8.0, 0.85, Color::white((mag / 7.5) * 0.16));
        }
    }

    for (tab, key, icon, tip, btn) in visible_tabs {
        let is_act = active == tab;
        let fg = if is_act {
            Color::white(0.98)
        } else {
            Color::white(0.45)
        };
        if draw_icon_btn(
            d2d,
            hits,
            &format!("tb_{}", key),
            btn,
            icon,
            ico_sz,
            fg,
            Color::white(0.08),
            Some(tip),
            input,
        ) {
            act.select_tab = Some(tab);
        }

        // Subtle live activity indicator dots on Desk / Music tab buttons
        if tab == ActiveTab::Desk && focus_running {
            d2d.fill_circle(btn.right() - 4.5, btn.y + 5.0, 2.0, Color::rgb(52, 211, 153));
        } else if tab == ActiveTab::Music && media_playing {
            d2d.fill_circle(btn.right() - 4.5, btn.y + 5.0, 2.0, accent);
        }
    }

    if active_target_x.is_some() && *indicator_x > 0.0 {
        let mag = stretch_px.abs();
        let line_w = 14.0 + mag * 1.1;
        let line_x = *indicator_x + 7.0 + stretch_px * 0.25 - line_w * 0.5;
        d2d.fill_rounded_rect(
            Rect::new(line_x, bar.bottom() - 1.5, line_w, 2.0),
            1.0,
            Color::white(0.95),
        );
    }

    // Right utility rail: Settings, Pin, Notifications/DND, plus live privacy dots
    let mut rx = bar.right();

    // Settings
    rx -= btn_w;
    let set_btn = Rect::new(rx, bar.y, btn_w, 24.0);
    let set_act = active == ActiveTab::Settings;
    if set_act {
        d2d.fill_rounded_rect(set_btn, 8.0, Color::white(0.14));
    }
    if draw_icon_btn(
        d2d,
        hits,
        "tb_settings",
        set_btn,
        IconId::Settings,
        ico_sz,
        if set_act { Color::white(0.95) } else { Color::white(0.48) },
        Color::white(0.09),
        Some(if has_update {
            "Settings (SelaBar update available!)"
        } else {
            "Settings"
        }),
        input,
    ) {
        act.select_tab = Some(ActiveTab::Settings);
    }
    if has_update {
        d2d.fill_circle(
            set_btn.right() - 4.5,
            set_btn.y + 5.0,
            2.4,
            Color::rgb(52, 211, 153),
        );
    }

    // Pin
    rx -= step_x;
    let pin_btn = Rect::new(rx, bar.y, btn_w, 24.0);
    if pinned {
        d2d.fill_rounded_rect(pin_btn, 8.0, Color::white(0.16));
    }
    if draw_icon_btn(
        d2d,
        hits,
        "tb_pin",
        pin_btn,
        IconId::Pin,
        (ico_sz - 0.5).max(11.5),
        if pinned { Color::white(0.96) } else { Color::white(0.48) },
        Color::white(0.09),
        Some(if pinned { "Unpin" } else { "Pin notch open" }),
        input,
    ) {
        act.toggle_pin = true;
    }

    // Bell / Notifications + right-click DND
    rx -= step_x;
    let bell_btn = Rect::new(rx, bar.y, btn_w, 24.0);
    let bell_act = active == ActiveTab::Notifs;
    if bell_act {
        d2d.fill_rounded_rect(bell_btn, 8.0, Color::white(0.14));
    } else if dnd {
        d2d.fill_rounded_rect(bell_btn, 8.0, Color::rgba(239, 68, 68, 0.14));
    }
    let bell_hit = hits.register(
        "tb_bell",
        bell_btn,
        CursorKind::Pointer,
        Some(if dnd {
            "Notifications (DND on — right-click to turn off)".to_string()
        } else {
            "Notifications (right-click for DND)".to_string()
        }),
        input,
    );
    if bell_hit.hovered && !bell_act {
        d2d.fill_rounded_rect(bell_btn, 8.0, Color::white(0.08));
    }
    let bell_col = if dnd {
        Color::rgb(239, 68, 68)
    } else if bell_act {
        Color::white(0.95)
    } else {
        Color::white(0.48)
    };
    d2d.draw_icon(
        if dnd { IconId::BellOff } else { IconId::Bell },
        Rect::new(bell_btn.center_x() - 6.75, bell_btn.center_y() - 6.75, 13.5, 13.5),
        bell_col,
        1.85,
        1.0,
    );
    if !dnd && unread_notifs > 0 {
        d2d.fill_circle(bell_btn.right() - 4.5, bell_btn.y + 5.0, 2.4, Color::rgb(56, 189, 248));
    }
    if bell_hit.clicked {
        act.select_tab = Some(ActiveTab::Notifs);
    }
    if bell_hit.right_clicked {
        act.toggle_dnd = true;
    }

    // Privacy LEDs to the left of Bell
    rx -= 8.0;
    let _ = crate::ui::popups::draw_privacy_dots(
        d2d,
        hits,
        "tb_priv",
        rx + 4.0,
        bar.center_y(),
        privacy,
        input,
    );

    act
}

/// Island Mode bottom-center tab dock:
/// - Compact: cleanly hidden so cards enjoy full symmetric padding (briefly flashes minimalist page dots on 2-finger slide)
/// - Expanded (`dock_open_frac` driven by shell downward spring): shell widens downward first, then tab logos fade in below the cards
#[allow(clippy::too_many_arguments)]
pub fn draw_island_bottom_bar(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    active: ActiveTab,
    indicator_x: &mut f32,
    dock_open_frac: f32,
    swipe_dots_alpha: f32,
    hidden_views: &[String],
    pinned: bool,
    dnd: bool,
    unread_notifs: usize,
    focus_running: bool,
    media_playing: bool,
    has_update: bool,
    privacy: &PrivacySnapshot,
    accent: Color,
    input: &UiInput,
) -> TopBarAction {
    let mut act = TopBarAction::default();

    // Keep live privacy LEDs tucked cleanly inside the Island corner curve
    let top_rx = notch_rect.right() - 26.0;
    let top_cy = notch_rect.y + 11.0;
    if privacy.mic || privacy.camera {
        let _ = crate::ui::popups::draw_privacy_dots(
            d2d,
            hits,
            "isl_priv",
            top_rx,
            top_cy,
            privacy,
            input,
        );
    }

    let all_tabs: [(ActiveTab, &str, IconId, &str); 7] = [
        (ActiveTab::Glance, "glance", IconId::Home, "Home"),
        (ActiveTab::Desk, "desk", IconId::Clock, "Focus & Tasks"),
        (ActiveTab::Files, "files", IconId::Folder, "Clipboard & Files"),
        (ActiveTab::Music, "music", IconId::Music, "Music & Lyrics"),
        (ActiveTab::Calendar, "cal", IconId::Calendar, "Calendar"),
        (ActiveTab::Conversation, "conversation", IconId::Chat, "Chat AI"),
        (ActiveTab::Teleprompter, "teleprompter", IconId::Teleprompter, "Teleprompter"),
    ];

    let mut visible_tabs: Vec<(ActiveTab, &str, IconId, &str)> = Vec::with_capacity(7);
    for item in all_tabs {
        let hidden = item.1 != "glance"
            && hidden_views
                .iter()
                .any(|v| ActiveTab::from_enabled_key(v) == Some(item.0));
        if !hidden {
            visible_tabs.push(item);
        }
    }

    let n_main = visible_tabs.len();
    let total_dots = n_main + 3; // main tabs + Notifs, Pin, Settings
    let compact_isl = notch_rect.w < 306.0;
    let isl_step = if compact_isl { 24.5 } else { 28.0 };
    let isl_btn_w = if compact_isl { 23.0 } else { 26.0 };
    let isl_ico_sz = if compact_isl { 12.0 } else { 13.0 };
    let expanded_w = ((n_main as f32) * isl_step + 12.0 + 3.0 * isl_step + 16.0).min(notch_rect.w - 16.0);
    let dots_w = (total_dots as f32 * 10.0 + 24.0).min(expanded_w);
    let cx = notch_rect.center_x();
    let frac = dock_open_frac.clamp(0.0, 1.0);

    // Compact state: show only transient page-indicator dots right after 2-finger trackpad slide
    if frac <= 0.25 {
        let da = (swipe_dots_alpha * (1.0 - frac * 4.0)).clamp(0.0, 1.0);
        if da > 0.02 {
            let dot_pill_h = 15.0;
            let dot_cy = notch_rect.bottom() - 13.5;
            let dot_r = Rect::new(cx - dots_w * 0.5, dot_cy - dot_pill_h * 0.5, dots_w, dot_pill_h);
            d2d.fill_rounded_rect(dot_r, dot_pill_h * 0.5, Color::rgba(0, 0, 0, 0.86 * da));

            let mut widths: Vec<f32> = Vec::with_capacity(n_main);
            let mut colors: Vec<Color> = Vec::with_capacity(n_main);
            for &(tab, _, _, _) in &visible_tabs {
                let is_act = active == tab;
                widths.push(if is_act { 14.0 } else { 4.6 });
                colors.push(if is_act {
                    Color::white(0.96 * da)
                } else {
                    Color::white(0.32 * da)
                });
            }
            let gap = 5.5;
            let row_w: f32 =
                widths.iter().sum::<f32>() + gap * (widths.len().saturating_sub(1) as f32);
            let mut dx = cx - row_w * 0.5;
            for (w, col) in widths.into_iter().zip(colors.into_iter()) {
                d2d.fill_rounded_rect(Rect::new(dx, dot_cy - 2.3, w, 4.6), 2.3, col);
                dx += w + gap;
            }
        }
        return act;
    }

    // Expanded state: Island shell has grown downward (+34px), now fade logos cleanly into the bottom tray
    let icon_alpha = ((frac - 0.32) / 0.68).clamp(0.0, 1.0);
    if icon_alpha <= 0.04 {
        return act;
    }

    let pill_cy = notch_rect.bottom() - 21.0;
    let pill_h = 28.0;
    let pill_r = Rect::new(cx - expanded_w * 0.5, pill_cy - pill_h * 0.5, expanded_w, pill_h);
    d2d.fill_rounded_rect(pill_r, pill_h * 0.5, Color::white(0.045 * icon_alpha));

    {
        let total_items_w = (n_main as f32) * isl_step + 10.0 + 3.0 * isl_step - (isl_step - isl_btn_w);
        let start_x = cx - total_items_w * 0.5;
        let btn_y = pill_cy - 11.5;
        let mut active_target_x: Option<f32> = None;
        for (i, &(tab, _, _, _)) in visible_tabs.iter().enumerate() {
            if active == tab {
                let bx = start_x + i as f32 * isl_step;
                active_target_x = Some(bx + isl_btn_w * 0.5 - 6.0);
                break;
            }
        }
        let mut isl_stretch_px = 0.0f32;
        if let Some(target_x) = active_target_x {
            let (pos_x, s_px) = hits.step_liquid_px("tb_isl_ind", target_x, input.dt);
            *indicator_x = pos_x;
            isl_stretch_px = s_px;
            let mag = isl_stretch_px.abs();
            let cap_w = isl_btn_w + mag * 1.05;
            let cap_h = (23.0 - mag * 0.25).max(19.0);
            let cap_cx = pos_x + 6.0 + isl_stretch_px * 0.25;
            d2d.fill_rounded_rect(
                Rect::new(cap_cx - cap_w * 0.5, btn_y + (23.0 - cap_h) * 0.5, cap_w, cap_h),
                8.0,
                Color::white(0.095 * icon_alpha),
            );
        }

        let mut x = start_x;
        for (tab, key, icon, tip) in visible_tabs {
            let btn = Rect::new(x, btn_y, isl_btn_w, 23.0);
            let is_act = active == tab;
            let fg = Color::white((if is_act { 0.98 } else { 0.50 }) * icon_alpha);
            if draw_icon_btn(
                d2d,
                hits,
                &format!("isl_tb_{}", key),
                btn,
                icon,
                isl_ico_sz,
                fg,
                Color::white(0.10 * icon_alpha),
                Some(tip),
                input,
            ) {
                act.select_tab = Some(tab);
            }
            if tab == ActiveTab::Desk && focus_running {
                d2d.fill_circle(
                    btn.right() - 4.5,
                    btn.y + 4.5,
                    2.0,
                    Color::rgb(52, 211, 153).with_alpha(icon_alpha),
                );
            } else if tab == ActiveTab::Music && media_playing {
                d2d.fill_circle(
                    btn.right() - 4.5,
                    btn.y + 4.5,
                    2.0,
                    accent.with_alpha(icon_alpha),
                );
            }
            x += isl_step;
        }

        if active_target_x.is_some() && *indicator_x > 0.0 {
            let mag = isl_stretch_px.abs();
            let line_w = 12.0 + mag * 1.05;
            let line_x = *indicator_x + 6.0 + isl_stretch_px * 0.25 - line_w * 0.5;
            d2d.fill_rounded_rect(
                Rect::new(line_x, pill_r.bottom() - 2.5, line_w, 2.0),
                1.0,
                Color::white(0.92 * icon_alpha),
            );
        }

        // Thin vertical divider before utility logos (Bell, Pin, Settings)
        d2d.draw_line(
            x + 3.0,
            pill_cy - 6.0,
            x + 3.0,
            pill_cy + 6.0,
            1.0,
            Color::white(0.12 * icon_alpha),
        );
        x += 10.0;

        // Bell / Notifs (right-click DND)
        let bell_btn = Rect::new(x, btn_y, isl_btn_w, 23.0);
        let bell_act = active == ActiveTab::Notifs;
        if bell_act {
            d2d.fill_rounded_rect(bell_btn, 8.0, Color::white(0.14 * icon_alpha));
        } else if dnd {
            d2d.fill_rounded_rect(bell_btn, 8.0, Color::rgba(239, 68, 68, 0.16 * icon_alpha));
        }
        let bell_hit = hits.register(
            "isl_tb_bell",
            bell_btn,
            CursorKind::Pointer,
            Some(if dnd {
                "Notifications (DND on — right-click to turn off)".to_string()
            } else {
                "Notifications (right-click for DND)".to_string()
            }),
            input,
        );
        if bell_hit.hovered && !bell_act {
            d2d.fill_rounded_rect(bell_btn, 8.0, Color::white(0.09 * icon_alpha));
        }
        let bell_col = if dnd {
            Color::rgb(239, 68, 68).with_alpha(icon_alpha)
        } else if bell_act {
            Color::white(0.96 * icon_alpha)
        } else {
            Color::white(0.52 * icon_alpha)
        };
        d2d.draw_icon(
            if dnd { IconId::BellOff } else { IconId::Bell },
            Rect::new(bell_btn.center_x() - isl_ico_sz * 0.5, bell_btn.center_y() - isl_ico_sz * 0.5, isl_ico_sz, isl_ico_sz),
            bell_col,
            1.85,
            1.0,
        );
        if !dnd && unread_notifs > 0 {
            d2d.fill_circle(
                bell_btn.right() - 4.5,
                bell_btn.y + 4.5,
                2.2,
                Color::rgb(56, 189, 248).with_alpha(icon_alpha),
            );
        }
        if bell_hit.clicked {
            act.select_tab = Some(ActiveTab::Notifs);
        }
        if bell_hit.right_clicked {
            act.toggle_dnd = true;
        }
        x += isl_step;

        // Pin
        let pin_btn = Rect::new(x, btn_y, isl_btn_w, 23.0);
        if pinned {
            d2d.fill_rounded_rect(pin_btn, 8.0, Color::white(0.16 * icon_alpha));
        }
        if draw_icon_btn(
            d2d,
            hits,
            "isl_tb_pin",
            pin_btn,
            IconId::Pin,
            (isl_ico_sz - 0.5).max(11.5),
            Color::white((if pinned { 0.96 } else { 0.52 }) * icon_alpha),
            Color::white(0.10 * icon_alpha),
            Some(if pinned { "Unpin" } else { "Pin island open" }),
            input,
        ) {
            act.toggle_pin = true;
        }
        x += isl_step;

        // Settings
        let set_btn = Rect::new(x, btn_y, isl_btn_w, 23.0);
        let set_act = active == ActiveTab::Settings;
        if set_act {
            d2d.fill_rounded_rect(set_btn, 8.0, Color::white(0.14 * icon_alpha));
        }
        if draw_icon_btn(
            d2d,
            hits,
            "isl_tb_settings",
            set_btn,
            IconId::Settings,
            isl_ico_sz,
            Color::white((if set_act { 0.96 } else { 0.52 }) * icon_alpha),
            Color::white(0.10 * icon_alpha),
            Some(if has_update {
                "Settings (SelaBar update available!)"
            } else {
                "Settings"
            }),
            input,
        ) {
            act.select_tab = Some(ActiveTab::Settings);
        }
        if has_update {
            d2d.fill_circle(
                set_btn.right() - 4.5,
                set_btn.y + 4.5,
                2.2,
                Color::rgb(52, 211, 153).with_alpha(icon_alpha),
            );
        }
    }

    act
}
