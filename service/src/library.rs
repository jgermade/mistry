//! The games on the MiSTer. Read only: nothing under `games/` is written here.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::zip::{self, Inner, Sums, Zip};

/// How a core takes a kind of file: the menu entry's type and number.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub extensions: &'static [&'static str],
    /// 'f' for a file that is sent whole, 's' for a mounted image.
    pub kind: char,
    pub index: u8,
}

const fn rom(index: u8, extensions: &'static [&'static str]) -> Entry {
    Entry { extensions, kind: 'f', index }
}

const fn disc(index: u8) -> Entry {
    Entry { extensions: &["cue", "chd"], kind: 's', index }
}

#[derive(Debug)]
pub struct System {
    /// Folder under `games/`, and the core name.
    pub id: &'static str,
    pub name: &'static str,
    pub rbf: &'static str,
    /// The core runs under the name of the folder instead of its own.
    pub renamed: bool,
    pub entries: &'static [Entry],
    /// Of the tiles of games without a cover.
    pub colour: u32,
}

impl PartialEq for System {
    fn eq(&self, other: &System) -> bool {
        self.id == other.id
    }
}

const fn system_of(
    id: &'static str,
    name: &'static str,
    rbf: &'static str,
    colour: u32,
    entries: &'static [Entry],
) -> System {
    System { id, name, rbf, renamed: false, entries, colour: 0xFF00_0000 | colour }
}

const fn renamed(system: System) -> System {
    System { renamed: true, ..system }
}

/// Entry numbers come from the CONF_STR of each core: the digit after F or S, or 0.
pub static SYSTEMS: &[System] = &[
    system_of("NES", "NES", "_Console/NES", 0x7A2A2A, &[rom(0, &["nes", "fds"])]),
    system_of("SNES", "SNES", "_Console/SNES", 0x4A3F7F, &[rom(1, &["sfc", "smc", "bin"])]),
    system_of("N64", "Nintendo 64", "_Console/N64", 0x23604A, &[rom(1, &["n64", "z64", "v64"])]),
    system_of("GAMEBOY", "Game Boy", "_Console/Gameboy", 0x56662E, &[rom(1, &["gb", "gbc"])]),
    renamed(system_of("GBC", "Game Boy Color", "_Console/Gameboy", 0x5D3B80, &[rom(1, &["gbc", "gb"])])),
    system_of("SGB", "Super Game Boy", "_Console/SGB", 0x55506E, &[rom(1, &["gb", "gbc"])]),
    system_of("GBA", "Game Boy Advance", "_Console/GBA", 0x3B3A86, &[rom(0, &["gba"])]),
    system_of("VirtualBoy", "Virtual Boy", "_Console/VirtualBoy", 0x801818, &[rom(1, &["vb"])]),
    system_of("PokemonMini", "Pokémon mini", "_Console/PokemonMini", 0x6E6424, &[rom(1, &["min"])]),
    system_of("SMS", "Master System", "_Console/SMS", 0x8A2432, &[rom(1, &["sms", "sg"]), rom(2, &["gg"])]),
    renamed(system_of("GameGear", "Game Gear", "_Console/SMS", 0x1F5570, &[rom(2, &["gg"]), rom(1, &["sms"])])),
    system_of("MegaDrive", "Mega Drive", "_Console/MegaDrive", 0x28406E, &[rom(1, &["md", "gen", "bin", "smd"])]),
    system_of("S32X", "32X", "_Console/S32X", 0x6B4A20, &[rom(0, &["32x"])]),
    system_of("MegaCD", "Mega CD", "_Console/MegaCD", 0x2B4C5E, &[disc(0)]),
    system_of("Saturn", "Saturn", "_Console/Saturn", 0x3D4654, &[disc(0)]),
    system_of("PSX", "PlayStation", "_Console/PSX", 0x4A5262, &[disc(1), rom(1, &["exe"])]),
    system_of("TGFX16", "PC Engine", "_Console/TurboGrafx16", 0x8A4A1E, &[rom(0, &["pce"]), rom(1, &["sgx"]), disc(0)]),
    system_of("NEOGEO", "Neo Geo", "_Console/NeoGeo", 0x7E6420, &[rom(1, &["neo", "zip"])]),
    system_of("NGPC", "Neo Geo Pocket", "_Console/NGPC", 0x33566E, &[rom(1, &["ngp", "ngc", "npc"])]),
    system_of("WonderSwan", "WonderSwan", "_Console/WonderSwan", 0x3F5F66, &[rom(1, &["ws", "wsc"])]),
    renamed(system_of(
        "WonderSwanColor",
        "WonderSwan Color",
        "_Console/WonderSwan",
        0x2F6A60,
        &[rom(1, &["wsc", "ws"])],
    )),
    renamed(system_of("Atari2600", "Atari 2600", "_Console/Atari7800", 0x74401F, &[rom(1, &["a26", "bin"])])),
    system_of("ATARI7800", "Atari 7800", "_Console/Atari7800", 0x5E4A3A, &[rom(1, &["a78"])]),
    system_of("AtariLynx", "Atari Lynx", "_Console/AtariLynx", 0x7A5A18, &[rom(0, &["lnx", "lyx"])]),
    system_of("Jaguar", "Jaguar", "_Console/Jaguar", 0x7C1F24, &[rom(1, &["jag", "j64"])]),
    system_of("Coleco", "ColecoVision", "_Console/ColecoVision", 0x37517A, &[rom(0, &["col"])]),
    system_of("VECTREX", "Vectrex", "_Console/Vectrex", 0x2E4A5A, &[rom(1, &["vec"])]),
    system_of("ODYSSEY2", "Odyssey 2", "_Console/Odyssey2", 0x5A5A2A, &[rom(1, &["bin"])]),
    system_of(ARCADE, "Arcade", "", 0x8A2A66, &[rom(0, &["mra"])]),
];

