use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use fastarc_core::CancelToken;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType as ResizeFilter;
use image::metadata::Orientation;
use image::{
    DynamicImage, ExtendedColorType, GenericImageView, ImageDecoder, ImageEncoder, ImageFormat,
    ImageReader,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const SUPPORTED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "png", "webp", "bmp", "gif"];

/// Target container format for Image Diet re-encoding.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ImageDietFormat {
    /// Keep transparent images as lossless PNG/WebP and encode opaque photos as JPEG.
    #[default]
    Auto,
    Jpeg,
    WebP,
    Png,
}

impl ImageDietFormat {
    #[allow(dead_code)]
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Auto | Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Png => "png",
        }
    }
}

/// Optional maximum dimension applied with aspect-preserving Lanczos3 downscaling.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ImageMaxDim {
    Original,
    Px2560,
    #[default]
    Px1920,
    Px1280,
}

impl ImageMaxDim {
    #[allow(dead_code)]
    #[must_use]
    pub const fn max_pixels(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::Px2560 => Some(2560),
            Self::Px1920 => Some(1920),
            Self::Px1280 => Some(1280),
        }
    }
}

const fn default_true() -> bool {
    true
}

/// User-configurable options for batch image optimization and metadata stripping.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageDietOptions {
    pub format: ImageDietFormat,
    /// JPEG encoder quality in `1..=100` (default `82`).
    pub quality: u8,
    pub max_dim: ImageMaxDim,
    /// When `true`, re-encoding always runs so EXIF/GPS/private chunks are guaranteed stripped.
    pub strip_exif: bool,
    /// When `false`, writes to a collision-safe `<stem>_diet.<ext>` file next to the source.
    pub overwrite_original: bool,
    /// When `true` and `strip_exif` is `false`, keep original bytes if re-encoding does not
    /// shrink a same-format, same-dimension image.
    #[serde(default = "default_true")]
    pub keep_original_if_larger: bool,
}

impl Default for ImageDietOptions {
    fn default() -> Self {
        Self {
            format: ImageDietFormat::Auto,
            quality: 82,
            max_dim: ImageMaxDim::Px1920,
            strip_exif: true,
            overwrite_original: false,
            keep_original_if_larger: true,
        }
    }
}

/// Outcome record for a single image processed by [`optimize_images`].
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDietItemResult {
    pub input_path: PathBuf,
    pub output_path: PathBuf,
    pub original_bytes: u64,
    pub output_bytes: u64,
    pub original_width: u32,
    pub original_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub output_format: ImageDietFormat,
    pub kept_original: bool,
    pub error: Option<String>,
}

/// Aggregated statistics for a batch [`optimize_images`] run.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ImageDietSummary {
    pub total_files: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub kept_original_count: usize,
    pub cancelled: bool,
    pub original_bytes: u64,
    pub output_bytes: u64,
    pub items: Vec<ImageDietItemResult>,
}

impl ImageDietSummary {
    /// Positive value indicates bytes saved; negative indicates output grew.
    #[allow(dead_code)]
    #[must_use]
    pub fn bytes_saved(&self) -> i64 {
        let orig = i64::try_from(self.original_bytes).unwrap_or(i64::MAX);
        let out = i64::try_from(self.output_bytes).unwrap_or(i64::MAX);
        orig.saturating_sub(out)
    }
}

/// Summary of JPEG APP1 EXIF privacy metadata detected across a batch of images.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExifPrivacyAudit {
    pub scanned_files: usize,
    pub gps_files: usize,
    pub camera_files: usize,
    pub datetime_files: usize,
}

/// Before/after RGBA8 preview buffers and exact byte counts for a single image optimization.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ImageLoupePreview {
    pub input_path: PathBuf,
    pub width: usize,
    pub height: usize,
    pub orig_rgba: Vec<u8>,
    pub diet_rgba: Vec<u8>,
    pub orig_bytes: u64,
    pub diet_bytes: u64,
}

const MAX_JPEG_MARKERS: usize = 512;
const MAX_JPEG_RESYNC_BYTES: usize = 65_536;

#[derive(Debug, Clone, Copy, Default)]
struct ExifPrivacyFlags {
    gps: bool,
    camera: bool,
    datetime: bool,
}

impl ExifPrivacyFlags {
    const fn merge(&mut self, other: Self) {
        self.gps |= other.gps;
        self.camera |= other.camera;
        self.datetime |= other.datetime;
    }

    const fn all_set(self) -> bool {
        self.gps && self.camera && self.datetime
    }
}

/// Scans readable files for JPEG APP1 EXIF privacy tags:
/// `0x8825` (GPSInfo), `0x010F`/`0x0110` (Make/Model), and `0x0132` (DateTime),
/// with an ASCII `GPS` fallback on non-TIFF APP1 Exif segments.
#[allow(dead_code)]
#[must_use]
pub fn audit_exif_privacy(paths: &[PathBuf]) -> ExifPrivacyAudit {
    let mut audit = ExifPrivacyAudit::default();
    for path in paths {
        let Some(flags) = scan_file_exif_privacy(path) else {
            continue;
        };
        audit.scanned_files += 1;
        if flags.gps {
            audit.gps_files += 1;
        }
        if flags.camera {
            audit.camera_files += 1;
        }
        if flags.datetime {
            audit.datetime_files += 1;
        }
    }
    audit
}

fn scan_file_exif_privacy(path: &Path) -> Option<ExifPrivacyFlags> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut flags = ExifPrivacyFlags::default();

    let mut soi = [0_u8; 2];
    if reader.read_exact(&mut soi).is_err() || soi != [0xFF, 0xD8] {
        return Some(flags);
    }

    for _ in 0..MAX_JPEG_MARKERS {
        let mut byte = [0_u8; 1];
        let mut skipped = 0_usize;
        loop {
            if reader.read_exact(&mut byte).is_err() {
                return Some(flags);
            }
            if byte[0] == 0xFF {
                break;
            }
            skipped += 1;
            if skipped >= MAX_JPEG_RESYNC_BYTES {
                return Some(flags);
            }
        }
        while byte[0] == 0xFF {
            if reader.read_exact(&mut byte).is_err() {
                return Some(flags);
            }
        }
        let marker = byte[0];

        match marker {
            // Start of scan, end of image, or byte-stuffed zero: metadata segments ended.
            0xDA | 0xD9 | 0x00 => return Some(flags),
            // Standalone markers without a length field.
            0x01 | 0xD0..=0xD8 => continue,
            _ => {}
        }

        let mut len_buf = [0_u8; 2];
        if reader.read_exact(&mut len_buf).is_err() {
            return Some(flags);
        }
        let seg_len = usize::from(u16::from_be_bytes(len_buf));
        if seg_len < 2 {
            return Some(flags);
        }
        let payload_len = seg_len - 2;

        if marker == 0xE1 && payload_len >= 6 {
            let mut payload = vec![0_u8; payload_len];
            if reader.read_exact(&mut payload).is_err() {
                return Some(flags);
            }
            flags.merge(scan_app1_exif_privacy(&payload));
            if flags.all_set() {
                return Some(flags);
            }
        } else {
            let Ok(skip) = i64::try_from(payload_len) else {
                return Some(flags);
            };
            if reader.seek(SeekFrom::Current(skip)).is_err() {
                return Some(flags);
            }
        }
    }

    Some(flags)
}

