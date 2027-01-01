//! `.mpch` — MetaPouch 4KB-aligned, BLAKE3-verified, optionally AEAD-encrypted
//! adaptive solid/chunked parallel container.
//!
//! Layout:
//! - `[0..4096]`  4KB Header (`MPCH0001`, version 1, flags, counts, TOC pointer & BLAKE3,
//!   header BLAKE3 at `[88..120]`, optional crypto params at `[120..208]`).
//! - Blocks: each aligned to 4096 bytes when `FLAG_ALIGN_4K` is set; independent codec
//!   (Zstd / LZ4 / Brotli / auto-Store fallback) + 32-byte BLAKE3 digest + optional AEAD tag.
//! - Zstd-compressed binary TOC (optionally AEAD-encrypted).
//! - Trailing 64-byte EOF Footer (`MPCHEND1`, `toc_offset`, `toc_stored_len`, `header_blake3[..8]`).

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rayon::prelude::*;

use crate::codec;
use crate::crypto::{self, MPCH_CRYPTO_HEADER_LEN, MpchAead, MpchCryptoParams, MpchKeys};
use crate::error::{FastArcError, Result};
use crate::io_util::{
    DirCache, PositionalRead, adaptive_small_file_threads, build_filter_set,
    collect_inputs_with_rules, is_likely_incompressible, matches_filter, run_in_pool,
    sanitize_archive_path, set_handle_mtime, write_file_with_mtime,
};
use crate::types::{
    ArchiveInfo, CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EntryMeta,
    ExtractOptions, FormatId, OperationStats, ProgressEvent, ProgressSink,
};

pub const MPCH_MAGIC: &[u8; 8] = b"MPCH0001";
pub const MPCH_FOOTER_MAGIC: &[u8; 8] = b"MPCHEND1";
pub const MPCH_VERSION: u32 = 1;
pub const MPCH_HEADER_SIZE: usize = 4096;
pub const MPCH_FOOTER_SIZE: usize = 64;
pub const FLAG_ALIGN_4K: u32 = 1 << 0;
pub const FLAG_ENCRYPTED: u32 = 1 << 1;
pub const FLAG_KEYFILE_USED: u32 = 1 << 2;
pub const FLAG_RAW_LZ4: u32 = 1 << 3;

const HEADER_BLAKE3_OFFSET: usize = 88;
const CRYPTO_HEADER_OFFSET: usize = 120;
const HEADER_HASH_END: usize = 256;
const SOLID_FILE_THRESHOLD: u64 = 512 * 1024;
const SMALL_INCOMPRESSIBLE_THRESHOLD: u64 = 64 * 1024;
const WRITE_BUF_SIZE: usize = 1024 * 1024;
const MULTI_SPAN_WRITE_BUF_SIZE: usize = 512 * 1024;
const MAX_TOC_RAW_LEN: usize = 256 * 1024 * 1024;
const ZERO_PAD: [u8; 4096] = [0u8; 4096];

#[derive(Debug, Clone)]
struct BlockDesc {
    offset: u64,
    compressed_len: u64,
    uncompressed_len: u64,
    codec: CodecId,
    blake3: [u8; 32],
}

#[derive(Debug, Clone)]
struct EntrySpan {
    block_idx: u32,
    offset_in_block: u64,
    len: u64,
}

#[derive(Debug, Clone)]
struct MpchEntry {
    path: String,
    is_dir: bool,
    uncompressed_size: u64,
    modified_unix_secs: i64,
    blake3: [u8; 32],
    spans: Vec<EntrySpan>,
}

struct MpchHeader {
    flags: u32,
    entry_count: u64,
    block_count: u64,
    toc_offset: u64,
    toc_comp_len: usize,
    toc_raw_len: usize,
    toc_blake3: [u8; 32],
    header_blake3: [u8; 32],
    crypto: Option<MpchCryptoParams>,
}

struct MpchToc {
    flags: u32,
    blocks: Vec<BlockDesc>,
    entries: Vec<MpchEntry>,
}

struct RawBlockJob {
    data: Vec<u8>,
    skip_compress: bool,
}

type CompressedBlock = (u32, Vec<u8>, CodecId, u64, [u8; 32]);

struct MpchCryptoContext {
    params: MpchCryptoParams,
    keys: MpchKeys,
    block_aead: MpchAead,
}

struct BatchEncodeCfg<'a> {
    threads: usize,
    requested_codec: CodecId,
    level: Option<i32>,
    zstd_dict: Option<&'a [u8]>,
    align_4k: bool,
    total_in_est: u64,
    crypto_ctx: Option<&'a MpchCryptoContext>,
    progress: &'a dyn ProgressSink,
    cancel: &'a CancelToken,
}

fn flush_compress_batch(
    batch: &mut Vec<(u32, RawBlockJob)>,
    cfg: &BatchEncodeCfg<'_>,
    writer: &mut BufWriter<File>,
    cursor: &mut u64,
    block_descs: &mut Vec<BlockDesc>,
    done_blocks: &AtomicU64,
    bytes_done: &AtomicU64,
) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let jobs = std::mem::take(batch);
    let compressed_blocks: Vec<CompressedBlock> = run_in_pool(cfg.threads, || {
        jobs.into_par_iter()
            .map(|(block_idx, job)| -> Result<CompressedBlock> {
                if cfg.cancel.is_cancelled() {
                    return Err(FastArcError::Cancelled);
                }
                let raw_len = job.data.len() as u64;
                let digest = *blake3::hash(&job.data).as_bytes();
                let (mut payload, used_codec) =
                    if job.skip_compress || cfg.requested_codec == CodecId::Store {
                        (job.data, CodecId::Store)
                    } else {
                        let comp = if cfg.requested_codec == CodecId::Lz4 {
                            codec::lz4_codec::compress_raw_block(&job.data)
                        } else {
                            codec::compress_block(
                                cfg.requested_codec,
                                &job.data,
                                cfg.level,
                                1,
                                cfg.zstd_dict,
                            )?
                        };
                        if comp.len() < job.data.len() {
                            (comp, cfg.requested_codec)
                        } else {
                            (job.data, CodecId::Store)
                        }
                    };
                if let Some(ctx) = cfg.crypto_ctx {
                    let aad = block_idx.to_le_bytes();
                    payload = ctx.block_aead.encrypt(
                        &ctx.params.nonce_prefix,
                        crypto::MPCH_DOMAIN_BLOCK,
                        block_idx as u64,
                        &aad,
                        &payload,
                    )?;
                }
                let bd = bytes_done.fetch_add(raw_len, Ordering::Relaxed) + raw_len;
                let b = done_blocks.fetch_add(1, Ordering::Relaxed) + 1;
                if b.is_multiple_of(16) {
                    cfg.progress.on_progress(&ProgressEvent {
                        files_done: b,
                        files_total: None,
                        bytes_done: bd,
                        bytes_total: Some(cfg.total_in_est),
                        current_entry: format!("block #{b}"),
                    });
                }
                Ok((block_idx, payload, used_codec, raw_len, digest))
            })
            .collect::<Result<Vec<CompressedBlock>>>()
    })??;

    for (block_idx, payload, used_codec, raw_len, digest) in compressed_blocks {
        if block_idx as usize != block_descs.len() {
            return Err(FastArcError::InvalidArchive(format!(
                "MPCH internal block index mismatch: expected {}, got {block_idx}",
                block_descs.len()
            )));
        }
        if cfg.align_4k {
            let pad = align_padding(*cursor, 4096);
            if pad > 0 {
                writer.write_all(&ZERO_PAD[..pad])?;
                *cursor += pad as u64;
            }
        }
        let comp_len = payload.len() as u64;
        writer.write_all(&payload)?;
        block_descs.push(BlockDesc {
            offset: *cursor,
            compressed_len: comp_len,
            uncompressed_len: raw_len,
            codec: used_codec,
            blake3: digest,
        });
        *cursor += comp_len;
    }
    Ok(())
}

