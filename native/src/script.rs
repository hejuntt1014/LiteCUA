//! Optional scripts. The interpreter runs in its own process without files, network
//! or modules. It can only ask this side for an action, which goes through the same
//! checks as any other request.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};

const INPUTS: usize = 200;
const TEXT: usize = 8192;
// Pure computation between two requests. Waiting for the desktop does not count.
const THINK: Duration = Duration::from_secs(2);
const PATH: &str = r"Software\LiteCUA";

/// Scripts are off unless the user turned them on.
pub fn enabled() -> bool {
    env::args().any(|a| a == "--scripts")
        || winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(PATH)
            .and_then(|k| k.get_value::<u32, _>("Scripts"))
            .is_ok_and(|v| v == 1)
}
pub fn switch(a: &[String]) -> R {
    let on = match a {
        [] => None,
        [v] if v == "on" => Some(true),
        [v] if v == "off" => Some(false),
        _ => return fail("invalid_argument", "Use LiteCUA scripts, scripts on or scripts off."),
    };
    if let Some(on) = on {
        let (key, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .create_subkey(PATH)
            .map_err(sys)?;
        key.set_value("Scripts", &(on as u32)).map_err(sys)?;
    }
    let mut v = json!({"ok":true,"scripts":enabled()});
    if on.is_some() {
        v["message"] = json!("Restart connected clients to update their tool list.");
    }
    Ok(v)
}

/// The interpreter process.
pub fn child() {
    use rquickjs::{Context, Function, Runtime};
    use std::{cell::Cell, rc::Rc};
    let mut first = String::new();
    let _ = io::stdin().read_line(&mut first);
    let Ok(q) = parse(&first) else { return };
    let (Ok(engine), clock) = (Runtime::new(), Rc::new(Cell::new(Instant::now()))) else { return };
    engine.set_memory_limit(64 << 20);
    engine.set_max_stack_size(512 << 10);
    let started = clock.clone();
    engine.set_interrupt_handler(Some(Box::new(move || started.get().elapsed() > THINK)));
    let Ok(context) = Context::full(&engine) else { return };
    let answer: Option<String> = context.with(|ctx| {
        let host = Function::new(ctx.clone(), move |request: String| -> String {
            emit(json!({"call":parse(&request).unwrap_or_default()}));
            let mut line = String::new();
            // The other side is gone, so nothing may continue.
            if io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
                std::process::exit(1)
            }
            clock.set(Instant::now());
            line
        })
        .ok()?;
        let main: Function = ctx.eval(include_str!("script.js")).ok()?;
        main.call((host, text(&q, "code"))).ok()
    });
    emit(json!({"done":answer.and_then(|a| parse(&a).ok()).unwrap_or_else(
        || json!({"ok":false,"message":"The script used too much time or memory without asking for an action."}))}));
}

