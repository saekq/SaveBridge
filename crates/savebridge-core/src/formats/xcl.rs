//! XCL, ScarlettPort's second runtime (`runtime/xcl`):
//!
//! ```text
//! %LOCALAPPDATA%\XCL\<identity>\gamesave\<enc(scid|"default")>\<enc(container)>\b\<enc(blob)>
//!                                                               \<enc(container)>\display
//! ```
//!
//! `<identity>` is the package identity name from MicrosoftGame.config with
//! anything but letters, digits, `.`, `_`, `-` turned into `_` (the data root
//! moves with `XCL_DATA_ROOT`). `enc` keeps letters, digits, `.`, `_`, `-`
//! and space and writes other bytes as `%XX`, escaping Windows device names
//! and a trailing dot or space too. A folder with neither blobs nor `display`
//! is a container created but never written, and is not listed. Temporary
//! files start with `~xcltmp.`.
//!
//! Source: ScarlettPort `runtime/xcl/crates/xcl/src/hle/xgameruntime/gamesave.rs`
//! and `runtime/xcl/crates/xcl/src/launcher.rs` (data root, identity).

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions, Target, WriteOptions, WritePlan, WriteReport};
use crate::error::{sb, Code, Note, Result, SbError};
use crate::json::Value;
use crate::model::{Blob, Platform, SaveSet, Slot};
use crate::names::{valid_container_name, xcl_dec, xcl_enc, XCL_TMP_PREFIX};
use crate::util::{local_app_data, random_bytes, read_dir_sorted};

pub struct Xcl;
pub static XCL: Xcl = Xcl;

/// XCL's `sanitize` of the package identity used as the data folder name.
pub fn identity_folder(identity: &str) -> String {
    let t: String = identity.chars().map(|c| if c.is_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    if t.is_empty() {
        "title".into()
    } else {
        t
    }
}

pub fn data_root() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("XCL_DATA_ROOT").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    local_app_data().map(|b| b.join("XCL"))
}

fn blobs_in(dir: &Path) -> Vec<(String, PathBuf)> {
    read_dir_sorted(&dir.join("b"))
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter(|e| !e.file_name().to_string_lossy().starts_with(XCL_TMP_PREFIX))
        .map(|e| (xcl_dec(&e.file_name().to_string_lossy()), e.path()))
        .collect()
}

fn is_container(dir: &Path) -> bool {
    dir.join("b").is_dir() && (!blobs_in(dir).is_empty() || dir.join("display").is_file())
}

/// `(config, container dir)` pairs under a `gamesave` folder, a provider
/// folder, or a container folder.
fn find(root: &Path) -> Vec<(Option<String>, PathBuf)> {
    if is_container(root) {
        return vec![(None, root.to_path_buf())];
    }
    let dirs = |p: &Path| -> Vec<PathBuf> {
        read_dir_sorted(p).unwrap_or_default().into_iter().filter(|e| e.path().is_dir()).map(|e| e.path()).collect()
    };
    let mut direct: Vec<(Option<String>, PathBuf)> = dirs(root).into_iter().filter(|d| is_container(d)).map(|d| (None, d)).collect();
    if !direct.is_empty() {
        return direct;
    }
    // <identity>\gamesave level, or the gamesave folder itself
    let gamesave = if root.join("gamesave").is_dir() { root.join("gamesave") } else { root.to_path_buf() };
    for cfg in dirs(&gamesave) {
        let config = cfg.file_name().map(|n| xcl_dec(&n.to_string_lossy()));
        for d in dirs(&cfg) {
            if is_container(&d) {
                direct.push((config.clone(), d));
            }
        }
    }
    direct
}