/// Compress inputs into a `.mpch` container with adaptive solid bundling for tiny files,
/// bounded-RAM streaming parallel chunking for large files, and optional AEAD encryption.
pub fn compress_mpch(
    inputs: &[PathBuf],
    output: &Path,
    opts: &CompressOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let crypto_ctx = prepare_encrypt_context(opts)?;
    let items = collect_inputs_with_rules(
        inputs,
        opts.clean_preset,
        opts.respect_gitignore,
        &opts.custom_excludes,
    )?;
    let requested_codec = opts.codec.unwrap_or(CodecId::Zstd);
    let chunk_size = opts.resolved_chunk_size();
    let solid_threshold = (chunk_size as u64 / 2).max(SOLID_FILE_THRESHOLD);
    let align_4k = opts.align_4k;
    let mut flags = if align_4k { FLAG_ALIGN_4K } else { 0 };
    if requested_codec == CodecId::Lz4 {
        flags |= FLAG_RAW_LZ4;
    }
    if let Some(ctx) = crypto_ctx.as_ref() {
        flags |= FLAG_ENCRYPTED;
        if ctx.params.keyfile_used {
            flags |= FLAG_KEYFILE_USED;
        }
    }
    let threads = opts.resolved_threads();
    let total_in_est: u64 = items.iter().filter(|i| !i.is_dir).map(|i| i.size).sum();

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    // Write 4KB placeholder header upfront so blocks can stream out in bounded batches.
    let mut writer = BufWriter::with_capacity(WRITE_BUF_SIZE, File::create(output)?);
    writer.write_all(&ZERO_PAD)?;
    let mut cursor = MPCH_HEADER_SIZE as u64;

    let batch_limit = (threads * 2).clamp(8, 32);
    let mut batch: Vec<(u32, RawBlockJob)> = Vec::with_capacity(batch_limit);
    let mut block_descs: Vec<BlockDesc> = Vec::new();
    let mut next_block_idx = 0u32;
    let mut entries: Vec<MpchEntry> = Vec::with_capacity(items.len());
    let mut current_solid: Vec<u8> = Vec::new();
    let mut current_solid_idx: Option<u32> = None;
    let mut total_in = 0u64;
    let done_blocks = AtomicU64::new(0);
    let bytes_done = AtomicU64::new(0);
    let cfg = BatchEncodeCfg {
        threads,
        requested_codec,
        level: opts.level,
        zstd_dict: opts.zstd_dict.as_deref(),
        align_4k,
        total_in_est,
        crypto_ctx: crypto_ctx.as_ref(),
        progress,
        cancel,
    };

    let flush_solid = |current_solid: &mut Vec<u8>,
                       current_solid_idx: &mut Option<u32>,
                       batch: &mut Vec<(u32, RawBlockJob)>| {
        if let Some(solid_idx) = current_solid_idx.take()
            && !current_solid.is_empty()
        {
            batch.push((
                solid_idx,
                RawBlockJob {
                    data: std::mem::take(current_solid),
                    skip_compress: false,
                },
            ));
        }
    };

    for item in &items {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        if item.is_dir {
            entries.push(MpchEntry {
                path: item.entry_name.clone(),
                is_dir: true,
                uncompressed_size: 0,
                modified_unix_secs: item.modified_unix_secs,
                blake3: [0u8; 32],
                spans: Vec::new(),
            });
            continue;
        }

        if item.size >= solid_threshold {
            flush_solid(&mut current_solid, &mut current_solid_idx, &mut batch);
            if batch.len() >= batch_limit {
                flush_compress_batch(
                    &mut batch,
                    &cfg,
                    &mut writer,
                    &mut cursor,
                    &mut block_descs,
                    &done_blocks,
                    &bytes_done,
                )?;
            }

            let mut file = File::open(&item.abs_path)?;
            let mut spans = Vec::new();
            let mut file_bytes = 0u64;
            let mut first_chunk = true;
            let mut file_skip = false;
            loop {
                if cancel.is_cancelled() {
                    return Err(FastArcError::Cancelled);
                }
                let remaining = item.size.saturating_sub(file_bytes);
                let mut buf = Vec::with_capacity(chunk_size.min(remaining as usize));
                let n = Read::by_ref(&mut file)
                    .take(chunk_size as u64)
                    .read_to_end(&mut buf)?;
                if n == 0 {
                    break;
                }
                file_bytes += n as u64;
                total_in += n as u64;
                if first_chunk {
                    first_chunk = false;
                    file_skip =
                        opts.skip_incompressible && is_likely_incompressible(&item.abs_path, &buf);
                }
                let b_idx = next_block_idx;
                next_block_idx += 1;
                batch.push((
                    b_idx,
                    RawBlockJob {
                        data: buf,
                        skip_compress: file_skip,
                    },
                ));
                spans.push(EntrySpan {
                    block_idx: b_idx,
                    offset_in_block: 0,
                    len: n as u64,
                });
                if batch.len() >= batch_limit {
                    flush_compress_batch(
                        &mut batch,
                        &cfg,
                        &mut writer,
                        &mut cursor,
                        &mut block_descs,
                        &done_blocks,
                        &bytes_done,
                    )?;
                }
            }
            let entry_blake3 = if file_bytes == 0 {
                *blake3::hash(&[]).as_bytes()
            } else {
                [0u8; 32]
            };
            entries.push(MpchEntry {
                path: item.entry_name.clone(),
                is_dir: false,
                uncompressed_size: file_bytes,
                modified_unix_secs: item.modified_unix_secs,
                blake3: entry_blake3,
                spans,
            });
            continue;
        }

        let data = fs::read(&item.abs_path)?;
        let file_len = data.len() as u64;
        total_in += file_len;

        if file_len == 0 {
            let hash = *blake3::hash(&[]).as_bytes();
            entries.push(MpchEntry {
                path: item.entry_name.clone(),
                is_dir: false,
                uncompressed_size: 0,
                modified_unix_secs: item.modified_unix_secs,
                blake3: hash,
                spans: Vec::new(),
            });
            continue;
        }

        let skip_small = opts.skip_incompressible
            && file_len >= SMALL_INCOMPRESSIBLE_THRESHOLD
            && is_likely_incompressible(&item.abs_path, &data);

        if file_len < solid_threshold && !skip_small {
            // Solid-packed tiny files skip per-file hashing on the main thread;
            // the enclosing block's BLAKE3 digest protects all bundled slices.
            if current_solid_idx.is_some() && current_solid.len() + data.len() > chunk_size {
                flush_solid(&mut current_solid, &mut current_solid_idx, &mut batch);
                if batch.len() >= batch_limit {
                    flush_compress_batch(
                        &mut batch,
                        &cfg,
                        &mut writer,
                        &mut cursor,
                        &mut block_descs,
                        &done_blocks,
                        &bytes_done,
                    )?;
                }
            }
            let b_idx = match current_solid_idx {
                Some(idx) => idx,
                None => {
                    let idx = next_block_idx;
                    next_block_idx += 1;
                    current_solid_idx = Some(idx);
                    idx
                }
            };
            let off = current_solid.len() as u64;
            current_solid.extend_from_slice(&data);
            entries.push(MpchEntry {
                path: item.entry_name.clone(),
                is_dir: false,
                uncompressed_size: file_len,
                modified_unix_secs: item.modified_unix_secs,
                blake3: [0u8; 32],
                spans: vec![EntrySpan {
                    block_idx: b_idx,
                    offset_in_block: off,
                    len: file_len,
                }],
            });
        } else if skip_small {
            // Standalone incompressible small file so it does not pollute compressible solid blocks.
            flush_solid(&mut current_solid, &mut current_solid_idx, &mut batch);
            let b_idx = next_block_idx;
            next_block_idx += 1;
            batch.push((
                b_idx,
                RawBlockJob {
                    data,
                    skip_compress: true,
                },
            ));
            entries.push(MpchEntry {
                path: item.entry_name.clone(),
                is_dir: false,
                uncompressed_size: file_len,
                modified_unix_secs: item.modified_unix_secs,
                blake3: [0u8; 32],
                spans: vec![EntrySpan {
                    block_idx: b_idx,
                    offset_in_block: 0,
                    len: file_len,
                }],
            });
            if batch.len() >= batch_limit {
                flush_compress_batch(
                    &mut batch,
                    &cfg,
                    &mut writer,
                    &mut cursor,
                    &mut block_descs,
                    &done_blocks,
                    &bytes_done,
                )?;
            }
        } else {
            // Defensive fallback if a file grew past solid_threshold after collect_inputs.
            flush_solid(&mut current_solid, &mut current_solid_idx, &mut batch);
            let file_skip =
                opts.skip_incompressible && is_likely_incompressible(&item.abs_path, &data);
            let mut spans = Vec::new();
            for chunk in data.chunks(chunk_size) {
                let b_idx = next_block_idx;
                next_block_idx += 1;
                batch.push((
                    b_idx,
                    RawBlockJob {
                        data: chunk.to_vec(),
                        skip_compress: file_skip,
                    },
                ));
                spans.push(EntrySpan {
                    block_idx: b_idx,
                    offset_in_block: 0,
                    len: chunk.len() as u64,
                });
                if batch.len() >= batch_limit {
                    flush_compress_batch(
                        &mut batch,
                        &cfg,
                        &mut writer,
                        &mut cursor,
                        &mut block_descs,
                        &done_blocks,
                        &bytes_done,
                    )?;
                }
            }
            entries.push(MpchEntry {
                path: item.entry_name.clone(),
                is_dir: false,
                uncompressed_size: file_len,
                modified_unix_secs: item.modified_unix_secs,
                blake3: [0u8; 32],
                spans,
            });
        }
    }

    flush_solid(&mut current_solid, &mut current_solid_idx, &mut batch);
    flush_compress_batch(
        &mut batch,
        &cfg,
        &mut writer,
        &mut cursor,
        &mut block_descs,
        &done_blocks,
        &bytes_done,
    )?;

    let total_blocks = block_descs.len() as u64;
    if total_blocks > 0 {
        progress.on_progress(&ProgressEvent {
            files_done: total_blocks,
            files_total: Some(total_blocks),
            bytes_done: total_in,
            bytes_total: Some(total_in),
            current_entry: format!("block #{total_blocks}"),
        });
    }

    if align_4k {
        let pad = align_padding(cursor, 4096);
        if pad > 0 {
            writer.write_all(&ZERO_PAD[..pad])?;
            cursor += pad as u64;
        }
    }

    let toc_raw = serialize_toc(&block_descs, &entries);
    let toc_blake3 = *blake3::hash(&toc_raw).as_bytes();
    let toc_comp = zstd::bulk::compress(&toc_raw, 3)
        .map_err(|e| FastArcError::CodecError(format!("mpch toc compress error: {e}")))?;
    let toc_offset = cursor;
    let expected_toc_stored_len = toc_comp.len()
        + if crypto_ctx.is_some() {
            crypto::MPCH_AEAD_TAG_LEN
        } else {
            0
        };

    let mut hdr = vec![0u8; MPCH_HEADER_SIZE];
    hdr[0..8].copy_from_slice(MPCH_MAGIC);
    hdr[8..12].copy_from_slice(&MPCH_VERSION.to_le_bytes());
    hdr[12..16].copy_from_slice(&flags.to_le_bytes());
    hdr[16..24].copy_from_slice(&(entries.len() as u64).to_le_bytes());
    hdr[24..32].copy_from_slice(&(block_descs.len() as u64).to_le_bytes());
    hdr[32..40].copy_from_slice(&toc_offset.to_le_bytes());
    hdr[40..48].copy_from_slice(&(expected_toc_stored_len as u64).to_le_bytes());
    hdr[48..56].copy_from_slice(&(toc_raw.len() as u64).to_le_bytes());
    hdr[56..88].copy_from_slice(&toc_blake3);
    if let Some(ctx) = crypto_ctx.as_ref() {
        write_crypto_header(
            &mut hdr[CRYPTO_HEADER_OFFSET..CRYPTO_HEADER_OFFSET + MPCH_CRYPTO_HEADER_LEN],
            &ctx.params,
        );
    }
    let header_blake3 = compute_header_blake3(&hdr);
    hdr[HEADER_BLAKE3_OFFSET..CRYPTO_HEADER_OFFSET].copy_from_slice(&header_blake3);

    let toc_stored = if let Some(ctx) = crypto_ctx.as_ref() {
        let toc_aad = build_toc_aad(toc_offset, &header_blake3);
        crypto::encrypt_mpch_aead(
            ctx.params.cipher,
            &ctx.keys.toc_key,
            &ctx.params.nonce_prefix,
            crypto::MPCH_DOMAIN_TOC,
            0,
            &toc_aad,
            &toc_comp,
        )?
    } else {
        toc_comp
    };
    if toc_stored.len() != expected_toc_stored_len {
        return Err(FastArcError::CryptoError(format!(
            "unexpected MPCH TOC length: expected {expected_toc_stored_len}, got {}",
            toc_stored.len()
        )));
    }
    writer.write_all(&toc_stored)?;

    let mut footer = [0u8; MPCH_FOOTER_SIZE];
    footer[0..8].copy_from_slice(MPCH_FOOTER_MAGIC);
    footer[8..16].copy_from_slice(&toc_offset.to_le_bytes());
    footer[16..24].copy_from_slice(&(toc_stored.len() as u64).to_le_bytes());
    footer[24..32].copy_from_slice(&header_blake3[..8]);
    writer.write_all(&footer)?;
    writer.flush()?;
    drop(writer);

    let mut patch_file = fs::OpenOptions::new().write(true).open(output)?;
    patch_file.seek(SeekFrom::Start(0))?;
    patch_file.write_all(&hdr)?;
    patch_file.flush()?;

    let bytes_out = fs::metadata(output)?.len();
    Ok(OperationStats::finish(
        FormatId::Mpch,
        items.len() as u64,
        total_in,
        bytes_out,
        started,
    ))
}

