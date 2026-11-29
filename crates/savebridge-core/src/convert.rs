//! The conversion pipeline: detect → read → map → plan → back up → write →
//! read back and compare. Every step reports progress events; nothing is
//! written before the plan is known, and nothing is replaced before it has
//! been copied to a backup.

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::error::{sb, Code, Note, Result, SbError, Severity};
use crate::formats::{self, Format, ReadOptions, Target, WriteOptions, WritePlan};
use crate::json::Value;
use crate::keys::KeyBundle;
use crate::model::{Platform, SaveSet, Slot};
use crate::profiles::{self, Profile};
use crate::util::{copy_tree, hex, now_unix, savebridge_home, stamp};

#[derive(Clone, Debug)]
pub struct Request {
    pub source: PathBuf,
    /// Layout of the source; detected when `None`.
    pub source_format: Option<String>,
    pub target: Target,
    /// Only these source slots (by source name); all when `None`.
    pub slots: Option<Vec<String>>,
    /// Slot renames, by source name.
    pub renames: Vec<(String, String)>,
    /// Blob renames: (source slot, old blob, new blob).
    pub blob_renames: Vec<(String, String, String)>,
    pub overwrite: bool,
    pub dry_run: bool,
    pub backup: bool,
    pub verify: bool,
    pub keys: KeyBundle,
}

impl Request {
    pub fn new(source: impl Into<PathBuf>, target: Target) -> Request {
        Request {
            source: source.into(),
            source_format: None,
            target,
            slots: None,
            renames: Vec::new(),
            blob_renames: Vec::new(),
            overwrite: false,
            dry_run: false,
            backup: true,
            verify: true,
            keys: KeyBundle::default(),
        }
    }

    /// The same request as a `savebridge convert` command line.
    pub fn cli(&self) -> String {
        let q = |s: &str| if s.is_empty() || s.contains([' ', '"', '\'', '&', '(', ')']) { format!("\"{}\"", s.replace('"', "\\\"")) } else { s.to_string() };
        let mut parts = vec!["savebridge".to_string(), "convert".into(), "--source".into(), q(&self.source.display().to_string())];
        if let Some(f) = &self.source_format {
            parts.extend(["--from".into(), f.clone()]);
        }
        parts.extend(["--target".into(), self.target.format.clone(), "--out".into(), q(&self.target.path.display().to_string())]);
        if let Value::Obj(m) = &self.target.options {
            for (k, v) in m {
                if let Some(s) = v.as_str() {
                    parts.extend(["--opt".into(), q(&format!("{k}={s}"))]);
                }
            }
        }
        for s in self.slots.iter().flatten() {
            parts.extend(["--slot".into(), q(s)]);
        }
        for (a, b) in &self.renames {
            parts.extend(["--rename".into(), q(&format!("{a}={b}"))]);
        }
        for (s, a, b) in &self.blob_renames {
            parts.extend(["--rename-blob".into(), q(&format!("{s}/{a}={b}"))]);
        }
        if self.overwrite {
            parts.push("--overwrite".into());
        }
        if self.dry_run {
            parts.push("--dry-run".into());
        }
        if !self.backup {
            parts.push("--no-backup".into());
        }
        if !self.verify {
            parts.push("--no-verify".into());
        }
        if let Some(k) = &self.keys.source {
            parts.extend(["--keys".into(), q(&k.display().to_string())]);
        }
        parts.join(" ")
    }
}

