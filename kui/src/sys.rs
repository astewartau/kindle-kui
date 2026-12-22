use crate::{bt, covers};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const FL_MAX_LEVEL: i32 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortMode {
    Recent,
    Title,
    Author,
    Series,
}

impl SortMode {
    pub fn label(self) -> &'static str {
        match self {
            SortMode::Recent => "Recent",
            SortMode::Title => "Title",
            SortMode::Author => "Author",
            SortMode::Series => "Series",
        }
    }

    pub fn next(self) -> Self {
        match self {
            SortMode::Recent => SortMode::Title,
            SortMode::Title => SortMode::Author,
            SortMode::Author => SortMode::Series,
            SortMode::Series => SortMode::Recent,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Book {
    pub title: String,
    pub author: String,
    pub ext: String,
    pub path: PathBuf,
    pub progress_pct: Option<u8>,
    pub series: Option<String>,
    pub series_index: Option<String>,
    pub recent_rank: usize, // lower = more recent; usize::MAX if unopened
    /// KOReader's "complete" status (set by KOReader at the end, or by Mark as finished)
    pub finished: bool,
    /// The date KOReader last changed the book's status, "YYYY-MM-DD"
    pub status_date: Option<String>,
    /// KOReader's partial MD5, which keys the book in statistics.sqlite3
    pub md5: Option<String>,
}

impl Book {
    pub fn is_finished(&self) -> bool {
        self.finished || self.progress_pct.map_or(false, |p| p >= 100)
    }

    pub fn series_label(&self) -> Option<String> {
        match (&self.series, &self.series_index) {
            (Some(s), Some(i)) => Some(format!("{s} #{i}")),
            (Some(s), None) => Some(s.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SavedNetwork {
    pub id: i32,
    pub ssid: String,
    pub current: bool,
}

#[derive(Clone, Debug)]
pub struct NetDetails {
    pub wifi_enabled: bool,
    pub ssid: Option<String>,
    pub signal: Option<String>,
    pub lan_ip: Option<String>,
    pub usb_ssh: bool,
    pub usb_plugged: bool,
    pub ssh_running: bool,
    pub tailscale_running: bool,
    pub tailscale_ip: Option<String>,
    pub firewall_drop: bool,
    pub ipv6_off: bool,
    pub stopped_count: usize,
    pub total_stoplist: usize,
    pub saved_networks: Vec<SavedNetwork>,
}

#[derive(Clone, Debug)]
pub struct SysStatus {
    pub time_str: String,
    pub date_str: String,
    pub battery_pct: i32,
    pub charging: bool,
    pub wifi_enabled: bool,
    pub lan_ip: Option<String>,
    pub brightness_lvl: i32, // 0..24 (powerd calibrated LUT)
    pub warmth_lvl: i32,     // 0..24 (powerd calibrated LUT)
    pub bt_on: bool,
}

fn read_int(path: &str, default: i32) -> i32 {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(default)
}

fn lipc_get_int(target: &str, prop: &str, default: i32) -> i32 {
    Command::new("lipc-get-prop")
        .args([target, prop])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i32>().ok())
        .unwrap_or(default)
}

fn lipc_get_str(target: &str, prop: &str) -> Option<String> {
    let out = Command::new("lipc-get-prop")
        .args([target, prop])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn lipc_set_int(target: &str, prop: &str, val: i32) {
    let _ = Command::new("lipc-set-prop")
        .args(["-i", target, prop, &val.to_string()])
        .status();
}

pub fn get_brightness_lvl() -> i32 {
    lipc_get_int("com.lab126.powerd", "flIntensity", 0).clamp(0, FL_MAX_LEVEL)
}

pub fn get_warmth_lvl() -> i32 {
    lipc_get_int("com.lab126.powerd", "currentAmberLevel", 0).clamp(0, FL_MAX_LEVEL)
}

pub fn set_brightness_lvl(lvl: i32) {
    lipc_set_int("com.lab126.powerd", "flIntensity", lvl.clamp(0, FL_MAX_LEVEL));
}

pub fn set_warmth_lvl(lvl: i32) {
    lipc_set_int(
        "com.lab126.powerd",
        "currentAmberLevel",
        lvl.clamp(0, FL_MAX_LEVEL),
    );
}

pub fn get_wifi_enabled() -> bool {
    lipc_get_int("com.lab126.cmd", "wirelessEnable", 0) == 1
}

pub fn set_wifi_enabled(on: bool) {
    lipc_set_int("com.lab126.cmd", "wirelessEnable", if on { 1 } else { 0 });
}

pub fn select_wifi_network(id: i32) {
    let _ = Command::new("wpa_cli")
        .args(["-i", "wlan0", "select_network", &id.to_string()])
        .status();
}

pub fn is_ssh_running() -> bool {
    let toggle = "/mnt/us/apps/kui/ssh-toggle.sh";
    if Path::new(toggle).exists() {
        return Command::new("/bin/sh")
            .args([toggle, "status"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "on")
            .unwrap_or(false);
    }
    Command::new("pidof")
        .arg("dropbear")
        .output()
        .map(|o| o.status.success() && !o.stdout.is_empty())
        .unwrap_or(false)
}

pub fn set_ssh_enabled(on: bool) {
    let arg = if on { "on" } else { "off" };
    let _ = Command::new("/bin/sh")
        .args(["/mnt/us/apps/kui/ssh-toggle.sh", arg])
        .status();
}

pub fn get_tailscale_status() -> (bool, Option<String>) {
    let toggle = "/mnt/us/apps/tailscale/tailscale-toggle.sh";
    if !Path::new(toggle).exists() {
        return (false, None);
    }
    let Ok(out) = Command::new("/bin/sh").args([toggle, "status"]).output() else {
        return (false, None);
    };
    let s = String::from_utf8_lossy(&out.stdout);
    let mut parts = s.split_whitespace();
    match parts.next() {
        Some("on") => (true, parts.next().map(|ip| ip.to_string())),
        Some("starting") => (true, None),
        _ => (false, None),
    }
}

pub fn set_tailscale_enabled(on: bool) {
    let toggle = "/mnt/us/apps/tailscale/tailscale-toggle.sh";
    if Path::new(toggle).exists() {
        let _ = Command::new("/bin/sh")
            .args([toggle, if on { "on" } else { "off" }])
            .status();
    }
}

/// Auto-heal any stop-list Amazon daemon that Upstart restarted after boot (e.g. on wake/Wi-Fi).
pub fn heal_stoplist() {
    if Path::new("/mnt/us/DEBLOAT_OFF").exists() {
        return;
    }
    if let Ok(list) = fs::read_to_string("/mnt/us/harden/services.list") {
        for line in list.lines() {
            let job = line.split('#').next().unwrap_or("").trim();
            if job.is_empty() {
                continue;
            }
            if let Ok(out) = Command::new("initctl").args(["status", job]).output() {
                if String::from_utf8_lossy(&out.stdout).contains("start/running") {
                    let _ = Command::new("stop").arg(job).status();
                }
            }
        }
    }
}

pub fn reboot_device() {
    let _ = Command::new("sync").status();
    let _ = Command::new("reboot").status();
}

pub fn read_log_tail(max_lines: usize) -> Vec<String> {
    let text = fs::read_to_string("/var/tmp/kui.log")
        .or_else(|_| fs::read_to_string("/mnt/us/apps/kui/kui.log"))
        .unwrap_or_else(|_| "(no log output recorded)".to_string());
    let lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    if lines.len() > max_lines {
        lines[lines.len() - max_lines..].to_vec()
    } else {
        lines
    }
}

pub fn get_lan_ip() -> Option<String> {
    let out = Command::new("ip")
        .args(["-4", "addr", "show", "wlan0"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("inet ") {
            if let Some(ip) = rest.split('/').next() {
                return Some(ip.to_string());
            }
        }
    }
    None
}

pub fn read_net_details() -> NetDetails {
    let wifi_enabled = get_wifi_enabled();
    let lan_ip = get_lan_ip();
    let signal = if wifi_enabled && lan_ip.is_some() {
        lipc_get_str("com.lab126.wifid", "signalStrength")
    } else {
        None
    };

    let mut ssid: Option<String> = None;
    if wifi_enabled {
        if let Ok(out) = Command::new("wpa_cli").args(["-i", "wlan0", "status"]).output() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if let Some(val) = line.strip_prefix("ssid=") {
                    if !val.is_empty() {
                        ssid = Some(val.to_string());
                    }
                }
            }
        }
    }

    let mut saved_networks = Vec::new();
    if wifi_enabled {
        if let Ok(out) = Command::new("wpa_cli")
            .args(["-i", "wlan0", "list_networks"])
            .output()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines().skip(1) {
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() >= 2 {
                    if let Ok(id) = cols[0].trim().parse::<i32>() {
                        let name = cols[1].trim().to_string();
                        if !name.is_empty() {
                            let flags = cols.get(3).copied().unwrap_or("");
                            saved_networks.push(SavedNetwork {
                                id,
                                ssid: name,
                                current: flags.contains("CURRENT"),
                            });
                        }
                    }
                }
            }
        }
    }

    let usb_ssh = Command::new("ip")
        .args(["-4", "addr", "show", "usb0"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("inet "))
        .unwrap_or(false);
    let usb_plugged = read_int("/sys/class/power_supply/bd71827_ac/online", 0) == 1;
    let ssh_running = is_ssh_running();
    let (tailscale_running, tailscale_ip) = get_tailscale_status();

    // Auto-heal any restarted stop-list services before auditing
    heal_stoplist();

    // Live firewall & hardening audit (never hardcoded)
    let firewall_drop = Command::new("iptables")
        .args(["-S", "OUTPUT"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next() == Some("-P OUTPUT DROP"))
        .unwrap_or(false);

    let ipv6_off = read_int("/proc/sys/net/ipv6/conf/all/disable_ipv6", 0) == 1
        && read_int("/proc/sys/net/ipv6/conf/default/disable_ipv6", 0) == 1;

    let mut total_stoplist = 0usize;
    let mut stopped_count = 0usize;
    if let Ok(list) = fs::read_to_string("/mnt/us/harden/services.list") {
        for line in list.lines() {
            let job = line.split('#').next().unwrap_or("").trim();
            if job.is_empty() {
                continue;
            }
            total_stoplist += 1;
            if let Ok(out) = Command::new("initctl").args(["status", job]).output() {
                if String::from_utf8_lossy(&out.stdout).contains("stop/waiting") {
                    stopped_count += 1;
                }
            }
        }
    }

    NetDetails {
        wifi_enabled,
        ssid,
        signal,
        lan_ip,
        usb_ssh,
        usb_plugged,
        ssh_running,
        tailscale_running,
        tailscale_ip,
        firewall_drop,
        ipv6_off,
        stopped_count,
        total_stoplist,
        saved_networks,
    }
}

pub fn read_status() -> SysStatus {
    let time_str = Command::new("date")
        .arg("+%I:%M|%p")
        .output()
        .ok()
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            s.strip_prefix('0').unwrap_or(&s).to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "--:--".to_string());

    let date_str = Command::new("date")
        .arg("+%A|%d %B")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let battery_pct = read_int("/sys/class/power_supply/bd71827_bat/capacity", 0);
    let charging = read_int("/sys/class/power_supply/bd71827_ac/online", 0) == 1;

    SysStatus {
        time_str,
        date_str,
        battery_pct,
        charging,
        wifi_enabled: get_wifi_enabled(),
        lan_ip: get_lan_ip(),
        brightness_lvl: get_brightness_lvl(),
        warmth_lvl: get_warmth_lvl(),
        bt_on: bt::radio_on(),
    }
}

/// KOReader's sidecar file for a book: <dir>/<stem>.sdr/metadata.<ext>.lua
pub fn sdr_meta_path(book_path: &Path) -> Option<PathBuf> {
    let parent = book_path.parent()?;
    let stem = book_path.file_stem()?.to_str()?;
    let ext = book_path.extension()?.to_str()?.to_ascii_lowercase();
    Some(parent.join(format!("{stem}.sdr")).join(format!("metadata.{ext}.lua")))
}

#[derive(Default)]
struct Sidecar {
    progress_pct: Option<u8>,
    status: Option<String>,
    status_date: Option<String>,
    md5: Option<String>,
}

/// Value of a top-level or nested `["key"] = value,` line, unquoted.
fn lua_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("[\"{key}\"] = ");
    let rest = &line[line.find(&pat)? + pat.len()..];
    Some(rest.trim_end().trim_end_matches(',').trim_matches('"'))
}

/// Progress, status and checksum from KOReader's .sdr/metadata.<ext>.lua.
fn read_sidecar(book_path: &Path) -> Sidecar {
    let mut sc = Sidecar::default();
    let Some(text) = sdr_meta_path(book_path).and_then(|p| fs::read_to_string(p).ok()) else {
        return sc;
    };
    let mut in_summary = false;
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("[\"summary\"] = {") {
            in_summary = true;
        } else if in_summary && t.starts_with('}') {
            in_summary = false;
        } else if let Some(v) = lua_field(line, "percent_finished") {
            if let Ok(frac) = v.parse::<f32>() {
                sc.progress_pct = Some((frac * 100.0).round().clamp(0.0, 100.0) as u8);
            }
        } else if let Some(v) = lua_field(line, "partial_md5_checksum") {
            sc.md5 = Some(v.to_string());
        } else if in_summary {
            if let Some(v) = lua_field(line, "status") {
                sc.status = Some(v.to_string());
            } else if let Some(v) = lua_field(line, "modified") {
                sc.status_date = Some(v.to_string());
            }
        }
    }
    sc
}

/// Parse KOReader history.lua into a map of file path -> recency rank (0 = most recent).
fn read_history_ranks() -> HashMap<PathBuf, usize> {
    let mut map = HashMap::new();
    let text = match fs::read_to_string(HISTORY) {
        Ok(t) => t,
        Err(_) => return map,
    };
    let mut rank = 0usize;
    for line in text.lines() {
        if let Some(start) = line.find("[\"file\"] = \"") {
            let rest = &line[start + 12..];
            if let Some(end) = rest.find('"') {
                let p = PathBuf::from(&rest[..end]);
                map.entry(p).or_insert_with(|| {
                    let r = rank;
                    rank += 1;
                    r
                });
            }
        }
    }
    map
}

fn parse_book(path: PathBuf, history: &HashMap<PathBuf, usize>) -> Option<Book> {
    let ext = path.extension()?.to_str()?.to_ascii_uppercase();
    if !matches!(ext.as_str(), "EPUB" | "PDF" | "MOBI" | "AZW3" | "CBZ" | "DJVU") {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let (author, title) = if let Some((a, t)) = stem.split_once(" - ") {
        (a.trim().to_string(), t.trim().to_string())
    } else {
        ("Library".to_string(), stem.replace('_', " "))
    };
    let sc = read_sidecar(&path);
    let meta = covers::load_epub_meta(&path);
    let recent_rank = history.get(&path).copied().unwrap_or(usize::MAX);
    Some(Book {
        title,
        author,
        ext,
        path,
        progress_pct: sc.progress_pct,
        series: meta.series,
        series_index: meta.series_index,
        recent_rank,
        finished: sc.status.as_deref() == Some("complete"),
        status_date: sc.status_date,
        md5: sc.md5,
    })
}

pub fn scan_books() -> Vec<Book> {
    let history = read_history_ranks();
    let mut books = Vec::new();
    let dir = Path::new("/mnt/us/documents/Books");
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(b) = parse_book(p, &history) {
                    books.push(b);
                }
            }
        }
    }
    books
}

pub fn sort_books(books: &mut [Book], mode: SortMode) {
    match mode {
        SortMode::Recent => books.sort_by(|a, b| {
            a.recent_rank
                .cmp(&b.recent_rank)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        }),
        SortMode::Title => {
            books.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        }
        SortMode::Author => books.sort_by(|a, b| {
            a.author
                .to_lowercase()
                .cmp(&b.author.to_lowercase())
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        }),
        SortMode::Series => books.sort_by(|a, b| {
            let sa = a.series.as_deref().unwrap_or("~").to_lowercase();
            let sb = b.series.as_deref().unwrap_or("~").to_lowercase();
            let ia = a
                .series_index
                .as_deref()
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(9999.0);
            let ib = b
                .series_index
                .as_deref()
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(9999.0);
            sa.cmp(&sb)
                .then_with(|| ia.partial_cmp(&ib).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        }),
    }
}

pub fn find_recent_book(books: &[Book]) -> Option<Book> {
    books
        .iter()
        .min_by_key(|b| b.recent_rank)
        .cloned()
        .or_else(|| books.first().cloned())
}

pub fn get_powerd_state() -> String {
    Command::new("lipc-get-prop")
        .args(["com.lab126.powerd", "state"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "active".to_string())
}

/// Set KOReader's status for a book to "complete" or back to "reading", the same field
/// KOReader's own "Mark as finished" writes. Creates a minimal sidecar if there is none.
pub fn set_finished(book: &Book, finished: bool) -> std::io::Result<()> {
    let Some(meta) = sdr_meta_path(&book.path) else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "no sidecar path"));
    };
    let status = if finished { "complete" } else { "reading" };
    let today = Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let text = fs::read_to_string(&meta).unwrap_or_default();
    let new_text = with_status(&text, status, &today, &book.path.display().to_string());
    if let Some(dir) = meta.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = meta.with_extension("lua.kui-tmp");
    fs::write(&tmp, new_text)?;
    fs::rename(&tmp, &meta)
}

/// Put a book back to not started: KOReader forgets where it was, its status and its place in
/// the history. Highlights, notes and reading times stay.
pub fn set_not_started(book: &Book) -> std::io::Result<()> {
    if let Some(meta) = sdr_meta_path(&book.path).filter(|m| m.exists()) {
        let tmp = meta.with_extension("lua.kui-tmp");
        fs::write(&tmp, without_progress(&fs::read_to_string(&meta)?))?;
        fs::rename(&tmp, &meta)?;
    }
    let hist = Path::new(HISTORY);
    if let Ok(text) = fs::read_to_string(hist) {
        let tmp = hist.with_extension("lua.kui-tmp");
        fs::write(&tmp, without_history(&text, &book.path.display().to_string()))?;
        fs::rename(&tmp, hist)?;
    }
    Ok(())
}

const HISTORY: &str = "/mnt/us/koreader/history.lua";

/// A sidecar without the reading position, progress and summary status.
fn without_progress(text: &str) -> String {
    let mut out = String::new();
    let mut in_summary = false;
    for line in text.lines() {
        if line.starts_with("    [\"summary\"] = {") {
            in_summary = true;
        } else if in_summary && line.starts_with("    }") {
            in_summary = false;
        }
        let gone = ["last_xpointer", "last_page", "percent_finished"].iter().any(|k| line.starts_with(&format!("    [\"{k}\"] = ")))
            || (in_summary && line.trim_start().starts_with("[\"status\"] = "));
        if !gone {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// KOReader's history.lua without the book's entry, the rest renumbered.
fn without_history(text: &str, file: &str) -> String {
    let mut out = String::new();
    let mut entry: Vec<&str> = Vec::new();
    let mut n = 0;
    let quoted = format!("[\"file\"] = \"{file}\",");
    for line in text.lines() {
        if !entry.is_empty() || (line.starts_with("    [") && line.ends_with("= {")) {
            entry.push(line);
            if line == "    }," {
                if !entry.iter().any(|l| l.trim() == quoted) {
                    n += 1;
                    out.push_str(&format!("    [{n}] = {{\n"));
                    for l in &entry[1..] {
                        out.push_str(l);
                        out.push('\n');
                    }
                }
                entry.clear();
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Ask KOReader to open the book at a highlight (read by the 2-kui-highlights.lua patch).
pub fn write_goto(book: &Path, pos: &str) {
    let _ = fs::write("/var/tmp/kui_goto", format!("{}\n{pos}\n", book.display()));
}

/// A sidecar's text with its summary status and date set, keeping every other line.
fn with_status(text: &str, status: &str, today: &str, label: &str) -> String {
    let status_line = format!("        [\"status\"] = \"{status}\",");
    let date_line = format!("        [\"modified\"] = \"{today}\",");
    let mut out: Vec<String> = Vec::new();
    let mut in_summary = false;
    let mut found = false;
    for line in text.lines() {
        if line.starts_with("    [\"summary\"] = {") {
            in_summary = true;
            found = true;
            out.push(line.to_string());
            out.push(date_line.clone());
            out.push(status_line.clone());
            continue;
        }
        if in_summary {
            if line.starts_with("    }") {
                in_summary = false;
            } else if line.contains("[\"status\"] = ") || line.contains("[\"modified\"] = ") {
                continue;
            }
        }
        out.push(line.to_string());
    }
    if !found {
        let block = ["    [\"summary\"] = {".to_string(), date_line, status_line, "    },".to_string()];
        match out.iter().rposition(|l| l.trim() == "}") {
            Some(close) => {
                for (i, l) in block.into_iter().enumerate() {
                    out.insert(close + i, l);
                }
            }
            None => {
                out = vec![format!("-- {label}"), "return {".to_string()];
                out.extend(block);
                out.push("}".to_string());
            }
        }
    }
    out.join("\n") + "\n"
}

/// Where Remove from library puts books: outside the shelf KUI scans, nothing deleted.
pub const REMOVED_DIR: &str = "/mnt/us/documents/Removed";

/// Move a book and its KOReader sidecar out of the library into REMOVED_DIR.
pub fn remove_book(book: &Book) -> std::io::Result<()> {
    let dir = Path::new(REMOVED_DIR);
    fs::create_dir_all(dir)?;
    let name = book.path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::rename(&book.path, dir.join(name))?;
    if let Some(sdr) = sdr_meta_path(&book.path).and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        if sdr.is_dir() {
            if let Some(sdr_name) = sdr.file_name() {
                let _ = fs::rename(&sdr, dir.join(sdr_name));
            }
        }
    }
    Ok(())
}

/// Launch KOReader directly via ./reader.lua (skips koreader.sh's 20s pillow LIPC timeouts
/// and prevents koreader.sh from restarting stopped Amazon daemons on exit).
pub fn launch_koreader(book: Option<&Path>) {
    let _ = fs::copy("/mnt/us/koreader/koreader.sh", "/var/tmp/koreader.sh");
    let _ = Command::new("killall").args(["-STOP", "volumd"]).status();

    let mut cmd = Command::new("/mnt/us/koreader/luajit");
    cmd.current_dir("/mnt/us/koreader")
        .env("LC_ALL", "en_US.UTF-8")
        .env("KOREADER_DIR", "/mnt/us/koreader")
        .env("STARDICT_DATA_DIR", "data/dict")
        .env(
            "EXT_FONT_DIR",
            "/usr/java/lib/fonts;/mnt/us/fonts;/var/local/font/mnt;/mnt/us/linkfonts/fonts",
        )
        .arg("./reader.lua");
    if let Some(p) = book {
        cmd.arg(p);
    }
    let _ = cmd.status();

    let _ = Command::new("killall").args(["-CONT", "volumd"]).status();
}

/// A passage highlighted in KOReader.
#[derive(Clone)]
pub struct Highlight {
    pub text: String,
    pub title: String,
    pub author: String,
    pub path: PathBuf,
}

/// The book's highlights short enough for the home page's three-line pull quote.
fn read_highlights(book: &Book) -> Vec<Highlight> {
    crate::notes::book_notes(&book.path)
        .into_iter()
        .map(|n| n.text.trim_matches(|c| matches!(c, '"' | '“' | '”' | ' ')).to_string())
        .filter(|t| (30..=230).contains(&t.chars().count()))
        .map(|text| Highlight { text, title: book.title.clone(), author: book.author.clone(), path: book.path.clone() })
        .collect()
}

/// Collect all qualifying highlights across the library.
pub fn all_highlights<'a>(books: impl Iterator<Item = &'a Book>) -> Vec<Highlight> {
    books.flat_map(read_highlights).collect()
}

/// Local days on which something was highlighted or bookmarked, across the library.
pub fn highlight_days<'a>(books: impl Iterator<Item = &'a Book>) -> Vec<i64> {
    books
        .filter_map(|b| fs::read_to_string(sdr_meta_path(&b.path)?).ok())
        .flat_map(|t| t.lines().filter_map(|l| lua_field(l, "datetime").and_then(crate::stats::parse_ymd)).collect::<Vec<_>>())
        .collect()
}

/// Where the reader stopped: written by KOReader's reading-mode patch as the book closes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChapterLeft {
    pub path: PathBuf,
    pub title: String,
    pub secs: u32,
}

pub fn read_chapter_left() -> Option<ChapterLeft> {
    parse_chapter_left(&fs::read_to_string("/mnt/us/apps/kui/chapter.txt").ok()?)
}

/// Three lines: book path, chapter title, seconds left in the chapter.
fn parse_chapter_left(text: &str) -> Option<ChapterLeft> {
    let mut it = text.lines();
    let path = PathBuf::from(it.next()?);
    let title = it.next()?.trim().to_string();
    let secs: f32 = it.next()?.trim().parse().ok()?;
    (!title.is_empty() && secs > 0.0).then(|| ChapterLeft { path, title, secs: secs as u32 })
}

/// Tell KOReader's reading-mode patch how far today's goal has got.
pub fn write_today(day: i64, secs: u32, goal_mins: u32) {
    let _ = fs::write("/var/tmp/kui_today", format!("{}\n{secs}\n{}\n", crate::stats::ymd(day), goal_mins * 60));
}

/// Deterministic daily starting index into a highlights list.
pub fn daily_highlight_index(len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let day = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0);
    (day.wrapping_mul(2_654_435_761) % len as u64) as usize
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSize {
    Standard,
    Large,
    ExtraLarge,
}

impl TextSize {
    pub fn scale(self) -> f32 {
        match self {
            TextSize::Standard => 1.0,
            TextSize::Large => 1.18,
            TextSize::ExtraLarge => 1.34,
        }
    }

    /// Slightly gentler scale for sheets/controls so buttons never overflow horizontally.
    pub fn ui_scale(self) -> f32 {
        match self {
            TextSize::Standard => 1.0,
            TextSize::Large => 1.12,
            TextSize::ExtraLarge => 1.22,
        }
    }
}

/// Persistent user preferences stored in /mnt/us/apps/kui/prefs.txt.
#[derive(Clone, Copy, Debug)]
pub struct Prefs {
    pub grid_view: bool,
    pub sort: SortMode,
    pub sleep_wallpapers: bool,
    pub text_size: TextSize,
    /// Books to finish this year, shown as the ring on the Reading sheet
    pub yearly_goal: u32,
    /// Minutes to read each day
    pub daily_goal: u32,
    /// The library shelf on show
    pub shelf: crate::shelves::Shelf,
}

/// Daily goals the ring steps through on tap, in minutes
pub const DAILY_STEPS: [u32; 7] = [10, 15, 20, 30, 45, 60, 90];

/// Goals the Reading sheet's ring steps through on tap
pub const GOAL_STEPS: [u32; 6] = [6, 12, 24, 36, 52, 100];

impl Default for Prefs {
    fn default() -> Self {
        Self {
            grid_view: false,
            sort: SortMode::Recent,
            sleep_wallpapers: false,
            text_size: TextSize::Large,
            yearly_goal: 12,
            daily_goal: 30,
            shelf: crate::shelves::Shelf::All,
        }
    }
}

const PREFS_PATH: &str = "/mnt/us/apps/kui/prefs.txt";

pub fn load_prefs() -> Prefs {
    let mut p = Prefs::default();
    let Ok(text) = fs::read_to_string(PREFS_PATH) else {
        return p;
    };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match (k.trim(), v.trim()) {
            ("view", "grid") => p.grid_view = true,
            ("view", "list") => p.grid_view = false,
            ("sort", "recent") => p.sort = SortMode::Recent,
            ("sort", "title") => p.sort = SortMode::Title,
            ("sort", "author") => p.sort = SortMode::Author,
            ("sort", "series") => p.sort = SortMode::Series,
            ("sleep", "wallpapers") => p.sleep_wallpapers = true,
            ("sleep", "cover") => p.sleep_wallpapers = false,
            ("size", "standard") => p.text_size = TextSize::Standard,
            ("size", "large") => p.text_size = TextSize::Large,
            ("size", "xl") => p.text_size = TextSize::ExtraLarge,
            ("daily", g) => p.daily_goal = g.parse().unwrap_or(p.daily_goal).clamp(1, 600),
            ("goal", g) => p.yearly_goal = g.parse().unwrap_or(p.yearly_goal).max(1),
            ("shelf", k) => p.shelf = crate::shelves::Shelf::from_key(k).unwrap_or(p.shelf),
            _ => {}
        }
    }
    p
}

pub fn save_prefs(p: &Prefs) {
    let view_s = if p.grid_view { "grid" } else { "list" };
    let sort_s = match p.sort {
        SortMode::Recent => "recent",
        SortMode::Title => "title",
        SortMode::Author => "author",
        SortMode::Series => "series",
    };
    let sleep_s = if p.sleep_wallpapers { "wallpapers" } else { "cover" };
    let size_s = match p.text_size {
        TextSize::Standard => "standard",
        TextSize::Large => "large",
        TextSize::ExtraLarge => "xl",
    };
    let body = format!(
        "view={view_s}\nsort={sort_s}\nsleep={sleep_s}\nsize={size_s}\ngoal={}\ndaily={}\nshelf={}\n",
        p.yearly_goal, p.daily_goal, p.shelf.key()
    );
    let tmp = Path::new("/mnt/us/apps/kui/prefs.txt.tmp");
    if fs::write(tmp, body).is_ok() {
        let _ = fs::rename(tmp, PREFS_PATH);
    }
}

/// Pick a random PNG wallpaper from /mnt/us/harden/splash (or KUI_WALLPAPER_DIR / ./wallpapers in simulator).
pub fn pick_random_wallpaper(counter: usize) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![PathBuf::from("/mnt/us/harden/splash")];
    if let Ok(env_dir) = std::env::var("KUI_WALLPAPER_DIR") {
        candidates.push(PathBuf::from(env_dir));
    }
    candidates.push(PathBuf::from("wallpapers"));
    candidates.push(PathBuf::from("../wallpapers"));
    let dir = candidates.into_iter().find(|d| d.is_dir())?;
    let mut pngs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|e| e.eq_ignore_ascii_case("png"))
                    .unwrap_or(false)
        })
        .collect();
    if pngs.is_empty() {
        return None;
    }
    pngs.sort();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize ^ (d.as_secs() as usize))
        .unwrap_or(0);
    let idx = (nanos.wrapping_add(counter.wrapping_mul(3))) % pngs.len();
    Some(pngs.swap_remove(idx))
}

