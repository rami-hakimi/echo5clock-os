//! The signed description of an update.
//!
//! The signature covers the exact bytes and is checked before anything in them is read.

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

/// SHA-256 of `data`.
pub fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Size and hash of one image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    /// Bytes.
    pub size: u64,
    /// SHA-256.
    pub sha256: [u8; 32],
}

impl Image {
    /// Describes `data`.
    pub fn of(data: &[u8]) -> Self {
        Self { size: data.len() as u64, sha256: digest(data) }
    }

    /// Whether `data` is this image.
    pub fn matches(&self, data: &[u8]) -> bool {
        data.len() as u64 == self.size && digest(data) == self.sha256
    }
}

/// A checked manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// Increases with every release.
    pub version: u32,
    /// Not to be installed after this time, in seconds since 1970.
    pub expires: i64,
    /// Kernel image.
    pub boot: Image,
    /// Root file system.
    pub system: Image,
}

/// Why an update was not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The signature does not match.
    Signature,
    /// The text is not a valid manifest.
    Format,
    /// For another product.
    Product,
    /// Not newer than what is installed.
    NotNewer,
    /// Past its expiry date.
    Expired,
    /// The time is not known, so expiry cannot be checked.
    TimeUnknown,
    /// An image is larger than its volume.
    TooLarge,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Signature => "signature does not match",
            Self::Format => "manifest is damaged",
            Self::Product => "update is for another product",
            Self::NotNewer => "update is not newer",
            Self::Expired => "update has expired",
            Self::TimeUnknown => "time is not known yet",
            Self::TooLarge => "image does not fit",
        })
    }
}

impl std::error::Error for Refusal {}

const HEADER: &str = "echo5clock-update 1";
const PRODUCT: &str = "cheesecake";
const MAX_TEXT: usize = 1024;

/// Volume sizes in bytes (53 and 508 blocks of 252 KiB). Sources: `docs/phase-1-research.md` section 4.
pub const BOOT_MAX: u64 = 13_676_544;
/// See [`BOOT_MAX`].
pub const SYSTEM_MAX: u64 = 131_088_384;

impl Manifest {
    /// The text to sign.
    pub fn to_text(&self) -> String {
        let image = |name, i: &Image| format!("{name} {} {}\n", i.size, hex(&i.sha256));
        format!(
            "{HEADER}\nproduct {PRODUCT}\nversion {}\nexpires {}\n{}{}",
            self.version,
            self.expires,
            image("boot", &self.boot),
            image("system", &self.system)
        )
    }

    /// Checks signature, product, version, expiry and sizes, in that order.
    pub fn verify(
        text: &[u8],
        signature: &[u8; 64],
        key: &[u8; 32],
        installed: u32,
        now: Option<i64>,
    ) -> Result<Self, Refusal> {
        let key = VerifyingKey::from_bytes(key).map_err(|_| Refusal::Signature)?;
        key.verify_strict(text, &Signature::from_bytes(signature)).map_err(|_| Refusal::Signature)?;
        let manifest = Self::parse(text)?;
        if manifest.version <= installed {
            return Err(Refusal::NotNewer);
        }
        if now.ok_or(Refusal::TimeUnknown)? > manifest.expires {
            return Err(Refusal::Expired);
        }
        if manifest.boot.size > BOOT_MAX || manifest.system.size > SYSTEM_MAX {
            return Err(Refusal::TooLarge);
        }
        Ok(manifest)
    }

