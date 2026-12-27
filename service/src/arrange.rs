//! Puts the games of a system in order: in one zip, or in a zip for each game with its versions. The
//! files they come from stay as they are. The only zips it replaces or deletes are the ones it made
//! itself, and only once every game in them is in the new ones.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path};

use crate::library::{self, System};
use crate::nes;
use crate::zip::{may_be_swapped, Member, Packed, Writer, Zip, HEAD, MOST};

/// Where the games of its time go, later ones, and the ones that somebody changed: a zip, or a folder with zips.
const PLACES: [&str; 3] = ["Originals", "Modern", MODS];
/// Its zip has a folder for each game.
const MODS: &str = "Mods";
/// Inside the zip of a system, where the games with more than one version have all of them.
const VERSIONS: &str = "Versions";
/// Tells the zips made here from any other.
const MARK: &[u8] = b"Made by Mistry";
/// A zip being made, in the folder where it will be.
const PART: &str = ".arrange.mistry-part";
/// Zips open at the same time, at most.
const OPEN: usize = 16;
/// Left free on the card.
const SPARE: u64 = 64 << 20;

/// A file that has to be in the zip.
pub struct Wanted {
    /// Of what will be in the zip: the file as it is, with its bytes put in place, or with the header below.
    pub crc: u32,
    /// The right one of a NES game.
    pub header: Option<nes::Header>,
    /// From the folder of the system; may point inside a zip.
    pub from: String,
    pub to: String,
}

/// A zip that has to be there, from the folder of the system.
pub struct Order {
    pub path: String,
    pub files: Vec<Wanted>,
}

/// Whether it stays inside the folder it starts from.
fn plain(path: &str) -> bool {
    Path::new(path).components().all(|c| matches!(c, Component::Normal(_))) && !path.is_empty() && !path.contains('\\')
}

/// Reads the list that the page sends: in each line a zip, a CRC32, where the file is, its name in
/// the zip and, if it needs another, its header. None if any of it is not something that can be made.
pub fn orders(list: &str, system: &System) -> Option<Vec<Order>> {
    let mut orders: Vec<Order> = Vec::new();
    let mut known = HashSet::new();
    for line in list.lines() {
        let (path, crc, from, to, header) = match line.split('\t').collect::<Vec<_>>()[..] {
            [path, crc, from, to] => (path, crc, from, to, None),
            [path, crc, from, to, header] if nes::is_nes(from) => (path, crc, from, to, Some(nes::header(header)?)),
            _ => return None,
        };
        let stem = path.strip_suffix(".zip")?;
        let one = PLACES.contains(&stem);
        let each = stem.split_once('/').is_some_and(|(place, name)| PLACES.contains(&place) && !name.contains('/'));
        let inside = match to.split('/').collect::<Vec<_>>()[..] {
            [_] => stem != MODS,
            [_, _] => stem == MODS,
            [folder, _, _] => one && stem != MODS && folder == VERSIONS,
            _ => false,
        };
        let hidden = |path: &str| path.split('/').any(|part| part.starts_with('.'));
        if !(one || each) || !inside || ![path, from, to].iter().all(|p| plain(p)) || hidden(path) || hidden(to) {
            return None;
        }
        // The card does not tell capitals apart.
        if !system.zips(from) || !system.zips(to) || !known.insert(format!("{path}/{to}").to_lowercase()) {
            return None;
        }
        let file = Wanted { crc: u32::from_str_radix(crc, 16).ok()?, header, from: from.into(), to: to.into() };
        match orders.iter_mut().find(|order| order.path == path) {
            Some(order) => order.files.push(file),
            None => orders.push(Order { path: path.into(), files: vec![file] }),
        }
    }
    (!orders.is_empty()).then_some(orders)
}

fn refused(name: &str, why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{name}: {why}"))
}

/// Where the games are taken from. A zip with thousands of them is opened only once.
struct Sources<'a> {
    folder: &'a Path,
    zips: HashMap<String, Option<Zip>>,
}

