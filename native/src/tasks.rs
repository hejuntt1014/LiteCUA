//! The input thread owns Session and all input state. Side pipes only see immutable
//! target identities, progress, and the last result; they never issue input.
use super::*;
use std::collections::VecDeque;
use std::sync::{
    Arc, LazyLock, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
struct Window {
    h: H,
    pid: u32,
    tag: String,
    moved: bool,
}
impl Window {
    fn valid(&self) -> bool {
        pid(self.h) == self.pid && binding::Tag::matches(self.h, &self.tag)
    }
}
struct Snapshot {
    windows: Vec<Window>,
    work: Option<display::Screen>,
    status: V,
}
impl Snapshot {
    fn new(s: &Session) -> Self {
        Self {
            windows: s
                .targets
                .values()
                .map(|w| Window {
                    h: w.h,
                    pid: w.pid,
                    tag: w.tag.token(),
                    moved: w.moved,
                })
                .collect(),
            work: s.work.clone(),
            status: s.status(),
        }
    }
    fn bounds(&self, h: H) -> R<Rect> {
        if h == 0 {
            let w = self
                .work
                .as_ref()
                .ok_or_else(|| err("virtual_unavailable"))?;
            if !display::screens()
                .iter()
                .any(|d| !d.primary && w.name == d.name && w.b == d.b)
            {
                return Err(err("display_changed"));
            }
            return Ok(w.b);
        }
        let t = self
            .windows
            .iter()
            .find(|w| w.h == h)
            .ok_or_else(|| err("not_attached"))?;
        if !t.valid() || !visible(h) || unsafe { IsIconic(h as HWND) != 0 } {
            return Err(err("target_changed"));
        }
        let b = client(h);
        if !b.valid() {
            return Err(err("invalid_frame"));
        }
        Ok(b)
    }
    fn image(&self, h: H, q: &V, mut reply: V) -> R {
        let b = self.bounds(h)?;
        let view = engine::view_size(q, b)?;
        let mut pixels = probe::pixels(h, b)?;
        if self.bounds(h)? != b {
            return Err(err("target_changed"));
        }
        if view != (b.w, b.h) {
            pixels = pixels.shrink(view.0, view.1);
            reply["source_width"] = json!(b.w);
            reply["source_height"] = json!(b.h);
        }
        reply["preview_only"] = json!(true);
        reply["window"] = json!(h);
        reply["scope"] = json!(if h == 0 { "virtual" } else { "window" });
        reply["width"] = json!(pixels.w);
        reply["height"] = json!(pixels.h);
        let (kind, bytes) = engine::encode(&pixels, pixels.full(), q)?;
        reply[kind] = json!(B64.encode(bytes));
        Ok(reply)
    }
}

struct Run {
    owner: String,
    id: String,
    window: H,
    total: usize,
    completed: usize,
    started: Instant,
    state: &'static str,
    background: bool,
    view: Arc<Snapshot>,
    result: Option<V>,
    elapsed: u64,
}
impl Run {
    fn summary(&self) -> V {
        json!({"ok":true,"task_id":self.id,"state":self.state,"background":self.background,
            "completed":self.completed,"total":self.total,"window":self.window,
            "elapsed_ms":if self.result.is_some(){self.elapsed}else{self.started.elapsed().as_millis() as u64}})
    }
}
static ACTIVE: LazyLock<Mutex<Option<Run>>> = LazyLock::new(|| Mutex::new(None));
static RECENT: Mutex<VecDeque<(String, V)>> = Mutex::new(VecDeque::new());
static CANCEL: AtomicBool = AtomicBool::new(false);
static HOLD: AtomicBool = AtomicBool::new(false);

pub fn cancelled() -> bool {
    CANCEL.load(Ordering::Acquire)
}
pub fn begin(s: &Session, h: H, total: usize, background: bool) -> V {
    let view = Arc::new(Snapshot::new(s));
    let mut slot = ACTIVE.lock().unwrap();
    if let Some(old) = slot.take()
        && old.background
    {
        let mut entry = old.summary();
        if let Some(mut result) = old.result {
            if let Some(obj) = result.as_object_mut() {
                if take_image(obj).is_some() {
                    obj.insert("frame_unavailable".into(), json!(true));
                }
                obj.remove("revision");
            }
            entry["result"] = result;
        }
        let mut recent = RECENT.lock().unwrap();
        if recent.len() >= 8 {
            recent.pop_front();
        }
        recent.push_back((old.owner, entry));
    }
    let run = Run {
        owner: s.session.clone(),
        id: id(),
        window: h,
        total,
        completed: 0,
        started: Instant::now(),
        state: "running",
        background,
        view,
        result: None,
        elapsed: 0,
    };
    let receipt = run.summary();
    *slot = Some(run);
    receipt
}
pub fn advance(count: usize) {
    if let Some(job) = ACTIVE.lock().unwrap().as_mut() {
        job.completed = count;
    }
}
// A task pause completes the current gesture before parking. Never park a held
// button or a modifier; user Stop and cancellation still interrupt the gesture.
pub fn boundary(life: &ipc::Lifetime) -> R<()> {
    while HOLD.load(Ordering::Acquire) {
        life.guard()?;
        if let Some(job) = ACTIVE.lock().unwrap().as_mut()
            && HOLD.load(Ordering::Acquire)
            && job.state == "pausing"
        {
            job.state = "paused";
        }
        sleep(18);
    }
    life.guard()
}
pub fn finish(outcome: &R) {
    let mut slot = ACTIVE.lock().unwrap();
    if let Some(run) = slot.as_mut() {
        let reply = match outcome {
            Ok(v) | Err(v) => v,
        };
        run.elapsed = run.started.elapsed().as_millis() as u64;
        run.state = if reply["code"] == "task_cancelled" {
            "cancelled"
        } else if reply["ok"] == true {
            "completed"
        } else {
            "failed"
        };
        run.result = Some(if run.background {
            reply.clone()
        } else {
            json!({"ok":reply["ok"],"code":reply["code"],"effect":reply["effect"],"failed_step":reply["failed_step"]})
        });
    }
    CANCEL.store(false, Ordering::Release);
    HOLD.store(false, Ordering::Release);
}
pub fn last(owner: &str) -> V {
    let slot = ACTIVE.lock().unwrap();
    slot.as_ref()
        .filter(|j| j.owner == owner)
        .map(Run::summary)
        .unwrap_or_default()
}
pub fn side(q: &V, images: bool) -> R {
    let cmd = text(q, "command");
    let wants_image = cmd == "capture" || cmd == "task" && flag(q, "image");
    if wants_image != images {
        return Err(err("invalid_argument"));
    }
    let mut slot = ACTIVE.lock().unwrap();
    let run = slot.as_mut().ok_or_else(|| err("no_active_task"))?;
    if ipc::label(q) != run.owner {
        if cmd == "windows" {
            drop(slot);
            return Ok(list(q));
        }
        if matches!(cmd, "status" | "displays") {
            return Ok(engine::outsider(run.view.status.clone()));
        }
        return Err(err("workspace_busy"));
    }
    if cmd != "task" && run.result.is_some() {
        return Err(err("no_active_task"));
    }
    let mut h = run.window;
    let mut answer = match cmd {
        "task" => {
            if text(q, "task_id") != run.id {
                return RECENT
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(owner, v)| owner == &run.owner && v["task_id"] == q["task_id"])
                    .map(|(_, v)| v.clone())
                    .ok_or_else(|| err("unknown_task"));
            }
            match text(q, "operation") {
                "" | "status" | "wait" => {}
                "pause" | "resume" | "cancel" if run.result.is_some() => {}
                "cancel" => {
                    run.state = "cancelling";
                    CANCEL.store(true, Ordering::Release);
                    HOLD.store(false, Ordering::Release);
                }
                "pause" if !cancelled() => {
                    if run.state == "running" {
                        run.state = "pausing";
                        HOLD.store(true, Ordering::Release);
                    }
                }
                "resume" if !cancelled() => {
                    run.state = "running";
                    HOLD.store(false, Ordering::Release);
                }
                _ => return Err(err("invalid_operation")),
            }
            let mut v = run.summary();
            if let Some(result) = &run.result {
                v["result"] = result.clone();
                if let Some((kind, image)) = v["result"].as_object_mut().and_then(take_image) {
                    v[kind] = image;
                }
            }
            v
        }
        "status" | "peek" | "displays" => {
            let mut v = run.view.status.clone();
            v["task"] = run.summary();
            v["snapshot"] = json!("batch_start");
            v
        }
        "windows" | "capture" | "observe" => {
            if cmd != "windows" {
                h = num(q, "window") as H;
                if (h == 0) != (q["display"] == "virtual") {
                    return Err(err("invalid_target"));
                }
            }
            json!({"ok":true,"task":run.summary()})
        }
        _ => return Err(err("invalid_argument")),
    };
    let view = run.view.clone();
    drop(slot);
    match cmd {
        "observe" => {
            let b = view.bounds(h)?;
            answer["preview_only"] = json!(true);
            answer["width"] = json!(b.w);
            answer["height"] = json!(b.h);
        }
        "windows" => {
            answer["windows"] = list(q)["windows"].take();
            if let Some(rows) = answer["windows"].as_array_mut() {
                for row in rows {
                    if let Some(w) = view
                        .windows
                        .iter()
                        .find(|w| w.h == num(row, "window") as H && w.valid())
                    {
                        row["attached"] = json!(true);
                        row["managed"] = json!(w.moved);
                    }
                }
            }
        }
        "status" | "displays" => {
            answer["windows"] = V::Array(
                view.windows
                    .iter()
                    .filter(|w| w.valid())
                    .map(|w| info(w.h, false, w.moved))
                    .collect(),
            );
        }
        _ => {}
    }
    if wants_image && answer.get("png").or(answer.get("jpeg")).is_none() {
        return match view.image(h, q, answer.clone()) {
            Ok(v) => Ok(v),
            Err(e) if cmd == "task" => {
                answer["frame_unavailable"] = e["code"].clone();
                Ok(answer)
            }
            Err(e) => Err(e),
        };
    }
    Ok(answer)
}
// A detached sequence begins only after the client receives its task ID.
pub fn abandon(id: &str) {
    if ACTIVE
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|t| t.id == id && t.result.is_none())
    {
        CANCEL.store(true, Ordering::Release);
    }
}
