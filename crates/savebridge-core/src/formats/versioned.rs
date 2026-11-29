//! The versioned XGameSave layout of the ScarlettPort runtime (`engine/`),
//! its VIctory ancestor, and Leonida's D3D12 runtime (`leonida.exe`), which
//! all share `xgamesave.rs`:
//!
//! ```text
//! <saves>/<XUID %016X>/<file_name(scid|"default")>/<file_name(name)[..100]>~<fnv1a64(name) %016x>/v<N>/{0, 1, ..., manifest}
//! ```
//!
//! * `<saves>` is `<data>/<TitleId %08X>/saves`, or `<data>/<TitleId>/slots/<slot>/saves`
//!   with `SCARLETT_SAVE_SLOT`; `<data>` is `%LOCALAPPDATA%\ScarlettPort\data`
//!   (`SCARLETT_DATA_DIR`), or for Leonida `%LOCALAPPDATA%\leonida\data` (`LEONIDA_DATA_DIR`).
//! * The only user is XUID `0x0009000000000001`.
//! * `manifest` is u32-LE length-prefixed UTF-8 strings: container name,
//!   display name, then blob names; blob `i` is the file `i`.
//! * The highest `v<N>` with a readable manifest is the container; an update
//!   is staged as `v<N>.new` and committed by one rename. The runtime deletes
//!   older versions and `.new` leftovers when it next opens the container.
//!
//! Sources: ScarlettPort `engine/crates/scarlett-hle/src/modules/xgamesave.rs`,
//! `engine/crates/scarlett-core/src/{saves,config}.rs`, Leonida
//! `d3d12/crates/leonida-hle/src/modules/xgamesave.rs`, `tools/leonida_saves.py`.

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions, Target, WriteOptions, WritePlan, WriteReport};
use crate::error::{sb, Code, Note, Result, SbError};
use crate::json::Value;
use crate::model::{Blob, Platform, SaveSet, Slot};
use crate::names::{valid_container_name, versioned_container_dir, versioned_decode, versioned_file_name};
use crate::util::{local_app_data, read_dir_sorted, Reader};

pub const XUID: &str = "0009000000000001";
pub const MANIFEST: &str = "manifest";
pub const MAX_UPDATE: u64 = 16 << 20;
pub const QUOTA: u64 = 256 << 20;

pub struct Versioned {
    id: &'static str,
    name: &'static str,
    leonida: bool,
}

pub static SCARLETT: Versioned = Versioned { id: "scarlett", name: "ScarlettPort runtime", leonida: false };
pub static LEONIDA_D3D12: Versioned = Versioned { id: "leonida-d3d12", name: "Leonida D3D12 runtime", leonida: true };

/// GTA VI's Xbox title id, as Leonida names its data folder.
pub const GTA6_TITLE_ID: &str = "7952987A";

pub fn build_manifest(name: &str, display: &str, blobs: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in [name, display].into_iter().chain(blobs.iter().copied()) {
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

/// `[name, display, blob...]`, or `None` for anything the runtime could not
/// have written (it needs at least the two names).
pub fn parse_manifest(bytes: &[u8]) -> Option<Vec<String>> {
    let mut r = Reader::new(bytes);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        let len = r.u32()? as usize;
        out.push(String::from_utf8(r.bytes(len)?.to_vec()).ok()?);
    }
    (out.len() >= 2).then_some(out)
}

/// `v1`, `v2`, ... exactly as the runtime names commits (not `v01`, `v0`, `v+1`).
pub fn version_number(file: &str) -> Option<u64> {
    let n = file.strip_prefix('v')?.parse::<u64>().ok()?;
    (n > 0 && format!("v{n}") == file).then_some(n)
}

pub struct ContainerRead {
    pub dir: PathBuf,
    pub version: u64,
    pub highest: u64,
    pub name: String,
    pub display: String,
    pub blobs: Vec<(String, PathBuf)>,
    pub problems: Vec<Note>,
}

/// The newest readable committed version of a container folder, as the
/// runtime picks it. `Ok(None)` if the folder has no version at all.
pub fn read_container(dir: &Path) -> Result<Option<ContainerRead>> {
    let mut versions = Vec::new();
    let mut highest = 0;
    for e in read_dir_sorted(dir).map_err(|e| SbError::io(e, dir))? {
        let file = e.file_name().to_string_lossy().into_owned();
        if let Some(n) = version_number(&file) {
            highest = highest.max(n);
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                versions.push(n);
            }
        }
    }
    versions.sort_unstable_by(|a, b| b.cmp(a));
    let mut problems = Vec::new();
    for n in &versions {
        let vdir = dir.join(format!("v{n}"));
        let Some(names) = std::fs::read(vdir.join(MANIFEST)).ok().and_then(|b| parse_manifest(&b)) else {
            problems.push(Note::new(Code::MANIFEST_INVALID, format!("v{n} has no readable manifest")).ctx("version", *n));
            continue;
        };
        let mut it = names.into_iter();
        let name = it.next().unwrap();
        let display = it.next().unwrap();
        let blobs: Vec<(String, PathBuf)> = it.enumerate().map(|(i, b)| (b, vdir.join(i.to_string()))).collect();
        return Ok(Some(ContainerRead { dir: dir.to_path_buf(), version: *n, highest, name, display, blobs, problems }));
    }
    if versions.is_empty() {
        Ok(None)
    } else {
        Err(sb(Code::MANIFEST_INVALID, format!("{}: no save version has a readable manifest", dir.display())))
    }
}

