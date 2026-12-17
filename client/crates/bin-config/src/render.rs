//! `instance.bin.toml` → `core.toml` 渲染。
//!
//! 硬约定（见方案 v2.0 §5.3 / §6.3）：
//! - **不输出 `rpc_portal`**：2.6.x 内核不认该字段（上游 2026-06 才支持），
//!   一律通过命令行 `-r 127.0.0.1:<port>` 传递；
//! - 输出中不含任何 `${VAR}` 占位符，避免触发内核的环境变量展开；
//! - 生成物只读，每次启动重写。

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::schema::{AdvancedFlags, InstanceConfig, InstanceKind};

/// EasyTier `core` 配置文件结构（与 [`InstanceConfig`] 不是同一个东西）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreDoc {
    /// 必须放在最后输出，由 toml 序列化器保证合法顺序。
    pub network_identity: CoreNetworkIdentity,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dhcp: Option<bool>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listeners: Vec<String>,

    #[serde(default, rename = "peer", skip_serializing_if = "Vec::is_empty")]
    pub peers: Vec<CorePeer>,

    #[serde(
        default,
        rename = "proxy_network",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub proxy_networks: Vec<CoreProxy>,

    /// `kind = proxy` 时的本机 SOCKS5 监听端口（内核顶层 `socks5` 键）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socks5: Option<u16>,

    /// `[flags]`：高级开关；与内核默认全部一致时整段省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<CoreFlags>,

    /// 顶层 `[secure_mode]` 段；安全模式关且无密钥时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secure_mode: Option<CoreSecureMode>,
}

/// 与 EasyTier `[flags]` 键名一一对应（内核 2.7.1 `FlagsInConfig`，逐键探针核对）。
///
/// serde 的 `skip_serializing_if` 按**内核默认值**判定（不是 BinTierControl 的 UI 默认值）：
/// 与内核默认一致的键不写，保证「UI 看到什么，内核就跑什么」—— 例如
/// `private_mode` UI 默认开而内核默认关，这个键就必须显式写出去。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct CoreFlags {
    #[serde(skip_serializing_if = "skip_false")]
    pub latency_first: bool,
    /// 内核默认 `false`，UI 默认 `true` —— 默认配置也必须落盘。
    #[serde(skip_serializing_if = "skip_false")]
    pub private_mode: bool,
    #[serde(skip_serializing_if = "skip_true")]
    pub enable_encryption: bool,
    /// 空 = 内核默认（UI「内核默认」选项）。非空时始终写出：内核默认值
    /// 在 protobuf 枚举里，字符串化形式不可靠。
    #[serde(skip_serializing_if = "String::is_empty")]
    pub encryption_algorithm: String,
    #[serde(skip_serializing_if = "skip_false")]
    pub enable_kcp_proxy: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_kcp_input: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub enable_quic_proxy: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_quic_input: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_relay_kcp: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_relay_quic: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub enable_relay_foreign_network_kcp: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub enable_relay_foreign_network_quic: bool,
    #[serde(skip_serializing_if = "is_tcp")]
    pub default_protocol: String,
    #[serde(skip_serializing_if = "skip_false")]
    pub p2p_only: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_p2p: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub need_p2p: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub lazy_p2p: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_udp_hole_punching: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_tcp_hole_punching: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_upnp: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub disable_sym_hole_punching: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub relay_all_peer_rpc: bool,
    #[serde(skip_serializing_if = "skip_true")]
    pub bind_device: bool,
    #[serde(skip_serializing_if = "skip_true")]
    pub multi_thread: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub use_smoltcp: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub no_tun: bool,
    #[serde(skip_serializing_if = "skip_true")]
    pub enable_ipv6: bool,
    #[serde(skip_serializing_if = "is_mtu_default")]
    pub mtu: u16,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub dev_name: String,
    #[serde(skip_serializing_if = "skip_false")]
    pub enable_exit_node: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub proxy_forward_by_system: bool,
    #[serde(skip_serializing_if = "skip_false")]
    pub accept_dns: bool,
    /// 仅转发这些网络的流量（空格分隔，支持通配符）；空 = 不限制（内核默认 `"*"`）。
    /// 对应 AdvancedFlags 的 `enable_foreign_network_whitelist` + `foreign_network_whitelist`：
    /// 内核只有一个字符串字段，没有「启用」开关。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relay_network_whitelist: String,
}

