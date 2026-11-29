//! Save layouts. Each module reads its layout into a [`SaveSet`] and (where
//! it can) writes one back, following the owning tool's rules exactly.

use std::path::{Path, PathBuf};

use crate::error::{Note, Result};
use crate::json::Value;
use crate::keys::KeyBundle;
use crate::model::{Platform, SaveSet};

pub mod anyps5;
pub mod gta6rt;
pub mod loose;
pub mod ps5_folder;
pub mod ps5_pfs;
pub mod sbif_fmt;
pub mod versioned;
pub mod wgs;
pub mod xcl;

/// A layout recognized at a path.
#[derive(Clone, Debug)]
pub struct Detection {
    pub format: &'static str,
    /// How sure the layout matches (0..100), not whether the save is valid.
    pub confidence: u8,
    /// The root this layout's reader wants (may be the input or its parent).
    pub root: PathBuf,
    /// Short human description ("Xbox Game Pass store, 3 containers").
    pub label: String,
}

impl Detection {
    pub fn to_json(&self) -> Value {
        Value::obj()
            .with("format", self.format)
            .with("confidence", self.confidence as i64)
            .with("root", self.root.display().to_string())
            .with("label", self.label.as_str())
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReadOptions {
    pub keys: KeyBundle,
}

/// Where and how to write.
#[derive(Clone, Debug)]
pub struct Target {
    pub format: String,
    /// The writer's root (see each format's docs for what it means).
    pub path: PathBuf,
    /// Writer options (`scid`, `user`, `dir_layout`, `account_id`, ...).
    pub options: Value,
}

impl Target {
    pub fn new(format: &str, path: impl Into<PathBuf>) -> Target {
        Target { format: format.to_string(), path: path.into(), options: Value::obj() }
    }
    pub fn opt(&self, key: &str) -> Option<&str> {
        self.options.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
    }
    pub fn with_opt(mut self, key: &str, v: impl Into<Value>) -> Target {
        self.options.set(key, v);
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct WriteOptions {
    /// Replace existing slots of the same name (they are backed up first by
    /// the pipeline).
    pub overwrite: bool,
    /// Plan only.
    pub dry_run: bool,
    pub keys: KeyBundle,
}

/// What a write would touch.
#[derive(Clone, Debug, Default)]
pub struct WritePlan {
    /// Existing paths the write changes or replaces (the pipeline backs these up).
    pub touches: Vec<PathBuf>,
    /// Paths the write creates.
    pub creates: Vec<PathBuf>,
    /// The folder or file to read back for verification.
    pub readback_root: PathBuf,
    /// Slot names as the target will store them (after its own rules).
    pub slot_names: Vec<String>,
    /// Target slots that already exist (writing them needs `overwrite`).
    pub existing_slots: Vec<String>,
    pub notes: Vec<Note>,
}

impl WritePlan {
    pub fn to_json(&self) -> Value {
        let paths = |v: &Vec<PathBuf>| Value::Arr(v.iter().map(|p| Value::from(p.display().to_string())).collect());
        Value::obj()
            .with("touches", paths(&self.touches))
            .with("creates", paths(&self.creates))
            .with("readback_root", self.readback_root.display().to_string())
            .with("slot_names", self.slot_names.clone())
            .with("existing_slots", self.existing_slots.clone())
            .with("notes", Value::Arr(self.notes.iter().map(Note::to_json).collect()))
    }
}

#[derive(Clone, Debug, Default)]
pub struct WriteReport {
    pub written: Vec<PathBuf>,
    pub readback_root: PathBuf,
    pub notes: Vec<Note>,
}

pub trait Format: Sync {
    /// Stable id used by the CLI, SBIF and the UI.
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// The family of saves the layout holds.
    fn platform(&self) -> Platform;
    /// One line on what the layout is and where it comes from.
    fn about(&self) -> &'static str;
    fn can_write(&self) -> bool {
        false
    }
    /// What the target path means for this writer.
    fn target_hint(&self) -> &'static str {
        ""
    }
    fn detect(&self, path: &Path) -> Option<Detection>;
    fn read(&self, path: &Path, opts: &ReadOptions) -> Result<SaveSet>;
    fn plan(&self, _set: &SaveSet, _target: &Target) -> Result<WritePlan> {
        Err(crate::error::sb(crate::error::Code::UNSUPPORTED, format!("{} cannot be written", self.name())))
    }
    fn write(&self, _set: &SaveSet, _target: &Target, _opts: &WriteOptions) -> Result<WriteReport> {
        Err(crate::error::sb(crate::error::Code::UNSUPPORTED, format!("{} cannot be written", self.name())))
    }
    /// Folders where saves of this layout usually are (for scanning), and
    /// where a target of this layout goes by default.
    fn default_locations(&self) -> Vec<PathBuf> {
        Vec::new()
    }
}

static REGISTRY: &[&dyn Format] = &[
    &ps5_folder::PS5_FOLDER,
    &ps5_pfs::PS5_PFS,
    &anyps5::ANYPS5,
    &wgs::WGS,
    &versioned::SCARLETT,
    &versioned::LEONIDA_D3D12,
    &xcl::XCL,
    &gta6rt::GTA6RT,
    &loose::LOOSE,
    &sbif_fmt::SBIF,
];

/// Keeps two conversions (two windows, or the window and the command line)
/// from writing into one save folder at once: each would stage, swap and
/// prune the other's files, leaving a save that is half of each, or empty.
/// The lock is a small file in the system's temporary folder, named from
/// the target folder, so nothing extra lands in the save itself.
pub struct TargetLock {
    path: std::path::PathBuf,
    /// Held open for as long as the lock is. On Windows it is opened
    /// exclusively: nobody else can open it while it is held, and Windows
    /// closes it when SaveBridge exits, crash or not.
    file: Option<std::fs::File>,
}

/// When it cannot be told whether the SaveBridge holding a lock still runs,
/// a lock older than this counts as left behind.
#[cfg(not(windows))]
const LOCK_STALE_SECS: u64 = 30 * 60;

/// Marks the locks this process takes: a lock with this process's id but
/// another mark was left by an earlier SaveBridge that had the same id.
fn process_mark() -> &'static str {
    static MARK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    MARK.get_or_init(|| crate::util::hex(&crate::util::random_bytes(8)))
}

/// Whether process `pid` is a SaveBridge that is still running: `None`
/// when this system cannot tell.
#[cfg(not(windows))]
fn savebridge_running(pid: u32) -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        Some(std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|c| c.to_ascii_lowercase().contains("savebridge")).unwrap_or(false))
    }
    #[cfg(not(target_os = "linux"))]
    {
        // macOS and the BSDs have no /proc: ask ps for the process's name.
        let pid = pid.to_string();
        let out = std::process::Command::new("ps").args(["-p", pid.as_str(), "-o", "comm="]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
        Some(out.status.success() && String::from_utf8_lossy(&out.stdout).to_ascii_lowercase().contains("savebridge"))
    }
}

