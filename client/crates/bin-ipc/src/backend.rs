//! 命令层的**唯一**实现体。Tauri 命令只是这里的薄壳。
//!
//! 这样分层的好处很直接：命令逻辑可以脱离 webview 单测，CLI 也能复用同一套
//! 语义（`bintier-cli` 与 `invoke` 不会各写一份，然后慢慢跑偏）。
//!
//! 并发模型：`Backend` 由 `Arc` 共享，内部 `Mutex` 串行化所有操作。
//! `easytier-cli` 调用是**阻塞子进程**，1Hz 轮询 + 用户点按钮会撞在一起，
//! 串行反而是想要的语义（同一实例的 start/stop 天然互斥）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bin_config::time::now_iso8601;
use bin_config::{
    BinPaths, InstanceConfig, InstanceKind, KernelChannel, ListenersSection, PeerEntry, ProxyNetwork,
};
use bin_instance::{center_api, detect_subnet_conflicts, InstanceManager, TrafficSource};
use bin_kernel::{KernelInstall, KernelVersion};
use bin_rpc::RouteCost;
use bin_state::{
    FaultCode, Health, InstanceState, InstanceStatus, MetricsRing, MetricsTick, PeerSnapshot, Rate,
    TopologyDiff, DEFAULT_CAPACITY,
};
use serde::{Deserialize, Serialize};

use crate::dto::{
    AclRuleView, AddServerInput, AddServiceInput, ApplyAclView, CenterAuthInput,
    CenterBlockedDeviceView, CenterCreatedRoomInviteView, CenterDeviceView, CenterFriendsView,
    CenterHistoryView,
    CenterNetworkView,
    CenterProfileView,
    CenterRoomInviteUseView, CenterRoomInviteView, CenterRoomMemberUpdateView,
    CenterRoomMembersView, CenterRoomView,
    CenterRotateSecretView,
    CenterServerGroupView,
    CenterSecurityView,
    CenterShareResyncView,
    CenterServiceInput, CenterServiceView, CenterView, ClearNotificationsView, CreateInstanceInput,
    DashboardInstance, DashboardSampling, DashboardTotals, DashboardView, DownloadKernelInput,
    DiagnosticsView, ImportKernelInput, InstanceDetailView, InstanceView, KernelView, LogTail,
    MemberInviteView, MemberView, MetricsSample, MetricsView, NetworkView, NodeView,
    NotificationSummaryView, NotificationsView, PreflightIssue, PreflightReport, PurgeEventsView,
    RemoteKernelView, RoutesView, RunningView, ServerView, ServiceView, SettingsView,
    ShareLinkView, SystemView, TimelineEntry, TopologyView, UpdateInstanceInput, UpdateServerInput,
    UpdateServiceInput, UpdateSettingsInput, UpsertAclRuleInput, UpsertMemberInput,
    UpsertNetworkInput, VerifyView,
};
use crate::center_history;
use crate::diagnostics::{
    self, CenterProbe, DiagnosticReportView, DiagnosticsInput, NetworkHealth,
};
use crate::notifications::{self, NotificationEntry, NotificationState};
use crate::error::{code, IpcError};
use crate::events::AppEvent;
use crate::redact;
use crate::tail::{self, DEFAULT_LINES};

/// 停止实例时留给内核的宽限时间。
const STOP_GRACE_MS: u64 = 1_500;

/// 启动后头几秒内核 RPC 端口未必就绪，此刻采样只会制造
/// 「内部错误」故障事件与假 Degraded 状态，先静默跳过。
const RPC_GRACE_MS: u64 = 3_000;

/// 总览页的采样新鲜度阈值。
///
/// 桌面端采集线程按 1Hz 把采样灌进环形缓冲，所以总览几乎永远「命中缓存」；
/// 这个 TTL 只给两种场景兜底：采集线程没起（CLI `ipc call`）、实例刚被外部拉起。
/// 没有它，总览每 2s 会对 N 个实例各 spawn 一次 `easytier-cli`。
const DASHBOARD_TTL_MS: u64 = 2_500;

/// 容忍连续拿不到房间实例列表的轮数。
///
/// `center_network` 在 RPC 未就绪、调用失败或确实没有房间时都返回空结构
/// （`sampled = false`）。只凭一轮无法区分，所以先当未知；连续两轮（约 60 秒）
/// 还看不到，就认为房间已经全部退出，记下断开，避免「最后一个房间退出后
/// 时间线永远停在连接中」。
const HISTORY_UNKNOWN_TICKS: u32 = 1;

/// 历史 / 事件文件的定期裁剪间隔。
///
/// 只按文件大小裁剪不够：连接事件很稀疏，可能要几年才到阈值，文档里
/// 「只保留 24 小时」的承诺就落空了。这里每小时按时间窗裁剪一次，
/// 启动后的第一轮也会立刻裁掉上次留下的过期记录。
const HISTORY_TRIM_INTERVAL_MS: u64 = 60 * 60 * 1000;

/// 事件流保留条数。200 条 ≈ 几天的启停与故障。
const TIMELINE_KEEP: usize = 200;

/// 总览一次返回多少条。够铺满一屏事件区即可，没必要把 200 条都推过去。
const TIMELINE_RETURN: usize = 24;

/// 事件流文件名（位于 `~/.bintier/`）。
///
/// **落盘而不是只放内存**：CLI 每次 `ipc call` 都是一个新进程，纯内存的
/// 事件流下一次调用就没了；而「刚才谁把这个实例拉起来的」恰恰要靠它回答。
/// 放盘上还能跨重启保留，顺带让桌面端看到 CLI 触发的事件。
const TIMELINE_FILE: &str = "timeline.jsonl";

/// 退出前「哪些实例在跑」的快照。`resume_on_launch` 打开时，下次启动照它拉起。
/// 单独一个文件而不是塞进 global.bin.toml：这是运行态，不是用户设置。
const LAST_RUNNING_FILE: &str = "last-running.json";

/// 新建实例时顺延找空闲监听端口的上限。
///
/// 40 个够覆盖「一台机器上开了几十条隧道」；再多说明端口规划本身有问题，
/// 与其猜一个更远、更难记的端口，不如停在 11010 让预检把冲突说清楚。
const LISTENER_SCAN_SPAN: u16 = 40;

pub struct Backend {
    inner: Mutex<Inner>,
    /// `true` = 分离式拉起（CLI）：内核不随本进程退出被 Job 收割。
    /// `false` = 宿主强绑定（桌面壳）：宿主被强杀时内核一起走。
    detach_children: bool,
    /// 登录态代际：登录 / 退出 / 会话失效时递增，用来让旧的 SSE 流作废。
    session_generation: AtomicU64,
    /// 退出流程已开始：不再启动新的连接/重连/历史采样，避免退出被新任务拖住。
    shutting_down: AtomicBool,
}

/// 给 SSE 工作线程的会话快照。令牌只留在内存，不实现 Debug / Serialize。
pub(crate) struct CenterStreamTarget {
    pub(crate) token: String,
    pub(crate) generation: u64,
}

struct Inner {
    mgr: InstanceManager,
    /// 每个实例一条 1Hz 环形缓冲（容量 300 = 5 分钟）。
    metrics: BTreeMap<String, MetricsRing>,
    /// 上次推送过的状态，用来把「1Hz 采样」压成「状态变化事件」。
    last_pushed: BTreeMap<String, InstanceStatus>,
    /// 每个实例本次启动的时间戳（ms），用于启动宽限判断。
    started_at: BTreeMap<String, u64>,
    /// 每个实例最近一次采样的字节来源。总览页要标「估算值」，
    /// 不能让前端拿 0 去猜——0 既可能是没流量，也可能是没数据。
    sources: BTreeMap<String, TrafficSource>,
    /// 每个实例最近一次采样失败的错误码。同码只记一条：
    /// 控制面失联时这里是 1Hz，不去重会把事件流刷成一片红。
    fault_seen: BTreeMap<String, String>,
    /// 中心连接通知的进程内闩锁：重连事故只提醒一次，恢复时再提醒一次。
    notice_latch: NoticeLatch,
    /// 上一次采样时登录的账号，用来判断账号切换与退出登录。
    history_account: Option<String>,
    /// 上一次采样时观察到的房间（实例名），用于把持续在线压成连接事件。
    history_rooms: BTreeSet<String>,
    /// 连续拿不到房间实例列表的轮数，用来区分「RPC 抖动」与「房间都没了」。
    history_unknown_ticks: u32,
    /// 上一次按时间窗裁剪历史 / 事件文件的时间。
    history_trimmed_at_ms: u64,
}

#[derive(Default)]
struct NoticeLatch {
    /// 本次断线事故是否已经提醒过。
    retrying: bool,
    /// TUN 权限故障是否已经提醒过。
    needs_admin: bool,
}

/// `last-running.json`：正常退出前「哪些实例在跑」的快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LastRunning {
    /// 写快照的时刻（ISO 8601），只用于人看与排查。
    #[serde(default)]
    saved_at: String,
    #[serde(default)]
    ids: Vec<String>,
}

impl Backend {
    /// 宿主强绑定模式（桌面壳默认）：进程树绑 Job，宿主退内核走。
    pub fn new(paths: BinPaths) -> Result<Self, IpcError> {
        Self::with_options(paths, false)
    }

    /// 分离式模式（CLI `instance start` / `ipc call start_instance`）：
    /// 内核独立存活，靠落盘 pid 做 status / stop。
    pub fn new_detached(paths: BinPaths) -> Result<Self, IpcError> {
        Self::with_options(paths, true)
    }

    fn with_options(paths: BinPaths, detach_children: bool) -> Result<Self, IpcError> {
        let mgr = InstanceManager::new(paths).map_err(IpcError::from)?;
        let backend = Self {
            detach_children,
            session_generation: AtomicU64::new(0),
            shutting_down: AtomicBool::new(false),
            inner: Mutex::new(Inner {
                mgr,
                metrics: BTreeMap::new(),
                last_pushed: BTreeMap::new(),
                started_at: BTreeMap::new(),
                sources: BTreeMap::new(),
                fault_seen: BTreeMap::new(),
                notice_latch: NoticeLatch::default(),
                history_account: None,
                history_rooms: BTreeSet::new(),
                history_unknown_ticks: 0,
                history_trimmed_at_ms: 0,
            }),
        };
        backend.ensure_bundled_kernel();
        Ok(backend)
    }

    /// 便携包自带内核的零配置导入。
    ///
    /// `<exe_dir>/kernel/` 里有 `core.exe` / `cli.exe` 就自动装进内核目录，
    /// 版本问二进制自己（`-V`），用户无需手动导入。已装过同版本则跳过。
    /// 任何失败只记事件流，不阻塞启动。
    fn ensure_bundled_kernel(&self) {
        let Some(dir) = bin_kernel::bundled_kernel_dir() else {
            return;
        };
        let core = dir.join(bin_kernel::core_file_name());
        let cli = dir.join(bin_kernel::cli_file_name());
        let version = match bin_kernel::detect_version(&core) {
            Ok(v) => v,
            Err(e) => {
                self.lock().record(
                    "warn",
                    "system",
                    None,
                    "system",
                    format!("随包内核版本探测失败：{e}"),
                );
                return;
            }
        };
        let inner = self.lock();
        if !version.is_supported() {
            inner.record(
                "warn",
                "system",
                None,
                "system",
                format!(
                    "随包内核 {version} 不受支持（客户端固定使用 EasyTier {}），已跳过",
                    bin_config::REQUIRED_KERNEL_VERSION
                ),
            );
            return;
        }
        if inner.mgr.kernels().is_installed(&version) {
            return;
        }
        let install: KernelInstall = match inner.mgr.kernels().import_bundled(&version, &core, &cli) {
            Ok(i) => i,
            Err(e) => {
                inner.record(
                    "warn",
                    "system",
                    None,
                    "system",
                    format!("随包内核导入失败：{e}"),
                );
                return;
            }
        };
        // 导入后立刻探测：能力指纹决定启动参数，与手动导入同权。
        let _ = inner.mgr.kernels().probe(&version);
        let _ = install;
        inner.record(
            "info",
            "system",
            None,
            "system",
            format!("已自动导入随包内核 {version}"),
        );
    }

    /// 使用默认根目录 `~/.bintier`。
    pub fn from_env() -> Result<Self, IpcError> {
        let paths = BinPaths::resolve().map_err(IpcError::from)?;
        let backend = Self::new(paths)?;
        // 启动时顺手清理过期日志。失败不影响启动：日志多占几 MB 不算故障。
        if let Ok(settings) = backend.settings() {
            backend.prune_logs(settings.log_retain_days);
            // 产品改名后 exe 与安装目录都会变；已开启自启的用户要把旧路径
            // 重写到当前 exe，否则登录时可能拉起旧版 BinTier.exe。
            if settings.auto_start {
                let _ = bin_platform::set_auto_start(true);
            }
        }
        // 中心化客户端没有本地实例可恢复：组网内核只由「连接组网」拉起。
        if !bin_config::CENTER_ONLY {
            // 上次是正常退出的话，按用户设置把当时还在跑的实例拉起来。
            // 单个实例失败只落事件，不阻塞程序启动。
            backend.resume_last_running();
        }
        Ok(backend)
    }

    /// 测试用：直接往事件流灌一条，走真实的 `record`（含环形截断）。
    #[cfg(test)]
    fn record_for_test(&self, text: &str) {
        self.lock().record("info", "system", None, "test", text);
    }

