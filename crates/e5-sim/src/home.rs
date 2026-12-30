//! The network side of the simulated device: Wi-Fi, setup page, Home Assistant link and voice.
//!
//! The radio and routers are simulated. The setup page and the link are real network services, but only on
//! this computer: other addresses are refused.

use std::net::SocketAddr;
use std::path::PathBuf;

use e5_audio::wav::to_i16;
use e5_audio::{Chain, Method};
use e5_core::Panel;
use e5_core::supervise::Service;
use e5_hal::MicState;
use e5_hal::mock::MockControls;
use e5_link::mic::{Ear, LocalAudio, WakeGate};
use e5_link::{Identity, LinkKey, Server, Snapshot, Talk, Update, VoiceLink, Wake, mic};
use e5_net::manager::SETUP_SSID;
use e5_net::sim::{AccessPoint, SimRadio};
use e5_net::{
    Announcer, Choice, Event, Manager, Network, Page, Portal, Radio, Secrets, Security, Service as Announced, State,
    WakeWord,
};
use e5_wake::Detector;

/// How often a time server is asked while online.
const TIME_EVERY_MS: u64 = 3_600_000;
/// How long the page stays after setup, to show that it worked.
const PAGE_LINGERS_MS: u64 = 60_000;

/// What the simulator is asked to provide on this computer.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Where Home Assistant can connect.
    pub link: Option<SocketAddr>,
    /// Where the setup page opens.
    pub page: Option<SocketAddr>,
    /// Sound for the simulated microphone. Without it there is a test tone.
    pub microphone: Vec<f32>,
    /// Whether Home Assistant can find the clock by itself.
    pub announce: bool,
    /// Wake-word model: its manifest.
    pub wake_model: Option<PathBuf>,
    /// File for passwords and keys.
    pub secrets: Option<PathBuf>,
    /// Whether the simulated router is on and known to the clock.
    pub online: bool,
}

/// The wake-word detector behind the microphone gate.
struct Listener(Detector);

impl Ear for Listener {
    fn hear(&mut self, audio: &LocalAudio) -> bool {
        self.0.hear(audio.samples())
    }
    fn forget(&mut self) {
        self.0.reset();
    }
    fn phrase(&self) -> &str {
        &self.0.manifest().wake_word
    }
    fn languages(&self) -> &[String] {
        &self.0.manifest().languages
    }
}

/// Nobody to talk to.
struct NoLink;

impl VoiceLink for NoLink {
    fn start(&mut self, _: Option<&str>) -> bool {
        false
    }
    fn audio(&mut self, _: e5_link::OpenAudio) -> bool {
        false
    }
    fn finish(&mut self) {}
    fn cancel(&mut self) {}
    fn alive(&self) -> bool {
        false
    }
}

/// The network side.
pub struct Home {
    options: Options,
    /// Simulated radio and routers.
    pub radio: SimRadio,
    /// Wi-Fi logic.
    pub wifi: Manager,
    key: LinkKey,
    portal: Option<Portal>,
    page_until: Option<u64>,
    /// Home Assistant link.
    pub link: Option<Server>,
    announcer: Option<Announcer>,
    detector: Option<Detector>,
    /// Restarts of the link.
    pub link_service: Service,
    /// Conversation.
    pub talk: Talk,
    chain: Chain,
    asked_to_talk: bool,
    sound_at: usize,
    said: std::collections::VecDeque<f32>,
    heard_ms: u64,
    time_asked_ms: Option<u64>,
    /// Last thing that happened.
    pub note: Option<String>,
}

fn router() -> AccessPoint {
    AccessPoint::new("Home", "correct horse")
}

