pub mod brotli_codec;
pub mod bzip2_codec;
pub mod deflate_mt;
pub mod lz4_codec;
pub mod lzip_codec;
pub mod seekable_zstd;
pub mod snappy_codec;
pub mod xz_lzma_codec;
pub mod zstd_codec;

use std::io::{Read, Write};

use crate::error::{FastArcError, Result};
use crate::types::CodecId;

/// Compress a complete in-memory block with the requested codec.
pub fn compress_block(
    codec: CodecId,
    data: &[u8],
    level: Option<i32>,
    threads: usize,
    zstd_dict: Option<&[u8]>,
) -> Result<Vec<u8>> {
    match codec {
        CodecId::Store => Ok(data.to_vec()),
        CodecId::Deflate => deflate_mt::compress_raw_deflate(data, level.unwrap_or(5), threads),
        CodecId::Zstd => zstd_codec::compress_bytes(data, level.unwrap_or(3), threads, zstd_dict),
        CodecId::Lz4 => lz4_codec::compress_bytes(data),
        CodecId::Brotli => brotli_codec::compress_bytes(data, level.unwrap_or(5)),
        CodecId::Bzip2 => bzip2_codec::compress_bytes(data, level.unwrap_or(5)),
        CodecId::Xz => xz_lzma_codec::compress_xz_bytes(data, level.unwrap_or(5)),
        CodecId::Lzma => xz_lzma_codec::compress_lzma_bytes(data, level.unwrap_or(5)),
        CodecId::Snappy => snappy_codec::compress_bytes(data),
        CodecId::Lzip => lzip_codec::compress_bytes(data, level.unwrap_or(5)),
    }
}

/// Decompress a complete in-memory block with the requested codec.
pub fn decompress_block(
    codec: CodecId,
    compressed: &[u8],
    expected_uncompressed_len: Option<usize>,
    zstd_dict: Option<&[u8]>,
) -> Result<Vec<u8>> {
    match codec {
        CodecId::Store => Ok(compressed.to_vec()),
        CodecId::Deflate => {
            deflate_mt::decompress_raw_deflate(compressed, expected_uncompressed_len)
        }
        CodecId::Zstd => {
            zstd_codec::decompress_bytes(compressed, expected_uncompressed_len, zstd_dict)
        }
        CodecId::Lz4 => lz4_codec::decompress_bytes(compressed),
        CodecId::Brotli => brotli_codec::decompress_bytes(compressed, expected_uncompressed_len),
        CodecId::Bzip2 => bzip2_codec::decompress_bytes(compressed, expected_uncompressed_len),
        CodecId::Xz => xz_lzma_codec::decompress_xz_bytes(compressed, expected_uncompressed_len),
        CodecId::Lzma => {
            xz_lzma_codec::decompress_lzma_bytes(compressed, expected_uncompressed_len)
        }
        CodecId::Snappy => snappy_codec::decompress_bytes(compressed),
        CodecId::Lzip => lzip_codec::decompress_bytes(compressed),
    }
}

/// Compress a stream into a writer using the requested codec (single-pass).
pub fn compress_stream<R: Read, W: Write>(
    codec: CodecId,
    mut reader: R,
    writer: W,
    level: Option<i32>,
    threads: usize,
) -> Result<u64> {
    match codec {
        CodecId::Store => {
            let mut w = writer;
            Ok(std::io::copy(&mut reader, &mut w)?)
        }
        CodecId::Zstd => zstd_codec::compress_stream(reader, writer, level.unwrap_or(3), threads),
        CodecId::Deflate => {
            deflate_mt::compress_gzip_stream(reader, writer, level.unwrap_or(5), threads)
        }
        CodecId::Lz4 => lz4_codec::compress_stream(reader, writer),
        CodecId::Brotli => brotli_codec::compress_stream(reader, writer, level.unwrap_or(5)),
        CodecId::Bzip2 => bzip2_codec::compress_stream(reader, writer, level.unwrap_or(5)),
        CodecId::Xz => xz_lzma_codec::compress_xz_stream(reader, writer, level.unwrap_or(5)),
        CodecId::Snappy => snappy_codec::compress_stream(reader, writer),
        CodecId::Lzip => lzip_codec::compress_stream(reader, writer, level.unwrap_or(5)),
        CodecId::Lzma => Err(FastArcError::UnsupportedCodec(
            "raw lzma stream wrapper not implemented; use xz or lzip".to_owned(),
        )),
    }
}

/// Create a decoding `Read` adapter for a streaming format.
pub fn open_decoder<'a, R: Read + 'a>(codec: CodecId, reader: R) -> Result<Box<dyn Read + 'a>> {
    match codec {
        CodecId::Store => Ok(Box::new(reader)),
        CodecId::Zstd => Ok(Box::new(zstd_codec::open_decoder(reader)?)),
        CodecId::Deflate => Ok(Box::new(deflate_mt::open_gzip_decoder(reader))),
        CodecId::Lz4 => Ok(Box::new(lz4_codec::open_decoder(reader))),
        CodecId::Brotli => Ok(Box::new(brotli_codec::open_decoder(reader))),
        CodecId::Bzip2 => Ok(Box::new(bzip2_codec::open_decoder(reader))),
        CodecId::Xz => Ok(Box::new(xz_lzma_codec::open_xz_decoder(reader))),
        CodecId::Snappy => Ok(Box::new(snappy_codec::open_decoder(reader))),
        CodecId::Lzip => Ok(Box::new(lzip_codec::open_decoder(reader)?)),
        CodecId::Lzma => Err(FastArcError::UnsupportedCodec(
            "raw lzma stream decoder not implemented; use xz or lzip".to_owned(),
        )),
    }
}
