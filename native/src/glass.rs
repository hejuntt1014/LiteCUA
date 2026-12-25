use super::*;
pub unsafe fn install(h: HWND, hotkey: bool) {
    let r = client(h as H);
    paint(null_mut(), h, r, hotkey);
    ShowWindow(h, SW_SHOWNOACTIVATE);
}
fn mix(a: u32, b: u32, f: f32) -> u32 {
    let f = f.clamp(0., 1.);
    let c = |shift: u32| {
        ((((a >> shift) & 255) as f32 * (1. - f) + ((b >> shift) & 255) as f32 * f).round() as u32)
            << shift
    };
    c(0) | c(8) | c(16)
}
fn edge(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let dx = (x - w * 0.5).abs() - (w * 0.5 - r);
    let dy = (y - h * 0.5).abs() - (h * 0.5 - r);
    r - dx.max(0.).hypot(dy.max(0.)) - dx.max(dy).min(0.)
}
fn premultiply(rgb: u32, a: u32) -> u32 {
    let part = |s: u32| ((((rgb >> s) & 255) * a + 127) / 255) << s;
    a << 24 | part(0) | part(8) | part(16)
}
pub unsafe fn paint(dest: HDC, window: HWND, r: Rect, hotkey: bool) {
    if !r.valid() {
        return;
    }
    let dc = CreateCompatibleDC(dest);
    let mut hdr = BITMAPINFO::default();
    hdr.bmiHeader.biSize = 40;
    hdr.bmiHeader.biWidth = r.w;
    hdr.bmiHeader.biHeight = -r.h;
    hdr.bmiHeader.biPlanes = 1;
    hdr.bmiHeader.biBitCount = 32;
    let mut ptr = null_mut();
    let bitmap = CreateDIBSection(dc, &hdr, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
    if bitmap.is_null() || dc.is_null() {
        DeleteDC(dc);
        DeleteObject(bitmap);
        return;
    }
    let old = SelectObject(dc, bitmap);
    let pixels = std::slice::from_raw_parts_mut(ptr.cast::<u32>(), (r.w * r.h) as usize);
    pixels.fill(0);
    let cn = hud::windows_language();
    let paused = chrome::paused();
    let msg = match (cn, paused) {
        (true, true) => "LiteCUA 已暂停 · 继续",
        (true, false) => "LiteCUA 正在控制电脑",
        (false, true) => "LiteCUA paused · Resume",
        _ => "LiteCUA is in control",
    };
    let s = r.h as f32 / 32.;
    let unit = |v: f32| (v * s).round() as i32;
    let divider = r.w - unit(if hotkey { 89. } else { 50. });
    let key = divider + unit(6.);
    // Preserve glyph antialiasing on a premultiplied-alpha surface.
    let label = |text: &str, l: i32, right: i32, size: f32, bold: bool| {
        let face = if cn { "Microsoft YaHei UI" } else { "Segoe UI" };
        let font = CreateFontW(
            -unit(size),
            0,
            0,
            0,
            if bold { 600 } else { 400 },
            0,
            0,
            0,
            1,
            0,
            0,
            4,
            0,
            wide(face).as_ptr(),
        );
        let prev = SelectObject(dc, font);
        SetTextColor(dc, 0xffffff);
        SetBkMode(dc, TRANSPARENT as _);
        let mut bounds = RECT {
            left: l,
            top: 0,
            right,
            bottom: r.h,
        };
        DrawTextW(
            dc,
            wide(text).as_ptr(),
            -1,
            &mut bounds,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(dc, prev);
        DeleteObject(font);
    };
    label(msg, unit(23.), divider - unit(3.), 12., false);
    if hotkey {
        label("Esc ×2", key, key + unit(39.), 10.2, false);
    }
    label(
        if cn { "停止" } else { "Stop" },
        if hotkey { key + unit(42.) } else { key - 3 },
        r.w - unit(10.),
        12.,
        false,
    );
    GdiFlush();
    let mut mouse = POINT::default();
    GetCursorPos(&mut mouse);
    ScreenToClient(window, &mut mouse);
    let hover = mouse.x > divider && mouse.x < r.w && mouse.y >= 0 && mouse.y < r.h;
    let (width, height) = (r.w as f32, r.h as f32);
    let face = chrome::rgb(0);
    let ink = chrome::rgb(1);
    let border = chrome::rgb(3);
    let state = chrome::rgb(if paused { 6 } else { 5 });
    let stop = chrome::rgb(7);
    for j in 0..r.h {
        for i in 0..r.w {
            let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
            let d = edge(x, y, width, height, 6.0 * s);
            let cover = (d + 0.5).clamp(0., 1.);
            let mut c = mix(face, border, (1.4 - d).clamp(0., 1.));
            let radius = (x - 14.0 * s).hypot(y - 16.0 * s);
            let dot = (3.2 * s + 0.5 - radius).clamp(0., 1.);
            c = mix(c, state, dot);
            if hotkey {
                let k = edge(x - key as f32, y - 7.25 * s, 39. * s, 17.5 * s, 4. * s);
                c = mix(
                    c,
                    ink,
                    (k + 0.5).clamp(0., 1.) * if hover { 0.15 } else { 0.075 },
                )
            }
            let pixel = &mut pixels[(j * r.w + i) as usize];
            let mask = (*pixel & 255) as f32 / 255.;
            let fg = if i > key + unit(if hotkey { 40. } else { 0. }) {
                if hover { stop } else { mix(stop, ink, 0.16) }
            } else {
                ink
            };
            let alpha = 238. + 17. * mask.max(dot);
            *pixel = premultiply(mix(c, fg, mask), (alpha * cover).round() as u32);
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: 0,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: 1,
    };
    let pos = POINT { x: r.x, y: r.y };
    let size = SIZE { cx: r.w, cy: r.h };
    UpdateLayeredWindow(
        window,
        null_mut(),
        &pos,
        &size,
        dc,
        &POINT::default(),
        0,
        &blend,
        ULW_ALPHA,
    );
    if !dest.is_null() {
        BitBlt(dest, 0, 0, r.w, r.h, dc, 0, 0, SRCCOPY);
    }
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}
