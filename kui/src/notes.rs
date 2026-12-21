//! A book's highlights and notes, read from KOReader's sidecar (`.sdr/metadata.<ext>.lua`).

use std::path::Path;

/// One highlighted passage, with the note written on it if any.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub text: String,
    pub note: Option<String>,
    pub chapter: Option<String>,
    pub page: Option<u32>,
    /// "YYYY-MM-DD"
    pub day: Option<String>,
    /// Where KOReader puts it: an xpointer, or a page number in fixed-layout books
    pub pos: Option<String>,
}

impl Note {
    /// The note's `#tags`, lower-cased, in the order written.
    pub fn tags(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for w in self.note.as_deref().unwrap_or("").split_whitespace() {
            let t = w.trim_end_matches(|c: char| !c.is_alphanumeric());
            if let Some(tag) = t.strip_prefix('#').filter(|t| !t.is_empty() && !t.starts_with('#')) {
                let tag = tag.to_lowercase();
                if !out.contains(&tag) {
                    out.push(tag);
                }
            }
        }
        out
    }

    /// The note without its tags, if anything else was written.
    pub fn note_text(&self) -> Option<String> {
        let words: Vec<&str> = self.note.as_deref()?.split_whitespace().filter(|w| !(w.starts_with('#') && w.len() > 1)).collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

/// Each tag's symbol, from the tag list KOReader's highlights patch keeps: "tag symbol" lines.
pub fn tag_symbols() -> std::collections::HashMap<String, String> {
    parse_tag_symbols(&std::fs::read_to_string("/mnt/us/apps/kui/tags.txt").unwrap_or_default())
}

fn parse_tag_symbols(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let (tag, sym) = l.trim().split_once(char::is_whitespace)?;
            let sym = sym.trim();
            (!sym.is_empty()).then(|| (tag.to_lowercase(), sym.to_string()))
        })
        .collect()
}

