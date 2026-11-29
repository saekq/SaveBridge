//! A decrypted PlayStation save folder, as save managers export it once the
//! console has mounted the save (Apollo, garlic, MacheteSVG, PS5Save):
//!
//! ```text
//! <DIR>\sce_sys\param.sfo     descriptor (CATEGORY "sd", TITLE_ID, SAVEDATA_DIRECTORY, MAINTITLE, ...)
//! <DIR>\sce_sys\keystone      96 bytes, binds the save to the app passcode
//! <DIR>\sce_sys\icon0.png
//! <DIR>\...                   the game's own files
//! ```
//!
//! Also read: a title folder holding such folders (`<TITLEID>\<DIR>`), and a
//! folder of title folders (`savedata\<TITLEID>\<DIR>`). PS4 saves (`CUSA`)
//! have the same shape. Written as `<out>\<TITLEID>\<DIR>`: the files a save
//! manager injects into a save it mounted on the target console (its "dummy
//! injection" keeps that console's own keystone and param.sfo, so a missing
//! or synthesized descriptor here is fine for that route).

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions, Target, WriteOptions, WritePlan, WriteReport};
use crate::error::{sb, Code, Note, Result, SbError, Severity};
use crate::json::Value;
use crate::model::{Blob, Platform, SaveSet, Slot};
use crate::ps::keystone::{Check, Keystone};
use crate::ps::sfo::{platform_of_title_id, valid_title_id, Sfo, SfoValue};
use crate::ps::valid_dir_name;
use crate::util::{hex, read_dir_sorted, safe_join, unhex, walk_files};

pub struct Ps5Folder;
pub static PS5_FOLDER: Ps5Folder = Ps5Folder;

pub fn is_save_folder(p: &Path) -> bool {
    let s = p.join("sce_sys");
    s.is_dir() && (s.join("param.sfo").is_file() || s.join("param.json").is_file() || s.join("keystone").is_file())
}

/// Save folders at `path`, one or two levels down.
pub fn save_folders(path: &Path) -> Vec<PathBuf> {
    if is_save_folder(path) {
        return vec![path.to_path_buf()];
    }
    let mut out = Vec::new();
    for e in read_dir_sorted(path).unwrap_or_default() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        if is_save_folder(&p) {
            out.push(p);
        } else {
            for e2 in read_dir_sorted(&p).unwrap_or_default() {
                if is_save_folder(&e2.path()) {
                    out.push(e2.path());
                }
            }
        }
    }
    out
}

