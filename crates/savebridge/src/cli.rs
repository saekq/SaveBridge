//! `savebridge` command line.

use std::path::{Path, PathBuf};

use savebridge_core::convert::{self, Event, Request};
use savebridge_core::error::{sb, Code, Result, SbError, Severity};
use savebridge_core::formats::{self, Target};
use savebridge_core::json::Value;
use savebridge_core::keys::KeyBundle;
use savebridge_core::util::human_bytes;
use savebridge_core::{locations, verify};

pub const HELP: &str = "\
SaveBridge — universal save translator for console-to-PC compatibility layers

USAGE
  savebridge                          open the app (same as `savebridge gui`)
  savebridge gui [--port N] [--no-open]
  savebridge detect <path>            which layouts a path holds
  savebridge scan [<folder>...] [--depth N]
                                      saves in the known places (and in the folders given)
  savebridge inspect <path> [--from F] [--keys K]
                                      slots, blobs, metadata and the confidence report
  savebridge verify <path> [--from F] [--keys K]
                                      the confidence report only (exit 1 if red)
  savebridge convert --source <path> --target <F> --out <path>
                     [--from F] [--opt key=value]... [--slot NAME]...
                     [--rename OLD=NEW]... [--rename-blob SLOT/OLD=NEW]...
                     [--overwrite] [--dry-run] [--no-backup] [--no-verify] [--keys K]
  savebridge export-sbif --source <path> --output <file.sbif> [--from F] [--keys K]
  savebridge targets                  the layouts, what they are and where they live
  savebridge backups                  backups SaveBridge made, newest first
  savebridge restore <backup folder>  put a backup back
  savebridge keys check <keys.json>   what a keys file holds (fingerprints only)
  savebridge profiles                 game profiles: built-in and yours, and any that were skipped
  savebridge profiles check <file>    check a game profile you wrote (see docs/PROFILES.md)
  savebridge errors                   the error codes and what to do about each
  savebridge selftest                 known-answer tests of the crypto in this build
  savebridge version

Add --json to any command for machine-readable output.

LAYOUTS (--from / --target)
  ps5-folder     decrypted PS5/PS4 save folder (save-manager export)       read/write
  ps5-pfs        raw encrypted sdimg_ image with your key (experimental)   read
  anyps5         AnyPS5 _sd folder beside the game                         read/write
  wgs            Xbox Game Pass store (containers.index)                   read/write
  scarlett       ScarlettPort runtime saves                                read/write
  leonida-d3d12  Leonida D3D12 runtime saves                               read/write
  xcl            ScarlettPort XCL runtime saves                            read/write
  gta6rt         Leonida recompiled runtime saves                          read/write
  loose          plain files, one folder per container                     read/write
  sbif           SaveBridge Intermediate Format file                       read/write

TARGET OPTIONS (--opt)
  scarlett/leonida-d3d12: scid=<config> (default \"default\"), user=<16 hex XUID>
  xcl: scid=<config>      ps5-folder: title_id=PPSA01234, account_id=<16 hex>, layout=flat,
                          keystone=generate (needs your keystone keys and passcode)
  wgs: package=<PFN!App> (only to make a new store)

Keys are never shipped with SaveBridge; a keys.json holds keys from your own console
(--keys, or the SAVEBRIDGE_KEYS environment variable). See docs/KEYS.md.
";

struct Args {
    pos: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

const VALUE_FLAGS: &[&str] = &[
    "--port", "--depth", "--from", "--keys", "--source", "--target", "--out", "--output", "--opt", "--slot", "--rename", "--rename-blob", "--host",
];

fn parse_args(raw: &[String]) -> std::result::Result<Args, String> {
    let mut pos = Vec::new();
    let mut flags = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let a = &raw[i];
        if let Some(stripped) = a.strip_prefix("--") {
            if let Some((k, v)) = stripped.split_once('=') {
                flags.push((format!("--{k}"), Some(v.to_string())));
            } else if VALUE_FLAGS.contains(&a.as_str()) {
                let v = raw.get(i + 1).ok_or_else(|| format!("{a} needs a value"))?;
                flags.push((a.clone(), Some(v.clone())));
                i += 1;
            } else {
                flags.push((a.clone(), None));
            }
        } else {
            pos.push(a.clone());
        }
        i += 1;
    }
    Ok(Args { pos, flags })
}

impl Args {
    fn has(&self, f: &str) -> bool {
        self.flags.iter().any(|(k, _)| k == f)
    }
    fn get(&self, f: &str) -> Option<&str> {
        self.flags.iter().rev().find(|(k, _)| k == f).and_then(|(_, v)| v.as_deref())
    }
    fn all(&self, f: &str) -> Vec<&str> {
        self.flags.iter().filter(|(k, _)| k == f).filter_map(|(_, v)| v.as_deref()).collect()
    }
}

/// `--keys K`, else the keys.json named by SAVEBRIDGE_KEYS (scripts, CI), else none.
fn load_keys(a: &Args) -> Result<KeyBundle> {
    match a.get("--keys").map(str::to_string).or_else(env_keys_path) {
        Some(p) => KeyBundle::load(Path::new(&p)),
        None => Ok(KeyBundle::default()),
    }
}

pub fn env_keys_path() -> Option<String> {
    std::env::var("SAVEBRIDGE_KEYS").ok().filter(|p| !p.trim().is_empty())
}

fn print_json(v: &Value) {
    println!("{}", v.to_string_pretty().trim_end());
}

fn sev_mark(s: Severity) -> &'static str {
    match s {
        Severity::Fatal | Severity::Error => "✗",
        Severity::Warning => "!",
        Severity::Info => "·",
    }
}

