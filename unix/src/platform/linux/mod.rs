//! X11 backend.
//!
//! Follows cua-driver's Linux design (trycua/cua, MIT): the main display is
//! controlled through a second XInput2 master pointer and keyboard, so the
//! user's own pointer and keyboard focus stay where they are; the work screen
//! is a private X server (Xvfb) that apps are started on.
mod keys;

mod atspi;

use super::{Button, Delivery, Element, Mods, Outcome, Platform, Pointer, Screen, WinInfo};
use crate::{img::Image, util::*};
use serde_json::{Value as V, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Child, Command, Stdio},
};
use x11rb::{
    connection::Connection,
    protocol::{
        composite::{self, ConnectionExt as _},
        randr::ConnectionExt as _,
        xinput::{self, ConnectionExt as _},
        xproto::{self, AtomEnum, ConnectionExt as _, EventMask, ImageFormat},
        xtest::ConnectionExt as _,
    },
    rust_connection::{DefaultStream, RustConnection},
    wrapper::ConnectionExt as _,
};

const WORK_BIT: u64 = 1 << 40;
/// Second master devices are named "LiteCUA-<worker pid>", so one left by a
/// worker that died can be recognised and removed.
const MASTER: &str = "LiteCUA";

#[allow(dead_code)]
struct Atoms {
    client_list: u32,
    client_list_stacking: u32,
    net_wm_name: u32,
    net_wm_pid: u32,
    utf8: u32,
    active: u32,
    wm_state: u32,
    window_type: u32,
    type_dock: u32,
    type_desktop: u32,
    hidden: u32,
    net_wm_state: u32,
    close_window: u32,
    wm_protocols: u32,
    ping: u32,
}

struct Display {
    conn: RustConnection,
    root: u32,
    width: u16,
    height: u16,
    atoms: Atoms,
    composite: bool,
    redirected: Vec<u32>,
    /// The keyboard mapping, fetched once and refreshed after a few seconds
    /// or a remap of our own.
    keymap: RefCell<Option<(std::time::Instant, std::sync::Arc<Keymap>)>>,
}

fn x(e: impl std::fmt::Display) -> V {
    fail("x11_error", e.to_string())
}

impl Display {
    fn open(conn: RustConnection, screen: usize) -> R<Self> {
        let s = &conn.setup().roots[screen];
        let (root, width, height) = (s.root, s.width_in_pixels, s.height_in_pixels);
        let a = |n: &str| -> R<u32> { Ok(conn.intern_atom(false, n.as_bytes()).map_err(x)?.reply().map_err(x)?.atom) };
        let atoms = Atoms {
            client_list: a("_NET_CLIENT_LIST")?,
            client_list_stacking: a("_NET_CLIENT_LIST_STACKING")?,
            net_wm_name: a("_NET_WM_NAME")?,
            net_wm_pid: a("_NET_WM_PID")?,
            utf8: a("UTF8_STRING")?,
            active: a("_NET_ACTIVE_WINDOW")?,
            wm_state: a("WM_STATE")?,
            window_type: a("_NET_WM_WINDOW_TYPE")?,
            type_dock: a("_NET_WM_WINDOW_TYPE_DOCK")?,
            type_desktop: a("_NET_WM_WINDOW_TYPE_DESKTOP")?,
            hidden: a("_NET_WM_STATE_HIDDEN")?,
            net_wm_state: a("_NET_WM_STATE")?,
            close_window: a("_NET_CLOSE_WINDOW")?,
            wm_protocols: a("WM_PROTOCOLS")?,
            ping: a("_NET_WM_PING")?,
        };
        let composite = conn
            .composite_query_version(0, 4)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some();
        Ok(Self { conn, root, width, height, atoms, composite, redirected: vec![], keymap: RefCell::new(None) })
    }

