//! The pages behind "Your reading": shelf, garden, stamps, bingo, series, year, this month,
//! a book to try next, and the page a finished book gets. Each is drawn from `game::Game`.
//! A book's highlights, opened from its details, are a page here too.

use crate::fb::{Fonts, Framebuffer, Rect};
use crate::game::{self, Finished, Icon, Plant, SeriesPath};
use crate::notes::{self, Note};
use std::collections::HashMap;
use crate::stats::{self, civil_from_days, days_from_civil};
use crate::*;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Shelf,
    Garden,
    Stamps,
    Bingo,
    Series,
    Year,
    Month,
    Pick,
    Finish,
    Highlights,
}

/// The tiles on "Your reading", in order; a swipe moves between the first seven.
pub const TILES: [Page; 8] = [
    Page::Shelf,
    Page::Garden,
    Page::Stamps,
    Page::Bingo,
    Page::Series,
    Page::Year,
    Page::Month,
    Page::Pick,
];

pub struct Pages {
    pub page: Page,
    /// Which screenful of the page, or for the year how many years back
    pub sub: usize,
    /// The finished book on show
    pub finish: Option<String>,
    pub picked: Option<Details>,
    /// The book whose highlights are on show
    pub notes: Option<NotesView>,
    roll: u64,
}

#[derive(Debug, PartialEq)]
pub enum PageTap {
    Ignored,
    Changed,
    Back,
    Close,
    Open(PathBuf),
    DrawAgain,
    NextQuote,
    /// Open the book at a highlight's position
    OpenAt(PathBuf, String),
    /// Show only highlights with this tag, or all
    Filter(Option<String>),
}

const SHEET: Rect = Rect { x: MARGIN, y: STATUS_H + 20, w: CONTENT_W, h: 1440 };
const IN_X: i32 = MARGIN + 40;
const IN_W: i32 = CONTENT_W - 80;
const TOP: i32 = SHEET.y + 100;
const FOOT: i32 = SHEET.y + SHEET.h - 92;
const DONE: Rect = Rect { x: SHEET.x + SHEET.w - 156, y: SHEET.y + 24, w: 116, h: 52 };
const BACK: Rect = Rect { x: SHEET.x + 12, y: SHEET.y + 10, w: 420, h: 80 };
const PREV: Rect = Rect { x: IN_X, y: FOOT + 6, w: 300, h: 80 };
const NEXT: Rect = Rect { x: IN_X + IN_W - 300, y: FOOT + 6, w: 300, h: 80 };
const PICK_OPEN: Rect = Rect { x: IN_X, y: FOOT + 4, w: IN_W / 2 - 12, h: 80 };
const PICK_AGAIN: Rect = Rect { x: IN_X + IN_W / 2 + 12, y: FOOT + 4, w: IN_W / 2 - 12, h: 80 };
const QUOTE: Rect = Rect { x: IN_X, y: SHEET.y + 1010, w: IN_W, h: 400 };

const SHELF_H: i32 = 400;
const SHELVES: usize = 3;
const PLANTS: usize = 12;
const PATHS: usize = 4;
const STOPS: usize = 5;
const DARK: u8 = 68;

impl Pages {
    pub fn new() -> Self {
        Self { page: Page::Shelf, sub: 0, finish: None, picked: None, notes: None, roll: 0 }
    }

    pub fn open(&mut self, page: Page) {
        self.page = page;
        self.sub = 0;
    }

    /// Show a book's highlights at this text size, at the screen holding the passage that
    /// contains `at` if one is given, which is marked.
    pub fn open_notes(&mut self, fonts: &Fonts, book: &Book, notes: Vec<Note>, us: f32, at: Option<&str>) {
        let focus = at.and_then(|t| notes.iter().position(|n| n.text.contains(t)));
        let mut v = NotesView {
            book: book.clone(),
            tags: notes::tag_counts(&notes),
            symbols: notes::tag_symbols(),
            notes,
            filter: None,
            focus,
            us,
            screens: Vec::new(),
            chips: Vec::new(),
        };
        v.lay_out(fonts);
        self.open(Page::Highlights);
        if let Some(i) = focus {
            self.sub = v.screens.iter().position(|s| s.iter().any(|(j, _)| *j == i)).unwrap_or(0);
        }
        self.notes = Some(v);
    }

    /// Show only the highlights with this tag, or all of them.
    pub fn filter_notes(&mut self, fonts: &Fonts, tag: Option<String>) {
        if let Some(v) = self.notes.as_mut() {
            v.filter = tag;
            v.lay_out(fonts);
            self.sub = 0;
        }
    }

    /// Move to the neighbouring page, or a book's next screenful of highlights; false at either end.
    pub fn swipe(&mut self, forward: bool) -> bool {
        if self.page == Page::Highlights {
            let n = self.screens_of_notes();
            return match forward {
                true if self.sub + 1 < n => { self.sub += 1; true }
                false if self.sub > 0 => { self.sub -= 1; true }
                _ => false,
            };
        }
        let Some(i) = TILES[..7].iter().position(|p| *p == self.page) else { return false };
        let j = if forward { i + 1 } else { i.wrapping_sub(1) };
        if j >= 7 {
            return false;
        }
        self.open(TILES[j]);
        true
    }

    /// Choose another unread book; reads its description, so it can take a second.
    pub fn draw_card(&mut self, books: &[&Book], st: &ReadingStats, paths: &[SeriesPath]) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        self.roll = self.roll.wrapping_add(now | 1);
        let not = self.picked.as_ref().map(|d| d.book.path.clone());
        self.picked = game::pick(books, paths, st, self.roll, not.as_ref()).map(Details::load);
    }

    fn screens(&self, rv: &ReadingView) -> usize {
        let g = rv.game;
        match self.page {
            Page::Shelf => spines(g).last().map_or(1, |s| s.0 + 1),
            Page::Garden => g.garden.len().div_ceil(PLANTS).max(1),
            Page::Series => g.paths.len().div_ceil(PATHS).max(1),
            Page::Highlights => self.screens_of_notes(),
            Page::Year => {
                let year = |d: i64| civil_from_days(d).0;
                let first = rv.stats.per_day.keys().min().map_or(rv.stats.today, |d| *d);
                (year(rv.stats.today) - year(first)).max(0) as usize + 1
            }
            _ => 1,
        }
    }

    fn screens_of_notes(&self) -> usize {
        self.notes.as_ref().map_or(1, |v| v.screens.len().max(1))
    }

    pub fn tap(&mut self, x: i32, y: i32, rv: &ReadingView) -> PageTap {
        if DONE.contains(x, y) || !SHEET.contains(x, y) {
            return PageTap::Close;
        }
        if BACK.contains(x, y) {
            return PageTap::Back;
        }
        match self.page {
            Page::Pick if PICK_AGAIN.contains(x, y) => return PageTap::DrawAgain,
            Page::Pick if PICK_OPEN.contains(x, y) => {
                return self.picked.as_ref().map_or(PageTap::Ignored, |d| PageTap::Open(d.book.path.clone()));
            }
            Page::Finish if QUOTE.contains(x, y) => return PageTap::NextQuote,
            Page::Highlights => {
                if let Some(v) = &self.notes {
                    if OPEN_BOOK.contains(x, y) {
                        return PageTap::Open(v.book.path.clone());
                    }
                    if let Some((_, tag)) = v.chips.iter().find(|(r, _)| r.contains(x, y)) {
                        return if *tag == v.filter { PageTap::Ignored } else { PageTap::Filter(tag.clone()) };
                    }
                    let hit = v.screens.get(self.sub).and_then(|s| s.iter().find(|(_, r)| r.contains(x, y)));
                    if let Some(pos) = hit.and_then(|(i, _)| v.notes[*i].pos.clone()) {
                        return PageTap::OpenAt(v.book.path.clone(), pos);
                    }
                }
            }
            _ => {}
        }
        // The year's older screens are to its left
        let n = self.screens(rv);
        let (older, newer) = if self.page == Page::Year { (NEXT, PREV) } else { (PREV, NEXT) };
        if newer.contains(x, y) && self.sub + 1 < n {
            self.sub += 1;
            return PageTap::Changed;
        }
        if older.contains(x, y) && self.sub > 0 {
            self.sub -= 1;
            return PageTap::Changed;
        }
        if self.page == Page::Shelf {
            if let Some((_, _, f)) = spines(rv.game).into_iter().find(|(s, r, _)| *s == self.sub && r.contains(x, y)) {
                self.finish = Some(f.key.clone());
                self.open(Page::Finish);
                return PageTap::Changed;
            }
        }
        PageTap::Ignored
    }
}

