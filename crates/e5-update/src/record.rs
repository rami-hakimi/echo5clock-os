//! Which slot to start.
//!
//! Two copies are kept and written in turn, each with a counter and a hash, so an interrupted write
//! leaves the older copy to fall back on.

use crate::manifest::{Image, digest};
use crate::{SlotStore, WriteFailed};

/// One of the two systems.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    /// First.
    A,
    /// Second.
    B,
}

impl Slot {
    /// The other one.
    pub fn other(self) -> Self {
        if self == Self::A { Self::B } else { Self::A }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// What a slot should contain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contents {
    /// Version number.
    pub version: u32,
    /// Kernel image.
    pub boot: Image,
    /// Root file system.
    pub system: Image,
}

/// The slot record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotRecord {
    counter: u32,
    /// The slot known to work.
    pub active: Slot,
    /// Starts left for the other slot, if it is on trial.
    pub trial: Option<u8>,
    contents: [Option<Contents>; 2],
}

const MAGIC: &[u8; 4] = b"E5S1";
const CONTENTS: usize = 1 + 4 + 2 * 40;
const BODY: usize = 4 + 4 + 1 + 1 + 2 * CONTENTS;
/// Size of one copy in bytes.
pub const RECORD_SIZE: usize = BODY + 32;

impl SlotRecord {
    /// The first record of a fresh installation.
    pub fn new(active: Slot, contents: Contents) -> Self {
        let mut record = Self { counter: 0, active, trial: None, contents: [None; 2] };
        record.set_contents(active, Some(contents));
        record
    }

    /// What a slot should contain, or `None` if it is not usable.
    pub fn contents(&self, slot: Slot) -> Option<Contents> {
        self.contents[slot.index()]
    }

    /// Records what a slot contains.
    pub fn set_contents(&mut self, slot: Slot, contents: Option<Contents>) {
        self.contents[slot.index()] = contents;
    }

    /// The newest valid copy.
    pub fn load(store: &impl SlotStore) -> Option<Self> {
        let copies = [0, 1].map(|c| Self::decode(&store.read_record(c)));
        copies.into_iter().flatten().max_by_key(|r| r.counter)
    }

    /// Writes the record over the older copy.
    pub fn save(&mut self, store: &mut impl SlotStore) -> Result<(), WriteFailed> {
        self.counter = self.counter.wrapping_add(1);
        store.write_record(self.counter as usize % 2, &self.encode())
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(RECORD_SIZE);
        out.extend(MAGIC);
        out.extend(self.counter.to_le_bytes());
        out.push(self.active as u8);
        out.push(self.trial.map_or(0xff, |t| t.min(0xfe)));
        for contents in &self.contents {
            let start = out.len();
            if let Some(c) = contents {
                out.push(1);
                out.extend(c.version.to_le_bytes());
                for image in [&c.boot, &c.system] {
                    out.extend(image.size.to_le_bytes());
                    out.extend(image.sha256);
                }
            }
            out.resize(start + CONTENTS, 0);
        }
        let hash = digest(&out);
        out.extend(hash);
        out
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let body = bytes.get(..BODY).filter(|_| bytes.len() == RECORD_SIZE)?;
        if digest(body) != bytes[BODY..] || !body.starts_with(MAGIC) {
            return None;
        }
        let active = match body[8] {
            0 => Slot::A,
            1 => Slot::B,
            _ => return None,
        };
        let mut contents = [None; 2];
        for (out, raw) in contents.iter_mut().zip(body[10..].as_chunks::<CONTENTS>().0) {
            if raw[0] == 1 {
                let image = |at: usize| {
                    Some(Image {
                        size: u64::from_le_bytes(raw[at..at + 8].try_into().ok()?),
                        sha256: raw[at + 8..at + 40].try_into().ok()?,
                    })
                };
                let version = u32::from_le_bytes(raw[1..5].try_into().ok()?);
                *out = Some(Contents { version, boot: image(5)?, system: image(45)? });
            }
        }
        let trial = Some(body[9]).filter(|t| *t != 0xff);
        Some(Self { counter: u32::from_le_bytes(body[4..8].try_into().ok()?), active, trial, contents })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_detects_every_damaged_byte() {
        let c = Contents { version: 3, boot: Image::of(b"b"), system: Image::of(b"s") };
        let mut r = SlotRecord::new(Slot::B, c);
        r.trial = Some(2);
        let bytes = r.encode();
        assert_eq!((bytes.len(), SlotRecord::decode(&bytes)), (RECORD_SIZE, Some(r)));
        for i in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[i] ^= 0x10;
            assert_eq!(SlotRecord::decode(&bad), None);
            assert_eq!(SlotRecord::decode(&bytes[..i]), None);
        }
    }
}
