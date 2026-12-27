//! Cross-platform Explorer assistant bridge, Top-3 radial pagination, selection summary,
//! and atomic MCP inbox writer (`inbox.json`).

pub mod overlay;
#[cfg(target_os = "windows")]
mod win_hook;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, unbounded};
use serde::{Deserialize, Serialize};

use crate::components::virtual_grid::format_bytes;
use crate::i18n::{UiLanguage, fmt_selection_summary};

/// Events emitted from the background Explorer / system-tray assistant thread to the GUI.
#[derive(Debug, Clone)]
pub enum AssistantEvent {
    SelectionChanged {
        paths: Vec<PathBuf>,
        anchor: (f32, f32),
        work_area: (f32, f32, f32, f32),
        is_fullscreen: bool,
    },
    ContextMenuOpened,
    SelectionCleared,
    TrayOpenMain,
    TrayToggleAssistant,
    TrayQuit,
    OpenExternalPath(PathBuf),
}

/// Shared JSON inbox payload matching `fastarc-cli/src/inbox.rs`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxPayload {
    pub updated_unix_secs: u64,
    pub paths: Vec<String>,
    pub note: Option<String>,
}

/// Handle managing the background Explorer hook & system-tray thread.
///
/// On non-Windows platforms this is a clean no-op handle.
pub struct AssistantHandle {
    rx: Receiver<AssistantEvent>,
    stop: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
    lang: Arc<AtomicU8>,
    #[cfg(target_os = "windows")]
    thread_id: Arc<std::sync::atomic::AtomicU32>,
    #[cfg(target_os = "windows")]
    join: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl AssistantHandle {
    /// Start the assistant background hook/tray thread (or a no-op on non-Windows).
    #[must_use]
    pub fn start(ctx: egui::Context, enabled: bool, initial_lang: UiLanguage) -> Self {
        let (tx, rx) = unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let enabled_flag = Arc::new(AtomicBool::new(enabled));
        let lang_flag = Arc::new(AtomicU8::new(initial_lang.to_u8()));

        #[cfg(target_os = "windows")]
        {
            let thread_id = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let join = win_hook::spawn_assistant_thread(
                tx,
                ctx,
                Arc::clone(&stop),
                Arc::clone(&enabled_flag),
                Arc::clone(&lang_flag),
                Arc::clone(&thread_id),
            );
            Self {
                rx,
                stop,
                enabled: enabled_flag,
                lang: lang_flag,
                thread_id,
                join: std::sync::Mutex::new(join),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (tx, ctx);
            Self {
                rx,
                stop,
                enabled: enabled_flag,
                lang: lang_flag,
            }
        }
    }

    /// Update the active tray menu / tooltip language without restarting the thread.
    pub fn set_language(&self, lang: UiLanguage) {
        self.lang.store(lang.to_u8(), Ordering::Relaxed);
        #[cfg(target_os = "windows")]
        win_hook::notify_state_change(&self.thread_id);
    }

    /// Non-blocking poll for the next assistant event.
    #[must_use]
    pub fn try_recv(&self) -> Option<AssistantEvent> {
        self.rx.try_recv().ok()
    }

    /// Enable or disable Explorer selection tracking without tearing down the tray icon.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        #[cfg(target_os = "windows")]
        win_hook::notify_state_change(&self.thread_id);
    }

    /// Clear cached last-selected paths so re-clicking the same file triggers the overlay again.
    pub fn clear_last_selection(&self) {
        #[cfg(target_os = "windows")]
        win_hook::clear_last_selection(&self.thread_id);
    }

    /// Suppress the current selection briefly after right-click/Esc dismissal so the
    /// background poll never immediately re-opens the overlay over the same item.
    pub fn suppress_current_selection(&self) {
        #[cfg(target_os = "windows")]
        win_hook::suppress_current_selection(&self.thread_id);
    }

    /// Probe currently open Windows Explorer / Desktop selections (read-only diagnostic).
    #[must_use]
    pub fn probe_explorer_selections() -> Vec<(String, Vec<PathBuf>)> {
        #[cfg(target_os = "windows")]
        {
            win_hook::probe_all_explorer_selections()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Vec::new()
        }
    }

    /// Signal the background assistant thread to exit and clean up tray/hook resources.
    pub fn shutdown(&self) {
        if self.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        #[cfg(target_os = "windows")]
        {
            win_hook::post_quit(&self.thread_id);
            if let Ok(mut guard) = self.join.lock()
                && let Some(handle) = guard.take()
                && handle.join().is_err()
            {
                eprintln!("MetaPouch: assistant thread terminated unexpectedly");
            }
        }
    }
}

impl Drop for AssistantHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Returns `true` when running inside a packaged MSIX / Microsoft Store container.
#[must_use]
pub fn is_packaged_msix() -> bool {
    #[cfg(target_os = "windows")]
    {
        win_hook::is_packaged_msix()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Apply `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED` (with `LWA_COLORKEY`)
/// and topmost non-activating placement to the overlay viewport window on Windows
/// so it never steals Explorer focus and pure black pixels are click-through transparent.
#[must_use]
pub fn configure_overlay_noactivate() -> bool {
    #[cfg(target_os = "windows")]
    {
        win_hook::apply_overlay_noactivate("Meta-Pouch Overlay")
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

/// Apply native rounded window corners (`DWMWCP_ROUND`) to the frameless main window on Windows 11.
#[must_use]
pub fn configure_main_window_chrome() -> bool {
    #[cfg(target_os = "windows")]
    {
        win_hook::apply_main_window_chrome("Meta-Pouch")
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

/// Process-wide single-instance guard (Windows named mutex; no-op on non-Windows).
#[cfg(target_os = "windows")]
pub type SingleInstanceGuard = win_hook::SingleInstanceGuard;

#[cfg(not(target_os = "windows"))]
pub struct SingleInstanceGuard;

/// Acquire single-instance ownership; if already running, wakes the existing instance
/// (forwarding `open_path` if provided) and returns `None`.
#[must_use]
pub fn acquire_single_instance(
    open_path: Option<&Path>,
    tray_only: bool,
) -> Option<SingleInstanceGuard> {
    #[cfg(target_os = "windows")]
    {
        win_hook::acquire_single_instance(open_path, tray_only)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (open_path, tray_only);
        Some(SingleInstanceGuard)
    }
}

/// Park the main window off-screen without taskbar clutter while keeping `eframe` active.
#[must_use]
pub fn park_main_window_to_tray() -> Option<(i32, i32, i32, i32)> {
    #[cfg(target_os = "windows")]
    {
        win_hook::park_main_window_to_tray("Meta-Pouch")
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Restore the main window from off-screen tray park back onto the desktop and taskbar.
#[must_use]
pub fn unpark_main_window_from_tray(saved: Option<(i32, i32, i32, i32)>) -> bool {
    #[cfg(target_os = "windows")]
    {
        win_hook::unpark_main_window_from_tray("Meta-Pouch", saved)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = saved;
        true
    }
}

/// Register `.mpch` file association & custom Metapy pouch icon under `HKCU\Software\Classes`.
pub fn register_mpch_association() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_hook::register_mpch_association()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(())
    }
}

/// Remove `.mpch` file association keys from `HKCU\Software\Classes`.
pub fn unregister_mpch_association() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_hook::unregister_mpch_association()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(())
    }
}

/// Move selected files/folders to the Windows Recycle Bin (`FOF_ALLOWUNDO`) on Windows,
/// or remove them safely on non-Windows platforms.
pub fn move_paths_to_trash(paths: &[PathBuf]) -> Result<usize, String> {
    #[cfg(target_os = "windows")]
    {
        win_hook::move_paths_to_recycle_bin(paths)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut deleted = 0usize;
        for path in paths {
            let res = if path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
            res.map_err(|e| format!("삭제 실패 ({}): {e}", path.display()))?;
            deleted += 1;
        }
        Ok(deleted)
    }
}

/// Platform-standard MCP inbox JSON path:
/// - Windows: `%APPDATA%/MetaPouch/inbox.json`
/// - Unix: `$XDG_CONFIG_HOME/metapouch/inbox.json` or `~/.config/metapouch/inbox.json`
#[must_use]
pub fn inbox_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|dir| !dir.is_empty())
            .map(|dir| PathBuf::from(dir).join("MetaPouch").join("inbox.json"))
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return Some(PathBuf::from(xdg).join("metapouch").join("inbox.json"));
        }
        std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| {
                PathBuf::from(home)
                    .join(".config")
                    .join("metapouch")
                    .join("inbox.json")
            })
    }
}