// ---------------------------------------------------------------- shared pieces

fn unit(seed: u64, k: u64) -> f32 {
    (game::mix(seed ^ k.wrapping_mul(0x632be59bd9b4e019)) >> 40) as f32 / (1u64 << 24) as f32
}

fn seed_of(s: &str) -> u64 {
    s.bytes().fold(11, |h, b| game::mix(h ^ b as u64))
}

fn day_month(day: i64) -> String {
    short_date(&stats::ymd(day))
}

const MONTH_NAMES: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];

fn centered(fb: &mut Framebuffer, font: &fontdue::Font, text: &str, cx: i32, baseline: i32, px: f32, color: u8, max_w: i32) {
    let w = Framebuffer::measure_text(font, text, px, 0.0).min(max_w);
    fb.draw_text(font, text, cx - w / 2, baseline, px, color, 0.0, Some(max_w));
}

fn centered_lines(fb: &mut Framebuffer, font: &fontdue::Font, text: &str, cx: i32, baseline: i32, px: f32, color: u8, max_w: i32, lines: usize) -> i32 {
    let mut y = baseline;
    for l in wrap_text(font, text, px, max_w, lines) {
        centered(fb, font, &l, cx, y, px, color, max_w);
        y += (px * 1.22) as i32;
    }
    y
}

fn dot(fb: &mut Framebuffer, x: f32, y: f32, r: f32, color: u8) {
    fb.draw_line_aa(x, y, x + 0.01, y, r, color);
}

fn tick(fb: &mut Framebuffer, cx: f32, cy: f32, s: f32, w: f32, color: u8) {
    fb.draw_line_aa(cx - s, cy, cx - s * 0.3, cy + s * 0.7, w, color);
    fb.draw_line_aa(cx - s * 0.3, cy + s * 0.7, cx + s, cy - s * 0.7, w, color);
}

/// A ring filling clockwise from the top; a solid disc with a tick once full.
pub fn draw_goal_ring(fb: &mut Framebuffer, cx: i32, cy: i32, r: i32, frac: f32) {
    if frac >= 1.0 {
        fb.fill_circle(cx, cy, r, INK);
        tick(fb, cx as f32, cy as f32, r as f32 * 0.42, (r as f32 * 0.08).max(1.6), PAPER);
        return;
    }
    let w = (r as f32 * 0.11).max(2.0);
    fb.draw_arc_aa(cx as f32, cy as f32, r as f32 - w, 0.0, 360.0, w * 0.45, HAIRLINE);
    if frac > 0.01 {
        fb.draw_arc_aa(cx as f32, cy as f32, r as f32 - w, -90.0, -90.0 + 360.0 * frac, w, INK);
    }
}

/// A saved bookmark: a ribbon with a notched foot, outlined when still to be earned.
pub fn draw_ribbon(fb: &mut Framebuffer, x: i32, y: i32, w: i32, h: i32, filled: bool) {
    fb.fill_rect(Rect::new(x, y, w, h), INK);
    fb.fill_triangle((x, y + h), (x + w, y + h), (x + w / 2, y + h - w / 2), PAPER);
    if !filled {
        fb.fill_rect(Rect::new(x + 2, y + 2, w - 4, h - w / 2 - 4), PAPER);
        fb.fill_triangle((x + 2, y + h - w / 2 - 3), (x + w - 3, y + h - w / 2 - 3), (x + 2, y + h - 5), PAPER);
        fb.fill_triangle((x + 2, y + h - w / 2 - 3), (x + w - 3, y + h - w / 2 - 3), (x + w - 3, y + h - 5), PAPER);
    }
}

fn empty_note(fb: &mut Framebuffer, fonts: &Fonts, text: &str, y: i32, us: f32) {
    centered_lines(fb, &fonts.serif_italic, text, IN_X + IN_W / 2, y, 28.0 * us, MUTED, IN_W - 160, 3);
}

/// What each tile on "Your reading" says under its name.
pub fn tile_text(page: Page, rv: &ReadingView) -> (&'static str, String) {
    let g = rv.game;
    let st = rv.stats;
    match page {
        Page::Shelf => ("Shelf", if g.ledger.is_empty() { "Waiting for a book".into() } else { plural(g.ledger.len(), "book", "books") }),
        Page::Garden => ("Garden", if g.garden.is_empty() { "Nothing planted".into() } else { plural(g.garden.len(), "plant", "plants") }),
        Page::Stamps => ("Stamps", format!("{} of {}", g.stamps.iter().filter(|s| s.day.is_some()).count(), g.stamps.len())),
        Page::Bingo => ("Bingo", match g.bingo.lines {
            0 => format!("{} of 16", g.bingo.squares.iter().filter(|s| s.done).count()),
            n => plural(n, "line", "lines"),
        }),
        Page::Series => ("Series", plural(g.paths.len(), "path", "paths")),
        Page::Year => ("The year", stats::fmt_hours(st.this_year_secs())),
        Page::Month => {
            let (this, _) = game::race(st);
            ("This month", stats::fmt_hours(this.last().copied().unwrap_or(0)))
        }
        Page::Pick => ("Pick for me", "Draw a card".into()),
        Page::Finish | Page::Highlights => ("", String::new()),
    }
}

// ---------------------------------------------------------------- drawing

pub fn draw(fb: &mut Framebuffer, fonts: &Fonts, layout: &Layout, rv: &ReadingView, books: &[&Book]) {
    let us = layout.text_size.ui_scale().min(1.12);
    let pg = rv.pages;
    let (year, month, _) = civil_from_days(rv.stats.today);
    fb.fill_rect(Rect::new(0, STATUS_H + 2, SCREEN_W as i32, SHEET.y - STATUS_H), PAPER);
    draw_sheet_frame(fb, SHEET, -1, true);
    let title = match pg.page {
        Page::Shelf => "YOUR SHELF".to_string(),
        Page::Garden => "READING GARDEN".into(),
        Page::Stamps => "LIBRARY STAMPS".into(),
        Page::Bingo => format!("{} BINGO", MONTH_NAMES[month as usize - 1].to_uppercase()),
        Page::Series => "SERIES".into(),
        Page::Year => format!("{} IN PAGES", year - pg.sub as i64),
        Page::Month => "THIS MONTH AND LAST".into(),
        Page::Pick => "PICK FOR ME".into(),
        Page::Finish => "FINISHED".into(),
        Page::Highlights => "HIGHLIGHTS".into(),
    };
    draw_chevron(fb, (SHEET.x + 50) as f32, (SHEET.y + 53) as f32, 13.0, -1.0, 2.4, INK);
    draw_section_head(fb, fonts, &title, IN_X + 34, SHEET.y + 60, DONE.x - 24, 21.0 * us);
    draw_action(fb, fonts, DONE, "Done", true, 27.0 * us);

    match pg.page {
        Page::Shelf => draw_shelf(fb, fonts, rv, books, us),
        Page::Garden => draw_garden(fb, fonts, rv, us),
        Page::Stamps => draw_stamps(fb, fonts, rv, us),
        Page::Bingo => draw_bingo(fb, fonts, rv, us),
        Page::Series => draw_series(fb, fonts, rv, us),
        Page::Year => draw_year(fb, fonts, rv, books, us),
        Page::Month => draw_month(fb, fonts, rv, books, us),
        Page::Pick => draw_pick(fb, fonts, rv, us),
        Page::Finish => draw_finish(fb, fonts, rv, books, us),
        Page::Highlights => draw_highlights(fb, fonts, pg, us),
    }

    let n = pg.screens(rv);
    if n > 1 {
        fb.hline(IN_X, FOOT, IN_W, 1, HAIRLINE);
        let px = 26.0 * us;
        let (left, right, mid) = if pg.page == Page::Year {
            let y = year - pg.sub as i64;
            ((pg.sub + 1 < n).then(|| (y - 1).to_string()), (pg.sub > 0).then(|| (y + 1).to_string()), y.to_string())
        } else {
            ((pg.sub > 0).then(|| "Back".to_string()), (pg.sub + 1 < n).then(|| "More".to_string()), format!("{} of {n}", pg.sub + 1))
        };
        let base = FOOT + 54;
        if let Some(l) = left {
            draw_chevron(fb, (IN_X + 10) as f32, (base - 9) as f32, 8.0 * us, -1.0, 1.8, INK);
            fb.draw_text(&fonts.serif_italic, &l, IN_X + 28, base, px, INK, 0.0, None);
        }
        if let Some(r) = right {
            draw_link_right(fb, fonts, NEXT, &r, base, px);
        }
        centered(fb, &fonts.serif, &mid, IN_X + IN_W / 2, base, px * 0.9, MUTED, 300);
    }
}