/// List entries in a `.mpch` container from its Zstd-compressed TOC.
pub fn list_mpch(
    archive_path: &Path,
    creds: Option<&DecryptCredentials>,
) -> Result<Vec<EntryMeta>> {
    let reader = PositionalRead::open(archive_path)?;
    let (toc, crypto_ctx) = read_toc(&reader, archive_path, creds)?;
    let is_encrypted = crypto_ctx.is_some();
    Ok(toc
        .entries
        .into_iter()
        .map(|e| {
            let codec = e
                .spans
                .first()
                .and_then(|s| toc.blocks.get(s.block_idx as usize))
                .map_or(CodecId::Store, |b| b.codec);
            let comp_est = if e.spans.len() == 1 {
                toc.blocks
                    .get(e.spans[0].block_idx as usize)
                    .map_or(0, |b| {
                        if b.uncompressed_len > 0 {
                            (e.uncompressed_size as u128 * b.compressed_len as u128
                                / b.uncompressed_len as u128) as u64
                        } else {
                            0
                        }
                    })
            } else {
                0
            };
            EntryMeta {
                path: e.path,
                is_dir: e.is_dir,
                uncompressed_size: e.uncompressed_size,
                compressed_size: comp_est,
                codec,
                modified_unix_secs: Some(e.modified_unix_secs),
                unix_mode: None,
                checksum_hex: if e.is_dir || e.blake3 == [0u8; 32] {
                    None
                } else {
                    Some(hex_short(&e.blake3))
                },
                encrypted: is_encrypted,
            }
        })
        .collect())
}

