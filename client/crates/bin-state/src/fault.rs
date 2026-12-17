//! 故障码。与方案 v2.0 §9 的错误码表一一对应。
//!
//! 数字码要稳定：它会被写进日志、诊断包和用户截图，UI 文案可以改，码不能改。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultCode {
    // E1xxx 内核
    KernelMissing,
    KernelNotExecutable,
    KernelProbeFailed,
    KernelChecksumMismatch,
    KernelUnsupported,
    KernelDownloadFailed,

    // E2xxx 进程
    LaunchFailed,
    PortConflict,
    CrashLoop,
    SubnetConflict,

    // E3xxx 配置
    ConfigInvalid,
    SecretUnavailable,

    // E4xxx 控制面
    RpcUnreachable,

    // E5xxx 平台
    PermissionRequired,
    TunDriverMissing,
    TunNameInUse,
}

impl FaultCode {
    /// 稳定错误码。
    pub fn code(self) -> &'static str {
        match self {
            Self::KernelMissing => "E1001",
            Self::KernelNotExecutable => "E1002",
            Self::KernelProbeFailed => "E1003",
            Self::KernelChecksumMismatch => "E1004",
            Self::KernelUnsupported => "E1005",
            Self::KernelDownloadFailed => "E1006",
            Self::LaunchFailed => "E2001",
            Self::PortConflict => "E2002",
            Self::CrashLoop => "E2003",
            Self::SubnetConflict => "E2004",
            Self::ConfigInvalid => "E3001",
            Self::SecretUnavailable => "E3002",
            Self::RpcUnreachable => "E4001",
            Self::PermissionRequired => "E5001",
            Self::TunDriverMissing => "E5002",
            Self::TunNameInUse => "E5003",
        }
    }

    /// 给用户看的一句话。
    pub fn message(self) -> &'static str {
        match self {
            Self::KernelMissing => "所选内核版本未安装",
            Self::KernelNotExecutable => "内核文件损坏，无法执行",
            Self::KernelProbeFailed => "无法识别该内核版本的支持能力",
            Self::KernelChecksumMismatch => "内核校验失败，已阻止启动",
            Self::KernelUnsupported => "该内核版本不受支持",
            Self::KernelDownloadFailed => "内核下载失败",
            Self::LaunchFailed => "进程启动失败",
            Self::PortConflict => "端口已被占用",
            Self::CrashLoop => "连续崩溃，已停止自动重启",
            Self::SubnetConflict => "虚拟 IP 与其它实例重复",
            Self::ConfigInvalid => "配置字段不合法",
            Self::SecretUnavailable => "网络密钥无法解密，请重新输入",
            Self::RpcUnreachable => "控制面无响应，正在重试",
            Self::PermissionRequired => "需要管理员权限",
            Self::TunDriverMissing => "网络组件未安装",
            Self::TunNameInUse => "虚拟网卡被占用，需清理残留",
        }
    }

    /// 可执行的下一步。
    pub fn hint(self) -> &'static str {
        match self {
            Self::KernelMissing => "在内核管理中导入该版本，或改用已安装版本",
            Self::KernelNotExecutable => "重新导入内核，或杀掉杀软隔离后重试",
            Self::KernelProbeFailed => "手动执行 `core --help` 确认二进制完整",
            Self::KernelChecksumMismatch => "删除该内核目录后重新导入",
            Self::KernelUnsupported => "客户端固定使用 EasyTier 2.7.1，请在内核中心安装该版本",
            Self::KernelDownloadFailed => "检查网络（或系统代理）后重试；也可手动导入",
            Self::LaunchFailed => "查看实例日志末尾 20 行",
            Self::PortConflict => "在实例设置里更换监听端口",
            Self::CrashLoop => "查看日志定位崩溃原因后手动重启",
            Self::SubnetConflict => "把其中一个实例的虚拟 IP 改成同网段的其它地址",
            Self::ConfigInvalid => "打开实例配置修正高亮字段",
            Self::SecretUnavailable => "重新输入网络密钥",
            Self::RpcUnreachable => "等待自动重连，或重启实例",
            Self::PermissionRequired => "进入房间并按提示同意管理员授权以启动 TUN 内核",
            Self::TunDriverMissing => "重新安装 BinTierControl 以修复虚拟网卡组件",
            Self::TunNameInUse => "删除残留的虚拟网卡后重试",
        }
    }

    /// 是否属于「环境问题」而非「产品缺陷」——用于诊断上报分级。
    pub fn is_environment(self) -> bool {
        matches!(
            self,
            Self::PermissionRequired
                | Self::TunDriverMissing
                | Self::TunNameInUse
                | Self::PortConflict
                | Self::SubnetConflict
        )
    }
}

impl std::fmt::Display for FaultCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 展示成 `E2002 端口已被占用`，日志里一眼能搜。
        write!(f, "{} {}", self.code(), self.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique() {
        let all = [
            FaultCode::KernelMissing,
            FaultCode::KernelNotExecutable,
            FaultCode::KernelProbeFailed,
            FaultCode::KernelChecksumMismatch,
            FaultCode::KernelUnsupported,
            FaultCode::LaunchFailed,
            FaultCode::PortConflict,
            FaultCode::CrashLoop,
            FaultCode::SubnetConflict,
            FaultCode::ConfigInvalid,
            FaultCode::SecretUnavailable,
            FaultCode::RpcUnreachable,
            FaultCode::PermissionRequired,
            FaultCode::TunDriverMissing,
            FaultCode::TunNameInUse,
        ];
        let mut codes: Vec<&str> = all.iter().map(|c| c.code()).collect();
        let total = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), total);
    }

    #[test]
    fn code_prefix_matches_category() {
        assert!(FaultCode::KernelMissing.code().starts_with("E1"));
        assert!(FaultCode::PortConflict.code().starts_with("E2"));
        assert!(FaultCode::ConfigInvalid.code().starts_with("E3"));
        assert!(FaultCode::RpcUnreachable.code().starts_with("E4"));
        assert!(FaultCode::PermissionRequired.code().starts_with("E5"));
    }

    #[test]
    fn every_fault_has_message_and_hint() {
        for f in [FaultCode::CrashLoop, FaultCode::TunNameInUse] {
            assert!(!f.message().is_empty());
            assert!(!f.hint().is_empty());
        }
    }
}
