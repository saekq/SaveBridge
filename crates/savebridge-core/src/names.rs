//! File-name encodings of the compatibility layers, each mirroring the
//! layer's own source (see the module docs of `formats::*` for where).
//! A save written with the wrong spelling is a save the game never sees, so
//! these are tested against the layers' own examples and round trips.

/// 64-bit FNV-1a, as ScarlettPort / VIctory / Leonida (D3D12) hash container names.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
    }
    h
}

fn pct(out: &mut String, b: u8) {
    const D: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(D[(b >> 4) as usize] as char);
    out.push(D[(b & 15) as usize] as char);
}

fn unhex_digit_upper(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn unhex_digit_any(c: u8) -> Option<u8> {
    match c {
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => unhex_digit_upper(c),
    }
}

// ---------------------------------------------------------------- ScarlettPort / VIctory / Leonida D3D12

/// `file_name`: letters, digits, `-` and `_` stay, every other byte is `%XX`.
/// The result never contains a dot.
pub fn versioned_file_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
            out.push(b as char);
        } else {
            pct(&mut out, b);
        }
    }
    out
}

/// Inverse of [`versioned_file_name`]; `None` for names it could not make
/// (anything with a dot, bad escapes).
pub fn versioned_decode(file: &str) -> Option<String> {
    if file.contains('.') {
        return None;
    }
    let b = file.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hi = unhex_digit_any(*b.get(i + 1)?)?;
            let lo = unhex_digit_any(*b.get(i + 2)?)?;
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Readable part of a container folder name, at most.
pub const VERSIONED_READABLE: usize = 100;

/// A container's folder: its safe name cut to 100 characters, `~`, and the
/// 64-bit FNV-1a of the exact name in lower-case hex.
pub fn versioned_container_dir(name: &str) -> String {
    let mut readable = versioned_file_name(name);
    readable.truncate(VERSIONED_READABLE); // ASCII only, so a char boundary
    format!("{readable}~{:016x}", fnv1a64(name.as_bytes()))
}

// ---------------------------------------------------------------- XCL (ScarlettPort's second runtime)

/// `enc`: letters, digits, `.`, `_`, `-` and space stay; then a Windows
/// device name or an all-dots name gets its first character escaped, and a
/// trailing dot or space is escaped.
pub fn xcl_enc(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"._- ".contains(&b) {
            out.push(b as char);
        } else {
            pct(&mut out, b);
        }
    }
    let base = name.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
    let device = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT")) && base.as_bytes()[3].is_ascii_digit());
    if !name.is_empty() && (device || name.bytes().all(|b| b == b'.')) {
        let mut first = String::new();
        pct(&mut first, name.as_bytes()[0]);
        out.replace_range(..1, &first);
    }
    if out.ends_with('.') || out.ends_with(' ') {
        let last = out.pop().unwrap();
        pct(&mut out, last as u8);
    }
    out
}

/// XCL's `dec`: `%XX` where it parses, anything else literally.
pub fn xcl_dec(file: &str) -> String {
    let b = file.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (unhex_digit_any(b[i + 1]), unhex_digit_any(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Temporary files XCL writes beside blobs; never a blob.
pub const XCL_TMP_PREFIX: &str = "~xcltmp.";

// ---------------------------------------------------------------- Leonida recompiled runtime (gta6rt)

/// `encode_name`: letters, digits, `_`, `-` stay, `.` stays except as the
/// first character, every other UTF-8 byte is `%XX`.
pub fn gta6rt_encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        let keep = b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || (b == b'.' && !out.is_empty());
        if keep {
            out.push(b as char);
        } else {
            pct(&mut out, b);
        }
    }
    out
}

/// `decode_name`: `None` for any file name `gta6rt_encode` could not have
/// produced (`.display`, `name~` temporaries, strays, lower-case escapes).
pub fn gta6rt_decode(encoded: &str) -> Option<String> {
    if encoded.is_empty() || encoded.starts_with('.') || encoded.ends_with('~') {
        return None;
    }
    let b = encoded.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        if i + 2 >= b.len() {
            return None;
        }
        let hi = unhex_digit_upper(b[i + 1])?;
        let lo = unhex_digit_upper(b[i + 2])?;
        out.push(hi << 4 | lo);
        i += 3;
    }
    let s = String::from_utf8(out).ok()?;
    (gta6rt_encode(&s) == encoded).then_some(s)
}

