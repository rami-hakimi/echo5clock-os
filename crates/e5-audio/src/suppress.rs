//! Reduces steady noise and what is left of the echo.
//!
//! A Wiener filter with the decision-directed estimate of Y. Ephraim and D. Malah (IEEE Trans. ASSP 32,
//! 1984). The noise level follows the quietest recent moments, a simple form of R. Martin's minimum
//! statistics (2001).

use std::f32::consts::PI;

use crate::fft::{BINS, Fft, SIZE};
use crate::{Block, HOP};

/// Never reduce by more than this, about 16 dB: complete silence sounds broken and hurts recognition.
const FLOOR: f32 = 0.16;
/// Leftover echo may be reduced more, by about 26 dB: it would be taken for speech.
const ECHO_FLOOR: f32 = 0.05;
/// Blocks in one search for the quietest moment, and searches remembered: 8 x 0.2 s.
const SEARCH: usize = 12;
const SEARCHES: usize = 8;
/// Neighbours on each side averaged before searching. This steadies the estimate without slowing it, so the
/// short gaps between syllables are enough to see the noise.
const SPREAD: usize = 3;
/// Smoothing over time for the search.
const SLOW: f32 = 0.5;
/// The quietest moment lies below the average noise by about this factor (from a simulation with noise).
const BIAS: f32 = 2.3;

/// The noise reducer. It delays the signal by one block.
#[derive(Clone, Debug)]
pub struct Suppressor {
    fft: Fft,
    window: [f32; SIZE],
    input: [f32; SIZE],
    echo: [f32; SIZE],
    tail: Block,
    smooth: [f32; BINS],
    wide: [f32; BINS],
    lowest: [[f32; BINS]; SEARCHES],
    count: usize,
    /// Share of the estimated echo that is still in the signal.
    leak: [f32; BINS],
    clean: [f32; BINS],
}

impl Default for Suppressor {
    fn default() -> Self {
        Self {
            fft: Fft::default(),
            // Square root of a Hann window, used twice: overlapping halves add up to one.
            window: std::array::from_fn(|i| (PI * (i as f32 + 0.5) / SIZE as f32).sin()),
            input: [0.0; SIZE],
            echo: [0.0; SIZE],
            tail: [0.0; HOP],
            smooth: [0.0; BINS],
            wide: [0.0; BINS],
            lowest: [[f32::MAX; BINS]; SEARCHES],
            count: 0,
            leak: [0.05; BINS],
            clean: [0.0; BINS],
        }
    }
}

impl Suppressor {
    /// Processes one block. `echo` is the canceller's estimate, or silence.
    pub fn process(&mut self, block: &mut Block, echo: &Block) {
        for (buffer, new) in [(&mut self.input, &*block), (&mut self.echo, echo)] {
            buffer.copy_within(HOP.., 0);
            buffer[HOP..].copy_from_slice(new);
        }
        let mut x = self.fft.forward(&std::array::from_fn(|i| self.input[i] * self.window[i]));
        let echo = self.fft.forward(&std::array::from_fn(|i| self.echo[i] * self.window[i])).power();
        let power = x.power();
        if self.count.is_multiple_of(SEARCH) {
            self.lowest[self.count / SEARCH % SEARCHES] = [f32::MAX; BINS];
        }
        let search = self.count / SEARCH % SEARCHES;
        self.count += 1;
        for k in 0..BINS {
            self.smooth[k] = if self.count == 1 { power[k] } else { 0.85 * self.smooth[k] + 0.15 * power[k] };
            let near = &power[k.saturating_sub(SPREAD)..(k + SPREAD + 1).min(BINS)];
            let near = near.iter().sum::<f32>() / near.len() as f32;
            self.wide[k] = if self.count == 1 { near } else { SLOW * self.wide[k] + (1.0 - SLOW) * near };
            self.lowest[search][k] = self.lowest[search][k].min(self.wide[k]);
            let noise = BIAS * self.lowest.iter().fold(f32::MAX, |least, l| least.min(l[k]));
            // Where echo is strong, the ratio of what is left to the estimate shows the leak. It falls faster
            // than it rises, so that speech is not taken for echo.
            if echo[k] > 4.0 * noise + 1e-9 {
                let seen = ((self.smooth[k] - noise).max(0.0) / echo[k]).min(1.0);
                let rate = if seen < self.leak[k] { 0.1 } else { 0.05 };
                self.leak[k] += rate * (seen - self.leak[k]);
            }
            let left = self.leak[k] * echo[k];
            let unwanted = noise + left + 1e-12;
            let now = (power[k] / unwanted - 1.0).max(0.0);
            let ratio = 0.95 * self.clean[k] / unwanted + 0.05 * now;
            let gain = (ratio / (1.0 + ratio)).max(if left > noise { ECHO_FLOOR } else { FLOOR });
            self.clean[k] = gain * gain * power[k];
            x.re[k] *= gain;
            x.im[k] *= gain;
        }
        let y = self.fft.inverse(&x);
        for i in 0..HOP {
            block[i] = self.tail[i] + y[i] * self.window[i];
            self.tail[i] = y[HOP + i] * self.window[HOP + i];
        }
    }
}