/// Every finished book's place: (screenful, spine, book). Thickness follows the page count.
fn spines(g: &game::Game) -> Vec<(usize, Rect, &Finished)> {
    let (mut shelf, mut x) = (0usize, IN_X + 14);
    g.ledger
        .iter()
        .map(|f| {
            let w = (22 + (if f.pages == 0 { 300 } else { f.pages }) as i32 / 9).clamp(34, 104);
            if x + w > IN_X + IN_W - 14 {
                shelf += 1;
                x = IN_X + 14;
            }
            let h = 292 + (unit(seed_of(&f.title), 1) * 64.0) as i32;
            let r = Rect::new(x, TOP + (shelf % SHELVES) as i32 * SHELF_H + 372 - h, w, h);
            x += w + 3;
            (shelf / SHELVES, r, f)
        })
        .collect()
}

fn draw_shelf(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, books: &[&Book], us: f32) {
    let all = spines(rv.game);
    let last = all.last().map_or(0, |s| s.0);
    let here = rv.pages.sub;
    for s in 0..SHELVES as i32 {
        let y = TOP + s * SHELF_H + 372;
        fb.fill_rect(Rect::new(IN_X, y, IN_W, 9), INK);
        fb.fill_rect(Rect::new(IN_X + 8, y + 9, IN_W - 16, 4), HAIRLINE);
    }
    for (_, r, f) in all.iter().filter(|s| s.0 == here) {
        gencover::draw_spine(fb, fonts, &f.title, &f.author, *r);
    }
    if here != last {
        return;
    }
    // The books being read stand at the end in outline, filling from the foot
    let (mut x, mut row) = all.last().map_or((IN_X + 14, 0), |(_, r, _)| (r.x + r.w + 26, (r.y + r.h - TOP) / SHELF_H));
    let mut reading: Vec<&&Book> = books
        .iter()
        .filter(|b| !b.is_finished() && b.progress_pct.unwrap_or(0) > 0 && rv.stats.stat_for(b).map_or(false, |s| s.read_secs >= 300))
        .collect();
    reading.sort_by_key(|b| b.recent_rank);
    for b in reading.into_iter().take(4) {
        let pages = game::print_pages(b, rv.stats.stat_for(b));
        let w = (22 + pages.max(120) as i32 / 9).clamp(44, 104);
        if x + w > IN_X + IN_W - 14 {
            x = IN_X + 14;
            row += 1;
        }
        if row as usize >= SHELVES {
            break;
        }
        let r = Rect::new(x, TOP + row * SHELF_H + 72, w, 300);
        let fill = r.h * b.progress_pct.unwrap_or(0) as i32 / 100;
        fb.fill_rect(Rect::new(r.x, r.y + r.h - fill, r.w, fill), 225);
        fb.stroke_rounded_rect(r, 0, 2, MUTED);
        let px = (w as f32 * 0.42).clamp(19.0, 28.0);
        fb.draw_text_down(&fonts.serif_italic, &b.title, r.x + w / 2 - (px * 0.33) as i32, r.y + 18, px, SUBTLE, r.h - 36);
        x += w + 10;
    }
    if all.is_empty() {
        empty_note(fb, fonts, "Each book you finish adds its spine here, as thick as the book is long.", TOP + SHELF_H + 190, us);
        empty_note(fb, fonts, "The outlines are the ones you're reading.", TOP + 2 * SHELF_H + 190, us);
    } else if here == 0 && last == 0 {
        let pages: u32 = all.iter().map(|s| s.2.pages).sum();
        let mut line = plural(all.len(), "book", "books");
        if pages > 0 {
            line = format!("{line}  ·  about {} printed pages  ·  tap a spine", fmt_count(pages));
        }
        centered(fb, &fonts.serif_italic, &line, IN_X + IN_W / 2, FOOT + 54, 25.0 * us, MUTED, IN_W);
    }
}

// Petals and leaves: a pointed oval from (x, y) along `deg`
fn petal(fb: &mut Framebuffer, x: f32, y: f32, deg: f32, len: f32, width: f32, fill: u8) {
    let (dx, dy) = (deg.to_radians().cos(), deg.to_radians().sin());
    let mut pass = |shrink: f32, color: u8| {
        for k in 0..=16 {
            let t = k as f32 / 16.0;
            let r = width * (std::f32::consts::PI * (0.06 + 0.9 * t)).sin().max(0.12) - shrink;
            if r > 0.3 {
                let d = len * t;
                dot(fb, x + dx * d, y + dy * d, r, color);
            }
        }
    };
    pass(0.0, INK);
    if fill != INK {
        pass(2.2, fill);
    }
}

fn draw_plant(fb: &mut Framebuffer, p: &Plant, cx: f32, ground: f32) {
    let u = |k| unit(p.seed, k);
    let h = (100.0 + 130.0 * p.height) * (0.3 + 0.7 * p.growth);
    let lean = (u(1) - 0.5) * 56.0 * p.growth;
    let bow = (u(2) - 0.5) * 50.0 * p.growth;
    let at = |t: f32| {
        let m = 1.0 - t;
        (cx + 2.0 * m * t * bow + t * t * lean, ground - h * t)
    };
    for k in 0..14 {
        let (a, b) = (at(k as f32 / 14.0), at((k + 1) as f32 / 14.0));
        fb.draw_line_aa(a.0, a.1, b.0, b.1, 2.6 - 0.07 * k as f32, INK);
    }
    // One leaf a day, climbing the stem on alternate sides
    let leaf = 20.0 + 16.0 * p.growth;
    for i in 0..p.leaves {
        let (x, y) = at(0.12 + 0.62 * i as f32 / p.leaves.max(1) as f32);
        let deg = if i % 2 == 0 { -32.0 - 16.0 * u(10 + i as u64) } else { -148.0 + 16.0 * u(10 + i as u64) };
        petal(fb, x, y, deg, leaf, leaf * 0.26, DARK);
    }
    let (x, y) = at(1.0);
    let by_night = p.night >= 0.5;
    let fill = if by_night { INK } else { PAPER };
    if p.growth < 0.12 {
        // A sprout: two seed leaves
        petal(fb, x, y, -40.0, 20.0, 5.0, PAPER);
        petal(fb, x, y, -140.0, 20.0, 5.0, PAPER);
        return;
    }
    if p.growth < 0.6 {
        let s = 18.0 + 26.0 * p.growth;
        petal(fb, x, y, -90.0 + lean * 0.4, s, s * 0.34, fill);
        petal(fb, x, y, -50.0, s * 0.5, s * 0.12, DARK);
        petal(fb, x, y, -130.0, s * 0.5, s * 0.12, DARK);
    } else {
        // Open in part until the book is finished
        let s = if p.finished { 46.0 } else { 34.0 };
        let turn = u(3) * 60.0;
        match (u(4) * 4.0) as u32 {
            0 => {
                for k in 0..10 {
                    petal(fb, x, y, turn + k as f32 * 36.0, s, s * 0.14, fill);
                }
            }
            1 => {
                for k in 0..5 {
                    petal(fb, x, y, turn + k as f32 * 72.0, s * 0.9, s * 0.3, fill);
                }
            }
            2 => {
                for d in [-130.0, -50.0, -112.0, -68.0, -90.0] {
                    petal(fb, x, y, d, s * 1.15, s * 0.26, fill);
                }
                return moon_over(fb, by_night, x, y - s * 1.15);
            }
            _ => {
                for k in 0..7 {
                    petal(fb, x, y, turn + k as f32 * 51.4, s * 0.95, s * 0.2, fill);
                }
            }
        }
        dot(fb, x, y, s * 0.2, INK);
        dot(fb, x, y, s * 0.2 - 2.4, if by_night { PAPER } else { DARK });
        moon_over(fb, by_night, x, y - s);
    }
}

