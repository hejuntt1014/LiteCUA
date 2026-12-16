use super::*;
use input::{Pt, hit};
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::*, Input::Pointer::*},
};
static PRIMARY: AtomicU32 = AtomicU32::new(0);
// Reuse the injection device, never a live contact. Windows updates its
// input device list on creation and destruction, even for a single tap.
struct Device(HSYNTHETICPOINTERDEVICE);
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            DestroySyntheticPointerDevice(self.0);
        }
    }
}
thread_local! {
    static IDLE: std::cell::Cell<Option<Device>> = const { std::cell::Cell::new(None) };
}
pub fn reset() {
    IDLE.with(|slot| drop(slot.take()));
}
static IN_CONTACT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn in_contact() -> bool {
    IN_CONTACT.load(Ordering::Acquire)
}
unsafe extern "system" fn anchor(h: HWND, m: u32, w: usize, l: isize) -> isize {
    match m {
        WM_MOUSEACTIVATE | WM_POINTERACTIVATE => MA_NOACTIVATE as _,
        WM_NCHITTEST => HTCLIENT as _,
        WM_POINTERDOWN => {
            if w & 0x20000000 != 0 {
                PRIMARY.store((w & 65535) as _, Ordering::Release)
            }
            0
        }
        WM_POINTERUP | WM_POINTERCAPTURECHANGED => {
            if PRIMARY.load(Ordering::Acquire) == (w & 65535) as u32 {
                PRIMARY.store(0, Ordering::Release)
            }
            0
        }
        WM_POINTERUPDATE | WM_POINTERENTER | WM_POINTERLEAVE => 0,
        _ => DefWindowProcW(h, m, w, l),
    }
}
unsafe fn pump() {
    let mut m = MSG::default();
    while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
}
unsafe fn tick() {
    pump();
    sleep(5);
    pump();
}
unsafe fn packet(i: u32, p: Pt, flags: u32) -> POINTER_TYPE_INFO {
    let mut v = POINTER_TYPE_INFO::default();
    v.r#type = 2;
    let data = &mut v.Anonymous.touchInfo.pointerInfo;
    data.pointerType = 2;
    data.pointerId = i;
    data.ptPixelLocation = POINT { x: p.0, y: p.1 };
    data.pointerFlags = flags;
    v
}
// The first touch stays on a dedicated non-activating surface. Never send a
// secondary contact until Windows has acknowledged that the primary is ours.
pub fn draw(path: &[Pt], verify: impl Fn(Pt) -> R<()>, attempted: &mut bool, panel: bool) -> R<()> {
    unsafe {
        let screen = display::screens()
            .into_iter()
            .find(|s| !s.primary && s.b.contains(path[0].0, path[0].1))
            .ok_or_else(|| err("virtual_unavailable"))?;
        let b = screen.b;
        let center = (b.y + 96..b.y + b.h - 64)
            .step_by(96)
            .find_map(|y| {
                (b.x + 64..b.x + b.w - 64)
                    .rev()
                    .step_by(96)
                    .find(|x| {
                        path.iter()
                            .all(|p| (p.0 - x).abs() > 48 || (p.1 - y).abs() > 48)
                    })
                    .map(|x| (x, y))
            })
            .ok_or_else(|| err("no_anchor"))?;
        let module = GetModuleHandleW(null());
        let name = wide("LiteCUA.TouchAnchor");
        let cls = WNDCLASSW {
            hInstance: module,
            lpfnWndProc: Some(anchor),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&cls);
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            name.as_ptr(),
            null(),
            WS_POPUP,
            center.0 - 24,
            center.1 - 24,
            48,
            48,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if window.is_null() {
            return Err(err("contact_unsupported"));
        }
        PRIMARY.store(0, Ordering::Release);
        SetLayeredWindowAttributes(window, 0, 1, LWA_ALPHA);
        ShowWindow(window, SW_SHOWNOACTIVATE);
        let Some(device) = IDLE.with(|slot| slot.take()).or_else(|| {
            let raw = CreateSyntheticPointerDevice(PT_TOUCH, 2, POINTER_FEEDBACK_NONE);
            (!raw.is_null()).then(|| Device(raw))
        }) else {
            DestroyWindow(window);
            return Err(err("contact_unsupported"));
        };
        let _locator = hud::Locator::begin(true);
        let mut frame = [packet(0, center, 0x10006), packet(1, path[0], 0x10006)];
        let send = |v: &[POINTER_TYPE_INFO]| {
            if InjectSyntheticPointerInput(device.0, v.as_ptr(), v.len() as u32) != 0 {
                Ok(())
            } else {
                Err(sys(io::Error::last_os_error()))
            }
        };
        let mut anchored = false;
        let mut drawing = false;
        let mut last = path[0];
        let result = (|| {
            sleep(32);
            verify(last)?;
            if hit(center) != window as H {
                return Err(err("anchor_covered"));
            }
            send(&frame[..1])?;
            IN_CONTACT.store(true, Ordering::Release);
            anchored = true;
            frame[0] = packet(0, center, 0x20006);
            for _ in 0..36 {
                // Dispatch the primary down as soon as it reaches our queue.
                MsgWaitForMultipleObjectsEx(0, null(), 5, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                pump();
                if PRIMARY.load(Ordering::Acquire) != 0 {
                    break;
                }
                verify(last)?;
                send(&frame[..1])?
            }
            for (index, &p) in path.iter().enumerate() {
                verify(p)?;
                if anchored && PRIMARY.load(Ordering::Acquire) == 0 {
                    return Err(err("contact_lost"));
                }
                frame[1] = packet(1, p, if !drawing { 0x10006 } else { 0x20006 });
                // Windows only elects a new primary after *all* contacts lift.
                // Retire the stationary contact as soon as the drag is underway.
                if index == 0 {
                    frame[0] = packet(0, center, 0x40000);
                }
                *attempted = true;
                send(if anchored { &frame } else { &frame[1..] })?;
                drawing = true;
                if index == 0 {
                    anchored = false;
                }
                last = p;
                hud::mark(p, true, true);
                if index == 0 {
                    pump();
                    sleep(1);
                    pump();
                } else {
                    tick();
                }
                if panel && gesture_panel::step() == 5 {
                    break;
                }
            }
            verify(last)?;
            frame[1] = packet(1, last, 0x40000);
            send(if anchored { &frame } else { &frame[1..] })?;
            drawing = false;
            Ok(())
        })();
        let mut released = true;
        if anchored || drawing {
            frame[0] = packet(0, center, 0x48000);
            frame[1] = packet(1, last, 0x48000);
            released = send(&frame[usize::from(!anchored)..1 + usize::from(drawing)]).is_ok();
        }
        if PRIMARY.load(Ordering::Acquire) != 0 {
            for _ in 0..40 {
                MsgWaitForMultipleObjectsEx(0, null(), 5, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                pump();
                if PRIMARY.load(Ordering::Acquire) == 0 {
                    break;
                }
            }
        }
        IN_CONTACT.store(false, Ordering::Release);
        DestroyWindow(window);
        hud::mark(last, false, true);
        result?;
        if !released || PRIMARY.load(Ordering::Acquire) != 0 {
            return Err(err("contact_release_unconfirmed"));
        }
        IDLE.with(|slot| slot.set(Some(device)));
        Ok(())
    }
}