fn scan_app1_exif_privacy(payload: &[u8]) -> ExifPrivacyFlags {
    let Some(after_header) = payload.strip_prefix(b"Exif\0\0") else {
        return ExifPrivacyFlags::default();
    };
    if let Some(flags) = parse_tiff_privacy(after_header) {
        return flags;
    }
    ExifPrivacyFlags {
        gps: after_header.windows(3).any(|w| w == b"GPS"),
        camera: false,
        datetime: false,
    }
}

/// Decodes `path` with EXIF orientation baked, re-encodes using `maybe_resize` + `encode_image`,
/// decodes the encoded bytes back, and returns identical-size RGBA8 buffers bounded by
/// `max_preview_px`.
#[allow(dead_code)]
pub fn build_loupe_preview(
    path: &Path,
    opts: &ImageDietOptions,
    max_preview_px: u32,
) -> Result<ImageLoupePreview, String> {
    let raw_bytes =
        fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let orig_bytes = u64::try_from(raw_bytes.len()).unwrap_or(u64::MAX);

    let (_, mut decoded, decoder_orientation) = decode_image_with_orientation(&raw_bytes, path)?;
    let orientation = resolve_orientation(&raw_bytes, decoder_orientation);
    drop(raw_bytes);

    if orientation != Orientation::NoTransforms {
        decoded.apply_orientation(orientation);
    }

    let (orig_w, orig_h) = decoded.dimensions();
    if orig_w == 0 || orig_h == 0 {
        return Err(format!(
            "decoded image has zero dimensions: {}",
            path.display()
        ));
    }

    let limit = max_preview_px.max(1);
    let orig_preview = if orig_w <= limit && orig_h <= limit {
        decoded.to_rgba8()
    } else {
        decoded
            .resize(limit, limit, ResizeFilter::Lanczos3)
            .to_rgba8()
    };
    let (preview_w, preview_h) = orig_preview.dimensions();

    let has_alpha = image_has_transparency(&decoded);
    let output_format = resolve_output_format(opts.format, path, has_alpha);
    let resized = maybe_resize(decoded, opts.max_dim);
    let encoded = encode_image(&resized, output_format, opts.quality, has_alpha)?;
    let diet_bytes = u64::try_from(encoded.len()).unwrap_or(u64::MAX);

    let mut diet_reader = ImageReader::new(Cursor::new(&encoded));
    diet_reader.set_format(image_format_for_diet(output_format));
    let diet_decoded = diet_reader.decode().map_err(|e| {
        format!(
            "failed to decode optimized preview for {}: {e}",
            path.display()
        )
    })?;

    let diet_preview = if diet_decoded.dimensions() == (preview_w, preview_h) {
        diet_decoded.to_rgba8()
    } else {
        diet_decoded
            .resize_exact(preview_w, preview_h, ResizeFilter::Lanczos3)
            .to_rgba8()
    };

    let width = usize::try_from(preview_w).map_err(|_| "preview width overflow".to_string())?;
    let height = usize::try_from(preview_h).map_err(|_| "preview height overflow".to_string())?;

    Ok(ImageLoupePreview {
        input_path: path.to_path_buf(),
        width,
        height,
        orig_rgba: orig_preview.into_raw(),
        diet_rgba: diet_preview.into_raw(),
        orig_bytes,
        diet_bytes,
    })
}

const fn image_format_for_diet(format: ImageDietFormat) -> ImageFormat {
    match format {
        ImageDietFormat::Auto | ImageDietFormat::Jpeg => ImageFormat::Jpeg,
        ImageDietFormat::Png => ImageFormat::Png,
        ImageDietFormat::WebP => ImageFormat::WebP,
    }
}

/// Returns `true` when `path` has a supported raster image extension (case-insensitive).
#[allow(dead_code)]
#[must_use]
pub fn is_supported_image_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    SUPPORTED_EXTENSIONS
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

/// Re-encodes a batch of images in parallel using `rayon`, baking EXIF orientation into pixels,
/// stripping EXIF/GPS/private metadata chunks when enabled, and writing each output via an atomic
/// same-directory temp file rename.
#[allow(dead_code)]
pub fn optimize_images(
    paths: &[PathBuf],
    opts: &ImageDietOptions,
    cancel: &CancelToken,
) -> Result<ImageDietSummary, String> {
    optimize_images_with_progress(paths, opts, cancel, |_, _, _| {})
}

/// Re-encodes a batch of images in parallel using `rayon`, invoking `on_progress(done, total, name)`
/// as each image finishes.
#[allow(dead_code)]
pub fn optimize_images_with_progress<F>(
    paths: &[PathBuf],
    opts: &ImageDietOptions,
    cancel: &CancelToken,
    on_progress: F,
) -> Result<ImageDietSummary, String>
where
    F: Fn(usize, usize, &str) + Sync,
{
    if paths.is_empty() {
        return Ok(ImageDietSummary::default());
    }

    let total = paths.len();
    let completed = AtomicUsize::new(0);
    let cancelled_flag = AtomicBool::new(false);
    let reserved_paths = Mutex::new(HashSet::<String>::new());

    let outcomes: Vec<Option<ImageDietItemResult>> = paths
        .par_iter()
        .map(|input_path| {
            if cancel.is_cancelled() {
                cancelled_flag.store(true, Ordering::Release);
                return None;
            }
            let result = process_single_image(input_path, opts, cancel, &reserved_paths);
            let item = match result {
                Ok(Some(item)) => Some(item),
                Ok(None) => {
                    cancelled_flag.store(true, Ordering::Release);
                    return None;
                }
                Err(msg) => Some(ImageDietItemResult {
                    input_path: input_path.clone(),
                    output_path: PathBuf::new(),
                    original_bytes: fs::metadata(input_path).map(|m| m.len()).unwrap_or(0),
                    output_bytes: 0,
                    original_width: 0,
                    original_height: 0,
                    output_width: 0,
                    output_height: 0,
                    output_format: opts.format,
                    kept_original: false,
                    error: Some(msg),
                }),
            };
            let entry_name = input_path
                .file_name()
                .and_then(|s| s.to_str())
                .map_or_else(|| input_path.to_string_lossy(), std::borrow::Cow::Borrowed);
            let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
            on_progress(done, total, entry_name.as_ref());
            item
        })
        .collect();

    let mut summary = ImageDietSummary {
        total_files: total,
        cancelled: cancelled_flag.load(Ordering::Acquire),
        ..ImageDietSummary::default()
    };

    for item in outcomes.into_iter().flatten() {
        if item.error.is_some() {
            summary.failed += 1;
        } else {
            summary.succeeded += 1;
            if item.kept_original {
                summary.kept_original_count += 1;
            }
            summary.original_bytes = summary.original_bytes.saturating_add(item.original_bytes);
            summary.output_bytes = summary.output_bytes.saturating_add(item.output_bytes);
        }
        summary.items.push(item);
    }

    Ok(summary)
}

