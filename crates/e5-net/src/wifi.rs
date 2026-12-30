//! Networks, passwords and what the clock needs from a radio.

/// A network's name: 1 to 32 bytes of text without control characters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ssid(String);

impl Ssid {
    /// Checks a name.
    pub fn new(text: &str) -> Option<Self> {
        ((1..=32).contains(&text.len()) && !text.chars().any(char::is_control)).then(|| Self(text.into()))
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A Wi-Fi password: 8 to 63 printable ASCII characters. `Debug` hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct Passphrase(String);

impl std::fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Passphrase(hidden)")
    }
}

impl Passphrase {
    /// Checks a password.
    pub fn new(text: &str) -> Option<Self> {
        ((8..=63).contains(&text.len()) && text.bytes().all(|b| (b' '..=b'~').contains(&b))).then(|| Self(text.into()))
    }

    /// The password, for the radio and the secrets file only.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

/// A network to join. There is no way to describe one without a password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    /// Name.
    pub ssid: Ssid,
    /// Password.
    pub password: Passphrase,
}

/// How a network protects its traffic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    /// WPA2 or WPA3 with a password.
    Password,
    /// None, or methods that are broken (WEP, WPA1) or need an account. Not joined.
    Unsupported,
}

/// A network the radio can hear.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Name.
    pub ssid: Ssid,
    /// Signal in dBm.
    pub signal: i8,
    /// Protection.
    pub security: Security,
}

/// Why joining failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinError {
    /// Out of range, switched off, or not protected as expected.
    NotFound,
    /// The password was refused.
    WrongPassword,
    /// Joined, but the router gave no address.
    NoAddress,
}

impl std::fmt::Display for JoinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotFound => "Network not found",
            Self::WrongPassword => "Wrong password",
            Self::NoAddress => "The router gave no address",
        })
    }
}

/// Where the radio stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joining {
    /// Not joined and not trying.
    Idle,
    /// Trying.
    Busy,
    /// Joined, with an address.
    Joined,
    /// The attempt failed, or the connection was lost.
    Failed(JoinError),
}

/// What the clock needs from a Wi-Fi radio.
pub trait Radio {
    /// Networks in range, strongest first.
    fn scan(&mut self) -> Vec<Seen>;
    /// Starts joining. It must use WPA2 or WPA3 and must not fall back to an open network of the same name.
    fn join(&mut self, network: &Network);
    /// How that is going.
    fn status(&mut self) -> Joining;
    /// Leaves the network.
    fn leave(&mut self);
    /// Opens the clock's own network, protected by `code`.
    fn open_setup(&mut self, ssid: &Ssid, code: &Passphrase);
    /// Closes it.
    fn close_setup(&mut self);
}

/// Characters of setup codes: none that look alike on a 5-pixel display.
const CODE_LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// A new random code for the setup network: 12 characters, 60 bits.
pub fn setup_code() -> Result<Passphrase, String> {
    let mut random = [0u8; 12];
    getrandom::fill(&mut random).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(Passphrase(random.iter().map(|b| char::from(CODE_LETTERS[usize::from(b % 32)])).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_passwords_are_checked() {
        assert!(Ssid::new("Café 🏠").is_some());
        for bad in ["", "a\nb", "a\0", &"x".repeat(33), &"é".repeat(17)] {
            assert!(Ssid::new(bad).is_none(), "{bad:?}");
        }
        assert!(Passphrase::new("8 letter").is_some() && Passphrase::new(&"x".repeat(63)).is_some());
        for bad in ["", "short", &"x".repeat(64), "pässword", "tab\tinside"] {
            assert!(Passphrase::new(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn passwords_are_not_printed() {
        let network =
            Network { ssid: Ssid::new("Home").unwrap(), password: Passphrase::new("hunter2hunter2").unwrap() };
        assert!(!format!("{network:?}").contains("hunter"));
    }

    #[test]
    fn codes_differ_and_are_valid() {
        let codes: Vec<_> = (0..50).map(|_| setup_code().unwrap()).collect();
        assert!(codes.iter().all(|c| Passphrase::new(c.reveal()).is_some() && c.reveal().len() == 12));
        assert!((1..50).all(|i| !codes[..i].contains(&codes[i])));
    }
}
