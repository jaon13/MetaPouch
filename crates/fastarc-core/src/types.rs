use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// Archive container and single-stream formats supported by `fastarc-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatId {
    Zip,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    TarLz4,
    TarBr,
    TarSz,
    TarLz,
    SevenZ,
    Mpch,
    Rar,
    Cab,
    Iso,
    Lzh,
    Ar,
    SingleZst,
    SingleSeekableZst,
    SingleGz,
    SingleBz2,
    SingleXz,
    SingleLz4,
    SingleBr,
    SingleSz,
    SingleLz,
}

impl FormatId {
    /// Human-readable canonical extension (without leading dot).
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarBz2 => "tar.bz2",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::TarLz4 => "tar.lz4",
            Self::TarBr => "tar.br",
            Self::TarSz => "tar.sz",
            Self::TarLz => "tar.lz",
            Self::SevenZ => "7z",
            Self::Mpch => "mpch",
            Self::Rar => "rar",
            Self::Cab => "cab",
            Self::Iso => "iso",
            Self::Lzh => "lzh",
            Self::Ar => "ar",
            Self::SingleZst | Self::SingleSeekableZst => "zst",
            Self::SingleGz => "gz",
            Self::SingleBz2 => "bz2",
            Self::SingleXz => "xz",
            Self::SingleLz4 => "lz4",
            Self::SingleBr => "br",
            Self::SingleSz => "sz",
            Self::SingleLz => "lz",
        }
    }

    /// Parse a format name from CLI flags or config strings.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.trim().trim_start_matches('.').to_ascii_lowercase();
        match lower.as_str() {
            "zip" | "zipx" | "jar" | "war" | "apk" | "epub" | "whl" | "nupkg" => Some(Self::Zip),
            "tar" => Some(Self::Tar),
            "tar.gz" | "tgz" | "targz" => Some(Self::TarGz),
            "tar.bz2" | "tbz2" | "tbz" | "tarbz2" => Some(Self::TarBz2),
            "tar.xz" | "txz" | "tarxz" => Some(Self::TarXz),
            "tar.zst" | "tzst" | "tarzst" => Some(Self::TarZst),
            "tar.lz4" | "tlz4" | "tarlz4" => Some(Self::TarLz4),
            "tar.br" | "tbr" | "tarbr" => Some(Self::TarBr),
            "tar.sz" | "tsz" | "tarsz" => Some(Self::TarSz),
            "tar.lz" | "tlz" | "tarlz" => Some(Self::TarLz),
            "7z" | "sevenz" => Some(Self::SevenZ),
            "mpch" | "metapouch" | "pouch" => Some(Self::Mpch),
            "rar" => Some(Self::Rar),
            "cab" => Some(Self::Cab),
            "iso" => Some(Self::Iso),
            "lzh" | "lha" => Some(Self::Lzh),
            "ar" | "deb" => Some(Self::Ar),
            "zst" | "zstd" => Some(Self::SingleZst),
            "seekable-zst" | "zst-seekable" | "szst" => Some(Self::SingleSeekableZst),
            "gz" | "gzip" => Some(Self::SingleGz),
            "bz2" | "bzip2" => Some(Self::SingleBz2),
            "xz" => Some(Self::SingleXz),
            "lz4" => Some(Self::SingleLz4),
            "br" | "brotli" => Some(Self::SingleBr),
            "sz" | "snappy" => Some(Self::SingleSz),
            "lz" | "lzip" => Some(Self::SingleLz),
            _ => None,
        }
    }

    /// Detect format from file path extension (checking compound `.tar.*` first).
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
        let compound = [
            (".tar.gz", Self::TarGz),
            (".tgz", Self::TarGz),
            (".tar.bz2", Self::TarBz2),
            (".tbz2", Self::TarBz2),
            (".tbz", Self::TarBz2),
            (".tar.xz", Self::TarXz),
            (".txz", Self::TarXz),
            (".tar.zst", Self::TarZst),
            (".tar.zstd", Self::TarZst),
            (".tzst", Self::TarZst),
            (".tar.lz4", Self::TarLz4),
            (".tlz4", Self::TarLz4),
            (".tar.br", Self::TarBr),
            (".tbr", Self::TarBr),
            (".tar.sz", Self::TarSz),
            (".tar.lz", Self::TarLz),
            (".tlz", Self::TarLz),
        ];
        for (suffix, fmt) in compound {
            if name.ends_with(suffix) {
                return Some(fmt);
            }
        }
        let single = [
            (".zip", Self::Zip),
            (".zipx", Self::Zip),
            (".jar", Self::Zip),
            (".war", Self::Zip),
            (".apk", Self::Zip),
            (".epub", Self::Zip),
            (".whl", Self::Zip),
            (".nupkg", Self::Zip),
            (".tar", Self::Tar),
            (".7z", Self::SevenZ),
            (".mpch", Self::Mpch),
            (".rar", Self::Rar),
            (".cab", Self::Cab),
            (".iso", Self::Iso),
            (".lzh", Self::Lzh),
            (".lha", Self::Lzh),
            (".ar", Self::Ar),
            (".deb", Self::Ar),
            (".zst", Self::SingleZst),
            (".zstd", Self::SingleZst),
            (".gz", Self::SingleGz),
            (".bz2", Self::SingleBz2),
            (".xz", Self::SingleXz),
            (".lz4", Self::SingleLz4),
            (".br", Self::SingleBr),
            (".sz", Self::SingleSz),
            (".lz", Self::SingleLz),
        ];
        for (suffix, fmt) in single {
            if name.ends_with(suffix) {
                return Some(fmt);
            }
        }
        None
    }

    /// Detect format by sniffing leading magic bytes, falling back to path extension.
    #[must_use]
    pub fn detect(path: &Path, magic: &[u8]) -> Option<Self> {
        let ext_fmt = Self::from_path(path);
        if magic.len() >= 8 && &magic[..8] == b"MPCH0001" {
            return Some(Self::Mpch);
        }
        if magic.len() >= 8 && &magic[..8] == b"Rar!\x1A\x07\x01\x00" {
            return Some(Self::Rar);
        }
        if magic.len() >= 7 && &magic[..7] == b"Rar!\x1A\x07\x00" {
            return Some(Self::Rar);
        }
        if magic.len() >= 8 && &magic[..8] == b"!<arch>\n" {
            return Some(Self::Ar);
        }
        if magic.len() >= 6 && &magic[..6] == b"7z\xBC\xAF\x27\x1C" {
            return Some(Self::SevenZ);
        }
        if magic.len() >= 7
            && magic[2] == b'-'
            && (&magic[3..5] == b"lh" || &magic[3..5] == b"lz")
            && magic[6] == b'-'
        {
            return Some(Self::Lzh);
        }
        if magic.len() >= 4 {
            let m4 = &magic[..4];
            if m4 == b"MSCF" {
                return Some(Self::Cab);
            }
            if m4 == b"PK\x03\x04" || m4 == b"PK\x05\x06" || m4 == b"PK\x07\x08" {
                return Some(Self::Zip);
            }
            if m4 == [0x28, 0xB5, 0x2F, 0xFD] {
                return Some(match ext_fmt {
                    Some(Self::TarZst) => Self::TarZst,
                    _ => Self::SingleZst,
                });
            }
            if m4 == [0x5E, 0x2A, 0x4D, 0x18] {
                return Some(Self::SingleSeekableZst);
            }
            if m4 == [0x04, 0x22, 0x4D, 0x18] {
                return Some(match ext_fmt {
                    Some(Self::TarLz4) => Self::TarLz4,
                    _ => Self::SingleLz4,
                });
            }
            if m4 == b"LZIP" {
                return Some(match ext_fmt {
                    Some(Self::TarLz) => Self::TarLz,
                    _ => Self::SingleLz,
                });
            }
        }
        if magic.len() >= 10 && &magic[..10] == b"\xFF\x06\x00\x00sNaPpY" {
            return Some(match ext_fmt {
                Some(Self::TarSz) => Self::TarSz,
                _ => Self::SingleSz,
            });
        }
        if magic.len() >= 6 && &magic[..6] == b"\xFD7zXZ\x00" {
            return Some(match ext_fmt {
                Some(Self::TarXz) => Self::TarXz,
                _ => Self::SingleXz,
            });
        }
        if magic.len() >= 3 && &magic[..3] == b"BZh" {
            return Some(match ext_fmt {
                Some(Self::TarBz2) => Self::TarBz2,
                _ => Self::SingleBz2,
            });
        }
        if magic.len() >= 2 && magic[0] == 0x1F && magic[1] == 0x8B {
            return Some(match ext_fmt {
                Some(Self::TarGz) => Self::TarGz,
                _ => Self::SingleGz,
            });
        }
        if magic.len() >= 262 && &magic[257..262] == b"ustar" {
            return Some(Self::Tar);
        }
        ext_fmt
    }

    #[must_use]
    pub const fn default_codec(self) -> CodecId {
        match self {
            Self::Zip => CodecId::Deflate,
            Self::Tar => CodecId::Store,
            Self::TarGz | Self::SingleGz => CodecId::Deflate,
            Self::TarBz2 | Self::SingleBz2 => CodecId::Bzip2,
            Self::TarXz | Self::SingleXz | Self::SevenZ => CodecId::Xz,
            Self::TarZst | Self::SingleZst | Self::SingleSeekableZst | Self::Mpch => CodecId::Zstd,
            Self::TarLz4 | Self::SingleLz4 => CodecId::Lz4,
            Self::TarBr | Self::SingleBr => CodecId::Brotli,
            Self::TarSz | Self::SingleSz => CodecId::Snappy,
            Self::TarLz | Self::SingleLz => CodecId::Lzip,
            Self::Rar | Self::Cab | Self::Iso | Self::Lzh | Self::Ar => CodecId::Store,
        }
    }

    #[must_use]
    pub const fn is_single_stream(self) -> bool {
        matches!(
            self,
            Self::SingleZst
                | Self::SingleSeekableZst
                | Self::SingleGz
                | Self::SingleBz2
                | Self::SingleXz
                | Self::SingleLz4
                | Self::SingleBr
                | Self::SingleSz
                | Self::SingleLz
        )
    }

    #[must_use]
    pub const fn is_tar_family(self) -> bool {
        matches!(
            self,
            Self::Tar
                | Self::TarGz
                | Self::TarBz2
                | Self::TarXz
                | Self::TarZst
                | Self::TarLz4
                | Self::TarBr
                | Self::TarSz
                | Self::TarLz
        )
    }
}

