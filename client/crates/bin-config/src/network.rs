//! 网络档案（`networks.bin.toml`）。
//!
//! 实例配置里的 `network.name` 只是一个字符串，本身没有地方承载「这个网络是干什么的」。
//! 网络档案把它变成一个可描述的实体：备注、规划网段。
//!
//! **主键是网络名，不是 id。** EasyTier 的网络标识是 `name + secret`，但本地 secret
//! 是逐实例的 `dpapi:inst:<id>` 引用，彼此不可比，没法判断「同名两条实例是不是同一个
//! 网络」。所以档案只能挂在名字上，同名不同密钥会共用一份备注 —— 这一点在
//! [`NetworkProfile`] 的注释里也写了一遍，避免以后有人当成 bug 改掉。
//!
//! 档案**不参与**内核参数生成（[`crate::render`] 不读它），它只描述，不改变行为。

use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, Result};
use crate::time::now_iso8601;

/// 档案文件版本。字段全带 `default`，加字段不需要 +1。
pub const NETWORK_SCHEMA_VERSION: u32 = 1;

/// 备注长度上限（字符数）。够写两句用途，再多就该去写文档了。
pub const NOTE_MAX_CHARS: usize = 200;

/// 一条网络档案。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkProfile {
    /// 网络名，与 `InstanceConfig::network.name` 对应，**大小写敏感**。
    pub name: String,
    /// 备注：这个网络连接哪几个地方、给谁用。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// 规划网段（`a.b.c.d/len`）。只做展示与自检，不写进 `core.toml`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cidr: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl NetworkProfile {
    /// 新建一条空档案（时间戳取当前）。
    pub fn new(name: &str) -> Self {
        let now = now_iso8601();
        Self {
            name: name.trim().to_string(),
            note: String::new(),
            cidr: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_network_name(&self.name)?;
        if self.note.chars().count() > NOTE_MAX_CHARS {
            return Err(ConfigError::validation(
                "network.note",
                format!("length must be <= {NOTE_MAX_CHARS} chars"),
            ));
        }
        if let Some(cidr) = &self.cidr {
            validate_cidr(cidr)?;
        }
        Ok(())
    }
}

/// `networks.bin.toml` 的顶层。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkBook {
    pub schema_version: u32,
    #[serde(default)]
    pub networks: Vec<NetworkProfile>,
}

impl Default for NetworkBook {
    fn default() -> Self {
        Self {
            schema_version: NETWORK_SCHEMA_VERSION,
            networks: Vec::new(),
        }
    }
}

impl NetworkBook {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != NETWORK_SCHEMA_VERSION {
            return Err(ConfigError::UnsupportedSchema {
                found: self.schema_version,
                expected: NETWORK_SCHEMA_VERSION,
            });
        }
        for p in &self.networks {
            p.validate()?;
        }
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&NetworkProfile> {
        self.networks.iter().find(|p| p.name == name)
    }
}

/// 网络名校验。
///
/// 刻意**比实例名宽松**：网络名来自 EasyTier（用户可能在别处已经建好了网络，
/// 名字里带空格或中文），这里只拦掉会破坏 TOML/显示的控制字符与超长串。
/// 名字不当路径用，所以不需要 `safe_id` 那套 ASCII 限制。
pub fn validate_network_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(ConfigError::validation(
            "network.name",
            "must not be empty",
        ));
    }
    if name.chars().count() > 64 {
        return Err(ConfigError::validation(
            "network.name",
            "length must be <= 64 chars",
        ));
    }
    if name != name.trim() {
        return Err(ConfigError::validation(
            "network.name",
            "must not start or end with whitespace",
        ));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(ConfigError::validation(
            "network.name",
            "must not contain control characters",
        ));
    }
    Ok(())
}

/// 网段校验：`a.b.c.d/len`，且必须是**网络地址**（主机位为 0）。
///
/// `10.126.126.10/24` 是常见笔误（用户把某台机器的 IP 抄进来了），
/// 静默接受会让「网段」这个字段失去意义，所以直接拒绝。
pub fn validate_cidr(cidr: &str) -> Result<()> {
    parse_cidr(cidr).map(|_| ())
}