    /// 中毒恢复：某个命令 panic 不应该让整个应用永久不可用。
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 标记应用开始退出。只写一个原子位，绝不等后台锁；退出线程可能在
    /// 任意一次网络请求期间被触发，这里必须立即返回。
    pub fn begin_shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
    }

    fn ensure_not_shutting_down(&self) -> Result<(), IpcError> {
        if self.is_shutting_down() {
            Err(IpcError::internal("应用正在退出"))
        } else {
            Ok(())
        }
    }

    // -- 系统 ---------------------------------------------------------------

    pub fn system_info(&self) -> Result<SystemView, IpcError> {
        let inner = self.lock();
        let global = inner.mgr.store().global().map_err(IpcError::from)?;
        let instances = inner.mgr.list().map_err(IpcError::from)?;
        let running = inner.mgr.running_ids().len();
        let strength = inner.mgr.secret_strength();

        Ok(SystemView {
            app_version: bin_config::APP_VERSION.to_string(),
            platform: bin_kernel::current_os().to_string(),
            base_dir: inner.mgr.paths().base().display().to_string(),
            elevated: bin_platform::is_elevated(),
            secret_strength: if strength.is_weak() {
                "weak_file".to_string()
            } else {
                "os_protected".to_string()
            },
            default_kernel_version: global.default_kernel_version,
            recommended_kernel_version: global.recommended_kernel_version,
            kernel_download_enabled: global.kernel_download_enabled,
            instance_count: instances.len(),
            running_count: running,
        })
    }

    // -- 中心会话 ------------------------------------------------------------

    /// 中心会话状态。不返回中心地址。
    pub fn center_status(&self) -> Result<CenterView, IpcError> {
        self.ensure_not_shutting_down()?;
        let mut inner = self.lock();
        Ok(inner.mgr.center_status().map_err(IpcError::from)?.into())
    }

    /// 启动时由中心验证保存的会话；校验通过前绝不放行主界面或受保护命令。
    pub fn center_restore(&self) -> Result<CenterView, IpcError> {
        self.ensure_not_shutting_down()?;
        let mut inner = self.lock();
        Ok(inner
            .mgr
            .center_restore_session()
            .map_err(IpcError::from)?
            .into())
    }

    /// 当前账号个人资料（白名单 DTO）。
    pub fn center_profile(&self) -> Result<CenterProfileView, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_profile()
            .map_err(IpcError::from)?
            .into())
    }

    /// 注册中心账号并自动登录。
    pub fn center_register(&self, input: CenterAuthInput) -> Result<CenterView, IpcError> {
        let mut inner = self.lock();
        let status = inner
            .mgr
            .center_register(&input.username, &input.password, input.remember_login)
            .map_err(IpcError::from)?;
        inner.after_login(&input.username);
        self.session_generation.fetch_add(1, Ordering::AcqRel);
        Ok(status.into())
    }

    /// 登录中心。登录成功后才允许发起中心组网。
    pub fn center_login(&self, input: CenterAuthInput) -> Result<CenterView, IpcError> {
        let mut inner = self.lock();
        let status = inner
            .mgr
            .center_login(&input.username, &input.password, input.remember_login)
            .map_err(IpcError::from)?;
        inner.after_login(&input.username);
        self.session_generation.fetch_add(1, Ordering::AcqRel);
        Ok(status.into())
    }

    /// 退出登录（运行中的中心会话必须先断开）。
    pub fn center_logout(&self) -> Result<CenterView, IpcError> {
        let mut inner = self.lock();
        let result = inner.mgr.center_logout();
        // 即使 center_logout 末尾的健康检查报错，会话也已经清掉；先落
        // 「主动退出」基线，避免之后被误判成会话过期。
        inner.after_logout();
        self.session_generation.fetch_add(1, Ordering::AcqRel);
        Ok(result.map_err(IpcError::from)?.into())
    }

    /// 连接中心：只拉起 `--config-server` 内核，不加载任何本地网络配置。
    ///
    /// 手动连接会同时置上「保持连接」意图：临时断线后由监督线程自动重连，
    /// 永久失败则不重试（见 `center_supervise`）。
    pub fn center_connect(&self) -> Result<CenterView, IpcError> {
        self.ensure_not_shutting_down()?;
        let mut inner = self.lock();
        let status = inner
            .mgr
            .center_connect_manual(self.detach_children)
            .map_err(IpcError::from)?;
        // 用户主动连上后，本次断线事故就结束了；不要再补一条「已恢复」。
        inner.notice_latch.retrying = false;
        inner.notice_latch.needs_admin = false;
        Ok(status.into())
    }

    /// 后台监督线程的一次调用：只对已进入可连接房间的会话做断线重连。
    ///
    /// 只在状态真的变化时落事件（自动连上 / 排定重试 / 停止重试），
    /// 避免每 2 秒往事件流里灌一条「无事可做」。
    pub fn center_supervise(&self) -> Result<(), IpcError> {
        use bin_instance::CenterSupervise;

        if self.is_shutting_down() {
            return Ok(());
        }
        let mut inner = self.lock();
        let outcome = inner
            .mgr
            .center_supervise(self.detach_children)
            .map_err(IpcError::from)?;
        match outcome {
            CenterSupervise::Idle => {
                // TUN 权限故障时 manager 每 2 秒都返回 Idle；用闩锁只提醒一次。
                if let Ok(status) = inner.mgr.center_status() {
                    if status.needs_admin && !inner.notice_latch.needs_admin {
                        inner.notice_latch.needs_admin = true;
                        inner.notify(
                            NotificationEntry::new(
                                "error",
                                "center",
                                "TUN 组网内核需要管理员授权",
                                "请在房间页点击「重新授权并连接」并同意系统授权，无需重启客户端；若仍失败，请检查运行组件中的 wintun.dll 与残留虚拟网卡。",
                            )
                            .target("center", None)
                            .dedupe("center:needs-admin"),
                            Some(6 * 60 * 60 * 1000),
                        );
                    } else if !status.needs_admin {
                        inner.notice_latch.needs_admin = false;
                    }
                }
            }
            CenterSupervise::Connected(_) => {
                inner.record("info", "center", None, "center", "组网已自动恢复");
                inner.notice_latch.needs_admin = false;
                if inner.notice_latch.retrying {
                    inner.notice_latch.retrying = false;
                    inner.notify(
                        NotificationEntry::new(
                            "info",
                            "center",
                            "组网已恢复",
                            "自动重连成功，房间会继续同步。",
                        )
                        .target("center", None)
                        .dedupe("center:recovered"),
                        Some(60 * 1000),
                    );
                }
            }
            CenterSupervise::Retrying {
                attempt,
                delay,
                reason,
            } => {
                // 错误的 detail 里可能带中心地址；事件流同样要走脱敏出口。
                let text = redact::scrub_line(&format!(
                    "组网已断开，{} 秒后进行第 {attempt} 次自动重连：{reason}",
                    delay.as_secs()
                ));
                inner.record("warn", "center", None, "center", text);
                if !inner.notice_latch.retrying {
                    inner.notice_latch.retrying = true;
                    inner.notify(
                        NotificationEntry::new(
                            "warn",
                            "center",
                            "组网已断开",
                            "正在自动重连；网络恢复后会自动回到房间。",
                        )
                        .target("center", None)
                        .dedupe("center:retrying"),
                        Some(10 * 60 * 1000),
                    );
                }
            }
            CenterSupervise::Stopped { reason } => {
                let text = redact::scrub_line(&format!("自动重连已停止：{reason}"));
                inner.record("warn", "center", None, "center", text);
                inner.notice_latch.retrying = false;
                let expired = inner
                    .mgr
                    .center_status()
                    .map(|status| !status.logged_in)
                    .unwrap_or(false);
                if expired {
                    inner.notify(
                        NotificationEntry::new(
                            "error",
                            "center",
                            "登录已失效",
                            "中心会话已过期，请重新登录。重新进入可连接房间后会按设置恢复自动重连。",
                        )
                        .target("settings", None)
                        .dedupe("center:session-expired"),
                        Some(6 * 60 * 60 * 1000),
                    );
                } else {
                    inner.notify(
                        NotificationEntry::new(
                            "error",
                            "center",
                            "自动重连已停止",
                            "组网未能自动恢复。请检查运行组件是否已安装，稍后重新进入房间再试。",
                        )
                        .target("center", None)
                        .dedupe("center:stopped"),
                        Some(30 * 60 * 1000),
                    );
                }
            }
        }
        Ok(())
    }

    /// 通知中心：全部条目（新→旧）与未读数。
    pub fn notifications(&self) -> Result<NotificationsView, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner.notifications_view())
    }

    /// 轻量未读数，给导航徽标轮询用；只读本地文件，不发网络请求。
    pub fn notification_summary(&self) -> Result<NotificationSummaryView, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        let (unread, total) = notifications::summary(&inner.mgr.paths().notifications_file());
        Ok(NotificationSummaryView { unread, total })
    }

    /// 标记已读。`ids = None` 表示全部未读。
    pub fn mark_notifications_read(
        &self,
        ids: Option<Vec<u64>>,
    ) -> Result<NotificationsView, IpcError> {
        let inner = self.lock();
        let path = inner.mgr.paths().notifications_file();
        if let Err(e) = notifications::mark_read(&path, ids.as_deref()) {
            return Err(IpcError::internal(format!("通知写入失败：{e}")));
        }
        Ok(inner.notifications_view())
    }

    pub fn clear_notifications(&self) -> Result<ClearNotificationsView, IpcError> {
        let inner = self.lock();
        let path = inner.mgr.paths().notifications_file();
        let removed = notifications::clear(&path)
            .map_err(|e| IpcError::internal(format!("清空通知失败：{e}")))?;
        let (unread, total) = notifications::summary(&path);
        Ok(ClearNotificationsView {
            removed,
            unread,
            total,
        })
    }

    /// 低频率拉取好友申请与共享房间，更新通知后返回最新收件箱。
    ///
    /// 网络失败不冒泡：通知中心不能因为一次 REST 失败变成报错页；下一次
    /// 轮询会重试。会话失效会在这里落一条「登录已失效」。
    pub fn refresh_notifications(&self) -> Result<NotificationsView, IpcError> {
        // 先在锁内取出会话快照，再在锁外做两次 REST：中心不可达时每次最长
        // 10s，不能占着全局锁把 2s 的自动重连监督和界面命令一起拖住。
        let (username, logged_in, session) = {
            let inner = self.lock();
            let identity = inner.mgr.center_identity().map_err(IpcError::from)?;
            let username = identity.username.clone().unwrap_or_default();
            let logged_in = identity.logged_in();
            let session = if logged_in {
                inner.mgr.center_session_snapshot().ok()
            } else {
                None
            };
            (username, logged_in, session)
        };
        let Some((token, machine_id)) = session else {
            let inner = self.lock();
            // 有 session_ref 却取不到令牌：本地会话已经不可用。
            if logged_in {
                inner.mgr.center_invalidate_session();
                self.session_generation.fetch_add(1, Ordering::AcqRel);
            }
            inner.apply_social_snapshot(&username, None, None, logged_in);
            return Ok(inner.notifications_view());
        };

        let friends = center_api::friends(&token, &machine_id);
        let rooms = center_api::rooms(&token, &machine_id);
        let unauthorized = friends
            .as_ref()
            .err()
            .map(|e| e.is_unauthorized())
            .unwrap_or(false)
            || rooms
                .as_ref()
                .err()
                .map(|e| e.is_unauthorized())
                .unwrap_or(false);

        let inner = self.lock();
        if unauthorized {
            inner.mgr.center_invalidate_session();
            self.session_generation.fetch_add(1, Ordering::AcqRel);
        }
        inner.apply_social_snapshot(&username, friends.ok(), rooms.ok(), unauthorized);
        Ok(inner.notifications_view())
    }

    /// 给 SSE 工作线程的快照：未登录或无令牌时返回 None。
    pub(crate) fn center_stream_target(&self) -> Option<CenterStreamTarget> {
        let generation = self.session_generation.load(Ordering::Acquire);
        let inner = self.lock();
        let identity = inner.mgr.center_identity().ok()?;
        if !identity.logged_in() {
            return None;
        }
        let (token, _machine_id) = inner.mgr.center_session_snapshot().ok()?;
        Some(CenterStreamTarget { token, generation })
    }

    /// 流仍属于当前登录态且账号仍处于登录状态。
    pub(crate) fn center_stream_valid(&self, generation: u64) -> bool {
        if self.session_generation.load(Ordering::Acquire) != generation {
            return false;
        }
        let inner = self.lock();
        inner
            .mgr
            .center_identity()
            .map(|identity| identity.logged_in())
            .unwrap_or(false)
    }

    /// SSE 收到 401/403：只清理与当前代际匹配的会话，复现有「登录已失效」通知。
    pub(crate) fn center_stream_unauthorized(&self, generation: u64) {
        if self.is_shutting_down() {
            return;
        }
        if self.session_generation.load(Ordering::Acquire) != generation {
            return;
        }
        let inner = self.lock();
        let username = inner
            .mgr
            .center_identity()
            .ok()
            .and_then(|identity| identity.username)
            .unwrap_or_default();
        inner.mgr.center_invalidate_session();
        self.session_generation.fetch_add(1, Ordering::AcqRel);
        inner.apply_social_snapshot(&username, None, None, true);
    }

    pub fn center_disconnect(&self) -> Result<CenterView, IpcError> {
        self.center_disconnect_with_grace(1_500)
    }

    /// 退出流程使用的快速断开：缩短内核收尾宽限，配合桌面壳的退出时限。
    pub fn center_disconnect_for_exit(&self) -> Result<CenterView, IpcError> {
        self.center_disconnect_with_grace(350)
    }

    fn center_disconnect_with_grace(&self, grace_ms: u64) -> Result<CenterView, IpcError> {
        let mut inner = self.lock();
        let status = inner
            .mgr
            .center_disconnect(grace_ms)
            .map_err(IpcError::from)?;
        // 主动断开结束了这次事故，之后的重连是新事故。
        inner.notice_latch.retrying = false;
        // 用户主动断开 / 退出应用时内核会停掉，等不到下一轮采样，
        // 这里立刻补一条断开事件，时间线不会停在「连接中」。
        flush_history_disconnect(&mut inner, now_ms());
        Ok(status.into())
    }

    /// 中心组网运行态。服务器 peer 在这里统一脱敏，再交给展示层。
    pub fn center_network(&self) -> Result<CenterNetworkView, IpcError> {
        self.ensure_not_shutting_down()?;
        let mut inner = self.lock();
        let mut network = inner.mgr.center_network().map_err(IpcError::from)?;
        redact::scrub_center_network(&mut network);
        Ok(network.into())
    }

    /// 一次后台历史采样：登录且组网运行时，把每个房间的延迟 / 累计流量
    /// 追加到本机 JSONL，并把房间集合的变化写成连接事件。由
    /// [`center_history::CenterHistoryRecorder`] 周期调用。
    ///
    /// 这里刻意不复用界面的 `center_network` 返回值：界面轮询只在组网页可见
    /// 时发生，历史必须独立于页面。代价是每 30 秒多一次 RPC 采样，可接受。
    pub fn center_history_sample(&self) -> Result<(), IpcError> {
        if self.is_shutting_down() {
            return Ok(());
        }
        let mut inner = self.lock();
        let status = inner.mgr.center_status().map_err(IpcError::from)?;
        let at_ms = now_ms();
        let account = if status.logged_in {
            status.username.clone().filter(|s| !s.trim().is_empty())
        } else {
            None
        };
        let base = inner.mgr.paths().base().to_path_buf();

        // 当前观察到的房间。`observe = false` 表示这一轮看不出状态（例如
        // 内核 RPC 还没就绪）：保持上一次记录不变，不能把一次采样失败误报成断开。
        let mut current: BTreeSet<String> = BTreeSet::new();
        let mut observe = !status.logged_in;
        if !status.logged_in {
            inner.history_unknown_ticks = 0;
        }
        if status.logged_in {
            match &account {
                Some(user) if status.running => {
                    let network = inner.mgr.center_network().map_err(IpcError::from)?;
                    if network.sampled {
                        inner.history_unknown_ticks = 0;
                        observe = true;
                        for room in &network.rooms {
                            if let Some(name) = room
                                .network_name
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                current.insert(name.to_string());
                            }
                        }
                        let path = center_history::history_path(&base);
                        if let Err(e) =
                            center_history::append_samples(&path, user, at_ms, &network.rooms)
                        {
                            eprintln!("[BinTierControl] 组网历史写入失败 {}: {e}", path.display());
                        } else if center_history::needs_trim(&path) {
                            if let Err(e) = center_history::trim(
                                &path,
                                at_ms,
                                center_history::CENTER_HISTORY_KEEP_MS,
                            ) {
                                eprintln!(
                                    "[BinTierControl] 组网历史裁剪失败 {}: {e}",
                                    path.display()
                                );
                            }
                        }
                    } else if inner.history_unknown_ticks < HISTORY_UNKNOWN_TICKS {
                        inner.history_unknown_ticks += 1;
                    } else {
                        // 连续两轮拿不到实例列表：当作房间已经全部退出。
                        inner.history_unknown_ticks = 0;
                        observe = true;
                    }
                }
                // 组网已停止：这一轮把上次观察到的房间记成断开。
                Some(_) => {
                    inner.history_unknown_ticks = 0;
                    observe = true;
                }
                None => {
                    inner.history_unknown_ticks = 0;
                }
            }
        }
        if !observe {
            return Ok(());
        }

        // 按时间窗定期裁剪，保证「只保留 24 小时」与文件大小无关。
        if at_ms.saturating_sub(inner.history_trimmed_at_ms) >= HISTORY_TRIM_INTERVAL_MS {
            inner.history_trimmed_at_ms = at_ms;
            let samples_path = center_history::history_path(&base);
            if let Err(e) = center_history::trim(
                &samples_path,
                at_ms,
                center_history::CENTER_HISTORY_KEEP_MS,
            ) {
                eprintln!(
                    "[BinTierControl] 组网历史裁剪失败 {}: {e}",
                    samples_path.display()
                );
            }
            let events_path = center_history::history_events_path(&base);
            if let Err(e) = center_history::trim_events(
                &events_path,
                at_ms,
                center_history::CENTER_HISTORY_KEEP_MS,
            ) {
                eprintln!(
                    "[BinTierControl] 连接事件裁剪失败 {}: {e}",
                    events_path.display()
                );
            }
        }

        let events_path = center_history::history_events_path(&base);
        let prev_account = inner.history_account.clone();
        let prev_rooms = std::mem::take(&mut inner.history_rooms);
        let mut wrote = 0usize;
        let mut append = |account: &str,
                          rooms: &BTreeSet<String>,
                          kind: center_history::ConnectionEventKind| {
            match center_history::append_events(&events_path, account, at_ms, rooms, kind) {
                Ok(n) => wrote += n,
                Err(e) => {
                    eprintln!(
                        "[BinTierControl] 连接事件写入失败 {}: {e}",
                        events_path.display()
                    );
                }
            }
        };
        match (&prev_account, &account) {
            (Some(prev), Some(cur)) if prev == cur => {
                let (connected, disconnected) =
                    center_history::diff_rooms(&prev_rooms, &current);
                let added: BTreeSet<String> = connected.into_iter().collect();
                let removed: BTreeSet<String> = disconnected.into_iter().collect();
                // 同一账号也可能在内核启动前先走过一轮空集合（例如刚启动时
                // 内核还没拉起来），这里同样按文件里最后一条事件去重。
                append(
                    cur,
                    &fresh_connections(&events_path, cur, &added),
                    center_history::ConnectionEventKind::Connected,
                );
                append(
                    cur,
                    &removed,
                    center_history::ConnectionEventKind::Disconnected,
                );
            }
            // 切换账号：旧账号的房间记断开，新账号的房间记连上，互不串账。
            (Some(prev), Some(cur)) => {
                append(
                    prev,
                    &prev_rooms,
                    center_history::ConnectionEventKind::Disconnected,
                );
                append(
                    cur,
                    &fresh_connections(&events_path, cur, &current),
                    center_history::ConnectionEventKind::Connected,
                );
            }
            // 退出登录：把最后观察到的房间记成断开。
            (Some(prev), None) => {
                append(
                    prev,
                    &prev_rooms,
                    center_history::ConnectionEventKind::Disconnected,
                );
            }
            (None, Some(cur)) => {
                // 进程刚启动：文件里最后一条已经是 `connected` 的房间不再补记，
                // 否则每次启动都会凭空多一次「连接开始」。上次退出前若已经断开
                // （或从未记录），才补一条连接的开始。
                append(
                    cur,
                    &fresh_connections(&events_path, cur, &current),
                    center_history::ConnectionEventKind::Connected,
                );
            }
            (None, None) => {}
        }
        if wrote > 0 && center_history::needs_events_trim(&events_path) {
            if let Err(e) = center_history::trim_events(
                &events_path,
                at_ms,
                center_history::CENTER_HISTORY_KEEP_MS,
            ) {
                eprintln!(
                    "[BinTierControl] 连接事件裁剪失败 {}: {e}",
                    events_path.display()
                );
            }
        }
        inner.history_account = account;
        inner.history_rooms = current;
        Ok(())
    }

    /// 退出前补记断开事件，不依赖采样线程再跑一轮。重复调用是幂等的。
    pub fn center_history_flush(&self) {
        // 退出清理时 Tauri 会 drop 托管状态，而清理线程可能正持有后台锁等待
        // 超时网络请求。这里只做非阻塞收尾：拿不到锁就跳过，绝不能拖死退出。
        let Ok(mut inner) = self.inner.try_lock() else {
            return;
        };
        flush_history_disconnect(&mut inner, now_ms());
    }

    /// 读取本账号最近 `hours` 小时的房间历史。
    ///
    /// `room` 是房间实例名（`network_name`）；为空或窗口内没有该房间时，
    /// 自动选最近有数据的房间。窗口上限 24 小时，与磁盘保留期一致。
    pub fn center_history(
        &self,
        hours: u64,
        room: Option<&str>,
    ) -> Result<CenterHistoryView, IpcError> {
        self.ensure_not_shutting_down()?;
        let mut inner = self.lock();
        let status = inner.mgr.center_status().map_err(IpcError::from)?;
        let hours = hours.clamp(1, center_history::CENTER_HISTORY_KEEP_MS / 3_600_000);
        let Some(account) = status.username.filter(|s| !s.trim().is_empty()) else {
            return Ok(CenterHistoryView {
                hours,
                ..CenterHistoryView::default()
            });
        };
        let base = inner.mgr.paths().base().to_path_buf();
        let records = center_history::read_records(&center_history::history_path(&base));
        let events = center_history::read_events(&center_history::history_events_path(&base));
        let since_ms = now_ms().saturating_sub(hours * 3_600_000);
        // 没有采样、只有连接事件的房间也要能选中：曲线为空，但时间线还有内容。
        let rooms = center_history::rooms_in_with_events(&records, &events, &account, since_ms);
        let selected = room
            .filter(|wanted| rooms.iter().any(|r| r.room == *wanted))
            .map(str::to_string)
            .or_else(|| rooms.first().map(|r| r.room.clone()));
        let points = selected
            .as_deref()
            .map(|room| center_history::points_for(&records, &account, room, since_ms))
            .unwrap_or_default();
        let mut room_events = selected
            .as_deref()
            .map(|room| center_history::events_for(&events, &account, room, since_ms))
            .unwrap_or_default();
        // 条数上限只影响时间线列表，计数仍按窗口内的全部事件算。
        let events_connected = room_events
            .iter()
            .filter(|e| e.kind == center_history::ConnectionEventKind::Connected)
            .count();
        let events_disconnected = room_events
            .iter()
            .filter(|e| e.kind == center_history::ConnectionEventKind::Disconnected)
            .count();
        let events_truncated = room_events.len() > center_history::CENTER_EVENTS_RETURN;
        let overflow = room_events
            .len()
            .saturating_sub(center_history::CENTER_EVENTS_RETURN);
        room_events.drain(..overflow);
        Ok(CenterHistoryView {
            hours,
            room: selected,
            rooms: rooms.into_iter().map(Into::into).collect(),
            points: points.into_iter().map(Into::into).collect(),
            events: room_events.into_iter().map(Into::into).collect(),
            events_connected,
            events_disconnected,
            events_truncated,
        })
    }

    /// 当前账号的登录会话与最近登录记录。
    pub fn center_security(&self) -> Result<CenterSecurityView, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner.mgr.center_security().map_err(IpcError::from)?.into())
    }

    /// 修改密码；返回被顺带下线的其他会话数。当前会话保留。
    pub fn center_password_change(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> Result<u64, IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_change_password(current_password, new_password)
            .map_err(IpcError::from)
    }

    /// 下线指定的其他登录会话。
    pub fn center_session_revoke(&self, session_id: &str) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_session_revoke(session_id)
            .map_err(IpcError::from)
    }

    /// 下线当前会话以外的全部登录会话。
    pub fn center_sessions_revoke_others(&self) -> Result<u64, IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_sessions_revoke_others()
            .map_err(IpcError::from)
    }

    /// 当前账号的设备列表。
    pub fn center_devices(&self) -> Result<Vec<CenterDeviceView>, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_devices()
            .map_err(IpcError::from)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// 重命名设备（只影响「我的设备」展示）。
    pub fn center_device_rename(
        &self,
        machine_id: &str,
        alias: &str,
    ) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_device_rename(machine_id, alias)
            .map_err(IpcError::from)
    }

    /// 移除或封禁设备；当前设备由实例层拒绝。
    pub fn center_device_remove(
        &self,
        machine_id: &str,
        block: bool,
    ) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_device_remove(machine_id, block)
            .map_err(IpcError::from)
    }

    /// 当前账号被封禁的设备。
    pub fn center_blocked_devices(&self) -> Result<Vec<CenterBlockedDeviceView>, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_blocked_devices()
            .map_err(IpcError::from)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// 解除设备封禁。
    pub fn center_device_unblock(&self, machine_id: &str) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_device_unblock(machine_id)
            .map_err(IpcError::from)
    }

    /// 我的房间列表。中心只返回展示字段，不包含对等入口与密钥。
    pub fn center_rooms(&self) -> Result<Vec<CenterRoomView>, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_rooms()
            .map_err(IpcError::from)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// 客户端可选择的服务器组（只含安全展示字段）。
    pub fn center_server_groups(&self) -> Result<Vec<CenterServerGroupView>, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_server_groups()
            .map_err(IpcError::from)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// 创建房间并自动加入本机；必须指定动态绑定的服务器组。
    pub fn center_room_create(
        &self,
        display_name: &str,
        server_group_id: &str,
    ) -> Result<CenterRoomView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_create(display_name, server_group_id)
            .map_err(IpcError::from)?
            .into())
    }

    /// 加入房间。
    pub fn center_room_join(&self, network_id: &str) -> Result<CenterRoomView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_join(network_id)
            .map_err(IpcError::from)?
            .into())
    }

    /// 退出房间（幂等）。
    pub fn center_room_leave(&self, network_id: &str) -> Result<CenterRoomView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_leave(network_id)
            .map_err(IpcError::from)?
            .into())
    }

    /// 重命名房间（房主专属，只改展示名）。
    pub fn center_room_rename(
        &self,
        network_id: &str,
        display_name: &str,
    ) -> Result<CenterRoomView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_rename(network_id, display_name)
            .map_err(IpcError::from)?
            .into())
    }

    /// 轮换房间网络密钥；返回共享重下发结果与是否需要重连。
    pub fn center_room_rotate_secret(
        &self,
        network_id: &str,
    ) -> Result<CenterRotateSecretView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_rotate_secret(network_id)
            .map_err(IpcError::from)?
            .into())
    }

    /// 删除房间（房主专属；好友共享会被一并撤销）。
    pub fn center_room_delete(&self, network_id: &str) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_room_delete(network_id)
            .map_err(IpcError::from)
    }

    /// 把设备成员移出房间；共享成员走 `center_room_unshare`。
    pub fn center_room_member_remove(
        &self,
        network_id: &str,
        member_key: &str,
    ) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_room_member_remove(network_id, member_key)
            .map_err(IpcError::from)
    }

    /// 房主更新成员备注或固定虚拟 IP；空字符串表示清除备注 / 恢复自动分配。
    pub fn center_room_member_update(
        &self,
        network_id: &str,
        member_key: &str,
        virtual_ipv4: Option<String>,
        note: Option<String>,
    ) -> Result<CenterRoomMemberUpdateView, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_member_update(network_id, member_key, virtual_ipv4, note)
            .map_err(IpcError::from)?
            .into())
    }

    /// 我的服务快捷入口。
    pub fn center_services(&self) -> Result<Vec<CenterServiceView>, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_services()
            .map_err(IpcError::from)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// 新增服务快捷入口（绑定本人创建的房间）。
    pub fn center_service_create(
        &self,
        input: CenterServiceInput,
    ) -> Result<CenterServiceView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_service_create(input.into_draft())
            .map_err(IpcError::from)?
            .into())
    }

    pub fn center_service_update(
        &self,
        service_id: &str,
        input: CenterServiceInput,
    ) -> Result<CenterServiceView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_service_update(service_id, input.into_draft())
            .map_err(IpcError::from)?
            .into())
    }

    pub fn center_service_delete(&self, service_id: &str) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_service_delete(service_id)
            .map_err(IpcError::from)
    }

    /// 打开服务：先从中心取回这条书签，再交给平台层拉起系统客户端。
    /// 主机名不从前端透传，避免任意地址进入系统客户端。
    pub fn center_service_open(&self, service_id: &str) -> Result<String, IpcError> {
        let inner = self.lock();
        let service = inner
            .mgr
            .center_service(service_id)
            .map_err(IpcError::from)?;
        bin_platform::open_service(
            &service.kind,
            &service.host,
            service.port,
            &service.username,
        )
        .map_err(|e| IpcError::internal(format!("打开服务失败：{e}")))
    }

    /// 服务地址文本（界面「复制」用）。
    pub fn center_service_copy(&self, service_id: &str) -> Result<String, IpcError> {
        let inner = self.lock();
        let service = inner
            .mgr
            .center_service(service_id)
            .map_err(IpcError::from)?;
        Ok(bin_platform::service_clipboard_text(
            &service.kind,
            &service.host,
            service.port,
            &service.username,
        ))
    }

    /// 房间成员：官方成员与好友共享成员合并后的展示字段。
    pub fn center_room_members(&self, network_id: &str) -> Result<CenterRoomMembersView, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_members(network_id)
            .map_err(IpcError::from)?
            .into())
    }

    /// 房主重试同步房间内下发失败的共享。
    pub fn center_room_share_resync(
        &self,
        network_id: &str,
    ) -> Result<CenterShareResyncView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_share_resync(network_id)
            .map_err(IpcError::from)?
            .into())
    }

    /// 房主的邀请码列表（不含明文）。
    pub fn center_room_invites(
        &self,
        network_id: &str,
    ) -> Result<Vec<CenterRoomInviteView>, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_invites(network_id)
            .map_err(IpcError::from)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// 房主查看某个邀请码的使用记录。
    pub fn center_room_invite_uses(
        &self,
        network_id: &str,
        invite_id: &str,
    ) -> Result<Vec<CenterRoomInviteUseView>, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_invite_uses(network_id, invite_id)
            .map_err(IpcError::from)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// 生成邀请码：明文只在这次返回值里出现。
    pub fn center_room_invite_create(
        &self,
        network_id: &str,
        expires_hours: i64,
        max_uses: i64,
        requires_approval: bool,
    ) -> Result<CenterCreatedRoomInviteView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_invite_create(
                network_id,
                expires_hours,
                max_uses,
                requires_approval,
            )
            .map_err(IpcError::from)?
            .into())
    }

    pub fn center_room_invite_revoke(
        &self,
        network_id: &str,
        invite_id: &str,
    ) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_room_invite_revoke(network_id, invite_id)
            .map_err(IpcError::from)
    }

    /// 用邀请码加入房间。
    pub fn center_room_invite_redeem(&self, code: &str) -> Result<CenterRoomView, IpcError> {
        let inner = self.lock();
        let room = inner
            .mgr
            .center_room_invite_redeem(code)
            .map_err(IpcError::from)?;
        let requested = room.share_state.as_deref() == Some("requested");
        let (title, body) = if requested {
            (
                "加入申请已提交",
                format!("已申请加入「{}」，等待房主确认。", room.display_name),
            )
        } else if room.joined {
            (
                "已加入新房间",
                format!("你通过邀请码加入了「{}」。", room.display_name),
            )
        } else {
            (
                "邀请码已兑换",
                format!("「{}」正在下发，稍后会自动加入。", room.display_name),
            )
        };
        inner.notify(
            NotificationEntry::new("info", "invite", title, body)
                .target("center", Some(room.network_id.clone()))
                .dedupe(if requested {
                    format!("invite-request:{}", room.network_id)
                } else {
                    format!("invite:{}", room.network_id)
                }),
            Some(60 * 1000),
        );
        // 已经真正加入的房间由兑换通知覆盖，写入基线避免下一次轮询再报一次
        // 「受邀加入新房间」。待房主确认/待下发的房间不能记基线，否则批准后
        // 就收不到「受邀加入」通知了。
        if room.joined {
            inner.remember_room(&room.network_id);
        }
        Ok(room.into())
    }

    /// 房主通过一条加入申请，返回配置下发失败的数量。
    pub fn center_room_share_approve(
        &self,
        network_id: &str,
        share_id: &str,
    ) -> Result<usize, IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_room_share_approve(network_id, share_id)
            .map_err(IpcError::from)
    }

    /// 房主拒绝一条加入申请。
    pub fn center_room_share_reject(
        &self,
        network_id: &str,
        share_id: &str,
    ) -> Result<(), IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .center_room_share_reject(network_id, share_id)
            .map_err(IpcError::from)
    }

    /// 好友、好友申请与我共享给好友的房间。
    pub fn center_friends(&self) -> Result<CenterFriendsView, IpcError> {
        self.ensure_not_shutting_down()?;
        let inner = self.lock();
        Ok(inner.mgr.center_friends().map_err(IpcError::from)?.into())
    }

    pub fn center_friend_add(&self, username: &str) -> Result<CenterFriendsView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_friend_add(username)
            .map_err(IpcError::from)?
            .into())
    }

    pub fn center_friend_respond(
        &self,
        request_id: i64,
        accept: bool,
    ) -> Result<CenterFriendsView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_friend_respond(request_id, accept)
            .map_err(IpcError::from)?
            .into())
    }

    pub fn center_friend_remove(&self, friend_user_id: i64) -> Result<CenterFriendsView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_friend_remove(friend_user_id)
            .map_err(IpcError::from)?
            .into())
    }

    /// 共享房间给好友，或调整已有共享的访问级别（`connect` / `view`）。
    pub fn center_room_share(
        &self,
        network_id: &str,
        friend_user_id: i64,
        access: &str,
    ) -> Result<CenterFriendsView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_share(network_id, friend_user_id, access)
            .map_err(IpcError::from)?
            .into())
    }

    pub fn center_room_unshare(
        &self,
        network_id: &str,
        friend_user_id: i64,
    ) -> Result<CenterFriendsView, IpcError> {
        let inner = self.lock();
        Ok(inner
            .mgr
            .center_room_unshare(network_id, friend_user_id)
            .map_err(IpcError::from)?
            .into())
    }

    // -- 实例查询 ------------------------------------------------------------

    pub fn list_instances(&self) -> Result<Vec<InstanceView>, IpcError> {
        let inner = self.lock();
        let all = inner.mgr.list().map_err(IpcError::from)?;
        let conflicts = detect_subnet_conflicts(&all);
        // 每个实例补上「最后一条事件」时间，侧栏才能显示真实相对时间。
        let (_, last_event) = read_events(&inner);
        let mut out = Vec::with_capacity(all.len());
        for cfg in &all {
            let status = inner
                .mgr
                .status(&cfg.id)
                .unwrap_or_else(|_| InstanceStatus::new(&cfg.id, &cfg.kernel_version, now_iso8601()));
            let mut view = inner.build_view(cfg, &status, &conflicts);
            view.last_event_at_ms = last_event.get(&cfg.id).copied();
            out.push(view);
        }
        Ok(out)
    }

    pub fn instance(&self, id: &str) -> Result<InstanceView, IpcError> {
        let inner = self.lock();
        inner.view(id)
    }

    pub fn preflight(&self, id: &str) -> Result<PreflightReport, IpcError> {
        let inner = self.lock();
        let issues = inner.mgr.preflight(id).map_err(IpcError::from)?;
        Ok(PreflightReport {
            id: id.to_string(),
            ok: issues.is_empty(),
            issues: issues.iter().map(|f| issue_of(*f)).collect(),
        })
    }

    // -- 实例写操作 ----------------------------------------------------------

    pub fn create_instance(&self, input: CreateInstanceInput) -> Result<InstanceView, IpcError> {
        let mut inner = self.lock();

        let mut cfg = InstanceConfig::new(&input.name);
        if let Some(kind) = input.kind {
            cfg.kind = kind;
        }
        if let Some(v) = input.kernel_version.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            let parsed = KernelVersion::parse(v).map_err(IpcError::from)?;
            require_supported_kernel(&parsed)?;
            cfg.kernel_version = parsed.as_str().to_string();
        }
        cfg.network.name = input
            .network_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&input.name)
            .to_string();
        cfg.network.ipv4 = normalize_ip(input.ipv4.as_deref());
        cfg.network.dhcp = input.dhcp;
        if let Some(l) = input.listeners {
            cfg.listeners = l;
        }
        let peers = parse_peers(&input.peers);
        if bin_config::CENTER_ONLY && !peers.is_empty() {
            return Err(IpcError::bad_input(
                "客户端只能使用中心下发的服务器",
                "删除手动填写的服务器地址；加入中心分配的网络后会自动下发",
            ));
        }
        // 中心构建里永远不落任何本地 peer：服务器只能由中心下发。
        cfg.peers = if bin_config::CENTER_ONLY {
            Vec::new()
        } else {
            peers
        };
        cfg.proxy_networks = parse_proxies(&input.proxy_networks);
        if let Some(a) = input.advanced {
            cfg.advanced = a;
        }
        cfg.socks5_port = input.socks5_port.filter(|p| *p > 0);

        // Relay 型不许带 ipv4：这里直接纠正，而不是留给 validate 报错。
        if cfg.kind == InstanceKind::Relay {
            cfg.network.ipv4 = None;
        }
        // socks5 端口只属于 Proxy 型；其他 kind 即使误传也清掉。
        if cfg.kind != InstanceKind::Proxy {
            cfg.socks5_port = None;
        }

        let created = inner
            .mgr
            .create(cfg, &input.secret)
            .map_err(IpcError::from)?;
        let status = inner
            .mgr
            .status(&created.id)
            .map_err(IpcError::from)?;
        let conflicts = detect_subnet_conflicts(&inner.mgr.list().unwrap_or_default());
        inner.record(
            "info",
            "lifecycle",
            Some(&created.id),
            &created.name,
            if created.kind == InstanceKind::Relay {
                "新建实例（仅中转）".to_string()
            } else if created.kind == InstanceKind::Proxy {
                format!(
                    "新建实例（无 TUN 代理 · SOCKS5 :{}）",
                    created.socks5_port.unwrap_or(0)
                )
            } else {
                format!(
                    "新建实例 · {}",
                    created.network.ipv4.as_deref().unwrap_or("虚拟地址由 DHCP 分配")
                )
            },
        );
        Ok(inner.build_view(&created, &status, &conflicts))
    }

    /// 部分更新。运行中的实例一律拒绝——改配置必须重启内核才生效，
    /// 静默「改完不生效」比报错更坏。
    pub fn update_instance(
        &self,
        id: &str,
        patch: UpdateInstanceInput,
    ) -> Result<InstanceView, IpcError> {
        let mut inner = self.lock();
        if inner.mgr.is_running(id) {
            return Err(IpcError::busy_running(id));
        }

        let mut cfg = inner.mgr.get(id).map_err(IpcError::from)?;

        if let Some(name) = patch.name.as_deref() {
            cfg.name = name.trim().to_string();
        }
        if let Some(net) = patch.network_name.as_deref() {
            cfg.network.name = net.trim().to_string();
        }
        if let Some(kind) = patch.kind {
            cfg.kind = kind;
            if kind == InstanceKind::Relay {
                cfg.network.ipv4 = None;
            }
            if kind != InstanceKind::Proxy {
                cfg.socks5_port = None;
            }
        }
        // `Some("")` 表示清空，`None` 表示不动。
        if let Some(ip) = patch.ipv4.as_deref() {
            cfg.network.ipv4 = normalize_ip(Some(ip));
        }
        if let Some(dhcp) = patch.dhcp {
            cfg.network.dhcp = dhcp;
        }
        // socks5 端口：`Some(0)` 清除，`Some(>0)` 设置，`None` 不动。
        if let Some(p) = patch.socks5_port {
            cfg.socks5_port = if p > 0 { Some(p) } else { None };
        }
        if let Some(v) = patch.kernel_version.as_deref() {
            let v = v.trim();
            if !v.is_empty() {
                let parsed = KernelVersion::parse(v).map_err(IpcError::from)?;
                require_supported_kernel(&parsed)?;
                if parsed.as_str() != cfg.kernel_version {
                    if !inner.mgr.kernels().is_installed(&parsed) {
                        return Err(IpcError::fault(FaultCode::KernelMissing)
                            .with_detail(format!("kernel {v} is not installed")));
                    }
                    cfg.kernel_version = parsed.as_str().to_string();
                }
            }
        }
        if let Some(l) = patch.listeners {
            cfg.listeners = l;
        }
        if let Some(peers) = patch.peers {
            let peers = parse_peers(&peers);
            if bin_config::CENTER_ONLY && !peers.is_empty() {
                return Err(IpcError::bad_input(
                    "客户端只能使用中心下发的服务器",
                    "删除手动填写的服务器地址；加入中心分配的网络后会自动下发",
                ));
            }
            cfg.peers = if bin_config::CENTER_ONLY {
                Vec::new()
            } else {
                peers
            };
        }
        if let Some(nets) = patch.proxy_networks {
            cfg.proxy_networks = parse_proxies(&nets);
        }
        if let Some(a) = patch.advanced {
            cfg.advanced = a;
        }

        cfg.validate().map_err(IpcError::from)?;
        inner.mgr.store().save_instance(&cfg).map_err(IpcError::from)?;

        if let Some(secret) = patch.secret.as_deref() {
            if !secret.trim().is_empty() {
                cfg = inner
                    .mgr
                    .rotate_secret(id, secret)
                    .map_err(IpcError::from)?;
            }
        }

        let status = inner.mgr.status(id).map_err(IpcError::from)?;
        let conflicts = detect_subnet_conflicts(&inner.mgr.list().unwrap_or_default());
        inner.record("info", "lifecycle", Some(id), &cfg.name, "配置已更新");
        Ok(inner.build_view(&cfg, &status, &conflicts))
    }

    pub fn remove_instance(&self, id: &str) -> Result<(), IpcError> {
        let mut inner = self.lock();
        // 名字要在删除前取：删完就查不到了，那条事件会变成无主语。
        let name = inner.name_of(id);
        inner.mgr.remove(id).map_err(IpcError::from)?;
        inner.metrics.remove(id);
        inner.last_pushed.remove(id);
        inner.started_at.remove(id);
        inner.sources.remove(id);
        inner.fault_seen.remove(id);
        inner.record("warn", "lifecycle", Some(id), &name, "实例已删除");
        Ok(())
    }

    pub fn start_instance(&self, id: &str) -> Result<InstanceView, IpcError> {
        let mut inner = self.lock();
        // 前置检查先跑：让用户先看到「缺内核」而不是「启动失败」。
        // 这与「启动失败」是两件事：这里直接拒绝且不改状态机，
        // 否则一次「缺内核」会把实例永久涂红，用户补好内核还得手动清故障。
        let issues = inner.mgr.preflight(id).map_err(IpcError::from)?;
        // 冲突/密钥/内核缺失都属于硬阻断；端口占用留给启动阶段判断。
        if let Some(fatal) = issues.iter().find(|f| {
            matches!(
                f,
                FaultCode::KernelMissing
                    | FaultCode::KernelChecksumMismatch
                    | FaultCode::KernelNotExecutable
                    | FaultCode::SecretUnavailable
                    | FaultCode::SubnetConflict
                    | FaultCode::PortConflict
            )
        }) {
            // 启动被拒也要留痕：用户过一会回来看事件流，得知道「点了启动但没起来」的原因。
            let name = inner.name_of(id);
            let text = format!("启动被拒：{} {}", fatal.code(), fatal.message());
            inner.record("error", "fault", Some(id), &name, text);
            return Err(IpcError::fault(*fatal)
                .with_detail(format!("preflight(`{id}`) reported {}", fatal.code())));
        }

        inner.mgr.forget_observations(id);
        let st = match inner.mgr.start(id, self.detach_children) {
            Ok(st) => st,
            Err(e) => {
                let err = IpcError::from(e);
                let name = inner.name_of(id);
                let text = format!("启动失败：{} {}", err.code, err.message);
                inner.record("error", "fault", Some(id), &name, text);
                return Err(err);
            }
        };
        inner.metrics.insert(id.to_string(), MetricsRing::new(DEFAULT_CAPACITY));
        inner.last_pushed.insert(id.to_string(), st.clone());
        inner.started_at.insert(id.to_string(), now_ms());
        inner.fault_seen.remove(id);
        let view = inner.view(id)?;
        let text = if view.kind == InstanceKind::Relay {
            "已启动 · 仅中转".to_string()
        } else if view.kind == InstanceKind::Proxy {
            format!(
                "已启动 · 无 TUN 代理 · SOCKS5 127.0.0.1:{}",
                view.socks5_port.unwrap_or(0)
            )
        } else {
            format!(
                "已启动 · {}",
                view.ipv4.as_deref().unwrap_or("虚拟地址等待分配")
            )
        };
        let name = view.name.clone();
        inner.record("info", "lifecycle", Some(id), &name, text);
        Ok(view)
    }

    pub fn stop_instance(&self, id: &str) -> Result<InstanceView, IpcError> {
        let mut inner = self.lock();
        let st = inner
            .mgr
            .stop(id, STOP_GRACE_MS)
            .map_err(IpcError::from)?;
        inner.metrics.remove(id);
        inner.mgr.forget_observations(id);
        inner.started_at.remove(id);
        inner.sources.remove(id);
        inner.fault_seen.remove(id);
        inner.last_pushed.insert(id.to_string(), st);
        let view = inner.view(id)?;
        let name = view.name.clone();
        inner.record("info", "lifecycle", Some(id), &name, "已停止");
        Ok(view)
    }

    pub fn restart_instance(&self, id: &str) -> Result<InstanceView, IpcError> {
        {
            let mut inner = self.lock();
            if inner.mgr.is_running(id) {
                let st = inner.mgr.stop(id, STOP_GRACE_MS).map_err(IpcError::from)?;
                inner.metrics.remove(id);
                inner.mgr.forget_observations(id);
                inner.sources.remove(id);
                inner.last_pushed.insert(id.to_string(), st);
            }
        }
        self.start_instance(id)
    }

    // -- 内核 ---------------------------------------------------------------

    pub fn list_kernels(&self) -> Result<Vec<KernelView>, IpcError> {
        let inner = self.lock();
        list_kernels_locked(&inner)
    }

    pub fn probe_kernel(&self, version: &str) -> Result<Vec<String>, IpcError> {
        let inner = self.lock();
        let v = KernelVersion::parse(version).map_err(IpcError::from)?;
        require_supported_kernel(&v)?;
        let caps = inner.mgr.kernels().probe(&v).map_err(IpcError::from)?;
        Ok(caps.to_vec())
    }

    pub fn import_kernel(&self, input: ImportKernelInput) -> Result<KernelView, IpcError> {
        let inner = self.lock();
        let v = KernelVersion::parse(&input.version).map_err(IpcError::from)?;
        require_supported_kernel(&v)?;
        // 版本号是用户填的；必须问二进制自己，防止把旧内核标成 2.7.1 混进来。
        let detected =
            bin_kernel::detect_version(Path::new(&input.core_path)).map_err(IpcError::from)?;
        if !detected.is_supported() {
            return Err(unsupported_kernel_error(&detected));
        }
        if detected != v {
            return Err(IpcError::bad_input(
                "版本号与内核二进制不一致",
                format!(
                    "填写的版本是 {v}，实际检测到 {detected}；请改成实际版本或换用正确的 core.exe"
                ),
            )
            .with_detail(format!("declared={v} detected={detected}")));
        }
        let install = inner
            .mgr
            .kernels()
            .import_local(
                &v,
                KernelChannel::Stable,
                Path::new(&input.core_path),
                Path::new(&input.cli_path),
            )
            .map_err(IpcError::from)?;
        let _ = install;
        // 导入后立刻探测：能力指纹决定启动参数，晚探测就是晚踩坑。
        let _ = inner.mgr.kernels().probe(&v);
        let manifest = inner.mgr.kernels().install(&v).map_err(IpcError::from)?;
        let usage = kernel_usage_map(&inner.mgr.list().map_err(IpcError::from)?);
        Ok(kernel_view(
            inner.mgr.paths(),
            &manifest.manifest,
            usage.get(manifest.manifest.version.as_str()).cloned().unwrap_or_default(),
            manifest.manifest.version.as_str() == inner.mgr.store().global().map_err(IpcError::from)?.default_kernel_version,
        ))
    }

    pub fn verify_kernel(&self, version: &str) -> Result<VerifyView, IpcError> {
        let inner = self.lock();
        let v = KernelVersion::parse(version).map_err(IpcError::from)?;
        let r = inner.mgr.kernels().verify(&v).map_err(IpcError::from)?;
        Ok(VerifyView {
            version: r.version.as_str().to_string(),
            ok: r.is_ok(),
            core_ok: r.core_ok,
            cli_ok: r.cli_ok,
            expected_core: r.expected_core,
            actual_core: r.actual_core,
            expected_cli: r.expected_cli,
            actual_cli: r.actual_cli,
        })
    }

    /// 列出官方 releases 上可下载的内核（含本机已装标记）。
    pub fn list_remote_kernels(&self) -> Result<Vec<RemoteKernelView>, IpcError> {
        let inner = self.lock();
        let remote = bin_kernel::fetch_catalog().map_err(IpcError::from)?;
        let store = inner.mgr.kernels();
        Ok(remote
            .iter()
            .map(|r| RemoteKernelView {
                version: r.version.as_str().to_string(),
                channel: match r.channel {
                    KernelChannel::Stable => "stable".to_string(),
                    KernelChannel::Prerelease => "prerelease".to_string(),
                },
                tag: r.tag.clone(),
                published_at: r.published_at.clone(),
                asset_name: r.asset_name.clone(),
                asset_size: r.asset_size,
                download_url: r.download_url.clone(),
                html_url: r.html_url.clone(),
                installed: store.is_installed(&r.version),
            })
            .collect())
    }

    /// 下载并安装指定版本。已装则覆盖重装（下载是明确用户意图）。
    ///
    /// `progress`：可选进度回调（阶段 + 字节数），桌面壳拿去 emit 给前端画
    /// 进度条；`None` 时只把阶段变化记进事件流。
    ///
    /// **下载全程不持 `inner` 锁**：32MB 资产要几十秒，持锁会让 1Hz 采集线程
    /// 和所有 UI 命令一起堵住，表现就是「点下载整个界面卡死」。下载与解压只碰
    /// 内核目录，不碰实例状态，因此可以放开锁；只有事件写入与收尾读配置这两处
    /// 短暂进锁。
    pub fn download_kernel(
        &self,
        input: DownloadKernelInput,
        progress: Option<&dyn Fn(bin_kernel::KernelProgress)>,
    ) -> Result<KernelView, IpcError> {
        let v = KernelVersion::parse(&input.version).map_err(IpcError::from)?;
        require_supported_kernel(&v)?;
        {
            // 目录抓取本身走网络，同样不该持锁；只借一下内核目录。
            let inner = self.lock();
            inner.record("info", "kernel", None, &format!("下载内核 {}", v), "开始下载");
        }
        let remote = bin_kernel::fetch_catalog().map_err(IpcError::from)?;
        let pick = remote
            .iter()
            .find(|r| r.version == v)
            .ok_or_else(|| {
                IpcError::fault(FaultCode::KernelMissing).with_detail(format!(
                    "version {v} not found in upstream releases catalog"
                ))
            })?
            .clone();

        let name = format!("下载内核 {}", v);
        let mut last_stage = String::new();
        // 进度/阶段事件每次都重新拿锁，写完立刻释放。
        // KernelStore 只是个目录句柄，拿根路径另建一个即可，不必让下载过程
        // 持有 Inner 锁。
        let store = {
            let inner = self.lock();
            bin_kernel::KernelStore::new(inner.mgr.kernels().root().to_path_buf())
        };
        let install = bin_kernel::download_and_install(&store, &pick, &mut |p| {
            if p.stage != last_stage {
                last_stage = p.stage.clone();
                self.lock().record("info", "kernel", None, &name, &p.stage);
            }
            if let Some(cb) = progress {
                cb(p);
            }
        })
        .map_err(IpcError::from)?;

        let inner = self.lock();
        // 下载后立刻探测能力指纹，与本地导入同语义。
        let _ = inner.mgr.kernels().probe(&v);
        let manifest = inner.mgr.kernels().install(&v).map_err(IpcError::from)?;
        let _ = install;
        let label = match pick.channel {
            KernelChannel::Stable => "stable",
            KernelChannel::Prerelease => "prerelease",
        };
        inner.record(
            "info",
            "kernel",
            None,
            &name,
            format!("已安装 · {label}"),
        );
        let usage = kernel_usage_map(&inner.mgr.list().map_err(IpcError::from)?);
        Ok(kernel_view(
            inner.mgr.paths(),
            &manifest.manifest,
            usage.get(manifest.manifest.version.as_str()).cloned().unwrap_or_default(),
            manifest.manifest.version.as_str()
                == inner.mgr.store().global().map_err(IpcError::from)?.default_kernel_version,
        ))
    }

    /// 设为全局默认内核。新建实例继承它；已存在的实例各自记着自己的版本，不受影响。
    pub fn set_default_kernel(&self, version: &str) -> Result<SystemView, IpcError> {
        {
            let inner = self.lock();
            let v = KernelVersion::parse(version).map_err(IpcError::from)?;
            require_supported_kernel(&v)?;
            if !inner.mgr.kernels().is_installed(&v) {
                return Err(IpcError::fault(FaultCode::KernelMissing)
                    .with_detail(format!("kernel {v} is not installed")));
            }
            let mut global = inner.mgr.store().global().map_err(IpcError::from)?;
            if global.default_kernel_version != v.as_str() {
                global.default_kernel_version = v.as_str().to_string();
                inner.mgr.store().save_global(&global).map_err(IpcError::from)?;
                inner.record("info", "kernel", None, "默认内核", format!("已设为 {v}"));
            }
        }
        // 锁已释放再取 SystemView，避免重入死锁。
        self.system_info()
    }

    /// 卸载内核，返回刷新后的列表。
    ///
    /// 守卫逐条说清楚为什么不行，别让用户猜：
    /// bundled（随包发布）→ 实例占用（先改实例或删实例，运行中的实例还占着
    /// 文件句柄，必须先停）。
    ///
    /// 不再设「默认内核不可卸载」守卫：默认版本固定为 2.7.1，禁止卸载会让
    /// 损坏的本地安装无法离线重装；删除后可在内核中心重新下载或导入。
    pub fn uninstall_kernel(&self, version: &str) -> Result<Vec<KernelView>, IpcError> {
        let inner = self.lock();
        let v = KernelVersion::parse(version).map_err(IpcError::from)?;
        let instances = inner.mgr.list().map_err(IpcError::from)?;
        let users: Vec<&bin_config::InstanceConfig> = instances
            .iter()
            .filter(|i| i.kernel_version == v.as_str())
            .collect();
        if !users.is_empty() {
            let names: Vec<String> = users.iter().map(|i| i.name.clone()).collect();
            let running: Vec<String> = users
                .iter()
                .filter(|i| inner.mgr.is_running(&i.id))
                .map(|i| i.name.clone())
                .collect();
            let mut detail = format!("被实例占用：{}", names.join("、"));
            if !running.is_empty() {
                detail.push_str(&format!("；其中正在运行：{}（先停止或重启到其它内核）", running.join("、")));
            }
            return Err(IpcError::fault(FaultCode::ConfigInvalid).with_detail(detail));
        }
        inner.mgr.kernels().uninstall(&v).map_err(IpcError::from)?;
        inner.record("info", "kernel", None, "卸载内核", format!("已卸载 {v}"));
        list_kernels_locked(&inner)
    }

    // -- 观测 ---------------------------------------------------------------

    pub fn metrics(&self, id: &str) -> Result<MetricsView, IpcError> {
        let mut inner = self.lock();
        // 与 topology() 一致：**按需真采一次**再读环。
        // 只读环会在采集线程没跑/没跟上时让曲线永远不动。
        let mut traffic_source = bin_instance::TrafficSource::None;
        if inner.mgr.is_running(id) {
            if let Ok(sample) = inner.mgr.sample(id) {
                traffic_source = sample.traffic_source;
                inner.sources.insert(id.to_string(), sample.traffic_source);
                let tick = MetricsTick {
                    at_ms: now_ms(),
                    tx_bytes: sample.tx_bytes,
                    rx_bytes: sample.rx_bytes,
                    latency_ms: sample.latency_ms,
                };
                let ring = inner
                    .metrics
                    .entry(id.to_string())
                    .or_insert_with(|| MetricsRing::new(DEFAULT_CAPACITY));
                ring.push(tick);
            }
        }
        let ring = inner.metrics.get(id);
        Ok(MetricsView {
            id: id.to_string(),
            capacity: ring.map(MetricsRing::capacity).unwrap_or(DEFAULT_CAPACITY),
            samples: ring.map(|r| r.iter().copied().collect()).unwrap_or_default(),
            rate: ring.map(MetricsRing::latest_rate).unwrap_or_default(),
            avg_latency_ms: ring.and_then(MetricsRing::avg_latency),
            traffic_source,
        })
    }

    /// 采一次拓扑（会更新内部快照，并推动 `rpc_unreachable` 标记）。
    pub fn topology(&self, id: &str) -> Result<TopologyView, IpcError> {
        let mut inner = self.lock();
        let mut sample = inner.mgr.sample(id).map_err(IpcError::from)?;
        redact::scrub_topology(&mut sample.diff);
        let mut peers = inner.mgr.peers_snapshot(id);
        redact::scrub_peers(&mut peers);
        Ok(TopologyView {
            id: id.to_string(),
            diff: sample.diff,
            peers,
        })
    }

    pub fn node(&self, id: &str) -> Result<NodeView, IpcError> {
        let inner = self.lock();
        let mut node = inner.mgr.cli_client(id)?.node().map_err(IpcError::from)?;
        redact::scrub_node(&mut node);
        Ok(NodeView(node))
    }

    /// 详情页一次拿全：一次采样同时产出 metrics 与 topology，再补一次 node。
    ///
    /// 和分别调三条命令相比：`easytier-cli` 子进程从 4 个降到 3 个，
    /// 全局锁只进一次，而且曲线与拓扑来自同一时刻，不会短暂对不上。
    pub fn instance_detail(&self, id: &str) -> Result<InstanceDetailView, IpcError> {
        let mut inner = self.lock();
        let running = inner.mgr.is_running(id);
        let mut traffic_source = TrafficSource::None;
        let mut topology = TopologyView {
            id: id.to_string(),
            diff: TopologyDiff::default(),
            peers: Vec::new(),
        };

        if running {
            let sample = inner.mgr.sample(id).map_err(IpcError::from)?;
            traffic_source = sample.traffic_source;
            inner.sources.insert(id.to_string(), sample.traffic_source);
            let tick = MetricsTick {
                at_ms: now_ms(),
                tx_bytes: sample.tx_bytes,
                rx_bytes: sample.rx_bytes,
                latency_ms: sample.latency_ms,
            };
            inner
                .metrics
                .entry(id.to_string())
                .or_insert_with(|| MetricsRing::new(DEFAULT_CAPACITY))
                .push(tick);
            topology.diff = sample.diff;
            topology.peers = inner.mgr.peers_snapshot(id);
            redact::scrub_topology(&mut topology.diff);
            redact::scrub_peers(&mut topology.peers);
        }

        let metrics = {
            let ring = inner.metrics.get(id);
            MetricsView {
                id: id.to_string(),
                capacity: ring.map(MetricsRing::capacity).unwrap_or(DEFAULT_CAPACITY),
                samples: ring.map(|r| r.iter().copied().collect()).unwrap_or_default(),
                rate: ring.map(MetricsRing::latest_rate).unwrap_or_default(),
                avg_latency_ms: ring.and_then(MetricsRing::avg_latency),
                traffic_source,
            }
        };

        // node 只影响「本机信息」这一块，读不到就退化为 None，不拖垮整条详情。
        let node = if running {
            inner
                .mgr
                .cli_client(id)
                .ok()
                .and_then(|c| c.node().ok())
                .map(|mut n| {
                    redact::scrub_node(&mut n);
                    NodeView(n)
                })
        } else {
            None
        };

        Ok(InstanceDetailView {
            metrics,
            topology,
            node,
        })
    }

    pub fn routes(&self, id: &str) -> Result<RoutesView, IpcError> {
        let inner = self.lock();
        let mut routes = inner.mgr.cli_client(id)?.routes().map_err(IpcError::from)?;
        for route in &mut routes {
            redact::scrub_route(route);
        }
        Ok(RoutesView(routes))
    }

    // -- 总览（仪表盘） ------------------------------------------------------

    /// 一次调用拿到所有实例的聚合视图。
    ///
    /// 设计要点：
    /// 1. **不重复采样**。数据来自采集线程已填好的环形缓冲，只有「真的过期」才补采一次；
    ///    没有 TTL 兜底的话，总览每 2s 会给 N 个实例各 spawn 一次 `easytier-cli`；
    /// 2. **单实例失败不冒泡**。某个实例 RPC 死了不该让整个总览报错，
    ///    失败只体现在 `sampling.failed` 与该卡片的 `stale_ms` 上；
    /// 3. `fast = true` 只读缓存不采样，给首屏用（否则首屏要等 N × 采样超时）。
    pub fn dashboard(&self, fast: bool) -> Result<DashboardView, IpcError> {
        let mut inner = self.lock();
        let now = now_ms();
        let all = inner.mgr.list().map_err(IpcError::from)?;
        let conflicts = detect_subnet_conflicts(&all);

        let mut sampling = DashboardSampling {
            fast,
            ..Default::default()
        };
        let mut rows = Vec::with_capacity(all.len());

        // 读一次时间线，两处用：底部事件流取最新 24 条，各实例取「最后一条事件」时间。
        // 多读 200 行的成本可以忽略（同一个文件的顺序读），换来的是卡片上的相对时间
        // 不再依赖会被伪造的 `since`。
        let (all_events, last_event) = read_events(&inner);

        // 「失效事件」= 主语已被删除的条目（demo-* 之类残留会永远留在文件里）。
        // 数出来交给前端，为 0 时就不显示清理入口，避免一个点了没反应的按钮。
        let live_ids: BTreeSet<&str> = all.iter().map(|c| c.id.as_str()).collect();
        let orphan_events = all_events
            .iter()
            .filter(|e| {
                e.instance_id
                    .as_deref()
                    .is_some_and(|id| !live_ids.contains(id))
            })
            .count();

        for cfg in &all {
            let status = inner
                .mgr
                .status(&cfg.id)
                .unwrap_or_else(|_| InstanceStatus::new(&cfg.id, &cfg.kernel_version, now_iso8601()));
            let running = status.state == InstanceState::Running;

            let age = inner
                .metrics
                .get(&cfg.id)
                .and_then(|r| r.last())
                .map(|t| now.saturating_sub(t.at_ms));
            let in_grace = inner
                .started_at
                .get(&cfg.id)
                .is_some_and(|&t0| now.saturating_sub(t0) < RPC_GRACE_MS);

            if needs_sample(running, age, in_grace, fast) {
                match inner.mgr.sample(&cfg.id) {
                    Ok(sample) => {
                        inner.started_at.remove(&cfg.id);
                        let tick = MetricsTick {
                            at_ms: now,
                            tx_bytes: sample.tx_bytes,
                            rx_bytes: sample.rx_bytes,
                            latency_ms: sample.latency_ms,
                        };
                        inner
                            .metrics
                            .entry(cfg.id.clone())
                            .or_insert_with(|| MetricsRing::new(DEFAULT_CAPACITY))
                            .push(tick);
                        inner.sources.insert(cfg.id.clone(), sample.traffic_source);
                        sampling.sampled += 1;
                    }
                    Err(_) => sampling.failed += 1,
                }
            } else if !running || in_grace {
                sampling.skipped += 1;
            } else {
                sampling.cached += 1;
            }

            let last_at = last_event.get(&cfg.id).copied();
            rows.push(inner.dashboard_row(cfg, &status, &conflicts, now, running, last_at));
        }

        let totals = totals_of(&rows);
        // 新→旧：前端直接顺序渲染，不用为「倒序」再排一次。
        // 从盘上读，所以 CLI 另一个进程写下的事件这里也看得见。
        let recent: Vec<TimelineEntry> = all_events.into_iter().take(TIMELINE_RETURN).collect();
        Ok(DashboardView {
            generated_at_ms: now,
            instances: rows,
            totals,
            sampling,
            recent,
            orphan_events,
        })
    }

    /// 清掉指向已删除实例的事件，返回删了几条。
    ///
    /// 为什么不提供「全部清空」：卡片上的「x 分钟前停止」只有事件流这一个可信
    /// 来源（`status.since` 跨进程会被填成本次读取时刻），一键清空等于把还活着的
    /// 实例的时间线一起抹掉。这里只删主语已经不存在的事件 —— 它们描述的本来就是
    /// 已经不在了的东西。
    pub fn purge_events(&self) -> Result<PurgeEventsView, IpcError> {
        let inner = self.lock();
        let path = inner.mgr.paths().base().join(TIMELINE_FILE);
        let live: BTreeSet<String> = inner
            .mgr
            .list()
            .map_err(IpcError::from)?
            .into_iter()
            .map(|c| c.id)
            .collect();

        let all = read_timeline(&path, TIMELINE_KEEP); // 新→旧
        let total = all.len();
        let kept: Vec<TimelineEntry> = all
            .into_iter()
            .filter(|e| match &e.instance_id {
                Some(id) => live.contains(id),
                None => true,
            })
            .collect();
        let removed = total - kept.len();

        if removed > 0 {
            // 落盘顺序是旧→新，读出来是新的，写回前翻一次。
            let oldest_first: Vec<TimelineEntry> = kept.iter().rev().cloned().collect();
            write_timeline(&path, &oldest_first)
                .map_err(|e| IpcError::internal(format!("{}: {e}", path.display())))?;
        }

        Ok(PurgeEventsView {
            removed,
            kept: kept.len(),
        })
    }

    /// 按网络名聚合实例，给总览页左侧的网络栏用。
    ///
    /// 只用 `network.name` 作键：secret 在本地是逐实例的 `dpapi:inst:<id>` 引用，
    /// 不可比，同名不同密钥的两组会被并到一起。这一点写进了 [`NetworkView`] 的
    /// 注释，等 secret 有可比较的指纹再收紧。
    pub fn networks(&self) -> Result<Vec<NetworkView>, IpcError> {
        let inner = self.lock();
        networks_of(&inner)
    }

    /// 写一条网络档案，返回**刷新后的整个网络列表**。
    ///
    /// 返回整表而不是单条：档案只影响一个网络的备注/网段，但前端拿到整表就能
    /// 直接替换，不用自己做「合并一条到列表里」这种容易错的事。
    pub fn upsert_network(&self, input: UpsertNetworkInput) -> Result<Vec<NetworkView>, IpcError> {
        let inner = self.lock();
        let name = input.name.trim();
        if name.is_empty() {
            return Err(IpcError::bad_input(
                "网络名不能为空",
                "网络名要和实例里的「网络名」完全一致",
            ));
        }
        inner
            .mgr
            .store()
            .upsert_network(name, &input.note, input.cidr.as_deref())
            .map_err(network_input_error)?;
        networks_of(&inner)
    }

    // -- 服务器节点档案 ------------------------------------------------------

    /// 全部服务器节点（按名字排序）。
    pub fn servers(&self) -> Result<Vec<ServerView>, IpcError> {
        // 中心构建没有「服务器地址簿」：服务器只能由中心下发。
        if bin_config::CENTER_ONLY {
            return Ok(Vec::new());
        }
        Ok(servers_of(&self.lock()))
    }

    /// 新增服务器节点，返回刷新后的整张列表。
    pub fn add_server(&self, input: AddServerInput) -> Result<Vec<ServerView>, IpcError> {
        if bin_config::CENTER_ONLY {
            return Err(IpcError::bad_input(
                "客户端只能使用中心下发的服务器",
                "无需维护服务器地址簿；中心会把可用服务器随网络一起下发",
            ));
        }
        let inner = self.lock();
        if input.name.trim().is_empty() {
            return Err(IpcError::bad_input(
                "服务器名不能为空",
                "起个能认出来的名字，例如「公共节点」",
            ));
        }
        inner
            .mgr
            .store()
            .add_server(&input.name, &input.addr, &input.note)
            .map_err(server_input_error)?;
        Ok(servers_of(&inner))
    }

    /// 按 id 更新服务器节点，返回刷新后的整张列表。
    pub fn update_server(
        &self,
        server_id: &str,
        input: UpdateServerInput,
    ) -> Result<Vec<ServerView>, IpcError> {
        if bin_config::CENTER_ONLY {
            return Err(IpcError::bad_input(
                "客户端只能使用中心下发的服务器",
                "无需维护服务器地址簿；中心会把可用服务器随网络一起下发",
            ));
        }
        let inner = self.lock();
        if input.name.trim().is_empty() {
            return Err(IpcError::bad_input(
                "服务器名不能为空",
                "起个能认出来的名字，例如「公共节点」",
            ));
        }
        inner
            .mgr
            .store()
            .update_server(server_id, &input.name, &input.addr, &input.note)
            .map_err(server_input_error)?;
        Ok(servers_of(&inner))
    }

    /// 按 id 删除服务器节点，返回刷新后的整张列表。
    pub fn remove_server(&self, server_id: &str) -> Result<Vec<ServerView>, IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .store()
            .delete_server(server_id)
            .map_err(server_input_error)?;
        Ok(servers_of(&inner))
    }

    // -- 服务 ---------------------------------------------------------------

    /// 全部服务（按名字排序），带目标实例的名字与运行状态。
    pub fn services(&self) -> Result<Vec<ServiceView>, IpcError> {
        let inner = self.lock();
        services_of(&inner)
    }

    /// 按 id 取一条服务档案，给「打开」命令用。
    pub fn service(&self, service_id: &str) -> Result<bin_config::ServiceProfile, IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .store()
            .service(service_id)
            .map_err(IpcError::from)?
            .ok_or_else(|| IpcError::bad_input("服务不存在", "可能已被删除，刷新列表后重试"))
    }

    /// 新增服务，返回刷新后的整张列表。
    pub fn add_service(&self, input: AddServiceInput) -> Result<Vec<ServiceView>, IpcError> {
        let inner = self.lock();
        if input.name.trim().is_empty() {
            return Err(IpcError::bad_input(
                "服务名不能为空",
                "起个能认出来的名字，例如「NAS 管理页」",
            ));
        }
        inner
            .mgr
            .store()
            .add_service(
                &input.name,
                input.kind,
                &input.instance_id,
                &input.host,
                input.port,
                &input.username,
                &input.note,
            )
            .map_err(service_input_error)?;
        services_of(&inner)
    }

    /// 按 id 全量更新服务，返回刷新后的整张列表。
    pub fn update_service(
        &self,
        service_id: &str,
        input: UpdateServiceInput,
    ) -> Result<Vec<ServiceView>, IpcError> {
        let inner = self.lock();
        if input.name.trim().is_empty() {
            return Err(IpcError::bad_input(
                "服务名不能为空",
                "起个能认出来的名字，例如「NAS 管理页」",
            ));
        }
        inner
            .mgr
            .store()
            .update_service(
                service_id,
                &input.name,
                input.kind,
                &input.instance_id,
                &input.host,
                input.port,
                &input.username,
                &input.note,
            )
            .map_err(service_input_error)?;
        services_of(&inner)
    }

    /// 按 id 删除服务，返回刷新后的整张列表。
    pub fn remove_service(&self, service_id: &str) -> Result<Vec<ServiceView>, IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .store()
            .delete_service(service_id)
            .map_err(service_input_error)?;
        services_of(&inner)
    }

    // -- ACL（本机防火墙代偿） ----------------------------------------------

    /// 全部 ACL 规则（按名字排序）。
    pub fn acl_rules(&self) -> Result<Vec<AclRuleView>, IpcError> {
        let inner = self.lock();
        acl_views(&inner)
    }

    /// 新增或更新一条规则；`rule_id = None` 表示新增。返回刷新后的整表。
    pub fn upsert_acl_rule(
        &self,
        rule_id: Option<&str>,
        input: UpsertAclRuleInput,
    ) -> Result<Vec<AclRuleView>, IpcError> {
        let inner = self.lock();
        if input.name.trim().is_empty() {
            return Err(IpcError::bad_input(
                "规则名不能为空",
                "起个能看懂的名字，例如「只允许办公室网段访问 NAS」",
            ));
        }
        let mut rule = bin_config::AclRule::new(
            &input.name,
            input.action,
            input.direction,
            input.protocol,
            input.local_port,
            &input.remote_cidr,
        );
        rule.enabled = input.enabled;
        rule.note = input.note.trim().to_string();
        let store = inner.mgr.store();
        match rule_id {
            Some(id) => store.update_acl_rule(id, rule).map_err(acl_input_error)?,
            None => store.add_acl_rule(rule).map_err(acl_input_error)?,
        };
        acl_views(&inner)
    }

    /// 删除一条规则，返回刷新后的整表。
    pub fn remove_acl_rule(&self, rule_id: &str) -> Result<Vec<AclRuleView>, IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .store()
            .delete_acl_rule(rule_id)
            .map_err(acl_input_error)?;
        acl_views(&inner)
    }

    /// 预览将要执行的 PowerShell（不改系统）。
    pub fn preview_acl(&self) -> Result<String, IpcError> {
        let inner = self.lock();
        Ok(bin_platform::build_script(&acl_specs(&inner)?))
    }

    /// 应用规则：先清掉 BinTierControl 自己建的旧规则，再按当前档案重建。
    ///
    /// 必须管理员：`New-NetFirewallRule` 普通权限会被拒，这里提前给 `E5001`
    /// 让人话卡直接提示需要管理员授权。
    pub fn apply_acl(&self) -> Result<ApplyAclView, IpcError> {
        let inner = self.lock();
        let specs = acl_specs(&inner)?;
        if !bin_platform::is_elevated() {
            return Err(IpcError::fault(FaultCode::PermissionRequired));
        }
        let applied = bin_platform::apply_acl(&specs).map_err(|e| {
            IpcError::new(
                code::FIREWALL,
                "应用 ACL 失败",
                "确认以管理员身份运行；展开详情可看到 PowerShell 的原始输出",
            )
            .with_detail(e.to_string())
        })?;
        Ok(ApplyAclView {
            applied,
            script: bin_platform::build_script(&specs),
        })
    }

    // -- 成员簿（本地化，不触云） ------------------------------------------

    pub fn members(&self) -> Result<Vec<MemberView>, IpcError> {
        let inner = self.lock();
        members_of(&inner)
    }

    /// `member_id = None` 表示新增；返回刷新后的整表。
    pub fn upsert_member(
        &self,
        member_id: Option<&str>,
        input: UpsertMemberInput,
    ) -> Result<Vec<MemberView>, IpcError> {
        let inner = self.lock();
        if input.name.trim().is_empty() {
            return Err(IpcError::bad_input(
                "成员名不能为空",
                "写个能认出来的名字，例如「小李的笔记本」",
            ));
        }
        let mut member = bin_config::MemberProfile::new(&input.name, input.role);
        member.instance_id = input.instance_id.filter(|s| !s.trim().is_empty());
        member.note = input.note.trim().to_string();
        let store = inner.mgr.store();
        match member_id {
            Some(id) => store.update_member(id, member).map_err(member_input_error)?,
            None => store.add_member(member).map_err(member_input_error)?,
        };
        members_of(&inner)
    }

    pub fn remove_member(&self, member_id: &str) -> Result<Vec<MemberView>, IpcError> {
        let inner = self.lock();
        inner
            .mgr
            .store()
            .delete_member(member_id)
            .map_err(member_input_error)?;
        members_of(&inner)
    }

    /// 生成邀请链接，并把「最近邀请时间 / 绑定实例」写回成员档案。
    ///
    /// 不持有锁调用 `share_instance`：那个方法自己要加锁，嵌套会死锁。
    pub fn invite_member(
        &self,
        member_id: &str,
        instance_id: &str,
        include_secret: bool,
    ) -> Result<MemberInviteView, IpcError> {
        {
            let inner = self.lock();
            let members = inner.mgr.store().members().map_err(IpcError::from)?;
            if !members.iter().any(|m| m.id == member_id) {
                return Err(IpcError::bad_input("成员不存在", "刷新列表后重试"));
            }
        }
        let link = self.share_instance(instance_id, include_secret)?;
        {
            let inner = self.lock();
            inner
                .mgr
                .store()
                .mark_member_invited(member_id, instance_id)
                .map_err(member_input_error)?;
        }
        let inner = self.lock();
        Ok(MemberInviteView {
            link: link.link,
            includes_secret: link.includes_secret,
            members: members_of(&inner)?,
        })
    }

    // -- 诊断包 -------------------------------------------------------------

    /// 导出一份可发给支持人员的诊断包（zip）。
    ///
    /// 内容只含配置摘要、实例状态、最近事件和日志尾部；**不含密钥**
    /// （`InstanceView` 里只有 `has_secret`）。导出目录：`<base>/diagnostics/`。
    pub fn export_diagnostics(&self) -> Result<DiagnosticsView, IpcError> {
        let paths = { self.lock().mgr.paths().clone() };
        let system = self.system_info()?;
        let settings = self.settings()?;
        let instances = self.list_instances()?;
        let kernels = self.list_kernels()?;
        let (networks, servers) = {
            let inner = self.lock();
            let store = inner.mgr.store();
            (
                store.networks().map_err(IpcError::from)?,
                if bin_config::CENTER_ONLY {
                    // 中心构建没有服务器地址簿，诊断包也不允许出现服务器节点。
                    Vec::new()
                } else {
                    store.servers().map_err(IpcError::from)?
                },
            )
        };
        let services = self.services()?;
        let acl = self.acl_rules()?;
        let members = self.members()?;
        let timeline = read_timeline(&paths.base().join(TIMELINE_FILE), 300);

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let root = paths.base().join("diagnostics");
        let name = format!("bintier-diag-{stamp}");
        let stage = root.join(&name);
        std::fs::create_dir_all(&stage)
            .map_err(|e| IpcError::internal(format!("创建诊断目录失败：{e}")))?;

        let mut files = 0usize;
        let mut put = |name: &str, body: String| -> Result<(), IpcError> {
            let path = stage.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| IpcError::internal(format!("创建目录失败：{e}")))?;
            }
            std::fs::write(&path, body)
                .map_err(|e| IpcError::internal(format!("写入 {} 失败：{e}", path.display())))?;
            files += 1;
            Ok(())
        };

        let manifest = serde_json::json!({
            "app": "BinTierControl",
            "version": settings.app_version,
            "platform": settings.platform,
            "generated_at_ms": stamp,
            "elevated": system.elevated,
            "base_dir": settings.base_dir,
            "default_kernel": settings.default_kernel_version,
            "instances": instances.len(),
            "kernels": kernels.len(),
            "acl_rules": acl.len(),
            "members": members.len(),
            "services": services.len(),
        });
        put("manifest.json", serde_json::to_string_pretty(&manifest).unwrap_or_default())?;
        put("system.json", serde_json::to_string_pretty(&system).unwrap_or_default())?;
        put("settings.json", serde_json::to_string_pretty(&settings).unwrap_or_default())?;
        put("instances.json", serde_json::to_string_pretty(&instances).unwrap_or_default())?;
        put("kernels.json", serde_json::to_string_pretty(&kernels).unwrap_or_default())?;
        put("networks.json", serde_json::to_string_pretty(&networks).unwrap_or_default())?;
        if !bin_config::CENTER_ONLY {
            put("servers.json", serde_json::to_string_pretty(&servers).unwrap_or_default())?;
        }
        put("services.json", serde_json::to_string_pretty(&services).unwrap_or_default())?;
        put("acl.json", serde_json::to_string_pretty(&acl).unwrap_or_default())?;
        put("members.json", serde_json::to_string_pretty(&members).unwrap_or_default())?;

        let mut timeline_text = String::new();
        for entry in &timeline {
            if let Ok(line) = serde_json::to_string(entry) {
                timeline_text.push_str(&redact::scrub_line(&line));
                timeline_text.push('\n');
            }
        }
        put("timeline.jsonl", timeline_text)?;

        for inst in &instances {
            if let Ok(mut tail) = self.log_tail(&inst.id, Some(300)) {
                redact::scrub_lines(&mut tail.lines);
                put(&format!("logs/{}.log", inst.id), tail.lines.join("\n"))?;
            }
        }
        if let Some(app_log) = latest_app_log(&paths.base().join("logs")) {
            if let Ok((mut lines, _)) = tail::tail_lines(&app_log, 300) {
                redact::scrub_lines(&mut lines);
                put("app.log", lines.join("\n"))?;
            }
        }

        put(
            "README.txt",
            "BinTierControl 诊断包\n\n\
             包含：应用与系统信息、全局设置、实例配置与状态、内核列表、网络/服务/ACL/成员档案、\n\
             最近 300 条事件，以及每个实例最近 300 行日志。\n\n\
             不包含：网络密钥、DPAPI 密文、任何凭据、服务器节点地址（中心相关信息已脱敏）。\n\
             发给支持人员前可以先打开各 JSON 检查是否含敏感备注。\n"
                .to_string(),
        )?;

        let zip = root.join(format!("{name}.zip"));
        bin_platform::zip_dir(&stage, &zip)
            .map_err(|e| IpcError::internal(format!("压缩诊断包失败：{e}")))?;
        let _ = std::fs::remove_dir_all(&stage);
        let bytes = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0);

        Ok(DiagnosticsView {
            path: zip.display().to_string(),
            files,
            bytes,
        })
    }

    /// 诊断包所在目录（界面「打开文件夹」用）。
    pub fn diagnostics_dir(&self) -> String {
        let paths = { self.lock().mgr.paths().clone() };
        paths.base().join("diagnostics").display().to_string()
    }

    /// 一键诊断：本地检查在锁内一次性取快照，中心连通性在锁外只发一次
    /// `devices` 请求。报告只含脱敏结论，不含服务器地址、密钥或 machine_id。
    pub fn run_diagnostics(&self) -> Result<DiagnosticReportView, IpcError> {
        let (center, network, session, kernel_supported, default_kernel_version, secret_weak) = {
            let mut inner = self.lock();
            let global = inner.mgr.store().global().map_err(IpcError::from)?;
            let kernel_supported = list_kernels_locked(&inner)
                .map(|kernels| kernels.iter().any(|k| k.supported && k.version == "2.7.1"))
                // 读不到内核目录也要给出报告：按「未安装」处理而不是让诊断整体失败。
                .unwrap_or(false);
            let center = inner.mgr.center_status().map_err(IpcError::from)?;
            let network = if center.running {
                inner.mgr.center_network().ok()
            } else {
                None
            };
            let session = if center.logged_in {
                inner.mgr.center_session_snapshot().ok()
            } else {
                None
            };
            let secret_weak = inner.mgr.secret_strength().is_weak();
            (
                center,
                network,
                session,
                kernel_supported,
                global.default_kernel_version,
                secret_weak,
            )
        };

        // 只保留诊断需要的脱敏字段：对等入口、网络名与流量明细都不进入报告。
        let network = network.map(|n| NetworkHealth {
            virtual_ipv4: n.virtual_ipv4,
            room_count: n.rooms.len(),
            sampled: n.sampled,
            peers_sampled: n.peers_sampled,
            traffic_sampled: n.traffic_sampled,
        });

        let live = match session {
            None => CenterProbe::NotLoggedIn,
            Some((token, machine_id)) => match center_api::devices(&token, &machine_id) {
                Ok(devices) => CenterProbe::Ok {
                    self_registered: devices.iter().any(|d| d.is_self),
                },
                Err(e) if e.is_unauthorized() => {
                    // 与通知轮询一致：中心拒绝会话时清掉本地令牌。
                    self.lock().mgr.center_invalidate_session();
                    CenterProbe::Unauthorized
                }
                // 错误细节可能带中心地址，不进入可复制的诊断报告。
                Err(_) => CenterProbe::Unreachable,
            },
        };

        Ok(diagnostics::build(DiagnosticsInput {
            generated_at_ms: now_ms(),
            app_version: bin_config::APP_VERSION,
            platform: bin_kernel::current_os(),
            elevated: bin_platform::is_elevated(),
            secret_weak,
            kernel_supported,
            default_kernel_version: &default_kernel_version,
            logged_in: center.logged_in,
            username: center.username.as_deref(),
            running: center.running,
            needs_admin: center.needs_admin,
            network,
            live,
        }))
    }

    pub fn log_tail(&self, id: &str, lines: Option<usize>) -> Result<LogTail, IpcError> {
        let inner = self.lock();
        let cfg = inner.mgr.get(id).map_err(IpcError::from)?;
        let dir = inner.mgr.paths().logs_dir(&cfg.id);
        let path = latest_log(&dir)
            .ok_or_else(|| IpcError::bad_input("暂无日志", "启动实例后会自动生成日志"))?;
        let (lines, truncated) =
            tail::tail_lines(&path, lines.unwrap_or(DEFAULT_LINES)).map_err(|e| {
                IpcError::internal(format!("{}: {e}", path.display()))
            })?;
        let mut lines = lines;
        redact::scrub_lines(&mut lines);
        Ok(LogTail {
            path: path.display().to_string(),
            lines,
            truncated,
        })
    }

    pub fn instance_dir(&self, id: &str) -> Result<String, IpcError> {
        let inner = self.lock();
        let cfg = inner.mgr.get(id).map_err(IpcError::from)?;
        Ok(inner.mgr.paths().instance_dir(&cfg.id).display().to_string())
    }

    // -- 设置 ---------------------------------------------------------------

    /// 设置页读到的全局开关 + 只读环境信息。
    pub fn settings(&self) -> Result<SettingsView, IpcError> {
        let inner = self.lock();
        let global = inner.mgr.store().global().map_err(IpcError::from)?;
        Ok(SettingsView {
            auto_start: global.auto_start,
            resume_on_launch: global.resume_on_launch,
            auto_connect: global.auto_connect,
            log_retain_days: global.log_retain_days,
            base_dir: inner.mgr.paths().base().display().to_string(),
            app_version: bin_config::APP_VERSION.to_string(),
            platform: bin_kernel::current_os().to_string(),
            default_kernel_version: global.default_kernel_version,
        })
    }

    /// 增量修改设置：字段缺省 = 不改。
    ///
    /// `auto_start` 先去写注册表，成功了才落配置——反过来会出现「界面上开着、
    /// 实际开机不启动」的假状态。写注册表失败时返回 `B1007`，前端原样提示。
    pub fn update_settings(&self, input: UpdateSettingsInput) -> Result<SettingsView, IpcError> {
        let (view, prune_days) = {
            let mut inner = self.lock();
            let mut global = inner.mgr.store().global().map_err(IpcError::from)?;

            if let Some(enabled) = input.auto_start {
                if enabled != global.auto_start {
                    bin_platform::set_auto_start(enabled).map_err(|e| {
                        IpcError::new(
                            code::AUTO_START,
                            if enabled {
                                "无法开启开机自启"
                            } else {
                                "无法关闭开机自启"
                            },
                            "确认当前用户对注册表 Run 键有写权限后重试",
                        )
                        .with_detail(e.to_string())
                    })?;
                    global.auto_start = enabled;
                }
            }

            let mut prune_days = None;
            if let Some(days) = input.log_retain_days {
                // 0 天等于「每次启动删光日志」，把现场一起删掉就没法排查了。
                let days = days.max(1);
                if days != global.log_retain_days {
                    global.log_retain_days = days;
                    prune_days = Some(days);
                }
            }
            if let Some(resume) = input.resume_on_launch {
                global.resume_on_launch = resume;
            }
            let mut auto_connect_change = None;
            if let Some(auto_connect) = input.auto_connect {
                if auto_connect != global.auto_connect {
                    auto_connect_change = Some(auto_connect);
                }
                global.auto_connect = auto_connect;
            }

            inner
                .mgr
                .store()
                .save_global(&global)
                .map_err(IpcError::from)?;
            // 落盘成功后再同步监督线程：打开后立即按策略重连，
            // 关闭后当前连接保持但不再重连。
            if let Some(enabled) = auto_connect_change {
                inner.mgr.center_apply_auto_connect(enabled);
                // 重新打开自动重连相当于用户重新参与这次事故，清掉旧闩锁。
                inner.notice_latch.retrying = false;
            }
            let view = SettingsView {
                auto_start: global.auto_start,
                resume_on_launch: global.resume_on_launch,
                auto_connect: global.auto_connect,
                log_retain_days: global.log_retain_days,
                base_dir: inner.mgr.paths().base().display().to_string(),
                app_version: bin_config::APP_VERSION.to_string(),
                platform: bin_kernel::current_os().to_string(),
                default_kernel_version: global.default_kernel_version,
            };
            (view, prune_days)
        };

        // 锁已释放再扫盘：prune_logs 自己也要拿这把锁。
        if let Some(days) = prune_days {
            self.prune_logs(days);
        }
        Ok(view)
    }

    /// 删除超过 `days` 天的内核日志。
    ///
    /// 只认 `instances/<id>/logs/core-*.log`：用户自己拷进数据目录的东西
    /// 一律不碰。按修改时间而不是文件名判断——手工改名过的日志不该被误删。
    /// 删除失败静默跳过，日志清理不值得阻塞启动。
    pub fn prune_logs(&self, days: u32) {
        let cutoff = SystemTime::now()
            .checked_sub(Duration::from_secs(u64::from(days.max(1)) * 86_400));
        let Some(cutoff) = cutoff else { return };

        let inner = self.lock();
        let Ok(entries) = std::fs::read_dir(inner.mgr.paths().instances_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let dir = entry.path().join("logs");
            let Ok(files) = std::fs::read_dir(&dir) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().to_string();
                if !name.starts_with("core-") || !name.ends_with(".log") {
                    continue;
                }
                let Ok(meta) = file.metadata() else { continue };
                let modified = meta.modified().unwrap_or(UNIX_EPOCH);
                if modified < cutoff {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
    }

    /// 生成 `bin://` 分享链接。含密钥时由后端读凭据，明文不经过前端。
    pub fn share_instance(
        &self,
        id: &str,
        include_secret: bool,
    ) -> Result<ShareLinkView, IpcError> {
        let inner = self.lock();
        let view = inner.view(id)?;
        let secret = if include_secret {
            Some(inner.mgr.network_secret(id).map_err(IpcError::from)?)
        } else {
            None
        };
        let includes_secret = secret.as_deref().is_some_and(|s| !s.trim().is_empty());
        Ok(ShareLinkView {
            link: crate::share::encode(&view, secret.as_deref()),
            includes_secret,
        })
    }

    // -- 启动恢复 ------------------------------------------------------------

    /// 退出前记下「现在谁在跑」，供下次启动恢复。
    ///
    /// 关掉开关时顺手删掉旧快照：否则用户重新打开开关后，会被恢复成
    /// 很久以前那一批实例，看起来像幽灵启动。
    pub fn save_last_running(&self) -> Result<(), IpcError> {
        let (path, enabled, ids) = {
            let inner = self.lock();
            let global = inner.mgr.store().global().map_err(IpcError::from)?;
            (
                inner.mgr.paths().base().join(LAST_RUNNING_FILE),
                global.resume_on_launch,
                inner.mgr.running_ids(),
            )
        };
        if !enabled {
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        let snapshot = LastRunning {
            saved_at: now_iso8601(),
            ids,
        };
        let body = serde_json::to_string_pretty(&snapshot)
            .map_err(|e| IpcError::internal(format!("last-running serialize: {e}")))?;
        // 先写临时文件再改名：退出途中断电时不会留下半截 JSON。
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body)
            .map_err(|e| IpcError::internal(format!("{}: {e}", tmp.display())))?;
        std::fs::rename(&tmp, &path)
            .map_err(|e| IpcError::internal(format!("{}: {e}", path.display())))?;
        Ok(())
    }

    /// 启动时恢复上次运行的实例，返回真正拉起的个数。
    ///
    /// 快照读一次就删：恢复过程中程序再崩溃，不应该在下次启动继续重演。
    /// `resume_on_launch` 关掉时只消费不执行，与 `save_last_running` 的语义一致。
    pub fn resume_last_running(&self) -> usize {
        let (path, enabled) = {
            let inner = self.lock();
            let enabled = inner
                .mgr
                .store()
                .global()
                .map(|g| g.resume_on_launch)
                .unwrap_or(false);
            (inner.mgr.paths().base().join(LAST_RUNNING_FILE), enabled)
        };
        if !path.exists() {
            return 0;
        }
        let raw = match std::fs::read_to_string(&path) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("[BinTierControl] 读取 {} 失败：{e}", path.display());
                return 0;
            }
        };
        let _ = std::fs::remove_file(&path);
        if !enabled {
            return 0;
        }
        let snapshot: LastRunning = serde_json::from_str(&raw).unwrap_or(LastRunning {
            saved_at: String::new(),
            ids: Vec::new(),
        });

        let mut started = 0;
        for id in snapshot.ids {
            // 分离式内核可能还活着（上次是宿主被强杀）：已经跑着就别再拉一次。
            if self.lock().mgr.is_running(&id) {
                started += 1;
                continue;
            }
            match self.start_instance(&id) {
                Ok(_) => started += 1,
                Err(e) => {
                    let name = self
                        .instance(&id)
                        .map(|v| v.name)
                        .unwrap_or_else(|_| id.clone());
                    self.lock().record(
                        "warn",
                        "fault",
                        Some(&id),
                        &name,
                        format!("恢复上次运行的实例失败：{} {}", e.code, e.message),
                    );
                }
            }
        }
        if started > 0 {
            self.lock().record(
                "info",
                "lifecycle",
                None,
                "system",
                format!("已恢复上次运行的 {started} 个实例"),
            );
        }
        started
    }

    // -- 轮询（由上层 1Hz 线程调用） -----------------------------------------

    /// 走一遍所有运行中实例：回收进程、采样拓扑与计数、产出增量事件。
    ///
    /// 没有运行中的实例时几乎零成本（只锁一次 + 一次空 map 遍历）。
    pub fn poll(&self) -> Vec<AppEvent> {
        let mut inner = self.lock();
        // 退避窗口里的实例也要走一拍，否则崩溃实例永远等不到重拉。
        let ids = inner.mgr.poll_ids();
        let mut out = Vec::new();

        for id in ids {
            // 1) 进程是否已退出
            if let Some(status) = inner.mgr.tick(&id) {
                // 自动重启刚把内核拉起来：给它和手动启动一样的 RPC 宽限期，
                // 否则下一拍采样必然报「控制面不可达」，事件流里全是假告警。
                // 重拉成功时 tick 返回的是 Running + 非零 restart_count，因此
                // 两种形态都要记一次宽限起点。
                if status.state == InstanceState::Starting || status.restart_count > 0 {
                    inner.started_at.insert(id.clone(), now_ms());
                }
                inner.metrics.remove(&id);
                inner.push_status(&id, &mut out);
                continue;
            }

            // 1.2) 退避窗口里没有进程，采样必然失败。跳过这一拍，
            //      否则用户会在两次重试之间收到一串「控制面不可达」的假故障。
            if inner.mgr.awaiting_restart(&id) {
                continue;
            }

            // 1.5) 启动宽限：内核刚拉起时 RPC 端口未必就绪，此刻采样只会
            //      制造「内部错误」故障事件与假 Degraded 状态。首次成功
            //      采样后宽限即结束（见 Ok 分支里的 remove）。
            if inner
                .started_at
                .get(&id)
                .is_some_and(|&t0| now_ms().saturating_sub(t0) < RPC_GRACE_MS)
            {
                continue;
            }

            // 2) 采样：拓扑 diff 与流量计数来自同一次 `cli peer` 调用
            let sampled = inner.mgr.sample(&id);
            match sampled {
                Ok(sample) => {
                    // 首次采样成功：结束启动宽限，下一轮起按常轨采集。
                    inner.started_at.remove(&id);
                    // 之前失败过、现在能读了 —— 这是用户最想看到的一条。
                    if inner.fault_seen.remove(&id).is_some() {
                        let name = inner.name_of(&id);
                        inner.record("info", "fault", Some(&id), &name, "采样恢复，控制面可读");
                    }
                    inner.sources.insert(id.clone(), sample.traffic_source);
                    let tick = MetricsTick {
                        at_ms: now_ms(),
                        tx_bytes: sample.tx_bytes,
                        rx_bytes: sample.rx_bytes,
                        latency_ms: sample.latency_ms,
                    };
                    let ring = inner
                        .metrics
                        .entry(id.clone())
                        .or_insert_with(|| MetricsRing::new(DEFAULT_CAPACITY));
                    ring.push(tick);
                    let rate = ring.latest_rate();
                    let avg = ring.avg_latency();

                    inner.push_status(&id, &mut out);
                    let mut diff = sample.diff;
                    redact::scrub_topology(&mut diff);
                    if !diff.is_empty() {
                        out.push(AppEvent::Topology {
                            id: id.clone(),
                            diff,
                        });
                    }
                    out.push(AppEvent::Metrics {
                        sample: MetricsSample {
                            id: id.clone(),
                            tick,
                            rate,
                            avg_latency_ms: avg,
                            traffic_source: sample.traffic_source,
                        },
                    });
                }
                Err(e) => {
                    let err = IpcError::from(e);
                    inner.record_sample_fault(&id, &err);
                    // 控制面失联时状态会从 Running 变 Degraded，必须推。
                    inner.push_status(&id, &mut out);
                    out.push(AppEvent::Fault {
                        id: id.clone(),
                        error: err,
                    });
                }
            }
        }

        out
    }
}

