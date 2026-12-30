use crate::ui::companion::{CompanionMood, CompanionRenderer, CompanionState};
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::tabs::music::draw_media_source_badge;
use crate::ui::tabs::settings::{sec_index, SettingsSection, SettingsTabState};
use crate::ui::widgets::{
    scale_rect_center, CursorKind, HitRegistry, UiInput, VK_ESCAPE, VK_LEFT, VK_RIGHT,
};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const LOOP_SECS: f32 = 9.0;
const BEAT1_END: f32 = 2.8;
const BEAT2_END: f32 = 5.6;

#[derive(Debug, Clone, Copy)]
pub struct TutorialJumpTarget {
    pub section: SettingsSection,
    pub highlight_key: &'static str,
    pub scroll_ratio: f32,
}

#[derive(Debug, Clone, Copy)]
struct TutorialSlide {
    title_en: &'static str,
    title_id: &'static str,
    desc_en: &'static str,
    desc_id: &'static str,
    jump_label_en: &'static str,
    jump_label_id: &'static str,
    jump: TutorialJumpTarget,
}

const UPDATE_JUMP: TutorialJumpTarget = TutorialJumpTarget {
    section: SettingsSection::General,
    highlight_key: "update",
    scroll_ratio: 0.34,
};

const UPDATE_DESC_ID: &str = "Versi ini membawa perbaikan suara dan kalender, pengamanan installer dan clipboard, suara yang menutup sendiri, serta tombol dan gerakan yang lebih halus.";
const UPDATE_DESC_EN: &str = "This update improves voice and calendar reliability, hardens installer and clipboard safety, adds auto-closing voice, and polishes UI motion and button feedback.";

const SLIDES: &[TutorialSlide] = &[
    TutorialSlide {
        title_en: "Open the notch & switch tabs",
        title_id: "Buka notch & pindah tab",
        desc_en: "Move your cursor to the top edge of the screen to open SelaBar, then click a tab or swipe two fingers on the trackpad.",
        desc_id: "Arahkan kursor ke tepi atas layar untuk membuka SelaBar, lalu klik ikon tab atau geser dua jari di trackpad.",
        jump_label_en: "Notch Style & Size",
        jump_label_id: "Bentuk & Ukuran Notch",
        jump: TutorialJumpTarget {
            section: SettingsSection::Notch,
            highlight_key: "shell_mode",
            scroll_ratio: 0.0,
        },
    },
    TutorialSlide {
        title_en: "Talk hands-free by voice",
        title_id: "Ngobrol pakai suara",
        desc_en: "Press Ctrl+Alt+V to start talking. When done, just say \"thanks\", and SelaBar replies first before closing itself.",
        desc_id: "Tekan Ctrl+Alt+V untuk mulai bicara. Selesai dipakai, cukup bilang \"makasih\", asisten akan membalas lalu menutup sendiri.",
        jump_label_en: "Voice & Shortcuts",
        jump_label_id: "Atur Suara & Pintasan",
        jump: TutorialJumpTarget {
            section: SettingsSection::Voice,
            highlight_key: "live_voice_engine",
            scroll_ratio: 0.0,
        },
    },
    TutorialSlide {
        title_en: "Let SelaBar work on your screen",
        title_id: "Bantu kerjakan tugas di layar",
        desc_en: "Ask SelaBar to open apps or click buttons for you. Before risky actions like deleting files, it asks your permission first.",
        desc_id: "Minta SelaBar membuka aplikasi atau klik tombol. Sebelum aksi berisiko seperti menghapus berkas, SelaBar minta izin dulu.",
        jump_label_en: "Action Permissions",
        jump_label_id: "Atur Izin Aksi",
        jump: TutorialJumpTarget {
            section: SettingsSection::Assistant,
            highlight_key: "ai_access_mode",
            scroll_ratio: 0.56,
        },
    },
    TutorialSlide {
        title_en: "Manage browser tabs by voice",
        title_id: "Atur tab browser lewat suara",
        desc_en: "Ask \"what tabs are open\" or say \"switch to YouTube\". It still works even when your browser tab bar is hidden.",
        desc_id: "Tanyakan \"tab apa aja yang kebuka\" atau bilang \"pindah ke tab YouTube\". Tetap jalan walau bilah tab tersembunyi.",
        jump_label_en: "Voice Settings",
        jump_label_id: "Buka Setelan Suara",
        jump: TutorialJumpTarget {
            section: SettingsSection::Voice,
            highlight_key: "live_voice_engine",
            scroll_ratio: 0.0,
        },
    },
    TutorialSlide {
        title_en: "Music controls & synced lyrics",
        title_id: "Kontrol musik & lirik otomatis",
        desc_en: "Control Spotify or YouTube right from the notch, see the player source, and follow lyrics on both closed and open notch.",
        desc_id: "Atur pemutar Spotify atau YouTube langsung dari notch, lihat sumber lagunya, dan ikuti lirik di notch tertutup maupun terbuka.",
        jump_label_en: "Lyrics on Closed Notch",
        jump_label_id: "Lirik di Notch Tertutup",
        jump: TutorialJumpTarget {
            section: SettingsSection::Notch,
            highlight_key: "lyrics_on_closed",
            scroll_ratio: 0.88,
        },
    },
    TutorialSlide {
        title_en: "Focus timer & Teleprompter",
        title_id: "Timer Focus & Teleprompter",
        desc_en: "Keep a Focus countdown beside your music, or open the Teleprompter below your webcam that scrolls while you speak.",
        desc_id: "Pantau timer Focus di sisi notch, atau buka Teleprompter tepat di bawah kamera yang bergulir hanya saat kamu bicara.",
        jump_label_en: "Choose Visible Tabs",
        jump_label_id: "Atur Tab Tata Letak",
        jump: TutorialJumpTarget {
            section: SettingsSection::Layout,
            highlight_key: "layout_tabs",
            scroll_ratio: 0.0,
        },
    },
    TutorialSlide {
        title_en: "Connect apps & search settings",
        title_id: "Hubungkan integrasi & cari setelan",
        desc_en: "Link Google Calendar or OpenBot under Integrations, and use the Search box at top left to jump to any setting fast.",
        desc_id: "Sambungkan Google Calendar atau OpenBot di Integrasi, lalu pakai kotak Cari di kiri atas untuk menuju setelan apa saja.",
        jump_label_en: "Open Integrations",
        jump_label_id: "Buka Integrasi",
        jump: TutorialJumpTarget {
            section: SettingsSection::Integrations,
            highlight_key: "google_calendar",
            scroll_ratio: 0.0,
        },
    },
];

pub fn slide_count(is_update_notice: bool) -> usize {
    if is_update_notice {
        SLIDES.len() + 1
    } else {
        SLIDES.len()
    }
}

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

pub fn apply_jump_to_settings(
    settings_state: &mut SettingsTabState,
    target: TutorialJumpTarget,
    now_ms: u64,
) {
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
        let max_idx = slide_count(self.is_update_notice).saturating_sub(1);
        let clamped = idx.min(max_idx);
        if clamped != self.slide_idx {
            self.slide_idx = clamped;
            self.slide_started_ms = now_ms;
            self.slide_fade = 0.0;
        }
    }
}

#[inline]
fn seg(t: f32, start: f32, end: f32) -> f32 {
    if end <= start {
        return 1.0;
    }
    ((t - start) / (end - start)).clamp(0.0, 1.0)
}

#[inline]
fn ease_out(p: f32) -> f32 {
    let q = 1.0 - p.clamp(0.0, 1.0);
    1.0 - q * q * q
}

#[inline]
fn ease_in_out(p: f32) -> f32 {
    let x = p.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) * 0.5
    }
}

#[inline]
fn lerp(a: f32, b: f32, p: f32) -> f32 {
    a + (b - a) * p
}