/// Entry point; returns the process exit code.
pub fn main(argv: Vec<String>) -> i32 {
    let raw: Vec<String> = argv.into_iter().skip(1).collect();
    let args = match parse_args(&raw) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("savebridge: {e}\n\n{HELP}");
            return 2;
        }
    };
    let json = args.has("--json");
    let cmd = args.pos.first().map(String::as_str).unwrap_or("gui");
    if args.has("--help") || args.has("-h") || cmd == "help" {
        print!("{HELP}");
        return 0;
    }
    if args.has("--version") || cmd == "version" {
        println!("savebridge {}", savebridge_core::VERSION);
        return 0;
    }
    let result = match cmd {
        "gui" => crate::server::run_gui(crate::server::GuiOptions {
            port: args.get("--port").and_then(|p| p.parse().ok()).unwrap_or(0),
            open: !args.has("--no-open"),
            exit_when_closed: false,
        }),
        "detect" => cmd_detect(&args, json),
        "scan" => cmd_scan(&args, json),
        "inspect" => cmd_inspect(&args, json, false),
        "verify" => cmd_inspect(&args, json, true),
        "convert" => cmd_convert(&args, json),
        "export-sbif" => cmd_export(&args, json),
        "targets" => cmd_targets(json),
        "backups" => cmd_backups(json),
        "restore" => cmd_restore(&args, json),
        "keys" => cmd_keys(&args, json),
        "profiles" => cmd_profiles(&args, json),
        "errors" => {
            if json {
                print_json(&savebridge_core::error::catalog());
            } else {
                for c in savebridge_core::error::Code::ALL {
                    println!("{:<28} {:<7} {}\n{:<36} → {}", c.as_str(), c.severity().as_str(), c.message(), "", c.suggestion());
                }
            }
            Ok(0)
        }
        "selftest" => cmd_selftest(json),
        other => Err(sb(Code::INVALID_ARGUMENT, format!("unknown command {other:?}; see `savebridge help`"))),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            if json {
                print_json(&e.to_json());
            } else {
                eprintln!("✗ {}: {}", e.code.as_str(), e.message);
                if e.context.as_obj().map(|m| !m.is_empty()).unwrap_or(false) {
                    eprintln!("  context: {}", e.context.to_string_compact());
                }
                eprintln!("  → {}", e.suggestion);
            }
            if e.code == Code::INVALID_ARGUMENT {
                2
            } else {
                1
            }
        }
    }
}

fn need_path(a: &Args, idx: usize, what: &str) -> Result<PathBuf> {
    a.pos.get(idx).map(PathBuf::from).ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("give {what}")))
}

fn cmd_detect(a: &Args, json: bool) -> Result<i32> {
    let p = need_path(a, 1, "a path")?;
    if !p.exists() {
        return Err(SbError::code(Code::NOT_FOUND).ctx("path", p.display().to_string()));
    }
    let found = formats::detect(&p);
    if json {
        print_json(&Value::Arr(found.iter().map(|d| d.to_json()).collect()));
    } else if found.is_empty() {
        println!("No supported save layout here.");
    } else {
        for d in &found {
            println!("{:>3}%  {:<14} {}  ({})", d.confidence, d.format, d.label, d.root.display());
        }
    }
    Ok(if found.is_empty() { 1 } else { 0 })
}

