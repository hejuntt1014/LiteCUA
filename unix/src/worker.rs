//! The per-user engine. It owns the platform connection, the work screen and
//! the observations every gateway call is checked against.
use crate::{
    img::fit_size,
    ipc,
    platform::{self, Button, Delivery, Element, Mods, Outcome, Platform, Pointer, Screen},
    util::*,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Policy {
    Main,
    Smart,
    Work,
}

impl Policy {
    pub fn parse(s: &str) -> Self {
        match s {
            "work" => Policy::Work,
            "main" => Policy::Main,
            _ => Policy::Smart,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Policy::Main => "main",
            Policy::Smart => "smart",
            Policy::Work => "work",
        }
    }
}

struct Channel {
    max: i64,
    scope: String,
    cursor: bool,
}

struct Token {
    token: String,
    element: Option<Element>,
    x: f64,
    y: f64,
}

struct Frame {
    channel: String,
    /// The chat (LITE_CONTROL_SESSION) that took it.
    owner: String,
    #[allow(dead_code)]
    revision: String,
    area: Rect,
    size: (u32, u32),
    tokens: Vec<Token>,
}

#[derive(Clone)]
struct Mark {
    kind: &'static str,
    x: i32,
    y: i32,
    at: Instant,
}

pub struct State {
    platform: Box<dyn Platform>,
    channels: HashMap<String, Channel>,
    /// The latest observation of each window, per gateway channel.
    frames: HashMap<(String, u64), Frame>,
    owner: String,
    policy: Policy,
    paused: bool,
    /// Chats the user stopped. Each stays stopped until Lite resumes it.
    stopped: HashSet<String>,
    targets: Vec<u64>,
    mark: Option<Mark>,
    last_request: Instant,
    /// Asked to stop, but the work screen still holds apps. The engine keeps
    /// the screen until they have all closed.
    lingering: bool,
}

impl State {
    pub fn new() -> Self {
        Self {
            platform: platform::create(),
            channels: HashMap::new(),
            frames: HashMap::new(),
            owner: String::new(),
            policy: Policy::Smart,
            paused: false,
            stopped: HashSet::new(),
            targets: vec![],
            mark: None,
            last_request: Instant::now(),
            lingering: false,
        }
    }

    pub fn handle(&mut self, q: &V) -> V {
        let tool = text(q, "tool");
        if !matches!(tool, "$status" | "$peek" | "$frame") {
            // Used again after a stop. The preview's polling is not use, so it
            // neither keeps an idle engine alive nor cancels a stop.
            self.last_request = Instant::now();
            self.lingering = false;
        }
        match tool {
            "$status" => return self.status(),
            "$peek" => return self.peek(),
            "$frame" => {
                // The preview polls one call per tick: the frame and the state.
                let mut r = result(self.frame(q));
                if q["with_status"] == true {
                    r["status"] = self.peek();
                }
                return r;
            }
            "$control" => return result(self.control(text(q, "action"), text(q, "session"))),
            "$work" => return result(self.work(q)),
            "$launch" => return result(self.launch(q)),
            "$windows" => return result(self.list_windows(&q["args"], "list_windows", Policy::Main)),
            _ => {}
        }
        let mut r = result(self.gateway(q));
        if r["ok"] == false {
            r["isError"] = json!(true);
            if r["failed_step_attempted"].is_null() {
                r["failed_step_attempted"] = json!(false);
            }
        }
        r
    }

    pub fn idle_for(&self) -> Duration {
        self.last_request.elapsed()
    }

    /// Give windows and devices back. The work screen closes too unless apps
    /// are still open on it and `force` is not set: closing an X display ends
    /// its apps, and whether they end is for the agent or the user to decide.
    /// Returns the apps that kept it open.
    pub fn shutdown(&mut self, force: bool) -> Vec<V> {
        self.platform.unpark_all();
        self.platform.release_devices();
        self.targets.clear();
        let apps = if force { vec![] } else { self.work_apps() };
        if apps.is_empty() {
            let _ = self.platform.work_close();
        }
        apps
    }

    fn work_apps(&mut self) -> Vec<V> {
        self.platform
            .work_apps()
            .into_iter()
            .map(|w| json!({"app":w.app,"pid":w.pid,"title":w.title}))
            .collect()
    }

    /// Whether the engine can exit now. A stopped or orphaned engine stays
    /// while the work screen holds apps, then closes the empty screen.
    pub fn may_exit(&mut self, owner_gone: bool) -> bool {
        let idle = self.idle_for() > Duration::from_secs(30 * 60);
        if !(owner_gone || self.lingering || idle) {
            return false;
        }
        if !self.platform.work_active() {
            return true;
        }
        if !self.work_apps().is_empty() {
            if owner_gone && !self.lingering {
                self.shutdown(false);
                self.lingering = true;
            }
            return false;
        }
        true
    }

    /// `close` that refuses while apps are open, unless forced.
    fn close_work(&mut self, force: bool) -> R<()> {
        let apps = if force { vec![] } else { self.work_apps() };
        if !apps.is_empty() {
            let names: Vec<&str> = apps.iter().filter_map(|a| a["app"].as_str()).collect();
            let mut e = fail(
                "work_screen_busy",
                &format!("Apps are still open on the work screen ({}). Close them first; closing the screen would end them.", names.join(", ")),
            );
            e["apps"] = json!(apps);
            return Err(e);
        }
        self.platform.unpark_all();
        self.platform.work_close()?;
        self.targets.clear();
        Ok(())
    }

    fn status(&mut self) -> V {
        json!({"ok":true,"backend":"lite","engine":"litecua-unix","version":env!("CARGO_PKG_VERSION"),
            "platform":self.platform.name(),"running":true,"policy":self.policy.label(),
            "paused":self.paused,"stopped":!self.stopped.is_empty(),"work_screen":self.platform.work_active(),
            "capabilities":self.platform.describe()})
    }

    fn peek(&mut self) -> V {
        let wins = self.platform.windows().unwrap_or_default();
        let rows: Vec<V> = self
            .targets
            .iter()
            .filter_map(|id| wins.iter().find(|w| w.id == *id))
            .map(|w| json!({"window_id":w.id,"pid":w.pid,"app":w.app,"title":w.title,"screen":if w.screen==Screen::Work{"work"}else{"main"}}))
            .collect();
        let mark = self.mark.as_ref().filter(|m| m.at.elapsed() < Duration::from_secs(3)).map(
            |m| json!({"kind":m.kind,"x":m.x,"y":m.y,"age_ms":m.at.elapsed().as_millis() as u64}),
        );
        let stopped = self.stopped.contains(&self.owner);
        json!({"ok":true,"running":!self.owner.is_empty() && !stopped,"session":self.owner,
            "policy":self.policy.label(),"paused":self.paused,"stopped":stopped,
            "display_active":self.platform.work_active(),"work":self.platform.describe()["work_screen"],
            "windows":rows,"mark":mark})
    }

    /// A preview frame: the work screen, or the latest target window.
    fn frame(&mut self, q: &V) -> R {
        let max = num(q, "max").clamp(0, 4096) as u32;
        let (img, area) = if self.platform.work_active() {
            self.platform.capture_screen(Screen::Work)?
        } else if let Some(id) = self.targets.last().copied() {
            let w = self.platform.window(id)?;
            (self.platform.capture_window(id)?, w.bounds)
        } else {
            return Err(err("no_preview"));
        };
        let out = img.fit(if max == 0 { 960 } else { max });
        let mark = self.mark.as_ref().filter(|m| m.at.elapsed() < Duration::from_millis(1600)).map(|m| {
            let fx = out.w as f64 / area.w.max(1) as f64;
            let fy = out.h as f64 / area.h.max(1) as f64;
            json!({"kind":m.kind,"x":((m.x-area.x) as f64*fx).round(),"y":((m.y-area.y) as f64*fy).round(),"age_ms":m.at.elapsed().as_millis() as u64})
        });
        Ok(json!({"ok":true,"width":out.w,"height":out.h,"png_b64":B64.encode(out.png()?),"mark":mark,
            "source":if self.platform.work_active(){"work_screen"}else{"window"}}))
    }

    /// The preview and Lite's stop controls. `session` names the chat; without
    /// it the stop applies to the chat that used the engine last.
    fn control(&mut self, action: &str, session: &str) -> R {
        let session = if session.is_empty() { self.owner.clone() } else { session.to_owned() };
        match action {
            "stop" => {
                self.stopped.insert(session.clone());
                self.paused = false;
                self.frames.retain(|_, f| f.owner != session);
                self.platform.unpark_all();
                self.platform.release_devices();
                self.targets.clear();
            }
            "pause" => self.paused = true,
            "resume" => {
                self.paused = false;
                self.stopped.remove(&session);
            }
            "close_display" => self.close_work(false)?,
            _ => return Err(err("invalid_action")),
        }
        Ok(json!({"ok":true,"paused":self.paused,"stopped":self.stopped.contains(&session),"display_active":self.platform.work_active()}))
    }

    fn work(&mut self, q: &V) -> R {
        match text(q, "action") {
            "open" => {
                let d = self.platform.work_open()?;
                let env: serde_json::Map<String, V> =
                    self.platform.work_env().into_iter().map(|(k, v)| (k, json!(v))).collect();
                Ok(json!({"ok":true,"work_screen":d,"env":env}))
            }
            "close" => {
                self.close_work(q["force"] == true)?;
                Ok(json!({"ok":true,"display_active":false}))
            }
            "env" => {
                let env: serde_json::Map<String, V> =
                    self.platform.work_env().into_iter().map(|(k, v)| (k, json!(v))).collect();
                Ok(json!({"ok":true,"active":self.platform.work_active(),"env":env}))
            }
            _ => Err(err("invalid_action")),
        }
    }

    fn launch(&mut self, q: &V) -> R {
        let argv: Vec<String> = q["argv"]
            .as_array()
            .ok_or_else(|| err("invalid_argument"))?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        if argv.is_empty() {
            return Err(err("invalid_argument"));
        }
        self.platform.work_open()?;
        let env = self.platform.work_env();
        let mut cmd = std::process::Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        for (k, v) in &env {
            cmd.env(k, v);
        }
        if env.iter().any(|(k, _)| k == "DISPLAY") {
            cmd.env_remove("WAYLAND_DISPLAY")
                .env("GDK_BACKEND", "x11")
                .env("QT_QPA_PLATFORM", "xcb")
                .env("SDL_VIDEODRIVER", "x11")
                .env("XDG_SESSION_TYPE", "x11");
        }
        if let Some(cwd) = q["cwd"].as_str().filter(|c| !c.is_empty()) {
            cmd.current_dir(cwd);
        }
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(sys)?;
        let pid = child.id();
        // Reap it when it exits. It keeps running if the engine stops first.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(json!({"ok":true,"pid":pid,"message":"Started on the work screen. List windows to find its window_id."}))
    }

    fn channel_key(q: &V) -> R<String> {
        let a = &q["args"];
        let session = text(a, "session");
        let endpoint = text(q, "channel");
        if session.len() > 128 || !session.bytes().all(|x| x.is_ascii_alphanumeric() || b"_.:-".contains(&x)) {
            return Err(err("session_required"));
        }
        Ok(format!("{endpoint}/{session}"))
    }

    fn gateway(&mut self, q: &V) -> R {
        let tool = text(q, "tool");
        let a = &q["args"];
        let label = text(q, "session").to_owned();
        let policy = Policy::parse(text(q, "policy"));
        let key = Self::channel_key(q)?;

        if !label.is_empty() {
            // Chats share the engine; each keeps its own observations and stop.
            self.owner = label.clone();
        }
        self.policy = policy;

        match tool {
            "start_session" => {
                if self.channels.len() >= 32 && !self.channels.contains_key(&key) {
                    return Err(err("session_limit"));
                }
                let c = self.channels.entry(key).or_insert_with(|| Channel { max: 0, scope: "auto".into(), cursor: true });
                return Ok(json!({"ok":true,"active":true,"session":text(a,"session"),"capture_scope":c.scope}));
            }
            "end_session" => {
                self.channels.remove(&key);
                self.frames.retain(|(k, _), _| *k != key);
                return Ok(json!({"ok":true,"active":false,"session":text(a,"session")}));
            }
            "get_session" => {
                return Ok(json!({"ok":true,"session":text(a,"session"),"state":"active","recording_active":false}));
            }
            _ => {}
        }
        // Calls without start_session (older gateways) get a default channel.
        let channel = self.channels.entry(key.clone()).or_insert_with(|| Channel { max: 0, scope: "auto".into(), cursor: true });
        match tool {
            "set_agent_cursor_enabled" => {
                channel.cursor = a["enabled"] != false;
                return Ok(json!({"ok":true,"enabled":channel.cursor}));
            }
            "get_config" | "set_config" => {
                if tool == "set_config" {
                    for k in ["max_image_dimension", "capture_scope"] {
                        let v = a.get(k).filter(|v| !v.is_null()).or_else(|| if a["key"] == k { a.get("value") } else { None });
                        let Some(v) = v else { continue };
                        if k == "max_image_dimension" {
                            channel.max = v.as_i64().filter(|i| (0..=32768).contains(i)).ok_or_else(|| err("invalid_size"))?;
                        } else {
                            channel.scope = v.as_str().filter(|x| matches!(*x, "window" | "desktop" | "auto")).ok_or_else(|| err("invalid_scope"))?.into();
                        }
                    }
                }
                return Ok(json!({"ok":true,"capture_scope":channel.scope,"max_image_dimension":channel.max,
                    "pointer_mode":"independent","agent_cursor":{"enabled":channel.cursor}}));
            }
            "list_windows" | "list_apps" => return self.list_windows(a, tool, policy),
            _ => {}
        }
        let max_default = channel.max;
        let cursor = channel.cursor;

        if self.stopped.contains(&label) {
            return Err(err("user_stopped"));
        }
        if self.paused {
            return Err(err("user_paused"));
        }
        if !matches!(text(a, "delivery_mode"), "" | "foreground" | "background") {
            return Err(err("invalid_delivery"));
        }
        let front = a["delivery_mode"] == "foreground" || tool == "bring_to_front";
        if front && policy == Policy::Work {
            return Err(err("work_screen_only"));
        }
        let max = if has(a, "max_image_dimension") { num(a, "max_image_dimension") } else { max_default };
        if !(0..=32768).contains(&max) {
            return Err(err("invalid_size"));
        }

        if tool == "get_desktop_state" {
            let work = policy == Policy::Work || (policy == Policy::Smart && self.platform.work_active() && self.platform.can_park());
            if work {
                self.platform.work_open()?;
            }
            let (img, b) = self.platform.capture_screen(if work { Screen::Work } else { Screen::Main })?;
            let out = img.fit(max as u32);
            return Ok(json!({"ok":true,"backend":"lite","scope":if work{"virtual"}else{"primary"},
                "screen_width":b.w,"screen_height":b.h,"screenshot_width":out.w,"screenshot_height":out.h,
                "screenshot_mime_type":"image/png","screenshot_png_b64":B64.encode(out.png()?)}));
        }

        let pid = num(a, "pid") as u32;
        let mut id = num(a, "window_id") as u64;
        if id == 0 && matches!(tool, "scroll" | "bring_to_front") {
            let ids: Vec<u64> = self.frames.keys().filter(|(k, _)| *k == key).map(|(_, w)| *w).collect();
            for w in ids {
                if self.platform.window(w).is_ok_and(|i| i.pid == pid) {
                    id = w;
                    break;
                }
            }
        }
        if id == 0 || pid == 0 || num(q, "parent") as u32 == pid {
            return Err(err("target_changed"));
        }
        let mut w = self.platform.window(id)?;
        if w.pid != pid {
            return Err(err("target_changed"));
        }

        if tool == "bring_to_front" {
            if w.screen == Screen::Work {
                return Err(err("work_screen_only"));
            }
            self.platform.ready(&w)?;
            let front = self.platform.raise(&w)?;
            return Ok(json!({"ok":true,"window_id":id,"effect":if front{"verified"}else{"unverified"},"verified":front,"backend":"lite",
                "message":if front{"The window is frontmost."}else{"Asked the window manager to raise the window; it did not confirm."}}));
        }

        if tool == "get_window_state" {
            self.frames.remove(&(key.clone(), id));
            let parks = policy == Policy::Work || (policy == Policy::Smart && self.platform.can_park());
            if parks && w.screen == Screen::Main {
                let parked = self.platform.work_open().and_then(|_| self.platform.park(id));
                match parked {
                    Ok(()) => w = self.platform.window(id)?,
                    Err(e) if policy == Policy::Work => return Err(e),
                    Err(_) => {}
                }
            }
            if policy == Policy::Work && w.screen != Screen::Work {
                return Err(err("not_on_work_screen"));
            }
            if !self.targets.contains(&id) {
                self.targets.push(id);
            }
            let pixels = a["include_screenshot"] != false;
            // As on Windows: the tree comes with a screenshot only when asked for.
            let want_tree = a["include_accessibility_tree"].as_bool().unwrap_or(!pixels || has(a, "tree_format"));
            let img = self.platform.capture_window(id)?;
            let (sw, sh) = fit_size(img.w, img.h, max as u32);
            let png = if pixels { Some(B64.encode(img.resize(sw, sh).png()?)) } else { None };
            let revision = random_hex(6);
            let mut tokens = vec![];
            let mut elements = vec![];
            let mut md = w.title.clone();
            let mut warning = None;
            if want_tree {
                let limit = a["max_elements"].as_u64().unwrap_or(250).clamp(1, 512) as usize;
                let list = match self.platform.elements(&w, limit) {
                    Ok(list) => list,
                    Err(e) => {
                        warning = Some(format!(
                            "Accessibility tree unavailable ({}); use screenshot coordinates.",
                            e["message"].as_str().or(e["error"].as_str()).unwrap_or("error")
                        ));
                        vec![]
                    }
                };
                let fx = sw as f64 / w.bounds.w.max(1) as f64;
                let fy = sh as f64 / w.bounds.h.max(1) as f64;
                for (i, e) in list.into_iter().enumerate() {
                    let index = i + 1;
                    let token = format!("s{revision}:{index}");
                    let f = e.frame;
                    elements.push(json!({"element_index":index,"element_token":token,"role":e.role,"label":e.label,
                        "actions":e.actions,"frame":{"x":(f.x as f64*fx).round(),"y":(f.y as f64*fy).round(),"w":(f.w as f64*fx).round(),"h":(f.h as f64*fy).round()}}));
                    md.push_str(&format!("\n[{index}] {} {}", e.role, e.label));
                    tokens.push(Token { token, x: f.x as f64 + f.w as f64 / 2., y: f.y as f64 + f.h as f64 / 2., element: Some(e) });
                }
            }
            self.frames.insert((key.clone(), id), Frame { channel: key, owner: label.clone(), revision: revision.clone(), area: w.bounds, size: (sw, sh), tokens });
            let mut r = json!({"ok":true,"backend":"lite","pid":pid,"window_id":id,"window_title":w.title,"capture_id":revision,
                "app_name":w.app,"window_bounds":w.bounds.json(),"screen":if w.screen==Screen::Work{"work"}else{"main"},
                "screenshot_width":sw,"screenshot_height":sh,"screenshot_mime_type":"image/png","screenshot_png_b64":png,
                "elements":elements,"element_count":elements.len(),"tree_markdown":if want_tree{Some(md)}else{None}});
            if let Some(w) = warning {
                r["warning"] = json!(w);
            }
            return Ok(r);
        }

        let frame = self
            .frames
            .get(&(key.clone(), id))
            .filter(|f| f.channel == key && f.area.w == w.bounds.w && f.area.h == w.bounds.h)
            .ok_or_else(|| err("stale_observation"))?;
        if policy == Policy::Work && w.screen != Screen::Work {
            return Err(err("not_on_work_screen"));
        }
        self.platform.ready(&w)?;
        // An element is named by its token, or by its index in the latest snapshot.
        let token = |k: &str| {
            let v = &a[k];
            let want = match v {
                V::Number(n) => format!("s{}:{}", frame.revision, n.as_u64().ok_or_else(|| err("stale_element"))?),
                V::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => format!("s{}:{s}", frame.revision),
                _ => text(a, k).to_owned(),
            };
            frame.tokens.iter().find(|t| t.token == want).ok_or_else(|| err("stale_element"))
        };
        let point = |prefix: &str| -> R<(f64, f64)> {
            let tk = if prefix.is_empty() {
                if has(a, "element_token") { "element_token".to_string() } else { "element_index".to_string() }
            } else {
                format!("{prefix}element")
            };
            if has(a, &tk) {
                let t = token(&tk)?;
                return Ok((t.x, t.y));
            }
            let (kx, ky) = (format!("{prefix}x"), format!("{prefix}y"));
            if !has(a, &kx) || !has(a, &ky) {
                return Err(err("outside_window"));
            }
            let (x, y) = (a[&kx].as_f64().unwrap_or(-1.), a[&ky].as_f64().unwrap_or(-1.));
            if !(0. ..frame.size.0 as f64).contains(&x) || !(0. ..frame.size.1 as f64).contains(&y) {
                return Err(err("outside_window"));
            }
            // The centre of the screenshot pixel, rounded down as on Windows, so
            // a 1:1 screenshot maps x to x.
            let map = |v: f64, area: i32, size: u32| ((2. * v.floor() + 1.) * area as f64 / (2. * size as f64)).floor();
            Ok((map(x, frame.area.w, frame.size.0), map(y, frame.area.h, frame.size.1)))
        };
        let mods = Mods::parse(&a["modifier"])?;
        if !mods.is_empty() && !matches!(tool, "click" | "double_click" | "right_click" | "middle_click" | "scroll" | "drag") {
            return Err(err("unsupported_modifiers"));
        }
        let delivery = if front { Delivery::Foreground } else { Delivery::Background };
        if delivery == Delivery::Foreground && w.screen == Screen::Work {
            return Err(err("work_screen_only"));
        }
        let button = |name: &str| -> R<Button> {
            Ok(match name {
                "" | "left" => Button::Left,
                "right" => Button::Right,
                "middle" => Button::Middle,
                _ => return Err(err("invalid_button")),
            })
        };
        let mut mark_at: Option<(&'static str, f64, f64)> = None;
        let out: Outcome = match tool {
            "click" | "double_click" | "right_click" | "middle_click" | "move_cursor" => {
                let (x, y) = point("")?;
                // A background click on an element that can be pressed uses the element.
                let element = if has(a, "element_token") {
                    token("element_token")?.element.clone()
                } else if has(a, "element_index") {
                    token("element_index")?.element.clone()
                } else {
                    None
                };
                let b = match tool {
                    "right_click" => Button::Right,
                    "middle_click" => Button::Middle,
                    _ => button(text(a, "button"))?,
                };
                let p = match tool {
                    "move_cursor" => Pointer::Move,
                    "double_click" => Pointer::Click { button: b, count: 2 },
                    _ => Pointer::Click { button: b, count: 1 },
                };
                mark_at = Some((if tool == "move_cursor" { "move" } else { "click" }, x, y));
                match element.filter(|e| tool == "click" && b == Button::Left && !front && mods.is_empty() && e.actions.iter().any(|a| a == "AXPress" || a == "press")) {
                    Some(e) => self.platform.press(&w, &e).or_else(|_| self.platform.pointer(&w, x, y, &p, mods, delivery))?,
                    None => self.platform.pointer(&w, x, y, &p, mods, delivery)?,
                }
            }
            "scroll" => {
                let (x, y) = if !has(a, "x") && !has(a, "element_token") && !has(a, "element_index") {
                    (frame.area.w as f64 / 2., frame.area.h as f64 / 2.)
                } else {
                    point("")?
                };
                let n = a["amount"].as_i64().unwrap_or(3).clamp(1, 50) as i32;
                let (dx, dy) = match text(a, "direction") {
                    "down" => (0, -n),
                    "up" => (0, n),
                    "left" => (-n, 0),
                    "right" => (n, 0),
                    _ => return Err(err("invalid_direction")),
                };
                mark_at = Some(("scroll", x, y));
                self.platform.pointer(&w, x, y, &Pointer::Scroll { dx, dy }, mods, delivery)?
            }
            "drag" => {
                let points = if let Some(path) = a["path"].as_str() {
                    let fx = frame.area.w as f64 / frame.size.0 as f64;
                    let fy = frame.area.h as f64 / frame.size.1 as f64;
                    parse_path(path)?.into_iter().map(|(x, y)| (x * fx, y * fy)).collect::<Vec<_>>()
                } else {
                    vec![point("from_")?, point("to_")?]
                };
                if points.len() < 2 {
                    return Err(err("invalid_path"));
                }
                mark_at = Some(("drag", points[points.len() - 1].0, points[points.len() - 1].1));
                self.platform.pointer(&w, points[0].0, points[0].1, &Pointer::Drag { points: points.clone(), button: button(text(a, "button"))? }, mods, delivery)?
            }
            "type_text" => {
                let t = a["text"].as_str().ok_or_else(|| err("invalid_text"))?;
                if t.chars().count() > 4096 {
                    return Err(err("too_large"));
                }
                self.platform.type_text(&w, t, delivery)?
            }
            "press_key" | "hotkey" => {
                let keys: Vec<String> = if tool == "hotkey" {
                    a["keys"].as_array().ok_or_else(|| err("invalid_key"))?.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()
                } else {
                    split_chord(text(a, "key"))
                };
                if keys.is_empty() || keys.iter().any(|k| k.is_empty()) {
                    return Err(err("invalid_key"));
                }
                self.platform.key(&w, &keys, delivery)?
            }
            "set_value" => {
                let t = token(if has(a, "element_token") { "element_token" } else { "element_index" })?;
                let e = t.element.clone().ok_or_else(|| err("invalid_value"))?;
                let v = a["value"].as_str().ok_or_else(|| err("invalid_value"))?;
                self.platform.set_value(&w, &e, v)?
            }
            _ => return Err(err("unknown_tool")),
        };
        // Let the app draw before the next capture.
        sleep_ms(120);
        if let Some((kind, x, y)) = mark_at.filter(|_| cursor) {
            self.mark = Some(Mark { kind, x: w.bounds.x + x.round() as i32, y: w.bounds.y + y.round() as i32, at: Instant::now() });
        }
        // Tokens stay valid until the window is observed again, as with cua:
        // the model may click several elements from one snapshot.
        Ok(json!({"ok":true,"backend":"lite","action":tool,"path":out.route,"effect":if out.verified{"verified"}else{"unverified"},
            "verified":out.verified,"pointer_mode":"independent",
            "message":if out.verified{"Control state verified."}else{"Input dispatched. Check the result before repeating."}}))
    }

    fn list_windows(&mut self, a: &V, tool: &str, policy: Policy) -> R {
        let mut rows = vec![];
        let wins = self.platform.windows()?;
        let count = wins.len();
        for (i, w) in wins.into_iter().enumerate() {
            if has(a, "pid") && num(a, "pid") != w.pid as i64 {
                continue;
            }
            if policy == Policy::Work && w.screen != Screen::Work && cfg!(target_os = "linux") {
                // Linux work screens are separate displays; main windows cannot be used.
                continue;
            }
            if tool == "list_apps" {
                if !rows.iter().any(|v: &V| v["pid"] == w.pid) {
                    rows.push(json!({"pid":w.pid,"name":w.app,"app_name":w.app,"is_running":true}));
                }
            } else {
                if a["on_screen_only"] == true && !w.on_screen {
                    continue;
                }
                rows.push(json!({"pid":w.pid,"window_id":w.id,"app_name":w.app,"title":w.title,"is_on_screen":w.on_screen,
                    "z_index":count-i,"frame":w.bounds.json(),"bounds":w.bounds.json(),
                    "display":if w.screen==Screen::Work{"work"}else{"main"},"enabled":true}));
            }
        }
        Ok(if tool == "list_apps" { json!({"ok":true,"apps":rows}) } else { json!({"ok":true,"windows":rows}) })
    }
}

/// "ctrl+shift+a" into names. A "+" key is written "ctrl++" or "+".
pub fn split_chord(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = s;
    while !rest.is_empty() {
        match rest.find('+') {
            Some(0) => {
                out.push("+".to_owned());
                rest = rest[1..].strip_prefix('+').unwrap_or(&rest[1..]);
            }
            Some(i) => {
                out.push(rest[..i].to_owned());
                rest = &rest[i + 1..];
                if rest.is_empty() {
                    out.push(String::new());
                }
            }
            None => {
                out.push(rest.to_owned());
                break;
            }
        }
    }
    out
}

/// SVG-like path: M x y L x y ... (also accepts commas and implicit L).
pub fn parse_path(s: &str) -> R<Vec<(f64, f64)>> {
    let mut pts = vec![];
    let cleaned = s.replace(',', " ");
    let mut nums = vec![];
    for tok in cleaned.split_whitespace() {
        let mut rest = tok;
        while !rest.is_empty() {
            let c = rest.chars().next().unwrap();
            if c.is_ascii_alphabetic() {
                if !matches!(c, 'M' | 'L' | 'm' | 'l') {
                    return Err(err("invalid_path"));
                }
                rest = &rest[1..];
                continue;
            }
            let end = rest.find(|ch: char| ch.is_ascii_alphabetic()).unwrap_or(rest.len());
            nums.push(rest[..end].parse::<f64>().map_err(|_| err("invalid_path"))?);
            rest = &rest[end..];
        }
    }
    if nums.len() % 2 != 0 || nums.len() < 4 || nums.len() > 16384 {
        return Err(err("invalid_path"));
    }
    for p in nums.chunks(2) {
        pts.push((p[0], p[1]));
    }
    Ok(pts)
}

/// Run the worker until it has been idle for a while with no work screen.
pub fn run() {
    let path = ipc::worker_path();
    let listener = match ipc::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            emit(&e);
            return;
        }
    };
    let state = Arc::new(Mutex::new(State::new()));
    {
        let state = state.clone();
        std::thread::spawn(move || loop {
            sleep_ms(15_000);
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            // Lite gone, stopped or idle: give windows back, and leave once the
            // work screen has no apps open.
            if s.may_exit(!owner_alive()) {
                s.shutdown(true);
                let _ = std::fs::remove_file(ipc::worker_path());
                std::process::exit(0);
            }
        });
    }
    let handler_state = state.clone();
    ipc::serve(listener, move |q| {
        let mut s = handler_state.lock().unwrap_or_else(|e| e.into_inner());
        if text(&q, "tool") == "$shutdown" {
            let apps = s.shutdown(q["force"] == true);
            if !apps.is_empty() {
                s.lingering = true;
                return Some(json!({"ok":true,"running":true,"work_screen_kept":true,"apps":apps,
                    "message":"Stopped. The work screen stays open until its apps close."}));
            }
            let _ = std::fs::remove_file(ipc::worker_path());
            return None;
        }
        Some(s.handle(&q))
    });
}

