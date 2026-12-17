use bin_config::ConfigError;
use bin_kernel::KernelError;
use bin_process::ProcessError;
use bin_state::FaultCode;

use crate::center_api::CenterApiError;

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error(transparent)]
    Config(#[from] ConfigError),

    #[error(transparent)]
    Kernel(#[from] KernelError),

    #[error(transparent)]
    Process(#[from] ProcessError),

    #[error("instance `{0}` is not running")]
    NotRunning(String),

    #[error("instance `{0}` is already running")]
    AlreadyRunning(String),

    #[error("instance `{0}` not found")]
    NotFound(String),

    #[error("please log in to the center first")]
    CenterNotLoggedIn,

    #[error(transparent)]
    CenterApi(#[from] CenterApiError),

    #[error("{0}")]
    CenterOnly(String),

    #[error("preflight failed ({code}): {hint}")]
    Preflight { code: FaultCode, hint: String },

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, InstanceError>;

impl InstanceError {
    /// 把底层错误折叠成一个用户可读的故障码。
    pub fn fault_code(&self) -> FaultCode {
        match self {
            Self::Kernel(e) => match e {
                KernelError::NotFound(_) => FaultCode::KernelMissing,
                KernelError::BinaryMissing(_) | KernelError::InvalidVersion(_) => {
                    FaultCode::KernelNotExecutable
                }
                KernelError::HashMismatch { .. } | KernelError::Corrupted { .. } => {
                    FaultCode::KernelChecksumMismatch
                }
                KernelError::Probe { .. } => FaultCode::KernelProbeFailed,
                _ => FaultCode::KernelUnsupported,
            },
            Self::Config(ConfigError::Secret(_, _)) => FaultCode::SecretUnavailable,
            Self::Config(_) => FaultCode::ConfigInvalid,
            Self::Process(ProcessError::PortExhausted) => FaultCode::PortConflict,
            Self::Process(ProcessError::Platform(_)) => FaultCode::PermissionRequired,
            Self::Process(_) => FaultCode::LaunchFailed,
            Self::Preflight { code, .. } => *code,
            Self::CenterNotLoggedIn | Self::CenterOnly(_) => {
                FaultCode::ConfigInvalid
            }
            Self::CenterApi(_) => FaultCode::LaunchFailed,
            _ => FaultCode::LaunchFailed,
        }
    }
}
