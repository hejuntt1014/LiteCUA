//! macOS backend.
//!
//! Both screen modes drive apps in the background the way trycua/cua's
//! cua-driver does (MIT, Copyright (c) 2025 Cua AI, Inc.): events go to the
//! app's process with the window-local point stamped on them, Accessibility
//! presses buttons and sets values, and the window is never raised. In work
//! mode the window is moved onto a virtual display, so it stays visible (in
//! Lite's preview) without covering the user's screen or being minimized.
mod capture;
pub mod sys;
mod vdisplay;

use super::{Button, Delivery, Element, Mods, Outcome, Platform, Pointer, Screen, WinInfo};
use crate::{img::Image, util::*};
use core_graphics::{
    event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, ScrollEventUnit},
    event_source::{CGEventSource, CGEventSourceStateID},
    geometry::{CGPoint, CGSize},
};
use foreign_types::ForeignType;
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    time::{Duration, Instant},
};
use sys::{Ax, cf_bool, cf_string};

unsafe extern "C" {
    fn CGEventSetLocation(e: *mut c_void, p: CGPoint);
}

pub struct Mac {
    work: Option<vdisplay::VirtualDisplay>,
    serial: u32,
    /// Window id → original top-left, for windows moved to the work screen.
    parked: HashMap<u64, (u32, CGPoint, Option<CGSize>)>,
    /// Accessibility elements from the latest snapshot of each window.
    handles: HashMap<u64, Vec<Ax>>,
    /// Apps already asked to publish their full tree (Chromium, Electron).
    opted_in: HashSet<u32>,
}

fn source() -> R<CGEventSource> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| fail("input_failed", "CGEventSource failed"))
}

/// A key name or character as (virtual keycode, needs shift) on the ANSI layout.
fn keycode(name: &str) -> Option<(u16, bool)> {
    let n = name.trim().to_ascii_lowercase();
    let code = match n.as_str() {
        "enter" | "return" => 36,
        "tab" => 48,
        "space" => 49,
        "backspace" => 51,
        "escape" | "esc" => 53,
        "delete" | "del" | "forwarddelete" => 117,
        "insert" | "help" => 114,
        "left" | "arrowleft" => 123,
        "right" | "arrowright" => 124,
        "down" | "arrowdown" => 125,
        "up" | "arrowup" => 126,
        "home" => 115,
        "end" => 119,
        "pageup" | "page_up" => 116,
        "pagedown" | "page_down" => 121,
        "cmd" | "command" | "meta" | "super" | "win" | "windows" => 55,
        "shift" => 56,
        "capslock" | "caps_lock" => 57,
        "alt" | "option" | "opt" => 58,
        "ctrl" | "control" => 59,
        "fn" | "function" => 63,
        "f1" => 122, "f2" => 120, "f3" => 99, "f4" => 118, "f5" => 96, "f6" => 97,
        "f7" => 98, "f8" => 100, "f9" => 101, "f10" => 109, "f11" => 103, "f12" => 111,
        "f13" => 105, "f14" => 107, "f15" => 113, "f16" => 106, "f17" => 64, "f18" => 79,
        "f19" => 80, "f20" => 90,
        "kp_0" | "numpad0" => 82, "kp_1" | "numpad1" => 83, "kp_2" | "numpad2" => 84,
        "kp_3" | "numpad3" => 85, "kp_4" | "numpad4" => 86, "kp_5" | "numpad5" => 87,
        "kp_6" | "numpad6" => 88, "kp_7" | "numpad7" => 89, "kp_8" | "numpad8" => 91,
        "kp_9" | "numpad9" => 92,
        "kp_decimal" | "decimal" => 65, "kp_multiply" | "multiply" => 67, "kp_add" | "add" => 69,
        "kp_clear" | "clear" | "numlock" => 71, "kp_divide" | "divide" => 75, "kp_enter" => 76,
        "kp_subtract" | "subtract" => 78, "kp_equal" => 81,
        "minus" => 27, "equal" | "equals" => 24, "comma" => 43, "period" => 47, "slash" => 44,
        "backslash" => 42, "semicolon" => 41, "quote" | "apostrophe" => 39, "grave" | "backtick" => 50,
        "bracketleft" | "leftbracket" => 33, "bracketright" | "rightbracket" => 30,
        "plus" => return Some((24, true)),
        "underscore" => return Some((27, true)),
        "doublequote" => return Some((39, true)),
        "tilde" => return Some((50, true)),
        _ => {
            let mut c = name.trim().chars();
            let ch = c.next()?;
            if c.next().is_some() {
                return None;
            }
            return char_key(ch);
        }
    };
    Some((code, false))
}

/// A printable character on the ANSI layout.
fn char_key(ch: char) -> Option<(u16, bool)> {
    const TABLE: &str = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\rlj'k;\\,/nm.\t `";
    const SHIFTED: &[(char, char)] = &[
        ('!', '1'), ('@', '2'), ('#', '3'), ('$', '4'), ('%', '5'), ('^', '6'), ('&', '7'), ('*', '8'), ('(', '9'), (')', '0'),
        ('_', '-'), ('+', '='), ('{', '['), ('}', ']'), ('|', '\\'), (':', ';'), ('"', '\''), ('<', ','), ('>', '.'), ('?', '/'), ('~', '`'),
    ];
    let (base, shift) = match SHIFTED.iter().find(|(s, _)| *s == ch) {
        Some((_, b)) => (*b, true),
        None if ch.is_ascii_uppercase() => (ch.to_ascii_lowercase(), true),
        None => (ch, false),
    };
    TABLE.chars().position(|t| t == base && t != '\0').map(|p| (p as u16, shift))
}

