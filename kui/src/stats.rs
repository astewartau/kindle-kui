//! Reading statistics from KOReader's statistics.sqlite3, read through the Kindle's own
//! /usr/bin/sqlite3 (KOReader is never running while KUI is in front, so the file is idle).

use crate::sys::Book;
use std::collections::HashMap;
use std::process::Command;

const DB: &str = "/mnt/us/koreader/settings/statistics.sqlite3";

/// A day counts towards a streak once this much reading is logged.
pub const STREAK_MIN_SECS: u32 = 60;

/// Reading within this many seconds of the last page belongs to the same session.
const SESSION_GAP: i64 = 300;

#[derive(Clone, Debug, Default)]
pub struct BookStat {
    pub id: i64,
    pub md5: String,
    pub title: String,
    pub author: String,
    pub pages: u32,
    pub read_secs: u32,
    pub read_pages: u32,
}

/// One page's reading, in local time.
#[derive(Clone, Copy, Debug)]
pub struct Read {
    pub book: i64,
    /// Local seconds since 1970-01-01
    pub at: i64,
    pub secs: u32,
}

impl Read {
    pub fn day(&self) -> i64 {
        self.at.div_euclid(86_400)
    }

    pub fn hour(&self) -> u32 {
        (self.at.rem_euclid(86_400) / 3600) as u32
    }
}

/// Reading without a long break.
#[derive(Clone, Copy, Debug)]
pub struct Session {
    pub day: i64,
    pub secs: u32,
}

/// Audiobook minutes in a day; `alone` is the part with no pages being turned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Listened {
    pub mins: u32,
    pub alone: u32,
}

