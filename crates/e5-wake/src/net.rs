//! The calculations of a model, on whole numbers of eight bits.
//!
//! The arithmetic follows the published 8-bit quantization scheme (Jacob et al., "Quantization and Training
//! of Neural Networks for Efficient Integer-Arithmetic-Only Inference", CVPR 2018).

/// One calculation. `model` has checked every range before one of these exists.
#[derive(Clone, Debug)]
pub(crate) enum Step {
    /// Copies `count` pieces of `length` values.
    Copy { from: usize, to: usize, count: usize, length: usize, from_at: (usize, usize), to_at: (usize, usize) },
    /// Each output looks at all values in its window.
    Dense { from: usize, to: usize, window: Window, layer: Layer },
    /// Each output looks at one channel only.
    Channels { from: usize, to: usize, window: Window, layer: Layer },
    /// Replaces every value using a table.
    Table { from: usize, to: usize, table: Box<[i8; 256]> },
}

/// Which rows of the input an output row looks at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    /// Rows of output.
    pub rows: usize,
    /// Values in one input row.
    pub channels: usize,
    /// Input rows seen at once.
    pub height: usize,
    /// Input rows between two output rows.
    pub stride: usize,
}

/// Weights of a layer.
#[derive(Clone, Debug)]
pub(crate) struct Layer {
    pub weights: Vec<i8>,
    /// One for each output, already corrected for the input's zero point.
    pub bias: Vec<i32>,
    pub scale: Vec<f64>,
    pub zero: i32,
    pub lowest: i32,
}

impl Layer {
    fn finish(&self, output: usize, sum: i32) -> i8 {
        let v = (f64::from(sum.saturating_add(self.bias[output])) * self.scale[output]).round() as i32;
        v.saturating_add(self.zero).clamp(self.lowest, 127) as i8
    }
}

fn dot(a: &[i8], b: &[i8]) -> i32 {
    a.iter().zip(b).map(|(a, b)| i32::from(*a) * i32::from(*b)).sum()
}

impl Step {
    pub(crate) fn run(&self, slots: &mut [Vec<i8>]) {
        let (Self::Copy { from, to, .. }
        | Self::Dense { from, to, .. }
        | Self::Channels { from, to, .. }
        | Self::Table { from, to, .. }) = self;
        let Ok([input, output]) = slots.get_disjoint_mut([*from, *to]) else { return };
        match self {
            Self::Copy { count, length, from_at, to_at, .. } => {
                for i in 0..*count {
                    let (a, b) = (from_at.0 + i * from_at.1, to_at.0 + i * to_at.1);
                    output[b..b + length].copy_from_slice(&input[a..a + length]);
                }
            }
            Self::Dense { window: w, layer, .. } => {
                let size = w.height * w.channels;
                for (row, out) in output.chunks_exact_mut(layer.bias.len()).enumerate().take(w.rows) {
                    let seen = &input[row * w.stride * w.channels..][..size];
                    for (o, (value, weights)) in out.iter_mut().zip(layer.weights.chunks_exact(size)).enumerate() {
                        *value = layer.finish(o, dot(seen, weights));
                    }
                }
            }
            Self::Channels { window: w, layer, .. } => {
                let mut sums = [0i32; MOST_CHANNELS];
                for (row, out) in output.chunks_exact_mut(w.channels).enumerate().take(w.rows) {
                    let sums = &mut sums[..w.channels];
                    sums.fill(0);
                    let seen = &input[row * w.stride * w.channels..][..w.height * w.channels];
                    for (x, k) in seen.chunks_exact(w.channels).zip(layer.weights.chunks_exact(w.channels)) {
                        for ((sum, x), k) in sums.iter_mut().zip(x).zip(k) {
                            *sum += i32::from(*x) * i32::from(*k);
                        }
                    }
                    out.iter_mut().enumerate().for_each(|(c, v)| *v = layer.finish(c, sums[c]));
                }
            }
            Self::Table { table, .. } => {
                output.iter_mut().zip(&*input).for_each(|(o, i)| *o = table[usize::from(*i as u8)]);
            }
        }
    }
}

/// Most channels of a layer that looks at single channels.
pub(crate) const MOST_CHANNELS: usize = 512;
