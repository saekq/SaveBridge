//! AnyPS5 (`core/libs/prx/libSceSaveData.native/Export.cpp`): a converted
//! PS5 executable keeps its saves beside its working directory:
//!
//! ```text
//! <working dir>\_sd\<dirName>\...            the mounted save, as the game sees /savedataN
//! <working dir>\_sd\<dirName>\sce_sys\icon0.png
//! <working dir>\_sd\<dirName>.param          SaveDataParam, 1,328 bytes
//! <working dir>\_sd\<dirName>.blocks         the save's size in 64 KiB blocks, decimal + "\n"
//! ```
//!
//! SaveDataParam: `char title[128]`, `char sub_title[128]`, `char detail[1024]`,
//! `u32 user_param`, `i32 pad`, `i64 mtime`, `u8 reserved[32]`. Without a
//! `.blocks` file the next mount that names a size sets it (else 16384), so
//! SaveBridge writes one only when the source was AnyPS5 itself. The running
//! title's id is `titleId` in `app0/sce_sys/param.json`. `_sd_mem`,
//! `_sd_backup` and the restore folders sit beside `_sd`, not in it; files
//! with `.tmp.` in the name are the library's temporaries.
//!
//! Sources: AnyPS5 `Export.cpp`, `SaveData.hpp`, `SceTypes.hpp`,
//! `docs/dev/debt/libSceSaveData.native.md`, `docs/user/USAGE.md`.

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions, Target, WriteOptions, WritePlan, WriteReport};
use crate::error::{sb, Code, Note, Result, SbError};
use crate::json::{self, Value};
use crate::model::{Blob, Platform, SaveSet, Slot};
use crate::util::{cstr, now_unix, read_dir_sorted, safe_join, walk_files};

pub struct AnyPs5;
pub static ANYPS5: AnyPs5 = AnyPs5;

pub const SAVE_DIR: &str = "_sd";
pub const PARAM_SIZE: usize = 1328;
pub const BLOCKS_MAX: u64 = 16384;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveDataParam {
    pub title: String,
    pub sub_title: String,
    pub detail: String,
    pub user_param: u32,
    pub mtime: i64,
}

fn put_str(buf: &mut [u8], s: &str) {
    // NUL-terminated within the field, cut on a UTF-8 boundary.
    let max = buf.len() - 1;
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    buf[..end].copy_from_slice(&s.as_bytes()[..end]);
}

impl SaveDataParam {
    pub fn to_bytes(&self) -> [u8; PARAM_SIZE] {
        let mut b = [0u8; PARAM_SIZE];
        put_str(&mut b[0x000..0x080], &self.title);
        put_str(&mut b[0x080..0x100], &self.sub_title);
        put_str(&mut b[0x100..0x500], &self.detail);
        b[0x500..0x504].copy_from_slice(&self.user_param.to_le_bytes());
        b[0x508..0x510].copy_from_slice(&self.mtime.to_le_bytes());
        b
    }

    pub fn parse(b: &[u8]) -> Option<SaveDataParam> {
        if b.len() != PARAM_SIZE {
            return None;
        }
        Some(SaveDataParam {
            title: cstr(&b[0x000..0x080]),
            sub_title: cstr(&b[0x080..0x100]),
            detail: cstr(&b[0x100..0x500]),
            user_param: u32::from_le_bytes(b[0x500..0x504].try_into().unwrap()),
            mtime: i64::from_le_bytes(b[0x508..0x510].try_into().unwrap()),
        })
    }
}

/// AnyPS5's `parse_dir_name` rule (what it refuses), plus the SDK's set of
/// characters (letters, digits, `-`, `.`, `@`; `_` works there too).
pub fn dir_name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':']) {
        return Some("AnyPS5 refuses this directory name");
    }
    if name.len() > 31 {
        return Some("directory names are at most 31 characters (SceSaveDataDirName is 32 bytes)");
    }
    None
}

fn sd_root(path: &Path) -> Option<PathBuf> {
    if path.file_name().map(|n| n == SAVE_DIR).unwrap_or(false) && path.is_dir() {
        return Some(path.to_path_buf());
    }
    let sd = path.join(SAVE_DIR);
    sd.is_dir().then_some(sd)
}

fn save_dirs(sd: &Path) -> Vec<(String, PathBuf)> {
    read_dir_sorted(sd)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.path().is_dir())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        // SaveBridge's own staging folders start with '.', the library's temporaries hold ".tmp."
        .filter(|(n, _)| !n.starts_with('.') && !n.contains(".tmp."))
        .collect()
}

