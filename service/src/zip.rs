//! What is inside a zip, the CRC32 that catalogues know a game by, and writing zips.

use std::borrow::Cow;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::nes;

/// A CRC32 being worked out.
pub struct Crc {
    table: [u32; 256],
    state: u32,
}

impl Crc {
    pub fn new() -> Crc {
        let table = std::array::from_fn(|i| {
            (0..8).fold(i as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 })
        });
        Crc { table, state: !0 }
    }

    pub fn add(&mut self, data: &[u8]) {
        for &byte in data {
            self.state = self.table[((self.state ^ byte as u32) & 255) as usize] ^ (self.state >> 8);
        }
    }

    pub fn value(&self) -> u32 {
        !self.state
    }
}

pub fn crc_of(data: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.add(data);
    crc.value()
}

/// The CRC32 of what follows `head`, from the one of both together: `rest` is its length. The rest
/// does not have to be read, which inside a zip would mean unpacking the whole game.
pub fn crc_after(whole: u32, head: &[u8], rest: u64) -> u32 {
    let mut crc = Crc::new();
    crc.add(head);
    // Adding a zero byte is a linear step, so many of them are its square, squared again and again.
    let times = |matrix: &[u32; 32], vector: u32| {
        (0..32).filter(|bit| vector >> bit & 1 == 1).fold(0, |sum, bit| sum ^ matrix[bit])
    };
    let squared = |matrix: &[u32; 32]| std::array::from_fn(|bit| times(matrix, matrix[bit]));
    let mut step: [u32; 32] = std::array::from_fn(|bit| if bit == 0 { 0xEDB8_8320 } else { 1 << (bit - 1) });
    for _ in 0..3 {
        step = squared(&step);
    }
    let (mut moved, mut left) = (crc.value(), rest);
    while left > 0 {
        if left & 1 == 1 {
            moved = times(&step, moved);
        }
        step = squared(&step);
        left >>= 1;
    }
    whole ^ moved
}

/// How a catalogue may know a file: as it is, or without what some tools did to the game: a header
/// before it or, in Mega Drive, its bytes out of place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sums {
    pub crc: u32,
    pub bare: Option<u32>,
    pub inner: Option<Inner>,
}

/// What a game says of itself, which a changed one usually keeps: its title and, in Mega Drive, its code.
#[derive(Clone, Debug, PartialEq)]
pub struct Inner {
    pub code: String,
    pub title: String,
}

