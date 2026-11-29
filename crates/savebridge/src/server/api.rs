//! The JSON API the UI calls. Bodies are JSON; errors are SaveBridge's
//! structured errors (`{"error": CODE, ...}`) with HTTP 400.

use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use savebridge_core::convert::{self, Request as ConvReq};
use savebridge_core::error::{sb, Code, Result, SbError};
use savebridge_core::formats::{self, Format as _, Target};
use savebridge_core::json::{self, Value};
use savebridge_core::keys::KeyBundle;
use savebridge_core::model::SaveSet;
use savebridge_core::util::{human_bytes, now_unix, safe_join, savebridge_home, stamp};
use savebridge_core::{locations, profiles, verify};

use super::http::{read_body, Request, Response};
use super::{jobs, lock, State};
use crate::settings::Settings;

const MAX_JSON: usize = 8 << 20;
const MAX_UPLOAD_FILE: usize = 1100 << 20;

fn ok(v: Value) -> Response {
    Response::json(200, &v)
}

fn err(e: &SbError) -> Response {
    Response::json(400, &e.to_json())
}

/// The answer to a request whose handler panicked.
pub fn internal_error() -> Response {
    Response::json(500, &SbError::code(Code::INTERNAL).to_json())
}

/// Profiles, the files that were skipped, and where yours live.
fn profiles_json() -> Value {
    let (all, problems) = profiles::load();
    Value::obj()
        .with("profiles", Value::Arr(all.iter().map(|p| p.to_json()).collect()))
        .with("problems", Value::Arr(problems.iter().map(|p| p.to_json()).collect()))
        .with("folder", profiles::user_dir().display().to_string())
}

fn body_json(req: &Request, body: &mut BufReader<TcpStream>) -> Result<Value> {
    let b = read_body(body, req.content_length, MAX_JSON).map_err(|e| sb(Code::INVALID_ARGUMENT, format!("request body: {e}")))?;
    if b.is_empty() {
        return Ok(Value::obj());
    }
    json::parse_bytes(&b).map_err(|e| sb(Code::INVALID_ARGUMENT, e.to_string()))
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn need_path(v: &Value, k: &str) -> Result<PathBuf> {
    s(v, k).map(PathBuf::from).ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("missing {k}")))
}

