use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};

// Do not infer activation from the two endpoints of a gesture. An app can
// activate a dialog asynchronously, including one with no GW_OWNER.
static PROCESSES: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static SHIELD: Mutex<Option<Active>> = Mutex::new(None);
static RETURNED: AtomicUsize = AtomicUsize::new(0);
static ENTERED: AtomicUsize = AtomicUsize::new(0);
static LISTENING: AtomicBool = AtomicBool::new(false);
static USER: Mutex<User> = Mutex::new(User {
    screen: String::new(),
    window: 0,
    fell: None,
});
pub fn track(targets: &HashMap<H, Target>, work: Option<&display::Screen>) {
    USER.lock().unwrap().screen = work
        .filter(|_| targets.values().any(|t| t.moved))
        .map_or(String::new(), |w| w.name.clone());
    *PROCESSES.lock().unwrap() = targets.values().map(|t| t.pid).collect();
    if let Some(active) = SHIELD.lock().unwrap().as_mut() {
        active.targets = placed(targets);
    }
}
fn placed(targets: &HashMap<H, Target>) -> Vec<H> {
    targets.values().filter(|t| t.moved).map(|t| t.h).collect()
}
pub fn returned() -> usize {
    RETURNED.load(Ordering::Acquire)
}
pub fn count() -> usize {
    ENTERED.load(Ordering::Acquire)
}
pub fn sample(before: H) {
    if !LISTENING.load(Ordering::Acquire) && before != fg() {
        record(fg())
    }
}
fn record(window: H) {
    if window != 0 && PROCESSES.lock().is_ok_and(|ids| ids.contains(&pid(window))) {
        ENTERED.fetch_add(1, Ordering::Relaxed);
    }
}
unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    record(h as H);
    observe(h as H);
}

fn switcher(h: H) -> bool {
    matches!(
        class(h).as_str(),
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "XamlExplorerHostIslandWindow"
            | "MultitaskingViewFrame"
    )
}

// When the user closes or minimizes a window, Windows activates the next one
// in order, which may be on the work screen they cannot see. This can happen
// long after the agent's last action, so it does not depend on the shield.
struct User {
    screen: String,
    window: H,
    fell: Option<Instant>,
}
const FALL: Duration = Duration::from_millis(500);
impl User {
    fn follow(&mut self, h: H) {
        if h == 0 || self.screen.is_empty() || display::at(h) == self.screen {
            return;
        }
        self.fell = None;
        if !switcher(h) {
            self.window = h;
        }
    }
    // A window the user switched away from is still there. Only one that has
    // just gone means nobody chose the work window.
    fn fell(&mut self, h: H) -> bool {
        if h == 0 || self.window == 0 || self.screen.is_empty() || display::at(h) != self.screen {
            return false;
        }
        self.fell.get_or_insert_with(Instant::now).elapsed() < FALL
            && (!visible(self.window) || unsafe { IsIconic(self.window as HWND) } != 0)
    }
}
fn catch_fall() {
    let h = fg();
    let screen = {
        let mut user = USER.lock().unwrap();
        user.follow(h);
        if !user.fell(h) {
            return;
        }
        user.screen.clone()
    };
    step_aside(h, &screen);
}

