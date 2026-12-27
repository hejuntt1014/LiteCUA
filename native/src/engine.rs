use super::*;
use crate::display::Screen;
use std::sync::Arc;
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
// Actions a sequence step may aim at a control by name, looked up when the step runs.
const NAMED: &[&str] = &[
    "wait", "click", "middle_click", "hover", "right_click", "double_click", "type", "invoke",
    "toggle", "choose", "expand", "collapse", "range", "scroll_to",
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
    // The size of the image the agent points at, which may be a smaller copy.
    pub view: (i32, i32),
}
impl Seen {
    // A filtered list may hide a control that covers the same point.
    fn all_fields(&self) -> &V {
        if self.fields[0].get("_filter").is_some() { &V::Null } else { &self.fields }
    }
}
/// Image quality for a request. 100 is lossless, which stays the default outside MCP.
pub fn quality(q: &V) -> i64 {
    if q.get("quality").is_some() { num(q, "quality") } else { 100 }
}
/// Encode an image for a request. The extension of an output file selects its format.
/// Otherwise a JPEG is used only where it is clearly smaller. Returns the key in the result.
pub fn encode(image: &Image, r: Rect, q: &V) -> R<(&'static str, Vec<u8>)> {
    if let Some(path) = q["output"].as_str() {
        let f = std::path::Path::new(path);
        let ext = f.extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase();
        return match ext.as_str() {
            "png" if f.is_absolute() && quality(q) == 100 => Ok(("png", image.png(r)?)),
            "jpg" | "jpeg" if f.is_absolute() => {
                Ok(("jpeg", image.jpeg(r, if q.get("quality").is_some() { quality(q) } else { 90 })?))
            }
            _ => Err(err("invalid_output")),
        };
    }
    if quality(q) < 100 && image.busy(r) {
        return Ok(("jpeg", image.jpeg(r, quality(q))?));
    }
    let png = image.png(r)?;
    // Flat interfaces are small without any loss.
    if quality(q) < 100 && png.len() > 100_000 {
        let jpeg = image.jpeg(r, quality(q))?;
        if jpeg.len() < png.len() / 4 * 3 {
            return Ok(("jpeg", jpeg));
        }
    }
    Ok(("png", png))
}
/// The image size for a request, keeping proportions. Never larger than the target.
pub fn view_size(q: &V, b: Rect) -> R<(i32, i32)> {
    if !(30..=100).contains(&quality(q)) {
        return fail("invalid_argument", "quality must be from 30 to 100.");
    }
    if q.get("max_side").is_none() {
        return Ok((b.w, b.h));
    }
    let side = num(q, "max_side");
    if !(200..=8192).contains(&side) {
        return fail("invalid_argument", "max_side must be from 200 to 8192.");
    }
    let long = b.w.max(b.h) as i64;
    if side >= long {
        return Ok((b.w, b.h));
    }
    let fit = |v: i32| ((v as i64 * side + long / 2) / long).max(1) as i32;
    Ok((fit(b.w), fit(b.h)))
}
// Convert a rectangle in target pixels to the pixels of the agent's image.
fn to_view(r: &mut V, b: Rect, view: (i32, i32)) {
    for (at, size, from, to) in [("x", "width", b.w, view.0), ("y", "height", b.h, view.1)] {
        let edge = |v: i64| (v as f64 * to as f64 / from as f64).round() as i64;
        let (a, z) = (num(r, at), num(r, at) + num(r, size));
        r[at] = json!(edge(a));
        r[size] = json!(if z > a { (edge(z) - edge(a)).max(1) } else { 0 });
    }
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
    scene: Option<Scene>,
    // The last image given to the agent, to tell it when an action changed nothing.
    frame: Option<(String, Arc<Image>)>,
    // The last whole image the agent holds for a target, for skip_unchanged.
    given: Option<(H, (i32, i32), Arc<Image>)>,
    // Focus to return once the list or dialog an action opened is gone.
    owed: Option<focus::Debt>,
    // Windows whose web content has been given time to appear.
    awake: std::collections::HashSet<H>,
    pub seen: HashMap<H, Seen>,
    pub clicked: HashMap<H, binding::Seat>,
    pub transients: HashMap<H, binding::Tag>,
    #[cfg(feature = "hermes")]
    pub gw: gateway::State,
}
// What another session may know: that the desktop is in use, not what is on it.
pub fn outsider(mut status: V) -> V {
    status["busy"] = json!(true);
    status["windows"] = json!([]);
    status["message"] = json!("Another session is using LiteCUA. Input stays with it until it finishes.");
    status
}
fn covered(by: H, work: bool) -> V {
    let mut e = err("occluded");
    if by != 0 {
        e["covered_by"] = json!({"window":by,"pid":pid(by),"app":app(pid(content(by)))});
    }
    if !work {
        e["message"] = json!("Another window covers this point on the user's screen. Use inspect and its field actions, move the window with placement=work, or call use_window with placement=here and raise=true if the user agrees.");
    }
    e
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}
impl Session {
    pub fn cleanup(&mut self) -> R<()> {
        clipboard::settle_late(true);
        self.scene = None;
        self.frame = None;
        self.given = None;
        if let Some(debt) = self.owed.take() {
            debt.pay();
        }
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
            let scene = Scene::take();
            let closed = self.surface.close();
            for wait in [120, 250] {
                sleep(wait);
                scene.tidy(None, &self.targets, true);
            }
            closed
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
        let status = json!({"ok":true,"version":engine,"engine_version":engine,"driver_version":version,"display_backend":backend::NAME,"running":!self.session.is_empty(),"driver_installed":installed,"pointer_mode":if self.shared{"shared"}else{"independent"},"display_active":self.work.is_some(),"displays":screens,"windows":entries,"paused":self.paused,"route":if self.work.is_some(){"work"}else{"main"},"pad_assist":pad::available(),"foreground_entries":focus::count(),"foreground_returned":focus::returned(),"routing":self.routes.summary(),"capabilities":{"window_capture":true,"action_observation":true,"action_sequence":true,"key_repeat":true,"background_sequence":true,"task_control":true,"live_preview":true,"inspect_image":true,"inspect_tree":true,"foreground_input":env::var_os("LITE_CONTROL_SESSION").is_none(),"control_patterns":true,"virtual_display":true,"display_actions":["observe","capture","select","click","hover","scroll","drag","right_click","double_click","type","key","paste","sequence"],"work_pointer":true,"mixed_windows":true,"touchpad_assist":true,"touchpad_gestures":true,"independent_pointer":true,"actions":INPUTS,"sequence":true,"inspect":true,"tree":true,"feedback":true}});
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
        // Windows a crashed worker left behind go home before the screen is used again.
        if self.targets.is_empty() && self.work.is_none() {
            recover();
        }
        let scene = (work && self.work.is_none()).then(Scene::take);
        if work && self.work.is_none() {
            self.work = Some(self.surface.open().map_err(|mut e| {
                if self.targets.is_empty() && q["command"] != "_gateway" {
                    self.stop = true
                }
                e["diagnostic"] = display::diagnose();
                e
            })?);
            self.life.closed.reset();
            if let (Some(scene), Some(screen)) = (&scene, &self.work) {
                scene.tidy(Some(screen), &self.targets, true);
            }
            self.scene = scene;
        }
        chrome::session(label);
        hud::start(self.work.clone());
        Ok(self.status())
    }
    /// Undo window moves that attaching the work screen caused.
    pub fn tidy(&mut self) {
        if let (Some(scene), Some(work)) = (&self.scene, &self.work) {
            scene.tidy(Some(work), &self.targets, false);
            if scene.over() {
                self.scene = None;
            }
        }
    }
    pub fn bind(&mut self, h: H, p: u32, to: &str, fit: bool) -> R {
        if fit && to != "virtual" {
            return Err(err("invalid_target"));
        }
        self.surface.verify()?;
        if let std::collections::hash_map::Entry::Vacant(entry) = self.targets.entry(h) {
            let mut target = Target::new(h, p)?;
            if let Some(scene) = &self.scene {
                scene.origin(&mut target);
            }
            entry.insert(target);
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
                t.settled()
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
        if !t.live() || !visible(h) {
            return Err(err("target_changed"));
        }
        if unsafe { IsIconic(h as HWND) != 0 } {
            return Err(err("minimized"));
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
                    // A file picker can run in another process while it blocks its owner.
                    pid(w) == pid(h)
                        || unsafe {
                            GetWindow(w as HWND, GW_OWNER) as H == h
                                && IsWindowEnabled(h as HWND) == 0
                        }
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
    fn settle_after_click(&self, h: H, seen: &Seen, limit: u64) -> R<()> {
        let started = Instant::now();
        let mut last: Option<Vec<u8>> = None;
        let mut calm = 0;
        sleep(120);
        while started.elapsed() < Duration::from_millis(limit) {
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
        if h != 0 && unsafe { IsHungAppWindow(h as HWND) } != 0 {
            return Err(err("target_hung"));
        }
        if self.work_target(h) && h != 0 {
            present(h)
        }
        let b = self.area(h)?;
        let view = view_size(q, b)?;
        // The display may still be animating the newly attached taskbar and
        // window. Collect hit targets after the composited frame is available.
        let composed = if cfg!(litedisplay) && image && h == 0 {
            Some(self.surface.pixels(h, b)?)
        } else {
            None
        };
        let stack = self.stack(h);
        let rev = id();
        let mut v = json!({"ok":true,"width":view.0,"height":view.1,"revision":rev,"scope":if h==0{"virtual"}else{"window"}});
        if view != (b.w, b.h) {
            v["source_width"] = json!(b.w);
            v["source_height"] = json!(b.h);
        }
        if h == 0 {
            v["windows"] = json!(self.rows(&stack, b));
            v["coordinate_space"] = json!(if view == (b.w, b.h) {
                "display_physical_px"
            } else {
                "image_px"
            });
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
        let mut filter = V::Null;
        let mut given = None;
        if inspect {
            let mut controls = probe::query(h, "inspect", q, &V::Null, probe::PATIENT)?;
            // Chromium builds its accessibility tree on the first request, so the
            // first answer has the browser frame but not the page.
            if self.awake.insert(h) && input::web_view(h) {
                let empty = |c: &V| c["page"] != true;
                let started = Instant::now();
                while empty(&controls) && started.elapsed() < Duration::from_millis(2500) {
                    self.life.guard()?;
                    sleep(250);
                    controls = probe::query(h, "inspect", q, &V::Null, probe::PATIENT)?;
                }
            }
            v["fields"] = controls["fields"].clone();
            if flag(q, "tree") {
                v["tree"] = controls["tree"].clone()
            }
            if !text(q, "role").is_empty() || !text(q, "name_contains").is_empty() || flag(q, "_every") {
                filter = json!({"role":q["role"],"name_contains":q["name_contains"],"_every":q["_every"]});
                v["truncated"] = controls["tree"]["truncated"].clone();
                // More matches than fields: the rest are off screen or cannot be operated.
                v["matched"] = json!(controls["tree"]["nodes"].as_array().map_or(0, Vec::len));
            }
        }
        if image {
            let pixels = match composed {
                Some(frame) => frame,
                None => self.surface.pixels(h, b)?,
            };
            let same = flag(q, "skip_unchanged")
                && self.given.as_ref().is_some_and(|(target, size, old)| {
                    (*target, *size) == (h, view) && pixels.diff(old).is_none()
                });
            let region = if flag(q, "crop") {
                previous
                    .and_then(|old| pixels.diff(old))
                    .unwrap_or_else(|| pixels.full())
            } else {
                pixels.full()
            };
            // A crop alone does not show the agent what else has changed.
            let whole = same || region == pixels.full();
            if same {
                v["frame_unchanged"] = json!(true);
                v["image_omitted"] = json!(true);
            } else {
            let (region, (kind, bytes)) = if view == (b.w, b.h) {
                (region, encode(&pixels, region, q)?)
            } else {
                let small = pixels.shrink(view.0, view.1);
                let mut part = region.json();
                to_view(&mut part, b, view);
                let part = routing::bounds(&json!({"bounds":part}), Rect::default());
                (part, encode(&small, part, q)?)
            };
            v["image_region"] = region.json();
            if let Some(path) = q["output"].as_str() {
                let mut file = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(path)
                    .map_err(|_| err("invalid_output"))?;
                file.write_all(&bytes).map_err(sys)?;
                v["path"] = json!(path)
            } else {
                v[kind] = json!(B64.encode(bytes))
            }
            }
            let pixels = Arc::new(pixels);
            given = Some(whole.then(|| (h, view, pixels.clone())));
            self.frame = Some((rev.clone(), pixels));
        }
        if b != self.area(h)? {
            return Err(err("stale_observation"));
        }
        let mut fields = v["fields"].clone();
        // An action finds its field by repeating this inspection, filter included.
        if !filter.is_null() {
            for field in fields.as_array_mut().into_iter().flatten() {
                field["_filter"] = filter.clone();
            }
        }
        if view != (b.w, b.h) {
            for (list, key) in [("fields", "bounds"), ("windows", "client")] {
                for row in v.get_mut(list).and_then(V::as_array_mut).into_iter().flatten() {
                    to_view(&mut row[key], b, view);
                }
            }
            if let Some(nodes) = v.get_mut("tree").and_then(|t| t["nodes"].as_array_mut()) {
                for node in nodes {
                    to_view(&mut node["bounds"], b, view);
                }
            }
        }
        self.seen.insert(
            h,
            Seen {
                view,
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
                fields,
                positions: stack.iter().map(|w| rect(*w)).collect(),
                stack,
            },
        );
        if let Some(given) = given {
            self.given = given;
        }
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
                for name in [
                    "revision",
                    "width",
                    "height",
                    "source_width",
                    "source_height",
                    "image_region",
                    "image_omitted",
                    "frame_unchanged",
                    "png",
                    "jpeg",
                    "path",
                ] {
                    if let Some(val) = frame.get_mut(name) {
                        v[name] = val.take()
                    }
                }
                for name in ["width", "height", "source_width", "source_height", "revision"] {
                    if let Some(val) = v.get(name) {
                        frame[name] = val.clone();
                    }
                }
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
    // The window as it is now. A step that finds its control by name does not depend
    // on the image, so menus and other popups may have come or gone.
    fn current(&self, h: H, seen: &Seen) -> R<Seen> {
        let now = Seen {
            revision: seen.revision.clone(),
            fields: V::Null,
            stack: self.stack(h),
            positions: vec![],
            ..*seen
        };
        self.check(h, &now)?;
        if !binding::enabled(h) {
            return Err(err("windows_changed"));
        }
        Ok(now)
    }
    // Menus and dropdowns can be windows of their own.
    fn menus(&self, h: H) -> Vec<H> {
        let mut all = self.stack(h);
        all.retain(|w| !self.targets.contains_key(w) && binding::menu(*w, h));
        all.truncate(4);
        all
    }
    // Wait until one control has this name, then return the step aimed at it and its window.
    fn locate(&self, h: H, seen: &Seen, s: &V, until: Instant) -> R<(H, V, Vec<input::Pt>, Seen)> {
        let op = text(s, "action");
        let want = text(s, "label").trim();
        let gone = flag(s, "gone");
        let filter = json!({"role":s["role"],"name_contains":want});
        let mut query = filter.clone();
        query["labels"] = json!(true);
        query["_offscreen"] = json!(true);
        let web = input::web_view(h);
        let pointer = matches!(op, "click" | "middle_click" | "hover" | "right_click" | "double_click");
        loop {
            tasks::boundary(&self.life)?;
            let mut now = self.current(h, seen)?;
            let mut complete = true;
            // A page that has not reported its content yet is not proof of absence.
            let mut settled = true;
            let mut named = vec![];
            let mut hits: Vec<(H, V, V)> = vec![];
            for w in [h].into_iter().chain(self.menus(h)) {
                // Some menus are listed under the window as well.
                if !hits.is_empty() {
                    break;
                }
                let found = match probe::query(w, "inspect", &query, &V::Null, probe::PATIENT) {
                    Ok(v) => v,
                    Err(e) if w == h => return Err(e),
                    // The menu closed meanwhile.
                    Err(_) => continue,
                };
                complete &= found["tree"]["truncated"] != true;
                settled &= w != h || !web || found["page"] == true;
                let area = client(w);
                let mut here = vec![];
                for n in found["tree"]["nodes"].as_array().into_iter().flatten() {
                    let name = text(n, "label");
                    // Menus append the shortcut to the name after a tab.
                    if name.trim() != want && name.split('\t').next().is_none_or(|x| x.trim() != want) {
                        continue;
                    }
                    let field = found["fields"]
                        .as_array()
                        .and_then(|a| a.iter().find(|f| n.get("field").is_some() && f["field"] == n["field"]))
                        .cloned()
                        .unwrap_or_default();
                    let r = routing::bounds(n, Rect::default());
                    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
                    let shown = n["offscreen"] != true;
                    let fits = if op == "wait" {
                        shown
                    } else if pointer {
                        shown && r.valid() && (0..area.w).contains(&x) && (0..area.h).contains(&y)
                    } else {
                        field["actions"].as_array().is_some_and(|a| a.iter().any(|x| x == op))
                    };
                    if w == h {
                        named.push(n.clone());
                    }
                    if fits {
                        here.push((w, n.clone(), field));
                    }
                }
                if pointer {
                    // A caption inside a button, or a heading of the same name, is not a second button.
                    if here.iter().any(|(_, _, f)| !f.is_null()) {
                        here.retain(|(_, _, f)| !f.is_null());
                    }
                    let ids: Vec<_> = here.iter().map(|(_, n, _)| n["id"].clone()).collect();
                    here.retain(|(_, n, _)| !ids.contains(&n["parent"]));
                }
                hits.append(&mut here);
            }
            let mut failure = if op == "wait" {
                if gone && hits.is_empty() && complete && settled || !gone && !hits.is_empty() {
                    return Ok((h, V::Null, vec![], now));
                }
                err(match (gone, complete) {
                    (true, true) => "label_still_present",
                    (_, false) => "label_uncertain",
                    _ => "label_not_found",
                })
            } else {
                match hits.as_slice() {
                    [] if complete => err("label_not_found"),
                    [(w, node, field)] if complete && node["enabled"] == true => {
                        let r = routing::bounds(node, client(*w));
                        let center = (r.x + r.w / 2, r.y + r.h / 2);
                        // An entry listed under the window can still be drawn by its open menu.
                        let over = root(input::hit(center));
                        let menu = pointer && *w == h && self.menus(h).contains(&over);
                        // Menus may close when input is prepared for them, so choose the entry directly.
                        let entry = (*w != h || menu)
                            && op == "click"
                            && field["actions"].as_array().is_some_and(|a| a.iter().any(|x| x == "invoke"));
                        let w = if menu && !entry { over } else { *w };
                        if w != h {
                            now = Seen {
                                revision: now.revision,
                                b: client(w),
                                fields: V::Null,
                                stack: self.stack(w),
                                positions: vec![],
                                dpi: unsafe { GetDpiForWindow(w as HWND) },
                                logical: logical(w, false),
                                view: now.view,
                            };
                        }
                        let mut step = s.clone();
                        let o = step.as_object_mut().unwrap();
                        for key in ["label", "role", "wait_ms", "delay_ms"] {
                            o.remove(key);
                        }
                        let mut pts = vec![];
                        if entry {
                            step["action"] = json!("invoke");
                        }
                        if pointer && !entry {
                            pts.push(center);
                        } else {
                            let mut f = field.clone();
                            f["_filter"] = filter;
                            step["field"] = f["field"].clone();
                            now.fields = json!([f]);
                        }
                        return Ok((w, step, pts, now));
                    }
                    [_] if complete => err("label_disabled"),
                    [_, _, ..] => err("label_ambiguous"),
                    _ => err("label_uncertain"),
                }
            };
            if Instant::now() >= until {
                failure["label"] = json!(want);
                let rows: Vec<&V> = if hits.is_empty() {
                    named.iter().collect()
                } else {
                    hits.iter().filter(|x| x.0 == h).map(|x| &x.1).collect()
                };
                if !rows.is_empty() {
                    failure["candidates"] = rows
                        .iter()
                        .take(8)
                        .map(|n| {
                            let mut row = json!({"role":n["role"],"enabled":n["enabled"],"bounds":n["bounds"]});
                            to_view(&mut row["bounds"], now.b, now.view);
                            if n["offscreen"] == true {
                                row["offscreen"] = json!(true);
                            }
                            row
                        })
                        .collect();
                }
                return Err(failure);
            }
            sleep(80);
        }
    }
    fn named(&mut self, h: H, seen: &Seen, s: &V, attempted: &mut bool) -> R {
        let started = Instant::now();
        let budget = if s.get("wait_ms").is_some() { num(s, "wait_ms") } else { 3000 };
        let until = started + Duration::from_millis(budget as u64);
        let mut v = loop {
            let (w, step, pts, now) = self.locate(h, seen, s, until)?;
            if step.is_null() {
                break json!({"ok":true,"effect":"verified"});
            }
            if w != h {
                // Hold the menu only for this step. It closes by itself.
                self.targets.insert(w, Target::new(w, pid(w))?);
            }
            let done = self.step(w, &now, &step, &pts, attempted);
            if w != h {
                self.targets.remove(&w);
                self.clicked.remove(&w);
            }
            match done {
                // It moved between the look and the action, and nothing was sent.
                Err(e)
                    if !*attempted
                        && Instant::now() < until
                        && matches!(text(&e, "code"), "stale_observation" | "unknown_field" | "target_changed") =>
                {
                    sleep(80)
                }
                other => break other?,
            }
        };
        v["label"] = json!(text(s, "label").trim());
        v["waited_ms"] = json!(started.elapsed().as_millis() as u64);
        Ok(v)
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
        let (home, stamp) = (fg(), input::stamp());
        let around = if work || op == "read" { vec![] } else { windows() };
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
        let mut returned = false;
        if !work && op != "read" {
            match focus::give_back(h, home, stamp, &around) {
                focus::Back::Yes => returned = true,
                focus::Back::Later(debt) => self.owed = Some(debt),
                focus::Back::No => {}
            }
        }
        match reply {
            Ok(mut v) => {
                if returned {
                    v["foreground_returned"] = json!(true);
                }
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
    fn repay(&mut self) -> bool {
        let Some(debt) = self.owed.take() else {
            return false;
        };
        let started = Instant::now();
        while debt.open() && started.elapsed() < Duration::from_millis(200) {
            sleep(20);
        }
        if debt.open() && !debt.void() {
            self.owed = Some(debt);
            return false;
        }
        debt.pay()
    }
    fn step(&mut self, h: H, seen: &Seen, q: &V, pts: &[input::Pt], attempted: &mut bool) -> R {
        let op = text(q, "action");
        let mut dest = h;
        let mut guard = focus::Protection::default();
        if h != 0 && op != "read" {
            binding::available(h)?;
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
            // Another work window may cover this point even when the center
            // of the target was visible at observation. Stacking order is not
            // part of a window revision, so raise the target without focus.
            if h != 0 && self.work_target(dest) && root(input::hit(pts[0])) != dest {
                present_at(dest, pts[0]);
            }
            let recipient = input::hit(pts[0]);
            if !belongs(dest, recipient) {
                return Err(covered(root(recipient), self.work_target(dest)));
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
            // Composition surfaces ignore posted messages. The work screen can
            // touch them. In place, only their accessible controls respond.
            if input::pointer_surface(recipient)
                && q["via"] != "foreground"
                && (!work && op != "cursor" || op == "scroll" && class(recipient) == "Windows.UI.Core.CoreWindow")
            {
                let control = (automatic && op == "click" && self.targets.contains_key(&dest))
                    .then(|| routing::Routes::surface(dest, pts[0]))
                    .flatten();
                let Some((f, pattern)) = control else {
                    return Err(err("surface_unsupported"));
                };
                self.check(h, seen)?;
                let mut request = q.clone();
                if pattern == "toggle" {
                    request["value"] = json!("invert")
                }
                let mut v = self.field_action(dest, pattern, &request, &f, attempted)?;
                v["window"] = json!(dest);
                v["selected_by"] = json!("control_pattern");
                return Ok(v);
            }
            if automatic
                && op == "click"
                && self.targets.contains_key(&dest)
                && let Some((f, pattern)) = self.routes.click(dest, recipient, pts[0], seen.all_fields())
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
                && input::pointer_surface(recipient)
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
        let mut last = 0;
        let clicked = if matches!(op, "key" | "type" | "paste")
            && q.get("field").is_none()
            && q["via"] != "foreground"
        {
            match self.clicked.get(&h) {
                Some(s) if s.valid() && self.targets.get(&s.window).is_some_and(Target::live) => {
                    s.child
                }
                // A reload or a closed page ends the clicked control but not the window.
                // Shortcuts still have a recipient; text needs a new click.
                Some(s) if op == "key" => {
                    last = s.window;
                    self.clicked.remove(&h);
                    0
                }
                Some(_) => return Err(err("click_again")),
                None => 0,
            }
        } else {
            0
        };
        if h == 0 {
            dest = if clicked != 0 { root(clicked) } else { last };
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
            let field = if let Some(f) = find(seen.all_fields()).or_else(|| cached.clone()) {
                f
            } else {
                let all = probe::query(dest, "inspect", &V::Null, &V::Null, probe::PATIENT)?;
                find(&all["fields"]).ok_or_else(|| err("target_changed"))?
            };
            self.check(h, seen)?;
            if !self.clicked.get(&h).is_some_and(binding::Seat::valid) {
                return Err(err("target_changed"));
            }
            match self.field_action(dest, "type", q, &field, attempted) {
                Ok(mut v) => {
                    v["selected_by"] = json!(if cached.is_some() {
                        "verified_edit"
                    } else {
                        "clicked_edit"
                    });
                    return Ok(v);
                }
                // An explicit message inserts at the caret of a field with text.
                Err(e)
                    if q["via"] == "message" && !*attempted && e["code"] == "occupied_field" => {}
                Err(e) => return Err(e),
            }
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
        let key = text(q, "key").to_ascii_lowercase();
        if op == "key" && matches!(key.as_str(), "enter" | "escape" | "esc" | "tab" | "return") {
            // A page or canvas stays the keyboard recipient after Enter or Tab. A native
            // control may have passed the focus on.
            let keeps = matches!(key.as_str(), "enter" | "return" | "tab")
                && self
                    .clicked
                    .get(&h)
                    .is_some_and(|s| input::whole_surface(s.child) && s.valid());
            if !keeps {
                self.clicked.clear()
            }
        }
        // Posted characters queue up. Wait until a long text has been taken in.
        let length = text(q, "text").len() as u64;
        if op == "type" && length > 200 && reply.is_ok() {
            // The text is already delivered, so a failed look at the window is not an error.
            let _ = self.settle_after_click(h, seen, (1000 + length * 2).min(8000));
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
        if let Err(e) = self.check(h, &seen) {
            self.seen.remove(&h);
            if matches!(text(&e, "code"), "minimized" | "stopped_by_user" | "session_ended" | "paused") {
                return Err(e);
            }
            let mut stale = err("stale_observation");
            stale["reason"] = e["code"].clone();
            return Err(stale);
        }
        if h != 0 && unsafe { IsHungAppWindow(h as HWND) } != 0 {
            return Err(err("target_hung"));
        }
        let normalized = match text(q, "units") {
            "" | "pixels" => false,
            "normalized" => true,
            _ => return fail("invalid_argument", "units must be pixels or normalized."),
        };
        let scale = (normalized || seen.view != (seen.b.w, seen.b.h)).then_some(input::Scale {
            space: seen.view,
            target: (seen.b.w, seen.b.h),
            normalized,
        });
        if flag(q, "verify_view") && self.frame.as_ref().is_none_or(|f| f.0 != seen.revision) {
            let mut e = err("invalid_argument");
            e["message"] = json!("verify_view needs the revision of the latest image. Capture first.");
            e["revision_valid"] = json!(true);
            return Err(e);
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
            let label = s.get("label").is_some();
            if many && !label && ["role", "wait_ms", "gone"].iter().any(|k| s.get(*k).is_some()) {
                return fail("invalid_step", "role, wait_ms and gone belong to a step with label.");
            }
            if many && label {
                let name = text(s, "label").trim();
                if h == 0 {
                    return fail("invalid_step", "Steps with label need a window. Use its window ID instead of the display.");
                }
                if !NAMED.contains(&op) || flag(s, "gone") && op != "wait" {
                    return fail("invalid_step", "This action cannot use label, or gone was set without wait.");
                }
                if name.is_empty() || name.chars().count() > 200 {
                    return fail("invalid_step", "label must be the exact accessible name, up to 200 characters.");
                }
                if ["x", "y", "path", "field", "entries"].iter().any(|k| s.get(*k).is_some()) {
                    return fail("invalid_step", "Give a step either label or a field or coordinates.");
                }
                if !(0..=10000).contains(&num(s, "wait_ms")) {
                    return fail("invalid_step", "wait_ms must be between 0 and 10000.");
                }
            }
            if op == "type" && (text(s, "text").is_empty() || text(s, "text").contains('\0')) {
                return Err(err("invalid_value"));
            }
            if !INPUTS.contains(&op) && !(many && op == "wait") && !(op == "replace" && !many) && !(op == "read" && !many) {
                return Err(err("invalid_action"));
            }
            if many
                && [
                    "window", "session", "display", "revision", "command", "after", "output",
                    "units", "verify_view", "max_side", "skip_unchanged", "quality",
                ]
                .iter()
                .any(|k| s.get(*k).is_some())
            {
                return Err(err("invalid_step"));
            }
            if !(0..=5000).contains(&num(s, "delay_ms")) {
                return Err(err("invalid_delay"));
            }
            let paths = if !(many && label) && matches!(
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
                input::points(s, seen.b, scale).map_err(|mut e| {
                    if normalized && e["code"] == "outside_window" {
                        e["message"] = json!("Normalized coordinates run from 0 to 1000.");
                        e
                    } else if h == 0 && e["code"] == "outside_window" {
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
            if s.get("repeat").is_some() && (op != "key" || !(1..=500).contains(&num(s, "repeat"))) {
                return Err(err("invalid_repeat"));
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

    // A page can scroll without any window changing, which a revision cannot see.
    // Compare what surrounds each point with the image the agent chose it from.
    fn moved(
        &self,
        h: H,
        seen: &Seen,
        plan: &[Vec<Vec<input::Pt>>],
        shown: Option<&Image>,
    ) -> R<Option<V>> {
        let shown = shown.or(self.frame.as_ref().map(|f| &*f.1));
        let Some(old) = shown.filter(|_| plan.iter().flatten().any(|p| !p.is_empty())) else {
            return Ok(None);
        };
        let now = self.surface.pixels(h, seen.b)?;
        if (now.w, now.h) != (old.w, old.h) {
            return Err(err("target_changed"));
        }
        let reach = 32 * seen.dpi.max(96) as i32 / 96;
        let differs = |p: &input::Pt| {
            let (x, y) = (p.0 - seen.b.x, p.1 - seen.b.y);
            let (left, right) = ((x - reach).max(0), (x + reach).min(now.w));
            let (top, bottom) = ((y - reach).max(0), (y + reach).min(now.h));
            let mut count = 0;
            for row in top..bottom {
                let span = ((row * now.w + left) * 4) as usize..((row * now.w + right) * 4) as usize;
                let pairs = now.data[span.clone()].chunks_exact(4).zip(old.data[span].chunks_exact(4));
                count += pairs.filter(|(a, b)| a[..3] != b[..3]).count();
            }
            // A blinking caret is not a different view.
            count * 40 > ((right - left) * (bottom - top)) as usize
        };
        let step = plan.iter().position(|paths| {
            paths.iter().any(|p| p.first().is_some_and(differs) || p.last().is_some_and(differs))
        });
        Ok(step.map(|i| {
            let mut e = err("view_changed");
            e["failed_step"] = json!(i + 1);
            e["failed_step_attempted"] = json!(false);
            e["effect"] = json!("not_attempted");
            e
        }))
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
            // Nobody may have asked for the final image of a background task.
            self.given = None;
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
        let shown = self
            .frame
            .take_if(|_| !matches!(cmd, "read" | "cursor" | "hover"))
            .filter(|f| f.0 == seen.revision)
            .map(|f| f.1);
        if !matches!(cmd, "read" | "cursor") {
            self.seen.clear();
        }
        let mut error = if flag(q, "verify_view") {
            self.moved(h, seen, plan, shown.as_deref())?
        } else {
            None
        };
        let steps = if error.is_some() { &[] } else { steps };
        let _shield = self
            .work
            .as_ref()
            .filter(|_| !matches!(cmd, "read" | "cursor"))
            .map(|s| focus::Shield::raise(s, &self.targets));
        let mut results = vec![];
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
                let named = many && s.get("label").is_some();
                if named {
                    self.current(h, seen)?;
                } else if i > 0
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
                    self.settle_after_click(h, seen, 1500)?;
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
                                windows(),
                            )
                        })
                } else {
                    None
                };
                let primary = fg();
                let stamp = input::stamp();
                self.pending_popup = None;
                let paths = &plan[i];
                let owed = self.owed.is_some();
                let picks = many && steps.get(i + 1).is_some_and(|n| n.get("label").is_some());
                let opens;
                let s = if picks && s["action"] == "right_click" {
                    opens = {
                        let mut s = s.clone();
                        s["_menu"] = json!(true);
                        s
                    };
                    &opens
                } else {
                    s
                };
                let mut out = if named {
                    self.named(h, seen, s, &mut attempted)?
                } else if text(s, "action") == "wait" {
                    json!({"ok":true,"effect":"verified"})
                } else {
                    self.step(h, seen, s, &paths[0], &mut attempted)?
                };
                if owed && self.repay() {
                    out["foreground_returned"] = json!(true);
                }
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
                    // Nothing was sent, so the agent's view is still current.
                    if i == 0 && !attempted && self.check(h, seen).is_ok() {
                        self.seen.insert(h, seen.clone());
                        e["revision_valid"] = json!(true);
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
        if v["ok"] == true
            && let (Some(old), Some((_, new))) = (&shown, &self.frame)
            && (old.w, old.h) == (new.w, new.h)
            && new.diff(old.as_ref()).is_none()
        {
            v["frame_unchanged"] = json!(true);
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
                    let owned = unsafe { GetWindow(w as HWND, GW_OWNER) as H == h };
                    if previous.contains(&w)
                        || self.targets.contains_key(&w)
                        // A picker may run in another process while it blocks this window.
                        || pid(w) != p && !(blocked && owned)
                    {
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
                let mut target = Target::new(w, pid(w)).ok()?;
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
        if !self.session.is_empty() && ipc::label(q) != self.session && !self.life.expired() {
            // Looking around does not disturb the session that owns the desktop.
            match cmd {
                "windows" => return Ok(list(q)),
                "status" | "displays" => return Ok(outsider(self.status())),
                _ => {}
            }
        }
        // Nothing ends a screen opened without an owner, so anyone may close it.
        if !self.session.is_empty()
            && ipc::label(q) != self.session
            && !(cmd == "stop" && self.life.unowned())
        {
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
            "windows" => {
                let mut v = list(q);
                for row in v["windows"].as_array_mut().into_iter().flatten() {
                    if let Some(t) = self.targets.get(&(num(row, "window") as H)) {
                        row["attached"] = json!(true);
                        row["managed"] = json!(t.moved);
                    }
                }
                return Ok(v);
            }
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
        // Reject a bad size before any input, not when the image after it is taken.
        view_size(q, Rect::default())?;
        if text(q, "after").starts_with("element_") && text(q, "label").is_empty() {
            return Err(err("label_required"));
        }
        if (q["display"] == "virtual" && h != 0 && cmd != "move")
            || h == 0 && matches!(cmd, "inspect" | "read" | "attach" | "move" | "release")
        {
            return Err(err("invalid_target"));
        }
        if q["via"] == "pen" && self.work.is_none() {
            return Err(err("virtual_unavailable"));
        }
        if cmd == "attach" && flag(q, "raise") {
            self.bind(h, num(q, "pid") as _, "", false)?;
            show(h);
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
                // A script starts only from the view its coordinates were chosen in, and keeps its scale.
                let mut same = V::Null;
                if let Some(rev) = q.get("_since") {
                    let seen = self.seen.get(&target).filter(|s| *rev == s.revision);
                    self.check(target, seen.ok_or_else(|| err("stale_observation"))?)
                        .map_err(|e| if self.life.guard().is_err() { e } else { err("stale_observation") })?;
                    if let Some(s) = seen.filter(|s| s.view != (s.b.w, s.b.h)) {
                        same = q.clone();
                        same["max_side"] = json!(s.view.0.max(s.view.1));
                    }
                }
                let q = if same.is_null() { q } else { &same };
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