/// Reads one decrypted save folder into a slot (shared with the image reader).
pub fn slot_from_files(dir_name: &str, files: Vec<Blob>, keys: &crate::keys::KeyBundle, notes: &mut Vec<Note>) -> (Slot, Option<String>) {
    let mut slot = Slot::new(dir_name);
    for b in files {
        if b.name.to_ascii_lowercase().starts_with("sce_sys/") {
            slot.system.push(b);
        } else {
            slot.blobs.push(b);
        }
    }
    let mut title_id = None;
    let mut meta = Value::obj();
    match slot.system.iter().find(|b| b.name.eq_ignore_ascii_case("sce_sys/param.sfo")) {
        None => notes.push(Note::code_note(Code::PARAM_SFO_MISSING).ctx("save", dir_name).severity(Severity::Warning)),
        Some(b) => match b.read().ok().and_then(|d| Sfo::parse(&d)) {
            None => notes.push(Note::code_note(Code::PARAM_SFO_INVALID).ctx("save", dir_name)),
            Some(sfo) => {
                if let Some(dir) = sfo.str("SAVEDATA_DIRECTORY").filter(|d| !d.is_empty()) {
                    if dir != dir_name {
                        notes.push(Note::new(Code::PARAM_SFO_INVALID, format!("SAVEDATA_DIRECTORY is {dir:?}, the folder is {dir_name:?}")).severity(Severity::Warning).ctx("save", dir_name));
                    }
                    slot.name = dir.to_string();
                }
                if sfo.str("CATEGORY") != Some("sd") {
                    notes.push(Note::new(Code::PARAM_SFO_INVALID, format!("CATEGORY is {:?}, a save's is \"sd\"", sfo.str("CATEGORY"))).ctx("save", dir_name));
                }
                slot.display_name = sfo.str("MAINTITLE").unwrap_or("").to_string();
                slot.subtitle = sfo.str("SUBTITLE").unwrap_or("").to_string();
                slot.detail = sfo.str("DETAIL").unwrap_or("").to_string();
                title_id = sfo.str("TITLE_ID").map(str::to_string);
                if let Some(v) = sfo.int("SAVEDATA_LIST_PARAM") {
                    meta.set("user_param", v);
                }
                if let Some(v) = sfo.savedata_blocks() {
                    meta.set("blocks", v);
                }
                if let Some(v) = sfo.account_id() {
                    meta.set("account_id", format!("{v:016x}"));
                }
                meta.set("sfo", sfo.to_json());
            }
        },
    }
    match slot.system.iter().find(|b| b.name.eq_ignore_ascii_case("sce_sys/keystone")) {
        None => notes.push(Note::code_note(Code::KEYSTONE_MISSING).ctx("save", dir_name).severity(Severity::Info)),
        Some(b) => match b.read().map_err(|e| e).and_then(|d| Keystone::parse(&d)) {
            Err(e) => notes.push(Note::from(e).ctx("save", dir_name)),
            Ok(ks) => {
                if !matches!(ks.kind, 2 | 3) {
                    notes.push(Note::code_note(Code::KEYSTONE_TYPE_MISMATCH).ctx("save", dir_name).ctx("type", ks.kind));
                }
                if ks.check_digest(keys) == Check::Invalid {
                    notes.push(Note::code_note(Code::KEYSTONE_DIGEST_MISMATCH).ctx("save", dir_name).ctx("offset", "0x40"));
                }
                if ks.check_passcode(keys) == Check::Invalid {
                    notes.push(Note::code_note(Code::PASSCODE_DIGEST_MISMATCH).ctx("save", dir_name).ctx("offset", "0x20"));
                }
                meta.set("keystone", ks.to_json(keys));
            }
        },
    }
    slot.meta = meta;
    slot.modified = slot.blobs.iter().filter_map(|b| b.modified).max();
    (slot, title_id)
}

fn platform_for(ids: &[String]) -> Platform {
    if ids.iter().any(|i| platform_of_title_id(i) == Some(Platform::Ps5)) {
        Platform::Ps5
    } else if ids.iter().any(|i| platform_of_title_id(i) == Some(Platform::Ps4)) {
        Platform::Ps4
    } else {
        Platform::Ps5
    }
}

