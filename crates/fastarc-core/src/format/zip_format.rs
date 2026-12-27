//! High-performance parallel ZIP writer and reader (ZIP64, UTF-8, EUC-KR fallback,
//! Store / Deflate / BZip2 / LZMA / Zstd-93 / XZ-95).

use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rayon::prelude::*;
use zeroize::Zeroizing;

use crate::codec;
use crate::crypto;
use crate::error::{FastArcError, Result};
use crate::io_util::{
    DirCache, PositionalRead, SourceItem, build_filter_set, collect_inputs, decode_zip_name,
    is_likely_incompressible, matches_filter, sanitize_archive_path, set_handle_mtime,
    write_file_with_mtime,
};
use crate::types::{
    CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EntryMeta, ExtractOptions,
    FormatId, OperationStats, ProgressEvent, ProgressSink,
};

const LFH_SIG: u32 = 0x0403_4B50;
const CDH_SIG: u32 = 0x0201_4B50;
const EOCD_SIG: u32 = 0x0605_4B50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4B50;
const ZIP64_LOC_SIG: u32 = 0x0706_4B50;
const FLAG_ENCRYPTED: u16 = 0x0001;
const FLAG_UTF8: u16 = 0x0800;
const FLAG_DATA_DESC: u16 = 0x0008;
const EXTRA_ZIP64: u16 = 0x0001;
const EXTRA_EXT_TIME: u16 = 0x5455;
const EXTRA_WINZIP_AES: u16 = 0x9901;
const WINZIP_AES_METHOD: u16 = 99;
const WINZIP_AE2_VERSION: u16 = 2;
const WINZIP_AES256_STRENGTH: u8 = 3;
const WINZIP_VENDOR_ID: [u8; 2] = *b"AE";
const WRITE_BUF_SIZE: usize = 1024 * 1024;
const BATCH_MAX_FILES: usize = 256;
const BATCH_MAX_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WinZipAesInfo {
    vendor_version: u16,
    strength: u8,
    actual_method: u16,
}

struct ZipCompressParams<'a> {
    requested_codec: CodecId,
    requested_method: u16,
    level: Option<i32>,
    skip_incomp: bool,
    zstd_dict: Option<&'a [u8]>,
    encrypt_pw: Option<&'a [u8]>,
}

#[derive(Debug, Clone)]
struct ZipCdEntry {
    name: String,
    is_dir: bool,
    flags: u16,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
    dos_time: u16,
    dos_date: u16,
    unix_mtime: Option<i64>,
    external_attr: u32,
    aes_info: Option<WinZipAesInfo>,
}

#[derive(Debug)]
struct CompressedZipItem {
    name: String,
    is_dir: bool,
    flags: u16,
    method: u16,
    version_needed: u16,
    crc32: u32,
    uncompressed_size: u64,
    unix_mtime: i64,
    aes_info: Option<WinZipAesInfo>,
    payload: Vec<u8>,
}

/// Compress inputs into a ZIP archive with parallel entry compression and
/// parallel chunked DEFLATE/Zstd for large single files.
pub fn compress_zip(
    inputs: &[PathBuf],
    output: &Path,
    opts: &CompressOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let items = collect_inputs(inputs)?;
    let requested_codec = opts.codec.unwrap_or(CodecId::Deflate);
    let requested_method = requested_codec.zip_method().ok_or_else(|| {
        FastArcError::UnsupportedCodec(format!(
            "codec '{requested_codec:?}' does not have a standard ZIP method ID"
        ))
    })?;
    let encrypt_pw: Option<Zeroizing<Vec<u8>>> = match opts.encryption.as_ref() {
        Some(enc) if enc.cipher != CipherId::None => {
            if enc.cipher != CipherId::WinZipAes256 {
                return Err(FastArcError::UnsupportedCodec(format!(
                    "cipher '{:?}' is not supported for .zip; use WinZipAes256 or .mpch",
                    enc.cipher
                )));
            }
            if enc.keyfile.is_some() {
                return Err(FastArcError::UnsupportedCodec(
                    "keyfile is not supported for .zip; use .mpch".to_owned(),
                ));
            }
            let pw = enc
                .password
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| FastArcError::PasswordRequired(output.display().to_string()))?;
            Some(Zeroizing::new(pw.as_bytes().to_vec()))
        }
        _ => None,
    };

    let threads = opts.resolved_threads();
    let params = ZipCompressParams {
        requested_codec,
        requested_method,
        level: opts.level,
        skip_incomp: opts.skip_incompressible,
        zstd_dict: opts.zstd_dict.as_deref(),
        encrypt_pw: encrypt_pw.as_deref().map(Vec::as_slice),
    };

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(|e| FastArcError::CodecError(format!("rayon pool error: {e}")))?;

    let mut writer = BufWriter::with_capacity(WRITE_BUF_SIZE, File::create(output)?);
    let mut central_dir: Vec<ZipCdEntry> = Vec::with_capacity(items.len());
    let mut offset = 0u64;
    let mut total_in = 0u64;
    let mut files_done = 0u64;
    let files_total = items.len() as u64;

    let mut idx = 0usize;
    while idx < items.len() {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        let mut batch_bytes = 0u64;
        let batch_start = idx;
        while idx < items.len() {
            let next_sz = items[idx].size;
            if idx > batch_start
                && (idx - batch_start >= BATCH_MAX_FILES || batch_bytes + next_sz > BATCH_MAX_BYTES)
            {
                break;
            }
            batch_bytes += next_sz;
            idx += 1;
        }
        let batch = &items[batch_start..idx];

        let compressed_batch: Result<Vec<CompressedZipItem>> = if batch.len() == 1 {
            // Single large file: let the codec itself use all `threads`.
            compress_one_item(&batch[0], &params, threads).map(|c| vec![c])
        } else {
            // Many files: parallelize across entries (and pass 1 thread per entry to avoid oversubscription).
            pool.install(|| {
                batch
                    .par_iter()
                    .map(|item| {
                        let inner_threads = if item.size >= 8 * 1024 * 1024 {
                            threads.clamp(1, 4)
                        } else {
                            1
                        };
                        compress_one_item(item, &params, inner_threads)
                    })
                    .collect()
            })
        };

        for item in compressed_batch? {
            if cancel.is_cancelled() {
                return Err(FastArcError::Cancelled);
            }
            let local_offset = offset;
            let comp_size = item.payload.len() as u64;
            let (dos_time, dos_date) = unix_to_dos(item.unix_mtime);

            let written = write_local_header(&mut writer, &item, dos_time, dos_date)?;
            writer.write_all(&item.payload)?;
            offset += written + comp_size;
            total_in += item.uncompressed_size;
            files_done += 1;

            let ext_attr = if item.is_dir { 0x0000_0010u32 } else { 0u32 };
            central_dir.push(ZipCdEntry {
                name: item.name.clone(),
                is_dir: item.is_dir,
                flags: item.flags,
                method: item.method,
                crc32: item.crc32,
                compressed_size: comp_size,
                uncompressed_size: item.uncompressed_size,
                local_header_offset: local_offset,
                dos_time,
                dos_date,
                unix_mtime: Some(item.unix_mtime),
                external_attr: ext_attr,
                aes_info: item.aes_info,
            });

            if files_done.is_multiple_of(64) || files_done == files_total {
                progress.on_progress(&ProgressEvent {
                    files_done,
                    files_total: Some(files_total),
                    bytes_done: total_in,
                    bytes_total: None,
                    current_entry: item.name,
                });
            }
        }
    }

    let cd_offset = offset;
    let cd_size = write_central_directory(&mut writer, &central_dir)?;
    write_eocd(&mut writer, central_dir.len() as u64, cd_size, cd_offset)?;
    writer.flush()?;
    let bytes_out = fs::metadata(output)?.len();

    Ok(OperationStats::finish(
        FormatId::Zip,
        files_done,
        total_in,
        bytes_out,
        started,
    ))
}

