//! Xbox Connected Storage ("wgs"), the layout Game Pass for PC titles use,
//! and through cloud sync the way a save reaches an Xbox console:
//!
//! ```text
//! %LOCALAPPDATA%\Packages\<PFN>\SystemAppData\wgs\<XUID>_<SCID>\containers.index
//!                                                               \<folder GUID>\container.<N>
//!                                                               \<folder GUID>\<blob GUID>
//! (also <drive>:\XboxGames\GameSave\wgs\<XUID>_<SCID>\)
//! ```
//!
//! `containers.index` (little-endian): u32 version (14), u32 count, wstring
//! display (empty), wstring package (`PFN!App`), i64 FILETIME, u32 sync flags
//! (1 FullyUploaded, 2 FullyDownloaded, 16 HasUnresolvedConflicts), wstring
//! root GUID, 8 reserved bytes; then per container: wstring name, wstring
//! name again, wstring ETag, u8 N, u32 state (1 Synced, 2 Modified,
//! 3 Deleted, 5 Created), GUID folder, i64 FILETIME (ms granular), i64
//! reserved, i64 total blob size. A wstring is a u32 count of UTF-16 units,
//! then the units. `container.N`: u32 4, u32 blob count, then per blob a
//! 128-byte zero-padded UTF-16 name, the cloud blob GUID and the on-disk blob
//! GUID. GUIDs are stored in Windows order; folder and file names are the
//! canonical 32 hex digits in upper case.
//!
//! Writing follows GamePassStorage's rules: refuse a store with an
//! unresolved conflict or a damaged container; write each new blob to a
//! fresh GUID file, then `container.<N+1>`, then the index (each by atomic
//! replace); a container with an ETag becomes Modified and keeps the ETag,
//! one without stays Created; the index FILETIME becomes max(now, old+1) and
//! FullyUploaded is cleared; ETags are never minted; the superseded manifest
//! and blobs are removed last.
//!
//! Sources: GamePassStorage `docs/wgs-format.md` (ChristopherVR), Z1ni's
//! XGP-save-extractor `main.py`. Not verified by anyone: whether the Xbox app
//! accepts every rewrite during a live sync (see docs/FORMATS.md).

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions, Target, WriteOptions, WritePlan, WriteReport};
use crate::crypto::sha256;
use crate::error::{sb, Code, Note, Result, SbError, Severity};
use crate::json::Value;
use crate::model::{Blob, Platform, SaveSet, Slot};
use crate::util::{filetime_to_unix, hex, local_app_data, now_filetime, read_dir_sorted, string_to_utf16le, unhex, utf16le_to_string, Guid, Reader};

pub const INDEX: &str = "containers.index";
pub const STATE_SYNCED: u32 = 1;
pub const STATE_MODIFIED: u32 = 2;
pub const STATE_DELETED: u32 = 3;
pub const STATE_CREATED: u32 = 5;
pub const FLAG_FULLY_UPLOADED: u32 = 1;
pub const FLAG_FULLY_DOWNLOADED: u32 = 2;
pub const FLAG_CONFLICT: u32 = 16;
pub const BLOB_NAME_UNITS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct IndexEntry {
    pub name: String,
    pub name2: String,
    pub etag: String,
    pub number: u8,
    pub state: u32,
    pub guid: Guid,
    pub filetime: i64,
    pub reserved: i64,
    pub size: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Index {
    pub version: u32,
    pub display: String,
    pub package: String,
    pub filetime: i64,
    pub flags: u32,
    pub root_guid: String,
    pub reserved: [u8; 8],
    pub entries: Vec<IndexEntry>,
}

fn read_wstr(r: &mut Reader) -> Option<String> {
    let n = r.u32()? as usize;
    if n > 1 << 20 {
        return None;
    }
    let b = r.bytes(n * 2)?;
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    // Keep the text exactly (embedded NULs are not expected; trim trailing ones).
    let mut s = String::from_utf16_lossy(&units);
    while s.ends_with('\0') {
        s.pop();
    }
    Some(s)
}

fn write_wstr(out: &mut Vec<u8>, s: &str) {
    let units = s.encode_utf16().count() as u32;
    out.extend_from_slice(&units.to_le_bytes());
    out.extend_from_slice(&string_to_utf16le(s));
}

pub fn parse_index(b: &[u8]) -> Option<Index> {
    let mut r = Reader::new(b);
    let version = r.u32()?;
    let count = r.u32()? as usize;
    if count > 100_000 {
        return None;
    }
    let display = read_wstr(&mut r)?;
    let package = read_wstr(&mut r)?;
    let filetime = r.i64()?;
    let flags = r.u32()?;
    let root_guid = read_wstr(&mut r)?;
    let reserved = r.array::<8>()?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let name = read_wstr(&mut r)?;
        let name2 = read_wstr(&mut r)?;
        let etag = read_wstr(&mut r)?;
        let number = r.u8()?;
        let state = r.u32()?;
        let guid = Guid(r.array::<16>()?);
        let filetime = r.i64()?;
        let reserved = r.i64()?;
        let size = r.i64()?;
        entries.push(IndexEntry { name, name2, etag, number, state, guid, filetime, reserved, size });
    }
    Some(Index { version, display, package, filetime, flags, root_guid, reserved, entries })
}

