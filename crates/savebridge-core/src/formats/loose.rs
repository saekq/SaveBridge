//! Loose files: save files copied off a console or out of any tool, with no
//! container structure around them (for GTA VI, the `JSAV`/`ASAV` files and
//! `chives.dat` that Leonida's `tools/saves.py import` takes).
//!
//! Reading: a folder whose files are one container (named after the folder),
//! or a folder of such folders. A `savebridge-loose.json` index, which
//! SaveBridge writes, restores exact names. Writing:
//! `<out>\<container>\<blob>` with names made safe for Windows reversibly
//! (`%XX`), plus that index.

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions, Target, WriteOptions, WritePlan, WriteReport};
use crate::error::{sb, Code, Note, Result, SbError};
use crate::json::{self, Value};
use crate::model::{Blob, Platform, SaveSet, Slot};
use crate::names::{portable_decode, portable_file_name};
use crate::util::{read_dir_sorted, walk_files};

pub struct Loose;
pub static LOOSE: Loose = Loose;

pub const INDEX: &str = "savebridge-loose.json";

/// Files that are never part of a save.
fn junk(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(n.as_str(), "thumbs.db" | "desktop.ini" | ".ds_store" | INDEX) || n.starts_with("._") || n.ends_with(".sbtmp") || n.contains(".sbtmp-")
}

/// Leonida's `chives.json` metadata names the save directory.
fn chives_dir(folder: &Path) -> Option<String> {
    let v = json::parse(&std::fs::read_to_string(folder.join("chives.json")).ok()?).ok()?;
    v.get("save_directory").and_then(Value::as_str).map(str::to_string)
}

fn read_container_folder(name: &str, dir: &Path, set: &mut SaveSet) -> Result<Slot> {
    let mut slot = Slot::new(name);
    for (rel, p) in walk_files(dir).map_err(|e| SbError::io(e, dir))? {
        let file = rel.rsplit('/').next().unwrap_or(&rel);
        if junk(file) {
            continue;
        }
        let b = Blob::from_file(rel.clone(), &p)?;
        // Read only the header of a candidate payload.
        if let Ok(head) = read_head(&p, 0x200) {
            if let Some(payload) = crate::rage::recognize(&head) {
                if slot.display_name.is_empty() {
                    if let Some(t) = payload.title() {
                        slot.display_name = t.to_string();
                    }
                }
                if let Some(s) = payload.slot_name() {
                    slot.meta.set("payload_slot_name", s);
                }
                if let Some(t) = payload.time() {
                    slot.modified = Some(t);
                }
                let mut payloads = slot.meta.get("payloads").cloned().unwrap_or_else(Value::arr);
                payloads.push(payload.to_json().with("file", rel.as_str()));
                slot.meta.set("payloads", payloads);
            }
        }
        slot.blobs.push(b);
    }
    if slot.modified.is_none() {
        slot.modified = slot.blobs.iter().filter_map(|b| b.modified).max();
    }
    if slot.blobs.is_empty() {
        set.notes.push(Note::new(Code::BLOB_MISSING, format!("{} holds no files", dir.display())));
    }
    Ok(slot)
}

fn read_head(p: &Path, n: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        let k = f.read(&mut buf[got..])?;
        if k == 0 {
            break;
        }
        got += k;
    }
    buf.truncate(got);
    Ok(buf)
}