fn compress_one_item(
    item: &SourceItem,
    params: &ZipCompressParams<'_>,
    threads: usize,
) -> Result<CompressedZipItem> {
    if item.is_dir {
        return Ok(CompressedZipItem {
            name: item.entry_name.clone(),
            is_dir: true,
            flags: FLAG_UTF8,
            method: 0,
            version_needed: 20,
            crc32: 0,
            uncompressed_size: 0,
            unix_mtime: item.modified_unix_secs,
            aes_info: None,
            payload: Vec::new(),
        });
    }

    let raw = fs::read(&item.abs_path)?;
    let crc = crc32fast::hash(&raw);
    let raw_len = raw.len() as u64;

    let (orig_method, base_version, payload) = if raw.is_empty()
        || params.requested_codec == CodecId::Store
        || (params.skip_incomp && is_likely_incompressible(&item.abs_path, &raw))
    {
        (0, 20, raw)
    } else {
        let compressed = codec::compress_block(
            params.requested_codec,
            &raw,
            params.level,
            threads,
            params.zstd_dict,
        )?;
        if compressed.len() < raw.len() {
            let version = match params.requested_method {
                93 | 95 | 14 => 63,
                12 => 46,
                _ => 20,
            };
            (params.requested_method, version, compressed)
        } else {
            (0, 20, raw)
        }
    };

    if let Some(pw) = params.encrypt_pw {
        let encrypted_payload = crypto::encrypt_winzip_aes256(pw, &payload)?;
        Ok(CompressedZipItem {
            name: item.entry_name.clone(),
            is_dir: false,
            flags: FLAG_UTF8 | FLAG_ENCRYPTED,
            method: WINZIP_AES_METHOD,
            version_needed: base_version.max(51),
            crc32: 0, // AE-2 mandates CRC-32 = 0 in headers.
            uncompressed_size: raw_len,
            unix_mtime: item.modified_unix_secs,
            aes_info: Some(WinZipAesInfo {
                vendor_version: WINZIP_AE2_VERSION,
                strength: WINZIP_AES256_STRENGTH,
                actual_method: orig_method,
            }),
            payload: encrypted_payload,
        })
    } else {
        Ok(CompressedZipItem {
            name: item.entry_name.clone(),
            is_dir: false,
            flags: FLAG_UTF8,
            method: orig_method,
            version_needed: base_version,
            crc32: crc,
            uncompressed_size: raw_len,
            unix_mtime: item.modified_unix_secs,
            aes_info: None,
            payload,
        })
    }
}

/// List ZIP entries instantaneously from the Central Directory.
pub fn list_zip(archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let reader = PositionalRead::open(archive_path)?;
    let cd = parse_central_directory(&reader)?;
    Ok(cd
        .into_iter()
        .map(|e| {
            let effective_method = e.aes_info.map_or(e.method, |a| a.actual_method);
            let is_encrypted = (e.flags & FLAG_ENCRYPTED) != 0;
            let is_ae2 = is_encrypted
                && e.aes_info
                    .is_some_and(|a| a.vendor_version == WINZIP_AE2_VERSION);
            EntryMeta {
                path: e.name,
                is_dir: e.is_dir,
                uncompressed_size: e.uncompressed_size,
                compressed_size: e.compressed_size,
                codec: CodecId::from_zip_method(effective_method).unwrap_or(CodecId::Store),
                modified_unix_secs: e.unix_mtime,
                unix_mode: None,
                checksum_hex: if is_ae2 {
                    None
                } else {
                    Some(format!("{:08x}", e.crc32))
                },
                encrypted: is_encrypted,
            }
        })
        .collect())
}