/// Progress events for the UI and the CLI.
#[derive(Clone, Debug)]
pub enum Event {
    Stage { id: &'static str, label: String },
    Detail(String),
    Note(Note),
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub source_format: String,
    pub target_format: String,
    pub source_path: PathBuf,
    pub target_path: PathBuf,
    pub profile: Option<String>,
    pub mapping: Vec<(String, String)>,
    pub plan: WritePlan,
    pub backup_dir: Option<PathBuf>,
    pub written: Vec<PathBuf>,
    pub source_hash: String,
    pub mapped_hash: String,
    pub readback_hash: Option<String>,
    pub verified: Option<bool>,
    pub dry_run: bool,
    pub notes: Vec<Note>,
    pub elapsed_ms: u128,
    pub cli: String,
}

impl Report {
    pub fn to_json(&self) -> Value {
        let paths = |v: &Vec<PathBuf>| Value::Arr(v.iter().map(|p| Value::from(p.display().to_string())).collect());
        Value::obj()
            .with("source_format", self.source_format.as_str())
            .with("target_format", self.target_format.as_str())
            .with("source_path", self.source_path.display().to_string())
            .with("target_path", self.target_path.display().to_string())
            .with("profile", self.profile.clone())
            .with("mapping", Value::Arr(self.mapping.iter().map(|(a, b)| Value::obj().with("from", a.as_str()).with("to", b.as_str())).collect()))
            .with("plan", self.plan.to_json())
            .with("backup_dir", self.backup_dir.as_ref().map(|p| p.display().to_string()))
            .with("written", paths(&self.written))
            .with("source_hash", self.source_hash.as_str())
            .with("mapped_hash", self.mapped_hash.as_str())
            .with("readback_hash", self.readback_hash.clone())
            .with("verified", self.verified)
            .with("dry_run", self.dry_run)
            .with("notes", Value::Arr(self.notes.iter().map(Note::to_json).collect()))
            .with("elapsed_ms", self.elapsed_ms as u64)
            .with("cli", self.cli.as_str())
    }
}

/// The game family a layout's saves belong to (whose build reads them).
pub fn family(format: &str, platform: Platform) -> &'static str {
    match format {
        "ps5-folder" | "ps5-pfs" | "anyps5" => "playstation",
        "wgs" | "scarlett" | "leonida-d3d12" | "xcl" | "gta6rt" => "xbox",
        _ => match platform {
            Platform::Ps5 | Platform::Ps4 => "playstation",
            Platform::Xbox => "xbox",
            _ => "neutral",
        },
    }
}

/// Picks the source layout: the given one, or the detection winner when it
/// is clear. Two layouts of the same family that tie (ScarlettPort and
/// Leonida share one layout) are not an ambiguity.
pub fn resolve_format(path: &Path, given: Option<&str>) -> Result<&'static dyn Format> {
    if !path.exists() {
        return Err(SbError::code(Code::NOT_FOUND).ctx("path", path.display().to_string()));
    }
    if let Some(id) = given {
        return formats::by_id(id).ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("unknown layout {id:?}")));
    }
    let found = formats::detect(path);
    let Some(best) = found.first() else {
        return Err(SbError::code(Code::FORMAT_UNKNOWN).ctx("path", path.display().to_string()));
    };
    let same_layout = |a: &str, b: &str| matches!((a, b), ("scarlett", "leonida-d3d12") | ("leonida-d3d12", "scarlett"));
    if let Some(second) = found.get(1) {
        if second.confidence == best.confidence && !same_layout(best.format, second.format) {
            return Err(sb(Code::FORMAT_AMBIGUOUS, format!("both {} and {} match {}", best.format, second.format, path.display()))
                .ctx("candidates", Value::Arr(found.iter().map(|d| d.to_json()).collect())));
        }
    }
    Ok(formats::by_id(best.format).unwrap())
}

pub fn read(path: &Path, given: Option<&str>, keys: &KeyBundle) -> Result<SaveSet> {
    let fmt = resolve_format(path, given)?;
    let root = fmt.detect(path).map(|d| d.root).unwrap_or_else(|| path.to_path_buf());
    let mut set = fmt.read(&root, &ReadOptions { keys: keys.clone() })?;
    if set.source_path.is_none() {
        set.source_path = Some(root);
    }
    Ok(set)
}