impl Format for Loose {
    fn id(&self) -> &'static str {
        "loose"
    }
    fn name(&self) -> &'static str {
        "Loose files"
    }
    fn platform(&self) -> Platform {
        Platform::Neutral
    }
    fn about(&self) -> &'static str {
        "Plain save files in a folder (one container per folder), as copied off a console; also an inspectable export."
    }
    fn can_write(&self) -> bool {
        true
    }
    fn target_hint(&self) -> &'static str {
        "an output folder: <out>\\<container>\\<blob>"
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        if !path.is_dir() {
            return None;
        }
        if path.join(INDEX).is_file() {
            return Some(Detection { format: "loose", confidence: 96, root: path.to_path_buf(), label: "SaveBridge loose export".into() });
        }
        let entries = read_dir_sorted(path).ok()?;
        let files = entries.iter().filter(|e| e.path().is_file() && !junk(&e.file_name().to_string_lossy())).count();
        let dirs = entries.iter().filter(|e| e.path().is_dir()).count();
        if files == 0 && dirs == 0 {
            return None;
        }
        // Recognized payloads make it likelier this is a save folder.
        let recognized = entries.iter().filter(|e| e.path().is_file()).any(|e| read_head(&e.path(), 0x200).ok().and_then(|h| crate::rage::recognize(&h)).is_some());
        Some(Detection {
            format: "loose",
            confidence: if recognized { 70 } else { 25 },
            root: path.to_path_buf(),
            label: if recognized { "Loose GTA VI save files".into() } else { format!("Loose files ({files} files, {dirs} folders)") },
        })
    }

    fn read(&self, path: &Path, _opts: &ReadOptions) -> Result<SaveSet> {
        if !path.is_dir() {
            return Err(sb(Code::NOT_FOUND, format!("{} is not a folder", path.display())));
        }
        let mut set = SaveSet::new("loose", Platform::Neutral);
        set.source_path = Some(path.to_path_buf());
        if let Ok(text) = std::fs::read_to_string(path.join(INDEX)) {
            let idx = json::parse(&text).map_err(|e| sb(Code::MANIFEST_INVALID, format!("{INDEX}: {e}")))?;
            set.title = crate::model::TitleIds::from_json(idx.get("title").unwrap_or(&Value::Null));
            if let Some(p) = idx.get("platform").and_then(Value::as_str).and_then(Platform::parse) {
                set.platform = p;
            }
            for c in idx.get("containers").and_then(Value::as_arr).into_iter().flatten() {
                let mut slot = Slot::new(c.str_or("name", ""));
                slot.display_name = c.str_or("display_name", "").to_string();
                slot.subtitle = c.str_or("subtitle", "").to_string();
                slot.detail = c.str_or("detail", "").to_string();
                slot.modified = c.get("modified").and_then(Value::as_i64);
                slot.meta = c.get("meta").cloned().unwrap_or_else(Value::obj);
                // The index is data from the save: its folders must stay inside it.
                let folder = match c.str_or("folder", "") {
                    "" => path.to_path_buf(),
                    f => crate::util::safe_join(path, f).ok_or_else(|| sb(Code::MANIFEST_INVALID, format!("{INDEX}: folder {f:?} lies outside the save")))?,
                };
                for (list, is_system) in [("blobs", false), ("system", true)] {
                    for b in c.get(list).and_then(Value::as_arr).into_iter().flatten() {
                        let file = crate::util::safe_join(&folder, b.str_or("file", "")).ok_or_else(|| sb(Code::MANIFEST_INVALID, "bad file in index"))?;
                        match Blob::from_file(b.str_or("name", ""), &file) {
                            Ok(blob) if is_system => slot.system.push(blob),
                            Ok(blob) => slot.blobs.push(blob),
                            Err(e) => set.notes.push(Note::from(e).ctx("container", slot.name.as_str())),
                        }
                    }
                }
                set.slots.push(slot);
            }
            set.sort();
            return Ok(set);
        }
        let entries = read_dir_sorted(path).map_err(|e| SbError::io(e, path))?;
        let has_files = entries.iter().any(|e| e.path().is_file() && !junk(&e.file_name().to_string_lossy()));
        if has_files {
            let name = chives_dir(path).unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "save".into()));
            let slot = read_container_folder(&name, path, &mut set)?;
            set.slots.push(slot);
        } else {
            for e in entries.iter().filter(|e| e.path().is_dir()) {
                let name = chives_dir(&e.path()).unwrap_or_else(|| e.file_name().to_string_lossy().into_owned());
                let slot = read_container_folder(&name, &e.path(), &mut set)?;
                if !slot.blobs.is_empty() {
                    set.slots.push(slot);
                }
            }
        }
        if set.slots.is_empty() {
            return Err(sb(Code::FORMAT_UNKNOWN, format!("no files under {}", path.display())));
        }
        set.sort();
        Ok(set)
    }

    fn plan(&self, set: &SaveSet, target: &Target) -> Result<WritePlan> {
        let mut plan = WritePlan { readback_root: target.path.clone(), ..Default::default() };
        let mut seen = std::collections::HashSet::new();
        for s in &set.slots {
            if s.name.is_empty() {
                return Err(sb(Code::CONTAINER_NAME_INVALID, "a container has no name"));
            }
            let folder = portable_file_name(&s.name);
            if !seen.insert(folder.to_lowercase()) {
                return Err(sb(Code::NAME_COLLISION, format!("{:?} collides with another container on Windows", s.name)));
            }
            let dir = target.path.join(&folder);
            if dir.exists() {
                plan.existing_slots.push(s.name.clone());
                plan.touches.push(dir);
            } else {
                plan.creates.push(dir);
            }
            plan.slot_names.push(s.name.clone());
        }
        let idx = target.path.join(INDEX);
        if idx.exists() {
            plan.touches.push(idx);
        }
        Ok(plan)
    }

    fn write(&self, set: &SaveSet, target: &Target, opts: &WriteOptions) -> Result<WriteReport> {
        let plan = self.plan(set, target)?;
        let mut report = WriteReport { readback_root: target.path.clone(), notes: plan.notes.clone(), ..Default::default() };
        if opts.dry_run {
            return Ok(report);
        }
        let _lock = super::TargetLock::take(&target.path)?;
        // Every file is written under a temporary name first and renamed
        // into place, index last, only when all are on the drive.
        let mut staging = super::Staging::new();
        let mut containers = Vec::new();
        for s in &set.slots {
            let folder = portable_file_name(&s.name);
            let dir = target.path.join(&folder);
            if dir.exists() && !opts.overwrite {
                return Err(SbError::code(Code::TARGET_EXISTS).ctx("container", s.name.as_str()).ctx("path", dir.display().to_string()));
            }
            let mut lists = [Vec::new(), Vec::new()];
            for (i, group) in [&s.blobs, &s.system].into_iter().enumerate() {
                let mut seen = std::collections::HashSet::new();
                for b in group {
                    let parts: Vec<String> = b.name.split('/').filter(|p| !p.is_empty()).map(portable_file_name).collect();
                    if parts.is_empty() {
                        return Err(sb(Code::BLOB_NAME_INVALID, format!("empty blob name in {:?}", s.name)));
                    }
                    let mut rel = parts.join("/");
                    if i == 1 {
                        rel = format!("_system/{rel}");
                    }
                    if !seen.insert(rel.to_lowercase()) {
                        return Err(sb(Code::NAME_COLLISION, format!("blob {:?} collides on Windows", b.name)));
                    }
                    let p = crate::util::safe_join(&dir, &rel).ok_or_else(|| sb(Code::BLOB_NAME_INVALID, b.name.clone()))?;
                    staging.blob(super::Staging::tmp_beside(&p), p, b)?;
                    lists[i].push(Value::obj().with("name", b.name.as_str()).with("file", rel).with("sha256", b.sha_hex()).with("size", b.size));
                }
            }
            let [blobs, system] = lists;
            containers.push(
                Value::obj()
                    .with("name", s.name.as_str())
                    .with("folder", folder)
                    .with("display_name", s.display_name.as_str())
                    .with("subtitle", s.subtitle.as_str())
                    .with("detail", s.detail.as_str())
                    .with("modified", s.modified)
                    .with("meta", s.meta.clone())
                    .with("blobs", Value::Arr(blobs))
                    .with("system", Value::Arr(system)),
            );
        }
        let index = Value::obj()
            .with("savebridge_loose", 1)
            .with("note", "Written by SaveBridge. Names in this index are exact; folder and file names are %-encoded where Windows needs it.")
            .with("platform", set.platform.as_str())
            .with("title", set.title.to_json())
            .with("containers", Value::Arr(containers));
        let ip = target.path.join(INDEX);
        staging.bytes(super::Staging::tmp_beside(&ip), ip, index.to_string_pretty().as_bytes())?;
        report.written.extend(staging.commit()?);
        let _ = portable_decode; // the index carries exact names; decoding is for folders without one
        Ok(report)
    }
}

