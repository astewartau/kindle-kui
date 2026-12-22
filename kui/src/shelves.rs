//! The library's shelves: Want to read (the reader's own list), Reading and Read (from
//! KOReader's progress and status), and All.

use crate::sys::{self, Book, SortMode};
use std::fs;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shelf {
    All,
    Want,
    Reading,
    Read,
}

pub const SHELVES: [Shelf; 4] = [Shelf::All, Shelf::Want, Shelf::Reading, Shelf::Read];

const WANT_PATH: &str = "/mnt/us/apps/kui/want.txt";

impl Shelf {
    pub fn label(self) -> &'static str {
        match self {
            Shelf::All => "All",
            Shelf::Want => "Want to read",
            Shelf::Reading => "Reading",
            Shelf::Read => "Read",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Shelf::All => "all",
            Shelf::Want => "want",
            Shelf::Reading => "reading",
            Shelf::Read => "read",
        }
    }

    pub fn from_key(k: &str) -> Option<Shelf> {
        SHELVES.into_iter().find(|s| s.key() == k)
    }

    /// What the shelf says when it has nothing on it.
    pub fn empty_note(self) -> &'static str {
        match self {
            Shelf::All => "No books found in /mnt/us/documents/Books",
            Shelf::Want => "Nothing here yet. Hold a book you haven't started and choose Want to read.",
            Shelf::Reading => "Nothing on the go. Books you've started gather here.",
            Shelf::Read => "Books you finish gather here.",
        }
    }
}

/// A book is on the reader's list under its file name, the same key the reading ledger uses.
pub fn key_of(b: &Book) -> String {
    b.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn started(b: &Book) -> bool {
    b.progress_pct.map_or(false, |p| p > 0) || b.recent_rank != usize::MAX
}

/// The shelf a book sits on: finished books are Read, started ones Reading, and the rest Want to
/// read if they are on the reader's list. A book put back to not started returns to that list.
pub fn shelf_of(b: &Book, want: &[String]) -> Option<Shelf> {
    if b.is_finished() {
        Some(Shelf::Read)
    } else if started(b) {
        Some(Shelf::Reading)
    } else if want.contains(&key_of(b)) {
        Some(Shelf::Want)
    } else {
        None
    }
}

/// The books on one shelf, and how many each shelf holds.
pub struct ShelfView {
    pub shelf: Shelf,
    pub books: Vec<Book>,
    pub counts: [usize; 4],
}

/// `books` is the library without the current book, which has the Continue Reading card. All
/// leaves it there; the other shelves include it, so their counts match what they show.
pub fn shelve(books: &[Book], recent: Option<&Book>, shelf: Shelf, want: &[String], sort: SortMode) -> ShelfView {
    let mut counts = [0; 4];
    counts[0] = books.len() + recent.is_some() as usize;
    for b in books.iter().chain(recent) {
        if let Some(s) = shelf_of(b, want) {
            counts[SHELVES.iter().position(|x| *x == s).unwrap()] += 1;
        }
    }
    let books = match shelf {
        Shelf::All => books.to_vec(),
        _ => {
            let mut on: Vec<Book> = books.iter().chain(recent).filter(|b| shelf_of(b, want) == Some(shelf)).cloned().collect();
            sys::sort_books(&mut on, sort);
            on
        }
    };
    ShelfView { shelf, books, counts }
}

pub fn load_want() -> Vec<String> {
    parse_want(&fs::read_to_string(WANT_PATH).unwrap_or_default())
}

fn parse_want(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// Add the book to the Want to read list, or take it off.
pub fn toggle_want(want: &mut Vec<String>, b: &Book) {
    let k = key_of(b);
    match want.iter().position(|w| *w == k) {
        Some(i) => {
            want.remove(i);
        }
        None => want.push(k),
    }
    let tmp = format!("{WANT_PATH}.tmp");
    if fs::write(&tmp, want.iter().map(|w| format!("{w}\n")).collect::<String>()).is_ok() {
        let _ = fs::rename(&tmp, WANT_PATH);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn book(name: &str, pct: Option<u8>, rank: usize, finished: bool) -> Book {
        Book {
            title: name.into(),
            author: String::new(),
            ext: "EPUB".into(),
            path: PathBuf::from(format!("/b/{name}.epub")),
            progress_pct: pct,
            series: None,
            series_index: None,
            recent_rank: rank,
            finished,
            status_date: None,
            md5: None,
        }
    }

    #[test]
    fn books_fall_onto_one_shelf() {
        let want = parse_want("C.epub\n\nD.epub\n");
        let books = [
            book("A", Some(100), 3, false),
            book("B", Some(40), 1, false),
            book("C", None, usize::MAX, false),
            book("D", Some(20), 2, false),
            book("E", None, usize::MAX, false),
        ];
        let recent = book("F", Some(10), 0, false);
        let shelves: Vec<_> = books.iter().map(|b| shelf_of(b, &want)).collect();
        assert_eq!(shelves, [Some(Shelf::Read), Some(Shelf::Reading), Some(Shelf::Want), Some(Shelf::Reading), None]);

        let v = shelve(&books, Some(&recent), Shelf::Reading, &want, SortMode::Recent);
        assert_eq!(v.books.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(), ["F", "B", "D"]);
        assert_eq!(v.counts, [6, 1, 3, 1]);
        assert_eq!(shelve(&books, Some(&recent), Shelf::All, &want, SortMode::Recent).books.len(), 5);
    }
}
