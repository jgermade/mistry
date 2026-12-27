//! State and behaviour. Knows nothing about sockets or memory maps: inputs go
//! in, effects come out.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::canvas::{Image, Rect};
use crate::library::{self, Encyclopedia, Game, List, System, SYSTEMS};
use crate::scene::{Compositor, Node};
use crate::shelf::{self, Choice, Title};
use crate::shortcuts;
use crate::states::{self, Slot, SLOTS};
use crate::views::library::{Grid, Library};
use crate::views::lists;
use crate::views::loading::{self, At, Loading};
use crate::views::pause::{self, Osd, Pause, Row, SlotView};
use crate::views::rows::{self, Layout, RowView, Rows, Strip};
use crate::views::search::{self, Search};
use crate::views::{versions, Label};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    Menu,
    /// The previous and next tab, from anywhere.
    Previous,
    Next,
    /// Adds to or takes from the favourites.
    Mark,
    /// The same button for longer: chooses the lists that a game is in.
    Lists,
    /// Opens the versions of a game. Goes back where there is no game.
    Versions,
}

pub enum Input {
    /// The menu button was pressed during a game. `frame` is what was on screen.
    Pause {
        core: String,
        title: String,
        w: i32,
        h: i32,
        /// Where the save states go, see `states::slots`. Empty when the core has none.
        states: String,
        frame: Option<Image>,
    },
    Home {
        w: i32,
        h: i32,
    },
    /// The core of the game that was chosen is running, and waits for it.
    Loading {
        w: i32,
        h: i32,
    },
    /// The game that was chosen cannot be started.
    NotMade,
    /// How much of the game was read, out of 100. None while it did not start.
    Progress(Option<i32>),
    Key(Key),
    Cover(CoverId, Option<Image>),
    Games(&'static System, Vec<Title>),
    Web(Web),
    /// The favourites were changed on the web page.
    Favourites,
    /// The main program closed the screen on its own.
    Closed,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Copy these parts of the canvas and show the framebuffer.
    Screen(Vec<Rect>),
    /// The same, with everything new, for a picture that comes from this many lines below.
    Slide(i32),
    Osd(Osd),
    Close,
    Classic,
    Exit,
    /// Make what the main program has to load, which takes a while with a patch, and load it.
    Load(Choice),
    /// Slots count from 0.
    SaveState(usize),
    LoadState(usize),
    KeepPicture {
        states: String,
        slot: usize,
        frame: Image,
    },
    /// Read the games of a system from the SD card.
    Scan(&'static System),
    /// Turn the web manager on or off, or only tell how it is.
    Web(Option<bool>),
    LoadCover {
        id: CoverId,
        source: Source,
        w: i32,
        h: i32,
    },
}

#[derive(Debug, PartialEq)]
pub enum Source {
    File(PathBuf),
    /// Wherever the cover is of one of these versions of a game.
    Game(Vec<Game>),
}

impl Source {
    pub fn path(self, root: &std::path::Path) -> Option<PathBuf> {
        match self {
            Source::File(path) => Some(path),
            Source::Game(versions) => library::cover(root, &versions),
        }
    }
}

/// The web manager, as the player sees it.
#[derive(Clone, Debug, PartialEq)]
pub enum Web {
    Off,
    On { address: Option<String>, pin: String },
    Failed(String),
}

pub type CoverId = (&'static str, String);

#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Closed,
    Pause,
    Library,
    Loading,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tab {
    Recent,
    Favourites,
    /// One that the player made, by its place in `App::lists`.
    Own(usize),
    System(&'static System),
    Search,
    Web,
    Theme,
}

/// They come last, and in the rows theme they share one row.
const TOOLS: [Tab; 3] = [Tab::Search, Tab::Web, Tab::Theme];

/// How the library looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Theme {
    Grid,
    Rows,
}

impl Tab {
    fn system(self) -> Option<&'static System> {
        if let Tab::System(system) = self {
            Some(system)
        } else {
            None
        }
    }

    /// Tabs go by kind.
    fn kind(self) -> usize {
        match self {
            Tab::Recent => 0,
            Tab::Favourites => 1,
            Tab::Own(_) => 2,
            Tab::System(_) => 3,
            Tab::Search | Tab::Web | Tab::Theme => 4,
        }
    }
}

/// The lists of a game, while they are being chosen.
struct Picking {
    title: String,
    versions: Vec<Game>,
    /// The favourites, the lists of the player and the way to make another.
    row: usize,
    /// The name of a new one and the letter under the cursor, while it is written.
    name: Option<(String, usize)>,
}

/// Where the cursor of the library is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Focus {
    Tabs,
    Games,
    Letters,
    /// The rows theme, before going into anything.
    Rows,
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Osd,
    Full,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Continue,
    SaveState,
    LoadState,
    Games,
    Style,
    Classic,
    Exit,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Action::Continue => "Continue",
            Action::SaveState => "Save state",
            Action::LoadState => "Load state",
            Action::Games => "Change game",
            Action::Style => "Menu style",
            Action::Classic => "Classic menu",
            Action::Exit => "Exit game",
        }
    }
}

/// A game that was chosen, until it starts.
struct Starting {
    game: Game,
    title: String,
    versions: Vec<Game>,
    since: Instant,
    at: At,
}

/// How long after choosing a game a core that waits for one can be the one of that game.
const STARTS_IN: Duration = Duration::from_secs(60);

/// Covers kept in memory; past this, everything is dropped and loaded again.
const COVER_LIMIT: usize = 150;

pub struct App {
    root: PathBuf,
    view: View,
    /// Home has no game to go back to.
    home: bool,
    style: Style,
    theme: Theme,
    core: String,
    title: String,
    size: (i32, i32),
    items: Vec<Action>,
    item: usize,
    states: String,
    slots: [Slot; SLOTS],
    slot: usize,
    /// Waiting for a yes to save or load.
    asking: bool,
    frame: Option<Image>,
    compositor: Option<Compositor>,
    tabs: Vec<Tab>,
    tab: usize,
    focus: Focus,
    /// What was read from the SD card, by system.
    shelves: HashMap<&'static str, Vec<Title>>,
    /// The main version of each, in the same order.
    mains: HashMap<&'static str, Vec<Game>>,
    /// Systems asked for since the library was opened.
    asked: Vec<&'static str>,
    favourites: Vec<Game>,
    recents: Vec<Game>,
    /// The ones that the player made. Those left without games stay until the library is opened again.
    lists: Vec<(String, Vec<Game>)>,
    /// Where the cursor of each row was.
    places: Vec<(Tab, usize)>,
    /// The save states of the chosen game, for the rows theme.
    saved: Option<(Game, [Slot; SLOTS])>,
    encyclopedia: Encyclopedia,
    games: Vec<Game>,
    game: usize,
    /// Which version is marked, while they are being chosen from.
    version: Option<usize>,
    picking: Option<Picking>,
    query: String,
    letter: usize,
    web: Web,
    covers: HashMap<CoverId, Option<Arc<Image>>>,
    on_screen: bool,
    starting: Option<Starting>,
}

impl App {
    pub fn new(root: PathBuf) -> App {
        let style = match fs::read_to_string(root.join("mistry/pause_style")) {
            Ok(s) if s.trim() == "full" => Style::Full,
            _ => Style::Osd,
        };
        let theme = match fs::read_to_string(root.join("mistry/theme")) {
            Ok(s) if s.trim() == "rows" => Theme::Rows,
            _ => Theme::Grid,
        };
        App {
            theme,
            root,
            view: View::Closed,
            home: false,
            style,
            core: String::new(),
            title: String::new(),
            size: (0, 0),
            items: Vec::new(),
            item: 0,
            states: String::new(),
            slots: Default::default(),
            slot: 0,
            asking: false,
            frame: None,
            compositor: None,
            tabs: Vec::new(),
            tab: 0,
            focus: Focus::Games,
            shelves: HashMap::new(),
            mains: HashMap::new(),
            asked: Vec::new(),
            favourites: Vec::new(),
            recents: Vec::new(),
            lists: Vec::new(),
            places: Vec::new(),
            saved: None,
            encyclopedia: Default::default(),
            games: Vec::new(),
            game: 0,
            version: None,
            picking: None,
            query: String::new(),
            letter: 0,
            web: Web::Off,
            covers: HashMap::new(),
            on_screen: false,
            starting: None,
        }
    }

    pub fn canvas(&self) -> Option<&Image> {
        self.compositor.as_ref().map(|c| &c.canvas)
    }

    /// One line for the device tests.
    pub fn describe(&self) -> String {
        format!(
            "view={:?}{} theme={:?} style={} item={} slot={}{} tab={} focus={:?}{}{} query={} games={} game={} screen={}",
            self.view,
            (self.starting.as_ref().filter(|_| self.view == View::Loading))
                .map_or(String::new(), |s| format!(" at={:?} of={}", s.at, s.title)),
            self.theme,
            if self.style == Style::Osd { "osd" } else { "full" },
            self.items.get(self.item).map_or("", |i| i.label()),
            self.slot + 1,
            if self.asking { "?" } else { "" },
            self.tabs.get(self.tab).map_or("", |t| self.name(*t)),
            self.focus,
            self.version.map_or(String::new(), |n| format!(" version={}", n + 1)),
            self.picking.as_ref().map_or(String::new(), |p| match &p.name {
                Some((name, _)) => format!(" new-list={name}"),
                None => format!(" list={}", p.row + 1),
            }),
            self.query,
            self.games.len(),
            self.games.get(self.game).map_or("", |g| g.title.as_str()),
            self.on_screen
        )
    }

