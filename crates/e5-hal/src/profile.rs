//! What hardware was found, and what may be used.

/// Result of looking for one part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding<T> {
    /// Exactly one known part, confirmed by its bound driver.
    Found(T),
    /// Nothing answered.
    Missing,
    /// More than one candidate answered, or only part of a set.
    Ambiguous(String),
    /// Something answered but is not a part we know at that address.
    Unknown(String),
    /// The bus could not be read.
    BusError,
}

impl<T: Copy> Finding<T> {
    /// The part, only if it was found without doubt.
    pub fn usable(&self) -> Option<T> {
        if let Self::Found(part) = self { Some(*part) } else { None }
    }
}

/// Display driver chips, always three of one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayChip {
    /// Awinic AW21036. Reported working by several owners.
    Aw21036,
    /// TI LP5036. Reported by one owner.
    Lp5036,
    /// Lumissil IS31FL3246. Named in firmware; no unit reported.
    Is31fl3246,
}

/// Ring driver chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingChip {
    /// TI LP5036.
    Lp5036,
    /// Lumissil IS31FL3246.
    Is31fl3246,
    /// Awinic AW21036. Named in firmware; no unit reported.
    Aw21036,
}

/// Speaker amplifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Amplifier {
    /// Analog Devices MAX98396.
    Max98396,
    /// TI TAS2764.
    Tas2764,
}

/// Microphone converter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicAdc {
    /// AKM AK5704.
    Ak5704,
    /// TI TLV320ADC5140.
    Tlv320adc5140,
}

/// Whether sound may be played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeakerPolicy {
    /// No sound.
    ///
    /// This is the only variant on purpose. Safe limits have not been measured on this device, so there is
    /// no value of this type that permits output. Adding one belongs to the phase that measures them.
    Muted(&'static str),
}

/// The detected hardware.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// Whether the board says it is a cheesecake.
    pub board_ok: bool,
    /// Display chips.
    pub display: Finding<DisplayChip>,
    /// Ring chip.
    pub ring: Finding<RingChip>,
    /// Amplifier.
    pub amplifier: Finding<Amplifier>,
    /// Microphone converter.
    pub mic_adc: Finding<MicAdc>,
}

impl Profile {
    /// Highest display level allowed. 0 means the display must not be driven.
    ///
    /// A chip nobody has reported working is held to a low level until it has been checked.
    pub fn display_ceiling(&self) -> u8 {
        match self.display.usable() {
            Some(DisplayChip::Aw21036 | DisplayChip::Lp5036) => 255,
            Some(DisplayChip::Is31fl3246) => 32,
            None => 0,
        }
    }

    /// Whether the microphones may be opened. The hardware mute is checked separately.
    pub fn microphones_allowed(&self) -> bool {
        self.mic_adc.usable().is_some()
    }

    /// Whether sound may be played: never yet. See [`SpeakerPolicy`].
    pub fn speaker(&self) -> SpeakerPolicy {
        SpeakerPolicy::Muted(match &self.amplifier {
            Finding::Found(_) => "amplifier known, safe limits not measured",
            Finding::Missing => "no amplifier answered",
            Finding::Ambiguous(_) => "more than one amplifier answered",
            Finding::Unknown(_) => "amplifier not recognised",
            Finding::BusError => "amplifier bus failed",
        })
    }
}
