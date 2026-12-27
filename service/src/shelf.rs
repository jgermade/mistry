//! The games of a system, each with its versions: a full set has several of most of them,
//! and the same file may be in more than one place.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::library::{self, plain, Game, System};
use crate::patch;
use crate::zip::Sums;

#[derive(Clone, Debug, PartialEq)]
pub struct Title {
    /// The ones that differ, the best to play first.
    pub versions: Vec<Game>,
    /// Other files with the same as one of them.
    copies: Vec<Game>,
    /// The files of the patches there are for them, with the place of their version.
    patches: Vec<(usize, u32, String)>,
}

/// One of the ways to play a game.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub game: Game,
    /// The CRC32 of the game and the file of a patch for it.
    pub patch: Option<(u32, String)>,
}

impl Choice {
    /// It is also what its saves are called, so that they are not mixed with the ones of the game as it was.
    pub fn title(&self) -> String {
        match &self.patch {
            Some((_, file)) => format!("{}{PLUS}{}", self.game.title, patch::name(file)),
            None => self.game.title.clone(),
        }
    }

    /// What the main program has to load, made in `folder`, which is in memory. A patched game is made there too.
    pub fn launcher(&self, root: &Path, folder: &Path) -> io::Result<PathBuf> {
        let mgl = folder.join("mistry.mgl");
        let Some((crc, file)) = &self.patch else { return self.game.launcher(root, &mgl) };
        let patch = fs::read(patch::place(root, self.game.system, *crc, file))?;
        let before = self.game.read(root)?;
        let mut after = patch::apply(&before, &patch).map_err(io::Error::other)?;
        patch::fix_sum(self.game.system, &before, &mut after);
        drop(before);
        // The one before is not needed any more, and memory is.
        let folder = folder.join("mistry-patched");
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder)?;
        let extension = self.game.path.rsplit('.').next().unwrap_or_default();
        let made = folder.join(format!("{}.{extension}", self.title()));
        fs::write(&made, after)?;
        Game { path: made.to_string_lossy().into(), ..self.game.clone() }.launcher(root, &mgl)
    }
}

/// Between the title of a game and the name of a patch.
const PLUS: &str = " + ";

/// Whether something called `title` is this game with a patch.
pub fn is_patched(title: &str, game: &Game) -> bool {
    title.strip_prefix(&*game.title).is_some_and(|rest| rest.starts_with(PLUS))
}

impl Title {
    /// The versions, each one followed by itself with each of its patches.
    pub fn choices(&self) -> Vec<Choice> {
        let with = |i: usize| self.patches.iter().filter(move |(of, ..)| *of == i);
        let each = |(i, game): (usize, &Game)| {
            let patches = with(i).map(|(_, crc, file)| Some((*crc, file.clone())));
            [None].into_iter().chain(patches).map(|patch| Choice { game: game.clone(), patch }).collect::<Vec<_>>()
        };
        self.versions.iter().enumerate().flat_map(each).collect()
    }

    pub fn main(&self) -> &Game {
        &self.versions[0]
    }

    pub fn all(&self) -> impl Iterator<Item = &Game> {
        self.versions.iter().chain(&self.copies)
    }

    pub fn has(&self, game: &Game) -> bool {
        self.all().any(|g| g == game)
    }
}

/// Reads the games of a system from the SD card. The ones that nothing knows go last.
pub fn read(root: &Path, system: &'static System) -> Vec<Title> {
    shelve(library::catalogue(root, system), &patch::all(root, system))
}

fn shelve(games: Vec<(Game, Option<Sums>)>, patches: &HashMap<u32, Vec<String>>) -> Vec<Title> {
    let mut together: HashMap<String, Vec<(Game, Option<Sums>)>> = HashMap::new();
    for (name, game) in same_games(&games).into_iter().zip(games) {
        together.entry(name).or_default().push(game);
    }
    let mut titles: Vec<Title> = together.into_values().map(|games| title(games, patches)).collect();
    titles.sort_by_cached_key(|t| {
        let main = t.main();
        (main.is_unknown(), main.name().to_lowercase(), main.title.to_lowercase(), main.path.clone())
    });
    titles
}

