//! `.bin.toml` 数据模型。
//!
//! 这些结构体是 BinTierControl 的**源配置**格式，与 EasyTier 自己的 TOML 不同；
//! 转换逻辑见 [`crate::render`]。

use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, Result};

/// 当前 schema 版本。任何破坏性字段变更都必须 +1 并提供迁移。
pub const SCHEMA_VERSION: u32 = 1;

/// 客户端唯一支持的 EasyTier 内核版本。
///
/// 这是产品约束，不是「默认值」：安装、导入、下载、实例选择与启动都以此为
/// 唯一允许的版本，其它版本一律拒绝。
pub const REQUIRED_KERNEL_VERSION: &str = "2.7.1";
/// 出厂默认内核；客户端固定使用 [`REQUIRED_KERNEL_VERSION`]。
pub const DEFAULT_KERNEL_VERSION: &str = REQUIRED_KERNEL_VERSION;
/// 兼容旧字段：`recommended_kernel_version` 仍会下发，但值同样固定为 2.7.1。
pub const RECOMMENDED_KERNEL_VERSION: &str = REQUIRED_KERNEL_VERSION;

fn default_kernel_version() -> String {
    DEFAULT_KERNEL_VERSION.to_string()
}

fn default_true() -> bool {
    true
}

fn default_locale() -> String {
    "zh-CN".to_string()
}

fn default_theme() -> String {
    "deep-space".to_string()
}

fn default_log_retain_days() -> u32 {
    7
}

fn default_tcp_port() -> u16 {
    11010
}

fn default_udp_port() -> u16 {
    11010
}

/// 内核发布通道。`stable` 才允许作为出厂默认。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum KernelChannel {
    #[default]
    Stable,
    Prerelease,
}

impl KernelChannel {
    pub fn is_stable(self) -> bool {
        matches!(self, Self::Stable)
    }
}

// ---------------------------------------------------------------------------
// global.bin.toml
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalConfig {
    pub schema_version: u32,

    /// 新建实例继承的默认内核版本。
    pub default_kernel_version: String,
    /// 仅用于 UI 提示「有更新可用」，不参与自动升级。
    pub recommended_kernel_version: Option<String>,
    pub channel: KernelChannel,

    /// 在线下载内核。v1.0 起正式支持（curl + 系统代理探测），默认开。
    pub kernel_download_enabled: bool,

    pub locale: String,
    pub theme: String,
    pub tray_enabled: bool,
    pub auto_start: bool,
    /// 程序启动时恢复「上次退出前仍在运行」的实例。
    ///
    /// 与 auto_start 是两件事：auto_start 指开机自启这个程序，本字段指
    /// 程序起来后要不要顺手把上次在跑的实例拉起来。合在一起会让「只想开机
    /// 看一眼状态」的用户被迫连网，所以拆开。
    pub resume_on_launch: bool,
    /// 登录中心后自动连接组网，并在内核退出、睡眠恢复或网络切换后自动重连。
    ///
    /// 只影响中心会话；用户主动点「断开组网」后本轮不再自动拉起。
    pub auto_connect: bool,
    pub log_retain_days: u32,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            default_kernel_version: default_kernel_version(),
            recommended_kernel_version: Some(RECOMMENDED_KERNEL_VERSION.to_string()),
            channel: KernelChannel::Stable,
            kernel_download_enabled: true,
            locale: default_locale(),
            theme: default_theme(),
            tray_enabled: default_true(),
            auto_start: false,
            resume_on_launch: false,
            auto_connect: true,
            log_retain_days: default_log_retain_days(),
        }
    }
}

