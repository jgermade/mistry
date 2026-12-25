//! State and behaviour. Knows nothing about sockets or memory maps: inputs go
//! in, effects come out.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use crate::canvas::{Image, Rect};
use crate::library::{self, Game, System};
use crate::scene::Compositor;
use crate::views::library::{Grid, Library};
use crate::views::pause::{self, Osd, Pause};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    Menu,
}

pub enum Input {
    /// The menu button was pressed during a game. `frame` is what was on screen.
    Pause {
        core: String,
        title: String,
        w: i32,
        h: i32,
        states: bool,
        frame: Option<Image>,
    },
    Home {
        w: i32,
        h: i32,
    },
    Key(Key),
    Cover(CoverId, Option<Image>),
    /// The main program closed the screen on its own.
    Closed,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Copy these parts of the canvas and show the framebuffer.
    Screen(Vec<Rect>),
    Osd(Osd),
    Close,
    Classic,
    Exit,
    Load(PathBuf),
    SaveState,
    LoadState,
    LoadCover {
        id: CoverId,
        path: PathBuf,
        w: i32,
        h: i32,
    },
}

pub type CoverId = (&'static str, String);

#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Closed,
    Pause,
    Library,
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

/// Covers kept in memory; past this, everything is dropped and loaded again.
const COVER_LIMIT: usize = 150;

pub struct App {
    root: PathBuf,
    view: View,
    /// Home has no game to go back to.
    home: bool,
    style: Style,
    core: String,
    title: String,
    size: (i32, i32),
    items: Vec<(Action, &'static str)>,
    item: usize,
    frame: Option<Arc<Image>>,
    raw_frame: Option<Image>,
    compositor: Option<Compositor>,
    tabs: Vec<(String, Option<&'static System>)>,
    tab: usize,
    on_tabs: bool,
    games: Vec<Game>,
    game: usize,
    covers: HashMap<CoverId, Option<Arc<Image>>>,
    on_screen: bool,
}

impl App {
    pub fn new(root: PathBuf) -> App {
        let style = match fs::read_to_string(root.join("mistry/pause_style")) {
            Ok(s) if s.trim() == "full" => Style::Full,
            _ => Style::Osd,
        };
        App {
            root,
            view: View::Closed,
            home: false,
            style,
            core: String::new(),
            title: String::new(),
            size: (0, 0),
            items: Vec::new(),
            item: 0,
            frame: None,
            raw_frame: None,
            compositor: None,
            tabs: Vec::new(),
            tab: 0,
            on_tabs: false,
            games: Vec::new(),
            game: 0,
            covers: HashMap::new(),
            on_screen: false,
        }
    }

    pub fn canvas(&self) -> Option<&Image> {
        self.compositor.as_ref().map(|c| &c.canvas)
    }

    /// One line for the device tests.
    pub fn describe(&self) -> String {
        format!(
            "view={:?} style={} item={} tab={} game={} screen={}",
            self.view,
            if self.style == Style::Osd { "osd" } else { "full" },
            self.items.get(self.item).map_or("", |i| i.1),
            self.tabs.get(self.tab).map_or("", |t| t.0.as_str()),
            self.games.get(self.game).map_or("", |g| g.title.as_str()),
            self.on_screen
        )
    }

    pub fn handle(&mut self, input: Input) -> Vec<Effect> {
        match input {
            Input::Pause { core, title, w, h, states, frame } => {
                self.reset((w, h), false);
                (self.core, self.title, self.raw_frame) = (core, title, frame);
                self.items = vec![(Action::Continue, "CONTINUE")];
                if states {
                    self.items.extend([(Action::SaveState, "SAVE STATE"), (Action::LoadState, "LOAD STATE")]);
                }
                self.items.extend([
                    (Action::Games, "CHANGE GAME"),
                    (Action::Style, ""),
                    (Action::Classic, "CLASSIC MENU"),
                    (Action::Exit, "EXIT GAME"),
                ]);
                self.item = 0;
                self.view = View::Pause;
                self.show()
            }
            Input::Home { w, h } => {
                self.reset((w, h), true);
                self.core.clear();
                self.title.clear();
                self.raw_frame = None;
                self.open_library()
            }
            Input::Closed => {
                self.view = View::Closed;
                self.on_screen = false;
                Vec::new()
            }
            Input::Cover(id, image) => {
                self.covers.insert(id, image.map(Arc::new));
                if self.view == View::Library {
                    self.show()
                } else {
                    Vec::new()
                }
            }
            Input::Key(key) => match self.view {
                View::Closed => Vec::new(),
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
        match key {
            Key::Up => self.item = (self.item + n - 1) % n,
            Key::Down => self.item = (self.item + 1) % n,
            Key::Back | Key::Menu => return self.close(Effect::Close),
            Key::Left | Key::Right if self.items[self.item].0 != Action::Style => return Vec::new(),
            Key::Left | Key::Right | Key::Select => match self.items[self.item].0 {
                Action::Continue => return self.close(Effect::Close),
                Action::SaveState => return self.close(Effect::SaveState),
                Action::LoadState => return self.close(Effect::LoadState),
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

    fn open_library(&mut self) -> Vec<Effect> {
        self.view = View::Library;
        self.tabs = library::SYSTEMS
            .iter()
            .filter(|s| !library::scan(&self.root, s).is_empty())
            .map(|s| (s.id.to_uppercase(), Some(s)))
            .collect();
        if !library::recents(&self.root).is_empty() {
            self.tabs.insert(0, ("RECENT".into(), None));
        }
        let current = library::system(&self.core);
        self.tab = self.tabs.iter().position(|t| current.is_some() && t.1 == current).unwrap_or(0);
        self.on_tabs = false;
        self.load_tab();
        self.game = self.games.iter().position(|g| g.title == self.title).unwrap_or(0);
        self.show()
    }

    fn load_tab(&mut self) {
        self.game = 0;
        self.games = match self.tabs.get(self.tab) {
            Some((_, Some(system))) => library::scan(&self.root, system),
            Some((_, None)) => library::recents(&self.root),
            None => Vec::new(),
        };
        if self.games.is_empty() {
            self.on_tabs = true;
        }
    }

    fn library_key(&mut self, key: Key) -> Vec<Effect> {
        let columns = Grid::new(self.size.0, self.size.1).columns;
        let last = self.games.len().saturating_sub(1);
        match key {
            Key::Menu if self.home => return self.close(Effect::Classic),
            Key::Menu => return self.close(Effect::Close),
            Key::Back if !self.home => {
                self.view = View::Pause;
                return self.show();
            }
            Key::Back => self.on_tabs = true,
            Key::Left | Key::Right if self.on_tabs => {
                let tab = if key == Key::Left {
                    self.tab.saturating_sub(1)
                } else {
                    (self.tab + 1).min(self.tabs.len().saturating_sub(1))
                };
                if tab != self.tab {
                    self.tab = tab;
                    self.load_tab();
                }
            }
            Key::Down | Key::Select if self.on_tabs => self.on_tabs = self.games.is_empty(),
            Key::Up if self.on_tabs => {}
            Key::Left => self.game = self.game.saturating_sub(1),
            Key::Right => self.game = (self.game + 1).min(last),
            Key::Up if self.game < columns => self.on_tabs = true,
            Key::Up => self.game -= columns,
            Key::Down if self.game / columns < last / columns => self.game = (self.game + columns).min(last),
            Key::Down => {}
            Key::Select => {
                let game = self.games[self.game].clone();
                let mgl = std::env::temp_dir().join("mistry.mgl");
                if let Err(e) = fs::write(&mgl, game.mgl()) {
                    eprintln!("cannot write {}: {e}", mgl.display());
                    return Vec::new();
                }
                if let Err(e) = library::remember(&self.root, &game) {
                    eprintln!("cannot save the recent games: {e}");
                }
                return self.close(Effect::Load(mgl));
            }
        }
        self.show()
    }

    fn style_label(&self) -> &'static str {
        if self.style == Style::Osd {
            "STYLE: OSD"
        } else {
            "STYLE: FULL"
        }
    }

    fn show(&mut self) -> Vec<Effect> {
        let label = self.style_label();
        if let Some(item) = self.items.iter_mut().find(|i| i.0 == Action::Style) {
            item.1 = label;
        }
        let (w, h) = self.size;
        let mut effects = Vec::new();
        let nodes = if self.view == View::Pause {
            let labels: Vec<&str> = self.items.iter().map(|i| i.1).collect();
            let view = Pause { title: &self.title, core: &self.core, items: &labels, selected: self.item };
            if self.style == Style::Osd {
                self.on_screen = false;
                return vec![Effect::Osd(pause::osd(&view))];
            }
            if self.frame.is_none() {
                let r = pause::frame_rect(w, h);
                self.frame = self.raw_frame.as_ref().map(|f| Arc::new(f.scaled_nearest(r.w, r.h)));
            }
            pause::full(&view, w, h, self.frame.as_ref())
        } else {
            self.want_covers(&mut effects);
            let heading = if self.home { "MISTRY" } else { "CHANGE GAME" };
            let tabs: Vec<String> = self.tabs.iter().map(|t| t.0.clone()).collect();
            let view = Library {
                heading,
                tabs: &tabs,
                tab: self.tab,
                on_tabs: self.on_tabs,
                games: &self.games,
                selected: self.game,
            };
            crate::views::library::nodes(&view, w, h, |g| self.covers.get(&cover_id(g)).cloned().flatten())
        };

        let raw = &self.raw_frame;
        let compositor = self.compositor.get_or_insert_with(|| Compositor::new(backdrop(raw.as_ref(), w, h)));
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

    /// Asks for the covers of the visible games that were never asked for.
    fn want_covers(&mut self, effects: &mut Vec<Effect>) {
        let grid = Grid::new(self.size.0, self.size.1);
        let (w, h) = grid.cover_size();
        if self.covers.len() > COVER_LIMIT {
            self.covers.clear();
        }
        for game in self.games.iter().skip(grid.first(self.game)).take(grid.columns * grid.rows) {
            let id = cover_id(game);
            if !self.covers.contains_key(&id) {
                self.covers.insert(id.clone(), None);
                effects.push(Effect::LoadCover { id, path: library::cover_path(&self.root, game), w, h });
            }
        }
    }
}

fn cover_id(game: &Game) -> CoverId {
    (game.system.id, game.title.clone())
}

fn backdrop(frame: Option<&Image>, w: i32, h: i32) -> Image {
    if let Some(frame) = frame {
        return frame.as_backdrop(w, h);
    }
    // Dusk gradient with scanlines, for Home.
    let mut out = Image::new(w, h, 0xFF00_0000);
    for y in 0..h {
        let t = (y * 255 / h.max(1)) as u32;
        let (r, g, b) = (10 + t * 38 / 255, 12 + t * 10 / 255, 26 + t * 40 / 255);
        let shade = if y / 2 % 2 == 1 { 3 } else { 4 };
        let [r, g, b] = [r, g, b].map(|c| c * shade / 4);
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

        fn pause(&mut self) -> Vec<Effect> {
            self.app.handle(Input::Pause {
                core: "SNES".into(),
                title: "Game 01 (USA)".into(),
                w: 1280,
                h: 720,
                states: false,
                frame: Some(Image::new(256, 224, 0xFF808080)),
            })
        }

        fn keys(&mut self, keys: &[Key]) -> Vec<Effect> {
            keys.iter().map(|&k| self.app.handle(Input::Key(k))).last().unwrap()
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
    fn library_launches_and_remembers() {
        let mut d = Device::new("library");
        d.pause();
        let opened = d.keys(&[Key::Down, Key::Select]);
        assert!(matches!(opened[0], Effect::Screen(_)));
        assert!(opened.iter().any(|e| matches!(e, Effect::LoadCover { .. })));
        assert!(d.app.describe().contains("tab=SNES game=Game 01"), "{}", d.app.describe());
        d.keys(&[Key::Down]);
        assert!(d.app.describe().contains("game=Game 06"));
        d.keys(&[Key::Up, Key::Up, Key::Left]);
        assert!(d.app.describe().contains("tab=N64 game=Racer") || d.app.describe().contains("tab=SNES"));
        d.keys(&[Key::Down]);
        match &d.keys(&[Key::Select])[..] {
            [Effect::Load(path)] => assert!(fs::read_to_string(path).unwrap().contains("<rbf>_Console/")),
            other => panic!("{other:?}"),
        }
        assert_eq!(library::recents(&d.root).len(), 1);
    }

    #[test]
    fn home_goes_back_to_the_classic_menu_only_on_request() {
        let mut d = Device::new("home");
        assert!(matches!(d.app.handle(Input::Home { w: 1280, h: 1024 })[0], Effect::Screen(_)));
        assert!(!d.keys(&[Key::Back]).contains(&Effect::Close));
        assert_eq!(d.keys(&[Key::Menu]), [Effect::Classic]);
    }

    #[test]
    fn a_cover_redraws_only_its_cell() {
        let mut d = Device::new("cover");
        d.pause();
        d.keys(&[Key::Down, Key::Select]);
        let id = ("SNES", "Game 03 (USA)".to_string());
        match &d.app.handle(Input::Cover(id, Some(Image::new(200, 140, 0xFFFF0000))))[..] {
            [Effect::Screen(damage)] => {
                assert!(damage.len() == 1 && damage[0].w < 300 && damage[0].h < 300, "{damage:?}")
            }
            other => panic!("{other:?}"),
        }
    }
}
