//! 按需提权助手：在普通权限客户端内启动 TUN 内核，不重启整个应用。
//!
//! 子进程只接受一个随机管道名参数，不接收任意命令、可执行文件路径或中心地址。
//! 会话令牌经命名管道传输，助手自行向编译期中心领取入口并校验 EasyTier 2.7.1
//! 内核完整性；任何对外错误都映射为固定安全文案，不回显地址、令牌或设备标识。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use bin_config::center::{CenterStore, CENTER_KERNEL_VERSION};
use bin_config::time::now_iso8601;
use bin_config::BinPaths;
use bin_kernel::{KernelStore, KernelVersion};
use bin_platform::{
    helper_token_from_args, is_elevated, relaunch_elevated_with_args, NamedPipeClient,
    NamedPipeServer, PipeConnection, PlatformError, HELPER_ARG_PREFIX,
};
use bin_process::{CenterLaunch, LaunchPlan, LaunchSpec, LaunchedProcess, PortPair};
use bin_state::FaultCode;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::InstanceError;
use crate::manager::{classify_early_exit, log_stamp};

const PROTOCOL_VERSION: u32 = 1;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Serialize, Deserialize)]
struct AuthChallenge {
    version: u32,
    nonce: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct AuthProof {
    version: u32,
    proof: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct StartRequest {
    version: u32,
    token: String,
    rpc_port: u16,
}

#[derive(Debug, Serialize, Deserialize)]
struct HelperResponse {
    version: u32,
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    helper_pid: u32,
    #[serde(default)]
    core_pid: u32,
}

impl HelperResponse {
    fn error(message: &str) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            ok: false,
            error: Some(message.to_string()),
            helper_pid: std::process::id(),
            core_pid: 0,
        }
    }
}

#[derive(Debug)]
pub(crate) enum ElevatedLaunchError {
    Cancelled,
    Failed(String),
}

pub(crate) struct ElevatedSession {
    connection: PipeConnection,
    pub helper_pid: u32,
    pub core_pid: u32,
    pub rpc_port: u16,
}

impl ElevatedSession {
    pub(crate) fn is_alive(&self) -> bool {
        self.connection.is_alive()
    }
}

pub(crate) fn launch_elevated_session(
    session_token: &str,
    rpc_port: u16,
) -> std::result::Result<ElevatedSession, ElevatedLaunchError> {
    let pipe_token = Uuid::new_v4().simple().to_string();
    let server = NamedPipeServer::bind(&pipe_token)
        .map_err(|e| ElevatedLaunchError::Failed(safe_platform_error(&e)))?;
    let helper_arg = format!("{HELPER_ARG_PREFIX}{pipe_token}");
    match relaunch_elevated_with_args(&[helper_arg.as_str()]) {
        Ok(()) => {}
        Err(PlatformError::ElevationCancelled) => return Err(ElevatedLaunchError::Cancelled),
        Err(e) => return Err(ElevatedLaunchError::Failed(safe_platform_error(&e))),
    }
    let mut connection = server
        .accept(CONNECT_TIMEOUT)
        .map_err(|e| ElevatedLaunchError::Failed(safe_platform_error(&e)))?;
    // 先校验连接方确实持有命令行里的一次性随机口令，避免同机其他进程抢连管道。
    let nonce = Uuid::new_v4().simple().to_string();
    let challenge = AuthChallenge {
        version: PROTOCOL_VERSION,
        nonce: nonce.clone(),
    };
    let challenge_bytes = serde_json::to_vec(&challenge)
        .map_err(|_| ElevatedLaunchError::Failed("管理员组网通道初始化失败，请重试".into()))?;
    connection
        .write_frame(&challenge_bytes)
        .map_err(|e| ElevatedLaunchError::Failed(safe_platform_error(&e)))?;
    let proof_bytes = connection
        .read_frame(RESPONSE_TIMEOUT)
        .map_err(|e| ElevatedLaunchError::Failed(safe_platform_error(&e)))?;
    let proof: AuthProof = serde_json::from_slice(&proof_bytes)
        .map_err(|_| ElevatedLaunchError::Failed("管理员组网通道校验失败，请重试".into()))?;
    if proof.version != PROTOCOL_VERSION || !verify_proof(&nonce, &pipe_token, &proof.proof) {
        return Err(ElevatedLaunchError::Failed(
            "管理员组网通道校验失败，请重试".into(),
        ));
    }
    let request = StartRequest {
        version: PROTOCOL_VERSION,
        token: session_token.to_string(),
        rpc_port,
    };
    let request_bytes = serde_json::to_vec(&request)
        .map_err(|_| ElevatedLaunchError::Failed("组网授权请求无法编码".into()))?;
    connection
        .write_frame(&request_bytes)
        .map_err(|e| ElevatedLaunchError::Failed(safe_platform_error(&e)))?;
    let response_bytes = connection
        .read_frame(RESPONSE_TIMEOUT)
        .map_err(|e| ElevatedLaunchError::Failed(safe_platform_error(&e)))?;
    let response: HelperResponse = serde_json::from_slice(&response_bytes)
        .map_err(|_| ElevatedLaunchError::Failed("管理员组网内核返回了异常响应".into()))?;
    if response.version != PROTOCOL_VERSION || !response.ok {
        return Err(ElevatedLaunchError::Failed(
            response
                .error
                .unwrap_or_else(|| "管理员组网内核启动失败，请稍后重试".into()),
        ));
    }
    if response.helper_pid == 0 || response.core_pid == 0 {
        return Err(ElevatedLaunchError::Failed(
            "管理员组网内核未返回有效运行状态".into(),
        ));
    }
    Ok(ElevatedSession {
        connection,
        helper_pid: response.helper_pid,
        core_pid: response.core_pid,
        rpc_port,
    })
}

