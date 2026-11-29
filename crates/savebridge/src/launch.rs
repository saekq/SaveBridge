//! The few things that talk to the desktop: opening the app window, the
//! native folder picker, revealing a folder, and protecting remembered keys
//! with the Windows user's DPAPI. The window and Explorer are programs
//! Windows ships (Edge or Chrome, Explorer); the folder dialog and DPAPI are
//! called directly in `win.rs`. No PowerShell, no scripts.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Opens `url` in a chromeless app window (Edge or Chrome `--app`), else in
/// the default browser. Returns a description of what was used.
pub fn open_app_window(url: &str) -> String {
    #[cfg(windows)]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                let b = PathBuf::from(base);
                candidates.push(b.join("Microsoft").join("Edge").join("Application").join("msedge.exe"));
                candidates.push(b.join("Google").join("Chrome").join("Application").join("chrome.exe"));
            }
        }
        for exe in candidates.iter().filter(|p| p.is_file()) {
            let profile = savebridge_core::util::savebridge_home().join("window-profile");
            let ok = Command::new(exe)
                .arg(format!("--app={url}"))
                .arg("--window-size=1320,860")
                .arg(format!("--user-data-dir={}", profile.display()))
                .arg("--no-first-run")
                .arg("--no-default-browser-check")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok();
            if ok {
                return format!("app window ({})", exe.file_name().unwrap().to_string_lossy());
            }
        }
        let _ = Command::new("cmd").args(["/C", "start", "", url]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        "default browser".into()
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        "default browser".into()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        "default browser".into()
    }
}

/// The native "choose a folder" dialog: `None` when this system has none
/// (the window then uses its own folder browser), `Some(None)` when the
/// user cancelled.
pub fn pick_folder(title: &str) -> Option<Option<PathBuf>> {
    #[cfg(windows)]
    {
        match crate::win::pick_folder(title) {
            Ok(choice) => Some(choice),
            Err(e) => {
                crate::server::log(&format!("folder dialog: {e}; using the built-in folder browser"));
                None
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = title;
        None
    }
}

/// Opens Explorer (or the platform's file manager) at a folder, or with a file selected.
pub fn reveal(path: &Path) {
    #[cfg(windows)]
    {
        // Explorer splits its arguments at commas and does not read the
        // \\?\ prefix, so the path is passed quoted, as Explorer expects it
        // ("C:\My Saves,old\x.dat" would otherwise open another folder).
        use std::os::windows::process::CommandExt;
        let shown = path.display().to_string();
        let shown = shown.strip_prefix(r"\\?\").unwrap_or(&shown).to_string();
        if path.is_file() {
            let _ = Command::new("explorer").raw_arg(format!("/select,\"{shown}\"")).spawn();
        } else {
            let _ = Command::new("explorer").raw_arg(format!("\"{shown}\"")).spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = if path.is_file() { path.parent().unwrap_or(path) } else { path };
        let _ = Command::new("xdg-open").arg(dir).spawn();
    }
}

/// Whether keys can be remembered on this machine (Windows DPAPI).
pub fn can_protect() -> bool {
    cfg!(windows)
}

/// Protects text for the current Windows user (DPAPI, CurrentUser scope);
/// the result is base64 text, as `keys.dpapi` has always held.
pub fn protect(plain: &str) -> Option<String> {
    #[cfg(windows)]
    {
        crate::win::protect(plain.as_bytes()).map(|b| savebridge_core::util::base64(&b))
    }
    #[cfg(not(windows))]
    {
        let _ = plain;
        None
    }
}

pub fn unprotect(blob_b64: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let blob = savebridge_core::util::unbase64(blob_b64.trim())?;
        crate::win::unprotect(&blob).and_then(|b| String::from_utf8(b).ok())
    }
    #[cfg(not(windows))]
    {
        let _ = blob_b64;
        None
    }
}

/// Logical drives on Windows (`C:\`, `D:\`...), or `/` elsewhere.
pub fn roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        (b'A'..=b'Z').map(|d| PathBuf::from(format!("{}:\\", d as char))).filter(|p| p.is_dir()).collect()
    }
    #[cfg(not(windows))]
    {
        vec![PathBuf::from("/")]
    }
}