impl Inner {
    fn view(&self, id: &str) -> Result<InstanceView, IpcError> {
        let cfg = self.mgr.get(id).map_err(IpcError::from)?;
        let status = self.mgr.status(id).map_err(IpcError::from)?;
        let conflicts = detect_subnet_conflicts(&self.mgr.list().unwrap_or_default());
        Ok(self.build_view(&cfg, &status, &conflicts))
    }

    fn build_view(
        &self,
        cfg: &InstanceConfig,
        status: &InstanceStatus,
        conflicts: &[(String, String)],
    ) -> InstanceView {
        let running = self.mgr.running_info(&cfg.id).map(|r| RunningView {
            pid: r.pid,
            rpc_port: r.rpc_port,
            log_path: r.log_path.display().to_string(),
            job_attached: r.job_attached,
        });

        let conflicts_with = conflicts
            .iter()
            .filter_map(|(a, b)| {
                if a == &cfg.id {
                    Some(b.clone())
                } else if b == &cfg.id {
                    Some(a.clone())
                } else {
                    None
                }
            })
            .collect();

        InstanceView {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            kind: cfg.kind,
            kernel_version: cfg.kernel_version.clone(),
            network_name: cfg.network.name.clone(),
            ipv4: cfg.network.ipv4.clone(),
            dhcp: cfg.network.dhcp,
            hostname: cfg.hostname(),
            listeners: cfg.listeners.clone(),
            // 展示层永不暴露本机 peer 配置：中心构建里服务器只由中心下发。
            peers: if bin_config::CENTER_ONLY {
                Vec::new()
            } else {
                cfg.peers.clone()
            },
            proxy_networks: cfg.proxy_networks.clone(),
            socks5_port: cfg.socks5_port,
            advanced: cfg.advanced.clone(),
            status: status.clone(),
            // 默认 None：只有 `list_instances` 会为了侧栏补上（单条 get 也走这里，
            // 详情页不显示相对时间，不必为此多读一次时间线）。
            last_event_at_ms: None,
            state_label: status.state.label().to_string(),
            health: status.health(),
            health_label: status.health_label().to_string(),
            has_secret: !cfg.network.secret_ref.trim().is_empty(),
            running,
            dir: self.mgr.paths().instance_dir(&cfg.id).display().to_string(),
            subnet_conflicts_with: conflicts_with,
        }
    }

