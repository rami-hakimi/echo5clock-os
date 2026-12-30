//! Calendar arithmetic for the proleptic Gregorian calendar.

use crate::{DAY, Unix};

/// A date and time of day without a zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Civil {
    /// Year.
    pub year: i32,
    /// Month, 1 to 12.
    pub month: u8,
    /// Day of the month, 1 to 31.
    pub day: u8,
    /// Hour, 0 to 23.
    pub hour: u8,
    /// Minute, 0 to 59.
    pub minute: u8,
    /// Second, 0 to 59.
    pub second: u8,
}

/// Whether `year` has 366 days.
pub fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days in a month. 0 for a month that does not exist.
pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        2 => 28 + u8::from(is_leap(year)),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    }
}

/// Days from year 1, January 1st to January 1st of `year`.
fn days_before_year(year: i64) -> i64 {
    let past = year - 1;
    past * 365 + past.div_euclid(4) - past.div_euclid(100) + past.div_euclid(400)
}

const EPOCH_DAYS: i64 = 719_162; // days_before_year(1970)

/// Days from 1970-01-01 to a date. The month and day must be valid.
pub fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let months: i64 = (1..month).map(|m| i64::from(days_in_month(year, m))).sum();
    days_before_year(i64::from(year)) - EPOCH_DAYS + months + i64::from(day) - 1
}

/// Day of the week, 0 for Sunday.
pub fn weekday(days: i64) -> u8 {
    (days + 4).rem_euclid(7) as u8
}

impl Civil {
    /// The date and time `seconds` after 1970-01-01 00:00:00.
    pub fn from_seconds(seconds: i64) -> Self {
        let (days, clock) = (seconds.div_euclid(DAY), seconds.rem_euclid(DAY));
        let absolute = days + EPOCH_DAYS;
        // A guess from the mean year length is at most one year out.
        let mut year = (absolute * 400).div_euclid(146_097) + 1;
        while days_before_year(year) > absolute {
            year -= 1;
        }
        while days_before_year(year + 1) <= absolute {
            year += 1;
        }
        let year_i32 = year.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let mut rest = absolute - days_before_year(year);
        let mut month = 1;
        while month < 12 && rest >= i64::from(days_in_month(year_i32, month)) {
            rest -= i64::from(days_in_month(year_i32, month));
            month += 1;
        }
        Self {
            year: year_i32,
            month,
            day: (rest + 1) as u8,
            hour: (clock / 3600) as u8,
            minute: (clock / 60 % 60) as u8,
            second: (clock % 60) as u8,
        }
    }

    /// Seconds from 1970-01-01 00:00:00, or `None` if a field is out of range.
    pub fn to_seconds(self) -> Option<Unix> {
        let day_ok = self.day >= 1 && self.day <= days_in_month(self.year, self.month);
        if !day_ok || self.hour > 23 || self.minute > 59 || self.second > 59 {
            return None;
        }
        let clock = i64::from(self.hour) * 3600 + i64::from(self.minute) * 60 + i64::from(self.second);
        Some(days_from_civil(self.year, self.month, self.day) * DAY + clock)
    }

    /// Reads `YYYY-MM-DD HH:MM` with optional `:SS`.
    pub fn parse(text: &str) -> Option<Self> {
        let (date, time) = text.trim().split_once([' ', 'T'])?;
        let mut d = date.splitn(3, '-').map(|p| p.parse::<u16>().ok());
        let mut t = time.splitn(3, ':').map(|p| p.parse::<u8>().ok());
        let (year, month, day) = (d.next()??, d.next()??, d.next()??);
        let (hour, minute, second) = (t.next()??, t.next()??, t.next().unwrap_or(Some(0))?);
        let (month, day) = (u8::try_from(month).ok()?, u8::try_from(day).ok()?);
        let civil = Self { year: i32::from(year), month, day, hour, minute, second };
        civil.to_seconds().map(|_| civil)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates() {
        for (text, seconds, day) in [
            ("1970-01-01 00:00:00", 0, 4),
            ("2000-02-29 12:00:00", 951_825_600, 2),
            ("2001-09-09 01:46:40", 1_000_000_000, 0),
            ("2026-12-30 00:00:00", 1_798_588_800, 3),
            ("2038-01-19 03:14:08", 2_147_483_648, 2),
        ] {
            let c = Civil::parse(text).unwrap();
            assert_eq!(c.to_seconds(), Some(seconds), "{text}");
            assert_eq!(Civil::from_seconds(seconds), c);
            assert_eq!(weekday(seconds.div_euclid(DAY)), day, "{text}");
        }
    }

    #[test]
    fn every_day_for_four_centuries_round_trips() {
        let start = days_from_civil(1900, 1, 1);
        let mut previous = Civil::from_seconds((start - 1) * DAY);
        for day in start..start + 146_097 {
            let c = Civil::from_seconds(day * DAY);
            assert!(c > previous);
            assert_eq!(days_from_civil(c.year, c.month, c.day), day);
            previous = c;
        }
        assert_eq!((previous.year, previous.month, previous.day), (2299, 12, 31));
    }

    #[test]
    fn rejects_dates_that_do_not_exist() {
        for bad in ["2025-02-29 00:00", "2026-13-01 00:00", "2026-00-10 00:00", "2026-01-01 24:00", "2026-01-01", "x"] {
            assert!(Civil::parse(bad).is_none(), "{bad}");
        }
    }
}
