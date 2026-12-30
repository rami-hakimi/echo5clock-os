//! The clock's behaviour, with no hardware and no real clock in it: every function takes the time as an
//! argument, so tests can run years in milliseconds.

pub mod alarm;
pub mod countdown;
pub mod panel;
pub mod runtime;
pub mod settings;
pub mod supervise;

pub use alarm::{Alarm, AlarmBook, Days, Due};
pub use countdown::Countdowns;
pub use panel::{Panel, Sound, View};
pub use runtime::Runtime;
pub use settings::Settings;

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A value is out of range.
    Invalid,
    /// The list is full.
    Full,
    /// No entry with that number.
    NotFound,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "value out of range",
            Self::Full => "no room for another",
            Self::NotFound => "no such entry",
        })
    }
}

impl std::error::Error for Refused {}
