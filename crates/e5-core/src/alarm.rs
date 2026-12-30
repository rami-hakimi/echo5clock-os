//! Alarms on local time.

use e5_time::{Civil, DAY, PosixTz, Unix, weekday};

use crate::Refused;

/// Days of the week an alarm repeats on. Empty means it rings once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Days(u8);

const NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

impl Days {
    /// Rings once.
    pub const ONCE: Self = Self(0);
    /// Every day.
    pub const DAILY: Self = Self(0x7f);

    /// Whether `day` is included, 0 for Sunday.
    pub fn has(self, day: u8) -> bool {
        day < 7 && self.0 & (1 << day) != 0
    }

    /// Reads `once`, `daily`, `weekdays`, `weekend` or a list such as `mon,thu`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "once" => return Some(Self::ONCE),
            "daily" => return Some(Self::DAILY),
            "weekdays" => return Some(Self(0b011_1110)),
            "weekend" => return Some(Self(0b100_0001)),
            _ => {}
        }
        text.split(',').try_fold(0, |all, name| Some(all | 1 << NAMES.iter().position(|n| *n == name)?)).map(Self)
    }
}

impl std::fmt::Display for Days {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::ONCE => f.write_str("once"),
            Self::DAILY => f.write_str("daily"),
            _ => {
                let names: Vec<_> = (0..7).filter(|d| self.has(*d)).map(|d| NAMES[usize::from(d)]).collect();
                f.write_str(&names.join(","))
            }
        }
    }
}

/// One alarm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alarm {
    /// Number, unique in the book.
    pub id: u32,
    /// Local hour, 0 to 23.
    pub hour: u8,
    /// Local minute, 0 to 59.
    pub minute: u8,
    /// Repeat days.
    pub days: Days,
    /// Whether it will ring.
    pub enabled: bool,
}

impl Alarm {
    /// First ring strictly after `after`.
    ///
    /// A local time skipped by a clock change rings at the change. One that occurs twice rings the first time.
    pub fn next_after(&self, tz: &PosixTz, after: Unix) -> Option<Unix> {
        let today = tz.local(after).to_seconds()?.div_euclid(DAY);
        (today - 1..=today + 8)
            .filter(|day| self.days == Days::ONCE || self.days.has(weekday(*day)))
            .filter_map(|day| {
                let date = Civil::from_seconds(day * DAY);
                let local = Civil { hour: self.hour, minute: self.minute, second: 0, ..date };
                tz.instants(local).map(|t| t.first())
            })
            .find(|at| *at > after)
    }
}

#[derive(Clone, Debug)]
struct Entry {
    alarm: Alarm,
    next: Option<Unix>,
    last_rung: Option<Unix>,
    /// Added while the time was unknown, so earlier rings do not count as missed.
    added_blind: bool,
}

/// Alarms that came due.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Due {
    /// Ring these now.
    pub ring: Vec<u32>,
    /// Too late to ring: number and time it should have rung.
    pub missed: Vec<(u32, Unix)>,
}

/// All alarms and when each rings next.
#[derive(Clone, Debug)]
pub struct AlarmBook {
    entries: Vec<Entry>,
    tz: PosixTz,
    last_check: Option<Unix>,
}

impl AlarmBook {
    /// Most alarms kept.
    pub const MAX: usize = 32;
    /// How late, in seconds, an alarm may still ring, for example after a short power cut.
    pub const GRACE: i64 = 600;

    /// An empty book.
    pub fn new(tz: PosixTz) -> Self {
        Self { entries: Vec::new(), tz, last_check: None }
    }

    /// The alarms, in the order added.
    pub fn alarms(&self) -> impl Iterator<Item = &Alarm> {
        self.entries.iter().map(|e| &e.alarm)
    }

    /// The next alarm and its time.
    pub fn next(&self) -> Option<(u32, Unix)> {
        self.entries.iter().filter_map(|e| Some((e.alarm.id, e.next?))).min_by_key(|n| n.1)
    }

    /// Whether any alarm is on.
    pub fn any_enabled(&self) -> bool {
        self.entries.iter().any(|e| e.alarm.enabled)
    }

    /// Adds an alarm and returns its number.
    pub fn add(&mut self, hour: u8, minute: u8, days: Days) -> Result<u32, Refused> {
        let id = self.entries.iter().map(|e| e.alarm.id).max().unwrap_or(0).checked_add(1).ok_or(Refused::Full)?;
        self.insert(Alarm { id, hour, minute, days, enabled: true })?;
        if let Some(entry) = self.entries.last_mut() {
            entry.added_blind = self.last_check.is_none();
        }
        Ok(id)
    }

