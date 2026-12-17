//! 命令层错误信封。
//!
//! 前端只认三件事：**码**（稳定，可搜/可上报）、**一句话**（给人看）、**下一步**（可执行）。
//! 所以 Tauri 命令一律返回 `Result<T, IpcError>`，不把 `anyhow` 字符串直接扔给 UI。
//!
//! 码空间分两段：
//! - `E1xxx–E5xxx`：与 [`FaultCode`] 一一对应，语义与日志里的完全一致；
//! - `B1xxx`：命令层业务拒绝（运行中不可编辑、未运行不可停止等），不占用 E 段。

use bin_config::ConfigError;
use bin_instance::{center_api::CenterApiError, InstanceError};
use bin_kernel::KernelError;
use bin_state::FaultCode;
use serde::{Deserialize, Serialize};

/// 命令层业务码。
pub mod code {
    /// 实例正在运行，该操作要求先停止。
    pub const BUSY_RUNNING: &str = "B1001";
    /// 实例未在运行。
    pub const NOT_RUNNING: &str = "B1002";
    /// 实例已在运行。
    pub const ALREADY_RUNNING: &str = "B1003";
    /// 找不到实例。
    pub const NOT_FOUND: &str = "B1004";
    /// 参数非法（命令层前置校验）。
    pub const BAD_INPUT: &str = "B1005";
    /// 开机自启写注册表失败（权限 / 组策略）。
    pub const AUTO_START: &str = "B1007";
    /// Windows 防火墙规则写入 / 清理失败。
    pub const FIREWALL: &str = "B1008";
    /// 尚未登录中心账号。
    pub const CENTER_NOT_BOUND: &str = "B1009";
    /// 中心服务请求失败（网络 / 账号密码 / 会话失效）。
    pub const CENTER_REQUEST: &str = "B1010";
    /// 未归类的内部错误。
    pub const INTERNAL: &str = "B1900";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcError {
    /// 稳定错误码，例如 `E1001` / `B1001`。
    pub code: String,
    /// 面向用户的一句话。
    pub message: String,
    /// 可执行的下一步。
    pub hint: String,
    /// 原始错误文本，只进「详情」折叠区，不占主文案。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl IpcError {
    pub fn new(code: impl Into<String>, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            hint: hint.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        let d = detail.into();
        if !d.trim().is_empty() {
            self.detail = Some(d);
        }
        self
    }

    pub fn fault(fault: FaultCode) -> Self {
        Self::new(fault.code(), fault.message(), fault.hint())
    }

    pub fn busy_running(id: &str) -> Self {
        Self::new(
            code::BUSY_RUNNING,
            "实例正在运行，请先停止",
            "停止实例后再修改配置",
        )
        .with_detail(format!("instance `{id}` is running"))
    }

    pub fn not_running(id: &str) -> Self {
        Self::new(code::NOT_RUNNING, "实例未在运行", "先启动实例")
            .with_detail(format!("instance `{id}` is not running"))
    }

    pub fn already_running(id: &str) -> Self {
        Self::new(code::ALREADY_RUNNING, "实例已在运行", "无需重复启动")
            .with_detail(format!("instance `{id}` is already running"))
    }

    pub fn not_found(id: &str) -> Self {
        Self::new(code::NOT_FOUND, "找不到该实例", "刷新列表后重试")
            .with_detail(format!("instance `{id}` not found"))
    }

    pub fn bad_input(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self::new(code::BAD_INPUT, message, hint)
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(code::INTERNAL, "内部错误", "重试一次；若持续出现请导出日志")
            .with_detail(detail)
    }

    /// 是否属于环境问题（UI 用不同配色提示）。
    pub fn is_environment(&self) -> bool {
        self.code.starts_with('E')
            && matches!(
                self.code.as_str(),
                "E2002" | "E2004" | "E5001" | "E5002" | "E5003"
            )
    }
}

fn center_api_error(err: CenterApiError) -> IpcError {
    match err {
        CenterApiError::Network => IpcError::new(
            code::CENTER_REQUEST,
            "无法连接中心服务",
            "检查网络连接或稍后重试",
        ),
        CenterApiError::Rejected { status, message } => {
            let message = message.trim();
            let message = if message.is_empty() {
                "中心拒绝了请求".to_string()
            } else {
                crate::redact::scrub_line(message)
            };
            let hint = match status {
                401 | 403 => "检查账号密码，必要时重新登录中心",
                408 | 429 => "请稍后重试",
                400..=499 => "",
                500..=599 => "中心服务暂时异常，请稍后重试",
                _ => "",
            };
            IpcError::new(code::CENTER_REQUEST, message, hint)
        }
        CenterApiError::Protocol(detail) => {
            let detail = detail.trim();
            let message = if detail.is_empty() {
                "中心响应异常".to_string()
            } else {
                crate::redact::scrub_line(detail)
            };
            IpcError::new(code::CENTER_REQUEST, message, "")
        }
    }
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} — {}", self.code, self.message, self.hint)
    }
}