    fn prop32(&self, w: u32, prop: u32) -> Vec<u32> {
        self.conn
            .get_property(false, w, prop, AtomEnum::ANY, 0, 4096)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    fn prop_text(&self, w: u32, prop: u32, kind: u32) -> Option<String> {
        let r = self.conn.get_property(false, w, prop, kind, 0, 1024).ok()?.reply().ok()?;
        if r.value.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&r.value).trim_end_matches('\0').to_string())
    }

    /// Top-level client windows, topmost first.
    fn clients(&self) -> Vec<u32> {
        let mut list = self.prop32(self.root, self.atoms.client_list_stacking);
        if list.is_empty() {
            list = self.prop32(self.root, self.atoms.client_list);
        }
        if list.is_empty() {
            // No window manager (a bare work screen): mapped children of the root.
            if let Ok(Ok(tree)) = self.conn.query_tree(self.root).map(|c| c.reply()) {
                for w in tree.children {
                    let Ok(Ok(at)) = self.conn.get_window_attributes(w).map(|c| c.reply()) else { continue };
                    if at.override_redirect || at.map_state != xproto::MapState::VIEWABLE || at.class == xproto::WindowClass::INPUT_ONLY {
                        continue;
                    }
                    list.push(w);
                }
            }
        }
        list.reverse();
        list
    }

    fn info(&self, w: u32, tag: u64, screen: Screen) -> Option<WinInfo> {
        let types = self.prop32(w, self.atoms.window_type);
        if types.iter().any(|t| *t == self.atoms.type_dock || *t == self.atoms.type_desktop) {
            return None;
        }
        let g = self.conn.get_geometry(w).ok()?.reply().ok()?;
        if g.width <= 1 || g.height <= 1 {
            return None;
        }
        let t = self.conn.translate_coordinates(w, self.root, 0, 0).ok()?.reply().ok()?;
        let at = self.conn.get_window_attributes(w).ok()?.reply().ok()?;
        let hidden = self.prop32(w, self.atoms.net_wm_state).contains(&self.atoms.hidden);
        let title = self
            .prop_text(w, self.atoms.net_wm_name, self.atoms.utf8)
            .or_else(|| self.prop_text(w, AtomEnum::WM_NAME.into(), AtomEnum::ANY.into()))
            .unwrap_or_default();
        let pid = self.prop32(w, self.atoms.net_wm_pid).first().copied().unwrap_or(0);
        let class = self
            .prop_text(w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into())
            .and_then(|c| c.split('\0').nth(1).map(str::to_owned));
        let app = class
            .or_else(|| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|c| c.trim().to_owned()))
            .unwrap_or_default();
        Some(WinInfo {
            id: w as u64 | tag,
            pid,
            app,
            title,
            bounds: Rect { x: t.dst_x as i32, y: t.dst_y as i32, w: g.width as i32, h: g.height as i32 },
            on_screen: at.map_state == xproto::MapState::VIEWABLE && !hidden,
            screen,
        })
    }

    fn grab(&mut self, w: u32, width: u16, height: u16) -> R<Image> {
        // A redirected window keeps its full content even when covered.
        let mut drawable = w;
        let mut pixmap = 0;
        if self.composite && w != self.root {
            if !self.redirected.contains(&w)
                && self.conn.composite_redirect_window(w, composite::Redirect::AUTOMATIC).map_err(x).and_then(|c| c.check().map_err(x)).is_ok()
            {
                self.redirected.push(w);
            }
            if let Ok(p) = self.conn.generate_id() {
                if self.conn.composite_name_window_pixmap(w, p).map(|c| c.check().is_ok()).unwrap_or(false) {
                    pixmap = p;
                    drawable = p;
                }
            }
        }
        let reply = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, drawable, 0, 0, width, height, !0)
            .map_err(x)?
            .reply();
        if pixmap != 0 {
            let _ = self.conn.free_pixmap(pixmap);
        }
        let reply = match reply {
            Ok(r) => r,
            Err(_) if drawable != w => self.conn.get_image(ImageFormat::Z_PIXMAP, w, 0, 0, width, height, !0).map_err(x)?.reply().map_err(|_| err("window_not_visible"))?,
            Err(_) => return Err(err("window_not_visible")),
        };
        let stride = reply.data.len() / height.max(1) as usize;
        if reply.depth < 24 || stride < width as usize * 4 {
            return Err(fail("unsupported_depth", format!("X visual depth {} is not supported", reply.depth)));
        }
        Ok(Image::from_bgrx(width as u32, height as u32, stride, &reply.data))
    }

    fn top_level(&self, mut w: u32) -> u32 {
        loop {
            let Ok(Ok(t)) = self.conn.query_tree(w).map(|c| c.reply()) else { return w };
            if t.parent == self.root || t.parent == 0 {
                return w;
            }
            w = t.parent;
        }
    }

    /// The top-level window at a root position.
    fn top_at(&self, x: i32, y: i32) -> Option<u32> {
        let t = self.conn.translate_coordinates(self.root, self.root, x as i16, y as i16).ok()?.reply().ok()?;
        (t.child != 0).then_some(t.child)
    }

    fn active(&self) -> u32 {
        self.prop32(self.root, self.atoms.active).first().copied().unwrap_or(0)
    }

    fn activate(&self, w: u32) {
        let ev = xproto::ClientMessageEvent::new(32, w, self.atoms.active, [2u32, 0, 0, 0, 0]);
        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
        let _ = self.conn.flush();
    }

    fn keymap(&self) -> R<std::sync::Arc<Keymap>> {
        if let Some((at, map)) = self.keymap.borrow().as_ref() {
            if at.elapsed() < std::time::Duration::from_secs(5) {
                return Ok(map.clone());
            }
        }
        let s = self.conn.setup();
        let (min, max) = (s.min_keycode, s.max_keycode);
        let m = self.conn.get_keyboard_mapping(min, max - min + 1).map_err(x)?.reply().map_err(x)?;
        let map = std::sync::Arc::new(Keymap { min, per: m.keysyms_per_keycode as usize, syms: m.keysyms });
        *self.keymap.borrow_mut() = Some((std::time::Instant::now(), map.clone()));
        Ok(map)
    }

    /// Stop redirecting windows we redirected for capture.
    fn unredirect(&mut self) {
        for w in self.redirected.drain(..) {
            let _ = self.conn.composite_unredirect_window(w, composite::Redirect::AUTOMATIC);
        }
        let _ = self.conn.flush();
    }

    /// The primary monitor, or the whole root when RandR does not say.
    fn primary(&self) -> Rect {
        let whole = Rect { x: 0, y: 0, w: self.width as i32, h: self.height as i32 };
        let Some(m) = self.conn.randr_get_monitors(self.root, true).ok().and_then(|c| c.reply().ok()) else { return whole };
        m.monitors
            .iter()
            .find(|m| m.primary)
            .or(m.monitors.first())
            .map(|m| Rect { x: m.x as i32, y: m.y as i32, w: m.width as i32, h: m.height as i32 })
            .filter(|r| r.w > 0 && r.h > 0)
            .unwrap_or(whole)
    }

    /// Wait until `w`'s client has handled everything sent before, using
    /// _NET_WM_PING when the window supports it. Used before a temporary
    /// keymap change is taken back, so the app has read the key with it.
    fn ping(&self, w: u32) {
        let top = self.top_level_client(w);
        if !self.prop32(top, self.atoms.wm_protocols).contains(&self.atoms.ping) {
            sleep_ms(60);
            return;
        }
        let stamp = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(1) & 0x7fff_ffff) as u32 | 1;
        let mask = xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
        if self.conn.change_window_attributes(self.root, &mask).is_err() {
            sleep_ms(60);
            return;
        }
        let ev = xproto::ClientMessageEvent::new(32, top, self.atoms.wm_protocols, [self.atoms.ping, stamp, top, 0, 0]);
        let _ = self.conn.send_event(false, top, EventMask::NO_EVENT, ev);
        let _ = self.conn.flush();
        let until = std::time::Instant::now() + std::time::Duration::from_millis(400);
        'wait: while std::time::Instant::now() < until {
            while let Ok(Some(e)) = self.conn.poll_for_event() {
                if let x11rb::protocol::Event::ClientMessage(m) = e {
                    let d = m.data.as_data32();
                    if m.type_ == self.atoms.wm_protocols && d[0] == self.atoms.ping && d[1] == stamp {
                        break 'wait;
                    }
                }
            }
            sleep_ms(5);
        }
        let none = xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT);
        let _ = self.conn.change_window_attributes(self.root, &none);
        let _ = self.conn.sync();
        while let Ok(Some(_)) = self.conn.poll_for_event() {}
    }

    /// The client window (with WM_PROTOCOLS) for a window or one inside it.
    fn top_level_client(&self, w: u32) -> u32 {
        if !self.prop32(w, self.atoms.wm_protocols).is_empty() {
            return w;
        }
        let top = self.top_level(w);
        if !self.prop32(top, self.atoms.wm_protocols).is_empty() {
            return top;
        }
        w
    }

    /// Ask the window manager to close the window, as alt+F4 would.
    fn close(&self, w: u32) -> R<()> {
        let ev = xproto::ClientMessageEvent::new(32, w, self.atoms.close_window, [0u32, 1, 0, 0, 0]);
        self.conn
            .send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev)
            .map_err(x)?;
        self.conn.flush().map_err(x)?;
        Ok(())
    }

    /// Modifier bits currently set on a keyboard (`device` 0: the core one).
    fn lock_state(&self, conn: &RustConnection, device: u16) -> u32 {
        if device == 0 {
            return conn
                .query_pointer(self.root)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| u16::from(r.mask) as u32)
                .unwrap_or(0);
        }
        conn.xinput_xi_query_pointer(self.root, device)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.mods.effective)
            .unwrap_or(0)
    }
}

