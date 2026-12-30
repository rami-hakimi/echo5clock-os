//! Accepts connections from Home Assistant.
//!
//! Each connection has its own thread, so one that hangs or fails does not affect the others or the clock.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::LinkKey;
use crate::device::{Command, Snapshot, VoiceEvent};
use crate::mic::OpenAudio;
use crate::secure::Close;
use crate::session::{Call, Identity, Session};
use crate::talk::VoiceLink;

/// Connections that have proved they know the key.
pub const MAX_JOINED: usize = 4;
/// Connections that have not yet. When there are more, the oldest is dropped.
pub const MAX_PENDING: usize = 4;
const POLL: Duration = Duration::from_millis(20);
const SEND_LIMIT: Duration = Duration::from_secs(3);

/// Number of a connection, never reused while the program runs.
pub type Id = u64;

/// News from the connections.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// Something to do. Pass the outcome to [`Server::answer`].
    Request {
        /// Connection.
        from: Id,
        /// What to answer, if an answer is wanted.
        call: Option<Call>,
        /// What to do.
        command: Command,
    },
    /// A conversation moved on.
    Voice(VoiceEvent),
    /// A connection ended.
    Closed(Close),
}

/// Failures to provoke in tests and the simulator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The whole service crashes.
    Crash,
    /// All connections are cut without a goodbye.
    Cut,
}

enum Order {
    Answer(Call, Result<(), String>),
    VoiceStart(Option<String>),
    VoiceAudio(OpenAudio),
    VoiceFinish,
    VoiceCancel,
}

struct Peer {
    id: Id,
    orders: SyncSender<Order>,
    flags: Arc<Flags>,
}

#[derive(Default)]
struct Flags {
    joined: AtomicBool,
    can_talk: AtomicBool,
    stop: AtomicBool,
}

struct Shared {
    identity: Identity,
    key: LinkKey,
    state: Mutex<Snapshot>,
    peers: Mutex<Vec<Peer>>,
    stop: AtomicBool,
    crash: AtomicBool,
    started: Instant,
}

/// Locks even if another thread panicked while holding the lock: the data is replaced whole, never half.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The service.
pub struct Server {
    shared: Arc<Shared>,
    updates: Receiver<Update>,
    listener: Option<JoinHandle<()>>,
    address: SocketAddr,
    talking: Option<Id>,
}

impl Server {
    /// Starts listening.
    pub fn start(address: SocketAddr, identity: Identity, key: LinkKey, state: Snapshot) -> std::io::Result<Self> {
        let socket = TcpListener::bind(address)?;
        socket.set_nonblocking(true)?;
        let address = socket.local_addr()?;
        let shared = Arc::new(Shared {
            identity,
            key,
            state: Mutex::new(state),
            peers: Mutex::default(),
            stop: AtomicBool::new(false),
            crash: AtomicBool::new(false),
            started: Instant::now(),
        });
        let (sender, updates) = sync_channel(256);
        let for_thread = Arc::clone(&shared);
        let listener =
            std::thread::Builder::new().name("link".into()).spawn(move || listen(&socket, &for_thread, &sender))?;
        Ok(Self { shared, updates, listener: Some(listener), address, talking: None })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Whether the service is still running.
    pub fn is_running(&self) -> bool {
        self.listener.as_ref().is_some_and(|l| !l.is_finished())
    }

    /// Authenticated connections.
    pub fn joined(&self) -> usize {
        lock(&self.shared.peers).iter().filter(|p| p.flags.joined.load(Ordering::Relaxed)).count()
    }

    /// Reports the clock's state.
    pub fn publish(&self, state: Snapshot) {
        *lock(&self.shared.state) = state;
    }

    /// News since the last call.
    pub fn poll(&self) -> Vec<Update> {
        self.updates.try_iter().collect()
    }

    /// Tells the asker how a request went.
    pub fn answer(&self, to: Id, call: Call, result: Result<(), String>) {
        self.order(to, Order::Answer(call, result));
    }

    /// Provokes a failure.
    pub fn inject(&self, fault: Fault) {
        match fault {
            Fault::Crash => self.shared.crash.store(true, Ordering::Relaxed),
            Fault::Cut => lock(&self.shared.peers).iter().for_each(|p| p.flags.stop.store(true, Ordering::Relaxed)),
        }
    }

    fn order(&self, to: Id, order: Order) -> bool {
        lock(&self.shared.peers).iter().find(|p| p.id == to).is_some_and(|p| p.orders.try_send(order).is_ok())
    }

    fn order_talking(&self, order: Order) -> bool {
        self.talking.is_some_and(|id| self.order(id, order))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(listener) = self.listener.take() {
            // An error means it crashed, which is_running has already told.
            let _ = listener.join();
        }
    }
}

impl VoiceLink for Server {
    fn start(&mut self, wake_word: Option<&str>) -> bool {
        self.talking = lock(&self.shared.peers).iter().find(|p| p.flags.can_talk.load(Ordering::Relaxed)).map(|p| p.id);
        self.order_talking(Order::VoiceStart(wake_word.map(String::from)))
    }