    /// 把一个实例压成总览卡片需要的那几个字段。
    ///
    /// 全部取自「已有的内存状态」：环形缓冲（速率/延迟/新鲜度）、
    /// peers 快照（链路计数）、状态机（状态/健康/故障）。不在这里发起任何 IO。
    fn dashboard_row(
        &self,
        cfg: &InstanceConfig,
        status: &InstanceStatus,
        conflicts: &[(String, String)],
        now: u64,
        running: bool,
        last_event_at_ms: Option<u64>,
    ) -> DashboardInstance {
        let (rate, latency, last_at) = match self.metrics.get(&cfg.id) {
            Some(r) => (r.latest_rate(), r.avg_latency(), r.last().map(|t| t.at_ms)),
            None => (Rate::default(), None, None),
        };
        // 未运行时不读 peers 快照：那是上次运行残留，画到卡片上就是假数据。
        let peers: Vec<PeerSnapshot> = if running {
            self.mgr.peers_snapshot(&cfg.id)
        } else {
            Vec::new()
        };
        let (online, p2p, relay, unknown) = count_links(&peers);

        DashboardInstance {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            kind: cfg.kind,
            state: status.state,
            state_label: status.state.label().to_string(),
            health: status.health(),
            health_label: status.health_label().to_string(),
            network_name: cfg.network.name.clone(),
            ipv4: cfg.network.ipv4.clone(),
            socks5_port: cfg.socks5_port,
            online,
            p2p,
            relay,
            unknown,
            rate,
            avg_latency_ms: latency,
            traffic_source: self
                .sources
                .get(&cfg.id)
                .copied()
                .unwrap_or(TrafficSource::None),
            since: status.since.clone(),
            last_event_at_ms,
            restart_count: status.restart_count,
            fault: status.fault,
            conflict_count: conflicts
                .iter()
                .filter(|(a, b)| a == &cfg.id || b == &cfg.id)
                .count(),
            stale_ms: stale_of(now, last_at, running),
            has_data: last_at.is_some(),
        }
    }