/// Return container metadata by inspecting header and footer without requiring credentials.
///
/// For unencrypted archives, the TOC is also read to populate codec breakdown and ratios.
pub fn info_mpch(archive_path: &Path) -> Result<ArchiveInfo> {
    let reader = PositionalRead::open(archive_path)?;
    let file_size = reader.len();
    let header = read_header(&reader)?;
    verify_footer(&reader, &header)?;

    if let Some(params) = header.crypto {
        return Ok(ArchiveInfo {
            format: FormatId::Mpch,
            file_size,
            entry_count: header.entry_count as usize,
            total_uncompressed: 0,
            total_compressed: 0,
            ratio_pct: 100.0,
            align_4k: (header.flags & FLAG_ALIGN_4K) != 0,
            seekable: true,
            block_count: Some(header.block_count),
            codec_counts: Vec::new(),
            encrypted: true,
            cipher: params.cipher,
        });
    }

    let (toc, _) = read_toc_from_header(&reader, &header, archive_path, None)?;
    let mut codec_map: HashMap<CodecId, usize> = HashMap::new();
    let mut total_uncompressed = 0u64;
    let mut total_compressed = 0u64;
    for b in &toc.blocks {
        *codec_map.entry(b.codec).or_insert(0) += 1;
        total_uncompressed += b.uncompressed_len;
        total_compressed += b.compressed_len;
    }
    let ratio_pct =
        crate::types::compute_archive_ratio_pct(total_uncompressed, total_compressed, file_size);
    let mut codec_counts: Vec<(CodecId, usize)> = codec_map.into_iter().collect();
    codec_counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    Ok(ArchiveInfo {
        format: FormatId::Mpch,
        file_size,
        entry_count: toc.entries.len(),
        total_uncompressed,
        total_compressed,
        ratio_pct,
        align_4k: (toc.flags & FLAG_ALIGN_4K) != 0,
        seekable: true,
        block_count: Some(toc.blocks.len() as u64),
        codec_counts,
        encrypted: false,
        cipher: CipherId::None,
    })
}

