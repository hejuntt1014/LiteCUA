//! One JSON object per line over a Unix socket in a directory only the user can open.
use crate::util::{R, err, sys};
use serde_json::{Value as V, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    time::Duration,
};

pub fn dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .map(|p| p.join("litecua"))
        .unwrap_or_else(|| {
            let uid = unsafe { libc::getuid() };
            std::env::temp_dir().join(format!("litecua-{uid}"))
        });
    let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(&base);
    let _ = fs::set_permissions(&base, fs::Permissions::from_mode(0o700));
    base
}

pub fn worker_path() -> PathBuf {
    dir().join("worker.sock")
}

/// Gateway endpoint names come from the Lite adapter (`hermes-lite-…-hcua-…`)
/// or from the hermes socket path itself.
pub fn endpoint_path(name: &str) -> R<PathBuf> {
    let base = name.rsplit('/').next().unwrap_or(name);
    let base = base.strip_suffix(".sock").unwrap_or(base);
    if base.is_empty()
        || base.len() > 100
        || !base.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return Err(err("invalid_endpoint"));
    }
    Ok(dir().join(format!("{base}.sock")))
}

pub fn request(path: &PathBuf, q: &V, timeout: Duration) -> R {
    let mut s = UnixStream::connect(path).map_err(|_| err("not_running"))?;
    let _ = s.set_read_timeout(Some(timeout));
    let mut line = q.to_string();
    line.push('\n');
    s.write_all(line.as_bytes()).map_err(|_| err("not_running"))?;
    let mut reply = String::new();
    BufReader::new(&s)
        .read_line(&mut reply)
        .map_err(|e| json!({"ok":false,"code":"transport_error","error":"transport_error","message":e.to_string()}))?;
    if reply.trim().is_empty() {
        return Err(json!({"ok":false,"code":"transport_closed","error":"transport_closed","message":"The engine closed the connection.","transport_closed":true}));
    }
    serde_json::from_str(&reply).map_err(sys)
}

pub fn alive(path: &PathBuf) -> bool {
    UnixStream::connect(path).is_ok()
}

/// Bind `path`, replacing a stale socket only when nothing answers on it.
pub fn bind(path: &PathBuf) -> R<UnixListener> {
    if path.exists() {
        if alive(path) {
            return Err(err("already_running"));
        }
        let _ = fs::remove_file(path);
    }
    let l = UnixListener::bind(path).map_err(sys)?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    Ok(l)
}

/// Serve requests on a thread per connection. `handle` returns `None` to stop.
pub fn serve<F>(listener: UnixListener, handle: F)
where
    F: Fn(V) -> Option<V> + Send + Sync + 'static,
{
    let handle = std::sync::Arc::new(handle);
    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        let handle = handle.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            while {
                line.clear();
                reader.read_line(&mut line).is_ok_and(|n| n > 0)
            } {
                let q: V = match serde_json::from_str(line.trim()) {
                    Ok(q) => q,
                    Err(_) => json!({"tool":"$invalid"}),
                };
                let reply = match handle(q) {
                    Some(r) => r,
                    None => {
                        let _ = (&stream).write_all(b"{\"ok\":true,\"running\":false}\n");
                        std::process::exit(0);
                    }
                };
                let mut out = reply.to_string();
                out.push('\n');
                if (&stream).write_all(out.as_bytes()).is_err() {
                    break;
                }
            }
        });
    }
}