/// Renders the centered onboarding / What's New modal with a consistent desktop stage,
/// interactive 9-second story demos styled like real SelaBar, and concise plain-language copy.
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

    let total_slides = slide_count(state.is_update_notice);
    if state.slide_idx >= total_slides {
        state.slide_idx = total_slides.saturating_sub(1);
    }

    for k in &input.keys {
        if k.vk == VK_ESCAPE {
            act.dismiss = true;
            return act;
        } else if k.vk == VK_RIGHT {
            if state.slide_idx + 1 < total_slides {
                state.goto_slide(state.slide_idx + 1, input.now_ms);
            }
        } else if k.vk == VK_LEFT && state.slide_idx > 0 {
            state.goto_slide(state.slide_idx - 1, input.now_ms);
        }
    }

    if !hits.animations_enabled() {
        state.open_anim = 1.0;
        state.slide_fade = 1.0;
        state.last_rendered_slide = state.slide_idx;
    } else {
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
    }
    let ease = ease_out(state.open_anim);
    let sf = ease_out(state.slide_fade);

    let _scrim_hit = hits.register("tut_scrim", full_rect, CursorKind::Arrow, None, input);
    d2d.fill_rect(full_rect, Color::rgba(4, 5, 8, 0.80 * ease));

    let modal_w = (full_rect.w - 36.0).clamp(520.0, 704.0);
    let modal_h = (full_rect.h - 28.0).clamp(444.0, 540.0);
    let slide_y = (1.0 - ease) * 14.0;
    let modal_r = Rect::new(
        full_rect.center_x() - modal_w * 0.5,
        full_rect.center_y() - modal_h * 0.5 + slide_y,
        modal_w,
        modal_h,
    );
    let card_rad = 18.0;

    d2d.fill_rounded_rect(modal_r, card_rad, Color::rgb(13, 15, 20));
    d2d.push_rounded_clip(modal_r, card_rad);

    // Top stage (~63% height so the zoomed-in desktop & notch have generous room)
    let stage_h = (modal_r.h * 0.63).round();
    let stage_r = Rect::new(modal_r.x, modal_r.y, modal_r.w, stage_h);
    d2d.fill_linear_rounded_rect(
        stage_r,
        0.0,
        (stage_r.x, stage_r.y),
        (stage_r.x, stage_r.bottom()),
        &[
            (0.0, Color::rgb(20, 23, 30)),
            (1.0, Color::rgb(15, 17, 23)),
        ],
    );
    d2d.draw_line(
        stage_r.x,
        stage_r.bottom(),
        stage_r.right(),
        stage_r.bottom(),
        1.0,
        Color::white(0.07),
    );

    let showing_update = state.is_update_notice && state.slide_idx == 0;
    let howto_idx = if state.is_update_notice {
        state.slide_idx.saturating_sub(1).min(SLIDES.len() - 1)
    } else {
        state.slide_idx.min(SLIDES.len() - 1)
    };

    let top_tag = if showing_update {
        if is_id {
            format!("Pembaruan v{}", CURRENT_VERSION)
        } else {
            format!("Update v{}", CURRENT_VERSION)
        }
    } else if is_id {
        format!("Panduan SelaBar · {}/{}", state.slide_idx + 1, total_slides)
    } else {
        format!("SelaBar Guide · {}/{}", state.slide_idx + 1, total_slides)
    };
    let tag_st = TextStyle::default()
        .size(10.5)
        .medium()
        .color(Color::white(0.62))
        .vcenter()
        .nowrap();
    d2d.draw_text(
        &top_tag,
        Rect::new(stage_r.x + 20.0, stage_r.y + 10.0, 240.0, 22.0),
        &tag_st,
    );

    let cls_r = Rect::new(stage_r.right() - 36.0, stage_r.y + 8.0, 26.0, 26.0);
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
        Color::white(if cls_hit.hovered { 0.14 } else { 0.06 }),
    );
    d2d.draw_icon(
        IconId::Close,
        Rect::new(cls_r.center_x() - 5.5, cls_r.center_y() - 5.5, 11.0, 11.0),
        Color::white(if cls_hit.hovered { 0.96 } else { 0.76 }),
        1.9,
        1.0,
    );
    if cls_hit.clicked {
        act.dismiss = true;
    }

    let demo_r = Rect::new(
        stage_r.x + 18.0,
        stage_r.y + 36.0,
        stage_r.w - 36.0,
        stage_r.h - 42.0,
    );
    let t = (input.now_ms.saturating_sub(state.slide_started_ms) as f32) / 1000.0;
    let pushed_demo = if sf < 0.99 {
        d2d.push_opacity_layer(stage_r, sf.max(0.05))
    } else {
        false
    };
    if showing_update {
        draw_update_notice_stage(d2d, demo_r, is_id, t);
    } else {
        match howto_idx {
            0 => draw_story_notch_tabs(d2d, hits, demo_r, is_id, t, comp_renderer, input),
            1 => draw_story_voice_goodbye(d2d, hits, demo_r, is_id, t, comp_renderer, input),
            2 => draw_story_screen_approval(d2d, demo_r, is_id, t),
            3 => draw_story_browser_tabs(d2d, demo_r, is_id, t),
            4 => draw_story_music_lyrics(d2d, demo_r, is_id, t),
            5 => draw_story_focus_teleprompter(d2d, demo_r, is_id, t),
            _ => draw_story_integrations_search(d2d, demo_r, is_id, t),
        }
    }
    if pushed_demo {
        d2d.pop_layer();
    }

    // Bottom footer: title, max 2-line plain description, Settings link, and navigation
    let foot_r = Rect::new(
        modal_r.x,
        stage_r.bottom(),
        modal_r.w,
        modal_r.bottom() - stage_r.bottom(),
    );
    let fx = foot_r.x + 22.0;
    let fw = foot_r.w - 44.0;
    let compact_h = foot_r.h < 185.0;

    let update_title = if is_id {
        format!("Yang baru di v{}", CURRENT_VERSION)
    } else {
        format!("What's new in v{}", CURRENT_VERSION)
    };
    let title_txt: &str = if showing_update {
        &update_title
    } else if is_id {
        SLIDES[howto_idx].title_id
    } else {
        SLIDES[howto_idx].title_en
    };
    let desc_txt: &str = if showing_update {
        if is_id { UPDATE_DESC_ID } else { UPDATE_DESC_EN }
    } else if is_id {
        SLIDES[howto_idx].desc_id
    } else {
        SLIDES[howto_idx].desc_en
    };
    let jump_txt: &str = if showing_update {
        if is_id { "Pembaruan Aplikasi" } else { "App Updates" }
    } else if is_id {
        SLIDES[howto_idx].jump_label_id
    } else {
        SLIDES[howto_idx].jump_label_en
    };
    let jump_target = if showing_update {
        UPDATE_JUMP
    } else {
        SLIDES[howto_idx].jump
    };

    let ty = foot_r.y + if compact_h { 10.0 } else { 14.0 };
    d2d.draw_text(
        title_txt,
        Rect::new(fx, ty, fw, 24.0),
        &TextStyle::default()
            .size(16.0)
            .bold()
            .color(Color::white(0.96))
            .vcenter()
            .nowrap()
            .ellipsis(),
    );

    let desc_y = ty + if compact_h { 24.0 } else { 26.0 };
    d2d.draw_text(
        desc_txt,
        Rect::new(fx, desc_y, fw, 36.0),
        &TextStyle::default()
            .size(11.8)
            .color(Color::rgba(203, 213, 225, 0.82))
            .line_height(17.0),
    );

    let full_jump = format!("{}  →", jump_txt);
    let jst = TextStyle::default()
        .size(11.0)
        .medium()
        .color(Color::rgb(186, 230, 253))
        .vcenter()
        .nowrap();
    let (jtw, _) = d2d.measure_text(&full_jump, fw - 36.0, &jst);
    let jump_y = desc_y + if compact_h { 38.0 } else { 42.0 };
    let jump_w = (jtw.ceil() + 38.0).min(fw);
    let jump_r = Rect::new(fx, jump_y, jump_w, 26.0);
    let jump_hit = hits.register(
        "tut_jump_settings",
        jump_r,
        CursorKind::Pointer,
        Some(if is_id {
            "Tutup panduan dan buka pengaturan ini".to_string()
        } else {
            "Close guide and open this setting".to_string()
        }),
        input,
    );
    d2d.fill_rounded_rect(
        jump_r,
        13.0,
        Color::white(if jump_hit.hovered { 0.11 } else { 0.06 }),
    );
    d2d.stroke_rounded_rect(
        jump_r,
        13.0,
        1.0,
        Color::white(if jump_hit.hovered { 0.24 } else { 0.12 }),
    );
    d2d.draw_icon(
        IconId::Sliders,
        Rect::new(jump_r.x + 10.0, jump_r.center_y() - 5.5, 11.0, 11.0),
        Color::rgb(125, 211, 252),
        1.8,
        1.0,
    );
    d2d.draw_text(
        &full_jump,
        Rect::new(jump_r.x + 26.0, jump_r.y, (jump_r.w - 32.0).max(0.0), jump_r.h),
        &jst,
    );
    if jump_hit.clicked {
        act.jump_to = Some(jump_target);
    }

    let nav_y = foot_r.bottom() - if compact_h { 38.0 } else { 42.0 };
    // Liquid sliding page dots: fixed slot pitch + gliding elongated active capsule
    let (dot_pos, dot_stretch) = hits.step_segmented("tut_dots", state.slide_idx as f32, input.dt);
    let dot_h = 6.5;
    let dot_base_w = 6.5;
    let dot_active_w = 20.0;
    let dot_gap = 6.5;
    let dot_y = nav_y + 11.5;
    let mut dot_rects: Vec<Rect> = Vec::with_capacity(total_slides);
    let mut dx = fx;
    for i in 0..total_slides {
        let weight = (1.0 - (dot_pos - i as f32).abs()).clamp(0.0, 1.0);
        let dw = dot_base_w + (dot_active_w - dot_base_w) * weight;
        let dr = Rect::new(dx, dot_y, dw, dot_h);
        let dh = hits.register(
            format!("tut_dot_{}", i),
            dr.expand(3.5),
            CursorKind::Pointer,
            None,
            input,
        );
        let alpha = 0.22 + (if dh.hovered { 0.30 } else { 0.0 }) * (1.0 - weight);
        d2d.fill_rounded_rect(dr, dot_h * 0.5, Color::white(alpha));
        if dh.clicked {
            state.goto_slide(i, input.now_ms);
        }
        dot_rects.push(dr);
        dx += dw + dot_gap;
    }
    if !dot_rects.is_empty() {
        let clamped = dot_pos.clamp(0.0, (dot_rects.len() - 1) as f32);
        let i0 = (clamped.floor() as usize).min(dot_rects.len() - 1);
        let i1 = (i0 + 1).min(dot_rects.len() - 1);
        let frac = clamped - i0 as f32;
        let cx = dot_rects[i0].center_x() + (dot_rects[i1].center_x() - dot_rects[i0].center_x()) * frac;
        let extra = (dot_stretch.abs() * 14.0).min(7.0);
        let pill_w = dot_active_w + extra;
        let pill_h = (dot_h - dot_stretch.abs() * 1.1).max(5.0);
        let lead = dot_stretch * 3.5;
        let min_x = dot_rects[0].x;
        let max_x = (dot_rects[dot_rects.len() - 1].right() - pill_w).max(min_x);
        let px = (cx + lead - pill_w * 0.5).clamp(min_x, max_x);
        d2d.fill_rounded_rect(
            Rect::new(px, dot_y + (dot_h - pill_h) * 0.5, pill_w, pill_h),
            pill_h * 0.5,
            Color::white(0.95),
        );
    }

    let is_last = state.slide_idx + 1 >= total_slides;
    let next_lbl = if is_last {
        if is_id { "Mulai Pakai" } else { "Get Started" }
    } else if is_id {
        "Lanjut"
    } else {
        "Next"
    };
    let next_st = TextStyle::default()
        .size(11.8)
        .semibold()
        .color(Color::rgb(11, 13, 18))
        .center()
        .vcenter()
        .nowrap();
    let (ntw, _) = d2d.measure_text(next_lbl, 140.0, &next_st);
    let next_w = (ntw.ceil() + 30.0).max(82.0);
    let next_r = Rect::new(foot_r.right() - 22.0 - next_w, nav_y, next_w, 30.0);
    let next_hit = hits.register("tut_next", next_r, CursorKind::Pointer, None, input);
    let (next_hov, next_prs) = hits.step_btn_motion("tut_next", next_hit.hovered, next_hit.down, input.dt);
    let next_draw = scale_rect_center(next_r, 1.0 - 0.03 * next_prs);
    d2d.fill_rounded_rect(
        next_draw,
        15.0,
        Color::white(0.92 + 0.08 * next_hov),
    );
    d2d.draw_text(next_lbl, next_draw, &next_st);
    if next_hit.clicked {
        if is_last {
            act.dismiss = true;
        } else {
            state.goto_slide(state.slide_idx + 1, input.now_ms);
        }
    }

    let back_r = Rect::new(next_r.x - 38.0, nav_y, 30.0, 30.0);
    let can_back = state.slide_idx > 0;
    let back_hit = hits.register(
        "tut_back",
        back_r,
        if can_back {
            CursorKind::Pointer
        } else {
            CursorKind::Arrow
        },
        None,
        input,
    );
    let (back_hov, back_prs) = hits.step_btn_motion("tut_back", back_hit.hovered && can_back, back_hit.down && can_back, input.dt);
    let back_draw = scale_rect_center(back_r, 1.0 - 0.03 * back_prs);
    d2d.fill_circle(
        back_draw.center_x(),
        back_draw.center_y(),
        back_draw.w * 0.5,
        Color::white(if !can_back {
            0.05
        } else {
            0.09 + 0.07 * back_hov
        }),
    );
    d2d.draw_icon(
        IconId::ChevronLeft,
        Rect::new(back_draw.center_x() - 6.5, back_draw.center_y() - 6.5, 13.0, 13.0),
        Color::white(if can_back { 0.90 } else { 0.28 }),
        1.9,
        1.0,
    );
    if back_hit.clicked && can_back {
        state.goto_slide(state.slide_idx - 1, input.now_ms);
    }

    let skip_lbl = if is_id { "Lewati" } else { "Skip" };
    let skip_r = Rect::new(back_r.x - 62.0, nav_y, 54.0, 30.0);
    let skip_hit = hits.register("tut_skip", skip_r, CursorKind::Pointer, None, input);
    d2d.draw_text(
        skip_lbl,
        skip_r,
        &TextStyle::default()
            .size(11.5)
            .medium()
            .color(Color::white(if skip_hit.hovered { 0.94 } else { 0.56 }))
            .center()
            .vcenter(),
    );
    if skip_hit.clicked {
        act.dismiss = true;
    }

    d2d.pop_layer();
    d2d.stroke_rounded_rect(modal_r, card_rad, 1.0, Color::white(0.12 * ease));
    act
}

// ---------------------------------------------------------------------------
// Shared visual helpers: medium-tone calm landscape wallpaper + Windows taskbar
// ---------------------------------------------------------------------------

const TASKBAR_H: f32 = 22.0;

/// Draws a consistent medium-toned calm desktop wallpaper (muted sky + layered hills)
/// and a simple Windows taskbar along the bottom so the black SelaBar notch stands out clearly.
/// Returns `(work_area_above_taskbar, beats_strip)`.
fn draw_mini_desktop(d2d: &mut D2dEngine, area: Rect) -> (Rect, Rect) {
    let beats_h = 26.0;
    let screen_r = Rect::new(area.x, area.y, area.w, (area.h - beats_h - 6.0).max(132.0));
    let beats_r = Rect::new(area.x, screen_r.bottom() + 6.0, area.w, beats_h);

    d2d.push_rounded_clip(screen_r, 12.0);

    // Calm medium-tone morning sky (slate mist to warm sand horizon — zero blue-purple)
    d2d.fill_linear_rounded_rect(
        screen_r,
        0.0,
        (screen_r.x, screen_r.y),
        (screen_r.x, screen_r.bottom()),
        &[
            (0.0, Color::rgb(138, 152, 162)),
            (0.56, Color::rgb(184, 190, 186)),
            (1.0, Color::rgb(206, 198, 184)),
        ],
    );

    // Subtle soft sun haze on upper right horizon
    d2d.fill_circle(
        screen_r.x + screen_r.w * 0.78,
        screen_r.y + screen_r.h * 0.42,
        screen_r.w * 0.11,
        Color::rgba(244, 236, 218, 0.26),
    );

    // Far hill ridge (muted sage-slate)
    d2d.fill_circle(
        screen_r.x + screen_r.w * 0.24,
        screen_r.bottom() + screen_r.w * 0.34,
        screen_r.w * 0.48,
        Color::rgb(122, 134, 138),
    );
    d2d.fill_circle(
        screen_r.x + screen_r.w * 0.80,
        screen_r.bottom() + screen_r.w * 0.31,
        screen_r.w * 0.44,
        Color::rgb(112, 125, 130),
    );

    // Mid rolling hill
    d2d.fill_circle(
        screen_r.x + screen_r.w * 0.62,
        screen_r.bottom() + screen_r.w * 0.38,
        screen_r.w * 0.46,
        Color::rgb(88, 102, 109),
    );

    // Foreground low hill anchoring the bottom
    d2d.fill_circle(
        screen_r.x + screen_r.w * 0.18,
        screen_r.bottom() + screen_r.w * 0.44,
        screen_r.w * 0.50,
        Color::rgb(68, 80, 88),
    );

    // Simple Windows-style dark taskbar along the bottom edge
    let tb = Rect::new(screen_r.x, screen_r.bottom() - TASKBAR_H, screen_r.w, TASKBAR_H);
    d2d.fill_rect(tb, Color::rgba(16, 19, 25, 0.88));
    d2d.draw_line(tb.x, tb.y, tb.right(), tb.y, 1.0, Color::white(0.10));

    // Centered Start + 3 pinned app squares
    let icon_count = 4;
    let icon_sz = 10.0;
    let icon_gap = 8.0;
    let row_w = icon_count as f32 * icon_sz + (icon_count - 1) as f32 * icon_gap;
    let ix0 = tb.center_x() - row_w * 0.5;
    let iy = tb.center_y() - icon_sz * 0.5;
    // Start 4-pane square
    d2d.fill_rounded_rect(Rect::new(ix0, iy, 4.4, 4.4), 1.0, Color::rgba(147, 197, 253, 0.90));
    d2d.fill_rounded_rect(Rect::new(ix0 + 5.4, iy, 4.4, 4.4), 1.0, Color::rgba(147, 197, 253, 0.90));
    d2d.fill_rounded_rect(Rect::new(ix0, iy + 5.4, 4.4, 4.4), 1.0, Color::rgba(147, 197, 253, 0.90));
    d2d.fill_rounded_rect(Rect::new(ix0 + 5.4, iy + 5.4, 4.4, 4.4), 1.0, Color::rgba(147, 197, 253, 0.90));
    let app_cols = [
        Color::rgba(250, 204, 21, 0.78),
        Color::rgba(148, 163, 184, 0.75),
        Color::rgba(52, 211, 153, 0.78),
    ];
    for (idx, col) in app_cols.iter().enumerate() {
        let ax = ix0 + (idx + 1) as f32 * (icon_sz + icon_gap);
        d2d.fill_rounded_rect(Rect::new(ax, iy, icon_sz, icon_sz), 2.5, *col);
    }

    // Small taskbar clock on bottom right
    d2d.draw_text(
        "09:42",
        Rect::new(tb.right() - 48.0, tb.y, 40.0, tb.h),
        &TextStyle::default()
            .size(8.8)
            .medium()
            .color(Color::white(0.76))
            .right()
            .vcenter(),
    );

    d2d.pop_layer();
    d2d.stroke_rounded_rect(screen_r, 12.0, 1.0, Color::white(0.14));

    let work_r = Rect::new(screen_r.x, screen_r.y, screen_r.w, screen_r.h - TASKBAR_H);
    (work_r, beats_r)
}

