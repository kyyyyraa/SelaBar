//! Fast, reusable-DIB change-gated screen frame ring buffer service.
//! Completely dormant (0% idle CPU/RAM) when active session refcount == 0.

use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::RgbImage;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SM_CXSCREEN, SM_CYSCREEN,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};

/// Scoped RAII guard for per-monitor V2 physical-pixel coordinates on the current thread
/// (ported from DeskDive's `PhysicalPixels`, Apache-2.0/MIT). Safe on pooled Tokio threads.
pub struct PhysicalPixels(DPI_AWARENESS_CONTEXT);

impl PhysicalPixels {
    pub fn enter() -> Option<Self> {
        let prev = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if prev.0.is_null() {
            None
        } else {
            Some(Self(prev))
        }
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        unsafe {
            let _ = SetThreadDpiAwarenessContext(self.0);
        }
    }
}

pub const THUMB_W: usize = 96;
pub const THUMB_H: usize = 60;
pub const THUMB_LEN: usize = THUMB_W * THUMB_H;

const GRID_COLS: usize = 8;
const GRID_ROWS: usize = 5;
const GRID_TILES: usize = GRID_COLS * GRID_ROWS;
const TILE_W: usize = THUMB_W / GRID_COLS; // 12
const TILE_H: usize = THUMB_H / GRID_ROWS; // 12

const RING_CAPACITY: usize = 8;
const CAPTURE_INTERVAL_MS: u64 = 400;
const HEARTBEAT_MS: u64 = 2000;
const DIFF_THRESHOLD: f32 = 1.5;
const NOISY_TILE_THRESHOLD: f32 = 1.5;
const NOISY_TILE_STREAK: u8 = 3;
const MAX_JPEG_WIDTH: u32 = 1280;
const JPEG_QUALITY: u8 = 70;
/// At 1280 px, 12 px labels on a 1920 px screen are unreadable and the model starts zooming.
/// Enough for buttons and icons. Small text reaches the model through OCR.
const AGENT_JPEG_WIDTH: u32 = 1280;
const AGENT_JPEG_QUALITY: u8 = 78;