#[derive(Clone, Debug, Default)]
pub struct ReadingStats {
    /// Days since 1970-01-01 in local time
    pub today: i64,
    /// Seconds read per local day, with listening that wasn't alongside reading
    pub per_day: HashMap<i64, u32>,
    pub books: Vec<BookStat>,
    /// Every timed page, oldest first
    pub reads: Vec<Read>,
    pub listened: HashMap<i64, Listened>,
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's days_from_civil).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// (year, month, day) for days since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

pub fn parse_ymd(s: &str) -> Option<i64> {
    let mut it = s.trim().splitn(3, '-');
    let y = it.next()?.parse().ok()?;
    let m = it.next()?.parse().ok()?;
    let d = it.next()?.get(..2)?.parse().ok()?;
    Some(days_from_civil(y, m, d))
}

/// Monday = 0 .. Sunday = 6 (1970-01-01 was a Thursday)
pub fn weekday_mon0(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

pub fn today_local() -> i64 {
    Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .ok()
        .and_then(|o| parse_ymd(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or(0)
}

/// Rows from sqlite3's ASCII mode: 0x1F between fields, 0x1E between rows.
fn query(sql: &str) -> Vec<Vec<String>> {
    let Ok(out) = Command::new("sqlite3").args(["-readonly", "-ascii", DB, sql]).output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .split('\u{1e}')
        .filter(|r| !r.trim().is_empty())
        .map(|r| r.split('\u{1f}').map(|f| f.trim().to_string()).collect())
        .collect()
}

pub fn load() -> ReadingStats {
    let reads = query(
        "SELECT id_book, strftime('%s', start_time, 'unixepoch', 'localtime'), duration FROM page_stat_data WHERE duration > 0 ORDER BY start_time;",
    )
    .into_iter()
    .filter_map(|r| Some(Read { book: r.first()?.parse().ok()?, at: r.get(1)?.parse().ok()?, secs: r.get(2)?.parse().ok()? }))
    .collect();
    let books = query("SELECT id, md5, title, authors, pages, total_read_time, total_read_pages FROM book;")
        .into_iter()
        .filter(|r| r.len() >= 7)
        .map(|r| BookStat {
            id: r[0].parse().unwrap_or(-1),
            md5: r[1].clone(),
            title: r[2].clone(),
            author: r[3].clone(),
            pages: r[4].parse().unwrap_or(0),
            read_secs: r[5].parse().unwrap_or(0),
            read_pages: r[6].parse().unwrap_or(0),
        })
        .collect();
    ReadingStats::new(today_local(), reads, books, read_listening())
}

/// Listening log: one `YYYY-MM-DD<tab>minutes<tab>minutes alone` line per day. KOReader's
/// reading-mode patch adds to it while a book is open, KUI while it isn't.
pub const LISTENING: &str = "/mnt/us/apps/kui/listening.tsv";
const PLAYER_STATUS: &str = "/tmp/kinamp_status";

fn parse_listening(text: &str) -> HashMap<i64, Listened> {
    let mut days: HashMap<i64, Listened> = HashMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if let [d, mins, alone, ..] = f[..] {
            if let (Some(day), Ok(mins), Ok(alone)) = (parse_ymd(d), mins.parse(), alone.parse()) {
                days.insert(day, Listened { mins, alone });
            }
        }
    }
    days
}

fn read_listening() -> HashMap<i64, Listened> {
    std::fs::read_to_string(LISTENING).map(|t| parse_listening(&t)).unwrap_or_default()
}

pub fn ymd(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Log a minute of listening with no book open. True when KinAMP is playing.
pub fn log_listening_minute() -> bool {
    let playing = std::fs::read_to_string(PLAYER_STATUS).map_or(false, |t| t.lines().any(|l| l == "state=playing"));
    if !playing {
        return false;
    }
    let mut days = read_listening();
    let e = days.entry(today_local()).or_default();
    e.mins += 1;
    e.alone += 1;
    let mut keys: Vec<i64> = days.keys().copied().collect();
    keys.sort_unstable();
    let body: String = keys.iter().map(|d| format!("{}\t{}\t{}\n", ymd(*d), days[d].mins, days[d].alone)).collect();
    let tmp = format!("{LISTENING}.tmp");
    let _ = std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, LISTENING));
    true
}

impl ReadingStats {
    pub fn new(today: i64, reads: Vec<Read>, books: Vec<BookStat>, listened: HashMap<i64, Listened>) -> Self {
        let mut per_day: HashMap<i64, u32> = HashMap::new();
        for r in &reads {
            *per_day.entry(r.day()).or_default() += r.secs;
        }
        for (d, l) in &listened {
            *per_day.entry(*d).or_default() += l.alone * 60;
        }
        ReadingStats { today, per_day, books, reads, listened }
    }

    /// Reading of one book, or of everything.
    pub fn reads_of(&self, book: Option<i64>) -> impl Iterator<Item = &Read> {
        self.reads.iter().filter(move |r| book.map_or(true, |b| r.book == b))
    }

    pub fn sessions(&self, book: Option<i64>) -> Vec<Session> {
        let mut out: Vec<Session> = Vec::new();
        let mut end = i64::MIN / 2;
        for r in self.reads_of(book) {
            match out.last_mut().filter(|_| r.at - end <= SESSION_GAP) {
                Some(s) => s.secs += r.secs,
                None => out.push(Session { day: r.day(), secs: r.secs }),
            }
            end = r.at + r.secs as i64;
        }
        out
    }

    pub fn secs_on(&self, day: i64) -> u32 {
        self.per_day.get(&day).copied().unwrap_or(0)
    }

    pub fn secs_between(&self, from: i64, to_incl: i64) -> u32 {
        self.per_day.iter().filter(|(d, _)| **d >= from && **d <= to_incl).map(|(_, s)| *s).sum()
    }

    pub fn this_week_secs(&self) -> u32 {
        self.secs_between(self.today - weekday_mon0(self.today), self.today)
    }

    pub fn this_year_secs(&self) -> u32 {
        let (y, _, _) = civil_from_days(self.today);
        self.secs_between(days_from_civil(y, 1, 1), self.today)
    }

    pub fn stat_for(&self, book: &Book) -> Option<&BookStat> {
        book.md5
            .as_deref()
            .and_then(|m| self.books.iter().find(|s| s.md5 == m))
            .or_else(|| self.books.iter().find(|s| s.title == book.title))
    }

    /// Seconds per page across every book with enough reading logged.
    pub fn overall_secs_per_page(&self) -> Option<f32> {
        let (secs, pages) = self
            .books
            .iter()
            .filter(|b| b.read_pages >= 5)
            .fold((0u64, 0u64), |(s, p), b| (s + b.read_secs as u64, p + b.read_pages as u64));
        (pages > 0).then(|| secs as f32 / pages as f32)
    }

    /// Estimated seconds to finish a book at this reader's pace for it (or overall).
    pub fn secs_left(&self, book: &Book) -> Option<u32> {
        let stat = self.stat_for(book)?;
        if stat.pages == 0 {
            return None;
        }
        let spp = if stat.read_pages >= 5 {
            stat.read_secs as f32 / stat.read_pages as f32
        } else {
            self.overall_secs_per_page()?
        };
        let left = 1.0 - book.progress_pct.unwrap_or(0) as f32 / 100.0;
        Some((stat.pages as f32 * left.max(0.0) * spp) as u32)
    }

    /// Pages read per hour overall.
    pub fn pages_per_hour(&self) -> Option<u32> {
        self.overall_secs_per_page().map(|spp| (3600.0 / spp.max(1.0)).round() as u32)
    }
}

/// "2 h 10 min", "45 min", "under a minute"
pub fn fmt_dur(secs: u32) -> String {
    let mins = (secs + 30) / 60;
    match (mins / 60, mins % 60) {
        (0, 0) => "under a minute".to_string(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Compact hours for totals: "41 h", "3.5 h", "20 min"
pub fn fmt_hours(secs: u32) -> String {
    if secs < 3600 {
        return format!("{} min", (secs + 30) / 60);
    }
    let h = secs as f32 / 3600.0;
    if h < 10.0 { format!("{:.1} h", h) } else { format!("{} h", h.round() as u32) }
}

/// Simulator data: months of uneven reading ending today, across a few books.
pub fn sample() -> ReadingStats {
    let today = today_local();
    // (title, author, pages, first and last day back, usual hour)
    let plan: [(&str, &str, u32, i64, i64, i64); 6] = [
        ("Piranesi", "Susanna Clarke", 272, 12, 0, 22),
        ("A Wizard of Earthsea", "Ursula K. Le Guin", 205, 60, 41, 7),
        ("Project Hail Mary", "Andy Weir", 476, 40, 13, 20),
        ("Dune", "Frank Herbert", 688, 150, 120, 23),
        ("The Tombs of Atuan", "Ursula K. Le Guin", 180, 118, 100, 13),
        ("The Left Hand of Darkness", "Ursula K. Le Guin", 304, 98, 61, 18),
    ];
    let mut reads = Vec::new();
    let mut books = Vec::new();
    for (i, &(title, author, pages, from, to, hour)) in plan.iter().enumerate() {
        let id = i as i64 + 1;
        let (mut total, mut turned) = (0, 0);
        for back in (to..=from).rev() {
            let h = (back as u64).wrapping_mul(0x9e3779b97f4a7c15) >> 58;
            if back == 6 || (back > 5 && h < 18) {
                continue;
            }
            let mut at = (today - back) * 86_400 + hour * 3600 + h as i64 * 20;
            for k in 0..(10 + h) {
                let secs = 60 + ((h + k) % 7) as u32 * 10;
                reads.push(Read { book: id, at, secs });
                at += secs as i64;
                total += secs;
                turned += 1;
            }
        }
        books.push(BookStat {
            id,
            md5: String::new(),
            title: title.to_string(),
            author: author.to_string(),
            pages,
            read_secs: total,
            read_pages: turned.min(pages),
        });
    }
    reads.sort_by_key(|r| r.at);
    let listened = HashMap::from([(today - 1, Listened { mins: 35, alone: 5 }), (today - 2, Listened { mins: 20, alone: 0 })]);
    ReadingStats::new(today, reads, books, listened)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(parse_ymd("2026-12-19"), Some(days_from_civil(2026, 12, 19)));
        for z in [-1000, 0, 59, 60, 20_000, 20_806] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
        // 2026-12-19 is a Saturday
        assert_eq!(weekday_mon0(days_from_civil(2026, 12, 19)), 5);
    }

    #[test]
    fn sessions_split_on_long_breaks() {
        let r = |at, secs| Read { book: 1, at, secs };
        let s = ReadingStats::new(0, vec![r(100, 60), r(160, 60), r(400, 60), r(4000, 30)], Vec::new(), HashMap::new());
        let got: Vec<u32> = s.sessions(None).iter().map(|s| s.secs).collect();
        assert_eq!(got, [180, 30]);
    }

    #[test]
    fn listening_alone_counts_once() {
        let l = parse_listening("2026-12-19\t30\t10\nnonsense\n2026-12-18\t5\t5\n");
        let day = days_from_civil(2026, 12, 19);
        assert_eq!(l.len(), 2);
        let s = ReadingStats::new(day, vec![Read { book: 1, at: day * 86_400 + 50, secs: 300 }], Vec::new(), l);
        assert_eq!(s.secs_on(day), 300 + 600);
        assert_eq!(ymd(day), "2026-12-19");
    }
}
