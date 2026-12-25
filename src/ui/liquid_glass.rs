//! Native Liquid Glass optical engine for SelaBar's Glass theme.
//!
//! Optical pipeline ported from MasterKPG/rust-glass (`crates/rust-glass/src/gpu/glass.wgsl`
//! & `material.rs`, dual-licensed MIT OR Apache-2.0), adapted to run directly over live
//! Windows desktop pixels captured behind SelaBar's `WDA_EXCLUDEFROMCAPTURE` layered window
//! with zero extra GPU VRAM usage and zero third-party GPU crate overhead.

use crate::ui::d2d::Rect;
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Padding (in logical DIPs) captured around the glass shell so refraction,
/// chromatic dispersion, and light spill sample real desktop surroundings.
const BACKDROP_PAD_DIP: u32 = 24;

/// Dynamic D2D bitmap slot key used to composite the Liquid Glass shell.
pub const LIQUID_GLASS_SLOT: &str = "liquid_glass_shell";

/// Optical material parameters ported directly from `MasterKPG/rust-glass`.
#[derive(Debug, Clone, Copy)]
pub struct GlassMaterial {
    /// How far the curved bevel bends the backdrop inward (DIPs).
    pub refraction: f32,
    /// Width of the curved bevel measured inward from the outline (DIPs).
    pub depth: f32,
    /// Subtle opposite bend right at the outer outline (DIPs).
    pub outer_refraction: f32,
    /// Width of the outer ring (DIPs).
    pub outer_depth: f32,
    /// Chromatic RGB separation along the curved rim.
    pub dispersion: f32,
    /// Interior backdrop blur radius (DIPs).
    pub blur: f32,
    /// Backdrop tonal compression `(darkest, brightest)` for dark Liquid Glass readability.
    pub dark_range: (f32, f32),
    /// Backdrop color vibrance multiplier (`1.0` = neutral).
    pub saturation: f32,
    /// Specular rim highlight intensity.
    pub rim: f32,
    /// Specular rim width (DIPs).
    pub rim_width: f32,
    /// Ambient non-directional fraction of the specular rim.
    pub rim_base: f32,
    /// Body-tinted dark line just inside the outline.
    pub dark_edge: f32,
    /// Surroundings light spill onto the curved perimeter.
    pub light_spill: f32,
    /// Focused inner glow on the side facing away from the virtual light.
    pub inner_glow: f32,
    /// Soft inner shade on the side facing toward the virtual light.
    pub inner_shadow: f32,
}

impl GlassMaterial {
    /// Compact closed Notch / Dynamic Island glass (based on `rust-glass` `Material::REGULAR`).
    pub const PILL: Self = Self {
        refraction: 16.0,
        depth: 12.0,
        outer_refraction: 3.2,
        outer_depth: 3.8,
        dispersion: 0.16,
        blur: 4.0,
        dark_range: (0.055, 0.44),
        saturation: 1.50,
        rim: 0.84,
        rim_width: 1.25,
        rim_base: 0.36,
        dark_edge: 0.24,
        light_spill: 0.22,
        inner_glow: 0.17,
        inner_shadow: 0.06,
    };

    /// Expanded SelaBar panel glass (based on `rust-glass` `Material::THICK`).
    pub const PANEL: Self = Self {
        refraction: 28.0,
        depth: 22.0,
        outer_refraction: 4.0,
        outer_depth: 4.6,
        dispersion: 0.15,
        blur: 9.2,
        dark_range: (0.055, 0.38),
        saturation: 1.56,
        rim: 0.82,
        rim_width: 1.30,
        rim_base: 0.32,
        dark_edge: 0.22,
        light_spill: 0.26,
        inner_glow: 0.14,
        inner_shadow: 0.06,
    };
}

/// Geometry & state input for rendering a single Liquid Glass frame.
#[derive(Debug, Clone, Copy)]
pub struct GlassRenderSpec {
    pub shell_rect: Rect,
    pub body_inset_x: f32,
    pub bottom_radius: f32,
    pub is_island: bool,
    pub is_open: bool,
    pub win_x: i32,
    pub win_y: i32,
    pub scale: f32,
    pub hover_x: Option<f32>,
    pub hover_y: Option<f32>,
}

/// Reusable 32-bit top-down GDI DIB used to capture desktop pixels with zero per-frame allocs.
struct BackdropDib {
    mem_dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: u32,
    h: u32,
}

impl Default for BackdropDib {
    fn default() -> Self {
        Self {
            mem_dc: HDC::default(),
            bmp: HBITMAP::default(),
            old: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            w: 0,
            h: 0,
        }
    }
}