    /// 追加一条通知。写盘失败只打印，不影响调用方。
    fn notify(&self, entry: NotificationEntry, dedupe_window_ms: Option<u64>) -> bool {
        let path = self.mgr.paths().notifications_file();
        match notifications::append_unique(&path, entry, dedupe_window_ms) {
            Ok(_) => true,
            Err(e) => {
                eprintln!(
                    "[BinTierControl] 通知写入失败 {}: {e}",
                    path.display()
                );
                false
            }
        }
    }

    /// 把房间记入轮询基线：用于「已经单独通知过」的操作（如邀请码兑换），
/// 避免下一次社交轮询把它当成新共享房间再报一次。
    fn remember_room(&self, network_id: &str) {
        let path = self.mgr.paths().notifications_state_file();
        let mut state = notifications::read_state(&path);
        if !state.room_ids.iter().any(|id| id == network_id) {
            state.room_ids.push(network_id.to_string());
            if let Err(e) = notifications::write_state(&path, &state) {
                eprintln!(
                    "[BinTierControl] 通知基线写入失败 {}: {e}",
                    path.display()
                );
            }
        }
    }

    fn notifications_view(&self) -> NotificationsView {
        let all = notifications::read_all(&self.mgr.paths().notifications_file());
        let unread = all.iter().filter(|e| !e.read).count();
        let total = all.len();
        NotificationsView {
            unread,
            total,
            items: all.into_iter().rev().map(Into::into).collect(),
        }
    }

