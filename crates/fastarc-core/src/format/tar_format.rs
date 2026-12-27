//! Single-pass streaming TAR and compound `.tar.{gz,bz2,xz,zst,lz4,br,sz,lz}` archives.
//! Never writes an intermediate `.tar` file to disk.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use tar::{Archive, Builder, Header};

use crate::codec;
use crate::error::{FastArcError, Result};
use crate::io_util::{
    DirCache, build_filter_set, collect_inputs, matches_filter, sanitize_archive_path,
    set_handle_mtime,
};
use crate::types::{
    CancelToken, CompressOptions, EntryMeta, ExtractOptions, FormatId, OperationStats,
    ProgressEvent, ProgressSink,
};

const IO_BUF: usize = 512 * 1024;

/// Compress inputs directly into `.tar` or `.tar.<codec>` in a single streaming pass.
pub fn compress_tar(
    format: FormatId,
    inputs: &[PathBuf],
    output: &Path,
    opts: &CompressOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let items = collect_inputs(inputs)?;
    let codec_id = format.default_codec();
    let threads = opts.resolved_threads();
    let level = opts.level;

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let (tx, rx) = crossbeam_channel::bounded::<Vec<u8>>(16);
    let out_path = output.to_path_buf();
    let writer_handle = std::thread::spawn(move || -> Result<()> {
        let file = BufWriter::with_capacity(IO_BUF, File::create(&out_path)?);
        let reader = ChannelReader {
            rx,
            buf: Vec::new(),
            pos: 0,
            eof: false,
        };
        codec::compress_stream(codec_id, reader, file, level, threads)?;
        Ok(())
    });

    let mut builder = Builder::new(ChannelWriter { tx });
    let mut total_in = 0u64;
    let mut files_done = 0u64;
    let total_files = items.len() as u64;
    let mut write_err: Option<FastArcError> = None;

    for item in &items {
        if cancel.is_cancelled() {
            write_err = Some(FastArcError::Cancelled);
            break;
        }
        let mut header = Header::new_gnu();
        header.set_mtime(item.modified_unix_secs.max(0) as u64);
        if item.is_dir {
            header.set_entry_type(tar::EntryType::Directory);
            header.set_mode(0o755);
            header.set_size(0);
            if let Err(e) = builder.append_data(&mut header, &item.entry_name, std::io::empty()) {
                write_err = Some(e.into());
                break;
            }
        } else {
            let f = match File::open(&item.abs_path) {
                Ok(f) => f,
                Err(e) => {
                    write_err = Some(e.into());
                    break;
                }
            };
            header.set_entry_type(tar::EntryType::Regular);
            header.set_mode(0o644);
            header.set_size(item.size);
            if let Err(e) = builder.append_data(
                &mut header,
                &item.entry_name,
                BufReader::with_capacity(256 * 1024, f),
            ) {
                write_err = Some(e.into());
                break;
            }
            total_in += item.size;
        }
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

    if write_err.is_none()
        && let Err(e) = builder.finish()
    {
        write_err = Some(e.into());
    }
    drop(builder);

    let thread_res = writer_handle
        .join()
        .map_err(|_| FastArcError::CodecError("tar encoder thread panicked".to_owned()))?;
    if let Some(e) = write_err {
        return Err(e);
    }
    thread_res?;

    let bytes_out = fs::metadata(output)?.len();
    Ok(OperationStats::finish(
        format, files_done, total_in, bytes_out, started,
    ))
}

/// List entries inside a `.tar` or `.tar.<codec>` archive.
pub fn list_tar(format: FormatId, archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let file = BufReader::with_capacity(IO_BUF, File::open(archive_path)?);
    let codec_id = format.default_codec();
    let decoder = codec::open_decoder(codec_id, file)?;
    let mut archive = Archive::new(decoder);
    let mut out = Vec::new();
    for entry in archive.entries()? {
        let entry = entry?;
        let header = entry.header();
        let path = entry.path()?.to_string_lossy().replace('\\', "/");
        let is_dir = header.entry_type().is_dir();
        out.push(EntryMeta {
            path,
            is_dir,
            uncompressed_size: header.size()?,
            compressed_size: 0,
            codec: codec_id,
            modified_unix_secs: header.mtime().ok().map(|m| m as i64),
            unix_mode: header.mode().ok(),
            checksum_hex: None,
            encrypted: false,
        });
    }
    Ok(out)
}

/// Extract a `.tar` or `.tar.<codec>` archive with Zip Slip sanitization.
pub fn extract_tar(
    format: FormatId,
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let file = BufReader::with_capacity(IO_BUF, File::open(archive_path)?);
    let codec_id = format.default_codec();
    let decoder = codec::open_decoder(codec_id, file)?;
    let mut archive = Archive::new(decoder);
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let dir_cache = DirCache::new();
    dir_cache.ensure_dir(out_dir)?;

    let mut files_done = 0u64;
    let mut bytes_out = 0u64;

    for entry in archive.entries()? {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let mut entry = entry?;
        let raw_name = entry.path()?.to_string_lossy().replace('\\', "/");
        if !matches_filter(&raw_name, filter_set.as_ref()) {
            continue;
        }
        let rel = sanitize_archive_path(&raw_name)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let dest = out_dir.join(&rel);
        let etype = entry.header().entry_type();
        if etype.is_dir() {
            dir_cache.ensure_dir(&dest)?;
            continue;
        }
        if !etype.is_file() {
            // Skip symlinks/hardlinks/device nodes for cross-platform safety.
            continue;
        }
        if !opts.overwrite && dest.exists() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            dir_cache.ensure_dir(parent)?;
        }
        let mtime = entry.header().mtime().ok().map(|m| m as i64);
        let mut out_file = BufWriter::with_capacity(256 * 1024, File::create(&dest)?);
        let copied = std::io::copy(&mut entry, &mut out_file)?;
        out_file.flush()?;
        if let Some(mt) = mtime
            && let Ok(inner) = out_file.into_inner()
        {
            set_handle_mtime(&inner, mt);
        }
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
    }

    Ok(OperationStats::finish(
        format,
        files_done,
        bytes_out,
        archive_size,
        started,
    ))
}

