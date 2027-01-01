//! Pure-Rust `.7z` compression (LZMA2 + optional AES-256), listing, extraction,
//! integrity testing, metadata inspection, and preview via `sevenz-rust2`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use sevenz_rust2::encoder_options::{AesEncoderOptions, EncoderOptions, Lzma2Options};
use sevenz_rust2::{
    ArchiveEntry, ArchiveReader, ArchiveWriter, EncoderConfiguration, EncoderMethod,
    Error as SzError, Password, SourceReader,
};

use crate::error::{FastArcError, Result};
use crate::io_util::{
    SourceItem, build_filter_set, collect_inputs_with_rules, is_likely_incompressible,
    matches_filter, sanitize_archive_path,
};
use crate::types::{
    ArchiveInfo, CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EntryMeta,
    ExtractOptions, FormatId, OperationStats, ProgressEvent, ProgressSink,
};

const SEVENZ_AES256_METHOD_ID: &[u8] = &[0x06, 0xF1, 0x07, 0x01];
const SOLID_BLOCK_MAX_BYTES: u64 = 128 * 1024 * 1024;
const MT_MIN_BLOCK_BYTES: u64 = 8 * 1024 * 1024;
const WRITE_BUF_SIZE: usize = 512 * 1024;
const READ_BUF_SIZE: usize = 256 * 1024;
const COPY_BUF_SIZE: usize = 256 * 1024;
const INCOMPRESSIBLE_PROBE_BYTES: usize = 4096;

/// Opens a file on the first non-empty read and closes it immediately on EOF so
/// solid blocks with thousands of entries never exhaust OS file descriptors.
struct LazyFileReader {
    path: PathBuf,
    file: Option<File>,
    done: bool,
}

impl LazyFileReader {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            done: false,
        }
    }
}

impl Read for LazyFileReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        let file = match &mut self.file {
            Some(f) => f,
            None => self.file.insert(File::open(&self.path)?),
        };
        let n = file.read(buf)?;
        if n == 0 {
            self.file = None;
            self.done = true;
        }
        Ok(n)
    }
}

fn open_sz_reader(
    archive_path: &Path,
    password: Password,
) -> std::result::Result<ArchiveReader<BufReader<File>>, SzError> {
    let file = File::open(archive_path).map_err(|e| SzError::Io(e, "open".into()))?;
    let buf = BufReader::with_capacity(READ_BUF_SIZE, file);
    ArchiveReader::new(buf, password)
}

fn build_content_methods(
    pw: Option<&str>,
    content_cfg: EncoderConfiguration,
) -> Vec<EncoderConfiguration> {
    match pw {
        Some(secret) => vec![
            EncoderConfiguration::from(AesEncoderOptions::new(Password::from(secret))),
            content_cfg,
        ],
        None => vec![content_cfg],
    }
}

fn is_file_incompressible(item: &SourceItem) -> bool {
    if is_likely_incompressible(&item.abs_path, &[]) {
        return true;
    }
    if item.size < INCOMPRESSIBLE_PROBE_BYTES as u64 {
        return false;
    }
    let Ok(mut f) = File::open(&item.abs_path) else {
        return false;
    };
    let mut probe = [0u8; INCOMPRESSIBLE_PROBE_BYTES];
    let mut read = 0usize;
    while read < probe.len() {
        match f.read(&mut probe[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(_) => return false,
        }
    }
    is_likely_incompressible(&item.abs_path, &probe[..read])
}

fn partition_solid_blocks<'a>(items: &[&'a SourceItem]) -> Vec<(Vec<&'a SourceItem>, u64)> {
    let mut blocks = Vec::new();
    let mut current: Vec<&'a SourceItem> = Vec::new();
    let mut current_bytes = 0u64;

    for &item in items {
        if !current.is_empty() && current_bytes.saturating_add(item.size) > SOLID_BLOCK_MAX_BYTES {
            blocks.push((std::mem::take(&mut current), current_bytes));
            current_bytes = 0;
        }
        current.push(item);
        current_bytes = current_bytes.saturating_add(item.size);
    }
    if !current.is_empty() {
        blocks.push((current, current_bytes));
    }
    blocks
}

struct SolidPackCtx<'a> {
    encrypt_pw: Option<&'a str>,
    total_files: u64,
    files_done: u64,
    total_in: u64,
    progress: &'a dyn ProgressSink,
    cancel: &'a CancelToken,
}

