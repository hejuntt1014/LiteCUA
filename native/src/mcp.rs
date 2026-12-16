use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
fn tools() -> V {
    serde_json::from_str(include_str!("../tools.json")).unwrap()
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
struct Client {
    session: String,
    active: bool,
    work: bool,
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
        let v = ipc::send(q)?;
        if v["ok"] == false { Err(v) } else { Ok(v) }
    }
    fn call(&mut self, name: &str, mut q: V) -> R {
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
                return Err(err("invalid_argument"));
            }
        }
        if spec["inputSchema"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| obj.get(v.as_str().unwrap()).is_none())
        {
            return Err(err("invalid_argument"));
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
                q = json!({"window":q["window"]});
                "capture".to_string()
            }
            "act" => {
                let op = text(&q, "action");
                if !engine::INPUTS.contains(&op) {
                    return Err(err("invalid_action"));
                }
                op.into()
            }
            "act_sequence" => "sequence".into(),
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
pub fn run() {
    let session = format!("mcp-{}", id());
    #[cfg(feature = "hermes")]
    let session = env::var("LITE_CONTROL_SESSION").unwrap_or(session);
    let (tx, rx) = mpsc::sync_channel::<(V, V, Arc<AtomicBool>)>(32);
    let pending = Arc::new(Mutex::new(HashMap::<String, Arc<AtomicBool>>::new()));
    let map = pending.clone();
    let label = session.clone();
    let thread = thread::spawn(move || {
        let mut client = Client {
            session,
            work: true,
            active: false,
        };
        for (id, params, cancel) in rx {
            if cancel.load(Ordering::Acquire) {
                continue;
            }
            let mut answer =
                result(client.call(text(&params, "name"), params["arguments"].clone()));
            map.lock().unwrap().remove(&id.to_string());
            if cancel.load(Ordering::Acquire) {
                let _ = client.call("finish", json!({}));
                continue;
            }
            let img = answer.as_object_mut().and_then(|o| o.remove("png"));
            let mut content = vec![json!({"type":"text","text":answer.to_string()})];
            if let Some(png) = img {
                content.push(json!({"type":"image","mimeType":"image/png","data":png}))
            }
            reply(id, json!({"isError":answer["ok"]!=true,"content":content}))
        }
        let _ = client.call("finish", json!({}));
    });
    let mut init = false;
    for raw in io::stdin().lock().lines().map_while(Result::ok) {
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
                if let Some(c) = pending.lock().unwrap().get(&p["requestId"].to_string()) {
                    c.store(true, Ordering::Release);
                    ipc::interrupt(&label)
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
                    json!({"protocolVersion":version,"serverInfo":{"name":"litecua","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{"listChanged":false}}}),
                )
            }
            "ping" => reply(id, json!({})),
            _ if !init => error(id, -32002, "Initialize first"),
            "tools/list" => reply(id, tools()),
            "tools/call" => {
                let mut lock = pending.lock().unwrap();
                let cancel = Arc::new(AtomicBool::new(false));
                if lock.contains_key(&id.to_string())
                    || tx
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
    for c in pending.lock().unwrap().values() {
        c.store(true, Ordering::Release)
    }
    ipc::interrupt(&label);
    drop(tx);
    let _ = thread.join();
}
