//! One Home Assistant connection: what each message means and what to answer.

use e5_hal::MicState;

use crate::LinkKey;
use crate::device::{Command, Snapshot, VoiceEvent, Wake};
use crate::mic::OpenAudio;
use crate::secure::{Close, Secure};
use crate::wire::{Fields, Malformed, Writer};

impl From<Malformed> for Close {
    fn from(_: Malformed) -> Self {
        Self::Malformed
    }
}

/// Time to finish the handshake and say hello.
const JOIN_MS: u64 = 10_000;
/// Silence after which the clock asks whether the other side is still there.
const PING_MS: u64 = 60_000;
/// Silence after which the connection is given up.
const DEAD_MS: u64 = 90_000;
const ASK_TIME_MS: u64 = 3_600_000;
/// Time for Home Assistant to get ready for audio, and to answer afterwards.
const VOICE_READY_MS: u64 = 5_000;
const VOICE_ANSWER_MS: u64 = 60_000;

/// Message numbers of the protocol.
mod id {
    pub const HELLO: u16 = 1;
    pub const HELLO_REPLY: u16 = 2;
    pub const LOGIN: u16 = 3;
    pub const LOGIN_REPLY: u16 = 4;
    pub const DISCONNECT: u16 = 5;
    pub const DISCONNECT_REPLY: u16 = 6;
    pub const PING: u16 = 7;
    pub const PING_REPLY: u16 = 8;
    pub const INFO: u16 = 9;
    pub const INFO_REPLY: u16 = 10;
    pub const LIST: u16 = 11;
    pub const LIST_BINARY_SENSOR: u16 = 12;
    pub const LIST_SENSOR: u16 = 16;
    pub const LIST_SWITCH: u16 = 17;
    pub const LIST_TEXT_SENSOR: u16 = 18;
    pub const LIST_DONE: u16 = 19;
    pub const SUBSCRIBE_STATES: u16 = 20;
    pub const STATE_BINARY_SENSOR: u16 = 21;
    pub const STATE_SENSOR: u16 = 25;
    pub const STATE_SWITCH: u16 = 26;
    pub const STATE_TEXT_SENSOR: u16 = 27;
    pub const COMMAND_SWITCH: u16 = 33;
    pub const TIME: u16 = 36;
    pub const TIME_REPLY: u16 = 37;
    pub const LIST_ACTION: u16 = 41;
    pub const RUN_ACTION: u16 = 42;
    pub const LIST_NUMBER: u16 = 49;
    pub const STATE_NUMBER: u16 = 50;
    pub const COMMAND_NUMBER: u16 = 51;
    pub const LIST_BUTTON: u16 = 61;
    pub const COMMAND_BUTTON: u16 = 62;
    pub const VOICE_SUBSCRIBE: u16 = 89;
    pub const VOICE_START: u16 = 90;
    pub const VOICE_START_REPLY: u16 = 91;
    pub const VOICE_EVENT: u16 = 92;
    pub const VOICE_AUDIO: u16 = 106;
    pub const ANNOUNCE: u16 = 119;
    pub const ANNOUNCE_DONE: u16 = 120;
    pub const VOICE_CONFIG: u16 = 121;
    pub const VOICE_CONFIG_REPLY: u16 = 122;
    pub const VOICE_SET_CONFIG: u16 = 123;
    pub const SET_KEY: u16 = 124;
    pub const SET_KEY_REPLY: u16 = 125;
    pub const ACTION_REPLY: u16 = 131;
}

/// Entity keys. Any distinct numbers do; they must stay the same between versions.
mod key {
    pub const VOLUME: u32 = 1;
    pub const BRIGHTNESS: u32 = 2;
    pub const TWELVE_HOURS: u32 = 3;
    pub const MUTED: u32 = 4;
    pub const RINGING: u32 = 5;
    pub const LIGHT: u32 = 6;
    pub const NEXT_ALARM: u32 = 7;
    pub const ALARMS: u32 = 8;
    pub const TIME: u32 = 9;
    pub const STOP: u32 = 10;
    pub const ADD_ALARM: u32 = 101;
    pub const DELETE_ALARM: u32 = 102;
    pub const START_TIMER: u32 = 103;
    pub const SHOW_MESSAGE: u32 = 104;
}

const CONFIG: u32 = 1;
const DIAGNOSTIC: u32 = 2;
const INT: u32 = 1;
const TEXT: u32 = 3;
/// Actions report whether they worked, without returning data.
const STATUS_ONLY: u32 = 100;

/// Name of the one wake word towards Home Assistant.
const WAKE_ID: &str = "wake_word";

/// How the clock introduces itself.
#[derive(Clone, Debug)]
pub struct Identity {
    /// Network name. Sent before authentication.
    pub name: String,
    /// Name for people.
    pub friendly_name: String,
    /// Hardware address. Sent only after authentication.
    pub mac: String,
    /// Version of this software.
    pub version: String,
}

/// Something that waits for an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// An action, with its number.
    Action(u32),
    /// Text to show, sent as an announcement.
    Announcement,
}

/// A request and, if an answer is wanted, where it goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// What to do.
    pub command: Command,
    /// What to pass to [`Session::answer`].
    pub call: Option<Call>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Voice {
    Idle,
    Asked(u64),
    Streaming,
    Waiting(u64),
}

