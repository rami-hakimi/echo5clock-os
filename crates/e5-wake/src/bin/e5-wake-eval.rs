//! Measures wake-word detection on recordings. See `docs/wake-word.md`.

use std::path::{Path, PathBuf};

use e5_audio::{Chain, HOP, Method, RATE, wav};
use e5_wake::{Detector, Features};

type Any<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const USE: &str = "\
features FILE.wav                      one line for each 10 ms, to compare with the original
trace MANIFEST FILE.wav                the model's result for each run, to compare with the original
words MANIFEST DIRECTORY               how many recordings of the word are heard
speech MANIFEST DIRECTORY              how often other speech sets it off
mix WORDS ECHO OUT LEVEL [FROM TO]     put words over echo recordings prepared by e5-audio-eval
echo MANIFEST OUT [FROM TO]            how many of those are heard, for each way to remove the echo";

fn load(path: &Path) -> Any<Vec<f32>> {
    wav::read(&std::fs::read(path)?).map_err(|e| format!("{}: {e}", path.display()).into())
}

fn whole(samples: &[f32]) -> Vec<i16> {
    samples.iter().map(|v| wav::to_i16(*v)).collect()
}

fn files(directory: &Path) -> Any<Vec<PathBuf>> {
    let mut list: Vec<PathBuf> =
        std::fs::read_dir(directory)?.map(|e| e.map(|e| e.path())).collect::<Result<_, _>>()?;
    list.retain(|p| p.extension().is_some_and(|e| e == "wav"));
    list.sort();
    if list.is_empty() { Err("no recordings".into()) } else { Ok(list) }
}

/// Runs `work` on every item, a few at a time, and keeps the order.
fn spread<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> Any<R> + Sync) -> Any<Vec<R>> {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).max(1);
    std::thread::scope(|scope| {
        let parts: Vec<_> = items
            .chunks(items.len().div_ceil(threads))
            .map(|part| scope.spawn(|| part.iter().map(&work).collect::<Any<Vec<R>>>()))
            .collect();
        let mut all = Vec::new();
        for part in parts {
            all.extend(part.join().map_err(|_| "a calculation failed")??);
        }
        Ok(all)
    })
}

const CUTOFFS: [f32; 6] = [0.5, 0.7, 0.8, 0.9, 0.95, 0.97];

/// Highest average for each recording of the word, with quiet around it.
fn words(detector: &Detector, directory: &Path) -> Any<()> {
    let best = spread(&files(directory)?, |path| {
        let mut d = detector.clone();
        d.set_cutoff(2.0);
        let mut seed = 1u32;
        let mut quiet = |n: usize| -> Vec<i16> {
            let mut next = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 28) as i16 - 8
            };
            (0..n).map(|_| next()).collect()
        };
        d.hear(&quiet(2 * RATE));
        d.hear(&whole(&load(path)?));
        d.hear(&quiet(RATE));
        Ok(d.take_best())
    })?;
    for cutoff in CUTOFFS {
        let heard = best.iter().filter(|b| **b > cutoff).count();
        println!(
            "cutoff {cutoff}: heard {heard} of {} ({:.1} %)",
            best.len(),
            100.0 * heard as f32 / best.len() as f32
        );
    }
    Ok(())
}

fn speech(detector: &Detector, directory: &Path) -> Any<()> {
    let list = files(directory)?;
    for cutoff in CUTOFFS {
        let found = spread(&list, |path| {
            let mut d = detector.clone();
            d.set_cutoff(cutoff);
            let sound = whole(&load(path)?);
            Ok((sound.chunks(HOP).filter(|c| d.hear(c)).count(), sound.len()))
        })?;
        let (hits, length) = found.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        let hours = length as f32 / RATE as f32 / 3600.0;
        println!("cutoff {cutoff}: {hits} false alarms in {hours:.2} h, {:.2} an hour", hits as f32 / hours);
    }
    Ok(())
}

fn power(x: &[f32]) -> f32 {
    x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32
}

/// Loudness of the part that is spoken: the loudest tenth-second pieces.
fn spoken(x: &[f32]) -> f32 {
    let mut parts: Vec<f32> = x.chunks(RATE / 10).map(power).collect();
    parts.sort_by(f32::total_cmp);
    let top = &parts[parts.len() - parts.len().div_ceil(4)..];
    top.iter().sum::<f32>() / top.len() as f32
}

