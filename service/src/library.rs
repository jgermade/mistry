//! The games on the MiSTer. Read only: nothing under `games/` is ever written.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub struct System {
    /// Folder under `games/`, and the core name.
    pub id: &'static str,
    pub rbf: &'static str,
    pub extensions: &'static [&'static str],
    /// How the core loads a file: seconds to wait and menu index.
    pub delay: u8,
    pub index: u8,
}

pub const SYSTEMS: &[System] = &[
    System { id: "NES", rbf: "_Console/NES", extensions: &["nes"], delay: 2, index: 1 },
    System { id: "SNES", rbf: "_Console/SNES", extensions: &["sfc", "smc"], delay: 2, index: 0 },
    System { id: "N64", rbf: "_Console/N64", extensions: &["n64", "z64", "v64"], delay: 1, index: 1 },
    System { id: "GBA", rbf: "_Console/GBA", extensions: &["gba"], delay: 2, index: 1 },
    System { id: "SMS", rbf: "_Console/SMS", extensions: &["sms"], delay: 1, index: 1 },
    System { id: "MegaDrive", rbf: "_Console/MegaDrive", extensions: &["md", "gen", "bin", "smd"], delay: 1, index: 1 },
];

pub fn system(core: &str) -> Option<&'static System> {
    SYSTEMS.iter().find(|s| s.id.eq_ignore_ascii_case(core))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub system: &'static System,
    pub title: String,
    /// Relative to the system folder; may point inside a zip.
    pub path: String,
}

impl Game {
    pub fn mgl(&self) -> String {
        format!(
            "<mistergamedescription>\n<rbf>{}</rbf>\n<file delay=\"{}\" type=\"f\" index=\"{}\" path=\"{}\"/>\n</mistergamedescription>\n",
            self.system.rbf, self.system.delay, self.system.index, xml_escape(&self.path)
        )
    }

    /// The title without region and revision tags.
    pub fn short_title(&self) -> &str {
        let end = self.title.find(" (").filter(|&i| i > 0).unwrap_or(self.title.len());
        &self.title[..end]
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

pub fn scan(root: &Path, system: &'static System) -> Vec<Game> {
    let folder = root.join("games").join(system.id);
    let mut games: Vec<Game> = fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') || entry.file_type().ok()?.is_dir() {
                return None;
            }
            let path = if has_extension(&name, system.extensions) {
                name.clone()
            } else if has_extension(&name, &["zip"]) {
                format!("{name}/{}", single_rom(&folder.join(&name), system.extensions)?)
            } else {
                return None;
            };
            Some(Game { system, title: stem(&name).to_string(), path })
        })
        .collect();
    games.sort_by_cached_key(|g| g.title.to_lowercase());
    games
}

/// A zip with exactly one file, a ROM, is a game. Bigger zips are collections.
fn single_rom(path: &Path, extensions: &[&str]) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let size = file.seek(SeekFrom::End(0)).ok()?;
    let tail_len = size.min(22 + 65535);
    file.seek(SeekFrom::Start(size - tail_len)).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    if u16_at(&tail, end + 10)? != 1 {
        return None;
    }
    let start = u32::from_le_bytes(tail.get(end + 16..end + 20)?.try_into().ok()?);
    file.seek(SeekFrom::Start(start as u64)).ok()?;
    let mut header = [0; 46];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"PK\x01\x02" {
        return None;
    }
    let mut name = vec![0; u16_at(&header, 28)? as usize];
    file.read_exact(&mut name).ok()?;
    String::from_utf8(name).ok().filter(|n| has_extension(n, extensions))
}

/// Mistry's own folder, next to the stock ones.
pub fn cover_path(root: &Path, game: &Game) -> PathBuf {
    root.join("mistry/covers").join(game.system.id).join(format!("{}.png", game.title))
}

const RECENTS: usize = 20;

pub fn recents(root: &Path) -> Vec<Game> {
    let text = fs::read_to_string(root.join("mistry/recents")).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let game = Game { system: system(parts.next()?)?, title: parts.next()?.into(), path: parts.next()?.into() };
            // The file, or the zip that holds it, may be gone.
            let on_disk = game.path.split_once(".zip/").map_or(game.path.clone(), |(zip, _)| format!("{zip}.zip"));
            root.join("games").join(game.system.id).join(on_disk).exists().then_some(game)
        })
        .collect()
}

pub fn remember(root: &Path, game: &Game) -> std::io::Result<()> {
    let mut list = recents(root);
    list.retain(|g| g != game);
    list.insert(0, game.clone());
    list.truncate(RECENTS);
    let text: String = list.iter().map(|g| format!("{}\t{}\t{}\n", g.system.id, g.title, g.path)).collect();
    fs::write(root.join("mistry/recents"), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_of(names: &[&str]) -> Vec<u8> {
        let mut out = b"body".to_vec();
        let start = out.len() as u32;
        for name in names {
            let mut header = vec![0u8; 46];
            header[..4].copy_from_slice(b"PK\x01\x02");
            header[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend(header);
            out.extend(name.as_bytes());
        }
        let mut end = vec![0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[10..12].copy_from_slice(&(names.len() as u16).to_le_bytes());
        end[16..20].copy_from_slice(&start.to_le_bytes());
        out.extend(end);
        out
    }

    #[test]
    fn scans_without_changing_the_folder() {
        let root = std::env::temp_dir().join(format!("mistry-lib-{}", std::process::id()));
        let dir = root.join("games/SNES");
        fs::create_dir_all(dir.join("Collection")).unwrap();
        fs::create_dir_all(root.join("mistry")).unwrap();
        fs::write(dir.join("F-Zero (USA).sfc"), b"x").unwrap();
        fs::write(dir.join("boot1.rom"), b"x").unwrap();
        fs::write(dir.join("Broken.zip"), b"PK").unwrap();
        fs::write(dir.join("Goof Troop (Europe).zip"), zip_of(&["Goof & Troop.sfc"])).unwrap();
        fs::write(dir.join("Pack.zip"), zip_of(&["a.sfc", "b.sfc"])).unwrap();

        let games = scan(&root, system("snes").unwrap());
        let titles: Vec<_> = games.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["F-Zero (USA)", "Goof Troop (Europe)"]);
        assert_eq!(games[0].short_title(), "F-Zero");
        assert!(games[1].mgl().contains("path=\"Goof Troop (Europe).zip/Goof &amp; Troop.sfc\""));

        remember(&root, &games[1]).unwrap();
        remember(&root, &games[0]).unwrap();
        remember(&root, &games[1]).unwrap();
        assert_eq!(recents(&root), [games[1].clone(), games[0].clone()]);
        fs::remove_file(dir.join("F-Zero (USA).sfc")).unwrap();
        assert_eq!(recents(&root), [games[1].clone()]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 5);
        fs::remove_dir_all(&root).unwrap();
    }
}