    fn audio(&mut self, audio: OpenAudio) -> bool {
        self.order_talking(Order::VoiceAudio(audio))
    }

    fn finish(&mut self) {
        self.order_talking(Order::VoiceFinish);
    }

    fn cancel(&mut self) {
        // If the queue is full, cutting the connection is the only sure way to stop.
        if let Some(id) = self.talking.take()
            && !self.order(id, Order::VoiceCancel)
            && let Some(peer) = lock(&self.shared.peers).iter().find(|p| p.id == id)
        {
            peer.flags.stop.store(true, Ordering::Relaxed);
        }
    }

    fn alive(&self) -> bool {
        self.is_running() && self.talking.is_some_and(|id| lock(&self.shared.peers).iter().any(|p| p.id == id))
    }
}

/// Stops all connections when the service ends for any reason, including a crash.
struct StopAll<'a>(&'a Shared);

impl Drop for StopAll<'_> {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

fn listen(socket: &TcpListener, shared: &Arc<Shared>, updates: &SyncSender<Update>) {
    let _stop = StopAll(shared);
    let mut next: Id = 0;
    while !shared.stop.load(Ordering::Relaxed) {
        assert!(!shared.crash.load(Ordering::Relaxed), "crash asked for by a test");
        let Ok((stream, _)) = socket.accept() else {
            std::thread::sleep(POLL);
            continue;
        };
        next += 1;
        let (orders, inbox) = sync_channel(128);
        let flags = Arc::new(Flags::default());
        make_room(shared);
        lock(&shared.peers).push(Peer { id: next, orders, flags: Arc::clone(&flags) });
        let place = Place { id: next, shared: Arc::clone(shared), updates: updates.clone(), why: Close::Broken };
        // If no thread can be started, dropping the place frees it again.
        let _ = std::thread::Builder::new().name("link peer".into()).spawn(move || {
            let mut place = place;
            place.why = serve(stream, &place, &flags, &inbox).err().unwrap_or(Close::Finished);
        });
    }
}

/// Drops the oldest unauthenticated connection if there are too many.
fn make_room(shared: &Shared) {
    let peers = lock(&shared.peers);
    let active = |p: &&Peer| !p.flags.stop.load(Ordering::Relaxed) && !p.flags.joined.load(Ordering::Relaxed);
    if peers.iter().filter(active).count() >= MAX_PENDING
        && let Some(oldest) = peers.iter().find(active)
    {
        oldest.flags.stop.store(true, Ordering::Relaxed);
    }
}

/// A connection's entry in the list, removed however its thread ends.
struct Place {
    id: Id,
    shared: Arc<Shared>,
    updates: SyncSender<Update>,
    why: Close,
}

impl Drop for Place {
    fn drop(&mut self) {
        lock(&self.shared.peers).retain(|p| p.id != self.id);
        let _ = self.updates.try_send(Update::Closed(self.why));
    }
}

fn serve(mut stream: TcpStream, place: &Place, flags: &Flags, inbox: &Receiver<Order>) -> Result<(), Close> {
    let shared = &place.shared;
    let broken = |_| Close::Broken;
    // On some systems an accepted socket inherits the listener's mode.
    stream.set_nonblocking(false).map_err(broken)?;
    stream.set_read_timeout(Some(POLL)).map_err(broken)?;
    stream.set_write_timeout(Some(SEND_LIMIT)).map_err(broken)?;
    stream.set_nodelay(true).map_err(broken)?;
    let now = || shared.started.elapsed().as_millis() as u64;
    let mut session = Session::new(shared.identity.clone(), shared.key.clone(), now());
    let mut buffer = [0; 2048];
    while !shared.stop.load(Ordering::Relaxed) && !flags.stop.load(Ordering::Relaxed) {
        let result = match stream.read(&mut buffer) {
            Ok(0) => return Err(Close::Finished),
            Ok(n) => session.receive(&buffer[..n], now()),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                Ok(())
            }
            Err(_) => return Err(Close::Broken),
        };
        let result = result.and_then(|()| work(&mut session, place, flags, inbox, now()));
        let output = session.take_output();
        if !output.is_empty() {
            stream.write_all(&output).map_err(broken)?;
        }
        result?;
    }
    Ok(())
}

