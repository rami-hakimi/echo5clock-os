//! Lets Home Assistant find the clock by itself, with multicast DNS (RFC 6762) and service discovery (RFC 6763).
//!
//! [`Responder`] holds the rules and does no input or output. [`Announcer`] runs it on one network interface.
//! IPv4 only, and the network part is for Linux only. What it tells everyone on the local network: name, address,
//! port, hardware address and version.
//!
//! Multicast DNS has no proof of who is speaking. A device on the same network can disturb it, but it cannot do
//! more than that: Home Assistant and the clock recognise each other by their key.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;

/// Port and group of multicast DNS.
pub const PORT: u16 = 5353;
/// Everyone on the network who listens.
pub const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

const LONG_TTL: u32 = 4500;
const SHORT_TTL: u32 = 120;
const LEGACY_TTL: u32 = 10;
const PROBE_MS: u64 = 250;
const MOST_ITEMS: usize = 64;
/// Bit that marks a record as the only one, and a question as "answer me directly".
const TOP_BIT: u16 = 0x8000;

mod kind {
    pub const A: u16 = 1;
    pub const PTR: u16 = 12;
    pub const TXT: u16 = 16;
    pub const SRV: u16 = 33;
    pub const ANY: u16 = 255;
}

/// What to announce.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    /// Kind of service, for example `_esphomelib._tcp`.
    pub kind: String,
    /// Name of this device: small letters, digits and hyphens.
    pub name: String,
    /// Address on the network it is announced to.
    pub address: Ipv4Addr,
    /// How many leading bits of the address are the network's.
    pub prefix: u8,
    /// Port of the service.
    pub port: u16,
    /// Facts about it.
    pub facts: Vec<(String, String)>,
}

impl Service {
    fn is_neighbour(&self, other: Ipv4Addr) -> bool {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix.min(32))).unwrap_or(0);
        u32::from(self.address) & mask == u32::from(other) & mask
    }
}

/// A name as its parts, in small letters.
type Name = Vec<Vec<u8>>;

fn name(parts: &[&str]) -> Name {
    parts.iter().flat_map(|p| p.split('.')).map(|p| p.to_ascii_lowercase().into_bytes()).collect()
}

