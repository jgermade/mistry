//! The list to choose a version of a game from, over the library.

use super::*;
use crate::shelf::Choice;

/// On screen at a time.
const ROWS: usize = 8;

/// `title` is what they have in common.
pub fn nodes(title: &str, versions: &[Choice], chosen: usize, w: i32, h: i32) -> Vec<Node> {
    let base = font(metrics(h).base);
    panel(title, versions.len(), chosen, &[("A", "play"), ("B", "back")], w, h, |i, space| {
        // What tells them apart is at the end, so the title goes away when there is no room.
        let title = versions[i].title();
        let tags = title.strip_prefix(versions[i].game.short_title()).unwrap_or("").trim_start();
        (None, if base.width(&title) <= space || tags.is_empty() { title } else { tags.to_string() })
    })
}

/// A list to choose from. `row` gives the text of each, for that much space, and whether it is ticked if it can be.
pub fn panel(
    title: &str,
    count: usize,
    chosen: usize,
    keys: &[(&str, &str)],
    w: i32,
    h: i32,
    row: impl Fn(usize, i32) -> (Option<bool>, String),
) -> Vec<Node> {
    let m = metrics(h);
    let (big, base, small) = (font(m.title), font(m.base), font(m.small));
    let rows = count.min(ROWS);
    let first = (chosen + 1).saturating_sub(ROWS);
    let width = w * 2 / 3;
    let height = m.pad * 3 + big.line + rows as i32 * m.row + small.line;
    let panel = Rect::new((w - width) / 2, (h - height) / 2, width, height);
    let (left, space) = (panel.x + m.pad, width - 2 * m.pad);

    let mut out = vec![Node::Fill(panel, 0xFF00_0000 | HOLE)];
    frame(&mut out, panel, 2, BLUE);
    let place = format!("{} / {}", chosen + 1, count);
    let place_w = small.width(&place);
    let y = panel.y + m.pad;
    out.push(Node::text(left, y, m.title, WHITE, big.fit(title, space - place_w - m.pad)));
    out.push(Node::text(left + space - place_w, y + (big.line - small.line) / 2, m.small, GREY, place));
    let top = y + big.line + m.pad / 2;
    for i in (first..count).take(ROWS) {
        let y = top + (i - first) as i32 * m.row;
        let on = i == chosen;
        if on {
            out.push(Node::Fill(Rect::new(panel.x + m.pad / 2, y, width - m.pad, m.row), BLUE));
        }
        let colour = if on { INK } else { WHITE };
        let (ticked, name) = row(i, space);
        let mut x = left;
        if let Some(ticked) = ticked {
            let size = base.line / 2;
            let r = Rect::new(x + 2, y + (m.row - size) / 2, size, size);
            frame(&mut out, r, 2, colour);
            if ticked {
                out.push(Node::Fill(r.grow(-3), colour));
            }
            x += size + m.pad;
        }
        out.push(Node::text(x, y + (m.row - base.line) / 2, m.base, colour, base.fit(&name, left + space - x)));
    }
    super::keys(&mut out, left, top + rows as i32 * m.row + m.pad / 2, m.small, m.pad, keys);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_fits_and_shows_the_chosen_one() {
        let system = crate::library::system("SNES").unwrap();
        let long = "Super Street Fighter II Turbo - The New Challengers and Some More (USA, Europe) (Rev";
        let game = |i: usize| crate::library::Game { system, title: format!("{long} {i})"), path: String::new() };
        let choice = |i: usize| Choice { game: game(i), patch: (i % 2 == 1).then(|| (0, "Colours.ips".into())) };
        for count in [2, 30] {
            let versions: Vec<Choice> = (0..count).map(choice).collect();
            for (w, h) in [(1280, 720), (1280, 1024), (1920, 1080)] {
                let nodes = nodes(long, &versions, count - 1, w, h);
                assert!(nodes.iter().all(|n| n.rect().intersect(&Rect::new(0, 0, w, h)) == n.rect()), "{w}x{h}");
                let last = format!("(USA, Europe) (Rev {}) + Colours", count - 1);
                assert!(nodes.iter().any(|n| matches!(n, Node::Text { text, .. } if text.contains(&last))));
            }
        }
    }
}