fn is_container_dir_name(name: &str) -> bool {
    match name.rsplit_once('~') {
        Some((_, hash)) => hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && !name.ends_with(".gone"),
        None => false,
    }
}

fn is_xuid_dir(name: &str) -> bool {
    name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Container folders under `root`, with the `(user, config)` they sit in
/// when `root` is above provider level. Depth-limited.
fn find_containers(root: &Path) -> Vec<(Option<String>, Option<String>, PathBuf)> {
    let mut out = Vec::new();
    let children = |p: &Path| -> Vec<(String, PathBuf)> {
        read_dir_sorted(p)
            .map(|v| {
                v.into_iter()
                    .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                    .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
                    .collect()
            })
            .unwrap_or_default()
    };
    // root is a container folder itself
    if let Some(name) = root.file_name().and_then(|n| n.to_str()) {
        if is_container_dir_name(name) {
            out.push((None, None, root.to_path_buf()));
            return out;
        }
    }
    let top = children(root);
    // provider level: container folders directly inside
    let direct: Vec<_> = top.iter().filter(|(n, _)| is_container_dir_name(n)).collect();
    if !direct.is_empty() {
        for (_, p) in direct {
            out.push((None, None, p.clone()));
        }
        return out;
    }
    // user level: <config>/<container>
    if let Some(user) = root.file_name().and_then(|n| n.to_str()).filter(|n| is_xuid_dir(n)) {
        for (config, cp) in &top {
            for (c, p) in children(cp) {
                if is_container_dir_name(&c) {
                    out.push((Some(user.to_string()), Some(config.clone()), p));
                }
            }
        }
        return out;
    }
    // saves level: <XUID>/<config>/<container>
    for (user, up) in top.iter().filter(|(n, _)| is_xuid_dir(n)) {
        for (config, cp) in children(up) {
            for (c, p) in children(&cp) {
                if is_container_dir_name(&c) {
                    out.push((Some(user.clone()), Some(config.clone()), p));
                }
            }
        }
    }
    if out.is_empty() && root.join("saves").is_dir() {
        // title level: <TitleId>/saves (slots are separate save sets; pick them explicitly)
        return find_containers(&root.join("saves"));
    }
    out
}

/// The `saves` folder for a title folder and optional slot, following
/// ScarlettPort's rule that slot `default` means the pre-slot place while
/// `slots/default` does not exist and `storage` or `saves` does.
pub fn saves_root_for(title_dir: &Path, slot: Option<&str>) -> PathBuf {
    match slot.filter(|s| !s.is_empty()) {
        None => title_dir.join("saves"),
        Some("default")
            if !title_dir.join("slots").join("default").exists()
                && (title_dir.join("storage").exists() || title_dir.join("saves").exists()) =>
        {
            title_dir.join("saves")
        }
        Some(s) => title_dir.join("slots").join(s).join("saves"),
    }
}

/// ScarlettPort's slot-name rule (1-64 of letters, digits, `-`, `_`, `.`, not leading `.`).
pub fn valid_slot_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn title_id_from_path(p: &Path) -> Option<String> {
    let comps: Vec<String> = p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    comps.iter().rev().find(|c| c.len() == 8 && c.bytes().all(|b| b.is_ascii_hexdigit())).map(|c| c.to_ascii_uppercase())
}

impl Versioned {
    fn data_dir(&self) -> Option<PathBuf> {
        let var = if self.leonida { "LEONIDA_DATA_DIR" } else { "SCARLETT_DATA_DIR" };
        if let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(v));
        }
        let base = local_app_data()?;
        Some(if self.leonida { base.join("leonida").join("data") } else { base.join("ScarlettPort").join("data") })
    }

    fn path_hint(&self, p: &Path) -> i32 {
        let s = p.to_string_lossy().to_ascii_lowercase();
        let leo = s.contains("leonida") || s.contains("7952987a");
        let sp = s.contains("scarlettport") || s.contains("victory");
        match (self.leonida, leo, sp) {
            (true, true, _) | (false, _, true) => 5,
            (true, false, true) | (false, true, false) => -5,
            _ => if self.leonida { -1 } else { 0 },
        }
    }
}

