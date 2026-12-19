//! Bluetooth audio through Amazon's com.lab126.btfd service: radio, scan, pair, connect.
//!
//! Every operation runs on its own thread and reports through a channel, because the radio,
//! a scan or a pairing takes seconds. btfd answers with events (`Bond_Result 0 "name" "mac"`),
//! which a `lipc-wait-event` child streams while an operation runs.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const BTFD: &str = "com.lab126.btfd";
/// lipc tools can hang when a publisher is busy or gone; nothing waits longer than this.
const LIPC_LIMIT: Duration = Duration::from_secs(4);
/// btfd gives up on its own radio start after about 30 s.
const RADIO_LIMIT: Duration = Duration::from_secs(34);
const SCAN_LIMIT: Duration = Duration::from_secs(20);
const SCAN_ROUNDS: usize = 3;
const PAIR_LIMIT: Duration = Duration::from_secs(40);
const CONNECT_LIMIT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub mac: String,
    pub paired: bool,
    pub connected: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub on: bool,
    pub devices: Vec<Device>,
}

#[derive(Clone, Debug)]
pub enum Op {
    Refresh,
    On,
    Off,
    Scan,
    Pair(Device),
    Connect(Device),
    Disconnect(Device),
    Forget(Device),
}

#[derive(Debug)]
pub enum Update {
    /// The lists changed while the operation is still running
    Progress(Snapshot),
    /// The headphones want this code compared; answer with `Session::confirm`
    Passkey(String),
    /// Finished, with a message when there is something to tell the reader
    Done(Snapshot, Option<String>),
}

const ANSWER_NONE: u8 = 0;
const ANSWER_NO: u8 = 1;
const ANSWER_YES: u8 = 2;

pub struct Session {
    rx: Receiver<Update>,
    stop: Arc<AtomicBool>,
    answer: Arc<AtomicU8>,
}

impl Session {
    pub fn poll(&self) -> Option<Update> {
        self.rx.try_recv().ok()
    }

    /// End a scan early; other operations run to their own end.
    pub fn stop_scan(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn confirm(&self, yes: bool) {
        self.answer.store(if yes { ANSWER_YES } else { ANSWER_NO }, Ordering::SeqCst);
    }
}

pub fn start(op: Op) -> Session {
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let answer = Arc::new(AtomicU8::new(ANSWER_NONE));
    let (s, a) = (stop.clone(), answer.clone());
    thread::spawn(move || {
        let note = run(&op, &tx, &s, &a);
        let mut snap = snapshot();
        // Scan results stay listed only when the caller merges them; send what btfd still knows
        if matches!(op, Op::Scan) {
            merge(&mut snap.devices, read_list("ListDiscovered"));
        }
        let _ = tx.send(Update::Done(snap, note));
    });
    Session { rx, stop, answer }
}

/// Run a command with an optional stdin and a time limit; None if it failed or overran.
fn run_limited(cmd: &str, args: &[&str], input: Option<&str>, limit: Duration) -> Option<String> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
    }
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return status.success().then_some(out);
            }
            Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn get(prop: &str) -> Option<String> {
    run_limited("lipc-get-prop", &[BTFD, prop], None, LIPC_LIMIT).map(|s| s.trim().to_string())
}

fn set_str(prop: &str, val: &str) -> bool {
    run_limited("lipc-set-prop", &["-s", BTFD, prop, val], None, LIPC_LIMIT).is_some()
}

fn set_int(prop: &str, val: i32) -> bool {
    run_limited("lipc-set-prop", &["-i", BTFD, prop, &val.to_string()], None, LIPC_LIMIT).is_some()
}

/// btfd's BTstate: 0 off, 1 on, 2 on with headphones connected.
fn state_is_on(state: Option<&str>) -> bool {
    state.and_then(|s| s.trim().parse::<i32>().ok()).map_or(false, |n| n > 0)
}

pub fn radio_on() -> bool {
    state_is_on(get("BTstate").as_deref())
}

fn is_mac(s: &str) -> bool {
    s.len() == 17 && s.split(':').count() == 6 && s.split(':').all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Words of a lipc line, with "quoted strings" kept whole.
fn fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in line.trim().chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// lipc-hash-prop output: a `Hash Index: 0` line per device, then one `key = value` line
/// per field, with strings in quotes and numbers in brackets.
fn parse_devices(text: &str) -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with("Hash Index:") {
            out.push(Device::default());
            continue;
        }
        let (Some(dev), Some((key, val))) = (out.last_mut(), line.split_once('=')) else { continue };
        let val = val.trim();
        let text = val.strip_prefix('"').map_or(val, |v| v.strip_suffix('"').unwrap_or(v));
        let set = val.trim_matches(|c| matches!(c, '(' | ')')).trim() == "1";
        match key.trim() {
            "bd_name" => dev.name = text.to_string(),
            "bd_address" => dev.mac = text.to_string(),
            "is_paired" => dev.paired = set,
            "is_connected" => dev.connected = set,
            _ => {}
        }
    }
    out.retain(|d| is_mac(&d.mac));
    for d in out.iter_mut().filter(|d| d.name.trim().is_empty()) {
        d.name = d.mac.clone();
    }
    out
}

