//! 一键诊断：把分散在系统、内核、中心会话与组网运行态里的检查汇总成一份
//! 用户能看懂、能复制给支持人员的清单。
//!
//! 输入只接收**已经脱敏的原始值**（布尔、计数、虚拟 IP、账号名），不接触
//! 服务器地址、对等入口、网络密钥或 machine_id。报告文本因此可以安全复制。

use serde::{Deserialize, Serialize};

/// 单条检查的结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticStatus {
    Ok,
    Warn,
    Fail,
    Skip,
}

/// 一条检查。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticCheckView {
    /// 稳定标识，前端只用于 React key 与动作分派。
    pub id: String,
    pub title: String,
    pub status: DiagnosticStatus,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// 建议的下一步：`open_kernels` / `open_center` / `open_settings` /
    /// `login` / `elevate` / `retry`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticSummaryView {
    pub ok: usize,
    pub warn: usize,
    pub fail: usize,
    pub skip: usize,
}

/// 一键诊断结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticReportView {
    pub generated_at_ms: u64,
    pub summary: DiagnosticSummaryView,
    pub checks: Vec<DiagnosticCheckView>,
    /// 纯文本清单（不含时间，由界面复制时补上本地时间）。
    pub report_text: String,
}

/// 中心组网运行态的**脱敏摘要**：只保留诊断需要的字段。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkHealth {
    pub virtual_ipv4: Option<String>,
    pub room_count: usize,
    pub sampled: bool,
    pub peers_sampled: bool,
    pub traffic_sampled: bool,
}

/// 一次中心会话探测的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CenterProbe {
    /// 本地没有登录会话，未发起网络请求。
    NotLoggedIn,
    /// 中心响应正常；`self_registered` 表示设备列表里能找到本机。
    Ok { self_registered: bool },
    /// 中心拒绝会话（401/403）。
    Unauthorized,
    /// 网络或服务不可达（错误细节不进入报告，避免带出内部地址）。
    Unreachable,
}

/// 诊断输入。字段都是已经脱敏的值，`diagnostics::build` 不接触原始状态对象。
pub struct DiagnosticsInput<'a> {
    pub generated_at_ms: u64,
    pub app_version: &'a str,
    pub platform: &'a str,
    pub elevated: bool,
    pub secret_weak: bool,
    pub kernel_supported: bool,
    pub default_kernel_version: &'a str,
    pub logged_in: bool,
    pub username: Option<&'a str>,
    pub running: bool,
    pub needs_admin: bool,
    pub network: Option<NetworkHealth>,
    pub live: CenterProbe,
}

fn check(
    id: &str,
    title: &str,
    status: DiagnosticStatus,
    detail: impl Into<String>,
    hint: Option<&str>,
    action: Option<&str>,
) -> DiagnosticCheckView {
    DiagnosticCheckView {
        id: id.to_string(),
        title: title.to_string(),
        status,
        detail: detail.into(),
        hint: hint.map(str::to_string),
        action: action.map(str::to_string),
    }
}

