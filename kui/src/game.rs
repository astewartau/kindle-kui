//! The rewards behind "Your reading": streaks, stamps, the shelf's ledger, the garden, bingo,
//! series paths and a book to try next. All of it is worked out from KOReader's reading log
//! and the library, so the only thing kept here is the ledger of finished books (a finished
//! book stays on the shelf after its file is removed).

use crate::covers;
use crate::stats::{self, days_from_civil, civil_from_days, weekday_mon0, BookStat, ReadingStats, STREAK_MIN_SECS};
use crate::sys::Book;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

const LEDGER: &str = "/mnt/us/apps/kui/finished.tsv";
/// Words on a typical printed page, so a book's length doesn't depend on the font size
const WORDS_PER_PAGE: u32 = 275;
/// Days of reading that earn a bookmark, and how many can be saved up
const DAYS_PER_BOOKMARK: u32 = 7;
pub const MAX_BOOKMARKS: u32 = 3;

/// Today's progress for the masthead ring, in thousandths of the goal (1000 = met).
static RING: AtomicU32 = AtomicU32::new(0);

pub fn ring() -> f32 {
    RING.load(Ordering::Relaxed) as f32 / 1000.0
}

pub fn set_ring(st: &ReadingStats, goal_mins: u32) {
    let f = st.secs_on(st.today) as f32 / (goal_mins.max(1) * 60) as f32;
    RING.store((f.min(1.0) * 1000.0) as u32, Ordering::Relaxed);
}

/// splitmix64
pub fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

/// Length in printed pages: from the word count, or KOReader's own count for a fixed layout.
pub fn print_pages(book: &Book, stat: Option<&BookStat>) -> u32 {
    if let Some(w) = covers::cached_words(&book.path) {
        return (w / WORDS_PER_PAGE).max(1);
    }
    let pages = stat.map_or(0, |s| s.pages);
    // KOReader repaginates an EPUB for the screen: about two screens to a printed page
    if matches!(book.ext.as_str(), "PDF" | "DJVU" | "CBZ") { pages } else { pages / 2 }
}

// ---------------------------------------------------------------- finished books

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finished {
    /// The book's file name, which outlives the file itself
    pub key: String,
    pub md5: String,
    pub title: String,
    pub author: String,
    pub series: String,
    pub series_index: String,
    pub pages: u32,
    pub day: i64,
    /// Which highlight its finishing page shows
    pub quote: usize,
}

impl Finished {
    fn parse(line: &str) -> Option<Self> {
        let f: Vec<&str> = line.split('\t').collect();
        (f.len() >= 9).then(|| Finished {
            key: f[0].into(),
            md5: f[1].into(),
            title: f[2].into(),
            author: f[3].into(),
            series: f[4].into(),
            series_index: f[5].into(),
            pages: f[6].parse().unwrap_or(0),
            day: stats::parse_ymd(f[7]).unwrap_or(0),
            quote: f[8].parse().unwrap_or(0),
        })
    }

    fn line(&self) -> String {
        let c = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            c(&self.key), c(&self.md5), c(&self.title), c(&self.author), c(&self.series), c(&self.series_index),
            self.pages, stats::ymd(self.day), self.quote
        )
    }

    pub fn stat<'a>(&self, st: &'a ReadingStats) -> Option<&'a BookStat> {
        st.books
            .iter()
            .find(|b| !self.md5.is_empty() && b.md5 == self.md5)
            .or_else(|| st.books.iter().find(|b| b.title == self.title))
    }
}

pub fn load_ledger() -> Vec<Finished> {
    std::fs::read_to_string(LEDGER).map(|t| t.lines().filter_map(Finished::parse).collect()).unwrap_or_default()
}

pub fn save_ledger(l: &[Finished]) {
    let tmp = format!("{LEDGER}.tmp");
    let body: String = l.iter().map(Finished::line).collect();
    let _ = std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, LEDGER));
}

