use super::*;
#[derive(Default)]
pub struct State {
    frames: HashMap<H, Frame>,
}
struct Frame {
    channel: String,
    revision: String,
    area: Rect,
    size: Rect,
    tokens: Vec<V>,
}
fn lease(channels: &mut HashMap<String, V>, q: &V) -> R {
    let name = text(q, "tool");
    let a = &q["args"];
    let mut sid = text(a, "session").to_owned();
    if sid.is_empty() && channels.len() == 1 {
        sid = channels.keys().next().unwrap().clone()
    }
    if sid.is_empty()
        || sid.len() > 128
        || !sid
            .bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"_.:-".contains(&x))
    {
        return Err(err("session_required"));
    }
    if name == "start_session" {
        if channels.len() >= 32 && !channels.contains_key(&sid) {
            return Err(err("session_limit"));
        }
        let c=channels.entry(sid.clone()).or_insert_with(||json!({"channel":id(),"max":0,"cursor":true,"shared":env::var("LITE_GATEWAY_SHARED_POINTER").as_deref()==Ok("1"),"scope":"auto"}));
        return Ok(json!({"ok":true,"active":true,"session":sid,"capture_scope":c["scope"]}));
    }
    let s = channels.get_mut(&sid).ok_or_else(|| err("session_ended"))?;
    match name {
        "end_session" => {
            channels.remove(&sid);
            Ok(json!({"ok":true,"active":false,"session":sid}))
        }
        "get_session" => {
            Ok(json!({"ok":true,"session":sid,"state":"active","recording_active":false}))
        }
        "set_agent_cursor_enabled" => {
            s["cursor"] = a["enabled"].clone();
            Ok(json!({"ok":true,"enabled":s["cursor"]==true&&s["shared"]!=true}))
        }
        "get_config" | "set_config" => {
            if name == "set_config" {
                for k in ["max_image_dimension", "capture_scope"] {
                    let Some(v) = a
                        .get(k)
                        .or_else(|| if a["key"] == k { a.get("value") } else { None })
                    else {
                        continue;
                    };
                    if k == "max_image_dimension" {
                        s["max"] = json!(
                            v.as_i64()
                                .filter(|i| (0..=32768).contains(i))
                                .ok_or_else(|| err("invalid_size"))?
                        )
                    } else {
                        s["scope"] = json!(
                            v.as_str()
                                .filter(|x| matches!(*x, "window" | "desktop" | "auto"))
                                .ok_or_else(|| err("invalid_scope"))?
                        )
                    }
                }
            }
            Ok(
                json!({"ok":true,"capture_scope":s["scope"],"max_image_dimension":s["max"],"pointer_mode":if s["shared"]==true{"shared"}else{"independent"},"agent_cursor":{"enabled":s["cursor"]==true&&s["shared"]!=true}}),
            )
        }
        "list_windows" | "list_apps" => {
            let mut rows = vec![];
            for h in windows() {
                let p = pid(h);
                if a.get("pid").is_some() && num(a, "pid") != p as i64 {
                    continue;
                }
                let exe = format!("{}.exe", app(p));
                if name == "list_apps" {
                    if !rows.iter().any(|v: &V| v["pid"] == p) {
                        rows.push(json!({"pid":p,"name":exe,"app_name":exe,"is_running":true}))
                    }
                } else {
                    let d = info(h, true, false);
                    rows.push(json!({"pid":p,"window_id":h,"app_name":exe,"title":d["title"],"is_on_screen":d["minimized"]==false,"z_index":512-rows.len()as i32,"frame":d["bounds"],"bounds":d["bounds"],"owner_window":d["owner_window"],"display":d["display"],"enabled":d["enabled"]}))
                }
            }
            Ok(if name == "list_apps" {
                json!({"ok":true,"apps":rows})
            } else {
                json!({"ok":true,"windows":rows})
            })
        }
        _ => Ok(json!({"ok":true,"lease":s})),
    }
}
fn endpoint(path: &str) {
    let mut channels = HashMap::new();
    let mut stop = false;
    let mut main = Session::default();
    let parent = env::var("HERMES_LITE_OWNER")
        .ok()
        .and_then(|s| s.parse().ok())
        .map(|p| ipc::Handle(unsafe { OpenProcess(0x100000, 0, p) }));
    ipc::serve(path, |incoming, elapsed| {
        if stop || elapsed > 660 || parent.as_ref().is_some_and(|h| h.done()) {
            return None;
        }
        let Some((q, h)) = incoming else {
            return Some(V::Null);
        };
        let cmd = text(&q, "tool");
        if matches!(cmd, "$stop" | "$status") {
            stop = cmd == "$stop";
            return Some(json!({"ok":true,"backend":"lite","running":!stop}));
        }
        let mut r = result(lease(&mut channels, &q));
        if q["scoped"] == false && r["lease"].is_object() {
            let req = json!({"command":"_gateway","session":"main","policy":"main","lease":r["lease"],"tool":cmd,"args":q["args"]});
            main.life.peer = h;
            r = result(main.gateway(&req));
            main.life.peer = null_mut()
        }
        Some(r)
    });
}
fn call(path: &str, cmd: &str, a: &V) -> R {
    // Main-screen gateway calls keep their channel in the official endpoint.
    // Its sibling CLI receives a turn label solely for worker ownership.
    let scope = env::var("LITE_CONTROL_SESSION").ok()
        .filter(|_| env::var("LITE_CONTROL_MODE").as_deref() != Ok("main"));
    let mut reply = ipc::remote(path, &json!({"tool":cmd,"args":a,"scoped":scope.is_some()}))
        .map_err(|mut failure| {
            // No pipe opened, so the gateway may safely renew this transport.
            // Never signal a restart for a dropped reply to a dispatched input.
            if failure["code"] == "not_running" {
                failure["transport_closed"] = json!(true);
            }
            failure
        })?;
    if let Some(label) = scope {
        if reply["lease"].is_object() {
            let mode = env::var("LITE_CONTROL_MODE").unwrap_or_else(|_| "smart".into());
            reply = ipc::send(
                json!({"command":"_gateway","session":label,"policy":mode,"parent":env::var("LITE_CONTROL_PARENT").ok(),"tool":cmd,"args":a,"lease":reply["lease"]}),
            )?;
        }
    }
    if reply["ok"] == false {
        return Err(reply);
    }
    if let (Some(data), Some(file)) = (
        reply["screenshot_png_b64"].as_str(),
        a["screenshot_out_file"].as_str(),
    ) {
        let dest = std::path::Path::new(file);
        if !dest.is_absolute()
            || !dest
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("png"))
        {
            return Err(err("invalid_output"));
        }
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dest)
            .map_err(sys)?;
        f.write_all(&B64.decode(data).map_err(sys)?).map_err(sys)?;
        reply.as_object_mut().unwrap().remove("screenshot_png_b64");
        reply["screenshot_file_path"] = json!(file)
    }
    Ok(reply)
}
fn wrap(r: R) -> V {
    let mut v = result(r);
    if v["ok"] == false {
        v["isError"] = json!(true);
        if v["message"].is_null() {
            v["message"] = v["error"].clone()
        }
        if v["failed_step_attempted"].is_null() {
            v["failed_step_attempted"] = json!(false)
        }
    }
    v
}
fn rpc(path: &str) {
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(q) = parse(&line) else { continue };
        let id = &q["id"];
        if id.is_null() {
            continue;
        }
        let out = match text(&q, "method") {
            "initialize" => {
                json!({"protocolVersion":"2025-06-18","serverInfo":{"name":"lite-control","version":"2.0.23"},"capabilities":{"tools":{}}})
            }
            "tools/list" => serde_json::from_str(include_str!("../gateway.json")).unwrap(),
            "tools/call" => {
                let p = &q["params"];
                let mut r = wrap(call(path, text(p, "name"), &p["arguments"]));
                let png = r.as_object_mut().unwrap().remove("screenshot_png_b64");
                let mut content = vec![json!({"type":"text","text":r.to_string()})];
                if let Some(img) = png.filter(|p| p.is_string()) {
                    content.push(json!({"type":"image","mimeType":"image/png","data":img}))
                }
                json!({"isError":r["ok"]==false,"structuredContent":r,"content":content})
            }
            _ => json!({}),
        };
        emit(json!({"jsonrpc":"2.0","id":id,"result":out}))
    }
}
pub fn run(a: &[String]) {
    if a[0] == "--lite-watch" {
        watch(a);
        return;
    }
    let Some(endpoint_name) = a
        .windows(2)
        .find(|v| v[0] == "--socket")
        .map(|v| v[1].as_str())
    else {
        emit(wrap(Err(err("missing_endpoint"))));
        return;
    };
    if !endpoint_name.starts_with("hermes-lite-")
        || endpoint_name.len() > 100
        || !endpoint_name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        emit(wrap(Err(err("invalid_endpoint"))));
        return;
    }
    let path = format!(r"\\.\pipe\{}", endpoint_name);
    let verb = a.get(1).map(String::as_str).unwrap_or("");
    let r = match verb {
        "serve" => return endpoint(&path),
        "mcp" => return rpc(&path),
        "call" if a.len() >= 4 => parse(&a[3]).and_then(|args| call(&path, &a[2], &args)),
        "status" | "stop" => call(&path, &format!("${}", verb), &json!({})),
        _ => Err(err("unknown_command")),
    };
    let v = wrap(r);
    let failed = v["ok"] == false;
    if verb == "call" && v["transport_closed"] == true {
        // Hermes recognises this CLI lifecycle diagnostic on a nonzero exit.
        // Preserve structured stdout for clients consuming the JSON envelope.
        eprintln!("cua-driver daemon is not running.");
    }
    emit(v);
    if failed {
        std::process::exit(1)
    }
}
fn watch(a: &[String]) {
    if a.len() != 3 {
        return;
    }
    chrome::tint();
    chrome::tasks();
    let mut shown = false;
    loop {
        let v = result(ipc::send(json!({"command":"peek","session":a[1]})));
        if let Some(rows) = v["windows"].as_array() {
            chrome::update(
                v["paused"] == true,
                rows.iter()
                    .map(|w| text(w, "app"))
                    .collect::<Vec<_>>()
                    .join(" · "),
            );
        }
        if writeln!(io::stdout().lock(), "{v}").is_err() {
            return;
        }
        if v["display_active"] == true && a[2] == "preview" && !shown {
            let id = v["displays"]
                .as_array()
                .and_then(|rows| rows.iter().find(|d| d["owned_virtual"] == true))
                .map(|d| text(d, "id"))
                .unwrap_or("");
            if let Some(screen) = display::screens()
                .into_iter()
                .find(|s| s.name == id && !s.primary)
            {
                hud::watch(Some(screen));
                println!("preview ready");
                shown = true
            }
        }
        if shown && v["code"] == "workspace_busy" {
            // Stop displaying the other owner's desktop, but keep watching
            // for this session to reacquire it.
            hud::watch(None);
            shown = false;
        }
        if shown && v["running"] == false {
            return;
        }
        sleep(370);
    }
}