impl GlobalConfig {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ConfigError::UnsupportedSchema {
                found: self.schema_version,
                expected: SCHEMA_VERSION,
            });
        }
        if self.default_kernel_version.trim().is_empty() {
            return Err(ConfigError::validation(
                "default_kernel_version",
                "must not be empty",
            ));
        }
        if self.log_retain_days == 0 {
            return Err(ConfigError::validation(
                "log_retain_days",
                "must be >= 1",
            ));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// instance.bin.toml
// ---------------------------------------------------------------------------

/// 实例类型。
///
/// - `Tun`：创建 TUN 网卡，主机可被虚拟网访问（需要管理员权限）；
/// - `Relay`：`ipv4` 留空、不建 TUN，只做转发（适合 Linux 中转节点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum InstanceKind {
    #[default]
    Tun,
    Relay,
    /// 无 TUN 代理组网：不创建虚拟网卡，本机经内核 SOCKS5 端口访问虚拟网。
    /// 免管理员权限（E5001 不触发）；ICMP/ping 不通，无法配代理的软件不可达。
    Proxy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkSection {
    /// EasyTier `network_name`。
    pub name: String,
    /// 密钥引用，例如 `dpapi:inst:<id>`；**不存明文**。
    pub secret_ref: String,
    /// 虚拟 IPv4。`Relay` 型必须留空。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ipv4: Option<String>,
    #[serde(default)]
    pub dhcp: bool,
}

impl Default for NetworkSection {
    fn default() -> Self {
        Self {
            name: String::new(),
            secret_ref: String::new(),
            ipv4: None,
            dhcp: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenersSection {
    pub tcp: u16,
    pub udp: u16,
    /// `0` 表示关闭 WireGuard 监听。
    #[serde(default)]
    pub wg: u16,
    #[serde(default)]
    pub ws: bool,
}

impl Default for ListenersSection {
    fn default() -> Self {
        Self {
            tcp: default_tcp_port(),
            udp: default_udp_port(),
            wg: 0,
            ws: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerEntry {
    /// 形如 `tcp://public.easytier.cn:11010`。
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyNetwork {
    /// 形如 `192.168.1.0/24`。
    pub cidr: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RuntimeSection {
    /// 由端口分配器写回；`0` 表示尚未分配，用户不应手改。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rpc_port: u16,
    /// 最近一次启动的内核 pid。分离式拉起时靠它跨进程识别「已在运行」
    /// 与执行 `stop`；进程退出后由下一次 status/start 清理。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pid: u32,
}

impl RuntimeSection {
    /// 全空时不写 `[runtime]` 段，保持配置文件干净。
    pub fn is_empty(&self) -> bool {
        self.rpc_port == 0 && self.pid == 0
    }
}

/// EasyTier `[flags]` 高级开关（对齐 BinEasyTier 高级设置页）。
///
/// 默认值与 EasyTier / BinEasyTier 一致；渲染时只写**非默认**项，
/// 避免 core.toml 被几十行 false 刷屏。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct AdvancedFlags {
    // 基础
    /// 选路优先低延迟而非高带宽。
    pub latency_first: bool,
    /// 私有模式：拒绝转发非本网络流量。
    pub private_mode: bool,

    // 加密
    pub enable_encryption: bool,
    /// `aes-gcm` / `aes-ccm` 等；空则内核默认。
    pub encryption_algorithm: String,

    // 传输
    pub enable_kcp_proxy: bool,
    pub disable_kcp_input: bool,
    pub enable_quic_proxy: bool,
    pub disable_quic_input: bool,
    pub disable_relay_kcp: bool,
    pub disable_relay_quic: bool,
    pub enable_relay_foreign_network_kcp: bool,
    pub enable_relay_foreign_network_quic: bool,
    /// `tcp` / `udp` / `wg` / `ws` / `quic`。
    pub default_protocol: String,

    // P2P
    pub p2p_only: bool,
    pub disable_p2p: bool,
    pub need_p2p: bool,
    pub lazy_p2p: bool,
    pub disable_udp_hole_punching: bool,
    pub disable_tcp_hole_punching: bool,
    pub disable_upnp: bool,
    pub disable_sym_hole_punching: bool,
    pub relay_all_peer_rpc: bool,
    pub bind_device: bool,

    // 性能与系统
    pub multi_thread: bool,
    pub use_smoltcp: bool,
    pub no_tun: bool,
    pub enable_ipv6: bool,
    pub mtu: u16,
    /// 自定义 TUN 设备名；空则自动生成。
    pub dev_name: String,

    // 网络服务
    pub enable_exit_node: bool,
    /// 系统转发（子网代理禁用内置 NAT）。
    pub proxy_forward_by_system: bool,
    /// 魔法 DNS。
    pub accept_dns: bool,
    pub enable_foreign_network_whitelist: bool,
    /// 空格分隔的网络名白名单。
    pub foreign_network_whitelist: String,

    // 安全模式
    pub secure_mode_enabled: bool,
    /// X25519 私钥（base64）。
    pub local_private_key: String,
}

impl Default for AdvancedFlags {
    fn default() -> Self {
        Self {
            latency_first: false,
            private_mode: true,
            enable_encryption: true,
            encryption_algorithm: "aes-gcm".into(),
            enable_kcp_proxy: false,
            disable_kcp_input: false,
            enable_quic_proxy: false,
            disable_quic_input: false,
            disable_relay_kcp: false,
            disable_relay_quic: false,
            enable_relay_foreign_network_kcp: false,
            enable_relay_foreign_network_quic: false,
            default_protocol: "tcp".into(),
            p2p_only: false,
            disable_p2p: false,
            need_p2p: false,
            lazy_p2p: false,
            disable_udp_hole_punching: false,
            disable_tcp_hole_punching: false,
            disable_upnp: false,
            disable_sym_hole_punching: false,
            relay_all_peer_rpc: false,
            bind_device: true,
            multi_thread: true,
            use_smoltcp: false,
            no_tun: false,
            enable_ipv6: true,
            mtu: 1380,
            dev_name: String::new(),
            enable_exit_node: false,
            proxy_forward_by_system: false,
            accept_dns: false,
            enable_foreign_network_whitelist: false,
            foreign_network_whitelist: String::new(),
            secure_mode_enabled: false,
            local_private_key: String::new(),
        }
    }
}

impl AdvancedFlags {
    /// 是否与默认完全一致（决定要不要写 `[flags]`）。
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceConfig {
    pub schema_version: u32,

    /// ULID/UUIDv7，创建后永不变；实例目录以它命名。
    pub id: String,
    /// 用户可见名，可改。
    pub name: String,
    #[serde(default)]
    pub kind: InstanceKind,
    pub kernel_version: String,

    pub network: NetworkSection,
    #[serde(default)]
    pub listeners: ListenersSection,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peers: Vec<PeerEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_networks: Vec<ProxyNetwork>,

    /// EasyTier `[flags]` 高级开关；默认即可，不必每项都填。
    #[serde(default, skip_serializing_if = "AdvancedFlags::is_default")]
    pub advanced: AdvancedFlags,

    /// `kind = proxy` 时的本机 SOCKS5 监听端口（内核顶层 `socks5` 键）。
    /// 其他 kind 下必须为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socks5_port: Option<u16>,

    #[serde(default, skip_serializing_if = "RuntimeSection::is_empty")]
    pub runtime: RuntimeSection,
}

impl InstanceConfig {
    /// 新建实例：默认继承 Stable 内核。
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id: uuid::Uuid::now_v7().to_string(),
            name: name.into(),
            kind: InstanceKind::Tun,
            kernel_version: default_kernel_version(),
            network: NetworkSection::default(),
            listeners: ListenersSection::default(),
            peers: Vec::new(),
            proxy_networks: Vec::new(),
            advanced: AdvancedFlags::default(),
            socks5_port: None,
            runtime: RuntimeSection::default(),
        }
    }

    /// 用于 EasyTier `--hostname`，长度受限于 32 字符。
    /// 直接取实例名（用户编辑时输入的名称），不再加 `bintier-` 前缀。
    pub fn hostname(&self) -> String {
        let mut s = String::new();
        for c in self.name.chars() {
            if s.len() >= 32 {
                break;
            }
            s.push(if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            });
        }
        let s = s.trim_matches('-').to_string();
        if s.is_empty() {
            "bintier".into()
        } else {
            s
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ConfigError::UnsupportedSchema {
                found: self.schema_version,
                expected: SCHEMA_VERSION,
            });
        }

        validate_instance_name(&self.name)?;

        if self.id.trim().is_empty() {
            return Err(ConfigError::validation("id", "must not be empty"));
        }
        if self.kernel_version.trim().is_empty() {
            return Err(ConfigError::validation(
                "kernel_version",
                "must not be empty",
            ));
        }
        if self.network.name.trim().is_empty() {
            return Err(ConfigError::validation("network.name", "must not be empty"));
        }
        if self.network.secret_ref.trim().is_empty() {
            return Err(ConfigError::validation(
                "network.secret_ref",
                "must not be empty",
            ));
        }

        match self.kind {
            InstanceKind::Tun => {
                if !self.network.dhcp && self.network.ipv4.is_none() {
                    return Err(ConfigError::validation(
                        "network.ipv4",
                        "kind=tun requires ipv4 or dhcp=true",
                    ));
                }
            }
            InstanceKind::Relay => {
                if self.network.ipv4.is_some() {
                    return Err(ConfigError::validation(
                        "network.ipv4",
                        "kind=relay must leave ipv4 empty (no TUN device)",
                    ));
                }
            }
            InstanceKind::Proxy => {
                if self.network.ipv4.is_none() && !self.network.dhcp {
                    return Err(ConfigError::validation(
                        "network.ipv4",
                        "kind=proxy requires ipv4 or dhcp=true (本机需要虚拟网身份)",
                    ));
                }
                match self.socks5_port {
                    Some(port) if port > 0 => {}
                    _ => {
                        return Err(ConfigError::validation(
                            "socks5_port",
                            "kind=proxy requires a socks5 listen port",
                        ));
                    }
                }
            }
        }

        if let Some(ip) = &self.network.ipv4 {
            ip.parse::<Ipv4Addr>()
                .map_err(|_| ConfigError::validation("network.ipv4", "not a valid IPv4"))?;
        }

        if self.listeners.tcp == 0 {
            return Err(ConfigError::validation("listeners.tcp", "must be >= 1"));
        }
        if self.listeners.udp == 0 {
            return Err(ConfigError::validation("listeners.udp", "must be >= 1"));
        }
        if self.listeners.wg != 0 && self.listeners.wg < 1024 {
            return Err(ConfigError::validation(
                "listeners.wg",
                "must be 0 (disabled) or >= 1024",
            ));
        }

        for (i, p) in self.peers.iter().enumerate() {
            if !p.uri.contains("://") {
                return Err(ConfigError::validation(
                    "peers[].uri",
                    format!("peer #{i} must look like `tcp://host:port`, got `{}`", p.uri),
                ));
            }
        }

        for (i, n) in self.proxy_networks.iter().enumerate() {
            if !n.cidr.contains('/') {
                return Err(ConfigError::validation(
                    "proxy_networks[].cidr",
                    format!("entry #{i} must be a CIDR, got `{}`", n.cidr),
                ));
            }
        }

        Ok(())
    }
}

fn is_zero<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// 实例名必须是安全的文件名，且不能以 `-`/`.` 开头。
pub fn validate_instance_name(name: &str) -> Result<()> {
    let len = name.chars().count();
    if len == 0 || len > 48 {
        return Err(ConfigError::validation(
            "name",
            "length must be 1..=48 chars",
        ));
    }
    if name.starts_with('-') || name.starts_with('.') {
        return Err(ConfigError::validation(
            "name",
            "must not start with `-` or `.`",
        ));
    }
    for c in name.chars() {
        let ok = c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if !ok {
            return Err(ConfigError::validation(
                "name",
                format!("character `{c}` is not allowed (use a-z A-Z 0-9 - _)"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_instance_defaults_to_stable_kernel() {
        let cfg = InstanceConfig::new("home-lan");
        assert_eq!(cfg.kernel_version, DEFAULT_KERNEL_VERSION);
        assert_eq!(cfg.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn old_global_config_defaults_auto_connect_on() {
        // 升级前的 global.bin.toml 没有 auto_connect：缺字段必须落回默认值。
        let old = serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "default_kernel_version": DEFAULT_KERNEL_VERSION,
        });
        let cfg: GlobalConfig = serde_json::from_value(old).unwrap();
        assert!(cfg.auto_connect, "老配置升级后应默认开启自动连接");

        let off = serde_json::json!({ "auto_connect": false });
        let cfg: GlobalConfig = serde_json::from_value(off).unwrap();
        assert!(!cfg.auto_connect, "用户显式关闭必须保留");
    }

    #[test]
    fn relay_rejects_ipv4() {
        let mut cfg = InstanceConfig::new("relay-test");
        cfg.kind = InstanceKind::Relay;
        cfg.network.name = "relay-test".into();
        cfg.network.secret_ref = "dpapi:inst:x".into();
        cfg.network.ipv4 = Some("10.126.126.2".into());
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn tun_requires_ip_or_dhcp() {
        let mut cfg = InstanceConfig::new("home-lan");
        cfg.network.name = "home-lan".into();
        cfg.network.secret_ref = "dpapi:inst:x".into();
        assert!(cfg.validate().is_err());
        cfg.network.dhcp = true;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn instance_name_is_filename_safe() {
        assert!(validate_instance_name("home-lan_1").is_ok());
        assert!(validate_instance_name("../etc").is_err());
        assert!(validate_instance_name("有中文").is_err());
        assert!(validate_instance_name("").is_err());
    }

    #[test]
    fn hostname_is_truncated() {
        let mut cfg = InstanceConfig::new("a".repeat(48));
        cfg.name = "a".repeat(48);
        assert!(cfg.hostname().len() <= 32);
    }

    #[test]
    fn hostname_uses_instance_name_without_prefix() {
        let mut cfg = InstanceConfig::new("ccb");
        cfg.name = "ccb".into();
        assert_eq!(cfg.hostname(), "ccb");

        cfg.name = "my-laptop".into();
        assert_eq!(cfg.hostname(), "my-laptop");
    }
}