/// A small moon beside a flower that opens at night.
fn moon_over(fb: &mut Framebuffer, on: bool, x: f32, y: f32) {
    if on {
        dot(fb, x + 52.0, y - 2.0, 11.0, INK);
        dot(fb, x + 57.0, y - 6.0, 10.0, PAPER);
    }
}

fn draw_garden(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, us: f32) {
    let all = &rv.game.garden;
    if all.is_empty() {
        empty_note(fb, fonts, "Read a book for five minutes and it takes root here.", TOP + 520, us);
        return;
    }
    let shown: Vec<&Plant> = all.iter().skip(rv.pages.sub * PLANTS).take(PLANTS).collect();
    let cols = 4;
    let rows = shown.len().div_ceil(cols);
    let cw = IN_W / cols as i32;
    for row in 0..rows {
        let ground = TOP + row as i32 * 404 + 310;
        fb.hline(IN_X, ground, IN_W, 2, INK);
        // Tufts of grass, the same every time
        for k in 0..26u64 {
            let gx = IN_X as f32 + unit(row as u64 + 31, k) * IN_W as f32;
            let gh = 5.0 + unit(row as u64 + 77, k) * 9.0;
            fb.draw_line_aa(gx, ground as f32, gx - 4.0, ground as f32 - gh, 0.8, MUTED);
            fb.draw_line_aa(gx, ground as f32, gx + 4.0, ground as f32 - gh * 0.8, 0.8, MUTED);
        }
    }
    for (i, p) in shown.iter().enumerate() {
        let cx = IN_X + (i % cols) as i32 * cw + cw / 2;
        let ground = TOP + (i / cols) as i32 * 404 + 310;
        draw_plant(fb, p, cx as f32, ground as f32);
        centered_lines(fb, &fonts.serif_italic, &p.title, cx, ground + 36, 22.0 * us, SUBTLE, cw - 20, 2);
    }
    if rows < 3 {
        let y = TOP + rows as i32 * 404 + if rows == 2 { 110 } else { 260 };
        for (i, l) in [
            "Each book grows as you read it, and flowers when you finish.",
            "Long sittings make tall stems. Every day adds a leaf.",
            "Books read late bloom at night.",
        ]
        .iter()
        .enumerate()
        {
            centered(fb, &fonts.serif_italic, l, IN_X + IN_W / 2, y + i as i32 * 44, 26.0 * us, MUTED, IN_W);
        }
    }
}

fn draw_icon(fb: &mut Framebuffer, fonts: &Fonts, icon: Icon, cx: i32, cy: i32, c: u8) {
    let (x, y) = (cx as f32, cy as f32);
    match icon {
        Icon::Page => {
            fb.stroke_rounded_rect(Rect::new(cx - 24, cy - 32, 48, 64), 3, 4, c);
            for k in 0..4 {
                fb.fill_rect(Rect::new(cx - 14, cy - 18 + k * 12, if k == 3 { 16 } else { 28 }, 3), c);
            }
        }
        Icon::Moon => {
            dot(fb, x - 2.0, y, 30.0, c);
            dot(fb, x + 12.0, y - 8.0, 26.0, PAPER);
            dot(fb, x + 20.0, y - 14.0, 3.0, c);
            dot(fb, x + 26.0, y + 8.0, 2.4, c);
        }
        Icon::Sun => {
            dot(fb, x, y, 15.0, c);
            for k in 0..8 {
                let a = (k as f32 * 45.0).to_radians();
                fb.draw_line_aa(x + 23.0 * a.cos(), y + 23.0 * a.sin(), x + 33.0 * a.cos(), y + 33.0 * a.sin(), 2.4, c);
            }
        }
        Icon::Wave => {
            for row in -1..=1 {
                let wy = y + row as f32 * 18.0;
                let mut prev = (x - 34.0, wy);
                for k in 1..=24 {
                    let t = k as f32 / 24.0;
                    let p = (x - 34.0 + 68.0 * t, wy + 6.0 * (t * 12.56).sin());
                    fb.draw_line_aa(prev.0, prev.1, p.0, p.1, 2.2, c);
                    prev = p;
                }
            }
        }
        Icon::Clock => {
            fb.draw_arc_aa(x, y, 30.0, 0.0, 360.0, 2.4, c);
            fb.draw_line_aa(x, y, x, y - 19.0, 2.4, c);
            fb.draw_line_aa(x, y, x + 13.0, y + 8.0, 2.4, c);
        }
        Icon::Text(t) => {
            let px = if t.len() > 2 { 44.0 } else { 58.0 };
            fb.draw_text_centered(&fonts.serif_bold, t, Rect::new(cx - 60, cy - 40, 120, 80), px, c, 0.0);
        }
        Icon::Tick => tick(fb, x, y, 26.0, 5.0, c),
        Icon::Spines => {
            for (k, (w, h)) in [(12, 52), (16, 62), (10, 46), (18, 58)].iter().enumerate() {
                fb.fill_rect(Rect::new(cx - 33 + [0, 15, 34, 47][k], cy + 31 - h, *w, *h), c);
            }
        }
        Icon::Thick => {
            fb.fill_rect(Rect::new(cx - 24, cy - 32, 48, 64), c);
            fb.fill_rect(Rect::new(cx - 24, cy - 20, 48, 3), PAPER);
            fb.fill_rect(Rect::new(cx - 24, cy + 17, 48, 3), PAPER);
        }
        Icon::Thin => {
            fb.fill_rect(Rect::new(cx - 6, cy - 32, 12, 64), c);
            fb.fill_rect(Rect::new(cx - 6, cy - 20, 12, 3), PAPER);
        }
        Icon::Path => {
            let p = [(x - 30.0, y + 18.0), (x - 8.0, y - 14.0), (x + 10.0, y + 12.0), (x + 30.0, y - 18.0)];
            for w in p.windows(2) {
                fb.draw_line_aa(w[0].0, w[0].1, w[1].0, w[1].1, 1.8, c);
            }
            for (px, py) in p {
                dot(fb, px, py, 7.0, c);
            }
        }
        Icon::Headphones => {
            fb.draw_arc_aa(x, y + 4.0, 27.0, -180.0, 0.0, 3.0, c);
            fb.fill_rounded_rect(Rect::new(cx - 33, cy + 2, 14, 28), 5, c);
            fb.fill_rounded_rect(Rect::new(cx + 19, cy + 2, 14, 28), 5, c);
        }
        Icon::Weekend => {
            for dx in [-34, 4] {
                fb.stroke_rounded_rect(Rect::new(cx + dx, cy - 15, 30, 30), 4, 3, c);
                tick(fb, (cx + dx + 15) as f32, y, 8.0, 2.0, c);
            }
        }
    }
}

fn draw_stamps(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, us: f32) {
    let cw = IN_W / 4;
    for (i, s) in rv.game.stamps.iter().enumerate() {
        let cx = IN_X + (i as i32 % 4) * cw + cw / 2;
        let y = TOP + (i as i32 / 4) * 322;
        let cy = y + 88;
        match s.day {
            Some(_) => {
                fb.stroke_circle(cx, cy, 78, 4, INK);
                fb.stroke_circle(cx, cy, 68, 2, INK);
                draw_icon(fb, fonts, s.icon, cx, cy, INK);
            }
            None => {
                // Dashed outline where the stamp will go
                for k in 0..24 {
                    let a = k as f32 * 15.0;
                    fb.draw_arc_aa(cx as f32, cy as f32, 76.0, a, a + 8.0, 0.8, MUTED);
                }
                draw_icon(fb, fonts, s.icon, cx, cy, 214);
            }
        }
        let got = s.day.is_some();
        let font = if got { &fonts.serif_bold } else { &fonts.serif };
        let mut px = 24.0 * us;
        while px > 18.0 && Framebuffer::measure_text(font, s.name, px, 0.0) > cw - 8 {
            px -= 0.5;
        }
        centered(fb, font, s.name, cx, y + 204, px, if got { INK } else { SUBTLE }, cw - 8);
        let sub = s.day.map_or_else(|| s.how.to_string(), |d| format!("{} {}", day_month(d), civil_from_days(d).0));
        centered_lines(fb, &fonts.serif_italic, &sub, cx, y + 236, 20.5 * us, MUTED, cw - 24, 2);
    }
}