fn scale(b: Rect, max: i64) -> R<Rect> {
    if !(0..=32768).contains(&max) || !b.valid() {
        return Err(err("invalid_size"));
    }
    let side = b.w.max(b.h) as i64;
    let f = if max == 0 {
        1.
    } else {
        (max as f64 / side as f64).min(1.)
    };
    Ok(Rect {
        x: 0,
        y: 0,
        w: ((b.w as f64 * f).round() as i32).max(1),
        h: ((b.h as f64 * f).round() as i32).max(1),
    })
}
fn screenshot(h: H, b: Rect, size: Rect) -> R<String> {
    let src = probe::screenshot(h, b, true)?;
    Ok(B64.encode(src.resize(size)?.png(size)?))
}
fn focus(h: H) -> R<()> {
    input::free_hands(&[])?;
    unsafe {
        if fg() != h {
            SetForegroundWindow(h as HWND);
            sleep(100)
        }
        if fg() != h {
            return Err(err("focus_denied"));
        }
        Ok(())
    }
}
impl Session {
    pub fn gateway(&mut self, q: &V) -> R {
        let a = &q["args"];
        let lease = &q["lease"];
        let cmd = text(q, "tool");
        let channel = text(lease, "channel");
        let main = q["policy"] == "main";
        if !main { self.surface.verify()?; }
        let strict = q["policy"] == "work";
        if self.session.is_empty() {
            if main {
                self.session = ipc::label(q).into();
                hud::start(None)
            } else {
                self.start(q, false)?;
            }
        }
        self.life.guard()?;
        if !matches!(text(a, "delivery_mode"), "" | "foreground" | "background") {
            return Err(err("invalid_delivery"));
        }
        if a.get("modifier")
            .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
        {
            return Err(err("unsupported_modifiers"));
        }
        let front = a["delivery_mode"] == "foreground" || cmd == "bring_to_front";
        if front && strict {
            return Err(err("work_screen_only"));
        }
        let max = if a.get("max_image_dimension").is_some() {
            num(a, "max_image_dimension")
        } else {
            num(lease, "max")
        };
        if cmd == "get_desktop_state" {
            let work = !main && self.work.is_some();
            if !work && strict {
                return Err(err("work_screen_only"));
            }
            let b = if work {
                self.area(0)?
            } else {
                display::screens()
                    .into_iter()
                    .find(|s| s.primary)
                    .ok_or_else(|| err("display_missing"))?
                    .b
            };
            let size = scale(b, max)?;
            return Ok(
                json!({"ok":true,"backend":"lite","scope":if work{"virtual"}else{"primary"},"screen_width":b.w,"screen_height":b.h,"screenshot_width":size.w,"screenshot_height":size.h,"screenshot_mime_type":"image/png","screenshot_png_b64":if work { B64.encode(self.surface.pixels(0,b)?.resize(size)?.png(size)?) } else { screenshot(0,b,size)? }}),
            );
        }
        let p = num(a, "pid") as u32;
        let mut h = num(a, "window_id") as H;
        if h == 0 && matches!(cmd, "scroll" | "bring_to_front") {
            let matches = self
                .gw
                .frames
                .iter()
                .filter(|(w, f)| f.channel == channel && pid(**w) == p)
                .collect::<Vec<_>>();
            if matches.len() == 1 {
                h = *matches[0].0
            }
        }
        if h == 0 || p == 0 || pid(h) != p || p == num(q, "parent") as u32 {
            return Err(err("target_changed"));
        }
        // Even smart dispatch must reject a managed work target before
        // bring_to_front or the focus call preceding an input can activate it.
        if front && (self.work_target(h) || self.targets.get(&h).is_some_and(|t| t.moved)) {
            return Err(err("work_screen_only"));
        }
        if cmd == "bring_to_front" {
            focus(h)?;
            return Ok(
                json!({"ok":true,"window_id":h,"effect":"verified","verified":true,"backend":"lite"}),
            );
        }
        if cmd == "get_window_state" {
            self.gw.frames.remove(&h);
            if !main && self.work.is_none() {
                if let Err(e) = self.start(q, true) {
                    if strict {
                        return Err(e);
                    }
                }
            }
            let work = !main && self.work.is_some();
            if !self
                .targets
                .get(&h)
                .is_some_and(|t| t.live() && (!work || self.work_target(h)))
            {
                self.bind(h, p, if work { "virtual" } else { "" }, false)?;
            }
            if work {
                present(h)
            }
            let b = rect(h);
            let c = self.area(h)?;
            let size = scale(b, max)?;
            let pixels = a["include_screenshot"] != false;
            let tree = a["include_accessibility_tree"]
                .as_bool()
                .unwrap_or(!pixels || a.get("tree_format").is_some());
            let png = if pixels {
                Some(screenshot(h, b, size)?)
            } else {
                None
            };
            let obs = json!({"tree":true,"labels":true});
            let mut warning = V::Null;
            let view = match self.observe(h, tree, false, &obs, None) {
                Ok(v) => v,
                Err(e) if pixels && tree => {
                    warning = e["code"].clone();
                    self.observe(h, false, false, &obs, None)?
                }
                Err(e) => return Err(e),
            };
            if b != rect(h) || c != self.area(h)? {
                return Err(err("stale_observation"));
            }
            let rev = text(&view, "revision");
            let mut tokens = vec![];
            let mut elements = vec![];
            let title = title(h);
            let mut md = title.clone();
            if let Some(nodes) = view["tree"]["nodes"].as_array() {
                let limit = a["max_elements"].as_u64().unwrap_or(250).clamp(1, 512) as usize;
                for (i, n) in nodes.iter().take(limit).enumerate() {
                    let index = i + 1;
                    let token = format!("s{rev}:{index}");
                    let r = &n["bounds"];
                    let x = num(r, "x") + i64::from(c.x - b.x);
                    let y = num(r, "y") + i64::from(c.y - b.y);
                    let w = num(r, "width");
                    let height = num(r, "height");
                    let sx = |x: i64| (x as f64 * size.w as f64 / b.w as f64).round() as i64;
                    let sy = |y: i64| (y as f64 * size.h as f64 / b.h as f64).round() as i64;
                    elements.push(json!({"element_index":index,"element_token":token,"role":n["role"],"label":n["label"],"frame":{"x":sx(x),"y":sy(y),"w":sx(w),"h":sy(height)}}));
                    md.push_str(&format!(
                        "\n[{index}] {} {}",
                        text(n, "role"),
                        text(n, "label")
                    ));
                    tokens.push(json!({"token":token,"field":n["field"],"role":n["role"],"x":num(r,"x")+w/2,"y":num(r,"y")+height/2}))
                }
            }
            self.gw.frames.insert(
                h,
                Frame {
                    channel: channel.into(),
                    revision: rev.into(),
                    area: b,
                    size,
                    tokens,
                },
            );
            return Ok(
                json!({"ok":true,"backend":"lite","pid":p,"window_id":h,"window_title":title,"capture_id":rev,"app_name":format!("{}.exe",app(p)),"window_bounds":b.json(),"screenshot_width":size.w,"screenshot_height":size.h,"screenshot_mime_type":"image/png","screenshot_png_b64":png,"elements":elements,"element_count":elements.len(),"tree_markdown":if tree{Some(md)}else{None},"warning":warning}),
            );
        }
        let frame = self
            .gw
            .frames
            .get(&h)
            .filter(|f| f.channel == channel && f.area == rect(h))
            .ok_or_else(|| err("stale_observation"))?;
        let b = self.area(h)?;
        let seen = self
            .seen
            .get(&h)
            .filter(|s| s.revision == frame.revision && s.b == b)
            .ok_or_else(|| err("stale_observation"))?
            .clone();
        if strict && !self.work_target(h) {
            return Err(err("work_screen_only"));
        }
        let token = |k: &str| {
            frame
                .tokens
                .iter()
                .find(|t| t["token"] == a[k])
                .ok_or_else(|| err("stale_element"))
        };
        let pixel = |prefix: &str| -> R<(i64, i64)> {
            let key = if prefix.is_empty() {
                "element_token".to_string()
            } else {
                format!("{prefix}element")
            };
            if a.get(&key).is_some() {
                let n = token(&key)?;
                return Ok((num(n, "x"), num(n, "y")));
            }
            let kx = format!("{prefix}x");
            let ky = format!("{prefix}y");
            let x = num(a, &kx);
            let y = num(a, &ky);
            if a.get(&kx).is_none()
                || a.get(&ky).is_none()
                || !(0..frame.size.w as i64).contains(&x)
                || !(0..frame.size.h as i64).contains(&y)
            {
                return Err(err("outside_window"));
            }
            Ok((
                (2 * x + 1) * frame.area.w as i64 / (2 * frame.size.w as i64)
                    + (frame.area.x - b.x) as i64,
                (2 * y + 1) * frame.area.h as i64 / (2 * frame.size.h as i64)
                    + (frame.area.y - b.y) as i64,
            ))
        };
        if a.get("element_index").is_some() {
            return Err(err("stale_element"));
        }
        let mut input = json!({"window":h,"revision":seen.revision,"command":cmd});
        match cmd {
            "click" | "right_click" | "double_click" | "middle_click" | "scroll"
            | "move_cursor" => {
                let (x, y) = if cmd == "scroll"
                    && a.get("x").is_none()
                    && a.get("element_token").is_none()
                {
                    (b.w as i64 / 2, b.h as i64 / 2)
                } else {
                    pixel("")?
                };
                input["x"] = json!(x);
                input["y"] = json!(y);
                if cmd == "click" {
                    match text(a, "button") {
                        "right" => input["command"] = json!("right_click"),
                        "middle" => input["command"] = json!("middle_click"),
                        "" | "left" => {}
                        _ => return Err(err("invalid_button")),
                    }
                    if !front && a.get("element_token").is_some() {
                        let n = token("element_token")?;
                        if n["role"] == "Button" && n["field"].is_number() {
                            input["command"] = json!("invoke");
                            input["field"] = n["field"].clone()
                        }
                    }
                }
                if cmd == "move_cursor" {
                    input["command"] = json!(if front { "hover" } else { "cursor" })
                }
                if cmd == "scroll" {
                    let n = a["amount"].as_i64().unwrap_or(3).clamp(1, 50);
                    input["steps"] = json!(match text(a, "direction") {
                        "down" | "left" => -n,
                        "up" | "right" => n,
                        _ => return Err(err("invalid_direction")),
                    });
                    input["horizontal"] = json!(matches!(text(a, "direction"), "left" | "right"))
                }
            }
            "set_value" => {
                let f = token("element_token")?;
                if !f["field"].is_number() || !a["value"].is_string() {
                    return Err(err("invalid_value"));
                }
                input["command"] = json!("replace");
                input["field"] = f["field"].clone();
                input["text"] = a["value"].clone()
            }
            "drag" => {
                if let Some(s) = a["path"].as_str() {
                    if !front {
                        return Err(err("foreground_required"));
                    }
                    let points = input::path(s, None)?;
                    let mut path = String::new();
                    for subpath in points {
                        for (i, (x, y)) in subpath.into_iter().enumerate() {
                            let px = (x as f64 * frame.area.w as f64 / frame.size.w as f64).round()
                                as i32
                                + frame.area.x
                                - b.x;
                            let py = (y as f64 * frame.area.h as f64 / frame.size.h as f64).round()
                                as i32
                                + frame.area.y
                                - b.y;
                            path.push_str(&format!("{} {px} {py} ", if i == 0 { "M" } else { "L" }))
                        }
                    }
                    input["path"] = json!(path)
                } else {
                    let (x, y) = pixel("from_")?;
                    let (u, v) = pixel("to_")?;
                    input["path"] = json!(format!("M{x} {y} L{u} {v}"))
                }
            }
            "type_text" => {
                input["command"] = json!("type");
                input["text"] = a["text"].clone();
                input["via"] = json!("message")
            }
            "press_key" | "hotkey" => {
                input["command"] = json!("key");
                input["key"] = if cmd == "hotkey" {
                    json!(
                        a["keys"]
                            .as_array()
                            .ok_or_else(|| err("invalid_key"))?
                            .iter()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join("+")
                    )
                } else {
                    a["key"].clone()
                }
            }
            _ => return Err(err("unknown_tool")),
        }
        if front {
            if input["command"] == "key" {
                input::free_hands(&input::keys(text(&input, "key"))?)?;
            }
            if self.work_target(h) || !binding::enabled(h) || pid(h) != p {
                return Err(err("target_changed"));
            }
            focus(h)?;
            input["via"] = json!("foreground")
        }
        let prev = self.shared;
        self.shared = lease["shared"] == true;
        let existing = if front && cmd == "double_click" {
            Some(all_owned(p))
        } else {
            None
        };
        input["no_marker"] = json!(lease["cursor"] == false);
        let res = self.execute(h, &input);
        self.shared = prev;
        // Gateway clients commonly send click + type without another screenshot.
        // Keep only geometry, never reissue a consumed accessibility token.
        if res.is_ok()
            && self.targets.get(&h).is_some_and(Target::live)
            && client(h) == seen.b
            && self.stack(h) == seen.stack
        {
            self.seen.insert(
                h,
                engine::Seen {
                    fields: V::Null,
                    ..seen
                },
            );
            if let Some(frame) = self.gw.frames.get_mut(&h) {
                frame.tokens.clear();
            }
        }
        if let Some(before) = existing {
            if res.is_ok() && fg() != h {
                let added: Vec<_> = all_owned(p)
                    .into_iter()
                    .filter(|w| !before.contains(w) && visible(*w))
                    .collect();
                if added.len() != 1 || added[0] != fg() {
                    return fail(
                        "foreground_unavailable",
                        "foreground_unavailable: Inspect the new focus before sending further input.",
                    );
                }
                let next = added[0];
                return Ok(
                    json!({"ok":true,"backend":"lite","window_id":next,"path":"foreground","effect":"unverified","message":format!("New window_id={next}. Capture it before further input.")}),
                );
            }
        }
        let v = res?;
        let verified = v["effect"] == "verified";
        Ok(
            json!({"ok":true,"backend":"lite","action":cmd,"path":if !front&&self.work_target(h)&&v["route"]=="window_message"{"work_pointer"}else{text(&v,"route")},"effect":v["effect"],"verified":verified,"foreground_entries":focus::count(),"foreground_returned":focus::returned(),"pointer_recovery":v["pointer_recovery"],"pointer_mode":if lease["shared"]==true{"shared"}else{"independent"},"message":if verified{"Control state verified."}else{"Input dispatched. Check the result before repeating."}}),
        )
    }
}
