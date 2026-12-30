//! Draws the settings pages to PNG files, without opening a window and with an empty data folder.
//!
//! `cargo test --offline --lib settings_preview -- --ignored --nocapture`, pictures land in
//! `target/settings-preview`. `SETTINGS_PREVIEW_SECTION=voice` limits it to one section.

use crate::backend::screen_ring::GdiDib;
use crate::state::Settings;
use crate::ui::companion::CompanionRenderer;
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::tabs::settings::{draw_settings, AssistantCard, IntegrationPanel, SettingsSection, SettingsTabState};
use crate::ui::widgets::{
    draw_action_btn, draw_copy_btn, draw_mic_spectrum, draw_segmented, measure_action_btn_width,
    measure_icon_pill_btn_width, ActionButtonState, ActionPhase, HitRegistry, UiInput,
};
use std::collections::HashMap;
use std::path::Path;
use windows::Win32::Graphics::Gdi::GetDC;

const SCALE: f32 = 1.25;
const SECTIONS: [(SettingsSection, &str); 7] = [
    (SettingsSection::Notch, "notch"),
    (SettingsSection::Companion, "companion"),
    (SettingsSection::Assistant, "assistant"),
    (SettingsSection::Voice, "voice"),
    (SettingsSection::Integrations, "integrations"),
    (SettingsSection::Layout, "layout"),
    (SettingsSection::General, "general"),
];

fn plain(_: &mut SettingsTabState, _: &mut Settings) {}

struct Shot<'a> {
    file: String,
    section: SettingsSection,
    size: (f32, f32),
    lang: &'a str,
    search: &'a str,
    /// Opens a panel that normally needs a click.
    open: fn(&mut SettingsTabState, &mut Settings),
}

/// Returns how far the page can scroll.
fn draw(shot: &Shot, scroll: f32, out: &Path, svc: &crate::backend::BackendServices) -> f32 {
    let mut settings: Settings = svc.store.get_settings();
    settings.ui_language = shot.lang.to_string();
    let mut d2d = D2dEngine::new().unwrap();
    let mut hits = HitRegistry::new();
    let mut comp = CompanionRenderer::new();
    let mut state = SettingsTabState { section: shot.section, last_section: shot.section, ..Default::default() };
    state.search_inp.text = shot.search.to_string();
    let (w, h) = shot.size;
    let mut at = scroll;
    let (pw, ph) = ((w * SCALE) as i32, (h * SCALE) as i32);
    let mut dib = GdiDib::default();
    assert!(unsafe { dib.ensure(GetDC(None), pw, ph) });
    let accent = Color::from_hex(settings.accent_hex());
    // Enough frames for the entrance animation and the measured height to settle.
    for frame in 0..90u64 {
        let input = UiInput { now_ms: 10_000 + frame * 16, ..Default::default() };
        assert!(d2d.begin_frame(dib.dc(), pw as u32, ph as u32, SCALE));
        let full = Rect::new(0.0, 0.0, w, h);
        d2d.fill_rect(full, Color::rgb(11, 12, 16));
        hits.begin(&input);
        // Set again every frame: syncing with the store resets some of it.
        (shot.open)(&mut state, &mut settings);
        if frame == 45 {
            at = at.min((state.scroll.content - state.scroll.viewport).max(0.0));
            state.scroll.target = at;
            state.scroll.offset = at;
        }
        draw_settings(
            &mut d2d, &mut hits, full, &settings, "", accent, &[], None, &HashMap::new(), &[], &mut state,
            &mut comp, &svc.store, &svc.ui, &svc.voice, &svc.bridge, &svc.dexter, &svc.rt, &input,
        );
        assert!(d2d.end_frame());
    }
    let px = dib.pixels();
    let img = image::RgbImage::from_fn(pw as u32, ph as u32, |x, y| {
        let i = ((y * pw as u32 + x) * 4) as usize;
        image::Rgb([px[i + 2], px[i + 1], px[i]])
    });
    img.save(out.join(&shot.file)).unwrap();
    (state.scroll.content - state.scroll.viewport).max(0.0)
}

