//! Typographic covers for books without cover art. A hash of the title and author picks
//! one of six print patterns and its parameters, so each book keeps its own cover.

use crate::fb::{Fonts, Framebuffer, Rect};
use std::f32::consts::PI;

const INK: u8 = 0;
const DARK: u8 = 68;
const MID: u8 = 136;
const LIGHT: u8 = 204;
const PAPER: u8 = 255;

#[derive(Clone, Copy)]
enum Pattern {
    Rings,
    Hatch,
    Halftone,
    Bands,
    Tiles,
    Rays,
}

#[derive(Clone, Copy)]
struct Style {
    pattern: Pattern,
    seed: u64,
    a: f32,
    b: f32,
    c: f32,
    // The pattern's dark tone: pure ink or a dark grey
    tone: u8,
    label_top: bool,
    label_ink: bool,
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// splitmix64: well-spread values from one seed
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn unit(seed: u64, k: u64) -> f32 {
    (mix(seed ^ k.wrapping_mul(0x632be59bd9b4e019)) >> 40) as f32 / (1u64 << 24) as f32
}

fn style_for(title: &str, author: &str) -> Style {
    let seed = fnv1a(&format!("{title}\u{1f}{author}"));
    let pattern = match mix(seed) % 6 {
        0 => Pattern::Rings,
        1 => Pattern::Hatch,
        2 => Pattern::Halftone,
        3 => Pattern::Bands,
        4 => Pattern::Tiles,
        _ => Pattern::Rays,
    };
    Style {
        pattern,
        seed,
        a: unit(seed, 1),
        b: unit(seed, 2),
        c: unit(seed, 3),
        tone: if unit(seed, 4) < 0.7 { INK } else { DARK },
        label_top: unit(seed, 5) < 0.35,
        label_ink: unit(seed, 6) < 0.3,
    }
}

/// Pattern tone at (x, y) inside a w×h cover; `s` is the cover's scale (1.0 = 200 px wide).
fn pattern_px(st: &Style, x: f32, y: f32, w: f32, h: f32, s: f32) -> u8 {
    let fg = st.tone;
    match st.pattern {
        Pattern::Rings => {
            let (cx, cy) = (w * (0.15 + 0.7 * st.a), h * (0.1 + 0.45 * st.b));
            let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
            let period = (10.0 + 14.0 * st.c) * s;
            let ring = (d / period) as i32;
            let frac = d / period - ring as f32;
            if frac < 0.5 {
                if ring % 3 == 2 { MID } else { fg }
            } else {
                PAPER
            }
        }
        Pattern::Hatch => {
            let theta = PI * (0.12 + 0.26 * st.a) * if st.b < 0.5 { 1.0 } else { -1.0 };
            let p = x * theta.cos() + y * theta.sin();
            let period = (9.0 + 12.0 * st.c) * s;
            let frac = (p / period).rem_euclid(1.0);
            // Stripes thicken down the cover
            let fill = 0.18 + 0.5 * (y / h);
            if frac < fill { fg } else { PAPER }
        }
        Pattern::Halftone => {
            let g = (11.0 + 8.0 * st.c) * s;
            let gy = (y / g).floor();
            // Offset every other row like a print screen
            let ox = if (gy as i32) % 2 == 0 { 0.0 } else { g * 0.5 };
            let (ccx, ccy) = ((((x - ox) / g).floor() + 0.5) * g + ox, (gy + 0.5) * g);
            let ang = 2.0 * PI * st.a;
            let t = ((ccx / w - 0.5) * ang.cos() + (ccy / h - 0.5) * ang.sin() + 0.5).clamp(0.0, 1.0);
            let r = g * 0.62 * (0.08 + 0.92 * t);
            if ((x - ccx).powi(2) + (y - ccy).powi(2)).sqrt() < r { fg } else { PAPER }
        }
        Pattern::Bands => {
            let n = 5 + (st.a * 6.0) as u64;
            // Uneven band heights: cumulative hashed weights
            let weights: Vec<f32> = (0..n).map(|i| 0.4 + unit(st.seed, 100 + i)).collect();
            let total: f32 = weights.iter().sum();
            let mut acc = 0.0;
            let v = y / h * total;
            for (i, wgt) in weights.iter().enumerate() {
                acc += wgt;
                if v < acc {
                    // A hairline of paper between bands keeps them crisp on e-ink
                    if acc - v < 0.03 * total / n as f32 {
                        return PAPER;
                    }
                    return [fg, DARK, MID, LIGHT, PAPER][(mix(st.seed ^ (i as u64 + 7)) % 5) as usize];
                }
            }
            PAPER
        }
        Pattern::Tiles => {
            let cols = 3.0;
            let tw = w / cols;
            let (tx, ty) = ((x / tw).floor(), (y / tw).floor());
            let (lx, ly) = (x - tx * tw, y - ty * tw);
            let k = mix(st.seed ^ ((tx as u64) << 8 | ty as u64));
            let bg = if k & 1 == 0 { PAPER } else { LIGHT };
            let fgc = if (k >> 1) & 3 == 0 { MID } else { fg };
            let inside = match (k >> 3) % 5 {
                // Quarter circle from one corner
                0 => {
                    let (cx, cy) = (if (k >> 6) & 1 == 0 { 0.0 } else { tw }, if (k >> 7) & 1 == 0 { 0.0 } else { tw });
                    ((lx - cx).powi(2) + (ly - cy).powi(2)).sqrt() < tw
                }
                // Half circle on one edge
                1 => {
                    let cy = if (k >> 6) & 1 == 0 { 0.0 } else { tw };
                    ((lx - tw / 2.0).powi(2) + (ly - cy).powi(2)).sqrt() < tw / 2.0
                }
                // Full circle
                2 => ((lx - tw / 2.0).powi(2) + (ly - tw / 2.0).powi(2)).sqrt() < tw * 0.38,
                // Diagonal half
                3 => if (k >> 6) & 1 == 0 { lx > ly } else { lx + ly < tw },
                _ => false,
            };
            if inside { fgc } else { bg }
        }
        Pattern::Rays => {
            let (cx, cy) = (w * (0.1 + 0.8 * st.a), if st.b < 0.5 { h * 1.02 } else { -h * 0.02 });
            let ang = (y - cy).atan2(x - cx);
            let n = 14.0 + 16.0 * st.c;
            let sector = ((ang + PI) / (2.0 * PI) * n * 2.0) as i32;
            if sector % 2 == 0 { fg } else { PAPER }
        }
    }
}

/// Greedy wrap without ellipsis; None when a single word is wider than `max_w`.
fn wrap(font: &fontdue::Font, text: &str, px: f32, max_w: i32) -> Option<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if Framebuffer::measure_text(font, word, px, 0.0) > max_w {
            return None;
        }
        let trial = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if Framebuffer::measure_text(font, &trial, px, 0.0) <= max_w {
            cur = trial;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    Some(lines)
}

/// Paint a generated cover into `r`. Small covers (list rows) get the pattern and a monogram;
/// larger ones get a label panel with the title and author. `reserve_bottom` keeps the panel
/// clear of anything drawn over the cover's foot (the sleep screen's caption).
pub fn draw(fb: &mut Framebuffer, fonts: &Fonts, title: &str, author: &str, r: Rect, reserve_bottom: i32) {
    let st = style_for(title, author);
    let (w, h) = (r.w as f32, r.h as f32);
    let s = w / 200.0;
    for py in 0..r.h {
        for px in 0..r.w {
            let v = pattern_px(&st, px as f32 + 0.5, py as f32 + 0.5, w, h, s);
            fb.set_px(r.x + px, r.y + py, v);
        }
    }

    let (label_bg, label_fg) = if st.label_ink { (INK, PAPER) } else { (PAPER, INK) };

    if r.w < 120 {
        let mono = title
            .chars()
            .find(|c| c.is_alphanumeric())
            .unwrap_or('K')
            .to_uppercase()
            .to_string();
        let side = (w * 0.62) as i32;
        let sq = Rect::new(r.x + (r.w - side) / 2, r.y + (r.h - side) / 2, side, side);
        fb.fill_rect(sq, label_bg);
        fb.stroke_rounded_rect(sq, 0, 2, INK);
        fb.draw_text_centered(&fonts.serif_bold, &mono, sq, side as f32 * 0.62, label_fg, 0.0);
        fb.stroke_rounded_rect(r, 0, 1, INK);
        return;
    }

    // Label panel inset from the edges, at the top or bottom of the cover, sized to its text
    let m = (w * 0.08) as i32;
    let pad = (w * 0.07) as i32;
    let inner_w = r.w - 2 * m - 2 * pad;

    // Author in spaced capitals, shrunk until the whole name fits
    let caps = author.to_uppercase();
    let mut author_px = (w * 0.058).clamp(11.0, 44.0);
    while author_px > 8.0 && Framebuffer::measure_text(&fonts.serif, &caps, author_px, author_px * 0.14) > inner_w {
        author_px -= 0.5;
    }
    let track = author_px * 0.14;
    let author_h = (author_px * 2.6) as i32;

    // Largest title size whose wrapped lines fit, up to four lines
    let max_room = (h * 0.44) as i32 - 2 * pad - author_h;
    let mut px = (w * 0.14).min(150.0);
    let mut lines = vec![title.to_string()];
    while px > 10.0 {
        if let Some(l) = wrap(&fonts.serif_bold, title, px, inner_w) {
            if l.len() <= 4 && (l.len() as f32 * px * 1.12) as i32 <= max_room {
                lines = l;
                break;
            }
        }
        px -= 1.0;
    }
    let step = (px * 1.12) as i32;
    let block = lines.len() as i32 * step;
    let panel_h = 2 * pad + block + author_h;
    let panel_y = if st.label_top { r.y + m } else { r.y + r.h - m.max(reserve_bottom) - panel_h };
    let panel = Rect::new(r.x + m, panel_y, r.w - 2 * m, panel_h);
    fb.fill_rect(panel, label_bg);
    fb.stroke_rounded_rect(panel, 0, (2.0 * s).max(2.0) as i32, INK);

    let mut base = panel.y + pad + (px * 0.86) as i32;
    for line in &lines {
        let lw = Framebuffer::measure_text(&fonts.serif_bold, line, px, 0.0);
        fb.draw_text(&fonts.serif_bold, line, panel.x + (panel.w - lw) / 2, base, px, label_fg, 0.0, None);
        base += step;
    }

    // Short rule, then the author
    let rule_y = panel.y + pad + block + (author_px * 0.5) as i32;
    let rule_w = (w * 0.16) as i32;
    fb.fill_rect(Rect::new(panel.x + (panel.w - rule_w) / 2, rule_y, rule_w, (1.5 * s).max(1.0) as i32), label_fg);
    let aw = Framebuffer::measure_text(&fonts.serif, &caps, author_px, track);
    fb.draw_text(&fonts.serif, &caps, panel.x + (panel.w - aw) / 2, rule_y + (author_px * 1.75) as i32, author_px, label_fg, track, None);

    fb.stroke_rounded_rect(r, 0, 1, INK);
}

/// The same book seen from the side: its cover's pattern behind a label with the title.
pub fn draw_spine(fb: &mut Framebuffer, fonts: &Fonts, title: &str, author: &str, r: Rect) {
    let st = style_for(title, author);
    let (w, h) = (r.w as f32, r.h as f32);
    for py in 0..r.h {
        for px in 0..r.w {
            let v = pattern_px(&st, px as f32 + 0.5, py as f32 + 0.5, w, h, 0.8);
            fb.set_px(r.x + px, r.y + py, v);
        }
    }
    let (bg, fg) = if st.label_ink { (INK, PAPER) } else { (PAPER, INK) };
    let px = (w * 0.5).clamp(18.0, 32.0);
    let need = Framebuffer::measure_text(&fonts.serif_bold, title, px, 0.0) + 28;
    let label_h = need.clamp(r.h * 2 / 5, r.h - 56);
    let label = Rect::new(r.x, r.y + if st.label_top { 24 } else { (r.h - label_h) / 2 }, r.w, label_h);
    fb.fill_rect(label, bg);
    fb.hline(label.x, label.y, label.w, 2, INK);
    fb.hline(label.x, label.y + label.h - 2, label.w, 2, INK);
    let start = label.y + 14 + (label_h - need).max(0) / 2;
    fb.draw_text_down(&fonts.serif_bold, title, r.x + r.w / 2 - (px * 0.33) as i32, start, px, fg, label_h - 24);
    fb.stroke_rounded_rect(r, 0, 2, INK);
}
