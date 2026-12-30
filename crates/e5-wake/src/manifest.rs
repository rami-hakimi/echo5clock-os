//! Reads the small JSON file that comes with a microWakeWord model.

use crate::Refused;

/// What a model listens for, and how sure it has to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    /// Words to say.
    pub wake_word: String,
    /// Languages it was trained for.
    pub languages: Vec<String>,
    /// Model file, next to the manifest.
    pub model: String,
    /// Average probability needed, from 0 to 1.
    pub cutoff: f32,
    /// How many results are averaged.
    pub window: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Json {
    Text(String),
    Number(f64),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
    Other,
}

impl Json {
    fn get(&self, name: &str) -> Option<&Self> {
        if let Self::Map(m) = self { m.iter().find(|e| e.0 == name).map(|e| &e.1) } else { None }
    }
    fn text(&self) -> Option<&str> {
        if let Self::Text(t) = self { Some(t) } else { None }
    }
    fn number(&self) -> Option<f64> {
        if let Self::Number(n) = self { Some(*n) } else { None }
    }
}

struct Reader<'a>(&'a str);

impl Reader<'_> {
    fn skip(&mut self) {
        self.0 = self.0.trim_start_matches([' ', '\t', '\r', '\n']);
    }

    fn take(&mut self, c: char) -> bool {
        self.skip();
        self.0.strip_prefix(c).map(|rest| self.0 = rest).is_some()
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        self.skip();
        let first = self.0.chars().next()?;
        match first {
            '"' => self.text().map(Json::Text),
            '[' | '{' if depth == 0 => None,
            '[' => self.items(']', |r| r.value(depth - 1)).map(Json::List),
            '{' => self.items('}', |r| Some((r.text()?, r.take(':').then(|| r.value(depth - 1))??))).map(Json::Map),
            _ => {
                let end = self.0.find([',', ']', '}', ' ', '\t', '\r', '\n']).unwrap_or(self.0.len());
                let (word, rest) = self.0.split_at(end);
                self.0 = rest;
                match word {
                    "true" | "false" | "null" => Some(Json::Other),
                    _ => word.parse().ok().filter(|n: &f64| n.is_finite()).map(Json::Number),
                }
            }
        }
    }

    fn items<T>(&mut self, end: char, item: impl Fn(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        self.0 = &self.0[1..];
        let mut out = Vec::new();
        if self.take(end) {
            return Some(out);
        }
        loop {
            out.push(item(self)?);
            if self.take(end) {
                return Some(out);
            }
            if !self.take(',') {
                return None;
            }
        }
    }

    fn text(&mut self) -> Option<String> {
        if !self.take('"') {
            return None;
        }
        let mut out = String::new();
        let mut chars = self.0.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.0 = &self.0[i + 1..];
                    return Some(out);
                }
                // Names and words need no other escapes; a file with some is refused.
                '\\' => out.push(chars.next().map(|e| e.1).filter(|e| matches!(e, '"' | '\\' | '/'))?),
                c if c < ' ' => return None,
                c => out.push(c),
            }
        }
        None
    }
}

impl Manifest {
    /// Reads a manifest. Values that could make it fire constantly or never are refused.
    pub fn parse(text: &str) -> Result<Self, Refused> {
        let bad = |what: &str| Refused::new(format!("manifest: {what}"));
        if text.len() > 16 * 1024 {
            return Err(bad("too long"));
        }
        let mut reader = Reader(text);
        let all = reader.value(4).ok_or_else(|| bad("not valid JSON"))?;
        reader.skip();
        if !reader.0.is_empty() {
            return Err(bad("text after the end"));
        }
        if all.get("type").and_then(Json::text) != Some("micro") || all.get("version") != Some(&Json::Number(2.0)) {
            return Err(bad("only microWakeWord version 2 is supported"));
        }
        let word = all.get("wake_word").and_then(Json::text).unwrap_or("");
        if word.is_empty() || word.len() > 40 || word.chars().any(char::is_control) {
            return Err(bad("no usable wake word"));
        }
        let model = all.get("model").and_then(Json::text).unwrap_or("");
        if !model.ends_with(".tflite") || model.contains(['/', '\\', ':']) {
            return Err(bad("the model must be a file next to it"));
        }
        let micro = all.get("micro").ok_or_else(|| bad("no settings"))?;
        let number = |name| micro.get(name).and_then(Json::number).unwrap_or(-1.0);
        let (cutoff, window, step) =
            (number("probability_cutoff"), number("sliding_window_size"), number("feature_step_size"));
        if !(0.3..=0.999).contains(&cutoff) {
            return Err(bad("probability_cutoff must be from 0.3 to 0.999"));
        }
        if !(1.0..=50.0).contains(&window) || window.fract() != 0.0 {
            return Err(bad("sliding_window_size must be from 1 to 50"));
        }
        if step != 10.0 {
            return Err(bad("feature_step_size must be 10"));
        }
        let languages = match all.get("trained_languages") {
            Some(Json::List(l)) => l.iter().take(16).filter_map(|v| v.text().map(String::from)).collect(),
            _ => Vec::new(),
        };
        Ok(Self {
            wake_word: word.into(),
            languages,
            model: model.into(),
            cutoff: cutoff as f32,
            window: window as usize,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{ "type": "micro", "wake_word": "Hello Clock", "author": "a \"b\"", "x": [1, {"y": null}, []],
        "model": "m.tflite", "trained_languages": ["en", "de"], "version": 2,
        "micro": { "probability_cutoff": 0.97, "feature_step_size": 10, "sliding_window_size": 5 } }"#;

    #[test]
    fn reads_what_it_needs() {
        let m = Manifest::parse(GOOD).unwrap();
        assert_eq!((m.wake_word.as_str(), m.model.as_str(), m.window), ("Hello Clock", "m.tflite", 5));
        assert_eq!((m.cutoff, m.languages.len()), (0.97, 2));
    }

    #[test]
    fn refuses_nonsense() {
        for (old, new) in [
            ("0.97", "0.01"),
            ("0.97", "1.5"),
            ("0.97", "NaN"),
            ("\"sliding_window_size\": 5", "\"sliding_window_size\": 0"),
            ("\"feature_step_size\": 10", "\"feature_step_size\": 20"),
            ("m.tflite", "../m.tflite"),
            ("m.tflite", "C:m.tflite"),
            ("\"version\": 2", "\"version\": 1"),
            ("Hello Clock", ""),
            ("null", "[[[[1]]]]"),
        ] {
            assert!(Manifest::parse(&GOOD.replace(old, new)).is_err(), "{new}");
        }
        for cut in 0..GOOD.len() {
            assert!(Manifest::parse(&GOOD[..cut]).is_err());
        }
        assert!(Manifest::parse(&"[".repeat(10_000)).is_err());
        assert!(Manifest::parse(&format!("{GOOD}x")).is_err());
    }
}