pub fn dispatch(state: &Arc<State>, req: &Request, body: &mut BufReader<TcpStream>) -> Response {
    let r = (|| -> Result<Response> {
        Ok(match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/info") => ok(info(state)),
            ("POST", "/api/heartbeat") => {
                *lock(&state.heartbeat) = Some(Instant::now());
                ok(Value::obj().with("ok", true).with("jobs_running", jobs::running(&state.jobs)))
            }
            ("POST", "/api/quit") => {
                state.quit.store(true, std::sync::atomic::Ordering::SeqCst);
                ok(Value::obj().with("ok", true))
            }
            ("POST", "/api/scan") => ok(scan(state, &body_json(req, body)?)),
            ("POST", "/api/detect") => {
                let p = need_path(&body_json(req, body)?, "path")?;
                ok(Value::Arr(formats::detect(&p).iter().map(|d| d.to_json()).collect()))
            }
            ("POST", "/api/inspect") => ok(inspect(state, &body_json(req, body)?)?),
            ("GET", "/api/icon") => icon(state, req)?,
            ("POST", "/api/hex") => ok(hexdump(state, &body_json(req, body)?)?),
            ("POST", "/api/preview") => {
                let r = conv_request(state, &body_json(req, body)?)?;
                ok(convert::preview(&r)?)
            }
            ("POST", "/api/convert") => {
                let v = body_json(req, body)?;
                let list: Vec<Value> = match v.get("batch").and_then(Value::as_arr) {
                    Some(a) => a.clone(),
                    None => vec![v.clone()],
                };
                let mut reqs = Vec::new();
                for item in &list {
                    reqs.push(conv_request(state, item)?);
                }
                lock(&state.cache).clear();
                let id = jobs::spawn_convert(&state.jobs, reqs);
                ok(Value::obj().with("job", id))
            }
            ("POST", "/api/export-sbif") => {
                let v = body_json(req, body)?;
                let src = need_path(&v, "path")?;
                let out = match s(&v, "output") {
                    Some(o) => PathBuf::from(o),
                    None => savebridge_home().join("exports").join(format!("{}-{}.sbif", stamp(now_unix()), src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "save".into()))),
                };
                if let Some(p) = out.parent() {
                    std::fs::create_dir_all(p).map_err(|e| SbError::io(e, p))?;
                }
                let keys = lock(&state.keys).clone();
                let id = jobs::spawn_export(&state.jobs, src, s(&v, "format").map(str::to_string), out, keys);
                ok(Value::obj().with("job", id))
            }
            ("GET", "/api/job") => {
                let id = req.q("id").unwrap_or("");
                let since = req.q("since").and_then(|s| s.parse().ok()).unwrap_or(0);
                let job = lock(&state.jobs).get(id).cloned().ok_or_else(|| sb(Code::NOT_FOUND, "no such job"))?;
                let j = lock(&job);
                ok(j.to_json(since))
            }
            ("GET", "/api/backups") => ok(Value::Arr(convert::list_backups())),
            ("GET", "/api/profiles") => ok(profiles_json()),
            ("POST", "/api/profiles/name") => {
                let v = body_json(req, body)?;
                let naming = profiles::Naming {
                    name: s(&v, "name").unwrap_or("").to_string(),
                    ps_title_id: s(&v, "ps_title_id").map(str::to_string),
                    xbox_title_id: s(&v, "xbox_title_id").map(str::to_string),
                    package: s(&v, "package").map(str::to_string),
                };
                let p = profiles::name_game(&naming)?;
                lock(&state.cache).clear();
                ok(Value::obj().with("profile", p.to_json()).with("all", profiles_json()))
            }
            ("POST", "/api/profiles/folder") => {
                let dir = profiles::user_dir();
                std::fs::create_dir_all(&dir).map_err(|e| SbError::io(e, &dir))?;
                crate::launch::reveal(&dir);
                ok(Value::obj().with("folder", dir.display().to_string()))
            }
            ("POST", "/api/restore") => {
                let p = need_path(&body_json(req, body)?, "path")?;
                if !p.starts_with(savebridge_home().join("backups")) {
                    return Err(sb(Code::INVALID_ARGUMENT, "only SaveBridge's own backups can be restored here"));
                }
                let restored = convert::restore(&p)?;
                lock(&state.cache).clear();
                ok(Value::obj().with("restored", Value::Arr(restored.iter().map(|p| Value::from(p.display().to_string())).collect())))
            }
            ("POST", "/api/keys") => ok(keys(state, &body_json(req, body)?)?),
            ("GET", "/api/settings") => ok(lock(&state.settings).to_json()),
            ("POST", "/api/settings") => {
                let v = body_json(req, body)?;
                let st = Settings::from_json(&v);
                st.save().map_err(|e| SbError::io(e, &crate::settings::path()))?;
                *lock(&state.settings) = st.clone();
                ok(st.to_json())
            }
            ("POST", "/api/pick-folder") => {
                let v = body_json(req, body)?;
                match crate::launch::pick_folder(s(&v, "title").unwrap_or("Choose a folder")) {
                    None => ok(Value::obj().with("supported", false)),
                    Some(p) => ok(Value::obj().with("supported", true).with("path", p.map(|p| p.display().to_string()))),
                }
            }
            ("POST", "/api/list-dir") => ok(list_dir(&body_json(req, body)?)?),
            ("POST", "/api/reveal") => {
                let p = need_path(&body_json(req, body)?, "path")?;
                let p = if p.exists() { p } else { p.ancestors().find(|a| a.exists()).map(Path::to_path_buf).unwrap_or(p) };
                crate::launch::reveal(&p);
                ok(Value::obj().with("ok", true))
            }
            ("POST", "/api/upload/start") => {
                let v = body_json(req, body)?;
                let name: String = s(&v, "name").unwrap_or("dropped").chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).take(60).collect();
                let id = savebridge_core::util::hex(&savebridge_core::util::random_bytes(8));
                let dir = savebridge_home().join("imports").join(format!("{}-{name}", stamp(now_unix())));
                std::fs::create_dir_all(&dir).map_err(|e| SbError::io(e, &dir))?;
                lock(&state.uploads).insert(id.clone(), dir.clone());
                ok(Value::obj().with("session", id).with("dir", dir.display().to_string()))
            }
            ("PUT", "/api/upload/file") => {
                let dir = lock(&state.uploads).get(req.q("session").unwrap_or("")).cloned().ok_or_else(|| sb(Code::NOT_FOUND, "no such upload"))?;
                let rel = req.q("path").unwrap_or("");
                let dest = safe_join(&dir, rel).ok_or_else(|| sb(Code::INVALID_ARGUMENT, format!("bad path {rel:?}")))?;
                if req.content_length > MAX_UPLOAD_FILE {
                    return Err(sb(Code::INVALID_ARGUMENT, "file too large to drop; choose its folder instead"));
                }
                if let Some(p) = dest.parent() {
                    std::fs::create_dir_all(p).map_err(|e| SbError::io(e, p))?;
                }
                let mut f = std::fs::File::create(&dest).map_err(|e| SbError::io(e, &dest))?;
                let mut left = req.content_length;
                let mut buf = vec![0u8; 1 << 16];
                while left > 0 {
                    let n = body.read(&mut buf[..left.min(1 << 16)])?;
                    if n == 0 {
                        return Err(sb(Code::IO_ERROR, "upload ended early"));
                    }
                    f.write_all(&buf[..n])?;
                    left -= n;
                }
                ok(Value::obj().with("ok", true))
            }
            ("POST", "/api/upload/finish") => {
                let v = body_json(req, body)?;
                let dir = lock(&state.uploads).remove(s(&v, "session").unwrap_or("")).ok_or_else(|| sb(Code::NOT_FOUND, "no such upload"))?;
                // a single dropped folder: use it as the root
                let entries: Vec<_> = savebridge_core::util::read_dir_sorted(&dir).unwrap_or_default();
                let root = if entries.len() == 1 && entries[0].path().is_dir() { entries[0].path() } else { dir.clone() };
                let found = locations::scan_folder(&root, 3);
                ok(Value::obj().with("path", root.display().to_string()).with("found", Value::Arr(found.iter().map(|f| f.to_json()).collect())))
            }
            ("GET", "/api/errors") => ok(savebridge_core::error::catalog()),
            ("POST", "/api/selftest") => {
                let r = savebridge_core::crypto::self_test();
                ok(Value::Arr(r.iter().map(|(n, k)| Value::obj().with("name", *n).with("ok", *k)).collect()))
            }
            _ => Response::text(404, "no such endpoint"),
        })
    })();
    match r {
        Ok(resp) => resp,
        Err(e) => err(&e),
    }
}

