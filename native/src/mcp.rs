use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
fn tools() -> V {
    let mut v: V = serde_json::from_str(include_str!("../tools.json")).unwrap();
    if !script::enabled() {
        v["tools"].as_array_mut().unwrap().retain(|t| t["name"] != "act_script");
    }
    if cfg!(feature = "hermes") {
        for t in v["tools"].as_array_mut().unwrap() {
            if let Some(p) = t.pointer_mut("/inputSchema/properties/quality/default") {
                *p = json!(100)
            }
        }
    }
    v
}
pub fn help() -> V {
    json!({"ok":true,"name":"LiteCUA","usage":"LiteCUA start [--virtual] | windows | attach | move | capture | inspect | request [--file FILE] | stop | mcp","request":{"command":"sequence","window":123,"revision":"FROM_CAPTURE","actions":[{"action":"click","x":120,"y":80}]},"tools":tools()["tools"]})
}
fn reply(id: V, v: V) {
    emit(json!({"jsonrpc":"2.0","id":id,"result":v}))
}
fn error(id: V, code: i32, msg: &str) {
    emit(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}}))
}
// Set by the worker when the user stops it. TOLD records that the agent knows,
// so it cannot reopen the desktop without having seen that.
static NOTICE: std::sync::OnceLock<Stop> = std::sync::OnceLock::new();
static TOLD: AtomicBool = AtomicBool::new(false);
struct Stop(ipc::Handle);
unsafe impl Send for Stop {}
unsafe impl Sync for Stop {}
fn user_stopped() -> bool {
    NOTICE.get().is_some_and(|n| n.0.done())
}
fn tell() -> V {
    TOLD.store(true, Ordering::Release);
    err("stopped_by_user")
}
fn argument(why: String) -> V {
    let mut e = err("invalid_argument");
    e["message"] = json!(why);
    e
}
// Some clients write whole numbers as 12.0.
fn whole(v: &mut V) {
    match v {
        V::Array(a) => a.iter_mut().for_each(whole),
        V::Object(o) => o.values_mut().for_each(whole),
        V::Number(n) if !n.is_i64() => {
            if let Some(f) = n.as_f64().filter(|f| f.fract() == 0. && f.abs() < 9e15) {
                *v = json!(f as i64)
            }
        }
        _ => {}
    }
}
#[derive(Clone)]
struct Client {
    session: String,
    active: bool,
    monitor: bool,
    work: bool,
    // Set when the client cancels the current call.
    cancel: Arc<AtomicBool>,
}
impl Client {
    fn send(&self, op: &str, mut q: V) -> R {
        q["session"] = json!(self.session);
        q["command"] = json!(op);
        if op == "start" {
            q["owner-pid"] = json!(std::process::id());
            #[cfg(feature = "hermes")]
            if env::var("LITE_MCP_SHARED").as_deref() == Ok("1") {
                q["pointer"] = json!("shared");
            }
            if env::args().any(|a| a == "--pad-assist") {
                q["pad-assist"] = json!(true)
            }
        }
        let r = ipc::send(q).and_then(|v| if v["ok"] == false { Err(v) } else { Ok(v) });
        r.map_err(|e| {
            let ended = matches!(
                text(&e, "code"),
                "not_started" | "session_ended" | "transport_lost" | "worker_draining"
            );
            if ended && user_stopped() || e["code"] == "stopped_by_user" { tell() } else { e }
        })
    }
    fn call(&mut self, name: &str, mut q: V) -> R {
        if self.monitor && !matches!(name, "task" | "capture" | "status" | "windows") {
            return Err(err("invalid_argument"));
        }
        let schema = tools();
        let spec = schema["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .ok_or_else(|| err("unknown_tool"))?;
        if q.is_null() {
            q = json!({})
        }
        whole(&mut q);
        if user_stopped() {
            match name {
                "windows" | "status" | "finish" => {}
                "start" if TOLD.swap(false, Ordering::AcqRel) => {
                    if let Some(n) = NOTICE.get() {
                        n.0.reset()
                    }
                }
                _ => return Err(tell()),
            }
        }
        let obj = q.as_object().ok_or_else(|| err("invalid_argument"))?;
        let props = &spec["inputSchema"]["properties"];
        for (k, v) in obj {
            let p = &props[k];
            if p.is_null()
                || match text(p, "type") {
                    "integer" => !v.is_i64(),
                    "string" => !v.is_string(),
                    "boolean" => !v.is_boolean(),
                    "array" => !v.is_array(),
                    _ => false,
                }
            {
                return Err(argument(match text(p, "type") {
                    "" => format!("{name} has no argument named {k}."),
                    kind => format!("{k} must be of type {kind}."),
                }));
            }
        }
        for key in spec["inputSchema"]["required"].as_array().unwrap() {
            let key = key.as_str().unwrap();
            if obj.get(key).is_none() {
                return Err(argument(format!("{name} needs {key}.")));
            }
        }
        // A slight loss that does not affect reading or coordinates. The gateway build
        // serves programs that expect lossless images.
        if !cfg!(feature = "hermes") && !props["quality"].is_null() && q.get("quality").is_none() {
            q["quality"] = json!(90);
        }
        let policy = if cfg!(feature = "hermes") {
            env::var("LITE_CONTROL_MODE").unwrap_or_default()
        } else {
            String::new()
        };
        let placements = match policy.as_str() {
            "main" => json!(["here"]),
            "work" => json!(["work"]),
            _ => json!(["work", "here"]),
        };
        match policy.as_str() {
            "main" if name == "start" => q["mode"] = json!("window"),
            "main" if name == "use_window" && q["placement"] == "work" => {
                return Err(err("main_screen_only"));
            }
            "work" if name == "start" => q["mode"] = json!("work"),
            "work" if name == "use_window" && q["placement"] == "here" => {
                return Err(err("work_screen_only"));
            }
            _ => {}
        }
        match name {
            "windows" => return self.send(name, q),
            "status" | "start" => {
                let work = if name == "start" {
                    q["mode"] != "window"
                } else if self.active {
                    self.work
                } else {
                    policy != "main"
                };
                if name == "start" {
                    q["virtual"] = json!(work);
                }
                let mut v = self.send(name, q)?;
                if name == "start" {
                    self.active = true;
                    self.work = work;
                }
                v["allowed_placements"] = placements;
                v["default_placement"] = json!(if work { "work" } else { "here" });
                return Ok(v);
            }
            "finish" => {
                if self.active {
                    self.send("stop", json!({}))?;
                    self.active = false
                }
                return Ok(json!({"ok":true,"stopped":true}));
            }
            _ => {}
        }
        if !self.active {
            return Err(err("not_started"));
        }
        if name == "act_script" {
            // The desktop relay gives up on a call after about 12 seconds.
            let relay = cfg!(feature = "hermes") && env::args().any(|a| a == "--relay");
            return script::run(&q, if relay { 9000 } else { u64::MAX }, &self.cancel, &|op, q| self.send(op, q));
        }
        let op = match name {
            "use_window" => {
                let work = match text(&q, "placement") {
                    "work" => true,
                    "here" => false,
                    "" => self.work,
                    _ => return Err(err("invalid_argument")),
                };
                if work {
                    self.send("start", json!({"virtual":true}))?;
                    q["display"] = json!("virtual")
                }
                self.send(if work { "move" } else { "attach" }, q.clone())?;
                let mut shot = json!({"window":q["window"]});
                for key in ["max_side", "skip_unchanged", "quality"] {
                    if let Some(value) = q.get(key) {
                        shot[key] = value.clone();
                    }
                }
                q = shot;
                "capture".to_string()
            }
            "act" => {
                let op = text(&q, "action");
                if !engine::INPUTS.contains(&op) {
                    return Err(err("invalid_action"));
                }
                op.into()
            }
            "act_sequence" => {
                // Stay within the desktop relay deadline even for a long batch.
                // Short calls keep their synchronous result, including any final PNG.
                if cfg!(feature = "hermes")
                    && env::args().any(|a| a == "--relay")
                    && !flag(&q, "background")
                {
                    q["background"] = json!(true);
                    let accepted = self.send("sequence", q)?;
                    let Some(task) = accepted["task_id"].as_str() else {
                        return Ok(accepted);
                    };
                    let mut state = self.send(
                        "task",
                        json!({"task_id":task,"operation":"wait","wait_ms":11500}),
                    )?;
                    if let Some(mut result) = state.as_object_mut().and_then(|v| v.remove("result"))
                    {
                        if let Some((kind, image)) = state.as_object_mut().and_then(take_image) {
                            result[kind] = image;
                        }
                        return Ok(result);
                    }
                    state["next"] = json!(
                        "The batch is still running. Check task with this task_id. Do not resubmit the actions."
                    );
                    return Ok(state);
                }
                "sequence".into()
            }
            "release" => {
                if flag(&q, "primary") {
                    q["display"] = json!("primary")
                }
                name.into()
            }
            _ => name.into(),
        };
        self.send(&op, q)
    }
}
// Say whether a failed step may be sent again. Messages explain the cause, but a
// repeated click or message is the costlier mistake.
fn advise(name: &str, answer: &mut V) {
    let v = match name {
        "act" | "act_sequence" => answer,
        "task" if answer.get("result").is_some() => &mut answer["result"],
        _ => return,
    };
    let next = if v["ok"] == false {
        if matches!(
            text(v, "code"),
            "stopped_by_user" | "session_ended" | "paused" | "task_cancelled" | "transport_lost"
        ) || v.get("failed_step").is_none()
        {
            return;
        }
        let done = num(v, "completed");
        if v["failed_step_attempted"] == true {
            "The failed step may have taken effect. Look at the window first, and do not send that step again unless it clearly did nothing.".to_string()
        } else if v["revision_valid"] == true || v.get("results").is_none() {
            "Nothing was sent. The revision still works, so correct the step and send it again.".to_string()
        } else if done > 0 {
            format!("Steps 1 to {done} were sent. Get a new revision and continue from step {}. Do not repeat the earlier ones.", done + 1)
        } else {
            "Nothing was sent. Get a new revision before trying again.".to_string()
        }
    } else if name == "act" && v["frame_unchanged"] == true && v["effect"] != "verified" {
        "Nothing visible changed. Do not repeat it the same way. Check the target, or use inspect and a field.".to_string()
    } else {
        return;
    };
    v["next"] = json!(next);
}
fn respond(id: V, mut answer: V) {
    let img = answer.as_object_mut().and_then(take_image);
    let mut content = vec![json!({"type":"text","text":answer.to_string()})];
    if let Some((kind, image)) = img {
        content.push(json!({"type":"image","mimeType":format!("image/{kind}"),"data":image}));
    }
    reply(id, json!({"isError":answer["ok"]!=true,"content":content}));
}
fn announce(session: String, task_id: String, enabled: Arc<AtomicBool>) {
    thread::spawn(move || {
        let wait = json!({"session":session,"command":"task","task_id":task_id,"operation":"wait","wait_ms":10000});
        while enabled.load(Ordering::Acquire) {
            let Ok(v) = ipc::send(wait.clone()) else {
                break;
            };
            if v["ok"] != true {
                break;
            }
            if v.get("result").is_some() {
                if enabled.load(Ordering::Acquire) {
                    emit(
                        json!({"jsonrpc":"2.0","method":"notifications/message","params":{
                        "level":"info","logger":"litecua","data":{"task_id":task_id,"state":v["state"],
                        "completed":v["completed"],"total":v["total"],"code":v["result"]["code"]}}}),
                    )
                }
                break;
            }
        }
    });
}
pub fn run() {
    let session = format!("mcp-{}", id());
    #[cfg(feature = "hermes")]
    let session = env::var("LITE_CONTROL_SESSION").unwrap_or(session);
    let _ = NOTICE.set(Stop(ipc::stop_notice(&session)));
    let (tx, rx) = mpsc::sync_channel::<(V, V, Arc<AtomicBool>)>(32);
    let pending = Arc::new(Mutex::new(HashMap::<String, Arc<AtomicBool>>::new()));
    let map = pending.clone();
    let label = session.clone();
    let monitor = cfg!(feature = "hermes")
        && env::var_os("LITE_CONTROL_SESSION").is_some()
        && env::args().any(|a| a == "--monitor");
    let client = Client {
        session,
        active: monitor,
        work: env::var("LITE_CONTROL_MODE").as_deref() != Ok("main"),
        monitor,
        cancel: Default::default(),
    };
    let state = Arc::new(Mutex::new(client.clone()));
    let shared = state.clone();
    let current = Arc::new(Mutex::new(None::<String>));
    let in_flight = current.clone();
    let logging = Arc::new(AtomicBool::new(true));
    let notices = logging.clone();
    let thread = thread::spawn(move || {
        let mut client = client;
        for (id, params, cancel) in rx {
            {
                let mut active = in_flight.lock().unwrap();
                if cancel.load(Ordering::Acquire) {
                    map.lock().unwrap().remove(&id.to_string());
                    continue;
                }
                *active = Some(id.to_string());
            }
            client.cancel = cancel.clone();
            let mut answer = result(client.call(text(&params, "name"), params["arguments"].clone()));
            advise(text(&params, "name"), &mut answer);
            *in_flight.lock().unwrap() = None;
            map.lock().unwrap().remove(&id.to_string());
            if cancel.load(Ordering::Acquire) && !monitor {
                let _ = client.call("finish", json!({}));
            }
            *shared.lock().unwrap() = client.clone();
            if !cancel.load(Ordering::Acquire) {
                let notify = flag(&params["arguments"], "notify_on_complete")
                    && !monitor
                    && !env::args().any(|a| a == "--relay");
                let task = answer["task_id"].as_str().map(str::to_owned);
                respond(id, answer);
                if notify && let Some(id) = task {
                    announce(client.session.clone(), id, notices.clone());
                }
            }
        }
        if !monitor {
            let _ = client.call("finish", json!({}));
        }
    });
    let mut init = false;
    let mut stdin = io::stdin().lock();
    loop {
        // One damaged line must not end the connection.
        let mut raw = vec![];
        if !stdin.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
            break;
        }
        let Ok(raw) = String::from_utf8(raw) else {
            error(V::Null, -32700, "The message is not UTF-8");
            continue;
        };
        if raw.trim().is_empty() {
            continue;
        }
        if raw.len() > 131072 {
            error(V::Null, -32600, "Message too large");
            continue;
        }
        let Ok(r) = parse(&raw) else {
            error(V::Null, -32700, "Invalid JSON");
            continue;
        };
        let id = r["id"].clone();
        let p = &r["params"];
        let method = text(&r, "method");
        if id.is_null() {
            if method == "notifications/cancelled" {
                let key = p["requestId"].to_string();
                let active = current.lock().unwrap();
                if let Some(c) = pending.lock().unwrap().get(&key) {
                    c.store(true, Ordering::Release);
                    if !monitor && active.as_ref() == Some(&key) {
                        ipc::interrupt(&label)
                    }
                }
            }
            continue;
        }
        match method {
            "initialize" => {
                init = true;
                let version = match text(p, "protocolVersion") {
                    v @ ("2025-06-18" | "2025-03-26" | "2024-11-05") => v,
                    _ => "2025-11-25",
                };
                reply(
                    id,
                    json!({"protocolVersion":version,"serverInfo":{"name":"litecua","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{"listChanged":false},"logging":{}}}),
                )
            }
            "ping" => reply(id, json!({})),
            _ if !init => error(id, -32002, "Initialize first"),
            "logging/setLevel" => {
                logging.store(
                    matches!(text(p, "level"), "debug" | "info"),
                    Ordering::Release,
                );
                reply(id, json!({}));
            }
            "tools/list" => reply(id, tools()),
            "tools/call" => {
                let mut lock = pending.lock().unwrap();
                let cancel = Arc::new(AtomicBool::new(false));
                if lock.len() >= 32 || lock.contains_key(&id.to_string()) {
                    error(id, -32600, "Duplicate or busy");
                    continue;
                }
                // Read/monitor calls never own the input session or finish it on cancellation.
                let mut reader = state.lock().unwrap().clone();
                if reader.active
                    && matches!(text(p, "name"), "task" | "status" | "windows" | "capture")
                {
                    lock.insert(id.to_string(), cancel.clone());
                    let replies = pending.clone();
                    let params = p.clone();
                    thread::spawn(move || {
                        let mut answer =
                            result(reader.call(text(&params, "name"), params["arguments"].clone()));
                        advise(text(&params, "name"), &mut answer);
                        replies.lock().unwrap().remove(&id.to_string());
                        if !cancel.load(Ordering::Acquire) {
                            respond(id, answer);
                        }
                    });
                    continue;
                }
                if tx
                    .try_send((id.clone(), p.clone(), cancel.clone()))
                    .is_err()
                {
                    error(id, -32600, "Duplicate or busy");
                    continue;
                }
                lock.insert(id.to_string(), cancel);
            }
            _ => error(id, -32601, "Method not found"),
        }
    }
    logging.store(false, Ordering::Release);
    for c in pending.lock().unwrap().values() {
        c.store(true, Ordering::Release)
    }
    if !monitor {
        ipc::interrupt(&label);
    }
    drop(tx);
    let _ = thread.join();
}