impl Sources<'_> {
    /// The zip a file is in, and which one it is there. None when it is not in a zip.
    fn zipped(&mut self, file: &Wanted) -> io::Result<Option<(&mut Zip, usize)>> {
        let Some((path, name)) = library::in_zip(&file.from) else { return Ok(None) };
        let place = self.folder.join(path);
        if !place.is_file() {
            return Ok(None);
        }
        if self.zips.len() >= OPEN && !self.zips.contains_key(path) {
            self.zips.clear();
        }
        let zip = self.zips.entry(path.to_string()).or_insert_with(|| Zip::open(&place)).as_mut();
        let zip = zip.ok_or_else(|| refused(&file.from, "its zip cannot be read"))?;
        let find = |right: &dyn Fn(&Member) -> bool| zip.members.iter().position(|m| m.name == name && right(m));
        let index =
            find(&|m| m.crc == file.crc).or_else(|| find(&|m| file.header.is_some() || may_be_swapped(name, m.size)));
        let index = index.ok_or_else(|| refused(&file.from, "it is not in its zip any more"))?;
        Ok(Some((zip, index)))
    }

    /// How much it takes in the new zip.
    fn size(&mut self, file: &Wanted) -> io::Result<u64> {
        let size = match self.zipped(file)? {
            Some((zip, index)) if zip.members[index].crc == file.crc => zip.members[index].packed,
            // It will not be packed.
            Some((zip, index)) => zip.members[index].size,
            None => fs::metadata(self.folder.join(&file.from))?.len(),
        };
        // Its name goes twice, each time after a header.
        Ok(size + 2 * file.to.len() as u64 + 76)
    }

    fn load(&mut self, file: &Wanted) -> io::Result<Packed> {
        let folder = self.folder;
        let packed = match self.zipped(file)? {
            Some((zip, index)) => zip.packed(index).ok_or_else(|| refused(&file.from, "its zip cannot be read"))?,
            None => {
                let mut data = Vec::new();
                fs::File::open(folder.join(&file.from))?.take(MOST + 1).read_to_end(&mut data)?;
                Packed::plain(data)
            }
        };
        if packed.size > MOST {
            return Err(refused(&file.from, "it is too big"));
        }
        if packed.crc == file.crc {
            return Ok(packed);
        }
        let changed = || refused(&file.from, "it is not what it was");
        if let Some(header) = &file.header {
            return packed.with_header(header, file.crc).ok_or_else(changed);
        }
        packed.in_place().filter(|game| game.crc == file.crc).ok_or_else(changed)
    }
}

/// Whether a zip has exactly these files.
fn has_all(zip: &Zip, wanted: &[Wanted]) -> bool {
    zip.members.len() == wanted.len() && zip.members.iter().zip(wanted).all(|(m, w)| m.name == w.to && m.crc == w.crc)
}

/// What tells a game from another, whatever its name.
fn contents(zip: &mut Zip) -> Vec<(u32, u64)> {
    (0..zip.members.len()).flat_map(|i| zip.contents(i, false)).collect()
}

/// Whether every game of a zip is among these, even if there it has its bytes in place, or the right header, and here not.
fn all_in(zip: &mut Zip, games: &HashSet<(u32, u64)>) -> bool {
    (0..zip.members.len()).all(|i| {
        let Member { crc, size, ref name, .. } = zip.members[i];
        let swapped = may_be_swapped(name, size);
        let bare = |zip: &mut Zip| zip.sums(i).bare.is_some_and(|bare| games.contains(&(bare, size - HEAD as u64)));
        games.contains(&(crc, size))
            || swapped && bare(zip)
            || zip.contents(i, true).iter().any(|game| games.contains(game))
    })
}

/// What the other zips made here have, as a game may go from one to another.
fn in_others(folder: &Path, path: &str) -> HashSet<(u32, u64)> {
    let each = PLACES.iter().flat_map(|place| fs::read_dir(folder.join(place)).into_iter().flatten().flatten());
    let all = each.map(|entry| entry.path()).chain(PLACES.map(|place| folder.join(format!("{place}.zip"))));
    let zips = all.filter(|zip| *zip != folder.join(path)).filter_map(|zip| Zip::open(&zip));
    zips.filter(|zip| zip.comment == MARK).flat_map(|mut zip| contents(&mut zip)).collect()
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

fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    // SAFETY: the path ends in zero, and the struct is only read once the call has filled it.
    unsafe {
        let mut about: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut about) == 0).then(|| about.f_bavail as u64 * about.f_frsize as u64)
    }
}