/// Its games are the files of the stock Arcade menu.
const ARCADE: &str = "_Arcade";
const NEOGEO: &str = "NEOGEO";

pub fn system(core: &str) -> Option<&'static System> {
    SYSTEMS.iter().find(|s| s.id.eq_ignore_ascii_case(core))
}

impl System {
    pub fn folder(&self, root: &Path) -> PathBuf {
        if self.id == ARCADE {
            root.join(ARCADE)
        } else {
            root.join("games").join(self.id)
        }
    }

    fn entry(&self, name: &str) -> Option<&'static Entry> {
        self.entries.iter().find(|e| has_extension(name, e.extensions))
    }

    pub fn is_arcade(&self) -> bool {
        self.id == ARCADE
    }

    /// Seconds that its core needs before it takes a file, as Zaparoo has them.
    fn delay(&self) -> u8 {
        match self.id {
            "NES" | "SNES" | "GAMEBOY" | "GBC" | "GBA" | "NGPC" | "Saturn" => 2,
            _ => 1,
        }
    }

    /// Whether a file can go in a zip with others. The core reads discs in pieces, which it cannot do there.
    pub fn zips(&self, name: &str) -> bool {
        self.opens_zips() && self.entry(name).is_some_and(|entry| entry.kind == 'f')
    }

    /// Zips hold games, except where they are the game.
    fn opens_zips(&self) -> bool {
        self.id != ARCADE && self.id != NEOGEO
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub system: &'static System,
    pub title: String,
    /// Relative to the system folder; may point inside a zip.
    pub path: String,
}

impl Game {
    /// What the main program has to load: the arcade game itself, or a launch file
    /// written to `mgl`.
    pub fn launcher(&self, root: &Path, mgl: &Path) -> std::io::Result<PathBuf> {
        if self.system.id == ARCADE {
            return Ok(self.system.folder(root).join(&self.path));
        }
        fs::write(mgl, self.mgl(root))?;
        Ok(mgl.to_path_buf())
    }

    pub fn mgl(&self, root: &Path) -> String {
        let entry = self.system.entry(&self.path).unwrap_or(&self.system.entries[0]);
        let name = if self.system.renamed { format!("<setname>{}</setname>\n", self.system.id) } else { String::new() };
        format!(
            "<mistergamedescription>\n<rbf>{}</rbf>\n{name}<file delay=\"{}\" type=\"{}\" index=\"{}\" path=\"{}\"/>\n</mistergamedescription>\n",
            self.system.rbf, self.system.delay(), entry.kind, self.index(root, entry), xml_escape(&self.path)
        )
    }

    /// The SNES core moved its games from entry 0 to 1 when it got save states, on 2025-07-07.
    /// With the wrong entry nothing is loaded.
    fn index(&self, root: &Path, entry: &Entry) -> u8 {
        if self.system.id != "SNES" {
            return entry.index;
        }
        let dates = fs::read_dir(root.join("_Console")).into_iter().flatten().flatten().filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some(name.strip_prefix("SNES_")?.strip_suffix(".rbf")?.to_string())
        });
        // Dates are written as YYYYMMDD, so they sort as text.
        dates.max().map_or(entry.index, |newest| (newest.as_str() >= "20250707") as u8)
    }

    /// What the main program calls its save states, see `states::slots`.
    pub fn state_name(&self) -> String {
        format!("{}/{}", self.system.id, stem(&self.path))
    }

    /// The title without region and revision tags.
    pub fn short_title(&self) -> &str {
        let tags = [" (", " ["].iter().filter_map(|open| self.title.find(open)).filter(|&i| i > 0);
        let end = tags.min().unwrap_or(self.title.len());
        &self.title[..end]
    }

    /// The title as people write it, without tags. Files may have "_" where there was a space or a "&".
    pub fn name(&self) -> String {
        let title = without_first_tags(&self.title);
        let end = title.char_indices().skip(1).find(|(_, c)| "([".contains(*c)).map_or(title.len(), |(i, _)| i);
        let name = title[..end].replace(" _ ", " & ").replace('_', " ");
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            self.title.clone()
        } else {
            name
        }
    }

    /// What the title says of this version: region, revision, languages. What is between "[" and "]" tells apart files
    /// of the same version, and is only in the list of versions.
    pub fn tags(&self) -> Vec<&str> {
        let (mut tags, mut inside, mut start) = (Vec::new(), 0, None);
        for (i, c) in self.title.char_indices() {
            match c {
                '[' => inside += 1,
                ']' if inside > 0 => inside -= 1,
                '(' if inside == 0 => start = start.or(Some(i + 1)),
                ')' if inside == 0 => tags.extend(start.take().map(|start| self.title[start..i].trim())),
                _ => {}
            }
        }
        tags.retain(|tag| !tag.is_empty());
        tags
    }

    /// The name and the tags.
    pub fn full_name(&self) -> String {
        self.tags().iter().fold(self.name(), |name, tag| format!("{name} ({tag})"))
    }

    /// Nothing knows what it is: `Others.zip` is where such files are kept.
    pub fn is_unknown(&self) -> bool {
        self.path.starts_with("Others.zip/")
    }

    /// Changed after it was made, as the web manager found out.
    pub fn is_mod(&self) -> bool {
        self.path.starts_with("Mods.zip/") || self.path.starts_with("Mods/")
    }

    /// The game itself, in memory, as patches are made for.
    pub fn read(&self, root: &Path) -> std::io::Result<Vec<u8>> {
        let folder = self.system.folder(root);
        let broken = || std::io::Error::new(std::io::ErrorKind::InvalidData, format!("cannot read {:?}", self.path));
        let data = match in_zip(&self.path) {
            Some((zip, name)) => {
                let mut zip = Zip::open(&folder.join(zip)).ok_or_else(broken)?;
                let index = zip.members.iter().position(|m| m.name == name).ok_or_else(broken)?;
                zip.packed(index).and_then(|packed| Some(packed.unpacked()?.into_owned())).ok_or_else(broken)?
            }
            None if fs::metadata(folder.join(&self.path))?.len() > zip::MOST => return Err(broken()),
            None => fs::read(folder.join(&self.path))?,
        };
        Ok(zip::cartridge(&self.path, data))
    }

    fn exists(&self, root: &Path) -> bool {
        // The file, or the zip that holds it.
        self.system.folder(root).join(in_zip(&self.path).map_or(&*self.path, |(zip, _)| zip)).exists()
    }
}