    /// Reads exactly the lines [`Manifest::to_text`] writes.
    fn parse(text: &[u8]) -> Result<Self, Refusal> {
        let text = std::str::from_utf8(text).ok().filter(|t| t.len() <= MAX_TEXT).ok_or(Refusal::Format)?;
        let mut lines = text.strip_suffix('\n').ok_or(Refusal::Format)?.split('\n');
        let mut field = |key: &str| {
            let line = lines.next().ok_or(Refusal::Format)?;
            line.strip_prefix(key).and_then(|v| v.strip_prefix(' ')).ok_or(Refusal::Format)
        };
        if field("echo5clock-update")? != "1" {
            return Err(Refusal::Format);
        }
        if field("product")? != PRODUCT {
            return Err(Refusal::Product);
        }
        let manifest = Self {
            version: field("version")?.parse().map_err(|_| Refusal::Format)?,
            expires: field("expires")?.parse().map_err(|_| Refusal::Format)?,
            boot: read_image(field("boot")?).ok_or(Refusal::Format)?,
            system: read_image(field("system")?).ok_or(Refusal::Format)?,
        };
        // One spelling only: no extra lines, plus signs or leading zeros.
        if lines.next().is_some() || manifest.to_text() != text { Err(Refusal::Format) } else { Ok(manifest) }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn read_image(text: &str) -> Option<Image> {
    let (size, hash) = text.split_once(' ')?;
    if hash.len() != 64 || !hash.is_ascii() {
        return None;
    }
    let mut sha256 = [0; 32];
    for (byte, pair) in sha256.iter_mut().zip(hash.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(Image { size: size.parse().ok()?, sha256 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const NOW: Option<i64> = Some(1_800_000_000);

    fn manifest() -> Manifest {
        Manifest { version: 5, expires: 1_900_000_000, boot: Image::of(b"kernel"), system: Image::of(b"root") }
    }

    fn check(text: &str, installed: u32, now: Option<i64>) -> Result<Manifest, Refusal> {
        let key = SigningKey::from_bytes(&[7; 32]);
        let signature = key.sign(text.as_bytes()).to_bytes();
        Manifest::verify(text.as_bytes(), &signature, &key.verifying_key().to_bytes(), installed, now)
    }

    #[test]
    fn known_hash() {
        // FIPS 180-2 example.
        assert_eq!(hex(&digest(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn known_signature() {
        // RFC 8032 section 7.1, test 1: an empty message.
        let read = |t: &str| -> Vec<u8> {
            t.as_bytes().chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap()).collect()
        };
        let key = read("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        let sig = read(concat!(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155",
            "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        ));
        let verify = |text: &[u8]| {
            Manifest::verify(text, sig.as_slice().try_into().unwrap(), key.as_slice().try_into().unwrap(), 0, NOW)
        };
        assert_eq!(verify(b""), Err(Refusal::Format), "the signature passes, the empty text does not");
        assert_eq!(verify(b"x"), Err(Refusal::Signature));
    }

    #[test]
    fn accepts_a_good_manifest() {
        assert_eq!(check(&manifest().to_text(), 4, NOW), Ok(manifest()));
    }

    #[test]
    fn refuses_for_the_right_reason() {
        let text = manifest().to_text();
        assert_eq!(check(&text, 5, NOW), Err(Refusal::NotNewer));
        assert_eq!(check(&text, 9, NOW), Err(Refusal::NotNewer));
        assert_eq!(check(&text, 4, None), Err(Refusal::TimeUnknown));
        assert_eq!(check(&text, 4, Some(1_900_000_001)), Err(Refusal::Expired));
        assert_eq!(check(&text.replace("cheesecake", "cannoli"), 4, NOW), Err(Refusal::Product));
        let mut large = manifest();
        large.system.size = SYSTEM_MAX + 1;
        assert_eq!(check(&large.to_text(), 4, NOW), Err(Refusal::TooLarge));
    }

    #[test]
    fn refuses_other_spellings() {
        let text = manifest().to_text();
        for bad in [
            text.replace("version 5", "version 05"),
            text.replace("version 5", "version +5"),
            text.replace('\n', "\r\n"),
            format!("{text}extra 1\n"),
            text.trim_end().into(),
            text.replace("update 1", "update 2"),
            String::new(),
        ] {
            assert_eq!(check(&bad, 4, NOW), Err(Refusal::Format), "{bad:?}");
        }
    }

    #[test]
    fn every_changed_bit_breaks_the_signature() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let text = manifest().to_text().into_bytes();
        let signature = key.sign(&text).to_bytes();
        let public = key.verifying_key().to_bytes();
        for i in 0..text.len() {
            let mut bad = text.clone();
            bad[i] ^= 1;
            assert_eq!(Manifest::verify(&bad, &signature, &public, 0, NOW), Err(Refusal::Signature));
        }
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes();
        assert_eq!(Manifest::verify(&text, &signature, &other, 0, NOW), Err(Refusal::Signature));
    }
}
