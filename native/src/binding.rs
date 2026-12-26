use super::*;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;

// A PID and HWND can both be recycled. A private property disappears when
// the application destroys the window, even if it creates another at once.
pub struct Tag {
    h: H,
    marker: Vec<u16>,
    pub thread: u32,
    pub class: String,
}
impl Tag {
    pub fn token(&self) -> String {
        string(&self.marker)
    }
    pub fn matches(h: H, token: &str) -> bool {
        token.starts_with("LiteCUA-")
            && unsafe { GetPropW(h as HWND, wide(token).as_ptr()) == 1 as HANDLE }
    }
    pub fn bind(h: H) -> R<Self> {
        unsafe {
            let thread = GetWindowThreadProcessId(h as HWND, null_mut());
            let class = class(h);
            let marker = wide(&format!("LiteCUA-{}", id()));
            if thread == 0
                || class.is_empty()
                || SetPropW(h as HWND, marker.as_ptr(), 1 as HANDLE) == 0
            {
                return fail(
                    "target_denied",
                    "Cannot bind this window at the current integrity level.",
                );
            }
            let tag = Self {
                h,
                marker,
                thread,
                class,
            };
            if !tag.live() {
                return Err(err("target_changed"));
            }
            Ok(tag)
        }
    }
    pub fn live(&self) -> bool {
        unsafe {
            GetWindowThreadProcessId(self.h as HWND, null_mut()) == self.thread
                && GetPropW(self.h as HWND, self.marker.as_ptr()) == 1 as HANDLE
                && class(self.h) == self.class
        }
    }
}
impl Drop for Tag {
    fn drop(&mut self) {
        unsafe {
            if GetPropW(self.h as HWND, self.marker.as_ptr()) == 1 as HANDLE {
                RemovePropW(self.h as HWND, self.marker.as_ptr());
            }
        }
    }
}
pub fn owner(p: u32) -> R<ipc::Handle> {
    unsafe {
        let mut ours = 0;
        let mut theirs = 0;
        let handle = ipc::Handle(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | 0x100000,
            0,
            p,
        ));
        if handle.0.is_null()
            || ProcessIdToSessionId(p, &mut theirs) == 0
            || ProcessIdToSessionId(std::process::id(), &mut ours) == 0
            || ours != theirs
            || handle.done()
        {
            return Err(err("invalid_target"));
        }
        Ok(handle)
    }
}
pub fn enabled(h: H) -> bool {
    blocked(h).is_none()
}
// Why a window cannot take input right now.
fn blocked(h: H) -> Option<&'static str> {
    let w = h as HWND;
    unsafe {
        if IsWindow(w) == 0 {
            Some("closed")
        } else if IsWindowEnabled(w) == 0 {
            Some("disabled")
        } else if IsWindowVisible(w) == 0 {
            Some("hidden")
        } else if IsIconic(w) != 0 {
            Some("minimized")
        } else {
            None
        }
    }
}
pub fn available(h: H) -> R<()> {
    blocked(h).map_or(Ok(()), |reason| Err(unavailable(h, reason)))
}
pub fn unavailable(h: H, reason: &str) -> V {
    let mut e = err("target_unavailable");
    e["reason"] = json!(reason);
    e["unavailable_window"] = json!(h);
    e["message"] = json!(match reason {
        "closed" => "The window or control has closed. List the windows again.",
        "disabled" => "The window or control is disabled. Check windows for a dialog that blocks it, or finish the step that enables it.",
        "hidden" => "The window or control is hidden. Observe again, and check windows if it does not return.",
        "minimized" => "The window is minimized. Move it with placement=work, or call use_window with placement=here and raise=true if the user agrees.",
        "hung" => "The application is not responding. Wait for it to recover, then observe again.",
        _ => "Windows did not report the input state of this application. Observe again and retry once.",
    });
    e
}
pub fn gui(h: H) -> R<GUITHREADINFO> {
    unsafe {
        let tid = GetWindowThreadProcessId(h as HWND, null_mut());
        let mut i = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as _,
            ..Default::default()
        };
        // Windows reports a console window under its client thread, which has no
        // input queue. The window takes posted input directly.
        if tid != 0 && class(h) == "ConsoleWindowClass" {
            return Ok(i);
        }
        if tid == 0 {
            return Err(unavailable(h, "closed"));
        }
        if GetGUIThreadInfo(tid, &mut i) == 0 {
            let code = std::io::Error::last_os_error().raw_os_error();
            let mut e = unavailable(h, "state_unreadable");
            e["os_error"] = json!(code);
            return Err(e);
        }
        Ok(i)
    }
}
pub struct Seat {
    pub window: H,
    pub child: H,
    at: input::Pt,
    client: Rect,
    child_rect: Rect,
    dpi: u32,
    focus: H,
    tag: Tag,
}
impl Seat {
    pub fn new(window: H, child: H, at: input::Pt, tag: Tag) -> Option<Self> {
        let focus = gui(window).ok()?.hwndFocus as H;
        let seat = Self {
            window,
            child,
            at,
            client: client(window),
            child_rect: client(child),
            dpi: unsafe { GetDpiForWindow(window as HWND) },
            focus,
            tag,
        };
        seat.valid().then_some(seat)
    }
    pub fn valid(&self) -> bool {
        if !self.tag.live()
            || !enabled(self.window)
            || !enabled(self.child)
            || root(self.child) != self.window
            || !belongs(self.window, self.child)
            || client(self.window) != self.client
            || client(self.child) != self.child_rect
            || unsafe { GetDpiForWindow(self.window as HWND) } != self.dpi
            || input::hit(self.at) != self.child
        {
            return false;
        }
        let Ok(i) = gui(self.window) else {
            return false;
        };
        let f = i.hwndFocus as H;
        f == 0
            || f == self.window
            || f == self.child
            || (f == self.focus && root(f) == self.window && input::is_edit(self.child))
            || sibling_focus(self.window, f)
    }
}
// Apps such as Qt chat clients run every top-level window on one GUI thread,
// so keyboard focus may sit in a sibling window the person is using. Popups
// owned by this window, or this window disabled behind a modal, do not count.
pub fn sibling_focus(window: H, f: H) -> bool {
    f != 0
        && root(f) != window
        && pid(f) == pid(window)
        && enabled(window)
        && unsafe { GetWindow(root(f) as HWND, GW_OWNER) as H } != window
}
// A menu or dropdown of this window. Dialogs have a caption and are bound separately.
pub fn menu(w: H, h: H) -> bool {
    unsafe {
        let style = GetWindowLongW(w as HWND, GWL_STYLE) as u32;
        let owner = GetAncestor(w as HWND, GA_ROOTOWNER) as H;
        w != h
            && pid(w) == pid(h)
            && enabled(w)
            && style & WS_POPUP != 0
            && style & WS_CAPTION != WS_CAPTION
            && !matches!(class(w).as_str(), "tooltips_class32" | "SysShadow" | "#32769")
            && (owner == h
                || owner == w
                    && GetWindowThreadProcessId(w as HWND, null_mut())
                        == GetWindowThreadProcessId(h as HWND, null_mut()))
    }
}
pub fn transient(h: H, targets: &HashMap<H, Target>, screen: Rect) -> bool {
    unsafe {
        if targets.contains_key(&h)
            || !enabled(h)
            || !visible(h)
            || !client(h).inside(screen)
            || matches!(
                class(h).as_str(),
                "tooltips_class32" | "SysShadow" | "#32769"
            )
        {
            return false;
        }
        let owner = GetAncestor(h as HWND, GA_ROOTOWNER) as H;
        let thread = GetWindowThreadProcessId(h as HWND, null_mut());
        targets.values().any(|t| {
            t.pid == pid(h)
                && t.moved
                && t.live()
                && client(t.h).inside(screen)
                && (owner == t.h
                    || owner == h
                        && thread == t.tag.thread
                        && (GetWindowLongW(h as HWND, GWL_STYLE) as u32 & WS_POPUP) != 0)
        })
    }
}
