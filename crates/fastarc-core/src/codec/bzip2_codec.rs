use std::io::{Read, Write};

use bzip2::Compression;
use bzip2::read::MultiBzDecoder;
use bzip2::write::BzEncoder;

use crate::error::Result;

pub fn compress_bytes(data: &[u8], level: i32) -> Result<Vec<u8>> {
    let lvl = Compression::new(level.clamp(1, 9) as u32);
    let mut enc = BzEncoder::new(Vec::with_capacity(data.len() / 2 + 128), lvl);
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

pub fn decompress_bytes(compressed: &[u8], expected_len: Option<usize>) -> Result<Vec<u8>> {
    let mut dec = MultiBzDecoder::new(compressed);
    let mut out =
        Vec::with_capacity(expected_len.unwrap_or(compressed.len().saturating_mul(3).max(1024)));
    dec.read_to_end(&mut out)?;
    Ok(out)
}

pub fn compress_stream<R: Read, W: Write>(mut reader: R, writer: W, level: i32) -> Result<u64> {
    let lvl = Compression::new(level.clamp(1, 9) as u32);
    let mut enc = BzEncoder::new(writer, lvl);
    let copied = std::io::copy(&mut reader, &mut enc)?;
    enc.finish()?;
    Ok(copied)
}

pub fn open_decoder<R: Read>(reader: R) -> MultiBzDecoder<R> {
    MultiBzDecoder::new(reader)
}