/// Draws a 3-step story rail synced exactly to BEAT1_END (2.8s), BEAT2_END (5.6s), and LOOP_SECS (9.0s).
fn draw_story_beats(d2d: &mut D2dEngine, area: Rect, beats: [&str; 3], p: f32) {
    let active = if p < BEAT1_END {
        0
    } else if p < BEAT2_END {
        1
    } else {
        2
    };
    let gap = 8.0;
    let col_w = (area.w - gap * 2.0) / 3.0;
    let bounds = [(0.0, BEAT1_END), (BEAT1_END, BEAT2_END), (BEAT2_END, LOOP_SECS)];
    for (i, label) in beats.iter().enumerate() {
        let x = area.x + i as f32 * (col_w + gap);
        let bar_r = Rect::new(x, area.y + 2.0, col_w, 2.5);
        d2d.fill_rounded_rect(bar_r, 1.25, Color::white(0.10));
        let fill = if i < active {
            1.0
        } else if i == active {
            seg(p, bounds[i].0, bounds[i].1)
        } else {
            0.0
        };
        if fill > 0.01 {
            d2d.fill_rounded_rect(
                Rect::new(bar_r.x, bar_r.y, bar_r.w * fill, bar_r.h),
                1.25,
                Color::rgba(148, 197, 255, if i == active { 0.92 } else { 0.42 }),
            );
        }
        d2d.draw_text(
            label,
            Rect::new(x, area.y + 7.0, col_w, 18.0),
            &TextStyle::default()
                .size(10.2)
                .medium()
                .color(Color::white(if i == active { 0.94 } else { 0.46 }))
                .vcenter()
                .nowrap()
                .ellipsis(),
        );
    }
}

fn draw_cursor_arrow(d2d: &mut D2dEngine, x: f32, y: f32, click_p: f32) {
    let s = 1.0 - 0.14 * click_p.clamp(0.0, 1.0);
    if click_p > 0.05 {
        let r = 7.0 + click_p * 12.0;
        d2d.stroke_circle(x, y, r, 1.6, Color::rgba(255, 255, 255, (1.0 - click_p) * 0.90));
    }
    let p0 = (x, y);
    let p1 = (x, y + 16.0 * s);
    let p2 = (x + 11.5 * s, y + 11.5 * s);
    d2d.fill_triangle(p0, p1, p2, Color::rgba(6, 8, 12, 0.96));
    d2d.fill_triangle(
        (x + 1.2, y + 2.1),
        (x + 1.2, y + 13.5 * s),
        (x + 9.6 * s, y + 10.2 * s),
        Color::white(0.99),
    );
}

fn draw_keycap(
    d2d: &mut D2dEngine,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    pressed: bool,
) {
    let dy = if pressed { 2.0 } else { 0.0 };
    let r = Rect::new(x, y + dy, w, h);
    if !pressed {
        d2d.fill_rounded_rect(Rect::new(x, y + 3.0, w, h), 7.0, Color::rgba(6, 8, 12, 0.55));
    }
    d2d.fill_rounded_rect(
        r,
        7.0,
        if pressed {
            Color::rgb(38, 52, 74)
        } else {
            Color::rgba(16, 19, 26, 0.94)
        },
    );
    d2d.stroke_rounded_rect(
        r,
        7.0,
        1.1,
        if pressed {
            Color::rgba(125, 211, 252, 0.80)
        } else {
            Color::white(0.24)
        },
    );
    d2d.draw_text(
        label,
        r,
        &TextStyle::default()
            .size(11.5)
            .semibold()
            .color(Color::white(if pressed { 0.99 } else { 0.90 }))
            .center()
            .vcenter()
            .nowrap(),
    );
}

// ---------------------------------------------------------------------------
// Conditional Slide 0: What's New in v0.4.2 (only shown on version update)
// ---------------------------------------------------------------------------

fn draw_update_notice_stage(d2d: &mut D2dEngine, area: Rect, is_id: bool, t: f32) {
    let cols: [(IconId, Color, &str, &[&str]); 3] = if is_id {
        [
            (
                IconId::Check,
                Color::rgb(96, 165, 250),
                "Perbaikan bug",
                &[
                    "Suara live lebih stabil saat menjawab tugas",
                    "Google Calendar memberi tahu kalau perlu login ulang",
                    "Pengaturan pulih otomatis kalau filenya rusak",
                ],
            ),
            (
                IconId::Shield,
                Color::rgb(52, 211, 153),
                "Pembaruan keamanan",
                &[
                    "Installer dicek tanda tangannya sebelum dipasang",
                    "Clipboard & perintah berisiko lebih terlindungi",
                ],
            ),
            (
                IconId::Sparkles,
                Color::rgb(251, 191, 36),
                "Yang baru",
                &[
                    "Suara menutup sendiri setelah kamu pamit",
                    "Atur tab browser langsung lewat suara",
                    "Tombol proses, spektrum mik, dan gerakan lebih halus",
                ],
            ),
        ]
    } else {
        [
            (
                IconId::Check,
                Color::rgb(96, 165, 250),
                "Bug fixes",
                &[
                    "More reliable live voice during screen tasks",
                    "Google Calendar notifies you when sign-in expires",
                    "Settings recover automatically if the file is damaged",
                ],
            ),
            (
                IconId::Shield,
                Color::rgb(52, 211, 153),
                "Security updates",
                &[
                    "Installers are signature-verified before launch",
                    "Clipboard history & risky commands protected",
                ],
            ),
            (
                IconId::Sparkles,
                Color::rgb(251, 191, 36),
                "What's new",
                &[
                    "Voice closes itself after you say goodbye",
                    "Control browser tabs directly by voice",
                    "Smoother motion, live mic spectrum & clearer button feedback",
                ],
            ),
        ]
    };

    let gap = 10.0;
    let card_w = (area.w - gap * 2.0) / 3.0;
    let card_h = area.h.min(244.0);
    let cy = area.center_y() - card_h * 0.5;
    let compact = area.w < 610.0;

    for (idx, (icon, accent, heading, bullets)) in cols.iter().enumerate() {
        let appear = ease_out(seg(t, idx as f32 * 0.14, idx as f32 * 0.14 + 0.45));
        let dy = (1.0 - appear) * 8.0;
        let cr = Rect::new(area.x + idx as f32 * (card_w + gap), cy + dy, card_w, card_h);

        d2d.fill_rounded_rect(cr, 12.0, Color::rgb(11, 13, 18));
        d2d.stroke_rounded_rect(cr, 12.0, 1.0, Color::white(0.09));

        let icon_bg = Rect::new(cr.x + 12.0, cr.y + 12.0, 24.0, 24.0);
        d2d.fill_rounded_rect(icon_bg, 7.0, accent.with_alpha(0.14));
        d2d.draw_icon(
            *icon,
            Rect::new(icon_bg.x + 6.0, icon_bg.y + 6.0, 12.0, 12.0),
            *accent,
            1.9,
            1.0,
        );

        d2d.draw_text(
            heading,
            Rect::new(cr.x + 12.0, cr.y + 42.0, cr.w - 24.0, 20.0),
            &TextStyle::default()
                .size(if compact { 11.4 } else { 12.2 })
                .semibold()
                .color(Color::white(0.95))
                .vcenter()
                .nowrap()
                .ellipsis(),
        );
        d2d.draw_line(
            cr.x + 12.0,
            cr.y + 66.0,
            cr.right() - 12.0,
            cr.y + 66.0,
            1.0,
            Color::white(0.06),
        );

        let mut by = cr.y + 74.0;
        let line_h = if compact { 14.0 } else { 15.2 };
        let b_size = if compact { 10.0 } else { 10.6 };
        for bullet in *bullets {
            // Neutral bullet dot across all three cards
            d2d.fill_circle(cr.x + 16.0, by + 6.5, 2.0, Color::white(0.42));
            let text_w = cr.w - 34.0;
            let b_style = TextStyle::default()
                .size(b_size)
                .color(Color::rgba(203, 213, 225, 0.85))
                .line_height(line_h);
            let (_, th) = d2d.measure_text(bullet, text_w, &b_style);
            let row_h = th.clamp(line_h, line_h * 3.1);
            d2d.draw_text(bullet, Rect::new(cr.x + 24.0, by, text_w, row_h), &b_style);
            by += row_h + if compact { 6.0 } else { 8.0 };
        }
    }
}

// ---------------------------------------------------------------------------
// Slide 0: Open the notch & switch tabs (9s loop, zoomed-in)
// ---------------------------------------------------------------------------

