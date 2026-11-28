//! SBIF as a layout: export a save to one `.sbif` file, or open one.

use std::path::{Path, PathBuf};

use super::{Detection, Format, ReadOptions, Target, WriteOptions, WritePlan, WriteReport};
use crate::error::{Result, SbError};
use crate::model::{Platform, SaveSet};

pub struct SbifFormat;
pub static SBIF: SbifFormat = SbifFormat;

fn target_file(t: &Target) -> PathBuf {
    if t.path.extension().map(|e| e.eq_ignore_ascii_case("sbif")).unwrap_or(false) {
        t.path.clone()
    } else {
        t.path.join("save.sbif")
    }
}

impl Format for SbifFormat {
    fn id(&self) -> &'static str {
        "sbif"
    }
    fn name(&self) -> &'static str {
        "SBIF file"
    }
    fn platform(&self) -> Platform {
        Platform::Neutral
    }
    fn about(&self) -> &'static str {
        "SaveBridge Intermediate Format: one file with a JSON manifest and an aligned data region; keeps every slot, blob and platform file."
    }
    fn can_write(&self) -> bool {
        true
    }
    fn target_hint(&self) -> &'static str {
        "a .sbif file path (or a folder, which gets save.sbif)"
    }

    fn detect(&self, path: &Path) -> Option<Detection> {
        use std::io::Read;
        if !path.is_file() {
            return None;
        }
        let mut head = [0u8; 8];
        std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
        crate::sbif::is_sbif(&head).then(|| Detection {
            format: "sbif",
            confidence: 100,
            root: path.to_path_buf(),
            label: "SBIF file".into(),
        })
    }

    fn read(&self, path: &Path, _opts: &ReadOptions) -> Result<SaveSet> {
        crate::sbif::read_file(path, true)
    }

    fn plan(&self, set: &SaveSet, target: &Target) -> Result<WritePlan> {
        let f = target_file(target);
        let mut plan = WritePlan { readback_root: f.clone(), slot_names: set.slots.iter().map(|s| s.name.clone()).collect(), ..Default::default() };
        if f.exists() {
            plan.existing_slots.push(f.display().to_string());
            plan.touches.push(f);
        } else {
            plan.creates.push(f);
        }
        Ok(plan)
    }

    fn write(&self, set: &SaveSet, target: &Target, opts: &WriteOptions) -> Result<WriteReport> {
        let f = target_file(target);
        let report = WriteReport { readback_root: f.clone(), written: vec![f.clone()], ..Default::default() };
        if opts.dry_run {
            return Ok(report);
        }
        if f.exists() && !opts.overwrite {
            return Err(SbError::code(crate::error::Code::TARGET_EXISTS).ctx("path", f.display().to_string()));
        }
        if let Some(parent) = f.parent() {
            std::fs::create_dir_all(parent).map_err(|e| SbError::io(e, parent))?;
        }
        crate::sbif::write_file(set, &f)?;
        Ok(report)
    }
}