struct Keymap {
    min: u8,
    per: usize,
    syms: Vec<u32>,
}

impl Keymap {
    /// The keycode and whether Shift is needed.
    fn find(&self, sym: u32) -> Option<(u8, bool)> {
        for (i, row) in self.syms.chunks(self.per).enumerate() {
            for (level, s) in row.iter().take(2).enumerate() {
                if *s == sym {
                    return Some((self.min + i as u8, level == 1));
                }
            }
        }
        // Lower-case Latin letters are often listed only as the upper-case level.
        None
    }
    fn spare(&self) -> Option<u8> {
        self.syms
            .chunks(self.per)
            .enumerate()
            .rev()
            .find(|(_, row)| row.iter().all(|s| *s == 0))
            .map(|(i, _)| self.min + i as u8)
    }
}

/// Send keysyms through XTest on `conn`. Characters the keymap lacks are put
/// on a spare keycode for the press and taken off again once `target` has
/// read the key.
fn press_syms(d: &Display, conn: &RustConnection, chord: &[u32], target: u32) -> R<()> {
    let map = d.keymap()?;
    let shift = map.find(0xffe1).map(|k| k.0);
    let mut pressed: Vec<u8> = vec![];
    let mut remapped: Option<u8> = None;
    for &sym in chord {
        let (code, need_shift) = match map.find(sym) {
            Some(k) => k,
            None => {
                let spare = remapped.or(map.spare()).ok_or_else(|| fail("no_spare_keycode", "No free keycode to type this character"))?;
                d.conn.change_keyboard_mapping(1, spare, 2, &[sym, sym]).map_err(x)?;
                d.conn.sync().map_err(x)?;
                *d.keymap.borrow_mut() = None;
                sleep_ms(20);
                remapped = Some(spare);
                (spare, false)
            }
        };
        if need_shift && !keys::is_modifier(sym) {
            if let Some(s) = shift.filter(|s| !pressed.contains(s)) {
                conn.xtest_fake_input(xproto::KEY_PRESS_EVENT, s, 0, x11rb::NONE, 0, 0, 0).map_err(x)?;
                pressed.push(s);
            }
        }
        conn.xtest_fake_input(xproto::KEY_PRESS_EVENT, code, 0, x11rb::NONE, 0, 0, 0).map_err(x)?;
        pressed.push(code);
    }
    for code in pressed.iter().rev() {
        conn.xtest_fake_input(xproto::KEY_RELEASE_EVENT, *code, 0, x11rb::NONE, 0, 0, 0).map_err(x)?;
    }
    conn.sync().map_err(x)?;
    if let Some(spare) = remapped {
        d.ping(target);
        let _ = d.conn.change_keyboard_mapping(1, spare, 2, &[0, 0]);
        let _ = d.conn.flush();
        *d.keymap.borrow_mut() = None;
    }
    Ok(())
}

/// Caps Lock inverts typed letters. Turn it off on the keyboard `conn` types
/// with for the duration, and back on after. Returns whether it was on.
fn caps_off(d: &Display, conn: &RustConnection, device: u16) -> bool {
    const LOCK: u32 = 2;
    if d.lock_state(conn, device) & LOCK == 0 {
        return false;
    }
    toggle_caps(d, conn);
    true
}

fn toggle_caps(d: &Display, conn: &RustConnection) {
    if let Some(code) = d.keymap().ok().and_then(|m| m.find(0xffe5)).map(|k| k.0) {
        let _ = conn.xtest_fake_input(xproto::KEY_PRESS_EVENT, code, 0, x11rb::NONE, 0, 0, 0);
        let _ = conn.xtest_fake_input(xproto::KEY_RELEASE_EVENT, code, 0, x11rb::NONE, 0, 0, 0);
        let _ = conn.sync();
    }
}

/// Keysyms for held modifiers.
fn mod_syms(m: Mods) -> R<Vec<u32>> {
    if m.func {
        return Err(fail("unsupported_modifiers", "The fn modifier exists only on macOS."));
    }
    let mut v = vec![];
    if m.shift {
        v.push(0xffe1);
    }
    if m.ctrl {
        v.push(0xffe3);
    }
    if m.alt {
        v.push(0xffe9);
    }
    if m.meta {
        v.push(0xffeb);
    }
    Ok(v)
}

/// Press (or release, in reverse) modifier keys through XTest on `conn`.
fn hold(d: &Display, conn: &RustConnection, syms: &[u32], down: bool) -> R<()> {
    if syms.is_empty() {
        return Ok(());
    }
    let map = d.keymap()?;
    let codes: Vec<u8> = syms.iter().filter_map(|s| map.find(*s).map(|k| k.0)).collect();
    let kind = if down { xproto::KEY_PRESS_EVENT } else { xproto::KEY_RELEASE_EVENT };
    let order: Box<dyn Iterator<Item = &u8>> = if down { Box::new(codes.iter()) } else { Box::new(codes.iter().rev()) };
    for c in order {
        conn.xtest_fake_input(kind, *c, 0, x11rb::NONE, 0, 0, 0).map_err(x)?;
    }
    conn.sync().map_err(x)?;
    Ok(())
}

/// The X state mask of held modifiers, for synthetic events.
fn mod_mask(m: Mods) -> u16 {
    (if m.shift { 1 } else { 0 }) | (if m.ctrl { 4 } else { 0 }) | (if m.alt { 8 } else { 0 }) | (if m.meta { 0x40 } else { 0 })
}

/// Window-manager chords a background keyboard cannot use: the WM grabs
/// them on the core keyboard and acts on the user's active window. Follows
/// cua's classification.
enum WmChord {
    Close,
    Unavailable,
}