impl BackdropDib {
    fn ensure(&mut self, w: u32, h: u32) -> bool {
        if w == 0 || h == 0 {
            return false;
        }
        if self.w == w && self.h == h && !self.bits.is_null() {
            return true;
        }
        self.destroy();
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem_dc);
                return false;
            };
            if bmp.is_invalid() || bits.is_null() {
                if !bmp.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(bmp.0));
                }
                let _ = DeleteDC(mem_dc);
                return false;
            }
            let old = SelectObject(mem_dc, HGDIOBJ(bmp.0));
            self.mem_dc = mem_dc;
            self.bmp = bmp;
            self.old = old;
            self.bits = bits as *mut u8;
            self.w = w;
            self.h = h;
            true
        }
    }

    fn destroy(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old);
                    self.old = HGDIOBJ::default();
                }
                if !self.bmp.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(self.bmp.0));
                    self.bmp = HBITMAP::default();
                }
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
        }
        self.bits = std::ptr::null_mut();
        self.w = 0;
        self.h = 0;
    }

    fn bytes(&self) -> &[u8] {
        if self.bits.is_null() || self.w == 0 || self.h == 0 {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.bits, (self.w as usize) * (self.h as usize) * 4) }
    }
}

impl Drop for BackdropDib {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// 5-level blurred mip pyramid (`1x`, `1/2x`, `1/4x`, `1/8x`, `1/16x`) matching `glass.wgsl`.
#[derive(Default)]
struct MipPyramid {
    levels: [MipLevel; 5],
}

#[derive(Default)]
struct MipLevel {
    w: usize,
    h: usize,
    rgb: Vec<[f32; 3]>,
}

impl MipPyramid {
    /// Populates level 0 from a captured physical-pixel BGRA buffer (downsampling to logical 1x
    /// when DPI scale > 1) and builds smooth 2x tent-filtered blur mips up to level 4.
    /// Returns the mean backdrop luminance in `0.0..1.0`.
    #[allow(clippy::too_many_arguments)]
    fn build_from_bgra(
        &mut self,
        src_bgra: &[u8],
        src_w: usize,
        src_h: usize,
        dst_w: usize,
        dst_h: usize,
        valid_top_px: usize,
        valid_bottom_px: usize,
        valid_left_px: usize,
        valid_right_px: usize,
    ) -> f32 {
        let len0 = dst_w * dst_h;
        let lvl0 = &mut self.levels[0];
        lvl0.w = dst_w;
        lvl0.h = dst_h;
        lvl0.rgb.resize(len0, [0.0; 3]);

        let mut luma_sum = 0.0f64;
        let mut luma_cnt = 0u64;
        let inv255 = 1.0f32 / 255.0;
        let sx_scale = src_w as f32 / dst_w.max(1) as f32;
        let sy_scale = src_h as f32 / dst_h.max(1) as f32;
        let min_x = valid_left_px.min(src_w.saturating_sub(1));
        let max_x = valid_right_px.min(src_w.saturating_sub(1)).max(min_x);
        let min_y = valid_top_px.min(src_h.saturating_sub(1));
        let max_y = valid_bottom_px.min(src_h.saturating_sub(1)).max(min_y);

        for y in 0..dst_h {
            let sy = (((y as f32 + 0.5) * sy_scale) as usize).clamp(min_y, max_y);
            let row_off = sy * src_w * 4;
            let dst_off = y * dst_w;
            for x in 0..dst_w {
                let sx = (((x as f32 + 0.5) * sx_scale) as usize).clamp(min_x, max_x);
                let p = row_off + sx * 4;
                let r = src_bgra[p + 2] as f32 * inv255;
                let g = src_bgra[p + 1] as f32 * inv255;
                let b = src_bgra[p] as f32 * inv255;
                lvl0.rgb[dst_off + x] = [r, g, b];
                if (x & 3) == 0 && (y & 3) == 0 {
                    luma_sum += (0.299 * r + 0.587 * g + 0.114 * b) as f64;
                    luma_cnt += 1;
                }
            }
        }

        // Build blurred mip levels 1..=4 with a smooth 4x4 box/tent kernel (13-tap-like quality,
        // prevents any checkerboard/staircase aliasing when blurred up to r = 10+ DIPs).
        for lv in 1..5 {
            let (prev_w, prev_h) = (self.levels[lv - 1].w, self.levels[lv - 1].h);
            let next_w = (prev_w / 2).max(1);
            let next_h = (prev_h / 2).max(1);

            let (left_slice, right_slice) = self.levels.split_at_mut(lv);
            let prev = &left_slice[lv - 1];
            let next = &mut right_slice[0];
            next.w = next_w;
            next.h = next_h;
            next.rgb.resize(next_w * next_h, [0.0; 3]);

            let pw_m1 = prev_w.saturating_sub(1);
            let ph_m1 = prev_h.saturating_sub(1);

            for y in 0..next_h {
                let cy = y * 2;
                let y0 = cy.saturating_sub(1);
                let y1 = cy.min(ph_m1);
                let y2 = (cy + 1).min(ph_m1);
                let y3 = (cy + 2).min(ph_m1);
                let r0 = y0 * prev_w;
                let r1 = y1 * prev_w;
                let r2 = y2 * prev_w;
                let r3 = y3 * prev_w;
                let dst_row = y * next_w;

                for x in 0..next_w {
                    let cx = x * 2;
                    let x0 = cx.saturating_sub(1);
                    let x1 = cx.min(pw_m1);
                    let x2 = (cx + 1).min(pw_m1);
                    let x3 = (cx + 2).min(pw_m1);

                    // 4x4 Gaussian-ish separable weights: [1, 3, 3, 1] x [1, 3, 3, 1] / 64
                    let mut acc = [0.0f32; 3];
                    let rows = [(r0, 1.0f32), (r1, 3.0), (r2, 3.0), (r3, 1.0)];
                    for &(ro, wy) in &rows {
                        let c0 = prev.rgb[ro + x0];
                        let c1 = prev.rgb[ro + x1];
                        let c2 = prev.rgb[ro + x2];
                        let c3 = prev.rgb[ro + x3];
                        acc[0] += wy * (c0[0] + 3.0 * (c1[0] + c2[0]) + c3[0]);
                        acc[1] += wy * (c0[1] + 3.0 * (c1[1] + c2[1]) + c3[1]);
                        acc[2] += wy * (c0[2] + 3.0 * (c1[2] + c2[2]) + c3[2]);
                    }
                    let inv = 1.0 / 64.0;
                    next.rgb[dst_row + x] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
                }
            }
        }

        if luma_cnt > 0 {
            (luma_sum / luma_cnt as f64) as f32
        } else {
            0.25
        }
    }

