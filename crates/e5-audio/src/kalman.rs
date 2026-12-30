//! Echo cancellers in the frequency domain, with the echo path split into parts.
//!
//! [`Kalman`] follows G. Enzner and P. Vary, "Frequency-domain adaptive Kalman filter for acoustic echo
//! control in hands-free telephones", Signal Processing 86 (2006), with the partitioned form of F. Kuech et
//! al., ICASSP 2014. It estimates how unsure it is, so it adapts fast at first and hardly at all while
//! someone speaks, without a separate detector.
//!
//! [`FixedStep`] is the same filter with a constant step, to show what the estimate is worth.

use crate::fft::{BINS, Fft, SIZE, Spectrum};
use crate::{Block, Canceller, HOP};

/// Parts of the echo path: 16 x 16 ms = 256 ms.
pub const PARTS: usize = 16;

/// How much the echo path is expected to stay the same from block to block. This and the two values below were
/// chosen on five recordings and checked on five others; see `docs/audio.md`.
const KEEP: f32 = 0.97;
/// Doubt at the start. More makes the first steps so large that the echo can get louder.
const FIRST_DOUBT: f32 = 0.01;
/// Weights are never taken to be surer than this, so that a filter that is still empty keeps learning.
const LEAST_WEIGHT: f32 = 1e-3;
/// Smoothing of the estimate of everything that is not echo.
const SMOOTH: f32 = 0.9;
const TINY: f32 = 1e-10;

#[derive(Clone, Debug)]
struct Filter {
    fft: Fft,
    /// Last two blocks of the reference.
    input: [f32; SIZE],
    /// Their spectra, newest at `newest`.
    spectra: Vec<Spectrum>,
    newest: usize,
    weights: Vec<Spectrum>,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            fft: Fft::default(),
            input: [0.0; SIZE],
            spectra: vec![Spectrum::default(); PARTS],
            newest: 0,
            weights: vec![Spectrum::default(); PARTS],
        }
    }
}

impl Filter {
    fn part(&self, p: usize) -> usize {
        (self.newest + p) % PARTS
    }

    /// Takes the reference, writes output and echo, and returns the error's spectrum.
    fn run(&mut self, reference: &Block, microphone: &Block, output: &mut Block, echo: &mut Block) -> Spectrum {
        self.input.copy_within(HOP.., 0);
        self.input[HOP..].copy_from_slice(reference);
        self.newest = (self.newest + PARTS - 1) % PARTS;
        self.spectra[self.newest] = self.fft.forward(&self.input);
        let mut sum = Spectrum::default();
        for p in 0..PARTS {
            let (x, w) = (&self.spectra[self.part(p)], &self.weights[p]);
            for k in 0..BINS {
                sum.re[k] += x.re[k] * w.re[k] - x.im[k] * w.im[k];
                sum.im[k] += x.re[k] * w.im[k] + x.im[k] * w.re[k];
            }
        }
        echo.copy_from_slice(&self.fft.inverse(&sum)[HOP..]);
        let mut error = [0.0; SIZE];
        for i in 0..HOP {
            output[i] = microphone[i] - echo[i];
            error[HOP + i] = output[i];
        }
        self.fft.forward(&error)
    }

    /// Moves part `p` by `gain` times the error, keeping it a filter of at most one block.
    fn adapt(&mut self, p: usize, gain: &[f32; BINS], error: &Spectrum) {
        let x = &self.spectra[self.part(p)];
        let mut step = Spectrum::default();
        for k in 0..BINS {
            step.re[k] = gain[k] * (x.re[k] * error.re[k] + x.im[k] * error.im[k]);
            step.im[k] = gain[k] * (x.re[k] * error.im[k] - x.im[k] * error.re[k]);
        }
        let mut time = self.fft.inverse(&step);
        time[HOP..].fill(0.0);
        let step = self.fft.forward(&time);
        let w = &mut self.weights[p];
        for k in 0..BINS {
            w.re[k] += step.re[k];
            w.im[k] += step.im[k];
        }
    }
}

/// The Kalman canceller.
#[derive(Clone, Debug)]
pub struct Kalman {
    filter: Filter,
    /// How unsure each weight is.
    doubt: Vec<[f32; BINS]>,
    /// Power of everything that is not echo.
    other: [f32; BINS],
}

impl Default for Kalman {
    fn default() -> Self {
        Self { filter: Filter::default(), doubt: vec![[FIRST_DOUBT; BINS]; PARTS], other: [0.0; BINS] }
    }
}

impl Canceller for Kalman {
    fn process(&mut self, reference: &Block, microphone: &Block, output: &mut Block, echo: &mut Block) {
        let error = self.filter.run(reference, microphone, output, echo);
        let power = error.power();
        for k in 0..BINS {
            self.other[k] = SMOOTH * self.other[k] + (1.0 - SMOOTH) * power[k];
        }
        // Half of each transform is new, so a block tells only about half of what it seems to.
        let share = HOP as f32 / SIZE as f32;
        let mut total = self.other.map(|o| o + TINY);
        let powers: Vec<[f32; BINS]> = (0..PARTS).map(|p| self.filter.spectra[self.filter.part(p)].power()).collect();
        for (doubt, x) in self.doubt.iter().zip(&powers) {
            for k in 0..BINS {
                total[k] += x[k] * doubt[k];
            }
        }
        for p in 0..PARTS {
            let doubt = &mut self.doubt[p];
            let mut gain = [0.0; BINS];
            for k in 0..BINS {
                gain[k] = doubt[k] / total[k];
            }
            self.filter.adapt(p, &gain, &error);
            let weight = self.filter.weights[p].power();
            for k in 0..BINS {
                let left = (1.0 - share * gain[k] * powers[p][k]).max(0.0) * doubt[k];
                doubt[k] = KEEP * KEEP * left + (1.0 - KEEP * KEEP) * (weight[k] + LEAST_WEIGHT);
            }
        }
    }
}

/// The canceller with a constant step.
#[derive(Clone, Debug, Default)]
pub struct FixedStep {
    filter: Filter,
}

impl Canceller for FixedStep {
    fn process(&mut self, reference: &Block, microphone: &Block, output: &mut Block, echo: &mut Block) {
        let error = self.filter.run(reference, microphone, output, echo);
        let mut total = [1e-2; BINS];
        for x in &self.filter.spectra {
            for k in 0..BINS {
                total[k] += x.re[k] * x.re[k] + x.im[k] * x.im[k];
            }
        }
        let gain = total.map(|t| 0.5 / t);
        (0..PARTS).for_each(|p| self.filter.adapt(p, &gain, &error));
    }
}