/// Reads a message. Anything wrong ends reading.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let part = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(part)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    fn name(&mut self) -> Option<Name> {
        let (mut parts, mut length) = (Name::new(), 0);
        // Reading may jump back; the place after the name is where the first jump was.
        let (mut at, mut after) = (self.at, None);
        loop {
            let first = usize::from(*self.data.get(at)?);
            match first {
                0 => {
                    self.at = after.unwrap_or(at + 1);
                    return Some(parts);
                }
                1..=63 => {
                    length += first + 1;
                    if length > 254 {
                        return None;
                    }
                    parts.push(self.data.get(at + 1..at + 1 + first)?.to_ascii_lowercase());
                    at += 1 + first;
                }
                0xc0.. => {
                    let to = (first & 0x3f) << 8 | usize::from(*self.data.get(at + 1)?);
                    after.get_or_insert(at + 2);
                    // Only backwards, so it always ends.
                    if to >= at {
                        return None;
                    }
                    at = to;
                }
                _ => return None,
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Question {
    name: Name,
    kind: u16,
    direct: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    name: Name,
    kind: u16,
    only: bool,
    ttl: u32,
    data: Data,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Data {
    Name(Name),
    Service(u16, Name),
    Raw(Vec<u8>),
}

struct Message {
    id: u16,
    reply: bool,
    questions: Vec<Question>,
    answers: Vec<Record>,
}

fn read(data: &[u8]) -> Option<Message> {
    let mut r = Reader { data, at: 0 };
    let (id, flags) = (r.u16()?, r.u16()?);
    let counts = [r.u16()?, r.u16()?, r.u16()?, r.u16()?].map(usize::from);
    // Only standard queries and replies without errors count.
    if flags & 0x780f != 0 || counts.iter().any(|c| *c > MOST_ITEMS) {
        return None;
    }
    let mut message = Message { id, reply: flags & TOP_BIT != 0, questions: Vec::new(), answers: Vec::new() };
    for _ in 0..counts[0] {
        let (name, kind, class) = (r.name()?, r.u16()?, r.u16()?);
        if matches!(class & !TOP_BIT, 1 | 255) {
            message.questions.push(Question { name, kind, direct: class & TOP_BIT != 0 });
        }
    }
    // In a reply, records of every part count. In a query, only the first part: what the asker already knows.
    let count = if message.reply { counts[1..].iter().sum() } else { counts[1] };
    for _ in 0..count {
        let (name, kind, class) = (r.name()?, r.u16()?, r.u16()?);
        let ttl = r.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))?;
        let length = usize::from(r.u16()?);
        let start = r.at;
        let raw = r.take(length)?;
        let mut inner = Reader { data: &data[..r.at], at: start };
        let content = match kind {
            kind::PTR => Data::Name(inner.name()?),
            kind::SRV => {
                inner.take(4)?;
                Data::Service(inner.u16()?, inner.name()?)
            }
            _ => Data::Raw(raw.to_vec()),
        };
        if class & !TOP_BIT == 1 {
            message.answers.push(Record { name, kind, only: class & TOP_BIT != 0, ttl, data: content });
        }
    }
    Some(message)
}

fn write_name(out: &mut Vec<u8>, name: &Name) {
    for part in name {
        out.push(part.len() as u8);
        out.extend(part);
    }
    out.push(0);
}

/// Names are written in full: the messages are small, and nothing can go wrong with references.
fn write(id: u16, questions: &[Question], answers: &[&Record], claims: &[&Record], legacy: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let flags = if answers.is_empty() { 0 } else { 0x8400u16 };
    for v in [id, flags, questions.len() as u16, answers.len() as u16, claims.len() as u16, 0] {
        out.extend(v.to_be_bytes());
    }
    for q in questions {
        write_name(&mut out, &q.name);
        out.extend(q.kind.to_be_bytes());
        out.extend((1 | if q.direct { TOP_BIT } else { 0 }).to_be_bytes());
    }
    for r in answers.iter().chain(claims) {
        write_name(&mut out, &r.name);
        out.extend(r.kind.to_be_bytes());
        let only = r.only && !legacy && !answers.is_empty();
        out.extend((1 | if only { TOP_BIT } else { 0 }).to_be_bytes());
        out.extend(if legacy { r.ttl.min(LEGACY_TTL) } else { r.ttl }.to_be_bytes());
        let mut data = Vec::new();
        match &r.data {
            Data::Name(n) => write_name(&mut data, n),
            Data::Service(port, n) => {
                data.extend([0, 0, 0, 0]);
                data.extend(port.to_be_bytes());
                write_name(&mut data, n);
            }
            Data::Raw(raw) => data.extend(raw),
        }
        out.extend((data.len() as u16).to_be_bytes());
        out.extend(data);
    }
    out
}

/// A message to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    /// One receiver, or everyone.
    pub to: Option<SocketAddrV4>,
    /// Content.
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Asking whether the name is free: how often it was asked.
    Asking(u8),
    /// Telling everyone: how often it was told.
    Telling(u8),
    Ready,
}

/// The rules of answering, without the network.
#[derive(Clone, Debug)]
pub struct Responder {
    service: Service,
    /// Number added to the name because the plain one is taken.
    number: u32,
    stage: Stage,
    next_ms: u64,
    /// When everyone was last told, and records to tell next.
    told_ms: Option<u64>,
    waiting: Option<(u64, Vec<usize>)>,
    random: u32,
}

impl Responder {
    /// Starts asking whether the name is free. `random` spreads the answers of many devices.
    pub fn new(service: Service, random: u32, now_ms: u64) -> Self {
        let mut this = Self {
            service,
            number: 1,
            stage: Stage::Asking(0),
            next_ms: 0,
            told_ms: None,
            waiting: None,
            random: random | 1,
        };
        this.next_ms = now_ms + this.chance(PROBE_MS);
        this
    }

