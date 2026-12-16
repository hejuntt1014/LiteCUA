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
pub fn app(p: u32) -> String {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, p);
        if h.is_null() {
            return String::new();
        }
        let mut b = [0; 1024];
        let mut n = b.len() as u32;
        QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n);
        CloseHandle(h);
        string(&b)
            .rsplit('\\')
            .next()
            .unwrap_or_default()
            .trim_end_matches(".exe")
            .into()
    }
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
        let mut j = json!({"window":h,"pid":p,"app":app(p),"foreground":fg()==h,"enabled":IsWindowEnabled(h as HWND)!=0,
 "owner_window":GetWindow(h as HWND,GW_OWNER) as H,"managed":managed,"minimized":IsIconic(h as HWND)!=0,"maximized":IsZoomed(h as HWND)!=0,
 "bounds":rect(h).json(),"client":client(h).json(),"display":display::at(h),"dpi":GetDpiForWindow(h as HWND)});
        if titles {
            j["title"] = json!(title(h))
        }
        j
    }
}
pub fn list(q: &V) -> V {
    let filter = text(q, "app").to_lowercase();
    let filter = filter.trim_end_matches(".exe");
    let rows: Vec<_> = windows()
        .into_iter()
        .filter(|&h| filter.is_empty() || app(pid(h)).eq_ignore_ascii_case(filter))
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
    unsafe {
        let b = client(h);
        let center = (b.x + b.w / 2, b.y + b.h / 2);
        if root(input::hit(center)) == h {
            return;
        }
        raise(h);
        sleep(25);
        if root(input::hit(center)) != h
            && GetWindowLongW(h as HWND, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
        {
            for z in [HWND_TOPMOST, HWND_NOTOPMOST] {
                SetWindowPos(
                    h as HWND,
                    z,
                    0,
                    0,
                    0,
                    0,
                    SWP_ASYNCWINDOWPOS
                        | SWP_NOACTIVATE
                        | SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOOWNERZORDER,
                );
            }
            sleep(55);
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
            let mut placement = WINDOWPLACEMENT::default();
            placement.length = std::mem::size_of_val(&placement) as u32;
            if GetWindowPlacement(h as HWND, &mut placement) == 0 {
                return Err(err("invalid_target"));
            }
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
            self.moved = true;
            let h = self.h as HWND;
            if IsIconic(h) != 0 || IsZoomed(h) != 0 {
                ShowWindowAsync(h, SW_SHOWNOACTIVATE);
                sleep(160)
            }
            let r = rect(self.h);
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
        unsafe {
            if !self.moved || !self.live() {
                return;
            }
            let h = self.h as HWND;
            let r = self.original;
            if self.placement.showCmd != SW_SHOWNORMAL as u32
                || IsIconic(h) != 0
                || IsZoomed(h) != 0
            {
                let mut state = self.placement;
                state.flags |= WPF_ASYNCWINDOWPLACEMENT;
                if matches!(state.showCmd, 2 | 6 | 7) {
                    state.showCmd = SW_SHOWMINNOACTIVE as u32
                }
                SetWindowPlacement(h, &state);
                sleep(180);
            } else {
                for _ in 0..2 {
                    SetWindowPos(
                        h,
                        null_mut(),
                        r.x,
                        r.y,
                        r.w,
                        r.h,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
                    );
                    sleep(85);
                    if rect(self.h) == r {
                        break;
                    }
                }
            }
            self.moved = false;
        }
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
        enc.set_compression(png::Compression::Fast);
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