/// Makes a zip. It gets its name only after all that was written has been read again from the card
/// and is right. False if it was there already. `step` is called twice for each file.
fn gather(sources: &mut Sources, order: &Order, step: &mut dyn FnMut()) -> io::Result<bool> {
    let Order { path, files } = order;
    let to = sources.folder.join(path);
    let there = || io::Error::new(io::ErrorKind::AlreadyExists, format!("{path}: there is another one already"));
    let mut before = if to.exists() { Some(Zip::open(&to).ok_or_else(there)?) } else { None };
    if let Some(zip) = &before {
        if has_all(zip, files) {
            files.iter().for_each(|_| (0..2).for_each(|_| step()));
            return Ok(false);
        }
        if zip.comment != MARK {
            return Err(there());
        }
    }
    let size = files.iter().try_fold(0, |sum, file| Ok::<_, io::Error>(sum + sources.size(file)?))?;
    if size >= u32::MAX as u64 {
        return Err(refused(path, "it would be over 4 GB, the most a zip can have"));
    }
    let parent = to.parent().unwrap_or(sources.folder);
    fs::create_dir_all(parent)?;
    if free_space(parent).is_some_and(|free| free < size + SPARE) {
        return Err(io::ErrorKind::StorageFull.into());
    }
    let part = parent.join(PART);
    let mut make = || {
        // The card is mounted so that every write waits for it: a few big ones, not many small.
        let mut zip = Writer::new(io::BufWriter::with_capacity(1 << 20, fs::File::create(&part)?));
        for file in files {
            zip.add(&file.to, &sources.load(file)?)?;
            step();
        }
        let file = zip.finish(MARK)?.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        forget_cached(&file);
        let mut zip =
            Zip::open(&part).filter(|zip| has_all(zip, files)).ok_or_else(|| refused(path, "badly written"))?;
        for (i, file) in files.iter().enumerate() {
            if !zip.packed(i).is_some_and(|packed| packed.is_whole()) {
                return Err(refused(&file.from, "it does not unpack to what it should"));
            }
            step();
        }
        match &mut before {
            Some(old) => {
                let mut games: HashSet<_> = contents(&mut zip).into_iter().collect();
                let all = all_in(old, &games) || {
                    games.extend(in_others(sources.folder, path));
                    all_in(old, &games)
                };
                if !all {
                    return Err(refused(path, "the one there has games that the new one would not"));
                }
            }
            None if to.exists() => return Err(there()),
            None => {}
        }
        fs::rename(&part, &to)
    };
    let made = make();
    if made.is_err() {
        let _ = fs::remove_file(&part);
    }
    // It is another one now.
    sources.zips.remove(path);
    made.map(|()| true)
}

/// Deletes the zips made here that the new ones make useless: the other way of keeping the games.
fn retire(folder: &Path, orders: &[Order]) -> io::Result<()> {
    let new = orders.iter().filter_map(|order| Zip::open(&folder.join(&order.path)));
    let games: HashSet<_> = new.flat_map(|mut zip| contents(&mut zip)).collect();
    for place in PLACES {
        let one = format!("{place}.zip");
        let inside = fs::read_dir(folder.join(place)).into_iter().flatten().flatten();
        let old = inside.filter_map(|entry| Some(format!("{place}/{}", entry.file_name().to_str()?))).chain([one]);
        for path in old.filter(|path| !orders.iter().any(|order| order.path.eq_ignore_ascii_case(path))) {
            let useless =
                Zip::open(&folder.join(&path)).is_some_and(|mut zip| zip.comment == MARK && all_in(&mut zip, &games));
            if useless {
                fs::remove_file(folder.join(&path))?;
            }
        }
        // Only goes if it is empty.
        let _ = fs::remove_dir(folder.join(place));
    }
    Ok(())
}

/// How it goes, for the page.
#[derive(Clone, Default)]
pub struct Progress {
    pub system: &'static str,
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub made: usize,
    /// The zips that could not be made, with why.
    pub refused: Vec<String>,
    /// Why it stopped before the end.
    pub failed: Option<String>,
}

type Change<'a> = &'a dyn Fn(&mut Progress);