/// Every tag in the book with how many highlights carry it, most used first.
pub fn tag_counts(notes: &[Note]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for t in notes.iter().flat_map(Note::tags) {
        match counts.iter_mut().find(|(k, _)| *k == t) {
            Some(c) => c.1 += 1,
            None => counts.push((t, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    counts
}

/// Every highlight in the book, in reading order.
pub fn book_notes(book_path: &Path) -> Vec<Note> {
    crate::sys::sdr_meta_path(book_path)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| parse_notes(&t))
        .unwrap_or_default()
}

fn parse_notes(src: &str) -> Vec<Note> {
    let Some(i) = src.find('{') else { return Vec::new() };
    let Some(Value::Table(root)) = Parser { s: src.as_bytes(), i }.value() else { return Vec::new() };
    let get = |k: &str| root.iter().find(|(key, _)| key.as_str() == Some(k)).map(|(_, v)| v);
    // KOReader's annotations list, already in book order; bookmarks in it have no pos0
    if let Some(Value::Table(list)) = get("annotations") {
        return list.iter().filter_map(|(_, v)| v.table()).filter(|t| field(t, "pos0").is_some()).filter_map(to_note).collect();
    }
    // Older sidecars: highlights grouped by page number
    let Some(Value::Table(pages)) = get("highlight") else { return Vec::new() };
    let mut out: Vec<(u32, Note)> = Vec::new();
    for (page, items) in pages {
        let page = page.num().map(|n| n as u32);
        for t in items.table().into_iter().flatten().filter_map(|(_, v)| v.table()) {
            if let Some(mut n) = to_note(t) {
                n.page = n.page.or(page);
                n.pos = n.pos.or(n.page.map(|p| p.to_string()));
                out.push((page.unwrap_or(0), n));
            }
        }
    }
    out.sort_by_key(|(p, _)| *p);
    out.into_iter().map(|(_, n)| n).collect()
}

fn field<'a>(t: &'a [(Value, Value)], k: &str) -> Option<&'a Value> {
    t.iter().find(|(key, _)| key.as_str() == Some(k)).map(|(_, v)| v)
}

fn text_of(t: &[(Value, Value)], k: &str) -> Option<String> {
    let s = field(t, k)?.as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

fn to_note(t: &[(Value, Value)]) -> Option<Note> {
    Some(Note {
        text: text_of(t, "text")?,
        note: text_of(t, "note"),
        chapter: text_of(t, "chapter"),
        page: field(t, "pageno").and_then(Value::num).map(|n| n as u32),
        day: field(t, "datetime").and_then(Value::as_str).and_then(|d| d.get(..10)).map(str::to_string),
        pos: match field(t, "page") {
            Some(Value::Str(s)) => Some(s.clone()),
            Some(Value::Num(n)) => Some((*n as i64).to_string()),
            _ => None,
        },
    })
}

// ---------------------------------------------------------------- the Lua that KOReader writes

#[derive(Debug, PartialEq)]
enum Value {
    Str(String),
    Num(f64),
    Bool(bool),
    Nil,
    Table(Vec<(Value, Value)>),
}

impl Value {
    fn as_str(&self) -> Option<&str> {
        if let Value::Str(s) = self { Some(s) } else { None }
    }
    fn num(&self) -> Option<f64> {
        if let Value::Num(n) = self { Some(*n) } else { None }
    }
    fn table(&self) -> Option<&[(Value, Value)]> {
        if let Value::Table(t) = self { Some(t) } else { None }
    }
}

/// Reads the table literals KOReader's dump writes: `["key"] = value,` and `[1] = value,`.
struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn skip(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.s[self.i..].starts_with(b"--") {
                while self.i < self.s.len() && self.s[self.i] != b'\n' {
                    self.i += 1;
                }
            } else {
                return;
            }
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.skip();
        let hit = self.s.get(self.i) == Some(&c);
        self.i += hit as usize;
        hit
    }

    fn value(&mut self) -> Option<Value> {
        self.skip();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut t = Vec::new();
                let mut n = 0.0;
                while !self.eat(b'}') {
                    if self.eat(b'[') {
                        let k = self.value()?;
                        if !self.eat(b']') || !self.eat(b'=') {
                            return None;
                        }
                        t.push((k, self.value()?));
                    } else {
                        n += 1.0;
                        t.push((Value::Num(n), self.value()?));
                    }
                    self.eat(b',');
                }
                Some(Value::Table(t))
            }
            b'"' => {
                self.i += 1;
                self.string().map(Value::Str)
            }
            _ => {
                let start = self.i;
                while self.i < self.s.len() && !matches!(self.s[self.i], b',' | b'}' | b']') && !self.s[self.i].is_ascii_whitespace() {
                    self.i += 1;
                }
                let word = std::str::from_utf8(&self.s[start..self.i]).ok()?;
                match word {
                    "true" => Some(Value::Bool(true)),
                    "false" => Some(Value::Bool(false)),
                    "nil" => Some(Value::Nil),
                    _ => word.parse().ok().map(Value::Num),
                }
            }
        }
    }

    /// A double-quoted string body, after its opening quote, with Lua's escapes.
    fn string(&mut self) -> Option<String> {
        let mut out = Vec::new();
        while let Some(&c) = self.s.get(self.i) {
            self.i += 1;
            match c {
                b'"' => return Some(String::from_utf8_lossy(&out).into_owned()),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'n' | b'\n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => {}
                        d if d.is_ascii_digit() => {
                            let mut v = (d - b'0') as u32;
                            for _ in 0..2 {
                                match self.s.get(self.i) {
                                    Some(d) if d.is_ascii_digit() => {
                                        v = v * 10 + (d - b'0') as u32;
                                        self.i += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v.min(255) as u8);
                        }
                        e => out.push(e),
                    }
                }
                c => out.push(c),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_annotations_and_skips_bookmarks() {
        let src = r#"-- we can read Lua syntax here!
return {
    ["annotations"] = {
        [1] = {
            ["chapter"] = "One",
            ["datetime"] = "2026-12-03 21:14:02",
            ["drawer"] = "lighten",
            ["page"] = "/body/DocFragment[3]/body/p[2]/text().0",
            ["pageno"] = 12,
            ["pos0"] = "/body/DocFragment[3]/body/p[2]/text().0",
            ["pos1"] = "/body/DocFragment[3]/body/p[2]/text().40",
            ["text"] = "Line one\
line two \226\128\148 \"quoted\"",
        },
        [2] = {
            ["datetime"] = "2026-12-04 08:00:00",
            ["page"] = "/body/DocFragment[4]/body/p[1]/text().0",
            ["pageno"] = 20,
            ["text"] = "in One",
        },
        [3] = {
            ["chapter"] = "Two",
            ["datetime"] = "2026-12-05 09:30:00",
            ["note"] = "Remember this",
            ["pageno"] = 31,
            ["pos0"] = { ["page"] = 31, ["x"] = 1.5, ["y"] = -2e-3 },
            ["pos1"] = { ["page"] = 31, ["x"] = 9, ["y"] = 4 },
            ["text"] = "Second passage",
        },
    },
    ["percent_finished"] = 0.25,
    ["summary"] = { ["status"] = "reading" },
}
"#;
        let notes = parse_notes(src);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].text, "Line one line two \u{2014} \"quoted\"");
        assert_eq!((notes[0].chapter.as_deref(), notes[0].page, notes[0].day.as_deref()), (Some("One"), Some(12), Some("2026-12-03")));
        assert_eq!(notes[0].note, None);
        assert_eq!(notes[0].pos.as_deref(), Some("/body/DocFragment[3]/body/p[2]/text().0"));
        assert_eq!((notes[1].text.as_str(), notes[1].note.as_deref(), notes[1].page), ("Second passage", Some("Remember this"), Some(31)));
    }

    #[test]
    fn reads_older_highlight_tables_in_page_order() {
        let src = "return {\n    [\"highlight\"] = {\n        [40] = {\n            [1] = {\n                [\"datetime\"] = \"2024-01-02 10:00:00\",\n                [\"text\"] = \"Later\",\n            },\n        },\n        [7] = {\n            [1] = {\n                [\"chapter\"] = \"Start\",\n                [\"text\"] = \"Earlier\",\n            },\n        },\n    },\n}\n";
        let notes = parse_notes(src);
        assert_eq!(notes.iter().map(|n| (n.text.as_str(), n.page)).collect::<Vec<_>>(), [("Earlier", Some(7)), ("Later", Some(40))]);
    }

    #[test]
    fn tags_come_from_hashtags_in_the_note() {
        let n = Note { note: Some("#RedFlag watching her sleep. #clumsy, #redflag #".into()), ..Default::default() };
        assert_eq!(n.tags(), ["redflag", "clumsy"]);
        assert_eq!(n.note_text().as_deref(), Some("watching her sleep. #"));
        let only = Note { note: Some("#clumsy".into()), ..Default::default() };
        assert_eq!(only.note_text(), None);
        assert_eq!(tag_counts(&[n, only.clone(), only]), [("clumsy".to_string(), 3), ("redflag".to_string(), 1)]);
        let syms = parse_tag_symbols("redflag ⚑\nclumsy\nswoon ♥\n");
        assert_eq!((syms.get("redflag").map(String::as_str), syms.get("clumsy"), syms.len()), (Some("⚑"), None, 2));
    }

    #[test]
    fn broken_sidecars_give_nothing() {
        assert!(parse_notes("").is_empty());
        assert!(parse_notes("return { [\"annotations\"] = { [1] = { [\"text\"] = \"open").is_empty());
    }
}
