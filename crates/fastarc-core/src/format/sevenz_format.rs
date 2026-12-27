//! Pure-Rust `.7z` listing, extraction, and integrity testing via `sevenz-rust2`.

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

use sevenz_rust2::{ArchiveReader, Password};

use crate::error::{FastArcError, Result};
use crate::io_util::{DirCache, build_filter_set, matches_filter, sanitize_archive_path};
use crate::types::{
    CancelToken, CodecId, EntryMeta, ExtractOptions, FormatId, OperationStats, ProgressEvent,
    ProgressSink,
};

pub fn list_7z(archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let reader = ArchiveReader::open(archive_path, Password::empty())
        .map_err(|e| FastArcError::InvalidArchive(format!("7z open error: {e}")))?;
    let mut out = Vec::with_capacity(reader.archive().files.len());
    for entry in &reader.archive().files {
        out.push(EntryMeta {
            path: entry.name().replace('\\', "/"),
            is_dir: entry.is_directory(),
            uncompressed_size: entry.size(),
            compressed_size: entry.compressed_size,
            codec: CodecId::Xz,
            modified_unix_secs: None,
            unix_mode: None,
            checksum_hex: Some(format!("{:08x}", entry.crc)),
            encrypted: false,
        });
    }
    Ok(out)
}

pub fn extract_7z(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut reader = ArchiveReader::open(archive_path, Password::empty())
        .map_err(|e| FastArcError::InvalidArchive(format!("7z open error: {e}")))?;
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let dir_cache = DirCache::new();
    dir_cache.ensure_dir(out_dir)?;

    let mut files_done = 0u64;
    let mut bytes_out = 0u64;
    let overwrite = opts.overwrite;

    reader
        .for_each_entries(|entry, data_reader| {
            if cancel.is_cancelled() {
                return Err(sevenz_rust2::Error::Other("cancelled".into()));
            }
            let raw_name = entry.name().replace('\\', "/");
            if !matches_filter(&raw_name, filter_set.as_ref()) {
                return Ok(true);
            }
            let rel = sanitize_archive_path(&raw_name)
                .map_err(|e| sevenz_rust2::Error::Other(e.to_string().into()))?;
            if rel.as_os_str().is_empty() {
                return Ok(true);
            }
            let dest = out_dir.join(&rel);
            if entry.is_directory() {
                dir_cache
                    .ensure_dir(&dest)
                    .map_err(|e| sevenz_rust2::Error::Other(e.to_string().into()))?;
                return Ok(true);
            }
            if !overwrite && dest.exists() {
                return Ok(true);
            }
            if let Some(parent) = dest.parent() {
                dir_cache
                    .ensure_dir(parent)
                    .map_err(|e| sevenz_rust2::Error::Other(e.to_string().into()))?;
            }
            let mut f = BufWriter::with_capacity(
                256 * 1024,
                File::create(&dest).map_err(|e| sevenz_rust2::Error::Io(e, "create".into()))?,
            );
            let copied = std::io::copy(data_reader, &mut f)
                .map_err(|e| sevenz_rust2::Error::Io(e, "extract".into()))?;
            bytes_out += copied;
            files_done += 1;
            if files_done.is_multiple_of(128) {
                progress.on_progress(&ProgressEvent {
                    files_done,
                    files_total: None,
                    bytes_done: bytes_out,
                    bytes_total: None,
                    current_entry: raw_name,
                });
            }
            Ok(true)
        })
        .map_err(|e| {
            let msg = e.to_string();
            if msg.contains("cancelled") {
                FastArcError::Cancelled
            } else if msg.contains("unsafe path") {
                FastArcError::PathTraversal(msg)
            } else {
                FastArcError::InvalidArchive(format!("7z extract error: {msg}"))
            }
        })?;

    Ok(OperationStats::finish(
        FormatId::SevenZ,
        files_done,
        bytes_out,
        archive_size,
        started,
    ))
}

/// Read up to `max_bytes` of a single entry from a `.7z` archive.
pub fn read_7z_entry_preview(
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    use std::io::Read;
    let target = entry_path.replace('\\', "/");
    let mut reader = ArchiveReader::open(archive_path, Password::empty())
        .map_err(|e| FastArcError::InvalidArchive(format!("7z open error: {e}")))?;
    let mut found: Option<Vec<u8>> = None;
    reader
        .for_each_entries(|entry, data_reader| {
            let name = entry.name().replace('\\', "/");
            if name == target {
                if entry.is_directory() || max_bytes == 0 {
                    found = Some(Vec::new());
                } else {
                    let mut out = Vec::new();
                    data_reader
                        .take(max_bytes as u64)
                        .read_to_end(&mut out)
                        .map_err(|e| sevenz_rust2::Error::Io(e, "preview".into()))?;
                    found = Some(out);
                }
                return Ok(false);
            }
            Ok(true)
        })
        .map_err(|e| FastArcError::InvalidArchive(format!("7z preview error: {e}")))?;
    found.ok_or_else(|| FastArcError::InvalidArchive(format!("entry not found: '{entry_path}'")))
}

pub fn test_7z(
    archive_path: &Path,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut reader = ArchiveReader::open(archive_path, Password::empty())
        .map_err(|e| FastArcError::InvalidArchive(format!("7z open error: {e}")))?;

    let mut files_done = 0u64;
    let mut bytes_read = 0u64;
    let mut sink = std::io::sink();

    reader
        .for_each_entries(|entry, data_reader| {
            if cancel.is_cancelled() {
                return Err(sevenz_rust2::Error::Other("cancelled".into()));
            }
            if !entry.is_directory() {
                bytes_read += std::io::copy(data_reader, &mut sink)
                    .map_err(|e| sevenz_rust2::Error::Io(e, "test".into()))?;
                files_done += 1;
                if files_done.is_multiple_of(128) {
                    progress.on_progress(&ProgressEvent {
                        files_done,
                        files_total: None,
                        bytes_done: bytes_read,
                        bytes_total: None,
                        current_entry: entry.name().to_owned(),
                    });
                }
            }
            Ok(true)
        })
        .map_err(|e| FastArcError::InvalidArchive(format!("7z test error: {e}")))?;

    Ok(OperationStats::finish(
        FormatId::SevenZ,
        files_done,
        bytes_read,
        archive_size,
        started,
    ))
}
