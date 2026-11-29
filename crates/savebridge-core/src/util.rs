//! Small shared helpers: hex, time, randomness, files.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ------------------------------------------------------------------ hex

pub fn hex(bytes: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(D[(b >> 4) as usize] as char);
        s.push(D[(b & 15) as usize] as char);
    }
    s
}

pub fn hex_upper(bytes: &[u8]) -> String {
    hex(bytes).to_ascii_uppercase()
}

/// Parses hex, ignoring spaces, `:` and `-`, and an optional `0x` prefix.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    let digits: Vec<u8> = s.bytes().filter(|b| !matches!(b, b' ' | b':' | b'-' | b'\n' | b'\r' | b'\t')).collect();
    if digits.len() % 2 != 0 {
        return None;
    }
    let val = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    digits.chunks(2).map(|p| Some(val(p[0])? << 4 | val(p[1])?)).collect()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding (RFC 4648 section 4).
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Decodes standard base64; spaces and line breaks are ignored.
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits, mut pad) = (0u32, 0u32, 0usize);
    for ch in s.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if ch == b'=' {
            pad += 1;
            continue;
        }
        if pad > 0 {
            return None;
        }
        let v = B64.iter().position(|&x| x == ch)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (pad <= 2).then_some(out)
}

pub fn unhex_n<const N: usize>(s: &str) -> Option<[u8; N]> {
    unhex(s)?.try_into().ok()
}

// ------------------------------------------------------------------ time

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn now_unix_nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

/// 100 ns ticks between 1601-01-01 and 1970-01-01.
pub const FILETIME_UNIX_DIFF: i64 = 116_444_736_000_000_000;

pub fn unix_to_filetime(secs: i64) -> i64 {
    secs.saturating_mul(10_000_000).saturating_add(FILETIME_UNIX_DIFF)
}

pub fn filetime_to_unix(ft: i64) -> i64 {
    (ft - FILETIME_UNIX_DIFF).div_euclid(10_000_000)
}

pub fn now_filetime() -> i64 {
    let ns = now_unix_nanos() as i64;
    FILETIME_UNIX_DIFF + ns / 100
}