fn title(mut games: Vec<(Game, Option<Sums>)>, patches: &HashMap<u32, Vec<String>>) -> Title {
    games.sort_by_cached_key(|(game, _)| Rank::of(game));
    let mut title = Title { versions: Vec::new(), copies: Vec::new(), patches: Vec::new() };
    let mut seen = Vec::new();
    for (game, sums) in games {
        let content = sums.map(|s| s.content());
        if content.is_some_and(|c| seen.contains(&c)) {
            title.copies.push(game);
        } else {
            let own = content.and_then(|crc| Some((crc, patches.get(&crc)?))).filter(|_| game.system.zips(&game.path));
            let place = title.versions.len();
            title
                .patches
                .extend(own.iter().flat_map(|(crc, files)| files.iter().map(|file| (place, *crc, file.clone()))));
            seen.extend(content);
            title.versions.push(game);
        }
    }
    title
}

/// The group of each game: by its title, and with the ones whose copy has another title, as the
/// files a zip was made of may have.
pub fn same_games(games: &[(Game, Option<Sums>)]) -> Vec<String> {
    // In the zips made here, the folder of the versions says which game they are of.
    let folder = |path: &str| {
        let versions = || MADE.iter().find_map(|zip| path.strip_prefix(zip))?.strip_prefix("Versions/");
        // The ones of the mods have no other folders.
        let inside = path.strip_prefix("Mods.zip/").or_else(versions)?;
        Some(library::group(inside.split_once('/')?.0))
    };
    let own = |game: &Game| folder(&game.path).unwrap_or_else(|| library::group(&game.title));
    let groups: Vec<String> = games.iter().map(|(game, _)| own(game)).collect();
    // Each name leads to another one of the same games, until one that leads to none.
    let mut leads: HashMap<&str, &str> = HashMap::new();
    fn last<'a>(leads: &HashMap<&'a str, &'a str>, mut name: &'a str) -> &'a str {
        while let Some(next) = leads.get(name) {
            name = next;
        }
        name
    }
    let mut seen: HashMap<u32, &str> = HashMap::new();
    for ((_, sums), group) in games.iter().zip(&groups) {
        let Some(sums) = sums else { continue };
        let other = seen.entry(sums.content()).or_insert(group);
        let (one, other) = (last(&leads, group), last(&leads, other));
        if one != other {
            leads.insert(one, other);
        }
    }
    groups.iter().map(|group| last(&leads, group).to_string()).collect()
}

/// Which of them is the main version of its group, as the TV shows it.
pub fn mains(games: &[(Game, Option<Sums>)], groups: &[String]) -> Vec<bool> {
    let mut best: HashMap<&str, (Rank, usize)> = HashMap::new();
    for (i, ((game, _), group)) in games.iter().zip(groups).enumerate() {
        let rank = Rank::of(game);
        if best.get(group.as_str()).is_none_or(|(other, _)| rank < *other) {
            best.insert(group, (rank, i));
        }
    }
    let mut mains = vec![false; games.len()];
    best.values().for_each(|(_, i)| mains[*i] = true);
    mains
}

/// The lower, the better to play. As the web manager does when it puts a system in order.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    unknown: bool,
    /// The game itself goes before any mod of it.
    changed: bool,
    /// The web manager puts the main version of each game at the top of its zips.
    chosen: bool,
    /// A bad dump, or changed by somebody.
    altered: bool,
    unfinished: bool,
    region: usize,
    other_tags: usize,
    revision: std::cmp::Reverse<u32>,
    /// Of two copies, the one with a full name, and not at the bottom of folders.
    unnamed: bool,
    depth: usize,
    path: String,
}

