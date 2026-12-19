//! The Bluetooth sheet: what it shows, where its rows are, and what a tap does.

use crate::bt::{self, Device, Op, Session, Snapshot, Update};
use crate::fb::{Fonts, Framebuffer, Rect};
use crate::*;
use std::time::{Duration, Instant};

const MAX_PAIRED: usize = 3;
const MAX_FOUND: usize = 4;
/// How often the open sheet re-reads the state: headphones come and go by themselves.
pub const REREAD: Duration = Duration::from_secs(3);

/// Bluetooth as the sheet shows it. A press shows its result at once; the running
/// operation then confirms it, or puts it back with a note saying why.
pub struct BtUi {
    pub snap: Snapshot,
    session: Option<Session>,
    op: Option<Op>,
    next: Option<Op>,
    note: Option<String>,
    passkey: Option<String>,
    forget_armed: Option<String>,
    last_read: Instant,
    /// Simulator: operations finish at once on made-up devices
    sim: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtTap {
    Ignored,
    Changed,
    Close,
}

pub struct BtLayout {
    pub sheet: Rect,
    done: Rect,
    switch_row: Rect,
    note_y: i32,
    paired: Vec<(Rect, Rect, usize)>,
    nearby_y: i32,
    search: Rect,
    found: Vec<(Rect, usize)>,
    no: Rect,
    yes: Rect,
}

impl BtUi {
    pub fn new(sim: bool) -> Self {
        let mut snap = Snapshot::default();
        if sim {
            snap.devices = vec![sample("Reading Buds", 1, true)];
        }
        Self { snap, session: None, op: None, next: None, note: None, passkey: None, forget_armed: None, last_read: Instant::now(), sim }
    }

    /// Read the current state; called as the sheet opens.
    pub fn open(&mut self) {
        self.note = None;
        self.forget_armed = None;
        if !self.busy() {
            self.snap.devices.retain(|d| d.paired);
            self.start(Op::Refresh);
        }
    }

    /// Re-read the state now and then while the sheet is open.
    pub fn keep_current(&mut self) {
        if !self.sim && !self.busy() && self.last_read.elapsed() >= REREAD {
            self.start(Op::Refresh);
        }
    }

    pub fn busy(&self) -> bool {
        self.session.is_some()
    }

    fn searching(&self) -> bool {
        matches!(self.op, Some(Op::Scan))
    }

    /// Show the outcome a press asks for before the radio catches up.
    fn start(&mut self, op: Op) {
        if !matches!(op, Op::Refresh) {
            self.passkey = None;
            self.forget_armed = None;
            self.note = None;
        }
        match &op {
            Op::On | Op::Scan => self.snap.on = true,
            Op::Off => {
                self.snap.on = false;
                self.snap.devices.retain(|d| d.paired);
                for d in self.snap.devices.iter_mut() {
                    d.connected = false;
                }
            }
            Op::Forget(d) => self.snap.devices.retain(|e| e.mac != d.mac),
            _ => {}
        }
        if self.sim {
            self.finish_sim(op);
        } else {
            self.session = Some(bt::start(op.clone()));
            self.op = Some(op);
        }
    }

    fn finish_sim(&mut self, op: Op) {
        let devices = &mut self.snap.devices;
        match op {
            Op::Scan => bt::merge(devices, vec![sample("Kitchen Speaker", 2, false), sample("Over-Ear 700", 3, false)]),
            Op::Pair(d) | Op::Connect(d) => {
                for e in devices.iter_mut() {
                    e.connected = e.mac == d.mac;
                    e.paired |= e.connected;
                }
                devices.sort_by_key(|e| !e.connected);
            }
            Op::Disconnect(_) => devices.iter_mut().for_each(|e| e.connected = false),
            _ => {}
        }
    }

