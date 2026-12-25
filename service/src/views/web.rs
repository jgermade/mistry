//! The tab that turns the web manager on and says how to reach it.

use super::library::{header, Grid, Library};
use super::*;
use crate::app::Web;

pub fn nodes(v: &Library, web: &Web, w: i32, h: i32) -> Vec<Node> {
    let m = metrics(h);
    let mut out = header(v, w, h);
    let mut y = Grid::new(w, h).top + m.row;
    let mut line = |out: &mut Vec<Node>, px: i32, colour: u32, text: &str| {
        out.push(Node::centred(w / 2, y, px, colour, text));
        y += font(px).line + m.pad / 2;
    };
    line(&mut out, m.base, WHITE, "Add games and covers from a phone or a computer");
    line(&mut out, m.small, SOFT, "They have to be on the same network as this MiSTer.");
    line(&mut out, m.small, SOFT, "It adds games, but never moves, renames or deletes the ones you have.");
    line(&mut out, m.base, WHITE, "");
    match web {
        Web::On { address, pin } => {
            line(&mut out, m.base, GREY, "Open in a browser");
            line(&mut out, m.title, YELLOW, address.as_deref().unwrap_or("No network"));
            line(&mut out, m.base, GREY, "PIN");
            line(&mut out, m.title, YELLOW, pin);
        }
        Web::Off => line(&mut out, m.title, GREY, "Off"),
        Web::Failed(why) => line(&mut out, m.base, YELLOW, why),
    }
    let action = if matches!(web, Web::On { .. }) { "turn off" } else { "turn on" };
    let menu = ("MENU", if v.home { "classic menu" } else { "continue" });
    hints(&mut out, w, h, &[("A", action), way_out(v), menu]);
    out
}

/// How to leave a tab that has no games.
pub fn way_out(v: &Library) -> (&'static str, &'static str) {
    if v.tabs.len() > 1 {
        ("LEFT / RIGHT", "system")
    } else {
        ("B", "back")
    }
}
