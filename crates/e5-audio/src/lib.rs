//! Microphone processing: echo cancelling, noise reduction and level control.
//!
//! One channel at 16 kHz. The methods come from published papers and are written from their equations; each
//! module names its source. All limits here are for the *microphone* signal. Nothing here protects the
//! speaker, and nothing here has been tuned on, or tested with, an Echo.

pub mod chain;
pub mod fft;
pub mod kalman;
pub mod level;
pub mod nlms;
pub mod suppress;
pub mod wav;

pub use chain::{Chain, Method};

/// Samples per second.
pub const RATE: usize = 16_000;
/// Samples handled at once: 16 ms.
pub const HOP: usize = 256;

/// One block of samples, from -1 to 1.
pub type Block = [f32; HOP];

/// Removes from the microphone signal what the loudspeaker played.
pub trait Canceller {
    /// Processes one block. `echo` receives the estimated echo.
    fn process(&mut self, reference: &Block, microphone: &Block, output: &mut Block, echo: &mut Block);
}
