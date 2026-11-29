//! The confidence report: a list of concrete checks on a save and a score.
//!
//! The score measures what SaveBridge can check about the files (structure,
//! descriptors, hashes, the keys you loaded), not whether a game will load
//! them. Green ≥ 95, yellow 70-94, red < 70. A fatal finding caps the score
//! at 30, an error at 69; a check that could not run for want of a key
//! costs 2 points and says so.

use crate::error::{Code, Note, Severity};
use crate::json::Value;
use crate::model::SaveSet;
use crate::ps::keystone::Keystone;
use crate::ps::sfo::{valid_title_id, Sfo};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pass,
    Warn,
    Fail,
    Skip,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Warn => "warn",
            Status::Fail => "fail",
            Status::Skip => "skip",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub id: String,
    pub label: String,
    pub status: Status,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub score: u8,
    pub checks: Vec<Check>,
    pub notes: Vec<Note>,
}

impl Report {
    pub fn level(&self) -> &'static str {
        match self.score {
            95..=100 => "green",
            70..=94 => "yellow",
            _ => "red",
        }
    }

    pub fn to_json(&self) -> Value {
        Value::obj()
            .with("score", self.score)
            .with("level", self.level())
            .with(
                "checks",
                Value::Arr(
                    self.checks
                        .iter()
                        .map(|c| Value::obj().with("id", c.id.as_str()).with("label", c.label.as_str()).with("status", c.status.as_str()).with("detail", c.detail.as_str()))
                        .collect(),
                ),
            )
            .with("notes", Value::Arr(self.notes.iter().map(Note::to_json).collect()))
            .with("meaning", "Structural checks SaveBridge can run on these files; not a guarantee that the game loads the save.")
    }
}

struct B {
    checks: Vec<Check>,
}

impl B {
    fn add(&mut self, id: &str, label: &str, status: Status, detail: impl Into<String>) {
        self.checks.push(Check { id: id.into(), label: label.into(), status, detail: detail.into() });
    }
}

/// Checks a save that was read successfully.
pub fn report(set: &SaveSet, keys: &crate::keys::KeyBundle) -> Report {
    let mut b = B { checks: Vec::new() };
    b.add("readable", "Layout read", Status::Pass, format!("{} slot(s), {} blob(s)", set.slots.len(), set.blob_count()));
    let empty: Vec<&str> = set.slots.iter().filter(|s| s.blobs.is_empty()).map(|s| s.name.as_str()).collect();
    if set.slots.is_empty() {
        b.add("payload", "Save data present", Status::Fail, "no slots");
    } else if !empty.is_empty() {
        b.add("payload", "Save data present", Status::Warn, format!("empty: {}", empty.join(", ")));
    } else {
        b.add("payload", "Save data present", Status::Pass, crate::util::human_bytes(set.total_size()));
    }

    let ps = matches!(set.format.as_str(), "ps5-folder" | "ps5-pfs");
    if ps {
        let several = set.slots.len() > 1;
        for s in &set.slots {
            let tag = |x: &str| format!("{x}:{}", s.name);
            // with several saves, say which one each check is about
            let lbl = |x: &str| if several { format!("{x} ({})", s.name) } else { x.to_string() };
            match s.system_file("sce_sys/param.sfo").and_then(|f| f.read().ok()).map(|d| Sfo::parse(&d)) {
                None => b.add(&tag("sfo"), &lbl("param.sfo"), Status::Warn, "missing (a save manager's injection keeps the console's own)"),
                Some(None) => b.add(&tag("sfo"), &lbl("param.sfo"), Status::Fail, "malformed"),
                Some(Some(sfo)) => {
                    let cat = sfo.str("CATEGORY") == Some("sd");
                    let tid = sfo.str("TITLE_ID").map(valid_title_id).unwrap_or(false);
                    let status = if cat && tid { Status::Pass } else { Status::Warn };
                    b.add(&tag("sfo"), &lbl("param.sfo"), status, format!("category {}, title {}", sfo.str("CATEGORY").unwrap_or("none"), sfo.str("TITLE_ID").unwrap_or("none")));
                }
            }
            match s.system_file("sce_sys/keystone").and_then(|f| f.read().ok()) {
                None => b.add(&tag("keystone"), &lbl("Keystone"), Status::Warn, "missing"),
                Some(d) => match Keystone::parse(&d) {
                    Err(e) => b.add(&tag("keystone"), &lbl("Keystone"), Status::Fail, e.message),
                    Ok(ks) => {
                        let st = if matches!(ks.kind, 2 | 3) { Status::Pass } else { Status::Warn };
                        b.add(&tag("keystone"), &lbl("Keystone"), st, format!("type {} ({}), version {}", ks.kind, ks.platform(), ks.version));
                        match ks.check_digest(keys) {
                            crate::ps::keystone::Check::Valid => b.add(&tag("keystone_digest"), &lbl("Keystone digest"), Status::Pass, "verified with your key"),
                            crate::ps::keystone::Check::Invalid => b.add(&tag("keystone_digest"), &lbl("Keystone digest"), Status::Fail, "does not verify"),
                            crate::ps::keystone::Check::NotChecked => b.add(&tag("keystone_digest"), &lbl("Keystone digest"), Status::Skip, "not checked: no keystone key loaded"),
                        }
                    }
                },
            }
            if s.total_size() > 1 << 30 {
                b.add(&tag("size"), &lbl("Size"), Status::Warn, "larger than a save's 1 GiB");
            }
        }
    }
    if set.format == "ps5-pfs" {
        b.add("pfs", "Save image decrypted", Status::Pass, "file system parsed after decryption");
    }
    if set.format == "wgs" {
        let flags = set.meta.get("flags").and_then(Value::as_u64).unwrap_or(0);
        b.add(
            "wgs_conflict",
            "No sync conflict",
            if flags & 16 != 0 { Status::Fail } else { Status::Pass },
            format!("sync flags {flags}"),
        );
        let v = set.meta.get("version").and_then(Value::as_u64);
        b.add("wgs_version", "Index version", if v == Some(14) { Status::Pass } else { Status::Warn }, v.map(|x| x.to_string()).unwrap_or_else(|| "unknown".into()));
    }
    if matches!(set.format.as_str(), "scarlett" | "leonida-d3d12" | "xcl" | "gta6rt" | "wgs") {
        let bad: Vec<&str> = set.slots.iter().filter(|s| !crate::names::valid_container_name(&s.name)).map(|s| s.name.as_str()).collect();
        b.add(
            "names",
            "Container names",
            if bad.is_empty() { Status::Pass } else { Status::Warn },
            if bad.is_empty() { "all valid XGameSave names".to_string() } else { format!("not valid: {}", bad.join(", ")) },
        );
        let big: Vec<&str> = set.slots.iter().filter(|s| s.total_size() > 16 << 20).map(|s| s.name.as_str()).collect();
        if !big.is_empty() {
            b.add("size", "Container sizes", Status::Warn, format!("over 16 MB: {}", big.join(", ")));
        }
    }
    if let Some(n) = crate::convert::cloud_note(set) {
        b.add("cloud", "Files on this PC", Status::Warn, n.message);
    }
    let payloads: usize = set.slots.iter().filter_map(|s| s.meta.get("payloads").and_then(Value::as_arr)).map(Vec::len).sum();
    if payloads > 0 {
        b.add("payloads", "Recognized payloads", Status::Pass, format!("{payloads} GTA VI payload header(s) read"));
    }
    score(b.checks, set.notes.clone())
}