impl std::error::Error for IpcError {}

impl From<InstanceError> for IpcError {
    fn from(e: InstanceError) -> Self {
        match &e {
            InstanceError::NotRunning(id) => IpcError::not_running(id),
            InstanceError::AlreadyRunning(id) => IpcError::already_running(id),
            InstanceError::NotFound(id) => IpcError::not_found(id),
            InstanceError::Preflight { code, hint } => {
                IpcError::fault(*code).with_detail(hint.clone())
            }
            InstanceError::Config(ConfigError::InstanceNotFound(id)) => IpcError::not_found(id),
            InstanceError::Config(err) => IpcError::fault(e.fault_code()).with_detail(err.to_string()),
            InstanceError::Kernel(err) => {
                IpcError::fault(e.fault_code()).with_detail(err.to_string())
            }
            InstanceError::Process(err) => {
                IpcError::fault(e.fault_code()).with_detail(err.to_string())
            }
            InstanceError::Other(msg) => IpcError::internal(msg.clone()),
            InstanceError::CenterNotLoggedIn => IpcError::new(
                code::CENTER_NOT_BOUND,
                "尚未登录中心",
                "先在「中心」页注册或登录，再连接组网",
            ),
            InstanceError::CenterApi(err) => center_api_error(err.clone()),
            InstanceError::CenterOnly(msg) => IpcError::bad_input(
                msg.clone(),
                "服务器地址由中心统一分配，客户端不能手动填写",
            ),
        }
    }
}

impl From<ConfigError> for IpcError {
    fn from(e: ConfigError) -> Self {
        // 找不到实例是 UI 里最常见的竞态（列表没刷新就点了启动），
        // 必须给出可区分的码，而不是折叠成「配置不合法」。
        if let ConfigError::InstanceNotFound(id) = &e {
            return IpcError::not_found(id);
        }
        let fault = match &e {
            ConfigError::Secret(_, _) => FaultCode::SecretUnavailable,
            _ => FaultCode::ConfigInvalid,
        };
        IpcError::fault(fault).with_detail(e.to_string())
    }
}

impl From<KernelError> for IpcError {
    fn from(e: KernelError) -> Self {
        let fault = match &e {
            KernelError::NotFound(_) => FaultCode::KernelMissing,
            KernelError::BinaryMissing(_) | KernelError::InvalidVersion(_) => {
                FaultCode::KernelNotExecutable
            }
            KernelError::HashMismatch { .. } | KernelError::Corrupted { .. } => {
                FaultCode::KernelChecksumMismatch
            }
            KernelError::Probe { .. } => FaultCode::KernelProbeFailed,
            KernelError::Download { .. } => FaultCode::KernelDownloadFailed,
            KernelError::UnsupportedVersion { .. } => FaultCode::KernelUnsupported,
            _ => FaultCode::KernelUnsupported,
        };
        IpcError::fault(fault).with_detail(e.to_string())
    }
}