#[derive(Debug, Clone)]
pub struct CapturedScreenFrame {
    pub seq: u64,
    pub captured_at_ms: u64,
    pub width: u32,
    pub height: u32,
    pub screen_x: i32,
    pub screen_y: i32,
    pub screen_w: i32,
    pub screen_h: i32,
    pub target_hwnd: isize,
    pub jpeg_bytes: Vec<u8>,
    pub diff_score: f32,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Downscales a top-down BGRA image to a 96x60 grayscale thumbnail (luma BT.601 approximation).
pub fn downsample_96x60_gray(bgra: &[u8], w: u32, h: u32) -> [u8; 96 * 60] {
    let mut out = [0u8; THUMB_LEN];
    if w == 0 || h == 0 {
        return out;
    }
    let w_usize = w as usize;
    let h_usize = h as usize;
    if bgra.len() < w_usize.saturating_mul(h_usize).saturating_mul(4) {
        return out;
    }
    for ty in 0..THUMB_H {
        let sy = (ty * h_usize) / THUMB_H;
        let row_off = sy * w_usize * 4;
        let out_row = ty * THUMB_W;
        for tx in 0..THUMB_W {
            let sx = (tx * w_usize) / THUMB_W;
            let px = row_off + sx * 4;
            let b = bgra[px] as u32;
            let g = bgra[px + 1] as u32;
            let r = bgra[px + 2] as u32;
            out[out_row + tx] = ((r * 77 + g * 150 + b * 29) >> 8) as u8;
        }
    }
    out
}

/// Mean Absolute Difference between two 96x60 grayscale thumbnails (0.0..=255.0).
pub fn compute_mad_96x60(prev: &[u8; 96 * 60], curr: &[u8; 96 * 60]) -> f32 {
    let mut sum: u64 = 0;
    for i in 0..THUMB_LEN {
        sum += (prev[i] as i32 - curr[i] as i32).unsigned_abs() as u64;
    }
    sum as f32 / THUMB_LEN as f32
}

/// Blacks out everything that lies in none of `rects` `(x, y, w, h)`.
fn keep_only_rects(bgra: &mut [u8], w: i32, h: i32, origin: (i32, i32), rects: &[(i32, i32, i32, i32)]) {
    let stride = w.max(0) as usize * 4;
    if stride == 0 {
        return;
    }
    for (y, row) in bgra.chunks_exact_mut(stride).take(h.max(0) as usize).enumerate() {
        let sy = origin.1 + y as i32;
        let mut spans: Vec<(i32, i32)> = rects
            .iter()
            .filter(|r| sy >= r.1 && sy < r.1 + r.3)
            .map(|r| ((r.0 - origin.0).clamp(0, w), (r.0 + r.2 - origin.0).clamp(0, w)))
            .collect();
        spans.sort_unstable();
        let mut dark_from = 0;
        for (a, b) in spans.into_iter().chain([(w, w)]) {
            if a > dark_from {
                row[dark_from as usize * 4..a as usize * 4].fill(0);
            }
            dark_from = dark_from.max(b);
        }
    }
}

/// Masks pixels outside `rect_ltrb` (`(left, top, right, bottom)` in screen coords) to pure black (`0x000000`).
pub fn mask_outside_rect_bgra(
    bgra: &mut [u8],
    w: u32,
    h: u32,
    screen_x: i32,
    screen_y: i32,
    rect_ltrb: (i32, i32, i32, i32),
) {
    let w_usize = w as usize;
    let h_usize = h as usize;
    if w_usize == 0 || h_usize == 0 || bgra.len() < w_usize * h_usize * 4 {
        return;
    }
    let rx0 = (rect_ltrb.0 - screen_x).clamp(0, w as i32) as usize;
    let ry0 = (rect_ltrb.1 - screen_y).clamp(0, h as i32) as usize;
    let rx1 = (rect_ltrb.2 - screen_x).clamp(0, w as i32) as usize;
    let ry1 = (rect_ltrb.3 - screen_y).clamp(0, h as i32) as usize;

    let stride = w_usize * 4;
    for y in 0..h_usize {
        let row_start = y * stride;
        if y < ry0 || y >= ry1 || rx0 >= rx1 {
            bgra[row_start..row_start + stride].fill(0);
        } else {
            if rx0 > 0 {
                bgra[row_start..row_start + rx0 * 4].fill(0);
            }
            if rx1 < w_usize {
                bgra[row_start + rx1 * 4..row_start + stride].fill(0);
            }
        }
    }
}

/// Tracks an 8x5 tile grid to suppress blinking ads/video/tickers when UIA structure hasn't changed.
#[derive(Debug, Clone)]
pub struct NoisyTileTracker {
    consecutive_flips: [u8; GRID_TILES],
    last_uia_hash: u64,
}

impl Default for NoisyTileTracker {
    fn default() -> Self {
        Self {
            consecutive_flips: [0u8; GRID_TILES],
            last_uia_hash: 0,
        }
    }
}

impl NoisyTileTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluates filtered MAD across non-noisy tiles and updates tile flip counters.
    /// Returns `(filtered_mad, uia_changed)`.
    pub fn evaluate(
        &mut self,
        prev: &[u8; THUMB_LEN],
        curr: &[u8; THUMB_LEN],
        uia_hash: u64,
    ) -> (f32, bool) {
        let uia_changed = uia_hash != self.last_uia_hash;
        if uia_changed {
            self.consecutive_flips = [0u8; GRID_TILES];
            self.last_uia_hash = uia_hash;
        }

        let mut filtered_sum: u64 = 0;
        let mut filtered_count: u64 = 0;

        for tr in 0..GRID_ROWS {
            for tc in 0..GRID_COLS {
                let tile_idx = tr * GRID_COLS + tc;
                let y0 = tr * TILE_H;
                let x0 = tc * TILE_W;
                let mut tile_sum: u64 = 0;
                for y in y0..(y0 + TILE_H) {
                    let row = y * THUMB_W;
                    for x in x0..(x0 + TILE_W) {
                        let idx = row + x;
                        tile_sum += (prev[idx] as i32 - curr[idx] as i32).unsigned_abs() as u64;
                    }
                }
                let tile_pixels = (TILE_W * TILE_H) as u64;
                let tile_mad = tile_sum as f32 / tile_pixels as f32;

                if tile_mad >= NOISY_TILE_THRESHOLD {
                    self.consecutive_flips[tile_idx] =
                        self.consecutive_flips[tile_idx].saturating_add(1);
                } else {
                    self.consecutive_flips[tile_idx] = 0;
                }

                if self.consecutive_flips[tile_idx] < NOISY_TILE_STREAK {
                    filtered_sum += tile_sum;
                    filtered_count += tile_pixels;
                }
            }
        }

        let filtered_mad = if filtered_count == 0 {
            0.0
        } else {
            filtered_sum as f32 / filtered_count as f32
        };
        (filtered_mad, uia_changed)
    }

