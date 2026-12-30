//! Decides when to start a failed service again.
//!
//! It never gives up, but waits longer each time, so that a broken service cannot use up the processor the
//! clock needs.

/// First and longest pause before starting again.
const PAUSE_MS: u64 = 1_000;
const LONG_PAUSE_MS: u64 = 60_000;
/// A service that has run this long is taken to work, and its failures are forgotten.
pub const PROVEN_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Waiting(u64),
    Running(u64),
}

/// One supervised service.
#[derive(Clone, Copy, Debug)]
pub struct Service {
    state: State,
    failures: u32,
}

impl Default for Service {
    fn default() -> Self {
        Self { state: State::Waiting(0), failures: 0 }
    }
}

impl Service {
    /// Whether to start it now.
    pub fn is_due(&self, now_ms: u64) -> bool {
        matches!(self.state, State::Waiting(until) if now_ms >= until)
    }

    /// It was started.
    pub fn started(&mut self, now_ms: u64) {
        self.state = State::Running(now_ms);
    }

    /// It failed, or could not be started.
    pub fn failed(&mut self, now_ms: u64) {
        if self.is_proven(now_ms) {
            self.failures = 0;
        }
        let pause = (PAUSE_MS << self.failures.min(10)).min(LONG_PAUSE_MS);
        self.failures += 1;
        self.state = State::Waiting(now_ms + pause);
    }

    /// It was stopped on purpose.
    pub fn stopped(&mut self) {
        *self = Self::default();
    }

    /// Whether it has run long enough to be trusted. An update needs this from every service.
    pub fn is_proven(&self, now_ms: u64) -> bool {
        matches!(self.state, State::Running(since) if now_ms.saturating_sub(since) >= PROVEN_MS)
    }

    /// Failures in a row.
    pub fn failures(&self) -> u32 {
        self.failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_longer_each_time_but_never_gives_up() {
        let (mut s, mut now, mut starts) = (Service::default(), 0, Vec::new());
        while now < 600_000 {
            if s.is_due(now) {
                s.started(now);
                starts.push(now);
                now += 10;
                s.failed(now);
            }
            now += 10;
        }
        let gaps: Vec<_> = starts.windows(2).map(|w| (w[1] - w[0]) / 1000).collect();
        assert_eq!(gaps[..8], [1, 2, 4, 8, 16, 32, 60, 60]);
        assert!(gaps[8..].iter().all(|g| *g == 60));
    }

    #[test]
    fn good_running_is_rewarded() {
        let mut s = Service::default();
        for _ in 0..5 {
            s.started(0);
            s.failed(0);
        }
        s.started(100_000);
        assert!(!s.is_proven(159_999) && s.is_proven(160_000));
        s.failed(200_000);
        assert_eq!(s.failures(), 1);
        assert!(!s.is_due(200_999) && s.is_due(201_000));
    }
}