fn wm_chord(chord: &[u32]) -> Option<WmChord> {
    let has = |a: &[u32]| chord.iter().any(|s| a.contains(s));
    let alt = has(&[0xffe9, 0xffea]);
    let ctrl = has(&[0xffe3, 0xffe4]);
    let shift = has(&[0xffe1, 0xffe2]);
    let sup = has(&[0xffeb, 0xffec, 0xffe7, 0xffe8, 0xffed, 0xffee]);
    let key = chord.iter().copied().find(|s| !keys::is_modifier(*s));
    if sup || (alt && ctrl) {
        return Some(WmChord::Unavailable);
    }
    if alt && key == Some(0xffc1) {
        return Some(WmChord::Close);
    }
    // tab, F5, F7, F8, F10, space, escape
    if alt && !shift && key.is_some_and(|k| [0xff09, 0xffc2, 0xffc4, 0xffc5, 0xffc7, 0x20, 0xff1b].contains(&k)) {
        return Some(WmChord::Unavailable);
    }
    if alt && shift && key == Some(0xff09) {
        return Some(WmChord::Unavailable);
    }
    None
}

/// Toolkits that drop synthetic (XSendEvent) input, from cua's list: GTK3/4
/// read XInput2 and ignore `send_event` core events; Chromium filters them.
fn drops_synthetic(pid: u32) -> Option<&'static str> {
    use std::io::Read;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    if ["chrome", "chromium", "chromium-browser", "electron", "code", "firefox", "firefox-bin"].contains(&exe.as_str()) {
        return Some(if exe.starts_with("firefox") { "Firefox" } else { "Chromium" });
    }
    let mut maps = String::new();
    std::fs::File::open(format!("/proc/{pid}/maps")).ok()?.take(8 << 20).read_to_string(&mut maps).ok()?;
    if maps.contains("libgtk-4.so") {
        Some("GTK4")
    } else if maps.contains("libgtk-3.so") {
        Some("GTK3")
    } else if maps.contains("libQt6Gui.so") {
        Some("Qt6")
    } else if maps.contains("libcef.so") || maps.contains("libelectron") {
        Some("Chromium")
    } else if maps.contains("libvclplug_gtk3") || maps.contains("libvclplug_kf") || maps.contains("libvclplug_qt") {
        Some("LibreOffice")
    } else {
        None
    }
}

fn button_code(b: Button) -> u8 {
    match b {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    }
}

/// Pointer input through XTest on `conn` at root coordinates.
fn pointer_xtest(conn: &RustConnection, root: u32, px0: i32, py0: i32, p: &Pointer) -> R<()> {
    let xerr = |e: x11rb::errors::ConnectionError| x(e);
    let serr = |e: x11rb::errors::ReplyError| x(e);
    let motion = |px: i32, py: i32| conn.xtest_fake_input(xproto::MOTION_NOTIFY_EVENT, 0, 0, root, px as i16, py as i16, 0).map_err(xerr);
    let btn = |code: u8, down: bool| {
        conn.xtest_fake_input(if down { xproto::BUTTON_PRESS_EVENT } else { xproto::BUTTON_RELEASE_EVENT }, code, 0, root, 0, 0, 0).map_err(xerr)
    };
    motion(px0, py0)?;
    conn.sync().map_err(serr)?;
    sleep_ms(15);
    match p {
        Pointer::Move => {}
        Pointer::Click { button, count } => {
            for i in 0..*count {
                // Toolkits that track press state per frame (GPUI, Electron)
                // drop a press and release that arrive in one batch.
                btn(button_code(*button), true)?;
                conn.sync().map_err(serr)?;
                sleep_ms(30);
                btn(button_code(*button), false)?;
                conn.sync().map_err(serr)?;
                if i + 1 < *count {
                    sleep_ms(60);
                }
            }
        }
        Pointer::Scroll { dx, dy } => {
            let (code, n) = if *dy > 0 { (4, *dy) } else if *dy < 0 { (5, -*dy) } else if *dx < 0 { (6, -*dx) } else { (7, *dx) };
            for _ in 0..n {
                btn(code, true)?;
                btn(code, false)?;
            }
        }
        Pointer::Drag { .. } => unreachable!(),
    }
    conn.sync().map_err(serr)?;
    Ok(())
}

fn drag_xtest(conn: &RustConnection, root: u32, pts: &[(i32, i32)], button: Button) -> R<()> {
    let code = button_code(button);
    let (sx, sy) = pts[0];
    conn.xtest_fake_input(xproto::MOTION_NOTIFY_EVENT, 0, 0, root, sx as i16, sy as i16, 0).map_err(x)?;
    conn.xtest_fake_input(xproto::BUTTON_PRESS_EVENT, code, 0, root, 0, 0, 0).map_err(x)?;
    conn.sync().map_err(x)?;
    for w in pts.windows(2) {
        let ((ax, ay), (bx, by)) = (w[0], w[1]);
        let steps = (((bx - ax).pow(2) + (by - ay).pow(2)) as f64).sqrt().div_euclid(12.).clamp(1., 60.) as i32;
        for s in 1..=steps {
            let px = ax + (bx - ax) * s / steps;
            let py = ay + (by - ay) * s / steps;
            conn.xtest_fake_input(xproto::MOTION_NOTIFY_EVENT, 0, 0, root, px as i16, py as i16, 0).map_err(x)?;
            conn.sync().map_err(x)?;
            sleep_ms(8);
        }
    }
    conn.xtest_fake_input(xproto::BUTTON_RELEASE_EVENT, code, 0, root, 0, 0, 0).map_err(x)?;
    conn.sync().map_err(x)?;
    Ok(())
}

/// A second master pointer and keyboard on the main display (MPX).
struct Mpx {
    conn: RustConnection,
    pointer: u16,
    keyboard: u16,
}

fn find_master(conn: &RustConnection, name: &str) -> Option<(u16, u16)> {
    let r = conn.xinput_xi_query_device(xinput::Device::ALL_MASTER).ok()?.reply().ok()?;
    let name = format!("{name} pointer");
    let p = r.infos.iter().find(|i| i.type_ == xinput::DeviceType::MASTER_POINTER && i.name == name.as_bytes())?;
    Some((p.deviceid, p.attachment))
}

fn remove_master(conn: &RustConnection, pointer: u16) {
    let change = xinput::HierarchyChange {
        len: 3,
        data: xinput::HierarchyChangeData::RemoveMaster(xinput::HierarchyChangeDataRemoveMaster {
            deviceid: pointer,
            return_mode: xinput::ChangeMode::ATTACH,
            return_pointer: 2,
            return_keyboard: 3,
        }),
    };
    let _ = conn.xinput_xi_change_hierarchy(&[change]).map(|c| c.check());
    let _ = conn.flush();
}