/// 解析成 `(网络地址, 掩码长度)`。`0.0.0.0/0` 合法。
pub fn parse_cidr(cidr: &str) -> Result<(Ipv4Addr, u8)> {
    let (addr, len) = cidr.split_once('/').ok_or_else(|| {
        ConfigError::validation("network.cidr", "expected `a.b.c.d/len`, missing `/`")
    })?;
    let ip: Ipv4Addr = addr.trim().parse().map_err(|_| {
        ConfigError::validation("network.cidr", format!("`{}` is not an IPv4 address", addr.trim()))
    })?;
    let len: u8 = len.trim().parse().map_err(|_| {
        ConfigError::validation("network.cidr", "prefix length must be 0..=32")
    })?;
    if len > 32 {
        return Err(ConfigError::validation(
            "network.cidr",
            "prefix length must be 0..=32",
        ));
    }
    // 主机位全 0 才叫网段；`len == 0` 时掩码是全 1，单独处理避免 u32 << 32。
    let host_mask = if len == 0 { u32::MAX } else { u32::MAX >> len };
    if u32::from(ip) & host_mask != 0 {
        return Err(ConfigError::validation(
            "network.cidr",
            format!("`{cidr}` has host bits set (did you mean a network address?)"),
        ));
    }
    Ok((ip, len))
}

/// 规范化用户输入：去空白，空串 → `None`。
pub fn normalize_cidr(input: &str) -> Result<Option<String>> {
    let t = input.trim();
    if t.is_empty() {
        return Ok(None);
    }
    validate_cidr(t)?;
    Ok(Some(t.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_rules_are_looser_than_instance_names() {
        // 中文、空格、点都允许：名字来自 EasyTier，不当路径用。
        assert!(validate_network_name("公司 内网").is_ok());
        assert!(validate_network_name("home.lan").is_ok());
        assert!(validate_network_name("").is_err());
        assert!(validate_network_name(" padded").is_err());
        assert!(validate_network_name("bad\nname").is_err());
        assert!(validate_network_name(&"x".repeat(65)).is_err());
    }

    #[test]
    fn cidr_accepts_only_network_addresses() {
        assert_eq!(
            parse_cidr("10.126.126.0/24").unwrap(),
            (Ipv4Addr::new(10, 126, 126, 0), 24)
        );
        assert!(parse_cidr("0.0.0.0/0").is_ok());
        assert!(parse_cidr("10.126.126.10/24").is_err(), "主机位必须为 0");
        assert!(parse_cidr("10.0.0.0").is_err(), "缺掩码");
        assert!(parse_cidr("10.0.0.0/33").is_err());
        assert!(parse_cidr("10.0.0.300/24").is_err());
        assert!(parse_cidr(" 10.0.0.0/8 ").is_ok(), "两侧空白容忍");
        assert_eq!(normalize_cidr(" 10.0.0.0/8 ").unwrap().as_deref(), Some("10.0.0.0/8"));
        assert_eq!(normalize_cidr("   ").unwrap(), None);
    }

    #[test]
    fn note_length_is_capped() {
        let mut p = NetworkProfile::new("n");
        p.note = "备".repeat(NOTE_MAX_CHARS);
        assert!(p.validate().is_ok());
        p.note.push('注');
        assert!(p.validate().is_err());
    }

    #[test]
    fn roundtrip_toml_keeps_optional_fields_out() {
        let p = NetworkProfile::new("home");
        let body = toml::to_string_pretty(&p).unwrap();
        assert!(!body.contains("note"), "空备注不落盘：{body}");
        assert!(!body.contains("cidr"));

        let book = NetworkBook {
            schema_version: NETWORK_SCHEMA_VERSION,
            networks: vec![p],
        };
        let text = toml::to_string_pretty(&book).unwrap();
        let back: NetworkBook = toml::from_str(&text).unwrap();
        assert_eq!(back, book);
        assert!(back.validate().is_ok());
    }
}
