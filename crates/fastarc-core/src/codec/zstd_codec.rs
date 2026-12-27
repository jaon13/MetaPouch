use std::cell::RefCell;
use std::io::{Read, Write};

use crate::error::{FastArcError, Result};

thread_local! {
    static ZSTD_COMPRESSOR: RefCell<Option<(i32, zstd::bulk::Compressor<'static>)>> =
        const { RefCell::new(None) };
    static ZSTD_DECOMPRESSOR: RefCell<Option<zstd::bulk::Decompressor<'static>>> =
        const { RefCell::new(None) };
}

/// Compress a byte slice with Zstd (supports multi-threading for large inputs and optional dict).
pub fn compress_bytes(
    data: &[u8],
    level: i32,
    threads: usize,
    dict: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let lvl = level.clamp(-5, 22);
    if let Some(dict_bytes) = dict {
        let mut encoder = zstd::bulk::Compressor::with_dictionary(lvl, dict_bytes)
            .map_err(|e| FastArcError::CodecError(format!("zstd dict encoder error: {e}")))?;
        return encoder
            .compress(data)
            .map_err(|e| FastArcError::CodecError(format!("zstd dict compress error: {e}")));
    }

    if threads > 1 && data.len() >= 4 * 1024 * 1024 {
        let mut out = Vec::with_capacity(data.len() / 2 + 1024);
        let mut enc = zstd::stream::Encoder::new(&mut out, lvl)
            .map_err(|e| FastArcError::CodecError(format!("zstd encoder init error: {e}")))?;
        enc.multithread(threads.min(64) as u32)
            .map_err(|e| FastArcError::CodecError(format!("zstd multithread error: {e}")))?;
        enc.set_pledged_src_size(Some(data.len() as u64))
            .map_err(|e| FastArcError::CodecError(format!("zstd pledge size error: {e}")))?;
        enc.write_all(data)?;
        enc.finish()?;
        return Ok(out);
    }

    ZSTD_COMPRESSOR.with(|cell| {
        let mut slot = cell.borrow_mut();
        if !matches!(slot.as_ref(), Some((cached_lvl, _)) if *cached_lvl == lvl) {
            let encoder = zstd::bulk::Compressor::new(lvl)
                .map_err(|e| FastArcError::CodecError(format!("zstd encoder init error: {e}")))?;
            *slot = Some((lvl, encoder));
        }
        match slot.as_mut() {
            Some((_, encoder)) => encoder
                .compress(data)
                .map_err(|e| FastArcError::CodecError(format!("zstd compress error: {e}"))),
            None => Err(FastArcError::CodecError(
                "zstd cached encoder missing".to_owned(),
            )),
        }
    })
}

/// Decompress a Zstd frame into bytes (with optional exact capacity & dictionary).
pub fn decompress_bytes(
    compressed: &[u8],
    expected_len: Option<usize>,
    dict: Option<&[u8]>,
) -> Result<Vec<u8>> {
    if let (Some(expected), Some(dict_bytes)) = (expected_len, dict) {
        let mut dec = zstd::bulk::Decompressor::with_dictionary(dict_bytes)
            .map_err(|e| FastArcError::CodecError(format!("zstd dict decoder error: {e}")))?;
        return dec
            .decompress(compressed, expected)
            .map_err(|e| FastArcError::CodecError(format!("zstd dict decompress error: {e}")));
    }

    if let Some(expected) = expected_len {
        return ZSTD_DECOMPRESSOR.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                let dec = zstd::bulk::Decompressor::new().map_err(|e| {
                    FastArcError::CodecError(format!("zstd decoder init error: {e}"))
                })?;
                *slot = Some(dec);
            }
            match slot.as_mut() {
                Some(dec) => dec
                    .decompress(compressed, expected)
                    .map_err(|e| FastArcError::CodecError(format!("zstd decompress error: {e}"))),
                None => Err(FastArcError::CodecError(
                    "zstd cached decoder missing".to_owned(),
                )),
            }
        });
    }

    let mut out = Vec::new();
    if let Some(dict_bytes) = dict {
        let mut dec = zstd::stream::Decoder::with_dictionary(compressed, dict_bytes)
            .map_err(|e| FastArcError::CodecError(format!("zstd dict stream error: {e}")))?;
        dec.read_to_end(&mut out)?;
    } else {
        let mut dec = zstd::stream::Decoder::new(compressed)
            .map_err(|e| FastArcError::CodecError(format!("zstd stream error: {e}")))?;
        dec.read_to_end(&mut out)?;
    }
    Ok(out)
}

/// Multi-threaded streaming Zstd compression (`NbWorkers`).
pub fn compress_stream<R: Read, W: Write>(
    mut reader: R,
    writer: W,
    level: i32,
    threads: usize,
) -> Result<u64> {
    let mut enc = zstd::stream::Encoder::new(writer, level.clamp(-5, 22))
        .map_err(|e| FastArcError::CodecError(format!("zstd encoder init error: {e}")))?;
    if threads > 1 {
        enc.multithread(threads.min(64) as u32)
            .map_err(|e| FastArcError::CodecError(format!("zstd multithread error: {e}")))?;
    }
    let copied = std::io::copy(&mut reader, &mut enc)?;
    enc.finish()?;
    Ok(copied)
}

/// Open a streaming Zstd decoder.
pub fn open_decoder<'a, R: Read + 'a>(
    reader: R,
) -> Result<zstd::stream::Decoder<'a, std::io::BufReader<R>>> {
    zstd::stream::Decoder::new(reader)
        .map_err(|e| FastArcError::CodecError(format!("zstd decoder init error: {e}")))
}

/// Train a Zstd compression dictionary from representative sample buffers.
pub fn train_zstd_dict(samples: &[Vec<u8>], max_dict_size: usize) -> Result<Vec<u8>> {
    if samples.is_empty() {
        return Err(FastArcError::InvalidArchive(
            "dictionary training requires at least one sample".to_owned(),
        ));
    }
    let slices: Vec<&[u8]> = samples.iter().map(Vec::as_slice).collect();
    zstd::dict::from_samples(&slices, max_dict_size.max(1024))
        .map_err(|e| FastArcError::CodecError(format!("zstd dict train error: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_local_codec_reuse_and_level_switch() -> Result<()> {
        let data = b"zstd cached compressor and decompressor test data ".repeat(128);
        for level in [1, 3, 1, 5] {
            let compressed = compress_bytes(&data, level, 1, None)?;
            let decompressed = decompress_bytes(&compressed, Some(data.len()), None)?;
            assert_eq!(decompressed, data);
        }
        Ok(())
    }
}