/// Remove second masters whose worker is gone (and the unnamed one older
/// versions left).
fn reclaim_masters(conn: &RustConnection) {
    let Some(r) = conn.xinput_xi_query_device(xinput::Device::ALL_MASTER).ok().and_then(|c| c.reply().ok()) else { return };
    for i in r.infos.iter().filter(|i| i.type_ == xinput::DeviceType::MASTER_POINTER) {
        let name = String::from_utf8_lossy(&i.name);
        let Some(base) = name.strip_suffix(" pointer") else { continue };
        let stale = if base == MASTER {
            true
        } else if let Some(pid) = base.strip_prefix(&format!("{MASTER}-")).and_then(|p| p.parse::<i32>().ok()) {
            pid != std::process::id() as i32 && unsafe { libc::kill(pid, 0) } != 0
        } else {
            false
        };
        if stale {
            remove_master(conn, i.deviceid);
        }
    }
}

impl Mpx {
    fn open(display: &str) -> R<Self> {
        let (conn, _) = x11rb::connect(Some(display)).map_err(x)?;
        let v = conn.xinput_xi_query_version(2, 2).map_err(x)?.reply().map_err(|_| fail("mpx_unavailable", "XInput2 is not available"))?;
        if (v.major_version, v.minor_version) < (2, 0) {
            return Err(fail("mpx_unavailable", "XInput 2 is required"));
        }
        reclaim_masters(&conn);
        let own = format!("{MASTER}-{}", std::process::id());
        let (pointer, keyboard) = match find_master(&conn, &own) {
            Some(ids) => ids,
            None => {
                let name = own.as_bytes().to_vec();
                let len = (8 + (name.len() + 3) / 4 * 4) / 4;
                let change = xinput::HierarchyChange {
                    len: len as u16,
                    data: xinput::HierarchyChangeData::AddMaster(xinput::HierarchyChangeDataAddMaster { send_core: true, enable: true, name }),
                };
                conn.xinput_xi_change_hierarchy(&[change]).map_err(x)?.check().map_err(|e| fail("mpx_unavailable", e.to_string()))?;
                find_master(&conn, &own).ok_or_else(|| fail("mpx_unavailable", "The second pointer did not appear"))?
            }
        };
        // Core XTest input from this connection now goes to the second pair.
        conn.xinput_xi_set_client_pointer(x11rb::NONE, pointer).map_err(x)?.check().map_err(x)?;
        Ok(Self { conn, pointer, keyboard })
    }

    fn park(&self, root: u32, w: u16, h: u16) {
        let _ = self.conn.xinput_xi_warp_pointer(x11rb::NONE, root, 0, 0, 0, 0, ((w as i32 - 1) << 16) as i32, ((h as i32 - 1) << 16) as i32, self.pointer);
        let _ = self.conn.flush();
    }
}

impl Drop for Mpx {
    /// The second cursor goes away with the run.
    fn drop(&mut self) {
        remove_master(&self.conn, self.pointer);
    }
}

struct Work {
    xvfb: Child,
    wm: Option<Child>,
    number: u32,
    auth: PathBuf,
    display: Display,
}

impl Drop for Work {
    fn drop(&mut self) {
        if let Some(wm) = self.wm.as_mut() {
            stop_child(wm);
        }
        stop_child(&mut self.xvfb);
        let _ = std::fs::remove_file(&self.auth);
    }
}

/// SIGTERM first so Xvfb removes its lock file and socket.
fn stop_child(c: &mut Child) {
    unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
    for _ in 0..40 {
        if matches!(c.try_wait(), Ok(Some(_))) {
            return;
        }
        sleep_ms(25);
    }
    let _ = c.kill();
    let _ = c.wait();
}

pub struct Linux {
    main_name: Option<String>,
    main: Option<Display>,
    mpx: Option<Mpx>,
    mpx_error: Option<String>,
    work: Option<Work>,
    wayland: bool,
    /// Accessibility elements from the latest snapshot of each window.
    handles: HashMap<u64, Vec<atspi::Node>>,
    a11y: Option<atspi::Bus>,
    a11y_error: Option<String>,
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|d| PathBuf::from(d).join(name))
        .find(|p| p.is_file())
}

fn xauth_entry(cookie: &[u8]) -> Vec<u8> {
    // FamilyWild matches any address, so the file works for this display alone.
    let mut out = vec![];
    let mut field = |b: &[u8]| {
        out.extend_from_slice(&(b.len() as u16).to_be_bytes());
        out.extend_from_slice(b);
    };
    let mut head = vec![];
    head.extend_from_slice(&0xffffu16.to_be_bytes());
    field(b"");
    field(b"");
    field(b"MIT-MAGIC-COOKIE-1");
    field(cookie);
    head.extend_from_slice(&out);
    head
}