pub fn system_time_unix(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

pub fn unix_to_system_time(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` from unix seconds (UTC).
pub fn rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// `YYYYMMDD-HHMMSS` (UTC), sorts by time; used in folder names.
pub fn stamp(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Parses `YYYY-MM-DDTHH:MM:SS(.fff)?(Z|±HH:MM)?` to unix seconds.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b' ') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let oh = rest.get(1..3)?.parse::<i64>().ok()?;
            let om = rest.get(4..6)?.parse::<i64>().ok()?;
            sign * (oh * 3600 + om * 60)
        }
    };
    Some(days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + se - offset)
}

// Howard Hinnant's civil-date algorithms.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ------------------------------------------------------------------ randomness

/// Unpredictable bytes without an RNG crate: std's `RandomState` keys are
/// seeded from the OS generator, so SipHash outputs under them are
/// unpredictable to anyone who doesn't know those keys. Mixed with time and a
/// counter through SHA-256. Good for GUIDs and the UI session token; never
/// used to make key material.
pub fn random_bytes(n: usize) -> Vec<u8> {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut out = Vec::with_capacity(n + 32);
    while out.len() < n {
        let mut h = crate::crypto::Sha256::new();
        for _ in 0..4 {
            let mut s = RandomState::new().build_hasher();
            s.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
            s.write_u128(now_unix_nanos());
            s.write_u32(std::process::id());
            h.update(&s.finish().to_le_bytes());
        }
        h.update(&now_unix_nanos().to_le_bytes());
        out.extend_from_slice(&h.finalize());
    }
    out.truncate(n);
    out
}

pub fn random_token() -> String {
    hex(&random_bytes(24))
}

// ------------------------------------------------------------------ GUIDs

/// A Windows GUID as its 16 on-disk bytes (`Data1..3` little-endian, then
/// `Data4` as is), which is how wgs stores them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    pub fn random() -> Guid {
        let mut b: [u8; 16] = random_bytes(16).try_into().unwrap();
        // RFC 4122 version 4 in the canonical (big-endian) reading:
        // byte 7 of the on-disk form is the high byte of Data3.
        b[7] = (b[7] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        Guid(b)
    }

    /// The canonical reading's 32 hex digits, upper case, no dashes: the
    /// folder and file names under a wgs store.
    pub fn to_hex_name(&self) -> String {
        let b = &self.0;
        let canon = [b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]];
        hex_upper(&canon)
    }

    /// `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}` form.
    pub fn to_braced(&self) -> String {
        let h = self.to_hex_name();
        format!("{{{}-{}-{}-{}-{}}}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
    }

    /// Parses 32 hex digits (dashes and braces allowed) in canonical order.
    pub fn parse(s: &str) -> Option<Guid> {
        let clean: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        if clean.len() != 32 || s.chars().any(|c| !(c.is_ascii_hexdigit() || "{}-".contains(c))) {
            return None;
        }
        let c = unhex(&clean)?;
        Some(Guid([c[3], c[2], c[1], c[0], c[5], c[4], c[7], c[6], c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15]]))
    }

    pub fn is_nil(&self) -> bool {
        self.0 == [0; 16]
    }
}

// ------------------------------------------------------------------ files

/// Writes `data` to a sibling temporary file, flushes it and renames it over
/// `path`, so readers see the old file or the new one, never a mix.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = parent.join(format!(".{name}.sbtmp-{}", hex(&random_bytes(4))));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        crate::progress::write_all(&mut f, data)?;
        f.sync_all()?;
        drop(f);
        rename_replace(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Writes a new file and flushes it to the drive before returning (for
/// files inside a staging folder that is renamed into place as a whole).
pub fn write_synced(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = std::fs::File::create(path)?;
    crate::progress::write_all(&mut f, data)?;
    f.sync_all()
}

/// Flushes a folder's entries (new names, renames) to the drive, so a power
/// cut right after a rename cannot bring back the old name. Windows does
/// this as part of the rename; elsewhere the folder itself is synced.
pub fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(f) = std::fs::File::open(dir) {
            let _ = f.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
}

/// `rename` that replaces an existing file, retrying briefly over the short
/// holds a virus scanner or the indexer takes on Windows.
pub fn rename_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut wait = 10u64;
    for attempt in 0.. {
        match std::fs::rename(from, to) {
            Ok(()) => {
                if let Some(parent) = to.parent() {
                    sync_dir(parent);
                }
                return Ok(());
            }
            Err(e) if attempt < 10 && is_transient(&e) => {
                std::thread::sleep(Duration::from_millis(wait));
                wait = (wait * 2).min(250);
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

fn is_transient(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

/// Copies a directory tree; returns (files, bytes).
pub fn copy_tree(from: &Path, to: &Path) -> std::io::Result<(u64, u64)> {
    std::fs::create_dir_all(to)?;
    let (mut files, mut bytes) = (0, 0);
    for entry in read_dir_sorted(from)? {
        let target = to.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() {
            let (f, b) = copy_tree(&entry.path(), &target)?;
            files += f;
            bytes += b;
        } else if ft.is_file() {
            bytes += std::fs::copy(entry.path(), &target)?;
            files += 1;
        }
    }
    Ok((files, bytes))
}

/// Directory entries sorted by name (stable output across platforms).
pub fn read_dir_sorted(dir: &Path) -> std::io::Result<Vec<std::fs::DirEntry>> {
    let mut v: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    v.sort_by_key(|e| e.file_name());
    Ok(v)
}

/// Every regular file under `dir`, as (relative path with `/`, absolute path),
/// sorted; symlinks are not followed.
pub fn walk_files(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    fn go(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
        for e in read_dir_sorted(dir)? {
            let ft = e.file_type()?;
            let p = e.path();
            if ft.is_dir() {
                go(base, &p, out)?;
            } else if ft.is_file() {
                let rel = p.strip_prefix(base).unwrap_or(&p);
                out.push((rel_string(rel), p));
            }
        }
        Ok(())
    }
    go(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// A relative path with `/` separators.
pub fn rel_string(p: &Path) -> String {
    p.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Joins a `/`-separated relative name onto `base`, refusing anything that
/// could leave it (absolute paths, `..`, drive prefixes, NUL).
pub fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.contains('\0') || rel.contains(':') || rel.starts_with('/') || rel.starts_with('\\') {
        return None;
    }
    let mut out = base.to_path_buf();
    for part in rel.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

pub fn dir_size(dir: &Path) -> u64 {
    walk_files(dir).map(|v| v.iter().filter_map(|(_, p)| p.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0)
}

/// Whether a file is a cloud placeholder (OneDrive "online-only" and the
/// like): its bytes are not on this PC, and reading it makes Windows
/// download it first, which fails while offline.
pub fn cloud_only(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        std::fs::symlink_metadata(p).map(|m| is_cloud_only_attributes(m.file_attributes())).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        false
    }
}

/// The attribute test behind [`cloud_only`]: OFFLINE, RECALL_ON_OPEN or
/// RECALL_ON_DATA_ACCESS.
pub fn is_cloud_only_attributes(attributes: u32) -> bool {
    const OFFLINE: u32 = 0x0000_1000;
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    attributes & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

pub fn file_mtime_unix(p: &Path) -> Option<i64> {
    p.metadata().ok()?.modified().ok().map(system_time_unix)
}

/// Human-readable byte count.
pub fn human_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

/// `%LOCALAPPDATA%` on Windows; elsewhere `$XDG_DATA_HOME` or `~/.local/share`.
pub fn local_app_data() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    if let Some(v) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share"))
}

/// SaveBridge's own data folder (backups, settings, logs).
pub fn savebridge_home() -> PathBuf {
    if let Some(v) = std::env::var_os("SAVEBRIDGE_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(v);
    }
    local_app_data().unwrap_or_else(std::env::temp_dir).join("SaveBridge")
}

// ------------------------------------------------------------------ test folders

/// A fresh, empty folder for a test: always under
/// `<temp>/savebridge-tests/<pid>-<name>`.
pub fn test_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join("savebridge-tests").join(format!("{}-{name}", std::process::id()));
    remove_test_dir(&d);
    std::fs::create_dir_all(&d).expect("create test folder");
    d
}

/// Removes a folder made by [`test_dir`], and refuses anything else, so a
/// test can never delete outside its own folder.
pub fn remove_test_dir(d: &Path) {
    let root = std::env::temp_dir().join("savebridge-tests");
    let ok = d.starts_with(&root) && d != root && d.components().count() > root.components().count();
    assert!(ok, "refusing to remove {} (not a test folder)", d.display());
    let _ = std::fs::remove_dir_all(d);
}

// ------------------------------------------------------------------ binary reading

/// Bounds-checked little-endian cursor over a byte slice.
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }
    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }
    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.bytes(N)?.try_into().ok()
    }
    pub fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }
    pub fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.array()?))
    }
    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.array()?))
    }
}

pub fn le_u16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
pub fn le_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
pub fn le_u64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}
pub fn le_i64(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// UTF-16LE to String (lossy), up to the first NUL.
pub fn utf16le_to_string(b: &[u8]) -> String {
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

pub fn string_to_utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// A NUL-terminated (or full-width) byte string to String (lossy).
pub fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Shannon entropy in bits per byte (0..8), to tell packed data from text.
pub fn entropy(b: &[u8]) -> f64 {
    if b.is_empty() {
        return 0.0;
    }
    let mut counts = [0u64; 256];
    for &x in b {
        counts[x as usize] += 1;
    }
    let n = b.len() as f64;
    counts.iter().filter(|&&c| c > 0).map(|&c| {
        let p = c as f64 / n;
        -p * p.log2()
    }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for (plain, enc) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), enc);
            assert_eq!(unbase64(enc).unwrap(), plain.as_bytes());
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(unbase64(&base64(&all)).unwrap(), all);
        assert_eq!(unbase64("Zm9v\r\nYmFy").unwrap(), b"foobar");
        assert!(unbase64("Zm9v!").is_none());
        assert!(unbase64("Zg==Zg").is_none());
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(hex(&[0, 1, 0xab, 0xff]), "0001abff");
        assert_eq!(unhex("0x00 01:AB-ff").unwrap(), vec![0, 1, 0xab, 0xff]);
        assert!(unhex("abc").is_none());
        assert!(unhex("zz").is_none());
    }

    #[test]
    fn time_conversions() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(parse_rfc3339("2023-11-14T22:13:20Z"), Some(1_700_000_000));
        assert_eq!(parse_rfc3339("2026-11-27T14:32:00+01:00"), Some(parse_rfc3339("2026-11-27T13:32:00Z").unwrap()));
        assert_eq!(parse_rfc3339("2024-02-29T00:00:00.123Z").map(rfc3339).unwrap(), "2024-02-29T00:00:00Z");
        assert_eq!(filetime_to_unix(unix_to_filetime(1_234_567_890)), 1_234_567_890);
        assert_eq!(stamp(1_700_000_000), "20231114-221320");
    }

    #[test]
    fn guid_forms() {
        // The example folder from a real store: DC9EA0A33FCE40A4850D311E06E8C026
        let g = Guid::parse("DC9EA0A3-3FCE-40A4-850D-311E06E8C026").unwrap();
        assert_eq!(g.to_hex_name(), "DC9EA0A33FCE40A4850D311E06E8C026");
        assert_eq!(g.0[..4], [0xA3, 0xA0, 0x9E, 0xDC]); // Data1 little-endian on disk
        assert_eq!(Guid::parse(&g.to_braced()), Some(g));
        let r = Guid::random();
        assert_eq!(&r.to_hex_name()[12..13], "4");
        assert_ne!(Guid::random(), Guid::random());
    }

    #[test]
    fn safe_join_refuses_escapes() {
        let b = Path::new("/base");
        assert!(safe_join(b, "a/b.bin").is_some());
        for bad in ["", "../x", "a/../b", "/abs", "\\abs", "c:x", "a//b", "a/./b", "nul\0"] {
            assert!(safe_join(b, bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn random_is_random() {
        let a = random_bytes(32);
        let b = random_bytes(32);
        assert_ne!(a, b);
        assert_eq!(random_bytes(5).len(), 5);
    }

    #[test]
    fn entropy_bounds() {
        assert_eq!(entropy(&[0u8; 100]), 0.0);
        let all: Vec<u8> = (0..=255).collect();
        assert!((entropy(&all) - 8.0).abs() < 1e-9);
    }
}
