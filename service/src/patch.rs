//! Patches (IPS, BPS and UPS): the changes that make a mod out of a game. A game is patched in memory each time that
//! it is played so, and what is on the card stays as it is.
//!
//! They are in `mistry/patches/<System>/<CRC32 of the game>/<Name>.ips`. That says all there is to know, also after
//! the game goes to another place.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::library::System;
use crate::zip::{crc_of, MOST};

const FORMATS: [&str; 3] = ["ips", "bps", "ups"];
/// It ends up in the name of the saves, after the one of the game.
const NAME: usize = 60;

/// Why a patch cannot be used. The page has its own words for each one.
pub type Wrong = &'static str;
pub const NOT_A_PATCH: Wrong = "not-a-patch";
pub const DAMAGED: Wrong = "damaged";
pub const OTHER_GAME: Wrong = "wrong-source";
pub const NOTHING: Wrong = "unchanged";

fn folder(root: &Path, system: &System) -> PathBuf {
    root.join("mistry/patches").join(system.id)
}

/// Where a patch of a game is. `game` is its CRC32, see `Sums::content`.
pub fn place(root: &Path, system: &System, game: u32, file: &str) -> PathBuf {
    folder(root, system).join(format!("{game:08X}")).join(file)
}

/// The files of the patches of a system, by the game that they are for.
pub fn all(root: &Path, system: &System) -> HashMap<u32, Vec<String>> {
    let names = |path: &Path| {
        let files = fs::read_dir(path).into_iter().flatten().flatten();
        files.filter_map(|file| file.file_name().into_string().ok()).collect::<Vec<_>>()
    };
    let folder = folder(root, system);
    let mut all = HashMap::new();
    for game in names(&folder) {
        let Ok(crc) = u32::from_str_radix(&game, 16) else { continue };
        let mut files = names(&folder.join(&game));
        files.retain(|file| is_file_name(file));
        files.sort_by_cached_key(|file| file.to_lowercase());
        if !files.is_empty() {
            all.insert(crc, files);
        }
    }
    all
}

/// Whether this is what one of the files here is called.
pub fn is_file_name(file: &str) -> bool {
    let known = |(name, format): (&str, &str)| !name.is_empty() && FORMATS.contains(&format);
    !file.starts_with('.') && !file.contains(['/', '\\', '\t', '\n', '\0']) && file.rsplit_once('.').is_some_and(known)
}

/// What a patch is called.
pub fn name(file: &str) -> &str {
    file.rsplit_once('.').map_or(file, |(name, _)| name)
}

/// What to call the file of a patch. None if nothing is left of the name.
pub fn file_name(name: &str, patch: &[u8]) -> Option<String> {
    let name: String =
        name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME).collect();
    let name = name.trim_matches(['.', ' ']);
    (!name.is_empty()).then(|| Some(format!("{name}.{}", format(patch)?)))?
}

/// By how it starts, whatever its name says.
fn format(patch: &[u8]) -> Option<&'static str> {
    let long = patch.len() >= 16;
    match patch {
        [b'P', b'A', b'T', b'C', b'H', ..] => Some("ips"),
        [b'B', b'P', b'S', b'1', ..] if long => Some("bps"),
        [b'U', b'P', b'S', b'1', ..] if long => Some("ups"),
        _ => None,
    }
}

/// The game with a patch.
pub fn apply(game: &[u8], patch: &[u8]) -> Result<Vec<u8>, Wrong> {
    let format = format(patch).ok_or(NOT_A_PATCH)?;
    if format == "ips" {
        return ips(game, patch).ok_or(DAMAGED);
    }
    // These end with the CRC32 of the game, of the result and of the patch.
    let (body, sums) = patch.split_at(patch.len() - 12);
    let sum = |i: usize| u32::from_le_bytes(sums[i * 4..][..4].try_into().unwrap());
    if crc_of(&patch[..patch.len() - 4]) != sum(2) {
        return Err(DAMAGED);
    }
    let mut from = Reader { data: body, at: 4 };
    let (before, after) = from.number().zip(from.number()).ok_or(DAMAGED)?;
    if before != game.len() || crc_of(game) != sum(0) {
        return Err(OTHER_GAME);
    }
    if after > MOST as usize {
        return Err(DAMAGED);
    }
    let out = if format == "bps" { bps(game, from, after) } else { ups(game, from, after) };
    out.filter(|out| crc_of(out) == sum(1)).ok_or(DAMAGED)
}

