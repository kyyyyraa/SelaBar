use crate::ui::companion::{CompanionMood, CompanionRenderer, CompanionState};
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::tabs::music::draw_media_source_badge;
use crate::ui::tabs::settings::{sec_index, SettingsSection, SettingsTabState};
use crate::ui::widgets::{CursorKind, HitRegistry, UiInput, VK_ESCAPE, VK_LEFT, VK_RIGHT};
use std::f32::consts::PI;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy)]
pub struct TutorialJumpTarget {
    pub section: SettingsSection,
    pub highlight_key: &'static str,
    pub scroll_ratio: f32,
}

#[derive(Debug, Clone, Copy)]
struct TutorialSlide {
    badge_en: &'static str,
    badge_id: &'static str,
    badge_rgb: (u8, u8, u8),
    title_en: &'static str,
    title_id: &'static str,
    desc_en: &'static str,
    desc_id: &'static str,
    jump_label_en: &'static str,
    jump_label_id: &'static str,
    jump: TutorialJumpTarget,
    grad_top: (u8, u8, u8),
    grad_mid: (u8, u8, u8),
}

const SLIDES: &[TutorialSlide] = &[
    TutorialSlide {
        badge_en: "NEW",
        badge_id: "BARU",
        badge_rgb: (245, 158, 11),
        title_en: "Dive Mode & Smart Screen Control",
        title_id: "Dive Mode & Kontrol Layar",
        desc_en: "Let SelaBar click directly with your real OS cursor like SkyDive — compact borderless status beside the cursor, plus Guide annotations when you ask for explanations.",
        desc_id: "Biarkan SelaBar langsung klik layar pakai kursor asli ala SkyDive — status ringkas di dekat kursor, plus coretan Guide saat kamu minta penjelasan.",
        jump_label_en: "Open Dive Mode",
        jump_label_id: "Atur Dive Mode",
        jump: TutorialJumpTarget {
            section: SettingsSection::Assistant,
            highlight_key: "dive_mode",
            scroll_ratio: 0.62,
        },
        grad_top: (37, 99, 235),
        grad_mid: (14, 165, 233),
    },
    TutorialSlide {
        badge_en: "LIVE",
        badge_id: "LIVE",
        badge_rgb: (16, 185, 129),
        title_en: "Realtime Duplex Voice & Hybrid",
        title_id: "Live Voice Realtime & Hybrid",
        desc_en: "Talk naturally via Gemini Live or OpenAI Realtime with instant barge-in. Turn on Hybrid to pair natural voice with your chosen Router for desktop actions.",
        desc_id: "Ngobrol langsung lewat Gemini Live atau OpenAI Realtime dengan fitur barge-in. Aktifkan Hybrid agar suara ditangani Live API dan eksekusi layar oleh Router pilihanmu.",
        jump_label_en: "Open Voice Engine",
        jump_label_id: "Atur Mesin Suara",
        jump: TutorialJumpTarget {
            section: SettingsSection::Voice,
            highlight_key: "live_voice_engine",
            scroll_ratio: 0.36,
        },
        grad_top: (79, 70, 229),
        grad_mid: (14, 116, 144),
    },
    TutorialSlide {
        badge_en: "NEW",
        badge_id: "BARU",
        badge_rgb: (52, 211, 153),
        title_en: "Teleprompter + Voice Follow",
        title_id: "Teleprompter + Mode Suara",
        desc_en: "Read your script directly beneath the laptop webcam with a floating bottom control pill. Voice Mode scrolls smoothly only while you speak and pauses when silent.",
        desc_id: "Baca naskah tepat di bawah webcam lengkap dengan pil kontrol di bawah notch. Mode Suara otomatis menggulir saat kamu bicara dan berhenti saat diam.",
        jump_label_en: "Show in Layout",
        jump_label_id: "Atur di Tata Letak",
        jump: TutorialJumpTarget {
            section: SettingsSection::Layout,
            highlight_key: "teleprompter",
            scroll_ratio: 0.0,
        },
        grad_top: (5, 150, 105),
        grad_mid: (13, 148, 136),
    },
    TutorialSlide {
        badge_en: "HD",
        badge_id: "HD",
        badge_rgb: (244, 63, 94),
        title_en: "Full-Bleed HD Art & Source Badges",
        title_id: "Sampul HD & Badge Sumber Musik",
        desc_en: "Click album art in Music to expand it full-bleed with a smooth alpha fade into synced lyrics. Automatic circular badges show Spotify, YouTube Music, or YouTube.",
        desc_id: "Klik cover art di tab Music untuk memperbesar full-bleed menyatu gradasi ke lirik. Badge bulat otomatis menampilkan Spotify, YouTube Music, atau YouTube.",
        jump_label_en: "Music & Notch Settings",
        jump_label_id: "Atur Musik & Lirik",
        jump: TutorialJumpTarget {
            section: SettingsSection::Notch,
            highlight_key: "lyrics_on_closed",
            scroll_ratio: 0.85,
        },
        grad_top: (190, 24, 93),
        grad_mid: (76, 29, 149),
    },
    TutorialSlide {
        badge_en: "LIQUID",
        badge_id: "LIQUID",
        badge_rgb: (56, 189, 248),
        title_en: "Liquid Focus Metaball Satellite",
        title_id: "Satelit Focus Liquid Metaball",
        desc_en: "Focus stays cleanly inside the notch when quiet. Once music plays, the ring detaches left with a gooey liquid neck and expands snugly to MM:SS on hover.",
        desc_id: "Saat tanpa musik, Focus tetap menyatu di dalam notch. Saat musik diputar, ring memisah liquid ke kiri dan melebar pas menampilkan MM:SS ketika di-hover.",
        jump_label_en: "Notch / Island Style",
        jump_label_id: "Atur Notch & Island",
        jump: TutorialJumpTarget {
            section: SettingsSection::Notch,
            highlight_key: "shell_mode",
            scroll_ratio: 0.0,
        },
        grad_top: (2, 132, 199),
        grad_mid: (30, 64, 175),
    },
    TutorialSlide {
        badge_en: "VISUAL",
        badge_id: "VISUAL",
        badge_rgb: (251, 191, 36),
        title_en: "Volumetric Weather & Calendar",
        title_id: "Cuaca Volumetrik & Kalender",
        desc_en: "Layered Apple-style cloud icons, hourly notch forecast, and multi-city cards sit alongside a crisp frameless Calendar with today, event, and holiday markers.",
        desc_id: "Ikon cuaca awan bervolume ala Apple Weather, ramalan per jam langsung di notch, dan kartu multi-kota berdampingan dengan Kalender frameless yang tajam.",
        jump_label_en: "Weather & Companion",
        jump_label_id: "Atur Cuaca & Companion",
        jump: TutorialJumpTarget {
            section: SettingsSection::Companion,
            highlight_key: "weather",
            scroll_ratio: 0.68,
        },
        grad_top: (14, 116, 144),
        grad_mid: (37, 99, 235),
    },
    TutorialSlide {
        badge_en: "PRO TIP",
        badge_id: "TIPS",
        badge_rgb: (139, 92, 246),
        title_en: "OpenBot, Google Calendar & Search",
        title_id: "OpenBot, Google Calendar & Cari",
        desc_en: "Connect OpenBot and Google Calendar in two clicks, toggle per-agent approval hooks, and use the Search bar in Settings to jump straight to any option.",
        desc_id: "Sambungkan OpenBot & Google Calendar dalam dua klik, aktifkan hooks tiap AI agent, dan gunakan kolom Cari di Settings untuk melompat ke pengaturan mana saja.",
        jump_label_en: "Open Integrations",
        jump_label_id: "Buka Integrasi",
        jump: TutorialJumpTarget {
            section: SettingsSection::Integrations,
            highlight_key: "openbot",
            scroll_ratio: 0.0,
        },
        grad_top: (109, 40, 217),
        grad_mid: (37, 99, 235),
    },
];

