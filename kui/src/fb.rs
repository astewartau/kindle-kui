use fontdue::{Font, FontSettings};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::size_of;
use std::os::unix::io::AsRawFd;
use std::ptr;

pub const SCREEN_W: usize = 1236;
pub const SCREEN_H: usize = 1648;
pub const STRIDE: usize = 1248;
const FB_MMAP_LEN: usize = STRIDE * SCREEN_H;

// Exact PW5 MTK hwtcon_v2 constants (verified from KOReader mxcfb_kindle_h.lua)
const MXCFB_SEND_UPDATE_MTK: libc::Ioctl = 1080051246u32 as libc::Ioctl; // 0x4060462e (96 bytes)
const MXCFB_SET_UPDATE_FLAGS_MTK: libc::Ioctl = 1074021947u32 as libc::Ioctl; // 0x4004463b
const UPDATE_FLAGS_FAST_ON: u32 = 0x8000_0001;

const UPDATE_MODE_PARTIAL: u32 = 0;
const UPDATE_MODE_FULL: u32 = 1;

const MTK_WAVEFORM_DU: u32 = 1;
const MTK_WAVEFORM_GC16: u32 = 2;
const MTK_WAVEFORM_GL16: u32 = 3;

const TEMP_USE_AMBIENT: i32 = 4096;
const EPDC_FLAG_FORCE_MONOCHROME: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MxcfbRect {
    top: u32,
    left: u32,
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MxcfbAltBufferData {
    phys_addr: u32,
    width: u32,
    height: u32,
    alt_update_region: MxcfbRect,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MxcfbSwipeData {
    direction: u32,
    steps: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MxcfbUpdateDataMtk {
    update_region: MxcfbRect,
    waveform_mode: u32,
    update_mode: u32,
    update_marker: u32,
    temp: i32,
    flags: u32,
    dither_mode: i32,
    quant_bit: i32,
    alt_buffer_data: MxcfbAltBufferData,
    swipe_data: MxcfbSwipeData,
    hist_bw_waveform_mode: u32,
    hist_gray_waveform_mode: u32,
    ts_pxp: u32,
    ts_epdc: u32,
}

const _: () = assert!(size_of::<MxcfbUpdateDataMtk>() == 96);

#[derive(Clone, Copy)]
pub enum RefreshMode {
    /// Crisp full 16-level grayscale flash (clears all ghosting)
    FullGc16,
    /// Clean non-flashing 16-level grayscale partial refresh
    PartialGl16,
    /// Ultra-fast crisp monochrome partial refresh (buttons/sliders)
    FastDu,
}

#[derive(Clone, Copy, Debug)]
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

    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

pub struct Framebuffer {
    file: Option<File>,
    map: Option<*mut u8>,
    back: Vec<u8>,
    marker: u32,
}

impl Framebuffer {
    pub fn new_virtual() -> Self {
        Self {
            file: None,
            map: None,
            back: vec![255u8; FB_MMAP_LEN],
            marker: 1,
        }
    }

    pub fn save_png(&self, path: &std::path::Path) -> io::Result<()> {
        let mut raw = Vec::with_capacity(SCREEN_W * SCREEN_H);
        for y in 0..SCREEN_H {
            let off = y * STRIDE;
            raw.extend_from_slice(&self.back[off..off + SCREEN_W]);
        }
        let img = image::GrayImage::from_raw(SCREEN_W as u32, SCREEN_H as u32, raw)
            .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "invalid virtual fb size"))?;
        img.save(path)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))
    }

    pub fn open() -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open("/dev/fb0")?;
        let map = unsafe {
            libc::mmap(
                ptr::null_mut(),
                FB_MMAP_LEN,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }

        // Enable MTK fast mode so driver respects our chosen waveforms
        let mut flags = UPDATE_FLAGS_FAST_ON;
        unsafe {
            libc::ioctl(file.as_raw_fd(), MXCFB_SET_UPDATE_FLAGS_MTK, &mut flags);
        }

        Ok(Self {
            file: Some(file),
            map: Some(map as *mut u8),
            back: vec![255u8; FB_MMAP_LEN],
            marker: 1,
        })
    }

    pub fn clear(&mut self, color: u8) {
        self.back.fill(color);
    }

    #[inline]
    pub fn set_px(&mut self, x: i32, y: i32, color: u8) {
        if x >= 0 && x < SCREEN_W as i32 && y >= 0 && y < SCREEN_H as i32 {
            self.back[y as usize * STRIDE + x as usize] = color;
        }
    }

    #[inline]
    pub fn blend_px(&mut self, x: i32, y: i32, fg: u8, alpha: u8) {
        if alpha == 0 {
            return;
        }
        if x >= 0 && x < SCREEN_W as i32 && y >= 0 && y < SCREEN_H as i32 {
            let idx = y as usize * STRIDE + x as usize;
            if alpha == 255 {
                self.back[idx] = fg;
            } else {
                let bg = self.back[idx] as u32;
                let a = alpha as u32;
                let inv = 255 - a;
                self.back[idx] = ((fg as u32 * a + bg * inv + 127) / 255) as u8;
            }
        }
    }

    pub fn fill_rect(&mut self, r: Rect, color: u8) {
        let x0 = r.x.max(0) as usize;
        let y0 = r.y.max(0) as usize;
        let x1 = (r.x + r.w).min(SCREEN_W as i32).max(0) as usize;
        let y1 = (r.y + r.h).min(SCREEN_H as i32).max(0) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for y in y0..y1 {
            let row = y * STRIDE;
            self.back[row + x0..row + x1].fill(color);
        }
    }

    pub fn hline(&mut self, x: i32, y: i32, w: i32, thickness: i32, color: u8) {
        self.fill_rect(Rect::new(x, y, w, thickness), color);
    }

    /// Dim a region behind a sheet: fade toward grey, then ordered-dither to pure
    /// black/white so the scrim stays crisp (and ghost-free) under every waveform.
    #[allow(dead_code)]
    pub fn dim_rect(&mut self, r: Rect) {
        const BAYER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        let x0 = r.x.max(0) as usize;
        let y0 = r.y.max(0) as usize;
        let x1 = (r.x + r.w).min(SCREEN_W as i32).max(0) as usize;
        let y1 = (r.y + r.h).min(SCREEN_H as i32).max(0) as usize;
        for y in y0..y1 {
            let row = y * STRIDE;
            for x in x0..x1 {
                // White -> ~12% black dots, black -> ~75% black dots
                let v = self.back[row + x] as u32 * 5 / 8 + 72;
                let t = BAYER[y % 4][x % 4] * 16 + 8;
                self.back[row + x] = if v > t { 255 } else { 0 };
            }
        }
    }

    /// Solid triangle (scanline fill, no AA; used for small sheet carets).
    pub fn fill_triangle(&mut self, a: (i32, i32), b: (i32, i32), c: (i32, i32), color: u8) {
        let ymin = a.1.min(b.1).min(c.1);
        let ymax = a.1.max(b.1).max(c.1);
        let edges = [(a, b), (b, c), (c, a)];
        for y in ymin..=ymax {
            let fy = y as f32 + 0.5;
            let mut xs: Vec<f32> = Vec::with_capacity(3);
            for &((x0, y0), (x1, y1)) in &edges {
                let (fy0, fy1) = (y0 as f32, y1 as f32);
                if (fy >= fy0 && fy < fy1) || (fy >= fy1 && fy < fy0) {
                    xs.push(x0 as f32 + (fy - fy0) * (x1 - x0) as f32 / (fy1 - fy0));
                }
            }
            if xs.len() >= 2 {
                let l = xs.iter().cloned().fold(f32::MAX, f32::min).round() as i32;
                let r = xs.iter().cloned().fold(f32::MIN, f32::max).round() as i32;
                self.fill_rect(Rect::new(l, y, r - l + 1, 1), color);
            }
        }
    }

    pub fn blit_y8(&mut self, dst_x: i32, dst_y: i32, w: u32, h: u32, pixels: &[u8]) {
        let iw = w as usize;
        let ih = h as usize;
        if pixels.len() < iw * ih {
            return;
        }
        for sy in 0..ih {
            let py = dst_y + sy as i32;
            if py < 0 || py >= SCREEN_H as i32 {
                continue;
            }
            let row_dst = py as usize * STRIDE;
            let row_src = sy * iw;
            for sx in 0..iw {
                let px = dst_x + sx as i32;
                if px >= 0 && px < SCREEN_W as i32 {
                    self.back[row_dst + px as usize] = pixels[row_src + sx];
                }
            }
        }
    }

    pub fn fill_rounded_rect(&mut self, r: Rect, radius: i32, color: u8) {
        let rad = radius.min(r.w / 2).min(r.h / 2).max(0);
        if rad == 0 {
            self.fill_rect(r, color);
            return;
        }
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = (r.x + r.w).min(SCREEN_W as i32);
        let y1 = (r.y + r.h).min(SCREEN_H as i32);
        let rf = rad as f32;

        for y in y0..y1 {
            let dy = if y < r.y + rad {
                (r.y + rad - y) as f32 - 0.5
            } else if y >= r.y + r.h - rad {
                (y - (r.y + r.h - rad)) as f32 + 0.5
            } else {
                // Fast span fill in middle
                let row = y as usize * STRIDE;
                self.back[row + x0 as usize..row + x1 as usize].fill(color);
                continue;
            };

            for x in x0..x1 {
                let dx = if x < r.x + rad {
                    (r.x + rad - x) as f32 - 0.5
                } else if x >= r.x + r.w - rad {
                    (x - (r.x + r.w - rad)) as f32 + 0.5
                } else {
                    0.0
                };
                if dx == 0.0 {
                    self.set_px(x, y, color);
                } else {
                    let dist = (dx * dx + dy * dy).sqrt();
                    let cov = (rf + 0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_px(x, y, color, (cov * 255.0) as u8);
                    }
                }
            }
        }
    }

    pub fn stroke_rounded_rect(&mut self, r: Rect, radius: i32, thickness: i32, color: u8) {
        let rad = radius.min(r.w / 2).min(r.h / 2).max(0);
        let t = thickness.max(1) as f32;
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = (r.x + r.w).min(SCREEN_W as i32);
        let y1 = (r.y + r.h).min(SCREEN_H as i32);
        let rf = rad as f32;
        let inner_rf = (rf - t).max(0.0);

        for y in y0..y1 {
            // Square corners still need their top and bottom edges
            let edge = rad.max(thickness);
            let in_vert_band = y >= r.y + edge && y < r.y + r.h - edge;
            if in_vert_band {
                self.fill_rect(Rect::new(r.x, y, thickness, 1), color);
                self.fill_rect(Rect::new(r.x + r.w - thickness, y, thickness, 1), color);
                continue;
            }
            let dy = if y < r.y + rad {
                (r.y + rad - y) as f32 - 0.5
            } else {
                (y - (r.y + r.h - rad)) as f32 + 0.5
            };
            for x in x0..x1 {
                let in_horiz_band = x >= r.x + rad && x < r.x + r.w - rad;
                if in_horiz_band {
                    if y < r.y + thickness || y >= r.y + r.h - thickness {
                        self.set_px(x, y, color);
                    }
                    continue;
                }
                let dx = if x < r.x + rad {
                    (r.x + rad - x) as f32 - 0.5
                } else {
                    (x - (r.x + r.w - rad)) as f32 + 0.5
                };
                let dist = (dx * dx + dy * dy).sqrt();
                let outer = (rf + 0.5 - dist).clamp(0.0, 1.0);
                let inner = (inner_rf + 0.5 - dist).clamp(0.0, 1.0);
                let cov = (outer - inner).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, color, (cov * 255.0) as u8);
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, radius: i32, color: u8) {
        self.fill_rounded_rect(
            Rect::new(cx - radius, cy - radius, radius * 2, radius * 2),
            radius,
            color,
        );
    }

    pub fn stroke_circle(&mut self, cx: i32, cy: i32, radius: i32, thickness: i32, color: u8) {
        self.stroke_rounded_rect(
            Rect::new(cx - radius, cy - radius, radius * 2, radius * 2),
            radius,
            thickness,
            color,
        );
    }

    /// Anti-aliased capsule line segment (rounded endcaps) with half-width `radius`.
    pub fn draw_line_aa(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, color: u8) {
        let pad = radius.ceil() as i32 + 2;
        let min_x = (x0.min(x1).floor() as i32 - pad).max(0);
        let max_x = (x0.max(x1).ceil() as i32 + pad).min(SCREEN_W as i32 - 1);
        let min_y = (y0.min(y1).floor() as i32 - pad).max(0);
        let max_y = (y0.max(y1).ceil() as i32 + pad).min(SCREEN_H as i32 - 1);

        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = dx * dx + dy * dy;

        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let t = if len_sq > 1e-4 {
                    (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let cx = x0 + t * dx;
                let cy = y0 + t * dy;
                let dist = ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt();
                let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, color, (cov * 255.0) as u8);
                }
            }
        }
    }

    /// Anti-aliased circular arc from `start_deg` to `end_deg` (0 = right, -90 = up, 90 = down).
    pub fn draw_arc_aa(
        &mut self,
        cx: f32,
        cy: f32,
        arc_r: f32,
        start_deg: f32,
        end_deg: f32,
        stroke_r: f32,
        color: u8,
    ) {
        let steps = ((end_deg - start_deg).abs() / 6.0).ceil().max(6.0) as i32;
        let mut prev_x = cx + arc_r * start_deg.to_radians().cos();
        let mut prev_y = cy + arc_r * start_deg.to_radians().sin();
        for i in 1..=steps {
            let a = (start_deg + (end_deg - start_deg) * (i as f32 / steps as f32)).to_radians();
            let nx = cx + arc_r * a.cos();
            let ny = cy + arc_r * a.sin();
            self.draw_line_aa(prev_x, prev_y, nx, ny, stroke_r, color);
            prev_x = nx;
            prev_y = ny;
        }
    }

    pub fn measure_text(font: &Font, text: &str, px: f32, tracking: f32) -> i32 {
        let mut w = 0.0f32;
        for ch in text.chars() {
            let m = font.metrics(ch, px);
            w += m.advance_width + tracking;
        }
        w.ceil() as i32
    }

    pub fn draw_text(
        &mut self,
        font: &Font,
        text: &str,
        x: i32,
        baseline_y: i32,
        px: f32,
        color: u8,
        tracking: f32,
        max_w: Option<i32>,
    ) -> i32 {
        // Only reserve room for "..." when the whole string doesn't fit
        let max_w = max_w.filter(|&lim| Self::measure_text(font, text, px, tracking) > lim);
        let ellip_w = if max_w.is_some() {
            Self::measure_text(font, "...", px, tracking)
        } else {
            0
        };
        let mut cursor = x as f32;
        let chars: Vec<char> = text.chars().collect();
        let mut truncated = false;

        for (i, &ch) in chars.iter().enumerate() {
            let (metrics, bitmap) = font.rasterize(ch, px);
            if let Some(limit) = max_w {
                let remaining = chars.len() - i;
                let projected = (cursor - x as f32) + metrics.advance_width;
                if remaining > 1 && projected + ellip_w as f32 > limit as f32 {
                    truncated = true;
                    break;
                }
                if remaining == 1 && projected > limit as f32 {
                    truncated = true;
                    break;
                }
            }
            let gx = cursor.round() as i32 + metrics.xmin;
            let gy = baseline_y - metrics.height as i32 - metrics.ymin;
            for row in 0..metrics.height {
                for col in 0..metrics.width {
                    let a = bitmap[row * metrics.width + col];
                    if a > 8 {
                        self.blend_px(gx + col as i32, gy + row as i32, color, a);
                    }
                }
            }
            cursor += metrics.advance_width + tracking;
        }

        if truncated {
            for ch in "...".chars() {
                let (metrics, bitmap) = font.rasterize(ch, px);
                let gx = cursor.round() as i32 + metrics.xmin;
                let gy = baseline_y - metrics.height as i32 - metrics.ymin;
                for row in 0..metrics.height {
                    for col in 0..metrics.width {
                        let a = bitmap[row * metrics.width + col];
                        if a > 8 {
                            self.blend_px(gx + col as i32, gy + row as i32, color, a);
                        }
                    }
                }
                cursor += metrics.advance_width + tracking;
            }
        }
        cursor.round() as i32
    }

    /// Text reading downwards (turned a quarter clockwise), its baseline at `x`, starting at `y`.
    pub fn draw_text_down(&mut self, font: &Font, text: &str, x: i32, y: i32, px: f32, color: u8, max_h: i32) {
        let fits = Self::measure_text(font, text, px, 0.0) <= max_h;
        let dots = Self::measure_text(font, "...", px, 0.0);
        let mut line = String::new();
        for ch in text.chars() {
            let trial = format!("{line}{ch}");
            if !fits && Self::measure_text(font, &trial, px, 0.0) + dots > max_h {
                line = format!("{}...", line.trim_end());
                break;
            }
            line = trial;
        }
        let mut cursor = y as f32;
        for ch in line.chars() {
            let (m, bitmap) = font.rasterize(ch, px);
            let along = cursor.round() as i32 + m.xmin;
            let top = m.ymin + m.height as i32;
            for row in 0..m.height {
                for col in 0..m.width {
                    let a = bitmap[row * m.width + col];
                    if a > 8 {
                        self.blend_px(x + top - 1 - row as i32, along + col as i32, color, a);
                    }
                }
            }
            cursor += m.advance_width;
        }
    }

    pub fn draw_text_centered(
        &mut self,
        font: &Font,
        text: &str,
        r: Rect,
        px: f32,
        color: u8,
        tracking: f32,
    ) {
        let tw = Self::measure_text(font, text, px, tracking);
        let tx = r.x + (r.w - tw) / 2;
        let baseline = r.y + (r.h as f32 / 2.0 + px * 0.34).round() as i32;
        self.draw_text(font, text, tx, baseline, px, color, tracking, Some(r.w - 16));
    }

    /// Flush a region from backbuffer to /dev/fb0 and trigger e-ink waveform refresh.
    pub fn flush(&mut self, region: Rect, mode: RefreshMode) {
        let x0 = region.x.max(0).min(SCREEN_W as i32) as usize;
        let y0 = region.y.max(0).min(SCREEN_H as i32) as usize;
        let x1 = (region.x + region.w).max(0).min(SCREEN_W as i32) as usize;
        let y1 = (region.y + region.h).max(0).min(SCREEN_H as i32) as usize;
        if x1 <= x0 + 1 || y1 <= y0 + 1 {
            return;
        }

        // Copy changed lines to mmap'd framebuffer
        let (Some(file), Some(map)) = (&self.file, self.map) else {
            return;
        };

        unsafe {
            for y in y0..y1 {
                let off = y * STRIDE + x0;
                ptr::copy_nonoverlapping(
                    self.back.as_ptr().add(off),
                    map.add(off),
                    x1 - x0,
                );
            }
        }

        let (waveform, update_mode, flags) = match mode {
            RefreshMode::FullGc16 => (MTK_WAVEFORM_GC16, UPDATE_MODE_FULL, 0),
            RefreshMode::PartialGl16 => (MTK_WAVEFORM_GL16, UPDATE_MODE_PARTIAL, 0),
            RefreshMode::FastDu => (MTK_WAVEFORM_DU, UPDATE_MODE_PARTIAL, EPDC_FLAG_FORCE_MONOCHROME),
        };

        let mut upd = MxcfbUpdateDataMtk {
            update_region: MxcfbRect {
                top: y0 as u32,
                left: x0 as u32,
                width: (x1 - x0) as u32,
                height: (y1 - y0) as u32,
            },
            waveform_mode: waveform,
            update_mode,
            update_marker: self.marker,
            temp: TEMP_USE_AMBIENT,
            flags,
            dither_mode: 0,
            quant_bit: 0,
            alt_buffer_data: MxcfbAltBufferData::default(),
            swipe_data: MxcfbSwipeData::default(),
            hist_bw_waveform_mode: MTK_WAVEFORM_DU,
            hist_gray_waveform_mode: MTK_WAVEFORM_GC16,
            ts_pxp: 0,
            ts_epdc: 0,
        };
        self.marker = self.marker.wrapping_add(1).max(1);

        unsafe {
            libc::ioctl(file.as_raw_fd(), MXCFB_SEND_UPDATE_MTK, &mut upd);
        }
    }

    pub fn flush_full(&mut self, mode: RefreshMode) {
        self.flush(Rect::new(0, 0, SCREEN_W as i32, SCREEN_H as i32), mode);
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        if let Some(map) = self.map {
            unsafe {
                libc::munmap(map as *mut libc::c_void, FB_MMAP_LEN);
            }
        }
    }
}