/// Compression codec identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodecId {
    Store,
    Deflate,
    Zstd,
    Lz4,
    Brotli,
    Bzip2,
    Xz,
    Lzma,
    Snappy,
    Lzip,
}

impl CodecId {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "store" | "none" | "copy" => Some(Self::Store),
            "deflate" | "zlib" | "gzip" | "gz" => Some(Self::Deflate),
            "zstd" | "zst" => Some(Self::Zstd),
            "lz4" => Some(Self::Lz4),
            "brotli" | "br" => Some(Self::Brotli),
            "bzip2" | "bz2" => Some(Self::Bzip2),
            "xz" | "lzma2" => Some(Self::Xz),
            "lzma" | "lzma1" => Some(Self::Lzma),
            "snappy" | "sz" => Some(Self::Snappy),
            "lzip" | "lz" => Some(Self::Lzip),
            _ => None,
        }
    }

    /// Map a codec to its standard ZIP compression method ID (PKWARE APPNOTE).
    #[must_use]
    pub const fn zip_method(self) -> Option<u16> {
        match self {
            Self::Store => Some(0),
            Self::Deflate => Some(8),
            Self::Bzip2 => Some(12),
            Self::Lzma => Some(14),
            Self::Zstd => Some(93),
            Self::Xz => Some(95),
            Self::Lz4 | Self::Brotli | Self::Snappy | Self::Lzip => None,
        }
    }

    #[must_use]
    pub const fn from_zip_method(method: u16) -> Option<Self> {
        match method {
            0 => Some(Self::Store),
            8 => Some(Self::Deflate),
            12 => Some(Self::Bzip2),
            14 => Some(Self::Lzma),
            93 => Some(Self::Zstd),
            95 => Some(Self::Xz),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Store => 0,
            Self::Deflate => 1,
            Self::Zstd => 2,
            Self::Lz4 => 3,
            Self::Brotli => 4,
            Self::Bzip2 => 5,
            Self::Xz => 6,
            Self::Lzma => 7,
            Self::Snappy => 8,
            Self::Lzip => 9,
        }
    }

    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Store),
            1 => Some(Self::Deflate),
            2 => Some(Self::Zstd),
            3 => Some(Self::Lz4),
            4 => Some(Self::Brotli),
            5 => Some(Self::Bzip2),
            6 => Some(Self::Xz),
            7 => Some(Self::Lzma),
            8 => Some(Self::Snappy),
            9 => Some(Self::Lzip),
            _ => None,
        }
    }
}