pub struct TutorialState {
    pub open: bool,
    pub is_update_notice: bool,
    pub slide_idx: usize,
    pub slide_started_ms: u64,
    pub open_anim: f32,
    pub slide_fade: f32,
    pub last_rendered_slide: usize,
}

impl Default for TutorialState {
    fn default() -> Self {
        Self {
            open: false,
            is_update_notice: false,
            slide_idx: 0,
            slide_started_ms: 0,
            open_anim: 0.0,
            slide_fade: 1.0,
            last_rendered_slide: 0,
        }
    }
}

#[derive(Debug, Default)]
pub struct TutorialAction {
    pub dismiss: bool,
    pub jump_to: Option<TutorialJumpTarget>,
}

/// Returns `true` on fresh install (`last_seen` empty) or whenever the user runs a newer version
/// than the last tutorial version they viewed/skipped.
pub fn should_show_tutorial(last_seen_version: &str) -> bool {
    let seen = last_seen_version.trim().trim_start_matches(['v', 'V']);
    let cur = CURRENT_VERSION.trim().trim_start_matches(['v', 'V']);
    seen.is_empty() || seen != cur
}

pub fn apply_jump_to_settings(settings_state: &mut SettingsTabState, target: TutorialJumpTarget, now_ms: u64) {
    settings_state.section = target.section;
    settings_state.search_inp.clear();
    settings_state.voice_dropdown_open = false;
    settings_state.realtime_voice_dropdown_open = false;
    settings_state.model_dropdown_open = false;
    settings_state.search_highlight_key = Some(target.highlight_key.to_string());
    settings_state.search_highlight_until_ms = now_ms + 2_200;
    let est_h = settings_state.measured_h[sec_index(target.section)];
    settings_state.pending_scroll_y = Some((target.scroll_ratio * est_h).max(0.0));
}

impl TutorialState {
    pub fn show(&mut self, is_update_notice: bool, now_ms: u64) {
        self.open = true;
        self.is_update_notice = is_update_notice;
        self.slide_idx = 0;
        self.last_rendered_slide = 0;
        self.slide_started_ms = now_ms;
        self.open_anim = 0.0;
        self.slide_fade = 0.0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.open_anim = 0.0;
    }

    pub fn goto_slide(&mut self, idx: usize, now_ms: u64) {
        let clamped = idx.min(SLIDES.len() - 1);
        if clamped != self.slide_idx {
            self.slide_idx = clamped;
            self.slide_started_ms = now_ms;
            self.slide_fade = 0.0;
        }
    }
}

