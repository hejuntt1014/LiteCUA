//! AT-SPI elements for X11 windows: the accessibility tree that GTK, Qt,
//! Chromium (with accessibility on) and LibreOffice publish over D-Bus.
//!
//! Follows cua-driver's Linux accessibility layer (trycua/cua, MIT): join the
//! session's accessibility bus (AT_SPI_BUS_ADDRESS first, then
//! org.a11y.Bus.GetAddress), find the application by its process id, pick the
//! frame that matches the window, and walk it within a time budget.
use super::super::{Element, WinInfo};
use crate::util::*;
use serde_json::Value as V;
use std::time::{Duration, Instant};
use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue},
};

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const BUDGET: Duration = Duration::from_millis(2500);
const MAX_NODES: usize = 4000;
const MAX_DEPTH: usize = 40;

// AtspiStateType bits.
const ST_EDITABLE: u32 = 7;
const ST_ENABLED: u32 = 8;
const ST_SENSITIVE: u32 = 24;
const ST_SHOWING: u32 = 25;
const ST_VISIBLE: u32 = 30;

/// One element of a snapshot: where it lives on the bus.
#[derive(Clone, Debug)]
pub struct Node {
    bus: String,
    path: String,
    action: Option<i32>,
    editable: bool,
    value: bool,
}

pub struct Bus {
    conn: Connection,
}

fn a11y(e: impl std::fmt::Display) -> V {
    fail("a11y_unavailable", format!("the accessibility bus is not reachable: {e}"))
}

fn call_err(e: impl std::fmt::Display) -> V {
    fail("element_action_failed", e.to_string())
}

/// Roles worth listing even without an action interface.
const ROLES: &[&str] = &[
    "push button", "button", "toggle button", "check box", "radio button", "menu item", "check menu item",
    "radio menu item", "link", "entry", "text", "password text", "combo box", "list item", "page tab",
    "slider", "spin button", "tree item", "table cell", "menu", "search", "switch", "toggle", "terminal",
    "document web", "heading",
];

