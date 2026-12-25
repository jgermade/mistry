//! What each screen looks like. Pure functions from state to scene nodes.

pub mod library;
pub mod pause;

pub const WHITE: u32 = 0xFFF4F4F0;
pub const GREY: u32 = 0xFF9AA0A8;
pub const ACCENT: u32 = 0xFFFFC83D;
pub const INK: u32 = 0xFF14161C;
pub const PANEL: u32 = 0xFF20242E;

/// Text scale for a screen height: readable from the sofa at 1080p too.
pub fn text_scale(height: i32) -> i32 {
    if height >= 1000 {
        3
    } else {
        2
    }
}

pub fn clip_text(text: &str, max: i32) -> String {
    let max = max.max(0) as usize;
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max.saturating_sub(2)).collect::<String>() + ".."
}

/// Breaks at spaces; words longer than a line are cut.
pub fn wrap(text: &str, width: usize, lines: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in text.split_whitespace() {
        let word: String = word.chars().take(width).collect();
        let last = out.last_mut().unwrap();
        if last.is_empty() {
            *last = word;
        } else if last.chars().count() + 1 + word.chars().count() <= width {
            *last = format!("{last} {word}");
        } else {
            out.push(word);
        }
    }
    out.truncate(lines);
    out
}
