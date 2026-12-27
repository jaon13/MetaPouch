//! Single-file compressed streams: `.zst` (standard & seekable), `.gz` (parallel `pigz`),
//! `.bz2`, `.xz`, `.lz4`, `.br`, `.sz`, `.lz`.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::codec;
use crate::codec::seekable_zstd;
use crate::error::{FastArcError, Result};
use crate::types::{
    CancelToken, CompressOptions, EntryMeta, FormatId, OperationStats, ProgressEvent, ProgressSink,
};

const IO_BUF: usize = 512 * 1024;

pub fn compress_single(
    format: FormatId,
    input: &Path,
    output: &Path,
    opts: &CompressOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    if cancel.is_cancelled() {
        return Err(FastArcError::Cancelled);
    }
    let started = Instant::now();
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let reader = BufReader::with_capacity(IO_BUF, File::open(input)?);
    let writer = BufWriter::with_capacity(IO_BUF, File::create(output)?);
    let threads = opts.resolved_threads();
    let total_in = if format == FormatId::SingleSeekableZst
        || (format == FormatId::SingleZst && opts.seekable)
    {
        let (n, _) = seekable_zstd::compress_seekable_stream(
            reader,
            writer,
            opts.level.unwrap_or(3),
            opts.resolved_chunk_size(),
            threads,
        )?;
        n
    } else {
        codec::compress_stream(format.default_codec(), reader, writer, opts.level, threads)?
    };

    let bytes_out = fs::metadata(output)?.len();
    progress.on_progress(&ProgressEvent {
        files_done: 1,
        files_total: Some(1),
        bytes_done: total_in,
        bytes_total: Some(total_in),
        current_entry: input
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    });
    Ok(OperationStats::finish(
        format, 1, total_in, bytes_out, started,
    ))
}

pub fn list_single(format: FormatId, archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let meta = fs::metadata(archive_path)?;
    let out_name = derive_output_name(archive_path);
    Ok(vec![EntryMeta {
        path: out_name,
        is_dir: false,
        uncompressed_size: 0,
        compressed_size: meta.len(),
        codec: format.default_codec(),
        modified_unix_secs: None,
        unix_mode: None,
        checksum_hex: None,
        encrypted: false,
    }])
}

pub fn extract_single(
    format: FormatId,
    archive_path: &Path,
    out_dir: &Path,
    overwrite: bool,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    if cancel.is_cancelled() {
        return Err(FastArcError::Cancelled);
    }
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    fs::create_dir_all(out_dir)?;
    let out_path: PathBuf = out_dir.join(derive_output_name(archive_path));
    if !overwrite && out_path.exists() {
        return Ok(OperationStats::finish(format, 0, 0, archive_size, started));
    }

    let file = BufReader::with_capacity(IO_BUF, File::open(archive_path)?);
    let mut decoder = codec::open_decoder(format.default_codec(), file)?;
    let mut out_file = BufWriter::with_capacity(IO_BUF, File::create(&out_path)?);
    let copied = std::io::copy(&mut decoder, &mut out_file)?;
    out_file.flush()?;
    progress.on_progress(&ProgressEvent {
        files_done: 1,
        files_total: Some(1),
        bytes_done: copied,
        bytes_total: None,
        current_entry: out_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    });
    Ok(OperationStats::finish(
        format,
        1,
        copied,
        archive_size,
        started,
    ))
}

/// Read up to `max_bytes` from a single-stream compressed file.
pub fn read_single_preview(
    format: FormatId,
    archive_path: &Path,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    use std::io::Read;
    let file = BufReader::with_capacity(IO_BUF, File::open(archive_path)?);
    let decoder = codec::open_decoder(format.default_codec(), file)?;
    let mut out = Vec::new();
    decoder.take(max_bytes as u64).read_to_end(&mut out)?;
    Ok(out)
}

pub fn test_single(
    format: FormatId,
    archive_path: &Path,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    if cancel.is_cancelled() {
        return Err(FastArcError::Cancelled);
    }
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let file = BufReader::with_capacity(IO_BUF, File::open(archive_path)?);
    let mut decoder = codec::open_decoder(format.default_codec(), file)?;
    let bytes = std::io::copy(&mut decoder, &mut std::io::sink())?;
    Ok(OperationStats::finish(
        format,
        1,
        bytes,
        archive_size,
        started,
    ))
}

fn derive_output_name(archive_path: &Path) -> String {
    archive_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "output.bin".to_owned())
}
