//! A raw, encrypted PlayStation save image (`sdimg_<DIR>`, copied off the
//! console's save data folder), opened with the user's own key.
//!
//! Key sources, first match wins:
//! 1. a per-save vault in keys.json (`TITLEID/DIR` or the image file name);
//! 2. a vault file beside the image: `<DIR>.crypto_vault.bin`, `crypto_vault.bin`
//!    (when it is the only image), `dec_pfsSK.Key` or `<DIR>.key` (32 bytes);
//! 3. the sealed key `<DIR>.bin` opened with the console's sealed-key keys;
//! 4. `pfs_ekpfs`, or `pfs_data_key` + `pfs_tweak_key`, from keys.json.
//!
//! Experimental: the reader is tested on images built to the PS4 layout the
//! open tools document; no PS5 image has been checked publicly. Read-only:
//! a console seals its own images, so SaveBridge writes the decrypted folder
//! (`ps5-folder`) for a save manager to inject instead.

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions};
use crate::error::{sb, Code, Note, Result, SbError, Severity};
use crate::json::Value;
use crate::keys::KeyBundle;
use crate::model::{Blob, Platform, SaveSet};
use crate::ps::pfs::{keys_from_ekpfs, Header, Image, HEADER_SIZE};
use crate::ps::sealedkey::SealedKey;
use crate::util::read_dir_sorted;

pub struct Ps5Pfs;
pub static PS5_PFS: Ps5Pfs = Ps5Pfs;

fn read_header(p: &Path) -> Option<Header> {
    use std::io::Read;
    let mut b = vec![0u8; HEADER_SIZE];
    std::fs::File::open(p).ok()?.read_exact(&mut b).ok()?;
    Header::parse(&b).ok()
}

/// The `sdimg_*` images at a path (the file itself, or the images in a folder).
pub fn images(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return if read_header(path).is_some() { vec![path.to_path_buf()] } else { Vec::new() };
    }
    read_dir_sorted(path)
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.file_name().map(|n| n.to_string_lossy().starts_with("sdimg_")).unwrap_or(false))
        .filter(|p| read_header(p).is_some())
        .collect()
}

fn dir_of(image: &Path) -> String {
    let n = image.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    n.strip_prefix("sdimg_").unwrap_or(&n).to_string()
}

/// Finds the key for an image; returns (data key, tweak key, where it came from).
pub fn find_key(image: &Path, header: &Header, keys: &KeyBundle, single: bool) -> Result<([u8; 16], [u8; 16], String)> {
    let folder = image.parent().unwrap_or(Path::new("."));
    let dir = dir_of(image);
    let title = folder.file_name().map(|n| n.to_string_lossy().to_ascii_uppercase()).unwrap_or_default();
    let file_name = image.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let from_ekpfs = |k: &[u8], src: String| {
        let (d, t) = keys_from_ekpfs(k, &header.seed);
        Ok((d, t, src))
    };
    if let Some(k) = keys.vault_for(&[&format!("{title}/{dir}"), &file_name, &dir]) {
        return from_ekpfs(&k, "keys.json vault".into());
    }
    let mut candidates = vec![folder.join(format!("{dir}.crypto_vault.bin")), folder.join(format!("{dir}.key"))];
    if single {
        candidates.push(folder.join("crypto_vault.bin"));
        candidates.push(folder.join("dec_pfsSK.Key"));
    }
    for c in candidates {
        if let Ok(b) = std::fs::read(&c) {
            if b.len() == 32 {
                return from_ekpfs(&b, format!("vault file {}", c.file_name().unwrap().to_string_lossy()));
            }
        }
    }
    let sealed = folder.join(format!("{dir}.bin"));
    if let Ok(b) = std::fs::read(&sealed) {
        if let Ok(sk) = SealedKey::parse(&b) {
            if keys.sealed_key_enc_key.is_some() {
                let k = sk.unseal(keys)?;
                return from_ekpfs(&k, format!("sealed key {dir}.bin"));
            }
        }
    }
    if let Some(k) = &keys.pfs_ekpfs {
        return from_ekpfs(k, "keys.json pfs_ekpfs".into());
    }
    if let (Some(d), Some(t)) = (keys.pfs_data_key, keys.pfs_tweak_key) {
        return Ok((d, t, "keys.json data/tweak keys".into()));
    }
    Err(SbError::code(Code::MISSING_CRYPTO_VAULT)
        .ctx("image", image.display().to_string())
        .ctx("sealed_key_present", sealed.is_file())
        .ctx("header", header.to_json()))
}

