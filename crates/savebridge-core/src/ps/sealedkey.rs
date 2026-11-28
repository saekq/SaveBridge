//! The sealed key (`pfsSKKey`, the `<dir>.bin` beside an `sdimg_<dir>` image).
//!
//! ```text
//! 0x00  8 "pfsSKKey"   0x08 2 key set   0x0A 6 zero
//! 0x10 16 IV           0x20 32 encrypted key (AES-128-CBC)
//! 0x40 32 HMAC-SHA256 over 0x00..0x40
//! ```
//!
//! The encryption and sign keys belong to the console that sealed it; only
//! the user can supply them. With them, the decrypted 32 bytes are the key
//! the save image's XTS keys are derived from (see `pfs::keys_from_ekpfs`).

use crate::crypto::{cbc_decrypt, ct_eq, hmac_sha256};
use crate::error::{sb, Code, Result};
use crate::keys::KeyBundle;

pub const SIZE: usize = 96;
pub const MAGIC: &[u8; 8] = b"pfsSKKey";

#[derive(Clone, Debug, PartialEq)]
pub struct SealedKey {
    pub key_set: u16,
    pub iv: [u8; 16],
    pub encrypted: [u8; 32],
    pub mac: [u8; 32],
    pub raw: [u8; SIZE],
}

impl SealedKey {
    pub fn parse(b: &[u8]) -> Result<SealedKey> {
        if b.len() != SIZE || &b[..8] != MAGIC {
            return Err(SealedKey::invalid(b.len()));
        }
        Ok(SealedKey {
            key_set: u16::from_le_bytes([b[8], b[9]]),
            iv: b[0x10..0x20].try_into().unwrap(),
            encrypted: b[0x20..0x40].try_into().unwrap(),
            mac: b[0x40..0x60].try_into().unwrap(),
            raw: b.try_into().unwrap(),
        })
    }

    fn invalid(len: usize) -> crate::error::SbError {
        sb(Code::SEALED_KEY_INVALID, format!("not a pfsSKKey sealed key ({len} bytes)"))
    }

    /// Checks the HMAC and decrypts the key with the user's console keys.
    pub fn unseal(&self, keys: &KeyBundle) -> Result<[u8; 32]> {
        let (Some(enc), Some(sign)) = (&keys.sealed_key_enc_key, &keys.sealed_key_sign_key) else {
            return Err(sb(Code::KEYS_MISSING, "opening a sealed key needs sealed_key_enc_key and sealed_key_sign_key from your console"));
        };
        if !ct_eq(&hmac_sha256(sign, &self.raw[..0x40]), &self.mac) {
            return Err(crate::error::SbError::code(Code::SEALED_KEY_HMAC_MISMATCH));
        }
        let mut k = self.encrypted;
        cbc_decrypt(enc, &self.iv, &mut k);
        Ok(k)
    }

    /// Seals `key` (for building test fixtures; a console seals real ones).
    pub fn seal(key: &[u8; 32], iv: &[u8; 16], key_set: u16, keys: &KeyBundle) -> Result<SealedKey> {
        let (Some(enc), Some(sign)) = (&keys.sealed_key_enc_key, &keys.sealed_key_sign_key) else {
            return Err(sb(Code::KEYS_MISSING, "sealing needs both sealed-key keys"));
        };
        let mut raw = [0u8; SIZE];
        raw[..8].copy_from_slice(MAGIC);
        raw[8..10].copy_from_slice(&key_set.to_le_bytes());
        raw[0x10..0x20].copy_from_slice(iv);
        let mut k = *key;
        crate::crypto::cbc_encrypt(enc, iv, &mut k);
        raw[0x20..0x40].copy_from_slice(&k);
        let mac = hmac_sha256(sign, &raw[..0x40]);
        raw[0x40..0x60].copy_from_slice(&mac);
        SealedKey::parse(&raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_unseal_with_synthetic_keys() {
        let keys = KeyBundle { sealed_key_enc_key: Some([0x33; 16]), sealed_key_sign_key: Some([0x44; 32]), ..Default::default() };
        let secret = [0x5a; 32];
        let sk = SealedKey::seal(&secret, &[0x66; 16], 2, &keys).unwrap();
        assert_eq!(sk.unseal(&keys).unwrap(), secret);
        let mut bad = sk.raw;
        bad[0x25] ^= 1;
        assert_eq!(SealedKey::parse(&bad).unwrap().unseal(&keys).unwrap_err().code, Code::SEALED_KEY_HMAC_MISMATCH);
        assert_eq!(sk.unseal(&KeyBundle::default()).unwrap_err().code, Code::KEYS_MISSING);
        assert_eq!(SealedKey::parse(&[0; 96]).unwrap_err().code, Code::SEALED_KEY_INVALID);
    }
}
