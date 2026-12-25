//! Systems as tabs and games as a grid of covers. Home and "change game" share it.

use std::sync::Arc;

use super::*;
use crate::canvas::{Image, Rect};
use crate::library::Game;
use crate::scene::Node;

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
        let (s, margin) = (text_scale(h), w / 24);
        let columns = if w * 10 / h >= 15 { 5 } else { 4 };
        let top = margin + 8 * (s + 1) + 20 + 8 * s + 20 + 18;
        let bottom = h - margin - 16 * s - 26;
        let cell_w = (w - 2 * margin) / columns;
        let rows = ((bottom - top) / (cell_w * 3 / 4 + 16)).max(1);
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
        (self.cell_w - 28, self.cell_h - 24)
    }

    /// First visible game when `selected` is.
    pub fn first(&self, selected: usize) -> usize {
        (selected / self.columns + 1).saturating_sub(self.rows) * self.columns
    }
}

pub struct Library<'a> {
    pub heading: &'a str,
    pub tabs: &'a [String],
    pub tab: usize,
    pub on_tabs: bool,
    pub games: &'a [Game],
    pub selected: usize,
}

pub fn nodes(v: &Library, w: i32, h: i32, cover: impl Fn(&Game) -> Option<Arc<Image>>) -> Vec<Node> {
    let (s, grid) = (text_scale(h), Grid::new(w, h));
    let margin = grid.left;
    let mut out = vec![Node::title(margin, margin, s + 1, WHITE, v.heading)];

    // Tabs scroll so that the selected one is always visible.
    let width = |t: &String| t.chars().count() as i32 * 8 * s + 28;
    let end: i32 = v.tabs.iter().take(v.tab + 1).map(width).sum();
    let mut x = margin - (end - (w - 2 * margin)).max(0);
    let y = margin + 8 * (s + 1) + 20;
    for (i, tab) in v.tabs.iter().enumerate() {
        let (tab_w, on) = (width(tab), i == v.tab);
        if x >= margin && x + tab_w <= w - margin {
            let (back, ink) = match (on, v.on_tabs) {
                (true, true) => (ACCENT, INK),
                (true, false) => (GREY, INK),
                _ => (PANEL, WHITE),
            };
            out.push(Node::Fill(Rect::new(x, y, tab_w - 6, 8 * s + 16), back));
            out.push(Node::text(x + 11, y + 8, s, ink, tab.as_str()));
        }
        x += tab_w;
    }

    let (cw, ch) = grid.cover_size();
    let first = grid.first(v.selected);
    for (i, game) in v.games.iter().enumerate().skip(first).take(grid.columns * grid.rows) {
        let (col, row) = ((i - first) % grid.columns, (i - first) / grid.columns);
        let x = grid.left + col as i32 * grid.cell_w + 14;
        let y = grid.top + row as i32 * grid.cell_h + 12;
        let on = i == v.selected && !v.on_tabs;
        let image = cover(game);
        let (iw, ih) = image.as_ref().map_or((cw, cw * 7 / 10), |i| (i.w, i.h));
        let r = Rect::new(x + (cw - iw) / 2, y + (ch - ih.min(ch)) / 2, iw, ih.min(ch));
        if on {
            out.push(Node::Fill(r.grow(8), ACCENT));
        }
        match image {
            Some(image) => out.push(Node::Picture { x: r.x, y: r.y, image }),
            None => {
                out.push(Node::Fill(r, PANEL));
                out.push(Node::Fill(Rect::new(r.x, r.y, r.w, 8), if on { INK } else { GREY }));
                for (l, line) in wrap(game.short_title(), ((r.w - 20) / 16) as usize, 5).into_iter().enumerate() {
                    out.push(Node::text(r.x + 10, r.y + 20 + l as i32 * 22, 2, WHITE, line));
                }
            }
        }
    }

    let name = v.games.get(v.selected).map_or("NO GAMES FOUND", |g| g.title.as_str());
    let bottom = h - margin - 8 * s;
    out.push(Node::title(margin, bottom - 8 * s - 10, s, WHITE, clip_text(name, (w - 2 * margin) / (8 * s))));
    out.push(Node::title(
        margin,
        bottom,
        s,
        GREY,
        if v.on_tabs { "A GAMES   LEFT/RIGHT SYSTEM" } else { "A PLAY   B BACK" },
    ));
    out
}