struct Inner {
    identity: Identity,
    hello: bool,
    states_wanted: bool,
    sent: Option<Snapshot>,
    requests: Vec<Request>,
    time_asked: bool,
    voice_offered: bool,
    voice: Voice,
    answered: bool,
    wake: Option<Wake>,
    goodbye: bool,
}

/// One connection, without the network.
pub struct Session {
    secure: Secure,
    inner: Inner,
    since_ms: u64,
    heard_ms: u64,
    pinged: bool,
    asked_time_ms: Option<u64>,
}

impl Session {
    /// A connection that has just been accepted.
    pub fn new(identity: Identity, key: LinkKey, now_ms: u64) -> Self {
        Self {
            secure: Secure::new(key, &identity.name),
            inner: Inner {
                identity,
                hello: false,
                states_wanted: false,
                sent: None,
                requests: Vec::new(),
                time_asked: false,
                voice_offered: false,
                voice: Voice::Idle,
                answered: false,
                wake: None,
                goodbye: false,
            },
            since_ms: now_ms,
            heard_ms: now_ms,
            pinged: false,
            asked_time_ms: None,
        }
    }

    /// Whether the other side is authenticated and has introduced itself.
    pub fn is_joined(&self) -> bool {
        self.secure.is_ready() && self.inner.hello
    }

    /// Whether Home Assistant is ready to take part in a conversation.
    pub fn can_talk(&self) -> bool {
        self.is_joined() && self.inner.voice_offered
    }

    /// Bytes to send.
    pub fn take_output(&mut self) -> Vec<u8> {
        self.secure.take_output()
    }

    /// Requests received since the last call.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.inner.requests)
    }

    /// Takes received bytes. After an error, send what output there is and close.
    pub fn receive(&mut self, bytes: &[u8], now_ms: u64) -> Result<(), Close> {
        if !bytes.is_empty() {
            self.heard_ms = now_ms;
            self.pinged = false;
        }
        let inner = &mut self.inner;
        self.secure.receive(bytes, |link, kind, content| inner.message(link, kind, content, now_ms))?;
        if self.inner.goodbye { Err(Close::Finished) } else { Ok(()) }
    }

    /// Checks time limits. Call it several times a second.
    pub fn tick(&mut self, now_ms: u64) -> Result<(), Close> {
        if !self.is_joined() {
            // Counted from the start, so sending slowly does not extend it.
            return if now_ms.saturating_sub(self.since_ms) >= JOIN_MS { Err(Close::TimedOut) } else { Ok(()) };
        }
        let silent = now_ms.saturating_sub(self.heard_ms);
        if silent >= DEAD_MS {
            return Err(Close::TimedOut);
        }
        if silent >= PING_MS && !self.pinged {
            self.pinged = true;
            self.secure.send(id::PING, &[])?;
        }
        if self.asked_time_ms.is_none_or(|t| now_ms.saturating_sub(t) >= ASK_TIME_MS) {
            self.asked_time_ms = Some(now_ms);
            self.inner.time_asked = true;
            self.secure.send(id::TIME, &[])?;
        }
        let late = match self.inner.voice {
            Voice::Asked(t) => now_ms.saturating_sub(t) >= VOICE_READY_MS,
            Voice::Waiting(t) => now_ms.saturating_sub(t) >= VOICE_ANSWER_MS,
            Voice::Idle | Voice::Streaming => false,
        };
        if late {
            self.cancel_voice()?;
            self.inner.voice_event(VoiceEvent::Failed("no answer".into()));
        }
        Ok(())
    }

    /// Reports the clock's state. Only what changed is sent.
    pub fn update(&mut self, now: &Snapshot) -> Result<(), Close> {
        if self.inner.wake != now.wake {
            self.inner.wake.clone_from(&now.wake);
        }
        if self.inner.states_wanted {
            send_states(&mut self.secure, self.inner.sent.as_ref(), now)?;
            self.inner.sent = Some(now.clone());
        }
        Ok(())
    }

    /// Answers a request.
    pub fn answer(&mut self, call: Call, result: &Result<(), String>) -> Result<(), Close> {
        let Call::Action(call) = call else {
            return self.secure.send(id::ANNOUNCE_DONE, &Writer::new().bool(1, result.is_ok()).done());
        };
        let error = result.as_ref().err().map_or("", String::as_str);
        let reply = Writer::new().uint(1, call).bool(2, result.is_ok()).text(3, error);
        self.secure.send(id::ACTION_REPLY, &reply.done())
    }

    /// Asks Home Assistant to listen. Returns false if it is not ready for that.
    ///
    /// The wake word is sent as text, so that only one of several devices answers. Its sound is never sent.
    pub fn start_voice(&mut self, wake_word: Option<&str>, now_ms: u64) -> Result<bool, Close> {
        if !self.can_talk() || self.inner.voice != Voice::Idle {
            return Ok(false);
        }
        self.inner.voice = Voice::Asked(now_ms);
        self.inner.answered = false;
        // Flag 1: Home Assistant decides when the person has finished speaking.
        let start = Writer::new().bool(1, true).uint(3, 1).text(5, wake_word.unwrap_or(""));
        self.secure.send(id::VOICE_START, &start.done())?;
        Ok(true)
    }

    /// Sends microphone audio, if Home Assistant is listening. The type proves the mute was checked.
    pub fn audio(&mut self, audio: &OpenAudio) -> Result<(), Close> {
        if self.inner.voice != Voice::Streaming {
            return Ok(());
        }
        self.secure.send(id::VOICE_AUDIO, &Writer::new().bytes(1, &audio.to_bytes()).done())
    }

    /// The person has finished: wait for the answer.
    pub fn finish_voice(&mut self, now_ms: u64) -> Result<(), Close> {
        if self.inner.voice == Voice::Streaming {
            self.inner.voice = Voice::Waiting(now_ms);
            self.secure.send(id::VOICE_AUDIO, &Writer::new().bool(2, true).done())?;
        }
        Ok(())
    }

    /// Ends the conversation at once.
    pub fn cancel_voice(&mut self) -> Result<(), Close> {
        if self.inner.voice != Voice::Idle {
            self.inner.voice = Voice::Idle;
            // "start" is left out, which means false.
            self.secure.send(id::VOICE_START, &[])?;
        }
        Ok(())
    }
}