fn draw_story_notch_tabs(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    area: Rect,
    is_id: bool,
    t: f32,
    comp_renderer: &mut CompanionRenderer,
    input: &UiInput,
) {
    let (work, beats_r) = draw_mini_desktop(d2d, area);
    let p = t % LOOP_SECS;

    // Beat 1 (0..2.8s): cursor glides up to closed notch at top edge -> notch begins opening at 2.2..2.8s
    // Beat 2 (2.8..5.6s): Notch open on Home tab -> cursor moves toward Calendar tab
    // Beat 3 (5.6..9.0s): Clicks Calendar tab at 5.65s -> Calendar view held until 8.45s -> eases closed
    let open_p = if p < 2.2 {
        0.0
    } else if p < 2.85 {
        ease_in_out(seg(p, 2.2, 2.85))
    } else if p < 8.4 {
        1.0
    } else {
        1.0 - ease_in_out(seg(p, 8.4, 8.95))
    };
    let tab_switch_p = if p < 5.75 {
        0.0
    } else if p < 6.35 {
        ease_in_out(seg(p, 5.75, 6.35))
    } else if p < 8.45 {
        1.0
    } else {
        1.0 - ease_in_out(seg(p, 8.45, 8.95))
    };

    let nw = lerp(218.0, (work.w - 42.0).min(510.0), open_p);
    let nh = lerp(34.0, (work.h - 14.0).min(196.0), open_p);
    let notch_r = Rect::new(work.center_x() - nw * 0.5, work.y, nw, nh);
    d2d.draw_notch_shell(
        notch_r,
        lerp(15.0, 22.0, open_p),
        lerp(10.0, 14.0, open_p),
        false,
        None,
        open_p > 0.35,
        false,
        Color::rgb(96, 165, 250),
        0.0,
    );

    if open_p < 0.35 {
        let alpha = 1.0 - open_p / 0.35;
        d2d.draw_icon(
            IconId::CloudSun,
            Rect::new(notch_r.x + 18.0, notch_r.center_y() - 8.5, 17.0, 17.0),
            Color::white(alpha),
            1.6,
            alpha,
        );
        d2d.draw_text(
            "26°",
            Rect::new(notch_r.x + 40.0, notch_r.y, 44.0, notch_r.h),
            &TextStyle::default().size(12.0).medium().color(Color::white(0.84 * alpha)).vcenter(),
        );
        d2d.draw_text(
            "09:42",
            Rect::new(notch_r.right() - 68.0, notch_r.y, 52.0, notch_r.h),
            &TextStyle::default().size(12.5).semibold().color(Color::white(0.95 * alpha)).right().vcenter(),
        );
    } else {
        let content_a = ((open_p - 0.35) / 0.65).clamp(0.0, 1.0);
        let tab_icons = [
            IconId::Home,
            IconId::Clock,
            IconId::Folder,
            IconId::Music,
            IconId::Calendar,
            IconId::Chat,
        ];
        let tab_bar_y = notch_r.y + 12.0;
        let tab_spacing = 38.0;
        let tabs_total_w = tab_icons.len() as f32 * tab_spacing;
        let tabs_x0 = notch_r.center_x() - tabs_total_w * 0.5;

        let active_slot = lerp(0.0, 4.0, tab_switch_p);
        let pill_x = tabs_x0 + active_slot * tab_spacing + 2.0;
        d2d.fill_rounded_rect(
            Rect::new(pill_x, tab_bar_y, 34.0, 26.0),
            9.0,
            Color::white(0.15 * content_a),
        );
        for (i, ic) in tab_icons.iter().enumerate() {
            let ix = tabs_x0 + i as f32 * tab_spacing + 11.0;
            let is_act = (i as f32 - active_slot).abs() < 0.5;
            d2d.draw_icon(
                *ic,
                Rect::new(ix, tab_bar_y + 5.0, 16.0, 16.0),
                Color::white(if is_act { 0.96 } else { 0.46 }),
                1.8,
                content_a,
            );
        }

        let body = Rect::new(notch_r.x + 16.0, tab_bar_y + 34.0, notch_r.w - 32.0, notch_r.h - 56.0);
        if tab_switch_p < 0.5 {
            let a = (1.0 - tab_switch_p * 2.0) * content_a;
            let left_c = Rect::new(body.x, body.y, body.w * 0.47, body.h);
            d2d.fill_rounded_rect(left_c, 13.0, Color::white(0.06 * a));
            let mut cs = CompanionState::default();
            cs.mood = CompanionMood::Idle;
            let _ = comp_renderer.draw(
                d2d,
                hits,
                "tut_s0_comp",
                Rect::new(left_c.x + 16.0, left_c.center_y() - 26.0, 52.0, 52.0),
                52.0,
                "cloud",
                "#CFE6FF",
                "",
                &mut cs,
                input,
            );
            d2d.draw_text(
                "09:42",
                Rect::new(left_c.x + 76.0, left_c.center_y() - 24.0, left_c.w - 86.0, 26.0),
                &TextStyle::default().size(20.0).bold().color(Color::white(0.96 * a)).vcenter(),
            );
            d2d.draw_text(
                if is_id { "26° Cerah" } else { "26° Sunny" },
                Rect::new(left_c.x + 76.0, left_c.center_y() + 4.0, left_c.w - 86.0, 18.0),
                &TextStyle::default().size(11.5).color(Color::white(0.64 * a)).vcenter(),
            );

            let right_c = Rect::new(left_c.right() + 10.0, body.y, body.w - left_c.w - 10.0, body.h);
            d2d.fill_rounded_rect(right_c, 13.0, Color::white(0.06 * a));
            d2d.draw_text(
                if is_id { "Agenda Hari Ini" } else { "Today's Agenda" },
                Rect::new(right_c.x + 14.0, right_c.y + 12.0, right_c.w - 24.0, 18.0),
                &TextStyle::default().size(11.0).semibold().color(Color::white(0.58 * a)).vcenter(),
            );
            d2d.fill_rounded_rect(
                Rect::new(right_c.x + 14.0, right_c.y + 38.0, 3.5, 36.0),
                1.75,
                Color::rgba(96, 165, 250, 0.92 * a),
            );
            d2d.draw_text(
                if is_id { "10:00 · Review desain" } else { "10:00 · Design review" },
                Rect::new(right_c.x + 25.0, right_c.y + 36.0, right_c.w - 34.0, 18.0),
                &TextStyle::default().size(12.0).semibold().color(Color::white(0.94 * a)).vcenter().nowrap().ellipsis(),
            );
            d2d.draw_text(
                if is_id { "14:00 · Rilis v0.4.2" } else { "14:00 · v0.4.2 Release" },
                Rect::new(right_c.x + 25.0, right_c.y + 56.0, right_c.w - 34.0, 18.0),
                &TextStyle::default().size(11.2).color(Color::white(0.62 * a)).vcenter().nowrap().ellipsis(),
            );
        } else {
            let a = ((tab_switch_p - 0.5) * 2.0) * content_a;
            let cal_l = Rect::new(body.x, body.y, body.w * 0.49, body.h);
            d2d.fill_rounded_rect(cal_l, 13.0, Color::white(0.06 * a));
            d2d.draw_text(
                if is_id { "Desember 2026" } else { "December 2026" },
                Rect::new(cal_l.x + 12.0, cal_l.y + 10.0, cal_l.w - 24.0, 17.0),
                &TextStyle::default().size(11.2).semibold().color(Color::white(0.90 * a)).vcenter(),
            );
            let cell_step_x = (cal_l.w - 24.0) / 7.0;
            let cell_step_y = ((cal_l.h - 36.0) / 3.0).clamp(18.0, 26.0);
            for row in 0..3 {
                for col in 0..7 {
                    let day = 14 + row * 7 + col;
                    if day > 31 {
                        continue;
                    }
                    let dx = cal_l.x + 12.0 + col as f32 * cell_step_x;
                    let dy = cal_l.y + 32.0 + row as f32 * cell_step_y;
                    let dr = Rect::new(dx, dy, 20.0, 20.0);
                    if day == 30 {
                        d2d.fill_circle(dr.center_x(), dr.center_y(), 9.5, Color::rgba(59, 130, 246, a));
                    }
                    d2d.draw_text(
                        &day.to_string(),
                        dr,
                        &TextStyle::default()
                            .size(10.0)
                            .semibold()
                            .color(Color::white(if day == 30 { 0.98 } else { 0.76 } * a))
                            .center()
                            .vcenter(),
                    );
                }
            }
            let cal_r = Rect::new(cal_l.right() + 10.0, body.y, body.w - cal_l.w - 10.0, body.h);
            d2d.fill_rounded_rect(cal_r, 13.0, Color::white(0.06 * a));
            d2d.draw_text(
                if is_id { "Rabu, 30 Des" } else { "Wed, Dec 30" },
                Rect::new(cal_r.x + 14.0, cal_r.y + 12.0, cal_r.w - 24.0, 18.0),
                &TextStyle::default().size(12.0).semibold().color(Color::white(0.94 * a)).vcenter(),
            );
            d2d.draw_text(
                if is_id { "10:00  Review desain\n14:00  Rilis v0.4.2" } else { "10:00  Design review\n14:00  v0.4.2 Release" },
                Rect::new(cal_r.x + 14.0, cal_r.y + 38.0, cal_r.w - 24.0, 52.0),
                &TextStyle::default().size(11.4).color(Color::white(0.72 * a)).line_height(21.0),
            );
        }
    }

    let tab4_x = work.center_x() + 57.0;
    let tab4_y = work.y + 25.0;
    let (cx, cy, click_p) = if p < 2.2 {
        let k = ease_in_out(seg(p, 0.3, 2.0));
        (lerp(work.center_x() + 86.0, work.center_x(), k), lerp(work.bottom() - 36.0, work.y + 18.0, k), 0.0)
    } else if p < 5.6 {
        let k = ease_in_out(seg(p, 4.4, 5.5));
        (lerp(work.center_x(), tab4_x, k), lerp(work.y + 18.0, tab4_y, k), 0.0)
    } else if p < 6.1 {
        (tab4_x, tab4_y, seg(p, 5.6, 6.05))
    } else if p < 8.15 {
        (tab4_x, tab4_y, 0.0)
    } else {
        let k = ease_in_out(seg(p, 8.15, 8.85));
        (lerp(tab4_x, work.center_x() + 92.0, k), lerp(tab4_y, work.bottom() - 36.0, k), 0.0)
    };
    draw_cursor_arrow(d2d, cx, cy, click_p);

    let beats = if is_id {
        ["1. Arahkan ke tepi atas", "2. Notch terbuka", "3. Klik tab atau geser 2 jari"]
    } else {
        ["1. Hover top edge", "2. Notch opens", "3. Click tab or 2-finger swipe"]
    };
    draw_story_beats(d2d, beats_r, beats, p);
}

// ---------------------------------------------------------------------------
// Slide 1: Talk hands-free (Ctrl+Alt+V) & auto-close after saying "makasih"
// ---------------------------------------------------------------------------

fn draw_story_voice_goodbye(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    area: Rect,
    is_id: bool,
    t: f32,
    comp_renderer: &mut CompanionRenderer,
    input: &UiInput,
) {
    let (work, beats_r) = draw_mini_desktop(d2d, area);
    let p = t % LOOP_SECS;

    // Beat 1 (0..2.8s): Ctrl+Alt+V pressed -> Voice notch expands into Listening
    // Beat 2 (2.8..5.6s): User says "Makasih ya" while notch listens with active mic bars
    // Beat 3 (5.6..9.0s): Assistant replies "Sama-sama, sampai nanti." (5.6..7.2s) -> mic off & bar closes (7.2..8.6s)
    let bar_open = if p < 1.3 {
        ease_in_out(seg(p, 0.75, 1.3))
    } else if p < 7.25 {
        1.0
    } else {
        1.0 - ease_in_out(seg(p, 7.25, 7.85))
    };

    let nw = lerp(196.0, (work.w - 42.0).min(488.0), bar_open);
    let nh = lerp(34.0, 94.0, bar_open);
    let notch_r = Rect::new(work.center_x() - nw * 0.5, work.y, nw, nh);
    d2d.draw_notch_shell(
        notch_r,
        lerp(15.0, 24.0, bar_open),
        lerp(10.0, 14.0, bar_open),
        false,
        None,
        bar_open > 0.3,
        false,
        Color::rgb(52, 211, 153),
        0.0,
    );

    if bar_open > 0.35 {
        let a = ((bar_open - 0.35) / 0.65).clamp(0.0, 1.0);
        let user_talking = p >= BEAT1_END && p < BEAT2_END;
        let speaking_reply = p >= BEAT2_END && p < 7.15;
        let closing_now = p >= 7.15;

        let mut cs = CompanionState::default();
        cs.mood = if speaking_reply {
            CompanionMood::Speaking
        } else {
            CompanionMood::Idle
        };
        let _ = comp_renderer.draw(
            d2d,
            hits,
            "tut_s1_comp",
            Rect::new(notch_r.x + 20.0, notch_r.center_y() - 24.0, 48.0, 48.0),
            48.0,
            "cloud",
            "#CFE6FF",
            "",
            &mut cs,
            input,
        );

        let status_txt = if closing_now {
            if is_id { "Sesi selesai" } else { "Session closed" }
        } else if speaking_reply {
            if is_id { "Berbicara..." } else { "Speaking..." }
        } else if is_id {
            "Mendengarkan..."
        } else {
            "Listening..."
        };
        let body_txt = if speaking_reply || closing_now {
            if is_id {
                "Sama-sama, sampai nanti."
            } else {
                "You're welcome, see you later."
            }
        } else if user_talking {
            if is_id { "\"Makasih ya\"" } else { "\"Thanks, that's all\"" }
        } else if is_id {
            "Siap mendengarkan perintahmu"
        } else {
            "Ready for your voice command"
        };

        let status_col = if speaking_reply {
            Color::rgb(52, 211, 153)
        } else if closing_now {
            Color::white(0.55)
        } else {
            Color::rgb(125, 211, 252)
        };
        d2d.draw_text(
            status_txt,
            Rect::new(notch_r.x + 78.0, notch_r.y + 20.0, notch_r.w - 156.0, 18.0),
            &TextStyle::default().size(11.5).semibold().color(status_col.with_alpha(a)).vcenter(),
        );
        d2d.draw_text(
            body_txt,
            Rect::new(notch_r.x + 78.0, notch_r.y + 42.0, notch_r.w - 156.0, 26.0),
            &TextStyle::default()
                .size(14.5)
                .medium()
                .color(Color::white(0.96 * a))
                .vcenter()
                .nowrap()
                .ellipsis(),
        );

        let meter_x = notch_r.right() - 68.0;
        for i in 0..5 {
            let amp = if closing_now {
                0.08
            } else if speaking_reply {
                ((t * 8.0 + i as f32 * 1.1).sin() * 0.5 + 0.5).clamp(0.20, 1.0)
            } else if user_talking {
                ((t * 6.4 + i as f32 * 0.95).sin() * 0.5 + 0.5).clamp(0.18, 0.88)
            } else {
                0.15
            };
            let bh = 6.0 + amp * 26.0;
            d2d.fill_rounded_rect(
                Rect::new(meter_x + i as f32 * 9.0, notch_r.center_y() - bh * 0.5, 4.5, bh),
                2.25,
                status_col.with_alpha(0.88 * a),
            );
        }
    } else {
        let a = 1.0 - bar_open / 0.35;
        d2d.draw_text(
            "09:42",
            notch_r,
            &TextStyle::default().size(12.5).semibold().color(Color::white(0.92 * a)).center().vcenter(),
        );
    }

    // Center focus callout over the desktop wallpaper
    let mid_y = work.y + ((work.h - 104.0) * 0.5 + 98.0).min(work.h - 54.0);
    if p < BEAT1_END {
        let pressed = p >= 0.4 && p <= 1.35;
        let total_w = 58.0 + 12.0 + 50.0 + 12.0 + 42.0;
        let kx = work.center_x() - total_w * 0.5;
        draw_keycap(d2d, kx, mid_y, 58.0, 34.0, "Ctrl", pressed);
        d2d.draw_text("+", Rect::new(kx + 58.0, mid_y, 12.0, 34.0), &TextStyle::default().size(12.0).semibold().color(Color::rgba(14, 18, 24, 0.80)).center().vcenter());
        draw_keycap(d2d, kx + 70.0, mid_y, 50.0, 34.0, "Alt", pressed);
        d2d.draw_text("+", Rect::new(kx + 120.0, mid_y, 12.0, 34.0), &TextStyle::default().size(12.0).semibold().color(Color::rgba(14, 18, 24, 0.80)).center().vcenter());
        draw_keycap(d2d, kx + 132.0, mid_y, 42.0, 34.0, "V", pressed);
    } else if p < BEAT2_END {
        let card = Rect::new(work.center_x() - 160.0, mid_y - 2.0, 320.0, 40.0);
        d2d.fill_rounded_rect(card, 20.0, Color::rgba(12, 14, 20, 0.92));
        d2d.stroke_rounded_rect(card, 20.0, 1.0, Color::rgba(125, 211, 252, 0.38));
        d2d.draw_icon(
            IconId::Mic,
            Rect::new(card.x + 16.0, card.center_y() - 7.5, 15.0, 15.0),
            Color::rgb(125, 211, 252),
            1.9,
            1.0,
        );
        d2d.draw_text(
            if is_id { "Kamu bilang: \"Makasih ya\"" } else { "You say: \"Thanks, that's all\"" },
            Rect::new(card.x + 40.0, card.y, card.w - 52.0, card.h),
            &TextStyle::default().size(12.5).medium().color(Color::white(0.94)).vcenter().nowrap().ellipsis(),
        );
    } else if p < 7.25 {
        let card = Rect::new(work.center_x() - 168.0, mid_y - 2.0, 336.0, 40.0);
        d2d.fill_rounded_rect(card, 20.0, Color::rgba(12, 14, 20, 0.92));
        d2d.stroke_rounded_rect(card, 20.0, 1.0, Color::rgba(52, 211, 153, 0.42));
        d2d.draw_icon(
            IconId::Volume,
            Rect::new(card.x + 16.0, card.center_y() - 7.5, 15.0, 15.0),
            Color::rgb(52, 211, 153),
            1.9,
            1.0,
        );
        d2d.draw_text(
            if is_id { "Asisten membalas sampai selesai..." } else { "Assistant finishes replying first..." },
            Rect::new(card.x + 40.0, card.y, card.w - 52.0, card.h),
            &TextStyle::default().size(12.2).medium().color(Color::white(0.94)).vcenter().nowrap().ellipsis(),
        );
    } else {
        let done_card = Rect::new(work.center_x() - 162.0, mid_y - 2.0, 324.0, 40.0);
        d2d.fill_rounded_rect(done_card, 20.0, Color::rgba(12, 14, 20, 0.92));
        d2d.stroke_rounded_rect(done_card, 20.0, 1.0, Color::rgba(52, 211, 153, 0.45));
        d2d.draw_icon(
            IconId::MicOff,
            Rect::new(done_card.x + 16.0, done_card.center_y() - 7.5, 15.0, 15.0),
            Color::rgb(52, 211, 153),
            1.9,
            1.0,
        );
        d2d.draw_text(
            if is_id { "Mik mati · bar menutup otomatis" } else { "Mic off · bar closed automatically" },
            Rect::new(done_card.x + 40.0, done_card.y, done_card.w - 52.0, done_card.h),
            &TextStyle::default().size(12.2).medium().color(Color::rgb(167, 243, 208)).vcenter().nowrap().ellipsis(),
        );
    }

    let beats = if is_id {
        ["1. Tekan Ctrl+Alt+V", "2. Bilang \"makasih\"", "3. Membalas lalu tutup"]
    } else {
        ["1. Press Ctrl+Alt+V", "2. Say \"thanks\"", "3. Replies then closes"]
    };
    draw_story_beats(d2d, beats_r, beats, p);
}