fn info(state: &State) -> Value {
    Value::obj()
        .with("version", savebridge_core::VERSION)
        .with("os", std::env::consts::OS)
        .with("home", savebridge_home().display().to_string())
        .with("gui_mode", state.gui_mode)
        .with("formats", formats::catalog())
        .with("profiles", Value::Arr(profiles::all().iter().map(|p| p.to_json()).collect()))
        .with("profile_problems", Value::Arr(profiles::load().1.iter().map(|p| p.to_json()).collect()))
        .with("profiles_folder", profiles::user_dir().display().to_string())
        .with("targets", locations::default_targets())
        .with("settings", lock(&state.settings).to_json())
        .with("keys", key_status(state))
        .with("errors", savebridge_core::error::catalog())
        .with("can_pick_folder", cfg!(windows))
}

fn key_status(state: &State) -> Value {
    lock(&state.keys)
        .status_json()
        .with("can_remember", crate::launch::can_protect())
        .with("remembered", remembered_path().is_file())
}

fn remembered_path() -> PathBuf {
    savebridge_home().join("keys.dpapi")
}

/// Keys remembered with DPAPI on an earlier run, if any.
pub fn remembered_keys() -> Option<KeyBundle> {
    let blob = std::fs::read_to_string(remembered_path()).ok()?;
    let text = crate::launch::unprotect(&blob)?;
    KeyBundle::from_json(&json::parse(&text).ok()?).ok()
}

