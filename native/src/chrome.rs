use super::*;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, AtomicI32, Ordering},
};
static TINT: OnceLock<Vec<u8>> = OnceLock::new();
static COLORS: OnceLock<[u32; 8]> = OnceLock::new();
static QUESTION: OnceLock<String> = OnceLock::new();
static TITLE: Mutex<String> = Mutex::new(String::new());
static PAUSED: AtomicBool = AtomicBool::new(false);
static SESSION: OnceLock<String> = OnceLock::new();
static NORMAL: Mutex<Option<Rect>> = Mutex::new(None);
// The owning chat's task list: (0 pending, 1 in progress, 2 done; depth; text).
static TASKS: Mutex<Vec<(u8, u8, String)>> = Mutex::new(Vec::new());
pub fn session(label: &str) {
    let _ = SESSION.set(label.into());
}
pub fn update(paused: bool, apps: String) {
    // An application may own several windows (menus, combo boxes, dialogs).
    // Keep every target in the engine, but show each app once in the caption.
    let mut seen = std::collections::HashSet::new();
    let apps = apps
        .split(" · ")
        .filter(|s| !s.is_empty() && seen.insert(s.to_ascii_lowercase()))
        .collect::<Vec<_>>()
        .join(" · ");
    let changed = PAUSED.swap(paused, Ordering::Relaxed) != paused;
    let mut s = TITLE.lock().unwrap();
    if *s != apps || changed {
        *s = apps;
        drop(s);
        hud::refresh()
    }
}
#[cfg(feature = "hermes")]
pub fn tint() {
    if env::var("LITE_PREVIEW_TINT").as_deref() == Ok("1") {
        let mut b = vec![0; 96 * 54 * 4];
        if io::stdin().read_exact(&mut b).is_ok() {
            let _ = TINT.set(header_wash(&b, color(0)));
        }
    }
}
// Collapse the wallpaper vertically before scaling it to the title bar. Stretching a
// detailed 54-row bitmap into a shorter GDI surface can merge rows with bitwise AND.
#[cfg(feature = "hermes")]
fn header_wash(source: &[u8], base: u32) -> Vec<u8> {
    let mut columns = [[0u32; 3]; 96];
    for (index, pixel) in source.chunks_exact(4).enumerate() {
        let alpha = u32::from(pixel[3]);
        for (i, channel) in columns[index % 96].iter_mut().enumerate() {
            let background = (base >> ((2 - i) * 8)) & 255;
            *channel += u32::from(pixel[i]) * alpha + background * (255 - alpha);
        }
    }
    let mut out = Vec::with_capacity(96 * 4);
    for x in 0usize..96 {
        let mut sum = [0u32; 3];
        let mut weight = 0;
        for j in x.saturating_sub(12)..=(x + 12).min(95) {
            let w = 13 - x.abs_diff(j) as u32;
            weight += w;
            for (dst, src) in sum.iter_mut().zip(columns[j]) {
                *dst += src * w;
            }
        }
        let scale = weight * 54 * 255;
        out.extend(sum.map(|v| ((v + scale / 2) / scale) as u8));
        out.push(255);
    }
    out
}
/// Lite sends "tasks <json>" lines on stdin after the tint whenever the list changes.
#[cfg(feature = "hermes")]
pub fn tasks() {
    if env::var("LITE_PREVIEW_TASKS").as_deref() != Ok("1") {
        return;
    }
    thread::spawn(|| {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let Some(list) = line
                .strip_prefix("tasks ")
                .and_then(|s| serde_json::from_str::<V>(s).ok())
            else {
                continue;
            };
            let rows: Vec<(u8, u8, String)> = list
                .as_array()
                .into_iter()
                .flatten()
                .take(200)
                .filter_map(|t| {
                    let state = match t["status"].as_str()? {
                        "pending" => 0,
                        "in_progress" => 1,
                        "completed" => 2,
                        _ => return None,
                    };
                    let text = t["content"].as_str()?.chars().filter(|c| !c.is_control());
                    Some((state, num(t, "depth").clamp(0, 3) as u8, text.take(160).collect()))
                })
                .collect();
            *TASKS.lock().unwrap() = rows;
            hud::refresh();
        }
    });
}
const TASK_ROW: i32 = 21;
const TASK_HEAD: i32 = 24;
// Rows of the task strip that fit while the screen image keeps a usable size.
fn task_rows(r: Rect) -> Option<usize> {
    let tasks = TASKS.lock().unwrap();
    if tasks.is_empty() || !question().is_empty() {
        return None;
    }
    let open = tasks.iter().filter(|t| t.0 < 2).count();
    let room = (r.h - ui(28 + 5 + 120 + TASK_HEAD + 8)) / ui(TASK_ROW);
    Some(open.min(3).min(room.max(0) as usize))
}
// Height the window currently has on top of the screen image to hold the strip.
static STRIP: AtomicI32 = AtomicI32::new(0);
fn wanted_strip() -> i32 {
    let tasks = TASKS.lock().unwrap();
    if tasks.is_empty() || !question().is_empty() {
        return 0;
    }
    let open = tasks.iter().filter(|t| t.0 < 2).count().min(3) as i32;
    ui(TASK_HEAD + 8) + open * ui(TASK_ROW)
}
/// Grow or shrink the window with the strip instead of squeezing the screen image. The window's
/// own loop calls this, so a list that came before the window, or while it was zoomed or
/// minimized, is caught up with as soon as it can be.
pub fn fit(fresh: bool) {
    if fresh {
        STRIP.store(0, Ordering::Relaxed);
    }
    let delta = wanted_strip() - STRIP.load(Ordering::Relaxed);
    if delta != 0 && NORMAL.lock().unwrap().is_none() {
        STRIP.fetch_add(hud::grow(delta), Ordering::Relaxed);
    }
}
fn task_strip(r: Rect) -> i32 {
    task_rows(r).map_or(0, |rows| ui(TASK_HEAD + 8) + rows as i32 * ui(TASK_ROW))
}
unsafe fn draw_tasks(dc: HDC, r: Rect, cn: bool) {
    let Some(rows) = task_rows(r) else { return };
    let tasks = TASKS.lock().unwrap().clone();
    let top = r.h - task_strip(r);
    fill(dc, Rect { x: ui(5), y: top, w: r.w - ui(10), h: 1 }, color(3));
    let done = tasks.iter().filter(|t| t.0 == 2).count();
    let open = tasks.len() - done;
    let head = if open == 0 {
        if cn { format!("任务清单 · 全部完成 {done}/{}", tasks.len()) } else { format!("Tasks · all done {done}/{}", tasks.len()) }
    } else if cn {
        format!("任务清单 · 已完成 {done}/{} · 剩 {open} 项", tasks.len())
    } else {
        format!("Tasks · {done}/{} done · {open} left", tasks.len())
    };
    let y = top + ui(4);
    glyph::draw(dc, "status", color(if open == 0 { 5 } else { 6 }), ui(19), y + ui(TASK_HEAD) / 2);
    label(dc, Rect { x: ui(32), y, w: r.w - ui(48), h: ui(TASK_HEAD) }, &head, color(1), 12, false);
    // What is being done first, then what is still waiting.
    let mut shown: Vec<_> = tasks.iter().filter(|t| t.0 == 1).chain(tasks.iter().filter(|t| t.0 == 0)).collect();
    let hidden = shown.len().saturating_sub(rows);
    shown.truncate(rows);
    for (i, (state, depth, text)) in shown.into_iter().enumerate() {
        let y = top + ui(4 + TASK_HEAD) + i as i32 * ui(TASK_ROW);
        let cx = ui(19) + *depth as i32 * ui(12);
        let cy = y + ui(TASK_ROW) / 2;
        let rad = ui(4);
        let pen = CreatePen(PS_SOLID, ui(1).max(1), color(if *state == 1 { 5 } else { 2 }));
        let brush = if *state == 1 { CreateSolidBrush(color(5)) } else { GetStockObject(NULL_BRUSH) as HBRUSH };
        let old_pen = SelectObject(dc, pen);
        let old_brush = SelectObject(dc, brush);
        Ellipse(dc, cx - rad, cy - rad, cx + rad + 1, cy + rad + 1);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        DeleteObject(pen);
        if *state == 1 {
            DeleteObject(brush);
        }
        let mut line = text.clone();
        if i + 1 == rows && hidden > 0 {
            line = if cn { format!("{line}（另有 {hidden} 项）") } else { format!("{line} (+{hidden} more)") };
        }
        let x = cx + ui(12);
        label(dc, Rect { x, y, w: r.w - x - ui(14), h: ui(TASK_ROW) }, &line, color(if *state == 1 { 1 } else { 2 }), 12, false);
    }
}
fn question() -> &'static str {
    QUESTION.get_or_init(|| env::var("LITE_PREVIEW_QUESTION").unwrap_or_default())
}
pub fn rgb(i: usize) -> u32 {
    COLORS.get_or_init(|| {
        env::var("LITE_PREVIEW_COLORS")
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or([
                0xdcf0f9, 0x163345, 0x52718a, 0xb6dbee, 0xcfe9f7, 0x23866a, 0xae7710, 0xc2473f,
            ])
    })[i]
}
fn color(i: usize) -> u32 {
    rgb(i).swap_bytes() >> 8
}
pub fn ui(n: i32) -> i32 {
    unsafe { n * GetDpiForSystem() as i32 / 96 }
}
pub fn initial(a: Rect) -> Rect {
    let w = (a.w * 28 / 100).clamp(ui(396), ui(550)).min(a.w);
    let h = (ui(33) + (w - ui(10)) * 9 / 16).min(a.h);
    let mut frame = Rect {
        x: a.x + a.w - w - ui(14),
        y: a.y + ui(98).max((a.h - h) * 14 / 100),
        w,
        h,
    };
    if let Some([x, y, w, h]) = env::var("LITE_PREVIEW_RECT")
        .ok()
        .and_then(|s| serde_json::from_str::<[i32; 4]>(&s).ok())
    {
        if [x, y, w, h].iter().all(|n| (-30000..=30000).contains(n)) {
            let saved = Rect {
                x: a.x + ui(x),
                y: a.y + ui(y),
                w: ui(w),
                h: ui(h),
            };
            if saved.inside(a) && saved.w >= ui(340) && saved.h >= ui(208) {
                frame = saved
            }
        }
    }
    frame
}
fn zh() -> bool {
    env::var("LITE_PREVIEW_LANG")
        .map(|s| s == "zh")
        .unwrap_or_else(|_| unsafe { hud::windows_language() })
}
fn action(i: i32) -> &'static str {
    match i {
        0 => "hide",
        1 => "zoom",
        2 => "minimize",
        3 => "stop",
        4 if question().is_empty() => "takeback",
        4 | 5 if PAUSED.load(Ordering::Relaxed) => "resume",
        4 | 5 => "pause",
        6 => "complete-assist",
        _ => "",
    }
}
fn count() -> i32 {
    if question().is_empty() { 6 } else { 5 }
}
fn slot(r: Rect, i: i32) -> Rect {
    let (start, width) = if i < 3 {
        (5 + i * 36, 36)
    } else {
        (126 + (i - 3) * 32, 32)
    };
    Rect {
        x: r.w - ui(start + width),
        y: 0,
        w: ui(width),
        h: ui(28),
    }
}
fn hit(r: Rect, x: i32, y: i32) -> i32 {
    if !question().is_empty()
        && (x - r.w / 2).abs() <= ui(82)
        && (y - r.h / 2 - ui(35)).abs() < ui(16)
    {
        return 6;
    }
    if y >= 0 && y < ui(28) {
        for i in 0..count() {
            let b = slot(r, i);
            if x >= b.x && x < b.x + b.w {
                return i;
            }
        }
    }
    -1
}
pub unsafe fn message(h: HWND, m: u32, w: usize, l: isize, watch: bool) -> Option<isize> {
    let r = rect(h as H);
    let (x, y) = (l as i16 as i32, (l >> 16) as i16 as i32);
    match m {
        WM_GETMINMAXINFO => {
            let limits = &mut *(l as *mut MINMAXINFO);
            limits.ptMinTrackSize = POINT {
                x: ui(340),
                y: ui(208),
            };
            Some(0)
        }
        WM_NCHITTEST => {
            let (x, y) = (x - r.x, y - r.y);
            let edge = ui(5);
            Some(if hit(r, x, y) != -1 {
                HTCLIENT
            } else if x < edge && y < edge {
                HTTOPLEFT
            } else if x > r.w - edge && y < edge {
                HTTOPRIGHT
            } else if x < edge && y > r.h - edge {
                HTBOTTOMLEFT
            } else if x > r.w - edge && y > r.h - edge {
                HTBOTTOMRIGHT
            } else if x < edge {
                HTLEFT
            } else if x > r.w - edge {
                HTRIGHT
            } else if y < edge {
                HTTOP
            } else if y > r.h - edge {
                HTBOTTOM
            } else if y < ui(28) {
                HTCAPTION
            } else {
                HTCLIENT
            } as _)
        }
        WM_EXITSIZEMOVE if watch && NORMAL.lock().unwrap().is_none() => {
            let unit = |n| n * 96 / ui(96);
            println!(
                "preview bounds [{},{},{},{}]",
                unit(r.x),
                unit(r.y),
                unit(r.w),
                // Without the strip: the next window adds its own.
                unit((r.h - STRIP.load(Ordering::Relaxed)).max(ui(208)))
            );
            Some(0)
        }
        WM_LBUTTONUP | WM_CLOSE => {
            let op = if m == WM_CLOSE {
                "hide"
            } else {
                action(hit(r, x, y))
            };
            match op {
                "hide" => {
                    if watch {
                        ShowWindow(h, SW_HIDE);
                        println!("preview hide")
                    } else {
                        ShowWindow(h, SW_SHOWMINNOACTIVE);
                    }
                }
                "zoom" => {
                    let mut normal = NORMAL.lock().unwrap();
                    let next = if let Some(stored) = normal.take() {
                        stored
                    } else {
                        let a = display::screens().into_iter().find(|s| s.primary)?.area;
                        *normal = Some(r);
                        let width = (a.w * 62 / 100).max(r.w);
                        let height = (width * 9 / 16 + ui(32) + wanted_strip()).min(a.h * 88 / 100);
                        Rect {
                            x: a.x + (a.w - width) / 2,
                            y: a.y + (a.h - height) / 2,
                            w: width,
                            h: height,
                        }
                    };
                    drop(normal);
                    SetWindowPos(
                        h,
                        HWND_TOPMOST,
                        next.x,
                        next.y,
                        next.w,
                        next.h,
                        SWP_NOACTIVATE,
                    );
                }
                "minimize" => {
                    ShowWindow(h, SW_SHOWMINNOACTIVE);
                }
                "" => {}
                a if watch => println!("preview {a}"),
                "stop" => hud::stop(),
                a => {
                    if let Some(label) = SESSION.get() {
                        let label = label.clone();
                        thread::spawn(move || {
                            let _ = ipc::send(json!({"command":a,"session":label}));
                        });
                    }
                }
            }
            Some(0)
        }
        _ => {
            let _ = w;
            None
        }
    }
}
unsafe fn label(dc: HDC, r: Rect, s: &str, c: u32, size: i32, center: bool) {
    let face = wide(if zh() {
        "Microsoft YaHei UI"
    } else {
        "Segoe UI"
    });
    let font = CreateFontW(
        -ui(size),
        0,
        0,
        0,
        if matches!(s, "工作屏" | "Work screen") {
            650
        } else {
            400
        },
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        face.as_ptr(),
    );
    let old = SelectObject(dc, font);
    SetTextColor(dc, c);
    SetBkMode(dc, TRANSPARENT as _);
    let mut box_ = RECT {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    };
    DrawTextW(
        dc,
        wide(s).as_ptr(),
        -1,
        &mut box_,
        DT_NOPREFIX
            | DT_SINGLELINE
            | DT_VCENTER
            | DT_END_ELLIPSIS
            | if center { DT_CENTER } else { 0 },
    );
    SelectObject(dc, old);
    DeleteObject(font);
}
pub fn paused() -> bool {
    PAUSED.load(Ordering::Relaxed)
}
pub fn toggle_pause() {
    if let Some(session) = SESSION.get() {
        let cmd = if paused() { "resume" } else { "pause" };
        thread::spawn(move || {
            let _ = ipc::send(json!({"session":session,"command":cmd}));
        });
    }
}
thread_local! {static HINT:std::cell::RefCell<(i32,Instant)>=std::cell::RefCell::new((-1,Instant::now()));}
unsafe fn fill(dc: HDC, r: Rect, c: u32) {
    let brush = CreateSolidBrush(c);
    FillRect(
        dc,
        &RECT {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        },
        brush,
    );
    DeleteObject(brush);
}
struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    rect: Rect,
    source: Option<Rect>,
    drawn: Instant,
    last: Option<input::Pt>,
    moving: bool,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}
