use super::*;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};
pub struct Tile {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    edge: i32,
}
pub unsafe fn pulse(dc: HDC, x: i32, y: i32, t: f32) {
    let step = (t * 12.) as u32;
    let dpi = GetDpiForSystem();
    CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        let key = ("pulse", step, dpi);
        if let std::collections::hash_map::Entry::Vacant(entry) = map.entry(key) {
            let Some(mut image) = Pixmap::new(96, 96) else {
                return;
            };
            let r = (4. + step as f32 * 0.75) * (dpi as f32 / 96.).min(3.);
            let Some(path) = PathBuilder::from_circle(48., 48., r) else {
                return;
            };
            image.fill_path(
                &path,
                &paint(0xe97643, 48),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            stroke(&mut image, &path, 0xfff8f4, 2., 172, Transform::identity());
            if let Some(tile) = Tile::from(image) {
                entry.insert(tile);
            }
        }
        if let Some(v) = map.get(&key) {
            v.draw(dc, x, y, ((1. - t) * 232.) as u8)
        }
    })
}
impl Drop for Tile {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}
impl Tile {
    fn from(p: Pixmap) -> Option<Self> {
        unsafe {
            let edge = p.width() as i32;
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: 40,
                biWidth: edge,
                biHeight: -edge,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            };
            let mut bits = null_mut();
            let dc = CreateCompatibleDC(null_mut());
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || dc.is_null() {
                DeleteObject(bmp);
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp);
            std::ptr::copy_nonoverlapping(p.data().as_ptr(), bits.cast(), p.data().len());
            Some(Self { dc, bmp, old, edge })
        }
    }
    pub unsafe fn draw(&self, dc: HDC, x: i32, y: i32, opacity: u8) {
        let n = self.edge;
        AlphaBlend(
            dc,
            x - n / 2,
            y - n / 2,
            n,
            n,
            self.dc,
            0,
            0,
            n,
            n,
            BLENDFUNCTION {
                BlendOp: 0,
                BlendFlags: 0,
                SourceConstantAlpha: opacity,
                AlphaFormat: 1,
            },
        );
    }
}
fn paint(color: u32, alpha: u8) -> Paint<'static> {
    // tiny-skia writes RGBA; GDI expects premultiplied BGRA.
    let mut p = Paint::default();
    p.set_color_rgba8((color >> 16) as u8, (color >> 8) as u8, color as u8, alpha);
    p
}
fn stroke(p: &mut Pixmap, path: &Path, c: u32, w: f32, opacity: u8, t: Transform) {
    p.stroke_path(
        path,
        &paint(c, opacity),
        &Stroke {
            width: w,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        },
        t,
        None,
    )
}
fn icon(name: &str, c: u32, dpi: u32) -> Option<Tile> {
    let scale = dpi as f32 / 96.;
    let n = (24. * scale).round() as u32;
    let mut image = Pixmap::new(n, n)?;
    let f = n as f32 / 24.;
    let trans = Transform::from_scale(f, f);
    let mut a = PathBuilder::new();
    let mut weight = 1.45;
    let mut line = |x, y, u, v| {
        a.move_to(x, y);
        a.line_to(u, v)
    };
    match name {
        "pause" => {
            line(9., 7., 9., 17.);
            line(15., 7., 15., 17.)
        }
        "resume" => {
            a.move_to(8., 6.5);
            a.line_to(17., 12.);
            a.line_to(8., 17.5);
            a.close()
        }
        "hide" => {
            line(7., 7., 17., 17.);
            line(7., 17., 17., 7.);
            weight = 1.12
        }
        "minimize" => {
            line(7., 12., 17., 12.);
            weight = 1.18
        }
        "zoom" | "restore" => {
            weight = 1.1;
            let (top, end) = if name == "zoom" { (7., 17.) } else { (9., 15.) };
            a.push_rect(tiny_skia::Rect::from_ltrb(7., top, end, 17.)?);
            if name == "restore" {
                a.move_to(9., 9.);
                a.line_to(9., 7.);
                a.line_to(17., 7.);
                a.line_to(17., 15.);
                a.line_to(15., 15.)
            }
        }
        "takeback" => {
            a.move_to(9., 6.9);
            a.line_to(5.7, 10.2);
            a.line_to(9., 13.5);
            a.move_to(6., 10.2);
            a.line_to(14.8, 10.2);
            a.cubic_to(19.8, 10.2, 19.8, 17.3, 14.8, 17.3);
            a.line_to(13.2, 17.3)
        }
        "stop" => {
            a.push_circle(12., 12., 6.75);
            image.fill_rect(
                tiny_skia::Rect::from_xywh(9.2, 9.2, 5.6, 5.6)?,
                &paint(c, 255),
                trans,
                None,
            )
        }
        "monitor" => {
            weight = 1.26;
            a.move_to(6., 6.);
            a.line_to(18., 6.);
            a.quad_to(19.5, 6., 19.5, 7.5);
            a.line_to(19.5, 15.);
            a.quad_to(19.5, 16.5, 18., 16.5);
            a.line_to(6., 16.5);
            a.quad_to(4.5, 16.5, 4.5, 15.);
            a.line_to(4.5, 7.5);
            a.quad_to(4.5, 6., 6., 6.);
            a.close();
            a.move_to(12., 17.);
            a.line_to(12., 20.);
            a.move_to(9., 20.);
            a.line_to(15., 20.);
        }
        "status" | "grip" => {
            if name == "status" {
                image.fill_path(
                    &PathBuilder::from_circle(12., 12., 3.)?,
                    &paint(c, 255),
                    FillRule::Winding,
                    trans,
                    None,
                );
                return Tile::from(image);
            }
            line(14., 22., 22., 14.);
            line(18., 22., 22., 18.);
            weight = 0.9
        }
        _ => return None,
    }
    stroke(&mut image, &a.finish()?, c, weight, 255, trans);
    Tile::from(image)
}
thread_local! {static CACHE:std::cell::RefCell<HashMap<(&'static str,u32,u32),Tile>>=std::cell::RefCell::new(HashMap::new());}
pub unsafe fn draw(dc: HDC, name: &'static str, c: u32, x: i32, y: i32) {
    let dpi = GetDpiForSystem();
    let key = (name, c, dpi);
    CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(e) = map.entry(key) {
            if let Some(tile) = icon(name, c, dpi) {
                e.insert(tile);
            }
        }
        if let Some(t) = map.get(&key) {
            t.draw(dc, x, y, 255)
        }
    })
}
fn cursor(held: bool, scale: f32) -> Option<Tile> {
    let mut image = Pixmap::new(96, 96)?;
    let mut a = PathBuilder::new();
    a.move_to(0., 0.);
    a.quad_to(-0.9, -0.7, -0.6, 0.7);
    a.line_to(2.1, 16.5);
    a.quad_to(2.35, 18.1, 3.45, 16.9);
    a.line_to(7.6, 11.8);
    a.line_to(14.2, 11.1);
    a.quad_to(16., 10.9, 14.6, 9.9);
    a.close();
    let path = a.finish()?;
    let scale = scale * if held { 0.86 } else { 1. };
    let tf = Transform::from_scale(scale, scale).post_translate(48., 48.);
    for (width, alpha) in [(5.8, 11), (4.6, 23), (3.5, 43), (2.8, 56)] {
        stroke(
            &mut image,
            &path,
            0x281809,
            width,
            alpha,
            tf.post_translate(0., scale),
        )
    }
    stroke(&mut image, &path, 0xffffff, 2.45, 255, tf);
    image.fill_path(
        &path,
        &paint(if held { 0xce6539 } else { 0x38241b }, 255),
        FillRule::Winding,
        tf,
        None,
    );
    Tile::from(image)
}
pub unsafe fn pointer(dc: HDC, x: i32, y: i32, held: bool, preview: bool) {
    let dpi = GetDpiForSystem();
    CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        let key = (
            if preview { "preview" } else { "pointer" },
            held as u32,
            dpi,
        );
        if let std::collections::hash_map::Entry::Vacant(e) = map.entry(key) {
            let s = (dpi as f32 / 96. * if preview { 0.77 } else { 1. }).clamp(0.85, 2.2);
            if let Some(v) = cursor(held, s) {
                e.insert(v);
            }
        }
        if let Some(tile) = map.get(&key) {
            tile.draw(dc, x, y, 255)
        }
    })
}
