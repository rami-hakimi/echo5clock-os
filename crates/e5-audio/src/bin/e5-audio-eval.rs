//! Compares the methods on recordings. See `docs/audio.md`.
//!
//! `prepare` cuts and lines up recordings from the Microsoft AEC Challenge; `score` runs this project's
//! methods and measures them, together with the output of any other program found next to them.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use e5_audio::{Block, Chain, HOP, Method, RATE, wav};

type Any<T> = Result<T, Box<dyn std::error::Error>>;

const CASES: [&str; 4] = ["far", "moved", "near", "both"];
const LATE: usize = 160;

fn load(path: &Path) -> Any<Vec<f32>> {
    wav::read(&std::fs::read(path)?).map_err(|e| format!("{}: {e}", path.display()).into())
}

fn power(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len().max(1) as f64
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.max(1e-12).log10()
}

/// How many samples the microphone lags behind the reference, up to half a second.
fn delay(reference: &[f32], mic: &[f32]) -> usize {
    // Differences weaken the low tones that would otherwise blur the peak.
    let sharp = |x: &[f32]| x.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
    let (r, m) = (sharp(reference), sharp(mic));
    let n = r.len().min(m.len()).saturating_sub(RATE / 2).min(4 * RATE);
    let score = |lag: usize| (0..n).step_by(2).map(|i| r[i] * m[i + lag]).sum::<f32>().abs();
    (0..RATE / 2).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(0)
}

fn prepare(recordings: &Path, out: &Path) -> Any<()> {
    let input = out.join("in");
    std::fs::create_dir_all(&input)?;
    let save = |name: String, x: &[f32]| std::fs::write(input.join(name), wav::write(x));
    let mut names: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(recordings)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        names.extend(name.strip_suffix("_nearend_singletalk_mic.wav").map(String::from));
    }
    names.sort();
    for (i, name) in names.iter().enumerate() {
        let get = |what: &str| load(&recordings.join(format!("{name}_{what}.wav")));
        let near = get("nearend_singletalk_mic")?;
        for (case, what) in [("far", "farend_singletalk"), ("moved", "farend_singletalk_with_movement")] {
            let (reference, mic) = (get(&format!("{what}_lpb"))?, get(&format!("{what}_mic"))?);
            let lag = delay(&reference, &mic);
            // On the clock the reference comes from the same converter, so its delay is short and fixed.
            let mic = &mic[lag.saturating_sub(LATE)..];
            let n = mic.len().min(reference.len());
            println!("{i} {case}: delay {} ms, {} s", lag * 1000 / RATE, n / RATE);
            save(format!("{i}_{case}_ref.wav"), &reference[..n])?;
            save(format!("{i}_{case}_mic.wav"), &mic[..n])?;
            if case == "far" {
                // The same device's echo and voice added up, so that the wanted voice is known exactly.
                let n = n.min(near.len());
                let both: Vec<f32> = (0..n).map(|j| (mic[j] + near[j]).clamp(-1.0, 1.0)).collect();
                save(format!("{i}_both_ref.wav"), &reference[..n])?;
                save(format!("{i}_both_mic.wav"), &both)?;
                save(format!("{i}_both_voice.wav"), &near[..n])?;
            }
        }
        save(format!("{i}_near_ref.wav"), &vec![0.0; near.len()])?;
        save(format!("{i}_near_mic.wav"), &near)?;
    }
    Ok(())
}

/// Signal-to-distortion ratio of `x` against the known voice, at the best delay and scale.
fn distortion(x: &[f32], voice: &[f32]) -> f64 {
    let n = x.len().min(voice.len()) - 2048;
    let start = n / 4;
    let v = &voice[start..n];
    let vv = power(v) * v.len() as f64;
    let one = |lag: usize| {
        let x = &x[start + lag..n + lag];
        let xv: f64 = x.iter().zip(v).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum();
        let wanted = xv * xv / vv;
        db(wanted / (power(x) * x.len() as f64 - wanted).max(1e-9))
    };
    (0..1024).step_by(1).map(one).fold(f64::MIN, f64::max)
}

/// Change of the level in the loudest and quietest parts, in dB.
fn change(before: &[f32], after: &[f32]) -> (f64, f64) {
    let block = RATE / 10;
    let mut parts: Vec<(f64, f64)> =
        before.chunks_exact(block).zip(after.chunks_exact(block)).skip(20).map(|(a, b)| (power(a), power(b))).collect();
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let sum = |p: &[(f64, f64)]| p.iter().fold((0.0, 0.0), |s, x| (s.0 + x.0, s.1 + x.1));
    let ratio = |s: (f64, f64)| db(s.1 / s.0.max(1e-12));
    let n = parts.len();
    (ratio(sum(&parts[n * 4 / 5..])), ratio(sum(&parts[..n / 5])))
}

#[derive(Default)]
struct Scores {
    values: BTreeMap<&'static str, Vec<f64>>,
}