impl Format for Ps5Pfs {
    fn id(&self) -> &'static str {
        "ps5-pfs"
    }
    fn name(&self) -> &'static str {
        "PS5 save image (encrypted, experimental)"
    }
    fn platform(&self) -> Platform {
        Platform::Ps5
    }
    fn about(&self) -> &'static str {
        "A raw sdimg_ save image from the console, decrypted with your own key (crypto_vault.bin or sealed key + console keys). Read-only, experimental."
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        let imgs = images(path);
        if imgs.is_empty() {
            return None;
        }
        let enc = imgs.iter().filter_map(|p| read_header(p)).any(|h| h.is_encrypted());
        Some(Detection {
            format: "ps5-pfs",
            confidence: 95,
            root: path.to_path_buf(),
            label: format!("PlayStation save image{}{}", if imgs.len() == 1 { "" } else { "s" }, if enc { " (encrypted: key needed)" } else { "" }),
        })
    }

    fn read(&self, path: &Path, opts: &ReadOptions) -> Result<SaveSet> {
        let imgs = images(path);
        if imgs.is_empty() {
            return Err(sb(Code::PFS_HEADER_INVALID, format!("no PFS save image at {}", path.display())));
        }
        let mut set = SaveSet::new("ps5-pfs", Platform::Ps5);
        set.source_path = Some(path.to_path_buf());
        set.notes.push(Note::new(Code::PFS_UNSUPPORTED, "experimental reader: checked on PS4-layout images only").severity(Severity::Info));
        let single = imgs.len() == 1;
        let mut ids = Vec::new();
        for img in &imgs {
            let header = read_header(img).ok_or_else(|| sb(Code::PFS_HEADER_INVALID, img.display().to_string()))?;
            if header.version != 1 {
                set.notes.push(Note::new(Code::PFS_HEADER_INVALID, format!("PFS version {} has not been checked", header.version)).severity(Severity::Warning));
            }
            let (keys, source) = if header.is_encrypted() {
                let (d, t, src) = find_key(img, &header, &opts.keys, single)?;
                (Some((d, t)), src)
            } else {
                (None, "not encrypted".to_string())
            };
            let file = std::fs::File::open(img).map_err(|e| SbError::io(e, img))?;
            let mut image = Image::open(std::io::BufReader::new(file), keys)?;
            let mut files = Vec::new();
            for f in image.files()? {
                let data = image.read_file(f.ino)?;
                let mut b = Blob::from_bytes(f.path.clone(), data);
                b.modified = (f.mtime > 0).then_some(f.mtime as i64);
                files.push(b);
            }
            let dir = dir_of(img);
            let (mut slot, tid) = super::ps5_folder::slot_from_files(&dir, files, &opts.keys, &mut set.notes);
            slot.meta.set("pfs", header.to_json());
            slot.meta.set("key_source", source);
            slot.meta.set("image", img.display().to_string());
            if let Some(t) = tid {
                slot.meta.set("title_id", t.as_str());
                ids.push(t);
            }
            set.slots.push(slot);
        }
        ids.dedup();
        set.title.ps_title_id = ids.first().cloned();
        if ids.iter().any(|i| crate::ps::sfo::platform_of_title_id(i) == Some(Platform::Ps4)) {
            set.platform = Platform::Ps4;
        }
        set.meta.set("images", Value::Arr(imgs.iter().map(|p| Value::from(p.display().to_string())).collect()));
        set.sort();
        Ok(set)
    }
}