fn modifier_flag(code: u16) -> CGEventFlags {
    match code {
        55 => CGEventFlags::CGEventFlagCommand,
        56 => CGEventFlags::CGEventFlagShift,
        58 => CGEventFlags::CGEventFlagAlternate,
        59 => CGEventFlags::CGEventFlagControl,
        63 => CGEventFlags::CGEventFlagSecondaryFn,
        _ => CGEventFlags::CGEventFlagNull,
    }
}

fn mod_flags(m: Mods) -> CGEventFlags {
    let mut f = CGEventFlags::CGEventFlagNull;
    if m.shift {
        f |= CGEventFlags::CGEventFlagShift;
    }
    if m.ctrl {
        f |= CGEventFlags::CGEventFlagControl;
    }
    if m.alt {
        f |= CGEventFlags::CGEventFlagAlternate;
    }
    if m.meta {
        f |= CGEventFlags::CGEventFlagCommand;
    }
    if m.func {
        f |= CGEventFlags::CGEventFlagSecondaryFn;
    }
    f
}

/// One background mouse event: where it lands on screen, the point stamped
/// as its window location, and cua's gesture fields.
#[derive(Clone, Copy)]
struct Step {
    kind: CGEventType,
    at: (f64, f64),
    stamp: (f64, f64),
    phase: i64,
    clicks: i64,
    subtype: i64,
    after_ms: u64,
}

fn frontmost_pid() -> Option<i32> {
    use objc2::{msg_send, msg_send_id, rc::Retained, runtime::{AnyClass, AnyObject}};
    let cls = AnyClass::get("NSWorkspace")?;
    unsafe {
        let ws: Retained<AnyObject> = msg_send_id![cls, sharedWorkspace];
        let app: Option<Retained<AnyObject>> = msg_send_id![&*ws, frontmostApplication];
        let app = app?;
        let pid: i32 = msg_send![&*app, processIdentifier];
        Some(pid)
    }
}

fn activate_pid(pid: i32) -> bool {
    use objc2::{msg_send, msg_send_id, rc::Retained, runtime::{AnyClass, AnyObject}};
    let Some(cls) = AnyClass::get("NSRunningApplication") else { return false };
    unsafe {
        let app: Option<Retained<AnyObject>> = msg_send_id![cls, runningApplicationWithProcessIdentifier: pid];
        let Some(app) = app else { return false };
        msg_send![&*app, activateWithOptions: 2usize]
    }
}

impl Mac {
    pub fn new() -> Self {
        Self { work: None, serial: 0x6001, parked: HashMap::new(), handles: HashMap::new(), opted_in: HashSet::new() }
    }

    fn screen_of(&self, b: &Rect) -> Screen {
        match &self.work {
            Some(w) => {
                let wb = w.bounds();
                if wb.contains(b.x + b.w / 2, b.y + b.h / 2) { Screen::Work } else { Screen::Main }
            }
            None => Screen::Main,
        }
    }

    fn ax_window(&self, w: &WinInfo) -> R<Ax> {
        if !sys::trusted() {
            return Err(err("accessibility_denied"));
        }
        sys::ax_window(w.pid, w.id as u32).ok_or_else(|| fail("window_not_accessible", "The window has no Accessibility element"))
    }

    /// Make the window its app's key window without activating the app,
    /// raising anything or moving the pointer, and confirm it by reading the
    /// app's focused window back (cua's enter_exact_window_key): focus
    /// records first, then Accessibility's AXFocusedWindow.
    fn enter_key(&self, w: &WinInfo) -> R<()> {
        let win = self.ax_window(w)?;
        let app = Ax::app(w.pid).ok_or_else(|| err("target_changed"))?;
        let target = w.id as u32;
        let focused = || app.element("AXFocusedWindow").and_then(|f| f.window_id());
        let settled = |budget: u64| {
            let end = Instant::now() + Duration::from_millis(budget);
            while focused() != Some(target) && Instant::now() < end {
                sleep_ms(40);
            }
            focused() == Some(target)
        };
        let before = focused();
        if before == Some(target) {
            return Ok(());
        }
        if sys::focus_records_available() && sys::window_key_records(w.pid, before, target) && settled(400) {
            return Ok(());
        }
        let _ = app.set("AXFocusedWindow", &win.0);
        let _ = win.set("AXMain", &cf_bool(true));
        if settled(200) {
            return Ok(());
        }
        let mut message = "The app did not make this window its key window, so keys would reach another of its windows".to_owned();
        if let Some(other) = focused().filter(|o| *o != target) {
            let title = sys::window_list().into_iter().find(|c| c.id == other).map(|c| c.title).unwrap_or_default();
            let name = if title.is_empty() { format!("an untitled window (window_id {other})") } else { format!("the window \"{title}\" (window_id {other})") };
            message.push_str(&format!(
                ". Focus is held by {name}, most likely an open dialog or panel: get_window_state it, answer it, then repeat this call"
            ));
        }
        Err(fail("window_not_key", message))
    }

    fn activate(&self, w: &WinInfo) -> R<()> {
        if !activate_pid(w.pid as i32) {
            return Err(err("target_changed"));
        }
        if let Ok(win) = self.ax_window(w) {
            let _ = win.perform("AXRaise");
        }
        sleep_ms(120);
        Ok(())
    }