impl Format for Versioned {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn platform(&self) -> Platform {
        Platform::Pc
    }
    fn about(&self) -> &'static str {
        if self.leonida {
            "Leonida's D3D12 runtime (leonida.exe): versioned XGameSave containers under %LOCALAPPDATA%\\leonida\\data\\7952987A\\saves."
        } else {
            "ScarlettPort runtime (and VIctory): versioned XGameSave containers under %LOCALAPPDATA%\\ScarlettPort\\data\\<TitleId>\\saves."
        }
    }
    fn can_write(&self) -> bool {
        true
    }
    fn target_hint(&self) -> &'static str {
        "the title's saves folder: <data>\\<TitleId>\\saves (or ...\\slots\\<slot>\\saves)"
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        if !path.is_dir() {
            return None;
        }
        let found = find_containers(path);
        let readable = found.iter().filter(|(_, _, p)| matches!(read_container(p), Ok(Some(_)))).count();
        if readable == 0 {
            return None;
        }
        let conf = (90 + self.path_hint(path)).clamp(0, 100) as u8;
        Some(Detection {
            format: self.id,
            confidence: conf,
            root: path.to_path_buf(),
            label: format!("{} saves, {readable} container{}", self.name, if readable == 1 { "" } else { "s" }),
        })
    }

    fn read(&self, path: &Path, _opts: &ReadOptions) -> Result<SaveSet> {
        if !path.is_dir() {
            return Err(sb(Code::NOT_FOUND, format!("{} is not a folder", path.display())));
        }
        let mut set = SaveSet::new(self.id, Platform::Pc);
        set.source_path = Some(path.to_path_buf());
        set.title.xbox_title_id = title_id_from_path(path);
        let found = find_containers(path);
        if found.is_empty() {
            return Err(sb(Code::FORMAT_MISMATCH, format!("no {} containers under {}", self.name, path.display())));
        }
        let mut providers = Vec::new();
        for (user, config, dir) in found {
            let c = match read_container(&dir) {
                Ok(Some(c)) => c,
                Ok(None) => continue,
                Err(e) => {
                    set.notes.push(Note::from(e).ctx("folder", dir.display().to_string()));
                    continue;
                }
            };
            let mut slot = Slot::new(c.name.clone());
            slot.display_name = c.display.clone();
            for n in c.problems {
                set.notes.push(n.ctx("container", c.name.as_str()));
            }
            let expected = versioned_container_dir(&c.name);
            let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if folder != expected {
                set.notes.push(
                    Note::new(Code::FOLDER_NAME_MISMATCH, format!("container {:?} is in {folder}, expected {expected}", c.name))
                        .ctx("container", c.name.as_str()),
                );
            }
            for (bname, bpath) in &c.blobs {
                match Blob::from_file(bname.clone(), bpath) {
                    Ok(b) => slot.blobs.push(b),
                    Err(_) => set.notes.push(
                        Note::new(Code::BLOB_MISSING, format!("container {:?}: blob {bname:?} (file {}) is missing", c.name, bpath.display()))
                            .ctx("container", c.name.as_str()),
                    ),
                }
            }
            slot.modified = slot.blobs.iter().filter_map(|b| b.modified).max();
            let config_name = config.as_deref().and_then(versioned_decode);
            slot.meta = Value::obj()
                .with("version", c.version)
                .with("highest_version", c.highest)
                .with("folder", folder)
                .with("user", user.clone())
                .with("config", config_name.clone());
            if let (Some(u), Some(cf)) = (&user, &config_name) {
                let key = format!("{u}/{cf}");
                if !providers.contains(&key) {
                    providers.push(key);
                }
            }
            set.slots.push(slot);
        }
        if let Some(first) = set.slots.first() {
            if let Some(cf) = first.meta.get("config").and_then(Value::as_str) {
                if cf != "default" {
                    set.title.scid = Some(cf.to_string());
                }
            }
        }
        set.meta.set("providers", providers);
        set.sort();
        Ok(set)
    }

    fn plan(&self, set: &SaveSet, target: &Target) -> Result<WritePlan> {
        let user = target.opt("user").unwrap_or(XUID);
        if !is_xuid_dir(user) {
            return Err(sb(Code::INVALID_ARGUMENT, format!("user folder {user:?} must be 16 hex digits")));
        }
        let config = target.opt("scid").or_else(|| set.title.scid.as_deref()).unwrap_or("default");
        let provider = target.path.join(user).join(versioned_file_name(config));
        let mut plan = WritePlan { readback_root: provider.clone(), ..Default::default() };
        let mut used: u64 = 0;
        if provider.is_dir() {
            for (_, _, d) in find_containers(&provider) {
                if let Ok(Some(c)) = read_container(&d) {
                    if !set.slots.iter().any(|s| s.name == c.name) {
                        used += c.blobs.iter().filter_map(|(_, p)| p.metadata().ok()).map(|m| m.len()).sum::<u64>();
                    }
                }
            }
        }
        let mut lower = std::collections::HashSet::new();
        for s in &set.slots {
            let dir = provider.join(versioned_container_dir(&s.name));
            if matches!(read_container(&dir), Ok(Some(_))) {
                plan.existing_slots.push(s.name.clone());
            }
            if dir.exists() {
                plan.touches.push(dir.clone());
            } else {
                plan.creates.push(dir.clone());
            }
            if !valid_container_name(&s.name) {
                plan.notes.push(Note::new(Code::CONTAINER_NAME_INVALID, format!("{:?} is not a valid XGameSave container name", s.name)).ctx("container", s.name.as_str()));
            }
            if s.total_size() > MAX_UPDATE {
                plan.notes.push(Note::new(Code::BLOB_SIZE_EXCEEDED, format!("{:?} holds {} bytes", s.name, s.total_size())).ctx("container", s.name.as_str()));
            }
            let mut blob_lower = std::collections::HashSet::new();
            for b in &s.blobs {
                if b.name.is_empty() {
                    return Err(sb(Code::BLOB_NAME_INVALID, format!("container {:?} has a blob without a name", s.name)));
                }
                // Blob names live in the manifest, so case only matters to the game.
                blob_lower.insert(b.name.clone());
            }
            if !lower.insert(s.name.clone()) {
                return Err(sb(Code::NAME_COLLISION, format!("two slots are both named {:?}", s.name)));
            }
            used += s.total_size();
            plan.slot_names.push(s.name.clone());
        }
        if used > QUOTA {
            plan.notes.push(Note::new(Code::QUOTA_EXCEEDED, format!("the provider would hold {used} bytes")));
        }
        Ok(plan)
    }

    fn write(&self, set: &SaveSet, target: &Target, opts: &WriteOptions) -> Result<WriteReport> {
        let plan = self.plan(set, target)?;
        let mut report = WriteReport { readback_root: plan.readback_root.clone(), notes: plan.notes.clone(), ..Default::default() };
        if opts.dry_run {
            return Ok(report);
        }
        let _lock = super::TargetLock::take(&plan.readback_root)?;
        for s in &set.slots {
            let dir = plan.readback_root.join(versioned_container_dir(&s.name));
            let current = if dir.is_dir() { read_container(&dir).ok().flatten() } else { None };
            if let Some(c) = &current {
                if c.name != s.name {
                    // Another name that hashes alike: the runtime refuses to mix them too.
                    return Err(sb(Code::NAME_COLLISION, format!("{} already holds container {:?}", dir.display(), c.name)));
                }
                if !opts.overwrite {
                    return Err(SbError::code(Code::TARGET_EXISTS).ctx("container", s.name.as_str()).ctx("path", dir.display().to_string()));
                }
            }
            let highest = current.as_ref().map(|c| c.highest).unwrap_or_else(|| {
                read_dir_sorted(&dir)
                    .map(|v| v.iter().filter_map(|e| version_number(&e.file_name().to_string_lossy())).max().unwrap_or(0))
                    .unwrap_or(0)
            });
            let number = highest + 1;
            let mut staged = dir.join(format!("v{number}.new"));
            let mut k = 1;
            while staged.exists() {
                staged = dir.join(format!("v{number}.{k}.new"));
                k += 1;
            }
            std::fs::create_dir_all(&staged).map_err(|e| SbError::io(e, &staged))?;
            let mut blobs: Vec<&Blob> = s.blobs.iter().collect();
            blobs.sort_by(|a, b| a.name.cmp(&b.name));
            let result = (|| -> Result<()> {
                for (i, b) in blobs.iter().enumerate() {
                    super::copy_blob_to(&staged.join(i.to_string()), b)?;
                }
                let names: Vec<&str> = blobs.iter().map(|b| b.name.as_str()).collect();
                let display = if s.display_name.is_empty() { s.name.as_str() } else { s.display_name.as_str() };
                let manifest = build_manifest(&s.name, display, &names);
                crate::util::write_synced(&staged.join(MANIFEST), &manifest).map_err(|e| SbError::io(e, &staged))?;
                let committed = dir.join(format!("v{number}"));
                crate::util::rename_replace(&staged, &committed).map_err(|e| SbError::io(e, &committed))?;
                report.written.push(committed);
                Ok(())
            })();
            if let Err(e) = result {
                let _ = std::fs::remove_dir_all(&staged);
                return Err(e);
            }
        }
        Ok(report)
    }

    fn default_locations(&self) -> Vec<PathBuf> {
        let mut v = Vec::new();
        if let Some(d) = self.data_dir() {
            if self.leonida {
                v.push(d.join(GTA6_TITLE_ID).join("saves"));
            } else {
                v.push(d);
            }
        }
        if !self.leonida {
            if let Some(base) = local_app_data() {
                v.push(base.join("victory").join("data"));
            }
        }
        v
    }
}

