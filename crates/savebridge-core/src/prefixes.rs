//! Windows game prefixes on Linux, the Steam Deck and macOS.
//!
//! Proton (Steam), Wine, Lutris, Heroic, Bottles, CrossOver and Whisky give
//! each Windows game a `drive_c` of its own, and a compatibility layer
//! running there keeps its saves in that prefix's `AppData\Local`, not in
//! the Linux or Mac home folder. SaveBridge looks in every prefix it finds
//! the way it looks in `%LOCALAPPDATA%` on Windows. Only folder names and
//! two small Steam text files are read; nothing in a prefix is changed.

use std::path::{Path, PathBuf};

use crate::util::read_dir_sorted;

/// One prefix's `AppData\Local`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefix {
    /// "Proton", "Wine", "Lutris", "Heroic", "Bottles", "CrossOver" or "Whisky".
    pub kind: &'static str,
    /// The game or bottle, when the prefix says ("Driftwood Odyssey", "app 1234560").
    pub label: String,
    pub local_app_data: PathBuf,
}

impl Prefix {
    /// "Proton: Driftwood Odyssey".
    pub fn describe(&self) -> String {
        format!("{}: {}", self.kind, self.label)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Mac,
}

/// At most this many prefixes are looked at (a Steam library can hold
/// hundreds of Proton prefixes; each costs a few folder lookups).
const MAX_PREFIXES: usize = 400;
/// Steam's text files are small; anything larger is not read.
const MAX_TEXT: u64 = 1 << 20;

/// The prefixes on this computer (none on Windows, where saves are in the
/// real `%LOCALAPPDATA%`).
pub fn discover() -> Vec<Prefix> {
    if cfg!(windows) {
        return Vec::new();
    }
    let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from) else { return Vec::new() };
    let os = if cfg!(target_os = "macos") { Os::Mac } else { Os::Linux };
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os("WINEPREFIX").filter(|v| !v.is_empty()) {
        add_prefix(&mut out, "Wine", "WINEPREFIX", &PathBuf::from(p));
    }
    for p in discover_in(&home, os) {
        if !out.iter().any(|q| q.local_app_data == p.local_app_data) {
            out.push(p);
        }
    }
    out
}

/// The prefixes under a home folder, laid out as on `os`.
pub fn discover_in(home: &Path, os: Os) -> Vec<Prefix> {
    let mut out = Vec::new();
    match os {
        Os::Linux => {
            for lib in steam_libraries(home) {
                for e in read_dir_sorted(&lib.join("steamapps").join("compatdata")).unwrap_or_default() {
                    let appid = e.file_name().to_string_lossy().into_owned();
                    if appid.is_empty() || !appid.bytes().all(|b| b.is_ascii_digit()) {
                        continue;
                    }
                    let label = steam_app_name(&lib, &appid).unwrap_or_else(|| format!("app {appid}"));
                    add_prefix(&mut out, "Proton", &label, &e.path().join("pfx"));
                }
            }
            add_prefix(&mut out, "Wine", "default prefix", &home.join(".wine"));
            let games = home.join("Games");
            for (kind, dir) in [
                ("Heroic", games.join("Heroic").join("Prefixes").join("default")),
                ("Heroic", games.join("Heroic").join("Prefixes")),
                ("Lutris", games.clone()),
                ("Bottles", home.join(".local/share/bottles/bottles")),
                ("Bottles", home.join(".var/app/com.usebottles.bottles/data/bottles/bottles")),
            ] {
                for e in read_dir_sorted(&dir).unwrap_or_default() {
                    add_prefix(&mut out, kind, &e.file_name().to_string_lossy(), &e.path());
                }
            }
        }
        Os::Mac => {
            for e in read_dir_sorted(&home.join("Library/Application Support/CrossOver/Bottles")).unwrap_or_default() {
                add_prefix(&mut out, "CrossOver", &e.file_name().to_string_lossy(), &e.path());
            }
            for e in read_dir_sorted(&home.join("Library/Containers/com.isaacmarovitz.Whisky/Bottles")).unwrap_or_default() {
                let label = whisky_name(&e.path()).unwrap_or_else(|| e.file_name().to_string_lossy().into_owned());
                add_prefix(&mut out, "Whisky", &label, &e.path());
            }
            add_prefix(&mut out, "Wine", "default prefix", &home.join(".wine"));
        }
    }
    out
}

