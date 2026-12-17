//! 服务档案（`services.bin.toml`）。
//!
//! 「服务」是虚拟网内某个可访问的端点（Web 控制台、RDP、SSH、SMB…）。
//! BinTierControl 只存**怎么找到它**，不代理流量：真正连接由系统自带客户端完成。
//! 所以这里的数据全是展示与打开参数，改坏了最多是打不开，不会动内核配置。
//!
//! 与 [`crate::server`] 一样：单个 TOML 账本、原子写、读操作不建文件，
//! 名字全局唯一（方便用户在下拉里认），主键是 id（改名不丢）。

use crate::error::{ConfigError, Result};
use crate::time::now_iso8601;
use serde::{Deserialize, Serialize};

pub const SERVICE_SCHEMA_VERSION: u32 = 1;

/// 备注与名称长度上限（字符数），与服务器档案一致。
pub const NOTE_MAX_CHARS: usize = 200;
pub const NAME_MAX_CHARS: usize = 64;
pub const USERNAME_MAX_CHARS: usize = 64;

/// 服务的打开方式。决定「打开」按钮调用哪个系统客户端。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceKind {
    /// 浏览器打开 `http://host:port`。
    Http,
    /// 浏览器打开 `https://host:port`。
    Https,
    /// `mstsc /v:host:port`。
    Rdp,
    /// Windows Terminal / 控制台里 `ssh -p port user@host`。
    Ssh,
    /// 资源管理器打开 `\\host`（端口固定 445，仅用于展示）。
    Smb,
    /// 自定义：只复制地址，不自动打开。
    Custom,
}

impl ServiceKind {
    /// 默认端口：新建表单预填用。
    pub fn default_port(self) -> u16 {
        match self {
            Self::Http => 80,
            Self::Https => 443,
            Self::Rdp => 3389,
            Self::Ssh => 22,
            Self::Smb => 445,
            Self::Custom => 0,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Rdp => "rdp",
            Self::Ssh => "ssh",
            Self::Smb => "smb",
            Self::Custom => "custom",
        }
    }
}

/// 一条服务档案。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProfile {
    /// 稳定标识（uuid v7）。
    pub id: String,
    /// 显示名，全局唯一。
    pub name: String,
    pub kind: ServiceKind,
    /// 从哪个实例进入这个网络。实例删了档案还在，界面提示「实例已删除」。
    pub instance_id: String,
    /// 虚拟 IP 或主机名。
    pub host: String,
    /// 端口。`custom` 允许 0（表示「地址里不写端口」）。
    pub port: u16,
    /// SSH / RDP 的登录名，可空。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub username: String,
    /// 备注：这个服务是干什么的。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

impl ServiceProfile {
    pub fn new(name: &str, kind: ServiceKind, instance_id: &str, host: &str, port: u16) -> Self {
        let now = now_iso8601();
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            name: name.trim().to_string(),
            kind,
            instance_id: instance_id.trim().to_string(),
            host: host.trim().to_string(),
            port,
            username: String::new(),
            note: String::new(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    /// 展示用地址：`host:port`；custom 且端口 0 时只显示 host。
    pub fn address(&self) -> String {
        if self.port == 0 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_service_name(&self.name)?;
        if self.instance_id.trim().is_empty() {
            return Err(ConfigError::validation(
                "service.instance_id",
                "must not be empty",
            ));
        }
        validate_host(&self.host)?;
        if self.kind == ServiceKind::Custom {
            // 自定义服务可以只写主机名；其余类型必须有真实端口。
        } else if self.port == 0 {
            return Err(ConfigError::validation(
                "service.port",
                "must be between 1 and 65535",
            ));
        }
        if self.username.chars().count() > USERNAME_MAX_CHARS {
            return Err(ConfigError::validation(
                "service.username",
                format!("length must be <= {USERNAME_MAX_CHARS} chars"),
            ));
        }
        if !self.username.is_empty()
            && !self
                .username
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Err(ConfigError::validation(
                "service.username",
                "only letters, digits, dot, underscore and hyphen are allowed",
            ));
        }
        if self.note.chars().count() > NOTE_MAX_CHARS {
            return Err(ConfigError::validation(
                "service.note",
                format!("length must be <= {NOTE_MAX_CHARS} chars"),
            ));
        }
        Ok(())
    }
}

/// 全部服务档案的账本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceBook {
    pub schema_version: u32,
    #[serde(default)]
    pub services: Vec<ServiceProfile>,
}

