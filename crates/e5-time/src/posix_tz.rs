//! POSIX `TZ` rules, such as `CET-1CEST,M3.5.0,M10.5.0/3`.
//!
//! One short string carries the offset and the daylight-saving rule, so the clock can apply future
//! changes with no network and no zone database.

use crate::civil::{Civil, days_from_civil, days_in_month, is_leap, weekday};
use crate::{DAY, Unix};

/// Why a rule was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TzError {
    /// Empty, too long or not ASCII.
    Text,
    /// Bad zone name.
    Name,
    /// Bad or out-of-range offset or time.
    Offset,
    /// Bad or missing daylight-saving rule.
    Rule,
}

impl std::fmt::Display for TzError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Text => "time zone text is empty, too long or not ASCII",
            Self::Name => "bad time zone name",
            Self::Offset => "bad time zone offset",
            Self::Rule => "bad daylight-saving rule",
        })
    }
}

impl std::error::Error for TzError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DayRule {
    /// `Jn`: day 1 to 365, February 29th never counted.
    Julian(u16),
    /// `n`: day 0 to 365, February 29th counted.
    Ordinal(u16),
    /// `Mm.w.d`: weekday `d` of week `w` of month `m`; week 5 is the last.
    Month { month: u8, week: u8, weekday: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Change {
    day: DayRule,
    /// Local time of the change in seconds after midnight. May be negative or beyond a day.
    time: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dst {
    offset: i32,
    start: Change,
    end: Change,
}

/// A time zone. Offsets are seconds east of UTC, the opposite sign to the text form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PosixTz {
    standard: i32,
    dst: Option<Dst>,
}

/// The instants a local time stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalTime {
    /// The usual case.
    Once(Unix),
    /// Skipped by a forward change. Holds the instant of the change.
    Skipped(Unix),
    /// Occurs twice around a backward change: first and second.
    Twice(Unix, Unix),
}

impl LocalTime {
    /// One instant to act on: the change itself if skipped, the first if repeated.
    pub fn first(self) -> Unix {
        match self {
            Self::Once(t) | Self::Skipped(t) | Self::Twice(t, _) => t,
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, byte: u8) -> bool {
        let hit = self.0.first() == Some(&byte);
        if hit {
            self.0 = &self.0[1..];
        }
        hit
    }

    fn number(&mut self, max: u16) -> Option<u16> {
        let digits = self.0.iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 || digits > 3 {
            return None;
        }
        let value = self.0[..digits].iter().fold(0u16, |n, b| n * 10 + u16::from(b - b'0'));
        self.0 = &self.0[digits..];
        (value <= max).then_some(value)
    }

    fn name(&mut self) -> Result<(), TzError> {
        let quoted = self.take(b'<');
        let ok = |b: &u8| if quoted { b.is_ascii_alphanumeric() || b"+-".contains(b) } else { b.is_ascii_alphabetic() };
        let length = self.0.iter().take_while(|b| ok(b)).count();
        self.0 = &self.0[length..];
        if length < 3 || (quoted && !self.take(b'>')) { Err(TzError::Name) } else { Ok(()) }
    }

    /// `[+-]hh[:mm[:ss]]` in seconds.
    fn time(&mut self, max_hours: u16) -> Result<i32, TzError> {
        let negative = self.take(b'-');
        if !negative {
            self.take(b'+');
        }
        let mut total = i32::from(self.number(max_hours).ok_or(TzError::Offset)?) * 3600;
        for unit in [60, 1] {
            if !self.take(b':') {
                break;
            }
            total += i32::from(self.number(59).ok_or(TzError::Offset)?) * unit;
        }
        Ok(if negative { -total } else { total })
    }

    fn ranged(&mut self, low: u16, high: u16) -> Result<u16, TzError> {
        self.number(high).filter(|n| *n >= low).ok_or(TzError::Rule)
    }

    fn change(&mut self) -> Result<Change, TzError> {
        if !self.take(b',') {
            return Err(TzError::Rule);
        }
        let day = if self.take(b'J') {
            DayRule::Julian(self.ranged(1, 365)?)
        } else if self.take(b'M') {
            let mut parts = [0u8; 3];
            for (i, (low, high)) in [(1, 12), (1, 5), (0, 6)].into_iter().enumerate() {
                if i > 0 && !self.take(b'.') {
                    return Err(TzError::Rule);
                }
                parts[i] = self.ranged(low, high)? as u8;
            }
            DayRule::Month { month: parts[0], week: parts[1], weekday: parts[2] }
        } else {
            DayRule::Ordinal(self.ranged(0, 365)?)
        };
        // RFC 9636 allows change times from -167 to 167 hours.
        let time = if self.take(b'/') { self.time(167)? } else { 2 * 3600 };
        Ok(Change { day, time })
    }
}

impl Change {
    /// The change in `year`, in seconds of local time.
    fn local(&self, year: i32) -> i64 {
        let first = days_from_civil(year, 1, 1);
        let day = match self.day {
            DayRule::Julian(n) => first + i64::from(n) - 1 + i64::from(is_leap(year) && n >= 60),
            DayRule::Ordinal(n) => first + i64::from(n),
            DayRule::Month { month, week, weekday: wanted } => {
                let start = days_from_civil(year, month, 1);
                let ahead = (i64::from(wanted) - i64::from(weekday(start))).rem_euclid(7);
                let mut day = ahead + 7 * (i64::from(week) - 1);
                while day >= i64::from(days_in_month(year, month)) {
                    day -= 7;
                }
                start + day
            }
        };
        day * DAY + i64::from(self.time)
    }
}

impl PosixTz {
    /// UTC.
    pub const UTC: Self = Self { standard: 0, dst: None };

