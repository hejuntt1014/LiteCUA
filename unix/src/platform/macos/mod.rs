//! macOS backend.
//!
//! Both screen modes drive apps in the background the way trycua/cua's
//! cua-driver does (MIT, Copyright (c) 2025 Cua AI, Inc.): events go to the
//! app's process with the window-local point stamped on them, Accessibility
//! presses buttons and sets values, and the window is never raised. In work
//! mode the window is moved onto a virtual display, so it stays visible (in
//! Lite's preview) without covering the user's screen or being minimized.
mod capture;
mod sys;
mod vdisplay;

use super::{Button, Delivery, Element, Outcome, Platform, Pointer, Screen, WinInfo};
use crate::{img::Image, util::*};
use core_graphics::{
    event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, ScrollEventUnit},
    event_source::{CGEventSource, CGEventSourceStateID},
    geometry::{CGPoint, CGSize},
};
use foreign_types::ForeignType;
use serde_json::{Value as V, json};
use std::{collections::HashMap, ffi::c_void};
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
}

fn source() -> R<CGEventSource> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| fail("input_failed", "CGEventSource failed"))
}

fn keycode(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_lowercase();
    Some(match n.as_str() {
        "enter" | "return" => 36,
        "tab" => 48,
        "space" => 49,
        "backspace" => 51,
        "escape" | "esc" => 53,
        "delete" | "del" | "forwarddelete" => 117,
        "left" | "arrowleft" => 123,
        "right" | "arrowright" => 124,
        "down" | "arrowdown" => 125,
        "up" | "arrowup" => 126,
        "home" => 115,
        "end" => 119,
        "pageup" | "page_up" => 116,
        "pagedown" | "page_down" => 121,
        "cmd" | "command" | "meta" | "super" | "win" => 55,
        "shift" => 56,
        "capslock" => 57,
        "alt" | "option" | "opt" => 58,
        "ctrl" | "control" => 59,
        "f1" => 122, "f2" => 120, "f3" => 99, "f4" => 118, "f5" => 96, "f6" => 97,
        "f7" => 98, "f8" => 100, "f9" => 101, "f10" => 109, "f11" => 103, "f12" => 111,
        _ => {
            let mut c = n.chars();
            let ch = c.next()?;
            if c.next().is_some() {
                return None;
            }
            // ANSI layout positions.
            let table = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\rlj'k;\\,/nm.\t `";
            return table.chars().position(|t| t == ch && t != '\0').map(|p| p as u16);
        }
    })
}

fn modifier_flag(code: u16) -> CGEventFlags {
    match code {
        55 => CGEventFlags::CGEventFlagCommand,
        56 => CGEventFlags::CGEventFlagShift,
        58 => CGEventFlags::CGEventFlagAlternate,
        59 => CGEventFlags::CGEventFlagControl,
        _ => CGEventFlags::CGEventFlagNull,
    }
}

impl Mac {
    pub fn new() -> Self {
        Self { work: None, serial: 0x6001, parked: HashMap::new(), handles: HashMap::new() }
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

    /// Make the window its app's focused window without raising it or
    /// activating the app, so keyboard events reach it.
    fn focus_quietly(&self, w: &WinInfo) {
        if let (Some(app), Ok(win)) = (Ax::app(w.pid), self.ax_window(w)) {
            if app.element("AXFocusedWindow").and_then(|f| f.window_id()) != Some(w.id as u32) {
                let _ = app.set("AXFocusedWindow", &win.0);
            }
        }
    }

    fn activate(&self, w: &WinInfo) -> R<()> {
        use objc2::{msg_send, msg_send_id, rc::Retained, runtime::{AnyClass, AnyObject}};
        let cls = AnyClass::get("NSRunningApplication").ok_or_else(|| err("activation_failed"))?;
        unsafe {
            let app: Option<Retained<AnyObject>> = msg_send_id![cls, runningApplicationWithProcessIdentifier: w.pid as i32];
            let app = app.ok_or_else(|| err("target_changed"))?;
            let _: bool = msg_send![&*app, activateWithOptions: 2usize];
        }
        if let Ok(win) = self.ax_window(w) {
            let _ = win.perform("AXRaise");
        }
        sleep_ms(120);
        Ok(())
    }

    fn mouse(&self, w: &WinInfo, kind: CGEventType, local: (f64, f64), button: Button, state: i64, group: i64, d: Delivery) -> R<()> {
        let point = CGPoint::new(w.bounds.x as f64 + local.0, w.bounds.y as f64 + local.1);
        let cg_button = match button {
            Button::Left => CGMouseButton::Left,
            Button::Right => CGMouseButton::Right,
            Button::Middle => CGMouseButton::Center,
        };
        let ev = CGEvent::new_mouse_event(source()?, kind, point, cg_button).map_err(|_| fail("input_failed", "CGEvent failed"))?;
        ev.set_flags(CGEventFlags::CGEventFlagNull);
        if d == Delivery::Foreground {
            ev.set_integer_value_field(1, state.max(0));
            ev.post(CGEventTapLocation::HID);
            return Ok(());
        }
        let ptr = ev.as_ptr() as *mut c_void;
        let id = w.id as i64;
        unsafe {
            sys::set_window_location(ptr, local.0, local.1);
            sys::set_field(ptr, 1, state);
            sys::set_field(ptr, 3, match button { Button::Left => 0, Button::Right => 1, Button::Middle => 2 });
            sys::set_field(ptr, 7, 3);
            sys::set_field(ptr, 51, id);
            sys::set_field(ptr, 58, group);
            sys::set_field(ptr, 91, id);
            sys::set_field(ptr, 92, id);
            sys::set_field(ptr, 40, w.pid as i64);
            sys::post(&ev, w.pid, false);
        }
        Ok(())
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
        if d == Delivery::Foreground {
            self.activate(w)
        } else {
            self.focus_quietly(w);
            Ok(())
        }
    }
}

impl Platform for Mac {
    fn name(&self) -> &'static str {
        "macos"
    }