    fn chance(&mut self, below: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        u64::from(self.random) % below
    }

    /// The name in use, which has a number if another device had it first.
    pub fn name(&self) -> String {
        if self.number == 1 { self.service.name.clone() } else { format!("{}-{}", self.service.name, self.number) }
    }

    /// Everything to tell: list of kinds, kind, place, facts, address.
    fn records(&self) -> [Record; 5] {
        let own = self.name();
        let kind = name(&[&self.service.kind, "local"]);
        let (instance, host) = (name(&[&own, &self.service.kind, "local"]), name(&[&own, "local"]));
        let mut facts = Vec::new();
        for (key, value) in &self.service.facts {
            let fact = format!("{key}={value}");
            // A fact has at most 255 bytes; a longer one is left out rather than cut.
            if let Ok(length) = u8::try_from(fact.len()) {
                facts.push(length);
                facts.extend(fact.into_bytes());
            }
        }
        if facts.is_empty() {
            facts.push(0);
        }
        let record = |name: &Name, kind, only, ttl, data| Record { name: name.clone(), kind, only, ttl, data };
        [
            record(&name(&["_services._dns-sd._udp.local"]), kind::PTR, false, LONG_TTL, Data::Name(kind.clone())),
            record(&kind, kind::PTR, false, LONG_TTL, Data::Name(instance.clone())),
            record(&instance, kind::SRV, true, SHORT_TTL, Data::Service(self.service.port, host.clone())),
            record(&instance, kind::TXT, true, LONG_TTL, Data::Raw(facts)),
            record(&host, kind::A, true, SHORT_TTL, Data::Raw(self.service.address.octets().to_vec())),
        ]
    }

    fn tell(&mut self, which: &[usize], now_ms: u64) -> Outgoing {
        self.told_ms = Some(now_ms);
        let records = self.records();
        let answers: Vec<&Record> = which.iter().map(|i| &records[*i]).collect();
        Outgoing { to: None, data: write(0, &[], &answers, &[], false) }
    }

    /// Moves on. Call it about ten times a second or more.
    pub fn tick(&mut self, now_ms: u64) -> Option<Outgoing> {
        if let Some((_, which)) = self.waiting.take_if(|w| now_ms >= w.0) {
            return Some(self.tell(&which, now_ms));
        }
        if now_ms < self.next_ms {
            return None;
        }
        match self.stage {
            Stage::Asking(3) => {
                self.stage = Stage::Telling(0);
                self.tick(now_ms)
            }
            Stage::Asking(n) => {
                self.stage = Stage::Asking(n + 1);
                self.next_ms = now_ms + PROBE_MS;
                let records = self.records();
                // Answers must come through the group: nothing else reaches the socket.
                let ask = |r: &Record| Question { name: r.name.clone(), kind: kind::ANY, direct: false };
                let questions = [ask(&records[2]), ask(&records[4])];
                let data = write(0, &questions, &[], &[&records[2], &records[4]], false);
                Some(Outgoing { to: None, data })
            }
            Stage::Telling(n) => {
                self.next_ms = now_ms + 1000;
                self.stage = if n == 1 { Stage::Ready } else { Stage::Telling(n + 1) };
                Some(self.tell(&[0, 1, 2, 3, 4], now_ms))
            }
            Stage::Ready => None,
        }
    }

    /// The message that everything announced is gone.
    pub fn goodbye(&self) -> Option<Outgoing> {
        if matches!(self.stage, Stage::Asking(_)) {
            return None;
        }
        let mut records = self.records();
        records.iter_mut().for_each(|r| r.ttl = 0);
        // The list of kinds is shared with other devices that offer the same.
        let answers: Vec<&Record> = records[1..].iter().collect();
        Some(Outgoing { to: None, data: write(0, &[], &answers, &[], false) })
    }

