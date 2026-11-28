//! User-provided keys. SaveBridge ships none and derives none from vendor
//! secrets: every key here comes from a `keys.json` (or the Key Manager) that
//! the user made from their own console. Keys never appear in logs, JSON
//! output or `Debug`; only a short fingerprint does.

use std::path::{Path, PathBuf};

use crate::crypto::sha256;
use crate::error::{sb, Code, Result, SbError};
use crate::json::{self, Value};
use crate::util::{hex, unhex};

#[derive(Clone, Default)]
pub struct KeyBundle {
    /// A decrypted save key (the 32 bytes a console-side export writes as
    /// `crypto_vault.bin` / `dec_pfsSK.Key`): the EKPFS the PFS keys come from.
    pub pfs_ekpfs: Option<[u8; 32]>,
    /// Or the XTS keys themselves.
    pub pfs_data_key: Option<[u8; 16]>,
    pub pfs_tweak_key: Option<[u8; 16]>,
    /// The console's sealed-key keys (`pfsSKKey__EncKey`, `pfsSKKey__SignKey`).
    pub sealed_key_enc_key: Option<[u8; 16]>,
    pub sealed_key_sign_key: Option<[u8; 32]>,
    /// Keystone HMAC keys (passcode fingerprint key, keystone digest key).
    pub keystone_passcode_secret: Option<[u8; 32]>,
    pub keystone_ks_secret: Option<[u8; 32]>,
    /// The application's 32-character passcode, when known.
    pub passcode: Option<String>,
    /// Per-save EKPFS, by `TITLEID/DIRNAME` or by the image's file name.
    pub vaults: Vec<(String, [u8; 32])>,
    pub source: Option<PathBuf>,
}

impl std::fmt::Debug for KeyBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KeyBundle({})", self.loaded_names().join(", "))
    }
}

/// First 4 bytes of SHA-256(key), to tell keys apart without showing them.
pub fn fingerprint(key: &[u8]) -> String {
    hex(&sha256(key)[..4])
}

fn field<const N: usize>(v: &Value, names: &[&str]) -> Result<Option<[u8; N]>> {
    for n in names {
        if let Some(s) = v.get(n).and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            let bytes = unhex(s).ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("keys: {n} is not hex")))?;
            let arr: [u8; N] = bytes.try_into().map_err(|b: Vec<u8>| {
                sb(Code::INVALID_ARGUMENT, format!("keys: {n} must be {N} bytes ({} hex digits), got {} bytes", N * 2, b.len()))
            })?;
            return Ok(Some(arr));
        }
    }
    Ok(None)
}

impl KeyBundle {
    pub fn is_empty(&self) -> bool {
        self.loaded_names().is_empty()
    }

