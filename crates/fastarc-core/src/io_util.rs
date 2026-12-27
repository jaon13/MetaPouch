use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use walkdir::WalkDir;

use crate::error::{FastArcError, Result};

/// Execute `f` inside a cached Rayon thread pool capped at `threads` (minimum 1).
pub fn run_in_pool<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> Result<R> {
    let n = threads.max(1);
    if n == 1 {
        return Ok(f());
    }
    if rayon::current_thread_index().is_some() && rayon::current_num_threads() <= n {
        return Ok(f());
    }
    let pool = cached_pool(n)?;
    Ok(pool.install(f))
}

fn cached_pool(threads: usize) -> Result<Arc<rayon::ThreadPool>> {
    static POOLS: OnceLock<Mutex<HashMap<usize, Arc<rayon::ThreadPool>>>> = OnceLock::new();
    let map = POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let guard = map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pool) = guard.get(&threads) {
            return Ok(Arc::clone(pool));
        }
    }
    let built = Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .map_err(|e| {
                FastArcError::Io(io::Error::other(format!(
                    "failed to build rayon pool ({threads} threads): {e}"
                )))
            })?,
    );
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let pool = guard.entry(threads).or_insert_with(|| Arc::clone(&built));
    Ok(Arc::clone(pool))
}

/// Cap parallel writer threads when a batch consists of many small files.
#[must_use]
pub fn adaptive_small_file_threads(
    requested_threads: usize,
    file_count: usize,
    total_bytes: u64,
) -> usize {
    if file_count >= 256 && (total_bytes / file_count.max(1) as u64) < 64 * 1024 {
        requested_threads.clamp(1, 4)
    } else {
        requested_threads.max(1)
    }
}

/// Thread-safe, lock-free positional file reader (`seek_read` on Windows, `read_at` on Unix).
pub struct PositionalRead {
    file: File,
    len: u64,
}

impl PositionalRead {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }

    #[inline]
    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Read `buf.len()` bytes starting at `offset` without mutating any shared cursor.
    pub fn read_exact_at(&self, buf: &mut [u8], mut offset: u64) -> io::Result<()> {
        let mut remaining = buf;
        while !remaining.is_empty() {
            let n = self.read_chunk_at(remaining, offset)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected EOF during positional read",
                ));
            }
            offset = offset.saturating_add(n as u64);
            remaining = &mut remaining[n..];
        }
        Ok(())
    }

    #[cfg(windows)]
    fn read_chunk_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        use std::os::windows::fs::FileExt;
        self.file.seek_read(buf, offset)
    }

    #[cfg(unix)]
    fn read_chunk_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        use std::os::unix::fs::FileExt;
        self.file.read_at(buf, offset)
    }

    #[cfg(not(any(windows, unix)))]
    fn read_chunk_at(&self, _buf: &mut [u8], _offset: u64) -> io::Result<usize> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "positional read not supported on this platform",
        ))
    }

    /// Allocate a buffer and read `len` bytes at `offset`.
    pub fn read_vec_at(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let end = offset
            .checked_add(len as u64)
            .ok_or_else(|| FastArcError::InvalidArchive("offset overflow".to_owned()))?;
        if end > self.len {
            return Err(FastArcError::InvalidArchive(format!(
                "read out of bounds: {offset}+{len} > {}",
                self.len
            )));
        }
        let mut buf = vec![0u8; len];
        self.read_exact_at(&mut buf, offset)?;
        Ok(buf)
    }
}

/// Normalize and validate an archive entry path against Zip Slip, absolute paths,
/// drive prefixes, null bytes, and Windows reserved device names.
pub fn sanitize_archive_path(raw: &str) -> Result<PathBuf> {
    if raw.contains('\0') {
        return Err(FastArcError::PathTraversal(raw.to_owned()));
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(FastArcError::PathTraversal(raw.to_owned()));
    }
    // Reject Windows drive prefixes like "C:" or "C:/foo".
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(FastArcError::PathTraversal(raw.to_owned()));
    }

    let mut clean = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(FastArcError::PathTraversal(raw.to_owned()));
        }
        if part.contains(':') {
            return Err(FastArcError::PathTraversal(raw.to_owned()));
        }
        if is_windows_reserved_name(part) {
            return Err(FastArcError::PathTraversal(format!(
                "reserved device name in '{raw}'"
            )));
        }
        clean.push(part);
    }

    // Double-check OS path parser finds only normal components.
    for comp in clean.components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(FastArcError::PathTraversal(raw.to_owned()));
        }
    }
    Ok(clean)
}

fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Format an archive-relative path with forward slashes (ZIP/TAR/FARC standard).
#[must_use]
pub fn normalize_entry_name(rel: &Path, is_dir: bool) -> String {
    let mut s = String::new();
    for comp in rel.components() {
        if let Component::Normal(part) = comp {
            if !s.is_empty() {
                s.push('/');
            }
            s.push_str(&part.to_string_lossy());
        }
    }
    if is_dir && !s.is_empty() && !s.ends_with('/') {
        s.push('/');
    }
    s
}

/// Cache of already-created directories to eliminate redundant `create_dir_all` syscalls
/// during parallel extraction.
pub struct DirCache {
    created: Mutex<HashSet<PathBuf>>,
}

impl Default for DirCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DirCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            created: Mutex::new(HashSet::new()),
        }
    }

    /// Pre-create all unique parent directories upfront before launching parallel workers.
    pub fn precreate_parents<'a>(
        &self,
        out_dir: &Path,
        rel_paths: impl Iterator<Item = &'a Path>,
    ) -> Result<()> {
        let mut unique: HashSet<PathBuf> = HashSet::new();
        unique.insert(out_dir.to_path_buf());
        for rel in rel_paths {
            if let Some(parent) = out_dir.join(rel).parent()
                && !parent.as_os_str().is_empty()
            {
                unique.insert(parent.to_path_buf());
            }
        }
        let mut dirs: Vec<PathBuf> = unique.into_iter().collect();
        dirs.sort_by_key(|p| p.components().count());
        let mut guard = self
            .created
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for d in dirs {
            if guard.insert(d.clone()) {
                fs::create_dir_all(&d)?;
            }
        }
        Ok(())
    }

    /// Ensure `dir` exists (thread-safe fast path when already pre-created).
    pub fn ensure_dir(&self, dir: &Path) -> Result<()> {
        if dir.as_os_str().is_empty() {
            return Ok(());
        }
        {
            let guard = self
                .created
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.contains(dir) {
                return Ok(());
            }
        }
        fs::create_dir_all(dir)?;
        let mut guard = self
            .created
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(dir.to_path_buf());
        Ok(())
    }
}

/// Fast heuristic checking whether a file is likely already compressed / incompressible.
#[must_use]
pub fn is_likely_incompressible(path: &Path, sample: &[u8]) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "jpg"
                | "jpeg"
                | "png"
                | "webp"
                | "gif"
                | "avif"
                | "heic"
                | "mp4"
                | "mkv"
                | "avi"
                | "mov"
                | "webm"
                | "mp3"
                | "ogg"
                | "opus"
                | "flac"
                | "aac"
                | "m4a"
                | "zip"
                | "zipx"
                | "7z"
                | "rar"
                | "gz"
                | "zst"
                | "xz"
                | "bz2"
                | "lz4"
                | "br"
                | "lz"
                | "sz"
                | "mpch"
                | "woff2"
                | "ktx2"
                | "parquet"
        ) {
            return true;
        }
    }

    // Entropy/LZ4 probe on a small prefix when file has an unknown extension.
    if sample.len() >= 4096 {
        let probe = &sample[..4096];
        let compressed = lz4_flex::block::compress(probe);
        if compressed.len() >= (probe.len() * 98) / 100 {
            return true;
        }
    }
    false
}

/// Source file discovered from input paths prior to archiving.
#[derive(Debug, Clone)]
pub struct SourceItem {
    pub abs_path: PathBuf,
    pub entry_name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_unix_secs: i64,
}

/// Walk input files/directories deterministically and return normalized `SourceItem`s.
pub fn collect_inputs(inputs: &[PathBuf]) -> Result<Vec<SourceItem>> {
    let mut items = Vec::new();
    for input in inputs {
        let meta = fs::metadata(input)?;
        if meta.is_file() {
            let name = input
                .file_name()
                .ok_or_else(|| {
                    FastArcError::InvalidArchive("input path has no file name".to_owned())
                })?
                .to_string_lossy()
                .into_owned();
            items.push(SourceItem {
                abs_path: input.clone(),
                entry_name: name,
                is_dir: false,
                size: meta.len(),
                modified_unix_secs: mtime_unix_secs(&meta),
            });
        } else if meta.is_dir() {
            let root = input.parent().unwrap_or_else(|| Path::new(""));
            let root_has_name = input.file_name().is_some();
            for dent in WalkDir::new(input).follow_links(false).sort_by_file_name() {
                let dent = dent.map_err(|e| FastArcError::Io(io::Error::other(e)))?;
                let path = dent.path();
                let rel = if root_has_name && !root.as_os_str().is_empty() {
                    path.strip_prefix(root).unwrap_or(path)
                } else {
                    path.strip_prefix(input).unwrap_or(path)
                };
                if rel.as_os_str().is_empty() {
                    continue;
                }
                let fmeta = dent
                    .metadata()
                    .map_err(|e| FastArcError::Io(io::Error::other(e)))?;
                let is_dir = fmeta.is_dir();
                let entry_name = normalize_entry_name(rel, is_dir);
                if entry_name.is_empty() {
                    continue;
                }
                items.push(SourceItem {
                    abs_path: path.to_path_buf(),
                    entry_name,
                    is_dir,
                    size: if is_dir { 0 } else { fmeta.len() },
                    modified_unix_secs: mtime_unix_secs(&fmeta),
                });
            }
        }
    }
    Ok(items)
}