/// Verify decryption credentials against the first encrypted non-directory entry in a ZIP archive.
pub fn verify_zip_credentials(
    archive_path: &Path,
    creds: Option<&DecryptCredentials>,
) -> Result<()> {
    let reader = PositionalRead::open(archive_path)?;
    let cd = parse_central_directory(&reader)?;
    let Some(entry) = cd
        .iter()
        .find(|e| !e.is_dir && (e.flags & FLAG_ENCRYPTED) != 0)
    else {
        return Ok(());
    };
    let (raw_payload, aes_info) = read_entry_payload(&reader, entry)?;
    if entry.method != WINZIP_AES_METHOD {
        return Err(FastArcError::UnsupportedCodec(
            "legacy ZipCrypto or unknown encryption is not supported".to_owned(),
        ));
    }
    let aes = aes_info.ok_or_else(|| {
        FastArcError::UnsupportedCodec(
            "legacy ZipCrypto or unknown encryption is not supported".to_owned(),
        )
    })?;
    let pw = creds
        .and_then(|c| c.password.as_deref())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| FastArcError::PasswordRequired(entry.name.clone()))?;
    let _plaintext = Zeroizing::new(crypto::decrypt_winzip_aes(
        pw.as_bytes(),
        aes.strength,
        &raw_payload,
        &entry.name,
    )?);
    Ok(())
}

/// Extract a ZIP archive in parallel using lock-free positional reads.
pub fn extract_zip(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let reader = PositionalRead::open(archive_path)?;
    let archive_size = reader.len();
    let all_entries = parse_central_directory(&reader)?;
    let filter_set = build_filter_set(opts.filter_entries.as_deref());

    let mut sanitized: Vec<(ZipCdEntry, PathBuf)> = Vec::with_capacity(all_entries.len());
    for entry in all_entries {
        if !matches_filter(&entry.name, filter_set.as_ref()) {
            continue;
        }
        let rel = sanitize_archive_path(&entry.name)?;
        if rel.as_os_str().is_empty() && !entry.is_dir {
            continue;
        }
        sanitized.push((entry, rel));
    }

    let dir_cache = DirCache::new();
    dir_cache.precreate_parents(out_dir, sanitized.iter().map(|(_, rel)| rel.as_path()))?;
    for (entry, rel) in &sanitized {
        if entry.is_dir && !rel.as_os_str().is_empty() {
            dir_cache.ensure_dir(&out_dir.join(rel))?;
        }
    }

    let file_entries: Vec<&(ZipCdEntry, PathBuf)> = sanitized
        .iter()
        .filter(|(e, rel)| !e.is_dir && !rel.as_os_str().is_empty())
        .collect();
    let total_files = file_entries.len() as u64;
    let bytes_out_acc = AtomicU64::new(0);
    let files_done_acc = AtomicU64::new(0);

    let threads = opts.resolved_threads();
    let creds = opts.credentials.as_ref();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(|e| FastArcError::CodecError(format!("rayon pool error: {e}")))?;

    pool.install(|| {
        file_entries
            .par_iter()
            .try_for_each(|(entry, rel)| -> Result<()> {
                if cancel.is_cancelled() {
                    return Err(FastArcError::Cancelled);
                }
                let dest = out_dir.join(rel);
                if !opts.overwrite && dest.exists() {
                    return Ok(());
                }
                let written =
                    extract_entry_to_file(&reader, entry, &dest, creds, opts.verify_checksums)?;
                let b = bytes_out_acc.fetch_add(written, Ordering::Relaxed) + written;
                let f = files_done_acc.fetch_add(1, Ordering::Relaxed) + 1;
                if f.is_multiple_of(128) || f == total_files {
                    progress.on_progress(&ProgressEvent {
                        files_done: f,
                        files_total: Some(total_files),
                        bytes_done: b,
                        bytes_total: None,
                        current_entry: entry.name.clone(),
                    });
                }
                Ok(())
            })
    })?;

    Ok(OperationStats::finish(
        FormatId::Zip,
        files_done_acc.load(Ordering::Relaxed),
        bytes_out_acc.load(Ordering::Relaxed),
        archive_size,
        started,
    ))
}

/// Test integrity of all entries in parallel without writing to disk.
pub fn test_zip(
    archive_path: &Path,
    threads: usize,
    creds: Option<&DecryptCredentials>,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let reader = PositionalRead::open(archive_path)?;
    let archive_size = reader.len();
    let entries = parse_central_directory(&reader)?;
    let files: Vec<&ZipCdEntry> = entries.iter().filter(|e| !e.is_dir).collect();
    let total_files = files.len() as u64;
    let bytes_acc = AtomicU64::new(0);
    let done_acc = AtomicU64::new(0);

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .build()
        .map_err(|e| FastArcError::CodecError(format!("rayon pool error: {e}")))?;

    pool.install(|| {
        files.par_iter().try_for_each(|entry| -> Result<()> {
            if cancel.is_cancelled() {
                return Err(FastArcError::Cancelled);
            }
            let raw = read_and_decompress_entry(&reader, entry, creds, true)?;
            let b = bytes_acc.fetch_add(raw.len() as u64, Ordering::Relaxed) + raw.len() as u64;
            let f = done_acc.fetch_add(1, Ordering::Relaxed) + 1;
            if f.is_multiple_of(128) || f == total_files {
                progress.on_progress(&ProgressEvent {
                    files_done: f,
                    files_total: Some(total_files),
                    bytes_done: b,
                    bytes_total: None,
                    current_entry: entry.name.clone(),
                });
            }
            Ok(())
        })
    })?;

    Ok(OperationStats::finish(
        FormatId::Zip,
        done_acc.load(Ordering::Relaxed),
        bytes_acc.load(Ordering::Relaxed),
        archive_size,
        started,
    ))
}