    /// Parses a keys.json. Accepted shape: `{"ps": {...}}` or the same keys
    /// at the top level; hex strings; `vaults` as an object.
    pub fn from_json(v: &Value) -> Result<KeyBundle> {
        let ps = v.get("ps").or_else(|| v.get("ps5")).unwrap_or(v);
        let mut k = KeyBundle {
            pfs_ekpfs: field::<32>(ps, &["pfs_ekpfs", "ekpfs", "crypto_vault", "decrypted_sealed_key"])?,
            pfs_data_key: field::<16>(ps, &["pfs_data_key", "data_key"])?,
            pfs_tweak_key: field::<16>(ps, &["pfs_tweak_key", "tweak_key"])?,
            sealed_key_enc_key: field::<16>(ps, &["sealed_key_enc_key", "pfsSKKey__EncKey"])?,
            // An HMAC key is zero-padded to the block size anyway, so a 16-byte
            // sign key and the same key padded to 32 bytes give the same MAC.
            sealed_key_sign_key: match field::<16>(ps, &["sealed_key_sign_key", "pfsSKKey__SignKey"]) {
                Ok(Some(k16)) => {
                    let mut k = [0u8; 32];
                    k[..16].copy_from_slice(&k16);
                    Some(k)
                }
                _ => field::<32>(ps, &["sealed_key_sign_key", "pfsSKKey__SignKey"])?,
            },
            keystone_passcode_secret: field::<32>(ps, &["keystone_passcode_secret"])?,
            keystone_ks_secret: field::<32>(ps, &["keystone_ks_secret"])?,
            passcode: ps.get("passcode").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
            vaults: Vec::new(),
            source: None,
        };
        if let Some(Value::Obj(m)) = ps.get("vaults") {
            for (name, val) in m {
                let s = val.as_str().ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("keys: vault {name} is not a string")))?;
                let b: [u8; 32] = unhex(s)
                    .and_then(|b| b.try_into().ok())
                    .ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("keys: vault {name} must be 32 bytes of hex")))?;
                k.vaults.push((name.clone(), b));
            }
        }
        if k.pfs_data_key.is_some() != k.pfs_tweak_key.is_some() {
            return Err(sb(Code::INVALID_ARGUMENT, "keys: give both pfs_data_key and pfs_tweak_key, or neither"));
        }
        if k.sealed_key_enc_key.is_some() != k.sealed_key_sign_key.is_some() {
            return Err(sb(Code::INVALID_ARGUMENT, "keys: give both sealed_key_enc_key and sealed_key_sign_key, or neither"));
        }
        Ok(k)
    }

    pub fn load(path: &Path) -> Result<KeyBundle> {
        let text = std::fs::read_to_string(path).map_err(|e| SbError::io(e, path))?;
        let v = json::parse(&text).map_err(|e| sb(Code::INVALID_ARGUMENT, format!("{}: {e}", path.display())))?;
        let mut k = KeyBundle::from_json(&v)?;
        k.source = Some(path.to_path_buf());
        Ok(k)
    }

    /// Serializes for the user's own keys.json (the only place keys are written).
    pub fn to_json_secret(&self) -> Value {
        let mut ps = Value::obj();
        let mut put = |name: &str, k: Option<&[u8]>| {
            if let Some(k) = k {
                ps.set(name, hex(k));
            }
        };
        put("pfs_ekpfs", self.pfs_ekpfs.as_ref().map(|k| &k[..]));
        put("pfs_data_key", self.pfs_data_key.as_ref().map(|k| &k[..]));
        put("pfs_tweak_key", self.pfs_tweak_key.as_ref().map(|k| &k[..]));
        put("sealed_key_enc_key", self.sealed_key_enc_key.as_ref().map(|k| &k[..]));
        put("sealed_key_sign_key", self.sealed_key_sign_key.as_ref().map(|k| &k[..]));
        put("keystone_passcode_secret", self.keystone_passcode_secret.as_ref().map(|k| &k[..]));
        put("keystone_ks_secret", self.keystone_ks_secret.as_ref().map(|k| &k[..]));
        if let Some(p) = &self.passcode {
            ps.set("passcode", p.as_str());
        }
        if !self.vaults.is_empty() {
            ps.set("vaults", Value::Obj(self.vaults.iter().map(|(n, k)| (n.clone(), Value::from(hex(k)))).collect()));
        }
        Value::obj().with("savebridge_keys", 1).with("ps", ps)
    }

    /// Fills what `self` lacks from `other`.
    pub fn merge(&mut self, other: &KeyBundle) {
        macro_rules! fill {
            ($($f:ident),*) => {$( if self.$f.is_none() { self.$f = other.$f.clone(); } )*};
        }
        fill!(pfs_ekpfs, pfs_data_key, pfs_tweak_key, sealed_key_enc_key, sealed_key_sign_key, keystone_passcode_secret, keystone_ks_secret, passcode);
        for (n, k) in &other.vaults {
            if !self.vaults.iter().any(|(m, _)| m == n) {
                self.vaults.push((n.clone(), *k));
            }
        }
    }

    pub fn vault_for(&self, names: &[&str]) -> Option<[u8; 32]> {
        names.iter().find_map(|n| self.vaults.iter().find(|(m, _)| m.eq_ignore_ascii_case(n)).map(|(_, k)| *k))
    }

    pub fn loaded_names(&self) -> Vec<String> {
        let mut v = Vec::new();
        let mut add = |name: &str, present: bool| {
            if present {
                v.push(name.to_string());
            }
        };
        add("pfs_ekpfs", self.pfs_ekpfs.is_some());
        add("pfs_data_key", self.pfs_data_key.is_some());
        add("pfs_tweak_key", self.pfs_tweak_key.is_some());
        add("sealed_key_enc_key", self.sealed_key_enc_key.is_some());
        add("sealed_key_sign_key", self.sealed_key_sign_key.is_some());
        add("keystone_passcode_secret", self.keystone_passcode_secret.is_some());
        add("keystone_ks_secret", self.keystone_ks_secret.is_some());
        add("passcode", self.passcode.is_some());
        for (n, _) in &self.vaults {
            v.push(format!("vault:{n}"));
        }
        v
    }

    /// What is loaded, with fingerprints only (safe to show and log).
    pub fn status_json(&self) -> Value {
        let item = |name: &str, k: Option<&[u8]>, purpose: &str| {
            Value::obj()
                .with("name", name)
                .with("loaded", k.is_some())
                .with("fingerprint", k.map(fingerprint))
                .with("purpose", purpose)
        };
        Value::obj()
            .with(
                "keys",
                Value::Arr(vec![
                    item("pfs_ekpfs", self.pfs_ekpfs.as_ref().map(|k| &k[..]), "decrypt a raw sdimg_ save image"),
                    item("pfs_data_key", self.pfs_data_key.as_ref().map(|k| &k[..]), "decrypt a raw save image (XTS data key)"),
                    item("pfs_tweak_key", self.pfs_tweak_key.as_ref().map(|k| &k[..]), "decrypt a raw save image (XTS tweak key)"),
                    item("sealed_key_enc_key", self.sealed_key_enc_key.as_ref().map(|k| &k[..]), "open the <dir>.bin sealed key"),
                    item("sealed_key_sign_key", self.sealed_key_sign_key.as_ref().map(|k| &k[..]), "check the sealed key's HMAC"),
                    item("keystone_passcode_secret", self.keystone_passcode_secret.as_ref().map(|k| &k[..]), "check the keystone passcode fingerprint"),
                    item("keystone_ks_secret", self.keystone_ks_secret.as_ref().map(|k| &k[..]), "check the keystone digest"),
                ]),
            )
            .with("passcode_loaded", self.passcode.is_some())
            .with("vaults", Value::Arr(self.vaults.iter().map(|(n, k)| Value::obj().with("name", n.as_str()).with("fingerprint", fingerprint(k))).collect()))
            .with("source", self.source.as_ref().map(|p| p.display().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_redact() {
        let v = json::parse(
            r#"{"ps": {"pfs_ekpfs": "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
                       "vaults": {"PPSA01234/SAVE0": "ff112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}}}"#,
        )
        .unwrap();
        let k = KeyBundle::from_json(&v).unwrap();
        assert!(k.pfs_ekpfs.is_some());
        assert!(k.vault_for(&["ppsa01234/save0"]).is_some());
        let dbg = format!("{k:?}");
        assert!(!dbg.contains("0011"), "Debug must not print keys: {dbg}");
        let status = k.status_json().to_string_compact();
        assert!(!status.contains("00112233"), "status must not print keys");
        // round trip through the user's own file
        let again = KeyBundle::from_json(&k.to_json_secret()).unwrap();
        assert_eq!(again.pfs_ekpfs, k.pfs_ekpfs);
        assert_eq!(again.vaults.len(), 1);
    }

    #[test]
    fn rejects_wrong_lengths_and_halves() {
        let bad = json::parse(r#"{"pfs_ekpfs": "0011"}"#).unwrap();
        assert_eq!(KeyBundle::from_json(&bad).unwrap_err().code, Code::INVALID_ARGUMENT);
        let half = json::parse(r#"{"pfs_data_key": "00112233445566778899aabbccddeeff"}"#).unwrap();
        assert!(KeyBundle::from_json(&half).is_err());
    }
}
