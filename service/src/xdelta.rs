//! Applies xdelta patches (VCDIFF, RFC 3284, with what xdelta3 adds to it).

use std::sync::OnceLock;

use crate::lzma::Xz;
use crate::patch::{Wrong, COMPRESSED, DAMAGED, OTHER_GAME};
use crate::zip::MOST;

pub const MAGIC: &[u8] = b"\xD6\xC3\xC4\0";

/// What one byte asks for: two things, each with its size, or 0 when it comes after.
type Pair = [(What, u8); 2];

#[derive(Clone, Copy, PartialEq)]
enum What {
    Nothing,
    /// New bytes.
    Add,
    /// The same one many times.
    Run,
    /// From the game, or from what is already made, with this way to say the place.
    Copy(u8),
}

fn pairs() -> &'static [Pair] {
    static PAIRS: OnceLock<Vec<Pair>> = OnceLock::new();
    PAIRS.get_or_init(|| {
        use What::*;
        let one = |what, size| [(what, size), (Nothing, 0)];
        let mut all = vec![one(Run, 0)];
        all.extend((0..=17).map(|size| one(Add, size)));
        for way in 0..9 {
            all.push(one(Copy(way), 0));
            all.extend((4..=18).map(|size| one(Copy(way), size)));
        }
        for way in 0..9 {
            let longest = if way < 6 { 6 } else { 4 };
            all.extend((1..=4).flat_map(|add| (4..=longest).map(move |copy| [(Add, add), (Copy(way), copy)])));
        }
        all.extend((0..9).map(|way| [(Copy(way), 4), (Add, 1)]));
        all
    })
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    /// Seven bits in each byte, all marked but the last one.
    fn number(&mut self) -> Option<usize> {
        let mut value = 0u64;
        loop {
            let byte = self.byte()?;
            value = value << 7 | (byte & 0x7F) as u64;
            if value > u32::MAX as u64 {
                return None;
            }
            if byte & 0x80 == 0 {
                return Some(value as usize);
            }
        }
    }
}

/// The places that were used last, which is a short way to say one close to them.
struct Places {
    near: [usize; 4],
    next: usize,
    same: [usize; 3 * 256],
}

impl Places {
    fn read(&mut self, way: u8, from: &mut Reader, here: usize) -> Option<usize> {
        let place = match way {
            0 => from.number()?,
            1 => here.checked_sub(from.number()?)?,
            2..=5 => self.near[way as usize - 2].checked_add(from.number()?)?,
            _ => self.same[(way as usize - 6) * 256 + from.byte()? as usize],
        };
        self.near[self.next] = place;
        self.next = (self.next + 1) % 4;
        self.same[place % self.same.len()] = place;
        (place < here).then_some(place)
    }
}

pub fn apply(game: &[u8], patch: &[u8]) -> Result<Vec<u8>, Wrong> {
    let mut from = Reader(patch.strip_prefix(MAGIC).ok_or(DAMAGED)?);
    let flags = from.byte().ok_or(DAMAGED)?;
    // A table of its own: nothing that is known makes them.
    if flags & 2 != 0 {
        return Err(DAMAGED);
    }
    if flags & 1 != 0 && from.byte() != Some(2) {
        return Err(COMPRESSED);
    }
    if flags & 4 != 0 {
        let notes = from.number().ok_or(DAMAGED)?;
        from.take(notes).ok_or(DAMAGED)?;
    }
    let mut out = Vec::new();
    // Each kind of thing is compressed on its own, from the beginning to the end of the patch.
    let mut packed: [Xz; 3] = Default::default();
    while !from.0.is_empty() {
        window(game, &mut from, &mut packed, &mut out)?;
    }
    // It was cut before the first one.
    if out.is_empty() {
        return Err(DAMAGED);
    }
    Ok(out)
}