/// Extract Unix timestamp seconds from filesystem metadata.
#[must_use]
pub fn mtime_unix_secs(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Apply a Unix timestamp as the file's modification time on an already-open `File` (best-effort).
pub fn set_handle_mtime(file: &File, unix_secs: i64) {
    if unix_secs > 0 {
        let st = std::time::UNIX_EPOCH + std::time::Duration::from_secs(unix_secs as u64);
        let times = fs::FileTimes::new().set_modified(st);
        #[expect(
            clippy::let_underscore_must_use,
            reason = "restoring mtime is strictly best-effort and must not fail extraction"
        )]
        let _ = file.set_times(times);
    }
}

/// Write `data` to `path` and set its modification time on the same open handle
/// (avoids a second NTFS open/close syscall and antivirus rescan per file).
pub fn write_file_with_mtime(path: &Path, data: &[u8], unix_secs: Option<i64>) -> Result<()> {
    use std::io::Write;
    let mut file = File::create(path)?;
    file.write_all(data)?;
    if let Some(secs) = unix_secs {
        set_handle_mtime(&file, secs);
    }
    Ok(())
}

/// Apply a Unix timestamp as the file's modification time (best-effort).
pub fn set_file_mtime(path: &Path, unix_secs: i64) {
    if unix_secs > 0
        && let Ok(file) = fs::OpenOptions::new().write(true).open(path)
    {
        set_handle_mtime(&file, unix_secs);
    }
}

/// Build a case-normalized entry filter set if selective extraction was requested.
#[must_use]
pub fn build_filter_set(filter: Option<&[String]>) -> Option<HashSet<String>> {
    filter.map(|list| {
        list.iter()
            .map(|s| s.replace('\\', "/").trim_start_matches('/').to_owned())
            .collect()
    })
}

/// Check whether an entry name passes the optional selective-extraction filter.
#[must_use]
pub fn matches_filter(entry: &str, filter: Option<&HashSet<String>>) -> bool {
    let Some(set) = filter else {
        return true;
    };
    let norm = entry.replace('\\', "/");
    let trimmed = norm.trim_start_matches('/');
    set.contains(trimmed)
        || set.iter().any(|prefix| {
            trimmed.starts_with(prefix)
                && (prefix.ends_with('/') || trimmed.as_bytes().get(prefix.len()) == Some(&b'/'))
        })
}

/// Decode a legacy ZIP filename (UTF-8 flag or EUC-KR/CP949 fallback for Korean archives).
#[must_use]
pub fn decode_zip_name(raw: &[u8], utf8_flag: bool) -> String {
    if utf8_flag {
        return String::from_utf8_lossy(raw).into_owned();
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_owned();
    }
    let (decoded, _, _) = encoding_rs::EUC_KR.decode(raw);
    decoded.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_in_pool_caps_nested_threads() -> Result<()> {
        assert_eq!(run_in_pool(1, || 42usize)?, 42);
        let nested = run_in_pool(4, || run_in_pool(2, rayon::current_num_threads))??;
        assert_eq!(nested, 2);
        let same_or_wider = run_in_pool(2, || run_in_pool(4, rayon::current_num_threads))??;
        assert_eq!(same_or_wider, 2);
        Ok(())
    }

    #[test]
    fn adaptive_threads_and_mpch_extension() {
        assert_eq!(adaptive_small_file_threads(16, 256, 256 * 1024), 4);
        assert_eq!(adaptive_small_file_threads(2, 256, 256 * 1024), 2);
        assert_eq!(adaptive_small_file_threads(16, 255, 255 * 1024), 16);
        assert_eq!(adaptive_small_file_threads(16, 256, 256 * 64 * 1024), 16);
        assert_eq!(adaptive_small_file_threads(0, 10, 100), 1);
        assert!(is_likely_incompressible(Path::new("archive.mpch"), &[]));
        assert!(!is_likely_incompressible(Path::new("archive.farc"), &[]));
    }
}
