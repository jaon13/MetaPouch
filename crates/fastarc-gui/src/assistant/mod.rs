//! Cross-platform Explorer assistant bridge, Top-3 radial pagination, selection summary,
//! and atomic MCP inbox writer (`inbox.json`).

pub mod overlay;
pub mod pocket;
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

/// Action invoked from OS Explorer right-click cascading menus (`--ctx-*` CLI flags).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextCommand {
    ExtractFolder(PathBuf),
    ExtractHere(PathBuf),
    CompressMpch(PathBuf),
    CompressZip(PathBuf),
    PocketIn(PathBuf),
    PocketOutCopy(PathBuf),
    PocketOutMove(PathBuf),
    PocketCompress(PathBuf),
    PocketClear,
}

impl ContextCommand {
    /// Encode as `<verb>` or `<verb>\n<path>` for single-instance `WM_COPYDATA` transport.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    #[must_use]
    pub fn encode(&self) -> String {
        match self {
            Self::ExtractFolder(p) => format!("extract_folder\n{}", p.to_string_lossy()),
            Self::ExtractHere(p) => format!("extract_here\n{}", p.to_string_lossy()),
            Self::CompressMpch(p) => format!("compress_mpch\n{}", p.to_string_lossy()),
            Self::CompressZip(p) => format!("compress_zip\n{}", p.to_string_lossy()),
            Self::PocketIn(p) => format!("pocket_in\n{}", p.to_string_lossy()),
            Self::PocketOutCopy(p) => format!("pocket_out_copy\n{}", p.to_string_lossy()),
            Self::PocketOutMove(p) => format!("pocket_out_move\n{}", p.to_string_lossy()),
            Self::PocketCompress(p) => format!("pocket_compress\n{}", p.to_string_lossy()),
            Self::PocketClear => "pocket_clear".to_owned(),
        }
    }

    /// Decode a payload produced by [`Self::encode`].
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    #[must_use]
    pub fn decode(raw: &str) -> Option<Self> {
        let (verb, rest) = match raw.split_once('\n') {
            Some((v, r)) => (v.trim(), r.trim()),
            None => (raw.trim(), ""),
        };
        if verb == "pocket_clear" {
            return Some(Self::PocketClear);
        }
        if rest.is_empty() {
            return None;
        }
        let path = PathBuf::from(rest);
        match verb {
            "extract_folder" => Some(Self::ExtractFolder(path)),
            "extract_here" => Some(Self::ExtractHere(path)),
            "compress_mpch" => Some(Self::CompressMpch(path)),
            "compress_zip" => Some(Self::CompressZip(path)),
            "pocket_in" => Some(Self::PocketIn(path)),
            "pocket_out_copy" => Some(Self::PocketOutCopy(path)),
            "pocket_out_move" => Some(Self::PocketOutMove(path)),
            "pocket_compress" => Some(Self::PocketCompress(path)),
            _ => None,
        }
    }
}

/// Events emitted from the background Explorer / system-tray assistant thread to the GUI.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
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
    ContextCommand(ContextCommand),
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
        #[cfg(target_os = "windows")]
        {
            if self.stop.swap(true, Ordering::SeqCst) {
                return;
            }
            win_hook::post_quit(&self.thread_id);
            if let Ok(mut guard) = self.join.lock()
                && let Some(handle) = guard.take()
                && handle.join().is_err()
            {
                eprintln!("MetaPouch: assistant thread terminated unexpectedly");
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.stop.store(true, Ordering::SeqCst);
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
    ctx_cmd: Option<&ContextCommand>,
    tray_only: bool,
) -> Option<SingleInstanceGuard> {
    #[cfg(target_os = "windows")]
    {
        win_hook::acquire_single_instance(open_path, ctx_cmd, tray_only)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (open_path, ctx_cmd, tray_only);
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

/// Hint the OS to reclaim unused working-set pages when idling in the tray.
pub fn trim_working_set() {
    #[cfg(target_os = "windows")]
    {
        win_hook::trim_working_set();
    }
}

#[cfg(target_os = "linux")]
fn linux_autostart_file() -> Result<PathBuf, String> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg)
            .join("autostart")
            .join("io.github.jaon13.MetaPouch.desktop"));
    }
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("autostart")
                .join("io.github.jaon13.MetaPouch.desktop")
        })
        .ok_or_else(|| "HOME/XDG_CONFIG_HOME is not set".to_owned())
}

/// Check whether OS sign-in autostart is currently enabled.
#[must_use]
pub fn is_autostart_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        win_hook::is_autostart_enabled()
    }
    #[cfg(target_os = "linux")]
    {
        linux_autostart_file().is_ok_and(|p| p.is_file())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        false
    }
}