impl Inner {
    /// From the first bytes of a game, with them in place.
    fn mega_drive(head: &[u8]) -> Option<Inner> {
        let console = head.get(0x100..0x110)?;
        if !console.windows(4).any(|word| word == b"SEGA") {
            return None;
        }
        let text = |from: usize, to: usize| {
            let known = |b: &u8| if b.is_ascii_alphanumeric() || b"-&'.!".contains(b) { *b as char } else { ' ' };
            let text: String = head.get(from..to).unwrap_or_default().iter().map(known).collect();
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        // The title for Japan is often in letters that nothing else is written in.
        let title = Some(text(0x150, 0x180)).filter(|title| !title.is_empty()).unwrap_or_else(|| text(0x120, 0x150));
        Some(Inner { code: text(0x180, 0x18E), title })
    }

    /// From the first 64 KB of a Super Nintendo game, without the header of a copier. What it says is at the
    /// end of the first 32 KB, or of the first 64, and nothing marks which.
    fn super_nintendo(head: &[u8]) -> Option<Inner> {
        let read = |at: usize, wide: u8| {
            let about = head.get(at..at + 32)?;
            let (title, mode) = (&about[..21], about[21]);
            // The sum of the game is there twice, once upside down.
            let summed = (28..30).all(|i| about[i] ^ about[i + 2] == 0xFF);
            let mapped = mode & 0xE0 == 0x20 && mode & 1 == wide;
            let last = title.iter().rposition(|b| !b" \0\xFF".contains(b))?;
            // The upper half has the Japanese letters, half as wide.
            let letter = |b: &u8| match *b {
                b if b.is_ascii_alphanumeric() || b"-&'.!".contains(&b) => Some(b as char),
                b' '..=b'~' => Some(' '),
                b @ 0xA1..=0xDF => char::from_u32(0xFF61 + (b - 0xA1) as u32),
                _ => None,
            };
            let text = title[..=last].iter().map(letter).collect::<Option<String>>()?;
            let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let sure = 2 * summed as u8 + mapped as u8;
            (sure > 0 && !title.is_empty()).then_some((sure, title))
        };
        let (low, high) = (read(0x7FC0, 0), read(0xFFC0, 1));
        let best = if high.as_ref().map(|h| h.0) > low.as_ref().map(|l| l.0) { high } else { low };
        best.map(|(_, title)| Inner { code: String::new(), title })
    }

    fn read(name: &str, size: u64, head: &[u8]) -> Option<Inner> {
        let console = if may_be_mega_drive(name) { Inner::mega_drive(head) } else { None };
        console.or_else(|| {
            let copied = size % 1024 == HEAD as u64;
            may_be_super_nintendo(name).then(|| Inner::super_nintendo(head.get(if copied { HEAD } else { 0 }..)?))?
        })
    }
}

/// The header of a copier, and also what is read of a Mega Drive game.
pub const HEAD: usize = 512;

/// How much of the beginning `Sums::of` needs.
fn head_length(name: &str, size: u64) -> usize {
    match header_length(name, size) {
        _ if may_be_super_nintendo(name) => HEAD + (64 << 10),
        _ if may_be_mega_drive(name) => HEAD,
        length => length,
    }
}

/// How long the header of a file with this name and size would be. Most games never have one, and
/// then there is no need to read them.
fn header_length(name: &str, size: u64) -> usize {
    let extension = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    match extension.as_str() {
        "nes" | "fds" => 16,
        "lnx" => 64,
        "a78" => 128,
        // Copiers wrote 512 bytes before games that come in whole blocks.
        "smc" | "sfc" | "pce" | "sgx" | "sms" | "gg" if size % 1024 == 512 => 512,
        _ => 0,
    }
}

/// Some copiers wrote Mega Drive games in blocks, after a header: first the odd bytes of each one, and
/// then the even ones. The core cannot read them.
const BLOCK: usize = 16 << 10;

/// Whether a file with this name and size could be one of those, so its beginning has to be looked at.
pub fn may_be_swapped(name: &str, size: u64) -> bool {
    may_be_mega_drive(name) && (BLOCK as u64..=MOST).contains(&size) && size % BLOCK as u64 == HEAD as u64
}

fn may_be_mega_drive(name: &str) -> bool {
    let extension = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    ["smd", "md", "gen", "bin"].contains(&extension.as_str())
}

fn may_be_super_nintendo(name: &str) -> bool {
    let extension = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    ["sfc", "smc", "bin"].contains(&extension.as_str())
}

/// How the header of such a file starts. The ones of Super Nintendo have a 4 after this, and nothing out of place.
fn is_swapped(head: &[u8]) -> bool {
    head.get(8..10) == Some(&[0xAA, 0xBB]) && head.get(10) != Some(&4)
}

/// The game as it was in its cartridge. None when it is not one of those.
fn in_place(data: &[u8]) -> Option<Vec<u8>> {
    let swapped = is_swapped(data) && data.len() % BLOCK == HEAD;
    swapped.then(|| {
        let blocks = data[HEAD..].as_chunks::<BLOCK>().0.iter().map(|block| block.split_at(BLOCK / 2));
        blocks.flat_map(|(odd, even)| even.iter().zip(odd).flat_map(|(even, odd)| [*even, *odd])).collect()
    })
}

/// A game as patches are made for: with its bytes in place and without the header of a copier.
pub fn cartridge(name: &str, data: Vec<u8>) -> Vec<u8> {
    match in_place(&data) {
        Some(game) if may_be_mega_drive(name) => game,
        _ if header_length(name, data.len() as u64) == HEAD => data[HEAD..].to_vec(),
        _ if may_be_nintendo_64(name) => big_endian(data),
        _ => data,
    }
}

fn may_be_nintendo_64(name: &str) -> bool {
    let extension = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    ["n64", "v64", "z64"].contains(&extension.as_str())
}

/// Some copiers of Nintendo 64 games wrote the bytes of each word in another order. The core knows by how they start, but a
/// patch does not.
fn big_endian(mut data: Vec<u8>) -> Vec<u8> {
    match data.get(..4) {
        Some([0x37, 0x80, 0x40, 0x12]) => data.as_chunks_mut::<2>().0.iter_mut().for_each(|pair| pair.reverse()),
        Some([0x40, 0x12, 0x37, 0x80]) => data.as_chunks_mut::<4>().0.iter_mut().for_each(|word| word.reverse()),
        _ => {}
    }
    data
}

impl Sums {
    /// What tells a game from others, whatever tools did to its file.
    pub fn content(&self) -> u32 {
        self.bare.unwrap_or(self.crc)
    }

