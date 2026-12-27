//! Ultra-low-RAM 32-bit DIBSection canvas with SDF anti-aliased primitives,
//! smooth performance graphs, and native Windows 11 ClearType / Segoe Fluent Icons text.

use crate::theme::Color;
use crate::win_util::to_wide;
use std::collections::HashMap;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GdiFlush, GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor, BI_RGB, BITMAPINFO,
    BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD,
    HBITMAP, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, SRCCOPY, TRANSPARENT,
};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub const fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn inset(self, pad: i32) -> Self {
        Self {
            x: self.x + pad,
            y: self.y + pad,
            w: (self.w - pad * 2).max(0),
            h: (self.h - pad * 2).max(0),
        }
    }

    pub fn intersect(self, other: Rect) -> Rect {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FontKind {
    UiRegular,
    UiSemibold,
    DisplaySemibold,
    FluentIcon,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

pub struct Canvas {
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u32,
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    clip: Rect,
    fonts: HashMap<(FontKind, i32), HFONT>,
    gdi_dirty: bool,
}

impl Canvas {
    pub fn new(dpi: u32) -> Self {
        let mem_dc = unsafe { CreateCompatibleDC(null_mut()) };
        unsafe {
            SetBkMode(mem_dc, TRANSPARENT as i32);
        }
        Self {
            mem_dc,
            bitmap: null_mut(),
            old_bitmap: null_mut(),
            bits: null_mut(),
            width: 0,
            height: 0,
            dpi: dpi.max(96),
            clip: Rect::new(0, 0, 0, 0),
            fonts: HashMap::new(),
            gdi_dirty: false,
        }
    }

    pub fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    /// Converts logical dp (96 DPI units) to physical pixels.
    #[inline]
    pub fn dp(&self, v: f32) -> i32 {
        (v * self.scale()).round() as i32
    }

    #[inline]
    pub fn dpf(&self, v: f32) -> f32 {
        v * self.scale()
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        let clamped = dpi.max(96);
        if self.dpi != clamped {
            self.dpi = clamped;
            self.clear_fonts();
        }
    }

    /// Ensures the single DIBSection matches `(w, h)`. Never allocates extra shadow copies.
    pub fn ensure_size(&mut self, w: i32, h: i32) {
        let w = w.max(1);
        let h = h.max(1);
        if self.width == w && self.height == h && !self.bitmap.is_null() {
            self.clip = Rect::new(0, 0, w, h);
            return;
        }
        self.free_surface();
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [std::mem::zeroed()],
            };
            let mut ptr: *mut std::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(self.mem_dc, &bmi, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
            if !bmp.is_null() && !ptr.is_null() {
                self.old_bitmap = SelectObject(self.mem_dc, bmp as HGDIOBJ);
                self.bitmap = bmp;
                self.bits = ptr as *mut u32;
                self.width = w;
                self.height = h;
                self.clip = Rect::new(0, 0, w, h);
                self.gdi_dirty = false;
            }
        }
    }

    /// Releases the DIB surface immediately (e.g. when minimized to tray -> saves several MB!).
    pub fn free_surface(&mut self) {
        unsafe {
            if !self.bitmap.is_null() {
                if !self.old_bitmap.is_null() {
                    SelectObject(self.mem_dc, self.old_bitmap);
                    self.old_bitmap = null_mut();
                }
                DeleteObject(self.bitmap as HGDIOBJ);
                self.bitmap = null_mut();
                self.bits = null_mut();
                self.width = 0;
                self.height = 0;
                self.clip = Rect::new(0, 0, 0, 0);
            }
        }
    }

    fn clear_fonts(&mut self) {
        unsafe {
            for (_, hf) in self.fonts.drain() {
                if !hf.is_null() {
                    DeleteObject(hf as HGDIOBJ);
                }
            }
        }
    }

    pub fn set_clip(&mut self, r: Rect) -> Rect {
        let prev = self.clip;
        let bounds = Rect::new(0, 0, self.width, self.height);
        self.clip = r.intersect(bounds);
        prev
    }

    pub fn restore_clip(&mut self, prev: Rect) {
        self.clip = prev;
    }

    #[inline]
    fn ensure_cpu_write(&mut self) {
        if self.gdi_dirty {
            unsafe {
                GdiFlush();
            }
            self.gdi_dirty = false;
        }
    }

    #[inline]
    fn pixels_mut(&mut self) -> &mut [u32] {
        self.ensure_cpu_write();
        if self.bits.is_null() || self.width <= 0 || self.height <= 0 {
            &mut []
        } else {
            unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize) }
        }
    }

    /// Clears the entire canvas to an opaque color.
    pub fn clear(&mut self, color: Color) {
        let val = color.0 | 0xFF00_0000;
        let px = self.pixels_mut();
        px.fill(val);
    }

    #[inline]
    fn blend_pixel(dst: u32, src_r: u32, src_g: u32, src_b: u32, alpha: u32) -> u32 {
        if alpha == 0 {
            return dst;
        }
        if alpha >= 255 {
            return 0xFF00_0000 | (src_r << 16) | (src_g << 8) | src_b;
        }
        let inv = 255 - alpha;
        let dr = (dst >> 16) & 0xFF;
        let dg = (dst >> 8) & 0xFF;
        let db = dst & 0xFF;
        let r = (src_r * alpha + dr * inv + 127) / 255;
        let g = (src_g * alpha + dg * inv + 127) / 255;
        let b = (src_b * alpha + db * inv + 127) / 255;
        0xFF00_0000 | (r << 16) | (g << 8) | b
    }

    pub fn fill_rect(&mut self, r: Rect, color: Color) {
        let cr = r.intersect(self.clip);
        if cr.w <= 0 || cr.h <= 0 || color.a() == 0 {
            return;
        }
        let w = self.width as usize;
        let a = color.a() as u32;
        let sr = color.r() as u32;
        let sg = color.g() as u32;
        let sb = color.b() as u32;
        let solid = 0xFF00_0000 | (sr << 16) | (sg << 8) | sb;
        let px = self.pixels_mut();
        if px.is_empty() {
            return;
        }
        for y in cr.y..cr.bottom() {
            let row = (y as usize) * w;
            let x0 = cr.x as usize;
            let x1 = cr.right() as usize;
            if a == 255 {
                px[row + x0..row + x1].fill(solid);
            } else {
                for p in &mut px[row + x0..row + x1] {
                    *p = Self::blend_pixel(*p, sr, sg, sb, a);
                }
            }
        }
    }

    pub fn stroke_rect(&mut self, r: Rect, color: Color) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        self.fill_rect(Rect::new(r.x, r.y, r.w, 1), color);
        self.fill_rect(Rect::new(r.x, r.bottom() - 1, r.w, 1), color);
        self.fill_rect(Rect::new(r.x, r.y, 1, r.h), color);
        self.fill_rect(Rect::new(r.right() - 1, r.y, 1, r.h), color);
    }

    /// SDF anti-aliased filled rounded rectangle.
    pub fn fill_rounded_rect(&mut self, r: Rect, radius: f32, color: Color) {
        let cr = r.intersect(self.clip);
        if cr.w <= 0 || cr.h <= 0 || color.a() == 0 {
            return;
        }
        let rad = radius.min(r.w as f32 * 0.5).min(r.h as f32 * 0.5).max(0.0);
        if rad <= 0.5 {
            self.fill_rect(r, color);
            return;
        }
        let w = self.width as usize;
        let sr = color.r() as u32;
        let sg = color.g() as u32;
        let sb = color.b() as u32;
        let sa = color.a() as f32;
        let solid = 0xFF00_0000 | (sr << 16) | (sg << 8) | sb;

        let cx = r.x as f32 + r.w as f32 * 0.5;
        let cy = r.y as f32 + r.h as f32 * 0.5;
        let hx = r.w as f32 * 0.5 - rad;
        let hy = r.h as f32 * 0.5 - rad;
        let corner_pad = rad.ceil() as i32 + 1;
        let inner_y0 = r.y + corner_pad;
        let inner_y1 = r.bottom() - corner_pad;

        let px = self.pixels_mut();
        if px.is_empty() {
            return;
        }

        for y in cr.y..cr.bottom() {
            let row = (y as usize) * w;
            // Fast horizontal scanline for middle non-corner region
            if y >= inner_y0 && y < inner_y1 {
                let x0 = cr.x as usize;
                let x1 = cr.right() as usize;
                if color.a() == 255 {
                    px[row + x0..row + x1].fill(solid);
                } else {
                    let ia = color.a() as u32;
                    for p in &mut px[row + x0..row + x1] {
                        *p = Self::blend_pixel(*p, sr, sg, sb, ia);
                    }
                }
                continue;
            }
            let py = y as f32 + 0.5;
            let qy = (py - cy).abs() - hy;
            for x in cr.x..cr.right() {
                let px_f = x as f32 + 0.5;
                let qx = (px_f - cx).abs() - hx;
                let dist = if qx > 0.0 && qy > 0.0 {
                    (qx * qx + qy * qy).sqrt() - rad
                } else {
                    qx.max(qy) - rad
                };
                if dist <= -0.5 {
                    if color.a() == 255 {
                        px[row + x as usize] = solid;
                    } else {
                        px[row + x as usize] =
                            Self::blend_pixel(px[row + x as usize], sr, sg, sb, color.a() as u32);
                    }
                } else if dist < 0.5 {
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    let a = (cov * sa).round() as u32;
                    px[row + x as usize] = Self::blend_pixel(px[row + x as usize], sr, sg, sb, a);
                }
            }
        }
    }

    /// SDF anti-aliased rounded rectangle border (1..2px smooth outline).
    pub fn stroke_rounded_rect(&mut self, r: Rect, radius: f32, thickness: f32, color: Color) {
        let cr = r.intersect(self.clip);
        if cr.w <= 0 || cr.h <= 0 || color.a() == 0 {
            return;
        }
        let rad = radius.min(r.w as f32 * 0.5).min(r.h as f32 * 0.5).max(0.0);
        let thick = thickness.max(1.0);
        let w = self.width as usize;
        let sr = color.r() as u32;
        let sg = color.g() as u32;
        let sb = color.b() as u32;
        let sa = color.a() as f32;

        let cx = r.x as f32 + r.w as f32 * 0.5;
        let cy = r.y as f32 + r.h as f32 * 0.5;
        let hx = r.w as f32 * 0.5 - rad;
        let hy = r.h as f32 * 0.5 - rad;
        let band = rad.ceil() as i32 + thick.ceil() as i32 + 2;

        let px = self.pixels_mut();
        if px.is_empty() {
            return;
        }
        for y in cr.y..cr.bottom() {
            let py = y as f32 + 0.5;
            let qy = (py - cy).abs() - hy;
            let in_mid_y = y >= r.y + band && y < r.bottom() - band;
            let row = (y as usize) * w;
            for x in cr.x..cr.right() {
                if in_mid_y && x >= r.x + band && x < r.right() - band {
                    continue;
                }
                let px_f = x as f32 + 0.5;
                let qx = (px_f - cx).abs() - hx;
                let dist = if qx > 0.0 && qy > 0.0 {
                    (qx * qx + qy * qy).sqrt() - rad
                } else {
                    qx.max(qy) - rad
                };
                // Outer edge at dist = 0, inner edge at dist = -thick
                let outer_cov = (0.5 - dist).clamp(0.0, 1.0);
                let inner_cov = (dist + thick + 0.5).clamp(0.0, 1.0);
                let cov = outer_cov.min(inner_cov);
                if cov > 0.01 {
                    let a = (cov * sa).round() as u32;
                    px[row + x as usize] = Self::blend_pixel(px[row + x as usize], sr, sg, sb, a);
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Color) {
        if radius <= 0.0 || color.a() == 0 {
            return;
        }
        let r = Rect::new(
            (cx - radius - 1.0).floor() as i32,
            (cy - radius - 1.0).floor() as i32,
            (radius * 2.0 + 3.0).ceil() as i32,
            (radius * 2.0 + 3.0).ceil() as i32,
        )
        .intersect(self.clip);
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let w = self.width as usize;
        let sr = color.r() as u32;
        let sg = color.g() as u32;
        let sb = color.b() as u32;
        let sa = color.a() as f32;
        let px = self.pixels_mut();
        if px.is_empty() {
            return;
        }
        for y in r.y..r.bottom() {
            let dy = (y as f32 + 0.5) - cy;
            let row = (y as usize) * w;
            for x in r.x..r.right() {
                let dx = (x as f32 + 0.5) - cx;
                let dist = (dx * dx + dy * dy).sqrt() - radius;
                if dist < 0.5 {
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    let a = (cov * sa).round() as u32;
                    px[row + x as usize] = Self::blend_pixel(px[row + x as usize], sr, sg, sb, a);
                }
            }
        }
    }

    /// Anti-aliased thick line segment via point-to-segment distance field.
    pub fn draw_line_aa(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width_px: f32, color: Color) {
        if color.a() == 0 || !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
            return;
        }
        let half = (width_px * 0.5).max(0.5);
        let pad = half + 1.5;
        let min_x = x0.min(x1) - pad;
        let max_x = x0.max(x1) + pad;
        let min_y = y0.min(y1) - pad;
        let max_y = y0.max(y1) + pad;
        let cr = Rect::new(
            min_x.floor() as i32,
            min_y.floor() as i32,
            (max_x - min_x).ceil() as i32 + 1,
            (max_y - min_y).ceil() as i32 + 1,
        )
        .intersect(self.clip);
        if cr.w <= 0 || cr.h <= 0 {
            return;
        }
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len_sq = (vx * vx + vy * vy).max(1e-6);
        let w = self.width as usize;
        let sr = color.r() as u32;
        let sg = color.g() as u32;
        let sb = color.b() as u32;
        let sa = color.a() as f32;
        let px = self.pixels_mut();
        if px.is_empty() {
            return;
        }
        for y in cr.y..cr.bottom() {
            let py = y as f32 + 0.5;
            let row = (y as usize) * w;
            for x in cr.x..cr.right() {
                let px_f = x as f32 + 0.5;
                let t = (((px_f - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0);
                let dx = px_f - (x0 + t * vx);
                let dy = py - (y0 + t * vy);
                let dist = (dx * dx + dy * dy).sqrt() - half;
                if dist < 0.5 {
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    let a = (cov * sa).round() as u32;
                    px[row + x as usize] = Self::blend_pixel(px[row + x as usize], sr, sg, sb, a);
                }
            }
        }
    }

    /// Draws a Windows 11 Performance-tab scrolling area graph with grid lines, vertical gradient fill,
    /// crisp top stroke, and optional secondary line (e.g. Send vs Receive or Kernel time).
    pub fn draw_area_graph(
        &mut self,
        r: Rect,
        series: &[f32],
        secondary: Option<&[f32]>,
        max_val: f32,
        line_color: Color,
        bg_color: Color,
        grid_color: Color,
        border_color: Color,
        show_grid: bool,
        grid_phase: usize,
    ) {
        if r.w < 8 || r.h < 8 {
            return;
        }
        let rad = self.dpf(4.0);
        self.fill_rounded_rect(r, rad, bg_color);

        let inner = r.inset(1);
        let prev = self.set_clip(inner);

        if show_grid && inner.w > 40 && inner.h > 24 {
            // 4 horizontal grid rows
            for i in 1..4 {
                let y = inner.y + (inner.h * i) / 4;
                self.fill_rect(Rect::new(inner.x, y, inner.w, 1), grid_color);
            }
            // 10 scrolling vertical grid columns
            let cols = 10;
            let col_w = inner.w as f32 / cols as f32;
            let shift = ((grid_phase % 6) as f32 / 6.0) * col_w;
            for i in 0..=cols {
                let x = inner.x + (i as f32 * col_w - shift).round() as i32;
                if x > inner.x && x < inner.right() {
                    self.fill_rect(Rect::new(x, inner.y, 1, inner.h), grid_color);
                }
            }
        }

        let max_v = max_val.max(0.0001);
        if series.len() >= 2 {
            let n = series.len();
            let step_x = inner.w as f32 / (n - 1) as f32;
            let stroke_w = self.dpf(1.5).max(1.25);

            // Fast column-by-column gradient fill under the polyline!
            let sr = line_color.r() as u32;
            let sg = line_color.g() as u32;
            let sb = line_color.b() as u32;
            let w_stride = self.width as usize;
            let cr = inner.intersect(self.clip);
            let px = self.pixels_mut();
            if !px.is_empty() && cr.w > 0 && cr.h > 0 {
                for x in cr.x..cr.right() {
                    let fx = (x - inner.x) as f32 / step_x;
                    let i0 = (fx.floor() as usize).min(n - 1);
                    let i1 = (i0 + 1).min(n - 1);
                    let frac = (fx - i0 as f32).clamp(0.0, 1.0);
                    let v0 = if series[i0].is_finite() { series[i0] } else { 0.0 };
                    let v1 = if series[i1].is_finite() { series[i1] } else { 0.0 };
                    let val = (v0 + (v1 - v0) * frac).clamp(0.0, max_v);
                    let norm = val / max_v;
                    let top_y = inner.bottom() - (norm * (inner.h as f32 - 2.0)).round() as i32;
                    let y_start = top_y.clamp(cr.y, cr.bottom());
                    let span = (cr.bottom() - inner.y).max(1) as f32;
                    for y in y_start..cr.bottom() {
                        let depth = ((cr.bottom() - y) as f32 / span).clamp(0.0, 1.0);
                        let alpha = (18.0 + depth * 64.0) as u32;
                        let idx = (y as usize) * w_stride + x as usize;
                        px[idx] = Self::blend_pixel(px[idx], sr, sg, sb, alpha);
                    }
                }
            }

            // Crisp anti-aliased polyline on top
            for i in 0..(n - 1) {
                let v0 = if series[i].is_finite() { series[i] } else { 0.0 }.clamp(0.0, max_v);
                let v1 = if series[i + 1].is_finite() { series[i + 1] } else { 0.0 }.clamp(0.0, max_v);
                let x0 = inner.x as f32 + i as f32 * step_x;
                let x1 = inner.x as f32 + (i + 1) as f32 * step_x;
                let y0 = inner.bottom() as f32 - 1.0 - (v0 / max_v) * (inner.h as f32 - 2.0);
                let y1 = inner.bottom() as f32 - 1.0 - (v1 / max_v) * (inner.h as f32 - 2.0);
                self.draw_line_aa(x0, y0, x1, y1, stroke_w, line_color);
            }

            // Optional secondary curve (e.g., dashed/lighter Send throughput or Kernel CPU)
            if let Some(sec) = secondary {
                if sec.len() >= 2 {
                    let sn = sec.len();
                    let s_step = inner.w as f32 / (sn - 1) as f32;
                    let sec_col = line_color.with_alpha(175);
                    for i in (0..(sn - 1)).step_by(2) {
                        let v0 = if sec[i].is_finite() { sec[i] } else { 0.0 }.clamp(0.0, max_v);
                        let v1 = if sec[i + 1].is_finite() { sec[i + 1] } else { 0.0 }.clamp(0.0, max_v);
                        let x0 = inner.x as f32 + i as f32 * s_step;
                        let x1 = inner.x as f32 + (i + 1) as f32 * s_step;
                        let y0 = inner.bottom() as f32 - 1.0 - (v0 / max_v) * (inner.h as f32 - 2.0);
                        let y1 = inner.bottom() as f32 - 1.0 - (v1 / max_v) * (inner.h as f32 - 2.0);
                        self.draw_line_aa(x0, y0, x1, y1, (stroke_w * 0.85).max(1.0), sec_col);
                    }
                }
            }
        }

        self.restore_clip(prev);
        self.stroke_rounded_rect(r, rad, 1.0, border_color);
    }

    /// Draws an authentic Windows 11 pill toggle switch.
    pub fn draw_toggle(&mut self, r: Rect, on: bool, accent: Color, border: Color, knob_off: Color, knob_on: Color) {
        let rad = r.h as f32 * 0.5;
        if on {
            self.fill_rounded_rect(r, rad, accent);
        } else {
            self.stroke_rounded_rect(r, rad, self.dpf(1.2).max(1.0), border);
        }
        let knob_r = (r.h as f32 * 0.31).max(3.0);
        let pad = r.h as f32 * 0.5;
        let cx = if on {
            r.right() as f32 - pad
        } else {
            r.x as f32 + pad
        };
        let cy = r.y as f32 + r.h as f32 * 0.5;
        self.fill_circle(cx, cy, knob_r, if on { knob_on } else { knob_off });
    }

    /// Draws a cached 32x32 BGRA process icon scaled cleanly with bilinear filtering and alpha blending.
    pub fn blit_bgra_icon(&mut self, dst: Rect, src_w: usize, src_h: usize, src: &[u32]) {
        if src.len() < src_w * src_h || src_w == 0 || src_h == 0 || dst.w <= 0 || dst.h <= 0 {
            return;
        }
        let cr = dst.intersect(self.clip);
        if cr.w <= 0 || cr.h <= 0 {
            return;
        }
        let stride = self.width as usize;
        let px = self.pixels_mut();
        if px.is_empty() {
            return;
        }
        if dst.w as usize == src_w && dst.h as usize == src_h {
            // 1:1 fast path
            for y in cr.y..cr.bottom() {
                let sy = (y - dst.y) as usize;
                let row = (y as usize) * stride;
                let srow = sy * src_w;
                for x in cr.x..cr.right() {
                    let sx = (x - dst.x) as usize;
                    let sp = src[srow + sx];
                    let a = (sp >> 24) & 0xFF;
                    if a == 0 {
                        continue;
                    }
                    let sr = (sp >> 16) & 0xFF;
                    let sg = (sp >> 8) & 0xFF;
                    let sb = sp & 0xFF;
                    px[row + x as usize] = Self::blend_pixel(px[row + x as usize], sr, sg, sb, a);
                }
            }
            return;
        }
        // Bilinear premultiplied-alpha filter for razor-sharp icons at any DPI (100%..225%+)
        let scale_x = src_w as f32 / dst.w as f32;
        let scale_y = src_h as f32 / dst.h as f32;
        let max_sx = src_w - 1;
        let max_sy = src_h - 1;
        for y in cr.y..cr.bottom() {
            let fy = ((y - dst.y) as f32 + 0.5) * scale_y - 0.5;
            let y0 = (fy.floor() as isize).clamp(0, max_sy as isize) as usize;
            let y1 = (y0 + 1).min(max_sy);
            let ty = (fy - fy.floor()).clamp(0.0, 1.0);
            let iy = 1.0 - ty;
            let row = (y as usize) * stride;
            let r0 = y0 * src_w;
            let r1 = y1 * src_w;
            for x in cr.x..cr.right() {
                let fx = ((x - dst.x) as f32 + 0.5) * scale_x - 0.5;
                let x0 = (fx.floor() as isize).clamp(0, max_sx as isize) as usize;
                let x1 = (x0 + 1).min(max_sx);
                let tx = (fx - fx.floor()).clamp(0.0, 1.0);
                let ix = 1.0 - tx;

                let p00 = src[r0 + x0];
                let p10 = src[r0 + x1];
                let p01 = src[r1 + x0];
                let p11 = src[r1 + x1];
                let w00 = ix * iy;
                let w10 = tx * iy;
                let w01 = ix * ty;
                let w11 = tx * ty;

                let a00 = ((p00 >> 24) & 0xFF) as f32;
                let a10 = ((p10 >> 24) & 0xFF) as f32;
                let a01 = ((p01 >> 24) & 0xFF) as f32;
                let a11 = ((p11 >> 24) & 0xFF) as f32;
                let fa = a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11;
                if fa < 0.5 {
                    continue;
                }
                let pr = ((p00 >> 16) & 0xFF) as f32 * a00 * w00
                    + ((p10 >> 16) & 0xFF) as f32 * a10 * w10
                    + ((p01 >> 16) & 0xFF) as f32 * a01 * w01
                    + ((p11 >> 16) & 0xFF) as f32 * a11 * w11;
                let pg = ((p00 >> 8) & 0xFF) as f32 * a00 * w00
                    + ((p10 >> 8) & 0xFF) as f32 * a10 * w10
                    + ((p01 >> 8) & 0xFF) as f32 * a01 * w01
                    + ((p11 >> 8) & 0xFF) as f32 * a11 * w11;
                let pb = (p00 & 0xFF) as f32 * a00 * w00
                    + (p10 & 0xFF) as f32 * a10 * w10
                    + (p01 & 0xFF) as f32 * a01 * w01
                    + (p11 & 0xFF) as f32 * a11 * w11;

                let sr = (pr / fa).round().clamp(0.0, 255.0) as u32;
                let sg = (pg / fa).round().clamp(0.0, 255.0) as u32;
                let sb = (pb / fa).round().clamp(0.0, 255.0) as u32;
                let sa = fa.round().clamp(0.0, 255.0) as u32;
                px[row + x as usize] = Self::blend_pixel(px[row + x as usize], sr, sg, sb, sa);
            }
        }
    }

    /// Draws a BGRA bitmap clipped to a crisp SDF anti-aliased circle (used for user profile avatars).
    pub fn blit_bgra_circle(&mut self, dst: Rect, src_w: usize, src_h: usize, src: &[u32]) {
        if src.len() < src_w * src_h || src_w == 0 || src_h == 0 || dst.w <= 0 || dst.h <= 0 {
            return;
        }
        let cr = dst.intersect(self.clip);
        if cr.w <= 0 || cr.h <= 0 {
            return;
        }
        let stride = self.width as usize;
        let px = self.pixels_mut();
        if px.is_empty() {
            return;
        }
        let cx = dst.x as f32 + dst.w as f32 * 0.5;
        let cy = dst.y as f32 + dst.h as f32 * 0.5;
        let rad = dst.w.min(dst.h) as f32 * 0.5 - 0.25;
        let scale_x = src_w as f32 / dst.w as f32;
        let scale_y = src_h as f32 / dst.h as f32;
        let max_sx = src_w - 1;
        let max_sy = src_h - 1;
        for y in cr.y..cr.bottom() {
            let dy = (y as f32 + 0.5) - cy;
            let fy = ((y - dst.y) as f32 + 0.5) * scale_y - 0.5;
            let y0 = (fy.floor() as isize).clamp(0, max_sy as isize) as usize;
            let y1 = (y0 + 1).min(max_sy);
            let ty = (fy - fy.floor()).clamp(0.0, 1.0);
            let iy = 1.0 - ty;
            let row = (y as usize) * stride;
            let r0 = y0 * src_w;
            let r1 = y1 * src_w;
            for x in cr.x..cr.right() {
                let dx = (x as f32 + 0.5) - cx;
                let dist = (dx * dx + dy * dy).sqrt() - rad;
                if dist >= 0.5 {
                    continue;
                }
                let cov = (0.5 - dist).clamp(0.0, 1.0);

                let fx = ((x - dst.x) as f32 + 0.5) * scale_x - 0.5;
                let x0 = (fx.floor() as isize).clamp(0, max_sx as isize) as usize;
                let x1 = (x0 + 1).min(max_sx);
                let tx = (fx - fx.floor()).clamp(0.0, 1.0);
                let ix = 1.0 - tx;

                let p00 = src[r0 + x0];
                let p10 = src[r0 + x1];
                let p01 = src[r1 + x0];
                let p11 = src[r1 + x1];
                let w00 = ix * iy;
                let w10 = tx * iy;
                let w01 = ix * ty;
                let w11 = tx * ty;

                let a00 = ((p00 >> 24) & 0xFF) as f32;
                let a10 = ((p10 >> 24) & 0xFF) as f32;
                let a01 = ((p01 >> 24) & 0xFF) as f32;
                let a11 = ((p11 >> 24) & 0xFF) as f32;
                let fa = a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11;
                if fa < 0.5 {
                    continue;
                }
                let pr = ((p00 >> 16) & 0xFF) as f32 * a00 * w00
                    + ((p10 >> 16) & 0xFF) as f32 * a10 * w10
                    + ((p01 >> 16) & 0xFF) as f32 * a01 * w01
                    + ((p11 >> 16) & 0xFF) as f32 * a11 * w11;
                let pg = ((p00 >> 8) & 0xFF) as f32 * a00 * w00
                    + ((p10 >> 8) & 0xFF) as f32 * a10 * w10
                    + ((p01 >> 8) & 0xFF) as f32 * a01 * w01
                    + ((p11 >> 8) & 0xFF) as f32 * a11 * w11;
                let pb = (p00 & 0xFF) as f32 * a00 * w00
                    + (p10 & 0xFF) as f32 * a10 * w10
                    + (p01 & 0xFF) as f32 * a01 * w01
                    + (p11 & 0xFF) as f32 * a11 * w11;

                let sr = (pr / fa).round().clamp(0.0, 255.0) as u32;
                let sg = (pg / fa).round().clamp(0.0, 255.0) as u32;
                let sb = (pb / fa).round().clamp(0.0, 255.0) as u32;
                let sa = (fa * cov).round().clamp(0.0, 255.0) as u32;
                px[row + x as usize] = Self::blend_pixel(px[row + x as usize], sr, sg, sb, sa);
            }
        }
    }

    fn get_font(&mut self, kind: FontKind, dp_size: f32) -> HFONT {
        let px_h = -(dp_size * self.scale()).round().max(8.0) as i32;
        let key = (kind, px_h);
        if let Some(&hf) = self.fonts.get(&key) {
            return hf;
        }
        let (face, weight) = match kind {
            FontKind::UiRegular => ("Segoe UI Variable Text", FW_NORMAL as i32),
            FontKind::UiSemibold => ("Segoe UI Variable Text", FW_SEMIBOLD as i32),
            FontKind::DisplaySemibold => ("Segoe UI Variable Display", FW_SEMIBOLD as i32),
            FontKind::FluentIcon => ("Segoe Fluent Icons", FW_NORMAL as i32),
        };
        let wide = to_wide(face);
        let hf = unsafe {
            CreateFontW(
                px_h,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_DONTCARE) as u32,
                wide.as_ptr(),
            )
        };
        self.fonts.insert(key, hf);
        hf
    }

    /// Renders crisp ClearType single-line text clipped to `r` (intersected with active clip).
    pub fn draw_text(&mut self, text: &str, r: Rect, color: Color, kind: FontKind, dp_size: f32, align: TextAlign) {
        if text.is_empty() || r.w <= 1 || r.h <= 1 {
            return;
        }
        let cr = r.intersect(self.clip);
        if cr.w <= 0 || cr.h <= 0 {
            return;
        }
        let hf = self.get_font(kind, dp_size);
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut win_rc = RECT {
            left: cr.x,
            top: cr.y,
            right: cr.right(),
            bottom: cr.bottom(),
        };
        let mut flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        flags |= match align {
            TextAlign::Left => DT_LEFT,
            TextAlign::Center => DT_CENTER,
            TextAlign::Right => DT_RIGHT,
        };
        unsafe {
            let old = SelectObject(self.mem_dc, hf as HGDIOBJ);
            SetTextColor(self.mem_dc, color.to_colorref());
            DrawTextW(self.mem_dc, wide.as_ptr(), wide.len() as i32, &mut win_rc, flags);
            SelectObject(self.mem_dc, old);
        }
        self.gdi_dirty = true;
    }

    /// Renders multi-line wrapped ClearType text.
    pub fn draw_text_wrapped(&mut self, text: &str, r: Rect, color: Color, kind: FontKind, dp_size: f32) {
        if text.is_empty() || r.w <= 2 || r.h <= 2 {
            return;
        }
        let cr = r.intersect(self.clip);
        if cr.w <= 0 || cr.h <= 0 {
            return;
        }
        let hf = self.get_font(kind, dp_size);
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut win_rc = RECT {
            left: cr.x,
            top: cr.y,
            right: cr.right(),
            bottom: cr.bottom(),
        };
        // DT_EDITCONTROL (0x2000) enables clean mid-token wrapping for long spaceless paths/URLs!
        const DT_EDITCONTROL_FLAG: u32 = 0x0000_2000;
        unsafe {
            let old = SelectObject(self.mem_dc, hf as HGDIOBJ);
            SetTextColor(self.mem_dc, color.to_colorref());
            DrawTextW(
                self.mem_dc,
                wide.as_ptr(),
                wide.len() as i32,
                &mut win_rc,
                DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL_FLAG,
            );
            SelectObject(self.mem_dc, old);
        }
        self.gdi_dirty = true;
    }

    /// Measures single-line text pixel width (used for search/run text box cursor).
    pub fn measure_text_width(&mut self, text: &str, kind: FontKind, dp_size: f32) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let hf = self.get_font(kind, dp_size);
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut sz = SIZE { cx: 0, cy: 0 };
        unsafe {
            let old = SelectObject(self.mem_dc, hf as HGDIOBJ);
            let ok = GetTextExtentPoint32W(self.mem_dc, wide.as_ptr(), wide.len() as i32, &mut sz);
            SelectObject(self.mem_dc, old);
            if ok != 0 {
                sz.cx
            } else {
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let old2 = SelectObject(self.mem_dc, hf as HGDIOBJ);
                DrawTextW(
                    self.mem_dc,
                    wide.as_ptr(),
                    wide.len() as i32,
                    &mut rc,
                    DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(self.mem_dc, old2);
                rc.right - rc.left
            }
        }
    }

    /// Blits the finished frame directly to the window's HDC in one flicker-free call.
    pub fn present(&mut self, target_dc: HDC) {
        if self.bitmap.is_null() || self.width <= 0 || self.height <= 0 {
            return;
        }
        unsafe {
            BitBlt(target_dc, 0, 0, self.width, self.height, self.mem_dc, 0, 0, SRCCOPY);
        }
    }

    /// Saves the current 32-bit DIB frame as an uncompressed 24-bit BMP (used for visual QA verification).
    pub fn save_bmp(&mut self, path: &str) -> std::io::Result<()> {
        self.ensure_cpu_write();
        if self.bits.is_null() || self.width <= 0 || self.height <= 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::Other, "empty canvas"));
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let row_bytes = (w * 3 + 3) & !3;
        let img_size = row_bytes * h;
        let file_size = 54 + img_size;
        let mut out = Vec::with_capacity(file_size);
        // BITMAPFILEHEADER (14 bytes)
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(file_size as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&54u32.to_le_bytes());
        // BITMAPINFOHEADER (40 bytes)
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(w as i32).to_le_bytes());
        out.extend_from_slice(&(h as i32).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(img_size as u32).to_le_bytes());
        out.extend_from_slice(&2835i32.to_le_bytes());
        out.extend_from_slice(&2835i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());

        let px = unsafe { std::slice::from_raw_parts(self.bits, w * h) };
        let pad = row_bytes - w * 3;
        for y in (0..h).rev() {
            let row = y * w;
            for x in 0..w {
                let c = px[row + x];
                out.push((c & 0xFF) as u8);         // B
                out.push(((c >> 8) & 0xFF) as u8);  // G
                out.push(((c >> 16) & 0xFF) as u8); // R
            }
            for _ in 0..pad {
                out.push(0);
            }
        }
        std::fs::write(path, out)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.free_surface();
        self.clear_fonts();
        unsafe {
            if !self.mem_dc.is_null() {
                DeleteDC(self.mem_dc);
                self.mem_dc = null_mut();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rect_math() {
        let a = Rect::new(10, 10, 100, 50);
        assert!(a.contains(10, 10));
        assert!(a.contains(109, 59));
        assert!(!a.contains(110, 59));
        let b = Rect::new(50, 30, 100, 50);
        assert_eq!(a.intersect(b), Rect::new(50, 30, 60, 30));
    }

    #[test]
    fn test_canvas_draw_and_nan_safety() {
        let mut c = Canvas::new(96);
        c.ensure_size(120, 80);
        c.clear(Color::rgb(28, 28, 28));
        c.fill_rounded_rect(Rect::new(4, 4, 100, 60), 8.0, Color::rgb(40, 40, 40));
        c.stroke_rounded_rect(Rect::new(4, 4, 100, 60), 8.0, 1.5, Color::rgb(108, 203, 95));
        c.draw_area_graph(
            Rect::new(8, 8, 90, 50),
            &[0.0, 25.0, f32::NAN, 80.0, 100.0, 50.0],
            Some(&[0.0, 10.0, 20.0, 30.0, 40.0, 15.0]),
            100.0,
            Color::rgb(76, 194, 255),
            Color::rgb(22, 22, 22),
            Color::rgb(48, 52, 56),
            Color::rgb(56, 56, 56),
            true,
            2,
        );
        c.free_surface();
        assert_eq!(c.width, 0);
    }
}
