//! EasyTier 服务器节点内核版本验证。
//!
//! 使用受控的 EasyTier 2.7.1 探针以随机网络和标准加密模式连接目标节点，
//! 通过本机 RPC 读取对端上报的版本。只有完成连接且版本精确为 2.7.1 才通过。
//! 任何错误文案都不包含节点接入端点、随机网络密钥或探针内部地址。

use std::future::Future;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout, Instant};

pub const REQUIRED_EASYTIER_VERSION: &str = "2.7.1";
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const CLI_TIMEOUT: Duration = Duration::from_millis(1500);
const POLL_INTERVAL: Duration = Duration::from_millis(200);
const MAX_CONCURRENT_PROBES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedServerNode {
    pub kernel_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NodeVerifyError {
    #[error("{0}")]
    Rejected(String),
    #[error("{0}")]
    Unavailable(String),
}

pub type VerifyFuture<'a> =
    Pin<Box<dyn Future<Output = Result<VerifiedServerNode, NodeVerifyError>> + Send + 'a>>;

pub trait ServerNodeVerifier: Send + Sync {
    fn verify<'a>(&'a self, endpoint: &'a str) -> VerifyFuture<'a>;
}

#[derive(Debug, Clone)]
struct ToolPaths {
    core: PathBuf,
    cli: PathBuf,
}

pub struct ProcessServerNodeVerifier {
    configured_bin_dir: Option<PathBuf>,
    tools: Mutex<Option<ToolPaths>>,
    gate: Semaphore,
}

impl ProcessServerNodeVerifier {
    pub fn from_env() -> Self {
        let configured_bin_dir = std::env::var("BINTIER_EASYTIER_BIN_DIR")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        Self::new(configured_bin_dir)
    }

    pub fn new(configured_bin_dir: Option<PathBuf>) -> Self {
        Self {
            configured_bin_dir,
            tools: Mutex::new(None),
            gate: Semaphore::new(MAX_CONCURRENT_PROBES),
        }
    }

    async fn verify_inner(&self, endpoint: &str) -> Result<VerifiedServerNode, NodeVerifyError> {
        let endpoint = validate_probe_endpoint(endpoint)?;
        let _permit = self
            .gate
            .acquire()
            .await
            .map_err(|_| NodeVerifyError::Unavailable(verifier_unavailable_message()))?;
        let tools = self.tools().await?;
        probe_node(&tools, endpoint).await
    }

    async fn tools(&self) -> Result<ToolPaths, NodeVerifyError> {
        if let Some(paths) = self
            .tools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            return Ok(paths);
        }
        let paths = discover_tools(self.configured_bin_dir.as_deref())
            .ok_or_else(|| NodeVerifyError::Unavailable(verifier_unavailable_message()))?;
        let core_version = binary_version(&paths.core).await?;
        if core_version.as_deref() != Some(REQUIRED_EASYTIER_VERSION) {
            return Err(NodeVerifyError::Unavailable(verifier_unavailable_message()));
        }
        let cli_version = binary_version(&paths.cli).await?;
        if cli_version.as_deref() != Some(REQUIRED_EASYTIER_VERSION) {
            return Err(NodeVerifyError::Unavailable(verifier_unavailable_message()));
        }
        *self
            .tools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(paths.clone());
        Ok(paths)
    }
}

impl ServerNodeVerifier for ProcessServerNodeVerifier {
    fn verify<'a>(&'a self, endpoint: &'a str) -> VerifyFuture<'a> {
        Box::pin(async move { self.verify_inner(endpoint).await })
    }
}

fn verifier_unavailable_message() -> String {
    "EasyTier 2.7.1 节点版本验证组件暂不可用，请联系管理员检查验证组件配置".to_string()
}