    #[inline(always)]
    fn sample_level(&self, lv: usize, px: f32, py: f32) -> [f32; 3] {
        let lvl = &self.levels[lv];
        if lvl.w == 0 || lvl.h == 0 {
            return [0.08, 0.09, 0.12];
        }
        let scale = (1u32 << lv) as f32;
        let fx = (px / scale - 0.5).clamp(0.0, (lvl.w - 1) as f32);
        let fy = (py / scale - 0.5).clamp(0.0, (lvl.h - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(lvl.w - 1);
        let y1 = (y0 + 1).min(lvl.h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let itx = 1.0 - tx;
        let ity = 1.0 - ty;

        let r0 = y0 * lvl.w;
        let r1 = y1 * lvl.w;
        let c00 = lvl.rgb[r0 + x0];
        let c10 = lvl.rgb[r0 + x1];
        let c01 = lvl.rgb[r1 + x0];
        let c11 = lvl.rgb[r1 + x1];

        let w00 = itx * ity;
        let w10 = tx * ity;
        let w01 = itx * ty;
        let w11 = tx * ty;
        [
            c00[0] * w00 + c10[0] * w10 + c01[0] * w01 + c11[0] * w11,
            c00[1] * w00 + c10[1] * w10 + c01[1] * w01 + c11[1] * w11,
            c00[2] * w00 + c10[2] * w10 + c01[2] * w01 + c11[2] * w11,
        ]
    }

    /// Trilinear backdrop lookup matching `glass.wgsl::sample_bg`.
    #[inline(always)]
    fn sample_bg(&self, px: f32, py: f32, r: f32) -> [f32; 3] {
        let w0 = self.levels[0].w as f32;
        let h0 = self.levels[0].h as f32;
        let qx = px.clamp(0.5, (w0 - 0.5).max(0.5));
        let qy = py.clamp(0.5, (h0 - 0.5).max(0.5));
        if r < 0.35 {
            return self.sample_level(0, qx, qy);
        }
        let lod = (1.0 + r * 0.75).log2().clamp(0.0, 4.0);
        let l0 = lod.floor() as usize;
        let frac = lod - l0 as f32;
        let a = self.sample_level(l0, qx, qy);
        if frac < 0.02 || l0 >= 4 {
            return a;
        }
        let b = self.sample_level(l0 + 1, qx, qy);
        lerp3(a, b, frac)
    }

    /// Single-level soft lookup matching `glass.wgsl::sample_wide`.
    #[inline(always)]
    fn sample_wide(&self, px: f32, py: f32, r: f32) -> [f32; 3] {
        let w0 = self.levels[0].w as f32;
        let h0 = self.levels[0].h as f32;
        let qx = px.clamp(0.5, (w0 - 0.5).max(0.5));
        let qy = py.clamp(0.5, (h0 - 0.5).max(0.5));
        let lod = (1.0 + r * 0.75).log2().round().clamp(0.0, 4.0) as usize;
        self.sample_level(lod, qx, qy)
    }

    fn clear(&mut self) {
        for lvl in &mut self.levels {
            lvl.w = 0;
            lvl.h = 0;
            lvl.rgb.clear();
            lvl.rgb.shrink_to_fit();
        }
    }
}

/// Stateful Liquid Glass renderer owned by `NotchApp`.
#[derive(Default)]
pub struct LiquidGlassEngine {
    dib: BackdropDib,
    pyramid: MipPyramid,
    output_bgra: Vec<u8>,
    out_w: u32,
    out_h: u32,
    generation: u64,
    last_capture_ms: u64,
    last_spec_key: (i32, i32, u32, u32, bool, bool),
    first_glass_ms: Option<u64>,
    has_valid_frame: bool,
}

impl LiquidGlassEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Releases capture buffers when switching away from Glass mode.
    pub fn release(&mut self) {
        if self.has_valid_frame || !self.output_bgra.is_empty() {
            self.dib.destroy();
            self.pyramid.clear();
            self.output_bgra.clear();
            self.output_bgra.shrink_to_fit();
            self.out_w = 0;
            self.out_h = 0;
            self.first_glass_ms = None;
            self.has_valid_frame = false;
        }
    }

    /// Marks the current buffer dirty for re-upload after D2D idle cache trimming.
    pub fn invalidate_upload(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// Returns true if an idle closed Glass pill should refresh its live desktop backdrop.
    pub fn needs_idle_refresh(&self, now_ms: u64) -> bool {
        !self.has_valid_frame || now_ms.saturating_sub(self.last_capture_ms) >= 480
    }

    /// Updates the Liquid Glass texture (throttled for low CPU usage) and returns
    /// `(w, h, generation, premul_bgra_slice)` ready for `D2dEngine::update_dynamic_bgra`.
    pub fn update(
        &mut self,
        spec: GlassRenderSpec,
        now_ms: u64,
        is_animating: bool,
    ) -> Option<(u32, u32, u64, &[u8])> {
        let out_w = spec.shell_rect.w.ceil().clamp(24.0, 1100.0) as u32;
        let out_h = spec.shell_rect.h.ceil().clamp(16.0, 720.0) as u32;
        let sx_key = (spec.win_x + (spec.shell_rect.x * spec.scale).round() as i32) / 2;
        let sy_key = (spec.win_y + (spec.shell_rect.y * spec.scale).round() as i32) / 2;
        let spec_key = (sx_key, sy_key, out_w, out_h, spec.is_island, spec.is_open);

        // Allow one fast re-capture ~55ms after enabling Glass so WDA_EXCLUDEFROMCAPTURE
        // has definitely taken effect in DWM on the first toggle from Obsidian -> Glass.
        let first_ms = *self.first_glass_ms.get_or_insert(now_ms);
        let warmup_due = now_ms.saturating_sub(first_ms) >= 55 && self.last_capture_ms <= first_ms + 25;

        let min_interval_ms = if spec_key != self.last_spec_key || warmup_due {
            0
        } else if spec.is_open || is_animating || spec.hover_x.is_some() {
            70
        } else {
            360
        };

        let should_render = !self.has_valid_frame
            || self.out_w != out_w
            || self.out_h != out_h
            || now_ms.saturating_sub(self.last_capture_ms) >= min_interval_ms;

        if should_render {
            if self.capture_and_shade(spec, out_w, out_h) {
                self.out_w = out_w;
                self.out_h = out_h;
                self.last_capture_ms = now_ms;
                self.last_spec_key = spec_key;
                self.generation = self.generation.wrapping_add(1);
                self.has_valid_frame = true;
            } else if !self.has_valid_frame {
                return None;
            }
        }

        if self.has_valid_frame && self.output_bgra.len() >= (self.out_w * self.out_h * 4) as usize
        {
            Some((self.out_w, self.out_h, self.generation, &self.output_bgra))
        } else {
            None
        }
    }

    fn capture_and_shade(&mut self, spec: GlassRenderSpec, out_w: u32, out_h: u32) -> bool {
        let pad = BACKDROP_PAD_DIP;
        let cap_log_w = out_w + pad * 2;
        let cap_log_h = out_h + pad * 2;
        let scale = spec.scale.clamp(0.5, 4.0);

        let phys_x = spec.win_x + ((spec.shell_rect.x - pad as f32) * scale).round() as i32;
        let phys_y = spec.win_y + ((spec.shell_rect.y - pad as f32) * scale).round() as i32;
        let phys_w = ((cap_log_w as f32) * scale).round().clamp(1.0, 2600.0) as u32;
        let phys_h = ((cap_log_h as f32) * scale).round().clamp(1.0, 1800.0) as u32;

        if !self.dib.ensure(phys_w, phys_h) {
            return false;
        }

        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };

        let ok = unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                false
            } else {
                let res = BitBlt(
                    self.dib.mem_dc,
                    0,
                    0,
                    phys_w as i32,
                    phys_h as i32,
                    Some(screen_dc),
                    phys_x,
                    phys_y,
                    SRCCOPY,
                )
                .is_ok();
                let _ = ReleaseDC(None, screen_dc);
                res
            }
        };
        if !ok {
            return false;
        }

        // Clamp out-of-virtual-screen margin pixels (especially above y=0 for top-docked Notch)
        // so light_spill and outer refraction never bleed solid black from outside the monitor.
        let valid_left = (vx - phys_x).max(0) as usize;
        let valid_top = (vy - phys_y).max(0) as usize;
        let valid_right = ((vx + vw - 1) - phys_x)
            .clamp(0, phys_w.saturating_sub(1) as i32) as usize;
        let valid_bottom = ((vy + vh - 1) - phys_y)
            .clamp(0, phys_h.saturating_sub(1) as i32) as usize;

        let avg_luma = self.pyramid.build_from_bgra(
            self.dib.bytes(),
            phys_w as usize,
            phys_h as usize,
            cap_log_w as usize,
            cap_log_h as usize,
            valid_top,
            valid_bottom,
            valid_left,
            valid_right,
        );

        let mat = if spec.is_open {
            GlassMaterial::PANEL
        } else {
            GlassMaterial::PILL
        };

        shade_glass_surface(
            &self.pyramid,
            out_w as usize,
            out_h as usize,
            pad as f32,
            spec.body_inset_x,
            spec.bottom_radius,
            spec.is_island,
            avg_luma,
            mat,
            spec.hover_x.map(|x| x - spec.shell_rect.x),
            spec.hover_y.map(|y| y - spec.shell_rect.y),
            &mut self.output_bgra,
        );
        true
    }
}

/// Pure optical Liquid Glass shading pass (`rust-glass` `glass.wgsl` ported to CPU).
/// Writes premultiplied BGRA pixels (`out_w * out_h * 4`) into `out_bgra`.
#[allow(clippy::too_many_arguments)]
fn shade_glass_surface(
    pyramid: &MipPyramid,
    out_w: usize,
    out_h: usize,
    pad: f32,
    body_inset_x: f32,
    bottom_radius: f32,
    is_island: bool,
    avg_luma: f32,
    mat: GlassMaterial,
    hover_local_x: Option<f32>,
    hover_local_y: Option<f32>,
    out_bgra: &mut Vec<u8>,
) {
    out_bgra.resize(out_w * out_h * 4, 0);

    let body_w = (out_w as f32 - body_inset_x * 2.0).max(16.0);
    let body_h = out_h as f32;

    // For top-docked Notch mode, extend the virtual SDF above the top monitor bezel by 28 DIPs
    // so the top edge reads as seamless flush glass while the sides and bottom corners curve.
    let top_ext = if is_island { 0.0 } else { 28.0 };
    let half_x = body_w * 0.5;
    let half_y = (body_h + top_ext) * 0.5;
    let center_x = body_inset_x + half_x;
    let center_y = half_y - top_ext;
    let half_min = half_x.min(body_h * 0.5).max(1.0);

    // Continuous Apple squircle corners matching `rust-glass` `Corner::Radius` / `Corner::Capsule`.
    let (rx, ry, power) = resolve_corner(body_w, body_h, bottom_radius, is_island);

    // Virtual top-left light vector (normalized, matching `rust-glass` default light angle ~-52 deg).
    let light_x = -0.58f32;
    let light_y = -0.8146f32;

    // Adaptive dark-glass luminance range:
    // - Bright white pages behind SelaBar -> keep interior controlled so white UI text stays crisp.
    // - Dark wallpapers -> lift subtle translucency so refraction & glass sheen stay rich.
    let bright_k = smoothstep(0.45, 0.85, avg_luma);
    let face_lo = lerp(mat.dark_range.0 + 0.015, mat.dark_range.0 * 0.65, bright_k);
    let face_hi = lerp(mat.dark_range.1 + 0.07, mat.dark_range.1 - 0.06, bright_k);
    let body_band = (half_min * 0.95).clamp(1.0, 34.0);
    let rw = mat.rim_width.max(0.85);
    let edge_zone = mat.depth.max(body_band).max(14.0);
    let veil = lerp(0.08, 0.18, bright_k);

    let (has_glow, gx, gy, g_rad) = match (hover_local_x, hover_local_y) {
        (Some(hx), Some(hy)) if hx >= -12.0 && hx <= out_w as f32 + 12.0 && hy >= -12.0 && hy <= out_h as f32 + 12.0 => {
            (true, hx, hy, (body_w.min(body_h) * 0.55).clamp(44.0, 120.0))
        }
        _ => (false, 0.0, 0.0, 60.0),
    };

    let origin_x = pad + center_x;
    let origin_y = pad + body_h * 0.5;

    for y in 0..out_h {
        let py_local = y as f32 + 0.5;
        let py_bg = py_local + pad;
        let rel_y = py_local - center_y;
        let row_off = y * out_w * 4;

        for x in 0..out_w {
            let px_local = x as f32 + 0.5;
            let px_bg = px_local + pad;
            let rel_x = px_local - center_x;

            let (d, nx, ny) = sd_squircle(rel_x, rel_y, half_x, half_y, rx, ry, power);
            let depth = (-d).max(0.0);

            let mut c: [f32; 3];
            let mut rim_profile = 0.0f32;

            if depth >= edge_zone {
                // Fast flat interior path (~75-85% of pixels in expanded panels):
                // skip refraction, chromatic dispersion, dark edge, and specular rim math.
                c = pyramid.sample_bg(px_bg, py_bg, mat.blur);
                c = vibrance(c, mat.saturation);
                c = [
                    face_lo + c[0] * (face_hi - face_lo),
                    face_lo + c[1] * (face_hi - face_lo),
                    face_lo + c[2] * (face_hi - face_lo),
                ];
                c = lerp3(c, [0.055, 0.062, 0.082], veil);
            } else {
                let facing = nx * light_x + ny * light_y;
                let near = facing.max(0.0);
                let far = (-facing).max(0.0);

                // Edge-aware blur: curved glass rim stays clearer than its frosted body.
                let blur = mat.blur * lerp(0.42, 1.0, smoothstep(0.0, mat.depth.max(1.0), depth));

                if depth < mat.depth {
                    // Dispersion flips on the far side where rays exit the glass body.
                    let even = lerp(1.0, -0.55, smoothstep(0.0, 0.5, far));
                    let disp = mat.dispersion * even;
                    let shift = lens_shift(mat, depth);
                    let spread = (shift * disp).abs();

                    if spread > 0.30 {
                        let s_r = shift * (1.0 + disp);
                        let s_b = shift * (1.0 - disp);
                        let r = pyramid.sample_bg(px_bg + nx * s_r, py_bg + ny * s_r, blur)[0];
                        let g = pyramid.sample_bg(px_bg + nx * shift, py_bg + ny * shift, blur)[1];
                        let b = pyramid.sample_bg(px_bg + nx * s_b, py_bg + ny * s_b, blur)[2];
                        c = [r, g, b];
                    } else {
                        c = pyramid.sample_bg(px_bg + nx * shift, py_bg + ny * shift, blur);
                    }

                    // Surroundings light spill onto the curved rim (`glass.wgsl:343-349`).
                    if mat.light_spill > 0.0 {
                        let spill = mat.light_spill
                            * 0.55
                            * (-depth / (mat.depth * 0.8).max(1.0)).exp();
                        if spill > 0.008 {
                            let qx = px_bg + nx * (mat.depth * 0.8 + 6.0);
                            let qy = py_bg + ny * (mat.depth * 0.8 + 6.0);
                            let env = vibrance(pyramid.sample_wide(qx, qy, 14.0), 1.5);
                            c = lerp3(c, env, spill);
                        }
                    }
                } else {
                    c = pyramid.sample_bg(px_bg, py_bg, blur);
                }

                // Vibrance + dark-glass tonal range remap + adaptive smoked tint (`glass.wgsl:352-363`).
                c = vibrance(c, mat.saturation);
                c = [
                    face_lo + c[0] * (face_hi - face_lo),
                    face_lo + c[1] * (face_hi - face_lo),
                    face_lo + c[2] * (face_hi - face_lo),
                ];
                c = lerp3(c, [0.055, 0.062, 0.082], veil);

                // Directional inner shadow (near light) & focused inner glow (far side).
                if depth < body_band {
                    let e = 1.0 - smoothstep(0.0, body_band, depth);
                    let e2 = e * e;
                    let shade_mul = 1.0 - mat.inner_shadow * e2 * near;
                    c = [c[0] * shade_mul, c[1] * shade_mul, c[2] * shade_mul];
                    c = lerp3(c, [1.0, 1.0, 1.0], mat.inner_glow * e2 * far);
                }

                // Thin body-tinted dark edge just inside the outline (`glass.wgsl:376-383`).
                if depth < 14.0 {
                    let edge = gauss((depth - 0.18).max(0.0) / 0.72);
                    if edge > 0.01 && mat.dark_edge > 0.0 {
                        let qx = lerp(px_bg - nx * half_min, origin_x, 0.8);
                        let qy = lerp(py_bg - ny * half_min, origin_y, 0.8);
                        let body_c =
                            vibrance(pyramid.sample_wide(qx, qy, (half_min * 0.85).max(6.0)), 6.0);
                        let k = mat.dark_edge * edge * (1.0 - 0.92 * smoothstep(0.1, 0.8, far));
                        c = lerp3(c, [body_c[0] * 0.45, body_c[1] * 0.45, body_c[2] * 0.45], k);
                    }

                    // Gaussian + exponential specular rim + directional halo (`glass.wgsl:393-402`).
                    let line = gauss((depth - rw * 0.55) / (rw * 0.68));
                    let soft = (-depth / (rw * 3.2)).exp();
                    rim_profile = 0.58 * line + 0.42 * soft * 0.52;
                    let halo = (-depth / 2.2).exp()
                        * (mat.inner_glow * 2.3).min(0.55)
                        * smoothstep(0.0, 0.5, far);
                    let dir = (1.0 - 0.9 * mat.dark_edge) * near.powf(1.6) + far.powf(1.2);
                    let key = mat.rim_base + (1.0 - mat.rim_base) * dir.min(1.0);
                    let vc = vibrance(c, 1.4);
                    let tinted_rim = [
                        (vc[0] * 1.5 + 0.18).min(1.0),
                        (vc[1] * 1.5 + 0.18).min(1.0),
                        (vc[2] * 1.5 + 0.18).min(1.0),
                    ];
                    let rim_rgb = lerp3([1.0, 1.0, 1.0], tinted_rim, 0.25);
                    let rim_a = (mat.rim * (key * rim_profile + dir * halo)).clamp(0.0, 0.95);
                    c = lerp3(c, rim_rgb, rim_a);
                }
            }

            // Subtle specular touch/hover light following the cursor (`glass.wgsl:408-412`).
            if has_glow {
                let dx = (px_local - gx) / g_rad;
                let dy = (py_local - gy) / g_rad;
                let dist2 = dx * dx + dy * dy;
                if dist2 < 2.2 {
                    let w = 0.16 * (-dist2 * 1.65).exp();
                    let lift = (w * 0.34 + w * rim_profile * 0.85).clamp(0.0, 0.38);
                    c = lerp3(c, [1.0, 1.0, 1.0], lift);
                }
            }

            let o = row_off + x * 4;
            out_bgra[o] = (c[2].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            out_bgra[o + 1] = (c[1].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            out_bgra[o + 2] = (c[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            out_bgra[o + 3] = 255;
        }
    }
}

/// Resolves continuous superellipse corner radii & exponent (`rust-glass` `Corner::resolve`).
#[inline]
pub fn resolve_corner(w: f32, h: f32, radius: f32, is_island: bool) -> (f32, f32, f32) {
    let half = w.min(h) * 0.5;
    if is_island && radius >= half * 0.92 {
        let mut r = half * 1.16;
        let rx = r.min(w * 0.5);
        r = r.min(h * 0.5);
        let ratio = w.max(h) / w.min(h).max(0.1);
        let k = ((ratio - 1.0).clamp(0.0, 0.3)) / 0.3;
        return (lerp(half, rx, k).max(0.01), lerp(half, r, k).max(0.01), lerp(2.0, 2.18, k));
    }
    let r = radius.clamp(1.0, half.max(1.0));
    let want = r * 1.35;
    let room = (half - r).max(0.0) / (want - r).max(0.01);
    let k = room.clamp(0.0, 1.0);
    let eff = lerp(r.min(half), want, k).max(0.01);
    (eff, eff, lerp(2.0, 2.83, k))
}

/// Signed distance and unit outward normal of a continuous superellipse rounded rectangle
/// (`rust-glass` `common.wgsl::sd_squircle`).
#[inline(always)]
pub fn sd_squircle(
    px: f32,
    py: f32,
    half_x: f32,
    half_y: f32,
    rx_in: f32,
    ry_in: f32,
    n: f32,
) -> (f32, f32, f32) {
    let rx = rx_in.min(half_x).max(0.001);
    let ry = ry_in.min(half_y).max(0.001);
    let sx = if px >= 0.0 { 1.0 } else { -1.0 };
    let sy = if py >= 0.0 { 1.0 } else { -1.0 };
    let qx = px.abs() - (half_x - rx);
    let qy = py.abs() - (half_y - ry);
    if qx > 0.0 && qy > 0.0 {
        let ux = qx / rx;
        let uy = qy / ry;
        let l = (ux.powf(n) + uy.powf(n)).powf(1.0 / n);
        let k = l.powf(1.0 - n);
        let gx = ux.powf(n - 1.0) * k / rx;
        let gy = uy.powf(n - 1.0) * k / ry;
        let gl = (gx * gx + gy * gy).sqrt().max(1e-5);
        return ((l - 1.0) / gl, sx * gx / gl, sy * gy / gl);
    }
    let ex = qx - rx;
    let ey = qy - ry;
    if ex > ey {
        (ex, sx, 0.0)
    } else {
        (ey, 0.0, sy)
    }
}

/// Quarter-circle bevel profile (`glass.wgsl::bevel`): 1 at rim, falling steeply to 0 at bevel end.
#[inline(always)]
pub fn bevel(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - (1.0 - u * u).max(0.0).sqrt()
}

/// Optical displacement along the outward normal (`glass.wgsl::lens`).
#[inline(always)]
fn lens_shift(mat: GlassMaterial, depth: f32) -> f32 {
    mat.outer_refraction * bevel(depth / mat.outer_depth.max(0.5))
        - mat.refraction * bevel(depth / mat.depth.max(0.5))
}

#[inline(always)]
fn gauss(x: f32) -> f32 {
    (-x * x).exp()
}

#[inline(always)]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline(always)]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline(always)]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline(always)]
pub fn vibrance(c: [f32; 3], s: f32) -> [f32; 3] {
    let lum = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    [
        (lum + (c[0] - lum) * s).max(0.0),
        (lum + (c[1] - lum) * s).max(0.0),
        (lum + (c[2] - lum) * s).max(0.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bevel_profile_matches_quarter_circle_endpoints() {
        assert!((bevel(0.0) - 1.0).abs() < 1e-5);
        assert!(bevel(1.0).abs() < 1e-5);
        assert!(bevel(0.5) > 0.0 && bevel(0.5) < 0.25);
    }

    #[test]
    fn sd_squircle_negative_inside_and_positive_outside() {
        let (d_in, _, _) = sd_squircle(0.0, 0.0, 50.0, 20.0, 10.0, 10.0, 2.83);
        let (d_out, nx, ny) = sd_squircle(60.0, 0.0, 50.0, 20.0, 10.0, 10.0, 2.83);
        assert!(d_in < -19.0);
        assert!((d_out - 10.0).abs() < 1e-3);
        assert!((nx - 1.0).abs() < 1e-4 && ny.abs() < 1e-4);
    }

    #[test]
    fn liquid_glass_pipeline_produces_specular_rim_and_readable_dark_interior() {
        let out_w = 120usize;
        let out_h = 44usize;
        let pad = BACKDROP_PAD_DIP as usize;
        let cap_w = out_w + pad * 2;
        let cap_h = out_h + pad * 2;

        // Bright striped colorful desktop wallpaper behind the glass
        let mut src = vec![0u8; cap_w * cap_h * 4];
        for y in 0..cap_h {
            for x in 0..cap_w {
                let idx = (y * cap_w + x) * 4;
                let stripe = ((x / 12) % 2) == 0;
                src[idx] = if stripe { 245 } else { 220 }; // B
                src[idx + 1] = if stripe { 235 } else { 140 }; // G
                src[idx + 2] = if stripe { 255 } else { 90 }; // R
                src[idx + 3] = 255;
            }
        }

        let mut pyr = MipPyramid::default();
        let avg_luma = pyr.build_from_bgra(
            &src,
            cap_w,
            cap_h,
            cap_w,
            cap_h,
            0,
            cap_h - 1,
            0,
            cap_w - 1,
        );
        assert!(avg_luma > 0.6);

        let mut out = Vec::new();
        shade_glass_surface(
            &pyr,
            out_w,
            out_h,
            pad as f32,
            0.0,
            22.0,
            true,
            avg_luma,
            GlassMaterial::PILL,
            None,
            None,
            &mut out,
        );
        assert_eq!(out.len(), out_w * out_h * 4);

        // Interior stays controlled for crisp white text contrast even over bright wallpaper
        let mid_idx = ((out_h / 2) * out_w + (out_w / 2)) * 4;
        let mid_luma = (0.299 * out[mid_idx + 2] as f32
            + 0.587 * out[mid_idx + 1] as f32
            + 0.114 * out[mid_idx] as f32)
            / 255.0;
        assert!(
            mid_luma < 0.45 && mid_luma > 0.05,
            "expected readable dark glass interior, got luma={mid_luma}"
        );

        // Top edge pixel (depth = 0.5 DIPs) catches specular rim highlight brighter than body
        let rim_idx = (out_w / 2) * 4;
        let rim_luma = (0.299 * out[rim_idx + 2] as f32
            + 0.587 * out[rim_idx + 1] as f32
            + 0.114 * out[rim_idx] as f32)
            / 255.0;
        assert!(
            rim_luma > mid_luma + 0.12,
            "expected specular Liquid Glass rim brighter than body: rim={rim_luma}, body={mid_luma}"
        );
    }
}
