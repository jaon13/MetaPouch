//! `fastarc-core` — Cross-platform, pure-Rust multi-core compression engine for MetaPouch.
//!
//! Supports universal containers (`ZIP` with Store/Deflate/BZip2/LZMA/Zstd-93/XZ-95 and
//! WinZip AES encryption, `TAR` & `.tar.{gz,bz2,xz,zst,lz4,br,sz,lz}`, `7z` extract/test),
//! high-performance/niche single streams (`.zst` & Seekable Zstd, `.gz` parallel `pigz`, `.lz4`,
//! `.br`, `.sz`, `.lz`, `.xz`, `.bz2`), and `.mpch` — a 4KB-aligned, BLAKE3-verified,
//! Argon2id + AEAD-capable parallel block container.

pub mod codec;
pub mod crypto;
pub mod engine;
pub mod error;
pub mod format;
pub mod io_util;
pub mod types;

pub use codec::seekable_zstd;
pub use codec::zstd_codec::train_zstd_dict;
pub use engine::FastArcEngine;
pub use error::{FastArcError, Result};
pub use types::{
    ArchiveInfo, CancelToken, CipherId, CodecId, CompressOptions, DEFAULT_CHUNK_SIZE,
    DecryptCredentials, EncryptionConfig, EntryMeta, ExtractOptions, FormatId, NoopProgress,
    OperationStats, ProgressEvent, ProgressSink, resolve_threads,
};
