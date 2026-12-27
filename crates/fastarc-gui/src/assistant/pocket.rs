//! Persistent Metapy Pocket storage (`pocket.json`) and safe Pocket Out
//! copy / move / unique-path helpers with collision and self-containment guards.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PocketFile {
    paths: Vec<String>,
}

/// Platform-standard persistent Pocket JSON path:
/// - Windows: `%APPDATA%\MetaPouch\pocket.json`
/// - Unix: `$XDG_CONFIG_HOME/metapouch/pocket.json` or `~/.config/metapouch/pocket.json`
#[must_use]
pub fn pocket_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|dir| !dir.is_empty())
            .map(|dir| PathBuf::from(dir).join("MetaPouch").join("pocket.json"))
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return Some(PathBuf::from(xdg).join("metapouch").join("pocket.json"));
        }
        std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("metapouch")
                .join("pocket.json")
        })
    }
}

/// Load persisted Pocket items from disk (returns empty on missing or unreadable file).
#[must_use]
pub fn load_pocket() -> Vec<PathBuf> {
    let Some(path) = pocket_path() else {
        return Vec::new();
    };
    load_pocket_from(&path)
}

/// Load Pocket items from an explicit JSON file path, deduplicating entries while preserving order.
#[must_use]
pub fn load_pocket_from(path: &Path) -> Vec<PathBuf> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<PocketFile>(&raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in parsed.paths {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Atomically persist Pocket items to the default platform path.
pub fn save_pocket(paths: &[PathBuf]) -> std::io::Result<()> {
    let Some(path) = pocket_path() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "pocket storage directory unavailable",
        ));
    };
    save_pocket_to(&path, paths)
}

/// Atomically write deduplicated Pocket items to `path` via a sibling `.tmp` file.
pub fn save_pocket_to(path: &Path, paths: &[PathBuf]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut dedup: Vec<String> = Vec::with_capacity(paths.len());
    for p in paths {
        let s = p.to_string_lossy().into_owned();
        if !s.is_empty() && !dedup.contains(&s) {
            dedup.push(s);
        }
    }
    let json = serde_json::to_string_pretty(&PocketFile { paths: dedup })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("pocket.json");
    let tmp = path.with_file_name(format!("{file_name}.tmp"));
    fs::write(&tmp, json)?;
    if let Err(err) = fs::rename(&tmp, path) {
        if let Err(rm_err) = fs::remove_file(&tmp)
            && rm_err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("Meta-Pouch: failed to clean temp pocket file: {rm_err}");
        }
        return Err(err);
    }
    Ok(())
}

/// Compute a non-colliding destination path inside `dest_dir` by appending ` (1)`, ` (2)`, ...
/// before the file extension (or at the end for extensionless names/directories).
#[must_use]
pub fn unique_dest_path(dest_dir: &Path, name: &OsStr) -> PathBuf {
    let candidate = dest_dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let name_str = name.to_string_lossy();
    let (stem, ext) = match name_str.rfind('.') {
        Some(idx) if idx > 0 => (&name_str[..idx], &name_str[idx..]),
        _ => (name_str.as_ref(), ""),
    };
    for n in 1u32..10_000 {
        let alt = dest_dir.join(format!("{stem} ({n}){ext}"));
        if !alt.exists() {
            return alt;
        }
    }
    dest_dir.join(format!("{stem} (copy){ext}"))
}

fn ensure_not_self_contained(src: &Path, dest_dir: &Path) -> Result<(), String> {
    if !src.is_dir() {
        return Ok(());
    }
    let Ok(src_canon) = fs::canonicalize(src) else {
        return Ok(());
    };
    let Ok(dest_canon) = fs::canonicalize(dest_dir) else {
        return Ok(());
    };
    if dest_canon.starts_with(&src_canon) {
        return Err(format!(
            "cannot place directory inside itself: {}",
            src.display()
        ));
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("create dir {} failed: {e}", dst.display()))?;
    let entries =
        fs::read_dir(src).map_err(|e| format!("read dir {} failed: {e}", src.display()))?;
    for entry_res in entries {
        let entry = entry_res.map_err(|e| format!("read dir entry failed: {e}"))?;
        let src_child = entry.path();
        let dst_child = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|e| format!("stat {} failed: {e}", src_child.display()))?;
        if file_type.is_dir() {
            copy_dir_recursive(&src_child, &dst_child)?;
        } else {
            fs::copy(&src_child, &dst_child).map_err(|e| {
                format!(
                    "copy {} -> {} failed: {e}",
                    src_child.display(),
                    dst_child.display()
                )
            })?;
        }
    }
    Ok(())
}