    pub fn is_tile_suppressed(&self, tile_idx: usize) -> bool {
        self.consecutive_flips
            .get(tile_idx)
            .copied()
            .unwrap_or(0)
            >= NOISY_TILE_STREAK
    }
}

pub(crate) struct GdiDib {
    hdc_mem: HDC,
    hbmp: windows::Win32::Graphics::Gdi::HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

unsafe impl Send for GdiDib {}

impl GdiDib {
    pub(crate) fn dc(&self) -> HDC {
        self.hdc_mem
    }

    /// Top-down BGRA pixels of the last blit. Empty before the first `ensure`.
    pub(crate) fn pixels(&self) -> &[u8] {
        if self.bits.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.bits, self.w as usize * self.h as usize * 4) }
    }

    pub(crate) unsafe fn ensure(&mut self, hdc_screen: HDC, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        if !self.bits.is_null() && self.w == w && self.h == h {
            return true;
        }
        self.release();

        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        if hdc_mem.0.is_null() {
            return false;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default(); 1],
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = match CreateDIBSection(Some(hdc_mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) if !b.0.is_null() && !bits.is_null() => b,
            _ => {
                let _ = DeleteDC(hdc_mem);
                return false;
            }
        };

        let old_obj = SelectObject(hdc_mem, HGDIOBJ(hbmp.0));
        self.hdc_mem = hdc_mem;
        self.hbmp = hbmp;
        self.old_obj = old_obj;
        self.bits = bits as *mut u8;
        self.w = w;
        self.h = h;
        true
    }

    unsafe fn release(&mut self) {
        if !self.hdc_mem.0.is_null() {
            if !self.old_obj.0.is_null() {
                SelectObject(self.hdc_mem, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.hbmp.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.hbmp.0));
                self.hbmp = windows::Win32::Graphics::Gdi::HBITMAP::default();
            }
            let _ = DeleteDC(self.hdc_mem);
            self.hdc_mem = HDC::default();
        }
        self.bits = std::ptr::null_mut();
        self.w = 0;
        self.h = 0;
    }
}

impl Default for GdiDib {
    fn default() -> Self {
        Self {
            hdc_mem: HDC::default(),
            hbmp: windows::Win32::Graphics::Gdi::HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            w: 0,
            h: 0,
        }
    }
}

impl Drop for GdiDib {
    fn drop(&mut self) {
        unsafe {
            self.release();
        }
    }
}

/// Monitor (in physical pixels) that shows the window the user works in. The agent looks at and
/// clicks on this one, so apps on a second screen work too.
pub fn active_monitor_rect() -> (i32, i32, i32, i32) {
    let _px = PhysicalPixels::enter();
    monitor_rect_of(foreground_non_self_hwnd_and_rect().0)
}

fn monitor_rect_of(hwnd: isize) -> (i32, i32, i32, i32) {
    unsafe {
        if hwnd != 0 {
            let mon = MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                let r = mi.rcMonitor;
                if r.right > r.left && r.bottom > r.top {
                    return (r.left, r.top, r.right - r.left, r.bottom - r.top);
                }
            }
        }
        (
            0,
            0,
            GetSystemMetrics(SM_CXSCREEN).max(1),
            GetSystemMetrics(SM_CYSCREEN).max(1),
        )
    }
}

