//! The small menu a book gets when it is held: open it, see its highlights, change whether it
//! is read, its details, or remove it.

use crate::fb::{Fonts, Framebuffer, Rect};
use crate::sys::Book;
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Open,
    Highlights,
    Want,
    Finish,
    NotStarted,
    About,
    Remove,
}

pub struct BookMenu {
    pub book: Book,
    /// The book's place on screen, which the menu sits beside
    pub anchor: Rect,
    pub notes: usize,
    /// On the Want to read list
    pub wanted: bool,
    pub confirm_remove: bool,
}

const W: i32 = 560;
const HEAD: i32 = 92;
const ROW: i32 = 86;

impl BookMenu {
    pub fn new(book: &Book, anchor: Rect, want: &[String]) -> Self {
        let wanted = want.contains(&shelves::key_of(book));
        Self { book: book.clone(), anchor, notes: notes::book_notes(&book.path).len(), wanted, confirm_remove: false }
    }

    fn items(&self) -> Vec<Item> {
        let b = &self.book;
        let started = b.finished || shelves::started(b);
        let mut out = vec![Item::Open];
        if self.notes > 0 {
            out.push(Item::Highlights);
        }
        // Only books not yet begun go on the list; a listed one can always come off it
        if self.wanted || !started {
            out.push(Item::Want);
        }
        out.push(Item::Finish);
        if started {
            out.push(Item::NotStarted);
        }
        out.extend([Item::About, Item::Remove]);
        out
    }

    /// The card, and each item's row in it: below the book, or above it near the foot of the screen.
    pub fn rects(&self) -> (Rect, Vec<(Item, Rect)>) {
        let items = self.items();
        let h = HEAD + ROW * items.len() as i32 + 8;
        let a = self.anchor;
        let x = (a.x + a.w / 2 - W / 2).clamp(MARGIN, SCREEN_W as i32 - MARGIN - W);
        let below = a.y + a.h + 12;
        let y = if below + h <= SCREEN_H as i32 - 24 { below } else { (a.y - 12 - h).max(STATUS_H + 12) };
        let card = Rect::new(x, y, W, h);
        let rows = items.into_iter().enumerate().map(|(i, it)| (it, Rect::new(x, y + HEAD + ROW * i as i32, W, ROW))).collect();
        (card, rows)
    }

    /// The item tapped, or None for a tap outside the menu.
    pub fn tap(&self, x: i32, y: i32) -> Option<Option<Item>> {
        let (card, rows) = self.rects();
        if !card.contains(x, y) {
            return None;
        }
        Some(rows.into_iter().find(|(_, r)| r.contains(x, y)).map(|(it, _)| it))
    }

    fn label(&self, it: Item) -> String {
        match it {
            Item::Open => "Open".into(),
            Item::Highlights => format!("Highlights  ·  {}", self.notes),
            Item::Want if self.wanted => "Remove from Want to read".into(),
            Item::Want => "Want to read".into(),
            Item::Finish if self.book.finished => "Mark as unread".into(),
            Item::Finish => "Mark as finished".into(),
            Item::NotStarted => "Mark as not started".into(),
            Item::About => "About this book".into(),
            Item::Remove if self.confirm_remove => "Tap again to remove".into(),
            Item::Remove => "Remove from library".into(),
        }
    }
}

pub fn draw(fb: &mut Framebuffer, fonts: &Fonts, m: &BookMenu, us: f32) {
    let (card, rows) = m.rects();
    draw_sheet_frame(fb, card, -1, true);
    let tx = card.x + 32;
    let tw = card.w - 64;
    fb.draw_text(&fonts.serif_bold, &m.book.title, tx, card.y + 52, 30.0 * us, INK, 0.0, Some(tw));
    fb.draw_text(&fonts.serif_italic, &m.book.author, tx, card.y + 82, 22.0 * us, SUBTLE, 0.0, Some(tw));
    for (it, r) in &rows {
        fb.hline(card.x + 20, r.y, card.w - 40, 1, HAIRLINE);
        let px = 29.0 * us;
        let base = r.y + r.h / 2 + (px * 0.35) as i32;
        if *it == Item::Remove && m.confirm_remove {
            fb.fill_rect(Rect::new(card.x + 3, r.y + 1, card.w - 6, r.h - 4), INK);
            fb.draw_text(&fonts.serif_bold, &m.label(*it), tx, base, px, PAPER, 0.0, Some(tw));
            continue;
        }
        let font = if *it == Item::Open { &fonts.serif_bold } else { &fonts.serif };
        fb.draw_text(font, &m.label(*it), tx, base, px, INK, 0.0, Some(tw));
        if matches!(it, Item::Highlights | Item::About) {
            draw_chevron(fb, (r.x + r.w - 40) as f32, (base - (px * 0.34) as i32) as f32, px * 0.27, 1.0, 1.6, INK);
        }
    }
}
