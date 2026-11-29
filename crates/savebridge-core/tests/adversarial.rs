//! Hostile-input tests: every parser and writer must fail cleanly.
//!
//! A quick pass runs with `cargo test`. The long fuzz runs with
//! `SB_FUZZ_ITERS=4000 cargo test -p savebridge-core --test adversarial -- --nocapture`.
//!
//! What counts as a failure here:
//! - a panic (the app would lose the job, the CLI would exit with 101);
//! - one allocation over 256 MB caused by a small input (a length field was
//!   trusted; on Windows that ends the process);
//! - a write outside the target folder, or a name Windows refuses or
//!   rewrites (device names, trailing dots, names that differ only by case);
//! - a write that reports success but loses data on the way back in;
//! - a read that pulls in a file from outside the save being read.

use savebridge_core::convert::{self, Request};
use savebridge_core::formats::{self, Format, ReadOptions, Target, WriteOptions};
use savebridge_core::keys::KeyBundle;
use savebridge_core::model::BlobData;
use savebridge_core::ps::pfs::{self, build::BuildFile, Image, Inode};
use savebridge_core::{json, names, verify, Blob, Platform, SaveSet, Slot};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Instrumentation: the biggest single allocation on this thread, and the
// message of the last panic on this thread.

struct Watch;

thread_local! {
    static BIGGEST: Cell<usize> = const { Cell::new(0) };
    static LAST_PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
    static IN_GUARD: Cell<bool> = const { Cell::new(false) };
}

fn note_size(n: usize) {
    let _ = BIGGEST.try_with(|b| {
        if n > b.get() {
            b.set(n)
        }
    });
}

unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note_size(l.size());
        System.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        note_size(l.size());
        System.alloc_zeroed(l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        note_size(n);
        System.realloc(p, l, n)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
}

#[global_allocator]
static WATCH: Watch = Watch;

const HUGE: usize = 256 << 20;

fn install_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if IN_GUARD.try_with(|g| g.get()).unwrap_or(false) {
                let msg = info.to_string();
                let _ = LAST_PANIC.try_with(|p| *p.borrow_mut() = Some(msg));
            } else {
                default(info)
            }
        }))
    });
}

/// Runs `f`, catching a panic; returns the result (or the panic message)
/// and the biggest single allocation made meanwhile.
fn guarded<T>(f: impl FnOnce() -> T) -> (Result<T, String>, usize) {
    install_hook();
    BIGGEST.with(|b| b.set(0));
    let outer = IN_GUARD.with(|g| g.replace(true));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    IN_GUARD.with(|g| g.set(outer));
    let big = BIGGEST.with(|b| b.get());
    match r {
        Ok(v) => (Ok(v), big),
        Err(_) => (Err(LAST_PANIC.with(|p| p.borrow_mut().take()).unwrap_or_else(|| "panic".into())), big),
    }
}

/// A fresh folder under `<temp>/savebridge-tests`, like every other test.
fn sandbox(name: &str) -> PathBuf {
    savebridge_core::util::test_dir(&format!("adv-{name}"))
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    out.push(p.clone());
                    stack.push(p)
                }
                Ok(_) => out.push(p),
                Err(_) => {}
            }
        }
    }
    out.sort();
    out
}

/// `a/b/../c` as `a/c`, without touching the disk.
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

/// xorshift64*: deterministic, so a finding can be replayed from its seed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

fn keys() -> KeyBundle {
    KeyBundle::default()
}

// ---------------------------------------------------------------------------
// A small but realistic save set, and how each writer is pointed at a folder.

fn sample_set(tag: u8) -> SaveSet {
    let mut set = SaveSet::new("loose", Platform::Neutral);
    set.title.ps_title_id = Some("PPSA01234".into());
    set.title.name = Some("Adversarial Test".into());
    for (i, n) in ["SAVEDATA00", "SAVEDATA01"].iter().enumerate() {
        let mut s = Slot::new(*n);
        s.display_name = format!("Slot {i}");
        s.blobs.push(Blob::from_bytes("data/save.bin", (0..5000u32).map(|x| (x as u8).wrapping_mul(7).wrapping_add(i as u8) ^ tag).collect()));
        s.blobs.push(Blob::from_bytes("profile.dat", vec![tag ^ i as u8; 300]));
        set.slots.push(s);
    }
    set
}

fn target_for(f: &dyn Format, path: &Path) -> Target {
    let t = Target::new(f.id(), path);
    match f.id() {
        "ps5-folder" => t.with_opt("title_id", "PPSA01234"),
        "wgs" => t.with_opt("package", "Adversarial.Test_8wekyb3d8bbwe"),
        _ => t,
    }
}

fn default_slot(f: &dyn Format) -> &'static str {
    match f.id() {
        "ps5-folder" | "anyps5" => "SAVEDATA00",
        _ => "SLOT0",
    }
}

fn write_opts(overwrite: bool) -> WriteOptions {
    WriteOptions { overwrite, dry_run: false, keys: keys() }
}

fn content_multiset(set: &SaveSet) -> Vec<String> {
    let mut v: Vec<String> = set.slots.iter().flat_map(|s| s.blobs.iter()).filter_map(|b| b.read().ok()).map(|d| savebridge_core::util::hex(&savebridge_core::crypto::sha256::sha256(&d))).collect();
    v.sort();
    v
}

/// Names Windows refuses, rewrites, or treats as devices.
fn windows_problem(component: &str) -> Option<&'static str> {
    let upper = component.to_uppercase();
    let base = upper.split('.').next().unwrap_or("").trim_end_matches(' ');
    let device = matches!(base, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$")
        || ((base.starts_with("COM") || base.starts_with("LPT")) && {
            let rest = &base[3..];
            matches!(rest, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        });
    if device {
        return Some("device name");
    }
    if component.ends_with('.') || component.ends_with(' ') {
        return Some("trailing dot or space");
    }
    if component.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\') || (c as u32) < 32) {
        return Some("character Windows refuses");
    }
    if component.encode_utf16().count() > 255 {
        return Some("longer than 255 UTF-16 units");
    }
    None
}

/// What a Windows folder would make of these sibling names.
fn windows_key(component: &str) -> String {
    component.trim_end_matches(['.', ' ']).to_lowercase()
}

