//! Game profiles: what is known about one title across platforms (its
//! name, title ids, payload recognizer, field maps for the hex inspector,
//! notes, and how sure anyone is that its saves cross platforms).
//!
//! Built-in profiles ship in `profiles/*.json`. Anyone can add more as JSON
//! files in `<SaveBridge home>/profiles` (see `docs/PROFILES.md`): naming a
//! game in the window writes one there. User profiles are untrusted input
//! like any save: size-capped, checked field by field, and skipped with a
//! reason when they do not pass.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::{sb, Code, Result, SbError};
use crate::json::{self, Value};
use crate::model::SaveSet;

const EMBEDDED: &[&str] = &[include_str!("../../../profiles/gta6.json")];

/// Largest profile file read.
pub const MAX_PROFILE_BYTES: u64 = 64 * 1024;
/// Most profile files read from the folder.
pub const MAX_PROFILES: usize = 500;
/// Most field maps in one profile.
pub const MAX_FIELDS: usize = 256;

/// One labelled range in a game's own save file, shown by the hex inspector.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldMap {
    /// File name the map applies to; `*` and `?` match any text / one character.
    pub file: String,
    pub at: u64,
    pub size: u64,
    pub name: String,
    /// u8, u16, u32, u64, i32, i64, f32, f64, str, utf16 or bytes.
    pub kind: String,
    pub note: String,
}

impl FieldMap {
    pub fn applies_to(&self, blob_name: &str) -> bool {
        let base = blob_name.rsplit('/').next().unwrap_or(blob_name);
        glob(&self.file.to_ascii_lowercase(), &blob_name.to_ascii_lowercase()) || glob(&self.file.to_ascii_lowercase(), &base.to_ascii_lowercase())
    }
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub xbox_title_id: Option<String>,
    pub ps_title_ids: Vec<String>,
    pub package: Option<String>,
    pub payloads: Option<String>,
    pub mapping_status: String,
    pub container_from: Option<String>,
    pub mapping_note: String,
    /// "unverified" or "confirmed".
    pub cross_platform_status: String,
    pub cross_platform_note: String,
    pub notes: String,
    pub fields: Vec<FieldMap>,
    /// "built-in" or "yours".
    pub source: &'static str,
    /// The file a user profile was read from.
    pub path: Option<PathBuf>,
    pub raw: Value,
}

fn valid_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 64 && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

fn valid_ps_title(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 9 && b[..4].iter().all(u8::is_ascii_uppercase) && b[4..].iter().all(u8::is_ascii_digit)
}

fn valid_xbox_title(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_package(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'!'))
}

fn plain_text(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(|c| c.is_control() && c != '\n')
}

const KINDS: &[&str] = &["u8", "u16", "u32", "u64", "i32", "i64", "f32", "f64", "str", "utf16", "bytes"];

