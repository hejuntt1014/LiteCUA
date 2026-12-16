//! The cua-driver command line, as Hermes Agent drives it.
//!
//! `serve` holds an endpoint socket for one Hermes driver connection (Hermes
//! treats it as the daemon). `call` checks the endpoint and forwards the tool
//! to the per-user worker with the channel and the turn's policy.
use crate::{ipc, util::*, worker};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value as V, json};
use std::{
    env, fs,
    io::{self, BufRead, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const TOOLS: &str = include_str!("../gateway.json");

fn endpoint_name(a: &[String]) -> R<String> {
    let name = a
        .windows(2)
        .find(|v| v[0] == "--socket")
        .map(|v| v[1].clone())
        .or_else(|| env::var("CUA_DRIVER_SOCKET").ok())
        .unwrap_or_else(|| "hermes-lite-default".into());
    let path = ipc::endpoint_path(&name)?;
    Ok(path.file_stem().unwrap().to_string_lossy().into_owned())
}

pub fn run(a: &[String]) {
    let rest: Vec<&String> = {
        let mut out = vec![];
        let mut skip = false;
        for (i, x) in a.iter().enumerate() {
            if skip {
                skip = false;
                continue;
            }
            if x == "--socket" {
                skip = i + 1 < a.len();
                continue;
            }
            out.push(x);
        }
        out
    };
    let name = match endpoint_name(a) {
        Ok(n) => n,
        Err(e) => {
            emit(&wrap(Err(e)));
            std::process::exit(1)
        }
    };
    let verb = rest.first().map(|s| s.as_str()).unwrap_or("");
    let r = match verb {
        "--version" | "version" => {
            println!("cua-driver {} (litecua-unix)", env!("CARGO_PKG_VERSION"));
            return;
        }
        "serve" => return endpoint(&name),
        "mcp" => return rpc(&name),
        "list-tools" | "tools" => Ok(serde_json::from_str(TOOLS).unwrap_or(V::Null)),
        "call" if rest.len() >= 2 => {
            let args = rest.get(2).map(|s| s.as_str()).unwrap_or("{}");
            serde_json::from_str::<V>(if args.trim().is_empty() { "{}" } else { args })
                .map_err(|_| err("invalid_json"))
                .and_then(|args| call(&name, rest[1], &args))
        }
        "status" | "stop" => {
            let p = ipc::endpoint_path(&name).unwrap_or_default();
            ipc::request(&p, &json!({"tool":format!("${verb}")}), Duration::from_secs(10))
                .or_else(|e| if verb == "stop" { Ok(json!({"ok":true,"running":false})) } else { Err(e) })
        }
        _ => Err(err("unknown_command")),
    };
    let v = wrap(r);
    let failed = v["ok"] == false;
    if verb == "call" && v["transport_closed"] == true || verb == "status" && failed {
        // Hermes recognises this lifecycle diagnostic on a nonzero exit.
        eprintln!("cua-driver daemon is not running.");
    }
    emit(&v);
    if failed {
        std::process::exit(1)
    }
}

pub fn wrap(r: R) -> V {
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

fn endpoint(name: &str) {
    let path = match ipc::endpoint_path(name) {
        Ok(p) => p,
        Err(e) => return emit(&e),
    };
    let listener = match ipc::bind(&path) {
        Ok(l) => l,
        Err(e) if e["code"] == "already_running" => return emit(&json!({"ok":true,"running":true,"endpoint":name})),
        Err(e) => return emit(&e),
    };
    // Start the worker now so the first call does not pay for it.
    if !ipc::alive(&ipc::worker_path()) {
        let _ = worker::spawn();
    }
    let last = Arc::new(Mutex::new(Instant::now()));
    {
        let last = last.clone();
        let path = path.clone();
        std::thread::spawn(move || loop {
            sleep_ms(2000);
            let idle = last.lock().map(|l| l.elapsed()).unwrap_or_default();
            if idle > Duration::from_secs(660) || !owner_alive() {
                let _ = fs::remove_file(&path);
                std::process::exit(0);
            }
        });
    }
    let p2 = path.clone();
    ipc::serve(listener, move |q| {
        *last.lock().unwrap() = Instant::now();
        match text(&q, "tool") {
            "$stop" => {
                let _ = fs::remove_file(&p2);
                None
            }
            _ => Some(json!({"ok":true,"backend":"lite","running":true,"endpoint":p2.file_stem().map(|s|s.to_string_lossy().into_owned())})),
        }
    });
}

pub fn call(name: &str, tool: &str, a: &V) -> R {
    let path = ipc::endpoint_path(name)?;
    // Without the endpoint Hermes must restart the daemon; nothing was sent.
    if ipc::request(&path, &json!({"tool":"$touch"}), Duration::from_secs(5)).is_err() {
        let mut f = err("not_running");
        f["transport_closed"] = json!(true);
        return Err(f);
    }
    let mode = env::var("LITE_CONTROL_MODE").unwrap_or_else(|_| "smart".into());
    let session = env::var("LITE_CONTROL_SESSION").unwrap_or_default();
    let parent = env::var("LITE_CONTROL_PARENT").ok().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    let mut reply = worker::send(&json!({"tool":tool,"args":a,"channel":name,"policy":mode,"session":session,"parent":parent}))?;
    if reply["ok"] == false {
        return Err(reply);
    }
    if let (Some(data), Some(file)) = (reply["screenshot_png_b64"].as_str(), a["screenshot_out_file"].as_str()) {
        let dest = std::path::Path::new(file);
        if !dest.is_absolute() || !dest.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")) {
            return Err(err("invalid_output"));
        }
        let bytes = B64.decode(data).map_err(sys)?;
        let mut f = fs::OpenOptions::new().create_new(true).write(true).open(dest).map_err(sys)?;
        f.write_all(&bytes).map_err(sys)?;
        reply.as_object_mut().unwrap().remove("screenshot_png_b64");
        reply["screenshot_file_path"] = json!(file)
    }
    Ok(reply)
}

fn rpc(name: &str) {
    // Keep an endpoint for this MCP connection.
    let path = ipc::endpoint_path(name).unwrap_or_else(|_| PathBuf::new());
    if !ipc::alive(&path) {
        if let Ok(exe) = env::current_exe() {
            let _ = std::process::Command::new(exe)
                .args(["--gateway", "--socket", name, "serve"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            for _ in 0..60 {
                if ipc::alive(&path) {
                    break;
                }
                sleep_ms(50);
            }
        }
    }
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(q) = serde_json::from_str::<V>(&line) else { continue };
        let id = &q["id"];
        if id.is_null() {
            continue;
        }
        let out = match text(&q, "method") {
            "initialize" => json!({"protocolVersion":"2025-06-18","serverInfo":{"name":"lite-control","version":"2.0.23"},"capabilities":{"tools":{}}}),
            "tools/list" => serde_json::from_str(TOOLS).unwrap_or(V::Null),
            "tools/call" => {
                let p = &q["params"];
                let mut r = wrap(call(name, text(p, "name"), &p["arguments"]));
                let png = r.as_object_mut().unwrap().remove("screenshot_png_b64");
                let mut content = vec![json!({"type":"text","text":r.to_string()})];
                if let Some(img) = png.filter(|p| p.is_string()) {
                    content.push(json!({"type":"image","mimeType":"image/png","data":img}))
                }
                json!({"isError":r["ok"]==false,"structuredContent":r,"content":content})
            }
            "ping" => json!({}),
            m => {
                emit(&json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("Method not found: {m}")}}));
                continue;
            }
        };
        emit(&json!({"jsonrpc":"2.0","id":id,"result":out}))
    }
}

/// Status lines for Lite's preview window, one JSON object a second.
pub fn watch(a: &[String]) {
    let session = a.first().cloned().unwrap_or_default();
    loop {
        let v = result(ipc::request(&ipc::worker_path(), &json!({"tool":"$peek"}), Duration::from_secs(5)));
        let mut v = v;
        v["watch_session"] = json!(session);
        if writeln!(io::stdout().lock(), "{v}").is_err() {
            return;
        }
        sleep_ms(1000);
    }
}