fn read_list(prop: &str) -> Vec<Device> {
    run_limited("lipc-hash-prop", &[BTFD, prop], Some("{}\n"), LIPC_LIMIT)
        .map(|t| parse_devices(&t))
        .unwrap_or_default()
}

/// Add devices not already listed, matched by address.
pub fn merge(into: &mut Vec<Device>, more: Vec<Device>) {
    for d in more {
        match into.iter_mut().find(|e| e.mac.eq_ignore_ascii_case(&d.mac)) {
            Some(e) => {
                e.paired |= d.paired;
                e.connected |= d.connected;
            }
            None => into.push(d),
        }
    }
}

/// Radio state with the paired devices, the connected one first.
fn snapshot() -> Snapshot {
    let on = radio_on();
    let mut devices = read_list("ListPaired");
    for d in devices.iter_mut() {
        d.paired = true;
        d.connected = false;
    }
    if on {
        let mut connected = read_list("ListConnected");
        for d in connected.iter_mut() {
            d.connected = true;
        }
        merge(&mut devices, connected);
    }
    devices.sort_by_key(|d| !d.connected);
    Snapshot { on, devices }
}

/// btfd events, streamed while an operation runs.
struct Events {
    child: Child,
    rx: Receiver<Vec<String>>,
}

impl Events {
    fn watch() -> Option<Self> {
        let mut child = Command::new("lipc-wait-event")
            .args(["-m", "-s", "120", BTFD, "*"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let out = child.stdout.take()?;
        let (tx, rx) = channel();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(fields(&line)).is_err() {
                    break;
                }
            }
        });
        // It prints nothing once subscribed, so give it a moment before acting
        thread::sleep(Duration::from_millis(200));
        Some(Self { child, rx })
    }

    /// The next event within `limit`, or None.
    fn next(&self, limit: Duration) -> Option<Vec<String>> {
        match self.rx.recv_timeout(limit) {
            Ok(ev) => Some(ev),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                thread::sleep(limit);
                None
            }
        }
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Whether an event is `name`'s result for this address: Some(true) on success.
fn result_for(ev: &[String], name: &str, mac: &str) -> Option<bool> {
    (ev.first()? == name && ev.iter().any(|f| f.eq_ignore_ascii_case(mac))).then(|| ev.get(1).map_or(false, |s| s == "0"))
}

/// Let Amazon's event runner start the audio mixer, which the radio needs.
///
/// lipc-daemon runs its scripts one at a time, and on every Wi-Fi change it runs
/// updatetime, which hangs for minutes on time servers the firewall blocks. Amazon's
/// AUTOTIME_OFF flag (in RAM, gone at reboot) makes updatetime return at once.
fn clear_event_jam() {
    if Path::new("/mnt/us/FIREWALL_OFF").exists() {
        return;
    }
    if std::fs::write("/var/run/AUTOTIME_OFF", "").is_ok() {
        let _ = run_limited("pkill", &["-f", "^/bin/sh /usr/sbin/updatetime"], None, LIPC_LIMIT);
        thread::sleep(Duration::from_millis(300));
    }
}

fn radio_up(events: &Events) -> bool {
    if radio_on() {
        return true;
    }
    clear_event_jam();
    if !set_str("BTenable", "1:1") {
        return false;
    }
    let begun = Instant::now();
    let mut nudged = false;
    while begun.elapsed() < RADIO_LIMIT {
        if let Some(ev) = events.next(Duration::from_millis(400)) {
            if ev.first().map(String::as_str) == Some("BTstateChanged") {
                return state_is_on(ev.get(1).map(String::as_str));
            }
        }
        if radio_on() {
            return true;
        }
        // The same command lipc-daemon runs, in case it is busy with something else
        if !nudged && begun.elapsed() > Duration::from_secs(3) {
            nudged = true;
            let _ = run_limited("initctl", &["start", "audiomgrd"], None, LIPC_LIMIT);
        }
    }
    false
}

fn disconnect(events: &Events, mac: &str) -> bool {
    if !set_str("Disconnect", mac) {
        return false;
    }
    let end = Instant::now() + CONNECT_LIMIT;
    while Instant::now() < end {
        if let Some(ok) = events.next(Duration::from_millis(500)).and_then(|ev| result_for(&ev, "Disconnect_Result", mac)) {
            return ok;
        }
    }
    false
}

