use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};

// Do not infer activation from the two endpoints of a gesture. An app can
// activate a dialog asynchronously, including one with no GW_OWNER.
static PROCESSES: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static ENTERED: AtomicUsize = AtomicUsize::new(0);
static LISTENING: AtomicBool = AtomicBool::new(false);
pub fn track(targets: &HashMap<H, Target>) {
    *PROCESSES.lock().unwrap() = targets.values().map(|t| t.pid).collect();
}
pub fn count() -> usize {
    ENTERED.load(Ordering::Acquire)
}
pub fn sample(before: H) {
    if !LISTENING.load(Ordering::Acquire) && before != fg() {
        record(fg())
    }
}
fn record(window: H) {
    if window != 0 && PROCESSES.lock().is_ok_and(|ids| ids.contains(&pid(window))) {
        ENTERED.fetch_add(1, Ordering::Relaxed);
    }
}
unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    record(h as H);
}
pub struct Listener(HWINEVENTHOOK);
impl Listener {
    pub fn start() -> Self {
        unsafe {
            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            LISTENING.store(!hook.is_null(), Ordering::Release);
            Self(hook)
        }
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                UnhookWinEvent(self.0);
            }
            LISTENING.store(false, Ordering::Release);
        }
    }
}
// Hold WS_EX_NOACTIVATE only while delivering a work-display action. A window
// can close or change styles while the target processes a pointer message.
#[derive(Default)]
pub struct Protection(Vec<(H, u32)>);
impl Protection {
    pub fn hold(&mut self, h: H) -> R<()> {
        unsafe {
            let p = pid(h);
            let w = h as HWND;
            if p == 0 || IsHungAppWindow(w) != 0 {
                return Err(err("target_unavailable"));
            }
            let style = GetWindowLongW(w, GWL_EXSTYLE);
            if style as u32 & WS_EX_NOACTIVATE == 0 {
                SetLastError(0);
                let old = SetWindowLongW(w, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as i32);
                if old == 0 && GetLastError() != 0 {
                    return Err(err("activation_guard_failed"));
                }
                if old as u32 & WS_EX_NOACTIVATE == 0 {
                    self.0.push((h, p))
                }
            }
            Ok(())
        }
    }
}
impl Drop for Protection {
    fn drop(&mut self) {
        unsafe {
            for &(w, p) in self.0.iter().rev() {
                if pid(w) == p {
                    let h = w as HWND;
                    SetWindowLongW(
                        h,
                        GWL_EXSTYLE,
                        GetWindowLongW(h, GWL_EXSTYLE) & !(WS_EX_NOACTIVATE as i32),
                    );
                }
            }
        }
    }
}
