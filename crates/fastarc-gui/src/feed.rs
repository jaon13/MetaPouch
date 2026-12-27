//! Store-compliant optional HTTPS feed client for version update checks and localized
//! direct-sponsor copy displayed by Metapy. Zero third-party ad SDKs, zero PII, zero tracking.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crossbeam_channel::Sender;
use serde::{Deserialize, Serialize};

use crate::i18n::UiLanguage;

/// Default HTTPS endpoint for update & direct-sponsor metadata.
/// Override at runtime with `METAPOUCH_FEED_URL` (HTTPS only).
pub const DEFAULT_FEED_URL: &str =
    "https://raw.githubusercontent.com/jaon13/MetaPouch-Public/main/feed/metapouch_feed.json";
pub const STORE_DEEP_LINK: &str = "ms-windows-store://pdp/?productid=9N3NNPJR0C6P";
pub const RELEASES_URL: &str = "https://github.com/jaon13/MetaPouch-Public/releases/latest";
pub const SPONSOR_INQUIRY_URL: &str = "https://github.com/jaon13/MetaPouch-Public/issues";

const CACHE_TTL_SECS: u64 = 6 * 3600;
const MAX_FEED_BYTES: usize = 64 * 1024;

/// Localized text map shipped inside [`RemoteFeed`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalizedText {
    pub ko: Option<String>,
    pub en: Option<String>,
    pub zh: Option<String>,
    pub ja: Option<String>,
    pub es: Option<String>,
}

impl LocalizedText {
    /// Pick the best available translation for `lang` with clean fallback (`en` -> `ko` -> any).
    #[must_use]
    pub fn pick(&self, lang: UiLanguage) -> Option<&str> {
        let exact = match lang {
            UiLanguage::Ko => self.ko.as_deref(),
            UiLanguage::En => self.en.as_deref(),
            UiLanguage::Zh => self.zh.as_deref(),
            UiLanguage::Ja => self.ja.as_deref(),
            UiLanguage::Es => self.es.as_deref(),
        };
        exact
            .or(self.en.as_deref())
            .or(self.ko.as_deref())
            .or(self.zh.as_deref())
            .or(self.ja.as_deref())
            .or(self.es.as_deref())
            .filter(|s| !s.trim().is_empty())
    }
}

/// One direct-sponsor slot delivered in [`RemoteFeed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAdSlot {
    pub id: String,
    pub url: String,
    pub speech: LocalizedText,
    pub panel_title: LocalizedText,
    pub panel_sub: LocalizedText,
}

/// Remote JSON manifest controlling update notifications and Metapy's sponsor signboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFeed {
    pub schema_version: u32,
    pub latest_version: String,
    pub store_url: Option<String>,
    pub release_url: Option<String>,
    #[serde(default)]
    pub ads: Vec<RemoteAdSlot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedFeedEnvelope {
    fetched_unix_secs: u64,
    feed: RemoteFeed,
}

/// Result pushed back to the GUI thread from [`spawn_feed_sync`].
#[derive(Debug, Clone)]
pub struct FeedSyncResult {
    pub feed: Option<RemoteFeed>,
    pub manual: bool,
    pub fetch_ok: bool,
}

/// Strictly permit only `https://` or `ms-windows-store://` links with no control chars.
#[must_use]
pub fn is_safe_external_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return false;
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    trimmed.starts_with("https://") || trimmed.starts_with("ms-windows-store://")
}

/// Strictly permit only `https://` links safe to pass to Linux CLI helpers (`xdg-open`, `curl`).
#[cfg(any(target_os = "linux", test))]
#[must_use]
pub fn is_safe_linux_external_url(url: &str) -> bool {
    is_safe_external_url(url)
        && url.starts_with("https://")
        && !url.trim().starts_with('-')
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Compare two `major.minor.patch` version strings (optional leading `v` and `-pre` suffix).
#[must_use]
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (parse_semver_core(latest), parse_semver_core(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn parse_semver_core(raw: &str) -> Option<(u64, u64, u64)> {
    let s = raw.trim().strip_prefix(['v', 'V']).unwrap_or(raw.trim());
    let core = s.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

/// Open a validated external URL (`https://` or `ms-windows-store://`) via the OS shell.
pub fn open_external_url(url: &str) -> bool {
    if !is_safe_external_url(url) {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{PCWSTR, w};
        let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated UTF-16 and lives for the duration of `ShellExecuteW`.
        let res = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        res.0 as isize > 32
    }
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};
        if !is_safe_linux_external_url(url) {
            return false;
        }
        Command::new("xdg-open")
            .arg("--")
            .arg(url.trim())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        false
    }
}

/// Platform-standard local feed cache path.
#[must_use]
pub fn cache_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|d| !d.is_empty())
            .map(|d| PathBuf::from(d).join("MetaPouch").join("feed_cache.json"))
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return Some(PathBuf::from(xdg).join("metapouch").join("feed_cache.json"));
        }
        std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("metapouch")
                .join("feed_cache.json")
        })
    }
}