fn extract_entry_to_file(
    reader: &PositionalRead,
    entry: &ZipCdEntry,
    dest: &Path,
    creds: Option<&DecryptCredentials>,
    verify_crc: bool,
) -> Result<u64> {
    const STREAM_THRESHOLD: u64 = 1024 * 1024;
    if entry.uncompressed_size >= STREAM_THRESHOLD && (entry.flags & FLAG_ENCRYPTED) == 0 {
        let lfh = reader.read_vec_at(entry.local_header_offset, 30)?;
        if read_u32(&lfh, 0) != LFH_SIG {
            return Err(FastArcError::InvalidArchive(format!(
                "bad local header signature for '{}'",
                entry.name
            )));
        }
        let name_len = read_u16(&lfh, 26) as u64;
        let extra_len = read_u16(&lfh, 28) as u64;
        let data_offset = entry.local_header_offset + 30 + name_len + extra_len;
        let comp_len = usize::try_from(entry.compressed_size).map_err(|_| {
            FastArcError::InvalidArchive(format!("entry '{}' exceeds address space", entry.name))
        })?;
        let comp_bytes = reader.read_vec_at(data_offset, comp_len)?;
        let codec_id = CodecId::from_zip_method(entry.method).ok_or_else(|| {
            FastArcError::UnsupportedCodec(format!(
                "unsupported ZIP method {} for '{}'",
                entry.method, entry.name
            ))
        })?;

        if codec_id == CodecId::Store {
            if verify_crc {
                let actual = crc32fast::hash(&comp_bytes);
                if actual != entry.crc32 {
                    return Err(FastArcError::ChecksumMismatch {
                        entry: entry.name.clone(),
                        expected: format!("{:08x}", entry.crc32),
                        actual: format!("{actual:08x}"),
                    });
                }
            }
            write_file_with_mtime(dest, &comp_bytes, entry.unix_mtime)?;
            return Ok(comp_bytes.len() as u64);
        }

        // Stream Deflate (`zlib-rs` SIMD) and Zstd directly through a 512 KiB buffer
        // to avoid allocating and zero-faulting multi-tens-of-MB Vecs per file.
        if matches!(codec_id, CodecId::Deflate | CodecId::Zstd) {
            let mut file = File::create(dest)?;
            let mut buf = vec![0u8; 512 * 1024];
            let mut hasher = crc32fast::Hasher::new();
            let mut total = 0u64;
            match codec_id {
                CodecId::Deflate => {
                    let mut dec = flate2::bufread::DeflateDecoder::new(comp_bytes.as_slice());
                    loop {
                        let n = dec.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        if verify_crc {
                            hasher.update(&buf[..n]);
                        }
                        file.write_all(&buf[..n])?;
                        total += n as u64;
                    }
                }
                CodecId::Zstd => {
                    let mut dec = zstd::stream::Decoder::new(comp_bytes.as_slice())
                        .map_err(|e| FastArcError::CodecError(format!("zstd decoder init: {e}")))?;
                    loop {
                        let n = dec.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        if verify_crc {
                            hasher.update(&buf[..n]);
                        }
                        file.write_all(&buf[..n])?;
                        total += n as u64;
                    }
                }
                _ => {}
            }
            if total != entry.uncompressed_size {
                return Err(FastArcError::InvalidArchive(format!(
                    "size mismatch for '{}': expected {}, got {total}",
                    entry.name, entry.uncompressed_size
                )));
            }
            if verify_crc {
                let actual = hasher.finalize();
                if actual != entry.crc32 {
                    return Err(FastArcError::ChecksumMismatch {
                        entry: entry.name.clone(),
                        expected: format!("{:08x}", entry.crc32),
                        actual: format!("{actual:08x}"),
                    });
                }
            }
            if let Some(mtime) = entry.unix_mtime {
                set_handle_mtime(&file, mtime);
            }
            return Ok(total);
        }
    }

    let raw = read_and_decompress_entry(reader, entry, creds, verify_crc)?;
    write_file_with_mtime(dest, &raw, entry.unix_mtime)?;
    Ok(raw.len() as u64)
}

fn read_entry_payload(
    reader: &PositionalRead,
    entry: &ZipCdEntry,
) -> Result<(Vec<u8>, Option<WinZipAesInfo>)> {
    let lfh = reader.read_vec_at(entry.local_header_offset, 30)?;
    if read_u32(&lfh, 0) != LFH_SIG {
        return Err(FastArcError::InvalidArchive(format!(
            "bad local header signature for '{}'",
            entry.name
        )));
    }
    let name_len = read_u16(&lfh, 26) as u64;
    let extra_len = read_u16(&lfh, 28) as u64;
    let mut aes_info = entry.aes_info;
    if aes_info.is_none() && (entry.flags & FLAG_ENCRYPTED) != 0 && extra_len > 0 {
        let extra = reader.read_vec_at(
            entry.local_header_offset + 30 + name_len,
            extra_len as usize,
        )?;
        let mut epos = 0usize;
        while epos + 4 <= extra.len() {
            let tag = read_u16(&extra, epos);
            let sz = read_u16(&extra, epos + 2) as usize;
            if epos + 4 + sz > extra.len() {
                break;
            }
            if tag == EXTRA_WINZIP_AES {
                aes_info = parse_winzip_aes_extra(&extra[epos + 4..epos + 4 + sz]);
                break;
            }
            epos += 4 + sz;
        }
    }
    let data_offset = entry.local_header_offset + 30 + name_len + extra_len;
    let comp_len = usize::try_from(entry.compressed_size).map_err(|_| {
        FastArcError::InvalidArchive(format!("entry '{}' exceeds address space", entry.name))
    })?;
    let comp_bytes = reader.read_vec_at(data_offset, comp_len)?;
    Ok((comp_bytes, aes_info))
}

