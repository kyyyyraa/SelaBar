//! Draws the in-app tutorial modal to PNG files without opening a window.
//!
//! Run: `cargo test --offline --lib tutorial_preview -- --ignored --nocapture`
//! Outputs to `target/tutorial-preview` (or `target/tutorial-preview/<TUTORIAL_PREVIEW_SUBDIR>`).
//! Optional `TUTORIAL_PREVIEW_SLIDE=<idx>` limits rendering to a single slide index.

use crate::backend::screen_ring::GdiDib;
use crate::ui::companion::CompanionRenderer;
use crate::ui::d2d::{Color, D2dEngine, Rect};
use crate::ui::tutorial::{draw_tutorial_modal, TutorialState};
use crate::ui::widgets::{HitRegistry, UiInput};
use std::path::{Path, PathBuf};
use windows::Win32::Graphics::Gdi::GetDC;

const SCALE: f32 = 1.25;
const TIME_POINTS: &[(&str, u64)] = &[
    ("t05", 500),
    ("t20", 2_000),
    ("t42", 4_200),
    ("t65", 6_500),
    ("t80", 8_000),
];

fn render_shot(
    d2d: &mut D2dEngine,
    comp: &mut CompanionRenderer,
    slide_idx: usize,
    is_update_notice: bool,
    is_id: bool,
    size: (f32, f32),
    t_ms: u64,
    out_path: &Path,
) {
    let (w, h) = size;
    let (pw, ph) = ((w * SCALE).round() as i32, (h * SCALE).round() as i32);
    let mut dib = GdiDib::default();
    assert!(unsafe { dib.ensure(GetDC(None), pw, ph) });

    let mut hits = HitRegistry::new();
    let mut state = TutorialState::default();
    state.show(is_update_notice, 10_000);
    if slide_idx > 0 {
        state.goto_slide(slide_idx, 10_000);
    }
    state.open_anim = 1.0;
    state.slide_fade = 1.0;
    state.last_rendered_slide = state.slide_idx;
    state.slide_started_ms = 10_000;

    // Two frames: first primes SVG icon caches, second renders the target timestamp cleanly.
    for step in 0..2u64 {
        let input = UiInput {
            now_ms: 10_000 + t_ms + step,
            dt: 0.016,
            ..Default::default()
        };
        assert!(d2d.begin_frame(dib.dc(), pw as u32, ph as u32, SCALE));
        let full = Rect::new(0.0, 0.0, w, h);
        d2d.fill_rect(full, Color::rgb(11, 12, 16));
        hits.begin(&input);
        let _ = draw_tutorial_modal(d2d, &mut hits, full, is_id, &mut state, comp, &input);
        assert!(d2d.end_frame());
    }

    let px = dib.pixels();
    let img = image::RgbImage::from_fn(pw as u32, ph as u32, |x, y| {
        let i = ((y * pw as u32 + x) * 4) as usize;
        image::Rgb([px[i + 2], px[i + 1], px[i]])
    });
    img.save(out_path).unwrap();
}

fn discover_slide_count(is_update_notice: bool) -> usize {
    let mut state = TutorialState::default();
    state.show(is_update_notice, 10_000);
    let mut count = 1usize;
    for idx in 1..20 {
        state.goto_slide(idx, 10_000);
        if state.slide_idx == idx {
            count = idx + 1;
        } else {
            break;
        }
    }
    count
}

#[test]
#[ignore]
fn tutorial_preview_to_png() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/tutorial-preview");
    let subdir = std::env::var("TUTORIAL_PREVIEW_SUBDIR").unwrap_or_default();
    let out = if subdir.trim().is_empty() {
        base
    } else {
        base.join(subdir.trim())
    };
    std::fs::create_dir_all(&out).unwrap();

    let only_slide: Option<usize> = std::env::var("TUTORIAL_PREVIEW_SLIDE")
        .ok()
        .and_then(|s| s.trim().parse().ok());

    let mut d2d = D2dEngine::new().unwrap();
    let mut comp = CompanionRenderer::new();

    let total = discover_slide_count(false);
    println!("tutorial_preview: {} slides -> {}", total, out.display());

    for idx in 0..total {
        if let Some(wanted) = only_slide {
            if idx != wanted {
                continue;
            }
        }
        for &(tag, t_ms) in TIME_POINTS {
            let file = format!("slide-{idx}-{tag}.png");
            render_shot(&mut d2d, &mut comp, idx, false, true, (840.0, 640.0), t_ms, &out.join(&file));
            println!("  {file}");
        }
        let file_en = format!("slide-{idx}-en.png");
        render_shot(&mut d2d, &mut comp, idx, false, false, (840.0, 640.0), 4_200, &out.join(&file_en));
        println!("  {file_en}");

        let file_kecil = format!("slide-{idx}-kecil.png");
        render_shot(&mut d2d, &mut comp, idx, false, true, (680.0, 500.0), 4_200, &out.join(&file_kecil));
        println!("  {file_kecil}");
    }

    if only_slide.is_none() {
        render_shot(&mut d2d, &mut comp, 0, true, true, (840.0, 640.0), 1_500, &out.join("update-id.png"));
        println!("  update-id.png");
        render_shot(&mut d2d, &mut comp, 0, true, false, (840.0, 640.0), 1_500, &out.join("update-en.png"));
        println!("  update-en.png");
        render_shot(&mut d2d, &mut comp, 0, true, true, (680.0, 500.0), 1_500, &out.join("update-kecil.png"));
        println!("  update-kecil.png");
    }
}
