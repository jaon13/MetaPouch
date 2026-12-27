use std::io::{Read, Write};

use crate::error::Result;

pub fn compress_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    {
        let mut enc = snap::write::FrameEncoder::new(&mut out);
        enc.write_all(data)?;
        enc.flush()?;
    }
    Ok(out)
}

pub fn decompress_bytes(compressed: &[u8]) -> Result<Vec<u8>> {
    let mut dec = snap::read::FrameDecoder::new(compressed);
    let mut out = Vec::with_capacity(compressed.len().saturating_mul(2).max(1024));
    dec.read_to_end(&mut out)?;
    Ok(out)
}

pub fn compress_stream<R: Read, W: Write>(mut reader: R, writer: W) -> Result<u64> {
    let mut enc = snap::write::FrameEncoder::new(writer);
    let copied = std::io::copy(&mut reader, &mut enc)?;
    enc.flush()?;
    Ok(copied)
}

pub fn open_decoder<R: Read>(reader: R) -> snap::read::FrameDecoder<R> {
    snap::read::FrameDecoder::new(reader)
}