    /// Takes a message from the network. Damaged ones are ignored.
    ///
    /// A question may come from any address, even 0.0.0.0: what is sent to the group is local by definition
    /// (RFC 6762, section 11). Only neighbours get a direct answer, so nothing is ever sent to another network.
    pub fn receive(&mut self, data: &[u8], from: SocketAddrV4, now_ms: u64) -> Option<Outgoing> {
        let neighbour = self.service.is_neighbour(*from.ip());
        let message = read(data)?;
        let records = self.records();
        if message.reply {
            if neighbour && from.port() == PORT {
                self.check_claims(&message, &records, now_ms);
            }
            return None;
        }
        if matches!(self.stage, Stage::Asking(_)) {
            return None;
        }
        let legacy = from.port() != PORT;
        if legacy && !neighbour {
            return None;
        }
        let mut which = Vec::new();
        for (i, r) in records.iter().enumerate() {
            let asked = |q: &Question| q.name == r.name && (q.kind == r.kind || q.kind == kind::ANY);
            // An asker that knows the answer, and will for a while, does not need it again.
            let known = |a: &Record| a.name == r.name && a.data == r.data && a.ttl >= r.ttl / 2;
            if message.questions.iter().any(asked) && !message.answers.iter().any(known) {
                which.push(i);
            }
        }
        if which.is_empty() {
            return None;
        }
        // Whoever asks for the kind will want the rest next.
        if which.contains(&1) {
            which.extend([2, 3, 4]);
        } else if which.contains(&2) {
            which.push(4);
        }
        which.sort_unstable();
        which.dedup();
        if legacy {
            let answers: Vec<&Record> = which.iter().map(|i| &records[*i]).collect();
            let data = write(message.id, &message.questions, &answers, &[], true);
            return Some(Outgoing { to: Some(from), data });
        }
        if neighbour && message.questions.iter().all(|q| q.direct) {
            let answers: Vec<&Record> = which.iter().map(|i| &records[*i]).collect();
            return Some(Outgoing { to: Some(from), data: write(0, &[], &answers, &[], false) });
        }
        self.tell_soon(&which, now_ms);
        None
    }

    /// Tells everyone, a little later in case others answer too, and at most once a second.
    fn tell_soon(&mut self, which: &[usize], now_ms: u64) {
        let due = now_ms + 20 + self.chance(100);
        let (at, all) = self.waiting.get_or_insert((due, Vec::new()));
        *at = due.min(*at).max(self.told_ms.map_or(0, |t| t + 1000));
        all.extend(which);
        all.sort_unstable();
        all.dedup();
    }

    /// Another device says something about our names.
    fn check_claims(&mut self, message: &Message, records: &[Record; 5], now_ms: u64) {
        let taken = message.answers.iter().any(|a| {
            let same = |r: &&Record| r.only && r.name == a.name && r.kind == a.kind;
            a.ttl > 0 && records.iter().find(same).is_some_and(|r| r.data != a.data)
        });
        if taken {
            match self.stage {
                // This name was not asked for yet, so nobody can have answered.
                Stage::Asking(0) => {}
                Stage::Asking(_) => {
                    self.number = self.number % 999 + 1;
                    self.stage = Stage::Asking(0);
                    self.next_ms = now_ms + 1000;
                }
                // A single message may be a mistake or forged. Only a device that also answers when asked keeps
                // the name; otherwise everyone is told again whose it is.
                Stage::Telling(_) | Stage::Ready => {
                    self.stage = Stage::Asking(0);
                    self.waiting = None;
                    self.next_ms = now_ms;
                }
            }
            return;
        }
        // Somebody says we are gone, or will be soon.
        let ending = |r: &Record| {
            message
                .answers
                .iter()
                .any(|a| (&a.name, a.kind, &a.data) == (&r.name, r.kind, &r.data) && a.ttl < r.ttl / 2)
        };
        let which: Vec<usize> = (0..records.len()).filter(|i| ending(&records[*i])).collect();
        if self.stage == Stage::Ready && !which.is_empty() {
            self.tell_soon(&which, now_ms);
        }
    }
}