/// The zips for all the games of a system, which may happen to have a single one.
const SHARED: [&str; 4] = ["Originals.zip", "Modern.zip", "Mods.zip", "Others.zip"];

/// The path of a zip and the one inside it, when a game is in one.
pub fn in_zip(path: &str) -> Option<(&str, &str)> {
    let end = path.to_ascii_lowercase().find(".zip/")? + 4;
    Some((&path[..end], &path[end + 1..]))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn stem(name: &str) -> &str {
    let name = name.rsplit('/').next().unwrap_or(name);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Not a game, by its name or the one of its folder, as in the classic menu.
fn is_bios(path: &str) -> bool {
    path.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word.eq_ignore_ascii_case("bios"))
}

/// Folders inside a system's folder are looked into this deep.
const DEPTH: usize = 4;

/// Calls `found` with the relative path of every file, until it returns false.
fn walk(folder: &Path, inside: &str, depth: usize, found: &mut dyn FnMut(&str, &fs::DirEntry) -> bool) -> bool {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if name.starts_with('.') {
            continue;
        }
        let path = if inside.is_empty() { name.clone() } else { format!("{inside}/{name}") };
        let keep_going = match entry.file_type() {
            Ok(t) if t.is_dir() => depth == 0 || walk(&entry.path(), &path, depth - 1, found),
            Ok(_) => found(&path, &entry),
            Err(_) => true,
        };
        if !keep_going {
            return false;
        }
    }
    true
}

fn depth(system: &System) -> usize {
    if system.id == ARCADE {
        0 // below are the cores and the alternative versions
    } else {
        DEPTH
    }
}

/// Whether the system is worth a tab. Much faster than `scan`, as it opens nothing.
pub fn has_games(root: &Path, system: &System) -> bool {
    !walk(&system.folder(root), "", depth(system), &mut |path, _| {
        system.entry(path).is_none() && !(system.opens_zips() && has_extension(path, &["zip"]))
    })
}

/// The folders that `scan` looks into.
pub fn folders(root: &Path, system: &System) -> Vec<PathBuf> {
    fn add(folder: PathBuf, depth: usize, all: &mut Vec<PathBuf>) {
        let inside = fs::read_dir(&folder).into_iter().flatten().flatten().filter(|entry| {
            entry.file_type().is_ok_and(|t| t.is_dir()) && !entry.file_name().to_string_lossy().starts_with('.')
        });
        let inside: Vec<_> = if depth == 0 { Vec::new() } else { inside.map(|entry| entry.path()).collect() };
        all.push(folder);
        inside.into_iter().for_each(|folder| add(folder, depth - 1, all));
    }
    let mut all = Vec::new();
    if system.folder(root).is_dir() {
        add(system.folder(root), depth(system), &mut all);
    }
    all
}

pub fn scan(root: &Path, system: &'static System) -> Vec<Game> {
    catalogue(root, system).into_iter().map(|(game, _)| game).collect()
}

/// The games of a system with their CRC32, when it is known: of the ones inside zips it always is.
pub fn catalogue(root: &Path, system: &'static System) -> Vec<(Game, Option<Sums>)> {
    let folder = system.folder(root);
    let mut names = HashMap::new();
    if system.id == NEOGEO {
        names = romsets(&fs::read_to_string(folder.join("romsets.xml")).unwrap_or_default());
    }
    let mut zips = ZipIndex::open(root, system);
    let mut games = Vec::new();
    walk(&folder, "", depth(system), &mut |path, entry| {
        if is_bios(path) {
            return true;
        }
        let title = stem(path);
        if system.entry(path).is_some() {
            let title = names.get(&title.to_lowercase()).map_or_else(|| title.to_string(), |set| set.title.clone());
            // The other zips next to the Neo Geo games are for the arcade cores.
            if names.is_empty() || !has_extension(path, &["zip"]) || names.contains_key(&stem(path).to_lowercase()) {
                let sums = zips.alone(path, entry);
                games.push((Game { system, title, path: path.to_string() }, sums));
            }
        } else if system.opens_zips() && has_extension(path, &["zip"]) {
            let inside = zips.roms(path, entry, system);
            for (rom, sums) in inside.iter().filter(|(rom, _)| !is_bios(rom)) {
                // A zip with a single game is named after it, usually better than the file inside.
                let own = inside.len() == 1 && !SHARED.contains(&path) && !stem(rom).starts_with(title);
                let title = if own { title } else { stem(rom) };
                games.push((
                    Game { system, title: title.to_string(), path: format!("{path}/{rom}") },
                    Some(sums.clone()),
                ));
            }
        }
        true
    });
    zips.close();
    games.sort_by_cached_key(|(game, _)| game.title.to_lowercase());
    games
}

