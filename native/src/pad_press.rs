//! Bridge a physical clickpad press only when Windows stops moving the cursor.
use super::*;
use input::Pt;

pub(super) fn packet(flags: u32) -> INPUT {
    let mut input = INPUT::default();
    input.r#type = INPUT_MOUSE;
    input.Anonymous.mi = MOUSEINPUT {
        dwFlags: flags,
        dwExtraInfo: TAG,
        ..Default::default()
    };
    input
}
pub(super) fn send(packets: &[INPUT]) -> usize {
    unsafe {
        SendInput(
            packets.len() as u32,
            packets.as_ptr(),
            size_of::<INPUT>() as i32,
        ) as usize
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Target {
    window: H,
    owner: H,
    process: u32,
    point: Pt,
}
fn target(point: Pt) -> Option<Target> {
    let window = input::hit(point);
    let owner = root(window);
    let process = pid(owner);
    if owner == 0
        || owner != fg()
        || pid(window) != process
        || process == std::process::id()
        || !binding::enabled(window)
        || matches!(
            class(owner).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "#32768"
        )
    {
        return None;
    }
    Some(Target {
        window,
        owner,
        process,
        point,
    })
}

struct Start {
    finger: Point,
    time: u64,
    target: Option<Target>,
}
#[derive(Default)]
pub(super) struct Press {
    start: Option<Start>,
    owned: bool,
    blocked: bool,
    last: u64,
}
pub(super) fn left() -> bool {
    unsafe { GetAsyncKeyState(1) < 0 }
}
impl Press {
    pub(super) fn active(&self) -> bool {
        self.owned || self.start.is_some()
    }
    pub(super) fn release(&mut self) {
        if self.owned && send(&[packet(MOUSEEVENTF_LEFTUP)]) == 1 {
            self.owned = false;
        }
        self.start = None;
        self.blocked = false;
    }
    pub(super) fn interrupt(&mut self) {
        self.release();
        self.blocked = true;
    }
    pub(super) fn native_button(&mut self) {
        // A real press now owns the button, or a real release already ended it.
        // Sending an extra up here would end a user's ongoing drag.
        self.owned = false;
        self.interrupt();
    }
    pub(super) fn owned(&self) -> bool {
        self.owned
    }
    pub(super) fn expire(&mut self, now: u64) {
        if self.active() && now.saturating_sub(self.last) > 150 {
            self.interrupt();
        }
    }
    pub(super) fn track(&mut self, finger: Point, pos: Pt, now: u64, allow_down: bool) {
        self.expire(now);
        self.last = now;
        if self.blocked {
            return;
        }
        if let Some(start) = &self.start {
            if start.finger.id != finger.id {
                self.interrupt();
            }
        } else {
            let eligible = allow_down
                && !finger.zone
                && !buttons()
                && unsafe { GetSystemMetrics(SM_SWAPBUTTON) == 0 };
            self.start = Some(Start {
                finger,
                time: now,
                target: eligible.then(|| target(pos)).flatten(),
            });
        }
    }
    // A native button has priority. Never release a button owned by Windows.
    pub(super) fn begin_drag(&mut self, p: Point, pos: Pt, now: u64) -> bool {
        if self.owned {
            return true;
        }
        if left() {
            return true;
        }
        let Some(start) = &mut self.start else {
            return false;
        };
        if now - start.time < 48 || (start.finger.x - p.x).hypot(start.finger.y - p.y) < 1.2 {
            return false;
        }
        let Some(to) = start.target.take() else {
            return false;
        };
        if to.point != pos || p.zone || target(pos) != Some(to) || input::free_hands(&[]).is_err() {
            return false;
        }
        // Only client content and a real draggable title bar are eligible.
        // Recheck after asking the target in case a popup appeared meanwhile.
        let mut hit = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                to.window as HWND,
                WM_NCHITTEST,
                0,
                input::packed(pos),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                18,
                &mut hit,
            )
        };
        if ok == 0
            || !matches!(hit as u32, HTCLIENT | HTCAPTION)
            || position() != Some(pos)
            || target(pos) != Some(to)
            || input::free_hands(&[]).is_err()
            || !contact::in_contact()
        {
            return false;
        }
        self.owned = send(&[packet(MOUSEEVENTF_LEFTDOWN)]) == 1;
        self.owned
    }
}
impl Drop for Press {
    fn drop(&mut self) {
        self.release();
    }
}
