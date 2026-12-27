//! Unified UI-agnostic facade (`FastArcEngine`) over all archive containers and codecs.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::codec::{seekable_zstd, zstd_codec};
use crate::error::{FastArcError, Result};
use crate::format::{
    ar_format, cab_format, iso_format, lzh_format, mpch, rar_format, sevenz_format, single_stream,
    tar_format, zip_format,
};
use crate::types::{
    ArchiveInfo, CancelToken, CipherId, CodecId, CompressOptions, DecryptCredentials, EntryMeta,
    ExtractOptions, FormatId, OperationStats, ProgressSink,
};

/// Main entry point for compressing, extracting, listing, testing, and inspecting archives.
pub struct FastArcEngine;

impl FastArcEngine {
    /// Detect archive format from magic bytes and file extension.
    pub fn detect_format(path: &Path) -> Result<FormatId> {
        let mut magic = [0u8; 264];
        let mut f = File::open(path)?;
        let n = f.read(&mut magic)?;
        if let Some(fmt) = FormatId::detect(path, &magic[..n]) {
            return Ok(fmt);
        }
        if iso_format::has_iso9660_magic(path) {
            return Ok(FormatId::Iso);
        }
        Err(FastArcError::UnsupportedFormat(path.display().to_string()))
    }

    /// Compress one or more files/directories into `output`.
    pub fn compress(
        inputs: &[PathBuf],
        output: &Path,
        opts: &CompressOptions,
        progress: &dyn ProgressSink,
        cancel: &CancelToken,
    ) -> Result<OperationStats> {
        if inputs.is_empty() {
            return Err(FastArcError::InvalidArchive(
                "no input files provided".to_owned(),
            ));
        }
        let format = opts
            .format
            .or_else(|| FormatId::from_path(output))
            .unwrap_or(FormatId::Zip);

        match format {
            FormatId::Zip => zip_format::compress_zip(inputs, output, opts, progress, cancel),
            FormatId::Mpch => mpch::compress_mpch(inputs, output, opts, progress, cancel),
            fmt if fmt.is_tar_family() => {
                tar_format::compress_tar(fmt, inputs, output, opts, progress, cancel)
            }
            fmt if fmt.is_single_stream() => {
                if inputs.len() != 1 || !inputs[0].is_file() {
                    return Err(FastArcError::UnsupportedFormat(format!(
                        "single-stream format '.{}' accepts exactly one file; use '.tar.{}' or '.mpch' for directories",
                        fmt.extension(),
                        fmt.extension()
                    )));
                }
                single_stream::compress_single(fmt, &inputs[0], output, opts, progress, cancel)
            }
            FormatId::SevenZ => sevenz_format::compress_7z(inputs, output, opts, progress, cancel),
            FormatId::Cab => cab_format::compress_cab(inputs, output, opts, progress, cancel),
            FormatId::Ar => ar_format::compress_ar(inputs, output, progress, cancel),
            FormatId::Rar => Err(FastArcError::UnsupportedFormat(
                "RAR compression (write) is proprietary to RARLAB; MetaPouch supports RAR4/RAR5 extraction, listing, testing, and preview".to_owned(),
            )),
            FormatId::Iso => Err(FastArcError::UnsupportedFormat(
                "ISO image creation is not yet enabled; extraction, listing, testing, and preview are supported".to_owned(),
            )),
            FormatId::Lzh => Err(FastArcError::UnsupportedFormat(
                "LZH/LHA compression (write) is not supported; extraction, listing, testing, and preview are supported".to_owned(),
            )),
            _ => Err(FastArcError::UnsupportedFormat(format!("{format:?}"))),
        }
    }

    /// Extract an archive into `out_dir`.
    pub fn extract(
        archive: &Path,
        out_dir: &Path,
        opts: &ExtractOptions,
        progress: &dyn ProgressSink,
        cancel: &CancelToken,
    ) -> Result<OperationStats> {
        let format = Self::detect_format(archive)?;
        match format {
            FormatId::Zip => zip_format::extract_zip(archive, out_dir, opts, progress, cancel),
            FormatId::Mpch => mpch::extract_mpch(archive, out_dir, opts, progress, cancel),
            FormatId::SevenZ => sevenz_format::extract_7z(archive, out_dir, opts, progress, cancel),
            FormatId::Rar => rar_format::extract_rar(archive, out_dir, opts, progress, cancel),
            FormatId::Cab => cab_format::extract_cab(archive, out_dir, opts, progress, cancel),
            FormatId::Iso => iso_format::extract_iso(archive, out_dir, opts, progress, cancel),
            FormatId::Lzh => lzh_format::extract_lzh(archive, out_dir, opts, progress, cancel),
            FormatId::Ar => ar_format::extract_ar(archive, out_dir, opts, progress, cancel),
            fmt if fmt.is_tar_family() => {
                tar_format::extract_tar(fmt, archive, out_dir, opts, progress, cancel)
            }
            fmt if fmt.is_single_stream() => single_stream::extract_single(
                fmt,
                archive,
                out_dir,
                opts.overwrite,
                progress,
                cancel,
            ),
            _ => Err(FastArcError::UnsupportedFormat(format!("{format:?}"))),
        }
    }