impl From<bin_rpc::RpcError> for IpcError {
    fn from(e: bin_rpc::RpcError) -> Self {
        if e.is_not_ready() {
            IpcError::fault(FaultCode::RpcUnreachable).with_detail(e.to_string())
        } else {
            IpcError::internal(e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_errors_map_to_stable_codes() {
        let e: IpcError = InstanceError::NotRunning("abc".into()).into();
        assert_eq!(e.code, code::NOT_RUNNING);
        assert!(e.hint.contains("启动"));

        let e: IpcError = InstanceError::AlreadyRunning("abc".into()).into();
        assert_eq!(e.code, code::ALREADY_RUNNING);

        let e: IpcError = InstanceError::NotFound("abc".into()).into();
        assert_eq!(e.code, code::NOT_FOUND);
    }

    #[test]
    fn center_business_rejection_keeps_reason_without_connection_hint() {
        let e: IpcError = InstanceError::CenterApi(CenterApiError::Rejected {
            status: 409,
            message: "该房间最多可容纳 5 名成员（含房主设备），当前已有 5 名".into(),
        })
        .into();
        assert_eq!(e.code, code::CENTER_REQUEST);
        assert_eq!(
            e.message,
            "该房间最多可容纳 5 名成员（含房主设备），当前已有 5 名"
        );
        assert!(e.hint.is_empty());
        assert!(!format!("{} {}", e.message, e.hint).contains("检查账号密码"));
    }

    #[test]
    fn center_errors_are_actionable_and_redacted() {
        let network: IpcError = InstanceError::CenterApi(CenterApiError::Network).into();
        assert_eq!(network.message, "无法连接中心服务");
        assert!(network.hint.contains("网络"));

        let rejected: IpcError = InstanceError::CenterApi(CenterApiError::Rejected {
            status: 401,
            message: "账号或密码错误".into(),
        })
        .into();
        assert!(rejected.hint.contains("账号密码"));

        let protocol: IpcError = InstanceError::CenterApi(CenterApiError::Protocol(
            "HTTP 502，入口 http://127.0.0.1:18080/api".into(),
        ))
        .into();
        assert!(!protocol.message.contains("127.0.0.1"));
        assert!(protocol.hint.is_empty());
    }

    #[test]
    fn fault_codes_are_preserved_not_collapsed() {
        let e: IpcError = InstanceError::Preflight {
            code: FaultCode::KernelMissing,
            hint: "2.6.4".into(),
        }
        .into();
        assert_eq!(e.code, "E1001");
        assert_eq!(e.detail.as_deref(), Some("2.6.4"));
    }

    #[test]
    fn config_instance_not_found_is_not_found() {
        let e: IpcError = ConfigError::InstanceNotFound("x".into()).into();
        assert_eq!(e.code, code::NOT_FOUND);
    }

    #[test]
    fn business_codes_stay_out_of_e_range() {
        for c in [
            code::BUSY_RUNNING,
            code::NOT_RUNNING,
            code::ALREADY_RUNNING,
            code::NOT_FOUND,
            code::BAD_INPUT,
            code::AUTO_START,
            code::CENTER_NOT_BOUND,
            code::CENTER_REQUEST,
            code::INTERNAL,
        ] {
            assert!(c.starts_with('B'), "{c}");
        }
    }

    #[test]
    fn error_serializes_to_flat_object() {
        let e = IpcError::busy_running("abc");
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["code"], code::BUSY_RUNNING);
        assert!(v.get("detail").is_some());
        assert!(v["message"].as_str().unwrap().contains("运行"));
    }

    #[test]
    fn empty_detail_is_skipped() {
        let e = IpcError::bad_input("x", "y").with_detail("   ");
        assert!(e.detail.is_none());
        let v = serde_json::to_value(&e).unwrap();
        assert!(v.get("detail").is_none());
    }
}