/// Opens a new lock file. On Windows others may read it (to say who holds
/// it) but not open it for writing or delete it while it is held.
fn create_lock_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(FILE_SHARE_READ);
    }
    o.open(path)
}

#[cfg(windows)]
const FILE_SHARE_READ: u32 = 0x1;
#[cfg(windows)]
const FILE_SHARE_WRITE: u32 = 0x2;

/// The lock file's text, read without disturbing its holder.
fn read_lock_text(path: &Path) -> String {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    let mut text = String::new();
    if let Ok(f) = o.open(path) {
        use std::io::Read;
        let _ = f.take(4096).read_to_string(&mut text);
    }
    text
}

thread_local! {
    static HOLDER_SOURCE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

static PROCESS_ROLE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Says what this process is ("window" or "command line"), for the message
/// another conversion shows when it finds a folder locked by this one.
pub fn set_process_role(role: &str) {
    let _ = PROCESS_ROLE.set(role.to_string());
}

fn process_role() -> &'static str {
    PROCESS_ROLE.get().map(String::as_str).unwrap_or("command line")
}

/// Says what the conversions on this thread are converting from (shown to
/// a conversion that finds the target locked).
pub fn set_lock_source(source: Option<&Path>) {
    HOLDER_SOURCE.with(|s| *s.borrow_mut() = source.map(|p| p.display().to_string()));
}

