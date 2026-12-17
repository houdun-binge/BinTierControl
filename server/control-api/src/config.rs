use std::sync::Arc;

use anyhow::Context;
use serde::Deserialize;

/// 本地开发与官方中心默认示例使用的内部令牌。非回环监听时禁止使用。
pub const DEV_INTERNAL_TOKEN: &str = "dev-internal-token";
/// 官方 easytier-web 默认 admin 账号口令（官方库种子值）。生产部署前必须修改。
pub const DEFAULT_OFFICIAL_ADMIN_PASSWORD: &str = "21232f297a57a5a743894a0e4a801fc3";
/// 非回环部署时内部令牌的最小长度。
const MIN_PRODUCTION_INTERNAL_TOKEN_LEN: usize = 16;

/// 运行配置。全部来自环境变量，前缀 `BINTIER_`。
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// control-api 监听地址。
    pub listen: String,
    /// easytier-web 的 REST 基地址，如 http://127.0.0.1:11211
    pub easytier_web_url: String,
    /// easytier-web 的 internal-auth-token。
    pub internal_token: String,
    /// 官方 easytier-web 的 SQLite 数据库路径（用户表与房间表都在这里）。
    pub web_db_path: String,
    /// 下发给客户端的 config-server 入口（不含账号令牌）。
    ///
    /// 客户端登录成功后才会拿到它；客户端展示层不显示该地址。
    pub config_server_url: String,
    /// 审计日志保留天数；启动与每 6 小时清理一次。
    pub audit_retention_days: i64,
    /// `/metrics` 的独立 Bearer 令牌；未设置时不挂载该路由。
    pub metrics_token: Option<String>,
    /// 指标令牌轮换窗口内仍可接受的旧令牌；必须与新令牌同时配置。
    pub metrics_token_previous: Option<String>,
    /// 允许跨域访问 API 的浏览器 Origin 白名单（空表示不开放跨域）。
    pub cors_origins: Vec<String>,
    /// 受管中继数据面部署参数。只有显式启用并由独立网关进程接管时才允许
    /// 开启等级速率/流量强制字段。
    pub relay: RelayConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RelayConfig {
    pub enabled: bool,
    /// 受管中继的速率/流量强制能力是否已完成部署验证。即便网关已启用，
    /// 未显式确认该能力前也不开放等级速率与流量额度字段。
    pub traffic_limits_enabled: bool,
    pub bind_host: String,
    pub public_host: String,
    pub port_start: u16,
    pub port_end: u16,
}

impl RelayConfig {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            traffic_limits_enabled: false,
            bind_host: "127.0.0.1".to_string(),
            public_host: String::new(),
            port_start: 41_000,
            port_end: 41_999,
        }
    }

    pub fn from_env() -> anyhow::Result<Self> {
        let enabled = parse_bool_env("BINTIER_RELAY_ENABLED", false)?;
        let traffic_limits_enabled =
            parse_bool_env("BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED", false)?;
        let bind_host = std::env::var("BINTIER_RELAY_BIND_HOST")
            .unwrap_or_else(|_| "127.0.0.1".to_string())
            .trim()
            .to_string();
        let public_host = std::env::var("BINTIER_RELAY_PUBLIC_HOST")
            .unwrap_or_default()
            .trim()
            .to_string();
        let port_start = parse_port_env("BINTIER_RELAY_PORT_START", 41_000)?;
        let port_end = parse_port_env("BINTIER_RELAY_PORT_END", 41_999)?;
        validate_relay_host(&bind_host, "BINTIER_RELAY_BIND_HOST")?;
        if port_start > port_end {
            anyhow::bail!("BINTIER_RELAY_PORT_START 不能大于 BINTIER_RELAY_PORT_END");
        }
        if enabled {
            validate_relay_host(&public_host, "BINTIER_RELAY_PUBLIC_HOST")?;
        }
        if traffic_limits_enabled && !enabled {
            anyhow::bail!(
                "BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED=true 需要同时启用 BINTIER_RELAY_ENABLED=true"
            );
        }
        Ok(Self {
            enabled,
            traffic_limits_enabled,
            bind_host,
            public_host,
            port_start,
            port_end,
        })
    }

    /// 生成仅写入客户端内核配置的受管入口；客户端展示层继续统一脱敏。
    pub fn public_endpoint(&self, port: u16) -> String {
        let host = self.public_host.trim();
        if host.contains(':') && !host.starts_with('[') {
            format!("tcp://[{host}]:{port}")
        } else {
            format!("tcp://{host}:{port}")
        }
    }

    pub fn endpoint_host_only_for_tests(&self, port: u16) -> String {
        self.public_endpoint(port)
    }
}