impl Scores {
    fn add(&mut self, name: &'static str, value: f64) {
        self.values.entry(name).or_default().push(value);
    }

    fn median(&self, name: &str) -> f64 {
        let Some(v) = self.values.get(name) else { return f64::NAN };
        let mut v = v.clone();
        v.sort_by(f64::total_cmp);
        (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.0
    }

    fn worst(&self, name: &str) -> f64 {
        self.values.get(name).map_or(f64::NAN, |v| v.iter().copied().fold(f64::MAX, f64::min))
    }
}

fn measure(input: &Path, i: usize, case: &str, out: &[f32], scores: &mut Scores) -> Any<()> {
    let mic = load(&input.join(format!("{i}_{case}_mic.wav")))?;
    let n = mic.len().min(out.len());
    match case {
        "far" | "moved" => {
            let split = 3 * RATE;
            let gain = |from: usize, to: usize| db(power(&mic[from..to]) / power(&out[from..to]).max(1e-12));
            if case == "far" {
                scores.add("start", gain(RATE / 2, split));
                scores.add("echo", gain(split, n));
            } else {
                scores.add("moved", gain(split, n));
            }
        }
        "near" => {
            let (loud, quiet) = change(&mic[..n], &out[..n]);
            scores.add("voice", loud);
            scores.add("noise", quiet);
        }
        _ => {
            let voice = load(&input.join(format!("{i}_both_voice.wav")))?;
            scores.add("both", distortion(out, &voice) - distortion(&mic, &voice));
        }
    }
    Ok(())
}

fn run(method: Method, reference: &[f32], mic: &[f32]) -> Vec<f32> {
    let mut chain = Chain::new(method);
    let blocks = reference.as_chunks::<HOP>().0.iter().zip(mic.as_chunks::<HOP>().0);
    blocks.flat_map(|(r, m): (&Block, &Block)| chain.process(r, m)).collect()
}

fn score(out: &Path, devices: std::ops::Range<usize>) -> Any<()> {
    let input = out.join("in");
    let devices: Vec<usize> = devices.filter(|i| input.join(format!("{i}_far_mic.wav")).exists()).collect();
    println!(
        "Devices {devices:?}. Median in dB, worst in brackets. Higher is better, except: voice should stay near 0."
    );
    println!("method        start       echo      moved       both      voice      noise   us/16 ms");
    let print = |name: &str, s: &Scores, cost: f64| {
        let cell = |k| format!("{:5.1}({:4.0})", s.median(k), s.worst(k));
        println!(
            "{name:11}{}{}{}{} {:9.1} {:9.1}  {cost:8.1}",
            cell("start"),
            cell("echo"),
            cell("moved"),
            cell("both"),
            s.median("voice"),
            -s.median("noise")
        );
    };
    let results: Vec<_> = std::thread::scope(|scope| {
        let (input, devices) = (&input, &devices);
        let threads: Vec<_> = Method::ALL
            .map(|method| {
                scope.spawn(move || {
                    let (mut scores, mut seconds, mut blocks) = (Scores::default(), 0.0, 0);
                    for &i in devices {
                        for case in CASES {
                            let load = |what| load(&input.join(format!("{i}_{case}_{what}.wav")));
                            let (reference, mic) = (load("ref").unwrap(), load("mic").unwrap());
                            let started = Instant::now();
                            let result = run(method, &reference, &mic);
                            seconds += started.elapsed().as_secs_f64();
                            blocks += result.len() / HOP;
                            measure(input, i, case, &result, &mut scores).unwrap();
                        }
                    }
                    (format!("{method:?}"), scores, seconds * 1e6 / blocks as f64)
                })
            })
            .into_iter()
            .collect();
        threads.into_iter().map(|t| t.join().expect("a method failed")).collect()
    });
    results.iter().for_each(|(name, s, cost)| print(name, s, *cost));
    for entry in std::fs::read_dir(out)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name == "in" || !path.is_dir() {
            continue;
        }
        let mut scores = Scores::default();
        for &i in &devices {
            for case in CASES {
                measure(&input, i, case, &load(&path.join(format!("{i}_{case}.wav")))?, &mut scores)?;
            }
        }
        print(&name, &scores, f64::NAN);
    }
    Ok(())
}

fn main() -> Any<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["prepare", recordings, out] => prepare(Path::new(recordings), Path::new(out)),
        ["score", out] => score(Path::new(out), 0..usize::MAX),
        ["score", out, from, to] => score(Path::new(out), from.parse()?..to.parse()?),
        ["run", reference, mic, result] => {
            let result_data = run(Method::Full, &load(Path::new(reference))?, &load(Path::new(mic))?);
            Ok(std::fs::write(result, wav::write(&result_data))?)
        }
        _ => Err("use: prepare RECORDINGS OUT | score OUT [FROM TO] | run REFERENCE MICROPHONE RESULT".into()),
    }
}
