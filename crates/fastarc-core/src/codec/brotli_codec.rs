use std::io::{Read, Write};

use brotli::{CompressorWriter, Decompressor};

use crate::error::Result;

const BROTLI_BUF: usize = 64 * 1024;
const BROTLI_LGWIN: u32 = 22;

pub fn compress_bytes(data: &[u8], level: i32) -> Result<Vec<u8>> {
    let q = level.clamp(0, 11) as u32;
    let mut out = Vec::with_capacity(data.len() / 2 + 256);
    {
        let mut enc = CompressorWriter::new(&mut out, BROTLI_BUF, q, BROTLI_LGWIN);
        enc.write_all(data)?;
        enc.flush()?;
    }
    Ok(out)
}

pub fn decompress_bytes(compressed: &[u8], expected_len: Option<usize>) -> Result<Vec<u8>> {
    let mut dec = Decompressor::new(compressed, BROTLI_BUF);
    let mut out =
        Vec::with_capacity(expected_len.unwrap_or(compressed.len().saturating_mul(3).max(1024)));
    dec.read_to_end(&mut out)?;
    Ok(out)
}

pub fn compress_stream<R: Read, W: Write>(mut reader: R, writer: W, level: i32) -> Result<u64> {
    let q = level.clamp(0, 11) as u32;
    let mut enc = CompressorWriter::new(writer, BROTLI_BUF, q, BROTLI_LGWIN);
    let copied = std::io::copy(&mut reader, &mut enc)?;
    enc.flush()?;
    Ok(copied)
}

pub fn open_decoder<R: Read>(reader: R) -> Decompressor<R> {
    Decompressor::new(reader, BROTLI_BUF)
}
