//! 实例编排器。
//!
//! 这里是唯一允许同时碰配置、内核、端口、进程、密钥的地方；上层（Tauri 命令 /
//! CLI）只做参数校验与展示，不直接调度子进程。

use std::collections::{BTreeMap, HashSet};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use bin_config::center::{CenterIdentity, CenterStore, CENTER_KERNEL_VERSION};
use bin_config::time::now_iso8601;
use bin_config::{BinPaths, ConfigStore, InstanceConfig, InstanceKind, SecretRef, SecretStore};
use bin_kernel::{KernelStore, KernelVersion};
use bin_platform::{is_pid_alive, is_elevated, port_bindable, terminate_pid};
use bin_process::{
    Action, BackoffPolicy, CenterLaunch, LaunchPlan, LaunchSpec, LaunchedProcess, PortAllocator,
};
use bin_rpc::{
    CliClient, InstanceSelector, NodeInfo, PeerInfo, RpcEndpoint, TrafficCounters,
};
use bin_state::{diff_peers, FaultCode, InstanceState, InstanceStatus, PeerSnapshot, TopologyDiff};

use crate::center_api;
use crate::elevated::{
    launch_elevated_session, map_helper_failure, ElevatedLaunchError, ElevatedSession,
};
use crate::error::{InstanceError, Result};

/// 中心会话在端口分配器 / 日志里的固定 id。
const CENTER_INSTANCE_ID: &str = "center";

/// 一次控制面采样的完整结果。
///
/// `peers()` / `stats()` 都是子进程调用（各约 20–60ms），1Hz 轮询下必须**一次拿全**：
/// 拓扑 diff 与流量计数若来自不同时刻，曲线和拓扑会短暂对不上。
#[derive(Debug, Clone, Default)]
pub struct TopologySample {
    pub diff: TopologyDiff,
    /// 整机累计收发字节，用于算速率。
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    /// 远端 peer 平均延迟；无样本即 `None`。
    pub latency_ms: Option<f64>,
    /// 字节数的来源。UI 需要知道这份数据是不是降级的。
    pub traffic_source: TrafficSource,
}

/// 流量数据来源。
///
/// EasyTier 的 `stats` 给出单调递增计数器（`traffic_bytes_self_rx` 等），这是唯一
/// 可安全求导的来源。`stats` 不可用时退化为累加 `peer[].rx_bytes` ——那是格式化过的
/// 字符串（`"1.75 kB"`），精度只到 10 字节量级，**曲线会抖**，所以必须在 UI 上标注。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficSource {
    /// 来自 `stats` 的计数器（可信）。
    Stats,
    /// 来自 `peer[].rx_bytes` 的量级估算（降级）。
    PeerFallback,
    /// 两个来源都没拿到。
    #[default]
    None,
}

impl TrafficSource {
    pub fn is_degraded(&self) -> bool {
        !matches!(self, Self::Stats)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Stats => "内核计数器",
            Self::PeerFallback => "链路估算",
            Self::None => "无数据",
        }
    }
}

/// 对外暴露的运行信息。
#[derive(Debug, Clone)]
pub struct RunningInfo {
    pub pid: u32,
    pub rpc_port: u16,
    pub log_path: std::path::PathBuf,
    pub job_attached: bool,
}

/// 中心会话对外状态。
///
/// **不含中心服务器地址**：地址只在编译产物内部使用，任何展示层都拿不到。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CenterStatus {
    /// 是否已登录中心且会话可视为有效（连接前还会向中心再校验一次）。
    pub logged_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// 本机设备标识（中心用它识别设备）。
    pub machine_id: String,
    pub kernel_version: String,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default)]
    pub rpc_port: u16,
    pub state_label: String,
    pub health_label: String,
    /// 上次组网因 TUN 适配器创建失败而中断（通常是缺少管理员权限）。
    #[serde(default)]
    pub needs_admin: bool,
    /// 本次会话是否按用户选择保存在系统密钥存储中，供下次启动自动登录。
    #[serde(default)]
    pub remember_login: bool,
}

/// 中心组网运行态：网络名、虚拟 IP、节点与流量。
///
/// 顶层字段是全部房间的汇总（兼容旧界面）；`rooms` 是加入的每个房间各自
/// 的状态，界面按房间展示虚拟 IP / 在线设备 / 直连或中继 / 网关 / 流量。
///
/// 服务器 peer 的地址由 `bin-ipc` 出口统一脱敏，这里保留原始快照。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CenterNetwork {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_ipv4: Option<String>,
    #[serde(default)]
    pub peer_count: usize,
    #[serde(default)]
    pub peers: Vec<PeerSnapshot>,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
    /// 本次是否成功从控制面拿到实例列表。
    ///
    /// `false` = 启动窗口/控制面无响应：界面必须显示「等待下发 / 未采样」，
    /// 不能把缺数据当成 0。
    #[serde(default)]
    pub sampled: bool,
    /// 所有房间的 peer 是否都采样成功。
    #[serde(default)]
    pub peers_sampled: bool,
    /// 所有房间的流量是否都采样成功。
    #[serde(default)]
    pub traffic_sampled: bool,
    /// 每个房间（EasyTier 网络实例）各自的运行态。
    #[serde(default)]
    pub rooms: Vec<CenterRoomNetwork>,
}

/// 单个房间的运行态。
///
/// `traffic_sampled=false` 表示本次没有采到该实例的 stats（超过采样上限
/// 或控制面暂时无响应），界面必须显示「未采样」而不是把 0 当成真实流量。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CenterRoomNetwork {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_ipv4: Option<String>,
    #[serde(default)]
    pub peer_count: usize,
    #[serde(default)]
    pub peers: Vec<PeerSnapshot>,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
    /// 本次是否采到了 peer 列表；false 时设备数显示「—」而不是 0。
    #[serde(default)]
    pub peers_sampled: bool,
    /// 本次是否采到了 stats；false 时流量显示「未采样」而不是 0。
    #[serde(default)]
    pub traffic_sampled: bool,
}

/// 每次刷新最多逐房间采样的数量。
///
/// 每个房间要跑 2 次 `easytier-cli`（peer + stats），5 秒轮询下 6 个房间
/// 已经接近采样预算；更多房间仍会显示虚拟 IP，但标记为未采样。
const MAX_CENTER_ROOM_SAMPLES: usize = 6;

/// 逐房间采样的总时间预算。
///
/// 整个 `center_network` 都在 Backend 的全局锁里执行；没有总预算时，RPC
/// 卡顿会让「每房间 2 次、每个选择器最多 600ms」累积成十几秒的界面冻结。
/// 超过预算的房间标记为未采样，下一轮再补。
const CENTER_ROOM_SAMPLE_BUDGET: Duration = Duration::from_secs(3);

/// 自动重连的退避账本。
///
/// 用 `SystemTime` 而不是 `Instant`：睡眠/休眠恢复后墙钟会跳变，而自动重连
/// 恰恰最可能发生在这些时刻。时钟回拨超过上限时也视为到期，避免永远等下去。
#[derive(Debug, Default)]
struct CenterRetry {
    attempts: u32,
    next_at: Option<SystemTime>,
}

/// 退避上限：超过这个时长的「未到期」判定不可信（多半是时钟跳变）。
const CENTER_RETRY_MAX: Duration = Duration::from_secs(60);

/// 内核活过这个时长才算「连稳了」，之后再把退避计数清零。
///
/// 否则「连上 → 1 秒后崩溃 → 自动重连」会每 2 秒循环一次：自动重连本该
/// 兜底偶发故障，不能变成比手动更频繁的崩溃放大器。
const CENTER_STABLE_UPTIME: Duration = Duration::from_secs(30);

/// 第 `attempt` 次失败后的等待时长：5s、10s、20s、40s，之后固定 60s。
fn center_retry_delay(attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(4);
    Duration::from_secs((5u64 << shift).min(CENTER_RETRY_MAX.as_secs()))
}

impl CenterRetry {
    fn ready(&self, now: SystemTime) -> bool {
        match self.next_at {
            None => true,
            Some(at) => match at.duration_since(now) {
                Ok(left) => left > CENTER_RETRY_MAX,
                Err(_) => true,
            },
        }
    }

    fn reset(&mut self) {
        self.attempts = 0;
        self.next_at = None;
    }

    fn fail(&mut self, now: SystemTime) -> Duration {
        self.attempts = self.attempts.saturating_add(1);
        let delay = center_retry_delay(self.attempts);
        self.next_at = now.checked_add(delay);
        delay
    }
}

/// 一次进入房间后的自动重连监督结果。只在状态真的变化时产生，供上层落事件。
#[derive(Debug)]
pub enum CenterSupervise {
    /// 无事可做：未登录、用户已断开、运行中或仍在退避窗口内。
    Idle,
    /// 刚刚自动连上。
    Connected(CenterStatus),
    /// 临时失败，已排定下一次重连。
    Retrying {
        attempt: u32,
        delay: Duration,
        reason: String,
    },
    /// 永久失败（会话失效、内核缺失、配置错误等），停止自动重连。
    Stopped { reason: String },
}

pub struct InstanceManager {
    store: ConfigStore,
    kernels: KernelStore,
    ports: PortAllocator,
    secrets: Box<dyn SecretStore>,
    running: BTreeMap<String, LaunchedProcess>,
    statuses: BTreeMap<String, InstanceStatus>,
    peers: BTreeMap<String, BTreeMap<String, PeerSnapshot>>,
    /// 上次全量刷新 peer 的时刻：延迟只变一两个点时也定期推全量，
    /// 否则拓扑图上延迟看起来永远「冻住」。
    topo_last_full: BTreeMap<String, Instant>,
    /// 崩溃自动重启的账本。只覆盖本进程拉起的实例——分离式拉起的实例
    /// 没有可用句柄，宿主退出后本来就归落盘 pid 管，不在这里重拉。
    restarts: BTreeMap<String, RestartTrack>,
    /// 中心设备身份（machine_id + 账号）。
    center: CenterStore,
    /// 未勾选“记住登录”时，会话令牌只保存在本进程内存中。
    center_ephemeral: Mutex<Option<EphemeralCenterSession>>,
    /// 启动恢复必须经过中心校验；校验前所有受保护能力保持关闭。
    center_verified: AtomicBool,
    /// 本进程托管的中心会话。分离式连接时为 None，靠落盘 pid 识别。
    center_process: Option<LaunchedProcess>,
    /// 本进程经系统授权由提权助手托管的内核通道；助手退出时管道随之断开。
    center_elevated: Option<ElevatedSession>,
    /// 本进程是否希望中心内核处于运行态：
    /// `None` = 尚未进入房间，保持空闲（启动 / 登录后都默认如此），
    /// `Some(true)` = 用户已进入可连接房间且允许自动重连，
    /// `Some(false)` = 用户主动断开、关闭自动重连或已判定为永久失败。
    center_desired: Option<bool>,
    /// 自动重连的退避账本。
    center_retry: CenterRetry,
    /// 本次中心内核启动时刻；活稳后清空，用于识别「短命内核」崩溃循环。
    center_started_at: Option<SystemTime>,
}

#[derive(Debug, Clone)]
struct EphemeralCenterSession {
    username: String,
    token: String,
}

/// 单个实例的自动重启账本。
#[derive(Debug, Clone)]
struct RestartTrack {
    /// 连续崩溃次数（含最近一次）。
    attempts: u32,
    /// 计划重试时刻；None = 没有待办（进程在跑，或已判定放弃）。
    due: Option<Instant>,
    /// 最近一次拉起的时刻，用于「稳定运行 N 秒后计数归零」。
    since: Instant,
    /// 首次启动用的是什么方式，自动重启要照抄。
    detach: bool,
}

impl InstanceManager {
    pub fn new(paths: BinPaths) -> Result<Self> {
        paths.ensure_layout()?;
        let store = ConfigStore::new(paths.clone());
        let kernels = KernelStore::new(paths.kernels_dir());
        let ports = PortAllocator::load(paths.ports_file())?;
        let secrets = bin_config::secrets::open(&paths);
        let center = CenterStore::new(&paths);
        // 旧版本默认落盘令牌，没有用户明确的“记住登录”选择。升级后一律
        // 迁移为未登录并删除旧引用，避免未经确认的自动恢复。
        if let Ok(identity) = center.load() {
            if identity.session_ref.is_some() && !identity.remember_login {
                if let Some(reference) = identity.session_ref.as_deref() {
                    if let Ok(parsed) = SecretRef::parse(reference) {
                        let _ = secrets.delete(&parsed);
                    }
                }
                let _ = center.clear_session();
            }
        }
        Ok(Self {
            store,
            kernels,
            ports,
            secrets,
            running: BTreeMap::new(),
            statuses: BTreeMap::new(),
            peers: BTreeMap::new(),
            topo_last_full: BTreeMap::new(),
            restarts: BTreeMap::new(),
            center,
            center_ephemeral: Mutex::new(None),
            center_verified: AtomicBool::new(false),
            center_process: None,
            center_elevated: None,
            center_desired: None,
            center_retry: CenterRetry::default(),
            center_started_at: None,
        })
    }

    pub fn paths(&self) -> &BinPaths {
        self.store.paths()
    }

    pub fn store(&self) -> &ConfigStore {
        &self.store
    }

    pub fn kernels(&self) -> &KernelStore {
        &self.kernels
    }

    pub fn secret_strength(&self) -> bin_config::secrets::Strength {
        self.secrets.strength()
    }

    /// 读回实例的真实网络密钥。
    ///
    /// 只给「生成含密钥的分享链接」这类必须拿到明文的场景用。任何 DTO 都
    /// 不得携带这个值——UI 能看到的永远只有 `has_secret`。
    pub fn network_secret(&self, id: &str) -> Result<String> {
        let cfg = self.store.instance(id)?;
        let r = SecretRef::parse(&cfg.network.secret_ref)?;
        Ok(self.secrets.get(&r)?)
    }

    // -- 中心会话 -----------------------------------------------------------

    /// 读取本机中心身份（首次调用生成持久 machine_id）。
    ///
    /// 尚未通过中心校验的已保存会话不对外呈现为已登录；未勾选“记住登录”
    /// 时账号与令牌引用只在内存中覆盖，绝不写入中心身份文件。
    pub fn center_identity(&self) -> Result<CenterIdentity> {
        let mut identity = self.center.load()?;
        if !self.center_verified.load(Ordering::Acquire) {
            identity.session_ref = None;
            identity.remember_login = false;
            return Ok(identity);
        }
        if let Some(session) = self.center_ephemeral() {
            identity.username = Some(session.username);
            identity.session_ref = Some("plain:center-memory".to_string());
            identity.remember_login = false;
        }
        Ok(identity)
    }

    /// 注册中心账号并自动登录。
    pub fn center_register(
        &mut self,
        username: &str,
        password: &str,
        remember_login: bool,
    ) -> Result<CenterStatus> {
        validate_center_credentials(username, password)?;
        let machine_id = self.center.load()?.machine_id;
        let resp = center_api::register(username.trim(), password, &machine_id)
            .map_err(InstanceError::from)?;
        self.accept_login(resp, remember_login)
    }

    /// 登录中心。成功后才会保存会话令牌，`center_connect` 才可用。
    pub fn center_login(
        &mut self,
        username: &str,
        password: &str,
        remember_login: bool,
    ) -> Result<CenterStatus> {
        validate_center_credentials(username, password)?;
        let machine_id = self.center.load()?.machine_id;
        let resp = center_api::login(username.trim(), password, &machine_id)
            .map_err(InstanceError::from)?;
        self.accept_login(resp, remember_login)
    }

