//! Keeps the clock on its network, and runs setup.
//!
//! A new network replaces the saved one only after it has worked. Trouble with the network never deletes
//! the saved password and never touches the clock or its alarms.

use crate::wifi::{JoinError, Joining, Network, Passphrase, Radio, Seen, Ssid, setup_code};

/// Longest time for one attempt.
const ATTEMPT_MS: u64 = 30_000;
/// First and longest pause between attempts.
const PAUSE_MS: u64 = 1_000;
const LONG_PAUSE_MS: u64 = 60_000;
/// Pause after a refused password: some routers lock out a device that keeps trying.
const REFUSED_PAUSE_MS: u64 = 300_000;
/// How long setup stays open.
pub const SETUP_MS: u64 = 10 * 60_000;
/// Name of the clock's own network.
pub const SETUP_SSID: &str = "Echo5Clock-Setup";

/// Where the connection stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// No network is saved.
    NotSetUp,
    /// Joining.
    Joining,
    /// Connected.
    Online,
    /// Waiting before the next attempt, and why the last one failed.
    Waiting(JoinError),
    /// Setup is open.
    Setup,
}

/// Something others need to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Connected.
    Online,
    /// No longer connected.
    Offline,
    /// A new network works: save it.
    Save,
    /// Setup opened; show its code.
    SetupOpened,
    /// Setup closed.
    SetupClosed,
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Idle,
    Trying(u64),
    Online,
    Pause { until: u64, why: JoinError },
}

#[derive(Debug)]
struct Setup {
    code: Passphrase,
    until: u64,
}

/// The connection.
#[derive(Debug)]
pub struct Manager {
    saved: Option<Network>,
    trial: Option<Network>,
    step: Step,
    failures: u32,
    setup: Option<Setup>,
    problem: Option<JoinError>,
}

impl Manager {
    /// Starts with the saved network, if there is one.
    pub fn new(saved: Option<Network>) -> Self {
        Self { saved, trial: None, step: Step::Idle, failures: 0, setup: None, problem: None }
    }

    /// The network that is known to work.
    pub fn saved(&self) -> Option<&Network> {
        self.saved.as_ref()
    }

    /// Where the connection stands.
    pub fn state(&self) -> State {
        match self.step {
            Step::Trying(_) => State::Joining,
            Step::Online => State::Online,
            _ if self.setup.is_some() => State::Setup,
            Step::Pause { why, .. } => State::Waiting(why),
            Step::Idle if self.saved.is_some() => State::Joining,
            Step::Idle => State::NotSetUp,
        }
    }

    /// The code of the setup network while it is open.
    pub fn code(&self) -> Option<&Passphrase> {
        self.setup.as_ref().map(|s| &s.code)
    }

    /// Why the network chosen in this setup did not work.
    pub fn problem(&self) -> Option<JoinError> {
        self.problem
    }

    /// Opens setup. Only for something a person did at the device, or a clock with no saved network.
    pub fn open_setup(&mut self, radio: &mut dyn Radio, now_ms: u64) -> Result<Vec<Event>, String> {
        let code = setup_code()?;
        let mut events = self.go_offline(radio);
        self.trial = None;
        self.problem = None;
        self.step = Step::Idle;
        radio.open_setup(&setup_ssid(), &code);
        self.setup = Some(Setup { code, until: now_ms + SETUP_MS });
        events.push(Event::SetupOpened);
        Ok(events)
    }

    /// Closes setup and goes back to the saved network.
    pub fn close_setup(&mut self, radio: &mut dyn Radio) -> Vec<Event> {
        if self.setup.take().is_none() {
            return Vec::new();
        }
        radio.close_setup();
        self.trial = None;
        self.failures = 0;
        if !matches!(self.step, Step::Online) {
            radio.leave();
            self.step = Step::Idle;
        }
        vec![Event::SetupClosed]
    }

    /// Tries a network chosen in setup. Ignored if setup is closed or an attempt is running.
    pub fn choose(&mut self, radio: &mut dyn Radio, network: Network, now_ms: u64) -> bool {
        if self.setup.is_none() || self.trial.is_some() {
            return false;
        }
        self.problem = None;
        radio.join(&network);
        self.trial = Some(network);
        self.step = Step::Trying(now_ms);
        true
    }

    /// Networks in range.
    pub fn scan(&self, radio: &mut dyn Radio) -> Vec<Seen> {
        radio.scan()
    }

