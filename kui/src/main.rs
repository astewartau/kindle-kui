mod bt;
mod btsheet;
mod covers;
mod fb;
mod game;
mod gencover;
mod input;
mod menu;
mod notes;
mod pages;
mod stats;
mod shelves;
mod sys;

use btsheet::{BtTap, BtUi};
use fb::{Fonts, Framebuffer, Rect, RefreshMode, SCREEN_H, SCREEN_W};
use game::Game;
use input::{TouchEvent, TouchInput};
use pages::{Page, PageTap, Pages};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use stats::ReadingStats;
use sys::{Book, Highlight, NetDetails, SortMode, SysStatus, TextSize, FL_MAX_LEVEL};

static RUNNING: AtomicBool = AtomicBool::new(true);

extern "C" fn handle_signal(_: libc::c_int) {
    RUNNING.store(false, Ordering::SeqCst);
}

// Monochrome e-ink palette (Y8: 0 = pure black, 255 = pure white).
// Shapes are black fill (primary), black outline (secondary) or plain text; grey is for text only.
const PAPER: u8 = 255;
const HAIRLINE: u8 = 198;
const MUTED: u8 = 112;
const SUBTLE: u8 = 64;
const INK: u8 = 0;

// Print-like corners: barely rounded containers (sheets, tiles) and controls (buttons, rows)
const R_CARD: i32 = 6;
const R_CTRL: i32 = 4;

const MARGIN: i32 = 64;
const CONTENT_W: i32 = SCREEN_W as i32 - MARGIN * 2; // 1108

// Vertical bands of the home screen
const STATUS_H: i32 = 150; // masthead, ending in a double rule
const LIB_TOP: i32 = 478;
const LIB_BOTTOM_QUOTE: i32 = 1416;
const LIB_BOTTOM_FULL: i32 = 1612;
const ROWS_TOP: i32 = 562;
const QUOTE_TOP: i32 = 1424;

const LIST_PER_PAGE_QUOTE: usize = 6;
const LIST_PER_PAGE_FULL: usize = 7;
const GRID_PER_PAGE: usize = 6;
const LIST_ROW_H_QUOTE: i32 = 128;
const LIST_ROW_H_FULL: i32 = 134;
const PAGER_Y_QUOTE: i32 = 1344;
const PAGER_Y_FULL: i32 = 1524;
const HERO_COVER_W: u32 = 152;
const HERO_COVER_H: u32 = 224;
const LIST_COVER_W: u32 = 72;
const LIST_COVER_H: u32 = 102;
const GRID_COVER_W: u32 = 200;
const GRID_COVER_H: u32 = 266;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    List,
    Grid,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    None,
    Light,
    Wifi,
    Bluetooth,
    Settings,
    Stats,
    Details,
    Page,
    Menu,
}

/// A book opened with a long press, with what the details sheet shows about it.
struct Details {
    book: Book,
    info: covers::BookDetails,
    size_bytes: u64,
    notes: Vec<notes::Note>,
    confirm_remove: bool,
}

impl Details {
    fn load(book: &Book) -> Self {
        Self {
            book: book.clone(),
            info: covers::load_book_details(&book.path),
            size_bytes: std::fs::metadata(&book.path).map(|m| m.len()).unwrap_or(0),
            notes: notes::book_notes(&book.path),
            confirm_remove: false,
        }
    }
}

/// Reading data and the sheets that show it.
struct ReadingView<'a> {
    stats: &'a ReadingStats,
    goal: u32,
    daily: u32,
    details: Option<&'a Details>,
    menu: Option<&'a menu::BookMenu>,
    bt: &'a BtUi,
    game: &'a Game,
    pages: &'a Pages,
    quotes: &'a [Highlight],
    chapter: Option<&'a sys::ChapterLeft>,
    shelf: &'a shelves::ShelfView,
}