fn foreground_non_self_hwnd_and_rect() -> (isize, Option<(i32, i32, i32, i32)>) {
    unsafe {
        let self_pid = std::process::id();
        let fg = GetForegroundWindow();
        if !fg.0.is_null() && IsWindowVisible(fg).as_bool() && !IsIconic(fg).as_bool() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid != 0 && pid != self_pid {
                let mut wr = RECT::default();
                if GetWindowRect(fg, &mut wr).is_ok() && wr.right > wr.left && wr.bottom > wr.top {
                    return (fg.0 as isize, Some((wr.left, wr.top, wr.right, wr.bottom)));
                }
            }
        }

        // Fallback: first visible non-self top-level window.
        let windows = crate::backend::system::enum_visible_windows();
        for w in windows {
            if w.stem == "selabar" || w.stem == "desknotch" {
                continue;
            }
            let h = HWND(w.hwnd as *mut _);
            let mut wr = RECT::default();
            if GetWindowRect(h, &mut wr).is_ok() && wr.right > wr.left && wr.bottom > wr.top {
                return (w.hwnd, Some((wr.left, wr.top, wr.right, wr.bottom)));
            }
        }
        (0, None)
    }
}

fn encode_bgra_to_jpeg(bgra: &[u8], w: u32, h: u32) -> Option<(Vec<u8>, u32, u32)> {
    encode_bgra_to_jpeg_scaled(bgra, w, h, MAX_JPEG_WIDTH, JPEG_QUALITY)
}

fn encode_bgra_to_jpeg_scaled(
    bgra: &[u8],
    w: u32,
    h: u32,
    max_edge: u32,
    quality: u8,
) -> Option<(Vec<u8>, u32, u32)> {
    let w_usize = w as usize;
    let h_usize = h as usize;
    if w_usize == 0 || h_usize == 0 || bgra.len() < w_usize * h_usize * 4 {
        return None;
    }
    let mut rgb = Vec::with_capacity(w_usize * h_usize * 3);
    for px in bgra[..w_usize * h_usize * 4].as_chunks::<4>().0 {
        rgb.push(px[2]); // R
        rgb.push(px[1]); // G
        rgb.push(px[0]); // B
    }
    let img = RgbImage::from_raw(w, h, rgb)?;
    let longest = w.max(h);
    let final_img = if max_edge > 0 && longest > max_edge {
        let (new_w, new_h) = if w >= h {
            (max_edge, ((h as u64 * max_edge as u64) / w as u64).max(1) as u32)
        } else {
            (((w as u64 * max_edge as u64) / h as u64).max(1) as u32, max_edge)
        };
        image::imageops::resize(&img, new_w, new_h, FilterType::Triangle)
    } else {
        img
    };
    let out_w = final_img.width();
    let out_h = final_img.height();

    let mut jpeg_bytes = Vec::with_capacity(64 * 1024);
    let mut cursor = Cursor::new(&mut jpeg_bytes);
    let mut encoder = JpegEncoder::new_with_quality(&mut cursor, quality);
    encoder.encode_image(&final_img).ok()?;
    Some((jpeg_bytes, out_w, out_h))
}

fn intersect_rect(
    a: (i32, i32, i32, i32),
    b: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (x0, y0) = (a.0.max(b.0), a.1.max(b.1));
    let (x1, y1) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// Captures an exact physical-pixel screen rectangle `(x, y, w, h)` directly as a high-quality JPEG
/// for DeskDive-style scoped ROI visual grounding.
pub fn capture_region_jpeg(
    rect: (i32, i32, i32, i32),
    max_edge: u32,
) -> Option<CapturedScreenFrame> {
    let (rx, ry, rw, rh) = rect;
    if rw <= 0 || rh <= 0 {
        return None;
    }
    let _px = PhysicalPixels::enter();
    let bgra = unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.0.is_null() {
            return None;
        }
        let mut dib = GdiDib::default();
        if !dib.ensure(hdc_screen, rw, rh) {
            let _ = ReleaseDC(None, hdc_screen);
            return None;
        }
        let blt_ok = BitBlt(
            dib.hdc_mem,
            0,
            0,
            rw,
            rh,
            Some(hdc_screen),
            rx,
            ry,
            SRCCOPY | CAPTUREBLT,
        )
        .is_ok();
        let flushed = GdiFlush().as_bool();
        let _ = ReleaseDC(None, hdc_screen);
        if !blt_ok || !flushed {
            return None;
        }
        let byte_len = (rw as usize) * (rh as usize) * 4;
        std::slice::from_raw_parts(dib.bits, byte_len).to_vec()
    };
    let (jpeg_bytes, out_w, out_h) =
        encode_bgra_to_jpeg_scaled(&bgra, rw as u32, rh as u32, max_edge, 85)?;
    Some(CapturedScreenFrame {
        seq: 0,
        captured_at_ms: now_epoch_ms(),
        width: out_w,
        height: out_h,
        screen_x: rx,
        screen_y: ry,
        screen_w: rw,
        screen_h: rh,
        target_hwnd: 0,
        jpeg_bytes,
        diff_score: 100.0,
    })
}

