//! Removes rumble and brings speech to an even level.

use crate::{Block, HOP, RATE};

/// Second-order high-pass at 90 Hz (Butterworth, bilinear transform).
#[derive(Clone, Debug)]
pub struct HighPass {
    b: [f32; 3],
    a: [f32; 2],
    s: [f32; 2],
}

impl Default for HighPass {
    fn default() -> Self {
        let k = (std::f32::consts::PI * 90.0 / RATE as f32).tan();
        let norm = 1.0 / (1.0 + std::f32::consts::SQRT_2 * k + k * k);
        Self {
            b: [norm, -2.0 * norm, norm],
            a: [2.0 * (k * k - 1.0) * norm, (1.0 - std::f32::consts::SQRT_2 * k + k * k) * norm],
            s: [0.0; 2],
        }
    }
}

impl HighPass {
    /// Processes one block.
    pub fn process(&mut self, block: &mut Block) {
        for v in block {
            let x = *v;
            let y = self.b[0] * x + self.s[0];
            self.s = [self.b[1] * x - self.a[0] * y + self.s[1], self.b[2] * x - self.a[1] * y];
            *v = y;
        }
    }
}

/// Speech is brought to about this level: -23 dB below full scale.
const TARGET: f32 = 0.07;
/// Most gain: 18 dB.
const MAX_GAIN: f32 = 8.0;
/// No sample leaves above this.
pub const CEILING: f32 = 0.9;

/// Slow automatic gain with a hard ceiling. For the microphone signal only; it is no speaker protection.
#[derive(Clone, Debug)]
pub struct Level {
    gain: f32,
    speech: f32,
    quiet: f32,
}

impl Default for Level {
    fn default() -> Self {
        Self { gain: 1.0, speech: 0.0, quiet: 1e-3 }
    }
}

impl Level {
    /// Processes one block.
    pub fn process(&mut self, block: &mut Block) {
        let rms = (block.iter().map(|v| v * v).sum::<f32>() / HOP as f32).sqrt();
        self.quiet = if rms < self.quiet { rms } else { (self.quiet * 1.002).min(0.02) }.max(1e-5);
        if rms > 4.0 * self.quiet && rms > 1e-3 {
            let rate = if rms > self.speech { 0.1 } else { 0.01 };
            self.speech += rate * (rms - self.speech);
            let wanted = (TARGET / self.speech.max(1e-4)).clamp(0.25, MAX_GAIN);
            self.gain += (wanted - self.gain) * if wanted < self.gain { 0.1 } else { 0.01 };
        }
        // Turn down at once if this block would pass the ceiling.
        let peak = block.iter().fold(0f32, |p, v| p.max(v.abs()));
        if peak * self.gain > CEILING {
            self.gain = CEILING / peak;
        }
        block.iter_mut().for_each(|v| *v = (*v * self.gain).clamp(-CEILING, CEILING));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_speech_is_raised_and_a_shout_stays_below_full_scale() {
        let mut level = Level::default();
        let tone =
            |i: usize, size: f32| -> Block { std::array::from_fn(|k| ((i * HOP + k) as f32 * 0.2).sin() * size) };
        let mut last = [0.0; HOP];
        for i in 0..1000 {
            // Speech with pauses, as the pauses tell it how quiet the room is.
            last = tone(i, if i % 10 < 3 && i < 990 { 1e-4 } else { 0.01 });
            level.process(&mut last);
        }
        let peak = |b: &Block| b.iter().fold(0f32, |p, v| p.max(v.abs()));
        assert!(peak(&last) > 0.05, "{}", peak(&last));
        let mut shout = tone(1000, 1.0);
        level.process(&mut shout);
        assert!((0.8..0.901).contains(&peak(&shout)), "{}", peak(&shout));
    }
}