// ---------------------------------------------------------------------------
// Slide 2: Screen task + approval prompt before risky action (full-stage window)
// ---------------------------------------------------------------------------

fn draw_story_screen_approval(d2d: &mut D2dEngine, area: Rect, is_id: bool, t: f32) {
    let (work, beats_r) = draw_mini_desktop(d2d, area);
    let p = t % LOOP_SECS;

    // Downloads window fills the desktop cleanly above the taskbar
    let app_r = Rect::new(work.x + 16.0, work.y + 42.0, work.w - 32.0, work.h - 48.0);
    d2d.fill_rounded_rect(app_r, 11.0, Color::rgba(16, 19, 26, 0.96));
    d2d.stroke_rounded_rect(app_r, 11.0, 1.0, Color::white(0.14));
    d2d.draw_icon(
        IconId::FolderOpen,
        Rect::new(app_r.x + 12.0, app_r.y + 11.0, 14.0, 14.0),
        Color::rgb(148, 163, 184),
        1.8,
        1.0,
    );
    d2d.draw_text(
        if is_id { "Unduhan" } else { "Downloads" },
        Rect::new(app_r.x + 32.0, app_r.y + 9.0, 86.0, 18.0),
        &TextStyle::default().size(11.2).semibold().color(Color::white(0.88)).vcenter().nowrap(),
    );

    let files = if is_id {
        [
            ("laporan-q4.pdf", false),
            ("setup-lama.tmp", true),
            ("arsip-duplikat.tmp", true),
        ]
    } else {
        [
            ("q4-report.pdf", false),
            ("old-setup.tmp", true),
            ("duplicate-cache.tmp", true),
        ]
    };
    let cleaned = p >= BEAT2_END + 0.1;
    let compact_scr = work.h < 205.0;
    let row_start_y = app_r.y + if compact_scr { 52.0 } else { 54.0 };
    let row_h = if compact_scr { 22.0 } else { 27.0 };
    let row_step = if compact_scr { 26.0 } else { 32.0 };
    for (i, (fname, is_temp)) in files.iter().enumerate() {
        let row_y = row_start_y + i as f32 * row_step;
        let row_r = Rect::new(app_r.x + 14.0, row_y, app_r.w - 28.0, row_h);
        let fade = if *is_temp && cleaned {
            1.0 - ease_out(seg(p, BEAT2_END + 0.1, BEAT2_END + 0.65))
        } else {
            1.0
        };
        if fade > 0.05 {
            let warn_row = *is_temp && p >= BEAT1_END && !cleaned;
            d2d.fill_rounded_rect(
                row_r,
                7.0,
                if warn_row {
                    Color::rgba(245, 158, 11, 0.15 * fade)
                } else {
                    Color::white(0.05 * fade)
                },
            );
            d2d.draw_icon(
                IconId::FileText,
                Rect::new(row_r.x + 10.0, row_r.center_y() - 6.0, 12.0, 12.0),
                Color::white(0.62 * fade),
                1.7,
                fade,
            );
            d2d.draw_text(
                fname,
                Rect::new(row_r.x + 28.0, row_r.y, row_r.w - 40.0, row_r.h),
                &TextStyle::default().size(11.2).color(Color::white(0.88 * fade)).vcenter(),
            );
        }
    }

    // Beat 2 (2.8..5.6s): Approval Card expands from top notch; user clicks Allow at 5.0..5.5s
    let approval_open = if p < BEAT1_END {
        0.0
    } else if p < BEAT1_END + 0.45 {
        ease_in_out(seg(p, BEAT1_END, BEAT1_END + 0.45))
    } else if p < BEAT2_END {
        1.0
    } else {
        1.0 - ease_in_out(seg(p, BEAT2_END, BEAT2_END + 0.45))
    };

    let nw = lerp(252.0, (work.w * 0.56).clamp(316.0, 396.0), approval_open);
    let nh = lerp(32.0, 80.0, approval_open);
    let notch_r = Rect::new(work.center_x() - nw * 0.5, work.y, nw, nh);
    d2d.draw_notch_shell(
        notch_r,
        lerp(14.0, 18.0, approval_open),
        lerp(9.0, 12.0, approval_open),
        false,
        None,
        approval_open > 0.3,
        false,
        Color::rgb(245, 158, 11),
        0.0,
    );

    let allow_btn = Rect::new(notch_r.right() - 94.0, notch_r.bottom() - 30.0, 78.0, 22.0);
    if approval_open > 0.4 {
        let a = ((approval_open - 0.4) / 0.6).clamp(0.0, 1.0);
        d2d.draw_icon(
            IconId::Shield,
            Rect::new(notch_r.x + 16.0, notch_r.y + 11.0, 14.0, 14.0),
            Color::rgb(251, 191, 36),
            1.9,
            a,
        );
        d2d.draw_text(
            if is_id { "Minta izin sebelum menghapus" } else { "Approval needed to delete" },
            Rect::new(notch_r.x + 36.0, notch_r.y + 9.0, notch_r.w - 50.0, 18.0),
            &TextStyle::default().size(11.4).semibold().color(Color::white(0.96 * a)).vcenter().nowrap().ellipsis(),
        );
        d2d.draw_text(
            if is_id { "Hapus 2 file sementara (.tmp) di Unduhan?" } else { "Delete 2 temporary (.tmp) files in Downloads?" },
            Rect::new(notch_r.x + 16.0, notch_r.y + 29.0, notch_r.w - 32.0, 16.0),
            &TextStyle::default().size(10.5).color(Color::white(0.72 * a)).vcenter().nowrap().ellipsis(),
        );

        let deny_btn = Rect::new(allow_btn.x - 72.0, allow_btn.y, 64.0, 22.0);
        d2d.fill_rounded_rect(deny_btn, 11.0, Color::white(0.09 * a));
        d2d.draw_text(
            if is_id { "Tolak" } else { "Deny" },
            deny_btn,
            &TextStyle::default().size(10.5).medium().color(Color::white(0.80 * a)).center().vcenter(),
        );

        let allow_hov = p >= 4.95 && p < BEAT2_END;
        d2d.fill_rounded_rect(
            allow_btn,
            11.0,
            if allow_hov {
                Color::rgba(52, 211, 153, 0.96 * a)
            } else {
                Color::rgba(52, 211, 153, 0.26 * a)
            },
        );
        d2d.draw_text(
            if is_id { "Izinkan" } else { "Allow" },
            allow_btn,
            &TextStyle::default()
                .size(10.5)
                .semibold()
                .color(if allow_hov { Color::rgb(9, 13, 18) } else { Color::rgb(167, 243, 208) }.with_alpha(a))
                .center()
                .vcenter(),
        );
    } else {
        let a = 1.0 - approval_open / 0.4;
        let (icon, col, label) = if cleaned {
            (
                IconId::Check,
                Color::rgb(52, 211, 153),
                if is_id { "Selesai · 2 berkas dibersihkan" } else { "Done · 2 files cleaned" },
            )
        } else {
            (
                IconId::Sparkles,
                Color::rgb(125, 211, 252),
                if is_id { "\"Rapikan folder Unduhan\"" } else { "\"Clean up Downloads\"" },
            )
        };
        d2d.draw_icon(
            icon,
            Rect::new(notch_r.x + 16.0, notch_r.center_y() - 6.5, 13.0, 13.0),
            col,
            1.9,
            a,
        );
        d2d.draw_text(
            label,
            Rect::new(notch_r.x + 35.0, notch_r.y, notch_r.w - 48.0, notch_r.h),
            &TextStyle::default().size(11.0).medium().color(Color::white(0.92 * a)).vcenter().nowrap().ellipsis(),
        );
    }

    if p >= 3.1 && p < BEAT2_END + 0.3 {
        let k = ease_in_out(seg(p, 3.1, 4.65));
        let cx = lerp(app_r.center_x() - 36.0, allow_btn.center_x(), k);
        let cy = lerp(app_r.bottom() - 26.0, allow_btn.center_y(), k);
        let click = if p >= 5.05 && p < 5.55 { seg(p, 5.05, 5.55) } else { 0.0 };
        draw_cursor_arrow(d2d, cx, cy, click);
    }

    let beats = if is_id {
        ["1. Beri perintah layar", "2. Minta izin aksi berisiko", "3. Berjalan setelah disetujui"]
    } else {
        ["1. Give a screen task", "2. Asks before risky steps", "3. Runs after you approve"]
    };
    draw_story_beats(d2d, beats_r, beats, p);
}

// ---------------------------------------------------------------------------
// Slide 3: Manage browser tabs by voice (full-stage browser, example.com/laporan)
// ---------------------------------------------------------------------------