fn flush_solid_block<W: Write + Seek>(
    writer: &mut ArchiveWriter<W>,
    block: &[&SourceItem],
    block_bytes: u64,
    content_cfg: EncoderConfiguration,
    ctx: &mut SolidPackCtx<'_>,
) -> Result<()> {
    if block.is_empty() {
        return Ok(());
    }
    if ctx.cancel.is_cancelled() {
        return Err(FastArcError::Cancelled);
    }

    writer.set_content_methods(build_content_methods(ctx.encrypt_pw, content_cfg));
    if ctx.encrypt_pw.is_some() {
        writer.set_encrypt_header(true);
    }

    let mut entries = Vec::with_capacity(block.len());
    let mut readers = Vec::with_capacity(block.len());
    for item in block {
        entries.push(ArchiveEntry::from_path(
            &item.abs_path,
            item.entry_name.clone(),
        ));
        readers.push(SourceReader::new(LazyFileReader::new(
            item.abs_path.clone(),
        )));
    }

    writer
        .push_archive_entries(entries, readers)
        .map_err(|e| FastArcError::InvalidArchive(format!("7z add solid block error: {e}")))?;

    ctx.files_done += block.len() as u64;
    ctx.total_in += block_bytes;
    let last_name = block
        .last()
        .map(|item| item.entry_name.clone())
        .unwrap_or_default();
    ctx.progress.on_progress(&ProgressEvent {
        files_done: ctx.files_done,
        files_total: Some(ctx.total_files),
        bytes_done: ctx.total_in,
        bytes_total: None,
        current_entry: last_name,
    });
    Ok(())
}

fn to_sz_password(creds: Option<&DecryptCredentials>) -> (Password, bool) {
    match creds
        .and_then(|c| c.password.as_deref())
        .filter(|s| !s.is_empty())
    {
        Some(pw) => (Password::from(pw), true),
        None => (Password::empty(), false),
    }
}

fn map_sz_error(archive_label: &str, err: SzError, has_password: bool) -> FastArcError {
    match err {
        SzError::PasswordRequired => FastArcError::PasswordRequired(archive_label.to_owned()),
        SzError::MaybeBadPassword(_) => {
            if has_password {
                FastArcError::InvalidPassword(archive_label.to_owned())
            } else {
                FastArcError::PasswordRequired(archive_label.to_owned())
            }
        }
        SzError::ChecksumVerificationFailed if has_password => {
            FastArcError::InvalidPassword(archive_label.to_owned())
        }
        other => {
            let msg = other.to_string();
            if msg.contains("cancelled") {
                FastArcError::Cancelled
            } else if msg.contains("unsafe path") {
                FastArcError::PathTraversal(msg)
            } else if msg.to_ascii_lowercase().contains("password") {
                if has_password {
                    FastArcError::InvalidPassword(archive_label.to_owned())
                } else {
                    FastArcError::PasswordRequired(archive_label.to_owned())
                }
            } else {
                FastArcError::InvalidArchive(format!("7z error ({archive_label}): {msg}"))
            }
        }
    }
}

fn has_aes_coder<R: Read + Seek>(reader: &ArchiveReader<R>) -> bool {
    reader.archive().blocks.iter().any(|block| {
        block
            .coders
            .iter()
            .any(|coder| coder.encoder_method_id() == SEVENZ_AES256_METHOD_ID)
    })
}

