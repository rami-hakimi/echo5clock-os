//! A conversation from the button press or the wake word to the answer. Owns the microphone gate.

use std::collections::VecDeque;

use e5_hal::PrivacyLatch;

use crate::device::VoiceEvent;
use crate::mic::{BLOCK, Closed, MicGate, OpenAudio, WakeGate, Woken};

/// Longest time the microphone stays open.
pub const LISTEN_MS: u64 = 15_000;
/// Blocks kept while Home Assistant gets ready: one second.
const WAITING: usize = 62;

/// The way to whoever understands speech.
pub trait VoiceLink {
    /// Starts a conversation, with the wake word if one was said. False if nobody is there.
    fn start(&mut self, wake_word: Option<&str>) -> bool;
    /// Sends audio. False if the connection is gone or too slow.
    fn audio(&mut self, audio: OpenAudio) -> bool;
    /// No more audio; wait for the answer.
    fn finish(&mut self);
    /// Stop everything.
    fn cancel(&mut self);
    /// Whether the connection the conversation runs on still exists.
    fn alive(&self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    Asked,
    Listening,
    Waiting,
}

/// The conversation.
#[derive(Debug)]
pub struct Talk {
    gate: MicGate,
    state: State,
    since_ms: u64,
    held: VecDeque<OpenAudio>,
    wake: Option<WakeGate>,
}

impl Default for Talk {
    fn default() -> Self {
        Self { gate: MicGate::default(), state: State::Idle, since_ms: 0, held: VecDeque::new(), wake: None }
    }
}

impl Talk {
    /// A conversation that can also start with a wake word.
    pub fn with_wake_word(wake: Option<WakeGate>) -> Self {
        Self { wake, ..Self::default() }
    }

    /// The wake word, if there is a detector.
    pub fn wake_word(&self) -> Option<&WakeGate> {
        self.wake.as_ref()
    }

    /// Switches the wake word on or off.
    pub fn set_wake_word(&mut self, on: bool) {
        if let Some(wake) = &mut self.wake {
            wake.set(on);
        }
    }

    /// Whether blocks from the microphone are of any use now.
    pub fn wants_audio(&self) -> bool {
        self.gate.is_open() || (!self.is_busy() && self.wake.as_ref().is_some_and(WakeGate::is_on))
    }

    /// Whether audio may leave the clock. A light must show this.
    pub fn is_listening(&self) -> bool {
        self.gate.is_open()
    }

    /// Whether a conversation is going on.
    pub fn is_busy(&self) -> bool {
        self.state != State::Idle
    }

    fn end(&mut self) {
        self.gate.close();
        self.held.clear();
        self.state = State::Idle;
        if let Some(wake) = &mut self.wake {
            wake.forget();
        }
    }

    fn stop(&mut self, link: &mut dyn VoiceLink, why: &str) -> Option<String> {
        self.end();
        link.cancel();
        Some(why.into())
    }

    /// The person pressed the button: start, or stop what is going on. Returns text to show.
    pub fn press(&mut self, latch: &mut dyn PrivacyLatch, link: &mut dyn VoiceLink, now_ms: u64) -> Option<String> {
        if self.is_busy() {
            self.end();
            link.cancel();
            return None;
        }
        if let Err(why) = self.gate.open_by_person(latch) {
            return Some(explain(why).into());
        }
        self.start(link, false, now_ms)
    }

    fn woken(
        &mut self,
        woken: Woken,
        latch: &mut dyn PrivacyLatch,
        link: &mut dyn VoiceLink,
        now_ms: u64,
    ) -> Option<String> {
        if let Err(why) = self.gate.open_by_wake_word(woken, latch) {
            return Some(explain(why).into());
        }
        self.start(link, true, now_ms)
    }

    fn start(&mut self, link: &mut dyn VoiceLink, by_wake_word: bool, now_ms: u64) -> Option<String> {
        let phrase = self.wake.as_ref().filter(|_| by_wake_word).map(|w| w.ear().phrase());
        if !link.start(phrase) {
            self.end();
            return Some("No Home Assistant".into());
        }
        (self.state, self.since_ms) = (State::Asked, now_ms);
        None
    }

