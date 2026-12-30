//! The simulated device: real clock code, mock hardware, and a world that keeps the true time.

use std::path::PathBuf;

use e5_core::panel::View;
use e5_core::{Panel, Runtime, Settings};
use e5_hal::mock::{MockBoard, MockControls, MockPanel};
use e5_hal::{Button, ButtonEvent, detect};
use e5_time::{PosixTz, Source};

use crate::home::{Home, Options};

/// Longest step while time is moved on by hand.
const STEP_MS: u64 = 100;
/// The build date as a lower limit for any time: 2026-01-01.
const FLOOR: i64 = 1_767_225_600;

/// The simulated world.
pub struct Sim {
    /// Clock code joined to the mock board.
    pub rt: Runtime,
    /// Mock display.
    pub display: MockPanel,
    /// Mock ring, sensor, buttons and mute latch.
    pub controls: MockControls,
    /// Mock board.
    pub board: MockBoard,
    /// Wi-Fi, setup page, Home Assistant and voice.
    pub home: Home,
    /// Milliseconds since the simulated device started.
    pub uptime_ms: u64,
    /// The true time when it started.
    started_ms: i64,
    /// Settings as saved in the simulated flash.
    saved: String,
    saved_at_ms: u64,
    state_file: Option<PathBuf>,
    /// What the clock last wanted to show.
    pub view: View,
    /// Last thing that happened, for the window.
    pub note: String,
}

impl Sim {
    /// Starts a device at a true time.
    pub fn new(
        true_ms: i64,
        zone: Option<String>,
        state_file: Option<PathBuf>,
        cold: bool,
        home: Options,
    ) -> Result<Self, String> {
        let mut note = String::from("Simulated hardware");
        let mut settings = Settings::default();
        if let Some(path) = state_file.as_ref().filter(|p| p.exists()) {
            let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let (read, damaged) =
                Settings::from_text(&text).ok_or(format!("{} is not a settings file", path.display()))?;
            settings = read;
            if damaged > 0 {
                note = format!("{damaged} damaged settings skipped");
            }
        }
        if let Some(zone) = zone {
            PosixTz::parse(&zone).map_err(|e| format!("{zone}: {e}"))?;
            settings.zone = zone;
        }
        let board = MockBoard::common();
        let saved = settings.to_text();
        let mut rt = Runtime::new(Panel::new(settings, FLOOR), detect(&board));
        let view = rt.panel.tick(0);
        let mut sim = Self {
            rt,
            display: MockPanel::default(),
            controls: MockControls::default(),
            board,
            home: Home::new(home)?,
            uptime_ms: 0,
            started_ms: true_ms,
            saved,
            saved_at_ms: 0,
            state_file,
            view,
            note,
        };
        if !cold {
            sim.sync();
        }
        sim.step(0);
        Ok(sim)
    }

    /// The true time, whether or not the device knows it.
    pub fn true_ms(&self) -> i64 {
        self.started_ms.saturating_add_unsigned(self.uptime_ms)
    }

    /// Changes the true time without telling the device.
    pub fn set_true_ms(&mut self, ms: i64) {
        self.started_ms = ms.saturating_sub_unsigned(self.uptime_ms);
    }

    /// A time server answers.
    pub fn sync(&mut self) -> bool {
        self.rt.panel.offer_time(Source::Ntp, self.true_ms(), self.uptime_ms)
    }

    /// Moves time on by one step and refreshes the outputs.
    pub fn step(&mut self, ms: u64) {
        self.uptime_ms += ms;
        let (view, result) = self.rt.step(&mut self.display, &mut self.controls, self.uptime_ms);
        self.view = view;
        let true_ms = self.true_ms();
        self.home.step(&mut self.rt.panel, &mut self.controls, true_ms, self.uptime_ms, ms);
        if let Some(note) = self.home.note.take() {
            self.note = note;
        }
        if let Err(e) = result {
            self.note = format!("Display: {e}");
        }
        if self.uptime_ms - self.saved_at_ms >= 60_000 {
            self.save();
        }
    }

    /// Moves time on in small steps, so nothing is skipped.
    pub fn advance(&mut self, mut ms: u64) {
        while ms > 0 {
            let step = ms.min(STEP_MS);
            self.step(step);
            ms -= step;
        }
    }

    /// Saves settings, as the device would once a minute and after each change.
    pub fn save(&mut self) {
        self.saved_at_ms = self.uptime_ms;
        self.saved = self.rt.panel.settings(self.uptime_ms).to_text();
        if let Some(path) = &self.state_file {
            let temporary = path.with_extension("new");
            let written = std::fs::write(&temporary, &self.saved).and_then(|()| std::fs::rename(&temporary, path));
            if let Err(e) = written {
                self.note = format!("Not saved: {e}");
            }
        }
    }

    /// Pulls the plug for `off_ms`. Only saved settings survive, and the time becomes unknown.
    pub fn power_cut(&mut self, off_ms: u64) {
        self.started_ms = self.true_ms().saturating_add_unsigned(off_ms);
        self.uptime_ms = 0;
        self.saved_at_ms = 0;
        self.controls.events.clear();
        self.restart();
    }

    /// Fits another board and restarts.
    pub fn fit_board(&mut self, board: MockBoard) {
        self.save();
        self.board = board;
        self.power_cut(0);
    }

    fn restart(&mut self) {
        let settings = Settings::from_text(&self.saved).map(|s| s.0).unwrap_or_default();
        self.home.restart();
        self.display = MockPanel::default();
        self.controls.ring = e5_hal::Rgb::default();
        self.rt = Runtime::new(Panel::new(settings, FLOOR), detect(&self.board));
        self.step(0);
    }

    /// Presses or releases a button.
    pub fn button(&mut self, button: Button, pressed: bool) {
        self.controls.events.push_back(ButtonEvent { button, pressed });
    }
}