fn window(game: &[u8], from: &mut Reader, packed: &mut [Xz; 3], out: &mut Vec<u8>) -> Result<(), Wrong> {
    let flags = from.byte().ok_or(DAMAGED)?;
    let mut number = || from.number().ok_or(DAMAGED);
    let (length, start) = if flags & 3 != 0 { (number()?, number()?) } else { (0, 0) };
    number()?; // how long the rest is
    let size = number()?;
    if out.len().saturating_add(size) as u64 > MOST {
        return Err(DAMAGED);
    }
    let kinds = from.byte().ok_or(DAMAGED)?;
    let mut lengths = [0; 3];
    for length in &mut lengths {
        *length = from.number().ok_or(DAMAGED)?;
    }
    let sum = if flags & 4 != 0 { Some(from.take(4).ok_or(DAMAGED)?) } else { None };

    let mut parts: [&[u8]; 3] = [&[]; 3];
    for (i, (part, xz)) in parts.iter_mut().zip(packed).enumerate() {
        *part = from.take(lengths[i]).ok_or(DAMAGED)?;
        if kinds & 1 << i != 0 {
            let mut inside = Reader(part);
            let length = inside.number().filter(|length| *length as u64 <= MOST).ok_or(DAMAGED)?;
            *part = xz.read(inside.0, length).ok_or(DAMAGED)?;
        }
    }
    // Some parts come from what was made before, and not from the game.
    let source = start.checked_add(length).ok_or(DAMAGED)?;
    let earlier;
    let source = if flags & 2 != 0 {
        earlier = out.get(start..source).ok_or(DAMAGED)?.to_vec();
        &earlier[..]
    } else {
        game.get(start..source).ok_or(OTHER_GAME)?
    };
    let begin = out.len();
    fill(source, parts, size, out).ok_or(DAMAGED)?;
    // It does not say which game it is for. This is how it shows.
    if sum.is_some_and(|sum| sum != adler32(&out[begin..]).to_be_bytes()) {
        return Err(OTHER_GAME);
    }
    Ok(())
}

fn fill(source: &[u8], [new, orders, places]: [&[u8]; 3], size: usize, out: &mut Vec<u8>) -> Option<()> {
    let (mut new, mut orders, mut from) = (Reader(new), Reader(orders), Reader(places));
    let mut places = Places { near: [0; 4], next: 0, same: [0; 3 * 256] };
    let begin = out.len();
    out.reserve(size);
    while let Some(order) = orders.byte() {
        for (what, length) in pairs()[order as usize] {
            if what == What::Nothing {
                continue;
            }
            let length = if length == 0 { orders.number()? } else { length as usize };
            let made = out.len() - begin;
            if length > size - made {
                return None;
            }
            match what {
                What::Nothing => {}
                What::Add => out.extend(new.take(length)?),
                What::Run => out.resize(out.len() + length, new.byte()?),
                What::Copy(way) => {
                    let place = places.read(way, &mut from, source.len() + made)?;
                    let old = source.get(place..).unwrap_or_default();
                    let old = &old[..old.len().min(length)];
                    out.extend(old);
                    // It may go on into what it is making.
                    let at = begin + (place + old.len()).saturating_sub(source.len());
                    for at in at..at + length - old.len() {
                        out.push(*out.get(at)?);
                    }
                }
            }
        }
    }
    (out.len() - begin == size).then_some(())
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // As many as fit in 32 bits before the rest is taken.
    for part in data.chunks(5552) {
        for byte in part {
            a += *byte as u32;
            b += a;
        }
        (a, b) = (a % 65521, b % 65521);
    }
    b << 16 | a
}

#[cfg(test)]
mod tests {
    use super::*;

    include!("../testdata/xdelta.rs");

    #[test]
    fn what_xdelta3_made() {
        let (game, after) = (game(), after());
        for (name, patch) in [("lzma", LZMA), ("plain", PLAIN)] {
            assert!(apply(&game, patch) == Ok(after.clone()), "{name}");
            let mut other = game.clone();
            other[100] ^= 1;
            assert!(apply(&other, patch) == Err(OTHER_GAME), "{name}");
            assert!(apply(&game[..3000], patch) == Err(OTHER_GAME), "{name}");
            for cut in 4..patch.len() {
                // Nothing says how many windows there are, so one can be missing.
                let out = apply(&game, &patch[..cut]);
                assert!(
                    out.is_err() || out.is_ok_and(|out| !out.is_empty() && after.starts_with(&out)),
                    "{name} {cut}"
                );
                let mut broken = patch.to_vec();
                broken[cut] ^= 0x41;
                let _ = apply(&game, &broken);
            }
        }
        assert!(apply(&game, DJW) == Err(COMPRESSED));
    }

    #[test]
    fn the_table_has_an_order_for_each_byte() {
        assert_eq!(pairs().len(), 256);
        assert!(pairs()[163] == [(What::Add, 1), (What::Copy(0), 4)]);
        assert!(pairs()[235] == [(What::Add, 1), (What::Copy(6), 4)]);
        assert!(pairs()[255] == [(What::Copy(8), 4), (What::Add, 1)]);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }
}