/// Pieces with their place. One without a length is a byte many times.
fn ips(game: &[u8], patch: &[u8]) -> Option<Vec<u8>> {
    let mut out = game.to_vec();
    let mut from = Reader { data: patch, at: 5 };
    loop {
        let place = from.take(3)?;
        if place == b"EOF" {
            break;
        }
        let start = big(place);
        let length = big(from.take(2)?);
        let (length, byte) = if length > 0 { (length, None) } else { (big(from.take(2)?), Some(from.take(1)?[0])) };
        let end = start + length;
        if out.len() < end {
            out.resize(end, 0);
        }
        match byte {
            Some(byte) => out[start..end].fill(byte),
            None => out[start..end].copy_from_slice(from.take(length)?),
        }
    }
    // Some say how long the game is in the end.
    if let (Some(length), true) = (from.take(3), from.at == patch.len()) {
        out.resize(big(length), 0);
    }
    Some(out)
}

/// Pieces of the game, of the patch and of what is already made.
fn bps(game: &[u8], mut from: Reader, size: usize) -> Option<Vec<u8>> {
    let notes = from.number()?;
    from.take(notes)?;
    let mut out = Vec::with_capacity(size);
    let (mut in_game, mut in_out) = (0, 0);
    while from.at < from.data.len() {
        let what = from.number()?;
        let length = (what >> 2) + 1;
        if length > size - out.len() {
            return None;
        }
        let mut moved = |at: usize| {
            let by = from.number()?;
            if by & 1 == 1 {
                at.checked_sub(by >> 1)
            } else {
                at.checked_add(by >> 1)
            }
        };
        match what & 3 {
            0 => out.extend_from_slice(game.get(out.len()..out.len() + length)?),
            1 => out.extend_from_slice(from.take(length)?),
            2 => {
                in_game = moved(in_game)?;
                out.extend_from_slice(game.get(in_game..in_game.checked_add(length)?)?);
                in_game += length;
            }
            _ => {
                in_out = moved(in_out)?;
                // It may go on into what it is making.
                for _ in 0..length {
                    out.push(*out.get(in_out)?);
                    in_out += 1;
                }
            }
        }
    }
    (out.len() == size).then_some(out)
}

/// What to flip, between what stays.
fn ups(game: &[u8], mut from: Reader, size: usize) -> Option<Vec<u8>> {
    let mut out = game.to_vec();
    out.resize(size, 0);
    let mut at = 0usize;
    while from.at < from.data.len() {
        at = at.checked_add(from.number()?)?;
        loop {
            let flip = from.take(1)?[0];
            if let Some(byte) = out.get_mut(at) {
                *byte ^= flip;
            }
            at = at.checked_add(1)?;
            if flip == 0 {
                break;
            }
        }
    }
    Some(out)
}

fn big(bytes: &[u8]) -> usize {
    bytes.iter().fold(0, |value, byte| value << 8 | *byte as usize)
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let bytes = self.data.get(self.at..self.at.checked_add(length)?)?;
        self.at += length;
        Some(bytes)
    }

    /// Seven bits in each byte, the last one marked. None of them can be written in two ways.
    fn number(&mut self) -> Option<usize> {
        let (mut value, mut unit) = (0usize, 1usize);
        loop {
            let byte = self.take(1)?[0] as usize;
            value = value.checked_add((byte & 0x7F).checked_mul(unit)?)?;
            if byte & 0x80 != 0 {
                return Some(value);
            }
            unit = unit.checked_mul(128)?;
            value = value.checked_add(unit)?;
        }
    }
}

/// Where a Mega Drive game keeps the sum of what comes after its first 512 bytes.
const SUM: usize = 0x18E;