/// Atomically write the selected paths to the default MCP inbox location.
pub fn push_mcp_inbox(paths: &[PathBuf], note: Option<&str>) -> std::io::Result<PathBuf> {
    let target = inbox_path().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "could not determine platform config directory for inbox.json",
        )
    })?;
    push_mcp_inbox_to(&target, paths, note)?;
    Ok(target)
}

/// Atomically write an [`InboxPayload`] to `target` via a sibling `.tmp` file and rename.
pub fn push_mcp_inbox_to(
    target: &Path,
    paths: &[PathBuf],
    note: Option<&str>,
) -> std::io::Result<()> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let updated_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let payload = InboxPayload {
        updated_unix_secs,
        paths: paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        note: note.map(str::to_owned),
    };
    let json = serde_json::to_string_pretty(&payload)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("inbox.json");
    let tmp_path = target.with_file_name(format!("{file_name}.tmp"));

    if let Err(err) = std::fs::write(&tmp_path, json) {
        cleanup_tmp(&tmp_path);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp_path, target) {
        cleanup_tmp(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn cleanup_tmp(tmp_path: &Path) {
    if let Err(rm_err) = std::fs::remove_file(tmp_path)
        && rm_err.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!(
            "MetaPouch: failed to remove temp inbox file {}: {rm_err}",
            tmp_path.display()
        );
    }
}

/// Paginate radial overlay actions using the Top-3 + paging rule so that the number of
/// visible circles (including `⋯`, `‹`, `›` navigation buttons) never exceeds 4.
///
/// - `0` items -> `[]`
/// - `1..=4` items -> 1 page containing all items
/// - `>4` items -> page 0 has 3 items (+ `⋯`), middle pages have 2 items (+ `‹` & `›`),
///   last page has `1..=3` items (+ `‹`)
#[must_use]
pub fn paginate_actions<T: Clone>(actions: &[T]) -> Vec<Vec<T>> {
    if actions.is_empty() {
        return Vec::new();
    }
    if actions.len() <= 4 {
        return vec![actions.to_vec()];
    }

    let mut pages = Vec::new();
    pages.push(actions[..3].to_vec());
    let mut rest = &actions[3..];
    while rest.len() > 3 {
        pages.push(rest[..2].to_vec());
        rest = &rest[2..];
    }
    if !rest.is_empty() {
        pages.push(rest.to_vec());
    }
    pages
}

/// Build a concise 1-line summary of the current Explorer selection in Korean.
#[cfg(test)]
#[must_use]
pub fn summarize_selection(paths: &[PathBuf], dup_identical: Option<bool>) -> String {
    summarize_selection_in(paths, dup_identical, UiLanguage::Ko)
}

/// Build a concise 1-line localized summary of the current Explorer selection.
#[must_use]
pub fn summarize_selection_in(
    paths: &[PathBuf],
    dup_identical: Option<bool>,
    lang: UiLanguage,
) -> String {
    let mut file_count = 0usize;
    let mut dir_count = 0usize;
    let mut total_bytes = 0u64;

    for path in paths {
        if path.is_dir() {
            dir_count += 1;
        } else {
            file_count += 1;
            if let Ok(meta) = std::fs::metadata(path) {
                total_bytes = total_bytes.saturating_add(meta.len());
            }
        }
    }

    let bytes_owned = (file_count > 0).then(|| format_bytes(total_bytes));
    fmt_selection_summary(
        lang,
        file_count,
        dir_count,
        bytes_owned.as_deref(),
        dup_identical == Some(true),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paginate_actions_respects_four_circle_cap() {
        let empty: Vec<u32> = Vec::new();
        assert!(paginate_actions(&empty).is_empty());

        for len in 1..=9usize {
            let items: Vec<usize> = (0..len).collect();
            let pages = paginate_actions(&items);
            let page_count = pages.len();
            if len <= 4 {
                assert_eq!(page_count, 1);
                assert_eq!(pages[0].len(), len);
            } else {
                for (idx, page) in pages.iter().enumerate() {
                    let nav_buttons = usize::from(idx > 0) + usize::from(idx + 1 < page_count);
                    assert!(
                        page.len() + nav_buttons <= 4,
                        "len={len} page={idx} items={} nav={nav_buttons}",
                        page.len()
                    );
                }
            }
            let flattened: Vec<usize> = pages.into_iter().flatten().collect();
            assert_eq!(flattened, items);
        }
        assert_eq!(
            paginate_actions(&[0, 1, 2, 3, 4]),
            vec![vec![0, 1, 2], vec![3, 4]]
        );
        assert_eq!(
            paginate_actions(&[0, 1, 2, 3, 4, 5]),
            vec![vec![0, 1, 2], vec![3, 4, 5]]
        );
        assert_eq!(
            paginate_actions(&[0, 1, 2, 3, 4, 5, 6]),
            vec![vec![0, 1, 2], vec![3, 4], vec![5, 6]]
        );
    }

    #[test]
    fn summarize_selection_formats_counts_sizes_and_dup_badge() {
        let unique = format!(
            "metapouch_summary_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        assert!(std::fs::create_dir_all(dir.join("sub")).is_ok());
        let f1 = dir.join("a.bin");
        let f2 = dir.join("b.bin");
        assert!(std::fs::write(&f1, vec![0xAAu8; 512]).is_ok());
        assert!(std::fs::write(&f2, vec![0xAAu8; 512]).is_ok());

        let s_dup = summarize_selection(&[f1.clone(), f2.clone()], Some(true));
        assert_eq!(s_dup, "파일 2개 · 1.0 KiB · ✓ 내용 동일");

        let s_mix = summarize_selection(&[f1, dir.join("sub")], Some(false));
        assert_eq!(s_mix, "파일 1개 · 폴더 1개 · 512 B");

        let s_dir = summarize_selection(&[dir.join("sub")], None);
        assert_eq!(s_dir, "폴더 1개");

        assert!(std::fs::remove_dir_all(&dir).is_ok());
    }

    #[test]
    fn push_mcp_inbox_to_roundtrips_json_atomically() {
        let unique = format!(
            "metapouch_inbox_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        let target = dir.join("inbox.json");
        let paths = vec![
            PathBuf::from("C:/demo/alpha.mpch"),
            PathBuf::from("C:/demo/beta.txt"),
        ];

        assert!(push_mcp_inbox_to(&target, &paths, Some("check logs")).is_ok());
        let raw = std::fs::read_to_string(&target);
        assert!(raw.is_ok());
        let parsed: Result<InboxPayload, _> = serde_json::from_str(&raw.unwrap_or_default());
        assert!(parsed.is_ok());
        let payload = parsed.unwrap_or_default();
        assert_eq!(payload.paths.len(), 2);
        assert_eq!(payload.paths[0], "C:/demo/alpha.mpch");
        assert_eq!(payload.note.as_deref(), Some("check logs"));
        assert!(payload.updated_unix_secs > 0);
        assert!(!target.with_file_name("inbox.json.tmp").exists());

        assert!(std::fs::remove_dir_all(&dir).is_ok());
    }
}
