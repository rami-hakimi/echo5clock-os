//! Stand-ins for the hardware, for tests and the simulator.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};

use crate::{BoardProbe, ButtonEvent, Buttons, DisplayPanel, HalError, LightSensor, MicState, PrivacyLatch, Rgb, Ring};

/// A display that remembers what was written.
#[derive(Clone, Debug)]
pub struct MockPanel {
    /// Channel values of each chip.
    pub chips: [[u8; 36]; 3],
    /// Successful writes.
    pub writes: u64,
    /// A chip whose writes fail.
    pub fail_chip: Option<usize>,
}

impl Default for MockPanel {
    fn default() -> Self {
        Self { chips: [[0; 36]; 3], writes: 0, fail_chip: None }
    }
}

impl MockPanel {
    /// Light of an LED as the wiring puts it, for drawing what a person would see.
    pub fn led(&self, led: usize) -> u8 {
        let slot = led + 1;
        self.chips.get(slot / 36).map_or(0, |chip| chip[slot % 36])
    }
}

impl DisplayPanel for MockPanel {
    fn write_chip(&mut self, chip: usize, channels: &[u8; 36]) -> Result<(), HalError> {
        if self.fail_chip == Some(chip) {
            return Err(HalError::Io);
        }
        *self.chips.get_mut(chip).ok_or(HalError::Unavailable)? = *channels;
        self.writes += 1;
        Ok(())
    }
}

/// Ring, light sensor, buttons and mute latch in one.
#[derive(Clone, Debug)]
pub struct MockControls {
    /// Last ring colour.
    pub ring: Rgb,
    /// Room light, or `None` for a broken sensor.
    pub lux: Option<f32>,
    /// Waiting button events.
    pub events: VecDeque<ButtonEvent>,
    /// The mute latch. Only a simulated finger changes it.
    pub mic: MicState,
}

impl Default for MockControls {
    fn default() -> Self {
        Self { ring: Rgb::default(), lux: Some(150.0), events: VecDeque::new(), mic: MicState::Live }
    }
}

impl Ring for MockControls {
    fn fill(&mut self, colour: Rgb) -> Result<(), HalError> {
        self.ring = colour;
        Ok(())
    }
}

impl LightSensor for MockControls {
    fn lux(&mut self) -> Result<f32, HalError> {
        self.lux.ok_or(HalError::Io)
    }
}

impl Buttons for MockControls {
    fn poll(&mut self) -> Option<ButtonEvent> {
        self.events.pop_front()
    }
}

impl PrivacyLatch for MockControls {
    fn state(&mut self) -> MicState {
        self.mic
    }
}

/// A board with chosen chips.
#[derive(Clone, Debug)]
pub struct MockBoard {
    /// Device-tree names.
    pub compatible: Result<Vec<String>, HalError>,
    /// A bus that fails.
    pub dead_bus: Option<u8>,
    /// How often a chip was asked to answer.
    pub probes: Cell<u32>,
    pub(crate) chips: BTreeMap<(u8, u8), Option<String>>,
}

impl MockBoard {
    /// A cheesecake with no chips answering.
    pub fn empty() -> Self {
        Self {
            compatible: Ok(vec!["amzn,cheesecake-dvt".into(), "mediatek,mt8519".into()]),
            dead_bus: None,
            probes: Cell::new(0),
            chips: BTreeMap::new(),
        }
    }

    fn with(chips: &[(u8, u8, &str)]) -> Self {
        let mut board = Self::empty();
        chips.iter().for_each(|&(bus, address, driver)| board.add(bus, address, driver));
        board
    }

    /// The combination most owners report.
    pub fn common() -> Self {
        Self::with(&[
            (3, 0x38, "max98396"),
            (4, 0x10, "ak5704"),
            (0, 0x31, "lp5036"),
            (0, 0x34, "aw21036"),
            (0, 0x37, "aw21036"),
            (0, 0x35, "aw21036"),
        ])
    }

    /// The least common combination reported: every part differs.
    pub fn tas_lp() -> Self {
        Self::with(&[
            (3, 0x3e, "tas2764"),
            (4, 0x4c, "tlv320adc5140"),
            (0, 0x31, "is31fl3246"),
            (0, 0x30, "lp5036"),
            (0, 0x32, "lp5036"),
            (0, 0x33, "lp5036"),
        ])
    }

    /// Adds or replaces a chip.
    pub fn add(&mut self, bus: u8, address: u8, driver: &str) {
        self.chips.insert((bus, address), Some(driver.into()));
    }

    /// Takes a chip away.
    pub fn remove(&mut self, bus: u8, address: u8) {
        self.chips.remove(&(bus, address));
    }

    /// Leaves a chip answering with no driver bound.
    pub fn unbind(&mut self, bus: u8, address: u8) {
        self.chips.insert((bus, address), None);
    }
}

impl BoardProbe for MockBoard {
    fn compatible(&self) -> Result<Vec<String>, HalError> {
        self.compatible.clone()
    }

    fn answers(&self, bus: u8, address: u8) -> Result<bool, HalError> {
        self.probes.set(self.probes.get() + 1);
        if self.dead_bus == Some(bus) { Err(HalError::Io) } else { Ok(self.chips.contains_key(&(bus, address))) }
    }

    fn driver(&self, bus: u8, address: u8) -> Option<String> {
        self.chips.get(&(bus, address)).cloned().flatten()
    }
}
