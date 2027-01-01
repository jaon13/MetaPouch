//! `fastarc-core` — Cross-platform, pure-Rust multi-core compression engine for MetaPouch.
//!
//! Supports universal containers (`ZIP` with Store/Deflate/BZip2/LZMA/Zstd-93/XZ-95 and
//! WinZip AES encryption, `TAR` & `.tar.{gz,bz2,xz,zst,lz4,br,sz,lz}`, `7z` extract/test),
//! high-performance/niche single streams (`.zst` & Seekable Zstd, `.gz` parallel `pigz`, `.lz4`,
//! `.br`, `.sz`, `.lz`, `.xz`, `.bz2`), and `.mpch` — a 4KB-aligned, BLAKE3-verified,
//! Argon2id + AEAD-capable parallel block container.

pub mod archive_diff;
pub mod codec;
pub mod crypto;
pub mod engine;
pub mod error;
pub mod format;
pub mod io_util;
pub mod smart_extract;
pub mod types;

pub use archive_diff::{
    ArchiveDiffEntry, ArchiveDiffReport, DiffStatus, EntryTextDiff, PatchBundleStats, TextDiffLine,
    TextDiffLineKind, diff_archive_entry_text, diff_archives, export_diff_patch_mpch,
    format_unified_text_diff,
};
pub use codec::seekable_zstd;
pub use codec::zstd_codec::train_zstd_dict;
pub use engine::FastArcEngine;
pub use error::{FastArcError, Result};
pub use io_util::{ExcludeDryRunSummary, preview_inputs_with_rules};
pub use smart_extract::{SmartExtractDecision, plan_smart_extract};
pub use types::{
    ArchiveInfo, CancelToken, CipherId, CleanExcludePreset, CodecId, CompressOptions,
    DEFAULT_CHUNK_SIZE, DecryptCredentials, EncryptionConfig, EntryMeta, ExtractOptions, FormatId,
    NoopProgress, OperationStats, ProgressEvent, ProgressSink, compute_archive_ratio_pct,
    resolve_threads,
};