fn keys(state: &State, v: &Value) -> Result<Value> {
    match s(v, "action").unwrap_or("status") {
        "load_file" => {
            let k = KeyBundle::load(&need_path(v, "path")?)?;
            lock(&state.keys).merge(&k);
            if lock(&state.keys).source.is_none() {
                lock(&state.keys).source = k.source;
            }
        }
        "load_json" => {
            let text = s(v, "text").ok_or_else(|| sb(Code::INVALID_ARGUMENT, "missing text"))?;
            let k = KeyBundle::from_json(&json::parse(text).map_err(|e| sb(Code::INVALID_ARGUMENT, e.to_string()))?)?;
            lock(&state.keys).merge(&k);
        }
        "set" => {
            // keys typed into the Key Manager: {"fields": {"pfs_ekpfs": "hex", ...}}
            let fields = v.get("fields").and_then(Value::as_obj).ok_or_else(|| sb(Code::INVALID_ARGUMENT, "missing fields"))?;
            let mut cur = lock(&state.keys);
            let mut merged = cur.to_json_secret();
            let mut ps = merged.get("ps").cloned().unwrap_or_else(Value::obj);
            for (k, val) in fields {
                match val.as_str().map(str::trim) {
                    Some("") | None => {
                        if let Value::Obj(m) = &mut ps {
                            m.retain(|(n, _)| n != k);
                        }
                    }
                    Some(x) => ps.set(k, x),
                }
            }
            merged.set("ps", ps);
            let mut fresh = KeyBundle::from_json(&merged)?;
            fresh.source = cur.source.clone();
            *cur = fresh;
        }
        "passcode" => {
            lock(&state.keys).passcode = s(v, "passcode").map(str::to_string);
        }
        "clear" => {
            *lock(&state.keys) = KeyBundle::default();
        }
        "remember" => {
            let text = lock(&state.keys).to_json_secret().to_string_compact();
            let blob = crate::launch::protect(&text).ok_or_else(|| sb(Code::UNSUPPORTED, "remembering keys needs Windows (DPAPI)"))?;
            savebridge_core::util::write_atomic(&remembered_path(), blob.as_bytes()).map_err(|e| SbError::io(e, &remembered_path()))?;
        }
        "forget" => {
            let _ = std::fs::remove_file(remembered_path());
        }
        "status" => {}
        other => return Err(sb(Code::INVALID_ARGUMENT, format!("unknown key action {other:?}"))),
    }
    lock(&state.cache).clear();
    Ok(key_status(state))
}

fn scan(state: &State, v: &Value) -> Value {
    let settings = lock(&state.settings).clone();
    // {"known": false, "folders": [...]} looks only in those folders (Add saves);
    // the default is every known place plus the watched folders
    let known = v.get("known").and_then(Value::as_bool).unwrap_or(true);
    let mut found = if known { locations::scan_known() } else { Vec::new() };
    let mut folders: Vec<(String, &str)> = Vec::new();
    if known {
        folders.extend(settings.watch_folders.iter().map(|f| (f.clone(), "watched")));
        folders.extend(settings.anyps5_games.iter().map(|f| (f.clone(), "AnyPS5 game")));
    }
    if let Some(extra) = v.get("folders").and_then(Value::as_arr) {
        folders.extend(extra.iter().filter_map(Value::as_str).map(|f| (f.to_string(), "folder")));
    }
    for (f, why) in folders {
        for item in locations::scan_folder(Path::new(&f), settings.scan_depth) {
            if !found.iter().any(|x| x.detection.root == item.detection.root && x.detection.format == item.detection.format) {
                let mut item = item;
                item.origin = format!("{why}: {f}");
                found.push(item);
            }
        }
    }
    let items: Vec<Value> = found
        .iter()
        .map(|f| {
            let mut j = f.to_json();
            // a quick summary for the library card (cached read)
            if let Ok(set) = cached_read(state, &f.detection.root, Some(f.detection.format)) {
                j.set("summary", card_summary(&set));
            }
            j
        })
        .collect();
    Value::Arr(items)
}