fn validate_probe_endpoint(raw: &str) -> Result<&str, NodeVerifyError> {
    let endpoint = raw.trim();
    let invalid = NodeVerifyError::Rejected(
        "EasyTier 服务器节点接入端点格式不合法，必须形如 tcp://host:11010 或 udp://host:11010"
            .to_string(),
    );
    if endpoint.is_empty()
        || endpoint.len() > 512
        || endpoint
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(invalid);
    }
    let Some((scheme, rest)) = endpoint.split_once("://") else {
        return Err(invalid);
    };
    if scheme.is_empty()
        || rest.is_empty()
        || !scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
    {
        return Err(invalid);
    }
    Ok(endpoint)
}

fn executable_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn discover_tools(configured_dir: Option<&Path>) -> Option<ToolPaths> {
    let core_name = executable_name("easytier-core");
    let cli_name = executable_name("easytier-cli");
    let from_dir = |directory: &Path| -> Option<ToolPaths> {
        let core = directory.join(&core_name);
        let cli = directory.join(&cli_name);
        (core.is_file() && cli.is_file()).then_some(ToolPaths { core, cli })
    };
    if let Some(directory) = configured_dir {
        return from_dir(directory);
    }

    let vendor_suffixes = [
        "vendor/easytier-2.7.1-win64/easytier-windows-x86_64",
        "vendor/easytier-2.7.1-win64",
        "vendor/easytier-2.7.1-linux-x86_64/easytier-linux-x86_64",
        "vendor/easytier-2.7.1-linux-x86_64",
        "vendor/easytier-2.7.1-macos-arm64/easytier-macos-arm64",
        "vendor/easytier-2.7.1-macos-arm64",
    ];
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        for ancestor in executable.ancestors().skip(1).take(8) {
            for suffix in vendor_suffixes {
                candidates.push(ancestor.join(suffix));
            }
        }
    }
    if let Ok(current) = std::env::current_dir() {
        for ancestor in current.ancestors().take(5) {
            for suffix in vendor_suffixes {
                candidates.push(ancestor.join(suffix));
            }
        }
    }
    candidates
        .into_iter()
        .find_map(|directory| from_dir(&directory))
}

async fn binary_version(path: &Path) -> Result<Option<String>, NodeVerifyError> {
    let mut command = Command::new(path);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    hide_window(&mut command);
    let output = timeout(Duration::from_secs(2), command.output())
        .await
        .map_err(|_| NodeVerifyError::Unavailable(verifier_unavailable_message()))?
        .map_err(|_| NodeVerifyError::Unavailable(verifier_unavailable_message()))?;
    if !output.status.success() {
        return Err(NodeVerifyError::Unavailable(verifier_unavailable_message()));
    }
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(parse_tool_version(&text))
}

fn free_loopback_port() -> Result<u16, NodeVerifyError> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|_| NodeVerifyError::Unavailable(verifier_unavailable_message()))?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(|_| NodeVerifyError::Unavailable(verifier_unavailable_message()))
}