/// Connect to the worker, starting it when absent.
pub fn send(q: &V) -> R {
    let path = ipc::worker_path();
    if !ipc::alive(&path) {
        spawn()?;
    }
    ipc::request(&path, q, Duration::from_secs(120))
}

/// Ask a running worker; `None` when none is running. Read-only verbs use
/// this so a preview that keeps polling does not bring a stopped engine back.
pub fn send_existing(q: &V) -> Option<R> {
    let path = ipc::worker_path();
    ipc::alive(&path).then(|| ipc::request(&path, q, Duration::from_secs(120)))
}

/// Status when no worker is running.
pub fn idle_status() -> V {
    json!({"ok":true,"running":false,"paused":false,"stopped":false,"display_active":false,"windows":[]})
}

pub fn spawn() -> R<()> {
    let exe = std::env::current_exe().map_err(sys)?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--worker")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // A shell bound to the work screen points DISPLAY at it. The worker must
    // still treat the user's own display as the main screen.
    for (host, key) in [
        ("LITECUA_HOST_DISPLAY", "DISPLAY"),
        ("LITECUA_HOST_XAUTHORITY", "XAUTHORITY"),
        ("LITECUA_HOST_WAYLAND_DISPLAY", "WAYLAND_DISPLAY"),
        ("LITECUA_HOST_XDG_SESSION_TYPE", "XDG_SESSION_TYPE"),
    ] {
        if let Some(v) = std::env::var_os(host).filter(|v| !v.is_empty()) {
            cmd.env(key, v);
        }
    }
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().map_err(sys)?;
    let path = ipc::worker_path();
    for _ in 0..100 {
        if ipc::alive(&path) {
            return Ok(());
        }
        sleep_ms(50);
    }
    Err(err("worker_unavailable"))
}