impl Inner {
    fn message(&mut self, link: &mut Secure, kind: u16, content: &[u8], now_ms: u64) -> Result<(), Close> {
        if self.goodbye {
            return Ok(());
        }
        if !self.hello && kind != id::HELLO {
            return Err(Close::Malformed);
        }
        match kind {
            id::HELLO => {
                // Only checked for being well formed; the name of the other side is not needed.
                Fields::new(content).try_for_each(|f| f.map(|_| ()))?;
                self.hello = true;
                let server = format!("Echo5Clock OS {}", self.identity.version);
                let reply = Writer::new().uint(1, 1).uint(2, 14).text(3, &server).text(4, &self.identity.name);
                link.send(id::HELLO_REPLY, &reply.done())?;
            }
            // Older clients log in with an empty password. The key has already proved who they are.
            id::LOGIN => link.send(id::LOGIN_REPLY, &[])?,
            id::DISCONNECT => {
                self.goodbye = true;
                link.send(id::DISCONNECT_REPLY, &[])?;
            }
            id::PING => link.send(id::PING_REPLY, &[])?,
            id::INFO => link.send(id::INFO_REPLY, &self.info())?,
            id::LIST => send_list(link)?,
            id::SUBSCRIBE_STATES => {
                self.states_wanted = true;
                self.sent = None;
            }
            id::TIME_REPLY => {
                let seconds = one(content, 1)?.map(|v| v.fixed32()).transpose()?.unwrap_or(0);
                // An answer nobody asked for is ignored.
                if std::mem::take(&mut self.time_asked) {
                    self.request(Command::Time(seconds), None);
                }
            }
            id::COMMAND_SWITCH => {
                if entity(content, 1)? == key::TWELVE_HOURS {
                    let on = one(content, 2)?.map(|v| v.bool()).transpose()?.unwrap_or(false);
                    self.request(Command::TwelveHours(on), None);
                }
            }
            id::COMMAND_NUMBER => {
                let value = one(content, 2)?.map(|v| v.float()).transpose()?.unwrap_or(0.0).round();
                match entity(content, 1)? {
                    key::VOLUME if (0.0..=100.0).contains(&value) => {
                        self.request(Command::Volume(value as u8), None);
                    }
                    key::BRIGHTNESS if (0.0..=255.0).contains(&value) => {
                        self.request(Command::Brightness(value as u8), None);
                    }
                    // Out of range: say again what the value really is.
                    _ => self.sent = None,
                }
            }
            id::COMMAND_BUTTON => {
                if entity(content, 1)? == key::STOP {
                    self.request(Command::StopRinging, None);
                }
            }
            id::RUN_ACTION => self.action(link, content)?,
            id::VOICE_SUBSCRIBE => {
                let on = one(content, 1)?.map(|v| v.bool()).transpose()?.unwrap_or(false);
                let flags = one(content, 2)?.map(|v| v.u32()).transpose()?.unwrap_or(0);
                // Bit 2 is audio over this encrypted connection. The older way is unencrypted, so it is not offered.
                self.voice_offered = on && flags & 4 != 0;
                if !self.voice_offered && self.voice != Voice::Idle {
                    self.voice = Voice::Idle;
                    self.voice_event(VoiceEvent::Failed("Home Assistant left".into()));
                }
            }
            id::VOICE_START_REPLY => {
                let error = one(content, 2)?.map(|v| v.bool()).transpose()?.unwrap_or(false);
                if let Voice::Asked(_) = self.voice {
                    let (next, event) = if error {
                        (Voice::Idle, VoiceEvent::Failed("not available".into()))
                    } else {
                        (Voice::Streaming, VoiceEvent::Ready)
                    };
                    self.voice = next;
                    self.voice_event(event);
                }
            }
            id::VOICE_EVENT => self.progress(link, content, now_ms)?,
            // Wake words that Home Assistant offers to install are ignored.
            id::VOICE_CONFIG => link.send(id::VOICE_CONFIG_REPLY, &self.wake_words())?,
            id::VOICE_SET_CONFIG => {
                let mut wanted = false;
                for field in Fields::new(content) {
                    if let (1, v) = field? {
                        wanted |= v.text()? == WAKE_ID;
                    }
                }
                // Switching on is only possible at the clock, so asking for it changes nothing.
                if !wanted {
                    self.request(Command::WakeWordOff, None);
                }
            }
            id::ANNOUNCE => {
                // There is no speaker, so the text is shown. A request to listen afterwards is ignored.
                let text = one(content, 2)?.map(|v| v.text()).transpose()?.unwrap_or("");
                self.request(Command::Message(text.to_owned()), Some(Call::Announcement));
            }
            // The key can only be changed at the device. No "success" field means false.
            id::SET_KEY => link.send(id::SET_KEY_REPLY, &[])?,
            // Newer clients may send messages this version does not know.
            _ => {}
        }
        Ok(())
    }

