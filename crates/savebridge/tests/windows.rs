//! Windows only: the folder dialog's plumbing and DPAPI, called directly
//! since 0.2.0 instead of through PowerShell.
#![cfg(windows)]

#[test]
fn folder_dialog_plumbing_works_without_showing_it() {
    savebridge_app::win::dialog_self_test().unwrap();
}

#[test]
fn dpapi_round_trip() {
    let blob = savebridge_app::launch::protect("{\"keys\": \"for this user only\"}").expect("protect");
    assert!(!blob.contains("for this user"), "encrypted");
    assert_eq!(savebridge_app::launch::unprotect(&blob).as_deref(), Some("{\"keys\": \"for this user only\"}"));
    assert!(savebridge_app::launch::unprotect("bm90IGEgYmxvYg==").is_none(), "not DPAPI");
}

/// keys.dpapi files written by 0.1.0 (PowerShell, .NET ProtectedData) still open.
#[test]
fn keys_remembered_by_0_1_0_still_open() {
    let script = "Add-Type -AssemblyName System.Security; \
        $b = [Text.Encoding]::UTF8.GetBytes('remembered by 0.1.0'); \
        $p = [Security.Cryptography.ProtectedData]::Protect($b, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser); \
        [Console]::Out.Write([Convert]::ToBase64String($p))";
    let out = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", script]).output().expect("powershell");
    let b64 = String::from_utf8(out.stdout).unwrap();
    assert_eq!(savebridge_app::launch::unprotect(b64.trim()).as_deref(), Some("remembered by 0.1.0"));
}