fn connect(events: &Events, mac: &str) -> bool {
    for other in read_list("ListConnected") {
        if other.mac.eq_ignore_ascii_case(mac) {
            return true;
        }
        disconnect(events, &other.mac);
    }
    if !set_str("Connect", mac) {
        return false;
    }
    let end = Instant::now() + CONNECT_LIMIT;
    while Instant::now() < end {
        if let Some(ok) = events.next(Duration::from_millis(500)).and_then(|ev| result_for(&ev, "Connect_Result", mac)) {
            return ok;
        }
    }
    read_list("ListConnected").iter().any(|d| d.mac.eq_ignore_ascii_case(mac))
}

fn pair(events: &Events, tx: &Sender<Update>, answer: &AtomicU8, mac: &str) -> bool {
    if !set_str("Bond", mac) {
        return false;
    }
    let end = Instant::now() + PAIR_LIMIT;
    while Instant::now() < end {
        if let Some(ev) = events.next(Duration::from_millis(250)) {
            if let Some(ok) = result_for(&ev, "Bond_Result", mac) {
                return ok;
            }
            if ev.first().map(String::as_str) == Some("btPairNumericPinToDisplay") {
                let code = ev.get(1).cloned().unwrap_or_default();
                let _ = tx.send(Update::Passkey(format!("{code:0>6}")));
            }
        }
        match answer.swap(ANSWER_NONE, Ordering::SeqCst) {
            ANSWER_YES => {
                set_int("PairUserConfirmation", 1);
            }
            ANSWER_NO => {
                set_int("PairUserConfirmation", 0);
                return false;
            }
            _ => {}
        }
    }
    false
}

fn scan(events: &Events, tx: &Sender<Update>, stop: &AtomicBool) -> Option<String> {
    let mut snap = snapshot();
    let mut found = 0;
    for _ in 0..SCAN_ROUNDS {
        if !set_int("DiscoverA2DP", 1) {
            return Some("Couldn't start looking for headphones.".to_string());
        }
        let end = Instant::now() + SCAN_LIMIT;
        while Instant::now() < end {
            if stop.load(Ordering::SeqCst) {
                set_int("DiscoverA2DP", 0);
                return None;
            }
            let Some(ev) = events.next(Duration::from_millis(250)) else { continue };
            match ev.first().map(String::as_str) {
                Some("Discover_Result") => {
                    if let Some(mac) = ev.iter().find(|f| is_mac(f)) {
                        let known = snap.devices.len();
                        let name = ev.get(1).filter(|n| !n.trim().is_empty()).unwrap_or(mac);
                        merge(&mut snap.devices, vec![Device { name: name.clone(), mac: mac.clone(), ..Default::default() }]);
                        if snap.devices.len() > known {
                            found += 1;
                            let _ = tx.send(Update::Progress(snap.clone()));
                        }
                    }
                }
                Some("Discover_Complete") => break,
                _ => {}
            }
        }
        if found > 0 {
            return None;
        }
    }
    Some("No headphones found. Put them in pairing mode, then search again.".to_string())
}

