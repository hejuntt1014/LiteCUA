use super::*;
// Four thin layered surfaces leave the centre of the desktop unobstructed.
pub unsafe fn edge(window: HWND, r: Rect, b: Rect, depth: i32) {
    let mut bi = BITMAPINFO::default();
    let hdr = &mut bi.bmiHeader;
    hdr.biSize = 40;
    hdr.biWidth = r.w;
    hdr.biHeight = -r.h;
    hdr.biPlanes = 1;
    hdr.biBitCount = 32;
    let mut bits = null_mut();
    let dc = CreateCompatibleDC(null_mut());
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if !bmp.is_null() && !dc.is_null() {
        let old = SelectObject(dc, bmp);
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (r.w * r.h) as usize);
        let weight = |d: i32| (1. - d as f32 / depth as f32).max(0.).powi(3);
        for j in 0..r.h {
            for i in 0..r.w {
                let (x, y) = (r.x - b.x + i, r.y - b.y + j);
                let u = weight(x.min(b.w - 1 - x));
                let v = weight(y.min(b.h - 1 - y));
                let alpha = 0.8 * (u + v - u * v);
                let t = (x as f32 / b.w as f32 + y as f32 / b.h as f32) * 0.5;
                let channel = |a: f32, end: f32| ((a + (end - a) * t) * alpha).round() as u32;
                pixels[(j * r.w + i) as usize] = channel(255., 255.) << 24
                    | channel(28., 55.) << 16
                    | channel(199., 123.) << 8
                    | channel(175., 234.);
            }
        }
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1,
        };
        UpdateLayeredWindow(
            window,
            null_mut(),
            &POINT { x: r.x, y: r.y },
            &SIZE { cx: r.w, cy: r.h },
            dc,
            &POINT::default(),
            0,
            &blend,
            ULW_ALPHA,
        );
        ShowWindow(window, SW_SHOWNOACTIVATE);
        SelectObject(dc, old);
    }
    DeleteObject(bmp);
    DeleteDC(dc);
}