/// Archive encryption cipher identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CipherId {
    #[default]
    None,
    Aes256Gcm,
    XChaCha20Poly1305,
    WinZipAes256,
    SevenZAes256,
}

impl CipherId {
    /// Parse a cipher name from CLI flags or config strings.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "aes256-gcm" | "aes256" | "aes" | "gcm" => Some(Self::Aes256Gcm),
            "xchacha20" | "xchacha20-poly1305" | "chacha" => Some(Self::XChaCha20Poly1305),
            "winzip-aes256" | "winzip" | "zip-aes" => Some(Self::WinZipAes256),
            "7z-aes" | "7z-aes256" | "sevenz-aes256" => Some(Self::SevenZAes256),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Aes256Gcm => 1,
            Self::XChaCha20Poly1305 => 2,
            Self::WinZipAes256 => 3,
            Self::SevenZAes256 => 4,
        }
    }

    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::Aes256Gcm),
            2 => Some(Self::XChaCha20Poly1305),
            3 => Some(Self::WinZipAes256),
            4 => Some(Self::SevenZAes256),
            _ => None,
        }
    }
}

/// Encryption parameters used when creating an encrypted archive.
///
/// `fmt::Debug` redacts `password`. Callers should wrap secrets in
/// `zeroize::Zeroizing` when moving them out or call [`Self::zeroize_password`].
#[derive(Clone)]
pub struct EncryptionConfig {
    pub cipher: CipherId,
    pub password: Option<String>,
    pub keyfile: Option<PathBuf>,
    pub argon2_mem_kib: u32,
    pub argon2_time_cost: u32,
    pub argon2_lanes: u32,
}