fn card_summary(set: &SaveSet) -> Value {
    let newest = set.slots.iter().filter_map(|s| s.modified).max();
    let title = set.title.name.clone().or_else(|| profiles::match_set(set).map(|p| p.name)).or_else(|| set.title.ps_title_id.clone()).or_else(|| set.title.xbox_title_id.clone()).or_else(|| set.title.package.clone());
    Value::obj()
        .with("title", title)
        .with("platform", set.platform.as_str())
        .with("slots", set.slots.len())
        .with("size", set.total_size())
        .with("size_text", human_bytes(set.total_size()))
        .with("modified", newest)
        .with("slot_names", set.slots.iter().take(6).map(|s| if s.display_name.is_empty() { s.name.clone() } else { s.display_name.clone() }).collect::<Vec<_>>())
        .with("has_icon", set.slots.iter().any(|s| s.icon().is_some()))
}

fn cache_key(path: &Path, format: Option<&str>) -> String {
    format!("{}|{}", format.unwrap_or("auto"), path.display())
}

fn cached_read(state: &State, path: &Path, format: Option<&str>) -> Result<Arc<SaveSet>> {
    let key = cache_key(path, format);
    if let Some((t, set)) = lock(&state.cache).get(&key) {
        if t.elapsed() < Duration::from_secs(30) {
            return Ok(set.clone());
        }
    }
    let keys = lock(&state.keys).clone();
    let set = Arc::new(convert::read(path, format, &keys)?);
    lock(&state.cache).insert(key, (Instant::now(), set.clone()));
    Ok(set)
}

fn inspect(state: &State, v: &Value) -> Result<Value> {
    let p = need_path(v, "path")?;
    let format = s(v, "format");
    if s(v, "fresh").is_some() || v.get("fresh").and_then(Value::as_bool).unwrap_or(false) {
        lock(&state.cache).remove(&cache_key(&p, format));
    }
    let keys = lock(&state.keys).clone();
    let detections = Value::Arr(formats::detect(&p).iter().map(|d| d.to_json()).collect());
    match cached_read(state, &p, format) {
        Ok(set) => {
            let report = verify::report(&set, &keys);
            let profile = profiles::match_set(&set);
            Ok(Value::obj()
                .with("ok", true)
                .with("save", set.summary_json())
                .with("report", report.to_json())
                .with("detections", detections)
                .with("profile", profile.map(|p| p.to_json())))
        }
        Err(e) => {
            let report = verify::failed(&e);
            let mut out = Value::obj().with("ok", false).with("error", e.to_json()).with("report", report.to_json()).with("detections", detections);
            if format == Some("ps5-pfs") || formats::ps5_pfs::PS5_PFS.detect(&p).is_some() {
                out.set("pfs_images", formats::ps5_pfs::inspect(&p));
            }
            Ok(out)
        }
    }
}

fn find_blob<'a>(set: &'a SaveSet, slot: &str, blob: &str, system: bool) -> Result<&'a savebridge_core::Blob> {
    let s = set.slot(slot).ok_or_else(|| sb(Code::NOT_FOUND, format!("no slot {slot:?}")))?;
    let list = if system { &s.system } else { &s.blobs };
    list.iter().find(|b| b.name == blob).ok_or_else(|| sb(Code::NOT_FOUND, format!("no blob {blob:?}")))
}

fn icon(state: &State, req: &Request) -> Result<Response> {
    let p = PathBuf::from(req.q("path").unwrap_or(""));
    let set = cached_read(state, &p, req.q("format").filter(|f| !f.is_empty()))?;
    let slot = req.q("slot").and_then(|n| set.slot(n)).or_else(|| set.slots.iter().find(|s| s.icon().is_some()));
    let icon = slot.and_then(|s| s.icon()).ok_or_else(|| sb(Code::NOT_FOUND, "no icon"))?;
    let data = icon.read()?;
    let ct = if data.starts_with(b"\x89PNG") { "image/png" } else { "application/octet-stream" };
    let mut r = Response::new(200, ct, data);
    r.headers.push(("Content-Security-Policy", "default-src 'none'".into()));
    Ok(r)
}