fn process_single_image(
    input_path: &Path,
    opts: &ImageDietOptions,
    cancel: &CancelToken,
    reserved_paths: &Mutex<HashSet<String>>,
) -> Result<Option<ImageDietItemResult>, String> {
    let raw_bytes = fs::read(input_path)
        .map_err(|e| format!("failed to read {}: {e}", input_path.display()))?;
    let original_bytes = u64::try_from(raw_bytes.len()).unwrap_or(u64::MAX);

    let (source_format, mut decoded, decoder_orientation) =
        decode_image_with_orientation(&raw_bytes, input_path)?;

    if cancel.is_cancelled() {
        return Ok(None);
    }

    let orientation = resolve_orientation(&raw_bytes, decoder_orientation);
    if orientation != Orientation::NoTransforms {
        decoded.apply_orientation(orientation);
    }

    let (original_width, original_height) = decoded.dimensions();
    let has_alpha = image_has_transparency(&decoded);
    let output_format = resolve_output_format(opts.format, input_path, has_alpha);

    let resized = maybe_resize(decoded, opts.max_dim);
    let (output_width, output_height) = resized.dimensions();

    if cancel.is_cancelled() {
        return Ok(None);
    }

    let encoded = encode_image(&resized, output_format, opts.quality, has_alpha)?;

    if cancel.is_cancelled() {
        return Ok(None);
    }

    let encoded_len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
    let keep_original = !opts.strip_exif
        && opts.keep_original_if_larger
        && encoded_len >= original_bytes
        && format_matches_source(output_format, source_format)
        && output_width == original_width
        && output_height == original_height;

    let output_path = reserve_output_path(
        input_path,
        output_format,
        opts.overwrite_original,
        reserved_paths,
    )?;

    let (payload, output_bytes) = if keep_original {
        (raw_bytes.as_slice(), original_bytes)
    } else {
        (encoded.as_slice(), encoded_len)
    };

    if !(keep_original && path_reservation_key(&output_path) == path_reservation_key(input_path)) {
        write_file_atomic(&output_path, payload)?;
    }

    Ok(Some(ImageDietItemResult {
        input_path: input_path.to_path_buf(),
        output_path,
        original_bytes,
        output_bytes,
        original_width,
        original_height,
        output_width,
        output_height,
        output_format,
        kept_original: keep_original,
        error: None,
    }))
}

fn decode_image_with_orientation(
    raw_bytes: &[u8],
    input_path: &Path,
) -> Result<(Option<ImageFormat>, DynamicImage, Option<Orientation>), String> {
    let guessed = ImageReader::new(Cursor::new(raw_bytes))
        .with_guessed_format()
        .map_err(|e| format!("failed to detect format for {}: {e}", input_path.display()))?;
    let reader = if guessed.format().is_some() {
        guessed
    } else if let Ok(fmt) = ImageFormat::from_path(input_path) {
        let mut fallback = ImageReader::new(Cursor::new(raw_bytes));
        fallback.set_format(fmt);
        fallback
    } else {
        guessed
    };
    let source_format = reader.format();
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("failed to open decoder for {}: {e}", input_path.display()))?;
    let decoder_orientation = decoder.orientation().ok();
    let decoded = DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("failed to decode {}: {e}", input_path.display()))?;
    Ok((source_format, decoded, decoder_orientation))
}

fn format_matches_source(
    output_format: ImageDietFormat,
    source_format: Option<ImageFormat>,
) -> bool {
    matches!(
        (output_format, source_format),
        (ImageDietFormat::Jpeg, Some(ImageFormat::Jpeg))
            | (ImageDietFormat::Png, Some(ImageFormat::Png))
            | (ImageDietFormat::WebP, Some(ImageFormat::WebP))
    )
}

fn resolve_orientation(raw_bytes: &[u8], decoder_orientation: Option<Orientation>) -> Orientation {
    let app1_orientation = parse_jpeg_exif_orientation(raw_bytes).and_then(Orientation::from_exif);
    match app1_orientation {
        Some(orient) if orient != Orientation::NoTransforms => orient,
        _ => decoder_orientation.unwrap_or(Orientation::NoTransforms),
    }
}

/// Pure-Rust parser for JPEG APP1 EXIF TIFF IFD0 `0x0112` Orientation tag (`1..=8`).
/// Supports both little-endian (`II`) and big-endian (`MM`) TIFF headers.
fn parse_jpeg_exif_orientation(bytes: &[u8]) -> Option<u8> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }

    let mut pos = 2_usize;
    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos] != 0xFF {
            pos += 1;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            return None;
        }
        let marker = bytes[pos];
        pos += 1;

        match marker {
            // Start of scan or end of image: metadata segments are finished.
            0xDA | 0xD9 | 0x00 => return None,
            // Standalone markers without length field.
            0x01 | 0xD0..=0xD8 => continue,
            _ => {}
        }

        let len_end = pos.checked_add(2)?;
        if len_end > bytes.len() {
            return None;
        }
        let seg_len = usize::from(u16::from_be_bytes([bytes[pos], bytes[pos + 1]]));
        if seg_len < 2 {
            return None;
        }
        let payload_len = seg_len - 2;
        let payload_end = len_end.checked_add(payload_len)?;
        if payload_end > bytes.len() {
            return None;
        }

        if marker == 0xE1 {
            let payload = &bytes[len_end..payload_end];
            if let Some(tiff) = payload.strip_prefix(b"Exif\0\0")
                && let Some(orient) = parse_tiff_orientation(tiff)
            {
                return Some(orient);
            }
        }

        pos = payload_end;
    }

    None
}

