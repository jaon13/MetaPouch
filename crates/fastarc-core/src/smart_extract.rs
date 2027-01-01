//! Smart extraction planner to avoid "tar-bomb" clutter when extracting archives.
//!
//! Inspects archive entry paths without writing to disk:
//! - If all real entries share a single top-level directory component, extract directly
//!   into `parent_dir`.
//! - Otherwise (multiple roots, loose files at the archive root, or empty archives),
//!   extract into `parent_dir/<archive_stem>`.

use std::path::{Path, PathBuf};

use crate::engine::FastArcEngine;
use crate::error::Result;
use crate::types::DecryptCredentials;

/// Decision produced by [`plan_smart_extract`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmartExtractDecision {
    /// All real entries already live under a single top-level directory.
    ExtractDirect(PathBuf),
    /// Multiple roots or loose root files detected; wrap extraction in this subfolder.
    ExtractToSubfolder(PathBuf),
}

/// Strip compound archive extensions (`.tar.gz`, `.tar.zst`, etc.) or the final extension.
#[must_use]
fn archive_stem(archive: &Path) -> String {
    let file_name = archive
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = file_name.to_ascii_lowercase();
    let compound_suffixes = [
        ".tar.gz",
        ".tar.bz2",
        ".tar.xz",
        ".tar.zst",
        ".tar.zstd",
        ".tar.lz4",
        ".tar.br",
        ".tar.sz",
        ".tar.lz",
    ];
    for suffix in compound_suffixes {
        if lower.ends_with(suffix) && file_name.len() > suffix.len() {
            return file_name[..file_name.len() - suffix.len()].to_owned();
        }
    }
    let stem = archive
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if stem.is_empty() {
        "extracted".to_owned()
    } else {
        stem
    }
}

/// Inspect archive entries and decide whether to extract directly into `parent_dir`
/// or wrap extraction in `parent_dir/<archive_stem>`.
pub fn plan_smart_extract(
    archive: &Path,
    parent_dir: &Path,
    creds: Option<&DecryptCredentials>,
) -> Result<SmartExtractDecision> {
    let entries = FastArcEngine::list_with_credentials(archive, creds)?;
    let mut single_root_dir: Option<String> = None;

    for entry in &entries {
        let normalized = entry.path.replace('\\', "/");
        let segments: Vec<&str> = normalized
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();

        if segments.is_empty() {
            continue;
        }
        if segments[0].eq_ignore_ascii_case("__MACOSX") {
            continue;
        }

        // A file sitting directly at the archive root (no enclosing directory).
        if segments.len() == 1 && !entry.is_dir {
            return Ok(SmartExtractDecision::ExtractToSubfolder(
                parent_dir.join(archive_stem(archive)),
            ));
        }

        let top = segments[0];
        match &single_root_dir {
            None => single_root_dir = Some(top.to_owned()),
            Some(existing) if existing == top => {}
            Some(_) => {
                return Ok(SmartExtractDecision::ExtractToSubfolder(
                    parent_dir.join(archive_stem(archive)),
                ));
            }
        }
    }

    if single_root_dir.is_some() {
        Ok(SmartExtractDecision::ExtractDirect(
            parent_dir.to_path_buf(),
        ))
    } else {
        Ok(SmartExtractDecision::ExtractToSubfolder(
            parent_dir.join(archive_stem(archive)),
        ))
    }
}
