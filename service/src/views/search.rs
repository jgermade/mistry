//! Search: letters on the left, the games found on the right.

use super::library::{header, star, Grid, Library};
use super::*;
use crate::app::Key;

pub struct Search<'a> {
    pub query: &'a str,
    /// None when the cursor is elsewhere.
    pub letter: Option<usize>,
}

pub const COLUMNS: usize = 6;
const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
/// The last row, each two columns wide.
const ACTIONS: [&str; 2] = ["Space", "Delete"];
/// The third of them, which each screen gives a use.
pub const LAST: usize = LETTERS.len() + 2;

/// What pressing a key does to the text.
pub fn press(letter: usize, query: &mut String) {
    match LETTERS.get(letter) {
        Some(&c) => query.push(c.to_ascii_lowercase() as char),
        None if letter == LETTERS.len() => {
            if !query.is_empty() && !query.ends_with(' ') {
                query.push(' ');
            }
        }
        None if letter == LETTERS.len() + 1 => {
            query.pop();
        }
        None => query.clear(),
    }
}

/// Moves over the letters. None when it leaves them.
pub fn step(letter: usize, key: Key) -> Option<usize> {
    let n = LETTERS.len();
    let row = letter / COLUMNS;
    if letter >= n {
        return match key {
            Key::Left => Some(letter.max(n + 1) - 1),
            Key::Right if letter < n + 2 => Some(letter + 1),
            Key::Up => Some(n - COLUMNS + (letter - n) * 2),
            Key::Down => Some(letter),
            _ => None,
        };
    }
    match key {
        Key::Left => Some(if letter.is_multiple_of(COLUMNS) { letter } else { letter - 1 }),
        Key::Right if letter % COLUMNS < COLUMNS - 1 => Some(letter + 1),
        Key::Up if row > 0 => Some(letter - COLUMNS),
        Key::Down if letter + COLUMNS < n => Some(letter + COLUMNS),
        Key::Down => Some(n + letter % COLUMNS / 2),
        _ => None,
    }
}

/// The letters to write with. `last` is what the last key is called.
pub fn pad(out: &mut Vec<Node>, (x, y): (i32, i32), key: i32, chosen: Option<usize>, m: &Metrics, last: &str) {
    let letters = LETTERS.iter().map(|&c| ((c as char).to_string(), 1));
    let actions = ACTIONS.into_iter().chain([last]).map(|a| (a.to_string(), 2));
    let (mut col, mut row) = (0, 0);
    for (i, (label, span)) in letters.chain(actions).enumerate() {
        let r = Rect::new(x + col * key + 2, y + row * key + 2, span * key - 4, key - 4);
        let on = chosen == Some(i);
        out.push(Node::Fill(r, if on { BLUE } else { HOLE }));
        let px = if span == 1 { m.base } else { m.small };
        let y = r.y + (r.h - font(px).line) / 2;
        out.push(Node::centred(r.x + r.w / 2, y, px, if on { INK } else { WHITE }, label));
        col += span;
        if col == COLUMNS as i32 {
            (col, row) = (0, row + 1);
        }
    }
}

pub fn nodes(v: &Library, s: &Search, w: i32, h: i32) -> Vec<Node> {
    let (m, grid) = (metrics(h), Grid::new(w, h));
    let (base, small) = (font(m.base), font(m.small));
    let mut out = header(v, w, h);
    let bottom = h - m.pad * 2 - small.line;

    let key = ((w - 2 * grid.left) * 2 / 5 / COLUMNS as i32).min((bottom - grid.top - m.row) / 7);
    let panel = key * COLUMNS as i32;
    let text = if s.query.is_empty() { "Search all the games".to_string() } else { format!("{}_", s.query) };
    let colour = if s.query.is_empty() { GREY } else { YELLOW };
    out.push(Node::text(grid.left, grid.top, m.base, colour, base.fit(&text, panel)));
    pad(&mut out, (grid.left, grid.top + m.row), key, s.letter, &m, "Clear");

    let left = grid.left + panel + m.pad * 2;
    let width = w - grid.left - left;
    let on_games = s.letter.is_none() && !v.on_tabs;
    let line = m.row;
    let rows = ((bottom - grid.top) / line) as usize;
    let first = (v.selected + 1).saturating_sub(rows);
    for (i, game) in v.games.iter().enumerate().skip(first).take(rows) {
        let y = grid.top + (i - first) as i32 * line;
        let on = on_games && i == v.selected;
        if on {
            out.push(Node::Fill(Rect::new(left - m.pad / 2, y - 3, width + m.pad, base.line + 6), BLUE));
        }
        let system = game.system.name;
        let system_w = small.width(system);
        let x = w - grid.left - system_w;
        let grey = if on { INK } else { GREY };
        out.push(Node::text(x, y + (base.line - small.line) / 2, m.small, grey, system));
        let mut title_w = x - left - m.pad;
        if v.favourites.contains(game) {
            title_w -= 30;
            star(&mut out, x - 28, y + base.line / 2 - 9, 2, if on { INK } else { YELLOW });
        }
        out.push(Node::text(left, y, m.base, if on { INK } else { WHITE }, base.fit(&game.full_name(), title_w)));
    }
    if v.games.is_empty() && !s.query.is_empty() {
        out.push(Node::text(left, grid.top, m.base, GREY, "No games"));
    }

    let menu = ("MENU", if v.home { "classic menu" } else { "continue" });
    match s.letter {
        Some(_) => {
            let mut keys = vec![("A", "write"), ("B", "delete"), ("RIGHT", "games found")];
            keys.extend((v.tabs.len() > 1).then_some(("L / R", "system")));
            hints(&mut out, w, h, &keys)
        }
        None if v.on_tabs => hints(&mut out, w, h, &[("A", "write"), ("LEFT / RIGHT", "system"), menu]),
        None => {
            let mut keys = vec![("A", "play"), ("B", "letters"), ("X", "favourite"), LISTS];
            keys.extend((v.versions > 1).then_some(VERSIONS));
            keys.push(menu);
            hints(&mut out, w, h, &keys)
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_reach_every_key_and_the_way_out() {
        let mut text = String::new();
        for (letter, expected) in [(25, "z"), (36, "z "), (36, "z "), (26, "z 0"), (37, "z "), (38, "")] {
            press(letter, &mut text);
            assert_eq!(text, expected);
        }
        assert_eq!(step(0, Key::Up), None);
        assert_eq!(step(5, Key::Right), None);
        assert_eq!(step(35, Key::Down), Some(38));
        assert_eq!(step(38, Key::Right), None);
        assert_eq!(step(36, Key::Left), Some(36));
        assert_eq!(step(37, Key::Up), Some(32));
    }
}
