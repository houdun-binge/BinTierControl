use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error(transparent)]
    Config(#[from] bin_config::ConfigError),

    #[error(transparent)]
    Kernel(#[from] bin_kernel::KernelError),

    #[error(transparent)]
    Platform(#[from] bin_platform::PlatformError),

    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("no free port available in the scanned range (E2002)")]
    PortExhausted,

    #[error("failed to spawn easytier-core: {0}")]
    Spawn(String),

    #[error("failed to open log file {path}: {source}")]
    LogOpen {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("process did not exit within {0}ms")]
    StopTimeout(u64),
}

pub type Result<T> = std::result::Result<T, ProcessError>;

impl ProcessError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