fn xml_text(text: &str) -> String {
    text.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

struct Romset {
    title: String,
    maker: String,
    year: String,
}

/// The Neo Geo sets, by the name of their file in lower case.
fn romsets(xml: &str) -> HashMap<String, Romset> {
    let attribute = |tag: &str, name: &str| {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(xml_text(&tag[start..start + tag[start..].find('"')?]))
    };
    let mut sets = HashMap::new();
    for tag in xml.split("<romset ").skip(1) {
        let tag = format!(" {}", &tag[..tag.find('>').unwrap_or(tag.len())]);
        if let (Some(files), Some(title)) = (attribute(&tag, "name"), attribute(&tag, "altname")) {
            for file in files.split(',') {
                let (maker, year) = (attribute(&tag, "publisher"), attribute(&tag, "year"));
                let (maker, year) = (maker.unwrap_or_default(), year.unwrap_or_default());
                sets.insert(file.trim().to_lowercase(), Romset { title: title.clone(), maker, year });
            }
        }
    }
    sets
}

/// Keeps the CRC32 of a game that is a file by itself, for the next time. `stamp` is from before it
/// was read, so that a change meanwhile is noticed.
pub fn remember_sums(root: &Path, system: &System, path: &str, stamp: String, sums: Sums) {
    // A zip with games inside is a folder here, not a game.
    if system.entry(path).is_none() || path.contains(['\t', '\n']) {
        return;
    }
    let mut index = ZipIndex::open(root, system);
    index.known.insert(path.to_string(), (stamp, vec![(String::new(), sums)]));
    index.changed = true;
    index.close();
}

/// Tells whether a file is still the same.
pub fn stamp(meta: &fs::Metadata) -> String {
    let time = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    format!("{} {}", meta.len(), time.map_or(0, |t| t.as_secs()))
}

/// Remembers what is inside each zip: opening thousands of them takes long.
struct ZipIndex {
    file: PathBuf,
    /// Path to size and time, then the ROMs inside with their CRC32. A game that is not in a zip has
    /// a single one, without a name.
    known: HashMap<String, (String, Vec<(String, Sums)>)>,
    changed: bool,
}

/// The first line of an index. In older ones the games are without what they say of themselves.
const INDEX: &str = "# 6";

impl ZipIndex {
    fn open(root: &Path, system: &System) -> ZipIndex {
        let file = root.join("mistry/index").join(system.id);
        let mut text = fs::read_to_string(&file).unwrap_or_default();
        // Only NES games say more than in the one before.
        let right = |name: &str, first: &[&str]| {
            system.entry(name).is_none() || first.iter().any(|first| text.starts_with(first))
        };
        if !(right("a.nes", &[INDEX]) && ["a.smd", "a.sfc"].iter().all(|name| right(name, &[INDEX, "# 5"]))) {
            text.clear();
        }
        let known = text
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let (path, stamp) = (fields.next()?.to_string(), fields.next()?.to_string());
                let rom = |field: &str| {
                    let (sums, name) = field.split_once(' ')?;
                    let mut sums = sums.splitn(4, ':');
                    let crc = u32::from_str_radix(sums.next()?, 16).ok()?;
                    let bare = u32::from_str_radix(sums.next()?, 16).ok();
                    let mut text = || Some(sums.next()?.replace('_', " "));
                    let inner = text().zip(text()).map(|(code, title)| Inner { code, title });
                    let sums = Sums { crc, bare, inner };
                    Some((name.to_string(), sums))
                };
                Some((path, (stamp, fields.map(rom).collect::<Option<_>>()?)))
            })
            .collect();
        ZipIndex { file, known, changed: false }
    }

    fn roms(&mut self, path: &str, entry: &fs::DirEntry, system: &System) -> &[(String, Sums)] {
        let stamp = entry.metadata().map_or(String::new(), |m| stamp(&m));
        if self.known.get(path).is_none_or(|(known, _)| *known != stamp) {
            let mut inside = Vec::new();
            if let Some(mut zip) = Zip::open(&entry.path()) {
                for i in 0..zip.members.len() {
                    let name = zip.members[i].name.clone();
                    if system.entry(&name).is_some() && !name.contains(['\t', '\n']) {
                        inside.push((name, zip.sums(i)));
                    }
                }
            }
            self.known.insert(path.to_string(), (stamp, inside));
            self.changed = true;
        }
        &self.known[path].1
    }

    fn alone(&self, path: &str, entry: &fs::DirEntry) -> Option<Sums> {
        let (known, sums) = self.known.get(path)?;
        let (_, sums) = sums.first().filter(|(name, _)| name.is_empty())?;
        entry.metadata().is_ok_and(|m| *known == stamp(&m)).then(|| sums.clone())
    }

    fn close(self) {
        if !self.changed {
            return;
        }
        let mut text = format!("{INDEX}\n");
        for (path, (stamp, inside)) in self.known {
            text += &format!("{path}\t{stamp}");
            for (rom, Sums { crc, bare, inner }) in inside {
                let bare = bare.map_or("-".into(), |bare| format!("{bare:08X}"));
                let inner = inner.map_or(String::new(), |i| format!(":{}:{}", i.code, i.title).replace(' ', "_"));
                text += &format!("\t{crc:08X}:{bare}{inner} {rom}");
            }
            text.push('\n');
        }
        let saved = fs::create_dir_all(self.file.parent().unwrap_or(Path::new("/")));
        if let Err(e) = saved.and_then(|()| crate::install::replace(&self.file, text.as_bytes())) {
            eprintln!("cannot save {}: {e}", self.file.display());
        }
    }
}

