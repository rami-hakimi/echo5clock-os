//! Encrypted framing: `Noise_NNpsk0_25519_ChaChaPoly_SHA256`, as the ESPHome native API uses it.
//!
//! Each frame is `01`, a two-byte length and the content. Until the other side has proved that it knows
//! the key, only very short frames are accepted.

use snow::{Builder, HandshakeState, TransportState};

use crate::LinkKey;

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"NoiseAPIInit";
const MARK: u8 = 1;
/// Longest frame before authentication.
const MAX_EARLY: usize = 128;
/// Longest frame afterwards. Everything Home Assistant needs to send the clock is far shorter.
const MAX_FRAME: usize = 16 * 1024;
const TAG: usize = 16;

/// Why the connection has to close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Close {
    /// The other side did not use encryption.
    NotEncrypted,
    /// The other side does not have the key, or something changed the data on the way.
    WrongKey,
    /// A frame is longer than allowed.
    TooLong,
    /// The content is not valid.
    Malformed,
    /// Nothing useful arrived in time.
    TimedOut,
    /// The other side said goodbye.
    Finished,
    /// The connection cannot send any more.
    Broken,
}

enum State {
    Hello,
    Handshake(Box<HandshakeState>),
    Ready(Box<TransportState>),
    Closed,
}

/// One side of an encrypted connection, without the network.
pub struct Secure {
    state: State,
    key: LinkKey,
    name: String,
    input: Vec<u8>,
    output: Vec<u8>,
}

impl Secure {
    /// Waits for a client. `name` is sent before authentication, so it must not be private.
    pub fn new(key: LinkKey, name: &str) -> Self {
        Self { state: State::Hello, key, name: name.replace('\0', ""), input: Vec::new(), output: Vec::new() }
    }

    /// Whether the other side has proved that it knows the key.
    pub fn is_ready(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }

    /// Bytes to send.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }

    /// Takes received bytes and hands each complete message to `handle` as its type and content.
    ///
    /// After an error nothing more is read; output may still hold a last message for the other side.
    pub fn receive(
        &mut self,
        bytes: &[u8],
        mut handle: impl FnMut(&mut Self, u16, &[u8]) -> Result<(), Close>,
    ) -> Result<(), Close> {
        self.input.extend_from_slice(bytes);
        let mut at = 0;
        let result = loop {
            match self.next_frame(at) {
                Ok(Some(end)) => {
                    let frame = self.input[at + 3..end].to_vec();
                    at = end;
                    if let Err(e) = self.frame(&frame, &mut handle) {
                        break Err(e);
                    }
                }
                Ok(None) => break Ok(()),
                Err(e) => break Err(e),
            }
        };
        self.input.drain(..at);
        if result == Err(Close::NotEncrypted) && matches!(self.state, State::Hello) {
            // Home Assistant tries without encryption first. A frame of the encrypted kind tells it to ask for
            // the key; without one it reports that the device cannot be reached.
            self.send_frame(b"\x01Encryption required");
        }
        if result.is_err() {
            self.state = State::Closed;
            self.input = Vec::new();
        }
        result
    }

    fn next_frame(&self, at: usize) -> Result<Option<usize>, Close> {
        let limit = match self.state {
            State::Ready(_) => MAX_FRAME,
            State::Closed => return Err(Close::Finished),
            _ => MAX_EARLY,
        };
        let Some(&mark) = self.input.get(at) else { return Ok(None) };
        if mark != MARK {
            return Err(Close::NotEncrypted);
        }
        let Some(size) = self.input.get(at + 1..at + 3) else { return Ok(None) };
        let size = usize::from(u16::from_be_bytes([size[0], size[1]]));
        if size > limit {
            return Err(Close::TooLong);
        }
        let end = at + 3 + size;
        Ok((self.input.len() >= end).then_some(end))
    }

