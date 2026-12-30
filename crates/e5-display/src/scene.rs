//! Ready-made pictures: the time, a countdown and the volume.

use crate::font;
use crate::frame::{COLS, Frame};
use crate::text::{draw_glyph, draw_text, text_width};

/// Twelve- or twenty-four-hour clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HourMode {
    /// 00:00 to 23:59, always four digits.
    #[default]
    H24,
    /// 12:00 to 11:59 with no leading zero. The display has no AM/PM light.
    H12,
}

/// What the clock shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockFace {
    /// Local hour and minute, or `None` while the time is not trusted.
    pub time: Option<(u8, u8)>,
    /// Twelve or twenty-four hours.
    pub mode: HourMode,
    /// Whether the colon is lit now.
    pub colon: bool,
}

/// Left edges of the four large digits. The colon is in column 10.
const DIGIT_X: [i32; 4] = [0, 5, 12, 17];

fn pair_face(left: Option<u8>, right: Option<u8>, blank_leading_zero: bool, colon: bool) -> Frame {
    let mut frame = Frame::new();
    let digits = [left.map(|v| v / 10), left.map(|v| v % 10), right.map(|v| v / 10), right.map(|v| v % 10)];
    for (i, (&x, value)) in DIGIT_X.iter().zip(digits).enumerate() {
        if i == 0 && blank_leading_zero && value == Some(0) {
            continue;
        }
        draw_glyph(&mut frame, value.map_or(&font::DASH, font::digit), x, 255);
    }
    if colon {
        frame.set(10, 1, 255);
        frame.set(10, 3, 255);
    }
    frame
}

/// Draws the time, or dashes if it is unknown or out of range.
pub fn clock_face(face: ClockFace) -> Frame {
    let Some((hour, minute)) = face.time.filter(|&(h, m)| h < 24 && m < 60) else {
        return pair_face(None, None, false, face.colon);
    };
    match face.mode {
        HourMode::H24 => pair_face(Some(hour), Some(minute), false, face.colon),
        HourMode::H12 => pair_face(Some((hour + 11) % 12 + 1), Some(minute), true, face.colon),
    }
}

/// Draws the time left: `MM:SS` below an hour, `1H05` from an hour up.
///
/// The two forms differ so that an hour and five minutes cannot be read as one minute five.
pub fn countdown_face(seconds_left: u32) -> Frame {
    if seconds_left < 3600 {
        return pair_face(Some((seconds_left / 60) as u8), Some((seconds_left % 60) as u8), false, true);
    }
    let minutes = seconds_left.div_ceil(60).min(99 * 60 + 59);
    let text = format!("{}H{:02}", minutes / 60, minutes % 60);
    let mut frame = Frame::new();
    draw_text(&mut frame, &text, (COLS as i32 - text_width(&text)) / 2, 255);
    frame
}

/// Draws the volume as a bar that grows from the left, 0 to 100.
pub fn volume_face(percent: u8) -> Frame {
    let mut frame = Frame::new();
    let steps = COLS * 5;
    let lit = usize::from(percent.min(100)) * steps / 100;
    for step in 0..steps {
        let (x, height) = ((step / 5) as i32, step % 5);
        if step < lit {
            frame.set(x, 4 - height as i32, 255);
        } else if height == 0 {
            frame.set(x, 4, 40);
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(time: Option<(u8, u8)>, mode: HourMode) -> String {
        clock_face(ClockFace { time, mode, colon: true }).to_ascii()
    }

    #[test]
    fn golden_time() {
        assert_eq!(
            face(Some((12, 37)), HourMode::H24),
            concat!(
                ".##...###....###.#### .\n",
                "..#.....#.#....#....#\n",
                "..#...##......##...#.\n",
                "..#..#....#....#...#.\n",
                "..##.####...###....#. .\n"
            )
        );
    }

    #[test]
    fn hour_modes() {
        assert_eq!(face(Some((0, 5)), HourMode::H12), face(Some((12, 5)), HourMode::H24));
        assert_eq!(face(Some((23, 5)), HourMode::H12), face(Some((11, 5)), HourMode::H24));
        let one = clock_face(ClockFace { time: Some((13, 0)), mode: HourMode::H12, colon: true });
        assert!((0..4).all(|x| (0..5).all(|y| one.get(x, y) == 0)), "no leading zero");
    }

    #[test]
    fn unknown_or_invalid_time_is_dashes() {
        let dashes = face(None, HourMode::H24);
        assert_eq!(dashes.matches('#').count(), 18);
        assert_eq!(face(Some((24, 0)), HourMode::H24), dashes);
        assert_eq!(face(Some((0, 60)), HourMode::H12), dashes);
    }

    #[test]
    fn every_minute_is_a_different_picture() {
        let all: std::collections::BTreeSet<String> =
            (0..1440u16).map(|m| face(Some(((m / 60) as u8, (m % 60) as u8)), HourMode::H24)).collect();
        assert_eq!(all.len(), 1440);
    }

    #[test]
    fn countdown_forms_cannot_be_confused() {
        assert_ne!(countdown_face(65), countdown_face(3900));
        assert_eq!(countdown_face(3599), pair_face(Some(59), Some(59), false, true));
        assert_eq!(countdown_face(u32::MAX), countdown_face((99 * 60 + 59) * 60));
        assert!(!countdown_face(0).is_dark());
    }

    #[test]
    fn volume_grows_and_is_never_blank() {
        let count = |p| volume_face(p).to_chips(255).iter().flatten().filter(|v| **v == 255).count();
        assert!(!volume_face(0).is_dark());
        assert_eq!((count(0), count(100), count(255)), (0, 105, 105));
        assert!((1..=100).all(|p| count(p) >= count(p - 1)));
    }
}