/// Renders the centered onboarding / What's New modal styled after Link 1 (`ZSte2ex71`):
/// vibrant animated demo canvas on top, deep obsidian copy/controls footer below, clickable
/// pagination dots, `Skip`, `<`, `Next`, and a direct `Open in Settings` jump button.
pub fn draw_tutorial_modal(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    full_rect: Rect,
    is_id: bool,
    state: &mut TutorialState,
    comp_renderer: &mut CompanionRenderer,
    input: &UiInput,
) -> TutorialAction {
    let mut act = TutorialAction::default();
    if !state.open {
        return act;
    }

    // Keyboard navigation
    for k in &input.keys {
        if k.vk == VK_ESCAPE {
            act.dismiss = true;
            return act;
        } else if k.vk == VK_RIGHT {
            if state.slide_idx + 1 < SLIDES.len() {
                state.goto_slide(state.slide_idx + 1, input.now_ms);
            }
        } else if k.vk == VK_LEFT && state.slide_idx > 0 {
            state.goto_slide(state.slide_idx - 1, input.now_ms);
        }
    }

    let k_open = (1.0 - (-14.0 * input.dt.max(0.001)).exp()).clamp(0.08, 1.0);
    state.open_anim += (1.0 - state.open_anim) * k_open;
    if (1.0 - state.open_anim).abs() < 0.003 {
        state.open_anim = 1.0;
    }
    if state.last_rendered_slide != state.slide_idx {
        state.last_rendered_slide = state.slide_idx;
        state.slide_fade = 0.0;
    }
    let k_fade = (1.0 - (-12.0 * input.dt.max(0.001)).exp()).clamp(0.08, 1.0);
    state.slide_fade += (1.0 - state.slide_fade) * k_fade;
    if (1.0 - state.slide_fade).abs() < 0.003 {
        state.slide_fade = 1.0;
    }
    let ease = 1.0 - (1.0 - state.open_anim).powi(3);
    let sf = 1.0 - (1.0 - state.slide_fade).powi(3);

    // Dimmed scrim over Settings window (absorbs background clicks)
    let _scrim_hit = hits.register("tut_scrim", full_rect, CursorKind::Arrow, None, input);
    d2d.fill_rect(full_rect, Color::rgba(4, 5, 9, 0.78 * ease));

    let modal_w = (full_rect.w - 48.0).clamp(520.0, 680.0);
    let modal_h = (full_rect.h - 40.0).clamp(430.0, 504.0);
    let slide_y = (1.0 - ease) * 18.0;
    let modal_r = Rect::new(
        full_rect.center_x() - modal_w * 0.5,
        full_rect.center_y() - modal_h * 0.5 + slide_y,
        modal_w,
        modal_h,
    );
    let card_rad = 20.0;
    let slide = &SLIDES[state.slide_idx.min(SLIDES.len() - 1)];

    // Base modal shell + subtle ambient halo
    d2d.fill_rounded_rect(modal_r.expand(1.5), card_rad + 1.5, Color::rgba(56, 189, 248, 0.10 * ease));
    d2d.fill_rounded_rect(modal_r, card_rad, Color::rgb(11, 13, 18));

    d2d.push_rounded_clip(modal_r, card_rad);

    // Top ~59% vibrant gradient animated demo stage
    let stage_h = (modal_r.h * 0.59).round();
    let stage_r = Rect::new(modal_r.x, modal_r.y, modal_r.w, stage_h);
    let (gt_r, gt_g, gt_b) = slide.grad_top;
    let (gm_r, gm_g, gm_b) = slide.grad_mid;
    d2d.fill_linear_rounded_rect(
        stage_r,
        0.0,
        (stage_r.x, stage_r.y),
        (stage_r.right(), stage_r.bottom()),
        &[
            (0.0, Color::rgb(gt_r, gt_g, gt_b)),
            (0.68, Color::rgb(gm_r, gm_g, gm_b)),
            (1.0, Color::rgb(11, 13, 18)),
        ],
    );
    // Soft bottom vignette blending the gradient canvas smoothly into `#0B0D12` footer
    let blend_r = Rect::new(stage_r.x, stage_r.bottom() - 48.0, stage_r.w, 50.0);
    d2d.fill_linear_rounded_rect(
        blend_r,
        0.0,
        (blend_r.x, blend_r.y),
        (blend_r.x, blend_r.bottom()),
        &[
            (0.0, Color::rgba(11, 13, 18, 0.0)),
            (1.0, Color::rgba(11, 13, 18, 1.0)),
        ],
    );

    // Top-left version pill ("Apa yang baru di v0.4.0" / "Welcome to SelaBar v0.4.0")
    let top_tag = if state.is_update_notice {
        if is_id {
            format!("Baru di v{}", CURRENT_VERSION)
        } else {
            format!("What's New in v{}", CURRENT_VERSION)
        }
    } else if is_id {
        format!("Panduan SelaBar v{}", CURRENT_VERSION)
    } else {
        format!("SelaBar v{} Guide", CURRENT_VERSION)
    };
    let tag_st = TextStyle::default()
        .size(10.0)
        .semibold()
        .color(Color::white(0.92))
        .center()
        .vcenter()
        .nowrap();
    let (tw_tag, _) = d2d.measure_text(&top_tag, 200.0, &tag_st);
    let tag_r = Rect::new(stage_r.x + 16.0, stage_r.y + 14.0, tw_tag + 20.0, 22.0);
    d2d.fill_rounded_rect(tag_r, 11.0, Color::rgba(10, 14, 24, 0.45));
    d2d.stroke_rounded_rect(tag_r, 11.0, 0.9, Color::white(0.24));
    d2d.draw_text(&top_tag, tag_r, &tag_st);

    // Top-right close button (×)
    let cls_r = Rect::new(stage_r.right() - 40.0, stage_r.y + 12.0, 26.0, 26.0);
    let cls_hit = hits.register(
        "tut_close",
        cls_r,
        CursorKind::Pointer,
        Some(if is_id { "Tutup panduan" } else { "Close guide" }.to_string()),
        input,
    );
    d2d.fill_circle(
        cls_r.center_x(),
        cls_r.center_y(),
        13.0,
        Color::rgba(10, 14, 24, if cls_hit.hovered { 0.68 } else { 0.42 }),
    );
    d2d.draw_icon(
        IconId::Close,
        Rect::new(cls_r.center_x() - 6.0, cls_r.center_y() - 6.0, 12.0, 12.0),
        Color::white(0.92),
        2.0,
        1.0,
    );
    if cls_hit.clicked {
        act.dismiss = true;
    }

    // Animated real-time 60 FPS mini-video demo for current slide
    let demo_r = Rect::new(stage_r.x + 28.0, stage_r.y + 48.0, stage_r.w - 56.0, stage_r.h - 62.0);
    let t = (input.now_ms.saturating_sub(state.slide_started_ms) as f32) / 1000.0;
    let pushed_demo = if sf < 0.99 {
        d2d.push_opacity_layer(stage_r, sf.max(0.05))
    } else {
        false
    };
    match state.slide_idx {
        0 => draw_demo_dive(d2d, demo_r, t),
        1 => draw_demo_live_voice(d2d, hits, demo_r, t, comp_renderer, input),
        2 => draw_demo_teleprompter(d2d, demo_r, t),
        3 => draw_demo_music_hd(d2d, demo_r, t),
        4 => draw_demo_focus_liquid(d2d, demo_r, t),
        5 => draw_demo_weather_calendar(d2d, demo_r, t),
        _ => draw_demo_integrations_search(d2d, demo_r, t),
    }
    if pushed_demo {
        d2d.pop_layer();
    }

    // Bottom ~41% Deep Obsidian copy + direct Settings jump + navigation bar
    let foot_r = Rect::new(modal_r.x, stage_r.bottom(), modal_r.w, modal_r.bottom() - stage_r.bottom());
    let fx = foot_r.x + 26.0;
    let fw = foot_r.w - 52.0;

    let title_txt = if is_id { slide.title_id } else { slide.title_en };
    let badge_txt = if is_id { slide.badge_id } else { slide.badge_en };
    let desc_txt = if is_id { slide.desc_id } else { slide.desc_en };
    let jump_txt = if is_id { slide.jump_label_id } else { slide.jump_label_en };

    let title_st = TextStyle::default()
        .size(18.0)
        .bold()
        .color(Color::white(0.97))
        .vcenter()
        .nowrap();
    let (ttw, _) = d2d.measure_text(title_txt, fw - 72.0, &title_st);
    let ty = foot_r.y + 8.0;
    d2d.draw_text(title_txt, Rect::new(fx, ty, ttw + 4.0, 26.0), &title_st);

    let (br_r, br_g, br_b) = slide.badge_rgb;
    let b_col = Color::rgb(br_r, br_g, br_b);
    let badge_st = TextStyle::default()
        .size(9.2)
        .bold()
        .color(Color::white(0.98))
        .center()
        .vcenter()
        .nowrap();
    let (btw, _) = d2d.measure_text(badge_txt, 80.0, &badge_st);
    let badge_r = Rect::new(fx + ttw + 12.0, ty + 4.0, btw + 14.0, 18.0);
    d2d.fill_rounded_rect(badge_r, 6.0, b_col.with_alpha(0.90));
    d2d.draw_text(badge_txt, badge_r, &badge_st);

    d2d.draw_text(
        desc_txt,
        Rect::new(fx, ty + 32.0, fw, 42.0),
        &TextStyle::default()
            .size(12.2)
            .color(Color::rgba(203, 213, 225, 0.84))
            .line_height(18.0),
    );

    // Direct pointer pill jumping straight into the matching Settings section & highlighting it
    let jst = TextStyle::default()
        .size(11.0)
        .semibold()
        .color(Color::rgb(125, 211, 252))
        .vcenter()
        .nowrap();
    let (jtw, _) = d2d.measure_text(jump_txt, 220.0, &jst);
    let jump_r = Rect::new(fx, ty + 82.0, jtw + 42.0, 28.0);
    let jump_hit = hits.register(
        "tut_jump_settings",
        jump_r,
        CursorKind::Pointer,
        Some(if is_id {
            "Tutup tutorial dan langsung sorot pengaturan ini".to_string()
        } else {
            "Close guide and jump straight to this setting".to_string()
        }),
        input,
    );
    d2d.fill_rounded_rect(
        jump_r,
        14.0,
        Color::rgba(56, 189, 248, if jump_hit.hovered { 0.22 } else { 0.12 }),
    );
    d2d.stroke_rounded_rect(
        jump_r,
        14.0,
        1.0,
        Color::rgba(56, 189, 248, if jump_hit.hovered { 0.58 } else { 0.34 }),
    );
    d2d.draw_icon(
        IconId::Sliders,
        Rect::new(jump_r.x + 11.0, jump_r.center_y() - 6.0, 12.0, 12.0),
        Color::rgb(125, 211, 252),
        1.9,
        1.0,
    );
    d2d.draw_text(
        &format!("{}  →", jump_txt),
        Rect::new(jump_r.x + 28.0, jump_r.y, jump_r.w - 34.0, jump_r.h),
        &TextStyle::default()
            .size(10.8)
            .semibold()
            .color(Color::rgb(186, 230, 253))
            .vcenter()
            .nowrap(),
    );
    if jump_hit.clicked {
        act.jump_to = Some(slide.jump);
    }

    // Footer bar: pagination dots on left; Skip, <, Next / Start on right
    let nav_y = foot_r.bottom() - 48.0;
    let mut dx = fx;
    for i in 0..SLIDES.len() {
        let is_cur = i == state.slide_idx;
        let dw = if is_cur { 22.0 } else { 7.0 };
        let dr = Rect::new(dx, nav_y + 11.0, dw, 7.0);
        let dh = hits.register(
            format!("tut_dot_{}", i),
            dr.expand(3.0),
            CursorKind::Pointer,
            None,
            input,
        );
        d2d.fill_rounded_rect(
            dr,
            3.5,
            Color::white(if is_cur { 0.96 } else if dh.hovered { 0.50 } else { 0.24 }),
        );
        if dh.clicked {
            state.goto_slide(i, input.now_ms);
        }
        dx += dw + 7.0;
    }

    let is_last = state.slide_idx + 1 >= SLIDES.len();
    let next_w = if is_last { 112.0 } else { 86.0 };
    let next_r = Rect::new(foot_r.right() - 26.0 - next_w, nav_y, next_w, 32.0);
    let next_hit = hits.register("tut_next", next_r, CursorKind::Pointer, None, input);
    d2d.fill_rounded_rect(
        next_r,
        16.0,
        if next_hit.hovered {
            Color::rgb(96, 165, 250)
        } else {
            Color::rgb(59, 130, 246)
        },
    );
    d2d.draw_text(
        if is_last {
            if is_id { "Mulai Pakai" } else { "Get Started" }
        } else if is_id {
            "Lanjut"
        } else {
            "Next"
        },
        next_r,
        &TextStyle::default()
            .size(12.0)
            .semibold()
            .color(Color::white(0.98))
            .center()
            .vcenter(),
    );
    if next_hit.clicked {
        if is_last {
            act.dismiss = true;
        } else {
            state.goto_slide(state.slide_idx + 1, input.now_ms);
        }
    }

    // Back circular button (<)
    let back_r = Rect::new(next_r.x - 42.0, nav_y, 32.0, 32.0);
    let can_back = state.slide_idx > 0;
    let back_hit = hits.register(
        "tut_back",
        back_r,
        if can_back { CursorKind::Pointer } else { CursorKind::Arrow },
        None,
        input,
    );
    d2d.fill_circle(
        back_r.center_x(),
        back_r.center_y(),
        16.0,
        Color::white(if !can_back {
            0.06
        } else if back_hit.hovered {
            0.18
        } else {
            0.11
        }),
    );
    d2d.draw_icon(
        IconId::ChevronLeft,
        Rect::new(back_r.center_x() - 7.0, back_r.center_y() - 7.0, 14.0, 14.0),
        Color::white(if can_back { 0.90 } else { 0.30 }),
        2.0,
        1.0,
    );
    if back_hit.clicked && can_back {
        state.goto_slide(state.slide_idx - 1, input.now_ms);
    }

    // Skip button
    let skip_r = Rect::new(back_r.x - 66.0, nav_y, 58.0, 32.0);
    let skip_hit = hits.register("tut_skip", skip_r, CursorKind::Pointer, None, input);
    d2d.draw_text(
        if is_id { "Lewati" } else { "Skip" },
        skip_r,
        &TextStyle::default()
            .size(11.8)
            .medium()
            .color(Color::white(if skip_hit.hovered { 0.95 } else { 0.60 }))
            .center()
            .vcenter(),
    );
    if skip_hit.clicked {
        act.dismiss = true;
    }

    d2d.pop_layer();
    d2d.stroke_rounded_rect(modal_r, card_rad, 1.0, Color::white(0.18 * ease));
    act
}