struct TiffHeader {
    is_le: bool,
    entries_start: usize,
    entry_count: usize,
}

fn parse_tiff_header(tiff: &[u8]) -> Option<TiffHeader> {
    if tiff.len() < 8 {
        return None;
    }
    let is_le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let magic = read_u16_tiff(tiff, 2, is_le)?;
    if magic != 0x002A {
        return None;
    }
    let ifd0_offset = usize::try_from(read_u32_tiff(tiff, 4, is_le)?).ok()?;
    let entry_count = usize::from(read_u16_tiff(tiff, ifd0_offset, is_le)?);
    let entries_start = ifd0_offset.checked_add(2)?;
    Some(TiffHeader {
        is_le,
        entries_start,
        entry_count,
    })
}

fn parse_tiff_orientation(tiff: &[u8]) -> Option<u8> {
    let header = parse_tiff_header(tiff)?;
    for i in 0..header.entry_count {
        let entry_offset = header.entries_start.checked_add(i.checked_mul(12)?)?;
        if entry_offset.checked_add(12)? > tiff.len() {
            return None;
        }
        let tag = read_u16_tiff(tiff, entry_offset, header.is_le)?;
        if tag == 0x0112 {
            let field_type = read_u16_tiff(tiff, entry_offset + 2, header.is_le)?;
            let count = read_u32_tiff(tiff, entry_offset + 4, header.is_le)?;
            if field_type == 3 && count == 1 {
                let value = read_u16_tiff(tiff, entry_offset + 8, header.is_le)?;
                if (1..=8).contains(&value) {
                    return u8::try_from(value).ok();
                }
            }
            return None;
        }
    }

    None
}

fn parse_tiff_privacy(tiff: &[u8]) -> Option<ExifPrivacyFlags> {
    let header = parse_tiff_header(tiff)?;
    let mut flags = ExifPrivacyFlags::default();

    for i in 0..header.entry_count {
        let Some(entry_offset) = header.entries_start.checked_add(i.saturating_mul(12)) else {
            break;
        };
        let Some(entry_end) = entry_offset.checked_add(12) else {
            break;
        };
        if entry_end > tiff.len() {
            break;
        }
        let Some(tag) = read_u16_tiff(tiff, entry_offset, header.is_le) else {
            break;
        };
        match tag {
            0x8825 => flags.gps = true,
            0x010F | 0x0110 => flags.camera = true,
            0x0132 => flags.datetime = true,
            _ => {}
        }
        if flags.all_set() {
            break;
        }
    }

    Some(flags)
}

fn read_u16_tiff(buf: &[u8], offset: usize, is_le: bool) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let slice = buf.get(offset..end)?;
    let arr = [slice[0], slice[1]];
    Some(if is_le {
        u16::from_le_bytes(arr)
    } else {
        u16::from_be_bytes(arr)
    })
}

fn read_u32_tiff(buf: &[u8], offset: usize, is_le: bool) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = buf.get(offset..end)?;
    let arr = [slice[0], slice[1], slice[2], slice[3]];
    Some(if is_le {
        u32::from_le_bytes(arr)
    } else {
        u32::from_be_bytes(arr)
    })
}

fn resolve_output_format(
    requested: ImageDietFormat,
    input_path: &Path,
    has_alpha: bool,
) -> ImageDietFormat {
    match requested {
        ImageDietFormat::Auto => {
            if has_alpha {
                let is_webp = input_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("webp"));
                if is_webp {
                    ImageDietFormat::WebP
                } else {
                    ImageDietFormat::Png
                }
            } else {
                ImageDietFormat::Jpeg
            }
        }
        explicit => explicit,
    }
}

fn maybe_resize(img: DynamicImage, max_dim: ImageMaxDim) -> DynamicImage {
    let Some(limit) = max_dim.max_pixels() else {
        return img;
    };
    let (w, h) = img.dimensions();
    if w <= limit && h <= limit {
        return img;
    }
    img.resize(limit, limit, ResizeFilter::Lanczos3)
}

fn image_has_transparency(img: &DynamicImage) -> bool {
    match img {
        DynamicImage::ImageRgba8(buf) => buf.pixels().any(|p| p[3] < u8::MAX),
        DynamicImage::ImageLumaA8(buf) => buf.pixels().any(|p| p[1] < u8::MAX),
        DynamicImage::ImageRgba16(buf) => buf.pixels().any(|p| p[3] < u16::MAX),
        DynamicImage::ImageLumaA16(buf) => buf.pixels().any(|p| p[1] < u16::MAX),
        DynamicImage::ImageRgba32F(buf) => buf.pixels().any(|p| p[3] < 1.0),
        _ => false,
    }
}

fn encode_image(
    img: &DynamicImage,
    format: ImageDietFormat,
    quality: u8,
    has_alpha: bool,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    match format {
        ImageDietFormat::Auto | ImageDietFormat::Jpeg => {
            let rgb = img.to_rgb8();
            let mut encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
            encoder
                .encode_image(&rgb)
                .map_err(|e| format!("jpeg encode failed: {e}"))?;
        }
        ImageDietFormat::Png => {
            let encoder =
                PngEncoder::new_with_quality(&mut out, CompressionType::Best, PngFilter::Adaptive);
            if has_alpha {
                let rgba = img.to_rgba8();
                encoder
                    .write_image(
                        rgba.as_raw(),
                        rgba.width(),
                        rgba.height(),
                        ExtendedColorType::Rgba8,
                    )
                    .map_err(|e| format!("png encode failed: {e}"))?;
            } else {
                let rgb = img.to_rgb8();
                encoder
                    .write_image(
                        rgb.as_raw(),
                        rgb.width(),
                        rgb.height(),
                        ExtendedColorType::Rgb8,
                    )
                    .map_err(|e| format!("png encode failed: {e}"))?;
            }
        }
        ImageDietFormat::WebP => {
            let encoder = WebPEncoder::new_lossless(&mut out);
            if has_alpha {
                let rgba = img.to_rgba8();
                encoder
                    .write_image(
                        rgba.as_raw(),
                        rgba.width(),
                        rgba.height(),
                        ExtendedColorType::Rgba8,
                    )
                    .map_err(|e| format!("webp encode failed: {e}"))?;
            } else {
                let rgb = img.to_rgb8();
                encoder
                    .write_image(
                        rgb.as_raw(),
                        rgb.width(),
                        rgb.height(),
                        ExtendedColorType::Rgb8,
                    )
                    .map_err(|e| format!("webp encode failed: {e}"))?;
            }
        }
    }
    Ok(out)
}