impl Linux {
    pub fn new() -> Self {
        let wayland = std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s == "wayland") || std::env::var_os("WAYLAND_DISPLAY").is_some();
        let main_name = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty());
        let main = main_name.as_deref().and_then(|d| x11rb::connect(Some(d)).ok()).and_then(|(c, s)| Display::open(c, s).ok());
        Self { main_name, main, mpx: None, mpx_error: None, work: None, wayland, handles: HashMap::new(), a11y: None, a11y_error: None }
    }

    fn split(&self, id: u64) -> (Screen, u32) {
        if id & WORK_BIT != 0 { (Screen::Work, (id & 0xffff_ffff) as u32) } else { (Screen::Main, id as u32) }
    }

    fn display(&mut self, s: Screen) -> R<&mut Display> {
        match s {
            Screen::Main => self.main.as_mut().ok_or_else(|| fail("no_display", "No X11 display. Set DISPLAY, or use the work screen.")),
            Screen::Work => self.work.as_mut().map(|w| &mut w.display).ok_or_else(|| err("work_display_unavailable")),
        }
    }

    fn mpx(&mut self) -> R<&Mpx> {
        // Under Wayland the main display is XWayland: X11 apps (the only ones
        // listed) take the X route, as with cua. LITECUA_NO_XWAYLAND opts out.
        if self.wayland && std::env::var_os("LITECUA_NO_XWAYLAND").is_some() {
            return Err(err("wayland_main_unsupported"));
        }
        if self.mpx.is_none() {
            let name = self.main_name.clone().ok_or_else(|| fail("no_display", "No X11 display"))?;
            match Mpx::open(&name) {
                Ok(m) => self.mpx = Some(m),
                Err(e) => {
                    self.mpx_error = Some(text(&e, "message").to_owned());
                    return Err(e);
                }
            }
        }
        Ok(self.mpx.as_ref().unwrap())
    }

    fn work_size() -> (u32, u32) {
        std::env::var("LITECUA_WORK_SIZE")
            .ok()
            .and_then(|s| s.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
            .filter(|(w, h): &(u32, u32)| (320..=7680).contains(w) && (240..=4320).contains(h))
            .unwrap_or((1440, 900))
    }

    fn start_work(&mut self) -> R<()> {
        let xvfb = which("Xvfb").ok_or_else(|| fail("work_display_unavailable", "Xvfb is not installed. Install it (for example `sudo apt install xvfb`) to use the work screen."))?;
        let (w, h) = Self::work_size();
        let number = (90..190)
            .find(|n| !PathBuf::from(format!("/tmp/.X{n}-lock")).exists() && !PathBuf::from(format!("/tmp/.X11-unix/X{n}")).exists())
            .ok_or_else(|| err("work_display_unavailable"))?;
        let cookie: Vec<u8> = (0..16).map(|i| u8::from_str_radix(&random_hex(16)[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect();
        let auth = crate::ipc::dir().join(format!("work-{number}.xauth"));
        {
            use std::os::unix::fs::OpenOptionsExt;
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&auth).map_err(sys)?;
            f.write_all(&xauth_entry(&cookie)).map_err(sys)?;
        }
        let mut child = Command::new(xvfb)
            .args([format!(":{number}"), "-screen".into(), "0".into(), format!("{w}x{h}x24"), "-auth".into(), auth.display().to_string(), "-nolisten".into(), "tcp".into(), "+extension".into(), "Composite".into(), "-dpi".into(), "96".into()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(sys)?;
        let sock = format!("/tmp/.X11-unix/X{number}");
        let mut conn = None;
        for _ in 0..100 {
            if let Ok(Some(_)) = child.try_wait() {
                break;
            }
            if let Ok(s) = UnixStream::connect(&sock) {
                if let Ok((stream, _)) = DefaultStream::from_unix_stream(s) {
                    if let Ok(c) = RustConnection::connect_to_stream_with_auth_info(stream, 0, b"MIT-MAGIC-COOKIE-1".to_vec(), cookie.clone()) {
                        conn = Some(c);
                        break;
                    }
                }
            }
            sleep_ms(50);
        }
        let Some(conn) = conn else {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&auth);
            return Err(fail("work_display_unavailable", "Xvfb did not start"));
        };
        let display = Display::open(conn, 0)?;
        let env = [("DISPLAY".to_string(), format!(":{number}")), ("XAUTHORITY".to_string(), auth.display().to_string())];
        // A window manager gives dialogs and menus their usual behaviour.
        let wm = ["openbox", "xfwm4", "metacity", "fluxbox", "twm"]
            .iter()
            .filter(|_| std::env::var("LITECUA_WORK_WM").as_deref() != Ok("none"))
            .find_map(|n| which(n))
            .and_then(|p| {
                let mut c = Command::new(p);
                c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).env_remove("WAYLAND_DISPLAY");
                for (k, v) in &env {
                    c.env(k, v);
                }
                c.spawn().ok()
            });
        self.work = Some(Work { xvfb: child, wm, number, auth, display });
        sleep_ms(150);
        Ok(())
    }

    fn work_info(&self) -> V {
        match &self.work {
            Some(w) => json!({"active":true,"kind":"xvfb","display":format!(":{}",w.number),"width":w.display.width,"height":w.display.height,
                "window_manager":w.wm.is_some()}),
            None => json!({"active":false,"kind":"xvfb","available":which("Xvfb").is_some()}),
        }
    }

    fn foreground(&mut self, s: Screen, xid: u32) -> R<()> {
        let d = self.display(s)?;
        let top = d.top_level(xid);
        if s == Screen::Work {
            let _ = d.conn.configure_window(top, &xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE));
        } else {
            d.activate(xid);
        }
        let _ = d.conn.set_input_focus(xproto::InputFocus::PARENT, xid, x11rb::CURRENT_TIME);
        d.conn.sync().map_err(x)?;
        sleep_ms(60);
        Ok(())
    }

    /// For a covered window on the main screen: synthetic events sent to it.
    fn send_click(&mut self, xid: u32, lx: i32, ly: i32, b: Button, count: u32, mods: Mods) -> R<()> {
        let d = self.display(Screen::Main)?;
        let root = d.root;
        let t = d.conn.translate_coordinates(xid, root, lx as i16, ly as i16).map_err(x)?.reply().map_err(x)?;
        for _ in 0..count {
            for down in [true, false] {
                let ev = xproto::ButtonPressEvent {
                    response_type: if down { xproto::BUTTON_PRESS_EVENT } else { xproto::BUTTON_RELEASE_EVENT },
                    detail: button_code(b),
                    sequence: 0,
                    time: x11rb::CURRENT_TIME,
                    root,
                    event: xid,
                    child: x11rb::NONE,
                    root_x: t.dst_x,
                    root_y: t.dst_y,
                    event_x: lx as i16,
                    event_y: ly as i16,
                    state: xproto::KeyButMask::from(
                        mod_mask(mods)
                            | if down {
                                0
                            } else {
                                match b {
                                    Button::Left => 0x100,
                                    Button::Middle => 0x200,
                                    Button::Right => 0x400,
                                }
                            },
                    ),
                    same_screen: true,
                };
                d.conn.send_event(true, xid, if down { EventMask::BUTTON_PRESS } else { EventMask::BUTTON_RELEASE }, ev).map_err(x)?;
            }
        }
        d.conn.sync().map_err(x)?;
        Ok(())
    }
}

impl Platform for Linux {
    fn name(&self) -> &'static str {
        "linux"
    }

    fn describe(&mut self) -> V {
        json!({"platform":"linux","session":if self.wayland{"wayland"}else{"x11"},"main_display":self.main_name,
            "main_connected":self.main.is_some(),
            "background_input":if self.wayland && std::env::var_os("LITECUA_NO_XWAYLAND").is_some(){"unavailable"}else if self.mpx.is_some(){"second_pointer"}else{"second_pointer (opens on first use)"},
            "background_error":self.mpx_error,"work_screen":self.work_info(),
            "xwayland":self.wayland,"elements":"at-spi","elements_error":self.a11y_error})
    }

    fn windows(&mut self) -> R<Vec<WinInfo>> {
        let mut out = vec![];
        if let Some(w) = &self.work {
            for c in w.display.clients() {
                out.extend(w.display.info(c, WORK_BIT, Screen::Work));
            }
        }
        if let Some(d) = &self.main {
            for c in d.clients() {
                out.extend(d.info(c, 0, Screen::Main));
            }
        }
        if self.main.is_none() && self.work.is_none() {
            return Err(fail("no_display", "No X11 display. Set DISPLAY, or open the work screen."));
        }
        Ok(out)
    }

    fn window(&mut self, id: u64) -> R<WinInfo> {
        let (s, xid) = self.split(id);
        let tag = if s == Screen::Work { WORK_BIT } else { 0 };
        let d = self.display(s).map_err(|_| err("target_changed"))?;
        d.info(xid, tag, s).ok_or_else(|| err("target_changed"))
    }

    fn capture_window(&mut self, id: u64) -> R<Image> {
        let w = self.window(id)?;
        if !w.on_screen {
            return Err(fail("window_minimized", "The window is minimized or hidden. Restore it first."));
        }
        let (s, xid) = self.split(id);
        let d = self.display(s)?;
        d.grab(xid, w.bounds.w as u16, w.bounds.h as u16)
    }

    fn capture_screen(&mut self, s: Screen) -> R<(Image, Rect)> {
        let d = self.display(s)?;
        let (root, w, h) = (d.root, d.width, d.height);
        let whole = d.grab(root, w, h)?;
        // The main screen is the primary monitor, as the reply's scope says.
        let area = if s == Screen::Main { d.primary() } else { Rect { x: 0, y: 0, w: w as i32, h: h as i32 } };
        if area.x == 0 && area.y == 0 && area.w == w as i32 && area.h == h as i32 {
            return Ok((whole, area));
        }
        Ok((whole.crop(area.x.max(0) as u32, area.y.max(0) as u32, area.w as u32, area.h as u32), area))
    }

    fn work_open(&mut self) -> R<V> {
        if let Some(w) = self.work.as_mut() {
            if matches!(w.xvfb.try_wait(), Ok(None)) {
                return Ok(self.work_info());
            }
            self.work = None;
        }
        self.start_work()?;
        Ok(self.work_info())
    }

    fn work_close(&mut self) -> R<()> {
        self.work = None;
        Ok(())
    }

    fn work_active(&self) -> bool {
        self.work.is_some()
    }

    fn work_apps(&mut self) -> Vec<WinInfo> {
        let Some(w) = &self.work else { return vec![] };
        w.display.clients().into_iter().filter_map(|c| w.display.info(c, WORK_BIT, Screen::Work)).collect()
    }

    fn park(&mut self, _id: u64) -> R<()> {
        // X11 windows cannot move between X servers.
        Err(fail("not_on_work_screen", "This window is on your screen. Only programs started on the work screen can be used there."))
    }

    fn can_park(&self) -> bool {
        false
    }

    fn ready(&mut self, w: &WinInfo) -> R<()> {
        if !w.on_screen {
            return Err(fail("window_minimized", "The window is minimized or hidden. Restore it first (bring_to_front)."));
        }
        Ok(())
    }

    fn unpark_all(&mut self) {}

    fn pointer(&mut self, w: &WinInfo, lx: f64, ly: f64, p: &Pointer, mods: Mods, d: Delivery) -> R<Outcome> {
        let held = mod_syms(mods)?;
        let (s, xid) = self.split(w.id);
        let (rx, ry) = (w.bounds.x + lx.round() as i32, w.bounds.y + ly.round() as i32);
        let pts: Vec<(i32, i32)> = match p {
            Pointer::Drag { points, .. } => points.iter().map(|(a, b)| (w.bounds.x + a.round() as i32, w.bounds.y + b.round() as i32)).collect(),
            _ => vec![],
        };
        if s == Screen::Work || d == Delivery::Foreground {
            if d == Delivery::Foreground || matches!(p, Pointer::Click { .. } | Pointer::Drag { .. }) {
                self.foreground(s, xid)?;
            }
            let disp = self.display(s)?;
            let root = disp.root;
            hold(disp, &disp.conn, &held, true)?;
            let done = match p {
                Pointer::Drag { button, .. } => drag_xtest(&disp.conn, root, &pts, *button),
                _ => pointer_xtest(&disp.conn, root, rx, ry, p),
            };
            hold(disp, &disp.conn, &held, false)?;
            done?;
            return Ok(Outcome { route: if s == Screen::Work { "work_screen" } else { "foreground" }, verified: false });
        }
        // Main screen, in the background: the second pointer, when the target
        // is what lies under it; otherwise synthetic events to the window.
        let (covered, root, before, sw, sh) = {
            let disp = self.display(Screen::Main)?;
            let top = disp.top_level(xid);
            let covered = pts.iter().copied().chain([(rx, ry)]).any(|(a, b)| disp.top_at(a, b) != Some(top));
            (covered, disp.root, disp.active(), disp.width, disp.height)
        };
        if covered {
            // Synthetic events reach only toolkits that accept them; for the
            // rest say so instead of reporting a click that did nothing.
            if let Some(kit) = drops_synthetic(w.pid) {
                return Err(fail(
                    "window_covered",
                    &format!("Another window covers this point and {kit} apps ignore input sent to covered windows. Use bring_to_front, or delivery_mode foreground."),
                ));
            }
            return match p {
                Pointer::Click { button, count } => {
                    self.send_click(xid, lx.round() as i32, ly.round() as i32, *button, *count, mods)?;
                    Ok(Outcome { route: "send_event", verified: false })
                }
                _ => Err(fail("window_covered", "Another window covers this point. Use delivery_mode foreground, or bring the window to the front first.")),
            };
        }
        self.mpx()?;
        let disp = self.main.as_ref().ok_or_else(|| err("target_changed"))?;
        let mpx = self.mpx.as_ref().unwrap();
        if !held.is_empty() {
            // Modifiers go to the second keyboard, which the second pointer's
            // events take their state from.
            mpx.conn.xinput_xi_set_focus(xid, x11rb::CURRENT_TIME, mpx.keyboard).map_err(x)?.check().map_err(|e| fail("focus_failed", e.to_string()))?;
        }
        hold(disp, &mpx.conn, &held, true)?;
        let done = match p {
            Pointer::Drag { button, .. } => drag_xtest(&mpx.conn, root, &pts, *button),
            _ => pointer_xtest(&mpx.conn, root, rx, ry, p),
        };
        hold(disp, &mpx.conn, &held, false)?;
        done?;
        mpx.park(root, sw, sh);
        // A click-to-focus window manager may move the user's focus; give it back.
        sleep_ms(40);
        let disp = self.display(Screen::Main)?;
        let after = disp.active();
        if before != 0 && after != before && disp.top_level(after) != disp.top_level(before) {
            disp.activate(before);
        }
        Ok(Outcome { route: "second_pointer", verified: false })
    }

    fn key(&mut self, w: &WinInfo, names: &[String], d: Delivery) -> R<Outcome> {
        let syms: Vec<u32> = names.iter().map(|n| keys::named(n).ok_or_else(|| err("invalid_key"))).collect::<R<_>>()?;
        let (s, xid) = self.split(w.id);
        if s == Screen::Main && d == Delivery::Background {
            match wm_chord(&syms) {
                Some(WmChord::Close) => {
                    let disp = self.display(Screen::Main)?;
                    let top = disp.top_level_client(xid);
                    disp.close(top)?;
                    for _ in 0..20 {
                        sleep_ms(100);
                        if self.main.as_ref().and_then(|m| m.info(xid, 0, Screen::Main)).is_none_or(|i| !i.on_screen) {
                            return Ok(Outcome { route: "close_window", verified: true });
                        }
                    }
                    return Ok(Outcome { route: "close_window", verified: false });
                }
                Some(WmChord::Unavailable) => {
                    return Err(fail(
                        "wm_chord_unavailable",
                        &format!("{} is a window-manager shortcut. In the background it would act on the user's own window, so it was not sent. Use list_windows / bring_to_front to switch windows, alt+F4 to close this one, or delivery_mode foreground.", names.join("+")),
                    ));
                }
                None => {}
            }
        }
        self.keys(w, &[syms], d)
    }

    fn type_text(&mut self, w: &WinInfo, t: &str, d: Delivery) -> R<Outcome> {
        let chords: Vec<Vec<u32>> = t.chars().filter(|c| *c != '\r').map(|c| vec![keys::char_keysym(c)]).collect();
        self.keys(w, &chords, d)
    }

    fn raise(&mut self, w: &WinInfo) -> R<bool> {
        let (s, xid) = self.split(w.id);
        self.foreground(s, xid)?;
        let d = self.display(s)?;
        if s == Screen::Work {
            let top = d.top_level(xid);
            let above = d.conn.query_tree(d.root).ok().and_then(|c| c.reply().ok()).and_then(|t| {
                t.children.iter().rev().find(|c| {
                    d.conn.get_window_attributes(**c).ok().and_then(|a| a.reply().ok()).is_some_and(|a| a.map_state == xproto::MapState::VIEWABLE && !a.override_redirect)
                }).copied()
            });
            return Ok(above == Some(top));
        }
        for _ in 0..10 {
            let a = d.active();
            if a != 0 && (a == xid || d.top_level(a) == d.top_level(xid)) {
                return Ok(true);
            }
            sleep_ms(50);
        }
        Ok(false)
    }

    fn release_devices(&mut self) {
        // Removing the second master takes its cursor off the screen.
        self.mpx = None;
        if let Some(d) = self.main.as_mut() {
            d.unredirect();
        }
        if let Some(w) = self.work.as_mut() {
            w.display.unredirect();
        }
        self.handles.clear();
    }

    fn elements(&mut self, w: &WinInfo, max: usize) -> R<Vec<Element>> {
        if self.a11y.is_none() {
            let env = if w.screen == Screen::Work { self.work_env() } else { vec![] };
            match atspi::Bus::connect(&env) {
                Ok(b) => self.a11y = Some(b),
                Err(e) => {
                    self.a11y_error = Some(text(&e, "message").to_owned());
                    return Err(e);
                }
            }
        }
        let bus = self.a11y.as_mut().unwrap();
        let (nodes, out) = match bus.snapshot(w, max) {
            Ok(r) => r,
            Err(e) => {
                // The bus may have gone away (session restart); reconnect next time.
                if text(&e, "error") == "a11y_unavailable" {
                    self.a11y = None;
                }
                return Err(e);
            }
        };
        self.handles.insert(w.id, nodes);
        Ok(out)
    }

    fn press(&mut self, w: &WinInfo, e: &Element) -> R<Outcome> {
        let node = self.handles.get(&w.id).and_then(|v| v.get(e.handle)).cloned().ok_or_else(|| err("stale_element"))?;
        let bus = self.a11y.as_mut().ok_or_else(|| err("stale_element"))?;
        bus.press(&node)?;
        Ok(Outcome { route: "accessibility", verified: true })
    }

    fn set_value(&mut self, w: &WinInfo, e: &Element, value: &str) -> R<Outcome> {
        let node = self.handles.get(&w.id).and_then(|v| v.get(e.handle)).cloned().ok_or_else(|| err("stale_element"))?;
        let bus = self.a11y.as_mut().ok_or_else(|| err("stale_element"))?;
        let verified = bus.set_value(&node, value)?;
        Ok(Outcome { route: "accessibility", verified })
    }

    fn work_env(&self) -> Vec<(String, String)> {
        match &self.work {
            Some(w) => vec![("DISPLAY".into(), format!(":{}", w.number)), ("XAUTHORITY".into(), w.auth.display().to_string())],
            None => vec![],
        }
    }
}