/// `titleId` (and a display name) from the working directory's
/// `app0/sce_sys/param.json`, as AnyPS5 reads it.
pub fn app_title(work_dir: &Path) -> Option<(String, Option<String>)> {
    for p in [work_dir.join("app0").join("sce_sys").join("param.json"), work_dir.join("sce_sys").join("param.json")] {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Ok(v) = json::parse(&text) else { continue };
        let id = v.get("titleId").and_then(Value::as_str)?.to_string();
        let lp = v.get("localizedParameters");
        let lang = lp.and_then(|l| l.get("defaultLanguage")).or_else(|| v.get("defaultLanguage")).and_then(Value::as_str).unwrap_or("en-US");
        let name = lp
            .and_then(|l| l.get(lang).or_else(|| l.get("en-US")).or_else(|| l.as_obj()?.iter().find(|(_, x)| x.as_obj().is_some()).map(|(_, x)| x)))
            .and_then(|x| x.get("titleName"))
            .and_then(Value::as_str)
            .map(str::to_string);
        return Some((id, name));
    }
    None
}

impl Format for AnyPs5 {
    fn id(&self) -> &'static str {
        "anyps5"
    }
    fn name(&self) -> &'static str {
        "AnyPS5"
    }
    fn platform(&self) -> Platform {
        Platform::Pc
    }
    fn about(&self) -> &'static str {
        "AnyPS5 (PS5 executables relinked for Windows/Linux): saves in _sd\\<dirName> beside the game's working folder, with .param and .blocks sidecars."
    }
    fn can_write(&self) -> bool {
        true
    }
    fn target_hint(&self) -> &'static str {
        "the folder the converted game runs in (the one holding _sd and app0), or its _sd folder"
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        let sd = sd_root(path)?;
        let n = save_dirs(&sd).len();
        let has_param = read_dir_sorted(&sd).unwrap_or_default().iter().any(|e| e.file_name().to_string_lossy().ends_with(".param"));
        Some(Detection {
            format: "anyps5",
            confidence: if n > 0 && has_param { 95 } else if n > 0 { 85 } else { 55 },
            root: sd.parent().unwrap_or(&sd).to_path_buf(),
            label: format!("AnyPS5 saves, {n} save folder{}", if n == 1 { "" } else { "s" }),
        })
    }

    fn read(&self, path: &Path, _opts: &ReadOptions) -> Result<SaveSet> {
        let sd = sd_root(path).ok_or_else(|| sb(Code::FORMAT_MISMATCH, format!("no {SAVE_DIR} folder in {}", path.display())))?;
        let work = sd.parent().unwrap_or(&sd).to_path_buf();
        let mut set = SaveSet::new("anyps5", Platform::Ps5);
        set.source_path = Some(path.to_path_buf());
        if let Some((id, name)) = app_title(&work) {
            set.title.ps_title_id = Some(id);
            set.title.name = name;
        }
        for (name, dir) in save_dirs(&sd) {
            let mut slot = Slot::new(name.clone());
            let param_path = sd.join(format!("{name}.param"));
            let mut meta = Value::obj();
            if let Ok(b) = std::fs::read(&param_path) {
                match SaveDataParam::parse(&b) {
                    Some(p) => {
                        slot.display_name = p.title;
                        slot.subtitle = p.sub_title;
                        slot.detail = p.detail;
                        meta.set("user_param", p.user_param);
                        if p.mtime != 0 {
                            slot.modified = Some(p.mtime);
                        }
                    }
                    None => set.notes.push(
                        Note::new(Code::PARAM_SFO_INVALID, format!("{name}.param is {} bytes, expected {PARAM_SIZE}", b.len())).ctx("save", name.as_str()),
                    ),
                }
            }
            if let Ok(t) = std::fs::read_to_string(sd.join(format!("{name}.blocks"))) {
                if let Ok(n) = t.trim().parse::<u64>() {
                    meta.set("anyps5_blocks", n);
                }
            }
            for (rel, p) in walk_files(&dir).map_err(|e| SbError::io(e, &dir))? {
                if rel.contains(".tmp.") {
                    continue;
                }
                let blob = Blob::from_file(rel.clone(), &p)?;
                if rel.to_ascii_lowercase().starts_with("sce_sys/") {
                    slot.system.push(blob);
                } else {
                    slot.blobs.push(blob);
                }
            }
            if slot.modified.is_none() {
                slot.modified = crate::util::file_mtime_unix(&dir);
            }
            slot.meta = meta;
            set.slots.push(slot);
        }
        set.sort();
        Ok(set)
    }

    fn plan(&self, set: &SaveSet, target: &Target) -> Result<WritePlan> {
        let sd = if target.path.file_name().map(|n| n == SAVE_DIR).unwrap_or(false) { target.path.clone() } else { target.path.join(SAVE_DIR) };
        let mut plan = WritePlan { readback_root: sd.clone(), ..Default::default() };
        let mut seen = std::collections::HashSet::new();
        for s in &set.slots {
            if let Some(why) = dir_name_problem(&s.name) {
                return Err(sb(Code::INVALID_ARGUMENT, format!("save directory {:?}: {why}", s.name)));
            }
            if !s.name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'@' | b'_')) {
                plan.notes.push(Note::new(Code::CONTAINER_NAME_INVALID, format!("{:?} has characters outside the SDK's set for save directory names", s.name)).ctx("save", s.name.as_str()));
            }
            if let Some(why) = crate::names::windows_name_problem(&s.name) {
                return Err(sb(Code::INVALID_ARGUMENT, format!("save directory {:?}: {why}; map it to another name", s.name)));
            }
            if !seen.insert(crate::names::windows_key(&s.name)) {
                return Err(sb(Code::NAME_COLLISION, format!("{:?} collides with another save on Windows", s.name)));
            }
            crate::names::check_windows_paths(s.blobs.iter().chain(&s.system).map(|b| b.name.as_str())).map_err(|(code, m)| sb(code, format!("save {:?}: {m}", s.name)))?;
            for b in s.blobs.iter().chain(&s.system) {
                safe_join(&sd, &b.name).ok_or_else(|| sb(Code::BLOB_NAME_INVALID, format!("file name {:?} cannot be written safely", b.name)))?;
            }
            if sd.join(&s.name).exists() {
                plan.existing_slots.push(s.name.clone());
            }
            for p in [sd.join(&s.name), sd.join(format!("{}.param", s.name)), sd.join(format!("{}.blocks", s.name))] {
                if p.exists() {
                    plan.touches.push(p);
                } else {
                    plan.creates.push(p);
                }
            }
            plan.slot_names.push(s.name.clone());
        }
        Ok(plan)
    }

    fn write(&self, set: &SaveSet, target: &Target, opts: &WriteOptions) -> Result<WriteReport> {
        let plan = self.plan(set, target)?;
        let sd = plan.readback_root.clone();
        let mut report = WriteReport { readback_root: sd.clone(), notes: plan.notes.clone(), ..Default::default() };
        if opts.dry_run {
            return Ok(report);
        }
        let _lock = super::TargetLock::take(&plan.readback_root)?;
        std::fs::create_dir_all(&sd).map_err(|e| SbError::io(e, &sd))?;
        for slot in super::recover_swaps(&sd) {
            report.notes.push(Note::new(Code::WRITE_RECOVERED, format!("{slot} was put back from before an interrupted conversion")).ctx("save", slot));
        }
        for s in &set.slots {
            let dir = sd.join(&s.name);
            if dir.exists() && !opts.overwrite {
                return Err(SbError::code(Code::TARGET_EXISTS).ctx("save", s.name.as_str()).ctx("path", dir.display().to_string()));
            }
            // Build the save beside the live one, then swap folders.
            let staged = sd.join(format!(".{}.sbnew", s.name));
            let _ = std::fs::remove_dir_all(&staged);
            let result = (|| -> Result<()> {
                std::fs::create_dir_all(&staged).map_err(|e| SbError::io(e, &staged))?;
                for b in s.blobs.iter().chain(&s.system) {
                    let p = safe_join(&staged, &b.name).ok_or_else(|| sb(Code::BLOB_NAME_INVALID, b.name.clone()))?;
                    super::copy_blob_to(&p, b)?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                let _ = std::fs::remove_dir_all(&staged);
                return Err(e);
            }
            if dir.exists() {
                let old = sd.join(format!(".{}.sbold", s.name));
                let _ = std::fs::remove_dir_all(&old);
                crate::util::rename_replace(&dir, &old).map_err(|e| SbError::io(e, &dir))?;
                if let Err(e) = crate::util::rename_replace(&staged, &dir) {
                    let _ = crate::util::rename_replace(&old, &dir);
                    return Err(SbError::io(e, &dir));
                }
                let _ = std::fs::remove_dir_all(&old);
            } else {
                crate::util::rename_replace(&staged, &dir).map_err(|e| SbError::io(e, &dir))?;
            }
            report.written.push(dir.clone());
            let param = SaveDataParam {
                title: if s.display_name.is_empty() { s.name.clone() } else { s.display_name.clone() },
                sub_title: s.subtitle.clone(),
                detail: s.detail.clone(),
                user_param: s.meta.get("user_param").and_then(Value::as_u64).unwrap_or(0) as u32,
                mtime: s.modified.unwrap_or_else(now_unix),
            };
            let pp = sd.join(format!("{}.param", s.name));
            crate::util::write_atomic(&pp, &param.to_bytes()).map_err(|e| SbError::io(e, &pp))?;
            report.written.push(pp);
            if let Some(n) = s.meta.get("anyps5_blocks").and_then(Value::as_u64) {
                let bp = sd.join(format!("{}.blocks", s.name));
                crate::util::write_atomic(&bp, format!("{}\n", n.min(BLOCKS_MAX)).as_bytes()).map_err(|e| SbError::io(e, &bp))?;
                report.written.push(bp);
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn param_layout() {
        let p = SaveDataParam { title: "Main".into(), sub_title: "Sub".into(), detail: "é".repeat(600), user_param: 7, mtime: 1_700_000_000 };
        let b = p.to_bytes();
        assert_eq!(b.len(), 1328);
        assert_eq!(&b[0..5], b"Main\0");
        assert_eq!(&b[0x80..0x84], b"Sub\0");
        assert_eq!(u32::from_le_bytes(b[0x500..0x504].try_into().unwrap()), 7);
        assert_eq!(i64::from_le_bytes(b[0x508..0x510].try_into().unwrap()), 1_700_000_000);
        let back = SaveDataParam::parse(&b).unwrap();
        assert_eq!(back.title, "Main");
        assert!(back.detail.len() <= 1023 && back.detail.chars().all(|c| c == 'é'));
        assert!(SaveDataParam::parse(&b[..100]).is_none());
    }

    #[test]
    fn write_read_round_trip() {
        let work = crate::util::test_dir("sb-anyps5");
        std::fs::create_dir_all(work.join("app0/sce_sys")).unwrap();
        std::fs::write(
            work.join("app0/sce_sys/param.json"),
            r#"{"titleId":"PPSA01234","localizedParameters":{"defaultLanguage":"en-US","en-US":{"titleName":"Test Game"}}}"#,
        )
        .unwrap();
        let mut set = SaveSet::new("t", Platform::Ps5);
        let mut s = Slot::new("SAVEDATA00");
        s.display_name = "Chapter 3".into();
        s.subtitle = "Harbor".into();
        s.modified = Some(1_700_000_000);
        s.blobs.push(Blob::from_bytes("data/save.bin", vec![5; 300]));
        s.system.push(Blob::from_bytes("sce_sys/icon0.png", b"\x89PNG".to_vec()));
        set.slots.push(s);
        ANYPS5.write(&set, &Target::new("anyps5", &work), &WriteOptions::default()).unwrap();
        assert!(work.join("_sd/SAVEDATA00/data/save.bin").is_file());
        assert!(work.join("_sd/SAVEDATA00/sce_sys/icon0.png").is_file());
        assert_eq!(std::fs::metadata(work.join("_sd/SAVEDATA00.param")).unwrap().len(), 1328);
        assert!(!work.join("_sd/SAVEDATA00.blocks").exists());
        let back = ANYPS5.read(&work, &ReadOptions::default()).unwrap();
        assert_eq!(back.semantic_hash(), set.semantic_hash());
        assert_eq!(back.title.ps_title_id.as_deref(), Some("PPSA01234"));
        assert_eq!(back.title.name.as_deref(), Some("Test Game"));
        let slot = &back.slots[0];
        assert_eq!((slot.display_name.as_str(), slot.subtitle.as_str(), slot.modified), ("Chapter 3", "Harbor", Some(1_700_000_000)));
        assert_eq!(ANYPS5.detect(&work).unwrap().confidence, 95);
        // overwrite swaps the folder
        let mut set2 = set.clone();
        set2.slots[0].blobs[0] = Blob::from_bytes("data/save.bin", vec![6; 10]);
        ANYPS5.write(&set2, &Target::new("anyps5", &work), &WriteOptions { overwrite: true, ..Default::default() }).unwrap();
        assert_eq!(std::fs::read(work.join("_sd/SAVEDATA00/data/save.bin")).unwrap(), vec![6; 10]);
        crate::util::remove_test_dir(&work);
    }
}