/// Adds `prefix/drive_c/users/<user>/AppData/Local` for each user but Public.
fn add_prefix(out: &mut Vec<Prefix>, kind: &'static str, label: &str, prefix: &Path) {
    for u in read_dir_sorted(&prefix.join("drive_c").join("users")).unwrap_or_default() {
        if out.len() >= MAX_PREFIXES {
            return;
        }
        if u.file_name().to_string_lossy().eq_ignore_ascii_case("public") {
            continue;
        }
        let lad = u.path().join("AppData").join("Local");
        if lad.is_dir() && !out.iter().any(|p| p.local_app_data == lad) {
            out.push(Prefix { kind, label: label.to_string(), local_app_data: lad });
        }
    }
}

fn read_small(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    if !m.is_file() || m.len() > MAX_TEXT {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

/// Steam's own folder and every library folder it lists, each once (two
/// spellings of one folder, such as `~/.steam/steam` and the folder that
/// link points to, count once; the first spelling is kept).
fn steam_libraries(home: &Path) -> Vec<PathBuf> {
    let mut libs: Vec<(PathBuf, PathBuf)> = Vec::new();
    let add = |p: PathBuf, libs: &mut Vec<(PathBuf, PathBuf)>| {
        if p.join("steamapps").is_dir() {
            let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if !libs.iter().any(|(k, _)| *k == key) {
                libs.push((key, p));
            }
        }
    };
    for root in [home.join(".steam/steam"), home.join(".local/share/Steam"), home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam")] {
        if !root.join("steamapps").is_dir() {
            continue;
        }
        add(root.clone(), &mut libs);
        if let Some(text) = read_small(&root.join("steamapps").join("libraryfolders.vdf")) {
            for p in vdf_values(&text, "path") {
                add(PathBuf::from(p), &mut libs);
            }
        }
    }
    libs.into_iter().map(|(_, p)| p).collect()
}

/// A game's name from its `appmanifest_<appid>.acf`.
fn steam_app_name(lib: &Path, appid: &str) -> Option<String> {
    let text = read_small(&lib.join("steamapps").join(format!("appmanifest_{appid}.acf")))?;
    vdf_values(&text, "name").into_iter().next().filter(|n| !n.trim().is_empty())
}

/// The values of `"key"  "value"` lines in Valve's text format.
pub fn vdf_values(text: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let quoted = quoted_strings(line.trim());
        if quoted.len() == 2 && quoted[0].eq_ignore_ascii_case(key) {
            out.push(quoted[1].clone());
        }
    }
    out
}

fn quoted_strings(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (&mut cur, c) {
            (None, '"') => cur = Some(String::new()),
            (None, _) => {}
            (Some(s), '\\') => {
                if let Some(n) = chars.next() {
                    s.push(n);
                }
            }
            (Some(_), '"') => out.push(cur.take().unwrap_or_default()),
            (Some(s), c) => s.push(c),
        }
    }
    out
}