    /// Longest rule accepted.
    pub const MAX_LEN: usize = 64;

    /// Reads a rule. A daylight-saving name without its change dates is refused, because guessing them
    /// would show a wrong time.
    pub fn parse(text: &str) -> Result<Self, TzError> {
        if text.is_empty() || text.len() > Self::MAX_LEN || !text.is_ascii() {
            return Err(TzError::Text);
        }
        let mut r = Reader(text.as_bytes());
        r.name()?;
        let standard = -r.time(24)?;
        if r.0.is_empty() {
            return Ok(Self { standard, dst: None });
        }
        r.name()?;
        let offset = if matches!(r.0.first(), None | Some(b',')) { standard + 3600 } else { -r.time(24)? };
        let (start, end) = (r.change()?, r.change()?);
        if r.0.is_empty() { Ok(Self { standard, dst: Some(Dst { offset, start, end }) }) } else { Err(TzError::Rule) }
    }

    /// Changes near `year` as (instant, offset from then on), in order.
    fn changes(&self, dst: &Dst, year: i32) -> [(Unix, i32); 6] {
        let mut all = [(0, 0); 6];
        for (pair, y) in all.as_chunks_mut::<2>().0.iter_mut().zip([year - 1, year, year + 1]) {
            pair[0] = (dst.start.local(y) - i64::from(self.standard), dst.offset);
            pair[1] = (dst.end.local(y) - i64::from(dst.offset), self.standard);
        }
        all.sort_unstable();
        all
    }

    /// Seconds east of UTC at an instant.
    pub fn offset_at(&self, utc: Unix) -> i32 {
        let Some(dst) = &self.dst else { return self.standard };
        let year = Civil::from_seconds(utc.saturating_add(i64::from(self.standard))).year;
        let changes = self.changes(dst, year);
        changes.iter().rev().find(|(at, _)| *at <= utc).map_or(self.standard, |(_, offset)| *offset)
    }

    /// Local date and time at an instant.
    pub fn local(&self, utc: Unix) -> Civil {
        Civil::from_seconds(utc.saturating_add(i64::from(self.offset_at(utc))))
    }