    /// 登录成功：记录账号基线，并清掉上一次的断线提醒闩锁。
    fn after_login(&mut self, username: &str) {
        // IPC/CLI 可能传来带空格的账号名；中心保存的是 trim 后的版本。
        let username = username.trim();
        let path = self.mgr.paths().notifications_state_file();
        let mut state = notifications::read_state(&path);
        if state.username != username {
            // 换账号登录时一律清空旧收件箱。基线文件丢失/损坏时 read_state
            // 会退化成空用户名，这里也必须清，避免把上一个账号的通知
            // 当成当前账号的历史继续展示。
            let _ = notifications::clear(&self.mgr.paths().notifications_file());
            state = NotificationState {
                username: username.to_string(),
                ..Default::default()
            };
        }
        state.logged_in = true;
        self.notice_latch = NoticeLatch::default();
        if let Err(e) = notifications::write_state(&path, &state) {
            eprintln!("[BinTierControl] 通知基线写入失败 {}: {e}", path.display());
        }
    }

    /// 主动退出：先落下「已退出」，避免下一次轮询把它误判成会话过期。
    fn after_logout(&mut self) {
        let path = self.mgr.paths().notifications_state_file();
        let mut state = notifications::read_state(&path);
        state.logged_in = false;
        self.notice_latch = NoticeLatch::default();
        if let Err(e) = notifications::write_state(&path, &state) {
            eprintln!("[BinTierControl] 通知基线写入失败 {}: {e}", path.display());
        }
    }

    /// 应用一次好友/房间轮询结果。首次成功只建立基线，不补发历史通知。
    ///
    /// 调用前必须已经释放 Backend 锁；这里只做本地文件与通知写入。
    fn apply_social_snapshot(
        &self,
        username: &str,
        friends: Option<center_api::FriendsInfo>,
        rooms: Option<Vec<center_api::RoomInfo>>,
        unauthorized: bool,
    ) {
        let username = username.trim();
        // REST 在锁外执行；期间用户可能退出并换号。账号已经变了就丢弃
        // 这次旧响应，避免把上一个账号的会话失效写到新账号头上。
        let current_user = self
            .mgr
            .center_identity()
            .ok()
            .and_then(|identity| identity.username);
        if let Some(current) = current_user.as_deref() {
            if !username.is_empty() && current != username {
                return;
            }
        }
        let state_path = self.mgr.paths().notifications_state_file();
        let mut state = notifications::read_state(&state_path);
        let logged_in = self
            .mgr
            .center_identity()
            .map(|identity| identity.logged_in())
            .unwrap_or(false);
        if unauthorized || (!logged_in && state.logged_in && !state.username.is_empty()) {
            self.notify(
                NotificationEntry::new(
                    "error",
                    "center",
                    "登录已失效",
                    "中心会话已过期，请重新登录。",
                )
                .target("settings", None)
                .dedupe("center:session-expired"),
                Some(6 * 60 * 60 * 1000),
            );
            state.logged_in = false;
            let _ = notifications::write_state(&state_path, &state);
            return;
        }
        if !logged_in {
            if state.logged_in {
                state.logged_in = false;
                let _ = notifications::write_state(&state_path, &state);
            }
            return;
        }
        if username.is_empty() {
            return;
        }
        if state.username != username {
            // 换账号（或基线文件丢失/损坏）时不把上一个账号的好友、房间
            // 名称留在收件箱里。清空后重新建立基线。
            let _ = notifications::clear(&self.mgr.paths().notifications_file());
            state = NotificationState {
                username: username.to_string(),
                logged_in: true,
                ..Default::default()
            };
        }
        state.logged_in = true;

        // 网络抖动时保留旧基线，下一次轮询再比较，避免误报「新房间」。
        let (Some(friends), Some(rooms)) = (friends, rooms) else {
            let _ = notifications::write_state(&state_path, &state);
            return;
        };

        let request_ids: Vec<i64> = friends.incoming.iter().map(|r| r.request_id).collect();
        let shared_rooms: Vec<_> = rooms
            .iter()
            .filter(|room| room.shared && room.joined)
            .collect();
        let room_ids: Vec<String> = shared_rooms
            .iter()
            .map(|room| room.network_id.clone())
            .collect();

        if !state.initialized {
            state.request_ids = request_ids;
            state.room_ids = room_ids;
            state.pending_requests = rooms
                .iter()
                .filter(|room| !room.shared)
                .map(|room| (room.network_id.clone(), room.pending_request_count))
                .collect();
            state.sync_failures = rooms
                .iter()
                .filter(|room| !room.shared)
                .map(|room| (room.network_id.clone(), room.sync_failed_count))
                .collect();
            state.initialized = true;
        } else {
            let week_ms = 7 * 24 * 60 * 60 * 1000;
            // 写盘失败的条目不进入基线，下一次轮询会重试；写成功（含被
            // dedupe 命中）才记入基线。
            let mut kept_requests = Vec::with_capacity(request_ids.len());
            for request in &friends.incoming {
                if state.request_ids.contains(&request.request_id)
                    || self.notify(
                        NotificationEntry::new(
                            "info",
                            "friend_request",
                            "收到好友申请",
                            format!("{} 想加你为好友。", request.username),
                        )
                        .target("friends", Some(request.request_id.to_string()))
                        .dedupe(format!("friend-request:{}", request.request_id)),
                        Some(week_ms),
                    )
                {
                    kept_requests.push(request.request_id);
                }
            }
            let mut kept_rooms = Vec::with_capacity(room_ids.len());
            for room in &shared_rooms {
                if state.room_ids.contains(&room.network_id) {
                    kept_rooms.push(room.network_id.clone());
                    continue;
                }
                let owner = room.owner_username.as_deref().unwrap_or("房主");
                let (kind, title, body) = if room.invited {
                    (
                        "room_invited",
                        "受邀加入新房间",
                        format!("「{}」由 {} 邀请你加入。", room.display_name, owner),
                    )
                } else {
                    (
                        "room_shared",
                        "好友共享了新房间",
                        format!("「{}」已由 {} 共享给你。", room.display_name, owner),
                    )
                };
                if self.notify(
                    NotificationEntry::new("info", kind, title, body)
                        .target("center", Some(room.network_id.clone()))
                        .dedupe(format!("room:{}:added", room.network_id)),
                    Some(week_ms),
                ) {
                    kept_rooms.push(room.network_id.clone());
                }
            }
            state.request_ids = kept_requests;
            state.room_ids = kept_rooms;
            // 房主的待确认申请数增加时提醒一次；拒绝/撤回导致数量下降只更新基线。
            let mut kept_pending = std::collections::BTreeMap::new();
            for room in rooms.iter().filter(|room| !room.shared) {
                let previous = state
                    .pending_requests
                    .get(&room.network_id)
                    .copied()
                    .unwrap_or(0);
                let count = room.pending_request_count;
                let next = if pending_requests_increased(room, previous) {
                    let notified = self.notify(
                        NotificationEntry::new(
                            "info",
                            "room_request",
                            "有新的加入申请",
                            format!(
                                "「{}」有 {} 个加入申请等待确认。",
                                room.display_name, count
                            ),
                        )
                        .target("center", Some(room.network_id.clone())),
                        None,
                    );
                    // 写盘失败时保留旧基线，下一次轮询再试。
                    if notified { count } else { previous }
                } else {
                    count
                };
                kept_pending.insert(room.network_id.clone(), next);
            }
            state.pending_requests = kept_pending;

            // 房主的共享下发失败数增加时提醒一次；重试成功或撤销后数量
            // 下降只更新基线，不重复提醒。
            let mut kept_sync_failures = std::collections::BTreeMap::new();
            for room in rooms.iter().filter(|room| !room.shared) {
                let previous = state
                    .sync_failures
                    .get(&room.network_id)
                    .copied()
                    .unwrap_or(0);
                let count = room.sync_failed_count;
                let next = if sync_failures_increased(room, previous) {
                    let notified = self.notify(
                        NotificationEntry::new(
                            "warn",
                            "room_sync_failed",
                            "房间同步失败",
                            format!(
                                "「{}」有 {} 台设备的配置下发失败，可在成员面板重试。",
                                room.display_name, count
                            ),
                        )
                        .target("center", Some(room.network_id.clone())),
                        None,
                    );
                    // 写盘失败时保留旧基线，下一次轮询再试。
                    if notified { count } else { previous }
                } else {
                    count
                };
                kept_sync_failures.insert(room.network_id.clone(), next);
            }
            state.sync_failures = kept_sync_failures;
        }
        if let Err(e) = notifications::write_state(&state_path, &state) {
            eprintln!(
                "[BinTierControl] 通知基线写入失败 {}: {e}",
                state_path.display()
            );
        }
    }

    /// 追加一条事件到 `timeline.jsonl`。
    ///
    /// 写盘失败**绝不冒泡**：事件流是观测手段，不能因为它把启动/停止搞失败。
    fn record(
        &self,
        level: &str,
        kind: &str,
        id: Option<&str>,
        name: &str,
        text: impl Into<String>,
    ) {
        let entry = TimelineEntry {
            at_ms: now_ms(),
            level: level.to_string(),
            kind: kind.to_string(),
            instance_id: id.map(str::to_string),
            instance_name: name.to_string(),
            text: text.into(),
        };
        let path = self.mgr.paths().base().join(TIMELINE_FILE);
        if let Err(e) = append_timeline(&path, &entry) {
            eprintln!("[BinTierControl] 事件流写入失败 {}: {e}", path.display());
        }
    }

    /// 取实例名。查不到就退回 id —— 事件流宁可难看，也不能没有主语。
    fn name_of(&self, id: &str) -> String {
        self.mgr
            .get(id)
            .map(|c| c.name.clone())
            .unwrap_or_else(|_| id.to_string())
    }

    /// 记录采样失败，同一错误码只记一次。
    fn record_sample_fault(&mut self, id: &str, err: &IpcError) {
        if self.fault_seen.get(id).is_some_and(|c| c == &err.code) {
            return;
        }
        self.fault_seen.insert(id.to_string(), err.code.clone());
        let name = self.name_of(id);
        self.record(
            "error",
            "fault",
            Some(id),
            &name,
            format!("{} {}", err.code, err.message),
        );
    }

    /// 只在状态真的变了时推 —— 否则 1Hz 轮询会变成 1Hz 重渲染。
    fn push_status(&mut self, id: &str, out: &mut Vec<AppEvent>) {
        let Ok(status) = self.mgr.status(id) else {
            return;
        };
        let prev = self.last_pushed.get(id).cloned();
        if prev.as_ref() == Some(&status) {
            return;
        }

        // 只把「用户看得懂的变化」写进事件流。pid / since / rpc_port 的抖动
        // 属于内部字段，记进去就是噪音。
        if let Some(prev) = &prev {
            if prev.state != status.state {
                let level = if status.state == InstanceState::Faulted {
                    "error"
                } else {
                    "info"
                };
                let name = self.name_of(id);
                let text = format!("{} → {}", prev.state.label(), status.state.label());
                self.record(level, "lifecycle", Some(id), &name, text);
            }
            if prev.rpc_unreachable != status.rpc_unreachable {
                let name = self.name_of(id);
                if status.rpc_unreachable {
                    self.record("warn", "fault", Some(id), &name, "控制面失联，RPC 无响应");
                } else {
                    self.record("info", "fault", Some(id), &name, "控制面已恢复");
                }
            }
        }

        self.last_pushed.insert(id.to_string(), status.clone());
        if let Ok(view) = self.view(id) {
            out.push(AppEvent::Instance { view });
        }
    }
}

/// 本轮是否需要补采一次。
///
/// 四个「不采」条件都很重要：
/// - 没在跑：没有 RPC 端口，采必失败；
/// - 启动宽限内：内核刚拉起，RPC 还没就绪，采了只会制造假故障；
/// - fast 首屏：先让界面出来，下一拍再补；
/// - 缓存还新鲜：采集线程已经在 1Hz 填环，再采就是重复劳动。
fn needs_sample(running: bool, age_ms: Option<u64>, in_grace: bool, fast: bool) -> bool {
    if !running || in_grace || fast {
        return false;
    }
    age_ms.map(|a| a > DASHBOARD_TTL_MS).unwrap_or(true)
}

/// 采样新鲜度（毫秒）。未运行或从未采到 → 0，前端据此决定是否显示「数据滞后」。
fn stale_of(now: u64, last_at: Option<u64>, running: bool) -> u64 {
    match (running, last_at) {
        (true, Some(t)) => now.saturating_sub(t),
        _ => 0,
    }
}

/// 追加一条事件：读旧文件 → 截到 `TIMELINE_KEEP - 1` 行 → 追加新行 → 原子替换。
///
/// 每写一条重写整个文件，看起来笨，但换到两个好处：
/// 文件**永远不会超过 200 行**（不靠定期清理），且进程被强杀不会留下半行
/// （先写 `.tmp` 再 rename）。事件是人的节奏（几秒到几分钟一条），
/// 一次 20KB 的重写完全不值得优化。
fn append_timeline(path: &Path, entry: &TimelineEntry) -> std::io::Result<()> {
    let line = serde_json::to_string(entry)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<&str> = existing.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() >= TIMELINE_KEEP {
        let drop = lines.len() - (TIMELINE_KEEP - 1);
        lines.drain(..drop);
    }

    let mut body = String::with_capacity(existing.len() + line.len() + 2);
    for l in lines {
        body.push_str(l);
        body.push('\n');
    }
    body.push_str(&line);
    body.push('\n');

    // 同目录的 `.tmp` 与目标同卷，rename 才是原子的。
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// 整表重写（旧→新）。清理失效事件时用：比「逐行删」简单，也不会留下半行。
fn write_timeline(path: &Path, oldest_first: &[TimelineEntry]) -> std::io::Result<()> {
    let mut body = String::new();
    for e in oldest_first {
        let line = serde_json::to_string(e)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        body.push_str(&line);
        body.push('\n');
    }
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// 读最近 `limit` 条，**新→旧**。
///
/// 文件不存在、某行损坏都当作「没有」，绝不能因为事件流把总览搞挂。
fn read_timeline(path: &Path, limit: usize) -> Vec<TimelineEntry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<TimelineEntry>(l.trim()).ok())
        .take(limit)
        .collect()
}

/// 一次读盘，同时给出「最新 N 条事件」和「每个实例的最后一条事件时间」。
///
/// 后者是卡片的「x 分钟前停止」唯一可信来源：`InstanceStatus.since` 存在
/// `Manager` 的内存缓存里，进程重启后 cache 是空的，`reconcile` 只能拿当前时间
/// 顶上，于是相对时间永远显示「1 秒前」。事件流是落盘的，不受这条影响。
///
/// 返回的事件列表是**新→旧**，所以某 id 第一次出现就是它的最新事件。
fn read_events(inner: &Inner) -> (Vec<TimelineEntry>, BTreeMap<String, u64>) {
    let events = read_timeline(&inner.mgr.paths().base().join(TIMELINE_FILE), TIMELINE_KEEP);
    let mut last: BTreeMap<String, u64> = BTreeMap::new();
    for e in &events {
        if let Some(id) = e.instance_id.as_deref() {
            last.entry(id.to_string()).or_insert(e.at_ms);
        }
    }
    (events, last)
}

/// 远端链路计数。`Local` 不计入任何一项 —— 与 `diff_peers` 的口径保持一致，
/// 否则总览的「在线节点」会比详情页多出本机直连的条目。
fn count_links(peers: &[PeerSnapshot]) -> (usize, usize, usize, usize) {
    let mut p2p = 0usize;
    let mut relay = 0usize;
    let mut unknown = 0usize;
    for p in peers {
        match &p.cost {
            RouteCost::P2p => p2p += 1,
            RouteCost::Relay => relay += 1,
            RouteCost::Local => {}
            RouteCost::Unknown(_) => unknown += 1,
        }
    }
    (peers.len(), p2p, relay, unknown)
}

/// 汇总。纯函数，便于单测覆盖「加权延迟」「估算实例数」这类容易算错的地方。
fn totals_of(rows: &[DashboardInstance]) -> DashboardTotals {
    let mut t = DashboardTotals {
        instances: rows.len(),
        ..Default::default()
    };
    let (mut w_sum, mut w_n, mut s_sum, mut s_n) = (0.0f64, 0usize, 0.0f64, 0usize);

    for r in rows {
        if r.state == InstanceState::Running {
            t.running += 1;
        } else {
            t.idle += 1;
        }
        if r.fault.is_some() {
            t.faulted += 1;
        }
        if r.health == Health::Degraded {
            t.degraded += 1;
        }
        t.online += r.online;
        t.p2p += r.p2p;
        t.relay += r.relay;
        t.unknown += r.unknown;
        t.tx_bps = t.tx_bps.saturating_add(r.rate.tx_bps);
        t.rx_bps = t.rx_bps.saturating_add(r.rate.rx_bps);
        if r.traffic_source != TrafficSource::Stats && r.has_data {
            t.estimated += 1;
        }
        if r.conflict_count > 0 {
            t.conflicts += 1;
        }
        if let Some(l) = r.avg_latency_ms {
            s_sum += l;
            s_n += 1;
            // 按在线节点数加权：10 个节点的 5ms 比 1 个节点的 300ms 更能代表体感。
            if r.online > 0 {
                w_sum += l * r.online as f64;
                w_n += r.online;
            }
        }
    }

    t.avg_latency_ms = if w_n > 0 {
        Some(w_sum / w_n as f64)
    } else if s_n > 0 {
        Some(s_sum / s_n as f64)
    } else {
        None
    };
    t
}

/// 按网络名把实例分组，并把网络档案上的备注/网段贴上去。
///
/// 只返回**至少有一个实例**的网络：档案是一条挂在名字上的记录，实例全删光后
/// 它还在盘上（再建同名网络时备注能回来），但没必要在侧栏留一个点进去是空的行。
fn networks_of(inner: &Inner) -> Result<Vec<NetworkView>, IpcError> {
    let all = inner.mgr.list().map_err(IpcError::from)?;

    // 档案读失败不该让整个侧栏消失：缺备注是小事，少一列网络是大事。
    let profiles = inner.mgr.store().networks().unwrap_or_default();

    // key → [(实例名, id, 是否运行)]，BTreeMap 让输出按网络名稳定排序。
    let mut groups: BTreeMap<String, Vec<(String, String, bool)>> = BTreeMap::new();
    for cfg in all {
        let running = inner
            .mgr
            .status(&cfg.id)
            .map(|s| s.state == InstanceState::Running)
            .unwrap_or(false);
        groups
            .entry(cfg.network.name.trim().to_string())
            .or_default()
            .push((cfg.name.clone(), cfg.id.clone(), running));
    }

    Ok(groups
        .into_iter()
        .map(|(key, mut items)| {
            items.sort_by(|a, b| a.0.cmp(&b.0));
            let profile = profiles.iter().find(|p| p.name == key);
            NetworkView {
                name: if key.is_empty() {
                    "未命名网络".to_string()
                } else {
                    key.clone()
                },
                instance_ids: items.iter().map(|(_, id, _)| id.clone()).collect(),
                total: items.len(),
                running: items.iter().filter(|(_, _, r)| *r).count(),
                note: profile.map(|p| p.note.clone()).unwrap_or_default(),
                cidr: profile.and_then(|p| p.cidr.clone()),
                key,
            }
        })
        .collect())
}

/// 档案校验错误 → 给人看的一句话。
///
/// `ConfigError` 的 reason 是英文（库层不该出现中文），直接透给界面等于让用户读日志。
/// 这里按字段翻成人话；字段名来自 `bin_config::network` 的校验点。
fn servers_of(inner: &Inner) -> Vec<ServerView> {
    // 档案读失败不该让整个列表消失：少个地址簿是小事，页面白屏是大事。
    inner
        .mgr
        .store()
        .servers()
        .unwrap_or_default()
        .into_iter()
        .map(|s| ServerView {
            id: s.id,
            name: s.name,
            addr: s.addr,
            note: s.note,
            created_at: s.created_at,
            updated_at: s.updated_at,
        })
        .collect()
}

/// 服务列表：档案 + 目标实例的现名与运行状态。
fn services_of(inner: &Inner) -> Result<Vec<ServiceView>, IpcError> {
    let profiles = inner.mgr.store().services().map_err(IpcError::from)?;
    let configs = inner.mgr.list().map_err(IpcError::from)?;
    Ok(profiles
        .into_iter()
        .map(|s| {
            let cfg = configs.iter().find(|c| c.id == s.instance_id);
            let running = cfg
                .and_then(|c| inner.mgr.status(&c.id).ok())
                .map(|st| st.state == InstanceState::Running)
                .unwrap_or(false);
            let address = s.address();
            ServiceView {
                id: s.id,
                name: s.name,
                kind: s.kind,
                instance_id: s.instance_id,
                instance_name: cfg.map(|c| c.name.clone()).unwrap_or_default(),
                instance_running: running,
                host: s.host,
                port: s.port,
                username: s.username,
                note: s.note,
                address,
                created_at: s.created_at,
                updated_at: s.updated_at,
            }
        })
        .collect())
}