/// Test a `.tar` or `.tar.<codec>` archive by streaming all bytes through its decoder.
pub fn test_tar(
    format: FormatId,
    archive_path: &Path,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let file = BufReader::with_capacity(IO_BUF, File::open(archive_path)?);
    let codec_id = format.default_codec();
    let decoder = codec::open_decoder(codec_id, file)?;
    let mut archive = Archive::new(decoder);
    let mut files_done = 0u64;
    let mut bytes_read = 0u64;
    let mut sink = std::io::sink();

    for entry in archive.entries()? {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        if entry.header().entry_type().is_file() {
            bytes_read += std::io::copy(&mut entry, &mut sink)?;
            files_done += 1;
            if files_done.is_multiple_of(128) {
                progress.on_progress(&ProgressEvent {
                    files_done,
                    files_total: None,
                    bytes_done: bytes_read,
                    bytes_total: None,
                    current_entry: name,
                });
            }
        }
    }

    Ok(OperationStats::finish(
        format,
        files_done,
        bytes_read,
        archive_size,
        started,
    ))
}

/// Stream a `.tar` or `.tar.<codec>` archive until `entry_path` is found and read up to `max_bytes`.
pub fn read_tar_entry_preview(
    format: FormatId,
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let file = BufReader::with_capacity(IO_BUF, File::open(archive_path)?);
    let decoder = codec::open_decoder(format.default_codec(), file)?;
    let mut archive = Archive::new(decoder);
    for entry in archive.entries()? {
        let entry = entry?;
        let name = entry.path()?.to_string_lossy().replace('\\', "/");
        if name == target {
            if entry.header().entry_type().is_dir() || max_bytes == 0 {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            entry.take(max_bytes as u64).read_to_end(&mut out)?;
            return Ok(out);
        }
    }
    Err(FastArcError::InvalidArchive(format!(
        "entry not found: '{entry_path}'"
    )))
}

/// Helper adapter pushing written chunks over a bounded channel to the encoder thread.
struct ChannelWriter {
    tx: crossbeam_channel::Sender<Vec<u8>>,
}

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.tx.send(buf.to_vec()).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "encoder thread closed")
        })?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Helper adapter reading chunks from a bounded channel inside the encoder thread.
struct ChannelReader {
    rx: crossbeam_channel::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.eof {
            return Ok(0);
        }
        if self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(_) => {
                    self.eof = true;
                    return Ok(0);
                }
            }
        }
        let avail = self.buf.len() - self.pos;
        let to_copy = avail.min(out.len());
        out[..to_copy].copy_from_slice(&self.buf[self.pos..self.pos + to_copy]);
        self.pos += to_copy;
        Ok(to_copy)
    }
}