impl Format for Ps5Folder {
    fn id(&self) -> &'static str {
        "ps5-folder"
    }
    fn name(&self) -> &'static str {
        "PS5 save (decrypted folder)"
    }
    fn platform(&self) -> Platform {
        Platform::Ps5
    }
    fn about(&self) -> &'static str {
        "A decrypted PS5 (or PS4) save as save managers export it: the game's files plus sce_sys\\param.sfo, keystone and icon0.png."
    }
    fn can_write(&self) -> bool {
        true
    }
    fn target_hint(&self) -> &'static str {
        "an output folder; saves go to <out>\\<TITLEID>\\<DIR>, ready for a save manager on the console to inject"
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        if !path.is_dir() {
            return None;
        }
        let folders = save_folders(path);
        if folders.is_empty() {
            return None;
        }
        let good = folders.iter().any(|f| std::fs::read(f.join("sce_sys/param.sfo")).ok().and_then(|b| Sfo::parse(&b)).map(|s| s.str("CATEGORY") == Some("sd")).unwrap_or(false));
        let n = folders.len();
        Some(Detection {
            format: "ps5-folder",
            confidence: if good { 96 } else { 78 },
            root: path.to_path_buf(),
            label: format!("PlayStation save folder{}, {n} save{}", if n == 1 { "" } else { "s" }, if n == 1 { "" } else { "s" }),
        })
    }

    fn read(&self, path: &Path, opts: &ReadOptions) -> Result<SaveSet> {
        let folders = save_folders(path);
        if folders.is_empty() {
            return Err(sb(Code::FORMAT_MISMATCH, format!("no sce_sys folder under {}", path.display())));
        }
        let mut set = SaveSet::new("ps5-folder", Platform::Ps5);
        set.source_path = Some(path.to_path_buf());
        let mut ids = Vec::new();
        for f in folders {
            let dir_name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut files = Vec::new();
            for (rel, p) in walk_files(&f).map_err(|e| SbError::io(e, &f))? {
                files.push(Blob::from_file(rel, &p)?);
            }
            let (mut slot, tid) = slot_from_files(&dir_name, files, &opts.keys, &mut set.notes);
            // a title folder above the save names the title too
            let parent_id = f.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_ascii_uppercase()).filter(|n| valid_title_id(n));
            if let Some(t) = tid.clone().or(parent_id) {
                slot.meta.set("title_id", t.as_str());
                ids.push(t);
            }
            slot.meta.set("folder", f.display().to_string());
            set.slots.push(slot);
        }
        ids.dedup();
        set.platform = platform_for(&ids);
        set.title.ps_title_id = ids.first().cloned();
        if ids.len() > 1 {
            set.notes.push(Note::new(Code::TITLE_ID_MISMATCH, format!("saves of several titles here: {}", ids.join(", "))).severity(Severity::Warning));
        }
        set.sort();
        Ok(set)
    }

    fn plan(&self, set: &SaveSet, target: &Target) -> Result<WritePlan> {
        let title_id = target_title_id(set, target)?;
        let flat = target.opt("layout") == Some("flat");
        let base = if flat { target.path.clone() } else { target.path.join(&title_id) };
        let mut plan = WritePlan { readback_root: base.clone(), ..Default::default() };
        let mut seen = std::collections::HashSet::new();
        for s in &set.slots {
            if !valid_dir_name(&s.name) {
                return Err(sb(Code::INVALID_ARGUMENT, format!("{:?} is not a PlayStation save directory name (letters, digits, '-', '.', '@'; at most 31); map it to one", s.name)));
            }
            if let Some(why) = crate::names::windows_name_problem(&s.name) {
                return Err(sb(Code::INVALID_ARGUMENT, format!("save directory {:?}: {why}; map it to another name", s.name)));
            }
            if !seen.insert(crate::names::windows_key(&s.name)) {
                return Err(sb(Code::NAME_COLLISION, format!("{:?} collides with another save on Windows", s.name)));
            }
            crate::names::check_windows_paths(s.blobs.iter().chain(&s.system).map(|b| b.name.as_str())).map_err(|(code, m)| sb(code, format!("save {:?}: {m}", s.name)))?;
            for b in s.blobs.iter().chain(&s.system) {
                if safe_join(&base, &b.name).is_none() {
                    return Err(sb(Code::BLOB_NAME_INVALID, format!("file name {:?} cannot be written safely", b.name)));
                }
                if b.name.to_ascii_lowercase().starts_with("sce_sys/") && !set.platform.is_playstation() && !s.system.iter().any(|x| x.name == b.name) {
                    return Err(sb(Code::BLOB_NAME_INVALID, format!("{:?}: sce_sys is reserved for the system", b.name)));
                }
            }
            if s.blobs.iter().any(|b| b.name.to_ascii_lowercase().starts_with("sce_sys/")) {
                return Err(sb(Code::BLOB_NAME_INVALID, format!("save {:?}: game files cannot live in sce_sys", s.name)));
            }
            let dir = base.join(&s.name);
            if dir.exists() {
                plan.existing_slots.push(s.name.clone());
                plan.touches.push(dir);
            } else {
                plan.creates.push(dir);
            }
            if s.system_file("sce_sys/keystone").is_none() {
                plan.notes.push(Note::new(Code::KEYSTONE_MISSING, format!("{:?} has no keystone; inject it into a save the game made on the console (dummy injection keeps that save's keystone)", s.name)).severity(Severity::Info));
            }
            if s.total_size() > 1 << 30 {
                plan.notes.push(Note::new(Code::BLOB_SIZE_EXCEEDED, format!("{:?} is larger than the 1 GiB a save can hold", s.name)));
            }
            plan.slot_names.push(s.name.clone());
        }
        if !set.platform.is_playstation() {
            plan.notes.push(Note::new(Code::CROSS_PLATFORM_UNVERIFIED, "these files come from another platform's build; whether this game's PlayStation build reads them is not known"));
        }
        Ok(plan)
    }

    fn write(&self, set: &SaveSet, target: &Target, opts: &WriteOptions) -> Result<WriteReport> {
        let plan = self.plan(set, target)?;
        let title_id = target_title_id(set, target)?;
        let base = plan.readback_root.clone();
        let mut report = WriteReport { readback_root: base.clone(), notes: plan.notes.clone(), ..Default::default() };
        if opts.dry_run {
            return Ok(report);
        }
        let _lock = super::TargetLock::take(&plan.readback_root)?;
        let account = match target.opt("account_id") {
            Some(a) => Some(u64::from_str_radix(a.trim_start_matches("0x"), 16).map_err(|_| sb(Code::INVALID_ARGUMENT, "account_id must be 16 hex digits"))?),
            None => None,
        };
        std::fs::create_dir_all(&base).map_err(|e| SbError::io(e, &base))?;
        for slot in super::recover_swaps(&base) {
            report.notes.push(Note::new(Code::WRITE_RECOVERED, format!("{slot} was put back from before an interrupted conversion")).ctx("save", slot));
        }
        for s in &set.slots {
            let dir = base.join(&s.name);
            if dir.exists() && !opts.overwrite {
                return Err(SbError::code(Code::TARGET_EXISTS).ctx("save", s.name.as_str()).ctx("path", dir.display().to_string()));
            }
            let staged = base.join(format!(".{}.sbnew", s.name));
            let _ = std::fs::remove_dir_all(&staged);
            let result = (|| -> Result<()> {
                for b in &s.blobs {
                    super::copy_blob_to(&safe_join(&staged, &b.name).unwrap(), b)?;
                }
                // system files: PlayStation sources keep theirs, the descriptor
                // is rebuilt only when something in it has to change
                let mut wrote_sfo = false;
                for b in &s.system {
                    let p = safe_join(&staged, &b.name).unwrap();
                    if b.name.eq_ignore_ascii_case("sce_sys/param.sfo") {
                        let data = b.read()?;
                        if let Some(mut sfo) = Sfo::parse(&data) {
                            let mut changed = false;
                            if sfo.str("SAVEDATA_DIRECTORY") != Some(s.name.as_str()) {
                                sfo.set("SAVEDATA_DIRECTORY", SfoValue::Str(s.name.clone()), 32);
                                changed = true;
                            }
                            if sfo.str("TITLE_ID") != Some(title_id.as_str()) {
                                sfo.set("TITLE_ID", SfoValue::Str(title_id.clone()), 16);
                                changed = true;
                            }
                            if let Some(a) = account {
                                if sfo.account_id() != Some(a) {
                                    sfo.set("ACCOUNT_ID", SfoValue::Bytes(a.to_le_bytes().to_vec()), 8);
                                    changed = true;
                                }
                            }
                            if changed {
                                if let Some(parent) = p.parent() {
                                    std::fs::create_dir_all(parent)?;
                                }
                                crate::util::write_synced(&p, &sfo.build()).map_err(|e| SbError::io(e, &p))?;
                                wrote_sfo = true;
                                continue;
                            }
                        }
                        wrote_sfo = true;
                    }
                    super::copy_blob_to(&p, b)?;
                }
                if !wrote_sfo {
                    let blocks = s.meta.get("blocks").and_then(Value::as_u64).unwrap_or_else(|| (s.total_size().div_ceil(32768) + 16).max(96));
                    let main = if s.display_name.is_empty() { s.name.as_str() } else { s.display_name.as_str() };
                    let sfo = Sfo::synthesize_save(&title_id, &s.name, main, &s.subtitle, &s.detail, blocks, account.unwrap_or(0));
                    let p = staged.join("sce_sys").join("param.sfo");
                    std::fs::create_dir_all(p.parent().unwrap())?;
                    crate::util::write_synced(&p, &sfo.build()).map_err(|e| SbError::io(e, &p))?;
                }
                if s.system_file("sce_sys/keystone").is_none() && target.opt("keystone") == Some("generate") {
                    let kind = if platform_of_title_id(&title_id) == Some(Platform::Ps4) { 2 } else { 3 };
                    let passcode = opts.keys.passcode.clone().ok_or_else(|| sb(Code::KEYS_MISSING, "generating a keystone needs the application passcode"))?;
                    let ks = Keystone::generate(kind, &passcode, &opts.keys)?;
                    crate::util::write_synced(&staged.join("sce_sys").join("keystone"), &ks.raw)?;
                }
                std::fs::create_dir_all(&staged)?;
                Ok(())
            })();
            if let Err(e) = result {
                let _ = std::fs::remove_dir_all(&staged);
                return Err(e);
            }
            if dir.exists() {
                let old = base.join(format!(".{}.sbold", s.name));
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
            report.written.push(dir);
        }
        let _ = (hex, unhex); // keep helpers in scope for future descriptor fields
        Ok(report)
    }
}

