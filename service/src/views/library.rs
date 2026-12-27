//! Systems as tabs and games as a grid of covers. Home and "change game" share it.

use std::sync::Arc;

use super::*;
use crate::canvas::{mix, Image};
use crate::library::Game;

pub struct Grid {
    pub columns: usize,
    pub rows: usize,
    pub left: i32,
    pub top: i32,
    pub cell_w: i32,
    pub cell_h: i32,
}

impl Grid {
    pub fn new(w: i32, h: i32) -> Grid {
        let m = metrics(h);
        let margin = w / 24;
        let columns = if w * 10 / h >= 15 { 5 } else { 4 };
        let top = m.pad + font(m.title).line + m.pad / 2 + tabs_height(h) + m.pad;
        let bottom = h - m.pad - font(m.small).line - m.pad / 2 - font(m.base).line - m.pad / 2;
        let cell_w = (w - 2 * margin) / columns;
        let rows = ((bottom - top) / (cell_w * 3 / 4 + 10)).max(1);
        Grid {
            columns: columns as usize,
            rows: rows as usize,
            left: margin,
            top,
            cell_w,
            cell_h: (bottom - top) / rows,
        }
    }

    /// Space for a cover inside its cell.
    pub fn cover_size(&self) -> (i32, i32) {
        (self.cell_w - 28, self.cell_h - 20)
    }

    /// First visible game when `selected` is.
    pub fn first(&self, selected: usize) -> usize {
        (selected / self.columns + 1).saturating_sub(self.rows) * self.columns
    }
}

/// The space for the lettering of the selected system. The others are smaller.
fn tabs_height(h: i32) -> i32 {
    font(metrics(h).base).line * 2
}

pub struct Library<'a> {
    pub heading: &'a str,
    pub tabs: &'a [Label<'a>],
    pub tab: usize,
    pub on_tabs: bool,
    pub games: &'a [Game],
    pub selected: usize,
    pub favourites: &'a [Game],
    /// How many versions the selected one has.
    pub versions: usize,
    /// The games are of several systems.
    pub mixed: bool,
    /// Shown when there are no games.
    pub empty: &'a str,
    pub home: bool,
}

/// Title, place and tabs: the top of the library and of the search.
pub fn header(v: &Library, w: i32, h: i32) -> Vec<Node> {
    let (m, margin) = (metrics(h), Grid::new(w, h).left);
    let small = font(m.small);
    let mut out = vec![Node::text(margin, m.pad, m.title, WHITE, v.heading)];
    if !v.games.is_empty() {
        let place = format!("{} / {}", v.selected + 1, v.games.len());
        let y = m.pad + (font(m.title).line - small.line) / 2;
        out.push(Node::text(w - margin - small.width(&place), y, m.small, GREY, place));
    }
    // The selected tab stays in the middle, and the others go by, cut at the edges of the screen.
    let high = tabs_height(h);
    let size_of = |i: usize| if i == v.tab { (m.title, high) } else { (m.base, high * 7 / 10) };
    let width = |(i, tab): (usize, &Label)| tab.width(size_of(i).0, size_of(i).1);
    let sizes: Vec<i32> = v.tabs.iter().enumerate().map(width).collect();
    let gap = m.pad * 3 / 2;
    let before: i32 = sizes.iter().take(v.tab).map(|size| size + gap).sum();
    let mut x = (w - sizes.get(v.tab).copied().unwrap_or(0)) / 2 - before;
    let y = m.pad + font(m.title).line + m.pad / 2;
    for (i, (tab, size)) in v.tabs.iter().zip(sizes).enumerate() {
        if x + size > 0 && x < w {
            let on = i == v.tab;
            if on && v.on_tabs {
                out.push(Node::Fill(Rect::new(x - m.pad / 2, y - 3, size + m.pad, high + 6), BLUE));
            }
            let colour = match (on, v.on_tabs) {
                (true, true) => INK,
                (true, false) => YELLOW,
                _ => GREY,
            };
            let (px, own) = size_of(i);
            out.push(tab.node(x, y + (high - own) / 2, px, own, colour));
        }
        x += size + gap;
    }
    out
}

/// Said of the games that nothing knows.
pub const UNKNOWN: &str = "Not identified";

/// Stands for the cover of a game that has none.
pub fn tile(out: &mut Vec<Node>, game: &Game, r: Rect, m: &Metrics, mixed: bool) {
    let small = font(m.small);
    let colour = game.system.colour;
    let band = if mixed { small.line + 6 } else { 6 };
    out.push(Node::Fill(r, colour));
    out.push(Node::Fill(Rect::new(r.x, r.y + r.h - band, r.w, band), mix(colour, 0, 110)));
    if mixed {
        let name = small.fit(game.system.name, r.w - 12);
        out.push(Node::centred(r.x + r.w / 2, r.y + r.h - band + 3, m.small, WHITE, name));
    }
    let lines = small.wrap(&game.name(), r.w - 20, ((r.h - band) / small.line).clamp(1, 4) as usize);
    let top = r.y + (r.h - band - lines.len() as i32 * small.line) / 2;
    for (l, line) in lines.into_iter().enumerate() {
        out.push(Node::centred(r.x + r.w / 2, top + l as i32 * small.line, m.small, WHITE, line));
    }
}