    pub fn handle(&mut self, input: Input) -> Vec<Effect> {
        match input {
            Input::Pause { core, title, w, h, states, frame } => {
                self.reset((w, h), false);
                (self.core, self.title, self.frame, self.states) = (core, title, frame, states);
                self.items = vec![Action::Continue];
                if !self.states.is_empty() {
                    self.items.extend([Action::SaveState, Action::LoadState]);
                    self.slots = states::slots(&self.root, &self.states);
                    self.slot = states::newest(&self.slots);
                }
                self.items.extend([Action::Games, Action::Style, Action::Classic, Action::Exit]);
                self.asking = false;
                self.item = 0;
                self.view = View::Pause;
                self.show()
            }
            Input::Home { w, h } => {
                self.reset((w, h), true);
                self.core.clear();
                self.title.clear();
                self.frame = None;
                self.open_library()
            }
            Input::Loading { w, h } => {
                // Arcade games start with their core. Others can be started from the classic menu.
                if !self.starting.as_ref().is_some_and(|s| !s.game.system.is_arcade() && s.since.elapsed() < STARTS_IN)
                {
                    return vec![Effect::Close];
                }
                self.reset((w, h), false);
                self.advance(At::Waiting(0))
            }
            Input::NotMade => {
                self.starting = None;
                self.view = View::Library;
                self.compositor = None;
                self.show()
            }
            Input::Progress(done) => match (self.view, self.starting.as_ref().map(|s| (s.at, done))) {
                (View::Loading, Some((_, Some(done)))) => self.advance(At::Reading(done)),
                (View::Loading, Some((At::Waiting(step), None))) => self.advance(At::Waiting(step + 1)),
                _ => Vec::new(),
            },
            Input::Closed => {
                if self.view == View::Loading {
                    self.starting = None;
                }
                self.view = View::Closed;
                self.on_screen = false;
                Vec::new()
            }
            Input::Cover(id, image) => {
                self.covers.insert(id, image.map(Arc::new));
                if self.on_screen {
                    self.show()
                } else {
                    Vec::new()
                }
            }
            Input::Web(web) => {
                self.web = web;
                if self.view == View::Library && self.tabs[self.tab] == Tab::Web {
                    self.show()
                } else {
                    Vec::new()
                }
            }
            Input::Favourites => {
                if self.view != View::Library {
                    return Vec::new(); // they are read when it opens
                }
                self.reload(Tab::Favourites);
                self.show()
            }
            Input::Games(system, games) => {
                self.mains.insert(system.id, games.iter().map(|title| title.main().clone()).collect());
                if self.shelves.insert(system.id, games).as_ref() == self.shelves.get(system.id) {
                    return Vec::new();
                }
                let shown = match self.tabs.get(self.tab) {
                    Some(Tab::System(s)) => *s == system,
                    Some(Tab::Search) if self.focus != Focus::Rows => !self.query.is_empty(),
                    _ => false,
                };
                if self.view == View::Library && self.focus == Focus::Rows && !shown {
                    return self.show();
                }
                if self.view != View::Library || !shown {
                    return Vec::new();
                }
                self.fill();
                self.show()
            }
            Input::Key(key) => match self.view {
                View::Closed | View::Loading => Vec::new(),
                View::Pause => self.pause_key(key),
                View::Library => self.library_key(key),
            },
        }
    }

    fn reset(&mut self, size: (i32, i32), home: bool) {
        if self.size != size {
            self.covers.clear(); // scaled for the previous screen
        }
        self.size = size;
        self.home = home;
        self.on_screen = false;
        self.compositor = None;
        self.frame = None;
    }

    fn close(&mut self, effect: Effect) -> Vec<Effect> {
        self.view = View::Closed;
        self.on_screen = false;
        vec![effect]
    }

    fn pause_key(&mut self, key: Key) -> Vec<Effect> {
        let n = self.items.len();
        let action = self.items[self.item];
        let on_slot = matches!(action, Action::SaveState | Action::LoadState);
        if self.asking {
            match key {
                Key::Menu => return self.close(Effect::Close),
                Key::Select => return self.use_slot(action),
                Key::Back | Key::Versions => self.asking = false,
                _ => return Vec::new(),
            }
            return self.show();
        }
        match key {
            Key::Up => self.item = (self.item + n - 1) % n,
            Key::Down => self.item = (self.item + 1) % n,
            Key::Back | Key::Versions | Key::Menu => return self.close(Effect::Close),
            Key::Previous | Key::Next | Key::Mark | Key::Lists => return Vec::new(),
            Key::Left if on_slot => self.slot = (self.slot + SLOTS - 1) % SLOTS,
            Key::Right if on_slot => self.slot = (self.slot + 1) % SLOTS,
            Key::Left | Key::Right if action != Action::Style => return Vec::new(),
            Key::Left | Key::Right | Key::Select => match action {
                Action::Continue => return self.close(Effect::Close),
                Action::SaveState if !self.slots[self.slot].used => return self.use_slot(action),
                Action::LoadState if !self.slots[self.slot].used => return Vec::new(),
                Action::SaveState | Action::LoadState => self.asking = true,
                Action::Classic => return self.close(Effect::Classic),
                Action::Exit => return self.close(Effect::Exit),
                Action::Games => return self.open_library(),
                Action::Style => {
                    self.style = if self.style == Style::Osd { Style::Full } else { Style::Osd };
                    let name = if self.style == Style::Osd { "osd\n" } else { "full\n" };
                    if let Err(e) = fs::write(self.root.join("mistry/pause_style"), name) {
                        eprintln!("cannot save the pause style: {e}");
                    }
                }
            },
        }
        self.show()
    }

    fn use_slot(&mut self, action: Action) -> Vec<Effect> {
        if action == Action::LoadState {
            return self.close(Effect::LoadState(self.slot));
        }
        let mut effects = self.close(Effect::SaveState(self.slot));
        if let Some(frame) = self.frame.take() {
            effects.push(Effect::KeepPicture { states: self.states.clone(), slot: self.slot, frame });
        }
        effects
    }

    fn pause_note(&self) -> String {
        let slot = self.slot + 1;
        match self.items[self.item] {
            Action::SaveState if self.asking => format!("Save to slot {slot}? Its save is replaced"),
            Action::LoadState if self.asking => format!("Load slot {slot}? The game now is lost"),
            Action::SaveState | Action::LoadState => "LEFT / RIGHT: choose the slot".into(),
            Action::Continue => "Back to the game".into(),
            Action::Games => "Play something else".into(),
            Action::Style => "Over the game, or full screen".into(),
            Action::Classic => "Core, video and sound options".into(),
            Action::Exit => "Unsaved progress is lost".into(),
        }
    }

    fn open_library(&mut self) -> Vec<Effect> {
        self.view = View::Library;
        self.version = None;
        self.picking = None;
        self.asked.clear();
        self.favourites = List::Favourites.read_present(&self.root);
        self.tabs.clear();
        self.recents = List::Recent.read_present(&self.root);
        self.places.clear();
        self.saved = None;
        self.encyclopedia = Default::default();
        if !self.recents.is_empty() {
            self.tabs.push(Tab::Recent);
        }
        if !self.favourites.is_empty() {
            self.tabs.push(Tab::Favourites);
        }
        self.lists.clear();
        for list in List::own(&self.root) {
            let games = list.read_present(&self.root);
            let List::Own(name) = list else { continue };
            if !games.is_empty() {
                self.tabs.push(Tab::Own(self.lists.len()));
            }
            self.lists.push((name, games));
        }
        self.tabs.extend(SYSTEMS.iter().filter(|s| library::has_games(&self.root, s)).map(Tab::System));
        self.tabs.extend(TOOLS);
        // Covers that were missing may have arrived from the web.
        self.covers.retain(|_, image| image.is_some());
        let playing = library::system(&self.core).map(Tab::System);
        self.tab = self.tabs.iter().position(|t| Some(*t) == playing).unwrap_or(0);
        self.focus = match self.theme {
            Theme::Rows => Focus::Rows,
            Theme::Grid if self.tabs.len() > TOOLS.len() => Focus::Games,
            Theme::Grid => Focus::Tabs,
        };
        let mut effects = self.open_tab();
        effects.splice(0..0, self.show());
        effects
    }

    fn name(&self, tab: Tab) -> &str {
        match tab {
            Tab::Recent => "Recent",
            Tab::Favourites => "Favourites",
            Tab::Own(list) => &self.lists[list].0,
            Tab::System(system) => system.name,
            Tab::Search => "Search",
            Tab::Web => "Web",
            Tab::Theme => "Theme",
        }
    }

    /// Where the cursor of a row was, if it was there.
    fn place(&self, tab: Tab) -> Option<usize> {
        self.places.iter().find(|(t, _)| *t == tab).map(|(_, place)| *place)
    }