/// The pictures that the web manager downloaded for a system.
pub struct Covers {
    folder: PathBuf,
    /// By the path of the game: the web manager says which one it is.
    known: HashMap<String, String>,
    /// Title, region and name of every file.
    files: Vec<(String, String, String)>,
}

impl Covers {
    pub fn open(root: &Path, system: &System) -> Covers {
        let folder = root.join("mistry/library/.meta").join(system.id);
        let list = fs::read_to_string(folder.join("covers.tsv")).unwrap_or_default();
        let known = list.lines().filter_map(|line| line.split_once('\t')).map(|(a, b)| (a.into(), b.into())).collect();
        let files = fs::read_dir(&folder).into_iter().flatten().flatten().filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let name = file.strip_suffix(".case.png")?;
            let (title, region) = match name.rsplit_once('.') {
                Some((title, region @ ("EU" | "US" | "JP"))) => (title, region),
                _ => (name, ""),
            };
            Some((plain(title), region.to_string(), file))
        });
        Covers { known, files: files.collect(), folder }
    }

    /// The name of the file.
    pub fn find(&self, game: &Game) -> Option<&str> {
        if let Some(name) = self.known.get(&game.path).filter(|name| self.folder.join(name).exists()) {
            return Some(name);
        }
        let (wanted, own) = (plain(&game.name()), region(&game.title));
        let found = self.files.iter().filter(|(title, ..)| *title == wanted).filter_map(|(_, of, name)| {
            let rank = if of == own { 0 } else { 1 + ["EU", "US", "JP", ""].iter().position(|r| r == of)? };
            Some((rank, name))
        });
        found.min_by_key(|f| f.0).map(|f| f.1.as_str())
    }
}

/// The picture of a game, of the first of its versions that has one: put in `mistry/covers/` by hand, or one that the web
/// manager downloaded.
pub fn cover(root: &Path, versions: &[Game]) -> Option<PathBuf> {
    let system = versions.first()?.system;
    let own = |game: &Game| root.join("mistry/covers").join(system.id).join(format!("{}.png", game.title));
    if let Some(own) = versions.iter().map(own).find(|path| path.exists()) {
        return Some(own);
    }
    let covers = Covers::open(root, system);
    versions.iter().find_map(|game| covers.find(game)).map(|name| covers.folder.join(name))
}

/// Year, maker, genre and players. Any of them may be empty.
pub type Facts = [String; 4];

/// What is known about the games: downloaded by the web manager from libretro-database,
/// or said by the arcade and Neo Geo files themselves.
#[derive(Default)]
pub struct Encyclopedia {
    /// By system, then by path.
    read: HashMap<&'static str, HashMap<String, Facts>>,
}

impl Encyclopedia {
    pub fn facts(&mut self, root: &Path, game: &Game) -> Facts {
        let known = self.read.entry(game.system.id).or_insert_with(|| {
            let file = root.join("mistry/library/.meta").join(game.system.id).join("details.tsv");
            let text = fs::read_to_string(file).unwrap_or_default();
            let mut known = HashMap::new();
            for line in text.lines() {
                let mut fields = line.split('\t').map(String::from);
                if let Some(path) = fields.next() {
                    known.insert(path, std::array::from_fn(|_| fields.next().unwrap_or_default()));
                }
            }
            if game.system.id == NEOGEO {
                let xml = fs::read_to_string(game.system.folder(root).join("romsets.xml")).unwrap_or_default();
                for (name, set) in romsets(&xml) {
                    known.insert(name, [set.year, set.maker, String::new(), String::new()]);
                }
            }
            known
        });
        let key = if game.system.id == NEOGEO { stem(&game.path).to_lowercase() } else { game.path.clone() };
        if game.system.id == ARCADE && !known.contains_key(&key) {
            let mra = fs::read_to_string(game.system.folder(root).join(&game.path)).unwrap_or_default();
            let element = |name: &str| {
                let start = mra.find(&format!("<{name}>")).map_or(mra.len(), |i| i + name.len() + 2);
                let value = &mra[start..];
                xml_text(value[..value.find('<').unwrap_or(0)].trim())
            };
            // "2 (alternating)"
            let players = element("players").chars().take_while(char::is_ascii_digit).collect();
            known.insert(key.clone(), [element("year"), element("manufacturer"), element("category"), players]);
        }
        known.get(&key).cloned().unwrap_or_default()
    }
}

/// The boxes of the web manager are for Europe, America or Japan.
fn region(title: &str) -> &'static str {
    let tags = title.find('(').map_or("", |i| &title[i..]);
    let has = |names: &[&str]| names.iter().any(|n| tags.contains(n));
    if has(&["USA", "(U)"]) {
        "US"
    } else if has(&["Japan", "(J)"]) {
        "JP"
    } else {
        "EU"
    }
}

const OWN_LISTS: &str = "mistry/lists";

/// A list of games that Mistry keeps, in a file of its own.
#[derive(Clone, Debug, PartialEq)]
pub enum List {
    Recent,
    Favourites,
    /// Made by the player. The name is the one of its file too, so it has no dots nor what a card does not take.
    Own(String),
}

impl List {
    fn file(&self, root: &Path) -> PathBuf {
        match self {
            List::Recent => root.join("mistry/recents"),
            List::Favourites => root.join("mistry/favourites"),
            List::Own(name) => root.join(OWN_LISTS).join(name),
        }
    }

    /// The lists that the player made, by name.
    pub fn own(root: &Path) -> Vec<List> {
        let files = fs::read_dir(root.join(OWN_LISTS)).into_iter().flatten().flatten();
        let files = files.filter(|file| file.file_type().is_ok_and(|kind| kind.is_file()));
        let names = files.filter_map(|file| file.file_name().into_string().ok());
        let mut names: Vec<String> = names.filter(|name| !name.contains('.')).collect();
        names.sort_by_cached_key(|name| name.to_lowercase());
        names.into_iter().map(List::Own).collect()
    }