    /// Of a NES game, for which it has to be whole. `code` has the CRC32 without what is repeated.
    fn of_nes(crc: u32, data: &[u8]) -> Option<Sums> {
        let bodies = nes::bodies(data)?;
        let code = bodies.get(1).map_or(String::new(), |short| format!("={:08X}", crc_of(short)));
        let title = nes::title(data).unwrap_or_default();
        let inner = Some(Inner { code, title }).filter(|inner| !inner.code.is_empty() || !inner.title.is_empty());
        Some(Sums { crc, bare: Some(crc_of(&bodies[0])), inner })
    }

    pub fn of(name: &str, crc: u32, size: u64, head: &[u8]) -> Sums {
        let length = header_length(name, size);
        let marked = match length {
            16 => head.starts_with(b"NES\x1A") || head.starts_with(b"FDS\x1A"),
            64 => head.starts_with(b"LYNX"),
            128 => head.get(1..10) == Some(b"ATARI7800"),
            _ => true,
        };
        let bare = head.get(..length).filter(|_| marked && length > 0 && size > length as u64);
        let inner = Inner::read(name, size, head);
        Sums { crc, bare: bare.map(|head| crc_after(crc, head, size - length as u64)), inner }
    }
}

pub struct Member {
    pub name: String,
    pub crc: u32,
    pub size: u64,
    /// How much it takes in the zip.
    pub packed: u64,
    method: u16,
    at: u64,
}

pub struct Zip {
    file: fs::File,
    pub comment: Vec<u8>,
    pub members: Vec<Member>,
}

impl Zip {
    /// None when it is not a zip that can be read.
    pub fn open(path: &Path) -> Option<Zip> {
        let mut file = fs::File::open(path).ok()?;
        let size = file.seek(SeekFrom::End(0)).ok()?;
        // Nearly every zip ends without a comment, so a short read is enough.
        let mut tail = Vec::new();
        let mut end = None;
        for length in [1024, 22 + 65535] {
            file.seek(SeekFrom::Start(size.saturating_sub(length))).ok()?;
            tail.clear();
            file.read_to_end(&mut tail).ok()?;
            end = tail.windows(4).rposition(|w| w == b"PK\x05\x06");
            if end.is_some() {
                break;
            }
        }
        let end = tail.get(end?..)?;
        let comment = end.get(22..)?.to_vec();
        let (length, start) = (u32_at(end, 12)?, u32_at(end, 16)?);
        if length > 16 << 20 {
            return None;
        }
        file.seek(SeekFrom::Start(start as u64)).ok()?;
        let mut directory = Vec::new();
        Read::by_ref(&mut file).take(length as u64).read_to_end(&mut directory).ok()?;
        let mut members = Vec::new();
        let mut at = 0;
        while directory.get(at..at + 4) == Some(b"PK\x01\x02") {
            let header = &directory[at..];
            let name = header.get(46..46 + u16_at(header, 28)? as usize)?;
            if let Ok(name) = std::str::from_utf8(name) {
                members.push(Member {
                    name: name.to_string(),
                    crc: u32_at(header, 16)?,
                    size: u32_at(header, 24)? as u64,
                    method: u16_at(header, 10)?,
                    packed: u32_at(header, 20)? as u64,
                    at: u32_at(header, 42)? as u64,
                });
            }
            at += 46 + (28..34).step_by(2).filter_map(|i| u16_at(header, i)).map(usize::from).sum::<usize>();
        }
        Some(Zip { file, comment, members })
    }

    /// The bytes of a file inside as they are stored, up to `length`.
    fn stored(&mut self, index: usize, length: u64) -> Option<Vec<u8>> {
        let Member { packed, at, .. } = self.members[index];
        let mut header = [0; 30];
        self.file.seek(SeekFrom::Start(at)).ok()?;
        self.file.read_exact(&mut header).ok()?;
        let skip = u16_at(&header, 26)? as i64 + u16_at(&header, 28)? as i64;
        self.file.seek(SeekFrom::Current(skip)).ok()?;
        let mut data = Vec::new();
        Read::by_ref(&mut self.file).take(packed.min(length)).read_to_end(&mut data).ok()?;
        Some(data)
    }

    /// A file inside, to put it in another zip without packing it again.
    pub fn packed(&mut self, index: usize) -> Option<Packed> {
        let data = self.stored(index, MOST)?;
        let Member { crc, size, method, packed, .. } = self.members[index];
        (data.len() as u64 == packed).then_some(Packed { crc, size, method, data })
    }

