use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::{
    System::{LibraryLoader::GetModuleHandleW, Memory::*},
    UI::Input::*,
};
static BANNER: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static VIEW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static HOTKEY: AtomicBool = AtomicBool::new(false);
static STOP_HOVER: AtomicBool = AtomicBool::new(false);
pub fn refresh() {
    unsafe {
        for obj in [&BANNER, &VIEW] {
            let h = obj.load(Ordering::Acquire) as HWND;
            if !h.is_null() {
                InvalidateRect(h, null(), 0);
            }
        }
    }
}
/// Change the preview window's height by `delta`, keeping it on its screen. Returns the change made.
pub fn grow(delta: i32) -> i32 {
    let h = VIEW.load(Ordering::Acquire) as HWND;
    if h.is_null() {
        return 0;
    }
    unsafe {
        if IsZoomed(h) != 0 || IsIconic(h) != 0 {
            return 0;
        }
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(h, &mut r);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info);
        let area = info.rcWork;
        let old = r.bottom - r.top;
        let height = (old + delta).min(area.bottom - area.top);
        if height == old {
            return 0;
        }
        let top = r.top.min(area.bottom - height).max(area.top);
        SetWindowPos(h, null_mut(), r.left, top, r.right - r.left, height, SWP_NOZORDER | SWP_NOACTIVATE);
        height - old
    }
}
static WATCH: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "hermes")]
pub fn watch(s: Option<display::Screen>) {
    WATCH.store(true, Ordering::Release);
    start(s)
}
static LOCATE: Mutex<Option<(bool, Option<Instant>)>> = Mutex::new(None);
static LAST_MAIN: Mutex<Option<input::Pt>> = Mutex::new(None);
pub struct Locator;
impl Locator {
    pub fn begin(touch: bool) -> Self {
        let mut p = POINT::default();
        let here = unsafe { GetPhysicalCursorPos(&mut p) != 0 }
            && display::screens()
                .iter()
                .any(|s| s.primary && s.b.contains(p.x, p.y));
        *LAST_MAIN.lock().unwrap() = here.then_some((p.x, p.y));
        *LOCATE.lock().unwrap() = Some((touch, None));
        Self
    }
    pub fn finish_pen(&self, last: input::Pt) -> Option<&'static str> {
        unsafe {
            let origin = (*LAST_MAIN.lock().unwrap())?;
            let at = || {
                let mut p = POINT::default();
                (GetPhysicalCursorPos(&mut p) != 0).then_some((p.x, p.y))
            };
            // Windows turns a tap into a mouse click some time after the pen lifts, and
            // this process keeps reading the old position. Any third position means
            // the person has moved the mouse since.
            let started = Instant::now();
            loop {
                sleep(24);
                let now = at()?;
                // A very short stroke leaves the pointer at its start.
                let there = (now.0 - last.0).abs() <= 8 && (now.1 - last.1).abs() <= 8;
                if !there && now != origin {
                    return None;
                }
                let free = [1, 2, 4, 5, 6].iter().all(|k| GetAsyncKeyState(*k) >= 0);
                let waited = started.elapsed().as_millis();
                if free && (there || waited > 200) {
                    break;
                }
                if waited > 400 {
                    return None;
                }
            }
            if !display::screens().iter().any(|s| {
                s.primary && s.b.contains(origin.0, origin.1) && !s.b.contains(last.0, last.1)
            }) {
                return Some("left_in_place");
            }
            // The first call only refreshes a stale position.
            let back = SetPhysicalCursorPos(origin.0 + 1, origin.1) != 0
                && SetPhysicalCursorPos(origin.0, origin.1) != 0;
            Some(if back { "restored" } else { "left_in_place" })
        }
    }
}
impl Drop for Locator {
    fn drop(&mut self) {
        if let Some(v) = LOCATE.lock().unwrap().as_mut() {
            v.1 = Some(Instant::now())
        }
    }
}
static STOP: AtomicBool = AtomicBool::new(false);
static ALIVE: AtomicBool = AtomicBool::new(false);
static SOURCE: Mutex<Option<display::Screen>> = Mutex::new(None);
static POINT_STATE: Mutex<Option<(input::Pt, bool, bool, Instant)>> = Mutex::new(None);
static LAST_DOWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static CHANNEL: Mutex<usize> = Mutex::new(0);
pub fn stop() {
    STOP.store(true, Ordering::Release);
    ipc::note_stop();
}
// Pressing Esc twice stops the agent. Watching the keyboard without claiming the
// key leaves a single Esc to the user's own app, and our own Esc is not counted.
const TWICE: Duration = Duration::from_millis(600);
#[derive(Default)]
struct Escape {
    down: bool,
    last: Option<Instant>,
}
impl Escape {
    unsafe fn watch(h: HWND) -> bool {
        let device = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: h,
        };
        RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0
    }
    unsafe fn input(&mut self, l: isize) {
        let mut raw = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let n = GetRawInputData(
            l as _,
            RID_INPUT,
            (&mut raw as *mut RAWINPUT).cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if n == u32::MAX || n == 0 || raw.header.dwType != RIM_TYPEKEYBOARD {
            return;
        }
        let key = raw.data.keyboard;
        if key.ExtraInformation as usize == input::OURS {
            return;
        }
        if key.VKey != VK_ESCAPE {
            self.last = None;
            return;
        }
        let down = key.Flags & 1 == 0;
        if down && !self.down {
            if self.last.is_some_and(|t| t.elapsed() < TWICE) {
                stop();
            }
            self.last = Some(Instant::now());
        }
        self.down = down;
    }
}
pub fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}
pub fn hide() {
    ALIVE.store(false, Ordering::Release);
    clear()
}
pub fn clear() {
    *POINT_STATE.lock().unwrap() = None
}
pub fn mark(pt: input::Pt, held: bool, work: bool) {
    let mut pt_state = POINT_STATE.lock().unwrap();
    let prev = pt_state.is_some_and(|v| v.1);
    *pt_state = Some((pt, held, work, Instant::now()));
    if work {
        unsafe {
            if held && !prev {
                LAST_DOWN.store(GetTickCount64(), Ordering::Relaxed);
            }
            let base = *CHANNEL.lock().unwrap() as *mut u8;
            if !base.is_null() {
                let screen = SOURCE.lock().unwrap();
                if let Some(s) = screen.as_ref() {
                    let serial = &*base.cast::<std::sync::atomic::AtomicU32>();
                    serial.fetch_add(1, Ordering::SeqCst);
                    let now = GetTickCount64();
                    base.add(8).cast::<u64>().write_volatile(now);
                    if held && !prev {
                        base.add(16).cast::<u64>().write_volatile(now)
                    }
                    if held != prev {
                        base.add(24).cast::<u64>().write_volatile(now)
                    }
                    base.add(44).write_volatile((held && prev) as u8);
                    base.add(32).cast::<i32>().write_volatile(pt.0 - s.b.x);
                    base.add(36).cast::<i32>().write_volatile(pt.1 - s.b.y);
                    base.add(40)
                        .cast::<i32>()
                        .write_volatile(match (held, prev) {
                            (true, true) => 3,
                            (true, false) => 2,
                            (false, true) => 4,
                            _ => 1,
                        });
                    serial.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
    }
}
pub fn start(screen: Option<display::Screen>) {
    *SOURCE.lock().unwrap() = screen;
    if !ALIVE.swap(true, Ordering::AcqRel) {
        thread::spawn(|| unsafe { run() });
    }
}

pub unsafe fn arrow(dc: HDC, x: i32, y: i32, held: bool) {
    let b = CreateSolidBrush(if held { 0x00337bfa } else { 0x008c9900 });
    let old = SelectObject(dc, b);
    let stroke = CreatePen(PS_SOLID, 2, 0xffffff);
    let pen = SelectObject(dc, stroke);
    let points = [
        (0, 0),
        (2, 22),
        (7, 16),
        (12, 26),
        (16, 24),
        (12, 14),
        (21, 14),
    ]
    .map(|(dx, dy)| POINT {
        x: x + dx,
        y: y + dy,
    });
    Polygon(dc, points.as_ptr(), points.len() as _);
    SelectObject(dc, old);
    SelectObject(dc, pen);
    DeleteObject(b);
    DeleteObject(stroke);
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: usize, l: isize) -> isize {
    let kind = GetWindowLongPtrW(h, GWLP_USERDATA);
    match m {
        WM_LBUTTONUP if kind == 2 => {
            let x = l as i16 as i32;
            let right = client(h as H).w - x;
            if right
                < chrome::ui(if HOTKEY.load(Ordering::Relaxed) {
                    89
                } else {
                    50
                })
            {
                stop()
            } else {
                chrome::toggle_pause()
            }
            return 0;
        }
        WM_MOUSEMOVE if kind == 2 => {
            let right = client(h as H).w - l as i16 as i32;
            let hot = right
                < chrome::ui(if HOTKEY.load(Ordering::Relaxed) {
                    89
                } else {
                    50
                });
            if STOP_HOVER.swap(hot, Ordering::Relaxed) == hot {
                return 0;
            }
            let mut e = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut e);
            InvalidateRect(h, null(), 0);
            return 0;
        }
        0x2a3 if kind == 2 => {
            STOP_HOVER.store(false, Ordering::Relaxed);
            InvalidateRect(h, null(), 0);
            return 0;
        }
        WM_SETCURSOR if kind == 2 => {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            return 1;
        }
        WM_CLOSE if kind == 2 => {
            stop();
            return 0;
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as _,
        _ if kind == 3 && m != WM_PAINT => {
            return chrome::message(h, m, w, l, WATCH.load(Ordering::Relaxed))
                .unwrap_or_else(|| DefWindowProcW(h, m, w, l));
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let r = client(h as H);
            if kind != 3 && kind != 2 {
                let bg = CreateSolidBrush(match kind {
                    1 | 5 => 0xff00ff,
                    4 => 0xddaa35,
                    _ => 0x322516,
                });
                FillRect(
                    dc,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: r.w,
                        bottom: r.h,
                    },
                    bg,
                );
                DeleteObject(bg);
            }

            if kind == 5 {
                let cursor = LoadCursorW(null_mut(), IDC_ARROW);
                if cursor.is_null()
                    || DrawIconEx(dc, 0, 0, cursor, r.w, r.h, 0, null_mut(), DI_NORMAL) == 0
                {
                    arrow(dc, 1, 1, false)
                }
            }
            if kind == 1 {
                let held = POINT_STATE.lock().unwrap().is_some_and(|v| v.1);
                motion::draw(dc, (r.x + 42, r.y + 42), (42, 42), held)
            }
            if kind == 2 {
                glass::paint(dc, h, r, HOTKEY.load(Ordering::Relaxed));
            }
            if kind == 3 {
                let marker = POINT_STATE
                    .lock()
                    .unwrap()
                    .as_ref()
                    .filter(|v| v.2 && v.3.elapsed().as_millis() < 1200)
                    .map(|v| (v.0, v.1, LAST_DOWN.load(Ordering::Relaxed)));
                chrome::paint(dc, h, SOURCE.lock().unwrap().clone(), marker, ps.rcPaint)
            }
            EndPaint(h, &ps);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}
pub unsafe fn windows_language() -> bool {
    GetUserDefaultUILanguage() & 1023 == 4
}
unsafe fn run() {
    let _listener = focus::Listener::start();
    let scoped = cfg!(feature = "hermes") && env::var_os("LITE_CONTROL_SESSION").is_some();
    let mut map = ipc::Handle(null_mut());
    if let Ok(session) = env::var("LITE_CONTROL_SESSION") {
        map.0 = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            null(),
            PAGE_READWRITE,
            0,
            128,
            wide(&format!(r"Local\LitePointer-v1-{session}")).as_ptr(),
        );
        if !map.0.is_null() {
            *CHANNEL.lock().unwrap() =
                MapViewOfFile(map.0, FILE_MAP_ALL_ACCESS, 0, 0, 128).Value as usize;
        }
    }
    let Some(screen) = display::screens().into_iter().find(|s| s.primary) else {
        return;
    };
    let inst = GetModuleHandleW(null());
    let name = wide("LiteCUA.Native.Hud");
    let mut cls = WNDCLASSW::default();
    cls.lpfnWndProc = Some(proc);
    cls.hInstance = inst;
    cls.lpszClassName = name.as_ptr();
    cls.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    RegisterClassW(&cls);
    let create = |kind: isize, x, y, w, h| {
        let ex = WS_EX_TOPMOST
            | WS_EX_NOACTIVATE
            | if kind == 3 {
                WS_EX_APPWINDOW
            } else {
                WS_EX_TOOLWINDOW
                    | if kind == 2 {
                        WS_EX_LAYERED
                    } else {
                        WS_EX_LAYERED | WS_EX_TRANSPARENT
                    }
            };
        let hwnd = CreateWindowExW(
            ex,
            name.as_ptr(),
            wide("LiteCUA").as_ptr(),
            WS_POPUP
                | if kind == 3 {
                    WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU
                } else {
                    0
                },
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, kind);
        if kind == 1 || kind == 5 {
            SetLayeredWindowAttributes(hwnd, 0xff00ff, 255, LWA_COLORKEY | LWA_ALPHA);
        }
        hwnd
    };
    let a = screen.area;
    let b = screen.b;
    let marker = create(1, 0, 0, 88, 88);
    let locator = create(
        5,
        0,
        0,
        GetSystemMetrics(SM_CXCURSOR),
        GetSystemMetrics(SM_CYCURSOR),
    );
    let mut locating = false;
    if !scoped && !cfg!(feature = "hermes") {
        HOTKEY.store(
            Escape::watch(marker),
            Ordering::Release,
        );
        let registered = HOTKEY.load(Ordering::Relaxed);
        let width = chrome::ui(
            if windows_language() { 244 } else { 270 } - if registered { 0 } else { 39 },
        );
        let tag = create(
            2,
            a.x + (a.w - width) / 2,
            a.y + chrome::ui(52),
            width,
            chrome::ui(32),
        );
        BANNER.store(tag as H, Ordering::Release);
        glass::install(tag, registered);
        let d = chrome::ui(19).min(b.h / 3).min(b.w / 3);
        for (x, y, w, h) in [
            (b.x, b.y, b.w, d),
            (b.x, b.y + b.h - d, b.w, d),
            (b.x, b.y + d, d, b.h - 2 * d),
            (b.x + b.w - d, b.y + d, d, b.h - 2 * d),
        ] {
            glow::edge(create(4, x, y, w, h), Rect { x, y, w, h }, b, d);
        }
    }
    let mut escape = Escape::default();
    let mut view: HWND = null_mut();
    let mut last = Instant::now();
    let mut shown = false;
    let mut visible = false;
    let mut interval = 100;
    let mut idle_at = Instant::now();
    while ALIVE.load(Ordering::Acquire) && !stopped() {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_INPUT {
                escape.input(msg.lParam)
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        focus::tick();
        let work = SOURCE.lock().unwrap().is_some();
        if !work && !view.is_null() && WATCH.load(Ordering::Acquire) {
            VIEW.store(0, Ordering::Release);
            DestroyWindow(view);
            view = null_mut();
        }
        if work
            && view.is_null()
            && ((!scoped && !cfg!(feature = "hermes")) || WATCH.load(Ordering::Acquire))
        {
            let r = chrome::initial(a);
            view = create(3, r.x, r.y, r.w, r.h);
            let corner = 2u32;
            windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                view,
                33,
                (&corner as *const u32).cast(),
                4,
            );
            VIEW.store(view as H, Ordering::Release);
            chrome::fit(true);
            ShowWindow(view, SW_SHOWNOACTIVATE);
            refresh();
        }
        if !view.is_null() {
            chrome::fit(false);
        }
        let current = !view.is_null() && IsWindowVisible(view) != 0 && IsIconic(view) == 0;
        if visible != current {
            visible = current;
            refresh()
        }
        let mut moving = false;
        if current {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            ScreenToClient(view, &mut pt);
            let over_header =
                pt.y >= 0 && pt.y < chrome::ui(28) && pt.x >= 0 && pt.x < client(view as H).w;
            if over_header {
                idle_at = Instant::now()
            }
            let age = POINT_STATE
                .lock()
                .unwrap()
                .as_ref()
                .filter(|v| v.2)
                .map(|v| v.3.elapsed().as_millis())
                .unwrap_or(u128::MAX);
            moving = age < 320;
            let period = if moving && motion::sliding() {
                16
            } else if moving {
                32
            } else if age < 1250 || idle_at.elapsed().as_millis() < 430 {
                85
            } else {
                600
            };
            if last.elapsed().as_millis() >= period || period < interval {
                InvalidateRect(view, null(), 0);
                last = Instant::now();
                interval = period;
            }
        }
        if WATCH.load(Ordering::Relaxed) {
            let base = *CHANNEL.lock().unwrap() as *mut u8;
            if !base.is_null() {
                let serial = &*base.cast::<std::sync::atomic::AtomicU32>();
                let i = serial.load(Ordering::Acquire);
                let time = base.add(8).cast::<u64>().read_volatile();
                let press = base.add(16).cast::<u64>().read_volatile();
                let x = base.add(32).cast::<i32>().read_volatile();
                let y = base.add(36).cast::<i32>().read_volatile();
                let phase = base.add(40).cast::<i32>().read_volatile();
                let age = GetTickCount64().saturating_sub(time);
                if i & 1 == 0 && age < 1200 && phase > 0 && serial.load(Ordering::SeqCst) == i {
                    if let Some(s) = SOURCE.lock().unwrap().clone() {
                        LAST_DOWN.store(press, Ordering::Relaxed);
                        *POINT_STATE.lock().unwrap() = Some((
                            (s.b.x + x, s.b.y + y),
                            matches!(phase, 2 | 3),
                            true,
                            Instant::now() - Duration::from_millis(age),
                        ))
                    }
                }
            }
        }
        let state = *POINT_STATE.lock().unwrap();
        if let Some(((x, y), _, false, t)) = state.filter(|v| v.3.elapsed().as_millis() < 1200) {
            let alpha = ((1200 - t.elapsed().as_millis().min(1200)) * 255 / 300).min(255);
            SetLayeredWindowAttributes(marker, 0xff00ff, alpha as _, LWA_COLORKEY | LWA_ALPHA);
            SetWindowPos(
                marker,
                HWND_TOPMOST,
                x - 42,
                y - 42,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOSIZE,
            );
            InvalidateRect(marker, null(), 0);
            UpdateWindow(marker);
            shown = true;
        } else if shown {
            ShowWindow(marker, SW_HIDE);
            shown = false
        }
        let locate = *LOCATE.lock().unwrap();
        let mut c = CURSORINFO::default();
        c.cbSize = size_of_val(&c) as _;
        let mut active = false;
        if let Some((_, end)) = locate {
            if GetCursorInfo(&mut c) != 0 && b.contains(c.ptScreenPos.x, c.ptScreenPos.y) {
                let x = c.ptScreenPos.x;
                let y = c.ptScreenPos.y;
                if end.is_none() {
                    *LAST_MAIN.lock().unwrap() = Some((x, y));
                }
                active = c.flags & 2 != 0
                    || (end.is_none() && (c.flags & 1 == 0 || c.hCursor.is_null()));
                if active {
                    SetWindowPos(
                        locator,
                        HWND_TOPMOST,
                        x - 1,
                        y - 1,
                        0,
                        0,
                        SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOSIZE,
                    );
                    InvalidateRect(locator, null(), 0);
                }
            }
        }
        if !active && locating {
            ShowWindow(locator, SW_HIDE);
        }
        locating = active;
        sleep(if current && moving && motion::sliding() {
            8
        } else if locating || shown || moving {
            12
        } else {
            34
        })
    }
    let mut ch = CHANNEL.lock().unwrap();
    if *ch != 0 {
        UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: *ch as _ });
        *ch = 0
    }
}
