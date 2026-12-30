//! Passwords and keys, kept apart from the ordinary settings so that those can be shown or copied safely.

use crate::wifi::{Network, Passphrase, Ssid};

const HEADER: &str = "echo5clock-secrets 1";

/// What has to be kept secret.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secrets {
    /// The Wi-Fi network that works.
    pub network: Option<Network>,
    /// The Home Assistant key, as text.
    pub link_key: Option<String>,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets(hidden)")
    }
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<String> {
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else { return None };
    let digit = |b: u8| char::from(b).to_digit(16);
    let bytes = pairs.iter().map(|p| Some((digit(p[0])? << 4 | digit(p[1])?) as u8)).collect::<Option<_>>()?;
    String::from_utf8(bytes).ok()
}

impl Secrets {
    /// Writes the file's content.
    pub fn to_text(&self) -> String {
        let mut out = format!("{HEADER}\n");
        if let Some(n) = &self.network {
            out += &format!("wifi {} {}\n", hex(n.ssid.as_str()), hex(n.password.reveal()));
        }
        if let Some(key) = &self.link_key {
            out += &format!("link {key}\n");
        }
        out
    }

    /// Reads the file's content. Damaged lines are left out; `None` if it is another kind of file.
    pub fn from_text(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if text.len() > 1024 || lines.next() != Some(HEADER) {
            return None;
        }
        let mut out = Self::default();
        for line in lines {
            match line.split(' ').collect::<Vec<_>>()[..] {
                ["wifi", ssid, password] => {
                    out.network = (|| {
                        let (ssid, password) = (Ssid::new(&unhex(ssid)?)?, Passphrase::new(&unhex(password)?)?);
                        Some(Network { ssid, password })
                    })();
                }
                ["link", key] => out.link_key = Some(key.into()),
                _ => {}
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let network =
            Network { ssid: Ssid::new("Café Ω").unwrap(), password: Passphrase::new(" a b\"c \\d").unwrap() };
        let s = Secrets { network: Some(network), link_key: Some("abc=".into()) };
        assert_eq!(Secrets::from_text(&s.to_text()), Some(s.clone()));
        assert_eq!(format!("{s:?}"), "Secrets(hidden)");
        assert_eq!(Secrets::from_text("something else"), None);
        let damaged = Secrets::from_text("echo5clock-secrets 1\nwifi 4x 00\nlink abc=\nnonsense\n").unwrap();
        assert_eq!((damaged.network, damaged.link_key.as_deref()), (None, Some("abc=")));
    }

    #[test]
    fn random_damage_never_panics() {
        let text = "echo5clock-secrets 1\nwifi 486f6d65 636f727265637420686f727365\nlink abc=\n";
        let mut seed = 1u64;
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let mut bytes = text.as_bytes().to_vec();
            let at = 21 + (seed >> 33) as usize % (bytes.len() - 21);
            bytes[at] = (seed >> 55) as u8;
            let _ = Secrets::from_text(&String::from_utf8_lossy(&bytes));
        }
    }
}
