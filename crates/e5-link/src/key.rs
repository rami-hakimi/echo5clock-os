//! The secret shared with Home Assistant.

/// The encryption key. It cannot be printed by accident: `Debug` hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkKey([u8; 32]);

impl std::fmt::Debug for LinkKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LinkKey(hidden)")
    }
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

impl LinkKey {
    /// A new random key. Fails if the system has no random numbers; there is no fallback.
    pub fn generate() -> Result<Self, String> {
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(|e| format!("no random numbers: {e}"))?;
        Ok(Self(key))
    }

    /// The raw key, for the handshake only.
    pub(crate) fn raw(&self) -> &[u8; 32] {
        &self.0
    }

    /// The key as Home Assistant wants it typed: base64, 44 characters.
    pub fn reveal(&self) -> String {
        let mut out = String::with_capacity(44);
        for chunk in self.0.chunks(3) {
            let bits = (0..3).fold(0u32, |all, i| all << 8 | u32::from(chunk.get(i).copied().unwrap_or(0)));
            for i in 0..4 {
                let c = if i <= chunk.len() { ALPHABET[(bits >> (18 - 6 * i) & 63) as usize] } else { b'=' };
                out.push(char::from(c));
            }
        }
        out
    }

    /// Reads what [`LinkKey::reveal`] wrote. Refuses anything else, and a key of only zeros.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_suffix('=').filter(|d| d.len() == 43)?;
        let (mut key, mut bits, mut have, mut at) = ([0u8; 32], 0u32, 0, 0);
        for c in digits.bytes() {
            bits = bits << 6 | ALPHABET.iter().position(|a| *a == c)? as u32;
            have += 6;
            if have >= 8 {
                have -= 8;
                key[at] = (bits >> have) as u8;
                at += 1;
                bits &= (1 << have) - 1;
            }
        }
        (bits == 0 && key != [0; 32]).then_some(Self(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_form() {
        // Expected value from Python's base64 module.
        let key = LinkKey(std::array::from_fn(|i| i as u8 * 7 + 1));
        assert_eq!(key.reveal(), "AQgPFh0kKzI5QEdOVVxjanF4f4aNlJuiqbC3vsXM09o=");
        assert_eq!(LinkKey::parse(&key.reveal()), Some(key.clone()));
        assert_eq!(format!("{key:?}"), "LinkKey(hidden)");
        for bad in ["", "=", "AQgP", "AQgPFh0kKzI5QEdOVVxjanF4f4aNlJuiqbC3vsXM09p=", &"A".repeat(44)] {
            assert_eq!(LinkKey::parse(bad), None, "{bad}");
        }
        assert_eq!(LinkKey::parse(&("A".repeat(43) + "=")), None, "all zeros");
    }

    #[test]
    fn keys_differ() {
        assert_ne!(LinkKey::generate().unwrap(), LinkKey::generate().unwrap());
    }
}