fn work(
    session: &mut Session,
    place: &Place,
    flags: &Flags,
    inbox: &Receiver<Order>,
    now_ms: u64,
) -> Result<(), Close> {
    session.tick(now_ms)?;
    if session.is_joined() && !flags.joined.load(Ordering::Relaxed) {
        let peers = lock(&place.shared.peers);
        if peers.iter().filter(|p| p.flags.joined.load(Ordering::Relaxed)).count() >= MAX_JOINED {
            return Err(Close::Broken);
        }
        flags.joined.store(true, Ordering::Relaxed);
    }
    flags.can_talk.store(session.can_talk(), Ordering::Relaxed);
    for request in session.take_requests() {
        let update = match request.command {
            Command::Voice(event) => Update::Voice(event),
            command => Update::Request { from: place.id, call: request.call, command },
        };
        // If the clock does not keep up, this connection is asking for too much.
        place.updates.try_send(update).map_err(|e| match e {
            TrySendError::Full(_) => Close::TooLong,
            TrySendError::Disconnected(_) => Close::Broken,
        })?;
    }
    for order in inbox.try_iter() {
        match order {
            Order::Answer(call, result) => session.answer(call, &result)?,
            Order::VoiceStart(wake_word) => {
                session.start_voice(wake_word.as_deref(), now_ms)?;
            }
            Order::VoiceAudio(audio) => session.audio(&audio)?,
            Order::VoiceFinish => session.finish_voice(now_ms)?,
            Order::VoiceCancel => session.cancel_voice()?,
        }
    }
    let state = lock(&place.shared.state).clone();
    session.update(&state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secure::client::Client;
    use crate::wire::Writer;
    use e5_hal::MicState;

    fn state() -> Snapshot {
        Snapshot {
            volume: 1,
            brightness: 0,
            twelve_hours: false,
            mic: MicState::Live,
            lux: None,
            ringing: false,
            next_alarm: String::new(),
            alarms: String::new(),
            time: "synced",
            wake: None,
        }
    }

    fn server() -> (Server, LinkKey) {
        let key = LinkKey::generate().unwrap();
        let identity = Identity {
            name: "clock".into(),
            friendly_name: "Clock".into(),
            mac: "02:00:00:00:00:01".into(),
            version: "0".into(),
        };
        (Server::start(([127, 0, 0, 1], 0).into(), identity, key.clone(), state()).unwrap(), key)
    }

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(10), "waited too long for: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn join(server: &Server, key: &LinkKey) -> (TcpStream, Client) {
        let before = server.joined();
        let mut stream = TcpStream::connect(server.address()).unwrap();
        let (mut client, start) = Client::new(key);
        stream.write_all(&start).unwrap();
        let mut buffer = [0; 512];
        while !client.is_ready() {
            let n = stream.read(&mut buffer).unwrap();
            assert!(n > 0);
            client.receive(&buffer[..n]);
        }
        stream.write_all(&client.send(1, Writer::new().uint(2, 1))).unwrap();
        wait("join", || server.joined() == before + 1);
        (stream, client)
    }

    #[test]
    fn floods_do_not_lock_out_the_owner() {
        let (server, key) = server();
        let (_kept, _) = join(&server, &key);
        let idle: Vec<_> = (0..20).map(|_| TcpStream::connect(server.address()).unwrap()).collect();
        let (_second, _) = join(&server, &key);
        assert_eq!(server.joined(), 2);
        drop(idle);
        wait("cleanup", || lock(&server.shared.peers).len() == 2);
    }

    #[test]
    fn a_crash_ends_everything_and_a_new_start_works() {
        let (server, key) = server();
        let (mut stream, _) = join(&server, &key);
        server.inject(Fault::Crash);
        wait("crash", || !server.is_running());
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut rest = Vec::new();
        assert!(stream.read_to_end(&mut rest).is_ok() || !server.is_running(), "the connection is closed");
        let address = server.address();
        drop((stream, server));
        // The same port can be used again.
        let identity =
            Identity { name: "c".into(), friendly_name: "c".into(), mac: String::new(), version: "0".into() };
        let mut again = None;
        wait("port", || {
            again = Server::start(address, identity.clone(), key.clone(), state()).ok();
            again.is_some()
        });
        join(&again.unwrap(), &key);
    }

    #[test]
    fn a_cut_connection_ends_a_conversation() {
        let (mut server, key) = server();
        assert!(!VoiceLink::start(&mut server, None));
        let (mut stream, mut client) = join(&server, &key);
        stream.write_all(&client.send(89, Writer::new().bool(1, true).uint(2, 4))).unwrap();
        wait("voice", || VoiceLink::start(&mut server, None));
        assert!(server.alive());
        drop(stream);
        wait("end", || !server.alive());
    }
}