pub fn build_index(ix: &Index) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&ix.version.to_le_bytes());
    out.extend_from_slice(&(ix.entries.len() as u32).to_le_bytes());
    write_wstr(&mut out, &ix.display);
    write_wstr(&mut out, &ix.package);
    out.extend_from_slice(&ix.filetime.to_le_bytes());
    out.extend_from_slice(&ix.flags.to_le_bytes());
    write_wstr(&mut out, &ix.root_guid);
    out.extend_from_slice(&ix.reserved);
    for e in &ix.entries {
        write_wstr(&mut out, &e.name);
        write_wstr(&mut out, &e.name2);
        write_wstr(&mut out, &e.etag);
        out.push(e.number);
        out.extend_from_slice(&e.state.to_le_bytes());
        out.extend_from_slice(&e.guid.0);
        out.extend_from_slice(&e.filetime.to_le_bytes());
        out.extend_from_slice(&e.reserved.to_le_bytes());
        out.extend_from_slice(&e.size.to_le_bytes());
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct ManifestBlob {
    pub name: String,
    pub cloud: Guid,
    pub disk: Guid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub constant: u32,
    pub blobs: Vec<ManifestBlob>,
    /// Bytes after the last entry, written back as read.
    pub trailing: Vec<u8>,
}

pub fn parse_manifest(b: &[u8]) -> Option<Manifest> {
    let mut r = Reader::new(b);
    let constant = r.u32()?;
    let count = r.u32()? as usize;
    if count == 0 || count > 1024 {
        return None;
    }
    let mut blobs = Vec::with_capacity(count);
    for _ in 0..count {
        let name = utf16le_to_string(r.bytes(BLOB_NAME_UNITS * 2)?);
        let cloud = Guid(r.array::<16>()?);
        let disk = Guid(r.array::<16>()?);
        blobs.push(ManifestBlob { name, cloud, disk });
    }
    let mut names = std::collections::HashSet::new();
    if !blobs.iter().all(|x| names.insert(x.name.clone())) {
        return None; // a repeated blob name is damage
    }
    Some(Manifest { constant, blobs, trailing: b[r.pos..].to_vec() })
}

pub fn build_manifest(m: &Manifest) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&m.constant.to_le_bytes());
    out.extend_from_slice(&(m.blobs.len() as u32).to_le_bytes());
    for b in &m.blobs {
        let mut name = [0u8; BLOB_NAME_UNITS * 2];
        let units = string_to_utf16le(&b.name);
        let n = units.len().min((BLOB_NAME_UNITS - 1) * 2);
        name[..n].copy_from_slice(&units[..n]);
        out.extend_from_slice(&name);
        out.extend_from_slice(&b.cloud.0);
        out.extend_from_slice(&b.disk.0);
    }
    out.extend_from_slice(&m.trailing);
    out
}

/// `<XUID hex>_<SCID 32 hex>` store folder names.
pub fn parse_store_folder(name: &str) -> Option<(String, String)> {
    let (x, s) = name.split_once('_')?;
    (u64::from_str_radix(x, 16).is_ok() && !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| (x.to_string(), s.to_string()))
}

/// An SCID's 32 hex digits as the usual `8-4-4-4-12` string (lower case).
pub fn scid_dashed(hex32: &str) -> Option<String> {
    (hex32.len() == 32).then(|| {
        let h = hex32.to_ascii_lowercase();
        format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
    })
}

/// Which file holds a manifest blob, by GamePassStorage's read rules.
fn resolve_blob(folder: &Path, b: &ManifestBlob) -> std::result::Result<PathBuf, Code> {
    let disk = folder.join(b.disk.to_hex_name());
    let cloud = folder.join(b.cloud.to_hex_name());
    if b.disk == b.cloud || b.cloud.is_nil() {
        return if disk.is_file() { Ok(disk) } else { Err(Code::WGS_BLOB_MISSING) };
    }
    match (disk.is_file(), cloud.is_file()) {
        (true, false) => Ok(disk),
        (false, true) => Ok(cloud),
        (true, true) => Err(Code::WGS_SYNC_IN_FLIGHT),
        (false, false) => Err(Code::WGS_BLOB_MISSING),
    }
}

/// The store folder for a path: itself if it holds containers.index, or the
/// single store inside a `wgs` folder.
fn store_of(path: &Path) -> Option<PathBuf> {
    if path.join(INDEX).is_file() {
        return Some(path.to_path_buf());
    }
    if path.file_name().map(|n| n.eq_ignore_ascii_case(INDEX)).unwrap_or(false) {
        return path.parent().map(Path::to_path_buf);
    }
    let stores = stores_in(path);
    (stores.len() == 1).then(|| stores[0].clone())
}