/// Problems a Windows volume would have with the files under `root`.
fn windows_findings(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut siblings: HashMap<(PathBuf, String), String> = HashMap::new();
    for p in files_under(root) {
        let rel = p.strip_prefix(root).unwrap();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if let Some(why) = windows_problem(&name) {
            out.push(format!("{}: {why}", rel.display()));
        }
        let key = (p.parent().unwrap().to_path_buf(), windows_key(&name));
        if let Some(other) = siblings.insert(key, name.clone()) {
            out.push(format!("{:?} and {:?} are the same file on Windows (in {})", other, name, rel.parent().map(|x| x.display().to_string()).unwrap_or_default()));
        }
        let full = p.to_string_lossy().encode_utf16().count();
        if full > 32_000 {
            out.push(format!("{}: path too long even for long-path Windows", rel.display()));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 1. PFS images with hostile tables.

const INODE_FIELDS: usize = 17 * 4;

fn pfs_files() -> Vec<BuildFile> {
    vec![
        BuildFile { path: "data/save.bin".into(), data: (0..9000u32).map(|i| i as u8).collect() },
        BuildFile { path: "sce_sys/param.sfo".into(), data: vec![0; 64] },
        BuildFile { path: "slot.dat".into(), data: b"slot".to_vec() },
    ]
}

fn pfs_image() -> Vec<u8> {
    pfs::build::image(&pfs_files(), 0x1000, [3; 16], None, false).unwrap()
}

/// Byte offset of inode `k` in an unsigned image with 0x1000 blocks.
fn inode_at(img: &[u8], k: usize) -> usize {
    let size = Inode::size_on_disk(false);
    let per = 0x1000 / size;
    let _ = img;
    0x1000 * (1 + k / per) + (k % per) * size
}

fn ino_of(img: &[u8], path: &str) -> u32 {
    let mut i = Image::open(Cursor::new(img.to_vec()), None).unwrap();
    i.files().unwrap().into_iter().find(|f| f.path == path).unwrap().ino
}

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_u64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// Opens the image and reads every file, the way the app does.
fn pfs_read_all(img: Vec<u8>) -> Result<usize, String> {
    let mut i = Image::open(Cursor::new(img), None).map_err(|e| e.to_string())?;
    let files = i.files().map_err(|e| e.to_string())?;
    let mut total = 0;
    for f in files {
        total += i.read_file(f.ino).map_err(|e| e.to_string())?.len();
    }
    Ok(total)
}

fn expect_clean_error(case: &str, img: Vec<u8>) {
    let (r, big) = guarded(|| pfs_read_all(img));
    match r {
        Err(p) => panic!("{case}: panicked: {p}"),
        Ok(Ok(n)) => panic!("{case}: a broken image was read as {n} bytes of files"),
        Ok(Err(_)) => {}
    }
    assert!(big < HUGE, "{case}: one allocation of {big} bytes from a {} KB image", pfs_image().len() / 1024);
}

#[test]
fn pfs_sound_image_reads() {
    assert_eq!(pfs_read_all(pfs_image()).unwrap(), 9000 + 64 + 4);
}

#[test]
fn pfs_huge_file_size_is_refused_without_allocating_it() {
    let mut img = pfs_image();
    let at = inode_at(&img, ino_of(&img, "data/save.bin") as usize);
    put_u64(&mut img, at + 8, 1 << 40);
    expect_clean_error("inode size 1 TB", img.clone());
    put_u64(&mut img, at + 8, u64::MAX);
    expect_clean_error("inode size u64::MAX", img);
}

#[test]
fn pfs_huge_block_counts_are_refused() {
    let mut img = pfs_image();
    let at = inode_at(&img, ino_of(&img, "data/save.bin") as usize);
    put_u64(&mut img, 0x28, u64::MAX); // header nblock
    put_u32(&mut img, at + 0x60, u32::MAX); // inode blocks
    put_u32(&mut img, at + Inode::size_on_disk(false) - INODE_FIELDS + 4, 0xFFFF_FFFF); // db[1]: contiguous run
    expect_clean_error("4 billion contiguous blocks", img);
}

#[test]
fn pfs_block_numbers_that_wrap_are_refused() {
    let mut img = pfs_image();
    let at = inode_at(&img, ino_of(&img, "data/save.bin") as usize);
    let db = at + Inode::size_on_disk(false) - INODE_FIELDS;
    put_u32(&mut img, db, 0xFFFF_FFF0); // db[0]
    put_u32(&mut img, db + 4, 0xFFFF_FFFF); // contiguous
    put_u32(&mut img, at + 0x60, 32);
    put_u64(&mut img, at + 8, 32 * 0x1000);
    expect_clean_error("block run past u32::MAX", img);
}

#[test]
fn pfs_inode_table_bigger_than_the_image_is_refused_cheaply() {
    let mut img = pfs_image();
    put_u64(&mut img, 0x30, 1 << 24); // ndinode at its accepted maximum
    put_u64(&mut img, 0x40, 1 << 20); // ndinodeblock
    expect_clean_error("16 M inodes in a 40 KB image", img);
}

#[test]
fn pfs_directory_loops_are_refused() {
    // Point a file's dirent kind at the directory type and its inode at the root.
    let img = pfs_image();
    let mut i = Image::open(Cursor::new(img.clone()), None).unwrap();
    let uroot = i.read_dir(i.header.superroot_ino as u32).unwrap().into_iter().find(|d| d.name == "uroot").unwrap().ino;
    let ents = i.read_dir(uroot).unwrap();
    let data_dir = ents.iter().find(|d| d.name == "data").unwrap().ino;
    // Find the dirent block of "data" and make its entry for save.bin point back at uroot as a directory.
    let ino = &i.inodes[data_dir as usize];
    let block = ino.db[0] as usize * 0x1000;
    let mut img = img;
    let mut o = block;
    loop {
        let ent = u32::from_le_bytes(img[o + 12..o + 16].try_into().unwrap()) as usize;
        let nlen = u32::from_le_bytes(img[o + 8..o + 12].try_into().unwrap()) as usize;
        if ent == 0 {
            panic!("save.bin entry not found");
        }
        if &img[o + 16..o + 16 + nlen] == b"save.bin" {
            put_u32(&mut img, o, uroot);
            put_u32(&mut img, o + 4, 3); // DT_DIR
            break;
        }
        o += ent;
    }
    expect_clean_error("directory loop", img);
}

#[test]
fn pfs_random_corruption_never_panics() {
    let base = pfs_image();
    let mut rng = Rng(0x5EED_0F_FF5);
    let iters = fuzz_iters() * 4;
    let mut findings = Vec::new();
    for n in 0..iters {
        let mut img = base.clone();
        for _ in 0..1 + rng.below(4) {
            mutate_bytes(&mut img, &mut rng);
        }
        let (r, big) = guarded(|| pfs_read_all(img));
        if let Err(p) = r {
            findings.push(format!("#{n}: panic: {p}"));
        }
        if big >= HUGE {
            findings.push(format!("#{n}: one allocation of {big} bytes"));
        }
    }
    report("PFS corruption", &findings);
}

// ---------------------------------------------------------------------------
// 2. Small binary and text parsers fed noise.

#[test]
fn small_parsers_survive_noise() {
    let mut rng = Rng(0xC0FFEE);
    let mut findings = Vec::new();
    let seeds: Vec<(&str, Vec<u8>)> = vec![
        ("sfo", savebridge_core::ps::sfo::Sfo::synthesize_save("PPSA01234", "SAVEDATA00", "Main", "Sub", "Detail", 1024, 7).build()),
        ("wgs index", {
            let d = sandbox("seed-wgs-index");
            let f = formats::by_id("wgs").unwrap();
            f.write(&sample_set(1), &target_for(f, &d.join("wgs")), &write_opts(false)).unwrap();
            std::fs::read(d.join("wgs").join("containers.index")).unwrap()
        }),
        ("rage", {
            let mut a = vec![0u8; 0x200];
            a[0..4].copy_from_slice(b"ASAV");
            a[4..8].copy_from_slice(&1u32.to_le_bytes());
            a[8..12].copy_from_slice(&1u32.to_le_bytes());
            a[0x1C..0x20].copy_from_slice(&0x40u32.to_le_bytes());
            a
        }),
        ("json", br#"{"a":[1,2,{"b":"c\u00e9"}],"n":-1.5e3,"t":true,"z":null}"#.to_vec()),
    ];
    for (name, seed) in &seeds {
        for n in 0..fuzz_iters() * 20 {
            let mut b = seed.clone();
            for _ in 0..1 + rng.below(4) {
                mutate_bytes(&mut b, &mut rng);
            }
            let (r, big) = guarded(|| {
                let _ = savebridge_core::ps::sfo::Sfo::parse(&b);
                let _ = formats::wgs::parse_index(&b);
                let _ = formats::wgs::parse_manifest(&b);
                let _ = formats::versioned::parse_manifest(&b);
                let _ = formats::anyps5::SaveDataParam::parse(&b);
                let _ = savebridge_core::ps::keystone::Keystone::parse(&b);
                let _ = savebridge_core::ps::sealedkey::SealedKey::parse(&b);
                let _ = savebridge_core::ps::pfs::Header::parse(&b);
                let _ = savebridge_core::rage::recognize(&b);
                let _ = json::parse_bytes(&b);
            });
            if let Err(p) = r {
                findings.push(format!("{name} #{n}: panic: {p}"));
            }
            if big >= HUGE {
                findings.push(format!("{name} #{n}: one allocation of {big} bytes"));
            }
        }
    }
    report("small parsers", &findings);
}

#[test]
fn json_nesting_and_numbers_fail_cleanly() {
    // On a 1 MB stack (a Windows main thread), deep input must not overflow it.
    let t = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| {
            for text in [
                "[".repeat(200_000),
                "{\"a\":".repeat(200_000),
                format!("{}1{}", "[".repeat(255), "]".repeat(255)),
                "1e999999".to_string(),
                "-0".into(),
                "\"\\ud800\"".into(),
                "\"\\udc00\\ud800\"".into(),
                "123456789012345678901234567890".into(),
                format!("\"{}\"", "\\u0041".repeat(100_000)),
            ] {
                let (r, _) = guarded(|| json::parse(&text).map(|v| v.to_string_compact()));
                assert!(r.is_ok(), "json input of {} bytes panicked: {:?}", text.len(), r.err());
            }
            assert!(json::parse(&"[".repeat(200_000)).is_err());
        })
        .unwrap();
    t.join().expect("the JSON parser overflowed a 1 MB stack");
}

#[test]
fn hostile_key_files_fail_cleanly() {
    for text in [
        r#"{"ps5":{"pfs_ekpfs":"zz"}}"#,
        r#"{"ps5":{"pfs_ekpfs":"00"}}"#,
        r#"{"ps5":{"vaults":[{"name":"a","ekpfs":"0011"}]}}"#,
        r#"{"ps5":[[[[]]]],"xbox":7}"#,
        r#"[]"#,
        r#"{"ps5":{"sealed_key_sets":{"1":{"key":"","hmac":""}}}}"#,
    ] {
        let v = json::parse(text).unwrap();
        let (r, _) = guarded(|| KeyBundle::from_json(&v).map(|k| k.is_empty()));
        assert!(r.is_ok(), "{text}: panicked: {:?}", r.err());
    }
}

fn mutate_bytes(b: &mut Vec<u8>, rng: &mut Rng) {
    let len = b.len();
    match rng.below(7) {
        0 if len > 0 => {
            let i = rng.below(len);
            b[i] ^= 1 << rng.below(8);
        }
        1 if len >= 8 => {
            let vals: [u64; 10] = [0, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0x1000, len as u64, len as u64 + 1, u64::MAX, 1 << 40];
            let v = vals[rng.below(vals.len())];
            let i = rng.below(len / 4) * 4;
            if i + 8 <= len && rng.below(2) == 0 {
                b[i..i + 8].copy_from_slice(&v.to_le_bytes());
            } else if i + 4 <= len {
                b[i..i + 4].copy_from_slice(&(v as u32).to_le_bytes());
            }
        }
        2 => b.truncate(rng.below(len + 1)),
        3 => {
            for _ in 0..rng.below(64) {
                b.push(rng.next() as u8);
            }
        }
        4 if len > 0 => {
            let i = rng.below(len);
            let n = rng.below(64).min(len - i);
            for x in &mut b[i..i + n] {
                *x = rng.next() as u8;
            }
        }
        5 if len > 16 => {
            // Splice a chunk of the file over another place in it.
            let a = rng.below(len - 8);
            let c = rng.below(len - 8);
            let n = rng.below(8.min(len - a.max(c)));
            let chunk = b[a..a + n].to_vec();
            b[c..c + n].copy_from_slice(&chunk);
        }
        _ => {
            if let Some(i) = b.iter().position(|c| c.is_ascii_digit()) {
                let rep: &[u8] = [&b"99999999999999999999"[..], b"-1", b"1e308", b"4294967296"][rng.below(4)];
                b.splice(i..i + 1, rep.iter().copied());
            }
        }
    }
}

fn mutate_text(b: &mut Vec<u8>, rng: &mut Rng) {
    let s = String::from_utf8_lossy(b).into_owned();
    let out = match rng.below(5) {
        0 => {
            // Replace a quoted value with a path that leaves the folder.
            let evil = ["../../../escape", "..\\..\\escape", "/etc/passwd", "C:\\Windows\\win.ini", "CON", "a/../../b"][rng.below(6)];
            match s.match_indices('"').nth(rng.below(8) * 2 + 1) {
                Some((i, _)) => match s[i + 1..].find('"') {
                    Some(j) => format!("{}{evil}{}", &s[..i + 1], &s[i + 1 + j..]),
                    None => s,
                },
                None => s,
            }
        }
        1 => {
            // Swap a number for an extreme one.
            let reps = ["18446744073709551615", "-9223372036854775808", "1e400", "-1", "4294967296", "0"];
            let mut done = false;
            let mut t = String::new();
            let mut chars = s.chars().peekable();
            while let Some(c) = chars.next() {
                if !done && c.is_ascii_digit() && rng.below(4) == 0 {
                    while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
                        chars.next();
                    }
                    t.push_str(reps[rng.below(reps.len())]);
                    done = true;
                } else {
                    t.push(c);
                }
            }
            t
        }
        2 => format!("{}{}{}", "[".repeat(300), s, "]".repeat(300)),
        3 => s.replacen(':', ":[", 1),
        _ => {
            let mut v = b.clone();
            mutate_bytes(&mut v, rng);
            *b = v;
            return;
        }
    };
    *b = out.into_bytes();
}

// ---------------------------------------------------------------------------
// 3. Writers given hostile names.

const ABS: &str = "{ABS}";

fn evil_names() -> Vec<String> {
    let mut v: Vec<String> = [
        "../escape1",
        "..\\escape2",
        "a/../../escape3",
        "sub/../../../escape4",
        "{ABS}/escape5",
        "C:\\escape6",
        "C:escape7",
        "\\\\?\\C:\\escape8",
        "//server/share/escape9",
        "CON",
        "nul",
        "Aux.txt",
        "COM1",
        "lpt9.dat",
        "COM¹",
        "CONIN$",
        "CONOUT$",
        "trail.",
        "trail ",
        " lead",
        "dots...",
        "stream.bin:hidden",
        "tab\tname",
        "nl\nname",
        "q?name*",
        "a\0b",
        "",
        ".",
        "..",
        "/",
        "dir/",
        "\u{202E}gnp.exe",
        "émoji 🎮 save",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    v.push("x".repeat(300));
    v.push(format!("{}/{}", "d".repeat(200), "e".repeat(200)));
    v
}

/// Pairs of names that are different strings but the same file on Windows.
fn twin_names() -> Vec<(&'static str, &'static str)> {
    vec![("Save.dat", "save.dat"), ("a/b", "a\\b"), ("a", "a."), ("SLOTX", "slotx"), ("dir/f", "DIR/f")]
}

#[derive(Default)]
struct Matrix {
    findings: Vec<String>,
    refused: usize,
    written: usize,
}

fn try_write(m: &mut Matrix, f: &dyn Format, case: &str, set: SaveSet, root: &Path) {
    let target_path = root.join("l1").join("l2").join("target");
    std::fs::create_dir_all(&target_path).unwrap();
    let target = target_for(f, &target_path);
    let expected = content_multiset(&set);
    let (r, big) = guarded(|| f.write(&set, &target, &write_opts(false)));
    if big >= HUGE {
        m.findings.push(format!("{} / {case}: one allocation of {big} bytes", f.id()));
    }
    let report = match r {
        Err(p) => {
            m.findings.push(format!("{} / {case}: PANIC {p}", f.id()));
            return;
        }
        Ok(Err(_)) => {
            m.refused += 1;
            return;
        }
        Ok(Ok(r)) => r,
    };
    m.written += 1;
    for p in files_under(root) {
        if p == root.join("sentinel") {
            continue;
        }
        if !p.starts_with(&target_path) && !target_path.starts_with(&p) {
            m.findings.push(format!("{} / {case}: ESCAPE wrote {}", f.id(), p.strip_prefix(root).unwrap_or(&p).display()));
        }
    }
    for w in windows_findings(&target_path) {
        m.findings.push(format!("{} / {case}: WINDOWS {w}", f.id()));
    }
    match f.read(&report.readback_root, &ReadOptions::default()) {
        Ok(back) => {
            let got = content_multiset(&back);
            let missing: Vec<&String> = expected.iter().filter(|h| !got.contains(h)).collect();
            if !missing.is_empty() || got.len() < expected.len() {
                m.findings.push(format!("{} / {case}: LOSS wrote {} blobs, read back {} ({} missing)", f.id(), expected.len(), got.len(), missing.len()));
            }
        }
        Err(e) => m.findings.push(format!("{} / {case}: LOSS write succeeded but read-back failed: {e}", f.id())),
    }
}

fn subst(name: &str, root: &Path) -> String {
    name.replace(ABS, &root.join("sentinel").to_string_lossy())
}

#[test]
fn writers_refuse_or_neutralise_hostile_names() {
    let mut m = Matrix::default();
    let base = sandbox("evil");
    for f in formats::writable() {
        if f.id() == "sbif" {
            continue; // one file; names are data inside it
        }
        for (k, evil) in evil_names().iter().enumerate() {
            for role in ["slot", "blob"] {
                let root = base.join(f.id()).join(format!("{k:02}-{role}"));
                std::fs::create_dir_all(root.join("sentinel")).unwrap();
                let name = subst(evil, &root);
                let mut set = SaveSet::new("sbif", Platform::Neutral);
                set.title.ps_title_id = Some("PPSA01234".into());
                let mut s = Slot::new(if role == "slot" { name.clone() } else { default_slot(f).to_string() });
                s.blobs.push(Blob::from_bytes(if role == "blob" { name.clone() } else { "save.bin".to_string() }, vec![0xA1; 100 + k]));
                s.blobs.push(Blob::from_bytes("ok.bin", vec![0xB2; 50 + k]));
                set.slots.push(s);
                try_write(&mut m, f, &format!("{role} {evil:?}"), set, &root);
            }
        }
        for (k, (a, b)) in twin_names().iter().enumerate() {
            let root = base.join(f.id()).join(format!("twin{k}-blob"));
            let mut set = SaveSet::new("sbif", Platform::Neutral);
            let mut s = Slot::new(default_slot(f));
            s.blobs.push(Blob::from_bytes(*a, vec![1; 10 + k]));
            s.blobs.push(Blob::from_bytes(*b, vec![2; 20 + k]));
            set.slots.push(s);
            try_write(&mut m, f, &format!("blobs {a:?} + {b:?}"), set, &root);
            let root = base.join(f.id()).join(format!("twin{k}-slot"));
            let mut set = SaveSet::new("sbif", Platform::Neutral);
            for (n, (name, fill)) in [(*a, 3u8), (*b, 4u8)].into_iter().enumerate() {
                let mut s = Slot::new(name);
                s.blobs.push(Blob::from_bytes("save.bin", vec![fill; 30 + k + n]));
                set.slots.push(s);
            }
            try_write(&mut m, f, &format!("slots {a:?} + {b:?}"), set, &root);
        }
    }
    eprintln!("hostile names: {} writes refused, {} written and checked", m.refused, m.written);
    report("hostile names", &m.findings);
}

// ---------------------------------------------------------------------------
// 4. Every readable layout, corrupted at random.

fn fuzz_iters() -> usize {
    std::env::var("SB_FUZZ_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(40)
}

/// One valid save tree per layout, written by the app's own writers.
fn seeds(base: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for f in formats::writable() {
        let dir = base.join(format!("seed-{}", f.id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = if f.id() == "sbif" { dir.join("save.sbif") } else { dir.join("target") };
        let mut set = sample_set(0x10);
        if matches!(f.id(), "versioned" | "scarlett" | "leonida-d3d12" | "xcl" | "gta6rt" | "wgs" | "loose") {
            for (i, s) in set.slots.iter_mut().enumerate() {
                s.name = format!("SLOT{i}");
                for b in &mut s.blobs {
                    b.name = b.name.replace('/', "_");
                }
            }
        }
        match f.write(&set, &target_for(f, &path), &write_opts(false)) {
            Ok(_) => out.push((f.id().to_string(), dir)),
            Err(e) => panic!("seed {}: {e}", f.id()),
        }
    }
    let dir = base.join("seed-ps5-pfs").join("PPSA01234");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("sdimg_SAVEDATA00"), pfs_image()).unwrap();
    out.push(("ps5-pfs".into(), base.join("seed-ps5-pfs")));
    out
}

/// Reads `root` and each folder under it (two levels), the way a scan does.
fn read_everything(root: &Path, findings: &mut Vec<String>, case: &str) {
    let mut paths = vec![root.to_path_buf()];
    for p in files_under(root) {
        if p.strip_prefix(root).map(|r| r.components().count() <= 3).unwrap_or(false) {
            paths.push(p);
        }
    }
    let k = keys();
    for p in paths {
        let (r, big) = guarded(|| {
            let mut out = Vec::new();
            for d in formats::detect(&p) {
                if let Ok(set) = convert::read(&p, Some(d.format), &k) {
                    let _ = verify::report(&set, &k).to_json();
                    let _ = set.summary_json();
                    for b in set.slots.iter().flat_map(|s| s.blobs.iter().chain(&s.system)) {
                        let src = match &b.data {
                            BlobData::File(f) => Some(f.clone()),
                            BlobData::FileRange { path, .. } => Some(path.clone()),
                            BlobData::Mem(_) => None,
                        };
                        if let Some(src) = src {
                            if !lexical(&src).starts_with(lexical(root)) {
                                out.push(format!("reads {} from outside the save", src.display()));
                            }
                        }
                        if b.size < (64 << 20) {
                            let _ = b.read();
                        }
                    }
                }
            }
            out
        });
        match r {
            Err(msg) => findings.push(format!("{case} @ {}: PANIC {msg}", p.strip_prefix(root).unwrap_or(&p).display())),
            Ok(v) => findings.extend(v.into_iter().map(|x| format!("{case}: {x}"))),
        }
        if big >= HUGE {
            findings.push(format!("{case} @ {}: one allocation of {big} bytes", p.strip_prefix(root).unwrap_or(&p).display()));
        }
    }
}

#[test]
fn corrupted_saves_never_panic() {
    let base = sandbox("fuzz");
    let seeds = seeds(&base);
    let mut findings = Vec::new();
    let mut rng = Rng(0xBAD5_EED);
    let mut cases = 0;
    for (id, seed) in &seeds {
        // The unmodified seed must read without findings at all.
        read_everything(seed, &mut findings, &format!("{id} (clean)"));
        let files: Vec<PathBuf> = files_under(seed).into_iter().filter(|p| p.is_file()).collect();
        for n in 0..fuzz_iters() {
            let work = base.join("work");
            if work.exists() {
                savebridge_core::util::remove_test_dir(&work);
            }
            copy_tree(seed, &work);
            let mut what = Vec::new();
            for _ in 0..1 + rng.below(3) {
                let victim = &files[rng.below(files.len())];
                let rel = victim.strip_prefix(seed).unwrap();
                let p = work.join(rel);
                match rng.below(12) {
                    0 => {
                        let _ = std::fs::remove_file(&p);
                        what.push(format!("deleted {}", rel.display()));
                    }
                    1 => {
                        let _ = std::fs::remove_file(&p);
                        let _ = std::fs::create_dir_all(&p);
                        what.push(format!("{} became a folder", rel.display()));
                    }
                    _ => {
                        let Ok(mut b) = std::fs::read(&p) else { continue };
                        if b.first().is_some_and(|c| *c == b'{' || *c == b'[') {
                            mutate_text(&mut b, &mut rng);
                        } else {
                            mutate_bytes(&mut b, &mut rng);
                        }
                        let _ = std::fs::write(&p, &b);
                        what.push(format!("mutated {}", rel.display()));
                    }
                }
            }
            cases += 1;
            let before = findings.len();
            read_everything(&work, &mut findings, &format!("{id} #{n}"));
            if findings.len() > before {
                findings.push(format!("    ({})", what.join("; ")));
            }
        }
    }
    eprintln!("corruption fuzz: {cases} corrupted trees over {} layouts", seeds.len());
    report("corrupted saves", &findings);
}

/// A folder that links back to itself (a Windows junction loop, or a
/// symlink here) must not send a scan into endless recursion.
#[cfg(unix)]
#[test]
fn link_loops_do_not_recurse_forever() {
    let base = sandbox("loops");
    let mut findings = Vec::new();
    for (id, seed) in seeds(&base) {
        let work = base.join(format!("loop-{id}"));
        copy_tree(&seed, &work);
        for d in files_under(&work).into_iter().filter(|p| p.is_dir()).take(6).chain([work.clone()]) {
            let _ = std::os::unix::fs::symlink(&work, d.join("loop"));
            let _ = std::os::unix::fs::symlink("..", d.join("up"));
        }
        // A thread with a small stack: endless recursion shows up as a crash.
        let w = work.clone();
        let r = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || {
                let mut f = Vec::new();
                read_everything(&w, &mut f, "loop");
                let _ = savebridge_core::util::walk_files(&w);
                let _ = savebridge_core::util::dir_size(&w);
                f
            })
            .unwrap()
            .join();
        match r {
            Ok(f) => findings.extend(f.into_iter().map(|x| format!("{id}: {x}"))),
            Err(_) => findings.push(format!("{id}: crashed on a link loop")),
        }
    }
    report("link loops", &findings);
}

/// The hex view reads one page of a blob, not the whole blob per page.
#[test]
fn blob_pages_read_only_their_window() {
    let d = sandbox("pages");
    let bytes: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
    let file = d.join("blob.bin");
    std::fs::write(&file, &bytes).unwrap();
    let kinds = [
        BlobData::mem(bytes.clone()),
        BlobData::File(file.clone()),
        BlobData::FileRange { path: file.clone(), offset: 0, len: bytes.len() as u64 },
    ];
    for data in &kinds {
        for (offset, len) in [(0u64, 4096usize), (4096, 4096), (8192, 4096), (9999, 10), (10_000, 16), (20_000, 16), (0, 0)] {
            let (r, big) = guarded(|| data.read_range(offset, len).unwrap());
            let got = r.expect("read_range panicked");
            let start = (offset as usize).min(bytes.len());
            let end = (start + len).min(bytes.len());
            assert_eq!(got, bytes[start..end].to_vec(), "{offset}+{len}");
            assert!(big < 64 << 10, "a {len}-byte page allocated {big} bytes");
        }
    }
    // A range inside a bigger file stays inside its own bounds.
    let inner = BlobData::FileRange { path: file, offset: 100, len: 50 };
    assert_eq!(inner.read_range(40, 100).unwrap(), bytes[140..150].to_vec());
}

#[test]
fn target_lock_holds_off_a_second_writer() {
    let d = sandbox("lock");
    let a = formats::TargetLock::take(&d.join("t")).unwrap();
    let e = formats::TargetLock::take(&d.join("t").join("..").join("t")).err().map(|e| e.code);
    assert_eq!(e, Some(savebridge_core::Code::TARGET_BUSY), "a second lock on the same folder");
    assert!(formats::TargetLock::take(&d.join("other")).is_ok(), "another folder is free");
    drop(a);
    assert!(formats::TargetLock::take(&d.join("t")).is_ok(), "free again once the first is done");

    // A SaveBridge that crashed mid-write leaves its lock behind; the next
    // conversion must not be refused for it.
    let root = d.join("crashed");
    let file = formats::TargetLock::file_for(&root);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "4000000000 0123456789abcdef 1\nsomewhere\n").unwrap();
    let l = formats::TargetLock::take(&root).expect("a lock whose process is gone is taken over");
    drop(l);
    std::fs::write(&file, format!("{} 0123456789abcdef 1\nsomewhere\n", std::process::id())).unwrap();
    let l = formats::TargetLock::take(&root).expect("a lock from an earlier SaveBridge with this process id is taken over");
    drop(l);
    // A lock file made a moment ago, with no text yet, belongs to a
    // conversion that is starting. Windows tells from the open handle
    // instead, and this file has none.
    std::fs::write(&file, "").unwrap();
    let r = formats::TargetLock::take(&root).err().map(|e| e.code);
    if cfg!(windows) {
        assert_eq!(r, None, "nobody has this lock file open");
    } else {
        assert_eq!(r, Some(savebridge_core::Code::TARGET_BUSY), "a lock being written right now");
    }
    let _ = std::fs::remove_file(&file);
}

#[test]
fn windows_name_rules() {
    for bad in ["CON", "con.txt", "Nul", "AUX.tar.gz", "COM1", "lpt9.dat", "COM\u{b9}", "CONIN$", "conout$.log", "a.", "a ", "a:b", "q?", "t\tx", "", ".", ".."] {
        assert!(names::windows_name_problem(bad).is_some(), "{bad:?} should be refused");
    }
    for good in ["CONSOLE", "COM10", "LPT", "save.dat", " lead", ".hidden", "émoji 🎮", "a.b.c", "SAVEDATA00"] {
        assert!(names::windows_name_problem(good).is_none(), "{good:?} should be fine");
    }
    assert!(names::check_windows_paths(["Save.dat", "save.dat"]).is_err());
    assert!(names::check_windows_paths(["a/b", "a\\b"]).is_err());
    assert!(names::check_windows_paths(["a", "a/b"]).is_err());
    assert!(names::check_windows_paths(["dir/f", "DIR/g", "data/save.bin", "sce_sys/param.sfo"]).is_ok());
}

// ---------------------------------------------------------------------------
// 5. Reads that reach outside the save.

#[test]
fn loose_index_cannot_point_outside_the_save() {
    let d = sandbox("loose-escape");
    let secret = d.join("secret.txt");
    std::fs::write(&secret, b"private").unwrap();
    let f = formats::by_id("loose").unwrap();
    let mut set = sample_set(5);
    for (i, s) in set.slots.iter_mut().enumerate() {
        s.name = format!("SLOT{i}");
    }
    let out = d.join("save");
    f.write(&set, &target_for(f, &out), &write_opts(false)).unwrap();
    let index = files_under(&out).into_iter().find(|p| p.extension().is_some_and(|e| e == "json")).expect("loose index");
    let text = std::fs::read_to_string(&index).unwrap();
    let mut v = json::parse(&text).unwrap();
    let up = "..".to_string();
    // Re-point every container folder at the parent folder.
    if let Some(json::Value::Arr(arr)) = v.get_mut("containers") {
        for c in arr.iter_mut() {
            c.set("folder", up.as_str());
            if let Some(json::Value::Arr(blobs)) = c.get_mut("blobs") {
                for b in blobs.iter_mut() {
                    b.set("file", "secret.txt");
                }
            }
        }
    } else {
        panic!("unexpected loose index shape: {text}");
    }
    std::fs::write(&index, v.to_string_pretty()).unwrap();
    let mut findings = Vec::new();
    read_everything(&out, &mut findings, "loose index with folder \"..\"");
    let abs = d.join("save2");
    copy_tree(&out, &abs);
    let idx2 = abs.join(index.strip_prefix(&out).unwrap());
    let t2 = std::fs::read_to_string(&idx2).unwrap().replace("\"..\"", &json::Value::from(d.to_string_lossy().as_ref()).to_string_compact());
    std::fs::write(&idx2, t2).unwrap();
    read_everything(&abs, &mut findings, "loose index with an absolute folder");
    report("loose escape", &findings);
}

// ---------------------------------------------------------------------------
// 6. Two writes into one target at once, and a save converted onto itself.

#[test]
fn concurrent_writes_leave_one_complete_save() {
    let mut findings = Vec::new();
    for f in formats::writable() {
        if f.id() == "sbif" {
            continue;
        }
        let d = sandbox(&format!("race-{}", f.id()));
        let path = d.join("target");
        for round in 0..6 {
            let sets: Vec<SaveSet> = [0xAAu8, 0xBB]
                .iter()
                .map(|&t| {
                    let mut s = sample_set(t);
                    for (i, sl) in s.slots.iter_mut().enumerate() {
                        if !matches!(f.id(), "ps5-folder" | "anyps5") {
                            sl.name = format!("SLOT{i}");
                        }
                        for b in &mut sl.blobs {
                            b.name = b.name.replace('/', "_");
                        }
                    }
                    s
                })
                .collect();
            let target = target_for(f, &path);
            let results: Vec<Result<Result<(), String>, String>> = std::thread::scope(|sc| {
                let hs: Vec<_> = sets
                    .iter()
                    .map(|s| {
                        let t = target.clone();
                        sc.spawn(move || guarded(|| f.write(s, &t, &write_opts(true)).map(|_| ()).map_err(|e| e.to_string())).0)
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            for r in &results {
                if let Err(p) = r {
                    findings.push(format!("{} round {round}: PANIC {p}", f.id()));
                }
            }
            let ok = results.iter().filter(|r| matches!(r, Ok(Ok(())))).count();
            if ok == 0 {
                findings.push(format!("{} round {round}: both writes failed: {:?}", f.id(), results));
                continue;
            }
            let leftovers: Vec<String> = files_under(&path)
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".sbnew") || n.ends_with(".sbold") || n.ends_with(".new") || n.ends_with('~') || n.contains(".tmp") || n.starts_with(".sbtmp"))
                .collect();
            if !leftovers.is_empty() {
                findings.push(format!("{} round {round}: leftovers {leftovers:?}", f.id()));
            }
            let root = f.plan(&sets[0], &target).map(|p| p.readback_root).unwrap_or(path.clone());
            match f.read(&root, &ReadOptions::default()) {
                Ok(back) => {
                    let got = content_multiset(&back);
                    let a = content_multiset(&sets[0]);
                    let b = content_multiset(&sets[1]);
                    let is_a = a.iter().all(|h| got.contains(h));
                    let is_b = b.iter().all(|h| got.contains(h));
                    if !is_a && !is_b {
                        let mixed = got.iter().filter(|h| a.contains(h)).count();
                        findings.push(format!("{} round {round}: MIXED result ({mixed} blobs from one write, {} from the other, {} total) after {:?}", f.id(), got.iter().filter(|h| b.contains(h)).count(), got.len(), results));
                    }
                }
                Err(e) => findings.push(format!("{} round {round}: read-back failed after both writes: {e} ({results:?})", f.id())),
            }
        }
    }
    report("concurrent writes", &findings);
}

#[test]
fn converting_a_save_onto_itself_keeps_it() {
    let mut findings = Vec::new();
    for id in ["loose", "ps5-folder", "xcl", "gta6rt", "scarlett", "anyps5", "wgs"] {
        let Some(f) = formats::by_id(id) else { continue };
        let d = sandbox(&format!("self-{id}"));
        let path = d.join("target");
        let mut set = sample_set(0x42);
        if !matches!(id, "ps5-folder" | "anyps5") {
            for (i, s) in set.slots.iter_mut().enumerate() {
                s.name = format!("SLOT{i}");
                for b in &mut s.blobs {
                    b.name = b.name.replace('/', "_");
                }
            }
        }
        let target = target_for(f, &path);
        let rep = f.write(&set, &target, &write_opts(false)).unwrap();
        let before = content_multiset(&f.read(&rep.readback_root, &ReadOptions::default()).unwrap());
        let mut req = Request::new(rep.readback_root.clone(), target.clone());
        req.source_format = Some(id.to_string());
        req.overwrite = true;
        req.backup = false;
        let (r, _) = guarded(|| convert::convert(&req, &mut |_| {}));
        match r {
            Err(p) => findings.push(format!("{id}: PANIC {p}")),
            Ok(res) => {
                let after = f.read(&rep.readback_root, &ReadOptions::default()).map(|s| content_multiset(&s));
                match after {
                    Ok(a) if before.iter().all(|h| a.contains(h)) => {}
                    Ok(a) => findings.push(format!("{id}: LOSS converting onto itself ({} of {} blobs left; convert said {:?})", before.iter().filter(|h| a.contains(h)).count(), before.len(), res.map(|_| "ok").map_err(|e| e.to_string()))),
                    Err(e) => findings.push(format!("{id}: save unreadable after converting onto itself: {e} (convert said {:?})", res.map(|_| "ok").map_err(|e| e.to_string()))),
                }
            }
        }
    }
    report("self-conversion", &findings);
}

// ---------------------------------------------------------------------------

fn report(what: &str, findings: &[String]) {
    if findings.is_empty() {
        return;
    }
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for f in findings {
        let k = f.split(':').next().unwrap_or("").split(['#', '/']).next().unwrap_or("").trim().to_string();
        *by_kind.entry(k).or_default() += 1;
    }
    let shown: Vec<&String> = findings.iter().take(80).collect();
    panic!("{what}: {} findings {:?}\n{}", findings.len(), by_kind, shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
}


// ---------------------------------------------------------------------------
// A full drive or a pulled cable in the middle of a write; a power cut
// between the two renames of a slot swap.

/// Blob hashes per slot.
fn slot_hashes(set: &SaveSet) -> BTreeMap<String, Vec<String>> {
    set.slots
        .iter()
        .map(|s| {
            let mut v: Vec<String> = s.blobs.iter().filter_map(|b| b.read().ok()).map(|d| savebridge_core::util::hex(&savebridge_core::crypto::sha256::sha256(&d))).collect();
            v.sort();
            (s.name.clone(), v)
        })
        .collect()
}

fn writer_sets(f: &dyn Format) -> (SaveSet, SaveSet) {
    let make = |tag: u8| {
        let mut s = sample_set(tag);
        for (i, sl) in s.slots.iter_mut().enumerate() {
            if !matches!(f.id(), "ps5-folder" | "anyps5") {
                sl.name = format!("SLOT{i}");
            }
            for b in &mut sl.blobs {
                b.name = b.name.replace('/', "_");
            }
        }
        s
    };
    (make(0x11), make(0x22))
}

#[test]
fn writes_cut_off_part_way_keep_every_slot_whole() {
    let mut findings = Vec::new();
    for f in formats::writable() {
        let (a, b) = writer_sets(f);
        // Budgets: before the first byte, inside the first blob, between
        // slots, and late in the last slot.
        for budget in [0u64, 1, 777, 5299, 5301, 9000] {
            let d = sandbox(&format!("cut-{}-{budget}", f.id()));
            let path = if f.id() == "sbif" { d.join("save.sbif") } else { d.join("target") };
            let target = target_for(f, &path);
            if let Err(e) = f.write(&a, &target, &write_opts(false)) {
                findings.push(format!("{}: the first write failed: {e}", f.id()));
                continue;
            }
            savebridge_core::progress::fail_writes_after(Some(budget));
            let (cut, _) = guarded(|| f.write(&b, &target, &write_opts(true)).map(|_| ()).map_err(|e| e.to_string()));
            savebridge_core::progress::fail_writes_after(None);
            match cut {
                Err(p) => findings.push(format!("{} cut at {budget}: PANIC {p}", f.id())),
                Ok(Ok(())) => findings.push(format!("{} cut at {budget}: the write reported success", f.id())),
                Ok(Err(_)) => {}
            }
            let root = f.plan(&a, &target).map(|p| p.readback_root).unwrap_or(path.clone());
            match f.read(&root, &ReadOptions::default()) {
                Ok(back) => {
                    let (got, ha, hb) = (slot_hashes(&back), slot_hashes(&a), slot_hashes(&b));
                    for (name, want_a) in &ha {
                        match got.get(name) {
                            None => findings.push(format!("{} cut at {budget}: slot {name} is gone", f.id())),
                            Some(g) if g != want_a && Some(g) != hb.get(name) => findings.push(format!("{} cut at {budget}: slot {name} is half written", f.id())),
                            _ => {}
                        }
                    }
                }
                Err(e) => findings.push(format!("{} cut at {budget}: the target no longer reads: {e}", f.id())),
            }
            let leftovers: Vec<String> = files_under(&d)
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|n| n.contains(".sbnew") || n.contains(".sbold") || n.contains(".sbtmp") || n.ends_with(".new"))
                .collect();
            if !leftovers.is_empty() {
                findings.push(format!("{} cut at {budget}: leftovers {leftovers:?}", f.id()));
            }
            // And the next, uninterrupted write goes through.
            match f.write(&b, &target, &write_opts(true)) {
                Ok(_) => {
                    let back = f.read(&root, &ReadOptions::default()).map(|s| slot_hashes(&s));
                    if back.as_ref().ok() != Some(&slot_hashes(&b)) {
                        findings.push(format!("{} cut at {budget}: the retry did not read back whole", f.id()));
                    }
                }
                Err(e) => findings.push(format!("{} cut at {budget}: the retry failed: {e}", f.id())),
            }
        }
    }
    report("cut-off writes", &findings);
}

#[test]
fn a_power_cut_between_the_two_renames_is_put_right() {
    for id in ["ps5-folder", "anyps5"] {
        let f = formats::by_id(id).unwrap();
        let (a, b) = writer_sets(f);
        let d = sandbox(&format!("swap-{id}"));
        let target = target_for(f, &d.join("target"));
        f.write(&a, &target, &write_opts(false)).unwrap();
        let root = f.plan(&a, &target).unwrap().readback_root;
        // The cut: SAVEDATA00 renamed away, the new copy only half staged.
        std::fs::rename(root.join("SAVEDATA00"), root.join(".SAVEDATA00.sbold")).unwrap();
        std::fs::create_dir_all(root.join(".SAVEDATA00.sbnew").join("data")).unwrap();
        std::fs::write(root.join(".SAVEDATA00.sbnew").join("data").join("save.bin"), b"half").unwrap();
        let rep = f.write(&b, &target, &write_opts(true)).unwrap();
        assert!(rep.notes.iter().any(|n| n.code == savebridge_core::Code::WRITE_RECOVERED), "{id}: {:?}", rep.notes);
        assert_eq!(slot_hashes(&f.read(&root, &ReadOptions::default()).unwrap()), slot_hashes(&b), "{id}");
        assert!(files_under(&d).iter().all(|p| !p.to_string_lossy().contains(".sb")), "{id}: {:?}", files_under(&d));
        // The cut after the second rename: the old copy is simply dropped.
        std::fs::create_dir_all(root.join(".SAVEDATA01.sbold")).unwrap();
        let rep = f.write(&a, &target, &write_opts(true)).unwrap();
        assert!(!rep.notes.iter().any(|n| n.code == savebridge_core::Code::WRITE_RECOVERED), "{id}");
        assert_eq!(slot_hashes(&f.read(&root, &ReadOptions::default()).unwrap()), slot_hashes(&a), "{id}");
        assert!(!root.join(".SAVEDATA01.sbold").exists(), "{id}");
    }
}

#[test]
fn a_busy_folder_says_who_holds_it() {
    let d = sandbox("busy-holder");
    formats::set_process_role("test runner");
    formats::set_lock_source(Some(Path::new("/saves/PPSA77821")));
    let held = formats::TargetLock::take(&d.join("t")).unwrap();
    let e = formats::TargetLock::take(&d.join("t")).err().expect("busy");
    formats::set_lock_source(None);
    assert_eq!(e.code, savebridge_core::Code::TARGET_BUSY);
    assert!(e.message.contains(&format!("process {}", std::process::id())), "{}", e.message);
    assert!(e.message.contains("converting /saves/PPSA77821"), "{}", e.message);
    assert!(e.message.contains("the SaveBridge"), "{}", e.message);
    assert_eq!(e.context.get("holder_pid").and_then(json::Value::as_u64), Some(std::process::id() as u64));
    drop(held);
}

#[test]
fn progress_follows_the_bytes_written() {
    let d = sandbox("progress");
    let src = d.join("src");
    let set = sample_set(0x33);
    formats::by_id("loose").unwrap().write(&set, &Target::new("loose", &src), &write_opts(false)).unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let s2 = seen.clone();
    savebridge_core::progress::set_sink(Some(Box::new(move |done, total| s2.lock().unwrap().push((done, total)))));
    let req = Request::new(&src, Target::new("scarlett", d.join("out").join("4D7F0D1E").join("saves")));
    let rep = convert::convert(&req, &mut |_| {});
    savebridge_core::progress::set_sink(None);
    rep.unwrap();
    let seen = seen.lock().unwrap();
    let total = set.total_size();
    assert!(seen.iter().any(|&(d, t)| t >= total && d < t), "a start below the total: {seen:?}");
    let last = *seen.iter().rev().find(|(_, t)| *t > 0).unwrap();
    assert_eq!(last.0, last.1, "ends at the total: {seen:?}");
    assert!(last.1 >= total);
    assert!(seen.windows(2).all(|w| w[1].0 >= w[0].0 || w[1].1 != w[0].1), "never goes back: {seen:?}");
}

/// Windows: a save the game still holds open is not replaced under it.
#[cfg(windows)]
#[test]
fn a_file_the_game_holds_open_stops_the_write() {
    let d = sandbox("in-use");
    let src = d.join("src");
    let set = sample_set(0x44);
    formats::by_id("loose").unwrap().write(&set, &Target::new("loose", &src), &write_opts(false)).unwrap();
    let out = d.join("out").join("4D7F0D1E").join("saves");
    let mut req = Request::new(&src, Target::new("scarlett", &out));
    convert::convert(&req, &mut |_| {}).unwrap();
    let held = files_under(&out).into_iter().find(|p| p.is_file() && p.file_name().map(|n| n != "manifest").unwrap_or(false)).unwrap();
    let game = std::fs::File::open(&held).unwrap();
    req.overwrite = true;
    let e = convert::convert(&req, &mut |_| {}).err().expect("refused while open");
    assert_eq!(e.code, savebridge_core::Code::TARGET_IN_USE, "{e:?}");
    drop(game);
    convert::convert(&req, &mut |_| {}).expect("goes through once closed");
}