    /// 退出登录。运行中的中心会话必须先断开。
    pub fn center_logout(&mut self) -> Result<CenterStatus> {
        if self.center_live().is_some() {
            return Err(InstanceError::Other(
                "中心已连接，请先断开再退出登录".into(),
            ));
        }
        self.center_desired = None;
        self.center_retry.reset();
        self.center_started_at = None;

        let token = if let Some(session) = self.center_ephemeral() {
            Some(session.token)
        } else {
            let identity = self.center.load()?;
            identity.session_ref.as_deref().and_then(|reference| {
                SecretRef::parse(reference)
                    .ok()
                    .and_then(|parsed| self.secrets.get(&parsed).ok())
            })
        };
        if let Some(token) = token.as_deref() {
            center_api::logout(token);
        }
        self.clear_local_center_credentials()?;
        let _ = self.center.set_fault(None);
        self.center_status()
    }

    /// 启动时恢复“记住登录”的会话。
    ///
    /// 只有中心资料接口确认会话仍有效后才打开登录门禁；401/403 会清理本地
    /// 令牌，网络故障则保留令牌供重试，但始终不把本地文件当作已登录。
    pub fn center_restore_session(&mut self) -> Result<CenterStatus> {
        if self.center_verified.load(Ordering::Acquire) {
            return self.center_status();
        }
        if self.center_ephemeral().is_some() {
            self.center_verified.store(true, Ordering::Release);
            return self.center_status();
        }
        let identity = self.center.load()?;
        let Some(reference) = identity.session_ref.as_deref() else {
            return self.center_status();
        };
        if !identity.remember_login {
            self.clear_local_center_credentials()?;
            return self.center_status();
        }
        let token = SecretRef::parse(reference)
            .ok()
            .and_then(|parsed| self.secrets.get(&parsed).ok());
        let Some(token) = token else {
            self.clear_local_center_credentials()?;
            return self.center_status();
        };
        let result = center_api::profile(&token);
        self.finish_center_restore(result)
    }

    /// 将一次中心资料校验结果落入本地会话状态。
    ///
    /// 独立成函数便于用确定性单测覆盖撤销、过期、网络失败与成功路径。
    fn finish_center_restore(
        &mut self,
        result: std::result::Result<center_api::ProfileInfo, center_api::CenterApiError>,
    ) -> Result<CenterStatus> {
        match result {
            Ok(profile) => {
                let identity = self.center.load()?;
                let reference = identity
                    .session_ref
                    .as_deref()
                    .ok_or(InstanceError::CenterNotLoggedIn)?;
                let username = if profile.username.trim().is_empty() {
                    identity
                        .username
                        .clone()
                        .ok_or(InstanceError::CenterNotLoggedIn)?
                } else {
                    profile.username.trim().to_string()
                };
                self.center.set_session(&username, reference, true)?;
                self.center_verified.store(true, Ordering::Release);
                self.center_status()
            }
            Err(e) if e.is_unauthorized() => {
                let _ = self.clear_local_center_credentials();
                self.center_status()
            }
            Err(e) => Err(InstanceError::CenterApi(e)),
        }
    }

    /// 当前账号个人资料。令牌只在底层使用，不进入返回值。
    pub fn center_profile(&self) -> Result<center_api::ProfileInfo> {
        let token = self.center_token()?;
        self.center_call(center_api::profile(&token))
    }

    /// 保存登录结果：勾选时才存令牌引用，不存任何服务器地址或密码。
    fn accept_login(
        &mut self,
        resp: center_api::SessionResp,
        remember_login: bool,
    ) -> Result<CenterStatus> {
        if self.center_live().is_some() {
            return Err(InstanceError::Other(
                "中心已连接，请先断开再切换账号".into(),
            ));
        }
        // 登录响应里的组网入口也要先校验；真正使用前还会重新领取一次。
        bin_config::center::validate_config_server(&resp.config_server)
            .map_err(|msg| InstanceError::CenterApi(center_api::CenterApiError::Protocol(msg)))?;
        self.clear_local_center_credentials()?;
        if remember_login {
            let reference = self.secrets.put("center-session", &resp.token)?;
            self.center
                .set_session(&resp.username, &reference.to_string(), true)?;
        } else {
            *self
                .center_ephemeral
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(EphemeralCenterSession {
                username: resp.username,
                token: resp.token,
            });
        }
        self.center_verified.store(true, Ordering::Release);
        // 新的登录会话不再沿用上一次的组网故障提示。
        let _ = self.center.set_fault(None);
        // 重新登录后不会自动拉起内核：必须由用户进入可连接房间再发起连接。
        self.center_desired = None;
        self.center_retry.reset();
        self.center_started_at = None;
        self.center_status()
    }

    /// 中心会话状态。
    ///
    /// 只返回设备、账号与进程状态，**不返回任何服务器地址**。
    pub fn center_status(&mut self) -> Result<CenterStatus> {
        let mut disk_identity = self.center.load()?;
        let mut live = self.center_live();

        // 内核在跑、但 TUN 适配器创建失败：EasyTier 会毫秒级无限重试，
        // 日志分钟级膨胀。主动停掉内核并留下故障码，界面据此提示提权。
        if live.is_some() && self.center_log_tun_failure() {
            let _ = self.center_disconnect(300);
            let _ = self.center.set_fault(Some(bin_config::FAULT_NEEDS_ADMIN));
            disk_identity = self.center.load()?;
            live = self.center_live();
        }

        if live.is_none() && disk_identity.runtime_pid != 0 {
            disk_identity = self.center.clear_runtime()?;
        }
        let (pid, rpc_port) = match live {
            Some((pid, rpc)) => (Some(pid), rpc),
            None => (None, disk_identity.runtime_rpc_port),
        };
        let running = pid.is_some();
        let needs_admin = disk_identity.needs_admin();
        let identity = self.center_identity()?;
        let logged_in = identity.logged_in();
        let remember_login = logged_in && identity.remember_login;
        Ok(CenterStatus {
            logged_in,
            username: identity.username,
            machine_id: identity.machine_id,
            kernel_version: CENTER_KERNEL_VERSION.to_string(),
            running,
            pid,
            rpc_port,
            state_label: if running { "已连接" } else { "未连接" }.into(),
            health_label: if needs_admin {
                "TUN 内核未启动（待授权或虚拟网卡异常）".into()
            } else if running {
                "正常".into()
            } else {
                "未连接".into()
            },
            needs_admin,
            remember_login,
        })
    }

    /// 中心组网运行态：每个房间单独的虚拟 IP / 节点 / 流量，外加全量汇总。
    ///
    /// 只有中心内核在跑时才查询 RPC；未连接 / 网络尚未下发时返回空结构。
    pub fn center_network(&mut self) -> Result<CenterNetwork> {
        let Some((_pid, rpc_port)) = self.center_live() else {
            return Ok(CenterNetwork::default());
        };
        let version = KernelVersion::parse(CENTER_KERNEL_VERSION)?;
        let install = self.kernels.install(&version)?;
        let client = CliClient::new(install.cli_path(), RpcEndpoint::localhost(rpc_port))
            .with_timeout(600);

        let mut nodes = match client.nodes() {
            Ok(nodes) => nodes,
            Err(_) => return Ok(CenterNetwork::default()),
        };
        if nodes.is_empty() {
            return Ok(CenterNetwork::default());
        }
        // 房间顺序固定，避免每次刷新卡片跳动。
        nodes.sort_by(|a, b| node_instance_name(a).cmp(&node_instance_name(b)));

        let mut rooms: Vec<CenterRoomNetwork> = Vec::with_capacity(nodes.len());
        let mut peers_all: Vec<PeerSnapshot> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut primary: Option<(Option<String>, Option<String>)> = None;
        let deadline = Instant::now() + CENTER_ROOM_SAMPLE_BUDGET;

        for (idx, node) in nodes.iter().enumerate() {
            let name = node_instance_name(node);
            if primary.is_none() && node.ipv4.is_some() {
                primary = Some((name.clone(), node.ipv4.clone()));
            }

            // 候选选择器：实例 id 优先（改名不影响），失败再退回实例名
            // （老版本 wrapper 没有 id，或 id 不是 UUID 形态时仍能按房间采样）。
            // 名字候选必须比 `selectors` 活得更久（selector 里存的是借用）。
            let names = node_selector_names(node);
            let mut selectors: Vec<InstanceSelector> = Vec::new();
            if let Some(id) = node.inst_id.as_deref() {
                selectors.push(InstanceSelector::Id(id));
            }
            for candidate in &names {
                selectors.push(InstanceSelector::Name(candidate.as_str()));
            }
            let within_budget =
                idx < MAX_CENTER_ROOM_SAMPLES && Instant::now() < deadline;

            let peers = if within_budget {
                first_ok(&selectors, |sel| client.peers_of(sel))
            } else {
                None
            };
            let traffic = if within_budget {
                first_ok(&selectors, |sel| client.traffic_of(sel))
            } else {
                None
            };

            let peers_sampled = peers.is_some();
            let traffic_sampled = traffic.is_some();
            let room = center_room_from(
                node,
                peers.unwrap_or_default(),
                &traffic.unwrap_or_default(),
                peers_sampled,
                traffic_sampled,
            );
            for peer in &room.peers {
                if seen.insert(peer.key.clone()) {
                    peers_all.push(peer.clone());
                }
            }
            rooms.push(room);
        }

        // 汇总只来自逐房间采样。**不能**退回不带 selector 的 `traffic()` /
        // `remote_peers()`：多实例下它们返回的是 wrapper 数组，既算不出流量，
        // 还会把 wrapper 当成 peer（脱敏后变成一堆假「接入网关」）。
        // 采不到就老实标记未采样，让界面显示「—」。
        let rx_bytes: u64 = rooms.iter().map(|r| r.rx_bytes).sum();
        let tx_bytes: u64 = rooms.iter().map(|r| r.tx_bytes).sum();
        let peers_sampled = !rooms.is_empty() && rooms.iter().all(|r| r.peers_sampled);
        let traffic_sampled = !rooms.is_empty() && rooms.iter().all(|r| r.traffic_sampled);

        let (network_name, virtual_ipv4) = primary.unwrap_or_default();
        Ok(CenterNetwork {
            network_name,
            virtual_ipv4,
            peer_count: peers_all.len(),
            peers: peers_all,
            rx_bytes,
            tx_bytes,
            sampled: true,
            peers_sampled,
            traffic_sampled,
            rooms,
        })
    }