/// Store folders directly inside a `wgs` folder (the `t` folder is skipped).
pub fn stores_in(wgs: &Path) -> Vec<PathBuf> {
    read_dir_sorted(wgs)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.path().join(INDEX).is_file())
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n != "t" && !n.to_ascii_lowercase().contains("backup")
        })
        .map(|e| e.path())
        .collect()
}

fn highest_manifest(folder: &Path) -> Option<(u8, PathBuf)> {
    read_dir_sorted(folder)
        .ok()?
        .into_iter()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let num: u8 = n.strip_prefix("container.")?.parse().ok()?;
            Some((num, e.path()))
        })
        .max_by_key(|(n, _)| *n)
}

pub struct Wgs;
pub static WGS: Wgs = Wgs;

fn ms_filetime(ft: i64) -> i64 {
    ft - ft.rem_euclid(10_000)
}

impl Format for Wgs {
    fn id(&self) -> &'static str {
        "wgs"
    }
    fn name(&self) -> &'static str {
        "Xbox Game Pass (wgs)"
    }
    fn platform(&self) -> Platform {
        Platform::Xbox
    }
    fn about(&self) -> &'static str {
        "Xbox Connected Storage as Game Pass for PC keeps it (containers.index, container.N, GUID blobs); syncs to Xbox consoles through the cloud."
    }
    fn can_write(&self) -> bool {
        true
    }
    fn target_hint(&self) -> &'static str {
        "an existing store folder (...\\wgs\\<XUID>_<SCID>, the one with containers.index); start the game once on PC to create it"
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        let store = store_of(path)?;
        let n = std::fs::read(store.join(INDEX)).ok().and_then(|b| parse_index(&b)).map(|ix| ix.entries.iter().filter(|e| e.state != STATE_DELETED).count());
        Some(Detection {
            format: "wgs",
            confidence: if n.is_some() { 97 } else { 75 },
            root: store,
            label: match n {
                Some(n) => format!("Xbox Game Pass store, {n} container{}", if n == 1 { "" } else { "s" }),
                None => "Xbox Game Pass store (index unreadable)".into(),
            },
        })
    }

    fn read(&self, path: &Path, _opts: &ReadOptions) -> Result<SaveSet> {
        let store = match store_of(path) {
            Some(s) => s,
            None => {
                let n = stores_in(path).len();
                return Err(if n > 1 {
                    sb(Code::FORMAT_AMBIGUOUS, format!("{} holds {n} stores (one per Xbox account); pick one", path.display()))
                } else {
                    sb(Code::FORMAT_MISMATCH, format!("no {INDEX} in {}", path.display()))
                });
            }
        };
        let mut set = SaveSet::new("wgs", Platform::Xbox);
        set.source_path = Some(store.clone());
        if let Some((xuid, scid)) = store.file_name().and_then(|n| parse_store_folder(&n.to_string_lossy())) {
            set.meta.set("xuid", xuid.as_str());
            set.meta.set("scid_hex", scid.as_str());
            if let Some(d) = scid_dashed(&scid) {
                // SCIDs of the form 00000000-0000-0000-0000-0000<TitleId> carry the title id.
                if scid.len() == 32 && scid[..24].bytes().all(|b| b == b'0') {
                    set.title.xbox_title_id = Some(scid[24..].to_ascii_uppercase());
                }
                set.title.scid = Some(d);
            }
        }
        // the package family name is the folder above SystemAppData
        for anc in store.ancestors() {
            if anc.file_name().map(|n| n.eq_ignore_ascii_case("SystemAppData")).unwrap_or(false) {
                set.title.package = anc.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
            }
        }
        let index_bytes = std::fs::read(store.join(INDEX)).map_err(|e| SbError::io(e, &store))?;
        match parse_index(&index_bytes) {
            Some(ix) => {
                if set.title.package.is_none() && !ix.package.is_empty() {
                    set.title.package = Some(ix.package.split('!').next().unwrap_or("").to_string());
                }
                set.meta.set("version", ix.version);
                set.meta.set("package_entry", ix.package.as_str());
                set.meta.set("index_filetime", ix.filetime);
                set.meta.set("flags", ix.flags);
                set.meta.set("root_guid", ix.root_guid.as_str());
                set.meta.set("reserved", hex(&ix.reserved));
                set.meta.set("index_sha256", hex(&sha256(&index_bytes)));
                if ix.version != 14 {
                    set.notes.push(Note::new(Code::WGS_INDEX_CORRUPT, format!("containers.index version {} (14 is the one documented)", ix.version)).severity(Severity::Warning));
                }
                if ix.flags & FLAG_CONFLICT != 0 {
                    set.notes.push(Note::code_note(Code::WGS_CONFLICT));
                }
                let mut tombstones = Vec::new();
                for e in &ix.entries {
                    if e.state == STATE_DELETED {
                        tombstones.push(e.name.clone());
                        if e.etag.is_empty() {
                            set.notes.push(Note::new(Code::WGS_STATE_INVALID, format!("{:?} is deleted but has no ETag", e.name)));
                        }
                        continue;
                    }
                    if e.state == 0 || e.state > 5 {
                        set.notes.push(Note::new(Code::WGS_STATE_INVALID, format!("{:?} has state {}", e.name, e.state)).ctx("container", e.name.as_str()));
                    }
                    let folder = store.join(e.guid.to_hex_name());
                    let mut manifest_path = folder.join(format!("container.{}", e.number));
                    if !manifest_path.is_file() {
                        match highest_manifest(&folder) {
                            Some((n, p)) => {
                                set.notes.push(Note::new(Code::WGS_MANIFEST_MISSING, format!("{:?}: container.{} is missing, using container.{n}", e.name, e.number)).severity(Severity::Warning));
                                manifest_path = p;
                            }
                            None => {
                                set.notes.push(Note::new(Code::WGS_MANIFEST_MISSING, format!("{:?}: container.{} is missing", e.name, e.number)).ctx("container", e.name.as_str()));
                                continue;
                            }
                        }
                    }
                    let mut slot = Slot::new(e.name.clone());
                    slot.display_name = e.name.clone();
                    slot.modified = Some(filetime_to_unix(e.filetime));
                    let mb = std::fs::read(&manifest_path).map_err(|er| SbError::io(er, &manifest_path))?;
                    let Some(m) = parse_manifest(&mb) else {
                        set.notes.push(Note::new(Code::MANIFEST_INVALID, format!("{:?}: {} does not parse", e.name, manifest_path.display())));
                        continue;
                    };
                    let mut manifest_blobs = Vec::new();
                    for b in &m.blobs {
                        match resolve_blob(&folder, b) {
                            Ok(p) => slot.blobs.push(Blob::from_file(b.name.clone(), &p)?),
                            Err(code) => set.notes.push(Note::new(code, format!("{:?}: blob {:?}", e.name, b.name)).ctx("container", e.name.as_str())),
                        }
                        manifest_blobs.push(Value::obj().with("name", b.name.as_str()).with("cloud", b.cloud.to_hex_name()).with("disk", b.disk.to_hex_name()));
                    }
                    let total: u64 = slot.blobs.iter().map(|b| b.size).sum();
                    if total as i64 != e.size && slot.blobs.len() == m.blobs.len() {
                        set.notes.push(Note::new(Code::WGS_INDEX_CORRUPT, format!("{:?}: index says {} bytes, blobs hold {total}", e.name, e.size)).severity(Severity::Warning));
                    }
                    slot.meta = Value::obj()
                        .with("etag", e.etag.as_str())
                        .with("state", e.state)
                        .with("number", e.number)
                        .with("folder", e.guid.to_hex_name())
                        .with("filetime", e.filetime)
                        .with("manifest_blobs", Value::Arr(manifest_blobs));
                    set.slots.push(slot);
                }
                set.meta.set("tombstones", tombstones);
            }
            None => {
                // Fallback: the manifests alone (names of containers are lost).
                set.notes.push(Note::code_note(Code::WGS_INDEX_CORRUPT));
                for e in read_dir_sorted(&store).unwrap_or_default() {
                    let folder = e.path();
                    if !folder.is_dir() || Guid::parse(&e.file_name().to_string_lossy()).is_none() {
                        continue;
                    }
                    let Some((_, mp)) = highest_manifest(&folder) else { continue };
                    let Some(m) = std::fs::read(&mp).ok().and_then(|b| parse_manifest(&b)) else { continue };
                    let mut slot = Slot::new(e.file_name().to_string_lossy().into_owned());
                    for b in &m.blobs {
                        if let Ok(p) = resolve_blob(&folder, b) {
                            slot.blobs.push(Blob::from_file(b.name.clone(), &p)?);
                        }
                    }
                    slot.meta = Value::obj().with("recovered_from_manifest", true);
                    set.slots.push(slot);
                }
            }
        }
        set.sort();
        Ok(set)
    }

    fn plan(&self, set: &SaveSet, target: &Target) -> Result<WritePlan> {
        let store = target.path.clone();
        let mut plan = WritePlan { readback_root: store.clone(), ..Default::default() };
        let existing = match std::fs::read(store.join(INDEX)) {
            Ok(b) => Some(parse_index(&b).ok_or_else(|| SbError::code(Code::WGS_INDEX_CORRUPT).ctx("path", store.display().to_string()))?),
            Err(_) => None,
        };
        match &existing {
            Some(ix) => {
                plan.touches.push(store.join(INDEX));
                if ix.flags & FLAG_CONFLICT != 0 {
                    return Err(SbError::code(Code::WGS_CONFLICT));
                }
                for e in &ix.entries {
                    if e.state == 0 || e.state > 5 || (e.state == STATE_DELETED && e.etag.is_empty()) {
                        return Err(sb(Code::WGS_STATE_INVALID, format!("container {:?} is damaged (state {}); not writing into this store", e.name, e.state)));
                    }
                }
            }
            None => {
                plan.creates.push(store.join(INDEX));
                if target.opt("package").is_none() && set.title.package.is_none() {
                    return Err(sb(Code::TARGET_NOT_FOUND, "no containers.index here: write into the store the game made (start it once on PC), or give the package family name to make a new store"));
                }
                plan.notes.push(Note::new(Code::TARGET_NOT_FOUND, "this makes a new store from scratch; the Xbox app may not adopt it — prefer writing into a store the game created").severity(Severity::Warning));
            }
        }
        let mut seen = std::collections::HashSet::new();
        for s in &set.slots {
            if s.name.is_empty() {
                return Err(sb(Code::CONTAINER_NAME_INVALID, "a container has no name"));
            }
            if !seen.insert(s.name.to_lowercase()) {
                return Err(sb(Code::NAME_COLLISION, format!("names differing only by case are refused: {:?}", s.name)));
            }
            if s.name.encode_utf16().count() > 63 {
                plan.notes.push(Note::new(Code::CONTAINER_NAME_INVALID, format!("{:?} is longer than the 63 characters GamePassStorage writes", s.name)));
            }
            if s.blobs.is_empty() {
                return Err(sb(Code::BLOB_MISSING, format!("container {:?} has no blobs; wgs containers hold at least one", s.name)));
            }
            if s.blobs.len() > 1024 {
                return Err(sb(Code::UNSUPPORTED, format!("container {:?} has more than 1024 blobs", s.name)));
            }
            let mut bseen = std::collections::HashSet::new();
            for b in &s.blobs {
                if b.name.is_empty() || b.name.encode_utf16().count() > BLOB_NAME_UNITS - 1 {
                    return Err(sb(Code::BLOB_NAME_INVALID, format!("blob {:?}: wgs blob names are 1 to 63 UTF-16 characters", b.name)));
                }
                if !bseen.insert(b.name.clone()) {
                    return Err(sb(Code::NAME_COLLISION, format!("two blobs are named {:?}", b.name)));
                }
            }
            if let Some(ix) = &existing {
                if let Some(e) = ix.entries.iter().find(|e| e.name.eq_ignore_ascii_case(&s.name)) {
                    if e.name != s.name {
                        return Err(sb(Code::NAME_COLLISION, format!("{:?} differs only by case from the existing {:?}", s.name, e.name)));
                    }
                    if e.state == STATE_DELETED {
                        return Err(sb(Code::WGS_STATE_INVALID, format!("{:?} was deleted and is waiting for the cloud; let it sync first", s.name)));
                    }
                    plan.touches.push(store.join(e.guid.to_hex_name()));
                    plan.existing_slots.push(s.name.clone());
                } else {
                    plan.creates.push(store.join("<new folder>"));
                }
            }
            if s.total_size() > super::versioned::MAX_UPDATE {
                plan.notes.push(Note::new(Code::BLOB_SIZE_EXCEEDED, format!("{:?} holds {} bytes", s.name, s.total_size())));
            }
            plan.slot_names.push(s.name.clone());
        }
        Ok(plan)
    }

    fn write(&self, set: &SaveSet, target: &Target, opts: &WriteOptions) -> Result<WriteReport> {
        let plan = self.plan(set, target)?;
        let store = target.path.clone();
        let mut report = WriteReport { readback_root: store.clone(), notes: plan.notes.clone(), ..Default::default() };
        if opts.dry_run {
            return Ok(report);
        }
        let _lock = super::TargetLock::take(&store)?;
        std::fs::create_dir_all(&store).map_err(|e| SbError::io(e, &store))?;
        let index_path = store.join(INDEX);
        let original = std::fs::read(&index_path).ok();
        let mut ix = match &original {
            Some(b) => parse_index(b).ok_or_else(|| SbError::code(Code::WGS_INDEX_CORRUPT))?,
            None => Index {
                version: 14,
                display: String::new(),
                package: target.opt("package").map(str::to_string).or_else(|| set.title.package.clone()).unwrap_or_default(),
                filetime: 0,
                flags: 0,
                root_guid: target.opt("root_guid").map(str::to_string).unwrap_or_else(|| Guid::random().to_braced()),
                reserved: [0, 0, 0, 0x10, 0, 0, 0, 0],
                entries: Vec::new(),
            },
        };
        let now = ms_filetime(now_filetime());
        let mut created_files: Vec<PathBuf> = Vec::new();
        let mut prune: Vec<PathBuf> = Vec::new();
        let result = (|| -> Result<()> {
            for s in &set.slots {
                let pos = ix.entries.iter().position(|e| e.name == s.name);
                if pos.is_some() && !opts.overwrite {
                    return Err(SbError::code(Code::TARGET_EXISTS).ctx("container", s.name.as_str()));
                }
                let (folder_guid, old_number, old_manifest) = match pos {
                    Some(i) => {
                        let e = &ix.entries[i];
                        let folder = store.join(e.guid.to_hex_name());
                        let m = std::fs::read(folder.join(format!("container.{}", e.number))).ok().and_then(|b| parse_manifest(&b));
                        (e.guid, Some(e.number), m)
                    }
                    None => (Guid::random(), None, None),
                };
                let folder = store.join(folder_guid.to_hex_name());
                std::fs::create_dir_all(&folder).map_err(|e| SbError::io(e, &folder))?;
                let mut blobs: Vec<&Blob> = s.blobs.iter().collect();
                blobs.sort_by(|a, b| a.name.cmp(&b.name));
                let mut entries = Vec::new();
                for b in blobs {
                    // An unchanged blob keeps its file and both ids.
                    let kept = old_manifest.as_ref().and_then(|m| m.blobs.iter().find(|x| x.name == b.name)).and_then(|x| {
                        let p = resolve_blob(&folder, x).ok()?;
                        let same = std::fs::metadata(&p).ok()?.len() == b.size && crate::crypto::sha256_file(&p).ok()? == b.sha256;
                        same.then(|| x.clone())
                    });
                    match kept {
                        Some(x) => entries.push(x),
                        None => {
                            let g = Guid::random();
                            let p = folder.join(g.to_hex_name());
                            super::write_blob_file(&p, b)?;
                            created_files.push(p.clone());
                            report.written.push(p);
                            entries.push(ManifestBlob { name: b.name.clone(), cloud: g, disk: g });
                        }
                    }
                }
                let number = match old_number {
                    Some(n) => n % 255 + 1,
                    None => 1,
                };
                let manifest = Manifest {
                    constant: old_manifest.as_ref().map(|m| m.constant).unwrap_or(4),
                    blobs: entries.clone(),
                    trailing: old_manifest.as_ref().map(|m| m.trailing.clone()).unwrap_or_default(),
                };
                let mp = folder.join(format!("container.{number}"));
                crate::util::write_atomic(&mp, &build_manifest(&manifest)).map_err(|e| SbError::io(e, &mp))?;
                created_files.push(mp.clone());
                report.written.push(mp);
                let size = s.total_size() as i64;
                match pos {
                    Some(i) => {
                        let e = &mut ix.entries[i];
                        if let Some(old) = old_number {
                            if old != number {
                                prune.push(folder.join(format!("container.{old}")));
                            }
                        }
                        if let Some(m) = &old_manifest {
                            for x in &m.blobs {
                                for g in [x.cloud, x.disk] {
                                    if !g.is_nil() && !entries.iter().any(|n| n.cloud == g || n.disk == g) {
                                        prune.push(folder.join(g.to_hex_name()));
                                    }
                                }
                            }
                        }
                        e.number = number;
                        e.size = size;
                        e.filetime = now;
                        e.state = if e.etag.is_empty() { STATE_CREATED } else { STATE_MODIFIED };
                    }
                    None => ix.entries.push(IndexEntry {
                        name: s.name.clone(),
                        name2: s.name.clone(),
                        etag: String::new(),
                        number,
                        state: STATE_CREATED,
                        guid: folder_guid,
                        filetime: now,
                        reserved: 0,
                        size,
                    }),
                }
            }
            ix.filetime = now_filetime().max(ix.filetime + 1);
            ix.flags &= !FLAG_FULLY_UPLOADED;
            // The store must not have changed under us since we read it.
            let current = std::fs::read(&index_path).ok();
            if current != original {
                return Err(SbError::code(Code::WGS_STORE_CHANGED));
            }
            crate::util::write_atomic(&index_path, &build_index(&ix)).map_err(|e| SbError::io(e, &index_path))?;
            report.written.push(index_path.clone());
            Ok(())
        })();
        if let Err(e) = result {
            for p in created_files {
                let _ = std::fs::remove_file(p);
            }
            return Err(e);
        }
        for p in prune {
            let _ = std::fs::remove_file(p);
        }
        Ok(report)
    }

    fn default_locations(&self) -> Vec<PathBuf> {
        let mut v = Vec::new();
        if let Some(base) = local_app_data() {
            v.push(base.join("Packages"));
        }
        for d in b'C'..=b'Z' {
            let p = PathBuf::from(format!("{}:\\XboxGames\\GameSave\\wgs", d as char));
            if p.is_dir() {
                v.push(p);
            }
        }
        v
    }
}