impl Default for EncryptionConfig {
    fn default() -> Self {
        Self {
            cipher: CipherId::Aes256Gcm,
            password: None,
            keyfile: None,
            argon2_mem_kib: 65_536,
            argon2_time_cost: 3,
            argon2_lanes: 4,
        }
    }
}

impl fmt::Debug for EncryptionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptionConfig")
            .field("cipher", &self.cipher)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("keyfile", &self.keyfile)
            .field("argon2_mem_kib", &self.argon2_mem_kib)
            .field("argon2_time_cost", &self.argon2_time_cost)
            .field("argon2_lanes", &self.argon2_lanes)
            .finish()
    }
}

impl EncryptionConfig {
    /// Wipe the in-memory password buffer if present.
    pub fn zeroize_password(&mut self) {
        if let Some(pw) = self.password.as_mut() {
            pw.zeroize();
        }
    }
}

impl Drop for EncryptionConfig {
    fn drop(&mut self) {
        self.zeroize_password();
    }
}

/// Credentials supplied when reading, listing, testing, or extracting an encrypted archive.
///
/// `fmt::Debug` redacts `password`.
#[derive(Clone, Default)]
pub struct DecryptCredentials {
    pub password: Option<String>,
    pub keyfile: Option<PathBuf>,
}

impl fmt::Debug for DecryptCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecryptCredentials")
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("keyfile", &self.keyfile)
            .finish()
    }
}

impl DecryptCredentials {
    /// Wipe the in-memory password buffer if present.
    pub fn zeroize_password(&mut self) {
        if let Some(pw) = self.password.as_mut() {
            pw.zeroize();
        }
    }
}

impl Drop for DecryptCredentials {
    fn drop(&mut self) {
        self.zeroize_password();
    }
}

/// Metadata for a single archive entry (UI-agnostic, serializable).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryMeta {
    pub path: String,
    pub is_dir: bool,
    pub uncompressed_size: u64,
    pub compressed_size: u64,
    pub codec: CodecId,
    pub modified_unix_secs: Option<i64>,
    pub unix_mode: Option<u32>,
    pub checksum_hex: Option<String>,
    pub encrypted: bool,
}

/// High-level summary returned by `info`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveInfo {
    pub format: FormatId,
    pub file_size: u64,
    pub entry_count: usize,
    pub total_uncompressed: u64,
    pub total_compressed: u64,
    pub ratio_pct: f64,
    pub align_4k: bool,
    pub seekable: bool,
    pub block_count: Option<u64>,
    pub codec_counts: Vec<(CodecId, usize)>,
    pub encrypted: bool,
    pub cipher: CipherId,
}

/// Preset controlling automatic exclusion of OS junk or development artifacts when archiving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanExcludePreset {
    #[default]
    None,
    OsJunk,
    DevClean,
}

/// Default block/chunk size (2 MiB) for parallel chunked compression.
pub const DEFAULT_CHUNK_SIZE: usize = 2 * 1024 * 1024;

/// Options controlling archive creation.
#[derive(Debug, Clone)]
pub struct CompressOptions {
    pub format: Option<FormatId>,
    pub codec: Option<CodecId>,
    pub level: Option<i32>,
    pub threads: Option<usize>,
    pub skip_incompressible: bool,
    pub chunk_size: usize,
    pub zstd_dict: Option<Vec<u8>>,
    pub align_4k: bool,
    pub seekable: bool,
    pub encryption: Option<EncryptionConfig>,
    pub clean_preset: CleanExcludePreset,
    pub respect_gitignore: bool,
    pub custom_excludes: Vec<String>,
}

