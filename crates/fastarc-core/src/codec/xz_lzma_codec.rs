use std::io::{Read, Write};

use lzma_rust2::{LzmaOptions, LzmaReader, LzmaWriter, XzOptions, XzReader, XzWriter};

use crate::error::{FastArcError, Result};

pub fn compress_xz_bytes(data: &[u8], level: i32) -> Result<Vec<u8>> {
    let opts = XzOptions::with_preset(level.clamp(0, 9) as u32);
    let mut out = Vec::with_capacity(data.len() / 2 + 128);
    let mut enc = XzWriter::new(&mut out, opts)
        .map_err(|e| FastArcError::CodecError(format!("xz writer init error: {e}")))?;
    enc.write_all(data)?;
    enc.finish()?;
    Ok(out)
}

pub fn decompress_xz_bytes(compressed: &[u8], expected_len: Option<usize>) -> Result<Vec<u8>> {
    let mut dec = XzReader::new(compressed, true);
    let mut out =
        Vec::with_capacity(expected_len.unwrap_or(compressed.len().saturating_mul(3).max(1024)));
    dec.read_to_end(&mut out)?;
    Ok(out)
}

pub fn compress_xz_stream<R: Read, W: Write>(mut reader: R, writer: W, level: i32) -> Result<u64> {
    let opts = XzOptions::with_preset(level.clamp(0, 9) as u32);
    let mut enc = XzWriter::new(writer, opts)
        .map_err(|e| FastArcError::CodecError(format!("xz writer init error: {e}")))?;
    let copied = std::io::copy(&mut reader, &mut enc)?;
    enc.finish()?;
    Ok(copied)
}

pub fn open_xz_decoder<R: Read>(reader: R) -> XzReader<R> {
    XzReader::new(reader, true)
}

pub fn compress_lzma_bytes(data: &[u8], level: i32) -> Result<Vec<u8>> {
    let opts = LzmaOptions::with_preset(level.clamp(0, 9) as u32);
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    let mut enc = LzmaWriter::new_use_header(&mut out, &opts, Some(data.len() as u64))
        .map_err(|e| FastArcError::CodecError(format!("lzma writer init error: {e}")))?;
    enc.write_all(data)?;
    enc.finish()?;
    Ok(out)
}

pub fn decompress_lzma_bytes(compressed: &[u8], expected_len: Option<usize>) -> Result<Vec<u8>> {
    let mut dec = LzmaReader::new_mem_limit(compressed, u32::MAX, None)
        .map_err(|e| FastArcError::CodecError(format!("lzma reader init error: {e}")))?;
    let mut out =
        Vec::with_capacity(expected_len.unwrap_or(compressed.len().saturating_mul(3).max(1024)));
    dec.read_to_end(&mut out)?;
    Ok(out)
}
