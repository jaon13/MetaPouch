use std::io::{Read, Write};

use flate2::read::MultiGzDecoder;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress};
use libdeflater::{CompressionLvl, Compressor, Decompressor};
use rayon::prelude::*;

use crate::error::{FastArcError, Result};

/// Above this size, switch from single-thread SIMD `libdeflater` to parallel `pigz`-style blocks.
pub const PARALLEL_DEFLATE_THRESHOLD: usize = 4 * 1024 * 1024;
const DEFLATE_CHUNK_SIZE: usize = 2 * 1024 * 1024;
const GZIP_MEMBER_SIZE: usize = 2 * 1024 * 1024;

/// Map a user level (0..=12, default 5) to `libdeflater` level.
#[must_use]
fn map_libdeflate_level(level: i32) -> i32 {
    level.clamp(0, 12)
}

/// Map a user level (0..=9, default 5) to `flate2` level.
#[must_use]
fn map_flate2_level(level: i32) -> Compression {
    Compression::new(level.clamp(0, 9) as u32)
}

/// Compress raw RFC 1951 DEFLATE bytes.
///
/// Uses SIMD `libdeflater` for small/medium payloads and parallel `pigz`-style
/// `FlushCompress::Sync` chunks across Rayon workers for large payloads.
pub fn compress_raw_deflate(data: &[u8], level: i32, threads: usize) -> Result<Vec<u8>> {
    if data.is_empty() {
        // Valid empty final DEFLATE block (BFINAL=1, fixed empty or stored empty).
        return Ok(vec![0x03, 0x00]);
    }
    if threads > 1 && data.len() >= PARALLEL_DEFLATE_THRESHOLD {
        return compress_raw_deflate_parallel(data, level, threads);
    }
    compress_raw_deflate_libdeflater(data, level)
}

fn compress_raw_deflate_libdeflater(data: &[u8], level: i32) -> Result<Vec<u8>> {
    let lvl = CompressionLvl::new(map_libdeflate_level(level))
        .map_err(|_| FastArcError::CodecError(format!("invalid deflate level: {level}")))?;
    let mut comp = Compressor::new(lvl);
    let max_len = comp.deflate_compress_bound(data.len());
    let mut out = vec![0u8; max_len];
    let written = comp
        .deflate_compress(data, &mut out)
        .map_err(|e| FastArcError::CodecError(format!("libdeflate error: {e:?}")))?;
    out.truncate(written);
    Ok(out)
}

/// Compress a large buffer into RFC 1951 compliant non-final sync-flushed chunks in parallel,
/// terminated with a single final empty stored block.
///
/// Reuses the current Rayon thread pool when already running inside one to avoid spawning
/// nested thread pools per file.
fn compress_raw_deflate_parallel(data: &[u8], level: i32, threads: usize) -> Result<Vec<u8>> {
    let comp_lvl = map_flate2_level(level);
    let chunks: Vec<&[u8]> = data.chunks(DEFLATE_CHUNK_SIZE).collect();

    let results: Result<Vec<Vec<u8>>> = if rayon::current_thread_index().is_some() {
        chunks
            .par_iter()
            .map(|chunk| compress_sync_chunk(chunk, comp_lvl))
            .collect()
    } else {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.max(1))
            .build()
            .map_err(|e| FastArcError::CodecError(format!("rayon pool error: {e}")))?;
        pool.install(|| {
            chunks
                .par_iter()
                .map(|chunk| compress_sync_chunk(chunk, comp_lvl))
                .collect()
        })
    };
    let parts = results?;
    let total_len: usize = parts.iter().map(Vec::len).sum::<usize>() + 5;
    let mut out = Vec::with_capacity(total_len);
    for part in parts {
        out.extend_from_slice(&part);
    }
    // Append final empty stored block: BFINAL=1, BTYPE=00 (0x00), LEN=0, NLEN=0xFFFF.
    out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    Ok(out)
}

fn compress_sync_chunk(chunk: &[u8], level: Compression) -> Result<Vec<u8>> {
    let mut comp = Compress::new(level, false);
    let mut out = Vec::with_capacity(chunk.len() / 2 + 1024);
    let mut in_pos = 0usize;
    let mut scratch = vec![0u8; 64 * 1024];

    while in_pos < chunk.len() {
        let before_in = comp.total_in();
        let before_out = comp.total_out();
        let status = comp
            .compress(&chunk[in_pos..], &mut scratch, FlushCompress::None)
            .map_err(|e| FastArcError::CodecError(format!("deflate chunk error: {e}")))?;
        let consumed = (comp.total_in() - before_in) as usize;
        let produced = (comp.total_out() - before_out) as usize;
        in_pos += consumed;
        if produced > 0 {
            out.extend_from_slice(&scratch[..produced]);
        }
        if matches!(status, flate2::Status::StreamEnd) {
            break;
        }
        if consumed == 0 && produced == 0 {
            break;
        }
    }

    // Flush to byte boundary with Z_SYNC_FLUSH (emits empty stored block 00 00 FF FF).
    loop {
        let before_out = comp.total_out();
        let status = comp
            .compress(&[], &mut scratch, FlushCompress::Sync)
            .map_err(|e| FastArcError::CodecError(format!("deflate sync flush error: {e}")))?;
        let produced = (comp.total_out() - before_out) as usize;
        if produced > 0 {
            out.extend_from_slice(&scratch[..produced]);
        }
        if produced < scratch.len() || matches!(status, flate2::Status::StreamEnd) {
            break;
        }
    }
    Ok(out)
}

