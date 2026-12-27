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
mod script;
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
        "minimized" => "The window is minimized. Move it with placement=work, or call use_window with placement=here and raise=true if the user agrees.",
        "target_hung" => "The application is not responding. Wait for it to recover, then observe again.",
        "target_unavailable" => "The window is disabled, hidden or busy. Check windows for a dialog that blocks it.",
        "click_again" => "The control you clicked has moved, reloaded or closed. Observe the window and click the field again before typing.",
        "surface_unsupported" => "This app draws its own surface and ignores background input here. Use inspect and its field actions. For pointer input, move the window with placement=work.",
        "paste_not_read" => "The application did not read the clipboard, so nothing was pasted. The user's clipboard was put back. Check that a text field is active, or use type.",
        "console_keys" => "This console takes typed text and single keys in the background. Use type instead of paste. Shortcuts such as Ctrl+C need via=foreground.",
        "too_many_lines" => "Use paste for text of more than 20 lines in a web page. Nothing was typed.",
        "clipboard_busy" => "Another program is holding the clipboard. Nothing was pasted.",
        "stopped_by_user" => "The user stopped LiteCUA. End the desktop work and tell them what was left unfinished. Call start again only if they ask you to continue.",
        "not_started" => "No session is running. Call start, then bind a window.",
        "session_ended" => "The session has ended. Call start only if the task still needs the desktop.",
        "worker_draining" => "The previous session is returning its windows. Try again in a moment.",
        "paused" => "The user or the client paused control. Wait for it to resume.",
        "display_busy" => "Other windows are already on the work screen. Ask the user to move them, then start again.",
        "virtual_unavailable" => "The work screen is not open. Call start with mode=work or use_window with placement=work.",
        "invalid_argument" => "An argument is missing, unknown or has the wrong type. Check the tool schema.",
        "invalid_action" => "This action does not exist. Check the action list in the tool schema.",
        "invalid_repeat" => "repeat belongs to a key action and accepts 1 to 500.",
        "invalid_actions" => "actions needs 1 to 64 steps, and each step needs an action.",
        "invalid_step" => "A step must name an action and must not repeat window, display, revision, after or output.",
        "invalid_method" => "via accepts auto, uia, message, pen or foreground.",
        "invalid_key" => "Use one key such as Enter, F5, A or /, optionally with Ctrl, Alt, Shift or Win before it, for example Ctrl+Shift+T.",
        "invalid_value" => "The value is missing, empty or not accepted by this control.",
        "invalid_entries" => "entries needs 1 to 8 different edit fields, each with text.",
        "invalid_condition" => "This after condition does not exist. Check the tool schema.",
        "label_required" => "Element conditions need label, the exact accessible name to wait for.",
        "invalid_steps" => "steps must be a whole number from -50 to 50 and not zero.",
        "invalid_delay" => "delay_ms must be between 0 and 5000.",
        "invalid_output" => "output must be a new absolute path that ends in .png, or in .jpg for a smaller image with some loss. quality below 100 needs .jpg.",
        "invalid_json" => "The request is not valid JSON in UTF-8.",
        "unknown_command" => "This command does not exist. Run LiteCUA help.",
        "unknown_tool" => "This tool does not exist.",
        "unknown_field" => "No such field, or it does not support this action. Click the field first, or inspect again and use an action it lists.",
        "occupied_field" => "The field already has text, and nothing was changed. To replace it, click it, press Ctrl+A, then type. To insert at the caret, type with via=message.",
        "protected_field" => "This is a password field. LiteCUA does not read or fill it.",
        "cell_unavailable" => "The grid has no such cell, or it is scrolled out of view. Bring it into view and read it again.",
        "fill_interrupted" => "A field did not show its text in time. Inspect the form before continuing. Do not repeat fields that are already filled.",
        "unverified" => "The control did not confirm the change, so the remaining steps were not sent. Inspect it before continuing.",
        "foreground_required" => "This shortcut works only with via=foreground on the focused in-place window.",
        "not_foreground" => "The window is not in front. via=foreground works only on the window the user is in.",
        "input_rejected" => "Windows or the application refused this input. The app may run as administrator or accept only foreground input.",
        "message_rejected" => "The window closed or refused the input.",
        "view_changed" => "What is under this point differs from the image, for example because the page scrolled. Nothing was sent. Use the new image.",
        "outside_window" => "The point is outside the image. Use pixel coordinates of the last capture.",
        "outside_display" => "The point is outside the work screen image.",
        "script_timeout" => "The script reached its time limit. Inputs already sent are not undone.",
        "script_limit" => "A script can send at most 200 inputs.",
        "label_not_found" => "No control with exactly this name that accepts the action appeared in time. Nothing was sent for this step. Inspect with name_contains to see the names in use.",
        "label_ambiguous" => "Several controls have this name, so nothing was sent for this step. Add role, or inspect and use a field.",
        "label_disabled" => "The control is there but stayed disabled. Nothing was sent for this step. Check what it still needs.",
        "label_still_present" => "The control was still shown when the time ran out. Raise wait_ms or look at the window.",
        "label_uncertain" => "The window has too many controls to be sure about this name. Nothing was sent for this step. Capture it and use coordinates or a field.",
        "display_changed" => "The screens changed. Capture again, or start again if the work screen is gone.",
        "display_not_ready" => "The work screen did not open in time. Try start once more, or use mode=window.",
        "display_missing" => "This screen no longer exists. Check status for the current screens.",
        "driver_missing" => "The work-screen driver is not installed. Use mode=window, or ask the user to install it in LiteCUA settings.",
        "remote_session" => "The work screen is unavailable in a remote desktop session. Use mode=window.",
        "topology_busy" => "Windows is still changing the screen layout. Try again in a moment.",
        "file_unavailable" => "A file to paste does not exist. Use existing absolute paths.",
        "image_unavailable" | "image_unreadable" => "The image to paste is missing, too large or not a readable image. Use the absolute path of an existing file.",
        "clipboard_rejected" => "Windows refused the clipboard content. Nothing was pasted.",
        "invalid_frame" => "The window has no visible content area. Check that it is open and not minimized.",
        "invalid_operation" => "operation accepts status, wait, pause, resume or cancel. A cancelled task cannot be paused or resumed.",
        "move_failed" => "The window could not be moved. It may run as administrator. Use placement=here or ask the user.",
        "pen_unavailable" => "The pen is not available here. Leave via unset, or use an inspected field.",
        "contact_lost" | "contact_release_unconfirmed" => "The gesture was interrupted. Look at the window before sending more input.",
        "pointer_changed" => "The user moved the mouse, so the gesture stopped. Look at the window before continuing.",
        "activation_guard_failed" => "The application could not be kept in the background. Nothing was sent. Observe again.",
        "probe_failed" | "uia_unavailable" => "The window did not list its controls. Capture it and use coordinates.",
        "task_cancelled" => "The task was cancelled. Steps already sent are not undone.",
        "too_large" => "The request or answer is over the size limit. Split it, or set max_side for images.",
        "duplicate_argument" => "An option was given twice.",
        "unsupported_action" => "This control does not offer the action. Inspect it and use one it lists.",
        "windows_changed" => "A window of this app opened or closed. Observe again before continuing.",
        "capture_timeout" => "The window did not draw itself in time. It may be busy. Try again shortly.",
        "capture_failed" => "The window could not be captured. Observe it again.",
        "uia_timeout" => "The application did not answer the accessibility request in time. Check the result before retrying.",
        "edit_timeout" => "The text field did not answer in time. Check its content before retrying.",
        "capture_still_held" => "The application still holds the mouse after the gesture. Observe before sending more input.",
        "no_active_task" => "No sequence is running.",
        "transport_lost" => "The control engine stopped while handling this. Check the window before retrying.",
        "session_busy" => "Another session owns the desktop.",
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
/// Remove the image from a result, with the key that names its format.
fn take_image(o: &mut serde_json::Map<String, V>) -> Option<(&'static str, V)> {
    ["png", "jpeg"].into_iter().find_map(|k| Some((k, o.remove(k)?)))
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
            "max-side" => "max_side",
            "verify-view" => "verify_view",
            "name-contains" => "name_contains",
            "skip-unchanged" => "skip_unchanged",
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
const COMMANDS: &[&str] = &[
    "status", "displays", "peek", "windows", "start", "stop", "pause", "takeback", "resume",
    "return-all", "move", "attach", "release", "inspect", "capture", "observe", "read",
    "sequence", "task", "diagnose",
];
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
        "--script" => return script::child(),
        "mcp" => return mcp::run(),
        #[cfg(feature = "hermes")]
        "--gateway" | "--lite-watch" => return gateway::run(&a),
        "version" | "--version" => return println!("LiteCUA {}", env!("CARGO_PKG_VERSION")),
        "licenses" => return emit(result(setup::licenses())),
        "pad-info" => return emit(pad::info()),
        "skill" => return print!("{}", include_str!("../../skills/litecua/SKILL.md")),
        "help" | "--help" | "-h" => return emit(mcp::help()),
        "clients" | "doctor" | "install" | "update" | "uninstall"
            if a[1..].iter().any(|v| v == "--help" || v == "-h") =>
        {
            return println!(
                "LiteCUA clients\nLiteCUA doctor\nLiteCUA install|update|uninstall CLIENT|detected|all [--dry-run] [--home FOLDER]"
            );
        }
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
    } else if cmd == "scripts" {
        result(script::switch(&a[1..]))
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
            let command = text(&q, "command");
            if !engine::INPUTS.contains(&command) && !COMMANDS.contains(&command) {
                return Err(err("unknown_command"));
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
