//! Pure-Rust `.7z` compression (LZMA2 + optional AES-256), listing, extraction,
//! integrity testing, metadata inspection, and preview via `sevenz-rust2`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use sevenz_rust2::encoder_options::{AesEncoderOptions, EncoderOptions, Lzma2Options};
use sevenz_rust2::{
    ArchiveEntry, ArchiveReader, ArchiveWriter, EncoderConfiguration, EncoderMethod,
    Error as SzError, Password,
};

use crate::error::{FastArcError, Result};
use crate::io_util::{build_filter_set, collect_inputs, matches_filter, sanitize_archive_path};
use crate::types::{
    ArchiveInfo, CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EntryMeta,
    ExtractOptions, FormatId, OperationStats, ProgressEvent, ProgressSink,
};

const SEVENZ_AES256_METHOD_ID: &[u8] = &[0x06, 0xF1, 0x07, 0x01];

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

fn has_aes_coder(reader: &ArchiveReader<File>) -> bool {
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
    let items = collect_inputs(inputs)?;
    let level = opts.level.unwrap_or(5).clamp(0, 9) as u32;
    let threads = opts.resolved_threads().min(16) as u32;

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let lzma2_opts = if threads > 1 {
        Lzma2Options::from_level_mt(level, threads, opts.resolved_chunk_size() as u64)
    } else {
        Lzma2Options::from_level(level)
    };
    let lzma2_cfg = EncoderConfiguration::new(EncoderMethod::LZMA2)
        .with_options(EncoderOptions::Lzma2(lzma2_opts));

    let mut aes_cfg: Option<EncoderConfiguration> = None;
    if let Some(enc) = opts.encryption.as_ref()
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
        let pw = enc
            .password
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| FastArcError::PasswordRequired(output.display().to_string()))?;
        aes_cfg = Some(EncoderConfiguration::from(AesEncoderOptions::new(
            Password::from(pw),
        )));
    }

    let mut writer = ArchiveWriter::create(output)
        .map_err(|e| FastArcError::InvalidArchive(format!("7z create error: {e}")))?;
    if let Some(aes) = aes_cfg {
        writer.set_content_methods(vec![aes, lzma2_cfg]);
        writer.set_encrypt_header(true);
    } else {
        writer.set_content_methods(vec![lzma2_cfg]);
    }

    let total_files = items.len() as u64;
    let mut files_done = 0u64;
    let mut total_in = 0u64;

    for item in &items {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let entry = ArchiveEntry::from_path(&item.abs_path, item.entry_name.clone());
        if item.is_dir {
            writer
                .push_archive_entry::<&[u8]>(entry, None)
                .map_err(|e| FastArcError::InvalidArchive(format!("7z add dir error: {e}")))?;
        } else {
            let f = File::open(&item.abs_path)?;
            writer
                .push_archive_entry(entry, Some(f))
                .map_err(|e| FastArcError::InvalidArchive(format!("7z add file error: {e}")))?;
            total_in += item.size;
        }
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
    }

    let _out = writer
        .finish()
        .map_err(|e| FastArcError::InvalidArchive(format!("7z finish error: {e}")))?;

    let bytes_out = fs::metadata(output)?.len();
    Ok(OperationStats::finish(
        FormatId::SevenZ,
        files_done,
        total_in,
        bytes_out,
        started,
    ))
}

/// Inspect `.7z` archive metadata without requiring decryption credentials.
pub fn info_7z(archive_path: &Path) -> Result<ArchiveInfo> {
    let file_size = fs::metadata(archive_path)?.len();
    let label = archive_path.display().to_string();
    match ArchiveReader::open(archive_path, Password::empty()) {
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
            let ratio_pct = if total_uncompressed > 0 {
                (file_size as f64 / total_uncompressed as f64) * 100.0
            } else {
                100.0
            };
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
        ArchiveReader::open(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;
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
    let reader =
        ArchiveReader::open(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;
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

/// Extract entries from a `.7z` archive using a local directory cache and reusable 64 KiB buffer.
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
        ArchiveReader::open(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let mut created_dirs = HashSet::new();
    ensure_dir_local(&mut created_dirs, out_dir)?;
    let mut copy_buf = vec![0u8; 64 * 1024];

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
                return Ok(true);
            }
            let rel = sanitize_archive_path(&raw_name)
                .map_err(|e| SzError::Other(e.to_string().into()))?;
            if rel.as_os_str().is_empty() {
                return Ok(true);
            }
            let dest = out_dir.join(&rel);
            if entry.is_directory() {
                ensure_dir_local(&mut created_dirs, &dest)
                    .map_err(|e| SzError::Other(e.to_string().into()))?;
                return Ok(true);
            }
            if !overwrite && dest.exists() {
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
        ArchiveReader::open(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;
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
                        .map_err(|e| SzError::Io(e, "preview".into()))?;
                    found = Some(out);
                }
                return Ok(false);
            }
            Ok(true)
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
        ArchiveReader::open(archive_path, pw).map_err(|e| map_sz_error(&label, e, has_pw))?;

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
