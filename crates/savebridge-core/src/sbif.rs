//! SBIF v1: SaveBridge Intermediate Format, one file.
//!
//! ```text
//! 0x00  8  magic "SBIF\r\n\x1a\n" (catches text-mode transfers, like PNG's)
//! 0x08  2  version major = 1      0x0A  2  version minor = 0
//! 0x0C  4  header size = 0x40
//! 0x10  8  manifest offset        0x18  8  manifest length (UTF-8 JSON)
//! 0x20  8  data offset (4 KiB aligned, so the region can be memory-mapped)
//! 0x28  8  data length
//! 0x30 16  first 16 bytes of SHA-256(manifest)
//! ```
//!
//! The manifest is the save model as JSON (readable with any text tool);
//! every blob is a 16-byte aligned range of the data region, addressed by
//! offset and length, with its SHA-256. A reader maps or seeks; nothing has
//! to be decoded to reach a blob. This joins the two drafts of the spec: the
//! JSON model of Rev. 0 and the binary, mappable layout of Rev. 1.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::crypto::sha256;
use crate::error::{sb, Code, Note, Result, SbError, Severity};
use crate::json::{self, Value};
use crate::model::{Blob, BlobData, Platform, SaveSet, Slot, TitleIds};
use crate::util::{hex, now_unix, rfc3339, unhex_n};

pub const MAGIC: &[u8; 8] = b"SBIF\r\n\x1a\n";
pub const VERSION_MAJOR: u16 = 1;
pub const VERSION_MINOR: u16 = 0;
const HEADER: usize = 0x40;
const DATA_ALIGN: u64 = 0x1000;
const BLOB_ALIGN: u64 = 16;

fn align(v: u64, a: u64) -> u64 {
    v.div_ceil(a) * a
}

fn blob_entry(b: &Blob, offset: u64) -> Value {
    Value::obj()
        .with("name", b.name.as_str())
        .with("size", b.size)
        .with("sha256", b.sha_hex())
        .with("offset", offset)
        .with("modified", b.modified)
        .with("compression", "none")
}