fn draw_bingo(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, us: f32) {
    let b = &rv.game.bingo;
    let gap = 8;
    let side = (IN_W - gap * 3) / 4;
    for (i, s) in b.squares.iter().enumerate() {
        let r = Rect::new(IN_X + (i as i32 % 4) * (side + gap), TOP + 8 + (i as i32 / 4) * (side + gap), side, side);
        let ink = if s.done {
            fb.fill_rounded_rect(r, R_CARD, INK);
            tick(fb, (r.x + r.w / 2) as f32, (r.y + r.h - 44) as f32, 15.0, 3.0, PAPER);
            PAPER
        } else {
            fb.stroke_rounded_rect(r, R_CARD, 2, MUTED);
            INK
        };
        let px = 27.0 * us;
        let lines = wrap_text(&fonts.serif, s.text, px, side - 32, 4);
        let step = (px * 1.24) as i32;
        let mut y = r.y + (side - lines.len() as i32 * step) / 2 + (px * 0.86) as i32 - if s.done { 18 } else { 0 };
        for l in &lines {
            centered(fb, &fonts.serif, l, r.x + side / 2, y, px, ink, side - 20);
            y += step;
        }
    }
    let y = TOP + 4 * (side + gap) + 76;
    let done = b.squares.iter().filter(|s| s.done).count();
    let head = match (b.lines, done) {
        (_, 16) => "A full card".to_string(),
        (0, n) => format!("{n} of 16"),
        (l, n) => format!("{}, {n} of 16", plural(l, "line", "lines")),
    };
    let cx = IN_X + IN_W / 2;
    centered(fb, &fonts.serif_bold, &head, cx, y, 42.0 * us, INK, IN_W);
    let (yr, m, d) = civil_from_days(rv.stats.today);
    let next = if m == 12 { days_from_civil(yr + 1, 1, 1) } else { days_from_civil(yr, m + 1, 1) };
    let left = next - days_from_civil(yr, m, d);
    let note = format!("Squares tick themselves. A new card in {}.", plural(left as usize, "day", "days"));
    centered(fb, &fonts.serif_italic, &note, cx, y + 50, 26.0 * us, MUTED, IN_W);
}

fn draw_series(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, us: f32) {
    let all = &rv.game.paths;
    if all.is_empty() {
        empty_note(fb, fonts, "When two books of a series are on the Kindle, their path shows here.", TOP + 520, us);
        return;
    }
    for (i, p) in all.iter().skip(rv.pages.sub * PATHS).take(PATHS).enumerate() {
        let y = TOP + i as i32 * 310;
        if i > 0 {
            fb.hline(IN_X, y - 14, IN_W, 1, HAIRLINE);
        }
        let done = p.stops.iter().filter(|s| s.finished).count();
        let count = format!("{done} of {} finished", p.stops.len());
        let cw = Framebuffer::measure_text(&fonts.serif_italic, &count, 24.0 * us, 0.0);
        fb.draw_text(&fonts.serif_bold, &p.name, IN_X, y + 36, 32.0 * us, INK, 0.0, Some(IN_W - cw - 30));
        fb.draw_text(&fonts.serif_italic, &count, IN_X + IN_W - cw, y + 36, 24.0 * us, MUTED, 0.0, None);

        // A long series shows the stretch around the next book
        let at = p.stops.iter().position(|s| !s.finished).unwrap_or(p.stops.len() - 1);
        let from = at.saturating_sub(2).min(p.stops.len().saturating_sub(STOPS));
        let shown = &p.stops[from..(from + STOPS).min(p.stops.len())];
        let gap = IN_W / shown.len() as i32;
        let pos = |k: usize| {
            let wave = if (k + from) % 2 == 0 { 12 } else { -12 };
            (IN_X + gap * k as i32 + gap / 2, y + 112 + wave)
        };
        for k in 0..shown.len() {
            let (x1, y1) = pos(k);
            // From the book before this one, or in from the edge when the path runs on
            let (x0, y0) = if k > 0 { pos(k - 1) } else if from > 0 { (IN_X, y1) } else { continue };
            let walked = if k > 0 { shown[k - 1].finished } else { true };
            path_line(fb, (x0, y0), (x1, y1), walked);
        }
        if from + shown.len() < p.stops.len() {
            let a = pos(shown.len() - 1);
            path_line(fb, a, (IN_X + IN_W, a.1), false);
        }
        for (k, s) in shown.iter().enumerate() {
            let (cx, cy) = pos(k);
            let r = 32;
            fb.fill_circle(cx, cy, r + 6, PAPER);
            if s.finished {
                draw_goal_ring(fb, cx, cy, r, 1.0);
            } else {
                draw_goal_ring(fb, cx, cy, r, s.pct.min(99) as f32 / 100.0);
                fb.draw_text_centered(&fonts.serif, &s.index, Rect::new(cx - 30, cy - 30, 60, 60), 27.0, INK, 0.0);
            }
            let font = if k + from == at { &fonts.serif_bold } else { &fonts.serif };
            // "2 New Moon" already has its number on the path
            let title = s.title.strip_prefix(&format!("{} ", s.index)).unwrap_or(&s.title);
            let end = centered_lines(fb, font, title, cx, y + 196, 23.0 * us, INK, gap - 16, 2);
            if s.pct > 0 && !s.finished {
                centered(fb, &fonts.serif_italic, &format!("{}%", s.pct), cx, end + 2, 21.0 * us, MUTED, gap);
            }
        }
    }
}

fn path_line(fb: &mut Framebuffer, a: (i32, i32), b: (i32, i32), walked: bool) {
    let (x0, y0, x1, y1) = (a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32);
    if walked {
        fb.draw_line_aa(x0, y0, x1, y1, 2.6, INK);
        return;
    }
    let n = ((x1 - x0).abs() / 16.0) as i32;
    for k in 0..n {
        let t = (k as f32 + 0.5) / n as f32;
        dot(fb, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, 2.4, MUTED);
    }
}

fn draw_year(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, books: &[&Book], us: f32) {
    let st = rv.stats;
    let year = civil_from_days(st.today).0 - rv.pages.sub as i64;
    let (cell, cw, mh) = (31, IN_W / 4, 262);
    for m in 0..12i64 {
        let x = IN_X + (m as i32 % 4) * cw + 10;
        let y = TOP + (m as i32 / 4) * mh;
        draw_caps(fb, fonts, MONTHS[m as usize], x, y + 22, 18.0 * us, MUTED);
        let first = days_from_civil(year, m as u32 + 1, 1);
        let next = if m == 11 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, m as u32 + 2, 1) };
        let lead = stats::weekday_mon0(first);
        for day in first..next {
            let k = (day - first + lead) as i32;
            let r = Rect::new(x + (k % 7) * cell, y + 36 + (k / 7) * cell, cell - 4, cell - 4);
            if day > st.today {
                fb.fill_rect(Rect::new(r.x + r.w / 2 - 1, r.y + r.h / 2 - 1, 3, 3), HAIRLINE);
                continue;
            }
            let tone = heat_tone(st.secs_on(day));
            fb.fill_rounded_rect(r, 3, tone);
            if tone == PAPER {
                fb.stroke_rounded_rect(r, 3, 1, HAIRLINE);
            }
            if day == st.today {
                fb.stroke_rounded_rect(Rect::new(r.x - 3, r.y - 3, r.w + 6, r.h + 6), 4, 2, INK);
            }
        }
    }
    let y = TOP + 3 * mh + 14;
    fb.hline(IN_X, y, IN_W, 1, HAIRLINE);
    let s = game::year_summary(st, books, &rv.game.ledger, year);
    let figures = [
        (stats::fmt_hours(s.secs), "read"),
        (s.days.to_string(), if s.days == 1 { "day" } else { "days" }),
        (s.finished.to_string(), if s.finished == 1 { "book finished" } else { "books finished" }),
    ];
    draw_figures(fb, fonts, &figures, y + 24, us);
    let mut facts: Vec<(&str, String)> = Vec::new();
    if let Some((d, secs)) = s.best_day {
        facts.push(("Longest day", format!("{}, {}", day_month(d), stats::fmt_dur(secs))));
    }
    if let Some((t, secs)) = s.most_read {
        facts.push(("Most time with", format!("{t}, {}", stats::fmt_hours(secs))));
    }
    if let Some(t) = s.time_of_day {
        facts.push(("Mostly read", t.to_string()));
    }
    let mut fy = y + 224;
    for (k, v) in facts {
        let e = fb.draw_text(&fonts.serif_italic, k, IN_X + 10, fy, 26.0 * us, MUTED, 0.0, None);
        fb.draw_text(&fonts.serif, &v, e + 14, fy, 27.0 * us, INK, 0.0, Some(IN_X + IN_W - e - 24));
        fy += 48;
    }
}

