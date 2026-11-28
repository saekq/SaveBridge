//! The few things that talk to the desktop: opening the app window, the
//! native folder picker, revealing a folder, and protecting remembered keys
//! with the Windows user's DPAPI. All of it goes through programs Windows
//! ships (Edge, PowerShell, Explorer), so there is no unsafe code here.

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
        let _ = Command::new("open").arg(url).spawn();
        "default browser".into()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        "default browser".into()
    }
}

/// Runs a PowerShell script (Windows PowerShell 5.1, STA), passing text in
/// through stdin; returns stdout.
#[cfg(windows)]
fn powershell(script: &str, input: &str) -> Option<String> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-ExecutionPolicy", "Bypass", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(input.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The native "choose a folder" dialog; `None` if cancelled or unavailable.
pub fn pick_folder(title: &str) -> Option<Option<PathBuf>> {
    #[cfg(windows)]
    {
        let script = "Add-Type -AssemblyName System.Windows.Forms; \
            $t = [Console]::In.ReadToEnd(); \
            $owner = New-Object System.Windows.Forms.Form -Property @{TopMost=$true; ShowInTaskbar=$false}; \
            $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = $t; $d.ShowNewFolderButton = $true; \
            if ($d.ShowDialog($owner) -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.Write($d.SelectedPath) }";
        let out = powershell(script, title)?;
        Some(if out.is_empty() { None } else { Some(PathBuf::from(out)) })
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

/// Protects text for the current Windows user (DPAPI, CurrentUser scope).
pub fn protect(plain: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let script = "Add-Type -AssemblyName System.Security; $t = [Console]::In.ReadToEnd(); \
            $b = [Text.Encoding]::UTF8.GetBytes($t); \
            $p = [Security.Cryptography.ProtectedData]::Protect($b, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser); \
            [Console]::Out.Write([Convert]::ToBase64String($p))";
        powershell(script, plain)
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
        let script = "Add-Type -AssemblyName System.Security; $t = [Console]::In.ReadToEnd().Trim(); \
            $p = [Convert]::FromBase64String($t); \
            $b = [Security.Cryptography.ProtectedData]::Unprotect($p, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser); \
            [Console]::Out.Write([Text.Encoding]::UTF8.GetString($b))";
        powershell(script, blob_b64)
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