fn run(op: &Op, tx: &Sender<Update>, stop: &AtomicBool, answer: &AtomicU8) -> Option<String> {
    if matches!(op, Op::Refresh) {
        return None;
    }
    let Some(events) = Events::watch() else {
        return Some("Bluetooth isn't available on this device.".to_string());
    };
    if matches!(op, Op::Off) {
        set_str("BTenable", "0:1");
        let end = Instant::now() + Duration::from_secs(10);
        while radio_on() {
            if Instant::now() > end {
                return Some("Bluetooth didn't turn off. Try again.".to_string());
            }
            events.next(Duration::from_millis(300));
        }
        return None;
    }
    if !radio_up(&events) {
        return Some("Bluetooth didn't turn on. Try again.".to_string());
    }
    match op {
        Op::On => {
            let snap = snapshot();
            let waiting = !snap.devices.is_empty() && !snap.devices.iter().any(|d| d.connected);
            let _ = tx.send(Update::Progress(snap));
            // btfd reconnects the last headphones by itself; show them when they arrive
            let end = Instant::now() + Duration::from_secs(12);
            while waiting && Instant::now() < end {
                match events.next(Duration::from_millis(500)).as_deref().and_then(|ev| ev.first()).map(String::as_str) {
                    Some("Connect_Result") | Some("noConnectedDeviceInRange") => break,
                    _ => {}
                }
            }
            None
        }
        Op::Scan => scan(&events, tx, stop),
        Op::Pair(d) => {
            if !pair(&events, tx, answer, &d.mac) {
                return Some(format!("Couldn't pair with {}. Put it in pairing mode and try again.", d.name));
            }
            (!connect(&events, &d.mac)).then(|| format!("Paired with {}, but it didn't connect. Tap it to try again.", d.name))
        }
        Op::Connect(d) => (!connect(&events, &d.mac)).then(|| format!("Couldn't connect to {}. Is it on and nearby?", d.name)),
        Op::Disconnect(d) => (!disconnect(&events, &d.mac)).then(|| format!("Couldn't disconnect {}.", d.name)),
        Op::Forget(d) => {
            if d.connected {
                disconnect(&events, &d.mac);
            }
            set_str("Unbond", &d.mac);
            let end = Instant::now() + Duration::from_secs(10);
            while Instant::now() < end {
                if let Some(ok) = events.next(Duration::from_millis(500)).and_then(|ev| result_for(&ev, "Unbond_Result", &d.mac)) {
                    return (!ok).then(|| format!("Couldn't forget {}.", d.name));
                }
            }
            Some(format!("Couldn't forget {}.", d.name))
        }
        Op::Refresh | Op::Off => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hash_lists() {
        let text = "Hash Index: 0\n\tbd_name = \"Ash's Buds = \"Pro\"\"\n\tbd_address = \"AA:BB:CC:DD:EE:0F\"\n\tis_connected = (0)\n\tis_paired = (1)\n\nHash Index: 1\n\tbd_name = \"\"\n\tbd_address = \"11:22:33:44:55:66\"\n\tis_connected = (1)\n\n";
        let d = parse_devices(text);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].name, "Ash's Buds = \"Pro\"");
        assert!(d[0].paired && !d[0].connected);
        assert_eq!(d[1].name, "11:22:33:44:55:66");
        assert!(d[1].connected);
        assert!(parse_devices("").is_empty());
        assert!(parse_devices("Hash Index: 0\n\tbd_name = \"x\"\n\tbd_address = \"nope\"\n").is_empty());
    }

    #[test]
    fn reads_event_results() {
        let ev = fields("Bond_Result 0 \"My Headphones\" \"AA:BB:CC:DD:EE:0F\"\n");
        assert_eq!(ev, ["Bond_Result", "0", "My Headphones", "AA:BB:CC:DD:EE:0F"]);
        assert_eq!(result_for(&ev, "Bond_Result", "aa:bb:cc:dd:ee:0f"), Some(true));
        assert_eq!(result_for(&ev, "Connect_Result", "aa:bb:cc:dd:ee:0f"), None);
        assert_eq!(result_for(&fields("Bond_Result 5 \"\" \"AA:BB:CC:DD:EE:0F\""), "Bond_Result", "AA:BB:CC:DD:EE:0F"), Some(false));
    }

    #[test]
    fn connected_headphones_mean_the_radio_is_on() {
        assert!(state_is_on(Some("1")) && state_is_on(Some("2\n")));
        assert!(!state_is_on(Some("0")) && !state_is_on(Some("")) && !state_is_on(None));
    }

    #[test]
    fn merge_matches_by_address() {
        let mut a = vec![Device { name: "Buds".into(), mac: "AA:BB:CC:DD:EE:0F".into(), paired: true, connected: false }];
        merge(&mut a, vec![Device { name: "Buds".into(), mac: "aa:bb:cc:dd:ee:0f".into(), paired: false, connected: true }]);
        assert_eq!(a.len(), 1);
        assert!(a[0].paired && a[0].connected);
    }

    /// On a Kindle only: radio on, one search, radio off. Run the armv7 test binary with
    /// `--ignored --nocapture device_radio_cycle`.
    #[test]
    #[ignore]
    fn device_radio_cycle() {
        let finish = |op: Op, want_on: bool| {
            let t = Instant::now();
            let s = start(op.clone());
            loop {
                match s.poll() {
                    Some(Update::Done(snap, note)) => {
                        println!("{op:?}: on={} devices={} note={note:?} in {:.1}s", snap.on, snap.devices.len(), t.elapsed().as_secs_f32());
                        assert_eq!(snap.on, want_on);
                        return;
                    }
                    Some(_) => {}
                    None => thread::sleep(Duration::from_millis(50)),
                }
                assert!(t.elapsed() < Duration::from_secs(90));
            }
        };
        finish(Op::On, true);
        finish(Op::Scan, true);
        finish(Op::Off, false);
        finish(Op::On, true);
        finish(Op::Off, false);
    }

    /// On a Kindle with paired headphones: they are read from btfd. Changes nothing.
    #[test]
    #[ignore]
    fn device_lists_paired() {
        let snap = snapshot();
        println!("{snap:?}");
        assert!(!snap.devices.is_empty());
    }

    #[test]
    fn slow_commands_are_stopped() {
        let t = Instant::now();
        assert!(run_limited("sleep", &["5"], None, Duration::from_millis(100)).is_none());
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(run_limited("cat", &[], Some("hi"), Duration::from_secs(2)).as_deref(), Some("hi"));
    }
}
