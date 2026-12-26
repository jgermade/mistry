//! The favourites and the lists of the player, for the classic menu too: `_Favourites/_<System>/<Game>.mgl` and
//! `_Lists/_<List>/_<System>/<Game>.mgl` on the card.
//!
//! The lists of Mistry say what there is. `mistry/shortcuts` keeps what was written, and only that is changed or
//! deleted: a file that somebody put there, or edited, stays as it is. They work with Mistry off as well.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::{fs, io};

use crate::library::{self, Game, List, System};
use crate::zip::Crc;

/// The classic menu shows the folders that start with "_", at any depth, without it.
const FAVOURITES: &str = "_Favourites";
/// The other lists are together here: one may be called like a folder of the MiSTer.
const LISTS: &str = "_Lists";
/// Where the main program looks for the arcade cores: in the first folder of the path that starts with "_".
const CORES: &str = "cores";

/// The lists of games and the shortcuts are changed by one at a time.
static CHANGING: Mutex<()> = Mutex::new(());

pub fn alone() -> MutexGuard<'static, ()> {
    CHANGING.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Follows the games that were put in a zip or got another name, and then writes the shortcuts.
pub fn refresh(root: &Path) -> io::Result<()> {
    let mut known = HashMap::new();
    for list in [List::Recent, List::Favourites].into_iter().chain(List::own(root)) {
        // Reading the folders takes long, and nobody waits for it.
        let moved = list.read(root).into_iter().filter_map(|game| Some((follow(root, &mut known, &game)?, game)));
        let moved: Vec<(Game, Game)> = moved.collect();
        if moved.is_empty() {
            continue;
        }
        let _alone = alone();
        let mut games: Vec<Game> = Vec::new();
        for game in list.read(root) {
            let game = moved.iter().find(|(_, was)| *was == game).map_or(game, |(now, _)| now.clone());
            if !games.contains(&game) {
                games.push(game);
            }
        }
        list.write(root, &games)?;
    }
    write(root)
}

/// The same game where it is now, when it is not where it was.
fn follow(root: &Path, known: &mut HashMap<&'static str, Vec<Game>>, game: &Game) -> Option<Game> {
    let there = known.entry(game.system.id).or_insert_with(|| library::scan(root, game.system));
    if there.iter().any(|one| one.path == game.path) {
        return None;
    }
    let group = library::group(&game.title);
    // The very version, or the main one of the game: it is not among the other versions.
    let same = there.iter().find(|one| one.title == game.title);
    let main = || there.iter().find(|one| library::group(&one.title) == group && !one.path.contains("/Versions/"));
    same.or_else(main).cloned()
}

/// A name that the card takes.
fn safe(name: &str) -> String {
    let name = name.replace(": ", " - ").replace(['/', '\\', ':'], "-");
    let name: String = name.chars().filter(|c| !c.is_control() && !"*?\"<>|".contains(*c)).collect();
    name.trim_matches([' ', '.']).to_string()
}

fn crc(data: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.add(data);
    crc.value()
}

/// What `mistry/shortcuts` says: the path of each file on the card, and the sum it had.
fn written(root: &Path) -> HashMap<String, u32> {
    let text = fs::read_to_string(root.join("mistry/shortcuts")).unwrap_or_default();
    let line = |line: &str| {
        let (crc, path) = line.split_once('\t')?;
        Some((path.to_string(), u32::from_str_radix(crc, 16).ok()?))
    };
    text.lines().filter_map(line).collect()
}

fn remember(root: &Path, files: &HashMap<String, u32>) -> io::Result<()> {
    let list = root.join("mistry/shortcuts");
    if *files == written(root) {
        return Ok(());
    }
    if files.is_empty() {
        return fs::remove_file(list);
    }
    let mut lines: Vec<_> = files.iter().map(|(path, crc)| format!("{path}\t{crc:08X}")).collect();
    lines.sort();
    let text: String =
        lines.iter().filter_map(|line| line.split_once('\t')).map(|(p, c)| format!("{c}\t{p}\n")).collect();
    crate::install::replace(&list, text.as_bytes())
}

/// Path on the card and content of the shortcut of each game of the lists.
fn wanted(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut taken = HashSet::new();
    let mut files = Vec::new();
    for list in [List::Favourites].into_iter().chain(List::own(root)) {
        let (top, folder) = match &list {
            List::Own(name) => (LISTS, format!("{LISTS}/_{}", safe(name))),
            _ => (FAVOURITES, FAVOURITES.to_string()),
        };
        for game in list.read_present(root) {
            let Some((extension, content)) = shortcut(root, top, &game) else { continue };
            let system: &System = game.system;
            // Two games may be written the same without region and revision.
            let names = [game.name(), game.full_name(), game.title.clone()].map(|name| safe(&name));
            let paths = names.iter().filter(|name| !name.is_empty());
            let mut paths = paths.map(|name| format!("{folder}/_{}/{name}.{extension}", safe(system.name)));
            if let Some(path) = paths.find(|path| taken.insert(path.to_lowercase())) {
                files.push((path, content));
            }
        }
    }
    files
}

