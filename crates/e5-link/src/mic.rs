//! The one door microphone audio has to pass.
//!
//! [`OpenAudio`] can only be made by [`MicGate::pass`], and only that type can be sent. So audio cannot
//! leave unless the hardware mute was read as live for that very block and a person asked to talk, by
//! pressing the button or by saying the wake word.
//!
//! Listening for the wake word is a separate, inner door: [`WakeGate`] hands out [`LocalAudio`], which cannot
//! be sent. What comes back is a single [`Woken`], which nothing else can make.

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

/// Audio for the wake-word detector only. There is no way to send it.
pub struct LocalAudio<'a>(&'a [i16; BLOCK]);

impl LocalAudio<'_> {
    /// The samples.
    pub fn samples(&self) -> &[i16; BLOCK] {
        self.0
    }
}

/// Recognises the wake word.
pub trait Ear: Send {
    /// Takes one block. True if the wake word has just been said.
    fn hear(&mut self, audio: &LocalAudio) -> bool;
    /// Forgets everything heard so far.
    fn forget(&mut self);
    /// The wake word.
    fn phrase(&self) -> &str;
    /// Languages it works for.
    fn languages(&self) -> &[String];
}

/// Proof that the wake word was heard while the mute read as live. It cannot be created outside this module.
#[derive(Debug)]
pub struct Woken(());

/// Lets the detector hear, and nothing else. Off until switched on.
pub struct WakeGate {
    ear: Box<dyn Ear>,
    on: bool,
}

impl std::fmt::Debug for WakeGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WakeGate({}, {})", self.ear.phrase(), if self.on { "on" } else { "off" })
    }
}

impl WakeGate {
    /// Puts a detector behind the gate.
    pub fn new(ear: Box<dyn Ear>) -> Self {
        Self { ear, on: false }
    }

    /// Switches it on or off.
    pub fn set(&mut self, on: bool) {
        if on != self.on {
            self.on = on;
            self.ear.forget();
        }
    }

    /// Whether it is switched on.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// The detector.
    pub fn ear(&self) -> &dyn Ear {
        &*self.ear
    }

    /// Forgets what was heard, for example after a conversation.
    pub fn forget(&mut self) {
        self.ear.forget();
    }

    /// Lets the detector hear one block, reading the mute first. Sound from before a mute is forgotten.
    pub fn hear(&mut self, latch: &mut dyn PrivacyLatch, block: &[i16; BLOCK]) -> Option<Woken> {
        if !self.on {
            return None;
        }
        if latch.state() != MicState::Live {
            self.ear.forget();
            return None;
        }
        self.ear.hear(&LocalAudio(block)).then_some(Woken(()))
    }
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

    /// The wake word was said. Refused unless the mute reads as live.
    pub fn open_by_wake_word(&mut self, _: Woken, latch: &mut dyn PrivacyLatch) -> Result<(), Closed> {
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
pub(crate) mod tests {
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

    /// Fires at the third block it hears.
    pub(crate) struct Third(pub usize);

    impl Ear for Third {
        fn hear(&mut self, _: &LocalAudio) -> bool {
            self.0 += 1;
            self.0 == 3
        }
        fn forget(&mut self) {
            self.0 = 0;
        }
        fn phrase(&self) -> &str {
            "Hello Clock"
        }
        fn languages(&self) -> &[String] {
            &[]
        }
    }

    #[test]
    fn the_wake_word_is_only_heard_when_allowed() {
        let (mut wake, mut c, block) = (WakeGate::new(Box::new(Third(0))), MockControls::default(), [1i16; BLOCK]);
        assert!((0..9).all(|_| wake.hear(&mut c, &block).is_none()), "off at the start");
        wake.set(true);
        for state in [MicState::Muted, MicState::Unknown] {
            wake.hear(&mut c, &block);
            wake.hear(&mut c, &block);
            c.mic = state;
            assert!((0..9).all(|_| wake.hear(&mut c, &block).is_none()));
            c.mic = MicState::Live;
            assert!(wake.hear(&mut c, &block).is_none(), "the part before the mute is forgotten");
            wake.forget();
        }
        wake.hear(&mut c, &block);
        wake.hear(&mut c, &block);
        let woken = wake.hear(&mut c, &block).unwrap();
        // The mute goes on at the very last moment.
        c.mic = MicState::Muted;
        assert_eq!(MicGate::default().open_by_wake_word(woken, &mut c), Err(Closed::Muted));
    }

    #[test]
    fn closing_is_final() {
        let (mut gate, mut c) = (MicGate::default(), MockControls::default());
        gate.open_by_person(&mut c).unwrap();
        gate.close();
        assert_eq!(gate.pass(&mut c, &[0; BLOCK]), Err(Closed::NotAsked));
    }
}