/// Load a previously cached [`RemoteFeed`] alongside its fetch timestamp (unix seconds).
#[must_use]
pub fn load_cached_feed() -> Option<(RemoteFeed, u64)> {
    let path = cache_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let env = serde_json::from_str::<CachedFeedEnvelope>(&raw).ok()?;
    let mut feed = env.feed;
    feed.ads.retain(|a| is_safe_external_url(&a.url));
    Some((feed, env.fetched_unix_secs))
}

fn save_cached_feed_to(path: &Path, feed: &RemoteFeed) {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        eprintln!("Meta-Pouch: failed to create feed cache dir: {e}");
        return;
    }
    let env = CachedFeedEnvelope {
        fetched_unix_secs: now_unix_secs(),
        feed: feed.clone(),
    };
    let Ok(json) = serde_json::to_string_pretty(&env) else {
        return;
    };
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("feed_cache.json");
    let tmp = path.with_file_name(format!("{file_name}.tmp"));
    if std::fs::write(&tmp, json).is_ok()
        && let Err(e) = std::fs::rename(&tmp, path)
    {
        eprintln!("Meta-Pouch: failed to save feed cache: {e}");
        if let Err(rm_err) = std::fs::remove_file(&tmp)
            && rm_err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("Meta-Pouch: failed to remove temp feed cache: {rm_err}");
        }
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn resolve_feed_url() -> String {
    if let Ok(custom) = std::env::var("METAPOUCH_FEED_URL")
        && custom.trim().starts_with("https://")
        && is_safe_external_url(&custom)
    {
        return custom.trim().to_owned();
    }
    DEFAULT_FEED_URL.to_owned()
}

/// Spawn a non-blocking background thread to check cache freshness and optionally fetch the
/// latest [`RemoteFeed`] over HTTPS without tracking or blocking the UI thread.
pub fn spawn_feed_sync(ctx: egui::Context, tx: Sender<FeedSyncResult>, manual: bool) {
    let url = resolve_feed_url();
    if let Err(e) = std::thread::Builder::new()
        .name("metapouch-feed-sync".to_owned())
        .spawn(move || {
            let cached = load_cached_feed();
            if !manual
                && let Some((feed, fetched_at)) = &cached
                && now_unix_secs().saturating_sub(*fetched_at) < CACHE_TTL_SECS
            {
                send_and_wake(&tx, &ctx, Some(feed.clone()), manual, true);
                return;
            }

            match fetch_https_json(&url) {
                Ok(mut feed) => {
                    feed.ads.retain(|a| is_safe_external_url(&a.url));
                    if let Some(path) = cache_path() {
                        save_cached_feed_to(&path, &feed);
                    }
                    send_and_wake(&tx, &ctx, Some(feed), manual, true);
                }
                Err(_) => {
                    send_and_wake(&tx, &ctx, cached.map(|(f, _)| f), manual, false);
                }
            }
        })
    {
        eprintln!("Meta-Pouch: failed to spawn feed sync thread: {e}");
    }
}

fn send_and_wake(
    tx: &Sender<FeedSyncResult>,
    ctx: &egui::Context,
    feed: Option<RemoteFeed>,
    manual: bool,
    fetch_ok: bool,
) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "main UI channel may drop during application exit"
    )]
    let _ = tx.send(FeedSyncResult {
        feed,
        manual,
        fetch_ok,
    });
    ctx.request_repaint();
}

#[cfg(target_os = "windows")]
fn parse_https_host_path(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("https://")?;
    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() => (h, p.parse::<u16>().ok()?),
        _ => (authority, 443u16),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_owned(), port, path_part.to_owned()))
}

