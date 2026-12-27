use super::*;
use windows_sys::Win32::Graphics::Dwm::*;
pub type H = isize;
pub fn pid(h: H) -> u32 {
    unsafe {
        let mut p = 0;
        GetWindowThreadProcessId(h as HWND, &mut p);
        p
    }
}
pub fn fg() -> H {
    unsafe { GetForegroundWindow() as H }
}
pub fn root(h: H) -> H {
    unsafe { GetAncestor(h as HWND, GA_ROOT) as H }
}
pub fn title(h: H) -> String {
    unsafe {
        let mut buf = [0; 512];
        GetWindowTextW(h as HWND, buf.as_mut_ptr(), 512);
        string(&buf)
    }
}
pub fn class(h: H) -> String {
    unsafe {
        let mut buf = [0; 256];
        GetClassNameW(h as HWND, buf.as_mut_ptr(), 256);
        string(&buf)
    }
}
fn image(p: u32) -> String {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, p);
        if h.is_null() {
            return String::new();
        }
        let mut b = [0; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n);
        CloseHandle(h);
        if ok == 0 { String::new() } else { string(&b) }
    }
}
pub fn app(p: u32) -> String {
    let path = image(p);
    let name = path.rsplit('\\').next().unwrap_or_default();
    bare(name).into()
}
fn bare(name: &str) -> &str {
    match name.len().checked_sub(4).and_then(|i| name.split_at_checked(i)) {
        Some((stem, ext)) if ext.eq_ignore_ascii_case(".exe") => stem,
        _ => name,
    }
}
// The app content inside a UWP frame window, or the window itself.
pub fn content(h: H) -> H {
    if class(h) != "ApplicationFrameWindow" {
        return h;
    }
    let core = unsafe {
        FindWindowExW(
            h as HWND,
            null_mut(),
            wide("Windows.UI.Core.CoreWindow").as_ptr(),
            null(),
        ) as H
    };
    if core != 0 && hosted_content(h, core) { core } else { h }
}
// Every process that owns part of the window h.
pub fn family(h: H) -> Vec<u32> {
    let (frame, inner) = (pid(h), pid(content(h)));
    if inner == frame { vec![frame] } else { vec![frame, inner] }
}
// A UWP frame window belongs to the system frame host while its content
// window belongs to the app process. Accept only that content window.
fn hosted_content(h: H, w: H) -> bool {
    let host = {
        let mut s = [0; 1024];
        unsafe { GetSystemDirectoryW(s.as_mut_ptr(), 1024) };
        format!("{}\\ApplicationFrameHost.exe", string(&s))
    };
    if !image(pid(h)).eq_ignore_ascii_case(&host) {
        return false;
    }
    let mut c = w;
    while c != 0 && c != h {
        if class(c) == "Windows.UI.Core.CoreWindow" {
            return true;
        }
        c = unsafe { GetAncestor(c as HWND, GA_PARENT) as H };
    }
    false
}
// Whether input at w reaches the bound top-level window h, not a window
// another process embedded in it.
pub fn belongs(h: H, w: H) -> bool {
    w != 0 && root(w) == h && (pid(w) == pid(h) || hosted_content(h, w))
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Self {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        }
    }
}
impl Rect {
    pub fn valid(self) -> bool {
        self.w > 0 && self.h > 0 && self.w as i64 * self.h as i64 <= 40000000
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn json(self) -> V {
        json!({"x":self.x,"y":self.y,"width":self.w,"height":self.h})
    }
    pub fn offset(self, b: Self) -> Self {
        Self {
            x: self.x - b.x,
            y: self.y - b.y,
            ..self
        }
    }
    pub fn inside(self, b: Self) -> bool {
        b.contains(self.x, self.y) && b.contains(self.x + self.w - 1, self.y + self.h - 1)
    }
}
pub fn rect(h: H) -> Rect {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(h as HWND, &mut r);
        r.into()
    }
}
pub fn client(h: H) -> Rect {
    unsafe {
        let mut r = RECT::default();
        let mut p = POINT::default();
        if GetClientRect(h as HWND, &mut r) == 0 || ClientToScreen(h as HWND, &mut p) == 0 {
            return Rect::default();
        }
        Rect {
            x: p.x,
            y: p.y,
            w: r.right,
            h: r.bottom,
        }
    }
}
pub fn visible(h: H) -> bool {
    unsafe {
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(
            h as HWND,
            DWMWA_CLOAKED as _,
            (&mut cloaked as *mut u32).cast(),
            4,
        );
        IsWindowVisible(h as HWND) != 0
            && cloaked == 0
            && pid(h) != std::process::id()
            && rect(h).valid()
    }
}
#[cfg(feature = "hermes")]
pub fn all_owned(p: u32) -> Vec<H> {
    unsafe {
        unsafe extern "system" fn add(h: HWND, l: LPARAM) -> i32 {
            let (p, v) = &mut *(l as *mut (u32, Vec<H>));
            if pid(h as H) == *p {
                v.push(h as H)
            }
            1
        }
        let mut data = (p, Vec::new());
        EnumWindows(Some(add), &mut data as *mut _ as _);
        data.1
    }
}
pub fn windows() -> Vec<H> {
    unsafe {
        unsafe extern "system" fn add(h: HWND, l: LPARAM) -> i32 {
            let a = &mut *(l as *mut Vec<H>);
            let h = h as H;
            if !visible(h) {
                return 1;
            }
            let kind = class(h);
            // Some shells expose the Start button as an owned top-level
            // window. The taskbar must not keep an empty work display busy.
            let taskbar_button = kind == "Button" && {
                let owner = GetWindow(h as HWND, GW_OWNER) as H;
                owner != 0
                    && pid(owner) == pid(h)
                    && matches!(
                        class(owner).as_str(),
                        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                    )
            };
            if !taskbar_button
                && !matches!(
                    kind.as_str(),
                    "Progman"
                        | "WorkerW"
                        | "Shell_TrayWnd"
                        | "Shell_SecondaryTrayWnd"
                        | "tooltips_class32"
                )
            {
                a.push(h)
            }
            1
        }
        let mut a = vec![];
        EnumWindows(Some(add), &mut a as *mut _ as _);
        a
    }
}
pub fn info(h: H, titles: bool, managed: bool) -> V {
    unsafe {
        let p = pid(h);
        let mut j = json!({"window":h,"pid":p,"app":app(pid(content(h))),"foreground":fg()==h,"enabled":IsWindowEnabled(h as HWND)!=0,
 "owner_window":GetWindow(h as HWND,GW_OWNER) as H,"managed":managed,"minimized":IsIconic(h as HWND)!=0,"maximized":IsZoomed(h as HWND)!=0,
 "bounds":rect(h).json(),"client":client(h).json(),"display":display::at(h),"dpi":GetDpiForWindow(h as HWND)});
        if titles {
            j["title"] = json!(title(h))
        }
        j
    }
}
pub fn list(q: &V) -> V {
    let filter = bare(text(q, "app"));
    let rows: Vec<_> = windows()
        .into_iter()
        .filter(|&h| filter.is_empty() || family(h).iter().any(|&p| app(p).eq_ignore_ascii_case(filter)))
        .map(|h| info(h, flag(q, "titles"), false))
        .collect();
    json!({"ok":true,"windows":rows})
}
pub fn raise(h: H) {
    unsafe {
        SetWindowPos(
            h as HWND,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
        );
    }
}
pub fn present(h: H) {
    let b = client(h);
    present_at(h, (b.x + b.w / 2, b.y + b.h / 2));
    // Another window may cover only an edge.
    let mut above = h as HWND;
    for _ in 0..512 {
        above = unsafe { GetWindow(above, GW_HWNDPREV) };
        if above.is_null() {
            return;
        }
        let w = above as H;
        if !visible(w) || topmost(w) {
            continue;
        }
        let r = rect(w);
        let (left, right) = (r.x.max(b.x), (r.x + r.w).min(b.x + b.w));
        let (top, bottom) = (r.y.max(b.y), (r.y + r.h).min(b.y + b.h));
        if left < right && top < bottom && !present_at(h, ((left + right) / 2, (top + bottom) / 2)) {
            return;
        }
    }
}
fn topmost(h: H) -> bool {
    unsafe { GetWindowLongW(h as HWND, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}
// Raise h without activating it until it owns the pixel at p. Only another
// ordinary top-level window can be stacked below h: an owned window of h, a
// topmost window or a hole in h itself still leaves the point covered.
// The z-order change is asynchronous, so poll for slow applications.
pub fn present_at(h: H, p: input::Pt) -> bool {
    let owns = || root(input::hit(p)) == h;
    let blocked = || {
        let w = root(input::hit(p));
        w != 0
            && w != h
            && unsafe { GetAncestor(w as HWND, GA_ROOTOWNER) as H } != h
            && !topmost(w)
    };
    let settle = |limit: u64| {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(limit) {
            if owns() {
                return true;
            }
            sleep(25);
        }
        owns()
    };
    if owns() {
        return true;
    }
    if !blocked() {
        return false;
    }
    raise(h);
    if settle(600) {
        return true;
    }
    // HWND_TOP can succeed without changing the order behind the foreground window.
    if topmost(h) || !blocked() {
        return owns();
    }
    for z in [HWND_TOPMOST, HWND_NOTOPMOST] {
        unsafe {
            SetWindowPos(
                h as HWND,
                z,
                0,
                0,
                0,
                0,
                SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
            );
        }
    }
    settle(1500)
}
// Bring an in-place window forward without activating it.
pub fn show(h: H) {
    if unsafe { IsIconic(h as HWND) } != 0 {
        unsafe { ShowWindowAsync(h as HWND, SW_SHOWNOACTIVATE) };
        for _ in 0..20 {
            sleep(50);
            if unsafe { IsIconic(h as HWND) } == 0 && client(h).valid() {
                break;
            }
        }
        sleep(200);
    }
    present(h);
}
// Where a window came from, kept on the window itself. If the worker dies,
// the next one can still return the window. It disappears with the window.
fn origin_key(i: usize) -> Vec<u16> {
    wide(&format!("LiteCUA.Origin.{i}"))
}
fn origin_pack(a: i32, b: i32) -> isize {
    ((a as u32 as u64) << 32 | b as u32 as u64) as isize
}
// Windows translates positions for a window that does not follow the monitor's
// scale, and gets it wrong across monitors. Use the window's own coordinates.
fn as_window<T>(h: H, f: impl FnOnce() -> T) -> T {
    unsafe {
        let old = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(h as HWND));
        let v = f();
        if !old.is_null() {
            SetThreadDpiAwarenessContext(old);
        }
        v
    }
}
fn placement(h: H) -> Option<WINDOWPLACEMENT> {
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    (as_window(h, || unsafe { GetWindowPlacement(h as HWND, &mut p) }) != 0).then_some(p)
}
fn origin_save(h: H, r: Rect, p: &WINDOWPLACEMENT, own: Rect) {
    let n = p.rcNormalPosition;
    let values = [
        origin_pack(r.x, r.y),
        origin_pack(r.w, r.h),
        origin_pack(n.left, n.top),
        origin_pack(n.right, n.bottom),
        origin_pack(own.x, own.y),
        origin_pack(own.w, own.h),
        // Written last and never zero, so it also marks a complete record.
        1 << 40 | (p.flags as isize & 0xff) << 8 | (p.showCmd as isize & 0xff),
    ];
    for (i, v) in values.into_iter().enumerate() {
        unsafe { SetPropW(h as HWND, origin_key(i).as_ptr(), v as HANDLE) };
    }
}
fn origin_load(h: H) -> Option<(Rect, WINDOWPLACEMENT, Rect)> {
    let get = |i| unsafe { GetPropW(h as HWND, origin_key(i).as_ptr()) as isize };
    let state = get(6);
    if state >> 40 != 1 {
        return None;
    }
    let split = |v: isize| ((v as u64 >> 32) as i32, v as i32);
    let ((x, y), (w, height)) = (split(get(0)), split(get(1)));
    let ((left, top), (right, bottom)) = (split(get(2)), split(get(3)));
    let r = Rect { x, y, w, h: height };
    let ((x, y), (w, height)) = (split(get(4)), split(get(5)));
    let own = Rect { x, y, w, h: height };
    let p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        flags: (state >> 8 & 0xff) as u32,
        showCmd: (state & 0xff) as u32,
        rcNormalPosition: RECT { left, top, right, bottom },
        ..Default::default()
    };
    (r.valid() && own.valid()).then_some((r, p, own))
}
fn origin_clear(h: H) {
    for i in (0..7).rev() {
        unsafe { RemovePropW(h as HWND, origin_key(i).as_ptr()) };
    }
}
/// Return windows left on the work screen by a worker that died.
/// Call only while no other worker is running.
pub fn recover() -> usize {
    let mut count = 0;
    for h in windows() {
        if let Some((r, p, own)) = origin_load(h) {
            if unsafe { IsHungAppWindow(h as HWND) } == 0 {
                put_back(h, r, &p, own);
                origin_clear(h);
                count += 1;
            }
        }
    }
    count
}
fn put_back(h: H, r: Rect, placement: &WINDOWPLACEMENT, own: Rect) {
    unsafe {
        let w = h as HWND;
        let mut state = *placement;
        state.flags |= WPF_ASYNCWINDOWPLACEMENT;
        if state.showCmd != SW_SHOWNORMAL as u32 || IsIconic(w) != 0 || IsZoomed(w) != 0 {
            if matches!(state.showCmd, 2 | 6 | 7) {
                state.showCmd = SW_SHOWMINNOACTIVE as u32
            }
            // Arriving on a monitor with another scale rescales the restored size too.
            for _ in 0..3 {
                as_window(h, || SetWindowPlacement(w, &state));
                sleep(180);
                let normal = |p: &WINDOWPLACEMENT| Rect::from(p.rcNormalPosition);
                if self::placement(h).is_none_or(|p| normal(&p) == normal(&state)) {
                    break;
                }
            }
            return;
        }
        // Crossing monitors makes Windows rescale the window once it arrives, so
        // the first position may not hold. Repeat until it does.
        for attempt in 0..6 {
            if attempt == 3 {
                state.showCmd = SW_SHOWNOACTIVATE as u32;
                as_window(h, || SetWindowPlacement(w, &state));
                sleep(120);
                if rect(h) == r {
                    break;
                }
            }
            as_window(h, || {
                SetWindowPos(
                    w,
                    null_mut(),
                    own.x,
                    own.y,
                    own.w,
                    own.h,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
                )
            });
            sleep(85);
            if rect(h) == r {
                sleep(60);
                if rect(h) == r {
                    break;
                }
            }
        }
    }
}
struct Spot {
    h: H,
    pid: u32,
    placement: WINDOWPLACEMENT,
    r: Rect,
    own: Rect,
}
/// Windows remembers window positions for each set of monitors. Attaching or
/// removing the work screen can therefore move the user's windows back to where
/// they once were, or open minimized ones. Undo exactly those moves.
pub struct Scene {
    spots: Vec<Spot>,
    until: Instant,
}
impl Scene {
    pub fn take() -> Self {
        let me = std::process::id();
        let spots = windows()
            .into_iter()
            .filter(|&h| pid(h) != me)
            .filter_map(|h| {
                Some(Spot { h, pid: pid(h), placement: placement(h)?, r: rect(h), own: logical(h, true) })
            })
            .collect();
        Self { spots, until: Instant::now() + Duration::from_secs(3) }
    }
    pub fn over(&self) -> bool {
        Instant::now() > self.until
    }
    // `all` also undoes moves within the user's screen. Use it only right after
    // the monitors changed, before the user can have moved anything.
    pub fn tidy(&self, screen: Option<&display::Screen>, targets: &HashMap<H, Target>, all: bool) {
        if unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0 {
            return;
        }
        let started = Instant::now();
        for s in &self.spots {
            if pid(s.h) != s.pid || targets.contains_key(&s.h) || !visible(s.h) {
                continue;
            }
            let iconic = unsafe { IsIconic(s.h as HWND) } != 0;
            let hidden = matches!(s.placement.showCmd, 2 | 6 | 7);
            let opened = hidden && !iconic && fg() != s.h;
            let taken = !iconic
                && screen.is_some_and(|w| display::at(s.h) == w.name && !s.r.inside(w.b));
            let moved = all
                && hidden == iconic
                && placement(s.h).is_some_and(|p| {
                    rect(s.h) != s.r
                        || Rect::from(p.rcNormalPosition) != Rect::from(s.placement.rcNormalPosition)
                });
            if (opened || taken || moved) && unsafe { IsHungAppWindow(s.h as HWND) } == 0 {
                put_back(s.h, s.r, &s.placement, s.own);
            }
            if started.elapsed() > Duration::from_secs(2) {
                return;
            }
        }
    }
    // Where the user had a window before the monitors changed.
    pub fn origin(&self, t: &mut Target) {
        if let Some(s) = self.spots.iter().find(|s| s.h == t.h && s.pid == t.pid) {
            t.original = s.r;
            t.placement = s.placement;
            t.own = s.own;
        }
    }
}
pub struct Target {
    owner: ipc::Handle,
    pub tag: binding::Tag,
    pub h: H,
    pub pid: u32,
    pub original: Rect,
    pub placement: WINDOWPLACEMENT,
    own: Rect,
    pub moved: bool,
}
impl Target {
    pub fn new(h: H, p: u32) -> R<Self> {
        unsafe {
            if h == 0
                || p == 0
                || pid(h) != p
                || !visible(h)
                || root(h) != h
                || h == GetDesktopWindow() as H
                || matches!(
                    class(h).as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                )
            {
                return Err(err("invalid_target"));
            }
            let placement = placement(h).ok_or_else(|| err("invalid_target"))?;
            let owner = binding::owner(p)?;
            let tag = binding::Tag::bind(h)?;
            if pid(h) != p {
                return Err(err("target_changed"));
            }
            Ok(Self {
                owner,
                tag,
                h,
                pid: p,
                original: rect(h),
                placement,
                own: logical(h, true),
                moved: false,
            })
        }
    }
    pub fn live(&self) -> bool {
        !self.owner.done() && pid(self.h) == self.pid && self.tag.live()
    }
    pub fn place(&mut self, b: Rect, fit: bool) -> R<()> {
        unsafe {
            if !self.live() {
                return Err(err("target_changed"));
            }
            if !self.moved {
                origin_save(self.h, self.original, &self.placement, self.own);
            }
            self.moved = true;
            let h = self.h as HWND;
            if IsIconic(h) != 0 || IsZoomed(h) != 0 {
                ShowWindowAsync(h, SW_SHOWNOACTIVATE);
                sleep(160)
            }
            let mut r = rect(self.h);
            // Most apps resize themselves on a monitor with another scale, and some
            // keep their pixels. Let the app do so at its full size, then trim.
            if !fit && display::dpi(r) != display::dpi(b) {
                SetWindowPos(
                    h,
                    HWND_TOP,
                    b.x + 20,
                    b.y + 20,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
                );
                sleep(320);
                r = rect(self.h);
            }
            let (w, height) = if fit {
                (b.w, b.h)
            } else {
                (r.w.min(b.w - 40), r.h.min(b.h - 40))
            };
            let mut last = Rect::default();
            // Let the application process WM_DPICHANGED before fitting its backing store.
            let transition = fit && !r.inside(b) && w > 240 && height > 180;
            for attempt in 0..4 {
                let inset = if transition && attempt == 0 { 20 } else { 0 };
                if SetWindowPos(
                    h,
                    HWND_TOP,
                    b.x + (b.w - w) / 2 + inset,
                    b.y + (b.h - height) / 2 + inset,
                    w - 2 * inset,
                    height - 2 * inset,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
                ) == 0
                {
                    break;
                }
                sleep(if attempt == 0 { 320 } else { 200 });
                if !self.live() {
                    return Err(err("target_changed"));
                }
                if inset != 0 {
                    sleep(145);
                    continue;
                }
                let area = client(self.h);
                if area.valid()
                    && area.inside(b)
                    && (!fit
                        || rect(self.h).w == w && rect(self.h).h == height
                        || last == area && attempt > 1)
                {
                    sleep(120);
                    if self.live() && client(self.h) == area {
                        return Ok(());
                    }
                }
                last = area;
            }
            Err(err("move_failed"))
        }
    }
    pub fn restore(&mut self) {
        {
            if !self.moved || !self.live() {
                return;
            }
            put_back(self.h, self.original, &self.placement, self.own);
            self.settled();
        }
    }
    /// The window is on the user's screen again, for good.
    pub fn settled(&mut self) {
        self.moved = false;
        origin_clear(self.h);
    }
}
impl Drop for Target {
    fn drop(&mut self) {
        self.restore()
    }
}
#[derive(Clone)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u8>,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, dc: HDC, flags: u32) -> i32;
}
pub fn logical(h: H, full: bool) -> Rect {
    unsafe {
        let old = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(h as HWND));
        let area = if full { rect(h) } else { client(h) };
        if !old.is_null() {
            SetThreadDpiAwarenessContext(old);
        }
        area
    }
}
/// Signals a host draws over the person's screens (a glow, a banner). They stay visible to
/// screen recorders, and step out of the picture only while we take one for the agent.
/// A window opts in with this property and answers the message of the same name.
struct Overlays(Vec<HWND>, u32);
impl Overlays {
    fn part(area: Rect) -> Self {
        struct Search(Vec<HWND>, Rect, Vec<u16>);
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> i32 {
            let s = &mut *(l as *mut Search);
            let r = rect(h as H);
            let apart = r.x >= s.1.x + s.1.w
                || r.y >= s.1.y + s.1.h
                || r.x + r.w <= s.1.x
                || r.y + r.h <= s.1.y;
            if IsWindowVisible(h) != 0 && !apart && !GetPropW(h, s.2.as_ptr()).is_null() {
                s.0.push(h);
            }
            1
        }
        let mut s = Search(vec![], area, wide("LiteCUA.Overlay"));
        unsafe {
            EnumWindows(Some(each), &mut s as *mut _ as LPARAM);
            let message = if s.0.is_empty() { 0 } else { RegisterWindowMessageW(s.2.as_ptr()) };
            let hidden = Self(s.0, message);
            if hidden.tell(1) {
                // The compositor drops them from its next frame.
                for _ in 0..2 {
                    windows_sys::Win32::Graphics::Dwm::DwmFlush();
                }
            }
            hidden
        }
    }
    fn tell(&self, away: usize) -> bool {
        // A host too busy to answer costs one short wait; it is then simply in the picture.
        self.0.iter().take_while(|h| unsafe {
            SendMessageTimeoutW(**h, self.1, away, 0, SMTO_ABORTIFHUNG, 300, null_mut()) != 0
        }).count() > 0
    }
}
impl Drop for Overlays {
    fn drop(&mut self) {
        self.tell(0);
    }
}
impl Image {
    pub fn resize(self, size: Rect) -> R<Self> {
        if !size.valid() {
            return Err(err("invalid_frame"));
        }
        if self.w == size.w && self.h == size.h {
            return Ok(self);
        }
        let mut data = Vec::with_capacity((size.w * size.h * 4) as usize);
        for y in 0..size.h {
            let row = (y as usize * self.h as usize / size.h as usize) * self.w as usize;
            for x in 0..size.w {
                let offset = (row + x as usize * self.w as usize / size.w as usize) * 4;
                data.extend_from_slice(&self.data[offset..offset + 4]);
            }
        }
        Ok(Self {
            w: size.w,
            h: size.h,
            data,
        })
    }
    /// A smaller copy that averages the pixels it merges, so text stays legible.
    pub fn shrink(&self, w: i32, h: i32) -> Self {
        // Each output pixel covers a span of input pixels, weighted at both ends.
        let spans = |from: i32, to: i32| -> Vec<(usize, Vec<u32>)> {
            let step = from as f64 / to as f64;
            (0..to)
                .map(|i| {
                    let (a, b) = (i as f64 * step, ((i + 1) as f64 * step).min(from as f64));
                    let first = a as usize;
                    let last = (b.ceil() as usize).clamp(first + 1, from as usize);
                    let part = |p: usize| (b.min(p as f64 + 1.) - a.max(p as f64)).max(0.);
                    (
                        first,
                        (first..last)
                            .map(|p| (part(p) / step * 256.).round() as u32)
                            .collect(),
                    )
                })
                .collect()
        };
        let (columns, rows) = (spans(self.w, w), spans(self.h, h));
        let stride = self.w as usize * 4;
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        let mut sums = vec![[0u32; 3]; self.w as usize];
        for (top, weights) in &rows {
            sums.fill([0; 3]);
            for (y, weight) in weights.iter().enumerate() {
                let line = &self.data[(top + y) * stride..][..stride];
                for (sum, p) in sums.iter_mut().zip(line.chunks_exact(4)) {
                    for c in 0..3 {
                        sum[c] += p[c] as u32 * weight;
                    }
                }
            }
            for (left, weights) in &columns {
                let mut pixel = [0u32; 3];
                for (sum, weight) in sums[*left..].iter().zip(weights) {
                    for c in 0..3 {
                        pixel[c] += sum[c] * weight;
                    }
                }
                data.extend(pixel.map(|v| ((v + 32768) >> 16).min(255) as u8));
                data.push(255);
            }
        }
        Self { w, h, data }
    }
    pub fn pixels(h: H, b: Rect) -> R<Self> {
        Self::take(h, b, false)
    }
    pub fn take(h: H, b: Rect, full: bool) -> R<Self> {
        let source = if h != 0 { logical(h, full) } else { b };
        Self::copy_pixels(h, source, full)?.resize(b)
    }
    fn copy_pixels(h: H, b: Rect, full: bool) -> R<Self> {
        unsafe {
            if !b.valid() {
                return Err(err("invalid_frame"));
            }
            let src = GetDC(null_mut());
            let dc = CreateCompatibleDC(src);
            let mut bi = BITMAPINFO::default();
            let hdr = &mut bi.bmiHeader;
            hdr.biSize = 40;
            hdr.biWidth = b.w;
            hdr.biHeight = -b.h;
            hdr.biPlanes = 1;
            hdr.biBitCount = 32;
            let mut bits = null_mut();
            let bm = CreateDIBSection(src, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let mut res = Err(err("capture_failed"));
            if !bm.is_null() && !dc.is_null() {
                let old = SelectObject(dc, bm);
                let ok = if h == 0 {
                    let _overlays = Overlays::part(b);
                    BitBlt(dc, 0, 0, b.w, b.h, src, b.x, b.y, SRCCOPY | CAPTUREBLT)
                } else {
                    PrintWindow(h as HWND, dc, if full { 2 } else { 3 })
                };
                GdiFlush();
                if ok != 0 {
                    let data =
                        std::slice::from_raw_parts(bits.cast::<u8>(), (b.w * b.h * 4) as usize)
                            .to_vec();
                    res = Ok(Self {
                        w: b.w,
                        h: b.h,
                        data,
                    })
                }
                SelectObject(dc, old);
            }
            DeleteObject(bm);
            DeleteDC(dc);
            ReleaseDC(null_mut(), src);
            res
        }
    }
    /// Mostly photos or gradients, judged by how many pixels differ from the one above.
    pub fn busy(&self, r: Rect) -> bool {
        if !r.valid() || !r.inside(self.full()) || (r.w as i64) * (r.h as i64) < 100_000 {
            return false;
        }
        let row = |y: i32| {
            let s = ((y * self.w + r.x) * 4) as usize;
            self.data[s..s + r.w as usize * 4].chunks_exact(4)
        };
        let (mut differ, mut all) = (0, 0);
        for y in (r.y + 1..r.y + r.h).step_by(8) {
            differ += row(y).zip(row(y - 1)).filter(|(a, b)| a[..3] != b[..3]).count();
            all += r.w as usize;
        }
        differ * 2 > all
    }
    pub fn jpeg(&self, r: Rect, quality: i64) -> R<Vec<u8>> {
        use windows::{
            Win32::{
                Graphics::Imaging::*,
                System::Com::{StructuredStorage::*, *},
                System::Variant::VARIANT,
                UI::Shell::SHCreateMemStream,
            },
            core::{Error, HSTRING, PWSTR},
        };
        if !r.valid() || !r.inside(self.full()) {
            return Err(err("invalid_crop"));
        }
        // Rows are padded to four bytes.
        let stride = (r.w as usize * 3).next_multiple_of(4);
        let mut bgr = Vec::with_capacity(stride * r.h as usize);
        for y in r.y..r.y + r.h {
            let s = ((y * self.w + r.x) * 4) as usize;
            for p in self.data[s..s + r.w as usize * 4].chunks_exact(4) {
                bgr.extend_from_slice(&p[..3])
            }
            bgr.resize(bgr.len().next_multiple_of(stride), 0);
        }
        unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let made = (|| -> windows::core::Result<Vec<u8>> {
                let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let stream = SHCreateMemStream(None).ok_or_else(Error::from_win32)?;
                let enc = f.CreateEncoder(&GUID_ContainerFormatJpeg, null())?;
                enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
                let (mut frame, mut options) = (None, None);
                enc.CreateNewFrame(&mut frame, &mut options)?;
                let (frame, options) = (frame.ok_or_else(Error::empty)?, options.ok_or_else(Error::empty)?);
                // Full color resolution keeps colored text sharp.
                for (name, value) in [
                    ("ImageQuality", VARIANT::from(quality as f32 / 100.)),
                    ("JpegYCrCbSubsampling", VARIANT::from(WICJpegYCrCbSubsampling444.0 as u8)),
                ] {
                    let name = HSTRING::from(name);
                    let key = PROPBAG2 { pstrName: PWSTR(name.as_ptr() as _), ..Default::default() };
                    options.Write(1, &key, &value)?;
                }
                frame.Initialize(&options)?;
                frame.SetSize(r.w as _, r.h as _)?;
                let mut format = GUID_WICPixelFormat24bppBGR;
                frame.SetPixelFormat(&mut format)?;
                frame.WritePixels(r.h as _, stride as _, &bgr)?;
                frame.Commit()?;
                enc.Commit()?;
                let mut size = 0;
                stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
                stream.Seek(0, STREAM_SEEK_SET, None)?;
                let mut out = vec![0u8; size as usize];
                let mut read = 0;
                stream.Read(out.as_mut_ptr() as _, size as _, Some(&mut read)).ok()?;
                out.truncate(read as usize);
                Ok(out)
            })();
            if init {
                CoUninitialize();
            }
            made.map_err(sys)
        }
    }
    pub fn png(&self, r: Rect) -> R<Vec<u8>> {
        if !r.valid() || !r.inside(self.full()) {
            return Err(err("invalid_crop"));
        }
        let mut rgb = Vec::with_capacity((r.w * r.h * 3) as usize);
        for y in r.y..r.y + r.h {
            let s = ((y * self.w + r.x) * 4) as usize;
            for p in self.data[s..s + r.w as usize * 4].chunks_exact(4) {
                rgb.extend([p[2], p[1], p[0]])
            }
        }
        let mut out = vec![];
        let mut enc = png::Encoder::new(&mut out, r.w as _, r.h as _);
        enc.set_color(png::ColorType::Rgb);
        enc.set_compression(png::Compression::Balanced);
        // One fixed filter is quicker than trying them all, and suits flat interfaces.
        enc.set_filter(png::Filter::Up);
        enc.write_header()
            .map_err(sys)?
            .write_image_data(&rgb)
            .map_err(sys)?;
        Ok(out)
    }
    pub fn full(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: self.w,
            h: self.h,
        }
    }
    pub fn diff(&self, other: &Self) -> Option<Rect> {
        if self.full() != other.full() {
            return Some(self.full());
        }
        let (mut l, mut t, mut r, mut b) = (self.w, self.h, -1, -1);
        for (y, (a, c)) in self
            .data
            .chunks(self.w as usize * 4)
            .zip(other.data.chunks(self.w as usize * 4))
            .enumerate()
        {
            if a == c {
                continue;
            }
            t = t.min(y as i32);
            b = y as i32;
            for (x, (i, j)) in a.chunks_exact(4).zip(c.chunks_exact(4)).enumerate() {
                if i != j {
                    l = l.min(x as i32);
                    r = r.max(x as i32)
                }
            }
        }
        if r < 0 {
            return None;
        }
        l = (l - 20).max(0);
        t = (t - 20).max(0);
        Some(Rect {
            x: l,
            y: t,
            w: (r + 21).min(self.w) - l,
            h: (b + 21).min(self.h) - t,
        })
    }
}