fn ensure_dir_local(created: &mut HashSet<PathBuf>, dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() || created.contains(dir) {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    created.insert(dir.to_path_buf());
    Ok(())
}

fn drain_sz_entry(data_reader: &mut dyn Read, buf: &mut [u8]) -> std::result::Result<(), SzError> {
    loop {
        let n = data_reader
            .read(buf)
            .map_err(|e| SzError::Io(e, "skip".into()))?;
        if n == 0 {
            return Ok(());
        }
    }
}

fn copy_with_buf<R: Read + ?Sized, W: Write>(
    reader: &mut R,
    writer: &mut W,
    buf: &mut [u8],
) -> Result<u64> {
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

/// Compress inputs into a `.7z` archive using LZMA2 and optional AES-256 header+content encryption.
pub fn compress_7z(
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
    let level = opts.level.unwrap_or(5).clamp(0, 9) as u32;
    let threads = opts.resolved_threads().min(16) as u32;

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let chunk_size = opts.resolved_chunk_size() as u64;

    let encrypt_pw: Option<&str> = if let Some(enc) = opts.encryption.as_ref()
        && enc.cipher != CipherId::None
    {
        if enc.keyfile.is_some() {
            return Err(FastArcError::UnsupportedCodec(
                "keyfile is not supported for .7z; use .mpch".to_owned(),
            ));
        }
        match enc.cipher {
            CipherId::SevenZAes256 | CipherId::Aes256Gcm => {}
            other => {
                return Err(FastArcError::UnsupportedCodec(format!(
                    "cipher '{other:?}' is not supported for .7z; use SevenZAes256 or .mpch"
                )));
            }
        }
        Some(
            enc.password
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| FastArcError::PasswordRequired(output.display().to_string()))?,
        )
    } else {
        None
    };

    let out_file = File::create(output)?;
    let buf_writer = BufWriter::with_capacity(WRITE_BUF_SIZE, out_file);
    let mut writer = ArchiveWriter::new(buf_writer)
        .map_err(|e| FastArcError::InvalidArchive(format!("7z create error: {e}")))?;
    if encrypt_pw.is_some() {
        writer.set_encrypt_header(true);
    }

    let total_files = items.len() as u64;
    let mut files_done = 0u64;
    let total_in = 0u64;
    let mut compressible: Vec<&SourceItem> = Vec::new();
    let mut incompressible: Vec<&SourceItem> = Vec::new();

    for item in &items {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        if item.is_dir || item.size == 0 {
            let entry = ArchiveEntry::from_path(&item.abs_path, item.entry_name.clone());
            writer
                .push_archive_entry::<&[u8]>(entry, None)
                .map_err(|e| FastArcError::InvalidArchive(format!("7z add entry error: {e}")))?;
            files_done += 1;
            if files_done.is_multiple_of(32) || files_done == total_files {
                progress.on_progress(&ProgressEvent {
                    files_done,
                    files_total: Some(total_files),
                    bytes_done: total_in,
                    bytes_total: None,
                    current_entry: item.entry_name.clone(),
                });
            }
        } else if opts.skip_incompressible && is_file_incompressible(item) {
            incompressible.push(item);
        } else {
            compressible.push(item);
        }
    }

    let mut ctx = SolidPackCtx {
        encrypt_pw,
        total_files,
        files_done,
        total_in,
        progress,
        cancel,
    };

    // Flush all compressible solid blocks using LZMA2 (fresh AES salt+IV per block).
    for (block, block_bytes) in partition_solid_blocks(&compressible) {
        let lzma2_opts = if threads > 1 && block_bytes >= MT_MIN_BLOCK_BYTES {
            Lzma2Options::from_level_mt(level, threads, chunk_size)
        } else {
            Lzma2Options::from_level(level)
        };
        let lzma2_cfg = EncoderConfiguration::new(EncoderMethod::LZMA2)
            .with_options(EncoderOptions::Lzma2(lzma2_opts));
        flush_solid_block(&mut writer, &block, block_bytes, lzma2_cfg, &mut ctx)?;
    }

    // Flush all incompressible solid blocks using COPY (fresh AES salt+IV per block).
    for (block, block_bytes) in partition_solid_blocks(&incompressible) {
        let copy_cfg = EncoderConfiguration::new(EncoderMethod::COPY);
        flush_solid_block(&mut writer, &block, block_bytes, copy_cfg, &mut ctx)?;
    }

    // Give the encoded header its own fresh random AES salt+IV distinct from content blocks.
    if encrypt_pw.is_some() {
        writer.set_content_methods(build_content_methods(
            encrypt_pw,
            EncoderConfiguration::new(EncoderMethod::COPY),
        ));
        writer.set_encrypt_header(true);
    }

    let mut out = writer
        .finish()
        .map_err(|e| FastArcError::InvalidArchive(format!("7z finish error: {e}")))?;
    out.flush()?;
    drop(out);

    let bytes_out = fs::metadata(output)?.len();
    Ok(OperationStats::finish(
        FormatId::SevenZ,
        ctx.files_done,
        ctx.total_in,
        bytes_out,
        started,
    ))
}

/// Inspect `.7z` archive metadata without requiring decryption credentials.
pub fn info_7z(archive_path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(archive_path)?.len();
    let label = archive_path.display().to_string();
    match open_sz_reader(archive_path, Password::empty()) {
        Ok(reader) => {
            let encrypted = has_aes_coder(&reader);
            let mut total_uncompressed = 0u64;
            let mut total_compressed = 0u64;
            let mut file_count = 0usize;
            for entry in &reader.archive().files {
                if !entry.is_directory() {
                    file_count += 1;
                    total_uncompressed += entry.size();
                    total_compressed += entry.compressed_size;
                }
            }
            let ratio_pct = crate::types::compute_archive_ratio_pct(
                total_uncompressed,
                total_compressed,
                file_size,
            );
            let codec_counts = if file_count > 0 {
                vec![(CodecId::Xz, file_count)]
            } else {
                Vec::new()
            };
            Ok(ArchiveInfo {
                format: FormatId::SevenZ,
                file_size,
                entry_count: reader.archive().files.len(),
                total_uncompressed,
                total_compressed,
                ratio_pct,
                align_4k: false,
                seekable: false,
                block_count: Some(reader.archive().blocks.len() as u64),
                codec_counts,
                encrypted,
                cipher: if encrypted {
                    CipherId::SevenZAes256
                } else {
                    CipherId::None
                },
            })
        }
        Err(SzError::PasswordRequired | SzError::MaybeBadPassword(_)) => Ok(ArchiveInfo {
            format: FormatId::SevenZ,
            file_size,
            entry_count: 0,
            total_uncompressed: 0,
            total_compressed: 0,
            ratio_pct: 100.0,
            align_4k: false,
            seekable: false,
            block_count: None,
            codec_counts: Vec::new(),
            encrypted: true,
            cipher: CipherId::SevenZAes256,
        }),
        Err(e) => Err(map_sz_error(&label, e, false)),
    }
}

/// Verify decryption credentials for a `.7z` archive by opening headers and testing the first file.
pub fn verify_7z_credentials(
    archive_path: &Path,
    creds: Option<&DecryptCredentials>,
) -> Result<()> {
    let label = archive_path.display().to_string();
    let (pw, has_pw) = to_sz_password(creds);
    let mut reader =
        open_sz_reader(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;
    if !has_aes_coder(&reader) {
        return Ok(());
    }
    if !has_pw {
        return Err(FastArcError::PasswordRequired(label));
    }
    let mut sink = std::io::sink();
    let mut verified_one = false;
    reader
        .for_each_entries(|entry, data_reader| {
            if verified_one {
                return Ok(false);
            }
            if !entry.is_directory() {
                std::io::copy(data_reader, &mut sink)
                    .map_err(|e| SzError::Io(e, "verify".into()))?;
                verified_one = true;
                return Ok(false);
            }
            Ok(true)
        })
        .map_err(|e| map_sz_error(&label, e, has_pw))?;
    let _ = verified_one;
    Ok(())
}

/// List entries in a `.7z` archive with optional decryption credentials.
pub fn list_7z(archive_path: &Path, creds: Option<&DecryptCredentials>) -> Result<Vec<EntryMeta>> {
    let label = archive_path.display().to_string();
    let (pw, has_pw) = to_sz_password(creds);
    let reader = open_sz_reader(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;
    let encrypted = has_aes_coder(&reader);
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
            encrypted,
        });
    }
    Ok(out)
}