pub fn book_key(b: &Book) -> String {
    b.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Bring the ledger in line with the library: add newly finished books, drop ones marked
/// unread again, and leave books that are no longer there. Returns (changed, newest addition).
pub fn sync_ledger<'a>(
    ledger: &mut Vec<Finished>,
    books: impl Iterator<Item = &'a Book>,
    st: &ReadingStats,
) -> (bool, Option<String>) {
    let before = ledger.clone();
    let mut added = None;
    for b in books {
        let key = book_key(b);
        let at = ledger.iter().position(|f| f.key == key);
        match (b.is_finished(), at) {
            (true, None) => {
                let stat = st.stat_for(b);
                ledger.push(Finished {
                    key: key.clone(),
                    md5: b.md5.clone().unwrap_or_default(),
                    title: b.title.clone(),
                    author: b.author.clone(),
                    series: b.series.clone().unwrap_or_default(),
                    series_index: b.series_index.clone().unwrap_or_default(),
                    pages: print_pages(b, stat),
                    day: b.status_date.as_deref().and_then(stats::parse_ymd).unwrap_or(st.today),
                    quote: 0,
                });
                added = Some(key);
            }
            (true, Some(i)) if ledger[i].pages == 0 => ledger[i].pages = print_pages(b, st.stat_for(b)),
            (false, Some(i)) => {
                ledger.remove(i);
            }
            _ => {}
        }
    }
    ledger.sort_by_key(|f| f.day);
    (*ledger != before, added)
}

// ---------------------------------------------------------------- streak

/// Days read in a row. Every seventh day read earns a bookmark, and a missed day uses one up
/// instead of ending the streak.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Streak {
    pub days: u32,
    pub best: u32,
    pub bookmarks: u32,
    /// Days of reading until the next bookmark
    pub next_in: u32,
    /// Missed days a bookmark covered
    pub covered: HashSet<i64>,
    /// When the streak first reached each length
    pub reached: BTreeMap<u32, i64>,
}

pub fn streak(st: &ReadingStats) -> Streak {
    let mut s = Streak { next_in: DAYS_PER_BOOKMARK, ..Default::default() };
    let Some(first) = st.per_day.iter().filter(|(_, v)| **v >= STREAK_MIN_SECS).map(|(d, _)| *d).min() else {
        return s;
    };
    let mut total = 0;
    for day in first..=st.today {
        if st.secs_on(day) >= STREAK_MIN_SECS {
            s.days += 1;
            total += 1;
            s.reached.entry(s.days).or_insert(day);
            if total % DAYS_PER_BOOKMARK == 0 {
                s.bookmarks = (s.bookmarks + 1).min(MAX_BOOKMARKS);
            }
        } else if day == st.today {
            // Today isn't over
        } else if s.days > 0 && s.bookmarks > 0 {
            s.bookmarks -= 1;
            s.covered.insert(day);
        } else {
            s.days = 0;
        }
        s.best = s.best.max(s.days);
    }
    s.next_in = DAYS_PER_BOOKMARK - total % DAYS_PER_BOOKMARK;
    s
}

// ---------------------------------------------------------------- stamps

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Page,
    Moon,
    Sun,
    Wave,
    Clock,
    Text(&'static str),
    Tick,
    Spines,
    Thick,
    Thin,
    Path,
    Headphones,
    Weekend,
}

#[derive(Clone, Debug)]
pub struct Stamp {
    pub name: &'static str,
    pub how: &'static str,
    pub icon: Icon,
    pub day: Option<i64>,
}

/// First day on which a running total over days reaches `need`.
fn day_total_reaches(days: &BTreeMap<i64, u32>, need: u32) -> Option<i64> {
    let mut sum = 0;
    days.iter().find(|(_, v)| {
        sum += **v;
        sum >= need
    }).map(|(d, _)| *d)
}

/// Seconds per night or morning within [from, to) hours; hours past 24 belong to the evening before.
fn secs_in_hours(st: &ReadingStats, from: u32, to: u32) -> BTreeMap<i64, u32> {
    let mut out: BTreeMap<i64, u32> = BTreeMap::new();
    for r in &st.reads {
        let (d, h) = if to > 24 && r.hour() < to - 24 { (r.day() - 1, r.hour() + 24) } else { (r.day(), r.hour()) };
        if (from..to).contains(&h) {
            *out.entry(d).or_default() += r.secs;
        }
    }
    out
}