/// Enable or disable OS sign-in autostart (Windows `HKCU\...\Run` / Linux XDG autostart).
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_hook::set_autostart(enabled)
    }
    #[cfg(target_os = "linux")]
    {
        let file = linux_autostart_file()?;
        if enabled {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
            }
            let exe = std::env::current_exe()
                .map_err(|e| format!("failed to resolve current executable: {e}"))?;
            let exec_cmd = format_desktop_exec_path(&exe);
            let content = format!(
                "[Desktop Entry]\n\
                 Type=Application\n\
                 Name=Meta-Pouch\n\
                 Exec={exec_cmd} --tray\n\
                 Icon=io.github.jaon13.MetaPouch\n\
                 Terminal=false\n\
                 X-GNOME-Autostart-enabled=true\n"
            );
            std::fs::write(&file, content)
                .map_err(|e| format!("failed to write {}: {e}", file.display()))
        } else {
            match std::fs::remove_file(&file) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("failed to remove {}: {e}", file.display())),
            }
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = enabled;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn linux_data_dir() -> Result<PathBuf, String> {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg));
    }
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".local").join("share"))
        .ok_or_else(|| "could not determine XDG_DATA_HOME or HOME".to_owned())
}

#[cfg(target_os = "linux")]
fn format_desktop_exec_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let needs_quote = raw.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\''
                    | '\\'
                    | '`'
                    | '$'
                    | '>'
                    | '<'
                    | '~'
                    | '|'
                    | '&'
                    | ';'
                    | '*'
                    | '?'
                    | '#'
                    | '('
                    | ')'
            )
    });
    if !needs_quote {
        return raw.replace('%', "%%");
    }
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '"' | '\\' | '`' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            '%' => out.push_str("%%"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

#[cfg(target_os = "linux")]
fn run_linux_db_refresh(program: &str, arg: &Path) {
    use std::process::{Command, Stdio};
    match Command::new(program)
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => {
            eprintln!("Meta-Pouch: {program} exited with status {status}");
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            eprintln!("Meta-Pouch: failed to run {program}: {e}");
        }
    }
}

/// Register `.mpch` file association & custom Metapy pouch icon under `HKCU\Software\Classes`
/// on Windows, or XDG MIME/desktop/icon directories on Linux.
pub fn register_mpch_association() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_hook::register_mpch_association()
    }
    #[cfg(target_os = "linux")]
    {
        let data_dir = linux_data_dir()?;
        let mime_dir = data_dir.join("mime");
        let mime_pkg_dir = mime_dir.join("packages");
        let apps_dir = data_dir.join("applications");
        let app_icon_dir = data_dir.join("icons/hicolor/256x256/apps");
        let mime_icon_dir = data_dir.join("icons/hicolor/256x256/mimetypes");

        for dir in [&mime_pkg_dir, &apps_dir, &app_icon_dir, &mime_icon_dir] {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
        }

        let mime_xml = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n",
            "  <mime-type type=\"application/x-metapouch\">\n",
            "    <comment>Meta-Pouch Archive</comment>\n",
            "    <comment xml:lang=\"ko\">Meta-Pouch 압축 파일</comment>\n",
            "    <icon name=\"application-x-metapouch\"/>\n",
            "    <glob pattern=\"*.mpch\"/>\n",
            "    <magic priority=\"80\">\n",
            "      <match type=\"string\" offset=\"0\" value=\"MPCH\"/>\n",
            "    </magic>\n",
            "  </mime-type>\n",
            "</mime-info>\n",
        );
        let mime_file = mime_pkg_dir.join("metapouch.xml");
        std::fs::write(&mime_file, mime_xml)
            .map_err(|e| format!("failed to write {}: {e}", mime_file.display()))?;

        let exe = std::env::current_exe()
            .map_err(|e| format!("failed to resolve current executable path: {e}"))?;
        let exec_cmd = format_desktop_exec_path(&exe);
        let desktop_entry = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Meta-Pouch\n\
             GenericName=Archive Manager\n\
             GenericName[ko]=압축 관리자\n\
             Comment=Fast modern archive manager for MPCH, ZIP, 7Z, TAR and more\n\
             Comment[ko]=MPCH, ZIP, 7Z, TAR 등을 지원하는 빠르고 모던한 압축 관리자\n\
             Exec={exec_cmd} %F\n\
             Icon=io.github.jaon13.MetaPouch\n\
             Terminal=false\n\
             Categories=Utility;Archiving;Compression;\n\
             StartupWMClass=Meta-Pouch\n\
             MimeType=application/x-metapouch;application/zip;application/x-7z-compressed;application/x-tar;application/gzip;application/x-bzip2;application/x-xz;application/zstd;application/vnd.rar;application/x-iso9660-image;application/vnd.ms-cab-compressed;application/x-lzh-compressed;application/x-archive;application/vnd.debian.binary-package;\n"
        );
        let desktop_file = apps_dir.join("io.github.jaon13.MetaPouch.desktop");
        std::fs::write(&desktop_file, desktop_entry)
            .map_err(|e| format!("failed to write {}: {e}", desktop_file.display()))?;

        let (app_png, mpch_png) = crate::icon_gen::render_linux_icon_pair_png_256();
        let app_icon_file = app_icon_dir.join("io.github.jaon13.MetaPouch.png");
        let mime_icon_file = mime_icon_dir.join("application-x-metapouch.png");
        std::fs::write(&app_icon_file, app_png)
            .map_err(|e| format!("failed to write {}: {e}", app_icon_file.display()))?;
        std::fs::write(&mime_icon_file, mpch_png)
            .map_err(|e| format!("failed to write {}: {e}", mime_icon_file.display()))?;

        run_linux_db_refresh("update-mime-database", &mime_dir);
        run_linux_db_refresh("update-desktop-database", &apps_dir);
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Ok(())
    }
}

