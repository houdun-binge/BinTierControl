use std::path::PathBuf;

use bin_config::ConfigError;

#[derive(Debug, thiserror::Error)]
pub enum KernelError {
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("kernel {0} is not installed")]
    NotFound(String),

    #[error("invalid kernel version `{0}` (expected digits and dots, e.g. 2.6.4)")]
    InvalidVersion(String),

    #[error("manifest error at {path}: {reason}")]
    Manifest { path: PathBuf, reason: String },

    #[error("checksum mismatch for {file}: expected {expected}, got {actual}")]
    HashMismatch {
        file: String,
        expected: String,
        actual: String,
    },

    #[error("kernel {version} is corrupted ({file}); reinstall or remove it")]
    Corrupted { version: String, file: String },

    #[error(
        "kernel {found} is not supported by BinTierControl; only EasyTier {required} is supported"
    )]
    UnsupportedVersion {
        found: String,
        required: &'static str,
    },

    #[error("failed to probe capabilities of {path}: {reason}")]
    Probe { path: PathBuf, reason: String },

    #[error("kernel binary not found in {0}")]
    BinaryMissing(String),

    #[error("kernel download failed at {stage}: {reason}")]
    Download { stage: &'static str, reason: String },

    #[error(transparent)]
    Config(#[from] ConfigError),
}

pub type Result<T> = std::result::Result<T, KernelError>;

impl KernelError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
