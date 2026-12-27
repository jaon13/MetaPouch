//! Pure-Rust ISO 9660 / Joliet / Rock Ridge image listing, extraction, testing, and preview
//! via `hadris-iso`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use hadris_iso::directory::DirectoryRef;
use hadris_iso::file::EntryType;
use hadris_iso::read::{DirEntry, IsoImage};

use crate::error::{FastArcError, Result};
use crate::io_util::{build_filter_set, matches_filter, sanitize_archive_path};
use crate::types::{
    CancelToken, CodecId, EntryMeta, ExtractOptions, FormatId, OperationStats, ProgressEvent,
    ProgressSink,
};

struct IsoEntryInfo {
    path: String,
    is_dir: bool,
    size: u64,
    entry: DirEntry,
}

fn ensure_dir_local(created: &mut HashSet<PathBuf>, dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() || created.contains(dir) {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    created.insert(dir.to_path_buf());
    Ok(())
}

fn decode_iso_name(entry: &DirEntry, is_joliet: bool) -> String {
    let raw = if let Some(ref rrip) = entry.rrip
        && let Some(ref nm) = rrip.alternate_name
    {
        nm.clone()
    } else if is_joliet {
        let bytes = entry.record.name();
        if bytes.len().is_multiple_of(2) {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            String::from_utf16(&units)
                .unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned())
        } else {
            String::from_utf8_lossy(bytes).into_owned()
        }
    } else {
        entry.display_name().into_owned()
    };

    let cleaned: String = raw.chars().filter(|c| *c != '\0').collect();
    match cleaned.rsplit_once(';') {
        Some((base, ver)) if !ver.is_empty() && ver.bytes().all(|b| b.is_ascii_digit()) => {
            base.to_owned()
        }
        _ => cleaned,
    }
}

fn is_dot_entry(entry: &DirEntry) -> bool {
    let name = entry.name();
    name == [0] || name == [1] || name == b"." || name == b".."
}

fn open_iso(archive_path: &Path) -> Result<(IsoImage<BufReader<File>>, bool)> {
    let reader = BufReader::with_capacity(256 * 1024, File::open(archive_path)?);
    let image = IsoImage::open(reader)
        .map_err(|e| FastArcError::InvalidArchive(format!("ISO open error: {e}")))?;
    let root = image.root_dirs().try_best_choice().ok_or_else(|| {
        FastArcError::InvalidArchive("ISO image has no root directory".to_owned())
    })?;
    let is_joliet = matches!(root.entry_type(), EntryType::Joliet { .. });
    Ok((image, is_joliet))
}

fn collect_iso_entries(
    image: &IsoImage<BufReader<File>>,
    dir_ref: DirectoryRef,
    prefix: &str,
    is_joliet: bool,
    depth: usize,
    out: &mut Vec<IsoEntryInfo>,
) -> Result<()> {
    if depth > 64 {
        return Err(FastArcError::InvalidArchive(
            "ISO directory nesting depth exceeds limit".to_owned(),
        ));
    }
    let dir = image.open_dir(dir_ref);
    let entries = dir
        .read_entries()
        .map_err(|e| FastArcError::InvalidArchive(format!("ISO directory read error: {e}")))?;
    for entry in entries {
        if is_dot_entry(&entry) {
            continue;
        }
        let name = decode_iso_name(&entry, is_joliet);
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        let full_path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let is_dir = entry.is_directory();
        let size = if is_dir { 0 } else { entry.total_size() };
        let child_dir = if is_dir {
            Some(
                entry
                    .as_dir_ref(image)
                    .map_err(|e| FastArcError::InvalidArchive(format!("ISO dir ref error: {e}")))?,
            )
        } else {
            None
        };
        out.push(IsoEntryInfo {
            path: full_path.clone(),
            is_dir,
            size,
            entry,
        });
        if let Some(sub_ref) = child_dir {
            collect_iso_entries(image, sub_ref, &full_path, is_joliet, depth + 1, out)?;
        }
    }
    Ok(())
}

fn list_all(archive_path: &Path) -> Result<(IsoImage<BufReader<File>>, Vec<IsoEntryInfo>)> {
    let (image, is_joliet) = open_iso(archive_path)?;
    let root = image.root_dirs().try_best_choice().ok_or_else(|| {
        FastArcError::InvalidArchive("ISO image has no root directory".to_owned())
    })?;
    let mut entries = Vec::new();
    collect_iso_entries(&image, root.dir_ref(), "", is_joliet, 0, &mut entries)?;
    Ok((image, entries))
}

fn stream_iso_entry(
    image: &IsoImage<BufReader<File>>,
    entry: &DirEntry,
    writer: &mut dyn Write,
    buf: &mut [u8],
    max_bytes: Option<u64>,
) -> Result<u64> {
    let header = entry.header();
    if header.file_unit_size != 0 || header.interleave_gap_size != 0 {
        return Err(FastArcError::UnsupportedCodec(
            "interleaved ISO files are not supported".to_owned(),
        ));
    }
    let mut written = 0u64;
    let cap = max_bytes.unwrap_or(u64::MAX);
    for extent in entry.extents() {
        if written >= cap {
            break;
        }
        let mut remaining = (extent.length as u64).min(cap - written);
        let mut offset = extent.sector.0 as u64 * 2048;
        while remaining > 0 {
            let chunk = remaining.min(buf.len() as u64) as usize;
            image
                .read_bytes_at(offset, &mut buf[..chunk])
                .map_err(|e| FastArcError::InvalidArchive(format!("ISO read error: {e}")))?;
            writer.write_all(&buf[..chunk])?;
            offset += chunk as u64;
            remaining -= chunk as u64;
            written += chunk as u64;
        }
    }
    Ok(written)
}

