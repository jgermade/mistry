//! The list to choose a version of a game from, over the library.

use super::*;
use crate::library::Game;

/// On screen at a time.
const ROWS: usize = 8;

/// `title` is what they have in common.
pub fn nodes(title: &str, versions: &[Game], chosen: usize, w: i32, h: i32) -> Vec<Node> {
    let m = metrics(h);
    let (big, base, small) = (font(m.title), font(m.base), font(m.small));
    let rows = versions.len().min(ROWS);
    let first = (chosen + 1).saturating_sub(ROWS);
    let width = w * 2 / 3;
    let height = m.pad * 3 + big.line + rows as i32 * m.row + small.line;
    let panel = Rect::new((w - width) / 2, (h - height) / 2, width, height);
    let (left, space) = (panel.x + m.pad, width - 2 * m.pad);

    let mut out = vec![Node::Fill(panel, 0xFF00_0000 | HOLE)];
    frame(&mut out, panel, 2, BLUE);
    let place = format!("{} / {}", chosen + 1, versions.len());
    let place_w = small.width(&place);
    let y = panel.y + m.pad;
    out.push(Node::text(left, y, m.title, WHITE, big.fit(title, space - place_w - m.pad)));
    out.push(Node::text(left + space - place_w, y + (big.line - small.line) / 2, m.small, GREY, place));
    let top = y + big.line + m.pad / 2;
    for (i, game) in versions.iter().enumerate().skip(first).take(ROWS) {
        let y = top + (i - first) as i32 * m.row;
        let on = i == chosen;
        if on {
            out.push(Node::Fill(Rect::new(panel.x + m.pad / 2, y, width - m.pad, m.row), BLUE));
        }
        // What tells them apart is at the end, so the title goes away when there is no room.
        let tags = game.title.strip_prefix(game.short_title()).unwrap_or("").trim_start();
        let name = if base.width(&game.title) <= space || tags.is_empty() { &game.title } else { tags };
        let y = y + (m.row - base.line) / 2;
        out.push(Node::text(left, y, m.base, if on { INK } else { WHITE }, base.fit(name, space)));
    }
    let y = top + rows as i32 * m.row + m.pad / 2;
    let mut x = left;
    for (button, text) in [("A", "play"), ("B", "back")] {
        out.push(Node::text(x, y, m.small, YELLOW, button));
        x += small.width(button) + small.width(" ") + 3;
        out.push(Node::text(x, y, m.small, GREY, text));
        x += small.width(text) + m.pad;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_fits_and_shows_the_chosen_one() {
        let system = crate::library::system("SNES").unwrap();
        let long = "Super Street Fighter II Turbo - The New Challengers and Some More (USA, Europe) (Rev";
        let game = |i: usize| Game { system, title: format!("{long} {i})"), path: String::new() };
        for count in [2, 30] {
            let versions: Vec<Game> = (0..count).map(game).collect();
            for (w, h) in [(1280, 720), (1280, 1024), (1920, 1080)] {
                let nodes = nodes(long, &versions, count - 1, w, h);
                assert!(nodes.iter().all(|n| n.rect().intersect(&Rect::new(0, 0, w, h)) == n.rect()), "{w}x{h}");
                let last = format!("(USA, Europe) (Rev {})", count - 1);
                assert!(nodes.iter().any(|n| matches!(n, Node::Text { text, .. } if text.contains(&last))));
            }
        }
    }
}