struct Host<'a> {
    send: &'a dyn Fn(&str, V) -> R,
    target: V,
    options: V,
    size: (i64, i64),
    until: Instant,
    cancel: &'a AtomicBool,
    inputs: usize,
    steps: std::collections::VecDeque<V>,
    printed: String,
    cut: bool,
    // Set once an input may have had an unknown effect, or control was lost.
    over: Option<V>,
}
impl Host<'_> {
    fn ask(&mut self, op: &str, more: V) -> R {
        let mut q = self.target.clone();
        for part in [&self.options, &more] {
            for (k, v) in part.as_object().into_iter().flatten() {
                q[k] = v.clone();
            }
        }
        (self.send)(op, q).inspect_err(|e| {
            if matches!(
                text(e, "code"),
                "stopped_by_user" | "session_ended" | "not_started" | "paused" | "workspace_busy"
                    | "worker_busy" | "worker_draining" | "transport_lost" | "user_takeover" | "task_active"
            ) {
                self.over = Some(e.clone())
            }
        })
    }
    fn left(&self) -> u64 {
        self.until.saturating_duration_since(Instant::now()).as_millis() as u64
    }
    fn answer(&mut self, call: &V) -> R {
        if let Some(e) = &self.over {
            return Err(e.clone());
        }
        if self.cancel.load(Ordering::Acquire) {
            self.over = Some(err("task_cancelled"));
            return Err(err("task_cancelled"));
        }
        if self.left() == 0 {
            self.over = Some(err("script_timeout"));
            return Err(err("script_timeout"));
        }
        match text(call, "op") {
            "print" => {
                let line = text(call, "text");
                if self.printed.len() + line.len() < TEXT {
                    self.printed.push_str(line);
                    self.printed.push('\n');
                } else {
                    self.cut = true
                }
                Ok(json!({"ok":true}))
            }
            "sleep" => {
                let mut ms = (num(call, "ms").max(0) as u64).min(5000).min(self.left());
                while ms > 0 && !self.cancel.load(Ordering::Acquire) {
                    sleep(ms.min(50));
                    ms -= ms.min(50);
                }
                Ok(json!({"ok":true}))
            }
            "find" => self.find(call),
            "read" => {
                let rows = self.find(&json!({"name":call["label"],"role":call["role"]}))?;
                let hits: Vec<_> = rows["rows"].as_array().unwrap().iter().filter(|r| {
                    r["label"] == call["label"]
                        && r["actions"].as_array().is_some_and(|a| a.iter().any(|x| x == "read"))
                }).collect();
                let [one] = hits.as_slice() else {
                    return Err(err(if hits.is_empty() { "label_not_found" } else { "label_ambiguous" }));
                };
                self.ask("read", json!({"revision":rows["revision"],"field":one["field"]}))
            }
            "act" => self.act(&call["step"]),
            _ => Err(err("invalid_action")),
        }
    }
    fn find(&mut self, call: &V) -> R {
        if self.target["window"].is_null() {
            return fail("invalid_target", "find and read need a script for a window, not the display.");
        }
        let v = self.ask("inspect", json!({"labels":true,"tree":true,"role":call["role"].as_str().unwrap_or(""),
            "name_contains":call["name"].as_str().unwrap_or(""),"_every":true,"_offscreen":true}))?;
        // Rows use the units of the script, so a center can be passed back as a point.
        let normalized = self.options["units"] == "normalized";
        let unit = |half: f64, at: i64, size: &str| {
            if normalized { ((at as f64 + half) * 1000. / num(&v, size).max(1) as f64).round() as i64 } else { at }
        };
        let mut rows = vec![];
        for n in v["tree"]["nodes"].as_array().into_iter().flatten() {
            if n["offscreen"] == true {
                continue;
            }
            let b = &n["bounds"];
            let (x, y, w, h) = (num(b, "x"), num(b, "y"), num(b, "width"), num(b, "height"));
            let mut row = json!({"label":n["label"],"role":n["role"],"enabled":n["enabled"],
                "bounds":{"x":unit(0., x, "width"),"y":unit(0., y, "height"),"width":unit(0., w, "width"),"height":unit(0., h, "height")},
                "center":[unit(0.5, x + w / 2, "width"), unit(0.5, y + h / 2, "height")]});
            if let Some(f) = n.get("field").and_then(|id| v["fields"].as_array()?.iter().find(|f| f["field"] == *id)) {
                for key in ["field", "actions", "state"] {
                    row[key] = f[key].clone();
                }
            }
            rows.push(row);
        }
        Ok(json!({"ok":true,"rows":rows,"truncated":v["tree"]["truncated"],"revision":v["revision"]}))
    }
    fn act(&mut self, step: &V) -> R {
        if self.inputs >= INPUTS {
            self.over = Some(err("script_limit"));
            return Err(err("script_limit"));
        }
        let mut step = step.clone();
        if step.get("label").is_some() {
            let wanted = if step.get("wait_ms").is_some() { num(&step, "wait_ms") } else { 3000 };
            step["wait_ms"] = json!(wanted.min(self.left() as i64));
        }
        let now = self.ask("observe", json!({}))?;
        if (num(&now, "width"), num(&now, "height")) != self.size
            && ["x", "path"].iter().any(|k| step.get(*k).is_some())
        {
            return Err(err("target_changed"));
        }
        let sent = self.ask("sequence", json!({"revision":now["revision"],"actions":[step]}));
        let (Ok(v) | Err(v)) = &sent;
        let attempted = sent.is_ok() || v["failed_step_attempted"] == true;
        if attempted && step["action"] != "wait" {
            self.inputs += 1;
        }
        let mut row = json!({"action":step["action"],"effect":v["effect"]});
        for (key, value) in [("label", &step["label"]), ("code", &v["code"])] {
            if !value.is_null() {
                row[key] = value.clone();
            }
        }
        if self.steps.len() == 12 {
            self.steps.pop_front();
        }
        self.steps.push_back(row);
        match sent {
            Ok(mut v) => {
                let one = v["results"][0].take();
                if one["effect"] == "unknown" {
                    let e = err("unverified");
                    self.over = Some(e.clone());
                    return Err(e);
                }
                Ok(one)
            }
            Err(e) => {
                // Catching the error must not lead to a second click.
                if attempted && self.over.is_none() {
                    self.over = Some(e.clone());
                }
                let mut short = json!({"ok":false});
                for key in ["code", "message", "failed_step_attempted", "candidates", "appeared_windows"] {
                    if !e[key].is_null() && e[key] != json!([]) {
                        short[key] = e[key].clone();
                    }
                }
                Err(short)
            }
        }
    }
}