fn shortcut(root: &Path, top: &str, game: &Game) -> Option<(&'static str, Vec<u8>)> {
    if !game.system.is_arcade() {
        return Some(("mgl", game.mgl(root).into_bytes()));
    }
    // An arcade game is a launch file already, and no other can start it. It needs the cores at hand.
    linked(root, top).ok()?;
    Some(("mra", fs::read(game.system.folder(root).join(&game.path)).ok()?))
}

fn link(root: &Path, top: &str) -> PathBuf {
    root.join(top).join(CORES)
}

fn linked(root: &Path, top: &str) -> io::Result<()> {
    if link(root, top).exists() {
        return Ok(());
    }
    fs::create_dir_all(root.join(top))?;
    std::os::unix::fs::symlink("../_Arcade/cores", link(root, top))
}

/// Makes the folders say what the lists say.
pub fn write(root: &Path) -> io::Result<()> {
    let _alone = alone();
    let (before, wanted) = (written(root), wanted(root));
    let sum = |path: &str| fs::read(root.join(path)).ok().map(|data| crc(&data));
    let own = |path: &str| before.get(path).is_some_and(|crc| sum(path) == Some(*crc));

    for path in before.keys().filter(|path| own(path) && !wanted.iter().any(|(one, _)| one == *path)) {
        fs::remove_file(root.join(path))?;
        // The folders that it was in, up to the first one where something is left.
        let mut folders = Path::new(path).ancestors().skip(1).filter(|folder| *folder != Path::new(""));
        while folders.next().is_some_and(|folder| fs::remove_dir(root.join(folder)).is_ok()) {}
    }
    let free = |path: &str| fs::symlink_metadata(root.join(path)).is_err();
    let mine: Vec<_> = wanted.iter().filter(|(path, _)| own(path) || free(path)).collect();
    // First the list: after a power cut a file that is not in it would be taken for somebody else's.
    remember(root, &mine.iter().map(|(path, data)| (path.clone(), crc(data))).collect())?;
    for (path, data) in mine {
        if sum(path) != Some(crc(data)) {
            fs::create_dir_all(root.join(path).parent().unwrap_or(root))?;
            fs::write(root.join(path), data)?;
        }
    }
    for top in [FAVOURITES, LISTS] {
        if wanted.iter().any(|(path, _)| path.starts_with(top) && path.ends_with(".mra")) {
            continue;
        }
        if fs::read_link(link(root, top)).is_ok_and(|to| to == Path::new("../_Arcade/cores")) {
            fs::remove_file(link(root, top))?;
        }
        let _ = fs::remove_dir(root.join(top));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::system;

    fn card(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("mistry-short-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["mistry", "games/SNES", "games/NEOGEO", "_Arcade/cores"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in ["Zelda (USA).sfc", "Zelda (Japan).sfc", "Mario & Yoshi (Europe).sfc"] {
            fs::write(root.join("games/SNES").join(file), file).unwrap();
        }
        fs::write(root.join("_Arcade/1942 (Revision B).mra"), "<misterromdescription/>").unwrap();
        root
    }

    fn mark(root: &Path, id: &str, title: &str) {
        put(root, &List::Favourites, id, title);
    }

    fn put(root: &Path, list: &List, id: &str, title: &str) {
        let games = library::scan(root, system(id).unwrap());
        let game = games.iter().find(|game| game.title == title).unwrap().clone();
        list.toggle(root, &[game]).unwrap();
        write(root).unwrap();
    }

    fn files(root: &Path) -> Vec<String> {
        files_in(&root.join(FAVOURITES))
    }

    fn files_in(top: &Path) -> Vec<String> {
        fn add(folder: &Path, start: &Path, all: &mut Vec<String>) {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    add(&entry.path(), start, all);
                } else {
                    all.push(entry.path().strip_prefix(start).unwrap().to_string_lossy().into());
                }
            }
        }
        let mut all = Vec::new();
        add(top, top, &mut all);
        all.sort();
        all
    }

    #[test]
    fn the_folder_follows_the_list() {
        let root = card("follow");
        write(&root).unwrap();
        assert!(!root.join(FAVOURITES).exists() && !root.join("mistry/shortcuts").exists());
        mark(&root, "SNES", "Mario & Yoshi (Europe)");
        mark(&root, "SNES", "Zelda (USA)");
        mark(&root, "SNES", "Zelda (Japan)");
        assert_eq!(files(&root), ["_SNES/Mario & Yoshi.mgl", "_SNES/Zelda (USA).mgl", "_SNES/Zelda.mgl"]);
        let text = fs::read_to_string(root.join(FAVOURITES).join("_SNES/Mario & Yoshi.mgl")).unwrap();
        assert!(text.contains("path=\"Mario &amp; Yoshi (Europe).sfc\""));
        for title in ["Mario & Yoshi (Europe)", "Zelda (USA)", "Zelda (Japan)"] {
            mark(&root, "SNES", title);
        }
        assert!(!root.join(FAVOURITES).exists() && !root.join("mistry/shortcuts").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_others_put_there_stays() {
        let root = card("others");
        fs::create_dir_all(root.join("_Favourites/_SNES")).unwrap();
        fs::write(root.join("_Favourites/_SNES/Zelda.mgl"), "by hand").unwrap();
        mark(&root, "SNES", "Zelda (USA)");
        mark(&root, "SNES", "Mario & Yoshi (Europe)");
        fs::write(root.join("_Favourites/_SNES/Mario & Yoshi.mgl"), "edited").unwrap();
        write(&root).unwrap();
        mark(&root, "SNES", "Zelda (USA)");
        mark(&root, "SNES", "Mario & Yoshi (Europe)");
        assert_eq!(files(&root), ["_SNES/Mario & Yoshi.mgl", "_SNES/Zelda.mgl"]);
        assert_eq!(fs::read(root.join("_Favourites/_SNES/Zelda.mgl")).unwrap(), b"by hand");
        assert_eq!(fs::read(root.join("_Favourites/_SNES/Mario & Yoshi.mgl")).unwrap(), b"edited");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_arcade_game_has_its_cores_at_hand() {
        let root = card("arcade");
        mark(&root, "_Arcade", "1942 (Revision B)");
        assert_eq!(files(&root), ["_Arcade/1942.mra", "cores"]);
        assert!(root.join("_Favourites/cores").is_dir());
        mark(&root, "_Arcade", "1942 (Revision B)");
        assert!(!root.join(FAVOURITES).exists() && root.join("_Arcade/cores").is_dir());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_game_that_was_moved_is_still_a_favourite() {
        let root = card("moved");
        mark(&root, "SNES", "Zelda (Japan)");
        mark(&root, "SNES", "Mario & Yoshi (Europe)");
        refresh(&root).unwrap();
        assert_eq!(List::Favourites.read(&root)[1].path, "Zelda (Japan).sfc");
        fs::create_dir_all(root.join("games/SNES/Originals/Versions")).unwrap();
        for (from, to) in
            [("Zelda (Japan)", "Originals/Zelda (Japan)"), ("Mario & Yoshi (Europe)", "Originals/Mario and Yoshi")]
        {
            fs::rename(root.join(format!("games/SNES/{from}.sfc")), root.join(format!("games/SNES/{to}.sfc"))).unwrap();
        }
        refresh(&root).unwrap();
        let paths: Vec<_> = List::Favourites.read(&root).into_iter().map(|game| game.path).collect();
        assert_eq!(paths, ["Originals/Mario and Yoshi.sfc", "Originals/Zelda (Japan).sfc"]);
        let text = fs::read_to_string(root.join("_Favourites/_SNES/Zelda.mgl")).unwrap();
        assert!(text.contains("path=\"Originals/Zelda (Japan).sfc\""));
        // A drive that is not there now: the list waits for it.
        fs::remove_dir_all(root.join("games/SNES")).unwrap();
        refresh(&root).unwrap();
        assert!(files(&root).is_empty() && List::Favourites.read(&root).len() == 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn each_list_of_the_player_has_its_folder() {
        let root = card("own");
        // Like a folder of the MiSTer, which is not touched.
        let (two, arcade) = (List::Own("Two players".into()), List::Own("Arcade".into()));
        put(&root, &two, "SNES", "Zelda (USA)");
        put(&root, &two, "SNES", "Mario & Yoshi (Europe)");
        put(&root, &arcade, "_Arcade", "1942 (Revision B)");
        mark(&root, "SNES", "Zelda (USA)");
        assert_eq!(List::own(&root), [arcade.clone(), two.clone()]);
        let there = [
            "_Arcade/_Arcade/1942.mra",
            "_Two players/_SNES/Mario & Yoshi.mgl",
            "_Two players/_SNES/Zelda.mgl",
            "cores",
        ];
        assert_eq!(files_in(&root.join(LISTS)), there);
        assert_eq!(files(&root), ["_SNES/Zelda.mgl"]);
        // What was moved is followed in them too.
        fs::create_dir_all(root.join("games/SNES/Originals")).unwrap();
        fs::rename(root.join("games/SNES/Zelda (USA).sfc"), root.join("games/SNES/Originals/Zelda (USA).sfc")).unwrap();
        refresh(&root).unwrap();
        assert_eq!(two.read(&root)[1].path, "Originals/Zelda (USA).sfc");
        // Without games there is no list.
        put(&root, &arcade, "_Arcade", "1942 (Revision B)");
        assert_eq!(files_in(&root.join(LISTS)), there[1..3]);
        put(&root, &two, "SNES", "Zelda (USA)");
        put(&root, &two, "SNES", "Mario & Yoshi (Europe)");
        assert!(List::own(&root).is_empty() && !root.join("mistry/lists").exists());
        assert!(!root.join(LISTS).exists() && root.join("_Arcade/1942 (Revision B).mra").exists());
        assert_eq!(files(&root), ["_SNES/Zelda.mgl"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn names_that_the_card_takes() {
        assert_eq!(safe("Metal Slug: Super Vehicle-001"), "Metal Slug - Super Vehicle-001");
        assert_eq!(safe("Who? <What>/Where."), "Who What-Where");
    }
}