async fn probe_node(
    tools: &ToolPaths,
    endpoint: &str,
) -> Result<VerifiedServerNode, NodeVerifyError> {
    let rpc_port = free_loopback_port()?;
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let network_name = format!("bintier-verify-{}", &suffix[..12]);
    let network_secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let hostname = format!("bintier-verifier-{}", &suffix[..8]);
    let machine_id = uuid::Uuid::new_v4().to_string();
    let rpc_address = format!("127.0.0.1:{rpc_port}");

    let mut command = Command::new(&tools.core);
    command
        .arg("--network-name")
        .arg(&network_name)
        .arg("--network-secret")
        .arg(&network_secret)
        .arg("--hostname")
        .arg(&hostname)
        .arg("--peers")
        .arg(endpoint)
        .arg("--no-tun")
        .arg("true")
        .arg("--no-listener")
        .arg("--bind-device")
        .arg("false")
        .arg("--secure-mode")
        .arg("false")
        .arg("--disable-upnp")
        .arg("true")
        .arg("--stun-servers")
        .arg("")
        .arg("--rpc-portal")
        .arg(&rpc_address)
        .arg("--rpc-portal-whitelist")
        .arg("127.0.0.1/32")
        .arg("--console-log-level")
        .arg("error")
        .arg("--machine-id")
        .arg(&machine_id)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    hide_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|_| NodeVerifyError::Unavailable(verifier_unavailable_message()))?;

    let deadline = Instant::now() + PROBE_TIMEOUT;
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(_)) => break Err(handshake_failed()),
            Ok(None) => {}
            Err(_) => break Err(handshake_failed()),
        }
        if Instant::now() >= deadline {
            break Err(handshake_failed());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        match query_peer_report(&tools.cli, &rpc_address, remaining.min(CLI_TIMEOUT)).await {
            Ok(PeerReport::NoPeer) => {}
            Ok(PeerReport::Version(version)) if version == REQUIRED_EASYTIER_VERSION => {
                break Ok(VerifiedServerNode {
                    kernel_version: version,
                });
            }
            Ok(PeerReport::Version(version)) => {
                break Err(NodeVerifyError::Rejected(format!(
                    "目标服务器节点的 EasyTier 内核版本为 {version}，仅允许接入 EasyTier 2.7.1"
                )));
            }
            Ok(PeerReport::InvalidVersion) => {
                break Err(NodeVerifyError::Rejected(
                    "目标服务器节点返回了无法识别的 EasyTier 内核版本，仅允许接入 EasyTier 2.7.1"
                        .to_string(),
                ));
            }
            Err(_) => {}
        }
        let now = Instant::now();
        if now >= deadline {
            break Err(handshake_failed());
        }
        sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(now))).await;
    };

    let _ = child.kill().await;
    let _ = child.wait().await;
    outcome
}

fn handshake_failed() -> NodeVerifyError {
    NodeVerifyError::Rejected(
        "无法与目标服务器节点建立 EasyTier 2.7.1 标准加密连接，请确认该节点运行 EasyTier 2.7.1 且网络模式兼容"
            .to_string(),
    )
}

async fn query_peer_report(
    cli: &Path,
    rpc_address: &str,
    wait: Duration,
) -> Result<PeerReport, NodeVerifyError> {
    let mut command = Command::new(cli);
    command
        .arg("--rpc-portal")
        .arg(rpc_address)
        .arg("--output")
        .arg("json")
        .arg("peer")
        .arg("list")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    hide_window(&mut command);
    let output = timeout(wait, command.output())
        .await
        .map_err(|_| NodeVerifyError::Rejected("peer query timed out".to_string()))?
        .map_err(|_| NodeVerifyError::Unavailable(verifier_unavailable_message()))?;
    if !output.status.success() {
        return Ok(PeerReport::NoPeer);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_peer_report(&text))
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.as_std_mut().creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PeerReport {
    NoPeer,
    Version(String),
    InvalidVersion,
}

fn parse_peer_report(raw: &str) -> PeerReport {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return PeerReport::NoPeer;
    };
    let Some(peers) = value.as_array() else {
        return PeerReport::NoPeer;
    };
    for peer in peers {
        let is_local = peer
            .get("cost")
            .and_then(Value::as_str)
            .map(|cost| cost.eq_ignore_ascii_case("local"))
            .unwrap_or(false);
        if is_local {
            continue;
        }
        let Some(version) = peer.get("version").and_then(Value::as_str) else {
            continue;
        };
        if version.trim().is_empty() || version.trim().eq_ignore_ascii_case("unknown") {
            continue;
        }
        return match normalize_reported_version(version) {
            Some(normalized) => PeerReport::Version(normalized),
            None => PeerReport::InvalidVersion,
        };
    }
    PeerReport::NoPeer
}

fn parse_tool_version(text: &str) -> Option<String> {
    text.split_whitespace().find_map(normalize_reported_version)
}

