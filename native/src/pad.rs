use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use windows_sys::Win32::{Devices::HumanInterfaceDevice::*, UI::Input::*};
const TAG: usize = 0x4c545041;
#[cfg(feature = "pad-lab")]
#[path = "pad_native.rs"]
mod native;
#[path = "pad_press.rs"]
mod press;
fn settings() -> [u32; 11] {
    unsafe {
        let mut s = [0u32; 11];
        s[0] = 1;
        if SystemParametersInfoW(0xae, 44, s.as_mut_ptr().cast(), 0) == 0 {
            return legacy_settings();
        }
        s
    }
}
// Older Windows builds expose touchpad preferences separately. Use them only
// as hints: presence still requires an actual precision HID collection.
fn legacy_settings() -> [u32; 11] {
    let mut s = [0; 11];
    let preferences = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad")
        .ok();
    let read = |name: &str, default: u32| {
        preferences
            .as_ref()
            .and_then(|k| k.get_value::<u32, _>(name).ok())
            .unwrap_or(default)
    };
    for (name, bit, default) in [
        ("TapsEnabled", 4, 1),
        ("TapAndDrag", 8, 1),
        ("TwoFingerTapEnabled", 16, 1),
        ("RightClickZoneEnabled", 32, 1),
        ("PanEnabled", 128, 1),
        ("ScrollDirection", 512, 0),
    ] {
        if read(name, default) == 1 {
            s[4] |= bit;
        }
    }
    s[6] = read("CursorSpeed", 10).clamp(1, 20);
    s
}
fn legacy_enabled() -> Option<bool> {
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
    };
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let Ok(k) = RegKey::predef(hive)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad\Status")
        else {
            continue;
        };
        if let Ok(value) = k.get_value::<u32, _>("Enabled") {
            return match value {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            };
        }
    }
    None
}
fn assist_enabled(s: &[u32; 11], explicit: bool) -> bool {
    if s[0] != 0 {
        return s[3] & 0x19 == 0x19;
    }
    legacy_enabled().unwrap_or(explicit)
}
#[derive(Clone, Copy)]
struct Finger {
    link: u16,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
#[derive(Clone, Copy, Default)]
struct Point {
    id: u32,
    x: f64,
    y: f64,
    zone: bool,
}
struct Device {
    handle: HANDLE,
    data: Vec<u64>,
    size: u32,
    slots: Vec<Finger>,
}
impl Device {
    unsafe fn find() -> Option<Self> {
        let mut n = 0;
        let size = size_of::<RAWINPUTDEVICELIST>() as u32;
        if GetRawInputDeviceList(null_mut(), &mut n, size) != 0 || n == 0 || n > 4096 {
            return None;
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize];
        if GetRawInputDeviceList(list.as_mut_ptr(), &mut n, size) == u32::MAX {
            return None;
        }
        list.into_iter()
            .filter(|d| d.dwType == 2)
            .find_map(|d| Self::open(d.hDevice))
    }
    unsafe fn open(handle: HANDLE) -> Option<Self> {
        let mut len = 0;
        if GetRawInputDeviceInfoW(handle, RIDI_PREPARSEDDATA, null_mut(), &mut len) != 0
            || len == 0
            || len > 1048576
        {
            return None;
        }
        let mut data = vec![0u64; (len as usize).div_ceil(8)];
        let ptr = data.as_mut_ptr();
        let mut caps = HIDP_CAPS::default();
        if GetRawInputDeviceInfoW(handle, RIDI_PREPARSEDDATA, ptr.cast(), &mut len) == u32::MAX
            || HidP_GetCaps(ptr as _, &mut caps) < 0
            || caps.UsagePage != 13
            || caps.Usage != 5
        {
            return None;
        }
        let mut n = caps.NumberInputValueCaps;
        if n == 0 || n > 1024 {
            return None;
        }
        let mut values = vec![HIDP_VALUE_CAPS::default(); n as usize];
        if HidP_GetValueCaps(0, values.as_mut_ptr(), &mut n, ptr as _) < 0 {
            return None;
        }
        let mut slots = vec![];
        let has = |v: &HIDP_VALUE_CAPS, page, usage| {
            v.UsagePage == page
                && (v.Anonymous.Range.UsageMin == usage
                    || v.IsRange
                        && v.Anonymous.Range.UsageMin < usage
                        && v.Anonymous.Range.UsageMax >= usage)
        };
        for v in values
            .iter()
            .filter(|v| v.LinkCollection != 0 && has(v, 13, 0x51))
        {
            let link = v.LinkCollection;
            let axis = |code, default| {
                let a = values
                    .iter()
                    .find(|a| a.LinkCollection == link && has(a, 1, code))?;
                let exp = ((a.UnitsExp as i32 & 15) + 8) % 16 - 8;
                let unit = match a.Units {
                    0x11 => 10.,
                    0x13 => 25.4,
                    _ => 0.,
                };
                let mm = (a.PhysicalMax as f64 - a.PhysicalMin as f64) * unit * 10f64.powi(exp);
                let span = if (20.0..=400.).contains(&mm) {
                    mm
                } else {
                    default
                };
                if a.LogicalMax <= a.LogicalMin {
                    return None;
                }
                Some((
                    (a.LogicalMax as f64 - a.LogicalMin as f64) / span,
                    a.LogicalMax as f64,
                ))
            };
            if let (Some((x, w)), Some((y, h))) = (axis(48, 120.), axis(49, 75.)) {
                slots.push(Finger { link, x, y, w, h })
            }
        }
        if slots.is_empty() {
            None
        } else {
            Some(Self {
                handle,
                data,
                size: caps.InputReportByteLength as u32,
                slots,
            })
        }
    }
    unsafe fn read(&self, r: &mut [u8], s: &[u32; 11]) -> Option<(Vec<Point>, bool, bool)> {
        if self.size as usize != r.len() {
            return None;
        }
        let data = self.data.as_ptr() as isize;
        let ptr = r.as_mut_ptr();
        let val = |p, l, u| {
            let mut n = 0;
            (HidP_GetUsageValue(0, p, l, u, &mut n, data, ptr, self.size) >= 0).then_some(n)
        };
        let usages = |page, link| {
            let mut bits = [0u16; 24];
            let mut count = 24;
            if HidP_GetUsages(
                0,
                page,
                link,
                bits.as_mut_ptr(),
                &mut count,
                data,
                ptr,
                self.size,
            ) < 0
                || count > 24
            {
                return None;
            }
            Some(bits[..count as usize].to_vec())
        };
        let count = val(13, 0, 0x54)? as usize;
        if count > 2 || count > self.slots.len() {
            return None;
        }
        let pressed = usages(9, 0).is_some_and(|x| x.contains(&1));
        let mut pts = vec![];
        for f in &self.slots[..count] {
            let bits = usages(13, f.link)?;
            if !bits.contains(&0x42) {
                let lifted = count == 1
                    || (count == 2
                        && pts.is_empty()
                        && !usages(13, self.slots[1].link)?.contains(&0x42));
                return lifted.then_some((vec![], pressed, true));
            }
            if !bits.contains(&0x47) {
                return None;
            }
            let id = val(13, f.link, 0x51)?;
            let x = val(1, f.link, 48)? as f64;
            let y = val(1, f.link, 49)? as f64;
            let zone = s[4] & 32 != 0
                && x >= f.w * (1. - if s[9] == 0 { 0.5 } else { s[9] as f64 / 100. })
                && y >= f.h * (1. - if s[10] == 0 { 0.3 } else { s[10] as f64 / 100. });
            pts.push(Point {
                id,
                x: x / f.x,
                y: y / f.y,
                zone,
            })
        }
        pts.sort_by_key(|p| p.id);
        if pts.len() == 2 && pts[0].id == pts[1].id {
            return None;
        }
        Some((pts, pressed, false))
    }
}
fn gain() -> f64 {
    let mut files = vec![];
    if let Ok(exe) = env::current_exe() {
        files.push(exe.with_extension("touchpad"))
    }
    if let Some(root) = env::var_os("LOCALAPPDATA") {
        files.push(std::path::PathBuf::from(root).join("LiteCUA/pointer.touchpad"))
    }
    files
        .into_iter()
        .find_map(|p| {
            let m = fs::symlink_metadata(&p).ok()?;
            if !m.is_file() || m.len() > 32 {
                return None;
            }
            fs::read_to_string(p)
                .ok()?
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| (3.0..=32.0).contains(n))
        })
        .unwrap_or(12.)
}
pub fn available() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    assist_enabled(&settings(), false) && *FOUND.get_or_init(|| unsafe { Device::find().is_some() })
}
pub fn info() -> V {
    let s = settings();
    let d = unsafe { Device::find() };
    let active = assist_enabled(&s, false);
    let descriptor=d.as_ref().map(|p|json!({"report_bytes":p.size,"contact_slots":p.slots.len(),"x_units_per_mm":p.slots[0].x,"y_units_per_mm":p.slots[0].y}));
    json!({"ok":true,"supported":d.is_some(),"descriptor":descriptor,"automatic":active&&d.is_some(),"settings":{"active":active,"tap":s[4]&4!=0,"pan":s[4]&128!=0,"speed":s[6],"reverse":s[4]&512!=0},"initial_pixels_per_mm":gain()})
}
#[derive(PartialEq, Clone, Copy)]
struct Receiver {
    window: H,
    root: H,
    pid: u32,
    area: Rect,
}
fn recipient(p: input::Pt) -> Option<Receiver> {
    unsafe {
        let w = input::hit(p);
        let h = root(w);
        let process = pid(h);
        let area = client(w);
        if fg() != h
            || h == 0
            || process == std::process::id()
            || pid(w) != process
            || !area.contains(p.0, p.1)
            || IsWindowEnabled(w as HWND) == 0
            || IsHungAppWindow(h as HWND) != 0
            || matches!(
                class(h).as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "#32768"
            )
        {
            return None;
        }
        Some(Receiver {
            window: w,
            root: h,
            pid: process,
            area,
        })
    }
}
#[derive(Default)]
struct Track {
    saw_suppression: bool,
    velocity: Option<(Instant, f64)>,
    stationary: Option<(input::Pt, u64, f64, u64)>,
    origin: Option<Point>,
    previous: Option<Point>,
    pair: Option<(Point, Point)>,
    since: u64,
    last: u64,
    button: bool,
    blocked: bool,
    pan: bool,
    travel: f64,
    assist: bool,
    recipient: Option<Receiver>,
    native: bool,
}
// A calibration is scoped to the current worker, device and speed setting.
// Discard a mixed-device interval rather than attributing mouse travel to a finger.
static CALIBRATED: std::sync::Mutex<Option<(H, u32, Response)>> = std::sync::Mutex::new(None);
#[derive(Clone, Copy, Default)]
struct Response {
    gain: f64,
    speed: f64,
    slope: f64,
}
impl Response {
    fn factor(self, t: &mut Track, distance: f64) -> f64 {
        // Smooth only the gain. Apply the current delta immediately, including reversals.
        let now = Instant::now();
        let speed = match t.velocity {
            Some((last, previous)) => {
                let dt = now.duration_since(last).as_secs_f64();
                if dt > 0.05 {
                    0.
                } else {
                    (previous * 0.014 + distance) / (0.014 + dt)
                }
            }
            None => self.speed,
        };
        t.velocity = Some((now, speed));
        (self.gain + self.slope * (speed - self.speed)).clamp(self.gain * 0.4, self.gain * 1.45)
    }
}
#[derive(Default)]
struct Baseline {
    previous: Option<(Point, input::Pt, u64)>,
    millimetres: f64,
    pixels: f64,
    external: bool,
    segment: Option<(Instant, f64, f64)>,
    // Distance-weighted sums for fitting pixels/mm against speed, no coordinates.
    sums: [f64; 5],
}
impl Baseline {
    fn feed(&mut self, p: Point, pos: input::Pt, now: u64) {
        if let Some((old, cur, last)) = self.previous.replace((p, pos, now)) {
            let mm = (old.x - p.x).hypot(old.y - p.y);
            if p.id == old.id && now - last < 75 && mm <= 12. {
                let px = ((pos.0 - cur.0) as f64).hypot((pos.1 - cur.1) as f64);
                self.millimetres += mm;
                self.pixels += px;
                let (start, dist, travel) = self.segment.get_or_insert((Instant::now(), 0., 0.));
                *dist += mm;
                *travel += px;
                let seconds = start.elapsed().as_secs_f64();
                if seconds >= 0.038 {
                    let speed = *dist / seconds;
                    if *dist >= 1. && (3.0..=55.).contains(&(*travel / *dist)) {
                        self.sums[0] += *dist;
                        self.sums[1] += *dist * speed;
                        self.sums[2] += *dist * speed * speed;
                        self.sums[3] += *travel;
                        self.sums[4] += *travel * speed;
                    }
                    self.segment = Some((Instant::now(), 0., 0.));
                }
                return;
            }
        }
        self.segment = Some((Instant::now(), 0., 0.));
    }
    fn apply(&self, device: H, speed: u32, response: &mut Response) {
        if !self.external && self.millimetres > 12. && self.pixels > 80. {
            let [d, dv, dv2, px, pxv] = self.sums;
            let mean = dv / d.max(1.);
            let spread = dv2 - dv * mean;
            let gain = (self.pixels / self.millimetres).clamp(3., 40.);
            let slope = if d >= 20. && spread > 900. * d {
                ((pxv - px * mean) / spread).clamp(0., 0.6 * gain / mean.max(1.))
            } else {
                0.
            };
            *response = Response {
                gain,
                speed: mean,
                slope,
            };
            *CALIBRATED.lock().unwrap() = Some((device, speed, *response))
        }
    }
}
#[derive(Default)]
struct Samples {
    reports: u32,
    fingers: u32,
    pairs: u32,
    presses: u32,
    native: u32,
    external: u32,
    wheels: u32,
    assisted: u32,
    failed: u32,
    recognized: u32,
    posted: u32,
    suppressed: u32,
}
impl Samples {
    fn data(&self) -> V {
        json!({"pad_reports":self.reports,"fingers":self.fingers,"two_fingers":self.pairs,"presses":self.presses,"mouse_moves":self.native,"moves_with_device":self.external,"wheels":self.wheels,"assisted":self.assisted,"failed":self.failed,"suppressed":self.suppressed,"recognized":self.recognized,"posted":self.posted})
    }
}