/// 生成诊断清单。检查顺序固定：环境 → 运行组件 → 中心 → 组网 → 房间。
pub fn build(input: DiagnosticsInput<'_>) -> DiagnosticReportView {
    let mut checks = Vec::with_capacity(12);

    checks.push(check(
        "client",
        "客户端",
        DiagnosticStatus::Ok,
        format!("{} · {}", input.app_version, input.platform),
        None,
        None,
    ));

    if input.elevated {
        checks.push(check(
            "elevation",
            "管理员权限",
            DiagnosticStatus::Ok,
            "已以管理员权限运行，可直接创建虚拟网卡",
            None,
            None,
        ));
    } else {
        checks.push(check(
            "elevation",
            "管理员权限",
            DiagnosticStatus::Warn,
            "当前为普通权限；进入房间时会按需请求管理员授权以启动 TUN 虚拟网卡",
            Some("在房间页确认系统授权即可，无需重启客户端"),
            Some("elevate"),
        ));
    }

    if input.secret_weak {
        checks.push(check(
            "secret_store",
            "密钥保护",
            DiagnosticStatus::Warn,
            "登录令牌以普通文件保存，保护强度较低",
            Some("建议只在受信任的电脑上使用，并注意系统账户安全"),
            None,
        ));
    } else {
        checks.push(check(
            "secret_store",
            "密钥保护",
            DiagnosticStatus::Ok,
            "登录令牌由系统凭据保护",
            None,
            None,
        ));
    }

    if input.kernel_supported {
        checks.push(check(
            "kernel",
            "运行组件",
            DiagnosticStatus::Ok,
            "已安装 EasyTier 2.7.1",
            None,
            None,
        ));
    } else {
        checks.push(check(
            "kernel",
            "运行组件",
            DiagnosticStatus::Fail,
            "未安装客户端需要的 EasyTier 2.7.1",
            Some("去「运行组件」安装或导入 2.7.1 后再试"),
            Some("open_kernels"),
        ));
    }

    if !input.kernel_supported {
        checks.push(check(
            "kernel_default",
            "默认运行组件",
            DiagnosticStatus::Skip,
            "运行组件未安装，跳过默认版本检查",
            None,
            None,
        ));
    } else if input.default_kernel_version == "2.7.1" {
        checks.push(check(
            "kernel_default",
            "默认运行组件",
            DiagnosticStatus::Ok,
            "默认使用 EasyTier 2.7.1",
            None,
            None,
        ));
    } else {
        checks.push(check(
            "kernel_default",
            "默认运行组件",
            DiagnosticStatus::Warn,
            format!(
                "默认版本为 {}，客户端只使用 2.7.1",
                if input.default_kernel_version.is_empty() {
                    "未设置"
                } else {
                    input.default_kernel_version
                }
            ),
            Some("在「运行组件」里把 EasyTier 2.7.1 设为默认"),
            Some("open_kernels"),
        ));
    }

    if input.logged_in {
        let who = input.username.unwrap_or("当前账号");
        checks.push(check(
            "center_session",
            "中心账号",
            DiagnosticStatus::Ok,
            format!("已登录 {who}"),
            None,
            None,
        ));
    } else {
        checks.push(check(
            "center_session",
            "中心账号",
            DiagnosticStatus::Fail,
            "尚未登录中心，无法组网",
            Some("登录中心后再运行一次诊断"),
            Some("login"),
        ));
    }

    match input.live {
        CenterProbe::NotLoggedIn => {
            checks.push(check(
                "center_live",
                "中心服务",
                DiagnosticStatus::Skip,
                "未登录中心，跳过连通性检查",
                None,
                None,
            ));
            checks.push(check(
                "device_registered",
                "设备登记",
                DiagnosticStatus::Skip,
                "未登录中心，跳过设备登记检查",
                None,
                None,
            ));
        }
        CenterProbe::Ok { self_registered } => {
            checks.push(check(
                "center_live",
                "中心服务",
                DiagnosticStatus::Ok,
                "中心服务响应正常",
                None,
                None,
            ));
            if self_registered {
                checks.push(check(
                    "device_registered",
                    "设备登记",
                    DiagnosticStatus::Ok,
                    "本机已在中心登记",
                    None,
                    None,
                ));
            } else {
                checks.push(check(
                    "device_registered",
                    "设备登记",
                    DiagnosticStatus::Warn,
                    "本机尚未在中心登记",
                    Some("连接一次组网后设备会自动登记"),
                    Some("open_center"),
                ));
            }
        }
        CenterProbe::Unauthorized => {
            checks.push(check(
                "center_live",
                "中心服务",
                DiagnosticStatus::Fail,
                "中心会话已失效",
                Some("重新登录中心后再试"),
                Some("login"),
            ));
            checks.push(check(
                "device_registered",
                "设备登记",
                DiagnosticStatus::Skip,
                "会话失效，跳过设备登记检查",
                None,
                None,
            ));
        }
        CenterProbe::Unreachable => {
            checks.push(check(
                "center_live",
                "中心服务",
                DiagnosticStatus::Fail,
                "无法连接中心服务",
                Some("检查网络连接，或稍后重试"),
                Some("retry"),
            ));
            checks.push(check(
                "device_registered",
                "设备登记",
                DiagnosticStatus::Skip,
                "中心不可达，跳过设备登记检查",
                None,
                None,
            ));
        }
    }

    if !input.logged_in {
        for (id, title) in [
            ("network", "组网连接"),
            ("virtual_ip", "虚拟 IP"),
            ("room_state", "房间运行态"),
        ] {
            checks.push(check(
                id,
                title,
                DiagnosticStatus::Skip,
                "未登录中心，跳过组网检查",
                None,
                None,
            ));
        }
    } else if input.needs_admin {
        checks.push(check(
            "network",
            "组网连接",
            DiagnosticStatus::Fail,
            "TUN 组网内核未启动（未授权或虚拟网卡异常）",
            Some("重新授权并连接；若仍失败，检查运行组件中的 wintun.dll 与残留虚拟网卡，无需重启客户端"),
            Some("elevate"),
        ));
        checks.push(check(
            "virtual_ip",
            "虚拟 IP",
            DiagnosticStatus::Skip,
            "组网未运行，跳过虚拟 IP 检查",
            None,
            None,
        ));
        checks.push(check(
            "room_state",
            "房间运行态",
            DiagnosticStatus::Skip,
            "组网未运行，跳过房间检查",
            None,
            None,
        ));
    } else if !input.running {
        checks.push(check(
            "network",
            "组网连接",
            DiagnosticStatus::Fail,
            "组网未连接",
            Some("在「组网」页点「连接组网」"),
            Some("open_center"),
        ));
        checks.push(check(
            "virtual_ip",
            "虚拟 IP",
            DiagnosticStatus::Skip,
            "组网未运行，跳过虚拟 IP 检查",
            None,
            None,
        ));
        checks.push(check(
            "room_state",
            "房间运行态",
            DiagnosticStatus::Skip,
            "组网未运行，跳过房间检查",
            None,
            None,
        ));
    } else {
        checks.push(check(
            "network",
            "组网连接",
            DiagnosticStatus::Ok,
            "组网内核运行中",
            None,
            None,
        ));

        match input.network.as_ref() {
            Some(net) if net.virtual_ipv4.is_some() => checks.push(check(
                "virtual_ip",
                "虚拟 IP",
                DiagnosticStatus::Ok,
                format!(
                    "已获得虚拟 IP {}",
                    net.virtual_ipv4.as_deref().unwrap_or_default()
                ),
                None,
                None,
            )),
            Some(_) => checks.push(check(
                "virtual_ip",
                "虚拟 IP",
                DiagnosticStatus::Warn,
                "尚未取得虚拟 IP",
                Some("内核可能仍在启动，稍等片刻后重新检查"),
                Some("retry"),
            )),
            None => checks.push(check(
                "virtual_ip",
                "虚拟 IP",
                DiagnosticStatus::Skip,
                "运行态尚未就绪，稍后重新检查",
                None,
                None,
            )),
        }

        match input.network.as_ref() {
            None => checks.push(check(
                "room_state",
                "房间运行态",
                DiagnosticStatus::Skip,
                "运行态尚未就绪，稍后重新检查",
                None,
                None,
            )),
            Some(net) if net.room_count == 0 => checks.push(check(
                "room_state",
                "房间运行态",
                DiagnosticStatus::Warn,
                "已连接，但还没有运行中的房间",
                Some("去「组网」创建或加入一个房间"),
                Some("open_center"),
            )),
            Some(net) => {
                let missing = !net.sampled || !net.peers_sampled || !net.traffic_sampled;
                if missing {
                    checks.push(check(
                        "room_state",
                        "房间运行态",
                        DiagnosticStatus::Warn,
                        format!("{} 个房间在运行，但部分运行态尚未采样", net.room_count),
                        Some("内核可能刚启动，稍后重新检查"),
                        Some("retry"),
                    ));
                } else {
                    checks.push(check(
                        "room_state",
                        "房间运行态",
                        DiagnosticStatus::Ok,
                        format!("{} 个房间运行态采样正常", net.room_count),
                        None,
                        None,
                    ));
                }
            }
        }
    }

    let mut summary = DiagnosticSummaryView::default();
    for c in &checks {
        match c.status {
            DiagnosticStatus::Ok => summary.ok += 1,
            DiagnosticStatus::Warn => summary.warn += 1,
            DiagnosticStatus::Fail => summary.fail += 1,
            DiagnosticStatus::Skip => summary.skip += 1,
        }
    }

    let mut lines = Vec::with_capacity(checks.len() + 1);
    for c in &checks {
        let tag = match c.status {
            DiagnosticStatus::Ok => "正常",
            DiagnosticStatus::Warn => "提醒",
            DiagnosticStatus::Fail => "异常",
            DiagnosticStatus::Skip => "跳过",
        };
        lines.push(format!("[{tag}] {}：{}", c.title, c.detail));
        if let Some(hint) = &c.hint {
            lines.push(format!("  建议：{hint}"));
        }
    }
    lines.push(format!(
        "结论：正常 {} 项，提醒 {} 项，异常 {} 项，跳过 {} 项",
        summary.ok, summary.warn, summary.fail, summary.skip
    ));

    DiagnosticReportView {
        generated_at_ms: input.generated_at_ms,
        summary,
        checks,
        report_text: lines.join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> DiagnosticsInput<'static> {
        DiagnosticsInput {
            generated_at_ms: 1_700_000_000_000,
            app_version: "b1.0.0",
            platform: "windows",
            elevated: true,
            secret_weak: false,
            kernel_supported: true,
            default_kernel_version: "2.7.1",
            logged_in: true,
            username: Some("demo"),
            running: true,
            needs_admin: false,
            network: Some(NetworkHealth {
                virtual_ipv4: Some("10.144.1.1".into()),
                room_count: 2,
                sampled: true,
                peers_sampled: true,
                traffic_sampled: true,
            }),
            live: CenterProbe::Ok {
                self_registered: true,
            },
        }
    }

    fn healthy() -> DiagnosticReportView {
        build(input())
    }

    #[test]
    fn healthy_state_has_no_warnings_or_failures() {
        let report = healthy();
        assert_eq!(report.summary.fail, 0);
        assert_eq!(report.summary.warn, 0);
        assert!(report.summary.ok >= 8);
        assert!(report.report_text.contains("结论："));
        assert!(report.report_text.contains("正常"));
        let client = report.checks.iter().find(|c| c.id == "client").unwrap();
        assert_eq!(client.detail, "b1.0.0 · windows");
    }

    #[test]
    fn logged_out_skips_network_checks() {
        let report = build(DiagnosticsInput {
            logged_in: false,
            username: None,
            running: false,
            network: None,
            live: CenterProbe::NotLoggedIn,
            ..input()
        });
        let by_id = |id: &str| report.checks.iter().find(|c| c.id == id).unwrap();
        assert_eq!(by_id("center_session").status, DiagnosticStatus::Fail);
        assert_eq!(by_id("center_live").status, DiagnosticStatus::Skip);
        assert_eq!(by_id("network").status, DiagnosticStatus::Skip);
        assert_eq!(report.summary.fail, 1);
    }

    #[test]
    fn tun_permission_failure_points_to_elevation() {
        let report = build(DiagnosticsInput {
            elevated: false,
            running: false,
            needs_admin: true,
            network: Some(NetworkHealth::default()),
            ..input()
        });
        let network = report.checks.iter().find(|c| c.id == "network").unwrap();
        assert_eq!(network.status, DiagnosticStatus::Fail);
        assert_eq!(network.action.as_deref(), Some("elevate"));
        let hint = network.hint.as_deref().unwrap_or_default();
        assert!(!hint.contains("以管理员身份重启"), "诊断不应再要求重启客户端：{hint}");
        assert!(!hint.contains("重启 BinTierControl"), "诊断不应再要求重启客户端：{hint}");
        assert!(hint.contains("无需重启客户端"));
        assert!(hint.contains("wintun.dll"));
        // 普通权限本身也应是提醒。
        let elevation = report.checks.iter().find(|c| c.id == "elevation").unwrap();
        assert_eq!(elevation.status, DiagnosticStatus::Warn);
    }

    #[test]
    fn missing_kernel_fails_and_skips_default_version() {
        let report = build(DiagnosticsInput {
            kernel_supported: false,
            running: false,
            ..input()
        });
        let kernel = report.checks.iter().find(|c| c.id == "kernel").unwrap();
        assert_eq!(kernel.status, DiagnosticStatus::Fail);
        assert_eq!(kernel.action.as_deref(), Some("open_kernels"));
        let default = report
            .checks
            .iter()
            .find(|c| c.id == "kernel_default")
            .unwrap();
        assert_eq!(default.status, DiagnosticStatus::Skip);
    }

    #[test]
    fn report_text_never_mentions_private_identifiers() {
        let text = healthy().report_text;
        for banned in [
            "machine_id",
            "peer_urls",
            "network_secret",
            "client_url",
            "config_server",
            "tcp://",
            "udp://",
        ] {
            assert!(!text.contains(banned), "report leaked {banned}");
        }
    }
}