fn draw_story_browser_tabs(d2d: &mut D2dEngine, area: Rect, is_id: bool, t: f32) {
    let (work, beats_r) = draw_mini_desktop(d2d, area);
    let p = t % LOOP_SECS;

    // Beat 1 (0..2.8s): Asks open tabs -> tab list appears showing 1. Laporan Proyek active
    // Beat 2 (2.8..5.6s): Says "Pindah ke tab YouTube" -> row 2 highlights in emerald
    // Beat 3 (5.6..9.0s): Browser switches to YouTube tab & holds result cleanly
    let switched = p >= BEAT2_END;
    let list_open = p >= 1.1 && p < BEAT2_END + 0.35;

    let br_r = Rect::new(work.x + 14.0, work.y + 38.0, work.w - 28.0, work.h - 46.0);
    d2d.fill_rounded_rect(br_r, 11.0, Color::rgba(16, 19, 26, 0.96));
    d2d.stroke_rounded_rect(br_r, 11.0, 1.0, Color::white(0.14));

    let addr_r = Rect::new(br_r.x + 12.0, br_r.y + 10.0, br_r.w - 24.0, 26.0);
    d2d.fill_rounded_rect(addr_r, 8.0, Color::white(0.07));
    d2d.draw_icon(
        IconId::Globe,
        Rect::new(addr_r.x + 9.0, addr_r.center_y() - 6.0, 12.0, 12.0),
        Color::white(0.60),
        1.7,
        1.0,
    );
    d2d.draw_text(
        if switched { "youtube.com/watch?v=fokus" } else { "example.com/laporan" },
        Rect::new(addr_r.x + 28.0, addr_r.y, addr_r.w - 146.0, addr_r.h),
        &TextStyle::default().size(11.0).color(Color::white(0.90)).vcenter().nowrap().ellipsis(),
    );
    d2d.draw_text(
        if is_id { "Bilah tab disembunyikan" } else { "Tab bar hidden" },
        Rect::new(addr_r.right() - 134.0, addr_r.y, 124.0, addr_r.h),
        &TextStyle::default().size(9.5).color(Color::white(0.45)).right().vcenter().nowrap(),
    );

    let page_r = Rect::new(br_r.x + 14.0, addr_r.bottom() + 12.0, br_r.w - 28.0, br_r.bottom() - addr_r.bottom() - 24.0);
    if !switched {
        d2d.fill_rounded_rect(Rect::new(page_r.x, page_r.y, page_r.w * 0.44, 12.0), 4.0, Color::white(0.18));
        d2d.fill_rounded_rect(Rect::new(page_r.x, page_r.y + 22.0, page_r.w * 0.56, 7.0), 3.5, Color::white(0.09));
        d2d.fill_rounded_rect(Rect::new(page_r.x, page_r.y + 36.0, page_r.w * 0.50, 7.0), 3.5, Color::white(0.09));
        d2d.fill_rounded_rect(Rect::new(page_r.x, page_r.y + 50.0, page_r.w * 0.42, 7.0), 3.5, Color::white(0.08));
    } else {
        let vid_r = Rect::new(page_r.x, page_r.y, page_r.w * 0.56, page_r.h);
        d2d.fill_rounded_rect(vid_r, 9.0, Color::rgb(28, 22, 26));
        d2d.stroke_rounded_rect(vid_r, 9.0, 1.0, Color::rgba(239, 68, 68, 0.40));
        d2d.fill_circle(vid_r.center_x(), vid_r.center_y(), 17.0, Color::rgba(239, 68, 68, 0.92));
        d2d.draw_icon(
            IconId::Play,
            Rect::new(vid_r.center_x() - 6.0, vid_r.center_y() - 7.0, 14.0, 14.0),
            Color::white(0.98),
            1.6,
            1.0,
        );
        d2d.draw_text(
            if is_id { "Musik Fokus Kerja" } else { "Focus Work Mix" },
            Rect::new(vid_r.right() + 16.0, page_r.y + 12.0, page_r.w - vid_r.w - 18.0, 20.0),
            &TextStyle::default().size(13.0).semibold().color(Color::white(0.94)).vcenter().nowrap().ellipsis(),
        );
        d2d.draw_text(
            if is_id { "Tab YouTube aktif" } else { "YouTube tab active" },
            Rect::new(vid_r.right() + 16.0, page_r.y + 36.0, page_r.w - vid_r.w - 18.0, 18.0),
            &TextStyle::default().size(11.0).color(Color::rgb(52, 211, 153)).vcenter(),
        );
    }

    if list_open {
        let a = if p < 1.45 {
            ease_out(seg(p, 1.1, 1.45))
        } else if p > BEAT2_END {
            1.0 - ease_out(seg(p, BEAT2_END, BEAT2_END + 0.35))
        } else {
            1.0
        };
        let card = Rect::new(br_r.right() - 226.0, addr_r.bottom() + 10.0, 212.0, 92.0);
        d2d.fill_rounded_rect(card, 11.0, Color::rgba(10, 12, 17, 0.96 * a));
        d2d.stroke_rounded_rect(card, 11.0, 1.0, Color::white(0.16 * a));
        let tabs = [
            if is_id { "1. Laporan Proyek" } else { "1. Project Report" },
            if is_id { "2. YouTube · Musik Fokus" } else { "2. YouTube · Focus Mix" },
            "3. Gmail",
        ];
        let sel_idx = if p >= BEAT1_END + 0.7 { 1 } else { 0 };
        for (i, tname) in tabs.iter().enumerate() {
            let rr = Rect::new(card.x + 8.0, card.y + 8.0 + i as f32 * 26.0, card.w - 16.0, 23.0);
            if i == sel_idx {
                d2d.fill_rounded_rect(
                    rr,
                    7.0,
                    if i == 1 {
                        Color::rgba(52, 211, 153, 0.24 * a)
                    } else {
                        Color::white(0.11 * a)
                    },
                );
            }
            d2d.draw_text(
                tname,
                Rect::new(rr.x + 9.0, rr.y, rr.w - 16.0, rr.h),
                &TextStyle::default()
                    .size(10.8)
                    .medium()
                    .color(Color::white(if i == sel_idx { 0.96 } else { 0.66 } * a))
                    .vcenter()
                    .nowrap()
                    .ellipsis(),
            );
        }
    }

    let notch_w = (work.w - 64.0).min(410.0);
    let notch_r = Rect::new(work.center_x() - notch_w * 0.5, work.y, notch_w, 32.0);
    d2d.draw_notch_shell(notch_r, 14.0, 9.0, false, None, false, false, Color::rgb(96, 165, 250), 0.0);
    let (ic, ic_col, cmd_txt) = if p < BEAT1_END {
        (
            IconId::Mic,
            Color::rgb(125, 211, 252),
            if is_id { "\"Tab apa aja yang kebuka?\"" } else { "\"What tabs are open?\"" },
        )
    } else if p < BEAT2_END {
        (
            IconId::Mic,
            Color::rgb(125, 211, 252),
            if is_id { "\"Pindah ke tab YouTube\"" } else { "\"Switch to YouTube tab\"" },
        )
    } else {
        (
            IconId::Check,
            Color::rgb(52, 211, 153),
            if is_id { "Sudah pindah ke YouTube" } else { "Switched to YouTube" },
        )
    };
    d2d.draw_icon(ic, Rect::new(notch_r.x + 16.0, notch_r.center_y() - 6.5, 13.0, 13.0), ic_col, 1.9, 1.0);
    d2d.draw_text(
        cmd_txt,
        Rect::new(notch_r.x + 36.0, notch_r.y, notch_r.w - 48.0, notch_r.h),
        &TextStyle::default().size(11.2).medium().color(Color::white(0.94)).vcenter().nowrap().ellipsis(),
    );

    let beats = if is_id {
        ["1. Tanya daftar tab", "2. Sebut nama tab tujuan", "3. Langsung berpindah"]
    } else {
        ["1. Ask open tabs", "2. Name the target tab", "3. Switches right away"]
    };
    draw_story_beats(d2d, beats_r, beats, p);
}

// ---------------------------------------------------------------------------
// Slide 4: Music controls & synced lyrics (original track, closed-notch lyrics, constant Spotify)
// ---------------------------------------------------------------------------

fn draw_story_music_lyrics(d2d: &mut D2dEngine, area: Rect, is_id: bool, t: f32) {
    let (work, beats_r) = draw_mini_desktop(d2d, area);
    let p = t % LOOP_SECS;

    // Beat 1 (0..2.8s): Closed notch shows live lyric line + Spotify badge -> cursor clicks to expand at 2.3..2.8s
    // Beat 2 (2.8..5.6s): Expanded Music notch showing controls, album cover & Spotify badge
    // Beat 3 (5.6..9.0s): Synced lyrics advance through remaining lines -> holds -> eases closed
    let open_p = if p < 2.35 {
        0.0
    } else if p < 2.95 {
        ease_in_out(seg(p, 2.35, 2.95))
    } else if p < 8.4 {
        1.0
    } else {
        1.0 - ease_in_out(seg(p, 8.4, 8.95))
    };

    let nw = lerp((work.w - 86.0).min(388.0), (work.w - 32.0).min(526.0), open_p);
    let nh = lerp(36.0, (work.h - 14.0).min(194.0), open_p);
    let notch_r = Rect::new(work.center_x() - nw * 0.5, work.y, nw, nh);
    d2d.draw_notch_shell(
        notch_r,
        lerp(16.0, 22.0, open_p),
        lerp(10.0, 14.0, open_p),
        false,
        None,
        open_p > 0.35,
        false,
        Color::rgb(52, 211, 153),
        0.0,
    );

    let (song_title, artist_src, lyrics) = if is_id {
        (
            "Lampu Kota",
            "Senja Pagi · Spotify",
            [
                "Langit sore mulai tenang",
                "Lampu jalan menyala pelan",
                "Angin malam menyapa lembut",
                "Langkah kaki pulang ke rumah",
            ],
        )
    } else {
        (
            "City Lights",
            "Quiet Dawn · Spotify",
            [
                "Evening sky turns calm and still",
                "Streetlights glowing down the hill",
                "Cool night breeze begins to blow",
                "Heading home where lanterns glow",
            ],
        )
    };

    if open_p < 0.35 {
        let a = 1.0 - open_p / 0.35;
        // Closed notch with live lyric line (directly matches the "Lyrics on Closed Notch" button)
        draw_media_source_badge(d2d, notch_r.x + 20.0, notch_r.center_y(), 8.5, "spotify");
        d2d.draw_text(
            lyrics[0],
            Rect::new(notch_r.x + 36.0, notch_r.y, notch_r.w - 78.0, notch_r.h),
            &TextStyle::default().size(11.5).medium().color(Color::white(0.92 * a)).vcenter().nowrap().ellipsis(),
        );
        for i in 0..3 {
            let bh = 5.0 + ((t * 7.0 + i as f32 * 1.4).sin() * 0.5 + 0.5) * 11.0;
            d2d.fill_rounded_rect(
                Rect::new(notch_r.right() - 32.0 + i as f32 * 6.0, notch_r.center_y() - bh * 0.5, 3.0, bh),
                1.5,
                Color::rgba(52, 211, 153, 0.92 * a),
            );
        }
    } else {
        let a = ((open_p - 0.35) / 0.65).clamp(0.0, 1.0);
        let art_size = if nh < 175.0 { 78.0 } else { 90.0 };
        let art_r = Rect::new(notch_r.x + 20.0, notch_r.y + 18.0, art_size, art_size);
        d2d.fill_linear_rounded_rect(
            art_r,
            13.0,
            (art_r.x, art_r.y),
            (art_r.right(), art_r.bottom()),
            &[
                (0.0, Color::rgba(40, 74, 86, a)),
                (1.0, Color::rgba(20, 29, 42, a)),
            ],
        );
        d2d.stroke_rounded_rect(art_r, 13.0, 1.0, Color::white(0.15 * a));
        d2d.draw_icon(
            IconId::Music,
            Rect::new(art_r.center_x() - 16.0, art_r.center_y() - 16.0, 32.0, 32.0),
            Color::white(0.75 * a),
            1.6,
            a,
        );

        // Constant Spotify badge throughout the song
        draw_media_source_badge(d2d, art_r.right() - 6.0, art_r.bottom() - 6.0, 10.0, "spotify");

        let info_x = art_r.x;
        let info_y = art_r.bottom() + 9.0;
        d2d.draw_text(
            song_title,
            Rect::new(info_x, info_y, 168.0, 18.0),
            &TextStyle::default().size(13.0).semibold().color(Color::white(0.96 * a)).vcenter().nowrap(),
        );
        d2d.draw_text(
            artist_src,
            Rect::new(info_x, info_y + 18.0, 168.0, 15.0),
            &TextStyle::default().size(10.5).color(Color::white(0.58 * a)).vcenter().nowrap(),
        );

        let prog_r = Rect::new(info_x, info_y + 39.0, 174.0, 3.5);
        let prog_frac = 0.22 + (p / LOOP_SECS) * 0.62;
        d2d.fill_rounded_rect(prog_r, 1.75, Color::white(0.16 * a));
        d2d.fill_rounded_rect(
            Rect::new(prog_r.x, prog_r.y, prog_r.w * prog_frac, prog_r.h),
            1.75,
            Color::white(0.92 * a),
        );

        let ctrl_x = art_r.right() + 16.0;
        let ctrl_y = art_r.center_y() - 12.0;
        d2d.draw_icon(IconId::SkipBack, Rect::new(ctrl_x, ctrl_y + 6.0, 13.0, 13.0), Color::white(0.68 * a), 1.8, a);
        d2d.fill_circle(ctrl_x + 34.0, ctrl_y + 12.5, 13.0, Color::white(0.94 * a));
        d2d.draw_icon(IconId::Pause, Rect::new(ctrl_x + 28.0, ctrl_y + 6.5, 12.0, 12.0), Color::rgb(11, 13, 18), 1.9, a);
        d2d.draw_icon(IconId::SkipForward, Rect::new(ctrl_x + 55.0, ctrl_y + 6.0, 13.0, 13.0), Color::white(0.68 * a), 1.8, a);

        let div_x = notch_r.x + 214.0;
        d2d.draw_line(div_x, notch_r.y + 18.0, div_x, notch_r.bottom() - 18.0, 1.0, Color::white(0.09 * a));

        let active_line = if p < 4.2 {
            1
        } else if p < 6.4 {
            2
        } else {
            3
        };
        let lyr_x = div_x + 16.0;
        let lyr_w = notch_r.right() - lyr_x - 16.0;
        let lyr_step = ((notch_r.h - 44.0) / 4.0).clamp(28.0, 36.0);
        for (i, line) in lyrics.iter().enumerate() {
            let is_cur = i == active_line;
            let ly = notch_r.y + 24.0 + i as f32 * lyr_step;
            d2d.draw_text(
                line,
                Rect::new(lyr_x, ly, lyr_w, 24.0),
                &TextStyle::default()
                    .size(if is_cur { 13.2 } else { 11.4 })
                    .semibold()
                    .color(Color::white(if is_cur { 0.98 } else { 0.36 } * a))
                    .vcenter()
                    .nowrap()
                    .ellipsis(),
            );
        }
    }

    if p < 2.55 {
        let k = ease_in_out(seg(p, 0.8, 2.05));
        draw_cursor_arrow(
            d2d,
            lerp(work.center_x() + 68.0, work.center_x(), k),
            lerp(work.bottom() - 36.0, work.y + 18.0, k),
            if p >= 2.1 { seg(p, 2.1, 2.5) } else { 0.0 },
        );
    }

    let beats = if is_id {
        ["1. Lirik di notch tertutup", "2. Kontrol & sumber lagu", "3. Lirik berjalan tersinkron"]
    } else {
        ["1. Lyrics on closed notch", "2. Controls & source badge", "3. Synced lyrics follow along"]
    };
    draw_story_beats(d2d, beats_r, beats, p);
}