impl Home {
    /// Builds the network side. Keys come from the secrets file, or are made new.
    pub fn new(options: Options) -> Result<Self, String> {
        for address in [options.link, options.page].into_iter().flatten() {
            if !address.ip().is_loopback() {
                return Err(format!("{address}: the simulator only listens on this computer (127.0.0.1)"));
            }
        }
        let (secrets, damaged) = match options.secrets.as_ref().filter(|p| p.exists()) {
            Some(path) => load(path)?,
            None => (Secrets::default(), false),
        };
        let stored = secrets.link_key.as_deref().and_then(LinkKey::parse);
        let damaged = damaged || (secrets.link_key.is_some() && stored.is_none());
        let key = stored.map_or_else(LinkKey::generate, Ok)?;
        let detector = options.wake_model.as_ref().map(|p| Detector::open(p)).transpose()?;
        let mut neighbour = AccessPoint::new("Neighbour", "somebody else's");
        neighbour.signal = -78;
        let mut cafe = AccessPoint::new("Free Cafe Wi-Fi", "");
        (cafe.signal, cafe.security) = (-70, Security::Unsupported);
        let mut home = router();
        home.on = options.online;
        let known = || {
            Some(Network {
                ssid: e5_net::Ssid::new(&router().ssid)?,
                password: e5_net::Passphrase::new(&router().password)?,
            })
        };
        let network = secrets.network.or_else(|| known().filter(|_| options.online));
        let mut this = Self {
            radio: SimRadio::new(vec![home, neighbour, cafe]),
            wifi: Manager::new(network),
            key,
            portal: None,
            page_until: None,
            link: None,
            announcer: None,
            link_service: Service::default(),
            talk: new_talk(detector.as_ref()),
            detector,
            chain: Chain::new(Method::Full),
            asked_to_talk: false,
            sound_at: 0,
            said: std::collections::VecDeque::new(),
            heard_ms: 0,
            time_asked_ms: None,
            note: damaged.then(|| "The stored passwords were damaged; set up Wi-Fi and Home Assistant again".into()),
            options,
        };
        this.save();
        Ok(this)
    }

    /// The key for Home Assistant.
    pub fn key(&self) -> String {
        self.key.reveal()
    }

    /// Where the setup page is, if it is open.
    pub fn page(&self) -> Option<SocketAddr> {
        self.portal.as_ref().map(Portal::address)
    }

    /// Whether the clock is on its network.
    pub fn is_online(&self) -> bool {
        self.wifi.state() == State::Online
    }

    fn save(&mut self) {
        let Some(path) = &self.options.secrets else { return };
        let secrets = Secrets { network: self.wifi.saved().cloned(), link_key: Some(self.key.reveal()) };
        let temporary = path.with_extension("new-secrets");
        if let Err(e) = write_private(&temporary, &secrets.to_text()).and_then(|()| std::fs::rename(&temporary, path)) {
            self.note = Some(format!("Secrets not saved: {e}"));
        }
    }

    /// After a power cut. Passwords, keys and the routers outside stay; everything else starts again.
    pub fn restart(&mut self) {
        self.announcer = None;
        self.link = None;
        self.portal = None;
        self.page_until = None;
        self.radio.leave();
        self.radio.close_setup();
        self.wifi = Manager::new(self.wifi.saved().cloned());
        self.link_service = Service::default();
        self.talk = new_talk(self.detector.as_ref());
        self.chain = Chain::new(Method::Full);
        self.asked_to_talk = false;
        self.heard_ms = 0;
        self.time_asked_ms = None;
    }

    /// Opens Wi-Fi setup, as holding both volume buttons does.
    pub fn open_setup(&mut self, panel: &mut Panel, now_ms: u64) -> Result<(), String> {
        let events = self.wifi.open_setup(&mut self.radio, now_ms)?;
        self.events(&events, panel, now_ms);
        Ok(())
    }

    /// Switches the wake word on or off, as someone at the clock or its setup page would.
    pub fn set_wake_word(&mut self, panel: &mut Panel, on: bool) -> Result<(), String> {
        if on && self.detector.is_none() {
            return Err("there is no wake-word model; start with --wake-word MODEL.json".into());
        }
        panel.set_wake_word(on);
        Ok(())
    }

    /// Plays a recording once into the simulated microphone. From then on it is quiet otherwise.
    pub fn say(&mut self, sound: Vec<f32>) {
        self.options.microphone = vec![0.0; 16_000];
        self.said = sound.into();
    }

    /// Moves everything on. `ms` is the time since the last call.
    pub fn step(&mut self, panel: &mut Panel, controls: &mut MockControls, true_ms: i64, now_ms: u64, ms: u64) {
        self.radio.advance(ms);
        if panel.take_setup_request()
            && let Err(e) = self.open_setup(panel, now_ms)
        {
            self.note = Some(e);
        }
        while let Some(choice) = self.portal.as_ref().and_then(Portal::chosen) {
            match choice {
                Choice::Network(network) => {
                    self.wifi.choose(&mut self.radio, network, now_ms);
                }
                Choice::WakeWord(on) => {
                    if let Err(e) = self.set_wake_word(panel, on) {
                        self.note = Some(e);
                    }
                }
                Choice::Close => {
                    let events = self.wifi.close_setup(&mut self.radio);
                    self.events(&events, panel, now_ms);
                }
            }
        }
        let events = self.wifi.tick(&mut self.radio, now_ms);
        self.events(&events, panel, now_ms);
        self.show_page(panel, now_ms);
        self.show_code(panel);
        if self.is_online() && self.time_asked_ms.is_none_or(|t| now_ms - t >= TIME_EVERY_MS) && self.radio.internet() {
            self.time_asked_ms = Some(now_ms);
            panel.offer_time(e5_time::Source::Ntp, true_ms, now_ms);
        }
        self.talk.set_wake_word(panel.wake_word());
        self.asked_to_talk |= panel.take_talk_request();
        self.run_link(panel, controls, now_ms);
        self.run_voice(panel, controls, now_ms);
        panel.listening(self.talk.is_listening());
    }