/// Safely copy all Pocket items (files and directories) into `dest_dir` without overwriting.
pub fn pocket_out_copy(items: &[PathBuf], dest_dir: &Path) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    if !dest_dir.is_dir() {
        return Err(format!(
            "destination folder does not exist: {}",
            dest_dir.display()
        ));
    }
    let mut copied = 0usize;
    for src in items {
        if !src.exists() {
            return Err(format!("source path not found: {}", src.display()));
        }
        ensure_not_self_contained(src, dest_dir)?;
        let Some(name) = src.file_name() else {
            return Err(format!("invalid source name: {}", src.display()));
        };
        let dst = unique_dest_path(dest_dir, name);
        if src.is_dir() {
            copy_dir_recursive(src, &dst)?;
        } else {
            fs::copy(src, &dst)
                .map_err(|e| format!("copy {} -> {} failed: {e}", src.display(), dst.display()))?;
        }
        copied += 1;
    }
    Ok(copied)
}

/// Safely move all Pocket items into `dest_dir` without overwriting.
///
/// Uses `fs::rename` first; on cross-volume failure falls back to recursive copy and deletes
/// the source **only after** the copy succeeds completely.
pub fn pocket_out_move(items: &[PathBuf], dest_dir: &Path) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    if !dest_dir.is_dir() {
        return Err(format!(
            "destination folder does not exist: {}",
            dest_dir.display()
        ));
    }
    let mut moved = 0usize;
    for src in items {
        if !src.exists() {
            return Err(format!("source path not found: {}", src.display()));
        }
        ensure_not_self_contained(src, dest_dir)?;
        let Some(name) = src.file_name() else {
            return Err(format!("invalid source name: {}", src.display()));
        };
        let dst = unique_dest_path(dest_dir, name);
        if fs::rename(src, &dst).is_ok() {
            moved += 1;
            continue;
        }
        if src.is_dir() {
            copy_dir_recursive(src, &dst)?;
            fs::remove_dir_all(src)
                .map_err(|e| format!("remove moved dir {} failed: {e}", src.display()))?;
        } else {
            fs::copy(src, &dst)
                .map_err(|e| format!("copy {} -> {} failed: {e}", src.display(), dst.display()))?;
            fs::remove_file(src)
                .map_err(|e| format!("remove moved file {} failed: {e}", src.display()))?;
        }
        moved += 1;
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let unique = format!(
            "metapouch_pocket_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        assert!(fs::create_dir_all(&dir).is_ok());
        dir
    }

    #[test]
    fn pocket_roundtrip_and_dedup() {
        let dir = make_temp_dir("roundtrip");
        let file = dir.join("pocket.json");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        let res = save_pocket_to(&file, &[a.clone(), b.clone(), a.clone()]);
        assert!(res.is_ok(), "save_pocket_to failed: {res:?}");
        let loaded = load_pocket_from(&file);
        assert_eq!(loaded, vec![a, b]);
        let _rm = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pocket_out_copy_handles_files_dirs_and_collisions() {
        let src_dir = make_temp_dir("copy_src");
        let dst_dir = make_temp_dir("copy_dst");
        let f = src_dir.join("report.txt");
        let sub = src_dir.join("bundle");
        assert!(fs::write(&f, b"new-content").is_ok());
        assert!(fs::create_dir_all(&sub).is_ok());
        assert!(fs::write(sub.join("inner.bin"), b"1234").is_ok());
        // Seed collision
        assert!(fs::write(dst_dir.join("report.txt"), b"existing").is_ok());

        let copied = pocket_out_copy(&[f.clone(), sub.clone()], &dst_dir);
        assert_eq!(copied, Ok(2));
        assert_eq!(
            fs::read(dst_dir.join("report.txt")).ok(),
            Some(b"existing".to_vec())
        );
        assert_eq!(
            fs::read(dst_dir.join("report (1).txt")).ok(),
            Some(b"new-content".to_vec())
        );
        assert_eq!(
            fs::read(dst_dir.join("bundle").join("inner.bin")).ok(),
            Some(b"1234".to_vec())
        );
        assert!(f.exists());
        let _rm1 = fs::remove_dir_all(&src_dir);
        let _rm2 = fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn pocket_out_move_moves_and_rejects_self_containment() {
        let root = make_temp_dir("move_src");
        let dst_dir = make_temp_dir("move_dst");
        let parent_dir = root.join("folder");
        let nested_dir = parent_dir.join("child");
        let f = root.join("note.md");
        assert!(fs::create_dir_all(&nested_dir).is_ok());
        assert!(fs::write(&f, b"move-me").is_ok());

        let self_err = pocket_out_move(std::slice::from_ref(&parent_dir), &nested_dir);
        assert!(self_err.is_err());

        let moved = pocket_out_move(std::slice::from_ref(&f), &dst_dir);
        assert_eq!(moved, Ok(1));
        assert!(!f.exists());
        assert_eq!(
            fs::read(dst_dir.join("note.md")).ok(),
            Some(b"move-me".to_vec())
        );
        let _rm1 = fs::remove_dir_all(&root);
        let _rm2 = fs::remove_dir_all(&dst_dir);
    }
}
