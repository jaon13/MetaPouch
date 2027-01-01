//! Pure-Rust Microsoft Cabinet (`.cab`) compression, listing, extraction, testing, and preview
//! via `cab` (MSZIP compression on write; Store/MSZIP/LZX on read).

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use cab::{Cabinet, CabinetBuilder, CompressionType};

use crate::error::{FastArcError, Result};
use crate::io_util::{
    SourceItem, build_filter_set, collect_inputs_with_rules, is_likely_incompressible,
    matches_filter, sanitize_archive_path,
};
use crate::types::{
    CancelToken, CodecId, CompressOptions, EntryMeta, ExtractOptions, FormatId, OperationStats,
    ProgressEvent, ProgressSink,
};

const CAB_IO_BUF: usize = 256 * 1024;
const CAB_LARGE_FILE_BYTES: u64 = 2 * 1024 * 1024;
const CAB_FOLDER_MAX_BYTES: u64 = 16 * 1024 * 1024;
const CAB_MAX_FOLDERS: usize = u16::MAX as usize;
const CAB_PROBE_BYTES: usize = 4 * 1024;

fn classify_cab_compression(item: &SourceItem, opts: &CompressOptions) -> CompressionType {
    if matches!(opts.codec, Some(CodecId::Store)) {
        return CompressionType::None;
    }
    if !opts.skip_incompressible {
        return CompressionType::MsZip;
    }
    if is_likely_incompressible(&item.abs_path, &[]) {
        return CompressionType::None;
    }
    if item.size >= CAB_PROBE_BYTES as u64 {
        let mut probe = [0u8; CAB_PROBE_BYTES];
        if let Ok(mut f) = File::open(&item.abs_path)
            && f.read_exact(&mut probe).is_ok()
            && is_likely_incompressible(&item.abs_path, &probe)
        {
            return CompressionType::None;
        }
    }
    CompressionType::MsZip
}