fn cmd_scan(a: &Args, json: bool) -> Result<i32> {
    let depth = a.get("--depth").and_then(|d| d.parse().ok()).unwrap_or(3);
    let mut found = locations::scan_known();
    for f in a.pos.iter().skip(1) {
        found.extend(locations::scan_folder(Path::new(f), depth));
    }
    if json {
        print_json(&Value::Arr(found.iter().map(|f| f.to_json()).collect()));
    } else if found.is_empty() {
        println!("No saves found in the known places{}.", if a.pos.len() > 1 { " or the folders given" } else { "" });
    } else {
        for f in &found {
            println!("{:<14} {:<36} {}\n{:<14} {}", f.detection.format, f.detection.label, f.origin, "", f.detection.root.display());
        }
    }
    Ok(0)
}

fn cmd_inspect(a: &Args, json: bool, only_verify: bool) -> Result<i32> {
    let p = need_path(a, 1, "a path")?;
    let keys = load_keys(a)?;
    let (set, report) = match convert::read(&p, a.get("--from"), &keys) {
        Ok(set) => {
            let r = verify::report(&set, &keys);
            (Some(set), r)
        }
        Err(e) if !only_verify => return Err(e),
        Err(e) => (None, verify::failed(&e)),
    };
    if json {
        let mut v = Value::obj().with("report", report.to_json());
        if let (Some(s), false) = (&set, only_verify) {
            v.set("save", s.summary_json());
        }
        print_json(&v);
    } else {
        if let (Some(s), false) = (&set, only_verify) {
            println!("{} · {} · {}", s.format, s.platform.as_str(), s.source_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
            let t = &s.title;
            for (k, v) in [("PS title", &t.ps_title_id), ("Xbox title", &t.xbox_title_id), ("Package", &t.package), ("SCID", &t.scid), ("Game", &t.name)] {
                if let Some(v) = v {
                    println!("  {k:<11} {v}");
                }
            }
            for slot in &s.slots {
                let disp = if slot.display_name.is_empty() || slot.display_name == slot.name { String::new() } else { format!(" — {}", slot.display_name) };
                println!("\n  ▸ {}{}  ({} blob(s), {})", slot.name, disp, slot.blobs.len(), human_bytes(slot.total_size()));
                for b in &slot.blobs {
                    println!("      {:<40} {:>10}  {}", b.name, human_bytes(b.size), &b.sha_hex()[..16]);
                }
                for b in &slot.system {
                    println!("      [system] {:<31} {:>10}", b.name, human_bytes(b.size));
                }
            }
            println!("\n  semantic hash {}", savebridge_core::util::hex(&s.semantic_hash()));
            println!();
        }
        println!("Confidence: {}% ({})", report.score, report.level());
        for c in &report.checks {
            let m = match c.status {
                verify::Status::Pass => "✓",
                verify::Status::Warn => "!",
                verify::Status::Fail => "✗",
                verify::Status::Skip => "–",
            };
            println!("  {m} {:<22} {}", c.label, c.detail);
        }
        for n in &report.notes {
            println!("  {} {} {}", sev_mark(n.severity), n.code.as_str(), n.message);
        }
    }
    Ok(if report.level() == "red" { 1 } else { 0 })
}

fn parse_kv(s: &str, what: &str) -> Result<(String, String)> {
    s.split_once('=').map(|(a, b)| (a.to_string(), b.to_string())).ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("{what} needs the form A=B, got {s:?}")))
}

fn request_from_args(a: &Args) -> Result<Request> {
    let source = a.get("--source").ok_or_else(|| sb(Code::INVALID_ARGUMENT, "convert needs --source"))?;
    let tfmt = a.get("--target").ok_or_else(|| sb(Code::INVALID_ARGUMENT, "convert needs --target"))?;
    let out = a.get("--out").ok_or_else(|| sb(Code::INVALID_ARGUMENT, "convert needs --out"))?;
    if formats::by_id(tfmt).is_none() {
        return Err(sb(Code::INVALID_ARGUMENT, format!("unknown target layout {tfmt:?}")));
    }
    let mut target = Target::new(tfmt, out);
    for o in a.all("--opt") {
        let (k, v) = parse_kv(o, "--opt")?;
        target.options.set(&k, v);
    }
    let mut req = Request::new(source, target);
    req.source_format = a.get("--from").map(str::to_string);
    let slots = a.all("--slot");
    if !slots.is_empty() {
        req.slots = Some(slots.iter().map(|s| s.to_string()).collect());
    }
    for r in a.all("--rename") {
        req.renames.push(parse_kv(r, "--rename")?);
    }
    for r in a.all("--rename-blob") {
        let (left, new) = parse_kv(r, "--rename-blob")?;
        let (slot, old) = left.split_once('/').ok_or_else(|| sb(Code::INVALID_ARGUMENT, "--rename-blob needs SLOT/OLD=NEW"))?;
        req.blob_renames.push((slot.to_string(), old.to_string(), new));
    }
    req.overwrite = a.has("--overwrite");
    req.dry_run = a.has("--dry-run");
    req.backup = !a.has("--no-backup");
    req.verify = !a.has("--no-verify");
    req.keys = load_keys(a)?;
    Ok(req)
}

