//! Tells whether an action changed the screen, and where.
//!
//! A probe is the monitor reduced to 4x4 px cells. That is fine enough to see one typed letter or
//! a toggled button, which a whole-screen average hides.

use std::sync::Mutex;

use crate::backend::screen_ring::{active_monitor_rect, GdiDib, PhysicalPixels};
use windows::Win32::Graphics::Gdi::{BitBlt, GdiFlush, GetDC, ReleaseDC, CAPTUREBLT, SRCCOPY};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

const CELL: usize = 4;
/// Difference in a cell's mean brightness or tint that counts as a change.
const CELL_DELTA: u8 = 7;
/// Cells around the target that must change. A blinking caret alone stays below `MIN_FAR`.
const MIN_NEAR: usize = 3;
const MIN_FAR: usize = 24;
/// "Near" the target, in pixels.
const NEAR_PX: i32 = 140;

/// `(x, y, w, h)` in screen pixels.
pub type Area = (i32, i32, i32, i32);

/// The window under a point, or the one in front.
pub fn window_area(at: Option<(i32, i32)>) -> Option<Area> {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetWindowRect, WindowFromPoint, GA_ROOT};
    let _px = PhysicalPixels::enter();
    unsafe {
        let hwnd = match at {
            Some((x, y)) => GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT),
            None => GetForegroundWindow(),
        };
        let mut r = RECT::default();
        if hwnd.0.is_null() || GetWindowRect(hwnd, &mut r).is_err() {
            return None;
        }
        (r.right > r.left && r.bottom > r.top)
            .then_some((r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}

#[derive(Clone)]
pub struct Probe {
    cols: usize,
    rows: usize,
    origin: (i32, i32),
    /// Two bytes per cell: brightness, then red-blue tint.
    cells: Vec<u8>,
    pub foreground: isize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Change {
    pub near: usize,
    pub far: usize,
    /// Share of the screen that changed, 0..1.
    pub share: f32,
    pub window_changed: bool,
    /// Changed area in screen pixels `(x, y, w, h)`.
    pub area: Option<Area>,
}

impl Change {
    pub fn seen(&self) -> bool {
        self.window_changed || self.near >= MIN_NEAR || self.near + self.far >= MIN_FAR
    }

    /// Changed where the action happened, or too much to be a coincidence.
    pub fn certain(&self) -> bool {
        self.window_changed || self.near >= MIN_NEAR || self.share >= 0.02
    }
}

fn reduce(bgra: &[u8], w: usize, h: usize) -> (usize, usize, Vec<u8>) {
    let (cols, rows) = (w / CELL, h / CELL);
    let mut out = vec![0u8; cols * rows * 2];
    if bgra.len() < w * h * 4 {
        return (0, 0, Vec::new());
    }
    let mut sums = vec![(0u32, 0u32, 0u32); cols];
    for r in 0..rows {
        sums.fill((0, 0, 0));
        for y in r * CELL..(r + 1) * CELL {
            let line = &bgra[y * w * 4..y * w * 4 + cols * CELL * 4];
            for (s, cell) in sums.iter_mut().zip(line.as_chunks::<{ CELL * 4 }>().0) {
                for px in cell.as_chunks::<4>().0 {
                    s.0 += px[0] as u32;
                    s.1 += px[1] as u32;
                    s.2 += px[2] as u32;
                }
            }
        }
        let n = (CELL * CELL) as u32;
        for (c, (b, g, red)) in sums.iter().enumerate() {
            let i = (r * cols + c) * 2;
            out[i] = ((red * 77 + g * 150 + b * 29) / (256 * n)) as u8;
            out[i + 1] = ((255 * n + red - b) / (2 * n)) as u8;
        }
    }
    (cols, rows, out)
}

static DIB: Mutex<Option<GdiDib>> = Mutex::new(None);

impl Probe {
    /// Takes about as long as one screen copy (10 to 30 ms). The cursor is not part of the image.
    pub fn capture() -> Option<Self> {
        let _px = PhysicalPixels::enter();
        let (x, y, w, h) = active_monitor_rect();
        let mut slot = DIB.lock().unwrap_or_else(|e| e.into_inner());
        let dib = slot.get_or_insert_with(GdiDib::default);
        unsafe {
            let screen = GetDC(None);
            if screen.0.is_null() {
                return None;
            }
            let ok = dib.ensure(screen, w, h)
                && BitBlt(dib.dc(), 0, 0, w, h, Some(screen), x, y, SRCCOPY | CAPTUREBLT).is_ok()
                && GdiFlush().as_bool();
            let _ = ReleaseDC(None, screen);
            if !ok {
                return None;
            }
            let (cols, rows, cells) = reduce(dib.pixels(), w as usize, h as usize);
            Some(Self {
                cols,
                rows,
                origin: (x, y),
                cells,
                foreground: GetForegroundWindow().0 as isize,
            })
        }
    }

    /// Reduces a picture that was already taken.
    pub fn from_pixels(bgra: &[u8], w: usize, h: usize, origin: (i32, i32)) -> Self {
        let (cols, rows, cells) = reduce(bgra, w, h);
        Self { cols, rows, origin, cells, foreground: unsafe { GetForegroundWindow().0 as isize } }
    }

    pub fn identical(&self, other: &Probe) -> bool {
        self.same_shape(other) && !(0..self.cols * self.rows).any(|i| self.cell_changed(other, i))
    }

    /// Whether anything inside `rect` differs.
    pub fn changed_within(&self, other: &Probe, rect: Area) -> bool {
        if !self.same_shape(other) {
            return true;
        }
        let cell = |v: i32, o: i32, max: usize| (((v - o) / CELL as i32).max(0) as usize).min(max);
        let (c0, c1) = (cell(rect.0, self.origin.0, self.cols), cell(rect.0 + rect.2, self.origin.0, self.cols));
        let (r0, r1) = (cell(rect.1, self.origin.1, self.rows), cell(rect.1 + rect.3, self.origin.1, self.rows));
        (r0..r1).any(|r| (c0..c1).any(|c| self.cell_changed(other, r * self.cols + c)))
    }

    /// Frees the screen-sized buffer once no agent is running.
    pub fn release_buffer() {
        *DIB.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn same_shape(&self, other: &Probe) -> bool {
        self.cols == other.cols && self.rows == other.rows && self.origin == other.origin
    }

    fn cell_changed(&self, other: &Probe, i: usize) -> bool {
        self.cells[i * 2].abs_diff(other.cells[i * 2]) >= CELL_DELTA
            || self.cells[i * 2 + 1].abs_diff(other.cells[i * 2 + 1]) >= CELL_DELTA
    }

    /// Cells that move on their own (video, spinner, caret), measured before the action.
    pub fn moving_cells(&self, later: &Probe) -> Vec<bool> {
        if !self.same_shape(later) {
            return Vec::new();
        }
        let raw: Vec<bool> = (0..self.cols * self.rows)
            .map(|i| self.cell_changed(later, i))
            .collect();
        let mut out = raw.clone();
        for r in 0..self.rows {
            for c in 0..self.cols {
                if !raw[r * self.cols + c] {
                    continue;
                }
                for nr in r.saturating_sub(2)..(r + 3).min(self.rows) {
                    for nc in c.saturating_sub(2)..(c + 3).min(self.cols) {
                        out[nr * self.cols + nc] = true;
                    }
                }
            }
        }
        out
    }

    /// `ignore` comes from [`Self::moving_cells`]; empty means nothing to ignore. `within` limits the
    /// comparison to one window (plus the surroundings of `at`), so a clock or terminal elsewhere on
    /// screen is not mistaken for a result.
    pub fn change_to(
        &self,
        after: &Probe,
        at: Option<(i32, i32)>,
        ignore: &[bool],
        within: Option<Area>,
    ) -> Change {
        let window_changed = self.foreground != after.foreground;
        if !self.same_shape(after) {
            return Change { near: 0, far: usize::MAX / 4, share: 1.0, window_changed, area: None };
        }
        let (mut near, mut far) = (0usize, 0usize);
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        for r in 0..self.rows {
            for c in 0..self.cols {
                let i = r * self.cols + c;
                if ignore.get(i).copied().unwrap_or(false) || !self.cell_changed(after, i) {
                    continue;
                }
                let px = self.origin.0 + (c * CELL) as i32;
                let py = self.origin.1 + (r * CELL) as i32;
                let close = at.is_some_and(|(ax, ay)| {
                    (px - ax).abs() <= NEAR_PX && (py - ay).abs() <= NEAR_PX
                });
                let inside = within
                    .is_none_or(|(x, y, w, h)| px >= x && py >= y && px < x + w && py < y + h);
                if !close && !inside {
                    continue;
                }
                (x0, y0, x1, y1) = (x0.min(c), y0.min(r), x1.max(c), y1.max(r));
                if close {
                    near += 1;
                } else {
                    far += 1;
                }
            }
        }
        let area = (near + far > 0).then(|| {
            (
                self.origin.0 + (x0 * CELL) as i32,
                self.origin.1 + (y0 * CELL) as i32,
                ((x1 - x0 + 1) * CELL) as i32,
                ((y1 - y0 + 1) * CELL) as i32,
            )
        });
        Change {
            near,
            far,
            share: (near + far) as f32 / (self.cols * self.rows).max(1) as f32,
            window_changed,
            area,
        }
    }
}

#[cfg(test)]
impl Probe {
    pub(crate) fn from_bgra(bgra: &[u8], w: usize, h: usize) -> Self {
        let (cols, rows, cells) = reduce(bgra, w, h);
        Self { cols, rows, origin: (0, 0), cells, foreground: 1 }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const W: usize = 1920;
    pub(crate) const H: usize = 1200;

    pub(crate) fn blank() -> Vec<u8> {
        [245u8, 245, 245, 255].repeat(W * H)
    }

    pub(crate) fn fill(buf: &mut [u8], x: usize, y: usize, w: usize, h: usize, bgr: [u8; 3]) {
        for row in y..y + h {
            for col in x..x + w {
                buf[(row * W + col) * 4..(row * W + col) * 4 + 3].copy_from_slice(&bgr);
            }
        }
    }

    fn change(a: &[u8], b: &[u8], at: (i32, i32)) -> Change {
        Probe::from_bgra(a, W, H).change_to(&Probe::from_bgra(b, W, H), Some(at), &[], None)
    }

    #[test]
    fn small_ui_changes_are_seen_where_the_old_average_missed_them() {
        use crate::backend::screen_ring::{compute_mad_96x60, downsample_96x60_gray};
        let a = blank();
        let cases: [(&str, usize, usize, usize, usize, [u8; 3]); 4] = [
            ("tombol toggle 32x32 jadi abu-abu muda", 600, 80, 32, 32, [225, 225, 225]),
            ("centang 14x14", 600, 80, 14, 14, [200, 90, 20]),
            ("satu huruf 9x14", 600, 80, 9, 14, [40, 40, 40]),
            ("garis bawah tab 60x3", 600, 80, 60, 3, [200, 90, 20]),
        ];
        for (what, x, y, w, h, c) in cases {
            let mut b = a.clone();
            fill(&mut b, x, y, w, h, c);
            let ch = change(&a, &b, (x as i32 + 5, y as i32 + 5));
            assert!(ch.seen(), "{what}: {ch:?}");
            let old = compute_mad_96x60(
                &downsample_96x60_gray(&a, W as u32, H as u32),
                &downsample_96x60_gray(&b, W as u32, H as u32),
            );
            assert!(old < 0.45, "{what}: cara lama ternyata melihatnya ({old})");
        }
    }

    #[test]
    fn an_unchanged_screen_or_a_far_caret_is_not_a_change() {
        let a = blank();
        assert!(!change(&a, &a, (600, 80)).seen());
        let mut caret = a.clone();
        fill(&mut caret, 1500, 900, 2, 18, [0, 0, 0]);
        assert!(!change(&a, &caret, (600, 80)).seen());
    }

    #[test]
    fn another_app_that_updates_itself_is_not_the_result() {
        let a = blank();
        let mut b = a.clone();
        // A terminal prints below the window that was clicked.
        fill(&mut b, 100, 1000, 900, 60, [20, 20, 20]);
        let (p, q) = (Probe::from_bgra(&a, W, H), Probe::from_bgra(&b, W, H));
        let window = Some((400, 200, 900, 600));
        assert!(!p.change_to(&q, Some((600, 400)), &[], window).seen());
        assert!(p.change_to(&q, Some((600, 400)), &[], None).seen());
        // A menu may hang over the edge of its window.
        fill(&mut b, 1290, 420, 80, 60, [255, 255, 255]);
        fill(&mut b, 1295, 425, 60, 10, [0, 0, 0]);
        let q = Probe::from_bgra(&b, W, H);
        assert!(p.change_to(&q, Some((1280, 400)), &[], window).seen());
    }

    #[test]
    fn a_playing_video_does_not_count_but_the_button_next_to_it_does() {
        let mut a = blank();
        fill(&mut a, 100, 200, 800, 450, [10, 10, 10]);
        let mut a2 = a.clone();
        fill(&mut a2, 100, 200, 800, 450, [90, 20, 60]);
        let (p1, p2) = (Probe::from_bgra(&a, W, H), Probe::from_bgra(&a2, W, H));
        let moving = p1.moving_cells(&p2);

        let mut next_frame = a2.clone();
        fill(&mut next_frame, 100, 200, 800, 450, [160, 200, 30]);
        let only_video = p2.change_to(&Probe::from_bgra(&next_frame, W, H), Some((1000, 700)), &moving, None);
        assert!(!only_video.seen(), "{only_video:?}");

        fill(&mut next_frame, 990, 690, 24, 24, [200, 90, 20]);
        let with_button = p2.change_to(&Probe::from_bgra(&next_frame, W, H), Some((1000, 700)), &moving, None);
        assert!(with_button.seen());
    }

    #[test]
    fn a_new_page_reports_a_large_share_and_its_area() {
        let a = blank();
        let mut b = a.clone();
        fill(&mut b, 200, 100, 1600, 1000, [30, 30, 30]);
        let ch = change(&a, &b, (300, 300));
        assert!(ch.share > 0.5);
        assert_eq!(ch.area, Some((200, 100, 1600, 1000)));
    }

    #[test]
    fn another_window_in_front_counts_even_if_it_looks_the_same() {
        let p = Probe::from_bgra(&blank(), W, H);
        let mut q = p.clone();
        q.foreground = 2;
        assert!(p.change_to(&q, None, &[], None).seen());
    }

    /// Reads the real screen, sends no input. `cargo test --lib -- --ignored live_probe --nocapture`
    #[test]
    #[ignore]
    fn live_probe_is_fast_enough_to_poll() {
        let _ = Probe::capture();
        let t = std::time::Instant::now();
        let p = Probe::capture().expect("probe");
        let one = t.elapsed();
        println!("probe {}x{} sel, {one:?}", p.cols, p.rows);
        assert!(one.as_millis() < 250);
    }
}