// ---------------------------------------------------------------- shared rules

/// XGameSaveCreateContainer's documented rule, as the layers check it: at
/// most 256 characters; a path part (up to the last `/`) of `[A-Za-z0-9_/]`,
/// then a non-empty file part of `[A-Za-z0-9_.-]` that neither ends in `.`
/// nor holds `..`.
pub fn valid_container_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 256 {
        return false;
    }
    let (path, file) = match name.rfind('/') {
        Some(i) => (&name[..i + 1], &name[i + 1..]),
        None => ("", name),
    };
    path.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'/')
        && !file.is_empty()
        && !file.ends_with('.')
        && !file.contains("..")
        && file.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// `CON`, `nul.txt`, `COM1`, `LPT¹`, `CONIN$`...: names Windows opens as a
/// device, with or without an extension.
fn windows_device_base(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end_matches(' ').to_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$") {
        return true;
    }
    match base.strip_prefix("COM").or_else(|| base.strip_prefix("LPT")) {
        Some(rest) => matches!(rest, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}"),
        None => false,
    }
}

/// Why Windows would refuse, rename or misread `name` as one file or folder
/// name; `None` when it is fine there.
pub fn windows_name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() || name == "." || name == ".." {
        return Some("it is empty or a dot name");
    }
    if windows_device_base(name) {
        return Some("Windows reserves it for a device (CON, NUL, COM1...)");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Some("Windows drops a trailing dot or space, so it would become another name");
    }
    if name.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\') || (c as u32) < 32) {
        return Some("it holds a character Windows does not allow in names");
    }
    if name.encode_utf16().count() > 255 {
        return Some("it is longer than the 255 characters Windows allows in one name");
    }
    None
}

/// Windows refuses or rewrites these as file names.
pub fn windows_reserved(name: &str) -> bool {
    windows_name_problem(name).is_some()
}

/// The file a `/`-separated relative name lands on in a Windows folder:
/// case folded, so two names with one key are one file there.
pub fn windows_key(rel: &str) -> String {
    rel.split(['/', '\\']).map(|p| p.trim_end_matches(['.', ' ']).to_lowercase()).collect::<Vec<_>>().join("/")
}

/// Checks the relative file names of one save folder the way Windows sees
/// them: every part a valid name, no two names on one file, and no name
/// used both as a file and as a folder. The error names the culprit.
pub fn check_windows_paths<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<(), (crate::error::Code, String)> {
    use crate::error::Code;
    let mut files: std::collections::HashMap<String, &'a str> = std::collections::HashMap::new();
    let mut dirs: std::collections::HashMap<String, &'a str> = std::collections::HashMap::new();
    for name in names {
        for part in name.split(['/', '\\']) {
            if let Some(why) = windows_name_problem(part) {
                return Err((Code::BLOB_NAME_INVALID, format!("file name {name:?}: {why}")));
            }
        }
        let key = windows_key(name);
        if let Some(other) = files.insert(key.clone(), name) {
            return Err((Code::NAME_COLLISION, format!("{other:?} and {name:?} would be the same file on Windows")));
        }
        let mut prefix = String::new();
        for part in key.split('/').collect::<Vec<_>>().iter().rev().skip(1).rev() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            dirs.entry(prefix.clone()).or_insert(name);
        }
    }
    for (key, name) in &files {
        if let Some(other) = dirs.get(key) {
            return Err((Code::NAME_COLLISION, format!("{name:?} is a file, but {other:?} needs a folder of that name")));
        }
    }
    Ok(())
}