    /// Verify decryption credentials for an archive without extracting entries.
    pub fn verify_credentials(archive: &Path, creds: Option<&DecryptCredentials>) -> Result<()> {
        let format = Self::detect_format(archive)?;
        match format {
            FormatId::Mpch => {
                mpch::list_mpch(archive, creds)?;
                Ok(())
            }
            FormatId::Zip => zip_format::verify_zip_credentials(archive, creds),
            FormatId::SevenZ => sevenz_format::verify_7z_credentials(archive, creds),
            _ => Ok(()),
        }
    }

    /// List entries inside an archive without extracting payloads.
    pub fn list(archive: &Path) -> Result<Vec<EntryMeta>> {
        Self::list_with_credentials(archive, None)
    }

    /// List entries inside an archive using optional decryption credentials.
    pub fn list_with_credentials(
        archive: &Path,
        creds: Option<&DecryptCredentials>,
    ) -> Result<Vec<EntryMeta>> {
        let format = Self::detect_format(archive)?;
        match format {
            FormatId::Zip => zip_format::list_zip(archive),
            FormatId::Mpch => mpch::list_mpch(archive, creds),
            FormatId::SevenZ => sevenz_format::list_7z(archive, creds),
            FormatId::Rar => rar_format::list_rar(archive),
            FormatId::Cab => cab_format::list_cab(archive),
            FormatId::Iso => iso_format::list_iso(archive),
            FormatId::Lzh => lzh_format::list_lzh(archive),
            FormatId::Ar => ar_format::list_ar(archive),
            fmt if fmt.is_tar_family() => tar_format::list_tar(fmt, archive),
            fmt if fmt.is_single_stream() => single_stream::list_single(fmt, archive),
            _ => Err(FastArcError::UnsupportedFormat(format!("{format:?}"))),
        }
    }

    /// Verify archive integrity (CRC32 / BLAKE3 / codec framing) without writing to disk.
    pub fn test(
        archive: &Path,
        threads: Option<usize>,
        progress: &dyn ProgressSink,
        cancel: &CancelToken,
    ) -> Result<OperationStats> {
        Self::test_with_credentials(archive, threads, None, progress, cancel)
    }

    /// Verify archive integrity using optional decryption credentials.
    pub fn test_with_credentials(
        archive: &Path,
        threads: Option<usize>,
        creds: Option<&DecryptCredentials>,
        progress: &dyn ProgressSink,
        cancel: &CancelToken,
    ) -> Result<OperationStats> {
        let format = Self::detect_format(archive)?;
        let n_threads = crate::types::resolve_threads(threads);
        match format {
            FormatId::Zip => zip_format::test_zip(archive, n_threads, creds, progress, cancel),
            FormatId::Mpch => mpch::test_mpch(archive, n_threads, creds, progress, cancel),
            FormatId::SevenZ => sevenz_format::test_7z(archive, creds, progress, cancel),
            FormatId::Rar => rar_format::test_rar(archive, progress, cancel),
            FormatId::Cab => cab_format::test_cab(archive, progress, cancel),
            FormatId::Iso => iso_format::test_iso(archive, progress, cancel),
            FormatId::Lzh => lzh_format::test_lzh(archive, progress, cancel),
            FormatId::Ar => ar_format::test_ar(archive, progress, cancel),
            fmt if fmt.is_tar_family() => tar_format::test_tar(fmt, archive, progress, cancel),
            fmt if fmt.is_single_stream() => single_stream::test_single(fmt, archive, cancel),
            _ => Err(FastArcError::UnsupportedFormat(format!("{format:?}"))),
        }
    }

