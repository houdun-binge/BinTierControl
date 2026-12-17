#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("failed to spawn easytier-cli: {0}")]
    Spawn(String),

    #[error("easytier-cli timed out after {0}ms")]
    Timeout(u64),

    #[error("easytier-cli exited with {code:?}: {stderr}")]
    Exit { code: Option<i32>, stderr: String },

    #[error("cannot decode easytier-cli json output: {reason} (head: {snippet})")]
    Decode { reason: String, snippet: String },

    /// 进程活着但控制面无响应 —— 对应实例子状态 `rpc_unreachable`。
    #[error("rpc portal unreachable")]
    NotReady,
}

pub type Result<T> = std::result::Result<T, RpcError>;

impl RpcError {
    pub fn is_not_ready(&self) -> bool {
        matches!(self, Self::NotReady | Self::Timeout(_))
    }
}