impl Config {
    pub fn from_env() -> anyhow::Result<Arc<Self>> {
        let audit_retention_days = match std::env::var("BINTIER_AUDIT_RETENTION_DAYS") {
            Ok(raw) => parse_retention_days(&raw)?,
            Err(_) => 180,
        };
        let metrics_token = std::env::var("BINTIER_METRICS_TOKEN")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let metrics_token_previous = std::env::var("BINTIER_METRICS_TOKEN_PREVIOUS")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        validate_metrics_token_rotation(
            metrics_token.as_deref(),
            metrics_token_previous.as_deref(),
        )?;
        let listen = std::env::var("BINTIER_LISTEN")
            .unwrap_or_else(|_| "127.0.0.1:18080".to_string());
        let internal_token = std::env::var("BINTIER_INTERNAL_TOKEN")
            .unwrap_or_else(|_| DEV_INTERNAL_TOKEN.to_string());
        validate_runtime_security(&listen, &internal_token)?;
        let cors_origins = parse_cors_origins(
            &std::env::var("BINTIER_CORS_ORIGINS").unwrap_or_default(),
        )?;

        let cfg = Self {
            listen,
            easytier_web_url: std::env::var("BINTIER_EASYTier_WEB_URL")
                .or_else(|_| std::env::var("BINTIER_EASYTIER_WEB_URL"))
                .unwrap_or_else(|_| "http://127.0.0.1:11211".to_string()),
            internal_token,
            web_db_path: std::env::var("BINTIER_WEB_DB")
                .unwrap_or_else(|_| ".runtime/center/et.db".to_string()),
            config_server_url: std::env::var("BINTIER_CONFIG_SERVER_URL")
                .unwrap_or_else(|_| "udp://127.0.0.1:22020".to_string()),
            audit_retention_days,
            metrics_token,
            metrics_token_previous,
            cors_origins,
            relay: RelayConfig::from_env()?,
        };
        if cfg.listen.is_empty() {
            anyhow::bail!("BINTIER_LISTEN 不能为空");
        }
        if !cfg.config_server_url.contains("://") {
            anyhow::bail!(
                "BINTIER_CONFIG_SERVER_URL 必须形如 udp://host:22020，当前为 {}",
                cfg.config_server_url
            );
        }
        Ok(Arc::new(cfg))
    }

    /// 是否仅在本机回环地址监听。回环部署继续允许开发默认令牌。
    pub fn is_loopback_listen(&self) -> bool {
        listen_is_loopback(&self.listen)
    }
}

