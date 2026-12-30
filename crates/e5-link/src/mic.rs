//! The one door microphone audio has to pass.
//!
//! [`OpenAudio`] can only be made by [`MicGate::pass`], and only that type can be sent. So audio cannot
//! leave unless the hardware mute was read as live for that very block and a person asked to talk.

use e5_hal::{MicState, PrivacyLatch};

/// Samples in one block: 16 ms at 16 kHz.
pub const BLOCK: usize = 256;

/// Audio that was allowed through. It cannot be created outside this module.
#[derive(Clone, PartialEq, Eq)]
pub struct OpenAudio(Box<[i16; BLOCK]>);

impl std::fmt::Debug for OpenAudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OpenAudio(hidden)")
    }
}

impl OpenAudio {
    /// The samples as little-endian bytes.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|s| s.to_le_bytes()).collect()
    }
}

/// Why no audio passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    /// Nobody asked to talk.
    NotAsked,
    /// The hardware mute is on.
    Muted,
    /// The hardware mute could not be read.
    MuteUnknown,
}

/// Decides whether microphone audio may be used. Closed until a person opens it.
#[derive(Debug, Default)]
pub struct MicGate {
    open: bool,
}

impl MicGate {
    /// A person pressed the button to talk. Refused unless the mute reads as live.
    ///
    /// Call this only for something done at the device, never for a network request.
    pub fn open_by_person(&mut self, latch: &mut dyn PrivacyLatch) -> Result<(), Closed> {
        self.open = true;
        self.check(latch)
    }

    /// Closes the gate.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Whether it is open. It may still close at the next check.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Reads the mute and closes the gate for good if it is not live. Switching the mute off again does
    /// not reopen it.
    pub fn check(&mut self, latch: &mut dyn PrivacyLatch) -> Result<(), Closed> {
        let state = match latch.state() {
            _ if !self.open => Err(Closed::NotAsked),
            MicState::Live => Ok(()),
            MicState::Muted => Err(Closed::Muted),
            MicState::Unknown => Err(Closed::MuteUnknown),
        };
        self.open = state.is_ok();
        state
    }

    /// Lets one block through, reading the mute first.
    pub fn pass(&mut self, latch: &mut dyn PrivacyLatch, block: &[i16; BLOCK]) -> Result<OpenAudio, Closed> {
        self.check(latch)?;
        Ok(OpenAudio(Box::new(*block)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use e5_hal::mock::MockControls;

    #[test]
    fn mute_always_wins() {
        let (mut gate, mut c, block) = (MicGate::default(), MockControls::default(), [1i16; BLOCK]);
        assert_eq!(gate.pass(&mut c, &block), Err(Closed::NotAsked), "closed at the start");
        for (state, why) in [(MicState::Muted, Closed::Muted), (MicState::Unknown, Closed::MuteUnknown)] {
            c.mic = state;
            assert_eq!(gate.open_by_person(&mut c), Err(why));
            assert!(!gate.is_open());
            c.mic = MicState::Live;
            assert_eq!(gate.pass(&mut c, &block), Err(Closed::NotAsked), "a refused request is not remembered");

            gate.open_by_person(&mut c).unwrap();
            assert!(gate.pass(&mut c, &block).is_ok());
            c.mic = state;
            assert_eq!(gate.pass(&mut c, &block), Err(why), "stops within one block");
            c.mic = MicState::Live;
            assert_eq!(gate.pass(&mut c, &block), Err(Closed::NotAsked), "unmuting does not resume");
        }
    }

    #[test]
    fn closing_is_final() {
        let (mut gate, mut c) = (MicGate::default(), MockControls::default());
        gate.open_by_person(&mut c).unwrap();
        gate.close();
        assert_eq!(gate.pass(&mut c, &[0; BLOCK]), Err(Closed::NotAsked));
    }
}
