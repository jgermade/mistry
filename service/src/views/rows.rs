//! The "Rows" theme: one row of covers per system. What is known about the chosen game
//! opens between its row and the next one.

use std::sync::Arc;

use super::library::{star, tile};
use super::*;
use crate::canvas::Image;
use crate::library::{Facts, Game, System};

/// Over the rows that are not the chosen one.
const DIM: u32 = 0x9010_0E1C;

/// Where things go, for a screen size.
pub struct Layout {
    pub margin: i32,
    /// Label of the chosen row.
    pub top: i32,
    label: i32,
    cover_h: i32,
    details_h: i32,
    pad: i32,
}

impl Layout {
    pub fn new(w: i32, h: i32) -> Layout {
        let m = metrics(h);
        let cover_h = h * 22 / 100;
        Layout {
            margin: w / 24,
            top: h / 11 + m.pad,
            label: font(m.base).line + m.pad / 2,
            cover_h,
            details_h: h * 27 / 100,
            pad: m.pad,
        }
    }

    fn strip(&self) -> i32 {
        self.top + self.label
    }

    fn details(&self) -> i32 {
        self.strip() + self.cover_h + self.pad
    }

    /// Top of the label of the row `n` places below the chosen one.
    fn below(&self, n: i32) -> i32 {
        self.details() + self.details_h + self.pad + (n - 1) * (self.label + self.cover_h + self.pad)
    }

    /// From the chosen row to the next one.
    pub fn step(&self) -> i32 {
        self.below(1) - self.top
    }

    /// How many of the rows below are on screen, at least in part.
    pub fn rows_below(&self, h: i32) -> usize {
        (1..).take_while(|n| self.below(*n) + self.label < h).count()
    }

    /// Space for a cover: as wide as the boxes of its system. `None` is for rows of any system.
    pub fn cover(&self, system: Option<&System>) -> (i32, i32) {
        let width = match system.map_or("", |s| s.id) {
            "" | "_Arcade" | "SNES" | "N64" => self.cover_h * 4 / 3,
            "GBA" | "GAMEBOY" | "GBC" | "PSX" | "MegaCD" | "Saturn" | "TGFX16-CD" => self.cover_h,
            _ => self.cover_h * 3 / 4,
        };
        (width, self.cover_h)
    }

    /// Games of a row on screen: one that peeks out on the left, then the chosen one and the next.
    pub fn visible(&self, w: i32, chosen: usize, system: Option<&System>) -> std::ops::Range<usize> {
        let cell = self.cover(system).0 + self.pad;
        chosen.saturating_sub(1)..chosen + ((w - self.margin) / cell + 1) as usize
    }

    /// The picture of a save state in the details.
    pub fn state_size(&self, w: i32, h: i32) -> (i32, i32) {
        let height = self.details_h - 2 * self.pad - font(metrics(h).small).line;
        let width = (height * 4 / 3).min((w / 2 - self.margin) / 4 - self.pad / 2);
        (width, width * 3 / 4)
    }
}

pub enum Strip<'a> {
    /// `empty` is what to say without games.
    Games { games: &'a [Game], empty: &'a str },
    /// Things to open, with a line about each.
    Tools(&'a [(&'a str, String)]),
}

pub struct RowView<'a> {
    pub label: &'a str,
    pub strip: Strip<'a>,
    pub chosen: usize,
    /// Whose games they are, when all are of the same one.
    pub system: Option<&'a System>,
}

pub struct State {
    pub slot: usize,
    pub when: String,
    pub picture: Option<Arc<Image>>,
}

pub struct Rows<'a> {
    /// The one before the chosen, if any, the chosen, and the ones below.
    pub before: Option<RowView<'a>>,
    pub row: RowView<'a>,
    pub below: Vec<RowView<'a>>,
    pub states: Vec<State>,
    /// About the chosen game.
    pub facts: Facts,
    /// How many versions of it there are.
    pub versions: usize,
    pub favourites: &'a [Game],
    pub home: bool,
}

/// What the name of a game says besides its title: region, revision, languages.
fn tags(title: &str) -> Vec<&str> {
    let inside = title.split(['(', '[']).skip(1).filter_map(|part| part.split([')', ']']).next());
    inside.map(str::trim).filter(|tag| !tag.is_empty() && *tag != "!").take(4).collect()
}

