//! Official Zstd Seekable Format encoder and random-access/parallel decoder.
//!
//! Format specification:
//! - Sequence of independent Zstd compressed frames.
//! - Trailing Skippable Frame with magic `0x184D2A5E`, containing:
//!   - `N` entries of `(compressed_size: u32 LE, decompressed_size: u32 LE)` (plus optional checksum)
//!   - 9-byte Seek Table Footer: `(num_frames: u32 LE, descriptor: u8, magic: 0x8F92EAB1 u32 LE)`

use std::io::{Read, Write};
use std::path::Path;

use rayon::prelude::*;

use crate::error::{FastArcError, Result};
use crate::io_util::PositionalRead;

pub const SEEKABLE_SKIP_MAGIC: u32 = 0x184D_2A5E;
pub const SEEKABLE_FOOTER_MAGIC: u32 = 0x8F92_EAB1;

#[derive(Debug, Clone, Copy)]
pub struct SeekEntry {
    pub compressed_offset: u64,
    pub compressed_size: u32,
    pub decompressed_offset: u64,
    pub decompressed_size: u32,
}

/// Compress a stream into an official Zstd Seekable Format file in parallel.
pub fn compress_seekable_stream<R: Read, W: Write>(
    mut reader: R,
    mut writer: W,
    level: i32,
    chunk_size: usize,
    threads: usize,
) -> Result<(u64, usize)> {
    let chunk_sz = chunk_size.max(64 * 1024);
    let batch_size = threads.max(1);
    let lvl = level.clamp(-5, 22);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(batch_size)
        .build()
        .map_err(|e| FastArcError::CodecError(format!("rayon pool error: {e}")))?;

    let mut table: Vec<(u32, u32)> = Vec::new();
    let mut total_in = 0u64;
    let mut eof = false;

    while !eof {
        let mut batch: Vec<Vec<u8>> = Vec::with_capacity(batch_size);
        for _ in 0..batch_size {
            let mut buf = vec![0u8; chunk_sz];
            let mut filled = 0usize;
            while filled < chunk_sz {
                let n = reader.read(&mut buf[filled..])?;
                if n == 0 {
                    eof = true;
                    break;
                }
                filled += n;
            }
            if filled > 0 {
                buf.truncate(filled);
                total_in += filled as u64;
                batch.push(buf);
            }
            if eof {
                break;
            }
        }
        if batch.is_empty() {
            break;
        }
        let frames: Result<Vec<(Vec<u8>, u32)>> = pool.install(|| {
            batch
                .par_iter()
                .map(|raw| {
                    let comp = zstd::bulk::compress(raw, lvl).map_err(|e| {
                        FastArcError::CodecError(format!("seekable zstd error: {e}"))
                    })?;
                    Ok((comp, raw.len() as u32))
                })
                .collect()
        });
        for (comp, raw_len) in frames? {
            let comp_len = u32::try_from(comp.len()).map_err(|_| {
                FastArcError::CodecError("seekable zstd frame exceeds u32".to_owned())
            })?;
            writer.write_all(&comp)?;
            table.push((comp_len, raw_len));
        }
    }

    // Write Skippable Frame containing Seek Table + 9-byte Footer.
    let num_frames = table.len();
    let payload_len = num_frames
        .checked_mul(8)
        .and_then(|n| n.checked_add(9))
        .ok_or_else(|| FastArcError::InvalidArchive("seek table overflow".to_owned()))?;
    let payload_len_u32 = u32::try_from(payload_len)
        .map_err(|_| FastArcError::InvalidArchive("seek table exceeds u32".to_owned()))?;

    writer.write_all(&SEEKABLE_SKIP_MAGIC.to_le_bytes())?;
    writer.write_all(&payload_len_u32.to_le_bytes())?;
    for &(c_len, d_len) in &table {
        writer.write_all(&c_len.to_le_bytes())?;
        writer.write_all(&d_len.to_le_bytes())?;
    }
    writer.write_all(&(num_frames as u32).to_le_bytes())?;
    writer.write_all(&[0u8])?; // descriptor: no per-frame checksum flag
    writer.write_all(&SEEKABLE_FOOTER_MAGIC.to_le_bytes())?;
    writer.flush()?;
    Ok((total_in, num_frames))
}

