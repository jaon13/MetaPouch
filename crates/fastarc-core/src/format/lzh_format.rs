//! Pure-Rust `.lzh` / `.lha` listing, extraction, testing, and preview via `delharc`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use delharc::CompressionMethod;

use crate::error::{FastArcError, Result};
use crate::io_util::{build_filter_set, matches_filter, sanitize_archive_path};
use crate::types::{
    CancelToken, CodecId, EntryMeta, ExtractOptions, FormatId, OperationStats, ProgressEvent,
    ProgressSink,
};

const LZH_IO_BUF: usize = 256 * 1024;

fn open_lzh_buffered(archive_path: &Path) -> Result<delharc::LhaDecodeReader<BufReader<File>>> {
    let reader = BufReader::with_capacity(LZH_IO_BUF, File::open(archive_path)?);
    delharc::LhaDecodeReader::new(reader)
        .map_err(|e| FastArcError::InvalidArchive(format!("LZH open error: {e}")))
}

fn ensure_dir_local(created: &mut HashSet<PathBuf>, dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() || created.contains(dir) {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    created.insert(dir.to_path_buf());
    Ok(())
}

fn lzh_codec(
    method: std::result::Result<CompressionMethod, delharc::header::UnrecognizedCompressionMethod>,
) -> CodecId {
    match method {
        Ok(CompressionMethod::Lh0 | CompressionMethod::Lz4 | CompressionMethod::Pm0) => {
            CodecId::Store
        }
        _ => CodecId::Lzma,
    }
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

/// List all entries inside a `.lzh` or `.lha` archive.
pub fn list_lzh(archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let mut reader = open_lzh_buffered(archive_path)?;
    let mut out = Vec::new();
    loop {
        let header = reader.header();
        let path = header.parse_pathname().to_string_lossy().replace('\\', "/");
        let is_dir = header.is_directory();
        out.push(EntryMeta {
            path,
            is_dir,
            uncompressed_size: header.original_size,
            compressed_size: header.compressed_size,
            codec: lzh_codec(header.compression_method()),
            modified_unix_secs: None,
            unix_mode: None,
            checksum_hex: Some(format!("{:04x}", header.file_crc)),
            encrypted: false,
        });
        if !reader
            .next_file()
            .map_err(|e| FastArcError::InvalidArchive(format!("LZH read error: {e}")))?
        {
            break;
        }
    }
    Ok(out)
}

/// Extract entries from a `.lzh` or `.lha` archive with Zip Slip sanitization and CRC check.
pub fn extract_lzh(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut reader = open_lzh_buffered(archive_path)?;
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let mut created_dirs = HashSet::new();
    ensure_dir_local(&mut created_dirs, out_dir)?;
    let mut copy_buf = vec![0u8; LZH_IO_BUF];

    let mut files_done = 0u64;
    let mut bytes_out = 0u64;

    loop {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let raw_name = reader
            .header()
            .parse_pathname()
            .to_string_lossy()
            .replace('\\', "/");
        let is_dir = reader.header().is_directory();

        if matches_filter(&raw_name, filter_set.as_ref()) {
            let rel = sanitize_archive_path(&raw_name)?;
            if !rel.as_os_str().is_empty() {
                let dest = out_dir.join(&rel);
                if is_dir {
                    ensure_dir_local(&mut created_dirs, &dest)?;
                } else if opts.overwrite || !dest.exists() {
                    if !reader.is_decoder_supported() {
                        return Err(FastArcError::UnsupportedCodec(format!(
                            "unsupported LZH compression method for '{raw_name}'"
                        )));
                    }
                    if let Some(parent) = dest.parent() {
                        ensure_dir_local(&mut created_dirs, parent)?;
                    }
                    let mut out_file = File::create(&dest)?;
                    let copied = copy_with_buf(&mut reader, &mut out_file, &mut copy_buf)?;
                    if opts.verify_checksums {
                        reader
                            .crc_check()
                            .map_err(|e| FastArcError::ChecksumMismatch {
                                entry: raw_name.clone(),
                                expected: "LZH CRC-16".to_owned(),
                                actual: e.to_string(),
                            })?;
                    }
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
            }
        }

        if !reader
            .next_file()
            .map_err(|e| FastArcError::InvalidArchive(format!("LZH read error: {e}")))?
        {
            break;
        }
    }

    Ok(OperationStats::finish(
        FormatId::Lzh,
        files_done,
        bytes_out,
        archive_size,
        started,
    ))
}

/// Verify integrity and CRC-16 checksums of all entries inside a `.lzh` / `.lha` archive.
pub fn test_lzh(
    archive_path: &Path,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let mut reader = open_lzh_buffered(archive_path)?;
    let mut sink = io::sink();
    let mut files_done = 0u64;
    let mut bytes_read = 0u64;

    loop {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let raw_name = reader
            .header()
            .parse_pathname()
            .to_string_lossy()
            .replace('\\', "/");
        if !reader.header().is_directory() {
            if !reader.is_decoder_supported() {
                return Err(FastArcError::UnsupportedCodec(format!(
                    "unsupported LZH compression method for '{raw_name}'"
                )));
            }
            bytes_read += io::copy(&mut reader, &mut sink)?;
            reader
                .crc_check()
                .map_err(|e| FastArcError::ChecksumMismatch {
                    entry: raw_name.clone(),
                    expected: "LZH CRC-16".to_owned(),
                    actual: e.to_string(),
                })?;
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
        if !reader
            .next_file()
            .map_err(|e| FastArcError::InvalidArchive(format!("LZH read error: {e}")))?
        {
            break;
        }
    }

    Ok(OperationStats::finish(
        FormatId::Lzh,
        files_done,
        bytes_read,
        archive_size,
        started,
    ))
}

/// Read up to `max_bytes` of a single entry from a `.lzh` / `.lha` archive.
pub fn read_lzh_entry_preview(
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let mut reader = open_lzh_buffered(archive_path)?;
    loop {
        let name = reader
            .header()
            .parse_pathname()
            .to_string_lossy()
            .replace('\\', "/");
        if name == target {
            if reader.header().is_directory() || max_bytes == 0 {
                return Ok(Vec::new());
            }
            if !reader.is_decoder_supported() {
                return Err(FastArcError::UnsupportedCodec(format!(
                    "unsupported LZH compression method for '{name}'"
                )));
            }
            let mut out = Vec::with_capacity(max_bytes.min(64 * 1024));
            (&mut reader).take(max_bytes as u64).read_to_end(&mut out)?;
            return Ok(out);
        }
        if !reader
            .next_file()
            .map_err(|e| FastArcError::InvalidArchive(format!("LZH read error: {e}")))?
        {
            break;
        }
    }
    Err(FastArcError::InvalidArchive(format!(
        "entry not found: '{entry_path}'"
    )))
}