thread_local! {static CANVAS:std::cell::RefCell<Option<Surface>>=const{std::cell::RefCell::new(None)};}
pub unsafe fn paint(
    dest: HDC,
    h: HWND,
    source: Option<display::Screen>,
    marker: Option<(input::Pt, bool, u64)>,
    damage: RECT,
) {
    let mut r = client(h as H);
    r.x = 0;
    r.y = 0;
    if !r.valid() {
        return;
    }
    CANVAS.with(|cache| {
        let mut cache = cache.borrow_mut();
        let bounds = source.as_ref().map(|s| s.b);
        let changed = cache
            .as_ref()
            .is_none_or(|old| old.rect != r || old.source != bounds);
        if changed {
            motion::reset_preview();
            let dc = CreateCompatibleDC(dest);
            let bmp = CreateCompatibleBitmap(dest, r.w, r.h);
            if bmp.is_null() || dc.is_null() {
                DeleteObject(bmp);
                DeleteDC(dc);
                return;
            }
            let old = SelectObject(dc, bmp);
            *cache = Some(Surface {
                dc,
                bmp,
                old,
                rect: r,
                source: bounds,
                drawn: Instant::now(),
                last: None,
                moving: false,
            });
        }
        let state = cache.as_mut().unwrap();
        let moving = marker.is_some_and(|m| m.1 || motion::sliding());
        let full = changed
            || !moving
            || !state.moving
            || state.drawn.elapsed().as_millis() >= 115
            || damage.right == 0;
        if full {
            render(state.dc, h, source, r, moving);
            state.drawn = Instant::now();
            BitBlt(dest, 0, 0, r.w, r.h, state.dc, 0, 0, SRCCOPY);
        } else if let Some((x, y)) = state.last {
            // Restore just the old hotspot. Keep the cursor out of the cached frame.
            let l = (x - 50).max(0);
            let top = (y - 50).max(0);
            BitBlt(
                dest,
                l,
                top,
                100.min(r.w - l),
                100.min(r.h - top),
                state.dc,
                l,
                top,
                SRCCOPY,
            );
        }
        state.moving = moving;
        state.last = None;
        if let (Some(b), Some((pt, held, press))) = (bounds, marker) {
            if !question().is_empty() || !b.contains(pt.0, pt.1) {
                return;
            }
            let bar = ui(28);
            let low = ui(5) + task_strip(r);
            let scale =
                ((r.w - ui(10)) as f64 / b.w as f64).min((r.h - bar - low) as f64 / b.h as f64);
            let x = (r.w - (scale * b.w as f64) as i32) / 2;
            let y = bar + (r.h - bar - low - (scale * b.h as f64) as i32) / 2;
            let tip = (
                x + ((pt.0 - b.x) as f64 * scale).round() as i32,
                y + ((pt.1 - b.y) as f64 * scale).round() as i32,
            );
            state.last = Some(motion::preview(dest, tip, held, press));
        }
    })
}
unsafe fn render(dc: HDC, h: HWND, source: Option<display::Screen>, r: Rect, moving: bool) {
    fill(dc, r, color(0));
    let bar = ui(28);
    if let Some(tint) = TINT.get() {
        let mut hdr = BITMAPINFO::default();
        hdr.bmiHeader.biSize = 40;
        hdr.bmiHeader.biWidth = 96;
        hdr.bmiHeader.biHeight = -1;
        hdr.bmiHeader.biPlanes = 1;
        hdr.bmiHeader.biBitCount = 32;
        StretchDIBits(
            dc,
            0,
            0,
            r.w,
            bar,
            0,
            0,
            96,
            1,
            tint.as_ptr().cast(),
            &hdr,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    let paused = PAUSED.load(Ordering::Relaxed);
    let cn = zh();
    let prefix = if cn { ui(93) } else { ui(126) };
    glyph::draw(dc, "monitor", color(1), ui(19), bar / 2);
    label(
        dc,
        Rect {
            x: ui(34),
            y: 0,
            w: prefix - ui(47),
            h: bar,
        },
        if cn { "工作屏" } else { "Work screen" },
        color(1),
        12,
        false,
    );
    glyph::draw(
        dc,
        "status",
        color(if paused { 6 } else { 5 }),
        prefix - ui(11),
        bar / 2,
    );
    let app = TITLE.lock().unwrap().clone();
    let status = if !question().is_empty() {
        if cn {
            "等待你操作"
        } else {
            "Waiting for you"
        }
    } else if paused {
        if cn { "已暂停" } else { "Paused" }
    } else {
        &app
    };
    let width = slot(r, count() - 1).x - prefix - ui(4);
    if width > ui(26) {
        label(
            dc,
            Rect {
                x: prefix,
                y: 0,
                w: width,
                h: bar,
            },
            status,
            color(if paused { 6 } else { 2 }),
            12,
            false,
        )
    }
    fill(
        dc,
        Rect {
            x: r.w - ui(119),
            y: ui(6),
            w: 1,
            h: bar - ui(12),
        },
        color(3),
    );
    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    ScreenToClient(h, &mut pt);
    let hover = hit(r, pt.x, pt.y);
    for i in 0..count() {
        let slot = slot(r, i);
        let op = action(i);
        if i == hover {
            let brush = CreateSolidBrush(color(4));
            let old = SelectObject(dc, brush);
            let pen = SelectObject(dc, GetStockObject(NULL_PEN));
            RoundRect(
                dc,
                slot.x + ui(1),
                ui(1),
                slot.x + slot.w - ui(1),
                slot.h - ui(1),
                ui(9),
                ui(9),
            );
            SelectObject(dc, pen);
            SelectObject(dc, old);
            DeleteObject(brush);
        }
        let name = if op == "zoom" && NORMAL.lock().unwrap().is_some() {
            "restore"
        } else {
            op
        };
        glyph::draw(
            dc,
            name,
            color(if op == "stop" || op == "hide" && i == hover {
                7
            } else {
                1
            }),
            slot.x + slot.w / 2,
            bar / 2,
        );
    }
    glyph::draw(dc, "grip", color(2), r.w - ui(12), r.h - ui(12));
    if !question().is_empty() {
        label(
            dc,
            Rect {
                x: ui(16),
                y: r.h / 2 - ui(33),
                w: r.w - ui(32),
                h: ui(48),
            },
            question(),
            color(1),
            14,
            true,
        );
        let button = Rect {
            x: r.w / 2 - ui(82),
            y: r.h / 2 + ui(19),
            w: ui(164),
            h: ui(32),
        };
        fill(dc, button, color(1));
        label(
            dc,
            button,
            if cn {
                "已完成，继续"
            } else {
                "Done, continue"
            },
            color(0),
            13,
            true,
        )
    } else if let Some(s) = source.filter(|s| {
        display::screens()
            .iter()
            .any(|d| d.name == s.name && d.b == s.b && !d.primary)
    }) {
        let b = s.b;
        let low = ui(5) + task_strip(r);
        let scale =
            ((r.w - ui(10)) as f64 / b.w as f64).min((r.h - bar - low) as f64 / b.h as f64);
        let (width, height) = ((scale * b.w as f64) as i32, (scale * b.h as f64) as i32);
        let x = (r.w - width) / 2;
        let y = bar + (r.h - bar - low - height) / 2;
        frame_cache::draw(
            dc,
            b,
            Rect {
                x,
                y,
                w: width,
                h: height,
            },
            moving,
        );
    }
    draw_tasks(dc, r, cn);
    HINT.with(|cell| {
        let mut hint = cell.borrow_mut();
        if hover != hint.0 {
            *hint = (hover, Instant::now());
        }
        if hover >= 0
            && hover < count()
            && hint.1.elapsed().as_millis() >= 310
            && input::hit((pt.x + rect(h as H).x, pt.y + rect(h as H).y)) == h as H
        {
            let names = match action(hover) {
                "hide" if !cfg!(feature = "hermes") => ("收起到任务栏", "Minimize to taskbar"),
                "hide" => ("隐藏预览", "Hide preview"),
                "minimize" => ("最小化到任务栏", "Minimize"),
                "stop" => ("停止电脑操作", "Stop computer use"),
                "takeback" => ("取回窗口并暂停", "Return and pause"),
                "pause" => ("暂停操作", "Pause"),
                "resume" => ("继续操作", "Resume"),
                _ if NORMAL.lock().unwrap().is_some() => ("还原", "Restore"),
                _ => ("放大", "Enlarge"),
            };
            let tip = if cn { names.0 } else { names.1 };
            let width = ui(tip.chars().count() as i32 * if cn { 14 } else { 8 } + 18);
            let box_ = Rect {
                x: (pt.x - width / 2).clamp(0, (r.w - width - ui(5)).max(0)),
                y: bar + ui(2),
                w: width,
                h: ui(25),
            };
            fill(dc, box_, color(1));
            label(dc, box_, tip, color(0), 12, true)
        }
    });
}