#[cfg(test)]
mod tests {
    use super::with_status;

    #[test]
    fn chapter_left_needs_a_title_and_time() {
        let c = super::parse_chapter_left("/b/A - B.epub\nChapter 4\n754\n").unwrap();
        assert_eq!((c.title.as_str(), c.secs), ("Chapter 4", 754));
        assert!(super::parse_chapter_left("/b/A.epub\n\n754\n").is_none());
        assert!(super::parse_chapter_left("/b/A.epub\nX\n0\n").is_none());
    }

    #[test]
    fn not_started_forgets_position_status_and_history() {
        let meta = "-- b\nreturn {\n    [\"annotations\"] = {\n        [1] = {\n            [\"text\"] = \"keep\",\n        },\n    },\n    [\"last_xpointer\"] = \"/body/p[3]\",\n    [\"percent_finished\"] = 0.4,\n    [\"summary\"] = {\n        [\"modified\"] = \"2026-12-19\",\n        [\"status\"] = \"reading\",\n    },\n}\n";
        assert_eq!(
            super::without_progress(meta),
            "-- b\nreturn {\n    [\"annotations\"] = {\n        [1] = {\n            [\"text\"] = \"keep\",\n        },\n    },\n    [\"summary\"] = {\n        [\"modified\"] = \"2026-12-19\",\n    },\n}\n"
        );
        let hist = "-- ./history.lua\nreturn {\n    [1] = {\n        [\"time\"] = 3,\n        [\"file\"] = \"/b/A.epub\",\n    },\n    [2] = {\n        [\"time\"] = 2,\n        [\"file\"] = \"/b/B.epub\",\n    },\n    [3] = {\n        [\"time\"] = 1,\n        [\"file\"] = \"/b/C.epub\",\n    },\n}\n";
        assert_eq!(
            super::without_history(hist, "/b/A.epub"),
            "-- ./history.lua\nreturn {\n    [1] = {\n        [\"time\"] = 2,\n        [\"file\"] = \"/b/B.epub\",\n    },\n    [2] = {\n        [\"time\"] = 1,\n        [\"file\"] = \"/b/C.epub\",\n    },\n}\n"
        );
    }

    #[test]
    fn with_status_rewrites_only_the_summary() {
        let before = "-- x\nreturn {\n    [\"percent_finished\"] = 0.5,\n    [\"summary\"] = {\n        [\"modified\"] = \"2026-09-18\",\n        [\"note\"] = \"keep\",\n        [\"status\"] = \"reading\",\n    },\n}\n";
        let after = with_status(before, "complete", "2026-12-19", "x");
        assert_eq!(
            after,
            "-- x\nreturn {\n    [\"percent_finished\"] = 0.5,\n    [\"summary\"] = {\n        [\"modified\"] = \"2026-12-19\",\n        [\"status\"] = \"complete\",\n        [\"note\"] = \"keep\",\n    },\n}\n"
        );
        // No summary table yet: one is added before the closing brace
        let added = with_status("return {\n    [\"a\"] = 1,\n}\n", "complete", "2026-12-19", "x");
        assert!(added.ends_with("    [\"status\"] = \"complete\",\n    },\n}\n"));
        // No sidecar at all
        assert!(with_status("", "complete", "2026-12-19", "b.epub").starts_with("-- b.epub\nreturn {\n"));
    }
}