/// A star, drawn with rows of pixels because the font has none.
pub fn star(out: &mut Vec<Node>, x: i32, y: i32, scale: i32, colour: u32) {
    const ROWS: [(i32, i32); 9] = [(4, 1), (4, 1), (3, 3), (0, 9), (1, 7), (2, 5), (2, 5), (1, 7), (1, 2)];
    for (i, (from, width)) in ROWS.into_iter().enumerate() {
        out.push(Node::Fill(Rect::new(x + from * scale, y + i as i32 * scale, width * scale, scale), colour));
    }
    out.push(Node::Fill(Rect::new(x + 6 * scale, y + 8 * scale, 2 * scale, scale), colour));
}

pub fn nodes(v: &Library, w: i32, h: i32, cover: impl Fn(&Game) -> Option<Arc<Image>>) -> Vec<Node> {
    let (m, grid) = (metrics(h), Grid::new(w, h));
    let (base, small) = (font(m.base), font(m.small));
    let margin = grid.left;
    let mut out = header(v, w, h);

    let (cw, ch) = grid.cover_size();
    let first = grid.first(v.selected);
    for (i, game) in v.games.iter().enumerate().skip(first).take(grid.columns * grid.rows) {
        let (col, row) = ((i - first) % grid.columns, (i - first) / grid.columns);
        let x = grid.left + col as i32 * grid.cell_w + 14;
        let y = grid.top + row as i32 * grid.cell_h + 10;
        let on = i == v.selected && !v.on_tabs;
        let image = cover(game);
        let (iw, ih) = image.as_ref().map_or((cw, (cw * 9 / 10).min(ch)), |i| (i.w, i.h.min(ch)));
        let r = Rect::new(x + (cw - iw) / 2, y + (ch - ih) / 2, iw, ih);
        match image {
            Some(image) => out.push(Node::Picture { x: r.x, y: r.y, image }),
            None => {
                tile(&mut out, game, r, &m, v.mixed);
                if !on {
                    frame(&mut out, r, 1, EDGE);
                }
            }
        }
        if on {
            frame(&mut out, r, 5, YELLOW);
        }
        if v.favourites.contains(game) {
            let scale = if h >= 1000 { 3 } else { 2 };
            let size = 9 * scale + 10;
            out.push(Node::Fill(Rect::new(r.x + r.w - size, r.y, size, size), HOLE));
            star(&mut out, r.x + r.w - size + 5, r.y + 5, scale, YELLOW);
        }
    }

    let name = match v.games.get(v.selected) {
        Some(game) => {
            let versions = (v.versions > 1).then(|| format!("{} versions", v.versions));
            let unknown = game.is_unknown().then(|| UNKNOWN.to_string());
            [Some(game.full_name()), versions, unknown].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  ")
        }
        None => v.empty.to_string(),
    };
    let y = h - m.pad - small.line - m.pad / 2 - base.line;
    out.push(Node::centred(w / 2, y, m.base, WHITE, base.fit(&name, w - 2 * margin)));
    let menu = ("MENU", if v.home { "classic menu" } else { "continue" });
    if v.on_tabs {
        hints(&mut out, w, h, &[("A", "games"), ("LEFT / RIGHT", "system"), menu]);
    } else {
        let back = ("B", if v.home { "systems" } else { "back" });
        let mut keys = vec![("A", "play"), back, ("X", "favourite"), LISTS];
        keys.extend((v.versions > 1).then_some(VERSIONS));
        keys.extend([("L / R", "system"), menu]);
        hints(&mut out, w, h, &keys);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::SYSTEMS;

    #[test]
    fn the_selected_tab_is_in_the_middle() {
        let mut tabs: Vec<Label> = SYSTEMS.iter().map(|s| Label { name: s.name, system: Some(s) }).collect();
        tabs.insert(0, Label { name: "Recent", system: None });
        for (w, h) in [(1280, 720), (1280, 1024), (1920, 1080)] {
            for tab in 0..tabs.len() {
                for on_tabs in [false, true] {
                    let view = Library {
                        heading: "Mistry",
                        tabs: &tabs,
                        tab,
                        on_tabs,
                        games: &[],
                        selected: 0,
                        favourites: &[],
                        versions: 0,
                        mixed: false,
                        empty: "",
                        home: true,
                    };
                    let nodes = header(&view, w, h);
                    let chosen = if on_tabs { INK } else { YELLOW };
                    let here = |node: &&Node| matches!(node, Node::Text { colour, .. } | Node::Logo { colour, .. } if *colour == chosen);
                    let r = nodes.iter().find(here).unwrap().rect();
                    assert!((2 * r.x + r.w - w).abs() <= 2, "{} at {r:?}", tabs[tab].name);
                    assert!(r.y > 0 && r.y + r.h <= Grid::new(w, h).top);
                    let usual = tabs[tab].width(metrics(h).base, tabs_height(h) * 7 / 10);
                    assert!(r.w > usual, "{} is not bigger", tabs[tab].name);
                    let screen = Rect::new(0, 0, w, h);
                    assert!(nodes.iter().all(|node| !node.rect().intersect(&screen).is_empty()));
                }
            }
        }
    }
}