const MADE: [&str; 2] = ["Originals.zip/", "Modern.zip/"];
const UNFINISHED: &[&str] = &["beta", "proto", "prototype", "demo", "sample", "program", "pirate", "kiosk"];
const ALTERED: &[&str] = &["hack", "patched", "translation", "translated", "cheat", "trainer"];

impl Rank {
    fn of(game: &Game) -> Rank {
        let title = &game.title;
        let mut rank = Rank {
            unknown: game.is_unknown(),
            changed: game.is_mod(),
            chosen: !MADE.iter().any(|zip| game.path.strip_prefix(zip).is_some_and(|name| !name.contains('/'))),
            altered: title.split('[').skip(1).any(|tag| {
                // [b1] bad, [h] hack, [t] trainer, [p] pirate, [o] overdump, [f] fixed, [a] another dump.
                let mut chars = tag.chars();
                chars.next().is_some_and(|c| "bhtpofa".contains(c))
                    && chars.next().is_some_and(|c| c == ']' || c.is_ascii_digit())
            }),
            unfinished: false,
            region: REGIONS.len(),
            other_tags: 0,
            revision: std::cmp::Reverse(0),
            unnamed: !title.contains('('),
            depth: game.path.matches('/').count(),
            path: game.path.clone(),
        };
        for tag in title.split('(').skip(1).filter_map(|part| part.split(')').next()) {
            let words = plain(tag);
            let any = |list: &[&str]| words.split_whitespace().any(|w| list.contains(&w));
            if let Some(region) = region(tag) {
                rank.region = rank.region.min(region);
            } else if let Some(revision) = revision(tag) {
                rank.revision.0 = revision;
            } else if any(UNFINISHED) {
                rank.unfinished = true;
            } else if any(ALTERED) {
                rank.altered = true;
            } else if !languages(tag) {
                rank.other_tags += 1;
            }
        }
        rank
    }
}

/// In the order they are preferred, each with its old short name.
const REGIONS: [&[&str]; 3] = [
    &["World", "Europe", "UK", "Spain", "France", "Germany", "Italy", "Australia", "E", "W", "UE", "JUE", "JE"],
    &["USA", "U", "JU", "Brazil", "Canada", "4"],
    &["Japan", "J", "Asia", "Korea", "China", "Taiwan", "Hong Kong", "1"],
];

fn region(tag: &str) -> Option<usize> {
    tag.split(',').filter_map(|name| REGIONS.iter().position(|names| names.contains(&name.trim()))).min()
}

/// "Rev A", "Rev 2", "v1.1" and "V1.1".
fn revision(tag: &str) -> Option<u32> {
    let rest = tag.strip_prefix("Rev").or_else(|| tag.strip_prefix(['v', 'V']))?.trim_start();
    let first = rest.chars().next()?;
    if first.is_ascii_uppercase() && rest.len() == 1 {
        return Some((first as u32 - 'A' as u32 + 1) * 100);
    }
    let (whole, part) = rest.split_once('.').unwrap_or((rest, "0"));
    let part = part.chars().take_while(char::is_ascii_digit).collect::<String>();
    Some(whole.parse::<u32>().ok()?.checked_mul(100)? + part.parse::<u32>().unwrap_or(0).min(99))
}

/// "En,Fr,De"
fn languages(tag: &str) -> bool {
    tag.split([',', '+']).all(|l| {
        let l = l.trim().as_bytes();
        l.len() >= 2 && l[0].is_ascii_uppercase() && l[1].is_ascii_lowercase() && (l.len() == 2 || l[2] == b'-')
    })
}