    fn describe(&mut self) -> V {
        json!({"platform":"macos","accessibility":sys::trusted(),"skylight":sys::skylight(),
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

    fn pointer(&mut self, w: &WinInfo, x: f64, y: f64, p: &Pointer, d: Delivery) -> R<Outcome> {
        if d == Delivery::Foreground {
            self.activate(w)?;
        }
        let group = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.subsec_nanos() as i64).unwrap_or(1);
        match p {
            Pointer::Move => self.mouse(w, CGEventType::MouseMoved, (x, y), Button::Left, 0, group, d)?,
            Pointer::Click { button, count } => {
                let (down, up) = match button {
                    Button::Left => (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp),
                    Button::Right => (CGEventType::RightMouseDown, CGEventType::RightMouseUp),
                    Button::Middle => (CGEventType::OtherMouseDown, CGEventType::OtherMouseUp),
                };
                // A leading move primes AppKit's hit-testing in a background window.
                self.mouse(w, CGEventType::MouseMoved, (x, y), Button::Left, 0, group, d)?;
                sleep_ms(30);
                for i in 0..*count {
                    self.mouse(w, down, (x, y), *button, i as i64 + 1, group, d)?;
                    sleep_ms(28);
                    self.mouse(w, up, (x, y), *button, i as i64 + 1, group, d)?;
                    if *count > 1 {
                        sleep_ms(60);
                    }
                }
            }
            Pointer::Scroll { dx, dy } => {
                let ev = CGEvent::new_scroll_event(source()?, ScrollEventUnit::LINE, 2, *dy, *dx, 0).map_err(|_| fail("input_failed", "CGEvent failed"))?;
                unsafe { CGEventSetLocation(ev.as_ptr() as *mut c_void, CGPoint::new(w.bounds.x as f64 + x, w.bounds.y as f64 + y)) };
                if d == Delivery::Foreground {
                    ev.post(CGEventTapLocation::HID);
                } else {
                    unsafe {
                        let ptr = ev.as_ptr() as *mut c_void;
                        sys::set_window_location(ptr, x, y);
                        sys::set_field(ptr, 51, w.id as i64);
                        sys::set_field(ptr, 40, w.pid as i64);
                        sys::post(&ev, w.pid, false);
                    }
                }
            }
            Pointer::Drag { points, button } => {
                let (down, drag, up) = match button {
                    Button::Left => (CGEventType::LeftMouseDown, CGEventType::LeftMouseDragged, CGEventType::LeftMouseUp),
                    Button::Right => (CGEventType::RightMouseDown, CGEventType::RightMouseDragged, CGEventType::RightMouseUp),
                    Button::Middle => (CGEventType::OtherMouseDown, CGEventType::OtherMouseDragged, CGEventType::OtherMouseUp),
                };
                self.mouse(w, CGEventType::MouseMoved, points[0], Button::Left, 0, group, d)?;
                sleep_ms(30);
                self.mouse(w, down, points[0], *button, 1, group, d)?;
                for seg in points.windows(2) {
                    let ((ax, ay), (bx, by)) = (seg[0], seg[1]);
                    let steps = ((bx - ax).hypot(by - ay) / 12.).clamp(1., 60.) as i32;
                    for s in 1..=steps {
                        let t = s as f64 / steps as f64;
                        self.mouse(w, drag, (ax + (bx - ax) * t, ay + (by - ay) * t), *button, 1, group, d)?;
                        sleep_ms(8);
                    }
                }
                let last = *points.last().unwrap();
                self.mouse(w, up, last, *button, 1, group, d)?;
            }
        }
        Ok(Outcome { route: if d == Delivery::Foreground { "foreground" } else if sys::skylight() { "skylight_pid" } else { "cgevent_pid" }, verified: false })
    }

    fn key(&mut self, w: &WinInfo, keys: &[String], d: Delivery) -> R<Outcome> {
        let codes: Vec<u16> = keys.iter().map(|k| keycode(k).ok_or_else(|| err("invalid_key"))).collect::<R<_>>()?;
        self.prepare(w, d)?;
        let mut flags = CGEventFlags::CGEventFlagNull;
        let (mods, main): (Vec<u16>, Vec<u16>) = codes.iter().partition(|c| modifier_flag(**c) != CGEventFlags::CGEventFlagNull);
        for m in &mods {
            flags |= modifier_flag(*m);
            self.key_event(w, *m, true, flags, None, d)?;
        }
        for k in &main {
            self.key_event(w, *k, true, flags, None, d)?;
            sleep_ms(12);
            self.key_event(w, *k, false, flags, None, d)?;
        }
        for m in mods.iter().rev() {
            flags.remove(modifier_flag(*m));
            self.key_event(w, *m, false, flags, None, d)?;
        }
        Ok(Outcome { route: if d == Delivery::Foreground { "foreground" } else { "skylight_pid" }, verified: false })
    }

    fn type_text(&mut self, w: &WinInfo, t: &str, d: Delivery) -> R<Outcome> {
        self.prepare(w, d)?;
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

    fn raise(&mut self, w: &WinInfo) -> R<()> {
        self.activate(w)
    }

    fn elements(&mut self, w: &WinInfo, max: usize) -> R<Vec<Element>> {
        let win = self.ax_window(w)?;
        let origin = win.point("AXPosition").unwrap_or(CGPoint::new(w.bounds.x as f64, w.bounds.y as f64));
        let mut out = vec![];
        let mut handles = vec![];
        let mut queue = std::collections::VecDeque::from([(win, 0usize)]);
        let mut visited = 0;
        while let Some((e, depth)) = queue.pop_front() {
            visited += 1;
            if visited > 4000 || out.len() >= max {
                break;
            }
            let role = e.string("AXRole").unwrap_or_default();
            let actions: Vec<String> = e.actions().into_iter().filter(|a| a != "AXShowMenu" && a != "AXScrollToVisible").collect();
            let settable = matches!(role.as_str(), "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField") && e.settable("AXValue");
            if depth > 0 && (!actions.is_empty() || settable) {
                if let Some(f) = e.frame() {
                    let frame = Rect { x: (f.origin.x - origin.x).round() as i32, y: (f.origin.y - origin.y).round() as i32, w: f.size.width.round() as i32, h: f.size.height.round() as i32 };
                    if frame.w > 0 && frame.h > 0 && frame.x + frame.w > 0 && frame.y + frame.h > 0 && frame.x < w.bounds.w && frame.y < w.bounds.h {
                        let label = ["AXTitle", "AXDescription", "AXValue", "AXPlaceholderValue", "AXHelp"].iter().find_map(|k| e.string(k)).unwrap_or_default();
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
        let h = self.handles.get(&w.id).and_then(|v| v.get(e.handle)).ok_or_else(|| err("stale_element"))?;
        match h.perform("AXPress") {
            sys::kAXErrorSuccess => Ok(Outcome { route: "accessibility", verified: true }),
            sys::kAXErrorAPIDisabled => Err(err("accessibility_denied")),
            code => Err(fail("element_action_failed", format!("AXPress failed ({code})"))),
        }
    }

    fn set_value(&mut self, w: &WinInfo, e: &Element, value: &str) -> R<Outcome> {
        let h = self.handles.get(&w.id).and_then(|v| v.get(e.handle)).ok_or_else(|| err("stale_element"))?;
        let _ = h.set("AXFocused", &cf_bool(true));
        match h.set("AXValue", &cf_string(value)) {
            sys::kAXErrorSuccess => Ok(Outcome { route: "accessibility", verified: h.string("AXValue").as_deref() == Some(value) }),
            sys::kAXErrorAPIDisabled => Err(err("accessibility_denied")),
            code => Err(fail("element_action_failed", format!("AXValue could not be set ({code})"))),
        }
    }

    fn release_devices(&mut self) {
        self.handles.clear();
    }
}