fn cmd_convert(a: &Args, json: bool) -> Result<i32> {
    use std::io::IsTerminal;
    let req = request_from_args(a)?;
    // On a terminal, a write of more than a few megabytes shows how far it is.
    let live = !json && std::io::stderr().is_terminal();
    if live {
        savebridge_core::progress::set_sink(Some(Box::new(|done, total| {
            if total >= 8 << 20 {
                eprint!("\r  {:>3}%  {} of {}   ", done * 100 / total.max(1), savebridge_core::util::human_bytes(done), savebridge_core::util::human_bytes(total));
                if done >= total {
                    eprintln!();
                }
            }
        })));
    }
    let result = convert::convert(&req, &mut |e| {
        if !json {
            match e {
                Event::Stage { label, .. } => println!("→ {label}"),
                Event::Detail(d) => println!("  {d}"),
                Event::Note(n) => println!("  {} {} {}", sev_mark(n.severity), n.code.as_str(), n.message),
            }
        }
    });
    if live {
        savebridge_core::progress::set_sink(None);
    }
    let report = result?;
    if json {
        print_json(&report.to_json());
    } else {
        for (from, to) in &report.mapping {
            if from == to {
                println!("  {from}");
            } else {
                println!("  {from} → {to}");
            }
        }
        if report.dry_run {
            println!("Dry run: nothing written. {} existing item(s) would be replaced.", report.plan.touches.len());
        } else {
            println!("✓ Written to {}", report.plan.readback_root.display());
            if let Some(b) = &report.backup_dir {
                println!("  backup: {}", b.display());
            }
            match report.verified {
                Some(true) => println!("  verification: PASSED (semantic hash {})", &report.readback_hash.clone().unwrap_or_default()[..16]),
                Some(false) => println!("  verification: FAILED"),
                None => println!("  verification: skipped"),
            }
        }
    }
    Ok(0)
}

fn cmd_export(a: &Args, json: bool) -> Result<i32> {
    let source = a.get("--source").or(a.pos.get(1).map(String::as_str)).ok_or_else(|| sb(Code::INVALID_ARGUMENT, "export-sbif needs --source"))?;
    let output = a.get("--output").or(a.get("--out")).ok_or_else(|| sb(Code::INVALID_ARGUMENT, "export-sbif needs --output"))?;
    let keys = load_keys(a)?;
    let set = convert::read(Path::new(source), a.get("--from"), &keys)?;
    savebridge_core::sbif::write_file(&set, Path::new(output))?;
    let back = savebridge_core::sbif::read_file(Path::new(output), true)?;
    let ok = back.semantic_hash() == set.semantic_hash();
    if json {
        print_json(&Value::obj().with("output", output).with("verified", ok).with("semantic_hash", savebridge_core::util::hex(&set.semantic_hash())));
    } else {
        println!("✓ {output}: {} slot(s), {} — verified {}", set.slots.len(), human_bytes(set.total_size()), if ok { "OK" } else { "FAILED" });
    }
    Ok(if ok { 0 } else { 1 })
}

fn cmd_targets(json: bool) -> Result<i32> {
    let cat = formats::catalog();
    if json {
        print_json(&cat);
    } else {
        for f in formats::all() {
            println!("{:<14} {:<40} {}", f.id(), f.name(), if f.can_write() { "read/write" } else { "read only" });
            println!("{:<14} {}", "", f.about());
            if f.can_write() {
                println!("{:<14} target: {}", "", f.target_hint());
            }
            for l in f.default_locations() {
                println!("{:<14} usual place: {}", "", l.display());
            }
            println!();
        }
    }
    Ok(0)
}

fn cmd_backups(json: bool) -> Result<i32> {
    let list = convert::list_backups();
    if json {
        print_json(&Value::Arr(list));
    } else if list.is_empty() {
        println!("No backups yet ({}).", savebridge_core::util::savebridge_home().join("backups").display());
    } else {
        for b in list {
            println!("{}  {}  {} item(s)", b.str_or("created", ""), b.str_or("path", ""), b.get("entries").and_then(Value::as_arr).map(Vec::len).unwrap_or(0));
        }
    }
    Ok(0)
}