fn target_title_id(set: &SaveSet, target: &Target) -> Result<String> {
    let from_slots = set.slots.iter().find_map(|s| s.meta.get("title_id").and_then(Value::as_str).map(str::to_string));
    let id = target
        .opt("title_id")
        .map(str::to_string)
        .or_else(|| set.title.ps_title_id.clone())
        .or(from_slots)
        .ok_or_else(|| sb(Code::INVALID_ARGUMENT, "the PlayStation title id is needed (for example PPSA01234): pass title_id"))?
        .to_ascii_uppercase();
    if !valid_title_id(&id) {
        return Err(sb(Code::INVALID_ARGUMENT, format!("{id:?} is not a title id like PPSA01234")));
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn make_save(root: &Path, title: &str, dir: &str) -> PathBuf {
        let d = root.join(title).join(dir);
        std::fs::create_dir_all(d.join("sce_sys")).unwrap();
        std::fs::create_dir_all(d.join("data")).unwrap();
        std::fs::write(d.join("sce_sys/param.sfo"), Sfo::synthesize_save(title, dir, "Main title", "Sub", "Detail", 1024, 0x1234).build()).unwrap();
        let keys = crate::keys::KeyBundle { keystone_passcode_secret: Some([1; 32]), keystone_ks_secret: Some([2; 32]), ..Default::default() };
        std::fs::write(d.join("sce_sys/keystone"), Keystone::generate(3, "p", &keys).unwrap().raw).unwrap();
        std::fs::write(d.join("sce_sys/icon0.png"), b"\x89PNG").unwrap();
        std::fs::write(d.join("data/save.bin"), vec![7u8; 4000]).unwrap();
        std::fs::write(d.join("slot.dat"), b"slot").unwrap();
        d
    }

    #[test]
    fn reads_folders_at_three_levels() {
        let root = crate::util::test_dir("ps5-folder-read");
        let d = make_save(&root, "PPSA01234", "SAVEDATA00");
        make_save(&root, "PPSA01234", "AUTOSAVE");
        for (p, n) in [(d.clone(), 1), (root.join("PPSA01234"), 2), (root.clone(), 2)] {
            let set = PS5_FOLDER.read(&p, &ReadOptions::default()).unwrap();
            assert_eq!(set.slots.len(), n, "{}", p.display());
            assert_eq!(set.platform, Platform::Ps5);
            assert_eq!(set.title.ps_title_id.as_deref(), Some("PPSA01234"));
        }
        let set = PS5_FOLDER.read(&d, &ReadOptions::default()).unwrap();
        let s = &set.slots[0];
        assert_eq!((s.name.as_str(), s.display_name.as_str(), s.subtitle.as_str()), ("SAVEDATA00", "Main title", "Sub"));
        assert_eq!(s.blobs.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), vec!["data/save.bin", "slot.dat"]);
        assert_eq!(s.system.len(), 3);
        assert_eq!(s.meta.get("blocks").and_then(Value::as_u64), Some(1024));
        assert!(set.notes.is_empty(), "{:?}", set.notes);
        assert_eq!(PS5_FOLDER.detect(&root).unwrap().confidence, 96);
        crate::util::remove_test_dir(&root);
    }

    #[test]
    fn write_preserves_or_synthesizes_the_descriptor() {
        let root = crate::util::test_dir("ps5-folder-write");
        let src = make_save(&root.join("in"), "PPSA01234", "SAVEDATA00");
        let set = PS5_FOLDER.read(&src, &ReadOptions::default()).unwrap();
        let out = root.join("out");
        PS5_FOLDER.write(&set, &Target::new("ps5-folder", &out), &WriteOptions::default()).unwrap();
        let w = out.join("PPSA01234/SAVEDATA00");
        // unchanged descriptor and keystone are copied byte for byte
        assert_eq!(std::fs::read(w.join("sce_sys/param.sfo")).unwrap(), std::fs::read(src.join("sce_sys/param.sfo")).unwrap());
        assert_eq!(std::fs::read(w.join("sce_sys/keystone")).unwrap(), std::fs::read(src.join("sce_sys/keystone")).unwrap());
        let back = PS5_FOLDER.read(&out, &ReadOptions::default()).unwrap();
        assert_eq!(back.semantic_hash(), set.semantic_hash());
        // an Xbox-sourced slot gets a synthesized descriptor
        let mut x = SaveSet::new("t", Platform::Xbox);
        let mut s = Slot::new("SLOT0");
        s.display_name = "Story".into();
        s.blobs.push(Blob::from_bytes("SLOT0", b"JSAV".to_vec()));
        x.slots.push(s);
        let t = Target::new("ps5-folder", &out).with_opt("title_id", "PPSA09999").with_opt("account_id", "00000000000000ff");
        let rep = PS5_FOLDER.write(&x, &t, &WriteOptions::default()).unwrap();
        assert!(rep.notes.iter().any(|n| n.code == Code::CROSS_PLATFORM_UNVERIFIED));
        let sfo = Sfo::parse(&std::fs::read(out.join("PPSA09999/SLOT0/sce_sys/param.sfo")).unwrap()).unwrap();
        assert_eq!((sfo.str("CATEGORY"), sfo.str("TITLE_ID"), sfo.str("SAVEDATA_DIRECTORY"), sfo.str("MAINTITLE")), (Some("sd"), Some("PPSA09999"), Some("SLOT0"), Some("Story")));
        assert_eq!(sfo.account_id(), Some(0xff));
        // names a console refuses are refused here
        let mut bad = x.clone();
        bad.slots[0].name = "profile/settings".into();
        assert!(PS5_FOLDER.write(&bad, &t, &WriteOptions::default()).is_err());
        crate::util::remove_test_dir(&root);
    }
}
