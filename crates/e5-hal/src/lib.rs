//! Hardware interfaces, chip detection and mocks.
//!
//! This crate contains no code that touches real hardware. A device back end needs its own approved phase.

pub mod detect;
pub mod mock;
pub mod profile;

pub use detect::{BoardProbe, detect};
pub use profile::{Amplifier, DisplayChip, Finding, MicAdc, Profile, RingChip, SpeakerPolicy};

/// Why a hardware operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HalError {
    /// The part is absent, unknown or was refused by detection.
    Unavailable,
    /// The part did not answer correctly.
    Io,
}

impl std::fmt::Display for HalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "hardware unavailable",
            Self::Io => "hardware did not answer",
        })
    }
}

impl std::error::Error for HalError {}

/// A button the software can read. Mute is not here: it is a hardware latch, see [`PrivacyLatch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Volume up.
    VolumeUp,
    /// Volume down.
    VolumeDown,
    /// The dot-marked action button.
    Action,
}

/// A button going down or up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonEvent {
    /// Which button.
    pub button: Button,
    /// True when pressed, false when released.
    pub pressed: bool,
}

/// State of the hardware microphone mute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicState {
    /// Microphones are cut off in hardware.
    Muted,
    /// Microphones are connected.
    Live,
    /// The latch could not be read. Treated as unsafe to listen and shown as unknown, never as live.
    Unknown,
}

/// An RGB colour for the light ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// The 21x5 display's three driver chips.
pub trait DisplayPanel {
    /// Writes one chip's 36 channels. `chip` is 0 to 2.
    fn write_chip(&mut self, chip: usize, channels: &[u8; 36]) -> Result<(), HalError>;
}

/// The twelve-light ring.
pub trait Ring {
    /// Sets all lights to one colour.
    fn fill(&mut self, colour: Rgb) -> Result<(), HalError>;
}

/// The room light sensor.
pub trait LightSensor {
    /// Room light in lux.
    fn lux(&mut self) -> Result<f32, HalError>;
}

/// Volume and action buttons.
pub trait Buttons {
    /// The next waiting event.
    fn poll(&mut self) -> Option<ButtonEvent>;
}

/// The hardware microphone mute. It can only be read: no function here can change it, by design.
pub trait PrivacyLatch {
    /// Current state. Errors must be reported as [`MicState::Unknown`].
    fn state(&mut self) -> MicState;
}

/// Writes to the display only when a chip's picture changed, and retries after a failure.
#[derive(Debug, Default)]
pub struct PanelWriter {
    sent: [Option<[u8; 36]>; 3],
}

impl PanelWriter {
    /// Sends the chips that differ from what was last accepted. Returns how many were written.
    pub fn show(&mut self, panel: &mut dyn DisplayPanel, chips: &[[u8; 36]; 3]) -> Result<usize, HalError> {
        let (mut written, mut failure) = (0, None);
        for (i, chip) in chips.iter().enumerate() {
            if self.sent[i].as_ref() == Some(chip) {
                continue;
            }
            match panel.write_chip(i, chip) {
                Ok(()) => {
                    self.sent[i] = Some(*chip);
                    written += 1;
                }
                Err(e) => {
                    self.sent[i] = None;
                    failure = Some(e);
                }
            }
        }
        failure.map_or(Ok(written), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockPanel;

    #[test]
    fn writes_only_changes_and_retries_failures() {
        let (mut writer, mut panel) = (PanelWriter::default(), MockPanel::default());
        let mut chips = [[0; 36]; 3];
        assert_eq!(writer.show(&mut panel, &chips), Ok(3));
        assert_eq!(writer.show(&mut panel, &chips), Ok(0));
        chips[1][4] = 9;
        panel.fail_chip = Some(1);
        assert_eq!(writer.show(&mut panel, &chips), Err(HalError::Io));
        panel.fail_chip = None;
        assert_eq!(writer.show(&mut panel, &chips), Ok(1), "the failed chip is sent again");
        assert_eq!(panel.chips, chips);
    }
}
