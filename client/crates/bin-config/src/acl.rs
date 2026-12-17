//! ACL 规则档案（`acl.bin.toml`）。
//!
//! 客户端当前把 ACL 做成本机 **L1 代偿**：把规则翻译成本机
//! Windows 防火墙规则。因此范围被刻意收紧：
//! - 只允许**私有 / 虚拟网段**作为远端（`10/8`、`172.16/12`、`192.168/16`、
//!   `100.64/10`、`169.254/16`），杜绝一条 `0.0.0.0/0` 把整台机器的网络切断；
//! - 只管理显示名以 `BinTier ACL ` 开头的规则，应用时先清掉自己再重建；
//! - 规则只在**本机**生效，不影响同网络的其他成员。

use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, Result};
use crate::network::parse_cidr;
use crate::time::now_iso8601;

pub const ACL_SCHEMA_VERSION: u32 = 1;
pub const NOTE_MAX_CHARS: usize = 200;
pub const NAME_MAX_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AclAction {
    Allow,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AclDirection {
    In,
    Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AclProtocol {
    Tcp,
    Udp,
    Any,
}

impl AclProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
            Self::Any => "any",
        }
    }
}

/// 一条 ACL 规则。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub action: AclAction,
    pub direction: AclDirection,
    pub protocol: AclProtocol,
    /// 仅 tcp/udp 有效；`None` = 所有端口。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_port: Option<u16>,
    /// 远端网段，必须是私有 / 虚拟网段（见模块注释）。
    pub remote_cidr: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

fn default_true() -> bool {
    true
}

impl AclRule {
    pub fn new(
        name: &str,
        action: AclAction,
        direction: AclDirection,
        protocol: AclProtocol,
        local_port: Option<u16>,
        remote_cidr: &str,
    ) -> Self {
        let now = now_iso8601();
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            name: name.trim().to_string(),
            enabled: true,
            action,
            direction,
            protocol,
            local_port,
            remote_cidr: remote_cidr.trim().to_string(),
            note: String::new(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() {
            return Err(ConfigError::validation("acl.name", "must not be empty"));
        }
        if self.name.chars().count() > NAME_MAX_CHARS {
            return Err(ConfigError::validation(
                "acl.name",
                format!("length must be <= {NAME_MAX_CHARS} chars"),
            ));
        }
        if self.name.chars().any(|c| c.is_control()) {
            return Err(ConfigError::validation(
                "acl.name",
                "must not contain control characters",
            ));
        }
        if self.remote_cidr.trim().is_empty() {
            return Err(ConfigError::validation(
                "acl.remote_cidr",
                "must not be empty",
            ));
        }
        let (ip, _) = parse_cidr(&self.remote_cidr).map_err(|_| {
            ConfigError::validation("acl.remote_cidr", "expected `a.b.c.d/len`")
        })?;
        if !is_private_scope(ip) {
            return Err(ConfigError::validation(
                "acl.remote_cidr",
                "remote must be a private / virtual subnet (10/8, 172.16/12, 192.168/16, 100.64/10, 169.254/16)",
            ));
        }
        if self.protocol == AclProtocol::Any && self.local_port.is_some() {
            return Err(ConfigError::validation(
                "acl.local_port",
                "must be empty when protocol is any",
            ));
        }
        if let Some(p) = self.local_port {
            if p == 0 {
                return Err(ConfigError::validation(
                    "acl.local_port",
                    "must be between 1 and 65535",
                ));
            }
        }
        if self.note.chars().count() > NOTE_MAX_CHARS {
            return Err(ConfigError::validation(
                "acl.note",
                format!("length must be <= {NOTE_MAX_CHARS} chars"),
            ));
        }
        Ok(())
    }

    /// `tcp/8080`、`udp/*`、`any`，列表里展示用。
    pub fn port_label(&self) -> String {
        match (self.protocol, self.local_port) {
            (AclProtocol::Any, _) => "any".to_string(),
            (p, Some(port)) => format!("{}/{}", p.as_str(), port),
            (p, None) => format!("{}/*", p.as_str()),
        }
    }
}

/// 是否属于私有 / 虚拟网段。公网地址一律拒绝。
pub fn is_private_scope(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_link_local()
        || (o[0] == 100 && (64..=127).contains(&o[1]))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclBook {
    pub schema_version: u32,
    #[serde(default)]
    pub rules: Vec<AclRule>,
}

impl Default for AclBook {
    fn default() -> Self {
        Self {
            schema_version: ACL_SCHEMA_VERSION,
            rules: Vec::new(),
        }
    }
}

impl AclBook {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != ACL_SCHEMA_VERSION {
            return Err(ConfigError::UnsupportedSchema {
                found: self.schema_version,
                expected: ACL_SCHEMA_VERSION,
            });
        }
        let mut seen = std::collections::HashSet::new();
        for r in &self.rules {
            r.validate()?;
            if !seen.insert(r.name.as_str()) {
                return Err(ConfigError::validation(
                    "acl.name",
                    format!("duplicate acl rule name: `{}`", r.name),
                ));
            }
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&AclRule> {
        self.rules.iter().find(|r| r.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> AclRule {
        AclRule::new(
            "允许本网段访问 NAS",
            AclAction::Allow,
            AclDirection::In,
            AclProtocol::Tcp,
            Some(5000),
            "10.126.126.0/24",
        )
    }

    #[test]
    fn valid_rule_passes() {
        sample().validate().unwrap();
    }

    #[test]
    fn rejects_public_and_any_cidr() {
        let mut r = sample();
        r.remote_cidr = "0.0.0.0/0".into();
        assert!(r.validate().is_err());
        r.remote_cidr = "8.8.8.0/24".into();
        assert!(r.validate().is_err());
        r.remote_cidr = "10.0.0.0/8".into();
        r.validate().unwrap();
    }

    #[test]
    fn any_protocol_forbids_port() {
        let mut r = sample();
        r.protocol = AclProtocol::Any;
        assert!(r.validate().is_err());
        r.local_port = None;
        r.validate().unwrap();
    }

    #[test]
    fn port_label_is_readable() {
        let mut r = sample();
        assert_eq!(r.port_label(), "tcp/5000");
        r.local_port = None;
        assert_eq!(r.port_label(), "tcp/*");
        r.protocol = AclProtocol::Any;
        assert_eq!(r.port_label(), "any");
    }

    #[test]
    fn cgnat_and_link_local_are_allowed() {
        assert!(is_private_scope("100.64.1.2".parse().unwrap()));
        assert!(is_private_scope("169.254.1.2".parse().unwrap()));
        assert!(!is_private_scope("1.1.1.1".parse().unwrap()));
    }
}