    /// Puts back a saved alarm.
    pub fn insert(&mut self, alarm: Alarm) -> Result<(), Refused> {
        if alarm.hour > 23 || alarm.minute > 59 || self.entries.iter().any(|e| e.alarm.id == alarm.id) {
            return Err(Refused::Invalid);
        }
        if self.entries.len() >= Self::MAX {
            return Err(Refused::Full);
        }
        let mut entry = Entry { alarm, next: None, last_rung: None, added_blind: false };
        if let Some(now) = self.last_check {
            arm(&mut entry, &self.tz, now);
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Deletes an alarm.
    pub fn remove(&mut self, id: u32) -> Result<(), Refused> {
        let before = self.entries.len();
        self.entries.retain(|e| e.alarm.id != id);
        if self.entries.len() == before { Err(Refused::NotFound) } else { Ok(()) }
    }

    /// Turns an alarm on or off.
    pub fn enable(&mut self, id: u32, enabled: bool) -> Result<(), Refused> {
        let entry = self.entries.iter_mut().find(|e| e.alarm.id == id).ok_or(Refused::NotFound)?;
        entry.alarm.enabled = enabled;
        entry.next = None;
        entry.last_rung = None;
        entry.added_blind = self.last_check.is_none();
        if let Some(now) = self.last_check {
            arm(entry, &self.tz, now);
        }
        Ok(())
    }

    /// Changes the time zone. Alarms keep their local time.
    pub fn set_zone(&mut self, tz: PosixTz) {
        self.tz = tz;
        if let Some(now) = self.last_check {
            self.entries.iter_mut().for_each(|e| arm(e, &tz, now));
        }
    }

    /// Call when the time becomes known after a start. `last_seen` is the last time saved before it.
    ///
    /// Alarms that came due in between are found by the next [`AlarmBook::check`].
    pub fn resume(&mut self, last_seen: Option<Unix>, now: Unix) {
        let from = last_seen.map_or(now, |t| t.min(now));
        for entry in &mut self.entries {
            arm(entry, &self.tz, if entry.added_blind { now } else { from });
            entry.added_blind = false;
        }
        self.last_check = Some(now);
    }

    /// Finds alarms that are due. Copes with the time jumping either way.
    pub fn check(&mut self, now: Unix) -> Due {
        let Some(last) = self.last_check else {
            self.resume(None, now);
            return Due::default();
        };
        let mut due = Due::default();
        for entry in &mut self.entries {
            if now < last {
                // The clock was set back. A small correction must not ring the same alarm twice; after a
                // large one the earlier ring was at a wrong time, so it does ring again.
                let rung = entry.last_rung.filter(|t| t - now <= Self::GRACE);
                arm(entry, &self.tz, rung.map_or(now, |t| t.max(now)));
            }
            let Some(at) = entry.next.filter(|at| *at <= now) else { continue };
            if now - at <= Self::GRACE {
                due.ring.push(entry.alarm.id);
            } else {
                due.missed.push((entry.alarm.id, at));
            }
            entry.last_rung = Some(at);
            if entry.alarm.days == Days::ONCE {
                entry.alarm.enabled = false;
            }
            arm(entry, &self.tz, now);
        }
        self.last_check = Some(now);
        due
    }
}

fn arm(entry: &mut Entry, tz: &PosixTz, after: Unix) {
    entry.next = if entry.alarm.enabled { entry.alarm.next_after(tz, after) } else { None };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn berlin() -> PosixTz {
        PosixTz::parse("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
    }

    fn utc(text: &str) -> Unix {
        Civil::parse(text).unwrap().to_seconds().unwrap()
    }

    fn book(now: &str, alarms: &[(u8, u8, &str)]) -> AlarmBook {
        let mut b = AlarmBook::new(berlin());
        b.resume(None, utc(now));
        for (h, m, d) in alarms {
            b.add(*h, *m, Days::parse(d).unwrap()).unwrap();
        }
        b
    }

    /// Runs second by second and returns the local times of all rings.
    fn rings(b: &mut AlarmBook, from: &str, to: &str) -> Vec<String> {
        let mut out = Vec::new();
        for t in utc(from)..utc(to) {
            let due = b.check(t);
            assert!(due.missed.is_empty());
            let c = berlin().local(t);
            out.extend(due.ring.iter().map(|_| format!("{:02}-{:02} {:02}:{:02}", c.month, c.day, c.hour, c.minute)));
        }
        out
    }

    #[test]
    fn weekday_alarm_keeps_local_time_across_a_clock_change() {
        let mut b = book("2026-03-26 12:00", &[(7, 0, "weekdays")]);
        // Friday in winter time, then Monday in summer time.
        assert_eq!(
            rings(&mut b, "2026-03-26 12:00", "2026-03-31 12:00"),
            ["03-27 07:00", "03-30 07:00", "03-31 07:00"]
        );
    }

    #[test]
    fn skipped_and_repeated_times_ring_once() {
        let mut spring = book("2026-03-28 12:00", &[(2, 30, "daily")]);
        assert_eq!(rings(&mut spring, "2026-03-28 12:00", "2026-03-30 12:00"), ["03-29 03:00", "03-30 02:30"]);
        let mut autumn = book("2026-10-24 12:00", &[(2, 30, "daily")]);
        assert_eq!(rings(&mut autumn, "2026-10-24 12:00", "2026-10-26 12:00"), ["10-25 02:30", "10-26 02:30"]);
    }

    #[test]
    fn one_time_alarm_turns_itself_off() {
        let mut b = book("2026-01-05 12:00", &[(6, 0, "once")]);
        assert_eq!(rings(&mut b, "2026-01-05 12:00", "2026-01-08 00:00"), ["01-06 06:00"]);
        assert!(!b.any_enabled());
        assert_eq!(b.next(), None);
    }

    #[test]
    fn after_a_power_cut_recent_alarms_ring_and_old_ones_are_reported() {
        let start = |now: &str| {
            let mut b = AlarmBook::new(berlin());
            b.insert(Alarm { id: 1, hour: 7, minute: 0, days: Days::DAILY, enabled: true }).unwrap();
            b.resume(Some(utc("2026-01-05 04:00")), utc(now));
            b.check(utc(now))
        };
        assert_eq!(start("2026-01-05 06:09").ring, [1]);
        assert_eq!(start("2026-01-05 06:20").missed, [(1, utc("2026-01-05 06:00"))]);
        assert_eq!(start("2026-01-05 05:59"), Due::default());
        assert_eq!(start("2026-01-09 12:00").missed.len(), 1, "a long outage is reported once");
    }

    #[test]
    fn an_alarm_added_before_the_time_is_known_is_not_missed() {
        let mut b = AlarmBook::new(berlin());
        b.add(7, 0, Days::DAILY).unwrap();
        b.resume(Some(utc("2026-01-01 00:00")), utc("2026-01-05 12:00"));
        assert_eq!(b.check(utc("2026-01-05 12:00")), Due::default());
        assert_eq!(b.next(), Some((1, utc("2026-01-06 06:00"))));
    }

    #[test]
    fn setting_the_clock_back() {
        let mut small = book("2026-01-05 05:00", &[(7, 0, "daily")]);
        assert_eq!(small.check(utc("2026-01-05 06:00:01")).ring, [1]);
        assert!(small.check(utc("2026-01-05 05:59:50")).ring.is_empty());
        assert!(small.check(utc("2026-01-05 06:00:05")).ring.is_empty(), "a small correction does not ring twice");
        let mut large = book("2026-01-05 05:00", &[(7, 0, "daily")]);
        assert_eq!(large.check(utc("2026-01-05 06:00:01")).ring, [1]);
        assert!(large.check(utc("2026-01-05 03:00:00")).ring.is_empty());
        assert_eq!(large.check(utc("2026-01-05 06:00:00")).ring, [1], "the first ring was at a wrong time");
    }

    #[test]
    fn limits_and_bad_values() {
        let mut b = book("2026-01-05 12:00", &[]);
        assert_eq!(b.add(24, 0, Days::ONCE), Err(Refused::Invalid));
        assert_eq!(b.add(0, 60, Days::ONCE), Err(Refused::Invalid));
        (0..AlarmBook::MAX).for_each(|_| _ = b.add(1, 1, Days::ONCE).unwrap());
        assert_eq!(b.add(1, 1, Days::ONCE), Err(Refused::Full));
        assert_eq!(b.remove(999), Err(Refused::NotFound));
        assert_eq!(Days::parse("mon,xyz"), None);
        for text in ["once", "daily", "mon,wed", "sun,sat"] {
            assert_eq!(Days::parse(text).unwrap().to_string(), text);
        }
    }
}