/// Three figures across, divided by hairlines, 150 px deep.
fn draw_figures(fb: &mut Framebuffer, fonts: &Fonts, figures: &[(String, &str); 3], y: i32, us: f32) {
    let cw = IN_W / 3;
    for (i, (big, cap)) in figures.iter().enumerate() {
        let x = IN_X + i as i32 * cw;
        if i > 0 {
            fb.fill_rect(Rect::new(x - 1, y, 1, 124), HAIRLINE);
        }
        fb.draw_text_centered(&fonts.serif_bold, big, Rect::new(x, y, cw, 84), 56.0, INK, 0.0);
        let w = caps_width(fonts, cap, 19.0 * us);
        draw_caps(fb, fonts, cap, x + (cw - w) / 2, y + 116, 19.0 * us, MUTED);
    }
}

fn draw_month(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, books: &[&Book], us: f32) {
    let st = rv.stats;
    let (this, last) = game::race(st);
    let m = civil_from_days(st.today).1 as usize - 1;
    let (name, before) = (MONTH_NAMES[m], MONTH_NAMES[(m + 11) % 12]);
    let now = *this.last().unwrap_or(&0);
    let then = last.get(this.len() - 1).or(last.last()).copied().unwrap_or(0);

    let head = if now.abs_diff(then) < 60 {
        format!("Level with {before}")
    } else {
        format!("{} {} than {before}", stats::fmt_dur(now.abs_diff(then)), if now > then { "more" } else { "less" })
    };
    fb.draw_text(&fonts.serif_bold, &head, IN_X, TOP + 56, 46.0 * us, INK, 0.0, Some(IN_W));
    let sub = if then < 60 {
        format!("{} so far, and none by this day in {before}", stats::fmt_dur(now))
    } else {
        format!("{} so far, against {} by this day in {before}", stats::fmt_dur(now), stats::fmt_dur(then))
    };
    fb.draw_text(&fonts.serif_italic, &sub, IN_X, TOP + 106, 27.0 * us, SUBTLE, 0.0, Some(IN_W));

    // Running totals through each month
    let plot = Rect::new(IN_X + 96, TOP + 180, IN_W - 96 - 170, 640);
    let top = this.iter().chain(&last).copied().max().unwrap_or(0).max(600);
    let step = [300, 600, 900, 1800, 3600, 7200, 18_000, 36_000, 72_000].into_iter().find(|s| top.div_ceil(*s) <= 4).unwrap_or(180_000);
    let ymax = top.div_ceil(step) * step;
    let px = |d: usize| plot.x as f32 + plot.w as f32 * d as f32 / 30.0;
    let py = |s: u32| (plot.y + plot.h) as f32 - plot.h as f32 * s as f32 / ymax as f32;
    for k in 0..=ymax / step {
        let y = py(k * step) as i32;
        fb.hline(plot.x, y, plot.w, 1, if k == 0 { MUTED } else { 225 });
        let l = if k == 0 { "0".to_string() } else if step < 3600 { stats::fmt_dur(k * step) } else { format!("{} h", k * step / 3600) };
        let w = Framebuffer::measure_text(&fonts.serif, &l, 21.0 * us, 0.0);
        fb.draw_text(&fonts.serif, &l, plot.x - 14 - w, y + 7, 21.0 * us, MUTED, 0.0, None);
    }
    for d in [1usize, 8, 15, 22, 29] {
        centered(fb, &fonts.serif, &d.to_string(), px(d - 1) as i32, plot.y + plot.h + 36, 21.0 * us, MUTED, 80);
    }
    for (line, w, c) in [(&last, 1.4, MUTED), (&this, 3.0, INK)] {
        for (d, p) in line.windows(2).enumerate() {
            fb.draw_line_aa(px(d), py(p[0]), px(d + 1), py(p[1]), w, c);
        }
    }
    let (tx, ty) = (px(this.len() - 1), py(now));
    dot(fb, tx, ty, 11.0, PAPER);
    dot(fb, tx, ty, 8.0, INK);
    // Names at the line ends, pushed apart when they would touch
    let (ly, lx) = (py(*last.last().unwrap_or(&0)), px(last.len() - 1));
    let near = (tx - lx).abs() < 220.0 && (ty - ly).abs() < 36.0;
    let nudge = if near { if ty <= ly { -20.0 } else { 26.0 } } else { 0.0 };
    fb.draw_text(&fonts.serif, before, lx as i32 + 16, (ly + 8.0 - nudge * 0.6) as i32, 25.0 * us, MUTED, 0.0, None);
    fb.draw_text(&fonts.serif_bold, name, tx as i32 + 18, (ty + 8.0 + nudge) as i32, 26.0 * us, INK, 0.0, None);

    // This book's pace beside the usual one
    let y = plot.y + plot.h + 130;
    fb.hline(IN_X, y - 56, IN_W, 1, HAIRLINE);
    draw_caps(fb, fonts, "Pace", IN_X, y, 19.0 * us, MUTED);
    let Some(usual) = st.pages_per_hour() else {
        fb.draw_text(&fonts.serif_italic, "Shows once KOReader has timed a few pages.", IN_X, y + 50, 26.0 * us, MUTED, 0.0, Some(IN_W));
        return;
    };
    let mut lines = vec![("All your books".to_string(), usual)];
    let current = books.iter().min_by_key(|b| b.recent_rank).and_then(|b| Some((b, st.stat_for(b)?)));
    if let Some((b, s)) = current.filter(|(_, s)| s.read_pages >= 20 && s.read_secs > 0) {
        lines.insert(0, (b.title.clone(), (s.read_pages as f32 * 3600.0 / s.read_secs as f32).round() as u32));
    }
    let most = lines.iter().map(|l| l.1).max().unwrap_or(1).max(1);
    for (i, (who, pace)) in lines.iter().enumerate() {
        let ly = y + 54 + i as i32 * 56;
        fb.draw_text(&fonts.serif, who, IN_X, ly, 26.0 * us, INK, 0.0, Some(380));
        let w = (300 * pace / most) as i32;
        fb.fill_rounded_rect(Rect::new(IN_X + 400, ly - 18, w.max(6), 16), 4, if i == 0 { INK } else { MUTED });
        fb.draw_text(&fonts.serif, &format!("{pace} pages an hour"), IN_X + 400 + w + 16, ly, 25.0 * us, SUBTLE, 0.0, None);
    }
}

fn draw_pick(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, us: f32) {
    let Some(d) = &rv.pages.picked else {
        empty_note(fb, fonts, "No unread books left to draw from.", TOP + 520, us);
        return;
    };
    let b = &d.book;
    let (w, h) = (440, 620);
    let card = Rect::new(IN_X + (IN_W - w) / 2, TOP + 24, w, h);
    // The rest of the deck behind it
    for k in [3, 2, 1] {
        let r = Rect::new(card.x + k * 9, card.y + k * 7, w, h);
        fb.fill_rect(r, PAPER);
        fb.stroke_rounded_rect(r, 2, 2, MUTED);
    }
    draw_cover_box(fb, fonts, Some(b), card, false);
    let cx = IN_X + IN_W / 2;
    let mut y = centered_lines(fb, &fonts.serif_bold, &b.title, cx, card.y + h + 90, 46.0 * us, INK, IN_W, 2);
    centered(fb, &fonts.serif_italic, &b.author, cx, y, 30.0 * us, SUBTLE, IN_W);
    y += 46;
    let mut facts: Vec<String> = b.series_label().into_iter().collect();
    if let Some(words) = d.info.words {
        let secs = rv.stats.stat_for(b).and_then(|_| rv.stats.secs_left(b)).unwrap_or(words * 60 / 250);
        facts.push(format!("about {} to read", stats::fmt_hours(secs)));
    }
    centered(fb, &fonts.serif, &facts.join("  ·  "), cx, y, 25.0 * us, MUTED, IN_W);
    y += 60;
    let px = 26.0 * us;
    let step = (px * 1.4) as i32;
    let room = ((FOOT - 24 - y) / step).max(0) as usize;
    if let Some(text) = d.info.description.as_ref().filter(|_| room > 0) {
        for l in wrap_text(&fonts.serif, text, px, IN_W, room) {
            fb.draw_text(&fonts.serif, &l, IN_X, y, px, INK, 0.0, Some(IN_W));
            y += step;
        }
    }
    fb.hline(IN_X, FOOT - 6, IN_W, 1, HAIRLINE);
    draw_action(fb, fonts, PICK_OPEN, "Read this one", true, 28.0 * us);
    draw_action(fb, fonts, PICK_AGAIN, "Draw again", false, 28.0 * us);
    fb.fill_rect(Rect::new(IN_X + IN_W / 2, FOOT + 20, 1, 48), HAIRLINE);
}