/// TARGET_BUSY, with who holds the folder when the lock says so.
fn busy_error(root: &Path, lock: &Path) -> crate::SbError {
    use crate::error::{Code, SbError};
    let text = read_lock_text(lock);
    let mut lines = text.lines();
    let mut head = lines.next().unwrap_or("").split_whitespace();
    let pid = head.next().and_then(|v| v.parse::<u32>().ok());
    let _mark = head.next();
    let started = head.next().and_then(|v| v.parse::<i64>().ok());
    let _root = lines.next();
    let role = lines.next().map(str::trim).filter(|r| !r.is_empty());
    let source = lines.next().map(str::trim).filter(|r| !r.is_empty());
    let mut msg = format!("another conversion is writing to {} right now", root.display());
    let mut who = Vec::new();
    if let Some(r) = role {
        who.push(format!("the SaveBridge {r}"));
    }
    if let Some(p) = pid {
        who.push(format!("process {p}"));
    }
    if let Some(t) = started {
        let ago = (crate::util::now_unix() - t).max(0);
        who.push(if ago < 90 { format!("started {ago} s ago") } else { format!("started {} min ago", ago / 60) });
    }
    if let Some(src) = source {
        who.push(format!("converting {src}"));
    }
    if !who.is_empty() {
        msg.push_str(&format!(" ({})", who.join(", ")));
    }
    let mut e = SbError::new(Code::TARGET_BUSY, msg).ctx("target", root.display().to_string());
    if let Some(r) = role {
        e = e.ctx("holder_app", r);
    }
    if let Some(p) = pid {
        e = e.ctx("holder_pid", p as u64);
    }
    if let Some(t) = started {
        e = e.ctx("holder_started", t);
    }
    if let Some(src) = source {
        e = e.ctx("holder_source", src);
    }
    e
}

/// Whether the lock file at `path`, which exists, belongs to a conversion
/// that is still running.
fn lock_is_held(path: &Path) -> bool {
    #[cfg(windows)]
    {
        // Its holder has it open exclusively, so opening it fails while the
        // holder runs. Once the holder exits, even by crashing, it opens.
        use std::os::windows::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new().read(true).share_mode(0).open(path) {
            Ok(_) => false,
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        }
    }
    #[cfg(not(windows))]
    {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let mut words = text.split_whitespace();
        let pid = words.next().and_then(|v| v.parse::<u32>().ok());
        let mark = words.next().unwrap_or("");
        let age = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_secs()).unwrap_or(0);
        match pid {
            // Its text is not written yet (it was made a moment ago), or it is
            // not a lock SaveBridge wrote.
            None => age <= 10,
            Some(p) if p == std::process::id() => mark == process_mark(),
            Some(p) => match savebridge_running(p) {
                Some(running) => running,
                None => age <= LOCK_STALE_SECS,
            },
        }
    }
}

impl TargetLock {
    /// The lock file for a target folder.
    pub fn file_for(root: &Path) -> std::path::PathBuf {
        let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
        let user: String = user.chars().filter(|c| c.is_ascii_alphanumeric()).take(32).collect();
        let dir = std::env::temp_dir().join(format!("savebridge-locks-{user}"));
        let mut abs = std::path::PathBuf::new();
        for c in std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf()).components() {
            match c {
                std::path::Component::ParentDir => {
                    abs.pop();
                }
                std::path::Component::CurDir => {}
                other => abs.push(other),
            }
        }
        let key = abs.to_string_lossy().replace('\\', "/").to_lowercase();
        dir.join(format!("{}.lock", crate::util::hex(&crate::crypto::sha256::sha256(key.as_bytes())[..12])))
    }

    pub fn take(root: &Path) -> crate::Result<TargetLock> {
        let path = Self::file_for(root);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| crate::SbError::io(e, dir))?;
        }
        // Line 1 is what the stale-lock check reads; the rest says who holds
        // it, for the message the next conversion shows.
        let source = HOLDER_SOURCE.with(|s| s.borrow().clone()).unwrap_or_default();
        let stamp = format!(
            "{} {} {}\n{}\n{}\n{}\n",
            std::process::id(),
            process_mark(),
            crate::util::now_unix(),
            root.display(),
            process_role(),
            source.replace(['\n', '\r'], " ")
        );
        let busy = || busy_error(root, &path);
        for _ in 0..2 {
            match create_lock_file(&path) {
                Ok(mut f) => {
                    use std::io::Write;
                    let _ = f.write_all(stamp.as_bytes());
                    let _ = f.flush();
                    return Ok(TargetLock { path, file: Some(f) });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if lock_is_held(&path) {
                        return Err(busy());
                    }
                    let _ = std::fs::remove_file(&path);
                }
                // On Windows, a lock file that its holder is deleting right now.
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Err(busy()),
                Err(e) => return Err(crate::SbError::io(e, &path)),
            }
        }
        Err(busy())
    }
}

