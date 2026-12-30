//! The picture and its mapping to the three LED driver chips.

/// Matrix columns, left to right.
pub const COLS: usize = 21;
/// Matrix rows, top to bottom.
pub const ROWS: usize = 5;
/// LEDs in total: the matrix and the two dots.
pub const LEDS: usize = COLS * ROWS + 2;
/// LED driver chips.
pub const CHIPS: usize = 3;
/// Channels on each chip.
pub const CHIP_CHANNELS: usize = 36;

/// The two single LEDs at the far right of the display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    /// Upper dot: a countdown is running.
    Timer,
    /// Lower dot: an alarm is set.
    Alarm,
}

/// One picture. Each LED has an intensity from 0 (off) to 255.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    leds: [u8; LEDS],
}

impl Default for Frame {
    fn default() -> Self {
        Self::new()
    }
}

impl Frame {
    /// An all-dark picture.
    pub const fn new() -> Self {
        Self { leds: [0; LEDS] }
    }

    fn index(x: i32, y: i32) -> Option<usize> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        (x < COLS && y < ROWS).then_some(x * ROWS + y)
    }

    /// Sets a matrix LED. Positions outside the matrix are ignored, so callers can draw partly off-screen.
    pub fn set(&mut self, x: i32, y: i32, value: u8) {
        if let Some(i) = Self::index(x, y) {
            self.leds[i] = value;
        }
    }

    /// Reads a matrix LED; 0 outside the matrix.
    pub fn get(&self, x: i32, y: i32) -> u8 {
        Self::index(x, y).map_or(0, |i| self.leds[i])
    }

    /// Sets one of the two dots.
    pub fn set_dot(&mut self, dot: Dot, value: u8) {
        self.leds[Self::dot_index(dot)] = value;
    }

    /// Reads one of the two dots.
    pub fn dot(&self, dot: Dot) -> u8 {
        self.leds[Self::dot_index(dot)]
    }

    const fn dot_index(dot: Dot) -> usize {
        match dot {
            Dot::Timer => COLS * ROWS,
            Dot::Alarm => COLS * ROWS + 1,
        }
    }

    /// True if no LED is lit.
    pub fn is_dark(&self) -> bool {
        self.leds.iter().all(|&v| v == 0)
    }

    /// Channel values for the three chips at an overall `level`.
    ///
    /// LED `n` is wired to channel `n + 1` counted across the chips; channel 0 is not connected.
    /// A lit LED never rounds down to dark unless `level` is 0.
    pub fn to_chips(&self, level: u8) -> [[u8; CHIP_CHANNELS]; CHIPS] {
        let mut chips = [[0; CHIP_CHANNELS]; CHIPS];
        for (led, &value) in self.leds.iter().enumerate() {
            let slot = led + 1;
            chips[slot / CHIP_CHANNELS][slot % CHIP_CHANNELS] = scale(value, level);
        }
        chips
    }

    /// The matrix as text, one line a row, for tests and terminals. Dots are shown at the end of rows 0 and 4.
    pub fn to_ascii(&self) -> String {
        let mark = |v: u8| if v == 0 { '.' } else { '#' };
        let mut out = String::with_capacity((COLS + 3) * ROWS);
        for y in 0..ROWS as i32 {
            out.extend((0..COLS as i32).map(|x| mark(self.get(x, y))));
            match y {
                0 => out.extend([' ', mark(self.dot(Dot::Timer))]),
                4 => out.extend([' ', mark(self.dot(Dot::Alarm))]),
                _ => {}
            }
            out.push('\n');
        }
        out
    }
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "\n{}", self.to_ascii())
    }
}

fn scale(value: u8, level: u8) -> u8 {
    if value == 0 || level == 0 {
        return 0;
    }
    let product = u32::from(value) * u32::from(level);
    ((product + 127) / 255).max(1) as u8
}

/// The kernel's `frame` attribute format: two hex digits a channel.
pub fn encode_hex(chip: &[u8; CHIP_CHANNELS]) -> [u8; CHIP_CHANNELS * 2] {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0; CHIP_CHANNELS * 2];
    for (pair, value) in out.as_chunks_mut::<2>().0.iter_mut().zip(chip) {
        pair[0] = DIGITS[usize::from(value >> 4)];
        pair[1] = DIGITS[usize::from(value & 15)];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (chip, channel) of the single lit LED.
    fn lit(frame: &Frame) -> Vec<(usize, usize)> {
        let chips = frame.to_chips(255);
        let all = chips.iter().enumerate();
        all.flat_map(|(c, ch)| ch.iter().enumerate().filter(|(_, v)| **v > 0).map(move |(i, _)| (c, i))).collect()
    }

    fn one(x: i32, y: i32) -> Frame {
        let mut f = Frame::new();
        f.set(x, y, 255);
        f
    }

    #[test]
    fn corners_match_the_reported_wiring() {
        assert_eq!(lit(&one(0, 0)), [(0, 1)]);
        assert_eq!(lit(&one(0, 4)), [(0, 5)]);
        assert_eq!(lit(&one(6, 4)), [(0, 35)]);
        assert_eq!(lit(&one(7, 0)), [(1, 0)]);
        assert_eq!(lit(&one(14, 0)), [(1, 35)]);
        assert_eq!(lit(&one(14, 1)), [(2, 0)]);
        assert_eq!(lit(&one(20, 4)), [(2, 33)]);
        let mut f = Frame::new();
        f.set_dot(Dot::Timer, 255);
        assert_eq!(lit(&f), [(2, 34)]);
        let mut f = Frame::new();
        f.set_dot(Dot::Alarm, 255);
        assert_eq!(lit(&f), [(2, 35)]);
    }

    #[test]
    fn every_led_has_its_own_channel() {
        let mut seen = std::collections::BTreeSet::new();
        for x in 0..COLS as i32 {
            for y in 0..ROWS as i32 {
                let at = lit(&one(x, y));
                assert_eq!(at.len(), 1);
                assert!(seen.insert(at[0]));
            }
        }
        assert_eq!(seen.len(), 105);
        assert!(!seen.contains(&(0, 0)), "channel 0 is not wired");
    }

    #[test]
    fn off_screen_is_ignored() {
        for (x, y) in [(-1, 0), (0, -1), (21, 0), (0, 5), (i32::MIN, i32::MAX)] {
            assert!(one(x, y).is_dark());
            assert_eq!(one(0, 0).get(x, y), 0);
        }
    }

    #[test]
    fn dim_pixels_stay_visible_and_zero_is_dark() {
        let f = one(3, 3);
        assert_eq!(f.to_chips(1).iter().flatten().filter(|v| **v == 1).count(), 1);
        assert!(f.to_chips(0).iter().flatten().all(|v| *v == 0));
        for v in 1..=255u8 {
            assert_eq!(scale(v, 255), v);
        }
    }

    #[test]
    fn hex_is_seventy_two_digits() {
        let mut chip = [0; CHIP_CHANNELS];
        chip[1] = 0xaf;
        chip[35] = 0x05;
        let hex = String::from_utf8(encode_hex(&chip).to_vec()).unwrap();
        assert_eq!(hex.len(), 72);
        assert!(hex.starts_with("00af00") && hex.ends_with("0005"));
    }
}
