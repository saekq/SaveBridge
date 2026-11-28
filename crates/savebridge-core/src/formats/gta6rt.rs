//! Leonida's recompiled runtime (gta6rt, `runtime/shims/xgameruntime_gamesave.cpp`):
//!
//! ```text
//! <root>\local-user\<encode_name(container)>\<encode_name(blob)>
//!                   \<encode_name(container)>\.display
//! ```
//!
//! `<root>` is `LEONIDA_SAVE_DIR`, else `%LOCALAPPDATA%\Leonida\saves`. The
//! service configuration id is not part of the path. `encode_name` keeps
//! letters, digits, `_`, `-`, and `.` except as the first character; every
//! other UTF-8 byte is `%XX` (upper case). A file name `encode_name` could not
//! have produced (`.display`, `name~` temporaries, strays) is not a blob.
//! An update writes `<blob>~` and renames it over the blob.
//!
//! Sources: Leonida `runtime/shims/xgameruntime_gamesave.cpp`, `docs/saves.md`,
//! `tools/saves.py import`.

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions, Target, WriteOptions, WritePlan, WriteReport};
use crate::error::{sb, Code, Note, Result, SbError};
use crate::json::Value;
use crate::model::{Blob, Platform, SaveSet, Slot};
use crate::names::{gta6rt_decode, gta6rt_encode, valid_container_name};
use crate::util::{local_app_data, read_dir_sorted};

pub struct Gta6rt;
pub static GTA6RT: Gta6rt = Gta6rt;

pub const USER_DIR: &str = "local-user";
pub const DISPLAY: &str = ".display";

pub fn save_root() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("LEONIDA_SAVE_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    local_app_data().map(|b| b.join("Leonida").join("saves"))
}

fn user_dir_of(path: &Path) -> Option<PathBuf> {
    if path.file_name().map(|n| n == USER_DIR).unwrap_or(false) && path.is_dir() {
        return Some(path.to_path_buf());
    }
    let u = path.join(USER_DIR);
    u.is_dir().then_some(u)
}

fn blobs_in(dir: &Path) -> Vec<(String, PathBuf)> {
    read_dir_sorted(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| gta6rt_decode(&e.file_name().to_string_lossy()).map(|n| (n, e.path())))
        .collect()
}

fn containers(user_dir: &Path) -> Vec<(String, PathBuf)> {
    read_dir_sorted(user_dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| gta6rt_decode(&e.file_name().to_string_lossy()).map(|n| (n, e.path())))
        .collect()
}

