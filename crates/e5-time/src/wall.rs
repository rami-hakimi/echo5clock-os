//! What time it is, and whether to believe it.
//!
//! No battery-backed clock is known in this device, so after a power cut the time is unknown until a
//! source supplies it. Until then the clock shows dashes instead of a plausible wrong time.

use crate::Unix;

/// Where a time came from, least to most trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// Home Assistant.
    HomeAssistant,
    /// A network time server.
    Ntp,
    /// Set by hand. Overrides the last saved time, which may have been wrong.
    User,
}

/// How far the time can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    /// Never set since power-on.
    Unknown,
    /// Set, and confirmed within the last day.
    Synced,
    /// Set earlier and running on the crystal since. Still shown.
    Coasting,
}

const DAY_MS: u64 = 86_400_000;

/// The wall clock: an instant pinned to a point of the monotonic clock.
#[derive(Clone, Debug)]
pub struct WallClock {
    /// Nothing is accepted before this.
    floor: Unix,
    /// Only a person may set the time to before this.
    last_seen: Unix,
    set: Option<Set>,
}

#[derive(Clone, Copy, Debug)]
struct Set {
    utc_ms: i64,
    mono_ms: u64,
    source: Source,
}

impl WallClock {
    /// Latest instant accepted: the end of the year 2199.
    pub const CEILING: Unix = 7_258_118_399;

    /// `floor` is a time that has certainly passed, such as the build date.
    pub fn new(floor: Unix) -> Self {
        Self::with_last_seen(floor, None)
    }

    /// Also takes the last time saved. That could have been wrong, so it only binds network sources.
    pub fn with_last_seen(floor: Unix, last_seen: Option<Unix>) -> Self {
        let last_seen = last_seen.filter(|t| *t <= Self::CEILING).unwrap_or(floor).max(floor);
        Self { floor, last_seen, set: None }
    }

    /// Offers a time read at `mono_ms`. Returns whether it was taken.
    ///
    /// Refused if it is too early or absurdly late, or if a better source spoke within a day.
    pub fn offer(&mut self, source: Source, utc_ms: i64, mono_ms: u64) -> bool {
        let utc = utc_ms.div_euclid(1000);
        let earliest = if source == Source::User { self.floor } else { self.last_seen };
        if utc < earliest || utc > Self::CEILING {
            return false;
        }
        if let Some(set) = self.set {
            let fresh = mono_ms.saturating_sub(set.mono_ms) < DAY_MS;
            if fresh && source < set.source {
                return false;
            }
        }
        if source == Source::User {
            self.last_seen = self.last_seen.min(utc);
        }
        self.set = Some(Set { utc_ms, mono_ms, source });
        true
    }

    /// Milliseconds since 1970, or `None` while the time is unknown.
    pub fn now_ms(&self, mono_ms: u64) -> Option<i64> {
        self.set.map(|s| s.utc_ms.saturating_add_unsigned(mono_ms.saturating_sub(s.mono_ms)))
    }

    /// Seconds since 1970, or `None` while the time is unknown.
    pub fn now(&self, mono_ms: u64) -> Option<Unix> {
        self.now_ms(mono_ms).map(|ms| ms.div_euclid(1000))
    }

    /// How far to trust [`WallClock::now`].
    pub fn trust(&self, mono_ms: u64) -> Trust {
        match self.set {
            None => Trust::Unknown,
            Some(s) if mono_ms.saturating_sub(s.mono_ms) < DAY_MS => Trust::Synced,
            Some(_) => Trust::Coasting,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_798_588_800_000;

    #[test]
    fn unknown_until_set_then_runs() {
        let mut w = WallClock::new(1_700_000_000);
        assert_eq!((w.now(5000), w.trust(5000)), (None, Trust::Unknown));
        assert!(w.offer(Source::Ntp, T + 400, 5000));
        assert_eq!(w.now_ms(5600), Some(T + 1000));
        assert_eq!(w.trust(5600), Trust::Synced);
        assert_eq!(w.trust(5000 + DAY_MS), Trust::Coasting);
        assert_eq!(w.now_ms(5000 + DAY_MS), Some(T + 400 + DAY_MS as i64), "still runs with no network");
    }

    #[test]
    fn refuses_absurd_times() {
        let mut w = WallClock::new(1_700_000_000);
        for bad in [0, 1_262_304_000_000, i64::MIN, i64::MAX] {
            assert!(!w.offer(Source::User, bad, 0));
        }
        assert_eq!(w.now(0), None);
    }

    #[test]
    fn a_weaker_source_waits_a_day() {
        let mut w = WallClock::new(0);
        assert!(w.offer(Source::Ntp, T, 0));
        assert!(!w.offer(Source::HomeAssistant, T + 60_000, 1000));
        assert_eq!(w.now_ms(1000), Some(T + 1000));
        assert!(w.offer(Source::HomeAssistant, T, DAY_MS));
        assert!(w.offer(Source::Ntp, T, DAY_MS + 1));
        assert!(w.offer(Source::User, T, DAY_MS + 2));
    }

    #[test]
    fn a_wrong_saved_time_cannot_lock_the_clock_forever() {
        let build = 1_767_225_600;
        let mut c = WallClock::with_last_seen(build, Some(build + 50 * 365 * 86_400));
        let real = (build + 86_400) * 1000;
        assert!(!c.offer(Source::Ntp, real, 0), "the network may not turn time back");
        assert!(c.offer(Source::User, real, 0), "a person may");
        assert_eq!(c.now(0), Some(build + 86_400));
        assert!(!c.offer(Source::User, (build - 1) * 1000, 0), "but not to before this was built");
        // A saved time that cannot be real is not believed at all.
        let mut c = WallClock::with_last_seen(build, Some(i64::MAX));
        assert!(c.offer(Source::Ntp, real, 0));
    }
}
