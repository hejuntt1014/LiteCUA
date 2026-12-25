use super::*;
use std::cell::Cell;
#[derive(Default, Clone, Copy)]
struct Counts {
    samples: u32,
    captured: u32,
    focus_changes: u32,
    work_hits: u32,
    hidden: u32,
    suppressed: u32,
    busy: [u32; 3],
    moves: u32,
    gap: u64,
    max_gap_ms: u64,
    prior: Option<input::Pt>,
}
pub struct Gesture {
    receiver: H,
    prior_menu_capture: H,
    area: Option<Rect>,
    started_here: bool,
    front: H,
    started: Instant,
    verbose: bool,
    stats: Cell<Counts>,
}
fn on_work(area: Option<Rect>) -> bool {
    area.is_some_and(|b| input::cursor().is_ok_and(|p| b.contains(p.0, p.1)))
}
// A framework such as Chromium captures on the top-level window that contains
// the child receiving the pointer. Both belong to the same gesture.
fn holds(capture: H, receiver: H) -> bool {
    capture != 0
        && (capture == receiver
            || unsafe {
                IsChild(capture as HWND, receiver as HWND) != 0
                    && GetWindowThreadProcessId(capture as HWND, null_mut())
                        == GetWindowThreadProcessId(receiver as HWND, null_mut())
            })
}
impl Gesture {
    pub fn new(receiver: H, work: bool, verbose: bool, menu_click: bool) -> R<Self> {
        let capture = binding::gui(receiver)?.hwndCapture as H;
        if holds(capture, receiver) && !menu_click {
            return fail(
                "capture_busy",
                "The target already holds mouse capture. No new gesture was started.",
            );
        }
        // A menu may capture on a framework-owned helper rather than on
        // its visible popup. Accept only the original, same-thread capture.
        let prior_menu_capture = if menu_click
            && capture != 0
            && pid(capture) == pid(receiver)
            && unsafe {
                GetWindowThreadProcessId(capture as HWND, null_mut())
                    == GetWindowThreadProcessId(receiver as HWND, null_mut())
            } {
            capture
        } else {
            0
        };
        let area = if work {
            display::screens()
                .into_iter()
                .find(|s| s.name == display::at(receiver) && !s.primary)
                .map(|s| s.b)
        } else {
            None
        };
        let instance = Self {
            receiver,
            prior_menu_capture,
            area,
            started_here: on_work(area),
            front: fg(),
            started: Instant::now(),
            verbose,
            stats: Cell::default(),
        };
        instance.sample()?;
        Ok(instance)
    }
    // Query only the recipient thread. A drag in a different app belongs
    // to the user and must never be released or blocked by this worker.
    pub fn sample(&self) -> R<()> {
        let capture = binding::gui(self.receiver)?.hwndCapture as H;
        let mut stats = self.stats.get();
        if capture != 0 && !holds(capture, self.receiver) && capture != self.prior_menu_capture {
            return Err(err("capture_changed"));
        }
        let ts = self.started.elapsed().as_millis() as u64;
        stats.max_gap_ms = stats.max_gap_ms.max(ts - stats.gap);
        stats.gap = ts;
        stats.samples += 1;
        stats.captured += holds(capture, self.receiver) as u32;
        stats.focus_changes += (fg() != self.front) as u32;
        let pos = input::cursor().ok();
        if let Some(pt) = pos {
            stats.work_hits += self.area.is_some_and(|b| b.contains(pt.0, pt.1)) as u32;
            stats.moves += stats.prior.is_some_and(|p| p != pt) as u32;
        }
        stats.prior = pos;
        if self.verbose || self.area.is_some() {
            let mut info = CURSORINFO {
                cbSize: size_of::<CURSORINFO>() as _,
                ..Default::default()
            };
            if unsafe { GetCursorInfo(&mut info) } != 0 {
                stats.hidden += (info.flags & 1 == 0) as u32;
                stats.suppressed += (info.flags & 2 != 0) as u32;
                if info.flags & CURSOR_SHOWING != 0 && busy(info.hCursor) {
                    stats.busy[usize::from(contact::in_contact())] += 1;
                }
            }
        }
        self.stats.set(stats);
        Ok(())
    }
    pub fn settle(&self) {
        let until = Instant::now() + Duration::from_millis(85);
        let mut stats = self.stats.get();
        while Instant::now() < until {
            let mut info = CURSORINFO {
                cbSize: size_of::<CURSORINFO>() as _,
                ..Default::default()
            };
            if unsafe { GetCursorInfo(&mut info) } != 0
                && info.flags & CURSOR_SHOWING != 0
                && busy(info.hCursor)
            {
                stats.busy[2] += 1;
            }
            thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(10)),
            );
        }
        self.stats.set(stats);
    }
    pub fn report(&self) -> V {
        let same =
            || binding::gui(self.receiver).is_ok_and(|s| holds(s.hwndCapture as H, self.receiver));
        // A slow app releases capture only once it has handled the press.
        for _ in 0..80 {
            if !same() {
                break;
            }
            sleep(5);
        }
        let c = self.stats.get();
        let mut v = json!({"receiver":class(self.receiver),"samples":c.samples,"captured":c.captured,"capture_still_held":same(),
            "foreground_changed_samples":c.focus_changes,"mouse_started_on_work":self.started_here,"mouse_on_work":c.work_hits,"after_contact_mouse_on_work":on_work(self.area)});
        if c.busy != [0; 3] {
            v["busy_cursor_samples"] =
                json!({"before":c.busy[0],"during":c.busy[1],"after":c.busy[2]});
        }
        if self.verbose {
            v["motion"] = json!({"milliseconds":self.started.elapsed().as_millis()as u64,"cursor_moves":c.moves,"hidden":c.hidden,"suppressed":c.suppressed,"max_gap_ms":c.max_gap_ms})
        }
        v
    }
}
fn busy(cursor: HCURSOR) -> bool {
    static BUSY: std::sync::OnceLock<[H; 2]> = std::sync::OnceLock::new();
    !cursor.is_null()
        && BUSY
            .get_or_init(|| unsafe {
                [
                    LoadCursorW(null_mut(), IDC_WAIT) as H,
                    LoadCursorW(null_mut(), IDC_APPSTARTING) as H,
                ]
            })
            .contains(&(cursor as H))
}
