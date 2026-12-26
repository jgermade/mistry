//! The lists that a game is in, over the library, and the name of a new one.

use super::*;
use crate::views::search;
use crate::views::versions::panel;

pub fn nodes(title: &str, lists: &[(&str, bool)], chosen: usize, w: i32, h: i32) -> Vec<Node> {
    let change = match lists.get(chosen) {
        Some((_, true)) => "take out",
        Some(_) => "put in",
        None => "write its name",
    };
    panel(title, lists.len() + 1, chosen, &[("A", change), ("B", "back")], w, h, |i, _| match lists.get(i) {
        Some((name, inside)) => (Some(*inside), name.to_string()),
        None => (None, "New list...".to_string()),
    })
}

/// The most letters of a name.
pub const LONGEST: usize = 24;

/// Where the name of a new list is written.
pub fn name(text: &str, letter: usize, w: i32, h: i32) -> Vec<Node> {
    let m = metrics(h);
    let (big, base, small) = (font(m.title), font(m.base), font(m.small));
    let key = (h / 14).min(w / 16);
    let width = key * search::COLUMNS as i32 + 2 * m.pad;
    let height = m.pad * 3 + big.line + m.row + key * 7 + small.line;
    let r = Rect::new((w - width) / 2, (h - height) / 2, width, height);
    let left = r.x + m.pad;
    let mut out = vec![Node::Fill(r, 0xFF00_0000 | HOLE)];
    frame(&mut out, r, 2, BLUE);
    let mut y = r.y + m.pad;
    out.push(Node::text(left, y, m.title, WHITE, "New list"));
    y += big.line + m.pad / 2;
    out.push(Node::text(left, y, m.base, YELLOW, base.fit(&format!("{text}_"), width - 2 * m.pad)));
    y += m.row;
    search::pad(&mut out, (left, y), key, Some(letter), &m, "Save");
    y += key * 7 + m.pad / 2;
    keys(&mut out, left, y, m.small, m.pad, &[("A", "write"), ("B", if text.is_empty() { "back" } else { "delete" })]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_fit() {
        let names: Vec<String> = (0..12).map(|i| format!("{} {i:02}", "W".repeat(LONGEST - 3))).collect();
        let lists: Vec<(&str, bool)> = names.iter().map(|n| (n.as_str(), n.ends_with('1'))).collect();
        for (w, h) in [(1280, 720), (1280, 1024), (1920, 1080), (1920, 1440)] {
            let screen = Rect::new(0, 0, w, h);
            for chosen in [0, 11, 12] {
                let nodes = nodes("A game", &lists, chosen, w, h);
                assert!(nodes.iter().all(|n| n.rect().intersect(&screen) == n.rect()), "{w}x{h}");
            }
            let nodes = name(&names[0], 0, w, h);
            assert!(nodes.iter().all(|n| n.rect().intersect(&screen) == n.rect()), "{w}x{h}");
        }
    }
}