struct Layout {
    clock_rect: Rect,
    ring_btn: Rect,
    light_btn: Rect,
    wifi_btn: Rect,
    bt_btn: Rect,
    settings_btn: Rect,
    hero_card: Rect,
    stats_link: Rect,
    sort_btn: Rect,
    view_list_btn: Rect,
    view_grid_btn: Rect,
    prev_btn: Option<Rect>,
    next_btn: Option<Rect>,
    book_hits: Vec<(Rect, usize)>,
    has_quote: bool,
    text_size: TextSize,
    quote_header_rect: Rect,
    quote_body_rect: Rect,
    // Light overlay sheet
    light_sheet: Rect,
    light_done: Rect,
    bright_minus: Rect,
    bright_plus: Rect,
    bright_bar: Rect,
    warm_minus: Rect,
    warm_plus: Rect,
    warm_bar: Rect,
    light_presets: [(Rect, &'static str, i32, i32); 4],
    // Settings overlay sheet
    settings_sheet: Rect,
    settings_done: Rect,
    size_btns: [(Rect, &'static str, TextSize); 3],
    sleep_cover_btn: Rect,
    sleep_wall_btn: Rect,
    refresh_btn: Rect,
    stock_btn: Rect,
}

/// Wi-Fi & Security sheet geometry; it hangs from the Wi-Fi button and shrinks to fit its rows.
struct WifiLayout {
    sheet: Rect,
    done: Rect,
    wifi_row: Rect,
    net_rows: Vec<Rect>,
    net_end: i32,
    ssh_row: Rect,
    ts_row: Rect,
    usb_y: i32,
    sec_box: Rect,
}

fn lib_bottom(has_quote: bool) -> i32 {
    if has_quote { LIB_BOTTOM_QUOTE } else { LIB_BOTTOM_FULL }
}

fn lib_rect(has_quote: bool) -> Rect {
    Rect::new(0, LIB_TOP, SCREEN_W as i32, lib_bottom(has_quote) - LIB_TOP)
}

fn list_row_h(has_quote: bool, ts: TextSize) -> i32 {
    match (ts, has_quote) {
        (TextSize::Standard, true) => LIST_ROW_H_QUOTE,
        (TextSize::Standard, false) => LIST_ROW_H_FULL,
        (TextSize::Large, true) => 152,
        (TextSize::Large, false) => 158,
        (TextSize::ExtraLarge, true) => 188,
        (TextSize::ExtraLarge, false) => 190,
    }
}

fn per_page(view: ViewMode, has_quote: bool, ts: TextSize) -> usize {
    match view {
        ViewMode::Grid => GRID_PER_PAGE,
        ViewMode::List => match (ts, has_quote) {
            (TextSize::Standard, true) => LIST_PER_PAGE_QUOTE,
            (TextSize::Standard, false) => LIST_PER_PAGE_FULL,
            (TextSize::Large, true) => 5,
            (TextSize::Large, false) => 6,
            (TextSize::ExtraLarge, true) => 4,
            (TextSize::ExtraLarge, false) => 5,
        },
    }
}

fn page_count(total_books: usize, view: ViewMode, has_quote: bool, ts: TextSize) -> usize {
    let n = per_page(view, has_quote, ts);
    (total_books + n - 1) / n
}

/// Snap a dropdown sheet bottom cleanly to the next library row divider when close
/// so no half-sliced book cover peeks out underneath.
fn snap_sheet_bottom(raw_bottom: i32, has_quote: bool, ts: TextSize) -> i32 {
    let row_h = list_row_h(has_quote, ts);
    for k in 1..=7 {
        let div_y = ROWS_TOP + k * row_h - 8;
        if div_y >= raw_bottom {
            if div_y - raw_bottom <= row_h - 24 {
                return div_y;
            }
            break;
        }
    }
    raw_bottom
}

/// Slider bars are thin; accept taps in a taller band around them.
fn bar_hit(bar: Rect) -> Rect {
    Rect::new(bar.x, bar.y - 22, bar.w, bar.h + 44)
}

fn list_cover_dims(ts: TextSize) -> (u32, u32) {
    match ts {
        TextSize::Standard => (LIST_COVER_W, LIST_COVER_H),
        TextSize::Large => (84, 118),
        TextSize::ExtraLarge => (96, 136),
    }
}

fn grid_cover_dims(ts: TextSize) -> (u32, u32) {
    match ts {
        TextSize::Standard => (GRID_COVER_W, GRID_COVER_H),
        TextSize::Large => (182, 242),
        TextSize::ExtraLarge => (164, 218),
    }
}

fn compute_layout(
    total_books: usize,
    page: usize,
    view: ViewMode,
    has_quote: bool,
    text_size: TextSize,
) -> Layout {
    // Tapping the clock triggers a quick full-screen de-ghost flash
    let clock_rect = Rect::new(MARGIN - 8, 24, 380, 100);
    // Masthead right ear: [Light] | [Bluetooth] | [Wi-Fi] | [Settings] | 94% [battery]
    let settings_btn = Rect::new(MARGIN + CONTENT_W - 188 - 76, 26, 76, 92);
    let wifi_btn = Rect::new(settings_btn.x - 14 - 76, 26, 76, 92);
    let bt_btn = Rect::new(wifi_btn.x - 14 - 76, 26, 76, 92);
    let light_btn = Rect::new(bt_btn.x - 14 - 76, 26, 76, 92);

    // The day's goal ring, between the date and the light
    let ring_btn = Rect::new(light_btn.x - 84, 26, 76, 92);

    // Lead story: the whole band opens the current book
    let hero_card = Rect::new(MARGIN, 208, CONTENT_W, 248);
    // "Your reading ›" at the right end of the Continue Reading rule opens the stats sheet
    let stats_link = Rect::new(MARGIN + CONTENT_W - 300, 152, 300, 54);

    // Library header controls, drawn as type; generous invisible hit areas
    let ctrl_y = 486;
    let ctrl_h = 64;
    let view_grid_btn = Rect::new(MARGIN + CONTENT_W - 102, ctrl_y, 102, ctrl_h);
    let view_list_btn = Rect::new(view_grid_btn.x - 102, ctrl_y, 102, ctrl_h);
    let sort_btn = Rect::new(view_list_btn.x - 16 - 200, ctrl_y, 200, ctrl_h);

    let quote_header_rect = Rect::new(MARGIN, QUOTE_TOP, CONTENT_W, 44);
    let quote_body_rect = Rect::new(MARGIN, QUOTE_TOP + 44, CONTENT_W, SCREEN_H as i32 - QUOTE_TOP - 56);

    // Large Previous / Next buttons under the shelf
    let pages = page_count(total_books, view, has_quote, text_size);
    let pager_y = if has_quote || view == ViewMode::Grid { PAGER_Y_QUOTE } else { PAGER_Y_FULL };
    let (prev_btn, next_btn) = if pages > 1 {
        (
            Some(Rect::new(MARGIN, pager_y, 320, 64)),
            Some(Rect::new(MARGIN + CONTENT_W - 320, pager_y, 320, 64)),
        )
    } else {
        (None, None)
    };

    // Book hit regions (List vs 3x2 Grid)
    let mut book_hits = Vec::new();
    let pp = per_page(view, has_quote, text_size);
    let start = page * pp;
    let end = (start + pp).min(total_books);
    match view {
        ViewMode::List => {
            let row_h = list_row_h(has_quote, text_size);
            for (slot, idx) in (start..end).enumerate() {
                let y = ROWS_TOP + slot as i32 * row_h;
                book_hits.push((Rect::new(MARGIN, y, CONTENT_W, row_h - 6), idx));
            }
        }
        ViewMode::Grid => {
            let col_gap = 34;
            let cell_w = (CONTENT_W - col_gap * 2) / 3; // 346
            let cell_h = 378;
            let row_gap = 18;
            for (slot, idx) in (start..end).enumerate() {
                let col = (slot % 3) as i32;
                let row = (slot / 3) as i32;
                let x = MARGIN + col * (cell_w + col_gap);
                let y = ROWS_TOP + row * (cell_h + row_gap);
                book_hits.push((Rect::new(x, y, cell_w, cell_h), idx));
            }
        }
    }

    // Light sheet hangs cleanly from the Light button, snapped to a row divider
    let y0 = STATUS_H + 6;
    let light_bottom = snap_sheet_bottom(y0 + 524, has_quote, text_size);
    let light_sheet = Rect::new(MARGIN, y0, CONTENT_W, light_bottom - y0);
    let lx = light_sheet.x + 40;
    let lw = light_sheet.w - 80;
    let light_done = Rect::new(light_sheet.x + light_sheet.w - 156, light_sheet.y + 24, 116, 52);

    let bright_minus = Rect::new(lx, light_sheet.y + 138, 76, 76);
    let bright_plus = Rect::new(lx + lw - 76, light_sheet.y + 138, 76, 76);
    let bright_bar = Rect::new(lx + 98, light_sheet.y + 156, lw - 196, 40);

    let warm_minus = Rect::new(lx, light_sheet.y + 276, 76, 76);
    let warm_plus = Rect::new(lx + lw - 76, light_sheet.y + 276, 76, 76);
    let warm_bar = Rect::new(lx + 98, light_sheet.y + 294, lw - 196, 40);

    let pgap = 18;
    let pw = (lw - pgap * 3) / 4;
    let ph = 78;
    let py = light_sheet.y + light_sheet.h - ph - 26;
    let light_presets = [
        (Rect::new(lx, py, pw, ph), "Off", 0, 0),
        (Rect::new(lx + (pw + pgap), py, pw, ph), "Day", 12, 0),
        (Rect::new(lx + (pw + pgap) * 2, py, pw, ph), "Warm", 12, 12),
        (Rect::new(lx + (pw + pgap) * 3, py, pw, ph), "Night", 6, 18),
    ];

    // Settings sheet hangs from the Settings gear button: Text size, Sleep screen, and Quick Actions
    let sx = MARGIN + 40;
    let sw = CONTENT_W - 80;
    let settings_done = Rect::new(MARGIN + CONTENT_W - 156, y0 + 24, 116, 52);
    let sz_y = y0 + 156;
    let sz_gap = 20;
    let sz_w = (sw - sz_gap * 2) / 3;
    let size_btns = [
        (Rect::new(sx, sz_y, sz_w, 102), "Standard", TextSize::Standard),
        (Rect::new(sx + sz_w + sz_gap, sz_y, sz_w, 102), "Large", TextSize::Large),
        (Rect::new(sx + (sz_w + sz_gap) * 2, sz_y, sz_w, 102), "Extra Large", TextSize::ExtraLarge),
    ];
    let raw_s_bottom = y0 + 506;
    let s_bottom = snap_sheet_bottom(raw_s_bottom, has_quote, text_size);
    let fy = s_bottom - 76 - 26;
    let bw = (sw - 24) / 2;
    let refresh_btn = Rect::new(sx, fy, bw, 76);
    let stock_btn = Rect::new(sx + bw + 24, fy, bw, 76);
    let sl_top = sz_y + 102 + 18;
    let sl_bot = fy - 12;
    let sl_y = (sl_top + sl_bot) / 2 + 10;
    let sleep_cover_btn = Rect::new(sx + 270, sl_y - 38, 236, 62);
    let sleep_wall_btn = Rect::new(sleep_cover_btn.x + sleep_cover_btn.w + 28, sl_y - 38, 240, 62);
    let settings_sheet = Rect::new(MARGIN, y0, CONTENT_W, s_bottom - y0);

    Layout {
        clock_rect,
        light_btn,
        wifi_btn,
        bt_btn,
        settings_btn,
        hero_card,
        stats_link,
        ring_btn,
        sort_btn,
        view_list_btn,
        view_grid_btn,
        prev_btn,
        next_btn,
        book_hits,
        has_quote,
        text_size,
        quote_header_rect,
        quote_body_rect,
        light_sheet,
        light_done,
        bright_minus,
        bright_plus,
        bright_bar,
        warm_minus,
        warm_plus,
        warm_bar,
        light_presets,
        settings_sheet,
        settings_done,
        size_btns,
        sleep_cover_btn,
        sleep_wall_btn,
        refresh_btn,
        stock_btn,
    }
}

fn wifi_layout(net: &NetDetails, has_quote: bool, text_size: TextSize) -> WifiLayout {
    let y0 = STATUS_H + 6;
    let wx = MARGIN + 40;
    let ww = CONTENT_W - 80;
    let done = Rect::new(MARGIN + CONTENT_W - 156, y0 + 24, 116, 52);

    // Connection
    let wifi_row = Rect::new(wx, y0 + 156, ww, 84);
    let mut net_rows = Vec::new();
    let mut ny = y0 + 256;
    for _ in net.saved_networks.iter().take(3) {
        net_rows.push(Rect::new(wx, ny, ww, 64));
        ny += 76;
    }
    let net_end = if net_rows.is_empty() { ny + 48 } else { ny - 12 };

    // Access & security (clean & focused — Sleep & actions now live in Settings!)
    let ssh_row = Rect::new(wx, net_end + 76, ww, 84);
    let ts_row = Rect::new(wx, net_end + 172, ww, 84);
    let usb_y = net_end + 302;
    let sec_box = Rect::new(wx, net_end + 334, ww, 92);

    let raw_bottom = sec_box.y + sec_box.h + 32;
    let snapped_bottom = snap_sheet_bottom(raw_bottom, has_quote, text_size);
    let sheet = Rect::new(MARGIN, y0, CONTENT_W, snapped_bottom - y0);
    WifiLayout {
        sheet,
        done,
        wifi_row,
        net_rows,
        net_end,
        ssh_row,
        ts_row,
        usb_y,
        sec_box,
    }
}

/// Frontlight level (0..FL_MAX_LEVEL) as a percentage.
fn lvl_pct(lvl: i32) -> i32 {
    (lvl.clamp(0, FL_MAX_LEVEL) * 100 + FL_MAX_LEVEL / 2) / FL_MAX_LEVEL
}

fn draw_battery(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    right_x: i32,
    cy: i32,
    pct: i32,
    charging: bool,
    color: u8,
    px: f32,
) -> i32 {
    let bw = 52;
    let bh = 26;
    let bx = right_x - bw - 8;
    let by = cy - bh / 2;

    fb.stroke_rounded_rect(Rect::new(bx, by, bw, bh), 6, 3, color);
    fb.fill_rounded_rect(Rect::new(bx + bw, cy - 6, 6, 12), 2, color);

    let inner_w = ((bw - 10) * pct.clamp(0, 100)) / 100;
    if inner_w > 0 {
        fb.fill_rounded_rect(Rect::new(bx + 5, by + 5, inner_w, bh - 10), 3, color);
    }

    let label = if charging {
        format!("{pct}%+")
    } else {
        format!("{pct}%")
    };
    let lw = Framebuffer::measure_text(&fonts.serif, &label, px, 0.3);
    let lx = bx - lw - 12;
    fb.draw_text(&fonts.serif, &label, lx, cy + (px * 0.36) as i32, px, color, 0.3, None);
    lx
}

fn draw_wifi_icon(fb: &mut Framebuffer, cx: f32, cy: f32, enabled: bool, color: u8) {
    fb.fill_circle(cx as i32, cy as i32, 3, color);
    fb.draw_arc_aa(cx, cy, 8.0, -135.0, -45.0, 1.6, color);
    fb.draw_arc_aa(cx, cy, 14.0, -135.0, -45.0, 1.6, color);
    fb.draw_arc_aa(cx, cy, 20.0, -135.0, -45.0, 1.6, color);
    if !enabled {
        fb.draw_line_aa(cx - 14.0, cy - 20.0, cx + 14.0, cy + 2.0, 1.8, color);
    }
}

/// Signal bars from wifid's "n/m" (or bare 0..5) strength string.
fn signal_level(signal: Option<&str>) -> i32 {
    let Some(s) = signal else { return 0 };
    let (n, m) = match s.split_once('/') {
        Some((a, b)) => (a.trim().parse::<i32>().unwrap_or(0), b.trim().parse::<i32>().unwrap_or(5)),
        None => (s.trim().parse::<i32>().unwrap_or(0), 5),
    };
    ((n * 4 + m / 2) / m.max(1)).clamp(0, 4)
}

fn draw_signal_bars(fb: &mut Framebuffer, x: i32, bottom: i32, level: i32, color: u8) {
    for i in 0..4 {
        let h = 8 + i * 6;
        let r = Rect::new(x + i * 10, bottom - h, 6, h);
        if i < level {
            fb.fill_rect(r, color);
        } else {
            fb.stroke_rounded_rect(r, 0, 1, color);
        }
    }
}

/// Masthead control cell: underlined while its sheet is open, like the active List/Grid tab.
fn draw_ear_cell(fb: &mut Framebuffer, r: Rect, on: bool) -> u8 {
    fb.fill_rect(r, PAPER);
    if on {
        fb.fill_rect(Rect::new(r.x + 14, r.y + r.h - 20, r.w - 28, 3), INK);
    }
    INK
}

fn draw_wifi_button(fb: &mut Framebuffer, r: Rect, open: bool, wifi_enabled: bool) {
    let fg = draw_ear_cell(fb, r, open);
    let (cx, cy) = ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
    draw_wifi_icon(fb, cx, cy + 9.0, wifi_enabled, fg);
}

/// Sun icon sized to sit level with the Wi-Fi and battery glyphs.
/// Filled center indicates frontlight is currently on; hollow when off.
fn draw_light_button(fb: &mut Framebuffer, r: Rect, sheet_open: bool, lit: bool) {
    let fg = draw_ear_cell(fb, r, sheet_open);
    let (cx, cy) = ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
    if lit {
        fb.fill_circle(cx as i32, cy as i32, 8, fg);
    } else {
        fb.draw_arc_aa(cx, cy, 7.5, 0.0, 360.0, 1.7, fg);
    }
    for i in 0..8 {
        let a = (i as f32 * 45.0).to_radians();
        fb.draw_line_aa(cx + 12.5 * a.cos(), cy + 12.5 * a.sin(), cx + 17.0 * a.cos(), cy + 17.0 * a.sin(), 1.7, fg);
    }
}

/// Crisp mechanical gear icon for Settings (distinct from the detached-ray Sun icon).
fn draw_settings_button(fb: &mut Framebuffer, r: Rect, sheet_open: bool) {
    let fg = draw_ear_cell(fb, r, sheet_open);
    let (cx, cy) = ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
    // 8 stubby gear teeth attached to a solid ring with a crisp hollow axle hole
    for i in 0..8 {
        let a = (i as f32 * 45.0).to_radians();
        fb.draw_line_aa(cx + 9.5 * a.cos(), cy + 9.5 * a.sin(), cx + 15.5 * a.cos(), cy + 15.5 * a.sin(), 2.6, fg);
    }
    fb.fill_circle(cx as i32, cy as i32, 11, fg);
    fb.fill_circle(cx as i32, cy as i32, 6, PAPER);
}

/// Newspaper masthead: time and dateline on the left, [Light] | [Bluetooth] | [Wi-Fi] | [Settings] | Battery on the right.
fn draw_status_bar(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    layout: &Layout,
    st: &SysStatus,
    overlay: Overlay,
) {
    fb.fill_rect(Rect::new(0, 0, SCREEN_W as i32, STATUS_H + 2), PAPER);
    let us = layout.text_size.ui_scale();

    // Time set large (12-hour with quiet AM/PM), then a balanced hairline, then weekday over date
    let time_px = 58.0 * us;
    let (hhmm, ampm) = st.time_str.split_once('|').unwrap_or((st.time_str.as_str(), ""));
    let mut tx = fb.draw_text(&fonts.serif, hhmm, MARGIN - 2, 102, time_px, INK, 0.5, None);
    if !ampm.is_empty() {
        tx = fb.draw_text(&fonts.serif, &ampm.to_uppercase(), tx + 8, 102, 21.0 * us, SUBTLE, 2.0, None);
    }
    fb.fill_rect(Rect::new(tx + 24, 46, 1, 58), HAIRLINE);
    let (weekday, day_month) = st.date_str.split_once('|').unwrap_or((st.date_str.as_str(), ""));
    let day_month = day_month.trim_start_matches('0');
    fb.draw_text(&fonts.serif, &weekday.to_uppercase(), tx + 46, 66, 21.0 * us, INK, 3.6, None);
    // A long month shortens rather than run into the goal ring
    let room = layout.ring_btn.x - tx - 46;
    let short: String = match day_month.split_once(' ') {
        Some((d, m)) if Framebuffer::measure_text(&fonts.serif_italic, day_month, 29.0 * us, 0.0) > room => {
            format!("{d} {}", m.chars().take(3).collect::<String>())
        }
        _ => day_month.to_string(),
    };
    fb.draw_text(&fonts.serif_italic, &short, tx + 46, 102, 29.0 * us, SUBTLE, 0.0, Some(room));

    let ring = layout.ring_btn;
    pages::draw_goal_ring(fb, ring.x + ring.w / 2, ring.y + ring.h / 2, 23, game::ring());
    fb.fill_rect(Rect::new(layout.light_btn.x - 7, 48, 1, 48), HAIRLINE);
    draw_light_button(fb, layout.light_btn, overlay == Overlay::Light, st.brightness_lvl > 0);
    fb.fill_rect(Rect::new(layout.bt_btn.x - 7, 48, 1, 48), HAIRLINE);
    btsheet::draw_bt_button(fb, layout.bt_btn, overlay == Overlay::Bluetooth, st.bt_on);
    fb.fill_rect(Rect::new(layout.wifi_btn.x - 7, 48, 1, 48), HAIRLINE);
    draw_wifi_button(fb, layout.wifi_btn, overlay == Overlay::Wifi, st.wifi_enabled);
    fb.fill_rect(Rect::new(layout.settings_btn.x - 7, 48, 1, 48), HAIRLINE);
    draw_settings_button(fb, layout.settings_btn, overlay == Overlay::Settings);
    fb.fill_rect(Rect::new(layout.settings_btn.x + layout.settings_btn.w + 8, 48, 1, 48), HAIRLINE);
    draw_battery(
        fb,
        fonts,
        MARGIN + CONTENT_W,
        layout.settings_btn.y + layout.settings_btn.h / 2,
        st.battery_pct,
        st.charging,
        INK,
        27.0 * us.min(1.12),
    );

    fb.fill_rect(Rect::new(MARGIN, STATUS_H - 12, CONTENT_W, 3), INK);
    fb.fill_rect(Rect::new(MARGIN, STATUS_H - 5, CONTENT_W, 1), INK);
}

/// Section flag: spaced serif capitals followed by a hairline rule out to `right`.
fn draw_section_head(fb: &mut Framebuffer, fonts: &Fonts, label: &str, x: i32, baseline: i32, right: i32, px: f32) {
    let end = fb.draw_text(&fonts.serif_bold, label, x, baseline, px, INK, px * 0.16, None);
    if right - end > 40 {
        fb.fill_rect(Rect::new(end + 18, baseline - (px * 0.34) as i32, right - end - 18, 1), INK);
    }
}

fn draw_cover_box(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    book: Option<&Book>,
    r: Rect,
    big: bool,
) {
    // Subtle physical book offset shadow (gives covers quiet print depth on paper)
    let sh = if big { 4 } else { 2 };
    let rad = if big { 8 } else { 5 };
    fb.fill_rounded_rect(Rect::new(r.x + sh, r.y + sh, r.w, r.h), rad, HAIRLINE);

    if let Some(b) = book {
        if let Some(cov) = covers::load_cover(&b.path, r.w as u32, r.h as u32) {
            fb.blit_y8(r.x, r.y, cov.w, cov.h, &cov.pixels);
            // Crisp hairline border so white-background book covers stay defined
            fb.stroke_rounded_rect(r, 2, 1, MUTED);
            return;
        }
    }

    match book {
        Some(b) => gencover::draw(fb, fonts, &b.title, &b.author, r, 0),
        None => {
            fb.fill_rounded_rect(r, rad, INK);
            let mono_px = if big { 86.0 } else { 36.0 };
            fb.draw_text_centered(&fonts.serif_bold, "K", r, mono_px, PAPER, 0.0);
        }
    }
}

/// Greedy word wrap into at most `max_lines`; the last line is ellipsised if text remains.
fn wrap_text(font: &fontdue::Font, text: &str, px: f32, max_w: i32, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for w in text.split_whitespace() {
        let trial = if cur.is_empty() { w.to_string() } else { format!("{cur} {w}") };
        if Framebuffer::measure_text(font, &trial, px, 0.0) <= max_w || cur.is_empty() {
            cur = trial;
        } else {
            lines.push(std::mem::take(&mut cur));
            if lines.len() == max_lines {
                let last = lines.last_mut().unwrap();
                last.push_str(" ...");
                return lines;
            }
            cur = w.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// "Finished" with a crisp check mark and clean breathing space, left-aligned at (x, baseline).
fn draw_finished(fb: &mut Framebuffer, fonts: &Fonts, x: i32, baseline: i32, px: f32) {
    let s = px * 0.5;
    let (cx, cy) = (x as f32 + s * 0.6, baseline as f32 - px * 0.35);
    fb.draw_line_aa(cx - s * 0.5, cy, cx - s * 0.1, cy + s * 0.45, 1.6, INK);
    fb.draw_line_aa(cx - s * 0.1, cy + s * 0.45, cx + s * 0.7, cy - s * 0.55, 1.6, INK);
    fb.draw_text(&fonts.serif_italic, "Finished", x + (s * 2.3) as i32, baseline, px * 1.12, INK, 0.0, None);
}

fn finished_width(fonts: &Fonts, px: f32) -> i32 {
    (px * 1.15) as i32 + Framebuffer::measure_text(&fonts.serif_italic, "Finished", px * 1.12, 0.0)
}

fn draw_progress_bar(fb: &mut Framebuffer, x: i32, y: i32, w: i32, h: i32, pct: u8) {
    let rad = h / 2;
    fb.fill_rounded_rect(Rect::new(x, y, w, h), rad, PAPER);
    fb.stroke_rounded_rect(Rect::new(x, y, w, h), rad, 1, HAIRLINE);
    let fill = ((w as i32) * (pct.min(100) as i32)) / 100;
    if fill > 2 {
        fb.fill_rounded_rect(Rect::new(x, y, fill, h), rad, INK);
    }
}

/// Chevron pointing left (dir = -1) or right (dir = 1).
fn draw_chevron(fb: &mut Framebuffer, cx: f32, cy: f32, size: f32, dir: f32, stroke: f32, color: u8) {
    fb.draw_line_aa(cx - dir * size * 0.5, cy - size, cx + dir * size * 0.5, cy, stroke, color);
    fb.draw_line_aa(cx + dir * size * 0.5, cy, cx - dir * size * 0.5, cy + size, stroke, color);
}

/// Italic link set as type with a trailing chevron, right-aligned in `r`; returns its left edge.
fn draw_link_right(fb: &mut Framebuffer, fonts: &Fonts, r: Rect, label: &str, baseline: i32, px: f32) -> i32 {
    let w = Framebuffer::measure_text(&fonts.serif_italic, label, px, 0.0);
    let x = r.x + r.w - 22 - w;
    fb.draw_text(&fonts.serif_italic, label, x, baseline, px, INK, 0.0, None);
    draw_chevron(fb, (r.x + r.w - 8) as f32, (baseline - (px * 0.34) as i32) as f32, px * 0.27, 1.0, 1.6, INK);
    x
}

fn draw_hero_card(fb: &mut Framebuffer, fonts: &Fonts, layout: &Layout, recent: Option<&Book>, time_left: Option<u32>, target: Option<&str>) {
    let ts = layout.text_size;
    let us = ts.ui_scale();
    let link_x = draw_link_right(fb, fonts, layout.stats_link, "Your reading", 190, 23.0 * us);
    draw_section_head(fb, fonts, "CONTINUE READING", MARGIN, 190, link_x - 8, 21.0 * us);

    // Lead story: editorial typography + noble hardcover cover + proportional hairline progress
    let card = layout.hero_card;
    let cover_rect = Rect::new(card.x, card.y + 12, HERO_COVER_W as i32, HERO_COVER_H as i32);
    draw_cover_box(fb, fonts, recent, cover_rect, true);

    let text_x = cover_rect.x + cover_rect.w + 42;
    let text_w = card.x + card.w - text_x;

    let (title_px, line_step) = match ts {
        TextSize::Standard => (52.0, 56),
        TextSize::Large => (58.0, 62),
        TextSize::ExtraLarge => (64.0, 66),
    };

    let Some(book) = recent else {
        fb.draw_text(&fonts.serif_bold, "Your Library", text_x, card.y + 92, title_px, INK, 0.0, Some(text_w));
        fb.draw_text(&fonts.serif_italic, "Add books to documents/Books over USB", text_x, card.y + 148, 28.0 * us, SUBTLE, 0.0, Some(text_w));
        return;
    };

    // Wrap long book titles cleanly up to 2 lines
    let title_lines = wrap_text(&fonts.serif_bold, &book.title, title_px, text_w - 8, 2);
    let mut y = if title_lines.len() > 1 { card.y + 58 } else { card.y + 72 };
    for line in &title_lines {
        fb.draw_text(&fonts.serif_bold, line, text_x, y, title_px, INK, 0.0, Some(text_w));
        y += line_step;
    }

    let author_y = y - 12;
    let dek = match book.series_label() {
        Some(ser) => format!("{}  ·  {}", book.author, ser),
        None => book.author.clone(),
    };
    fb.draw_text(&fonts.serif_italic, &dek, text_x, author_y, 29.0 * us, SUBTLE, 0.0, Some(text_w));

    let prog_y = (author_y + 26).min(card.y + 186);
    if book.is_finished() {
        draw_finished(fb, fonts, text_x, prog_y + 12, 23.0 * us);
    } else if let Some(pct) = book.progress_pct {
        let bar_w = if time_left.is_some() { 220 } else { 340 }.min(text_w - 170);
        draw_progress_bar(fb, text_x, prog_y, bar_w, 6, pct);
        let p_str = match time_left {
            Some(secs) => format!("{pct}%  ·  about {} left", stats::fmt_dur(secs)),
            None => format!("{pct}% read"),
        };
        let p_x = text_x + bar_w + 18;
        fb.draw_text(&fonts.serif, &p_str, p_x, prog_y + 10, 24.0 * us, SUBTLE, 0.2, Some(card.x + card.w - p_x));
    }

    let cue_y = (prog_y + 52).min(card.y + 236);
    let cue = "Continue reading";
    let cue_px = 26.0 * us;
    let cw = fb.draw_text(&fonts.serif_italic, cue, text_x, cue_y, cue_px, INK, 0.0, None);
    draw_chevron(fb, (cw + 16) as f32, (cue_y - (cue_px * 0.34) as i32) as f32, 7.5 * us, 1.0, 1.8, INK);
    if let Some(t) = target {
        let tx = cw + 44;
        fb.fill_rect(Rect::new(tx - 10, cue_y - (cue_px * 0.74) as i32, 1, (cue_px * 0.9) as i32), HAIRLINE);
        fb.draw_text(&fonts.serif, t, tx + 8, cue_y, 24.0 * us, SUBTLE, 0.0, Some(card.x + card.w - tx - 8));
    }
}

/// Tonight's target: the end of this chapter, or what is left of today's goal.
fn tonight(recent: Option<&Book>, rv: &ReadingView) -> Option<String> {
    let book = recent.filter(|b| !b.is_finished())?;
    if let Some(c) = rv.chapter.filter(|c| c.path == book.path && c.secs < 7200) {
        let name = if c.title.chars().all(|c| c.is_ascii_digit()) { format!("Chapter {}", c.title) } else { c.title.clone() };
        return Some(format!("{} to finish {name}", stats::fmt_dur(c.secs.max(60))));
    }
    let left = (rv.daily * 60).checked_sub(rv.stats.secs_on(rv.stats.today)).filter(|s| *s >= 60)?;
    Some(format!("{} to today's goal", stats::fmt_dur(left)))
}

/// An action set as type, no box: bold for the main one (Done), italic otherwise.
/// The whole rect stays the tap target.
fn draw_action(fb: &mut Framebuffer, fonts: &Fonts, r: Rect, label: &str, strong: bool, px: f32) {
    fb.fill_rect(r, PAPER);
    let font = if strong { &fonts.serif_bold } else { &fonts.serif_italic };
    fb.draw_text_centered(font, label, r, px, INK, 0.0);
}

/// Spaced capitals, e.g. format badges and attributions.
fn draw_caps(fb: &mut Framebuffer, fonts: &Fonts, text: &str, x: i32, baseline: i32, px: f32, color: u8) -> i32 {
    fb.draw_text(&fonts.serif, &text.to_uppercase(), x, baseline, px, color, px * 0.12, None)
}

fn caps_width(fonts: &Fonts, text: &str, px: f32) -> i32 {
    Framebuffer::measure_text(&fonts.serif, &text.to_uppercase(), px, px * 0.12)
}

/// The shelf tabs along the library's head, as (hit area, shelf, label x, name size, count size).
fn shelf_tabs(fonts: &Fonts, layout: &Layout, sv: &shelves::ShelfView) -> Vec<(Rect, shelves::Shelf, i32, f32, f32)> {
    let us = layout.text_size.ui_scale();
    let room = layout.sort_btn.x - 24 - MARGIN;
    let gap = 30;
    let width = |k: f32| -> Vec<i32> {
        shelves::SHELVES
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let font = if *s == sv.shelf { &fonts.serif_bold } else { &fonts.serif };
                Framebuffer::measure_text(font, s.label(), 26.0 * us * k, 0.0)
                    + 8
                    + Framebuffer::measure_text(&fonts.serif, &sv.counts[i].to_string(), 21.0 * us * k, 0.0)
            })
            .collect()
    };
    // Shrink the type if the four don't fit beside the sort
    let mut k = 1.0;
    let mut ws = width(k);
    let total = |ws: &[i32]| ws.iter().sum::<i32>() + gap * 3;
    if total(&ws) > room {
        k = room as f32 / total(&ws) as f32;
        ws = width(k);
    }
    let mut x = MARGIN;
    let y = layout.sort_btn.y;
    shelves::SHELVES
        .iter()
        .zip(ws)
        .map(|(s, w)| {
            let r = Rect::new(x - gap / 2, y, w + gap, layout.sort_btn.h);
            let at = x;
            x += w + gap;
            (r, *s, at, 26.0 * us * k, 21.0 * us * k)
        })
        .collect()
}

fn draw_library(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    layout: &Layout,
    sv: &shelves::ShelfView,
    recent: Option<&Book>,
    page: usize,
    sort: SortMode,
    view: ViewMode,
) {
    fb.fill_rect(lib_rect(layout.has_quote), PAPER);
    let books = &sv.books[..];
    let ts = layout.text_size;
    let s = ts.scale();
    let us = ts.ui_scale();

    let pages = page_count(books.len(), view, layout.has_quote, ts);
    let ctrl_base = layout.sort_btn.y + 42;

    // Shelves as type, like List | Grid: the one on show bold and underlined, each with its count
    for (i, (_, shelf, x, px, cpx)) in shelf_tabs(fonts, layout, sv).into_iter().enumerate() {
        let on = shelf == sv.shelf;
        let font = if on { &fonts.serif_bold } else { &fonts.serif };
        let w = Framebuffer::measure_text(font, shelf.label(), px, 0.0);
        fb.draw_text(font, shelf.label(), x, ctrl_base, px, if on { INK } else { SUBTLE }, 0.0, None);
        fb.draw_text(&fonts.serif, &sv.counts[i].to_string(), x + w + 8, ctrl_base, cpx, MUTED, 0.0, None);
        if on {
            fb.fill_rect(Rect::new(x, ctrl_base + 8, w, 3), INK);
        }
    }

    // Sort: "Recent" with a small caret; tap cycles
    let ctrl_px = 26.0 * us;
    let sb = layout.sort_btn;
    let label = sort.label();
    let lw = Framebuffer::measure_text(&fonts.serif_bold, label, ctrl_px, 0.0);
    let sx = sb.x + sb.w - 26 - lw;
    fb.fill_rect(Rect::new(sx - 22, ctrl_base - 24, 1, 28), HAIRLINE);
    fb.draw_text(&fonts.serif_bold, label, sx, ctrl_base, ctrl_px, INK, 0.0, None);
    let cx = sb.x + sb.w - 10;
    fb.fill_triangle((cx - 8, ctrl_base - 14), (cx + 8, ctrl_base - 14), (cx, ctrl_base - 5), INK);

    // List | Grid as type: the active one bold and underlined
    let list_on = view == ViewMode::List;
    for (r, name, on) in [(layout.view_list_btn, "List", list_on), (layout.view_grid_btn, "Grid", !list_on)] {
        let font = if on { &fonts.serif_bold } else { &fonts.serif };
        let w = Framebuffer::measure_text(font, name, ctrl_px, 0.0);
        let x = r.x + (r.w - w) / 2;
        fb.draw_text(font, name, x, ctrl_base, ctrl_px, if on { INK } else { MUTED }, 0.0, None);
        if on {
            fb.fill_rect(Rect::new(x, ctrl_base + 8, w, 3), INK);
        }
    }
    fb.fill_rect(Rect::new(layout.view_grid_btn.x, ctrl_base - 24, 1, 28), HAIRLINE);

    if books.is_empty() {
        let msg = if sv.shelf == shelves::Shelf::All && recent.is_some() {
            "Your current book is above — add more books to build your shelf."
        } else {
            sv.shelf.empty_note()
        };
        for (i, line) in wrap_text(&fonts.serif_italic, msg, 28.0 * us, CONTENT_W, 3).iter().enumerate() {
            fb.draw_text(&fonts.serif_italic, line, MARGIN, ROWS_TOP + 64 + i as i32 * (40.0 * us) as i32, 28.0 * us, MUTED, 0.0, Some(CONTENT_W));
        }
        return;
    }

    match view {
        ViewMode::List => {
            let (cw, ch) = list_cover_dims(ts);
            let (title_px, sub_px, pct_px, fin_px, ty_off, sy_off, py_off, bar_h, status_y_off) = match ts {
                TextSize::Standard => (32.0, 24.0, 24.0, 20.0, 42, 76, 96, 4, 66),
                TextSize::Large => (38.0, 28.5, 28.0, 23.5, 52, 94, 118, 5, 78),
                TextSize::ExtraLarge => (44.0, 33.0, 32.0, 27.0, 64, 114, 144, 6, 96),
            };
            let right_col_w = (160.0 * s) as i32;
            for (i, &(row, idx)) in layout.book_hits.iter().enumerate() {
                let book = &books[idx];
                let cov_r = Rect::new(
                    row.x + 2,
                    row.y + (row.h - ch as i32) / 2,
                    cw as i32,
                    ch as i32,
                );
                draw_cover_box(fb, fonts, Some(book), cov_r, false);

                let text_x = cov_r.x + cov_r.w + 28;
                let text_w = row.x + row.w - text_x - right_col_w;

                fb.draw_text(
                    &fonts.serif_bold,
                    &book.title,
                    text_x,
                    row.y + ty_off,
                    title_px,
                    INK,
                    0.0,
                    Some(text_w),
                );
                let mut sub = match book.series_label() {
                    Some(ser) => format!("{}  ·  {}", book.author, ser),
                    None => book.author.clone(),
                };
                // Only mention format if it isn't a standard EPUB
                if !book.ext.eq_ignore_ascii_case("EPUB") && !book.ext.is_empty() {
                    sub.push_str(&format!("  ·  {}", book.ext));
                }
                fb.draw_text(
                    &fonts.serif_italic,
                    &sub,
                    text_x,
                    row.y + sy_off,
                    sub_px,
                    MUTED,
                    0.1,
                    Some(text_w),
                );

                // Table-of-contents rhythm: quiet progress bar under subtitle, clean right-aligned status
                if book.is_finished() {
                    let fw = finished_width(fonts, fin_px);
                    draw_finished(fb, fonts, row.x + row.w - fw - 4, row.y + status_y_off, fin_px);
                } else if let Some(pct) = book.progress_pct {
                    draw_progress_bar(fb, text_x, row.y + py_off, (180.0 * us) as i32, bar_h, pct);
                    let ps = format!("{pct}%");
                    let pw = Framebuffer::measure_text(&fonts.serif, &ps, pct_px, 0.3);
                    fb.draw_text(&fonts.serif, &ps, row.x + row.w - pw - 4, row.y + status_y_off, pct_px, SUBTLE, 0.3, None);
                }

                if i + 1 < layout.book_hits.len() {
                    fb.hline(text_x, row.y + row.h + 2, row.x + row.w - text_x, 1, HAIRLINE);
                }
            }
        }
        ViewMode::Grid => {
            let (gw, gh) = grid_cover_dims(ts);
            let (title_px, title_step, sub_px, pct_px, fin_px, first_off) = match ts {
                TextSize::Standard => (23.0, 27, 19.0, 19.0, 18.0, 30),
                TextSize::Large => (27.0, 32, 22.5, 22.0, 20.5, 32),
                TextSize::ExtraLarge => (31.0, 36, 25.5, 25.0, 23.0, 36),
            };
            for &(cell, idx) in &layout.book_hits {
                let book = &books[idx];
                let cov_x = cell.x + (cell.w - gw as i32) / 2;
                let cov_r = Rect::new(cov_x, cell.y + 4, gw as i32, gh as i32);
                draw_cover_box(fb, fonts, Some(book), cov_r, true);

                // Clean 2-line wrapped book title
                let tlines = wrap_text(&fonts.serif_bold, &book.title, title_px, cell.w - 16, 2);
                let mut ty = cov_r.y + cov_r.h + first_off;
                for line in &tlines {
                    let lw = Framebuffer::measure_text(&fonts.serif_bold, line, title_px, 0.0);
                    fb.draw_text(&fonts.serif_bold, line, cell.x + (cell.w - lw) / 2, ty, title_px, INK, 0.0, None);
                    ty += title_step;
                }

                let sub = book.series_label().unwrap_or_else(|| book.author.clone());
                let sw = Framebuffer::measure_text(&fonts.serif_italic, &sub, sub_px, 0.0).min(cell.w - 12);
                fb.draw_text(&fonts.serif_italic, &sub, cell.x + (cell.w - sw) / 2, ty - 2, sub_px, MUTED, 0.0, Some(cell.w - 12));

                let py = ty + 14;
                if book.is_finished() {
                    let fw = finished_width(fonts, fin_px);
                    draw_finished(fb, fonts, cell.x + (cell.w - fw) / 2, py + 12, fin_px);
                } else if let Some(pct) = book.progress_pct {
                    let ps = format!("{pct}%");
                    let pw = Framebuffer::measure_text(&fonts.serif, &ps, pct_px, 0.2);
                    let bw = 128;
                    let total_w = bw + 10 + pw;
                    let bx = cell.x + (cell.w - total_w) / 2;
                    draw_progress_bar(fb, bx, py + 2, bw, 4, pct);
                    fb.draw_text(&fonts.serif, &ps, bx + bw + 10, py + 10, pct_px, SUBTLE, 0.2, None);
                }
            }
        }
    }

    // Pager set as type: "‹ Previous page   Page 1 of 2   Next page ›"
    if pages > 1 {
        if let (Some(prev), Some(next)) = (layout.prev_btn, layout.next_btn) {
            let base = prev.y + 42;
            let p_px = 27.0 * us;
            let cap_px = 19.0 * us;
            fb.hline(MARGIN, prev.y - 2, CONTENT_W, 1, HAIRLINE);
            if page > 0 {
                draw_chevron(fb, (prev.x + 10) as f32, (base - 9) as f32, 9.0, -1.0, 1.8, INK);
                fb.draw_text(&fonts.serif_italic, "Previous page", prev.x + 30, base, p_px, INK, 0.0, None);
            }
            if page + 1 < pages {
                let w = Framebuffer::measure_text(&fonts.serif_italic, "Next page", p_px, 0.0);
                fb.draw_text(&fonts.serif_italic, "Next page", next.x + next.w - 30 - w, base, p_px, INK, 0.0, None);
                draw_chevron(fb, (next.x + next.w - 10) as f32, (base - 9) as f32, 9.0, 1.0, 1.8, INK);
            }
            let label = format!("Page {} of {}", page + 1, pages);
            let mid = Rect::new(prev.x + prev.w, prev.y, next.x - prev.x - prev.w, prev.h);
            let w = caps_width(fonts, &label, cap_px);
            draw_caps(fb, fonts, &label, mid.x + (mid.w - w) / 2, base - 2, cap_px, MUTED);
        }
    }
}

/// Footer pull quote (rotating daily, tap header to cycle) or quiet editorial colophon when no highlights exist.
fn draw_footer(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    layout: &Layout,
    quote: Option<&Highlight>,
    quote_pos: Option<(usize, usize)>,
    books: &[Book],
    recent: Option<&Book>,
    view: ViewMode,
) {
    let ts = layout.text_size;
    let us = ts.ui_scale();
    if !layout.has_quote {
        // List mode already expanded; Grid mode gets a quiet centered colophon
        if view == ViewMode::Grid {
            let all = books.iter().chain(recent.into_iter());
            let total = books.len() + recent.is_some() as usize;
            let mut in_prog = 0usize;
            let mut finished = 0usize;
            for b in all {
                match b.progress_pct {
                    _ if b.is_finished() => finished += 1,
                    Some(p) if p > 0 => in_prog += 1,
                    _ => {}
                }
            }
            let colophon = format!("{total} books  ·  {in_prog} in progress  ·  {finished} finished");
            let cpx = 19.0 * us;
            let cw = caps_width(fonts, &colophon, cpx);
            fb.hline(MARGIN + CONTENT_W / 2 - 120, 1492, 240, 1, HAIRLINE);
            draw_caps(fb, fonts, &colophon, (SCREEN_W as i32 - cw) / 2, 1536, cpx, MUTED);
        }
        return;
    }

    let r = layout.quote_header_rect;
    fb.fill_rect(Rect::new(0, r.y - 4, SCREEN_W as i32, SCREEN_H as i32 - r.y + 4), PAPER);
    let Some(q) = quote else { return };

    let hdr_px = 21.0 * us;
    let right_end = if let Some((idx, count)) = quote_pos.filter(|&(_, c)| c > 1) {
        let hint = format!("{} / {}  ›", idx + 1, count);
        let hw = Framebuffer::measure_text(&fonts.serif_italic, &hint, hdr_px, 0.0);
        fb.draw_text(&fonts.serif_italic, &hint, MARGIN + CONTENT_W - hw, r.y + 24, hdr_px, MUTED, 0.0, None);
        MARGIN + CONTENT_W - hw - 18
    } else {
        MARGIN + CONTENT_W
    };
    draw_section_head(fb, fonts, "FROM YOUR HIGHLIGHTS", MARGIN, r.y + 24, right_end, hdr_px);

    // Align opening curly quote cap-height cleanly with the first italic line
    fb.draw_text(&fonts.serif_bold, "\u{201C}", MARGIN - 2, r.y + 108, 86.0, INK, 0.0, None);

    let (q_px, q_step, max_lines, attr_px) = match ts {
        TextSize::Standard => (29.0, 39, 3, 18.0),
        TextSize::Large => (33.0, 44, 3, 20.0),
        TextSize::ExtraLarge => (37.0, 48, 2, 22.0),
    };
    let tx = MARGIN + 56;
    let tw = CONTENT_W - 56;
    let lines = wrap_text(&fonts.serif_italic, &q.text, q_px, tw - 16, max_lines);
    let mut y = r.y + 72;
    for line in &lines {
        fb.draw_text(&fonts.serif_italic, line, tx, y, q_px, INK, 0.0, Some(tw));
        y += q_step;
    }
    let attr = format!("— {},  {}", q.title, q.author);
    let aw = caps_width(fonts, &attr, attr_px).min(tw);
    draw_caps(fb, fonts, &attr, MARGIN + CONTENT_W - aw, (y + 4).min(SCREEN_H as i32 - 20), attr_px, MUTED);
}

fn draw_sheet_frame(fb: &mut Framebuffer, sh: Rect, caret_x: i32, caret_up: bool) {
    // Crisp print drop-shadow (zero full-screen halftone stippling -> ghost-free on e-ink!)
    fb.fill_rounded_rect(Rect::new(sh.x + 10, sh.y + 10, sh.w, sh.h), R_CARD, HAIRLINE);
    fb.fill_rounded_rect(Rect::new(sh.x + 5, sh.y + 5, sh.w, sh.h), R_CARD, MUTED);
    fb.fill_rounded_rect(sh, R_CARD, PAPER);
    fb.stroke_rounded_rect(sh, R_CARD, 3, INK);
    // Caret pointing at the control that opened the sheet
    if caret_x < 0 {
        return;
    }
    let (base, tip) = if caret_up { (sh.y, sh.y - 20) } else { (sh.y + sh.h - 1, sh.y + sh.h + 19) };
    fb.fill_triangle((caret_x - 24, base), (caret_x + 24, base), (caret_x, tip), INK);
    let inset = if caret_up { 4 } else { -4 };
    fb.fill_triangle(
        (caret_x - 19, base + inset),
        (caret_x + 19, base + inset),
        (caret_x, tip + inset),
        PAPER,
    );
}

fn draw_slider_row(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    label: &str,
    lvl: i32,
    minus: Rect,
    plus: Rect,
    bar: Rect,
    us: f32,
) {
    let lpx = 28.0 * us;
    fb.draw_text(&fonts.serif_italic, label, bar.x, bar.y - 14, lpx, SUBTLE, 0.0, None);
    let lvl_str = format!("{}%", lvl_pct(lvl));
    let pw = Framebuffer::measure_text(&fonts.serif_bold, &lvl_str, lpx, 0.0);
    fb.draw_text(&fonts.serif_bold, &lvl_str, bar.x + bar.w - pw, bar.y - 14, lpx, INK, 0.0, None);

    // Round step buttons with drawn signs (glyph minus signs sit too low and short)
    for (r, plus_sign) in [(minus, false), (plus, true)] {
        let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
        fb.fill_circle(cx, cy, r.w / 2, PAPER);
        fb.stroke_circle(cx, cy, r.w / 2, 2, INK);
        fb.draw_line_aa(cx as f32 - 12.0, cy as f32, cx as f32 + 12.0, cy as f32, 1.6, INK);
        if plus_sign {
            fb.draw_line_aa(cx as f32, cy as f32 - 12.0, cx as f32, cy as f32 + 12.0, 1.6, INK);
        }
    }

    // Thin engraved track with a round handle at the level
    let ty = bar.y + bar.h / 2;
    let track = Rect::new(bar.x, ty - 5, bar.w, 10);
    fb.fill_rounded_rect(track, 5, PAPER);
    fb.stroke_rounded_rect(track, 5, 2, INK);
    let kx = bar.x + 14 + ((bar.w - 28) * lvl.clamp(0, FL_MAX_LEVEL)) / FL_MAX_LEVEL;
    if kx > bar.x + 6 {
        fb.fill_rounded_rect(Rect::new(bar.x, ty - 5, kx - bar.x, 10), 5, INK);
    }
    fb.fill_circle(kx, ty, 17, INK);
    fb.fill_circle(kx, ty, 7, PAPER);
}

fn draw_light_sheet(fb: &mut Framebuffer, fonts: &Fonts, layout: &Layout, st: &SysStatus) {
    let sh = layout.light_sheet;
    let btn = layout.light_btn;
    let us = layout.text_size.ui_scale();
    draw_sheet_frame(fb, sh, btn.x + btn.w / 2, true);

    draw_section_head(fb, fonts, "FRONTLIGHT", sh.x + 40, sh.y + 60, layout.light_done.x - 24, 21.0 * us);
    draw_action(fb, fonts, layout.light_done, "Done", true, 27.0 * us);

    draw_slider_row(
        fb,
        fonts,
        "Brightness",
        st.brightness_lvl,
        layout.bright_minus,
        layout.bright_plus,
        layout.bright_bar,
        us,
    );
    draw_slider_row(
        fb,
        fonts,
        "Warmth",
        st.warmth_lvl,
        layout.warm_minus,
        layout.warm_plus,
        layout.warm_bar,
        us,
    );

    let p_top = layout.light_presets[0].0.y;
    fb.hline(sh.x + 40, p_top - 16, sh.w - 80, 1, HAIRLINE);
    let name_px = 27.0 * us;
    let sub_px = 20.0 * us;
    for &(r, name, b, w) in &layout.light_presets {
        // Columns divided by hairlines; the active preset is bold and underlined
        let active = st.brightness_lvl == b && st.warmth_lvl == w;
        if r.x > layout.light_sheet.x + 60 {
            fb.fill_rect(Rect::new(r.x - 9, r.y + 8, 1, r.h - 16), HAIRLINE);
        }
        let font = if active { &fonts.serif_bold } else { &fonts.serif };
        let nw = Framebuffer::measure_text(font, name, name_px, 0.0);
        let nx = r.x + (r.w - nw) / 2;
        fb.draw_text(font, name, nx, r.y + 32, name_px, INK, 0.0, None);
        if active {
            fb.fill_rect(Rect::new(nx, r.y + 40, nw, 3), INK);
        }
        let sub = if b == 0 {
            "Light off".to_string()
        } else if w == 0 {
            format!("{}% · cool", lvl_pct(b))
        } else {
            format!("{}% · warm {}%", lvl_pct(b), lvl_pct(w))
        };
        let bot = Rect::new(r.x, r.y + 46, r.w, 32);
        fb.draw_text_centered(&fonts.serif_italic, &sub, bot, sub_px, MUTED, 0.0);
    }
}

/// Modern on/off switch: black track with the knob right when on, outlined track with the knob left when off.
fn draw_switch(fb: &mut Framebuffer, row: Rect, on: bool) {
    let r = Rect::new(row.x + row.w - 112, row.y + (row.h - 60) / 2, 112, 60);
    let rad = r.h / 2;
    let knob_r = rad - 8;
    let cy = r.y + rad;
    if on {
        fb.fill_rounded_rect(r, rad, INK);
        fb.fill_circle(r.x + r.w - rad, cy, knob_r, PAPER);
    } else {
        fb.fill_rounded_rect(r, rad, PAPER);
        fb.stroke_rounded_rect(r, rad, 3, INK);
        fb.fill_circle(r.x + rad, cy, knob_r, INK);
    }
}

fn draw_switch_row(fb: &mut Framebuffer, fonts: &Fonts, row: Rect, title: &str, sub: &str, on: bool, us: f32) {
    fb.draw_text(&fonts.serif_bold, title, row.x, row.y + 38, 34.0 * us, INK, 0.0, None);
    fb.draw_text(&fonts.serif_italic, sub, row.x, row.y + 74, 24.0 * us, MUTED, 0.0, Some(row.w - 140));
    draw_switch(fb, row, on);
}

fn draw_wifi_sheet(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    layout: &Layout,
    net: &NetDetails,
) {
    let us = layout.text_size.ui_scale();
    let wl = wifi_layout(net, layout.has_quote, layout.text_size);
    let sh = wl.sheet;
    let wx = sh.x + 40;
    let ww = sh.w - 80;
    let wbtn = layout.wifi_btn;
    draw_sheet_frame(fb, sh, wbtn.x + wbtn.w / 2, true);

    draw_section_head(fb, fonts, "WI-FI & SECURITY", wx, sh.y + 60, wl.done.x - 24, 21.0 * us);
    draw_action(fb, fonts, wl.done, "Done", true, 27.0 * us);

    // --- Connection ---
    draw_caps(fb, fonts, "Connection", wx, sh.y + 138, 19.0 * us, MUTED);
    let sub_radio = match (&net.lan_ip, net.wifi_enabled) {
        (Some(ip), true) => format!("Connected · {ip} · internet blocked"),
        (None, true) => "Connecting...".to_string(),
        (_, false) => "Off (airplane mode)".to_string(),
    };
    draw_switch_row(fb, fonts, wl.wifi_row, "Wi-Fi", &sub_radio, net.wifi_enabled, us);

    if wl.net_rows.is_empty() {
        let msg = if net.wifi_enabled {
            "No saved Wi-Fi networks found"
        } else {
            "Turn Wi-Fi on to see saved networks"
        };
        fb.draw_text(&fonts.serif_italic, msg, wx, wl.net_end - 14, 25.0 * us, MUTED, 0.0, None);
    } else {
        // A ruled list: the current network bold with signal bars, the others offer "Join ›"
        for (saved, &r) in net.saved_networks.iter().zip(wl.net_rows.iter()) {
            fb.hline(r.x, r.y - 6, r.w, 1, HAIRLINE);
            let font = if saved.current { &fonts.serif_bold } else { &fonts.serif };
            fb.draw_text(font, &saved.ssid, r.x, r.y + 42, 28.0 * us, INK, 0.0, Some(r.w - 300));
            if saved.current {
                let cpx = 18.0 * us;
                let tw = caps_width(fonts, "Connected", cpx);
                let tx = r.x + r.w - tw;
                draw_caps(fb, fonts, "Connected", tx, r.y + 40, cpx, INK);
                draw_signal_bars(fb, tx - 56, r.y + 44, signal_level(net.signal.as_deref()), INK);
            } else {
                let jpx = 26.0 * us;
                let jw = Framebuffer::measure_text(&fonts.serif_italic, "Join", jpx, 0.0);
                fb.draw_text(&fonts.serif_italic, "Join", r.x + r.w - 26 - jw, r.y + 41, jpx, INK, 0.0, None);
                draw_chevron(fb, (r.x + r.w - 8) as f32, (r.y + 32) as f32, 8.0, 1.0, 1.6, INK);
            }
        }
    }

    fb.hline(wx, wl.net_end + 16, ww, 1, HAIRLINE);

    // --- Access & security ---
    draw_caps(fb, fonts, "Access & security", wx, wl.net_end + 60, 19.0 * us, MUTED);
    let sub_ssh = if net.ssh_running {
        match &net.lan_ip {
            Some(ip) => format!("Listening on {ip}:22 · key only"),
            None => "Listening on port 22 · key only".to_string(),
        }
    } else {
        "Off · turn on to connect from the laptop".to_string()
    };
    draw_switch_row(fb, fonts, wl.ssh_row, "SSH server", &sub_ssh, net.ssh_running, us);

    let sub_ts = if net.tailscale_running {
        match &net.tailscale_ip {
            Some(ip) => format!("Connected · {ip} · Amazon blocked"),
            None => "Connecting to tailnet...".to_string(),
        }
    } else if net.wifi_enabled {
        "Off · turn on to sync from anywhere".to_string()
    } else {
        "Off · turn Wi-Fi on first".to_string()
    };
    draw_switch_row(fb, fonts, wl.ts_row, "Tailscale", &sub_ts, net.tailscale_running, us);

    let usb_val = if net.usb_ssh {
        "USB SSH active (192.168.15.244)"
    } else if net.usb_plugged {
        "Charging · USB Drive ready"
    } else {
        "Not plugged in · USB Drive on plug-in"
    };
    draw_caps(fb, fonts, "USB", wx, wl.usb_y, 19.0 * us, MUTED);
    let usb_vx = wx + (88.0 * us) as i32;
    fb.draw_text(&fonts.serif, usb_val, usb_vx, wl.usb_y, 26.0 * us, INK, 0.0, Some(ww - (usb_vx - wx)));

    let sec = wl.sec_box;
    draw_caps(fb, fonts, "Security check", sec.x, sec.y + 34, 18.0 * us, MUTED);
    let fw_s = if !net.firewall_drop {
        "WARNING: firewall open"
    } else if net.tailscale_running {
        "Firewall Tailscale-only"
    } else {
        "Firewall LAN-only"
    };
    let v6_s = if net.ipv6_off { "IPv6 off" } else { "IPv6 ON" };
    let summary = format!(
        "{fw_s}  ·  {v6_s}  ·  {} of {} services stopped",
        net.stopped_count, net.total_stoplist
    );
    let all_ok = net.firewall_drop
        && net.ipv6_off
        && net.total_stoplist > 0
        && net.stopped_count == net.total_stoplist;
    let sum_x = if all_ok {
        let (cx, cy) = (sec.x as f32 + 10.0, sec.y as f32 + 64.0);
        fb.draw_line_aa(cx - 7.0, cy, cx - 2.0, cy + 6.0, 1.8, INK);
        fb.draw_line_aa(cx - 2.0, cy + 6.0, cx + 9.0, cy - 7.0, 1.8, INK);
        sec.x + 28
    } else {
        sec.x
    };
    fb.draw_text(&fonts.serif, &summary, sum_x, sec.y + 74, 26.0 * us, INK, 0.0, Some(sec.w - (sum_x - sec.x)));
}

fn draw_settings_sheet(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    layout: &Layout,
    sleep_wallpapers: bool,
) {
    let sh = layout.settings_sheet;
    let sx = sh.x + 40;
    let sw = sh.w - 80;
    let btn = layout.settings_btn;
    let us = layout.text_size.ui_scale();
    draw_sheet_frame(fb, sh, btn.x + btn.w / 2, true);

    draw_section_head(fb, fonts, "SETTINGS", sx, sh.y + 60, layout.settings_done.x - 24, 21.0 * us);
    draw_action(fb, fonts, layout.settings_done, "Done", true, 27.0 * us);

    // --- Text size (3 progressive Aa columns) ---
    draw_caps(fb, fonts, "Text size", sx, sh.y + 136, 19.0 * us, MUTED);
    let label_px = 24.0 * us;
    for (idx, &(r, name, sz)) in layout.size_btns.iter().enumerate() {
        let active = layout.text_size == sz;
        if idx > 0 {
            fb.fill_rect(Rect::new(r.x - 10, r.y + 10, 1, r.h - 20), HAIRLINE);
        }
        // Progressive Aa sample aligned on a shared baseline
        let sample_px = match sz {
            TextSize::Standard => 28.0,
            TextSize::Large => 36.0,
            TextSize::ExtraLarge => 44.0,
        };
        let sfont = if active { &fonts.serif_bold } else { &fonts.serif };
        let aw = Framebuffer::measure_text(sfont, "Aa", sample_px, 0.0);
        fb.draw_text(sfont, "Aa", r.x + (r.w - aw) / 2, r.y + 46, sample_px, if active { INK } else { SUBTLE }, 0.0, None);

        let lfont = if active { &fonts.serif_bold } else { &fonts.serif };
        let nw = Framebuffer::measure_text(lfont, name, label_px, 0.0);
        let nx = r.x + (r.w - nw) / 2;
        fb.draw_text(lfont, name, nx, r.y + 84, label_px, if active { INK } else { MUTED }, 0.0, None);
        if active {
            fb.fill_rect(Rect::new(nx, r.y + 92, nw, 3), INK);
        }
    }

    // --- Sleep screen ---
    let sl_base = layout.sleep_cover_btn.y + 38;
    fb.hline(sx, layout.size_btns[0].0.y + layout.size_btns[0].0.h + 18, sw, 1, HAIRLINE);
    draw_caps(fb, fonts, "Sleep screen", sx, sl_base, 19.0 * us, MUTED);
    let sl_px = 26.0 * us;
    for (r, name, on) in [
        (layout.sleep_cover_btn, "Book cover", !sleep_wallpapers),
        (layout.sleep_wall_btn, "Wallpapers", sleep_wallpapers),
    ] {
        let font = if on { &fonts.serif_bold } else { &fonts.serif };
        let w = Framebuffer::measure_text(font, name, sl_px, 0.0);
        let x = r.x + 8;
        fb.draw_text(font, name, x, sl_base, sl_px, if on { INK } else { MUTED }, 0.0, None);
        if on {
            fb.fill_rect(Rect::new(x, sl_base + 8, w, 3), INK);
        }
    }
    fb.fill_rect(Rect::new(layout.sleep_wall_btn.x - 14, sl_base - 23, 1, 28), HAIRLINE);

    // --- Quick Actions ---
    fb.hline(sx, layout.refresh_btn.y - 12, sw, 1, HAIRLINE);
    let act_px = 27.0 * us;
    draw_action(fb, fonts, layout.refresh_btn, "Refresh library", false, act_px);
    draw_action(fb, fonts, layout.stock_btn, "Exit to Stock UI", false, act_px);
    let b = layout.stock_btn;
    fb.fill_rect(Rect::new(b.x - 12, b.y + 18, 1, b.h - 36), HAIRLINE);
}

#[derive(Clone, Copy)]
enum DockIcon {
    Exit,
    Refresh,
    Power,
}

fn draw_dock_icon(fb: &mut Framebuffer, icon: DockIcon, cx: f32, cy: f32, color: u8) {
    let s = 2.0f32; // crisp ~4px stroke at 300 DPI
    match icon {
        DockIcon::Exit => {
            // Minimalist doorway + outward arrow (Exit KUI -> Stock UI)
            fb.draw_line_aa(cx - 4.0, cy - 18.0, cx - 18.0, cy - 18.0, s, color);
            fb.draw_line_aa(cx - 18.0, cy - 18.0, cx - 18.0, cy + 18.0, s, color);
            fb.draw_line_aa(cx - 18.0, cy + 18.0, cx - 4.0, cy + 18.0, s, color);
            // Arrow pointing right
            fb.draw_line_aa(cx - 7.0, cy, cx + 20.0, cy, s, color);
            fb.draw_line_aa(cx + 20.0, cy, cx + 10.0, cy - 10.0, s, color);
            fb.draw_line_aa(cx + 20.0, cy, cx + 10.0, cy + 10.0, s, color);
        }
        DockIcon::Refresh => {
            // Clockwise circular arrow, open at the top right, arrowhead on the open end
            let rad = 17.0f32;
            fb.draw_arc_aa(cx, cy, rad, 0.0, 280.0, s, color);
            let a = 280.0f32.to_radians();
            let (n, t) = ((a.cos(), a.sin()), (-a.sin(), a.cos()));
            let (px, py) = (cx + rad * n.0, cy + rad * n.1);
            let tip = ((px + t.0 * 11.0) as i32, (py + t.1 * 11.0) as i32);
            let b1 = ((px + n.0 * 8.0) as i32, (py + n.1 * 8.0) as i32);
            let b2 = ((px - n.0 * 8.0) as i32, (py - n.1 * 8.0) as i32);
            fb.fill_triangle(b1, b2, tip, color);
        }
        DockIcon::Power => {
            // Power symbol: open ring + vertical stroke
            fb.draw_arc_aa(cx, cy + 2.0, 18.0, -60.0, 240.0, s, color);
            fb.draw_line_aa(cx, cy - 22.0, cx, cy - 2.0, s, color);
        }
    }
}

fn draw_dock_tile(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    r: Rect,
    icon: DockIcon,
    title: &str,
    sub: &str,
    inverted: bool,
) {
    let bg = if inverted { INK } else { PAPER };
    let fg = if inverted { PAPER } else { INK };
    let sub_fg = if inverted { PAPER } else { MUTED };

    fb.fill_rounded_rect(r, R_CARD, bg);
    fb.stroke_rounded_rect(r, R_CARD, 3, INK);

    // Without a subtitle, centre icon + title vertically
    let shift = if sub.is_empty() { 16 } else { 0 };
    draw_dock_icon(fb, icon, (r.x + r.w / 2) as f32, (r.y + 46 + shift) as f32, fg);

    let title_r = Rect::new(r.x, r.y + 82 + shift, r.w, 40);
    fb.draw_text_centered(&fonts.serif_bold, title, title_r, 28.0, fg, 0.0);
    if !sub.is_empty() {
        let sub_r = Rect::new(r.x, r.y + 118, r.w, 34);
        fb.draw_text_centered(&fonts.serif_italic, sub, sub_r, 22.0, sub_fg, 0.0);
    }
}

fn draw_sleep_cover(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    recent: Option<&Book>,
    st: &SysStatus,
    sleep_wallpapers: bool,
    sleep_count: usize,
) {
    fb.clear(PAPER);
    let mut painted_bg = false;
    if sleep_wallpapers {
        if let Some(wp) = sys::pick_random_wallpaper(sleep_count) {
            if let Some(s) = wp.to_str() {
                draw_splash_image(fb, fonts, s, "");
                painted_bg = true;
            }
        }
    }
    if !painted_bg {
        if let Some(book) = recent {
            if let Some(cov) = covers::load_cover(&book.path, SCREEN_W as u32, SCREEN_H as u32) {
                fb.blit_y8(0, 0, cov.w, cov.h, &cov.pixels);
            } else {
                gencover::draw(fb, fonts, &book.title, &book.author, Rect::new(0, 0, SCREEN_W as i32, SCREEN_H as i32), 150);
            }
        }
    }

    // One caption pill at the bottom: book + progress, divider, battery
    let caption = recent.map(|book| match book.progress_pct {
        Some(pct) => format!("{}  ·  {}%", book.title, pct),
        None => book.title.clone(),
    });
    let batt_label = if st.charging {
        format!("{}%+", st.battery_pct)
    } else {
        format!("{}%", st.battery_pct)
    };
    let batt_w = Framebuffer::measure_text(&fonts.serif, &batt_label, 27.0, 0.3) + 12 + 66;
    let cap_w = caption
        .as_ref()
        .map(|c| Framebuffer::measure_text(&fonts.serif_italic, c, 26.0, 0.0).min(SCREEN_W as i32 - 400))
        .unwrap_or(0);
    let gap = if caption.is_some() { 50 } else { 0 };
    let pw = 32 + cap_w + gap + batt_w + 24;
    let pill = Rect::new((SCREEN_W as i32 - pw) / 2, SCREEN_H as i32 - 108, pw, 60);
    fb.fill_rounded_rect(pill, R_CTRL, PAPER);
    fb.stroke_rounded_rect(pill, R_CTRL, 3, INK);
    let cy = pill.y + pill.h / 2;
    if let Some(c) = &caption {
        fb.draw_text(&fonts.serif_italic, c, pill.x + 32, cy + 9, 26.0, INK, 0.0, Some(cap_w));
        let dx = pill.x + 32 + cap_w + gap / 2;
        fb.fill_rect(Rect::new(dx - 1, pill.y + 14, 2, pill.h - 28), HAIRLINE);
    }
    draw_battery(fb, fonts, pill.x + pill.w - 16, cy, st.battery_pct, st.charging, INK, 27.0);

    fb.flush_full(RefreshMode::FullGc16);
}

/// Subtle instant monochrome tap confirmation frame before KOReader opens.
fn flash_tap_feedback(fb: &mut Framebuffer, r: Rect) {
    let f = Rect::new((r.x - 6).max(0), (r.y - 4).max(0), r.w + 12, r.h + 8);
    fb.stroke_rounded_rect(f, R_CTRL, 3, INK);
    fb.flush(f, RefreshMode::FastDu);
}


/// Stats sheet geometry; it hangs from the "Your reading" link.
struct StatsLayout {
    sheet: Rect,
    done: Rect,
    ring: Rect,
    daily: Rect,
    tiles: [Rect; 8],
    grid_x: i32,
    grid_y: i32,
}

const HEAT_WEEKS: i64 = 22;
const HEAT_CELL: i32 = 38;
const HEAT_GAP: i32 = 6;

fn stats_layout() -> StatsLayout {
    let sheet = Rect::new(MARGIN, 226, CONTENT_W, 1318);
    let done = Rect::new(sheet.x + sheet.w - 156, sheet.y + 24, 116, 52);
    let grid_x = sheet.x + sheet.w - 40 - (HEAT_WEEKS as i32 * (HEAT_CELL + HEAT_GAP) - HEAT_GAP);
    let grid_y = sheet.y + 352;
    let ring = Rect::new(sheet.x + 40, sheet.y + 784, 420, 232);
    let daily = Rect::new(sheet.x + 30, sheet.y + 92, (sheet.w - 80) / 3, 150);
    let tw = (sheet.w - 80) / 4;
    let tiles = std::array::from_fn(|i| Rect::new(sheet.x + 40 + (i as i32 % 4) * tw, sheet.y + 1048 + (i as i32 / 4) * 126, tw, 126));
    StatsLayout { sheet, done, ring, daily, tiles, grid_x, grid_y }
}

/// Grey for a day's reading time: paper for none, ink for an hour or more.
fn heat_tone(secs: u32) -> u8 {
    match secs {
        0..=59 => PAPER,
        60..=899 => 204,
        900..=1799 => 136,
        1800..=3599 => 68,
        _ => INK,
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn short_date(ymd: &str) -> String {
    match stats::parse_ymd(ymd).map(stats::civil_from_days) {
        Some((_, m, d)) => format!("{d} {}", MONTHS[(m as usize).saturating_sub(1).min(11)]),
        None => ymd.to_string(),
    }
}

/// Books whose status turned complete this year, most recent first.
fn finished_this_year<'a>(books: &'a [Book], recent: Option<&'a Book>, today: i64) -> Vec<&'a Book> {
    let (year, _, _) = stats::civil_from_days(today);
    let mut done: Vec<&Book> = books
        .iter()
        .chain(recent)
        .filter(|b| b.is_finished())
        .filter(|b| b.status_date.as_deref().and_then(stats::parse_ymd).map(stats::civil_from_days).map_or(false, |(y, _, _)| y == year))
        .collect();
    done.sort_by(|a, b| b.status_date.cmp(&a.status_date));
    done
}

fn draw_stats_sheet(fb: &mut Framebuffer, fonts: &Fonts, layout: &Layout, rv: &ReadingView, books: &[Book], recent: Option<&Book>) {
    let sl = stats_layout();
    let sh = sl.sheet;
    let st = rv.stats;
    let us = layout.text_size.ui_scale().min(1.12);
    let x = sh.x + 40;
    let w = sh.w - 80;
    let link = layout.stats_link;
    draw_sheet_frame(fb, sh, link.x + link.w / 2 + 40, true);
    draw_section_head(fb, fonts, "YOUR READING", x, sh.y + 60, sl.done.x - 24, 21.0 * us);
    draw_action(fb, fonts, sl.done, "Done", true, 27.0 * us);

    // Three figures across, divided by hairlines
    let streak = &rv.game.streak;
    let col_w = w / 3;
    let today = st.secs_on(st.today);
    pages::draw_goal_ring(fb, x + 62, sh.y + 164, 56, today as f32 / (rv.daily * 60) as f32);
    let dx = x + 140;
    fb.draw_text(&fonts.serif_bold, &stats::fmt_hours(today), dx, sh.y + 158, 38.0 * us, INK, 0.0, Some(col_w - 144));
    fb.draw_text(&fonts.serif_italic, &format!("of {} today", stats::fmt_dur(rv.daily * 60)), dx, sh.y + 194, 23.0 * us, SUBTLE, 0.0, None);
    fb.draw_text(&fonts.serif_italic, "Tap to change", dx, sh.y + 226, 20.0 * us, MUTED, 0.0, None);
    let figures = [(streak.days.to_string(), "day streak"), (stats::fmt_hours(st.this_week_secs()), "this week")];
    for (i, (big, cap)) in figures.iter().enumerate() {
        let cx = x + (i as i32 + 1) * col_w;
        fb.fill_rect(Rect::new(cx - 1, sh.y + 104, 1, 120), HAIRLINE);
        let r = Rect::new(cx, sh.y + 104, col_w, 80);
        fb.draw_text_centered(&fonts.serif_bold, big, r, 62.0, INK, 0.0);
        let cw = caps_width(fonts, cap, 19.0 * us);
        draw_caps(fb, fonts, cap, cx + (col_w - cw) / 2, sh.y + 218, 19.0 * us, MUTED);
    }
    fb.hline(x, sh.y + 252, w, 1, HAIRLINE);

    // Saved bookmarks: filled ribbons beside the streak
    for i in 0..game::MAX_BOOKMARKS as i32 {
        pages::draw_ribbon(fb, x + 2 * col_w - 36, sh.y + 104 + i * 42, 20, 34, i < streak.bookmarks as i32);
    }

    // Heatmap: one column per week (Monday on top), today in the last column
    draw_caps(fb, fonts, &format!("Last {HEAT_WEEKS} weeks"), x, sh.y + 300, 19.0 * us, MUTED);
    let step = HEAT_CELL + HEAT_GAP;
    let first_monday = st.today - stats::weekday_mon0(st.today) - (HEAT_WEEKS - 1) * 7;
    let mut last_month = 0;
    for col in 0..HEAT_WEEKS {
        let monday = first_monday + col * 7;
        let (_, m, d) = stats::civil_from_days(monday);
        // Month name over the first week that starts in it
        if m != last_month && (d <= 7 || col == 0) {
            if col < HEAT_WEEKS - 1 {
                draw_caps(fb, fonts, MONTHS[m as usize - 1], sl.grid_x + col as i32 * step, sl.grid_y - 14, 17.0 * us, MUTED);
            }
            last_month = m;
        }
        for row in 0..7 {
            let day = monday + row;
            if day > st.today {
                continue;
            }
            let r = Rect::new(sl.grid_x + col as i32 * step, sl.grid_y + row as i32 * step, HEAT_CELL, HEAT_CELL);
            let tone = heat_tone(st.secs_on(day));
            fb.fill_rounded_rect(r, 3, tone);
            if tone == PAPER {
                fb.stroke_rounded_rect(r, 3, 1, HAIRLINE);
            }
            if streak.covered.contains(&day) {
                pages::draw_ribbon(fb, r.x + 12, r.y + 7, 14, 24, true);
            }
            if day == st.today {
                fb.stroke_rounded_rect(Rect::new(r.x - 4, r.y - 4, r.w + 8, r.h + 8), 4, 3, INK);
            }
        }
    }
    for (row, name) in [(0, "Mon"), (2, "Wed"), (4, "Fri"), (6, "Sun")] {
        fb.draw_text(&fonts.serif_italic, name, x, sl.grid_y + row * step + 28, 20.0 * us, MUTED, 0.0, None);
    }
    // Legend under the grid, right-aligned, with the bookmarks explained to its left
    let ly = sl.grid_y + 7 * step + 34;
    let days = |n: u32| if n == 1 { "1 day".to_string() } else { format!("{n} days") };
    let note = match streak.bookmarks {
        0 => format!("A bookmark covers a missed day. Next in {} of reading", days(streak.next_in)),
        1 => "1 bookmark saved, for a missed day".to_string(),
        n => format!("{n} bookmarks saved, for missed days"),
    };
    fb.draw_text(&fonts.serif_italic, &note, x, ly, 21.0 * us, MUTED, 0.0, Some(700));
    let tones = [PAPER, 204, 136, 68, INK];
    let lx_end = sh.x + sh.w - 40;
    let more_w = Framebuffer::measure_text(&fonts.serif_italic, "1 h+", 21.0 * us, 0.0);
    fb.draw_text(&fonts.serif_italic, "1 h+", lx_end - more_w, ly, 21.0 * us, MUTED, 0.0, None);
    let mut lx = lx_end - more_w - 14 - tones.len() as i32 * 34;
    let less_w = Framebuffer::measure_text(&fonts.serif_italic, "none", 21.0 * us, 0.0);
    fb.draw_text(&fonts.serif_italic, "none", lx - 14 - less_w, ly, 21.0 * us, MUTED, 0.0, None);
    for t in tones {
        let r = Rect::new(lx, ly - 24, 26, 26);
        fb.fill_rounded_rect(r, 3, t);
        if t == PAPER {
            fb.stroke_rounded_rect(r, 3, 1, HAIRLINE);
        }
        lx += 34;
    }
    fb.hline(x, sl.ring.y - 36, w, 1, HAIRLINE);

    // Yearly goal ring: tap to step the goal
    let done = finished_this_year(books, recent, st.today);
    let ring = sl.ring;
    let (cx, cy, rad) = (ring.x + 110, ring.y + 112, 96);
    fb.stroke_circle(cx, cy, rad, 3, HAIRLINE);
    let frac = (done.len() as f32 / rv.goal.max(1) as f32).min(1.0);
    if frac > 0.0 {
        fb.draw_arc_aa(cx as f32, cy as f32, rad as f32 - 6.0, -90.0, -90.0 + 360.0 * frac, 7.0, INK);
    }
    fb.draw_text_centered(&fonts.serif_bold, &done.len().to_string(), Rect::new(cx - 80, cy - 56, 160, 80), 64.0, INK, 0.0);
    fb.draw_text_centered(&fonts.serif_italic, &format!("of {}", rv.goal), Rect::new(cx - 80, cy + 12, 160, 40), 26.0 * us, SUBTLE, 0.0);
    let (year, _, _) = stats::civil_from_days(st.today);
    let tx = ring.x + 236;
    draw_caps(fb, fonts, &format!("{year} goal"), tx, ring.y + 74, 19.0 * us, MUTED);
    fb.draw_text(&fonts.serif_bold, &format!("{} books", rv.goal), tx, ring.y + 120, 32.0 * us, INK, 0.0, None);
    fb.draw_text(&fonts.serif_italic, "Tap to change", tx, ring.y + 160, 23.0 * us, MUTED, 0.0, None);

    // Finished this year, newest first
    let fx = x + 500;
    let fw = sh.x + sh.w - 40 - fx;
    draw_caps(fb, fonts, "Finished this year", fx, ring.y + 24, 19.0 * us, MUTED);
    if done.is_empty() {
        fb.draw_text(&fonts.serif_italic, "Nothing yet.", fx, ring.y + 74, 24.0 * us, MUTED, 0.0, Some(fw));
    }
    for (i, b) in done.iter().take(5).enumerate() {
        let by = ring.y + 72 + i as i32 * 42;
        let date = b.status_date.as_deref().map(short_date).unwrap_or_default();
        let dw = Framebuffer::measure_text(&fonts.serif_italic, &date, 23.0 * us, 0.0);
        fb.draw_text(&fonts.serif_italic, &date, fx + fw - dw, by, 23.0 * us, MUTED, 0.0, None);
        fb.draw_text(&fonts.serif, &b.title, fx, by, 26.0 * us, INK, 0.0, Some(fw - dw - 20));
    }

    // The other pages, two rows of four
    for (t, page) in sl.tiles.iter().zip(pages::TILES) {
        if t.x == x {
            fb.hline(x, t.y, w, 1, HAIRLINE);
        } else {
            fb.fill_rect(Rect::new(t.x, t.y + 24, 1, t.h - 48), HAIRLINE);
        }
        let (name, sub) = pages::tile_text(page, rv);
        fb.draw_text_centered(&fonts.serif_bold, name, Rect::new(t.x, t.y + 18, t.w, 48), 28.0 * us, INK, 0.0);
        fb.draw_text_centered(&fonts.serif_italic, &sub, Rect::new(t.x, t.y + 64, t.w, 40), 23.0 * us, MUTED, 0.0);
    }
}

/// Details sheet geometry: a card under the masthead with three actions along its foot,
/// and above them a row leading to the book's highlights.
struct DetailsLayout {
    sheet: Rect,
    done: Rect,
    notes: Rect,
    open: Rect,
    finish: Rect,
    remove: Rect,
}

fn details_layout() -> DetailsLayout {
    let sheet = Rect::new(MARGIN, STATUS_H + 20, CONTENT_W, 1150);
    let done = Rect::new(sheet.x + sheet.w - 156, sheet.y + 24, 116, 52);
    let bx = sheet.x + 40;
    let bw = (sheet.w - 80 - 48) / 3;
    let by = sheet.y + sheet.h - 26 - 76;
    DetailsLayout {
        sheet,
        done,
        notes: Rect::new(bx, by - 12 - 84, sheet.w - 80, 84),
        open: Rect::new(bx, by, bw, 76),
        finish: Rect::new(bx + bw + 24, by, bw, 76),
        remove: Rect::new(bx + (bw + 24) * 2, by, bw, 76),
    }
}

fn fmt_count(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Reading-time line for the details sheet: progress, plus time left at this reader's pace
/// (from KOReader's statistics) or at 250 words a minute when the book has none.
fn details_time_line(d: &Details, st: &ReadingStats) -> String {
    let b = &d.book;
    if b.is_finished() {
        return match b.status_date.as_deref() {
            Some(date) => format!("Finished {}", short_date(date)),
            None => "Finished".to_string(),
        };
    }
    let pct = b.progress_pct.unwrap_or(0);
    let lead = if pct == 0 { "Not started".to_string() } else { format!("{pct}% read") };
    if let Some(secs) = st.secs_left(b) {
        return format!("{lead}  ·  about {} left at your pace", stats::fmt_dur(secs));
    }
    match d.info.words {
        Some(words) => {
            let left = words as f32 * (1.0 - pct as f32 / 100.0);
            let secs = (left / 250.0 * 60.0) as u32;
            let what = if pct == 0 { "to read" } else { "left" };
            format!("{lead}  ·  about {} {what} at 250 words a minute", stats::fmt_dur(secs))
        }
        None => lead,
    }
}

fn act_px(us: f32) -> f32 {
    27.0 * us
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn draw_details_sheet(fb: &mut Framebuffer, fonts: &Fonts, layout: &Layout, rv: &ReadingView) {
    let Some(d) = rv.details else { return };
    let dl = details_layout();
    let sh = dl.sheet;
    let b = &d.book;
    let us = layout.text_size.ui_scale().min(1.12);
    draw_sheet_frame(fb, sh, -1, true);
    draw_section_head(fb, fonts, "ABOUT THIS BOOK", sh.x + 40, sh.y + 60, dl.done.x - 24, 21.0 * us);
    draw_action(fb, fonts, dl.done, "Done", true, 27.0 * us);

    let cover = Rect::new(sh.x + 40, sh.y + 104, 228, 320);
    draw_cover_box(fb, fonts, Some(b), cover, true);

    let tx = cover.x + cover.w + 44;
    let tw = sh.x + sh.w - 40 - tx;
    let title_px = 50.0 * us;
    let mut y = sh.y + 152;
    for line in wrap_text(&fonts.serif_bold, &b.title, title_px, tw, 3) {
        fb.draw_text(&fonts.serif_bold, &line, tx, y, title_px, INK, 0.0, Some(tw));
        y += (title_px * 1.1) as i32;
    }
    fb.draw_text(&fonts.serif_italic, &b.author, tx, y + 2, 32.0 * us, SUBTLE, 0.0, Some(tw));
    y += 44;
    if let Some(ser) = b.series_label() {
        draw_caps(fb, fonts, &ser, tx, y + 4, 20.0 * us, MUTED);
        y += 40;
    }
    y += 22;

    // Facts: format, size, length
    let mut facts = vec![b.ext.clone()];
    if d.size_bytes > 0 {
        facts.push(format!("{:.1} MB", d.size_bytes as f32 / 1_048_576.0));
    }
    if let Some(words) = d.info.words {
        facts.push(format!("{} words", fmt_count(words)));
    }
    fb.draw_text(&fonts.serif, &facts.join("  ·  "), tx, y, 26.0 * us, INK, 0.0, Some(tw));
    y += 44;
    if let Some(pct) = b.progress_pct.filter(|_| !b.is_finished()) {
        draw_progress_bar(fb, tx, y - 14, 220.min(tw), 6, pct);
        y += 26;
    }
    for line in wrap_text(&fonts.serif, &details_time_line(d, rv.stats), 26.0 * us, tw, 2) {
        fb.draw_text(&fonts.serif, &line, tx, y, 26.0 * us, SUBTLE, 0.0, Some(tw));
        y += 36;
    }

    // Blurb, as much as fits above the actions
    let bx = sh.x + 40;
    let bw = sh.w - 80;
    let top = (cover.y + cover.h).max(y) + 34;
    fb.hline(bx, top - 4, bw, 1, HAIRLINE);
    let blurb_px = 27.0 * us;
    let step = (blurb_px * 1.42) as i32;
    let bottom = if d.notes.is_empty() { dl.open.y - 12 } else { dl.notes.y };
    let room = bottom - 18 - (top + 44);
    let max_lines = (room / step).max(1) as usize;
    let mut by = top + 44;
    match &d.info.description {
        Some(desc) => {
            for line in wrap_text(&fonts.serif, desc, blurb_px, bw, max_lines) {
                fb.draw_text(&fonts.serif, &line, bx, by, blurb_px, INK, 0.0, Some(bw));
                by += step;
            }
        }
        None => {
            fb.draw_text(&fonts.serif_italic, "This book has no description in its metadata.", bx, by, blurb_px, MUTED, 0.0, Some(bw));
        }
    }

    if !d.notes.is_empty() {
        let r = dl.notes;
        fb.hline(bx, r.y, bw, 1, HAIRLINE);
        let with_notes = d.notes.iter().filter(|n| n.note.is_some()).count();
        let mut what = vec![plural(d.notes.len(), "highlight", "highlights")];
        if with_notes > 0 {
            what.push(plural(with_notes, "note", "notes"));
        }
        let base = r.y + 54;
        let link_x = draw_link_right(fb, fonts, r, "See them all", base, act_px(us));
        fb.draw_text(&fonts.serif, &what.join("  ·  "), r.x, base, act_px(us), INK, 0.0, Some(link_x - r.x - 24));
    }

    // Actions as type, divided by hairlines; Remove asks for a second tap
    fb.hline(bx, dl.open.y - 12, bw, 1, HAIRLINE);
    let act_px = act_px(us);
    draw_action(fb, fonts, dl.open, "Open", true, act_px);
    draw_action(fb, fonts, dl.finish, if b.finished { "Mark as unread" } else { "Mark as finished" }, false, act_px);
    if d.confirm_remove {
        fb.fill_rounded_rect(dl.remove, R_CTRL, INK);
        fb.draw_text_centered(&fonts.serif_bold, "Tap again to remove", dl.remove, act_px * 0.92, PAPER, 0.0);
    } else {
        draw_action(fb, fonts, dl.remove, "Remove from library", false, act_px);
    }
    for r in [dl.finish, dl.remove] {
        fb.fill_rect(Rect::new(r.x - 12, r.y + 18, 1, r.h - 36), HAIRLINE);
    }
}

fn render_all(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    layout: &Layout,
    st: &SysStatus,
    books: &[Book],
    recent: Option<&Book>,
    page: usize,
    sort: SortMode,
    view: ViewMode,
    overlay: Overlay,
    net: Option<&NetDetails>,
    quote: Option<&Highlight>,
    quote_pos: Option<(usize, usize)>,
    sleep_wallpapers: bool,
    rv: &ReadingView,
) {
    fb.clear(PAPER);
    draw_status_bar(fb, fonts, layout, st, overlay);
    let time_left = recent.filter(|b| !b.is_finished()).and_then(|b| rv.stats.secs_left(b));
    draw_hero_card(fb, fonts, layout, recent, time_left, tonight(recent, rv).as_deref());
    draw_library(fb, fonts, layout, rv.shelf, recent, page, sort, view);
    draw_footer(fb, fonts, layout, quote, quote_pos, books, recent, view);
    match overlay {
        Overlay::None => {}
        Overlay::Light => draw_light_sheet(fb, fonts, layout, st),
        Overlay::Wifi => {
            if let Some(n) = net {
                draw_wifi_sheet(fb, fonts, layout, n);
            }
        }
        Overlay::Bluetooth => btsheet::draw_bt_sheet(fb, fonts, layout, rv.bt),
        Overlay::Settings => draw_settings_sheet(fb, fonts, layout, sleep_wallpapers),
        Overlay::Stats => draw_stats_sheet(fb, fonts, layout, rv, books, recent),
        Overlay::Details => draw_details_sheet(fb, fonts, layout, rv),
        Overlay::Menu => {
            if let Some(m) = rv.menu {
                menu::draw(fb, fonts, m, layout.text_size.ui_scale().min(1.12));
            }
        }
        Overlay::Page => {
            let all: Vec<&Book> = books.iter().chain(recent).collect();
            pages::draw(fb, fonts, layout, rv, &all);
        }
    }
}

/// The next goal up, back to the smallest after the largest.
fn next_step(steps: &[u32], now: u32) -> u32 {
    steps.iter().copied().find(|s| *s > now).unwrap_or(steps[0])
}

fn bar_tap_lvl(bar: Rect, x: i32) -> i32 {
    let rel = (x - bar.x).clamp(0, bar.w);
    ((rel * FL_MAX_LEVEL + bar.w / 2) / bar.w.max(1)).clamp(0, FL_MAX_LEVEL)
}

fn reload_books(sort: SortMode) -> (Vec<Book>, Option<Book>) {
    let mut books = sys::scan_books();
    let recent = sys::find_recent_book(&books);
    // The current book lives in the Continue Reading card, not the shelf
    if let Some(r) = &recent {
        books.retain(|b| b.path != r.path);
    }
    sys::sort_books(&mut books, sort);
    (books, recent)
}

fn prewarm_covers(recent: Option<&Book>, books: &[Book], ts: TextSize) {
    let recent_path = recent.map(|b| b.path.clone());
    let book_paths: Vec<std::path::PathBuf> = books.iter().map(|b| b.path.clone()).collect();
    let (lw, lh) = list_cover_dims(ts);
    let (gw, gh) = grid_cover_dims(ts);
    thread::spawn(move || {
        if let Some(rp) = recent_path {
            if !RUNNING.load(Ordering::SeqCst) {
                return;
            }
            let _ = covers::load_cover(&rp, SCREEN_W as u32, SCREEN_H as u32);
        }
        for p in &book_paths {
            if !RUNNING.load(Ordering::SeqCst) {
                return;
            }
            let _ = covers::load_cover(p, lw, lh);
            thread::sleep(Duration::from_millis(15));
        }
        for p in &book_paths {
            if !RUNNING.load(Ordering::SeqCst) {
                return;
            }
            let _ = covers::load_cover(p, gw, gh);
            thread::sleep(Duration::from_millis(15));
        }
        // Word counts, for spine widths and page counts; each book is read once
        for p in &book_paths {
            if !RUNNING.load(Ordering::SeqCst) {
                return;
            }
            let _ = covers::load_book_details(p);
            thread::sleep(Duration::from_millis(15));
        }
    });
}

fn recovery_buttons() -> (Rect, Rect, Rect) {
    let gap = 24;
    let bw = (CONTENT_W - gap * 2) / 3;
    let by = 1408;
    let bh = 160;
    (
        Rect::new(MARGIN, by, bw, bh),
        Rect::new(MARGIN + bw + gap, by, bw, bh),
        Rect::new(MARGIN + (bw + gap) * 2, by, bw, bh),
    )
}

fn draw_recovery_screen(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    exit_code: i32,
    log_lines: &[String],
) {
    fb.clear(PAPER);
    fb.stroke_rounded_rect(Rect::new(40, 40, SCREEN_W as i32 - 80, SCREEN_H as i32 - 80), R_CARD, 3, HAIRLINE);

    // Calm header badge + title
    let badge = Rect::new(MARGIN, 88, 286, 48);
    fb.fill_rounded_rect(badge, R_CTRL, INK);
    let bw = caps_width(fonts, "KUI Recovery", 21.0);
    draw_caps(fb, fonts, "KUI Recovery", badge.x + (badge.w - bw) / 2, badge.y + 32, 21.0, PAPER);

    fb.draw_text(
        &fonts.serif_bold,
        "KUI stopped unexpectedly",
        MARGIN,
        214,
        54.0,
        INK,
        0.0,
        Some(CONTENT_W),
    );
    let sub = format!("Exit status {exit_code}  ·  Your books and firewall are unaffected.");
    fb.draw_text(&fonts.serif_italic, &sub, MARGIN, 264, 28.0, SUBTLE, 0.0, Some(CONTENT_W));

    // Instructions box
    let tip = Rect::new(MARGIN, 308, CONTENT_W, 184);
    fb.stroke_rounded_rect(tip, R_CARD, 2, INK);
    draw_caps(fb, fonts, "What to do", tip.x + 28, tip.y + 42, 19.0, MUTED);
    let steps = [
        "1. Tap Restart KUI below to reload the launcher.",
        "2. If it keeps stopping, tap Stock UI or delete /mnt/us/KUI_AUTOSTART over USB.",
        "3. Ignore any Amazon 're-register' prompt — your LAN-only firewall is still active.",
    ];
    for (i, step) in steps.iter().enumerate() {
        fb.draw_text(
            &fonts.serif,
            step,
            tip.x + 28,
            tip.y + 84 + i as i32 * 38,
            25.0,
            INK,
            0.0,
            Some(tip.w - 56),
        );
    }

    // Diagnostic log, sized to its content
    draw_section_head(fb, fonts, "RECENT LOG", MARGIN, 552, MARGIN + CONTENT_W - 220, 21.0);
    let lp = "/var/tmp/kui.log";
    let lw = Framebuffer::measure_text(&fonts.mono, lp, 20.0, 0.0);
    fb.draw_text(&fonts.mono, lp, MARGIN + CONTENT_W - lw, 552, 20.0, MUTED, 0.0, None);
    let line_h = 38;
    let max_h = 1376 - 576;
    let max_lines = ((max_h - 40) / line_h) as usize;
    let shown = log_lines.len().clamp(1, max_lines);
    let log_box = Rect::new(MARGIN, 576, CONTENT_W, 40 + shown as i32 * line_h);
    fb.stroke_rounded_rect(log_box, R_CTRL, 2, INK);

    let mut ly = log_box.y + 46;
    if log_lines.is_empty() {
        fb.draw_text(&fonts.serif_italic, "(no log output captured)", log_box.x + 28, ly, 24.0, MUTED, 0.0, None);
    } else {
        // Most recent lines last, like a terminal
        let skip = log_lines.len().saturating_sub(max_lines);
        for line in log_lines.iter().skip(skip) {
            fb.draw_text(&fonts.mono, line, log_box.x + 28, ly, 21.0, INK, 0.0, Some(log_box.w - 56));
            ly += line_h;
        }
    }

    // 3 big recovery action buttons
    let (b_restart, b_stock, b_reboot) = recovery_buttons();
    draw_dock_tile(fb, fonts, b_restart, DockIcon::Refresh, "Restart KUI", "Try again", true);
    draw_dock_tile(fb, fonts, b_stock, DockIcon::Exit, "Stock UI", "Safe fallback", false);
    draw_dock_tile(fb, fonts, b_reboot, DockIcon::Power, "Reboot", "Clean restart", false);
}

fn run_recovery(exit_code: i32) -> i32 {
    let fonts = Fonts::load().expect("failed to load fonts");
    let mut fb = Framebuffer::open().expect("failed to open /dev/fb0");
    let mut touch = TouchInput::open().expect("failed to open touch input");
    let logs = sys::read_log_tail(16);

    draw_recovery_screen(&mut fb, &fonts, exit_code, &logs);
    fb.flush_full(RefreshMode::FullGc16);

    let (b_restart, b_stock, b_reboot) = recovery_buttons();
    while RUNNING.load(Ordering::SeqCst) {
        if let Ok(TouchEvent::Tap { x, y }) = touch.next_event(1_000) {
            if b_restart.contains(x, y) {
                draw_dock_tile(&mut fb, &fonts, b_restart, DockIcon::Refresh, "Restarting...", "Please wait", true);
                fb.flush(b_restart, RefreshMode::FastDu);
                return 10;
            }
            if b_stock.contains(x, y) {
                draw_dock_tile(&mut fb, &fonts, b_stock, DockIcon::Exit, "Stock UI", "Restoring...", true);
                fb.flush(b_stock, RefreshMode::FastDu);
                return 0;
            }
            if b_reboot.contains(x, y) {
                draw_dock_tile(&mut fb, &fonts, b_reboot, DockIcon::Power, "Rebooting...", "Syncing...", true);
                fb.flush(b_reboot, RefreshMode::FastDu);
                sys::reboot_device();
                return 0;
            }
        }
    }
    0
}

fn sample_sim_data() -> (SysStatus, NetDetails, Vec<Book>) {
    let status = SysStatus {
        time_str: "2:00|PM".to_string(),
        date_str: "Friday|18 December".to_string(),
        battery_pct: 94,
        charging: false,
        wifi_enabled: true,
        lan_ip: Some("192.168.1.42".to_string()),
        brightness_lvl: 12,
        warmth_lvl: 8,
        bt_on: false,
    };
    let net = NetDetails {
        wifi_enabled: true,
        ssid: Some("Home-WiFi".to_string()),
        signal: Some("5/5".to_string()),
        lan_ip: Some("192.168.1.42".to_string()),
        usb_ssh: false,
        usb_plugged: false,
        ssh_running: true,
        tailscale_running: false,
        tailscale_ip: None,
        firewall_drop: true,
        ipv6_off: true,
        stopped_count: 13,
        total_stoplist: 13,
        saved_networks: vec![
            sys::SavedNetwork { id: 0, ssid: "Home-WiFi".to_string(), current: true },
            sys::SavedNetwork { id: 1, ssid: "Guest-WiFi".to_string(), current: false },
        ],
    };
    let sample_books = vec![
        ("Piranesi", "Susanna Clarke", Some(64), None, None),
        ("The Left Hand of Darkness", "Ursula K. Le Guin", Some(38), Some("Hainish Cycle"), Some("4")),
        ("A Wizard of Earthsea", "Ursula K. Le Guin", Some(100), Some("Earthsea"), Some("1")),
        ("The Tombs of Atuan", "Ursula K. Le Guin", Some(12), Some("Earthsea"), Some("2")),
        ("Circe", "Madeline Miller", None, None, None),
        ("Project Hail Mary", "Andy Weir", Some(82), None, None),
        ("Dune", "Frank Herbert", Some(19), Some("Dune"), Some("1")),
        ("Klara and the Sun", "Kazuo Ishiguro", None, None, None),
        ("Gideon the Ninth", "Tamsyn Muir", None, Some("The Locked Tomb"), Some("1")),
        ("Twilight", "Stephenie Meyer", None, Some("Twilight"), Some("1")),
    ];
    let books = sample_books
        .into_iter()
        .enumerate()
        .map(|(i, (t, a, pct, ser, idx))| Book {
            title: t.to_string(),
            author: a.to_string(),
            ext: "EPUB".to_string(),
            path: std::path::PathBuf::from(format!("/sim/{i}.epub")),
            progress_pct: pct,
            series: ser.map(|s| s.to_string()),
            series_index: idx.map(|s| s.to_string()),
            // Books with no progress were never opened
            recent_rank: if pct.is_some() { i } else { usize::MAX },
            finished: pct == Some(100),
            status_date: (pct == Some(100)).then(|| {
                let (y, _, _) = stats::civil_from_days(stats::today_local());
                format!("{y}-03-14")
            }),
            md5: None,
        })
        .collect();
    (status, net, books)
}

fn sample_quotes() -> Vec<Highlight> {
    vec![
        Highlight {
            text: "It is a truth universally acknowledged, that a single man in possession of a good fortune, must be in want of a wife.".to_string(),
            title: "Pride and Prejudice".to_string(),
            author: "Jane Austen".to_string(),
            path: std::path::PathBuf::from("/sim/quote.epub"),
        },
        Highlight {
            text: "The Beauty of the House is immeasurable; its Kindness infinite.".to_string(),
            title: "Piranesi".to_string(),
            author: "Susanna Clarke".to_string(),
            path: std::path::PathBuf::from("/sim/0.epub"),
        },
    ]
}

/// A book's highlights for the simulator and previews: two screenfuls, some with notes.
fn sample_notes() -> Vec<notes::Note> {
    let n = |chapter: &str, page: u32, day: &str, text: &str, note: Option<&str>| notes::Note {
        text: text.into(),
        note: note.map(str::to_string),
        chapter: Some(chapter.into()),
        page: Some(page),
        day: Some(day.into()),
        pos: Some(page.to_string()),
    };
    vec![
        n("1. Warriors in the Mist", 9, "2026-11-28", "The island was all mountain, and the village sat on its shoulder like a bird that had stopped to rest and never left.", None),
        n("1. Warriors in the Mist", 14, "2026-11-28", "He learned the names of things the way other boys learned to throw stones: quickly, and without asking whether he should.", Some("This is the whole book in one line. #theme")),
        n("2. The Shadow", 31, "2026-11-30", "To hear, one must be silent. The old mage said it twice, and the second time the boy finally stopped talking long enough to notice the rain.", None),
        n("2. The Shadow", 38, "2026-12-01", "A gift used too early is not a gift but a debt, and the world keeps careful accounts.", Some("Compare with the scene on the cliff later. #redflag #theme")),
        n("3. The School for Wizards", 52, "2026-12-03", "There were more books than he had seen in his whole life, and every one of them seemed to be waiting for him in particular.", None),
        n("3. The School for Wizards", 61, "2026-12-03", "Pride is a fine coat in fair weather. In a storm it is only something else to carry.", None),
        n("4. The Loosing of the Shadow", 77, "2026-12-06", "The dark did not rush in. It simply arrived, the way evening arrives, as if it had always been on its way.", Some("#redflag")),
        n("5. The Dragon of Pendor", 103, "2026-12-09", "He spoke to the dragon as one speaks to a neighbour across a fence, and the dragon, being old and bored, listened.", Some("#funny")),
    ]
}

fn sample_symbols() -> std::collections::HashMap<String, String> {
    [("redflag", "🚩"), ("theme", "✎"), ("funny", "😂")].map(|(t, s)| (t.to_string(), s.to_string())).into()
}

/// The simulator's rewards: its finished books, plus some finished long ago.
fn sample_game(st: &ReadingStats, books: &[Book], recent: Option<&Book>, quotes: &[Highlight]) -> (Game, Vec<Highlight>) {
    let all: Vec<&Book> = books.iter().chain(recent).collect();
    let mut ledger = Vec::new();
    for (i, (title, author, pages)) in [
        ("Emma", "Jane Austen", 474),
        ("The Time Machine", "H. G. Wells", 118),
        ("Middlemarch", "George Eliot", 880),
        ("Dracula", "Bram Stoker", 418),
        ("The Yellow Wallpaper", "Charlotte Perkins Gilman", 64),
        ("Frankenstein", "Mary Shelley", 280),
        ("Moby-Dick", "Herman Melville", 654),
        ("Persuasion", "Jane Austen", 249),
        ("The War of the Worlds", "H. G. Wells", 192),
        ("Jane Eyre", "Charlotte Bront\u{eb}", 532),
    ]
    .into_iter()
    .enumerate()
    {
        ledger.push(game::Finished {
            key: format!("{title}.epub"),
            title: title.into(),
            author: author.into(),
            pages,
            day: st.today - 330 + i as i64 * 24,
            ..Default::default()
        });
    }
    game::sync_ledger(&mut ledger, all.iter().copied(), st);
    let mut quotes = quotes.to_vec();
    if let Some(b) = all.iter().find(|b| b.is_finished()) {
        quotes.push(Highlight { text: "Only in silence the word, only in dark the light, only in dying life.".into(), path: b.path.clone(), ..quotes[0].clone() });
    }
    (Game::build(st, &all, ledger, &[st.today - 1], 30), quotes)
}

fn run_preview(out_dir: &str) {
    let dir = std::path::Path::new(out_dir);
    let _ = std::fs::create_dir_all(dir);
    let fonts = Fonts::load().expect("failed to load desktop fonts");
    let mut fb = Framebuffer::new_virtual();
    let (status, net, mut books) = sample_sim_data();
    let recent = books.first().cloned();
    books.retain(|b| Some(&b.path) != recent.as_ref().map(|r| &r.path));
    let quotes = sample_quotes();
    let quote = &quotes[0];
    let qpos = Some((0, quotes.len()));
    let reading = stats::sample();
    let mut bt = BtUi::new(true);
    let (game, quotes_all) = sample_game(&reading, &books, recent.as_ref(), &quotes);
    let mut pages = Pages::new();
    let chapter = recent.as_ref().map(|b| sys::ChapterLeft { path: b.path.clone(), title: "Part 4".into(), secs: 780 });
    let all_shelf = shelves::shelve(&books, recent.as_ref(), shelves::Shelf::All, &[], SortMode::Recent);
    let rv = ReadingView {
        stats: &reading, goal: 12, daily: 30, details: None, menu: None, bt: &bt, game: &game, pages: &pages, quotes: &quotes_all, chapter: chapter.as_ref(), shelf: &all_shelf,
    };

    let l_list = compute_layout(books.len(), 0, ViewMode::List, true, TextSize::Large);
    render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::None, None, Some(quote), qpos, false, &rv);
    fb.save_png(&dir.join("01-home-list.png")).expect("save list");

    let l_grid = compute_layout(books.len(), 0, ViewMode::Grid, true, TextSize::Large);
    render_all(&mut fb, &fonts, &l_grid, &status, &books, recent.as_ref(), 0, SortMode::Series, ViewMode::Grid, Overlay::None, None, Some(quote), qpos, false, &rv);
    fb.save_png(&dir.join("02-home-grid.png")).expect("save grid");

    render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Light, None, Some(quote), qpos, false, &rv);
    fb.save_png(&dir.join("03-light-sheet.png")).expect("save light");

    render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Wifi, Some(&net), Some(quote), qpos, false, &rv);
    fb.save_png(&dir.join("04-wifi-system-sheet.png")).expect("save wifi");

    draw_sleep_cover(&mut fb, &fonts, recent.as_ref(), &status, false, 0);
    fb.save_png(&dir.join("05-sleep-cover.png")).expect("save sleep");

    let sample_logs = vec![
        "[kui] touch=/dev/input/event1 axis_x=0..1235 axis_y=0..1647".to_string(),
        "thread 'main' panicked at src/main.rs:942: simulated preview crash".to_string(),
        "note: run with RUST_BACKTRACE=1 for a backtrace".to_string(),
    ];
    draw_recovery_screen(&mut fb, &fonts, 101, &sample_logs);
    fb.save_png(&dir.join("06-recovery-screen.png")).expect("save recovery");

    let l_noq = compute_layout(books.len(), 0, ViewMode::List, false, TextSize::Large);
    render_all(&mut fb, &fonts, &l_noq, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::None, None, None, None, false, &rv);
    fb.save_png(&dir.join("07-home-no-highlights.png")).expect("save no-highlights");

    draw_sleep_cover(&mut fb, &fonts, recent.as_ref(), &status, true, 1);
    fb.save_png(&dir.join("08-sleep-wallpaper.png")).expect("save sleep wallpaper");

    render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Settings, None, Some(quote), qpos, true, &rv);
    fb.save_png(&dir.join("09-settings-sheet.png")).expect("save settings");

    let l_xl = compute_layout(books.len(), 0, ViewMode::List, true, TextSize::ExtraLarge);
    render_all(&mut fb, &fonts, &l_xl, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::None, None, Some(quote), qpos, false, &rv);
    fb.save_png(&dir.join("10-home-extra-large.png")).expect("save xl");
    render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Stats, None, Some(quote), qpos, false, &rv);
    fb.save_png(&dir.join("11-reading-stats.png")).expect("save stats");

    let mut details = Details::load(&books[2]);
    details.info = covers::BookDetails {
        description: Some("Ged was the greatest sorcerer in Earthsea, but in his youth he was the reckless Sparrowhawk. In his hunger for power and knowledge, he tampered with long-held secrets and loosed a terrible shadow upon the world. This is the tale of his testing, how he mastered the mighty words of power, tamed an ancient dragon, and crossed death's threshold to restore the balance.".to_string()),
        words: Some(59_310),
    };
    details.notes = sample_notes();
    let rv_d = ReadingView { details: Some(&details), ..rv };
    render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Details, None, Some(quote), qpos, false, &rv_d);
    fb.save_png(&dir.join("12-book-details.png")).expect("save details");
    let held = menu::BookMenu::new(&books[2], l_list.book_hits[2].0, &[]);
    let rv_m = ReadingView { menu: Some(&held), ..rv_d };
    render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Menu, None, Some(quote), qpos, false, &rv_m);
    fb.save_png(&dir.join("27-book-menu.png")).expect("save menu");

    let want: Vec<String> = books.iter().filter(|b| !shelves::started(b) && !b.is_finished()).skip(1).map(shelves::key_of).collect();
    for (shelf, name) in [(shelves::Shelf::Want, "28-shelf-want"), (shelves::Shelf::Reading, "29-shelf-reading"), (shelves::Shelf::Read, "30-shelf-read")] {
        let sv = shelves::shelve(&books, recent.as_ref(), shelf, &want, SortMode::Recent);
        let l = compute_layout(sv.books.len(), 0, ViewMode::List, true, TextSize::Large);
        render_all(&mut fb, &fonts, &l, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::None, None, Some(quote), qpos, false, &ReadingView { shelf: &sv, ..rv_d });
        fb.save_png(&dir.join(format!("{name}.png"))).expect("save shelf");
    }
    let unread = books.iter().position(|b| !shelves::started(b) && !b.is_finished() && !want.contains(&shelves::key_of(b))).unwrap_or(0);
    let held = menu::BookMenu::new(&books[unread], l_list.book_hits[unread.min(l_list.book_hits.len() - 1)].0, &want);
    render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Menu, None, Some(quote), qpos, false, &ReadingView { menu: Some(&held), ..rv_d });
    fb.save_png(&dir.join("31-book-menu-want.png")).expect("save menu");

    let all: Vec<&Book> = books.iter().chain(recent.as_ref()).collect();
    pages.draw_card(&all, &reading, &game.paths);
    pages.finish = game.ledger.iter().find(|f| f.title == "A Wizard of Earthsea").map(|f| f.key.clone());
    let names = ["15-shelf", "16-garden", "17-stamps", "18-bingo", "19-series", "20-year", "21-month", "22-pick", "23-finished"];
    for (page, name) in pages::TILES.into_iter().chain([Page::Finish]).zip(names) {
        pages.open(page);
        let rv_p = ReadingView {
            stats: &reading, goal: 12, daily: 30, details: None, menu: None, bt: &bt, game: &game, pages: &pages, quotes: &quotes_all, chapter: None, shelf: &all_shelf,
        };
        render_all(&mut fb, &fonts, &l_xl, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Page, None, Some(quote), qpos, false, &rv_p);
        fb.save_png(&dir.join(format!("{name}.png"))).expect("save page");
    }
    pages.open_notes(&fonts, &details.book, details.notes.clone(), TextSize::Large.ui_scale(), Some("A gift used too early"));
    pages.notes.as_mut().unwrap().symbols = sample_symbols();
    pages.filter_notes(&fonts, None);
    for (sub, name, filter) in [(0, "24-highlights", None), (1, "25-highlights-more", None), (0, "26-highlights-redflag", Some("redflag"))] {
        if let Some(f) = filter {
            pages.filter_notes(&fonts, Some(f.to_string()));
        }
        pages.sub = sub;
        let rv_h = ReadingView {
            stats: &reading, goal: 12, daily: 30, details: None, menu: None, bt: &bt, game: &game, pages: &pages, quotes: &quotes_all, chapter: None, shelf: &all_shelf,
        };
        render_all(&mut fb, &fonts, &l_list, &status, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Page, None, Some(quote), qpos, false, &rv_h);
        fb.save_png(&dir.join(format!("{name}.png"))).expect("save highlights");
    }

    bt.preview_pairing();
    let st_bt = SysStatus { bt_on: true, ..status.clone() };
    for (ts, name) in [(TextSize::Large, "13-bluetooth-sheet.png"), (TextSize::ExtraLarge, "14-bluetooth-extra-large.png")] {
        let l = compute_layout(books.len(), 0, ViewMode::List, true, ts);
        let rv_b = ReadingView {
            stats: &reading, goal: 12, daily: 30, details: None, menu: None, bt: &bt, game: &game, pages: &pages, quotes: &quotes_all, chapter: None, shelf: &all_shelf,
        };
        render_all(&mut fb, &fonts, &l, &st_bt, &books, recent.as_ref(), 0, SortMode::Recent, ViewMode::List, Overlay::Bluetooth, None, Some(quote), qpos, false, &rv_b);
        fb.save_png(&dir.join(name)).expect("save bluetooth");
    }
    println!("Wrote 31 preview PNGs to {out_dir}");
}

/// The reading pages drawn from this machine's own library and reading log, changing neither.
/// On the Kindle: `kui --preview-live /var/tmp/pages`.
fn run_preview_live(out_dir: &str) {
    let dir = std::path::Path::new(out_dir);
    let _ = std::fs::create_dir_all(dir);
    let fonts = Fonts::load().expect("failed to load fonts");
    let mut fb = Framebuffer::new_virtual();
    let prefs = sys::load_prefs();
    let (books, recent) = reload_books(prefs.sort);
    let all: Vec<&Book> = books.iter().chain(recent.as_ref()).collect();
    for b in &all {
        let _ = covers::load_book_details(&b.path);
    }
    let reading = stats::load();
    let status = sys::read_status();
    let quotes = sys::all_highlights(all.iter().copied());
    let mut ledger = game::load_ledger();
    game::sync_ledger(&mut ledger, all.iter().copied(), &reading);
    let game = Game::build(&reading, &all, ledger, &sys::highlight_days(all.iter().copied()), prefs.daily_goal);
    let chapter = sys::read_chapter_left();
    let bt = BtUi::new(false);
    let mut pages = Pages::new();
    pages.draw_card(&all, &reading, &game.paths);
    pages.finish = game.ledger.last().map(|f| f.key.clone());
    let want = shelves::load_want();
    let shelf = shelves::shelve(&books, recent.as_ref(), prefs.shelf, &want, prefs.sort);
    let layout = compute_layout(shelf.books.len(), 0, ViewMode::List, !quotes.is_empty(), prefs.text_size);
    let shots = [(Overlay::None, "home"), (Overlay::Stats, "reading")]
        .map(|(o, n)| (o, Page::Shelf, n.to_string()))
        .into_iter()
        .chain(pages::TILES.into_iter().chain([Page::Finish]).map(|p| (Overlay::Page, p, format!("{p:?}").to_lowercase())));
    for (overlay, page, name) in shots {
        pages.open(page);
        let rv = ReadingView {
            stats: &reading,
            goal: prefs.yearly_goal,
            daily: prefs.daily_goal,
            details: None,
            menu: None,
            bt: &bt,
            game: &game,
            pages: &pages,
            quotes: &quotes,
            chapter: chapter.as_ref(),
            shelf: &shelf,
        };
        render_all(&mut fb, &fonts, &layout, &status, &books, recent.as_ref(), 0, prefs.sort, ViewMode::List, overlay, None, quotes.first(), Some((0, quotes.len())), false, &rv);
        fb.save_png(&dir.join(format!("{name}.png"))).expect("save page");
    }
}

fn run_sim_pipe(frame_path: &str) {
    use std::io::{self, BufRead, Write};

    let fpath = std::path::Path::new(frame_path);
    let fonts = Fonts::load().expect("failed to load desktop fonts");
    let mut fb = Framebuffer::new_virtual();
    let (mut status, mut net, mut books) = sample_sim_data();
    let recent = books.first().cloned();
    books.retain(|b| Some(&b.path) != recent.as_ref().map(|r| &r.path));
    let quotes = sample_quotes();
    let mut quote_idx: usize = 0;
    let mut sort = SortMode::Recent;
    let mut view = ViewMode::List;
    let mut page: usize = 0;
    let mut overlay = Overlay::None;
    let mut asleep = false;
    let mut recovery = false;
    let mut sleep_wallpapers = false;
    let mut sleep_count: usize = 0;
    let mut text_size = TextSize::Large;
    let mut shelf = shelves::Shelf::All;
    let mut want: Vec<String> = books.iter().filter(|b| !shelves::started(b) && !b.is_finished()).take(2).map(shelves::key_of).collect();
    let reading = stats::sample();
    let mut goal: u32 = 12;
    let mut bt = BtUi::new(true);
    let mut details: Option<Details> = None;
    let mut menu: Option<menu::BookMenu> = None;
    let mut daily: u32 = 30;
    let (mut game, quotes_all) = sample_game(&reading, &books, recent.as_ref(), &quotes);
    let mut pages = Pages::new();
    let chapter = recent.as_ref().map(|b| sys::ChapterLeft { path: b.path.clone(), title: "Part 4".into(), secs: 780 });
    macro_rules! sim_view {
        () => {
            ReadingView {
                stats: &reading, goal, daily, details: details.as_ref(), menu: menu.as_ref(), bt: &bt, game: &game, pages: &pages, quotes: &quotes_all, chapter: chapter.as_ref(),
                shelf: &shelves::shelve(&books, recent.as_ref(), shelf, &want, sort),
            }
        };
    }
    macro_rules! sim_shelf {
        () => {
            shelves::shelve(&books, recent.as_ref(), shelf, &want, sort)
        };
    }
    let has_q = !quotes.is_empty();
    let mut layout = compute_layout(sim_shelf!().books.len(), page, view, has_q, text_size);

    let emit = |fb: &Framebuffer| {
        let _ = fb.save_png(fpath);
        println!("FRAME");
        let _ = io::stdout().flush();
    };

    render_all(&mut fb, &fonts, &layout, &status, &books, recent.as_ref(), page, sort, view, overlay, Some(&net), quotes.get(quote_idx), Some((quote_idx, quotes.len())), sleep_wallpapers, &sim_view!());
    emit(&fb);

    let stdin = io::stdin();
    for line in stdin.lock().lines().flatten() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }
        let n_pages = page_count(sim_shelf!().books.len(), view, has_q, text_size);
        match parts[0] {
            "QUIT" => break,
            "RECOVERY" => {
                recovery = !recovery;
                asleep = false;
            }
            "WAKE" => {
                asleep = false;
                recovery = false;
            }
            "SWIPE_LEFT" if overlay == Overlay::Page && !asleep => {
                pages.swipe(true);
            }
            "SWIPE_LEFT" => {
                if !asleep && !recovery && overlay == Overlay::None && page + 1 < n_pages {
                    page += 1;
                }
            }
            "SWIPE_RIGHT" if overlay == Overlay::Page && !asleep => {
                pages.swipe(false);
            }
            "SWIPE_RIGHT" => {
                if !asleep && !recovery && overlay == Overlay::None && page > 0 {
                    page -= 1;
                }
            }
            "LONG" if parts.len() >= 3 && !asleep && !recovery && overlay == Overlay::None => {
                let x: i32 = parts[1].parse().unwrap_or(0);
                let y: i32 = parts[2].parse().unwrap_or(0);
                let hit = if layout.hero_card.contains(x, y) {
                    recent.clone().map(|b| (b, layout.hero_card))
                } else {
                    layout.book_hits.iter().find(|(r, _)| r.contains(x, y)).map(|&(r, i)| (sim_shelf!().books[i].clone(), r))
                };
                if let Some((book, r)) = hit {
                    let mut m = menu::BookMenu::new(&book, r, &want);
                    m.notes = sample_notes().len();
                    menu = Some(m);
                    overlay = Overlay::Menu;
                }
            }
            "TAP" if parts.len() >= 3 => {
                let x: i32 = parts[1].parse().unwrap_or(0);
                let y: i32 = parts[2].parse().unwrap_or(0);
                if asleep {
                    asleep = false;
                } else if recovery {
                    let (b_restart, b_stock, b_reboot) = recovery_buttons();
                    if b_restart.contains(x, y) || b_stock.contains(x, y) || b_reboot.contains(x, y) {
                        recovery = false;
                    }
                } else if layout.bt_btn.contains(x, y) && !matches!(overlay, Overlay::Stats | Overlay::Details | Overlay::Page | Overlay::Menu) {
                    overlay = if overlay == Overlay::Bluetooth { Overlay::None } else { Overlay::Bluetooth };
                } else if overlay == Overlay::Bluetooth {
                    if layout.light_btn.contains(x, y) {
                        overlay = Overlay::Light;
                    } else if layout.wifi_btn.contains(x, y) {
                        overlay = Overlay::Wifi;
                    } else if layout.settings_btn.contains(x, y) {
                        overlay = Overlay::Settings;
                    } else if bt.tap(x, y, has_q, text_size) == BtTap::Close {
                        overlay = Overlay::None;
                    }
                    status.bt_on = bt.snap.on;
                } else if overlay == Overlay::Stats {
                    let sl = stats_layout();
                    if sl.ring.contains(x, y) {
                        goal = next_step(&sys::GOAL_STEPS, goal);
                    } else if sl.daily.contains(x, y) {
                        daily = next_step(&sys::DAILY_STEPS, daily);
                        game::set_ring(&reading, daily);
                    } else if let Some(i) = sl.tiles.iter().position(|r| r.contains(x, y)) {
                        pages.open(pages::TILES[i]);
                        if pages.page == Page::Pick {
                            let all: Vec<&Book> = books.iter().chain(recent.as_ref()).collect();
                            pages.draw_card(&all, &reading, &game.paths);
                        }
                        overlay = Overlay::Page;
                    } else if sl.done.contains(x, y) || layout.stats_link.contains(x, y) || !sl.sheet.contains(x, y) {
                        overlay = Overlay::None;
                    }
                } else if overlay == Overlay::Page {
                    let mut pg = std::mem::replace(&mut pages, Pages::new());
                    let hit = pg.tap(x, y, &sim_view!());
                    pages = pg;
                    match hit {
                        PageTap::Back if pages.page == Page::Highlights => {
                            overlay = if details.is_some() { Overlay::Details } else { Overlay::None }
                        }
                        PageTap::Back => overlay = Overlay::Stats,
                        PageTap::Close | PageTap::Open(_) => overlay = Overlay::None,
                        PageTap::OpenAt(path, pos) => {
                            println!("OPEN {} AT {pos}", path.display());
                            overlay = Overlay::None;
                        }
                        PageTap::Filter(tag) => pages.filter_notes(&fonts, tag),
                        PageTap::DrawAgain => {
                            let all: Vec<&Book> = books.iter().chain(recent.as_ref()).collect();
                            pages.draw_card(&all, &reading, &game.paths);
                        }
                        PageTap::NextQuote => {
                            if let Some(f) = game.ledger.iter_mut().find(|f| Some(&f.key) == pages.finish.as_ref()) {
                                f.quote += 1;
                            }
                        }
                        PageTap::Ignored | PageTap::Changed => {}
                    }
                } else if overlay == Overlay::Menu {
                    let hit = menu.as_ref().map(|m| (m.tap(x, y), m.book.clone()));
                    match hit {
                        Some((Some(Some(item)), book)) => match item {
                            menu::Item::Highlights => {
                                pages.open_notes(&fonts, &book, sample_notes(), text_size.ui_scale().min(1.12), None);
                                pages.notes.as_mut().unwrap().symbols = sample_symbols();
                                pages.filter_notes(&fonts, None);
                                details = None;
                                overlay = Overlay::Page;
                            }
                            menu::Item::About => {
                                let mut d = Details::load(&book);
                                d.notes = sample_notes();
                                details = Some(d);
                                overlay = Overlay::Details;
                            }
                            menu::Item::Remove if !menu.as_ref().unwrap().confirm_remove => menu.as_mut().unwrap().confirm_remove = true,
                            menu::Item::Want => {
                                shelves::toggle_want(&mut want, &book);
                                overlay = Overlay::None;
                            }
                            other => {
                                println!("MENU {other:?} {}", book.title);
                                overlay = Overlay::None;
                            }
                        },
                        Some((Some(None), _)) => {}
                        _ => overlay = Overlay::None,
                    }
                    if overlay != Overlay::Menu {
                        menu = None;
                    }
                } else if overlay == Overlay::Details {
                    let dl = details_layout();
                    if let Some(d) = details.as_mut() {
                        if !d.notes.is_empty() && dl.notes.contains(x, y) {
                            pages.open_notes(&fonts, &d.book, d.notes.clone(), text_size.ui_scale().min(1.12), None);
                            overlay = Overlay::Page;
                        } else if dl.finish.contains(x, y) {
                            d.book.finished = !d.book.finished;
                            d.confirm_remove = false;
                        } else if dl.remove.contains(x, y) {
                            if d.confirm_remove {
                                println!("REMOVE {}", d.book.title);
                                overlay = Overlay::None;
                            } else {
                                d.confirm_remove = true;
                            }
                        } else if dl.open.contains(x, y) || dl.done.contains(x, y) || !dl.sheet.contains(x, y) {
                            overlay = Overlay::None;
                        }
                    }
                } else if overlay == Overlay::Light {
                    if layout.bright_minus.contains(x, y) {
                        status.brightness_lvl = (status.brightness_lvl - 2).clamp(0, FL_MAX_LEVEL);
                    } else if layout.bright_plus.contains(x, y) {
                        status.brightness_lvl = (status.brightness_lvl + 2).clamp(0, FL_MAX_LEVEL);
                    } else if bar_hit(layout.bright_bar).contains(x, y) {
                        status.brightness_lvl = bar_tap_lvl(layout.bright_bar, x);
                    } else if layout.warm_minus.contains(x, y) {
                        status.warmth_lvl = (status.warmth_lvl - 2).clamp(0, FL_MAX_LEVEL);
                    } else if layout.warm_plus.contains(x, y) {
                        status.warmth_lvl = (status.warmth_lvl + 2).clamp(0, FL_MAX_LEVEL);
                    } else if bar_hit(layout.warm_bar).contains(x, y) {
                        status.warmth_lvl = bar_tap_lvl(layout.warm_bar, x);
                    } else if let Some(&(_, _, b, w)) = layout.light_presets.iter().find(|&&(r, _, _, _)| r.contains(x, y)) {
                        status.brightness_lvl = b;
                        status.warmth_lvl = w;
                    } else if layout.wifi_btn.contains(x, y) {
                        overlay = Overlay::Wifi;
                    } else if layout.settings_btn.contains(x, y) {
                        overlay = Overlay::Settings;
                    } else if layout.light_done.contains(x, y) || layout.light_btn.contains(x, y) || !layout.light_sheet.contains(x, y) {
                        overlay = Overlay::None;
                    }
                } else if overlay == Overlay::Wifi {
                    let wl = wifi_layout(&net, has_q, text_size);
                    if wl.wifi_row.contains(x, y) {
                        status.wifi_enabled = !status.wifi_enabled;
                        net.wifi_enabled = status.wifi_enabled;
                        status.lan_ip = if status.wifi_enabled { Some("192.168.1.42".to_string()) } else { None };
                        net.lan_ip = status.lan_ip.clone();
                        // Like wifid: no association (or saved list) while the radio is off
                        net.signal = if status.wifi_enabled { Some("5/5".to_string()) } else { None };
                        net.saved_networks = if status.wifi_enabled { sample_sim_data().1.saved_networks } else { Vec::new() };
                    } else if wl.ssh_row.contains(x, y) {
                        net.ssh_running = !net.ssh_running;
                    } else if wl.ts_row.contains(x, y) && net.wifi_enabled {
                        net.tailscale_running = !net.tailscale_running;
                        net.tailscale_ip = if net.tailscale_running { Some("100.84.12.5".to_string()) } else { None };
                    } else if let Some(i) = wl.net_rows.iter().position(|r| r.contains(x, y)) {
                        for (j, s) in net.saved_networks.iter_mut().enumerate() {
                            s.current = j == i;
                        }
                        net.ssid = Some(net.saved_networks[i].ssid.clone());
                    } else if layout.light_btn.contains(x, y) {
                        overlay = Overlay::Light;
                    } else if layout.settings_btn.contains(x, y) {
                        overlay = Overlay::Settings;
                    } else if wl.done.contains(x, y) || layout.wifi_btn.contains(x, y) || !wl.sheet.contains(x, y) {
                        overlay = Overlay::None;
                    }
                } else if overlay == Overlay::Settings {
                    if let Some(&(_, _, sz)) = layout.size_btns.iter().find(|&&(r, _, _)| r.contains(x, y)) {
                        text_size = sz;
                        page = page.min(page_count(sim_shelf!().books.len(), view, has_q, text_size).saturating_sub(1));
                    } else if layout.sleep_cover_btn.contains(x, y) {
                        sleep_wallpapers = false;
                    } else if layout.sleep_wall_btn.contains(x, y) {
                        sleep_wallpapers = true;
                    } else if layout.refresh_btn.contains(x, y) {
                        overlay = Overlay::None;
                    } else if layout.stock_btn.contains(x, y) {
                        println!("STOCK_UI");
                        overlay = Overlay::None;
                    } else if layout.light_btn.contains(x, y) {
                        overlay = Overlay::Light;
                    } else if layout.wifi_btn.contains(x, y) {
                        overlay = Overlay::Wifi;
                    } else if layout.settings_done.contains(x, y) || layout.settings_btn.contains(x, y) || !layout.settings_sheet.contains(x, y) {
                        overlay = Overlay::None;
                    }
                } else if layout.stats_link.contains(x, y) || layout.ring_btn.contains(x, y) {
                    overlay = Overlay::Stats;
                } else if layout.wifi_btn.contains(x, y) {
                    overlay = Overlay::Wifi;
                } else if layout.settings_btn.contains(x, y) {
                    overlay = Overlay::Settings;
                } else if layout.light_btn.contains(x, y) {
                    overlay = Overlay::Light;
                } else if let Some(t) = shelf_tabs(&fonts, &layout, &sim_shelf!()).into_iter().find(|t| t.0.contains(x, y)) {
                    shelf = t.1;
                    page = 0;
                } else if layout.sort_btn.contains(x, y) {
                    sort = sort.next();
                    sys::sort_books(&mut books, sort);
                    page = 0;
                } else if layout.view_list_btn.contains(x, y) {
                    view = ViewMode::List;
                    page = 0;
                } else if layout.view_grid_btn.contains(x, y) {
                    view = ViewMode::Grid;
                    page = 0;
                } else if layout.prev_btn.map_or(false, |r| r.contains(x, y)) && page > 0 {
                    page -= 1;
                } else if layout.next_btn.map_or(false, |r| r.contains(x, y)) && page + 1 < n_pages {
                    page += 1;
                } else if has_q && layout.quote_header_rect.contains(x, y) {
                    quote_idx = (quote_idx + 1) % quotes.len();
                } else if has_q && layout.quote_body_rect.contains(x, y) {
                    let q = &quotes[quote_idx];
                    let book = Book { title: q.title.clone(), author: q.author.clone(), path: q.path.clone(), ..books[0].clone() };
                    details = None;
                    pages.open_notes(&fonts, &book, sample_notes(), text_size.ui_scale().min(1.12), None);
                    overlay = Overlay::Page;
                }
            }
            _ => {}
        }