    /// Take in whatever the running operation has reported; true if the sheet changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(update) = self.session.as_ref().and_then(Session::poll) {
            match update {
                Update::Progress(snap) => {
                    changed |= self.snap != snap;
                    self.snap = snap;
                }
                Update::Passkey(code) => {
                    self.passkey = Some(code);
                    changed = true;
                }
                Update::Done(mut snap, note) => {
                    // Keep devices found earlier on show until the radio goes off or the sheet reopens
                    if snap.on {
                        let found = self.snap.devices.iter().filter(|d| !d.paired).cloned().collect();
                        bt::merge(&mut snap.devices, found);
                    }
                    if matches!(self.op, Some(Op::Refresh)) {
                        let now = snap.devices.iter().find(|d| d.connected);
                        match (self.connected(), now) {
                            (Some(was), None) if snap.on => self.note = Some(format!("{} disconnected.", was.name)),
                            (None, Some(_)) => self.note = None,
                            _ => {}
                        }
                    }
                    if !matches!(self.op, Some(Op::Refresh)) || self.snap != snap || note.is_some() {
                        changed = true;
                    }
                    self.snap = snap;
                    if note.is_some() {
                        self.note = note;
                    }
                    self.session = None;
                    self.op = None;
                    self.last_read = Instant::now();
                    self.passkey = None;
                    if let Some(next) = self.next.take() {
                        self.start(next);
                    }
                }
            }
        }
        changed
    }

    /// Start an operation, ending a scan first if one is running.
    fn request(&mut self, op: Op) -> BtTap {
        match (&self.session, &self.op) {
            (None, _) => self.start(op),
            (Some(s), Some(Op::Scan)) => {
                s.stop_scan();
                self.note = None;
                if matches!(op, Op::Off) {
                    self.snap.on = false;
                }
                self.next = Some(op);
            }
            (_, Some(Op::Refresh)) => {
                if matches!(op, Op::On | Op::Off) {
                    self.snap.on = matches!(op, Op::On);
                }
                self.next = Some(op);
            }
            _ => return BtTap::Ignored,
        }
        BtTap::Changed
    }

    pub fn layout(&self, has_quote: bool, ts: TextSize) -> BtLayout {
        let y0 = STATUS_H + 6;
        let x = MARGIN + 40;
        let w = CONTENT_W - 80;
        let row = |y: i32| Rect::new(x, y, w, 70);

        let mut y = y0 + 352;
        let mut paired = Vec::new();
        for (i, _) in self.snap.devices.iter().enumerate().filter(|(_, d)| d.paired).take(MAX_PAIRED) {
            let r = row(y);
            paired.push((Rect::new(r.x, r.y, r.w - 190, r.h), Rect::new(r.x + r.w - 170, r.y, 170, r.h), i));
            y += 78;
        }
        if paired.is_empty() {
            y += 78;
        }
        let nearby_y = y + 62;
        let search = Rect::new(x + w - 320, nearby_y - 46, 320, 68);
        let mut fy = nearby_y + 36;
        let mut found = Vec::new();
        for (i, _) in self.snap.devices.iter().enumerate().filter(|(_, d)| !d.paired).take(MAX_FOUND) {
            found.push((row(fy), i));
            fy += 78;
        }
        let half = (w - 24) / 2;
        // The sheet keeps one height, so devices coming and going repaint nothing around it
        let bottom = snap_sheet_bottom(y0 + 352 + 78 * (MAX_PAIRED + MAX_FOUND) as i32 + 130, has_quote, ts);
        BtLayout {
            sheet: Rect::new(MARGIN, y0, CONTENT_W, bottom - y0),
            done: Rect::new(MARGIN + CONTENT_W - 156, y0 + 24, 116, 52),
            switch_row: Rect::new(x, y0 + 112, w, 84),
            note_y: y0 + 240,
            paired,
            nearby_y,
            search,
            found,
            no: Rect::new(x, nearby_y + 130, half, 76),
            yes: Rect::new(x + half + 24, nearby_y + 130, half, 76),
        }
    }

    pub fn tap(&mut self, x: i32, y: i32, has_quote: bool, ts: TextSize) -> BtTap {
        let l = self.layout(has_quote, ts);
        if l.done.contains(x, y) || !l.sheet.contains(x, y) {
            if let Some(s) = self.session.as_ref().filter(|_| self.searching()) {
                s.stop_scan();
            }
            return BtTap::Close;
        }
        if self.passkey.is_some() {
            let yes = l.yes.contains(x, y);
            if yes || l.no.contains(x, y) {
                if let Some(s) = &self.session {
                    s.confirm(yes);
                }
                self.passkey = None;
                return BtTap::Changed;
            }
            return BtTap::Ignored;
        }
        if l.switch_row.contains(x, y) {
            return self.request(if self.snap.on { Op::Off } else { Op::On });
        }
        if l.search.contains(x, y) && !self.searching() {
            return self.request(Op::Scan);
        }
        for &(name, forget, i) in &l.paired {
            let d = self.snap.devices[i].clone();
            if forget.contains(x, y) {
                if self.forget_armed.as_deref() == Some(d.mac.as_str()) {
                    return self.request(Op::Forget(d));
                }
                self.forget_armed = Some(d.mac);
                return BtTap::Changed;
            }
            if name.contains(x, y) {
                return self.request(if d.connected { Op::Disconnect(d) } else { Op::Connect(d) });
            }
        }
        if let Some(&(_, i)) = l.found.iter().find(|(r, _)| r.contains(x, y)) {
            return self.request(Op::Pair(self.snap.devices[i].clone()));
        }
        if self.forget_armed.take().is_some() {
            return BtTap::Changed;
        }
        BtTap::Ignored
    }

    /// Preview: one pair connected, one being paired.
    pub fn preview_pairing(&mut self) {
        self.snap.on = true;
        self.finish_sim(Op::Scan);
        self.snap.devices[0].connected = true;
        self.op = Some(Op::Pair(self.snap.devices[2].clone()));
    }

    fn connected(&self) -> Option<&Device> {
        self.snap.devices.iter().find(|d| d.connected)
    }

    /// The line under the switch.
    fn summary(&self) -> String {
        match &self.op {
            Some(Op::On) => "Turning on...".to_string(),
            Some(Op::Off) => "Turning off...".to_string(),
            _ => match self.connected() {
                _ if !self.snap.on => "Off · turn on to listen with headphones".to_string(),
                Some(d) => format!("Connected to {}", d.name),
                None => "On · no headphones connected".to_string(),
            },
        }
    }

    /// What is happening to one device right now.
    fn activity(&self, mac: &str) -> Option<&'static str> {
        let op = self.next.as_ref().or(self.op.as_ref())?;
        match op {
            Op::Pair(d) if d.mac == mac => Some("Pairing..."),
            Op::Connect(d) if d.mac == mac => Some("Connecting..."),
            Op::Disconnect(d) if d.mac == mac => Some("Disconnecting..."),
            _ => None,
        }
    }
}