/// 服务档案校验错误 → 给人看的一句话。
fn service_input_error(e: bin_config::ConfigError) -> IpcError {
    match e {
        bin_config::ConfigError::Validation { field, .. } => {
            let (message, hint) = match field {
                "service.name" => (
                    "服务名不能为空、不能带首尾空格，最长 64 个字符",
                    "重名也会被拦：起个和现有条目不一样的名字",
                ),
                "service.instance_id" => (
                    "要先选一个实例",
                    "服务通过这个实例进入虚拟网；实例删了也能先保存，但打不开",
                ),
                "service.host" => (
                    "主机只填虚拟 IP 或主机名",
                    "不要带 http://、端口或斜杠，端口写在单独的「端口」框里",
                ),
                "service.port" => ("端口要在 1–65535 之间", "HTTP 80、HTTPS 443、RDP 3389、SSH 22"),
                "service.username" => (
                    "登录名只能用字母、数字、点、下划线和连字符",
                    "SSH / RDP 用；不需要登录名就留空",
                ),
                "service.note" => ("备注最多 200 字", "删掉一些再保存"),
                _ => ("服务档案不合法", "检查名称、主机与端口后重试"),
            };
            IpcError::bad_input(message, hint)
        }
        other => IpcError::from(other),
    }
}

/// ACL 规则列表（纯档案，无外部状态）。
fn acl_views(inner: &Inner) -> Result<Vec<AclRuleView>, IpcError> {
    let rules = inner.mgr.store().acl_rules().map_err(IpcError::from)?;
    Ok(rules
        .into_iter()
        .map(|r| {
            let port_label = r.port_label();
            AclRuleView {
                id: r.id,
                name: r.name,
                enabled: r.enabled,
                action: r.action,
                direction: r.direction,
                protocol: r.protocol,
                local_port: r.local_port,
                remote_cidr: r.remote_cidr,
                note: r.note,
                port_label,
                created_at: r.created_at,
                updated_at: r.updated_at,
            }
        })
        .collect())
}

/// 只把**启用**的规则折算成平台层描述。
fn acl_specs(inner: &Inner) -> Result<Vec<bin_platform::AclSpec>, IpcError> {
    let rules = inner.mgr.store().acl_rules().map_err(IpcError::from)?;
    Ok(rules
        .into_iter()
        .filter(|r| r.enabled)
        .map(|r| bin_platform::AclSpec {
            id: r.id,
            direction_inbound: matches!(r.direction, bin_config::AclDirection::In),
            allow: matches!(r.action, bin_config::AclAction::Allow),
            protocol: r.protocol.as_str().to_string(),
            local_port: r.local_port,
            remote_cidr: r.remote_cidr,
        })
        .collect())
}

/// ACL 档案校验错误 → 给人看的一句话。
fn acl_input_error(e: bin_config::ConfigError) -> IpcError {
    match e {
        bin_config::ConfigError::Validation { field, .. } => {
            let (message, hint) = match field {
                "acl.name" => (
                    "规则名不能为空、不能重复，最长 64 个字符",
                    "起个能看懂的名字，例如「只允许办公室网段访问 NAS」",
                ),
                "acl.remote_cidr" => (
                    "远端网段必须是私有地址，例如 10.126.126.0/24",
                    "只允许 10/8、172.16/12、192.168/16、100.64/10、169.254/16；不允许 0.0.0.0/0",
                ),
                "acl.local_port" => (
                    "端口要在 1–65535 之间；协议选「全部」时不要填端口",
                    "HTTP 80、HTTPS 443、RDP 3389、SSH 22",
                ),
                "acl.note" => ("备注最多 200 字", "删掉一些再保存"),
                _ => ("ACL 规则不合法", "检查规则名、网段与端口后重试"),
            };
            IpcError::bad_input(message, hint)
        }
        other => IpcError::from(other),
    }
}

/// 成员列表：档案 + 绑定实例的现名。
fn members_of(inner: &Inner) -> Result<Vec<MemberView>, IpcError> {
    let members = inner.mgr.store().members().map_err(IpcError::from)?;
    let configs = inner.mgr.list().map_err(IpcError::from)?;
    Ok(members
        .into_iter()
        .map(|m| {
            let instance_name = m
                .instance_id
                .as_deref()
                .and_then(|id| configs.iter().find(|c| c.id == id))
                .map(|c| c.name.clone())
                .unwrap_or_default();
            MemberView {
                id: m.id,
                name: m.name,
                role: m.role,
                instance_id: m.instance_id,
                instance_name,
                note: m.note,
                last_invited_at: m.last_invited_at,
                created_at: m.created_at,
                updated_at: m.updated_at,
            }
        })
        .collect())
}

fn member_input_error(e: bin_config::ConfigError) -> IpcError {
    match e {
        bin_config::ConfigError::Validation { field, .. } => {
            let (message, hint) = match field {
                "member.name" => (
                    "成员名不能为空、不能重复，最长 64 个字符",
                    "写个能认出来的名字，例如「小李的笔记本」",
                ),
                "member.note" => ("备注最多 200 字", "删掉一些再保存"),
                _ => ("成员档案不合法", "检查名字与角色后重试"),
            };
            IpcError::bad_input(message, hint)
        }
        other => IpcError::from(other),
    }
}

/// 最新的应用日志文件（`logs/app-YYYY-MM-DD.log`）。
fn latest_app_log(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("app-") && name.ends_with(".log")
        })
        .filter_map(|e| {
            let modified = e.metadata().ok()?.modified().ok()?;
            Some((modified, e.path()))
        })
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

/// 服务器档案校验错误 → 给人看的一句话。
fn server_input_error(e: bin_config::ConfigError) -> IpcError {
    match e {
        bin_config::ConfigError::Validation { field, .. } => {
            let (message, hint) = match field {
                "server.name" => (
                    "服务器名不能为空、不能带首尾空格，最长 64 个字符",
                    "重名也会被拦：起个和现有条目不一样的名字",
                ),
                "server.addr" => (
                    "地址格式不对，要写成 tcp://主机:端口 这样的形式",
                    "协议支持 tcp / udp / wg / ws / wss，看内核的 peers 规则",
                ),
                "server.note" => ("备注最多 200 字", "删掉一些再保存"),
                _ => ("服务器档案不合法", "检查名字与地址后重试"),
            };
            IpcError::bad_input(message, hint)
        }
        other => IpcError::from(other),
    }
}

/// 档案校验错误 → 给人看的一句话。
///
/// `ConfigError` 的 reason 是英文（库层不该出现中文），直接透给界面等于让用户读日志。
/// 这里按字段翻成人话；字段名来自 `bin_config::network` 的校验点。
fn network_input_error(e: bin_config::ConfigError) -> IpcError {
    match e {
        bin_config::ConfigError::Validation { field, .. } => {
            let (message, hint) = match field {
                "network.name" => (
                    "网络名不能为空、不能带首尾空格或换行，最长 64 个字符",
                    "网络名要与实例里的「网络名」完全一致",
                ),
                "network.cidr" => (
                    "网段格式不对，要写成网络地址，例如 10.126.126.0/24",
                    "主机位必须为 0；不确定就留空",
                ),
                "network.note" => ("备注最多 200 字", "删掉一些再保存"),
                _ => ("网络档案不合法", "检查备注与网段后重试"),
            };
            IpcError::bad_input(message, hint)
        }
        other => IpcError::from(other),
    }
}

/// 客户端固定只支持 EasyTier 2.7.1。
fn require_supported_kernel(version: &KernelVersion) -> Result<(), IpcError> {
    if version.is_supported() {
        Ok(())
    } else {
        Err(unsupported_kernel_error(version))
    }
}

fn unsupported_kernel_error(version: &KernelVersion) -> IpcError {
    IpcError::fault(FaultCode::KernelUnsupported).with_detail(format!(
        "EasyTier {version} 不受支持；客户端固定使用 EasyTier {}",
        bin_config::REQUIRED_KERNEL_VERSION
    ))
}

fn kernel_view(
    paths: &BinPaths,
    m: &bin_kernel::KernelManifest,
    used_by: Vec<String>,
    is_default: bool,
) -> KernelView {
    let dir = paths.kernel_dir(&m.dir_name());
    KernelView {
        version: m.version.as_str().to_string(),
        supported: m.version.is_supported(),
        channel: m.channel_label().to_string(),
        origin: m.origin.as_str().to_string(),
        os: m.os.clone(),
        arch: m.arch.clone(),
        installed_at: m.installed_at.clone(),
        is_stable: m.is_stable(),
        modified: m.modified,
        capability_count: m.capabilities.len(),
        capabilities: m.capabilities.clone(),
        limits: m.limits.clone(),
        core_path: dir
            .join(bin_kernel::core_file_name())
            .display()
            .to_string(),
        cli_path: dir
            .join(bin_kernel::cli_file_name())
            .display()
            .to_string(),
        used_by,
        is_default,
    }
}

/// 内核版本 → 使用它的实例名清单。
///
/// 实例配置的 `kernel_version` 永远非空（校验拒绝空串，新建时拷贝当时的默认值），
/// 直接按字面匹配——这里看到的就是「重启后实际会用哪个」。
fn kernel_usage_map(instances: &[bin_config::InstanceConfig]) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for inst in instances {
        map.entry(inst.kernel_version.clone()).or_default().push(inst.name.clone());
    }
    map
}

/// 锁内重建内核视图列表（`list_kernels` / 卸载后的刷新共用）。
fn list_kernels_locked(inner: &Inner) -> Result<Vec<KernelView>, IpcError> {
    let list = inner.mgr.kernels().list().map_err(IpcError::from)?;
    let global = inner.mgr.store().global().map_err(IpcError::from)?;
    let instances = inner.mgr.list().map_err(IpcError::from)?;
    let usage = kernel_usage_map(&instances);
    Ok(list
        .iter()
        .map(|m| {
            let used_by = usage.get(m.version.as_str()).cloned().unwrap_or_default();
            let is_default = m.version.as_str() == global.default_kernel_version;
            kernel_view(inner.mgr.paths(), m, used_by, is_default)
        })
        .collect())
}

fn issue_of(f: FaultCode) -> PreflightIssue {
    PreflightIssue {
        code: f.code().to_string(),
        message: f.message().to_string(),
        hint: f.hint().to_string(),
    }
}

fn normalize_ip(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_peers(raw: &[String]) -> Vec<PeerEntry> {
    raw.iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|uri| PeerEntry {
            uri: uri.to_string(),
        })
        .collect()
}

fn parse_proxies(raw: &[String]) -> Vec<ProxyNetwork> {
    raw.iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|cidr| ProxyNetwork {
            cidr: cidr.to_string(),
        })
        .collect()
}

/// 取目录里最新的 `core-*.log`。按文件名排序即以时间排序（时间戳在名字里）。
fn latest_log(dir: &Path) -> Option<std::path::PathBuf> {
    let mut best: Option<std::path::PathBuf> = None;
    for entry in std::fs::read_dir(dir).ok()? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("core-") || !name.ends_with(".log") {
            continue;
        }
        if best.as_ref().map(|b| &path > b).unwrap_or(true) {
            best = Some(path);
        }
    }
    best
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 进程内第一次观察某个账号时，过滤掉文件里最后一条已是 `connected` 的房间。
///
/// 应用被强杀时不会留下断开事件；重启后如果直接补一条连接，时间线会
/// 凭空多一次「连接开始」。账号切换也走这里，避免切回旧账号时重复。
fn fresh_connections(
    events_path: &Path,
    account: &str,
    rooms: &BTreeSet<String>,
) -> BTreeSet<String> {
    let existing = center_history::read_events(events_path);
    rooms
        .iter()
        .filter(|room| {
            center_history::latest_kind_for(&existing, account, room)
                != Some(center_history::ConnectionEventKind::Connected)
        })
        .cloned()
        .collect()
}

/// 主动断开 / 退出应用时立刻补记断开事件。
///
/// 采样线程每 30 秒才看一次状态，退出时不会再有下一轮；不在这里补，
/// 时间线会一直停在「连接中」，下次启动还会把连接当成连续的。
fn flush_history_disconnect(inner: &mut Inner, at_ms: u64) {
    let Some(account) = inner.history_account.clone() else {
        return;
    };
    if inner.history_rooms.is_empty() {
        return;
    }
    let base = inner.mgr.paths().base().to_path_buf();
    let path = center_history::history_events_path(&base);
    let rooms = std::mem::take(&mut inner.history_rooms);
    if let Err(e) = center_history::append_events(
        &path,
        &account,
        at_ms,
        &rooms,
        center_history::ConnectionEventKind::Disconnected,
    ) {
        eprintln!(
            "[BinTierControl] 连接事件写入失败 {}: {e}",
            path.display()
        );
    }
}

/// 供 UI 复用的默认监听端口，避免前端硬编码 11010。
/// 新建实例对话框的默认监听端口。
///
/// 不能无脑返回 11010：多开实例时第二个实例一启动就撞端口，内核秒退成
/// E2001「进程启动失败」，用户完全看不出是端口问题。这里顺延到第一个
/// 空闲端口——包括已被别的软件占用的情况（探测会真的 bind 一次）。
pub fn default_listeners() -> ListenersSection {
    let mut l = ListenersSection::default();
    if let Some(free) = bin_platform::first_free_port(l.tcp, LISTENER_SCAN_SPAN) {
        // tcp/udp 用同一个端口号：内核两个协议都监听同一个号，分开给没有意义。
        l.tcp = free;
        l.udp = free;
    }
    l
}

impl std::fmt::Debug for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backend").finish_non_exhaustive()
    }
}

/// 速率单位换算（前端也用同一套，避免两边显示不同）。
pub fn human_rate(rate: Rate) -> (f64, &'static str) {
    let max = rate.tx_bps.max(rate.rx_bps) as f64;
    if max >= 1024.0 * 1024.0 {
        (max / (1024.0 * 1024.0), "MiB/s")
    } else if max >= 1024.0 {
        (max / 1024.0, "KiB/s")
    } else {
        (max, "B/s")
    }
}

/// 房主房间的待确认申请数是否比上次轮询多。
///
/// 好友共享给我的房间（`shared=true`）不参与：那里的申请属于房主侧。
fn pending_requests_increased(room: &center_api::RoomInfo, previous: usize) -> bool {
    !room.shared && room.pending_request_count > previous
}

/// 房主房间的同步失败数是否比上次轮询多。
fn sync_failures_increased(room: &center_api::RoomInfo, previous: usize) -> bool {
    !room.shared && room.sync_failed_count > previous
}

#[allow(dead_code)]
const _: &str = code::INTERNAL;

#[cfg(test)]
mod tests {
    use super::*;