pub struct Fonts {
    pub serif: Font,
    pub serif_bold: Font,
    pub serif_italic: Font,
    pub mono: Font,
    /// Tag symbols: KOReader's FreeSerif, and black-and-white emoji (Noto Emoji, installed with
    /// the KOReader patches; FreeSerif again without it)
    pub symbols: Font,
    pub emoji: Font,
}

fn load_font(paths: &[&str]) -> io::Result<Font> {
    for p in paths {
        if let Ok(bytes) = std::fs::read(p) {
            if let Ok(f) = Font::from_bytes(bytes, FontSettings::default()) {
                return Ok(f);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("Could not load any font from {:?}", paths),
    ))
}

impl Fonts {
    pub fn load() -> io::Result<Self> {
        let base = "/usr/java/lib/fonts";
        Ok(Self {
            serif: load_font(&[
                &format!("{base}/Bookerly-Regular.ttf"),
                &format!("{base}/Baskerville-Regular.ttf"),
                "/usr/share/fonts/noto/NotoSerif-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                "/usr/share/fonts/MapleMono-TTF/MapleMono-Regular.ttf",
            ])?,
            serif_bold: load_font(&[
                &format!("{base}/Bookerly-Bold.ttf"),
                &format!("{base}/Baskerville-Bold.ttf"),
                "/usr/share/fonts/noto/NotoSerif-Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
                "/usr/share/fonts/MapleMono-TTF/MapleMono-Bold.ttf",
            ])?,
            serif_italic: load_font(&[
                &format!("{base}/Bookerly-Italic.ttf"),
                &format!("{base}/Baskerville-Italic.ttf"),
                "/usr/share/fonts/noto/NotoSerif-Italic.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf",
                "/usr/share/fonts/MapleMono-TTF/MapleMono-Italic.ttf",
            ])?,
            // KOReader ships DroidSansMono; fall back to a plain sans so recovery never fails on fonts
            mono: load_font(&[
                "/mnt/us/koreader/fonts/droid/DroidSansMono.ttf",
                "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "/usr/share/fonts/MapleMono-TTF/MapleMono-Regular.ttf",
                &format!("{base}/Amazon-Ember-Regular.ttf"),
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            ])?,
            emoji: load_font(&[
                "/mnt/us/koreader/fonts/noto/NotoEmoji-Regular.ttf",
                "/usr/share/fonts/noto/NotoEmoji-Regular.ttf",
                "/mnt/us/koreader/fonts/freefont/FreeSerif.ttf",
                "/usr/share/fonts/gnu-free/FreeSerif.otf",
                &format!("{base}/Bookerly-Regular.ttf"),
                "/usr/share/fonts/noto/NotoSerif-Regular.ttf",
            ])?,
            symbols: load_font(&[
                "/mnt/us/koreader/fonts/freefont/FreeSerif.ttf",
                "/usr/share/fonts/gnu-free/FreeSerif.otf",
                "/usr/share/fonts/truetype/freefont/FreeSerif.ttf",
                &format!("{base}/Bookerly-Regular.ttf"),
                "/usr/share/fonts/noto/NotoSerif-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
            ])?,
        })
    }
}
