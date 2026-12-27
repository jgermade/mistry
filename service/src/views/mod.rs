//! What each screen looks like. Pure functions from state to scene nodes.
//! The look follows the pause menu of nativemd.

pub mod library;
pub mod lists;
pub mod loading;
pub mod pause;
pub mod rows;
pub mod search;
pub mod themes;
pub mod versions;
pub mod web;

use crate::canvas::Rect;
use crate::font::font;
use crate::library::System;
use crate::logos::logo;
use crate::scene::Node;

pub const WHITE: u32 = 0xFFF5F5FA;
pub const GREY: u32 = 0xFF96A0B9;
pub const YELLOW: u32 = 0xFFFFE65A;
/// Behind the selected row, with INK on it.
pub const BLUE: u32 = 0xFF9292FF;
pub const INK: u32 = 0xFF10123C;
/// Descriptions.
pub const SOFT: u32 = 0xFF96C3F0;
/// Empty pictures.
pub const HOLE: u32 = 0xC8141622;
pub const EDGE: u32 = 0xFF5A6078;

/// Sizes of the text and the space around things, for a screen height.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub title: i32,
    pub base: i32,
    pub small: i32,
    pub pad: i32,
    pub row: i32,
}

pub fn metrics(h: i32) -> Metrics {
    let (title, base, small) = if h >= 1000 { (48, 36, 27) } else { (36, 25, 19) };
    Metrics { title, base, small, pad: base, row: font(base).line * 3 / 2 }
}

/// What a group of games is called. A system, as its maker wrote it when it can be.
#[derive(Clone, Copy)]
pub struct Label<'a> {
    pub name: &'a str,
    pub system: Option<&'static System>,
}

impl Label<'_> {
    /// `px` is the size of the text, and `high` the space for it or for the lettering.
    pub fn width(&self, px: i32, high: i32) -> i32 {
        let logo = self.system.and_then(|system| logo(system.id, high));
        logo.map_or_else(|| font(px).width(self.name), |logo| logo.w)
    }

    /// In the middle of a space `high` pixels high that starts at `y`.
    pub fn node(&self, x: i32, y: i32, px: i32, high: i32, colour: u32) -> Node {
        match self.system.and_then(|system| logo(system.id, high)) {
            Some(logo) => Node::Logo { x, y: y + (high - logo.h) / 2, colour, logo },
            None => Node::text(x, y + (high - font(px).line) / 2, px, colour, self.name),
        }
    }
}

/// A frame of `t` pixels around `r`.
pub fn frame(out: &mut Vec<Node>, r: Rect, t: i32, colour: u32) {
    let o = r.grow(t);
    out.push(Node::Fill(Rect::new(o.x, o.y, o.w, t), colour));
    out.push(Node::Fill(Rect::new(o.x, o.y + o.h - t, o.w, t), colour));
    out.push(Node::Fill(Rect::new(o.x, r.y, t, r.h), colour));
    out.push(Node::Fill(Rect::new(r.x + r.w, r.y, t, r.h), colour));
}

/// The button for a game with more than one.
pub const VERSIONS: (&str, &str) = ("Y", "versions");
/// The button of the favourites, for the other lists.
pub const LISTS: (&str, &str) = ("HOLD X", "lists");

/// Buttons: their names in yellow, what they do in grey.
pub fn keys(out: &mut Vec<Node>, mut x: i32, y: i32, px: i32, gap: i32, list: &[(&str, &str)]) {
    let f = font(px);
    for (button, text) in list {
        out.push(Node::text(x, y, px, YELLOW, *button));
        x += f.width(button) + f.width(" ") + 3;
        out.push(Node::text(x, y, px, GREY, *text));
        x += f.width(text) + gap;
    }
}

/// The line of buttons at the bottom.
pub fn hints(out: &mut Vec<Node>, w: i32, h: i32, list: &[(&str, &str)]) {
    let m = metrics(h);
    let f = font(m.small);
    let (space, gap) = (f.width(" ") + 3, m.pad);
    let total: i32 =
        list.iter().map(|(b, t)| f.width(b) + space + f.width(t)).sum::<i32>() + gap * (list.len() as i32 - 1);
    keys(out, (w - total) / 2, h - m.pad - f.line, m.small, gap, list);
}