pub fn nodes(v: &Rows, w: i32, h: i32, cover: impl Fn(&Game) -> Option<Arc<Image>>) -> Vec<Node> {
    let (m, l) = (metrics(h), Layout::new(w, h));
    let mut out = Vec::new();
    match &v.before {
        Some(row) => {
            let y = l.top - l.pad - l.cover_h;
            strip(&mut out, row, y, false, v, &l, (w, h), &cover);
        }
        None => out.push(Node::text(l.margin, m.pad, m.title, WHITE, if v.home { "Mistry" } else { "Change game" })),
    }

    let label = |out: &mut Vec<Node>, row: &RowView, y: i32, colour: u32| {
        out.push(Node::text(l.margin, y, m.base, colour, row.label));
        if let Strip::Games { games, .. } = row.strip {
            if !games.is_empty() {
                let place = format!("{} / {}", row.chosen + 1, games.len());
                let x = w - l.margin - font(m.small).width(&place);
                out.push(Node::text(x, y + (font(m.base).line - font(m.small).line) / 2, m.small, GREY, place));
            }
        }
    };
    label(&mut out, &v.row, l.top, WHITE);
    strip(&mut out, &v.row, l.strip(), true, v, &l, (w, h), &cover);
    details(&mut out, v, &l, w, h);

    for (row, n) in v.below.iter().zip(1..) {
        let y = l.below(n);
        label(&mut out, row, y, GREY);
        strip(&mut out, row, y + l.label, false, v, &l, (w, h), &cover);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn strip(
    out: &mut Vec<Node>,
    row: &RowView,
    y: i32,
    on: bool,
    v: &Rows,
    l: &Layout,
    (w, h): (i32, i32),
    cover: &impl Fn(&Game) -> Option<Arc<Image>>,
) {
    let m = metrics(h);
    let (cw, ch) = l.cover(row.system);
    let cell = |i: usize| l.margin + (i as i32 - row.chosen as i32) * (cw + l.pad);
    match row.strip {
        Strip::Games { games: [], empty } => {
            out.push(Node::text(l.margin, y + (ch - font(m.base).line) / 2, m.base, GREY, empty));
        }
        Strip::Games { games, .. } => {
            let visible = l.visible(w, row.chosen, row.system);
            for (i, game) in games.iter().enumerate().take(visible.end).skip(visible.start) {
                let image = cover(game);
                let (iw, ih) = image.as_ref().map_or((cw, ch), |i| (i.w, i.h));
                let r = Rect::new(cell(i) + (cw - iw) / 2, y + (ch - ih) / 2, iw, ih);
                match image {
                    Some(image) => out.push(Node::Picture { x: r.x, y: r.y, image }),
                    None => tile(out, game, r, &m, row.system.is_none()),
                }
                if on && i == row.chosen {
                    frame(out, r, 5, YELLOW);
                }
                if !on {
                    out.push(Node::Fill(r, DIM));
                }
                if v.favourites.contains(game) {
                    let scale = if h >= 1000 { 3 } else { 2 };
                    let size = 9 * scale + 10;
                    out.push(Node::Fill(Rect::new(r.x + r.w - size, r.y, size, size), HOLE));
                    star(out, r.x + r.w - size + 5, r.y + 5, scale, YELLOW);
                }
            }
        }
        Strip::Tools(tools) => {
            // They are few: they stay in place and the frame moves.
            for (i, (name, _)) in tools.iter().enumerate() {
                let r = Rect::new(l.margin + i as i32 * (cw + l.pad), y, cw, ch);
                out.push(Node::Fill(r, HOLE));
                let (x, y) = (r.x + cw / 2, y + (ch - font(m.base).line) / 2);
                out.push(Node::centred(x, y, m.base, WHITE, *name));
                if on && i == row.chosen {
                    frame(out, r, 5, YELLOW);
                } else {
                    frame(out, r, 1, EDGE);
                }
            }
        }
    }
}

fn details(out: &mut Vec<Node>, v: &Rows, l: &Layout, w: i32, h: i32) {
    let m = metrics(h);
    let (title, base, small) = (font(m.title), font(m.base), font(m.small));
    let panel = Rect::new(0, l.details(), w, l.details_h);
    out.push(Node::Fill(panel, HOLE));
    let bottom = panel.y + panel.h - m.pad / 2 - small.line;
    let mut keys: Vec<(&str, &str)> = Vec::new();
    let mut accent = BLUE;
    let mut y = panel.y + m.pad / 2;
    match &v.row.strip {
        Strip::Tools(tools) => {
            let (name, about) = &tools[v.row.chosen];
            accent = SOFT;
            out.push(Node::text(l.margin, y, m.title, WHITE, *name));
            y += title.line + m.pad / 4;
            for line in base.wrap(about, w - 2 * l.margin, 2) {
                out.push(Node::text(l.margin, y, m.base, SOFT, line));
                y += base.line;
            }
            keys.push(("A", "open"));
        }
        Strip::Games { games, .. } => {
            if let Some(game) = games.get(v.row.chosen) {
                accent = game.system.colour;
                let (sw, sh) = l.state_size(w, h);
                let step = sw + m.pad / 2;
                let shown = v.states.len() as i32;
                let space = w - 2 * l.margin - shown * step - if shown > 0 { m.pad } else { 0 };
                for line in title.wrap(game.short_title(), space, 2) {
                    out.push(Node::text(l.margin, y, m.title, WHITE, line));
                    y += title.line;
                }
                let mut about = vec![game.system.name];
                let versions = format!("{} versions", v.versions);
                if v.versions > 1 {
                    about.push(&versions);
                } else {
                    about.extend(tags(&game.title));
                }
                let line = small.fit(&about.join("  \u{b7}  "), space);
                y += m.pad / 4;
                out.push(Node::text(l.margin, y, m.small, SOFT, line));
                y += small.line + m.pad / 4;
                let [year, developer, genre, players] = &v.facts;
                let players = match players.as_str() {
                    "" => String::new(),
                    "1" => "1 player".into(),
                    n => format!("1-{n} players"),
                };
                let facts = [year.as_str(), developer, genre, &players];
                let facts: Vec<&str> = facts.into_iter().filter(|f| !f.is_empty()).collect();
                // Two lines of title leave no room for it on some screens.
                if y + small.line <= bottom {
                    let line = small.fit(&facts.join("  \u{b7}  "), space);
                    out.push(Node::text(l.margin, y, m.small, WHITE, line));
                }

                let mut x = w - l.margin - shown * step + m.pad / 2;
                for state in &v.states {
                    let r = Rect::new(x, panel.y + m.pad / 2, sw, sh);
                    match &state.picture {
                        Some(image) => out.push(Node::Picture {
                            x: r.x + (sw - image.w) / 2,
                            y: r.y + (sh - image.h) / 2,
                            image: image.clone(),
                        }),
                        None => {
                            out.push(Node::Fill(r, HOLE));
                            let y = r.y + (sh - small.line) / 2;
                            out.push(Node::centred(r.x + sw / 2, y, m.small, GREY, format!("Slot {}", state.slot + 1)));
                        }
                    }
                    frame(out, r, 1, EDGE);
                    // The day alone when there is no room for the time.
                    let day = state.when.rsplit_once(' ').map_or("", |(day, _)| day);
                    let when = if small.width(&state.when) <= sw { &state.when } else { day };
                    out.push(Node::centred(r.x + sw / 2, r.y + sh + m.pad / 4, m.small, GREY, when));
                    x += step;
                }
                let marked = v.favourites.contains(game);
                keys.extend([
                    ("A", "play"),
                    ("X", if marked { "not favourite" } else { "favourite" }),
                    ("L / R", "letter"),
                ]);
            }
        }
    }
    out.push(Node::Fill(Rect::new(0, panel.y, w, 3), accent));
    // The tip that joins the panel with the chosen cover.
    let cover = l.cover(v.row.system).0;
    let across = if let Strip::Tools(_) = v.row.strip { v.row.chosen as i32 * (cover + l.pad) } else { 0 };
    let (x, size) = (l.margin + across + cover / 2, m.pad / 2);
    for i in 0..size {
        out.push(Node::Fill(Rect::new(x - i, panel.y - size + i, 2 * i + 1, 1), accent));
    }
    if !v.home {
        keys.push(("B", "back"));
    }
    keys.push(("MENU", if v.home { "classic menu" } else { "continue" }));
    let mut x = l.margin;
    for (button, text) in keys {
        out.push(Node::text(x, bottom, m.small, YELLOW, button));
        x += small.width(button) + small.width(" ") + 3;
        out.push(Node::text(x, bottom, m.small, GREY, text));
        x += small.width(text) + m.pad;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits() {
        assert_eq!(tags("Sonic (USA, Europe) (Rev 1) [!]"), ["USA, Europe", "Rev 1"]);
        assert!(tags("Sonic").is_empty());
        for (w, h) in [(1280, 720), (1280, 1024), (1920, 1080), (1920, 1440)] {
            let l = Layout::new(w, h);
            let (m, (sw, sh)) = (metrics(h), l.state_size(w, h));
            assert!(l.rows_below(h) >= 1 && l.below(1) + l.label + l.cover_h / 2 < h, "{w}x{h}: the next row shows");
            assert!(l.visible(w, 0, None).len() >= 4);
            assert!(4 * (sw + m.pad / 2) <= w / 2);
            assert!(m.pad + sh + font(m.small).line <= l.details_h);
            // Two lines of title, one about it and the buttons.
            let text = 2 * font(m.title).line + 2 * font(m.small).line + m.pad * 5 / 4;
            assert!(text <= l.details_h, "{w}x{h}: {text} in {}", l.details_h);
        }
    }
}