/// The finished book's highlights, the chosen one first in turn.
pub fn finish_quotes<'a>(f: &Finished, quotes: &'a [Highlight]) -> Vec<&'a Highlight> {
    quotes.iter().filter(|q| q.path.file_name().map_or(false, |n| n.to_string_lossy() == f.key.as_str())).collect()
}

fn draw_finish(fb: &mut Framebuffer, fonts: &Fonts, rv: &ReadingView, books: &[&Book], us: f32) {
    let g = rv.game;
    let Some((nth, f)) = rv.pages.finish.as_ref().and_then(|k| g.ledger.iter().enumerate().find(|(_, f)| f.key == *k)) else {
        return;
    };
    let cover = Rect::new(IN_X, TOP + 10, 280, 400);
    match books.iter().find(|b| game::book_key(b) == f.key) {
        Some(b) => draw_cover_box(fb, fonts, Some(b), cover, true),
        None => gencover::draw(fb, fonts, &f.title, &f.author, cover, 0),
    }
    let tx = cover.x + cover.w + 48;
    let tw = IN_X + IN_W - tx;
    let mut y = TOP + 64;
    for l in wrap_text(&fonts.serif_bold, &f.title, 54.0 * us, tw, 3) {
        fb.draw_text(&fonts.serif_bold, &l, tx, y, 54.0 * us, INK, 0.0, Some(tw));
        y += (58.0 * us) as i32;
    }
    fb.draw_text(&fonts.serif_italic, &f.author, tx, y, 32.0 * us, SUBTLE, 0.0, Some(tw));
    let (yr, _, _) = civil_from_days(f.day);
    let this_year = g.ledger[..=nth].iter().filter(|o| civil_from_days(o.day).0 == yr).count();
    let line = format!("{} {yr}  ·  book {this_year} of the year", day_month(f.day));
    fb.draw_text(&fonts.serif, &line, tx, y + 60, 27.0 * us, INK, 0.0, Some(tw));
    if f.pages > 0 {
        fb.draw_text(&fonts.serif, &format!("About {} printed pages", fmt_count(f.pages)), tx, y + 104, 27.0 * us, SUBTLE, 0.0, Some(tw));
    }

    let r = game::book_reading(rv.stats, f.stat(rv.stats));
    let y = cover.y + cover.h + 44;
    fb.hline(IN_X, y, IN_W, 1, HAIRLINE);
    if r.days.is_empty() {
        empty_note(fb, fonts, "KOReader has no reading times for this one.", y + 150, us);
    } else {
        let figures = [
            (r.days.len().to_string(), if r.days.len() == 1 { "day" } else { "days" }),
            (stats::fmt_hours(r.total), "reading"),
            (stats::fmt_hours(r.longest), "longest session"),
        ];
        draw_figures(fb, fonts, &figures, y + 24, us);
        // A bar for every day from the first page to the last
        let (a, b) = (r.days[0].0, r.days[r.days.len() - 1].0);
        let n = (b - a + 1) as i32;
        let base = y + 290;
        let slot = (IN_W / n).clamp(1, 60);
        let x0 = IN_X + (IN_W - slot * n).max(0) / 2;
        let most = r.days.iter().map(|d| d.1).max().unwrap_or(1).max(1);
        fb.hline(IN_X, base, IN_W, 1, MUTED);
        for (d, s) in &r.days {
            let x = if slot * n > IN_W { IN_X + ((d - a) * (IN_W - 3) as i64 / n as i64) as i32 } else { x0 + (d - a) as i32 * slot };
            let h = (90 * s / most).max(3) as i32;
            fb.fill_rect(Rect::new(x, base - h, (slot - 2).clamp(2, 26), h), INK);
        }
        fb.draw_text(&fonts.serif_italic, &day_month(a), IN_X, base + 34, 22.0 * us, MUTED, 0.0, None);
        if a != b {
            let e = day_month(b);
            let w = Framebuffer::measure_text(&fonts.serif_italic, &e, 22.0 * us, 0.0);
            fb.draw_text(&fonts.serif_italic, &e, IN_X + IN_W - w, base + 34, 22.0 * us, MUTED, 0.0, None);
        }
    }

    let qs = finish_quotes(f, rv.quotes);
    if let Some(q) = qs.get(f.quote % qs.len().max(1)) {
        fb.hline(IN_X, QUOTE.y - 10, IN_W, 1, HAIRLINE);
        draw_caps(fb, fonts, "Favourite highlight", IN_X, QUOTE.y + 44, 19.0 * us, MUTED);
        if qs.len() > 1 {
            let l = format!("Tap for another, {} of {}", f.quote % qs.len() + 1, qs.len());
            let w = Framebuffer::measure_text(&fonts.serif_italic, &l, 23.0 * us, 0.0);
            fb.draw_text(&fonts.serif_italic, &l, IN_X + IN_W - w, QUOTE.y + 44, 23.0 * us, MUTED, 0.0, None);
        }
        let px = 34.0 * us;
        let mut qy = QUOTE.y + 108;
        for l in wrap_text(&fonts.serif_italic, &format!("\u{201c}{}\u{201d}", q.text), px, IN_W, 6) {
            fb.draw_text(&fonts.serif_italic, &l, IN_X, qy, px, INK, 0.0, Some(IN_W));
            qy += (px * 1.34) as i32;
        }
    }
}

// ---------------------------------------------------------------- a book's highlights

/// A book's highlights as laid out on the page: which are shown, and where.
pub struct NotesView {
    pub book: Book,
    notes: Vec<Note>,
    /// Each tag and how many highlights carry it; each tag's symbol
    tags: Vec<(String, usize)>,
    pub symbols: HashMap<String, String>,
    filter: Option<String>,
    /// The highlight that was tapped to get here
    focus: Option<usize>,
    us: f32,
    /// Each screenful: the highlights on it and where each is
    screens: Vec<Vec<(usize, Rect)>>,
    /// The tag buttons along the top: None shows them all
    chips: Vec<(Rect, Option<String>)>,
}

const CHIP_H: i32 = 58;
const CHIPS_Y: i32 = TOP + 138;
const OPEN_BOOK: Rect = Rect { x: IN_X + IN_W - 240, y: TOP + 40, w: 240, h: 76 };

impl NotesView {
    fn chip_label(&self, tag: &Option<String>) -> (Option<&str>, String) {
        match tag {
            None => (None, format!("All  {}", self.notes.len())),
            Some(t) => {
                let n = self.tags.iter().find(|(k, _)| k == t).map_or(0, |c| c.1);
                (self.symbols.get(t).map(String::as_str), format!("#{t}  {n}"))
            }
        }
    }

