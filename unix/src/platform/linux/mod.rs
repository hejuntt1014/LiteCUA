//! X11 backend.
//!
//! Follows cua-driver's Linux design (trycua/cua, MIT): the main display is
//! controlled through a second XInput2 master pointer and keyboard, so the
//! user's own pointer and keyboard focus stay where they are; the work screen
//! is a private X server (Xvfb) that apps are started on.
mod keys;

use super::{Button, Delivery, Outcome, Platform, Pointer, Screen, WinInfo};
use crate::{img::Image, util::*};
use serde_json::{Value as V, json};
use std::{
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Child, Command, Stdio},
};
use x11rb::{
    connection::Connection,
    protocol::{
        composite::{self, ConnectionExt as _},
        xinput::{self, ConnectionExt as _},
        xproto::{self, AtomEnum, ConnectionExt as _, EventMask, ImageFormat},
        xtest::ConnectionExt as _,
    },
    rust_connection::{DefaultStream, RustConnection},
    wrapper::ConnectionExt as _,
};

const WORK_BIT: u64 = 1 << 40;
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
}

struct Display {
    conn: RustConnection,
    root: u32,
    width: u16,
    height: u16,
    atoms: Atoms,
    composite: bool,
    redirected: Vec<u32>,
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
        };
        let composite = conn
            .composite_query_version(0, 4)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some();
        Ok(Self { conn, root, width, height, atoms, composite, redirected: vec![] })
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
            if !self.redirected.contains(&w) {
                if self.conn.composite_redirect_window(w, composite::Redirect::AUTOMATIC).map(|c| c.check()).is_ok() {
                    self.redirected.push(w);
                }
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

    fn keymap(&self) -> R<Keymap> {
        let s = self.conn.setup();
        let (min, max) = (s.min_keycode, s.max_keycode);
        let m = self.conn.get_keyboard_mapping(min, max - min + 1).map_err(x)?.reply().map_err(x)?;
        Ok(Keymap { min, per: m.keysyms_per_keycode as usize, syms: m.keysyms })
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
/// on a spare keycode for the press and taken off again.
fn press_syms(d: &Display, conn: &RustConnection, chord: &[u32]) -> R<()> {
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
        sleep_ms(20);
        let _ = d.conn.change_keyboard_mapping(1, spare, 2, &[0, 0]);
        let _ = d.conn.flush();
    }
    Ok(())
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

fn find_master(conn: &RustConnection) -> Option<(u16, u16)> {
    let r = conn.xinput_xi_query_device(xinput::Device::ALL_MASTER).ok()?.reply().ok()?;
    let name = format!("{MASTER} pointer");
    let p = r.infos.iter().find(|i| i.type_ == xinput::DeviceType::MASTER_POINTER && i.name == name.as_bytes())?;
    Some((p.deviceid, p.attachment))
}

impl Mpx {
    fn open(display: &str) -> R<Self> {
        let (conn, _) = x11rb::connect(Some(display)).map_err(x)?;
        let v = conn.xinput_xi_query_version(2, 2).map_err(x)?.reply().map_err(|_| fail("mpx_unavailable", "XInput2 is not available"))?;
        if (v.major_version, v.minor_version) < (2, 0) {
            return Err(fail("mpx_unavailable", "XInput 2 is required"));
        }
        let (pointer, keyboard) = match find_master(&conn) {
            Some(ids) => ids,
            None => {
                let name = MASTER.as_bytes().to_vec();
                let len = (8 + (name.len() + 3) / 4 * 4) / 4;
                let change = xinput::HierarchyChange {
                    len: len as u16,
                    data: xinput::HierarchyChangeData::AddMaster(xinput::HierarchyChangeDataAddMaster { send_core: true, enable: true, name }),
                };
                conn.xinput_xi_change_hierarchy(&[change]).map_err(x)?.check().map_err(|e| fail("mpx_unavailable", e.to_string()))?;
                find_master(&conn).ok_or_else(|| fail("mpx_unavailable", "The second pointer did not appear"))?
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
        Self { main_name, main, mpx: None, mpx_error: None, work: None, wayland }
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
        if self.wayland && std::env::var_os("LITECUA_ALLOW_XWAYLAND").is_none() {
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
    fn send_click(&mut self, xid: u32, lx: i32, ly: i32, b: Button, count: u32) -> R<()> {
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
                    state: if down { xproto::KeyButMask::default() } else { xproto::KeyButMask::BUTTON1 },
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
            "background_input":if self.wayland{"unavailable"}else if self.mpx.is_some(){"second_pointer"}else{"second_pointer (opens on first use)"},
            "background_error":self.mpx_error,"work_screen":self.work_info(),"elements":"none"})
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
        Ok((d.grab(root, w, h)?, Rect { x: 0, y: 0, w: w as i32, h: h as i32 }))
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
        Err(err("not_on_work_screen"))
    }

    fn unpark_all(&mut self) {}

    fn pointer(&mut self, w: &WinInfo, lx: f64, ly: f64, p: &Pointer, d: Delivery) -> R<Outcome> {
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
            match p {
                Pointer::Drag { button, .. } => drag_xtest(&disp.conn, root, &pts, *button)?,
                _ => pointer_xtest(&disp.conn, root, rx, ry, p)?,
            }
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
            return match p {
                Pointer::Click { button, count } => {
                    self.send_click(xid, lx.round() as i32, ly.round() as i32, *button, *count)?;
                    Ok(Outcome { route: "send_event", verified: false })
                }
                _ => Err(fail("window_covered", "Another window covers this point. Use delivery_mode foreground, or bring the window to the front first.")),
            };
        }
        let mpx = self.mpx()?;
        match p {
            Pointer::Drag { button, .. } => drag_xtest(&mpx.conn, root, &pts, *button)?,
            _ => pointer_xtest(&mpx.conn, root, rx, ry, p)?,
        }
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
        self.keys(w, &[syms], d)
    }

    fn type_text(&mut self, w: &WinInfo, t: &str, d: Delivery) -> R<Outcome> {
        let chords: Vec<Vec<u32>> = t.chars().filter(|c| *c != '\r').map(|c| vec![keys::char_keysym(c)]).collect();
        self.keys(w, &chords, d)
    }

    fn raise(&mut self, w: &WinInfo) -> R<()> {
        let (s, xid) = self.split(w.id);
        self.foreground(s, xid)
    }

    fn release_devices(&mut self) {
        if let (Some(m), Some(d)) = (&self.mpx, &self.main) {
            m.park(d.root, d.width, d.height);
        }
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
        if s == Screen::Work || d == Delivery::Foreground {
            self.foreground(s, xid)?;
            let disp = self.display(s)?;
            for c in chords {
                press_syms(disp, &disp.conn, c)?;
                sleep_ms(4);
            }
            return Ok(Outcome { route: if s == Screen::Work { "work_screen" } else { "foreground" }, verified: false });
        }
        self.mpx()?;
        let disp = self.main.as_ref().ok_or_else(|| err("target_changed"))?;
        let mpx = self.mpx.as_ref().unwrap();
        mpx.conn.xinput_xi_set_focus(xid, x11rb::CURRENT_TIME, mpx.keyboard).map_err(x)?.check().map_err(|e| fail("focus_failed", e.to_string()))?;
        for c in chords {
            press_syms(disp, &mpx.conn, c)?;
            sleep_ms(4);
        }
        Ok(Outcome { route: "second_keyboard", verified: false })
    }
}