fn draw_cursor_arrow(d2d: &mut D2dEngine, x: f32, y: f32, clicking: bool) {
    let s = if clicking { 0.88 } else { 1.0 };
    if clicking {
        d2d.stroke_circle(x, y, 13.0, 1.6, Color::rgba(56, 189, 248, 0.72));
    }
    let p0 = (x, y);
    let p1 = (x, y + 15.0 * s);
    let p2 = (x + 11.0 * s, y + 11.0 * s);
    d2d.fill_triangle(p0, p1, p2, Color::rgba(8, 10, 16, 0.95));
    d2d.fill_triangle(
        (x + 1.0, y + 2.0),
        (x + 1.0, y + 12.6 * s),
        (x + 9.2 * s, y + 9.8 * s),
        Color::white(0.98),
    );
}

fn draw_demo_dive(d2d: &mut D2dEngine, area: Rect, t: f32) {
    let win_r = Rect::new(area.x + 18.0, area.y + 8.0, area.w - 36.0, area.h - 14.0);
    d2d.fill_rounded_rect(win_r, 14.0, Color::rgba(9, 12, 20, 0.82));
    d2d.stroke_rounded_rect(win_r, 14.0, 1.0, Color::white(0.18));

    // Mock browser bar
    let bar_r = Rect::new(win_r.x + 14.0, win_r.y + 12.0, win_r.w - 28.0, 24.0);
    d2d.fill_rounded_rect(bar_r, 8.0, Color::white(0.08));
    let phase = t % 5.2;
    let typed = if phase < 1.0 {
        ""
    } else if phase < 2.2 {
        let n = (((phase - 1.0) / 1.2) * 14.0).round() as usize;
        &"windah basudara"[..n.min(15)]
    } else {
        "windah basudara"
    };
    d2d.draw_icon(IconId::Search, Rect::new(bar_r.x + 8.0, bar_r.center_y() - 5.5, 11.0, 11.0), Color::white(0.55), 1.9, 1.0);
    d2d.draw_text(
        if typed.is_empty() { "Cari di layar..." } else { typed },
        Rect::new(bar_r.x + 26.0, bar_r.y, bar_r.w - 34.0, bar_r.h),
        &TextStyle::default().size(10.5).color(Color::white(if typed.is_empty() { 0.40 } else { 0.94 })).vcenter(),
    );

    // 3 video/app result cards
    let card_w = (win_r.w - 44.0) / 3.0;
    let cy = bar_r.bottom() + 18.0;
    let mut target_card = Rect::default();
    for i in 0..3 {
        let cr = Rect::new(win_r.x + 14.0 + i as f32 * (card_w + 8.0), cy, card_w, 86.0);
        if i == 0 {
            target_card = cr;
        }
        let lit = i == 0 && phase > 3.1;
        d2d.fill_rounded_rect(cr, 10.0, Color::white(if lit { 0.16 } else { 0.06 }));
        if lit {
            d2d.stroke_rounded_rect(cr, 10.0, 1.6, Color::rgba(56, 189, 248, 0.85));
        }
        d2d.fill_rounded_rect(Rect::new(cr.x + 8.0, cr.y + 8.0, cr.w - 16.0, 44.0), 6.0, Color::rgba(56 + i as u8 * 45, 130, 220, 0.36));
        d2d.fill_rounded_rect(Rect::new(cr.x + 8.0, cr.y + 58.0, cr.w - 28.0, 6.0), 3.0, Color::white(0.42));
        d2d.fill_rounded_rect(Rect::new(cr.x + 8.0, cr.y + 69.0, cr.w - 48.0, 5.0), 2.5, Color::white(0.22));
    }

    // Smooth real cursor glide from search bar -> top card + compact borderless Dive status pill
    let (mx, my, click, bubble) = if phase < 0.9 {
        let p = (phase / 0.9).clamp(0.0, 1.0);
        let e = 1.0 - (1.0 - p).powi(3);
        (win_r.right() - 60.0 + (bar_r.x + 90.0 - (win_r.right() - 60.0)) * e, win_r.bottom() - 36.0 + (bar_r.center_y() - (win_r.bottom() - 36.0)) * e, p > 0.88, "Membuka pencarian...")
    } else if phase < 2.2 {
        (bar_r.x + 90.0, bar_r.center_y(), false, "Mengetik otomatis")
    } else if phase < 3.4 {
        let p = ((phase - 2.2) / 0.9).clamp(0.0, 1.0);
        let e = 1.0 - (1.0 - p).powi(3);
        (bar_r.x + 90.0 + (target_card.center_x() - (bar_r.x + 90.0)) * e, bar_r.center_y() + (target_card.center_y() - bar_r.center_y()) * e, p > 0.88, "Mengklik hasil teratas")
    } else {
        (target_card.center_x(), target_card.center_y(), false, "✓ Selesai tanpa popup panjang")
    };

    // Guide annotation ring appears briefly when highlighted
    if phase > 3.3 && phase < 4.8 {
        let pulse = 0.5 + 0.5 * (t * 6.0).sin();
        d2d.stroke_rounded_rect(target_card.expand(3.0), 12.0, 1.8, Color::rgba(56, 189, 248, 0.45 + 0.4 * pulse));
    }

    // Borderless dark Dive status bubble beside cursor
    let bst = TextStyle::default().size(9.5).semibold().color(Color::white(0.95)).center().vcenter().nowrap();
    let (bw, _) = d2d.measure_text(bubble, 200.0, &bst);
    let br = Rect::new((mx + 14.0).min(win_r.right() - bw - 22.0), my + 12.0, bw + 18.0, 21.0);
    d2d.fill_rounded_rect(br, 10.5, Color::rgba(8, 10, 15, 0.92));
    d2d.draw_text(bubble, br, &bst);
    draw_cursor_arrow(d2d, mx, my, click);
}

