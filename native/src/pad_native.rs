//! Isolated diagnostic for a consenting foreground test window. No hooks.
use super::*;
use input::Pt;
use press::{packet, send};

#[derive(Clone, Copy)]
struct Tap {
    pos: Pt,
    time: u64,
    count: u8,
}

pub(super) struct Proxy {
    pid: u32,
    main: Rect,
    track: Track,
    start: Pt,
    pending: Option<Tap>,
    button_since: Option<u64>,
    held: bool,
    ignore: bool,
    native_until: u64,
    part: (f64, f64),
}
impl Proxy {
    pub(super) fn new(pid: u32, main: Rect) -> Self {
        Self {
            pid,
            main,
            track: Track::default(),
            start: (0, 0),
            pending: None,
            button_since: None,
            held: false,
            ignore: false,
            native_until: 0,
            part: (0., 0.),
        }
    }
    fn eligible(&self) -> Option<Pt> {
        let pos = position()?;
        let w = fg();
        if w == 0
            || pid(w) != self.pid
            || root(input::hit(pos)) != w
            || !self.main.contains(pos.0, pos.1)
        {
            return None;
        }
        unsafe {
            if GetPropW(w as HWND, wide("LiteCUA.PadProbe").as_ptr()).is_null()
                || GetSystemMetrics(SM_SWAPBUTTON) != 0
            {
                return None;
            }
        }
        Some(pos)
    }
    fn release(&mut self) {
        if self.held && send(&[packet(MOUSEEVENTF_LEFTUP)]) == 1 {
            self.held = false;
        }
    }
    pub(super) fn pending(&self) -> bool {
        self.held || self.pending.is_some() || self.track.origin.is_some()
    }
    pub(super) fn cancel(&mut self) {
        self.release();
        self.ignore |= self.track.origin.is_some();
        self.pending = None;
        self.button_since = None;
        self.track = Track::default();
        self.part = (0., 0.);
    }
    pub(super) fn native(&mut self, now: u64, external: bool) {
        self.cancel();
        self.native_until = now + if external { 250 } else { 32 };
    }
    pub(super) fn flush(&mut self, now: u64, s: &mut Samples) {
        if self.held && self.eligible().is_none()
            || self.track.origin.is_some() && now - self.track.last > 130
        {
            self.cancel();
        }
        let Some(tap) = self.pending else { return };
        if self.track.origin.is_some() || now - tap.time < if tap.count == 1 { 165 } else { 95 } {
            return;
        }
        self.pending = None;
        if now - tap.time > 260 || self.eligible() != Some(tap.pos) || buttons() || self.held {
            return;
        }
        let pair = [packet(MOUSEEVENTF_LEFTDOWN), packet(MOUSEEVENTF_LEFTUP)];
        let batch = [pair[0], pair[1], pair[0], pair[1]];
        let n = send(&batch[..2 * tap.count as usize]);
        self.held = n % 2 != 0;
        self.release();
        s.posted += (n / 2) as u32;
    }
    pub(super) fn report(
        &mut self,
        points: &[Point],
        pressed: bool,
        lift: bool,
        now: u64,
        scale: Response,
        tapping: bool,
        s: &mut Samples,
    ) {
        if points.is_empty() {
            self.release();
            if lift
                && !pressed
                && !self.ignore
                && !self.track.blocked
                && self.track.origin.is_some()
                && (tapping || self.track.button)
                && (16..=280).contains(&(now - self.track.since))
                && self.eligible() == Some(self.start)
            {
                self.pending = Some(Tap {
                    pos: self.start,
                    time: now,
                    count: if self.pending.is_some() { 2 } else { 1 },
                });
                s.recognized += 1;
            }
            self.track = Track::default();
            self.button_since = None;
            self.ignore = false;
            self.part = (0., 0.);
            return;
        }
        if self.ignore {
            return;
        }
        let [p] = points else {
            self.cancel();
            self.ignore = true;
            return;
        };
        let Some(pos) = self.eligible() else {
            self.cancel();
            self.ignore = true;
            return;
        };
        if now < self.native_until || (!self.held && buttons()) || pressed && p.zone {
            self.cancel();
            self.ignore = true;
            return;
        }
        if let Some(o) = self.track.origin {
            if o.id != p.id || now - self.track.last > 130 {
                self.cancel();
                return;
            }
        } else {
            self.start = pos;
            self.pending = self
                .pending
                .filter(|q| q.pos == pos && q.count == 1 && now - q.time <= 165);
            self.track.origin = Some(*p);
            self.track.since = now;
        }
        self.track.last = now;
        if pressed {
            self.button_since.get_or_insert(now);
            self.track.button = true;
        }
        if !pressed && self.track.button {
            self.release();
            return;
        }
        let Some(old) = self.track.previous.replace(*p) else {
            return;
        };
        let o = self.track.origin.unwrap();
        let distance = (p.x - o.x).hypot(p.y - o.y);
        let delta = (p.x - old.x).hypot(p.y - old.y);
        if delta > 12. {
            self.cancel();
            return;
        }
        let wants_drag = self.pending.is_some() && distance >= 1.2 && now - self.track.since >= 32
            || self.button_since.is_some_and(|t| now - t >= 48);
        if wants_drag && !self.held {
            if pos != self.start || send(&[packet(MOUSEEVENTF_LEFTDOWN)]) != 1 {
                self.cancel();
                return;
            }
            self.held = true;
            self.track.blocked = true;
            self.pending = None;
            s.posted += 1;
        }
        if (!self.held
            && (self.pending.is_some() || pressed || distance < 1.2 || now - self.track.since < 32))
            || delta < 0.02
        {
            return;
        }
        self.track.blocked = true;
        let gain = scale.factor(&mut self.track, delta);
        let (x, y) = (
            (p.x - old.x) * gain + self.part.0,
            (p.y - old.y) * gain + self.part.1,
        );
        self.part = (x - x.round(), y - y.round());
        let coord = |v: i32, d: f64, n: i32| {
            (((v + d.round().clamp(-64., 64.) as i32).clamp(0, n - 1) as i64 * 65536 + 32768)
                / n as i64) as i32
        };
        let mut step = packet(MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE);
        step.Anonymous.mi.dx = coord(pos.0, x, self.main.w);
        step.Anonymous.mi.dy = coord(pos.1, y, self.main.h);
        if send(&[step]) != 1 {
            s.failed += 1;
            self.cancel()
        } else {
            s.assisted += 1
        }
    }
}
impl Drop for Proxy {
    fn drop(&mut self) {
        self.release()
    }
}