/// A name made safe as one Windows file name component, reversibly
/// (`%XX` for anything risky); used by the loose-files layout. Callers
/// reject empty names first.
pub fn portable_file_name(name: &str) -> String {
    let device = windows_device_base(name);
    let mut out = String::with_capacity(name.len());
    for (i, &b) in name.as_bytes().iter().enumerate() {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b' ' | b'(' | b')' | b'[' | b']' | b'+' | b',' | b'@');
        let force = i == 0 && (b == b'.' || b == b' ' || device);
        if safe && !force {
            out.push(b as char);
        } else {
            pct(&mut out, b);
        }
    }
    if out.ends_with('.') || out.ends_with(' ') {
        let last = out.pop().unwrap();
        pct(&mut out, last as u8);
    }
    out
}

pub fn portable_decode(file: &str) -> String {
    xcl_dec(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_reference_values() {
        // Published FNV-1a 64 test values.
        assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
        assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x85944171f73967e8);
    }

    #[test]
    fn versioned_names() {
        assert_eq!(versioned_file_name("SLOT0"), "SLOT0");
        assert_eq!(versioned_file_name("a/b.c"), "a%2Fb%2Ec");
        assert_eq!(versioned_decode("a%2Fb%2Ec").as_deref(), Some("a/b.c"));
        assert_eq!(versioned_decode("has.dot"), None);
        let long = "x".repeat(150);
        let dir = versioned_container_dir(&long);
        assert_eq!(dir.len(), 100 + 1 + 16);
        assert!(dir.starts_with(&"x".repeat(100)));
        // case-different names get different folders
        assert_ne!(versioned_container_dir("Save"), versioned_container_dir("save"));
        assert_eq!(versioned_container_dir("SLOT0"), format!("SLOT0~{:016x}", fnv1a64(b"SLOT0")));
    }

    #[test]
    fn xcl_names() {
        assert_eq!(xcl_enc("save 1.dat"), "save 1.dat");
        assert_eq!(xcl_enc("a/b"), "a%2Fb");
        assert_eq!(xcl_enc("CON"), "%43ON");
        assert_eq!(xcl_enc("com1.txt"), "%63om1.txt");
        assert_eq!(xcl_enc(".."), "%2E%2E");
        assert_eq!(xcl_enc("x."), "x%2E");
        assert_eq!(xcl_enc("x "), "x%20");
        assert_eq!(xcl_enc("~tmp"), "%7Etmp");
        for n in ["CON", "a/b", "..", "x.", "plain", "ünï", "LPT9.log"] {
            assert_eq!(xcl_dec(&xcl_enc(n)), n);
        }
    }

    #[test]
    fn gta6rt_names() {
        assert_eq!(gta6rt_encode("SLOT0"), "SLOT0");
        assert_eq!(gta6rt_encode(".hidden"), "%2Ehidden");
        assert_eq!(gta6rt_encode("a.b"), "a.b");
        assert_eq!(gta6rt_encode("a b/c"), "a%20b%2Fc");
        assert_eq!(gta6rt_decode("a%20b%2Fc").as_deref(), Some("a b/c"));
        assert_eq!(gta6rt_decode(".display"), None);
        assert_eq!(gta6rt_decode("blob~"), None);
        assert_eq!(gta6rt_decode("a%2fb"), None); // lower-case escape: not ours
        assert_eq!(gta6rt_decode("%41"), None); // 'A' would be written plainly
    }

    #[test]
    fn container_rule() {
        for ok in ["SLOT0", "profile/settings", "a_b/c.d-e", "x"] {
            assert!(valid_container_name(ok), "{ok}");
        }
        for bad in ["", "a b", "a.", "a..b", "a/", "a-b/c", "a/b c", &"x".repeat(257)] {
            assert!(!valid_container_name(bad), "{bad}");
        }
    }

    #[test]
    fn portable_names_are_windows_safe() {
        for n in ["CON", "aux.txt", "a:b", "x.", ".hidden", "a/b", "ok name (1).bin", "tab\tname", "é.", " lead", "%41"] {
            let f = portable_file_name(n);
            assert!(!windows_reserved(&f) && !f.contains('/') && !f.is_empty() && !f.starts_with('.'), "{n:?} -> {f:?}");
            assert_eq!(portable_decode(&f), n, "{n:?} -> {f:?}");
        }
    }
}
