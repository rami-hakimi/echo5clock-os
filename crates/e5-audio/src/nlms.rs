//! Echo canceller in the time domain: normalised least mean squares.
//!
//! The textbook method (Haykin, *Adaptive Filter Theory*), kept as the simple baseline. It has no
//! protection against someone speaking at the same time.

use crate::{Block, Canceller, HOP};

const TAPS: usize = 2048;
const STEP: f32 = 0.3;

/// The canceller.
#[derive(Clone, Debug)]
pub struct Nlms {
    weights: Vec<f32>,
    history: Vec<f32>,
}

impl Default for Nlms {
    fn default() -> Self {
        Self { weights: vec![0.0; TAPS], history: vec![0.0; TAPS + HOP] }
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0f32; 8];
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for i in 0..8 {
            lanes[i] += a[i] * b[i];
        }
    }
    lanes.iter().sum()
}

impl Canceller for Nlms {
    fn process(&mut self, reference: &Block, microphone: &Block, output: &mut Block, echo: &mut Block) {
        self.history.copy_within(HOP.., 0);
        self.history[TAPS..].copy_from_slice(reference);
        for i in 0..HOP {
            let x = &self.history[i + 1..i + 1 + TAPS];
            echo[i] = dot(x, &self.weights);
            output[i] = microphone[i] - echo[i];
            let step = STEP * output[i] / (dot(x, x) + 1e-2);
            self.weights.iter_mut().zip(x).for_each(|(w, x)| *w += step * x);
        }
    }
}