struct GateState {
    prev_thumb: Option<[u8; THUMB_LEN]>,
    tracker: NoisyTileTracker,
    last_accepted_ms: u64,
}

impl Default for GateState {
    fn default() -> Self {
        Self {
            prev_thumb: None,
            tracker: NoisyTileTracker::new(),
            last_accepted_ms: 0,
        }
    }
}

struct ScreenRingInner {
    active_sessions: AtomicUsize,
    private_mode: AtomicBool,
    uia_hash: AtomicU64,
    seq: AtomicU64,
    stop_flag: AtomicBool,
    sleep_lock: Mutex<bool>,
    sleep_cv: Condvar,
    ring: Mutex<VecDeque<CapturedScreenFrame>>,
    gate: Mutex<GateState>,
    dib: Mutex<GdiDib>,
    worker: Mutex<Option<JoinHandle<()>>>,
    changed: Arc<tokio::sync::Notify>,
    closeup: Mutex<Option<CapturedScreenFrame>>,
    /// When the agent last changed the screen. Older frames show the state before that.
    acted_at_ms: AtomicU64,
    /// Area covered by the newest screenshot; `norm_x`/`norm_y` are relative to it.
    view: Mutex<Option<(i32, i32, i32, i32)>>,
    /// Area covered by the newest close-up, for `on_closeup` coordinates.
    closeup_view: Mutex<Option<(i32, i32, i32, i32)>>,
}

impl ScreenRingInner {
    /// One copy of the active monitor, with everything outside the active window blacked out in
    /// private mode.
    fn grab(&self) -> Option<(Vec<u8>, crate::backend::screen_probe::Area, isize)> {
        let _px = PhysicalPixels::enter();
        let private = self.private_mode.load(Ordering::Relaxed);
        let (target_hwnd, target_rect) = foreground_non_self_hwnd_and_rect();
        let (sx, sy, sw, sh) = monitor_rect_of(target_hwnd);

        let mut bgra = unsafe {
            let hdc_screen = GetDC(None);
            if hdc_screen.0.is_null() {
                return None;
            }
            let mut dib = self.dib.lock().unwrap_or_else(|e| e.into_inner());
            if !dib.ensure(hdc_screen, sw, sh) {
                let _ = ReleaseDC(None, hdc_screen);
                return None;
            }
            let blt_ok = BitBlt(
                dib.hdc_mem,
                0,
                0,
                sw,
                sh,
                Some(hdc_screen),
                sx,
                sy,
                SRCCOPY | CAPTUREBLT,
            )
            .is_ok();
            let flushed = GdiFlush().as_bool();
            let _ = ReleaseDC(None, hdc_screen);
            if !blt_ok || !flushed {
                return None;
            }
            dib.pixels().to_vec()
        };

        if private {
            if let Some(rect) = target_rect {
                let desktop = crate::backend::open_windows::Desktop::now();
                let more: Vec<_> = if desktop.front == target_hwnd { desktop.active_rects() } else { Vec::new() };
                if more.len() > 1 {
                    keep_only_rects(&mut bgra, sw, sh, (sx, sy), &more);
                } else {
                    mask_outside_rect_bgra(&mut bgra, sw as u32, sh as u32, sx, sy, rect);
                }
            } else {
                bgra.fill(0);
            }
        }
        *self.view.lock().unwrap_or_else(|e| e.into_inner()) = Some((sx, sy, sw, sh));
        Some((bgra, (sx, sy, sw, sh), target_hwnd))
    }