/// A report for a save that could not be read at all.
pub fn failed(err: &crate::error::SbError) -> Report {
    let checks = vec![Check { id: "readable".into(), label: "Layout read".into(), status: Status::Fail, detail: err.message.clone() }];
    let mut r = score(checks, vec![Note::from(err.clone())]);
    if err.code == Code::MISSING_CRYPTO_VAULT || err.code == Code::KEYS_MISSING {
        r.score = r.score.max(40);
    }
    r
}

fn score(checks: Vec<Check>, notes: Vec<Note>) -> Report {
    let mut s: i32 = 100;
    let mut cap = 100;
    for c in &checks {
        match c.status {
            Status::Fail => cap = cap.min(30),
            Status::Warn => s -= 6,
            Status::Skip => s -= 2,
            Status::Pass => {}
        }
    }
    for n in &notes {
        match n.severity {
            Severity::Fatal => cap = cap.min(30),
            Severity::Error => {
                cap = cap.min(69);
                s -= 10;
            }
            Severity::Warning => s -= 5,
            Severity::Info => {}
        }
    }
    let score = s.clamp(0, cap).clamp(0, 100) as u8;
    let warned_only = !checks.iter().any(|c| c.status == Status::Fail) && !notes.iter().any(|n| matches!(n.severity, Severity::Fatal | Severity::Error));
    let score = if warned_only { score.max(70) } else { score };
    Report { score, checks, notes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Blob, Platform, Slot};

    #[test]
    fn scores_and_levels() {
        let mut set = SaveSet::new("scarlett", Platform::Pc);
        let mut s = Slot::new("SLOT0");
        s.blobs.push(Blob::from_bytes("a", vec![1]));
        set.slots.push(s);
        let r = report(&set, &Default::default());
        assert_eq!((r.score, r.level()), (100, "green"));
        set.slots[0].name = "bad name".into();
        let r = report(&set, &Default::default());
        assert_eq!(r.level(), "yellow");
        set.notes.push(Note::code_note(Code::BLOB_MISSING));
        assert_eq!(report(&set, &Default::default()).level(), "red");
        let f = failed(&crate::error::SbError::code(Code::MISSING_CRYPTO_VAULT));
        assert_eq!(f.level(), "red");
    }
}
