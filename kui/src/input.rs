use crate::fb::{SCREEN_H, SCREEN_W};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::io::AsRawFd;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;

const SYN_REPORT: u16 = 0x00;
const BTN_TOUCH: u16 = 0x14a;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;

const LONG_PRESS: Duration = Duration::from_millis(550);
const TAP_MAX: Duration = Duration::from_millis(400);

const EVIOCGABS_MT_X: libc::Ioctl = 0x8018_4575u32 as libc::Ioctl;
const EVIOCGABS_MT_Y: libc::Ioctl = 0x8018_4576u32 as libc::Ioctl;
const EVIOCGABS_X: libc::Ioctl = 0x8018_4540u32 as libc::Ioctl;
const EVIOCGABS_Y: libc::Ioctl = 0x8018_4541u32 as libc::Ioctl;
const EVIOCGRAB: libc::Ioctl = 0x4004_4590u32 as libc::Ioctl;

#[repr(C)]
#[derive(Default)]
struct InputAbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[derive(Debug, Clone, Copy)]
pub enum TouchEvent {
    Tap { x: i32, y: i32 },
    LongPress { x: i32, y: i32 },
    SwipeLeft { y: i32 },
    SwipeRight { y: i32 },
    Sleep,
    Wake,
    Tick,
}

pub struct TouchInput {
    file: File,
    power_child: Option<Child>,
    power_out: Option<ChildStdout>,
    power_buf: String,
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
    start_x: i32,
    start_y: i32,
    has_start: bool,
    down_at: Instant,
    /// The finger still down has already been reported as a long press
    held: bool,
    cur_x: i32,
    cur_y: i32,
    down: bool,
    released: bool,
}

impl TouchInput {
    pub fn open() -> io::Result<Self> {
        let path = Self::find_touch_device().unwrap_or_else(|| "/dev/input/event1".to_string());
        let file = File::open(&path)?;
        let fd = file.as_raw_fd();

        unsafe {
            let grab: libc::c_int = 1;
            libc::ioctl(fd, EVIOCGRAB, grab);
        }

        let (min_x, max_x) = Self::query_axis(fd, EVIOCGABS_MT_X, EVIOCGABS_X, SCREEN_W as i32 - 1);
        let (min_y, max_y) = Self::query_axis(fd, EVIOCGABS_MT_Y, EVIOCGABS_Y, SCREEN_H as i32 - 1);

        eprintln!("[kui] touch={path} axis_x={min_x}..{max_x} axis_y={min_y}..{max_y}");
        let (power_child, power_out) = Self::spawn_power_watcher();

        Ok(Self {
            file,
            power_child,
            power_out,
            power_buf: String::new(),
            min_x,
            max_x,
            min_y,
            max_y,
            start_x: 0,
            start_y: 0,
            has_start: false,
            down_at: Instant::now(),
            held: false,
            cur_x: 0,
            cur_y: 0,
            down: false,
            released: false,
        })
    }