    /// A block from the microphone. Without a conversation only the wake-word detector may hear it.
    pub fn microphone(
        &mut self,
        latch: &mut dyn PrivacyLatch,
        link: &mut dyn VoiceLink,
        block: &[i16; BLOCK],
        now_ms: u64,
    ) -> Option<String> {
        if self.state == State::Idle {
            let woken = self.wake.as_mut()?.hear(latch, block)?;
            return self.woken(woken, latch, link, now_ms);
        }
        if !matches!(self.state, State::Asked | State::Listening) {
            return None;
        }
        let audio = match self.gate.pass(latch, block) {
            Ok(audio) => audio,
            Err(why) => return self.stop(link, explain(why)),
        };
        if self.state == State::Asked {
            if self.held.len() == WAITING {
                self.held.pop_front();
            }
            self.held.push_back(audio);
        } else if !link.audio(audio) {
            return self.stop(link, "Connection lost");
        }
        None
    }

    /// Progress from Home Assistant. Returns text to show.
    pub fn event(&mut self, link: &mut dyn VoiceLink, event: VoiceEvent) -> Option<String> {
        match event {
            VoiceEvent::Ready if self.state == State::Asked => {
                self.state = State::Listening;
                while let Some(audio) = self.held.pop_front() {
                    if !link.audio(audio) {
                        return self.stop(link, "Connection lost");
                    }
                }
                None
            }
            VoiceEvent::HeardEnough if self.state == State::Listening => {
                self.gate.close();
                self.state = State::Waiting;
                None
            }
            VoiceEvent::Answer(text) if self.is_busy() => Some(text.chars().take(200).collect()),
            VoiceEvent::Finished => {
                self.end();
                None
            }
            VoiceEvent::Failed(_) if self.is_busy() => {
                self.end();
                Some("Voice failed".into())
            }
            _ => None,
        }
    }

