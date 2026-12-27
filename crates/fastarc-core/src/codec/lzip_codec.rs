use std::io::{Read, Write};

use lzma_rust2::{LzipOptions, LzipReader, LzipWriter};

use crate::error::{FastArcError, Result};

pub fn compress_bytes(data: &[u8], level: i32) -> Result<Vec<u8>> {
    let opts = LzipOptions::with_preset(level.clamp(0, 9) as u32);
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    let mut enc = LzipWriter::new(&mut out, opts);
    enc.write_all(data)?;
    enc.finish()?;
    Ok(out)
}

pub fn decompress_bytes(compressed: &[u8]) -> Result<Vec<u8>> {
    let mut dec = LzipReader::new(compressed)
        .map_err(|e| FastArcError::CodecError(format!("lzip reader init error: {e}")))?;
    let mut out = Vec::with_capacity(compressed.len().saturating_mul(3).max(1024));
    dec.read_to_end(&mut out)?;
    Ok(out)
}

pub fn compress_stream<R: Read, W: Write>(mut reader: R, writer: W, level: i32) -> Result<u64> {
    let opts = LzipOptions::with_preset(level.clamp(0, 9) as u32);
    let mut enc = LzipWriter::new(writer, opts);
    let copied = std::io::copy(&mut reader, &mut enc)?;
    enc.finish()?;
    Ok(copied)
}

pub fn open_decoder<R: Read>(reader: R) -> Result<LzipReader<R>> {
    LzipReader::new(reader)
        .map_err(|e| FastArcError::CodecError(format!("lzip reader init error: {e}")))
}
