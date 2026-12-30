//! Turns sound into the numbers the models were trained on: 40 bands, 100 times a second.
//!
//! The models expect exactly what TensorFlow's "micro frontend" computes. This is written from its
//! published method: log-mel bands, removal of steady noise, and per-channel level control after Wang et
//! al., "Trainable Frontend For Robust and Far-Field Keyword Spotting", ICASSP 2017. The original counts in
//! whole numbers; this uses fractions and rounds where the original does. Differences from it are measured
//! in `docs/wake-word.md`.

use e5_audio::fft::{BINS, Fft, SIZE};

/// Bands in one set of features.
pub const BANDS: usize = 40;
/// Samples between sets: 10 ms.
pub const STEP: usize = 160;
/// Samples each set looks at: 30 ms.
const WINDOW: usize = 480;

const LOWEST_HZ: f32 = 125.0;
const HIGHEST_HZ: f32 = 7500.0;
/// How fast the noise estimate follows, for even and odd bands.
const FOLLOW: [f32; 2] = [0.025, 0.06];
/// Part of a band that is always kept.
const KEEP: f32 = 0.05;
const LEVEL_STRENGTH: f32 = 0.95;
const LEVEL_OFFSET: f32 = 80.0;
/// Fraction steps before the logarithm.
const STEPS: f32 = 64.0;

/// Feature calculation, with its memory of past sound.
#[derive(Clone, Debug)]
pub struct Features {
    fft: Fft,
    window: [f32; WINDOW],
    /// For each frequency, the band it rises into and how much of it belongs there.
    weights: [(usize, f32); BINS],
    noise: [f32; BANDS],
    sound: [f32; WINDOW],
    filled: usize,
}

impl Default for Features {
    fn default() -> Self {
        let mel = |hz: f32| 1127.0 * (1.0 + hz / 700.0).ln();
        let (low, high) = (mel(LOWEST_HZ), mel(HIGHEST_HZ));
        let space = (high - low) / (BANDS + 1) as f32;
        Self {
            fft: Fft::default(),
            window: std::array::from_fn(|i| {
                0.5 - 0.5 * (std::f32::consts::TAU * (i as f32 + 0.5) / WINDOW as f32).cos()
            }),
            weights: std::array::from_fn(|k| {
                let place = (mel(k as f32 * 16_000.0 / SIZE as f32) - low) / space;
                if place <= 0.0 || place >= (BANDS + 1) as f32 {
                    return (usize::MAX, 0.0);
                }
                (place as usize, place.fract())
            }),
            noise: [0.0; BANDS],
            sound: [0.0; WINDOW],
            filled: 0,
        }
    }
}

impl Features {
    /// Takes samples as 16-bit numbers and calls `each` for every finished set of features.
    pub fn add(&mut self, samples: &[i16], mut each: impl FnMut(&[f32; BANDS])) {
        for sample in samples {
            self.sound[self.filled] = f32::from(*sample);
            self.filled += 1;
            if self.filled == WINDOW {
                each(&self.set());
                self.sound.copy_within(STEP.., 0);
                self.filled = WINDOW - STEP;
            }
        }
    }

    fn set(&mut self) -> [f32; BANDS] {
        let mut x = [0.0; SIZE];
        for ((x, s), w) in x.iter_mut().zip(&self.sound).zip(&self.window) {
            *x = s * w;
        }
        let power = self.fft.forward(&x).power();
        let mut bands = [0.0; BANDS];
        for (p, &(band, part)) in power.iter().zip(&self.weights) {
            if band < BANDS {
                bands[band] += p * part;
            }
            if let Some(below) = band.checked_sub(1).filter(|b| *b < BANDS) {
                bands[below] += p * (1.0 - part);
            }
        }
        std::array::from_fn(|i| {
            // One step of the original's scale is 8 of these, because it divides inside its transform.
            let level = (bands[i].sqrt() / 8.0).floor() * 8.0;
            let noise = &mut self.noise[i];
            *noise += FOLLOW[i % 2] * (level - *noise);
            let left = (level - noise.min(level)).max(level * KEEP);
            let evened = left * (*noise + LEVEL_OFFSET).powf(-LEVEL_STRENGTH);
            let bent = if evened < 2.0 { evened * evened / 4.0 } else { evened - 1.0 };
            let whole = (bent * STEPS).floor();
            if whole < 1.0 { 0.0 } else { (STEPS * (whole * 8.0).ln()).round() * (10.0 / 256.0) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(samples: &[i16]) -> Vec<[f32; BANDS]> {
        let mut out = Vec::new();
        Features::default().add(samples, |f| out.push(*f));
        out
    }

    #[test]
    fn a_tone_lands_in_its_band_and_timing_is_right() {
        let tone = |hz: f32| -> Vec<i16> {
            (0..16_000).map(|i| ((i as f32 * hz / 16_000.0 * std::f32::consts::TAU).sin() * 3000.0) as i16).collect()
        };
        let mut last = 0;
        for hz in [200.0, 500.0, 1000.0, 3000.0, 7000.0] {
            let all = run(&tone(hz));
            assert_eq!(all.len(), 98);
            let f = all[1];
            let top = (0..BANDS).max_by(|a, b| f[*a].total_cmp(&f[*b])).unwrap();
            assert!(top > last || last == 0, "{hz} Hz in band {top}");
            last = top;
            assert!(all[97][top] < all[1][top], "a steady tone fades");
        }
        assert!(run(&[0; 16_000]).iter().flatten().all(|v| *v == 0.0));
    }

    #[test]
    fn pieces_give_the_same_as_the_whole() {
        let mut seed = 5u32;
        let noise: Vec<i16> = (0..5000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as i16
            })
            .collect();
        let (mut f, mut out) = (Features::default(), Vec::new());
        noise.chunks(77).for_each(|c| f.add(c, |s| out.push(*s)));
        assert_eq!(out, run(&noise));
        assert!(out.iter().flatten().all(|v| v.is_finite() && (0.0..30.0).contains(v)));
    }
}