    fn backend() -> (Backend, std::path::PathBuf) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("bintier-ipc-{}-{}", std::process::id(), n));
        (Backend::new(BinPaths::with_base(&base)).unwrap(), base)
    }

    fn input(name: &str) -> CreateInstanceInput {
        CreateInstanceInput {
            name: name.to_string(),
            network_name: None,
            secret: "s3cret".into(),
            kind: Some(InstanceKind::Tun),
            ipv4: Some("10.126.126.10".into()),
            socks5_port: None,
            dhcp: false,
            kernel_version: None,
            listeners: None,
            // 中心构建不允许手填服务器：测试默认也不带 peer。
            peers: Vec::new(),
            proxy_networks: vec!["192.168.1.0/24".into()],
            advanced: None,
        }
    }

    #[test]
    fn diagnostics_report_is_safe_on_fresh_backend() {
        use crate::diagnostics::DiagnosticStatus;
        let (b, base) = backend();
        let report = b.run_diagnostics().unwrap();
        assert!(!report.checks.is_empty());
        let session = report
            .checks
            .iter()
            .find(|c| c.id == "center_session")
            .unwrap();
        assert_eq!(session.status, DiagnosticStatus::Fail);
        // 未登录时不发起中心请求，组网检查应为跳过。
        assert!(report
            .checks
            .iter()
            .any(|c| c.id == "network" && c.status == DiagnosticStatus::Skip));
        assert!(!report.report_text.contains("machine_id"));
        assert!(!report.report_text.contains("tcp://"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn notification_write_failure_is_reportable() {
        let (b, base) = backend();
        // 让目标路径变成目录，rename 必然失败，模拟磁盘/杀软占用。
        std::fs::create_dir_all(base.join("notifications.jsonl")).unwrap();
        let ok = b.lock().notify(
            NotificationEntry::new("info", "system", "丢失", "写入失败"),
            None,
        );
        assert!(!ok);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn account_switch_clears_previous_inbox() {
        let (b, base) = backend();
        b.lock().notify(
            NotificationEntry::new("info", "friend_request", "旧账号", "不应泄漏"),
            None,
        );
        let paths = BinPaths::with_base(&base);
        notifications::write_state(
            &paths.notifications_state_file(),
            &NotificationState {
                username: "alice".into(),
                logged_in: true,
                initialized: true,
                ..Default::default()
            },
        )
        .unwrap();
        b.lock().after_login("bob");
        let view = b.notifications().unwrap();
        assert_eq!(view.total, 0);
        let state = notifications::read_state(&paths.notifications_state_file());
        assert_eq!(state.username, "bob");
        assert!(!state.initialized);
        assert!(state.logged_in);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn pending_request_notification_only_on_increase() {
        let mut room = center_api::RoomInfo {
            network_id: "room-1".into(),
            display_name: "演示房间".into(),
            pending_request_count: 1,
            ..Default::default()
        };
        assert!(pending_requests_increased(&room, 0));
        assert!(!pending_requests_increased(&room, 1));
        assert!(!pending_requests_increased(&room, 2));
        room.pending_request_count = 3;
        assert!(pending_requests_increased(&room, 1));
        // 好友共享给我的房间不产生房主侧提醒。
        room.shared = true;
        assert!(!pending_requests_increased(&room, 0));
    }

    #[test]
    fn sync_failures_are_notified_only_on_increase() {
        let mut room = center_api::RoomInfo {
            network_id: "room-1".into(),
            display_name: "演示房间".into(),
            sync_failed_count: 1,
            ..Default::default()
        };
        assert!(sync_failures_increased(&room, 0));
        assert!(!sync_failures_increased(&room, 1));
        room.sync_failed_count = 3;
        assert!(sync_failures_increased(&room, 1));
        // 重试成功后数量下降只更新基线，不再提醒。
        room.sync_failed_count = 0;
        assert!(!sync_failures_increased(&room, 3));
        // 好友共享给我的房间不产生房主侧提醒。
        room.shared = true;
        room.sync_failed_count = 2;
        assert!(!sync_failures_increased(&room, 0));
    }

    #[test]
    fn remember_room_extends_baseline_once() {
        let (b, base) = backend();
        let paths = BinPaths::with_base(&base);
        b.lock().remember_room("room-1");
        b.lock().remember_room("room-1");
        let state = notifications::read_state(&paths.notifications_state_file());
        assert_eq!(state.room_ids, vec!["room-1".to_string()]);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn notifications_round_trip_and_persist() {
        let (b, base) = backend();
        b.lock().notify(
            NotificationEntry::new("info", "system", "hello", "world").target("settings", None),
            None,
        );
        let view = b.notifications().unwrap();
        assert_eq!(view.unread, 1);
        assert_eq!(view.items[0].title, "hello");
        assert_eq!(b.notification_summary().unwrap().unread, 1);

        let view = b.mark_notifications_read(None).unwrap();
        assert_eq!(view.unread, 0);

        // 重新构造 Backend 仍能读到：已读状态与条目都落盘。
        let again = Backend::new(BinPaths::with_base(&base)).unwrap();
        let view = again.notifications().unwrap();
        assert_eq!(view.total, 1);
        assert!(view.items[0].read);
        assert_eq!(again.clear_notifications().unwrap().removed, 1);
        assert_eq!(again.notification_summary().unwrap().total, 0);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn create_list_and_get() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        assert_eq!(v.name, "home-lan");
        assert_eq!(v.network_name, "home-lan");
        assert!(v.has_secret);
        assert!(
            v.peers.is_empty(),
            "中心构建不得保留任何手填 peer：展示层也不能看到"
        );
        assert_eq!(v.proxy_networks.len(), 1);
        assert_eq!(v.kernel_version, "2.7.1");
        assert_eq!(v.state_label, "已创建");

        assert_eq!(b.list_instances().unwrap().len(), 1);
        assert_eq!(b.instance(&v.id).unwrap().id, v.id);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn create_rejects_unsupported_kernel_version() {
        let (b, base) = backend();
        let mut bad = input("bad-kernel");
        bad.kernel_version = Some("2.6.4".into());
        let e = b.create_instance(bad).unwrap_err();
        assert_eq!(e.code, "E1005");
        assert!(e.hint.contains("2.7.1"));

        // 尾随 0 会被规范化到固定版本，而不是产生第二个目录。
        let mut ok = input("ok-kernel");
        ok.kernel_version = Some("2.7.1.0".into());
        let v = b.create_instance(ok).unwrap();
        assert_eq!(v.kernel_version, "2.7.1");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn services_crud_round_trip() {
        let (b, base) = backend();
        let inst = b.create_instance(input("home-lan")).unwrap();
        let input = AddServiceInput {
            name: "NAS".into(),
            kind: bin_config::ServiceKind::Http,
            instance_id: inst.id.clone(),
            host: "10.126.126.5".into(),
            port: 5000,
            username: String::new(),
            note: "管理页".into(),
        };
        let list = b.add_service(input).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].address, "10.126.126.5:5000");
        assert_eq!(list[0].instance_name, "home-lan");

        let updated = b
            .update_service(
                &list[0].id,
                AddServiceInput {
                    name: "NAS".into(),
                    kind: bin_config::ServiceKind::Http,
                    instance_id: inst.id.clone(),
                    host: "10.126.126.5".into(),
                    port: 5001,
                    username: String::new(),
                    note: String::new(),
                },
            )
            .unwrap();
        assert_eq!(updated[0].port, 5001);
        assert_eq!(b.remove_service(&updated[0].id).unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn acl_crud_and_public_cidr_rejected() {
        let (b, base) = backend();
        let rule = UpsertAclRuleInput {
            name: "allow-nas".into(),
            enabled: true,
            action: bin_config::AclAction::Allow,
            direction: bin_config::AclDirection::In,
            protocol: bin_config::AclProtocol::Tcp,
            local_port: Some(5000),
            remote_cidr: "10.0.0.0/8".into(),
            note: String::new(),
        };
        let list = b.upsert_acl_rule(None, rule.clone()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].port_label, "tcp/5000");
        assert!(b.preview_acl().unwrap().contains("BinTier ACL"));

        let mut bad = rule.clone();
        bad.name = "bad".into();
        bad.remote_cidr = "0.0.0.0/0".into();
        let err = b.upsert_acl_rule(None, bad).unwrap_err();
        assert_eq!(err.code, code::BAD_INPUT);

        let updated = b
            .upsert_acl_rule(
                Some(&list[0].id),
                UpsertAclRuleInput {
                    enabled: false,
                    ..rule
                },
            )
            .unwrap();
        assert!(!updated[0].enabled);
        assert_eq!(b.remove_acl_rule(&updated[0].id).unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn members_crud_and_invite() {
        let (b, base) = backend();
        let inst = b.create_instance(input("home-lan")).unwrap();
        let input = UpsertMemberInput {
            name: "小李".into(),
            role: bin_config::MemberRole::Member,
            instance_id: Some(inst.id.clone()),
            note: String::new(),
        };
        let list = b.upsert_member(None, input).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].instance_name, "home-lan");

        let invite = b
            .invite_member(&list[0].id, &inst.id, true)
            .unwrap();
        assert!(invite.link.starts_with("bin://"));
        assert!(invite.includes_secret);
        assert!(invite.members[0].last_invited_at.is_some());

        assert_eq!(b.remove_member(&list[0].id).unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn create_rejects_empty_secret_with_e3002() {
        let (b, base) = backend();
        let mut inp = input("x");
        inp.secret = "   ".into();
        let err = b.create_instance(inp).unwrap_err();
        assert_eq!(err.code, FaultCode::SecretUnavailable.code());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn tun_requires_ip() {
        let (b, base) = backend();
        let mut inp = input("no-ip");
        inp.ipv4 = None;
        let err = b.create_instance(inp).unwrap_err();
        assert_eq!(err.code, "E3001");
        assert!(err.detail.unwrap().contains("ipv4"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn relay_drops_ipv4_silently() {
        let (b, base) = backend();
        let mut inp = input("relay");
        inp.kind = Some(InstanceKind::Relay);
        inp.ipv4 = Some("10.126.126.9".into());
        let v = b.create_instance(inp).unwrap();
        assert!(v.ipv4.is_none(), "relay must not keep a tun address");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn update_applies_partial_patch_and_persists() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();

        let updated = b
            .update_instance(
                &v.id,
                UpdateInstanceInput {
                    name: Some("renamed".into()),
                    ipv4: Some("10.9.9.9".into()),
                    secret: Some("rotated".into()),
                    ..Default::default()
                },
            )
            .unwrap();

        assert_eq!(updated.name, "renamed");
        assert_eq!(updated.ipv4.as_deref(), Some("10.9.9.9"));
        assert!(updated.peers.is_empty());
        assert!(updated.has_secret);

        // 落盘后再读
        let reloaded = b.instance(&v.id).unwrap();
        assert_eq!(reloaded.name, "renamed");
        assert!(reloaded.peers.is_empty());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn update_rejects_manual_peers_in_center_build() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();

        let err = b
            .update_instance(
                &v.id,
                UpdateInstanceInput {
                    peers: Some(vec!["tcp://1.2.3.4:11010".into()]),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(err.code, code::BAD_INPUT);
        assert!(b.instance(&v.id).unwrap().peers.is_empty());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn clearing_ipv4_is_possible() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let err = b
            .update_instance(
                &v.id,
                UpdateInstanceInput {
                    ipv4: Some(String::new()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        // tun 型清空 ipv4 会被校验拦住 —— 想这么干必须先切 relay
        assert_eq!(err.code, "E3001");

        let updated = b
            .update_instance(
                &v.id,
                UpdateInstanceInput {
                    kind: Some(InstanceKind::Relay),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(updated.ipv4.is_none());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn update_rejects_unsupported_kernel() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let err = b
            .update_instance(
                &v.id,
                UpdateInstanceInput {
                    kernel_version: Some("9.9.9".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(err.code, "E1005");
        assert!(err.hint.contains("2.7.1"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn kernel_commands_reject_unsupported_version_up_front() {
        let (b, base) = backend();

        let e = b
            .import_kernel(ImportKernelInput {
                version: "2.6.4".into(),
                core_path: "missing-core.exe".into(),
                cli_path: "missing-cli.exe".into(),
            })
            .unwrap_err();
        assert_eq!(e.code, "E1005");

        let e = b
            .download_kernel(
                DownloadKernelInput {
                    version: "2.6.4".into(),
                },
                None,
            )
            .unwrap_err();
        assert_eq!(e.code, "E1005", "下载门禁应在联网之前");

        let e = b.set_default_kernel("2.6.4").unwrap_err();
        assert_eq!(e.code, "E1005");

        let e = b.probe_kernel("2.6.4").unwrap_err();
        assert_eq!(e.code, "E1005");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn stop_before_start_is_b1002() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let err = b.stop_instance(&v.id).unwrap_err();
        assert_eq!(err.code, code::NOT_RUNNING);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn start_without_kernel_fails_fast_with_preflight_code() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let err = b.start_instance(&v.id).unwrap_err();
        assert_eq!(err.code, "E1001");
        assert!(err.detail.is_some());

        // 前置拒绝不等于启动失败：进程根本没被拉起，状态不该被涂成 faulted。
        // UI 依据错误码弹窗，列表仍显示「已创建」，补好内核后可直接重试。
        let after = b.instance(&v.id).unwrap();
        assert_eq!(after.status.fault, None);
        assert_eq!(after.state_label, "已创建");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn preflight_report_lists_issues() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let r = b.preflight(&v.id).unwrap();
        assert!(!r.ok);
        assert!(r.issues.iter().any(|i| i.code == "E1001"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn two_instances_with_same_ip_are_flagged() {
        let (b, base) = backend();
        let a = b.create_instance(input("a")).unwrap();
        let b2 = b.create_instance(input("b")).unwrap();

        let list = b.list_instances().unwrap();
        let av = list.iter().find(|v| v.id == a.id).unwrap();
        assert_eq!(av.subnet_conflicts_with, vec![b2.id.clone()]);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn remove_cleans_up() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        b.remove_instance(&v.id).unwrap();
        assert!(b.list_instances().unwrap().is_empty());
        assert_eq!(b.instance(&v.id).unwrap_err().code, code::NOT_FOUND);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn system_info_reports_fixed_kernel_version() {
        let (b, base) = backend();
        let s = b.system_info().unwrap();
        assert_eq!(s.default_kernel_version, "2.7.1");
        assert_eq!(s.recommended_kernel_version.as_deref(), Some("2.7.1"));
        assert!(s.kernel_download_enabled, "v1.0 起在线下载默认开");
        assert_eq!(s.instance_count, 0);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn metrics_view_is_empty_before_running() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let m = b.metrics(&v.id).unwrap();
        assert_eq!(m.capacity, DEFAULT_CAPACITY);
        assert!(m.samples.is_empty());
        assert_eq!(m.rate, Rate::default());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn detail_view_is_empty_before_running() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let d = b.instance_detail(&v.id).unwrap();
        assert_eq!(d.metrics.id, v.id);
        assert!(d.metrics.samples.is_empty(), "未运行不该有曲线");
        assert_eq!(d.metrics.rate, Rate::default());
        assert_eq!(d.topology.id, v.id);
        assert!(d.topology.peers.is_empty());
        assert_eq!(d.topology.diff.online, 0);
        assert!(d.node.is_none(), "未运行读不到本机节点");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn status_event_is_emitted_once_per_state_change() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();

        let mut inner = b.lock();
        let mut first = Vec::new();
        inner.push_status(&v.id, &mut first);
        assert_eq!(first.len(), 1, "first push must emit");
        assert!(matches!(first[0], AppEvent::Instance { .. }));

        // 1Hz 轮询若每次都推，前端每秒重渲染一次 —— 必须是「变化才推」。
        let mut second = Vec::new();
        inner.push_status(&v.id, &mut second);
        assert!(second.is_empty(), "unchanged status must not re-emit");
        drop(inner);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn poll_is_noop_without_running_instances() {
        let (b, base) = backend();
        let _ = b.create_instance(input("home-lan")).unwrap();
        assert!(b.poll().is_empty());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn log_tail_without_logs_gives_actionable_error() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let err = b.log_tail(&v.id, Some(50)).unwrap_err();
        assert_eq!(err.code, code::BAD_INPUT);
        assert!(err.hint.contains("启动"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn log_tail_picks_newest_file() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();
        let dir = b.instance_dir(&v.id).unwrap();
        let logs = Path::new(&dir).join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("core-20260101T000000Z.log"), "old\n").unwrap();
        std::fs::write(logs.join("core-20261208T000000Z.log"), "new-a\nnew-b\n").unwrap();

        let t = b.log_tail(&v.id, Some(10)).unwrap();
        assert!(t.path.ends_with("core-20261208T000000Z.log"));
        assert_eq!(t.lines, vec!["new-a", "new-b"]);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 默认端口要避开已被占用的：否则第二个实例一启动就被内核秒退。
    #[test]
    fn default_listener_skips_busy_port() {
        // 占住 11010（内核默认端口），模拟「第一个实例已经在跑」。
        let held_tcp = std::net::TcpListener::bind(("0.0.0.0", 11010));
        let l = default_listeners();

        if held_tcp.is_ok() {
            assert_ne!(l.tcp, 11010, "11010 已被占用，不能还推荐它");
            assert_eq!(l.tcp, l.udp, "tcp/udp 用同一个端口号");
            assert!(l.tcp >= 11010, "只能在默认端口之后顺延，不能倒退");
        }
        // 端口本来就空着（或系统不让绑）时，保持默认值即可。
        drop(held_tcp);
    }

    #[test]
    fn human_rate_scales() {
        // 直接构造 Rate，避免依赖上面的端口探测结果。
        let (v, unit) = human_rate(Rate {
            tx_bps: 512,
            rx_bps: 1,
        });
        assert_eq!(v, 512.0);
        assert_eq!(unit, "B/s");

        let (_, unit) = human_rate(Rate {
            tx_bps: 4096,
            rx_bps: 0,
        });
        assert_eq!(unit, "KiB/s");
    }

    // -- 仪表盘 -------------------------------------------------------------

    fn dash(
        id: &str,
        state: InstanceState,
        online: usize,
        tx_bps: u64,
        lat: Option<f64>,
        src: TrafficSource,
    ) -> DashboardInstance {
        DashboardInstance {
            id: id.into(),
            name: id.into(),
            kind: InstanceKind::Tun,
            state,
            state_label: state.label().to_string(),
            health: if state == InstanceState::Running {
                Health::Healthy
            } else {
                Health::Down
            },
            health_label: "x".into(),
            network_name: "net".into(),
            ipv4: Some("10.0.0.1".into()),
            socks5_port: None,
            online,
            p2p: online,
            relay: 0,
            unknown: 0,
            rate: Rate {
                tx_bps,
                rx_bps: 0,
            },
            avg_latency_ms: lat,
            traffic_source: src,
            since: "2026-12-08T00:00:00Z".into(),
            last_event_at_ms: None,
            restart_count: 0,
            fault: None,
            conflict_count: 0,
            stale_ms: 0,
            has_data: lat.is_some(),
        }
    }

    #[test]
    fn dashboard_totals_weight_latency_by_online() {
        let rows = vec![
            dash("a", InstanceState::Running, 9, 100, Some(10.0), TrafficSource::Stats),
            dash("b", InstanceState::Running, 1, 50, Some(300.0), TrafficSource::PeerFallback),
            dash("c", InstanceState::Stopped, 0, 0, None, TrafficSource::None),
        ];
        let t = totals_of(&rows);

        assert_eq!(t.instances, 3);
        assert_eq!(t.running, 2);
        assert_eq!(t.idle, 1);
        assert_eq!(t.online, 10);
        assert_eq!(t.tx_bps, 150);
        assert_eq!(t.estimated, 1, "peer_fallback 必须计入估算实例数");
        // 未加权平均是 155，加权后 (10*9 + 300*1)/10 = 39 —— 这个差别正是测试的意义
        let lat = t.avg_latency_ms.unwrap();
        assert!((lat - 39.0).abs() < 1e-9, "got {lat}");
    }

    #[test]
    fn needs_sample_respects_ttl_grace_and_fast() {
        assert!(
            needs_sample(true, None, false, false),
            "running without any sample must sample"
        );
        assert!(needs_sample(true, Some(DASHBOARD_TTL_MS + 1), false, false));
        assert!(
            !needs_sample(true, Some(100), false, false),
            "fresh ring (1Hz collector) must be reused"
        );
        assert!(
            !needs_sample(true, Some(DASHBOARD_TTL_MS + 1), false, true),
            "fast mode must never spawn easytier-cli"
        );
        assert!(
            !needs_sample(true, Some(DASHBOARD_TTL_MS + 1), true, false),
            "startup grace: RPC not ready yet"
        );
        assert!(!needs_sample(false, None, false, false), "stopped never samples");
    }

    #[test]
    fn dashboard_lists_stopped_instances_without_sampling() {        let (b, base) = backend();
        b.create_instance(input("a")).unwrap();
        b.create_instance(input("b")).unwrap();

        let d = b.dashboard(false).unwrap();
        assert_eq!(d.instances.len(), 2);
        assert_eq!(d.totals.instances, 2);
        assert_eq!(d.totals.running, 0);
        assert_eq!(d.sampling.sampled, 0, "nothing running → zero spawns");
        assert_eq!(d.sampling.failed, 0);
        assert_eq!(d.sampling.skipped, 2);
        assert!(d.instances.iter().all(|r| !r.has_data && r.stale_ms == 0));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn dashboard_counts_duplicate_virtual_ip() {
        let (b, base) = backend();
        b.create_instance(input("a")).unwrap();
        // 与 a 同虚拟 IP（input() 固定 10.126.126.10）
        b.create_instance(input("b")).unwrap();

        let d = b.dashboard(true).unwrap();
        assert!(d.instances.iter().all(|r| r.conflict_count == 1));
        assert_eq!(d.totals.conflicts, 2, "两个实例都参与冲突");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn timeline_records_create_and_delete() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();

        let d = b.dashboard(false).unwrap();
        assert_eq!(d.recent.len(), 1);
        assert_eq!(d.recent[0].instance_name, "home-lan");
        assert!(d.recent[0].text.contains("新建实例"), "got {}", d.recent[0].text);

        b.remove_instance(&v.id).unwrap();
        let d = b.dashboard(false).unwrap();
        assert_eq!(d.recent[0].text, "实例已删除");
        // 删完仍要留名字，否则那条事件没有主语。
        assert_eq!(d.recent[0].instance_name, "home-lan");
        assert_eq!(d.recent[0].instance_id.as_deref(), Some(v.id.as_str()));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn timeline_records_rejected_start() {
        let (b, base) = backend();
        let v = b.create_instance(input("home-lan")).unwrap();

        // 临时数据目录里没有内核 → preflight 直接拒绝，事件流要留痕。
        let err = b.start_instance(&v.id).unwrap_err();
        assert_eq!(err.code, FaultCode::KernelMissing.code());

        let d = b.dashboard(false).unwrap();
        assert_eq!(d.recent[0].level, "error");
        assert_eq!(d.recent[0].kind, "fault");
        assert!(d.recent[0].text.contains("启动被拒"), "got {}", d.recent[0].text);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn timeline_keeps_newest_first_and_caps_file() {
        let (b, base) = backend();
        for i in 0..(TIMELINE_KEEP + 40) {
            b.record_for_test(&format!("e{i}"));
        }

        // 落盘版的核心不变量：文件行数有上限，不靠定期清理。
        let path = base.join(TIMELINE_FILE);
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        assert_eq!(lines, TIMELINE_KEEP, "文件不能无限增长");

        let d = b.dashboard(true).unwrap();
        assert_eq!(d.recent.len(), TIMELINE_RETURN, "总览只回最近一屏");
        assert_eq!(d.recent[0].text, format!("e{}", TIMELINE_KEEP + 39), "新→旧");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn purge_events_drops_only_orphans() {
        let (b, base) = backend();
        let v = b.create_instance(input("gone")).unwrap();
        // 临时目录没有内核 → 启动被拒，写一条带实例 id 的 error 事件。
        let _ = b.start_instance(&v.id).unwrap_err();
        b.record_for_test("still-here");
        b.remove_instance(&v.id).unwrap();

        let d = b.dashboard(true).unwrap();
        assert!(d.orphan_events >= 1, "删除实例后它的历史必须被标为失效");

        let r = b.purge_events().unwrap();
        assert!(r.removed >= 1, "至少有那条启动被拒");

        let d2 = b.dashboard(true).unwrap();
        assert_eq!(d2.orphan_events, 0);
        assert!(
            d2.recent.iter().any(|e| e.text == "still-here"),
            "没有主语的事件不能顺带删掉"
        );

        // 幂等：再点一次不该再删东西。
        assert_eq!(b.purge_events().unwrap().removed, 0);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn networks_group_by_name() {
        let (b, base) = backend();
        let mut a = input("alpha");
        a.network_name = Some("prod".into());
        let mut c = input("beta");
        c.network_name = Some("prod".into());
        let mut d = input("gamma");
        d.network_name = Some("lab".into());
        b.create_instance(a).unwrap();
        b.create_instance(c).unwrap();
        b.create_instance(d).unwrap();

        let nets = b.networks().unwrap();
        assert_eq!(nets.len(), 2, "同名网络必须合成一组");

        let prod = nets.iter().find(|n| n.key == "prod").unwrap();
        assert_eq!(prod.total, 2);
        assert_eq!(prod.running, 0, "没启动过就不该算运行中");
        assert_eq!(prod.instance_ids.len(), 2);

        let lab = nets.iter().find(|n| n.key == "lab").unwrap();
        assert_eq!(lab.total, 1);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn network_profile_attaches_to_group_by_name() {
        let (b, base) = backend();
        let mut a = input("alpha");
        a.network_name = Some("prod".into());
        let mut d = input("gamma");
        d.network_name = Some("lab".into());
        b.create_instance(a).unwrap();
        b.create_instance(d).unwrap();

        let nets = b
            .upsert_network(UpsertNetworkInput {
                name: "prod".into(),
                note: "线上：上海 + 广州".into(),
                cidr: Some(" 10.126.126.0/24 ".into()),
            })
            .unwrap();

        let prod = nets.iter().find(|n| n.key == "prod").unwrap();
        assert_eq!(prod.note, "线上：上海 + 广州");
        assert_eq!(prod.cidr.as_deref(), Some("10.126.126.0/24"), "空白要被裁掉");

        // 没档案的网络只有空字段，不是整条 NaN 或者缺键。
        let lab = nets.iter().find(|n| n.key == "lab").unwrap();
        assert_eq!(lab.note, "");
        assert_eq!(lab.cidr, None);

        // 清空备注/网段：传空串就是删掉，不需要第二条命令。
        let cleared = b
            .upsert_network(UpsertNetworkInput {
                name: "prod".into(),
                note: String::new(),
                cidr: Some(String::new()),
            })
            .unwrap();
        let prod = cleared.iter().find(|n| n.key == "prod").unwrap();
        assert_eq!(prod.note, "");
        assert_eq!(prod.cidr, None);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn bad_network_profile_is_bad_input_with_chinese_message() {
        let (b, base) = backend();
        let mut a = input("alpha");
        a.network_name = Some("prod".into());
        b.create_instance(a).unwrap();

        // 主机位非 0 是最常见的笔误：用户把某台机器的 IP 抄进「网段」。
        let e = b
            .upsert_network(UpsertNetworkInput {
                name: "prod".into(),
                note: String::new(),
                cidr: Some("10.126.126.10/24".into()),
            })
            .unwrap_err();
        assert_eq!(e.code, code::BAD_INPUT);
        assert!(e.message.contains("网段"), "{}", e.message);

        let e = b
            .upsert_network(UpsertNetworkInput {
                name: "  ".into(),
                note: String::new(),
                cidr: None,
            })
            .unwrap_err();
        assert_eq!(e.code, code::BAD_INPUT);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn settings_roundtrip_clamps_and_persists() {
        let (b, base) = backend();
        let s = b.settings().unwrap();
        assert!(!s.auto_start);
        assert!(!s.resume_on_launch);
        assert!(s.auto_connect, "默认开启进入房间后的断线自动重连");
        assert!(s.log_retain_days >= 1);
        assert_eq!(s.base_dir, base.display().to_string());

        // 只改一个字段：其余保持原样；0 天被夹到 1，避免删光现场。
        let s = b
            .update_settings(UpdateSettingsInput {
                resume_on_launch: Some(true),
                log_retain_days: Some(0),
                auto_start: None,
                ..Default::default()
            })
            .unwrap();
        assert!(s.resume_on_launch);
        assert!(s.auto_connect);
        assert_eq!(s.log_retain_days, 1);

        // 关掉断线自动重连：只改这一个字段，其余保持原样。
        let s = b
            .update_settings(UpdateSettingsInput {
                auto_connect: Some(false),
                ..Default::default()
            })
            .unwrap();
        assert!(!s.auto_connect);
        assert!(s.resume_on_launch);

        // 新开一个 Backend 读同一目录，确认真的落盘了。
        let again = Backend::new(BinPaths::with_base(&base)).unwrap();
        let s = again.settings().unwrap();
        assert!(s.resume_on_launch);
        assert!(!s.auto_connect);
        assert_eq!(s.log_retain_days, 1);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn shutdown_blocks_new_work_without_waiting_for_backend_lock() {
        let (b, base) = backend();
        let guard = b.inner.lock().unwrap();
        b.begin_shutdown();
        assert!(b.is_shutting_down());

        let started = std::time::Instant::now();
        assert!(b.center_supervise().is_ok(), "监督线程应直接空闲");
        assert!(b.center_history_sample().is_ok(), "历史采样应直接跳过");
        b.center_history_flush();
        assert!(b.center_connect().is_err(), "退出开始后不得再发起连接");
        assert!(b.center_status().is_err());
        assert!(b.center_rooms().is_err());
        assert!(
            started.elapsed() < std::time::Duration::from_millis(200),
            "退出门禁不能等后台锁"
        );

        drop(guard);
        let status = b.center_disconnect_for_exit().unwrap();
        assert!(!status.running);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn share_link_carries_secret_only_when_asked() {
        let (b, base) = backend();
        let v = b.create_instance(input("alpha")).unwrap();

        let plain = b.share_instance(&v.id, false).unwrap();
        assert!(plain.link.starts_with("bin://"));
        assert!(!plain.includes_secret);
        assert!(!plain.link.contains("s3cret"));

        let full = b.share_instance(&v.id, true).unwrap();
        assert!(full.includes_secret);
        assert_ne!(plain.link, full.link);
        // 链接是 base64，但绝不该出现明文密钥。
        assert!(!full.link.contains("s3cret"), "链接不能明文暴露密钥");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn prune_logs_removes_only_stale_core_logs() {
        let (b, base) = backend();
        let v = b.create_instance(input("alpha")).unwrap();
        let logs = BinPaths::with_base(&base).logs_dir(&v.id);
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("core-20261210T000000Z.log"), "fresh\n").unwrap();
        std::fs::write(logs.join("keep-me.txt"), "user file\n").unwrap();

        b.prune_logs(7);
        assert!(logs.join("core-20261210T000000Z.log").exists(), "新日志必须保留");
        assert!(logs.join("keep-me.txt").exists(), "非内核日志一律不碰");

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn last_running_snapshot_is_consumed_once() {
        let (b, base) = backend();
        b.update_settings(UpdateSettingsInput {
            resume_on_launch: Some(true),
            ..Default::default()
        })
        .unwrap();
        // 没有运行中的实例时写空快照；恢复必须返回 0 且把文件吃掉。
        b.save_last_running().unwrap();
        let path = base.join(LAST_RUNNING_FILE);
        assert!(path.exists());
        assert_eq!(b.resume_last_running(), 0);
        assert!(!path.exists(), "快照只能消费一次");

        // 关掉开关后不应该再留下快照。
        b.update_settings(UpdateSettingsInput {
            resume_on_launch: Some(false),
            ..Default::default()
        })
        .unwrap();
        b.save_last_running().unwrap();
        assert!(!path.exists());

        let _ = std::fs::remove_dir_all(base);
    }
}