fn prepare_entry_bytes(
    entry: &ZipCdEntry,
    raw_payload: Vec<u8>,
    aes_info: Option<WinZipAesInfo>,
    creds: Option<&DecryptCredentials>,
    verify_crc: bool,
) -> Result<(CodecId, bool, Vec<u8>)> {
    if (entry.flags & FLAG_ENCRYPTED) == 0 {
        let codec_id = CodecId::from_zip_method(entry.method).ok_or_else(|| {
            FastArcError::UnsupportedCodec(format!(
                "unsupported ZIP method {} for '{}'",
                entry.method, entry.name
            ))
        })?;
        return Ok((codec_id, verify_crc, raw_payload));
    }

    if entry.method != WINZIP_AES_METHOD {
        return Err(FastArcError::UnsupportedCodec(
            "legacy ZipCrypto or unknown encryption is not supported".to_owned(),
        ));
    }
    let aes = aes_info.ok_or_else(|| {
        FastArcError::UnsupportedCodec(
            "legacy ZipCrypto or unknown encryption is not supported".to_owned(),
        )
    })?;
    let pw = creds
        .and_then(|c| c.password.as_deref())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| FastArcError::PasswordRequired(entry.name.clone()))?;

    let decrypted =
        crypto::decrypt_winzip_aes(pw.as_bytes(), aes.strength, &raw_payload, &entry.name)?;
    let codec_id = CodecId::from_zip_method(aes.actual_method).ok_or_else(|| {
        FastArcError::UnsupportedCodec(format!(
            "unsupported ZIP method {} for '{}'",
            aes.actual_method, entry.name
        ))
    })?;
    // AE-1 (vendor_version == 1) stores a valid CRC-32; AE-2 (vendor_version == 2) mandates CRC=0.
    let should_verify_crc = verify_crc && aes.vendor_version == 1;
    Ok((codec_id, should_verify_crc, decrypted))
}

fn read_and_decompress_entry(
    reader: &PositionalRead,
    entry: &ZipCdEntry,
    creds: Option<&DecryptCredentials>,
    verify_crc: bool,
) -> Result<Vec<u8>> {
    let (raw_payload, aes_info) = read_entry_payload(reader, entry)?;
    let (codec_id, should_verify_crc, comp_bytes) =
        prepare_entry_bytes(entry, raw_payload, aes_info, creds, verify_crc)?;

    let expected_len = usize::try_from(entry.uncompressed_size).ok();
    let raw = if codec_id == CodecId::Store {
        comp_bytes
    } else {
        codec::decompress_block(codec_id, &comp_bytes, expected_len, None)?
    };

    if raw.len() as u64 != entry.uncompressed_size {
        return Err(FastArcError::InvalidArchive(format!(
            "size mismatch for '{}': expected {}, got {}",
            entry.name,
            entry.uncompressed_size,
            raw.len()
        )));
    }
    if should_verify_crc {
        let actual_crc = crc32fast::hash(&raw);
        if actual_crc != entry.crc32 {
            return Err(FastArcError::ChecksumMismatch {
                entry: entry.name.clone(),
                expected: format!("{:08x}", entry.crc32),
                actual: format!("{actual_crc:08x}"),
            });
        }
    }
    Ok(raw)
}

fn write_local_header<W: Write>(
    w: &mut W,
    item: &CompressedZipItem,
    dos_time: u16,
    dos_date: u16,
) -> Result<u64> {
    let name_bytes = item.name.as_bytes();
    let comp_size = item.payload.len() as u64;
    let need_zip64 = comp_size >= u32::MAX as u64 || item.uncompressed_size >= u32::MAX as u64;
    let version = if need_zip64 {
        item.version_needed.max(45)
    } else {
        item.version_needed
    };

    let mut extra = Vec::with_capacity(
        (if need_zip64 { 20 } else { 0 }) + 9 + (if item.aes_info.is_some() { 11 } else { 0 }),
    );
    if need_zip64 {
        extra.extend_from_slice(&EXTRA_ZIP64.to_le_bytes());
        extra.extend_from_slice(&16u16.to_le_bytes());
        extra.extend_from_slice(&item.uncompressed_size.to_le_bytes());
        extra.extend_from_slice(&comp_size.to_le_bytes());
    }
    if let Some(aes) = item.aes_info {
        push_winzip_aes_extra(&mut extra, aes);
    }
    extra.extend_from_slice(&EXTRA_EXT_TIME.to_le_bytes());
    extra.extend_from_slice(&5u16.to_le_bytes());
    extra.push(1); // mtime present
    extra.extend_from_slice(&(item.unix_mtime as i32).to_le_bytes());

    let mut hdr = [0u8; 30];
    hdr[0..4].copy_from_slice(&LFH_SIG.to_le_bytes());
    hdr[4..6].copy_from_slice(&version.to_le_bytes());
    hdr[6..8].copy_from_slice(&item.flags.to_le_bytes());
    hdr[8..10].copy_from_slice(&item.method.to_le_bytes());
    hdr[10..12].copy_from_slice(&dos_time.to_le_bytes());
    hdr[12..14].copy_from_slice(&dos_date.to_le_bytes());
    hdr[14..18].copy_from_slice(&item.crc32.to_le_bytes());
    let c32 = if need_zip64 {
        u32::MAX
    } else {
        comp_size as u32
    };
    let u32_sz = if need_zip64 {
        u32::MAX
    } else {
        item.uncompressed_size as u32
    };
    hdr[18..22].copy_from_slice(&c32.to_le_bytes());
    hdr[22..26].copy_from_slice(&u32_sz.to_le_bytes());
    hdr[26..28].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    hdr[28..30].copy_from_slice(&(extra.len() as u16).to_le_bytes());

    w.write_all(&hdr)?;
    w.write_all(name_bytes)?;
    w.write_all(&extra)?;
    Ok(30 + name_bytes.len() as u64 + extra.len() as u64)
}