    /// Fills the tab with what is known, and has its folders read again.
    fn open_tab(&mut self) -> Vec<Effect> {
        self.games.clear();
        self.game = 0;
        self.fill();
        if let (Focus::Rows, Some(place)) = (self.focus, self.place(self.tabs[self.tab])) {
            self.game = place.min(self.games.len().saturating_sub(1));
        }
        let mut wanted: Vec<&'static System> = Vec::new();
        match self.tabs[self.tab] {
            Tab::Web => return vec![Effect::Web(None)],
            Tab::System(system) => wanted.push(system),
            _ => {}
        }
        if self.focus == Focus::Rows || self.tabs[self.tab] == Tab::Search {
            let first = wanted.first().copied();
            let all = self.tabs.iter().filter_map(|t| if let Tab::System(s) = t { Some(*s) } else { None });
            wanted.extend(all.filter(|s| Some(*s) != first));
        }
        let new: Vec<_> = wanted.into_iter().filter(|s| !self.asked.contains(&s.id)).collect();
        self.asked.extend(new.iter().map(|s| s.id));
        new.into_iter().map(Effect::Scan).collect()
    }

    /// Lists the games of the tab. The cursor stays on the same game.
    fn fill(&mut self) {
        let selected = self.games.get(self.game).map(|g| (g.system, g.path.clone()));
        self.games = match self.tabs[self.tab] {
            Tab::Search => shelf::search(self.shelves.values().flatten(), &self.query),
            tab => self.shelf(tab).to_vec(),
        };
        let place = match selected {
            Some((s, p)) => self.games.iter().position(|g| g.system == s && g.path == p),
            // The game that is running, which may not be the main version.
            None => match self.tabs[self.tab] {
                Tab::System(s) => (self.shelves.get(s.id).into_iter().flatten())
                    .position(|title| title.all().any(|g| self.is_playing(g))),
                _ => self.games.iter().position(|g| self.is_playing(g)),
            },
        };
        self.game = place.unwrap_or(self.game.min(self.games.len().saturating_sub(1)));
    }

    /// What a tab with games holds.
    fn shelf(&self, tab: Tab) -> &[Game] {
        match tab {
            Tab::Recent => &self.recents,
            Tab::Favourites => &self.favourites,
            Tab::Own(list) => &self.lists[list].1,
            Tab::System(system) => self.mains.get(system.id).map_or(&[], |games| games),
            Tab::Search | Tab::Web | Tab::Theme => &[],
        }
    }

    fn change_tab(&mut self, tab: usize) -> Vec<Effect> {
        let here = self.tabs[self.tab];
        self.places.retain(|(tab, _)| *tab != here);
        self.places.push((here, self.game));
        let tools = self.tabs.len() - TOOLS.len();
        let down = tab.min(tools) as i32 - self.tab.min(tools) as i32;
        self.tab = tab;
        let mut effects = self.open_tab();
        if !matches!(self.focus, Focus::Tabs | Focus::Rows) {
            self.focus = if self.tabs[tab] == Tab::Search { Focus::Letters } else { Focus::Games };
        }
        let slides = self.on_screen && self.focus == Focus::Rows && down.abs() == 1;
        effects.splice(0..0, self.show());
        if let (true, Some(Effect::Screen(_))) = (slides, effects.first()) {
            effects[0] = Effect::Slide(down * Layout::new(self.size.0, self.size.1).step());
        }
        effects
    }

    /// The favourites, and the games they are a version of.
    fn starred(&self) -> Vec<Game> {
        let mains = self.favourites.iter().filter_map(|game| self.title_of(game)).map(|title| title.main());
        self.favourites.iter().chain(mains).cloned().collect()
    }

    /// Still being read from the SD card, with nothing to show yet.
    fn reading(&self, tab: Tab) -> bool {
        matches!(tab, Tab::System(s) if !self.shelves.contains_key(s.id))
    }