fn path_reservation_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if cfg!(windows) {
        raw.to_ascii_lowercase()
    } else {
        raw.into_owned()
    }
}

fn reserve_output_path(
    input_path: &Path,
    format: ImageDietFormat,
    overwrite_original: bool,
    reserved_paths: &Mutex<HashSet<String>>,
) -> Result<PathBuf, String> {
    let parent = input_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("image");
    let ext = format.extension();

    if overwrite_original {
        let candidate = parent.join(format!("{stem}.{ext}"));
        let mut guard = reserved_paths
            .lock()
            .map_err(|_| "output path reservation lock poisoned".to_string())?;
        guard.insert(path_reservation_key(&candidate));
        return Ok(candidate);
    }

    let mut guard = reserved_paths
        .lock()
        .map_err(|_| "output path reservation lock poisoned".to_string())?;

    for idx in 1_u32..=100_000 {
        let name = if idx == 1 {
            format!("{stem}_diet.{ext}")
        } else {
            format!("{stem}_diet_{idx}.{ext}")
        };
        let candidate = parent.join(name);
        let key = path_reservation_key(&candidate);
        if !candidate.exists() && guard.insert(key) {
            return Ok(candidate);
        }
    }

    Err(format!(
        "could not allocate unique output path for {}",
        input_path.display()
    ))
}

fn remove_temp_quietly(path: &Path) {
    if let Err(_ignored) = fs::remove_file(path) {}
}