impl Profile {
    /// Reads a profile, checking every field; `source` is "built-in" or "yours".
    pub fn from_json(v: &Value, source: &'static str, fallback_id: Option<&str>) -> std::result::Result<Profile, String> {
        if v.as_obj().is_none() {
            return Err("the file is not a JSON object".into());
        }
        let s = |p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_string);
        let id = s("id").or_else(|| fallback_id.map(str::to_string)).unwrap_or_default();
        if !valid_id(&id) {
            return Err(format!("id {id:?} must be 1-64 lower-case letters, digits, '-' or '_'"));
        }
        let name = s("name").unwrap_or_default();
        if name.trim().is_empty() || !plain_text(&name, 100) {
            return Err("name must be 1-100 characters of plain text".into());
        }
        let xbox_title_id = match v.pointer("xbox/title_id") {
            None | Some(Value::Null) => None,
            Some(Value::Str(t)) if valid_xbox_title(t) => Some(t.to_ascii_uppercase()),
            Some(_) => return Err("xbox.title_id must be 8 hex digits, like \"4D7F0D1E\"".into()),
        };
        let package = match v.pointer("xbox/package") {
            None | Some(Value::Null) => None,
            Some(Value::Str(p)) if valid_package(p) => Some(p.clone()),
            Some(_) => return Err("xbox.package must be a package family name (letters, digits, '.', '-', '_')".into()),
        };
        let mut ps_title_ids = Vec::new();
        match v.pointer("ps/title_ids") {
            None | Some(Value::Null) => {}
            Some(Value::Arr(a)) if a.len() <= 32 => {
                for t in a {
                    match t.as_str() {
                        Some(t) if valid_ps_title(&t.to_ascii_uppercase()) => ps_title_ids.push(t.to_ascii_uppercase()),
                        _ => return Err("ps.title_ids must hold title ids like \"PPSA01234\" or \"CUSA01234\"".into()),
                    }
                }
            }
            Some(_) => return Err("ps.title_ids must be a list of at most 32 title ids".into()),
        }
        let payloads = s("payloads");
        if source == "yours" && payloads.is_some() {
            return Err("payloads is reserved for built-in profiles".into());
        }
        if xbox_title_id.is_none() && package.is_none() && ps_title_ids.is_empty() && payloads.is_none() {
            return Err("a profile needs at least one title id or package to know its saves by".into());
        }
        if let Some(t) = v.get("targets") {
            let ok = t.as_arr().map(|a| a.len() <= 16 && a.iter().all(|x| x.as_str().and_then(crate::formats::by_id).is_some())).unwrap_or(false);
            if !ok {
                return Err("targets must list layout ids, like [\"scarlett\", \"ps5-folder\"]".into());
            }
        }
        let notes = s("notes").unwrap_or_default();
        if !plain_text(&notes, 2000) {
            return Err("notes must be at most 2000 characters of plain text".into());
        }
        let mapping_note = s("mapping/note").unwrap_or_default();
        let cross_platform_note = s("cross_platform/note").unwrap_or_default();
        if !plain_text(&mapping_note, 2000) || !plain_text(&cross_platform_note, 2000) {
            return Err("mapping.note and cross_platform.note must be at most 2000 characters of plain text".into());
        }
        let cross_platform_status = s("cross_platform/status").unwrap_or_else(|| "unverified".into());
        if !matches!(cross_platform_status.as_str(), "unverified" | "confirmed") {
            return Err("cross_platform.status must be \"unverified\" or \"confirmed\"".into());
        }
        let mut fields = Vec::new();
        if let Some(f) = v.get("fields") {
            let arr = f.as_arr().ok_or("fields must be a list")?;
            if arr.len() > MAX_FIELDS {
                return Err(format!("fields can hold at most {MAX_FIELDS} entries"));
            }
            for (i, e) in arr.iter().enumerate() {
                let get = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
                let at = e.get("at").and_then(Value::as_u64).ok_or(format!("fields[{i}].at must be a byte offset"))?;
                let size = e.get("size").and_then(Value::as_u64).unwrap_or(0);
                let kind = get("type").unwrap_or_else(|| "bytes".into());
                if !KINDS.contains(&kind.as_str()) {
                    return Err(format!("fields[{i}].type must be one of {}", KINDS.join(", ")));
                }
                let natural = match kind.as_str() {
                    "u8" => 1,
                    "u16" => 2,
                    "u32" | "i32" | "f32" => 4,
                    "u64" | "i64" | "f64" => 8,
                    _ => 0,
                };
                let size = if natural > 0 { natural } else { size };
                let file = get("file").unwrap_or_default();
                let name = get("name").unwrap_or_default();
                let note = get("note").unwrap_or_default();
                if file.is_empty() || file.len() > 128 || name.trim().is_empty() || !plain_text(&name, 64) || !plain_text(&note, 200) {
                    return Err(format!("fields[{i}] needs a file (up to 128 characters) and a name (up to 64)"));
                }
                if size == 0 || size > 4096 || at > (1 << 40) {
                    return Err(format!("fields[{i}] must cover 1-4096 bytes at an offset below 1 TiB"));
                }
                fields.push(FieldMap { file, at, size, name, kind, note });
            }
        }
        Ok(Profile {
            id,
            name: name.trim().to_string(),
            xbox_title_id,
            ps_title_ids,
            package,
            payloads,
            mapping_status: s("mapping/status").unwrap_or_else(|| "unverified".into()),
            container_from: s("mapping/container_from"),
            mapping_note,
            cross_platform_status,
            cross_platform_note,
            notes,
            fields,
            source,
            path: None,
            raw: v.clone(),
        })
    }

    pub fn to_json(&self) -> Value {
        self.raw.clone().with("source", self.source).with("path", self.path.as_ref().map(|p| p.display().to_string()))
    }

    /// Whether this profile knows the save set by its title ids or package.
    pub fn knows(&self, set: &SaveSet) -> bool {
        set.title.xbox_title_id.as_deref().map(|t| Some(t.to_ascii_uppercase()) == self.xbox_title_id).unwrap_or(false)
            || set.title.ps_title_id.as_deref().map(|t| self.ps_title_ids.iter().any(|x| x.eq_ignore_ascii_case(t))).unwrap_or(false)
            || match (&set.title.package, &self.package) {
                (Some(a), Some(b)) => a.to_ascii_lowercase().starts_with(&b.to_ascii_lowercase()),
                _ => false,
            }
    }
}