    fn events(&mut self, events: &[Event], panel: &mut Panel, now_ms: u64) {
        for event in events {
            match event {
                Event::Online => {
                    self.note = Some("Wi-Fi connected".into());
                    self.time_asked_ms = None;
                }
                Event::Offline => {
                    self.note = Some("Wi-Fi lost".into());
                    self.announcer = None;
                    self.link = None;
                    self.link_service.stopped();
                }
                Event::Save => self.save(),
                Event::SetupOpened => {
                    panel.clear_messages();
                    self.note = Some("Wi-Fi setup is open".into());
                    self.page_until = None;
                    if let Some(address) = self.options.page {
                        self.portal = None;
                        match Portal::open(address, self.page_content(panel)) {
                            Ok(portal) => self.portal = Some(portal),
                            Err(e) => self.note = Some(e),
                        }
                    }
                }
                Event::SetupClosed => {
                    panel.clear_messages();
                    self.page_until = Some(now_ms + if self.is_online() { PAGE_LINGERS_MS } else { 0 });
                }
            }
        }
    }

    fn page_content(&mut self, panel: &Panel) -> Page {
        Page {
            networks: self.wifi.scan(&mut self.radio),
            busy: self.wifi.state() == State::Joining,
            done: self.wifi.state() == State::Online,
            problem: self.wifi.problem().map(|p| p.to_string()),
            key: self.key.reveal(),
            wake_word: self
                .detector
                .as_ref()
                .map(|d| WakeWord { phrase: d.manifest().wake_word.clone(), on: panel.wake_word() }),
        }
    }

    fn show_page(&mut self, panel: &Panel, now_ms: u64) {
        if self.page_until.is_some_and(|t| now_ms >= t) {
            (self.portal, self.page_until) = (None, None);
        }
        if self.portal.is_some() {
            let page = self.page_content(panel);
            if let Some(portal) = &self.portal {
                portal.show(page);
            }
        }
    }

    /// Scrolls the setup code across the display for as long as setup is open.
    fn show_code(&mut self, panel: &mut Panel) {
        if let Some(code) = self.wifi.code().filter(|_| !panel.has_message()) {
            let code = code.reveal();
            let text = format!("Wi-Fi {SETUP_SSID}  Code {} {} {}", &code[..4], &code[4..8], &code[8..]);
            // The queue is empty, so there is room.
            let _ = panel.show_message(&text);
        }
    }

    fn run_link(&mut self, panel: &mut Panel, controls: &MockControls, now_ms: u64) {
        let Some(address) = self.options.link else { return };
        let state = Snapshot::of(panel, controls.mic, controls.lux, self.talk.wake_word().map(Wake::of), now_ms);
        if self.link.as_ref().is_some_and(|l| !l.is_running()) {
            self.note = Some("Link failed; it will restart".into());
            self.link = None;
            self.link_service.failed(now_ms);
        }
        if self.link.is_none() {
            self.announcer = None;
        }
        if self.link.is_none() && self.is_online() && self.link_service.is_due(now_ms) {
            let identity = Identity {
                name: NAME.into(),
                friendly_name: "Echo5Clock simulator".into(),
                mac: MAC.into(),
                version: env!("CARGO_PKG_VERSION").into(),
            };
            match Server::start(address, identity, self.key.clone(), state.clone()) {
                Ok(link) => {
                    self.link = Some(link);
                    self.link_service.started(now_ms);
                }
                Err(e) => {
                    self.note = Some(format!("Link {address}: {e}"));
                    self.link_service.failed(now_ms);
                }
            }
        }
        if self.options.announce
            && self.announcer.is_none()
            && let Some(std::net::SocketAddr::V4(at)) = self.link.as_ref().map(Server::address)
        {
            match Announcer::start(announcement(at)) {
                Ok(announcer) => self.announcer = Some(announcer),
                Err(e) => {
                    self.note = Some(format!("Not announced: {e}"));
                    self.options.announce = false;
                }
            }
        }
        let Some(link) = &mut self.link else { return };
        for update in link.poll() {
            match update {
                Update::Request { from, call, command } => {
                    let result = command.apply(panel, now_ms);
                    if let Err(e) = &result {
                        self.note = Some(format!("Refused: {e}"));
                    }
                    if let Some(call) = call {
                        link.answer(from, call, result);
                    }
                }
                Update::Voice(event) => {
                    if let Some(text) = self.talk.event(link, event) {
                        let _ = panel.show_message(&text);
                    }
                }
                Update::Closed(why) => self.note = Some(format!("Home Assistant left: {why:?}")),
            }
        }
        let wake = self.talk.wake_word().map(Wake::of);
        link.publish(Snapshot::of(panel, controls.mic, controls.lux, wake, now_ms));
    }