    /// Read up to `max_bytes` of a single archive entry into memory for preview/inspection.
    pub fn read_entry_preview(
        archive: &Path,
        entry_path: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>> {
        Self::read_entry_preview_with_credentials(archive, entry_path, max_bytes, None)
    }

    /// Read up to `max_bytes` of a single archive entry using optional decryption credentials.
    pub fn read_entry_preview_with_credentials(
        archive: &Path,
        entry_path: &str,
        max_bytes: usize,
        creds: Option<&DecryptCredentials>,
    ) -> Result<Vec<u8>> {
        let format = Self::detect_format(archive)?;
        match format {
            FormatId::Zip => {
                zip_format::read_zip_entry_preview(archive, entry_path, max_bytes, creds)
            }
            FormatId::Mpch => mpch::read_mpch_entry_preview(archive, entry_path, max_bytes, creds),
            FormatId::SevenZ => {
                sevenz_format::read_7z_entry_preview(archive, entry_path, max_bytes, creds)
            }
            FormatId::Rar => rar_format::read_rar_entry_preview(archive, entry_path, max_bytes),
            FormatId::Cab => cab_format::read_cab_entry_preview(archive, entry_path, max_bytes),
            FormatId::Iso => iso_format::read_iso_entry_preview(archive, entry_path, max_bytes),
            FormatId::Lzh => lzh_format::read_lzh_entry_preview(archive, entry_path, max_bytes),
            FormatId::Ar => ar_format::read_ar_entry_preview(archive, entry_path, max_bytes),
            fmt if fmt.is_tar_family() => {
                tar_format::read_tar_entry_preview(fmt, archive, entry_path, max_bytes)
            }
            fmt if fmt.is_single_stream() => {
                single_stream::read_single_preview(fmt, archive, max_bytes)
            }
            _ => Err(FastArcError::UnsupportedFormat(format!("{format:?}"))),
        }
    }

    /// Inspect archive format, codec breakdown, alignment, and seekability.
    pub fn info(archive: &Path) -> Result<ArchiveInfo> {
        let format = Self::detect_format(archive)?;
        if format == FormatId::Mpch {
            return mpch::info_mpch(archive);
        }
        if format == FormatId::SevenZ {
            return sevenz_format::info_7z(archive);
        }
        let file_size = fs::metadata(archive)?.len();
        let entries = Self::list(archive)?;
        let encrypted = entries.iter().any(|e| e.encrypted);
        let cipher = if encrypted && format == FormatId::Zip {
            CipherId::WinZipAes256
        } else {
            CipherId::None
        };
        let mut codec_map: HashMap<CodecId, usize> = HashMap::new();
        let mut total_uncompressed = 0u64;
        let mut total_compressed = 0u64;
        for e in &entries {
            if !e.is_dir {
                *codec_map.entry(e.codec).or_insert(0) += 1;
                total_uncompressed += e.uncompressed_size;
                total_compressed += e.compressed_size;
            }
        }
        let ratio_pct = if total_uncompressed > 0 {
            (file_size as f64 / total_uncompressed as f64) * 100.0
        } else {
            100.0
        };
        let mut codec_counts: Vec<(CodecId, usize)> = codec_map.into_iter().collect();
        codec_counts.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        let seekable = matches!(format, FormatId::Zip | FormatId::SingleSeekableZst)
            || (format == FormatId::SingleZst && seekable_zstd::is_seekable_zst(archive));

        Ok(ArchiveInfo {
            format,
            file_size,
            entry_count: entries.len(),
            total_uncompressed,
            total_compressed,
            ratio_pct,
            align_4k: false,
            seekable,
            block_count: None,
            codec_counts,
            encrypted,
            cipher,
        })
    }

    /// Train a Zstd compression dictionary from all files inside `samples_dir`.
    pub fn train_dict(samples_dir: &Path, dict_out: &Path, max_dict_size: usize) -> Result<usize> {
        let mut samples = Vec::new();
        let mut total = 0usize;
        const MAX_SAMPLE_BYTES: usize = 64 * 1024;
        const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;

        for dent in WalkDir::new(samples_dir)
            .follow_links(false)
            .sort_by_file_name()
        {
            let dent = dent.map_err(|e| FastArcError::Io(std::io::Error::other(e)))?;
            if !dent.file_type().is_file() {
                continue;
            }
            let mut data = fs::read(dent.path())?;
            if data.is_empty() {
                continue;
            }
            if data.len() > MAX_SAMPLE_BYTES {
                data.truncate(MAX_SAMPLE_BYTES);
            }
            total += data.len();
            samples.push(data);
            if total >= MAX_TOTAL_BYTES {
                break;
            }
        }
        let dict = zstd_codec::train_zstd_dict(&samples, max_dict_size)?;
        if let Some(parent) = dict_out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(dict_out, &dict)?;
        Ok(dict.len())
    }
}