    /// A foreground mouse event through the HID queue (the user's cursor moves).
    fn mouse_fg(&self, w: &WinInfo, kind: CGEventType, local: (f64, f64), button: Button, clicks: i64, flags: CGEventFlags) -> R<()> {
        let point = CGPoint::new(w.bounds.x as f64 + local.0, w.bounds.y as f64 + local.1);
        let ev = CGEvent::new_mouse_event(source()?, kind, point, cg_button(button)).map_err(|_| fail("input_failed", "CGEvent failed"))?;
        ev.set_flags(flags);
        ev.set_integer_value_field(1, clicks.max(0));
        ev.post(CGEventTapLocation::HID);
        Ok(())
    }

    /// Post a background gesture to the app's process, every event stamped
    /// with cua's routing fields and one gesture id.
    fn gesture(&self, w: &WinInfo, button: Button, steps: &[Step], flags: CGEventFlags) -> R<()> {
        let group = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.subsec_nanos() as i64).unwrap_or(1);
        let id = w.id as i64;
        for st in steps {
            let ev = CGEvent::new_mouse_event(source()?, st.kind, CGPoint::new(st.at.0, st.at.1), cg_button(button))
                .map_err(|_| fail("input_failed", "CGEvent failed"))?;
            ev.set_flags(flags);
            let ptr = ev.as_ptr() as *mut c_void;
            let primer = st.phase == 1 || (st.phase == 2 && st.clicks == 1);
            unsafe {
                sys::set_field(ptr, 0, st.phase);
                sys::set_field(ptr, 1, st.clicks);
                sys::set_field(ptr, 3, if primer { 0 } else { button_number(button) });
                sys::set_field(ptr, 7, st.subtype);
                sys::set_field(ptr, 40, w.pid as i64);
                sys::set_field(ptr, 51, id);
                sys::set_field(ptr, 91, id);
                sys::set_field(ptr, 92, id);
                sys::set_field(ptr, 58, group);
                sys::set_window_location(ptr, st.stamp.0, st.stamp.1);
                sys::post(&ev, w.pid, false);
            }
            if st.after_ms > 0 {
                sleep_ms(st.after_ms);
            }
        }
        Ok(())
    }

    /// cua's background left click: a stamped move, an off-screen primer
    /// click at (-1, -1) for Chromium's user-activation gate, then the
    /// target pairs. Right and middle clicks skip the primer click.
    fn click_steps(screen: (f64, f64), local: (f64, f64), button: Button, count: u32) -> Vec<Step> {
        let (down, up) = match button {
            Button::Left => (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp),
            Button::Right => (CGEventType::RightMouseDown, CGEventType::RightMouseUp),
            Button::Middle => (CGEventType::OtherMouseDown, CGEventType::OtherMouseUp),
        };
        let off = (-1.0, -1.0);
        let mut v = vec![Step { kind: CGEventType::MouseMoved, at: screen, stamp: local, phase: 2, clicks: 0, subtype: 3, after_ms: 15 }];
        if button == Button::Left {
            v.push(Step { kind: CGEventType::LeftMouseDown, at: off, stamp: off, phase: 1, clicks: 1, subtype: 3, after_ms: 1 });
            v.push(Step { kind: CGEventType::LeftMouseUp, at: off, stamp: off, phase: 2, clicks: 1, subtype: 3, after_ms: 100 });
        }
        let n = count.clamp(1, 3);
        for i in 1..=n {
            let hold = if button == Button::Left { 1 } else { 28 };
            v.push(Step { kind: down, at: screen, stamp: local, phase: 3, clicks: i as i64, subtype: 3, after_ms: hold });
            v.push(Step { kind: up, at: screen, stamp: local, phase: 3, clicks: i as i64, subtype: 3, after_ms: if i < n { 80 } else { 0 } });
        }
        v
    }

    /// cua's background drag: move, off-screen primer click, a held down,
    /// interpolated drags and the release. Before macOS 27 the drag's window
    /// location is read as the screen point; from 27 as the window-local one.
    fn drag_steps(w: &WinInfo, points: &[(f64, f64)], button: Button) -> Vec<Step> {
        let (down, drag, up) = match button {
            Button::Left => (CGEventType::LeftMouseDown, CGEventType::LeftMouseDragged, CGEventType::LeftMouseUp),
            Button::Right => (CGEventType::RightMouseDown, CGEventType::RightMouseDragged, CGEventType::RightMouseUp),
            Button::Middle => (CGEventType::OtherMouseDown, CGEventType::OtherMouseDragged, CGEventType::OtherMouseUp),
        };
        let origin = (w.bounds.x as f64, w.bounds.y as f64);
        let screen = |p: (f64, f64)| (origin.0 + p.0, origin.1 + p.1);
        let stamp = |p: (f64, f64)| if sys::macos_major() >= 27 { p } else { screen(p) };
        let off = (-1.0, -1.0);
        let first = points[0];
        let mut v = vec![
            Step { kind: CGEventType::MouseMoved, at: screen(first), stamp: stamp(first), phase: 2, clicks: 0, subtype: 3, after_ms: 15 },
            Step { kind: CGEventType::LeftMouseDown, at: off, stamp: off, phase: 1, clicks: 1, subtype: 3, after_ms: 1 },
            Step { kind: CGEventType::LeftMouseUp, at: off, stamp: off, phase: 2, clicks: 1, subtype: 3, after_ms: 100 },
            // A short hold lets drag sources arm their tracking.
            Step { kind: down, at: screen(first), stamp: stamp(first), phase: 3, clicks: 1, subtype: 0, after_ms: 30 },
        ];
        for seg in points.windows(2) {
            let ((ax, ay), (bx, by)) = (seg[0], seg[1]);
            let n = ((bx - ax).hypot(by - ay) / 12.).clamp(1., 60.) as i32;
            for i in 1..=n {
                let t = i as f64 / n as f64;
                let p = (ax + (bx - ax) * t, ay + (by - ay) * t);
                v.push(Step { kind: drag, at: screen(p), stamp: stamp(p), phase: 3, clicks: 1, subtype: 0, after_ms: 8 });
            }
        }
        if let Some(last) = v.last_mut() {
            last.after_ms = 50;
        }
        let end = *points.last().unwrap();
        v.push(Step { kind: up, at: screen(end), stamp: stamp(end), phase: 3, clicks: 1, subtype: 0, after_ms: 100 });
        v
    }

    /// The element under a point, when Accessibility can press it for a plain
    /// background left click: it belongs to this exact window, is not web
    /// content (where an AXPress can be a silent no-op) and offers AXPress.
    fn pressable_at(&self, w: &WinInfo, screen: (f64, f64)) -> Option<Ax> {
        let app = Ax::app(w.pid)?;
        let e = app.element_at(screen.0, screen.1)?;
        if e.window_of() != Some(w.id as u32) || e.bool("AXEnabled") == Some(false) {
            return None;
        }
        let mut cur = Some(e.clone());
        for _ in 0..40 {
            let Some(c) = cur else { break };
            if c.string("AXRole").as_deref() == Some("AXWebArea") {
                return None;
            }
            cur = c.element("AXParent");
        }
        e.actions().iter().any(|a| a == "AXPress").then_some(e)
    }

    fn key_event(&self, w: &WinInfo, code: u16, down: bool, flags: CGEventFlags, text: Option<&str>, d: Delivery) -> R<()> {
        let ev = CGEvent::new_keyboard_event(source()?, code, down).map_err(|_| fail("input_failed", "CGEvent failed"))?;
        if let Some(t) = text {
            ev.set_string(t);
        }
        ev.set_flags(flags);
        if d == Delivery::Foreground {
            ev.post(CGEventTapLocation::HID);
        } else {
            unsafe {
                sys::set_field(ev.as_ptr() as *mut c_void, 40, w.pid as i64);
                sys::post(&ev, w.pid, true);
            }
        }
        Ok(())
    }

    fn prepare(&self, w: &WinInfo, d: Delivery) -> R<()> {
        if d == Delivery::Foreground { self.activate(w) } else { self.enter_key(w) }
    }

    /// Insert text at the focused field's caret through Accessibility
    /// (AXSelectedText), confirmed by reading the value back. `None` when the
    /// app took nothing, so the caller types it instead.
    fn insert_text(&self, w: &WinInfo, t: &str) -> Option<Outcome> {
        let app = Ax::app(w.pid)?;
        let field = app.element("AXFocusedUIElement")?;
        if field.window_of() != Some(w.id as u32) || !field.settable("AXSelectedText") {
            return None;
        }
        let before = field.string("AXValue");
        let selected = field.string("AXSelectedText").unwrap_or_default();
        if field.set("AXSelectedText", &cf_string(t)) != sys::kAXErrorSuccess {
            return None;
        }
        sleep_ms(30);
        let after = field.string("AXValue");
        let landed = match (&before, &after) {
            (_, Some(a)) if !a.contains(t) => false,
            (Some(b), Some(a)) => a != b || selected == t,
            (None, Some(_)) => true,
            (_, None) => return Some(Outcome { route: "accessibility", verified: false }),
        };
        landed.then_some(Outcome { route: "accessibility", verified: true })
    }

    /// Ask a Chromium or Electron app to publish its full tree:
    /// AXManualAccessibility, and the legacy AXEnhancedUserInterface only for
    /// that family (native apps would stay in screen-reader mode).
    fn opt_in(&mut self, pid: u32) {
        if !self.opted_in.insert(pid) {
            return;
        }
        let Some(app) = Ax::app(pid) else { return };
        let r = app.set("AXManualAccessibility", &cf_bool(true));
        if r == sys::kAXErrorAttributeUnsupported && sys::chromium_family(pid) {
            let _ = app.set("AXEnhancedUserInterface", &cf_bool(true));
        }
        if r == sys::kAXErrorSuccess || sys::chromium_family(pid) {
            // The tree is built on the app's next run-loop turns.
            sleep_ms(150);
        }
    }
}