impl Format for Gta6rt {
    fn id(&self) -> &'static str {
        "gta6rt"
    }
    fn name(&self) -> &'static str {
        "Leonida recompiled runtime (gta6rt)"
    }
    fn platform(&self) -> Platform {
        Platform::Pc
    }
    fn about(&self) -> &'static str {
        "Leonida's recompiled runtime: one folder per container under %LOCALAPPDATA%\\Leonida\\saves\\local-user, one file per blob."
    }
    fn can_write(&self) -> bool {
        true
    }
    fn target_hint(&self) -> &'static str {
        "the save root (the folder holding local-user): LEONIDA_SAVE_DIR or %LOCALAPPDATA%\\Leonida\\saves"
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        let user = user_dir_of(path)?;
        let n = containers(&user).len();
        Some(Detection {
            format: "gta6rt",
            confidence: if n > 0 { 93 } else { 60 },
            root: user.parent().unwrap_or(&user).to_path_buf(),
            label: format!("Leonida gta6rt saves, {n} container{}", if n == 1 { "" } else { "s" }),
        })
    }

    fn read(&self, path: &Path, _opts: &ReadOptions) -> Result<SaveSet> {
        let user = user_dir_of(path).ok_or_else(|| sb(Code::FORMAT_MISMATCH, format!("no {USER_DIR} folder in {}", path.display())))?;
        let mut set = SaveSet::new("gta6rt", Platform::Pc);
        set.source_path = Some(path.to_path_buf());
        set.title.xbox_title_id = Some(super::versioned::GTA6_TITLE_ID.into());
        for (name, dir) in containers(&user) {
            let mut slot = Slot::new(name.clone());
            slot.display_name = std::fs::read_to_string(dir.join(DISPLAY)).unwrap_or_default();
            for (b, p) in blobs_in(&dir) {
                match Blob::from_file(b, &p) {
                    Ok(blob) => slot.blobs.push(blob),
                    Err(e) => set.notes.push(Note::from(e).ctx("container", name.as_str())),
                }
            }
            slot.modified = slot.blobs.iter().filter_map(|b| b.modified).max();
            slot.meta = Value::obj().with("folder", dir.display().to_string());
            set.slots.push(slot);
        }
        set.sort();
        Ok(set)
    }

    fn plan(&self, set: &SaveSet, target: &Target) -> Result<WritePlan> {
        let user = if target.path.file_name().map(|n| n == USER_DIR).unwrap_or(false) {
            target.path.clone()
        } else {
            target.path.join(USER_DIR)
        };
        let mut plan = WritePlan { readback_root: user.parent().unwrap_or(&user).to_path_buf(), ..Default::default() };
        let mut seen = std::collections::HashSet::new();
        for s in &set.slots {
            if s.name.is_empty() || s.name.len() > 256 {
                return Err(sb(Code::CONTAINER_NAME_INVALID, format!("container names are 1 to 256 bytes, not {:?}", s.name)));
            }
            let folder = gta6rt_encode(&s.name);
            if let Some(why) = crate::names::windows_name_problem(&folder) {
                return Err(sb(Code::CONTAINER_NAME_INVALID, format!("container {:?} is stored as {folder:?}: {why}; map it to another name", s.name)));
            }
            if !seen.insert(crate::names::windows_key(&folder)) {
                return Err(sb(Code::NAME_COLLISION, format!("{:?} collides with another container on Windows (names are case-insensitive there)", s.name)));
            }
            let dir = user.join(&folder);
            if dir.is_dir() && !blobs_in(&dir).is_empty() {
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
                if b.name.is_empty() || b.name.len() > 256 {
                    return Err(sb(Code::BLOB_NAME_INVALID, format!("blob names are 1 to 256 bytes, not {:?}", b.name)));
                }
                let file = gta6rt_encode(&b.name);
                if let Some(why) = crate::names::windows_name_problem(&file) {
                    return Err(sb(Code::BLOB_NAME_INVALID, format!("blob {:?} in {:?} is stored as {file:?}: {why}; map it to another name", b.name, s.name)));
                }
                if !blob_seen.insert(crate::names::windows_key(&file)) {
                    return Err(sb(Code::NAME_COLLISION, format!("blob {:?} in {:?} collides on Windows", b.name, s.name)));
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
        let user = plan.readback_root.join(USER_DIR);
        for s in &set.slots {
            let dir = user.join(gta6rt_encode(&s.name));
            if dir.is_dir() && !blobs_in(&dir).is_empty() && !opts.overwrite {
                return Err(SbError::code(Code::TARGET_EXISTS).ctx("container", s.name.as_str()).ctx("path", dir.display().to_string()));
            }
            std::fs::create_dir_all(&dir).map_err(|e| SbError::io(e, &dir))?;
            let keep: std::collections::HashSet<String> = s.blobs.iter().map(|b| gta6rt_encode(&b.name)).collect();
            for b in &s.blobs {
                let path = dir.join(gta6rt_encode(&b.name));
                // the shim's own temporary name: "<blob>~", which no encoded name ends with
                let tmp = dir.join(format!("{}~", gta6rt_encode(&b.name)));
                super::copy_blob_to(&tmp, b).map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    e
                })?;
                crate::util::rename_replace(&tmp, &path).map_err(|e| SbError::io(e, &path))?;
                report.written.push(path);
            }
            for (name, p) in blobs_in(&dir) {
                if !keep.contains(&gta6rt_encode(&name)) {
                    std::fs::remove_file(&p).map_err(|e| SbError::io(e, &p))?;
                }
            }
            let display = if s.display_name.is_empty() { &s.name } else { &s.display_name };
            crate::util::write_atomic(&dir.join(DISPLAY), display.as_bytes()).map_err(|e| SbError::io(e, &dir))?;
        }
        Ok(report)
    }

    fn default_locations(&self) -> Vec<PathBuf> {
        save_root().into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_the_shim() {
        let root = crate::util::test_dir("sb-gta6rt");
        let mut set = SaveSet::new("t", Platform::Xbox);
        let mut s = Slot::new("SLOT0");
        s.blobs.push(Blob::from_bytes("SLOT0", b"JSAV".to_vec()));
        s.blobs.push(Blob::from_bytes(".hidden", vec![1]));
        set.slots.push(s);
        GTA6RT.write(&set, &Target::new("gta6rt", &root), &WriteOptions::default()).unwrap();
        let dir = root.join("local-user").join("SLOT0");
        assert!(dir.join("SLOT0").is_file());
        assert!(dir.join("%2Ehidden").is_file());
        assert_eq!(std::fs::read_to_string(dir.join(".display")).unwrap(), "SLOT0");
        // a leftover temporary is not a blob
        std::fs::write(dir.join("SLOT0~"), b"partial").unwrap();
        let back = GTA6RT.read(&root, &ReadOptions::default()).unwrap();
        assert_eq!(back.semantic_hash(), set.semantic_hash());
        assert_eq!(GTA6RT.detect(&root).unwrap().confidence, 93);
        assert!(GTA6RT.detect(&root.join("local-user")).is_some());
        crate::util::remove_test_dir(&root);
    }
}
