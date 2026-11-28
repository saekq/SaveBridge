//! Game profiles: what is known about one title across platforms (title
//! ids, the payload recognizer, default container names), and how sure we
//! are. Profiles are data (`profiles/*.json`, embedded at build time).

use crate::json::{self, Value};
use crate::model::SaveSet;

const EMBEDDED: &[&str] = &[include_str!("../../../profiles/gta6.json")];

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
    pub cross_platform_status: String,
    pub cross_platform_note: String,
    pub raw: Value,
}

impl Profile {
    fn from_json(v: &Value) -> Option<Profile> {
        let s = |p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_string);
        Some(Profile {
            id: s("id")?,
            name: s("name").unwrap_or_default(),
            xbox_title_id: s("xbox/title_id").map(|t| t.to_ascii_uppercase()),
            ps_title_ids: v.pointer("ps/title_ids").and_then(Value::as_arr).map(|a| a.iter().filter_map(Value::as_str).map(str::to_ascii_uppercase).collect()).unwrap_or_default(),
            package: s("xbox/package"),
            payloads: s("payloads"),
            mapping_status: s("mapping/status").unwrap_or_else(|| "unverified".into()),
            container_from: s("mapping/container_from"),
            mapping_note: s("mapping/note").unwrap_or_default(),
            cross_platform_status: s("cross_platform/status").unwrap_or_else(|| "unverified".into()),
            cross_platform_note: s("cross_platform/note").unwrap_or_default(),
            raw: v.clone(),
        })
    }

    pub fn to_json(&self) -> Value {
        self.raw.clone()
    }
}

pub fn all() -> Vec<Profile> {
    EMBEDDED.iter().filter_map(|t| json::parse(t).ok()).filter_map(|v| Profile::from_json(&v)).collect()
}

pub fn by_id(id: &str) -> Option<Profile> {
    all().into_iter().find(|p| p.id == id)
}

/// The profile a save set belongs to, by title id, package, or (for loose
/// files) the payloads it holds.
pub fn match_set(set: &SaveSet) -> Option<Profile> {
    let profiles = all();
    let tid = |p: &Profile| {
        set.title.xbox_title_id.as_deref().map(|t| Some(t.to_ascii_uppercase()) == p.xbox_title_id).unwrap_or(false)
            || set.title.ps_title_id.as_deref().map(|t| p.ps_title_ids.iter().any(|x| x.eq_ignore_ascii_case(t))).unwrap_or(false)
            || match (&set.title.package, &p.package) {
                (Some(a), Some(b)) => a.to_ascii_lowercase().starts_with(&b.to_ascii_lowercase()),
                _ => false,
            }
    };
    if let Some(p) = profiles.iter().find(|p| tid(p)) {
        return Some(p.clone());
    }
    // payload fingerprints
    let rage = set.slots.iter().any(|s| s.meta.get("payloads").is_some());
    if rage {
        return profiles.into_iter().find(|p| p.payloads.as_deref() == Some("rage"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_profiles_parse_and_match() {
        let all = all();
        assert!(!all.is_empty());
        let g = by_id("gta6").unwrap();
        assert_eq!(g.xbox_title_id.as_deref(), Some("7952987A"));
        assert_eq!(g.mapping_status, "unverified");
        let mut set = SaveSet::new("t", crate::model::Platform::Pc);
        set.title.xbox_title_id = Some("7952987a".into());
        assert_eq!(match_set(&set).unwrap().id, "gta6");
        set.title.xbox_title_id = Some("00000000".into());
        assert!(match_set(&set).is_none());
    }
}
