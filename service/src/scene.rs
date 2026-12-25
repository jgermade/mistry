//! A screen is a list of nodes over a backdrop. Comparing it with the previous
//! list tells which rectangles changed, so only those are drawn and copied.

use std::sync::Arc;

use crate::canvas::{Image, Rect};

#[derive(Clone, Debug)]
pub enum Node {
    Fill(Rect, u32),
    Text { x: i32, y: i32, scale: i32, colour: u32, shadow: bool, text: String },
    Picture { x: i32, y: i32, image: Arc<Image> },
}

impl PartialEq for Node {
    fn eq(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::Fill(a, b), Node::Fill(c, d)) => a == c && b == d,
            (
                Node::Text { x, y, scale, colour, shadow, text },
                Node::Text { x: x2, y: y2, scale: s2, colour: c2, shadow: h2, text: t2 },
            ) => x == x2 && y == y2 && scale == s2 && colour == c2 && shadow == h2 && text == t2,
            (Node::Picture { x, y, image }, Node::Picture { x: x2, y: y2, image: i2 }) => {
                x == x2 && y == y2 && Arc::ptr_eq(image, i2)
            }
            _ => false,
        }
    }
}

impl Node {
    pub fn text(x: i32, y: i32, scale: i32, colour: u32, text: impl Into<String>) -> Node {
        Node::Text { x, y, scale, colour, shadow: false, text: text.into() }
    }

    pub fn title(x: i32, y: i32, scale: i32, colour: u32, text: impl Into<String>) -> Node {
        Node::Text { x, y, scale, colour, shadow: true, text: text.into() }
    }

    pub fn rect(&self) -> Rect {
        match self {
            Node::Fill(r, _) => *r,
            Node::Text { x, y, scale, shadow, text, .. } => {
                let extra = if *shadow { *scale } else { 0 };
                Rect::new(*x, *y, text.chars().count() as i32 * 8 * scale + extra, 8 * scale + extra)
            }
            Node::Picture { x, y, image } => Rect::new(*x, *y, image.w, image.h),
        }
    }

    fn draw(&self, canvas: &mut Image, clip: &Rect) {
        match self {
            Node::Fill(r, colour) => canvas.fill(clip, r, *colour),
            Node::Text { x, y, scale, colour, shadow, text } => {
                if *shadow {
                    canvas.text(clip, x + scale, y + scale, *scale, 0xFF00_0000, text);
                }
                canvas.text(clip, *x, *y, *scale, *colour, text);
            }
            Node::Picture { x, y, image } => canvas.blit(clip, image, *x, *y),
        }
    }
}

pub struct Compositor {
    pub canvas: Image,
    backdrop: Image,
    nodes: Vec<Node>,
    fresh: bool,
}

impl Compositor {
    pub fn new(backdrop: Image) -> Self {
        Compositor {
            canvas: Image { w: backdrop.w, h: backdrop.h, px: Vec::new() },
            backdrop,
            nodes: Vec::new(),
            fresh: true,
        }
    }

    /// Next update repaints everything, for when the visible page was lost.
    pub fn invalidate(&mut self) {
        self.fresh = true;
    }

    /// Draws `nodes` and returns the rectangles whose pixels may have changed.
    pub fn update(&mut self, nodes: Vec<Node>) -> Vec<Rect> {
        let screen = self.canvas.rect();
        let damage = if self.fresh { vec![screen] } else { self.damage(&nodes) };
        if self.fresh {
            self.canvas.px.clone_from(&self.backdrop.px);
        }
        self.nodes = nodes;
        for clip in &damage {
            if !self.fresh {
                self.canvas.blit(clip, &self.backdrop, 0, 0);
            }
            for node in &self.nodes {
                if !node.rect().intersect(clip).is_empty() {
                    node.draw(&mut self.canvas, clip);
                }
            }
        }
        self.fresh = false;
        damage
    }

    /// Areas of the nodes that appear in only one of the two lists. Nodes that
    /// stay keep their relative order, so position in the list does not matter.
    fn damage(&self, nodes: &[Node]) -> Vec<Rect> {
        let screen = self.canvas.rect();
        let mut kept = vec![false; self.nodes.len()];
        let mut changed: Vec<&Node> = Vec::new();
        for node in nodes {
            match (0..kept.len()).find(|&i| !kept[i] && self.nodes[i] == *node) {
                Some(i) => kept[i] = true,
                None => changed.push(node),
            }
        }
        changed.extend(self.nodes.iter().zip(&kept).filter(|(_, kept)| !**kept).map(|(n, _)| n));
        let mut out: Vec<Rect> = Vec::new();
        for rect in changed.into_iter().map(|n| n.rect().intersect(&screen)).filter(|r| !r.is_empty()) {
            merge(&mut out, rect);
        }
        out
    }
}

/// Adds a rectangle, joining it with the ones it overlaps.
fn merge(list: &mut Vec<Rect>, mut rect: Rect) {
    while let Some(i) = list.iter().position(|r| !r.intersect(&rect).is_empty()) {
        rect = rect.union(&list.swap_remove(i));
    }
    list.push(rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(selected: i32) -> Vec<Node> {
        (0..4)
            .flat_map(|i| {
                let colour = if i == selected { 0xFFFFC83D } else { 0xFF202020 };
                [
                    Node::Fill(Rect::new(10, 10 + i * 20, 80, 16), colour),
                    Node::title(14, 14 + i * 20, 1, 0xFFFFFFFF, "ITEM"),
                ]
            })
            .collect()
    }

    #[test]
    fn partial_updates_match_a_full_repaint() {
        let backdrop = Image::new(120, 100, 0xFF334455);
        let mut partial = Compositor::new(backdrop.clone());
        assert_eq!(partial.update(nodes(0)), vec![Rect::new(0, 0, 120, 100)]);
        for selected in [1, 3, 0] {
            let damage = partial.update(nodes(selected));
            assert_eq!(damage.len(), 2, "only the two rows that changed");
            let mut full = Compositor::new(backdrop.clone());
            full.update(nodes(selected));
            assert_eq!(partial.canvas, full.canvas);
        }
        assert!(partial.update(nodes(0)).is_empty());
        partial.update(vec![]);
        assert_eq!(partial.canvas, backdrop);
    }
}