    /// The instants at which local clocks show `local`. `None` if a field is out of range.
    pub fn instants(&self, local: Civil) -> Option<LocalTime> {
        let seconds = local.to_seconds()?;
        let Some(dst) = &self.dst else { return Some(LocalTime::Once(seconds - i64::from(self.standard))) };
        let mut hits = [self.standard, dst.offset].map(|offset| {
            let utc = seconds - i64::from(offset);
            (self.offset_at(utc) == offset).then_some(utc)
        });
        hits.sort_unstable();
        Some(match hits {
            [Some(a), Some(b)] if a != b => LocalTime::Twice(a, b),
            [_, Some(a)] => LocalTime::Once(a),
            _ => {
                // Skipped: the change is the first one after the earlier of the two readings.
                let early = seconds - i64::from(self.standard.max(dst.offset));
                let changes = self.changes(dst, local.year);
                LocalTime::Skipped(changes.iter().map(|c| c.0).find(|at| *at > early).unwrap_or(early))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BERLIN: &str = "CET-1CEST,M3.5.0,M10.5.0/3";
    const NEW_YORK: &str = "EST5EDT,M3.2.0,M11.1.0";
    const SYDNEY: &str = "AEST-10AEDT,M10.1.0,M4.1.0/3";

    fn utc(text: &str) -> Unix {
        Civil::parse(text).unwrap().to_seconds().unwrap()
    }

    fn check(zone: &str, at: &str, local: &str) {
        let tz = PosixTz::parse(zone).unwrap();
        assert_eq!(tz.local(utc(at)), Civil::parse(local).unwrap(), "{zone} at {at}");
    }

    #[test]
    fn fixed_offsets() {
        check("UTC0", "2026-06-01 12:00", "2026-06-01 12:00");
        check("<+0545>-5:45", "2026-06-01 12:00", "2026-06-01 17:45");
        check("<-03>3", "2026-06-01 01:00", "2026-05-31 22:00");
    }

    #[test]
    fn changes_happen_at_the_right_second() {
        check(BERLIN, "2026-03-29 00:59:59", "2026-03-29 01:59:59");
        check(BERLIN, "2026-03-29 01:00:00", "2026-03-29 03:00:00");
        check(BERLIN, "2026-10-25 00:59:59", "2026-10-25 02:59:59");
        check(BERLIN, "2026-10-25 01:00:00", "2026-10-25 02:00:00");
        check(NEW_YORK, "2026-03-08 07:00:00", "2026-03-08 03:00:00");
        check(NEW_YORK, "2026-11-01 05:59:59", "2026-11-01 01:59:59");
        check(NEW_YORK, "2026-11-01 06:00:00", "2026-11-01 01:00:00");
        // South of the equator summer spans the new year.
        check(SYDNEY, "2026-12-31 13:30:00", "2027-01-01 00:30:00");
        check(SYDNEY, "2026-06-01 00:00:00", "2026-06-01 10:00:00");
        check(SYDNEY, "2026-04-04 16:00:00", "2026-04-05 02:00:00");
    }

    #[test]
    fn unusual_rules() {
        // Ireland's winter time is the "daylight" one, an hour behind; Greenland's changes have negative times.
        check("IST-1GMT0,M10.5.0,M3.5.0/1", "2026-01-10 12:00", "2026-01-10 12:00");
        check("IST-1GMT0,M10.5.0,M3.5.0/1", "2026-07-10 12:00", "2026-07-10 13:00");
        check("<-02>2<-01>,M3.5.0/-1,M10.5.0/0", "2026-03-29 01:00:00", "2026-03-29 00:00:00");
        check("AAA0BBB,J60/0,J300/0", "2024-02-29 12:00", "2024-02-29 12:00");
        check("AAA0BBB,J60/0,J300/0", "2024-03-01 00:00", "2024-03-01 01:00");
        check("AAA0BBB,59/0,300/0", "2024-02-29 00:00", "2024-02-29 01:00");
    }

    #[test]
    fn local_times_map_back() {
        let tz = PosixTz::parse(BERLIN).unwrap();
        let at = |t: &str| tz.instants(Civil::parse(t).unwrap()).unwrap();
        assert_eq!(at("2026-07-01 07:00"), LocalTime::Once(utc("2026-07-01 05:00")));
        assert_eq!(at("2026-03-29 02:30"), LocalTime::Skipped(utc("2026-03-29 01:00")));
        assert_eq!(at("2026-10-25 02:30"), LocalTime::Twice(utc("2026-10-25 00:30"), utc("2026-10-25 01:30")));
    }

    #[test]
    fn every_hour_of_three_years_round_trips() {
        for zone in [BERLIN, NEW_YORK, SYDNEY, "IST-1GMT0,M10.5.0,M3.5.0/1", "UTC0"] {
            let tz = PosixTz::parse(zone).unwrap();
            for hour in 0..3 * 366 * 24 {
                let t = utc("2026-01-01 00:00") + hour * 3600;
                match tz.instants(tz.local(t)).unwrap() {
                    LocalTime::Once(a) => assert_eq!(a, t, "{zone}"),
                    LocalTime::Twice(a, b) => assert!(a < b && (a == t || b == t), "{zone}"),
                    LocalTime::Skipped(_) => panic!("{zone}: a real time cannot be skipped"),
                }
            }
        }
    }

    #[test]
    fn refuses_bad_rules() {
        for bad in [
            "",
            "U0",
            "UTC",
            "UTC25",
            "UTC0:60",
            "CET-1CEST",
            "CET-1CEST,M3.5.0",
            "CET-1CEST,M13.1.0,M10.5.0",
            "CET-1CEST,M3.6.0,M10.5.0",
            "CET-1CEST,M3.5.7,M10.5.0",
            "CET-1CEST,J0,J5",
            "CET-1CEST,366,1",
            "CET-1CEST,M3.5.0,M10.5.0x",
            "<UTC0",
            "Europe/Berlin",
            "UTC99999999999",
            "CET-1CEST,M3.5.0/168,M10.5.0",
        ] {
            assert!(PosixTz::parse(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn random_text_never_panics() {
        let alphabet = b"ABCMJ<>,./:+-0123456789";
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut accepted = 0;
        for _ in 0..200_000 {
            let mut text = String::from(if seed & 1 == 0 { "AAA0BBB," } else { "" });
            for _ in 0..(seed >> 8) % 24 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                text.push(alphabet[(seed >> 32) as usize % alphabet.len()] as char);
            }
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            if let Ok(tz) = PosixTz::parse(&text) {
                accepted += 1;
                for t in [0, 1_798_588_800, -1_000_000_000, 32_503_680_000] {
                    let _ = tz.instants(tz.local(t));
                }
            }
        }
        assert!(accepted > 0, "the generator never made a valid rule");
    }
}