    /// 房间成员：官方成员 + 好友共享成员。只读；撤销共享走 `center_room_unshare`。
    pub fn center_room_members(&self, network_id: &str) -> Result<center_api::RoomMembersInfo> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let identity = self.center.load()?;
        let token = self.center_token()?;
        match center_api::room_members(&token, id, &identity.machine_id) {
            Ok(members) => Ok(members),
            Err(e) if e.is_unauthorized() => Err(self.expire_center_session()),
            Err(e) => Err(InstanceError::CenterApi(e)),
        }
    }

    /// 当前账号的设备列表。`is_self` 由服务端按传入的 machine_id 标记。
    pub fn center_devices(&self) -> Result<Vec<center_api::CenterDeviceInfo>> {
        let identity = self.center.load()?;
        let token = self.center_token()?;
        self.center_call(center_api::devices(&token, &identity.machine_id))
    }

    /// 重命名设备（只影响「我的设备」展示）。
    pub fn center_device_rename(&self, machine_id: &str, alias: &str) -> Result<()> {
        let id = machine_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少设备标识".into()));
        }
        let alias = alias.trim();
        if alias.chars().count() > 64 {
            return Err(InstanceError::Other("设备名称最多 64 个字符".into()));
        }
        if alias.chars().any(char::is_control) {
            return Err(InstanceError::Other("设备名称不能包含控制字符".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::rename_device(&token, id, alias))
    }

    /// 移除或封禁当前账号的一台设备；当前设备在本地就拒绝。
    pub fn center_device_remove(&self, machine_id: &str, block: bool) -> Result<()> {
        let id = machine_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少设备标识".into()));
        }
        let identity = self.center.load()?;
        if id == identity.machine_id {
            return Err(InstanceError::Other(
                "不能移除或封禁当前正在使用的设备".into(),
            ));
        }
        let token = self.center_token()?;
        self.center_call(center_api::remove_device(
            &token,
            id,
            Some(&identity.machine_id),
            block,
        ))
    }

    /// 当前账号在中心被封禁的设备。
    pub fn center_blocked_devices(&self) -> Result<Vec<center_api::BlockedDeviceInfo>> {
        let token = self.center_token()?;
        self.center_call(center_api::blocked_devices(&token))
    }

    /// 解除设备封禁。
    pub fn center_device_unblock(&self, machine_id: &str) -> Result<()> {
        let id = machine_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少设备标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::unblock_device(&token, id))
    }

    /// 好友、好友申请与我共享给好友的房间。
    pub fn center_friends(&self) -> Result<center_api::FriendsInfo> {
        let identity = self.center.load()?;
        let token = self.center_token()?;
        self.center_call(center_api::friends(&token, &identity.machine_id))
    }

    /// 按账号名发送好友申请。
    pub fn center_friend_add(&self, username: &str) -> Result<center_api::FriendsInfo> {
        let name = username.trim();
        if name.is_empty() {
            return Err(InstanceError::Other("账号名称不能为空".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::friend_add(&token, name))
    }

    /// 接受 / 拒绝好友申请。
    pub fn center_friend_respond(
        &self,
        request_id: i64,
        accept: bool,
    ) -> Result<center_api::FriendsInfo> {
        let token = self.center_token()?;
        self.center_call(center_api::friend_respond(&token, request_id, accept))
    }

    /// 删除好友（同时撤销双方共享）。
    pub fn center_friend_remove(&self, friend_user_id: i64) -> Result<center_api::FriendsInfo> {
        let token = self.center_token()?;
        self.center_call(center_api::friend_remove(&token, friend_user_id))
    }

    /// 把自己的房间共享给好友。
    /// 共享房间给好友，或调整已有共享的访问级别（`connect` / `view`）。
    pub fn center_room_share(
        &self,
        network_id: &str,
        friend_user_id: i64,
        access: &str,
    ) -> Result<center_api::FriendsInfo> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let access = match access.trim() {
            "connect" => "connect",
            "view" => "view",
            _ => return Err(InstanceError::Other("共享权限只能是只读或可连接".into())),
        };
        let token = self.center_token()?;
        self.center_call(center_api::share_room(&token, id, friend_user_id, access))
    }

    /// 轮换房间网络密钥，并让中心重新下发所有可加入共享。
    pub fn center_room_rotate_secret(
        &self,
        network_id: &str,
    ) -> Result<center_api::RotateSecretOutcome> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::rotate_room_secret(&token, id))
    }

    /// 撤销某个好友对房间的共享。
    pub fn center_room_unshare(
        &self,
        network_id: &str,
        friend_user_id: i64,
    ) -> Result<center_api::FriendsInfo> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::unshare_room(&token, id, friend_user_id))
    }

    /// 房主重试同步房间内下发失败的共享。
    pub fn center_room_share_resync(
        &self,
        network_id: &str,
    ) -> Result<center_api::ShareResyncOutcome> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::resync_shares(&token, id))
    }

    /// 房主查看房间的邀请码列表（不含明文）。
    pub fn center_room_invites(
        &self,
        network_id: &str,
    ) -> Result<Vec<center_api::RoomInviteInfo>> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::invites(&token, id))
    }

    /// 房主查看某个邀请码的使用记录（不含机器标识等内部字段）。
    pub fn center_room_invite_uses(
        &self,
        network_id: &str,
        invite_id: &str,
    ) -> Result<Vec<center_api::InviteUseInfo>> {
        let id = network_id.trim();
        let invite = invite_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        if invite.is_empty() {
            return Err(InstanceError::Other("缺少邀请码标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::invite_uses(&token, id, invite))
    }

    /// 房主生成邀请码。明文只在返回值里出现一次。
    pub fn center_room_invite_create(
        &self,
        network_id: &str,
        expires_hours: i64,
        max_uses: i64,
        requires_approval: bool,
    ) -> Result<center_api::CreatedRoomInvite> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        if !(1..=168).contains(&expires_hours) {
            return Err(InstanceError::Other("有效期需在 1 到 168 小时之间".into()));
        }
        if !(1..=50).contains(&max_uses) {
            return Err(InstanceError::Other("可用次数需在 1 到 50 之间".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::create_invite(
            &token,
            id,
            expires_hours,
            max_uses,
            requires_approval,
        ))
    }

    /// 吊销邀请码。
    pub fn center_room_invite_revoke(
        &self,
        network_id: &str,
        invite_id: &str,
    ) -> Result<()> {
        let id = network_id.trim();
        let invite = invite_id.trim();
        if id.is_empty() || invite.is_empty() {
            return Err(InstanceError::Other("缺少房间或邀请码标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::revoke_invite(&token, id, invite))
    }

    /// 用邀请码加入房间。
    pub fn center_room_invite_redeem(&self, code: &str) -> Result<center_api::RoomInfo> {
        let code = code.trim();
        if code.is_empty() {
            return Err(InstanceError::Other("请输入邀请码".into()));
        }
        let identity = self.center.load()?;
        let token = self.center_token()?;
        self.center_call(center_api::redeem_invite(&token, &identity.machine_id, code))
    }

    /// 房主通过一条加入申请，返回配置下发失败的数量。
    pub fn center_room_share_approve(
        &self,
        network_id: &str,
        share_id: &str,
    ) -> Result<usize> {
        let id = network_id.trim();
        let share = share_id.trim();
        if id.is_empty() || share.is_empty() {
            return Err(InstanceError::Other("缺少房间或申请标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::approve_share(&token, id, share))
    }

    /// 房主拒绝一条加入申请。
    pub fn center_room_share_reject(&self, network_id: &str, share_id: &str) -> Result<()> {
        let id = network_id.trim();
        let share = share_id.trim();
        if id.is_empty() || share.is_empty() {
            return Err(InstanceError::Other("缺少房间或申请标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::reject_share(&token, id, share))
    }

    fn center_call<T>(
        &self,
        result: std::result::Result<T, center_api::CenterApiError>,
    ) -> Result<T> {
        match result {
            Ok(value) => Ok(value),
            Err(e) if e.is_unauthorized() => Err(self.expire_center_session()),
            Err(e) => Err(InstanceError::CenterApi(e)),
        }
    }

    /// 我的房间列表。只含展示字段，中心不会下发对等入口或网络密钥。
    pub fn center_rooms(&self) -> Result<Vec<center_api::RoomInfo>> {
        let identity = self.center.load()?;
        let token = self.center_token()?;
        match center_api::rooms(&token, &identity.machine_id) {
            Ok(rooms) => Ok(rooms),
            Err(e) if e.is_unauthorized() => Err(self.expire_center_session()),
            Err(e) => Err(InstanceError::CenterApi(e)),
        }
    }

    /// 客户端可选择的服务器组（仅展示字段）。
    pub fn center_server_groups(&self) -> Result<Vec<center_api::ServerGroupInfo>> {
        let token = self.center_token()?;
        self.center_call(center_api::server_groups(&token))
    }

    /// 创建房间并动态绑定指定服务器组（节点只能通过组参与组网）。
    pub fn center_room_create(
        &self,
        display_name: &str,
        server_group_id: &str,
    ) -> Result<center_api::RoomInfo> {
        let name = display_name.trim();
        if name.is_empty() {
            return Err(InstanceError::Other("房间名不能为空".into()));
        }
        let identity = self.center.load()?;
        let token = self.center_token()?;
        match center_api::create_room(&token, &identity.machine_id, name, server_group_id) {
            Ok(room) => Ok(room),
            Err(e) if e.is_unauthorized() => Err(self.expire_center_session()),
            Err(e) => Err(InstanceError::CenterApi(e)),
        }
    }

    /// 加入房间。内核运行中时，中心会通过配置服务推送新网络。
    pub fn center_room_join(&self, network_id: &str) -> Result<center_api::RoomInfo> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let identity = self.center.load()?;
        let token = self.center_token()?;
        match center_api::join_room(&token, id, &identity.machine_id) {
            Ok(room) => Ok(room),
            Err(e) if e.is_unauthorized() => Err(self.expire_center_session()),
            Err(e) => Err(InstanceError::CenterApi(e)),
        }
    }

    /// 退出房间（幂等）。
    pub fn center_room_leave(&self, network_id: &str) -> Result<center_api::RoomInfo> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let identity = self.center.load()?;
        let token = self.center_token()?;
        match center_api::leave_room(&token, id, &identity.machine_id) {
            Ok(room) => Ok(room),
            Err(e) if e.is_unauthorized() => Err(self.expire_center_session()),
            Err(e) => Err(InstanceError::CenterApi(e)),
        }
    }

    /// 重命名房间：只改展示名，中心保留原组网模式、网段与密钥。
    pub fn center_room_rename(
        &self,
        network_id: &str,
        display_name: &str,
    ) -> Result<center_api::RoomInfo> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let name = display_name.trim();
        if name.is_empty() {
            return Err(InstanceError::Other("房间名不能为空".into()));
        }
        if name.chars().count() > 40 {
            return Err(InstanceError::Other("房间名最多 40 个字符".into()));
        }
        if name.chars().any(char::is_control) {
            return Err(InstanceError::Other("房间名不能包含控制字符".into()));
        }
        let identity = self.center.load()?;
        let token = self.center_token()?;
        self.center_call(center_api::rename_room(
            &token,
            id,
            &identity.machine_id,
            name,
        ))
    }

    /// 删除房间（房主专属）。
    pub fn center_room_delete(&self, network_id: &str) -> Result<()> {
        let id = network_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少房间标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::delete_room(&token, id))
    }

    /// 把设备成员移出房间；共享成员用 `center_room_unshare`。
    pub fn center_room_member_remove(&self, network_id: &str, member_key: &str) -> Result<()> {
        let id = network_id.trim();
        let member = member_key.trim();
        if id.is_empty() || member.is_empty() {
            return Err(InstanceError::Other("缺少房间或成员标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::remove_room_member(&token, id, member))
    }

    /// 房主更新成员备注或固定虚拟 IP；空字符串表示清除备注 / 恢复自动分配。
    pub fn center_room_member_update(
        &self,
        network_id: &str,
        member_key: &str,
        virtual_ipv4: Option<String>,
        note: Option<String>,
    ) -> Result<center_api::RoomMemberUpdateOutcome> {
        let id = network_id.trim();
        let member = member_key.trim();
        if id.is_empty() || member.is_empty() {
            return Err(InstanceError::Other("缺少房间或成员标识".into()));
        }
        if virtual_ipv4.is_none() && note.is_none() {
            return Err(InstanceError::Other("请至少修改一项成员信息".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::update_room_member(
            &token,
            id,
            member,
            virtual_ipv4.as_deref(),
            note.as_deref(),
        ))
    }

    /// 我的服务快捷入口。
    pub fn center_services(&self) -> Result<Vec<center_api::CenterServiceInfo>> {
        let token = self.center_token()?;
        self.center_call(center_api::services(&token))
    }

    /// 新增服务快捷入口（绑定本人创建的房间）。
    pub fn center_service_create(
        &self,
        draft: center_api::ServiceDraft,
    ) -> Result<center_api::CenterServiceInfo> {
        let draft = normalize_service_draft(draft)?;
        let token = self.center_token()?;
        self.center_call(center_api::create_service(&token, &draft))
    }

    /// 修改服务快捷入口。
    pub fn center_service_update(
        &self,
        service_id: &str,
        draft: center_api::ServiceDraft,
    ) -> Result<center_api::CenterServiceInfo> {
        let id = service_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少服务标识".into()));
        }
        let draft = normalize_service_draft(draft)?;
        let token = self.center_token()?;
        self.center_call(center_api::update_service(&token, id, &draft))
    }

    /// 删除服务快捷入口。
    pub fn center_service_delete(&self, service_id: &str) -> Result<()> {
        let id = service_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少服务标识".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::delete_service(&token, id))
    }

    /// 按 id 取一条服务，供「打开 / 复制」使用。中心是唯一数据源，
    /// 不在前端传主机名，避免把任意地址送进系统客户端。
    pub fn center_service(&self, service_id: &str) -> Result<center_api::CenterServiceInfo> {
        let id = service_id.trim();
        if id.is_empty() {
            return Err(InstanceError::Other("缺少服务标识".into()));
        }
        let token = self.center_token()?;
        let services = self.center_call(center_api::services(&token))?;
        let service = services
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| InstanceError::Other("服务不存在，请刷新后重试".into()))?;
        // 中心写入时已校验；打开前再验一次，避免被篡改的数据进入系统客户端。
        let safe = matches!(
            service.kind.as_str(),
            "http" | "https" | "rdp" | "ssh" | "smb" | "custom"
        ) && valid_service_host(&service.host)
            && (service.kind == "custom" || service.port > 0)
            && service.username.chars().count() <= 64
            && service
                .username
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !safe {
            return Err(InstanceError::Other("服务数据不合法，请重新编辑".into()));
        }
        Ok(service)
    }

    /// 当前账号的登录会话与登录历史。令牌只在本层使用，不出现在返回值里。
    pub fn center_security(&self) -> Result<center_api::SecurityInfo> {
        let token = self.center_token()?;
        self.center_call(center_api::security(&token))
    }

    /// 修改密码；成功后中心会下线其他会话，当前会话保留。
    pub fn center_change_password(&self, current: &str, new: &str) -> Result<u64> {
        let len = new.chars().count();
        if !(6..=128).contains(&len) {
            return Err(InstanceError::Other("新密码长度必须为 6..=128 位".into()));
        }
        if current == new {
            return Err(InstanceError::Other("新密码不能与当前密码相同".into()));
        }
        let token = self.center_token()?;
        self.center_call(center_api::change_password(&token, current, new))
    }

    /// 下线指定的其他登录会话。
    pub fn center_session_revoke(&self, session_id: &str) -> Result<()> {
        let token = self.center_token()?;
        self.center_call(center_api::revoke_session(&token, session_id))
    }

    /// 下线当前会话以外的全部登录会话。
    pub fn center_sessions_revoke_others(&self) -> Result<u64> {
        let token = self.center_token()?;
        self.center_call(center_api::revoke_other_sessions(&token))
    }

    /// 会话令牌 + 本机 machine_id 的快照。
    ///
    /// 给需要在 `Backend` 锁外做 REST 的调用方（通知中心轮询）：网络最长
    /// 10s×2，不能占着全局锁把自动重连和界面命令一起拖住。
    pub fn center_session_snapshot(&self) -> Result<(String, String)> {
        let identity = self.center_identity()?;
        let token = self.center_token()?;
        Ok((token, identity.machine_id))
    }

    /// 中心判定会话失效后清掉本地令牌（通知轮询在锁外拿到 401 时用）。
    pub fn center_invalidate_session(&self) {
        let _ = self.expire_center_session();
    }

    /// 本机会话令牌。只在内存里用：不落盘、不进 DTO、不进日志。
    fn center_token(&self) -> Result<String> {
        if !self.center_verified.load(Ordering::Acquire) {
            return Err(InstanceError::CenterNotLoggedIn);
        }
        self.raw_center_token()
    }

    fn center_ephemeral(&self) -> Option<EphemeralCenterSession> {
        self.center_ephemeral
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn raw_center_token(&self) -> Result<String> {
        if let Some(session) = self.center_ephemeral() {
            return Ok(session.token);
        }
        let identity = self.center.load()?;
        let reference = identity
            .session_ref
            .clone()
            .ok_or(InstanceError::CenterNotLoggedIn)?;
        Ok(self.secrets.get(&SecretRef::parse(&reference)?)?)
    }

    fn clear_local_center_credentials(&self) -> Result<()> {
        *self
            .center_ephemeral
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        if let Ok(identity) = self.center.load() {
            if let Some(reference) = identity.session_ref.as_deref() {
                if let Ok(parsed) = SecretRef::parse(reference) {
                    let _ = self.secrets.delete(&parsed);
                }
            }
        }
        self.center.clear_session()?;
        self.center_verified.store(false, Ordering::Release);
        Ok(())
    }

    /// 中心拒绝会话（401/403）：清掉本地令牌，统一报「请先登录中心」。
    fn expire_center_session(&self) -> InstanceError {
        let _ = self.clear_local_center_credentials();
        InstanceError::CenterNotLoggedIn
    }

    /// 连接中心：先向中心校验登录会话并领取组网入口，再拉起内核。
    ///
    /// 只拉起一个 `--config-server` 内核，不加载任何本地配置；网络名、密钥、
    /// 服务器节点（peer_urls）全部由中心下发。
    pub fn center_connect(&mut self, detach: bool) -> Result<CenterStatus> {
        self.center_connect_with_elevation(detach, true)
    }

    fn center_connect_with_elevation(
        &mut self,
        detach: bool,
        allow_elevation: bool,
    ) -> Result<CenterStatus> {
        let token = self.center_token()?;
        let identity = self.center_identity()?;
        let machine_id = identity.machine_id.clone();
        if self.center_live().is_some() {
            return Err(InstanceError::AlreadyRunning(CENTER_INSTANCE_ID.into()));
        }
        // 本次连接重新判定健康状态，先清掉上一次的故障提示。
        let _ = self.center.set_fault(None);

        // 组网前必须通过中心校验：未登录 / 会话过期在这里被拒绝。
        let info = match center_api::center_info(&token) {
            Ok(info) => info,
            Err(e) if e.is_unauthorized() => return Err(self.expire_center_session()),
            Err(e) => return Err(InstanceError::CenterApi(e)),
        };

        // 中心若明确了内核版本，必须与客户端固定版本一致。
        if let Some(required) = info.kernel_version.as_deref() {
            let required = KernelVersion::parse(required)?;
            let ours = KernelVersion::parse(CENTER_KERNEL_VERSION)?;
            if required != ours {
                return Err(InstanceError::Other(format!(
                    "中心要求内核 {}，客户端固定使用 {CENTER_KERNEL_VERSION}",
                    required.as_str()
                )));
            }
        }

        let config_server = bin_config::center::validate_config_server(&info.config_server)
            .map_err(|msg| InstanceError::CenterApi(center_api::CenterApiError::Protocol(msg)))?;
        let username = info.username.trim().to_string();
        bin_config::center::validate_username(&username)?;

        // 用户名就是组网内显示名：先把已有房间成员的 hostname 同步成账号名。
        // 中心旧版本没有该端点时只警告，不阻断组网。
        match center_api::sync_hostname(&token, &machine_id) {
            Ok(sync) => {
                if sync.failed > 0 {
                    eprintln!(
                        "组网名称同步部分失败：{}/{} 个房间",
                        sync.failed, sync.checked
                    );
                }
            }
            Err(e) if e.is_unauthorized() => {
                return Err(self.expire_center_session());
            }
            Err(e) => eprintln!("组网名称同步失败（继续连接）：{e}"),
        }

        let config_server_url = bin_config::center::config_server_url(&config_server, &username)
            .map_err(|msg| InstanceError::CenterApi(center_api::CenterApiError::Protocol(msg)))?;

        // 账号可能被中心改名/会话属于另一账号；保持本地回填一致。
        if identity.username.as_deref() != Some(username.as_str()) {
            if let Some(mut session) = self.center_ephemeral() {
                session.username = username.clone();
                *self
                    .center_ephemeral
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(session);
            } else if let Some(reference) = identity.session_ref.as_deref() {
                let _ = self.center.set_session(&username, reference, true);
            }
        }

        let version = KernelVersion::parse(CENTER_KERNEL_VERSION)?;
        let install = self.kernels.require_verified(&version)?;
        let ports = self.ports.allocate(CENTER_INSTANCE_ID)?;

        // 桌面端保持普通权限运行；进入房间时按需请求一次系统授权，由受限助手
        // 托管 TUN 内核。后台自动重连不静默弹 UAC，等待用户再次进入房间。
        if !is_elevated() && !detach {
            if !allow_elevation {
                let _ = self.ports.release(CENTER_INSTANCE_ID);
                let _ = self.center.set_fault(Some(bin_config::FAULT_NEEDS_ADMIN));
                return self.center_status();
            }
            match launch_elevated_session(&token, ports.rpc) {
                Ok(session) => {
                    let core_pid = session.core_pid;
                    self.center_elevated = Some(session);
                    if let Err(e) = self.center.set_runtime(core_pid, ports.rpc) {
                        self.center_elevated = None;
                        let _ = self.ports.release(CENTER_INSTANCE_ID);
                        return Err(e.into());
                    }
                    self.center_started_at = Some(SystemTime::now());
                    return self.center_status();
                }
                Err(ElevatedLaunchError::Cancelled) => {
                    let _ = self.ports.release(CENTER_INSTANCE_ID);
                    let _ = self.center.set_fault(Some(bin_config::FAULT_NEEDS_ADMIN));
                    self.center_desired = Some(false);
                    return self.center_status();
                }
                Err(err) => {
                    let _ = self.ports.release(CENTER_INSTANCE_ID);
                    return Err(map_helper_failure(err));
                }
            }
        }

        let log_path = self
            .paths()
            .center_logs_dir()
            .join(format!("core-{}.log", log_stamp(&now_iso8601())));

        let spec = LaunchSpec {
            instance_id: CENTER_INSTANCE_ID.into(),
            kind: InstanceKind::Relay,
            kernel: install,
            core_toml: None,
            log_path: log_path.clone(),
            ports,
            hostname: username.clone(),
            detach,
            center: Some(CenterLaunch {
                config_server_url,
                machine_id,
            }),
        };
        let plan = LaunchPlan::build(&spec);
        let mut proc = LaunchedProcess::spawn(&plan, ports.rpc)?;

        // 与实例启动相同的秒退探测：缺 DLL / 参数不支持会在几百毫秒内退出。
        std::thread::sleep(Duration::from_millis(350));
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
            let _ = self.ports.release(CENTER_INSTANCE_ID);
            let _ = self.center.clear_runtime();
            // 能走到这里说明当前进程自身已提权；避免把 TUN 初始化失败误报为缺少权限。
            let (code, hint) = classify_early_exit(&log_tail, true, exit);
            return Err(InstanceError::Preflight { code, hint });
        }

        self.center.set_runtime(proc.pid(), ports.rpc)?;
        if detach {
            // 分离式：Job 未启用 KILL_ON_JOB_CLOSE，丢弃句柄后内核继续运行，
            // 之后靠落盘 pid 管理（与 `instance start` 相同）。
            drop(proc);
        } else {
            self.center_process = Some(proc);
        }
        // 「保持连接」的意图由调用方决定：关闭“进入房间后断线自动重连”时
        // 手动连接一次，内核退出后不应再被监督线程拉起。
        //
        // 退避计数**不在这里清零**：要等内核活满 `CENTER_STABLE_UPTIME`
        // 才认为连稳，否则崩溃循环会被每 2 秒一次的自动重连放大。
        self.center_started_at = Some(SystemTime::now());
        self.center_status()
    }

    /// 用户进入房间后连接：按「自动重连」设置决定这轮连接是否保持（断线后重连）。
    pub fn center_connect_manual(&mut self, detach: bool) -> Result<CenterStatus> {
        let auto = self
            .store
            .global()
            .map(|global| global.auto_connect)
            .unwrap_or(true);
        self.center_desired = Some(auto);
        self.center_retry.reset();
        match self.center_connect_with_elevation(detach, true) {
            Ok(status) => {
                if !status.running && status.needs_admin {
                    self.center_desired = Some(false);
                }
                Ok(status)
            }
            Err(err) => {
                if is_permanent_center_error(&err) {
                    self.center_desired = Some(false);
                    self.center_retry.reset();
                }
                Err(err)
            }
        }
    }

    /// 断开中心。幂等：没连接时返回未连接状态。
    ///
    /// 用户主动断开即放弃「保持连接」：监督线程不会在本轮运行中重新拉起，
    /// 除非用户再次手动连接或重启客户端。
    pub fn center_disconnect(&mut self, grace_ms: u64) -> Result<CenterStatus> {
        self.center_desired = Some(false);
        self.center_retry.reset();
        self.center_started_at = None;
        let elevated = self.center_elevated.take();
        let had_elevated = elevated.is_some();
        if let Some(mut proc) = self.center_process.take() {
            proc.stop(grace_ms)?;
        }
        if let Some(session) = elevated {
            let helper_pid = session.helper_pid;
            drop(session);
            // 助手收到断连后最多等待 400ms 再强杀内核，并额外等待内核退出最多 2 秒。
            let deadline = Instant::now() + Duration::from_millis(grace_ms.saturating_add(2_500));
            while Instant::now() < deadline && is_pid_alive(helper_pid) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        let identity = self.center.load()?;
        if !had_elevated && identity.runtime_pid != 0 && is_pid_alive(identity.runtime_pid) {
            terminate_pid(identity.runtime_pid)
                .map_err(|e| InstanceError::Other(format!("停止中心内核失败：{e}")))?;
            let deadline = Instant::now() + Duration::from_millis(2_000);
            while Instant::now() < deadline && is_pid_alive(identity.runtime_pid) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        let _ = self.ports.release(CENTER_INSTANCE_ID);
        self.center.clear_runtime()?;
        // 用户主动断开后不再保留上一次的故障提示。
        let _ = self.center.set_fault(None);
        self.center_status()
    }

    /// 是否有中心内核在跑。返回 `(pid, rpc_port)`。
    fn center_live(&mut self) -> Option<(u32, u16)> {
        if let Some(proc) = self.center_process.as_mut() {
            if proc.try_wait().is_none() {
                return Some((proc.pid(), proc.rpc_port()));
            }
            self.center_process = None;
        }
        if self.center_elevated.is_some() {
            let live = self
                .center_elevated
                .as_ref()
                .filter(|session| session.is_alive())
                .map(|session| (session.core_pid, session.rpc_port));
            if live.is_some() {
                return live;
            }
            self.center_elevated = None;
        }
        let identity = self.center.load().ok()?;
        if identity.runtime_pid != 0 && is_pid_alive(identity.runtime_pid) {
            Some((identity.runtime_pid, identity.runtime_rpc_port))
        } else {
            None
        }
    }

    /// 「进入房间后自动重连」开关变化时同步本轮的保持意图。
    ///
    /// 打开：若内核正在运行则重新允许断线重连；若当前空闲则保持空闲，等用户进入
    /// 房间再连接。关闭：当前连接不打断，但之后不再重连。
    pub fn center_apply_auto_connect(&mut self, enabled: bool) {
        self.center_desired = if enabled {
            if self.center_live().is_some() {
                Some(true)
            } else {
                None
            }
        } else {
            Some(false)
        };
        self.center_retry.reset();
    }

    /// 断线自动重连的一次监督（由后台线程周期调用）。
    ///
    /// 只处理用户已经进入房间、允许重连但内核未在运行的情形：运行中的 TUN 永久失败仍交给
    /// [`Self::center_status`] 识别并留下故障码，避免自动重连把故障掩盖成
    /// 无限重启。仅登录、启动客户端或切换「自动重连」开关都不会让本函数拉起内核；
    /// 用户主动断开后 `center_desired` 为假，同样不会拉起。
    pub fn center_supervise(&mut self, detach: bool) -> Result<CenterSupervise> {
        // 运行中：走现有健康检查（会清掉失效 pid；TUN 失败时自动断开并落故障码）。
        if self.center_live().is_some() {
            let _ = self.center_status();
            // 活满稳定期才清退避：短命内核的连续重启必须继续放大间隔。
            let stable = self
                .center_started_at
                .map(|started| {
                    SystemTime::now()
                        .duration_since(started)
                        .map_or(true, |uptime| uptime >= CENTER_STABLE_UPTIME)
                })
                .unwrap_or(true);
            if stable {
                self.center_started_at = None;
                self.center_retry.reset();
            }
            return Ok(CenterSupervise::Idle);
        }

        // 没有活进程：顺手清掉落盘 runtime_pid。否则 pid 被系统复用时，
        // `center_connect` 会把它误判成「已连接」而永远不再重连。
        let _ = self.center_status();

        let identity = self.center.load()?;
        if !identity.logged_in() {
            self.center_desired = None;
            self.center_retry.reset();
            return Ok(CenterSupervise::Idle);
        }

        // 上一次因 TUN 创建失败而中断：没有管理员权限时重试没有意义。
        // 提权后清掉故障，让本轮监督重新尝试。
        if identity.needs_admin() {
            if !is_elevated() {
                return Ok(CenterSupervise::Idle);
            }
            let _ = self.center.set_fault(None);
        }

        // `None` 表示本次进程里用户还没进入过可连接房间（启动/登录/重新打开设置
        // 都是这个状态）。只有 `center_connect_manual` 才把它置成 `Some(true)`。
        // 这里绝不能因为登录态或 auto_connect 开关自行拉起内核。
        if self.center_desired != Some(true) {
            return Ok(CenterSupervise::Idle);
        }

        let now = SystemTime::now();
        // 内核没活到稳定期就退出：按一次失败计入退避，避免 2 秒级崩溃循环。
        if let Some(started) = self.center_started_at.take() {
            if now.duration_since(started).unwrap_or_default() < CENTER_STABLE_UPTIME {
                self.center_retry.fail(now);
            }
        }
        if !self.center_retry.ready(now) {
            return Ok(CenterSupervise::Idle);
        }

        match self.center_connect_with_elevation(detach, false) {
            // `center_status` 可能在连接收尾时发现 TUN 创建失败并主动断开；
            // 这种「连上又立刻掉线」不对外报连接成功。
            Ok(status) if status.running => Ok(CenterSupervise::Connected(status)),
            Ok(_) => Ok(CenterSupervise::Idle),
            Err(err) => {
                if matches!(&err, InstanceError::AlreadyRunning(_)) {
                    // 另一条命令刚好拉起内核：当作已连接，不报故障。
                    self.center_retry.reset();
                    return Ok(CenterSupervise::Idle);
                }
                let reason = err.to_string();
                if is_permanent_center_error(&err) {
                    self.center_desired = if matches!(&err, InstanceError::CenterNotLoggedIn) {
                        // 会话失效：清掉连接意图；重新登录后仍需用户再次进入
                        // 可连接房间，才会按设置恢复自动重连。
                        None
                    } else {
                        Some(false)
                    };
                    self.center_retry.reset();
                    Ok(CenterSupervise::Stopped { reason })
                } else {
                    let delay = self.center_retry.fail(now);
                    Ok(CenterSupervise::Retrying {
                        attempt: self.center_retry.attempts,
                        delay,
                        reason,
                    })
                }
            }
        }
    }

    /// 最新一份中心内核日志（按修改时间）。
    fn newest_center_log(&self) -> Option<std::path::PathBuf> {
        let dir = self.paths().center_logs_dir();
        let mut newest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("log") {
                continue;
            }
            let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            if newest.as_ref().map_or(true, |(t, _)| modified > *t) {
                newest = Some((modified, path));
            }
        }
        newest.map(|(_, path)| path)
    }

    /// 中心内核日志尾部是否出现 TUN 适配器创建失败。
    ///
    /// 只看最后一个日志文件的尾部 64 KiB：失败会立刻重复出现，不需要读全文件。
    fn center_log_tun_failure(&self) -> bool {
        let Some(path) = self.newest_center_log() else {
            return false;
        };
        const TAIL: u64 = 64 * 1024;
        let Ok(mut file) = std::fs::File::open(&path) else {
            return false;
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        use std::io::{Read, Seek, SeekFrom};
        if file.seek(SeekFrom::Start(len.saturating_sub(TAIL))).is_err() {
            return false;
        }
        let mut buf = Vec::with_capacity(TAIL as usize);
        let _ = file.take(TAIL).read_to_end(&mut buf);
        tun_failure_in_log(&String::from_utf8_lossy(&buf))
    }

    // -- 查询 ---------------------------------------------------------------

    pub fn list(&self) -> Result<Vec<InstanceConfig>> {
        Ok(self.store.list_instances()?)
    }

    pub fn get(&self, id: &str) -> Result<InstanceConfig> {
        Ok(self.store.instance(id)?)
    }

    pub fn status(&self, id: &str) -> Result<InstanceStatus> {
        let cfg = self.store.instance(id)?;
        Ok(self.reconcile(&cfg))
    }

    /// 把「内存状态 + 落盘 pid + 真实进程」三方对齐后再给出状态。
    ///
    /// 分离式拉起（CLI `instance start`）后宿主退出，`statuses` 是空的；
    /// 若只看内存缓存，另一个 CLI / 新的桌面壳会把「内核在跑」报成「已创建」。
    /// 反过来，内存里写着 Running 但句柄和落盘 pid 都不在了，也不能继续报运行中。
    fn reconcile(&self, cfg: &InstanceConfig) -> InstanceStatus {
        let mut st = self
            .statuses
            .get(&cfg.id)
            .cloned()
            .unwrap_or_else(|| {
                let mut s = InstanceStatus::new(&cfg.id, &cfg.kernel_version, now_iso8601());
                // 落盘 rpc_port 非零 = 启动过；没有活进程就是已停止，不是从未创建。
                if cfg.runtime.rpc_port != 0 {
                    s.state = InstanceState::Stopped;
                }
                s
            });

        match self.effective_running(&cfg.id) {
            Some(run) => {
                // 观测口径：进程活着即 Running。状态机不允许 Created→Running，
                // 这里是跨进程恢复显示，直接落位。
                if st.state != InstanceState::Running {
                    st.state = InstanceState::Running;
                    st.fault = None;
                    st.rpc_unreachable = false;
                }
                st.pid = Some(run.pid);
                st.rpc_port = run.rpc_port;
            }
            None => {
                if st.state == InstanceState::Running {
                    // 状态说在跑，但句柄和落盘 pid 都不在了。
                    st.state = InstanceState::Stopped;
                    st.pid = None;
                    st.rpc_unreachable = false;
                    st.since = now_iso8601();
                }
                if st.rpc_port == 0 {
                    st.rpc_port = cfg.runtime.rpc_port;
                }
            }
        }
        st
    }

    pub fn running_info(&self, id: &str) -> Option<RunningInfo> {
        if let Some(p) = self.running.get(id) {
            return Some(RunningInfo {
                pid: p.pid(),
                rpc_port: p.rpc_port(),
                log_path: p.log_path().to_path_buf(),
                job_attached: p.job_warning().is_none(),
            });
        }
        // 分离式拉起 / 上次宿主残留：按落盘 pid 判定。
        self.effective_running(id)
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.running.contains_key(id) || self.effective_running(id).is_some()
    }

    /// 当前在跑的实例 id（按字母序，保证轮询顺序稳定）。
    /// 含本进程托管的 + 分离式拉起仍存活的（按落盘 pid）。
    pub fn running_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.running.keys().cloned().collect();
        if let Ok(list) = self.store.list_instances() {
            for cfg in list {
                if self.running.contains_key(&cfg.id) {
                    continue;
                }
                if cfg.runtime.pid != 0 && is_pid_alive(cfg.runtime.pid) {
                    ids.push(cfg.id.clone());
                }
            }
        }
        ids.sort();
        ids.dedup();
        ids
    }

    /// 参与 1Hz 轮询的实例：正在运行的 + 退避窗口里等着重拉的。
    ///
    /// 后者没有进程句柄，[`Self::running_ids`] 看不见它们；如果轮询只按
    /// running_ids 走，崩溃实例永远等不到重启那一拍。
    pub fn poll_ids(&self) -> Vec<String> {
        let mut ids = self.running_ids();
        for (id, track) in &self.restarts {
            if track.due.is_some() && !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        ids.sort();
        ids.dedup();
        ids
    }

    /// 是否正处在退避窗口里等重拉。
    ///
    /// 这段时间实例没有进程，控制面采样必然失败——轮询要跳过采样，
    /// 否则每一拍都会给用户推一条「控制面不可达」的假故障。
    pub fn awaiting_restart(&self, id: &str) -> bool {
        self.restarts.get(id).is_some_and(|t| t.due.is_some())
    }

    /// 实际在跑的运行时信息：优先本进程句柄，其次落盘 pid（分离式拉起）。
    fn effective_running(&self, id: &str) -> Option<RunningInfo> {
        if let Some(p) = self.running.get(id) {
            return Some(RunningInfo {
                pid: p.pid(),
                rpc_port: p.rpc_port(),
                log_path: p.log_path().to_path_buf(),
                job_attached: p.job_warning().is_none(),
            });
        }
        let cfg = self.store.instance(id).ok()?;
        if cfg.runtime.pid != 0
            && cfg.runtime.rpc_port != 0
            && is_pid_alive(cfg.runtime.pid)
        {
            Some(RunningInfo {
                pid: cfg.runtime.pid,
                rpc_port: cfg.runtime.rpc_port,
                log_path: self.store.paths().logs_dir(&cfg.id),
                job_attached: false,
            })
        } else {
            None
        }
    }

    /// 清掉落盘 pid（进程已退出或被本进程收割后调用）。
    fn clear_persisted_pid(&self, id: &str) {
        if let Ok(mut cfg) = self.store.instance(id) {
            if cfg.runtime.pid != 0 {
                cfg.runtime.pid = 0;
                let _ = self.store.save_instance(&cfg);
            }
        }
    }

    /// 最近一次采样得到的 peer 快照（拓扑页首帧渲染用）。
    pub fn peers_snapshot(&self, id: &str) -> Vec<PeerSnapshot> {
        self.peers
            .get(id)
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default()
    }

    /// 丢弃某个实例的观测缓存（重启后旧计数不应继续参与速率计算）。
    pub fn forget_observations(&mut self, id: &str) {
        self.peers.remove(id);
        self.topo_last_full.remove(id);
    }

    /// 轮换网络密钥。实例运行中不允许调用——`core.toml` 已被读取。
    pub fn rotate_secret(&mut self, id: &str, network_secret: &str) -> Result<InstanceConfig> {
        if network_secret.trim().is_empty() {
            return Err(InstanceError::Preflight {
                code: FaultCode::SecretUnavailable,
                hint: "network secret must not be empty".into(),
            });
        }
        if self.running.contains_key(id) {
            return Err(InstanceError::AlreadyRunning(id.to_string()));
        }
        let mut cfg = self.store.instance(id)?;
        let secret_ref = self.secrets.put(&cfg.id.clone(), network_secret)?;
        cfg.network.secret_ref = secret_ref.to_string();
        self.store.save_instance(&cfg)?;
        Ok(cfg)
    }

    // -- 创建 ---------------------------------------------------------------

    /// 写入密钥并落盘实例。密钥缺失直接拒绝，绝不明文写进 `.bin.toml`。
    pub fn create(&mut self, mut cfg: InstanceConfig, network_secret: &str) -> Result<InstanceConfig> {
        if bin_config::CENTER_ONLY && !cfg.peers.is_empty() {
            return Err(InstanceError::CenterOnly(
                "客户端只能使用中心下发的服务器，不能手动填写 peer".into(),
            ));
        }
        // 中心构建里本地实例也不允许带 peer（防御旧配置 / 其它入口）。
        if bin_config::CENTER_ONLY {
            cfg.peers.clear();
        }
        if network_secret.trim().is_empty() {
            return Err(InstanceError::Preflight {
                code: FaultCode::SecretUnavailable,
                hint: "network secret must not be empty".into(),
            });
        }
        let secret_ref = self.secrets.put(&cfg.id.clone(), network_secret)?;
        cfg.network.secret_ref = secret_ref.to_string();
        self.store.create_instance(&cfg)?;
        Ok(cfg)
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        if self.running.contains_key(id) {
            self.stop(id, 1_500)?;
        }
        if let Ok(cfg) = self.store.instance(id) {
            if let Ok(r) = SecretRef::parse(&cfg.network.secret_ref) {
                let _ = self.secrets.delete(&r);
            }
        }
        let _ = self.ports.release(id);
        self.statuses.remove(id);
        self.peers.remove(id);
        self.restarts.remove(id);
        self.store.delete_instance(id)?;
        Ok(())
    }

    // -- 生命周期 -----------------------------------------------------------

    /// `detach = true`：分离式拉起（CLI `instance start`），内核不随本进程退出被收割。
    /// `detach = false`：宿主强绑定（桌面壳），宿主被强杀时内核一起走。
    pub fn start(&mut self, id: &str, detach: bool) -> Result<InstanceStatus> {
        if self.is_running(id) {
            return Err(InstanceError::AlreadyRunning(id.to_string()));
        }
        // 手动启动重新计数：用户按了「启动」，就不该再背着上一次的崩溃链。
        self.restarts.remove(id);

        let cfg = self.store.instance(id)?;
        let mut status = self.status_or_new(&cfg);
        status.transition(InstanceState::Starting, now_iso8601());

        match self.start_inner(&cfg, &mut status, detach) {
            Ok(()) => {
                status.transition(InstanceState::Running, now_iso8601());
                status.restart_count = 0;
                self.restarts.insert(
                    id.to_string(),
                    RestartTrack {
                        attempts: 0,
                        due: None,
                        since: Instant::now(),
                        detach,
                    },
                );
                self.statuses.insert(id.to_string(), status.clone());
                Ok(status)
            }
            Err(e) => {
                let code = e.fault_code();
                status.fail(code, now_iso8601());
                self.statuses.insert(id.to_string(), status);
                Err(e)
            }
        }
    }

    fn start_inner(
        &mut self,
        cfg: &InstanceConfig,
        status: &mut InstanceStatus,
        detach: bool,
    ) -> Result<()> {
        let version = KernelVersion::parse(&cfg.kernel_version)?;
        // 客户端只支持 EasyTier 2.7.1：旧配置在读取时已迁移，这里再拦一次，
        // 防止任何绕过配置层的入口拉起其它版本。
        if !version.is_supported() {
            return Err(InstanceError::Preflight {
                code: FaultCode::KernelUnsupported,
                hint: format!(
                    "客户端固定使用 EasyTier {}；请在内核中心安装该版本",
                    bin_config::REQUIRED_KERNEL_VERSION
                ),
            });
        }

        // 1) 内核必须存在且校验通过
        let mut install = self.kernels.require_verified(&version)?;

        // 2) 首次使用先做能力探测，之后按 manifest 走
        if install.manifest.capabilities.is_empty() {
            let _ = self.kernels.probe(&version);
            install = self.kernels.install(&version)?;
        }

        // 3) 解密密钥（失败即 E3002，不降级为明文）
        let secret_ref = SecretRef::parse(&cfg.network.secret_ref)?;
        let secret = self.secrets.get(&secret_ref)?;

        // 3b) TUN 要用 wintun 建虚拟网卡，Windows 上必须管理员；relay 不需要。
        //     不提前拦的话内核会在几十毫秒内 `Failed to create adapter` 秒退，
        //     上层却看到「运行中」——比直接报 E5001 难查得多。
        if cfg.kind == InstanceKind::Tun && !is_elevated() {
            return Err(InstanceError::Preflight {
                code: FaultCode::PermissionRequired,
                hint: "请以管理员身份运行 BinTierControl 后再启动 TUN 实例".into(),
            });
        }

        // 4) 取端口（持久化，重启后一致）
        let ports = self.ports.allocate(&cfg.id)?;

        // 5) 渲染 core.toml（只读生成物）
        let core_toml = self.store.write_core_toml(cfg, &secret)?;

        // 6) 落日志文件
        let log_path = self
            .store
            .paths()
            .logs_dir(&cfg.id)
            .join(format!("core-{}.log", log_stamp(&now_iso8601())));

        let spec = LaunchSpec {
            instance_id: cfg.id.clone(),
            kind: cfg.kind,
            kernel: install,
            core_toml: Some(core_toml),
            log_path,
            ports,
            hostname: cfg.hostname(),
            detach,
            // 本地实例不接中心隧道：本构建里唯一能访问外部服务器的是中心会话。
            center: None,
        };
        let plan = LaunchPlan::build(&spec);

        // 7) 拉起并绑定 Job Object
        let mut proc = LaunchedProcess::spawn(&plan, ports.rpc)?;

        // 7b) 秒退探测：TUN 适配器失败 / 端口占用等会在 ~100ms 内退出。
        //     不等这一刻就报 Running，用户只会看到「健康」然后凭空消失。
        std::thread::sleep(Duration::from_millis(350));
        if let Some(exit) = proc.try_wait() {
            let log_tail = std::fs::read_to_string(&spec.log_path)
                .unwrap_or_default()
                .lines()
                .rev()
                .take(12)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            let _ = self.ports.release(&cfg.id);
            let (code, hint) = classify_early_exit(&log_tail, is_elevated(), exit);
            return Err(InstanceError::Preflight { code, hint });
        }

        status.pid = Some(proc.pid());
        status.rpc_port = ports.rpc;

        // 8) 把实际端口与 pid 写回配置：端口保证下次启动一致，pid 让分离式
        //    拉起在宿主退出后仍可被 status / stop 识别。
        let mut persisted = cfg.clone();
        persisted.runtime.rpc_port = ports.rpc;
        persisted.runtime.pid = proc.pid();
        let _ = self.store.save_instance(&persisted);

        self.running.insert(cfg.id.clone(), proc);
        Ok(())
    }

    pub fn stop(&mut self, id: &str, grace_ms: u64) -> Result<InstanceStatus> {
        let cfg = self.store.instance(id)?;
        let mut status = self.status_or_new(&cfg);
        // 用户点了停止 = 放弃自动重启。退避窗口里也要能停得掉。
        let had_pending_restart = self.restarts.remove(id).is_some();
        status.transition(InstanceState::Stopping, now_iso8601());

        // 本进程托管：走句柄（先宽限再强杀）。
        if let Some(mut proc) = self.running.remove(id) {
            let stopped = proc.stop(grace_ms);
            let _ = self.ports.release(id);
            self.clear_persisted_pid(id);

            return match stopped {
                Ok(()) => {
                    status.transition(InstanceState::Stopped, now_iso8601());
                    self.statuses.insert(id.to_string(), status.clone());
                    Ok(status)
                }
                Err(e) => {
                    let err = InstanceError::from(e);
                    let code = err.fault_code();
                    status.fail(code, now_iso8601());
                    self.statuses.insert(id.to_string(), status);
                    Err(err)
                }
            };
        }

        // 分离式 / 跨进程：按落盘 pid 强杀。
        if self.effective_running(id).is_some() {
            let pid = cfg.runtime.pid;
            let _ = terminate_pid(pid);
            let deadline = Instant::now() + Duration::from_millis(grace_ms.max(500));
            while Instant::now() < deadline && is_pid_alive(pid) {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = self.ports.release(id);
            self.clear_persisted_pid(id);
            if is_pid_alive(pid) {
                // 没有 StopTimeout 码：强杀失败归到 LaunchFailed（E2001，进程生命周期）。
                status.fail(FaultCode::LaunchFailed, now_iso8601());
                self.statuses.insert(id.to_string(), status);
                return Err(InstanceError::Other(format!(
                    "kernel pid {pid} still alive after terminate"
                )));
            }
            status.transition(InstanceState::Stopped, now_iso8601());
            self.statuses.insert(id.to_string(), status.clone());
            return Ok(status);
        }

        if had_pending_restart {
            status.transition(InstanceState::Stopped, now_iso8601());
            self.statuses.insert(id.to_string(), status.clone());
            return Ok(status);
        }

        Err(InstanceError::NotRunning(id.to_string()))
    }

    /// 轮询子进程。返回 `Some(status)` 表示这一刻状态有变化、需要上报。
    ///
    /// 三个来源：进程退出、退避窗口到点该重拉、重拉失败后又排了一轮。
    pub fn tick(&mut self, id: &str) -> Option<InstanceStatus> {
        if let Some(proc) = self.running.get_mut(id) {
            let exit: ExitStatus = match proc.try_wait() {
                Some(e) => e,
                None => {
                    // 稳定跑过窗口后清零崩溃计数：不清的话，实例恢复后
                    // 「自动重启 N 次」这个徽标会挂着一条早已过期的旧账。
                    // 这里只改内存里的 status，不返回 Some —— 下一拍采样时的
                    // push_status 会看到差异并补发一次 instance 事件；
                    // 返回 Some 会连带把 metrics ring 清空，曲线会闪断。
                    let window = BackoffPolicy::default().stability_window_ms();
                    if let Some(t) = self.restarts.get_mut(id) {
                        if t.attempts > 0 && t.since.elapsed().as_millis() as u64 >= window {
                            t.attempts = 0;
                            if let Some(st) = self.statuses.get_mut(id) {
                                st.restart_count = 0;
                            }
                        }
                    }
                    return None;
                }
            };

            let _ = self.ports.release(id);
            self.running.remove(id);
            self.clear_persisted_pid(id);

            let status = self
                .statuses
                .get(id)
                .cloned()
                .unwrap_or_else(|| InstanceStatus::new(id, "", now_iso8601()));

            if exit.success() {
                // 正常退出是内核自己的决定（比如收到停止信号），不重启。
                self.restarts.remove(id);
                let mut status = status;
                status.transition(InstanceState::Stopped, now_iso8601());
                status.restart_count = 0;
                self.statuses.insert(id.to_string(), status.clone());
                return Some(status);
            }
            return Some(self.on_crash(id, status));
        }

        // 退避窗口到点：重拉。**这一步必须在 running 分支之外**，否则实例没了
        // 句柄就永远等不到下一拍，「自动重启」等于没写。
        if self
            .restarts
            .get(id)
            .and_then(|t| t.due)
            .is_some_and(|due| Instant::now() >= due)
        {
            return Some(self.restart_now(id));
        }

        // 分离式 / 跨进程：按落盘 pid 判活。还活着 -> 无事可报；死了 -> 回收。
        let cfg = self.store.instance(id).ok()?;
        if cfg.runtime.pid == 0 {
            return None;
        }
        if is_pid_alive(cfg.runtime.pid) {
            return None;
        }
        let _ = self.ports.release(id);
        self.clear_persisted_pid(id);
        let mut status = self
            .statuses
            .get(id)
            .cloned()
            .unwrap_or_else(|| InstanceStatus::new(id, &cfg.kernel_version, now_iso8601()));
        // 分离式拿不到退出码，按正常退出处理；异常迹象看内核日志。
        status.transition(InstanceState::Stopped, now_iso8601());
        self.statuses.insert(id.to_string(), status.clone());
        Some(status)
    }

    /// 进程异常退出：按 1s→2s→4s→8s→16s 排队重拉，第 5 次仍失败才放弃。
    ///
    /// 放弃时落 `E2003` 而不是原错误码：用户要的信息是「它一直在崩，我不再
    /// 无限重试了」，具体原因在日志里。
    fn on_crash(&mut self, id: &str, mut status: InstanceStatus) -> InstanceStatus {
        let policy = BackoffPolicy::default();
        let (prev_attempts, ran_ms, detach) = match self.restarts.get(id) {
            Some(t) => (t.attempts, t.since.elapsed().as_millis() as u64, t.detach),
            None => (0, 0, false),
        };
        let plan = policy.plan_after_crash(prev_attempts, ran_ms);
        status.restart_count = plan.attempts;
        status.pid = None;

        match plan.decision.action {
            Action::Restart => {
                // 退避期间显示「启动中」：用户没点停止，内核马上会回来。
                status.transition(InstanceState::Starting, now_iso8601());
                self.restarts.insert(
                    id.to_string(),
                    RestartTrack {
                        attempts: plan.attempts,
                        due: Some(Instant::now() + Duration::from_millis(plan.decision.delay_ms)),
                        since: Instant::now(),
                        detach,
                    },
                );
            }
            Action::GiveUp => {
                self.restarts.remove(id);
                status.fail(FaultCode::CrashLoop, now_iso8601());
            }
        }

        self.statuses.insert(id.to_string(), status.clone());
        status
    }

    /// 执行一次计划中的重拉。失败会自动排下一轮（间隔翻倍）。
    fn restart_now(&mut self, id: &str) -> InstanceStatus {
        let detach = self.restarts.get(id).map(|t| t.detach).unwrap_or(false);
        if let Some(t) = self.restarts.get_mut(id) {
            // 先摘掉待办；失败时由 `on_crash` 重新排期，避免同一拍被重入。
            t.due = None;
        }

        let cfg = match self.store.instance(id) {
            Ok(c) => c,
            // 退避期间实例被删了：清账，不再重试。
            Err(_) => {
                self.restarts.remove(id);
                let mut status = InstanceStatus::new(id, "", now_iso8601());
                status.fail(FaultCode::CrashLoop, now_iso8601());
                self.statuses.insert(id.to_string(), status.clone());
                return status;
            }
        };

        let mut status = self.status_or_new(&cfg);
        status.transition(InstanceState::Starting, now_iso8601());
        match self.start_inner(&cfg, &mut status, detach) {
            Ok(()) => {
                status.transition(InstanceState::Running, now_iso8601());
                status.restart_count = self.restarts.get(id).map(|t| t.attempts).unwrap_or(0);
                if let Some(t) = self.restarts.get_mut(id) {
                    t.since = Instant::now();
                }
                self.statuses.insert(id.to_string(), status.clone());
                status
            }
            // 重拉失败与「跑起来又崩」共用一个计数：下一次间隔翻倍。
            Err(_) => self.on_crash(id, status),
        }
    }

    // -- 控制面 -------------------------------------------------------------

    /// 为运行中的实例构造 CLI 客户端（端点来自分配结果，不猜端口）。
    ///
    /// 分离式拉起后 `self.running` 在新进程里是空的，必须走 `running_info`
    /// （内存句柄优先，其次落盘 pid + rpc_port），否则 `peers`/`sample` 会把
    /// 「内核在跑」误报成 NotRunning。
    pub fn cli_client(&self, id: &str) -> Result<CliClient> {
        let info = self
            .running_info(id)
            .ok_or_else(|| InstanceError::NotRunning(id.to_string()))?;
        let cfg = self.store.instance(id)?;
        let version = KernelVersion::parse(&cfg.kernel_version)?;
        let install = self.kernels.install(&version)?;
        Ok(CliClient::new(
            install.cli_path(),
            RpcEndpoint::localhost(info.rpc_port),
        ))
    }

    /// 采一次拓扑并产出增量 + 流量计数。
    pub fn sample(&mut self, id: &str) -> Result<TopologySample> {
        let client = self.cli_client(id)?;

        let peers = client.peers().map_err(|e| {
            if e.is_not_ready() {
                if let Some(s) = self.statuses.get_mut(id) {
                    s.mark_rpc_unreachable();
                }
                InstanceError::Preflight {
                    code: FaultCode::RpcUnreachable,
                    hint: e.to_string(),
                }
            } else {
                InstanceError::Other(e.to_string())
            }
        })?;

        let prev = self.peers.get(id).cloned().unwrap_or_default();
        // 每 3 秒强制全量 upsert 一次：否则 peer 长期不变时 diff 为空，
        // 拓扑上的延迟/链路就不再刷新，看起来像「冻住」。
        const TOPO_FULL_REFRESH: Duration = Duration::from_secs(3);
        let force_full = self
            .topo_last_full
            .get(id)
            .map(|t| t.elapsed() >= TOPO_FULL_REFRESH)
            .unwrap_or(true);
        if force_full {
            self.topo_last_full.insert(id.to_string(), Instant::now());
        }
        let (next, diff) = diff_peers(&prev, &peers, force_full);

        // 远端 peer 的延迟：本机那条恒为 "-"，不参与平均。
        let mut lat_sum = 0.0f64;
        let mut lat_n = 0usize;
        for p in peers.iter().filter(|p| !p.is_self) {
            if let Some(l) = p.latency_ms.filter(|v| v.is_finite() && *v >= 0.0) {
                lat_sum += l;
                lat_n += 1;
            }
        }

        // 流量优先取自 `stats` 的单调计数器；取不到才退化为链路估算。
        let (rx_bytes, tx_bytes, traffic_source) = match client.traffic() {
            Ok(c) if !c.is_empty() => (c.total_rx(), c.total_tx(), TrafficSource::Stats),
            _ => {
                let mut rx = 0u64;
                let mut tx = 0u64;
                for p in peers.iter().filter(|p| !p.is_self) {
                    rx = rx.saturating_add(p.rx_bytes.unwrap_or(0));
                    tx = tx.saturating_add(p.tx_bytes.unwrap_or(0));
                }
                if rx == 0 && tx == 0 {
                    (0, 0, TrafficSource::None)
                } else {
                    (rx, tx, TrafficSource::PeerFallback)
                }
            }
        };

        self.peers.insert(id.to_string(), next);

        if let Some(s) = self.statuses.get_mut(id) {
            s.mark_rpc_ok();
        }
        Ok(TopologySample {
            diff,
            rx_bytes,
            tx_bytes,
            latency_ms: if lat_n == 0 {
                None
            } else {
                Some(lat_sum / lat_n as f64)
            },
            traffic_source,
        })
    }

    /// 只关心拓扑增量的旧入口。
    pub fn sample_topology(&mut self, id: &str) -> Result<TopologyDiff> {
        self.sample(id).map(|s| s.diff)
    }

    /// 启动前置检查，返回会让启动失败的问题清单。
    pub fn preflight(&self, id: &str) -> Result<Vec<FaultCode>> {
        let cfg = self.store.instance(id)?;
        let mut issues = Vec::new();

        let version = match KernelVersion::parse(&cfg.kernel_version) {
            Ok(v) => Some(v),
            Err(_) => {
                issues.push(FaultCode::KernelUnsupported);
                None
            }
        };
        if let Some(v) = version {
            if !v.is_supported() {
                issues.push(FaultCode::KernelUnsupported);
            } else if !self.kernels.is_installed(&v) {
                issues.push(FaultCode::KernelMissing);
            } else if self.kernels.verify(&v).map(|r| !r.is_ok()).unwrap_or(true) {
                issues.push(FaultCode::KernelChecksumMismatch);
            }
        }

        match SecretRef::parse(&cfg.network.secret_ref) {
            Ok(r) if self.secrets.get(&r).is_err() => issues.push(FaultCode::SecretUnavailable),
            Err(_) => issues.push(FaultCode::SecretUnavailable),
            _ => {}
        }

        if cfg.kind == InstanceKind::Tun && !is_elevated() {
            issues.push(FaultCode::PermissionRequired);
        }

        if let Ok(all) = self.store.list_instances() {
            if detect_subnet_conflicts(&all)
                .iter()
                .any(|(a, b)| a == id || b == id)
            {
                issues.push(FaultCode::SubnetConflict);
            }
        }

        // 端口冲突必须自己拦：内核秒退后只会留下 E2001「进程启动失败」，
        // 用户看到的是「点启动没反应」，看不出是端口撞了。
        if self.effective_running(id).is_none() && self.listener_port_taken(&cfg) {
            issues.push(FaultCode::PortConflict);
        }

        Ok(issues)
    }

    /// 监听端口是否被「另一个运行中的实例」或本机其它进程占用。
    ///
    /// 两级判断：先查自己的实例表（准且能给出交叉提示），再探系统端口
    /// （覆盖「被别的软件占了」这种情况）。`0` 表示关闭监听，不算占用。
    fn listener_port_taken(&self, cfg: &InstanceConfig) -> bool {
        let mut mine: Vec<u16> = [cfg.listeners.tcp, cfg.listeners.udp, cfg.listeners.wg]
            .into_iter()
            .filter(|p| *p != 0)
            .collect();
        // proxy 型的 SOCKS5 端口同样是本机监听，一并纳入占用检查。
        if let Some(p) = cfg.socks5_port.filter(|p| *p != 0) {
            mine.push(p);
        }
        if mine.is_empty() {
            return false;
        }

        if let Ok(all) = self.store.list_instances() {
            for other in all.iter().filter(|o| o.id != cfg.id) {
                // 只有真的在跑的实例才持着端口；已停止的不算冲突。
                if self.effective_running(&other.id).is_none() {
                    continue;
                }
                let theirs = [
                    other.listeners.tcp,
                    other.listeners.udp,
                    other.listeners.wg,
                    other.socks5_port.unwrap_or(0),
                ];
                if mine.iter().any(|p| theirs.contains(p)) {
                    return true;
                }
            }
        }

        mine.iter().any(|p| !port_bindable(*p))
    }

    fn status_or_new(&self, cfg: &InstanceConfig) -> InstanceStatus {
        self.reconcile(cfg)
    }
}

/// 真冲突 = 两个 `kind=tun` 实例用了**完全相同**的虚拟 IP。
///
/// 同 /24 不是冲突：EasyTier 组网里节点必须同网段不同主机号（.20/.21），
/// 早先按 /24 判冲突会把正常 mesh 全部误报成 E2004。
/// 同机多 TUN 的「路由已存在」只发生在 IP 相同时，与网段无关。
pub fn detect_subnet_conflicts(instances: &[InstanceConfig]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    // Tun 与 Proxy 都在本机持有虚拟网身份（Proxy 只是没建网卡），同 IP 同样冲突。
    let tunnelled: Vec<(&str, &str)> = instances
        .iter()
        .filter(|c| c.kind != InstanceKind::Relay)
        .filter_map(|c| c.network.ipv4.as_deref().map(|ip| (c.id.as_str(), ip)))
        .collect();

    for i in 0..tunnelled.len() {
        for j in (i + 1)..tunnelled.len() {
            if tunnelled[i].1 == tunnelled[j].1 {
                out.push((tunnelled[i].0.to_string(), tunnelled[j].0.to_string()));
            }
        }
    }
    out
}

/// 把 ISO 时间转成文件名安全片段（Windows 不允许 `:`）。
pub(crate) fn log_stamp(now: &str) -> String {
    now.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
}

/// 注册/登录前的本地校验（真正的校验在中心）。
/// 服务主机名：只接受 IPv4 字面量或 DNS 主机名，拒绝 URL、端口与路径。
fn valid_service_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

/// 服务快捷入口的前端校验：与中心保持一致，错误在本地就给出中文提示。
fn normalize_service_draft(
    draft: center_api::ServiceDraft,
) -> Result<center_api::ServiceDraft> {
    let network_id = draft.network_id.trim().to_string();
    if network_id.is_empty() {
        return Err(InstanceError::Other("请选择服务所在的房间".into()));
    }
    let name = draft.name.trim().to_string();
    if name.is_empty() {
        return Err(InstanceError::Other("服务名不能为空".into()));
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(InstanceError::Other("服务名需为 1..=64 个可见字符".into()));
    }
    let kind = draft.kind.trim().to_ascii_lowercase();
    if !matches!(
        kind.as_str(),
        "http" | "https" | "rdp" | "ssh" | "smb" | "custom"
    ) {
        return Err(InstanceError::Other("服务类型不正确".into()));
    }
    let host = draft.host.trim().to_string();
    if !valid_service_host(&host) {
        return Err(InstanceError::Other(
            "地址格式不正确（只支持主机名或 IPv4）".into(),
        ));
    }
    if kind != "custom" && draft.port == 0 {
        return Err(InstanceError::Other("端口需在 1 到 65535 之间".into()));
    }
    let username = draft.username.trim().to_string();
    if username.chars().count() > 64
        || (!username.is_empty()
            && !username
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
    {
        return Err(InstanceError::Other(
            "用户名需为字母、数字或 . _ -，最多 64 个字符".into(),
        ));
    }
    let note = draft.note.trim().to_string();
    if note.chars().count() > 200 || note.chars().any(char::is_control) {
        return Err(InstanceError::Other("备注最多 200 个字符".into()));
    }
    Ok(center_api::ServiceDraft {
        network_id,
        name,
        kind,
        host,
        port: draft.port,
        username,
        note,
    })
}

fn validate_center_credentials(username: &str, password: &str) -> Result<()> {
    bin_config::center::validate_username(username)?;
    if password.is_empty() {
        return Err(InstanceError::Other("中心密码不能为空".into()));
    }
    if password.chars().count() > 256 {
        return Err(InstanceError::Other("中心密码过长".into()));
    }
    Ok(())
}

/// 上报给中心的设备名。优先 Windows 计算机名，限制 32 字符 ASCII。

/// 秒退归因：把内核日志末尾翻成「故障码 + 一句可执行的下一步」。
///
/// 只读末尾十几行 —— 秒退时日志本来就短，读全量不会多出信息。
/// 单独抽成函数是为了能脱离进程启动做单测：这段文案用户会反复看到，
/// 判断错了比崩溃更难被发现。
///
/// `exit` 收 `Display` 而不是具体类型，`std::process::ExitStatus` 与测试里的
/// 裸数字都能直接传，不必为可测性多套一层转换。
pub(crate) fn classify_early_exit(
    log_tail: &str,
    elevated: bool,
    exit: impl std::fmt::Display,
) -> (FaultCode, String) {
    // 1) 虚拟网卡建不出来：TUN 实例最典型的秒退原因。
    if log_tail.contains("Failed to create adapter")
        || log_tail.contains("拒绝访问")
        || log_tail.contains("0x80070005")
    {
        let (code, hint) = if elevated {
            (
                FaultCode::TunNameInUse,
                "虚拟网卡创建失败：检查 wintun.dll 是否完整，或清理残留虚拟网卡",
            )
        } else {
            (
                FaultCode::PermissionRequired,
                "请以管理员身份运行 BinTierControl 后再启动 TUN 实例",
            )
        };
        return (code, format!("{hint}（exit={exit}）"));
    }

    // 2) 监听端口被占。中英文系统的文案不同，但 Windows 错误码 10048 是稳定的，
    //    所以除了英文原文再认 10048 与 `failed to listen` 这个固定前缀。
    let low = log_tail.to_lowercase();
    if low.contains("failed to listen")
        || low.contains("os error 10048")
        || low.contains("address already in use")
        || low.contains("only one usage of each socket address")
    {
        let hint = match listen_target(log_tail) {
            Some(addr) => format!("监听地址 {addr} 已被占用，在实例设置里换一个端口"),
            None => "监听端口已被占用，在实例设置里换一个端口".to_string(),
        };
        return (FaultCode::PortConflict, format!("{hint}（exit={exit}）"));
    }

    (
        FaultCode::LaunchFailed,
        format!("查看实例日志末尾定位崩溃原因（exit={exit}）"),
    )
}

/// 从 `failed to listen on tcp://0.0.0.0:11010` 里把监听地址抠出来。
///
/// 抠不到就返回 `None` —— 提示语退化成通用句子，绝不编造端口号。
fn listen_target(log_tail: &str) -> Option<String> {
    let line = log_tail.lines().find(|l| l.contains("failed to listen on"))?;
    let addr = line.split("failed to listen on").nth(1)?;
    let addr = addr.split_whitespace().next()?;
    let addr = addr.trim_end_matches([',', '.', ')']);
    if addr.is_empty() {
        None
    } else {
        Some(addr.to_string())
    }
}

/// TUN 适配器创建失败的日志特征（EasyTier 2.7.1 的英文文案稳定）。
///
/// 单次失败会打一条 `tun device error` 和两条 `Failed to create adapter`
/// （同一条实例失败日志里重复了两次）。至少连续失败两次才判定为权限问题，
/// 给内核一次重试机会，避免偶发的适配器占用被误杀。
fn tun_failure_in_log(text: &str) -> bool {
    text.matches("tun device error").count() >= 2
        || text.matches("Failed to create adapter").count() >= 4
}

/// 永久失败：重试不会自愈，必须由用户处理（重新登录、安装内核、改配置）。
///
/// 网络抖动、中心 5xx、进程拉起失败归为临时错误，按退避重试。
fn is_permanent_center_error(err: &InstanceError) -> bool {
    if matches!(
        err,
        InstanceError::CenterNotLoggedIn
            | InstanceError::Preflight { .. }
            | InstanceError::Kernel(_)
            | InstanceError::Config(_)
            | InstanceError::Other(_)
    ) {
        return true;
    }
    matches!(err, InstanceError::CenterApi(e) if e.is_permanent_rejection())
}

/// 从 RPC `node.config` 的 TOML 文本里只取 `instance_name`。
///
/// 完整配置包含 `network_secret` 等敏感字段，**不能**透传到展示层；
/// 这里只提取展示所需的网络名，其余内容一律丢弃。
fn parse_instance_name(config: &str) -> Option<String> {
    parse_config_value(config, "instance_name")
}

/// 从内核配置里取 `network_name`（房间的网络标识）。
fn parse_network_name(config: &str) -> Option<String> {
    parse_config_value(config, "network_name")
}

/// 只从 TOML 文本里取一个简单字符串键，其余内容（尤其是密钥）一律丢弃。
fn parse_config_value(config: &str, key: &str) -> Option<String> {
    config.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(key)?;
        let rest = rest.trim_start().strip_prefix('=')?.trim();
        let name = rest.trim_matches('"');
        (!name.is_empty() && name.chars().count() <= 128).then(|| name.to_string())
    })
}

/// 房间标识：配置里的 `network_name` 最准（与中心 `RoomInfo.network_name` 同源），
/// 其次 wrapper 的 `instance_name`，最后配置里的 `instance_name`。
///
/// 界面用它把运行态映射回房间卡片；都没有时返回 `None`，显示「未命名网络」。
fn node_instance_name(node: &NodeInfo) -> Option<String> {
    let config = node
        .raw
        .as_ref()
        .and_then(|v| v.get("config"))
        .and_then(serde_json::Value::as_str);
    config
        .and_then(parse_network_name)
        .or_else(|| node.inst_name.clone())
        .or_else(|| config.and_then(parse_instance_name))
}

/// `-n` 可用的实例名候选（去重）：wrapper 实例名 → 配置实例名 → 网络名。
///
/// `-i` 不可用时逐个尝试；实例名与网络名不一致时至少还有一个能命中。
fn node_selector_names(node: &NodeInfo) -> Vec<String> {
    let config = node
        .raw
        .as_ref()
        .and_then(|v| v.get("config"))
        .and_then(serde_json::Value::as_str);
    let mut names: Vec<String> = Vec::new();
    for candidate in [
        node.inst_name.clone(),
        config.and_then(parse_instance_name),
        config.and_then(parse_network_name),
    ] {
        if let Some(name) = candidate {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

/// 把一个实例的 RPC 采样映射成房间视图。只保留展示所需字段。
fn center_room_from(
    node: &NodeInfo,
    peers: Vec<PeerInfo>,
    traffic: &TrafficCounters,
    peers_sampled: bool,
    traffic_sampled: bool,
) -> CenterRoomNetwork {
    let peers: Vec<PeerSnapshot> = peers.iter().map(PeerSnapshot::from_peer).collect();
    CenterRoomNetwork {
        network_name: node_instance_name(node),
        virtual_ipv4: node.ipv4.clone(),
        peer_count: peers.len(),
        peers,
        rx_bytes: traffic.total_rx(),
        tx_bytes: traffic.total_tx(),
        peers_sampled,
        traffic_sampled,
    }
}

/// 依次尝试多个实例选择器，返回第一次成功的结果。
///
/// `-i` 只接受 UUID 形态的实例 id；上游若给了别的形态，`-n` 是兜底。
fn first_ok<T>(
    selectors: &[InstanceSelector<'_>],
    mut call: impl FnMut(InstanceSelector<'_>) -> bin_rpc::Result<T>,
) -> Option<T> {
    selectors.iter().copied().find_map(|sel| call(sel).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bin_config::PeerEntry;
    use std::time::UNIX_EPOCH;

    fn temp_paths() -> (BinPaths, std::path::PathBuf) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("bintier-mgr-{}-{}", std::process::id(), n));
        (BinPaths::with_base(&base), base)
    }

    fn config(name: &str, ip: Option<&str>) -> InstanceConfig {
        let mut cfg = InstanceConfig::new(name);
        cfg.network.name = name.to_string();
        cfg.network.secret_ref = format!("dpapi:{}", cfg.id);
        cfg.network.ipv4 = ip.map(str::to_string);
        cfg
    }

    fn session_fixture() -> center_api::SessionResp {
        center_api::SessionResp {
            token: "test-session-token".to_string(),
            username: "alice".to_string(),
            is_admin: false,
            config_server: "udp://127.0.0.1:22020".to_string(),
        }
    }

    fn profile_fixture() -> center_api::ProfileInfo {
        center_api::ProfileInfo {
            username: "alice".to_string(),
            is_admin: false,
            registered_at: Some("2026-01-02 03:04:05".to_string()),
            owned_rooms: 1,
            effective_max_owned_rooms: 5,
            room_remaining: 4,
            room_limit_source: "tier".to_string(),
            tier: center_api::ProfileTierInfo {
                tier_id: "plus".to_string(),
                name: "Plus".to_string(),
                description: "测试等级".to_string(),
                max_owned_rooms: 5,
                max_room_members: 20,
                allow_all_server_groups: true,
                ..Default::default()
            },
            tier_expires_at: Some(1_800_000_000),
            server_groups: Vec::new(),
        }
    }

    #[test]
    fn unchecked_login_keeps_token_in_memory_only() {
        let (paths, base) = temp_paths();
        let mut manager = InstanceManager::new(paths).unwrap();
        let status = manager.accept_login(session_fixture(), false).unwrap();
        assert!(status.logged_in);
        assert!(!status.remember_login);
        assert!(manager.center.load().unwrap().session_ref.is_none());
        assert!(manager.center_token().is_ok());

        let mut restarted =
            InstanceManager::new(BinPaths::with_base(&base)).unwrap();
        let status = restarted.center_status().unwrap();
        assert!(!status.logged_in, "未勾选保存的会话不得跨进程恢复");
        assert!(restarted.center_token().is_err());
        assert!(restarted.center.load().unwrap().session_ref.is_none());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn remembered_login_is_gated_until_center_validates_it() {
        let (paths, base) = temp_paths();
        let mut manager = InstanceManager::new(paths).unwrap();
        let status = manager.accept_login(session_fixture(), true).unwrap();
        assert!(status.logged_in);
        assert!(status.remember_login);

        let stored = manager.center.load().unwrap();
        let reference = stored.session_ref.clone().unwrap();
        assert!(manager
            .secrets
            .get(&SecretRef::parse(&reference).unwrap())
            .is_ok());

        let mut restarted =
            InstanceManager::new(BinPaths::with_base(&base)).unwrap();
        assert!(
            !restarted.center_status().unwrap().logged_in,
            "读取本地文件后仍需中心校验"
        );
        assert!(restarted.center_token().is_err(), "未校验前受保护命令全部拒绝");
        let network = restarted
            .finish_center_restore(Err(center_api::CenterApiError::Network))
            .unwrap_err();
        assert!(matches!(
            network,
            InstanceError::CenterApi(center_api::CenterApiError::Network)
        ));
        assert!(
            restarted.center.load().unwrap().session_ref.is_some(),
            "网络故障保留保存的令牌供重试"
        );
        assert!(!restarted.center_status().unwrap().logged_in);

        let restored = restarted
            .finish_center_restore(Ok(profile_fixture()))
            .unwrap();
        assert!(restored.logged_in);
        assert!(restored.remember_login);
        assert_eq!(restored.username.as_deref(), Some("alice"));
        assert!(restarted.center_token().is_ok());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn revoked_remembered_session_is_cleared_and_cannot_enter() {
        let (paths, base) = temp_paths();
        let mut manager = InstanceManager::new(paths).unwrap();
        manager.accept_login(session_fixture(), true).unwrap();
        let reference = manager.center.load().unwrap().session_ref.unwrap();
        drop(manager);

        let mut restarted =
            InstanceManager::new(BinPaths::with_base(&base)).unwrap();
        let status = restarted
            .finish_center_restore(Err(center_api::CenterApiError::Rejected {
                status: 401,
                message: "会话已失效".to_string(),
            }))
            .unwrap();
        assert!(!status.logged_in);
        assert!(restarted.center.load().unwrap().session_ref.is_none());
        assert!(restarted
            .secrets
            .get(&SecretRef::parse(&reference).unwrap())
            .is_err());
        assert!(restarted.center_token().is_err());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn legacy_unmarked_persisted_session_is_removed_on_startup() {
        let (paths, base) = temp_paths();
        let store = CenterStore::new(&paths);
        let identity = store.load().unwrap();
        assert!(identity.remember_login == false);
        store
            .set_session("alice", "dpapi:legacy-session", false)
            .unwrap();
        assert!(store.load().unwrap().session_ref.is_some());

        let manager = InstanceManager::new(BinPaths::with_base(&base)).unwrap();
        let migrated = manager.center.load().unwrap();
        assert!(migrated.session_ref.is_none());
        assert!(!migrated.remember_login);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn create_rejects_manual_peers_in_center_build() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let mut cfg = config("with-peer", Some("10.126.126.30"));
        cfg.peers.push(PeerEntry {
            uri: "tcp://public.easytier.cn:11010".into(),
        });

        let err = m.create(cfg, "s3cret").unwrap_err();
        assert!(
            matches!(err, InstanceError::CenterOnly(_)),
            "中心构建不允许手填 peer：{err}"
        );
        assert!(m.list().unwrap().is_empty(), "拒绝后不能留下半截配置");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn create_and_list_roundtrip() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();

        let cfg = config("home-lan", Some("10.126.126.10"));
        let created = m.create(cfg, "s3cret").unwrap();
        assert!(created.network.secret_ref.starts_with("dpapi:") || created.network.secret_ref.starts_with("plain:"));

        let all = m.list().unwrap();
        assert_eq!(all.len(), 1);

        let st = m.status(&created.id).unwrap();
        assert_eq!(st.state, InstanceState::Created);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn status_reflects_detached_persisted_pid() {
        // 分离式拉起后宿主退出，另一个进程来查：内存缓存为空，
        // 必须靠落盘 pid 认出「内核在跑」，不能报成已创建。
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let created = m
            .create(config("detached", Some("10.126.126.20")), "s3cret")
            .unwrap();

        // 用本进程 pid 冒充内核（必然存活），模拟 start_inner 写回的落盘状态。
        let mut cfg = m.get(&created.id).unwrap();
        cfg.runtime.pid = std::process::id();
        cfg.runtime.rpc_port = 15999;
        m.store.save_instance(&cfg).unwrap();

        let st = m.status(&created.id).unwrap();
        assert_eq!(st.state, InstanceState::Running);
        assert_eq!(st.pid, Some(std::process::id()));
        assert_eq!(st.rpc_port, 15999);
        assert_eq!(st.health_label(), "健康");

        // 模拟 stop 清掉 pid 但保留 rpc_port：新进程应看到「已停止」而非「已创建」。
        let mut stopped = m.get(&created.id).unwrap();
        stopped.runtime.pid = 0;
        m.store.save_instance(&stopped).unwrap();
        m.statuses.clear(); // 等价于另一个 CLI 进程
        let st = m.status(&created.id).unwrap();
        assert_eq!(st.state, InstanceState::Stopped);
        assert_eq!(st.pid, None);
        assert_eq!(st.rpc_port, 15999, "停止后仍应保留最近一次 rpc 端口");

        // 内存里的陈旧 Running 也不能盖过「进程已死」的事实。
        m.statuses.insert(
            created.id.clone(),
            {
                let mut s = InstanceStatus::new(&created.id, "2.6.4", "t0");
                s.state = InstanceState::Running;
                s.pid = Some(999_999);
                s
            },
        );
        let st = m.status(&created.id).unwrap();
        assert_eq!(st.state, InstanceState::Stopped);
        assert_eq!(st.pid, None);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn create_rejects_empty_secret() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let cfg = config("x", Some("10.126.126.10"));
        let err = m.create(cfg, "  ").unwrap_err();
        assert_eq!(err.fault_code(), FaultCode::SecretUnavailable);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn start_without_kernel_reports_missing() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let cfg = m
            .create(config("no-kernel", Some("10.126.126.11")), "s3cret")
            .unwrap();

        let err = m.start(&cfg.id, true).unwrap_err();
        assert_eq!(err.fault_code(), FaultCode::KernelMissing);

        let st = m.status(&cfg.id).unwrap();
        assert_eq!(st.state, InstanceState::Faulted);
        assert_eq!(st.fault, Some(FaultCode::KernelMissing));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn stop_without_running_is_rejected() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let cfg = m
            .create(config("idle", Some("10.126.126.12")), "s3cret")
            .unwrap();
        assert!(matches!(
            m.stop(&cfg.id, 100),
            Err(InstanceError::NotRunning(_))
        ));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn preflight_reports_missing_kernel_and_secret() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let cfg = m
            .create(config("pf", Some("10.126.126.13")), "s3cret")
            .unwrap();

        let issues = m.preflight(&cfg.id).unwrap();
        assert!(issues.contains(&FaultCode::KernelMissing));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn same_subnet_different_hosts_do_not_conflict() {
        // mesh 正常形态：同 /24 不同主机号。
        let a = config("a", Some("10.126.126.10"));
        let b = config("b", Some("10.126.126.20"));
        let c = config("c", Some("10.99.0.2"));
        assert!(detect_subnet_conflicts(&[a, b, c]).is_empty());
    }

    #[test]
    fn identical_virtual_ip_is_a_conflict() {
        let a = config("a", Some("10.126.126.10"));
        let b = config("b", Some("10.126.126.10"));
        let c = config("c", Some("10.126.126.11"));

        let conflicts = detect_subnet_conflicts(&[a.clone(), b.clone(), c]);
        assert_eq!(conflicts.len(), 1);
        assert!(conflicts[0].0 == a.id || conflicts[0].1 == a.id);
        assert!(conflicts[0].0 == b.id || conflicts[0].1 == b.id);
    }

    #[test]
    fn relay_instances_do_not_conflict() {
        let mut a = config("a", None);
        a.kind = InstanceKind::Relay;
        let mut b = config("b", None);
        b.kind = InstanceKind::Relay;
        assert!(detect_subnet_conflicts(&[a, b]).is_empty());
    }

    #[test]
    fn log_stamp_is_filename_safe() {
        let s = log_stamp("2026-12-08T11:40:00Z");
        assert!(!s.contains(':'));
        assert_eq!(s, "20261208T114000Z");
    }

    // -- 崩溃自动重启 -----------------------------------------------------

    #[test]
    fn pending_restart_joins_the_poll_set_and_stop_cancels_it() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let cfg = m
            .create(config("restart", Some("10.126.126.31")), "s3cret")
            .unwrap();

        m.restarts.insert(
            cfg.id.clone(),
            RestartTrack {
                attempts: 1,
                due: Some(Instant::now()),
                since: Instant::now(),
                detach: false,
            },
        );
        assert!(
            m.poll_ids().contains(&cfg.id),
            "退避中的实例必须参与轮询，否则永远等不到重拉那一拍"
        );
        assert!(m.awaiting_restart(&cfg.id), "退避窗口里轮询必须跳过采样");
        assert!(!m.running_ids().contains(&cfg.id), "它确实没有进程");

        // 用户在退避窗口里点「停止」：取消计划，回到已停止，而不是报未运行。
        let st = m.stop(&cfg.id, 100).unwrap();
        assert_eq!(st.state, InstanceState::Stopped);
        assert!(!m.poll_ids().contains(&cfg.id));
        assert!(!m.awaiting_restart(&cfg.id));
        assert!(m.restarts.is_empty());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn crash_streak_gives_up_after_max_attempts() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let cfg = m
            .create(config("boom", Some("10.126.126.32")), "s3cret")
            .unwrap();
        let mut st = InstanceStatus::new(&cfg.id, "2.6.4", now_iso8601());
        st.state = InstanceState::Running;

        // 连续崩溃 5 次都会排队重拉，第 6 次放弃并落 E2003。
        for n in 1..=5u32 {
            st = m.on_crash(&cfg.id, st);
            assert_eq!(st.state, InstanceState::Starting, "第 {n} 次应进入退避");
            assert_eq!(st.restart_count, n);
            assert!(m.poll_ids().contains(&cfg.id));
        }

        st = m.on_crash(&cfg.id, st);
        assert_eq!(st.state, InstanceState::Faulted);
        assert_eq!(st.fault, Some(FaultCode::CrashLoop));
        assert!(!m.poll_ids().contains(&cfg.id), "放弃后不该再排期");

        let _ = std::fs::remove_dir_all(base);
    }

    // -- 秒退归因 ---------------------------------------------------------
    //
    // 下面的日志片段取自真机（`core-20261209T053729Z.log`），
    // 中文 Windows 的错误文案就长这样——照英文文案去匹配会漏。

    const PORT_BUSY_LOG: &str = "\
2026-12-09T13:37:29.3997062+08:00 ERROR CORE: instance 34c112e1 stopped error=anyhow error: failed to listen on tcp://0.0.0.0:11010

Caused by:
    0: failed to listen on tcp://0.0.0.0:11010
    1: io error: 通常每个套接字地址(协议/网络地址/端口)只允许使用一次。 (os error 10048)";

    #[test]
    fn port_busy_log_maps_to_e2002_with_address() {
        let (code, hint) = classify_early_exit(PORT_BUSY_LOG, false, 1);
        assert_eq!(code, FaultCode::PortConflict);
        assert_eq!(code.code(), "E2002");
        assert!(
            hint.contains("tcp://0.0.0.0:11010"),
            "提示里要带上具体地址，否则用户还得自己翻日志：{hint}"
        );
        assert!(hint.contains("exit=1"), "要保留退出码：{hint}");
    }

    #[test]
    fn adapter_failure_still_wins_over_port_check() {
        // 两种特征同时出现时，虚拟网卡失败更接近根因（端口只是它的下游表现）。
        let log = format!("{PORT_BUSY_LOG}\nERROR CORE: Failed to create adapter");
        let (code, _) = classify_early_exit(&log, false, 1);
        assert_eq!(code, FaultCode::PermissionRequired);

        let (code, _) = classify_early_exit(&log, true, 1);
        assert_eq!(code, FaultCode::TunNameInUse);
    }

    #[test]
    fn unknown_crash_stays_e2001() {
        let (code, hint) = classify_early_exit("panic: something odd", false, 3);
        assert_eq!(code, FaultCode::LaunchFailed);
        assert!(hint.contains("日志"), "未知崩溃要引导去看日志：{hint}");
    }

    #[test]
    fn listen_target_is_not_invented() {
        assert_eq!(
            listen_target(PORT_BUSY_LOG).as_deref(),
            Some("tcp://0.0.0.0:11010")
        );
        assert_eq!(listen_target("no address here"), None);
    }

    #[test]
    fn tun_failure_signature_is_detected() {
        let one_attempt = "ERROR CORE::INSTANCE: [abc] tun device error err=rust tun error Failed to create adapter\n\
ERROR easytier_core::instance::manager: instance failed to start error=rust tun error Failed to create adapter: Failed to create adapter instance_id=abc";
        assert!(!tun_failure_in_log(one_attempt), "单次失败先给内核一次重试机会");

        let two_attempts = format!("{one_attempt}\n{one_attempt}");
        assert!(tun_failure_in_log(&two_attempts));
        assert!(!tun_failure_in_log("Web client started successfully"));
        assert!(!tun_failure_in_log(""));
    }

    #[test]
    fn instance_name_is_extracted_without_secret() {
        let config = r#"instance_name = "bintier-e2e"
instance_id = "abc"
ipv4 = "10.144.0.1/24"

[network_identity]
network_name = "bintier-e2e"
network_secret = "E2eSecret#2026"
"#;
        assert_eq!(parse_instance_name(config).as_deref(), Some("bintier-e2e"));
        assert_eq!(parse_network_name(config).as_deref(), Some("bintier-e2e"));
        assert_eq!(parse_instance_name("no name here"), None);
        assert_eq!(parse_instance_name("instance_name = \"\""), None);
        // 不能把 network_secret 误读成 network_name。
        assert_eq!(parse_network_name("network_secret = \"secret\""), None);
    }

    #[test]
    fn center_network_view_never_carries_secret() {
        let network = CenterNetwork {
            network_name: Some("bintier-e2e".into()),
            virtual_ipv4: Some("10.144.0.1".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&network).unwrap();
        assert!(!json.to_ascii_lowercase().contains("secret"), "{json}");
        assert!(json.contains("bintier-e2e"));
    }

    #[test]
    fn center_network_maps_rpc_sample_without_secret() {
        let node = NodeInfo::from_value(&serde_json::json!({
            "ipv4_addr": "10.144.0.1/24",
            "hostname": "Jayce",
            "config": "instance_name = \"room-a\"\n[network_identity]\nnetwork_secret = \"E2eSecret#2026\"",
        }));
        let peers = vec![PeerInfo::from_value(&serde_json::json!({
            "peer_id": "42",
            "hostname": "laptop",
            "ipv4": "10.144.0.2",
            "cost": "p2p",
            "latency_ms": 8.5,
        }))];
        let traffic = TrafficCounters {
            self_rx_bytes: 10,
            self_tx_bytes: 20,
            forward_rx_bytes: 5,
            forward_tx_bytes: 7,
            ..Default::default()
        };

        let room = center_room_from(&node, peers, &traffic, true, true);
        assert_eq!(room.network_name.as_deref(), Some("room-a"));
        assert_eq!(room.virtual_ipv4.as_deref(), Some("10.144.0.1"));
        assert_eq!(room.peer_count, 1);
        assert_eq!(room.rx_bytes, 15);
        assert_eq!(room.tx_bytes, 27);
        assert!(room.peers_sampled);
        assert!(room.traffic_sampled);

        let json = serde_json::to_string(&room).unwrap();
        assert!(!json.contains("E2eSecret"), "{json}");
        assert!(!json.to_ascii_lowercase().contains("secret"), "{json}");
    }

    #[test]
    fn default_center_network_is_unsampled() {
        let network = CenterNetwork::default();
        assert!(!network.sampled, "默认值不能冒充成功的空采样");
        assert!(!network.peers_sampled);
        assert!(!network.traffic_sampled);
        assert!(network.rooms.is_empty());
    }

    #[test]
    fn room_identity_prefers_wrapper_name_then_config() {
        let mut node = NodeInfo::from_value(&serde_json::json!({
            "ipv4_addr": "10.144.0.1/24",
            "config": "instance_name = \"from-config\"",
        }));
        assert_eq!(node_instance_name(&node).as_deref(), Some("from-config"));

        node.inst_name = Some("from-wrapper".into());
        assert_eq!(
            node_instance_name(&node).as_deref(),
            Some("from-wrapper"),
            "没有网络名时用 wrapper 的实例名兜底"
        );

        // 配置里的 network_name 与中心 RoomInfo.network_name 同源，优先级最高。
        let keyed = NodeInfo::from_value(&serde_json::json!({
            "ipv4_addr": "10.144.0.1/24",
            "instance_name": "local-instance",
            "config": "instance_name = \"local-instance\"\n[network_identity]\nnetwork_name = \"room-abc\"\nnetwork_secret = \"E2eSecret#2026\"",
        }));
        assert_eq!(node_instance_name(&keyed).as_deref(), Some("room-abc"));

        let bare = NodeInfo::from_value(&serde_json::json!({"ipv4_addr": "10.0.0.1"}));
        assert_eq!(node_instance_name(&bare), None);
    }

    #[test]
    fn selector_names_cover_instance_and_network_names() {
        let node = NodeInfo::from_value(&serde_json::json!({
            "instance_name": "local-instance",
            "config": "instance_name = \"local-instance\"\n[network_identity]\nnetwork_name = \"room-abc\"",
        }));
        assert_eq!(
            node_selector_names(&node),
            vec!["local-instance".to_string(), "room-abc".to_string()],
            "实例名去重后仍要带上网络名，`-n` 两边都可能命中"
        );
    }

    #[test]
    fn supervise_is_idle_without_login_and_does_not_arm_retry() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();

        assert!(matches!(
            m.center_supervise(false).unwrap(),
            CenterSupervise::Idle
        ));
        assert_eq!(m.center_desired, None, "未登录时不应擅自置上连接意图");
        assert!(m.center_retry.ready(SystemTime::now()));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn login_and_auto_connect_do_not_start_until_user_enters_room() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        let reference = m.secrets.put("center-session", "test-token").unwrap();
        m.center
            .set_session("alice", &reference.to_string(), true)
            .unwrap();
        m.center_verified.store(true, Ordering::Release);

        assert!(
            m.store.global().unwrap().auto_connect,
            "本用例要覆盖默认开启自动重连的场景"
        );
        assert_eq!(m.center_desired, None);
        assert!(matches!(
            m.center_supervise(false).unwrap(),
            CenterSupervise::Idle
        ));
        assert_eq!(
            m.center_desired, None,
            "仅登录且未进入房间时不得自行选择连接"
        );
        assert_eq!(m.center_retry.attempts, 0, "不得偷偷发起连接尝试");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn short_lived_kernel_is_counted_as_retry_failure() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();
        // 伪造已登录：只用于让监督越过登录门禁，不会发出网络请求
        // （内核「刚刚连上就退出」时，第一拍必须先计入退避）。
        let reference = m.secrets.put("center-session", "test-token").unwrap();
        m.center
            .set_session("alice", &reference.to_string(), true)
            .unwrap();
        m.center_verified.store(true, Ordering::Release);
        m.center_desired = Some(true);
        m.center_started_at = Some(SystemTime::now());

        assert!(matches!(
            m.center_supervise(false).unwrap(),
            CenterSupervise::Idle
        ));
        assert_eq!(m.center_retry.attempts, 1, "短命内核要计入一次失败");
        assert!(
            !m.center_retry.ready(SystemTime::now()),
            "必须等退避窗口过去才能再次拉起"
        );
        assert_eq!(m.center_started_at, None);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn auto_connect_switch_resets_manual_disconnect() {
        let (paths, base) = temp_paths();
        let mut m = InstanceManager::new(paths).unwrap();

        // 用户手动断开后，监督线程不应再拉起。
        m.center_desired = Some(false);
        m.center_apply_auto_connect(false);
        assert_eq!(m.center_desired, Some(false));

        // 重新打开自动重连：清除否定状态；若当前没有连接意图，监督线程仍保持空闲。
        m.center_apply_auto_connect(true);
        assert_eq!(m.center_desired, None);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn reconnect_backoff_grows_then_caps() {
        let seq: Vec<u64> = (1..=7)
            .map(|attempt| center_retry_delay(attempt).as_secs())
            .collect();
        assert_eq!(seq, vec![5, 10, 20, 40, 60, 60, 60]);
    }

    #[test]
    fn reconnect_deadline_survives_clock_skew() {
        let mut retry = CenterRetry::default();
        assert!(retry.ready(UNIX_EPOCH), "没有排定重试时应立即允许");

        let now = UNIX_EPOCH + Duration::from_secs(1_000);
        assert_eq!(retry.fail(now), Duration::from_secs(5));
        assert!(!retry.ready(now + Duration::from_secs(1)));
        assert!(retry.ready(now + Duration::from_secs(6)));

        // 墙钟回拨：剩余等待超过上限说明时间不可信，按到期处理，避免永远等。
        retry.fail(now);
        assert!(retry.ready(now - Duration::from_secs(120)));
    }

    #[test]
    fn permanent_center_errors_stop_retrying() {
        assert!(is_permanent_center_error(&InstanceError::CenterNotLoggedIn));
        assert!(is_permanent_center_error(&InstanceError::Other("版本不符".into())));
        assert!(is_permanent_center_error(&InstanceError::Preflight {
            code: FaultCode::KernelMissing,
            hint: "装内核".into(),
        }));

        assert!(!is_permanent_center_error(&InstanceError::CenterApi(
            center_api::CenterApiError::Network
        )));
        assert!(is_permanent_center_error(&InstanceError::CenterApi(
            center_api::CenterApiError::Rejected {
                status: 409,
                message: "房间已满".into(),
            }
        )));
        assert!(!is_permanent_center_error(&InstanceError::CenterApi(
            center_api::CenterApiError::Rejected {
                status: 429,
                message: "操作过于频繁".into(),
            }
        )));
        assert!(!is_permanent_center_error(&InstanceError::AlreadyRunning(
            "center".into()
        )));
    }

    #[test]
    fn service_drafts_are_validated_offline() {
        let base = || center_api::ServiceDraft {
            network_id: "room-1".into(),
            name: "NAS 管理页".into(),
            kind: "http".into(),
            host: "10.144.1.5".into(),
            port: 80,
            username: String::new(),
            note: "家里的 NAS".into(),
        };
        assert!(normalize_service_draft(base()).is_ok());
        assert!(normalize_service_draft(center_api::ServiceDraft {
            kind: "custom".into(),
            port: 0,
            ..base()
        })
        .is_ok());
        assert!(normalize_service_draft(center_api::ServiceDraft {
            name: "  ".into(),
            ..base()
        })
        .is_err());
        assert!(normalize_service_draft(center_api::ServiceDraft {
            host: "http://10.144.1.5".into(),
            ..base()
        })
        .is_err());
        assert!(normalize_service_draft(center_api::ServiceDraft {
            port: 0,
            ..base()
        })
        .is_err());
        assert!(normalize_service_draft(center_api::ServiceDraft {
            username: "ops@host".into(),
            ..base()
        })
        .is_err());
    }
}
