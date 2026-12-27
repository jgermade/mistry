//! Reads what xdelta compresses: xz files with one block of LZMA2, that come in pieces.

/// The probabilities that a match can use.
const ODDS: u16 = 1 << 10;
const STATES: usize = 12;
const PLACES: usize = 16;

/// A whole file is never there at once, so it goes on where it was.
#[derive(Default)]
pub struct Xz {
    started: bool,
    lzma: Option<Lzma>,
    /// Everything until now, as what comes repeats parts of it.
    out: Vec<u8>,
}

impl Xz {
    /// The next `length` bytes. None when this is damaged, or something else.
    pub fn read(&mut self, mut data: &[u8], length: usize) -> Option<&[u8]> {
        if !self.started {
            data = after_head(data)?;
            self.started = true;
        }
        let start = self.out.len();
        let end = start.checked_add(length)?;
        while self.out.len() < end {
            let control = *data.first()?;
            let number = |at: usize| Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize + 1);
            match control {
                1 | 2 => {
                    let size = number(1)?;
                    self.out.extend(data.get(3..3 + size)?);
                    data = &data[3 + size..];
                }
                0x80.. => {
                    let size = ((control as usize & 0x1F) << 16) + number(1)?;
                    let packed = number(3)?;
                    let start = if control >= 0xC0 {
                        self.lzma = Some(Lzma::new(*data.get(5)?)?);
                        6
                    } else {
                        if control >= 0xA0 {
                            self.lzma.as_mut()?.reset();
                        }
                        5
                    };
                    let until = self.out.len() + size;
                    if until > end {
                        return None;
                    }
                    self.lzma.as_mut()?.decode(data.get(start..start + packed)?, &mut self.out, until)?;
                    data = &data[start + packed..];
                }
                _ => return None,
            }
        }
        (self.out.len() == end).then(|| &self.out[start..])
    }
}

/// What comes after the head of the file and the one of its block, which only says that it is LZMA2.
fn after_head(data: &[u8]) -> Option<&[u8]> {
    let block = data.strip_prefix(b"\xFD7zXZ\0")?.get(6..)?;
    let size = (*block.first()? as usize + 1) * 4;
    let head = block.get(..size)?;
    // One filter, no sizes, then its number and the size of the dictionary, which is not needed.
    (size > 4 && head[1] == 0 && head[2] == 0x21).then(|| &block[size..])
}

struct Lzma {
    /// Bits of the byte before, and of the place, that choose the odds of a byte.
    before: u32,
    place: u32,
    /// Bits of the place for everything else.
    aligned: usize,
    odds: Odds,
    state: usize,
    /// The last four distances, less one.
    last: [usize; 4],
}

struct Odds {
    bytes: Vec<u16>,
    is_match: [[u16; PLACES]; STATES],
    is_again: [u16; STATES],
    is_again_other: [u16; STATES],
    is_again_long: [[u16; PLACES]; STATES],
    is_second: [u16; STATES],
    is_third: [u16; STATES],
    length: Lengths,
    length_again: Lengths,
    slots: [[u16; 64]; 4],
    middle: [u16; 128],
    end: [u16; 16],
}

struct Lengths {
    long: u16,
    longer: u16,
    short: [[u16; 8]; PLACES],
    middle: [[u16; 8]; PLACES],
    rest: [u16; 256],
}

impl Lengths {
    fn new() -> Lengths {
        Lengths { long: ODDS, longer: ODDS, short: [[ODDS; 8]; PLACES], middle: [[ODDS; 8]; PLACES], rest: [ODDS; 256] }
    }

    fn read(&mut self, from: &mut Bits, place: usize) -> Option<usize> {
        Some(if from.bit(&mut self.long)? == 0 {
            from.tree(&mut self.short[place])?
        } else if from.bit(&mut self.longer)? == 0 {
            8 + from.tree(&mut self.middle[place])?
        } else {
            16 + from.tree(&mut self.rest)?
        })
    }
}