/// The slot set as the target will receive it, with the names it gets.
pub fn map_for_target(src: &SaveSet, req: &Request, profile: Option<&Profile>) -> Result<(SaveSet, Vec<(String, String)>, Vec<Note>)> {
    let target = formats::by_id(&req.target.format).ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("unknown target {:?}", req.target.format)))?;
    let tid = target.id();
    let ps_target = matches!(tid, "ps5-folder" | "anyps5");
    let neutral_target = matches!(tid, "sbif" | "loose");
    let mut notes = Vec::new();
    let mut out = src.clone();
    out.notes.clear();
    if let Some(sel) = &req.slots {
        for s in sel {
            if !src.slots.iter().any(|x| &x.name == s) {
                return Err(sb(Code::INVALID_ARGUMENT, format!("the source has no slot {s:?}")));
            }
        }
        out.slots.retain(|s| sel.contains(&s.name));
    }
    if out.slots.is_empty() {
        return Err(sb(Code::INVALID_ARGUMENT, "nothing to convert: no slots selected"));
    }
    let mut mapping = Vec::new();
    let mut dropped_system = 0;
    for slot in &mut out.slots {
        let old = slot.name.clone();
        let mut new = req.renames.iter().find(|(a, _)| a == &old).map(|(_, b)| b.clone());
        if new.is_none() && !ps_target && !neutral_target {
            if let (Some(p), Some(n)) = (profile, slot.meta.get("payload_slot_name").and_then(Value::as_str)) {
                if p.container_from.as_deref() == Some("payload_slot_name") && src.format == "loose" {
                    new = Some(n.to_string());
                    notes.push(Note::new(Code::CROSS_PLATFORM_UNVERIFIED, format!("container {n:?} comes from the save's own header ({}); {}", p.name, p.mapping_note)).severity(Severity::Info));
                }
            }
        }
        if new.is_none() && ps_target && !crate::ps::valid_dir_name(&old) {
            let n = crate::ps::dir_name_for(&old);
            notes.push(Note::new(Code::INVALID_ARGUMENT, format!("{old:?} is not a PlayStation save directory name; using {n:?}")).severity(Severity::Info));
            new = Some(n);
        }
        let new = new.unwrap_or_else(|| old.clone());
        for (s, a, b) in &req.blob_renames {
            if s == &old {
                let blob = slot.blobs.iter_mut().find(|x| &x.name == a).ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("slot {old:?} has no blob {a:?}")))?;
                blob.name = b.clone();
            }
        }
        if !ps_target && !neutral_target && !slot.system.is_empty() {
            dropped_system += slot.system.len();
            slot.system.clear();
        }
        slot.name = new.clone();
        mapping.push((old, new));
    }
    if dropped_system > 0 {
        notes.push(Note::new(Code::UNSUPPORTED, format!("{dropped_system} PlayStation system file(s) (param.sfo, keystone, icon) are not part of Xbox containers and were left out")).severity(Severity::Info));
    }
    let mut seen = std::collections::HashSet::new();
    for (_, n) in &mapping {
        if !seen.insert(n.to_lowercase()) {
            return Err(sb(Code::NAME_COLLISION, format!("two slots map to {n:?}")));
        }
    }
    // the game family that will read the result
    let src_family = if src.format == "sbif" {
        let orig = src.meta.pointer("sbif_original_source/format").and_then(Value::as_str).unwrap_or("sbif");
        family(orig, src.platform)
    } else {
        family(&src.format, src.platform)
    };
    let dst_family = family(tid, target.platform());
    if src_family != "neutral" && dst_family != "neutral" && src_family != dst_family {
        let note = profile.map(|p| p.cross_platform_note.clone()).unwrap_or_else(|| "whether the other platform's build of this game accepts these files is not known".into());
        let pretty = |f: &str| match f {
            "playstation" => "PlayStation",
            "xbox" => "Xbox",
            _ => "other",
        };
        let confirmed = profile.map(|p| p.cross_platform_status == "confirmed").unwrap_or(false);
        let n = Note::new(Code::CROSS_PLATFORM_UNVERIFIED, format!("{} save → {} build: {note}", pretty(src_family), pretty(dst_family)));
        // A profile can record that someone checked this game's saves on
        // both platforms; the note then informs instead of warning.
        notes.push(if confirmed { n.severity(Severity::Info).ctx("confirmed_by", profile.map(|p| p.name.clone()).unwrap_or_default()) } else { n });
    }
    // title ids for the target
    if let Some(p) = profile {
        if out.title.xbox_title_id.is_none() {
            out.title.xbox_title_id.clone_from(&p.xbox_title_id);
        }
        if out.title.name.is_none() {
            out.title.name = Some(p.name.clone());
        }
    }
    if tid == "scarlett" || tid == "leonida-d3d12" {
        let path_tid = req.target.path.components().map(|c| c.as_os_str().to_string_lossy().to_ascii_uppercase()).filter(|c| c.len() == 8 && c.bytes().all(|b| b.is_ascii_hexdigit())).last();
        if let (Some(a), Some(b)) = (&out.title.xbox_title_id, &path_tid) {
            if !a.eq_ignore_ascii_case(b) {
                notes.push(Note::new(Code::TITLE_ID_MISMATCH, format!("the save is title {a}, the target folder is title {b}")));
            }
        }
    }
    Ok((out, mapping, notes))
}

