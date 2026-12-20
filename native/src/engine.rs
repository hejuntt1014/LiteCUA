use super::*;
use crate::display::Screen;
pub const INPUTS: &[&str] = &[
    "click",
    "middle_click",
    "hover",
    "right_click",
    "double_click",
    "drag",
    "key",
    "paste",
    "type",
    "scroll",
    "invoke",
    "select",
    "cursor",
    "toggle",
    "choose",
    "expand",
    "collapse",
    "range",
    "scroll_to",
    "fill",
];
#[derive(Clone)]
pub struct Seen {
    pub revision: String,
    pub b: Rect,
    pub fields: V,
    pub stack: Vec<H>,
    pub positions: Vec<Rect>,
    pub dpi: u32,
    pub logical: Rect,
}
struct PopupWait {
    parent: H,
    process: u32,
    previous: Vec<H>,
    primary: H,
    stamp: Option<u32>,
    deadline: Instant,
    next: Instant,
}
struct Plan {
    h: H,
    seen: Seen,
    request: V,
    paths: Vec<Vec<Vec<input::Pt>>>,
}
#[derive(Default)]
pub struct Session {
    pending: Option<Plan>,
    routes: routing::Routes,
    pending_popup: Option<PopupWait>,
    pub session: String,
    pub life: ipc::Lifetime,
    pub stop: bool,
    pub paused: bool,
    pub work: Option<Screen>,
    pub surface: backend::Surface,
    pub shared: bool,
    explicit_pad: bool,
    pub targets: HashMap<H, Target>,
    pub seen: HashMap<H, Seen>,
    pub clicked: HashMap<H, binding::Seat>,
    pub transients: HashMap<H, binding::Tag>,
    #[cfg(feature = "hermes")]
    pub gw: gateway::State,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}
