//! Time for a clock that must work alone: calendar arithmetic, POSIX time-zone rules and a record of
//! how far the current time can be trusted.

pub mod civil;
pub mod posix_tz;
pub mod wall;

pub use civil::{Civil, days_from_civil, weekday};
pub use posix_tz::{LocalTime, PosixTz, TzError};
pub use wall::{Source, Trust, WallClock};

/// Seconds since 1970-01-01 00:00:00 UTC, without leap seconds.
pub type Unix = i64;

/// Seconds in a day.
pub const DAY: i64 = 86_400;
