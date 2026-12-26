//! Moving the picture by hardware. Video memory holds a few screens on top of each
//! other and the FPGA shows the one that starts at a given line, so moving it costs
//! nothing: only the lines that come into view are copied, before they are shown.
//! The FPGA takes a new line between two frames, so the picture never tears.

use std::io;
use std::ops::Range;
use std::time::{Duration, Instant};

/// From one row to the next.
const TIME: Duration = Duration::from_millis(200);
/// What is left when another key is waiting.
const HURRY: Duration = Duration::from_millis(50);
pub const FRAME: Duration = Duration::from_micros(16_667);
/// Of each frame, for lines that are not needed yet.
const SPARE: Duration = Duration::from_millis(11);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    /// The line at the top of the screen, before.
    pub from: i32,
    /// How far it goes: down when positive.
    pub by: i32,
    pub h: i32,
}

impl Slide {
    /// None when there is no memory for it, or when the screens would not touch.
    pub fn new(from: i32, by: i32, h: i32, lines: i32) -> Option<Slide> {
        (by != 0 && by.abs() < h && possible(h, lines) && fits(from + by, h, lines)).then_some(Slide { from, by, h })
    }

    pub fn to(&self) -> i32 {
        self.from + self.by
    }

    /// How far it is after this part of the time, from 0 to 1. It starts fast and stops gently.
    pub fn at(&self, part: f32) -> i32 {
        let left = 1.0 - part.clamp(0.0, 1.0);
        (self.by as f32 * (1.0 - left * left)).round() as i32
    }

    /// Lines of the new screen that come into view between two points of the way.
    pub fn arriving(&self, before: i32, after: i32) -> Range<i32> {
        if self.by > 0 {
            self.h - self.by + before..self.h - self.by + after
        } else {
            after - self.by..before - self.by
        }
    }

    /// Lines of the new screen that go where the old one is: seen all the time.
    pub fn shared(&self) -> Range<i32> {
        if self.by > 0 {
            0..self.h - self.by
        } else {
            -self.by..self.h
        }
    }
}

/// What the movement needs from the rest of the program.
pub trait Screen {
    /// Copies lines of the new screen, whose first line goes to the line `top` of the memory.
    fn copy(&mut self, lines: Range<i32>, top: i32);
    /// Makes this line of the memory the top of the screen, from the next frame.
    fn show(&mut self, line: i32) -> io::Result<()>;
    fn wait_frame(&mut self);
    fn key_waiting(&mut self) -> bool;
}

/// Moves the picture and returns how many frames it took.
pub fn run(slide: &Slide, screen: &mut impl Screen) -> io::Result<u32> {
    let (mut begin, mut time, mut done) = (Instant::now(), TIME, 0.0);
    let (mut at, mut shared, mut frames) = (0, slide.shared(), 0);
    let mut hurried = false;
    loop {
        let frame = Instant::now();
        if !hurried && screen.key_waiting() {
            // The rest of the way, from where it is.
            hurried = true;
            done = part(done, begin, time);
            (begin, time) = (frame, HURRY);
        }
        let now = part(done, begin, time);
        let next = slide.at(now);
        screen.copy(slide.arriving(at, next), slide.to());
        screen.show(slide.from + next)?;
        (at, frames) = (next, frames + 1);
        if now >= 1.0 {
            break;
        }
        while !shared.is_empty() && frame.elapsed() < SPARE {
            let end = (shared.start + 16).min(shared.end);
            screen.copy(shared.start..end, slide.to());
            shared.start = end;
        }
        screen.wait_frame();
    }
    screen.copy(shared, slide.to());
    Ok(frames)
}

/// Copies the screen to another place and shows it there. False when something else came up.
pub fn copy_away(screen: &mut impl Screen, h: i32, place: i32) -> io::Result<bool> {
    for y in (0..h).step_by(32) {
        if screen.key_waiting() {
            return Ok(false);
        }
        screen.copy(y..(y + 32).min(h), place);
    }
    screen.show(place)?;
    screen.wait_frame(); // until then the old place is still on screen
    Ok(true)
}

/// How much of the way is done when the next frame is shown.
fn part(done: f32, begin: Instant, time: Duration) -> f32 {
    done + (1.0 - done) * ((begin.elapsed() + FRAME).as_secs_f32() / time.as_secs_f32()).min(1.0)
}