impl Session {
    pub fn cleanup(&mut self) -> R<()> {
        contact::reset();
        pad::end_session();
        hud::hide();
        self.transients.clear();
        self.routes.reset();
        if let Some(work) = &self.work {
            let moved = self.targets.values().filter(|t| t.moved).map(|t| t.h);
            focus::part(work, moved.collect());
        }
        self.targets.clear();
        self.seen.clear();
        self.clicked.clear();
        let released = if self.work.take().is_some() {
            self.surface.close()
        } else {
            Ok(())
        };
        self.life.closed.set();
        released
    }
    pub fn status(&self) -> V {
        let owned = self.work.as_ref().map_or("", |s| s.name.as_str());
        let screens: Vec<_> = display::screens().iter().map(|s| s.data(owned)).collect();
        let entries: Vec<_> = self
            .targets
            .values()
            .filter(|t| t.live())
            .map(|t| info(t.h, false, t.moved))
            .collect();
        #[cfg(not(litedisplay))]
        let device = display::registration();
        #[cfg(not(litedisplay))]
        let (installed, version) = (
            device.is_some(),
            device
                .as_deref()
                .and_then(display::installed_driver_version),
        );
        #[cfg(litedisplay)]
        let (installed, version) = (backend::installed(), None::<String>);
        let engine = "2.0.23";
        let status = json!({"ok":true,"version":engine,"engine_version":engine,"driver_version":version,"display_backend":backend::NAME,"running":!self.session.is_empty(),"driver_installed":installed,"pointer_mode":if self.shared{"shared"}else{"independent"},"display_active":self.work.is_some(),"displays":screens,"windows":entries,"paused":self.paused,"route":if self.work.is_some(){"work"}else{"main"},"pad_assist":pad::available(),"foreground_entries":focus::count(),"foreground_returned":focus::returned(),"routing":self.routes.summary(),"capabilities":{"window_capture":true,"action_observation":true,"action_sequence":true,"background_sequence":true,"task_control":true,"live_preview":true,"inspect_image":true,"inspect_tree":true,"foreground_input":env::var_os("LITE_CONTROL_SESSION").is_none(),"control_patterns":true,"virtual_display":true,"display_actions":["observe","capture","select","click","hover","scroll","drag","right_click","double_click","type","key","paste","sequence"],"work_pointer":true,"mixed_windows":true,"touchpad_assist":true,"touchpad_gestures":true,"independent_pointer":true,"actions":INPUTS,"sequence":true,"inspect":true,"tree":true,"feedback":true}});
        #[cfg(litedisplay)]
        let status = {
            let mut value = status;
            value["litedisplay"] = self.surface.details();
            value
        };
        status
    }
    pub fn start(&mut self, q: &V, work: bool) -> R {
        let label = ipc::label(q);
        if label.is_empty() || label.len() > 120 || label.contains(['\\', '\0']) {
            return Err(err("invalid_session"));
        }
        if self.session.is_empty() {
            let p = env::var("LITE_CONTROL_PARENT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(num(q, "owner-pid") as u32);
            self.life.start(label, p)?;
            self.session = label.into();
        }
        if q.get("pointer").is_some() {
            self.shared = q["pointer"] == "shared"
        }
        if work && flag(q, "pad-assist") {
            self.explicit_pad = true
        }
        if work && self.work.is_none() {
            self.work = Some(self.surface.open().map_err(|mut e| {
                if self.targets.is_empty() && q["command"] != "_gateway" {
                    self.stop = true
                }
                e["diagnostic"] = display::diagnose();
                e
            })?);
            self.life.closed.reset();
        }
        chrome::session(label);
        hud::start(self.work.clone());
        Ok(self.status())
    }
    pub fn bind(&mut self, h: H, p: u32, to: &str, fit: bool) -> R {
        if fit && to != "virtual" {
            return Err(err("invalid_target"));
        }
        self.surface.verify()?;
        if let std::collections::hash_map::Entry::Vacant(entry) = self.targets.entry(h) {
            entry.insert(Target::new(h, p)?);
        }
        self.seen.clear();
        self.clicked.clear();
        let t = self.targets.get_mut(&h).unwrap();
        if !t.live() || t.pid != p {
            return Err(err("target_changed"));
        }
        if !to.is_empty() {
            let dest = if to == "virtual" {
                let bound = self
                    .work
                    .as_ref()
                    .ok_or_else(|| err("virtual_unavailable"))?;
                display::screens()
                    .into_iter()
                    .find(|s| !s.primary && s.name == bound.name && s.b == bound.b)
                    .ok_or_else(|| err("display_changed"))?
            } else {
                display::screens()
                    .into_iter()
                    .find(|s| to == "primary" && s.primary || s.name == to)
                    .ok_or_else(|| err("invalid_display"))?
            };
            t.place(dest.area, fit)?;
            if to == "virtual" {
                #[cfg(litedisplay)]
                self.surface.placed(h);
                present(h);
                focus::step_aside(h, &dest.name);
            }
        }
        let moved = t.moved;
        focus::track(&self.targets, self.work.as_ref());
        chrome::update(
            false,
            self.targets
                .values()
                .map(|t| app(t.pid))
                .collect::<Vec<_>>()
                .join(" · "),
        );
        Ok(json!({"ok":true,"target":info(h,false,moved),"paused":false,"recapture_required":true}))
    }
    fn release(&mut self, h: H, q: &V) -> R {
        let t = self
            .targets
            .get_mut(&h)
            .ok_or_else(|| err("not_attached"))?;
        let primary = q["display"] == "primary";
        let moved = t.moved;
        if primary
            && (t.pid != num(q, "pid") as u32
                || !t.live()
                || !self.work.as_ref().is_some_and(|s| client(h).inside(s.b)))
        {
            return Err(err("target_changed"));
        }
        if primary {
            let main = display::screens()
                .into_iter()
                .find(|s| s.primary)
                .ok_or_else(|| err("display_missing"))?;
            if !t.original.inside(main.b) || matches!(t.placement.showCmd, 2 | 6 | 7) {
                t.place(main.area, false)?;
                t.moved = false
            } else {
                t.restore()
            }
            raise(h)
        } else {
            t.restore()
        }
        self.targets.remove(&h);
        focus::track(&self.targets, self.work.as_ref());
        if let Some(work) = self.work.as_ref().filter(|_| moved) {
            focus::part(work, vec![h]);
        }
        self.seen.clear();
        self.clicked.clear();
        hud::clear();
        let center = || {
            let b = client(h);
            root(input::hit((b.x + b.w / 2, b.y + b.h / 2))) == h
        };
        let pinned =
            || unsafe { GetWindowLongW(h as HWND, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 };
        if primary && !center() && !pinned() {
            unsafe {
                for z in [HWND_TOPMOST, HWND_NOTOPMOST] {
                    SetWindowPos(
                        h as HWND,
                        z,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
            }
        }
        Ok(json!({"ok":true,"released":h,"center_visible":center(),"topmost":pinned()}))
    }
    pub fn work_target(&self, h: H) -> bool {
        self.work
            .as_ref()
            .is_some_and(|s| h == 0 || client(h).inside(s.b) && display::at(h) == s.name)
    }
    pub fn area(&self, h: H) -> R<Rect> {
        self.surface.verify()?;
        if h == 0 {
            let s = self
                .work
                .as_ref()
                .ok_or_else(|| err("virtual_unavailable"))?;
            if !display::screens()
                .iter()
                .any(|d| d.name == s.name && d.b == s.b && !d.primary)
            {
                return Err(err("display_changed"));
            }
            return Ok(s.b);
        }
        let t = self.targets.get(&h).ok_or_else(|| err("not_attached"))?;
        if !t.live() || !visible(h) || unsafe { IsIconic(h as HWND) != 0 } {
            return Err(err("target_changed"));
        }
        let b = client(h);
        if !b.valid() {
            return Err(err("invalid_frame"));
        }
        Ok(b)
    }
    pub fn stack(&self, h: H) -> Vec<H> {
        let mut v: Vec<_> = windows()
            .into_iter()
            .filter(|&w| {
                if h == 0 {
                    self.work_target(w) && self.targets.values().any(|t| t.pid == pid(w))
                } else {
                    pid(w) == pid(h)
                }
            })
            .collect();
        if h != 0 {
            v.sort_unstable();
        }
        v
    }
    fn rows(&self, ids: &[H], origin: Rect) -> Vec<V> {
        ids.iter()
            .map(|&w| {
                let mut v = info(w, false, self.targets.get(&w).is_some_and(|t| t.moved));
                v["attached"] = json!(self.targets.contains_key(&w));
                v["client"] = client(w).offset(origin).json();
                v
            })
            .collect()
    }
    fn check(&self, h: H, seen: &Seen) -> R<()> {
        self.life.guard()?;
        if h != 0
            && (unsafe { GetDpiForWindow(h as HWND) } != seen.dpi
                || logical(h, false) != seen.logical)
        {
            return Err(err("target_changed"));
        }
        if self.area(h)? != seen.b {
            return Err(err("target_changed"));
        }
        if h == 0 && seen.stack.iter().map(|w| rect(*w)).collect::<Vec<_>>() != seen.positions {
            return Err(err("target_changed"));
        }
        if self.stack(h) != seen.stack {
            return Err(err("windows_changed"));
        }
        Ok(())
    }
    fn changed(&self, h: H, old: &[H]) -> Vec<H> {
        self.stack(h)
            .into_iter()
            .filter(|w| !old.contains(w))
            .collect()
    }
    // Web-based editors move keyboard focus asynchronously after a click, so
    // characters sent in the same burst can arrive before the editor accepts
    // them. Wait for the clicked window to stop repainting before typing.
    fn settle_after_click(&self, h: H, seen: &Seen) -> R<()> {
        let started = Instant::now();
        let mut last: Option<Vec<u8>> = None;
        let mut calm = 0;
        sleep(120);
        while started.elapsed() < Duration::from_millis(1500) {
            tasks::boundary(&self.life)?;
            let now = self.surface.pixels(h, seen.b)?.data;
            if last.as_ref() == Some(&now) {
                calm += 1;
                if calm >= 2 && started.elapsed() >= Duration::from_millis(250) {
                    break;
                }
            } else {
                calm = 0;
            }
            last = Some(now);
            sleep(60);
        }
        Ok(())
    }
    // A slider may leave a transient value label behind when released.
    // Wait only between pointer steps in the same batch. Never discard a
    // changed stack or replay a gesture, even when the popup looks harmless.
    fn settle_after_drag(&self, h: H, seen: &Seen, budget: &mut Duration) -> R<()> {
        let failure = match self.check(h, seen) {
            Ok(()) => return Ok(()),
            Err(e) if e["code"] == "windows_changed" => e,
            Err(e) => return Err(e),
        };
        if h == 0 || budget.is_zero() || !binding::enabled(h) {
            return Err(failure);
        }
        let added = self.changed(h, &seen.stack);
        let [popup] = added.as_slice() else {
            return Err(failure);
        };
        let popup = *popup;
        let transient = || {
            let bounds = rect(popup);
            pid(popup) == pid(h)
                && fg() != popup
                && bounds.valid()
                && bounds.w <= 2 * seen.dpi as i32
                && bounds.h <= seen.dpi as i32
                && unsafe { GetWindow(popup as HWND, GW_OWNER) as H == h }
                && binding::gui(h).is_ok_and(|g| {
                    g.hwndCapture.is_null()
                        && g.hwndActive as H != popup
                        && root(g.hwndFocus as H) != popup
                })
        };
        let started = Instant::now();
        let mut stable = None;
        while started.elapsed() < *budget {
            self.life.guard()?;
            if !binding::enabled(h) {
                return Err(failure);
            }
            let mut stack = self.stack(h);
            if stack == seen.stack {
                if stable.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(65) {
                    *budget = budget.saturating_sub(started.elapsed());
                    return self.check(h, seen);
                }
            } else {
                stack.retain(|&id| id != popup);
                if stack != seen.stack || !transient() {
                    return Err(failure);
                }
                stable = None;
            }
            sleep(25);
        }
        Err(failure)
    }
    pub fn observe(
        &mut self,
        h: H,
        inspect: bool,
        image: bool,
        q: &V,
        previous: Option<&Image>,
    ) -> R {
        self.area(h)?;
        if self.work_target(h) && h != 0 {
            present(h)
        }
        let b = self.area(h)?;
        // The display may still be animating the newly attached taskbar and
        // window. Collect hit targets after the composited frame is available.
        let composed = if cfg!(litedisplay) && image && h == 0 {
            Some(self.surface.pixels(h, b)?)
        } else {
            None
        };
        let stack = self.stack(h);
        let rev = id();
        let mut v = json!({"ok":true,"width":b.w,"height":b.h,"revision":rev,"scope":if h==0{"virtual"}else{"window"}});
        if h == 0 {
            v["windows"] = json!(self.rows(&stack, b));
            v["coordinate_space"] = json!("display_physical_px");
            v["display_backend"] = json!(backend::NAME);
            if let Some(seat) = self.clicked.get(&0).filter(|s| {
                s.valid()
                    && self.targets.get(&s.window).is_some_and(Target::live)
                    && self.work_target(s.window)
            }) {
                v["pointer"] = json!({"window":seat.window,"keyboard":true});
            }
            self.transients.clear();
            for &w in &stack {
                if binding::transient(w, &self.targets, b)
                    && let Ok(tag) = binding::Tag::bind(w)
                {
                    self.transients.insert(w, tag);
                }
            }
            if let Some(rows) = v["windows"].as_array_mut() {
                for row in rows {
                    row["popup"] = json!(self.transients.contains_key(&(num(row, "window") as H)));
                }
            }
        } else {
            v["target"] = info(h, false, self.targets[&h].moved)
        }
        if inspect {
            let controls = probe::query(h, "inspect", q, &V::Null, probe::PATIENT)?;
            v["fields"] = controls["fields"].clone();
            if flag(q, "tree") {
                v["tree"] = controls["tree"].clone()
            }
        }
        if image {
            let pixels = match composed {
                Some(frame) => frame,
                None => self.surface.pixels(h, b)?,
            };
            let region = if flag(q, "crop") {
                previous
                    .and_then(|old| pixels.diff(old))
                    .unwrap_or_else(|| pixels.full())
            } else {
                pixels.full()
            };
            let bytes = pixels.png(region)?;
            v["image_region"] = region.json();
            if let Some(path) = q["output"].as_str() {
                let f = std::path::Path::new(path);
                if !f.is_absolute() || !f.extension().is_some_and(|x| x.eq_ignore_ascii_case("png"))
                {
                    return Err(err("invalid_output"));
                }
                let mut file = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(f)
                    .map_err(|_| err("invalid_output"))?;
                file.write_all(&bytes).map_err(sys)?;
                v["path"] = json!(path)
            } else {
                v["png"] = json!(B64.encode(bytes))
            }
        }
        if b != self.area(h)? {
            return Err(err("stale_observation"));
        }
        self.seen.insert(
            h,
            Seen {
                dpi: if h != 0 {
                    unsafe { GetDpiForWindow(h as HWND) }
                } else {
                    0
                },
                logical: if h != 0 {
                    logical(h, false)
                } else {
                    Rect::default()
                },
                revision: rev,
                b,
                fields: v["fields"].clone(),
                positions: stack.iter().map(|w| rect(*w)).collect(),
                stack,
            },
        );
        Ok(v)
    }
    fn feedback(&mut self, h: H, q: &V, v: &mut V, base: &[H], before: Option<&Image>) -> R<()> {
        let cond = text(q, "after");
        let timeout = if q.get("timeout_ms").is_some() {
            num(q, "timeout_ms").clamp(100, 5000)
        } else {
            1500
        } as u64;
        let start = Instant::now();
        let mut matched = false;
        let mut issue = V::Null;
        let mut prior = None;
        let mut stable = Instant::now();
        while start.elapsed().as_millis() < timeout as u128 {
            self.life.guard()?;
            match cond {
                "element_appeared" | "element_enabled" | "element_disappeared" => {
                    match probe::query(
                        h,
                        "inspect",
                        &json!({"labels":true}),
                        &V::Null,
                        timeout
                            .saturating_sub(start.elapsed().as_millis() as u64)
                            .max(5),
                    ) {
                        Ok(s) => {
                            let present = s["tree"]["nodes"].as_array().unwrap().iter().any(|n| {
                                n["label"] == q["label"]
                                    && (cond != "element_enabled" || n["enabled"] == true)
                            });
                            matched = present != (cond == "element_disappeared")
                        }
                        Err(e) => {
                            issue = e["code"].clone();
                            break;
                        }
                    }
                }
                "window_appeared" => matched = !self.changed(h, base).is_empty(),
                "window_closed" => matched = base.iter().any(|w| !visible(*w)),
                "auto" | "stable" | "changed" => {
                    if let Ok(img) = self.surface.pixels(h, self.area(h)?) {
                        matched = if cond == "changed" {
                            before.is_some_and(|old| img.diff(old).is_some())
                        } else {
                            {
                                if prior.as_ref().is_none_or(|last| img.diff(last).is_some()) {
                                    stable = Instant::now()
                                }
                                stable.elapsed().as_millis() >= 110
                            }
                        };
                        prior = Some(img)
                    }
                }
                _ => return Err(err("invalid_condition")),
            }
            if matched {
                break;
            }
            sleep(50)
        }
        let appeared = self.changed(h, base);
        v["wait"] = json!({"matched":matched,"condition":cond,"error":issue,"elapsed_ms":start.elapsed().as_millis()as u64,"appeared":appeared,"appeared_windows":self.rows(&appeared,Rect::default())});
        match self.observe(h, false, true, q, before) {
            Ok(mut frame) => {
                for name in ["revision", "width", "height", "image_region", "png", "path"] {
                    if let Some(val) = frame.get_mut(name) {
                        v[name] = val.take()
                    }
                }
                frame["width"] = v["width"].clone();
                frame["height"] = v["height"].clone();
                frame["revision"] = v["revision"].clone();
                v["frame"] = frame
            }
            Err(e) => v["frame_unavailable"] = e["code"].clone(),
        }
        Ok(())
    }
    fn lookup(seen: &Seen, f: i64) -> R<&V> {
        seen.fields
            .as_array()
            .and_then(|a| a.iter().find(|x| num(x, "field") == f))
            .ok_or_else(|| err("unknown_field"))
    }
    fn field_action(&mut self, h: H, op: &str, q: &V, field: &V, attempted: &mut bool) -> R {
        self.life.guard()?;
        if !binding::enabled(h) || !self.targets.get(&h).is_some_and(Target::live) {
            return Err(err("target_changed"));
        }
        let work = self.work_target(h);
        let show = op != "read" && !flag(q, "no_marker") && (work || !self.shared);
        let pulse = if show {
            routing::feedback(h, field, work)
        } else {
            None
        };
        let before = focus::count();
        *attempted = op != "read";
        let mut request = q.clone();
        request["_target"] = json!(self.targets[&h].tag.token());
        request["_pause"] = json!(ipc::pause_name(&self.session));
        request["_bounds"] = client(h).json();
        let reply = probe::query(h, op, &request, field, probe::PATIENT);
        if let Some(p) = pulse {
            hud::mark(p, false, work)
        }
        let interfered = work && focus::count() != before;
        let receiver = num(field, "handle") as H;
        if interfered && receiver != 0 {
            self.routes.avoid_provider(receiver)
        }
        match reply {
            Ok(v) => {
                self.routes.remember_field(field, op, &v, interfered);
                Ok(v)
            }
            Err(e) => {
                if routing::unattempted(&e) {
                    *attempted = false
                }
                Err(e)
            }
        }
    }
    fn step(&mut self, h: H, seen: &Seen, q: &V, pts: &[input::Pt], attempted: &mut bool) -> R {
        let op = text(q, "action");
        let mut dest = h;
        let mut guard = focus::Protection::default();
        if h != 0 && !binding::enabled(h) && op != "read" {
            return Err(err("target_unavailable"));
        }
        if h != 0 && q["via"] == "foreground" && self.work_target(h) {
            return Err(err("work_screen_only"));
        }
        if h != 0 && self.work_target(h) && op != "read" && q["via"] != "foreground" {
            let owner = unsafe { GetAncestor(h as HWND, GA_ROOTOWNER) as H };
            if owner != h && self.targets.contains_key(&owner) && self.work_target(owner) {
                guard.hold(owner)?
            }
            guard.hold(h)?;
        }
        if matches!(
            op,
            "click"
                | "middle_click"
                | "hover"
                | "select"
                | "drag"
                | "right_click"
                | "double_click"
                | "scroll"
                | "cursor"
        ) {
            if h == 0 {
                dest = root(input::hit(pts[0]));
                let popup = self.transients.get(&dest).is_some_and(|tag| {
                    tag.live() && binding::transient(dest, &self.targets, seen.b)
                });
                if !self.work_target(dest)
                    || !binding::enabled(dest)
                    || (!popup && !self.targets.get(&dest).is_some_and(Target::live))
                {
                    return Err(err("occluded"));
                }
                if !popup {
                    guard.hold(dest)?;
                    present(dest);
                }
            } else if op == "cursor" {
                let p = pts[0];
                if !flag(q, "no_marker") && (!self.shared || self.work_target(h)) {
                    hud::mark(p, false, false);
                    sleep(95)
                }
                return Ok(json!({"ok":true,"screen_x":p.0,"screen_y":p.1,"effect":"verified"}));
            }
            if op == "select" {
                self.clicked.remove(&h);
                return Ok(json!({"ok":true,"selected":dest,"window":dest,"effect":"verified"}));
            }
            if q["via"] == "pen" && !self.work_target(dest) {
                return Err(err("virtual_unavailable"));
            }
            let recipient = input::hit(pts[0]);
            if root(recipient) != dest || pid(recipient) != pid(dest) {
                return Err(err("occluded"));
            }
            let tag = binding::Tag::bind(recipient)?;
            self.clicked.clear();
            let work = self.work_target(dest);
            // Old agent recipes request a synthetic pen. Windows promotes that
            // contact to the system pointer even on the extended display.
            let isolated = cfg!(feature = "hermes")
                && work
                && q["via"] == "pen"
                && matches!(op, "drag" | "click");
            let automatic = isolated || matches!(text(q, "via"), "" | "auto");
            let mut fallback = None;
            if automatic
                && op == "click"
                && self.targets.contains_key(&dest)
                && let Some((f, pattern)) = self.routes.click(dest, recipient, pts[0], &seen.fields)
            {
                self.check(h, seen)?;
                if !tag.live() || input::hit(pts[0]) != recipient {
                    return Err(err("target_changed"));
                }
                let mut request = q.clone();
                if pattern == "toggle" {
                    request["value"] = json!("invert")
                }
                match self.field_action(dest, pattern, &request, &f, attempted) {
                    Ok(mut v) => {
                        v["window"] = json!(dest);
                        v["selected_by"] = json!("control_pattern");
                        return Ok(v);
                    }
                    Err(e)
                        if !*attempted
                            && matches!(text(&e, "code"), "unknown_field" | "uia_unavailable") =>
                    {
                        self.routes.avoid_provider(recipient);
                        fallback = Some("control_pattern")
                    }
                    Err(e) => return Err(e),
                }
            }
            let skip_contact = automatic
                && work
                && !flag(q, "gesture-panel")
                && self.routes.prefer_messages(recipient);
            if skip_contact
                && op == "drag"
                && class(recipient) == "Microsoft.UI.Content.DesktopChildSiteBridge"
            {
                return fail(
                    "contact_backoff",
                    "Touch input recently failed on this surface. No drag was sent. Inspect the current canvas before trying again.",
                );
            }
            let mut options = q.clone();
            if isolated {
                options["via"] = json!("auto");
            }
            if self.explicit_pad {
                options["pad-assist"] = json!(true)
            }
            let dispatch = |options: &V, attempted: &mut bool| {
                input::gesture(
                    dest,
                    pts,
                    options,
                    work,
                    self.shared,
                    self.transients.get(&dest).is_some_and(binding::Tag::live),
                    attempted,
                    || {
                        self.life.guard()?;
                        if !tag.live() || !binding::enabled(dest) || self.area(h)? != seen.b {
                            return Err(err("target_changed"));
                        }
                        Ok(())
                    },
                )
            };
            let mut posted = options.clone();
            posted["via"] = json!("message");
            let mut outcome =
                match dispatch(if skip_contact { &posted } else { &options }, attempted) {
                    Ok(v) => v,
                    Err(e)
                        if automatic
                            && work
                            && !*attempted
                            && matches!(
                                text(&e, "code"),
                                "no_anchor"
                                    | "contact_unsupported"
                                    | "contact_unavailable"
                                    | "anchor_covered"
                            ) =>
                    {
                        self.check(h, seen)?;
                        if !tag.live() || input::hit(pts[0]) != recipient {
                            return Err(err("target_changed"));
                        }
                        fallback = Some("work_contact");
                        let v = dispatch(&posted, attempted)?;
                        self.routes.avoid_touch(recipient);
                        v
                    }
                    Err(e) => return Err(e),
                };
            if let Some(from) = fallback {
                outcome["fallback_from"] = json!(from)
            }
            if skip_contact {
                outcome["selected_by"] = json!("recent_contact_issue")
            }
            if isolated {
                outcome["requested_via"] = json!("pen");
                outcome["selected_by"] = json!("keep_system_pointer_free");
            }
            outcome["window"] = json!(dest);
            if op == "click"
                && num(&outcome, "recipient") == recipient as i64
                && let Some(seat) = binding::Seat::new(dest, recipient, pts[0], tag)
            {
                self.clicked.insert(h, seat);
            }
            return Ok(outcome);
        }
        let clicked = if matches!(op, "key" | "type" | "paste")
            && q.get("field").is_none()
            && q["via"] != "foreground"
        {
            match self.clicked.get(&h) {
                Some(s) if s.valid() && self.targets.get(&s.window).is_some_and(Target::live) => {
                    s.child
                }
                Some(_) => return Err(err("target_changed")),
                None => 0,
            }
        } else {
            0
        };
        if h == 0 {
            dest = root(clicked);
            if !self.targets.contains_key(&dest) || !self.work_target(dest) {
                return Err(err("not_attached"));
            }
        }
        if op == "fill" {
            self.clicked.clear();
            let entries = q["entries"]
                .as_array()
                .ok_or_else(|| err("invalid_entries"))?;
            if entries.is_empty() || entries.len() > 8 {
                return Err(err("invalid_entries"));
            }
            let mut unique = std::collections::HashSet::new();
            for row in entries {
                let f = num(row, "field");
                if !unique.insert(f) || text(row, "text").is_empty() {
                    return Err(err("invalid_entries"));
                }
                let field = Self::lookup(seen, f)?;
                if field["role"] != "edit" {
                    return Err(err("invalid_entries"));
                }
                if probe::query(h, "read", row, field, probe::PATIENT)?["text"] != "" {
                    return Err(err("occupied_field"));
                }
            }
            for (index, row) in entries.iter().enumerate() {
                self.check(h, seen)?;
                let mut started = false;
                let result = self.field_action(
                    h,
                    "type",
                    row,
                    Self::lookup(seen, num(row, "field"))?,
                    &mut started,
                );
                *attempted |= started;
                if result.map_err(|mut e| {
                    e["verified_fields"] = json!(index);
                    e
                })?["effect"]
                    != "verified"
                {
                    let mut e = err("fill_interrupted");
                    e["verified_fields"] = json!(index);
                    return Err(e);
                }
            }
            return Ok(json!({"ok":true,"effect":"verified","route":"verified_fill"}));
        }
        if q.get("field").is_some() {
            let f = Self::lookup(seen, num(q, "field"))?;
            if op != "read" {
                self.clicked.clear()
            }
            return self.field_action(h, op, q, f, attempted);
        }
        if op == "type" && clicked != 0 && input::is_edit(clicked) && q["via"] != "foreground" {
            let cached = self.routes.field(clicked, "edit");
            let find = |rows: &V| {
                rows.as_array()?
                    .iter()
                    .find(|f| num(f, "handle") == clicked as i64 && f["role"] == "edit")
                    .cloned()
            };
            let field = if let Some(f) = find(&seen.fields).or_else(|| cached.clone()) {
                f
            } else {
                let all = probe::query(dest, "inspect", &V::Null, &V::Null, probe::PATIENT)?;
                find(&all["fields"]).ok_or_else(|| err("target_changed"))?
            };
            self.check(h, seen)?;
            if !self.clicked.get(&h).is_some_and(binding::Seat::valid) {
                return Err(err("target_changed"));
            }
            let mut v = self.field_action(dest, "type", q, &field, attempted)?;
            v["selected_by"] = json!(if cached.is_some() {
                "verified_edit"
            } else {
                "clicked_edit"
            });
            return Ok(v);
        }
        if !matches!(op, "key" | "type" | "paste") {
            return Err(err("unknown_field"));
        }
        if self.work_target(dest) && q["via"] == "foreground" {
            return Err(err("work_screen_only"));
        }
        if h == 0 {
            guard.hold(dest)?;
        }
        let reply = input::keyboard(dest, q, clicked, attempted, || {
            self.life.guard()?;
            if self.area(h)? != seen.b
                || !self.targets.get(&dest).is_some_and(Target::live)
                || self.clicked.get(&h).is_some_and(|s| !s.valid())
            {
                return Err(err("target_changed"));
            }
            Ok(())
        });
        if op == "key"
            && matches!(
                text(q, "key").to_ascii_lowercase().as_str(),
                "enter" | "escape" | "esc" | "tab" | "return"
            )
        {
            self.clicked.clear()
        }
        reply
    }
    pub fn execute(&mut self, h: H, q: &V) -> R {
        let cmd = text(q, "command");
        let seen = self
            .seen
            .get(&h)
            .filter(|s| s.revision == text(q, "revision"))
            .cloned()
            .ok_or_else(|| err("stale_observation"))?;
        if self.check(h, &seen).is_err() {
            self.seen.remove(&h);
            return Err(err("stale_observation"));
        }
        let many = cmd == "sequence";
        let mut one = q.clone();
        one["action"] = json!(cmd);
        let steps = if many {
            q["actions"]
                .as_array()
                .ok_or_else(|| err("invalid_actions"))?
                .as_slice()
        } else {
            std::slice::from_ref(&one)
        };
        if steps.is_empty() || steps.len() > 64 {
            return Err(err("invalid_actions"));
        }
        let prep = |s: &V| -> R<Vec<Vec<input::Pt>>> {
            let op = text(s, "action");
            if !matches!(
                text(s, "via"),
                "" | "auto" | "uia" | "message" | "pen" | "foreground"
            ) {
                return Err(err("invalid_method"));
            }
            if many && s.get("action").is_none() {
                return Err(err("invalid_step"));
            }
            if op == "type" && (text(s, "text").is_empty() || text(s, "text").contains('\0')) {
                return Err(err("invalid_value"));
            }
            if !INPUTS.contains(&op) && !(op == "replace" && !many) && !(op == "read" && !many) {
                return Err(err("invalid_action"));
            }
            if many
                && [
                    "window", "session", "display", "revision", "command", "after", "output",
                ]
                .iter()
                .any(|k| s.get(*k).is_some())
            {
                return Err(err("invalid_step"));
            }
            if !(0..=5000).contains(&num(s, "delay_ms")) {
                return Err(err("invalid_delay"));
            }
            let paths = if matches!(
                op,
                "click"
                    | "middle_click"
                    | "hover"
                    | "select"
                    | "drag"
                    | "right_click"
                    | "double_click"
                    | "scroll"
                    | "cursor"
            ) {
                input::points(s, seen.b).map_err(|e| {
                    if h == 0 && e["code"] == "outside_window" {
                        err("outside_display")
                    } else {
                        e
                    }
                })?
            } else {
                vec![Vec::new()]
            };
            if op == "scroll" && !matches!(num(s,"steps"),-50..=-1|1..=50) {
                return Err(err("invalid_steps"));
            }
            if op == "key" {
                input::keys(text(s, "key"))?;
            }
            if op == "paste" {
                clipboard::Content::from(s)?;
            }
            if flag(s, "gesture-panel")
                && (!flag(s, "motion-stats")
                    || many
                    || op != "drag"
                    || cfg!(feature = "hermes")
                    || self.session.starts_with("mcp-"))
            {
                return Err(err("unsupported_panel"));
            }
            if s.get("field").is_some() {
                Self::lookup(&seen, num(s, "field"))?;
            }
            Ok(paths)
        };
        let mut plan = Vec::with_capacity(steps.len());
        let mut count = 0;
        for (i, step) in steps.iter().enumerate() {
            plan.push(prep(step).and_then(|paths| {
                count += paths.len();
                if count > 64 {
                    return fail("invalid_actions", "Split the sequence into batches of at most 64 actions, counting each SVG subpath as one drag.");
                }
                Ok(paths)
            }).map_err(|mut e| {
                e["completed"] = json!(0);
                e["failed_step"] = json!(i + 1);
                e["failed_step_attempted"] = json!(false);
                e
            })?);
        }
        let background = flag(q, "background");
        if background && (!many || q.get("output").is_some()) {
            return Err(err("invalid_argument"));
        }
        let receipt = tasks::begin(self, h, steps.len(), background);
        if background {
            self.pending = Some(Plan {
                h,
                seen,
                request: q.clone(),
                paths: plan,
            });
            return Ok(receipt);
        }
        let result = self.run_actions(h, q, &seen, steps, &plan);
        tasks::finish(&result);
        result
    }

    pub fn drain_pending(&mut self) {
        if let Some(Plan {
            h,
            seen,
            request,
            paths,
        }) = self.pending.take()
        {
            let result = self.run_actions(
                h,
                &request,
                &seen,
                request["actions"].as_array().unwrap(),
                &paths,
            );
            tasks::finish(&result);
        }
    }

    fn run_actions(
        &mut self,
        h: H,
        q: &V,
        seen: &Seen,
        steps: &[V],
        plan: &[Vec<Vec<input::Pt>>],
    ) -> R {
        let cmd = text(q, "command");
        let many = cmd == "sequence";
        let before = if q["after"] == "changed" || flag(q, "crop") {
            Some(self.surface.pixels(h, seen.b)?)
        } else {
            None
        };
        if !matches!(cmd, "read" | "cursor") {
            self.seen.clear();
        }
        let _shield = self
            .work
            .as_ref()
            .filter(|_| !matches!(cmd, "read" | "cursor"))
            .map(|s| focus::Shield::raise(s, &self.targets));
        let mut results = vec![];
        let mut error = None;
        let mut settle_budget = Duration::from_millis(1500);
        for (i, s) in steps.iter().enumerate() {
            let mut attempted = false;
            let before = fg();
            let r: R = (|| {
                tasks::boundary(&self.life)?;
                let mut ms = num(s, "delay_ms");
                while ms > 0 {
                    tasks::boundary(&self.life)?;
                    sleep(ms.min(15) as u64);
                    ms -= 15
                }
                if i > 0
                    && steps[i - 1]["action"] == "drag"
                    && matches!(text(s, "action"), "drag" | "click")
                {
                    self.settle_after_drag(h, seen, &mut settle_budget)?;
                } else if i > 0
                    && h != 0
                    && s.get("delay_ms").is_none()
                    && matches!(text(&steps[i - 1], "action"), "click" | "double_click")
                    && matches!(text(s, "action"), "type" | "key" | "paste")
                {
                    self.settle_after_click(h, seen)?;
                    self.check(h, seen)?;
                } else {
                    self.check(h, seen)?;
                }
                let modal_parent = if self.work.is_some()
                    && matches!(
                        text(s, "action"),
                        "click" | "key" | "paste" | "invoke" | "double_click"
                    ) {
                    let candidate = if h != 0 {
                        h
                    } else {
                        plan[i][0]
                            .first()
                            .copied()
                            .map(|p| root(input::hit(p)))
                            .unwrap_or_default()
                    };
                    self.targets
                        .get(&candidate)
                        .filter(|t| {
                            t.moved
                                && self.work_target(candidate)
                                && unsafe { IsWindowEnabled(candidate as HWND) != 0 }
                        })
                        .map(|t| {
                            (
                                candidate,
                                t.pid,
                                windows()
                                    .into_iter()
                                    .filter(|&w| pid(w) == t.pid)
                                    .collect::<Vec<_>>(),
                            )
                        })
                } else {
                    None
                };
                let primary = fg();
                let stamp = input::stamp();
                self.pending_popup = None;
                let paths = &plan[i];
                let mut out = self.step(h, seen, s, &paths[0], &mut attempted)?;
                for (index, pts) in paths.iter().enumerate().skip(1) {
                    tasks::boundary(&self.life)?;
                    let mut started = false;
                    let part = self
                        .settle_after_drag(h, seen, &mut settle_budget)
                        .and_then(|_| self.step(h, seen, s, pts, &mut started))
                        .map_err(|mut e| {
                            e["completed_subpaths"] = json!(index);
                            e["failed_subpath"] = json!(index + 1);
                            e["failed_subpath_attempted"] = json!(started);
                            e
                        })?;
                    if part["input"]["touchpad_stalled"] == true {
                        out["input"]["touchpad_stalled"] = json!(true);
                        out["input"]["touchpad_stall_ms"] = json!(
                            num(&out["input"], "touchpad_stall_ms")
                                .max(num(&part["input"], "touchpad_stall_ms"))
                        );
                    }
                    out["completed_subpaths"] = json!(index + 1);
                    if let Some(samples) = part["input"].get("busy_cursor_samples") {
                        for phase in ["before", "during", "after"] {
                            out["input"]["busy_cursor_samples"][phase] = json!(
                                num(&out["input"]["busy_cursor_samples"], phase)
                                    + num(samples, phase)
                            );
                        }
                    }
                }
                if let Some((parent, process, previous)) = modal_parent {
                    if let Some(popup) =
                        self.follow_modal(parent, process, &previous, primary, stamp)
                    {
                        out["dialog_window"] = json!(popup);
                    } else {
                        let now = Instant::now();
                        self.pending_popup = Some(PopupWait {
                            parent,
                            process,
                            previous,
                            primary,
                            stamp,
                            next: now + Duration::from_millis(45),
                            deadline: now + Duration::from_secs(2),
                        });
                    }
                }
                Ok(out)
            })();
            focus::sample(before);
            let activated = before != fg();
            match r {
                Ok(mut v) => {
                    if activated {
                        v["foreground_changed"] = json!(true);
                    }
                    v["action"] = s["action"].clone();
                    let unknown = v["effect"] == "unknown";
                    results.push(v);
                    tasks::advance(results.len());
                    if unknown && i + 1 < steps.len() {
                        error = Some(err("unverified"));
                        break;
                    }
                }
                Err(mut e) => {
                    if i == 0 && !attempted && e["code"] == "occupied_field" {
                        self.seen.insert(h, seen.clone());
                        attempted = false;
                    }
                    e["failed_step"] = json!(i + 1);
                    e["failed_step_attempted"] = json!(attempted);
                    e["effect"] = json!(if attempted {
                        "unknown"
                    } else {
                        "not_attempted"
                    });
                    error = Some(e);
                    break;
                }
            }
        }
        let mut v = if let Some(mut e) = error {
            e["completed"] = json!(results.len());
            let ids = self.changed(h, &seen.stack);
            e["appeared_windows"] = json!(self.rows(&ids, Rect::default()));
            e["results"] = json!(results);
            e
        } else if many {
            json!({"ok":true,"completed":results.len(),"effect":if results.iter().all(|r|r["effect"]=="verified"){"verified"}else{"unverified"},"results":results})
        } else {
            results.pop().unwrap()
        };
        if q.get("after").is_some()
            && !self.life.expired()
            && !tasks::cancelled()
            && let Err(e) = self.feedback(h, q, &mut v, &seen.stack, before.as_ref())
        {
            v["frame_unavailable"] = e["code"].clone();
            if v["ok"] == true {
                v["ok"] = json!(false);
                for key in ["code", "error", "message"] {
                    v[key] = e[key].clone();
                }
            }
        }
        if v["ok"] == false { Err(v) } else { Ok(v) }
    }
    // File pickers and export dialogs may appear after the input reply.
    pub fn poll_popup(&mut self) {
        if self
            .pending_popup
            .as_ref()
            .is_none_or(|p| p.next > Instant::now())
        {
            return;
        }
        let Some(mut pending) = self.pending_popup.take() else {
            return;
        };
        if pending.deadline < Instant::now()
            || self.paused
            || !self
                .targets
                .get(&pending.parent)
                .is_some_and(|t| t.live() && t.moved)
        {
            return;
        }
        if self
            .follow_modal(
                pending.parent,
                pending.process,
                &pending.previous,
                pending.primary,
                pending.stamp,
            )
            .is_none()
        {
            pending.next = Instant::now() + Duration::from_millis(65);
            self.pending_popup = Some(pending);
        }
    }
    // Some Qt dialogs have no GW_OWNER. Follow a newly blocked window's dialog,
    // or the single new window the same app opened from a work-screen click
    // (a detached chat or a viewer), never another existing document.
    fn follow_modal(
        &mut self,
        h: H,
        p: u32,
        previous: &[H],
        primary: H,
        stamp: Option<u32>,
    ) -> Option<H> {
        let work = self.work.clone()?;
        if pid(h) != p {
            return None;
        }
        for _ in 0..6 {
            self.life.guard().ok()?;
            if pid(h) != p || self.area(0).is_err() {
                return None;
            }
            let blocked = unsafe { IsWindowEnabled(h as HWND) == 0 };
            let children: Vec<_> = windows()
                .into_iter()
                .filter(|&w| {
                    if previous.contains(&w) || self.targets.contains_key(&w) || pid(w) != p {
                        return false;
                    }
                    let b = client(w);
                    if b.w < 120
                        || b.h < 64
                        || title(w).is_empty()
                        || unsafe { IsWindowEnabled(w as HWND) == 0 || IsIconic(w as HWND) != 0 }
                    {
                        return false;
                    }
                    let owner = unsafe { GetWindow(w as HWND, GW_OWNER) as H };
                    if !blocked {
                        return owner == 0 || owner == h;
                    }
                    owner == h
                        || owner == 0
                            && self.targets.values().filter(|t| t.pid == p).count() == 1
                            && (fg() == w || class(w) == class(h))
                })
                .collect();
            if children.len() > 1 {
                return None;
            }
            if let Some(&w) = children.first() {
                let mut target = Target::new(w, p).ok()?;
                if !self.work_target(w) {
                    target.place(work.area, false).ok()?;
                }
                // Restore once if the new modal took focus and the user has not intervened.
                if primary != 0
                    && pid(primary) != p
                    && visible(primary)
                    && display::at(primary) != work.name
                    && stamp.is_some()
                    && fg() == w
                    && input::stamp() == stamp
                {
                    unsafe {
                        SetForegroundWindow(primary as HWND);
                    }
                }
                self.targets.insert(w, target);
                self.clicked.clear();
                self.seen.clear();
                focus::track(&self.targets, self.work.as_ref());
                return Some(w);
            }
            sleep(38);
        }
        None
    }
    pub fn dispatch(&mut self, q: &V) -> R {
        let cmd = text(q, "command");
        let h = num(q, "window") as H;
        if !self.session.is_empty() && ipc::label(q) != self.session {
            return Err(err(if self.life.expired() {
                "worker_draining"
            } else {
                "workspace_busy"
            }));
        }
        self.targets.retain(|_, t| t.live());
        focus::track(&self.targets, self.work.as_ref());
        match cmd {
            "status" | "displays" | "peek" => {
                let mut v = self.status();
                let task = tasks::last(&self.session);
                if !task.is_null() {
                    v["task"] = task;
                }
                return Ok(v);
            }
            "windows" => return Ok(list(q)),
            "start" => return self.start(q, flag(q, "virtual")),
            #[cfg(feature = "hermes")]
            "_gateway" => return self.gateway(q),
            "stop" => {
                self.stop = true;
                self.cleanup()?;
                return Ok(json!({"ok":true,"stopped":true}));
            }
            "pause" | "takeback" | "resume" | "return-all" => {
                contact::reset();
                pad::stop();
                self.paused = matches!(cmd, "pause" | "takeback");
                self.routes.reset();
                self.transients.clear();
                self.seen.clear();
                self.clicked.clear();
                hud::clear();
                chrome::update(self.paused, String::new());
                if !self.paused {
                    self.life.pause.reset();
                }
                if matches!(cmd, "takeback" | "return-all") {
                    self.targets.clear();
                    focus::track(&self.targets, self.work.as_ref());
                }
                return Ok(self.status());
            }
            _ => {}
        }
        if self.session.is_empty() {
            return Err(err("not_started"));
        }
        self.life.guard()?;
        if h == 0 && q["display"] != "virtual" {
            return Err(err("invalid_target"));
        }
        let target = h;
        if q.get("after").is_some()
            && !matches!(
                text(q, "after"),
                "stable"
                    | "auto"
                    | "changed"
                    | "element_enabled"
                    | "element_appeared"
                    | "element_disappeared"
                    | "window_appeared"
                    | "window_closed"
            )
        {
            return Err(err("invalid_condition"));
        }
        if (q["display"] == "virtual" && h != 0 && cmd != "move")
            || h == 0 && matches!(cmd, "inspect" | "read" | "attach" | "move" | "release")
        {
            return Err(err("invalid_target"));
        }
        if q["via"] == "pen" && self.work.is_none() {
            return Err(err("virtual_unavailable"));
        }
        match cmd {
            "move" | "attach" => self.bind(
                h,
                num(q, "pid") as _,
                if cmd == "move" {
                    text(q, "display")
                } else {
                    ""
                },
                flag(q, "fit"),
            ),
            "release" => self.release(h, q),
            "inspect" | "capture" | "observe" => {
                if q["display"] == "virtual" && self.work.is_none() {
                    return Err(err("virtual_unavailable"));
                }
                if cmd == "capture" && q.get("after").is_some() {
                    let mut v = json!({"ok":true});
                    let first = if q["after"] == "changed" || flag(q, "crop") {
                        Some(self.surface.pixels(target, self.area(target)?)?)
                    } else {
                        None
                    };
                    self.feedback(target, q, &mut v, &self.stack(target), first.as_ref())?;
                    Ok(v)
                } else {
                    self.observe(
                        target,
                        cmd == "inspect",
                        cmd == "capture" || flag(q, "image") || q.get("output").is_some(),
                        q,
                        None,
                    )
                }
            }
            _ => self.execute(target, q),
        }
    }
}
