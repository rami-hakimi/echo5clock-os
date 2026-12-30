//! What the clock shows and how it reacts.
//!
//! Order of importance on the display: ringing, volume, message, countdown, time.

use std::collections::VecDeque;

use e5_display::{
    ClockFace, Dimmer, DimmerConfig, Dot, Frame, HourMode, Scroller, clock_face, countdown_face, volume_face,
};
use e5_hal::{Button, ButtonEvent, MicState, Rgb};
use e5_time::{PosixTz, Source, Trust, TzError, Unix, WallClock};

use crate::Refused;
use crate::alarm::{AlarmBook, Days};
use crate::countdown::Countdowns;
use crate::settings::Settings;

/// Holding the action button this long stops an alarm instead of snoozing it.
pub const HOLD_MS: u64 = 1500;
/// Holding both volume buttons this long opens Wi-Fi setup.
pub const SETUP_HOLD_MS: u64 = 5000;
/// Snooze time.
pub const SNOOZE_MS: u64 = 9 * 60_000;
/// Ringing stops by itself after this.
pub const RING_LIMIT_MS: u64 = 15 * 60_000;
const SHOW_VOLUME_MS: u64 = 1500;
const SHOW_COUNTDOWN_MS: u64 = 5000;
const SCROLL_STEP_MS: u32 = 60;
const HOLD_TEXT_MS: u32 = 3000;
const MAX_MESSAGES: usize = 8;
const VOLUME_STEP: u8 = 5;
/// The display is at least this bright while ringing.
const RINGING_LEVEL: u8 = 96;

/// A sound the panel would like played. Whether it may be is for the speaker policy to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// Alarm tone.
    Alarm,
    /// End of a countdown.
    Countdown,
}

/// What to show now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// The picture.
    pub frame: Frame,
    /// Display level, before the hardware's own limit.
    pub level: u8,
    /// Ring colour.
    pub ring: Rgb,
    /// Sound wanted.
    pub sound: Option<Sound>,
}

#[derive(Clone, Debug)]
struct Ringing {
    since_ms: u64,
    alarms: Vec<u32>,
    countdown: bool,
}

/// The clock.
#[derive(Clone, Debug)]
pub struct Panel {
    settings: Settings,
    tz: PosixTz,
    clock: WallClock,
    clock_known: bool,
    alarms: AlarmBook,
    countdowns: Countdowns,
    dimmer: Dimmer,
    lux_at_ms: u64,
    mic: MicState,
    ringing: Option<Ringing>,
    snoozed: Vec<(u32, u64)>,
    messages: VecDeque<Scroller>,
    message_since: Option<u64>,
    volume_until: u64,
    countdown_until: u64,
    action_down: Option<u64>,
    /// When each volume button went down, and the volume before that.
    volume_down: [Option<u64>; 2],
    volume_before: u8,
    setup_wanted: bool,
    talk_wanted: bool,
    listening: bool,
}

impl Panel {
    /// Starts from saved settings with the time unknown. `floor` is a time that has certainly passed.
    pub fn new(settings: Settings, floor: Unix) -> Self {
        let tz = settings.tz();
        let mut alarms = AlarmBook::new(tz);
        for alarm in &settings.alarms {
            // Settings are already checked; a refused alarm would only be a duplicate.
            let _ = alarms.insert(*alarm);
        }
        Self {
            clock: WallClock::with_last_seen(floor, settings.last_seen),
            clock_known: false,
            tz,
            alarms,
            countdowns: Countdowns::default(),
            dimmer: Dimmer::new(DimmerConfig::default()),
            lux_at_ms: 0,
            mic: MicState::Unknown,
            ringing: None,
            snoozed: Vec::new(),
            messages: VecDeque::new(),
            message_since: None,
            volume_until: 0,
            countdown_until: 0,
            action_down: None,
            volume_down: [None; 2],
            volume_before: 0,
            setup_wanted: false,
            talk_wanted: false,
            listening: false,
            settings,
        }
    }