pub fn stamps(st: &ReadingStats, streak: &Streak, ledger: &[Finished], paths: &[SeriesPath]) -> Vec<Stamp> {
    let days: BTreeMap<i64, u32> = st.per_day.iter().map(|(d, s)| (*d, *s)).collect();
    let first_over = |m: &BTreeMap<i64, u32>, need: u32| m.iter().find(|(_, v)| **v >= need).map(|(d, _)| *d);
    let half_hours: Vec<i64> = days.iter().filter(|(_, v)| **v >= 1800).map(|(d, _)| *d).collect();
    let weekend = half_hours.iter().find(|d| weekday_mon0(**d) == 6 && st.secs_on(**d - 1) >= 1800).copied();
    let both: BTreeMap<i64, u32> = st.listened.iter().map(|(d, l)| (*d, l.mins - l.alone.min(l.mins))).collect();
    let sitting = st.sessions(None).iter().find(|s| s.secs >= 5400).map(|s| s.day);
    let by_len = |f: &dyn Fn(u32) -> bool| ledger.iter().find(|b| b.pages > 0 && f(b.pages)).map(|b| b.day);
    let series = paths
        .iter()
        .filter(|p| p.stops.len() >= 2 && p.stops.iter().all(|s| s.finished))
        .filter_map(|p| p.stops.iter().filter_map(|s| ledger.iter().find(|f| f.key == s.key).map(|f| f.day)).max())
        .min();
    let s = |name, how, icon, day| Stamp { name, how, icon, day };
    vec![
        s("First Page", "Read for a minute", Icon::Page, first_over(&days, STREAK_MIN_SECS)),
        s("Night Owl", "20 minutes after 11pm", Icon::Moon, first_over(&secs_in_hours(st, 23, 28), 1200)),
        s("Early Bird", "20 minutes before 8am", Icon::Sun, first_over(&secs_in_hours(st, 5, 8), 1200)),
        s("Weekender", "Half an hour on both days", Icon::Weekend, weekend),
        s("One Sitting", "90 minutes without a break", Icon::Clock, sitting),
        s("Deep Dive", "Two hours in a day", Icon::Wave, first_over(&days, 7200)),
        s("Seven Days", "A seven-day streak", Icon::Text("7"), streak.reached.get(&7).copied()),
        s("Thirty Days", "A thirty-day streak", Icon::Text("30"), streak.reached.get(&30).copied()),
        s("Regular", "Half an hour on ten days", Icon::Text("10"), half_hours.get(9).copied()),
        s("Hundred Hours", "100 hours of reading", Icon::Text("100"), day_total_reaches(&days, 360_000)),
        s("Read and Listened", "Half an hour of both at once", Icon::Headphones, first_over(&both, 30)),
        s("The End", "Finish a book", Icon::Tick, ledger.first().map(|f| f.day)),
        s("Slim Volume", "Finish one under 200 pages", Icon::Thin, by_len(&|p| p < 200)),
        s("Doorstopper", "Finish one over 600 pages", Icon::Thick, by_len(&|p| p > 600)),
        s("Finished a Series", "Every book you have of one", Icon::Path, series),
        s("Ten Spines", "Finish ten books", Icon::Spines, ledger.get(9).map(|f| f.day)),
    ]
}

// ---------------------------------------------------------------- series

#[derive(Clone, Debug)]
pub struct Stop {
    pub key: String,
    pub title: String,
    pub index: String,
    pub pct: u8,
    pub finished: bool,
}

#[derive(Clone, Debug)]
pub struct SeriesPath {
    pub name: String,
    pub stops: Vec<Stop>,
    recent: usize,
}

fn index_num(s: &str) -> f32 {
    s.parse().unwrap_or(999.0)
}

/// Each series in the library as a path, the most recently read first. Books finished and
/// since removed keep their place. When a series starts at book 2 and the same author has
/// exactly one book with no series, that book is taken to be book 1.
pub fn series_paths(books: &[&Book], ledger: &[Finished]) -> Vec<SeriesPath> {
    let mut by: BTreeMap<String, SeriesPath> = BTreeMap::new();
    let stop = |b: &Book, index: &str| Stop {
        key: book_key(b),
        title: b.title.clone(),
        index: index.to_string(),
        pct: b.progress_pct.unwrap_or(0),
        finished: b.is_finished(),
    };
    for b in books {
        let Some(name) = &b.series else { continue };
        let p = by.entry(name.clone()).or_insert_with(|| SeriesPath { name: name.clone(), stops: Vec::new(), recent: usize::MAX });
        p.recent = p.recent.min(b.recent_rank);
        p.stops.push(stop(b, b.series_index.as_deref().unwrap_or("")));
    }
    for f in ledger.iter().filter(|f| !f.series.is_empty()) {
        if let Some(p) = by.get_mut(&f.series) {
            if !p.stops.iter().any(|s| s.key == f.key) {
                p.stops.push(Stop { key: f.key.clone(), title: f.title.clone(), index: f.series_index.clone(), pct: 100, finished: true });
            }
        }
    }
    for p in by.values_mut() {
        let lowest = p.stops.iter().map(|s| index_num(&s.index)).fold(f32::MAX, f32::min);
        let author = books.iter().find(|b| b.series.as_deref() == Some(&p.name)).map(|b| b.author.clone());
        let loose: Vec<&&Book> = books.iter().filter(|b| b.series.is_none() && Some(&b.author) == author.as_ref()).collect();
        if let (true, [one]) = (lowest == 2.0, &loose[..]) {
            p.recent = p.recent.min(one.recent_rank);
            p.stops.push(stop(one, "1"));
        }
        p.stops.sort_by(|a, b| index_num(&a.index).total_cmp(&index_num(&b.index)).then_with(|| a.title.cmp(&b.title)));
    }
    let mut out: Vec<SeriesPath> = by.into_values().filter(|p| p.stops.len() >= 2).collect();
    out.sort_by_key(|p| p.recent);
    out
}