/// Header facts of every image at `path`, readable without any key.
pub fn inspect(path: &Path) -> Value {
    Value::Arr(
        images(path)
            .iter()
            .map(|p| {
                let h = read_header(p);
                let dir = dir_of(p);
                let folder = p.parent().unwrap_or(Path::new("."));
                Value::obj()
                    .with("image", p.display().to_string())
                    .with("dir", dir.as_str())
                    .with("header", h.map(|h| h.to_json()))
                    .with("sealed_key", folder.join(format!("{dir}.bin")).is_file())
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ps::pfs::build::{image, BuildFile};
    use crate::ps::sfo::Sfo;

    fn files() -> Vec<BuildFile> {
        vec![
            BuildFile { path: "sce_sys/param.sfo".into(), data: Sfo::synthesize_save("PPSA01234", "SAVEDATA00", "Main", "", "", 96, 0).build() },
            BuildFile { path: "save.dat".into(), data: vec![3; 70_000] },
        ]
    }

    #[test]
    fn opens_with_vault_file_sealed_key_or_keys_json() {
        let root = crate::util::test_dir("ps5-pfs");
        let dir = root.join("PPSA01234");
        std::fs::create_dir_all(&dir).unwrap();
        let ekpfs = [0x99u8; 32];
        let seed = [0x21u8; 16];
        let img = image(&files(), 0x8000, seed, Some(keys_from_ekpfs(&ekpfs, &seed)), false).unwrap();
        std::fs::write(dir.join("sdimg_SAVEDATA00"), &img).unwrap();
        // no key: a clear error, header still inspectable
        let e = PS5_PFS.read(&dir, &ReadOptions::default()).unwrap_err();
        assert_eq!(e.code, Code::MISSING_CRYPTO_VAULT);
        assert_eq!(inspect(&dir).as_arr().unwrap().len(), 1);
        // a vault file beside the image
        std::fs::write(dir.join("crypto_vault.bin"), ekpfs).unwrap();
        let set = PS5_PFS.read(&dir, &ReadOptions::default()).unwrap();
        assert_eq!(set.slots[0].name, "SAVEDATA00");
        assert_eq!(set.slots[0].blobs[0].read().unwrap(), vec![3; 70_000]);
        assert_eq!(set.title.ps_title_id.as_deref(), Some("PPSA01234"));
        std::fs::remove_file(dir.join("crypto_vault.bin")).unwrap();
        // the sealed key with (synthetic) console keys
        let console = KeyBundle { sealed_key_enc_key: Some([5; 16]), sealed_key_sign_key: Some([6; 32]), ..Default::default() };
        std::fs::write(dir.join("SAVEDATA00.bin"), SealedKey::seal(&ekpfs, &[1; 16], 2, &console).unwrap().raw).unwrap();
        let set = PS5_PFS.read(&dir, &ReadOptions { keys: console }).unwrap();
        assert!(set.slots[0].meta.str_or("key_source", "").starts_with("sealed key"));
        // keys.json vault by title/dir
        std::fs::remove_file(dir.join("SAVEDATA00.bin")).unwrap();
        let k = KeyBundle { vaults: vec![("PPSA01234/SAVEDATA00".into(), ekpfs)], ..Default::default() };
        assert_eq!(PS5_PFS.read(&dir, &ReadOptions { keys: k }).unwrap().slots.len(), 1);
        // the wrong key is reported as such
        let wrong = KeyBundle { pfs_ekpfs: Some([0x98; 32]), ..Default::default() };
        assert_eq!(PS5_PFS.read(&dir, &ReadOptions { keys: wrong }).unwrap_err().code, Code::PFS_DECRYPT_FAILED);
        crate::util::remove_test_dir(&root);
    }
}