fn draw_demo_live_voice(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    area: Rect,
    t: f32,
    comp_renderer: &mut CompanionRenderer,
    input: &UiInput,
) {
    let pill = Rect::new(area.center_x() - 188.0, area.center_y() - 48.0, 376.0, 96.0);
    d2d.fill_rounded_rect(pill, 26.0, Color::rgba(8, 10, 16, 0.90));
    d2d.stroke_rounded_rect(pill, 26.0, 1.0, Color::white(0.18));

    let mut cs = CompanionState::default();
    cs.mood = CompanionMood::Speaking;
    let _ = comp_renderer.draw(
        d2d,
        hits,
        "tut_voice_comp",
        Rect::new(pill.x + 18.0, pill.center_y() - 22.0, 44.0, 44.0),
        44.0,
        "cloud",
        "#CFE6FF",
        "",
        &mut cs,
        input,
    );

    // Animated waveform bars
    for i in 0..9 {
        let wave = ((t * 5.6 + i as f32 * 0.72).sin() * 0.5 + 0.5).powf(0.8);
        let bh = 8.0 + wave * 28.0;
        let bx = pill.x + 82.0 + i as f32 * 10.5;
        d2d.fill_rounded_rect(Rect::new(bx, pill.center_y() - bh * 0.5, 4.5, bh), 2.25, Color::rgba(52, 211, 153, 0.55 + 0.42 * wave));
    }

    // Hybrid routing pills on right
    let g_r = Rect::new(pill.right() - 166.0, pill.y + 18.0, 146.0, 26.0);
    let r_r = Rect::new(pill.right() - 166.0, pill.bottom() - 44.0, 146.0, 26.0);
    d2d.fill_rounded_rect(g_r, 13.0, Color::rgba(56, 189, 248, 0.16));
    d2d.stroke_rounded_rect(g_r, 13.0, 1.0, Color::rgba(56, 189, 248, 0.42));
    d2d.draw_text("Gemini Live (Suara)", g_r, &TextStyle::default().size(10.0).semibold().color(Color::rgb(186, 230, 253)).center().vcenter());

    let route_active = (t % 2.4) > 1.0;
    d2d.fill_rounded_rect(r_r, 13.0, Color::rgba(52, 211, 153, if route_active { 0.24 } else { 0.10 }));
    d2d.stroke_rounded_rect(r_r, 13.0, 1.0, Color::rgba(52, 211, 153, if route_active { 0.55 } else { 0.24 }));
    d2d.draw_text("Router Hybrid (Aksi)", r_r, &TextStyle::default().size(10.0).semibold().color(Color::rgb(167, 243, 208)).center().vcenter());

    let pulse_y = g_r.bottom() + ((t * 1.4) % 1.0) * (r_r.y - g_r.bottom());
    d2d.fill_circle(g_r.center_x(), pulse_y, 2.8, Color::rgb(52, 211, 153));
}