/// Extract entries from a `.7z` archive using a local directory cache and reusable 256 KiB buffer.
pub fn extract_7z(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let label = archive_path.display().to_string();
    let (pw, has_pw) = to_sz_password(opts.credentials.as_ref());
    let mut reader =
        open_sz_reader(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let mut created_dirs = HashSet::new();
    ensure_dir_local(&mut created_dirs, out_dir)?;
    let mut copy_buf = vec![0u8; COPY_BUF_SIZE];

    let mut files_done = 0u64;
    let mut bytes_out = 0u64;
    let overwrite = opts.overwrite;

    reader
        .for_each_entries(|entry, data_reader| {
            if cancel.is_cancelled() {
                return Err(SzError::Other("cancelled".into()));
            }
            let raw_name = entry.name().replace('\\', "/");
            if !matches_filter(&raw_name, filter_set.as_ref()) {
                if !entry.is_directory() && entry.size() > 0 {
                    drain_sz_entry(data_reader, &mut copy_buf)?;
                }
                return Ok(true);
            }
            let rel = sanitize_archive_path(&raw_name)
                .map_err(|e| SzError::Other(e.to_string().into()))?;
            if rel.as_os_str().is_empty() {
                if !entry.is_directory() && entry.size() > 0 {
                    drain_sz_entry(data_reader, &mut copy_buf)?;
                }
                return Ok(true);
            }
            let dest = out_dir.join(&rel);
            if entry.is_directory() {
                ensure_dir_local(&mut created_dirs, &dest)
                    .map_err(|e| SzError::Other(e.to_string().into()))?;
                return Ok(true);
            }
            if !overwrite && dest.exists() {
                if entry.size() > 0 {
                    drain_sz_entry(data_reader, &mut copy_buf)?;
                }
                return Ok(true);
            }
            if let Some(parent) = dest.parent() {
                ensure_dir_local(&mut created_dirs, parent)
                    .map_err(|e| SzError::Other(e.to_string().into()))?;
            }
            let mut f = File::create(&dest).map_err(|e| SzError::Io(e, "create".into()))?;
            let copied = copy_with_buf(data_reader, &mut f, &mut copy_buf)
                .map_err(|e| SzError::Other(e.to_string().into()))?;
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
        .map_err(|e| map_sz_error(&label, e, has_pw))?;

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
    creds: Option<&DecryptCredentials>,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let label = archive_path.display().to_string();
    let (pw, has_pw) = to_sz_password(creds);
    let mut reader =
        open_sz_reader(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;

    let target_idx = reader
        .archive()
        .files
        .iter()
        .position(|e| e.name().replace('\\', "/") == target)
        .ok_or_else(|| FastArcError::InvalidArchive(format!("entry not found: '{entry_path}'")))?;

    let target_entry = &reader.archive().files[target_idx];
    if target_entry.is_directory() || target_entry.size() == 0 || max_bytes == 0 {
        return Ok(Vec::new());
    }

    let Some(target_block) = reader
        .archive()
        .stream_map
        .file_block_index
        .get(target_idx)
        .copied()
        .flatten()
    else {
        return Ok(Vec::new());
    };

    let block_start = reader
        .archive()
        .stream_map
        .block_first_file_index
        .get(target_block)
        .copied()
        .unwrap_or(0)
        .min(target_idx);
    let predecessors: HashSet<String> = reader.archive().files[block_start..target_idx]
        .iter()
        .map(|e| e.name().replace('\\', "/"))
        .collect();

    let mut drain_buf = vec![0u8; COPY_BUF_SIZE];
    let mut found: Option<Vec<u8>> = None;
    reader
        .for_each_entries(|entry, data_reader| {
            if found.is_some() {
                return Ok(false);
            }
            let name = entry.name().replace('\\', "/");
            if name == target {
                let mut out = Vec::new();
                data_reader
                    .take(max_bytes as u64)
                    .read_to_end(&mut out)
                    .map_err(|e| SzError::Io(e, "preview".into()))?;
                found = Some(out);
                return Ok(false);
            }
            if predecessors.contains(&name) {
                if !entry.is_directory() && entry.size() > 0 {
                    drain_sz_entry(data_reader, &mut drain_buf)?;
                }
                return Ok(true);
            }
            // Entry belongs to an unrelated solid block; abort that block immediately.
            Ok(false)
        })
        .map_err(|e| map_sz_error(&label, e, has_pw))?;
    found.ok_or_else(|| FastArcError::InvalidArchive(format!("entry not found: '{entry_path}'")))
}

/// Test integrity of all entries in a `.7z` archive with optional decryption credentials.
pub fn test_7z(
    archive_path: &Path,
    creds: Option<&DecryptCredentials>,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let label = archive_path.display().to_string();
    let (pw, has_pw) = to_sz_password(creds);
    let mut reader =
        open_sz_reader(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;

    let mut files_done = 0u64;
    let mut bytes_read = 0u64;
    let mut sink = std::io::sink();

    reader
        .for_each_entries(|entry, data_reader| {
            if cancel.is_cancelled() {
                return Err(SzError::Other("cancelled".into()));
            }
            if !entry.is_directory() {
                bytes_read += std::io::copy(data_reader, &mut sink)
                    .map_err(|e| SzError::Io(e, "test".into()))?;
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
        .map_err(|e| map_sz_error(&label, e, has_pw))?;

    Ok(OperationStats::finish(
        FormatId::SevenZ,
        files_done,
        bytes_read,
        archive_size,
        started,
    ))
}
