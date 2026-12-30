//! Reads the text on screen with Windows' own OCR.
//!
//! Apps that draw their own interface (CapCut, most editors and games) give UI Automation nothing
//! but one big pane. The words on their buttons are still readable, which makes them clickable by
//! name and shows what an action changed.

use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

/// x, y, width, height in physical pixels.
pub type Rect = (i32, i32, i32, i32);

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: Rect,
}

/// Words that belong together: one label, menu item or sentence.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    pub rect: Rect,
    pub words: Vec<Word>,
}

impl Line {
    fn from_words(words: Vec<Word>) -> Option<Self> {
        let first = words.first()?;
        let (mut l, mut t, mut r, mut b) =
            (first.rect.0, first.rect.1, first.rect.0 + first.rect.2, first.rect.1 + first.rect.3);
        for w in &words {
            l = l.min(w.rect.0);
            t = t.min(w.rect.1);
            r = r.max(w.rect.0 + w.rect.2);
            b = b.max(w.rect.1 + w.rect.3);
        }
        let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        Some(Self { text, rect: (l, t, r - l, b - t), words })
    }

    pub fn center(&self) -> (i32, i32) {
        (self.rect.0 + self.rect.2 / 2, self.rect.1 + self.rect.3 / 2)
    }
}

struct Engine(OcrEngine);
// The engine is agile; the bindings just do not say so.
unsafe impl Send for Engine {}
unsafe impl Sync for Engine {}

fn engine() -> Option<&'static OcrEngine> {
    static ENGINE: std::sync::OnceLock<Option<Engine>> = std::sync::OnceLock::new();
    ENGINE
        .get_or_init(|| OcrEngine::TryCreateFromUserProfileLanguages().ok().map(Engine))
        .as_ref()
        .map(|e| &e.0)
}

/// Grey picture, `SCALE` halves larger. Small interface text is read far better that way.
fn enlarge(bgra: &[u8], w: usize, h: usize, num: usize, den: usize) -> (Vec<u8>, usize, usize) {
    let grey: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .take(w * h)
        .map(|p| ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8)
        .collect();
    if num == den {
        return (grey, w, h);
    }
    let (nw, nh) = (w * num / den, h * num / den);
    let column: Vec<(usize, usize, u32)> = (0..nw)
        .map(|x| {
            let fx = x * den * 256 / num;
            let x0 = (fx >> 8).min(w - 1);
            (x0, (x0 + 1).min(w - 1), (fx & 255) as u32)
        })
        .collect();
    let mut out = vec![0u8; nw * nh];
    for (y, row) in out.chunks_exact_mut(nw).enumerate() {
        let fy = y * den * 256 / num;
        let y0 = (fy >> 8).min(h - 1);
        let y1 = (y0 + 1).min(h - 1);
        let wy = (fy & 255) as u32;
        let (top, bottom) = (&grey[y0 * w..y0 * w + w], &grey[y1 * w..y1 * w + w]);
        for (px, &(x0, x1, wx)) in row.iter_mut().zip(&column) {
            let a = top[x0] as u32 * (256 - wx) + top[x1] as u32 * wx;
            let b = bottom[x0] as u32 * (256 - wx) + bottom[x1] as u32 * wx;
            *px = ((a * (256 - wy) + b * wy) >> 16) as u8;
        }
    }
    (out, nw, nh)
}

/// Reads a BGRA picture whose top left pixel sits at `origin` on the desktop.
pub fn read(bgra: &[u8], w: usize, h: usize, origin: (i32, i32)) -> Option<Vec<Line>> {
    read_scaled(bgra, w, h, origin, 3, 2)
}

fn read_scaled(
    bgra: &[u8],
    w: usize,
    h: usize,
    origin: (i32, i32),
    num: usize,
    den: usize,
) -> Option<Vec<Line>> {
    if w < 40 || h < 40 || bgra.len() < w * h * 4 {
        return None;
    }
    let engine = engine()?;
    let limit = OcrEngine::MaxImageDimension().unwrap_or(2600) as usize;
    let (num, den) = if w.max(h) * num / den > limit { (1, 1) } else { (num, den) };
    let (grey, gw, gh) = enlarge(bgra, w, h, num, den);
    let run = || -> windows::core::Result<Vec<Line>> {
        let writer = DataWriter::new()?;
        writer.WriteBytes(&grey)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Gray8,
            gw as i32,
            gh as i32,
        )?;
        let result = engine.RecognizeAsync(&bitmap)?.get()?;
        let back = den as f32 / num as f32;
        let mut lines = Vec::new();
        for line in result.Lines()? {
            let mut words = Vec::new();
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                words.push(Word {
                    text: word.Text()?.to_string(),
                    rect: (
                        origin.0 + (r.X * back) as i32,
                        origin.1 + (r.Y * back) as i32,
                        (r.Width * back).ceil() as i32,
                        (r.Height * back).ceil() as i32,
                    ),
                });
            }
            lines.extend(split_columns(words));
        }
        Ok(lines)
    };
    run().ok()
}

/// OCR joins labels that merely share a row, such as the entries of a toolbar. A gap wider than
/// about one and a half letters heights starts a new label.
fn split_columns(words: Vec<Word>) -> Vec<Line> {
    let mut out = Vec::new();
    let mut group: Vec<Word> = Vec::new();
    for w in words {
        if let Some(last) = group.last() {
            let gap = w.rect.0 - (last.rect.0 + last.rect.2);
            if gap * 2 > last.rect.3.max(w.rect.3) * 3 {
                out.extend(Line::from_words(std::mem::take(&mut group)));
            }
        }
        group.push(w);
    }
    out.extend(Line::from_words(group));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `SELABAR_OCR_IMG=file.png cargo test --lib -- --ignored ocr_of_a_file --nocapture`
    #[test]
    #[ignore]
    fn ocr_of_a_file() {
        for path in std::env::var("SELABAR_OCR_IMG").unwrap().split(';') {
            let img = image::open(path).unwrap().to_rgba8();
            let (w, h) = (img.width() as usize, img.height() as usize);
            let mut px = img.into_raw();
            px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            for (num, den) in [(1, 1), (3, 2), (2, 1)] {
                let t = std::time::Instant::now();
                let lines = read_scaled(&px, w, h, (0, 0), num, den).unwrap();
                println!("== {path} x{num}/{den}: {} label, {} ms", lines.len(), t.elapsed().as_millis());
                let all: Vec<String> = lines.iter().map(|l| format!("{}@{},{}", l.text, l.center().0, l.center().1)).collect();
                println!("{}", all.join(" | "));
            }
        }
    }
}