/// Fields worth pointing at in a hex view.
fn highlights(name: &str, data: &[u8]) -> Vec<Value> {
    let h = |off: usize, len: usize, label: &str| Value::obj().with("offset", off).with("length", len).with("label", label);
    let n = name.to_ascii_lowercase();
    if n.ends_with("keystone") && data.starts_with(b"keystone") {
        return vec![h(0, 8, "magic"), h(8, 2, "type (2 PS4, 3 PS5)"), h(10, 2, "version"), h(0x20, 32, "passcode digest"), h(0x40, 32, "keystone digest")];
    }
    if n.ends_with("param.sfo") && data.starts_with(b"\0PSF") {
        return vec![h(0, 4, "magic"), h(4, 4, "version"), h(8, 4, "key table"), h(12, 4, "data table"), h(16, 4, "entries")];
    }
    if data.len() >= 0x380 && savebridge_core::util::le_u64(data, 8) == Some(savebridge_core::ps::pfs::FORMAT) {
        return vec![h(0, 8, "version"), h(8, 8, "format 20130315"), h(0x1C, 2, "mode"), h(0x20, 4, "block size"), h(0x48, 8, "superroot inode"), h(0x370, 16, "key seed")];
    }
    if data.starts_with(b"ASAV") {
        return vec![h(0, 4, "ASAV"), h(8, 4, "kind"), h(0x20, 8, "time"), h(0x28, 256, "title (UTF-16)"), h(0x128, 56, "slot name"), h(0x160, 4, "checksum (algorithm unknown)")];
    }
    if data.starts_with(b"JSAV") {
        return vec![h(0, 4, "JSAV"), h(4, 4, "version"), h(8, 4, "code blocks"), h(12, 4, "script blocks")];
    }
    Vec::new()
}

fn hexdump(state: &State, v: &Value) -> Result<Value> {
    let offset = v.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let length = v.get("length").and_then(Value::as_u64).unwrap_or(4096).min(64 * 1024) as usize;
    if v.get("raw").and_then(Value::as_bool).unwrap_or(false) {
        // a file itself: only a PS5 save image (sdimg_*), whose header is
        // plaintext. Other files are read through their save, never by path.
        let p = need_path(v, "path")?;
        let is_image = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().starts_with("sdimg_")) && p.is_file();
        if !is_image {
            return Err(sb(Code::INVALID_ARGUMENT, "only PS5 save images (sdimg_ files) can be viewed as raw bytes"));
        }
        let mut f = std::fs::File::open(&p).map_err(|e| SbError::io(e, &p))?;
        let total = f.metadata()?.len();
        use std::io::Seek;
        f.seek(std::io::SeekFrom::Start(offset as u64))?;
        let mut buf = vec![0u8; length.min(total.saturating_sub(offset as u64) as usize)];
        f.read_exact(&mut buf)?;
        let mut head = vec![0u8; 0x380.min(total as usize)];
        f.seek(std::io::SeekFrom::Start(0))?;
        let _ = f.read_exact(&mut head);
        let hl = if offset == 0 { highlights(&p.display().to_string(), &head) } else { Vec::new() };
        return Ok(dump(&buf, offset, total, hl));
    }
    {
        let p = need_path(v, "path")?;
        let set = cached_read(state, &p, s(v, "format"))?;
        let b = find_blob(&set, s(v, "slot").unwrap_or(""), s(v, "blob").unwrap_or(""), v.get("system").and_then(Value::as_bool).unwrap_or(false))?;
        // Only the page asked for, and the first megabyte for the summary:
        // paging through a 2 GB blob must not read 2 GB per page.
        let page = b.data.read_range(offset as u64, length)?;
        let head = b.data.read_range(0, 1 << 20)?;
        let mut hl = if offset == 0 { highlights(&b.name, &head) } else { Vec::new() };
        if offset == 0 {
            // The game's own fields, from its profile (yours or built-in).
            if let Some(p) = profiles::match_set(&set) {
                for f in p.fields.iter().filter(|f| f.applies_to(&b.name) && f.at < b.size) {
                    let label = if f.note.is_empty() { format!("{} ({})", f.name, f.kind) } else { format!("{} ({}): {}", f.name, f.kind, f.note) };
                    hl.push(Value::obj().with("offset", f.at).with("length", f.size.min(b.size - f.at)).with("label", label));
                }
            }
        }
        let mut out = dump(&page, offset, b.size, hl);
        if let Some(p) = savebridge_core::rage::recognize(&head) {
            out.set("payload", p.to_json());
        }
        out.set("entropy", (savebridge_core::util::entropy(&head) * 100.0).round() / 100.0);
        Ok(out)
    }
}