fn write_central_directory<W: Write>(w: &mut W, entries: &[ZipCdEntry]) -> Result<u64> {
    let mut cd_size = 0u64;
    for e in entries {
        let name_bytes = e.name.as_bytes();
        let need_u = e.uncompressed_size >= u32::MAX as u64;
        let need_c = e.compressed_size >= u32::MAX as u64;
        let need_o = e.local_header_offset >= u32::MAX as u64;
        let need_z64 = need_u || need_c || need_o;

        let mut extra = Vec::with_capacity(
            (if need_z64 { 28 } else { 0 }) + 9 + (if e.aes_info.is_some() { 11 } else { 0 }),
        );
        if need_z64 {
            let mut z64_data = Vec::with_capacity(24);
            if need_u {
                z64_data.extend_from_slice(&e.uncompressed_size.to_le_bytes());
            }
            if need_c {
                z64_data.extend_from_slice(&e.compressed_size.to_le_bytes());
            }
            if need_o {
                z64_data.extend_from_slice(&e.local_header_offset.to_le_bytes());
            }
            extra.extend_from_slice(&EXTRA_ZIP64.to_le_bytes());
            extra.extend_from_slice(&(z64_data.len() as u16).to_le_bytes());
            extra.extend_from_slice(&z64_data);
        }
        if let Some(aes) = e.aes_info {
            push_winzip_aes_extra(&mut extra, aes);
        }
        if let Some(mt) = e.unix_mtime {
            extra.extend_from_slice(&EXTRA_EXT_TIME.to_le_bytes());
            extra.extend_from_slice(&5u16.to_le_bytes());
            extra.push(1);
            extra.extend_from_slice(&(mt as i32).to_le_bytes());
        }

        let mut version_needed: u16 = if need_z64 {
            45
        } else if e.method == 93 || e.method == 95 || e.method == 14 {
            63
        } else if e.method == 12 {
            46
        } else {
            20
        };
        if let Some(aes) = e.aes_info {
            let actual_ver = if matches!(aes.actual_method, 93 | 95 | 14) {
                63
            } else if aes.actual_method == 12 {
                46
            } else {
                51
            };
            version_needed = version_needed.max(actual_ver.max(51));
        }

        let mut hdr = [0u8; 46];
        hdr[0..4].copy_from_slice(&CDH_SIG.to_le_bytes());
        hdr[4..6].copy_from_slice(&45u16.to_le_bytes()); // version made by: 4.5 (MS-DOS)
        hdr[6..8].copy_from_slice(&version_needed.to_le_bytes());
        hdr[8..10].copy_from_slice(&e.flags.to_le_bytes());
        hdr[10..12].copy_from_slice(&e.method.to_le_bytes());
        hdr[12..14].copy_from_slice(&e.dos_time.to_le_bytes());
        hdr[14..16].copy_from_slice(&e.dos_date.to_le_bytes());
        hdr[16..20].copy_from_slice(&e.crc32.to_le_bytes());
        hdr[20..24].copy_from_slice(
            &(if need_c {
                u32::MAX
            } else {
                e.compressed_size as u32
            })
            .to_le_bytes(),
        );
        hdr[24..28].copy_from_slice(
            &(if need_u {
                u32::MAX
            } else {
                e.uncompressed_size as u32
            })
            .to_le_bytes(),
        );
        hdr[28..30].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        hdr[30..32].copy_from_slice(&(extra.len() as u16).to_le_bytes());
        hdr[32..34].copy_from_slice(&0u16.to_le_bytes()); // comment len
        hdr[34..36].copy_from_slice(&0u16.to_le_bytes()); // disk start
        hdr[36..38].copy_from_slice(&0u16.to_le_bytes()); // internal attr
        hdr[38..42].copy_from_slice(&e.external_attr.to_le_bytes());
        hdr[42..46].copy_from_slice(
            &(if need_o {
                u32::MAX
            } else {
                e.local_header_offset as u32
            })
            .to_le_bytes(),
        );

        w.write_all(&hdr)?;
        w.write_all(name_bytes)?;
        w.write_all(&extra)?;
        cd_size += 46 + name_bytes.len() as u64 + extra.len() as u64;
    }
    Ok(cd_size)
}

fn write_eocd<W: Write>(w: &mut W, count: u64, cd_size: u64, cd_offset: u64) -> Result<()> {
    let need_z64 =
        count >= u16::MAX as u64 || cd_size >= u32::MAX as u64 || cd_offset >= u32::MAX as u64;
    if need_z64 {
        let z64_eocd_offset = cd_offset + cd_size;
        let mut z64 = [0u8; 56];
        z64[0..4].copy_from_slice(&ZIP64_EOCD_SIG.to_le_bytes());
        z64[4..12].copy_from_slice(&44u64.to_le_bytes());
        z64[12..14].copy_from_slice(&45u16.to_le_bytes());
        z64[14..16].copy_from_slice(&45u16.to_le_bytes());
        z64[24..32].copy_from_slice(&count.to_le_bytes());
        z64[32..40].copy_from_slice(&count.to_le_bytes());
        z64[40..48].copy_from_slice(&cd_size.to_le_bytes());
        z64[48..56].copy_from_slice(&cd_offset.to_le_bytes());
        w.write_all(&z64)?;

        let mut loc = [0u8; 20];
        loc[0..4].copy_from_slice(&ZIP64_LOC_SIG.to_le_bytes());
        loc[8..16].copy_from_slice(&z64_eocd_offset.to_le_bytes());
        loc[16..20].copy_from_slice(&1u32.to_le_bytes());
        w.write_all(&loc)?;
    }

    let mut eocd = [0u8; 22];
    eocd[0..4].copy_from_slice(&EOCD_SIG.to_le_bytes());
    let c16 = if count >= u16::MAX as u64 {
        u16::MAX
    } else {
        count as u16
    };
    let s32 = if cd_size >= u32::MAX as u64 {
        u32::MAX
    } else {
        cd_size as u32
    };
    let o32 = if cd_offset >= u32::MAX as u64 {
        u32::MAX
    } else {
        cd_offset as u32
    };
    eocd[8..10].copy_from_slice(&c16.to_le_bytes());
    eocd[10..12].copy_from_slice(&c16.to_le_bytes());
    eocd[12..16].copy_from_slice(&s32.to_le_bytes());
    eocd[16..20].copy_from_slice(&o32.to_le_bytes());
    w.write_all(&eocd)?;
    Ok(())
}

