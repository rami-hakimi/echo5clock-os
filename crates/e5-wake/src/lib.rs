//! Listens for a wake word on the device itself. No sound leaves this crate.
//!
//! It runs microWakeWord models. A model is a file that comes separately; none is part of this repository.
//! The runtime is this project's own: it knows only the operations those models use, checks a model
//! completely when it is loaded, and refuses anything else.
//!
//! Tested on recordings on a PC only. See `docs/wake-word.md`.

pub mod detector;
pub mod features;
pub mod flat;
pub mod manifest;
pub mod model;
pub mod net;

pub use detector::Detector;
pub use features::Features;
pub use manifest::Manifest;
pub use model::Model;

/// Why a model was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl Refused {
    pub(crate) fn new(why: impl Into<String>) -> Self {
        Self(why.into())
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "wake-word model refused: {}", self.0)
    }
}

impl std::error::Error for Refused {}