fn dump(slice: &[u8], offset: usize, total: u64, highlights: Vec<Value>) -> Value {
    let rows: Vec<Value> = slice
        .chunks(16)
        .enumerate()
        .map(|(i, c)| {
            let hexs: Vec<String> = c.iter().map(|b| format!("{b:02x}")).collect();
            let ascii: String = c.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
            Value::obj().with("offset", offset + i * 16).with("hex", hexs.join(" ")).with("ascii", ascii)
        })
        .collect();
    Value::obj().with("total", total).with("offset", offset).with("rows", Value::Arr(rows)).with("highlights", Value::Arr(highlights))
}

fn conv_request(state: &State, v: &Value) -> Result<ConvReq> {
    let source = need_path(v, "source")?;
    let t = v.get("target").ok_or_else(|| sb(Code::INVALID_ARGUMENT, "missing target"))?;
    let format = s(t, "format").ok_or_else(|| sb(Code::INVALID_ARGUMENT, "missing target format"))?;
    if formats::by_id(format).is_none() {
        return Err(sb(Code::INVALID_ARGUMENT, format!("unknown target {format:?}")));
    }
    let mut target = Target::new(format, need_path(t, "path")?);
    if let Some(Value::Obj(m)) = t.get("options") {
        for (k, val) in m {
            if let Some(x) = val.as_str().filter(|x| !x.is_empty()) {
                target.options.set(k, x);
            }
        }
    }
    let mut r = ConvReq::new(source, target);
    r.source_format = s(v, "source_format").map(str::to_string);
    if let Some(a) = v.get("slots").and_then(Value::as_arr) {
        r.slots = Some(a.iter().filter_map(Value::as_str).map(str::to_string).collect());
    }
    for x in v.get("renames").and_then(Value::as_arr).into_iter().flatten() {
        if let (Some(a), Some(b)) = (s(x, "from"), s(x, "to")) {
            if a != b {
                r.renames.push((a.to_string(), b.to_string()));
            }
        }
    }
    for x in v.get("blob_renames").and_then(Value::as_arr).into_iter().flatten() {
        if let (Some(sl), Some(a), Some(b)) = (s(x, "slot"), s(x, "from"), s(x, "to")) {
            r.blob_renames.push((sl.to_string(), a.to_string(), b.to_string()));
        }
    }
    r.overwrite = v.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
    r.dry_run = v.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
    r.backup = v.get("backup").and_then(Value::as_bool).unwrap_or(true);
    r.verify = v.get("verify").and_then(Value::as_bool).unwrap_or(true);
    r.keys = lock(&state.keys).clone();
    Ok(r)
}

fn list_dir(v: &Value) -> Result<Value> {
    let Some(p) = s(v, "path").map(PathBuf::from) else {
        let mut places = Vec::new();
        for r in crate::launch::roots() {
            places.push(Value::obj().with("name", r.display().to_string()).with("path", r.display().to_string()).with("kind", "drive"));
        }
        if let Some(h) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            let h = PathBuf::from(h);
            for (label, sub) in [("Home", ""), ("Desktop", "Desktop"), ("Downloads", "Downloads"), ("Documents", "Documents")] {
                let x = if sub.is_empty() { h.clone() } else { h.join(sub) };
                if x.is_dir() {
                    places.push(Value::obj().with("name", label).with("path", x.display().to_string()).with("kind", "place"));
                }
            }
        }
        return Ok(Value::obj().with("path", Value::Null).with("entries", Value::Arr(places)));
    };
    let mut entries = Vec::new();
    for e in savebridge_core::util::read_dir_sorted(&p).map_err(|e| SbError::io(e, &p))? {
        let path = e.path();
        let is_dir = path.is_dir();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name != ".help" {
            continue;
        }
        entries.push(Value::obj().with("name", name).with("path", path.display().to_string()).with("kind", if is_dir { "dir" } else { "file" }));
    }
    entries.sort_by_key(|e| (e.str_or("kind", "") != "dir", e.str_or("name", "").to_lowercase()));
    let det = formats::detect(&p);
    Ok(Value::obj()
        .with("path", p.display().to_string())
        .with("parent", p.parent().map(|x| x.display().to_string()))
        .with("entries", Value::Arr(entries))
        .with("detections", Value::Arr(det.iter().filter(|d| d.confidence >= 70).map(|d| d.to_json()).collect())))
}