fn cmd_restore(a: &Args, json: bool) -> Result<i32> {
    let p = need_path(a, 1, "a backup folder")?;
    let restored = convert::restore(&p)?;
    if json {
        print_json(&Value::obj().with("restored", Value::Arr(restored.iter().map(|p| Value::from(p.display().to_string())).collect())));
    } else {
        for r in &restored {
            println!("✓ restored {}", r.display());
        }
    }
    Ok(0)
}

fn cmd_keys(a: &Args, json: bool) -> Result<i32> {
    if a.pos.get(1).map(String::as_str) != Some("check") {
        return Err(sb(Code::INVALID_ARGUMENT, "usage: savebridge keys check <keys.json>"));
    }
    let p = need_path(a, 2, "a keys.json")?;
    let k = KeyBundle::load(&p)?;
    if json {
        print_json(&k.status_json());
    } else {
        println!("{} — keys are shown by fingerprint only", p.display());
        for item in k.status_json().get("keys").and_then(Value::as_arr).into_iter().flatten() {
            let loaded = item.get("loaded").and_then(Value::as_bool).unwrap_or(false);
            println!(
                "  {} {:<26} {}{}",
                if loaded { "✓" } else { "–" },
                item.str_or("name", ""),
                item.str_or("purpose", ""),
                item.get("fingerprint").and_then(Value::as_str).map(|f| format!("  [{f}]")).unwrap_or_default()
            );
        }
        for v in &k.vaults {
            println!("  ✓ vault {:<20} [{}]", v.0, savebridge_core::keys::fingerprint(&v.1));
        }
    }
    Ok(0)
}

fn cmd_profiles(a: &Args, json: bool) -> Result<i32> {
    if a.pos.get(1).map(String::as_str) == Some("check") {
        let path = need_path(a, 2, "the profile file to check")?;
        return match savebridge_core::profiles::check_file(&path) {
            Ok(p) => {
                if json {
                    print_json(&Value::obj().with("ok", true).with("profile", p.to_json()));
                } else {
                    println!("✓ {} ({}): {} title id(s), {} field map(s)", p.name, p.id, p.ps_title_ids.len() + usize::from(p.xbox_title_id.is_some()), p.fields.len());
                }
                Ok(0)
            }
            Err(reason) => {
                if json {
                    print_json(&Value::obj().with("ok", false).with("reason", reason.as_str()));
                } else {
                    eprintln!("✗ {}: {reason}", path.display());
                }
                Ok(1)
            }
        };
    }
    let (all, problems) = savebridge_core::profiles::load();
    if json {
        print_json(
            &Value::obj()
                .with("profiles", Value::Arr(all.iter().map(|p| p.to_json()).collect()))
                .with("problems", Value::Arr(problems.iter().map(|p| p.to_json()).collect()))
                .with("folder", savebridge_core::profiles::user_dir().display().to_string()),
        );
    } else {
        println!("Your profiles live in {}", savebridge_core::profiles::user_dir().display());
        for p in &all {
            let mut ids: Vec<String> = p.ps_title_ids.clone();
            ids.extend(p.xbox_title_id.clone());
            ids.extend(p.package.clone());
            println!("  {:<32} {:<9} {}", p.name, p.source, ids.join(", "));
        }
        for pr in &problems {
            println!("  ✗ {}: {}", pr.path.display(), pr.reason);
        }
    }
    Ok(if problems.is_empty() { 0 } else { 1 })
}

fn cmd_selftest(json: bool) -> Result<i32> {
    #[allow(unused_mut)]
    let mut results: Vec<(&str, bool)> = savebridge_core::crypto::self_test();
    #[cfg(windows)]
    {
        results.push(("Windows folder dialog (IFileOpenDialog, not shown)", crate::win::dialog_self_test().is_ok()));
        let round = crate::launch::protect("selftest").and_then(|b| crate::launch::unprotect(&b));
        results.push(("Windows DPAPI round trip for this user", round.as_deref() == Some("selftest")));
    }
    let ok = results.iter().all(|(_, r)| *r);
    if json {
        print_json(&Value::obj().with("ok", ok).with("tests", Value::Arr(results.iter().map(|(n, r)| Value::obj().with("name", *n).with("ok", *r)).collect())).with(
            "keys",
            "This build embeds no vendor keys; the only constants in its crypto are the public test vectors above.",
        ));
    } else {
        for (n, r) in &results {
            println!("{} {n}", if *r { "✓" } else { "✗" });
        }
        println!("{}", if ok { "All checks passed." } else { "A check FAILED: do not use this build, and please report it." });
        println!("This build embeds no vendor keys; the only constants in its crypto are the public test vectors above.");
    }
    Ok(if ok { 0 } else { 1 })
}