/// Saves folders under a ScarlettPort-style data folder: every
/// `<TitleId>/saves` and `<TitleId>/slots/<slot>/saves`.
pub fn saves_roots_under(data_dir: &Path) -> Vec<(String, Option<String>, PathBuf)> {
    let mut out = Vec::new();
    for e in read_dir_sorted(data_dir).unwrap_or_default() {
        let title = e.file_name().to_string_lossy().into_owned();
        if !(title.len() == 8 && title.bytes().all(|b| b.is_ascii_hexdigit())) {
            continue;
        }
        let t = e.path();
        if t.join("saves").is_dir() {
            out.push((title.clone(), None, t.join("saves")));
        }
        for s in read_dir_sorted(&t.join("slots")).unwrap_or_default() {
            let slot = s.file_name().to_string_lossy().into_owned();
            if s.path().join("saves").is_dir() {
                out.push((title.clone(), Some(slot), s.path().join("saves")));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::Target;

    fn tmp(name: &str) -> PathBuf {
        crate::util::test_dir(&format!("sb-versioned-{name}"))
    }

    fn sample() -> SaveSet {
        let mut set = SaveSet::new("test", Platform::Xbox);
        let mut s = Slot::new("SLOT0");
        s.display_name = "Story save".into();
        s.blobs.push(Blob::from_bytes("savegame", b"JSAV....".to_vec()));
        s.blobs.push(Blob::from_bytes("chives.dat", vec![1, 2, 3]));
        set.slots.push(s);
        let mut p = Slot::new("profile/settings");
        p.blobs.push(Blob::from_bytes("data", b"{}".to_vec()));
        set.slots.push(p);
        set
    }

    #[test]
    fn manifest_round_trip_and_rules() {
        let m = build_manifest("SLOT0", "Disp", &["a", "b"]);
        assert_eq!(parse_manifest(&m).unwrap(), vec!["SLOT0", "Disp", "a", "b"]);
        assert!(parse_manifest(&build_manifest("x", "y", &[])[..5]).is_none());
        assert!(parse_manifest(&[1, 0, 0, 0, b'a']).is_none()); // one name only
        assert_eq!(version_number("v12"), Some(12));
        for bad in ["v0", "v01", "v+1", "v", "x1", "v1.new"] {
            assert_eq!(version_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn write_then_read_back_and_update() {
        let saves = tmp("rw");
        let set = sample();
        let t = Target::new("scarlett", &saves);
        let opts = WriteOptions::default();
        SCARLETT.write(&set, &t, &opts).unwrap();
        let provider = saves.join(XUID).join("default");
        let dir = provider.join(versioned_container_dir("SLOT0"));
        assert!(dir.join("v1").join(MANIFEST).is_file());
        assert_eq!(std::fs::read(dir.join("v1").join("0")).unwrap(), vec![1, 2, 3]); // sorted: chives.dat first
        let back = SCARLETT.read(&saves, &ReadOptions::default()).unwrap();
        assert_eq!(back.semantic_hash(), set.semantic_hash());
        assert_eq!(back.slot("SLOT0").unwrap().display_name, "Story save");
        assert!(back.notes.is_empty(), "{:?}", back.notes);
        // detection finds it at every level
        for p in [&saves, &saves.join(XUID), &provider, &dir] {
            assert!(SCARLETT.detect(p).is_some(), "{}", p.display());
        }
        // a second write without overwrite is refused; with it, v2 appears
        assert_eq!(SCARLETT.write(&set, &t, &opts).unwrap_err().code, Code::TARGET_EXISTS);
        let opts2 = WriteOptions { overwrite: true, ..Default::default() };
        SCARLETT.write(&set, &t, &opts2).unwrap();
        assert!(dir.join("v2").join(MANIFEST).is_file());
        let c = read_container(&dir).unwrap().unwrap();
        assert_eq!((c.version, c.highest), (2, 2));
        crate::util::remove_test_dir(&saves);
    }

    #[test]
    fn newest_readable_version_wins() {
        let d = tmp("versions");
        let c = d.join(versioned_container_dir("A"));
        std::fs::create_dir_all(c.join("v1")).unwrap();
        std::fs::write(c.join("v1").join(MANIFEST), build_manifest("A", "", &["x"])).unwrap();
        std::fs::write(c.join("v1").join("0"), b"old").unwrap();
        std::fs::create_dir_all(c.join("v3")).unwrap(); // broken newer version
        std::fs::write(c.join("v3").join(MANIFEST), b"\xff\xff").unwrap();
        std::fs::create_dir_all(c.join("v4.new")).unwrap(); // unfinished update
        let r = read_container(&c).unwrap().unwrap();
        assert_eq!((r.version, r.highest), (1, 3));
        assert_eq!(r.problems.len(), 1);
        crate::util::remove_test_dir(&d);
    }

    #[test]
    fn slot_folders() {
        let t = tmp("slots");
        assert_eq!(saves_root_for(&t, None), t.join("saves"));
        assert_eq!(saves_root_for(&t, Some("run2")), t.join("slots/run2/saves"));
        assert_eq!(saves_root_for(&t, Some("default")), t.join("slots/default/saves")); // nothing yet
        std::fs::create_dir_all(t.join("saves")).unwrap();
        assert_eq!(saves_root_for(&t, Some("default")), t.join("saves")); // pre-slot place
        assert!(valid_slot_name("A_b.1") && !valid_slot_name(".x") && !valid_slot_name("a/b"));
        crate::util::remove_test_dir(&t);
    }
}