impl Default for ServiceBook {
    fn default() -> Self {
        Self {
            schema_version: SERVICE_SCHEMA_VERSION,
            services: Vec::new(),
        }
    }
}

impl ServiceBook {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SERVICE_SCHEMA_VERSION {
            return Err(ConfigError::UnsupportedSchema {
                found: self.schema_version,
                expected: SERVICE_SCHEMA_VERSION,
            });
        }
        let mut seen = std::collections::HashSet::new();
        for s in &self.services {
            s.validate()?;
            if !seen.insert(s.name.as_str()) {
                return Err(ConfigError::validation(
                    "service.name",
                    format!("duplicate service name: `{}`", s.name),
                ));
            }
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&ServiceProfile> {
        self.services.iter().find(|s| s.id == id)
    }

    pub fn find_by_name(&self, name: &str) -> Option<&ServiceProfile> {
        self.services.iter().find(|s| s.name == name)
    }
}

/// 服务名校验：与服务器名同等宽松，只拦控制字符与超长。
pub fn validate_service_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(ConfigError::validation(
            "service.name",
            "must not be empty",
        ));
    }
    if name.chars().count() > NAME_MAX_CHARS {
        return Err(ConfigError::validation(
            "service.name",
            format!("length must be <= {NAME_MAX_CHARS} chars"),
        ));
    }
    if name != name.trim() {
        return Err(ConfigError::validation(
            "service.name",
            "must not start or end with whitespace",
        ));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(ConfigError::validation(
            "service.name",
            "must not contain control characters",
        ));
    }
    Ok(())
}

/// 主机校验：IPv4 字面量，或 DNS 主机名（字母/数字/点/下划线/连字符）。
///
/// 刻意不接受 URL、端口和路径：地址是拼给系统客户端用的，
/// 允许 `://` 或空白会让「打开」变成命令注入面。
pub fn validate_host(host: &str) -> Result<()> {
    if host.is_empty() {
        return Err(ConfigError::validation("service.host", "must not be empty"));
    }
    if host.len() > 253 {
        return Err(ConfigError::validation(
            "service.host",
            "length must be <= 253",
        ));
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(ConfigError::validation(
            "service.host",
            "only host names or IPv4 addresses are allowed",
        ));
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(ConfigError::validation(
                "service.host",
                "each dot-separated label must be 1..=63 chars",
            ));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(ConfigError::validation(
                "service.host",
                "labels must not start or end with a hyphen",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ServiceProfile {
        ServiceProfile::new("家里的 NAS", ServiceKind::Http, "inst-1", "10.126.126.5", 5000)
    }

    #[test]
    fn kind_round_trips_as_lowercase() {
        let s = serde_json::to_string(&ServiceKind::Rdp).unwrap();
        assert_eq!(s, "\"rdp\"");
        let back: ServiceKind = serde_json::from_str("\"ssh\"").unwrap();
        assert_eq!(back, ServiceKind::Ssh);
    }

    #[test]
    fn valid_profile_passes() {
        sample().validate().unwrap();
    }

    #[test]
    fn rejects_url_and_whitespace_in_host() {
        let mut s = sample();
        s.host = "http://10.0.0.1".into();
        assert!(s.validate().is_err());
        s.host = "10.0.0.1 80".into();
        assert!(s.validate().is_err());
        s.host = "-bad.example".into();
        assert!(s.validate().is_err());
    }

    #[test]
    fn non_custom_kind_needs_port() {
        let mut s = sample();
        s.port = 0;
        assert!(s.validate().is_err());
        s.kind = ServiceKind::Custom;
        s.validate().unwrap();
    }

    #[test]
    fn username_is_restricted() {
        let mut s = sample();
        s.username = "root@evil".into();
        assert!(s.validate().is_err());
        s.username = "ops.user-1".into();
        s.validate().unwrap();
    }

    #[test]
    fn book_rejects_duplicate_names() {
        let mut a = sample();
        let mut b = sample();
        b.id = "other".into();
        a.name = "x".into();
        b.name = "x".into();
        let book = ServiceBook {
            schema_version: SERVICE_SCHEMA_VERSION,
            services: vec![a, b],
        };
        assert!(book.validate().is_err());
    }
}