struct Router {
    press: press::Press,
    #[cfg(feature = "pad-lab")]
    proxy: Option<native::Proxy>,
    stalled: Arc<AtomicUsize>,
    baseline: Baseline,
    phase: usize,
    samples: [Samples; 3],
    panel: H,
    panel_pending: Option<(u64, i32)>,
    assist: bool,
    device: Device,
    s: [u32; 11],
    main: Rect,
    scale: Response,
    frac: (f64, f64),
    gesture: Track,
    pending: std::collections::VecDeque<(u64, Receiver, input::Pt, i32)>,
    native_until: u64,
    suppressed: bool,
    ready: u64,
}
fn position() -> Option<input::Pt> {
    let mut p = POINT::default();
    (unsafe { GetPhysicalCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}
fn buttons() -> bool {
    [1, 2, 4, 16, 17, 18]
        .iter()
        .any(|k| unsafe { GetAsyncKeyState(*k) } < 0)
}
fn other_button_held() -> bool {
    [2, 4, 5, 6]
        .iter()
        .any(|k| unsafe { GetAsyncKeyState(*k) } < 0)
}
impl Router {
    fn summary(&self) -> V {
        json!({"pad":true,"assist":self.assist,"pixels_per_mm":self.scale.gain,"gain_slope":self.scale.slope,"before":self.samples[0].data(),"during":self.samples[1].data(),"after":self.samples[2].data(),"panel":if self.panel != 0 {gesture_panel::report()}else{V::Null}})
    }
    // Windows sometimes resumes precision touchpad translation only after lift.
    // Continue the one finger we were already assisting, never a new gesture.
    fn carrying(&self, now: u64) -> bool {
        #[cfg(feature = "pad-lab")]
        if let Some(proxy) = &self.proxy {
            return proxy.pending();
        }
        self.panel == 0
            && (self.gesture.assist || self.press.active())
            && self.gesture.previous.is_some()
            && now.saturating_sub(self.gesture.last) <= 125
    }
    fn release_contact(&mut self) {
        self.press.release();
        self.gesture = Track::default();
        self.frac = (0., 0.);
    }
    unsafe fn report(&mut self, bytes: &mut [u8], now: u64) {
        let Some((points, pressed, lift)) = self.device.read(bytes, &self.s) else {
            self.press.interrupt();
            #[cfg(feature = "pad-lab")]
            if let Some(proxy) = &mut self.proxy {
                proxy.cancel();
            }
            self.gesture.blocked = true;
            self.gesture.previous = None;
            return;
        };
        let mut cursor = CURSORINFO::default();
        cursor.cbSize = size_of_val(&cursor) as _;
        let hidden = GetCursorInfo(&mut cursor) != 0 && cursor.flags & 2 != 0;
        let stats = &mut self.samples[self.phase];
        stats.reports += 1;
        stats.fingers += (points.len() == 1) as u32;
        stats.pairs += (points.len() == 2) as u32;
        stats.presses += pressed as u32;
        stats.suppressed += hidden as u32;
        #[cfg(feature = "pad-lab")]
        if let Some(proxy) = &mut self.proxy {
            if self.assist
                && (self.phase == 1 && contact::in_contact()
                    || proxy.pending()
                    || points.is_empty())
            {
                proxy.report(
                    &points,
                    pressed,
                    lift,
                    now,
                    self.scale,
                    self.s[4] & 4 != 0,
                    stats,
                );
            } else {
                proxy.cancel();
            }
            return;
        }
        self.suppressed |= hidden;
        if !pressed || lift || points.is_empty() {
            self.press.release();
        } else if points.len() != 1 {
            self.press.interrupt();
        }
        let Some(pos) = position().filter(|p| self.main.contains(p.0, p.1)) else {
            self.press.interrupt();
            self.gesture = Track::default();
            return;
        };
        if self.panel != 0
            && (input::hit(pos) != self.panel || !client(self.panel).contains(pos.0, pos.1))
        {
            self.gesture = Track::default();
            self.panel_pending = None;
            return;
        }
        let carry = self.phase == 2
            && self.carrying(now)
            && (!pressed || self.press.active() || press::left())
            && !lift
            && matches!(points.as_slice(), [p] if self.gesture.previous.is_some_and(|last| last.id == p.id));
        if self.phase == 2 && !carry {
            self.release_contact();
        }
        if (self.phase != 1 && !carry) || !self.assist {
            if !hidden && !buttons() && !pressed && points.len() == 1 {
                self.baseline.feed(points[0], pos, now)
            } else {
                self.baseline.previous = None
            }
            return;
        }
        let stats = &mut self.samples[self.phase];
        let t = &mut self.gesture;
        let dt = now - t.last;
        t.last = now;
        if t.since != 0 && dt > 120 {
            t.blocked = true
        }
        if t.since == 0 && !points.is_empty() {
            t.since = now;
            t.recipient = recipient(pos);
            t.native = now < self.ready || now < self.native_until;
        }
        let mut action = None;
        match points.as_slice() {
            [] => {
                if lift && !pressed && !t.blocked && t.pair.is_none() && t.origin.is_some() {
                    let age = now - t.since;
                    if t.button && (12..=1200).contains(&age)
                        || !t.button && self.s[4] & 4 != 0 && (18..=280).contains(&age)
                    {
                        action = Some(0)
                    }
                }
            }
            [p] => {
                t.saw_suppression |= hidden;
                if t.pair.is_some() {
                    t.blocked = true
                }
                let origin = t.origin.get_or_insert(*p);
                if origin.id != p.id || (p.x - origin.x).abs() > 2.4 || (p.y - origin.y).abs() > 2.4
                {
                    t.blocked = true
                }
                if pressed {
                    if !t.button {
                        t.stationary = None;
                        t.assist = false;
                    }
                    t.button = true;
                    t.blocked |= p.zone;
                    self.press.track(
                        *p,
                        pos,
                        now,
                        self.panel == 0
                            && self.phase == 1
                            && contact::in_contact()
                            && t.pair.is_none()
                            && now >= self.native_until,
                    );
                }
                if !pressed && t.button && !t.blocked && (12..=1200).contains(&(now - t.since)) {
                    action = Some(0);
                    t.blocked = true
                }
                if let Some(old) = t.previous.replace(*p) {
                    let (dx, dy) = (p.x - old.x, p.y - old.y);
                    if old.id != p.id
                        || dt > if t.assist { 125 } else { 75 }
                        || dx.hypot(dy) > 12.
                        || other_button_held()
                        || now < self.native_until
                    {
                        t.stationary = None;
                        t.velocity = None;
                        t.assist = false;
                        self.frac = (0., 0.)
                    } else if dx.hypot(dy) >= 0.02 {
                        // Count uninterrupted movement, excluding reports where
                        // a finger simply rests on the pad before moving again.
                        let still = t.stationary.get_or_insert((pos, now, 0., now));
                        if pos != still.0
                            || now - still.3 > 45
                            || pos.0 <= self.main.x
                            || pos.1 <= self.main.y
                            || pos.0 >= self.main.x + self.main.w - 1
                            || pos.1 >= self.main.y + self.main.h - 1
                        {
                            *still = (pos, now, 0., now);
                        } else {
                            still.2 += dx.hypot(dy);
                            still.3 = now;
                            if self.phase == 1 && now - still.1 >= 100 && still.2 >= 1.5 {
                                self.stalled
                                    .fetch_max((now - still.1) as usize, Ordering::Relaxed);
                            }
                        }
                        // The cursor can already be visible when the user puts a
                        // finger down again. Only re-arm during our own injected
                        // contact, after verifying uninterrupted one-finger travel
                        // with no native motion. Never replay the missed distance.
                        let resume = self.phase == 1
                            && contact::in_contact()
                            && t.pair.is_none()
                            && t.origin.is_some_and(|start| start.id == p.id)
                            && now - still.1 >= if t.saw_suppression { 20 } else { 32 }
                            && still.2 >= 0.55;
                        // For a drag, seeing a hidden cursor alone does not
                        // prove movement is missing. Check actual displacement.
                        let dragging = pressed || press::left();
                        if (!hidden || dragging) && !t.assist && !resume {
                            return;
                        }
                        if pressed {
                            let owned = self.press.owned();
                            if !self.press.begin_drag(*p, pos, now) {
                                return;
                            }
                            if !owned && self.press.owned() {
                                stats.posted += 1;
                            }
                        }
                        if dragging {
                            t.blocked = true;
                        }
                        t.assist = true;
                        let scale = self.scale.factor(t, dx.hypot(dy));
                        let (x, y) = (dx * scale + self.frac.0, dy * scale + self.frac.1);
                        self.frac = (x - x.round(), y - y.round());
                        let coord = |p: i32, delta: f64, extent: i32| {
                            (((p + delta.round().clamp(-128., 128.) as i32).clamp(0, extent - 1)
                                as i64
                                * 65536
                                + 32768)
                                / extent as i64) as i32
                        };
                        let mut msg = INPUT::default();
                        msg.r#type = INPUT_MOUSE;
                        msg.Anonymous.mi = MOUSEINPUT {
                            dx: coord(pos.0, x, self.main.w),
                            dy: coord(pos.1, y, self.main.h),
                            dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
                            dwExtraInfo: TAG,
                            ..Default::default()
                        };
                        if x.round() != 0. || y.round() != 0. {
                            if SendInput(1, &msg, size_of::<INPUT>() as _) == 1 {
                                stats.assisted += 1
                            } else {
                                stats.failed += 1;
                                self.press.interrupt();
                                t.assist = false
                            }
                        }
                    }
                }
            }
            [p, q] => {
                t.previous = None;
                t.assist = false;
                if pressed || t.button || self.s[4] & 128 == 0 {
                    t.blocked = true
                }
                if let Some((a, b)) = t.pair {
                    let (x, y, u, v) = (p.x - a.x, p.y - a.y, q.x - b.x, q.y - b.y);
                    let dx = (x + u) / 2.;
                    let dy = (y + v) / 2.;
                    if p.id != a.id
                        || q.id != b.id
                        || (x - u).abs() > 2.5
                        || (y - v).abs() > 2.5
                        || dx.abs() > 12.
                        || dy.abs() > 12.
                    {
                        t.blocked = true
                    }
                    if t.pan || dy.abs() >= 2.3 && y * v > 0. && dy.abs() >= dx.abs() * 1.15 {
                        t.pan = true;
                        t.pair = Some((*p, *q));
                        if y * v >= 0. && dx.abs() <= dy.abs() {
                            if dy * t.travel < 0. && dy.abs() > 0.25 {
                                t.travel = 0.
                            }
                            t.travel += dy;
                            let steps = (t.travel / 2.3) as i32;
                            if steps != 0 {
                                t.travel -= steps as f64 * 2.3;
                                action = Some(
                                    steps.clamp(-3, 3)
                                        * if self.s[4] & 512 != 0 { -120 } else { 120 },
                                )
                            }
                        }
                    }
                } else {
                    t.pair = Some((*p, *q))
                }
            }
            _ => {}
        }
        if let Some(delta) = action {
            stats.recognized += 1;
            if self.panel != 0 && !t.native && self.suppressed {
                let step = if delta != 0 {
                    4
                } else if t.button {
                    3
                } else {
                    2
                };
                if step == gesture_panel::step() && self.panel_pending.is_none() {
                    self.panel_pending = Some((now, step))
                }
            }
        }
        if let (Some(delta), Some(to)) = (action, t.recipient) {
            if !t.native && self.suppressed && self.pending.len() < 12 && (delta == 0 || !t.blocked)
            {
                self.pending.push_back((now, to, pos, delta))
            }
        }
        if points.is_empty() {
            *t = Track::default();
            self.frac = (0., 0.)
        }
    }
    unsafe fn flush(&mut self, now: u64) {
        self.press.expire(now);
        #[cfg(feature = "pad-lab")]
        if let Some(proxy) = &mut self.proxy {
            proxy.flush(now, &mut self.samples[self.phase]);
            return;
        }
        if self.panel != 0 {
            if let Some((since, step)) = self.panel_pending
                && now - since >= 95
            {
                self.panel_pending = None;
                if now - since <= 220
                    && self.suppressed
                    && !buttons()
                    && position().is_some_and(|p| {
                        input::hit(p) == self.panel && client(self.panel).contains(p.0, p.1)
                    })
                    && gesture_panel::offer(self.panel, step)
                {
                    self.samples[1].posted += 1;
                }
            }
            return;
        }
        while let Some(&(time, to, p, delta)) = self.pending.front() {
            if now - time < if delta == 0 { 96 } else { 48 } {
                break;
            }
            self.pending.pop_front();
            if now - time > 220 || !self.suppressed || buttons() {
                continue;
            }
            let Some(here) = position() else { continue };
            if (p.0 - here.0).abs() > 5 || (p.1 - here.1).abs() > 5 || recipient(here) != Some(to) {
                continue;
            }
            let w = to.window as HWND;
            if delta != 0 {
                if PostMessageW(
                    w,
                    WM_MOUSEWHEEL,
                    (delta as u16 as usize) << 16,
                    input::packed(here),
                ) != 0
                {
                    self.samples[1].posted += 1
                }
            } else if GetSystemMetrics(SM_SWAPBUTTON) == 0 {
                let l = input::local(to.window, here);
                if PostMessageW(w, WM_LBUTTONDOWN, 1, l) != 0 && pid(to.window) == to.pid {
                    if PostMessageW(w, WM_LBUTTONUP, 0, l) != 0 {
                        self.samples[1].posted += 1
                    }
                }
            }
        }
    }

    unsafe fn raw(&mut self, l: isize, now: u64) {
        let mut buffer = [0u64; 512];
        let mut size = 4096;
        let n = GetRawInputData(l as _, RID_INPUT, buffer.as_mut_ptr().cast(), &mut size, 24);
        if !(32..=4096).contains(&n) {
            return;
        }
        let data = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), n as usize);
        let u = |i: usize| u32::from_ne_bytes(data[i..i + 4].try_into().unwrap());
        if u(0) == 2 && buffer[1] as HANDLE == self.device.handle {
            let (len, count) = (u(24) as usize, u(28) as usize);
            if len > 0 && len * count <= data.len() - 32 {
                for chunk in data[32..].chunks_exact_mut(len).take(count) {
                    self.report(chunk, now)
                }
            }
        } else if u(0) == 0
            && n >= 48
            && u(44) != TAG as u32
            && (u(28) & 65535 != 0 || u(36) != 0 || u(40) != 0)
        {
            let sample = &mut self.samples[self.phase];
            if u(28) & 3 != 0 {
                self.press.native_button();
            } else if buffer[1] != 0 || u(28) & 65535 != 0 {
                self.press.interrupt();
            }
            #[cfg(feature = "pad-lab")]
            if let Some(proxy) = &mut self.proxy {
                proxy.native(now, buffer[1] != 0);
            }
            sample.native += (u(36) != 0 || u(40) != 0) as u32;
            sample.wheels += (u(28) & 0xc00 != 0) as u32;
            if buffer[1] != 0 {
                self.baseline.external = true;
                self.gesture.saw_suppression = false;
                sample.external += 1;
            }
            self.panel_pending = None;
            self.pending.clear();
            self.gesture.native = true;
            self.gesture.velocity = None;
            self.gesture.stationary = None;
            self.suppressed = false;
            self.gesture.assist = false;
            self.native_until = now + if buffer[1] != 0 { 250 } else { 9 };
            self.frac = (0., 0.)
        }
    }
}