fn parse_central_directory(reader: &PositionalRead) -> Result<Vec<ZipCdEntry>> {
    let file_len = reader.len();
    if file_len < 22 {
        return Err(FastArcError::InvalidArchive(
            "file too small for ZIP EOCD".to_owned(),
        ));
    }
    let search_len = file_len.min(22 + 65535) as usize;
    let tail_offset = file_len - search_len as u64;
    let tail = reader.read_vec_at(tail_offset, search_len)?;

    let eocd_rel = (0..=tail.len().saturating_sub(22))
        .rev()
        .find(|&i| read_u32(&tail, i) == EOCD_SIG)
        .ok_or_else(|| FastArcError::InvalidArchive("ZIP EOCD record not found".to_owned()))?;
    let eocd = &tail[eocd_rel..];
    let eocd_abs = tail_offset + eocd_rel as u64;

    let mut total_entries = read_u16(eocd, 10) as u64;
    let mut cd_size = read_u32(eocd, 12) as u64;
    let mut cd_offset = read_u32(eocd, 16) as u64;

    // Check ZIP64 Locator immediately before EOCD.
    if (total_entries == u16::MAX as u64
        || cd_size == u32::MAX as u64
        || cd_offset == u32::MAX as u64)
        && eocd_abs >= 20
    {
        let loc = reader.read_vec_at(eocd_abs - 20, 20)?;
        if read_u32(&loc, 0) == ZIP64_LOC_SIG {
            let z64_off = read_u64(&loc, 8);
            let z64 = reader.read_vec_at(z64_off, 56)?;
            if read_u32(&z64, 0) == ZIP64_EOCD_SIG {
                total_entries = read_u64(&z64, 32);
                cd_size = read_u64(&z64, 40);
                cd_offset = read_u64(&z64, 48);
            }
        }
    }

    let cd_buf = reader.read_vec_at(cd_offset, cd_size as usize)?;
    let mut entries = Vec::with_capacity(total_entries.min(1_000_000) as usize);
    let mut pos = 0usize;

    while pos + 46 <= cd_buf.len() {
        if read_u32(&cd_buf, pos) != CDH_SIG {
            break;
        }
        let flags = read_u16(&cd_buf, pos + 8);
        let method = read_u16(&cd_buf, pos + 10);
        let dos_time = read_u16(&cd_buf, pos + 12);
        let dos_date = read_u16(&cd_buf, pos + 14);
        let crc32 = read_u32(&cd_buf, pos + 16);
        let mut comp_size = read_u32(&cd_buf, pos + 20) as u64;
        let mut uncomp_size = read_u32(&cd_buf, pos + 24) as u64;
        let name_len = read_u16(&cd_buf, pos + 28) as usize;
        let extra_len = read_u16(&cd_buf, pos + 30) as usize;
        let comment_len = read_u16(&cd_buf, pos + 32) as usize;
        let external_attr = read_u32(&cd_buf, pos + 38);
        let mut lfh_offset = read_u32(&cd_buf, pos + 42) as u64;

        let name_start = pos + 46;
        let extra_start = name_start + name_len;
        let next_pos = extra_start + extra_len + comment_len;
        if next_pos > cd_buf.len() {
            return Err(FastArcError::InvalidArchive(
                "truncated ZIP central directory".to_owned(),
            ));
        }
        let name = decode_zip_name(&cd_buf[name_start..extra_start], (flags & FLAG_UTF8) != 0);
        let extra = &cd_buf[extra_start..extra_start + extra_len];

        let mut unix_mtime = None;
        let mut aes_info = None;
        let mut epos = 0usize;
        while epos + 4 <= extra.len() {
            let tag = read_u16(extra, epos);
            let sz = read_u16(extra, epos + 2) as usize;
            if epos + 4 + sz > extra.len() {
                break;
            }
            let data = &extra[epos + 4..epos + 4 + sz];
            if tag == EXTRA_ZIP64 {
                let mut zpos = 0usize;
                if uncomp_size == u32::MAX as u64 && zpos + 8 <= data.len() {
                    uncomp_size = read_u64(data, zpos);
                    zpos += 8;
                }
                if comp_size == u32::MAX as u64 && zpos + 8 <= data.len() {
                    comp_size = read_u64(data, zpos);
                    zpos += 8;
                }
                if lfh_offset == u32::MAX as u64 && zpos + 8 <= data.len() {
                    lfh_offset = read_u64(data, zpos);
                }
            } else if tag == EXTRA_EXT_TIME
                && !data.is_empty()
                && (data[0] & 1) != 0
                && data.len() >= 5
            {
                unix_mtime = Some(read_i32(data, 1) as i64);
            } else if tag == EXTRA_WINZIP_AES {
                aes_info = parse_winzip_aes_extra(data);
            }
            epos += 4 + sz;
        }

        let is_dir = name.ends_with('/') || name.ends_with('\\');
        if (flags & FLAG_DATA_DESC) != 0 && comp_size == 0 && uncomp_size == 0 && !is_dir {
            // Keep CD values; valid writers still record sizes in CD even with data descriptor.
        }
        entries.push(ZipCdEntry {
            name,
            is_dir,
            flags,
            method,
            crc32,
            compressed_size: comp_size,
            uncompressed_size: uncomp_size,
            local_header_offset: lfh_offset,
            dos_time,
            dos_date,
            unix_mtime: unix_mtime.or_else(|| dos_to_unix(dos_time, dos_date)),
            external_attr,
            aes_info,
        });
        pos = next_pos;
    }
    Ok(entries)
}