impl Format for Xcl {
    fn id(&self) -> &'static str {
        "xcl"
    }
    fn name(&self) -> &'static str {
        "ScarlettPort XCL runtime"
    }
    fn platform(&self) -> Platform {
        Platform::Pc
    }
    fn about(&self) -> &'static str {
        "ScarlettPort's XCL runtime: one folder per container with a b\\ folder of blob files, under %LOCALAPPDATA%\\XCL\\<identity>\\gamesave."
    }
    fn can_write(&self) -> bool {
        true
    }
    fn target_hint(&self) -> &'static str {
        "the title's gamesave folder: %LOCALAPPDATA%\\XCL\\<identity>\\gamesave"
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        if !path.is_dir() {
            return None;
        }
        let n = find(path).len();
        if n == 0 {
            return None;
        }
        let hint = path.to_string_lossy().to_ascii_lowercase().contains("xcl");
        Some(Detection {
            format: "xcl",
            confidence: if hint { 92 } else { 80 },
            root: path.to_path_buf(),
            label: format!("XCL saves, {n} container{}", if n == 1 { "" } else { "s" }),
        })
    }

    fn read(&self, path: &Path, _opts: &ReadOptions) -> Result<SaveSet> {
        let found = find(path);
        if found.is_empty() {
            return Err(sb(Code::FORMAT_MISMATCH, format!("no XCL containers under {}", path.display())));
        }
        let mut set = SaveSet::new("xcl", Platform::Pc);
        set.source_path = Some(path.to_path_buf());
        for (config, dir) in found {
            let name = xcl_dec(&dir.file_name().unwrap_or_default().to_string_lossy());
            let mut slot = Slot::new(name.clone());
            slot.display_name = std::fs::read_to_string(dir.join("display")).unwrap_or_else(|_| name.clone());
            for (b, p) in blobs_in(&dir) {
                match Blob::from_file(b.clone(), &p) {
                    Ok(blob) => slot.blobs.push(blob),
                    Err(e) => set.notes.push(Note::from(e).ctx("container", name.as_str())),
                }
            }
            slot.modified = slot.blobs.iter().filter_map(|b| b.modified).max();
            slot.meta = Value::obj().with("config", config.clone()).with("folder", dir.display().to_string());
            if let Some(c) = config.filter(|c| c != "default") {
                set.title.scid.get_or_insert(c);
            }
            set.slots.push(slot);
        }
        // <data>\<identity>\gamesave: the identity is the package name
        let mut p = Some(path);
        while let Some(cur) = p {
            if cur.file_name().map(|n| n.eq_ignore_ascii_case("gamesave")).unwrap_or(false) {
                set.title.package = cur.parent().and_then(|x| x.file_name()).map(|n| n.to_string_lossy().into_owned());
                break;
            }
            p = cur.parent();
        }
        set.sort();
        Ok(set)
    }

    fn plan(&self, set: &SaveSet, target: &Target) -> Result<WritePlan> {
        let config = target.opt("scid").or(set.title.scid.as_deref()).unwrap_or("default");
        let mut enc_config = xcl_enc(config);
        if enc_config.is_empty() {
            enc_config = "default".into();
        }
        let provider = target.path.join(enc_config);
        let mut plan = WritePlan { readback_root: provider.clone(), ..Default::default() };
        let mut seen = std::collections::HashSet::new();
        for s in &set.slots {
            if s.name.is_empty() || s.name.len() > 256 {
                return Err(sb(Code::CONTAINER_NAME_INVALID, format!("XCL takes container names of 1 to 256 bytes, not {:?}", s.name)));
            }
            let folder = xcl_enc(&s.name);
            if !seen.insert(folder.to_lowercase()) {
                return Err(sb(Code::NAME_COLLISION, format!("{:?} collides with another container on Windows", s.name)));
            }
            let dir = provider.join(&folder);
            if is_container(&dir) {
                plan.existing_slots.push(s.name.clone());
            }
            if dir.exists() {
                plan.touches.push(dir);
            } else {
                plan.creates.push(dir);
            }
            if !valid_container_name(&s.name) {
                plan.notes.push(Note::new(Code::CONTAINER_NAME_INVALID, format!("{:?} is not a valid XGameSave container name", s.name)).ctx("container", s.name.as_str()));
            }
            let mut blob_seen = std::collections::HashSet::new();
            for b in &s.blobs {
                if b.name.is_empty() || !blob_seen.insert(xcl_enc(&b.name).to_lowercase()) {
                    return Err(sb(Code::NAME_COLLISION, format!("blob {:?} in {:?} is empty or collides on Windows", b.name, s.name)));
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
        let mut report = WriteReport { readback_root: plan.readback_root.clone(), notes: plan.notes.clone(), ..Default::default() };
        if opts.dry_run {
            return Ok(report);
        }
        let _lock = super::TargetLock::take(&plan.readback_root)?;
        // Every blob of every container is written first, then all are
        // renamed into place: a write cut off part-way changes nothing.
        let mut staging = super::Staging::new();
        let mut done = Vec::new();
        for s in &set.slots {
            let dir = plan.readback_root.join(xcl_enc(&s.name));
            if is_container(&dir) && !opts.overwrite {
                return Err(SbError::code(Code::TARGET_EXISTS).ctx("container", s.name.as_str()).ctx("path", dir.display().to_string()));
            }
            let bdir = dir.join("b");
            staging.dir(&bdir)?;
            for b in &s.blobs {
                let tmp = bdir.join(format!("{XCL_TMP_PREFIX}{}.{}", std::process::id(), crate::util::hex(&random_bytes(4))));
                staging.blob(tmp, bdir.join(xcl_enc(&b.name)), b)?;
            }
            let keep: std::collections::HashSet<String> = s.blobs.iter().map(|b| xcl_enc(&b.name)).collect();
            done.push((s, dir, bdir, keep));
        }
        report.written.extend(staging.commit()?);
        for (s, dir, bdir, keep) in done {
            // The container is replaced as a whole: blobs the new set lacks go.
            for e in read_dir_sorted(&bdir).unwrap_or_default() {
                let f = e.file_name().to_string_lossy().into_owned();
                if !keep.contains(&f) && !f.starts_with(XCL_TMP_PREFIX) && e.path().is_file() {
                    std::fs::remove_file(e.path()).map_err(|er| SbError::io(er, &e.path()))?;
                }
            }
            let display = if s.display_name.is_empty() { &s.name } else { &s.display_name };
            crate::util::write_atomic(&dir.join("display"), display.as_bytes()).map_err(|e| SbError::io(e, &dir))?;
            report.written.push(dir.join("display"));
        }
        Ok(report)
    }

    fn default_locations(&self) -> Vec<PathBuf> {
        data_root().into_iter().collect()
    }
}

/// `gamesave` folders under the XCL data root: `(identity, path)`.
pub fn gamesave_roots() -> Vec<(String, PathBuf)> {
    let Some(root) = data_root() else { return Vec::new() };
    gamesave_roots_in(&root)
}

/// `gamesave` folders under an XCL data root.
pub fn gamesave_roots_in(root: &Path) -> Vec<(String, PathBuf)> {
    read_dir_sorted(root)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.path().join("gamesave").is_dir())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().join("gamesave")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_read_round_trip() {
        let root = crate::util::test_dir("sb-xcl");
        let gamesave = root.join("Some.Identity").join("gamesave");
        let mut set = SaveSet::new("t", Platform::Xbox);
        let mut s = Slot::new("SLOT 1/x");
        s.display_name = "Slot one".into();
        s.blobs.push(Blob::from_bytes("data.bin", vec![9; 100]));
        s.blobs.push(Blob::from_bytes("CON", vec![1]));
        set.slots.push(s);
        let t = Target::new("xcl", &gamesave);
        XCL.write(&set, &t, &WriteOptions::default()).unwrap();
        let cdir = gamesave.join("default").join("SLOT 1%2Fx");
        assert!(cdir.join("b").join("data.bin").is_file());
        assert!(cdir.join("b").join("%43ON").is_file());
        assert_eq!(std::fs::read_to_string(cdir.join("display")).unwrap(), "Slot one");
        let back = XCL.read(&gamesave, &ReadOptions::default()).unwrap();
        assert_eq!(back.semantic_hash(), set.semantic_hash());
        assert_eq!(back.title.package.as_deref(), Some("Some.Identity"));
        assert!(XCL.detect(&root.join("Some.Identity")).is_some());
        // overwrite replaces the blob set exactly
        let mut set2 = set.clone();
        set2.slots[0].blobs.truncate(1);
        assert_eq!(XCL.write(&set2, &t, &WriteOptions::default()).unwrap_err().code, Code::TARGET_EXISTS);
        XCL.write(&set2, &t, &WriteOptions { overwrite: true, ..Default::default() }).unwrap();
        let back2 = XCL.read(&gamesave, &ReadOptions::default()).unwrap();
        assert_eq!(back2.semantic_hash(), set2.semantic_hash());
        crate::util::remove_test_dir(&root);
    }

    #[test]
    fn identity_sanitizing() {
        assert_eq!(identity_folder("Take Two.GTA VI!"), "Take_Two.GTA_VI_");
        assert_eq!(identity_folder(""), "title");
    }
}