/// The sum that a Mega Drive game says it has, and the one it has.
fn sums(game: &[u8]) -> Option<(u16, u16)> {
    let said = u16::from_be_bytes(game.get(SUM..SUM + 2)?.try_into().ok()?);
    let words = game.get(512..)?.as_chunks::<2>().0.iter();
    Some((said, words.fold(0, |sum: u16, word| sum.wrapping_add(u16::from_be_bytes(*word)))))
}

fn has_sum(system: &System) -> bool {
    ["MegaDrive", "S32X"].contains(&system.id)
}

/// Many Mega Drive games stop on a red screen when their sum is wrong, and many patches do not care: emulators do not
/// either. Nothing is done to a game that had it wrong before.
pub fn fix_sum(system: &System, before: &[u8], after: &mut [u8]) {
    if !has_sum(system) || sums(before).is_none_or(|(said, is)| said != is) {
        return;
    }
    if let Some((_, is)) = sums(after) {
        after[SUM..SUM + 2].copy_from_slice(&is.to_be_bytes());
    }
}

/// Whether an IPS, which does not say what it is for, is likely for another version: it brings the sum of the game that
/// it makes, and it is not the one of this.
pub fn is_doubtful(system: &System, before: &[u8], after: &[u8]) -> bool {
    let sums = sums(before).zip(sums(after));
    has_sum(system) && sums.is_some_and(|((old, _), (said, is))| said != old && said != is)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::library::system;

    fn number(mut value: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while value > 0x7F {
            out.push((value & 0x7F) as u8);
            value = (value >> 7) - 1;
        }
        out.push(value as u8 | 0x80);
        out
    }

    fn sealed(body: Vec<u8>, before: &[u8], after: &[u8]) -> Vec<u8> {
        let mut out = body;
        out.extend(crc_of(before).to_le_bytes());
        out.extend(crc_of(after).to_le_bytes());
        out.extend(crc_of(&out).to_le_bytes());
        out
    }

    /// An IPS that writes these bytes there.
    pub fn ips_of(pieces: &[(usize, &[u8])]) -> Vec<u8> {
        let mut out = b"PATCH".to_vec();
        for (at, data) in pieces {
            out.extend(&(*at as u32).to_be_bytes()[1..]);
            out.extend((data.len() as u16).to_be_bytes());
            out.extend(*data);
        }
        out.extend(b"EOF");
        out
    }

    fn game() -> Vec<u8> {
        (0..64).collect()
    }

    #[test]
    fn ips_writes_repeats_grows_and_cuts() {
        let mut patch = ips_of(&[(2, &[0xAA, 0xBB]), (70, &[0xDD])]);
        let end = patch.len() - 3;
        patch.splice(end..end, [0, 0, 10, 0, 0, 0, 3, 0xCC]);
        let out = apply(&game(), &patch).unwrap();
        assert_eq!(out.len(), 71);
        assert_eq!(out[..5], [0, 1, 0xAA, 0xBB, 4]);
        assert_eq!(out[9..14], [9, 0xCC, 0xCC, 0xCC, 13]);
        assert_eq!(out[63..], [63, 0, 0, 0, 0, 0, 0, 0xDD]);
        patch.extend([0, 0, 32]);
        assert_eq!(apply(&game(), &patch).unwrap().len(), 32);
        for cut in 5..end {
            assert_eq!(apply(&game(), &patch[..cut]), Err(DAMAGED), "{cut}");
        }
        assert_eq!(apply(&game(), b"PK\x03\x04 and more than that"), Err(NOT_A_PATCH));
        assert_eq!(apply(&game(), b""), Err(NOT_A_PATCH));
    }

    #[test]
    fn bps_copies_from_everywhere() {
        let game = game();
        let mut after = game[..8].to_vec();
        after.extend([0xF0, 0xF1, 0xF2]);
        after.extend(&game[40..50]);
        after.extend([0xF0, 0xF1, 0xF2, 0xF0, 0xF1]); // two bytes more than there were
        after.extend(&game[26..64]);
        after.extend(&game[45..47]);
        let action = |what: usize, length: usize| number((length - 1) << 2 | what);
        let mut body = b"BPS1".to_vec();
        for part in [
            number(64),
            number(after.len()),
            number(2),
            b"hi".to_vec(),
            action(0, 8),
            action(1, 3),
            vec![0xF0, 0xF1, 0xF2],
            action(2, 10),
            number(40 << 1),
            action(3, 3),
            number(8 << 1),
            action(3, 2),
            number(3 << 1 | 1),
            action(0, 38),
            action(2, 2),
            number(5 << 1 | 1),
        ] {
            body.extend(part);
        }
        let patch = sealed(body, &game, &after);
        assert_eq!(apply(&game, &patch), Ok(after.clone()));
        assert_eq!(apply(&after, &patch), Err(OTHER_GAME));
        let mut broken = patch.clone();
        broken[9] ^= 1;
        assert_eq!(apply(&game, &broken), Err(DAMAGED));
        // One that goes out of the game, with its own sum right.
        for body in [[action(2, 9), number(60 << 1)], [action(3, 2), number(5 << 1)], [action(2, 1), number(3)]] {
            let start = [b"BPS1".to_vec(), number(64), number(9), number(0)].concat();
            assert_eq!(apply(&game, &sealed([start, body.concat()].concat(), &game, &game)), Err(DAMAGED));
        }
    }

    #[test]
    fn ups_flips() {
        let game = game();
        let mut after = game.clone();
        (after[5], after[6]) = (0x55, 0x66);
        after.extend([0, 0, 0x77, 0]);
        let mut body = b"UPS1".to_vec();
        for part in [number(64), number(68), number(5), vec![5 ^ 0x55, 6 ^ 0x66, 0], number(66 - 8), vec![0x77, 0]] {
            body.extend(part);
        }
        assert_eq!(apply(&game, &sealed(body.clone(), &game, &after)), Ok(after));
        assert_eq!(apply(&game, &sealed(body, &game, &game)), Err(DAMAGED));
    }

    #[test]
    fn numbers_of_any_size() {
        for value in [0, 1, 127, 128, 129, 16_511, 16_512, 5_000_000] {
            assert_eq!(Reader { data: &number(value), at: 0 }.number(), Some(value));
        }
        assert_eq!(Reader { data: &[0x7F; 40], at: 0 }.number(), None);
    }

    #[test]
    fn a_mega_drive_game_keeps_a_right_sum() {
        let (mega_drive, snes) = (system("MegaDrive").unwrap(), system("SNES").unwrap());
        let mut before = vec![1; 1024];
        before[SUM..SUM + 2].copy_from_slice(&[0, 0]); // 256 times 0x0101
        assert_eq!(sums(&before), Some((0, 0x0100)));
        let mut after = before.clone();
        after[600] = 9;
        fix_sum(mega_drive, &before, &mut after);
        assert_eq!(after[SUM..SUM + 2], [0, 0], "it was wrong before");
        before[SUM..SUM + 2].copy_from_slice(&[1, 0]);
        after[SUM..SUM + 2].copy_from_slice(&[1, 0]);
        assert!(!is_doubtful(mega_drive, &before, &after), "it says nothing of the sum");
        fix_sum(snes, &before, &mut after);
        assert_eq!(after[SUM..SUM + 2], [1, 0]);
        fix_sum(mega_drive, &before, &mut after);
        assert_eq!(after[SUM..SUM + 2], [9, 0]);
        assert!(!is_doubtful(mega_drive, &before, &after));
        after[SUM] = 3;
        assert!(is_doubtful(mega_drive, &before, &after) && !is_doubtful(snes, &before, &after));
        fix_sum(mega_drive, &[1], &mut [1]);
    }

    #[test]
    fn names_that_can_be_a_file() {
        let patch = ips_of(&[]);
        assert_eq!(file_name(" Pyron: CH/v2 ", &patch).as_deref(), Some("Pyron CH v2.ips"));
        assert_eq!(file_name("../..", &patch), None);
        assert_eq!(file_name("a", b"no"), None);
        assert_eq!(file_name(&"ñ".repeat(200), &patch).map(|name| name.chars().count()), Some(64));
        assert!(is_file_name("Pyron v2.1.ips") && !is_file_name("../a.ips") && !is_file_name(".ips"));
        assert_eq!(name("Pyron v2.1.ips"), "Pyron v2.1");
    }
}