    fn request(&mut self, command: Command, call: Option<Call>) {
        self.requests.push(Request { command, call });
    }

    fn voice_event(&mut self, event: VoiceEvent) {
        self.request(Command::Voice(event), None);
    }

    fn info(&self) -> Vec<u8> {
        let i = &self.identity;
        // Features: voice assistant, with audio over this connection, and announcements, which are shown as text.
        // No speaker: its safe limits are not known. No conversations started from outside.
        let voice = 1 | 4 | 16;
        Writer::new()
            .text(2, &i.name)
            .text(3, &i.mac)
            .text(4, "1.0.0")
            .text(6, "Echo Dot 5 with Clock")
            .text(8, "echo5clock.Echo5Clock OS")
            .text(9, &i.version)
            .text(12, "Echo5Clock OS")
            .text(13, &i.friendly_name)
            .uint(17, voice)
            .bool(19, true)
            .done()
    }

    fn wake_words(&self) -> Vec<u8> {
        let Some(wake) = &self.wake else { return Vec::new() };
        let word = Writer::new().text(1, WAKE_ID).text(2, &wake.phrase);
        let word = wake.languages.iter().fold(word, |w, l| w.text(3, l));
        let reply = Writer::new().bytes(1, &word.done());
        if wake.on { reply.text(2, WAKE_ID) } else { reply }.uint(3, 1).done()
    }

    fn action(&mut self, link: &mut Secure, content: &[u8]) -> Result<(), Close> {
        let (mut which, mut call, mut args) = (0, 0, Vec::new());
        for field in Fields::new(content) {
            match field? {
                (1, v) => which = v.fixed32()?,
                (2, v) if args.len() < 4 => args.push(v.bytes()?),
                (2, _) => return Err(Close::Malformed),
                (3, v) => call = v.u32()?,
                _ => {}
            }
        }
        let text = |i: usize| -> Result<String, Close> {
            let Some(arg) = args.get(i) else { return Ok(String::new()) };
            Ok(one(arg, 4)?.map(|v| v.text()).transpose()?.unwrap_or("").to_owned())
        };
        let number = |i: usize| -> Result<i32, Close> {
            let Some(arg) = args.get(i) else { return Ok(0) };
            Ok(one(arg, 5)?.map(|v| v.sint32()).transpose()?.unwrap_or(0))
        };
        let command = match which {
            key::ADD_ALARM => Command::AddAlarm(text(0)?, text(1)?),
            key::DELETE_ALARM => Command::DeleteAlarm(number(0)?),
            key::START_TIMER => Command::StartTimer(number(0)?),
            key::SHOW_MESSAGE => Command::Message(text(0)?),
            _ => {
                let reply = Writer::new().uint(1, call).text(3, "unknown action");
                return link.send(id::ACTION_REPLY, &reply.done());
            }
        };
        self.request(command, (call != 0).then_some(Call::Action(call)));
        Ok(())
    }

