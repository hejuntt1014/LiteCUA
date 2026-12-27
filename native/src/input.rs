use super::*;
use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
use windows_sys::Win32::UI::{Controls::*, Input::Pointer::*};
pub type Pt = (i32, i32);
/// Where a point of the agent's image lies in the target's own pixels.
#[derive(Clone, Copy)]
pub struct Scale {
    pub space: (i32, i32),
    pub target: (i32, i32),
    // 0..1000 on both axes, with 1000 on the last pixel.
    pub normalized: bool,
}
impl Scale {
    fn at(&self, p: (f64, f64)) -> (f64, f64) {
        let axis = |v: f64, space: i32, target: i32| {
            if self.normalized {
                let out = v * target as f64 / 1000.;
                if v <= 1000. { out.min(target as f64 - 1.) } else { out.max(target as f64) }
            } else if space == target {
                v
            } else {
                // The middle of a shrunk pixel is the middle of what it covers.
                (v + 0.5) * target as f64 / space as f64 - 0.5
            }
        };
        (
            axis(p.0, self.space.0, self.target.0),
            axis(p.1, self.space.1, self.target.1),
        )
    }
}
pub fn path(s: &str, scale: Option<Scale>) -> R<Vec<Vec<Pt>>> {
    let place = |x: f64, y: f64| scale.map_or((x, y), |s| s.at((x, y)));
    let mut paths = Vec::new();
    let mut total = 0;
    let mut out = vec![];
    let mut p = (0., 0.);
    let mut start = p;
    let dist = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0).hypot(b.1 - a.1);
    for seg in SimplifyingPathParser::from(s) {
        let (a, b, c) = match seg.map_err(|_| err("invalid_path"))? {
            MoveTo { x, y } => {
                let (x, y) = place(x, y);
                // Moveto lifts the pointer. An empty subpath has no input effect.
                if out.len() > 1 {
                    total += out.len();
                    paths.push(std::mem::take(&mut out));
                } else {
                    out.clear();
                }
                start = (x, y);
                p = start;
                out.push((x.round() as i32, y.round() as i32));
                continue;
            }
            LineTo { x, y } => {
                let to = place(x, y);
                (p, to, to)
            }
            ClosePath => (p, start, start),
            Quadratic { x1, y1, x, y } => {
                let ((x1, y1), (x, y)) = (place(x1, y1), place(x, y));
                (
                    ((p.0 + 2. * x1) / 3., (p.1 + 2. * y1) / 3.),
                    ((x + 2. * x1) / 3., (y + 2. * y1) / 3.),
                    (x, y),
                )
            }
            CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => (place(x1, y1), place(x2, y2), place(x, y)),
        };
        let n = ((dist(p, a) + dist(a, b) + dist(b, c)) / 4.).ceil() as usize;
        if n > 8192 || total + out.len() + n > 8192 {
            return Err(err("invalid_path"));
        }
        for i in 1..=n {
            let t = i as f64 / n as f64;
            let u = 1. - t;
            let at = |p: f64, a: f64, b: f64, c: f64| {
                (u * u * u * p + 3. * u * u * t * a + 3. * u * t * t * b + t * t * t * c).round()
                    as i32
            };
            let pt = (at(p.0, a.0, b.0, c.0), at(p.1, a.1, b.1, c.1));
            if out.last() != Some(&pt) {
                out.push(pt)
            }
        }
        p = c
    }
    if out.len() > 1 {
        paths.push(out);
    }
    if paths.is_empty() {
        return Err(err("invalid_path"));
    }
    Ok(paths)
}
pub fn points(q: &V, b: Rect, scale: Option<Scale>) -> R<Vec<Vec<Pt>>> {
    let mut pts = if q["action"] == "drag" {
        if !q["path"].is_string() {
            return fail("invalid_step_type", "Expected an SVG string for path.");
        }
        path(text(q, "path"), scale)?
    } else {
        let coord = |k: &str| {
            q[k].as_i64()
                .or_else(|| text(q, k).parse().ok())
                .and_then(|i| i32::try_from(i).ok())
                .ok_or_else(|| err("invalid_argument"))
        };
        let at = (coord("x")?, coord("y")?);
        vec![vec![scale.map_or(at, |s| {
            let p = s.at((at.0 as f64, at.1 as f64));
            // A negative input must stay outside.
            (p.0.round() as i32 + at.0.min(0), p.1.round() as i32 + at.1.min(0))
        })]]
    };
    for p in pts.iter_mut().flatten() {
        if p.0 < 0 || p.1 < 0 || p.0 >= b.w || p.1 >= b.h {
            return Err(err("outside_window"));
        }
        p.0 += b.x;
        p.1 += b.y
    }
    Ok(pts)
}
pub fn hit(p: Pt) -> H {
    unsafe { WindowFromPoint(POINT { x: p.0, y: p.1 }) as H }
}
pub fn packed(p: Pt) -> isize {
    ((p.0 & 65535) | ((p.1 & 65535) << 16)) as isize
}
pub fn local(h: H, p: Pt) -> isize {
    // Windows converts posted WM_MOUSE messages to the receiver's DPI.
    let b = client(h);
    packed((p.0 - b.x, p.1 - b.y))
}
fn caret_point(h: H, p: Pt) -> isize {
    let b = client(h);
    let a = logical(h, false);
    packed((
        (p.0 - b.x) * a.w / b.w.max(1),
        (p.1 - b.y) * a.h / b.h.max(1),
    ))
}
fn post(h: H, m: u32, w: usize, l: isize) -> R<()> {
    if unsafe { PostMessageW(h as HWND, m, w, l) } == 0 {
        Err(err("message_rejected"))
    } else {
        Ok(())
    }
}
pub fn is_edit(h: H) -> bool {
    let cls = class(h).to_ascii_lowercase();
    cls == "edit" || cls.starts_with("windowsforms10.edit.")
}
pub fn free_hands(extra: &[u16]) -> R<()> {
    if [1, 2, 4, 5, 6, 16, 17, 18, 91, 92]
        .into_iter()
        .chain(extra.iter().copied())
        .any(|k| unsafe { GetAsyncKeyState(k as i32) } < 0)
    {
        return fail(
            "input_busy",
            "A physical button or shortcut key is held. No foreground action was started.",
        );
    }
    Ok(())
}
// Marks our own key events, so our Escape is not taken for the user's stop.
pub const OURS: usize = 0x4c43_5541;
fn keyboard_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    let mut i = INPUT {
        r#type: INPUT_KEYBOARD,
        ..Default::default()
    };
    i.Anonymous.ki = KEYBDINPUT {
        dwExtraInfo: OURS,
        wVk: vk,
        wScan: scan,
        dwFlags: flags,
        ..Default::default()
    };
    i
}
// Send a complete chord in one system call. In the partial-acceptance case,
// release only the prefix that we actually pressed and have not released.
fn send_keys(keys: &[(u16, u16, u32)]) -> R<()> {
    unsafe {
        let mut batch = Vec::with_capacity(keys.len() * 2);
        for &(vk, c, f) in keys {
            batch.push(keyboard_input(vk, c, f))
        }
        for &(vk, c, f) in keys.iter().rev() {
            batch.push(keyboard_input(vk, c, f | KEYEVENTF_KEYUP))
        }
        let n = SendInput(batch.len() as u32, batch.as_ptr(), size_of::<INPUT>() as _) as usize;
        if n == batch.len() {
            return Ok(());
        }
        let remaining = n.min(batch.len().saturating_sub(n));
        for &(vk, c, f) in keys[..remaining].iter().rev() {
            let _ = send(keyboard_input(vk, c, f | KEYEVENTF_KEYUP));
        }
        Err(err("input_rejected"))
    }
}
fn extended(k: u16) -> bool {
    matches!(k, 33..=40 | 45 | 46 | 91 | 92)
}
// A posted WM_KEYDOWN does not update the receiver's keyboard state, so the
// app reads its shortcut modifiers as released. Sharing input state with the
// receiver's thread lets us mark the modifiers held only while the posted
// chord is processed, without moving focus or touching the physical keyboard.
struct SharedKeys {
    me: u32,
    thread: u32,
    wanted: Vec<usize>,
    mods: Vec<usize>,
}
impl SharedKeys {
    fn hold(child: H, mods: &[u16]) -> R<Self> {
        unsafe {
            let thread = GetWindowThreadProcessId(child as HWND, null_mut());
            let me = GetCurrentThreadId();
            if thread == 0 || AttachThreadInput(me, thread, 1) == 0 {
                return Err(err("input_rejected"));
            }
            let wanted = mods
                .iter()
                .flat_map(|&m| [m as usize, match m { 16 => 160, 17 => 162, _ => 164 }])
                .collect();
            let mut keys = Self { me, thread, wanted, mods: vec![] };
            keys.keep();
            Ok(keys)
        }
    }
    // When the person presses a shortcut key anywhere, Windows notes that this shared state is
    // stale and corrects it at the next key query, which would release our modifiers just as the
    // receiver asks about them. Ask first, so the correction is spent, and mark them after it.
    fn keep(&mut self) {
        unsafe {
            GetKeyState(17);
            let mut state = [0u8; 256];
            GetKeyboardState(state.as_mut_ptr());
            let lost: Vec<_> = self.wanted.iter().copied().filter(|&k| state[k] & 0x80 == 0).collect();
            if lost.is_empty() {
                return;
            }
            for k in lost {
                state[k] |= 0x80;
                if !self.mods.contains(&k) {
                    self.mods.push(k);
                }
            }
            SetKeyboardState(state.as_ptr());
        }
    }
}
impl Drop for SharedKeys {
    fn drop(&mut self) {
        unsafe {
            // Release only what we pressed; anything the person pressed meanwhile stays.
            let mut state = [0u8; 256];
            GetKeyboardState(state.as_mut_ptr());
            for &k in &self.mods {
                state[k] &= !0x80;
            }
            SetKeyboardState(state.as_ptr());
            AttachThreadInput(self.me, self.thread, 0);
        }
    }
}
// Wait until the receiver's thread takes messages again. A sent message is handled the next
// time it reads its queue, so twice in a row, a moment apart, means the posted keys before
// them have been read too. A hung window gives up after the timeout and the chord goes on.
fn drained(child: H) {
    for _ in 0..2 {
        let mut out = 0;
        unsafe {
            SendMessageTimeoutW(child as HWND, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 5000, &mut out);
        }
        sleep(30);
    }
}
// Wait until the receiver has read the posted keys, with the modifiers still held. A busy thread
// answers sent messages from inside its own calls, so an answer alone proves nothing. Windows
// asks for a repaint only once no posted message is left, so a repainted pixel does.
// A window that never repaints gives up after a while and the chord goes on.
fn caught(child: H, shared: &mut SharedKeys) {
    let started = Instant::now();
    let pixel = RECT { left: 0, top: 0, right: 1, bottom: 1 };
    for _ in 0..2 {
        unsafe {
            InvalidateRect(child as HWND, &pixel, 0);
            while GetUpdateRect(child as HWND, null_mut(), 0) != 0 && started.elapsed() < Duration::from_secs(4) {
                shared.keep();
                // The receiver may be reading our clipboard content, which this thread serves.
                let mut msg: MSG = std::mem::zeroed();
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
                MsgWaitForMultipleObjects(0, null(), 0, 5, QS_SENDMESSAGE);
            }
        }
    }
}
// Returns whether the receiver went away while handling the keys.
fn message_chord(child: H, h: H, mods: &[u16], key: u16, stamp: &binding::Tag, attempted: &mut bool) -> R<bool> {
    // A shortcut the person is physically holding would mix into ours.
    if [16, 17, 18, 91, 92].iter().any(|&k| unsafe { GetAsyncKeyState(k) } < 0) {
        return fail("input_busy", "A shortcut key is held. No input was sent.");
    }
    let alt = mods.contains(&18);
    let (down, up) = if alt { (WM_SYSKEYDOWN, WM_SYSKEYUP) } else { (WM_KEYDOWN, WM_KEYUP) };
    let lp = |k: u16, release: bool| {
        let base = 1
            | ((unsafe { MapVirtualKeyW(k as _, 0) } as isize) << 16)
            | if extended(k) { 1 << 24 } else { 0 }
            | if alt { 1 << 29 } else { 0 };
        if release { base | 0xc0000000 } else { base }
    };
    let mut shared = SharedKeys::hold(child, mods)?;
    *attempted = true;
    for &m in mods {
        post(child, down, m as _, lp(m, false))?;
    }
    post(child, down, key as _, lp(key, false))?;
    // The receiver reads the shared state when it handles the key, not when we post it.
    // A receiver still busy with an earlier click handles the key late; released modifiers
    // would then turn Ctrl+V into a typed "v". Keep them held until it is back in its loop.
    caught(child, &mut shared);
    drained(child);
    sleep(150);
    // The shortcut may have closed or replaced the receiver, which is its success.
    if !stamp.live() || root(child) != h {
        return Ok(true);
    }
    for (i, &k) in [key].iter().chain(mods.iter().rev()).enumerate() {
        if let Err(e) = post(child, up, k as _, lp(k, true)) {
            if i > 0 || !stamp.live() {
                return Ok(true);
            }
            return Err(e);
        }
    }
    drained(child);
    sleep(100);
    Ok(!stamp.live())
}
// The child that takes posted keys when Windows reports no focused control.
// Chromium keeps focus on its top-level window, which drops posted keys.
fn key_surface(h: H) -> H {
    unsafe extern "system" fn look(w: HWND, l: LPARAM) -> i32 {
        let best = &mut *(l as *mut (H, i64));
        let b = client(w as H);
        let size = b.w as i64 * b.h as i64;
        if class(w as H) == "Chrome_RenderWidgetHostHWND"
            && unsafe { IsWindowVisible(w) } != 0
            && size > best.1
        {
            *best = (w as H, size);
        }
        1
    }
    // The callback reads this exact type, so it must not be inferred.
    let mut best: (H, i64) = (0, 0);
    unsafe { EnumChildWindows(h as HWND, Some(look), &mut best as *mut _ as _) };
    if best.0 != 0 { best.0 } else { content(h) }
}
fn key_child(h: H, clicked: H, posted: bool) -> R<H> {
    binding::available(h)?;
    let mut focused = binding::gui(h)?.hwndFocus as H;
    // A fresh click inside this window still names the recipient.
    if clicked != 0 && binding::sibling_focus(h, focused) {
        focused = 0;
    }
    // WinUI keeps focus on a hidden input window of its own.
    if focused != 0
        && (!belongs(h, focused) || unsafe { IsWindowEnabled(focused as HWND) } == 0)
    {
        return Err(err("focus_elsewhere"));
    }
    if clicked != 0 {
        if !belongs(h, clicked) || !binding::enabled(clicked) {
            return Err(err("target_changed"));
        }
        if focused != 0 && focused != h && focused != clicked && !is_edit(clicked) {
            // A composition surface hands focus to its own input site.
            if pointer_surface(clicked) {
                return Ok(focused);
            }
            return Err(err("focus_elsewhere"));
        }
        return Ok(clicked);
    }
    Ok(if focused != 0 && focused != h {
        focused
    } else if posted {
        key_surface(h)
    } else {
        h
    })
}
// A menu or popup that the target itself opened holds the keyboard. Escape
// goes to it, since nothing else can close it from the background.
fn open_popup(h: H, q: &V) -> Option<H> {
    if q["action"] != "key"
        || q["via"] == "foreground"
        || !matches!(text(q, "key").to_ascii_lowercase().as_str(), "esc" | "escape")
    {
        return None;
    }
    let f = binding::gui(h).ok()?.hwndFocus as H;
    let top = root(f);
    (f != 0
        && top != h
        && pid(top) == pid(h)
        && unsafe {
            GetAncestor(top as HWND, GA_ROOTOWNER) as H == h
                && GetWindowLongW(top as HWND, GWL_STYLE) as u32 & (WS_POPUP | WS_CAPTION) == WS_POPUP
        })
    .then_some(f)
}
pub fn keyboard(h: H, q: &V, clicked: H, attempted: &mut bool, guard: impl Fn() -> R<()>) -> R {
    let physical = q["via"] == "foreground";
    if let Some(menu) = open_popup(h, q) {
        guard()?;
        *attempted = true;
        for (m, l) in [(WM_KEYDOWN, 0x10001), (WM_KEYUP, 0xc0010001u32 as i32 as isize)] {
            let _ = post(menu, m, 27, l);
        }
        sleep(150);
        return Ok(json!({"ok":true,"route":"window_message","effect":"unverified","recipient":menu}));
    }
    let child = key_child(h, if physical { 0 } else { clicked }, !physical)?;
    if !physical && class(child) == "Windows.UI.Core.CoreWindow" {
        return Err(err("surface_unsupported"));
    }
    if !physical
        && class(child) == "ConsoleWindowClass"
        && (q["action"] == "paste" || text(q, "key").len() > 1 && keys(text(q, "key"))?.len() > 1)
    {
        return Err(err("console_keys"));
    }
    let stamp = binding::Tag::bind(child)?;
    let verify = || -> R<()> {
        guard()?;
        if physical && fg() != h {
            return Err(err("not_foreground"));
        }
        if !stamp.live() || key_child(h, if physical { 0 } else { clicked }, !physical)? != child {
            return Err(err("target_changed"));
        }
        Ok(())
    };
    // Enter, Escape, F5 or Ctrl+W may close or replace the window that took them.
    // The keys were delivered, so that is an outcome and not a failure.
    let left = |r: R<()>| match r {
        Err(e) if e["code"] == "target_changed" => Ok(true),
        r => r.map(|_| false),
    };
    let mut gone = false;
    let mut restored = None;
    if q["action"] == "type" {
        let s = text(q, "text");
        if s.is_empty() || s.len() > 16384 || s.contains('\0') {
            return Err(err("invalid_value"));
        }
        if !physical && clicked == 0 && q["via"] != "message" {
            return Err(err("unknown_field"));
        }
        // A page drops a lone return character. Shift+Enter breaks the line there
        // without sending the message in a chat box, but each one takes a moment.
        let page = !physical && class(child) == "Chrome_RenderWidgetHostHWND";
        if page && s.lines().count() > 20 {
            return Err(err("too_many_lines"));
        }
        let mut after_return = false;
        for ch in s.chars() {
            // An Enter keystroke arrives as a carriage return. Editors ignore a bare line feed.
            let newline = matches!(ch, '\r' | '\n');
            if ch == '\n' && after_return {
                after_return = false;
                continue;
            }
            after_return = ch == '\r';
            let ch = if newline { '\r' } else { ch };
            verify()?;
            if newline && page {
                drained(child);
                message_chord(child, h, &[16], 13, &stamp, attempted)?;
                continue;
            }
            if physical {
                free_hands(&[])?
            }
            *attempted = true;
            for &c in ch.encode_utf16(&mut [0; 2]).iter() {
                if physical {
                    send_keys(&[(0, c, KEYEVENTF_UNICODE)])?
                } else {
                    post(child, WM_CHAR, c as _, 1)?
                }
            }
        }
    } else {
        let paste = q["action"] == "paste";
        let keys = if paste { vec![17, 86] } else { keys(text(q, "key"))? };
        let mut lent = if paste {
            Some(clipboard::Borrow::put(&clipboard::Content::from(q)?, h)?)
        } else {
            None
        };
        // Holding a key down: every press checks the target, so a stop or a change ends it.
        let times = num(q, "repeat").max(1);
        for n in 0..times {
            if gone {
                break;
            }
            if n > 0 {
                sleep(12);
            }
            if !physical && keys.len() > 1 {
                let (key, mods) = keys.split_last().unwrap();
                if mods.iter().any(|m| !matches!(m, 16 | 17 | 18)) || matches!(key, 16 | 17 | 18) {
                    return Err(err("foreground_required"));
                }
                verify()?;
                if let Some(l) = lent.as_mut() {
                    l.sent()
                }
                match message_chord(child, h, mods, *key, &stamp, attempted) {
                    Ok(v) => gone = v,
                    Err(e) => {
                        if !*attempted && let Some(l) = lent.as_mut() {
                            l.unsent()
                        }
                        return Err(e);
                    }
                }
                if !gone {
                    gone = left(guard())?;
                }
            } else if physical {
                verify()?;
                let chord: Vec<_> = keys
                    .iter()
                    .map(|&k| {
                        (
                            k,
                            0,
                            if extended(k) {
                                KEYEVENTF_EXTENDEDKEY
                            } else {
                                0
                            },
                        )
                    })
                    .collect();
                free_hands(&keys)?;
                *attempted = true;
                if let Some(l) = lent.as_mut() {
                    l.sent()
                }
                send_keys(&chord)?;
            } else {
                verify()?;
                let k = keys[0];
                let lp = 1
                    | ((unsafe { MapVirtualKeyW(k as _, 0) } as isize) << 16)
                    | if extended(k) { 1 << 24 } else { 0 };
                post(child, WM_KEYDOWN, k as _, lp)?;
                *attempted = true;
                sleep(if times > 1 { 12 } else { 35 });
                gone = !stamp.live() || root(child) != h;
                if !gone && let Err(e) = post(child, WM_KEYUP, k as _, lp | 0xc0000000) {
                    if stamp.live() {
                        return Err(e);
                    }
                    gone = true;
                }
                if !gone {
                    gone = left(guard())?;
                }
            }
        }
        if times > 1 && !physical && !gone {
            drained(child);
        }
        if let Some(lent) = lent {
            restored = Some(lent.finish()?);
        }
    }
    sleep(115);
    let mut reply =
        json!({"ok":true,"route":if physical{"foreground"}else{"window_message"},"effect":"unverified"});
    if let Some(back) = restored {
        let back: clipboard::Returned = back;
        // false: the person copied something new while we pasted, or the target never read ours.
        reply["clipboard_restored"] = json!(back.restored);
        if !back.read {
            let mut e = err("paste_not_read");
            e["route"] = reply["route"].clone();
            e["clipboard_read"] = json!(false);
            e["clipboard_restored"] = json!(back.restored);
            if !back.restored {
                e["message"] = json!("The application did not read the clipboard in time. Check its content before retrying. The user's clipboard returns once the application recovers, unless they copied something new.");
            }
            return Err(e);
        }
    }
    if gone {
        reply["recipient_closed"] = json!(true);
    }
    Ok(reply)
}
// The key that types this character without Shift on the current layout.
fn symbol(c: u8) -> R<u16> {
    let c = if c == b'+' { b'=' } else { c };
    let k = unsafe { VkKeyScanW(c as u16) };
    if k == -1 || k >> 8 != 0 {
        return Err(err("invalid_key"));
    }
    Ok(k as u16)
}
pub fn keys(s: &str) -> R<Vec<u16>> {
    let mut v = vec![];
    let parts = s.split('+').collect::<Vec<_>>();
    for (i, k) in parts.iter().enumerate() {
        let key = match k.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => 17,
            "alt" => 18,
            "shift" => 16,
            "enter" | "return" => 13,
            "backspace" => 8,
            "tab" => 9,
            "esc" | "escape" => 27,
            "space" => 32,
            "pageup" | "page_up" | "page up" => 33,
            "pagedown" | "page_down" | "page down" => 34,
            "end" => 35,
            "home" => 36,
            "left" | "arrowleft" => 37,
            "up" | "arrowup" => 38,
            "right" | "arrowright" => 39,
            "down" | "arrowdown" => 40,
            "delete" | "del" => 46,
            "insert" | "ins" => 45,
            "win" | "windows" | "meta" | "super" => 91,
            "plus" => return symbol(b'+').map(|k| v.into_iter().chain([k]).collect()),
            s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
                s.as_bytes()[0].to_ascii_uppercase() as u16
            }
            s if s.starts_with('f') => {
                s[1..]
                    .parse::<u16>()
                    .ok()
                    .filter(|x| (1..=12).contains(x))
                    .ok_or_else(|| err("invalid_key"))?
                    + 111
            }
            s if s.len() == 1 && s.as_bytes()[0].is_ascii_punctuation() => symbol(s.as_bytes()[0])?,
            _ => return Err(err("invalid_key")),
        };
        let modifier = matches!(key, 16..=18 | 91);
        // Win alone opens Start. Other modifiers mean nothing on their own.
        if (i + 1 < parts.len()) != modifier && !(key == 91 && parts.len() == 1) || v.contains(&key) {
            return Err(err("invalid_key"));
        }
        v.push(key)
    }
    Ok(v)
}
fn send(i: INPUT) -> R<()> {
    if unsafe { SendInput(1, &i, size_of::<INPUT>() as i32) } != 1 {
        Err(err("input_rejected"))
    } else {
        Ok(())
    }
}
pub fn cursor() -> R<Pt> {
    unsafe {
        let mut pt = POINT::default();
        if GetPhysicalCursorPos(&mut pt) == 0 {
            return Err(err("pointer_unavailable"));
        }
        Ok((pt.x, pt.y))
    }
}
pub fn stamp() -> Option<u32> {
    let mut l = LASTINPUTINFO {
        cbSize: 8,
        dwTime: 0,
    };
    (unsafe { GetLastInputInfo(&mut l) } != 0).then_some(l.dwTime)
}
struct Borrow {
    origin: Pt,
    latest: Pt,
    time: Option<u32>,
    restore: bool,
}
impl Borrow {
    fn check(&mut self) -> R<()> {
        if cursor()? != self.latest {
            self.restore = false;
            return Err(err("pointer_changed"));
        }
        if self.time.is_none() || stamp() != self.time {
            self.restore = false
        }
        Ok(())
    }
    fn mouse(&mut self, p: Pt, flags: u32, delta: i32) -> R<()> {
        unsafe {
            let mut i = INPUT::default();
            let mut m = MOUSEINPUT {
                dwFlags: flags,
                mouseData: delta as _,
                time: GetTickCount(),
                ..Default::default()
            };
            if flags & MOUSEEVENTF_MOVE != 0 {
                m.dwFlags |= MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
                let pos = |x: i32, left: i32, width: i32| {
                    (((x - GetSystemMetrics(left)) as i64 * 65536 + 32768)
                        / GetSystemMetrics(width).max(1) as i64) as i32
                };
                m.dx = pos(p.0, SM_XVIRTUALSCREEN, SM_CXVIRTUALSCREEN);
                m.dy = pos(p.1, SM_YVIRTUALSCREEN, SM_CYVIRTUALSCREEN);
            }
            i.Anonymous.mi = m;
            send(i)?;
            self.latest = p;
            self.time = Some(m.time);
            Ok(())
        }
    }
    fn finish(&mut self) -> &'static str {
        unsafe {
            let mut clip = RECT::default();
            let (x, y) = self.origin;
            if self.restore
                && self.check().is_ok()
                && self.restore
                && [1, 2, 4, 5, 6].iter().all(|k| GetAsyncKeyState(*k) >= 0)
                && GetClipCursor(&mut clip) != 0
                && Rect::from(clip).contains(x, y)
                && screens_contain(x, y)
                && self.check().is_ok()
                && self.restore
                && SetPhysicalCursorPos(x, y) != 0
            {
                return "restored";
            }
            "left_in_place"
        }
    }
}
fn screens_contain(x: i32, y: i32) -> bool {
    display::screens().iter().any(|s| s.b.contains(x, y))
}
// Composition surfaces read pointer input and ignore posted mouse messages:
// WinUI 3 islands and the UWP content window.
pub fn web_view(h: H) -> bool {
    let w = key_surface(h);
    w != h && class(w) == "Chrome_RenderWidgetHostHWND"
}
// A child that is a whole page or canvas rather than one control in a form.
pub fn whole_surface(h: H) -> bool {
    pointer_surface(h) || root(h) == h || class(h) == "Chrome_RenderWidgetHostHWND"
}
pub fn pointer_surface(h: H) -> bool {
    matches!(
        class(h).as_str(),
        "Microsoft.UI.Content.DesktopChildSiteBridge" | "Windows.UI.Core.CoreWindow"
    )
}
pub fn gesture(
    h: H,
    pts: &[Pt],
    q: &V,
    work: bool,
    shared: bool,
    menu: bool,
    attempted: &mut bool,
    check: impl Fn() -> R<()>,
) -> R {
    unsafe {
        let op = text(q, "action");
        let p = pts[0];
        let dest = hit(p);
        if !belongs(h, dest) {
            return Err(err("occluded"));
        }
        binding::available(dest)?;
        check()?;
        for &point in &pts[1..] {
            if hit(point) != dest {
                return fail(
                    "target_changed",
                    "Path crosses another control. No button was pressed.",
                );
            }
        }
        let receiver = binding::Tag::bind(dest)?;
        let physical = q["via"] == "foreground";
        let pen = q["via"] == "pen";
        if physical && (work || fg() != h) {
            return Err(err("not_foreground"));
        }
        if pen && (!work || !matches!(op, "click" | "drag")) {
            return Err(err("pen_unavailable"));
        }
        let delta = num(q, "steps");
        if op == "scroll" && (!(-50..=50).contains(&delta) || delta == 0) {
            return Err(err("invalid_steps"));
        }
        let middle = op == "middle_click";
        let right = op == "right_click";
        let down = if middle {
            WM_MBUTTONDOWN
        } else if right {
            WM_RBUTTONDOWN
        } else {
            WM_LBUTTONDOWN
        };
        let up = down + 1;
        let press = if middle {
            MOUSEEVENTF_MIDDLEDOWN
        } else if right {
            MOUSEEVENTF_RIGHTDOWN
        } else {
            MOUSEEVENTF_LEFTDOWN
        };
        let release = if middle {
            MOUSEEVENTF_MIDDLEUP
        } else if right {
            MOUSEEVENTF_RIGHTUP
        } else {
            MOUSEEVENTF_LEFTUP
        };
        let panel = flag(q, "gesture-panel");
        let contact = work
            && matches!(op, "click" | "drag")
            && matches!(text(q, "via"), "" | "auto")
            && (pointer_surface(dest) || panel);
        if panel
            && (!work
                || op != "drag"
                || !contact
                || !flag(q, "motion-stats")
                || cfg!(feature = "hermes"))
        {
            return Err(err("unsupported_panel"));
        }
        let assist = pad::Assist::prepare(q, contact, &check)?;
        let stats = observation::Gesture::new(
            dest,
            work,
            flag(q, "motion-stats") || flag(q, "gesture-panel"),
            menu && op == "click",
        )?;
        let validate = |pos| {
            check()?;
            // Activation alone does not invalidate a targeted pointer. Physical
            // input still requires the foreground, and every point must hit
            // the original recipient even if another window just appeared.
            if let Some(a) = &assist {
                a.guard()?
            }
            if !receiver.live() || hit(pos) != dest || physical && fg() != h {
                return Err(err("target_changed"));
            }
            stats.sample()?;
            Ok(())
        };
        let show = |pos, held| {
            if !flag(q, "no_marker") && (!shared || work) {
                hud::mark(pos, held, work)
            }
        };
        let mut recovery = V::Null;
        if work {
            show(p, false);
        }
        let route = if contact {
            contact::draw(pts, validate, attempted, panel)?;
            "work_contact"
        } else if pen {
            let dev = CreateSyntheticPointerDevice(3, 1, 3);
            if dev.is_null() {
                return Err(err("pen_unavailable"));
            }
            let locator = hud::Locator::begin(false);
            let style = GetWindowLongW(h as HWND, GWL_EXSTYLE);
            let changed = style as u32 & WS_EX_NOACTIVATE == 0;
            if changed {
                SetWindowLongW(h as HWND, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as i32);
            }
            let inject = |pos: Pt, flags| {
                let mut packet = POINTER_TYPE_INFO::default();
                packet.r#type = 3;
                let pen = &mut packet.Anonymous.penInfo;
                pen.pointerInfo.pointerType = 3;
                pen.pointerInfo.pointerFlags = flags;
                pen.pointerInfo.ptPixelLocation = POINT { x: pos.0, y: pos.1 };
                pen.pressure = 512;
                if InjectSyntheticPointerInput(dev, &packet, 1) == 0 {
                    Err(sys(io::Error::last_os_error()))
                } else {
                    Ok(())
                }
            };
            let mut last = None;
            let result: R<()> = (|| {
                for &pt in pts {
                    validate(pt)?;
                    *attempted = true;
                    inject(pt, if last.is_none() { 0x10006 } else { 0x20006 })?;
                    last = Some(pt);
                    show(pt, true);
                    sleep(5)
                }
                Ok(())
            })();
            let end = last.map(|pt| inject(pt, 0x40000)).transpose();
            DestroySyntheticPointerDevice(dev);
            if changed && IsWindow(h as HWND) != 0 {
                SetWindowLongW(
                    h as HWND,
                    GWL_EXSTYLE,
                    GetWindowLongW(h as HWND, GWL_EXSTYLE) & !(WS_EX_NOACTIVATE as i32),
                );
            }
            if let Some(pt) = last {
                recovery = json!(locator.finish_pen(pt))
            }
            result?;
            end?;
            "work_pen"
        } else if physical {
            free_hands(&[])?;
            // Consecutive presses at the same origin otherwise turn the second drag
            // into WM_LBUTTONDBLCLK, so some apps never see its button-down.
            static LAST: std::sync::Mutex<Option<(Pt, Instant)>> = std::sync::Mutex::new(None);
            if op == "drag" {
                let previous = *LAST.lock().unwrap();
                if let Some((point, t)) = previous {
                    let origin = cursor()?;
                    while (point.0 - p.0).abs() < GetSystemMetrics(SM_CXDOUBLECLK)
                        && (point.1 - p.1).abs() < GetSystemMetrics(SM_CYDOUBLECLK)
                        && t.elapsed().as_millis() <= GetDoubleClickTime() as u128
                    {
                        validate(p)?;
                        if cursor()? != origin {
                            return Err(err("pointer_changed"));
                        }
                        sleep(10)
                    }
                }
            }
            let origin = cursor()?;
            let mut mouse = Borrow {
                origin,
                latest: origin,
                time: stamp(),
                restore: !shared,
            };
            validate(p)?;
            mouse.check()?;
            free_hands(&[])?;
            *attempted = true;
            mouse.mouse(p, MOUSEEVENTF_MOVE, 0)?;
            let r: R<()> = (|| {
                sleep(15);
                validate(p)?;
                mouse.check()?;
                free_hands(&[])?;
                match op {
                    "scroll" => mouse.mouse(
                        p,
                        if flag(q, "horizontal") {
                            MOUSEEVENTF_HWHEEL
                        } else {
                            MOUSEEVENTF_WHEEL
                        },
                        delta as i32 * 120,
                    )?,
                    "hover" => {}
                    _ => {
                        for _ in 0..if op == "double_click" { 2 } else { 1 } {
                            validate(p)?;
                            free_hands(&[])?;
                            mouse.check()?;
                            mouse.mouse(p, press, 0)?;
                            *LAST.lock().unwrap() = Some((p, Instant::now()));
                            show(p, true);
                            let drag: R<()> = (|| {
                                for &pt in &pts[1..] {
                                    sleep(5);
                                    validate(pt)?;
                                    mouse.check()?;
                                    mouse.mouse(pt, MOUSEEVENTF_MOVE, 0)?;
                                    show(pt, true)
                                }
                                Ok(())
                            })();
                            let end = mouse.mouse(mouse.latest, release, 0);
                            drag?;
                            end?;
                            sleep(20)
                        }
                    }
                }
                Ok(())
            })();
            recovery = json!(if shared {
                "shared"
            } else if op == "hover" {
                thread::spawn(move || {
                    sleep(1400);
                    mouse.finish();
                });
                "deferred"
            } else {
                mouse.finish()
            });
            r?;
            "foreground"
        } else {
            validate(p)?;
            *attempted = true;
            match op {
                "scroll" => post(
                    dest,
                    if flag(q, "horizontal") {
                        WM_MOUSEHWHEEL
                    } else {
                        WM_MOUSEWHEEL
                    },
                    ((delta as i32 * 120) as u16 as usize) << 16,
                    packed(p),
                )?,
                "hover" => post(dest, WM_MOUSEMOVE, 0, local(dest, p))?,
                "click" if is_edit(dest) => {
                    let mut val = 0;
                    if SendMessageTimeoutW(
                        dest as HWND,
                        0xd7,
                        0,
                        caret_point(dest, p),
                        0x23,
                        2000,
                        &mut val,
                    ) == 0
                    {
                        return Err(err("edit_timeout"));
                    }
                    let index = val & 0xffff;
                    post(dest, 0xb1, index, index as _)?;
                }
                _ => {
                    let mut last = p;
                    // Arm Qt's enter/leave tracking in the same message burst as
                    // the press. A separate hover can expire before the down.
                    if work && matches!(op, "drag" | "click") {
                        post(dest, WM_MOUSEMOVE, 0, local(dest, p))?;
                    }
                    post(
                        dest,
                        down,
                        if middle {
                            16
                        } else if right {
                            2
                        } else {
                            1
                        },
                        local(dest, p),
                    )?;
                    show(p, true);
                    if work && pts.len() == 1 {
                        sleep(28);
                    }
                    let drag: R<()> = (|| {
                        for &pt in &pts[1..] {
                            validate(pt)?;
                            post(dest, WM_MOUSEMOVE, 1, local(dest, pt))?;
                            last = pt;
                            show(pt, true);
                            sleep(4);
                        }
                        Ok(())
                    })();
                    let end = if receiver.live() && root(dest) == h {
                        post(dest, up, 0, local(dest, last))
                    } else {
                        Err(err("target_changed"))
                    };
                    drag?;
                    end?;
                    if op == "double_click" {
                        validate(p)?;
                        post(dest, WM_LBUTTONDBLCLK, 1, local(dest, p))?;
                        post(dest, WM_LBUTTONUP, 0, local(dest, p))?
                    }
                }
            }
            "window_message"
        };
        show(*pts.last().unwrap(), false);
        if contact {
            stats.settle()
        } else {
            sleep(85)
        }
        let mut report = stats.report();
        if let Some(a) = assist {
            let stalled = a.stall_ms();
            if stalled != 0 {
                report["touchpad_stalled"] = json!(true);
                report["touchpad_stall_ms"] = json!(stalled);
            }
            let data = a.finish(&check)?;
            if flag(q, "motion-stats") {
                report["touchpad"] = data
            }
        }
        // An open classic menu holds the mouse until it closes. The next step picks from it.
        let menu = flag(q, "_menu")
            && binding::gui(dest).is_ok_and(|g| g.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE) != 0);
        if report["capture_still_held"] == true
            && !menu
            && matches!(
                op,
                "drag" | "click" | "double_click" | "right_click" | "middle_click"
            )
        {
            let mut e = err("capture_still_held");
            e["input"] = report;
            return Err(e);
        }
        Ok(
            json!({"ok":true,"route":route,"effect":"unverified","pointer_recovery":recovery,"recipient":dest,"input":report}),
        )
    }
}