fn sample(name: &str, n: u8, paired: bool) -> Device {
    Device { name: name.to_string(), mac: format!("00:00:00:00:00:{n:02X}"), paired, connected: false }
}

/// Bluetooth rune in the masthead; struck through while the radio is off.
pub fn draw_bt_button(fb: &mut Framebuffer, r: Rect, open: bool, on: bool) {
    let fg = draw_ear_cell(fb, r, open);
    let (cx, cy) = ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
    let (h, w) = (17.0, 9.5);
    let path = [(-w, -h * 0.5), (w, h * 0.5), (0.0, h), (0.0, -h), (w, -h * 0.5), (-w, h * 0.5)];
    for p in path.windows(2) {
        fb.draw_line_aa(cx + p[0].0, cy + p[0].1, cx + p[1].0, cy + p[1].1, 1.6, fg);
    }
    if !on {
        fb.draw_line_aa(cx - 16.0, cy - 17.0, cx + 16.0, cy + 17.0, 1.6, fg);
    }
}

/// What a device is doing, where its action otherwise sits.
fn draw_row_activity(fb: &mut Framebuffer, fonts: &Fonts, r: Rect, doing: &str, us: f32) {
    let w = Framebuffer::measure_text(&fonts.serif_italic, doing, 26.0 * us, 0.0);
    fb.draw_text(&fonts.serif_italic, doing, r.x + r.w - w, r.y + 45, 26.0 * us, SUBTLE, 0.0, None);
}

