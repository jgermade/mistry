//! The pause menu in its two styles.

use std::sync::Arc;

use super::*;
use crate::canvas::{glyph, Image, Rect};
use crate::scene::Node;

/// 16 rows of 256 column bytes, bit 0 on top: the FPGA's OSD memory.
pub type Osd = Vec<u8>;

pub struct Pause<'a> {
    pub title: &'a str,
    pub core: &'a str,
    pub items: &'a [&'a str],
    pub selected: usize,
}

/// Where the live frame goes in the full screen style.
pub fn frame_rect(w: i32, h: i32) -> Rect {
    let margin = w / 20;
    let left = margin + 22 * 8 * text_scale(h) + margin;
    let fw = w - left - margin;
    Rect::new(left, h / 2 - fw * 3 / 8, fw, fw * 3 / 4)
}

pub fn full(p: &Pause, w: i32, h: i32, frame: Option<&Arc<Image>>) -> Vec<Node> {
    let s = text_scale(h);
    let (margin, line, width) = (w / 20, 8 * s + 18, 22 * 8 * s);
    let mut out = Vec::new();
    if let Some(image) = frame {
        let r = frame_rect(w, h);
        out.push(Node::Fill(r.grow(6), WHITE));
        out.push(Node::Picture { x: r.x, y: r.y, image: image.clone() });
    }
    out.push(Node::title(margin, margin, s + 1, WHITE, clip_text(p.title, (w - 2 * margin) / (8 * (s + 1)))));
    out.push(Node::title(margin, margin + 8 * (s + 1) + 10, s, ACCENT, p.core));

    let count = p.items.len() as i32;
    let top = h / 2 - count * line / 2;
    out.push(Node::Fill(Rect::new(margin, top - 14, width, count * line + 28), PANEL));
    for (i, label) in p.items.iter().enumerate() {
        let y = top + i as i32 * line;
        let on = i == p.selected;
        out.push(Node::Fill(Rect::new(margin, y, width, line), if on { ACCENT } else { PANEL }));
        out.push(Node::text(margin + 20, y + 9, s, if on { INK } else { WHITE }, *label));
    }
    out.push(Node::title(margin, h - margin - 8 * s, s, GREY, "A SELECT   B BACK"));
    out
}

fn dot(osd: &mut Osd, x: i32, y: i32, on: bool) {
    if (0..256).contains(&x) && (0..128).contains(&y) {
        let byte = &mut osd[(y / 8 * 256 + x) as usize];
        let bit = 1 << (y % 8);
        *byte = if on { *byte | bit } else { *byte & !bit };
    }
}

fn block(osd: &mut Osd, x: i32, y: i32, w: i32, h: i32) {
    for j in y..y + h {
        for i in x..x + w {
            dot(osd, i, j, true);
        }
    }
}

fn label(osd: &mut Osd, x: i32, y: i32, text: &str, on: bool) {
    for (i, ch) in text.chars().enumerate() {
        for (row, bits) in glyph(ch).iter().enumerate() {
            for col in (0..8).filter(|c| bits >> c & 1 == 1) {
                dot(osd, x + i as i32 * 8 + col, y + row as i32, on);
            }
        }
    }
}

pub fn osd(p: &Pause) -> Osd {
    let mut out = vec![0; 16 * 256];
    block(&mut out, 0, 0, 256, 13);
    label(&mut out, 6, 3, &clip_text(p.title, 23), false);
    label(&mut out, 202, 3, "MISTRY", false);
    for (i, text) in p.items.iter().enumerate() {
        let y = 20 + i as i32 * 13;
        if i == p.selected {
            block(&mut out, 6, y - 2, 172, 12);
            for k in 0..6 {
                block(&mut out, 178 + k, y - 2 + k, 1, 12 - 2 * k);
            }
        }
        label(&mut out, 14, y, text, i != p.selected);
    }
    for x in [204, 222] {
        block(&mut out, x, 44, 11, 40);
        block(&mut out, x + 2, 85, 11, 2);
        block(&mut out, x + 12, 47, 2, 40);
    }
    out
}