/// Remove `.mpch` file association keys from `HKCU\Software\Classes` on Windows,
/// or remove XDG MIME/desktop/icon files on Linux.
pub fn unregister_mpch_association() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_hook::unregister_mpch_association()
    }
    #[cfg(target_os = "linux")]
    {
        let data_dir = linux_data_dir()?;
        let mime_dir = data_dir.join("mime");
        let apps_dir = data_dir.join("applications");
        let files = [
            mime_dir.join("packages/metapouch.xml"),
            apps_dir.join("io.github.jaon13.MetaPouch.desktop"),
            data_dir.join("icons/hicolor/256x256/apps/io.github.jaon13.MetaPouch.png"),
            data_dir.join("icons/hicolor/256x256/mimetypes/application-x-metapouch.png"),
        ];
        for path in &files {
            if let Err(e) = std::fs::remove_file(path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!("failed to remove {}: {e}", path.display()));
            }
        }
        run_linux_db_refresh("update-mime-database", &mime_dir);
        run_linux_db_refresh("update-desktop-database", &apps_dir);
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Ok(())
    }
}

/// Move selected files/folders to the Windows Recycle Bin (`FOF_ALLOWUNDO`) on Windows,
/// or delegate to freedesktop trash tools (`gio`, `trash-put`, `kioclient5`, `kioclient`)
/// on Linux. Never permanently deletes files.
pub fn move_paths_to_trash(paths: &[PathBuf]) -> Result<usize, String> {
    #[cfg(target_os = "windows")]
    {
        win_hook::move_paths_to_recycle_bin(paths)
    }
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};

        if paths.is_empty() {
            return Ok(0);
        }
        let abs_paths: Vec<PathBuf> = paths
            .iter()
            .map(|p| {
                if p.is_absolute() {
                    p.clone()
                } else {
                    std::env::current_dir()
                        .map(|cwd| cwd.join(p))
                        .unwrap_or_else(|_| p.clone())
                }
            })
            .collect();

        let candidates: &[(&str, &[&str], &[&str])] = &[
            ("gio", &["trash", "--"], &[]),
            ("trash-put", &["--"], &[]),
            ("kioclient5", &["move"], &["trash:/"]),
            ("kioclient", &["move"], &["trash:/"]),
        ];

        let mut errors: Vec<String> = Vec::new();
        for &(program, prefix, suffix) in candidates {
            let mut cmd = Command::new(program);
            cmd.args(prefix)
                .args(&abs_paths)
                .args(suffix)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            match cmd.status() {
                Ok(status) if status.success() => return Ok(abs_paths.len()),
                Ok(status) => errors.push(format!("{program} exited with {status}")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    errors.push(format!("{program} not found"));
                }
                Err(e) => errors.push(format!("{program}: {e}")),
            }
        }
        Err(format!(
            "휴지통 이동 도구를 찾을 수 없거나 실패했습니다 ({}). 파일은 삭제되지 않았습니다.",
            errors.join(", ")
        ))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = paths;
        Err("휴지통 이동은 이 플랫폼에서 지원되지 않습니다.".to_owned())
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

    #[test]
    fn context_command_encode_decode_roundtrips() {
        let cases = [
            ContextCommand::ExtractFolder(PathBuf::from("C:/a/b.zip")),
            ContextCommand::ExtractHere(PathBuf::from("C:/a/b.mpch")),
            ContextCommand::CompressMpch(PathBuf::from("C:/a/dir")),
            ContextCommand::CompressZip(PathBuf::from("C:/a/file with spaces.txt")),
            ContextCommand::PocketIn(PathBuf::from("C:/a/item.png")),
            ContextCommand::PocketOutCopy(PathBuf::from("C:/dest")),
            ContextCommand::PocketOutMove(PathBuf::from("C:/dest")),
            ContextCommand::PocketCompress(PathBuf::from("C:/dest")),
            ContextCommand::PocketClear,
        ];
        for cmd in cases {
            let enc = cmd.encode();
            assert_eq!(ContextCommand::decode(&enc), Some(cmd));
        }
        assert_eq!(ContextCommand::decode("unknown\nC:/x"), None);
        assert_eq!(ContextCommand::decode("pocket_in"), None);
    }
}
