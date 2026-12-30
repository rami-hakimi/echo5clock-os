//! Joins the panel to hardware interfaces. The simulator and, later, the device run this same code.

use e5_hal::{Buttons, DisplayPanel, HalError, LightSensor, PanelWriter, PrivacyLatch, Profile, Ring};

use crate::panel::{Panel, View};

/// How often the light sensor is read.
const LIGHT_EVERY_MS: u64 = 250;

/// The panel with a detected board.
#[derive(Debug)]
pub struct Runtime {
    /// The clock.
    pub panel: Panel,
    profile: Profile,
    writer: PanelWriter,
    light_at_ms: Option<u64>,
}

impl Runtime {
    /// Joins a panel to what detection found.
    pub fn new(panel: Panel, profile: Profile) -> Self {
        Self { panel, profile, writer: PanelWriter::default(), light_at_ms: None }
    }

    /// The board in use.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Reads the inputs, moves time on and writes the outputs.
    ///
    /// The view is returned even if a write failed, so a broken display does not stop alarms.
    pub fn step<C>(
        &mut self,
        display: &mut dyn DisplayPanel,
        controls: &mut C,
        now_ms: u64,
    ) -> (View, Result<(), HalError>)
    where
        C: Buttons + LightSensor + PrivacyLatch + Ring,
    {
        while let Some(event) = controls.poll() {
            self.panel.button(event, now_ms);
        }
        self.panel.mic(controls.state());
        if self.light_at_ms.is_none_or(|t| now_ms.saturating_sub(t) >= LIGHT_EVERY_MS) {
            self.light_at_ms = Some(now_ms);
            self.panel.light(controls.lux().ok(), now_ms);
        }
        let mut view = self.panel.tick(now_ms);
        let mut result = Ok(());
        let ceiling = self.profile.display_ceiling();
        view.level = view.level.min(ceiling);
        if ceiling > 0 {
            result = self.writer.show(display, &view.frame.to_chips(view.level)).map(|_| ());
        }
        if self.profile.ring.usable().is_some() {
            result = result.and(controls.fill(view.ring));
        }
        (view, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;
    use e5_hal::mock::{MockBoard, MockControls, MockPanel};
    use e5_hal::{MicState, Rgb, detect};

    fn runtime(board: &MockBoard) -> Runtime {
        Runtime::new(Panel::new(Settings::default(), 0), detect(board))
    }

    #[test]
    fn a_still_picture_is_written_once() {
        let (mut rt, mut display, mut controls) =
            (runtime(&MockBoard::common()), MockPanel::default(), MockControls::default());
        for t in 0..20 {
            rt.step(&mut display, &mut controls, t * 10).1.unwrap();
        }
        assert_eq!(display.writes, 3);
    }

    #[test]
    fn an_unknown_board_is_never_written() {
        let mut board = MockBoard::common();
        board.compatible = Ok(vec!["amzn,cannoli".into()]);
        let (mut rt, mut display) = (runtime(&board), MockPanel::default());
        let mut controls = MockControls { mic: MicState::Muted, ..MockControls::default() };
        for t in 0..20 {
            rt.step(&mut display, &mut controls, t * 500).1.unwrap();
        }
        assert_eq!((display.writes, controls.ring), (0, Rgb(0, 0, 0)));
    }

    #[test]
    fn an_unproven_display_stays_dim() {
        let mut board = MockBoard::tas_lp();
        [0x30, 0x32, 0x33].iter().for_each(|a| board.add(0, *a, "is31fl3246"));
        let (mut rt, mut display) = (runtime(&board), MockPanel::default());
        let mut controls = MockControls { lux: Some(100_000.0), ..MockControls::default() };
        rt.step(&mut display, &mut controls, 0).1.unwrap();
        assert_eq!(display.chips.iter().flatten().max(), Some(&32));
    }

    #[test]
    fn a_broken_display_does_not_stop_the_alarm() {
        let mut rt = runtime(&MockBoard::common());
        let mut display = MockPanel { fail_chip: Some(0), ..MockPanel::default() };
        let mut controls = MockControls { lux: None, ..MockControls::default() };
        rt.panel.start_countdown(1, 0).unwrap();
        let (view, result) = rt.step(&mut display, &mut controls, 1000);
        assert!(view.sound.is_some() && result.is_err());
    }
}
