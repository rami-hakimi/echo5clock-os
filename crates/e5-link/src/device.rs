//! What Home Assistant can see and do, and how that maps to the clock.

use e5_core::settings::read_time;
use e5_core::{Days, Panel};
use e5_display::HourMode;
use e5_hal::MicState;
use e5_time::{Source, Trust};

/// Longest message Home Assistant may show on the display, in characters.
const MAX_MESSAGE: usize = 200;

/// The clock's state as Home Assistant sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Volume, 0 to 100.
    pub volume: u8,
    /// Display level, 0 for automatic.
    pub brightness: u8,
    /// Whether the clock shows twelve hours.
    pub twelve_hours: bool,
    /// Hardware mute. Unknown is reported as unknown.
    pub mic: MicState,
    /// Room light.
    pub lux: Option<f32>,
    /// Whether something rings.
    pub ringing: bool,
    /// Next alarm in local time.
    pub next_alarm: String,
    /// All alarms, with their numbers.
    pub alarms: String,
    /// Where the time stands.
    pub time: &'static str,
    /// Wake word, if there is a detector.
    pub wake: Option<Wake>,
}

/// The wake word as Home Assistant sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wake {
    /// What to say.
    pub phrase: String,
    /// Languages it works for.
    pub languages: Vec<String>,
    /// Whether the clock listens for it.
    pub on: bool,
}

impl Wake {
    /// Reads the detector.
    pub fn of(gate: &crate::mic::WakeGate) -> Self {
        let ear = gate.ear();
        Self { phrase: ear.phrase().into(), languages: ear.languages().into(), on: gate.is_on() }
    }
}

impl Snapshot {
    /// Reads the clock.
    pub fn of(panel: &Panel, mic: MicState, lux: Option<f32>, wake: Option<Wake>, now_ms: u64) -> Self {
        let settings = panel.settings(now_ms);
        let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let next_alarm = panel.alarms().next().map_or("none".into(), |(_, at)| {
            let t = panel.tz().local(at);
            let day = t.to_seconds().map_or("", |s| days[usize::from(e5_time::weekday(s.div_euclid(e5_time::DAY)))]);
            format!("{day} {:02}:{:02}", t.hour, t.minute)
        });
        let list = panel.alarms().alarms().map(|a| {
            let off = if a.enabled { "" } else { " off" };
            format!("{}: {:02}:{:02} {}{off}", a.id, a.hour, a.minute, a.days)
        });
        // Home Assistant shows at most 255 characters.
        let mut alarms = list.collect::<Vec<_>>().join("; ");
        if alarms.len() > 250 {
            alarms.truncate(250);
            alarms += "...";
        }
        Self {
            wake,
            volume: settings.volume,
            brightness: settings.brightness.unwrap_or(0),
            twelve_hours: settings.hours == HourMode::H12,
            mic,
            // Whole numbers, so that noise does not cause constant messages.
            lux: lux.map(f32::round),
            ringing: panel.is_ringing(),
            next_alarm,
            alarms: if alarms.is_empty() { "none".into() } else { alarms },
            time: match panel.trust(now_ms) {
                Trust::Unknown => "unknown",
                Trust::Synced => "synced",
                Trust::Coasting => "running without sync",
            },
        }
    }
}

/// A step of a conversation, as Home Assistant reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceEvent {
    /// Home Assistant is ready for audio.
    Ready,
    /// It has heard enough: stop listening.
    HeardEnough,
    /// What it understood.
    Heard(String),
    /// Its answer.
    Answer(String),
    /// The conversation is over.
    Finished,
    /// Something went wrong.
    Failed(String),
}

/// Something Home Assistant asks for. There is deliberately no command that opens the microphone.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Volume, 0 to 100.
    Volume(u8),
    /// Display level, 0 for automatic.
    Brightness(u8),
    /// Twelve or twenty-four hours.
    TwelveHours(bool),
    /// Silence what is ringing.
    StopRinging,
    /// Add an alarm: `HH:MM` and days.
    AddAlarm(String, String),
    /// Delete an alarm.
    DeleteAlarm(i32),
    /// Start a countdown, in seconds.
    StartTimer(i32),
    /// Show text.
    Message(String),
    /// Stop listening for the wake word. There is no command to start: that is done at the clock or its
    /// setup page.
    WakeWordOff,
    /// The time, in seconds since 1970.
    Time(u32),
    /// Progress of a conversation. Handled by whoever runs the microphone.
    Voice(VoiceEvent),
}

