//! The favourites, for the classic menu too: `_Favourites/_<System>/<Game>.mgl` on the card.
//!
//! The list of Mistry says what there is. `mistry/shortcuts` keeps what was written, and only that is changed or
//! deleted: a file that somebody put there, or edited, stays as it is. They work with Mistry off as well.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::{fs, io};

use crate::library::{self, Game, List, System};
use crate::zip::Crc;

/// The classic menu shows the folders that start with "_", at any depth, without it.
const FOLDER: &str = "_Favourites";
/// Where the main program looks for the arcade cores, next to the folder of the game that it starts.
const CORES: &str = "cores";

/// The lists of games and the shortcuts are changed by one at a time.
static CHANGING: Mutex<()> = Mutex::new(());

pub fn alone() -> MutexGuard<'static, ()> {
    CHANGING.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Follows the games that were put in a zip or got another name, and then writes the shortcuts.
pub fn refresh(root: &Path) -> io::Result<()> {
    let mut known = HashMap::new();
    for list in [List::Recent, List::Favourites] {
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

/// What `mistry/shortcuts` says: the path of each file inside the folder, and the sum it had.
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

/// Path inside the folder and content of the shortcut of each favourite.
fn wanted(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut taken = HashSet::new();
    let mut files = Vec::new();
    for game in List::Favourites.read_present(root) {
        let Some((extension, content)) = shortcut(root, &game) else { continue };
        let system: &System = game.system;
        // Two games may be written the same without region and revision.
        let names = [game.name(), game.full_name(), game.title.clone()].map(|name| safe(&name));
        let paths = names.iter().filter(|name| !name.is_empty());
        let mut paths = paths.map(|name| format!("_{}/{name}.{extension}", safe(system.name)));
        if let Some(path) = paths.find(|path| taken.insert(path.to_lowercase())) {
            files.push((path, content));
        }
    }
    files
}

fn shortcut(root: &Path, game: &Game) -> Option<(&'static str, Vec<u8>)> {
    if !game.system.is_arcade() {
        return Some(("mgl", game.mgl(root).into_bytes()));
    }
    // An arcade game is a launch file already, and no other can start it. It needs the cores next to its folder.
    linked(root).ok()?;
    Some(("mra", fs::read(game.system.folder(root).join(&game.path)).ok()?))
}

fn link(root: &Path) -> PathBuf {
    root.join(FOLDER).join(CORES)
}

fn linked(root: &Path) -> io::Result<()> {
    if link(root).exists() {
        return Ok(());
    }
    fs::create_dir_all(root.join(FOLDER))?;
    std::os::unix::fs::symlink("../_Arcade/cores", link(root))
}

/// Makes the folder say what the list of favourites says.
pub fn write(root: &Path) -> io::Result<()> {
    let _alone = alone();
    let folder = root.join(FOLDER);
    let (before, wanted) = (written(root), wanted(root));
    let sum = |path: &str| fs::read(folder.join(path)).ok().map(|data| crc(&data));
    let own = |path: &str| before.get(path).is_some_and(|crc| sum(path) == Some(*crc));

    for path in before.keys().filter(|path| own(path) && !wanted.iter().any(|(one, _)| one == *path)) {
        fs::remove_file(folder.join(path))?;
        // Only if nothing is left in it.
        let _ = fs::remove_dir(folder.join(path).parent().unwrap_or(&folder));
    }
    let free = |path: &str| fs::symlink_metadata(folder.join(path)).is_err();
    let mine: Vec<_> = wanted.iter().filter(|(path, _)| own(path) || free(path)).collect();
    // First the list: after a power cut a file that is not in it would be taken for somebody else's.
    remember(root, &mine.iter().map(|(path, data)| (path.clone(), crc(data))).collect())?;
    for (path, data) in mine {
        if sum(path) != Some(crc(data)) {
            fs::create_dir_all(folder.join(path).parent().unwrap_or(&folder))?;
            fs::write(folder.join(path), data)?;
        }
    }
    if !wanted.iter().any(|(path, _)| path.ends_with(".mra")) {
        if fs::read_link(link(root)).is_ok_and(|to| to == Path::new("../_Arcade/cores")) {
            fs::remove_file(link(root))?;
        }
        let _ = fs::remove_dir(&folder);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{system, toggle_favourite};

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
        let games = library::scan(root, system(id).unwrap());
        let game = games.iter().find(|game| game.title == title).unwrap().clone();
        toggle_favourite(root, &[game]).unwrap();
        write(root).unwrap();
    }

    fn files(root: &Path) -> Vec<String> {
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
        add(&root.join(FOLDER), &root.join(FOLDER), &mut all);
        all.sort();
        all
    }

    #[test]
    fn the_folder_follows_the_list() {
        let root = card("follow");
        write(&root).unwrap();
        assert!(!root.join(FOLDER).exists() && !root.join("mistry/shortcuts").exists());
        mark(&root, "SNES", "Mario & Yoshi (Europe)");
        mark(&root, "SNES", "Zelda (USA)");
        mark(&root, "SNES", "Zelda (Japan)");
        assert_eq!(files(&root), ["_SNES/Mario & Yoshi.mgl", "_SNES/Zelda (USA).mgl", "_SNES/Zelda.mgl"]);
        let text = fs::read_to_string(root.join(FOLDER).join("_SNES/Mario & Yoshi.mgl")).unwrap();
        assert!(text.contains("path=\"Mario &amp; Yoshi (Europe).sfc\""));
        for title in ["Mario & Yoshi (Europe)", "Zelda (USA)", "Zelda (Japan)"] {
            mark(&root, "SNES", title);
        }
        assert!(!root.join(FOLDER).exists() && !root.join("mistry/shortcuts").exists());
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
        assert!(!root.join(FOLDER).exists() && root.join("_Arcade/cores").is_dir());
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
    fn names_that_the_card_takes() {
        assert_eq!(safe("Metal Slug: Super Vehicle-001"), "Metal Slug - Super Vehicle-001");
        assert_eq!(safe("Who? <What>/Where."), "Who What-Where");
    }
}