impl Odds {
    fn new(bytes: usize) -> Odds {
        Odds {
            bytes: vec![ODDS; bytes],
            is_match: [[ODDS; PLACES]; STATES],
            is_again: [ODDS; STATES],
            is_again_other: [ODDS; STATES],
            is_again_long: [[ODDS; PLACES]; STATES],
            is_second: [ODDS; STATES],
            is_third: [ODDS; STATES],
            length: Lengths::new(),
            length_again: Lengths::new(),
            slots: [[ODDS; 64]; 4],
            middle: [ODDS; 128],
            end: [ODDS; 16],
        }
    }
}

/// The bits, by how likely each one was.
struct Bits<'a> {
    data: std::slice::Iter<'a, u8>,
    range: u32,
    code: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Option<Bits<'a>> {
        let (first, rest) = data.split_first_chunk::<5>()?;
        (first[0] == 0).then(|| Bits {
            data: rest.iter(),
            range: u32::MAX,
            code: u32::from_be_bytes([first[1], first[2], first[3], first[4]]),
        })
    }

    #[inline]
    fn fill(&mut self) -> Option<()> {
        if self.range < 1 << 24 {
            self.range <<= 8;
            self.code = self.code << 8 | *self.data.next()? as u32;
        }
        Some(())
    }

    #[inline]
    fn bit(&mut self, odds: &mut u16) -> Option<usize> {
        self.fill()?;
        let bound = (self.range >> 11) * *odds as u32;
        Some(if self.code < bound {
            self.range = bound;
            *odds += (2048 - *odds) >> 5;
            0
        } else {
            self.range -= bound;
            self.code -= bound;
            *odds -= *odds >> 5;
            1
        })
    }

    /// As many bits as the odds are for, the highest one first.
    fn tree(&mut self, odds: &mut [u16]) -> Option<usize> {
        let mut at = 1;
        while at < odds.len() {
            at = at << 1 | self.bit(&mut odds[at])?;
        }
        Some(at - odds.len())
    }

    /// The lowest one first.
    fn turned(&mut self, odds: &mut [u16], bits: u32) -> Option<usize> {
        let (mut at, mut out) = (1, 0);
        for i in 0..bits {
            let bit = self.bit(odds.get_mut(at)?)?;
            at = at << 1 | bit;
            out |= bit << i;
        }
        Some(out)
    }

    /// Bits that can be anything.
    fn plain(&mut self, bits: u32) -> Option<usize> {
        let mut out = 0;
        for _ in 0..bits {
            self.fill()?;
            self.range >>= 1;
            let bit = self.code >= self.range;
            if bit {
                self.code -= self.range;
            }
            out = out << 1 | bit as usize;
        }
        Some(out)
    }
}

impl Lzma {
    fn new(settings: u8) -> Option<Lzma> {
        let (before, rest) = (settings as u32 % 9, settings as u32 / 9);
        let (place, aligned) = (rest % 5, rest / 5);
        (aligned < 5 && before + place <= 4).then(|| Lzma {
            before,
            place,
            aligned: (1 << aligned) - 1,
            odds: Odds::new(0x300 << (before + place)),
            state: 0,
            last: [0; 4],
        })
    }

    fn reset(&mut self) {
        self.odds = Odds::new(self.odds.bytes.len());
        (self.state, self.last) = (0, [0; 4]);
    }