/// Copies what the write will replace into `<SaveBridge home>\backups\<stamp>-<target>`,
/// with `backup.json` recording where each piece came from.
pub fn backup(plan: &WritePlan, target_format: &str) -> Result<Option<PathBuf>> {
    let existing: Vec<&PathBuf> = plan.touches.iter().filter(|p| p.exists()).collect();
    if existing.is_empty() && plan.creates.is_empty() {
        return Ok(None);
    }
    let root = savebridge_home().join("backups");
    let mut dir = root.join(format!("{}-{target_format}", stamp(now_unix())));
    let mut k = 1;
    while dir.exists() {
        dir = root.join(format!("{}-{target_format}-{k}", stamp(now_unix())));
        k += 1;
    }
    std::fs::create_dir_all(&dir).map_err(|e| SbError::io(e, &dir))?;
    let mut entries = Vec::new();
    for (i, p) in existing.iter().enumerate() {
        let name = format!("{i:03}-{}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into()));
        let dst = dir.join(&name);
        if p.is_dir() {
            copy_tree(p, &dst).map_err(|e| SbError::io(e, p))?;
        } else {
            std::fs::copy(p, &dst).map_err(|e| SbError::io(e, p))?;
        }
        entries.push(Value::obj().with("original", p.display().to_string()).with("saved", name).with("kind", if p.is_dir() { "dir" } else { "file" }));
    }
    let created: Vec<Value> = plan.creates.iter().filter(|p| !p.to_string_lossy().contains("<new")).map(|p| Value::from(p.display().to_string())).collect();
    let manifest = Value::obj()
        .with("savebridge_backup", 1)
        .with("created", crate::util::rfc3339(now_unix()))
        .with("target_format", target_format)
        .with("entries", Value::Arr(entries))
        .with("created_by_conversion", Value::Arr(created));
    crate::util::write_atomic(&dir.join("backup.json"), manifest.to_string_pretty().as_bytes()).map_err(|e| SbError::io(e, &dir))?;
    Ok(Some(dir))
}

/// Puts a backup back: each saved item replaces what is at its original
/// place now, and what the conversion created is moved into the backup's
/// `undone` folder (nothing is deleted outright).
pub fn restore(backup_dir: &Path) -> Result<Vec<PathBuf>> {
    let text = std::fs::read_to_string(backup_dir.join("backup.json")).map_err(|e| SbError::io(e, backup_dir))?;
    let m = crate::json::parse(&text).map_err(|e| sb(Code::MANIFEST_INVALID, e.to_string()))?;
    let undone = backup_dir.join(format!("undone-{}", stamp(now_unix())));
    let mut restored = Vec::new();
    let mut moved = 0usize;
    let mut set_aside = |p: &Path| -> Result<()> {
        if p.exists() {
            std::fs::create_dir_all(&undone)?;
            moved += 1;
            let to = undone.join(format!("{moved:03}-{}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
            if std::fs::rename(p, &to).is_err() {
                if p.is_dir() {
                    copy_tree(p, &to)?;
                    std::fs::remove_dir_all(p)?;
                } else {
                    std::fs::copy(p, &to)?;
                    std::fs::remove_file(p)?;
                }
            }
        }
        Ok(())
    };
    for c in m.get("created_by_conversion").and_then(Value::as_arr).into_iter().flatten() {
        if let Some(p) = c.as_str() {
            set_aside(Path::new(p))?;
        }
    }
    for e in m.get("entries").and_then(Value::as_arr).into_iter().flatten() {
        let original = PathBuf::from(e.str_or("original", ""));
        let saved = backup_dir.join(e.str_or("saved", ""));
        if original.as_os_str().is_empty() || !saved.exists() {
            continue;
        }
        set_aside(&original)?;
        if saved.is_dir() {
            copy_tree(&saved, &original).map_err(|er| SbError::io(er, &original))?;
        } else {
            if let Some(parent) = original.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&saved, &original).map_err(|er| SbError::io(er, &original))?;
        }
        restored.push(original);
    }
    Ok(restored)
}

/// Lists backups, newest first.
pub fn list_backups() -> Vec<Value> {
    let root = savebridge_home().join("backups");
    let mut v: Vec<Value> = crate::util::read_dir_sorted(&root)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path().join("backup.json")).ok()?;
            let m = crate::json::parse(&text).ok()?;
            Some(m.with("path", e.path().display().to_string()).with("name", e.file_name().to_string_lossy().into_owned()))
        })
        .collect();
    v.reverse();
    v
}

