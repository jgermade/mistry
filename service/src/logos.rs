//! The lettering of each system, as its maker wrote it. In one colour, for whoever draws it to choose.
//! Made by tools/logos.mjs from the drawings in tools/logos/.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::canvas::{mix, Image, Rect};

static PICTURE: &[u8] = include_bytes!("../assets/logos.png");
/// Id, width, height and top of each one in the picture, and how many times the space of the rest it takes.
static PLACES: &str = include_str!("../assets/logos.txt");

#[derive(Debug, PartialEq)]
pub struct Logo {
    pub w: i32,
    pub h: i32,
    cover: Vec<u8>,
    bigger: f32,
}

/// How many times wider than high they are at most.
const WIDEST: i32 = 6;

/// As big as they are kept.
fn all() -> &'static HashMap<&'static str, Logo> {
    static ALL: OnceLock<HashMap<&str, Logo>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut reader = png::Decoder::new(PICTURE).read_info().expect("logos.png");
        let mut data = vec![0; reader.output_buffer_size()];
        let across = reader.next_frame(&mut data).expect("logos.png").width as usize;
        let place = |line: &'static str| {
            let mut fields = line.split(' ');
            let id = fields.next()?;
            let mut number = || fields.next()?.parse::<usize>().ok();
            let (w, h, top) = (number()?, number()?, number()?);
            let bigger = fields.next()?.parse().ok()?;
            let cover = data[top * across..][..h * across].chunks(across).flat_map(|row| &row[..w]).copied().collect();
            Some((id, Logo { w: w as i32, h: h as i32, cover, bigger }))
        };
        PLACES.lines().filter_map(place).collect()
    })
}

/// The one of a system for a line `high` pixels high. None if there is none.
pub fn logo(system: &'static str, high: i32) -> Option<Arc<Logo>> {
    type Sized = HashMap<(&'static str, i32), Arc<Logo>>;
    static SIZED: OnceLock<Mutex<Sized>> = OnceLock::new();
    let big = all().get(system)?;
    let mut sized = SIZED.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner());
    Some(sized.entry((system, high)).or_insert_with(|| Arc::new(big.sized(high))).clone())
}

impl Logo {
    /// They look alike with the same area, whatever their shape, as long as they fit.
    fn sized(&self, high: i32) -> Logo {
        let (w, h, high) = (self.w as f32, self.h as f32, high as f32);
        let area = high * high * 2.4 * self.bigger;
        let scale = (high / h).min(high * WIDEST as f32 / w).min((area / (w * h)).sqrt());
        let size = |length: f32| ((length * scale).round() as i32).max(1);
        self.scaled(size(w), size(h))
    }

    fn scaled(&self, w: i32, h: i32) -> Logo {
        let across = shrink(&self.cover, self.w as usize, w as usize);
        let turned = turn(&across, w as usize);
        let down = shrink(&turned, self.h as usize, h as usize);
        Logo { w, h, cover: turn(&down, h as usize), bigger: self.bigger }
    }

    pub fn draw(&self, canvas: &mut Image, clip: &Rect, x: i32, y: i32, colour: u32) {
        let r = Rect::new(x, y, self.w, self.h).intersect(clip).intersect(&canvas.rect());
        for row in r.y..r.y + r.h {
            let from = ((row - y) * self.w + r.x - x) as usize;
            for (p, &c) in canvas.row_mut(row, r.x, r.w).iter_mut().zip(&self.cover[from..]) {
                *p = mix(*p, colour, c as u32);
            }
        }
    }
}

/// Each row of `from` pixels made of `to`, by how much of each one falls in the new ones.
fn shrink(cover: &[u8], from: usize, to: usize) -> Vec<u8> {
    let step = from as f32 / to as f32;
    let mut out = Vec::with_capacity(cover.len() / from * to);
    for row in cover.chunks(from) {
        out.extend((0..to).map(|i| {
            let (start, end) = (i as f32 * step, ((i + 1) as f32 * step).min(from as f32));
            let part = |at: usize| (end.min(at as f32 + 1.0) - start.max(at as f32)).max(0.0) * row[at] as f32;
            let sum: f32 = (start as usize..(end.ceil() as usize).min(from)).map(part).sum();
            (sum / step).round() as u8
        }));
    }
    out
}

/// Rows for columns.
fn turn(cover: &[u8], w: usize) -> Vec<u8> {
    (0..w).flat_map(|x| cover.iter().skip(x).step_by(w)).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::SYSTEMS;

    #[test]
    fn they_are_of_systems_and_fit() {
        for id in all().keys() {
            assert!(SYSTEMS.iter().any(|system| system.id == *id), "{id}");
        }
        for id in ["NES", "SNES", "MegaDrive", "GAMEBOY", "PSX"] {
            for high in [30, 56] {
                let logo = logo(id, high).unwrap();
                assert!(
                    logo.h <= high && logo.w <= high * WIDEST && logo.w.min(logo.h) > 6,
                    "{id} {}x{}",
                    logo.w,
                    logo.h
                );
                assert_eq!(logo.cover.len() as i32, logo.w * logo.h);
                assert!(logo.cover.iter().any(|c| *c > 200) && logo.cover.iter().any(|c| *c < 50), "{id}");
            }
        }
        assert!(logo("none", 30).is_none());
        assert!(Arc::ptr_eq(&logo("NES", 30).unwrap(), &logo("NES", 30).unwrap()));
    }

    #[test]
    fn made_small_they_weigh_the_same() {
        let big = Logo { w: 4, h: 2, cover: vec![255, 255, 0, 0, 255, 255, 0, 100], bigger: 1.0 };
        assert_eq!(big.scaled(2, 1).cover, [255, 25]);
        assert_eq!(big.scaled(4, 2), big);
        assert_eq!(Logo { w: 3, h: 1, cover: vec![90, 0, 90], bigger: 1.0 }.scaled(2, 1).cover, [60, 60]);
        let mut canvas = Image::new(3, 3, 0xFF000000);
        big.draw(&mut canvas, &Rect::new(0, 0, 3, 3), -1, 2, 0xFFFFFFFF);
        assert_eq!(canvas.row(2, 0, 3), [0xFFFFFFFF, 0xFF000000, 0xFF000000]);
    }
}