fn parse_winzip_aes_extra(data: &[u8]) -> Option<WinZipAesInfo> {
    if data.len() != 7 || data[2] != WINZIP_VENDOR_ID[0] || data[3] != WINZIP_VENDOR_ID[1] {
        return None;
    }
    let vendor_version = read_u16(data, 0);
    if vendor_version != 1 && vendor_version != 2 {
        return None;
    }
    Some(WinZipAesInfo {
        vendor_version,
        strength: data[4],
        actual_method: read_u16(data, 5),
    })
}

fn push_winzip_aes_extra(extra: &mut Vec<u8>, aes: WinZipAesInfo) {
    extra.extend_from_slice(&EXTRA_WINZIP_AES.to_le_bytes());
    extra.extend_from_slice(&7u16.to_le_bytes());
    extra.extend_from_slice(&aes.vendor_version.to_le_bytes());
    extra.extend_from_slice(&WINZIP_VENDOR_ID);
    extra.push(aes.strength);
    extra.extend_from_slice(&aes.actual_method.to_le_bytes());
}

#[inline]
fn read_u16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

#[inline]
fn read_u32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

#[inline]
fn read_i32(b: &[u8], i: usize) -> i32 {
    i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

#[inline]
fn read_u64(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes([
        b[i],
        b[i + 1],
        b[i + 2],
        b[i + 3],
        b[i + 4],
        b[i + 5],
        b[i + 6],
        b[i + 7],
    ])
}

/// Convert Unix epoch seconds to MS-DOS (time, date) packed fields.
fn unix_to_dos(secs: i64) -> (u16, u16) {
    if secs <= 315_532_800 {
        return (0, (1 << 5) | 1); // 1980-01-01 00:00:00
    }
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hour = (rem / 3600) as u16;
    let min = ((rem % 3600) / 60) as u16;
    let sec = ((rem % 60) / 2) as u16;
    let (y, m, d) = civil_from_days(days);
    let dy = (y - 1980).clamp(0, 127) as u16;
    let dos_time = (hour << 11) | (min << 5) | sec;
    let dos_date = (dy << 9) | ((m as u16) << 5) | (d as u16);
    (dos_time, dos_date)
}

fn dos_to_unix(dos_time: u16, dos_date: u16) -> Option<i64> {
    let year = 1980 + ((dos_date >> 9) & 0x7F) as i64;
    let month = ((dos_date >> 5) & 0x0F) as i64;
    let day = (dos_date & 0x1F) as i64;
    if month == 0 || day == 0 {
        return None;
    }
    let hour = ((dos_time >> 11) & 0x1F) as i64;
    let min = ((dos_time >> 5) & 0x3F) as i64;
    let sec = ((dos_time & 0x1F) * 2) as i64;
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + min * 60 + sec)
}

/// Howard Hinnant's civil calendar algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Read up to `max_bytes` of a single entry directly via positional read (no full extraction).
pub fn read_zip_entry_preview(
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
    creds: Option<&DecryptCredentials>,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let reader = PositionalRead::open(archive_path)?;
    let cd = parse_central_directory(&reader)?;
    let entry = cd
        .iter()
        .find(|e| e.name.replace('\\', "/") == target)
        .ok_or_else(|| FastArcError::InvalidArchive(format!("entry not found: '{entry_path}'")))?;
    if entry.is_dir || entry.uncompressed_size == 0 || max_bytes == 0 {
        return Ok(Vec::new());
    }
    if (entry.flags & FLAG_ENCRYPTED) == 0 && entry.method == 0 {
        let lfh = reader.read_vec_at(entry.local_header_offset, 30)?;
        if read_u32(&lfh, 0) != LFH_SIG {
            return Err(FastArcError::InvalidArchive(format!(
                "bad local header signature for '{}'",
                entry.name
            )));
        }
        let name_len = read_u16(&lfh, 26) as u64;
        let extra_len = read_u16(&lfh, 28) as u64;
        let data_offset = entry.local_header_offset + 30 + name_len + extra_len;
        let len = entry.compressed_size.min(max_bytes as u64) as usize;
        return reader.read_vec_at(data_offset, len);
    }

    let (raw_payload, aes_info) = read_entry_payload(&reader, entry)?;
    let (codec_id, _verify_crc, comp_bytes) =
        prepare_entry_bytes(entry, raw_payload, aes_info, creds, false)?;
    if codec_id == CodecId::Store {
        let mut out = comp_bytes;
        out.truncate(max_bytes);
        return Ok(out);
    }

    // Stream truncated preview for Deflate/Zstd to avoid allocating huge buffers.
    let mut out = Vec::with_capacity(max_bytes.min(entry.uncompressed_size as usize));
    match codec_id {
        CodecId::Deflate => {
            let dec = flate2::bufread::DeflateDecoder::new(comp_bytes.as_slice());
            dec.take(max_bytes as u64).read_to_end(&mut out)?;
        }
        CodecId::Zstd => {
            let dec = zstd::stream::Decoder::new(comp_bytes.as_slice())
                .map_err(|e| FastArcError::CodecError(format!("zstd preview error: {e}")))?;
            dec.take(max_bytes as u64).read_to_end(&mut out)?;
        }
        _ => {
            let mut full = codec::decompress_block(
                codec_id,
                &comp_bytes,
                usize::try_from(entry.uncompressed_size).ok(),
                None,
            )?;
            full.truncate(max_bytes);
            out = full;
        }
    }
    Ok(out)
}

/// Unused helper guard: ensure `Read` stays in scope if needed in future streaming mode.
#[allow(dead_code)]
fn _assert_read<R: Read>(_r: R) {}
