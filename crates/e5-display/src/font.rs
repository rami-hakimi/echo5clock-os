//! Two pixel fonts drawn for this project: large digits for the clock and a small set for text.
//!
//! The rule behind the shapes: round parts are cut at the top left and bottom right only, which gives the
//! digits a slight forward lean. How much they still overlap with other projects' fonts was measured; see
//! `docs/provenance.md`.

/// Glyph height. Both fonts fill the display.
pub const HEIGHT: usize = 5;

/// One character: `width` columns, five rows, bit 7 leftmost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    /// Columns used.
    pub width: u8,
    rows: [u8; HEIGHT],
}

impl Glyph {
    /// Whether the pixel at `x`, `y` is lit. False outside the glyph.
    pub fn lit(&self, x: usize, y: usize) -> bool {
        x < usize::from(self.width) && y < HEIGHT && self.rows[y] & (0x80 >> x) != 0
    }
}

/// Reads a glyph drawn as text, rows separated by spaces. Runs at compile time, so a badly drawn glyph
/// does not build.
const fn draw(art: &str) -> Glyph {
    let art = art.as_bytes();
    let (mut rows, mut width) = ([0u8; HEIGHT], 0usize);
    let (mut i, mut x, mut y) = (0, 0, 0);
    while i <= art.len() {
        if i == art.len() || art[i] == b' ' {
            if y == 0 {
                width = x;
            }
            assert!(x == width && y < HEIGHT, "uneven glyph");
            y += 1;
            x = 0;
        } else {
            assert!(x < 8 && (art[i] == b'#' || art[i] == b'.'), "bad glyph");
            if art[i] == b'#' {
                rows[y] |= 0x80 >> x;
            }
            x += 1;
        }
        i += 1;
    }
    assert!(y == HEIGHT, "a glyph has five rows");
    Glyph { width: width as u8, rows }
}

/// Large 4x5 digits. Four of them, a colon and the gaps fill the 21 columns exactly.
const DIGITS: [Glyph; 10] = [
    draw(".### #..# #..# #..# ###."),
    draw(".##. ..#. ..#. ..#. ..##"),
    draw(".### ...# .##. #... ####"),
    draw(".### ...# ..## ...# ###."),
    draw("#... #.#. #### ..#. ..#."),
    draw(".### #... ###. ...# ###."),
    draw(".### #... #### #..# ###."),
    draw("#### ...# ..#. ..#. ..#."),
    draw(".### #..# .##. #..# ###."),
    draw(".### #..# #### ...# ###."),
];

/// Large dash, shown while the time is not known.
pub const DASH: Glyph = draw(".... .... #### .... ....");

/// Shown for characters the font does not have.
const UNKNOWN: Glyph = draw("### ### ### ### ###");

/// A large digit. Values above 9 give the dash.
pub fn digit(value: u8) -> &'static Glyph {
    DIGITS.get(usize::from(value)).unwrap_or(&DASH)
}