    fn spawn_power_watcher() -> (Option<Child>, Option<ChildStdout>) {
        let Ok(mut child) = Command::new("/usr/bin/lipc-wait-event")
            .args([
                "-m",
                "-s",
                "0",
                "com.lab126.powerd",
                "goingToScreenSaver,outOfScreenSaver,wakeupFromSuspend",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return (None, None);
        };
        let out = child.stdout.take();
        if let Some(ref o) = out {
            unsafe {
                let fd = o.as_raw_fd();
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags >= 0 {
                    libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
                }
            }
        }
        (Some(child), out)
    }

    fn stop_power_watcher(&mut self) {
        self.power_out = None;
        if let Some(mut c) = self.power_child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.power_buf.clear();
    }

    fn parse_power_event(&mut self) -> Option<TouchEvent> {
        while let Some(nl) = self.power_buf.find('\n') {
            let line: String = self.power_buf.drain(..=nl).collect();
            if line.contains("goingToScreenSaver") {
                return Some(TouchEvent::Sleep);
            }
            if line.contains("outOfScreenSaver") || line.contains("wakeupFromSuspend") {
                return Some(TouchEvent::Wake);
            }
        }
        None
    }

    fn find_touch_device() -> Option<String> {
        let text = std::fs::read_to_string("/proc/bus/input/devices").ok()?;
        let mut is_touch = false;
        for line in text.lines() {
            if line.is_empty() {
                is_touch = false;
            } else if line.contains("pt_mt") || line.contains("touch") || line.contains("cyttsp") {
                is_touch = true;
            } else if is_touch && line.starts_with("H: Handlers=") {
                for tok in line.split_whitespace() {
                    if tok.starts_with("event") {
                        return Some(format!("/dev/input/{tok}"));
                    }
                }
            }
        }
        None
    }

    fn query_axis(
        fd: i32,
        mt_req: libc::Ioctl,
        abs_req: libc::Ioctl,
        fallback_max: i32,
    ) -> (i32, i32) {
        let mut info = InputAbsInfo::default();
        if unsafe { libc::ioctl(fd, mt_req, &mut info) } == 0 && info.maximum > info.minimum {
            return (info.minimum, info.maximum);
        }
        if unsafe { libc::ioctl(fd, abs_req, &mut info) } == 0 && info.maximum > info.minimum {
            return (info.minimum, info.maximum);
        }
        (0, fallback_max)
    }

    fn scale_x(&self, raw: i32) -> i32 {
        let span = (self.max_x - self.min_x).max(1) as i64;
        let v = ((raw - self.min_x) as i64 * (SCREEN_W as i64 - 1)) / span;
        v.clamp(0, SCREEN_W as i64 - 1) as i32
    }

    fn scale_y(&self, raw: i32) -> i32 {
        let span = (self.max_y - self.min_y).max(1) as i64;
        let v = ((raw - self.min_y) as i64 * (SCREEN_H as i64 - 1)) / span;
        v.clamp(0, SCREEN_H as i64 - 1) as i32
    }

    /// A finger held still past the threshold, reported while it is still down.
    fn long_press_due(&self) -> bool {
        self.down
            && self.has_start
            && !self.held
            && (self.cur_x - self.start_x).abs() < 40
            && (self.cur_y - self.start_y).abs() < 40
            && self.down_at.elapsed() >= LONG_PRESS
    }

    pub fn next_event(&mut self, timeout_ms: i32) -> io::Result<TouchEvent> {
        let touch_fd = self.file.as_raw_fd();
        loop {
            if self.long_press_due() {
                self.held = true;
                return Ok(TouchEvent::LongPress { x: self.cur_x, y: self.cur_y });
            }
            // Wake when a finger held down reaches the long-press threshold
            let timeout_ms = if self.down && self.has_start && !self.held {
                let left = LONG_PRESS.saturating_sub(self.down_at.elapsed()).as_millis() as i32 + 1;
                if timeout_ms < 0 { left } else { timeout_ms.min(left) }
            } else {
                timeout_ms
            };
            if let Some(ev) = self.parse_power_event() {
                return Ok(ev);
            }
            let mut pfds = [
                libc::pollfd {
                    fd: touch_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: self.power_out.as_ref().map(|o| o.as_raw_fd()).unwrap_or(-1),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let nfds = if pfds[1].fd >= 0 { 2 } else { 1 };
            let ret = unsafe { libc::poll(pfds.as_mut_ptr(), nfds, timeout_ms) };
            if ret < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    return Ok(TouchEvent::Tick);
                }
                return Err(err);
            }
            if ret == 0 {
                if self.long_press_due() {
                    continue;
                }
                return Ok(TouchEvent::Tick);
            }

            // Event-driven powerd notification (zero D-Bus polling!)
            if nfds == 2 && (pfds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
                let mut eof = false;
                if let Some(ref mut out) = self.power_out {
                    let mut tmp = [0u8; 256];
                    loop {
                        match out.read(&mut tmp) {
                            Ok(0) => {
                                eof = true;
                                break;
                            }
                            Ok(n) => {
                                self.power_buf.push_str(&String::from_utf8_lossy(&tmp[..n]));
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(_) => {
                                eof = true;
                                break;
                            }
                        }
                    }
                }
                if eof {
                    self.stop_power_watcher();
                    let (c, o) = Self::spawn_power_watcher();
                    self.power_child = c;
                    self.power_out = o;
                }
                if let Some(ev) = self.parse_power_event() {
                    return Ok(ev);
                }
                if (pfds[0].revents & libc::POLLIN) == 0 {
                    continue;
                }
            }

            if (pfds[0].revents & libc::POLLIN) == 0 {
                continue;
            }

            let mut buf = [0u8; 16];
            self.file.read_exact(&mut buf)?;
            let ev_type = u16::from_le_bytes([buf[8], buf[9]]);
            let ev_code = u16::from_le_bytes([buf[10], buf[11]]);
            let ev_val = i32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);

            match ev_type {
                EV_ABS => match ev_code {
                    ABS_MT_POSITION_X | ABS_X => {
                        self.cur_x = self.scale_x(ev_val);
                        if self.down && !self.has_start {
                            self.start_x = self.cur_x;
                        }
                    }
                    ABS_MT_POSITION_Y | ABS_Y => {
                        self.cur_y = self.scale_y(ev_val);
                        if self.down && !self.has_start {
                            self.start_y = self.cur_y;
                        }
                    }
                    ABS_MT_TRACKING_ID => {
                        if ev_val >= 0 {
                            self.down = true;
                            self.has_start = false;
                            self.held = false;
                        } else if self.down {
                            self.down = false;
                            self.released = true;
                        }
                    }
                    _ => {}
                },
                EV_KEY if ev_code == BTN_TOUCH => {
                    if ev_val > 0 {
                        self.down = true;
                        self.has_start = false;
                        self.held = false;
                    } else if self.down {
                        self.down = false;
                        self.released = true;
                    }
                }
                EV_SYN if ev_code == SYN_REPORT => {
                    if self.down && !self.has_start {
                        self.start_x = self.cur_x;
                        self.start_y = self.cur_y;
                        self.has_start = true;
                        self.down_at = Instant::now();
                    }
                    if self.released {
                        self.released = false;
                        let dx = self.cur_x - self.start_x;
                        let dy = self.cur_y - self.start_y;
                        self.has_start = false;
                        // Lifting after a long press is not a tap
                        if std::mem::take(&mut self.held) {
                            continue;
                        }
                        if dx.abs() >= 110 && dx.abs() * 2 > dy.abs() * 3 {
                            let mid_y = (self.start_y + self.cur_y) / 2;
                            if dx < 0 {
                                return Ok(TouchEvent::SwipeLeft { y: mid_y });
                            } else {
                                return Ok(TouchEvent::SwipeRight { y: mid_y });
                            }
                        }
                        // A tap is short and still: a finger that slid, or lingered without reaching a
                        // long press, was not meant as one
                        if dx.abs() >= 40 || dy.abs() >= 40 || self.down_at.elapsed() >= TAP_MAX {
                            continue;
                        }
                        return Ok(TouchEvent::Tap {
                            x: self.start_x,
                            y: self.start_y,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    pub fn release_grab(&mut self) {
        self.stop_power_watcher();
        unsafe {
            let grab: libc::c_int = 0;
            libc::ioctl(self.file.as_raw_fd(), EVIOCGRAB, grab);
        }
    }
}

impl Drop for TouchInput {
    fn drop(&mut self) {
        self.release_grab();
    }
}
