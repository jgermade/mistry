//! What a NES file has besides the game. It starts with 16 bytes that say what its cartridge has, which are often
//! wrong. Old tools wrote its title after the game, and some dumps have the game twice in a row.

use std::borrow::Cow;

const MAGIC: &[u8] = b"NES\x1A";
/// The header without how it starts.
pub type Header = [u8; 12];
pub const HEAD: usize = 16;
const TRAINER: usize = 512;
/// The smallest chips there are: one for the program, one for the pictures.
const PROGRAM: usize = 16 << 10;
const PICTURES: usize = 8 << 10;

pub fn is_nes(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("nes"))
}

/// The program, the pictures and what comes after them.
fn parts(data: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let head = data.get(..HEAD).filter(|head| head.starts_with(MAGIC))?;
    // Another way to say the sizes, for games that no cartridge of its time could have.
    if head[4] == 0 || head[7] & 0x0C == 8 && head[9] != 0 {
        return None;
    }
    let start = if head[6] & 4 > 0 { HEAD + TRAINER } else { HEAD };
    let (program, rest) = data.get(start..)?.split_at_checked(head[4] as usize * PROGRAM)?;
    let (pictures, after) = rest.split_at_checked(head[5] as usize * PICTURES)?;
    Some((program, pictures, after))
}

fn once(mut data: &[u8], least: usize) -> &[u8] {
    while data.len() > least && data.len().is_multiple_of(2) {
        let (one, other) = data.split_at(data.len() / 2);
        if one != other {
            break;
        }
        data = one;
    }
    data
}

/// The game alone, and then without what is repeated, if anything is. None when it does not look like one.
pub fn bodies(data: &[u8]) -> Option<Vec<Cow<'_, [u8]>>> {
    let (program, pictures, _) = parts(data)?;
    let start = program.as_ptr() as usize - data.as_ptr() as usize;
    let whole = &data[start..start + program.len() + pictures.len()];
    let (short, few) = (once(program, PROGRAM), once(pictures, PICTURES));
    let mut all = vec![Cow::Borrowed(whole)];
    if short.len() + few.len() < whole.len() {
        all.push(Cow::Owned([short, few].concat()));
    }
    Some(all)
}

/// The title written after the game.
pub fn title(data: &[u8]) -> Option<String> {
    let (.., after) = parts(data)?;
    let text =
        after.split(|b| *b < b' ').next().filter(|text| text.iter().all(|b| b.is_ascii_graphic() || *b == b' '))?;
    let title = String::from_utf8_lossy(text).split_whitespace().collect::<Vec<_>>().join(" ");
    (title.len() > 2 && title.contains(|c: char| c.is_ascii_alphabetic())).then_some(title)
}

/// A header as the web manager writes it.
pub fn header(text: &str) -> Option<Header> {
    let byte = |i: usize| u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok();
    let bytes: Vec<u8> = (0..text.len().div_ceil(2)).map(byte).collect::<Option<_>>()?;
    bytes.try_into().ok()
}

/// The game with another header, without anything else.
pub fn with_header(header: &Header, body: &[u8]) -> Vec<u8> {
    [MAGIC, header, body].concat()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Of 32 KB of program and 8 KB of pictures.
    pub fn game(seed: u32) -> Vec<u8> {
        (0..40u32 << 10).map(|i| (i.wrapping_mul(seed) >> (i % 23)) as u8).collect()
    }

    #[test]
    fn only_the_game() {
        let game = game(77);
        let file = |sizes: [u8; 2], parts: &[&[u8]]| [b"NES\x1A", &sizes[..], &[0; 10], &parts.concat()].concat();
        let after = [&b"Adventure Of  Lolo\r\n"[..], &[0; 108]].concat();
        let all = |file: &[u8]| bodies(file).map(|all| all.into_iter().map(Cow::into_owned).collect::<Vec<_>>());

        let plain = file([2, 1], &[&game]);
        assert!(all(&plain) == Some(vec![game.clone()]) && title(&plain).is_none());
        let titled = file([2, 1], &[&game, &after]);
        assert!(all(&titled) == Some(vec![game.clone()]));
        assert_eq!(title(&titled).unwrap(), "Adventure Of Lolo");
        assert!(
            title(&file([2, 1], &[&game, b"\xFF\xFE\xC0ab"])).is_none()
                && title(&file([2, 1], &[&game, b"12"])).is_none()
        );

        let (program, pictures) = game.split_at(32 << 10);
        let twice = file([4, 4], &[program, program, pictures, pictures, pictures, pictures]);
        let found = all(&twice).unwrap();
        assert!(found.len() == 2 && found[0] == twice[16..] && found[1] == game);

        let mut trained = file([2, 1], &[&[9; 512], &game]);
        trained[6] = 4;
        assert!(all(&trained) == Some(vec![game.clone()]));
        assert!(all(&plain[..plain.len() - 1]).is_none() && all(&game).is_none() && all(b"NES\x1A").is_none());
        assert_eq!(header("020101080000000000000001"), Some([2, 1, 1, 8, 0, 0, 0, 0, 0, 0, 0, 1]));
        for bad in ["", "0201", "0201010800000000000000010", "02010108000000000000000100", "0201010800000000000000é"] {
            assert_eq!(header(bad), None, "{bad}");
        }
    }
}