    pub fn read(&self, root: &Path) -> Vec<Game> {
        let text = fs::read_to_string(self.file(root)).unwrap_or_default();
        text.lines()
            .filter_map(|line| {
                let mut parts = line.split('\t');
                Some(Game { system: system(parts.next()?)?, title: parts.next()?.into(), path: parts.next()?.into() })
            })
            .collect()
    }

    /// Without the games that are no longer there.
    pub fn read_present(&self, root: &Path) -> Vec<Game> {
        let mut games = self.read(root);
        games.retain(|g| g.exists(root));
        games
    }

    /// A list of the player is there while it has games.
    pub fn write(&self, root: &Path, games: &[Game]) -> std::io::Result<()> {
        let file = self.file(root);
        if let List::Own(_) = self {
            if games.is_empty() {
                fs::remove_file(file)?;
                let _ = fs::remove_dir(root.join(OWN_LISTS)); // the last one
                return Ok(());
            }
            fs::create_dir_all(root.join(OWN_LISTS))?;
        }
        let text: String = games.iter().map(|g| format!("{}\t{}\t{}\n", g.system.id, g.title, g.path)).collect();
        crate::install::replace(&file, text.as_bytes())
    }

    /// Adds the first of these versions of a game, or takes out the ones that are there.
    pub fn toggle(&self, root: &Path, versions: &[Game]) -> std::io::Result<()> {
        self.change(root, versions, None)
    }

    /// The same, to have it in or out whichever it was.
    pub fn put(&self, root: &Path, versions: &[Game], inside: bool) -> std::io::Result<()> {
        self.change(root, versions, Some(inside))
    }

    fn change(&self, root: &Path, versions: &[Game], wanted: Option<bool>) -> std::io::Result<()> {
        let _alone = crate::shortcuts::alone();
        let mut games = self.read(root);
        let inside = games.iter().any(|g| versions.contains(g));
        if wanted == Some(inside) {
            return Ok(());
        }
        if inside {
            games.retain(|g| !versions.contains(g));
        } else {
            games.extend(versions.first().cloned());
            games.sort_by_cached_key(|g| g.title.to_lowercase());
        }
        self.write(root, &games)
    }
}

const RECENTS: usize = 20;

pub fn remember(root: &Path, game: &Game) -> std::io::Result<()> {
    let _alone = crate::shortcuts::alone();
    let mut list = List::Recent.read(root);
    list.retain(|g| g != game);
    list.insert(0, game.clone());
    list.truncate(RECENTS);
    List::Recent.write(root, &list)
}

/// Lower case letters and digits without accents, and single spaces.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars().flat_map(char::to_lowercase) {
        let ch = match ch {
            'à'..='å' => 'a',
            'ç' => 'c',
            'è'..='ë' => 'e',
            'ì'..='ï' => 'i',
            'ñ' => 'n',
            'ò'..='ö' | 'ō' => 'o',
            'ù'..='ü' | 'ū' => 'u',
            c => c,
        };
        if ch.is_alphanumeric() {
            out.push(ch);
        } else if ch != '\'' && !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

/// The title without the tags that it starts with.
fn without_first_tags(title: &str) -> &str {
    let mut name = title.trim();
    while let Some(end) = name.strip_prefix('[').and_then(|rest| rest.find(']')) {
        name = name[end + 2..].trim_start();
    }
    name
}