    fn go_offline(&mut self, radio: &mut dyn Radio) -> Vec<Event> {
        let was_online = matches!(self.step, Step::Online);
        radio.leave();
        if was_online { vec![Event::Offline] } else { Vec::new() }
    }

    /// Moves things on. Call it a few times a second.
    pub fn tick(&mut self, radio: &mut dyn Radio, now_ms: u64) -> Vec<Event> {
        if self.setup.as_ref().is_some_and(|s| now_ms >= s.until) && self.trial.is_none() {
            return self.close_setup(radio);
        }
        match self.step {
            Step::Idle if self.setup.is_some() => {}
            Step::Pause { until, .. } if now_ms < until => {}
            Step::Idle | Step::Pause { .. } => {
                if let Some(network) = &self.saved {
                    radio.join(network);
                    self.step = Step::Trying(now_ms);
                }
            }
            Step::Trying(since) => {
                return match radio.status() {
                    Joining::Joined => self.joined(radio),
                    Joining::Failed(why) => self.failed(radio, why, now_ms),
                    _ if now_ms.saturating_sub(since) >= ATTEMPT_MS => self.failed(radio, JoinError::NotFound, now_ms),
                    _ => Vec::new(),
                };
            }
            Step::Online => {
                if radio.status() != Joining::Joined {
                    let events = self.go_offline(radio);
                    self.failures = 0;
                    self.step = Step::Pause { until: now_ms + PAUSE_MS, why: JoinError::NotFound };
                    return events;
                }
            }
        }
        Vec::new()
    }

    fn joined(&mut self, radio: &mut dyn Radio) -> Vec<Event> {
        self.step = Step::Online;
        self.failures = 0;
        let mut events = vec![Event::Online];
        if let Some(network) = self.trial.take() {
            self.saved = Some(network);
            events.push(Event::Save);
            events.extend(self.close_setup(radio));
        }
        events
    }

    fn failed(&mut self, radio: &mut dyn Radio, why: JoinError, now_ms: u64) -> Vec<Event> {
        radio.leave();
        if self.trial.take().is_some() {
            // Back to setup, with some time to correct a typing mistake.
            self.problem = Some(why);
            self.step = Step::Idle;
            if let Some(setup) = &mut self.setup {
                setup.until = setup.until.max(now_ms + SETUP_MS / 2);
            }
            return Vec::new();
        }
        let pause = if why == JoinError::WrongPassword {
            REFUSED_PAUSE_MS
        } else {
            (PAUSE_MS << self.failures.min(10)).min(LONG_PAUSE_MS)
        };
        self.failures += 1;
        self.step = Step::Pause { until: now_ms + pause, why };
        Vec::new()
    }
}