    fn run_voice(&mut self, panel: &mut Panel, controls: &mut MockControls, now_ms: u64) {
        let mut nobody = NoLink;
        let link: &mut dyn VoiceLink = match &mut self.link {
            Some(link) => link,
            None => &mut nobody,
        };
        let mut say = |text: Option<String>| {
            if let Some(text) = text {
                let _ = panel.show_message(&text);
            }
        };
        if self.asked_to_talk {
            self.asked_to_talk = false;
            say(self.talk.press(controls, link, now_ms));
        }
        say(self.talk.tick(controls, link, now_ms));
        if !self.talk.wants_audio() {
            self.heard_ms = now_ms;
        }
        while self.talk.wants_audio() && self.heard_ms + 16 <= now_ms {
            self.heard_ms += 16;
            // The mute is hardware: once it is on, the converter delivers silence whatever the software does.
            let live = controls.mic == MicState::Live;
            let block = std::array::from_fn(|_| {
                let other = || next_sample(&self.options.microphone, &mut self.sound_at);
                let sample = self.said.pop_front().unwrap_or_else(other);
                if live { sample } else { 0.0 }
            });
            let clean = self.chain.process(&[0.0; mic::BLOCK], &block);
            say(self.talk.microphone(controls, link, &clean.map(to_i16), now_ms));
        }
    }
}

const NAME: &str = "echo5clock-sim";
/// An address from the range set aside for local use; no real device has it.
const MAC: &str = "02:E5:C1:0C:00:01";

fn new_talk(detector: Option<&Detector>) -> Talk {
    Talk::with_wake_word(detector.map(|d| WakeGate::new(Box::new(Listener(d.clone())))))
}

/// What Home Assistant needs to know to offer the clock. The key is never part of it.
fn announcement(at: std::net::SocketAddrV4) -> Announced {
    let fact = |key: &str, value: &str| (key.to_owned(), value.to_owned());
    Announced {
        kind: "_esphomelib._tcp".into(),
        name: NAME.into(),
        address: *at.ip(),
        prefix: 8,
        port: at.port(),
        facts: vec![
            fact("friendly_name", "Echo5Clock simulator"),
            fact("mac", &MAC.replace(':', "").to_lowercase()),
            fact("version", env!("CARGO_PKG_VERSION")),
            fact("network", "wifi"),
            fact("api_encryption", "Noise_NNpsk0_25519_ChaChaPoly_SHA256"),
        ],
    }
}

/// The next sample of the recording, repeated, or of a quiet 440 Hz tone.
fn next_sample(recording: &[f32], at: &mut usize) -> f32 {
    let i = *at;
    *at = (i + 1) % recording.len().max(16_000);
    if recording.is_empty() {
        (i as f32 * 440.0 / 16_000.0 * std::f32::consts::TAU).sin() * 0.1
    } else {
        recording.get(i).copied().unwrap_or(0.0)
    }
}

/// Reads the secrets and tells whether any were damaged. The clock has to start either way, so a damaged file
/// is put aside and what can be read is used.
fn load(path: &std::path::Path) -> Result<(Secrets, bool), String> {
    let text = |e: std::io::Error| format!("{}: {e}", path.display());
    let data = std::fs::read(path).map_err(text)?;
    let content = String::from_utf8_lossy(&data);
    let secrets = Secrets::from_text(&content);
    let damaged = secrets.as_ref().is_none_or(|s| s.to_text() != content);
    if damaged {
        std::fs::rename(path, path.with_extension("damaged-secrets")).map_err(text)?;
    }
    Ok((secrets.unwrap_or_default(), damaged))
}

/// Writes a file only its owner can read, where the system supports that.
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}