fn draw_demo_teleprompter(d2d: &mut D2dEngine, area: Rect, t: f32) {
    let notch_r = Rect::new(area.center_x() - 196.0, area.y + 8.0, 392.0, 126.0);
    // Webcam dot above notch
    d2d.fill_circle(area.center_x(), area.y + 3.0, 3.0, Color::rgba(52, 211, 153, 0.78));
    d2d.fill_rounded_rect(notch_r, 20.0, Color::rgba(6, 7, 11, 0.96));
    d2d.stroke_rounded_rect(notch_r, 20.0, 1.0, Color::white(0.14));

    let speaking = (t % 4.0) < 2.7;
    let scroll = (t * if speaking { 18.0 } else { 0.0 }) % 72.0;

    // Eye-line guide band
    let guide_r = Rect::new(notch_r.x + 18.0, notch_r.y + 38.0, notch_r.w - 36.0, 26.0);
    d2d.fill_rounded_rect(guide_r, 8.0, Color::white(0.05));
    let ac = if speaking { Color::rgb(52, 211, 153) } else { Color::rgb(251, 191, 36) };
    d2d.fill_triangle((guide_r.x - 7.0, guide_r.center_y() - 4.0), (guide_r.x - 1.0, guide_r.center_y()), (guide_r.x - 7.0, guide_r.center_y() + 4.0), ac);
    d2d.fill_triangle((guide_r.right() + 7.0, guide_r.center_y() - 4.0), (guide_r.right() + 1.0, guide_r.center_y()), (guide_r.right() + 7.0, guide_r.center_y() + 4.0), ac);

    d2d.push_rounded_clip(notch_r.inset(14.0, 12.0), 12.0);
    let lines = [
        "Halo semuanya, selamat datang di sesi hari ini.",
        "Kontak mata tetap natural tepat di bawah kamera.",
        "Teks berjalan otomatis saat kamu mulai berbicara.",
        "Dan berhenti mulus saat kamu sedang jeda diam.",
    ];
    for (i, line) in lines.iter().enumerate() {
        let ly = notch_r.y + 42.0 + i as f32 * 26.0 - scroll * 0.65;
        let dist = (ly - (notch_r.y + 42.0)).abs();
        let alpha = (1.0 - dist / 64.0).clamp(0.18, 0.96);
        d2d.draw_text(
            line,
            Rect::new(notch_r.x + 26.0, ly, notch_r.w - 52.0, 20.0),
            &TextStyle::default().size(12.0).semibold().color(Color::white(alpha)).center().vcenter(),
        );
    }
    d2d.pop_layer();

    // Floating control pill underneath notch
    let pill_r = Rect::new(area.center_x() - 152.0, notch_r.bottom() + 10.0, 304.0, 32.0);
    d2d.fill_rounded_rect(pill_r, 16.0, Color::rgba(6, 7, 11, 0.96));
    d2d.stroke_rounded_rect(pill_r, 16.0, 1.0, Color::white(0.16));
    d2d.fill_rounded_rect(Rect::new(pill_r.x + 6.0, pill_r.y + 5.0, 62.0, 22.0), 11.0, Color::rgb(52, 211, 153));
    d2d.draw_text("Jeda", Rect::new(pill_r.x + 6.0, pill_r.y + 5.0, 62.0, 22.0), &TextStyle::default().size(10.0).bold().color(Color::rgb(10, 12, 16)).center().vcenter());
    d2d.draw_text("−  1.0x  +", Rect::new(pill_r.x + 76.0, pill_r.y, 76.0, pill_r.h), &TextStyle::default().size(10.0).semibold().color(Color::white(0.84)).center().vcenter());

    let vr = Rect::new(pill_r.x + 158.0, pill_r.y + 5.0, 82.0, 22.0);
    d2d.fill_rounded_rect(vr, 11.0, ac.with_alpha(0.22));
    d2d.stroke_rounded_rect(vr, 11.0, 1.0, ac.with_alpha(0.55));
    d2d.draw_text("Suara", Rect::new(vr.x + 8.0, vr.y, 44.0, vr.h), &TextStyle::default().size(10.0).semibold().color(Color::white(0.95)).vcenter());
    for i in 0..3 {
        let bh = if speaking { 4.0 + ((t * 9.0 + i as f32 * 1.4).sin() * 0.5 + 0.5) * 9.0 } else { 3.0 };
        d2d.fill_rounded_rect(Rect::new(vr.right() - 21.0 + i as f32 * 4.5, vr.center_y() - bh * 0.5, 2.5, bh), 1.25, ac);
    }
    d2d.draw_text("A-  A+", Rect::new(pill_r.right() - 56.0, pill_r.y, 46.0, pill_r.h), &TextStyle::default().size(9.5).semibold().color(Color::white(0.75)).center().vcenter());
}

