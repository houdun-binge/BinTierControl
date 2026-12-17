//! 编译期绑定的中心服务访问地址与设备身份。
//!
//! 中心服务地址由 `build.rs` 从 `BINTIER_CENTER_SERVER` 注入，**运行时不可改**：
//! - `CENTER_SERVER` 是中心的 HTTP API 入口（注册 / 登录 / 领取组网入口）；
//! - config-server 隧道地址由中心在登录成功后下发，客户端不落盘、不展示；
//! - `CenterIdentity` 只保存本机 machine_id、最近登录账号与会话令牌引用，
//!   **不保存任何服务器地址**。
//!
//! 组网前置条件：客户端必须先在中心注册/登录，`session_ref` 存在且会话有效，
//! 才允许拉起 `--config-server` 内核。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, Result};
use crate::paths::BinPaths;
use crate::secrets::SecretRef;
use crate::store::atomic_write;

/// 构建时写入的中心 API 地址（`http[s]://host[:port]`）。
///
/// 由 `build.rs` 校验后注入；没设置 `BINTIER_CENTER_SERVER` 时根本编译不过。
pub const CENTER_SERVER: &str = env!("BINTIER_CENTER_SERVER");

/// 中心模式要求的内核版本；与客户端唯一支持的版本保持一致。
pub const CENTER_KERNEL_VERSION: &str = crate::REQUIRED_KERNEL_VERSION;

/// 本构建只允许通过中心组网。
pub const CENTER_ONLY: bool = true;

pub const CENTER_SCHEMA_VERSION: u32 = 1;

/// 上次组网失败原因：TUN 内核未能启动（未授权或虚拟网卡异常）。
pub const FAULT_NEEDS_ADMIN: &str = "needs_admin";

/// 中心 API 入口。只包含协议、主机与可选端口，不含路径与令牌。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CenterApi {
    scheme: String,
    authority: String,
}

impl CenterApi {
    /// 解析 `http://host[:port]` / `https://host[:port]`。
    ///
    /// 不接受路径、查询、片段或 `user@host`：API 路径由客户端固定拼接。
    pub fn parse(input: &str) -> std::result::Result<Self, String> {
        let s = input.trim();
        if s.is_empty() {
            return Err("不能为空".into());
        }
        if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("不能包含空白或控制字符".into());
        }

        let Some((scheme, rest)) = s.split_once("://") else {
            return Err("缺少协议前缀（应为 http:// 或 https://）".into());
        };
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https") {
            return Err(format!(
                "不支持的协议 `{scheme}`（中心 API 只允许 http / https）"
            ));
        }
        if rest.contains(['?', '#']) {
            return Err("不能带查询参数或片段".into());
        }

        let authority = match rest.split_once('/') {
            Some((authority, path)) => {
                if !path.trim_matches('/').is_empty() {
                    return Err("不能带路径（API 路径由客户端固定拼接）".into());
                }
                authority
            }
            None => rest,
        }
        .trim();

        if authority.is_empty() {
            return Err("缺少 host".into());
        }
        if authority.contains('@') {
            return Err("不能包含用户信息（不支持 user@host）".into());
        }
        check_authority(authority)?;

        Ok(Self {
            scheme,
            authority: authority.to_string(),
        })
    }

    /// 不含路径的基地址，例如 `http://127.0.0.1:18080`。
    pub fn base_url(&self) -> String {
        format!("{}://{}", self.scheme, self.authority)
    }

    /// 拼接 API 路径。`path` 可以带或不带前导 `/`。
    pub fn api_url(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.base_url(),
            path.trim_start_matches('/')
        )
    }
}

/// 校验 `host[:port]`。端口可省略（http 默认 80、https 默认 443）。
fn check_authority(authority: &str) -> std::result::Result<(), String> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((host, after)) = rest.split_once(']') else {
            return Err("IPv6 地址缺少 `]`".into());
        };
        if host.is_empty() {
            return Err("IPv6 地址不能为空".into());
        }
        if !after.is_empty() {
            let Some(port) = after.strip_prefix(':') else {
                return Err("IPv6 地址端口前必须有 `:`".into());
            };
            check_port(port)?;
        }
        return Ok(());
    }

    match authority.rsplit_once(':') {
        Some((host, port)) => {
            if host.contains(':') {
                return Err("IPv6 地址请用 [..] 包起来".into());
            }
            if host.is_empty() {
                return Err("缺少主机名".into());
            }
            check_port(port)
        }
        None => {
            if authority.is_empty() {
                return Err("缺少主机名".into());
            }
            Ok(())
        }
    }
}