/// List all entries inside an `.iso` image (ISO 9660 / Joliet / Rock Ridge).
pub fn list_iso(archive_path: &Path) -> Result<Vec<EntryMeta>> {
    let (_image, entries) = list_all(archive_path)?;
    Ok(entries
        .into_iter()
        .map(|e| EntryMeta {
            path: e.path,
            is_dir: e.is_dir,
            uncompressed_size: e.size,
            compressed_size: e.size,
            codec: CodecId::Store,
            modified_unix_secs: None,
            unix_mode: None,
            checksum_hex: None,
            encrypted: false,
        })
        .collect())
}

/// Extract files and directories from an `.iso` image with Zip Slip sanitization.
pub fn extract_iso(
    archive_path: &Path,
    out_dir: &Path,
    opts: &ExtractOptions,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let (image, entries) = list_all(archive_path)?;
    let filter_set = build_filter_set(opts.filter_entries.as_deref());
    let mut created_dirs = HashSet::new();
    ensure_dir_local(&mut created_dirs, out_dir)?;
    let mut buf = vec![0u8; 256 * 1024];

    let total = entries.len() as u64;
    let mut files_done = 0u64;
    let mut bytes_out = 0u64;

    for info in &entries {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        if !matches_filter(&info.path, filter_set.as_ref()) {
            continue;
        }
        let rel = sanitize_archive_path(&info.path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let dest = out_dir.join(&rel);
        if info.is_dir {
            ensure_dir_local(&mut created_dirs, &dest)?;
            continue;
        }
        if !opts.overwrite && dest.exists() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            ensure_dir_local(&mut created_dirs, parent)?;
        }
        let mut out_file = File::create(&dest)?;
        let copied = stream_iso_entry(&image, &info.entry, &mut out_file, &mut buf, None)?;
        bytes_out += copied;
        files_done += 1;
        if files_done.is_multiple_of(64) || files_done == total {
            progress.on_progress(&ProgressEvent {
                files_done,
                files_total: Some(total),
                bytes_done: bytes_out,
                bytes_total: None,
                current_entry: info.path.clone(),
            });
        }
    }

    Ok(OperationStats::finish(
        FormatId::Iso,
        files_done,
        bytes_out,
        archive_size,
        started,
    ))
}

/// Test readability of all file extents in an `.iso` image.
pub fn test_iso(
    archive_path: &Path,
    progress: &dyn ProgressSink,
    cancel: &CancelToken,
) -> Result<OperationStats> {
    let started = Instant::now();
    let archive_size = fs::metadata(archive_path)?.len();
    let (image, entries) = list_all(archive_path)?;
    let mut sink = std::io::sink();
    let mut buf = vec![0u8; 256 * 1024];

    let total = entries.len() as u64;
    let mut files_done = 0u64;
    let mut bytes_read = 0u64;

    for info in &entries {
        if cancel.is_cancelled() {
            return Err(FastArcError::Cancelled);
        }
        if info.is_dir {
            continue;
        }
        bytes_read += stream_iso_entry(&image, &info.entry, &mut sink, &mut buf, None)?;
        files_done += 1;
        if files_done.is_multiple_of(64) || files_done == total {
            progress.on_progress(&ProgressEvent {
                files_done,
                files_total: Some(total),
                bytes_done: bytes_read,
                bytes_total: None,
                current_entry: info.path.clone(),
            });
        }
    }

    Ok(OperationStats::finish(
        FormatId::Iso,
        files_done,
        bytes_read,
        archive_size,
        started,
    ))
}

/// Read up to `max_bytes` of a single entry from an `.iso` image.
pub fn read_iso_entry_preview(
    archive_path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let target = entry_path.replace('\\', "/");
    let (image, entries) = list_all(archive_path)?;
    let Some(info) = entries.iter().find(|e| e.path == target) else {
        return Err(FastArcError::InvalidArchive(format!(
            "entry not found: '{entry_path}'"
        )));
    };
    if info.is_dir || max_bytes == 0 {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(max_bytes.min(64 * 1024));
    let mut buf = vec![0u8; max_bytes.min(64 * 1024)];
    let _n = stream_iso_entry(
        &image,
        &info.entry,
        &mut out,
        &mut buf,
        Some(max_bytes as u64),
    )?;
    Ok(out)
}

/// Check whether an offset `0x8001` in `path` carries the ISO 9660 primary volume signature `CD001`.
#[must_use]
pub fn has_iso9660_magic(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    if f.seek(SeekFrom::Start(0x8001)).is_err() {
        return false;
    }
    let mut sig = [0u8; 5];
    f.read_exact(&mut sig).is_ok() && &sig == b"CD001"
}