fn fits(top: i32, h: i32, lines: i32) -> bool {
    top >= 0 && top + h <= lines
}

/// Whether there is memory to slide at all, and not only once in a while.
pub fn possible(h: i32, lines: i32) -> bool {
    lines >= 3 * h
}

/// Where to put a copy of the screen, out of sight, so that it can go `by` lines either way.
/// None when it already can.
pub fn better(top: i32, by: i32, h: i32, lines: i32) -> Option<i32> {
    let by = by.abs();
    if !possible(h, lines) || (fits(top - by, h, lines) && fits(top + by, h, lines)) {
        return None;
    }
    // As far from both ends as the visible screen allows.
    let middle = (lines - h) / 2;
    let places = [middle, top - h, top + h];
    let free = |p: &i32| (p - top).abs() >= h && fits(p - by, h, lines) && fits(p + by, h, lines);
    places.into_iter().find(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pretend video memory: whose each line is, 0 nobody, 1 old and 2 new.
    struct Memory {
        lines: Vec<u8>,
        top: i32,
        /// A key comes when this many frames were shown.
        key: u32,
        frames: u32,
    }

    impl Screen for Memory {
        fn copy(&mut self, lines: Range<i32>, top: i32) {
            assert!(lines.is_empty() || (lines.start >= 0 && lines.end <= 100), "{lines:?}");
            lines.for_each(|y| self.lines[(top + y) as usize] = 2);
        }

        fn show(&mut self, line: i32) -> io::Result<()> {
            let top = line as usize;
            assert!(self.lines[top..top + 100].iter().all(|&l| l != 0), "{line} was not ready");
            (self.top, self.frames) = (line, self.frames + 1);
            Ok(())
        }

        fn wait_frame(&mut self) {
            std::thread::sleep(FRAME);
        }

        fn key_waiting(&mut self) -> bool {
            self.frames >= self.key
        }
    }

    #[test]
    fn what_comes_into_view_was_copied_before() {
        for by in [56, -56, 99, -1] {
            for key in [u32::MAX, 3] {
                let mut screen = Memory { lines: vec![0; 320], top: 110, key, frames: 0 };
                screen.lines[110..210].fill(1);
                let slide = Slide::new(110, by, 100, 320).unwrap();
                let begin = Instant::now();
                let frames = run(&slide, &mut screen).unwrap();
                assert!(frames > 2 && begin.elapsed() < 2 * TIME, "{by}: {frames} frames");
                assert_eq!(screen.top, slide.to());
                let top = slide.to() as usize;
                assert!(screen.lines[top..top + 100].iter().all(|&l| l == 2), "{by}: the new screen is whole");
            }
        }
        let mut screen = Memory { lines: vec![0; 320], top: 166, key: u32::MAX, frames: 0 };
        assert!(copy_away(&mut screen, 100, 66).unwrap());
        assert_eq!(screen.top, 66);
        screen.key = 0;
        assert!(!copy_away(&mut screen, 100, 166).unwrap(), "a key comes first");
        assert_eq!(screen.top, 66);
    }

    #[test]
    fn stays_inside_the_memory() {
        assert_eq!(Slide::new(0, -1, 100, 320), None);
        assert_eq!(Slide::new(170, 51, 100, 320), None);
        assert_eq!(Slide::new(110, 100, 100, 320), None);
        assert_eq!(Slide::new(0, 500, 1080, 2160), None);
        assert_eq!(better(0, 50, 1080, 2160), None);
        // The screens in use, with the distance between rows of each: always a place for the next one.
        for (h, lines, by) in [(720, 3240, 420), (1024, 3240, 573), (768, 4050, 450)] {
            for turn in 0..512 {
                let mut top = 0;
                for step in 0..9 {
                    if let Some(place) = better(top, by, h, lines) {
                        assert!((place - top).abs() >= h, "out of sight");
                        top = place;
                    }
                    let by = if turn >> step & 1 == 1 { by } else { -by };
                    top = Slide::new(top, by, h, lines).unwrap_or_else(|| panic!("{h}: stuck at {top}")).to();
                }
            }
        }
    }
}
