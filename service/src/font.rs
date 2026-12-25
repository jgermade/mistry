//! Inter, rendered beforehand by tools/fontgen at the few sizes the screens use.

use std::sync::OnceLock;

use crate::canvas::{Image, Rect};

static DATA: &[u8] = include_bytes!("../assets/inter.bin");

struct Glyph {
    code: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    /// In 1/64 pixel.
    advance: i32,
    at: usize,
}

pub struct Font {
    px: i32,
    ascent: i32,
    pub line: i32,
    glyphs: Vec<Glyph>,
    cover: &'static [u8],
}

struct Reader(usize);

impl Reader {
    fn take(&mut self, n: usize) -> &'static [u8] {
        self.0 += n;
        &DATA[self.0 - n..self.0]
    }
    fn i16(&mut self) -> i32 {
        let b = self.take(2);
        i16::from_le_bytes([b[0], b[1]]) as i32
    }
    fn u32(&mut self) -> u32 {
        let b = self.take(4);
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }
}

fn fonts() -> &'static [Font] {
    static FONTS: OnceLock<Vec<Font>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut r = Reader(0);
        (0..r.u32())
            .map(|_| {
                let (px, ascent, line, count) = (r.i16(), r.i16(), r.i16(), r.i16());
                let glyphs = (0..count)
                    .map(|_| {
                        let code = r.u32();
                        let (x, y, w, h, advance, _) = (r.i16(), r.i16(), r.i16(), r.i16(), r.i16(), r.i16());
                        Glyph { code, x, y, w, h, advance, at: r.u32() as usize }
                    })
                    .collect();
                let size = r.u32() as usize;
                Font { px, ascent, line, glyphs, cover: r.take(size) }
            })
            .collect()
    })
}

/// The biggest size that is not above `px`.
pub fn font(px: i32) -> &'static Font {
    let all = fonts();
    all.iter().rev().find(|f| f.px <= px).unwrap_or(&all[0])
}

impl Font {
    fn glyph(&self, ch: char) -> &Glyph {
        let find = |c: char| self.glyphs.binary_search_by_key(&(c as u32), |g| g.code).ok();
        &self.glyphs[find(ch).or_else(|| find('?')).unwrap_or(0)]
    }

    pub fn width(&self, text: &str) -> i32 {
        (text.chars().map(|c| self.glyph(c).advance).sum::<i32>() + 63) / 64
    }

    /// The text, cut with an ellipsis when it is wider than `max`.
    pub fn fit(&self, text: &str, max: i32) -> String {
        if self.width(text) <= max {
            return text.to_string();
        }
        let mut out = String::new();
        let mut used = self.glyph('…').advance;
        for ch in text.chars() {
            used += self.glyph(ch).advance;
            if used > max * 64 {
                break;
            }
            out.push(ch);
        }
        out.trim_end().to_string() + "…"
    }

    /// Breaks at spaces into at most `lines` lines; what does not fit ends in an ellipsis.
    pub fn wrap(&self, text: &str, max: i32, lines: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            match out.last_mut() {
                Some(last) if self.width(last) + self.width(" ") + self.width(word) <= max => {
                    last.push(' ');
                    last.push_str(word);
                }
                _ => out.push(word.to_string()),
            }
        }
        if out.len() > lines {
            let rest = out.split_off(lines - 1).join(" ");
            out.push(rest);
        }
        out.iter().map(|l| self.fit(l, max)).collect()
    }

    /// `y` is the top of the line.
    pub fn draw(&self, canvas: &mut Image, clip: &Rect, x: i32, y: i32, colour: u32, text: &str) {
        let clip = clip.intersect(&canvas.rect());
        let mut pen = x * 64;
        for ch in text.chars() {
            let g = self.glyph(ch);
            let (left, top) = ((pen + 32) / 64 + g.x, y + self.ascent + g.y);
            pen += g.advance;
            let r = Rect::new(left, top, g.w, g.h).intersect(&clip);
            if r.is_empty() {
                continue;
            }
            for row in r.y..r.y + r.h {
                let from = g.at + ((row - top) * g.w + r.x - left) as usize;
                let cover = &self.cover[from..from + r.w as usize];
                for (p, &c) in canvas.row_mut(row, r.x, r.w).iter_mut().zip(cover) {
                    *p = crate::canvas::mix(*p, colour, c as u32);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_cuts_and_wraps() {
        let f = font(30);
        assert_eq!(f.px, 27);
        assert!(f.width("iii") < f.width("WWW"));
        assert_eq!(f.fit("Zelda", 500), "Zelda");
        let cut = f.fit("The Legend of Zelda", 120);
        assert!(cut.ends_with('…') && f.width(&cut) <= 120, "{cut}");
        let lines = f.wrap("New Super Mario World 1 The 12 Magic Orbs", 150, 3);
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| f.width(l) <= 150), "{lines:?}");
        assert_eq!(f.width("日"), f.width("?"));
        assert!(f.width("Pokémon ñ") > f.width("Pokmon "));
    }
}