    /// Settings to save, with the current alarms and time.
    pub fn settings(&self, now_ms: u64) -> Settings {
        Settings {
            alarms: self.alarms.alarms().copied().collect(),
            last_seen: self.clock.now(now_ms).or(self.settings.last_seen),
            ..self.settings.clone()
        }
    }

    /// The alarms, read-only.
    pub fn alarms(&self) -> &AlarmBook {
        &self.alarms
    }

    /// Current time, if known.
    pub fn now(&self, now_ms: u64) -> Option<Unix> {
        self.clock.now(now_ms)
    }

    /// How far the time can be trusted.
    pub fn trust(&self, now_ms: u64) -> Trust {
        self.clock.trust(now_ms)
    }

    /// Time zone in use.
    pub fn tz(&self) -> &PosixTz {
        &self.tz
    }

    /// Volume, 0 to 100.
    pub fn volume(&self) -> u8 {
        self.settings.volume
    }

    /// Sets the volume and shows it.
    pub fn set_volume(&mut self, volume: u8, now_ms: u64) {
        self.settings.volume = volume.min(100);
        self.volume_until = now_ms + SHOW_VOLUME_MS;
    }

    /// Whether something is ringing.
    pub fn is_ringing(&self) -> bool {
        self.ringing.is_some()
    }

    /// Offers the time. Returns whether it was taken.
    pub fn offer_time(&mut self, source: Source, utc_ms: i64, now_ms: u64) -> bool {
        self.clock.offer(source, utc_ms, now_ms)
    }

    /// Changes the time zone.
    pub fn set_zone(&mut self, text: &str) -> Result<(), TzError> {
        self.tz = PosixTz::parse(text)?;
        self.settings.zone = text.into();
        self.alarms.set_zone(self.tz);
        Ok(())
    }

    /// Chooses twelve or twenty-four hours.
    pub fn set_hours(&mut self, hours: HourMode) {
        self.settings.hours = hours;
    }

    /// Fixes the display level, or `None` for automatic.
    pub fn set_brightness(&mut self, level: Option<u8>) {
        self.settings.brightness = level.map(|l| l.max(1));
    }

    /// Whether the clock may listen for its wake word.
    pub fn wake_word(&self) -> bool {
        self.settings.wake_word
    }

    /// Switches listening for the wake word on or off. Only something done at the clock, or on the
    /// setup page that is opened there, may switch it on.
    pub fn set_wake_word(&mut self, on: bool) {
        self.settings.wake_word = on;
    }

    /// Adds an alarm.
    pub fn add_alarm(&mut self, hour: u8, minute: u8, days: Days) -> Result<u32, Refused> {
        self.alarms.add(hour, minute, days)
    }

    /// Deletes an alarm and silences it if it is ringing or snoozed.
    pub fn remove_alarm(&mut self, id: u32) -> Result<(), Refused> {
        self.alarms.remove(id)?;
        self.silence_alarm(id);
        Ok(())
    }

    /// Turns an alarm on or off. Off also silences it.
    pub fn enable_alarm(&mut self, id: u32, enabled: bool) -> Result<(), Refused> {
        self.alarms.enable(id, enabled)?;
        if !enabled {
            self.silence_alarm(id);
        }
        Ok(())
    }

    fn silence_alarm(&mut self, id: u32) {
        self.snoozed.retain(|s| s.0 != id);
        if let Some(r) = &mut self.ringing {
            r.alarms.retain(|a| *a != id);
            if r.alarms.is_empty() && !r.countdown {
                self.ringing = None;
            }
        }
    }

    /// Starts a countdown.
    pub fn start_countdown(&mut self, seconds: u32, now_ms: u64) -> Result<u32, Refused> {
        let id = self.countdowns.start(seconds, now_ms)?;
        self.countdown_until = now_ms + SHOW_COUNTDOWN_MS;
        Ok(id)
    }

