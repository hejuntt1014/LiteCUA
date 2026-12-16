use super::*;
use std::cell::RefCell;
// Reuse the preview bitmap when only the overlay changes. A motion sample
// costs one local blit; only a new frame reads the virtual display.
struct Cache {
    source: Rect,
    w: i32,
    h: i32,
    dc: HDC,
    old: HGDIOBJ,
    bmp: HBITMAP,
    captured: Instant,
    fast: bool,
}
impl Drop for Cache {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}
thread_local! {static IMAGE:RefCell<Option<Cache>>=const{RefCell::new(None)};}
pub unsafe fn draw(dc: HDC, source: Rect, r: Rect, active: bool) {
    if !r.valid() {
        return;
    }
    IMAGE.with(|image| {
        let mut slot = image.borrow_mut();
        let new = slot
            .as_ref()
            .is_none_or(|v| v.w != r.w || v.h != r.h || v.source != source);
        if new {
            let cache = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, r.w, r.h);
            if cache.is_null() || bmp.is_null() {
                DeleteDC(cache);
                DeleteObject(bmp);
                return;
            }
            let old = SelectObject(cache, bmp);
            *slot = Some(Cache {
                source,
                w: r.w,
                h: r.h,
                dc: cache,
                old,
                bmp,
                captured: Instant::now(),
                fast: false,
            });
        }
        let v = slot.as_mut().unwrap();
        if new
            || v.fast != active
            || v.captured.elapsed().as_millis() >= if active { 114 } else { 600 }
        {
            let src = GetDC(null_mut());
            SetStretchBltMode(v.dc, if active { COLORONCOLOR } else { HALFTONE });
            SetBrushOrgEx(v.dc, 0, 0, null_mut());
            let copied = StretchBlt(
                v.dc, 0, 0, v.w, v.h, src, source.x, source.y, source.w, source.h, SRCCOPY,
            );
            ReleaseDC(null_mut(), src);
            if copied == 0 {
                *slot = None;
                return;
            }
            v.captured = Instant::now();
            v.fast = active;
        }
        let saved = SaveDC(dc);
        let corner = chrome::ui(10);
        let region = CreateRoundRectRgn(r.x, r.y, r.x + r.w + 1, r.y + r.h + 1, corner, corner);
        ExtSelectClipRgn(dc, region, RGN_AND);
        BitBlt(dc, r.x, r.y, v.w, v.h, v.dc, 0, 0, SRCCOPY);
        RestoreDC(dc, saved);
        DeleteObject(region);
    });
}
