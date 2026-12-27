use std::io::{Read, Write};

use lz4_flex::frame::{FrameDecoder, FrameEncoder};

use crate::error::{FastArcError, Result};

pub fn compress_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    let mut enc = FrameEncoder::new(&mut out);
    enc.write_all(data)?;
    enc.finish()
        .map_err(|e| FastArcError::CodecError(format!("lz4 frame finish error: {e}")))?;
    Ok(out)
}

pub fn decompress_bytes(compressed: &[u8]) -> Result<Vec<u8>> {
    let mut dec = FrameDecoder::new(compressed);
    let mut out = Vec::with_capacity(compressed.len().saturating_mul(2).max(1024));
    dec.read_to_end(&mut out)?;
    Ok(out)
}

pub fn compress_stream<R: Read, W: Write>(mut reader: R, writer: W) -> Result<u64> {
    let mut enc = FrameEncoder::new(writer);
    let copied = std::io::copy(&mut reader, &mut enc)?;
    enc.finish()
        .map_err(|e| FastArcError::CodecError(format!("lz4 frame finish error: {e}")))?;
    Ok(copied)
}

pub fn open_decoder<R: Read>(reader: R) -> FrameDecoder<R> {
    FrameDecoder::new(reader)
}

/// Compress a raw LZ4 block without frame headers or checksums.
#[must_use]
pub fn compress_raw_block(data: &[u8]) -> Vec<u8> {
    lz4_flex::block::compress(data)
}

/// Decompress a raw LZ4 block into a buffer of up to `expected_len` bytes.
pub fn decompress_raw_block(compressed: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    lz4_flex::block::decompress(compressed, expected_len)
        .map_err(|e| FastArcError::CodecError(format!("lz4 raw block decompress error: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_block_roundtrip() -> Result<()> {
        let data = b"fastarc raw lz4 block payload ".repeat(64);
        let compressed = compress_raw_block(&data);
        let decompressed = decompress_raw_block(&compressed, data.len())?;
        assert_eq!(decompressed, data);
        assert!(matches!(
            decompress_raw_block(&compressed, 4),
            Err(FastArcError::CodecError(_))
        ));
        Ok(())
    }
}
