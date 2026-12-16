//! One workspace belongs to one worker. Never substitute another monitor on failure.
use super::*;

pub const NAME: &str = if cfg!(litedisplay) {
    "litedisplay"
} else {
    "virtualdrivers"
};

#[derive(Default)]
pub struct Surface {
    #[cfg(litedisplay)]
    owner: std::cell::RefCell<Option<litedisplay::WorkScreen>>,
    #[cfg(litedisplay)]
    first_view: std::cell::Cell<Option<(H, Instant)>>,
}

impl Surface {
    pub fn open(&mut self) -> R<display::Screen> {
        #[cfg(litedisplay)]
        {
            if unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0 {
                return Err(err("remote_session"));
            }
            if !installed() {
                return Err(err("driver_missing"));
            }
            let mode = match env::var("LITECUA_DISPLAY_MODE") {
                Ok(value) => value
                    .parse::<litedisplay::Mode>()
                    .map_err(|_| err("invalid_display_mode"))?,
                Err(_) => litedisplay::Mode::default(),
            };
            let work = litedisplay::WorkScreen::open(mode, Duration::from_secs(7))
                .map_err(|e| failure("display_not_ready", e))?;
            let screen = work.screen();
            // Explorer can reserve taskbar space after the first IddCx frame.
            let mut last = None;
            let start = Instant::now();
            let mapped = loop {
                let current = display::screens().into_iter().find(|s| {
                    !s.primary
                        && s.name == screen.device.trim_start_matches(r"\\.\")
                        && matches_rect(screen, s.b)
                });
                if let Some(s) = current {
                    if last == Some(s.area)
                        && (s.area != s.b || start.elapsed() >= Duration::from_millis(300))
                    {
                        break s;
                    }
                    last = Some(s.area);
                }
                if start.elapsed() > Duration::from_millis(750) {
                    return Err(err("display_changed"));
                }
                sleep(35);
            };
            *self.owner.get_mut() = Some(work);
            return Ok(mapped);
        }
        #[cfg(not(litedisplay))]
        display::open()
    }

    pub fn close(&mut self) -> R<()> {
        #[cfg(litedisplay)]
        {
            if let Some(work) = self.owner.get_mut().take() {
                work.close()
                    .map_err(|e| failure("display_release_failed", e))?;
            }
            Ok(())
        }
        #[cfg(not(litedisplay))]
        display::close()
    }

    pub fn verify(&self) -> R<()> {
        #[cfg(litedisplay)]
        if let Some(w) = self.owner.borrow().as_ref() {
            let bound = w.screen();
            if !w
                .reader()
                .source()
                .lease
                .screen()
                .map_err(|e| failure("display_changed", e))?
                .is_some_and(|s| s.same_surface(bound) && s.x == bound.x && s.y == bound.y)
            {
                return Err(err("display_changed"));
            }
        }
        Ok(())
    }

    #[cfg(litedisplay)]
    pub fn placed(&self, window: H) {
        self.first_view.set(Some((window, Instant::now())));
    }

    pub fn pixels(&self, h: H, b: Rect) -> R<Image> {
        #[cfg(litedisplay)]
        if h == 0 {
            let mut slot = self.owner.borrow_mut();
            let w = slot.as_mut().ok_or_else(|| err("virtual_unavailable"))?;
            if !matches_rect(w.screen(), b) {
                return Err(err("display_changed"));
            }
            // DWM may composite the taskbar well before painting the first window.
            // Only the first composed capture after placement can wait. A black
            // canvas is legitimate, so never switch source or replay an action.
            let pending = self.first_view.take().and_then(|(window, since)| {
                let r = client(window);
                (r.valid() && r.inside(b)).then_some((r.offset(b), since))
            });
            let mut wait = Duration::ZERO;
            let mut last = None;
            let mut stable_since = Instant::now();
            let mut first_light = None;
            let frame = loop {
                let next = w
                    .refresh(wait)
                    .map_err(|e| failure("display_capture_failed", e))?;
                let Some((r, since)) = pending else {
                    break next;
                };
                if since.elapsed() >= Duration::from_millis(2800) || hud::stopped() {
                    break next;
                }
                let sample = paint_sample(next, r);
                if last != sample {
                    stable_since = Instant::now();
                    last = sample;
                }
                // A lit but fading-in window is still undergoing the Windows
                // monitor arrival transition. Bound the wait for animated apps.
                if sample.is_some()
                    && (wait.is_zero()
                        || stable_since.elapsed() >= Duration::from_millis(175)
                        || first_light.get_or_insert_with(Instant::now).elapsed()
                            >= Duration::from_millis(420))
                {
                    break next;
                }
                wait = Duration::from_millis(40);
            };
            let image = Image {
                w: b.w,
                h: b.h,
                data: frame.bgra().to_vec(),
            };
            if !matches_rect(w.screen(), b) || image.data.len() != (b.w * b.h * 4) as usize {
                return Err(err("display_changed"));
            }
            return Ok(image);
        }
        probe::pixels(h, b)
    }

    #[cfg(litedisplay)]
    pub fn details(&self) -> V {
        let slot = self.owner.borrow();
        let Some(work) = slot.as_ref() else {
            return V::Null;
        };
        let s = work.screen();
        let source = work.reader().source();
        json!({"target":s.target,"id":s.id,"dpi":s.dpi,"hz":s.hz,"transport":source.transport(),
            "capture":source.backend, "event_driven":source.event_driven(),"frame":source.sequence,
            "revision":work.reader().revision(),"recoveries":work.recoveries()})
    }
}

#[cfg(litedisplay)]
fn paint_sample(frame: &litedisplay::Frame, r: Rect) -> Option<[u8; 81]> {
    let (width, height) = frame.size();
    if !(r.x >= 0 && r.y >= 0 && (r.x + r.w) as usize <= width && (r.y + r.h) as usize <= height) {
        return None;
    }
    let mut sample = [0; 81];
    for row in 1..10 {
        for col in 1..10 {
            let offset =
                4 * ((r.y + r.h * row / 10) as usize * width + (r.x + r.w * col / 10) as usize);
            let p = &frame.bgra()[offset..offset + 3];
            sample[((row - 1) * 9 + col - 1) as usize] = p[0].max(p[1]).max(p[2]);
        }
    }
    sample.iter().any(|v| *v > 8).then_some(sample)
}

#[cfg(litedisplay)]
fn matches_rect(s: &litedisplay::Screen, b: Rect) -> bool {
    !s.primary
        && !s.mirrored
        && s.rotation == 0
        && b.valid()
        && (s.x, s.y, s.width, s.height) == (b.x, b.y, b.w as u32, b.h as u32)
}

#[cfg(litedisplay)]
fn failure(code: &str, e: io::Error) -> V {
    if e.to_string() == "NO_EXTENSION (waiting for first frame)" {
        return json!({"ok":false,"code":"display_first_frame_timeout","backend":NAME,
            "error":"LiteDisplay found the extended display but received no frame. Check that the Windows console is awake and unlocked."});
    }
    json!({"ok":false,"code":code,"error":format!("LiteDisplay: {e}"),"backend":NAME})
}

#[cfg(litedisplay)]
pub fn installed() -> bool {
    litedisplay::Lease::present().unwrap_or(false)
}

#[cfg(litedisplay)]
pub fn diagnose() -> V {
    let remote = unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;
    let mut v = json!({"backend":NAME,"build":driver::build(),"remote":remote,"can_restart":false,"can_repair":false});
    let (state, hint) = if remote {
        (
            "remote_session",
            "Use the local Windows console.".to_owned(),
        )
    } else if !installed() {
        (
            "driver_required",
            "LiteDisplay is not available on this computer.".to_owned(),
        )
    } else {
        match litedisplay::Lease::capabilities() {
            Ok(c) => {
                v["protocol"] = json!(format!("{}.{}", c.major, c.minor));
                v["slots"] = json!(c.slots);
                (
                    "ready",
                    format!("Protocol {}.{}, {} slots", c.major, c.minor, c.slots),
                )
            }
            Err(e) => ("driver_error", e.to_string()),
        }
    };
    v["state"] = json!(state);
    v["hint"] = json!(hint);
    v["summary"] = json!(format!("LiteDisplay · {state} · {hint}"));
    v
}
