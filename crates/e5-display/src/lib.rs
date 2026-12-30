//! Hardware-independent renderer for the Echo Dot 5 with Clock display.
//!
//! The panel is a 21x5 matrix of single-colour LEDs plus a timer dot and an alarm dot. Everything here
//! is pure: pictures go in as numbers and text, and come out as three 36-byte chip frames.
//!
//! The LED order is a hardware fact reported by several owners; see `docs/phase-1-research.md` section 2.3.

pub mod brightness;
pub mod font;
pub mod frame;
pub mod scene;
pub mod text;

pub use brightness::{Dimmer, DimmerConfig};
pub use frame::{CHIP_CHANNELS, CHIPS, COLS, Dot, Frame, LEDS, ROWS, encode_hex};
pub use scene::{ClockFace, HourMode, clock_face, countdown_face, volume_face};
pub use text::{Scroller, draw_text, text_width};
