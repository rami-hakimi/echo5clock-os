//! Fourier transform of 512 real samples, as a 256-point complex transform of the even and odd samples.

use std::f32::consts::PI;

/// Samples in one transform.
pub const SIZE: usize = 512;
const HALF: usize = SIZE / 2;
/// Frequencies in a spectrum, from 0 to half the sample rate.
pub const BINS: usize = HALF + 1;

/// A spectrum with separate real and imaginary parts, which compilers turn into vector code more easily.
#[derive(Clone, Debug)]
pub struct Spectrum {
    /// Real parts.
    pub re: [f32; BINS],
    /// Imaginary parts.
    pub im: [f32; BINS],
}

impl Default for Spectrum {
    fn default() -> Self {
        Self { re: [0.0; BINS], im: [0.0; BINS] }
    }
}

impl Spectrum {
    /// Power of each frequency.
    pub fn power(&self) -> [f32; BINS] {
        std::array::from_fn(|k| self.re[k] * self.re[k] + self.im[k] * self.im[k])
    }
}

/// Tables for the transform.
#[derive(Clone, Debug)]
pub struct Fft {
    order: [u8; HALF],
    /// Cosines and negative sines for each stage, one after another: 1, 2, 4 ... 128 values.
    cos: [f32; HALF],
    sin: [f32; HALF],
    /// The same for joining even and odd samples.
    join_cos: [f32; BINS],
    join_sin: [f32; BINS],
}

impl Default for Fft {
    fn default() -> Self {
        let (mut cos, mut sin) = ([0.0; HALF], [0.0; HALF]);
        let mut half = 1;
        while half < HALF {
            for i in 0..half {
                let angle = -PI * i as f32 / half as f32;
                (cos[half + i], sin[half + i]) = (angle.cos(), angle.sin());
            }
            half *= 2;
        }
        let angle = |k: usize| -2.0 * PI * k as f32 / SIZE as f32;
        Self {
            order: std::array::from_fn(|i| (i as u8).reverse_bits()),
            cos,
            sin,
            join_cos: std::array::from_fn(|k| angle(k).cos()),
            join_sin: std::array::from_fn(|k| angle(k).sin()),
        }
    }
}

impl Fft {
    fn complex(&self, re: &mut [f32; HALF], im: &mut [f32; HALF]) {
        for (i, j) in self.order.iter().map(|j| usize::from(*j)).enumerate() {
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut half = 1;
        while half < HALF {
            let (cos, sin) = (&self.cos[half..2 * half], &self.sin[half..2 * half]);
            for (re, im) in re.chunks_exact_mut(2 * half).zip(im.chunks_exact_mut(2 * half)) {
                let ((re_a, re_b), (im_a, im_b)) = (re.split_at_mut(half), im.split_at_mut(half));
                for i in 0..half {
                    let r = re_b[i] * cos[i] - im_b[i] * sin[i];
                    let j = re_b[i] * sin[i] + im_b[i] * cos[i];
                    (re_b[i], im_b[i]) = (re_a[i] - r, im_a[i] - j);
                    (re_a[i], im_a[i]) = (re_a[i] + r, im_a[i] + j);
                }
            }
            half *= 2;
        }
    }

    /// Samples to spectrum.
    pub fn forward(&self, x: &[f32; SIZE]) -> Spectrum {
        let mut re: [f32; HALF] = std::array::from_fn(|i| x[2 * i]);
        let mut im: [f32; HALF] = std::array::from_fn(|i| x[2 * i + 1]);
        self.complex(&mut re, &mut im);
        let mut out = Spectrum::default();
        for k in 0..BINS {
            let (a, b) = (k % HALF, (HALF - k) % HALF);
            let (even_re, even_im) = (0.5 * (re[a] + re[b]), 0.5 * (im[a] - im[b]));
            let (odd_re, odd_im) = (0.5 * (im[a] + im[b]), -0.5 * (re[a] - re[b]));
            let (c, s) = (self.join_cos[k], self.join_sin[k]);
            out.re[k] = even_re + odd_re * c - odd_im * s;
            out.im[k] = even_im + odd_re * s + odd_im * c;
        }
        out
    }

    /// Spectrum to samples. Undoes [`Fft::forward`].
    pub fn inverse(&self, x: &Spectrum) -> [f32; SIZE] {
        let (mut re, mut im) = ([0.0; HALF], [0.0; HALF]);
        for k in 0..HALF {
            let m = HALF - k;
            let (even_re, even_im) = (x.re[k] + x.re[m], x.im[k] - x.im[m]);
            let (diff_re, diff_im) = (x.re[k] - x.re[m], x.im[k] + x.im[m]);
            let (c, s) = (self.join_cos[k], -self.join_sin[k]);
            let (odd_re, odd_im) = (diff_re * c - diff_im * s, diff_re * s + diff_im * c);
            // Conjugated, so that the forward transform computes the inverse.
            re[k] = even_re - odd_im;
            im[k] = -(even_im + odd_re);
        }
        self.complex(&mut re, &mut im);
        let scale = 0.5 / HALF as f32;
        std::array::from_fn(|i| if i % 2 == 0 { re[i / 2] * scale } else { -im[i / 2] * scale })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: u32) -> [f32; SIZE] {
        let mut s = seed;
        std::array::from_fn(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as f32 / u32::MAX as f32 * 2.0 - 1.0
        })
    }

    #[test]
    fn matches_the_definition() {
        let x = noise(5);
        let y = Fft::default().forward(&x);
        for k in [0, 1, 2, 77, 128, 255, 256] {
            let (mut re, mut im) = (0f64, 0f64);
            for (n, v) in x.iter().enumerate() {
                let angle = -2.0 * std::f64::consts::PI * (k * n % SIZE) as f64 / SIZE as f64;
                re += f64::from(*v) * angle.cos();
                im += f64::from(*v) * angle.sin();
            }
            assert!((re as f32 - y.re[k]).abs() < 1e-3 && (im as f32 - y.im[k]).abs() < 1e-3, "{k}");
        }
    }

    #[test]
    fn inverse_undoes_forward() {
        let (fft, x) = (Fft::default(), noise(9));
        let y = fft.inverse(&fft.forward(&x));
        assert!(x.iter().zip(&y).all(|(a, b)| (a - b).abs() < 1e-5));
    }
}
