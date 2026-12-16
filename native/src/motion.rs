use super::*;
use input::Pt;
use std::{cell::RefCell, collections::VecDeque};
#[derive(Default)]
struct Motion {
    trail: VecDeque<(Pt, Instant)>,
    held: bool,
    pulse: Option<Instant>,
    last: Option<(Pt, Instant)>,
}
thread_local! {static MOTION:RefCell<Motion>=RefCell::new(Motion::default());}
#[derive(Default)]
struct Preview {
    prior: Option<(Pt, Instant)>,
    target: Option<Pt>,
    slide: Option<(Pt, Instant, f32)>,
    press: u64,
    pending_pulse: bool,
    down: bool,
    pulse: Option<Instant>,
}
thread_local! {static PREVIEW:RefCell<Preview>=RefCell::new(Preview::default());}
pub fn reset_preview() {
    PREVIEW.with(|state| *state.borrow_mut() = Preview::default());
}
pub fn sliding() -> bool {
    PREVIEW.with(|state| state.borrow().slide.is_some())
}
// Interpolate only the preview overlay. The receiving app sees no intermediate
// hover events and the input worker never waits for an animation frame.
pub unsafe fn preview(dc: HDC, p: Pt, held: bool, press: u64) -> Pt {
    PREVIEW.with(|s| {
        let mut motion = s.borrow_mut();
        let now = Instant::now();
        let pressed = press != 0 && press != motion.press;
        motion.press = press;
        if pressed || held && !motion.down {
            motion.pending_pulse = true;
        }
        let mut pos = p;
        if let Some((last, t)) = motion.prior {
            let distance = ((p.0 - last.0) as f32).hypot((p.1 - last.1) as f32);
            if motion.target != Some(p)
                && !motion.down
                && distance > 3.
                && (motion.slide.is_none() || !held && !pressed)
            {
                let duration = (0.045 + distance / 5400.).min(0.112);
                motion.slide = Some((last, now, duration));
                motion.pulse = None;
            }
            if let Some((from, start, duration)) = motion.slide {
                let u = now.duration_since(start).as_secs_f32() / duration;
                if u >= 1. {
                    motion.slide = None;
                } else {
                    pos = interpolate(from, p, u * u * (3. - 2. * u));
                }
            } else if held && motion.down && distance < 90. {
                let dt = now.duration_since(t).as_secs_f32();
                pos = interpolate(last, p, 1. - (-dt / 0.019).exp());
            }
        }
        if motion.pending_pulse && motion.slide.is_none() {
            motion.pending_pulse = false;
            motion.pulse = Some(now);
        }
        if let Some(age) = motion
            .pulse
            .map(|t| t.elapsed().as_millis())
            .filter(|t| *t < 245)
        {
            glyph::pulse(dc, pos.0, pos.1, age as f32 / 245.);
        }
        motion.down = held;
        motion.target = Some(p);
        motion.prior = Some((pos, now));
        glyph::pointer(dc, pos.0, pos.1, held && motion.slide.is_none(), true);
        pos
    })
}
fn interpolate(a: Pt, b: Pt, mix: f32) -> Pt {
    let axis = |x: i32, y: i32| x + ((y - x) as f32 * mix).round() as i32;
    (axis(a.0, b.0), axis(a.1, b.1))
}
pub unsafe fn draw(dc: HDC, screen: Pt, at: Pt, down: bool) {
    MOTION.with(|state| {
        let mut motion = state.borrow_mut();
        let now = Instant::now();
        if motion
            .last
            .is_some_and(|(_, t)| t.elapsed().as_millis() > 230)
        {
            *motion = Motion::default()
        }
        if motion.held != down {
            motion.pulse = Some(now);
            motion.held = down
        }
        if down && motion.last.map(|v| v.0) != Some(screen) {
            motion.trail.push_back((screen, now))
        }
        motion.last = Some((screen, now));
        motion.trail.retain(|(_, t)| t.elapsed().as_millis() < 155);
        if motion.trail.len() > 1 {
            let pts: Vec<_> = motion
                .trail
                .iter()
                .map(|((x, y), _)| POINT {
                    x: at.0 + x - screen.0,
                    y: at.1 + y - screen.1,
                })
                .collect();
            let pen = CreatePen(PS_SOLID, 2, 0x00c4ae42);
            let old = SelectObject(dc, pen);
            Polyline(dc, pts.as_ptr(), pts.len() as _);
            SelectObject(dc, old);
            DeleteObject(pen);
        }
        if let Some(age) = motion
            .pulse
            .map(|t| t.elapsed().as_millis())
            .filter(|a| *a < 300)
        {
            let radius = 7 + age as i32 / 20;
            let pen = CreatePen(PS_SOLID, 2, 0x009b9500);
            let old = SelectObject(dc, pen);
            let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            Ellipse(
                dc,
                at.0 - radius,
                at.1 - radius,
                at.0 + radius + 1,
                at.1 + radius + 1,
            );
            SelectObject(dc, old);
            SelectObject(dc, brush);
            DeleteObject(pen);
        }
        hud::arrow(dc, at.0, at.1, down);
    });
}
