//! A simulated radio and the routers around it.

use crate::wifi::{JoinError, Joining, Network, Passphrase, Radio, Security, Seen, Ssid};

const JOIN_MS: u64 = 1_500;

/// A simulated router.
#[derive(Clone, Debug)]
pub struct AccessPoint {
    /// Name.
    pub ssid: String,
    /// Password it accepts.
    pub password: String,
    /// Protection.
    pub security: Security,
    /// Signal in dBm.
    pub signal: i8,
    /// Whether it is switched on.
    pub on: bool,
    /// Whether it gives out addresses.
    pub address: bool,
    /// Whether it reaches the internet.
    pub internet: bool,
}

impl AccessPoint {
    /// A working router.
    pub fn new(ssid: &str, password: &str) -> Self {
        Self {
            ssid: ssid.into(),
            password: password.into(),
            security: Security::Password,
            signal: -55,
            on: true,
            address: true,
            internet: true,
        }
    }
}

/// A radio surrounded by [`AccessPoint`]s.
#[derive(Debug, Default)]
pub struct SimRadio {
    /// Routers in range.
    pub points: Vec<AccessPoint>,
    /// The clock's own network, while it is open.
    pub setup: Option<(Ssid, Passphrase)>,
    /// Attempts so far.
    pub joins: u32,
    now_ms: u64,
    joining: Option<(Network, u64)>,
}

impl SimRadio {
    /// A radio with these routers around it.
    pub fn new(points: Vec<AccessPoint>) -> Self {
        Self { points, ..Self::default() }
    }

    /// Moves time on.
    pub fn advance(&mut self, ms: u64) {
        self.now_ms += ms;
    }

    fn point(&self) -> Option<&AccessPoint> {
        let (network, _) = self.joining.as_ref()?;
        self.points.iter().find(|p| p.on && p.security == Security::Password && p.ssid == network.ssid.as_str())
    }

    /// Whether the joined router reaches the internet.
    pub fn internet(&mut self) -> bool {
        self.status() == Joining::Joined && self.point().is_some_and(|p| p.internet)
    }
}

impl Radio for SimRadio {
    fn scan(&mut self) -> Vec<Seen> {
        let mut seen: Vec<Seen> = self
            .points
            .iter()
            .filter(|p| p.on)
            .filter_map(|p| Some(Seen { ssid: Ssid::new(&p.ssid)?, signal: p.signal, security: p.security }))
            .collect();
        seen.sort_by_key(|s| std::cmp::Reverse(s.signal));
        seen
    }

    fn join(&mut self, network: &Network) {
        self.joins += 1;
        self.joining = Some((network.clone(), self.now_ms));
    }

    fn status(&mut self) -> Joining {
        let Some((network, since)) = &self.joining else { return Joining::Idle };
        if self.now_ms - since < JOIN_MS {
            return Joining::Busy;
        }
        match self.point() {
            None => Joining::Failed(JoinError::NotFound),
            Some(p) if p.password != network.password.reveal() => Joining::Failed(JoinError::WrongPassword),
            Some(p) if !p.address => Joining::Failed(JoinError::NoAddress),
            Some(_) => Joining::Joined,
        }
    }

    fn leave(&mut self) {
        self.joining = None;
    }

    fn open_setup(&mut self, ssid: &Ssid, code: &Passphrase) {
        self.setup = Some((ssid.clone(), code.clone()));
    }

    fn close_setup(&mut self) {
        self.setup = None;
    }
}
