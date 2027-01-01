//! Lightweight persistent file logger and panic hook for Meta-Pouch GUI.
//!
//! Writes best-effort diagnostic lines to `%LOCALAPPDATA%\MetaPouch\metapouch.log`
//! on Windows or `$XDG_STATE_HOME/metapouch/metapouch.log` (falling back to
//! `$HOME/.local/state/metapouch/metapouch.log` or the temp directory) elsewhere.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_MAX_BYTES: u64 = 1024 * 1024;
static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Resolve the persistent log file path for the current platform.
#[must_use]
pub fn log_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        Some(base.join("MetaPouch").join("metapouch.log"))
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_STATE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| PathBuf::from(h).join(".local").join("state"))
            })
            .unwrap_or_else(std::env::temp_dir);
        Some(base.join("metapouch").join("metapouch.log"))
    }
}

/// Append a single timestamped log line in a thread-safe, best-effort manner.
pub fn log_line(level: &str, msg: &str) {
    let Some(path) = log_path() else {
        return;
    };
    let unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let line = format!("{unix_secs} [pid={}] [{level}] {msg}\n", std::process::id());
    let _guard = LOG_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    write_log_to(&path, &line, DEFAULT_MAX_BYTES);
}

/// Install a panic hook that records payload, location, and backtrace before delegating.
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        let location = info.location().map_or_else(
            || "unknown".to_owned(),
            |loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()),
        );
        let bt = std::backtrace::Backtrace::force_capture();
        log_line("PANIC", &format!("{payload} at {location}\n{bt}"));
        prev(info);
    }));
}

fn write_log_to(path: &Path, line: &str, max_bytes: u64) {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && fs::create_dir_all(parent).is_err()
    {
        return;
    }

    if let Ok(meta) = fs::metadata(path)
        && meta.len() >= max_bytes
    {
        let mut rotated_name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        rotated_name.push(".old");
        let old_path = path.with_file_name(rotated_name);
        if fs::rename(path, &old_path).is_err() {
            // Best-effort overwrite on platforms where rename fails if destination exists.
            drop(fs::remove_file(&old_path));
            drop(fs::rename(path, &old_path));
        }
    }

    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    drop(file.write_all(line.as_bytes()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "metapouch_app_log_test_{}_{}",
            std::process::id(),
            name
        ));
        drop(fs::remove_dir_all(&dir));
        dir
    }

    #[test]
    fn write_log_to_creates_dirs_and_appends() {
        let dir = test_temp_dir("append");
        let path = dir.join("nested").join("metapouch.log");
        write_log_to(&path, "first line\n", 1024);
        write_log_to(&path, "second line\n", 1024);

        let content = fs::read_to_string(&path).expect("log file should be readable");
        assert_eq!(content, "first line\nsecond line\n");
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn write_log_to_rotates_when_at_or_above_max_bytes() {
        let dir = test_temp_dir("rotate");
        let path = dir.join("metapouch.log");
        let old_path = dir.join("metapouch.log.old");

        write_log_to(&path, "0123456789\n", 11);
        assert!(!old_path.exists());

        write_log_to(&path, "after rotate\n", 11);
        let old_content = fs::read_to_string(&old_path).expect("rotated log should exist");
        let new_content = fs::read_to_string(&path).expect("new log should exist");
        assert_eq!(old_content, "0123456789\n");
        assert_eq!(new_content, "after rotate\n");
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn log_path_ends_with_metapouch_log() {
        let path = log_path().expect("log_path should resolve");
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("metapouch.log")
        );
    }
}
