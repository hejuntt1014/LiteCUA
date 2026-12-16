//! A small RGBA image: area-average downscaling, frame comparison and PNG output.
use crate::util::{R, sys};

#[derive(Clone)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn new(w: u32, h: u32) -> Self {
        Self { w, h, rgba: vec![0; (w * h * 4) as usize] }
    }

    /// Convert 32-bit little-endian BGRX/BGRA rows (X11 ZPixmap, CoreGraphics
    /// premultiplied-first) into opaque RGBA.
    pub fn from_bgrx(w: u32, h: u32, stride: usize, data: &[u8]) -> Self {
        let mut img = Self::new(w, h);
        for y in 0..h as usize {
            let row = &data[y * stride..];
            for x in 0..w as usize {
                let s = &row[x * 4..x * 4 + 4];
                let d = &mut img.rgba[(y * w as usize + x) * 4..][..4];
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        }
        img
    }

    /// A rectangle of the image, clamped to its bounds.
    #[allow(dead_code)]
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Image {
        let x = x.min(self.w);
        let y = y.min(self.h);
        let w = w.min(self.w - x).max(1);
        let h = h.min(self.h - y).max(1);
        let mut out = Image::new(w, h);
        for row in 0..h as usize {
            let src = ((y as usize + row) * self.w as usize + x as usize) * 4;
            out.rgba[row * w as usize * 4..][..w as usize * 4].copy_from_slice(&self.rgba[src..src + w as usize * 4]);
        }
        out
    }

    /// Area-average resize. Upscaling falls back to nearest sampling.
    pub fn resize(&self, w: u32, h: u32) -> Image {
        if w == self.w && h == self.h {
            return self.clone();
        }
        let mut out = Image::new(w.max(1), h.max(1));
        let (sw, sh) = (self.w as f64, self.h as f64);
        let fx = sw / out.w as f64;
        let fy = sh / out.h as f64;
        for oy in 0..out.h {
            let y0 = (oy as f64 * fy) as u32;
            let y1 = (((oy + 1) as f64 * fy).ceil() as u32).clamp(y0 + 1, self.h);
            for ox in 0..out.w {
                let x0 = (ox as f64 * fx) as u32;
                let x1 = (((ox + 1) as f64 * fx).ceil() as u32).clamp(x0 + 1, self.w);
                let mut acc = [0u32; 4];
                let mut n = 0u32;
                for y in y0..y1 {
                    let row = (y * self.w) as usize * 4;
                    for x in x0..x1 {
                        let p = &self.rgba[row + x as usize * 4..][..4];
                        for c in 0..4 {
                            acc[c] += p[c] as u32;
                        }
                        n += 1;
                    }
                }
                let d = &mut out.rgba[((oy * out.w + ox) * 4) as usize..][..4];
                for c in 0..4 {
                    d[c] = (acc[c] / n.max(1)) as u8;
                }
            }
        }
        out
    }

    /// Fit inside `max` on the longer side (0 keeps the size).
    pub fn fit(&self, max: u32) -> Image {
        let (w, h) = fit_size(self.w, self.h, max);
        self.resize(w, h)
    }

    pub fn png(&self) -> R<Vec<u8>> {
        self.png_with(png::Compression::Fast)
    }

    pub fn png_with(&self, level: png::Compression) -> R<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.w, self.h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_compression(level);
            let mut w = enc.write_header().map_err(sys)?;
            w.write_image_data(&self.rgba).map_err(sys)?;
        }
        Ok(out)
    }

    /// Mean absolute difference per channel, 0..=255. Different sizes count as changed.
    #[allow(dead_code)]
    pub fn difference(&self, other: &Image) -> f64 {
        if self.w != other.w || self.h != other.h {
            return 255.;
        }
        let step = 16usize;
        let mut sum = 0u64;
        let mut n = 0u64;
        for i in (0..self.rgba.len()).step_by(4 * step) {
            for c in 0..3 {
                sum += self.rgba[i + c].abs_diff(other.rgba[i + c]) as u64;
                n += 1;
            }
        }
        sum as f64 / n.max(1) as f64
    }
}

pub fn fit_size(w: u32, h: u32, max: u32) -> (u32, u32) {
    let side = w.max(h);
    if max == 0 || side <= max {
        return (w.max(1), h.max(1));
    }
    let f = max as f64 / side as f64;
    (((w as f64 * f).round() as u32).max(1), ((h as f64 * f).round() as u32).max(1))
}