fn cg_button(b: Button) -> CGMouseButton {
    match b {
        Button::Left => CGMouseButton::Left,
        Button::Right => CGMouseButton::Right,
        Button::Middle => CGMouseButton::Center,
    }
}

fn button_number(b: Button) -> i64 {
    match b {
        Button::Left => 0,
        Button::Right => 1,
        Button::Middle => 2,
    }
}

impl Platform for Mac {
    fn name(&self) -> &'static str {
        "macos"
    }

    fn describe(&mut self) -> V {
        json!({"platform":"macos","accessibility":sys::trusted(),"screen_recording":sys::screen_capture_allowed(),
            "skylight":sys::skylight(),"focus_without_raise":sys::focus_records_available(),
            "capture":if capture::available(){"screencapturekit"}else{"cgwindowlist"},
            "background_input":"per_process_events","elements":"accessibility",
            "work_screen":match &self.work{Some(w)=>json!({"active":true,"kind":"virtual_display","display_id":w.id,"width":w.width,"height":w.height,"bounds":w.bounds().json()}),
                None=>json!({"active":false,"kind":"virtual_display"})}})
    }

    fn windows(&mut self) -> R<Vec<WinInfo>> {
        let me = std::process::id();
        let mut out = vec![];
        for c in sys::window_list() {
            if c.layer != 0 || c.pid == me || c.bounds.size.width <= 1. || c.bounds.size.height <= 1. {
                continue;
            }
            let bounds = Rect { x: c.bounds.origin.x as i32, y: c.bounds.origin.y as i32, w: c.bounds.size.width as i32, h: c.bounds.size.height as i32 };
            out.push(WinInfo { id: c.id as u64, pid: c.pid, app: c.owner, title: c.title, screen: self.screen_of(&bounds), bounds, on_screen: c.on_screen });
        }
        Ok(out)
    }

    fn capture_window(&mut self, id: u64) -> R<Image> {
        let w = self.window(id)?;
        capture::window(id as u32, w.bounds.w as f64, w.bounds.h as f64)
    }

    fn capture_screen(&mut self, s: Screen) -> R<(Image, Rect)> {
        let (id, b) = match (s, &self.work) {
            (Screen::Work, Some(w)) => (w.id, w.bounds()),
            (Screen::Work, None) => return Err(err("work_display_unavailable")),
            (Screen::Main, _) => {
                let d = core_graphics::display::CGDisplay::main();
                let b = d.bounds();
                (d.id, Rect { x: b.origin.x as i32, y: b.origin.y as i32, w: b.size.width as i32, h: b.size.height as i32 })
            }
        };
        Ok((capture::display(id, b.w as f64, b.h as f64)?, b))
    }

    fn work_open(&mut self) -> R<V> {
        if self.work.is_none() {
            let (w, h) = std::env::var("LITECUA_WORK_SIZE")
                .ok()
                .and_then(|s| s.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
                .filter(|(w, h): &(u32, u32)| (640..=7680).contains(w) && (480..=4320).contains(h))
                .unwrap_or((1440, 900));
            self.serial += 1;
            self.work = Some(vdisplay::VirtualDisplay::create(w, h, self.serial)?);
            sleep_ms(500);
        }
        Ok(self.describe()["work_screen"].clone())
    }

    fn work_close(&mut self) -> R<()> {
        self.unpark_all();
        self.work = None;
        Ok(())
    }

    fn work_active(&self) -> bool {
        self.work.is_some()
    }

    fn park(&mut self, id: u64) -> R<()> {
        let w = self.window(id)?;
        if w.screen == Screen::Work {
            return Ok(());
        }
        let wb = self.work.as_ref().ok_or_else(|| err("work_display_unavailable"))?.bounds();
        let win = self.ax_window(&w)?;
        let origin = win.point("AXPosition").ok_or_else(|| fail("window_not_movable", "The window has no position"))?;
        let mut size = None;
        if w.bounds.w > wb.w - 40 || w.bounds.h > wb.h - 40 {
            size = win.size("AXSize");
            let _ = win.set_size("AXSize", CGSize::new((wb.w - 40).min(w.bounds.w) as f64, (wb.h - 40).min(w.bounds.h) as f64));
        }
        if win.set_point("AXPosition", CGPoint::new(wb.x as f64 + 20., wb.y as f64 + 20.)) != sys::kAXErrorSuccess {
            return Err(fail("window_not_movable", "The app did not move its window"));
        }
        self.parked.entry(id).or_insert((w.pid, origin, size));
        sleep_ms(150);
        Ok(())
    }

    fn unpark_all(&mut self) {
        for (id, (pid, origin, size)) in self.parked.drain() {
            if let Some(win) = sys::ax_window(pid, id as u32) {
                if let Some(s) = size {
                    let _ = win.set_size("AXSize", s);
                }
                let _ = win.set_point("AXPosition", origin);
            }
        }
    }

    /// A minimized window or one on another Space cannot take background
    /// input or be captured; say so instead of acting blind.
    fn ready(&mut self, w: &WinInfo) -> R<()> {
        if w.on_screen {
            return Ok(());
        }
        if sys::ax_window(w.pid, w.id as u32).and_then(|a| a.bool("AXMinimized")) == Some(true) {
            return Err(fail("window_minimized", "The window is minimized. Use bring_to_front first."));
        }
        Err(fail("window_off_space", "The window is on another Space or hidden. Use bring_to_front first."))
    }

    fn pointer(&mut self, w: &WinInfo, x: f64, y: f64, p: &Pointer, mods: Mods, d: Delivery) -> R<Outcome> {
        let flags = mod_flags(mods);
        let screen = (w.bounds.x as f64 + x, w.bounds.y as f64 + y);
        if d == Delivery::Foreground {
            self.activate(w)?;
            match p {
                Pointer::Move => self.mouse_fg(w, CGEventType::MouseMoved, (x, y), Button::Left, 0, flags)?,
                Pointer::Click { button, count } => {
                    let (down, up) = match button {
                        Button::Left => (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp),
                        Button::Right => (CGEventType::RightMouseDown, CGEventType::RightMouseUp),
                        Button::Middle => (CGEventType::OtherMouseDown, CGEventType::OtherMouseUp),
                    };
                    self.mouse_fg(w, CGEventType::MouseMoved, (x, y), Button::Left, 0, flags)?;
                    sleep_ms(30);
                    for i in 1..=*count as i64 {
                        self.mouse_fg(w, down, (x, y), *button, i, flags)?;
                        sleep_ms(28);
                        self.mouse_fg(w, up, (x, y), *button, i, flags)?;
                        sleep_ms(60);
                    }
                }
                Pointer::Scroll { dx, dy } => {
                    let ev = CGEvent::new_scroll_event(source()?, ScrollEventUnit::LINE, 2, *dy, *dx, 0).map_err(|_| fail("input_failed", "CGEvent failed"))?;
                    ev.set_flags(flags);
                    unsafe { CGEventSetLocation(ev.as_ptr() as *mut c_void, CGPoint::new(screen.0, screen.1)) };
                    ev.post(CGEventTapLocation::HID);
                }
                Pointer::Drag { points, button } => {
                    let (down, drag, up) = match button {
                        Button::Left => (CGEventType::LeftMouseDown, CGEventType::LeftMouseDragged, CGEventType::LeftMouseUp),
                        Button::Right => (CGEventType::RightMouseDown, CGEventType::RightMouseDragged, CGEventType::RightMouseUp),
                        Button::Middle => (CGEventType::OtherMouseDown, CGEventType::OtherMouseDragged, CGEventType::OtherMouseUp),
                    };
                    self.mouse_fg(w, CGEventType::MouseMoved, points[0], Button::Left, 0, flags)?;
                    self.mouse_fg(w, down, points[0], *button, 1, flags)?;
                    sleep_ms(30);
                    for seg in points.windows(2) {
                        let ((ax, ay), (bx, by)) = (seg[0], seg[1]);
                        let n = ((bx - ax).hypot(by - ay) / 12.).clamp(1., 60.) as i32;
                        for i in 1..=n {
                            let t = i as f64 / n as f64;
                            self.mouse_fg(w, drag, (ax + (bx - ax) * t, ay + (by - ay) * t), *button, 1, flags)?;
                            sleep_ms(8);
                        }
                    }
                    self.mouse_fg(w, up, *points.last().unwrap(), *button, 1, flags)?;
                }
            }
            return Ok(Outcome { route: "foreground", verified: false });
        }

        let route = if sys::skylight() { "skylight_pid" } else { "cgevent_pid" };
        match p {
            Pointer::Move => {
                self.gesture(w, Button::Left, &[Step { kind: CGEventType::MouseMoved, at: screen, stamp: (x, y), phase: 2, clicks: 0, subtype: 3, after_ms: 0 }], flags)?;
            }
            Pointer::Click { button, count } => {
                // A plain left click on something Accessibility can press is
                // pressed: no event, no focus change.
                if *button == Button::Left && *count == 1 && mods.is_empty() {
                    if let Some(e) = self.pressable_at(w, screen) {
                        if e.perform("AXPress") == sys::kAXErrorSuccess {
                            return Ok(Outcome { route: "accessibility", verified: true });
                        }
                    }
                }
                let front = frontmost_pid();
                // Focus without raise: the app takes the click as one on an
                // active window. The user's front app keeps its key window.
                sys::focus_without_raise(w.pid, w.id as u32);
                sleep_ms(50);
                self.gesture(w, *button, &Self::click_steps(screen, (x, y), *button, *count), flags)?;
                // An app that activated itself on the click hands the front back.
                if let Some(prev) = front.filter(|p| *p != w.pid as i32) {
                    sleep_ms(80);
                    if frontmost_pid() == Some(w.pid as i32) {
                        activate_pid(prev);
                    }
                }
            }
            Pointer::Scroll { dx, dy } => {
                // A stamped move primes the hit-test, then one notch per event,
                // 30 ms apart, so the app animates them instead of jumping.
                self.gesture(w, Button::Left, &[Step { kind: CGEventType::MouseMoved, at: screen, stamp: (x, y), phase: 2, clicks: 0, subtype: 3, after_ms: 15 }], flags)?;
                let notches = dx.unsigned_abs().max(dy.unsigned_abs()).max(1);
                for i in 0..notches {
                    let step = |v: i32| if (i as i32) < v.abs() { v.signum() } else { 0 };
                    let ev = CGEvent::new_scroll_event(source()?, ScrollEventUnit::LINE, 2, step(*dy), step(*dx), 0)
                        .map_err(|_| fail("input_failed", "CGEvent failed"))?;
                    ev.set_flags(flags);
                    let ptr = ev.as_ptr() as *mut c_void;
                    unsafe {
                        CGEventSetLocation(ptr, CGPoint::new(screen.0, screen.1));
                        sys::set_window_location(ptr, x, y);
                        sys::set_field(ptr, 51, w.id as i64);
                        sys::set_field(ptr, 91, w.id as i64);
                        sys::set_field(ptr, 92, w.id as i64);
                        sys::set_field(ptr, 40, w.pid as i64);
                        sys::post_both(&ev, w.pid);
                    }
                    sleep_ms(30);
                }
            }
            Pointer::Drag { points, button } => {
                sys::focus_without_raise(w.pid, w.id as u32);
                sleep_ms(50);
                self.gesture(w, *button, &Self::drag_steps(w, points, *button), flags)?;
            }
        }
        Ok(Outcome { route, verified: false })
    }

    fn key(&mut self, w: &WinInfo, keys: &[String], d: Delivery) -> R<Outcome> {
        let codes: Vec<(u16, bool)> = keys.iter().map(|k| keycode(k).ok_or_else(|| err("invalid_key"))).collect::<R<_>>()?;
        self.prepare(w, d)?;
        let mut flags = CGEventFlags::CGEventFlagNull;
        let (mods, main): (Vec<(u16, bool)>, Vec<(u16, bool)>) = codes.iter().partition(|(c, _)| modifier_flag(*c) != CGEventFlags::CGEventFlagNull);
        let mut held: Vec<u16> = mods.iter().map(|m| m.0).collect();
        // A key that needs shift ("+", "A") holds it too.
        if main.iter().any(|(_, s)| *s) && !held.contains(&56) {
            held.push(56);
        }
        for m in &held {
            flags |= modifier_flag(*m);
            self.key_event(w, *m, true, flags, None, d)?;
        }
        for (k, _) in &main {
            self.key_event(w, *k, true, flags, None, d)?;
            sleep_ms(12);
            self.key_event(w, *k, false, flags, None, d)?;
        }
        for m in held.iter().rev() {
            flags.remove(modifier_flag(*m));
            self.key_event(w, *m, false, flags, None, d)?;
        }
        Ok(Outcome { route: if d == Delivery::Foreground { "foreground" } else { "skylight_pid" }, verified: false })
    }

    fn type_text(&mut self, w: &WinInfo, t: &str, d: Delivery) -> R<Outcome> {
        self.prepare(w, d)?;
        if d != Delivery::Foreground && !t.contains(['\n', '\r', '\t']) {
            if let Some(o) = self.insert_text(w, t) {
                return Ok(o);
            }
        }
        let mut chunk = String::new();
        let flush = |me: &Self, chunk: &mut String| -> R<()> {
            if chunk.is_empty() {
                return Ok(());
            }
            me.key_event(w, 0, true, CGEventFlags::CGEventFlagNull, Some(chunk), d)?;
            me.key_event(w, 0, false, CGEventFlags::CGEventFlagNull, Some(chunk), d)?;
            chunk.clear();
            sleep_ms(8);
            Ok(())
        };
        for c in t.chars() {
            match c {
                '\n' | '\r' | '\t' => {
                    flush(self, &mut chunk)?;
                    if c == '\r' {
                        continue;
                    }
                    let code = if c == '\t' { 48 } else { 36 };
                    self.key_event(w, code, true, CGEventFlags::CGEventFlagNull, None, d)?;
                    self.key_event(w, code, false, CGEventFlags::CGEventFlagNull, None, d)?;
                }
                c => {
                    if chunk.encode_utf16().count() + c.len_utf16() > 16 {
                        flush(self, &mut chunk)?;
                    }
                    chunk.push(c);
                }
            }
        }
        flush(self, &mut chunk)?;
        Ok(Outcome { route: if d == Delivery::Foreground { "foreground" } else { "skylight_pid" }, verified: false })
    }

    fn raise(&mut self, w: &WinInfo) -> R<bool> {
        self.activate(w)?;
        let end = Instant::now() + Duration::from_millis(500);
        loop {
            let front = frontmost_pid() == Some(w.pid as i32);
            let main = Ax::app(w.pid).and_then(|a| a.element("AXFocusedWindow")).and_then(|f| f.window_id()) == Some(w.id as u32);
            if front && main {
                return Ok(true);
            }
            if Instant::now() > end {
                return Ok(false);
            }
            sleep_ms(50);
        }
    }

    fn elements(&mut self, w: &WinInfo, max: usize) -> R<Vec<Element>> {
        let win = self.ax_window(w)?;
        self.opt_in(w.pid);
        let started = Instant::now();
        let origin = win.point("AXPosition").unwrap_or(CGPoint::new(w.bounds.x as f64, w.bounds.y as f64));
        let mut out = vec![];
        let mut handles = vec![];
        let mut queue = std::collections::VecDeque::from([(win, 0usize)]);
        let mut visited = 0;
        while let Some((e, depth)) = queue.pop_front() {
            visited += 1;
            // A slow app (a big web page) gets a total budget, not a hang.
            if visited > 4000 || out.len() >= max || started.elapsed() > Duration::from_millis(2500) {
                break;
            }
            let role = e.string("AXRole").unwrap_or_default();
            let actions: Vec<String> = e.actions().into_iter().filter(|a| a != "AXShowMenu" && a != "AXScrollToVisible").collect();
            let settable = matches!(role.as_str(), "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField" | "AXSlider" | "AXPopUpButton" | "AXCheckBox")
                && e.settable("AXValue")
                || matches!(role.as_str(), "AXPopUpButton" | "AXComboBox");
            if depth > 0 && (!actions.is_empty() || settable) {
                if let Some(f) = e.frame() {
                    let frame = Rect { x: (f.origin.x - origin.x).round() as i32, y: (f.origin.y - origin.y).round() as i32, w: f.size.width.round() as i32, h: f.size.height.round() as i32 };
                    if frame.w > 0 && frame.h > 0 && frame.x + frame.w > 0 && frame.y + frame.h > 0 && frame.x < w.bounds.w && frame.y < w.bounds.h {
                        let label = ["AXTitle", "AXDescription", "AXValue", "AXPlaceholderValue", "AXHelp"].iter().find_map(|k| e.string(k)).unwrap_or_default();
                        let mut actions = actions;
                        if e.bool("AXEnabled") == Some(false) {
                            actions.clear();
                        }
                        out.push(Element { role: role.trim_start_matches("AX").to_string(), label: label.chars().take(120).collect(), frame, handle: handles.len(), actions, settable });
                        handles.push(e.clone());
                    }
                }
            }
            if depth < 30 {
                for c in e.elements("AXChildren") {
                    queue.push_back((c, depth + 1));
                }
            }
        }
        self.handles.insert(w.id, handles);
        Ok(out)
    }

    fn press(&mut self, w: &WinInfo, e: &Element) -> R<Outcome> {
        let h = self.handles.get(&w.id).and_then(|v| v.get(e.handle)).ok_or_else(|| err("stale_element"))?.clone();
        if h.bool("AXEnabled") == Some(false) {
            return Err(fail("element_disabled", "The element is disabled."));
        }
        // The first action the element offers, in the order cua tries them.
        let offered = h.actions();
        let mut last = 0;
        for action in ["AXPress", "AXConfirm", "AXPick", "AXOpen", "AXShowMenu"] {
            if !offered.iter().any(|a| a == action) {
                continue;
            }
            match h.perform(action) {
                sys::kAXErrorSuccess => return Ok(Outcome { route: "accessibility", verified: true }),
                sys::kAXErrorAPIDisabled => return Err(err("accessibility_denied")),
                code => last = code,
            }
        }
        if last == 0 {
            return Err(fail("unsupported_element_action", "The element offers no press action. Click its coordinates instead."));
        }
        Err(fail("element_action_failed", format!("The press failed ({last})")))
    }

    fn set_value(&mut self, w: &WinInfo, e: &Element, value: &str) -> R<Outcome> {
        let h = self.handles.get(&w.id).and_then(|v| v.get(e.handle)).ok_or_else(|| err("stale_element"))?.clone();
        if h.bool("AXEnabled") == Some(false) {
            return Err(fail("element_disabled", "The element is disabled."));
        }
        let role = h.string("AXRole").unwrap_or_default();
        // A pop-up or combo box: open it and pick the item with that title.
        if matches!(role.as_str(), "AXPopUpButton" | "AXComboBox" | "AXMenuButton") && !(role == "AXComboBox" && h.settable("AXValue")) {
            let open = if h.actions().iter().any(|a| a == "AXShowMenu") { "AXShowMenu" } else { "AXPress" };
            if h.perform(open) != sys::kAXErrorSuccess {
                return Err(fail("element_action_failed", "The pop-up did not open."));
            }
            let end = Instant::now() + Duration::from_millis(800);
            while Instant::now() < end {
                sleep_ms(80);
                let mut queue: std::collections::VecDeque<(Ax, usize)> = h.elements("AXChildren").into_iter().map(|c| (c, 0)).collect();
                while let Some((c, depth)) = queue.pop_front() {
                    if c.string("AXRole").as_deref() == Some("AXMenuItem") && c.string("AXTitle").as_deref() == Some(value) {
                        if c.perform("AXPress") == sys::kAXErrorSuccess {
                            sleep_ms(80);
                            let now = h.string("AXValue").or_else(|| h.string("AXTitle"));
                            return Ok(Outcome { route: "accessibility", verified: now.as_deref() == Some(value) });
                        }
                    }
                    if depth < 3 {
                        queue.extend(c.elements("AXChildren").into_iter().map(|g| (g, depth + 1)));
                    }
                }
            }
            let _ = h.perform("AXCancel");
            return Err(fail("value_not_found", format!("The pop-up has no item named \"{value}\".")));
        }
        let _ = h.set("AXFocused", &cf_bool(true));
        // Sliders, steppers and check boxes take numbers.
        let numeric = matches!(role.as_str(), "AXSlider" | "AXIncrementor" | "AXCheckBox" | "AXRadioButton");
        let written = if numeric {
            let n: f64 = value.trim().parse().map_err(|_| fail("invalid_value", "This element takes a number."))?;
            h.set("AXValue", &sys::cf_number(n))
        } else {
            h.set("AXValue", &cf_string(value))
        };
        match written {
            sys::kAXErrorSuccess => {
                sleep_ms(30);
                let verified = if numeric {
                    h.attr("AXValue").ok().and_then(|v| v.downcast::<core_foundation::number::CFNumber>()).and_then(|n| n.to_f64())
                        == value.trim().parse::<f64>().ok()
                } else {
                    h.string("AXValue").as_deref() == Some(value)
                };
                Ok(Outcome { route: "accessibility", verified })
            }
            sys::kAXErrorAPIDisabled => Err(err("accessibility_denied")),
            code => {
                // A text view that refuses AXValue may still take a
                // replacement of its whole text through the selection.
                if !numeric && h.settable("AXSelectedText") {
                    let len = h.string("AXValue").map(|v| v.encode_utf16().count()).unwrap_or(0);
                    if sys::select_range(&h, 0, len) && h.set("AXSelectedText", &cf_string(value)) == sys::kAXErrorSuccess {
                        sleep_ms(30);
                        return Ok(Outcome { route: "accessibility", verified: h.string("AXValue").as_deref() == Some(value) });
                    }
                }
                Err(fail("element_action_failed", format!("AXValue could not be set ({code})")))
            }
        }
    }

    fn release_devices(&mut self) {
        self.handles.clear();
    }
}