        layout = compute_layout(sim_shelf!().books.len(), page, view, has_q, text_size);
        if asleep {
            sleep_count = sleep_count.wrapping_add(1);
            draw_sleep_cover(&mut fb, &fonts, recent.as_ref(), &status, sleep_wallpapers, sleep_count);
        } else if recovery {
            let sample_logs = vec![
                "[kui] touch=/dev/input/event1 axis_x=0..1235 axis_y=0..1647".to_string(),
                "thread 'main' panicked: simulated crash in desktop simulator".to_string(),
            ];
            draw_recovery_screen(&mut fb, &fonts, 101, &sample_logs);
        } else {
            render_all(&mut fb, &fonts, &layout, &status, &books, recent.as_ref(), page, sort, view, overlay, Some(&net), quotes.get(quote_idx), Some((quote_idx, quotes.len())), sleep_wallpapers, &sim_view!());
        }
        emit(&fb);
    }
}

fn draw_splash_image(fb: &mut Framebuffer, fonts: &Fonts, img_path: &str, label: &str) {
    fb.clear(PAPER);
    if let Ok(decoded) = image::open(img_path) {
        let gray = decoded.to_luma8();
        let (gw, gh) = gray.dimensions();
        if gw > 0 && gh > 0 {
            let final_img = if gw == SCREEN_W as u32 && gh == SCREEN_H as u32 {
                gray
            } else {
                let target_ratio = SCREEN_W as f32 / SCREEN_H as f32;
                let src_ratio = gw as f32 / gh as f32;
                let cropped = if src_ratio > target_ratio * 1.02 {
                    let nw = ((gh as f32) * target_ratio).round().max(1.0) as u32;
                    let x0 = gw.saturating_sub(nw) / 2;
                    image::imageops::crop_imm(&gray, x0, 0, nw.min(gw), gh).to_image()
                } else if src_ratio < target_ratio * 0.98 {
                    let nh = ((gw as f32) / target_ratio).round().max(1.0) as u32;
                    let y0 = gh.saturating_sub(nh) / 2;
                    image::imageops::crop_imm(&gray, 0, y0, gw, nh.min(gh)).to_image()
                } else {
                    gray
                };
                image::imageops::resize(
                    &cropped,
                    SCREEN_W as u32,
                    SCREEN_H as u32,
                    image::imageops::FilterType::Triangle,
                )
            };
            fb.blit_y8(0, 0, SCREEN_W as u32, SCREEN_H as u32, &final_img.into_raw());
        }
    }

    if !label.is_empty() {
        let tw = Framebuffer::measure_text(&fonts.serif_bold, label, 32.0, 0.0);
        let pw = (tw + 96).clamp(280, SCREEN_W as i32 - 120);
        let ph = 72;
        let pill = Rect::new((SCREEN_W as i32 - pw) / 2, SCREEN_H as i32 - 148, pw, ph);
        fb.fill_rounded_rect(pill, R_CTRL, PAPER);
        fb.stroke_rounded_rect(pill, R_CTRL, 3, INK);
        fb.draw_text_centered(&fonts.serif_bold, label, pill, 32.0, INK, 0.0);
    }
}

