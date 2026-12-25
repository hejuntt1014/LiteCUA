use super::*;
use std::os::windows::{
    fs::OpenOptionsExt,
    io::{AsRawHandle, FromRawHandle},
};
use windows_sys::Win32::{
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{Pipes::*, RemoteDesktop::ProcessIdToSessionId},
};

pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
pub fn event(name: &str) -> Handle {
    unsafe { Handle(OpenEventW(0x100002, 0, wide(name).as_ptr())) }
}
impl Handle {
    pub fn set(&self) {
        unsafe {
            if !self.0.is_null() {
                SetEvent(self.0);
            }
        }
    }
    pub fn reset(&self) {
        unsafe {
            if !self.0.is_null() {
                ResetEvent(self.0);
            }
        }
    }
    pub fn done(&self) -> bool {
        unsafe { !self.0.is_null() && WaitForSingleObject(self.0, 0) == 0 }
    }
}
fn identity(p: u32) -> Option<String> {
    unsafe {
        let mut session = 0;
        if ProcessIdToSessionId(p, &mut session) == 0 {
            return None;
        }
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, p));
        let mut token = null_mut();
        if OpenProcessToken(h.0, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = Handle(token);
        let mut data = [0usize; 128];
        let mut len = 0;
        if GetTokenInformation(
            token.0,
            TokenUser,
            data.as_mut_ptr().cast(),
            size_of_val(&data) as _,
            &mut len,
        ) == 0
        {
            return None;
        }
        let sid = (*(data.as_ptr() as *const TOKEN_USER)).User.Sid;
        let mut s = null_mut();
        if ConvertSidToStringSidW(sid, &mut s) == 0 {
            return None;
        }
        let mut len = 0;
        while *s.add(len) != 0 {
            len += 1
        }
        let name = string(std::slice::from_raw_parts(s, len));
        LocalFree(s.cast());
        Some(format!("HermesLiteControl-v2-{session}-{name}"))
    }
}
fn desktop() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| identity(std::process::id()).expect("local user"))
}
fn lock() -> Vec<u16> {
    wide(&format!(r"Local\{}", desktop()))
}
fn path() -> String {
    let suffix = if cfg!(litedisplay) {
        "-litedisplay"
    } else {
        ""
    };
    format!(r"\\.\pipe\LiteNative-{}{suffix}", desktop())
}
pub fn busy() -> bool {
    unsafe {
        let h = Handle(OpenMutexW(0x100000, 0, lock().as_ptr()));
        !h.0.is_null()
    }
}
pub fn pause_name(label: &str) -> String {
    format!(r"Local\LiteNative-{}-{label}", desktop())
}
pub fn interrupt(label: &str) {
    event(&pause_name(label)).set()
}
// Tells the agent's client that the user ended the session, after the worker is gone.
static SESSION: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
fn stop_name(label: &str) -> String {
    format!("{}-stopped", pause_name(label))
}
pub fn stop_notice(label: &str) -> Handle {
    unsafe { Handle(CreateEventW(null(), 1, 0, wide(&stop_name(label)).as_ptr())) }
}
pub fn note_stop() {
    let label = SESSION.lock().unwrap().clone();
    if !label.is_empty() {
        event(&stop_name(&label)).set()
    }
}
pub fn label(q: &V) -> &str {
    q["session"].as_str().unwrap_or("local")
}
// The long-lived worker must not inherit PowerShell's stdout write end.
fn spawn_worker() -> R<()> {
    unsafe {
        let exe = env::current_exe().map_err(sys)?;
        let path = exe.to_str().ok_or_else(|| err("invalid_path"))?;
        let mut line = wide(&format!("\"{path}\" --worker"));
        let mut si = STARTUPINFOW::default();
        si.cb = size_of_val(&si) as _;
        let mut pi = PROCESS_INFORMATION::default();
        if CreateProcessW(
            wide(path).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NO_WINDOW,
            null(),
            null(),
            &si,
            &mut pi,
        ) == 0
        {
            return Err(sys(io::Error::last_os_error()));
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Ok(())
    }
}
pub fn send(q: V) -> R {
    // A turn can arrive while the previous worker is returning its windows.
    // Retry only an explicit refusal before dispatch, never a lost response.
    let can_retry = matches!(text(&q, "command"), "start" | "_gateway");
    let mut response = send_once(&q)?;
    if can_retry && response["code"] == "worker_draining" {
        sleep(30);
        response = send_once(&q)?;
    }
    // Report the current caller's policy separately from the active route.
    // An idle work-only session has no display yet.
    #[cfg(feature = "hermes")]
    if response["ok"] == true && matches!(text(&q, "command"), "status" | "start" | "displays") {
        response["control_mode"] = json!(match env::var("LITE_CONTROL_MODE").as_deref() {
            Ok("work") => "work",
            Ok("smart") => "smart",
            Ok("main") => "main",
            _ => "unscoped",
        });
    }
    Ok(response)
}
fn aux_path(image: bool) -> String {
    format!("{}-{}", path(), if image { "image" } else { "control" })
}
fn open(name: &str) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
        .open(name)
}
fn auxiliary(q: &V) -> R {
    let image = q["command"] == "capture" || q["command"] == "task" && flag(q, "image");
    let start = Instant::now();
    loop {
        if let Ok(pipe) = open(&aux_path(image)) {
            return exchange(pipe, q);
        }
        if !busy() {
            return Err(err("not_started"));
        }
        if start.elapsed() > Duration::from_millis(if image { 9000 } else { 1500 }) {
            return Err(err("worker_busy"));
        }
        sleep(10)
    }
}
fn task(q: &V) -> R {
    if text(q, "operation") != "wait" {
        if flag(q, "image") && matches!(text(q, "operation"), "pause" | "resume" | "cancel") {
            let mut control = q.clone();
            control["image"] = json!(false);
            let ack = auxiliary(&control)?;
            if ack["ok"] != true {
                return Ok(ack);
            }
            let mut image = q.clone();
            image["operation"] = json!("status");
            return auxiliary(&image).or(Ok(ack));
        }
        return auxiliary(q);
    }
    // Await at the client so another caller can still cancel during a wait.
    let mut poll = q.clone();
    poll["image"] = json!(false);
    let start = Instant::now();
    let budget = Duration::from_millis(if q.get("wait_ms").is_some() {
        num(q, "wait_ms").clamp(0, 15000) as u64
    } else {
        5000
    });
    loop {
        let v = auxiliary(&poll)?;
        if v["ok"] != true {
            return Ok(v);
        }
        if v.get("result").is_some() || start.elapsed() >= budget {
            return if flag(q, "image") {
                auxiliary(q)
            } else {
                Ok(v)
            };
        }
        sleep(120);
    }
}
fn send_once(q: &V) -> R {
    if q["command"] == "task" {
        return task(q);
    }
    let cmd = text(&q, "command");
    if cmd == "diagnose" {
        return Ok(json!({"ok":true,"diagnostic":display::diagnose()}));
    }
    if matches!(cmd, "stop" | "pause" | "takeback") {
        interrupt(label(&q))
    }
    let start = Instant::now();
    let mut launched = false;
    let conn = loop {
        if let Ok(f) = open(&path()) {
            break f;
        }
        if !busy() && !launched {
            if matches!(cmd, "status" | "windows" | "displays" | "peek") {
                return Session::default().dispatch(&q);
            }
            // The worker may have died with windows on the work screen.
            if cmd == "stop" {
                let count = recover();
                display::sweep();
                return Ok(json!({"ok":true,"stopped":true,"recovered_windows":count}));
            }
            if !matches!(cmd, "start" | "_gateway") {
                return Err(err("not_started"));
            }
            spawn_worker()?;
            launched = true;
        }
        if matches!(
            cmd,
            "status" | "windows" | "displays" | "peek" | "capture" | "observe"
        ) {
            let mut probe = q.clone();
            if !matches!(cmd, "status" | "windows" | "displays" | "peek") {
                probe = json!({"command":"peek","session":label(q)});
            }
            if let Ok(v) = auxiliary(&probe)
                && v["code"] != "no_active_task"
            {
                if v["ok"] != true || q["command"] == probe["command"] {
                    return Ok(v);
                }
                if q.get("after").is_some() || flag(q, "crop") {
                    return Err(err("task_active"));
                }
                let mut shot = q.clone();
                shot["command"] = json!(if cmd == "observe"
                    && !flag(q, "image")
                    && q.get("output").is_none()
                {
                    "observe"
                } else {
                    "capture"
                });
                let snap = auxiliary(&shot)?;
                if snap["code"] != "no_active_task" {
                    let mut snap = snap;
                    if let Some(name) = q["output"].as_str()
                        && let Some(png) = snap["png"].as_str()
                    {
                        let f = std::path::Path::new(name);
                        if !f.is_absolute()
                            || !f.extension().is_some_and(|x| x.eq_ignore_ascii_case("png"))
                        {
                            return Err(err("invalid_output"));
                        }
                        let bytes = B64.decode(png).map_err(sys)?;
                        fs::OpenOptions::new()
                            .create_new(true)
                            .write(true)
                            .open(f)
                            .map_err(|_| err("invalid_output"))?
                            .write_all(&bytes)
                            .map_err(sys)?;
                        snap.as_object_mut().unwrap().remove("png");
                        snap["path"] = json!(name);
                    }
                    return Ok(snap);
                }
            }
        } else if !matches!(cmd, "stop" | "pause" | "takeback" | "resume")
            && !launched
            && let Ok(v) = auxiliary(&json!({"command":"peek","session":label(q)}))
            && v["code"] != "no_active_task"
        {
            return if v["ok"] == true {
                Err(err("task_active"))
            } else {
                Ok(v)
            };
        }
        if cmd == "peek" {
            return Ok(json!({"ok":true,"code":"waiting"}));
        }
        if start.elapsed() > QUEUE {
            return Err(err("worker_busy"));
        }
        sleep(15)
    };
    exchange(conn, &q)
}
// Callers give up after about 20 seconds. Leave room for the action itself, so
// queued input never lands after its caller has reported a failure.
const QUEUE: Duration = Duration::from_secs(10);
#[cfg(feature = "hermes")]
pub fn remote(path: &str, q: &V) -> R {
    let start = Instant::now();
    let mut seen = start;
    let mut occupied = false;
    loop {
        let failure = match fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
            .open(path)
        {
            Ok(f) => return exchange(f, q),
            Err(e) => e,
        };
        // The engine serves one request at a time. A busy pipe means it is
        // still on an earlier one, not that it has gone.
        if failure.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) {
            occupied = true;
            seen = Instant::now();
        }
        let status = text(q, "tool") == "$status";
        if seen.elapsed().as_millis() > if status { 220 } else { 1800 } {
            return Err(err("not_running"));
        }
        if occupied && start.elapsed() > if status { Duration::from_millis(220) } else { QUEUE } {
            return Err(err("worker_busy"));
        }
        sleep(12)
    }
}
fn exchange(mut conn: fs::File, q: &V) -> R {
    let mut server = 0;
    if unsafe { GetNamedPipeServerProcessId(conn.as_raw_handle(), &mut server) } == 0
        || identity(server).as_deref() != Some(desktop())
    {
        return Err(err("invalid_server"));
    }
    writeln!(conn, "{q}").map_err(sys)?;
    let mut raw = String::new();
    io::BufReader::new(conn)
        .take(64000000)
        .read_line(&mut raw)
        .map_err(sys)?;
    serde_json::from_str(&raw).map_err(|_| err("transport_lost"))
}
pub struct Lifetime {
    pub pause: Handle,
    pub end: Handle,
    pub closed: Handle,
    owner: Handle,
    pub peer: HANDLE,
}
impl Default for Lifetime {
    fn default() -> Self {
        Self {
            pause: Handle(null_mut()),
            end: Handle(null_mut()),
            closed: Handle(null_mut()),
            owner: Handle(null_mut()),
            peer: null_mut(),
        }
    }
}
impl Lifetime {
    pub fn start(&mut self, label: &str, p: u32) -> R<()> {
        unsafe {
            if p != 0 {
                if identity(p).as_deref() != Some(desktop()) {
                    return Err(err("invalid_owner"));
                }
                self.owner = Handle(OpenProcess(0x100000, 0, p));
                if self.owner.0.is_null() {
                    return Err(err("invalid_owner"));
                }
            }
            *SESSION.lock().unwrap() = label.into();
            self.pause = Handle(CreateEventW(
                null(),
                1,
                0,
                wide(&pause_name(label)).as_ptr(),
            ));
            self.end = event(&format!(r"Local\HermesLite-End-{label}"));
            self.closed = event(&format!(r"Local\HermesLite-Closed-{label}"));
            if env::var("LITE_CONTROL_SCOPED").as_deref() == Ok("1") && self.end.0.is_null() {
                return Err(err("session_ended"));
            }
            Ok(())
        }
    }
    /// No process or host session is tied to this screen, so it cannot tell when its opener has gone.
    pub fn unowned(&self) -> bool {
        self.owner.0.is_null() && self.end.0.is_null()
    }
    pub fn expired(&self) -> bool {
        self.end.done() || self.owner.done() || hud::stopped()
    }
    pub fn guard(&self) -> R<()> {
        if hud::stopped() {
            return Err(err("stopped_by_user"));
        }
        if self.expired() {
            return Err(err("session_ended"));
        }
        if tasks::cancelled() {
            return Err(err("task_cancelled"));
        }
        if self.pause.done() {
            return Err(err("paused"));
        }
        if !self.peer.is_null()
            && unsafe {
                PeekNamedPipe(self.peer, null_mut(), 0, null_mut(), null_mut(), null_mut())
            } == 0
        {
            return Err(err("transport_lost"));
        }
        Ok(())
    }
}
pub fn worker() {
    unsafe {
        let mutex = Handle(CreateMutexW(null(), 0, lock().as_ptr()));
        if mutex.0.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        for image in [false, true] {
            thread::spawn(move || {
                serve_inner(&aux_path(image), true, |incoming, _| {
                    Some(match incoming {
                        Some((q, _)) => result(tasks::side(&q, image)),
                        None => V::Null,
                    })
                });
            });
        }
        let mut s = Session::default();
        serve_inner(&path(), false, |incoming, elapsed| {
            // The previous turn can end after ConnectNamedPipe but before
            // dispatch. Give a new client the same explicit refusal as dispatch.
            if let Some((q, _)) = &incoming
                && !s.session.is_empty()
                && label(q) != s.session
                && s.life.expired()
            {
                return Some(err("worker_draining"));
            }
            if s.stop
                || s.life.expired()
                || s.session.is_empty() && elapsed > 8
                || s.targets.is_empty() && s.life.owner.0.is_null() && elapsed > 900
            {
                return None;
            }
            s.drain_pending();
            s.poll_popup();
            s.tidy();
            clipboard::settle_late(false);
            if let Some((q, h)) = incoming {
                s.life.peer = h;
                let v = result(s.dispatch(&q));
                s.life.peer = null_mut();
                Some(v)
            } else {
                Some(V::Null)
            }
        });
        drop(s);
        drop(mutex);
        focus::see_off();
        pad::wait_for_release();
    }
}
#[cfg(feature = "hermes")]
pub fn serve(path: &str, dispatch: impl FnMut(Option<(V, HANDLE)>, u64) -> Option<V>) {
    serve_inner(path, false, dispatch)
}
fn serve_inner(
    path: &str,
    side: bool,
    mut dispatch: impl FnMut(Option<(V, HANDLE)>, u64) -> Option<V>,
) {
    unsafe {
        let mut last = Instant::now();
        while dispatch(None, last.elapsed().as_secs()).is_some() {
            let h = CreateNamedPipeW(
                wide(path).as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                (if side { PIPE_WAIT } else { PIPE_NOWAIT }) | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                131073,
                200,
                null(),
            );
            if h == INVALID_HANDLE_VALUE {
                break;
            }
            let mut pipe = fs::File::from_raw_handle(h);
            loop {
                if ConnectNamedPipe(h, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED {
                    break;
                }
                if dispatch(None, last.elapsed().as_secs()).is_none() {
                    return;
                }
                sleep(12)
            }
            if side {
                SetNamedPipeHandleState(h, &PIPE_NOWAIT, null(), null());
            }
            let mut p = 0;
            if GetNamedPipeClientProcessId(h, &mut p) == 0
                || identity(p).as_deref() != Some(desktop())
            {
                continue;
            }
            let mut bytes = vec![];
            let mut b = [0; 8192];
            let wait = Instant::now();
            while bytes.len() < 131073 && wait.elapsed().as_secs() < 4 {
                match pipe.read(&mut b) {
                    Ok(0) => sleep(2),
                    Ok(n) => {
                        bytes.extend(&b[..n]);
                        if bytes.contains(&10) {
                            break;
                        }
                    }
                    Err(e) if e.raw_os_error() == Some(232) => sleep(2),
                    _ => break,
                }
            }
            SetNamedPipeHandleState(h, &PIPE_WAIT, null(), null());
            let v = if bytes.len() > 131073 {
                err("too_large")
            } else {
                match serde_json::from_slice(&bytes) {
                    Ok(q) => dispatch(Some((q, h)), 0).unwrap_or_else(|| err("session_ended")),
                    Err(e) => sys(e),
                }
            };
            let delivered = writeln!(pipe, "{v}").is_ok() && FlushFileBuffers(h) != 0;
            if !delivered && !side && v["background"] == true && v["state"] == "running" {
                tasks::abandon(text(&v, "task_id"));
            }
            DisconnectNamedPipe(h);
            last = Instant::now();
        }
    }
}