/// Makes all the zips, telling how it goes.
pub fn run(root: &Path, system: &System, orders: &[Order], tell: &dyn Fn(Change)) {
    let folder = system.folder(root);
    let mut sources = Sources { folder: &folder, zips: HashMap::new() };
    // The ones refused, and how many were made by then: they may do once a later zip has what they lose.
    let mut refused: Vec<(&Order, String, usize)> = Vec::new();
    let mut count = 0;
    let stop = |e: io::Error| {
        let full = e.kind() == io::ErrorKind::StorageFull;
        let why = if full { "there is not enough space on the SD card".into() } else { e.to_string() };
        tell(&|progress| progress.failed = Some(why.clone()));
    };
    // Only about these files, so the others can go on.
    let partial = |e: &io::Error| matches!(e.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::InvalidData);
    for order in orders {
        let mut steps = 0;
        let made = gather(&mut sources, order, &mut || {
            steps += 1;
            tell(&|progress| progress.done += 1);
        });
        match made {
            Ok(made) => {
                count += made as usize;
                tell(&|progress| progress.made += made as usize);
            }
            Err(e) if partial(&e) => {
                tell(&|progress| progress.done += 2 * order.files.len() - steps);
                refused.push((order, e.to_string(), count));
            }
            Err(e) => return stop(e),
        }
    }
    let mut whole = true;
    for (order, why, before) in refused {
        let again = if count > before {
            gather(&mut sources, order, &mut || ())
        } else {
            Err(io::ErrorKind::InvalidData.into())
        };
        match again {
            Ok(made) => tell(&|progress| progress.made += made as usize),
            Err(e) if partial(&e) => {
                whole = false;
                tell(&|progress| progress.refused.push(why.clone()));
            }
            Err(e) => return stop(e),
        }
    }
    if whole {
        if let Err(e) = retire(&folder, orders) {
            tell(&|progress| progress.failed = Some(e.to_string()));
        }
    }
}

