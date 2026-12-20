#![allow(unsafe_op_in_unsafe_fn)]
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value as V, json};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, BufRead, Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{SystemInformation::*, Threading::*},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
mod backend;
mod binding;
mod chrome;
mod clipboard;
mod contact;
mod desktop;
mod display;
mod driver;
mod engine;
mod focus;
mod frame_cache;
#[cfg(feature = "hermes")]
mod gateway;
mod gesture_panel;
mod glass;
mod glow;
mod glyph;
mod hud;
mod input;
mod ipc;
mod mcp;
mod motion;
mod observation;
mod pad;
mod panel;
mod probe;
mod routing;
mod setup;
mod tasks;
use desktop::*;
use engine::Session;
type R<T = V> = Result<T, V>;
fn fail<T>(code: &str, why: &str) -> R<T> {
    Err(json!({"ok":false,"code":code,"error":why,"message":why}))
}
fn err(code: &str) -> V {
    let hint = match code {
        "focus_elsewhere" => {
            "The target thread reports focus in a different window or control. Inspect the active popup and its owner before sending keys."
        }
        "capture_changed" => {
            "Mouse capture belongs to another control. Observe the work display and check menus before acting."
        }
        "occluded" => {
            "Another window or control covers this point. Observe the composed display to identify it."
        }
        "not_attached" => "Inspect the current windows and bind the intended target before input.",
        "invalid_target" => {
            "List the current windows again. Use the PID and window ID from the same current entry."
        }
        "invalid_path" => {
            "Use SVG paths starting with M and at least one movement, up to 8192 sampled points. Each M begins a separate drag."
        }
        "workspace_busy" => {
            "Another session owns the desktop. Wait for it to finish, then start and observe again, or end your task."
        }
        "task_active" => {
            "A sequence is running. Use task with its task_id to inspect, pause or cancel it. No new action was sent."
        }
        "unknown_task" => {
            "Check status for the current task ID. This request did not modify the task."
        }
        "worker_busy" => {
            "The control engine is still busy. This request was not dispatched. Check status after the current operation finishes."
        }
        "work_screen_only" => {
            "The desktop allows only the work display. Bind the window with placement=work and use targeted input."
        }
        "main_screen_only" => "The desktop allows only in-place control. Use placement=here.",
        "stale_observation" => {
            "Get a new revision for this target and check the current window geometry."
        }
        "target_changed" => {
            "The window or control changed. Verify the result before retrying any attempted input."
        }
        _ => code,
    };
    json!({"ok":false,"code":code,"error":code,"message":hint})
}
fn sys(e: impl std::fmt::Display) -> V {
    json!({"ok":false,"code":"system_error","error":e.to_string()})
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn string(b: &[u16]) -> String {
    String::from_utf16_lossy(b.split(|&c| c == 0).next().unwrap_or_default())
}
fn id() -> String {
    unsafe {
        format!(
            "{:032x}",
            windows::Win32::System::Com::CoCreateGuid()
                .unwrap()
                .to_u128()
        )
    }
}
fn sleep(ms: u64) {
    thread::sleep(Duration::from_millis(ms))
}
fn sub() -> Command {
    let mut c = Command::new(env::current_exe().unwrap());
    c.creation_flags(CREATE_NO_WINDOW);
    c
}
fn emit(v: V) {
    let _ = writeln!(io::stdout().lock(), "{v}");
}
fn result(r: R) -> V {
    r.unwrap_or_else(|v| v)
}
fn text<'a>(q: &'a V, k: &str) -> &'a str {
    q[k].as_str().unwrap_or("")
}
fn num(q: &V, k: &str) -> i64 {
    q[k].as_i64()
        .or_else(|| text(q, k).parse().ok())
        .unwrap_or(0)
}
fn flag(q: &V, k: &str) -> bool {
    q[k] == true || q[k] == "true"
}
fn parse(s: &str) -> R {
    serde_json::from_str(s.trim_start_matches('\u{feff}')).map_err(|_| err("invalid_json"))
}
fn request(a: &[String]) -> R {
    if a[0] == "request" {
        let data = match &a[1..] {
            [] => io::read_to_string(io::stdin().take(131073)).map_err(sys)?,
            [f] => fs::read_to_string(f).map_err(sys)?,
            [k, f] if k == "--file" => fs::read_to_string(f).map_err(sys)?,
            _ => return Err(err("invalid_argument")),
        };
        if data.len() > 131072 {
            return Err(err("too_large"));
        }
        let q = parse(&data)?;
        if !q.is_object() {
            return Err(err("invalid_argument"));
        }
        return Ok(q);
    }
    let mut q = json!({"command":a[0]});
    let mut it = a[1..].iter().peekable();
    while let Some(k) = it.next() {
        let k = k
            .strip_prefix("--")
            .ok_or_else(|| err("invalid_argument"))?;
        let k = match k {
            "timeout-ms" => "timeout_ms",
            "task-id" => "task_id",
            "wait-ms" => "wait_ms",
            _ => k,
        };
        if q.get(k).is_some() {
            return Err(err("duplicate_argument"));
        }
        let v = match it.peek() {
            Some(v) if !v.starts_with("--") => it.next().unwrap().as_str(),
            _ => "true",
        };
        q[k] = match k {
            "entries" | "actions" => parse(v)?,
            _ => json!(v),
        };
    }
    Ok(q)
}
fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let a: Vec<_> = env::args().skip(1).collect();
    let cmd = a.first().map(String::as_str).unwrap_or("setup");
    match cmd {
        "setup" | "--setup" => return panel::open(&a),
        "--close-idle-display" => return emit(result(display::idle())),
        "--worker" => return ipc::worker(),
        "--probe" => return probe::child(),
        "mcp" => return mcp::run(),
        #[cfg(feature = "hermes")]
        "--gateway" | "--lite-watch" => return gateway::run(&a),
        "version" | "--version" => return println!("LiteCUA {}", env!("CARGO_PKG_VERSION")),
        "licenses" => return emit(result(setup::licenses())),
        "pad-info" => return emit(pad::info()),
        "skill" => return print!("{}", include_str!("../../skills/litecua/SKILL.md")),
        "help" | "--help" | "-h" => return emit(mcp::help()),
        "request" if a.get(1).is_some_and(|v| v == "--help" || v == "-h") => {
            return emit(mcp::help());
        }
        _ => {}
    }
    let reply = if matches!(
        cmd,
        "clients" | "doctor" | "install" | "update" | "uninstall"
    ) {
        result(setup::run(&a))
    } else if cmd.starts_with("driver-") || cmd == "--manage-display" {
        result(driver::run(
            cmd.strip_prefix("driver-")
                .unwrap_or_else(|| a.get(1).map(String::as_str).unwrap_or("")),
            cmd == "--manage-display",
        ))
    } else {
        result(request(&a).and_then(|mut q| {
            if q["command"] == "act" {
                let action = text(&q, "action");
                if !engine::INPUTS.contains(&action) {
                    return Err(err("invalid_action"));
                }
                q["command"] = json!(action);
            } else if q["command"] == "act_sequence" {
                q["command"] = json!("sequence");
            }
            if !q.is_object() || text(&q, "command").starts_with('_') || q["command"] == "replace" {
                return Err(err("unknown_command"));
            }
            if cfg!(feature = "hermes") && env::var("LITE_CONTROL_MODE").as_deref() == Ok("work") {
                // Apply the desktop policy before IPC, including JSON requests
                // and workers already started by a compatibility call.
                if q["command"] == "start" {
                    q["virtual"] = json!(true);
                }
                if q["command"] == "attach"
                    || q["command"] == "move" && q["display"] != "virtual"
                    || q["via"] == "foreground"
                {
                    return Err(err("work_screen_only"));
                }
            }
            if cfg!(feature = "hermes")
                && let Ok(session) = env::var("LITE_CONTROL_SESSION")
            {
                q["session"] = json!(session);
                if text(&q, "command") == "resume"
                    && env::var("LITE_CONTROL_OPERATOR").as_deref() != Ok("1")
                {
                    return Err(err("user_takeover"));
                }
            }
            ipc::send(q)
        }))
    };
    let failed = reply["ok"] == false;
    emit(reply);
    if failed {
        std::process::exit(1)
    }
}
