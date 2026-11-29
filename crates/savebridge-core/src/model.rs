//! The neutral save model (the in-memory form of SBIF).
//!
//! A [`SaveSet`] is what a reader produces and a writer consumes: the slots
//! (an Xbox container, a PlayStation save directory), each with its game
//! payload [`Blob`]s, plus the platform's own system files kept apart so they
//! never leak into another platform's containers.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::crypto::{sha256, sha256_file, Sha256};
use crate::error::{Note, Result, SbError};
use crate::json::Value;
use crate::util::hex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    Ps5,
    Ps4,
    Xbox,
    Pc,
    Neutral,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Ps5 => "ps5",
            Platform::Ps4 => "ps4",
            Platform::Xbox => "xbox",
            Platform::Pc => "pc",
            Platform::Neutral => "neutral",
        }
    }
    pub fn parse(s: &str) -> Option<Platform> {
        Some(match s {
            "ps5" => Platform::Ps5,
            "ps4" => Platform::Ps4,
            "xbox" => Platform::Xbox,
            "pc" => Platform::Pc,
            "neutral" => Platform::Neutral,
            _ => return None,
        })
    }
    /// PlayStation-family saves share descriptors (param.sfo, keystone).
    pub fn is_playstation(self) -> bool {
        matches!(self, Platform::Ps5 | Platform::Ps4)
    }
}

/// Where a blob's bytes are. Readers avoid copying: a file on disk, or a
/// range of one (SBIF data region, PFS image extent list resolved to memory).
#[derive(Clone, Debug)]
pub enum BlobData {
    Mem(Arc<Vec<u8>>),
    File(PathBuf),
    FileRange { path: PathBuf, offset: u64, len: u64 },
}

impl BlobData {
    pub fn mem(v: Vec<u8>) -> BlobData {
        BlobData::Mem(Arc::new(v))
    }

    pub fn read(&self) -> Result<Vec<u8>> {
        match self {
            BlobData::Mem(v) => Ok(v.as_ref().clone()),
            BlobData::File(p) => std::fs::read(p).map_err(|e| SbError::io(e, p)),
            BlobData::FileRange { path, offset, len } => {
                use std::io::{Read, Seek, SeekFrom};
                let mut f = std::fs::File::open(path).map_err(|e| SbError::io(e, path))?;
                f.seek(SeekFrom::Start(*offset)).map_err(|e| SbError::io(e, path))?;
                let mut buf = vec![0u8; *len as usize];
                f.read_exact(&mut buf).map_err(|e| SbError::io(e, path))?;
                Ok(buf)
            }
        }
    }

    /// At most `len` bytes from `offset` (fewer at the end; none past it).
    pub fn read_range(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        let (path, base, total) = match self {
            BlobData::Mem(v) => {
                let start = (offset as usize).min(v.len());
                return Ok(v[start..(start.saturating_add(len)).min(v.len())].to_vec());
            }
            BlobData::File(p) => (p, 0, std::fs::metadata(p).map_err(|e| SbError::io(e, p))?.len()),
            BlobData::FileRange { path, offset: o, len: l } => (path, *o, *l),
        };
        if offset >= total {
            return Ok(Vec::new());
        }
        let n = (len as u64).min(total - offset) as usize;
        let mut f = std::fs::File::open(path).map_err(|e| SbError::io(e, path))?;
        f.seek(SeekFrom::Start(base + offset)).map_err(|e| SbError::io(e, path))?;
        let mut buf = Vec::with_capacity(n);
        f.take(n as u64).read_to_end(&mut buf).map_err(|e| SbError::io(e, path))?;
        Ok(buf)
    }

