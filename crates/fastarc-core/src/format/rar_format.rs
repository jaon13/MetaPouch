//! Pure-Rust `.rar` (RAR 1.5–4.x and RAR 5) listing, extraction, testing, and preview
//! via `rar-reader` (read-only; RAR compression is proprietary to RARLAB).

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use rar_reader::{Archive, Checksum, EntryKind, Error as RarError, Limits, Method, Unsupported};

use crate::error::{FastArcError, Result};
use crate::io_util::{build_filter_set, matches_filter, sanitize_archive_path};
use crate::types::{
    CancelToken, CodecId, EntryMeta, ExtractOptions, FormatId, OperationStats, ProgressEvent,
    ProgressSink,
};

const RAR_IO_BUF: usize = 256 * 1024;
const RAR_BUF_WRITE_THRESHOLD: u64 = 64 * 1024;

fn open_rar_buffered(archive_path: &Path) -> Result<Archive<BufReader<File>>> {
    let label = archive_path.display().to_string();
    let first = BufReader::with_capacity(RAR_IO_BUF, File::open(archive_path)?);
    Archive::with_volumes(
        first,
        |index| {
            let Some(p) = rar_reader::volume_path(archive_path, index) else {
                return Ok(None);
            };
            match File::open(&p) {
                Ok(f) => Ok(Some(BufReader::with_capacity(RAR_IO_BUF, f))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        },
        Limits::default(),
    )
    .map_err(|e| map_rar_error(&label, e))
}

fn map_rar_error(archive_label: &str, err: RarError) -> FastArcError {
    match err {
        RarError::Unsupported(Unsupported::EncryptedHeaders | Unsupported::EncryptedData) => {
            FastArcError::UnsupportedCodec(format!(
                "encrypted RAR archives are not yet supported for decryption: {archive_label}"
            ))
        }
        RarError::ChecksumMismatch => FastArcError::ChecksumMismatch {
            entry: archive_label.to_owned(),
            expected: "archive checksum".to_owned(),
            actual: "mismatch".to_owned(),
        },
        other => FastArcError::InvalidArchive(format!("RAR error ({archive_label}): {other}")),
    }
}

fn ensure_dir_local(created: &mut HashSet<PathBuf>, dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() || created.contains(dir) {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    created.insert(dir.to_path_buf());
    Ok(())
}

fn format_checksum(checksum: Option<Checksum>) -> Option<String> {
    match checksum {
        Some(Checksum::Crc32(crc)) => Some(format!("{crc:08x}")),
        Some(Checksum::Blake2sp(hash)) => {
            let mut s = String::with_capacity(16);
            for b in hash.iter().take(8) {
                s.push_str(&format!("{b:02x}"));
            }
            Some(s)
        }
        Some(_) | None => None,
    }
}

fn entry_codec(method: Method) -> CodecId {
    match method {
        Method::Store => CodecId::Store,
        _ => CodecId::Lzma,
    }
}

/// List all entries inside a `.rar` archive (single or multi-volume).
pub fn list_rar(archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let archive = open_rar_buffered(archive_path)?;
    Ok(archive
        .entries()
        .iter()
        .map(|entry| {
            let is_dir = matches!(entry.kind, EntryKind::Directory);
            EntryMeta {
                path: entry.name.replace('\\', "/"),
                is_dir,
                uncompressed_size: entry.size,
                compressed_size: entry.packed_size,
                codec: entry_codec(entry.method),
                modified_unix_secs: None,
                unix_mode: None,
                checksum_hex: format_checksum(entry.checksum),
                encrypted: entry.encrypted,
            }
        })
        .collect())
}

/// Extract entries from a `.rar` archive with Zip Slip sanitization and checksum verification.
pub fn extract_rar(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut archive = open_rar_buffered(archive_path)?;
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let mut created_dirs = HashSet::new();
    ensure_dir_local(&mut created_dirs, out_dir)?;

    let total = archive.entries().len();
    let mut files_done = 0u64;
    let mut bytes_out = 0u64;

    for idx in 0..total {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let (raw_name, kind, entry_size) = {
            let entry = &archive.entries()[idx];
            (
                entry.name.replace('\\', "/"),
                entry.kind.clone(),
                entry.size,
            )
        };
        if !matches_filter(&raw_name, filter_set.as_ref()) {
            continue;
        }
        let rel = sanitize_archive_path(&raw_name)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let dest = out_dir.join(&rel);
        match kind {
            EntryKind::Directory => {
                ensure_dir_local(&mut created_dirs, &dest)?;
            }
            EntryKind::File => {
                if !opts.overwrite && dest.exists() {
                    continue;
                }
                if let Some(parent) = dest.parent() {
                    ensure_dir_local(&mut created_dirs, parent)?;
                }
                let mut out_file = File::create(&dest)?;
                let written = if entry_size >= RAR_BUF_WRITE_THRESHOLD {
                    let mut writer = BufWriter::with_capacity(RAR_IO_BUF, out_file);
                    let n = archive
                        .extract(idx, &mut writer)
                        .map_err(|e| map_rar_error(&raw_name, e))?;
                    writer.flush()?;
                    n
                } else {
                    archive
                        .extract(idx, &mut out_file)
                        .map_err(|e| map_rar_error(&raw_name, e))?
                };
                bytes_out += written;
                files_done += 1;
                if files_done.is_multiple_of(64) || idx + 1 == total {
                    progress.on_progress(&ProgressEvent {
                        files_done,
                        files_total: Some(total as u64),
                        bytes_done: bytes_out,
                        bytes_total: None,
                        current_entry: raw_name,
                    });
                }
            }
            _ => {
                // Skip symlinks, hardlinks, junctions, and copies for cross-platform safety.
            }
        }
    }

    Ok(OperationStats::finish(
        FormatId::Rar,
        files_done,
        bytes_out,
        archive_size,
        started,
    ))
}

/// Verify every file entry's checksum inside a `.rar` archive without writing to disk.
pub fn test_rar(
    archive_path: &Path,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut archive = open_rar_buffered(archive_path)?;

    let total = archive.entries().len();
    let mut files_done = 0u64;
    let mut bytes_read = 0u64;

    for idx in 0..total {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let (raw_name, is_file, size) = {
            let entry = &archive.entries()[idx];
            (
                entry.name.replace('\\', "/"),
                matches!(entry.kind, EntryKind::File),
                entry.size,
            )
        };
        if !is_file {
            continue;
        }
        archive.test(idx).map_err(|e| map_rar_error(&raw_name, e))?;
        bytes_read += size;
        files_done += 1;
        if files_done.is_multiple_of(64) || idx + 1 == total {
            progress.on_progress(&ProgressEvent {
                files_done,
                files_total: Some(total as u64),
                bytes_done: bytes_read,
                bytes_total: None,
                current_entry: raw_name,
            });
        }
    }

    Ok(OperationStats::finish(
        FormatId::Rar,
        files_done,
        bytes_read,
        archive_size,
        started,
    ))
}

/// Read up to `max_bytes` of a single entry from a `.rar` archive while verifying its checksum.
pub fn read_rar_entry_preview(
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let mut archive = open_rar_buffered(archive_path)?;

    let Some(idx) = archive
        .entries()
        .iter()
        .position(|e| e.name.replace('\\', "/") == target)
    else {
        return Err(FastArcError::InvalidArchive(format!(
            "entry not found: '{entry_path}'"
        )));
    };
    if !matches!(archive.entries()[idx].kind, EntryKind::File) || max_bytes == 0 {
        return Ok(Vec::new());
    }

    let mut capture = BoundedCaptureWriter {
        buf: Vec::with_capacity(max_bytes.min(64 * 1024)),
        limit: max_bytes,
    };
    archive
        .extract(idx, &mut capture)
        .map_err(|e| map_rar_error(&target, e))?;
    Ok(capture.buf)
}

struct BoundedCaptureWriter {
    buf: Vec<u8>,
    limit: usize,
}

impl Write for BoundedCaptureWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let remaining = self.limit.saturating_sub(self.buf.len());
        if remaining > 0 {
            let take = data.len().min(remaining);
            self.buf.extend_from_slice(&data[..take]);
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