// ---------------------------------------------------------------------------
// Slide 5: Focus timer & Teleprompter (zoomed-in, 9s loop)
// ---------------------------------------------------------------------------

fn draw_story_focus_teleprompter(d2d: &mut D2dEngine, area: Rect, is_id: bool, t: f32) {
    let (work, beats_r) = draw_mini_desktop(d2d, area);
    let p = t % LOOP_SECS;

    // Beat 1 (0..2.8s): Focus timer detached beside closed music notch (hover expands MM:SS)
    // Beat 2 (2.8..5.6s): Teleprompter below webcam opens with reading guide & control pill
    // Beat 3 (5.6..9.0s): Voice mode scrolls while speaking (5.6..7.5s) then pauses cleanly when silent (7.5..8.8s)
    let show_tp = p >= BEAT1_END;
    let tp_a = if !show_tp {
        0.0
    } else if p < BEAT1_END + 0.45 {
        ease_out(seg(p, BEAT1_END, BEAT1_END + 0.45))
    } else if p > 8.6 {
        1.0 - ease_out(seg(p, 8.6, 8.98))
    } else {
        1.0
    };

    if !show_tp {
        let focus_a = if p > BEAT1_END - 0.35 {
            1.0 - ease_out(seg(p, BEAT1_END - 0.35, BEAT1_END))
        } else {
            1.0
        };
        let hov = ease_in_out(seg(p, 1.0, 1.55)) * (1.0 - ease_in_out(seg(p, 2.35, 2.75)));
        let strip_h = 44.0;
        let strip_r = Rect::new(work.center_x() - 82.0, work.y + 12.0, 264.0, strip_h);
        let sat_w = lerp(44.0, 102.0, hov);
        let sat_r = Rect::new(strip_r.x - 14.0 - sat_w, strip_r.y, sat_w, strip_h);

        d2d.fill_rounded_rect(strip_r, 22.0, Color::rgba(11, 11, 13, 0.98 * focus_a));
        d2d.stroke_rounded_rect(strip_r, 22.0, 1.0, Color::white(0.16 * focus_a));
        d2d.draw_icon(
            IconId::Music,
            Rect::new(strip_r.x + 15.0, strip_r.center_y() - 7.0, 14.0, 14.0),
            Color::rgb(52, 211, 153),
            1.9,
            focus_a,
        );
        d2d.draw_text(
            if is_id { "Lampu Kota · 09:42" } else { "City Lights · 09:42" },
            Rect::new(strip_r.x + 36.0, strip_r.y, strip_r.w - 48.0, strip_r.h),
            &TextStyle::default().size(12.2).medium().color(Color::white(0.92 * focus_a)).vcenter(),
        );

        d2d.fill_rounded_rect(sat_r, 22.0, Color::rgba(11, 11, 13, 0.98 * focus_a));
        d2d.stroke_rounded_rect(sat_r, 22.0, 1.0, Color::white(0.18 * focus_a));
        let ring_cx = sat_r.right() - 22.0;
        d2d.draw_ring_arc(
            ring_cx,
            sat_r.center_y(),
            13.0,
            0.72,
            2.6,
            Color::white(0.18 * focus_a),
            Color::rgba(148, 197, 255, focus_a),
        );
        if hov < 0.45 {
            d2d.draw_text(
                "25",
                Rect::new(ring_cx - 12.0, sat_r.center_y() - 8.0, 24.0, 16.0),
                &TextStyle::default().size(10.5).bold().color(Color::white(0.94 * focus_a)).center().vcenter(),
            );
        } else {
            d2d.draw_text(
                "24:48",
                Rect::new(sat_r.x + 11.0, sat_r.y, 48.0, sat_r.h),
                &TextStyle::default().size(12.5).semibold().color(Color::white(0.96 * hov * focus_a)).center().vcenter(),
            );
        }

        let card = Rect::new(work.center_x() - 172.0, work.y + 84.0, 344.0, 74.0);
        d2d.fill_rounded_rect(card, 14.0, Color::rgba(13, 16, 22, 0.92 * focus_a));
        d2d.stroke_rounded_rect(card, 14.0, 1.0, Color::white(0.14 * focus_a));
        d2d.draw_icon(
            IconId::Clock,
            Rect::new(card.x + 18.0, card.center_y() - 11.0, 22.0, 22.0),
            Color::rgb(125, 211, 252),
            1.9,
            focus_a,
        );
        d2d.draw_text(
            if is_id { "Sesi Focus · 24:48 tersisa" } else { "Focus Session · 24:48 left" },
            Rect::new(card.x + 52.0, card.y + 16.0, card.w - 64.0, 20.0),
            &TextStyle::default().size(13.0).semibold().color(Color::white(0.95 * focus_a)).vcenter(),
        );
        d2d.draw_text(
            if is_id { "Arahkan kursor ke lingkaran untuk lihat detik" } else { "Hover the timer ring to see exact seconds" },
            Rect::new(card.x + 52.0, card.y + 39.0, card.w - 64.0, 18.0),
            &TextStyle::default().size(11.0).color(Color::white(0.64 * focus_a)).vcenter(),
        );

        let cur_k = ease_in_out(seg(p, 0.35, 1.15));
        draw_cursor_arrow(
            d2d,
            lerp(sat_r.center_x() - 36.0, sat_r.center_x() + 4.0, cur_k),
            lerp(work.y + 84.0, sat_r.center_y() + 8.0, cur_k),
            0.0,
        );
    } else {
        let tp_w = (work.w - 38.0).min(492.0);
        let tp_h = (work.h - 54.0).clamp(118.0, 144.0);
        let tp_r = Rect::new(work.center_x() - tp_w * 0.5, work.y, tp_w, tp_h);
        d2d.draw_notch_shell(tp_r, 18.0, 12.0, false, None, true, false, Color::rgb(52, 211, 153), 0.0);
        d2d.fill_circle(work.center_x(), tp_r.y + 9.0, 2.8, Color::rgba(52, 211, 153, 0.90 * tp_a));

        // Beat 2 (2.8..5.6s): calm ready view; Beat 3 (5.6..7.4s): scrolling 2 exact lines while speaking; 7.4..9.0s: paused when silent
        let speaking = p >= BEAT2_END && p < 7.4;
        let paused_voice = p >= 7.4;
        let scroll = if p < BEAT2_END {
            0.0
        } else if p < 7.4 {
            ease_in_out(seg(p, BEAT2_END, 7.4)) * 56.0
        } else {
            56.0
        };

        let guide_y = tp_r.y + 48.0;
        let guide_r = Rect::new(tp_r.x + 20.0, guide_y, tp_r.w - 40.0, 28.0);
        d2d.fill_rounded_rect(guide_r, 7.0, Color::white(0.06 * tp_a));
        let ac = if speaking {
            Color::rgb(52, 211, 153)
        } else if paused_voice {
            Color::rgb(251, 191, 36)
        } else {
            Color::rgb(125, 211, 252)
        };
        d2d.fill_triangle(
            (guide_r.x - 7.0, guide_r.center_y() - 4.0),
            (guide_r.x - 1.5, guide_r.center_y()),
            (guide_r.x - 7.0, guide_r.center_y() + 4.0),
            ac.with_alpha(tp_a),
        );

        let text_clip = Rect::new(tp_r.x + 16.0, tp_r.y + 20.0, tp_r.w - 32.0, tp_r.h - 26.0);
        d2d.push_rounded_clip(text_clip, 8.0);
        let lines = if is_id {
            [
                "Halo semuanya, selamat datang di presentasi hari ini.",
                "Pandangan mata tetap natural tepat di bawah kamera.",
                "Teks bergulir otomatis selama kamu berbicara.",
                "Saat kamu jeda diam, teks ikut berhenti sejenak.",
            ]
        } else {
            [
                "Hello everyone, welcome to today's walkthrough.",
                "Your eyes stay natural right below the webcam.",
                "The script scrolls smoothly while you speak.",
                "Pause speaking and it waits right where you left off.",
            ]
        };
        for (i, line) in lines.iter().enumerate() {
            let ly = guide_y + 2.0 + i as f32 * 28.0 - scroll;
            let dist = (ly - (guide_y + 2.0)).abs();
            let alpha = (1.0 - dist / 64.0).clamp(0.14, 0.96) * tp_a;
            d2d.draw_text(
                line,
                Rect::new(tp_r.x + 26.0, ly, tp_r.w - 52.0, 24.0),
                &TextStyle::default()
                    .size(12.8)
                    .semibold()
                    .color(Color::white(alpha))
                    .center()
                    .vcenter()
                    .nowrap()
                    .ellipsis(),
            );
        }
        let fade_bot = Rect::new(text_clip.x, text_clip.bottom() - 26.0, text_clip.w, 28.0);
        d2d.fill_linear_rounded_rect(
            fade_bot,
            0.0,
            (fade_bot.x, fade_bot.y),
            (fade_bot.x, fade_bot.bottom()),
            &[(0.0, Color::rgba(11, 11, 13, 0.0)), (1.0, Color::rgba(11, 11, 13, 0.98))],
        );
        d2d.pop_layer();

        let pill_r = Rect::new(work.center_x() - 164.0, tp_r.bottom() + 10.0, 328.0, 34.0);
        d2d.fill_rounded_rect(pill_r, 17.0, Color::rgba(11, 11, 13, 0.96 * tp_a));
        d2d.stroke_rounded_rect(pill_r, 17.0, 1.0, Color::white(0.16 * tp_a));
        d2d.fill_rounded_rect(
            Rect::new(pill_r.x + 6.0, pill_r.y + 5.0, 62.0, 24.0),
            12.0,
            Color::rgba(52, 211, 153, tp_a),
        );
        d2d.draw_text(
            if is_id { "Jeda" } else { "Pause" },
            Rect::new(pill_r.x + 6.0, pill_r.y + 5.0, 62.0, 24.0),
            &TextStyle::default().size(10.8).bold().color(Color::rgb(9, 13, 18)).center().vcenter(),
        );
        d2d.draw_text(
            "-  1.0x  +",
            Rect::new(pill_r.x + 76.0, pill_r.y, 78.0, pill_r.h),
            &TextStyle::default().size(10.8).medium().color(Color::white(0.84 * tp_a)).center().vcenter(),
        );
        let vr = Rect::new(pill_r.x + 160.0, pill_r.y + 5.0, 96.0, 24.0);
        d2d.fill_rounded_rect(vr, 12.0, ac.with_alpha(0.22 * tp_a));
        d2d.stroke_rounded_rect(vr, 12.0, 1.0, ac.with_alpha(0.50 * tp_a));
        d2d.draw_text(
            if is_id { "Suara" } else { "Voice" },
            Rect::new(vr.x + 11.0, vr.y, 46.0, vr.h),
            &TextStyle::default().size(10.8).semibold().color(Color::white(0.95 * tp_a)).vcenter(),
        );
        for i in 0..3 {
            let bh = if speaking {
                4.5 + ((t * 9.0 + i as f32 * 1.4).sin() * 0.5 + 0.5) * 9.5
            } else {
                3.5
            };
            d2d.fill_rounded_rect(
                Rect::new(vr.right() - 24.0 + i as f32 * 5.5, vr.center_y() - bh * 0.5, 2.8, bh),
                1.4,
                ac.with_alpha(tp_a),
            );
        }
        d2d.draw_text(
            "A- A+",
            Rect::new(pill_r.right() - 60.0, pill_r.y, 50.0, pill_r.h),
            &TextStyle::default().size(10.5).medium().color(Color::white(0.76 * tp_a)).center().vcenter(),
        );
    }

    let beats = if is_id {
        ["1. Timer Focus di sisi notch", "2. Teleprompter bawah kamera", "3. Gulir otomatis saat bicara"]
    } else {
        ["1. Focus timer beside notch", "2. Teleprompter below webcam", "3. Scrolls while you speak"]
    };
    draw_story_beats(d2d, beats_r, beats, p);
}

// ---------------------------------------------------------------------------
// Slide 6: Connect Google Calendar / OpenBot & search settings (full-stage, Calendar icon)
// ---------------------------------------------------------------------------