    fn empty_note(&self, tab: Tab) -> &'static str {
        if self.reading(tab) {
            "Reading the SD card"
        } else {
            "No games"
        }
    }

    fn change_theme(&mut self) {
        self.theme = if self.theme == Theme::Grid { Theme::Rows } else { Theme::Grid };
        let name = if self.theme == Theme::Grid { "grid\n" } else { "rows\n" };
        if let Err(e) = fs::write(self.root.join("mistry/theme"), name) {
            eprintln!("cannot save the theme: {e}");
        }
        self.focus = Focus::Games;
        self.covers.clear(); // each theme has its size
    }

    fn rows_key(&mut self, key: Key) -> Vec<Effect> {
        let tab = self.tabs[self.tab];
        let tools = self.tabs.len() - TOOLS.len();
        let last = self.games.len().saturating_sub(1);
        if self.tab >= tools {
            return match key {
                Key::Left if self.tab > tools => self.change_tab(self.tab - 1),
                Key::Right if self.tab + 1 < self.tabs.len() => self.change_tab(self.tab + 1),
                Key::Up if tools > 0 => self.change_tab(tools - 1),
                Key::Select => {
                    self.focus = if tab == Tab::Search { Focus::Letters } else { Focus::Games };
                    self.show()
                }
                _ => Vec::new(),
            };
        }
        // The games that nothing knows are together at the end, as if they were one more letter.
        let letter = |game: &Game| {
            let first = game.name().chars().next().map(|c| c.to_ascii_lowercase());
            first.filter(|_| !game.is_unknown())
        };
        let here = self.games.get(self.game).map(letter);
        match key {
            Key::Up if self.tab > 0 => return self.change_tab(self.tab - 1),
            Key::Down => return self.change_tab(self.tab + 1),
            Key::Select => return self.launch(self.games.get(self.game).cloned().map(as_it_is)),
            Key::Versions => return self.choose_version(),
            Key::Lists => self.pick(),
            Key::Left => self.game = self.game.saturating_sub(1),
            Key::Right => self.game = (self.game + 1).min(last),
            Key::Next => {
                let next = self.games.iter().skip(self.game).position(|g| Some(letter(g)) != here);
                self.game = next.map_or(last, |n| self.game + n);
            }
            Key::Previous => {
                // To the start of this letter, or of the one before.
                let before = self.game.saturating_sub(1);
                let wanted = self.games.get(before).map(letter);
                self.game = self.games[..before].iter().rposition(|g| Some(letter(g)) != wanted).map_or(0, |i| i + 1);
            }
            Key::Mark => {
                let place = self.game;
                self.mark();
                self.game = place.min(self.games.len().saturating_sub(1));
            }
            _ => return Vec::new(),
        }
        self.show()
    }

    /// Whether this is the game that was on when the menu opened.
    fn is_playing(&self, game: &Game) -> bool {
        game.title == self.title || shelf::is_patched(&self.title, game)
    }

    /// The title that a game is a version of. None while its system is not read.
    fn title_of(&self, game: &Game) -> Option<&Title> {
        self.shelves.get(game.system.id)?.iter().find(|title| title.has(game))
    }

    /// The versions of the game under the cursor and which one to offer: the last one played,
    /// or the main one.
    fn versions(&self) -> (Vec<Choice>, usize) {
        let Some(game) = self.games.get(self.game) else { return (Vec::new(), 0) };
        let Some(title) = self.title_of(game) else { return (vec![as_it_is(game.clone())], 0) };
        let choices = title.choices();
        let place = |played: &Game| choices.iter().position(|choice| choice.game == *played);
        let offered = self.recents.iter().find_map(place).unwrap_or(0);
        (choices, offered)
    }

    fn version_key(&mut self, version: usize, key: Key) -> Vec<Effect> {
        let count = self.versions().0.len();
        self.version = match key {
            Key::Up => Some((version + count - 1) % count.max(1)),
            Key::Down => Some((version + 1) % count.max(1)),
            Key::Back | Key::Versions => None,
            Key::Select => return self.launch(self.versions().0.into_iter().nth(version)),
            _ => return Vec::new(),
        };
        self.show()
    }

    fn choose_version(&mut self) -> Vec<Effect> {
        let (versions, offered) = self.versions();
        if versions.len() < 2 {
            return Vec::new();
        }
        self.version = Some(offered);
        self.show()
    }

    fn launch(&mut self, choice: Option<Choice>) -> Vec<Effect> {
        let Some(choice) = choice else { return Vec::new() };
        if let Err(e) = library::remember(&self.root, &choice.game) {
            eprintln!("cannot save the recent games: {e}");
        }
        let versions = self.title_of(&choice.game).map(|title| title.all().cloned().collect());
        let versions = versions.unwrap_or(vec![choice.game.clone()]);
        let (title, game) = (choice.title(), choice.game.clone());
        // The cover of the list does until a larger one is read.
        let (w, h) = loading::cover_size(self.size.0, self.size.1);
        let known = self.covers.get(&cover_id(&game)).cloned().flatten();
        let id = large_id(&game);
        self.covers.insert(id.clone(), known.map(|image| Arc::new(image.enlarged(w, h))));
        let read = Effect::LoadCover { id, source: Source::Game(versions.clone()), w, h };
        self.starting = Some(Starting { game, title, versions, since: Instant::now(), at: At::Leaving });
        (self.frame, self.compositor, self.on_screen) = (None, None, false);
        let mut effects = self.advance(At::Leaving);
        effects.push(read);
        effects.extend(self.close(Effect::Load(choice)));
        effects
    }

    fn advance(&mut self, at: At) -> Vec<Effect> {
        self.view = View::Loading;
        if let Some(starting) = &mut self.starting {
            starting.at = at;
        }
        self.show()
    }

    fn loading_nodes(&mut self, effects: &mut Vec<Effect>) -> Vec<Node> {
        let (Some(starting), (w, h)) = (&self.starting, self.size) else { return Vec::new() };
        let id = large_id(&starting.game);
        let cover = self.covers.get(&id).cloned().unwrap_or_else(|| {
            let (w, h) = loading::cover_size(w, h);
            effects.push(Effect::LoadCover { id: id.clone(), source: Source::Game(starting.versions.clone()), w, h });
            None
        });
        let nodes =
            loading::nodes(&Loading { game: &starting.game, title: &starting.title, cover, at: starting.at }, w, h);
        self.covers.entry(id).or_default();
        nodes
    }

    /// The title and the versions of the game under the cursor, if it is on one.
    fn chosen(&self) -> Option<(String, Vec<Game>)> {
        let game = self.games.get(self.game).filter(|_| matches!(self.focus, Focus::Games | Focus::Rows))?;
        let versions = self.title_of(game).map_or(vec![game.clone()], |title| title.all().cloned().collect());
        Some((game.name(), versions))
    }

    fn mark(&mut self) {
        if let Some((_, versions)) = self.chosen() {
            self.toggle(Tab::Favourites, &versions);
        }
    }

    /// Opens the lists of the game under the cursor.
    fn pick(&mut self) {
        self.picking = self.chosen().map(|(title, versions)| Picking { title, versions, row: 0, name: None });
    }

    /// Puts a game in the list of a tab, or takes it out.
    fn toggle(&mut self, tab: Tab, versions: &[Game]) {
        let list = match tab {
            Tab::Own(list) => List::Own(self.lists[list].0.clone()),
            _ => List::Favourites,
        };
        if let Err(e) = list.toggle(&self.root, versions) {
            eprintln!("cannot save the list: {e}");
        }
        if let Err(e) = shortcuts::write(&self.root) {
            eprintln!("cannot write the shortcuts: {e}");
        }
        self.reload(tab);
    }

    /// Reads the list of a tab again.
    fn reload(&mut self, tab: Tab) {
        let some = match tab {
            Tab::Own(list) => {
                let games = &mut self.lists[list];
                games.1 = List::Own(games.0.clone()).read_present(&self.root);
                !games.1.is_empty()
            }
            _ => {
                self.favourites = List::Favourites.read_present(&self.root);
                !self.favourites.is_empty()
            }
        };
        // The tab itself stays until the library is opened again.
        if self.tabs[self.tab] == tab {
            self.fill();
        } else if some && !self.tabs.contains(&tab) {
            let at = self.tabs.partition_point(|t| t.kind() <= tab.kind());
            self.tabs.insert(at, tab);
            self.tab += (self.tab >= at) as usize;
        }
    }

    /// A key while the lists of a game are open. None when they are left.
    fn picking_key(&mut self, mut picking: Picking, key: Key) -> Option<Picking> {
        if let Some((mut name, letter)) = picking.name.take() {
            picking.name = match key {
                Key::Back => name.pop().map(|_| (name, letter)),
                Key::Select if letter == search::LAST => return Some(self.new_list(picking, name)),
                Key::Select => {
                    search::press(letter, &mut name);
                    name.truncate(lists::LONGEST);
                    if let Some(first) = name.get_mut(..1) {
                        first.make_ascii_uppercase();
                    }
                    Some((name, letter))
                }
                _ => Some((name, search::step(letter, key).unwrap_or(letter))),
            };
            return Some(picking);
        }
        let count = self.lists.len() + 2;
        match key {
            Key::Up => picking.row = (picking.row + count - 1) % count,
            Key::Down => picking.row = (picking.row + 1) % count,
            Key::Back | Key::Lists | Key::Mark => return None,
            Key::Select if picking.row == count - 1 => picking.name = Some((String::new(), 0)),
            Key::Select => {
                let tab = picking.row.checked_sub(1).map_or(Tab::Favourites, Tab::Own);
                self.toggle(tab, &picking.versions);
                // The cursor goes back to a game that was put in again.
                if let Some(place) = self.games.iter().position(|game| picking.versions.contains(game)) {
                    self.game = place;
                }
            }
            _ => {}
        }
        Some(picking)
    }

    /// Makes a list with the game in it. If there is one with that name, the game goes there.
    fn new_list(&mut self, mut picking: Picking, name: String) -> Picking {
        let name = name.trim();
        if name.is_empty() {
            picking.name = Some((String::new(), search::LAST));
            return picking;
        }
        let names = ["Favourites"].into_iter().chain(self.lists.iter().map(|(name, _)| name.as_str()));
        let known = names.into_iter().position(|known| known.eq_ignore_ascii_case(name));
        picking.row = known.unwrap_or(self.lists.len() + 1);
        if known.is_none() {
            self.lists.push((name.to_string(), Vec::new()));
        }
        let (tab, games) = match picking.row.checked_sub(1) {
            Some(list) => (Tab::Own(list), &self.lists[list].1),
            None => (Tab::Favourites, &self.favourites),
        };
        if !games.iter().any(|game| picking.versions.contains(game)) {
            self.toggle(tab, &picking.versions);
        }
        picking
    }

    fn library_key(&mut self, key: Key) -> Vec<Effect> {
        if let Some(version) = self.version.filter(|_| key != Key::Menu) {
            return self.version_key(version, key);
        }
        if key != Key::Menu {
            if let Some(picking) = self.picking.take() {
                self.picking = self.picking_key(picking, key);
                return self.show();
            }
        }
        if self.focus == Focus::Rows && !matches!(key, Key::Menu | Key::Back) {
            return self.rows_key(key);
        }
        let rows = self.theme == Theme::Rows;
        let searching = self.tabs[self.tab] == Tab::Search;
        let on_game = self.focus == Focus::Games && !matches!(self.tabs[self.tab], Tab::Web | Tab::Theme);
        let key = if key == Key::Versions && !on_game { Key::Back } else { key };
        let columns = if searching { 1 } else { Grid::new(self.size.0, self.size.1).columns };
        let (count, last) = (self.tabs.len(), self.games.len().saturating_sub(1));
        match (key, self.focus) {
            (Key::Menu, _) => return self.close(if self.home { Effect::Classic } else { Effect::Close }),
            (Key::Previous | Key::Next, _) if rows => return Vec::new(),
            (Key::Previous, _) | (Key::Left, Focus::Tabs) => return self.change_tab((self.tab + count - 1) % count),
            (Key::Next, _) | (Key::Right, Focus::Tabs) => return self.change_tab((self.tab + 1) % count),
            (Key::Mark, _) => self.mark(),
            (Key::Lists, _) => self.pick(),
            (Key::Versions, _) => return self.choose_version(),

            (Key::Back, Focus::Letters) if !self.query.is_empty() => {
                self.query.pop();
                self.fill();
            }
            (Key::Back, Focus::Games) if searching => self.focus = Focus::Letters,
            (Key::Back, _) if rows && self.focus != Focus::Rows => self.focus = Focus::Rows,
            (Key::Back, Focus::Rows) if self.home => return Vec::new(),
            (Key::Back, _) if !self.home => {
                self.view = View::Pause;
                return self.show();
            }
            (Key::Back, _) => self.focus = Focus::Tabs,

            (Key::Select, _) if self.tabs[self.tab] == Tab::Web => {
                return vec![Effect::Web(Some(!matches!(self.web, Web::On { .. })))];
            }
            (Key::Select, _) if self.tabs[self.tab] == Tab::Theme => self.change_theme(),
            (Key::Down | Key::Select, Focus::Tabs) if searching => self.focus = Focus::Letters,
            (Key::Down | Key::Select, Focus::Tabs) if !self.games.is_empty() => self.focus = Focus::Games,
            (_, Focus::Tabs | Focus::Rows) => {}

            (Key::Select, Focus::Letters) => {
                search::press(self.letter, &mut self.query);
                self.game = 0;
                self.games.clear();
                self.fill();
            }
            (_, Focus::Games) if rows && !searching => return Vec::new(),
            (_, Focus::Games) if matches!(self.tabs[self.tab], Tab::Web | Tab::Theme) => self.focus = Focus::Tabs,
            (_, Focus::Letters) => match search::step(self.letter, key) {
                Some(letter) => self.letter = letter,
                None if key == Key::Up => self.focus = Focus::Tabs,
                None if key == Key::Right && !self.games.is_empty() => self.focus = Focus::Games,
                None => {}
            },

            (Key::Select, _) => return self.launch(self.games.get(self.game).cloned().map(as_it_is)),
            (Key::Left, _) if searching => self.focus = Focus::Letters,
            (Key::Right, _) if searching => {}
            (Key::Left, _) => self.game = self.game.saturating_sub(1),
            (Key::Right, _) => self.game = (self.game + 1).min(last),
            (Key::Up, _) if self.game < columns => self.focus = Focus::Tabs,
            (Key::Up, _) => self.game -= columns,
            (Key::Down, _) if self.game / columns < last / columns => self.game = (self.game + columns).min(last),
            (Key::Down, _) => {}
        }
        if rows && self.focus == Focus::Tabs {
            self.focus = Focus::Rows;
        }
        self.show()
    }

    /// The pause menu. Asks for the pictures of the slots that were never asked for.
    fn pause_nodes(&mut self, effects: &mut Vec<Effect>) -> Result<Vec<Node>, Osd> {
        let (w, h) = self.size;
        let osd = self.style == Style::Osd;
        let mut slots = Vec::new();
        for (i, slot) in self.slots.iter().enumerate().filter(|_| !self.states.is_empty()) {
            let mut picture = None;
            if let Some(path) = slot.picture.as_ref().filter(|_| !osd) {
                // A new state in the same slot is another picture.
                let id = ("savestate", format!("{}_{i} {}", self.states, slot.modified));
                picture = self.covers.get(&id).cloned().flatten();
                if !self.covers.contains_key(&id) {
                    let (w, h) = pause::slot_size(w, h, SLOTS as i32);
                    self.covers.insert(id.clone(), None);
                    effects.push(Effect::LoadCover { id, source: Source::File(path.clone()), w, h });
                }
            }
            slots.push(SlotView { used: slot.used, when: slot.when.clone(), picture });
        }
        let style = if osd { "OSD" } else { "Full" };
        let rows: Vec<Row> = (self.items.iter())
            .map(|a| Row { label: a.label(), value: (*a == Action::Style).then(|| style.into()), default: osd })
            .collect();
        let view = Pause {
            title: &self.title,
            core: &self.core,
            rows: &rows,
            selected: self.item,
            slots: &slots,
            slot: self.slot,
            on_slot: matches!(self.items[self.item], Action::SaveState | Action::LoadState),
            note: &self.pause_note(),
            asking: self.asking,
        };
        if osd {
            Err(pause::osd(&view))
        } else {
            Ok(pause::full(&view, w, h))
        }
    }

    fn show(&mut self) -> Vec<Effect> {
        let (w, h) = self.size;
        let mut effects = Vec::new();
        let mut nodes = if self.view == View::Library && self.focus == Focus::Rows {
            self.rows_nodes(&mut effects)
        } else if self.view == View::Loading {
            self.loading_nodes(&mut effects)
        } else if self.view == View::Pause {
            match self.pause_nodes(&mut effects) {
                Ok(nodes) => nodes,
                Err(osd) => {
                    self.on_screen = false;
                    return vec![Effect::Osd(osd)];
                }
            }
        } else {
            let tab = self.tabs[self.tab];
            if !TOOLS.contains(&tab) {
                let grid = Grid::new(w, h);
                let first = grid.first(self.game);
                let visible = self.games.iter().skip(first).take(grid.columns * grid.rows).cloned().collect();
                self.want_covers(visible, |_| grid.cover_size(), &mut effects);
            }
            // In the rows theme there are no tabs to go to from here.
            let rows = self.theme == Theme::Rows;
            let tabs = if rows { &self.tabs[self.tab..=self.tab] } else { &self.tabs[..] };
            let tabs: Vec<Label> = tabs.iter().map(|t| Label { name: self.name(*t), system: t.system() }).collect();
            let starred = self.starred();
            let view = Library {
                heading: if self.home { "Mistry" } else { "Change game" },
                tabs: &tabs,
                tab: if rows { 0 } else { self.tab },
                on_tabs: self.focus == Focus::Tabs,
                games: &self.games,
                selected: self.game,
                favourites: &starred,
                versions: self.versions().0.len(),
                mixed: !matches!(tab, Tab::System(_)),
                empty: self.empty_note(tab),
                home: self.home,
            };
            if tab == Tab::Web {
                crate::views::web::nodes(&view, &self.web, w, h)
            } else if tab == Tab::Theme {
                crate::views::themes::nodes(&view, self.theme, w, h)
            } else if tab == Tab::Search {
                let letter = (self.focus == Focus::Letters).then_some(self.letter);
                search::nodes(&view, &Search { query: &self.query, letter }, w, h)
            } else {
                crate::views::library::nodes(&view, w, h, |g| self.covers.get(&cover_id(g)).cloned().flatten())
            }
        };

        if let (View::Library, Some(version), Some(game)) = (self.view, self.version, self.games.get(self.game)) {
            nodes.extend(versions::nodes(&game.name(), &self.versions().0, version, w, h));
        }

        if let (View::Library, Some(picking)) = (self.view, &self.picking) {
            nodes.extend(match &picking.name {
                Some((name, letter)) => lists::name(name, *letter, w, h),
                None => {
                    let with = |games: &[Game]| games.iter().any(|game| picking.versions.contains(game));
                    let own = self.lists.iter().map(|(name, games)| (name.as_str(), with(games)));
                    let all: Vec<_> = [("Favourites", with(&self.favourites))].into_iter().chain(own).collect();
                    lists::nodes(&picking.title, &all, picking.row, w, h)
                }
            });
        }

        let frame = &self.frame;
        let compositor = self.compositor.get_or_insert_with(|| Compositor::new(backdrop(frame.as_ref(), w, h)));
        if !self.on_screen {
            compositor.invalidate();
        }
        let damage = compositor.update(nodes);
        if !self.on_screen || !damage.is_empty() {
            effects.insert(0, Effect::Screen(damage));
        }
        self.on_screen = true;
        effects
    }

    fn rows_nodes(&mut self, effects: &mut Vec<Effect>) -> Vec<Node> {
        let (w, h) = self.size;
        let layout = Layout::new(w, h);
        let tools = self.tabs.len() - TOOLS.len();
        // The tools are one row, however many tabs they are.
        let row = self.tab.min(tools);
        let last = (row + layout.rows_below(h)).min(tools);
        let chosen = |i: usize| {
            if i == row {
                return if i == tools { self.tab - tools } else { self.game };
            }
            self.place(self.tabs[i]).unwrap_or(0).min(self.shelf(self.tabs[i]).len().saturating_sub(1))
        };
        let mut visible = Vec::new();
        // The chosen row first: covers arrive in the order they are asked for.
        for i in [row].into_iter().chain(row + 1..=last).chain(row.checked_sub(1)).filter(|i| *i < tools) {
            let games = self.shelf(self.tabs[i]);
            let range = layout.visible(w, chosen(i), self.tabs[i].system());
            visible.extend(games.iter().take(range.end).skip(range.start).cloned());
        }
        let chosen: Vec<usize> = (0..=last).map(chosen).collect();
        self.want_covers(visible, |system| layout.cover(Some(system)), effects);
        let states = self.saved_states(layout.state_size(w, h), effects);
        let game = self.games.get(self.game).filter(|_| row < tools);
        let versions: Vec<Game> = match game.map(|game| (game, self.title_of(game))) {
            Some((_, Some(title))) => title.all().cloned().collect(),
            Some((game, None)) => vec![game.clone()],
            None => Vec::new(),
        };
        let mut facts = versions.iter().map(|game| self.encyclopedia.facts(&self.root, game));
        let facts = facts.find(|facts| facts.iter().any(|fact| !fact.is_empty()));
        let count = if row < tools { self.versions().0.len() } else { 0 };

        let address = match &self.web {
            Web::On { address: Some(address), .. } => format!("On, at {address}"),
            _ => "Add games and covers from a phone or a computer".to_string(),
        };
        let about = ["Find a game in all the systems".to_string(), address, "Change how this looks".to_string()];
        let tiles: Vec<(&str, String)> = TOOLS.iter().map(|t| self.name(*t)).zip(about).collect();
        let view = |i: usize| RowView {
            label: Label {
                name: if i == tools { "Mistry" } else { self.name(self.tabs[i]) },
                system: self.tabs[i].system(),
            },
            strip: if i == tools {
                Strip::Tools(&tiles)
            } else {
                Strip::Games { games: self.shelf(self.tabs[i]), empty: self.empty_note(self.tabs[i]) }
            },
            chosen: chosen[i],
            system: self.tabs[i].system(),
        };
        let starred = self.starred();
        let rows = Rows {
            before: row.checked_sub(1).map(view),
            row: view(row),
            below: (row + 1..=last).map(view).collect(),
            states,
            facts: facts.unwrap_or_default(),
            versions: count,
            favourites: &starred,
            home: self.home,
        };
        rows::nodes(&rows, w, h, |g| self.covers.get(&cover_id(g)).cloned().flatten())
    }

    /// The used save states of the chosen game. Asks for the pictures that were never asked for.
    fn saved_states(&mut self, (w, h): (i32, i32), effects: &mut Vec<Effect>) -> Vec<rows::State> {
        let Some(game) = self.games.get(self.game).cloned() else { return Vec::new() };
        let name = game.state_name();
        if self.saved.as_ref().is_none_or(|(known, _)| *known != game) {
            self.saved = Some((game, states::slots(&self.root, &name)));
        }
        let mut out = Vec::new();
        for (i, slot) in self.saved.iter().flat_map(|(_, slots)| slots).enumerate().filter(|(_, s)| s.used) {
            let mut picture = None;
            if let Some(path) = &slot.picture {
                let id = ("savestate in a row", format!("{name}_{i} {}", slot.modified));
                picture = self.covers.get(&id).cloned().flatten();
                if !self.covers.contains_key(&id) {
                    self.covers.insert(id.clone(), None);
                    effects.push(Effect::LoadCover { id, source: Source::File(path.clone()), w, h });
                }
            }
            out.push(rows::State { slot: i, when: slot.when.clone(), picture });
        }
        out
    }

    /// Asks for the covers of these games that were never asked for.
    fn want_covers(&mut self, games: Vec<Game>, size: impl Fn(&System) -> (i32, i32), effects: &mut Vec<Effect>) {
        if self.covers.len() > COVER_LIMIT {
            self.covers.clear();
        }
        for game in games {
            let id = cover_id(&game);
            if !self.covers.contains_key(&id) {
                self.covers.insert(id.clone(), None);
                let (w, h) = size(game.system);
                let versions = self.title_of(&game).map(|title| title.all().cloned().collect());
                effects.push(Effect::LoadCover { id, source: Source::Game(versions.unwrap_or(vec![game])), w, h });
            }
        }
    }
}

