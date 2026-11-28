//! The app's settings, kept in `%LOCALAPPDATA%\SaveBridge\settings.json`.

use std::path::PathBuf;

use savebridge_core::json::{self, Value};
use savebridge_core::util::{savebridge_home, write_atomic};

#[derive(Clone, Debug)]
pub struct Settings {
    pub language: String,
    /// Folders the library scans (exports from consoles, USB drives...).
    pub watch_folders: Vec<String>,
    /// Folders converted AnyPS5 games run in (each holds `_sd`).
    pub anyps5_games: Vec<String>,
    pub scan_depth: usize,
    pub theme: String,
    /// The window's own layout (pane widths, sort order...), kept as the
    /// window sent it; at most 16 KB.
    pub ui: Value,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { language: "en".into(), watch_folders: Vec::new(), anyps5_games: Vec::new(), scan_depth: 3, theme: "dark".into(), ui: Value::obj() }
    }
}

pub fn path() -> PathBuf {
    savebridge_home().join("settings.json")
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_arr).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

impl Settings {
    pub fn load() -> Settings {
        let Ok(text) = std::fs::read_to_string(path()) else { return Settings::default() };
        let Ok(v) = json::parse(&text) else { return Settings::default() };
        Settings::from_json(&v)
    }

    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        Settings {
            language: v.get("language").and_then(Value::as_str).filter(|l| matches!(*l, "en" | "es" | "hu")).unwrap_or(&d.language).to_string(),
            watch_folders: strings(v.get("watch_folders")),
            anyps5_games: strings(v.get("anyps5_games")),
            scan_depth: v.get("scan_depth").and_then(Value::as_u64).map(|n| n.clamp(1, 6) as usize).unwrap_or(d.scan_depth),
            theme: v.get("theme").and_then(Value::as_str).filter(|t| matches!(*t, "system" | "dark" | "light")).unwrap_or(&d.theme).to_string(),
            ui: v.get("ui").filter(|u| u.as_obj().is_some() && u.to_string_compact().len() <= 16 * 1024).cloned().unwrap_or(d.ui),
        }
    }

    pub fn to_json(&self) -> Value {
        Value::obj()
            .with("language", self.language.as_str())
            .with("watch_folders", self.watch_folders.clone())
            .with("anyps5_games", self.anyps5_games.clone())
            .with("scan_depth", self.scan_depth)
            .with("theme", self.theme.as_str())
            .with("ui", self.ui.clone())
    }

    pub fn save(&self) -> std::io::Result<()> {
        write_atomic(&path(), self.to_json().to_string_pretty().as_bytes())
    }
}