fn draw_demo_music_hd(d2d: &mut D2dEngine, area: Rect, t: f32) {
    let shell_r = Rect::new(area.center_x() - 208.0, area.center_y() - 78.0, 416.0, 156.0);
    d2d.fill_rounded_rect(shell_r, 22.0, Color::rgba(6, 7, 11, 0.96));
    d2d.stroke_rounded_rect(shell_r, 22.0, 1.0, Color::white(0.14));

    // Full-bleed gradient artwork fading smoothly right via D2D linear alpha mask!
    d2d.push_rounded_clip(shell_r, 22.0);
    let hero_r = Rect::new(shell_r.x, shell_r.y, 240.0, shell_r.h);
    let pushed = d2d.push_linear_alpha_mask_layer(
        hero_r,
        (hero_r.x + 110.0, hero_r.center_y()),
        (hero_r.right(), hero_r.center_y()),
        &[(0.0, 1.0), (0.38, 0.85), (0.72, 0.30), (1.0, 0.0)],
    );
    d2d.fill_linear_rounded_rect(
        hero_r,
        0.0,
        (hero_r.x, hero_r.y),
        (hero_r.right(), hero_r.bottom()),
        &[
            (0.0, Color::rgb(244, 114, 182)),
            (0.45, Color::rgb(139, 92, 246)),
            (1.0, Color::rgb(17, 24, 39)),
        ],
    );
    d2d.fill_circle(hero_r.x + 86.0, hero_r.y + 66.0, 38.0, Color::rgba(254, 240, 138, 0.35));
    d2d.fill_linear_rounded_rect(
        Rect::new(hero_r.x, hero_r.y + 52.0, hero_r.w, hero_r.h - 52.0),
        0.0,
        (hero_r.x, hero_r.y + 52.0),
        (hero_r.x, hero_r.bottom()),
        &[(0.0, Color::rgba(6, 7, 11, 0.0)), (1.0, Color::rgba(6, 7, 11, 0.92))],
    );
    if pushed {
        d2d.pop_layer();
    }
    d2d.pop_layer();

    let svc = if ((t / 2.2) as i32) % 2 == 0 { "youtube_music" } else { "spotify" };
    draw_media_source_badge(d2d, shell_r.x + 22.0, shell_r.y + 22.0, 10.5, svc);

    d2d.draw_text("Stuck (HD Cover)", Rect::new(shell_r.x + 18.0, shell_r.bottom() - 62.0, 170.0, 20.0), &TextStyle::default().size(13.0).bold().color(Color::white(0.98)));
    d2d.draw_text("LANY", Rect::new(shell_r.x + 18.0, shell_r.bottom() - 42.0, 150.0, 16.0), &TextStyle::default().size(10.5).color(Color::white(0.75)));
    d2d.fill_rounded_rect(Rect::new(shell_r.x + 18.0, shell_r.bottom() - 20.0, 156.0, 3.5), 1.75, Color::white(0.24));
    d2d.fill_rounded_rect(Rect::new(shell_r.x + 18.0, shell_r.bottom() - 20.0, 62.0 + ((t * 14.0) % 86.0), 3.5), 1.75, Color::white(0.96));

    // Synced lyrics on right
    let lyr = [
        "I'm, I'm stuck on you, wow",
        "I'm, I'm stuck on you",
        "How could I ever go on",
        "Falling asleep on the line",
    ];
    let cur = ((t / 1.4) as usize) % lyr.len();
    for (i, line) in lyr.iter().enumerate() {
        let is_cur = i == cur;
        d2d.draw_text(
            line,
            Rect::new(shell_r.x + 206.0, shell_r.y + 34.0 + i as f32 * 25.0, 194.0, 20.0),
            &TextStyle::default()
                .size(if is_cur { 12.2 } else { 10.8 })
                .bold()
                .color(Color::white(if is_cur { 0.98 } else { 0.38 }))
                .vcenter(),
        );
    }
}