// ---------------------------------------------------------------- bingo

#[derive(Clone, Debug)]
pub struct Square {
    pub text: &'static str,
    pub done: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Bingo {
    pub squares: Vec<Square>,
    /// Complete rows, columns and diagonals
    pub lines: usize,
}

const EASY: [&str; 9] = [
    "Read three days in a row",
    "Half an hour in one day",
    "Read before 9am",
    "Read after 10pm",
    "Highlight a passage",
    "Read all weekend",
    "Read from two books",
    "Open a new book",
    "Read at lunchtime",
];
const STEADY: [&str; 8] = [
    "An hour in one day",
    "45 minutes without a break",
    "Read on 12 days",
    "Five hours this month",
    "Read and listen together",
    "Meet your goal five times",
    "Read seven days in a row",
    "100 page turns in a day",
];
const BOOKISH: [&str; 6] = [
    "Read one under 200 pages",
    "Finish a book",
    "An author new to you",
    "One that waited 6 months",
    "Return to a book you left",
    "The next in a series",
];

fn longest_run(days: &HashSet<i64>) -> u32 {
    days.iter()
        .filter(|d| !days.contains(&(**d - 1)))
        .map(|d| (0..).take_while(|k| days.contains(&(d + k))).count() as u32)
        .max()
        .unwrap_or(0)
}

pub fn count_lines(done: &[bool]) -> usize {
    let at = |r: usize, c: usize| done[r * 4 + c];
    (0..4).filter(|&r| (0..4).all(|c| at(r, c))).count()
        + (0..4).filter(|&c| (0..4).all(|r| at(r, c))).count()
        + (0..4).all(|i| at(i, i)) as usize
        + (0..4).all(|i| at(i, 3 - i)) as usize
}

/// This month's card: the same sixteen squares all month, ticked from the reading log.
pub fn bingo(st: &ReadingStats, books: &[&Book], ledger: &[Finished], marks: &[i64], goal_mins: u32) -> Bingo {
    let (y, m, _) = civil_from_days(st.today);
    let first = days_from_civil(y, m, 1);
    let month = first..=st.today;

    let read_days: HashSet<i64> = month.clone().filter(|d| st.secs_on(*d) >= STREAK_MIN_SECS).collect();
    let best_day = month.clone().map(|d| st.secs_on(d)).max().unwrap_or(0);
    let run = longest_run(&read_days);
    let month_reads = || st.reads.iter().filter(|r| month.contains(&r.day()));
    let hours_secs = |a: u32, b: u32| month_reads().filter(|r| (a..b).contains(&r.hour())).map(|r| r.secs).sum::<u32>();
    let mut per_book: HashMap<i64, u32> = HashMap::new();
    let mut turns: HashMap<i64, u32> = HashMap::new();
    for r in month_reads() {
        *per_book.entry(r.book).or_default() += r.secs;
        *turns.entry(r.day()).or_default() += 1;
    }
    let mine: Vec<&BookStat> = st.books.iter().filter(|b| per_book.get(&b.id).map_or(false, |s| *s >= STREAK_MIN_SECS)).collect();
    // The first day a book was read for long enough to count as opened
    let opened = |id: i64| {
        let mut sum = 0;
        st.reads_of(Some(id)).find(|r| { sum += r.secs; sum >= STREAK_MIN_SECS }).map(|r| r.day())
    };
    let is_new = |b: &BookStat| opened(b.id).map_or(false, |d| d >= first);
    let file_of = |b: &BookStat| books.iter().copied().find(|f| st.stat_for(f).map(|s| s.id) == Some(b.id));

    let check = |t: &str| -> bool {
        match t {
            "Read three days in a row" => run >= 3,
            "Half an hour in one day" => best_day >= 1800,
            "Read before 9am" => hours_secs(5, 9) >= 300,
            "Read after 10pm" => hours_secs(22, 24) + hours_secs(0, 3) >= 300,
            "Highlight a passage" => marks.iter().any(|d| month.contains(d)),
            "Read all weekend" => read_days.iter().any(|d| weekday_mon0(*d) == 6 && read_days.contains(&(d - 1))),
            "Read from two books" => mine.len() >= 2,
            "Open a new book" => mine.iter().any(|b| is_new(b)),
            "Read at lunchtime" => hours_secs(12, 14) >= 300,
            "An hour in one day" => best_day >= 3600,
            "45 minutes without a break" => st.sessions(None).iter().any(|s| month.contains(&s.day) && s.secs >= 2700),
            "Read on 12 days" => read_days.len() >= 12,
            "Five hours this month" => st.secs_between(first, st.today) >= 18_000,
            "Read and listen together" => st.listened.iter().any(|(d, l)| month.contains(d) && l.mins - l.alone.min(l.mins) >= 20),
            "Meet your goal five times" => month.clone().filter(|d| st.secs_on(*d) >= goal_mins * 60).count() >= 5,
            "Read seven days in a row" => run >= 7,
            "100 page turns in a day" => turns.values().any(|n| *n >= 100),
            "Read one under 200 pages" => mine.iter().any(|b| file_of(b).map_or(false, |f| (1..200).contains(&print_pages(f, Some(b))))),
            "Finish a book" => ledger.iter().any(|f| month.contains(&f.day)),
            "An author new to you" => mine.iter().any(|b| {
                is_new(b) && !b.author.is_empty() && b.author != "N/A"
                    && !st.books.iter().any(|o| o.author == b.author && opened(o.id).map_or(false, |d| d < first))
            }),
            "One that waited 6 months" => mine.iter().any(|b| {
                opened(b.id).map_or(false, |d| d >= first && file_of(b).and_then(file_day).map_or(false, |added| d - added >= 180))
            }),
            "Return to a book you left" => mine.iter().any(|b| {
                let days: Vec<i64> = st.reads_of(Some(b.id)).map(|r| r.day()).collect();
                days.windows(2).any(|w| w[1] >= first && w[1] - w[0] >= 30)
            }),
            "The next in a series" => mine.iter().any(|b| {
                file_of(b).and_then(|f| f.series_index.as_deref()).map_or(false, |i| index_num(i) > 1.0 && index_num(i) < 999.0)
            }),
            _ => false,
        }
    };

    let seed = mix((y * 12 + m as i64) as u64);
    let deal = |pool: &[&'static str], n: usize, salt: u64| -> Vec<&'static str> {
        let mut v: Vec<&'static str> = pool.to_vec();
        v.sort_by_key(|t| mix(seed ^ salt ^ t.bytes().fold(7u64, |h, b| h.wrapping_mul(31) + b as u64)));
        v.truncate(n);
        v
    };
    let mut pick = [deal(&EASY, 7, 1), deal(&STEADY, 6, 2), deal(&BOOKISH, 3, 3)].concat();
    pick.sort_by_key(|t| mix(seed ^ 9 ^ t.bytes().fold(3u64, |h, b| h.wrapping_mul(131) + b as u64)));
    let squares: Vec<Square> = pick.into_iter().map(|text| Square { text, done: check(text) }).collect();
    let done: Vec<bool> = squares.iter().map(|s| s.done).collect();
    Bingo { lines: count_lines(&done), squares }
}

/// The local day a book's file was put on the Kindle.
fn file_day(b: &Book) -> Option<i64> {
    let t = std::fs::metadata(&b.path).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64 / 86_400)
}

// ---------------------------------------------------------------- garden

#[derive(Clone, Debug)]
pub struct Plant {
    pub title: String,
    pub seed: u64,
    /// 0..1 from progress through the book
    pub growth: f32,
    /// 0..1 from the length of a usual session
    pub height: f32,
    /// One pair per day of reading, up to eight
    pub leaves: u32,
    /// Share of the reading done between 9 pm and 5 am
    pub night: f32,
    pub finished: bool,
    last: i64,
}

/// A plant for every book read for five minutes or more, the latest first.
pub fn garden(st: &ReadingStats, books: &[&Book], ledger: &[Finished]) -> Vec<Plant> {
    let mut out: Vec<Plant> = Vec::new();
    for b in &st.books {
        let total: u32 = st.reads_of(Some(b.id)).map(|r| r.secs).sum();
        if total < 300 {
            continue;
        }
        let file = books.iter().find(|f| st.stat_for(f).map(|s| s.id) == Some(b.id));
        let done = ledger.iter().find(|f| f.stat(st).map(|s| s.id) == Some(b.id));
        let pct = file.and_then(|f| f.progress_pct).unwrap_or(if b.pages > 0 { (b.read_pages * 100 / b.pages).min(100) as u8 } else { 0 });
        let finished = done.is_some() || file.map_or(false, |f| f.is_finished());
        let sessions: Vec<u32> = st.sessions(Some(b.id)).iter().map(|s| s.secs).filter(|s| *s >= 60).collect();
        let usual = sessions.iter().sum::<u32>() as f32 / sessions.len().max(1) as f32;
        let days: HashSet<i64> = st.reads_of(Some(b.id)).map(|r| r.day()).collect();
        let night: u32 = st.reads_of(Some(b.id)).filter(|r| r.hour() >= 21 || r.hour() < 5).map(|r| r.secs).sum();
        out.push(Plant {
            title: file.map(|f| f.title.clone()).or(done.map(|f| f.title.clone())).unwrap_or_else(|| b.title.clone()),
            seed: b.title.bytes().fold(5u64, |h, c| mix(h ^ c as u64)),
            growth: if finished { 1.0 } else { pct as f32 / 100.0 },
            height: (usual / 3600.0).min(1.0),
            leaves: (days.len() as u32).min(8),
            night: night as f32 / total as f32,
            finished,
            last: st.reads_of(Some(b.id)).map(|r| r.at).max().unwrap_or(0),
        });
    }
    out.sort_by_key(|p| -p.last);
    out
}

// ---------------------------------------------------------------- looking back

/// How one book was read.
#[derive(Clone, Debug, Default)]
pub struct BookReading {
    pub days: Vec<(i64, u32)>,
    pub total: u32,
    pub longest: u32,
}

pub fn book_reading(st: &ReadingStats, stat: Option<&BookStat>) -> BookReading {
    let Some(s) = stat else { return BookReading::default() };
    let mut days: BTreeMap<i64, u32> = BTreeMap::new();
    for r in st.reads_of(Some(s.id)) {
        *days.entry(r.day()).or_default() += r.secs;
    }
    BookReading {
        total: days.values().sum(),
        days: days.into_iter().collect(),
        longest: st.sessions(Some(s.id)).iter().map(|s| s.secs).max().unwrap_or(0),
    }
}

#[derive(Clone, Debug, Default)]
pub struct YearSummary {
    pub secs: u32,
    pub days: usize,
    pub finished: usize,
    pub best_day: Option<(i64, u32)>,
    pub most_read: Option<(String, u32)>,
    pub time_of_day: Option<&'static str>,
}

pub fn year_summary(st: &ReadingStats, books: &[&Book], ledger: &[Finished], year: i64) -> YearSummary {
    let (a, b) = (days_from_civil(year, 1, 1), days_from_civil(year, 12, 31));
    let in_year = |d: i64| (a..=b).contains(&d);
    let mut per_book: HashMap<i64, u32> = HashMap::new();
    let mut parts = [0u32; 4];
    for r in st.reads.iter().filter(|r| in_year(r.day())) {
        *per_book.entry(r.book).or_default() += r.secs;
        parts[match r.hour() { 5..=11 => 0, 12..=16 => 1, 17..=20 => 2, _ => 3 }] += r.secs;
    }
    let top = per_book.iter().max_by_key(|(id, s)| (**s, **id)).and_then(|(id, s)| {
        let stat = st.books.iter().find(|b| b.id == *id)?;
        let file = books.iter().find(|f| st.stat_for(f).map(|x| x.id) == Some(*id));
        Some((file.map_or_else(|| stat.title.clone(), |f| f.title.clone()), *s))
    });
    let part = (0..4).max_by_key(|i| parts[*i]).filter(|i| parts[*i] > 0);
    YearSummary {
        secs: st.secs_between(a, b),
        days: st.per_day.iter().filter(|(d, s)| in_year(**d) && **s >= STREAK_MIN_SECS).count(),
        finished: ledger.iter().filter(|f| in_year(f.day)).count(),
        best_day: st.per_day.iter().filter(|(d, s)| in_year(**d) && **s > 0).max_by_key(|(d, s)| (**s, **d)).map(|(d, s)| (*d, *s)),
        most_read: top,
        time_of_day: part.map(|i| ["in the morning", "in the afternoon", "in the evening", "at night"][i]),
    }
}

/// Running totals by day of the month: this month so far, and all of last month.
pub fn race(st: &ReadingStats) -> (Vec<u32>, Vec<u32>) {
    let (y, m, d) = civil_from_days(st.today);
    let this = days_from_civil(y, m, 1);
    let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let last = days_from_civil(py, pm, 1);
    let run = |from: i64, n: i64| {
        let mut sum = 0;
        (0..n).map(|k| { sum += st.secs_on(from + k); sum }).collect::<Vec<u32>>()
    };
    (run(this, d as i64), run(last, this - last))
}

// ---------------------------------------------------------------- pick for me

/// An unread book chosen by `roll`, never a series book before the ones that come first,
/// and not `not` again if there is any other.
pub fn pick<'a>(books: &[&'a Book], paths: &[SeriesPath], st: &ReadingStats, roll: u64, not: Option<&PathBuf>) -> Option<&'a Book> {
    let unread = |b: &Book| {
        !b.is_finished() && b.progress_pct.unwrap_or(0) == 0 && st.stat_for(b).map_or(true, |s| s.read_secs < 300)
    };
    let turn = |b: &Book| {
        let key = book_key(b);
        paths.iter().find(|p| p.stops.iter().any(|s| s.key == key)).map_or(true, |p| {
            p.stops.iter().find(|s| !s.finished).map_or(false, |s| s.key == key)
        })
    };
    let all: Vec<&Book> = books.iter().copied().filter(|b| unread(b) && turn(b)).collect();
    let other: Vec<&Book> = all.iter().copied().filter(|b| Some(&b.path) != not).collect();
    let from = if other.is_empty() { &all } else { &other };
    (!from.is_empty()).then(|| from[(mix(roll) % from.len() as u64) as usize])
}