/// What the versions of a game have in common: its title without the tags of the dump, such as
/// the region, nor the ones a file may start with.
pub fn group(title: &str) -> String {
    let name = without_first_tags(title);
    let name = plain(&name.split(['(', '[']).next().unwrap_or_default().replace('&', " and "));
    let name = name.trim_end();
    let name = name.strip_suffix(" the").or_else(|| name.strip_prefix("the ")).unwrap_or(name);
    if name.is_empty() {
        plain(title).trim_end().to_string()
    } else {
        name.to_string()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn names_as_people_write_them() {
        let game = |title: &str| Game { system: system("NES").unwrap(), title: title.into(), path: String::new() };
        for (title, name, full) in [
            ("Aladdin (USA) (Rev A)", "Aladdin", "Aladdin (USA) (Rev A)"),
            ("Joe _ Mac [G_JMAC]", "Joe & Mac", "Joe & Mac"),
            ("Back_to_the_future_23", "Back to the future 23", "Back to the future 23"),
            ("Captain_Tsubasa_(J)", "Captain Tsubasa", "Captain Tsubasa (J)"),
            ("Action52(Unl)", "Action52", "Action52 (Unl)"),
            ("Lancer [Gley (J) [!][T+Rus (2013)]] (Japan)", "Lancer", "Lancer (Japan)"),
            ("[hack] Mario (E) [!]", "Mario", "Mario (E)"),
            ("[!]", "[!]", "[!]"),
            ("(c) 1999", "(c) 1999", "(c) 1999 (c)"),
            ("Pokémon (", "Pokémon", "Pokémon"),
        ] {
            let game = game(title);
            assert_eq!((&*game.name(), &*game.full_name()), (name, full));
        }
        assert_eq!(game("Sonic (USA, Europe) (Rev 1) [!]").tags(), ["USA, Europe", "Rev 1"]);
        assert!(game("Sonic").tags().is_empty());
    }

    #[test]
    fn versions_of_a_game() {
        let sonic = group("Sonic The Hedgehog 2 (World) (Rev A) (patched - Prototype Sprites)");
        assert_eq!(sonic, "sonic the hedgehog 2");
        assert_eq!(group("Sonic the Hedgehog 2"), sonic);
        assert_eq!(group("Sonic_the_Hedgehog_2 [!]"), sonic);
        assert_ne!(group("Sonic the Hedgehog 3"), sonic);
        assert_eq!(group("Sonic & Knuckles (World)"), group("Sonic and Knuckles"));
        assert_ne!(group("Sonic & Knuckles + Sonic The Hedgehog 2 (World)"), sonic);
        assert_eq!(group("Legend of Zelda, The (USA)"), group("The Legend of Zelda"));
        assert_eq!(group("[SHC] [expo2022] 773 - Sonic 2 (By X)"), "773 sonic 2");
        assert_eq!(group("[BIOS]"), "bios");
        assert_eq!(group("(E)"), "e");
        assert_eq!(group("ロックマン"), "ロックマン");
    }

    pub fn zip_of(names: &[&str]) -> Vec<u8> {
        let mut out = b"body".to_vec();
        let start = out.len() as u32;
        for (i, name) in names.iter().enumerate() {
            let mut header = vec![0u8; 46];
            header[16] = i as u8;
            header[..4].copy_from_slice(b"PK\x01\x02");
            header[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend(header);
            out.extend(name.as_bytes());
        }
        let mut end = vec![0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[10..12].copy_from_slice(&(names.len() as u16).to_le_bytes());
        end[12..16].copy_from_slice(&(out.len() as u32 - start).to_le_bytes());
        end[16..20].copy_from_slice(&start.to_le_bytes());
        out.extend(end);
        out
    }

    fn card(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("mistry-lib-{name}-{}", std::process::id()));
        fs::create_dir_all(root.join("mistry")).unwrap();
        fs::create_dir_all(root.join("_Console")).unwrap();
        root
    }

    fn titles(games: &[Game]) -> Vec<&str> {
        games.iter().map(|g| g.title.as_str()).collect()
    }

    #[test]
    fn a_game_alone_in_a_shared_zip_has_its_own_title() {
        let root = card("alone");
        let dir = root.join("games/SNES");
        fs::create_dir_all(dir.join("Modern")).unwrap();
        for (zip, rom) in [("Modern.zip", "Nova.sfc"), ("Others.zip", "Demo.sfc"), ("Modern/Rex (World).zip", "x.sfc")]
        {
            fs::write(dir.join(zip), zip_of(&[rom])).unwrap();
        }
        assert_eq!(titles(&scan(&root, system("SNES").unwrap())), ["Demo", "Nova", "Rex (World)"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn scans_without_changing_the_folder() {
        let root = card("scan");
        let dir = root.join("games/SNES");
        fs::create_dir_all(dir.join("Japan/A")).unwrap();
        fs::write(dir.join("F-Zero (USA).sfc"), b"x").unwrap();
        fs::write(dir.join("Japan/A/Umihara Kawase.SFC"), b"x").unwrap();
        fs::write(dir.join("boot1.rom"), b"x").unwrap();
        fs::write(dir.join("Broken.zip"), b"PK").unwrap();
        fs::write(dir.join("Goof Troop (Europe).zip"), zip_of(&["Goof & Troop.sfc", "info.txt"])).unwrap();
        fs::write(dir.join("Pack.zip"), zip_of(&["b/Zelda.sfc", "b/Contra.smc"])).unwrap();

        let snes = system("snes").unwrap();
        assert!(has_games(&root, snes) && !has_games(&root, system("NES").unwrap()));
        let games = scan(&root, snes);
        assert_eq!(titles(&games), ["Contra", "F-Zero (USA)", "Goof Troop (Europe)", "Umihara Kawase", "Zelda"]);
        assert_eq!(games[1].short_title(), "F-Zero");
        let old = Game { system: snes, title: "Zelda [E] (hack)".into(), path: String::new() };
        assert_eq!(old.short_title(), "Zelda");
        let crcs: Vec<_> = catalogue(&root, snes).into_iter().map(|(_, sums)| sums.map(|s| s.crc)).collect();
        assert_eq!(crcs, [Some(1), None, Some(0), None, Some(0)]);
        assert_eq!(games[0].path, "Pack.zip/b/Contra.smc");
        assert!(games[2].mgl(&root).contains("path=\"Goof Troop (Europe).zip/Goof &amp; Troop.sfc\""));
        // The second time the zips are not opened, unless they changed.
        assert_eq!(scan(&root, snes), games);
        fs::write(dir.join("Pack.zip"), zip_of(&["Contra.sfc"])).unwrap();
        assert_eq!(scan(&root, snes).len(), 4);

        assert!(games[1].mgl(&root).contains("index=\"1\""));
        fs::write(root.join("_Console/SNES_20250605.rbf"), b"x").unwrap();
        assert!(games[1].mgl(&root).contains("index=\"0\""));
        fs::write(root.join("_Console/SNES_20260823.rbf"), b"x").unwrap();
        assert!(games[1].mgl(&root).contains("index=\"1\""));

        for game in [&games[2], &games[1], &games[2]] {
            remember(&root, game).unwrap();
        }
        assert_eq!(List::Recent.read_present(&root), [games[2].clone(), games[1].clone()]);
        List::Favourites.toggle(&root, &games[3..4]).unwrap();
        List::Favourites.toggle(&root, &games[1..2]).unwrap();
        List::Favourites.toggle(&root, &games[3..4]).unwrap();
        assert_eq!(List::Favourites.read(&root), [games[1].clone()]);
        fs::remove_file(dir.join("F-Zero (USA).sfc")).unwrap();
        assert_eq!(List::Recent.read_present(&root), [games[2].clone()]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 5);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_mega_drive_game_says_what_it_is_and_a_bios_is_none() {
        let root = card("inner");
        let folder = root.join("games/MegaDrive");
        fs::create_dir_all(folder.join("BIOS")).unwrap();
        let mut rom = vec![0; 1024];
        rom[0x100..0x104].copy_from_slice(b"SEGA");
        rom[0x150..0x15B].copy_from_slice(b"GOLDEN AXE:");
        rom[0x180..0x18E].copy_from_slice(b"GM MK-1122 -00");
        for name in ["a_b.bin", "BIOS/OS.bin", "[BIOS] Mega-CD.md", "Bioship Paradise.md"] {
            fs::write(folder.join(name), &rom).unwrap();
        }
        let mut zip = std::process::Command::new("zip");
        zip.args(["-qm", "p.zip", "a_b.bin", "[BIOS] Mega-CD.md"]).current_dir(&folder);
        assert!(zip.status().unwrap().success());
        fs::write(folder.join("BIOS.md"), &rom).unwrap();
        let system = system("MegaDrive").unwrap();
        // The second time it comes from the index.
        for _ in 0..2 {
            let games = catalogue(&root, system);
            assert_eq!(
                games.iter().map(|(g, _)| &*g.path).collect::<Vec<_>>(),
                ["p.zip/a_b.bin", "Bioship Paradise.md"]
            );
            let inner = games[0].1.as_ref().unwrap().inner.as_ref().unwrap();
            assert_eq!((&*inner.code, &*inner.title), ("GM MK-1122 -00", "GOLDEN AXE"));
        }
        assert!(fs::read_to_string(root.join("mistry/index/MegaDrive"))
            .unwrap()
            .contains("GM_MK-1122_-00:GOLDEN_AXE a_b"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn covers_of_the_web_manager() {
        let root = card("covers");
        let folder = root.join("mistry/library/.meta/SNES");
        fs::create_dir_all(&folder).unwrap();
        for name in ["F-Zero.EU", "F-Zero.US", "Final Fantasy III.US", "Zelda"] {
            fs::write(folder.join(format!("{name}.case.png")), b"x").unwrap();
        }
        fs::write(folder.join("covers.tsv"), "ff3.sfc\tFinal Fantasy III.US.case.png\ngone.sfc\tGone.png\n").unwrap();
        let find = |title: &str, path: &str| {
            let game = Game { system: &SYSTEMS[1], title: title.into(), path: path.into() };
            cover(&root, &[game]).map(|p| p.file_name().unwrap().to_str().unwrap().to_string())
        };
        assert_eq!(find("F-Zero (USA)", "a.sfc").unwrap(), "F-Zero.US.case.png");
        assert_eq!(find("F-Zero (Japan)", "a.sfc").unwrap(), "F-Zero.EU.case.png");
        assert_eq!(find("ff3", "ff3.sfc").unwrap(), "Final Fantasy III.US.case.png");
        assert_eq!(find("Zelda", "z.sfc").unwrap(), "Zelda.case.png");
        assert_eq!(find("Contra", "c.sfc"), None);
        fs::create_dir_all(root.join("mistry/covers/SNES")).unwrap();
        fs::write(root.join("mistry/covers/SNES/Zelda.png"), b"x").unwrap();
        assert_eq!(find("Zelda", "z.sfc").unwrap(), "Zelda.png");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn neo_geo_arcade_and_shared_cores() {
        let root = card("kinds");
        let xml =
            "<romsets>\n<romset name=\"mslug,mslugh\" altname=\"Metal Slug &amp; co\" year=\"1996\"/>\n</romsets>";
        for (file, body) in [
            ("games/NEOGEO/romsets.xml", xml),
            ("games/NEOGEO/pack/mslug.zip", "x"),
            ("games/NEOGEO/pack/pacman.zip", "x"),
            ("games/GameGear/Columns.gg", "x"),
            ("games/PSX/Tekken 3/Tekken 3.cue", "x"),
            (
                "_Arcade/1942 (Revision B).mra",
                "<year>1984</year>\n<manufacturer>Capcom</manufacturer>\n<players>2 (alternating)</players>",
            ),
            ("mistry/library/.meta/GameGear/details.tsv", "Columns.gg\t1990\tSega\tPuzzle\t\n"),
            ("_Arcade/_alternatives/1942 (Set 2).mra", "x"),
        ] {
            fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            fs::write(root.join(file), body).unwrap();
        }
        let first = |id: &str| scan(&root, system(id).unwrap()).remove(0);
        assert_eq!(titles(&scan(&root, system("NEOGEO").unwrap())), ["Metal Slug & co"]);
        assert!(first("GameGear")
            .mgl(&root)
            .contains("<setname>GameGear</setname>\n<file delay=\"1\" type=\"f\" index=\"2\""));
        assert!(first("PSX").mgl(&root).contains("type=\"s\" index=\"1\" path=\"Tekken 3/Tekken 3.cue\""));
        assert_eq!(scan(&root, system("_Arcade").unwrap()).len(), 1);
        let mut known = Encyclopedia::default();
        assert_eq!(known.facts(&root, &first("_Arcade")), ["1984", "Capcom", "", "2"]);
        assert_eq!(known.facts(&root, &first("NEOGEO")), ["1996", "", "", ""]);
        assert_eq!(known.facts(&root, &first("GameGear")), ["1990", "Sega", "Puzzle", ""]);
        assert_eq!(known.facts(&root, &first("PSX")), ["", "", "", ""]);
        let launcher = first("_Arcade").launcher(&root, &root.join("x.mgl")).unwrap();
        assert_eq!(launcher, root.join("_Arcade/1942 (Revision B).mra"));
        fs::remove_dir_all(&root).unwrap();
    }
}