pub struct Assist {
    #[cfg(feature = "pad-lab")]
    lab_pid: u32,
    stalled: Arc<AtomicUsize>,
    phase: Arc<AtomicUsize>,
    worker: Option<thread::JoinHandle<V>>,
    snapshot: std::sync::mpsc::Receiver<V>,
    panel: bool,
    measure: bool,
    settings: [u32; 11],
    main: Rect,
}
thread_local! {
    static BETWEEN_STROKES: std::cell::RefCell<Option<Assist>> = const { std::cell::RefCell::new(None) };
}
pub fn stop() {
    BETWEEN_STROKES.with(|slot| drop(slot.take()));
}
// Only the finger already moving on the primary display may outlive the
// session. Keep window restoration and the stop reply independent of lift.
const RETURNING: usize = 5;
pub fn end_session() {
    BETWEEN_STROKES.with(|slot| {
        if let Some(reader) = slot.borrow().as_ref() {
            let _ =
                reader
                    .phase
                    .compare_exchange(2, RETURNING, Ordering::AcqRel, Ordering::Acquire);
        }
    });
}
pub fn wait_for_release() {
    if let Some(reader) = BETWEEN_STROKES.with(|slot| slot.take()) {
        while reader.phase.load(Ordering::Acquire) == RETURNING
            && reader.worker.as_ref().is_some_and(|w| !w.is_finished())
            && !ipc::busy()
        {
            sleep(15);
        }
    }
}
impl Drop for Assist {
    fn drop(&mut self) {
        self.phase.store(4, Ordering::Release);
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }
}
impl Assist {
    pub fn prepare(q: &V, contact: bool, check: &impl Fn() -> R<()>) -> R<Option<Self>> {
        let panel = flag(q, "gesture-panel");
        #[cfg(feature = "pad-lab")]
        let lab_pid = num(q, "pad-test-pid") as u32;
        let measure = flag(q, "motion-stats");
        let s = settings();
        let assist = contact && assist_enabled(&s, flag(q, "pad-assist"));
        if panel && (!measure || !assist || env::var_os("LITE_CONTROL_SESSION").is_some()) {
            return Err(err("unsupported_panel"));
        }
        if !measure && !assist {
            return Ok(None);
        }
        let main = display::screens()
            .into_iter()
            .find(|s| s.primary)
            .ok_or_else(|| err("display_missing"))?
            .b;
        // RegisterRawInputDevices routes to a single HWND per process. Reuse
        // that reader between strokes, or join it before replacing its HWND.
        if let Some(previous) = BETWEEN_STROKES.with(|slot| slot.take()) {
            #[cfg(feature = "pad-lab")]
            let compatible = previous.lab_pid == lab_pid;
            #[cfg(not(feature = "pad-lab"))]
            let compatible = true;
            if !measure
                && compatible
                && previous.main == main
                && previous.settings == s
                && previous
                    .phase
                    .compare_exchange(2, 1, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                previous.stalled.store(0, Ordering::Release);
                return Ok(Some(previous));
            }
            drop(previous);
        }
        let phase = Arc::new(AtomicUsize::new(0));
        let control = phase.clone();
        let stalled = Arc::new(AtomicUsize::new(0));
        let signal = stalled.clone();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (report, snapshot) = std::sync::mpsc::sync_channel(1);
        let worker = thread::spawn(move || unsafe {
            let Some(device) = Device::find() else {
                return V::Null;
            };
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null(),
            );
            if w.is_null() {
                return V::Null;
            }
            let devices = |f, h| {
                [(13, 5), (1, 2)].map(|(page, usage)| RAWINPUTDEVICE {
                    usUsagePage: page,
                    usUsage: usage,
                    dwFlags: f,
                    hwndTarget: h,
                })
            };
            if RegisterRawInputDevices(
                devices(RIDEV_INPUTSINK, w).as_ptr(),
                2,
                size_of::<RAWINPUTDEVICE>() as _,
            ) == 0
            {
                DestroyWindow(w);
                return V::Null;
            }
            let ui = if panel {
                gesture_panel::open(main).unwrap_or(0)
            } else {
                0
            };
            let key = device.handle as H;
            let scale = CALIBRATED
                .lock()
                .unwrap()
                .filter(|x| x.0 == key && x.1 == s[6])
                .map(|x| x.2)
                .unwrap_or_else(|| Response {
                    gain: gain(),
                    ..Default::default()
                });
            let mut route = Router {
                press: press::Press::default(),
                #[cfg(feature = "pad-lab")]
                proxy: (lab_pid != 0).then(|| native::Proxy::new(lab_pid, main)),
                stalled: signal,
                device,
                s,
                main,
                scale,
                frac: (0., 0.),
                gesture: Track::default(),
                pending: Default::default(),
                native_until: 0,
                suppressed: false,
                ready: GetTickCount64() + 90,
                phase: 0,
                baseline: Baseline::default(),
                samples: Default::default(),
                panel: ui,
                panel_pending: None,
                assist,
            };
            let mut msg = MSG::default();
            let mut drain = None;
            let mut idle_since = None;
            let mut measuring = measure;
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
            let _ = tx.send(!panel || ui != 0);
            loop {
                let state = control.load(Ordering::Acquire);
                let now = GetTickCount64();
                if state == 4 {
                    break;
                }
                if state == RETURNING {
                    if route.press.active() {
                        break;
                    }
                    #[cfg(feature = "pad-lab")]
                    if route.proxy.is_some() {
                        break;
                    }
                    route.phase = 2;
                    route.pending.clear();
                    if !route.carrying(now) {
                        break;
                    }
                } else if state == 3 && !panel {
                    // Freeze the diagnostic counters without unregistering the
                    // input sink while Windows is still suppressing this finger.
                    if control
                        .compare_exchange(3, 2, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        break;
                    }
                    route.phase = 2;
                    measuring = false;
                    idle_since = Some(now);
                    let _ = report.try_send(route.summary());
                } else if state == 3 {
                    drain.get_or_insert(now + 112);
                } else if state != route.phase {
                    if state == 1 {
                        idle_since = None;
                        if !route.carrying(now) {
                            route.release_contact();
                        }
                        route.baseline.apply(key, s[6], &mut route.scale);
                        route.baseline = Baseline::default();
                        route.suppressed = false;
                        if ui != 0 {
                            gesture_panel::arm(ui)
                        }
                    } else if state == 2 {
                        idle_since = Some(now);
                    }
                    route.phase = state;
                }
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_INPUT {
                        if drain.is_none()
                            && (measuring
                                || route.phase != 2
                                || route.carrying(GetTickCount64())
                                || !route.pending.is_empty())
                        {
                            route.raw(msg.lParam, GetTickCount64())
                        } else if drain.is_some() {
                            route.phase = 2;
                            route.raw(msg.lParam, GetTickCount64())
                        }
                    }
                    DispatchMessageW(&msg);
                }
                if control.load(Ordering::Acquire) < 4 {
                    route.flush(GetTickCount64());
                }
                if !measuring
                    && route.phase == 2
                    && !route.carrying(GetTickCount64())
                    && route.pending.is_empty()
                    && idle_since.is_some_and(|t| now.saturating_sub(t) >= 550)
                    && control
                        .compare_exchange(2, 4, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    break;
                }
                if drain.is_some_and(|t| {
                    route.pending.is_empty() && route.panel_pending.is_none()
                        || GetTickCount64() >= t
                }) {
                    break;
                }
                MsgWaitForMultipleObjects(0, null(), 0, 7, QS_ALLINPUT);
            }
            RegisterRawInputDevices(
                devices(RIDEV_REMOVE, null_mut()).as_ptr(),
                2,
                size_of::<RAWINPUTDEVICE>() as _,
            );
            DestroyWindow(w);
            if ui != 0 {
                DestroyWindow(ui as HWND);
            }
            if route.phase == 2 {
                route.baseline.apply(key, s[6], &mut route.scale)
            }
            route.summary()
        });
        let monitor = Self {
            #[cfg(feature = "pad-lab")]
            lab_pid,
            stalled,
            phase,
            worker: Some(worker),
            snapshot,
            panel,
            measure,
            main,
            settings: s,
        };
        if !rx
            .recv_timeout(Duration::from_millis(1400))
            .unwrap_or(false)
        {
            if panel {
                return Err(err("unsupported_panel"));
            }
            return Ok(None);
        }
        if panel {
            let now = Instant::now();
            while gesture_panel::step() == 0 && now.elapsed().as_secs() < 80 {
                check()?;
                sleep(30)
            }
            if gesture_panel::step() != 1 {
                return Err(err("panel_closed"));
            }
        }
        // Only wait for a baseline on a cold drag if the user is moving.
        let calibrate = !measure
            && contact
            && text(q, "action") == "drag"
            && CALIBRATED.lock().unwrap().is_none();
        if measure || calibrate {
            let initial = position();
            let until = Instant::now()
                + Duration::from_millis(if panel {
                    2300
                } else if measure {
                    1100
                } else {
                    180
                });
            while Instant::now() < until {
                check()?;
                sleep(15);
                if calibrate
                    && position() == initial
                    && until.saturating_duration_since(Instant::now()).as_millis() < 150
                {
                    break;
                }
            }
        }
        monitor.phase.store(1, Ordering::Release);
        Ok(Some(monitor))
    }
    pub fn finish(mut self, check: &impl Fn() -> R<()>) -> R {
        self.phase.store(2, Ordering::Release);
        let mut data = V::Null;
        if self.measure {
            let until = Instant::now() + Duration::from_millis(750);
            while Instant::now() < until {
                check()?;
                sleep(20)
            }
            self.phase.store(3, Ordering::Release);
            if self.panel {
                return Ok(self.worker.take().unwrap().join().unwrap_or_default());
            }
            data = self
                .snapshot
                .recv_timeout(Duration::from_millis(350))
                .unwrap_or_default();
            if data["assist"] != true {
                return Ok(data);
            }
            self.measure = false;
        }
        BETWEEN_STROKES.with(|slot| slot.replace(Some(self)));
        Ok(data)
    }
    pub fn stall_ms(&self) -> usize {
        self.stalled.load(Ordering::Acquire)
    }
    pub fn guard(&self) -> R<()> {
        if self.panel && gesture_panel::step() < 0 {
            return Err(err("panel_closed"));
        }
        Ok(())
    }
}