    fn capture_raw_and_gate(
        &self,
        force_accept: bool,
    ) -> Option<CapturedScreenFrame> {
        let uia_hash = self.uia_hash.load(Ordering::Relaxed);
        let (bgra, (sx, sy, sw, sh), target_hwnd) = self.grab()?;

        let curr_thumb = downsample_96x60_gray(&bgra, sw as u32, sh as u32);
        let now_ms = now_epoch_ms();

        let (accept, diff_score) = {
            let mut gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
            match gate.prev_thumb {
                None => {
                    gate.prev_thumb = Some(curr_thumb);
                    gate.last_accepted_ms = now_ms;
                    gate.tracker.last_uia_hash = uia_hash;
                    (true, 100.0)
                }
                Some(prev) => {
                    let (filtered_mad, uia_changed) =
                        gate.tracker.evaluate(&prev, &curr_thumb, uia_hash);
                    let heartbeat_due =
                        now_ms.saturating_sub(gate.last_accepted_ms) >= HEARTBEAT_MS;
                    let accept =
                        force_accept || filtered_mad >= DIFF_THRESHOLD || uia_changed || heartbeat_due;
                    if accept {
                        gate.prev_thumb = Some(curr_thumb);
                        gate.last_accepted_ms = now_ms;
                    }
                    (accept, filtered_mad)
                }
            }
        };

        if !accept {
            return None;
        }

        let (jpeg_bytes, out_w, out_h) = encode_bgra_to_jpeg(&bgra, sw as u32, sh as u32)?;
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let frame = CapturedScreenFrame {
            seq,
            captured_at_ms: now_epoch_ms(),
            width: out_w,
            height: out_h,
            screen_x: sx,
            screen_y: sy,
            screen_w: sw,
            screen_h: sh,
            target_hwnd,
            jpeg_bytes,
            diff_score,
        };

        {
            let mut ring = self.ring.lock().unwrap_or_else(|e| e.into_inner());
            if ring.len() >= RING_CAPACITY {
                ring.pop_front();
            }
            ring.push_back(frame.clone());
        }
        self.changed.notify_waiters();
        Some(frame)
    }

    fn stop_worker(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        {
            let mut stopped = self.sleep_lock.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
            self.sleep_cv.notify_all();
        }
        let handle = self
            .worker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(h) = handle {
            let _ = h.join();
        }
        // Release DIB memory when fully dormant (0% idle RAM).
        if let Ok(mut dib) = self.dib.lock() {
            unsafe {
                dib.release();
            }
        }
    }
}

pub struct ScreenRingService {
    inner: Arc<ScreenRingInner>,
}

