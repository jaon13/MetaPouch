//! Pure-Rust Unix `.ar` and Debian `.deb` compression (GNU variant), listing, extraction,
//! testing, and preview via `ar`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use ar::{Archive, GnuBuilder, Header};

use crate::error::{FastArcError, Result};
use crate::io_util::{build_filter_set, collect_inputs, matches_filter, sanitize_archive_path};
use crate::types::{
    CancelToken, CodecId, EntryMeta, ExtractOptions, FormatId, OperationStats, ProgressEvent,
    ProgressSink,
};

fn ensure_dir_local(created: &mut HashSet<PathBuf>, dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() || created.contains(dir) {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    created.insert(dir.to_path_buf());
    Ok(())
}

fn copy_with_buf<R: Read, W: Write>(reader: &mut R, writer: &mut W, buf: &mut [u8]) -> Result<u64> {
    let mut total = 0u64;
    loop {
        let n = reader.read(buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        total += n as u64;
    }
    Ok(total)
}

/// Compress inputs into a GNU-variant Unix `.ar` archive.
pub fn compress_ar(
    inputs: &[PathBuf],
    output: &Path,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let items = collect_inputs(inputs)?;
    let files: Vec<_> = items.into_iter().filter(|it| !it.is_dir).collect();

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut seen_names: HashSet<String> = HashSet::with_capacity(files.len());
    let mut flat_names: Vec<String> = Vec::with_capacity(files.len());
    for item in &files {
        let base = Path::new(&item.entry_name)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && !n.contains('/') && !n.contains('\0'))
            .ok_or_else(|| {
                FastArcError::InvalidArchive(format!(
                    "ar format requires valid flat filenames: '{}'",
                    item.entry_name
                ))
            })?;
        if !seen_names.insert(base.to_owned()) {
            return Err(FastArcError::InvalidArchive(format!(
                "ar format stores flat filenames only; duplicate filename '{base}'"
            )));
        }
        flat_names.push(base.to_owned());
    }

    let names: Vec<Vec<u8>> = flat_names.iter().map(|n| n.as_bytes().to_vec()).collect();
    let out_file = BufWriter::with_capacity(256 * 1024, File::create(output)?);
    let mut builder = GnuBuilder::new(out_file, names);

    let mut total_in = 0u64;
    let mut files_done = 0u64;
    let total_files = files.len() as u64;

    for (item, flat_name) in files.iter().zip(flat_names.iter()) {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let mut src = File::open(&item.abs_path)?;
        let mut header = Header::new(flat_name.as_bytes().to_vec(), item.size);
        header.set_mtime(item.modified_unix_secs.max(0) as u64);
        header.set_mode(0o100_644);
        builder.append(&header, &mut src)?;
        total_in += item.size;
        files_done += 1;
        if files_done.is_multiple_of(64) || files_done == total_files {
            progress.on_progress(&ProgressEvent {
                files_done,
                files_total: Some(total_files),
                bytes_done: total_in,
                bytes_total: None,
                current_entry: flat_name.clone(),
            });
        }
    }

    let mut inner = builder.into_inner()?;
    inner.flush()?;
    drop(inner);

    let bytes_out = fs::metadata(output)?.len();
    Ok(OperationStats::finish(
        FormatId::Ar,
        files_done,
        total_in,
        bytes_out,
        started,
    ))
}

/// List all entries inside a `.ar` or `.deb` archive.
pub fn list_ar(archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let mut archive = Archive::new(BufReader::with_capacity(
        256 * 1024,
        File::open(archive_path)?,
    ));
    let mut out = Vec::new();
    while let Some(entry_res) = archive.next_entry() {
        let entry = entry_res?;
        let header = entry.header();
        let path = String::from_utf8_lossy(header.identifier()).replace('\\', "/");
        out.push(EntryMeta {
            path,
            is_dir: false,
            uncompressed_size: header.size(),
            compressed_size: header.size(),
            codec: CodecId::Store,
            modified_unix_secs: Some(header.mtime() as i64),
            unix_mode: Some(header.mode()),
            checksum_hex: None,
            encrypted: false,
        });
    }
    Ok(out)
}

/// Extract entries from a `.ar` or `.deb` archive with Zip Slip sanitization.
pub fn extract_ar(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut archive = Archive::new(BufReader::with_capacity(
        256 * 1024,
        File::open(archive_path)?,
    ));
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let mut created_dirs = HashSet::new();
    ensure_dir_local(&mut created_dirs, out_dir)?;
    let mut copy_buf = vec![0u8; 64 * 1024];

    let mut files_done = 0u64;
    let mut bytes_out = 0u64;

    while let Some(entry_res) = archive.next_entry() {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let mut entry = entry_res?;
        let raw_name = String::from_utf8_lossy(entry.header().identifier()).replace('\\', "/");
        if !matches_filter(&raw_name, filter_set.as_ref()) {
            continue;
        }
        let rel = sanitize_archive_path(&raw_name)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let dest = out_dir.join(&rel);
        if !opts.overwrite && dest.exists() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            ensure_dir_local(&mut created_dirs, parent)?;
        }
        let mut out_file = File::create(&dest)?;
        let copied = copy_with_buf(&mut entry, &mut out_file, &mut copy_buf)?;
        bytes_out += copied;
        files_done += 1;
        if files_done.is_multiple_of(64) {
            progress.on_progress(&ProgressEvent {
                files_done,
                files_total: None,
                bytes_done: bytes_out,
                bytes_total: None,
                current_entry: raw_name,
            });
        }
    }

    Ok(OperationStats::finish(
        FormatId::Ar,
        files_done,
        bytes_out,
        archive_size,
        started,
    ))
}

/// Test readability of all entries in a `.ar` or `.deb` archive.
pub fn test_ar(
    archive_path: &Path,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut archive = Archive::new(BufReader::with_capacity(
        256 * 1024,
        File::open(archive_path)?,
    ));
    let mut sink = io::sink();
    let mut files_done = 0u64;
    let mut bytes_read = 0u64;

    while let Some(entry_res) = archive.next_entry() {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let mut entry = entry_res?;
        let raw_name = String::from_utf8_lossy(entry.header().identifier()).into_owned();
        bytes_read += io::copy(&mut entry, &mut sink)?;
        files_done += 1;
        if files_done.is_multiple_of(64) {
            progress.on_progress(&ProgressEvent {
                files_done,
                files_total: None,
                bytes_done: bytes_read,
                bytes_total: None,
                current_entry: raw_name,
            });
        }
    }

    Ok(OperationStats::finish(
        FormatId::Ar,
        files_done,
        bytes_read,
        archive_size,
        started,
    ))
}

/// Read up to `max_bytes` of a single entry from a `.ar` or `.deb` archive.
pub fn read_ar_entry_preview(
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let mut archive = Archive::new(BufReader::with_capacity(
        256 * 1024,
        File::open(archive_path)?,
    ));
    while let Some(entry_res) = archive.next_entry() {
        let entry = entry_res?;
        let name = String::from_utf8_lossy(entry.header().identifier()).replace('\\', "/");
        if name == target {
            if max_bytes == 0 {
                return Ok(Vec::new());
            }
            let mut out = Vec::with_capacity(max_bytes.min(64 * 1024));
            entry.take(max_bytes as u64).read_to_end(&mut out)?;
            return Ok(out);
        }
    }
    Err(FastArcError::InvalidArchive(format!(
        "entry not found: '{entry_path}'"
    )))
}