/// `*` and `?` matching, the only wildcards field maps use.
fn glob(pat: &str, s: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// The folder user profiles live in.
pub fn user_dir() -> PathBuf {
    crate::util::savebridge_home().join("profiles")
}

/// A profile file that was skipped, and why.
#[derive(Clone, Debug)]
pub struct Problem {
    pub path: PathBuf,
    pub reason: String,
}

impl Problem {
    pub fn to_json(&self) -> Value {
        Value::obj().with("path", self.path.display().to_string()).with("reason", self.reason.as_str())
    }
}

/// Checks one profile file as the loader would.
pub fn check_file(path: &Path) -> std::result::Result<Profile, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_PROFILE_BYTES {
        return Err(format!("must be a file of at most {} KB", MAX_PROFILE_BYTES / 1024));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("not readable as UTF-8 text: {e}"))?;
    let v = json::parse(&text).map_err(|e| format!("not valid JSON: {e}"))?;
    let stem = path.file_stem().and_then(|s| s.to_str()).map(str::to_ascii_lowercase);
    let mut p = Profile::from_json(&v, "yours", stem.as_deref())?;
    p.path = Some(path.to_path_buf());
    Ok(p)
}

type Cache = Option<(String, Vec<Profile>, Vec<Problem>)>;
static CACHE: Mutex<Cache> = Mutex::new(None);

/// Profile files in the user folder, with what identifies their state.
fn user_files() -> (Vec<PathBuf>, String) {
    let dir = user_dir();
    let mut files: Vec<PathBuf> = crate::util::read_dir_sorted(&dir)
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case("json")).unwrap_or(false))
        .collect();
    files.truncate(MAX_PROFILES);
    let mut key = dir.display().to_string();
    for f in &files {
        let m = std::fs::metadata(f).ok();
        key.push_str(&format!("|{}:{}:{:?}", f.display(), m.as_ref().map(|m| m.len()).unwrap_or(0), m.and_then(|m| m.modified().ok())));
    }
    (files, key)
}

/// Every profile (yours first, then built-in) and the files that were skipped.
pub fn load() -> (Vec<Profile>, Vec<Problem>) {
    let (files, key) = user_files();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((k, p, e)) = cache.as_ref() {
        if *k == key {
            return (p.clone(), e.clone());
        }
    }
    let mut profiles: Vec<Profile> = Vec::new();
    let mut problems = Vec::new();
    for f in files {
        match check_file(&f) {
            Ok(p) if profiles.iter().any(|q| q.id == p.id) => problems.push(Problem { path: f, reason: format!("another profile already uses the id {:?}", p.id) }),
            Ok(p) => profiles.push(p),
            Err(reason) => problems.push(Problem { path: f, reason }),
        }
    }
    for t in EMBEDDED {
        if let Some(p) = json::parse(t).ok().and_then(|v| Profile::from_json(&v, "built-in", None).ok()) {
            if !profiles.iter().any(|q| q.id == p.id) {
                profiles.push(p);
            }
        }
    }
    *cache = Some((key, profiles.clone(), problems.clone()));
    (profiles, problems)
}

