//! Countdowns. They run on the monotonic clock, so setting the time does not disturb them, and they work
//! while the time is unknown. They do not survive a power cut.

use crate::Refused;

#[derive(Clone, Copy, Debug)]
struct Entry {
    id: u32,
    ends_ms: u64,
}

/// Running countdowns.
#[derive(Clone, Debug, Default)]
pub struct Countdowns {
    entries: Vec<Entry>,
    last_id: u32,
}

impl Countdowns {
    /// Most countdowns at once.
    pub const MAX: usize = 8;
    /// Longest countdown, in seconds: 99 h 59 min, the most the display can show.
    pub const MAX_SECONDS: u32 = 99 * 3600 + 59 * 60;

    /// Starts a countdown and returns its number.
    pub fn start(&mut self, seconds: u32, now_ms: u64) -> Result<u32, Refused> {
        if seconds == 0 || seconds > Self::MAX_SECONDS {
            return Err(Refused::Invalid);
        }
        if self.entries.len() >= Self::MAX {
            return Err(Refused::Full);
        }
        self.last_id = self.last_id.wrapping_add(1);
        self.entries.push(Entry { id: self.last_id, ends_ms: now_ms.saturating_add(u64::from(seconds) * 1000) });
        Ok(self.last_id)
    }

    /// Stops a countdown without ringing.
    pub fn cancel(&mut self, id: u32) -> Result<(), Refused> {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        if self.entries.len() == before { Err(Refused::NotFound) } else { Ok(()) }
    }

    /// Whether any is running.
    pub fn any(&self) -> bool {
        !self.entries.is_empty()
    }

    /// Seconds left on the one that ends first, rounded up so that zero means finished.
    pub fn soonest(&self, now_ms: u64) -> Option<u32> {
        let ends = self.entries.iter().map(|e| e.ends_ms).min()?;
        Some(ends.saturating_sub(now_ms).div_ceil(1000) as u32)
    }

    /// Removes finished countdowns and returns their numbers.
    pub fn take_finished(&mut self, now_ms: u64) -> Vec<u32> {
        let done = self.entries.iter().filter(|e| e.ends_ms <= now_ms).map(|e| e.id).collect();
        self.entries.retain(|e| e.ends_ms > now_ms);
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_down_and_finishes_once() {
        let mut c = Countdowns::default();
        let id = c.start(90, 1000).unwrap();
        assert_eq!((c.soonest(1000), c.soonest(1001), c.soonest(90_999)), (Some(90), Some(90), Some(1)));
        assert!(c.take_finished(90_999).is_empty());
        assert_eq!(c.take_finished(91_000), [id]);
        assert!(c.take_finished(92_000).is_empty() && !c.any());
    }

    #[test]
    fn several_at_once() {
        let mut c = Countdowns::default();
        let (long, short) = (c.start(60, 0).unwrap(), c.start(10, 0).unwrap());
        assert_eq!(c.soonest(0), Some(10));
        c.cancel(short).unwrap();
        assert_eq!(c.soonest(0), Some(60));
        assert_eq!(c.cancel(short), Err(Refused::NotFound));
        assert_eq!(c.take_finished(u64::MAX), [long]);
    }

    #[test]
    fn limits() {
        let mut c = Countdowns::default();
        assert_eq!(c.start(0, 0), Err(Refused::Invalid));
        assert_eq!(c.start(Countdowns::MAX_SECONDS + 1, 0), Err(Refused::Invalid));
        (0..Countdowns::MAX).for_each(|_| _ = c.start(1, 0).unwrap());
        assert_eq!(c.start(1, 0), Err(Refused::Full));
    }
}