pub fn run(q: &V, limit: u64, cancel: &AtomicBool, send: &dyn Fn(&str, V) -> R) -> R {
    let code = text(q, "code");
    if code.trim().is_empty() || code.len() > 32768 {
        return fail("invalid_argument", "code must be JavaScript of up to 32 KB.");
    }
    let budget = if q.get("timeout_ms").is_some() { num(q, "timeout_ms") } else { 30000 };
    if !(1000..=55000).contains(&budget) {
        return fail("invalid_argument", "timeout_ms must be from 1000 to 55000.");
    }
    engine::view_size(q, Rect::default())?;
    let started = Instant::now();
    let pick = |keys: &[&str]| {
        let mut v = json!({});
        for k in keys {
            if let Some(x) = q.get(*k) {
                v[*k] = x.clone();
            }
        }
        v
    };
    let mut host = Host {
        send,
        target: pick(&["window", "display"]),
        options: pick(&["units"]),
        size: (0, 0),
        until: started + Duration::from_millis((budget as u64).min(limit)),
        cancel,
        inputs: 0,
        steps: Default::default(),
        printed: String::new(),
        cut: false,
        over: None,
    };
    // Coordinates in the script refer to the image of this revision, whatever its scale.
    let first = host.ask("observe", json!({"_since":q["revision"]}))?;
    host.size = (num(&first, "width"), num(&first, "height"));
    if first.get("source_width").is_some() {
        host.options["max_side"] = json!(host.size.0.max(host.size.1));
    }

    let mut p = sub()
        .arg("--script")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(sys)?;
    let mut input = p.stdin.take().unwrap();
    let mut output = io::BufReader::new(p.stdout.take().unwrap());
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        while output.read_line(&mut line).is_ok_and(|n| n > 0) {
            if tx.send(std::mem::take(&mut line)).is_err() {
                break;
            }
        }
    });
    let mut say = |v: V| writeln!(input, "{v}").and_then(|_| input.flush());
    let mut done = V::Null;
    if say(json!({"code":code})).is_ok() {
        loop {
            // Longer than the interpreter's own limit, and long enough to start on a busy
            // computer. After the time limit it only gets a moment to end.
            let wait = (THINK + Duration::from_secs(6)).min(Duration::from_millis(host.left() + 500));
            let Ok(line) = rx.recv_timeout(wait) else {
                if host.left() == 0 && host.over.is_none() {
                    host.over = Some(err("script_timeout"));
                }
                break;
            };
            let Ok(mut m) = parse(&line) else { break };
            if let Some(result) = m.get_mut("done") {
                done = result.take();
                break;
            }
            // The script was told that it is over, but caught the error and went on.
            if host.over.is_some() {
                break;
            }
            if say(result(host.answer(&m["call"]))).is_err() {
                break;
            }
        }
    }
    let _ = p.kill();
    let _ = p.wait();
    if done.is_null() && let Some(e) = &host.over {
        done = json!({"ok":false,"message":e["message"]});
    }
    if done.is_null() {
        done = json!({"ok":false,"message":"The script process stopped."});
    }
    let mut v = json!({"ok":done["ok"] == true && host.over.is_none(),"inputs":host.inputs,
        "elapsed_ms":started.elapsed().as_millis() as u64});
    if !host.printed.is_empty() {
        v["printed"] = json!(host.printed);
    }
    if host.cut {
        v["printed_truncated"] = json!(true);
    }
    if v["ok"] == true {
        if done["value"].to_string().len() > TEXT {
            v["result_truncated"] = json!(true);
        } else if !done["value"].is_null() {
            v["result"] = done["value"].take();
        }
    } else {
        let cause = host.over.as_ref().map(|e| e["code"].clone()).unwrap_or(done["cause"].clone());
        v["code"] = if cause.is_string() { cause } else { json!("script_error") };
        v["error"] = v["code"].clone();
        v["message"] = match &host.over {
            Some(e) if done["ok"] == true || e["code"] == "script_timeout" => e["message"].clone(),
            _ => done["message"].clone(),
        };
        for key in ["line", "detail"] {
            if !done[key].is_null() {
                v[key] = done[key].clone();
            }
        }
        v["steps"] = json!(host.steps);
        v["next"] = json!(if host.inputs == 0 {
            "No input was sent."
        } else {
            "Inputs already sent are not undone. Look at the window, then run only what is still missing."
        });
    }
    if q.get("after").is_some()
        && !host.over.as_ref().is_some_and(|e| matches!(text(e, "code"), "stopped_by_user" | "session_ended" | "paused" | "transport_lost"))
    {
        let mut shot = pick(&["window", "display", "after", "label", "max_side", "skip_unchanged", "quality"]);
        shot["timeout_ms"] = json!(1500);
        match send("capture", shot) {
            Ok(frame) => {
                for (k, x) in frame.as_object().into_iter().flatten() {
                    if k != "ok" && k != "frame" {
                        v[k] = x.clone();
                    }
                }
            }
            Err(e) => v["frame_unavailable"] = e["code"].clone(),
        }
    }
    if v["ok"] == true { Ok(v) } else { Err(v) }
}