    /// Stops a countdown.
    pub fn cancel_countdown(&mut self, id: u32) -> Result<(), Refused> {
        self.countdowns.cancel(id)
    }

    /// Shows a message, after any that are waiting.
    pub fn show_message(&mut self, text: &str) -> Result<(), Refused> {
        if self.messages.len() >= MAX_MESSAGES {
            return Err(Refused::Full);
        }
        self.messages.push_back(Scroller::new(text, SCROLL_STEP_MS, HOLD_TEXT_MS));
        Ok(())
    }

    /// Whether a message is showing or waiting.
    pub fn has_message(&self) -> bool {
        !self.messages.is_empty()
    }

    /// Drops all messages.
    pub fn clear_messages(&mut self) {
        self.messages.clear();
        self.message_since = None;
    }

    /// Whether the person asked to talk since the last call.
    pub fn take_talk_request(&mut self) -> bool {
        std::mem::take(&mut self.talk_wanted)
    }

    /// Whether the person asked for Wi-Fi setup since the last call.
    pub fn take_setup_request(&mut self) -> bool {
        std::mem::take(&mut self.setup_wanted)
    }

    /// Tells whether the microphone is in use, which the ring then shows.
    pub fn listening(&mut self, on: bool) {
        self.listening = on;
    }

    /// Takes a light reading.
    pub fn light(&mut self, lux: Option<f32>, now_ms: u64) {
        self.dimmer.update(lux, now_ms.saturating_sub(self.lux_at_ms));
        self.lux_at_ms = now_ms;
    }

    /// Takes the state of the hardware mute.
    pub fn mic(&mut self, state: MicState) {
        self.mic = state;
    }

    /// Takes a button event.
    pub fn button(&mut self, event: ButtonEvent, now_ms: u64) {
        match (event.button, event.pressed) {
            (Button::Action, true) => self.action_down = Some(now_ms),
            (Button::Action, false) => {
                if let Some(down) = self.action_down.take() {
                    if now_ms - down < HOLD_MS {
                        self.short_press(down, now_ms);
                    } else {
                        self.stop_ringing();
                    }
                }
            }
            (button, false) => self.volume_down[usize::from(button == Button::VolumeUp)] = None,
            (button, true) => {
                if self.volume_down == [None; 2] {
                    self.volume_before = self.settings.volume;
                }
                self.volume_down[usize::from(button == Button::VolumeUp)] = Some(now_ms);
                let v = self.settings.volume;
                let up = button == Button::VolumeUp;
                self.set_volume(if up { v + VOLUME_STEP } else { v.saturating_sub(VOLUME_STEP) }, now_ms);
            }
        }
    }

    fn short_press(&mut self, down_ms: u64, now_ms: u64) {
        match self.ringing.take() {
            // Pressed before it rang: the press was meant for something else.
            Some(r) if down_ms < r.since_ms => self.ringing = Some(r),
            Some(r) => self.snoozed.extend(r.alarms.iter().map(|id| (*id, now_ms + SNOOZE_MS))),
            // The first press shows a running countdown; the next one talks.
            None if self.countdowns.any() && now_ms >= self.countdown_until => {
                self.countdown_until = now_ms + SHOW_COUNTDOWN_MS;
            }
            None => self.talk_wanted = true,
        }
    }

    /// Stops everything that rings or is snoozed. Repeating alarms stay set for their next day.
    pub fn stop_ringing(&mut self) {
        self.ringing = None;
        self.snoozed.clear();
    }