    fn progress(&mut self, link: &mut Secure, content: &[u8], now_ms: u64) -> Result<(), Close> {
        let (mut kind, mut data) = (0, Vec::new());
        for field in Fields::new(content) {
            match field? {
                (1, v) => kind = v.u32()?,
                (2, v) => {
                    let v = v.bytes()?;
                    let part =
                        |n| -> Result<&str, Close> { Ok(one(v, n)?.map(|v| v.text()).transpose()?.unwrap_or("")) };
                    data.push((part(1)?, part(2)?));
                }
                _ => {}
            }
        }
        if kind == 8 {
            // Spoken answers are ready. Home Assistant waits until they have been played, and nothing is.
            link.send(id::ANNOUNCE_DONE, &Writer::new().bool(1, true).done())?;
        }
        if self.voice == Voice::Idle {
            return Ok(());
        }
        let find = |name| data.iter().find(|d| d.0 == name).map_or("", |d| d.1).to_owned();
        match kind {
            0 => {
                self.voice = Voice::Idle;
                self.voice_event(VoiceEvent::Failed(find("message")));
            }
            2 => {
                self.voice = Voice::Idle;
                self.voice_event(VoiceEvent::Finished);
            }
            4 | 12 => {
                if self.voice == Voice::Streaming {
                    self.voice = Voice::Waiting(now_ms);
                    self.voice_event(VoiceEvent::HeardEnough);
                }
                if kind == 4 {
                    self.voice_event(VoiceEvent::Heard(find("text")));
                }
            }
            // The answer comes with the end of thinking, or, from older versions, only as text to speak.
            6 | 7 => {
                let answer = find(if kind == 6 { "speech" } else { "text" });
                if !answer.is_empty() && !std::mem::replace(&mut self.answered, true) {
                    self.voice_event(VoiceEvent::Answer(answer));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// The last value of a field, as the format asks for.
fn one(message: &[u8], number: u32) -> Result<Option<crate::wire::Value<'_>>, Close> {
    let mut found = None;
    for field in Fields::new(message) {
        let (n, value) = field?;
        if n == number {
            found = Some(value);
        }
    }
    Ok(found)
}

fn entity(message: &[u8], field: u32) -> Result<u32, Close> {
    Ok(one(message, field)?.ok_or(Close::Malformed)?.fixed32()?)
}

fn send_list(link: &mut Secure) -> Result<(), Close> {
    let named = |key, name| Writer::new().fixed32(2, key).text(3, name);
    let icon = |key, name, icon| named(key, name).text(5, icon);
    let number = |key, name, i, max| icon(key, name, i).float(7, max).float(8, 1.0);
    let messages = [
        (id::LIST_NUMBER, number(key::VOLUME, "Volume", "mdi:volume-high", 100.0).text(11, "%").uint(12, 2)),
        (
            id::LIST_NUMBER,
            number(key::BRIGHTNESS, "Brightness (0 = automatic)", "mdi:brightness-6", 255.0)
                .uint(10, CONFIG)
                .uint(12, 2),
        ),
        (id::LIST_SWITCH, icon(key::TWELVE_HOURS, "12-hour clock", "mdi:clock-outline").uint(8, CONFIG)),
        (id::LIST_BINARY_SENSOR, named(key::MUTED, "Microphone muted").text(8, "mdi:microphone-off")),
        (id::LIST_BINARY_SENSOR, named(key::RINGING, "Ringing").text(8, "mdi:alarm-bell")),
        (id::LIST_SENSOR, named(key::LIGHT, "Room light").text(6, "lx").text(9, "illuminance").uint(10, 1)),
        (id::LIST_TEXT_SENSOR, icon(key::NEXT_ALARM, "Next alarm", "mdi:alarm")),
        (id::LIST_TEXT_SENSOR, icon(key::ALARMS, "Alarms", "mdi:alarm-multiple")),
        (id::LIST_TEXT_SENSOR, icon(key::TIME, "Time status", "mdi:clock-check").uint(7, DIAGNOSTIC)),
        (id::LIST_BUTTON, icon(key::STOP, "Stop ringing", "mdi:alarm-off")),
        (id::LIST_ACTION, action(key::ADD_ALARM, "add_alarm", &[("time", TEXT), ("days", TEXT)])),
        (id::LIST_ACTION, action(key::DELETE_ALARM, "delete_alarm", &[("number", INT)])),
        (id::LIST_ACTION, action(key::START_TIMER, "start_timer", &[("seconds", INT)])),
        (id::LIST_ACTION, action(key::SHOW_MESSAGE, "show_message", &[("message", TEXT)])),
        (id::LIST_DONE, Writer::new()),
    ];
    messages.into_iter().try_for_each(|(kind, m)| link.send(kind, &m.done()))
}

fn action(key: u32, name: &str, args: &[(&str, u32)]) -> Writer {
    let start = Writer::new().text(1, name).fixed32(2, key);
    args.iter()
        .fold(start, |w, (name, kind)| w.bytes(3, &Writer::new().text(1, name).uint(2, *kind).done()))
        .uint(4, STATUS_ONLY)
}

fn send_states(link: &mut Secure, old: Option<&Snapshot>, new: &Snapshot) -> Result<(), Close> {
    // Whether a value is new or changed.
    macro_rules! changed {
        ($field:ident) => {
            old.is_none_or(|o| o.$field != new.$field)
        };
    }
    let state = |key| Writer::new().fixed32(1, key);
    let mut send = |kind, message: Writer| link.send(kind, &message.done());
    if changed!(volume) {
        send(id::STATE_NUMBER, state(key::VOLUME).float(2, new.volume.into()))?;
    }
    if changed!(brightness) {
        send(id::STATE_NUMBER, state(key::BRIGHTNESS).float(2, new.brightness.into()))?;
    }
    if changed!(twelve_hours) {
        send(id::STATE_SWITCH, state(key::TWELVE_HOURS).bool(2, new.twelve_hours))?;
    }
    if changed!(mic) {
        // An unreadable mute is reported as missing, never as "not muted".
        let message = state(key::MUTED).bool(2, new.mic == MicState::Muted).bool(3, new.mic == MicState::Unknown);
        send(id::STATE_BINARY_SENSOR, message)?;
    }
    if changed!(ringing) {
        send(id::STATE_BINARY_SENSOR, state(key::RINGING).bool(2, new.ringing))?;
    }
    if changed!(lux) {
        send(id::STATE_SENSOR, state(key::LIGHT).float(2, new.lux.unwrap_or(0.0)).bool(3, new.lux.is_none()))?;
    }
    if changed!(next_alarm) {
        send(id::STATE_TEXT_SENSOR, state(key::NEXT_ALARM).text(2, &new.next_alarm))?;
    }
    if changed!(alarms) {
        send(id::STATE_TEXT_SENSOR, state(key::ALARMS).text(2, &new.alarms))?;
    }
    if changed!(time) {
        send(id::STATE_TEXT_SENSOR, state(key::TIME).text(2, new.time))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mic::{BLOCK, MicGate};
    use crate::secure::client::Client;
    use e5_hal::mock::MockControls;

    fn identity() -> Identity {
        Identity {
            name: "clock".into(),
            friendly_name: "Clock".into(),
            mac: "02:00:00:00:00:01".into(),
            version: "0.1.0".into(),
        }
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            volume: 30,
            brightness: 0,
            twelve_hours: false,
            mic: MicState::Live,
            lux: Some(100.0),
            ringing: false,
            next_alarm: "none".into(),
            alarms: "none".into(),
            time: "synced",
            wake: None,
        }
    }

    /// A joined session and its client. The first time request has been taken.
    fn joined() -> (Session, Client) {
        let (mut s, mut c) = authenticated();
        s.receive(&c.send(id::HELLO, Writer::new().text(1, "test").uint(2, 1)), 0).unwrap();
        s.tick(0).unwrap();
        let kinds: Vec<_> = c.receive(&s.take_output()).iter().map(|m| m.0).collect();
        assert_eq!(kinds, [id::HELLO_REPLY, id::TIME]);
        (s, c)
    }

    fn authenticated() -> (Session, Client) {
        let key = LinkKey::generate().unwrap();
        let (mut c, start) = Client::new(&key);
        let mut s = Session::new(identity(), key, 0);
        s.receive(&start, 0).unwrap();
        c.receive(&s.take_output());
        (s, c)
    }

    fn commands(s: &mut Session) -> Vec<Command> {
        s.take_requests().into_iter().map(|r| r.command).collect()
    }

    #[test]
    fn nothing_before_the_hello() {
        for kind in [id::INFO, id::LIST, id::SUBSCRIBE_STATES, id::RUN_ACTION, id::VOICE_SUBSCRIBE, 999] {
            let (mut s, mut c) = authenticated();
            assert_eq!(s.receive(&c.send(kind, Writer::new()), 0), Err(Close::Malformed));
            assert!(s.take_requests().is_empty() && s.take_output().is_empty());
        }
    }

    #[test]
    fn states_are_sent_once_and_then_only_changes() {
        let (mut s, mut c) = joined();
        let mut now = snapshot();
        s.update(&now).unwrap();
        assert!(s.take_output().is_empty(), "not asked yet");
        s.receive(&c.send(id::SUBSCRIBE_STATES, Writer::new()), 0).unwrap();
        s.update(&now).unwrap();
        assert_eq!(c.receive(&s.take_output()).len(), 9);
        s.update(&now).unwrap();
        assert!(s.take_output().is_empty());
        now.mic = MicState::Unknown;
        s.update(&now).unwrap();
        let expected = Writer::new().fixed32(1, key::MUTED).bool(3, true).done();
        assert_eq!(c.receive(&s.take_output()), [(id::STATE_BINARY_SENSOR, expected)], "reported as missing");
    }

    #[test]
    fn numbers_out_of_range_are_refused() {
        let (mut s, mut c) = joined();
        s.receive(&c.send(id::SUBSCRIBE_STATES, Writer::new()), 0).unwrap();
        s.update(&snapshot()).unwrap();
        s.take_output();
        let set = |v: f32| Writer::new().fixed32(1, key::VOLUME).fixed32(2, v.to_bits());
        s.receive(&c.send(id::COMMAND_NUMBER, set(55.4)), 0).unwrap();
        assert_eq!(commands(&mut s), [Command::Volume(55)]);
        for bad in [-1.0, 101.0, 1e30] {
            s.receive(&c.send(id::COMMAND_NUMBER, set(bad)), 0).unwrap();
            assert!(commands(&mut s).is_empty());
            s.update(&snapshot()).unwrap();
            assert!(!s.take_output().is_empty(), "the real value is sent again");
        }
        assert_eq!(s.receive(&c.send(id::COMMAND_NUMBER, set(f32::NAN)), 0), Err(Close::Malformed));
    }

    #[test]
    fn actions_are_answered() {
        let (mut s, mut c) = joined();
        let arg = |text: &str| Writer::new().text(4, text).done();
        let run = Writer::new().fixed32(1, key::ADD_ALARM).bytes(2, &arg("07:30")).bytes(2, &arg("daily")).uint(3, 9);
        s.receive(&c.send(id::RUN_ACTION, run), 0).unwrap();
        let command = Command::AddAlarm("07:30".into(), "daily".into());
        assert_eq!(s.take_requests(), [Request { command, call: Some(Call::Action(9)) }]);
        s.take_output();
        s.answer(Call::Action(9), &Err("no room".into())).unwrap();
        let reply = Writer::new().uint(1, 9).text(3, "no room").done();
        assert_eq!(c.receive(&s.take_output()), [(id::ACTION_REPLY, reply)]);
        s.receive(&c.send(id::RUN_ACTION, Writer::new().fixed32(1, 5555).uint(3, 10)), 0).unwrap();
        assert!(s.take_requests().is_empty());
        assert_eq!(c.receive(&s.take_output()).len(), 1);
    }

    #[test]
    fn time_is_taken_only_when_asked_for() {
        let (mut s, mut c) = joined();
        let time = || Writer::new().fixed32(1, 1_800_000_000);
        s.receive(&c.send(id::TIME_REPLY, time()), 0).unwrap();
        s.receive(&c.send(id::TIME_REPLY, time()), 0).unwrap();
        assert_eq!(commands(&mut s), [Command::Time(1_800_000_000)]);
    }

    #[test]
    fn the_key_cannot_be_changed_over_the_network() {
        let (mut s, mut c) = joined();
        s.receive(&c.send(id::SET_KEY, Writer::new().bytes(1, &[9; 32])), 0).unwrap();
        assert_eq!(c.receive(&s.take_output()), [(id::SET_KEY_REPLY, vec![])]);
        assert!(s.take_requests().is_empty());
    }

    #[test]
    fn slow_and_silent_peers_are_dropped() {
        let mut s = Session::new(identity(), LinkKey::generate().unwrap(), 0);
        for t in 1..10 {
            // One byte a second never completes the hello.
            s.receive(&[[1], [0], [90], [0]][t.min(4) - 1], t as u64 * 1000).unwrap();
            assert_eq!(s.tick(t as u64 * 1000), Ok(()));
        }
        assert_eq!(s.tick(10_000), Err(Close::TimedOut));

        let (mut s, mut c) = joined();
        s.tick(60_000).unwrap();
        s.tick(61_000).unwrap();
        assert_eq!(c.receive(&s.take_output()), [(id::PING, vec![])], "one ping");
        s.receive(&c.send(id::PING_REPLY, Writer::new()), 70_000).unwrap();
        assert_eq!(s.tick(159_999), Ok(()));
        assert_eq!(s.tick(160_000), Err(Close::TimedOut));
    }

    #[test]
    fn voice_runs_only_when_started_here() {
        let (mut s, mut c) = joined();
        let mut controls = MockControls::default();
        let mut gate = MicGate::default();
        gate.open_by_person(&mut controls).unwrap();
        let audio = gate.pass(&mut controls, &[256; BLOCK]).unwrap();

        assert_eq!(s.start_voice(None, 0), Ok(false), "nobody listens");
        // Unencrypted audio is not accepted as an alternative.
        s.receive(&c.send(id::VOICE_SUBSCRIBE, Writer::new().bool(1, true)), 0).unwrap();
        assert_eq!(s.start_voice(None, 0), Ok(false));
        s.receive(&c.send(id::VOICE_SUBSCRIBE, Writer::new().bool(1, true).uint(2, 4)), 0).unwrap();

        // Whatever Home Assistant sends, no audio leaves before the clock itself has started.
        for kind in [id::VOICE_START, id::VOICE_START_REPLY, id::VOICE_EVENT] {
            s.receive(&c.send(kind, Writer::new().uint(1, 1).bool(4, true)), 0).unwrap();
            s.audio(&audio).unwrap();
        }
        assert!(s.take_output().is_empty() && s.take_requests().is_empty());

        assert_eq!(s.start_voice(None, 0), Ok(true));
        assert_eq!(s.start_voice(None, 0), Ok(false), "one at a time");
        s.audio(&audio).unwrap();
        assert_eq!(c.receive(&s.take_output()).len(), 1, "no audio before Home Assistant is ready");
        s.receive(&c.send(id::VOICE_START_REPLY, Writer::new()), 0).unwrap();
        s.audio(&audio).unwrap();
        let sent = c.receive(&s.take_output());
        assert_eq!((sent[0].0, sent[0].1.len()), (id::VOICE_AUDIO, 3 + 512));

        let event = |kind, text: &str| {
            let data = Writer::new().text(1, "text").text(2, text).done();
            Writer::new().uint(1, kind).bytes(2, &data)
        };
        s.receive(&c.send(id::VOICE_EVENT, event(4, "what time is it")), 0).unwrap();
        s.audio(&audio).unwrap();
        assert!(s.take_output().is_empty(), "no audio after it heard enough");
        s.receive(&c.send(id::VOICE_EVENT, event(7, "half past nine")), 0).unwrap();
        s.receive(&c.send(id::VOICE_EVENT, event(2, "")), 0).unwrap();
        s.receive(&c.send(id::VOICE_EVENT, event(7, "too late")), 0).unwrap();
        let expected = [
            VoiceEvent::Ready,
            VoiceEvent::HeardEnough,
            VoiceEvent::Heard("what time is it".into()),
            VoiceEvent::Answer("half past nine".into()),
            VoiceEvent::Finished,
        ];
        assert_eq!(commands(&mut s), expected.map(Command::Voice));
    }

    #[test]
    fn the_answer_is_shown_once_with_or_without_speech_output() {
        let event = |kind, name: &str, text: &str| {
            let data = Writer::new().text(1, name).text(2, text).done();
            Writer::new().uint(1, kind).bytes(2, &data)
        };
        for (events, expected) in [
            (vec![event(6, "speech", "done"), event(7, "text", "done")], vec!["done"]),
            (vec![event(6, "speech", "done")], vec!["done"]),
            (vec![event(6, "speech", ""), event(7, "text", "done")], vec!["done"]),
            (vec![event(6, "speech", "")], vec![]),
        ] {
            let (mut s, mut c) = joined();
            s.receive(&c.send(id::VOICE_SUBSCRIBE, Writer::new().bool(1, true).uint(2, 4)), 0).unwrap();
            s.start_voice(Some("Hello Clock"), 0).unwrap();
            let sent = c.receive(&s.take_output());
            assert_eq!(sent[0].1, Writer::new().bool(1, true).uint(3, 1).text(5, "Hello Clock").done());
            events.into_iter().for_each(|e| s.receive(&c.send(id::VOICE_EVENT, e), 0).unwrap());
            let answers = expected.into_iter().map(|a| Command::Voice(VoiceEvent::Answer(a.into())));
            assert_eq!(commands(&mut s), answers.collect::<Vec<_>>());
            assert!(s.take_output().is_empty());
            s.receive(&c.send(id::VOICE_EVENT, event(8, "url", "http://x")), 0).unwrap();
            assert_eq!(c.receive(&s.take_output()), [(id::ANNOUNCE_DONE, vec![8, 1])], "nothing to wait for");
        }
    }

    #[test]
    fn the_wake_word_can_be_switched_off_but_not_on_from_outside() {
        let (mut s, mut c) = joined();
        s.receive(&c.send(id::VOICE_CONFIG, Writer::new()), 0).unwrap();
        assert_eq!(c.receive(&s.take_output()), [(id::VOICE_CONFIG_REPLY, vec![])], "no detector");
        for on in [false, true] {
            let wake = Wake { phrase: "Hello Clock".into(), languages: vec!["en".into()], on };
            s.update(&Snapshot { wake: Some(wake), ..snapshot() }).unwrap();
            s.receive(&c.send(id::VOICE_CONFIG, Writer::new()), 0).unwrap();
            let word = Writer::new().text(1, WAKE_ID).text(2, "Hello Clock").text(3, "en").done();
            let expected = Writer::new().bytes(1, &word).text(2, if on { WAKE_ID } else { "" }).uint(3, 1).done();
            assert_eq!(c.receive(&s.take_output()), [(id::VOICE_CONFIG_REPLY, expected)]);
        }
        s.receive(&c.send(id::VOICE_SET_CONFIG, Writer::new().text(1, WAKE_ID)), 0).unwrap();
        assert!(commands(&mut s).is_empty());
        s.receive(&c.send(id::VOICE_SET_CONFIG, Writer::new().text(1, "other")), 0).unwrap();
        s.receive(&c.send(id::VOICE_SET_CONFIG, Writer::new()), 0).unwrap();
        assert_eq!(commands(&mut s), [Command::WakeWordOff, Command::WakeWordOff]);
    }

    #[test]
    fn announcements_become_text_and_never_open_the_microphone() {
        let (mut s, mut c) = joined();
        s.receive(&c.send(id::ANNOUNCE, Writer::new().text(1, "http://x").text(2, "Dinner").bool(4, true)), 0).unwrap();
        let request = Request { command: Command::Message("Dinner".into()), call: Some(Call::Announcement) };
        assert_eq!(s.take_requests(), [request]);
        s.answer(Call::Announcement, &Ok(())).unwrap();
        assert_eq!(c.receive(&s.take_output()), [(id::ANNOUNCE_DONE, vec![8, 1])]);
    }

    #[test]
    fn voice_gives_up_without_an_answer() {
        let (mut s, mut c) = joined();
        s.receive(&c.send(id::VOICE_SUBSCRIBE, Writer::new().bool(1, true).uint(2, 4)), 0).unwrap();
        s.start_voice(None, 0).unwrap();
        s.tick(4999).unwrap();
        assert!(s.take_requests().is_empty());
        s.tick(5000).unwrap();
        assert_eq!(commands(&mut s), [Command::Voice(VoiceEvent::Failed("no answer".into()))]);
        assert_eq!(s.start_voice(None, 5000), Ok(true), "it can be tried again");
    }

    #[test]
    fn random_messages_never_panic() {
        let kinds: Vec<u16> = (0..135).collect();
        let mut r = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r >> 20
        };
        let valid = Writer::new().fixed32(1, 101).bytes(2, &Writer::new().text(4, "07:30").done()).uint(3, 1).done();
        let (mut refused, mut accepted) = (0, 0);
        let (mut s, mut c) = joined();
        for _ in 0..30_000 {
            let kind = kinds[random() as usize % kinds.len()];
            let mut content = if random() % 2 == 0 { valid.clone() } else { vec![0; random() as usize % 40] };
            for _ in 0..random() % 4 {
                if !content.is_empty() {
                    let at = random() as usize % content.len();
                    content[at] = random() as u8;
                }
            }
            match s.receive(&c.seal(kind, &content), 0) {
                Ok(()) => accepted += 1,
                Err(_) => {
                    refused += 1;
                    (s, c) = joined();
                }
            }
            s.update(&snapshot()).unwrap();
            assert!(s.take_requests().len() <= 2);
            s.take_output();
        }
        assert!(refused > 1000 && accepted > 1000, "{refused} {accepted}");
    }

    #[test]
    fn random_bytes_before_authentication_never_panic() {
        let mut r = 77u64;
        for _ in 0..20_000 {
            let (_, mut bytes) = Client::new(&LinkKey::parse(&("B".to_owned() + &"A".repeat(42) + "=")).unwrap());
            for _ in 0..3 {
                r = r.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let at = (r >> 33) as usize % bytes.len();
                bytes[at] = (r >> 50) as u8;
            }
            let mut s = Session::new(identity(), LinkKey::parse(&("C".to_owned() + &"A".repeat(42) + "=")).unwrap(), 0);
            let _ = s.receive(&bytes, 0);
            assert!(!s.is_joined() && s.take_requests().is_empty());
            assert!(s.take_output().len() < 80);
        }
    }
}
