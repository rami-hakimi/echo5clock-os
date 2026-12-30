//! The whole path from microphone to speech recognition, and the choices to compare.

use crate::kalman::{FixedStep, Kalman};
use crate::level::{HighPass, Level};
use crate::nlms::Nlms;
use crate::suppress::Suppressor;
use crate::{Block, Canceller, HOP};

/// What to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Nothing, for comparison.
    Off,
    /// Time-domain canceller.
    Nlms,
    /// Frequency-domain canceller with a constant step.
    FixedStep,
    /// Kalman canceller.
    Kalman,
    /// Kalman canceller and noise reduction.
    KalmanClean,
    /// All of it: rumble filter, Kalman canceller, noise reduction and level.
    Full,
}

impl Method {
    /// All of them, simplest first.
    pub const ALL: [Self; 6] = [Self::Off, Self::Nlms, Self::FixedStep, Self::Kalman, Self::KalmanClean, Self::Full];
}

/// The chosen path.
pub struct Chain {
    canceller: Option<Box<dyn Canceller + Send>>,
    suppressor: Option<Box<Suppressor>>,
    rumble: Option<HighPass>,
    level: Option<Level>,
}

impl Chain {
    /// Builds a path.
    pub fn new(method: Method) -> Self {
        let full = method == Method::Full;
        Self {
            canceller: match method {
                Method::Off => None,
                Method::Nlms => Some(Box::new(Nlms::default())),
                Method::FixedStep => Some(Box::new(FixedStep::default())),
                _ => Some(Box::new(Kalman::default())),
            },
            suppressor: (full || method == Method::KalmanClean).then(Box::default),
            rumble: full.then(HighPass::default),
            level: full.then(Level::default),
        }
    }