    fn frame(
        &mut self,
        frame: &[u8],
        handle: &mut impl FnMut(&mut Self, u16, &[u8]) -> Result<(), Close>,
    ) -> Result<(), Close> {
        match &mut self.state {
            State::Hello => {
                // The hello counts towards the handshake, so changing it on the way makes the handshake fail.
                let prologue = [PROLOGUE, &(frame.len() as u16).to_be_bytes(), frame].concat();
                let pattern = PATTERN.parse().map_err(|_| Close::Broken)?;
                let handshake = Builder::new(pattern)
                    .psk(0, self.key.raw())
                    .and_then(|b| b.prologue(&prologue))
                    .and_then(Builder::build_responder)
                    .map_err(|_| Close::Broken)?;
                self.state = State::Handshake(Box::new(handshake));
                let hello = [&[1], self.name.as_bytes(), &[0]].concat();
                self.send_frame(&hello);
                Ok(())
            }
            State::Handshake(handshake) => {
                let mut scratch = [0; MAX_EARLY];
                let read = match frame {
                    [0, message @ ..] => handshake.read_message(message, &mut scratch).ok(),
                    _ => return Err(Close::Malformed),
                };
                if read.is_none() {
                    // Clients look for exactly this text to ask their user for the right key.
                    self.send_frame(b"\x01Handshake MAC failure");
                    return Err(Close::WrongKey);
                }
                let length = handshake.write_message(&[], &mut scratch).map_err(|_| Close::Broken)?;
                let State::Handshake(handshake) = std::mem::replace(&mut self.state, State::Closed) else {
                    return Err(Close::Broken);
                };
                self.send_frame(&[&[0], &scratch[..length]].concat());
                self.state = State::Ready(Box::new(handshake.into_transport_mode().map_err(|_| Close::Broken)?));
                Ok(())
            }
            State::Ready(transport) => {
                let mut plain = vec![0; frame.len()];
                let length = transport.read_message(frame, &mut plain).map_err(|_| Close::WrongKey)?;
                let [t1, t2, s1, s2, content @ ..] = &plain[..length] else { return Err(Close::Malformed) };
                // Some clients pad messages, so there may be more bytes than the message needs.
                let content = content.get(..usize::from(u16::from_be_bytes([*s1, *s2]))).ok_or(Close::Malformed)?;
                handle(self, u16::from_be_bytes([*t1, *t2]), content)
            }
            State::Closed => Err(Close::Finished),
        }
    }

    fn send_frame(&mut self, content: &[u8]) {
        self.output.push(MARK);
        self.output.extend((content.len() as u16).to_be_bytes());
        self.output.extend(content);
    }

    /// Encrypts a message for sending. Nothing can be sent before the handshake is complete.
    pub fn send(&mut self, kind: u16, content: &[u8]) -> Result<(), Close> {
        let State::Ready(transport) = &mut self.state else { return Err(Close::Broken) };
        let length = u16::try_from(content.len()).ok().filter(|n| usize::from(*n) + 4 + TAG <= MAX_FRAME);
        let length = length.ok_or(Close::TooLong)?;
        let plain = [&kind.to_be_bytes(), &length.to_be_bytes(), content].concat();
        let mut sealed = vec![0; plain.len() + TAG];
        let n = transport.write_message(&plain, &mut sealed).map_err(|_| Close::Broken)?;
        self.send_frame(&sealed[..n]);
        Ok(())
    }
}

/// The client's side, for tests.
#[cfg(test)]
pub(crate) mod client {
    use super::*;
    use crate::wire::Writer;

    pub(crate) struct Client {
        handshake: Option<HandshakeState>,
        transport: Option<TransportState>,
        input: Vec<u8>,
    }

    pub(crate) fn framed(content: &[u8]) -> Vec<u8> {
        [&[MARK][..], &(content.len() as u16).to_be_bytes(), content].concat()
    }

    impl Client {
        /// Returns the client and the bytes that open the connection.
        pub(crate) fn new(key: &LinkKey) -> (Self, Vec<u8>) {
            let mut handshake = Builder::new(PATTERN.parse().unwrap())
                .psk(0, key.raw())
                .unwrap()
                .prologue(b"NoiseAPIInit\0\0")
                .unwrap()
                .build_initiator()
                .unwrap();
            let mut message = [0; 128];
            let n = handshake.write_message(&[], &mut message).unwrap();
            let start = [framed(&[]), framed(&[&[0], &message[..n]].concat())].concat();
            (Self { handshake: Some(handshake), transport: None, input: Vec::new() }, start)
        }

        pub(crate) fn is_ready(&self) -> bool {
            self.transport.is_some()
        }

        /// Takes the server's bytes and returns the messages in them.
        pub(crate) fn receive(&mut self, bytes: &[u8]) -> Vec<(u16, Vec<u8>)> {
            self.input.extend(bytes);
            let mut out = Vec::new();
            while self.input.len() >= 3 {
                let end = 3 + usize::from(u16::from_be_bytes([self.input[1], self.input[2]]));
                if self.input.len() < end {
                    break;
                }
                let frame: Vec<u8> = self.input.drain(..end).skip(3).collect();
                let mut plain = vec![0; frame.len()];
                if let Some(t) = &mut self.transport {
                    let n = t.read_message(&frame, &mut plain).unwrap();
                    out.push((u16::from_be_bytes([plain[0], plain[1]]), plain[4..n].to_vec()));
                } else if frame[0] == 0 {
                    let mut h = self.handshake.take().unwrap();
                    h.read_message(&frame[1..], &mut plain).unwrap();
                    self.transport = Some(h.into_transport_mode().unwrap());
                }
            }
            out
        }