/// A Whisky bottle's name from its `Metadata.plist`.
fn whisky_name(bottle: &Path) -> Option<String> {
    let text = read_small(&bottle.join("Metadata.plist"))?;
    let at = text.find("<key>name</key>")?;
    let rest = &text[at..];
    let start = rest.find("<string>")? + "<string>".len();
    let end = rest[start..].find("</string>")?;
    Some(rest[start..start + end].trim().to_string()).filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefix(at: &Path, user: &str) -> PathBuf {
        let lad = at.join("drive_c/users").join(user).join("AppData/Local");
        std::fs::create_dir_all(&lad).unwrap();
        std::fs::create_dir_all(at.join("drive_c/users/Public")).unwrap();
        lad
    }

    #[test]
    fn finds_proton_wine_and_bottles_on_linux() {
        let home = crate::util::test_dir("prefixes-linux");
        let steam = home.join(".local/share/Steam");
        let other_lib = home.join("ssd/SteamLibrary");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(other_lib.join("steamapps")).unwrap();
        std::fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            // Steam escapes backslashes (Windows paths) in its text files.
            format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
                steam.display().to_string().replace('\\', "\\\\"),
                other_lib.display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        std::fs::write(other_lib.join("steamapps/appmanifest_1234560.acf"), "\"AppState\"\n{\n\t\"appid\"\t\t\"1234560\"\n\t\"name\"\t\t\"Driftwood Odyssey\"\n}\n").unwrap();
        let proton = prefix(&other_lib.join("steamapps/compatdata/1234560/pfx"), "steamuser");
        let shortcut = prefix(&steam.join("steamapps/compatdata/3141592653/pfx"), "steamuser");
        std::fs::create_dir_all(steam.join("steamapps/compatdata/not-a-number/pfx/drive_c/users/steamuser/AppData/Local")).unwrap();
        let wine = prefix(&home.join(".wine"), "player");
        let lutris = prefix(&home.join("Games/some-game"), "player");
        let bottle = prefix(&home.join(".local/share/bottles/bottles/Gaming"), "player");
        std::fs::create_dir_all(home.join("Games/not-a-prefix")).unwrap();

        let found = discover_in(&home, Os::Linux);
        let by = |p: &Path| found.iter().find(|f| f.local_app_data == p).cloned();
        assert_eq!(by(&proton).unwrap().describe(), "Proton: Driftwood Odyssey");
        assert_eq!(by(&shortcut).unwrap().describe(), "Proton: app 3141592653");
        assert_eq!(by(&wine).unwrap().kind, "Wine");
        assert_eq!(by(&lutris).unwrap().describe(), "Lutris: some-game");
        assert_eq!(by(&bottle).unwrap().describe(), "Bottles: Gaming");
        assert_eq!(found.len(), 5, "{found:#?}");
        assert!(found.iter().all(|f| !f.local_app_data.to_string_lossy().contains("Public")));
        crate::util::remove_test_dir(&home);
    }

    #[test]
    fn finds_crossover_and_whisky_bottles_on_macos() {
        let home = crate::util::test_dir("prefixes-mac");
        let cx = prefix(&home.join("Library/Application Support/CrossOver/Bottles/Steam"), "crossover");
        let wb = home.join("Library/Containers/com.isaacmarovitz.Whisky/Bottles/5E1F");
        let wl = prefix(&wb, "crossover");
        std::fs::write(wb.join("Metadata.plist"), "<plist><dict><key>name</key><string>Games</string></dict></plist>").unwrap();
        let found = discover_in(&home, Os::Mac);
        assert_eq!(found.len(), 2, "{found:#?}");
        assert_eq!(found.iter().find(|f| f.local_app_data == cx).unwrap().describe(), "CrossOver: Steam");
        assert_eq!(found.iter().find(|f| f.local_app_data == wl).unwrap().describe(), "Whisky: Games");
        crate::util::remove_test_dir(&home);
    }

    #[test]
    fn vdf_values_read_quoted_pairs() {
        let t = "\"x\"\n{\n\t\"path\"\t\t\"/mnt/a \\\"b\\\"\"\n\t\"apps\"\n}\n";
        assert_eq!(vdf_values(t, "path"), vec!["/mnt/a \"b\"".to_string()]);
        assert!(vdf_values(t, "apps").is_empty());
    }
}