/// Paths of loose save folders under `root` (one level), for scanning.
pub fn candidate_folders(root: &Path) -> Vec<PathBuf> {
    read_dir_sorted(root).unwrap_or_default().into_iter().filter(|e| e.path().is_dir()).map(|e| e.path()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_as_container_and_exact_round_trip() {
        let d = crate::util::test_dir("sb-loose");
        let src = d.join("story");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("SLOT0"), crate::rage::tests::make_asav(1, "Chapter Two", "SLOT3")).unwrap();
        std::fs::write(src.join("Thumbs.db"), b"junk").unwrap();
        let set = LOOSE.read(&src, &ReadOptions::default()).unwrap();
        assert_eq!(set.slots.len(), 1);
        assert_eq!(set.slots[0].name, "story");
        assert_eq!(set.slots[0].display_name, "Chapter Two");
        assert_eq!(set.slots[0].meta.get("payload_slot_name").and_then(Value::as_str), Some("SLOT3"));
        assert_eq!(set.slots[0].blobs.len(), 1);
        // write with awkward names and read back exactly
        let mut odd = set.clone();
        odd.slots[0].name = "CON/a:b".into();
        odd.slots[0].blobs[0].name = "dir/aux.txt".into();
        let out = d.join("out");
        LOOSE.write(&odd, &Target::new("loose", &out), &WriteOptions::default()).unwrap();
        let back = LOOSE.read(&out, &ReadOptions::default()).unwrap();
        assert_eq!(back.semantic_hash(), odd.semantic_hash());
        assert_eq!(LOOSE.detect(&out).unwrap().confidence, 96);
        crate::util::remove_test_dir(&d);
    }
}
