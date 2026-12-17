//! 把 ACL 规则翻译成 Windows 防火墙规则（L1 代偿）。
//!
//! 作用域：**仅本机**。所有规则显示名统一带 [`RULE_PREFIX`]，
//! 应用前先删掉自己创建的旧规则，再按当前档案重建 —— 用户手建的规则不受影响。
//!
//! 只拼 `New-NetFirewallRule` / `Remove-NetFirewallRule`，参数来自
//! `bin-config` 已校验的枚举、端口和私有网段，不存在自由文本注入。

use std::process::Command;

use crate::error::{PlatformError, Result};

/// 显示名前缀。改它会留下删不掉的孤儿规则，别动。
pub const RULE_PREFIX: &str = "BinTier ACL ";

/// 平台无关的规则描述（由 `bin-ipc` 从 ACL 档案折算）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclSpec {
    pub id: String,
    pub direction_inbound: bool,
    pub allow: bool,
    /// `tcp` / `udp` / `any`（其余值按 any 处理）。
    pub protocol: String,
    pub local_port: Option<u16>,
    pub remote_cidr: String,
}

/// 生成要交给 PowerShell 的完整脚本（预览与真正执行共用）。
pub fn build_script(rules: &[AclSpec]) -> String {
    let mut s = String::new();
    s.push_str("$ErrorActionPreference = 'Stop'\n");
    s.push_str(&format!(
        "Get-NetFirewallRule -DisplayName '{RULE_PREFIX}*' -ErrorAction SilentlyContinue | Remove-NetFirewallRule\n"
    ));
    for r in rules {
        let protocol = match r.protocol.as_str() {
            "tcp" => "TCP",
            "udp" => "UDP",
            _ => "Any",
        };
        s.push_str(&format!(
            "New-NetFirewallRule -DisplayName '{RULE_PREFIX}{}' -Direction {} -Action {} -Protocol {}",
            r.id,
            if r.direction_inbound { "Inbound" } else { "Outbound" },
            if r.allow { "Allow" } else { "Block" },
            protocol,
        ));
        if protocol != "Any" {
            if let Some(port) = r.local_port {
                s.push_str(&format!(" -LocalPort {port}"));
            }
        }
        s.push_str(&format!(
            " -RemoteAddress {} -Profile Any -Enabled True | Out-Null\n",
            r.remote_cidr
        ));
    }
    s.push_str(&format!("Write-Output 'OK {}'\n", rules.len()));
    s
}

/// 应用规则：先清理旧规则，再逐条新增。返回生效条数。
pub fn apply_acl(rules: &[AclSpec]) -> Result<usize> {
    #[cfg(not(windows))]
    {
        let _ = rules;
        return Err(PlatformError::NotSupported("apply_acl"));
    }

    #[cfg(windows)]
    {
        let script = build_script(rules);
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .output()
            .map_err(|e| PlatformError::Firewall(format!("无法启动 PowerShell：{e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let detail = if stderr.trim().is_empty() {
                stdout.trim().to_string()
            } else {
                stderr.trim().to_string()
            };
            return Err(PlatformError::Firewall(if detail.is_empty() {
                "PowerShell 返回失败，但没有输出".to_string()
            } else {
                detail
            }));
        }
        Ok(rules.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> AclSpec {
        AclSpec {
            id: "018f-rule".into(),
            direction_inbound: true,
            allow: false,
            protocol: "tcp".into(),
            local_port: Some(8080),
            remote_cidr: "10.0.0.0/8".into(),
        }
    }

    #[test]
    fn script_clears_own_rules_first() {
        let s = build_script(&[]);
        assert!(s.contains("Get-NetFirewallRule -DisplayName 'BinTier ACL *'"));
        assert!(s.contains("Remove-NetFirewallRule"));
        assert!(s.ends_with("OK 0'\n"));
    }

    #[test]
    fn script_maps_rule_fields() {
        let s = build_script(&[spec()]);
        assert!(s.contains("-DisplayName 'BinTier ACL 018f-rule'"));
        assert!(s.contains("-Direction Inbound"));
        assert!(s.contains("-Action Block"));
        assert!(s.contains("-Protocol TCP"));
        assert!(s.contains("-LocalPort 8080"));
        assert!(s.contains("-RemoteAddress 10.0.0.0/8"));
    }

    #[test]
    fn any_protocol_omits_port() {
        let mut r = spec();
        r.protocol = "any".into();
        let s = build_script(&[r]);
        assert!(s.contains("-Protocol Any"));
        assert!(!s.contains("-LocalPort"));
    }

    #[test]
    fn outbound_and_allow_are_mapped() {
        let mut r = spec();
        r.direction_inbound = false;
        r.allow = true;
        let s = build_script(&[r]);
        assert!(s.contains("-Direction Outbound"));
        assert!(s.contains("-Action Allow"));
    }
}