/// Puts one word every four seconds over each echo recording. `level` is how much louder the word is, in dB.
fn mix(words: &Path, echo: &Path, out: &Path, level: f32, devices: std::ops::Range<usize>) -> Any<()> {
    let list = files(words)?;
    let input = out.join("in");
    std::fs::create_dir_all(&input)?;
    let mut next = 0;
    for device in devices {
        let get = |what: &str| load(&echo.join(format!("in/{device}_far_{what}.wav")));
        let (Ok(reference), Ok(mic)) = (get("ref"), get("mic")) else { break };
        // The recordings are short, so each is played over and over with other words, about two minutes.
        let length = 120 * RATE;
        let n = reference.len().min(mic.len()) / HOP * HOP;
        let reference: Vec<f32> = reference[..n].iter().copied().cycle().take(length).collect();
        let mut mic: Vec<f32> = mic[..n].iter().copied().cycle().take(length).collect();
        let loud = spoken(&mic);
        let mut places = String::new();
        for start in (4 * RATE..length - 4 * RATE).step_by(4 * RATE) {
            let word = load(&list[next % list.len()])?;
            // Steps through all speakers in a mixed but fixed order.
            next += 37;
            let word = &word[..word.len().min(3 * RATE)];
            let gain = (loud / spoken(word)).sqrt() * 10f32.powf(level / 20.0);
            word.iter().enumerate().for_each(|(i, v)| mic[start + i] += v * gain);
            places += &format!("{start} {}\n", start + word.len());
        }
        // Everything is turned down together if the sum would not fit.
        let top = mic.iter().fold(0f32, |a, v| a.max(v.abs())).max(1.0);
        mic.iter_mut().for_each(|v| *v /= top);
        std::fs::write(input.join(format!("{device}_ref.wav")), wav::write(&reference))?;
        std::fs::write(input.join(format!("{device}_mic.wav")), wav::write(&mic))?;
        std::fs::write(input.join(format!("{device}_words.txt")), places)?;
    }
    Ok(())
}

/// Words heard, words said, and detections at other times.
fn count(detector: &Detector, sound: &[f32], places: &str) -> Any<[usize; 3]> {
    let mut d = detector.clone();
    let hits: Vec<usize> =
        whole(sound).chunks(HOP).enumerate().filter_map(|(i, c)| d.hear(c).then_some((i + 1) * HOP)).collect();
    let (mut heard, mut said, mut used) = (0, 0, 0);
    for line in places.lines() {
        let (start, end) = line.split_once(' ').ok_or("damaged list")?;
        let (start, end): (usize, usize) = (start.parse()?, end.parse()?);
        let n = hits.iter().filter(|h| (start..end + RATE / 2).contains(h)).count();
        said += 1;
        heard += usize::from(n > 0);
        used += n;
    }
    Ok([heard, said, hits.len() - used])
}

fn echo(detector: &Detector, out: &Path, devices: std::ops::Range<usize>) -> Any<()> {
    let input = out.join("in");
    let mics: Vec<PathBuf> = devices.map(|i| input.join(format!("{i}_mic.wav"))).take_while(|p| p.exists()).collect();
    if mics.is_empty() {
        return Err("nothing prepared".into());
    }
    let sibling = |p: &Path, what: &str| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().replace("_mic.wav", what);
        p.with_file_name(name)
    };
    let print = |name: &str, all: Vec<[usize; 3]>| {
        let sum = |i: usize| all.iter().map(|r| r[i]).sum::<usize>();
        let worst = all.iter().map(|r| 100 * r[0] / r[1].max(1)).min().unwrap_or(0);
        let share = 100.0 * sum(0) as f32 / sum(1).max(1) as f32;
        println!("{name:14} heard {share:5.1} %  (worst device {worst:3} %)  false alarms {}", sum(2));
    };
    for method in [Method::Off, Method::Kalman, Method::KalmanClean, Method::Full] {
        let all = spread(&mics, |path| {
            let (reference, mic) = (load(&sibling(path, "_ref.wav"))?, load(path)?);
            let mut chain = Chain::new(method);
            let pairs = reference.as_chunks::<HOP>().0.iter().zip(mic.as_chunks::<HOP>().0);
            let clean: Vec<f32> = pairs.flat_map(|(r, m)| chain.process(r, m)).collect();
            count(detector, &clean, &std::fs::read_to_string(sibling(path, "_words.txt"))?)
        })?;
        print(&format!("{method:?}"), all);
    }
    for entry in std::fs::read_dir(out)? {
        let path = entry?.path();
        if path == input || !path.is_dir() {
            continue;
        }
        let all = spread(&mics, |mic| {
            let done = load(&path.join(sibling(mic, ".wav").file_name().unwrap_or_default()))?;
            count(detector, &done, &std::fs::read_to_string(sibling(mic, "_words.txt"))?)
        })?;
        print(&path.file_name().unwrap_or_default().to_string_lossy(), all);
    }
    Ok(())
}

fn main() -> Any<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let open = |path: &str| Detector::open(Path::new(path));
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["features", file] => {
            Features::default().add(&whole(&load(Path::new(file))?), |set| {
                println!("{}", set.map(|v| format!("{v:.4}")).join(" "));
            });
            Ok(())
        }
        ["trace", manifest, file] => {
            let mut detector = open(manifest)?;
            detector.trace(&whole(&load(Path::new(file))?)).iter().for_each(|p| println!("{p:.6}"));
            Ok(())
        }
        ["words", manifest, directory] => words(&open(manifest)?, Path::new(directory)),
        ["speech", manifest, directory] => speech(&open(manifest)?, Path::new(directory)),
        ["mix", w, e, out, level] => mix(Path::new(w), Path::new(e), Path::new(out), level.parse()?, 0..100),
        ["mix", w, e, out, level, from, to] => {
            mix(Path::new(w), Path::new(e), Path::new(out), level.parse()?, from.parse()?..to.parse()?)
        }
        ["echo", manifest, out] => echo(&open(manifest)?, Path::new(out), 0..100),
        ["echo", manifest, out, from, to] => echo(&open(manifest)?, Path::new(out), from.parse()?..to.parse()?),
        _ => Err(USE.into()),
    }
}
