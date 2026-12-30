//! Signed update manifests and A/B slot logic.
//!
//! Everything here runs against [`sim::SimStore`], a simulated flash. There is deliberately no back end
//! for real storage: writing to a device needs its own approved phase.
//!
//! The slot record and the selector in [`engine::boot`] are this project's own model. How the device's
//! boot loader could be made to follow it is an open question; see `docs/architecture-proposal.md`.

pub mod engine;
pub mod manifest;
pub mod record;
pub mod sim;

pub use engine::{Boot, Health, UpdateError, boot, confirm, install};
pub use manifest::{Image, Manifest, Refusal, digest};
pub use record::{Slot, SlotRecord};

/// The only volumes update code can name. Boot loader, TEE, SCP, MCUPM and U-Boot volumes have no value
/// here, so no code path can ask to write one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Volume {
    /// Kernel image of a slot.
    Boot(Slot),
    /// Root file system of a slot.
    System(Slot),
}

/// Power was lost, or the storage failed, during a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteFailed;

/// Storage an update works on.
pub trait SlotStore {
    /// Contents of a volume, or `None` if it was never completely written.
    fn read(&self, volume: Volume) -> Option<Vec<u8>>;
    /// Replaces a volume. If interrupted, the volume must read as `None` afterwards.
    fn write(&mut self, volume: Volume, data: &[u8]) -> Result<(), WriteFailed>;
    /// Raw bytes of one of the two slot record copies.
    fn read_record(&self, copy: usize) -> Vec<u8>;
    /// Replaces a record copy. If interrupted it may hold anything.
    fn write_record(&mut self, copy: usize, data: &[u8]) -> Result<(), WriteFailed>;
}