/// Every wgs store under `%LOCALAPPDATA%\Packages\*\SystemAppData\wgs` and
/// `<drive>:\XboxGames\GameSave\wgs`, with the package name when known.
pub fn discover_stores() -> Vec<(Option<String>, PathBuf)> {
    let mut out = Vec::new();
    if let Some(base) = local_app_data() {
        for pkg in read_dir_sorted(&base.join("Packages")).unwrap_or_default() {
            let wgs = pkg.path().join("SystemAppData").join("wgs");
            for s in stores_in(&wgs) {
                out.push((Some(pkg.file_name().to_string_lossy().into_owned()), s));
            }
        }
    }
    for d in b'C'..=b'Z' {
        let wgs = PathBuf::from(format!("{}:\\XboxGames\\GameSave\\wgs", d as char));
        for s in stores_in(&wgs) {
            out.push((None, s));
        }
    }
    out
}

/// Parses a hex string of 8 bytes, for index fields round-tripped via JSON.
pub fn reserved_from_hex(s: &str) -> Option<[u8; 8]> {
    unhex(s)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        crate::util::test_dir(&format!("sb-wgs-{name}"))
    }

    /// A store as the game and the Xbox app leave it: one synced container
    /// with an ETag, one created container, a tombstone.
    fn fixture(store: &Path) -> Index {
        let g1 = Guid::parse("DC9EA0A3-3FCE-40A4-850D-311E06E8C026").unwrap();
        let b1 = Guid::parse("11111111-2222-4333-8444-555555555555").unwrap();
        let g2 = Guid::parse("AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE").unwrap();
        let b2 = Guid::parse("01234567-89AB-4CDE-8F01-23456789ABCD").unwrap();
        std::fs::create_dir_all(store.join(g1.to_hex_name())).unwrap();
        std::fs::create_dir_all(store.join(g2.to_hex_name())).unwrap();
        std::fs::write(store.join(g1.to_hex_name()).join(b1.to_hex_name()), b"world data").unwrap();
        std::fs::write(store.join(g2.to_hex_name()).join(b2.to_hex_name()), b"settings").unwrap();
        let m1 = Manifest { constant: 4, blobs: vec![ManifestBlob { name: "Data".into(), cloud: b1, disk: b1 }], trailing: vec![] };
        let m2 = Manifest { constant: 4, blobs: vec![ManifestBlob { name: "Data".into(), cloud: b2, disk: b2 }], trailing: vec![] };
        std::fs::write(store.join(g1.to_hex_name()).join("container.7"), build_manifest(&m1)).unwrap();
        std::fs::write(store.join(g2.to_hex_name()).join("container.1"), build_manifest(&m2)).unwrap();
        let ix = Index {
            version: 14,
            display: String::new(),
            package: "Publisher.Game_abcdefghijklm!AppGameShipping".into(),
            filetime: 133_000_000_000_000_000,
            flags: FLAG_FULLY_UPLOADED | FLAG_FULLY_DOWNLOADED,
            root_guid: "{9D6B2F1C-0000-4000-8000-000000000001}".into(),
            reserved: [0, 0, 0, 0x10, 0, 0, 0, 0],
            entries: vec![
                IndexEntry { name: "World-1".into(), name2: "World-1".into(), etag: "\"0x8DEBCCC41BE9635\"".into(), number: 7, state: STATE_SYNCED, guid: g1, filetime: 133_000_000_000_000_000, reserved: 0, size: 10 },
                IndexEntry { name: "Settings".into(), name2: "Settings".into(), etag: String::new(), number: 1, state: STATE_CREATED, guid: g2, filetime: 133_000_000_000_010_000, reserved: 0, size: 8 },
                IndexEntry { name: "Old".into(), name2: "Old".into(), etag: "\"0x1\"".into(), number: 3, state: STATE_DELETED, guid: Guid::random(), filetime: 1, reserved: 0, size: 0 },
            ],
        };
        std::fs::write(store.join(INDEX), build_index(&ix)).unwrap();
        ix
    }

    #[test]
    fn index_and_manifest_round_trip() {
        let ix = Index {
            version: 14,
            display: String::new(),
            package: "P!A".into(),
            filetime: 5,
            flags: 3,
            root_guid: "{X}".into(),
            reserved: [0, 0, 0, 0x10, 0, 0, 0, 0],
            entries: vec![IndexEntry { name: "a/b".into(), name2: "a/b".into(), etag: "e".into(), number: 2, state: 1, guid: Guid::random(), filetime: 9, reserved: 0, size: 3 }],
        };
        assert_eq!(parse_index(&build_index(&ix)).unwrap(), ix);
        let m = Manifest { constant: 4, blobs: vec![ManifestBlob { name: "Data".into(), cloud: Guid::random(), disk: Guid::random() }], trailing: vec![] };
        let b = build_manifest(&m);
        assert_eq!(b.len(), 8 + 160);
        assert_eq!(parse_manifest(&b).unwrap(), m);
        // fixed entry layout: name at 8..136, cloud id at 136..152, disk id at 152..168
        assert_eq!(&b[136..152], &m.blobs[0].cloud.0);
        assert_eq!(&b[152..168], &m.blobs[0].disk.0);
    }

    #[test]
    fn reads_a_store_and_skips_tombstones() {
        let store = tmp("read").join("0009000000416438_0000000000000000000000007B71E406");
        std::fs::create_dir_all(&store).unwrap();
        fixture(&store);
        let set = WGS.read(&store, &ReadOptions::default()).unwrap();
        assert_eq!(set.slots.len(), 2);
        assert_eq!(set.title.xbox_title_id.as_deref(), Some("7B71E406"));
        assert_eq!(set.title.scid.as_deref(), Some("00000000-0000-0000-0000-00007b71e406"));
        assert_eq!(set.slot("World-1").unwrap().blobs[0].read().unwrap(), b"world data");
        assert!(set.notes.is_empty(), "{:?}", set.notes);
        assert_eq!(WGS.detect(store.parent().unwrap()).unwrap().root, store);
        crate::util::remove_test_dir(store.parent().unwrap());
    }

    #[test]
    fn write_rules() {
        let store = tmp("write");
        let before = fixture(&store);
        // replace World-1 (has an ETag) and add a new container
        let mut set = SaveSet::new("t", Platform::Xbox);
        let mut w = Slot::new("World-1");
        w.blobs.push(Blob::from_bytes("Data", b"new world".to_vec()));
        set.slots.push(w);
        let mut n = Slot::new("Profile");
        n.blobs.push(Blob::from_bytes("Data", b"p".to_vec()));
        n.blobs.push(Blob::from_bytes("Extra", b"x".to_vec()));
        set.slots.push(n);
        let t = Target::new("wgs", &store);
        assert_eq!(WGS.write(&set, &t, &WriteOptions::default()).unwrap_err().code, Code::TARGET_EXISTS);
        WGS.write(&set, &t, &WriteOptions { overwrite: true, ..Default::default() }).unwrap();
        let ix = parse_index(&std::fs::read(store.join(INDEX)).unwrap()).unwrap();
        assert_eq!(ix.entries.len(), 4);
        assert!(ix.filetime > before.filetime);
        assert_eq!(ix.flags & FLAG_FULLY_UPLOADED, 0);
        assert_eq!(ix.flags & FLAG_FULLY_DOWNLOADED, FLAG_FULLY_DOWNLOADED);
        let w = ix.entries.iter().find(|e| e.name == "World-1").unwrap();
        assert_eq!((w.state, w.number, w.size, w.etag.as_str()), (STATE_MODIFIED, 8, 9, "\"0x8DEBCCC41BE9635\""));
        assert_eq!(w.filetime % 10_000, 0);
        let folder = store.join(w.guid.to_hex_name());
        assert!(!folder.join("container.7").exists(), "superseded manifest pruned");
        let p = ix.entries.iter().find(|e| e.name == "Profile").unwrap();
        assert_eq!((p.state, p.number, p.etag.as_str()), (STATE_CREATED, 1, ""));
        let back = WGS.read(&store, &ReadOptions::default()).unwrap();
        assert_eq!(back.slot("World-1").unwrap().blobs[0].read().unwrap(), b"new world");
        assert_eq!(back.slot("Profile").unwrap().blobs.len(), 2);
        assert_eq!(back.slot("Settings").unwrap().blobs[0].read().unwrap(), b"settings");
        // untouched container kept exactly
        let s = ix.entries.iter().find(|e| e.name == "Settings").unwrap();
        assert_eq!(s, &before.entries[1]);
        // the tombstone stays a tombstone
        assert_eq!(ix.entries.iter().find(|e| e.name == "Old").unwrap().state, STATE_DELETED);
        // a store with a conflict refuses writes
        let mut c = ix.clone();
        c.flags |= FLAG_CONFLICT;
        std::fs::write(store.join(INDEX), build_index(&c)).unwrap();
        assert_eq!(WGS.write(&set, &t, &WriteOptions { overwrite: true, ..Default::default() }).unwrap_err().code, Code::WGS_CONFLICT);
        crate::util::remove_test_dir(&store);
    }

    #[test]
    fn unchanged_blob_keeps_its_ids() {
        let store = tmp("keep");
        fixture(&store);
        let mut set = SaveSet::new("t", Platform::Xbox);
        let mut s = Slot::new("Settings");
        s.blobs.push(Blob::from_bytes("Data", b"settings".to_vec()));
        set.slots.push(s);
        WGS.write(&set, &Target::new("wgs", &store), &WriteOptions { overwrite: true, ..Default::default() }).unwrap();
        let ix = parse_index(&std::fs::read(store.join(INDEX)).unwrap()).unwrap();
        let e = ix.entries.iter().find(|e| e.name == "Settings").unwrap();
        let m = parse_manifest(&std::fs::read(store.join(e.guid.to_hex_name()).join(format!("container.{}", e.number))).unwrap()).unwrap();
        assert_eq!(m.blobs[0].disk.to_hex_name(), "0123456789AB4CDE8F0123456789ABCD");
        crate::util::remove_test_dir(&store);
    }

    #[test]
    fn sync_in_flight_is_reported() {
        let store = tmp("flight");
        let ix = fixture(&store);
        let e = &ix.entries[0];
        let folder = store.join(e.guid.to_hex_name());
        let other = Guid::random();
        std::fs::write(folder.join(other.to_hex_name()), b"incoming").unwrap();
        let mut m = parse_manifest(&std::fs::read(folder.join("container.7")).unwrap()).unwrap();
        m.blobs[0].cloud = other;
        std::fs::write(folder.join("container.7"), build_manifest(&m)).unwrap();
        let set = WGS.read(&store, &ReadOptions::default()).unwrap();
        assert!(set.notes.iter().any(|n| n.code == Code::WGS_SYNC_IN_FLIGHT));
        crate::util::remove_test_dir(&store);
    }
}