fn write_file_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let pid = std::process::id();

    let (tmp_path, mut tmp_file) = (0_u32..1000)
        .find_map(|_| {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!(".metapouch_diet_{pid}_{seq}.tmp"));
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
                .ok()
                .map(|file| (candidate, file))
        })
        .ok_or_else(|| format!("failed to create temp file in {}", parent.display()))?;

    if let Err(e) = tmp_file
        .write_all(bytes)
        .and_then(|()| tmp_file.flush())
        .and_then(|()| tmp_file.sync_all())
    {
        drop(tmp_file);
        remove_temp_quietly(&tmp_path);
        return Err(format!(
            "failed to write temp file {}: {e}",
            tmp_path.display()
        ));
    }
    drop(tmp_file);

    if let Err(e) = fs::rename(&tmp_path, dest) {
        remove_temp_quietly(&tmp_path);
        return Err(format!(
            "failed to commit output file {}: {e}",
            dest.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Result<Self, String> {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "metapouch_image_diet_{label}_{}_{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path).map_err(|e| format!("create temp dir failed: {e}"))?;
            Ok(Self(path))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            if let Err(_ignored) = fs::remove_dir_all(&self.0) {}
        }
    }

    fn make_photo_like_rgb(width: u32, height: u32) -> RgbImage {
        RgbImage::from_fn(width, height, |x, y| {
            let r = u8::try_from((x.wrapping_mul(3).wrapping_add(y)) % 256).unwrap_or(0);
            let g = u8::try_from((x.wrapping_add(y.wrapping_mul(5))) % 256).unwrap_or(0);
            let b = u8::try_from((x.wrapping_mul(7) ^ y.wrapping_mul(11)) % 256).unwrap_or(0);
            Rgb([r, g, b])
        })
    }

    fn inject_jpeg_app1_exif(jpeg: &[u8], payload: &[u8]) -> Result<Vec<u8>, String> {
        if jpeg.len() < 2 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
            return Err("not a valid jpeg buffer".to_string());
        }
        let seg_len = u16::try_from(payload.len() + 2).map_err(|_| "payload too large")?;
        let mut out = Vec::with_capacity(jpeg.len() + payload.len() + 4);
        out.extend_from_slice(&jpeg[..2]);
        out.push(0xFF);
        out.push(0xE1); // APP1
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(payload);
        out.extend_from_slice(&jpeg[2..]);
        Ok(out)
    }

    fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    }

    #[test]
    fn is_supported_image_path_matches_common_extensions() {
        for name in [
            "a.jpg", "b.JPEG", "c.jpe", "d.jfif", "e.png", "f.WebP", "g.bmp", "h.gif",
        ] {
            assert!(
                is_supported_image_path(Path::new(name)),
                "expected supported: {name}"
            );
        }
        for name in ["a.zip", "b.mpch", "c.txt", "d.pdf", "e.svg", "noext"] {
            assert!(
                !is_supported_image_path(Path::new(name)),
                "expected unsupported: {name}"
            );
        }
    }

    #[test]
    fn strips_exif_marker_from_jpeg_output() -> Result<(), String> {
        let dir = TestDir::new("exif")?;
        let input = dir.path().join("secret.jpg");
        let img = make_photo_like_rgb(128, 96);

        let mut base_jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut base_jpeg, 95)
            .encode_image(&img)
            .map_err(|e| e.to_string())?;

        let secret = b"Exif\0\0GPS_LAT_37_5665";
        let tainted = inject_jpeg_app1_exif(&base_jpeg, secret)?;
        assert!(contains_subslice(&tainted, secret));
        fs::write(&input, &tainted).map_err(|e| e.to_string())?;

        let opts = ImageDietOptions {
            format: ImageDietFormat::Jpeg,
            quality: 82,
            max_dim: ImageMaxDim::Original,
            strip_exif: true,
            overwrite_original: false,
            keep_original_if_larger: true,
        };
        let summary = optimize_images(&[input], &opts, &CancelToken::new())?;
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.failed, 0);

        let out_bytes = fs::read(&summary.items[0].output_path).map_err(|e| e.to_string())?;
        assert!(!contains_subslice(&out_bytes, secret));
        assert!(!contains_subslice(&out_bytes, b"GPS_LAT_37_5665"));

        let decoded = image::open(&summary.items[0].output_path).map_err(|e| e.to_string())?;
        assert_eq!(decoded.dimensions(), (128, 96));
        Ok(())
    }

    #[test]
    fn resizes_1600x800_to_1280x640() -> Result<(), String> {
        let dir = TestDir::new("resize")?;
        let input = dir.path().join("wide.png");
        let img = make_photo_like_rgb(1600, 800);
        img.save(&input).map_err(|e| e.to_string())?;

        let opts = ImageDietOptions {
            format: ImageDietFormat::Png,
            quality: 82,
            max_dim: ImageMaxDim::Px1280,
            strip_exif: true,
            overwrite_original: false,
            keep_original_if_larger: true,
        };
        let summary = optimize_images(&[input], &opts, &CancelToken::new())?;
        assert_eq!(summary.succeeded, 1);
        let item = &summary.items[0];
        assert_eq!((item.original_width, item.original_height), (1600, 800));
        assert_eq!((item.output_width, item.output_height), (1280, 640));

        let decoded = image::open(&item.output_path).map_err(|e| e.to_string())?;
        assert_eq!(decoded.dimensions(), (1280, 640));
        Ok(())
    }

    #[test]
    fn jpeg_reencode_shrinks_size() -> Result<(), String> {
        let dir = TestDir::new("shrink")?;
        let input = dir.path().join("photo.jpg");
        let img = make_photo_like_rgb(640, 480);

        let mut large_jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut large_jpeg, 100)
            .encode_image(&img)
            .map_err(|e| e.to_string())?;
        fs::write(&input, &large_jpeg).map_err(|e| e.to_string())?;

        let opts = ImageDietOptions {
            format: ImageDietFormat::Jpeg,
            quality: 82,
            max_dim: ImageMaxDim::Original,
            strip_exif: true,
            overwrite_original: false,
            keep_original_if_larger: true,
        };
        let summary = optimize_images(&[input], &opts, &CancelToken::new())?;
        assert_eq!(summary.succeeded, 1);
        let item = &summary.items[0];
        assert!(
            item.output_bytes < item.original_bytes,
            "expected {} < {}",
            item.output_bytes,
            item.original_bytes
        );
        assert!(summary.bytes_saved() > 0);
        Ok(())
    }

    #[test]
    fn auto_keeps_alpha_png_and_converts_opaque_to_jpeg() -> Result<(), String> {
        let dir = TestDir::new("auto")?;
        let alpha_path = dir.path().join("icon.png");
        let opaque_path = dir.path().join("banner.png");

        let alpha_img = RgbaImage::from_fn(32, 32, |x, y| {
            let a = if x < 16 && y < 16 { 0 } else { 255 };
            Rgba([40, 120, 220, a])
        });
        alpha_img.save(&alpha_path).map_err(|e| e.to_string())?;

        let opaque_img = make_photo_like_rgb(64, 64);
        opaque_img.save(&opaque_path).map_err(|e| e.to_string())?;

        let opts = ImageDietOptions::default();
        let summary = optimize_images(&[alpha_path, opaque_path], &opts, &CancelToken::new())?;
        assert_eq!(summary.succeeded, 2);
        assert_eq!(summary.items[0].output_format, ImageDietFormat::Png);
        assert_eq!(summary.items[1].output_format, ImageDietFormat::Jpeg);
        assert_eq!(
            summary.items[0]
                .output_path
                .extension()
                .and_then(|s| s.to_str()),
            Some("png")
        );
        assert_eq!(
            summary.items[1]
                .output_path
                .extension()
                .and_then(|s| s.to_str()),
            Some("jpg")
        );
        Ok(())
    }

    #[test]
    fn collision_safe_output_and_cancel_respected() -> Result<(), String> {
        let dir = TestDir::new("collision")?;
        let input = dir.path().join("sample.jpg");
        let existing = dir.path().join("sample_diet.jpg");
        make_photo_like_rgb(32, 32)
            .save(&input)
            .map_err(|e| e.to_string())?;
        fs::write(&existing, b"keep-me").map_err(|e| e.to_string())?;

        let opts = ImageDietOptions {
            format: ImageDietFormat::Jpeg,
            ..ImageDietOptions::default()
        };
        let summary = optimize_images(std::slice::from_ref(&input), &opts, &CancelToken::new())?;
        assert_eq!(summary.succeeded, 1);
        assert_eq!(
            summary.items[0]
                .output_path
                .file_name()
                .and_then(|s| s.to_str()),
            Some("sample_diet_2.jpg")
        );
        assert_eq!(fs::read(&existing).map_err(|e| e.to_string())?, b"keep-me");

        let cancel = CancelToken::new();
        cancel.cancel();
        let cancelled = optimize_images(&[input], &opts, &cancel)?;
        assert!(cancelled.cancelled);
        assert_eq!(cancelled.succeeded, 0);
        assert!(cancelled.items.is_empty());
        Ok(())
    }

    fn build_exif_orientation_payload(orientation: u16, little_endian: bool) -> Vec<u8> {
        let mut payload = Vec::with_capacity(6 + 8 + 2 + 12 + 4);
        payload.extend_from_slice(b"Exif\0\0");
        if little_endian {
            payload.extend_from_slice(b"II");
            payload.extend_from_slice(&0x002A_u16.to_le_bytes());
            payload.extend_from_slice(&8_u32.to_le_bytes());
            payload.extend_from_slice(&1_u16.to_le_bytes());
            payload.extend_from_slice(&0x0112_u16.to_le_bytes());
            payload.extend_from_slice(&3_u16.to_le_bytes()); // SHORT
            payload.extend_from_slice(&1_u32.to_le_bytes()); // count = 1
            payload.extend_from_slice(&orientation.to_le_bytes());
            payload.extend_from_slice(&[0, 0]);
            payload.extend_from_slice(&0_u32.to_le_bytes()); // next IFD
        } else {
            payload.extend_from_slice(b"MM");
            payload.extend_from_slice(&0x002A_u16.to_be_bytes());
            payload.extend_from_slice(&8_u32.to_be_bytes());
            payload.extend_from_slice(&1_u16.to_be_bytes());
            payload.extend_from_slice(&0x0112_u16.to_be_bytes());
            payload.extend_from_slice(&3_u16.to_be_bytes()); // SHORT
            payload.extend_from_slice(&1_u32.to_be_bytes()); // count = 1
            payload.extend_from_slice(&orientation.to_be_bytes());
            payload.extend_from_slice(&[0, 0]);
            payload.extend_from_slice(&0_u32.to_be_bytes()); // next IFD
        }
        payload
    }

    #[test]
    fn exif_orientation_6_bakes_upright_60x120_and_strips_exif() -> Result<(), String> {
        let dir = TestDir::new("orient6")?;

        // Paint top-left corner (raw x < 40, y < 30) red and remainder blue.
        let img = RgbImage::from_fn(120, 60, |x, y| {
            if x < 40 && y < 30 {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        });
        let mut base_jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut base_jpeg, 95)
            .encode_image(&img)
            .map_err(|e| e.to_string())?;

        for (label, little_endian) in [("ii", true), ("mm", false)] {
            let input = dir.path().join(format!("portrait_{label}.jpg"));
            let exif_payload = build_exif_orientation_payload(6, little_endian);
            let tainted = inject_jpeg_app1_exif(&base_jpeg, &exif_payload)?;
            assert_eq!(parse_jpeg_exif_orientation(&tainted), Some(6));
            fs::write(&input, &tainted).map_err(|e| e.to_string())?;

            let opts = ImageDietOptions {
                format: ImageDietFormat::Jpeg,
                quality: 90,
                max_dim: ImageMaxDim::Original,
                strip_exif: true,
                overwrite_original: false,
                keep_original_if_larger: true,
            };
            let summary = optimize_images(&[input], &opts, &CancelToken::new())?;
            assert_eq!(summary.succeeded, 1);
            let item = &summary.items[0];
            assert!(!item.kept_original);
            assert_eq!((item.output_width, item.output_height), (60, 120));

            let out_bytes = fs::read(&item.output_path).map_err(|e| e.to_string())?;
            assert!(!contains_subslice(&out_bytes, b"Exif\0\0"));
            assert_eq!(parse_jpeg_exif_orientation(&out_bytes), None);

            let decoded = image::open(&item.output_path)
                .map_err(|e| e.to_string())?
                .to_rgb8();
            assert_eq!(decoded.dimensions(), (60, 120));
            // 90 deg CW moves raw top-left red (10,10) to top-right (49,10); (10,10) is blue.
            let top_right = decoded.get_pixel(49, 10);
            let top_left = decoded.get_pixel(10, 10);
            assert!(
                top_right[0] > 180 && top_right[2] < 80,
                "expected red at top-right for {label}, got {top_right:?}"
            );
            assert!(
                top_left[2] > 180 && top_left[0] < 80,
                "expected blue at top-left for {label}, got {top_left:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn keep_original_if_larger_preserves_bytes_only_when_strip_exif_false() -> Result<(), String> {
        let dir = TestDir::new("keep_orig")?;
        let input = dir.path().join("tiny.jpg");
        let img = make_photo_like_rgb(32, 32);

        let mut tiny_jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut tiny_jpeg, 10)
            .encode_image(&img)
            .map_err(|e| e.to_string())?;
        let secret = b"Exif\0\0KEEP_ME_WHEN_NOT_STRIPPING";
        let tiny_with_exif = inject_jpeg_app1_exif(&tiny_jpeg, secret)?;
        fs::write(&input, &tiny_with_exif).map_err(|e| e.to_string())?;

        // strip_exif: false + keep_original_if_larger: true -> keeps original bytes
        let keep_opts = ImageDietOptions {
            format: ImageDietFormat::Jpeg,
            quality: 98,
            max_dim: ImageMaxDim::Original,
            strip_exif: false,
            overwrite_original: false,
            keep_original_if_larger: true,
        };
        let keep_summary = optimize_images(
            std::slice::from_ref(&input),
            &keep_opts,
            &CancelToken::new(),
        )?;
        assert_eq!(keep_summary.succeeded, 1);
        assert_eq!(keep_summary.kept_original_count, 1);
        let kept_item = &keep_summary.items[0];
        assert!(kept_item.kept_original);
        assert_eq!(kept_item.output_bytes, kept_item.original_bytes);
        let kept_bytes = fs::read(&kept_item.output_path).map_err(|e| e.to_string())?;
        assert_eq!(kept_bytes, tiny_with_exif);

        // strip_exif: true always wins over keep_original_if_larger
        let strip_opts = ImageDietOptions {
            strip_exif: true,
            ..keep_opts
        };
        let strip_summary = optimize_images(&[input], &strip_opts, &CancelToken::new())?;
        assert_eq!(strip_summary.succeeded, 1);
        assert_eq!(strip_summary.kept_original_count, 0);
        let stripped_item = &strip_summary.items[0];
        assert!(!stripped_item.kept_original);
        let stripped_bytes = fs::read(&stripped_item.output_path).map_err(|e| e.to_string())?;
        assert!(!contains_subslice(&stripped_bytes, secret));
        Ok(())
    }

    #[test]
    fn optimize_images_with_progress_reports_up_to_total() -> Result<(), String> {
        let dir = TestDir::new("progress")?;
        let mut paths = Vec::new();
        for idx in 0..4_u32 {
            let path = dir.path().join(format!("img_{idx}.png"));
            make_photo_like_rgb(48, 48)
                .save(&path)
                .map_err(|e| e.to_string())?;
            paths.push(path);
        }

        let events: Mutex<Vec<(usize, usize, String)>> = Mutex::new(Vec::new());
        let opts = ImageDietOptions::default();
        let summary = optimize_images_with_progress(
            &paths,
            &opts,
            &CancelToken::new(),
            |done, total, name| {
                if let Ok(mut guard) = events.lock() {
                    guard.push((done, total, name.to_string()));
                }
            },
        )?;

        assert_eq!(summary.succeeded, 4);
        assert_eq!(summary.failed, 0);

        let recorded = events
            .lock()
            .map_err(|_| "events mutex poisoned".to_string())?;
        assert_eq!(recorded.len(), 4);
        assert!(recorded.iter().all(|(_, total, _)| *total == 4));
        let mut seen_done: Vec<usize> = recorded.iter().map(|(d, _, _)| *d).collect();
        seen_done.sort_unstable();
        assert_eq!(seen_done, vec![1, 2, 3, 4]);
        Ok(())
    }

    #[test]
    fn image_diet_options_serde_defaults_keep_original_true() -> Result<(), String> {
        let parsed: ImageDietOptions =
            serde_json::from_str("{}").map_err(|e| format!("serde failed: {e}"))?;
        assert!(parsed.keep_original_if_larger);
        assert!(parsed.strip_exif);
        Ok(())
    }

    fn build_exif_privacy_payload(tags: &[u16], little_endian: bool) -> Result<Vec<u8>, String> {
        let count = u16::try_from(tags.len()).map_err(|_| "too many tags".to_string())?;
        let mut payload = Vec::with_capacity(6 + 8 + 2 + tags.len() * 12 + 4);
        payload.extend_from_slice(b"Exif\0\0");
        if little_endian {
            payload.extend_from_slice(b"II");
            payload.extend_from_slice(&0x002A_u16.to_le_bytes());
            payload.extend_from_slice(&8_u32.to_le_bytes());
            payload.extend_from_slice(&count.to_le_bytes());
            for &tag in tags {
                payload.extend_from_slice(&tag.to_le_bytes());
                payload.extend_from_slice(&4_u16.to_le_bytes()); // LONG
                payload.extend_from_slice(&1_u32.to_le_bytes());
                payload.extend_from_slice(&0_u32.to_le_bytes());
            }
            payload.extend_from_slice(&0_u32.to_le_bytes());
        } else {
            payload.extend_from_slice(b"MM");
            payload.extend_from_slice(&0x002A_u16.to_be_bytes());
            payload.extend_from_slice(&8_u32.to_be_bytes());
            payload.extend_from_slice(&count.to_be_bytes());
            for &tag in tags {
                payload.extend_from_slice(&tag.to_be_bytes());
                payload.extend_from_slice(&4_u16.to_be_bytes()); // LONG
                payload.extend_from_slice(&1_u32.to_be_bytes());
                payload.extend_from_slice(&0_u32.to_be_bytes());
            }
            payload.extend_from_slice(&0_u32.to_be_bytes());
        }
        Ok(payload)
    }

    #[test]
    fn audit_exif_privacy_detects_tags_and_clears_after_strip() -> Result<(), String> {
        let dir = TestDir::new("exif_audit")?;
        let img = make_photo_like_rgb(96, 64);
        let mut base_jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut base_jpeg, 95)
            .encode_image(&img)
            .map_err(|e| e.to_string())?;

        let le_path = dir.path().join("le.jpg");
        let mm_path = dir.path().join("mm.jpg");
        let ascii_path = dir.path().join("ascii_gps.jpg");
        let missing_path = dir.path().join("does_not_exist.jpg");

        let le_exif = build_exif_privacy_payload(&[0x010F, 0x0110, 0x0132, 0x8825], true)?;
        let mm_exif = build_exif_privacy_payload(&[0x0110, 0x0132, 0x8825], false)?;
        let ascii_exif = b"Exif\0\0GPS_LAT_37_5665";

        fs::write(&le_path, inject_jpeg_app1_exif(&base_jpeg, &le_exif)?)
            .map_err(|e| e.to_string())?;
        fs::write(&mm_path, inject_jpeg_app1_exif(&base_jpeg, &mm_exif)?)
            .map_err(|e| e.to_string())?;
        fs::write(&ascii_path, inject_jpeg_app1_exif(&base_jpeg, ascii_exif)?)
            .map_err(|e| e.to_string())?;

        let before = audit_exif_privacy(&[
            le_path.clone(),
            mm_path.clone(),
            ascii_path.clone(),
            missing_path,
        ]);
        assert_eq!(
            before,
            ExifPrivacyAudit {
                scanned_files: 3,
                gps_files: 3,
                camera_files: 2,
                datetime_files: 2,
            }
        );

        let opts = ImageDietOptions {
            format: ImageDietFormat::Jpeg,
            quality: 82,
            max_dim: ImageMaxDim::Original,
            strip_exif: true,
            overwrite_original: false,
            keep_original_if_larger: true,
        };
        let summary = optimize_images(&[le_path, mm_path, ascii_path], &opts, &CancelToken::new())?;
        assert_eq!(summary.succeeded, 3);
        let stripped_paths: Vec<PathBuf> = summary
            .items
            .into_iter()
            .map(|item| item.output_path)
            .collect();

        let after = audit_exif_privacy(&stripped_paths);
        assert_eq!(
            after,
            ExifPrivacyAudit {
                scanned_files: 3,
                gps_files: 0,
                camera_files: 0,
                datetime_files: 0,
            }
        );
        Ok(())
    }

    #[test]
    fn audit_exif_privacy_handles_truncated_tiff_without_panic() {
        let truncated = b"Exif\0\0II\x2A\x00\x08\x00\x00\x00\xFF\xFF";
        let flags = scan_app1_exif_privacy(truncated);
        assert!(!flags.gps);
        assert!(!flags.camera);
        assert!(!flags.datetime);
    }

    #[test]
    fn build_loupe_preview_returns_matching_rgba_and_byte_counts() -> Result<(), String> {
        let dir = TestDir::new("loupe")?;
        let input = dir.path().join("scene.jpg");
        let img = make_photo_like_rgb(640, 320);

        let mut raw_jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut raw_jpeg, 98)
            .encode_image(&img)
            .map_err(|e| e.to_string())?;
        let exif_payload = build_exif_orientation_payload(6, true);
        let oriented = inject_jpeg_app1_exif(&raw_jpeg, &exif_payload)?;
        fs::write(&input, &oriented).map_err(|e| e.to_string())?;

        let opts = ImageDietOptions {
            format: ImageDietFormat::Jpeg,
            quality: 75,
            max_dim: ImageMaxDim::Original,
            strip_exif: true,
            overwrite_original: false,
            keep_original_if_larger: true,
        };
        let preview = build_loupe_preview(&input, &opts, 240)?;
        assert_eq!(preview.input_path, input);
        assert!(preview.width <= 240 && preview.height <= 240);
        // EXIF orientation 6 rotates 640x320 into portrait 320x640 -> preview 120x240.
        assert_eq!((preview.width, preview.height), (120, 240));
        let expected_len = preview.width * preview.height * 4;
        assert_eq!(preview.orig_rgba.len(), expected_len);
        assert_eq!(preview.diet_rgba.len(), expected_len);
        assert_eq!(
            preview.orig_bytes,
            u64::try_from(oriented.len()).unwrap_or(0)
        );
        assert!(preview.diet_bytes < preview.orig_bytes);

        let summary = optimize_images(&[input], &opts, &CancelToken::new())?;
        assert_eq!(summary.succeeded, 1);
        assert_eq!(preview.diet_bytes, summary.items[0].output_bytes);
        Ok(())
    }

    #[test]
    fn build_loupe_preview_matches_dims_when_max_dim_below_preview_limit() -> Result<(), String> {
        let dir = TestDir::new("loupe_mismatch")?;
        let input = dir.path().join("wide.png");
        make_photo_like_rgb(1600, 800)
            .save(&input)
            .map_err(|e| e.to_string())?;

        let opts = ImageDietOptions {
            format: ImageDietFormat::Jpeg,
            quality: 80,
            max_dim: ImageMaxDim::Px1280,
            strip_exif: true,
            overwrite_original: false,
            keep_original_if_larger: true,
        };
        let preview = build_loupe_preview(&input, &opts, 1400)?;
        assert_eq!((preview.width, preview.height), (1400, 700));
        let expected_len = preview.width * preview.height * 4;
        assert_eq!(preview.orig_rgba.len(), expected_len);
        assert_eq!(preview.diet_rgba.len(), expected_len);
        assert!(preview.diet_bytes > 0);
        Ok(())
    }
}
