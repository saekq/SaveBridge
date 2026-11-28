//! Read-only recognizers for the GTA VI save payloads Leonida documents
//! (`docs/saves.md`): `JSAV` v3 story saves, `ASAV` v1 header + payload
//! records, and the `SLAYER1` packed copy. Only headers are read, to show the
//! slot name, title and time in the library; payloads are moved byte for
//! byte and never decoded. Field confidence follows that document
//! (confirmed / likely); the `ASAV` checksum algorithm is unknown, which is
//! one more reason never to rewrite these files.

use crate::json::Value;
use crate::util::{cstr, le_u32, le_u64, utf16le_to_string};

#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    Jsav { version: u32, code_blocks: u32, script_blocks: u32 },
    Asav { kind: u32, time: u64, title: String, slot: String, payload_size: u32 },
    Slayer { name: String, payload_size: u64, inner: Option<Box<Payload>> },
}

impl Payload {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Payload::Jsav { .. } => "JSAV story save",
            Payload::Asav { kind: 1, .. } => "ASAV story save (packed)",
            Payload::Asav { kind: 2, .. } => "ASAV settings",
            Payload::Asav { kind: 3, .. } => "ASAV profile record",
            Payload::Asav { .. } => "ASAV record",
            Payload::Slayer { .. } => "SLAYER1 packed copy",
        }
    }

    /// The slot name the payload carries (ASAV header, or the ASAV inside SLAYER1).
    pub fn slot_name(&self) -> Option<&str> {
        match self {
            Payload::Asav { slot, .. } if !slot.is_empty() => Some(slot),
            Payload::Slayer { inner: Some(i), .. } => i.slot_name(),
            _ => None,
        }
    }

    pub fn title(&self) -> Option<&str> {
        match self {
            Payload::Asav { title, .. } if !title.is_empty() => Some(title),
            Payload::Slayer { inner: Some(i), .. } => i.title(),
            _ => None,
        }
    }

    pub fn time(&self) -> Option<i64> {
        match self {
            Payload::Asav { time, .. } if *time > 0 => Some(*time as i64),
            Payload::Slayer { inner: Some(i), .. } => i.time(),
            _ => None,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v = Value::obj().with("kind", self.kind_name());
        match self {
            Payload::Jsav { version, code_blocks, script_blocks } => {
                v.set("version", *version);
                v.set("code_blocks", *code_blocks);
                v.set("script_blocks", *script_blocks);
            }
            Payload::Asav { kind, time, title, slot, payload_size } => {
                v.set("asav_kind", *kind);
                v.set("time", *time);
                v.set("title", title.as_str());
                v.set("slot", slot.as_str());
                v.set("payload_size", *payload_size);
            }
            Payload::Slayer { name, payload_size, inner } => {
                v.set("name", name.as_str());
                v.set("payload_size", *payload_size);
                v.set("inner", inner.as_ref().map(|i| i.to_json()));
            }
        }
        v
    }
}

/// Recognizes a payload from its first bytes (at least 0x170 for ASAV).
pub fn recognize(data: &[u8]) -> Option<Payload> {
    if data.len() >= 16 && &data[0..4] == b"JSAV" {
        let version = le_u32(data, 4)?;
        let code_blocks = le_u32(data, 8)?;
        let script_blocks = le_u32(data, 12)?;
        // sanity: the index (20 bytes per entry) must fit in the file
        let entries = (code_blocks as u64 + script_blocks as u64) * 20;
        if version == 3 && 16 + entries <= data.len() as u64 {
            return Some(Payload::Jsav { version, code_blocks, script_blocks });
        }
        return None;
    }
    if data.len() >= 0x170 && &data[0..4] == b"ASAV" && le_u32(data, 4)? == 1 {
        return Some(Payload::Asav {
            kind: le_u32(data, 8)?,
            payload_size: le_u32(data, 0x1C)?,
            time: le_u64(data, 0x20)?,
            title: utf16le_to_string(&data[0x28..0x128]),
            slot: cstr(&data[0x128..0x160]),
        });
    }
    if data.len() >= 16 && &data[0..8] == b"SLAYER1\0" && le_u32(data, 8)? == 1 {
        let n = le_u32(data, 12)? as usize;
        let name = String::from_utf8_lossy(data.get(16..16 + n)?).into_owned();
        let size = le_u64(data, 16 + n)?;
        let inner = data.get(24 + n..).and_then(recognize).map(Box::new);
        return Some(Payload::Slayer { name, payload_size: size, inner });
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A synthetic ASAV header as Leonida's tests build one (no real game data).
    pub fn make_asav(kind: u32, title: &str, slot: &str) -> Vec<u8> {
        let mut d = vec![0u8; 0x170 + 16];
        d[0..4].copy_from_slice(b"ASAV");
        d[4..8].copy_from_slice(&1u32.to_le_bytes());
        d[8..12].copy_from_slice(&kind.to_le_bytes());
        d[0x14..0x18].copy_from_slice(&0x170u32.to_le_bytes());
        let len = d.len() as u32;
        d[0x1C..0x20].copy_from_slice(&len.to_le_bytes());
        d[0x20..0x28].copy_from_slice(&1_764_000_000u64.to_le_bytes());
        for (i, u) in title.encode_utf16().take(127).enumerate() {
            d[0x28 + i * 2..0x2A + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        d[0x128..0x128 + slot.len()].copy_from_slice(slot.as_bytes());
        d
    }

    #[test]
    fn recognizes_synthetic_headers() {
        let a = make_asav(3, "Player", "Player");
        let p = recognize(&a).unwrap();
        assert_eq!(p.slot_name(), Some("Player"));
        assert_eq!(p.kind_name(), "ASAV profile record");
        let mut j = b"JSAV".to_vec();
        j.extend(3u32.to_le_bytes());
        j.extend(1u32.to_le_bytes());
        j.extend(1u32.to_le_bytes());
        j.extend(vec![0u8; 40]);
        assert!(matches!(recognize(&j), Some(Payload::Jsav { code_blocks: 1, .. })));
        let mut s = b"SLAYER1\0".to_vec();
        s.extend(1u32.to_le_bytes());
        s.extend(5u32.to_le_bytes());
        s.extend(b"SLOT0");
        s.extend((a.len() as u64).to_le_bytes());
        s.extend(make_asav(1, "Chapter", "SLOT3"));
        let p = recognize(&s).unwrap();
        assert_eq!(p.slot_name(), Some("SLOT3"));
        assert_eq!(p.title(), Some("Chapter"));
        assert!(recognize(b"random bytes here, nothing to see").is_none());
    }
}