        pub(crate) fn seal(&mut self, kind: u16, content: &[u8]) -> Vec<u8> {
            self.seal_raw(&[&kind.to_be_bytes(), &(content.len() as u16).to_be_bytes(), content].concat())
        }

        pub(crate) fn seal_raw(&mut self, plain: &[u8]) -> Vec<u8> {
            let mut sealed = vec![0; plain.len() + TAG];
            let n = self.transport.as_mut().unwrap().write_message(plain, &mut sealed).unwrap();
            framed(&sealed[..n])
        }

        pub(crate) fn send(&mut self, kind: u16, message: Writer) -> Vec<u8> {
            self.seal(kind, &message.done())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::client::{Client, framed};
    use super::*;

    fn joined() -> (Secure, Client) {
        let key = LinkKey::generate().unwrap();
        let (mut client, start) = Client::new(&key);
        let mut server = Secure::new(key, "clock");
        server.receive(&start, |_, _, _| Ok(())).unwrap();
        client.receive(&server.take_output());
        assert!(server.is_ready());
        (server, client)
    }

    #[test]
    fn messages_both_ways_in_any_pieces() {
        let (mut server, mut client) = joined();
        let bytes = [client.seal(7, b"abc"), client.seal(300, b"")].concat();
        let mut got = Vec::new();
        for byte in bytes {
            server
                .receive(&[byte], |s, kind, content| {
                    got.push((kind, content.to_vec()));
                    s.send(8, content)
                })
                .unwrap();
        }
        assert_eq!(got, [(7, b"abc".to_vec()), (300, vec![])]);
        assert_eq!(client.receive(&server.take_output()), [(8, b"abc".to_vec()), (8, vec![])]);
    }

    #[test]
    fn no_plaintext_and_no_wrong_key() {
        let mut server = Secure::new(LinkKey::generate().unwrap(), "clock");
        assert_eq!(server.receive(&[0, 1, 1], |_, _, _| panic!()), Err(Close::NotEncrypted));
        assert_eq!(server.take_output(), framed(b"\x01Encryption required"), "nothing about the device");
        assert_eq!(server.receive(&[1, 0, 0], |_, _, _| panic!()), Err(Close::Finished), "stays closed");

        let (_, start) = Client::new(&LinkKey::generate().unwrap());
        let mut server = Secure::new(LinkKey::generate().unwrap(), "clock");
        assert_eq!(server.receive(&start, |_, _, _| panic!()), Err(Close::WrongKey));
        assert!(server.take_output().ends_with(b"\x01Handshake MAC failure"));
        assert_eq!(server.send(1, b"secret"), Err(Close::Broken), "nothing is sent without a handshake");
        assert_eq!(server.take_output(), []);
    }

    #[test]
    fn long_frames_are_refused_before_they_arrive() {
        let mut server = Secure::new(LinkKey::generate().unwrap(), "clock");
        assert_eq!(server.receive(&[1, 0, 129], |_, _, _| panic!()), Err(Close::TooLong));
        let (mut server, _) = joined();
        assert_eq!(server.receive(&[1, 0xff, 0xff], |_, _, _| panic!()), Err(Close::TooLong));
    }

    #[test]
    fn changed_repeated_or_reordered_frames_are_refused() {
        for case in 0..4 {
            let (mut server, mut client) = joined();
            let (a, b) = (client.seal(1, b"one"), client.seal(1, b"two"));
            let mut changed = a.clone();
            *changed.last_mut().unwrap() ^= 1;
            let bytes = match case {
                0 => changed,
                1 => [a.clone(), a].concat(),
                2 => [b, a].concat(),
                _ => framed(b"short"),
            };
            let mut seen = 0;
            let result = server.receive(&bytes, |_, _, _| {
                seen += 1;
                Ok(())
            });
            assert_eq!((result, seen), (Err(Close::WrongKey), usize::from(case == 1)), "case {case}");
        }
    }

    #[test]
    fn inner_lengths_are_checked() {
        for plain in [&[][..], &[0, 1, 0], &[0, 1, 0, 5, 1]] {
            let (mut server, mut client) = joined();
            let bytes = client.seal_raw(plain);
            assert_eq!(server.receive(&bytes, |_, _, _| panic!()), Err(Close::Malformed));
        }
    }
}
