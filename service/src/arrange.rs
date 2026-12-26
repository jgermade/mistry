//! Puts the versions of a game together in a zip of its own. It only adds: the files they come from
//! stay as they are, and a zip that is there already is never written again.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use crate::library;
use crate::zip::{Packed, Writer, Zip, MOST};

/// Where the zips go, inside the folder of a system: games of its time, and later ones.
pub const FOLDERS: [&str; 2] = ["Originals", "Modern"];

/// A file that has to be in the zip.
pub struct Wanted {
    pub crc: u32,
    /// From the folder of the system; may point inside a zip.
    pub from: String,
    pub to: String,
}

impl Wanted {
    pub fn parse(line: &str) -> Option<Wanted> {
        let mut fields = line.split('\t').map(str::to_string);
        let wanted = Wanted {
            crc: u32::from_str_radix(&fields.next()?, 16).ok()?,
            from: fields.next()?,
            to: fields.next().filter(|to| !to.is_empty())?,
        };
        fields.next().is_none().then_some(wanted)
    }

    fn load(&self, folder: &Path) -> io::Result<Packed> {
        let wrong = |why| refused(&self.from, why);
        let file = match library::in_zip(&self.from) {
            Some((zip, name)) if folder.join(zip).is_file() => {
                let mut zip = Zip::open(&folder.join(zip)).ok_or_else(|| wrong("its zip cannot be read"))?;
                let index = zip.members.iter().position(|m| m.name == name && m.crc == self.crc);
                zip.packed(index.ok_or_else(|| wrong("it is not in its zip any more"))?)
                    .ok_or_else(|| wrong("its zip cannot be read"))?
            }
            _ => {
                let mut data = Vec::new();
                fs::File::open(folder.join(&self.from))?.take(MOST + 1).read_to_end(&mut data)?;
                Packed::plain(data)
            }
        };
        if file.size > MOST {
            return Err(wrong("it is too big"));
        }
        if file.crc != self.crc {
            return Err(wrong("it is not what it was"));
        }
        Ok(file)
    }
}

fn refused(name: &str, why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {why}"))
}

/// Whether a zip has exactly these files.
fn has_all(zip: &Zip, wanted: &[Wanted]) -> bool {
    zip.members.len() == wanted.len() && zip.members.iter().zip(wanted).all(|(m, w)| m.name == w.to && m.crc == w.crc)
}

/// The next reading comes from the card, not from memory.
fn forget_cached(file: &fs::File) {
    #[cfg(target_os = "linux")]
    // SAFETY: plain call on an open file; it is only advice.
    unsafe {
        use std::os::fd::AsRawFd;
        libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = file;
}

/// Makes the zip `to`, by way of `part`, which is in the same folder. It gets its name only after
/// all that was written has been read again from the card and is right. False if it was there already.
pub fn gather(folder: &Path, wanted: &[Wanted], part: &Path, to: &Path) -> io::Result<bool> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let there = || io::Error::new(io::ErrorKind::AlreadyExists, format!("{name}: there is another one already"));
    if to.exists() {
        return if Zip::open(to).is_some_and(|zip| has_all(&zip, wanted)) { Ok(false) } else { Err(there()) };
    }
    fs::create_dir_all(to.parent().unwrap_or(folder))?;
    let make = || {
        // The card is mounted so that every write waits for it: a few big ones, not many small.
        let mut zip = Writer::new(io::BufWriter::with_capacity(1 << 20, fs::File::create(part)?));
        for file in wanted {
            zip.add(&file.to, &file.load(folder)?)?;
        }
        let file = zip.finish()?.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        forget_cached(&file);
        let mut zip =
            Zip::open(part).filter(|zip| has_all(zip, wanted)).ok_or_else(|| refused(&name, "badly written"))?;
        for (i, file) in wanted.iter().enumerate() {
            if !zip.packed(i).is_some_and(|packed| packed.is_whole()) {
                return Err(refused(&file.from, "it does not unpack to what it should"));
            }
        }
        if to.exists() {
            return Err(there());
        }
        fs::rename(part, to)
    };
    let made = make();
    if made.is_err() {
        let _ = fs::remove_file(part);
    }
    made.map(|()| true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn makes_zips_that_others_can_read() {
        let folder = std::env::temp_dir().join(format!("mistry-arrange-{}", std::process::id()));
        fs::create_dir_all(folder.join("old")).unwrap();
        let game =
            |seed: u32| (0..70_000u32).map(|i| (i.wrapping_mul(seed) >> (i % 23)) as u8 & 0x1F).collect::<Vec<u8>>();
        let games = [("a.pce", game(77)), ("b.pce", game(99)), ("loose.pce", game(55)), ("bad.pce", game(33))];
        games.iter().for_each(|(name, data)| fs::write(folder.join("old").join(name), data).unwrap());
        let mut pack = Command::new("zip");
        assert!(pack
            .args(["-q", "../Pack.zip", "a.pce", "b.pce"])
            .current_dir(folder.join("old"))
            .status()
            .unwrap()
            .success());
        let crc = |i: usize| Packed::plain(games[i].1.clone()).crc;
        let wanted = |i: usize, from: &str, to: &str| Wanted { crc: crc(i), from: from.into(), to: to.into() };
        let list = [
            wanted(1, "Pack.zip/b.pce", "Game (Japan).pce"),
            wanted(2, "old/loose.pce", "Pokémon ロ.pce"),
            wanted(0, "Pack.zip/a.pce", "Game (USA).pce"),
        ];
        let (part, to) = (folder.join("New/.0.part"), folder.join("New/Game.zip"));
        assert!(gather(&folder, &list, &part, &to).unwrap());
        assert!(!gather(&folder, &list, &part, &to).unwrap(), "it is there");
        assert_eq!(gather(&folder, &list[..1], &part, &to).unwrap_err().kind(), io::ErrorKind::AlreadyExists);

        assert!(Command::new("unzip").args(["-tqq"]).arg(&to).status().unwrap().success());
        let read = Command::new("unzip").arg("-p").arg(&to).output().unwrap().stdout;
        assert!(read == [&games[1].1[..], &games[2].1, &games[0].1].concat());
        let names: Vec<_> = Zip::open(&to).unwrap().members.into_iter().map(|m| m.name).collect();
        assert_eq!(names, ["Game (Japan).pce", "Pokémon ロ.pce", "Game (USA).pce"]);

        // Nothing is left of one that goes wrong: changed, missing, or broken inside its zip.
        let to = folder.join("New/Other.zip");
        let mut broken = fs::read(folder.join("Pack.zip")).unwrap();
        broken[5000] ^= 0x10;
        fs::write(folder.join("Broken.zip"), broken).unwrap();
        for (i, from) in [(0, "old/bad.pce"), (0, "old/none.pce"), (0, "Pack.zip/b.pce"), (0, "Broken.zip/a.pce")] {
            assert!(gather(&folder, &[wanted(i, from, "x.pce")], &part, &to).is_err(), "{from}");
        }
        assert_eq!(fs::read_dir(folder.join("New")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(folder.join("old")).unwrap().count(), 4);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn reads_the_list() {
        let wanted = Wanted::parse("00FF\tPack.zip/a.pce\tA.pce").unwrap();
        assert_eq!((wanted.crc, wanted.from.as_str(), wanted.to.as_str()), (255, "Pack.zip/a.pce", "A.pce"));
        for line in ["", "x\ta\tb", "1\ta", "1\ta\t", "1\ta\tb\tc"] {
            assert!(Wanted::parse(line).is_none(), "{line}");
        }
    }
}