/// Decompress raw RFC 1951 DEFLATE bytes.
///
/// Uses SIMD `libdeflater` when the exact output size is known; otherwise streams via `flate2`.
pub fn decompress_raw_deflate(
    compressed: &[u8],
    expected_uncompressed_len: Option<usize>,
) -> Result<Vec<u8>> {
    if let Some(expected) = expected_uncompressed_len {
        if expected == 0 {
            return Ok(Vec::new());
        }
        let mut decomp = Decompressor::new();
        let mut out = vec![0u8; expected];
        let written = decomp
            .deflate_decompress(compressed, &mut out)
            .map_err(|e| FastArcError::CodecError(format!("libdeflate inflate error: {e:?}")))?;
        out.truncate(written);
        return Ok(out);
    }

    let mut dec = Decompress::new(false);
    let mut out = Vec::with_capacity(compressed.len().saturating_mul(3).max(1024));
    let mut scratch = vec![0u8; 64 * 1024];
    let mut in_pos = 0usize;
    loop {
        let before_in = dec.total_in();
        let before_out = dec.total_out();
        let status = dec
            .decompress(&compressed[in_pos..], &mut scratch, FlushDecompress::None)
            .map_err(|e| FastArcError::CodecError(format!("deflate decompress error: {e}")))?;
        let consumed = (dec.total_in() - before_in) as usize;
        let produced = (dec.total_out() - before_out) as usize;
        in_pos += consumed;
        if produced > 0 {
            out.extend_from_slice(&scratch[..produced]);
        }
        if matches!(status, flate2::Status::StreamEnd) {
            break;
        }
        if consumed == 0 && produced == 0 {
            return Err(FastArcError::CodecError(
                "truncated raw deflate stream".to_owned(),
            ));
        }
    }
    Ok(out)
}

/// Compress a stream into RFC 1952 concatenated GZip members in parallel (`pigz`-style).
///
/// Each independent 2 MiB chunk is compressed with SIMD `libdeflater::gzip_compress`
/// across all requested CPU cores, then written sequentially. Every standard tool
/// (`gzip`, `tar`, Bandizip, `MultiGzDecoder`) reads concatenated members seamlessly.
pub fn compress_gzip_stream<R: Read, W: Write>(
    mut reader: R,
    mut writer: W,
    level: i32,
    threads: usize,
) -> Result<u64> {
    let batch_size = threads.max(1);
    let lvl = map_libdeflate_level(level);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(batch_size)
        .build()
        .map_err(|e| FastArcError::CodecError(format!("rayon pool error: {e}")))?;

    let mut total_in = 0u64;
    let mut eof = false;

    while !eof {
        let mut batch: Vec<Vec<u8>> = Vec::with_capacity(batch_size);
        for _ in 0..batch_size {
            let mut chunk = vec![0u8; GZIP_MEMBER_SIZE];
            let mut filled = 0usize;
            while filled < GZIP_MEMBER_SIZE {
                let n = reader.read(&mut chunk[filled..])?;
                if n == 0 {
                    eof = true;
                    break;
                }
                filled += n;
            }
            if filled > 0 {
                chunk.truncate(filled);
                total_in += filled as u64;
                batch.push(chunk);
            }
            if eof {
                break;
            }
        }
        if batch.is_empty() {
            break;
        }
        let members: Result<Vec<Vec<u8>>> = pool.install(|| {
            batch
                .par_iter()
                .map(|raw| compress_gzip_member(raw, lvl))
                .collect()
        });
        for member in members? {
            writer.write_all(&member)?;
        }
    }

    // Emit a valid empty gzip member if input was 0 bytes.
    if total_in == 0 {
        let empty = compress_gzip_member(&[], lvl)?;
        writer.write_all(&empty)?;
    }

    writer.flush()?;
    Ok(total_in)
}

/// Compress a single buffer into a complete RFC 1952 GZip member via SIMD `libdeflater`.
pub fn compress_gzip_member(data: &[u8], level: i32) -> Result<Vec<u8>> {
    let lvl = CompressionLvl::new(map_libdeflate_level(level))
        .map_err(|_| FastArcError::CodecError(format!("invalid gzip level: {level}")))?;
    let mut comp = Compressor::new(lvl);
    let max_len = comp.gzip_compress_bound(data.len());
    let mut out = vec![0u8; max_len];
    let written = comp
        .gzip_compress(data, &mut out)
        .map_err(|e| FastArcError::CodecError(format!("libdeflate gzip error: {e:?}")))?;
    out.truncate(written);
    Ok(out)
}

/// Open a streaming decoder supporting concatenated RFC 1952 GZip members.
pub fn open_gzip_decoder<R: Read>(reader: R) -> MultiGzDecoder<R> {
    MultiGzDecoder::new(reader)
}