    /// Adds to `out` until it is `until` long.
    fn decode(&mut self, data: &[u8], out: &mut Vec<u8>, until: usize) -> Option<()> {
        let mut from = Bits::new(data)?;
        while out.len() < until {
            let place = out.len() & self.aligned;
            let odds = &mut self.odds;
            if from.bit(&mut odds.is_match[self.state][place])? == 0 {
                self.byte(&mut from, out)?;
                continue;
            }
            let length = if from.bit(&mut odds.is_again[self.state])? == 0 {
                let length = odds.length.read(&mut from, place)?;
                let distance = Self::distance(odds, &mut from, length)?;
                self.last = [distance, self.last[0], self.last[1], self.last[2]];
                self.state = if self.state < 7 { 7 } else { 10 };
                length + 2
            } else {
                if from.bit(&mut odds.is_again_other[self.state])? == 0 {
                    if from.bit(&mut odds.is_again_long[self.state][place])? == 0 {
                        self.state = if self.state < 7 { 9 } else { 11 };
                        out.push(*out.get(out.len().checked_sub(self.last[0] + 1)?)?);
                        continue;
                    }
                } else {
                    let which = match from.bit(&mut odds.is_second[self.state])? {
                        0 => 1,
                        _ => 2 + from.bit(&mut odds.is_third[self.state])?,
                    };
                    self.last[..=which].rotate_right(1);
                }
                self.state = if self.state < 7 { 8 } else { 11 };
                odds.length_again.read(&mut from, place)? + 2
            };
            let start = out.len().checked_sub(self.last[0].checked_add(1)?)?;
            if length > until - out.len() {
                return None;
            }
            // It may go on into what it is making.
            for at in start..start + length {
                out.push(out[at]);
            }
        }
        Some(())
    }

    fn byte(&mut self, from: &mut Bits, out: &mut Vec<u8>) -> Option<()> {
        let before = out.last().map_or(0, |byte| *byte as usize);
        let place = out.len() & ((1 << self.place) - 1);
        let odds = &mut self.odds.bytes[0x300 * ((place << self.before) + (before >> (8 - self.before)))..][..0x300];
        let mut at = 1;
        if self.state >= 7 {
            // After a match, the byte that would have been next is a likely one not to come.
            let mut other = *out.get(out.len().checked_sub(self.last[0] + 1)?)? as usize;
            while at < 0x100 {
                let expected = other >> 7 & 1;
                other <<= 1;
                let bit = from.bit(&mut odds[((1 + expected) << 8) + at])?;
                at = at << 1 | bit;
                if bit != expected {
                    break;
                }
            }
        }
        while at < 0x100 {
            at = at << 1 | from.bit(&mut odds[at])?;
        }
        out.push(at as u8);
        self.state = match self.state {
            0..4 => 0,
            4..10 => self.state - 3,
            _ => self.state - 6,
        };
        Some(())
    }

    fn distance(odds: &mut Odds, from: &mut Bits, length: usize) -> Option<usize> {
        let slot = from.tree(&mut odds.slots[length.min(3)])?;
        if slot < 4 {
            return Some(slot);
        }
        let bits = (slot >> 1) as u32 - 1;
        let start = (2 | (slot & 1)) << bits;
        Some(if slot < 14 {
            start + from.turned(&mut odds.middle[start - slot..], bits)?
        } else {
            let high = from.plain(bits - 4)?;
            start.checked_add(high << 4)?.checked_add(from.turned(&mut odds.end, 4)?)?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    include!("../testdata/lzma.rs");

    #[test]
    fn reads_what_xz_made() {
        let mut xz = Xz::default();
        let text = text();
        // In two pieces, as xdelta gives them.
        assert!(xz.read(&PACKED[..CUT], 1500).unwrap() == &text[..1500]);
        assert!(xz.read(&PACKED[CUT..], text.len() - 1500).unwrap() == &text[1500..]);
        assert!(xz.read(&[0], 1).is_none());
    }

    #[test]
    fn damaged_ones_are_refused_or_at_least_end() {
        for cut in 0..CUT {
            assert!(Xz::default().read(&PACKED[..cut], 1500).is_none(), "{cut}");
        }
        for at in 0..CUT {
            let mut data = PACKED[..CUT].to_vec();
            data[at] ^= 0x55;
            let _ = Xz::default().read(&data, 1500);
        }
    }
}