/// Deletes what is left of a zip that was being made when the MiSTer was turned off.
pub fn clean(root: &Path) {
    for system in library::SYSTEMS {
        let folder = system.folder(root);
        for place in PLACES.iter().map(|place| folder.join(place)).chain([folder.clone()]) {
            let _ = fs::remove_file(place.join(PART));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::process::Command;

    fn game(seed: u32) -> Vec<u8> {
        (0..70_000u32).map(|i| (i.wrapping_mul(seed) >> (i % 23)) as u8 & 0x1F).collect()
    }

    /// A card with PC Engine games: `a` and `b` in a zip that another program made, `c` and `d` loose.
    fn card(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("mistry-arrange-{name}-{}", std::process::id()));
        let folder = root.join("games/TGFX16");
        fs::create_dir_all(folder.join("old")).unwrap();
        for (name, seed) in [("a", 77), ("b", 99), ("c", 55), ("d", 33)] {
            fs::write(folder.join(format!("old/{name}.pce")), game(seed)).unwrap();
        }
        let mut pack = Command::new("zip");
        pack.args(["-qm", "../Pack.zip", "a.pce", "b.pce"]).current_dir(folder.join("old"));
        assert!(pack.status().unwrap().success());
        (root, folder)
    }

    fn line(zip: &str, seed: u32, from: &str, to: &str) -> String {
        format!("{zip}\t{:08X}\t{from}\t{to}\n", Packed::plain(game(seed)).crc)
    }

    fn arrange(root: &Path, list: &str) -> Progress {
        let system = library::system("TGFX16").unwrap();
        let orders = orders(list, system).unwrap();
        let progress = RefCell::new(Progress::default());
        run(root, system, &orders, &|change| change(&mut progress.borrow_mut()));
        let progress = progress.into_inner();
        assert!(progress.failed.is_some() || progress.done == 2 * list.lines().count());
        progress
    }

    fn names(zip: &Path) -> Vec<String> {
        Zip::open(zip).unwrap().members.into_iter().map(|m| m.name).collect()
    }

    fn files(folder: &Path) -> Vec<String> {
        let mut all: Vec<_> =
            fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    #[test]
    fn makes_zips_that_others_can_read() {
        let (root, folder) = card("zip");
        let list = [
            line("Originals.zip", 99, "Pack.zip/b.pce", "Game (Japan).pce"),
            line("Originals.zip", 99, "Pack.zip/b.pce", "Versions/Game/Game (Japan).pce"),
            line("Originals.zip", 55, "old/c.pce", "Versions/Game/Pokémon ロ.pce"),
        ]
        .concat();
        assert_eq!(arrange(&root, &list).made, 1);
        assert_eq!(arrange(&root, &list).made, 0, "it is there");
        let zip = folder.join("Originals.zip");
        assert!(Command::new("unzip").args(["-tqq"]).arg(&zip).status().unwrap().success());
        let read = Command::new("unzip").arg("-p").arg(&zip).output().unwrap().stdout;
        assert!(read == [game(99), game(99), game(55)].concat());
        assert_eq!(names(&zip)[1..], ["Versions/Game/Game (Japan).pce", "Versions/Game/Pokémon ロ.pce"]);
        assert_eq!(files(&folder), ["Originals.zip", "Pack.zip", "old"]);
        assert_eq!(files(&folder.join("old")), ["c.pce", "d.pce"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn nothing_is_left_of_one_that_goes_wrong() {
        let (root, folder) = card("wrong");
        let mut broken = fs::read(folder.join("Pack.zip")).unwrap();
        broken[5000] ^= 0x10;
        fs::write(folder.join("Broken.zip"), broken).unwrap();
        for from in ["old/d.pce", "Pack.zip/b.pce", "Broken.zip/a.pce"] {
            let progress = arrange(&root, &line("Modern/x.zip", 77, from, "x.pce"));
            assert_eq!((progress.made, progress.refused.len(), progress.failed), (0, 1, None), "{from}");
        }
        assert!(arrange(&root, &line("Modern.zip", 77, "old/none.pce", "x.pce")).failed.is_some());
        assert_eq!(files(&folder), ["Broken.zip", "Modern", "Pack.zip", "old"]);
        assert!(files(&folder.join("Modern")).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn replaces_and_deletes_only_its_own_zips_and_loses_no_game() {
        let (root, folder) = card("own");
        let [a, b, c] = [(77, "Pack.zip/a.pce", "A.pce"), (99, "Pack.zip/b.pce", "B.pce"), (55, "old/c.pce", "C.pce")];
        let each = [line("Originals/A.zip", a.0, a.1, a.2), line("Originals/B.zip", b.0, b.1, b.2)].concat();
        let one = |games: &[(u32, &str, &str)]| {
            games.iter().map(|g| line("Originals.zip", g.0, g.1, g.2)).collect::<String>()
        };
        assert_eq!(arrange(&root, &each).made, 2);
        // Somebody else's zip in the same folder, with a game that is in the new one too.
        fs::copy(folder.join("Pack.zip"), folder.join("Originals/Mine.zip")).unwrap();

        // One of them is not in the new zip, so it stays.
        arrange(&root, &one(&[a]));
        assert_eq!(files(&folder.join("Originals")), ["B.zip", "Mine.zip"]);
        // More games, some of them from the zip that is being replaced.
        let more = [(77, "Originals.zip/A.pce", "A.pce"), (99, "Originals/B.zip/B.pce", "B.pce"), c];
        assert_eq!(arrange(&root, &one(&more)).made, 1);
        assert_eq!(names(&folder.join("Originals.zip")), ["A.pce", "B.pce", "C.pce"]);
        assert_eq!(files(&folder.join("Originals")), ["Mine.zip"]);
        // Never one with fewer.
        assert_eq!(arrange(&root, &one(&[a, b])).refused.len(), 1);
        assert_eq!(names(&folder.join("Originals.zip")).len(), 3);

        // Back to one for each game, which needs all of them before the other goes.
        assert_eq!(arrange(&root, &each).made, 2);
        assert!(folder.join("Originals.zip").exists());
        assert_eq!(arrange(&root, &(each + &line("Originals/C.zip", c.0, c.1, c.2))).made, 1);
        assert_eq!(files(&folder), ["Originals", "Pack.zip", "old"]);
        fs::copy(folder.join("Pack.zip"), folder.join("Modern.zip")).unwrap();
        assert_eq!(arrange(&root, &line("Modern.zip", a.0, a.1, a.2)).refused.len(), 1, "not its own");
        fs::write(folder.join(PART), b"x").unwrap();
        clean(&root);
        assert_eq!(files(&folder), ["Modern.zip", "Originals", "Pack.zip", "old"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_game_may_go_from_one_zip_to_the_other() {
        let (root, folder) = card("moved");
        let [a, b, c] = [(77, "Pack.zip/a.pce", "A.pce"), (99, "Pack.zip/b.pce", "B.pce"), (55, "old/c.pce", "C.pce")];
        let put = |zip: &str, g: (u32, &str, &str)| line(zip, g.0, g.1, g.2);
        assert_eq!(arrange(&root, &[a, b].map(|g| put("Originals.zip", g)).concat()).made, 1);
        // It is taken from the zip that is replaced, which has to wait for the other.
        let moved = put("Modern.zip", (99, "Originals.zip/B.pce", "B.pce"));
        let progress = arrange(&root, &[put("Originals.zip", a), put("Originals.zip", c), moved.clone()].concat());
        assert_eq!((progress.made, progress.refused), (2, vec![]));
        assert_eq!(names(&folder.join("Originals.zip")), ["A.pce", "C.pce"]);
        assert_eq!(names(&folder.join("Modern.zip")), ["B.pce"]);
        // Not if it is nowhere else.
        assert_eq!(arrange(&root, &(put("Originals.zip", a) + &put("Modern.zip", b))).refused.len(), 1);
        assert_eq!(names(&folder.join("Originals.zip")).len(), 2);
        // The mods, before the zip they come from.
        let hack = line("Mods.zip", 55, "Originals.zip/C.pce", "Game/C hack.pce");
        let progress = arrange(&root, &[hack, put("Originals.zip", a), moved.clone()].concat());
        assert_eq!((progress.made, progress.refused), (2, vec![]));
        assert_eq!(names(&folder.join("Mods.zip")), ["Game/C hack.pce"]);
        assert_eq!(names(&folder.join("Originals.zip")), ["A.pce"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn puts_the_bytes_of_mega_drive_games_in_place() {
        let root = std::env::temp_dir().join(format!("mistry-arrange-swapped-{}", std::process::id()));
        let folder = root.join("games/MegaDrive");
        fs::create_dir_all(&folder).unwrap();
        let game = game(77)[..2 * 16384].to_vec();
        let mut swapped = vec![0; HEAD];
        swapped[8..10].copy_from_slice(&[0xAA, 0xBB]);
        for block in game.chunks(16384) {
            swapped.extend(block.iter().skip(1).step_by(2).chain(block.iter().step_by(2)));
        }
        fs::write(folder.join("a.smd"), &swapped).unwrap();
        let system = library::system("MegaDrive").unwrap();
        let make = |crc: u32, from: &str, to: &str| {
            let progress = RefCell::new(Progress::default());
            let orders = orders(&format!("Originals.zip\t{crc:08X}\t{from}\t{to}"), system).unwrap();
            run(&root, system, &orders, &|change| change(&mut progress.borrow_mut()));
            let Progress { made, refused, failed, .. } = progress.into_inner();
            assert_eq!(failed, None);
            (made, refused.len())
        };
        let good = Packed::plain(game.clone()).crc;
        // As it was made before, and then from there.
        assert_eq!(make(Packed::plain(swapped.clone()).crc, "a.smd", "A.smd"), (1, 0));
        assert_eq!(make(good ^ 1, "a.smd", "A.md"), (0, 1));
        assert_eq!(make(good, "Originals.zip/A.smd", "A.md"), (1, 0));
        assert_eq!(make(good, "a.smd", "A.md"), (0, 0));
        let read = Command::new("unzip").arg("-p").arg(folder.join("Originals.zip")).output().unwrap().stdout;
        assert!(read == game && fs::read(folder.join("a.smd")).unwrap() == swapped);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn gives_nes_games_the_right_header() {
        let root = std::env::temp_dir().join(format!("mistry-arrange-header-{}", std::process::id()));
        let folder = root.join("games/NES");
        fs::create_dir_all(&folder).unwrap();
        let game = nes::tests::game(77);
        let (bad, good) = ([2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], [2, 1, 0x12, 8, 0, 0, 0x70, 0, 0, 0, 0, 1]);
        let file = [nes::with_header(&bad, &game), vec![b'x'; 128]].concat();
        fs::write(folder.join("a.nes"), &file).unwrap();
        fs::write(folder.join("b.nes"), nes::with_header(&bad, &nes::tests::game(55))).unwrap();
        let system = library::system("NES").unwrap();
        let make = |lines: &[String]| {
            let progress = RefCell::new(Progress::default());
            run(&root, system, &orders(&lines.concat(), system).unwrap(), &|change| change(&mut progress.borrow_mut()));
            let Progress { made, refused, failed, .. } = progress.into_inner();
            assert_eq!(failed, None);
            (made, refused.len())
        };
        let right = nes::with_header(&good, &game);
        let crc = |data: &[u8]| format!("{:08X}", Packed::plain(data.to_vec()).crc);
        let line = |crc: &str, from: &str, to: &str| format!("Originals.zip\t{crc}\t{from}\t{to}\n");
        let told = |crc: &str, from: &str| line(crc, from, "A.nes").replace("A.nes", "A.nes\t020112080000700000000001");
        assert_eq!(make(&[line(&crc(&file), "a.nes", "a.nes")]), (1, 0), "as it is");
        assert_eq!(make(&[line(&crc(&right), "a.nes", "A.nes")]), (0, 1), "not without its header");
        assert_eq!(make(&[told(&crc(&file[1..]), "a.nes")]), (0, 1));
        let other = fs::read(folder.join("b.nes")).unwrap();
        assert_eq!(make(&[line(&crc(&other), "b.nes", "B.nes")]), (0, 1), "it would lose one");
        // The one that was there as it was is the same game.
        assert_eq!(make(&[told(&crc(&right), "Originals.zip/a.nes")]), (1, 0));
        assert_eq!(make(&[told(&crc(&right), "a.nes")]), (0, 0));
        let read = Command::new("unzip").arg("-p").arg(folder.join("Originals.zip")).output().unwrap().stdout;
        assert!(read == right && fs::read(folder.join("a.nes")).unwrap() == file);
        assert!(orders("Originals.zip\t1\ta.nes\ta.nes\t0201", system).is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn takes_only_what_can_be_made() {
        let system = library::system("TGFX16").unwrap();
        let read = |zip: &str, from: &str, to: &str| orders(&format!("{zip}\t00FF\t{from}\t{to}"), system);
        let order = read("Originals.zip", "Pack.zip/a.pce", "Versions/A/A.pce").unwrap().remove(0);
        assert_eq!((order.path.as_str(), order.files[0].crc), ("Originals.zip", 255));
        assert!(read("Modern/A.zip", "a.pce", "A.pce").is_some());
        assert!(read("Mods.zip", "a.pce", "Game/A hack.pce").is_some());
        assert!(read("Mods/Game.zip", "a.pce", "A hack.pce").is_some());
        for (zip, from, to) in [
            ("Other.zip", "a.pce", "a.pce"),
            ("Pack/Originals.zip", "a.pce", "a.pce"),
            ("Originals/a/b.zip", "a.pce", "a.pce"),
            ("Originals/../../a.zip", "a.pce", "a.pce"),
            ("Originals/.a.zip", "a.pce", "a.pce"),
            ("Originals.zip", "../NES/a.pce", "a.pce"),
            ("Originals.zip", "/a.pce", "a.pce"),
            ("Originals.zip", "a.cue", "a.cue"),
            ("Originals.zip", "a.pce", "a.exe"),
            ("Originals.zip", "a.pce", "Other/A/a.pce"),
            ("Originals.zip", "a.pce", "Versions/../a.pce"),
            ("Mods.zip", "a.pce", "a.pce"),
            ("Mods.zip", "a.pce", "Versions/A/a.pce"),
            ("Originals/A.zip", "a.pce", "Versions/A/a.pce"),
        ] {
            assert!(read(zip, from, to).is_none(), "{zip} {from} {to}");
        }
        for list in ["", "Originals.zip\tx\ta.pce\ta.pce", "Originals.zip\t1\ta.pce"] {
            assert!(orders(list, system).is_none());
        }
        let twice = "Originals.zip\t1\ta.pce\tA.pce\nOriginals.zip\t2\tb.pce\ta.pce";
        assert!(orders(twice, system).is_none());
        assert!(orders("Originals.zip\t1\ta.cue\ta.cue", library::system("PSX").unwrap()).is_none());
    }
}