fn check_port(raw: &str) -> std::result::Result<(), String> {
    if raw.is_empty() {
        return Err("端口不能为空".into());
    }
    if !raw.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("端口 `{raw}` 不是数字"));
    }
    let port: u16 = raw
        .parse()
        .map_err(|_| format!("端口 `{raw}` 超出 1..=65535"))?;
    if port == 0 {
        return Err("端口必须大于 0".into());
    }
    Ok(())
}

/// 当前构建绑定的中心 API。
///
/// 构建脚本已校验过常量；这里失败只可能是源码被改坏，属于开发者错误。
pub fn api() -> CenterApi {
    CenterApi::parse(CENTER_SERVER).expect("BINTIER_CENTER_SERVER 应已由 build.rs 校验")
}

/// 拼出中心 API 的完整地址。
pub fn api_url(path: &str) -> String {
    api().api_url(path)
}

/// 校验中心登录后下发的 config-server 入口。
///
/// 必须是 `udp://host:port` / `tcp://` / `ws://` / `wss://`，不能带账号令牌
/// （令牌由客户端用当前登录账号拼接），不能带查询参数。
pub fn validate_config_server(input: &str) -> std::result::Result<String, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err("中心未下发组网入口".into());
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("组网入口包含空白或控制字符".into());
    }

    let Some((scheme, rest)) = s.split_once("://") else {
        return Err("组网入口缺少协议前缀".into());
    };
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "udp" | "tcp" | "ws" | "wss") {
        return Err(format!("不支持的组网协议 `{scheme}`"));
    }
    if rest.contains(['?', '#', '@']) {
        return Err("组网入口不能带查询参数、片段或用户信息".into());
    }

    let authority = match rest.split_once('/') {
        Some((authority, path)) => {
            if !path.trim_matches('/').is_empty() {
                return Err("组网入口不能带路径（账号令牌由客户端附加）".into());
            }
            authority
        }
        None => rest,
    }
    .trim();

    if authority.is_empty() {
        return Err("组网入口缺少 host:port".into());
    }
    check_authority(authority)?;
    if !authority_has_port(authority) {
        return Err("组网入口必须带端口".into());
    }

    Ok(format!("{scheme}://{authority}"))
}

/// config-server 入口必须显式带端口（UDP/TCP 没有默认端口语义）。
fn authority_has_port(authority: &str) -> bool {
    if authority.starts_with('[') {
        authority
            .split_once(']')
            .map(|(_, after)| after.starts_with(':'))
            .unwrap_or(false)
    } else {
        authority.rsplit_once(':').is_some()
    }
}

/// 把账号拼到 config-server 入口尾部（RFC 3986 百分号编码）。
pub fn config_server_url(config_server: &str, username: &str) -> std::result::Result<String, String> {
    let base = validate_config_server(config_server)?;
    let username = username.trim();
    if username.is_empty() {
        return Err("中心账号不能为空".into());
    }
    Ok(format!("{base}/{}", encode_component(username)))
}

fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 设备身份与会话
// ---------------------------------------------------------------------------

fn default_schema_version() -> u32 {
    CENTER_SCHEMA_VERSION
}

fn is_zero<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// `center.bin.toml`：只存设备、账号与会话令牌引用，**不存任何服务器地址**。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterIdentity {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// 每台设备持久化的 UUID；中心用它识别「同一台机器」。
    pub machine_id: String,
    /// 最近一次登录成功的中心账号（用于界面回填）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// 中心登录会话令牌的密钥引用（DPAPI）；`None` = 未登录。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_ref: Option<String>,
    /// 是否按用户选择在系统密钥存储中保留会话令牌以供下次启动自动登录。
    #[serde(default, skip_serializing_if = "is_false")]
    pub remember_login: bool,
    /// 中心会话的内核 pid / RPC 端口；`0` 表示没有在跑。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub runtime_pid: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub runtime_rpc_port: u16,
    /// 上一次中心组网失败的故障码（如 `needs_admin`）。
    ///
    /// 由内核健康检查写入：TUN 适配器创建失败时，客户端会停掉不断重试的内核，
    /// 把原因留在这里，界面据此提示按需授权并重新连接。下次登录/连接时清除。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<String>,
}

impl CenterIdentity {
    pub fn new() -> Self {
        Self {
            schema_version: CENTER_SCHEMA_VERSION,
            machine_id: uuid::Uuid::new_v4().to_string(),
            username: None,
            session_ref: None,
            remember_login: false,
            runtime_pid: 0,
            runtime_rpc_port: 0,
            fault: None,
        }
    }