/// Extract `.mpch` entries in parallel — reading ONLY the blocks required for filtered entries.
pub fn extract_mpch(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let reader = PositionalRead::open(archive_path)?;
    let archive_size = reader.len();
    let archive_label = archive_path.display().to_string();
    let (toc, crypto_ctx) = read_toc(&reader, archive_path, opts.credentials.as_ref())?;
    let filter_set = build_filter_set(opts.filter_entries.as_deref());

    let mut selected: Vec<(MpchEntry, PathBuf)> = Vec::new();
    let mut needed_blocks: HashSet<u32> = HashSet::new();
    for entry in toc.entries {
        if !matches_filter(&entry.path, filter_set.as_ref()) {
            continue;
        }
        let rel = sanitize_archive_path(&entry.path)?;
        if rel.as_os_str().is_empty() && !entry.is_dir {
            continue;
        }
        for sp in &entry.spans {
            needed_blocks.insert(sp.block_idx);
        }
        selected.push((entry, rel));
    }

    let dir_cache = DirCache::new();
    dir_cache.precreate_parents(out_dir, selected.iter().map(|(_, r)| r.as_path()))?;
    for (entry, rel) in &selected {
        if entry.is_dir && !rel.as_os_str().is_empty() {
            dir_cache.ensure_dir(&out_dir.join(rel))?;
        }
    }

    let threads = opts.resolved_threads();

    // Map each needed block -> list of (entry_index, span) so each block is read/decompressed ONCE.
    let mut block_targets: HashMap<u32, Vec<(usize, &EntrySpan)>> = HashMap::new();
    for (e_idx, (entry, _)) in selected.iter().enumerate() {
        if entry.is_dir {
            continue;
        }
        for sp in &entry.spans {
            block_targets
                .entry(sp.block_idx)
                .or_default()
                .push((e_idx, sp));
        }
    }

    // Fast path for single-span entries: decode block & write all contained files in parallel.
    let mut multi_span_set: HashSet<usize> = HashSet::new();
    let mut multi_span_vec: Vec<usize> = Vec::new();
    for (e_idx, (entry, _)) in selected.iter().enumerate() {
        if entry.spans.len() > 1 {
            multi_span_set.insert(e_idx);
            multi_span_vec.push(e_idx);
        }
    }

    let single_block_ids: Vec<u32> = needed_blocks
        .iter()
        .copied()
        .filter(|b| {
            block_targets
                .get(b)
                .is_some_and(|targets| targets.iter().all(|(ei, _)| !multi_span_set.contains(ei)))
        })
        .collect();

    let mut single_file_count = 0usize;
    let mut single_bytes = 0u64;
    for &b_idx in &single_block_ids {
        if let Some(targets) = block_targets.get(&b_idx) {
            for &(_, sp) in targets {
                single_file_count += 1;
                single_bytes += sp.len;
            }
        }
    }

    let files_done = AtomicU64::new(0);
    let bytes_out = AtomicU64::new(0);
    let verify = opts.verify_checksums;
    let overwrite = opts.overwrite;
    let crypto_ref = crypto_ctx.as_ref();

    if !single_block_ids.is_empty() {
        let small_threads = adaptive_small_file_threads(threads, single_file_count, single_bytes);
        run_in_pool(small_threads, || {
            single_block_ids
                .par_iter()
                .try_for_each(|&b_idx| -> Result<()> {
                    if cancel.is_cancelled() {
                        return Err(FastArcError::Cancelled);
                    }
                    let block = toc.blocks.get(b_idx as usize).ok_or_else(|| {
                        FastArcError::InvalidArchive("invalid MPCH block index".to_owned())
                    })?;
                    let raw_block = read_and_decode_block(
                        &reader,
                        block,
                        toc.flags,
                        verify,
                        b_idx,
                        crypto_ref,
                        &archive_label,
                    )?;
                    if let Some(targets) = block_targets.get(&b_idx) {
                        for &(e_idx, sp) in targets {
                            let (entry, rel) = &selected[e_idx];
                            let slice = slice_block(&raw_block, sp)?;
                            let dest = out_dir.join(rel);
                            if !overwrite && dest.exists() {
                                continue;
                            }
                            write_file_with_mtime(&dest, slice, Some(entry.modified_unix_secs))?;
                            bytes_out.fetch_add(sp.len, Ordering::Relaxed);
                            files_done.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Ok(())
                })
        })??;
    }

    // Extract zero-byte files.
    for (entry, rel) in &selected {
        if !entry.is_dir && entry.uncompressed_size == 0 {
            let dest = out_dir.join(rel);
            if overwrite || !dest.exists() {
                let f = File::create(&dest)?;
                set_handle_mtime(&f, entry.modified_unix_secs);
                files_done.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    // Extract multi-span (large) files: parallel across files when >= 2, bounded parallel batches
    // within a single large file otherwise.
    let finish_entry = |f: BufWriter<File>,
                        entry: &MpchEntry,
                        check_entry_hash: bool,
                        hasher: blake3::Hasher|
     -> Result<()> {
        let mut f = f;
        f.flush()?;
        if check_entry_hash {
            let digest = hasher.finalize();
            if *digest.as_bytes() != entry.blake3 {
                return Err(FastArcError::ChecksumMismatch {
                    entry: entry.path.clone(),
                    expected: hex_short(&entry.blake3),
                    actual: hex_short(digest.as_bytes()),
                });
            }
        }
        if let Ok(inner) = f.into_inner() {
            set_handle_mtime(&inner, entry.modified_unix_secs);
        }
        bytes_out.fetch_add(entry.uncompressed_size, Ordering::Relaxed);
        let fd = files_done.fetch_add(1, Ordering::Relaxed) + 1;
        progress.on_progress(&ProgressEvent {
            files_done: fd,
            files_total: Some(selected.len() as u64),
            bytes_done: bytes_out.load(Ordering::Relaxed),
            bytes_total: None,
            current_entry: entry.path.clone(),
        });
        Ok(())
    };

    let file_parallel_threshold = (threads / 2).max(2);
    if multi_span_vec.len() >= file_parallel_threshold {
        run_in_pool(threads, || {
            multi_span_vec
                .par_iter()
                .try_for_each(|&e_idx| -> Result<()> {
                    if cancel.is_cancelled() {
                        return Err(FastArcError::Cancelled);
                    }
                    let (entry, rel) = &selected[e_idx];
                    let dest = out_dir.join(rel);
                    if !overwrite && dest.exists() {
                        return Ok(());
                    }
                    let mut f =
                        BufWriter::with_capacity(MULTI_SPAN_WRITE_BUF_SIZE, File::create(&dest)?);
                    let check_entry_hash = verify && entry.blake3 != [0u8; 32];
                    let mut hasher = blake3::Hasher::new();
                    for sp in &entry.spans {
                        if cancel.is_cancelled() {
                            return Err(FastArcError::Cancelled);
                        }
                        let block = toc.blocks.get(sp.block_idx as usize).ok_or_else(|| {
                            FastArcError::InvalidArchive("invalid MPCH block index".to_owned())
                        })?;
                        let raw = read_and_decode_block(
                            &reader,
                            block,
                            toc.flags,
                            verify,
                            sp.block_idx,
                            crypto_ref,
                            &archive_label,
                        )?;
                        let slice = slice_block(&raw, sp)?;
                        if check_entry_hash {
                            hasher.update(slice);
                        }
                        f.write_all(slice)?;
                    }
                    finish_entry(f, entry, check_entry_hash, hasher)
                })
        })??;
    } else {
        let span_batch = threads.clamp(2, 16);
        for &e_idx in &multi_span_vec {
            if cancel.is_cancelled() {
                return Err(FastArcError::Cancelled);
            }
            let (entry, rel) = &selected[e_idx];
            let dest = out_dir.join(rel);
            if overwrite || !dest.exists() {
                let mut f = BufWriter::with_capacity(WRITE_BUF_SIZE, File::create(&dest)?);
                let check_entry_hash = verify && entry.blake3 != [0u8; 32];
                let mut hasher = blake3::Hasher::new();
                for span_chunk in entry.spans.chunks(span_batch) {
                    if cancel.is_cancelled() {
                        return Err(FastArcError::Cancelled);
                    }
                    let chunks: Vec<Vec<u8>> = run_in_pool(threads, || {
                        span_chunk
                            .par_iter()
                            .map(|sp| -> Result<Vec<u8>> {
                                if cancel.is_cancelled() {
                                    return Err(FastArcError::Cancelled);
                                }
                                let block =
                                    toc.blocks.get(sp.block_idx as usize).ok_or_else(|| {
                                        FastArcError::InvalidArchive(
                                            "invalid MPCH block index".to_owned(),
                                        )
                                    })?;
                                let raw = read_and_decode_block(
                                    &reader,
                                    block,
                                    toc.flags,
                                    verify,
                                    sp.block_idx,
                                    crypto_ref,
                                    &archive_label,
                                )?;
                                if sp.offset_in_block == 0 && sp.len == raw.len() as u64 {
                                    Ok(raw)
                                } else {
                                    Ok(slice_block(&raw, sp)?.to_vec())
                                }
                            })
                            .collect::<Result<Vec<Vec<u8>>>>()
                    })??;
                    for ch in chunks {
                        if check_entry_hash {
                            hasher.update(&ch);
                        }
                        f.write_all(&ch)?;
                    }
                }
                finish_entry(f, entry, check_entry_hash, hasher)?;
            }
        }
    }

    Ok(OperationStats::finish(
        FormatId::Mpch,
        files_done.load(Ordering::Relaxed),
        bytes_out.load(Ordering::Relaxed),
        archive_size,
        started,
    ))
}

/// Verify every block's AEAD tag (if encrypted) and BLAKE3 digest in parallel without writing to disk.
pub fn test_mpch(
    archive_path: &Path,
    threads: usize,
    creds: Option<&DecryptCredentials>,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let reader = PositionalRead::open(archive_path)?;
    let archive_size = reader.len();
    let archive_label = archive_path.display().to_string();
    let (toc, crypto_ctx) = read_toc(&reader, archive_path, creds)?;
    let total_blocks = toc.blocks.len() as u64;
    let bytes_acc = AtomicU64::new(0);
    let done_acc = AtomicU64::new(0);
    let crypto_ref = crypto_ctx.as_ref();

    run_in_pool(threads.max(1), || {
        toc.blocks
            .par_iter()
            .enumerate()
            .try_for_each(|(idx, block)| -> Result<()> {
                if cancel.is_cancelled() {
                    return Err(FastArcError::Cancelled);
                }
                let raw = read_and_decode_block(
                    &reader,
                    block,
                    toc.flags,
                    true,
                    idx as u32,
                    crypto_ref,
                    &archive_label,
                )?;
                let b = bytes_acc.fetch_add(raw.len() as u64, Ordering::Relaxed) + raw.len() as u64;
                let f = done_acc.fetch_add(1, Ordering::Relaxed) + 1;
                if f.is_multiple_of(16) || f == total_blocks {
                    progress.on_progress(&ProgressEvent {
                        files_done: f,
                        files_total: Some(total_blocks),
                        bytes_done: b,
                        bytes_total: None,
                        current_entry: format!("block #{idx}"),
                    });
                }
                Ok(())
            })
    })??;

    Ok(OperationStats::finish(
        FormatId::Mpch,
        toc.entries.len() as u64,
        bytes_acc.load(Ordering::Relaxed),
        archive_size,
        started,
    ))
}

/// Read up to `max_bytes` of a single `.mpch` entry by decoding only overlapping block(s).
pub fn read_mpch_entry_preview(
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
    creds: Option<&DecryptCredentials>,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let reader = PositionalRead::open(archive_path)?;
    let archive_label = archive_path.display().to_string();
    let (toc, crypto_ctx) = read_toc(&reader, archive_path, creds)?;
    let entry = toc
        .entries
        .iter()
        .find(|e| e.path.replace('\\', "/") == target)
        .ok_or_else(|| FastArcError::InvalidArchive(format!("entry not found: '{entry_path}'")))?;
    if entry.is_dir || entry.uncompressed_size == 0 || max_bytes == 0 {
        return Ok(Vec::new());
    }
    let crypto_ref = crypto_ctx.as_ref();
    let mut out = Vec::with_capacity(max_bytes.min(entry.uncompressed_size as usize));
    for sp in &entry.spans {
        if out.len() >= max_bytes {
            break;
        }
        let block = toc
            .blocks
            .get(sp.block_idx as usize)
            .ok_or_else(|| FastArcError::InvalidArchive("invalid MPCH block index".to_owned()))?;
        let raw_block = read_and_decode_block(
            &reader,
            block,
            toc.flags,
            false,
            sp.block_idx,
            crypto_ref,
            &archive_label,
        )?;
        let start = sp.offset_in_block as usize;
        let remain = max_bytes - out.len();
        let take = (sp.len as usize).min(remain);
        let end = start.saturating_add(take).min(raw_block.len());
        if start < end {
            out.extend_from_slice(&raw_block[start..end]);
        }
    }
    Ok(out)
}

fn prepare_encrypt_context(opts: &CompressOptions) -> Result<Option<MpchCryptoContext>> {
    let Some(enc) = opts.encryption.as_ref() else {
        return Ok(None);
    };
    if enc.cipher == CipherId::None {
        return Ok(None);
    }
    match enc.cipher {
        CipherId::Aes256Gcm | CipherId::XChaCha20Poly1305 => {}
        other => {
            return Err(FastArcError::UnsupportedCodec(format!(
                "cipher {other:?} is not supported for .mpch archives"
            )));
        }
    }
    let salt: [u8; 32] = crypto::random_bytes()?;
    let nonce_prefix: [u8; 24] = crypto::random_bytes()?;
    let params = MpchCryptoParams {
        cipher: enc.cipher,
        mem_kib: enc.argon2_mem_kib,
        time_cost: enc.argon2_time_cost,
        lanes: enc.argon2_lanes,
        salt,
        nonce_prefix,
        keyfile_used: enc.keyfile.is_some(),
    };
    let creds = DecryptCredentials {
        password: enc.password.clone(),
        keyfile: enc.keyfile.clone(),
    };
    let keys = crypto::derive_mpch_keys(&creds, &params)?;
    let block_aead = MpchAead::new(params.cipher, &keys.block_key)?;
    Ok(Some(MpchCryptoContext {
        params,
        keys,
        block_aead,
    }))
}

fn read_and_decode_block(
    reader: &PositionalRead,
    block: &BlockDesc,
    flags: u32,
    verify: bool,
    idx: u32,
    crypto_ctx: Option<&MpchCryptoContext>,
    archive_label: &str,
) -> Result<Vec<u8>> {
    let stored_len = usize::try_from(block.compressed_len)
        .map_err(|_| FastArcError::InvalidArchive(format!("mpch block {idx} length overflow")))?;
    let stored = reader.read_vec_at(block.offset, stored_len)?;
    let comp = if let Some(ctx) = crypto_ctx {
        let aad = idx.to_le_bytes();
        ctx.block_aead.decrypt(
            &ctx.params.nonce_prefix,
            crypto::MPCH_DOMAIN_BLOCK,
            idx as u64,
            &aad,
            &stored,
            archive_label,
        )?
    } else {
        stored
    };
    let expected_raw_len = usize::try_from(block.uncompressed_len)
        .map_err(|_| FastArcError::InvalidArchive(format!("mpch block {idx} size overflow")))?;
    let raw = if block.codec == CodecId::Store {
        comp
    } else if block.codec == CodecId::Lz4 && (flags & FLAG_RAW_LZ4) != 0 {
        codec::lz4_codec::decompress_raw_block(&comp, expected_raw_len)?
    } else {
        codec::decompress_block(block.codec, &comp, Some(expected_raw_len), None)?
    };
    if raw.len() as u64 != block.uncompressed_len {
        return Err(FastArcError::InvalidArchive(format!(
            "mpch block {idx} size mismatch: expected {}, got {}",
            block.uncompressed_len,
            raw.len()
        )));
    }
    if verify {
        let actual = *blake3::hash(&raw).as_bytes();
        if actual != block.blake3 {
            return Err(FastArcError::ChecksumMismatch {
                entry: format!("block #{idx}"),
                expected: hex_short(&block.blake3),
                actual: hex_short(&actual),
            });
        }
    }
    Ok(raw)
}

fn slice_block<'a>(raw_block: &'a [u8], sp: &EntrySpan) -> Result<&'a [u8]> {
    let start = usize::try_from(sp.offset_in_block)
        .map_err(|_| FastArcError::InvalidArchive("mpch span offset overflow".to_owned()))?;
    let len = usize::try_from(sp.len)
        .map_err(|_| FastArcError::InvalidArchive("mpch span length overflow".to_owned()))?;
    let end = start
        .checked_add(len)
        .ok_or_else(|| FastArcError::InvalidArchive("mpch span range overflow".to_owned()))?;
    raw_block
        .get(start..end)
        .ok_or_else(|| FastArcError::InvalidArchive("mpch span out of bounds".to_owned()))
}

fn serialize_toc(blocks: &[BlockDesc], entries: &[MpchEntry]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(blocks.len() * 64 + entries.len() * 96);
    buf.extend_from_slice(&(blocks.len() as u64).to_le_bytes());
    for b in blocks {
        buf.extend_from_slice(&b.offset.to_le_bytes());
        buf.extend_from_slice(&b.compressed_len.to_le_bytes());
        buf.extend_from_slice(&b.uncompressed_len.to_le_bytes());
        buf.push(b.codec.as_u8());
        buf.extend_from_slice(&b.blake3);
    }
    buf.extend_from_slice(&(entries.len() as u64).to_le_bytes());
    for e in entries {
        let pb = e.path.as_bytes();
        buf.extend_from_slice(&(pb.len() as u32).to_le_bytes());
        buf.extend_from_slice(pb);
        buf.push(u8::from(e.is_dir));
        buf.extend_from_slice(&e.uncompressed_size.to_le_bytes());
        buf.extend_from_slice(&e.modified_unix_secs.to_le_bytes());
        buf.extend_from_slice(&e.blake3);
        buf.extend_from_slice(&(e.spans.len() as u32).to_le_bytes());
        for sp in &e.spans {
            buf.extend_from_slice(&sp.block_idx.to_le_bytes());
            buf.extend_from_slice(&sp.offset_in_block.to_le_bytes());
            buf.extend_from_slice(&sp.len.to_le_bytes());
        }
    }
    buf
}

fn write_crypto_header(dst: &mut [u8], params: &MpchCryptoParams) {
    dst[0] = params.cipher.as_u8();
    dst[1] = u8::from(params.keyfile_used);
    dst[2..4].copy_from_slice(&0u16.to_le_bytes());
    dst[4..8].copy_from_slice(&params.mem_kib.to_le_bytes());
    dst[8..12].copy_from_slice(&params.time_cost.to_le_bytes());
    dst[12..16].copy_from_slice(&params.lanes.to_le_bytes());
    dst[16..48].copy_from_slice(&params.salt);
    dst[48..72].copy_from_slice(&params.nonce_prefix);
    dst[72..88].fill(0);
}

fn build_toc_aad(toc_offset: u64, header_blake3: &[u8; 32]) -> [u8; 40] {
    let mut aad = [0u8; 40];
    aad[0..8].copy_from_slice(&toc_offset.to_le_bytes());
    aad[8..40].copy_from_slice(header_blake3);
    aad
}

fn verify_footer(reader: &PositionalRead, header: &MpchHeader) -> Result<()> {
    let file_size = reader.len();
    let footer = reader.read_vec_at(file_size - MPCH_FOOTER_SIZE as u64, MPCH_FOOTER_SIZE)?;
    if &footer[0..8] != MPCH_FOOTER_MAGIC {
        return Err(FastArcError::InvalidArchive(
            "invalid MPCH footer magic".to_owned(),
        ));
    }
    let footer_toc_offset = read_u64(&footer, 8);
    if footer_toc_offset != header.toc_offset {
        return Err(FastArcError::InvalidArchive(format!(
            "MPCH footer toc_offset mismatch: header {}, footer {footer_toc_offset}",
            header.toc_offset
        )));
    }
    let footer_toc_comp_len = read_u64(&footer, 16);
    if footer_toc_comp_len != header.toc_comp_len as u64 {
        return Err(FastArcError::InvalidArchive(format!(
            "MPCH footer toc_comp_len mismatch: header {}, footer {footer_toc_comp_len}",
            header.toc_comp_len
        )));
    }
    if footer[24..32] != header.header_blake3[..8] {
        return Err(FastArcError::ChecksumMismatch {
            entry: "MPCH footer".to_owned(),
            expected: hex_short(&header.header_blake3[..8]),
            actual: hex_short(&footer[24..32]),
        });
    }
    Ok(())
}

fn compute_header_blake3(hdr: &[u8]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&hdr[0..HEADER_BLAKE3_OFFSET]);
    hasher.update(&hdr[CRYPTO_HEADER_OFFSET..HEADER_HASH_END]);
    *hasher.finalize().as_bytes()
}

fn read_header(reader: &PositionalRead) -> Result<MpchHeader> {
    if reader.len() < (MPCH_HEADER_SIZE + MPCH_FOOTER_SIZE) as u64 {
        return Err(FastArcError::InvalidArchive(
            "file too small for MPCH header".to_owned(),
        ));
    }
    let hdr = reader.read_vec_at(0, MPCH_HEADER_SIZE)?;
    if &hdr[0..8] != MPCH_MAGIC {
        return Err(FastArcError::InvalidArchive(
            "invalid MPCH magic".to_owned(),
        ));
    }
    let version = read_u32(&hdr, 8);
    if version != MPCH_VERSION {
        return Err(FastArcError::UnsupportedFormat(format!(
            "unsupported MPCH version {version}"
        )));
    }
    let expected_hdr_hash = compute_header_blake3(&hdr);
    let stored_hdr_hash = &hdr[HEADER_BLAKE3_OFFSET..CRYPTO_HEADER_OFFSET];
    if expected_hdr_hash.as_slice() != stored_hdr_hash {
        return Err(FastArcError::ChecksumMismatch {
            entry: "MPCH header".to_owned(),
            expected: hex_short(stored_hdr_hash),
            actual: hex_short(&expected_hdr_hash),
        });
    }

    let flags = read_u32(&hdr, 12);
    let entry_count = read_u64(&hdr, 16);
    let block_count = read_u64(&hdr, 24);
    let toc_offset = read_u64(&hdr, 32);
    let toc_comp_len = usize::try_from(read_u64(&hdr, 40)).map_err(|_| {
        FastArcError::InvalidArchive("MPCH TOC compressed size overflow".to_owned())
    })?;
    let toc_raw_len_u64 = read_u64(&hdr, 48);
    if toc_raw_len_u64 > MAX_TOC_RAW_LEN as u64 {
        return Err(FastArcError::InvalidArchive(format!(
            "MPCH TOC raw size {toc_raw_len_u64} exceeds limit {MAX_TOC_RAW_LEN}"
        )));
    }
    let toc_raw_len = toc_raw_len_u64 as usize;
    let mut toc_blake3 = [0u8; 32];
    toc_blake3.copy_from_slice(&hdr[56..88]);

    let crypto = if (flags & FLAG_ENCRYPTED) != 0 {
        let ch = &hdr[CRYPTO_HEADER_OFFSET..CRYPTO_HEADER_OFFSET + MPCH_CRYPTO_HEADER_LEN];
        let cipher_u8 = ch[0];
        let cipher = CipherId::from_u8(cipher_u8).ok_or_else(|| {
            FastArcError::UnsupportedCodec(format!("unknown MPCH cipher id {cipher_u8}"))
        })?;
        match cipher {
            CipherId::Aes256Gcm | CipherId::XChaCha20Poly1305 => {}
            other => {
                return Err(FastArcError::UnsupportedCodec(format!(
                    "unsupported MPCH cipher {other:?}"
                )));
            }
        }
        let keyfile_used = ch[1] != 0 || (flags & FLAG_KEYFILE_USED) != 0;
        let mem_kib = read_u32(ch, 4);
        let time_cost = read_u32(ch, 8);
        let lanes = read_u32(ch, 12);
        crypto::validate_mpch_argon2_params(mem_kib, time_cost, lanes)?;
        let mut salt = [0u8; 32];
        salt.copy_from_slice(&ch[16..48]);
        let mut nonce_prefix = [0u8; 24];
        nonce_prefix.copy_from_slice(&ch[48..72]);
        Some(MpchCryptoParams {
            cipher,
            mem_kib,
            time_cost,
            lanes,
            salt,
            nonce_prefix,
            keyfile_used,
        })
    } else {
        None
    };

    Ok(MpchHeader {
        flags,
        entry_count,
        block_count,
        toc_offset,
        toc_comp_len,
        toc_raw_len,
        toc_blake3,
        header_blake3: expected_hdr_hash,
        crypto,
    })
}

fn read_toc(
    reader: &PositionalRead,
    archive_path: &Path,
    creds: Option<&DecryptCredentials>,
) -> Result<(MpchToc, Option<MpchCryptoContext>)> {
    let header = read_header(reader)?;
    verify_footer(reader, &header)?;
    read_toc_from_header(reader, &header, archive_path, creds)
}

fn read_toc_from_header(
    reader: &PositionalRead,
    header: &MpchHeader,
    archive_path: &Path,
    creds: Option<&DecryptCredentials>,
) -> Result<(MpchToc, Option<MpchCryptoContext>)> {
    let archive_label = archive_path.display().to_string();
    let crypto_ctx = if let Some(params) = header.crypto {
        let Some(creds) = creds else {
            return Err(FastArcError::PasswordRequired(archive_label));
        };
        let keys = crypto::derive_mpch_keys(creds, &params).map_err(|e| match e {
            FastArcError::PasswordRequired(_) => {
                FastArcError::PasswordRequired(archive_label.clone())
            }
            other => other,
        })?;
        let block_aead = MpchAead::new(params.cipher, &keys.block_key)?;
        Some(MpchCryptoContext {
            params,
            keys,
            block_aead,
        })
    } else {
        None
    };

    let toc_stored = reader.read_vec_at(header.toc_offset, header.toc_comp_len)?;
    let toc_comp = if let Some(ctx) = crypto_ctx.as_ref() {
        let toc_aad = build_toc_aad(header.toc_offset, &header.header_blake3);
        crypto::decrypt_mpch_aead(
            ctx.params.cipher,
            &ctx.keys.toc_key,
            &ctx.params.nonce_prefix,
            crypto::MPCH_DOMAIN_TOC,
            0,
            &toc_aad,
            &toc_stored,
            &archive_label,
        )?
    } else {
        toc_stored
    };

    if header.toc_raw_len > MAX_TOC_RAW_LEN {
        return Err(FastArcError::InvalidArchive(format!(
            "MPCH TOC raw size {} exceeds limit {MAX_TOC_RAW_LEN}",
            header.toc_raw_len
        )));
    }
    let dec = zstd::stream::read::Decoder::new(toc_comp.as_slice())
        .map_err(|e| FastArcError::CodecError(format!("mpch toc decoder init error: {e}")))?;
    let mut toc_raw = Vec::with_capacity(header.toc_raw_len.min(1024 * 1024));
    dec.take(MAX_TOC_RAW_LEN as u64 + 1)
        .read_to_end(&mut toc_raw)
        .map_err(|e| FastArcError::CodecError(format!("mpch toc decompress error: {e}")))?;
    if toc_raw.len() > MAX_TOC_RAW_LEN {
        return Err(FastArcError::InvalidArchive(format!(
            "MPCH TOC decompressed size exceeds limit {MAX_TOC_RAW_LEN}"
        )));
    }
    let actual_hash = blake3::hash(&toc_raw);
    if actual_hash.as_bytes() != &header.toc_blake3 {
        return Err(FastArcError::ChecksumMismatch {
            entry: "MPCH TOC".to_owned(),
            expected: hex_short(&header.toc_blake3),
            actual: hex_short(actual_hash.as_bytes()),
        });
    }

    let mut pos = 0usize;
    let block_count = read_u64_checked(&toc_raw, &mut pos)? as usize;
    let mut blocks = Vec::with_capacity(block_count.min(1_000_000));
    for _ in 0..block_count {
        let offset = read_u64_checked(&toc_raw, &mut pos)?;
        let compressed_len = read_u64_checked(&toc_raw, &mut pos)?;
        let uncompressed_len = read_u64_checked(&toc_raw, &mut pos)?;
        let codec_u8 = read_u8_checked(&toc_raw, &mut pos)?;
        let codec = CodecId::from_u8(codec_u8).ok_or_else(|| {
            FastArcError::UnsupportedCodec(format!("unknown MPCH codec id {codec_u8}"))
        })?;
        let blake3 = read_arr32_checked(&toc_raw, &mut pos)?;
        blocks.push(BlockDesc {
            offset,
            compressed_len,
            uncompressed_len,
            codec,
            blake3,
        });
    }

    let entry_count = read_u64_checked(&toc_raw, &mut pos)? as usize;
    let mut entries = Vec::with_capacity(entry_count.min(1_000_000));
    for _ in 0..entry_count {
        let path_len = read_u32_checked(&toc_raw, &mut pos)? as usize;
        let path_end = pos.checked_add(path_len).ok_or_else(|| {
            FastArcError::InvalidArchive("MPCH entry path length overflow".to_owned())
        })?;
        if path_end > toc_raw.len() {
            return Err(FastArcError::InvalidArchive(
                "truncated MPCH entry path".to_owned(),
            ));
        }
        let path = String::from_utf8_lossy(&toc_raw[pos..path_end]).into_owned();
        pos = path_end;
        let is_dir = read_u8_checked(&toc_raw, &mut pos)? != 0;
        let uncompressed_size = read_u64_checked(&toc_raw, &mut pos)?;
        let modified_unix_secs = read_u64_checked(&toc_raw, &mut pos)? as i64;
        let blake3 = read_arr32_checked(&toc_raw, &mut pos)?;
        let span_count = read_u32_checked(&toc_raw, &mut pos)? as usize;
        let mut spans = Vec::with_capacity(span_count.min(100_000));
        for _ in 0..span_count {
            let block_idx = read_u32_checked(&toc_raw, &mut pos)?;
            let offset_in_block = read_u64_checked(&toc_raw, &mut pos)?;
            let len = read_u64_checked(&toc_raw, &mut pos)?;
            spans.push(EntrySpan {
                block_idx,
                offset_in_block,
                len,
            });
        }
        entries.push(MpchEntry {
            path,
            is_dir,
            uncompressed_size,
            modified_unix_secs,
            blake3,
            spans,
        });
    }

    if blocks.len() as u64 != header.block_count {
        return Err(FastArcError::InvalidArchive(format!(
            "MPCH block_count mismatch: header {}, TOC {}",
            header.block_count,
            blocks.len()
        )));
    }
    if entries.len() as u64 != header.entry_count {
        return Err(FastArcError::InvalidArchive(format!(
            "MPCH entry_count mismatch: header {}, TOC {}",
            header.entry_count,
            entries.len()
        )));
    }

    Ok((
        MpchToc {
            flags: header.flags,
            blocks,
            entries,
        },
        crypto_ctx,
    ))
}

#[inline]
fn align_padding(offset: u64, align: u64) -> usize {
    let rem = offset % align;
    if rem == 0 { 0 } else { (align - rem) as usize }
}

#[inline]
fn read_u32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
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

fn read_u8_checked(b: &[u8], pos: &mut usize) -> Result<u8> {
    if *pos >= b.len() {
        return Err(FastArcError::InvalidArchive(
            "truncated MPCH TOC".to_owned(),
        ));
    }
    let v = b[*pos];
    *pos += 1;
    Ok(v)
}

fn read_u32_checked(b: &[u8], pos: &mut usize) -> Result<u32> {
    if *pos + 4 > b.len() {
        return Err(FastArcError::InvalidArchive(
            "truncated MPCH TOC".to_owned(),
        ));
    }
    let v = read_u32(b, *pos);
    *pos += 4;
    Ok(v)
}

fn read_u64_checked(b: &[u8], pos: &mut usize) -> Result<u64> {
    if *pos + 8 > b.len() {
        return Err(FastArcError::InvalidArchive(
            "truncated MPCH TOC".to_owned(),
        ));
    }
    let v = read_u64(b, *pos);
    *pos += 8;
    Ok(v)
}

fn read_arr32_checked(b: &[u8], pos: &mut usize) -> Result<[u8; 32]> {
    if *pos + 32 > b.len() {
        return Err(FastArcError::InvalidArchive(
            "truncated MPCH TOC".to_owned(),
        ));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&b[*pos..*pos + 32]);
    *pos += 32;
    Ok(out)
}

fn hex_short(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes.iter().take(8) {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::NoopProgress;

    #[test]
    fn info_mpch_uses_payload_ratio_for_tiny_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("tiny.txt");
        let payload = b"0123456789abcdefghijklmnopqrstuvwxyz!\n";
        assert_eq!(payload.len(), 38);
        fs::write(&src, payload)?;

        let archive = dir.path().join("tiny.mpch");
        let opts = CompressOptions::default();
        let cancel = CancelToken::new();
        compress_mpch(
            std::slice::from_ref(&src),
            &archive,
            &opts,
            &NoopProgress,
            &cancel,
        )?;

        let info = info_mpch(&archive)?;
        assert_eq!(info.total_uncompressed, 38);
        assert!(info.file_size > 4000);
        assert!(
            (info.ratio_pct - 100.0).abs() < 1.0,
            "got ratio_pct={}",
            info.ratio_pct
        );
        Ok(())
    }
}
