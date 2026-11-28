//! PARAM.SFO (PSF): the descriptor in a PlayStation save's `sce_sys`. PS5
//! saves keep it too (`sce_sys/param.sfo`, which save managers preserve);
//! the `param.json` a PS5 *game* carries is a different file.
//!
//! ```text
//! 0x00 u32 magic "\0PSF"   0x04 u32 version 0x0101
//! 0x08 u32 key table start 0x0C u32 data table start  0x10 u32 entry count
//! 0x14 entries, 16 bytes: u16 key offset, u16 format (0x0004 utf8-S, 0x0204 utf8, 0x0404 int32),
//!      u32 used length, u32 max length, u32 data offset
//! key table: NUL-terminated keys, sorted, padded to 4 bytes; data table: max-length slots
//! ```

use crate::json::Value;
use crate::util::{hex, le_u16, le_u32};

pub const MAGIC: [u8; 4] = *b"\0PSF";
pub const FMT_UTF8S: u16 = 0x0004;
pub const FMT_UTF8: u16 = 0x0204;
pub const FMT_INT32: u16 = 0x0404;

#[derive(Clone, Debug, PartialEq)]
pub enum SfoValue {
    Int(u32),
    /// utf8, stored with a NUL terminator.
    Str(String),
    /// utf8-S: raw bytes (ACCOUNT_ID, PARAMS, SAVEDATA_BLOCKS).
    Bytes(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SfoEntry {
    pub key: String,
    pub value: SfoValue,
    pub max_len: u32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sfo {
    pub version: u32,
    pub entries: Vec<SfoEntry>,
}

impl Sfo {
    pub fn parse(b: &[u8]) -> Option<Sfo> {
        if b.len() < 0x14 || b[0..4] != MAGIC {
            return None;
        }
        let version = le_u32(b, 4)?;
        let key_start = le_u32(b, 8)? as usize;
        let data_start = le_u32(b, 12)? as usize;
        let count = le_u32(b, 16)? as usize;
        if count > 4096 || key_start > b.len() || data_start > b.len() {
            return None;
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let e = 0x14 + i * 16;
            let key_off = le_u16(b, e)? as usize;
            let fmt = le_u16(b, e + 2)?;
            let len = le_u32(b, e + 4)? as usize;
            let max = le_u32(b, e + 8)?;
            let off = le_u32(b, e + 12)? as usize;
            let kpos = key_start.checked_add(key_off)?;
            let kend = kpos + b.get(kpos..)?.iter().position(|&c| c == 0)?;
            let key = std::str::from_utf8(&b[kpos..kend]).ok()?.to_string();
            let dpos = data_start.checked_add(off)?;
            let data = b.get(dpos..dpos.checked_add(len)?)?;
            let value = match fmt {
                FMT_INT32 => SfoValue::Int(le_u32(data, 0)?),
                FMT_UTF8 => {
                    let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
                    SfoValue::Str(String::from_utf8_lossy(&data[..end]).into_owned())
                }
                _ => SfoValue::Bytes(data.to_vec()),
            };
            entries.push(SfoEntry { key, value, max_len: max.max(len as u32) });
        }
        Some(Sfo { version, entries })
    }

    pub fn build(&self) -> Vec<u8> {
        let mut entries = self.entries.clone();
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        let n = entries.len();
        let key_start = 0x14 + 16 * n;
        let mut keys = Vec::new();
        let mut key_offs = Vec::new();
        for e in &entries {
            key_offs.push(keys.len() as u16);
            keys.extend_from_slice(e.key.as_bytes());
            keys.push(0);
        }
        while keys.len() % 4 != 0 {
            keys.push(0);
        }
        let data_start = key_start + keys.len();
        let mut data = Vec::new();
        let mut index = Vec::new();
        for (e, ko) in entries.iter().zip(key_offs) {
            let (fmt, bytes) = match &e.value {
                SfoValue::Int(v) => (FMT_INT32, v.to_le_bytes().to_vec()),
                SfoValue::Str(s) => {
                    let mut b = s.as_bytes().to_vec();
                    b.push(0);
                    (FMT_UTF8, b)
                }
                SfoValue::Bytes(b) => (FMT_UTF8S, b.clone()),
            };
            let mut max = e.max_len.max(bytes.len() as u32);
            max = max.div_ceil(4) * 4;
            index.extend_from_slice(&ko.to_le_bytes());
            index.extend_from_slice(&fmt.to_le_bytes());
            index.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            index.extend_from_slice(&max.to_le_bytes());
            index.extend_from_slice(&(data.len() as u32).to_le_bytes());
            let start = data.len();
            data.extend_from_slice(&bytes);
            data.resize(start + max as usize, 0);
        }
        let mut out = Vec::with_capacity(data_start + data.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&(if self.version == 0 { 0x0101 } else { self.version }).to_le_bytes());
        out.extend_from_slice(&(key_start as u32).to_le_bytes());
        out.extend_from_slice(&(data_start as u32).to_le_bytes());
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend_from_slice(&index);
        out.extend_from_slice(&keys);
        out.extend_from_slice(&data);
        out
    }

    pub fn get(&self, key: &str) -> Option<&SfoValue> {
        self.entries.iter().find(|e| e.key == key).map(|e| &e.value)
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            SfoValue::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn int(&self, key: &str) -> Option<u32> {
        match self.get(key)? {
            SfoValue::Int(v) => Some(*v),
            _ => None,
        }
    }

    pub fn bytes(&self, key: &str) -> Option<&[u8]> {
        match self.get(key)? {
            SfoValue::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn set(&mut self, key: &str, value: SfoValue, max_len: u32) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.key == key) {
            e.value = value;
            e.max_len = e.max_len.max(max_len);
        } else {
            self.entries.push(SfoEntry { key: key.to_string(), value, max_len });
        }
    }

    /// `SAVEDATA_BLOCKS` (8 bytes, little-endian) when present.
    pub fn savedata_blocks(&self) -> Option<u64> {
        let b = self.bytes("SAVEDATA_BLOCKS")?;
        Some(u64::from_le_bytes(b.get(..8)?.try_into().ok()?))
    }

    pub fn account_id(&self) -> Option<u64> {
        let b = self.bytes("ACCOUNT_ID")?;
        Some(u64::from_le_bytes(b.get(..8)?.try_into().ok()?))
    }

    pub fn to_json(&self) -> Value {
        Value::Obj(
            self.entries
                .iter()
                .map(|e| {
                    let v = match &e.value {
                        SfoValue::Int(i) => Value::from(*i),
                        SfoValue::Str(s) => Value::from(s.as_str()),
                        SfoValue::Bytes(b) if b.len() <= 64 => Value::from(format!("hex:{}", hex(b))),
                        SfoValue::Bytes(b) => Value::from(format!("bytes:{}", b.len())),
                    };
                    (e.key.clone(), v)
                })
                .collect(),
        )
    }

    /// A save-data descriptor with the keys a PS4/PS5 save's param.sfo
    /// carries. Used when a save comes from another platform; a save
    /// manager's dummy injection keeps the target console's own instead.
    pub fn synthesize_save(title_id: &str, dir_name: &str, main_title: &str, sub_title: &str, detail: &str, blocks: u64, account_id: u64) -> Sfo {
        let mut s = Sfo { version: 0x0101, entries: Vec::new() };
        s.set("ACCOUNT_ID", SfoValue::Bytes(account_id.to_le_bytes().to_vec()), 8);
        s.set("ATTRIBUTE", SfoValue::Int(0), 4);
        s.set("CATEGORY", SfoValue::Str("sd".into()), 4);
        s.set("DETAIL", SfoValue::Str(truncate(detail, 1023)), 1024);
        s.set("FORMAT", SfoValue::Str("obs".into()), 4);
        s.set("MAINTITLE", SfoValue::Str(truncate(main_title, 127)), 128);
        s.set("PARAMS", SfoValue::Bytes(vec![0; 1024]), 1024);
        s.set("SAVEDATA_BLOCKS", SfoValue::Bytes(blocks.to_le_bytes().to_vec()), 8);
        s.set("SAVEDATA_DIRECTORY", SfoValue::Str(truncate(dir_name, 31)), 32);
        s.set("SAVEDATA_LIST_PARAM", SfoValue::Int(0), 4);
        s.set("SUBTITLE", SfoValue::Str(truncate(sub_title, 127)), 128);
        s.set("TITLE_ID", SfoValue::Str(truncate(title_id, 15)), 16);
        s
    }
}

fn truncate(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// `PPSA01234` → PS5, `CUSA01234` → PS4 (also `PPSA`/`CUSA` lower case).
pub fn platform_of_title_id(id: &str) -> Option<crate::model::Platform> {
    let up = id.to_ascii_uppercase();
    if up.len() == 9 && up[4..].bytes().all(|b| b.is_ascii_digit()) {
        match &up[..4] {
            "PPSA" | "ECAS" => return Some(crate::model::Platform::Ps5),
            "CUSA" | "PCAS" | "PLAS" | "PCJS" | "PCKS" => return Some(crate::model::Platform::Ps4),
            _ => {}
        }
    }
    None
}

pub fn valid_title_id(id: &str) -> bool {
    id.len() == 9 && id[..4].bytes().all(|b| b.is_ascii_uppercase()) && id[4..].bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesize_build_parse() {
        let s = Sfo::synthesize_save("PPSA01234", "AUTOSAVE", "Autosave", "Chapter 3", "Harbor", 1024, 0x1122334455667788);
        let b = s.build();
        assert_eq!(&b[0..4], b"\0PSF");
        let p = Sfo::parse(&b).unwrap();
        assert_eq!(p.str("CATEGORY"), Some("sd"));
        assert_eq!(p.str("TITLE_ID"), Some("PPSA01234"));
        assert_eq!(p.savedata_blocks(), Some(1024));
        assert_eq!(p.account_id(), Some(0x1122334455667788));
        assert_eq!(p.int("SAVEDATA_LIST_PARAM"), Some(0));
        assert_eq!(p.bytes("PARAMS").unwrap().len(), 1024);
        // keys are sorted and the table is 4-byte aligned
        let key_start = le_u32(&b, 8).unwrap() as usize;
        let data_start = le_u32(&b, 12).unwrap() as usize;
        assert_eq!(key_start, 0x14 + 16 * p.entries.len());
        assert_eq!(data_start % 4, 0);
        assert!(b[key_start..].starts_with(b"ACCOUNT_ID\0ATTRIBUTE\0CATEGORY\0"));
        // rebuilding a parsed file gives the same bytes
        assert_eq!(p.build(), b);
    }

    #[test]
    fn rejects_garbage() {
        assert!(Sfo::parse(b"").is_none());
        assert!(Sfo::parse(&[0u8; 64]).is_none());
        let mut b = Sfo::synthesize_save("CUSA00001", "D", "", "", "", 96, 0).build();
        b.truncate(b.len() - 600);
        assert!(Sfo::parse(&b).is_none());
    }

    #[test]
    fn title_ids() {
        assert_eq!(platform_of_title_id("PPSA01234"), Some(crate::model::Platform::Ps5));
        assert_eq!(platform_of_title_id("CUSA09175"), Some(crate::model::Platform::Ps4));
        assert_eq!(platform_of_title_id("XYZ"), None);
        assert!(valid_title_id("PPSA01234") && !valid_title_id("ppsa01234"));
    }
}