impl Default for ScreenRingService {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenRingService {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(ScreenRingInner {
                active_sessions: AtomicUsize::new(0),
                private_mode: AtomicBool::new(false),
                uia_hash: AtomicU64::new(0),
                seq: AtomicU64::new(0),
                stop_flag: AtomicBool::new(false),
                sleep_lock: Mutex::new(false),
                sleep_cv: Condvar::new(),
                ring: Mutex::new(VecDeque::with_capacity(RING_CAPACITY)),
                gate: Mutex::new(GateState::default()),
                dib: Mutex::new(GdiDib::default()),
                worker: Mutex::new(None),
                changed: Arc::new(tokio::sync::Notify::new()),
                closeup: Mutex::new(None),
                acted_at_ms: AtomicU64::new(0),
                view: Mutex::new(None),
                closeup_view: Mutex::new(None),
            }),
        }
    }

    /// Increments active refcount; if transitioning 0->1 spawns the ~400ms capture worker.
    pub fn start_session(&self, private_window_mode: bool) {
        self.inner
            .private_mode
            .store(private_window_mode, Ordering::Relaxed);
        let prev = self.inner.active_sessions.fetch_add(1, Ordering::SeqCst);
        if prev != 0 {
            return;
        }
        // Ensure any previous worker handle is joined before starting fresh.
        self.inner.stop_worker();
        self.inner.stop_flag.store(false, Ordering::SeqCst);
        {
            let mut stopped = self
                .inner
                .sleep_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *stopped = false;
        }

        let inner = Arc::clone(&self.inner);
        let handle = std::thread::Builder::new()
            .name("selabar-screen-ring".to_string())
            .spawn(move || {
                while !inner.stop_flag.load(Ordering::Relaxed) {
                    let _ = inner.capture_raw_and_gate(false);
                    let guard = inner
                        .sleep_lock
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if *guard {
                        break;
                    }
                    let _ = inner
                        .sleep_cv
                        .wait_timeout(guard, Duration::from_millis(CAPTURE_INTERVAL_MS));
                }
            })
            .ok();

        if let Some(h) = handle {
            *self
                .inner
                .worker
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(h);
        }
    }

    /// Decrements active refcount (saturating); stops worker thread when count reaches 0.
    pub fn stop_session(&self) {
        let mut prev = self.inner.active_sessions.load(Ordering::SeqCst);
        loop {
            if prev == 0 {
                return;
            }
            match self.inner.active_sessions.compare_exchange(
                prev,
                prev - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => {
                    if prev == 1 {
                        self.inner.stop_worker();
                    }
                    return;
                }
                Err(actual) => prev = actual,
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.inner.active_sessions.load(Ordering::Relaxed) > 0
    }

    pub fn set_private_mode(&self, enabled: bool) {
        self.inner.private_mode.store(enabled, Ordering::Relaxed);
    }

    pub fn latest_frame(&self) -> Option<CapturedScreenFrame> {
        self.inner
            .ring
            .lock()
            .ok()
            .and_then(|r| r.back().cloned())
    }

    /// Returns the latest frame if younger than `max_age_ms`, otherwise captures one immediately.
    pub fn capture_now_if_stale(&self, max_age_ms: u64) -> Option<CapturedScreenFrame> {
        let now_ms = now_epoch_ms();
        if let Some(latest) = self.latest_frame() {
            let after_action =
                latest.captured_at_ms >= self.inner.acted_at_ms.load(Ordering::Relaxed);
            if after_action && now_ms.saturating_sub(latest.captured_at_ms) <= max_age_ms {
                return Some(latest);
            }
        }
        self.inner.capture_raw_and_gate(true)
    }

    pub fn changed_notify(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.inner.changed)
    }

    pub fn update_uia_hash(&self, hash: u64) {
        self.inner.uia_hash.store(hash, Ordering::Relaxed);
    }

    /// Leaves a close-up for the next observation the model receives.
    pub fn set_pending_closeup(&self, frame: CapturedScreenFrame) {
        *self.inner.closeup_view.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((frame.screen_x, frame.screen_y, frame.screen_w, frame.screen_h));
        *self.inner.closeup.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
    }

    pub fn take_pending_closeup(&self) -> Option<CapturedScreenFrame> {
        self.inner.closeup.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Call after every click, key or scroll, so no later step reads a frame from before it.
    pub fn note_action(&self) {
        self.inner.acted_at_ms.store(now_epoch_ms(), Ordering::Relaxed);
    }

    pub fn view_rect(&self) -> (i32, i32, i32, i32) {
        self.inner
            .view
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or_else(active_monitor_rect)
    }

    pub fn closeup_rect(&self) -> Option<(i32, i32, i32, i32)> {
        *self.inner.closeup_view.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The raw picture behind [`Self::capture_for_agent`], private mode included.
    pub fn pixels(&self) -> Option<(Vec<u8>, crate::backend::screen_probe::Area, isize)> {
        self.inner.grab()
    }

    /// A screenshot sharp enough to read small labels. Bypasses the ring, which stays small for
    /// the live video stream.
    pub fn capture_for_agent(&self) -> Option<CapturedScreenFrame> {
        let (bgra, (x, y, w, h), target_hwnd) = self.inner.grab()?;
        let (jpeg_bytes, width, height) = encode_bgra_to_jpeg_scaled(
            &bgra,
            w as u32,
            h as u32,
            AGENT_JPEG_WIDTH,
            AGENT_JPEG_QUALITY,
        )?;
        Some(CapturedScreenFrame {
            seq: 0,
            captured_at_ms: now_epoch_ms(),
            width,
            height,
            screen_x: x,
            screen_y: y,
            screen_w: w,
            screen_h: h,
            target_hwnd,
            jpeg_bytes,
            diff_score: 100.0,
        })
    }

    /// Sharp crop of `rect`, blacked out outside the active window while private mode is on.
    pub fn capture_closeup(
        &self,
        rect: (i32, i32, i32, i32),
        max_edge: u32,
    ) -> Option<CapturedScreenFrame> {
        let allowed = if self.inner.private_mode.load(Ordering::Relaxed) {
            let _px = PhysicalPixels::enter();
            let (l, t, r, b) = foreground_non_self_hwnd_and_rect().1?;
            intersect_rect(rect, (l, t, r - l, b - t))?
        } else {
            rect
        };
        capture_region_jpeg(allowed, max_edge)
    }
}

impl Drop for ScreenRingService {
    fn drop(&mut self) {
        self.inner.stop_worker();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_mad_zero_and_known_diff() {
        let a = [100u8; THUMB_LEN];
        assert_eq!(compute_mad_96x60(&a, &a), 0.0);

        let mut b = a;
        b.fill(110);
        let mad = compute_mad_96x60(&a, &b);
        assert!((mad - 10.0).abs() < 1e-4, "expected 10.0, got {mad}");
    }

    #[test]
    fn noisy_tile_suppression_masks_repeated_flips_until_uia_changes() {
        let mut tracker = NoisyTileTracker::new();
        let base = [20u8; THUMB_LEN];
        let mut blinking = base;

        // Modify only top-left tile (0..12, 0..12) by +40.
        for y in 0..TILE_H {
            for x in 0..TILE_W {
                blinking[y * THUMB_W + x] = 60;
            }
        }

        // First 2 flips pass into filtered MAD; 3rd flip triggers suppression.
        let (mad1, uia1) = tracker.evaluate(&base, &blinking, 100);
        assert!(uia1); // hash changed from 0 -> 100
        assert!(mad1 > 0.9);
        assert!(!tracker.is_tile_suppressed(0));

        let (mad2, uia2) = tracker.evaluate(&base, &blinking, 100);
        assert!(!uia2);
        assert!(mad2 > 0.9);
        assert!(!tracker.is_tile_suppressed(0));

        let (mad3, _) = tracker.evaluate(&base, &blinking, 100);
        assert_eq!(mad3, 0.0);
        assert!(tracker.is_tile_suppressed(0));

        // When UIA hash changes, suppression resets and the tile contributes again.
        let (mad4, uia4) = tracker.evaluate(&base, &blinking, 200);
        assert!(uia4);
        assert!(mad4 > 0.9);
        assert!(!tracker.is_tile_suppressed(0));
    }

    #[test]
    fn closeup_in_private_mode_never_leaves_the_active_window() {
        let win = (100, 100, 800, 600);
        assert_eq!(intersect_rect((0, 0, 300, 300), win), Some((100, 100, 200, 200)));
        assert_eq!(intersect_rect((200, 200, 50, 50), win), Some((200, 200, 50, 50)));
        assert_eq!(intersect_rect((1000, 100, 50, 50), win), None);
    }

    #[test]
    fn a_menu_and_its_window_stay_visible_in_private_mode() {
        let mut px = vec![200u8; 10 * 6 * 4];
        keep_only_rects(&mut px, 10, 6, (100, 50), &[(101, 51, 4, 3), (103, 52, 5, 3)]);
        for y in 0..6 {
            for x in 0..10 {
                let kept = ((1..5).contains(&x) && (1..4).contains(&y)) || ((3..8).contains(&x) && (2..5).contains(&y));
                assert_eq!(px[(y * 10 + x) * 4] == 200, kept, "({x},{y})");
            }
        }
    }

    #[test]
    fn mask_outside_rect_bgra_blacks_out_exterior() {
        let w = 4u32;
        let h = 4u32;
        let mut bgra = vec![200u8; (w * h * 4) as usize];
        // Keep only pixel (1,1) and (2,1) inside screen rect (101, 201, 103, 202)
        // with screen origin (100, 200).
        mask_outside_rect_bgra(&mut bgra, w, h, 100, 200, (101, 201, 103, 202));

        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                let inside = (1..3).contains(&x) && y == 1;
                let expected = if inside { 200u8 } else { 0u8 };
                assert_eq!(&bgra[off..off + 4], &[expected; 4], "mismatch at ({x},{y})");
            }
        }
    }
}
