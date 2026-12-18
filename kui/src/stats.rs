//! Reading statistics from KOReader's statistics.sqlite3, read through the Kindle's own
//! /usr/bin/sqlite3 (KOReader is never running while KUI is in front, so the file is idle).

use crate::sys::Book;
use std::collections::HashMap;
use std::process::Command;

const DB: &str = "/mnt/us/koreader/settings/statistics.sqlite3";

/// A day counts towards a streak once this much reading is logged.
pub const STREAK_MIN_SECS: u32 = 60;

#[derive(Clone, Debug, Default)]
pub struct BookStat {
    pub md5: String,
    pub title: String,
    pub pages: u32,
    pub read_secs: u32,
    pub read_pages: u32,
}

#[derive(Clone, Debug, Default)]
pub struct ReadingStats {
    /// Days since 1970-01-01 in local time
    pub today: i64,
    /// Seconds read per local day
    pub per_day: HashMap<i64, u32>,
    pub books: Vec<BookStat>,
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
    let today = today_local();
    let mut per_day = HashMap::new();
    for row in query(
        "SELECT date(start_time,'unixepoch','localtime'), sum(duration) FROM page_stat_data GROUP BY 1;",
    ) {
        if let (Some(d), Some(secs)) = (row.first().and_then(|s| parse_ymd(s)), row.get(1).and_then(|s| s.parse().ok())) {
            per_day.insert(d, secs);
        }
    }
    let books = query("SELECT md5, title, pages, total_read_time, total_read_pages FROM book;")
        .into_iter()
        .filter(|r| r.len() >= 5)
        .map(|r| BookStat {
            md5: r[0].clone(),
            title: r[1].clone(),
            pages: r[2].parse().unwrap_or(0),
            read_secs: r[3].parse().unwrap_or(0),
            read_pages: r[4].parse().unwrap_or(0),
        })
        .collect();
    ReadingStats { today, per_day, books }
}

impl ReadingStats {
    pub fn secs_on(&self, day: i64) -> u32 {
        self.per_day.get(&day).copied().unwrap_or(0)
    }

    /// Consecutive reading days ending today, or yesterday if today has none yet.
    pub fn streak(&self) -> u32 {
        let mut day = self.today;
        if self.secs_on(day) < STREAK_MIN_SECS {
            day -= 1;
        }
        let mut n = 0;
        while self.secs_on(day) >= STREAK_MIN_SECS {
            n += 1;
            day -= 1;
        }
        n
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

    fn stat_for(&self, book: &Book) -> Option<&BookStat> {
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

/// Simulator data: a few months of uneven reading ending today.
pub fn sample() -> ReadingStats {
    let today = today_local();
    let mut per_day = HashMap::new();
    for back in 0..150i64 {
        let h = (back as u64).wrapping_mul(0x9e3779b97f4a7c15) >> 58;
        let secs = match h {
            0..=20 => 0,
            21..=40 => 900 + (h as u32) * 40,
            41..=55 => 2400 + (h as u32) * 60,
            _ => 5400,
        };
        // A current six-day streak
        let secs = if back < 6 { secs.max(1200) } else if back == 6 { 0 } else { secs };
        if secs > 0 {
            per_day.insert(today - back, secs);
        }
    }
    let books = vec![BookStat {
        md5: String::new(),
        title: "Piranesi".to_string(),
        pages: 272,
        read_secs: 4 * 3600 + 1200,
        read_pages: 174,
    }];
    ReadingStats { today, per_day, books }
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
    fn streak_counts_back_from_yesterday() {
        let mut s = ReadingStats { today: 100, ..Default::default() };
        for d in [97, 98, 99] {
            s.per_day.insert(d, 600);
        }
        assert_eq!(s.streak(), 3);
        s.per_day.insert(100, 30);
        assert_eq!(s.streak(), 3);
        s.per_day.insert(100, 300);
        assert_eq!(s.streak(), 4);
    }
}