/// Games with a version whose title has every word of `query`; the ones that start with it go first.
pub fn search<'a>(titles: impl Iterator<Item = &'a Title>, query: &str) -> Vec<Game> {
    let query = plain(query);
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let rank = |game: &Game| {
        let title = plain(&game.title);
        if !words.iter().all(|w| title.contains(w)) {
            None
        } else if title.starts_with(words[0]) {
            Some(0)
        } else if title.split(' ').any(|t| t.starts_with(words[0])) {
            Some(1)
        } else {
            Some(2)
        }
    };
    let mut found: Vec<(u8, String, &Game)> =
        titles.filter_map(|t| Some((t.all().filter_map(rank).min()?, plain(&t.main().title), t.main()))).collect();
    found.sort_by(|a, b| match a.0.cmp(&b.0) {
        Ordering::Equal => a.1.cmp(&b.1),
        other => other,
    });
    found.into_iter().map(|f| f.2.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shelve(games: Vec<(Game, Option<Sums>)>) -> Vec<Title> {
        super::shelve(games, &HashMap::new())
    }

    fn game(path: &str, crc: u32) -> (Game, Option<Sums>) {
        let title = path.rsplit('/').next().unwrap().rsplit_once('.').unwrap().0.to_string();
        let game = Game { system: library::system("SNES").unwrap(), title, path: path.into() };
        (game, (crc > 0).then_some(Sums { crc, ..Sums::default() }))
    }

    fn paths(games: &[Game]) -> Vec<&str> {
        games.iter().map(|g| g.path.as_str()).collect()
    }

    #[test]
    fn versions_go_from_best_to_worst_and_copies_apart() {
        let titles = shelve(vec![
            game("Zelda (Japan).sfc", 1),
            game("Zelda (USA).sfc", 2),
            game("Zelda (Europe).sfc", 3),
            game("Zelda (Europe) (Rev 1).sfc", 4),
            game("Zelda (USA) (Beta).sfc", 5),
            game("Zelda (E) [b1].sfc", 6),
            game("Zelda (Europe) (Hack).sfc", 7),
            game("Zelda (Europe) (En,Fr) (Virtual Console).sfc", 8),
            game("old/zelda3.sfc", 4),
            game("Contra.sfc", 0),
            game("Contra (USA).sfc", 0),
        ]);
        assert_eq!(titles.len(), 2);
        assert_eq!(paths(&titles[0].versions), ["Contra (USA).sfc", "Contra.sfc"], "nothing says that they are equal");
        assert_eq!(
            paths(&titles[1].versions),
            [
                "Zelda (Europe) (Rev 1).sfc",
                "Zelda (Europe).sfc",
                "Zelda (Europe) (En,Fr) (Virtual Console).sfc",
                "Zelda (USA).sfc",
                "Zelda (Japan).sfc",
                "Zelda (USA) (Beta).sfc",
                "Zelda (E) [b1].sfc",
                "Zelda (Europe) (Hack).sfc",
            ]
        );
        assert_eq!(paths(&titles[1].copies), ["old/zelda3.sfc"]);
        let games = [game("Zelda (USA).sfc", 2), game("Contra.sfc", 0), game("Zelda (Europe).sfc", 3)];
        assert_eq!(mains(&games, &same_games(&games)), [false, true, true]);
        assert!(titles[1].has(&game("old/zelda3.sfc", 4).0) && !titles[0].has(&game("old/zelda3.sfc", 4).0));
    }

    #[test]
    fn the_folder_of_the_versions_says_the_game() {
        let titles = shelve(vec![
            game("Originals.zip/NHL '94 [GDL 1].sfc", 1),
            game("Originals.zip/Versions/NHL '94/NHL '94 [GDL 1].sfc", 1),
            game("Originals.zip/Versions/NHL '94/other name.sfc", 2),
            game("pack.zip/Versions/NHL '94/another.sfc", 3),
            game("pack.zip/GDL 2.sfc", 2),
        ]);
        assert_eq!(titles.len(), 2);
        assert_eq!(
            (titles[1].versions.len(), titles[1].copies.len(), titles[1].main().short_title()),
            (2, 2, "NHL '94")
        );
    }

    #[test]
    fn a_game_goes_before_its_mods() {
        let titles = shelve(vec![
            game("Mods.zip/Sonic The Hedgehog/A New Hero.bin", 1),
            game("Mods.zip/Sonic The Hedgehog/Sonic The Hedgehog (Europe) [h1].bin", 2),
            game("Originals.zip/Versions/Sonic The Hedgehog/Sonic The Hedgehog (Japan) (Beta).bin", 3),
            game("Mods.zip/Tetris/Tetris [Mini].bin", 4),
        ]);
        let all: Vec<_> = titles.iter().map(|t| (t.main().path.as_str(), t.versions.len())).collect();
        let sonic = "Originals.zip/Versions/Sonic The Hedgehog/Sonic The Hedgehog (Japan) (Beta).bin";
        assert_eq!(all, [(sonic, 3), ("Mods.zip/Tetris/Tetris [Mini].bin", 1)]);
    }

    #[test]
    fn the_main_version_of_a_zip_in_order_goes_first() {
        let titles = shelve(vec![
            game("Pack.zip/Aero.sfc", 1),
            game("Originals.zip/Versions/Aero/Aero (Europe).sfc", 2),
            game("Originals.zip/Versions/Aero/Aero (USA).sfc", 1),
            game("Originals.zip/Aero (USA).sfc", 1),
        ]);
        assert_eq!(titles.len(), 1);
        let versions = ["Originals.zip/Aero (USA).sfc", "Originals.zip/Versions/Aero/Aero (Europe).sfc"];
        assert_eq!(paths(&titles[0].versions), versions);
        assert_eq!(titles[0].copies.len(), 2);
    }

    #[test]
    fn games_that_nothing_knows_go_last() {
        let titles = shelve(vec![
            game("Others.zip/Aero demo.sfc", 1),
            game("Others.zip/Zelda (World).sfc", 2),
            game("Back_to_the_future.sfc", 3),
            game("Zelda (Japan).sfc", 4),
            game("Back Track.sfc", 5),
        ]);
        let mains: Vec<_> = titles.iter().map(|title| title.main().path.as_str()).collect();
        assert_eq!(
            mains,
            ["Back_to_the_future.sfc", "Back Track.sfc", "Zelda (Japan).sfc", "Others.zip/Aero demo.sfc"]
        );
    }

    #[test]
    fn copies_with_another_title() {
        let titles = ["Bonk (USA)", "Bonk (Europe)", "BONK1", "PC Genjin (Japan)", "PC Genjin 1", "Other"];
        let games: Vec<_> =
            titles.into_iter().zip([1, 2, 1, 3, 2, 0]).map(|(t, c)| game(&format!("{t}.sfc"), c)).collect();
        assert_eq!(same_games(&games), ["bonk", "bonk", "bonk", "pc genjin", "bonk", "other"]);
    }

    #[test]
    fn search_ignores_case_accents_and_order() {
        let all = ["Super Mario Kart", "Mario Paint", "Pokémon Stadium", "Dr. Mario", "Kirby's Fun Pak"];
        let mut all = shelve(all.map(|t| game(&format!("{t}.sfc"), 0)).into());
        all.extend(shelve(vec![game("Mega Man (USA).sfc", 1), game("Rockman (Japan).sfc", 1)]));
        let found = |query: &str| search(all.iter(), query).into_iter().map(|g| g.title).collect::<Vec<_>>();
        assert_eq!(found("MARIO"), ["Mario Paint", "Dr. Mario", "Super Mario Kart"]);
        assert_eq!(found("kart mar"), ["Super Mario Kart"]);
        assert_eq!(found("pokemon"), ["Pokémon Stadium"]);
        assert_eq!(found("kirbys"), ["Kirby's Fun Pak"]);
        assert_eq!(found("rockman"), ["Mega Man (USA)"], "by the name of any version");
        assert!(found(" ").is_empty());
    }
}