fn subset_hash(set: &SaveSet, names: &[String]) -> [u8; 32] {
    let mut s = set.clone();
    s.slots.retain(|x| names.contains(&x.name));
    s.semantic_hash()
}

/// A note when some of the source's files are online-only cloud
/// placeholders (reading them downloads them first).
pub fn cloud_note(set: &SaveSet) -> Option<Note> {
    let cloud = set
        .slots
        .iter()
        .flat_map(|s| s.blobs.iter().chain(s.system.iter()))
        .filter(|b| match &b.data {
            crate::model::BlobData::File(p) => crate::util::cloud_only(p),
            crate::model::BlobData::FileRange { path, .. } => crate::util::cloud_only(path),
            crate::model::BlobData::Mem(_) => false,
        })
        .count();
    (cloud > 0).then(|| Note::new(Code::CLOUD_PLACEHOLDER, format!("{cloud} file(s) of this save are online-only and download when they are read")))
}

/// Clears the per-thread conversion state (lock holder text, progress) when
/// a conversion ends, however it ends.
struct ConversionScope;

impl ConversionScope {
    fn enter(source: &Path) -> ConversionScope {
        formats::set_lock_source(Some(source));
        ConversionScope
    }
}

impl Drop for ConversionScope {
    fn drop(&mut self) {
        formats::set_lock_source(None);
        crate::progress::end();
    }
}

/// Runs a conversion.
pub fn convert(req: &Request, on_event: &mut dyn FnMut(Event)) -> Result<Report> {
    let _scope = ConversionScope::enter(&req.source);
    let t0 = Instant::now();
    let mut report = Report { cli: req.cli(), dry_run: req.dry_run, target_format: req.target.format.clone(), target_path: req.target.path.clone(), ..Default::default() };
    on_event(Event::Stage { id: "detect", label: "Detecting the source layout".into() });
    let fmt = resolve_format(&req.source, req.source_format.as_deref())?;
    report.source_format = fmt.id().to_string();
    on_event(Event::Stage { id: "read", label: format!("Reading {}", fmt.name()) });
    let src = read(&req.source, Some(fmt.id()), &req.keys)?;
    report.source_path = src.source_path.clone().unwrap_or_else(|| req.source.clone());
    report.source_hash = hex(&src.semantic_hash());
    for n in &src.notes {
        on_event(Event::Note(n.clone()));
    }
    if src.notes.iter().any(|n| n.severity == Severity::Fatal) {
        return Err(sb(Code::FORMAT_MISMATCH, "the source has fatal problems; see its report"));
    }
    report.notes.extend(src.notes.iter().cloned());
    if let Some(n) = cloud_note(&src) {
        on_event(Event::Note(n.clone()));
        report.notes.push(n);
    }
    on_event(Event::Detail(format!("{} slot(s), {} blob(s), {}", src.slots.len(), src.blob_count(), crate::util::human_bytes(src.total_size()))));

    let profile = profiles::match_set(&src);
    report.profile = profile.as_ref().map(|p| p.id.clone());
    on_event(Event::Stage { id: "map", label: "Mapping names for the target".into() });
    let (mapped, mapping, map_notes) = map_for_target(&src, req, profile.as_ref())?;
    report.mapping = mapping;
    for n in &map_notes {
        on_event(Event::Note(n.clone()));
    }
    report.notes.extend(map_notes);
    report.mapped_hash = hex(&mapped.semantic_hash());

    let target = formats::by_id(&req.target.format).unwrap();
    if !target.can_write() {
        return Err(sb(Code::UNSUPPORTED, format!("{} is read-only", target.name())));
    }
    on_event(Event::Stage { id: "plan", label: format!("Planning the write to {}", target.name()) });
    let plan = target.plan(&mapped, &req.target)?;
    for n in &plan.notes {
        on_event(Event::Note(n.clone()));
    }
    report.notes.extend(plan.notes.iter().cloned());
    report.plan = plan.clone();
    if !req.overwrite && !plan.existing_slots.is_empty() && !req.dry_run {
        return Err(SbError::code(Code::TARGET_EXISTS).ctx("slots", plan.existing_slots.clone()).ctx("target", req.target.path.display().to_string()));
    }
    if let Err(e) = formats::check_not_in_use(&plan.touches) {
        if !req.dry_run {
            return Err(e);
        }
        let mut n = Note::new(Code::TARGET_IN_USE, e.message.clone());
        n.context = e.context.clone();
        on_event(Event::Note(n.clone()));
        report.notes.push(n);
    }
    if req.dry_run {
        report.elapsed_ms = t0.elapsed().as_millis();
        return Ok(report);
    }
    if req.backup && !plan.touches.is_empty() {
        on_event(Event::Stage { id: "backup", label: "Backing up what will be replaced".into() });
        report.backup_dir = backup(&plan, target.id())?;
        if let Some(d) = &report.backup_dir {
            on_event(Event::Detail(format!("backup in {}", d.display())));
        }
    }
    on_event(Event::Stage { id: "write", label: format!("Writing {}", target.name()) });
    crate::progress::begin(mapped.total_size());
    let wr = target.write(&mapped, &req.target, &WriteOptions { overwrite: req.overwrite, dry_run: false, keys: req.keys.clone() })?;
    crate::progress::end();
    for n in &wr.notes {
        if n.code == Code::WRITE_RECOVERED {
            on_event(Event::Note(n.clone()));
            report.notes.push(n.clone());
        }
    }
    report.written = wr.written;
    if req.verify {
        on_event(Event::Stage { id: "verify", label: "Reading the result back".into() });
        let back = target.read(&wr.readback_root, &ReadOptions { keys: req.keys.clone() })?;
        let names: Vec<String> = mapped.slots.iter().map(|s| s.name.clone()).collect();
        let want = subset_hash(&mapped, &names);
        let got = subset_hash(&back, &names);
        report.readback_hash = Some(hex(&got));
        let ok = want == got;
        report.verified = Some(ok);
        if !ok {
            let missing: Vec<&String> = names.iter().filter(|n| back.slot(n).is_none()).collect();
            return Err(SbError::code(Code::VERIFY_MISMATCH)
                .ctx("expected", hex(&want))
                .ctx("actual", hex(&got))
                .ctx("missing_slots", Value::Arr(missing.iter().map(|s| Value::from(s.as_str())).collect()))
                .ctx("backup", report.backup_dir.as_ref().map(|p| p.display().to_string())));
        }
    }
    report.elapsed_ms = t0.elapsed().as_millis();
    Ok(report)
}

