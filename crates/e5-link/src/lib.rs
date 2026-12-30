//! The link to Home Assistant, using the ESPHome native API.
//!
//! Home Assistant connects to the clock, not the other way round. Every connection is encrypted and
//! needs the clock's own random key; there is no unencrypted mode and no default key.
//!
//! [`session::Session`] holds all protocol logic and does no input or output, so every fault can be
//! tested exactly. [`server`] adds the network.
//!
//! Message and field numbers are facts of the protocol, taken from `api.proto` in `aioesphomeapi` (MIT).
//! No generated or runtime code from ESPHome is used. See `docs/provenance.md`.

pub mod device;
pub mod key;
pub mod mic;
pub mod secure;
pub mod server;
pub mod session;
pub mod talk;
pub mod wire;

pub use device::{Command, Snapshot, VoiceEvent, Wake};
pub use key::LinkKey;
pub use mic::{Ear, LocalAudio, MicGate, OpenAudio, WakeGate};
pub use server::{Fault, Server, Update};
pub use session::{Call, Identity, Session};
pub use talk::{Talk, VoiceLink};
