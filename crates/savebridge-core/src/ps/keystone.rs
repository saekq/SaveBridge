//! The 96-byte keystone that binds a save to its application's passcode.
//!
//! ```text
//! 0x00  8 "keystone"           0x08 2 type (2 on PS4; 3 reported for PS5, unverified)
//! 0x0A  2 version = 1          0x0C 20 zero
//! 0x20 32 passcode fingerprint = HMAC-SHA256(keystone_passcode_secret, passcode)
//! 0x40 32 keystone digest      = HMAC-SHA256(keystone_ks_secret, bytes 0x00..0x40)
//! ```
//!
//! Both HMAC keys are Sony's and are not in SaveBridge: checking the digests
//! and generating a keystone only work with keys the user loads. Without
//! them SaveBridge checks the structure and otherwise preserves the file.

use crate::crypto::{ct_eq, hmac_sha256};
use crate::error::{sb, Code, Result};
use crate::json::Value;
use crate::keys::KeyBundle;
use crate::util::hex;

pub const SIZE: usize = 96;
pub const MAGIC: &[u8; 8] = b"keystone";

#[derive(Clone, Debug, PartialEq)]
pub struct Keystone {
    pub kind: u16,
    pub version: u16,
    pub padding_zero: bool,
    pub passcode_digest: [u8; 32],
    pub keystone_digest: [u8; 32],
    pub raw: [u8; SIZE],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    Valid,
    Invalid,
    /// The key needed was not loaded.
    NotChecked,
}

impl Check {
    pub fn as_str(&self) -> &'static str {
        match self {
            Check::Valid => "valid",
            Check::Invalid => "invalid",
            Check::NotChecked => "not checked",
        }
    }
}

impl Keystone {
    pub fn parse(b: &[u8]) -> Result<Keystone> {
        if b.len() != SIZE {
            return Err(sb(Code::KEYSTONE_INVALID, format!("keystone is {} bytes, expected {SIZE}", b.len())));
        }
        if &b[0..8] != MAGIC {
            return Err(sb(Code::KEYSTONE_INVALID, "keystone magic is not \"keystone\""));
        }
        let raw: [u8; SIZE] = b.try_into().unwrap();
        Ok(Keystone {
            kind: u16::from_le_bytes([b[8], b[9]]),
            version: u16::from_le_bytes([b[10], b[11]]),
            padding_zero: b[0x0C..0x20].iter().all(|&x| x == 0),
            passcode_digest: b[0x20..0x40].try_into().unwrap(),
            keystone_digest: b[0x40..0x60].try_into().unwrap(),
            raw,
        })
    }

    pub fn platform(&self) -> &'static str {
        match self.kind {
            2 => "ps4",
            3 => "ps5",
            _ => "unknown",
        }
    }

    pub fn check_digest(&self, keys: &KeyBundle) -> Check {
        match &keys.keystone_ks_secret {
            None => Check::NotChecked,
            Some(k) => {
                if ct_eq(&hmac_sha256(k, &self.raw[..0x40]), &self.keystone_digest) {
                    Check::Valid
                } else {
                    Check::Invalid
                }
            }
        }
    }

    pub fn check_passcode(&self, keys: &KeyBundle) -> Check {
        match (&keys.keystone_passcode_secret, &keys.passcode) {
            (Some(k), Some(p)) => {
                if ct_eq(&hmac_sha256(k, p.as_bytes()), &self.passcode_digest) {
                    Check::Valid
                } else {
                    Check::Invalid
                }
            }
            _ => Check::NotChecked,
        }
    }

    pub fn to_json(&self, keys: &KeyBundle) -> Value {
        Value::obj()
            .with("type", self.kind)
            .with("platform", self.platform())
            .with("version", self.version)
            .with("structure", if self.version == 1 && self.padding_zero && matches!(self.kind, 2 | 3) { "valid" } else { "unusual" })
            .with("digest", self.check_digest(keys).as_str())
            .with("passcode", self.check_passcode(keys).as_str())
            .with("passcode_digest_prefix", hex(&self.passcode_digest[..4]))
    }

    /// Builds a keystone for `passcode` (the generation the SDK's pc2ks
    /// does). Needs both HMAC keys from the user.
    pub fn generate(kind: u16, passcode: &str, keys: &KeyBundle) -> Result<Keystone> {
        let (Some(pk), Some(kk)) = (&keys.keystone_passcode_secret, &keys.keystone_ks_secret) else {
            return Err(sb(Code::KEYS_MISSING, "generating a keystone needs keystone_passcode_secret and keystone_ks_secret"));
        };
        let mut b = [0u8; SIZE];
        b[0..8].copy_from_slice(MAGIC);
        b[8..10].copy_from_slice(&kind.to_le_bytes());
        b[10..12].copy_from_slice(&1u16.to_le_bytes());
        let fp = hmac_sha256(pk, passcode.as_bytes());
        b[0x20..0x40].copy_from_slice(&fp);
        let digest = hmac_sha256(kk, &b[..0x40]);
        b[0x40..0x60].copy_from_slice(&digest);
        Keystone::parse(&b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic test keys (not Sony's): the HMAC choreography is what's tested.
    fn test_keys() -> KeyBundle {
        KeyBundle {
            keystone_passcode_secret: Some([0x11; 32]),
            keystone_ks_secret: Some([0x22; 32]),
            passcode: Some("0123456789abcdef0123456789abcdef".into()),
            ..Default::default()
        }
    }

    #[test]
    fn generate_then_verify() {
        let k = test_keys();
        let ks = Keystone::generate(3, k.passcode.as_deref().unwrap(), &k).unwrap();
        assert_eq!(ks.raw.len(), 96);
        assert_eq!(&ks.raw[..8], b"keystone");
        assert_eq!(ks.platform(), "ps5");
        assert_eq!(ks.check_digest(&k), Check::Valid);
        assert_eq!(ks.check_passcode(&k), Check::Valid);
        // without keys nothing is claimed
        assert_eq!(ks.check_digest(&KeyBundle::default()), Check::NotChecked);
        // a flipped byte breaks the digest
        let mut bad = ks.raw;
        bad[0x21] ^= 1;
        assert_eq!(Keystone::parse(&bad).unwrap().check_digest(&k), Check::Invalid);
        // a different passcode does not match
        let mut other = k.clone();
        other.passcode = Some("ffffffffffffffffffffffffffffffff".into());
        assert_eq!(ks.check_passcode(&other), Check::Invalid);
    }

    #[test]
    fn structure_errors() {
        assert_eq!(Keystone::parse(&[0; 95]).unwrap_err().code, Code::KEYSTONE_INVALID);
        assert_eq!(Keystone::parse(&[0; 96]).unwrap_err().code, Code::KEYSTONE_INVALID);
        assert!(Keystone::generate(2, "x", &KeyBundle::default()).is_err());
    }
}