impl Command {
    /// Does what was asked. The clock's own limits apply exactly as for a person.
    pub fn apply(&self, panel: &mut Panel, now_ms: u64) -> Result<(), String> {
        let text = |e: e5_core::Refused| e.to_string();
        match self {
            Self::Volume(v) => panel.set_volume(*v, now_ms),
            Self::Brightness(level) => panel.set_brightness(Some(*level).filter(|l| *l > 0)),
            Self::TwelveHours(on) => panel.set_hours(if *on { HourMode::H12 } else { HourMode::H24 }),
            Self::StopRinging => panel.stop_ringing(),
            Self::AddAlarm(time, days) => {
                let (hour, minute) = read_time(time.trim()).ok_or("time must be HH:MM")?;
                let days = days.trim().to_ascii_lowercase();
                let days = Days::parse(if days.is_empty() { "once" } else { &days })
                    .ok_or("days must be once, daily, weekdays, weekend or a list such as mon,thu")?;
                panel.add_alarm(hour, minute, days).map_err(text)?;
            }
            Self::DeleteAlarm(id) => panel.remove_alarm(u32::try_from(*id).unwrap_or(0)).map_err(text)?,
            Self::StartTimer(seconds) => {
                panel.start_countdown(u32::try_from(*seconds).unwrap_or(0), now_ms).map_err(text)?;
            }
            Self::Message(message) => {
                if message.trim().is_empty() || message.chars().count() > MAX_MESSAGE {
                    return Err(format!("message must have 1 to {MAX_MESSAGE} characters"));
                }
                panel.show_message(message).map_err(text)?;
            }
            Self::Time(seconds) => {
                if !panel.offer_time(Source::HomeAssistant, i64::from(*seconds) * 1000, now_ms) {
                    return Err("time not accepted".into());
                }
            }
            Self::WakeWordOff => panel.set_wake_word(false),
            Self::Voice(_) => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use e5_core::Settings;

    #[test]
    fn commands_reach_the_clock_and_bad_ones_do_not() {
        let mut p = Panel::new(Settings::default(), 0);
        let mut run = |c: Command| c.apply(&mut p, 0);
        assert_eq!(run(Command::Time(1_767_605_940)), Ok(()));
        assert_eq!(run(Command::AddAlarm("07:30".into(), "Weekdays".into())), Ok(()));
        assert_eq!(run(Command::AddAlarm("23:59".into(), String::new())), Ok(()));
        assert_eq!(run(Command::Volume(55)), Ok(()));
        assert_eq!(run(Command::TwelveHours(true)), Ok(()));
        for bad in [
            Command::AddAlarm("25:00".into(), "daily".into()),
            Command::AddAlarm("07:30".into(), "someday".into()),
            Command::DeleteAlarm(-1),
            Command::DeleteAlarm(77),
            Command::StartTimer(0),
            Command::StartTimer(i32::MIN),
            Command::StartTimer(i32::MAX),
            Command::Message(" ".into()),
            Command::Message("x".repeat(201)),
        ] {
            assert!(run(bad.clone()).is_err(), "{bad:?}");
        }
        p.tick(0);
        let s = Snapshot::of(&p, MicState::Unknown, Some(3.4), None, 0);
        assert_eq!((s.volume, s.brightness, s.twelve_hours, s.time), (55, 0, true, "synced"));
        assert_eq!(s.alarms, "1: 07:30 mon,tue,wed,thu,fri; 2: 23:59 once");
        assert_eq!(s.next_alarm, "Mon 23:59");
        assert_eq!((s.mic, s.lux), (MicState::Unknown, Some(3.0)));
    }

    #[test]
    fn the_alarm_list_stays_short() {
        let mut p = Panel::new(Settings::default(), 0);
        for _ in 0..32 {
            p.add_alarm(7, 30, Days::parse("mon,tue,thu").unwrap()).unwrap();
        }
        assert!(Snapshot::of(&p, MicState::Live, None, None, 0).alarms.len() <= 255);
    }
}
