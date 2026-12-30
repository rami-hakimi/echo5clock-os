//! Decides from a stream of sound whether the wake word was said.

use crate::features::{BANDS, Features};
use crate::{Manifest, Model, Refused};

/// Results ignored after a start or a hit, until the model has heard enough: about one second.
const WARM_UP: usize = 34;

/// A model listening to one microphone.
#[derive(Clone, Debug)]
pub struct Detector {
    manifest: Manifest,
    model: Model,
    features: Features,
    waiting: Vec<[f32; BANDS]>,
    recent: Vec<f32>,
    at: usize,
    ignore: usize,
    best: f32,
}

impl Detector {
    /// Puts a manifest and its model file together.
    pub fn new(manifest: Manifest, model: &[u8]) -> Result<Self, Refused> {
        Ok(Self {
            model: Model::load(model)?,
            features: Features::default(),
            waiting: Vec::new(),
            recent: vec![0.0; manifest.window],
            at: 0,
            ignore: WARM_UP,
            best: 0.0,
            manifest,
        })
    }

    /// Loads a manifest and the model file named in it, from the same folder.
    pub fn open(manifest: &std::path::Path) -> Result<Self, String> {
        let read = |p: &std::path::Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
        let text = String::from_utf8(read(manifest)?).map_err(|_| "manifest is not text")?;
        let about = Manifest::parse(&text).map_err(|e| e.to_string())?;
        let model = read(&manifest.with_file_name(&about.model))?;
        Self::new(about, &model).map_err(|e| e.to_string())
    }

    /// What it listens for.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The model, for its memory use.
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// Changes how sure it has to be.
    pub fn set_cutoff(&mut self, cutoff: f32) {
        self.manifest.cutoff = cutoff;
    }

    /// Highest average since the last call, for tests of the threshold.
    pub fn take_best(&mut self) -> f32 {
        std::mem::take(&mut self.best)
    }

    /// Forgets everything heard so far.
    pub fn reset(&mut self) {
        self.features = Features::default();
        self.model.reset();
        self.waiting.clear();
        self.recent.fill(0.0);
        self.ignore = WARM_UP;
    }

    /// The model's result for each run, without averaging, to compare with other implementations.
    pub fn trace(&mut self, samples: &[i16]) -> Vec<f32> {
        let (mut waiting, mut out) = (Vec::new(), Vec::new());
        self.features.add(samples, |set| {
            waiting.push(*set);
            if waiting.len() == self.model.rows() {
                out.push(self.model.run(&waiting));
                waiting.clear();
            }
        });
        out
    }

    /// Takes more sound. True if the wake word has just been said.
    pub fn hear(&mut self, samples: &[i16]) -> bool {
        let mut hit = false;
        let Self { manifest, model, features, waiting, recent, at, ignore, best } = self;
        features.add(samples, |set| {
            waiting.push(*set);
            if waiting.len() < model.rows() {
                return;
            }
            let now = model.run(waiting);
            waiting.clear();
            *at = (*at + 1) % recent.len();
            recent[*at] = now;
            if *ignore > 0 {
                *ignore -= 1;
                return;
            }
            let average = recent.iter().sum::<f32>() / recent.len() as f32;
            *best = best.max(average);
            if average > manifest.cutoff {
                hit = true;
                recent.fill(0.0);
                *ignore = WARM_UP;
            }
        });
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detector() -> Detector {
        let text = r#"{"type": "micro", "wake_word": "Noise", "model": "m.tflite", "version": 2,
            "trained_languages": ["en"], "micro": {"probability_cutoff": 0.9, "sliding_window_size": 5,
            "feature_step_size": 10, "minimum_esphome_version": "2024.7.0", "tensor_arena_size": 1000}}"#;
        Detector::new(Manifest::parse(text).unwrap(), &crate::model::tests::example(3)).unwrap()
    }

    /// Noise in short bursts, which the features do not take for background.
    fn sound(seconds: usize, loud: bool) -> Vec<i16> {
        let mut r = 1u32;
        let mut noise = move || {
            r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (r >> 16) as u16 as i16 / 4
        };
        (0..seconds * 16_000).map(|i| if loud && i / 4000 % 2 == 1 { noise() } else { 0 }).collect()
    }

    #[test]
    fn it_fires_once_and_then_waits() {
        let mut d = detector();
        assert!(!sound(5, false).chunks(256).any(|c| d.hear(c)), "silence");
        let hits: Vec<usize> =
            sound(6, true).chunks(256).enumerate().filter(|(_, c)| d.hear(c)).map(|(i, _)| i).collect();
        assert!(!hits.is_empty(), "best {}", d.take_best());
        // At least the second after a hit is ignored.
        assert!(hits.windows(2).all(|w| w[1] - w[0] > 60), "{hits:?}");
    }

    #[test]
    fn nothing_is_heard_just_after_a_reset() {
        let mut d = detector();
        d.set_cutoff(-1.0);
        for _ in 0..3 {
            let first = sound(3, false).chunks(160).position(|c| d.hear(c)).unwrap();
            assert!((100..110).contains(&first), "{first}");
            d.reset();
        }
    }
}