/// Announces a service until it is dropped.
#[derive(Debug)]
pub struct Announcer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Announcer {
    /// Starts on the interface that has the service's address.
    pub fn start(service: Service) -> std::io::Result<Self> {
        let socket = open(service.address)?;
        let mut seed = [0; 4];
        getrandom::fill(&mut seed).map_err(|e| std::io::Error::other(e.to_string()))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let responder = Responder::new(service, u32::from_le_bytes(seed), 0);
        let thread =
            std::thread::Builder::new().name("discovery".into()).spawn(move || serve(&socket, responder, &stopped))?;
        Ok(Self { stop, thread: Some(thread) })
    }

    /// Whether it still runs.
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Announcer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Multicast needs settings that the standard library does not offer.
#[cfg(not(target_os = "linux"))]
fn open(_: Ipv4Addr) -> std::io::Result<UdpSocket> {
    Err(std::io::Error::other("discovery is only available on Linux"))
}

#[cfg(target_os = "linux")]
fn open(address: Ipv4Addr) -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Other programs on the same device may listen to the same port.
    socket.set_reuse_address(true)?;
    // Only what is sent to the group, and only on this interface. Routers do not forward that, so no other network
    // can reach this socket, whatever sender it puts on its messages.
    socket.bind(&SocketAddr::from((GROUP, PORT)).into())?;
    socket.set_multicast_all_v4(false)?;
    socket.join_multicast_v4(&GROUP, &address)?;
    socket.set_multicast_if_v4(&address)?;
    socket.set_multicast_ttl_v4(255)?;
    socket.set_multicast_loop_v4(true)?;
    socket.set_read_timeout(Some(std::time::Duration::from_millis(50)))?;
    Ok(socket.into())
}