fn setup_ssid() -> Ssid {
    Ssid::new(SETUP_SSID).expect("a fixed, valid name")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{AccessPoint, SimRadio};

    fn network(ssid: &str, password: &str) -> Network {
        Network { ssid: Ssid::new(ssid).unwrap(), password: Passphrase::new(password).unwrap() }
    }

    fn home() -> SimRadio {
        SimRadio::new(vec![AccessPoint::new("Home", "correct horse"), AccessPoint::new("Neighbour", "not for you")])
    }

    /// Runs for `ms` and returns the events with their times.
    fn run(m: &mut Manager, r: &mut SimRadio, now: &mut u64, ms: u64) -> Vec<(u64, Event)> {
        let end = *now + ms;
        let mut all = Vec::new();
        while *now < end {
            *now += 100;
            r.advance(100);
            all.extend(m.tick(r, *now).into_iter().map(|e| (*now, e)));
        }
        all
    }

    fn kinds(events: &[(u64, Event)]) -> Vec<Event> {
        events.iter().map(|e| e.1).collect()
    }

    #[test]
    fn comes_back_after_every_outage() {
        let (mut m, mut r, mut now) = (Manager::new(Some(network("Home", "correct horse"))), home(), 0);
        assert_eq!(kinds(&run(&mut m, &mut r, &mut now, 5_000)), [Event::Online]);
        for outage in [500, 5_000, 600_000, 40 * 3_600_000] {
            r.points[0].on = false;
            assert_eq!(kinds(&run(&mut m, &mut r, &mut now, outage)), [Event::Offline]);
            r.points[0].on = true;
            let back = run(&mut m, &mut r, &mut now, 70_000);
            assert_eq!(kinds(&back), [Event::Online], "after {outage} ms");
        }
        assert!(r.joins < 40 * 60 + 60, "about one attempt a minute, not {}", r.joins);
    }

    #[test]
    fn a_refused_password_is_kept_and_tried_rarely() {
        let (mut m, mut r, mut now) = (Manager::new(Some(network("Home", "correct horse"))), home(), 0);
        r.points[0].password = "changed today".into();
        run(&mut m, &mut r, &mut now, 3_600_000);
        assert_eq!(m.state(), State::Waiting(JoinError::WrongPassword));
        assert!((10..=13).contains(&r.joins), "{} attempts in an hour", r.joins);
        r.points[0].password = "correct horse".into();
        assert_eq!(kinds(&run(&mut m, &mut r, &mut now, 310_000)), [Event::Online]);
    }

    #[test]
    fn a_wrong_choice_in_setup_keeps_the_old_network() {
        let (mut m, mut r, mut now) = (Manager::new(Some(network("Home", "correct horse"))), home(), 0);
        run(&mut m, &mut r, &mut now, 5_000);
        assert!(!m.choose(&mut r, network("Neighbour", "guess guess"), now), "setup is closed");
        assert_eq!(m.open_setup(&mut r, now).unwrap(), [Event::Offline, Event::SetupOpened]);
        assert_eq!(r.setup.as_ref().unwrap().1, *m.code().unwrap());
        assert!(m.choose(&mut r, network("Neighbour", "guess guess"), now));
        assert!(!m.choose(&mut r, network("Home", "correct horse"), now), "one at a time");
        assert!(run(&mut m, &mut r, &mut now, 10_000).is_empty());
        assert_eq!((m.state(), m.problem()), (State::Setup, Some(JoinError::WrongPassword)));
        assert_eq!(m.saved().unwrap().ssid.as_str(), "Home");
        let events = run(&mut m, &mut r, &mut now, SETUP_MS + 5_000);
        assert_eq!(kinds(&events), [Event::SetupClosed, Event::Online], "it returns by itself");
        assert!(r.setup.is_none());
    }

    #[test]
    fn first_setup() {
        let (mut m, mut r, mut now) = (Manager::new(None), home(), 0);
        assert!(run(&mut m, &mut r, &mut now, 100_000).is_empty());
        assert_eq!((m.state(), r.joins), (State::NotSetUp, 0));
        m.open_setup(&mut r, now).unwrap();
        m.choose(&mut r, network("Home", "correct horse"), now);
        let events = run(&mut m, &mut r, &mut now, 5_000);
        assert_eq!(kinds(&events), [Event::Online, Event::Save, Event::SetupClosed]);
        assert_eq!(m.saved(), Some(&network("Home", "correct horse")));
        assert!(m.code().is_none() && r.setup.is_none());
    }

    #[test]
    fn an_open_copy_of_the_network_is_not_joined() {
        let (mut m, mut r, mut now) = (Manager::new(Some(network("Home", "correct horse"))), home(), 0);
        r.points[0].on = false;
        let mut twin = AccessPoint::new("Home", "");
        twin.security = crate::Security::Unsupported;
        r.points.push(twin);
        assert!(run(&mut m, &mut r, &mut now, 600_000).is_empty());
        assert_eq!(m.state(), State::Waiting(JoinError::NotFound));
    }

    #[test]
    fn random_events_never_lose_the_saved_network() {
        let (mut m, mut r, mut now) = (Manager::new(Some(network("Home", "correct horse"))), home(), 0);
        let mut seed = 11u64;
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            match (seed >> 40) % 9 {
                0 => r.points[0].on ^= true,
                1 => r.points[0].address ^= true,
                2 => drop(m.open_setup(&mut r, now)),
                3 => drop(m.close_setup(&mut r)),
                4 => drop(m.choose(&mut r, network("Neighbour", "wrong wrong"), now)),
                _ => {}
            }
            run(&mut m, &mut r, &mut now, (seed >> 50) % 4000);
            assert_eq!(m.saved().unwrap().ssid.as_str(), "Home");
            assert_eq!(m.code().is_some(), r.setup.is_some(), "the setup network is open exactly while it has a code");
        }
        (r.points[0].on, r.points[0].address) = (true, true);
        m.close_setup(&mut r);
        run(&mut m, &mut r, &mut now, 70_000);
        assert_eq!(m.state(), State::Online);
    }
}