// 内核默认值辅助：skip = 与内核默认一致，交给 gen_default_flags 合并。
fn skip_false(v: &bool) -> bool {
    !*v
}
fn skip_true(v: &bool) -> bool {
    *v
}
fn is_tcp(v: &String) -> bool {
    v == "tcp"
}
fn is_mtu_default(v: &u16) -> bool {
    *v == 1380
}

/// 顶层 `[secure_mode]` 段（零信任 / Noise），与 `[flags]` 平级。
/// 内核字段来自 `SecureModeConfig`：`enabled` / `local_private_key` / `local_public_key`。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct CoreSecureMode {
    pub enabled: bool,
    /// X25519 私钥（base64）；空 = 内核随机生成。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub local_private_key: String,
    /// X25519 公钥（base64）；空 = 内核从私钥派生或随机生成。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub local_public_key: String,
}

impl From<&AdvancedFlags> for CoreFlags {
    fn from(a: &AdvancedFlags) -> Self {
        Self {
            latency_first: a.latency_first,
            private_mode: a.private_mode,
            enable_encryption: a.enable_encryption,
            encryption_algorithm: a.encryption_algorithm.clone(),
            enable_kcp_proxy: a.enable_kcp_proxy,
            disable_kcp_input: a.disable_kcp_input,
            enable_quic_proxy: a.enable_quic_proxy,
            disable_quic_input: a.disable_quic_input,
            disable_relay_kcp: a.disable_relay_kcp,
            disable_relay_quic: a.disable_relay_quic,
            enable_relay_foreign_network_kcp: a.enable_relay_foreign_network_kcp,
            enable_relay_foreign_network_quic: a.enable_relay_foreign_network_quic,
            default_protocol: a.default_protocol.clone(),
            p2p_only: a.p2p_only,
            disable_p2p: a.disable_p2p,
            need_p2p: a.need_p2p,
            lazy_p2p: a.lazy_p2p,
            disable_udp_hole_punching: a.disable_udp_hole_punching,
            disable_tcp_hole_punching: a.disable_tcp_hole_punching,
            disable_upnp: a.disable_upnp,
            disable_sym_hole_punching: a.disable_sym_hole_punching,
            relay_all_peer_rpc: a.relay_all_peer_rpc,
            bind_device: a.bind_device,
            multi_thread: a.multi_thread,
            use_smoltcp: a.use_smoltcp,
            no_tun: a.no_tun,
            enable_ipv6: a.enable_ipv6,
            mtu: a.mtu,
            dev_name: a.dev_name.clone(),
            enable_exit_node: a.enable_exit_node,
            proxy_forward_by_system: a.proxy_forward_by_system,
            accept_dns: a.accept_dns,
            // 内核没有「启用白名单」开关：开了就把名单写进去（内核默认 `*` 放行全部）。
            relay_network_whitelist: if a.enable_foreign_network_whitelist {
                a.foreign_network_whitelist.trim().to_string()
            } else {
                String::new()
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreNetworkIdentity {
    pub network_name: String,
    /// 仅存在于生成物中，写盘后文件权限收紧。
    pub network_secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorePeer {
    pub uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreProxy {
    pub cidr: String,
}

impl CoreDoc {
    /// 由源配置 + 已解密的密钥构造。
    pub fn from_config(cfg: &InstanceConfig, network_secret: &str) -> Self {
        let ipv4 = match cfg.kind {
            // Relay 型不建 TUN，即便配置里填了也不传。
            InstanceKind::Relay => None,
            // Proxy 型不建 TUN 但保留虚拟网身份：socks5 流量以该身份入网。
            InstanceKind::Tun | InstanceKind::Proxy => cfg.network.ipv4.clone(),
        };

        Self {
            network_identity: CoreNetworkIdentity {
                network_name: cfg.network.name.clone(),
                network_secret: network_secret.to_string(),
            },
            instance_name: Some(cfg.name.clone()),
            hostname: Some(cfg.hostname()),
            ipv4,
            dhcp: Some(cfg.network.dhcp),
            listeners: build_listeners(cfg),
            peers: cfg
                .peers
                .iter()
                .map(|p| CorePeer { uri: p.uri.clone() })
                .collect(),
            proxy_networks: cfg
                .proxy_networks
                .iter()
                .map(|n| CoreProxy { cidr: n.cidr.clone() })
                .collect(),
            // 段的省略不能用 AdvancedFlags::is_default()（那是 UI 默认值）：
            // private_mode UI 默认 true / 内核默认 false，用 is_default 会把
            // `private_mode = true` 吞掉，界面显示与实际行为相反。
            // 以序列化结果判空 —— skip 规则（按内核默认）是唯一事实来源。
            flags: {
                let mut cf = CoreFlags::from(&cfg.advanced);
                // Proxy/Relay 都不创建 TUN 设备，强制覆盖高级设置里的 no_tun。
                if cfg.kind != InstanceKind::Tun {
                    cf.no_tun = true;
                }
                let empty = toml::to_string(&cf)
                    .map(|s| s.trim().is_empty())
                    .unwrap_or(false);
                if empty {
                    None
                } else {
                    Some(cf)
                }
            },
            socks5: if cfg.kind == InstanceKind::Proxy {
                cfg.socks5_port
            } else {
                None
            },
            // 安全模式是独立段：开或填了密钥就写，避免密钥被静默丢掉。
            secure_mode: {
                let a = &cfg.advanced;
                if a.secure_mode_enabled || !a.local_private_key.trim().is_empty() {
                    Some(CoreSecureMode {
                        enabled: a.secure_mode_enabled,
                        local_private_key: a.local_private_key.trim().to_string(),
                        local_public_key: String::new(),
                    })
                } else {
                    None
                }
            },
        }
    }
}

/// 监听器串。`ws = true` 时按上游约定占用 `tcp + 1`。
fn build_listeners(cfg: &InstanceConfig) -> Vec<String> {
    let l = &cfg.listeners;
    let mut out = Vec::with_capacity(4);
    out.push(format!("tcp://0.0.0.0:{}", l.tcp));
    out.push(format!("udp://0.0.0.0:{}", l.udp));
    if l.wg != 0 {
        out.push(format!("wg://0.0.0.0:{}", l.wg));
    }
    if l.ws {
        let ws_port = l.tcp.saturating_add(1);
        out.push(format!("ws://0.0.0.0:{ws_port}"));
    }
    out
}

/// 渲染 `core.toml` 文本。
pub fn build_core_toml(
    cfg: &InstanceConfig,
    network_secret: &str,
    generated_at: &str,
) -> Result<String> {
    cfg.validate()?;
    let doc = CoreDoc::from_config(cfg, network_secret);
    let body = toml::to_string_pretty(&doc)?;

    let header = format!(
        "# generated by BinTierControl {ver} — do not edit\n\
         # source : instance.bin.toml (id: {id})\n\
         # kernel : {kernel}\n\
         # at     : {at}\n\
         # note   : RPC portal is passed via `-r` on the command line, never here\n\n",
        ver = crate::APP_VERSION,
        id = cfg.id,
        kernel = cfg.kernel_version,
        at = generated_at,
    );

    Ok(format!("{header}{body}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{AdvancedFlags, InstanceKind, PeerEntry};

    fn sample() -> InstanceConfig {
        let mut cfg = InstanceConfig::new("home-lan");
        cfg.network.name = "home-lan".into();
        cfg.network.secret_ref = "dpapi:inst:01".into();
        cfg.network.ipv4 = Some("10.126.126.10".into());
        cfg.peers.push(PeerEntry {
            uri: "tcp://public.easytier.cn:11010".into(),
        });
        cfg
    }

    #[test]
    fn renders_easytier_schema_not_bintier_schema() {
        let out = build_core_toml(&sample(), "s3cret", "2026-12-08T11:40:00+08:00").unwrap();
        assert!(out.contains("[network_identity]"), "{out}");
        assert!(out.contains("network_secret = \"s3cret\""));
        assert!(out.contains("[[peer]]"), "{out}");
        assert!(out.contains("uri = \"tcp://public.easytier.cn:11010\""));
        // 关键：绝不能出现 rpc_portal（2.6.x 会静默忽略）
        assert!(!out.contains("rpc_portal"), "{out}");
        // 关键：不能出现会被内核展开的占位符
        assert!(!out.contains("${"), "{out}");
    }

    #[test]
    fn rendered_toml_parses_back() {
        let out = build_core_toml(&sample(), "s3cret", "now").unwrap();
        let parsed: CoreDoc = toml::from_str(&out).unwrap();
        assert_eq!(parsed.network_identity.network_name, "home-lan");
        assert_eq!(parsed.peers.len(), 1);
        assert_eq!(parsed.ipv4.as_deref(), Some("10.126.126.10"));
    }

    #[test]
    fn relay_never_emits_ipv4() {
        let mut cfg = sample();
        cfg.kind = InstanceKind::Relay;
        cfg.network.ipv4 = None;
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        assert!(!out.contains("ipv4"), "{out}");
    }

    #[test]
    fn listeners_include_wg_only_when_enabled() {
        let mut cfg = sample();
        cfg.listeners.wg = 11011;
        let doc = CoreDoc::from_config(&cfg, "s");
        assert!(doc.listeners.iter().any(|l| l.starts_with("wg://")));

        cfg.listeners.wg = 0;
        let doc = CoreDoc::from_config(&cfg, "s");
        assert!(!doc.listeners.iter().any(|l| l.starts_with("wg://")));
    }

    #[test]
    fn advanced_flags_render_under_flags_section() {
        let mut cfg = sample();
        cfg.advanced.latency_first = true;
        cfg.advanced.enable_kcp_proxy = true;
        cfg.advanced.mtu = 1400;
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        assert!(out.contains("[flags]"), "{out}");
        assert!(out.contains("latency_first = true"), "{out}");
        assert!(out.contains("enable_kcp_proxy = true"), "{out}");
        assert!(out.contains("mtu = 1400"), "{out}");
    }

    #[test]
    fn default_advanced_writes_only_private_mode() {
        // UI 默认 = private_mode(true) + enable_encryption(true) + ...
        // 内核默认里 private_mode 是 false，所以默认配置也有一行要写。
        let out = build_core_toml(&sample(), "s", "now").unwrap();
        assert!(out.contains("[flags]"), "{out}");
        assert!(out.contains("private_mode = true"), "{out}");
        // 其余 UI 默认 == 内核默认的键不该出现
        assert!(!out.contains("latency_first"), "{out}");
        assert!(!out.contains("mtu"), "{out}");
    }

    /// 全字段可用性：把每个开关拨到与**内核默认**不同的值，core.toml 必须
    /// 一个不少地映射到内核真实键名 —— 白名单两字段合并为 `relay_network_whitelist`，
    /// 安全模式两字段挪到顶层 `[secure_mode]` 段（内核 2.7.1 逐键探针核对）。
    /// 注意 private_mode 取 true（内核默认 false）：这正是 UI 默认值，必须落盘。
    #[test]
    fn all_advanced_fields_render_into_flags_section() {
        let mut cfg = sample();
        cfg.advanced = AdvancedFlags {
            latency_first: true,
            private_mode: true,
            enable_encryption: false,
            encryption_algorithm: "aes-ccm".into(),
            enable_kcp_proxy: true,
            disable_kcp_input: true,
            enable_quic_proxy: true,
            disable_quic_input: true,
            disable_relay_kcp: true,
            disable_relay_quic: true,
            enable_relay_foreign_network_kcp: true,
            enable_relay_foreign_network_quic: true,
            default_protocol: "quic".into(),
            p2p_only: true,
            disable_p2p: true,
            need_p2p: true,
            lazy_p2p: true,
            disable_udp_hole_punching: true,
            disable_tcp_hole_punching: true,
            disable_upnp: true,
            disable_sym_hole_punching: true,
            relay_all_peer_rpc: true,
            bind_device: false,
            multi_thread: false,
            use_smoltcp: true,
            no_tun: true,
            enable_ipv6: false,
            mtu: 1400,
            dev_name: "bintier-test0".into(),
            enable_exit_node: true,
            proxy_forward_by_system: true,
            accept_dns: true,
            enable_foreign_network_whitelist: true,
            foreign_network_whitelist: "netA netB".into(),
            secure_mode_enabled: true,
            local_private_key: "dGVzdC1wcml2YXRlLWtleQ==".into(),
        };
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        let expected = [
            "latency_first = true",
            "private_mode = true",
            "enable_encryption = false",
            r#"encryption_algorithm = "aes-ccm""#,
            "enable_kcp_proxy = true",
            "disable_kcp_input = true",
            "enable_quic_proxy = true",
            "disable_quic_input = true",
            "disable_relay_kcp = true",
            "disable_relay_quic = true",
            "enable_relay_foreign_network_kcp = true",
            "enable_relay_foreign_network_quic = true",
            r#"default_protocol = "quic""#,
            "p2p_only = true",
            "disable_p2p = true",
            "need_p2p = true",
            "lazy_p2p = true",
            "disable_udp_hole_punching = true",
            "disable_tcp_hole_punching = true",
            "disable_upnp = true",
            "disable_sym_hole_punching = true",
            "relay_all_peer_rpc = true",
            "bind_device = false",
            "multi_thread = false",
            "use_smoltcp = true",
            "no_tun = true",
            "enable_ipv6 = false",
            "mtu = 1400",
            r#"dev_name = "bintier-test0""#,
            "enable_exit_node = true",
            "proxy_forward_by_system = true",
            "accept_dns = true",
            // 白名单：UI 两字段 → 内核一个字符串（空格分隔，与 CLI 说明一致）
            r#"relay_network_whitelist = "netA netB""#,
        ];
        assert_eq!(expected.len(), 33, "清单自己要和映射同步");
        for line in expected {
            assert!(out.contains(line), "缺 `{line}`：{out}");
        }
        // [flags] 段内不混入别的段
        let flags_block = out.split("[flags]").nth(1).expect("no [flags] section");
        assert!(flags_block.trim_start().starts_with("latency_first"), "{out}");
        // 安全模式必须在独立的顶层段，绝不能混进 [flags]
        assert!(out.contains("[secure_mode]"), "{out}");
        assert!(out.contains("enabled = true"), "{out}");
        assert!(
            out.contains(r#"local_private_key = "dGVzdC1wcml2YXRlLWtleQ==""#),
            "{out}"
        );
        let secure_block = out.split("[secure_mode]").nth(1).expect("no [secure_mode]");
        assert!(!secure_block.contains("latency_first"), "串段了：{out}");
    }

    /// 白名单关闭时不写 `relay_network_whitelist`（内核默认 `*`）。
    #[test]
    fn whitelist_disabled_omits_relay_whitelist() {
        let mut cfg = sample();
        cfg.advanced.enable_foreign_network_whitelist = false;
        cfg.advanced.foreign_network_whitelist = "netA".into();
        cfg.advanced.latency_first = true; // 触发 [flags] 段
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        assert!(!out.contains("relay_network_whitelist"), "{out}");
    }

    /// Proxy 型：no_tun 强制 true + 顶层 socks5 端口 + 保留虚拟 IP。
    #[test]
    fn proxy_kind_renders_no_tun_and_socks5() {
        let mut cfg = sample();
        cfg.kind = InstanceKind::Proxy;
        cfg.socks5_port = Some(1080);
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        assert!(out.contains("socks5 = 1080"), "{out}");
        assert!(out.contains("no_tun = true"), "{out}");
        assert!(out.contains(&format!("ipv4 = \"{}\"", cfg.network.ipv4.unwrap())), "{out}");
    }

    /// Relay 型渲染不受 socks5_port 残留影响（即使误设了也不输出）。
    #[test]
    fn relay_kind_never_renders_socks5() {
        let mut cfg = sample();
        cfg.kind = InstanceKind::Relay;
        cfg.network.ipv4 = None;
        cfg.network.dhcp = false;
        cfg.socks5_port = Some(1080);
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        assert!(!out.contains("socks5"), "{out}");
    }

    /// 全部与内核默认一致时 [flags] 整段省略。
    #[test]
    fn flags_section_omitted_when_all_match_kernel_defaults() {
        let mut cfg = sample();
        cfg.advanced = AdvancedFlags {
            private_mode: false, // 内核默认
            enable_encryption: true, // 内核默认
            encryption_algorithm: String::new(), // 空 = 内核默认
            default_protocol: "tcp".into(),
            multi_thread: true,
            bind_device: true,
            enable_ipv6: true,
            mtu: 1380,
            ..Default::default()
        };
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        assert!(!out.contains("[flags]"), "{out}");
    }

    /// 安全模式关闭且无密钥 → 不写 [secure_mode] 段。
    #[test]
    fn secure_mode_omitted_when_disabled_and_keyless() {
        let out = build_core_toml(&sample(), "s", "now").unwrap();
        assert!(!out.contains("[secure_mode]"), "{out}");
    }

    /// 只填密钥不开开关也要落盘 —— 密钥绝不能被静默丢掉。
    #[test]
    fn secure_mode_renders_when_key_present_without_toggle() {
        let mut cfg = sample();
        cfg.advanced.local_private_key = "a2V5".into();
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        assert!(out.contains("[secure_mode]"), "{out}");
        assert!(out.contains(r#"local_private_key = "a2V5""#), "{out}");
        assert!(out.contains("enabled = false"), "{out}");
    }

    /// 往返一致性：拨过去的值解析回来必须还在（防 serde 改名/跳过导致丢字段）。
    #[test]
    fn advanced_flags_survive_toml_round_trip() {
        let mut cfg = sample();
        cfg.advanced.encryption_algorithm = "aes-ccm".into();
        cfg.advanced.default_protocol = "wg".into();
        cfg.advanced.mtu = 1234;
        cfg.advanced.dev_name = "tun-x".into();
        cfg.advanced.enable_foreign_network_whitelist = true;
        cfg.advanced.foreign_network_whitelist = "a b c".into();
        cfg.advanced.local_private_key = "abc123==".into();
        cfg.advanced.lazy_p2p = true;
        cfg.advanced.secure_mode_enabled = true;
        let out = build_core_toml(&cfg, "s", "now").unwrap();
        let parsed: CoreDoc = toml::from_str(&out).unwrap();
        let f = parsed.flags.expect("flags missing");
        assert_eq!(f.encryption_algorithm, "aes-ccm");
        assert_eq!(f.default_protocol, "wg");
        assert_eq!(f.mtu, 1234);
        assert_eq!(f.dev_name, "tun-x");
        assert_eq!(f.relay_network_whitelist, "a b c");
        assert!(f.lazy_p2p);
        let sm = parsed.secure_mode.expect("secure_mode missing");
        assert!(sm.enabled);
        assert_eq!(sm.local_private_key, "abc123==");
    }
}