/// 解析浏览器 Origin 白名单；只接受纯 `http(s)://host[:port]`，拒绝通配符、
/// 路径、查询参数与内嵌凭据，避免把 CORS 许可放宽到任意来源。
pub fn parse_cors_origins(raw: &str) -> anyhow::Result<Vec<String>> {
    let mut origins = Vec::new();
    for part in raw.split(',') {
        let entry = part.trim();
        if entry.is_empty() {
            continue;
        }
        if entry.contains('*') {
            anyhow::bail!("BINTIER_CORS_ORIGINS 不允许通配符：{entry}");
        }
        let parsed = reqwest::Url::parse(entry)
            .with_context(|| format!("BINTIER_CORS_ORIGINS 中存在无效 Origin：{entry}"))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            anyhow::bail!("BINTIER_CORS_ORIGINS 只接受 http/https Origin：{entry}");
        }
        if parsed.path() != "/"
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            anyhow::bail!(
                "BINTIER_CORS_ORIGINS 只能是协议+主机+可选端口，不能包含路径、查询参数或凭据：{entry}"
            );
        }
        let origin = parsed.origin().ascii_serialization();
        if !origins.contains(&origin) {
            origins.push(origin);
        }
    }
    Ok(origins)
}

fn listen_is_loopback(listen: &str) -> bool {
    let trimmed = listen.trim();
    if let Ok(addr) = trimmed.parse::<std::net::SocketAddr>() {
        return addr.ip().is_loopback();
    }
    match trimmed.rsplit_once(':') {
        Some((host, _)) => host.trim_matches(['[', ']']).eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// 非回环监听必须使用显式配置的强内部令牌，禁止静默使用开发默认值。
pub fn validate_runtime_security(listen: &str, internal_token: &str) -> anyhow::Result<()> {
    if internal_token.trim().is_empty() {
        anyhow::bail!("BINTIER_INTERNAL_TOKEN 不能为空");
    }
    if listen_is_loopback(listen) {
        return Ok(());
    }
    if internal_token == DEV_INTERNAL_TOKEN {
        anyhow::bail!(
            "非回环监听 {listen} 不能使用开发默认内部令牌；请通过 BINTIER_INTERNAL_TOKEN 配置至少 {MIN_PRODUCTION_INTERNAL_TOKEN_LEN} 位的高强度随机值，并与 easytier-web 保持一致"
        );
    }
    if internal_token.chars().count() < MIN_PRODUCTION_INTERNAL_TOKEN_LEN {
        anyhow::bail!(
            "非回环监听 {listen} 的 BINTIER_INTERNAL_TOKEN 至少需要 {MIN_PRODUCTION_INTERNAL_TOKEN_LEN} 位"
        );
    }
    Ok(())
}

fn parse_bool_env(name: &str, default: bool) -> anyhow::Result<bool> {
    match std::env::var(name) {
        Ok(raw) => match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            _ => anyhow::bail!("{name} 必须是 true/false"),
        },
        Err(_) => Ok(default),
    }
}

fn validate_metrics_token_rotation(
    current: Option<&str>,
    previous: Option<&str>,
) -> anyhow::Result<()> {
    if let Some(previous) = previous {
        let Some(current) = current else {
            anyhow::bail!(
                "BINTIER_METRICS_TOKEN_PREVIOUS 需要同时配置 BINTIER_METRICS_TOKEN"
            );
        };
        if current == previous {
            anyhow::bail!(
                "BINTIER_METRICS_TOKEN_PREVIOUS 不能与 BINTIER_METRICS_TOKEN 相同"
            );
        }
    }
    Ok(())
}

fn parse_port_env(name: &str, default: u16) -> anyhow::Result<u16> {
    match std::env::var(name) {
        Ok(raw) => {
            let port: u16 = raw
                .trim()
                .parse()
                .with_context(|| format!("{name} 必须是 1..=65535 的端口"))?;
            if port == 0 {
                anyhow::bail!("{name} 必须是 1..=65535 的端口");
            }
            Ok(port)
        }
        Err(_) => Ok(default),
    }
}

fn validate_relay_host(host: &str, name: &str) -> anyhow::Result<()> {
    if host.is_empty()
        || host.chars().any(|c| c.is_whitespace() || c.is_control())
        || host.contains("://")
        || host.chars().any(|c| matches!(c, '/' | '@' | '?' | '#'))
        || host.contains('[') != host.contains(']')
    {
        anyhow::bail!("{name} 必须是不带协议与路径的主机名或 IP 地址");
    }
    Ok(())
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn check<T: Send + Sync>() {}
    check::<Config>();
}

pub fn load() -> anyhow::Result<Arc<Config>> {
    Config::from_env().context("加载配置失败")
}

/// 审计保留天数必须是正整数；不接受静默关闭清理。
pub fn parse_retention_days(raw: &str) -> anyhow::Result<i64> {
    let days: i64 = raw
        .trim()
        .parse()
        .with_context(|| format!("BINTIER_AUDIT_RETENTION_DAYS 不是整数：{raw}"))?;
    if days < 1 {
        anyhow::bail!("BINTIER_AUDIT_RETENTION_DAYS 必须大于 0，当前为 {days}");
    }
    Ok(days)
}

#[cfg(test)]
mod tests {
    use super::{
        parse_bool_env, parse_cors_origins, parse_retention_days, validate_metrics_token_rotation,
        validate_runtime_security, RelayConfig,
    };

    #[test]
    fn retention_days_are_positive_integers() {
        assert_eq!(parse_retention_days("180").unwrap(), 180);
        for bad in ["", "0", "-5", "abc"] {
            assert!(parse_retention_days(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn disabled_relay_is_fail_closed_and_endpoint_format_supports_ipv6() {
        let relay = RelayConfig::disabled();
        assert!(!relay.enabled);
        let mut enabled = relay;
        enabled.public_host = "relay.internal".to_string();
        assert_eq!(
            enabled.public_endpoint(41001),
            "tcp://relay.internal:41001"
        );
        enabled.public_host = "2001:db8::10".to_string();
        assert_eq!(enabled.public_endpoint(41001), "tcp://[2001:db8::10]:41001");
        assert!(parse_bool_env("__BINTIER_MISSING_TEST_FLAG__", false).is_ok());
    }

    #[test]
    fn metrics_token_rotation_requires_distinct_current_and_previous_tokens() {
        assert!(validate_metrics_token_rotation(None, None).is_ok());
        assert!(validate_metrics_token_rotation(Some("new"), None).is_ok());
        assert!(validate_metrics_token_rotation(Some("new"), Some("old")).is_ok());
        assert!(validate_metrics_token_rotation(None, Some("old")).is_err());
        assert!(validate_metrics_token_rotation(Some("same"), Some("same")).is_err());
    }

    #[test]
    fn non_loopback_listen_rejects_default_or_short_internal_token() {
        assert!(validate_runtime_security("127.0.0.1:18080", "dev-internal-token").is_ok());
        assert!(validate_runtime_security("[::1]:18080", "dev-internal-token").is_ok());
        assert!(validate_runtime_security("localhost:18080", "dev-internal-token").is_ok());
        assert!(validate_runtime_security("0.0.0.0:18080", "dev-internal-token").is_err());
        assert!(validate_runtime_security("0.0.0.0:18080", "short-token").is_err());
        assert!(validate_runtime_security(
            "0.0.0.0:18080",
            "0123456789abcdef-strong-token"
        )
        .is_ok());
        assert!(validate_runtime_security("127.0.0.1:18080", "   ").is_err());
    }

    #[test]
    fn cors_origins_are_exact_and_normalized() {
        assert!(parse_cors_origins("").unwrap().is_empty());
        assert_eq!(
            parse_cors_origins("https://admin.example.com/, http://127.0.0.1:5173")
                .unwrap(),
            vec![
                "https://admin.example.com".to_string(),
                "http://127.0.0.1:5173".to_string()
            ]
        );
        for bad in [
            "*",
            "https://*.example.com",
            "https://admin.example.com/path",
            "https://admin.example.com/?x=1",
            "https://user:pass@admin.example.com",
            "ftp://admin.example.com",
            "not-an-origin",
        ] {
            assert!(parse_cors_origins(bad).is_err(), "{bad}");
        }
    }
}