    /// The first bytes of a file inside, up to `length`.
    fn head(&mut self, index: usize, length: usize) -> Option<Vec<u8>> {
        // The tables of the packing come first, and what cannot be packed takes a little more than it is.
        let mut data = self.stored(index, 8192 + length as u64 * 9 / 8)?;
        match self.members[index].method {
            0 => data.truncate(length),
            8 => data = inflate(&data, length)?,
            _ => return None,
        }
        Some(data)
    }

    pub fn sums(&mut self, index: usize) -> Sums {
        let Member { crc, size, ref name, .. } = self.members[index];
        if may_be_swapped(name, size) {
            let marked = self.head(index, HEAD).is_some_and(|head| is_swapped(&head));
            if let Some(game) = if marked { self.packed(index).and_then(|packed| packed.in_place()) } else { None } {
                return Sums { crc, bare: Some(game.crc), inner: Inner::mega_drive(&game.data) };
            }
        }
        let Member { size, ref name, .. } = self.members[index];
        if nes::is_nes(name) && size <= MOST {
            let sums = self.packed(index).and_then(|packed| Sums::of_nes(crc, &packed.unpacked()?));
            if let Some(sums) = sums {
                return sums;
            }
        }
        let Member { size, ref name, .. } = self.members[index];
        let length = head_length(name, size);
        let head = if length > 0 { self.head(index, length).unwrap_or_default() } else { Vec::new() };
        let member = &self.members[index];
        Sums::of(&member.name, member.crc, member.size, &head)
    }

    /// What tells a file inside from others, whatever its name: its CRC32 and size. Of a NES game, also the ones without
    /// its header; `whole` tells whether to look for what else it may have that is not the game.
    pub fn contents(&mut self, index: usize, whole: bool) -> Vec<(u32, u64)> {
        let Member { crc, size, ref name, .. } = self.members[index];
        let mut all = vec![(crc, size)];
        if !nes::is_nes(name) || !(nes::HEAD as u64..=MOST).contains(&size) {
            return all;
        }
        if whole {
            let packed = self.packed(index);
            let data = packed.as_ref().and_then(Packed::unpacked);
            let bodies = data.as_ref().and_then(|data| nes::bodies(data)).unwrap_or_default();
            all.extend(bodies.iter().map(|body| (crc_of(body), body.len() as u64)));
        } else if let Some(head) = self.head(index, nes::HEAD) {
            let rest = size - nes::HEAD as u64;
            all.push((crc_after(crc, &head, rest), rest));
        }
        all
    }
}

/// No cartridge is bigger. It is held in memory, of which a MiSTer has little.
pub const MOST: u64 = 64 << 20;

/// A file as it is kept in a zip.
pub struct Packed {
    pub crc: u32,
    pub size: u64,
    method: u16,
    data: Vec<u8>,
}

impl Packed {
    pub fn plain(data: Vec<u8>) -> Packed {
        Packed { crc: crc_of(&data), size: data.len() as u64, method: 0, data }
    }

    /// What it has inside, if it is what its CRC32 says.
    pub fn unpacked(&self) -> Option<Cow<'_, [u8]>> {
        let data = match self.method {
            0 => Cow::Borrowed(&self.data[..]),
            8 if self.size <= MOST => Cow::Owned(inflate(&self.data, self.size as usize)?),
            _ => return None,
        };
        (data.len() as u64 == self.size && crc_of(&data) == self.crc).then_some(data)
    }

    /// Whether it unpacks to what its CRC32 says.
    pub fn is_whole(&self) -> bool {
        self.unpacked().is_some()
    }

    /// The NES game with another header, if that is the one with this CRC32.
    pub fn with_header(&self, header: &nes::Header, crc: u32) -> Option<Packed> {
        let data = self.unpacked()?;
        let bodies = nes::bodies(&data)?;
        bodies.iter().map(|body| Packed::plain(nes::with_header(header, body))).find(|game| game.crc == crc)
    }

    /// The same game with its bytes in place, when they are not.
    pub fn in_place(&self) -> Option<Packed> {
        in_place(&self.unpacked()?).map(Packed::plain)
    }
}

