//! 服务器节点档案：可复用的对端地址簿。
//!
//! 用户在「服务器」页维护一组合网常用的对端（公共节点、自建中继、家里服务器），
//! 实例创建/编辑时直接从这里挑，避免每次手敲 `tcp://host:port`。
//!
//! 设计上完全对齐 [`crate::network`] 的档案模式：单个 TOML 账本、原子写、
//! 读操作不建文件。档案按 **id** 定位（名字只是显示用，可改），名字全局唯一，
//! 防止两台不同地址的服务器在列表里重名混淆。

use crate::error::{ConfigError, Result};
use crate::time::now_iso8601;
use serde::{Deserialize, Serialize};

pub const SERVER_SCHEMA_VERSION: u32 = 1;

/// 备注长度上限（字符数）。与网络档案一致。
pub const NOTE_MAX_CHARS: usize = 200;

/// 服务器名长度上限。
pub const NAME_MAX_CHARS: usize = 64;

/// 一条服务器节点档案。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProfile {
    /// 稳定标识（uuid v7）。删了重建不会复活，名字随便改。
    pub id: String,
    /// 显示名。全局唯一，方便在实例对话框的下拉里一眼认出来。
    pub name: String,
    /// 对端地址，形如 `tcp://host:port`（协议与 EasyTier peers 一致）。
    pub addr: String,
    /// 备注：这台服务器是什么、归谁管。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

impl ServerProfile {
    /// 新建一条档案（时间戳取当前）。
    pub fn new(name: &str, addr: &str) -> Self {
        let now = now_iso8601();
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            name: name.trim().to_string(),
            addr: addr.trim().to_string(),
            note: String::new(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_server_name(&self.name)?;
        validate_server_addr(&self.addr)?;
        if self.note.chars().count() > NOTE_MAX_CHARS {
            return Err(ConfigError::validation(
                "server.note",
                format!("length must be <= {NOTE_MAX_CHARS} chars"),
            ));
        }
        Ok(())
    }
}

/// 全部服务器档案的账本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerBook {
    pub schema_version: u32,
    #[serde(default)]
    pub servers: Vec<ServerProfile>,
}

impl Default for ServerBook {
    fn default() -> Self {
        Self {
            schema_version: SERVER_SCHEMA_VERSION,
            servers: Vec::new(),
        }
    }
}

impl ServerBook {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SERVER_SCHEMA_VERSION {
            return Err(ConfigError::UnsupportedSchema {
                found: self.schema_version,
                expected: SERVER_SCHEMA_VERSION,
            });
        }
        // 名字唯一性在账本层兜底（逐条 validate 不查重复）。
        let mut seen = std::collections::HashSet::new();
        for s in &self.servers {
            s.validate()?;
            if !seen.insert(s.name.as_str()) {
                return Err(ConfigError::validation(
                    "server.name",
                    format!("duplicate server name: `{}`", s.name),
                ));
            }
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&ServerProfile> {
        self.servers.iter().find(|s| s.id == id)
    }

    pub fn find_by_name(&self, name: &str) -> Option<&ServerProfile> {
        self.servers.iter().find(|s| s.name == name)
    }
}

/// 服务器名校验。与网络名同等宽松（中文、空格都允许），只拦控制字符与超长。
pub fn validate_server_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(ConfigError::validation(
            "server.name",
            "must not be empty",
        ));
    }
    if name.chars().count() > NAME_MAX_CHARS {
        return Err(ConfigError::validation(
            "server.name",
            format!("length must be <= {NAME_MAX_CHARS} chars"),
        ));
    }
    if name != name.trim() {
        return Err(ConfigError::validation(
            "server.name",
            "must not start or end with whitespace",
        ));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(ConfigError::validation(
            "server.name",
            "must not contain control characters",
        ));
    }
    Ok(())
}

/// 对端地址校验：必须形如 `scheme://host[:port]`。
///
/// 刻意只做**形态**校验，不解析端口范围/域名合法性 —— 与
/// `InstanceConfig` 对 `peers[].uri` 的校验口径一致（那层只查 `://`）。
/// EasyTier 的协议族（tcp/udp/wg/wss/ws…）交给内核报错，这里不硬编码清单。
pub fn validate_server_addr(addr: &str) -> Result<()> {
    let (scheme, rest) = addr.split_once("://").ok_or_else(|| {
        ConfigError::validation(
            "server.addr",
            format!("must look like `tcp://host:port`, got `{addr}`"),
        )
    })?;
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
    {
        return Err(ConfigError::validation(
            "server.addr",
            format!("bad scheme in `{addr}`"),
        ));
    }
    if rest.is_empty() || rest.starts_with('/') {
        return Err(ConfigError::validation(
            "server.addr",
            format!("missing host in `{addr}`"),
        ));
    }
    if addr.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ConfigError::validation(
            "server.addr",
            "must not contain whitespace or control characters",
        ));
    }
    Ok(())
}