fn partition_cab_folders<'a>(
    files: &'a [SourceItem],
    opts: &CompressOptions,
) -> Vec<(CompressionType, Vec<&'a SourceItem>)> {
    let mut folders: Vec<(CompressionType, Vec<&'a SourceItem>)> = Vec::new();
    let mut open_store: Option<(usize, u64)> = None;
    let mut open_mszip: Option<(usize, u64)> = None;

    for item in files {
        let ctype = classify_cab_compression(item, opts);
        if item.size >= CAB_LARGE_FILE_BYTES {
            folders.push((ctype, vec![item]));
            continue;
        }
        let slot = match ctype {
            CompressionType::None => &mut open_store,
            _ => &mut open_mszip,
        };
        if let Some((idx, used)) = *slot
            && used.saturating_add(item.size) <= CAB_FOLDER_MAX_BYTES
        {
            folders[idx].1.push(item);
            *slot = Some((idx, used.saturating_add(item.size)));
        } else {
            let idx = folders.len();
            folders.push((ctype, vec![item]));
            *slot = Some((idx, item.size));
        }
    }

    if folders.len() <= CAB_MAX_FOLDERS {
        return folders;
    }

    // Coalesce by compression type so we never exceed CAB's 65,535-folder limit.
    let mut merged: Vec<(CompressionType, Vec<&'a SourceItem>)> = Vec::new();
    let mut store_idx: Option<usize> = None;
    let mut mszip_idx: Option<usize> = None;
    for (ctype, items) in folders {
        let slot = match ctype {
            CompressionType::None => &mut store_idx,
            _ => &mut mszip_idx,
        };
        if let Some(idx) = *slot {
            merged[idx].1.extend(items);
        } else {
            *slot = Some(merged.len());
            merged.push((ctype, items));
        }
    }
    merged
}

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

/// Compress inputs into a Windows `.cab` archive using MSZIP compression.
pub fn compress_cab(
    inputs: &[PathBuf],
    output: &Path,
    opts: &CompressOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let items = collect_inputs_with_rules(
        inputs,
        opts.clean_preset,
        opts.respect_gitignore,
        &opts.custom_excludes,
    )?;
    let files: Vec<_> = items.into_iter().filter(|it| !it.is_dir).collect();

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let folders = partition_cab_folders(&files, opts);
    let mut builder = CabinetBuilder::new();
    for (ctype, folder_items) in &folders {
        let folder = builder.add_folder(*ctype);
        for item in folder_items {
            // CAB convention stores relative paths with backslashes (sanitized on extract).
            let _fb = folder.add_file(item.entry_name.replace('/', "\\"));
        }
    }

    let out_file = BufWriter::with_capacity(CAB_IO_BUF, File::create(output)?);
    let mut cab_writer = builder.build(out_file)?;
    let mut copy_buf = vec![0u8; CAB_IO_BUF];
    let mut total_in = 0u64;
    let mut files_done = 0u64;
    let total_files = files.len() as u64;

    for (_ctype, folder_items) in &folders {
        for item in folder_items {
            if cancel.is_cancelled() {
                return Err(FastArcError::Cancelled);
            }
            let Some(mut fw) = cab_writer.next_file()? else {
                return Err(FastArcError::InvalidArchive(
                    "CAB writer ran out of file slots".to_owned(),
                ));
            };
            let mut src = File::open(&item.abs_path)?;
            let copied = copy_with_buf(&mut src, &mut fw, &mut copy_buf)?;
            fw.flush()?;
            total_in += copied;
            files_done += 1;
            if files_done.is_multiple_of(64) || files_done == total_files {
                progress.on_progress(&ProgressEvent {
                    files_done,
                    files_total: Some(total_files),
                    bytes_done: total_in,
                    bytes_total: None,
                    current_entry: item.entry_name.clone(),
                });
            }
        }
    }

    let mut inner = cab_writer.finish()?;
    inner.flush()?;
    drop(inner);

    let bytes_out = fs::metadata(output)?.len();
    Ok(OperationStats::finish(
        FormatId::Cab,
        files_done,
        total_in,
        bytes_out,
        started,
    ))
}

/// List all files inside a `.cab` archive.
pub fn list_cab(archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let cabinet = Cabinet::new(BufReader::with_capacity(
        256 * 1024,
        File::open(archive_path)?,
    ))?;
    let mut out = Vec::new();
    for folder in cabinet.folder_entries() {
        let codec = match folder.compression_type() {
            CompressionType::None => CodecId::Store,
            CompressionType::MsZip => CodecId::Deflate,
            _ => CodecId::Lzma,
        };
        for file in folder.file_entries() {
            out.push(EntryMeta {
                path: file.name().replace('\\', "/"),
                is_dir: false,
                uncompressed_size: file.uncompressed_size() as u64,
                compressed_size: 0,
                codec,
                modified_unix_secs: None,
                unix_mode: None,
                checksum_hex: None,
                encrypted: false,
            });
        }
    }
    Ok(out)
}

/// Extract entries from a `.cab` archive with Zip Slip sanitization.
pub fn extract_cab(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut cabinet = Cabinet::new(BufReader::with_capacity(
        256 * 1024,
        File::open(archive_path)?,
    ))?;
    let names: Vec<String> = cabinet
        .folder_entries()
        .flat_map(|folder| folder.file_entries().map(|f| f.name().to_owned()))
        .collect();
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let mut created_dirs = HashSet::new();
    ensure_dir_local(&mut created_dirs, out_dir)?;
    let mut copy_buf = vec![0u8; CAB_IO_BUF];

    let total = names.len() as u64;
    let mut files_done = 0u64;
    let mut bytes_out = 0u64;

    for raw_name in names {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let norm = raw_name.replace('\\', "/");
        if !matches_filter(&norm, filter_set.as_ref()) {
            continue;
        }
        let rel = sanitize_archive_path(&norm)?;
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
        let mut reader = cabinet.read_file(&raw_name)?;
        let mut out_file = File::create(&dest)?;
        let copied = copy_with_buf(&mut reader, &mut out_file, &mut copy_buf)?;
        bytes_out += copied;
        files_done += 1;
        if files_done.is_multiple_of(64) || files_done == total {
            progress.on_progress(&ProgressEvent {
                files_done,
                files_total: Some(total),
                bytes_done: bytes_out,
                bytes_total: None,
                current_entry: norm,
            });
        }
    }

    Ok(OperationStats::finish(
        FormatId::Cab,
        files_done,
        bytes_out,
        archive_size,
        started,
    ))
}

/// Test integrity of all files in a `.cab` archive by decompressing into a sink.
pub fn test_cab(
    archive_path: &Path,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut cabinet = Cabinet::new(BufReader::with_capacity(
        256 * 1024,
        File::open(archive_path)?,
    ))?;
    let names: Vec<String> = cabinet
        .folder_entries()
        .flat_map(|folder| folder.file_entries().map(|f| f.name().to_owned()))
        .collect();
    let mut sink = io::sink();
    let total = names.len() as u64;
    let mut files_done = 0u64;
    let mut bytes_read = 0u64;

    for raw_name in names {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let mut reader = cabinet.read_file(&raw_name)?;
        bytes_read += io::copy(&mut reader, &mut sink)?;
        files_done += 1;
        if files_done.is_multiple_of(64) || files_done == total {
            progress.on_progress(&ProgressEvent {
                files_done,
                files_total: Some(total),
                bytes_done: bytes_read,
                bytes_total: None,
                current_entry: raw_name.replace('\\', "/"),
            });
        }
    }

    Ok(OperationStats::finish(
        FormatId::Cab,
        files_done,
        bytes_read,
        archive_size,
        started,
    ))
}

/// Read up to `max_bytes` of a single entry from a `.cab` archive.
pub fn read_cab_entry_preview(
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let mut cabinet = Cabinet::new(BufReader::with_capacity(
        256 * 1024,
        File::open(archive_path)?,
    ))?;
    let found_name = cabinet
        .folder_entries()
        .flat_map(|folder| folder.file_entries().map(|f| f.name().to_owned()))
        .find(|n| n.replace('\\', "/") == target);
    let Some(raw_name) = found_name else {
        return Err(FastArcError::InvalidArchive(format!(
            "entry not found: '{entry_path}'"
        )));
    };
    if max_bytes == 0 {
        return Ok(Vec::new());
    }
    let reader = cabinet.read_file(&raw_name)?;
    let mut out = Vec::with_capacity(max_bytes.min(64 * 1024));
    reader.take(max_bytes as u64).read_to_end(&mut out)?;
    Ok(out)
}