    /// 是否因 TUN 内核未能启动（未授权或虚拟网卡异常）而上一次组网失败。
    pub fn needs_admin(&self) -> bool {
        self.fault.as_deref() == Some(FAULT_NEEDS_ADMIN)
    }

    pub fn logged_in(&self) -> bool {
        self.session_ref.is_some()
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema_version != CENTER_SCHEMA_VERSION {
            return Err(ConfigError::UnsupportedSchema {
                found: self.schema_version,
                expected: CENTER_SCHEMA_VERSION,
            });
        }
        uuid::Uuid::parse_str(self.machine_id.trim())
            .map_err(|_| ConfigError::validation("center.machine_id", "must be a UUID"))?;
        if let Some(username) = self.username.as_deref() {
            validate_username(username)?;
        }
        if let Some(reference) = self.session_ref.as_deref() {
            SecretRef::parse(reference).map_err(|_| {
                ConfigError::validation(
                    "center.session_ref",
                    "must look like `dpapi:<key>` or `plain:<key>`",
                )
            })?;
        }
        Ok(())
    }
}

impl Default for CenterIdentity {
    fn default() -> Self {
        Self::new()
    }
}

/// 中心账号校验。允许中文/邮箱等，只拦控制字符与超长。
pub fn validate_username(username: &str) -> Result<()> {
    let trimmed = username.trim();
    let len = trimmed.chars().count();
    if len == 0 || len > 128 {
        return Err(ConfigError::validation(
            "center.username",
            "length must be 1..=128 chars",
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(ConfigError::validation(
            "center.username",
            "must not contain control characters",
        ));
    }
    Ok(())
}

/// `center.bin.toml` 的读写。
pub struct CenterStore {
    path: PathBuf,
}

impl CenterStore {
    pub fn new(paths: &BinPaths) -> Self {
        Self {
            path: paths.center_file(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读取；文件不存在时生成并落盘一个新的 machine_id。
    pub fn load(&self) -> Result<CenterIdentity> {
        if !self.path.exists() {
            let identity = CenterIdentity::new();
            self.save(&identity)?;
            return Ok(identity);
        }
        let text = std::fs::read_to_string(&self.path)
            .map_err(|e| ConfigError::io(&self.path, e))?;
        let identity: CenterIdentity =
            toml::from_str(&text).map_err(|source| ConfigError::Parse {
                path: self.path.clone(),
                source,
            })?;
        identity.validate()?;
        Ok(identity)
    }

    pub fn save(&self, identity: &CenterIdentity) -> Result<()> {
        identity.validate()?;
        let body = toml::to_string_pretty(identity)?;
        atomic_write(&self.path, &body)
    }

    /// 记录登录成功：账号 + 会话令牌引用。
    pub fn set_session(
        &self,
        username: &str,
        session_ref: &str,
        remember_login: bool,
    ) -> Result<CenterIdentity> {
        validate_username(username)?;
        SecretRef::parse(session_ref).map_err(|_| {
            ConfigError::validation("center.session_ref", "must be a valid secret reference")
        })?;
        let mut identity = self.load()?;
        identity.username = Some(username.trim().to_string());
        identity.session_ref = Some(session_ref.to_string());
        identity.remember_login = remember_login;
        self.save(&identity)?;
        Ok(identity)
    }

    /// 清除登录会话，保留账号与 machine_id。
    pub fn clear_session(&self) -> Result<CenterIdentity> {
        let mut identity = self.load()?;
        identity.session_ref = None;
        identity.remember_login = false;
        self.save(&identity)?;
        Ok(identity)
    }

    pub fn set_runtime(&self, pid: u32, rpc_port: u16) -> Result<CenterIdentity> {
        let mut identity = self.load()?;
        identity.runtime_pid = pid;
        identity.runtime_rpc_port = rpc_port;
        self.save(&identity)?;
        Ok(identity)
    }

    pub fn clear_runtime(&self) -> Result<CenterIdentity> {
        let mut identity = self.load()?;
        identity.runtime_pid = 0;
        identity.runtime_rpc_port = 0;
        self.save(&identity)?;
        Ok(identity)
    }

    /// 记录上一次组网失败原因；`None` 表示清除。
    pub fn set_fault(&self, fault: Option<&str>) -> Result<CenterIdentity> {
        let mut identity = self.load()?;
        identity.fault = fault
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(str::to_string);
        self.save(&identity)?;
        Ok(identity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_api_is_valid() {
        let api = CenterApi::parse(CENTER_SERVER).expect("build.rs 注入的地址必须可解析");
        assert_eq!(api.base_url(), CENTER_SERVER);
    }

    #[test]
    fn accepts_http_api_origins() {
        assert_eq!(
            CenterApi::parse(" http://127.0.0.1:18080 ")
                .unwrap()
                .base_url(),
            "http://127.0.0.1:18080"
        );
        assert_eq!(
            CenterApi::parse("HTTPS://center.example.com")
                .unwrap()
                .base_url(),
            "https://center.example.com"
        );
        assert_eq!(
            CenterApi::parse("https://center.example.com:8443/")
                .unwrap()
                .base_url(),
            "https://center.example.com:8443"
        );
        assert_eq!(
            CenterApi::parse("https://center.example.com")
                .unwrap()
                .api_url("/api/session"),
            "https://center.example.com/api/session"
        );
    }

    #[test]
    fn rejects_paths_tokens_and_non_http() {
        assert!(CenterApi::parse("http://center:18080/api").is_err());
        assert!(CenterApi::parse("udp://center:22020").is_err());
        assert!(CenterApi::parse("center:18080").is_err());
        assert!(CenterApi::parse("http://center:0").is_err());
        assert!(CenterApi::parse("http://user@center:18080").is_err());
    }

    #[test]
    fn validates_config_server_endpoint() {
        assert_eq!(
            validate_config_server("udp://127.0.0.1:22020").unwrap(),
            "udp://127.0.0.1:22020"
        );
        assert_eq!(
            validate_config_server("wss://center.example.com:443/").unwrap(),
            "wss://center.example.com:443"
        );
        assert!(validate_config_server("udp://center:22020/bob").is_err());
        assert!(validate_config_server("udp://center").is_err());
        assert!(validate_config_server("http://center:22020").is_err());
        assert!(validate_config_server("udp://center:22020?x=1").is_err());
    }

    #[test]
    fn username_is_percent_encoded() {
        assert_eq!(
            config_server_url("udp://center:22020", "bob").unwrap(),
            "udp://center:22020/bob"
        );
        assert_eq!(
            config_server_url("udp://center:22020", "团队 / a@b").unwrap(),
            "udp://center:22020/%E5%9B%A2%E9%98%9F%20%2F%20a%40b"
        );
        assert!(config_server_url("udp://center:22020", "  ").is_err());
    }

    #[test]
    fn identity_roundtrip_session_and_no_server_address() {
        let base = std::env::temp_dir().join(format!("bintier-center-{}", uuid::Uuid::new_v4()));
        let paths = BinPaths::with_base(&base);
        let store = CenterStore::new(&paths);

        let first = store.load().unwrap();
        assert!(uuid::Uuid::parse_str(&first.machine_id).is_ok());
        assert!(!first.logged_in());
        assert!(store.path().exists());

        let again = store.load().unwrap();
        assert_eq!(first.machine_id, again.machine_id);

        let session = store
            .set_session(" bob ", "dpapi:center-session", true)
            .unwrap();
        assert!(session.logged_in());
        assert!(session.remember_login);
        assert_eq!(session.username.as_deref(), Some("bob"));

        let runtime = store.set_runtime(1234, 15890).unwrap();
        assert_eq!(runtime.runtime_pid, 1234);
        store.clear_runtime().unwrap();
        assert_eq!(store.load().unwrap().runtime_pid, 0);

        store.clear_session().unwrap();
        let out = store.load().unwrap();
        assert!(!out.logged_in());
        assert!(!out.remember_login);
        assert_eq!(out.username.as_deref(), Some("bob"), "账号保留供回填");

        let body = std::fs::read_to_string(store.path()).unwrap();
        assert!(!body.contains(CENTER_SERVER), "中心地址绝不能落盘：{body}");
        assert!(!body.contains("udp://"), "组网入口绝不能落盘：{body}");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn fault_flag_roundtrip_and_legacy_identity() {
        let base = std::env::temp_dir().join(format!("bintier-center-{}", uuid::Uuid::new_v4()));
        let paths = BinPaths::with_base(&base);
        let store = CenterStore::new(&paths);
        store.load().unwrap();
        assert!(!store.load().unwrap().needs_admin());

        store.set_fault(Some(FAULT_NEEDS_ADMIN)).unwrap();
        assert!(store.load().unwrap().needs_admin());
        store.set_fault(None).unwrap();
        assert!(!store.load().unwrap().needs_admin());

        // 旧版本文件没有 fault 字段，必须继续可读。
        let legacy = format!(
            "schema_version = 1\nmachine_id = \"{}\"\n",
            uuid::Uuid::new_v4()
        );
        std::fs::write(store.path(), legacy).unwrap();
        let identity = store.load().unwrap();
        assert!(identity.fault.is_none());
        assert!(!identity.needs_admin());

        let _ = std::fs::remove_dir_all(base);
    }
}