#[cfg(target_os = "windows")]
fn fetch_https_json(url: &str) -> Result<RemoteFeed, String> {
    use core::ffi::c_void;
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::{PCWSTR, w};

    struct WinHttpHandle(*mut c_void);
    impl Drop for WinHttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by a WinHTTP open/connect call and closed once.
                let _closed = unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    let (host, port, path) =
        parse_https_host_path(url).ok_or_else(|| "invalid HTTPS feed URL".to_owned())?;
    let host_w: Vec<u16> = host.encode_utf16().chain(std::iter::once(0)).collect();
    let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: Static user-agent literal is NUL-terminated UTF-16; returns owned WinHTTP session handle.
    let session = WinHttpHandle(unsafe {
        WinHttpOpen(
            w!("Meta-Pouch/0.1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err("WinHttpOpen failed".to_owned());
    }

    // SAFETY: `session.0` is a valid non-null WinHTTP session handle.
    let _to = unsafe { WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000) };

    // SAFETY: `session.0` is valid and `host_w` is NUL-terminated UTF-16.
    let connect =
        WinHttpHandle(unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0) });
    if connect.0.is_null() {
        return Err("WinHttpConnect failed".to_owned());
    }

    // SAFETY: `connect.0` is valid and `path_w` is NUL-terminated UTF-16; TLS enforced via `WINHTTP_FLAG_SECURE`.
    let request = WinHttpHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if request.0.is_null() {
        return Err("WinHttpOpenRequest failed".to_owned());
    }

    // SAFETY: `request.0` is valid with no optional request body or extra headers.
    unsafe { WinHttpSendRequest(request.0, None, None, 0, 0, 0) }
        .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
    // SAFETY: `request.0` was successfully sent.
    unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }
        .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: `status_code` points to a 4-byte writable buffer matching `status_len`.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status_code).cast()),
            &raw mut status_len,
            std::ptr::null_mut(),
        )
    }
    .map_err(|e| format!("WinHttpQueryHeaders failed: {e}"))?;
    if status_code != 200 {
        return Err(format!("HTTP {status_code}"));
    }

    let mut body: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let mut read_bytes: u32 = 0;
        // SAFETY: `chunk` is a writable 4096-byte stack buffer; `read_bytes` receives count read.
        unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &raw mut read_bytes,
            )
        }
        .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
        if read_bytes == 0 {
            break;
        }
        if body.len().saturating_add(read_bytes as usize) > MAX_FEED_BYTES {
            return Err("feed exceeds max size".to_owned());
        }
        body.extend_from_slice(&chunk[..read_bytes as usize]);
    }

    serde_json::from_slice::<RemoteFeed>(&body).map_err(|e| format!("invalid feed JSON: {e}"))
}

#[cfg(target_os = "linux")]
fn fetch_https_json(url: &str) -> Result<RemoteFeed, String> {
    use std::process::{Command, Stdio};

    if !is_safe_linux_external_url(url) {
        return Err("invalid HTTPS feed URL".to_owned());
    }
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--tlsv1.2",
            "--max-time",
            "5",
            "--max-filesize",
            "65536",
            "--user-agent",
            "Meta-Pouch/0.1.0",
            "--",
            url.trim(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("curl unavailable or failed to launch: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.trim();
        return if msg.is_empty() {
            Err(format!("curl exited with status {}", output.status))
        } else {
            Err(format!("curl failed: {msg}"))
        };
    }
    if output.stdout.len() > MAX_FEED_BYTES {
        return Err("feed exceeds max size".to_owned());
    }
    serde_json::from_slice::<RemoteFeed>(&output.stdout)
        .map_err(|e| format!("invalid feed JSON: {e}"))
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn fetch_https_json(_url: &str) -> Result<RemoteFeed, String> {
    Err("online feed sync is only supported on Windows and Linux builds".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert!(is_newer_version("0.2.0", "0.1.0"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(is_newer_version("0.1.1-rc.1", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.0.9", "0.1.0"));
        assert!(!is_newer_version("invalid", "0.1.0"));
    }

    #[test]
    fn safe_external_url_allows_only_https_and_store() {
        assert!(is_safe_external_url(
            "https://github.com/jaon13/MetaPouch-Public/issues"
        ));
        assert!(is_safe_external_url(STORE_DEEP_LINK));
        assert!(!is_safe_external_url("http://example.com"));
        assert!(!is_safe_external_url("file:///C:/Windows/cmd.exe"));
        assert!(!is_safe_external_url("javascript:alert(1)"));
        assert!(!is_safe_external_url("https://bad url.com"));
    }

    #[test]
    fn safe_linux_external_url_allows_only_strict_https() {
        assert!(is_safe_linux_external_url(
            "https://github.com/jaon13/MetaPouch-Public/issues"
        ));
        assert!(!is_safe_linux_external_url(STORE_DEEP_LINK));
        assert!(!is_safe_linux_external_url("http://example.com"));
        assert!(!is_safe_linux_external_url("-https://example.com"));
        assert!(!is_safe_linux_external_url("https://bad url.com"));
        assert!(!is_safe_linux_external_url(" https://example.com"));
        assert!(!is_safe_linux_external_url("https://example.com "));
        assert!(!is_safe_linux_external_url("javascript:alert(1)"));
    }

    #[test]
    fn localized_text_fallback_and_bundled_feed_parse() {
        let raw = include_str!("../../../feed/metapouch_feed.json");
        let parsed = serde_json::from_str::<RemoteFeed>(raw);
        assert!(parsed.is_ok(), "bundled feed JSON must deserialize cleanly");
        let feed = parsed.unwrap_or(RemoteFeed {
            schema_version: 0,
            latest_version: String::new(),
            store_url: None,
            release_url: None,
            ads: Vec::new(),
        });
        assert_eq!(feed.schema_version, 1);
        assert!(!feed.ads.is_empty());
        for ad in &feed.ads {
            assert!(is_safe_external_url(&ad.url));
            for &lang in UiLanguage::ALL {
                assert!(ad.speech.pick(lang).is_some());
                assert!(ad.panel_title.pick(lang).is_some());
                assert!(ad.panel_sub.pick(lang).is_some());
            }
        }
    }
}