impl Linux {
    fn keys(&mut self, w: &WinInfo, chords: &[Vec<u32>], d: Delivery) -> R<Outcome> {
        let (s, xid) = self.split(w.id);
        let letters = chords.iter().flatten().any(|s| char::from_u32(*s).is_some_and(|c| c.is_alphabetic()));
        if s == Screen::Work || d == Delivery::Foreground {
            self.foreground(s, xid)?;
            let disp = self.display(s)?;
            let caps = letters && caps_off(disp, &disp.conn, 0);
            let mut done = Ok(());
            for c in chords {
                done = press_syms(disp, &disp.conn, c, xid);
                if done.is_err() {
                    break;
                }
                sleep_ms(4);
            }
            if caps {
                toggle_caps(disp, &disp.conn);
            }
            done?;
            return Ok(Outcome { route: if s == Screen::Work { "work_screen" } else { "foreground" }, verified: false });
        }
        self.mpx()?;
        let disp = self.main.as_ref().ok_or_else(|| err("target_changed"))?;
        let mpx = self.mpx.as_ref().unwrap();
        mpx.conn.xinput_xi_set_focus(xid, x11rb::CURRENT_TIME, mpx.keyboard).map_err(x)?.check().map_err(|e| fail("focus_failed", e.to_string()))?;
        let caps = letters && caps_off(disp, &mpx.conn, mpx.keyboard);
        let mut done = Ok(());
        for c in chords {
            done = press_syms(disp, &mpx.conn, c, xid);
            if done.is_err() {
                break;
            }
            sleep_ms(4);
        }
        if caps {
            toggle_caps(disp, &mpx.conn);
        }
        done?;
        Ok(Outcome { route: "second_keyboard", verified: false })
    }
}