fn draw_story_integrations_search(d2d: &mut D2dEngine, area: Rect, is_id: bool, t: f32) {
    let (work, beats_r) = draw_mini_desktop(d2d, area);
    let p = t % LOOP_SECS;

    // Beat 1 (0..2.8s): Clicks Google Calendar tile -> becomes Connected
    // Beat 2 (2.8..5.6s): Clicks Search box -> types "suara" / "voice" -> shows search result -> clicks it
    // Beat 3 (5.6..9.0s): Jumps straight to Voice card with highlight frame & holds cleanly
    let win_r = Rect::new(work.x + 12.0, work.y + 10.0, work.w - 24.0, work.h - 18.0);
    d2d.fill_rounded_rect(win_r, 11.0, Color::rgba(14, 16, 22, 0.98));
    d2d.stroke_rounded_rect(win_r, 11.0, 1.0, Color::white(0.14));

    let side_w = 152.0;
    let side_r = Rect::new(win_r.x, win_r.y, side_w, win_r.h);
    d2d.fill_rounded_rect(side_r, 11.0, Color::rgb(11, 13, 18));
    d2d.draw_line(side_r.right(), side_r.y, side_r.right(), side_r.bottom(), 1.0, Color::white(0.08));

    let searching = p >= BEAT1_END && p < BEAT2_END;
    let jumped = p >= BEAT2_END;
    let search_r = Rect::new(side_r.x + 12.0, side_r.y + 12.0, side_r.w - 24.0, 28.0);
    d2d.fill_rounded_rect(search_r, 8.0, Color::white(if searching { 0.11 } else { 0.05 }));
    d2d.stroke_rounded_rect(
        search_r,
        8.0,
        1.0,
        if searching { Color::rgba(125, 211, 252, 0.62) } else { Color::white(0.09) },
    );
    d2d.draw_icon(
        IconId::Search,
        Rect::new(search_r.x + 9.0, search_r.center_y() - 5.5, 11.0, 11.0),
        Color::white(if searching { 0.90 } else { 0.48 }),
        1.8,
        1.0,
    );
    let q_full = if is_id { "suara" } else { "voice" };
    let q_shown = if searching {
        let n = (seg(p, BEAT1_END + 0.35, BEAT1_END + 1.45) * q_full.len() as f32).ceil() as usize;
        &q_full[..n.min(q_full.len())]
    } else {
        ""
    };
    d2d.draw_text(
        if q_shown.is_empty() {
            if is_id { "Cari setelan..." } else { "Search..." }
        } else {
            q_shown
        },
        Rect::new(search_r.x + 26.0, search_r.y, search_r.w - 30.0, search_r.h),
        &TextStyle::default()
            .size(10.5)
            .color(Color::white(if q_shown.is_empty() { 0.44 } else { 0.95 }))
            .vcenter()
            .nowrap(),
    );

    let nav_items = [
        (IconId::Monitor, "Notch"),
        (IconId::Mic, if is_id { "Suara" } else { "Voice" }),
        (IconId::Zap, if is_id { "Integrasi" } else { "Integrations" }),
        (IconId::Sliders, if is_id { "Umum" } else { "General" }),
    ];
    let active_nav = if jumped { 1 } else { 2 };
    for (i, (ic, lbl)) in nav_items.iter().enumerate() {
        let nr = Rect::new(side_r.x + 12.0, search_r.bottom() + 12.0 + i as f32 * 28.0, side_r.w - 24.0, 24.0);
        if i == active_nav {
            d2d.fill_rounded_rect(nr, 7.0, Color::white(0.12));
        }
        d2d.draw_icon(
            *ic,
            Rect::new(nr.x + 8.0, nr.center_y() - 5.5, 11.0, 11.0),
            Color::white(if i == active_nav { 0.96 } else { 0.52 }),
            1.8,
            1.0,
        );
        d2d.draw_text(
            lbl,
            Rect::new(nr.x + 26.0, nr.y, nr.w - 30.0, nr.h),
            &TextStyle::default()
                .size(10.6)
                .medium()
                .color(Color::white(if i == active_nav { 0.96 } else { 0.58 }))
                .vcenter(),
        );
    }

    let pane = Rect::new(side_r.right() + 16.0, win_r.y + 14.0, win_r.right() - side_r.right() - 32.0, win_r.h - 28.0);
    let gcal_r = Rect::new(pane.x + pane.w * 0.5 + 6.0, pane.y + 28.0, pane.w * 0.5 - 6.0, 84.0);
    let res_r = Rect::new(pane.x, pane.y + 28.0, pane.w, 50.0);

    if !searching && !jumped {
        d2d.draw_text(
            if is_id { "Integrasi" } else { "Integrations" },
            Rect::new(pane.x, pane.y, pane.w, 20.0),
            &TextStyle::default().size(13.0).bold().color(Color::white(0.95)).vcenter(),
        );
        let ob_r = Rect::new(pane.x, pane.y + 28.0, pane.w * 0.5 - 6.0, 84.0);
        d2d.fill_rounded_rect(ob_r, 11.0, Color::white(0.04));
        d2d.stroke_rounded_rect(ob_r, 11.0, 1.0, Color::white(0.10));
        d2d.draw_icon(IconId::LogoOpenBot, Rect::new(ob_r.x + 14.0, ob_r.y + 14.0, 24.0, 24.0), Color::white(1.0), 1.0, 1.0);
        d2d.draw_text("OpenBot", Rect::new(ob_r.x + 14.0, ob_r.y + 44.0, ob_r.w - 22.0, 16.0), &TextStyle::default().size(11.4).semibold().color(Color::white(0.92)).vcenter());
        d2d.draw_text(
            if is_id { "Klik untuk sambungkan" } else { "Click to connect" },
            Rect::new(ob_r.x + 14.0, ob_r.y + 62.0, ob_r.w - 22.0, 14.0),
            &TextStyle::default().size(9.6).medium().color(Color::white(0.48)).vcenter().nowrap().ellipsis(),
        );

        let gcal_ok = p >= 1.65;
        d2d.fill_rounded_rect(gcal_r, 11.0, Color::white(if gcal_ok { 0.08 } else { 0.04 }));
        d2d.stroke_rounded_rect(
            gcal_r,
            11.0,
            1.0,
            if gcal_ok { Color::rgba(52, 211, 153, 0.55) } else { Color::white(0.10) },
        );
        // Calendar icon badge for Google Calendar (not Gmail logo)
        let cal_badge = Rect::new(gcal_r.x + 14.0, gcal_r.y + 14.0, 24.0, 24.0);
        d2d.fill_rounded_rect(cal_badge, 7.0, Color::rgba(59, 130, 246, 0.18));
        d2d.draw_icon(
            IconId::Calendar,
            Rect::new(cal_badge.x + 5.0, cal_badge.y + 5.0, 14.0, 14.0),
            Color::rgb(96, 165, 250),
            1.9,
            1.0,
        );
        d2d.draw_text("Google Calendar", Rect::new(gcal_r.x + 14.0, gcal_r.y + 44.0, gcal_r.w - 22.0, 16.0), &TextStyle::default().size(11.2).semibold().color(Color::white(0.94)).vcenter().nowrap().ellipsis());
        d2d.draw_text(
            if gcal_ok {
                if is_id { "Terhubung" } else { "Connected" }
            } else if is_id {
                "Klik untuk sambungkan"
            } else {
                "Click to connect"
            },
            Rect::new(gcal_r.x + 14.0, gcal_r.y + 62.0, gcal_r.w - 22.0, 14.0),
            &TextStyle::default()
                .size(9.6)
                .medium()
                .color(if gcal_ok { Color::rgb(52, 211, 153) } else { Color::white(0.48) })
                .vcenter(),
        );
    } else if searching {
        d2d.draw_text(
            if is_id { "Hasil pencarian" } else { "Search results" },
            Rect::new(pane.x, pane.y, pane.w, 20.0),
            &TextStyle::default().size(11.5).semibold().color(Color::white(0.62)).vcenter(),
        );
        if p >= BEAT1_END + 0.85 {
            let hov = p >= 4.95;
            d2d.fill_rounded_rect(res_r, 10.0, Color::white(if hov { 0.11 } else { 0.05 }));
            d2d.stroke_rounded_rect(
                res_r,
                10.0,
                1.0,
                if hov { Color::rgba(125, 211, 252, 0.60) } else { Color::white(0.10) },
            );
            d2d.draw_text(
                if is_id { "Mode Percakapan Suara" } else { "Voice Conversation Mode" },
                Rect::new(res_r.x + 14.0, res_r.y + 8.0, res_r.w - 26.0, 18.0),
                &TextStyle::default().size(11.8).semibold().color(Color::white(0.95)).vcenter(),
            );
            d2d.draw_text(
                if is_id { "Suara · Percakapan" } else { "Voice · Conversation" },
                Rect::new(res_r.x + 14.0, res_r.y + 27.0, res_r.w - 26.0, 15.0),
                &TextStyle::default().size(10.0).color(Color::white(0.58)).vcenter(),
            );
        }
    } else {
        d2d.draw_text(
            if is_id { "Suara" } else { "Voice" },
            Rect::new(pane.x, pane.y, pane.w, 20.0),
            &TextStyle::default().size(13.0).bold().color(Color::white(0.95)).vcenter(),
        );
        let target_card = Rect::new(pane.x, pane.y + 28.0, pane.w, 76.0);
        d2d.fill_rounded_rect(target_card, 11.0, Color::white(0.05));
        d2d.stroke_rounded_rect(target_card, 11.0, 1.6, Color::rgba(125, 211, 252, 0.78));
        d2d.draw_text(
            if is_id { "Mode Percakapan Suara" } else { "Voice Conversation Mode" },
            Rect::new(target_card.x + 14.0, target_card.y + 15.0, target_card.w - 28.0, 18.0),
            &TextStyle::default().size(12.2).semibold().color(Color::white(0.96)).vcenter(),
        );
        d2d.draw_text(
            if is_id { "Lokal di PC  ·  Live API" } else { "Local on PC  ·  Live API" },
            Rect::new(target_card.x + 14.0, target_card.y + 41.0, target_card.w - 28.0, 16.0),
            &TextStyle::default().size(10.6).color(Color::rgb(125, 211, 252)).vcenter(),
        );
    }

    let (cx, cy, click_p) = if p < 2.1 {
        let k = ease_in_out(seg(p, 0.35, 1.35));
        (
            lerp(pane.center_x() - 40.0, gcal_r.center_x(), k),
            lerp(pane.bottom() - 10.0, gcal_r.center_y(), k),
            if p >= 1.4 && p < 1.8 { seg(p, 1.4, 1.8) } else { 0.0 },
        )
    } else if p < 3.25 {
        let k = ease_in_out(seg(p, 2.2, 2.9));
        (
            lerp(gcal_r.center_x(), search_r.center_x(), k),
            lerp(gcal_r.center_y(), search_r.center_y(), k),
            if p >= 2.9 { seg(p, 2.9, 3.2) } else { 0.0 },
        )
    } else if p < BEAT2_END + 0.1 {
        let k = ease_in_out(seg(p, 4.3, 5.05));
        (
            lerp(search_r.center_x(), res_r.center_x(), k),
            lerp(search_r.center_y(), res_r.center_y(), k),
            if p >= 5.15 && p < 5.55 { seg(p, 5.15, 5.55) } else { 0.0 },
        )
    } else {
        (res_r.center_x(), res_r.center_y() + 22.0, 0.0)
    };
    draw_cursor_arrow(d2d, cx, cy, click_p);

    let beats = if is_id {
        ["1. Sambungkan Integrasi", "2. Ketik di kotak Cari", "3. Langsung ke setelannya"]
    } else {
        ["1. Connect Integrations", "2. Type in Search box", "3. Jump straight to setting"]
    };
    draw_story_beats(d2d, beats_r, beats, p);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tabs::settings::SETTINGS_SEARCH_INDEX;

    #[test]
    fn tutorial_shows_on_fresh_install_and_every_version_update() {
        assert!(should_show_tutorial(""));
        assert!(should_show_tutorial("   "));
        assert!(should_show_tutorial("0.3.3"));
        assert!(should_show_tutorial("v0.3.2"));
        assert!(!should_show_tutorial(CURRENT_VERSION));
        assert!(!should_show_tutorial(&format!("v{}", CURRENT_VERSION)));
    }

    #[test]
    fn update_notice_adds_whats_new_first_slide_only_when_flag_is_true() {
        assert_eq!(slide_count(false), 7);
        assert_eq!(slide_count(true), 8);

        let mut st = TutorialState::default();
        st.show(false, 1_000);
        st.goto_slide(10, 1_100);
        assert_eq!(st.slide_idx, 6);

        st.show(true, 2_000);
        st.goto_slide(10, 2_100);
        assert_eq!(st.slide_idx, 7);
    }

    #[test]
    fn all_jump_targets_match_settings_search_index() {
        let mut all_targets: Vec<TutorialJumpTarget> = SLIDES.iter().map(|s| s.jump).collect();
        all_targets.push(UPDATE_JUMP);
        for target in all_targets {
            let matched = SETTINGS_SEARCH_INDEX
                .iter()
                .find(|item| item.key == target.highlight_key && item.section == target.section);
            assert!(
                matched.is_some(),
                "tutorial jump target ({:?}, '{}') missing from SETTINGS_SEARCH_INDEX",
                target.section,
                target.highlight_key
            );
        }
    }

    #[test]
    fn tutorial_descriptions_avoid_em_dash() {
        assert!(!UPDATE_DESC_ID.contains('—'));
        assert!(!UPDATE_DESC_EN.contains('—'));
        for s in SLIDES {
            assert!(!s.desc_id.contains('—'), "em-dash in desc_id: {}", s.desc_id);
            assert!(!s.desc_en.contains('—'), "em-dash in desc_en: {}", s.desc_en);
        }
    }
}
