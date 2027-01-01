//! Single-pass streaming TAR and compound `.tar.{gz,bz2,xz,zst,lz4,br,sz,lz}` archives.
//! Never writes an intermediate `.tar` file to disk.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use tar::{Archive, Builder, Header};

use crate::codec;
use crate::error::{FastArcError, Result};
use crate::io_util::{
    build_filter_set, collect_inputs_with_rules, matches_filter, sanitize_archive_path,
    set_handle_mtime,
};
use crate::types::{
    CancelToken, CodecId, CompressOptions, EntryMeta, ExtractOptions, FormatId, OperationStats,
    ProgressEvent, ProgressSink,
};

const IO_BUF: usize = 512 * 1024;
const SLAB_SIZE: usize = 256 * 1024;
const SMALL_FILE_THRESHOLD: u64 = 64 * 1024;
const EXTRACT_COPY_BUF_SIZE: usize = 64 * 1024;
const DECODE_QUEUE_DEPTH: usize = 16;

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
    let items = collect_inputs_with_rules(
        inputs,
        opts.clean_preset,
        opts.respect_gitignore,
        &opts.custom_excludes,
    )?;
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

    let mut builder = Builder::new(ChannelWriter {
        tx,
        slab: Vec::with_capacity(SLAB_SIZE),
    });
    let mut small_buf: Vec<u8> = Vec::with_capacity(SMALL_FILE_THRESHOLD as usize);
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
            let mut f = match File::open(&item.abs_path) {
                Ok(f) => f,
                Err(e) => {
                    write_err = Some(e.into());
                    break;
                }
            };
            header.set_entry_type(tar::EntryType::Regular);
            header.set_mode(0o644);
            header.set_size(item.size);
            let append_res = if item.size <= SMALL_FILE_THRESHOLD {
                small_buf.clear();
                match f.read_to_end(&mut small_buf) {
                    Ok(_) => {
                        let actual_len = small_buf.len() as u64;
                        if actual_len != item.size {
                            header.set_size(actual_len);
                        }
                        builder.append_data(&mut header, &item.entry_name, small_buf.as_slice())
                    }
                    Err(e) => Err(e),
                }
            } else {
                builder.append_data(
                    &mut header,
                    &item.entry_name,
                    BufReader::with_capacity(256 * 1024, f),
                )
            };
            if let Err(e) = append_res {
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
    if write_err.is_none() {
        if let Err(e) = builder.get_mut().flush() {
            write_err = Some(e.into());
        }
    } else {
        builder.get_mut().slab.clear();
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
    let codec_id = format.default_codec();

    let (extract_res, decoder_handle) = if codec_id == CodecId::Store {
        let file = BufReader::with_capacity(IO_BUF, File::open(archive_path)?);
        let res = extract_tar_entries(file, out_dir, opts, progress, cancel);
        (res, None)
    } else {
        let (data_tx, data_rx) = crossbeam_channel::bounded::<Vec<u8>>(DECODE_QUEUE_DEPTH);
        let (free_tx, free_rx) = crossbeam_channel::bounded::<Vec<u8>>(DECODE_QUEUE_DEPTH);
        for _ in 0..DECODE_QUEUE_DEPTH {
            if free_tx.send(vec![0u8; SLAB_SIZE]).is_err() {
                break;
            }
        }
        let path = archive_path.to_path_buf();
        let handle = std::thread::spawn(move || -> Result<()> {
            let file = BufReader::with_capacity(IO_BUF, File::open(&path)?);
            let mut decoder = codec::open_decoder(codec_id, file)?;
            loop {
                let Ok(mut buf) = free_rx.recv() else {
                    return Ok(());
                };
                buf.resize(SLAB_SIZE, 0);
                let mut filled = 0usize;
                let mut hit_eof = false;
                while filled < SLAB_SIZE {
                    let n = decoder.read(&mut buf[filled..])?;
                    if n == 0 {
                        hit_eof = true;
                        break;
                    }
                    filled += n;
                }
                if filled > 0 {
                    buf.truncate(filled);
                    if data_tx.send(buf).is_err() {
                        return Ok(());
                    }
                }
                if hit_eof {
                    break;
                }
            }
            Ok(())
        });

        let reader = RecyclingChannelReader {
            data_rx,
            free_tx,
            buf: Vec::new(),
            pos: 0,
            eof: false,
        };
        let res = extract_tar_entries(reader, out_dir, opts, progress, cancel);
        (res, Some(handle))
    };

    let decoder_res = match decoder_handle {
        Some(handle) => handle
            .join()
            .map_err(|_| FastArcError::CodecError("tar decoder thread panicked".to_owned()))?,
        None => Ok(()),
    };
    let (files_done, bytes_out) = extract_res?;
    decoder_res?;

    Ok(OperationStats::finish(
        format,
        files_done,
        bytes_out,
        archive_size,
        started,
    ))
}

fn ensure_dir_local(created: &mut HashSet<PathBuf>, dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() || created.contains(dir) {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    created.insert(dir.to_path_buf());
    Ok(())
}

fn extract_tar_entries<R: Read>(
    reader: R,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<(u64, u64)> {
    let mut archive = Archive::new(reader);
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let mut created_dirs: HashSet<PathBuf> = HashSet::new();
    ensure_dir_local(&mut created_dirs, out_dir)?;
    let mut copy_buf = vec![0u8; EXTRACT_COPY_BUF_SIZE];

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
            ensure_dir_local(&mut created_dirs, &dest)?;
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
            ensure_dir_local(&mut created_dirs, parent)?;
        }
        let mtime = entry.header().mtime().ok().map(|m| m as i64);
        let mut out_file = File::create(&dest)?;
        let mut copied = 0u64;
        loop {
            let n = entry.read(&mut copy_buf)?;
            if n == 0 {
                break;
            }
            out_file.write_all(&copy_buf[..n])?;
            copied += n as u64;
        }
        if let Some(mt) = mtime {
            set_handle_mtime(&out_file, mt);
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

    Ok((files_done, bytes_out))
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

/// Helper adapter coalescing writes into 256 KiB slabs over a bounded channel.
struct ChannelWriter {
    tx: crossbeam_channel::Sender<Vec<u8>>,
    slab: Vec<u8>,
}

impl ChannelWriter {
    fn flush_slab(&mut self) -> std::io::Result<()> {
        if self.slab.is_empty() {
            return Ok(());
        }
        let chunk = std::mem::replace(&mut self.slab, Vec::with_capacity(SLAB_SIZE));
        self.tx.send(chunk).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "encoder thread closed")
        })
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut remaining = buf;
        while !remaining.is_empty() {
            if self.slab.is_empty() && remaining.len() >= SLAB_SIZE {
                self.tx.send(remaining.to_vec()).map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::BrokenPipe, "encoder thread closed")
                })?;
                break;
            }
            let space = SLAB_SIZE.saturating_sub(self.slab.len());
            let take = remaining.len().min(space);
            self.slab.extend_from_slice(&remaining[..take]);
            remaining = &remaining[take..];
            if self.slab.len() >= SLAB_SIZE {
                self.flush_slab()?;
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flush_slab()
    }
}

impl Drop for ChannelWriter {
    fn drop(&mut self) {
        if !self.slab.is_empty() {
            let chunk = std::mem::take(&mut self.slab);
            #[expect(
                clippy::let_underscore_must_use,
                reason = "encoder thread may already be closed on error or cancellation"
            )]
            let _ = self.tx.send(chunk);
        }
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

/// Helper adapter consuming decoded slabs and recycling them back to the decoder thread.
struct RecyclingChannelReader {
    data_rx: crossbeam_channel::Receiver<Vec<u8>>,
    free_tx: crossbeam_channel::Sender<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl Read for RecyclingChannelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.eof {
            return Ok(0);
        }
        while self.pos >= self.buf.len() {
            if !self.buf.is_empty() {
                let old = std::mem::take(&mut self.buf);
                #[expect(
                    clippy::let_underscore_must_use,
                    reason = "decoder thread may have already exited at EOF or error"
                )]
                let _ = self.free_tx.try_send(old);
            }
            match self.data_rx.recv() {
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