    /// Streams the bytes into `out` without holding them all in memory.
    /// Copies the bytes into `out`, counted for progress (see [`crate::progress`]).
    pub fn copy_into(&self, out: &mut dyn std::io::Write) -> Result<u64> {
        use std::io::{Read, Seek, SeekFrom, Write as _};
        let mut out = crate::progress::Counted { inner: out };
        match self {
            BlobData::Mem(v) => {
                out.write_all(v)?;
                Ok(v.len() as u64)
            }
            BlobData::File(p) => {
                let mut f = std::fs::File::open(p).map_err(|e| SbError::io(e, p))?;
                Ok(std::io::copy(&mut f, &mut out)?)
            }
            BlobData::FileRange { path, offset, len } => {
                let mut f = std::fs::File::open(path).map_err(|e| SbError::io(e, path))?;
                f.seek(SeekFrom::Start(*offset))?;
                Ok(std::io::copy(&mut f.take(*len), &mut out)?)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Blob {
    /// Blob name (Xbox) or path relative to the save directory with `/` (PlayStation).
    pub name: String,
    pub data: BlobData,
    pub size: u64,
    pub sha256: [u8; 32],
    pub modified: Option<i64>,
}

impl Blob {
    pub fn from_bytes(name: impl Into<String>, bytes: Vec<u8>) -> Blob {
        let sha = sha256(&bytes);
        Blob { name: name.into(), size: bytes.len() as u64, sha256: sha, data: BlobData::mem(bytes), modified: None }
    }

    /// A blob backed by a whole file; hashes it now (streamed).
    pub fn from_file(name: impl Into<String>, path: &Path) -> Result<Blob> {
        let meta = std::fs::metadata(path).map_err(|e| SbError::io(e, path))?;
        let sha = sha256_file(path).map_err(|e| SbError::io(e, path))?;
        Ok(Blob {
            name: name.into(),
            size: meta.len(),
            sha256: sha,
            data: BlobData::File(path.to_path_buf()),
            modified: meta.modified().ok().map(crate::util::system_time_unix),
        })
    }

    pub fn read(&self) -> Result<Vec<u8>> {
        self.data.read()
    }

    pub fn sha_hex(&self) -> String {
        hex(&self.sha256)
    }

    /// Re-reads the bytes and checks them against the recorded hash.
    pub fn verify(&self) -> Result<bool> {
        Ok(sha256(&self.read()?) == self.sha256)
    }

    pub fn summary_json(&self) -> Value {
        Value::obj()
            .with("name", self.name.as_str())
            .with("size", self.size)
            .with("sha256", self.sha_hex())
            .with("modified", self.modified)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Slot {
    /// Container name (Xbox) or save directory name (PlayStation).
    pub name: String,
    pub display_name: String,
    pub subtitle: String,
    pub detail: String,
    pub modified: Option<i64>,
    /// The game's own data.
    pub blobs: Vec<Blob>,
    /// Platform system files (e.g. `sce_sys/param.sfo`, `sce_sys/keystone`,
    /// `sce_sys/icon0.png`); only writers of the same platform family use them.
    pub system: Vec<Blob>,
    /// Format-specific facts kept for a faithful round trip (ETags, versions...).
    pub meta: Value,
}

impl Slot {
    pub fn new(name: impl Into<String>) -> Slot {
        Slot { name: name.into(), meta: Value::obj(), ..Default::default() }
    }

    pub fn total_size(&self) -> u64 {
        self.blobs.iter().map(|b| b.size).sum()
    }

    pub fn blob(&self, name: &str) -> Option<&Blob> {
        self.blobs.iter().find(|b| b.name == name)
    }

    pub fn system_file(&self, name: &str) -> Option<&Blob> {
        self.system.iter().find(|b| b.name.eq_ignore_ascii_case(name))
    }

    pub fn icon(&self) -> Option<&Blob> {
        self.system_file("sce_sys/icon0.png").or_else(|| self.system_file("thumbnail.png"))
    }

    pub fn sort(&mut self) {
        self.blobs.sort_by(|a, b| a.name.cmp(&b.name));
        self.system.sort_by(|a, b| a.name.cmp(&b.name));
    }
}

/// Identifiers of the title, as far as the source knows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TitleIds {
    /// PlayStation title id (`PPSA01234`, `CUSA01234`).
    pub ps_title_id: Option<String>,
    /// Xbox title id, 8 hex digits upper case (`7952987A`).
    pub xbox_title_id: Option<String>,
    /// Package family name / identity name.
    pub package: Option<String>,
    /// Service configuration id the title passes to XGameSave (provider folder).
    pub scid: Option<String>,
    /// Game name when known (profile, param.json).
    pub name: Option<String>,
}

impl TitleIds {
    pub fn to_json(&self) -> Value {
        Value::obj()
            .with("ps_title_id", self.ps_title_id.clone())
            .with("xbox_title_id", self.xbox_title_id.clone())
            .with("package", self.package.clone())
            .with("scid", self.scid.clone())
            .with("name", self.name.clone())
    }

    pub fn from_json(v: &Value) -> TitleIds {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        TitleIds {
            ps_title_id: s("ps_title_id"),
            xbox_title_id: s("xbox_title_id"),
            package: s("package"),
            scid: s("scid"),
            name: s("name"),
        }
    }

    /// Fills unknown fields from `other`.
    pub fn merge_from(&mut self, other: &TitleIds) {
        fn fill(a: &mut Option<String>, b: &Option<String>) {
            if a.is_none() {
                a.clone_from(b);
            }
        }
        fill(&mut self.ps_title_id, &other.ps_title_id);
        fill(&mut self.xbox_title_id, &other.xbox_title_id);
        fill(&mut self.package, &other.package);
        fill(&mut self.scid, &other.scid);
        fill(&mut self.name, &other.name);
    }
}

#[derive(Clone, Debug)]
pub struct SaveSet {
    /// Id of the format that read it (`ps5-folder`, `wgs`, `scarlett`...).
    pub format: String,
    pub platform: Platform,
    pub source_path: Option<PathBuf>,
    pub title: TitleIds,
    pub slots: Vec<Slot>,
    /// Format-specific facts of the whole store (package name, root GUID...).
    pub meta: Value,
    /// Findings collected while reading.
    pub notes: Vec<Note>,
}

impl SaveSet {
    pub fn new(format: &str, platform: Platform) -> SaveSet {
        SaveSet {
            format: format.to_string(),
            platform,
            source_path: None,
            title: TitleIds::default(),
            slots: Vec::new(),
            meta: Value::obj(),
            notes: Vec::new(),
        }
    }

    pub fn total_size(&self) -> u64 {
        self.slots.iter().map(Slot::total_size).sum()
    }

    pub fn blob_count(&self) -> usize {
        self.slots.iter().map(|s| s.blobs.len()).sum()
    }

    pub fn slot(&self, name: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.name == name)
    }

    pub fn sort(&mut self) {
        for s in &mut self.slots {
            s.sort();
        }
        self.slots.sort_by(|a, b| a.name.cmp(&b.name));
    }

    /// Hash of the game state independent of container format: slot names,
    /// blob names and blob contents (SHA-256 over a canonical listing).
    /// Display names, timestamps and platform system files are left out.
    pub fn semantic_hash(&self) -> [u8; 32] {
        let mut slots: Vec<&Slot> = self.slots.iter().collect();
        slots.sort_by(|a, b| a.name.cmp(&b.name));
        let mut h = Sha256::new();
        h.update(b"SBIF-semantic-v1\0");
        for s in slots {
            h.update(&(s.name.len() as u64).to_le_bytes());
            h.update(s.name.as_bytes());
            let mut blobs: Vec<&Blob> = s.blobs.iter().collect();
            blobs.sort_by(|a, b| a.name.cmp(&b.name));
            h.update(&(blobs.len() as u64).to_le_bytes());
            for b in blobs {
                h.update(&(b.name.len() as u64).to_le_bytes());
                h.update(b.name.as_bytes());
                h.update(&b.size.to_le_bytes());
                h.update(&b.sha256);
            }
        }
        h.finalize()
    }

    /// Hash of the payload bytes alone (sorted blob hashes), unchanged by
    /// renaming slots or blobs: used to verify mapped conversions.
    pub fn content_hash(&self) -> [u8; 32] {
        let mut all: Vec<[u8; 32]> = self.slots.iter().flat_map(|s| s.blobs.iter().map(|b| b.sha256)).collect();
        all.sort();
        let mut h = Sha256::new();
        h.update(b"SBIF-content-v1\0");
        for x in all {
            h.update(&x);
        }
        h.finalize()
    }

    /// A summary for the UI and `--json` output (no blob bytes).
    pub fn summary_json(&self) -> Value {
        let slots: Vec<Value> = self
            .slots
            .iter()
            .map(|s| {
                Value::obj()
                    .with("name", s.name.as_str())
                    .with("display_name", s.display_name.as_str())
                    .with("subtitle", s.subtitle.as_str())
                    .with("detail", s.detail.as_str())
                    .with("modified", s.modified)
                    .with("size", s.total_size())
                    .with("blobs", Value::Arr(s.blobs.iter().map(Blob::summary_json).collect()))
                    .with("system", Value::Arr(s.system.iter().map(Blob::summary_json).collect()))
                    .with("has_icon", s.icon().is_some())
                    .with("meta", s.meta.clone())
            })
            .collect();
        Value::obj()
            .with("format", self.format.as_str())
            .with("platform", self.platform.as_str())
            .with("source_path", self.source_path.as_ref().map(|p| p.display().to_string()))
            .with("title", self.title.to_json())
            .with("slot_count", self.slots.len())
            .with("blob_count", self.blob_count())
            .with("total_size", self.total_size())
            .with("semantic_hash", hex(&self.semantic_hash()))
            .with("content_hash", hex(&self.content_hash()))
            .with("slots", Value::Arr(slots))
            .with("meta", self.meta.clone())
            .with("notes", Value::Arr(self.notes.iter().map(Note::to_json).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(slots: &[(&str, &[(&str, &[u8])])]) -> SaveSet {
        let mut s = SaveSet::new("test", Platform::Neutral);
        for (name, blobs) in slots {
            let mut slot = Slot::new(*name);
            for (b, data) in blobs.iter() {
                slot.blobs.push(Blob::from_bytes(*b, data.to_vec()));
            }
            s.slots.push(slot);
        }
        s
    }

    #[test]
    fn semantic_hash_ignores_order_but_not_names_or_bytes() {
        let a = set(&[("s1", &[("a", b"1"), ("b", b"2")]), ("s2", &[("c", b"3")])]);
        let b = set(&[("s2", &[("c", b"3")]), ("s1", &[("b", b"2"), ("a", b"1")])]);
        assert_eq!(a.semantic_hash(), b.semantic_hash());
        let renamed = set(&[("s1", &[("a", b"1"), ("x", b"2")]), ("s2", &[("c", b"3")])]);
        assert_ne!(a.semantic_hash(), renamed.semantic_hash());
        assert_eq!(a.content_hash(), renamed.content_hash());
        let changed = set(&[("s1", &[("a", b"1"), ("b", b"9")]), ("s2", &[("c", b"3")])]);
        assert_ne!(a.content_hash(), changed.content_hash());
        // A duplicated blob must not cancel out (the spec's xor of FNV hashes would).
        let dup = set(&[("s", &[("a", b"1"), ("b", b"1")])]);
        let none = set(&[("s", &[])]);
        assert_ne!(dup.content_hash(), none.content_hash());
    }
}