fn draw_demo_focus_liquid(d2d: &mut D2dEngine, area: Rect, t: f32) {
    let phase = t % 4.6;
    let vis = if phase < 1.2 {
        (phase / 0.85).clamp(0.0, 1.0)
    } else if phase < 3.6 {
        1.0
    } else {
        (1.0 - (phase - 3.6) / 0.8).clamp(0.0, 1.0)
    };
    let hov = if phase > 1.7 && phase < 3.2 {
        ((phase - 1.7) / 0.35).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let island_r = Rect::new(area.center_x() - 106.0, area.center_y() - 18.0, 254.0, 36.0);
    let base_h = 36.0;
    let sat_w = base_h + (82.0 - base_h) * hov;
    let gap = 14.0 * vis;
    let anchor_right = island_r.x + base_h;
    let target_right = island_r.x - gap;
    let sat_right = anchor_right + (target_right - anchor_right) * vis;
    let sat_r = Rect::new(sat_right - sat_w, island_r.y, sat_w, base_h);

    if vis > 0.04 && vis < 0.92 {
        let pinch = ((vis - 0.14) / 0.72).clamp(0.0, 1.0);
        d2d.fill_metaball_bridge(
            sat_r.right() - base_h * 0.5,
            island_r.x + base_h * 0.5,
            island_r.center_y(),
            base_h * 0.5,
            base_h * 0.5,
            pinch,
            Color::rgba(6, 7, 11, 0.98),
            None,
        );
    }

    d2d.fill_rounded_rect(island_r, 18.0, Color::rgba(6, 7, 11, 0.98));
    d2d.stroke_rounded_rect(island_r, 18.0, 1.0, Color::white(0.14));
    d2d.draw_text("♪  Semua aku bisa  ·  16:16", island_r.inset(16.0, 0.0), &TextStyle::default().size(11.0).semibold().color(Color::white(0.90)).center().vcenter());

    if vis > 0.04 {
        d2d.fill_rounded_rect(sat_r, 18.0, Color::rgba(6, 7, 11, 0.98));
        if vis > 0.65 {
            d2d.stroke_rounded_rect(sat_r, 18.0, 1.0, Color::white(0.15 * ((vis - 0.65) / 0.35)));
        }
        let ring_cx = sat_r.right() - base_h * 0.5;
        d2d.draw_ring_arc(ring_cx, sat_r.center_y(), 11.0, 0.64, 2.4, Color::white(0.16), Color::rgb(186, 230, 253));
        if hov < 0.5 {
            d2d.draw_text("24", Rect::new(ring_cx - 12.0, sat_r.center_y() - 9.0, 24.0, 18.0), &TextStyle::default().size(9.5).bold().color(Color::white(0.95 * (1.0 - hov * 2.0))).center().vcenter());
        } else {
            d2d.draw_text("24:51", Rect::new(sat_r.x + 8.0, sat_r.y, 40.0, sat_r.h), &TextStyle::default().size(11.0).semibold().color(Color::white(0.95 * hov)).center().vcenter());
        }
        if phase > 1.5 && phase < 3.4 {
            draw_cursor_arrow(d2d, sat_r.center_x() + 6.0, sat_r.center_y() + 6.0, false);
        }
    }
}

fn draw_demo_weather_calendar(d2d: &mut D2dEngine, area: Rect, t: f32) {
    let bob = (t * 2.2).sin() * 3.0;
    let wc = Rect::new(area.center_x() - 188.0, area.center_y() - 58.0, 176.0, 116.0);
    d2d.fill_linear_rounded_rect(
        wc,
        20.0,
        (wc.x, wc.y),
        (wc.right(), wc.bottom()),
        &[(0.0, Color::rgba(14, 165, 233, 0.42)), (1.0, Color::rgba(15, 23, 42, 0.88))],
    );
    d2d.stroke_rounded_rect(wc, 20.0, 1.0, Color::white(0.18));
    d2d.draw_icon(IconId::CloudRain, Rect::new(wc.x + 18.0, wc.y + 18.0 + bob, 44.0, 44.0), Color::white(1.0), 1.0, 1.0);
    d2d.draw_text("26°", Rect::new(wc.x + 70.0, wc.y + 16.0, 90.0, 38.0), &TextStyle::default().size(28.0).bold().color(Color::white(0.98)).vcenter());
    d2d.draw_text("Purwokerto · Hujan", Rect::new(wc.x + 18.0, wc.bottom() - 36.0, wc.w - 30.0, 20.0), &TextStyle::default().size(11.0).medium().color(Color::white(0.84)).vcenter());

    let cc = Rect::new(wc.right() + 16.0, wc.y, 184.0, 116.0);
    d2d.fill_rounded_rect(cc, 20.0, Color::rgba(9, 12, 20, 0.90));
    d2d.stroke_rounded_rect(cc, 20.0, 1.0, Color::white(0.16));
    d2d.draw_text("Desember 2026", Rect::new(cc.x + 14.0, cc.y + 10.0, 150.0, 18.0), &TextStyle::default().size(11.0).bold().color(Color::white(0.94)).vcenter());
    for row in 0..3 {
        for col in 0..7 {
            let day = 14 + row * 7 + col;
            if day > 31 {
                continue;
            }
            let cx = cc.x + 14.0 + col as f32 * 22.8;
            let cy = cc.y + 38.0 + row as f32 * 24.0;
            let dr = Rect::new(cx, cy, 20.0, 20.0);
            if day == 25 {
                d2d.fill_circle(dr.center_x(), dr.center_y(), 9.5, Color::rgb(59, 130, 246));
            } else if day == 23 {
                d2d.stroke_circle(dr.center_x(), dr.center_y(), 9.0, 1.2, Color::rgb(96, 165, 250));
            }
            let col_txt = if col == 6 {
                Color::rgb(248, 113, 113)
            } else {
                Color::white(0.90)
            };
            d2d.draw_text(&format!("{}", day), dr, &TextStyle::default().size(9.5).semibold().color(col_txt).center().vcenter());
            if day == 16 || day == 24 {
                d2d.fill_circle(dr.center_x(), dr.bottom() + 0.5, 1.6, Color::rgb(52, 211, 153));
            }
        }
    }
}

fn draw_demo_integrations_search(d2d: &mut D2dEngine, area: Rect, t: f32) {
    let ob = Rect::new(area.center_x() - 186.0, area.y + 22.0, 178.0, 56.0);
    let gc = Rect::new(ob.right() + 16.0, ob.y, 178.0, 56.0);
    d2d.fill_rounded_rect(ob, 14.0, Color::rgba(9, 12, 20, 0.88));
    d2d.stroke_rounded_rect(ob, 14.0, 1.0, Color::rgba(139, 92, 246, 0.45));
    d2d.draw_icon(IconId::LogoOpenBot, Rect::new(ob.x + 14.0, ob.center_y() - 13.0, 26.0, 26.0), Color::white(1.0), 1.0, 1.0);
    d2d.draw_text("OpenBot 2-Arah", Rect::new(ob.x + 48.0, ob.y, 120.0, ob.h), &TextStyle::default().size(11.5).semibold().color(Color::white(0.94)).vcenter());

    d2d.fill_rounded_rect(gc, 14.0, Color::rgba(9, 12, 20, 0.88));
    d2d.stroke_rounded_rect(gc, 14.0, 1.0, Color::rgba(52, 211, 153, 0.42));
    d2d.draw_icon(IconId::LogoGmail, Rect::new(gc.x + 14.0, gc.center_y() - 13.0, 26.0, 26.0), Color::white(1.0), 1.0, 1.0);
    d2d.draw_text("Google Calendar", Rect::new(gc.x + 48.0, gc.y, 120.0, gc.h), &TextStyle::default().size(11.5).semibold().color(Color::white(0.94)).vcenter());

    // Live Settings Search preview pill
    let sr = Rect::new(area.center_x() - 186.0, ob.bottom() + 20.0, 372.0, 34.0);
    d2d.fill_rounded_rect(sr, 17.0, Color::rgba(9, 12, 20, 0.92));
    d2d.stroke_rounded_rect(sr, 17.0, 1.1, Color::rgba(56, 189, 248, 0.48));
    d2d.draw_icon(IconId::Search, Rect::new(sr.x + 13.0, sr.center_y() - 6.5, 13.0, 13.0), Color::rgb(125, 211, 252), 1.9, 1.0);
    let q = "teleprompter";
    let n = (((t * 5.0) as usize) % (q.len() + 6)).min(q.len());
    let cur_q = &q[..n];
    d2d.draw_text(
        if cur_q.is_empty() { "Cari pengaturan..." } else { cur_q },
        Rect::new(sr.x + 34.0, sr.y, sr.w - 48.0, sr.h),
        &TextStyle::default().size(11.5).medium().color(Color::white(if cur_q.is_empty() { 0.42 } else { 0.94 })).vcenter(),
    );
    let _ = PI;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tutorial_shows_on_fresh_install_and_every_version_update() {
        assert!(should_show_tutorial(""));
        assert!(should_show_tutorial("   "));
        assert!(should_show_tutorial("0.3.3"));
        assert!(should_show_tutorial("v0.3.2"));
        assert!(!should_show_tutorial(CURRENT_VERSION));
        assert!(!should_show_tutorial(&format!("v{}", CURRENT_VERSION)));
    }
}