/// A character of the small text font. Lower case is drawn as upper case.
pub fn glyph(c: char) -> &'static Glyph {
    macro_rules! table {
        ($($c:literal => $art:literal),* $(,)?) => {
            match c.to_ascii_uppercase() {
                $($c => { const G: Glyph = draw($art); &G })*
                _ => &UNKNOWN,
            }
        };
    }
    table! {
        ' ' => ".. .. .. .. ..",
        'A' => ".## #.# ### #.# #.#",
        'B' => "### #.# ##. #.# ##.",
        'C' => ".## #.. #.. #.. ###",
        'D' => "### #.# #.# #.# ##.",
        'E' => "### #.. ### #.. ###",
        'F' => "### #.. ### #.. #..",
        'G' => ".## #.. #.# #.# ###",
        'H' => "#.# #.# ### #.# #.#",
        'I' => "# # # # #",
        'J' => "..# ..# ..# ..# ##.",
        'K' => "#.. #.# ##. #.# #.#",
        'L' => "#.. #.. #.. #.. ###",
        'M' => ".#### #.#.# #.#.# #.#.# #.#.#",
        'N' => "### #.# #.# #.# #.#",
        'O' => "### #.# #.# #.# ###",
        'P' => "### #.# ### #.. #..",
        'Q' => "### #.# #.# ### ..#",
        'R' => "### #.# ##. #.# #.#",
        'S' => ".## #.. ### ..# ##.",
        'T' => "### .#. .#. .#. .#.",
        'U' => "#.# #.# #.# #.# .##",
        'V' => "#.# #.# #.# .#. .#.",
        'W' => "#.#.# #.#.# #.#.# #.#.# ####.",
        'X' => "#.# .#. .#. .#. #.#",
        'Y' => "#.# #.# .## ..# ##.",
        'Z' => "### ..# .#. #.. ###",
        '0' => ".## #.# #.# #.# ##.",
        '1' => ".# ## .# .# .#",
        '2' => "##. ..# .#. #.. ###",
        '3' => "### ..# .## ..# ##.",
        '4' => "#.. #.# ### ..# ..#",
        '5' => "### #.. ##. ..# ##.",
        '6' => ".## #.. ### #.# ##.",
        '7' => "### ..# ..# .#. .#.",
        '8' => ".## #.# ### #.# ##.",
        '9' => ".## #.# ### ..# ##.",
        '.' => ". . . . #",
        ',' => ".. .. .. .# #.",
        ':' => ". # . # .",
        ';' => ".. .# .. .# #.",
        '!' => "# # # . #",
        '?' => "##. ..# .#. ... .#.",
        '\'' => "# # . . .",
        '"' => "#.# #.# ... ... ...",
        '-' => "... ... ### ... ...",
        '_' => "... ... ... ... ###",
        '+' => "... .#. ### .#. ...",
        '=' => "... ### ... ### ...",
        '*' => "... #.# .#. #.# ...",
        '/' => "..# ..# .#. #.. #..",
        '\\' => "#.. #.. .#. ..# ..#",
        '|' => "# # # # #",
        '(' => ".# #. #. #. .#",
        ')' => "#. .# .# .# #.",
        '[' => "## #. #. #. ##",
        ']' => "## .# .# .# ##",
        '{' => ".## .#. #.. .#. .##",
        '}' => "##. .#. ..# .#. ##.",
        '<' => "..# .#. #.. .#. ..#",
        '>' => "#.. .#. ..# .#. #..",
        '%' => "#..# ..#. .#.. #..# ....",
        '#' => ".#.#. ##### .#.#. ##### .#.#.",
        '$' => ".## ##. .#. .## ##.",
        '&' => ".#.. #.#. .#.# #.#. .#.#",
        '@' => ".##. #..# #.## #... .##.",
        '^' => ".#. #.# ... ... ...",
        '`' => "#. .# .. .. ..",
        '~' => ".... .#.# #.#. .... ....",
        '\u{b0}' => "## ## .. .. ..",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_ascii_is_covered() {
        for c in ' '..='~' {
            assert!(glyph(c) != &UNKNOWN, "no glyph for {c:?}");
        }
        assert_ne!(glyph('\u{b0}'), &UNKNOWN);
        assert_eq!(glyph('\u{4e2d}'), &UNKNOWN);
    }

    #[test]
    fn digits_are_distinct_even_upside_down_where_it_matters() {
        for a in 0..10u8 {
            assert_eq!(digit(a).width, 4);
            for b in 0..a {
                assert_ne!(digit(a), digit(b), "{a} and {b} look alike");
            }
        }
        // 3 and 7 are the orientation test digits: turned by 180 degrees they are no other digit.
        for n in [3u8, 7] {
            let turned: Vec<bool> = (0..20).map(|i| digit(n).lit(3 - i % 4, 4 - i / 4)).collect();
            for other in 0..10u8 {
                let plain: Vec<bool> = (0..20).map(|i| digit(other).lit(i % 4, i / 4)).collect();
                assert_ne!(turned, plain, "{n} turned looks like {other}");
            }
        }
        assert_eq!(digit(10), &DASH);
    }

    #[test]
    fn letters_and_digits_are_distinct() {
        let all: Vec<char> = ('A'..='Z').chain('0'..='9').collect();
        for (i, &a) in all.iter().enumerate() {
            for &b in &all[..i] {
                assert_ne!(glyph(a), glyph(b), "{a} and {b} look alike");
            }
        }
        assert_eq!(glyph('q'), glyph('Q'));
    }
}
