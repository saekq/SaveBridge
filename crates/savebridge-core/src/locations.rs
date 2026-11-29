//! Finding saves: the places each layout keeps them on this PC, and a
//! bounded scan of any folder the user points at.

use std::path::{Path, PathBuf};

use crate::formats::{self, Detection, Format};
use crate::json::Value;
use crate::util::{local_app_data, read_dir_sorted};

#[derive(Clone, Debug)]
pub struct Found {
    pub detection: Detection,
    /// Where it was found from ("ScarlettPort data", "watched folder", ...).
    pub origin: String,
    /// Title id / package / slot, when the location says so.
    pub hint: Value,
}

impl Found {
    pub fn to_json(&self) -> Value {
        self.detection.to_json().with("origin", self.origin.as_str()).with("hint", self.hint.clone())
    }
}

fn push(out: &mut Vec<Found>, d: Option<Detection>, origin: &str, hint: Value) {
    if let Some(d) = d {
        if !out.iter().any(|f| f.detection.root == d.root && f.detection.format == d.format) {
            out.push(Found { detection: d, origin: origin.to_string(), hint });
        }
    }
}

/// Saves in every known location on this machine: `%LOCALAPPDATA%` (or its
/// stand-in on Linux and macOS), and the `AppData\Local` of every Proton,
/// Wine, CrossOver or similar prefix (see [`crate::prefixes`]).
pub fn scan_known() -> Vec<Found> {
    let mut out = Vec::new();
    for (pkg, store) in formats::wgs::discover_stores() {
        push(&mut out, formats::wgs::WGS.detect(&store), "Xbox app (Game Pass)", Value::obj().with("package", pkg));
    }
    let base = local_app_data();
    let env_dir = |var: &str| std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from);
    let scarlett = env_dir("SCARLETT_DATA_DIR").or_else(|| base.as_ref().map(|b| b.join("ScarlettPort").join("data")));
    let leonida = env_dir("LEONIDA_DATA_DIR").or_else(|| base.as_ref().map(|b| b.join("leonida").join("data")));
    scan_layers(&mut out, scarlett, base.as_ref().map(|b| b.join("victory").join("data")), leonida, formats::xcl::data_root(), formats::gta6rt::save_root(), "");
    for p in crate::prefixes::discover() {
        for f in scan_prefix(&p) {
            if !out.iter().any(|o| o.detection.root == f.detection.root && o.detection.format == f.detection.format) {
                out.push(f);
            }
        }
    }
    out
}

/// Saves in one Proton, Wine or CrossOver prefix.
pub fn scan_prefix(p: &crate::prefixes::Prefix) -> Vec<Found> {
    let mut out = Vec::new();
    let b = &p.local_app_data;
    let suffix = format!(" ({})", p.describe());
    for pkg in read_dir_sorted(&b.join("Packages")).unwrap_or_default() {
        for store in formats::wgs::stores_in(&pkg.path().join("SystemAppData").join("wgs")) {
            push(&mut out, formats::wgs::WGS.detect(&store), &format!("Xbox app (Game Pass){suffix}"), Value::obj().with("package", pkg.file_name().to_string_lossy().into_owned()));
        }
    }
    scan_layers(
        &mut out,
        Some(b.join("ScarlettPort").join("data")),
        Some(b.join("victory").join("data")),
        Some(b.join("leonida").join("data")),
        Some(b.join("XCL")),
        Some(b.join("Leonida").join("saves")),
        &suffix,
    );
    out
}

/// The compatibility layers' save folders under one `AppData\Local`.
fn scan_layers(out: &mut Vec<Found>, scarlett: Option<PathBuf>, victory: Option<PathBuf>, leonida: Option<PathBuf>, xcl: Option<PathBuf>, gta6rt: Option<PathBuf>, suffix: &str) {
    for (origin, data) in [("ScarlettPort", scarlett), ("VIctory", victory)] {
        let Some(data) = data else { continue };
        for (title, slot, saves) in formats::versioned::saves_roots_under(&data) {
            push(out, formats::versioned::SCARLETT.detect(&saves), &format!("{origin} data{suffix}"), Value::obj().with("title_id", title).with("slot", slot));
        }
    }
    if let Some(data) = leonida {
        for (title, slot, saves) in formats::versioned::saves_roots_under(&data) {
            push(out, formats::versioned::LEONIDA_D3D12.detect(&saves), &format!("Leonida D3D12 data{suffix}"), Value::obj().with("title_id", title).with("slot", slot));
        }
    }
    if let Some(root) = xcl {
        for (identity, gamesave) in formats::xcl::gamesave_roots_in(&root) {
            push(out, formats::xcl::XCL.detect(&gamesave), &format!("XCL data{suffix}"), Value::obj().with("package", identity));
        }
    }
    if let Some(root) = gta6rt {
        if root.join(formats::gta6rt::USER_DIR).is_dir() {
            push(out, formats::gta6rt::GTA6RT.detect(&root), &format!("Leonida gta6rt saves{suffix}"), Value::obj());
        }
    }
}

/// Saves at or under `path`, at most `depth` folders down; a recognized
/// save is not searched further. Visits at most `budget` folders.
pub fn scan_folder(path: &Path, depth: usize) -> Vec<Found> {
    let mut out = Vec::new();
    let mut budget = 3000usize;
    walk(path, depth, &mut out, &mut budget);
    out
}

fn walk(path: &Path, depth: usize, out: &mut Vec<Found>, budget: &mut usize) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    let found: Vec<Detection> = formats::detect(path).into_iter().filter(|d| d.confidence >= 70).collect();
    if let Some(best) = found.first() {
        // keep ties of different layouts (ambiguity is the user's to resolve)
        for d in found.iter().filter(|d| d.confidence + 3 >= best.confidence) {
            push(out, Some(d.clone()), "folder", Value::obj());
        }
        return;
    }
    if depth == 0 || !path.is_dir() {
        return;
    }
    for e in read_dir_sorted(path).unwrap_or_default() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() && !name.starts_with('.') && !matches!(name.as_str(), "node_modules" | "target" | "$RECYCLE.BIN" | "System Volume Information") {
            walk(&p, depth - 1, out, budget);
        } else if p.is_file() && depth > 0 {
            // single-file layouts (SBIF, PFS images)
            for d in formats::detect(&p).into_iter().filter(|d| d.confidence >= 90) {
                push(out, Some(d), "folder", Value::obj());
            }
        }
    }
}

/// Default target folders per writable layout, for the wizard.
pub fn default_targets() -> Value {
    let base = local_app_data();
    let mut v = Value::obj();
    if let Some(b) = &base {
        v.set("scarlett_data", b.join("ScarlettPort").join("data").display().to_string());
        v.set("leonida_saves", b.join("leonida").join("data").join(formats::versioned::GTA6_TITLE_ID).join("saves").display().to_string());
        v.set("gta6rt_saves", formats::gta6rt::save_root().map(|p| p.display().to_string()));
        v.set("xcl_data", formats::xcl::data_root().map(|p| p.display().to_string()));
        v.set("export", crate::util::savebridge_home().join("exports").display().to_string());
    }
    v
}