fn run_splash(img_path: &str, label: &str, preview_out: Option<&str>) {
    let fonts = Fonts::load().expect("failed to load fonts");
    if let Some(out) = preview_out {
        let mut fb = Framebuffer::new_virtual();
        draw_splash_image(&mut fb, &fonts, img_path, label);
        fb.save_png(std::path::Path::new(out)).expect("save splash preview");
    } else if let Ok(mut fb) = Framebuffer::open() {
        draw_splash_image(&mut fb, &fonts, img_path, label);
        fb.flush_full(RefreshMode::FullGc16);
    }
}

fn run_exec_gid(gid: u32, cmd: &str, rest: &[String]) -> ! {
    use std::os::unix::process::CommandExt;
    unsafe {
        let g = gid as libc::gid_t;
        if libc::setgroups(1, &g) != 0 {
            eprintln!("setgroups({gid}) failed");
            std::process::exit(126);
        }
        if libc::setgid(g) != 0 {
            eprintln!("setgid({gid}) failed");
            std::process::exit(126);
        }
    }
    let err = std::process::Command::new(cmd).args(rest).exec();
    eprintln!("exec {cmd} failed: {err}");
    std::process::exit(127);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 4 && args[1] == "--exec-gid" {
        let gid: u32 = args[2].parse().expect("invalid gid");
        run_exec_gid(gid, &args[3], &args[4..]);
    }

    unsafe {
        libc::signal(libc::SIGINT, handle_signal as *const () as usize);
        libc::signal(libc::SIGTERM, handle_signal as *const () as usize);
    }

    if args.len() >= 3 && args[1] == "--splash" {
        let label = args.get(3).map(|s| s.as_str()).unwrap_or("");
        let preview = args.get(4).map(|s| s.as_str());
        run_splash(&args[2], label, preview);
        return;
    }
    if args.len() >= 3 && args[1] == "--preview" {
        run_preview(&args[2]);
        return;
    }
    if args.len() >= 3 && args[1] == "--preview-live" {
        run_preview_live(&args[2]);
        return;
    }
    if args.len() >= 3 && args[1] == "--sim-pipe" {
        run_sim_pipe(&args[2]);
        return;
    }
    if args.len() >= 2 && args[1] == "--recovery" {
        let code: i32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
        std::process::exit(run_recovery(code));
    }

    let fonts = Fonts::load().expect("failed to load Kindle TTF fonts");
    let mut fb = Framebuffer::open().expect("failed to open /dev/fb0");
    let mut touch = TouchInput::open().expect("failed to open touch input");

    let mut prefs = sys::load_prefs();
    let mut sort = prefs.sort;
    let mut view = if prefs.grid_view { ViewMode::Grid } else { ViewMode::List };
    let mut sleep_count: usize = 0;
    let (mut books, mut recent) = reload_books(sort);
    let mut want = shelves::load_want();
    let mut highlights = sys::all_highlights(books.iter().chain(recent.iter()));
    let mut quote_idx = sys::daily_highlight_index(highlights.len());
    let mut page: usize = 0;
    // The books on the shelf on show, as the library draws them
    macro_rules! shelved {
        () => {
            shelves::shelve(&books, recent.as_ref(), prefs.shelf, &want, sort)
        };
    }
    let mut overlay = Overlay::None;
    let mut net_details: Option<NetDetails> = None;
    let mut was_asleep = false;
    let mut sleep_cover_drawn = false;
    let mut status = sys::read_status();
    let mut layout = compute_layout(shelved!().books.len(), page, view, !highlights.is_empty(), prefs.text_size);
    let mut last_tap = Instant::now() - Duration::from_secs(1);
    let mut reading = stats::load();
    let mut details: Option<Details> = None;
    let mut menu: Option<menu::BookMenu> = None;
    let mut bt = BtUi::new(false);
    bt.snap.on = status.bt_on;

    let mut ledger = game::load_ledger();
    let mut pages = Pages::new();
    let mut chapter;
    let mut game;

    macro_rules! view_of {
        () => {
            ReadingView {
                stats: &reading,
                goal: prefs.yearly_goal,
                daily: prefs.daily_goal,
                details: details.as_ref(),
                menu: menu.as_ref(),
                bt: &bt,
                game: &game,
                pages: &pages,
                quotes: &highlights,
                chapter: chapter.as_ref(),
                shelf: &shelved!(),
            }
        };
    }
    // Work everything out again after the books, the reading log or the goal changed.
    // Gives the key of a book finished since last time.
    macro_rules! refresh_game {
        () => {{
            let all: Vec<&Book> = books.iter().chain(recent.iter()).collect();
            let (changed, added) = game::sync_ledger(&mut ledger, all.iter().copied(), &reading);
            if changed {
                game::save_ledger(&ledger);
            }
            let marks = sys::highlight_days(all.iter().copied());
            game = Game::build(&reading, &all, ledger.clone(), &marks, prefs.daily_goal);
            chapter = sys::read_chapter_left();
            sys::write_today(reading.today, reading.secs_on(reading.today), prefs.daily_goal);
            added
        }};
    }
    // Show a finished book's page, if KOReader timed any of it
    macro_rules! celebrate {
        ($added:expr) => {{
            let key: Option<String> = $added;
            let timed = key.as_ref().and_then(|k| ledger.iter().find(|f| f.key == *k)).map_or(false, |f| f.stat(&reading).is_some());
            if timed {
                pages.finish = key;
                pages.open(Page::Finish);
                overlay = Overlay::Page;
            }
            timed
        }};
    }

    macro_rules! cur_quote {
        () => {
            highlights.get(quote_idx)
        };
    }
    macro_rules! cur_qpos {
        () => {
            if highlights.is_empty() { None } else { Some((quote_idx, highlights.len())) }
        };
    }
    macro_rules! repaint {
        ($mode:expr) => {{
            render_all(
                &mut fb,
                &fonts,
                &layout,
                &status,
                &books,
                recent.as_ref(),
                page,
                sort,
                view,
                overlay,
                net_details.as_ref(),
                cur_quote!(),
                cur_qpos!(),
                prefs.sleep_wallpapers,
                &view_of!(),
            );
            fb.flush_full($mode);
        }};
    }
    macro_rules! repaint_region {
        ($rect:expr, $mode:expr) => {{
            render_all(
                &mut fb,
                &fonts,
                &layout,
                &status,
                &books,
                recent.as_ref(),
                page,
                sort,
                view,
                overlay,
                net_details.as_ref(),
                cur_quote!(),
                cur_qpos!(),
                prefs.sleep_wallpapers,
                &view_of!(),
            );
            fb.flush($rect, $mode);
        }};
    }
    // Back from KOReader: rescan books + highlights and repaint with a clean full flash
    macro_rules! after_koreader {
        () => {{
            touch = TouchInput::open().expect("reopen touch");
            let (b, r) = reload_books(sort);
            books = b;
            recent = r;
            highlights = sys::all_highlights(books.iter().chain(recent.iter()));
            quote_idx = sys::daily_highlight_index(highlights.len());
            status = sys::read_status();
            reading = stats::load();
            details = None;
            let hq = !highlights.is_empty();
            page = page.min(page_count(shelved!().books.len(), view, hq, prefs.text_size).saturating_sub(1));
            layout = compute_layout(shelved!().books.len(), page, view, hq, prefs.text_size);
            overlay = Overlay::None;
            let added = refresh_game!();
            celebrate!(added);
            repaint!(RefreshMode::FullGc16);
            prewarm_covers(recent.as_ref(), &books, prefs.text_size);
        }};
    }
    macro_rules! repaint_library {
        () => {{
            let hq = !highlights.is_empty();
            let sv = shelved!();
            layout = compute_layout(sv.books.len(), page, view, hq, prefs.text_size);
            draw_library(&mut fb, &fonts, &layout, &sv, recent.as_ref(), page, sort, view);
            if !hq {
                draw_footer(&mut fb, &fonts, &layout, None, None, &books, recent.as_ref(), view);
            }
            fb.flush(lib_rect(hq), RefreshMode::PartialGl16);
        }};
    }

    refresh_game!();
    repaint!(RefreshMode::FullGc16);
    prewarm_covers(recent.as_ref(), &books, prefs.text_size);

    // Compute exact ms until the next clock minute boundary (+400ms), or infinite when asleep.
    fn next_clock_timeout_ms(asleep: bool) -> i32 {
        if asleep {
            return -1;
        }
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() % 60)
            .unwrap_or(0);
        ((60 - secs) as i32) * 1000 + 400
    }

    macro_rules! handle_wake {
        () => {{
            was_asleep = false;
            sleep_cover_drawn = false;
            overlay = Overlay::None;
            details = None;
            sys::heal_stoplist();
            status = sys::read_status();
            reading = stats::load();
            highlights = sys::all_highlights(books.iter().chain(recent.iter()));
            quote_idx = sys::daily_highlight_index(highlights.len());
            layout = compute_layout(shelved!().books.len(), page, view, !highlights.is_empty(), prefs.text_size);
            refresh_game!();
            repaint!(RefreshMode::FullGc16);
        }};
    }

    // Flip a switch on screen the moment it is pressed; the change itself takes a second or more
    macro_rules! show_switch {
        ($row:expr, $title:expr, $sub:expr, $on:expr) => {{
            fb.fill_rect($row, PAPER);
            draw_switch_row(&mut fb, &fonts, $row, $title, $sub, $on, prefs.text_size.ui_scale());
            fb.flush($row, RefreshMode::FastDu);
        }};
    }
    // The Bluetooth sheet's band, masthead included
    macro_rules! bt_band {
        () => {{
            let sh = bt.layout(!highlights.is_empty(), prefs.text_size).sheet;
            Rect::new(0, 20, SCREEN_W as i32, sh.y + sh.h)
        }};
    }
    macro_rules! open_bluetooth {
        () => {{
            overlay = Overlay::Bluetooth;
            bt.open();
            repaint!(RefreshMode::PartialGl16);
        }};
    }

    let mut clock_due = Instant::now();
    while RUNNING.load(Ordering::SeqCst) {
        // While a Bluetooth operation runs, look in on it between touches
        if bt.poll() && !was_asleep {
            let icon = status.bt_on != bt.snap.on;
            status.bt_on = bt.snap.on;
            if overlay == Overlay::Bluetooth {
                repaint_region!(bt_band!(), RefreshMode::PartialGl16);
            } else if icon && overlay == Overlay::None {
                draw_status_bar(&mut fb, &fonts, &layout, &status, Overlay::None);
                fb.flush(Rect::new(0, 0, SCREEN_W as i32, STATUS_H + 6), RefreshMode::PartialGl16);
            }
        }
        let bt_open = overlay == Overlay::Bluetooth;
        let mut timeout = next_clock_timeout_ms(was_asleep);
        if !was_asleep {
            if bt_open {
                bt.keep_current();
                timeout = timeout.min(btsheet::REREAD.as_millis() as _);
            }
            if bt.busy() {
                timeout = timeout.min(250);
            }
        }
        match touch.next_event(timeout) {
            Ok(TouchEvent::Sleep) => {
                was_asleep = true;
                if !sleep_cover_drawn {
                    // Let blanket finish its own screensaver paint, then paint our full book cover / wallpaper
                    thread::sleep(Duration::from_millis(700));
                    if sys::get_powerd_state() != "active" {
                        status = sys::read_status();
                        sleep_count = sleep_count.wrapping_add(1);
                        draw_sleep_cover(&mut fb, &fonts, recent.as_ref(), &status, prefs.sleep_wallpapers, sleep_count);
                        sleep_cover_drawn = true;
                    } else {
                        was_asleep = false;
                    }
                }
            }
            Ok(TouchEvent::Wake) => {
                if was_asleep && sys::get_powerd_state() == "active" {
                    handle_wake!();
                }
            }
            Ok(TouchEvent::Tick) => {
                if was_asleep || ((bt.busy() || bt_open) && Instant::now() < clock_due) {
                    continue;
                }
                clock_due = Instant::now() + Duration::from_millis(next_clock_timeout_ms(false) as u64);
                let mut next_status = sys::read_status();
                let ring_before = game::ring();
                if stats::log_listening_minute() || next_status.date_str != status.date_str {
                    reading = stats::load();
                    refresh_game!();
                }
                if bt.busy() || bt_open {
                    next_status.bt_on = bt.snap.on;
                } else {
                    bt.snap.on = next_status.bt_on;
                }
                if next_status.time_str != status.time_str
                    || next_status.battery_pct != status.battery_pct
                    || next_status.charging != status.charging
                    || next_status.lan_ip != status.lan_ip
                    || next_status.wifi_enabled != status.wifi_enabled
                    || next_status.bt_on != status.bt_on
                    || game::ring() != ring_before
                {
                    status = next_status;
                    if overlay == Overlay::None {
                        draw_status_bar(&mut fb, &fonts, &layout, &status, Overlay::None);
                        fb.flush(Rect::new(0, 0, SCREEN_W as i32, STATUS_H + 6), RefreshMode::PartialGl16);
                    }
                }
            }
            Ok(TouchEvent::SwipeLeft { y }) => {
                if overlay == Overlay::Page && !was_asleep {
                    if pages.swipe(true) {
                        repaint!(RefreshMode::PartialGl16);
                    }
                    continue;
                }
                let hq = !highlights.is_empty();
                if overlay != Overlay::None || y < LIB_TOP || y > lib_bottom(hq) {
                    continue;
                }
                if page + 1 < page_count(shelved!().books.len(), view, hq, prefs.text_size) {
                    page += 1;
                    repaint_library!();
                }
            }
            Ok(TouchEvent::SwipeRight { y }) => {
                if overlay == Overlay::Page && !was_asleep {
                    if pages.swipe(false) {
                        repaint!(RefreshMode::PartialGl16);
                    }
                    continue;
                }
                let hq = !highlights.is_empty();
                if overlay != Overlay::None || y < LIB_TOP || y > lib_bottom(hq) {
                    continue;
                }
                if page > 0 {
                    page -= 1;
                    repaint_library!();
                }
            }
            Ok(TouchEvent::Tap { x, y }) => {
                if was_asleep {
                    if sys::get_powerd_state() == "active" {
                        handle_wake!();
                    }
                    continue;
                }
                if last_tap.elapsed() < Duration::from_millis(140) {
                    continue;
                }
                last_tap = Instant::now();

                // --- Overlay: Reading stats ---
                if overlay == Overlay::Stats {
                    let sl = stats_layout();
                    if sl.ring.contains(x, y) {
                        prefs.yearly_goal = next_step(&sys::GOAL_STEPS, prefs.yearly_goal);
                        sys::save_prefs(&prefs);
                        repaint_region!(sl.ring, RefreshMode::PartialGl16);
                    } else if sl.daily.contains(x, y) {
                        prefs.daily_goal = next_step(&sys::DAILY_STEPS, prefs.daily_goal);
                        sys::save_prefs(&prefs);
                        refresh_game!();
                        repaint!(RefreshMode::PartialGl16);
                    } else if let Some(i) = sl.tiles.iter().position(|r| r.contains(x, y)) {
                        flash_tap_feedback(&mut fb, sl.tiles[i]);
                        pages.open(pages::TILES[i]);
                        if pages.page == Page::Pick {
                            let all: Vec<&Book> = books.iter().chain(recent.iter()).collect();
                            pages.draw_card(&all, &reading, &game.paths);
                        }
                        overlay = Overlay::Page;
                        repaint!(RefreshMode::PartialGl16);
                    } else if sl.done.contains(x, y) || layout.stats_link.contains(x, y) || !sl.sheet.contains(x, y) {
                        overlay = Overlay::None;
                        repaint!(RefreshMode::PartialGl16);
                    }
                    continue;
                }

                // --- Overlay: one of the pages behind Your reading ---
                if overlay == Overlay::Page {
                    let mut pg = std::mem::replace(&mut pages, Pages::new());
                    let hit = pg.tap(x, y, &view_of!());
                    pages = pg;
                    match hit {
                        PageTap::Ignored => continue,
                        PageTap::Changed => {}
                        PageTap::Back if pages.page == Page::Highlights => {
                            overlay = if details.is_some() { Overlay::Details } else { Overlay::None }
                        }
                        PageTap::Back => overlay = Overlay::Stats,
                        PageTap::Close => overlay = Overlay::None,
                        PageTap::Filter(tag) => pages.filter_notes(&fonts, tag),
                        PageTap::OpenAt(path, pos) => {
                            sys::write_goto(&path, &pos);
                            touch.release_grab();
                            sys::launch_koreader(Some(&path));
                            after_koreader!();
                            continue;
                        }
                        PageTap::Open(path) => {
                            touch.release_grab();
                            sys::launch_koreader(Some(&path));
                            after_koreader!();
                            continue;
                        }
                        PageTap::DrawAgain => {
                            let all: Vec<&Book> = books.iter().chain(recent.iter()).collect();
                            pages.draw_card(&all, &reading, &game.paths);
                        }
                        PageTap::NextQuote => {
                            if let Some(f) = ledger.iter_mut().find(|f| Some(&f.key) == pages.finish.as_ref()) {
                                let n = pages::finish_quotes(f, &highlights).len();
                                if n < 2 {
                                    continue;
                                }
                                f.quote = (f.quote + 1) % n;
                                game::save_ledger(&ledger);
                                game.ledger = ledger.clone();
                            }
                        }
                    }
                    repaint!(RefreshMode::PartialGl16);
                    continue;
                }

                // --- Overlay: a held book's menu ---
                if overlay == Overlay::Menu {
                    let Some(m) = menu.as_mut() else {
                        overlay = Overlay::None;
                        repaint!(RefreshMode::PartialGl16);
                        continue;
                    };
                    let item = match m.tap(x, y) {
                        None => {
                            menu = None;
                            overlay = Overlay::None;
                            repaint!(RefreshMode::PartialGl16);
                            continue;
                        }
                        Some(None) => continue,
                        Some(Some(item)) => item,
                    };
                    if let Some((_, r)) = m.rects().1.into_iter().find(|(it, _)| *it == item) {
                        flash_tap_feedback(&mut fb, r);
                    }
                    let book = m.book.clone();
                    if item == menu::Item::Remove && !m.confirm_remove {
                        m.confirm_remove = true;
                        repaint!(RefreshMode::FastDu);
                        continue;
                    }
                    menu = None;
                    overlay = Overlay::None;
                    match item {
                        menu::Item::Open => {
                            touch.release_grab();
                            sys::launch_koreader(Some(&book.path));
                            after_koreader!();
                            continue;
                        }
                        menu::Item::Highlights => {
                            details = None;
                            pages.open_notes(&fonts, &book, notes::book_notes(&book.path), prefs.text_size.ui_scale().min(1.12), None);
                            overlay = Overlay::Page;
                        }
                        menu::Item::About => {
                            details = Some(Details::load(&book));
                            overlay = Overlay::Details;
                        }
                        menu::Item::Want => {
                            shelves::toggle_want(&mut want, &book);
                            let hq = !highlights.is_empty();
                            let n = shelved!().books.len();
                            page = page.min(page_count(n, view, hq, prefs.text_size).saturating_sub(1));
                            layout = compute_layout(n, page, view, hq, prefs.text_size);
                        }
                        menu::Item::Finish | menu::Item::NotStarted | menu::Item::Remove => {
                            let done = match item {
                                menu::Item::Finish => sys::set_finished(&book, !book.finished),
                                menu::Item::NotStarted => sys::set_not_started(&book),
                                _ => sys::remove_book(&book),
                            };
                            if let Err(e) = done {
                                eprintln!("[kui] {item:?} failed: {e}");
                            }
                            let (b, r) = reload_books(sort);
                            books = b;
                            recent = r;
                            highlights = sys::all_highlights(books.iter().chain(recent.iter()));
                            quote_idx = sys::daily_highlight_index(highlights.len());
                            let hq = !highlights.is_empty();
                            page = page.min(page_count(shelved!().books.len(), view, hq, prefs.text_size).saturating_sub(1));
                            layout = compute_layout(shelved!().books.len(), page, view, hq, prefs.text_size);
                            let added = refresh_game!();
                            if item == menu::Item::Finish {
                                celebrate!(added);
                            }
                        }
                    }
                    repaint!(RefreshMode::PartialGl16);
                    continue;
                }

                // --- Overlay: Book details ---
                if overlay == Overlay::Details {
                    let dl = details_layout();
                    let Some(d) = details.as_mut() else {
                        overlay = Overlay::None;
                        repaint!(RefreshMode::PartialGl16);
                        continue;
                    };
                    if !d.notes.is_empty() && dl.notes.contains(x, y) {
                        flash_tap_feedback(&mut fb, dl.notes);
                        pages.open_notes(&fonts, &d.book, d.notes.clone(), prefs.text_size.ui_scale().min(1.12), None);
                        overlay = Overlay::Page;
                        repaint!(RefreshMode::PartialGl16);
                        continue;
                    }
                    if dl.open.contains(x, y) {
                        let path = d.book.path.clone();
                        flash_tap_feedback(&mut fb, dl.open);
                        touch.release_grab();
                        sys::launch_koreader(Some(&path));
                        after_koreader!();
                        continue;
                    }
                    if dl.finish.contains(x, y) {
                        let target = !d.book.finished;
                        if let Err(e) = sys::set_finished(&d.book, target) {
                            eprintln!("[kui] mark finished failed: {e}");
                        }
                        let path = d.book.path.clone();
                        let (b, r) = reload_books(sort);
                        books = b;
                        recent = r;
                        if let Some(fresh) = books.iter().chain(recent.iter()).find(|b| b.path == path) {
                            d.book = fresh.clone();
                        }
                        d.confirm_remove = false;
                        let hq = !highlights.is_empty();
                        layout = compute_layout(shelved!().books.len(), page, view, hq, prefs.text_size);
                        let added = refresh_game!();
                        if celebrate!(added) {
                            details = None;
                        }
                        repaint!(RefreshMode::PartialGl16);
                        continue;
                    }
                    if dl.remove.contains(x, y) {
                        if !d.confirm_remove {
                            d.confirm_remove = true;
                            repaint_region!(dl.remove, RefreshMode::FastDu);
                            continue;
                        }
                        if let Err(e) = sys::remove_book(&d.book) {
                            eprintln!("[kui] remove failed: {e}");
                        }
                        let (b, r) = reload_books(sort);
                        books = b;
                        recent = r;
                        highlights = sys::all_highlights(books.iter().chain(recent.iter()));
                        quote_idx = sys::daily_highlight_index(highlights.len());
                        details = None;
                        overlay = Overlay::None;
                        let hq = !highlights.is_empty();
                        page = page.min(page_count(shelved!().books.len(), view, hq, prefs.text_size).saturating_sub(1));
                        layout = compute_layout(shelved!().books.len(), page, view, hq, prefs.text_size);
                        refresh_game!();
                        repaint!(RefreshMode::FullGc16);
                        continue;
                    }
                    if dl.done.contains(x, y) || !dl.sheet.contains(x, y) {
                        details = None;
                        overlay = Overlay::None;
                        repaint!(RefreshMode::PartialGl16);
                        continue;
                    }
                    if d.confirm_remove {
                        d.confirm_remove = false;
                        repaint_region!(dl.remove, RefreshMode::PartialGl16);
                    }
                    continue;
                }

                // --- Masthead: Bluetooth, from the home screen or another sheet ---
                if layout.bt_btn.contains(x, y) && matches!(overlay, Overlay::None | Overlay::Light | Overlay::Wifi | Overlay::Settings) {
                    open_bluetooth!();
                    continue;
                }

                // --- Overlay: Bluetooth ---
                if overlay == Overlay::Bluetooth {
                    if layout.light_btn.contains(x, y) {
                        status.brightness_lvl = sys::get_brightness_lvl();
                        status.warmth_lvl = sys::get_warmth_lvl();
                        overlay = Overlay::Light;
                        repaint!(RefreshMode::PartialGl16);
                    } else if layout.wifi_btn.contains(x, y) {
                        status = sys::read_status();
                        net_details = Some(sys::read_net_details());
                        overlay = Overlay::Wifi;
                        repaint!(RefreshMode::PartialGl16);
                    } else if layout.settings_btn.contains(x, y) {
                        overlay = Overlay::Settings;
                        repaint!(RefreshMode::PartialGl16);
                    } else {
                        let band = bt_band!();
                        match bt.tap(x, y, !highlights.is_empty(), prefs.text_size) {
                            BtTap::Ignored => {}
                            BtTap::Changed => {
                                status.bt_on = bt.snap.on;
                                repaint_region!(band, RefreshMode::PartialGl16);
                            }
                            BtTap::Close => {
                                overlay = Overlay::None;
                                repaint!(RefreshMode::PartialGl16);
                            }
                        }
                    }
                    continue;
                }

                // --- Overlay: Frontlight Sheet ---
                if overlay == Overlay::Light {
                    let mut fl_changed = false;
                    if layout.bright_minus.contains(x, y) {
                        status.brightness_lvl = (status.brightness_lvl - 2).clamp(0, FL_MAX_LEVEL);
                        sys::set_brightness_lvl(status.brightness_lvl);
                        fl_changed = true;
                    } else if layout.bright_plus.contains(x, y) {
                        status.brightness_lvl = (status.brightness_lvl + 2).clamp(0, FL_MAX_LEVEL);
                        sys::set_brightness_lvl(status.brightness_lvl);
                        fl_changed = true;
                    } else if bar_hit(layout.bright_bar).contains(x, y) {
                        status.brightness_lvl = bar_tap_lvl(layout.bright_bar, x);
                        sys::set_brightness_lvl(status.brightness_lvl);
                        fl_changed = true;
                    } else if layout.warm_minus.contains(x, y) {
                        status.warmth_lvl = (status.warmth_lvl - 2).clamp(0, FL_MAX_LEVEL);
                        sys::set_warmth_lvl(status.warmth_lvl);
                        fl_changed = true;
                    } else if layout.warm_plus.contains(x, y) {
                        status.warmth_lvl = (status.warmth_lvl + 2).clamp(0, FL_MAX_LEVEL);
                        sys::set_warmth_lvl(status.warmth_lvl);
                        fl_changed = true;
                    } else if bar_hit(layout.warm_bar).contains(x, y) {
                        status.warmth_lvl = bar_tap_lvl(layout.warm_bar, x);
                        sys::set_warmth_lvl(status.warmth_lvl);
                        fl_changed = true;
                    } else {
                        for &(r, _, b, w) in &layout.light_presets {
                            if r.contains(x, y) {
                                status.brightness_lvl = b;
                                status.warmth_lvl = w;
                                sys::set_brightness_lvl(b);
                                sys::set_warmth_lvl(w);
                                fl_changed = true;
                                break;
                            }
                        }
                    }

                    if fl_changed {
                        // Update only the masthead Sun icon + Light sheet bounding box
                        draw_light_button(&mut fb, layout.light_btn, true, status.brightness_lvl > 0);
                        draw_light_sheet(&mut fb, &fonts, &layout, &status);
                        let sh = layout.light_sheet;
                        fb.flush(Rect::new(0, 20, SCREEN_W as i32, sh.y + sh.h + 16 - 20), RefreshMode::PartialGl16);
                        continue;
                    }

                    if layout.wifi_btn.contains(x, y) {
                        let old_h = layout.light_sheet.h;
                        overlay = Overlay::Wifi;
                        status = sys::read_status();
                        let nd = sys::read_net_details();
                        let wl = wifi_layout(&nd, !highlights.is_empty(), prefs.text_size);
                        let max_h = old_h.max(wl.sheet.h);
                        net_details = Some(nd);
                        repaint_region!(
                            Rect::new(0, 20, SCREEN_W as i32, wl.sheet.y + max_h + 20 - 20),
                            RefreshMode::PartialGl16
                        );
                        continue;
                    }
                    if layout.settings_btn.contains(x, y) {
                        let max_h = layout.light_sheet.h.max(layout.settings_sheet.h);
                        overlay = Overlay::Settings;
                        repaint_region!(
                            Rect::new(0, 20, SCREEN_W as i32, layout.settings_sheet.y + max_h + 20 - 20),
                            RefreshMode::PartialGl16
                        );
                        continue;
                    }

                    if layout.light_done.contains(x, y)
                        || layout.light_btn.contains(x, y)
                        || !layout.light_sheet.contains(x, y)
                    {
                        let sh = layout.light_sheet;
                        overlay = Overlay::None;
                        repaint_region!(
                            Rect::new(0, 20, SCREEN_W as i32, sh.y + sh.h + 20 - 20),
                            RefreshMode::PartialGl16
                        );
                    }
                    continue;
                }

                // --- Overlay: Wi-Fi & Security Sheet ---
                if overlay == Overlay::Wifi {
                    let Some(nd) = net_details.as_ref() else {
                        overlay = Overlay::None;
                        repaint!(RefreshMode::PartialGl16);
                        continue;
                    };
                    let hq = !highlights.is_empty();
                    let wl = wifi_layout(nd, hq, prefs.text_size);
                    let sheet_band = Rect::new(0, 20, SCREEN_W as i32, wl.sheet.y + wl.sheet.h + 20 - 20);

                    if wl.wifi_row.contains(x, y) {
                        let target = !status.wifi_enabled;
                        show_switch!(wl.wifi_row, "Wi-Fi", if target { "Turning on..." } else { "Turning off..." }, target);
                        if !target && nd.tailscale_running {
                            sys::set_tailscale_enabled(false);
                        }
                        sys::set_wifi_enabled(target);
                        // Give wifid a moment to toggle/associate
                        thread::sleep(Duration::from_millis(if target { 1800 } else { 600 }));
                        status = sys::read_status();
                        let next_nd = sys::read_net_details();
                        let next_wl = wifi_layout(&next_nd, hq, prefs.text_size);
                        let max_h = wl.sheet.h.max(next_wl.sheet.h);
                        net_details = Some(next_nd);
                        repaint_region!(
                            Rect::new(0, 20, SCREEN_W as i32, wl.sheet.y + max_h + 20 - 20),
                            RefreshMode::PartialGl16
                        );
                        continue;
                    }

                    if wl.ssh_row.contains(x, y) {
                        let target = !nd.ssh_running;
                        show_switch!(wl.ssh_row, "SSH server", if target { "Starting..." } else { "Stopping..." }, target);
                        sys::set_ssh_enabled(target);
                        thread::sleep(Duration::from_millis(400));
                        net_details = Some(sys::read_net_details());
                        repaint_region!(sheet_band, RefreshMode::PartialGl16);
                        continue;
                    }

                    if wl.ts_row.contains(x, y) && (nd.tailscale_running || status.wifi_enabled) {
                        let target = !nd.tailscale_running;
                        show_switch!(wl.ts_row, "Tailscale", if target { "Starting tailnet..." } else { "Stopping tailnet..." }, target);
                        sys::set_tailscale_enabled(target);
                        thread::sleep(Duration::from_millis(if target { 1500 } else { 500 }));
                        net_details = Some(sys::read_net_details());
                        repaint_region!(sheet_band, RefreshMode::PartialGl16);
                        continue;
                    }

                    let join = nd
                        .saved_networks
                        .iter()
                        .zip(wl.net_rows.iter())
                        .find(|(s, r)| r.contains(x, y) && !s.current)
                        .map(|(s, _)| s.id);
                    if let Some(id) = join {
                        sys::select_wifi_network(id);
                        thread::sleep(Duration::from_millis(1500));
                        status = sys::read_status();
                        net_details = Some(sys::read_net_details());
                        repaint_region!(sheet_band, RefreshMode::PartialGl16);
                        continue;
                    }

                    if layout.light_btn.contains(x, y) {
                        status.brightness_lvl = sys::get_brightness_lvl();
                        status.warmth_lvl = sys::get_warmth_lvl();
                        let max_h = wl.sheet.h.max(layout.light_sheet.h);
                        overlay = Overlay::Light;
                        repaint_region!(
                            Rect::new(0, 20, SCREEN_W as i32, wl.sheet.y + max_h + 20 - 20),
                            RefreshMode::PartialGl16
                        );
                        continue;
                    }

                    if layout.settings_btn.contains(x, y) {
                        let max_h = wl.sheet.h.max(layout.settings_sheet.h);
                        overlay = Overlay::Settings;
                        repaint_region!(
                            Rect::new(0, 20, SCREEN_W as i32, wl.sheet.y + max_h + 20 - 20),
                            RefreshMode::PartialGl16
                        );
                        continue;
                    }

                    if wl.done.contains(x, y)
                        || layout.wifi_btn.contains(x, y)
                        || !wl.sheet.contains(x, y)
                    {
                        overlay = Overlay::None;
                        status = sys::read_status();
                        repaint_region!(sheet_band, RefreshMode::PartialGl16);
                    }
                    continue;
                }

                // --- Overlay: Settings Sheet ---
                if overlay == Overlay::Settings {
                    let sh = layout.settings_sheet;
                    let sheet_band = Rect::new(0, 20, SCREEN_W as i32, sh.y + sh.h + 20 - 20);

                    if let Some(&(_, _, sz)) = layout.size_btns.iter().find(|&&(r, _, _)| r.contains(x, y)) {
                        if prefs.text_size != sz {
                            prefs.text_size = sz;
                            sys::save_prefs(&prefs);
                            let hq = !highlights.is_empty();
                            page = page.min(page_count(shelved!().books.len(), view, hq, prefs.text_size).saturating_sub(1));
                            layout = compute_layout(shelved!().books.len(), page, view, hq, prefs.text_size);
                            repaint!(RefreshMode::PartialGl16);
                            prewarm_covers(recent.as_ref(), &books, prefs.text_size);
                        }
                        continue;
                    }

                    if layout.sleep_cover_btn.contains(x, y) && prefs.sleep_wallpapers {
                        prefs.sleep_wallpapers = false;
                        sys::save_prefs(&prefs);
                        repaint_region!(sheet_band, RefreshMode::PartialGl16);
                        continue;
                    }
                    if layout.sleep_wall_btn.contains(x, y) && !prefs.sleep_wallpapers {
                        prefs.sleep_wallpapers = true;
                        sys::save_prefs(&prefs);
                        repaint_region!(sheet_band, RefreshMode::PartialGl16);
                        continue;
                    }

                    if layout.refresh_btn.contains(x, y) {
                        let (b, r) = reload_books(sort);
                        books = b;
                        recent = r;
                        highlights = sys::all_highlights(books.iter().chain(recent.iter()));
                        quote_idx = sys::daily_highlight_index(highlights.len());
                        status = sys::read_status();
                        reading = stats::load();
                        page = 0;
                        layout = compute_layout(shelved!().books.len(), page, view, !highlights.is_empty(), prefs.text_size);
                        overlay = Overlay::None;
                        refresh_game!();
                        repaint!(RefreshMode::FullGc16);
                        prewarm_covers(recent.as_ref(), &books, prefs.text_size);
                        continue;
                    }

                    if layout.stock_btn.contains(x, y) {
                        draw_action(&mut fb, &fonts, layout.stock_btn, "Restoring...", true, 27.0 * prefs.text_size.ui_scale());
                        fb.flush(layout.stock_btn, RefreshMode::FastDu);
                        break;
                    }

                    if layout.light_btn.contains(x, y) {
                        status.brightness_lvl = sys::get_brightness_lvl();
                        status.warmth_lvl = sys::get_warmth_lvl();
                        let max_h = sh.h.max(layout.light_sheet.h);
                        overlay = Overlay::Light;
                        repaint_region!(
                            Rect::new(0, 20, SCREEN_W as i32, sh.y + max_h + 20 - 20),
                            RefreshMode::PartialGl16
                        );
                        continue;
                    }

                    if layout.wifi_btn.contains(x, y) {
                        overlay = Overlay::Wifi;
                        status = sys::read_status();
                        let nd = sys::read_net_details();
                        let wl = wifi_layout(&nd, !highlights.is_empty(), prefs.text_size);
                        let max_h = sh.h.max(wl.sheet.h);
                        net_details = Some(nd);
                        repaint_region!(
                            Rect::new(0, 20, SCREEN_W as i32, sh.y + max_h + 20 - 20),
                            RefreshMode::PartialGl16
                        );
                        continue;
                    }

                    if layout.settings_done.contains(x, y)
                        || layout.settings_btn.contains(x, y)
                        || !sh.contains(x, y)
                    {
                        overlay = Overlay::None;
                        repaint_region!(sheet_band, RefreshMode::PartialGl16);
                    }
                    continue;
                }

                // --- Masthead clock tap -> instant 1-tap full de-ghost flash ---
                if layout.clock_rect.contains(x, y) {
                    status = sys::read_status();
                    repaint!(RefreshMode::FullGc16);
                    continue;
                }

                // --- Masthead: Wi-Fi & Security ---
                if layout.wifi_btn.contains(x, y) {
                    overlay = Overlay::Wifi;
                    status = sys::read_status();
                    let nd = sys::read_net_details();
                    let wl = wifi_layout(&nd, !highlights.is_empty(), prefs.text_size);
                    net_details = Some(nd);
                    repaint_region!(
                        Rect::new(0, 20, SCREEN_W as i32, wl.sheet.y + wl.sheet.h + 20 - 20),
                        RefreshMode::PartialGl16
                    );
                    continue;
                }

                // --- Masthead: Settings ---
                if layout.settings_btn.contains(x, y) {
                    overlay = Overlay::Settings;
                    let sh = layout.settings_sheet;
                    repaint_region!(
                        Rect::new(0, 20, SCREEN_W as i32, sh.y + sh.h + 20 - 20),
                        RefreshMode::PartialGl16
                    );
                    continue;
                }

                // --- "Your reading" link -> stats sheet ---
                if layout.stats_link.contains(x, y) || layout.ring_btn.contains(x, y) {
                    reading = stats::load();
                    refresh_game!();
                    overlay = Overlay::Stats;
                    repaint!(RefreshMode::PartialGl16);
                    continue;
                }

                // --- Hero card -> open recent book in KOReader ---
                if layout.hero_card.contains(x, y) && recent.is_some() {
                    flash_tap_feedback(&mut fb, layout.hero_card);
                    touch.release_grab();
                    sys::launch_koreader(recent.as_ref().map(|b| b.path.as_path()));
                    after_koreader!();
                    continue;
                }

                // --- Library header: Sort, View Toggle ---
                if let Some(&(r, shelf, ..)) = shelf_tabs(&fonts, &layout, &shelved!()).iter().find(|t| t.0.contains(x, y)) {
                    if shelf != prefs.shelf {
                        flash_tap_feedback(&mut fb, r);
                        prefs.shelf = shelf;
                        sys::save_prefs(&prefs);
                        page = 0;
                        repaint_library!();
                    }
                    continue;
                }
                if layout.sort_btn.contains(x, y) {
                    sort = sort.next();
                    prefs.sort = sort;
                    sys::save_prefs(&prefs);
                    sys::sort_books(&mut books, sort);
                    page = 0;
                    repaint_library!();
                    continue;
                }
                if layout.view_list_btn.contains(x, y) && view != ViewMode::List {
                    view = ViewMode::List;
                    prefs.grid_view = false;
                    sys::save_prefs(&prefs);
                    page = 0;
                    repaint_library!();
                    continue;
                }
                if layout.view_grid_btn.contains(x, y) && view != ViewMode::Grid {
                    view = ViewMode::Grid;
                    prefs.grid_view = true;
                    sys::save_prefs(&prefs);
                    page = 0;
                    repaint_library!();
                    continue;
                }

                // --- Pager ---
                if layout.prev_btn.map_or(false, |r| r.contains(x, y)) && page > 0 {
                    page -= 1;
                    repaint_library!();
                    continue;
                }
                if layout.next_btn.map_or(false, |r| r.contains(x, y))
                    && page + 1 < page_count(shelved!().books.len(), view, !highlights.is_empty(), prefs.text_size)
                {
                    page += 1;
                    repaint_library!();
                    continue;
                }

                // --- Pull quote header -> cycle highlight; quote body -> that book's highlights ---
                if !highlights.is_empty() && layout.quote_header_rect.contains(x, y) {
                    if highlights.len() > 1 {
                        quote_idx = (quote_idx + 1) % highlights.len();
                        draw_footer(&mut fb, &fonts, &layout, cur_quote!(), cur_qpos!(), &books, recent.as_ref(), view);
                        fb.flush(
                            Rect::new(0, QUOTE_TOP - 4, SCREEN_W as i32, SCREEN_H as i32 - QUOTE_TOP + 4),
                            RefreshMode::PartialGl16,
                        );
                    }
                    continue;
                }
                if let Some(q) = cur_quote!().filter(|_| layout.quote_body_rect.contains(x, y)) {
                    let (path, text) = (q.path.clone(), q.text.clone());
                    if let Some(book) = books.iter().chain(recent.iter()).find(|b| b.path == path) {
                        flash_tap_feedback(&mut fb, layout.quote_body_rect);
                        details = None;
                        pages.open_notes(&fonts, book, notes::book_notes(&path), prefs.text_size.ui_scale().min(1.12), Some(&text));
                        overlay = Overlay::Page;
                        repaint!(RefreshMode::PartialGl16);
                    }
                    continue;
                }

                // --- Library book hit ---
                if let Some(&(hit, idx)) = layout.book_hits.iter().find(|(hit, _)| hit.contains(x, y)) {
                    let book_path = shelved!().books[idx].path.clone();
                    flash_tap_feedback(&mut fb, hit);
                    touch.release_grab();
                    sys::launch_koreader(Some(&book_path));
                    after_koreader!();
                    continue;
                }

                // --- Masthead: Light ---
                if layout.light_btn.contains(x, y) {
                    status.brightness_lvl = sys::get_brightness_lvl();
                    status.warmth_lvl = sys::get_warmth_lvl();
                    overlay = Overlay::Light;
                    let sh = layout.light_sheet;
                    repaint_region!(
                        Rect::new(0, 20, SCREEN_W as i32, sh.y + sh.h + 20 - 20),
                        RefreshMode::PartialGl16
                    );
                }
            }
            Ok(TouchEvent::LongPress { x, y }) => {
                if was_asleep || overlay != Overlay::None {
                    continue;
                }
                let hit = if layout.hero_card.contains(x, y) {
                    recent.clone().map(|b| (b, layout.hero_card))
                } else {
                    layout.book_hits.iter().find(|(r, _)| r.contains(x, y)).map(|&(r, i)| (shelved!().books[i].clone(), r))
                };
                if let Some((book, r)) = hit {
                    flash_tap_feedback(&mut fb, r);
                    menu = Some(menu::BookMenu::new(&book, r, &want));
                    overlay = Overlay::Menu;
                    repaint!(RefreshMode::PartialGl16);
                }
            }
            Err(_) => break,
        }
    }
}