/// 桌面端在初始化 Tauri 之前调用。命中助手参数时完整处理助手生命周期并返回退出码。
pub fn run_elevated_helper_if_requested() -> Option<i32> {
    let token = helper_token_from_args(std::env::args().skip(1))?;
    let code = match run_helper(&token) {
        Ok(()) => 0,
        Err(_) => 1,
    };
    Some(code)
}

fn run_helper(token: &str) -> std::result::Result<(), String> {
    let mut connection = NamedPipeClient::connect(token, Duration::from_secs(10))
        .map_err(|_| "无法连接客户端授权通道".to_string())?;
    let challenge_raw = connection
        .read_frame(Duration::from_secs(10))
        .map_err(|_| "无法读取授权通道校验信息".to_string())?;
    let challenge: AuthChallenge = serde_json::from_slice(&challenge_raw)
        .map_err(|_| "授权通道校验信息格式无效".to_string())?;
    if challenge.version != PROTOCOL_VERSION
        || challenge.nonce.is_empty()
        || challenge.nonce.len() > 128
    {
        return Err("invalid auth challenge".into());
    }
    let proof = AuthProof {
        version: PROTOCOL_VERSION,
        proof: expected_proof(&challenge.nonce, token),
    };
    let proof_bytes =
        serde_json::to_vec(&proof).map_err(|_| "授权通道校验响应无法编码".to_string())?;
    connection
        .write_frame(&proof_bytes)
        .map_err(|_| "无法返回授权通道校验响应".to_string())?;
    let raw = connection
        .read_frame(Duration::from_secs(10))
        .map_err(|_| "无法读取组网授权请求".to_string())?;
    let request: StartRequest = match serde_json::from_slice(&raw) {
        Ok(req) => req,
        Err(_) => {
            let _ = send_response(&mut connection, &HelperResponse::error("组网授权请求格式无效"));
            return Err("invalid request".into());
        }
    };
    if request.version != PROTOCOL_VERSION
        || request.rpc_port == 0
        || request.token.is_empty()
        || request.token.len() > 4096
        || request.token.chars().any(char::is_control)
    {
        let _ = send_response(&mut connection, &HelperResponse::error("组网授权请求无效"));
        return Err("invalid request".into());
    }
    if !is_elevated() {
        let _ = send_response(
            &mut connection,
            &HelperResponse::error("未取得管理员权限，无法启动 TUN 虚拟网卡"),
        );
        return Err("not elevated".into());
    }

    match launch_helper_core(&request) {
        Ok((mut proc, response)) => {
            send_response(&mut connection, &response)?;
            monitor_helper(connection, &mut proc);
            Ok(())
        }
        Err(message) => {
            let _ = send_response(&mut connection, &HelperResponse::error(&message));
            Err(message)
        }
    }
}

fn send_response(
    connection: &mut PipeConnection,
    response: &HelperResponse,
) -> std::result::Result<(), String> {
    let bytes = serde_json::to_vec(response).map_err(|_| "组网授权响应无法编码".to_string())?;
    connection
        .write_frame(&bytes)
        .map_err(|_| "无法返回组网授权结果".to_string())
}