    /// Checks the mute, the connection and the time limit. Call it often, also when no audio arrives.
    pub fn tick(&mut self, latch: &mut dyn PrivacyLatch, link: &mut dyn VoiceLink, now_ms: u64) -> Option<String> {
        if !self.is_busy() {
            return None;
        }
        if self.gate.is_open()
            && let Err(why) = self.gate.check(latch)
        {
            return self.stop(link, explain(why));
        }
        if !link.alive() {
            return self.stop(link, "Connection lost");
        }
        if self.gate.is_open() && now_ms.saturating_sub(self.since_ms) >= LISTEN_MS {
            self.gate.close();
            self.held.clear();
            if self.state == State::Asked {
                return self.stop(link, "Voice failed");
            }
            self.state = State::Waiting;
            link.finish();
        }
        None
    }
}

fn explain(why: Closed) -> &'static str {
    match why {
        Closed::Muted => "Mic muted",
        Closed::MuteUnknown => "Mute unknown",
        Closed::NotAsked => "Mic closed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use e5_hal::MicState;
    use e5_hal::mock::MockControls;

    #[derive(Default)]
    struct Link {
        absent: bool,
        dead: bool,
        sent: usize,
        finished: usize,
        cancelled: usize,
        phrase: Option<String>,
    }

    impl VoiceLink for Link {
        fn start(&mut self, phrase: Option<&str>) -> bool {
            self.phrase = phrase.map(String::from);
            !self.absent
        }
        fn audio(&mut self, _: OpenAudio) -> bool {
            self.sent += 1;
            !self.dead
        }
        fn finish(&mut self) {
            self.finished += 1;
        }
        fn cancel(&mut self) {
            self.cancelled += 1;
        }
        fn alive(&self) -> bool {
            !self.dead
        }
    }

    const BLOCK_1: [i16; BLOCK] = [1; BLOCK];

    #[test]
    fn a_whole_conversation() {
        let (mut t, mut c, mut l) = (Talk::default(), MockControls::default(), Link::default());
        assert_eq!(t.microphone(&mut c, &mut l, &BLOCK_1, 0), None);
        assert_eq!(t.press(&mut c, &mut l, 0), None);
        assert!(t.is_listening());
        (0..80).for_each(|_| assert_eq!(t.microphone(&mut c, &mut l, &BLOCK_1, 0), None));
        assert_eq!(l.sent, 0);
        t.event(&mut l, VoiceEvent::Ready);
        assert_eq!(l.sent, WAITING, "the last second was kept");
        t.microphone(&mut c, &mut l, &BLOCK_1, 0);
        t.event(&mut l, VoiceEvent::HeardEnough);
        assert!(!t.is_listening() && t.is_busy());
        t.microphone(&mut c, &mut l, &BLOCK_1, 0);
        assert_eq!(l.sent, WAITING + 1);
        assert_eq!(t.event(&mut l, VoiceEvent::Answer("yes".into())).as_deref(), Some("yes"));
        t.event(&mut l, VoiceEvent::Finished);
        assert!(!t.is_busy());
        assert_eq!(l.cancelled, 0);
    }

    #[test]
    fn mute_stops_it_at_once_and_forgets_what_was_kept() {
        for state in [MicState::Muted, MicState::Unknown] {
            for audio_arrives in [true, false] {
                let (mut t, mut c, mut l) = (Talk::default(), MockControls::default(), Link::default());
                t.press(&mut c, &mut l, 0);
                t.microphone(&mut c, &mut l, &BLOCK_1, 0);
                c.mic = state;
                let text =
                    if audio_arrives { t.microphone(&mut c, &mut l, &BLOCK_1, 0) } else { t.tick(&mut c, &mut l, 1) };
                assert!(text.is_some_and(|t| t.starts_with("M")));
                assert!(!t.is_listening() && t.held.is_empty());
                c.mic = MicState::Live;
                t.event(&mut l, VoiceEvent::Ready);
                t.microphone(&mut c, &mut l, &BLOCK_1, 0);
                assert_eq!((l.sent, l.cancelled), (0, 1));
            }
        }
    }

    #[test]
    fn the_wake_word_starts_a_conversation_like_the_button() {
        let ear = Box::new(crate::mic::tests::Third(0));
        let mut t = Talk::with_wake_word(Some(WakeGate::new(ear)));
        let (mut c, mut l) = (MockControls::default(), Link::default());
        let mut say = |t: &mut Talk, l: &mut Link, n: usize| -> Vec<String> {
            (0..n).filter_map(|_| t.microphone(&mut c, l, &BLOCK_1, 5)).collect()
        };
        assert!(!t.wants_audio() && say(&mut t, &mut l, 9).is_empty() && !t.is_busy(), "off");
        t.set_wake_word(true);
        say(&mut t, &mut l, 2);
        assert!(t.wants_audio() && !t.is_listening(), "nothing can leave yet");
        say(&mut t, &mut l, 1);
        assert!(t.is_listening());
        assert_eq!((l.phrase.as_deref(), l.sent), (Some("Hello Clock"), 0));
        say(&mut t, &mut l, 4);
        t.event(&mut l, VoiceEvent::Ready);
        assert_eq!(l.sent, 4, "only what came after the wake word");
        t.event(&mut l, VoiceEvent::HeardEnough);
        say(&mut t, &mut l, 9);
        assert_eq!(l.sent, 4, "no second conversation inside the first");
        t.event(&mut l, VoiceEvent::Finished);
        say(&mut t, &mut l, 2);
        assert!(!t.is_busy());
        l.absent = true;
        assert_eq!(say(&mut t, &mut l, 1), ["No Home Assistant"]);
        assert!(!t.is_listening());
    }

    #[test]
    fn it_always_ends() {
        let (mut t, mut c, mut l) = (Talk::default(), MockControls::default(), Link::default());
        t.press(&mut c, &mut l, 0);
        t.event(&mut l, VoiceEvent::Ready);
        t.tick(&mut c, &mut l, LISTEN_MS);
        assert_eq!((t.is_listening(), l.finished), (false, 1), "time limit");
        l.dead = true;
        assert_eq!(t.tick(&mut c, &mut l, LISTEN_MS).as_deref(), Some("Connection lost"));
        assert!(!t.is_busy());

        l = Link { absent: true, ..Link::default() };
        assert_eq!(t.press(&mut c, &mut l, 0).as_deref(), Some("No Home Assistant"));
        assert!(!t.is_listening());

        l = Link::default();
        t.press(&mut c, &mut l, 0);
        t.press(&mut c, &mut l, 1);
        assert_eq!((t.is_listening(), l.cancelled), (false, 1), "second press stops");
    }
}