// Posted input needs no foreground window, but some apps
// activate themselves after a click, sometimes once the reply has been sent.
// Windows has one foreground per login, so the user's next keystroke or paste
// would land in the agent's window. Return it to the window the user was in.
struct Active {
    screen: String,
    area: Rect,
    targets: Vec<H>,
    parted: Vec<H>,
    parted_until: Option<Instant>,
    pressed: Option<Instant>,
    home: H,
    until: Option<Instant>,
    left: u8,
    returning: bool,
    since: Option<Instant>,
}
const SETTLE: Duration = Duration::from_millis(25);
const LINGER: Duration = Duration::from_secs(5);
const PARTING: Duration = Duration::from_secs(3);
pub struct Shield;
impl Shield {
    pub fn raise(work: &display::Screen, targets: &HashMap<H, Target>) -> Self {
        let mut slot = SHIELD.lock().unwrap();
        let last = slot.take();
        let now = fg();
        let mut active = Active {
            screen: work.name.clone(),
            area: work.b,
            targets: placed(targets),
            parted: last.as_ref().map_or(vec![], |a| a.parted.clone()),
            parted_until: last.as_ref().and_then(|a| a.parted_until),
            pressed: None,
            home: last.map_or(0, |a| a.home),
            until: None,
            left: 4,
            returning: false,
            since: None,
        };
        if !active.owns(now) {
            active.notice(now);
        }
        *slot = Some(active);
        Self
    }
}
impl Drop for Shield {
    fn drop(&mut self) {
        if let Some(active) = SHIELD.lock().unwrap().as_mut() {
            active.until = Some(Instant::now() + LINGER);
        }
    }
}
impl Active {
    fn owns(&self, h: H) -> bool {
        self.targets.contains(&h) && display::at(h) == self.screen || self.left_behind(h)
    }
    fn left_behind(&self, h: H) -> bool {
        self.parted.contains(&h) && self.parted_until.is_some_and(|t| t > Instant::now())
    }
    // Any window outside the work screen belongs to the user, including another
    // window of the same app. The task switcher and taskbar mean they are
    // choosing a window, so the next activation is theirs.
    fn notice(&mut self, h: H) {
        if h == 0 || display::at(h) == self.screen {
            return;
        }
        self.home = if switcher(h) { 0 } else { h };
    }
    fn user_chose(&self, h: H) -> bool {
        // A returned window is back among the user's own, so a recent click
        // anywhere may have opened it.
        if self.left_behind(h)
            && self
                .pressed
                .is_some_and(|t| t.elapsed() < Duration::from_millis(700))
        {
            return true;
        }
        unsafe {
            let held = |k: u16| GetAsyncKeyState(k as i32) < 0;
            let Ok((x, y)) = input::cursor() else {
                return true;
            };
            self.area.contains(x, y)
                || held(VK_MENU)
                || held(VK_LWIN)
                || held(VK_RWIN)
                || held(VK_LBUTTON) && root(input::hit((x, y))) != self.home
        }
    }
}
// An app can also activate itself just after its window goes back to the
// user's screen. Keep watching those windows briefly.
pub fn part(work: &display::Screen, windows: Vec<H>) {
    if windows.is_empty() {
        return;
    }
    let mut slot = SHIELD.lock().unwrap();
    let now = fg();
    let until = Instant::now() + PARTING;
    let active = slot.get_or_insert_with(|| Active {
        screen: work.name.clone(),
        area: work.b,
        targets: vec![],
        parted: vec![],
        parted_until: None,
        pressed: None,
        home: if windows.contains(&now) { 0 } else { now },
        until: None,
        left: 4,
        returning: false,
        since: None,
    });
    active.parted.extend(windows);
    active.parted_until = Some(until);
    active.until = Some(active.until.map_or(until, |t| t.max(until)));
    active.left = 4;
}
// The HUD loop ends with the session, so the worker finishes the watch itself.
pub fn see_off() {
    while SHIELD
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|a| a.parted_until.is_some_and(|t| t > Instant::now()))
        && !ipc::busy()
    {
        tick();
        sleep(12);
    }
}
// Brief switches to the taskbar or task switcher fall between two ticks.
fn observe(h: H) {
    USER.lock().unwrap().follow(h);
    if let Some(active) = SHIELD.lock().unwrap().as_mut()
        && !active.owns(h)
    {
        active.notice(h);
    }
}
// Called by the HUD loop. An app may still be finishing its own activation, so
// let it settle before switching back, then check that the switch held.
pub fn tick() {
    catch_fall();
    let (window, home) = {
        let mut slot = SHIELD.lock().unwrap();
        let Some(active) = slot.as_mut() else {
            return;
        };
        if active.until.is_some_and(|t| t < Instant::now()) {
            *slot = None;
            return;
        }
        if unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } != 0 {
            active.pressed = Some(Instant::now());
        }
        let h = fg();
        // Menus and dialogs are not targets. Taking focus from them closes them.
        if !active.owns(h) {
            if active.returning && h == active.home {
                RETURNED.fetch_add(1, Ordering::Relaxed);
            }
            if h != 0 {
                active.returning = false;
                active.since = None;
            }
            active.notice(h);
            return;
        }
        if active.home == 0 {
            return;
        }
        if active.user_chose(h) {
            active.home = 0;
            return;
        }
        let since = *active.since.get_or_insert_with(Instant::now);
        if active.left == 0 || since.elapsed() < SETTLE {
            return;
        }
        active.since = Some(Instant::now());
        active.left -= 1;
        active.returning = true;
        (h, active.home)
    };
    unsafe {
        let w = home as HWND;
        if IsWindowVisible(w) == 0 || IsIconic(w) != 0 || IsHungAppWindow(w) != 0 {
            return;
        }
    }
    activate(home, window);
}
fn activate(next: H, current: H) {
    unsafe {
        // Windows refuses a background process while the user is active. A null
        // mouse event lifts that for one switch and leaves the pointer alone.
        if SetForegroundWindow(next as HWND) == 0 && fg() == current {
            let nudge = INPUT::default();
            SendInput(1, &nudge, size_of::<INPUT>() as i32);
            SetForegroundWindow(next as HWND);
        }
    }
}
// Some apps, browsers above all, activate themselves when an accessibility
// action reaches them. For an in-place window, give the focus back to where the
// user was, unless they acted meanwhile or the app opened something of its own.
pub fn give_back(h: H, home: H, stamp: Option<u32>, before: &[H]) -> Back {
    if home == 0 || pid(home) == pid(h) {
        return Back::No;
    }
    let started = Instant::now();
    while fg() == home {
        if started.elapsed() > Duration::from_millis(120) {
            return Back::No;
        }
        sleep(15);
    }
    let own = pid(h);
    let opened: Vec<H> = windows()
        .into_iter()
        .filter(|w| pid(*w) == own && !before.contains(w))
        .collect();
    let debt = Debt { own, home, stamp, opened };
    if !debt.opened.is_empty() {
        return Back::Later(debt);
    }
    if debt.pay() { Back::Yes } else { Back::No }
}
pub enum Back {
    Yes,
    No,
    Later(Debt),
}
/// Focus that a target took while opening a list or dialog of its own. Taking
/// it back at once would close that list, so wait until it is gone.
pub struct Debt {
    own: u32,
    home: H,
    stamp: Option<u32>,
    opened: Vec<H>,
}
impl Debt {
    pub fn open(&self) -> bool {
        self.opened.iter().any(|w| pid(*w) == self.own && visible(*w))
    }
    /// The user acted, or left the target, so nothing is owed any more.
    pub fn void(&self) -> bool {
        self.stamp.is_none() || input::stamp() != self.stamp || pid(fg()) != self.own
    }
    pub fn pay(&self) -> bool {
        let home = self.home;
        if self.void()
            || !visible(home)
            || unsafe { IsIconic(home as HWND) != 0 || IsHungAppWindow(home as HWND) != 0 }
        {
            return false;
        }
        activate(home, fg());
        sleep(30);
        fg() == home
    }
}
// The user may have been in the window that just left for the work screen.
// Their typing must not follow it there, so activate the window below, as
// minimizing does.
pub fn step_aside(h: H, screen: &str) {
    unsafe {
        let now = fg();
        if now != h && GetAncestor(now as HWND, GA_ROOTOWNER) as H != h {
            return;
        }
        let next = windows()
            .into_iter()
            .find(|&w| {
                let style = GetWindowLongW(w as HWND, GWL_EXSTYLE) as u32;
                style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0
                    && GetWindow(w as HWND, GW_OWNER).is_null()
                    && IsWindowEnabled(w as HWND) != 0
                    && IsIconic(w as HWND) == 0
                    && IsHungAppWindow(w as HWND) == 0
                    && display::at(w) != screen
            })
            .unwrap_or_else(|| GetShellWindow() as H);
        if next != 0 {
            activate(next, now);
        }
    }
}
pub struct Listener(HWINEVENTHOOK);
impl Listener {
    pub fn start() -> Self {
        unsafe {
            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            LISTENING.store(!hook.is_null(), Ordering::Release);
            Self(hook)
        }
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                UnhookWinEvent(self.0);
            }
            LISTENING.store(false, Ordering::Release);
        }
    }
}
// Hold WS_EX_NOACTIVATE only while delivering a work-display action. A window
// can close or change styles while the target processes a pointer message.
#[derive(Default)]
pub struct Protection(Vec<(H, u32)>);
impl Protection {
    pub fn hold(&mut self, h: H) -> R<()> {
        unsafe {
            let p = pid(h);
            let w = h as HWND;
            if p == 0 {
                return Err(binding::unavailable(h, "closed"));
            }
            if IsHungAppWindow(w) != 0 {
                return Err(binding::unavailable(h, "hung"));
            }
            let style = GetWindowLongW(w, GWL_EXSTYLE);
            if style as u32 & WS_EX_NOACTIVATE == 0 {
                SetLastError(0);
                let old = SetWindowLongW(w, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as i32);
                if old == 0 && GetLastError() != 0 {
                    return Err(err("activation_guard_failed"));
                }
                if old as u32 & WS_EX_NOACTIVATE == 0 {
                    self.0.push((h, p))
                }
            }
            Ok(())
        }
    }
}
impl Drop for Protection {
    fn drop(&mut self) {
        unsafe {
            for &(w, p) in self.0.iter().rev() {
                if pid(w) == p {
                    let h = w as HWND;
                    SetWindowLongW(
                        h,
                        GWL_EXSTYLE,
                        GetWindowLongW(h, GWL_EXSTYLE) & !(WS_EX_NOACTIVATE as i32),
                    );
                }
            }
        }
    }
}
