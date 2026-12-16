//! JSON helpers and the error envelope shared with the Windows engine.
use serde_json::{Value as V, json};

pub type R<T = V> = Result<T, V>;

pub fn err(code: &str) -> V {
    let hint = match code {
        "work_screen_only" => {
            "This connection allows only the work screen. Open the app on the work screen and use background input."
        }
        "main_screen_only" => "This connection allows only in-place control.",
        "stale_observation" => "Get a new get_window_state for this window and use its coordinates.",
        "target_changed" => "List the windows again and use the pid and window_id from one current row.",
        "outside_window" => "Use x and y inside the last screenshot of this window.",
        "stale_element" => "Element tokens belong to the latest get_window_state. Capture again.",
        "session_required" => "Start a session first.",
        "session_ended" => "The session ended. Start a new one.",
        "user_stopped" => "The user stopped computer control. Wait for the user before continuing.",
        "user_paused" => "The user paused computer control. Wait for the user to resume.",
        "work_display_unavailable" => "The work screen could not be opened. Check status for the reason.",
        "not_on_work_screen" => {
            "This window is on the main screen. On Linux the work screen is a separate display: launch the app from the terminal (it inherits DISPLAY) or with `lite-control launch`, then list windows again."
        }
        "wayland_main_unsupported" => {
            "This Wayland session does not accept input from other programs. Use the work screen, which runs its own display."
        }
        "accessibility_denied" => {
            "Grant Accessibility to Hermes Desktop Lite (or the terminal running lite-control) in System Settings > Privacy & Security > Accessibility."
        }
        "screen_recording_denied" => {
            "Grant Screen Recording to Hermes Desktop Lite in System Settings > Privacy & Security > Screen & System Audio Recording."
        }
        "not_running" => "cua-driver daemon is not running.",
        _ => code,
    };
    json!({"ok":false,"code":code,"error":code,"message":hint})
}

pub fn fail(code: &str, message: impl Into<String>) -> V {
    json!({"ok":false,"code":code,"error":code,"message":message.into()})
}

pub fn sys(e: impl std::fmt::Display) -> V {
    json!({"ok":false,"code":"system_error","error":"system_error","message":e.to_string()})
}

pub fn text<'a>(q: &'a V, k: &str) -> &'a str {
    q[k].as_str().unwrap_or("")
}

pub fn num(q: &V, k: &str) -> i64 {
    q[k].as_i64()
        .or_else(|| q[k].as_f64().map(|f| f.round() as i64))
        .or_else(|| text(q, k).parse().ok())
        .unwrap_or(0)
}

pub fn has(q: &V, k: &str) -> bool {
    q.get(k).is_some_and(|v| !v.is_null())
}

pub fn result(r: R) -> V {
    r.unwrap_or_else(|v| v)
}

pub fn emit(v: &V) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout().lock(), "{v}");
}

pub fn sleep_ms(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms))
}

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut buf);
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    #[allow(dead_code)]
    pub fn valid(&self) -> bool {
        self.w > 0 && self.h > 0
    }
    pub fn json(&self) -> V {
        json!({"x":self.x,"y":self.y,"width":self.w,"height":self.h})
    }
    #[allow(dead_code)]
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// Whether the Hermes Lite process that started this engine is still running.
pub fn owner_alive() -> bool {
    match std::env::var("HERMES_LITE_OWNER").ok().and_then(|s| s.parse::<i32>().ok()) {
        Some(pid) if pid > 0 => {
            let r = unsafe { libc::kill(pid, 0) };
            r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
        }
        _ => true,
    }
}
