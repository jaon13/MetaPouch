use std::cell::RefCell;
use std::io::{BufReader, Read, Write};

use flate2::bufread::MultiGzDecoder;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress};
use libdeflater::{CompressionLvl, Compressor, Decompressor};
use rayon::prelude::*;

use crate::error::{FastArcError, Result};
use crate::io_util::run_in_pool;

/// Above this size, switch from single-thread SIMD `libdeflater` to parallel `pigz`-style blocks.
pub const PARALLEL_DEFLATE_THRESHOLD: usize = 4 * 1024 * 1024;
const DEFLATE_CHUNK_SIZE: usize = 2 * 1024 * 1024;
const GZIP_MEMBER_SIZE: usize = 2 * 1024 * 1024;
const GZIP_DECODE_BUF_SIZE: usize = 256 * 1024;
const SYNC_SCRATCH_SIZE: usize = 64 * 1024;

thread_local! {
    static LIBDEFLATE_COMP: RefCell<Option<(i32, Compressor)>> = const { RefCell::new(None) };
    static LIBDEFLATE_DECOMP: RefCell<Option<Decompressor>> = const { RefCell::new(None) };
    static SYNC_SCRATCH: RefCell<Vec<u8>> = RefCell::new(vec![0u8; SYNC_SCRATCH_SIZE]);
}

fn with_libdeflate_compressor<R>(
    level: i32,
    err_label: &str,
    f: impl FnOnce(&mut Compressor) -> Result<R>,
) -> Result<R> {
    let mapped = map_libdeflate_level(level);
    LIBDEFLATE_COMP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let needs_new = !matches!(slot.as_ref(), Some((cached_lvl, _)) if *cached_lvl == mapped);
        if needs_new {
            let lvl = CompressionLvl::new(mapped).map_err(|_| {
                FastArcError::CodecError(format!("invalid {err_label} level: {level}"))
            })?;
            *slot = Some((mapped, Compressor::new(lvl)));
        }
        if let Some((_, comp)) = slot.as_mut() {
            f(comp)
        } else {
            Err(FastArcError::CodecError(format!(
                "failed to initialize {err_label} compressor"
            )))
        }
    })
}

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
    with_libdeflate_compressor(level, "deflate", |comp| {
        let max_len = comp.deflate_compress_bound(data.len());
        let mut out = vec![0u8; max_len];
        let written = comp
            .deflate_compress(data, &mut out)
            .map_err(|e| FastArcError::CodecError(format!("libdeflate error: {e:?}")))?;
        out.truncate(written);
        Ok(out)
    })
}

/// Compress a large buffer into RFC 1951 compliant non-final sync-flushed chunks in parallel,
/// terminated with a single final empty stored block.
///
/// Reuses a cached Rayon thread pool (or the current pool when already inside one) to avoid
/// spawning nested thread pools per file.
fn compress_raw_deflate_parallel(data: &[u8], level: i32, threads: usize) -> Result<Vec<u8>> {
    let comp_lvl = map_flate2_level(level);
    let chunks: Vec<&[u8]> = data.chunks(DEFLATE_CHUNK_SIZE).collect();

    let parts = run_in_pool(threads.max(1), || {
        chunks
            .par_iter()
            .map(|chunk| compress_sync_chunk(chunk, comp_lvl))
            .collect::<Result<Vec<Vec<u8>>>>()
    })??;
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

    SYNC_SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();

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
    })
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
        let mut out = vec![0u8; expected];
        let written = LIBDEFLATE_DECOMP.with(|cell| {
            let mut slot = cell.borrow_mut();
            let decomp = slot.get_or_insert_with(Decompressor::new);
            decomp
                .deflate_decompress(compressed, &mut out)
                .map_err(|e| FastArcError::CodecError(format!("libdeflate inflate error: {e:?}")))
        })?;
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
    let mut batch_bufs: Vec<Vec<u8>> = (0..batch_size)
        .map(|_| vec![0u8; GZIP_MEMBER_SIZE])
        .collect();
    let mut filled_lens: Vec<usize> = Vec::with_capacity(batch_size);

    let mut total_in = 0u64;
    let mut eof = false;

    while !eof {
        filled_lens.clear();
        for buf in &mut batch_bufs {
            let mut filled = 0usize;
            while filled < GZIP_MEMBER_SIZE {
                let n = reader.read(&mut buf[filled..])?;
                if n == 0 {
                    eof = true;
                    break;
                }
                filled += n;
            }
            if filled > 0 {
                total_in += filled as u64;
                filled_lens.push(filled);
            }
            if eof {
                break;
            }
        }
        if filled_lens.is_empty() {
            break;
        }
        let active_count = filled_lens.len();
        let members: Vec<Vec<u8>> = run_in_pool(batch_size, || {
            batch_bufs[..active_count]
                .par_iter()
                .zip(filled_lens.par_iter())
                .map(|(buf, &len)| compress_gzip_member(&buf[..len], lvl))
                .collect::<Result<Vec<Vec<u8>>>>()
        })??;
        for member in members {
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
    with_libdeflate_compressor(level, "gzip", |comp| {
        let max_len = comp.gzip_compress_bound(data.len());
        let mut out = vec![0u8; max_len];
        let written = comp
            .gzip_compress(data, &mut out)
            .map_err(|e| FastArcError::CodecError(format!("libdeflate gzip error: {e:?}")))?;
        out.truncate(written);
        Ok(out)
    })
}

/// Open a streaming decoder supporting concatenated RFC 1952 GZip members.
pub fn open_gzip_decoder<R: Read>(reader: R) -> MultiGzDecoder<BufReader<R>> {
    MultiGzDecoder::new(BufReader::with_capacity(GZIP_DECODE_BUF_SIZE, reader))
}