fn monitor_helper(mut connection: PipeConnection, proc: &mut LaunchedProcess) {
    let closed = Arc::new(AtomicBool::new(false));
    let closed_by_reader = Arc::clone(&closed);
    thread::spawn(move || {
        let _ = connection.read_frame_blocking();
        closed_by_reader.store(true, Ordering::SeqCst);
    });
    loop {
        if closed.load(Ordering::SeqCst) || proc.try_wait().is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if closed.load(Ordering::SeqCst) {
        // 父进程断开后必须在内核回收时限内退出：短宽限后立即强杀。
        let _ = proc.stop(400);
    }
}

fn launch_helper_core(
    request: &StartRequest,
) -> std::result::Result<(LaunchedProcess, HelperResponse), String> {
    let paths = BinPaths::resolve().map_err(|_| "无法定位客户端运行目录".to_string())?;
    let identity = CenterStore::new(&paths)
        .load()
        .map_err(|_| "无法读取设备身份".to_string())?;
    let info = match crate::center_api::center_info(&request.token) {
        Ok(info) => info,
        Err(e) if e.is_unauthorized() => {
            return Err("中心登录会话已失效，请重新登录后再试".into());
        }
        Err(_) => return Err("中心服务暂时不可用，请稍后重试".into()),
    };
    let username = info.username.trim().to_string();
    bin_config::center::validate_username(&username)
        .map_err(|_| "中心账号状态异常，请重新登录".to_string())?;
    if let Some(required) = info.kernel_version.as_deref() {
        let required = KernelVersion::parse(required)
            .map_err(|_| "中心要求的运行组件版本无效".to_string())?;
        let ours = KernelVersion::parse(CENTER_KERNEL_VERSION)
            .map_err(|_| "客户端运行组件版本无效".to_string())?;
        if required != ours {
            return Err("中心要求的运行组件版本与客户端不一致".into());
        }
    }
    let config_server = bin_config::center::validate_config_server(&info.config_server)
        .map_err(|_| "中心下发的组网入口无效".to_string())?;
    let config_server_url = bin_config::center::config_server_url(&config_server, &username)
        .map_err(|_| "组网入口无法绑定当前账号".to_string())?;
    let version = KernelVersion::parse(CENTER_KERNEL_VERSION)
        .map_err(|_| "运行组件版本无效".to_string())?;
    let kernels = KernelStore::new(paths.kernels_dir());
    let mut install = kernels
        .require_verified(&version)
        .map_err(|_| "运行组件 EasyTier 2.7.1 不可用，请重新安装或校验".to_string())?;
    if install.manifest.capabilities.is_empty() {
        let _ = kernels.probe(&version);
        install = kernels
            .install(&version)
            .map_err(|_| "运行组件 EasyTier 2.7.1 无法加载".to_string())?;
    }
    let log_path = paths
        .center_logs_dir()
        .join(format!("core-{}.log", log_stamp(&now_iso8601())));
    let spec = LaunchSpec {
        instance_id: "center".into(),
        kind: bin_config::InstanceKind::Relay,
        kernel: install,
        core_toml: None,
        log_path: log_path.clone(),
        ports: PortPair {
            rpc: request.rpc_port,
            listen: 0,
        },
        hostname: username,
        detach: false,
        center: Some(CenterLaunch {
            config_server_url,
            machine_id: identity.machine_id,
        }),
    };
    let plan = LaunchPlan::build(&spec);
    let mut proc = LaunchedProcess::spawn(&plan, request.rpc_port)
        .map_err(|_| "管理员组网内核启动失败，请稍后重试".to_string())?;
    let core_pid = proc.pid();
    thread::sleep(Duration::from_millis(450));
    if let Some(exit) = proc.try_wait() {
        let log_tail = std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        let (code, _) = classify_early_exit(&log_tail, true, exit);
        let message = match code {
            FaultCode::PermissionRequired | FaultCode::TunNameInUse | FaultCode::TunDriverMissing => {
                "虚拟网卡创建失败，请检查内核目录中的 wintun.dll 与残留网卡"
            }
            FaultCode::PortConflict => "组网 RPC 端口已被占用，请稍后重试",
            _ => "组网内核未能正常启动，请查看运行组件后重试",
        };
        return Err(message.into());
    }
    Ok((
        proc,
        HelperResponse {
            version: PROTOCOL_VERSION,
            ok: true,
            error: None,
            helper_pid: std::process::id(),
            core_pid,
        },
    ))
}

fn safe_platform_error(err: &PlatformError) -> String {
    match err {
        PlatformError::ElevationCancelled => "已取消管理员授权".into(),
        PlatformError::Ipc(_) => "管理员组网通道暂时不可用，请重试".into(),
        _ => "无法启动管理员组网内核，请重试".into(),
    }
}

fn expected_proof(nonce: &str, pipe_token: &str) -> String {
    format!("{nonce}:{pipe_token}")
}

fn verify_proof(nonce: &str, pipe_token: &str, proof: &str) -> bool {
    proof == expected_proof(nonce, pipe_token)
}

pub(crate) fn map_helper_failure(err: ElevatedLaunchError) -> InstanceError {
    match err {
        ElevatedLaunchError::Cancelled => InstanceError::Preflight {
            code: FaultCode::PermissionRequired,
            hint: "已取消管理员授权；进入房间需要同意系统授权以启动 TUN 虚拟网卡".into(),
        },
        ElevatedLaunchError::Failed(message) => InstanceError::Other(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_response_never_echoes_token_or_addresses() {
        let response = HelperResponse::error("中心登录会话已失效，请重新登录后再试");
        let text = serde_json::to_string(&response).unwrap();
        assert!(!text.contains("token"));
        assert!(!text.contains("http://"));
        assert!(!text.contains("udp://"));
        assert!(!text.contains("machine_id"));
    }

    #[test]
    fn helper_request_roundtrip_has_only_minimal_fields() {
        let request = StartRequest {
            version: PROTOCOL_VERSION,
            token: "session-token-value".into(),
            rpc_port: 15890,
        };
        let text = serde_json::to_string(&request).unwrap();
        assert!(text.contains("session-token-value"));
        assert!(!text.contains("machine_id"));
        assert!(!text.contains("config_server"));
        let parsed: StartRequest = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed.version, PROTOCOL_VERSION);
        assert_eq!(parsed.rpc_port, 15890);
    }

    #[test]
    fn helper_channel_proof_requires_nonce_and_pipe_token() {
        let nonce = "nonce-0123456789abcdef";
        let token = "pipe-token-0123456789abcdef";
        let proof = expected_proof(nonce, token);
        assert!(verify_proof(nonce, token, &proof));
        assert!(!verify_proof("other-nonce", token, &proof));
        assert!(!verify_proof(nonce, "other-token", &proof));
        assert!(!verify_proof(nonce, token, ""));
    }

    #[cfg(windows)]
    #[test]
    fn elevated_session_liveness_tracks_helper_pipe() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let token = format!("session-{}-{seq}-0123456789abcdef", std::process::id());
        let server = NamedPipeServer::bind(&token).expect("bind pipe");
        let worker = thread::spawn(move || {
            server
                .accept(Duration::from_secs(5))
                .expect("accept pipe client")
        });
        let client =
            NamedPipeClient::connect(&token, Duration::from_secs(5)).expect("connect pipe");
        let session = ElevatedSession {
            connection: client,
            helper_pid: 100,
            core_pid: 200,
            rpc_port: 15890,
        };
        assert!(session.is_alive());
        drop(worker.join().expect("join worker"));
        let mut closed = false;
        for _ in 0..100 {
            if !session.is_alive() {
                closed = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(closed, "助手管道关闭后会话必须立即判定为离线");
    }

    #[cfg(windows)]
    #[test]
    fn helper_stops_managed_child_when_parent_disconnects() {
        use std::sync::mpsc;

        let token = format!(
            "monitor-{}-0123456789abcdef",
            std::process::id()
        );
        let server = NamedPipeServer::bind(&token).expect("bind pipe");
        let (accepted_tx, accepted_rx) = mpsc::channel();
        let (close_tx, close_rx) = mpsc::channel();
        let server_thread = thread::spawn(move || {
            let connection = server
                .accept(Duration::from_secs(5))
                .expect("accept pipe client");
            let _ = accepted_tx.send(());
            let _ = close_rx.recv_timeout(Duration::from_secs(5));
            drop(connection);
        });
        let client =
            NamedPipeClient::connect(&token, Duration::from_secs(5)).expect("connect pipe");
        accepted_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("server accepted client");

        let log_path = std::env::temp_dir().join(format!(
            "bintier-monitor-{}-{}.log",
            std::process::id(),
            Uuid::new_v4().simple()
        ));
        let plan = LaunchPlan {
            program: std::path::PathBuf::from("cmd.exe"),
            args: vec![
                "/C".into(),
                "ping -n 30 127.0.0.1 > nul".into(),
            ],
            cwd: std::env::temp_dir(),
            log_path: log_path.clone(),
            detach: false,
            removed_env: Vec::new(),
        };
        let mut proc = LaunchedProcess::spawn(&plan, 0).expect("spawn dummy child");
        let started = std::time::Instant::now();
        close_tx.send(()).expect("signal server close");
        monitor_helper(client, &mut proc);
        assert!(
            proc.try_wait().is_some(),
            "父进程断开管道后助手必须停止托管子进程"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "断开回收不应长时间阻塞"
        );
        server_thread.join().expect("join server thread");
        let _ = std::fs::remove_file(log_path);
    }

    #[test]
    fn cancellation_maps_to_permission_fault() {
        let err = map_helper_failure(ElevatedLaunchError::Cancelled);
        assert_eq!(err.fault_code(), FaultCode::PermissionRequired);
        assert!(err.to_string().contains("TUN"));
    }
}