/// Writes a zip, one file after another.
pub struct Writer<W> {
    out: W,
    at: u64,
    directory: Vec<u8>,
    count: u16,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W) -> Writer<W> {
        Writer { out, at: 0, directory: Vec::new(), count: 0 }
    }

    pub fn add(&mut self, name: &str, file: &Packed) -> io::Result<()> {
        let too_big = |_| io::Error::new(io::ErrorKind::InvalidData, "too big for a zip");
        let mut about = Vec::new();
        // Version 2.0, and that the name is UTF-8. The date is the first one there is, so that the
        // same games always make the same zip.
        [20, 0x800, file.method, 0, 0x21].iter().for_each(|n: &u16| about.extend(n.to_le_bytes()));
        about.extend(file.crc.to_le_bytes());
        for size in [file.data.len() as u64, file.size] {
            about.extend(u32::try_from(size).map_err(too_big)?.to_le_bytes());
        }
        about.extend(u16::try_from(name.len()).map_err(too_big)?.to_le_bytes());
        about.extend([0; 2]);
        let header = [b"PK\x03\x04", &about[..], name.as_bytes()].concat();
        self.out.write_all(&header)?;
        self.out.write_all(&file.data)?;
        self.directory.extend([b"PK\x01\x02\x14\0", &about[..], &[0; 10]].concat());
        self.directory.extend(u32::try_from(self.at).map_err(too_big)?.to_le_bytes());
        self.directory.extend(name.as_bytes());
        self.at += (header.len() + file.data.len()) as u64;
        self.count = self.count.checked_add(1).ok_or(io::ErrorKind::InvalidData)?;
        Ok(())
    }

    pub fn finish(mut self, comment: &[u8]) -> io::Result<W> {
        let start = u32::try_from(self.at).map_err(|_| io::ErrorKind::InvalidData)?;
        self.out.write_all(&self.directory)?;
        self.out.write_all(b"PK\x05\x06\0\0\0\0")?;
        [self.count; 2].iter().try_for_each(|count| self.out.write_all(&count.to_le_bytes()))?;
        [self.directory.len() as u32, start].iter().try_for_each(|n| self.out.write_all(&n.to_le_bytes()))?;
        self.out.write_all(&(comment.len() as u16).to_le_bytes())?;
        self.out.write_all(comment)?;
        Ok(self.out)
    }
}

/// The same for a file by itself, which has to be read whole.
pub fn sums_of(path: &Path) -> io::Result<Sums> {
    let mut file = fs::File::open(path)?;
    if may_be_swapped(&path.to_string_lossy(), file.metadata()?.len()) {
        let mut data = Vec::new();
        file.take(MOST).read_to_end(&mut data)?;
        let game = in_place(&data);
        let inner = Inner::mega_drive(game.as_deref().unwrap_or(&data));
        return Ok(Sums { crc: crc_of(&data), bare: game.map(|game| crc_of(&game)), inner });
    }
    if nes::is_nes(&path.to_string_lossy()) {
        let mut data = Vec::new();
        Read::by_ref(&mut file).take(MOST).read_to_end(&mut data)?;
        if let Some(sums) = Sums::of_nes(crc_of(&data), &data).filter(|_| data.len() < MOST as usize) {
            return Ok(sums);
        }
        file.seek(SeekFrom::Start(0))?;
    }
    let length = head_length(&path.to_string_lossy(), file.metadata()?.len());
    let (mut crc, mut size, mut head) = (Crc::new(), 0, Vec::new());
    let mut chunk = vec![0; 256 << 10];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            return Ok(Sums::of(&path.to_string_lossy(), crc.value(), size, &head));
        }
        if head.len() < length {
            head.extend_from_slice(&chunk[..n.min(length - head.len())]);
        }
        crc.add(&chunk[..n]);
        size += n as u64;
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn one(&mut self) -> Option<usize> {
        let bit = self.data.get(self.at / 8)? >> (self.at % 8) & 1;
        self.at += 1;
        Some(bit as usize)
    }

    fn take(&mut self, count: usize) -> Option<usize> {
        (0..count).try_fold(0, |value, i| Some(value | self.one()? << i))
    }
}

/// A Huffman code: how many symbols have each length, and the symbols in order.
struct Code {
    counts: [usize; 16],
    symbols: Vec<usize>,
}

impl Code {
    fn new(lengths: &[usize]) -> Code {
        let mut counts = [0; 16];
        lengths.iter().for_each(|&length| counts[length] += 1);
        counts[0] = 0;
        let mut symbols: Vec<usize> = (0..lengths.len()).filter(|&i| lengths[i] > 0).collect();
        symbols.sort_by_key(|&i| lengths[i]);
        Code { counts, symbols }
    }

