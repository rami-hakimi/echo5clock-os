//! Text layout and scrolling.

use crate::font::{self, Glyph, HEIGHT};
use crate::frame::{COLS, Frame};

pub(crate) fn draw_glyph(frame: &mut Frame, glyph: &Glyph, x: i32, value: u8) {
    for gx in 0..usize::from(glyph.width) {
        for y in 0..HEIGHT {
            if glyph.lit(gx, y) {
                frame.set(x.saturating_add(gx as i32), y as i32, value);
            }
        }
    }
}

/// Width of `text` in columns, with one dark column between characters.
pub fn text_width(text: &str) -> i32 {
    let total: usize = text.chars().map(|c| usize::from(font::glyph(c).width) + 1).sum();
    i32::try_from(total.saturating_sub(1)).unwrap_or(i32::MAX)
}

/// Draws `text` with its left edge at `x`, which may be off-screen.
pub fn draw_text(frame: &mut Frame, text: &str, x: i32, value: u8) {
    let mut x = i64::from(x);
    for c in text.chars() {
        if x >= COLS as i64 {
            break;
        }
        let glyph = font::glyph(c);
        if x + i64::from(glyph.width) > 0 {
            draw_glyph(frame, glyph, x as i32, value);
        }
        x += i64::from(glyph.width) + 1;
    }
}

/// A message on the display. Short text stands still in the middle; long text runs right to left once.
#[derive(Clone, Debug)]
pub struct Scroller {
    text: String,
    width: i32,
    step_ms: u32,
    hold_ms: u32,
}

impl Scroller {
    /// Longest message accepted, in characters. Longer text is cut.
    pub const MAX_CHARS: usize = 256;

    /// `step_ms` is the time for one column. `hold_ms` is how long text that fits stays up.
    pub fn new(text: &str, step_ms: u32, hold_ms: u32) -> Self {
        let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(Self::MAX_CHARS).collect();
        let width = text_width(&text);
        Self { text, width, step_ms: step_ms.max(1), hold_ms }
    }

    /// Whether the text needs to scroll.
    pub fn scrolls(&self) -> bool {
        self.width > COLS as i32
    }

    /// How long one showing takes. Zero for empty text.
    pub fn duration_ms(&self) -> u64 {
        if self.width == 0 {
            0
        } else if self.scrolls() {
            // From just off the right edge until the last column has left on the left.
            (self.width as u64 + COLS as u64 - 1) * u64::from(self.step_ms)
        } else {
            u64::from(self.hold_ms)
        }
    }

    /// The picture `elapsed_ms` after the start, or `None` once the message is over.
    pub fn frame(&self, elapsed_ms: u64) -> Option<Frame> {
        if elapsed_ms >= self.duration_ms() {
            return None;
        }
        let x = if self.scrolls() {
            COLS as i32 - 1 - (elapsed_ms / u64::from(self.step_ms)) as i32
        } else {
            (COLS as i32 - self.width) / 2
        };
        let mut frame = Frame::new();
        draw_text(&mut frame, &self.text, x, 255);
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_centred_and_ends() {
        let s = Scroller::new("HI", 50, 2000);
        assert!(!s.scrolls());
        let f = s.frame(0).unwrap();
        assert_eq!(f, s.frame(1999).unwrap());
        assert!(s.frame(2000).is_none());
        // H(3) gap I(1) = 5 columns, so it starts at column 8.
        assert_eq!((f.get(7, 0), f.get(8, 0), f.get(12, 0), f.get(13, 0)), (0, 255, 255, 0));
    }

    #[test]
    fn long_text_enters_right_and_leaves_left() {
        let s = Scroller::new("HELLO WORLD", 10, 0);
        assert!(s.scrolls());
        let first = s.frame(0).unwrap();
        assert!((0..20).all(|x| (0..5).all(|y| first.get(x, y) == 0)), "only the last column at first");
        assert_eq!(first.get(20, 0), 255);
        let last = s.frame(s.duration_ms() - 1).unwrap();
        assert!((1..21).all(|x| (0..5).all(|y| last.get(x, y) == 0)), "only the first column at the end");
        assert!(!last.is_dark());
        assert!(s.frame(s.duration_ms()).is_none());
    }

    #[test]
    fn each_step_moves_one_column() {
        let s = Scroller::new("SCROLLING TEXT", 7, 0);
        for step in 0..s.duration_ms() / 7 - 1 {
            let (a, b) = (s.frame(step * 7).unwrap(), s.frame(step * 7 + 7).unwrap());
            for x in 0..20 {
                for y in 0..5 {
                    assert_eq!(a.get(x + 1, y), b.get(x, y), "step {step}");
                }
            }
        }
    }

    #[test]
    fn hostile_text_is_bounded() {
        let s = Scroller::new(&"W".repeat(1_000_000), 1, 1);
        assert_eq!(s.text.len(), Scroller::MAX_CHARS);
        assert!(Scroller::new("", 1, 1000).frame(0).is_none());
        assert_eq!(Scroller::new("a\nb\0", 1, 1).text, "a b ");
        let mut f = Frame::new();
        draw_text(&mut f, "ABC", i32::MAX, 255);
        draw_text(&mut f, "ABC", i32::MIN, 255);
        assert!(f.is_dark());
    }
}