// ---------------------------------------------------------------- all together

#[derive(Clone, Debug, Default)]
pub struct Game {
    pub streak: Streak,
    pub stamps: Vec<Stamp>,
    pub bingo: Bingo,
    pub paths: Vec<SeriesPath>,
    pub garden: Vec<Plant>,
    pub ledger: Vec<Finished>,
}

impl Game {
    pub fn build(st: &ReadingStats, books: &[&Book], ledger: Vec<Finished>, marks: &[i64], goal_mins: u32) -> Self {
        set_ring(st, goal_mins);
        let streak = streak(st);
        let paths = series_paths(books, &ledger);
        Game {
            stamps: stamps(st, &streak, &ledger, &paths),
            bingo: bingo(st, books, &ledger, marks, goal_mins),
            garden: garden(st, books, &ledger),
            streak,
            paths,
            ledger,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Read;

    fn days(today: i64, read: &[i64]) -> ReadingStats {
        let reads = read.iter().map(|d| Read { book: 1, at: d * 86_400 + 36_000, secs: 600 }).collect();
        ReadingStats::new(today, reads, Vec::new(), HashMap::new())
    }

    fn book(title: &str, series: Option<(&str, &str)>, pct: Option<u8>) -> Book {
        Book {
            title: title.into(),
            author: "A".into(),
            ext: "EPUB".into(),
            path: PathBuf::from(format!("/nowhere/{title}.epub")),
            progress_pct: pct,
            series: series.map(|s| s.0.into()),
            series_index: series.map(|s| s.1.into()),
            recent_rank: usize::MAX,
            finished: pct == Some(100),
            status_date: None,
            md5: None,
        }
    }

    #[test]
    fn streak_waits_for_today_and_breaks_without_bookmarks() {
        assert_eq!(streak(&days(100, &[97, 98, 99])).days, 3);
        assert_eq!(streak(&days(100, &[97, 98, 99, 100])).days, 4);
        assert_eq!(streak(&days(100, &[95, 96, 98, 99])).days, 2);
        assert_eq!(streak(&days(100, &[])).days, 0);
    }

    #[test]
    fn bookmarks_cover_missed_days() {
        // Seven days earn one; day 8 is missed and covered; day 10 is missed and ends it
        let s = streak(&days(12, &[1, 2, 3, 4, 5, 6, 7, 9]));
        assert!(s.covered.contains(&8));
        assert_eq!((s.days, s.best, s.bookmarks), (0, 8, 0));
        let s = streak(&days(9, &[1, 2, 3, 4, 5, 6, 7, 9]));
        assert_eq!((s.days, s.next_in), (8, 6));
        assert_eq!(s.reached.get(&7), Some(&7));
        let many: Vec<i64> = (1..=60).collect();
        assert_eq!(streak(&days(60, &many)).bookmarks, MAX_BOOKMARKS);
    }

    #[test]
    fn ledger_keeps_removed_books_and_drops_unread_ones() {
        let st = days(100, &[]);
        let (a, b) = (book("A", None, Some(100)), book("B", None, Some(40)));
        let mut l = Vec::new();
        let (changed, new) = sync_ledger(&mut l, [&a, &b].into_iter(), &st);
        assert!(changed && new.as_deref() == Some("A.epub") && l.len() == 1 && l[0].day == 100);
        assert_eq!(sync_ledger(&mut l, [&a, &b].into_iter(), &st), (false, None));
        assert_eq!(sync_ledger(&mut l, [&b].into_iter(), &st), (false, None));
        assert_eq!(Finished::parse(l[0].line().trim_end_matches('\n')).as_ref(), Some(&l[0]));
        let unread = book("A", None, Some(99));
        assert!(sync_ledger(&mut l, [&unread].into_iter(), &st).0 && l.is_empty());
    }

    #[test]
    fn series_find_their_missing_first_book() {
        let (g, h, n) = (book("G", None, Some(55)), book("H", Some(("Tomb", "2")), None), book("N", Some(("Tomb", "3")), None));
        let p = series_paths(&[&n, &h, &g], &[]);
        assert_eq!(p[0].stops.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["G", "H", "N"]);
        // Two loose books by the author: no guess
        let x = book("X", None, None);
        assert_eq!(series_paths(&[&n, &h, &g, &x], &[])[0].stops.len(), 2);
    }

    #[test]
    fn pick_respects_series_order() {
        let (one, two, loose) = (book("1", Some(("S", "1")), Some(30)), book("2", Some(("S", "2")), None), book("L", None, None));
        let all = [&one, &two, &loose];
        let paths = series_paths(&all, &[]);
        let st = days(1, &[]);
        for roll in 0..20 {
            assert_eq!(pick(&all, &paths, &st, roll, None).unwrap().title, "L");
        }
        // The only choice is offered again
        assert!(pick(&all, &paths, &st, 1, Some(&loose.path)).is_some());
        assert!(pick(&[&one], &paths, &st, 1, None).is_none());
    }

    #[test]
    fn bingo_deals_one_card_a_month() {
        let d = |day| days(days_from_civil(2026, 12, day), &[days_from_civil(2026, 12, 1), days_from_civil(2026, 12, 2), days_from_civil(2026, 12, 3)]);
        let (a, b) = (bingo(&d(4), &[], &[], &[], 30), bingo(&d(30), &[], &[], &[], 30));
        assert_eq!(a.squares.len(), 16);
        assert!(a.squares.iter().zip(&b.squares).all(|(x, y)| x.text == y.text));
        let texts: HashSet<&str> = a.squares.iter().map(|s| s.text).collect();
        assert_eq!(texts.len(), 16);
        for s in &a.squares {
            if s.text == "Read three days in a row" { assert!(s.done) }
            if s.text == "Read seven days in a row" { assert!(!s.done) }
        }
    }

    #[test]
    fn lines_count_rows_columns_and_diagonals() {
        let mut g = [false; 16];
        assert_eq!(count_lines(&g), 0);
        for i in 0..4 { g[i] = true; g[i * 4] = true; g[i * 5] = true; }
        assert_eq!(count_lines(&g), 3);
        assert_eq!(count_lines(&[true; 16]), 10);
    }

    #[test]
    fn late_reading_belongs_to_the_evening_before() {
        let r = |at| Read { book: 1, at, secs: 700 };
        let st = ReadingStats::new(2, vec![r(86_400 + 23 * 3600), r(2 * 86_400 + 1800)], Vec::new(), HashMap::new());
        assert_eq!(secs_in_hours(&st, 23, 28).get(&1), Some(&1400));
    }

    #[test]
    fn race_runs_to_today() {
        let t = days_from_civil(2026, 1, 3);
        let (this, last) = race(&days(t, &[t, t - 3]));
        assert_eq!(this, [0, 0, 600]);
        assert_eq!((last.len(), last[30]), (31, 600));
    }
}
