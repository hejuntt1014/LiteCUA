use super::*;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::*};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
static STEP: AtomicI32 = AtomicI32::new(-1);
static CLICKS: AtomicU32 = AtomicU32::new(0);
static WHEELS: AtomicU32 = AtomicU32::new(0);
static REPLACED: AtomicU32 = AtomicU32::new(0);
const ASSIST: u32 = WM_APP + 93;
pub fn step() -> i32 {
    STEP.load(Acquire)
}
pub fn report() -> V {
    json!({"step":step(),"native_clicks":CLICKS.load(Relaxed),"native_wheel":WHEELS.load(Relaxed),"assisted":REPLACED.load(Relaxed)})
}
pub fn offer(h: H, phase: i32) -> bool {
    if step() != phase {
        return false;
    }
    unsafe { PostMessageW(h as HWND, ASSIST, phase as _, 0) != 0 }
}
pub fn open(main: Rect) -> R<H> {
    unsafe {
        let inst = GetModuleHandleW(null());
        let name = wide("LiteCUA.Touchpad.Check");
        let wc = WNDCLASSW {
            lpszClassName: name.as_ptr(),
            lpfnWndProc: Some(window),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hInstance: inst,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let w = chrome::ui(600).min(main.w);
        let h = chrome::ui(282).min(main.h);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            name.as_ptr(),
            wide("LiteCUA").as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            main.x + (main.w - w) / 2,
            main.y + (main.h - h) / 2,
            w,
            h,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        if hwnd.is_null() {
            return Err(err("panel_unavailable"));
        }
        CLICKS.store(0, Relaxed);
        WHEELS.store(0, Relaxed);
        REPLACED.store(0, Relaxed);
        STEP.store(0, Release);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(hwnd as H)
    }
}
pub fn arm(h: H) {
    if step() == 1 {
        STEP.store(2, Release);
        unsafe {
            InvalidateRect(h as HWND, null(), 0);
        }
    }
}
unsafe extern "system" fn window(hwnd: HWND, m: u32, w: usize, l: isize) -> isize {
    match m {
        WM_CLOSE => {
            STEP.store(-1, Release);
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_LBUTTONUP | WM_MOUSEWHEEL | ASSIST => {
            let now = step();
            if m == ASSIST && w as i32 != now {
                return 0;
            }
            let next = match (now, m) {
                (0, WM_LBUTTONUP) => 1,
                (2 | 3, WM_LBUTTONUP | ASSIST) => now + 1,
                (4, WM_MOUSEWHEEL | ASSIST) => 5,
                _ => return 0,
            };
            match m {
                ASSIST => &REPLACED,
                WM_LBUTTONUP if now != 0 => &CLICKS,
                WM_MOUSEWHEEL => &WHEELS,
                _ => &CLICKS,
            }
            .fetch_add((now != 0) as u32, Relaxed);
            STEP.store(next, Release);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let area = client(hwnd as H);
            let mut r = RECT {
                left: 0,
                right: area.w,
                top: 0,
                bottom: area.h,
            };
            let brush = CreateSolidBrush(0xf9f0dc);
            FillRect(dc, &r, brush);
            DeleteObject(brush);
            let cn = hud::windows_language();
            let idx = step().clamp(0, 5) as usize;
            let words = if cn {
                [
                    "在窗口中央轻点一次开始",
                    "左右滑动一根手指",
                    "单指轻点一下",
                    "按下触摸板左下角，再松开",
                    "双指一起向上滑动",
                    "已完成，可以停手了",
                ]
            } else {
                [
                    "Tap in the middle to start",
                    "Move one finger left and right",
                    "Tap with one finger",
                    "Press the lower left corner and release",
                    "Slide two fingers up",
                    "Done",
                ]
            };
            let title = wide(words[idx]);
            let font = CreateFontW(
                -chrome::ui(24),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                wide(if cn { "Microsoft YaHei UI" } else { "Segoe UI" }).as_ptr(),
            );
            let old = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as _);
            SetTextColor(dc, 0x453316);
            DrawTextW(
                dc,
                title.as_ptr(),
                -1,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(dc, old);
            DeleteObject(font);
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, m, w, l),
    }
}
