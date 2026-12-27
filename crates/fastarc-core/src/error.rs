use std::io;
use thiserror::Error;

/// Unified error type returned by all `fastarc-core` operations.
#[derive(Debug, Error)]
pub enum FastArcError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("invalid archive: {0}")]
    InvalidArchive(String),

    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),

    #[error("unsupported codec: {0}")]
    UnsupportedCodec(String),

    #[error("checksum mismatch for '{entry}': expected {expected}, got {actual}")]
    ChecksumMismatch {
        entry: String,
        expected: String,
        actual: String,
    },

    #[error("unsafe path rejected (Zip Slip / reserved name): {0}")]
    PathTraversal(String),

    #[error("operation cancelled")]
    Cancelled,

    #[error("codec error: {0}")]
    CodecError(String),

    #[error("password or keyfile required for '{0}'")]
    PasswordRequired(String),

    #[error("invalid password or keyfile for '{0}'")]
    InvalidPassword(String),

    #[error("crypto error: {0}")]
    CryptoError(String),
}

pub type Result<T> = std::result::Result<T, FastArcError>;