fn normalize_reported_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let without_prefix = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (base, suffix) = match without_prefix.find(['-', '+']) {
        Some(index) => (&without_prefix[..index], Some(&without_prefix[index + 1..])),
        None => (without_prefix, None),
    };
    if let Some(suffix) = suffix {
        if suffix.is_empty()
            || !suffix.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '+' | '_')
            })
        {
            return None;
        }
    }
    if base.is_empty() {
        return None;
    }
    let parts: Vec<&str> = base.split('.').collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let major = parts[0].parse::<u32>().ok()?;
    let minor = parts[1].parse::<u32>().ok()?;
    let patch = parts[2].parse::<u32>().ok()?;
    if parts.len() == 4 && parts[3].parse::<u32>().ok()? != 0 {
        return None;
    }
    Some(format!("{major}.{minor}.{patch}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_exact_271_and_normalizes_build_suffix() {
        for raw in [
            "2.7.1",
            "2.7.1-0d9c52b1-20261115",
            "v2.7.1",
            "2.7.1+build.7",
            "2.7.1.0",
        ] {
            assert_eq!(
                normalize_reported_version(raw).as_deref(),
                Some("2.7.1"),
                "{raw}"
            );
        }
    }

    #[test]
    fn rejects_other_versions_and_malformed_values() {
        assert_eq!(
            normalize_reported_version("2.6.4-8428a89d").as_deref(),
            Some("2.6.4")
        );
        for raw in [
            "",
            "2.7",
            "2.7.1.1",
            "2.7.1oops",
            "2.7.1-tcp://example.invalid:11010",
            "not-a-version",
        ] {
            assert!(normalize_reported_version(raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn parses_peer_list_and_ignores_local_entry() {
        let fixture = r#"[
            {"hostname":"probe","cost":"Local","version":"2.7.1-0d9c52b1-20261115"},
            {"hostname":"server","cost":"p2p","version":"2.7.1-0d9c52b1-20261115"}
        ]"#;
        assert_eq!(
            parse_peer_report(fixture),
            PeerReport::Version("2.7.1".to_string())
        );
        let old = r#"[{"hostname":"server","cost":"p2p","version":"2.6.4-8428a89d"}]"#;
        assert_eq!(
            parse_peer_report(old),
            PeerReport::Version("2.6.4".to_string())
        );
        let empty = r#"[{"hostname":"probe","cost":"Local","version":"2.7.1"}]"#;
        assert_eq!(parse_peer_report(empty), PeerReport::NoPeer);
    }

    #[test]
    fn reports_invalid_peer_version_without_echoing_raw_value() {
        let fixture =
            r#"[{"hostname":"server","cost":"p2p","version":"2.7.1-tcp://secret.invalid:1234"}]"#;
        assert_eq!(parse_peer_report(fixture), PeerReport::InvalidVersion);
        assert_eq!(
            parse_tool_version("easytier-core 2.7.1-0d9c52b1-20261115").as_deref(),
            Some("2.7.1")
        );
    }

    #[test]
    fn waits_for_transient_unknown_peer_version() {
        let unknown = r#"[{"hostname":"server","cost":"p2p","version":"unknown"}]"#;
        assert_eq!(parse_peer_report(unknown), PeerReport::NoPeer);
        let empty = r#"[{"hostname":"server","cost":"p2p","version":""}]"#;
        assert_eq!(parse_peer_report(empty), PeerReport::NoPeer);
        let synced = r#"[
            {"hostname":"server","cost":"p2p","version":"unknown"},
            {"hostname":"server-2","cost":"p2p","version":"2.7.1-0d9c52b1-20261115"}
        ]"#;
        assert_eq!(
            parse_peer_report(synced),
            PeerReport::Version("2.7.1".to_string())
        );
    }

    #[tokio::test]
    #[ignore = "需要本地 vendor EasyTier 2.7.1 二进制并启动回环服务端"]
    async fn real_probe_accepts_271_standard_server() {
        let tools = discover_tools(None).expect("需要本地 EasyTier 2.7.1 二进制");
        let listener_port = free_loopback_port().unwrap();
        let rpc_port = free_loopback_port().unwrap();
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let endpoint = format!("tcp://127.0.0.1:{listener_port}");
        let mut server = Command::new(&tools.core);
        server
            .arg("--network-name")
            .arg(format!("verify-server-{}", &suffix[..8]))
            .arg("--network-secret")
            .arg(format!("verify-secret-{}", &suffix[..12]))
            .arg("--hostname")
            .arg("verify-server")
            .arg("--no-tun")
            .arg("true")
            .arg("--bind-device")
            .arg("false")
            .arg("--secure-mode")
            .arg("false")
            .arg("--listeners")
            .arg(&endpoint)
            .arg("--rpc-portal")
            .arg(format!("127.0.0.1:{rpc_port}"))
            .arg("--rpc-portal-whitelist")
            .arg("127.0.0.1/32")
            .arg("--console-log-level")
            .arg("error")
            .arg("--machine-id")
            .arg(uuid::Uuid::new_v4().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        hide_window(&mut server);
        let mut child = server.spawn().expect("启动 2.7.1 服务端");
        sleep(Duration::from_millis(700)).await;

        let verifier = ProcessServerNodeVerifier::new(None);
        let result = verifier.verify(&endpoint).await;

        let _ = child.kill().await;
        let _ = child.wait().await;
        assert_eq!(
            result.unwrap(),
            VerifiedServerNode {
                kernel_version: "2.7.1".to_string()
            }
        );
    }

    #[tokio::test]
    #[ignore = "需要本地 vendor EasyTier 2.7.1 二进制并启动带 Noise 标志的回环服务端"]
    async fn real_probe_accepts_271_server_with_noise_flag() {
        let tools = discover_tools(None).expect("需要本地 EasyTier 2.7.1 二进制");
        let listener_port = free_loopback_port().unwrap();
        let rpc_port = free_loopback_port().unwrap();
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let endpoint = format!("tcp://127.0.0.1:{listener_port}");
        let mut server = Command::new(&tools.core);
        server
            .arg("--network-name")
            .arg(format!("verify-plain-{}", &suffix[..8]))
            .arg("--network-secret")
            .arg(format!("verify-secret-{}", &suffix[..12]))
            .arg("--hostname")
            .arg("verify-plain-server")
            .arg("--no-tun")
            .arg("true")
            .arg("--bind-device")
            .arg("false")
            .arg("--secure-mode")
            .arg("true")
            .arg("--listeners")
            .arg(&endpoint)
            .arg("--rpc-portal")
            .arg(format!("127.0.0.1:{rpc_port}"))
            .arg("--rpc-portal-whitelist")
            .arg("127.0.0.1/32")
            .arg("--console-log-level")
            .arg("error")
            .arg("--machine-id")
            .arg(uuid::Uuid::new_v4().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        hide_window(&mut server);
        let mut child = server.spawn().expect("启动启用 Noise 的 2.7.1 服务端");
        sleep(Duration::from_millis(700)).await;

        let verifier = ProcessServerNodeVerifier::new(None);
        let result = verifier.verify(&endpoint).await;

        let _ = child.kill().await;
        let _ = child.wait().await;
        assert_eq!(
            result.unwrap(),
            VerifiedServerNode {
                kernel_version: "2.7.1".to_string()
            }
        );
    }

    #[tokio::test]
    #[ignore = "需要设置 BINTIER_VERIFY_TEST_ENDPOINT 指向真实旧版本节点"]
    async fn real_probe_rejects_legacy_node_without_echoing_endpoint() {
        let endpoint = std::env::var("BINTIER_VERIFY_TEST_ENDPOINT")
            .expect("需要设置 BINTIER_VERIFY_TEST_ENDPOINT");
        let verifier = ProcessServerNodeVerifier::new(None);
        let error = verifier.verify(&endpoint).await.unwrap_err();
        assert!(matches!(error, NodeVerifyError::Rejected(_)), "{error}");
        assert!(!error.to_string().contains(&endpoint));
    }
}