/// "Connect ›" at the right end of a row.
fn draw_row_action(fb: &mut Framebuffer, fonts: &Fonts, r: Rect, label: &str, us: f32) {
    let px = 26.0 * us;
    let w = Framebuffer::measure_text(&fonts.serif_italic, label, px, 0.0);
    fb.draw_text(&fonts.serif_italic, label, r.x + r.w - 26 - w, r.y + 45, px, INK, 0.0, None);
    draw_chevron(fb, (r.x + r.w - 8) as f32, (r.y + 36) as f32, 8.0, 1.0, 1.6, INK);
}

pub fn draw_bt_sheet(fb: &mut Framebuffer, fonts: &Fonts, layout: &Layout, ui: &BtUi) {
    let us = layout.text_size.ui_scale().min(1.12);
    let l = ui.layout(layout.has_quote, layout.text_size);
    let sh = l.sheet;
    let x = sh.x + 40;
    let w = sh.w - 80;
    draw_sheet_frame(fb, sh, layout.bt_btn.x + layout.bt_btn.w / 2, true);
    draw_section_head(fb, fonts, "BLUETOOTH", x, sh.y + 60, l.done.x - 24, 21.0 * us);
    draw_action(fb, fonts, l.done, "Done", true, 27.0 * us);
    draw_switch_row(fb, fonts, l.switch_row, "Bluetooth", &ui.summary(), ui.snap.on, us);
    if let Some(note) = &ui.note {
        fb.draw_text(&fonts.serif, note, x, l.note_y, 24.0 * us, INK, 0.0, Some(w));
    }

    let top = sh.y + 352;
    draw_caps(fb, fonts, "Your headphones", x, top - 22, 19.0 * us, MUTED);
    if l.paired.is_empty() {
        fb.draw_text(&fonts.serif_italic, "None paired yet", x, top + 45, 26.0 * us, MUTED, 0.0, None);
    }
    for &(r, forget, i) in &l.paired {
        let d = &ui.snap.devices[i];
        fb.hline(x, r.y - 4, w, 1, HAIRLINE);
        let font = if d.connected { &fonts.serif_bold } else { &fonts.serif };
        fb.draw_text(font, &d.name, r.x, r.y + 46, 29.0 * us, INK, 0.0, Some(r.w - 290));
        match ui.activity(&d.mac) {
            Some(doing) => draw_row_activity(fb, fonts, Rect::new(r.x, r.y, r.w - 8, r.h), doing, us),
            None => draw_row_action(fb, fonts, Rect::new(r.x, r.y, r.w - 8, r.h), if d.connected { "Disconnect" } else { "Connect" }, us),
        }
        fb.fill_rect(Rect::new(forget.x - 2, forget.y + 14, 1, forget.h - 28), HAIRLINE);
        let armed = ui.forget_armed.as_deref() == Some(d.mac.as_str());
        if armed {
            let b = Rect::new(forget.x + 12, forget.y + 6, forget.w - 12, forget.h - 12);
            fb.fill_rounded_rect(b, R_CTRL, INK);
            fb.draw_text_centered(&fonts.serif_bold, "Forget?", b, 25.0 * us, PAPER, 0.0);
        } else {
            fb.draw_text_centered(&fonts.serif_italic, "Forget", forget, 26.0 * us, MUTED, 0.0);
        }
    }

    fb.hline(x, l.nearby_y - 56, w, 1, HAIRLINE);
    if let Some(code) = &ui.passkey {
        draw_caps(fb, fonts, "Same code on your headphones?", x, l.nearby_y, 19.0 * us, MUTED);
        fb.draw_text_centered(&fonts.serif_bold, code, Rect::new(x, l.nearby_y + 24, w, 90), 64.0, INK, 8.0);
        draw_action(fb, fonts, l.no, "No, cancel", false, 28.0 * us);
        draw_action(fb, fonts, l.yes, "Yes, pair", true, 28.0 * us);
        return;
    }
    draw_caps(fb, fonts, "Nearby", x, l.nearby_y, 19.0 * us, MUTED);
    if ui.searching() {
        let s = "Searching...";
        let sw = Framebuffer::measure_text(&fonts.serif_italic, s, 26.0 * us, 0.0);
        fb.draw_text(&fonts.serif_italic, s, x + w - sw, l.nearby_y + 2, 26.0 * us, SUBTLE, 0.0, None);
    } else {
        draw_row_action(fb, fonts, Rect::new(l.search.x, l.nearby_y - 43, l.search.w, l.search.h), "Find headphones", us);
    }
    if l.found.is_empty() {
        let hint = if ui.searching() {
            "Put your headphones in pairing mode."
        } else {
            "Put your headphones in pairing mode, then tap Find headphones."
        };
        fb.draw_text(&fonts.serif_italic, hint, x, l.nearby_y + 81, 26.0 * us, MUTED, 0.0, Some(w));
    }
    for &(r, i) in &l.found {
        let d = &ui.snap.devices[i];
        fb.hline(x, r.y - 4, w, 1, HAIRLINE);
        fb.draw_text(&fonts.serif, &d.name, r.x, r.y + 46, 29.0 * us, INK, 0.0, Some(r.w - 240));
        match ui.activity(&d.mac) {
            Some(doing) => draw_row_activity(fb, fonts, r, doing, us),
            None => draw_row_action(fb, fonts, r, "Pair", us),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap_in(ui: &mut BtUi, r: Rect) -> BtTap {
        ui.tap(r.x + r.w / 2, r.y + r.h / 2, true, TextSize::Large)
    }

    #[test]
    fn find_pair_and_forget() {
        let mut ui = BtUi::new(true);
        let l = ui.layout(true, TextSize::Large);
        assert!(tap_in(&mut ui, l.switch_row) == BtTap::Changed && ui.snap.on);
        assert!(tap_in(&mut ui, l.search) == BtTap::Changed);
        let l = ui.layout(true, TextSize::Large);
        assert_eq!(l.found.len(), 2);
        tap_in(&mut ui, l.found[0].0);
        assert_eq!(ui.connected().unwrap().name, "Kitchen Speaker");

        // Forget needs a second tap on the same device
        let l = ui.layout(true, TextSize::Large);
        tap_in(&mut ui, l.paired[0].1);
        assert_eq!(ui.snap.devices.len(), 3);
        tap_in(&mut ui, l.paired[0].1);
        assert_eq!(ui.snap.devices.len(), 2);
        assert!(tap_in(&mut ui, l.done) == BtTap::Close);
    }

    #[test]
    fn sheet_fits_every_text_size() {
        let mut ui = BtUi::new(true);
        ui.snap.devices = (0..9).map(|n| sample("Device", n, n < 4)).collect();
        for ts in [TextSize::Standard, TextSize::Large, TextSize::ExtraLarge] {
            for has_quote in [true, false] {
                let l = ui.layout(has_quote, ts);
                let last = l.found.last().unwrap().0;
                assert!(last.y + last.h < l.sheet.y + l.sheet.h);
                assert!(l.sheet.y + l.sheet.h < SCREEN_H as i32);
                assert_eq!((l.paired.len(), l.found.len()), (MAX_PAIRED, MAX_FOUND));
            }
        }
    }
}
