//! The tab where the player chooses how the library looks.

use super::library::{header, Grid, Library};
use super::web::way_out;
use super::*;
use crate::app::Theme;

pub fn nodes(v: &Library, theme: Theme, w: i32, h: i32) -> Vec<Node> {
    let m = metrics(h);
    let mut out = header(v, w, h);
    let mut y = Grid::new(w, h).top + m.row;
    for (one, name, about) in [
        (Theme::Grid, "Grid", "Systems along the top, and a page of covers"),
        (Theme::Rows, "Rows", "A row of covers per system, with the details of the game below it"),
    ] {
        let colour = if one == theme { YELLOW } else { GREY };
        out.push(Node::centred(w / 2, y, m.title, colour, name));
        y += font(m.title).line;
        out.push(Node::centred(w / 2, y, m.small, SOFT, about));
        y += font(m.small).line + m.row;
    }
    let menu = ("MENU", if v.home { "classic menu" } else { "continue" });
    hints(&mut out, w, h, &[("A", "change"), way_out(v), menu]);
    out
}
