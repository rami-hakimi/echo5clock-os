//! Settings saved across restarts, as short lines of text.
//!
//! A damaged line is skipped and counted, so one bad byte cannot lose every alarm.

use e5_display::HourMode;
use e5_time::{PosixTz, Unix};

use crate::alarm::{Alarm, AlarmBook, Days};

const HEADER: &str = "echo5clock-settings 1";

/// Everything worth keeping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Time zone rule text.
    pub zone: String,
    /// Twelve or twenty-four hours.
    pub hours: HourMode,
    /// Volume, 0 to 100.
    pub volume: u8,
    /// Fixed display level, or `None` for automatic.
    pub brightness: Option<u8>,
    /// Whether the clock listens for its wake word. Off until someone switches it on, at the clock or
    /// on its setup page.
    pub wake_word: bool,
    /// Last known time. Only ever used as "at least this late", never shown.
    pub last_seen: Option<Unix>,
    /// Alarms.
    pub alarms: Vec<Alarm>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            zone: "UTC0".into(),
            hours: HourMode::H24,
            volume: 30,
            brightness: None,
            wake_word: false,
            last_seen: None,
            alarms: Vec::new(),
        }
    }
}

impl Settings {
    /// Longest text read, in bytes.
    pub const MAX_BYTES: usize = 16 * 1024;

    /// The time zone, or UTC if the text is bad.
    pub fn tz(&self) -> PosixTz {
        PosixTz::parse(&self.zone).unwrap_or(PosixTz::UTC)
    }

    /// Writes the settings as text.
    pub fn to_text(&self) -> String {
        use std::fmt::Write;
        let mut t = format!("{HEADER}\nzone {}\n", self.zone);
        let hours = if self.hours == HourMode::H12 { 12 } else { 24 };
        let _ = writeln!(t, "hours {hours}\nvolume {}", self.volume);
        if let Some(level) = self.brightness {
            let _ = writeln!(t, "brightness {level}");
        }
        if self.wake_word {
            t += "wake on\n";
        }
        if let Some(at) = self.last_seen {
            let _ = writeln!(t, "seen {at}");
        }
        for a in &self.alarms {
            let on = if a.enabled { "on" } else { "off" };
            let _ = writeln!(t, "alarm {} {:02}:{:02} {} {on}", a.id, a.hour, a.minute, a.days);
        }
        t
    }

    /// Reads settings. Returns them with the number of lines that were damaged, or `None` if this is not a
    /// settings file.
    pub fn from_text(text: &str) -> Option<(Self, usize)> {
        let mut lines = text.lines();
        if text.len() > Self::MAX_BYTES || lines.next() != Some(HEADER) {
            return None;
        }
        let (mut s, mut bad) = (Self::default(), 0);
        for line in lines {
            bad += usize::from(s.read_line(line).is_none());
        }
        Some((s, bad))
    }

    fn read_line(&mut self, line: &str) -> Option<()> {
        let (key, value) = line.split_once(' ')?;
        match key {
            "zone" => {
                PosixTz::parse(value).ok()?;
                self.zone = value.into();
            }
            "hours" => {
                self.hours = match value {
                    "12" => HourMode::H12,
                    "24" => HourMode::H24,
                    _ => return None,
                }
            }
            "volume" => self.volume = value.parse().ok().filter(|v| *v <= 100)?,
            "brightness" => self.brightness = Some(value.parse().ok().filter(|v| *v > 0)?),
            "wake" => {
                self.wake_word = match value {
                    "on" => true,
                    "off" => false,
                    _ => return None,
                }
            }
            "seen" => self.last_seen = Some(value.parse().ok()?),
            "alarm" => {
                let alarm = read_alarm(value)?;
                if self.alarms.len() >= AlarmBook::MAX || self.alarms.iter().any(|a| a.id == alarm.id) {
                    return None;
                }
                self.alarms.push(alarm);
            }
            _ => return None,
        }
        Some(())
    }
}

/// Reads `HH:MM`.
pub fn read_time(text: &str) -> Option<(u8, u8)> {
    let (h, m) = text.split_once(':')?;
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

fn read_alarm(text: &str) -> Option<Alarm> {
    let parts: Vec<&str> = text.split(' ').collect();
    let [id, time, days, on] = parts[..] else { return None };
    let (hour, minute) = read_time(time)?;
    let enabled = match on {
        "on" => true,
        "off" => false,
        _ => return None,
    };
    Some(Alarm { id: id.parse().ok()?, hour, minute, days: Days::parse(days)?, enabled })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Settings {
        let alarm =
            |id, hour, days: &str, enabled| Alarm { id, hour, minute: 5, days: Days::parse(days).unwrap(), enabled };
        Settings {
            zone: "CET-1CEST,M3.5.0,M10.5.0/3".into(),
            hours: HourMode::H12,
            volume: 55,
            brightness: Some(9),
            wake_word: true,
            last_seen: Some(1_798_588_800),
            alarms: vec![alarm(1, 7, "weekdays", true), alarm(4, 23, "once", false)],
        }
    }

    #[test]
    fn round_trips() {
        assert_eq!(Settings::from_text(&sample().to_text()), Some((sample(), 0)));
        assert_eq!(Settings::from_text(&Settings::default().to_text()), Some((Settings::default(), 0)));
    }

    #[test]
    fn one_bad_line_costs_one_line() {
        let text = sample().to_text().replace("volume 55", "volume 555");
        let (s, bad) = Settings::from_text(&text).unwrap();
        assert_eq!((s.volume, s.alarms.len(), bad), (30, 2, 1));
        for (value, bad) in [("off", 0), ("ON", 1), ("", 1)] {
            let (s, found) = Settings::from_text(&format!("{HEADER}\nwake {value}\n")).unwrap();
            assert_eq!((s.wake_word, found), (false, bad), "only a clear yes switches listening on");
        }
        assert_eq!(Settings::from_text("something else\n"), None);
        assert_eq!(Settings::from_text(&format!("{HEADER}\n{}", "x".repeat(Settings::MAX_BYTES))), None);
    }

    #[test]
    fn any_damage_is_survived() {
        let good = sample().to_text().into_bytes();
        for cut in 0..good.len() {
            let _ = Settings::from_text(&String::from_utf8_lossy(&good[..cut]));
        }
        let mut seed = 7u32;
        for _ in 0..50_000 {
            let mut bytes = good.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (seed >> 8) as usize % bytes.len();
                bytes[at] = seed as u8;
            }
            if let Some((s, _)) = Settings::from_text(&String::from_utf8_lossy(&bytes)) {
                assert!(s.volume <= 100 && s.alarms.iter().all(|a| a.hour < 24 && a.minute < 60));
                assert!(PosixTz::parse(&s.zone).is_ok());
            }
        }
    }
}
