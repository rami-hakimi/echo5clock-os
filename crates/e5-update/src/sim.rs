//! A simulated flash that can lose power in the middle of any write.

use std::collections::BTreeMap;

use crate::{SlotStore, Volume, WriteFailed};

/// Bytes written between two points where power can fail.
const BLOCK: usize = 64;

/// Simulated storage.
#[derive(Clone, Debug, Default)]
pub struct SimStore {
    volumes: BTreeMap<Volume, (Vec<u8>, bool)>,
    records: [Vec<u8>; 2],
    /// Write steps left before power fails, or `None` for steady power.
    pub steps_left: Option<u64>,
    /// Write steps done since creation.
    pub steps: u64,
    /// Volume writes started, for checking that a volume was left alone.
    pub writes: Vec<Volume>,
}

impl SimStore {
    fn step(&mut self) -> Result<(), WriteFailed> {
        if let Some(left) = &mut self.steps_left {
            *left = left.checked_sub(1).ok_or(WriteFailed)?;
        }
        self.steps += 1;
        Ok(())
    }

    /// Flips one bit of a volume, as worn flash might.
    pub fn damage(&mut self, volume: Volume) {
        if let Some(byte) = self.volumes.get_mut(&volume).and_then(|v| v.0.first_mut()) {
            *byte ^= 1;
        }
    }
}

impl SlotStore for SimStore {
    fn read(&self, volume: Volume) -> Option<Vec<u8>> {
        self.volumes.get(&volume).filter(|v| v.1).map(|v| v.0.clone())
    }

    fn write(&mut self, volume: Volume, data: &[u8]) -> Result<(), WriteFailed> {
        self.step()?;
        self.writes.push(volume);
        // As a UBI volume update: from here until the last byte the volume is marked incomplete.
        self.volumes.insert(volume, (Vec::new(), false));
        for block in data.chunks(BLOCK) {
            self.step()?;
            if let Some(v) = self.volumes.get_mut(&volume) {
                v.0.extend(block);
            }
        }
        self.step()?;
        if let Some(v) = self.volumes.get_mut(&volume) {
            v.1 = true;
        }
        Ok(())
    }

    fn read_record(&self, copy: usize) -> Vec<u8> {
        self.records[copy % 2].clone()
    }

    fn write_record(&mut self, copy: usize, data: &[u8]) -> Result<(), WriteFailed> {
        let record = copy % 2;
        self.step()?;
        // Worst case: the old copy is gone before the new one is there.
        self.records[record].clear();
        for block in data.chunks(BLOCK) {
            self.step()?;
            self.records[record].extend(block);
        }
        Ok(())
    }
}

/// Signs text with a fixed key, for tests and demonstrations. Returns the signature and the public key.
///
/// The private key is in this source file, so nothing real may ever trust it.
pub fn sign_with_test_key(text: &[u8]) -> ([u8; 64], [u8; 32]) {
    use ed25519_dalek::{Signer, SigningKey};
    let key = SigningKey::from_bytes(&[0x5e; 32]);
    (key.sign(text).to_bytes(), key.verifying_key().to_bytes())
}