impl Drop for TargetLock {
    fn drop(&mut self) {
        // Close first: Windows won't delete a file that is still open.
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn all() -> &'static [&'static dyn Format] {
    REGISTRY
}

pub fn by_id(id: &str) -> Option<&'static dyn Format> {
    REGISTRY.iter().copied().find(|f| f.id() == id)
}

pub fn writable() -> impl Iterator<Item = &'static dyn Format> {
    REGISTRY.iter().copied().filter(|f| f.can_write())
}

/// Every layout that recognizes `path`, best first.
pub fn detect(path: &Path) -> Vec<Detection> {
    let mut v: Vec<Detection> = REGISTRY.iter().filter_map(|f| f.detect(path)).collect();
    v.sort_by(|a, b| b.confidence.cmp(&a.confidence));
    v
}

/// The format catalog for the UI and `savebridge targets`.
pub fn catalog() -> Value {
    Value::Arr(
        REGISTRY
            .iter()
            .map(|f| {
                Value::obj()
                    .with("id", f.id())
                    .with("name", f.name())
                    .with("platform", f.platform().as_str())
                    .with("about", f.about())
                    .with("can_write", f.can_write())
                    .with("target_hint", f.target_hint())
                    .with(
                        "default_locations",
                        Value::Arr(f.default_locations().iter().map(|p| Value::from(p.display().to_string())).collect()),
                    )
            })
            .collect(),
    )
}

/// Helper for writers: the blobs to copy, refusing names that could escape.
pub(crate) fn write_blob_file(path: &Path, blob: &crate::model::Blob) -> Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| crate::error::SbError::io(e, parent))?;
    }
    let tmp = path.with_file_name(format!(
        ".{}.sbtmp-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("blob"),
        crate::util::hex(&crate::util::random_bytes(4))
    ));
    let result = (|| -> Result<()> {
        let mut f = std::fs::File::create(&tmp).map_err(|e| crate::error::SbError::io(e, &tmp))?;
        blob.data.copy_into(&mut f)?;
        f.flush()?;
        f.sync_all()?;
        Ok(())
    })();
    match result {
        Ok(()) => crate::util::rename_replace(&tmp, path).map_err(|e| crate::error::SbError::io(e, path)),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Copies a blob's bytes to `path` directly (for staging folders that are
/// renamed into place as a whole).
pub(crate) fn copy_blob_to(path: &Path, blob: &crate::model::Blob) -> Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| crate::error::SbError::io(e, parent))?;
    }
    let mut f = std::fs::File::create(path).map_err(|e| crate::error::SbError::io(e, path))?;
    blob.data.copy_into(&mut f)?;
    f.flush()?;
    f.sync_all()?;
    Ok(())
}

/// Refuses to write while another program has a file of the target open
/// (on Windows, usually the game itself: replacing a save under a running
/// game loses it the next time the game saves). Elsewhere files can be
/// replaced while open, so nothing is checked.
pub fn check_not_in_use(paths: &[PathBuf]) -> Result<()> {
    #[cfg(windows)]
    {
        use crate::error::{Code, SbError};
        let mut budget = 4000usize;
        let mut files = Vec::new();
        for p in paths {
            collect_files(p, &mut files, &mut budget);
        }
        for f in files {
            if let Some(e) = file_in_use(&f) {
                return Err(SbError::new(Code::TARGET_IN_USE, format!("{} is open in another program ({e})", f.display())).ctx("path", f.display().to_string()));
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = paths;
        Ok(())
    }
}

#[cfg(windows)]
fn collect_files(p: &Path, out: &mut Vec<PathBuf>, budget: &mut usize) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_file() => out.push(p.to_path_buf()),
        Ok(m) if m.is_dir() => {
            for e in crate::util::read_dir_sorted(p).unwrap_or_default() {
                collect_files(&e.path(), out, budget);
            }
        }
        _ => {}
    }
}