impl Default for CompressOptions {
    fn default() -> Self {
        Self {
            format: None,
            codec: None,
            level: None,
            threads: None,
            skip_incompressible: true,
            chunk_size: DEFAULT_CHUNK_SIZE,
            zstd_dict: None,
            align_4k: false,
            seekable: false,
            encryption: None,
            clean_preset: CleanExcludePreset::None,
            respect_gitignore: false,
            custom_excludes: Vec::new(),
        }
    }
}

impl CompressOptions {
    #[must_use]
    pub fn resolved_threads(&self) -> usize {
        resolve_threads(self.threads)
    }

    #[must_use]
    pub fn resolved_chunk_size(&self) -> usize {
        self.chunk_size.max(64 * 1024)
    }
}

/// Options controlling archive extraction.
#[derive(Debug, Clone)]
pub struct ExtractOptions {
    pub threads: Option<usize>,
    pub overwrite: bool,
    pub filter_entries: Option<Vec<String>>,
    pub verify_checksums: bool,
    pub credentials: Option<DecryptCredentials>,
    pub smart_extract: bool,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            threads: None,
            overwrite: true,
            filter_entries: None,
            verify_checksums: true,
            credentials: None,
            smart_extract: true,
        }
    }
}

impl ExtractOptions {
    #[must_use]
    pub fn resolved_threads(&self) -> usize {
        resolve_threads(self.threads)
    }
}

/// Resolve thread count (`None` or `Some(0)` -> available logical CPUs).
#[must_use]
pub fn resolve_threads(requested: Option<usize>) -> usize {
    match requested {
        Some(n) if n > 0 => n,
        _ => std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(4),
    }
}

/// Progress snapshot emitted during long-running archive operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressEvent {
    pub files_done: u64,
    pub files_total: Option<u64>,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub current_entry: String,
}

/// UI-agnostic progress listener (suitable for CLI bars or Stage 2 Rust GUI).
pub trait ProgressSink: Send + Sync {
    fn on_progress(&self, event: &ProgressEvent);
}

/// Zero-overhead no-op progress sink.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopProgress;

impl ProgressSink for NoopProgress {
    #[inline]
    fn on_progress(&self, _event: &ProgressEvent) {}
}

/// Lock-free cooperative cancellation token.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    #[inline]
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Compute archive compression ratio percentage from payload totals, falling back
/// to the container `file_size` only when per-entry compressed sizes are unavailable (e.g. `.tar.gz`).
#[must_use]
pub fn compute_archive_ratio_pct(
    total_uncompressed: u64,
    total_compressed: u64,
    file_size: u64,
) -> f64 {
    if total_uncompressed == 0 {
        return 100.0;
    }
    let numerator = if total_compressed > 0 {
        total_compressed
    } else {
        file_size
    };
    (numerator as f64 / total_uncompressed as f64) * 100.0
}

/// Measured statistics returned upon completing compress / extract / test.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationStats {
    pub format: FormatId,
    pub files_processed: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub elapsed_ms: f64,
    pub throughput_mb_s: f64,
    pub ratio_pct: f64,
}

impl OperationStats {
    #[must_use]
    pub fn finish(
        format: FormatId,
        files_processed: u64,
        bytes_in: u64,
        bytes_out: u64,
        started: Instant,
    ) -> Self {
        let elapsed_s = started.elapsed().as_secs_f64();
        let elapsed_ms = elapsed_s * 1000.0;
        let throughput_mb_s = if elapsed_s > 0.0 {
            (bytes_in as f64 / (1024.0 * 1024.0)) / elapsed_s
        } else {
            0.0
        };
        let ratio_pct = if bytes_in > 0 {
            (bytes_out as f64 / bytes_in as f64) * 100.0
        } else {
            100.0
        };
        Self {
            format,
            files_processed,
            bytes_in,
            bytes_out,
            elapsed_ms,
            throughput_mb_s,
            ratio_pct,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_archive_ratio_pct_uses_compressed_or_fallback() {
        assert!((compute_archive_ratio_pct(38, 38, 4300) - 100.0).abs() < 1e-9);
        assert!((compute_archive_ratio_pct(1000, 0, 420) - 42.0).abs() < 1e-9);
        assert!((compute_archive_ratio_pct(0, 0, 128) - 100.0).abs() < 1e-9);
    }
}