impl Bus {
    pub fn connect(_env: &[(String, String)]) -> R<Self> {
        let address = match std::env::var("AT_SPI_BUS_ADDRESS").ok().filter(|a| !a.is_empty()) {
            Some(a) => a,
            None => {
                let session = Connection::session().map_err(a11y)?;
                let reply = session
                    .call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &())
                    .map_err(a11y)?;
                reply.body().deserialize::<String>().map_err(a11y)?
            }
        };
        let conn = zbus::blocking::connection::Builder::address(address.as_str())
            .map_err(a11y)?
            .method_timeout(Duration::from_millis(1200))
            .build()
            .map_err(a11y)?;
        // A registered listener is what makes Chromium and some Qt builds
        // publish their tree. Old and new registries take different arguments.
        let reg = (Some("org.a11y.atspi.Registry"), "/org/a11y/atspi/registry", Some("org.a11y.atspi.Registry"));
        if conn.call_method(reg.0, reg.1, reg.2, "RegisterEvent", &("object:state-changed:focused",)).is_err() {
            let props: Vec<String> = vec![];
            let _ = conn.call_method(reg.0, reg.1, reg.2, "RegisterEvent", &("object:state-changed:focused", props, ""));
        }
        Ok(Self { conn })
    }

    fn call<B, T>(&self, bus: &str, path: &str, iface: &str, method: &str, body: &B) -> zbus::Result<T>
    where
        B: serde::ser::Serialize + zbus::zvariant::DynamicType,
        T: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        let m = self.conn.call_method(Some(bus), path, Some(iface), method, body)?;
        m.body().deserialize::<T>()
    }

    fn prop(&self, bus: &str, path: &str, iface: &str, name: &str) -> zbus::Result<OwnedValue> {
        self.call(bus, path, "org.freedesktop.DBus.Properties", "Get", &(iface, name))
    }

    fn children(&self, bus: &str, path: &str) -> Vec<(String, String)> {
        self.call::<_, Vec<(String, OwnedObjectPath)>>(bus, path, ACCESSIBLE, "GetChildren", &())
            .map(|v| v.into_iter().map(|(b, p)| (b, p.to_string())).collect())
            .unwrap_or_default()
    }

    fn name(&self, bus: &str, path: &str) -> String {
        self.prop(bus, path, ACCESSIBLE, "Name").ok().and_then(|v| String::try_from(v).ok()).unwrap_or_default()
    }

    /// Extents in screen (0) or window (1) coordinates.
    fn extents_in(&self, bus: &str, path: &str, kind: u32) -> Option<Rect> {
        let (x, y, w, h) = self.call::<_, (i32, i32, i32, i32)>(bus, path, "org.a11y.atspi.Component", "GetExtents", &(kind,)).ok()?;
        Some(Rect { x, y, w, h })
    }

    /// The application published by `pid`: its bus name.
    fn application(&self, pid: u32) -> R<String> {
        let apps = self.children("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root");
        for (bus, _) in &apps {
            let owner: Option<u32> = self
                .call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "GetConnectionUnixProcessID", &(bus.as_str(),))
                .ok();
            if owner == Some(pid) {
                return Ok(bus.clone());
            }
        }
        Err(fail(
            "no_accessibility_tree",
            "this app publishes no accessibility tree",
        ))
    }

    /// Elements of the window, in reading order, with window-local frames.
    pub fn snapshot(&mut self, w: &WinInfo, max: usize) -> R<(Vec<Node>, Vec<Element>)> {
        let started = Instant::now();
        let bus = self.application(w.pid)?;
        // The frame that matches the window best (position and size, then title).
        let frames = self.children(&bus, "/org/a11y/atspi/accessible/root");
        let mut best: Option<(i64, String, bool)> = None;
        for (_, path) in &frames {
            let Some(r) = self.extents_in(&bus, path, 0) else { continue };
            // GTK4 and some Wayland-era toolkits do not know where their window
            // is on screen and report window-relative extents (origin 0,0).
            let relative = r.x == 0 && r.y == 0 && (w.bounds.x, w.bounds.y) != (0, 0);
            let (dx, dy) = if relative { (0, 0) } else { ((r.x - w.bounds.x).abs(), (r.y - w.bounds.y).abs()) };
            let mut score = (dx + dy + (r.w - w.bounds.w).abs() + (r.h - w.bounds.h).abs()) as i64;
            if !w.title.is_empty() && self.name(&bus, path) == w.title {
                score -= 10_000;
            }
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, path.clone(), relative));
            }
        }
        let (_, root, relative) = best.ok_or_else(|| fail("no_accessibility_tree", "the app lists no window in its accessibility tree"))?;
        let origin = if relative { (0, 0) } else { (w.bounds.x, w.bounds.y) };

        let mut nodes = vec![];
        let mut out = vec![];
        // Each entry carries the nearest listed ancestor's label and frame, so a
        // label repeated inside its own button is not listed twice.
        let mut queue: std::collections::VecDeque<(String, usize, Option<(String, Rect)>)> =
            std::collections::VecDeque::from([(root, 0usize, None)]);
        let mut seen = 0usize;
        while let Some((path, depth, parent)) = queue.pop_front() {
            if out.len() >= max || seen >= MAX_NODES || started.elapsed() > BUDGET {
                break;
            }
            seen += 1;
            let states: Vec<u32> = self.call(&bus, &path, ACCESSIBLE, "GetState", &()).unwrap_or_default();
            let has = |bit: u32| states.get((bit / 32) as usize).is_some_and(|w| w & (1 << (bit % 32)) != 0);
            if !states.is_empty() && !(has(ST_SHOWING) || has(ST_VISIBLE)) {
                // Hidden subtrees (other tabs, closed menus) are skipped whole.
                continue;
            }
            let kids: Vec<String> = if depth < MAX_DEPTH {
                self.children(&bus, &path).into_iter().filter(|(b, _)| *b == bus).map(|(_, p)| p).collect()
            } else {
                vec![]
            };
            let push = |queue: &mut std::collections::VecDeque<_>, kept: Option<(String, Rect)>| {
                for p in &kids {
                    queue.push_back((p.clone(), depth + 1, kept.clone()));
                }
            };
            let role: String = self.call(&bus, &path, ACCESSIBLE, "GetRoleName", &()).unwrap_or_default();
            let ifaces: Vec<String> = self.call(&bus, &path, ACCESSIBLE, "GetInterfaces", &()).unwrap_or_default();
            let has_iface = |n: &str| ifaces.iter().any(|i| i == &format!("org.a11y.atspi.{n}"));
            let actions: Vec<String> = if has_iface("Action") {
                self.call::<_, Vec<(String, String, String)>>(&bus, &path, "org.a11y.atspi.Action", "GetActions", &())
                    .map(|v| v.into_iter().map(|a| a.0).collect())
                    .unwrap_or_default()
            } else {
                vec![]
            };
            let editable = has(ST_EDITABLE) && has_iface("EditableText");
            let value = has_iface("Value");
            if actions.is_empty() && !editable && !value && !ROLES.contains(&role.as_str()) {
                push(&mut queue, parent.clone());
                continue;
            }
            // Window-relative toolkits answer in window coordinates (type 1).
            let Some(r) = self.extents_in(&bus, &path, if relative { 1 } else { 0 }) else { push(&mut queue, parent.clone()); continue };
            if r.w <= 0 || r.h <= 0 {
                push(&mut queue, parent.clone());
                continue;
            }
            let frame = Rect { x: r.x - origin.0, y: r.y - origin.1, w: r.w, h: r.h };
            if frame.x + frame.w <= 0 || frame.y + frame.h <= 0 || frame.x >= w.bounds.w || frame.y >= w.bounds.h {
                push(&mut queue, parent.clone());
                continue;
            }
            let label = {
                let n = self.name(&bus, &path);
                if n.is_empty() && editable {
                    self.call::<_, String>(&bus, &path, "org.a11y.atspi.Text", "GetText", &(0i32, 120i32)).unwrap_or_default()
                } else {
                    n
                }
            };
            let default = ["click", "press", "activate", "toggle", "jump", "open"]
                .iter()
                .find_map(|want| actions.iter().position(|a| a.eq_ignore_ascii_case(want)))
                .or(if actions.is_empty() { None } else { Some(0) });
            let enabled = states.is_empty() || has(ST_ENABLED) || has(ST_SENSITIVE);
            let mut names = actions.clone();
            if default.is_some() && enabled {
                names.push("press".into());
            }
            let inside = |p: &Rect| frame.x >= p.x && frame.y >= p.y && frame.x + frame.w <= p.x + p.w && frame.y + frame.h <= p.y + p.h;
            if depth == 0 || parent.as_ref().is_some_and(|(l, p)| !label.is_empty() && *l == label && inside(p)) {
                push(&mut queue, parent.clone());
                continue;
            }
            push(&mut queue, Some((label.clone(), frame)));
            out.push(Element {
                role,
                label: label.chars().take(120).collect(),
                frame,
                handle: nodes.len(),
                actions: names,
                settable: editable || value,
            });
            nodes.push(Node { bus: bus.clone(), path, action: default.map(|i| i as i32), editable, value });
        }
        Ok((nodes, out))
    }

    pub fn press(&mut self, n: &Node) -> R<()> {
        let i = n.action.ok_or_else(|| err("unsupported_element_action"))?;
        let ok: bool = self.call(&n.bus, &n.path, "org.a11y.atspi.Action", "DoAction", &(i,)).map_err(call_err)?;
        if !ok {
            return Err(fail("element_action_failed", "The app refused the action."));
        }
        Ok(())
    }

    /// Replace the text (or numeric value) and read it back.
    pub fn set_value(&mut self, n: &Node, value: &str) -> R<bool> {
        if n.editable {
            let ok: bool = self
                .call(&n.bus, &n.path, "org.a11y.atspi.EditableText", "SetTextContents", &(value,))
                .map_err(call_err)?;
            if !ok {
                return Err(fail("element_action_failed", "The app refused the new text."));
            }
            let back: String = self.call(&n.bus, &n.path, "org.a11y.atspi.Text", "GetText", &(0i32, -1i32)).unwrap_or_default();
            return Ok(back == value);
        }
        if n.value {
            let v: f64 = value.trim().parse().map_err(|_| fail("invalid_value", "This element takes a number."))?;
            let _: () = self
                .call(
                    &n.bus,
                    &n.path,
                    "org.freedesktop.DBus.Properties",
                    "Set",
                    &("org.a11y.atspi.Value", "CurrentValue", zbus::zvariant::Value::from(v)),
                )
                .map_err(call_err)?;
            let back = self
                .prop(&n.bus, &n.path, "org.a11y.atspi.Value", "CurrentValue")
                .ok()
                .and_then(|v| f64::try_from(v).ok());
            return Ok(back.is_some_and(|b| (b - v).abs() < 1e-6));
        }
        Err(err("unsupported_element_action"))
    }
}
