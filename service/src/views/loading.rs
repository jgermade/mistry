//! What is on screen from choosing a game until it starts.

use std::sync::Arc;

use super::library::tile;
use super::*;
use crate::canvas::Image;
use crate::library::Game;

pub struct Loading<'a> {
    pub game: &'a Game,
    /// With the patch, if there is one.
    pub title: &'a str,
    pub cover: Option<Arc<Image>>,
    pub at: At,
}

/// How far it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    /// The console is not there yet. There is nothing to say about how long it takes.
    Leaving,
    /// The console is on and waits for its game. Counts up, for something to move.
    Waiting(i32),
    /// Out of 100.
    Reading(i32),
}

/// How many steps the light takes to go from one end of the bar to the other.
const STEPS: i32 = 14;

/// Space for the cover.
pub fn cover_size(w: i32, h: i32) -> (i32, i32) {
    (w / 2, h / 2)
}

pub fn nodes(v: &Loading, w: i32, h: i32) -> Vec<Node> {
    let m = metrics(h);
    let title = font(m.title);
    let mut out = Vec::new();
    let (_, high) = cover_size(w, h);
    let top = h / 10;
    match &v.cover {
        Some(image) => {
            let (x, y) = ((w - image.w) / 2, top + (high - image.h) / 2);
            frame(&mut out, Rect::new(x, y, image.w, image.h), 1, EDGE);
            out.push(Node::Picture { x, y, image: image.clone() });
        }
        None => tile(&mut out, v.game, Rect::new((w - high) / 2, top, high, high), &m, false),
    }
    let y = top + high + m.pad;
    out.push(Node::centred(w / 2, y, m.title, WHITE, title.fit(v.title, w - w / 12)));

    let system = Label { name: v.game.system.name, system: Some(v.game.system) };
    let y = y + title.line + m.pad / 2;
    let logo = font(m.base).line * 3 / 2;
    out.push(system.node((w - system.width(m.base, logo)) / 2, y, m.base, logo, GREY));

    let bar = Rect::new(w / 3, y + logo + m.pad * 3 / 2, w / 3, m.pad / 4);
    let part = match v.at {
        At::Leaving => return out,
        // Back and forth.
        At::Waiting(step) => {
            let size = bar.w / 5;
            let place = STEPS - (step % (2 * STEPS) - STEPS).abs();
            Rect::new(bar.x + (bar.w - size) * place / STEPS, bar.y, size, bar.h)
        }
        At::Reading(done) => Rect::new(bar.x, bar.y, bar.w * done.clamp(0, 100) / 100, bar.h),
    };
    out.push(Node::Fill(bar, HOLE));
    out.push(Node::Fill(part, YELLOW));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::SYSTEMS;

    #[test]
    fn everything_fits_and_the_bar_goes_on() {
        for (w, h) in [(1280, 720), (1280, 1024), (1920, 1080), (640, 480)] {
            for system in SYSTEMS {
                let game = Game { system, title: "A game".into(), path: "a".into() };
                let part = |at| {
                    let title = "A game with a very long name that goes on and on (USA, Europe) (Rev 1) + a patch";
                    let out = nodes(&Loading { game: &game, title, cover: None, at }, w, h);
                    let screen = Rect::new(0, 0, w, h);
                    assert!(out.iter().all(|n| n.rect().intersect(&screen) == n.rect()), "{} {w}x{h}", system.id);
                    out.last().unwrap().rect()
                };
                assert_eq!(part(At::Reading(100)).w, w / 3);
                assert!(part(At::Reading(20)).w < part(At::Reading(60)).w);
                assert_eq!(part(At::Waiting(0)), part(At::Waiting(2 * STEPS)));
                assert!(part(At::Waiting(3)).x > part(At::Waiting(0)).x);
                assert_eq!(part(At::Waiting(STEPS + 1)), part(At::Waiting(STEPS - 1)));
            }
        }
    }
}
