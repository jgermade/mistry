//! The pause menu in its two styles.

use std::sync::Arc;

use super::*;
use crate::canvas::{glyph, Image};

/// 16 rows of 256 column bytes, bit 0 on top: the FPGA's OSD memory.
pub type Osd = Vec<u8>;

pub struct Row {
    pub label: &'static str,
    /// Changed with left and right.
    pub value: Option<String>,
    /// Shown in white; anything else is in yellow.
    pub default: bool,
}

pub struct SlotView {
    pub used: bool,
    pub when: String,
    pub picture: Option<Arc<Image>>,
}

pub struct Pause<'a> {
    pub title: &'a str,
    pub core: &'a str,
    pub rows: &'a [Row],
    pub selected: usize,
    /// Empty when the core has no save states.
    pub slots: &'a [SlotView],
    pub slot: usize,
    /// The selected row acts on the slot.
    pub on_slot: bool,
    pub note: &'a str,
    /// The note is a question.
    pub asking: bool,
}

/// Size of a slot's picture, 4:3.
pub fn slot_size(w: i32, h: i32, slots: i32) -> (i32, i32) {
    let gap = metrics(h).pad * 6 / 5;
    let tw = ((w * 4 / 5 - (slots - 1) * gap) / slots).min(h / 5 * 4 / 3);
    (tw, tw * 3 / 4)
}

pub fn full(p: &Pause, w: i32, h: i32) -> Vec<Node> {
    let m = metrics(h);
    let (base, small) = (font(m.base), font(m.small));
    let mut out = Vec::new();

    let core_w = base.width(p.core);
    out.push(Node::text(m.pad, m.pad, m.title, WHITE, font(m.title).fit(p.title, w - 3 * m.pad - core_w)));
    out.push(Node::text(w - m.pad - core_w, m.pad + (font(m.title).line - base.line) / 2, m.base, GREY, p.core));

    let count = p.slots.len() as i32;
    let (tw, th) = if count > 0 { slot_size(w, h, count) } else { (0, 0) };
    let slots_h = if count > 0 { small.line + 6 + th + m.row * 2 / 3 } else { 0 };
    let head = m.pad + font(m.title).line;
    let foot = h - m.pad - small.line * 2 - m.pad / 2;
    let mut y = head + (foot - head - slots_h - m.row * p.rows.len() as i32) / 2;

    let gap = m.pad * 6 / 5;
    let mut x = (w - count * tw - (count - 1) * gap) / 2;
    for (i, slot) in p.slots.iter().enumerate() {
        let current = i == p.slot;
        let hot = current && p.on_slot;
        let r = Rect::new(x, y + small.line + 6, tw, th);
        out.push(Node::text(x, y, m.small, if hot { YELLOW } else { WHITE }, (i + 1).to_string()));
        if slot.used {
            let when = small.fit(&slot.when, tw - m.pad);
            out.push(Node::text(x + tw - small.width(&when), y, m.small, if hot { YELLOW } else { GREY }, when));
        }
        match &slot.picture {
            Some(image) => out.push(Node::Picture { x: r.x, y: r.y, image: image.clone() }),
            None => {
                let text = if slot.used { "saved" } else { "empty" };
                out.push(Node::Fill(r, HOLE));
                out.push(Node::centred(x + tw / 2, r.y + (th - small.line) / 2, m.small, GREY, text));
            }
        }
        frame(
            &mut out,
            r,
            if hot { 4 } else { 1 },
            if hot {
                YELLOW
            } else if current {
                WHITE
            } else {
                EDGE
            },
        );
        x += tw + gap;
    }
    y += slots_h;

    // One column of labels and one of values, centred together.
    let label_w = p.rows.iter().map(|r| base.width(r.label)).max().unwrap_or(0);
    let value_w = p.rows.iter().flat_map(|r| &r.value).map(|v| base.width(v)).max().unwrap_or(0);
    let arrow = base.width("<") + m.pad * 3 / 5;
    let col_w = label_w + if value_w > 0 { 2 * m.pad + value_w + 2 * arrow } else { 0 };
    let left = (w - col_w) / 2;
    for (i, row) in p.rows.iter().enumerate() {
        let on = i == p.selected;
        if on {
            out.push(Node::Fill(
                Rect::new(left - m.pad / 2, y - 3, base.width(row.label) + m.pad, base.line + 6),
                BLUE,
            ));
        }
        out.push(Node::text(left, y, m.base, if on { INK } else { WHITE }, row.label));
        if let Some(value) = &row.value {
            let middle = left + col_w - arrow - value_w / 2;
            out.push(Node::centred(middle, y, m.base, if row.default { WHITE } else { YELLOW }, value.as_str()));
            if on {
                let half = base.width(value) / 2 + arrow - base.width("<") / 2;
                out.push(Node::centred(middle - half, y, m.base, YELLOW, "<"));
                out.push(Node::centred(middle + half, y, m.base, YELLOW, ">"));
            }
        }
        y += m.row;
    }

    if !p.note.is_empty() {
        let y = h - m.pad - small.line * 2 - m.pad / 3;
        out.push(Node::centred(w / 2, y, m.small, if p.asking { YELLOW } else { SOFT }, p.note));
    }
    hints(&mut out, w, h, if p.asking { &[("A", "yes"), ("B", "no")] } else { &[("A", "choose"), ("B", "continue")] });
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
    let cut = |text: &str, n: usize| text.chars().take(n).collect::<String>();
    let mut out = vec![0; 16 * 256];
    block(&mut out, 0, 0, 256, 11);
    label(&mut out, 6, 2, &cut(p.title, 23), false);
    label(&mut out, 202, 2, "MISTRY", false);
    for (i, row) in p.rows.iter().enumerate() {
        let y = 16 + i as i32 * 13;
        let on = i == p.selected;
        if on {
            block(&mut out, 6, y - 2, 188, 12);
        }
        label(&mut out, 12, y, row.label, !on);
        if let Some(value) = &row.value {
            let value = if on { format!("<{value}>") } else { format!(" {value} ") };
            label(&mut out, 188 - value.chars().count() as i32 * 8, y, &value, !on);
        }
    }
    for x in [208, 226] {
        block(&mut out, x, 40, 11, 40);
        block(&mut out, x + 2, 81, 11, 2);
        block(&mut out, x + 12, 43, 2, 40);
    }
    block(&mut out, 0, 110, 256, 1);
    let slot = p.slots.get(p.slot).filter(|_| p.on_slot && !p.asking);
    let foot = match slot {
        Some(s) if s.used => format!("Slot {}: {}", p.slot + 1, s.when),
        Some(_) => format!("Slot {}: empty", p.slot + 1),
        None if p.asking => format!("{}? A=yes B=no", p.note.split('?').next().unwrap_or("")),
        None => p.note.to_string(),
    };
    label(&mut out, 6, 116, &cut(&foot, 31), true);
    out
}