    fn next(&self, bits: &mut Bits) -> Option<usize> {
        let (mut code, mut first, mut index) = (0, 0, 0);
        for count in &self.counts[1..] {
            code |= bits.one()?;
            if code < first + count {
                return self.symbols.get(index + code - first).copied();
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

/// Unpacks up to `limit` bytes of a "deflate" stream (RFC 1951). None if it is broken, or ends before.
fn inflate(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let mut bits = Bits { data, at: 0 };
    let mut out = Vec::new();
    loop {
        let last = bits.one()? == 1;
        let (literals, distances) = match bits.take(2)? {
            0 => {
                let start = bits.at.div_ceil(8);
                let length = u16_at(data, start)? as usize;
                let from = &data[(start + 4).min(data.len())..];
                let wanted = length.min(limit - out.len());
                out.extend_from_slice(from.get(..wanted)?);
                bits.at = (start + 4 + length) * 8;
                if last || out.len() >= limit {
                    return Some(out);
                }
                continue;
            }
            1 => {
                let lengths = |i| [8, 9, 7, 8][[144, 256, 280].iter().filter(|&&from| i >= from).count()];
                (Code::new(&std::array::from_fn::<_, 288, _>(lengths)), Code::new(&[5; 30]))
            }
            2 => {
                let (literals, distances) = (bits.take(5)? + 257, bits.take(5)? + 1);
                let count = bits.take(4)? + 4;
                let mut lengths = [0; 19];
                for &i in &ORDER[..count] {
                    lengths[i] = bits.take(3)?;
                }
                let code = Code::new(&lengths);
                let mut lengths = Vec::new();
                while lengths.len() < literals + distances {
                    let (value, times) = match code.next(&mut bits)? {
                        16 => (*lengths.last()?, 3 + bits.take(2)?),
                        17 => (0, 3 + bits.take(3)?),
                        18 => (0, 11 + bits.take(7)?),
                        length => (length, 1),
                    };
                    lengths.extend(std::iter::repeat_n(value, times));
                }
                (Code::new(&lengths[..literals]), Code::new(&lengths[literals..literals + distances]))
            }
            _ => return None,
        };
        loop {
            if out.len() >= limit {
                out.truncate(limit);
                return Some(out);
            }
            match literals.next(&mut bits)? {
                byte @ 0..=255 => out.push(byte as u8),
                256 => break,
                symbol => {
                    // Lengths and distances double every few symbols, which then need one bit more.
                    let length = match symbol - 257 {
                        i @ 0..=7 => i + 3,
                        28 => 258,
                        i @ 8..=27 => ((4 + i % 4) << (i / 4 - 1)) + 3 + bits.take(i / 4 - 1)?,
                        _ => return None,
                    };
                    let distance = match distances.next(&mut bits)? {
                        i @ 0..=3 => i + 1,
                        i @ 4..=29 => ((2 + i % 2) << (i / 2 - 1)) + 1 + bits.take(i / 2 - 1)?,
                        _ => return None,
                    };
                    let start = out.len().checked_sub(distance)?;
                    (0..length).for_each(|i| out.push(out[start + i]));
                }
            }
        }
        if last {
            return Some(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn nintendo_64_games_get_their_bytes_in_order() {
        let right = [0x80, 0x37, 0x12, 0x40, 1, 2, 3, 4].to_vec();
        for other in [
            [0x37, 0x80, 0x40, 0x12, 2, 1, 4, 3],
            [0x40, 0x12, 0x37, 0x80, 4, 3, 2, 1],
            [0x80, 0x37, 0x12, 0x40, 1, 2, 3, 4],
        ] {
            assert_eq!(cartridge("a.N64", other.to_vec()), right);
        }
        assert_eq!(cartridge("a.gba", vec![0x37, 0x80, 0x40, 0x12]), [0x37, 0x80, 0x40, 0x12]);
    }

    #[test]
    fn sums_of_nes_games_without_what_is_not_the_game() {
        let folder = std::env::temp_dir().join(format!("mistry-zip-nes-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let game = crate::nes::tests::game(77);
        let (program, pictures) = game.split_at(32 << 10);
        let twice = [b"NES\x1A\x04\x01", &[0; 10][..], program, program, pictures, b"Lolo 2\0\0"].concat();
        fs::write(folder.join("a.nes"), &twice).unwrap();
        fs::write(folder.join("cut.nes"), &twice[..70_000]).unwrap();
        let pack = Command::new("zip").args(["-q", "a.zip", "a.nes", "cut.nes"]).current_dir(&folder).status();
        assert!(pack.unwrap().success());
        let mut zip = Zip::open(&folder.join("a.zip")).unwrap();
        for sums in [sums_of(&folder.join("a.nes")).unwrap(), zip.sums(0)] {
            assert_eq!((sums.crc, sums.bare), (crc_of(&twice), Some(crc_of(&twice[16..twice.len() - 8]))));
            let inner = sums.inner.unwrap();
            assert_eq!((inner.code, inner.title.as_str()), (format!("={:08X}", crc_of(&game)), "Lolo 2"));
        }
        // One that is cut short is still known by its header.
        for sums in [sums_of(&folder.join("cut.nes")).unwrap(), zip.sums(1)] {
            assert_eq!((sums.bare, sums.inner.is_none()), (Some(crc_of(&twice[16..70_000])), true));
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn sums_without_the_header() {
        assert_eq!(crc_of(b"123456789"), 0xCBF4_3926);
        let game: Vec<u8> = (0..70_000u32).map(|i| (i.wrapping_mul(i) >> 7) as u8).collect();
        for length in [0, 1, 16, 512] {
            let whole = [&vec![0x5A; length][..], &game].concat();
            assert_eq!(crc_after(crc_of(&whole), &whole[..length], game.len() as u64), crc_of(&game));
        }
        let nes = [b"NES\x1A\x02\x01DiskDude!!".as_slice(), &game].concat();
        let sums = Sums::of("a.NES", crc_of(&nes), nes.len() as u64, &nes[..HEAD]);
        assert_eq!(sums, Sums { crc: crc_of(&nes), bare: Some(crc_of(&game)), inner: None });
        assert_eq!(Sums::of("a.nes", 1, 9, b"no header").bare, None);
        assert_eq!(Sums::of("a.sfc", 1, 1024, &[0; HEAD]).bare, None);
    }

    #[test]
    fn puts_the_bytes_of_a_game_in_place() {
        let game: Vec<u8> = (0..3 * BLOCK as u32).map(|i| (i.wrapping_mul(i) >> 7) as u8).collect();
        let mut file = vec![0; HEAD];
        file[8..10].copy_from_slice(&[0xAA, 0xBB]);
        for block in game.chunks(BLOCK) {
            file.extend(block.iter().skip(1).step_by(2));
            file.extend(block.iter().step_by(2));
        }
        assert!(may_be_swapped("a.SMD", file.len() as u64) && !may_be_swapped("a.md", game.len() as u64));
        assert!(!may_be_swapped("a.sfc", file.len() as u64) && !may_be_swapped("a.bin", 512));
        assert!(in_place(&file).unwrap() == game && in_place(&game).is_none());
        file[10] = 4;
        assert!(in_place(&file).is_none(), "from a copier of Super Nintendo games");
        file[10] = 6;

        let folder = std::env::temp_dir().join(format!("mistry-swapped-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.bin"), &file).unwrap();
        // One with the same size, but only with something else before the game.
        file[8] = 0;
        fs::write(folder.join("b.bin"), &file).unwrap();
        let mut make = Command::new("zip");
        assert!(make.args(["-q", "a.zip", "a.bin", "b.bin"]).current_dir(&folder).status().unwrap().success());
        let mut zip = Zip::open(&folder.join("a.zip")).unwrap();
        for (i, name, bare) in [(0, "a.bin", Some(crc_of(&game))), (1, "b.bin", None)] {
            assert_eq!(zip.sums(i).bare, bare);
            assert_eq!(sums_of(&folder.join(name)).unwrap(), zip.sums(i));
            assert_eq!(zip.packed(i).unwrap().in_place().map(|game| game.crc), bare);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn reads_what_a_game_says_of_itself() {
        let mut game = vec![0; 1024];
        let mut put = |at: usize, text: &[u8]| game[at..at + text.len()].copy_from_slice(text);
        put(0x100, b"SEGA GENESIS    ");
        put(0x120, b"\x83\x53\x81\x5b");
        put(0x150, b"GOLDEN AXE   2: \"X\"\t");
        put(0x180, b"GM 00001122-00");
        let inner = Inner { code: "GM 00001122-00".into(), title: "GOLDEN AXE 2 X".into() };
        assert_eq!(Sums::of("a.bin", 1, 1024, &game).inner, Some(inner));
        assert_eq!(Sums::of("a.sfc", 1, 1024, &game).inner, None);
        game[0x100] = b'-';
        assert_eq!(Sums::of("a.bin", 1, 1024, &game).inner, None);
        assert_eq!(Sums::of("a.bin", 1, 16, &game[..16]).inner, None);
    }

    #[test]
    fn reads_the_title_of_a_super_nintendo_game() {
        // It does not pack well.
        let mut random = 1u32;
        let mut next = || {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            (random >> 24) as u8
        };
        let mut game: Vec<u8> = (0..128 << 10).map(|_| next()).collect();
        let mut put = |at: usize, title: &[u8; 21], mode: u8, sum: u16| {
            game[at..at + 21].copy_from_slice(title);
            game[at + 21] = mode;
            game[at + 28..at + 30].copy_from_slice(&(!sum).to_le_bytes());
            game[at + 30..at + 32].copy_from_slice(&sum.to_le_bytes());
        };
        put(0x7FC0, b"SUPER MARIOWORLD     ", 0x20, 0xA0DA);
        put(0xFFC0, b"\xCB\xBC \"X\"               ", 0x21, 0x1234);
        let title = |name: &str, game: &[u8]| Sums::of(name, 1, game.len() as u64, game).inner.map(|i| i.title);
        assert_eq!(title("a.sfc", &game).unwrap(), "SUPER MARIOWORLD");
        assert_eq!(title("a.smc", &[&[0; HEAD][..], &game].concat()).unwrap(), "SUPER MARIOWORLD");
        assert_eq!(title("a.bin", &game).unwrap(), "SUPER MARIOWORLD");
        assert_eq!(title("a.sms", &game), None);
        // Its sum is wrong, and the other one is right.
        game[0x7FDC] ^= 1;
        assert_eq!(title("a.sfc", &game).unwrap(), "ﾋｼ X");
        game[0xFFC0] = 3;
        assert_eq!(title("a.sfc", &game).unwrap(), "SUPER MARIOWORLD");
        game[0x7FD5] = 0;
        assert_eq!(title("a.sfc", &game), None);
        assert_eq!(title("a.sfc", &game[..1024]), None);

        let file = std::env::temp_dir().join(format!("mistry-title-{}.sfc", std::process::id()));
        game[0x7FD5] = 0x20;
        fs::write(&file, &game).unwrap();
        let sums = sums_of(&file).unwrap();
        assert_eq!(sums.inner.as_ref().unwrap().title, "SUPER MARIOWORLD");
        let packed = file.with_extension("zip");
        assert!(Command::new("zip").arg("-qj").args([&packed, &file]).status().unwrap().success());
        assert_eq!(Zip::open(&packed).unwrap().sums(0), sums);
        fs::remove_file(&packed).unwrap();
        fs::remove_file(&file).unwrap();
    }

    /// With the zips that others make, in every way of packing.
    #[test]
    fn reads_the_start_of_what_is_inside() {
        let folder = std::env::temp_dir().join(format!("mistry-zip-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let game: Vec<u8> = (0..40_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> (i % 29)) as u8 & 0x3F).collect();
        let nes = [b"NES\x1A\x02\x01\0\0\0\0\0\0\0\0\0\0".as_slice(), &game].concat();
        let smc = [&vec![0; 512][..], &[7; 32768]].concat();
        let files = [("nes.nes", &nes), ("smc.smc", &smc), ("small.sfc", &b"abcabcabcabc".to_vec())];
        files.iter().for_each(|(name, data)| fs::write(folder.join(name), data).unwrap());
        for level in ["-0", "-1", "-9"] {
            let path = folder.join(format!("a{level}.zip"));
            let mut make = Command::new("zip");
            make.args(["-q", level]).arg(&path).args(files.map(|f| f.0)).current_dir(&folder);
            assert!(make.status().unwrap().success());
            let mut zip = Zip::open(&path).unwrap();
            for (i, (name, data)) in files.iter().enumerate() {
                assert_eq!((zip.members[i].name.as_str(), zip.members[i].size), (*name, data.len() as u64));
                assert_eq!(zip.head(i, HEAD).unwrap(), data[..HEAD.min(data.len())], "{level} {name}");
            }
            assert_eq!(zip.sums(0), Sums { crc: crc_of(&nes), bare: Some(crc_of(&game)), inner: None });
            assert_eq!(zip.sums(1).bare, Some(crc_of(&[7; 32768])));
            assert_eq!(zip.sums(2).bare, None);
        }
        assert_eq!(
            sums_of(&folder.join("nes.nes")).unwrap(),
            Sums { crc: crc_of(&nes), bare: Some(crc_of(&game)), inner: None }
        );
        assert!(Zip::open(&folder.join("nes.nes")).is_none());
        fs::remove_dir_all(&folder).unwrap();
    }
}
