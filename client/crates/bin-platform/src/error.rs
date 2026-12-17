#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("this operation requires administrator privileges (E5001)")]
    PermissionRequired,

    #[error("administrator authorization was cancelled")]
    ElevationCancelled,

    #[error("interprocess channel error: {0}")]
    Ipc(String),

    #[error("job object error: {0}")]
    JobObject(String),

    /// 开机自启写入 / 删除失败，`String` 是 `reg.exe` 的原样输出。
    #[error("autostart error: {0}")]
    Autostart(String),

    /// 打开外部客户端失败（exe 不存在、系统拒绝等）。
    #[error("open service error: {0}")]
    Open(String),

    /// Windows 防火墙规则写入 / 清理失败。
    #[error("firewall error: {0}")]
    Firewall(String),

    /// 诊断包压缩失败。
    #[error("archive error: {0}")]
    Archive(String),

    #[error("unsupported on this platform: {0}")]
    NotSupported(&'static str),
}

pub type Result<T> = std::result::Result<T, PlatformError>;
