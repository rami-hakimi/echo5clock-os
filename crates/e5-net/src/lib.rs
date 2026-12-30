//! Wi-Fi: choosing a network, joining it, and staying on it.
//!
//! There is no code for a real radio here. [`sim::SimRadio`] stands in for it; a device back end needs its
//! own approved phase.
//!
//! Setup works without an app or an account. The clock opens its own encrypted network for ten minutes and
//! scrolls the code for it across the display, so only someone who can see the clock can set it up.

pub mod http;
pub mod manager;
pub mod mdns;
pub mod portal;
pub mod secrets;
pub mod sim;
pub mod wifi;

pub use manager::{Event, Manager, State};
pub use mdns::{Announcer, Service};
pub use portal::{Choice, Page, Portal, WakeWord};
pub use secrets::Secrets;
pub use wifi::{JoinError, Joining, Network, Passphrase, Radio, Security, Seen, Ssid};