pub fn all() -> Vec<Profile> {
    load().0
}

pub fn by_id(id: &str) -> Option<Profile> {
    all().into_iter().find(|p| p.id == id)
}

/// The profile a save set belongs to, by title id, package, or (for loose
/// files) the payloads it holds. Your profiles are asked first.
pub fn match_set(set: &SaveSet) -> Option<Profile> {
    let profiles = all();
    if let Some(p) = profiles.iter().find(|p| p.knows(set)) {
        return Some(p.clone());
    }
    let rage = set.slots.iter().any(|s| s.meta.get("payloads").is_some());
    if rage {
        return profiles.into_iter().find(|p| p.payloads.as_deref() == Some("rage"));
    }
    None
}

/// What naming a game in the window sends.
#[derive(Clone, Debug, Default)]
pub struct Naming {
    pub name: String,
    pub ps_title_id: Option<String>,
    pub xbox_title_id: Option<String>,
    pub package: Option<String>,
}

fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
        if s.len() >= 40 {
            break;
        }
    }
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() {
        format!("game-{}", crate::util::hex(&crate::util::random_bytes(3)))
    } else {
        s
    }
}

/// Names a game: adds its ids to your profile of that name, or starts one.
/// Naming the PlayStation copy and the Xbox copy of a game with one name
/// joins their ids in one profile, so each copy knows the other's title id.
pub fn name_game(n: &Naming) -> Result<Profile> {
    let name = n.name.trim();
    if name.is_empty() || !plain_text(name, 100) {
        return Err(sb(Code::INVALID_ARGUMENT, "a game name is 1-100 characters of plain text"));
    }
    let ps = n.ps_title_id.as_deref().map(str::to_ascii_uppercase).filter(|t| valid_ps_title(t));
    let xbox = n.xbox_title_id.as_deref().map(str::to_ascii_uppercase).filter(|t| valid_xbox_title(t));
    let package = n.package.as_deref().map(|p| p.split('!').next().unwrap_or(p).to_string()).filter(|p| valid_package(p));
    if ps.is_none() && xbox.is_none() && package.is_none() {
        return Err(sb(Code::INVALID_ARGUMENT, "this save has no title id or package to name"));
    }
    let (profiles, _) = load();
    let existing = profiles.iter().find(|p| p.source == "yours" && p.name.eq_ignore_ascii_case(name)).cloned();
    // An existing profile of that name (in any letter case) keeps its own
    // spelling and gains the ids.
    let (path, mut v) = match existing {
        Some(p) => (p.path.clone().unwrap_or_else(|| user_dir().join(format!("{}.json", p.id))), p.raw.clone()),
        None => {
            let mut id = slug(name);
            while profiles.iter().any(|p| p.id == id) || user_dir().join(format!("{id}.json")).exists() {
                id = format!("{}-{}", slug(name), crate::util::hex(&crate::util::random_bytes(2)));
            }
            (user_dir().join(format!("{id}.json")), Value::obj().with("id", id.as_str()).with("name", name))
        }
    };
    if let Some(t) = &ps {
        let mut ids: Vec<Value> = v.pointer("ps/title_ids").and_then(Value::as_arr).cloned().unwrap_or_default();
        if !ids.iter().any(|x| x.as_str().map(|x| x.eq_ignore_ascii_case(t)).unwrap_or(false)) {
            ids.push(Value::from(t.as_str()));
        }
        let mut psv = v.get("ps").cloned().filter(|x| x.as_obj().is_some()).unwrap_or_else(Value::obj);
        psv.set("title_ids", Value::Arr(ids));
        v.set("ps", psv);
    }
    if xbox.is_some() || package.is_some() {
        let mut xb = v.get("xbox").cloned().filter(|x| x.as_obj().is_some()).unwrap_or_else(Value::obj);
        if let Some(t) = &xbox {
            xb.set("title_id", t.as_str());
        }
        if let Some(p) = &package {
            xb.set("package", p.as_str());
        }
        v.set("xbox", xb);
    }
    // Check it as the loader will before it lands on disk.
    let stem = path.file_stem().and_then(|s| s.to_str()).map(str::to_ascii_lowercase);
    Profile::from_json(&v, "yours", stem.as_deref()).map_err(|e| sb(Code::INVALID_ARGUMENT, e))?;
    crate::util::write_atomic(&path, v.to_string_pretty().as_bytes()).map_err(|e| SbError::io(e, &path))?;
    check_file(&path).map_err(|e| sb(Code::PROFILE_INVALID, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_profiles_parse_and_match() {
        let g = Profile::from_json(&json::parse(EMBEDDED[0]).unwrap(), "built-in", None).unwrap();
        assert_eq!(g.id, "gta6");
        assert_eq!(g.xbox_title_id.as_deref(), Some("7952987A"));
        assert_eq!(g.mapping_status, "unverified");
        let mut set = SaveSet::new("t", crate::model::Platform::Pc);
        set.title.xbox_title_id = Some("7952987a".into());
        assert!(g.knows(&set));
        set.title.xbox_title_id = Some("00000000".into());
        assert!(!g.knows(&set));
    }

    #[test]
    fn user_profiles_are_checked_field_by_field() {
        let ok = json::parse(r#"{"id":"drift","name":"Driftwood Odyssey","ps":{"title_ids":["ppsa77821"]},"xbox":{"title_id":"4d7f0d1e"},
            "fields":[{"file":"progress*.sav","at":0,"type":"str","size":4,"name":"magic"},{"file":"progress.sav","at":8,"type":"u32","name":"chapter"}]}"#)
        .unwrap();
        let p = Profile::from_json(&ok, "yours", None).unwrap();
        assert_eq!(p.ps_title_ids, vec!["PPSA77821"]);
        assert_eq!(p.xbox_title_id.as_deref(), Some("4D7F0D1E"));
        assert_eq!(p.fields[1].size, 4);
        assert!(p.fields[0].applies_to("SAVEDATA00/progress.sav") && p.fields[0].applies_to("progress-2.sav") && !p.fields[0].applies_to("journal.dat"));
        for (bad, why) in [
            (r#"[]"#, "object"),
            (r#"{"id":"Bad Id","name":"x","ps":{"title_ids":["PPSA00001"]}}"#, "id"),
            (r#"{"id":"x","name":"","ps":{"title_ids":["PPSA00001"]}}"#, "name"),
            (r#"{"id":"x","name":"x"}"#, "at least one"),
            (r#"{"id":"x","name":"x","xbox":{"title_id":"12345"}}"#, "8 hex"),
            (r#"{"id":"x","name":"x","ps":{"title_ids":["PPSA1"]}}"#, "title ids"),
            (r#"{"id":"x","name":"x","payloads":"rage","ps":{"title_ids":["PPSA00001"]}}"#, "reserved"),
            (r#"{"id":"x","name":"x","ps":{"title_ids":["PPSA00001"]},"targets":["nope"]}"#, "layout ids"),
            (r#"{"id":"x","name":"x","ps":{"title_ids":["PPSA00001"]},"cross_platform":{"status":"sure"}}"#, "confirmed"),
            (r#"{"id":"x","name":"x","ps":{"title_ids":["PPSA00001"]},"fields":[{"file":"a","at":0,"type":"blob","name":"n"}]}"#, "type"),
            (r#"{"id":"x","name":"x","ps":{"title_ids":["PPSA00001"]},"fields":[{"file":"a","at":0,"size":99999,"name":"n"}]}"#, "4096"),
        ] {
            let e = Profile::from_json(&json::parse(bad).unwrap(), "yours", None).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    #[test]
    fn globs() {
        assert!(glob("*.sav", "slot1.sav"));
        assert!(glob("slot?.sav", "slot1.sav"));
        assert!(!glob("slot?.sav", "slot10.sav"));
        assert!(glob("*", ""));
        assert!(!glob("a*b", "acd"));
    }
}