/// Whether another program holds `path` open: an exclusive open fails with
/// a sharing or lock violation. A virus scanner's short look is retried.
#[cfg(windows)]
pub fn file_in_use(path: &Path) -> Option<String> {
    use std::os::windows::fs::OpenOptionsExt;
    for attempt in 0..4 {
        match std::fs::OpenOptions::new().read(true).share_mode(0).open(path) {
            Ok(_) => return None,
            Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => {
                if attempt == 3 {
                    return Some(e.to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            Err(_) => return None,
        }
    }
    None
}

/// Finishes or undoes a slot swap a power cut interrupted. A slot folder is
/// replaced in two renames (`NAME` to `.NAME.sbold`, then `.NAME.sbnew` to
/// `NAME`); if only the first happened, the previous save is put back. A
/// left-over `.sbold` next to a finished swap and unfinished `.sbnew`
/// staging folders are removed. Returns the slots that were put back.
pub(crate) fn recover_swaps(dir: &Path) -> Vec<String> {
    let mut restored = Vec::new();
    for e in crate::util::read_dir_sorted(dir).unwrap_or_default() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(slot) = name.strip_prefix('.').and_then(|n| n.strip_suffix(".sbold")) else { continue };
        if slot.is_empty() || slot.contains(['/', '\\']) {
            continue;
        }
        let live = dir.join(slot);
        if live.exists() {
            let _ = std::fs::remove_dir_all(e.path());
        } else if crate::util::rename_replace(&e.path(), &live).is_ok() {
            restored.push(slot.to_string());
        }
    }
    for e in crate::util::read_dir_sorted(dir).unwrap_or_default() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.ends_with(".sbnew") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    restored
}

/// Two-phase writing for layouts that keep a save as loose files: every
/// file goes to a temporary name first, and only when all of them are on
/// the drive are they renamed into place, in the order they were staged.
/// A write cut off part-way (a full drive, a pulled cable, an error) leaves
/// the previous files as they were: dropping a `Staging` that was not
/// committed removes its temporary files and the folders it created.
pub(crate) struct Staging {
    pending: Vec<(PathBuf, PathBuf)>,
    created_dirs: Vec<PathBuf>,
    committed: bool,
}

impl Staging {
    pub(crate) fn new() -> Staging {
        Staging { pending: Vec::new(), created_dirs: Vec::new(), committed: false }
    }

    /// The usual temporary name: `.<name>.sbtmp-<random>` beside `path`.
    pub(crate) fn tmp_beside(path: &Path) -> PathBuf {
        path.with_file_name(format!(".{}.sbtmp-{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("file"), crate::util::hex(&crate::util::random_bytes(4))))
    }

    /// Creates `dir` (and its missing parents), remembered so an
    /// uncommitted staging can take them away again.
    pub(crate) fn dir(&mut self, dir: &Path) -> Result<()> {
        let mut missing = Vec::new();
        let mut d = Some(dir);
        while let Some(p) = d {
            if p.exists() {
                break;
            }
            missing.push(p.to_path_buf());
            d = p.parent();
        }
        std::fs::create_dir_all(dir).map_err(|e| crate::error::SbError::io(e, dir))?;
        self.created_dirs.extend(missing.into_iter().rev());
        Ok(())
    }

    /// Writes a blob to `tmp`, to become `path` on commit.
    pub(crate) fn blob(&mut self, tmp: PathBuf, path: PathBuf, blob: &crate::model::Blob) -> Result<()> {
        if let Some(parent) = tmp.parent() {
            self.dir(parent)?;
        }
        self.pending.push((tmp.clone(), path));
        copy_blob_to(&tmp, blob)
    }

    /// Writes bytes to `tmp`, to become `path` on commit.
    pub(crate) fn bytes(&mut self, tmp: PathBuf, path: PathBuf, data: &[u8]) -> Result<()> {
        if let Some(parent) = tmp.parent() {
            self.dir(parent)?;
        }
        self.pending.push((tmp.clone(), path));
        crate::util::write_synced(&tmp, data).map_err(|e| crate::error::SbError::io(e, &tmp))
    }

    /// Renames every staged file into place; returns the final paths.
    pub(crate) fn commit(mut self) -> Result<Vec<PathBuf>> {
        let items = std::mem::take(&mut self.pending);
        let mut written = Vec::with_capacity(items.len());
        for (i, (tmp, path)) in items.iter().enumerate() {
            if let Err(e) = crate::util::rename_replace(tmp, path) {
                self.pending = items[i..].to_vec();
                return Err(crate::error::SbError::io(e, path));
            }
            written.push(path.clone());
        }
        self.committed = true;
        Ok(written)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        for (tmp, _) in &self.pending {
            let _ = std::fs::remove_file(tmp);
        }
        if !self.committed {
            for d in self.created_dirs.iter().rev() {
                let _ = std::fs::remove_dir(d);
            }
        }
    }
}