/// Writes `set` as an SBIF file. Blobs are streamed from their sources.
pub fn write_file(set: &SaveSet, path: &Path) -> Result<()> {
    // Lay out the data region first so the manifest can carry offsets.
    let mut offset = 0u64;
    let mut layout: Vec<(u64, &Blob)> = Vec::new();
    let mut slots_json = Vec::new();
    for s in &set.slots {
        let mut blobs = Vec::new();
        for b in &s.blobs {
            blobs.push(blob_entry(b, offset));
            layout.push((offset, b));
            offset = align(offset + b.size, BLOB_ALIGN);
        }
        let mut system = Vec::new();
        for b in &s.system {
            system.push(blob_entry(b, offset));
            layout.push((offset, b));
            offset = align(offset + b.size, BLOB_ALIGN);
        }
        slots_json.push(
            Value::obj()
                .with("name", s.name.as_str())
                .with("display_name", s.display_name.as_str())
                .with("subtitle", s.subtitle.as_str())
                .with("detail", s.detail.as_str())
                .with("modified", s.modified)
                .with("meta", s.meta.clone())
                .with("blobs", Value::Arr(blobs))
                .with("system", Value::Arr(system)),
        );
    }
    let data_len = offset;
    let manifest = Value::obj()
        .with("sbif_version", format!("{VERSION_MAJOR}.{VERSION_MINOR}"))
        .with("generator", concat!("SaveBridge ", env!("CARGO_PKG_VERSION")))
        .with("created", rfc3339(now_unix()))
        .with(
            "source",
            Value::obj()
                .with("format", set.format.as_str())
                .with("platform", set.platform.as_str())
                .with("path", set.source_path.as_ref().map(|p| p.display().to_string())),
        )
        .with("title", set.title.to_json())
        .with("meta", set.meta.clone())
        .with("semantic_hash", hex(&set.semantic_hash()))
        .with("content_hash", hex(&set.content_hash()))
        .with("slots", Value::Arr(slots_json))
        .with("notes", Value::Arr(set.notes.iter().map(Note::to_json).collect()));
    let manifest_bytes = manifest.to_string_pretty().into_bytes();
    let manifest_off = HEADER as u64;
    let data_off = align(manifest_off + manifest_bytes.len() as u64, DATA_ALIGN);

    let mut header = [0u8; HEADER];
    header[0..8].copy_from_slice(MAGIC);
    header[8..10].copy_from_slice(&VERSION_MAJOR.to_le_bytes());
    header[10..12].copy_from_slice(&VERSION_MINOR.to_le_bytes());
    header[12..16].copy_from_slice(&(HEADER as u32).to_le_bytes());
    header[16..24].copy_from_slice(&manifest_off.to_le_bytes());
    header[24..32].copy_from_slice(&(manifest_bytes.len() as u64).to_le_bytes());
    header[32..40].copy_from_slice(&data_off.to_le_bytes());
    header[40..48].copy_from_slice(&data_len.to_le_bytes());
    header[48..64].copy_from_slice(&sha256(&manifest_bytes)[..16]);

    let tmp = path.with_extension("sbif.partial");
    let result = (|| -> Result<()> {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(|e| SbError::io(e, &tmp))?);
        f.write_all(&header)?;
        f.write_all(&manifest_bytes)?;
        let mut pos = manifest_off + manifest_bytes.len() as u64;
        write_zeros(&mut f, data_off - pos)?;
        pos = data_off;
        for (rel, blob) in &layout {
            let at = data_off + rel;
            write_zeros(&mut f, at - pos)?;
            let n = blob.data.copy_into(&mut f)?;
            if n != blob.size {
                return Err(sb(Code::IO_ERROR, format!("blob {} changed size while exporting", blob.name)));
            }
            pos = at + n;
        }
        write_zeros(&mut f, data_off + data_len - pos)?;
        let f = f.into_inner().map_err(|e| SbError::new(Code::IO_ERROR, e.to_string()))?;
        f.sync_all()?;
        Ok(())
    })();
    match result {
        Ok(()) => crate::util::rename_replace(&tmp, path).map_err(|e| SbError::io(e, path)),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn write_zeros(f: &mut impl Write, mut n: u64) -> Result<()> {
    let z = [0u8; 4096];
    while n > 0 {
        let k = n.min(z.len() as u64) as usize;
        f.write_all(&z[..k])?;
        n -= k as u64;
    }
    Ok(())
}

pub fn is_sbif(head: &[u8]) -> bool {
    head.len() >= 8 && &head[..8] == MAGIC
}

/// Reads the header and manifest; blobs become ranges of the file.
/// `verify` re-hashes every blob.
pub fn read_file(path: &Path, verify: bool) -> Result<SaveSet> {
    let mut f = std::fs::File::open(path).map_err(|e| SbError::io(e, path))?;
    let file_len = f.metadata()?.len();
    let mut header = [0u8; HEADER];
    f.read_exact(&mut header).map_err(|_| sb(Code::SBIF_INVALID, "file is shorter than an SBIF header"))?;
    if !is_sbif(&header) {
        return Err(sb(Code::SBIF_INVALID, "not an SBIF file (bad magic)"));
    }
    let major = u16::from_le_bytes([header[8], header[9]]);
    if major != VERSION_MAJOR {
        return Err(sb(Code::SBIF_VERSION_UNSUPPORTED, format!("SBIF version {major}.x is not supported")));
    }
    let q = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
    let (m_off, m_len, d_off, d_len) = (q(16), q(24), q(32), q(40));
    if m_off.checked_add(m_len).map_or(true, |e| e > file_len)
        || d_off.checked_add(d_len).map_or(true, |e| e > file_len)
        || m_len > 256 << 20
    {
        return Err(sb(Code::SBIF_INVALID, "header offsets point past the end of the file"));
    }
    f.seek(SeekFrom::Start(m_off))?;
    let mut manifest = vec![0u8; m_len as usize];
    f.read_exact(&mut manifest)?;
    if sha256(&manifest)[..16] != header[48..64] {
        return Err(sb(Code::SBIF_INVALID, "manifest checksum does not match"));
    }
    let m = json::parse_bytes(&manifest).map_err(|e| sb(Code::SBIF_INVALID, format!("manifest: {e}")))?;

    let src = m.get("source").cloned().unwrap_or_default();
    let mut set = SaveSet::new(src.str_or("format", "sbif"), Platform::parse(src.str_or("platform", "neutral")).unwrap_or(Platform::Neutral));
    set.source_path = Some(path.to_path_buf());
    set.title = TitleIds::from_json(m.get("title").unwrap_or(&Value::Null));
    set.meta = m.get("meta").cloned().unwrap_or_else(Value::obj);
    set.meta.set("sbif_original_source", src.clone());

    let blob = |v: &Value| -> Result<Blob> {
        let name = v.str_or("name", "").to_string();
        let size = v.get("size").and_then(Value::as_u64).ok_or_else(|| sb(Code::SBIF_INVALID, "blob without size"))?;
        let offset = v.get("offset").and_then(Value::as_u64).ok_or_else(|| sb(Code::SBIF_INVALID, "blob without offset"))?;
        let sha = unhex_n::<32>(v.str_or("sha256", "")).ok_or_else(|| sb(Code::SBIF_INVALID, "blob without sha256"))?;
        if offset.checked_add(size).map_or(true, |e| e > d_len) {
            return Err(sb(Code::SBIF_INVALID, format!("blob {name} lies outside the data region")));
        }
        if v.str_or("compression", "none") != "none" {
            return Err(sb(Code::SBIF_VERSION_UNSUPPORTED, "compressed blobs are not supported by this version"));
        }
        Ok(Blob {
            name,
            size,
            sha256: sha,
            modified: v.get("modified").and_then(Value::as_i64),
            data: BlobData::FileRange { path: path.to_path_buf(), offset: d_off + offset, len: size },
        })
    };

    for sv in m.get("slots").and_then(Value::as_arr).into_iter().flatten() {
        let mut slot = Slot::new(sv.str_or("name", ""));
        slot.display_name = sv.str_or("display_name", "").to_string();
        slot.subtitle = sv.str_or("subtitle", "").to_string();
        slot.detail = sv.str_or("detail", "").to_string();
        slot.modified = sv.get("modified").and_then(Value::as_i64);
        slot.meta = sv.get("meta").cloned().unwrap_or_else(Value::obj);
        for bv in sv.get("blobs").and_then(Value::as_arr).into_iter().flatten() {
            slot.blobs.push(blob(bv)?);
        }
        for bv in sv.get("system").and_then(Value::as_arr).into_iter().flatten() {
            slot.system.push(blob(bv)?);
        }
        set.slots.push(slot);
    }

    if verify {
        for s in &set.slots {
            for b in s.blobs.iter().chain(&s.system) {
                if !b.verify()? {
                    return Err(sb(Code::SBIF_INVALID, format!("blob {}/{} does not match its SHA-256", s.name, b.name)));
                }
            }
        }
    }
    if let Some(want) = m.get("semantic_hash").and_then(Value::as_str) {
        if want != hex(&set.semantic_hash()) {
            set.notes.push(
                Note::new(Code::SBIF_INVALID, "the manifest's semantic hash does not match its blob list").severity(Severity::Warning),
            );
        }
    }
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_with_alignment_and_verification() {
        let dir = crate::util::test_dir("sbif-test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut set = SaveSet::new("ps5-folder", Platform::Ps5);
        set.title.ps_title_id = Some("PPSA01234".into());
        let mut slot = Slot::new("AUTOSAVE");
        slot.display_name = "Autosave".into();
        slot.blobs.push(Blob::from_bytes("savegame.dat", (0..1000u32).map(|i| i as u8).collect()));
        slot.blobs.push(Blob::from_bytes("empty.bin", vec![]));
        slot.system.push(Blob::from_bytes("sce_sys/icon0.png", b"\x89PNG....".to_vec()));
        set.slots.push(slot);
        let path = dir.join("save.sbif");
        write_file(&set, &path).unwrap();
        let back = read_file(&path, true).unwrap();
        assert_eq!(back.semantic_hash(), set.semantic_hash());
        assert_eq!(back.title.ps_title_id.as_deref(), Some("PPSA01234"));
        assert_eq!(back.slots[0].display_name, "Autosave");
        assert_eq!(back.slots[0].blobs[0].read().unwrap(), set.slots[0].blobs[0].read().unwrap());
        assert_eq!(back.slots[0].system.len(), 1);
        // data region is page aligned
        let raw = std::fs::read(&path).unwrap();
        let d_off = u64::from_le_bytes(raw[32..40].try_into().unwrap());
        assert_eq!(d_off % 4096, 0);
        // a flipped data byte is caught by verification
        let mut bad = raw.clone();
        bad[d_off as usize + 10] ^= 1;
        std::fs::write(&path, &bad).unwrap();
        assert_eq!(read_file(&path, true).unwrap_err().code, Code::SBIF_INVALID);
        // a flipped manifest byte is caught by the header checksum
        let mut bad = raw.clone();
        bad[HEADER + 5] ^= 1;
        std::fs::write(&path, &bad).unwrap();
        assert_eq!(read_file(&path, false).unwrap_err().code, Code::SBIF_INVALID);
        crate::util::remove_test_dir(&dir);
    }
}
