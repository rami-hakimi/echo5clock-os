//! Rust part of the comparison. `bench/go` and `bench/c` do the same work, step for step; all
//! print a checksum of their results so that `tools/bench.py` can tell if they ever differ.
//!
//! The first two filters are plain textbook ones, written only to load the processor as audio code would.
//! The third is the echo canceller this project uses.

use std::collections::HashMap;
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use e5_audio::kalman::Kalman;
use e5_audio::{Canceller as _, HOP};

const BLOCK: usize = 320; // 20 ms at 16 kHz
const TAPS: usize = 512;
const FIR: usize = 96;

struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn sample(&mut self) -> f32 {
        (self.next() >> 8) as f32 / 8_388_608.0 - 1.0
    }
}

/// Sum of products in eight lanes. All languages use this same shape.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0f32; 8];
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for i in 0..8 {
            lanes[i] += a[i] * b[i];
        }
    }
    lanes.iter().sum()
}

/// Six channels at 96 kHz to 16 kHz, 20 ms at a time.
fn decimate(input: &[i32], history: &mut [[f32; FIR + 1920]; 6], taps: &[f32; FIR], out: &mut [[f32; BLOCK]; 6]) {
    for (channel, (history, out)) in history.iter_mut().zip(out).enumerate() {
        history.copy_within(1920.., 0);
        for (h, frame) in history[FIR..].iter_mut().zip(input.as_chunks::<6>().0) {
            *h = frame[channel] as f32 * (1.0 / 2_147_483_648.0);
        }
        for (i, o) in out.iter_mut().enumerate() {
            *o = dot(&history[i * 6..i * 6 + FIR], taps);
        }
    }
}

/// Normalised least-mean-squares echo canceller.
struct Canceller {
    weights: [f32; TAPS],
    history: [f32; TAPS + BLOCK],
}

impl Canceller {
    fn block(&mut self, reference: &[f32; BLOCK], mic: &[f32; BLOCK], out: &mut [f32; BLOCK]) {
        self.history.copy_within(BLOCK.., 0);
        self.history[TAPS..].copy_from_slice(reference);
        for i in 0..BLOCK {
            let x = &self.history[i + 1..i + 1 + TAPS];
            let error = mic[i] - dot(x, &self.weights);
            let step = 0.5 * error / (dot(x, x) + 1e-3);
            for (w, x) in self.weights.iter_mut().zip(x) {
                *w += step * x;
            }
            out[i] = error;
        }
    }
}

fn setup() -> (Canceller, [f32; BLOCK], [f32; BLOCK], [f32; BLOCK]) {
    let mut r = Random(1);
    let reference: [f32; BLOCK] = std::array::from_fn(|_| r.sample() * 0.5);
    let mic = std::array::from_fn(|i| if i >= 8 { reference[i - 8] * 0.3 } else { 0.0 });
    (Canceller { weights: [0.0; TAPS], history: [0.0; TAPS + BLOCK] }, reference, mic, [0.0; BLOCK])
}

/// Length-prefixed fields, as a network message would have, decoded into owned values.
fn decode(message: &[u8]) -> HashMap<u32, String> {
    let (mut fields, mut at) = (HashMap::new(), 0);
    while at + 2 <= message.len() {
        let (key, length) = (u32::from(message[at]), usize::from(message[at + 1]));
        let Some(value) = message.get(at + 2..at + 2 + length) else { break };
        fields.insert(key, String::from_utf8_lossy(value).into_owned());
        at += 2 + length;
    }
    fields
}

fn message() -> Vec<u8> {
    (0..32u8).flat_map(|k| [k, 24].into_iter().chain((0..24).map(move |i| b'a' + (k + i) % 26))).collect()
}

fn report(name: &str, started: Instant, count: usize, checksum: f64) {
    println!("{name} {:.3} {checksum:.4}", started.elapsed().as_secs_f64() * 1e6 / count as f64);
}

fn main() {
    let rounds: usize = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(1000);

    let mut r = Random(7);
    let input: Vec<i32> = (0..1920 * 6).map(|_| r.next() as i32).collect();
    let taps: [f32; FIR] = std::array::from_fn(|i| {
        let x = (i as f32 - 47.5) / 6.0 * std::f32::consts::PI;
        x.sin() / x / 6.0
    });
    let mut history = Box::new([[0f32; FIR + 1920]; 6]);
    let mut out = [[0f32; BLOCK]; 6];
    let started = Instant::now();
    for _ in 0..rounds {
        decimate(black_box(&input), &mut history, &taps, &mut out);
    }
    report("decimate_us_per_20ms", started, rounds, out.iter().flatten().map(|v| f64::from(v.abs())).sum());

    let (mut canceller, reference, mic, mut left) = setup();
    let started = Instant::now();
    for _ in 0..rounds {
        canceller.block(black_box(&reference), black_box(&mic), &mut left);
    }
    report("cancel_us_per_20ms", started, rounds, f64::from(canceller.weights.iter().sum::<f32>()));

    let mut filter = Kalman::default();
    let mut noise = Random(5);
    let mut played = [0f32; 1024 + HOP];
    let (mut heard, mut result, mut echo) = ([0f32; HOP], [0f32; HOP], [0f32; HOP]);
    let mut energy = 0f64;
    let started = Instant::now();
    for i in 0..rounds {
        played.copy_within(HOP.., 0);
        played[1024..].fill_with(|| noise.sample() * 0.2);
        for (k, h) in heard.iter_mut().enumerate() {
            *h = played[1024 + k - 100] * 0.4 - played[1024 + k - 900] * 0.2;
        }
        let reference = played[1024..].try_into().expect("one block");
        filter.process(black_box(reference), black_box(&heard), &mut result, &mut echo);
        if i == 20 {
            energy = result.iter().map(|v| f64::from(*v) * f64::from(*v)).sum();
        }
    }
    report("kalman_us_per_16ms", started, rounds, energy);

    let text = message();
    let started = Instant::now();
    let total: usize =
        (0..rounds * 10).map(|_| decode(black_box(&text)).values().map(String::len).sum::<usize>()).sum();
    report("decode_us_per_message", started, rounds * 10, total as f64 / rounds as f64);

    // Audio blocks timed one by one while another thread makes and drops many small objects.
    let stop = AtomicBool::new(false);
    let mut times = Vec::with_capacity(rounds);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut kept: Vec<HashMap<u32, String>> = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                kept.push(decode(black_box(&text)));
                if kept.len() > 2000 {
                    kept.clear();
                }
            }
        });
        let (mut canceller, reference, mic, mut left) = setup();
        for _ in 0..rounds {
            let started = Instant::now();
            canceller.block(black_box(&reference), black_box(&mic), &mut left);
            times.push(started.elapsed().as_secs_f64() * 1e6);
        }
        stop.store(true, Ordering::Relaxed);
    });
    times.sort_by(f64::total_cmp);
    for (name, share) in
        [("loaded_p50_us", 0.5), ("loaded_p99_us", 0.99), ("loaded_p999_us", 0.999), ("loaded_max_us", 1.0)]
    {
        println!("{name} {:.3} 0", times[((times.len() - 1) as f64 * share) as usize]);
    }
}
