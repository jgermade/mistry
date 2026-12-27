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

    pub fn row_mut(&mut self, y: i32, x: i32, w: i32) -> &mut [u32] {
        let start = (y * self.w + x) as usize;
        &mut self.px[start..start + w as usize]
    }

    pub fn fill(&mut self, clip: &Rect, r: &Rect, colour: u32) {
        let r = r.intersect(clip).intersect(&self.rect());
        if r.is_empty() {
            return;
        }
        let alpha = colour >> 24;
        for y in r.y..r.y + r.h {
            let row = self.row_mut(y, r.x, r.w);
            if alpha == 0xFF {
                row.fill(colour);
            } else {
                row.iter_mut().for_each(|p| *p = mix(*p, colour, alpha));
            }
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

    /// Larger, inside `w` x `h`, for a cover that is not read yet in that size.
    pub fn enlarged(&self, w: i32, h: i32) -> Image {
        let (tw, th) =
            if self.h * w / self.w.max(1) > h { (self.w * h / self.h, h) } else { (w, self.h * w / self.w.max(1)) };
        let mut out = Image::new(tw.max(1), th.max(1), 0xFF00_0000);
        // Where each line falls: the first of the two around it, and how much of the second.
        let place = |i: i32, from: i32, to: i32| {
            let at = ((2 * i + 1) * from * 128 / to - 128).clamp(0, (from - 1) * 256);
            (at / 256, (at / 256 + 1).min(from - 1), (at % 256) as u32)
        };
        let columns: Vec<_> = (0..out.w).map(|x| place(x, self.w, tw)).collect();
        for y in 0..out.h {
            let (up, down, below) = place(y, self.h, th);
            let (up, down) = (self.row(up, 0, self.w), self.row(down, 0, self.w));
            for (p, &(left, right, beside)) in out.row_mut(y, 0, tw.max(1)).iter_mut().zip(&columns) {
                let across = |row: &[u32]| mix(row[left as usize], row[right as usize], beside);
                *p = mix(across(up), across(down), below);
            }
        }
        out
    }

    /// The frozen game behind a screen: 4:3 and centred, where it was while playing, out
    /// of focus, and darker the brighter it is, so that text always reads on it. The space
    /// around it is its reflection. The slow part works on the console's own resolution.
    pub fn as_backdrop(&self, w: i32, h: i32) -> Image {
        if self.px.is_empty() {
            return Image::new(w, h, 0xFF00_0000);
        }
        let gw = w.min(h * 4 / 3);
        let gh = gw * 3 / 4;
        // Maps a pixel of the screen to one of the game, folding what falls outside.
        let map = |at: i32, screen: i32, shown: i32, source: i32| {
            let at = at - (screen - shown) / 2;
            let at = if at < 0 { -1 - at } else { at };
            let at = if at >= shown { 2 * shown - 1 - at } else { at };
            (at.clamp(0, shown - 1) * source / shown) as usize
        };
        // Half of a high resolution game is plenty.
        let half = |n: i32, limit: i32| if n > limit { n / 2 } else { n };
        let small = self.scaled_nearest(half(self.w, 400), half(self.h, 300));
        let soft = small.blurred((small.w / 50).max(1), (small.h / 50).max(1)).toned_down();
        let columns: Vec<usize> = (0..w).map(|x| map(x, w, gw, soft.w)).collect();
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let row = soft.row(map(y, h, gh, soft.h) as i32, 0, soft.w);
            px.extend(columns.iter().map(|&c| row[c]));
        }
        Image { w, h, px }
    }

    /// Box blur, `rx` and `ry` pixels to each side.
    fn blurred(&self, rx: i32, ry: i32) -> Image {
        /// Running averages along one line of `n` pixels.
        fn line(from: impl Fn(usize) -> u32, n: usize, r: usize, mut to: impl FnMut(usize, u32)) {
            let split = |p: u32| [p >> 16 & 255, p >> 8 & 255, p & 255];
            let size = (2 * r + 1) as u32;
            // 16-bit fixed point: divisions are slow on the MiSTer.
            let scale = 65536 / size + 1;
            let mut sum = [0u32; 3];
            for i in 0..size as usize {
                let c = split(from(i.saturating_sub(r).min(n - 1)));
                (0..3).for_each(|k| sum[k] += c[k]);
            }
            for i in 0..n {
                let [a, b, c] = sum.map(|s| ((s * scale) >> 16).min(255));
                to(i, 0xFF00_0000 | a << 16 | b << 8 | c);
                let (new, old) = (split(from((i + r + 1).min(n - 1))), split(from(i.saturating_sub(r))));
                (0..3).for_each(|k| sum[k] = sum[k] + new[k] - old[k]);
            }
        }
        let (w, h) = (self.w as usize, self.h as usize);
        let mut across = vec![0; w * h];
        for y in 0..h {
            line(|x| self.px[y * w + x], w, rx as usize, |x, p| across[y * w + x] = p);
        }
        let mut px = vec![0; w * h];
        for x in 0..w {
            line(|y| across[y * w + x], h, ry as usize, |y, p| px[y * w + x] = p);
        }
        Image { w: self.w, h: self.h, px }
    }

    /// About half as bright, and never above a mean of 42 out of 255.
    fn toned_down(mut self) -> Image {
        let luma = |p: &u32| ((p >> 16 & 255) * 77 + (p >> 8 & 255) * 150 + (p & 255) * 29) >> 8;
        let mean = (self.px.iter().map(|p| luma(p) as u64).sum::<u64>() / self.px.len().max(1) as u64) as u32;
        let keep = (42 * 256 / mean.max(1)).clamp(38, 136);
        for p in &mut self.px {
            *p = mix(0xFF00_0000, *p, keep.min(255));
        }
        self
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
/// `alpha` of 0 keeps `under`, 255 gives `over`.
#[inline]
pub fn mix(under: u32, over: u32, alpha: u32) -> u32 {
    let a = alpha + (alpha >> 7);
    let rb = ((under & 0xFF00FF) * (256 - a) + (over & 0xFF00FF) * a) >> 8 & 0xFF00FF;
    let g = ((under & 0x00FF00) * (256 - a) + (over & 0x00FF00) * a) >> 8 & 0x00FF00;
    0xFF00_0000 | rb | g
}

/// 8x8 bitmap of a character, for the OSD.
pub fn glyph(ch: char) -> [u8; 8] {
    BASIC_FONTS.get(ch).or_else(|| LATIN_FONTS.get(ch)).or_else(|| BASIC_FONTS.get('?')).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enlarged_keeps_the_shape_and_the_corners() {
        let mut small = Image::new(4, 2, 0xFF102030);
        small.px[0] = 0xFFFFFFFF;
        let large = small.enlarged(100, 90);
        assert_eq!((large.w, large.h), (100, 50));
        assert_eq!((large.px[0], large.px[99], large.px[4999]), (0xFFFFFFFF, 0xFF102030, 0xFF102030));
        assert_eq!(small.enlarged(100, 10).w, 20);
    }

    #[test]
    fn drawing_outside_the_image_is_clipped() {
        let mut img = Image::new(8, 8, 0);
        let clip = Rect::new(-50, -50, 200, 200);
        img.fill(&clip, &Rect::new(-4, -4, 100, 6), 0xFF00_0001);
        img.blit(&clip, &Image::new(6, 6, 2), 5, 5);
        assert_eq!(img.px[0], 0xFF00_0001);
        assert_eq!(img.px[8 * 2], 0);
        for y in -30..10 {
            crate::font::font(19).draw(&mut img, &clip, -3, y, 0xFF00_0003, "Añ€");
        }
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
    fn backdrop_is_dark_and_keeps_the_game_in_place() {
        let white = Image::new(256, 224, 0xFFFFFFFF).as_backdrop(1280, 720);
        assert_eq!(white.px.len(), 1280 * 720);
        assert!(white.px.iter().all(|p| (38..46).contains(&(p & 255))), "{:x}", white.px[0]);
        // A dark game keeps about half of its light.
        let dark = Image::new(256, 224, 0xFF202020).as_backdrop(1280, 1024);
        assert_eq!(dark.row(500, 600, 1)[0] & 255, 0x11);

        let mut half = Image::new(256, 224, 0xFF000000);
        half.fill(&half.rect(), &Rect::new(0, 0, 128, 224), 0xFF400000);
        let out = half.as_backdrop(1280, 720);
        let red = |x: i32| out.row(300, x, 1)[0] >> 16 & 255;
        assert!(red(0) > 30 && red(159) == red(160) && red(600) > red(640) && red(700) == 0 && red(1279) == 0);
    }

    #[test]
    fn mixing() {
        assert_eq!(mix(0xFF102030, 0xFFFFFFFF, 0), 0xFF102030);
        assert_eq!(mix(0xFF102030, 0x00ABCDEF, 255), 0xFFABCDEF);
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