#[test]
#[ignore]
fn settings_preview_to_png() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let dir = std::env::temp_dir().join(format!("selabar-preview-{}", std::process::id()));
    let (svc, _) = crate::backend::test_services(&dir, rt.handle().clone());
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/settings-preview");
    std::fs::create_dir_all(&out).unwrap();
    let only = std::env::var("SETTINGS_PREVIEW_SECTION").unwrap_or_default();
    for (section, name) in SECTIONS.into_iter().filter(|(_, n)| only.is_empty() || *n == only) {
        let size = (840.0, 640.0);
        let mut page = 0;
        let mut at = 0.0;
        loop {
            let shot = Shot { file: format!("{name}-{page}.png"), section, size, lang: "id", search: "", open: plain };
            let max = draw(&shot, at, &out, &svc);
            println!("{} ({at:.0}/{max:.0})", shot.file);
            if at >= max || page > 8 {
                break;
            }
            at = (at + 480.0).min(max);
            page += 1;
        }
        // The smallest window the user can make, and the text in the other language.
        draw(&Shot { file: format!("{name}-kecil.png"), section, size: (680.0, 500.0), lang: "id", search: "", open: plain }, 0.0, &out, &svc);
        draw(&Shot { file: format!("{name}-en.png"), section, size, lang: "en", search: "", open: plain }, 0.0, &out, &svc);
    }
    let panels: [(&str, SettingsSection, f32, fn(&mut SettingsTabState, &mut Settings)); 9] = [
        ("panel-soul", SettingsSection::Assistant, 0.0, |s, _| s.assistant_card = Some(AssistantCard::Soul)),
        ("panel-memory", SettingsSection::Assistant, 0.0, |s, _| s.assistant_card = Some(AssistantCard::Memory)),
        ("panel-openai", SettingsSection::Assistant, 0.0, |s, _| s.ai_provider_tab = 1),
        ("panel-router", SettingsSection::Assistant, 0.0, |s, _| {
            s.ai_provider_tab = 2;
            s.router_msg = "Router terhubung, 3 model ditemukan.".to_string();
        }),
        ("panel-model", SettingsSection::Assistant, 120.0, |s, _| s.model_dropdown_open = true),
        ("panel-live", SettingsSection::Voice, 0.0, |_, c| c.live_voice_engine = "realtime_duplex".to_string()),
        ("panel-openbot", SettingsSection::Integrations, 0.0, |s, _| s.selected_integration = Some(IntegrationPanel::OpenBot)),
        ("panel-calendar", SettingsSection::Integrations, 0.0, |s, c| {
            s.selected_integration = Some(IntegrationPanel::GoogleCalendar);
            s.gcal_show_guide = true;
            s.gcal_msg = if c.is_id() {
                "Sinkron selesai · 0 event".to_string()
            } else {
                "Sync complete · 0 events".to_string()
            };
        }),
        ("panel-backup", SettingsSection::General, 900.0, |s, _| s.backup_msg = "Data dikembalikan.".to_string()),
    ];
    for (name, section, at, open) in panels.into_iter().filter(|(n, ..)| only.is_empty() || only == "panel" || *n == only) {
        for (lang, size, end) in [("id", (840.0, 640.0), ""), ("en", (840.0, 640.0), "-en"), ("id", (680.0, 500.0), "-kecil")] {
            draw(&Shot { file: format!("{name}{end}.png"), section, size, lang, search: "", open }, at, &out, &svc);
        }
        draw(&Shot { file: format!("{name}-bawah.png"), section, size: (840.0, 640.0), lang: "id", search: "", open }, 480.0, &out, &svc);
    }
    if only.is_empty() {
        let notch = SettingsSection::Notch;
        draw(&Shot { file: "cari.png".into(), section: notch, size: (840.0, 640.0), lang: "id", search: "suara", open: plain }, 0.0, &out, &svc);
        draw(&Shot { file: "dalam-notch.png".into(), section: notch, size: (600.0, 400.0), lang: "id", search: "", open: plain }, 0.0, &out, &svc);
        render_motion_previews(&out);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn save_dib(dib: &GdiDib, pw: i32, ph: i32, path: &Path) {
    let px = dib.pixels();
    let img = image::RgbImage::from_fn(pw as u32, ph as u32, |x, y| {
        let i = ((y * pw as u32 + x) * 4) as usize;
        image::Rgb([px[i + 2], px[i + 1], px[i]])
    });
    img.save(path).unwrap();
}

/// Renders dedicated visual sheets for Part C & D:
/// - `gerakan-tombol.png`: Process button states (Idle / Running / Success / Failed), Copy check, Test Voice speaker
/// - `gerakan-mic.png`: Test Mic states (Idle / Silence / Quiet / Loud / Processing)
/// - `gerakan-segmented.png`: `draw_segmented` liquid motion snapshots at 0% / 25% / 50% / 75% / 100%
fn render_motion_previews(out: &Path) {
    let mut d2d = D2dEngine::new().unwrap();

    // 1. gerakan-tombol.png
    {
        let (w, h) = (720.0f32, 340.0f32);
        let (pw, ph) = ((w * SCALE) as i32, (h * SCALE) as i32);
        let mut dib = GdiDib::default();
        assert!(unsafe { dib.ensure(GetDC(None), pw, ph) });
        let mut hits = HitRegistry::new();
        hits.animations_override = Some(true);
        let input = UiInput { now_ms: 12_340, dt: 0.016, ..Default::default() };

        assert!(d2d.begin_frame(dib.dc(), pw as u32, ph as u32, SCALE));
        d2d.fill_rect(Rect::new(0.0, 0.0, w, h), Color::rgb(11, 12, 16));
        hits.begin(&input);

        d2d.draw_text(
            "Keadaan Tombol Proses (Lebar Stabil · Tanpa Loncatan)",
            Rect::new(20.0, 14.0, w - 40.0, 22.0),
            &TextStyle::default().size(14.0).semibold().color(Color::white(0.95)).vcenter(),
        );

        let card_r = Rect::new(20.0, 44.0, w - 40.0, 136.0);
        d2d.fill_rounded_rect(card_r, 12.0, Color::white(0.036));
        d2d.stroke_rounded_rect(card_r, 12.0, 1.0, Color::white(0.07));

        let btn_w = measure_action_btn_width(&mut d2d, &["Scan", "Scanning"], 11.5, 5.5).max(100.0);
        let pri_w = measure_action_btn_width(&mut d2d, &["Sync Now", "Syncing"], 11.5, 5.5).max(118.0);
        let states = [
            ("Diam (Idle)", ActionPhase::Idle),
            (
                "Berjalan (Running)",
                ActionPhase::Running { started_ms: 12_000, timeout_ms: 15_000, pending: None },
            ),
            (
                "Berhasil (Success 1,2s)",
                ActionPhase::Success { finished_ms: 12_000, until_ms: 13_200 },
            ),
            (
                "Gagal (Failed)",
                ActionPhase::Failed {
                    finished_ms: 12_000,
                    until_ms: 14_200,
                    reason: "Koneksi gagal".to_string(),
                },
            ),
        ];
        let col_w = (card_r.w - 24.0) / 4.0;
        for (i, (caption, phase)) in states.into_iter().enumerate() {
            let cx = card_r.x + 12.0 + i as f32 * col_w;
            d2d.draw_text(
                caption,
                Rect::new(cx, card_r.y + 12.0, col_w - 8.0, 16.0),
                &TextStyle::default().size(10.5).medium().color(Color::white(0.65)).vcenter(),
            );
            let mut st = ActionButtonState::default();
            st.set_phase_for_preview(phase.clone());
            let _ = draw_action_btn(
                &mut d2d,
                &mut hits,
                &format!("prev_sec_{i}"),
                Rect::new(cx, card_r.y + 38.0, btn_w, 26.0),
                &st,
                Some(IconId::Search),
                "Scan",
                "Scanning",
                false,
                &input,
            );
            let _ = draw_action_btn(
                &mut d2d,
                &mut hits,
                &format!("prev_pri_{i}"),
                Rect::new(cx, card_r.y + 76.0, pri_w, 26.0),
                &st,
                Some(IconId::Refresh),
                "Sync Now",
                "Syncing",
                true,
                &input,
            );
            if matches!(phase, ActionPhase::Failed { .. }) {
                d2d.draw_text(
                    "Koneksi gagal",
                    Rect::new(cx, card_r.y + 108.0, col_w - 8.0, 16.0),
                    &TextStyle::default().size(10.0).color(Color::rgb(252, 165, 165)).vcenter(),
                );
            }
        }

        // Row 2: Copy icon -> check & Test Voice speaker animation
        let card2 = Rect::new(20.0, 196.0, w - 40.0, 124.0);
        d2d.fill_rounded_rect(card2, 12.0, Color::white(0.036));
        d2d.stroke_rounded_rect(card2, 12.0, 1.0, Color::white(0.07));
        d2d.draw_text(
            "Tombol Copy (Salin → Centang) & Test Voice (Speaker Aktif)",
            Rect::new(card2.x + 14.0, card2.y + 12.0, card2.w - 28.0, 18.0),
            &TextStyle::default().size(11.5).medium().color(Color::white(0.84)).vcenter(),
        );
        let cw = measure_icon_pill_btn_width(&mut d2d, "Copy URL", 11.0, 5.0).max(96.0);
        d2d.draw_text(
            "Copy (Diam)",
            Rect::new(card2.x + 14.0, card2.y + 42.0, 120.0, 14.0),
            &TextStyle::default().size(10.0).color(Color::white(0.58)),
        );
        let _ = draw_copy_btn(
            &mut d2d,
            &mut hits,
            "prev_copy_idle",
            Rect::new(card2.x + 14.0, card2.y + 62.0, cw, 24.0),
            "Copy URL",
            &input,
        );
        d2d.draw_text(
            "Copy (Tersalin 1,2s)",
            Rect::new(card2.x + 150.0, card2.y + 42.0, 130.0, 14.0),
            &TextStyle::default().size(10.0).color(Color::white(0.58)),
        );
        hits.mark_copied("prev_copy_ok", input.now_ms);
        let _ = draw_copy_btn(
            &mut d2d,
            &mut hits,
            "prev_copy_ok",
            Rect::new(card2.x + 150.0, card2.y + 62.0, cw, 24.0),
            "Copy URL",
            &input,
        );

        // Test Voice idle vs speaking
        for (idx, (lbl, btn_txt, speaking)) in [
            ("Test Voice (Diam)", "Test Voice", false),
            ("Test Voice (Berbicara)", "Stop", true),
        ]
        .into_iter()
        .enumerate()
        {
            let vx = card2.x + 320.0 + idx as f32 * 170.0;
            d2d.draw_text(
                lbl,
                Rect::new(vx, card2.y + 42.0, 160.0, 14.0),
                &TextStyle::default().size(10.0).color(Color::white(0.58)),
            );
            let vr = Rect::new(vx, card2.y + 62.0, 108.0, 26.0);
            let (bg, bd, fg) = if speaking {
                (
                    Color::rgba(52, 211, 153, 0.18),
                    Color::rgba(52, 211, 153, 0.42),
                    Color::rgb(110, 231, 183),
                )
            } else {
                (Color::white(0.05), Color::white(0.08), Color::white(0.75))
            };
            d2d.fill_rounded_rect(vr, 13.0, bg);
            d2d.stroke_rounded_rect(vr, 13.0, 1.0, bd);
            d2d.draw_animated_speaker(
                Rect::new(vr.x + 12.0, vr.center_y() - 6.5, 13.0, 13.0),
                fg,
                input.now_ms,
                speaking,
                true,
            );
            d2d.draw_text(
                btn_txt,
                Rect::new(vr.x + 31.0, vr.y, vr.w - 37.0, vr.h),
                &TextStyle::default().size(11.0).medium().color(fg).vcenter().nowrap(),
            );
        }

        hits.end(&input);
        assert!(d2d.end_frame());
        save_dib(&dib, pw, ph, &out.join("gerakan-tombol.png"));
    }

    // 2. gerakan-mic.png
    {
        let (w, h) = (700.0f32, 310.0f32);
        let (pw, ph) = ((w * SCALE) as i32, (h * SCALE) as i32);
        let mut dib = GdiDib::default();
        assert!(unsafe { dib.ensure(GetDC(None), pw, ph) });
        let input = UiInput { now_ms: 15_250, dt: 0.016, ..Default::default() };

        assert!(d2d.begin_frame(dib.dc(), pw as u32, ph as u32, SCALE));
        d2d.fill_rect(Rect::new(0.0, 0.0, w, h), Color::rgb(11, 12, 16));
        d2d.draw_text(
            "Test Mic — Spektrum Suara Nyata (Diam, Hening, Pelan, Keras, Memproses)",
            Rect::new(20.0, 14.0, w - 40.0, 22.0),
            &TextStyle::default().size(13.5).semibold().color(Color::white(0.95)).vcenter(),
        );

        let card_r = Rect::new(20.0, 44.0, w - 40.0, 246.0);
        d2d.fill_rounded_rect(card_r, 12.0, Color::white(0.036));
        d2d.stroke_rounded_rect(card_r, 12.0, 1.0, Color::white(0.07));

        let rows: [(&str, &str, Option<([f32; 5], &str)>, bool); 5] = [
            ("Diam (Idle)", "Siap merekam 4,5 detik untuk uji mikrofon", None, false),
            (
                "Merekam · Hening (RMS ≈ 0.04)",
                "Batang hampir rata saat ruangan senyap",
                Some(([0.04, 0.05, 0.05, 0.04, 0.03], "3.8s")),
                false,
            ),
            (
                "Merekam · Suara Pelan (RMS ≈ 0.25)",
                "Batang rendah mengikuti suara lirih",
                Some(([0.16, 0.26, 0.30, 0.23, 0.14], "2.4s")),
                false,
            ),
            (
                "Merekam · Suara Keras (RMS ≈ 0.92)",
                "Batang tinggi & menyala saat suara jelas",
                Some(([0.58, 0.90, 0.98, 0.84, 0.52], "1.1s")),
                false,
            ),
            (
                "Memproses (Transkripsi Whisper)",
                "Menunggu hasil teks sebelum ditampilkan",
                None,
                true,
            ),
        ];
        let em = Color::rgb(52, 211, 153);
        for (i, (title, sub, rec, proc)) in rows.into_iter().enumerate() {
            let ry = card_r.y + 8.0 + i as f32 * 46.0;
            if i > 0 {
                d2d.draw_line(card_r.x + 12.0, ry, card_r.right() - 12.0, ry, 1.0, Color::white(0.06));
            }
            d2d.draw_text(
                title,
                Rect::new(card_r.x + 14.0, ry + 6.0, card_r.w - 180.0, 16.0),
                &TextStyle::default().size(11.5).medium().color(Color::white(0.94)).vcenter(),
            );
            d2d.draw_text(
                sub,
                Rect::new(card_r.x + 14.0, ry + 24.0, card_r.w - 180.0, 15.0),
                &TextStyle::default().size(10.0).color(Color::white(0.56)).vcenter(),
            );
            let br = Rect::new(card_r.right() - 152.0, ry + 10.0, 138.0, 26.0);
            if let Some((rms, cd)) = rec {
                d2d.fill_rounded_rect(br, 13.0, em.with_alpha(0.15));
                d2d.stroke_rounded_rect(br, 13.0, 1.0, em.with_alpha(0.45));
                d2d.draw_icon(
                    IconId::Mic,
                    Rect::new(br.x + 10.0, br.center_y() - 6.0, 12.0, 12.0),
                    em,
                    1.95,
                    1.0,
                );
                draw_mic_spectrum(
                    &mut d2d,
                    Rect::new(br.x + 28.0, br.center_y() - 7.0, 56.0, 14.0),
                    &rms,
                    true,
                    em,
                );
                d2d.draw_text(
                    cd,
                    Rect::new(br.right() - 42.0, br.y, 34.0, br.h),
                    &TextStyle::default()
                        .size(10.5)
                        .semibold()
                        .color(Color::rgb(110, 231, 183))
                        .right()
                        .vcenter(),
                );
            } else if proc {
                d2d.fill_rounded_rect(br, 13.0, Color::white(0.09));
                d2d.stroke_rounded_rect(br, 13.0, 1.0, Color::white(0.16));
                d2d.draw_spinner(br.x + 24.0, br.center_y(), 5.0, 1.65, Color::white(0.88), input.now_ms, true);
                d2d.draw_text(
                    "Processing",
                    Rect::new(br.x + 36.0, br.y, br.w - 42.0, br.h),
                    &TextStyle::default().size(11.0).medium().color(Color::white(0.88)).vcenter(),
                );
            } else {
                d2d.fill_rounded_rect(br, 13.0, Color::white(0.05));
                d2d.stroke_rounded_rect(br, 13.0, 1.0, Color::white(0.08));
                d2d.draw_icon(
                    IconId::Mic,
                    Rect::new(br.x + 32.0, br.center_y() - 6.0, 12.0, 12.0),
                    Color::white(0.76),
                    1.85,
                    1.0,
                );
                d2d.draw_text(
                    "Test Mic",
                    Rect::new(br.x + 49.5, br.y, br.w - 55.0, br.h),
                    &TextStyle::default().size(11.0).medium().color(Color::white(0.76)).vcenter(),
                );
            }
        }
        assert!(d2d.end_frame());
        save_dib(&dib, pw, ph, &out.join("gerakan-mic.png"));
    }

    // 3. gerakan-segmented.png (0% / 25% / 50% / 75% / 100% liquid motion frames)
    {
        let (w, h) = (640.0f32, 310.0f32);
        let (pw, ph) = ((w * SCALE) as i32, (h * SCALE) as i32);
        let mut dib = GdiDib::default();
        assert!(unsafe { dib.ensure(GetDC(None), pw, ph) });

        // Capture authentic spring trajectory from index 0 -> 2 over real 16ms frames
        let mut sim_hits = HitRegistry::new();
        sim_hits.animations_override = Some(true);
        let _ = sim_hits.step_segmented("sim", 0.0, 0.016);
        let mut traj: Vec<(f32, f32)> = vec![(0.0, 0.0)];
        for _ in 0..24 {
            let (p, s) = sim_hits.step_segmented("sim", 2.0, 0.016);
            traj.push((p, s));
            if !sim_hits.any_widget_animating(1_000) {
                break;
            }
        }
        let pick = |frac: f32| -> (f32, f32) {
            let idx = ((traj.len().saturating_sub(1)) as f32 * frac).round() as usize;
            traj[idx.min(traj.len() - 1)]
        };

        assert!(d2d.begin_frame(dib.dc(), pw as u32, ph as u32, SCALE));
        d2d.fill_rect(Rect::new(0.0, 0.0, w, h), Color::rgb(11, 12, 16));
        d2d.draw_text(
            "draw_segmented — Gerakan Liquid (0% / 25% / 50% / 75% / 100%)",
            Rect::new(20.0, 14.0, w - 40.0, 22.0),
            &TextStyle::default().size(13.5).semibold().color(Color::white(0.95)).vcenter(),
        );

        let card_r = Rect::new(20.0, 44.0, w - 40.0, 246.0);
        d2d.fill_rounded_rect(card_r, 12.0, Color::white(0.036));
        d2d.stroke_rounded_rect(card_r, 12.0, 1.0, Color::white(0.07));

        let opts: [(&str, &str); 3] = [("small", "Kecil"), ("normal", "Normal"), ("large", "Besar")];
        let input = UiInput { now_ms: 10_000, dt: 0.001, ..Default::default() };
        for (i, (lbl, frac)) in [
            ("0%", 0.0f32),
            ("25%", 0.25),
            ("50%", 0.50),
            ("75%", 0.75),
            ("100%", 1.0),
        ]
        .into_iter()
        .enumerate()
        {
            let (pos, stretch) = pick(frac);
            let ry = card_r.y + 14.0 + i as f32 * 45.0;
            d2d.draw_text(
                &format!("{}  (pos {:.2}, stretch {:+.2})", lbl, pos, stretch),
                Rect::new(card_r.x + 16.0, ry, 230.0, 28.0),
                &TextStyle::default().size(11.0).medium().color(Color::white(0.76)).vcenter(),
            );
            let mut row_hits = HitRegistry::new();
            row_hits.animations_override = Some(true);
            row_hits.seed_segmented_state("prev_seg", pos, stretch * 24.0, 2.0);
            let _ = draw_segmented(
                &mut d2d,
                &mut row_hits,
                "prev_seg",
                Rect::new(card_r.x + 260.0, ry, 316.0, 28.0),
                &opts,
                "large",
                None,
                &input,
            );
        }
        assert!(d2d.end_frame());
        save_dib(&dib, pw, ph, &out.join("gerakan-segmented.png"));
    }
}