    /// Moves time on and returns what to show. Call it at least a few times a second.
    pub fn tick(&mut self, now_ms: u64) -> View {
        if self.action_down.is_some_and(|down| now_ms.saturating_sub(down) >= HOLD_MS) {
            self.action_down = None;
            self.stop_ringing();
        }
        if let [Some(a), Some(b)] = self.volume_down
            && now_ms.saturating_sub(a.max(b)) >= SETUP_HOLD_MS
        {
            self.volume_down = [None; 2];
            self.set_volume(self.volume_before, now_ms);
            self.setup_wanted = true;
        }
        self.find_due(now_ms);
        let frame = self.draw(now_ms);
        View { frame, level: self.level(), ring: self.ring_colour(), sound: self.sound() }
    }

    fn find_due(&mut self, now_ms: u64) {
        if let Some(now) = self.clock.now(now_ms) {
            if !self.clock_known {
                self.clock_known = true;
                self.alarms.resume(self.settings.last_seen, now);
            }
            let due = self.alarms.check(now);
            if !due.ring.is_empty() {
                self.ring(now_ms).alarms.extend(due.ring);
            }
            for (_, at) in due.missed {
                self.report_missed(at);
            }
        }
        let (again, later): (Vec<_>, Vec<_>) = self.snoozed.iter().partition(|s| s.1 <= now_ms);
        self.snoozed = later;
        if !again.is_empty() {
            self.ring(now_ms).alarms.extend(again.iter().map(|s| s.0));
        }
        if !self.countdowns.take_finished(now_ms).is_empty() {
            self.ring(now_ms).countdown = true;
        }
        if self.ringing.as_ref().is_some_and(|r| now_ms - r.since_ms >= RING_LIMIT_MS) {
            let unanswered = self.ringing.take().is_some_and(|r| !r.alarms.is_empty());
            if let Some(now) = self.clock.now(now_ms).filter(|_| unanswered) {
                self.report_missed(now - (RING_LIMIT_MS / 1000) as i64);
            }
        }
    }

    fn ring(&mut self, now_ms: u64) -> &mut Ringing {
        self.ringing.get_or_insert(Ringing { since_ms: now_ms, alarms: Vec::new(), countdown: false })
    }

    fn report_missed(&mut self, at: Unix) {
        let local = self.tz.local(at);
        // If the queue is full the user has enough to read already.
        let _ = self.show_message(&format!("Missed alarm {:02}:{:02}", local.hour, local.minute));
    }

    fn draw(&mut self, now_ms: u64) -> Frame {
        let (frame, message_visible) = self.picture(now_ms);
        if !message_visible {
            // A message that was interrupted starts again afterwards.
            self.message_since = None;
        }
        let mut frame = frame;
        if self.countdowns.any() {
            frame.set_dot(Dot::Timer, 255);
        }
        let snooze_blink = !self.snoozed.is_empty() && now_ms % 2000 >= 1000;
        if (self.alarms.any_enabled() || !self.snoozed.is_empty()) && !snooze_blink {
            frame.set_dot(Dot::Alarm, 255);
        }
        frame
    }

    fn picture(&mut self, now_ms: u64) -> (Frame, bool) {
        if let Some(r) = &self.ringing {
            let face = if r.alarms.is_empty() { countdown_face(0) } else { self.time_face(now_ms, true) };
            // Flash between full and low light; never fully dark.
            let bright = (now_ms - r.since_ms) % 1000 < 500;
            return (if bright { face } else { dimmed(&face) }, false);
        }
        if now_ms < self.volume_until {
            return (volume_face(self.settings.volume), false);
        }
        while let Some(message) = self.messages.front() {
            let since = *self.message_since.get_or_insert(now_ms);
            if let Some(frame) = message.frame(now_ms - since) {
                return (frame, true);
            }
            self.messages.pop_front();
            self.message_since = None;
        }
        if let Some(left) = self.countdowns.soonest(now_ms)
            && (now_ms < self.countdown_until || left <= 60)
        {
            return (countdown_face(left), false);
        }
        (self.time_face(now_ms, now_ms % 1000 < 500), false)
    }