/// Read the seek table from the tail of a Zstd Seekable Format file.
pub fn read_seek_table(path: &Path) -> Result<Vec<SeekEntry>> {
    let reader = PositionalRead::open(path)?;
    read_seek_table_from_reader(&reader)
}

pub fn read_seek_table_from_reader(reader: &PositionalRead) -> Result<Vec<SeekEntry>> {
    let file_len = reader.len();
    if file_len < 17 {
        return Err(FastArcError::InvalidArchive(
            "file too small for zstd seekable footer".to_owned(),
        ));
    }
    let footer = reader.read_vec_at(file_len - 9, 9)?;
    let num_frames = u32::from_le_bytes([footer[0], footer[1], footer[2], footer[3]]) as usize;
    let descriptor = footer[4];
    let magic = u32::from_le_bytes([footer[5], footer[6], footer[7], footer[8]]);
    if magic != SEEKABLE_FOOTER_MAGIC {
        return Err(FastArcError::InvalidArchive(
            "missing zstd seekable footer magic".to_owned(),
        ));
    }
    let has_checksum = (descriptor & 0x80) != 0;
    let entry_size = if has_checksum { 12u64 } else { 8u64 };
    let payload_size = (num_frames as u64)
        .checked_mul(entry_size)
        .and_then(|n| n.checked_add(9))
        .ok_or_else(|| FastArcError::InvalidArchive("invalid seek table size".to_owned()))?;
    let frame_size = payload_size + 8;
    if frame_size > file_len {
        return Err(FastArcError::InvalidArchive(
            "seek table frame larger than file".to_owned(),
        ));
    }
    let frame_offset = file_len - frame_size;
    let skip_hdr = reader.read_vec_at(frame_offset, 8)?;
    let skip_magic = u32::from_le_bytes([skip_hdr[0], skip_hdr[1], skip_hdr[2], skip_hdr[3]]);
    if skip_magic != SEEKABLE_SKIP_MAGIC {
        return Err(FastArcError::InvalidArchive(
            "invalid zstd seekable skippable frame magic".to_owned(),
        ));
    }
    let table_bytes =
        reader.read_vec_at(frame_offset + 8, (num_frames as u64 * entry_size) as usize)?;
    let mut entries = Vec::with_capacity(num_frames);
    let mut c_off = 0u64;
    let mut d_off = 0u64;
    for i in 0..num_frames {
        let base = i * entry_size as usize;
        let c_sz = u32::from_le_bytes([
            table_bytes[base],
            table_bytes[base + 1],
            table_bytes[base + 2],
            table_bytes[base + 3],
        ]);
        let d_sz = u32::from_le_bytes([
            table_bytes[base + 4],
            table_bytes[base + 5],
            table_bytes[base + 6],
            table_bytes[base + 7],
        ]);
        entries.push(SeekEntry {
            compressed_offset: c_off,
            compressed_size: c_sz,
            decompressed_offset: d_off,
            decompressed_size: d_sz,
        });
        c_off += c_sz as u64;
        d_off += d_sz as u64;
    }
    Ok(entries)
}

/// Decompress an arbitrary byte range `[offset, offset + len)` in O(overlapping frames).
pub fn read_range(path: &Path, offset: u64, len: usize) -> Result<Vec<u8>> {
    let reader = PositionalRead::open(path)?;
    let table = read_seek_table_from_reader(&reader)?;
    let end = offset.saturating_add(len as u64);
    let mut out = Vec::with_capacity(len);
    for entry in &table {
        let f_start = entry.decompressed_offset;
        let f_end = f_start + entry.decompressed_size as u64;
        if f_end <= offset {
            continue;
        }
        if f_start >= end {
            break;
        }
        let comp = reader.read_vec_at(entry.compressed_offset, entry.compressed_size as usize)?;
        let raw = zstd::bulk::decompress(&comp, entry.decompressed_size as usize)
            .map_err(|e| FastArcError::CodecError(format!("seekable decompress error: {e}")))?;
        let slice_start = offset.saturating_sub(f_start) as usize;
        let slice_end = (end.min(f_end) - f_start) as usize;
        out.extend_from_slice(&raw[slice_start..slice_end]);
    }
    Ok(out)
}

/// Check if a file ends with a valid Zstd Seekable Format footer.
#[must_use]
pub fn is_seekable_zst(path: &Path) -> bool {
    read_seek_table(path).is_ok()
}
