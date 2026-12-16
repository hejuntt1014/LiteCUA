//! LiteCUA for Linux and macOS.
//!
//! The gateway speaks the cua-driver command line that Hermes Agent uses
//! (`call <tool> <json> --socket …`, `serve`, `mcp`, `status`, `stop`), so
//! Hermes Desktop Lite can hand it to Hermes in place of the official driver.
//! The behaviour follows trycua/cua's cua-driver (MIT, Copyright (c) 2025
//! Cua AI, Inc.), rewritten for LiteCUA's engine.
mod escape;
mod gateway;
mod img;
mod ipc;
mod platform;
mod util;
mod worker;

use serde_json::json;
use util::*;

const HELP: &str = "lite-control (LiteCUA for Linux and macOS)

  lite-control --gateway --socket NAME serve|mcp|status|stop
  lite-control --gateway --socket NAME call TOOL [JSON]
  lite-control status | stop [--force] | version
  lite-control display open|close|env      the work screen
                                           (close refuses while apps are open on it;
                                            --force ends them)
  lite-control launch PROGRAM [ARGS…]      start a program on the work screen
  lite-control frame [MAX] [OUT.png]       one preview frame and the control state
  lite-control peek                        the control state only
  lite-control control stop|pause|resume [SESSION]
                                           what the preview buttons send; SESSION is
                                           the chat (LITE_CONTROL_SESSION), default the
                                           chat that used the engine last
  lite-control watch-escape                exit once Esc is pressed on the real keyboard
                                           (keys the agent sends do not count)
  lite-control permissions [--request]     macOS Accessibility, Screen Recording and
                                           Input Monitoring; --request shows the prompts
  lite-control --lite-watch SESSION preview|quiet
";

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    // Hermes probes `cua-driver --version`; the gateway CLI may also arrive
    // through the device shim as `--gateway call …`.
    let first = a.first().map(String::as_str).unwrap_or("");
    match first {
        "--worker" => worker::run(),
        "--gateway" => gateway::run(&a[1..]),
        "--lite-watch" => gateway::watch(&a[1..]),
        "" | "help" | "--help" | "-h" => print!("{HELP}"),
        "version" | "--version" | "-V" => println!("lite-control {}", env!("CARGO_PKG_VERSION")),
        "status" => emit(&result(worker::send(&json!({"tool":"$status"})))),
        "peek" => emit(&match worker::send_existing(&json!({"tool":"$peek"})) {
            Some(r) => result(r),
            None => worker::idle_status(),
        }),
        "stop" => emit(&result(stop_worker(a.iter().any(|x| x == "--force")))),
        "display" => {
            let action = a.get(1).map(String::as_str).unwrap_or("env");
            let force = a.iter().any(|x| x == "--force");
            let r = result(worker::send(&json!({"tool":"$work","action":action,"force":force})));
            if action == "env" && a.iter().any(|x| x == "--shell") {
                if let Some(env) = r["env"].as_object() {
                    for (k, v) in env {
                        println!("export {k}={}", shell_quote(v.as_str().unwrap_or("")));
                    }
                }
                return;
            }
            finish(r)
        }
        "launch" => {
            let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
            finish(result(worker::send(&json!({"tool":"$launch","argv":&a[1..],"cwd":cwd}))))
        }
        "frame" => {
            let max = a.get(1).and_then(|m| m.parse::<u32>().ok()).unwrap_or(960);
            let Some(r) = worker::send_existing(&json!({"tool":"$frame","max":max,"with_status":true})) else {
                return finish(json!({"ok":false,"error":"not_running","message":"LiteCUA is not running.",
                    "status":worker::idle_status()}));
            };
            let r = result(r);
            if let (Some(out), Some(png)) = (a.get(2), r["png_b64"].as_str()) {
                use base64::Engine as _;
                match base64::engine::general_purpose::STANDARD.decode(png) {
                    Ok(bytes) => {
                        if let Err(e) = write_private(out, &bytes) {
                            return finish(sys(e));
                        }
                        return finish(json!({"ok":true,"path":out,"width":r["width"],"height":r["height"],
                            "mark":r["mark"],"source":r["source"],"status":r["status"]}));
                    }
                    Err(e) => return finish(sys(e)),
                }
            }
            finish(r)
        }
        "control" => finish(result(worker::send(&json!({"tool":"$control","action":a.get(1).map(String::as_str).unwrap_or(""),
            "session":a.get(2).map(String::as_str).unwrap_or("")})))),
        "windows" => finish(result(worker::send(&json!({"tool":"$windows","args":{}})))),
        "permissions" => finish(platform::permissions(a.iter().any(|x| x == "--request"))),
        "watch-escape" => finish(match escape::wait() {
            Ok(()) => json!({"ok":true,"key":"escape"}),
            Err(e) => e,
        }),
        _ => finish(err("unknown_command")),
    }
}

fn stop_worker(force: bool) -> R {
    let path = ipc::worker_path();
    if !ipc::alive(&path) {
        return Ok(json!({"ok":true,"running":false}));
    }
    ipc::request(&path, &json!({"tool":"$shutdown","force":force}), std::time::Duration::from_secs(10))
}

fn finish(v: serde_json::Value) {
    let failed = v["ok"] == false;
    emit(&v);
    if failed {
        std::process::exit(1)
    }
}

/// Write a file without following a planted link: a fresh file only this
/// user can read, renamed over the target (rename replaces a link itself).
fn write_private(out: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let tmp = format!("{out}.{}.tmp", std::process::id());
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&tmp)?;
    f.write_all(bytes)?;
    drop(f);
    std::fs::rename(&tmp, out).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