    fn lay_out(&mut self, fonts: &Fonts) {
        let us = self.us;
        // Tag buttons, at most two rows of them
        self.chips.clear();
        let mut top = TOP + 150;
        if !self.tags.is_empty() {
            let (mut x, mut y) = (IN_X, CHIPS_Y);
            for tag in std::iter::once(None).chain(self.tags.iter().map(|(t, _)| Some(t.clone()))) {
                let (sym, label) = self.chip_label(&tag);
                let w = tag_width(fonts, sym, &label, 24.0 * us) + 40;
                if x + w > IN_X + IN_W {
                    if y > CHIPS_Y {
                        break;
                    }
                    x = IN_X;
                    y += CHIP_H + 12;
                }
                self.chips.push((Rect::new(x, y, w, CHIP_H), tag));
                x += w + 14;
            }
            top = y + CHIP_H + 34;
        }
        let shown: Vec<usize> = (0..self.notes.len())
            .filter(|i| self.filter.as_ref().map_or(true, |f| self.notes[*i].tags().contains(f)))
            .collect();
        let mut screens: Vec<Vec<(usize, Rect)>> = vec![Vec::new()];
        let mut y = top;
        let mut prev: Option<usize> = None;
        for i in shown {
            let first = screens.last().unwrap().is_empty();
            let mut h = draw_note(None, fonts, &self.notes[i], &self.symbols, show_chapter(&self.notes, prev, i, first), 0, us, false);
            if !first && y + h > NOTES_BOTTOM {
                screens.push(Vec::new());
                y = top;
                h = draw_note(None, fonts, &self.notes[i], &self.symbols, show_chapter(&self.notes, prev, i, true), 0, us, false);
            }
            screens.last_mut().unwrap().push((i, Rect::new(IN_X - 30, y, IN_W + 30, h - 20)));
            y += h;
            prev = Some(i);
        }
        if screens.last().map_or(false, |s| s.is_empty()) && screens.len() > 1 {
            screens.pop();
        }
        self.screens = screens;
    }
}

const NOTES_BOTTOM: i32 = FOOT - 20;

/// A chapter heading goes over the first highlight in each chapter, and at the top of each screen.
fn show_chapter(notes: &[Note], prev: Option<usize>, i: usize, first_on_screen: bool) -> bool {
    notes[i].chapter.is_some() && (first_on_screen || prev.map_or(true, |p| notes[p].chapter != notes[i].chapter))
}

/// Emoji from the emoji font, other symbols from FreeSerif.
fn symbol_font<'a>(fonts: &'a Fonts, s: &str) -> &'a fontdue::Font {
    match s.chars().next() {
        Some(c) if fonts.emoji.lookup_glyph_index(c) != 0 => &fonts.emoji,
        _ => &fonts.symbols,
    }
}

fn tag_width(fonts: &Fonts, sym: Option<&str>, label: &str, px: f32) -> i32 {
    let s = sym.map_or(0, |s| Framebuffer::measure_text(symbol_font(fonts, s), s, px * 1.1, 0.0) + 10);
    s + Framebuffer::measure_text(&fonts.serif_bold, label, px, 0.0)
}

/// A tag as its symbol, if it has one, and its name; returns the width drawn.
fn draw_tag(fb: &mut Framebuffer, fonts: &Fonts, sym: Option<&str>, label: &str, x: i32, base: i32, px: f32, color: u8) -> i32 {
    let mut at = x;
    if let Some(s) = sym {
        let font = symbol_font(fonts, s);
        fb.draw_text(font, s, at, base + 2, px * 1.1, color, 0.0, None);
        at += Framebuffer::measure_text(font, s, px * 1.1, 0.0) + 10;
    }
    fb.draw_text(&fonts.serif_bold, label, at, base, px, color, 0.0, None);
    at + Framebuffer::measure_text(&fonts.serif_bold, label, px, 0.0) - x
}

/// Draws one highlight from `y` (or only measures it, without a framebuffer); returns its height.
fn draw_note(mut fb: Option<&mut Framebuffer>, fonts: &Fonts, n: &Note, symbols: &HashMap<String, String>, chapter: bool, y: i32, us: f32, focus: bool) -> i32 {
    let mut at = y;
    if let (true, Some(c)) = (chapter, &n.chapter) {
        if let Some(fb) = fb.as_deref_mut() {
            let label: String = c.chars().take(60).collect();
            draw_caps(fb, fonts, &label, IN_X, at + 30, 19.0 * us, MUTED);
        }
        at += 66;
    }
    let text_top = at;
    let px = 31.0 * us;
    let step = (px * 1.38) as i32;
    for l in wrap_text(&fonts.serif, &n.text, px, IN_W, 20) {
        at += step;
        if let Some(fb) = fb.as_deref_mut() {
            fb.draw_text(&fonts.serif, &l, IN_X, at, px, INK, 0.0, Some(IN_W));
        }
    }
    if let Some(note) = n.note_text() {
        let npx = 27.0 * us;
        let nstep = (npx * 1.38) as i32;
        let top = at + 18;
        at += 12;
        for l in wrap_text(&fonts.serif_italic, &note, npx, IN_W - 30, 8) {
            at += nstep;
            if let Some(fb) = fb.as_deref_mut() {
                fb.draw_text(&fonts.serif_italic, &l, IN_X + 30, at, npx, SUBTLE, 0.0, Some(IN_W - 30));
            }
        }
        if let Some(fb) = fb.as_deref_mut() {
            fb.fill_rect(Rect::new(IN_X + 4, top, 3, at - top + 10), INK);
        }
    }
    let tags = n.tags();
    if !tags.is_empty() {
        let tpx = 23.0 * us;
        at += (tpx * 1.9) as i32;
        if let Some(fb) = fb.as_deref_mut() {
            let mut x = IN_X;
            for t in &tags {
                let label = format!("#{t}");
                let sym = symbols.get(t).map(String::as_str);
                if x > IN_X && x + tag_width(fonts, sym, &label, tpx) > IN_X + IN_W {
                    break;
                }
                x += draw_tag(fb, fonts, sym, &label, x, at, tpx, INK) + 28;
            }
        }
    }
    let meta: Vec<String> = n.page.map(|p| format!("Page {p}")).into_iter().chain(n.day.as_deref().map(full_date)).collect();
    if !meta.is_empty() {
        at += (34.0 * us) as i32;
        if let Some(fb) = fb.as_deref_mut() {
            fb.draw_text(&fonts.serif_italic, &meta.join("  ·  "), IN_X, at, 22.0 * us, MUTED, 0.0, Some(IN_W));
        }
    }
    // The highlight that was tapped to get here, marked down the margin
    if let (true, Some(fb)) = (focus, fb) {
        fb.fill_rect(Rect::new(IN_X - 24, text_top + 10, 6, at - text_top), INK);
    }
    at + 46 - y
}

fn full_date(ymd: &str) -> String {
    match stats::parse_ymd(ymd).map(civil_from_days) {
        Some((y, m, d)) => format!("{d} {} {y}", MONTH_NAMES[(m as usize).clamp(1, 12) - 1]),
        None => ymd.to_string(),
    }
}

fn draw_highlights(fb: &mut Framebuffer, fonts: &Fonts, pg: &Pages, us: f32) {
    let Some(v) = &pg.notes else { return };
    let tpx = 42.0 * us;
    let link_x = draw_link_right(fb, fonts, OPEN_BOOK, "Open book", TOP + 88, 27.0 * us);
    fb.draw_text(&fonts.serif_bold, &v.book.title, IN_X, TOP + 36, tpx, INK, 0.0, Some(IN_W));
    let with_notes = v.notes.iter().filter(|n| n.note_text().is_some()).count();
    let mut sub = vec![v.book.author.clone(), plural(v.notes.len(), "highlight", "highlights")];
    if with_notes > 0 {
        sub.push(plural(with_notes, "note", "notes"));
    }
    fb.draw_text(&fonts.serif_italic, &sub.join("  ·  "), IN_X, TOP + 88, 27.0 * us, SUBTLE, 0.0, Some(link_x - IN_X - 24));
    fb.hline(IN_X, TOP + 118, IN_W, 1, HAIRLINE);
    if v.notes.is_empty() {
        empty_note(fb, fonts, "Nothing highlighted in this book yet.", TOP + 400, us);
        return;
    }
    for (r, tag) in &v.chips {
        let (sym, label) = v.chip_label(tag);
        let on = *tag == v.filter;
        if on {
            fb.fill_rounded_rect(*r, r.h / 2, INK);
        } else {
            fb.stroke_rounded_rect(*r, r.h / 2, 2, INK);
        }
        let base = r.y + r.h / 2 + (24.0 * us * 0.36) as i32;
        draw_tag(fb, fonts, sym, &label, r.x + 20, base, 24.0 * us, if on { PAPER } else { INK });
    }
    let Some(screen) = v.screens.get(pg.sub) else { return };
    let mut prev: Option<usize> = None;
    for (k, (i, r)) in screen.iter().enumerate() {
        let chapter = show_chapter(&v.notes, prev, *i, k == 0);
        draw_note(Some(&mut *fb), fonts, &v.notes[*i], &v.symbols, chapter, r.y, us, v.focus == Some(*i));
        prev = Some(*i);
    }
}