    fn time_face(&self, now_ms: u64, colon: bool) -> Frame {
        let time = self.clock.now(now_ms).map(|t| {
            let c = self.tz.local(t);
            (c.hour, c.minute)
        });
        clock_face(ClockFace { time, mode: self.settings.hours, colon })
    }

    fn level(&self) -> u8 {
        let level = self.settings.brightness.unwrap_or(self.dimmer.level());
        if self.ringing.is_some() { level.max(RINGING_LEVEL) } else { level }
    }

    /// The mute state always shows, even while something rings.
    fn ring_colour(&self) -> Rgb {
        match self.mic {
            MicState::Muted => Rgb(120, 0, 0),
            MicState::Unknown => Rgb(100, 50, 0),
            MicState::Live if self.listening => Rgb(0, 60, 120),
            MicState::Live if self.ringing.is_some() => Rgb(80, 80, 60),
            MicState::Live => Rgb(0, 0, 0),
        }
    }

    fn sound(&self) -> Option<Sound> {
        self.ringing.as_ref().map(|r| if r.alarms.is_empty() { Sound::Countdown } else { Sound::Alarm })
    }
}

fn dimmed(frame: &Frame) -> Frame {
    let mut out = Frame::new();
    for x in 0..e5_display::COLS as i32 {
        for y in 0..e5_display::ROWS as i32 {
            out.set(x, y, frame.get(x, y) / 5);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use e5_time::Civil;

    fn utc(text: &str) -> i64 {
        Civil::parse(text).unwrap().to_seconds().unwrap() * 1000
    }

    /// A panel at 06:59:00 UTC with an alarm at 07:00.
    fn ready() -> Panel {
        let mut p = Panel::new(Settings::default(), 0);
        p.mic(MicState::Live);
        assert!(p.offer_time(Source::Ntp, utc("2026-01-05 06:59"), 0));
        p.tick(0);
        p.add_alarm(7, 0, Days::DAILY).unwrap();
        p
    }

    fn press(p: &mut Panel, button: Button, at: u64, length: u64) {
        p.button(ButtonEvent { button, pressed: true }, at);
        p.button(ButtonEvent { button, pressed: false }, at + length);
    }

    fn time(h: u8, m: u8) -> Frame {
        clock_face(ClockFace { time: Some((h, m)), mode: HourMode::H24, colon: true })
    }

    #[test]
    fn dashes_until_the_time_is_known() {
        let mut p = Panel::new(Settings { last_seen: Some(1_798_588_800), ..Settings::default() }, 0);
        let dashes = clock_face(ClockFace { time: None, mode: HourMode::H24, colon: true });
        assert_eq!(p.tick(0).frame, dashes, "a saved time is never shown");
        assert!(!p.offer_time(Source::Ntp, 1_798_588_799_000, 0), "time cannot be before the saved one");
        assert!(p.offer_time(Source::Ntp, 1_798_588_800_000, 0));
        assert_eq!(p.tick(0).frame, time(0, 0));
    }

    #[test]
    fn alarm_rings_snoozes_and_rings_again() {
        let mut p = ready();
        assert_eq!(p.tick(59_999).sound, None);
        let v = p.tick(60_000);
        assert_eq!(v.sound, Some(Sound::Alarm));
        assert!(v.level >= RINGING_LEVEL);
        assert!(!p.tick(60_600).frame.is_dark(), "flashing never goes dark");
        press(&mut p, Button::Action, 61_000, 100);
        assert_eq!(p.tick(61_200).sound, None);
        assert_eq!(p.tick(61_100 + SNOOZE_MS - 1).sound, None);
        assert_eq!(p.tick(61_100 + SNOOZE_MS).sound, Some(Sound::Alarm));
    }

    #[test]
    fn holding_stops_the_alarm_for_today_only() {
        let mut p = ready();
        p.tick(60_000);
        p.button(ButtonEvent { button: Button::Action, pressed: true }, 61_000);
        assert!(p.tick(62_400).sound.is_some());
        assert_eq!(p.tick(62_500).sound, None, "stops at the threshold, without waiting for release");
        p.button(ButtonEvent { button: Button::Action, pressed: false }, 70_000);
        assert_eq!(p.tick(62_500 + SNOOZE_MS * 2).sound, None);
        assert_eq!(p.tick(60_000 + 86_400_000).sound, Some(Sound::Alarm), "rings the next day");
    }

    #[test]
    fn a_press_from_before_the_ring_does_not_snooze() {
        let mut p = ready();
        p.button(ButtonEvent { button: Button::Action, pressed: true }, 59_500);
        p.tick(60_000);
        p.button(ButtonEvent { button: Button::Action, pressed: false }, 60_100);
        assert!(p.tick(60_200).sound.is_some());
    }

    #[test]
    fn an_unanswered_alarm_stops_and_is_reported() {
        let mut p = ready();
        p.tick(60_000);
        let v = p.tick(60_000 + RING_LIMIT_MS);
        assert_eq!(v.sound, None);
        assert_ne!(v.frame, time(7, 15), "a message is showing");
    }

    #[test]
    fn missed_while_unpowered() {
        let saved = {
            let mut p = ready();
            p.tick(1000);
            p.settings(1000)
        };
        let restart = |at: &str| {
            let mut p = Panel::new(Settings::from_text(&saved.to_text()).unwrap().0, 0);
            p.offer_time(Source::Ntp, utc(at), 0);
            p.tick(0);
            p
        };
        assert!(restart("2026-01-05 07:05").is_ringing());
        let late = restart("2026-01-05 09:00");
        assert!(!late.is_ringing() && late.messages.len() == 1);
    }

    #[test]
    fn countdown_works_without_the_time() {
        let mut p = Panel::new(Settings::default(), 0);
        p.start_countdown(120, 0).unwrap();
        let v = p.tick(1000);
        let mut want = countdown_face(119);
        want.set_dot(Dot::Timer, 255);
        assert_eq!(v.frame, want);
        assert_ne!(p.tick(10_000).frame, countdown_face(110), "the time comes back after a few seconds");
        press(&mut p, Button::Action, 20_000, 50);
        want = countdown_face(100);
        want.set_dot(Dot::Timer, 255);
        assert_eq!(p.tick(20_050).frame, want, "the action button shows it again");
        assert_eq!(p.tick(120_000).sound, Some(Sound::Countdown));
        press(&mut p, Button::Action, 121_000, 50);
        assert_eq!(p.tick(121_100 + SNOOZE_MS).sound, None, "countdowns do not snooze");
    }

    #[test]
    fn messages_wait_for_ringing_and_start_again() {
        let mut p = ready();
        p.show_message("Hello out there").unwrap();
        let first = p.tick(58_000).frame;
        p.tick(60_000);
        press(&mut p, Button::Action, 61_000, 10);
        let again = p.tick(61_020).frame;
        assert_eq!(
            (0..21).map(|x| again.get(x, 2)).collect::<Vec<_>>(),
            (0..21).map(|x| first.get(x, 2)).collect::<Vec<_>>()
        );
        (0..MAX_MESSAGES - 1).for_each(|_| p.show_message("x").unwrap());
        assert_eq!(p.show_message("x"), Err(Refused::Full));
    }

    #[test]
    fn volume_is_limited_and_shown() {
        let mut p = ready();
        (0..30).for_each(|i| press(&mut p, Button::VolumeUp, i, 0));
        assert_eq!(p.volume(), 100);
        (0..50).for_each(|i| press(&mut p, Button::VolumeDown, i, 0));
        assert_eq!(p.volume(), 0);
        let mut want = volume_face(0);
        want.set_dot(Dot::Alarm, 255);
        assert_eq!(p.tick(100).frame, want);
    }

    #[test]
    fn mute_is_always_visible_and_unknown_is_not_live() {
        let mut p = ready();
        p.tick(60_000);
        p.mic(MicState::Muted);
        assert_eq!(p.tick(60_100).ring, Rgb(120, 0, 0), "even while ringing");
        p.mic(MicState::Unknown);
        assert_eq!(p.tick(60_200).ring, Rgb(100, 50, 0));
        assert_ne!(p.tick(60_200).ring, Rgb(0, 0, 0));
    }

    #[test]
    fn deleting_a_ringing_alarm_silences_it() {
        let mut p = ready();
        p.tick(60_000);
        p.remove_alarm(1).unwrap();
        assert_eq!(p.tick(60_100).sound, None);
    }

    #[test]
    fn both_volume_buttons_open_setup() {
        let mut p = Panel::new(Settings { volume: 100, ..Settings::default() }, 0);
        let press = |button, pressed| ButtonEvent { button, pressed };
        p.button(press(Button::VolumeUp, true), 0);
        p.button(press(Button::VolumeDown, true), 200);
        p.tick(5_100);
        assert!(!p.take_setup_request());
        p.tick(5_200);
        assert!(p.take_setup_request() && !p.take_setup_request());
        assert_eq!(p.volume(), 100, "the volume is as before");
        p.button(press(Button::VolumeUp, false), 6_000);
        p.button(press(Button::VolumeDown, false), 6_000);
        p.button(press(Button::VolumeUp, true), 7_000);
        p.tick(20_000);
        assert!(!p.take_setup_request(), "one button is not enough");
    }

    #[test]
    fn a_press_talks_only_when_nothing_else_needs_it() {
        let mut p = Panel::new(Settings::default(), 0);
        let tap = |p: &mut Panel, at| {
            p.button(ButtonEvent { button: Button::Action, pressed: true }, at);
            p.button(ButtonEvent { button: Button::Action, pressed: false }, at + 50);
            p.take_talk_request()
        };
        assert!(tap(&mut p, 0));
        p.start_countdown(60, 1_000).unwrap();
        assert!(!tap(&mut p, 10_000), "shows the countdown");
        assert!(tap(&mut p, 11_000));
        p.tick(61_000);
        assert!(p.is_ringing());
        assert!(!tap(&mut p, 62_000), "silences it");
    }

    #[test]
    fn listening_shows_but_never_hides_the_mute() {
        let mut p = Panel::new(Settings::default(), 0);
        p.listening(true);
        p.mic(MicState::Live);
        assert_eq!(p.tick(0).ring, Rgb(0, 60, 120));
        p.mic(MicState::Muted);
        assert_eq!(p.tick(0).ring, Rgb(120, 0, 0));
    }

    #[test]
    fn random_use_never_panics() {
        let mut p = ready();
        let (mut seed, mut now) = (99u64, 0u64);
        for _ in 0..100_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let r = seed >> 33;
            now += r % 5000;
            match r % 11 {
                0..=2 => {
                    let button = [Button::Action, Button::VolumeUp, Button::VolumeDown][(r % 3) as usize];
                    p.button(ButtonEvent { button, pressed: r % 2 == 0 }, now);
                }
                3 => _ = p.start_countdown((r % 400_000) as u32, now),
                4 => _ = p.add_alarm((r % 30) as u8, (r % 70) as u8, Days::DAILY),
                5 => _ = p.remove_alarm((r % 40) as u32),
                6 => _ = p.show_message("random"),
                7 => _ = p.offer_time(Source::User, utc("2026-01-01 00:00") + r as i64 * 100, now),
                8 => p.light(Some(r as f32), now),
                9 => _ = p.set_zone(["UTC0", "EST5EDT,M3.2.0,M11.1.0", "bad"][(r % 3) as usize]),
                _ => p.set_brightness(Some(r as u8)),
            }
            let v = p.tick(now);
            assert!(!v.frame.is_dark() || !p.messages.is_empty(), "the clock always shows something");
            assert!(v.level > 0);
        }
    }
}
