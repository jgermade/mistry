//! Pixels: images, clipped drawing and PNG files. Colours are 0xAARRGGBB.

use font8x8::{UnicodeFonts, BASIC_FONTS, LATIN_FONTS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn intersect(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let right = (self.x + self.w).min(o.x + o.w);
        let bottom = (self.y + self.h).min(o.y + o.h);
        Rect::new(x, y, right - x, bottom - y)
    }

    pub fn union(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        let right = (self.x + self.w).max(o.x + o.w);
        let bottom = (self.y + self.h).max(o.y + o.h);
        Rect::new(x, y, right - x, bottom - y)
    }

    pub fn grow(&self, n: i32) -> Rect {
        Rect::new(self.x - n, self.y - n, self.w + 2 * n, self.h + 2 * n)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl Image {
    pub fn new(w: i32, h: i32, colour: u32) -> Self {
        Image { w, h, px: vec![colour; (w.max(0) * h.max(0)) as usize] }
    }

    pub fn rect(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    pub fn row(&self, y: i32, x: i32, w: i32) -> &[u32] {
        let start = (y * self.w + x) as usize;
        &self.px[start..start + w as usize]
    }

    fn row_mut(&mut self, y: i32, x: i32, w: i32) -> &mut [u32] {
        let start = (y * self.w + x) as usize;
        &mut self.px[start..start + w as usize]
    }

    pub fn fill(&mut self, clip: &Rect, r: &Rect, colour: u32) {
        let r = r.intersect(clip).intersect(&self.rect());
        if r.is_empty() {
            return;
        }
        for y in r.y..r.y + r.h {
            self.row_mut(y, r.x, r.w).fill(colour);
        }
    }

    pub fn blit(&mut self, clip: &Rect, src: &Image, x: i32, y: i32) {
        let r = Rect::new(x, y, src.w, src.h).intersect(clip).intersect(&self.rect());
        if r.is_empty() {
            return;
        }
        for row in r.y..r.y + r.h {
            self.row_mut(row, r.x, r.w).copy_from_slice(src.row(row - y, r.x - x, r.w));
        }
    }

    pub fn text(&mut self, clip: &Rect, x: i32, y: i32, scale: i32, colour: u32, text: &str) {
        for (i, ch) in text.chars().enumerate() {
            let left = x + i as i32 * 8 * scale;
            let cell = Rect::new(left, y, 8 * scale, 8 * scale);
            if cell.intersect(clip).is_empty() {
                continue;
            }
            for (row, bits) in glyph(ch).iter().enumerate() {
                for col in (0..8).filter(|c| bits >> c & 1 == 1) {
                    let dot = Rect::new(left + col * scale, y + row as i32 * scale, scale, scale);
                    self.fill(clip, &dot, colour);
                }
            }
        }
    }

    /// Nearest neighbour, for game frames.
    pub fn scaled_nearest(&self, w: i32, h: i32) -> Image {
        let mut out = Image::new(w, h, 0xFF00_0000);
        if self.px.is_empty() {
            return out;
        }
        let columns: Vec<usize> = (0..w).map(|x| (x * self.w / w) as usize).collect();
        for y in 0..h {
            let src = self.row(y * self.h / h, 0, self.w);
            for (dst, &col) in out.row_mut(y, 0, w).iter_mut().zip(&columns) {
                *dst = src[col];
            }
        }
        out
    }

    /// Area average, for covers. Keeps the aspect ratio inside `w` x `h`.
    pub fn fitted(&self, w: i32, h: i32) -> Image {
        if self.w <= 0 || self.h <= 0 {
            return Image::new(1, 1, 0xFF00_0000);
        }
        let (mut tw, mut th) = (w, self.h * w / self.w);
        if th > h {
            tw = self.w * h / self.h;
            th = h;
        }
        let (tw, th) = (tw.max(1), th.max(1));
        let mut out = Image::new(tw, th, 0);
        for y in 0..th {
            let (y0, y1) = span(y, self.h, th);
            for x in 0..tw {
                let (x0, x1) = span(x, self.w, tw);
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for sy in y0..y1 {
                    for p in self.row(sy, x0, x1 - x0) {
                        r += p >> 16 & 255;
                        g += p >> 8 & 255;
                        b += p & 255;
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                out.px[(y * tw + x) as usize] = 0xFF00_0000 | ((r / n) << 16) | ((g / n) << 8) | (b / n);
            }
        }
        out
    }

    /// The frozen game behind a screen: 4:3, centred, darkened, with scanlines.
    /// One pass, because memory bandwidth is what this costs on the MiSTer.
    pub fn as_backdrop(&self, w: i32, h: i32) -> Image {
        const BLACK: u32 = 0xFF00_0000;
        let gw = w.min(h * 4 / 3);
        let gh = gw * 3 / 4;
        let (left, top) = ((w - gw) / 2, (h - gh) / 2);
        let columns: Vec<usize> = (0..gw).map(|x| (x * self.w / gw) as usize).collect();
        let mut px = Vec::with_capacity((w * h) as usize);
        let mut dim = vec![0u32; self.w as usize];
        for y in 0..h {
            let line = y - top;
            if self.px.is_empty() || line < 0 || line >= gh {
                px.resize(px.len() + w as usize, BLACK);
                continue;
            }
            let shade = if line / 2 % 2 == 1 { 0 } else { 0x1F1F1F };
            for (d, p) in dim.iter_mut().zip(self.row(line * self.h / gh, 0, self.w)) {
                *d = BLACK | ((p >> 2 & 0x3F3F3F) + (p >> 3 & shade));
            }
            px.resize(px.len() + left as usize, BLACK);
            px.extend(columns.iter().map(|&c| dim[c]));
            px.resize((y as usize + 1) * w as usize, BLACK);
        }
        Image { w, h, px }
    }

    pub fn read_png(path: &std::path::Path) -> Option<Image> {
        let mut decoder = png::Decoder::new(std::fs::File::open(path).ok()?);
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().ok()?;
        // Covers are downloaded files: refuse sizes that would exhaust the MiSTer's memory.
        let (w, h) = (reader.info().width, reader.info().height);
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).ok()?;
        let n = info.color_type.samples();
        let px = buf[..info.buffer_size()]
            .chunks_exact(n)
            .map(|p| {
                let (r, g, b, a) = match n {
                    1 => (p[0], p[0], p[0], 255),
                    2 => (p[0], p[0], p[0], p[1]),
                    3 => (p[0], p[1], p[2], 255),
                    _ => (p[0], p[1], p[2], p[3]),
                };
                let over = |c: u8| c as u32 * a as u32 / 255;
                0xFF00_0000 | over(r) << 16 | over(g) << 8 | over(b)
            })
            .collect();
        Some(Image { w: w as i32, h: h as i32, px })
    }

    pub fn write_png(&self, path: &std::path::Path) -> std::io::Result<()> {
        let mut encoder = png::Encoder::new(std::fs::File::create(path)?, self.w as u32, self.h as u32);
        encoder.set_color(png::ColorType::Rgb);
        let data: Vec<u8> = self.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        encoder.write_header()?.write_image_data(&data)?;
        Ok(())
    }
}

fn span(i: i32, src: i32, dst: i32) -> (i32, i32) {
    let start = i * src / dst;
    (start, ((i + 1) * src / dst).clamp(start + 1, src))
}

/// Rows of an 8x8 glyph, bit 0 on the left.
pub fn glyph(ch: char) -> [u8; 8] {
    BASIC_FONTS.get(ch).or_else(|| LATIN_FONTS.get(ch)).or_else(|| BASIC_FONTS.get('?')).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_outside_the_image_is_clipped() {
        let mut img = Image::new(8, 8, 0);
        let clip = Rect::new(-50, -50, 200, 200);
        img.fill(&clip, &Rect::new(-4, -4, 100, 6), 1);
        img.blit(&clip, &Image::new(6, 6, 2), 5, 5);
        img.text(&clip, -3, 6, 2, 3, "Añ€");
        assert_eq!(img.px[0], 1);
        assert_eq!(img.px[8 * 2], 0);
    }

    #[test]
    fn fitted_keeps_the_aspect_ratio_and_colour() {
        let out = Image::new(512, 357, 0xFF102030).fitted(200, 200);
        assert_eq!((out.w, out.h), (200, 139));
        assert!(out.px.iter().all(|&p| p == 0xFF102030));
        let tall = Image::new(100, 400, 0xFFFFFFFF).fitted(200, 200);
        assert_eq!((tall.w, tall.h), (50, 200));
    }

    #[test]
    fn backdrop_is_centred_and_dark() {
        let out = Image::new(256, 224, 0xFFFFFFFF).as_backdrop(1280, 720);
        assert_eq!(out.px.len(), 1280 * 720);
        assert_eq!(out.row(0, 158, 4), [0xFF000000, 0xFF000000, 0xFF5E5E5E, 0xFF5E5E5E]);
        assert_eq!(out.row(2, 1118, 4), [0xFF3F3F3F, 0xFF3F3F3F, 0xFF000000, 0xFF000000]);
    }

    #[test]
    fn png_round_trip() {
        let path = std::env::temp_dir().join(format!("mistry-{}.png", std::process::id()));
        let mut img = Image::new(5, 3, 0xFF112233);
        img.px[7] = 0xFFAABBCC;
        img.write_png(&path).unwrap();
        assert_eq!(Image::read_png(&path), Some(img));
        std::fs::remove_file(&path).unwrap();
    }
}