fn serve(socket: &UdpSocket, mut responder: Responder, stop: &AtomicBool) {
    let started = Instant::now();
    let send = |out: Outgoing| {
        let to = out.to.unwrap_or(SocketAddrV4::new(GROUP, PORT));
        // A message that cannot be sent now is asked for again.
        let _ = socket.send_to(&out.data, to);
    };
    let mut buffer = [0; 9000];
    while !stop.load(Ordering::Relaxed) {
        let now = started.elapsed().as_millis() as u64;
        if let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut buffer)
            && let Some(out) = responder.receive(&buffer[..n], from, now)
        {
            send(out);
        }
        if let Some(out) = responder.tick(now) {
            send(out);
        }
    }
    if let Some(out) = responder.goodbye() {
        send(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASKER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 9), PORT);

    fn service() -> Service {
        Service {
            kind: "_esphomelib._tcp".into(),
            name: "clock".into(),
            address: Ipv4Addr::new(192, 0, 2, 5),
            prefix: 24,
            port: 6053,
            facts: vec![("mac".into(), "020000000001".into()), ("long".into(), "x".repeat(300))],
        }
    }

    /// A responder that has finished its start, and the time.
    fn ready() -> (Responder, u64) {
        let mut r = Responder::new(service(), 7, 0);
        let mut sent = Vec::new();
        for t in 0..5000 {
            sent.extend(r.tick(t).map(|o| (t, read(&o.data).unwrap())));
        }
        let replies: Vec<bool> = sent.iter().map(|m| m.1.reply).collect();
        assert_eq!(replies, [false, false, false, true, true], "asks three times, tells twice");
        assert!(sent[2].0 - sent[0].0 == 500 && sent[4].0 - sent[3].0 == 1000);
        (r, 5000)
    }

    fn ask(name_: &str, kind: u16, direct: bool, known: &[&Record]) -> Vec<u8> {
        let mut data = write(5, &[Question { name: name(&[name_]), kind, direct }], &[], known, false);
        // Known answers are in the part for answers.
        data.swap(7, 9);
        data
    }

    #[test]
    fn a_browser_finds_everything_with_one_question() {
        let (mut r, now) = ready();
        let question = ask("_ESPHomeLib._tcp.local", kind::PTR, false, &[]);
        assert_eq!(r.receive(&question, ASKER, now), None, "not at once");
        let (at, out) = (now..now + 2000).find_map(|t| r.tick(t).map(|o| (t, o))).unwrap();
        assert!(at - now >= 20 && out.to.is_none());
        let m = read(&out.data).unwrap();
        assert_eq!(m.answers, r.records()[1..]);
        assert_eq!(m.answers[1].data, Data::Service(6053, name(&["clock.local"])));
        assert_eq!(m.answers[2].data, Data::Raw(b"\x10mac=020000000001".to_vec()), "too long a fact is left out");

        // Again: at most once a second.
        r.receive(&question, ASKER, at + 1);
        assert_eq!((at + 1..at + 5000).find(|t| r.tick(*t).is_some()), Some(at + 1000));
        // Whoever knows it already gets nothing.
        let known = r.records();
        r.receive(&ask("_esphomelib._tcp.local", kind::PTR, false, &[&known[1]]), ASKER, 20_000);
        assert!((20_000..25_000).all(|t| r.tick(t).is_none()));
    }

    #[test]
    fn direct_and_old_style_questions_are_answered_directly() {
        let (mut r, now) = ready();
        let out = r.receive(&ask("clock.local", kind::A, true, &[]), ASKER, now).unwrap();
        assert_eq!((out.to, read(&out.data).unwrap().answers.len()), (Some(ASKER), 1));
        let old = SocketAddrV4::new(*ASKER.ip(), 40_000);
        let out = r.receive(&ask("clock.local", kind::ANY, false, &[]), old, now).unwrap();
        let m = read(&out.data).unwrap();
        assert_eq!((out.to, m.id, m.questions.len()), (Some(old), 5, 1));
        assert_eq!((m.answers[0].ttl, m.answers[0].only), (10, false));
        for (name, kind) in [("other.local", kind::A), ("clock.local", kind::TXT), ("local", kind::ANY)] {
            assert_eq!(r.receive(&ask(name, kind, true, &[]), ASKER, now), None);
        }
    }

    #[test]
    fn askers_with_an_unexpected_address_are_answered_through_the_group() {
        // Home Assistant's library asks from 0.0.0.0 if the computer has no better address for the group.
        for ip in [Ipv4Addr::UNSPECIFIED, Ipv4Addr::new(198, 51, 100, 1)] {
            for direct in [false, true] {
                let (mut r, now) = ready();
                let question = ask("_esphomelib._tcp.local", kind::PTR, direct, &[]);
                assert_eq!(r.receive(&question, SocketAddrV4::new(ip, 40_000), now), None, "cannot be answered");
                assert!((now..now + 2000).all(|t| r.tick(t).is_none()));
                assert_eq!(r.receive(&question, SocketAddrV4::new(ip, PORT), now + 2000), None, "never directly");
                let out = (now + 2000..now + 4000).find_map(|t| r.tick(t)).expect("an answer");
                assert_eq!((out.to, read(&out.data).unwrap().answers.len()), (None, 4));
                // But a stranger cannot take the name away.
                let mut other = r.records()[4].clone();
                other.data = Data::Raw(vec![192, 0, 2, 77]);
                r.receive(&write(0, &[], &[&other], &[], false), SocketAddrV4::new(ip, PORT), now + 4000);
                assert_eq!(r.name(), "clock");
            }
        }
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let (mut r, now) = ready();
        let mut other = r.records()[4].clone();
        let reply = |r: &Record| write(0, &[], &[r], &[], false);
        r.receive(&reply(&other), ASKER, now);
        assert_eq!(r.name(), "clock", "its own words are no conflict");
        other.data = Data::Raw(vec![192, 0, 2, 77]);
        // One claim only makes it ask again.
        r.receive(&reply(&other), ASKER, now);
        assert_eq!((r.name(), r.receive(&ask("clock.local", kind::A, true, &[]), ASKER, now)), ("clock".into(), None));
        let mut quiet = r.clone();
        let told: Vec<_> = (now..now + 3000).filter_map(|t| quiet.tick(t)).collect();
        assert_eq!((quiet.name(), told.len()), ("clock".into(), 5), "nobody answered: asks three times, tells twice");
        // A device that answers has the name.
        assert!(r.tick(now).is_some());
        r.receive(&reply(&other), ASKER, now);
        assert_eq!(r.name(), "clock-2");
        // Names it has not asked for yet cannot be taken.
        for _ in 0..50 {
            let mut next = r.records()[4].clone();
            next.data = other.data.clone();
            r.receive(&reply(&next), ASKER, now + 10);
        }
        assert_eq!(r.name(), "clock-2");
        (now..now + 3000).for_each(|t| drop(r.tick(t)));
        assert!(r.receive(&ask("clock-2.local", kind::A, true, &[]), ASKER, now + 3000).is_some());
        let gone = read(&r.goodbye().unwrap().data).unwrap();
        assert!(gone.answers.len() == 4 && gone.answers.iter().all(|a| a.ttl == 0));
    }

    #[test]
    fn a_forged_goodbye_is_corrected() {
        let (mut r, now) = ready();
        let mut gone = r.records()[1].clone();
        gone.ttl = 0;
        for t in 0..100 {
            r.receive(&write(0, &[], &[&gone], &[], false), ASKER, now + t);
        }
        let told: Vec<_> = (now + 100..now + 5000).filter_map(|t| r.tick(t)).collect();
        assert_eq!(told.len(), 1);
        assert_eq!(read(&told[0].data).unwrap().answers, r.records()[1..2]);
    }

    #[test]
    fn hostile_messages_are_harmless() {
        // Names that point at themselves, forwards, or never end.
        for tail in [&[0xc0, 12][..], &[0xc0, 14], &[0xc0, 200], &[63, 1], &[0x80, 0], &[1, b'a', 0xc0, 12]] {
            let mut data = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
            data.extend(tail);
            data.extend([0, 1, 0, 1]);
            assert!(read(&data).is_none(), "{tail:x?}");
        }
        let (mut r, now) = ready();
        let good = [
            ask("_esphomelib._tcp.local", kind::PTR, true, &[&r.records()[2]]),
            write(0, &[], &r.records().each_ref(), &[], false),
        ];
        let mut seed = 99u64;
        for n in 0..100_000 {
            let mut data = good[n % 2].clone();
            for _ in 0..1 + n % 4 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let at = (seed >> 33) as usize % data.len();
                data[at] = (seed >> 50) as u8;
            }
            data.truncate(data.len() - n % 7);
            if let Some(out) = r.receive(&data, ASKER, now) {
                assert!(out.data.len() < 1000);
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn it_works_on_this_computer() {
        let here = Service { address: Ipv4Addr::LOCALHOST, prefix: 8, name: "e5-test".into(), ..service() };
        // Some build machines have no multicast at all.
        let Ok(announcer) = Announcer::start(here) else { return };
        let socket = socket2::Socket::from(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap());
        socket.set_multicast_if_v4(&Ipv4Addr::LOCALHOST).unwrap();
        let socket = UdpSocket::from(socket);
        socket.set_read_timeout(Some(std::time::Duration::from_millis(200))).unwrap();
        let mut buffer = [0; 2000];
        let mut answer = None;
        for _ in 0..30 {
            socket.send_to(&ask("_esphomelib._tcp.local", kind::PTR, false, &[]), (GROUP, PORT)).unwrap();
            if let Ok((n, _)) = socket.recv_from(&mut buffer) {
                answer = read(&buffer[..n]);
                break;
            }
        }
        // Another program may have taken the message; then only starting and stopping were tested.
        if let Some(m) = answer {
            assert_eq!(m.answers.len(), 4);
        }
        assert!(announcer.is_running());
    }
}