/// Slot summaries for the wizard's mapping step.
pub fn preview(req: &Request) -> Result<Value> {
    let src = read(&req.source, req.source_format.as_deref(), &req.keys)?;
    let profile = profiles::match_set(&src);
    let (mapped, mapping, notes) = map_for_target(&src, req, profile.as_ref())?;
    let target = formats::by_id(&req.target.format).ok_or_else(|| sb(Code::INVALID_ARGUMENT, "unknown target"))?;
    let plan = target.plan(&mapped, &req.target);
    let slots: Vec<Value> = mapping
        .iter()
        .map(|(a, b)| {
            let s: Option<&Slot> = mapped.slot(b);
            Value::obj().with("from", a.as_str()).with("to", b.as_str()).with("blobs", s.map(|s| s.blobs.len()).unwrap_or(0)).with("size", s.map(|s| s.total_size()).unwrap_or(0))
        })
        .collect();
    let mut all_notes: Vec<Value> = notes.iter().map(Note::to_json).collect();
    if let Some(n) = cloud_note(&src) {
        all_notes.push(n.to_json());
    }
    let plan_json = match plan {
        Ok(p) => {
            all_notes.extend(p.notes.iter().map(Note::to_json));
            if let Err(e) = formats::check_not_in_use(&p.touches) {
                let mut n = Note::new(Code::TARGET_IN_USE, e.message.clone());
                n.context = e.context.clone();
                all_notes.push(n.to_json());
            }
            p.to_json()
        }
        Err(e) => Value::obj().with("error", e.to_json()),
    };
    Ok(Value::obj()
        .with("source_format", src.format.as_str())
        .with("profile", profile.map(|p| p.to_json()))
        .with("slots", Value::Arr(slots))
        .with("plan", plan_json)
        .with("notes", Value::Arr(all_notes))
        .with("cli", req.cli()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Blob;

    fn ps5_source(root: &Path) -> PathBuf {
        let d = root.join("PPSA01234").join("SAVEDATA00");
        std::fs::create_dir_all(d.join("sce_sys")).unwrap();
        std::fs::write(d.join("sce_sys/param.sfo"), crate::ps::sfo::Sfo::synthesize_save("PPSA01234", "SAVEDATA00", "Main", "", "", 96, 0).build()).unwrap();
        std::fs::write(d.join("save.dat"), vec![1u8; 5000]).unwrap();
        d
    }

    #[test]
    fn ps5_to_scarlett_with_backup_and_verify() {
        let root = crate::util::test_dir("convert-ps5-scarlett");
        std::env::set_var("SAVEBRIDGE_HOME", root.join("home"));
        let src = ps5_source(&root.join("in"));
        let saves = root.join("ScarlettPort/data/7952987A/saves");
        let mut req = Request::new(&src, Target::new("scarlett", &saves));
        let mut events = Vec::new();
        let rep = convert(&req, &mut |e| events.push(e)).unwrap();
        assert_eq!(rep.verified, Some(true));
        assert_eq!(rep.source_format, "ps5-folder");
        assert!(rep.notes.iter().any(|n| n.code == Code::CROSS_PLATFORM_UNVERIFIED));
        assert!(rep.backup_dir.is_none(), "nothing existed to back up");
        assert!(events.iter().any(|e| matches!(e, Event::Stage { id: "verify", .. })));
        // again: refused without overwrite; with it, the old one is backed up
        assert_eq!(convert(&req, &mut |_| {}).unwrap_err().code, Code::TARGET_EXISTS);
        req.overwrite = true;
        let rep2 = convert(&req, &mut |_| {}).unwrap();
        let b = rep2.backup_dir.clone().unwrap();
        assert!(b.join("backup.json").is_file());
        assert_eq!(list_backups().len(), 1);
        // restore puts the pre-conversion state back
        let restored = restore(&b).unwrap();
        assert_eq!(restored.len(), 1);
        let back = formats::versioned::SCARLETT.read(&saves, &Default::default()).unwrap();
        assert_eq!(back.slots.len(), 1);
        std::env::remove_var("SAVEBRIDGE_HOME");
        crate::util::remove_test_dir(&root);
    }

    #[test]
    fn mapping_rules() {
        let mut set = SaveSet::new("wgs", Platform::Xbox);
        let mut s = Slot::new("profile/settings");
        s.blobs.push(Blob::from_bytes("Data", vec![1]));
        s.system.push(Blob::from_bytes("sce_sys/icon0.png", vec![2]));
        set.slots.push(s);
        // to a PlayStation folder the name becomes a valid directory name
        let req = Request::new("x", Target::new("ps5-folder", "out"));
        let (m, map, notes) = map_for_target(&set, &req, None).unwrap();
        assert_eq!(map[0].1, "profile-settings");
        assert_eq!(m.slots[0].system.len(), 1);
        assert!(notes.iter().any(|n| n.code == Code::CROSS_PLATFORM_UNVERIFIED));
        // to an Xbox layout system files are dropped
        let req = Request::new("x", Target::new("gta6rt", "out"));
        let (m, _, _) = map_for_target(&set, &req, None).unwrap();
        assert!(m.slots[0].system.is_empty());
        // explicit renames win; collisions are refused
        let mut req = Request::new("x", Target::new("gta6rt", "out"));
        req.renames.push(("profile/settings".into(), "SETTINGS".into()));
        assert_eq!(map_for_target(&set, &req, None).unwrap().1[0].1, "SETTINGS");
        let mut two = set.clone();
        let mut t = Slot::new("other");
        t.blobs.push(Blob::from_bytes("Data", vec![3]));
        two.slots.push(t);
        req.renames.push(("other".into(), "settings".into()));
        assert_eq!(map_for_target(&two, &req, None).unwrap_err().code, Code::NAME_COLLISION);
    }

    #[test]
    fn cli_line() {
        let mut req = Request::new("C:\\My Saves\\x", Target::new("scarlett", "D:\\saves").with_opt("scid", "default"));
        req.slots = Some(vec!["SLOT0".into()]);
        let c = req.cli();
        assert!(c.starts_with("savebridge convert --source \"C:\\My Saves\\x\" --target scarlett --out D:\\saves --opt scid=default --slot SLOT0"), "{c}");
    }
}
