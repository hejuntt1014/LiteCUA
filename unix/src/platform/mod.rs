//! What each operating system provides to the worker.
use crate::{img::Image, util::{R, Rect}};
use serde_json::Value as V;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Main,
    Work,
}

#[derive(Clone, Debug)]
pub struct WinInfo {
    pub id: u64,
    pub pid: u32,
    pub app: String,
    pub title: String,
    /// Screen coordinates of the window content (points on macOS, pixels on X11).
    pub bounds: Rect,
    pub on_screen: bool,
    pub screen: Screen,
}

/// How an input reaches the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Without moving the user's pointer, raising the window or changing the
    /// frontmost app: macOS per-process events and Accessibility, an X11 second
    /// pointer, or the separate work display.
    Background,
    /// The system pointer and keyboard. The window is focused first.
    Foreground,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Modifier keys held during a pointer action (`modifier` on click, scroll and drag).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Command on macOS, Super on Linux.
    pub meta: bool,
    /// The fn key (macOS only).
    pub func: bool,
}

impl Mods {
    /// Hermes sends a list of names; a single string or "shift+cmd" also works.
    pub fn parse(v: &V) -> R<Self> {
        let mut names: Vec<String> = vec![];
        match v {
            V::Null => {}
            V::String(s) => names.extend(s.split('+').map(str::to_owned)),
            V::Array(a) => {
                for x in a {
                    names.extend(x.as_str().ok_or_else(|| crate::util::err("invalid_modifier"))?.split('+').map(str::to_owned));
                }
            }
            _ => return Err(crate::util::err("invalid_modifier")),
        }
        let mut m = Mods::default();
        for n in names.iter().map(|n| n.trim().to_ascii_lowercase()).filter(|n| !n.is_empty()) {
            match n.as_str() {
                "shift" => m.shift = true,
                "ctrl" | "control" => m.ctrl = true,
                "alt" | "option" | "opt" => m.alt = true,
                "cmd" | "command" | "meta" | "super" | "win" | "windows" => m.meta = true,
                "fn" | "function" => m.func = true,
                _ => return Err(crate::util::err("invalid_modifier")),
            }
        }
        Ok(m)
    }

    pub fn is_empty(&self) -> bool {
        *self == Mods::default()
    }
}

#[derive(Clone, Debug)]
pub enum Pointer {
    Click { button: Button, count: u32 },
    Move,
    Scroll { dx: i32, dy: i32 },
    /// Window-local points, pressed at the first and released at the last.
    Drag { points: Vec<(f64, f64)>, button: Button },
}

#[derive(Clone, Debug)]
pub struct Element {
    pub role: String,
    pub label: String,
    /// Window-local bounds, in the same units as `WinInfo::bounds`.
    pub frame: Rect,
    /// Platform handle index (an AX element kept by the platform until the next snapshot).
    #[allow(dead_code)]
    pub handle: usize,
    pub actions: Vec<String>,
    #[allow(dead_code)]
    pub settable: bool,
}

/// What a delivered input achieved.
pub struct Outcome {
    pub route: &'static str,
    pub verified: bool,
}

pub trait Platform: Send {
    fn name(&self) -> &'static str;
    /// Capabilities and current state for `status`.
    fn describe(&mut self) -> V;
    fn windows(&mut self) -> R<Vec<WinInfo>>;
    fn window(&mut self, id: u64) -> R<WinInfo> {
        self.windows()?
            .into_iter()
            .find(|w| w.id == id)
            .ok_or_else(|| crate::util::err("target_changed"))
    }
    /// The window content at its native resolution.
    fn capture_window(&mut self, id: u64) -> R<Image>;
    /// The primary screen, or the whole work screen. Returns the image and the
    /// screen bounds it covers.
    fn capture_screen(&mut self, screen: Screen) -> R<(Image, Rect)>;

    /// Open the work screen if needed. Returns its description.
    fn work_open(&mut self) -> R<V>;
    fn work_close(&mut self) -> R<()>;
    fn work_active(&self) -> bool;
    /// Apps whose windows live only on the work screen and would end with it.
    /// macOS returns none: windows on a removed virtual display move to the
    /// main display and keep running.
    fn work_apps(&mut self) -> Vec<WinInfo> {
        vec![]
    }
    /// Put a window on the work screen (macOS parks it on the virtual display).
    fn park(&mut self, id: u64) -> R<()>;
    /// Whether `park` can move a main-screen window at all. Linux work screens
    /// are separate X servers, so smart mode stays on the main screen there.
    fn can_park(&self) -> bool {
        true
    }
    /// Refuse input to a window that cannot take it now: minimized, or on
    /// another Space.
    fn ready(&mut self, _w: &WinInfo) -> R<()> {
        Ok(())
    }
    /// Return every parked window to where it was.
    fn unpark_all(&mut self);

    fn pointer(&mut self, w: &WinInfo, x: f64, y: f64, p: &Pointer, mods: Mods, d: Delivery) -> R<Outcome>;
    fn key(&mut self, w: &WinInfo, keys: &[String], d: Delivery) -> R<Outcome>;
    fn type_text(&mut self, w: &WinInfo, text: &str, d: Delivery) -> R<Outcome>;
    /// Bring the window to the front. Returns whether it is now frontmost.
    fn raise(&mut self, w: &WinInfo) -> R<bool>;

    fn elements(&mut self, _w: &WinInfo, _max: usize) -> R<Vec<Element>> {
        Ok(vec![])
    }
    fn press(&mut self, _w: &WinInfo, _e: &Element) -> R<Outcome> {
        Err(crate::util::err("unsupported_element_action"))
    }
    fn set_value(&mut self, _w: &WinInfo, _e: &Element, _value: &str) -> R<Outcome> {
        Err(crate::util::err("unsupported_element_action"))
    }
    /// Release devices the platform created for this run (X11 second pointer).
    fn release_devices(&mut self) {}
    /// Environment for programs that should open on the work screen.
    fn work_env(&self) -> Vec<(String, String)> {
        vec![]
    }
}

pub fn create() -> Box<dyn Platform> {
    #[cfg(target_os = "linux")]
    return Box::new(linux::Linux::new());
    #[cfg(target_os = "macos")]
    return Box::new(macos::Mac::new());
}

/// What the engine is allowed to do here (`lite-control permissions`).
pub fn permissions(request: bool) -> V {
    #[cfg(target_os = "macos")]
    return macos::sys::permissions(request);
    #[cfg(target_os = "linux")]
    {
        let _ = request;
        serde_json::json!({"ok":true,"platform":"linux","accessibility":"granted","screen_recording":"granted","input_monitoring":"granted"})
    }
}
