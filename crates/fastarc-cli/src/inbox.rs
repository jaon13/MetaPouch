//! Shared JSON inbox used to hand off archive/file paths from the GUI to `metapouch mcp`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Payload persisted to the shared MetaPouch MCP inbox file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxPayload {
    pub updated_unix_secs: u64,
    pub paths: Vec<String>,
    pub note: Option<String>,
}

/// Resolve the default platform-specific inbox file path.
///
/// - Windows: `%APPDATA%/MetaPouch/inbox.json`
/// - Unix: `~/.config/metapouch/inbox.json`
#[must_use]
pub fn inbox_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .map(|dir| PathBuf::from(dir).join("MetaPouch").join("inbox.json"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(|dir| {
            PathBuf::from(dir)
                .join(".config")
                .join("metapouch")
                .join("inbox.json")
        })
    }
}

/// Read an [`InboxPayload`] from `path`, returning [`InboxPayload::default`] if missing.
pub fn read_inbox_from(path: &Path) -> Result<InboxPayload, String> {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(InboxPayload::default()),
        Err(err) => {
            return Err(format!("failed to read inbox '{}': {err}", path.display()));
        }
    };
    serde_json::from_str::<InboxPayload>(&raw)
        .map_err(|err| format!("failed to parse inbox '{}': {err}", path.display()))
}

/// Remove the inbox file at `path` if it exists.
pub fn clear_inbox_at(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("failed to clear inbox '{}': {err}", path.display())),
    }
}

/// Read the default platform inbox payload.
pub fn read_inbox() -> Result<InboxPayload, String> {
    let path = inbox_path().ok_or_else(|| "cannot determine MetaPouch inbox path".to_owned())?;
    read_inbox_from(&path)
}

/// Clear the default platform inbox file if present.
pub fn clear_inbox() -> Result<(), String> {
    let path = inbox_path().ok_or_else(|| "cannot determine MetaPouch inbox path".to_owned())?;
    clear_inbox_at(&path)
}