/// Without a patch.
fn as_it_is(game: Game) -> Choice {
    Choice { game, patch: None }
}

/// Its cover for the screen of a game that starts.
fn large_id(game: &Game) -> CoverId {
    ("loading", format!("{}/{}", game.system.id, game.title))
}

fn cover_id(game: &Game) -> CoverId {
    (game.system.id, game.title.clone())
}

fn backdrop(frame: Option<&Image>, w: i32, h: i32) -> Image {
    if let Some(frame) = frame {
        return frame.as_backdrop(w, h);
    }
    // Dusk gradient, for Home.
    let mut out = Image::new(w, h, 0xFF00_0000);
    for y in 0..h {
        let t = (y * 255 / h.max(1)) as u32;
        let (r, g, b) = (10 + t * 38 / 255, 12 + t * 10 / 255, 26 + t * 40 / 255);
        let colour = (r << 16) | (g << 8) | b;
        out.fill(&Rect::new(0, 0, w, h), &Rect::new(0, y, w, 1), 0xFF00_0000 | colour);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Device {
        app: App,
        root: PathBuf,
    }

    impl Device {
        fn new(name: &str) -> Device {
            let root = std::env::temp_dir().join(format!("mistry-app-{name}-{}", std::process::id()));
            fs::create_dir_all(root.join("games/SNES")).unwrap();
            fs::create_dir_all(root.join("games/N64")).unwrap();
            fs::create_dir_all(root.join("mistry")).unwrap();
            for i in 0..12 {
                fs::write(root.join(format!("games/SNES/Game {i:02} (USA).sfc")), b"x").unwrap();
            }
            fs::write(root.join("games/N64/Racer.n64"), b"x").unwrap();
            Device { app: App::new(root.clone()), root }
        }

        /// Reads what the application asks for, as the service does.
        fn handle(&mut self, input: Input) -> Vec<Effect> {
            let mut effects = self.app.handle(input);
            while let Some(i) = effects.iter().position(|e| matches!(e, Effect::Scan(_))) {
                let Effect::Scan(system) = effects.remove(i) else { unreachable!() };
                effects.extend(self.app.handle(Input::Games(system, shelf::read(&self.root, system))));
            }
            effects
        }

        fn has(&self, wanted: &str) {
            let state = self.app.describe();
            assert!(state.contains(wanted), "{wanted} is not in {state}");
        }

        fn pause(&mut self) -> Vec<Effect> {
            self.handle(Input::Pause {
                core: "SNES".into(),
                title: "Game 01 (USA)".into(),
                w: 1280,
                h: 720,
                states: String::new(),
                frame: Some(Image::new(256, 224, 0xFF808080)),
            })
        }

        fn pause_with_states(&mut self) -> Vec<Effect> {
            let (core, title, states) = ("SNES".into(), "Game 01 (USA)".into(), "SNES/Game 01 (USA)".into());
            let frame = Some(Image::new(256, 224, 0xFF808080));
            self.app.handle(Input::Pause { core, title, w: 1280, h: 720, states, frame })
        }

        fn keys(&mut self, keys: &[Key]) -> Vec<Effect> {
            keys.iter().map(|&k| self.handle(Input::Key(k))).last().unwrap()
        }
    }

    impl Drop for Device {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn pause_menu_in_both_styles() {
        let mut d = Device::new("pause");
        assert!(matches!(d.pause()[..], [Effect::Osd(_)]));
        let shown = d.keys(&[Key::Down, Key::Down, Key::Select]);
        assert_eq!(shown, [Effect::Screen(vec![Rect::new(0, 0, 1280, 720)])]);
        // Moving the cursor touches two rows, not the screen.
        match &d.keys(&[Key::Down])[..] {
            [Effect::Screen(damage)] => {
                let area: i32 = damage.iter().map(|r| r.w * r.h).sum();
                assert!(area < 1280 * 720 / 20, "{damage:?}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(d.keys(&[Key::Back]), [Effect::Close]);
        // The style is remembered.
        d.app = App::new(d.root.clone());
        assert!(matches!(d.pause()[..], [Effect::Screen(_)]));
        assert_eq!(d.keys(&[Key::Up, Key::Select]), [Effect::Exit]);
        assert!(d.keys(&[Key::Down]).is_empty(), "closed");
    }

    #[test]
    fn save_state_slots() {
        let mut d = Device::new("states");
        fs::write(d.root.join("mistry/pause_style"), "full").unwrap();
        d.app = App::new(d.root.clone());
        d.pause_with_states();
        // An empty slot is saved at once, and has nothing to load.
        assert_eq!(d.keys(&[Key::Down, Key::Down, Key::Select]), []);
        match &d.keys(&[Key::Up, Key::Right, Key::Select])[..] {
            [Effect::SaveState(1), Effect::KeepPicture { states, slot: 1, frame }] => {
                states::keep_picture(&d.root, states, 1, frame).unwrap();
            }
            other => panic!("{other:?}"),
        }
        fs::create_dir_all(d.root.join("savestates/SNES")).unwrap();
        fs::write(d.root.join("savestates/SNES/Game 01 (USA)_2.ss"), b"x").unwrap();

        // The menu opens on the newest one, asks for its picture, and for a yes.
        let shown = d.pause_with_states();
        assert!(matches!(shown[..], [Effect::Screen(_), Effect::LoadCover { .. }]), "{shown:?}");
        assert!(matches!(d.keys(&[Key::Down, Key::Select])[..], [Effect::Screen(_)]));
        assert!(d.app.describe().contains("item=Save state slot=2?"), "{}", d.app.describe());
        d.keys(&[Key::Back, Key::Down, Key::Select]);
        assert!(d.app.describe().contains("item=Load state slot=2?"));
        assert_eq!(d.keys(&[Key::Down]), []);
        assert_eq!(d.keys(&[Key::Select]), [Effect::LoadState(1)]);
    }

    #[test]
    fn library_launches_and_remembers() {
        let mut d = Device::new("library");
        d.pause();
        let opened = d.keys(&[Key::Down, Key::Select]);
        assert!(matches!(opened[0], Effect::Screen(_)));
        assert!(opened.iter().any(|e| matches!(e, Effect::LoadCover { .. })));
        d.has("tab=SNES focus=Games query= games=12 game=Game 01");
        d.keys(&[Key::Down]);
        d.has("game=Game 06");
        d.keys(&[Key::Up, Key::Up, Key::Right]);
        d.has("tab=Nintendo 64 focus=Tabs query= games=1 game=Racer");
        d.keys(&[Key::Down]);
        d.has("focus=Games");
        match &d.keys(&[Key::Select])[..] {
            [Effect::Screen(_), .., Effect::Load(choice)] => {
                let path = choice.launcher(&d.root, &d.root).unwrap();
                assert!(fs::read_to_string(path).unwrap().contains("<rbf>_Console/"))
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(List::Recent.read(&d.root).len(), 1);
    }

    #[test]
    fn home_goes_back_to_the_classic_menu_only_on_request() {
        let mut d = Device::new("home");
        assert!(matches!(d.app.handle(Input::Home { w: 1280, h: 1024 })[0], Effect::Screen(_)));
        assert!(!d.keys(&[Key::Back]).contains(&Effect::Close));
        assert_eq!(d.keys(&[Key::Menu]), [Effect::Classic]);
    }

    #[test]
    fn favourites_and_search() {
        let mut d = Device::new("search");
        d.handle(Input::Home { w: 1280, h: 1024 });
        d.has("tab=SNES");
        d.keys(&[Key::Right, Key::Mark]);
        d.has("tab=SNES focus=Games query= games=12 game=Game 01");
        d.keys(&[Key::Previous]);
        d.has("tab=Favourites focus=Games query= games=1 game=Game 01");
        d.keys(&[Key::Mark]);
        d.has("tab=Favourites focus=Games query= games=0");
        // From the first tab back to the last ones.
        d.keys(&[Key::Previous]);
        d.has("tab=Theme");
        assert!(d.keys(&[Key::Previous]).contains(&Effect::Web(None)));
        d.has("tab=Web");
        assert_eq!(d.keys(&[Key::Select]), [Effect::Web(Some(true))]);
        d.handle(Input::Web(Web::On { address: None, pin: "123456".into() }));
        assert_eq!(d.keys(&[Key::Select]), [Effect::Web(Some(false))]);
        d.keys(&[Key::Previous]);
        d.has("tab=Search focus=Letters");
        // R, then A.
        d.keys(&[Key::Down, Key::Down, Key::Right, Key::Right, Key::Right, Key::Right, Key::Right, Key::Select]);
        d.has("query=r games=1 game=Racer");
        d.keys(&[Key::Up, Key::Up, Key::Left, Key::Left, Key::Left, Key::Left, Key::Left, Key::Select]);
        d.has("query=ra games=1 game=Racer");
        d.keys(&[Key::Back, Key::Back]);
        d.has("focus=Letters query= games=0");
        d.keys(&[
            Key::Down,
            Key::Select,
            Key::Left,
            Key::Right,
            Key::Right,
            Key::Right,
            Key::Right,
            Key::Right,
            Key::Right,
        ]);
        d.has("query=g games=12 game=Game 00 (USA)");
        d.has("focus=Games");
        assert!(matches!(d.keys(&[Key::Down, Key::Select])[..], [Effect::Screen(_), .., Effect::Load(_)]));
        assert_eq!(List::Recent.read(&d.root)[0].title, "Game 01 (USA)");
    }

    #[test]
    fn a_favourite_made_on_the_web_is_shown_at_once() {
        let mut d = Device::new("web-mark");
        assert_eq!(d.handle(Input::Favourites), []);
        d.handle(Input::Home { w: 1280, h: 720 });
        let game = d.app.games[3].clone();
        List::Favourites.put(&d.root, std::slice::from_ref(&game), true).unwrap();
        assert!(matches!(d.handle(Input::Favourites)[..], [Effect::Screen(_), ..]));
        d.has("tab=SNES focus=Games query= games=12 game=Game 00");
        d.keys(&[Key::Previous]);
        d.has("tab=Favourites focus=Games query= games=1 game=Game 03");
        List::Favourites.put(&d.root, &[game], false).unwrap();
        d.handle(Input::Favourites);
        d.has("tab=Favourites focus=Games query= games=0");
    }

    #[test]
    fn lists_of_the_player() {
        let mut d = Device::new("lists");
        let two = List::Own("Two".into());
        d.handle(Input::Home { w: 1280, h: 720 });
        d.keys(&[Key::Lists]);
        d.has("tab=SNES focus=Games list=1 ");
        d.keys(&[Key::Down, Key::Select]);
        d.has("new-list= ");
        // Nothing is made without a name, and B leaves.
        d.keys(&[Key::Down; 6]);
        d.keys(&[Key::Right, Key::Right, Key::Select]);
        d.has("new-list= ");
        assert!(!d.root.join("mistry/lists").exists());
        d.keys(&[Key::Back]);
        d.has("list=2 ");
        // T, W, O. The pad is six letters wide.
        d.keys(&[Key::Select, Key::Down, Key::Down, Key::Down, Key::Right, Key::Select]);
        d.keys(&[Key::Right, Key::Right, Key::Right, Key::Select]);
        d.keys(&[Key::Up, Key::Left, Key::Left, Key::Select]);
        d.has("new-list=Two ");
        d.keys(&[Key::Down; 5]);
        d.keys(&[Key::Right, Key::Select]);
        d.has("tab=SNES focus=Games list=2 query= games=12 game=Game 00");
        assert_eq!(two.read(&d.root)[0].title, "Game 00 (USA)");
        assert!(d.root.join("_Lists/_Two/_SNES/Game 00.mgl").exists());
        // Another game goes in the same list, and the list has its tab.
        d.keys(&[Key::Back, Key::Right, Key::Lists, Key::Down, Key::Select, Key::Back]);
        d.has("tab=SNES focus=Games query= games=12 game=Game 01");
        d.handle(Input::Home { w: 1280, h: 720 });
        d.has("tab=Two focus=Games query= games=2 game=Game 00");
        // Out and in again, with the cursor on the same game.
        d.keys(&[Key::Lists, Key::Down, Key::Select]);
        d.has("list=2 query= games=1 game=Game 01");
        d.keys(&[Key::Select]);
        d.has("list=2 query= games=2 game=Game 00");
        // To write the name of one that is there puts the game in it, if it is not.
        d.keys(&[Key::Down, Key::Select, Key::Down, Key::Down, Key::Down, Key::Right, Key::Select]);
        d.keys(&[Key::Right, Key::Right, Key::Right, Key::Select]);
        d.keys(&[Key::Up, Key::Left, Key::Left, Key::Select]);
        d.keys(&[Key::Down; 5]);
        d.keys(&[Key::Right, Key::Select]);
        d.has("list=2 query= games=2 game=Game 00");
        // Without games there is no list, once the library is opened again.
        d.keys(&[Key::Select, Key::Back, Key::Lists, Key::Down, Key::Select, Key::Back]);
        d.has("tab=Two focus=Games query= games=0");
        assert!(List::own(&d.root).is_empty() && !d.root.join("_Lists").exists());
        d.keys(&[Key::Lists]);
        d.has("tab=Two focus=Games query= games=0");
        d.handle(Input::Home { w: 1280, h: 720 });
        d.has("tab=SNES");
    }

    #[test]
    fn rows_theme() {
        let mut d = Device::new("rows");
        d.handle(Input::Home { w: 1280, h: 720 });
        d.keys(&[Key::Previous]);
        d.has("tab=Theme");
        d.keys(&[Key::Select]);
        d.has("theme=Rows");
        // It is remembered, and nothing is needed to have every row read.
        d.app = App::new(d.root.clone());
        d.handle(Input::Home { w: 1280, h: 720 });
        d.has("theme=Rows");
        d.has("tab=SNES focus=Rows query= games=12 game=Game 00");
        d.keys(&[Key::Right, Key::Right, Key::Down]);
        d.has("tab=Nintendo 64 focus=Rows query= games=1 game=Racer");
        d.keys(&[Key::Up]);
        d.has("tab=SNES focus=Rows query= games=12 game=Game 02");
        d.keys(&[Key::Mark]);
        d.has("game=Game 02");
        d.keys(&[Key::Next]);
        d.has("game=Game 11");
        d.keys(&[Key::Previous]);
        d.has("game=Game 00");
        d.keys(&[Key::Up]);
        d.has("tab=Favourites focus=Rows query= games=1 game=Game 02");
        // The last row has the tools, and B comes back from them.
        d.keys(&[Key::Down, Key::Down, Key::Down]);
        d.has("tab=Search focus=Rows");
        assert_eq!(d.keys(&[Key::Down]), []);
        d.keys(&[Key::Select]);
        d.has("tab=Search focus=Letters");
        d.keys(&[Key::Select, Key::Back, Key::Back]);
        d.has("tab=Search focus=Rows query= ");
        assert!(d.keys(&[Key::Right]).contains(&Effect::Web(None)));
        assert_eq!(d.keys(&[Key::Select]).len(), 1);
        assert_eq!(d.keys(&[Key::Select]), [Effect::Web(Some(true))]);
        d.keys(&[Key::Back, Key::Up]);
        d.has("tab=Nintendo 64 focus=Rows");
        assert!(matches!(d.keys(&[Key::Select])[..], [Effect::Screen(_), .., Effect::Load(_)]));
        // From a game it opens on that game, and B goes back to the pause menu.
        d.pause();
        d.keys(&[Key::Down, Key::Select]);
        d.has("tab=SNES focus=Rows query= games=12 game=Game 01");
        d.keys(&[Key::Back]);
        d.has("view=Pause");
    }

    #[test]
    fn games_that_nothing_knows_are_one_more_letter() {
        let mut d = Device::new("unknown");
        fs::write(d.root.join("mistry/theme"), "rows").unwrap();
        // A folder does as well as a zip here.
        fs::create_dir_all(d.root.join("games/SNES/Others.zip")).unwrap();
        for name in ["Others.zip/A demo", "Others.zip/B demo", "Zelda"] {
            fs::write(d.root.join(format!("games/SNES/{name}.sfc")), b"x").unwrap();
        }
        d.app = App::new(d.root.clone());
        d.handle(Input::Home { w: 1280, h: 720 });
        d.keys(&[Key::Next]);
        d.has("games=15 game=Zelda");
        d.keys(&[Key::Next]);
        d.has("game=A demo");
        d.keys(&[Key::Next]);
        d.has("game=B demo");
        d.keys(&[Key::Previous]);
        d.has("game=A demo");
        d.keys(&[Key::Previous]);
        d.has("game=Zelda");
    }

    #[test]
    fn rows_slide_to_the_next_one() {
        let mut d = Device::new("slide");
        fs::write(d.root.join("mistry/theme"), "rows").unwrap();
        d.app = App::new(d.root.clone());
        assert!(matches!(d.handle(Input::Home { w: 1280, h: 1024 })[0], Effect::Screen(_)));
        let step = Layout::new(1280, 1024).step();
        for _ in 0..9 {
            d.keys(&[Key::Up]);
        }
        assert!(d.keys(&[Key::Down]).contains(&Effect::Slide(step)));
        assert!(d.keys(&[Key::Up]).contains(&Effect::Slide(-step)));
        while !d.app.describe().contains("tab=SNES") {
            d.keys(&[Key::Down]);
        }
        assert!(matches!(d.keys(&[Key::Right])[0], Effect::Screen(_)), "along a row nothing slides");
        // The tools are all in the same row.
        d.keys(&[Key::Down; 9]);
        d.has("tab=Search");
        assert!(matches!(d.keys(&[Key::Right])[0], Effect::Screen(_)));
    }

    #[test]
    fn versions_are_one_game_and_can_be_chosen() {
        let mut d = Device::new("versions");
        for name in ["Zelda (USA)", "Zelda (Europe)", "Zelda (Japan)"] {
            fs::write(d.root.join(format!("games/SNES/{name}.sfc")), b"x").unwrap();
        }
        d.handle(Input::Home { w: 1280, h: 720 });
        d.keys(&[Key::Down, Key::Down, Key::Down, Key::Right, Key::Right]);
        d.has("games=13 game=Zelda (Europe)");
        assert!(matches!(d.keys(&[Key::Versions])[..], [Effect::Screen(_)]));
        d.has("focus=Games version=1");
        d.keys(&[Key::Up, Key::Back]);
        d.has("focus=Games query= games=13 game=Zelda (Europe)");
        d.keys(&[Key::Versions, Key::Versions]);
        d.has("focus=Games query= games=13 game=Zelda (Europe)");
        d.keys(&[Key::Versions, Key::Down]);
        d.has("version=2");
        assert!(matches!(d.keys(&[Key::Select])[..], [Effect::Screen(_), .., Effect::Load(_)]));
        assert_eq!(List::Recent.read(&d.root)[0].title, "Zelda (USA)");

        // That one is the recent game, and the one offered next time.
        d.handle(Input::Home { w: 1280, h: 720 });
        d.has("tab=Recent focus=Games query= games=1 game=Zelda (USA)");
        d.keys(&[Key::Versions]);
        d.has("version=2");
        d.keys(&[Key::Back]);
        assert!(matches!(d.keys(&[Key::Select])[..], [Effect::Screen(_), .., Effect::Load(_)]));
        assert_eq!(List::Recent.read(&d.root)[0].title, "Zelda (USA)");
        d.handle(Input::Home { w: 1280, h: 720 });
        d.keys(&[Key::Next, Key::Versions]);
        d.has("focus=Games query= games=13 game=Game 00 (USA)");
        d.keys(&[Key::Down, Key::Down, Key::Down, Key::Right, Key::Right]);
        d.keys(&[Key::Mark, Key::Versions]);
        d.has("version=2 query= games=13 game=Zelda (Europe)");
        assert_eq!(d.keys(&[Key::Menu]), [Effect::Classic]);
        // One mark for all of them, whichever it was put on.
        assert_eq!(List::Favourites.read(&d.root)[0].title, "Zelda (Europe)");
        fs::write(d.root.join("mistry/favourites"), "SNES\tZelda (Japan)\tZelda (Japan).sfc\n").unwrap();
        d.handle(Input::Home { w: 1280, h: 720 });
        d.keys(&[Key::Next, Key::Next]);
        d.keys(&[Key::Down, Key::Down, Key::Down, Key::Right, Key::Right]);
        d.has("tab=SNES");
        assert!(d.app.starred().iter().any(|g| g.title == "Zelda (Europe)"));
        d.keys(&[Key::Mark]);
        assert!(List::Favourites.read(&d.root).is_empty());

        // Without choosing, the main one starts.
        assert!(matches!(d.keys(&[Key::Select])[..], [Effect::Screen(_), .., Effect::Load(_)]));
        assert_eq!(List::Recent.read(&d.root)[0].title, "Zelda (Europe)");

        // A game in progress is found by the title of any version.
        let states = String::new();
        let title = "Zelda (Japan)".into();
        d.handle(Input::Pause { core: "SNES".into(), title, w: 1280, h: 720, states, frame: None });
        d.keys(&[Key::Down, Key::Select]);
        d.has("game=Zelda (Europe)");
    }

    #[test]
    fn a_game_that_starts_is_shown_until_it_was_read() {
        let mut d = Device::new("loading");
        let loading = || Input::Loading { w: 1920, h: 1080 };
        d.handle(Input::Home { w: 1280, h: 720 });
        assert!(matches!(d.handle(loading())[..], [Effect::Close]), "nothing was chosen");

        d.handle(Input::Home { w: 1280, h: 720 });
        let effects = d.keys(&[Key::Select]);
        let [Effect::Screen(_), Effect::LoadCover { id, .. }, Effect::Load(_)] = &effects[..] else {
            panic!("{effects:?}");
        };
        d.has("view=Closed");
        // The main program starts again with the core, and another size of screen.
        assert!(d.handle(Input::Cover(id.clone(), Some(Image::new(300, 200, 0xFF336699)))).is_empty());
        d.handle(Input::Closed);
        assert!(d.handle(Input::Progress(Some(5))).is_empty(), "too early");
        assert!(matches!(d.handle(loading())[..], [Effect::Screen(_), Effect::LoadCover { .. }]));
        d.has("view=Loading at=Waiting(0) of=Game 00 (USA)");
        for (done, at) in [(None, "Waiting(1)"), (Some(40), "Reading(40)"), (None, "Reading(40)")] {
            d.handle(Input::Progress(done));
            d.has(at);
        }
        let Effect::Screen(damage) = &d.handle(Input::Progress(Some(60)))[0] else { panic!() };
        assert!(damage.iter().all(|r| r.h < 20), "only the bar: {damage:?}");
        assert!(matches!(
            d.handle(Input::Cover(id.clone(), Some(Image::new(300, 200, 0xFF336699))))[..],
            [Effect::Screen(_)]
        ));
        assert!(d.handle(Input::Key(Key::Select)).is_empty());
        d.handle(Input::Closed);
        assert!(matches!(d.handle(loading())[..], [Effect::Close]), "it started already");
    }

    #[test]
    fn a_patch_is_one_more_way_to_play() {
        let mut d = Device::new("patch");
        let made = d.root.join("made");
        fs::create_dir(&made).unwrap();
        let mut zip = crate::zip::Writer::new(Vec::new());
        for name in ["Zelda (USA).sfc", "Zelda (Europe).sfc"] {
            zip.add(name, &crate::zip::Packed::plain(name.into())).unwrap();
        }
        fs::write(d.root.join("games/SNES/Originals.zip"), zip.finish(b"").unwrap()).unwrap();
        let game = Game {
            system: library::system("SNES").unwrap(),
            title: "Zelda (USA)".into(),
            path: "Originals.zip/Zelda (USA).sfc".into(),
        };
        let before = game.read(&d.root).unwrap();
        let place = crate::patch::place(&d.root, game.system, crate::zip::crc_of(&before), "Blue & Red.ips");
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(&place, crate::patch::tests::ips_of(&[(0, b"new")])).unwrap();
        d.handle(Input::Home { w: 1280, h: 720 });
        d.keys(&[Key::Down, Key::Down, Key::Down, Key::Right, Key::Right]);
        let titles = |d: &Device| d.app.versions().0.iter().map(Choice::title).collect::<Vec<_>>();
        let all = titles(&d);
        assert!(all.contains(&"Zelda (USA)".into()) && all.contains(&"Zelda (USA) + Blue & Red".into()), "{all:?}");

        // Only when it is chosen, and then it is what starts.
        let root = d.root.clone();
        let started = |effects: Vec<Effect>| match &effects[..] {
            [.., Effect::Load(choice)] => fs::read_to_string(choice.launcher(&root, &made).unwrap()).unwrap(),
            other => panic!("{other:?}"),
        };
        assert!(!started(d.keys(&[Key::Select])).contains("Blue"));
        d.handle(Input::Home { w: 1280, h: 720 });
        d.keys(&[Key::Versions]);
        let (from, to) = (d.app.version.unwrap(), all.iter().position(|title| title.ends_with("Red")).unwrap());
        d.keys(&vec![Key::Down; (to + all.len() - from) % all.len()]);
        let mgl = started(d.keys(&[Key::Select]));
        let made = made.join("mistry-patched/Zelda (USA) + Blue & Red.sfc");
        assert!(mgl.contains(&made.to_string_lossy().replace('&', "&amp;")), "{mgl}");
        let after = fs::read(&made).unwrap();
        assert_eq!((&after[..3], &after[3..]), (&b"new"[..], &before[3..]));
        assert_eq!(game.read(&d.root).unwrap(), before);
        fs::remove_dir_all(made.parent().unwrap()).unwrap();

        // What is kept is the game, and it is found from inside the patched one.
        assert_eq!(List::Recent.read(&d.root)[0], game);
        let title = "Zelda (USA) + Blue & Red".into();
        d.handle(Input::Pause { core: "SNES".into(), title, w: 1280, h: 720, states: String::new(), frame: None });
        d.keys(&[Key::Down, Key::Select]);
        d.has("game=Zelda");

        // With a broken one, back to the list.
        fs::write(&place, b"PATCH").unwrap();
        let broken = d.app.versions().0.swap_remove(to);
        assert!(broken.launcher(&d.root, &d.root).is_err());
        d.app.launch(Some(broken));
        d.has("view=Closed");
        assert!(matches!(d.handle(Input::NotMade)[..], [Effect::Screen(_), ..]));
        d.has("view=Library");
        assert!(matches!(d.handle(Input::Loading { w: 1280, h: 720 })[..], [Effect::Close]));
    }

    #[test]
    fn a_cover_redraws_only_its_cell() {
        let mut d = Device::new("cover");
        d.pause();
        d.keys(&[Key::Down, Key::Select]);
        let id = ("SNES", "Game 03 (USA)".to_string());
        match &d.app.handle(Input::Cover(id, Some(Image::new(200, 140, 0xFFFF0000))))[..] {
            [Effect::Screen(damage)] => {
                assert!(damage.iter().all(|r| r.w < 300 && r.h < 300), "{damage:?}")
            }
            other => panic!("{other:?}"),
        }
    }
}