    /// Processes one block. `reference` is what the loudspeaker plays, or silence.
    ///
    /// Samples that are not numbers are taken as silence, so that one bad value cannot spoil the filters.
    pub fn process(&mut self, reference: &Block, microphone: &Block) -> Block {
        let clean = |b: &Block| b.map(|v| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 });
        let (reference, mut signal) = (clean(reference), clean(microphone));
        let mut echo = [0.0; HOP];
        if let Some(rumble) = &mut self.rumble {
            rumble.process(&mut signal);
        }
        if let Some(canceller) = &mut self.canceller {
            let mut output = [0.0; HOP];
            canceller.process(&reference, &signal, &mut output, &mut echo);
            signal = output;
        }
        if let Some(suppressor) = &mut self.suppressor {
            suppressor.process(&mut signal, &echo);
        }
        if let Some(level) = &mut self.level {
            level.process(&mut signal);
        }
        signal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Random(u32);
    impl Random {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
        }
    }

    fn power(b: &[f32]) -> f32 {
        b.iter().map(|v| v * v).sum::<f32>() / b.len() as f32
    }

    fn db(ratio: f32) -> f32 {
        10.0 * ratio.max(1e-12).log10()
    }

    /// Noise played into a simulated room, with or without someone speaking from second 6 to 9. Returns the
    /// echo reduction before that and the damage during it, in dB.
    fn room(method: Method, change_path: bool) -> (f32, f32, f32) {
        let mut r = Random(3);
        let decay = |r: &mut Random| -> Vec<f32> {
            (0..1600).map(|i| if i < 80 { 0.0 } else { r.next() * 0.2 * (-(i as f32) / 250.0).exp() }).collect()
        };
        let (first, second) = (decay(&mut r), decay(&mut r));
        let mut chain = Chain::new(method);
        let mut played = vec![0f32; 1600];
        let (mut before, mut during, mut after) = ([0f32; 2], [0f32; 2], [0f32; 2]);
        let blocks = 12 * crate::RATE / HOP;
        for n in 0..blocks {
            let second_now = n * HOP / crate::RATE;
            let reference: Block = std::array::from_fn(|_| r.next() * 0.2);
            played.drain(..HOP);
            played.extend(reference);
            let path = if change_path && second_now >= 6 { &second } else { &first };
            let speaking = !change_path && (6..9).contains(&second_now);
            let near: Block = std::array::from_fn(|_| if speaking { r.next() * 0.15 } else { 0.0 });
            let echo: Block = std::array::from_fn(|i| {
                let end = 1600 - HOP + i;
                path.iter().take(end + 1).enumerate().map(|(d, h)| h * played[end - d]).sum()
            });
            let out = chain.process(&reference, &std::array::from_fn(|i| echo[i] + near[i]));
            let left: Block = std::array::from_fn(|i| out[i] - near[i]);
            let part = match second_now {
                4..=5 => &mut before,
                7..=8 => &mut during,
                11 => &mut after,
                _ => continue,
            };
            part[0] += power(&echo);
            part[1] += power(&left);
        }
        let gain = |p: [f32; 2]| db(p[0] / p[1]);
        (gain(before), gain(during), gain(after))
    }

    #[test]
    fn echo_goes_and_speech_stays() {
        let (alone, speaking, after) = room(Method::Kalman, false);
        assert!(alone > 25.0 && speaking > 8.0 && after > 25.0, "Kalman {alone} {speaking} {after}");
        for method in [Method::Nlms, Method::FixedStep] {
            let (simple_alone, simple_speaking, _) = room(method, false);
            assert!(simple_alone > 15.0, "{method:?} {simple_alone}");
            // Against artificial noise the lead is small. With real voices it is about 12 dB; see docs/audio.md.
            assert!(speaking > simple_speaking, "{method:?} {simple_speaking}, Kalman {speaking}");
        }
    }

    #[test]
    fn follows_a_moved_device() {
        let (_, _, after) = room(Method::Kalman, true);
        assert!(after > 15.0, "{after}");
    }

    #[test]
    fn silence_and_garbage_are_survived() {
        for method in Method::ALL {
            let mut chain = Chain::new(method);
            let mut r = Random(8);
            for n in 0..2000 {
                let bad = [f32::NAN, f32::INFINITY, -f32::MAX, 1e-40, 0.0][n % 5];
                let block: Block = std::array::from_fn(|i| if (i + n) % 7 == 0 { bad } else { r.next() });
                let block = if n % 100 < 50 { [0.0; HOP] } else { block };
                let out = chain.process(&block, &block);
                assert!(out.iter().all(|v| v.is_finite() && v.abs() < 50.0), "{method:?} at {n}");
            }
        }
    }

    #[test]
    fn steady_noise_is_reduced_and_a_voice_is_not() {
        let mut chain = Chain::new(Method::KalmanClean);
        let mut r = Random(4);
        let (mut noise, mut voice) = ([0f32; 2], [0f32; 2]);
        let mut t = 0f32;
        for n in 0..1000 {
            // Bursts of a buzzing tone, five a second, stand in for speech.
            let speaking = n >= 500 && n % 12 < 6;
            let block: Block = std::array::from_fn(|_| {
                t += 1.0 / crate::RATE as f32;
                let tone: f32 =
                    (1..12).map(|h| (t % 1.0 * 150.0 * h as f32 * std::f32::consts::TAU).sin() * 0.03).sum();
                r.next() * 0.01 + if speaking { tone } else { 0.0 }
            });
            let out = chain.process(&[0.0; HOP], &block);
            let part = if n < 200 {
                continue;
            } else if n < 500 {
                &mut noise
            } else {
                &mut voice
            };
            part[0] += power(&block);
            part[1] += power(&out);
        }
        assert!(db(noise[0] / noise[1]) > 8.0, "noise {}", db(noise[0] / noise[1]));
        assert!(db(voice[0] / voice[1]).abs() < 1.5, "voice {}", db(voice[0] / voice[1]));
    }

    #[test]
    fn level_is_evened_and_never_too_high() {
        for loudness in [0.005f32, 0.05, 1.0] {
            let mut chain = Chain::new(Method::Full);
            let mut r = Random(6);
            let mut last = 0.0;
            for n in 0..1500 {
                let speaking = n % 12 < 6;
                let block: Block = std::array::from_fn(|_| r.next() * loudness * if speaking { 1.0 } else { 0.02 });
                let out = chain.process(&[0.0; HOP], &block);
                assert!(out.iter().all(|v| v.abs() <= crate::level::CEILING));
                if n > 1300 && n % 12 == 3 {
                    last = power(&out).sqrt();
                }
            }
            assert!((0.01..0.3).contains(&last), "{loudness} became {last}");
        }
    }
}
