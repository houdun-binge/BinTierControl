//! 前端 DTO。
//!
//! 与内部模型（`InstanceConfig` / `InstanceStatus` / `KernelManifest`）分开是刻意的：
//! 内部模型会随时重构，而 DTO 一旦发给前端就是**契约**。字段只增不改，
//! 改语义必须换名（例如 `health_label` 而不是改 `health` 的含义）。
//!
//! 另外所有 DTO 都不含密钥：`secret_ref` 只折算成 `has_secret: bool`。

use bin_config::{AdvancedFlags, InstanceKind, ListenersSection, PeerEntry, ProxyNetwork};
use bin_rpc::{NodeInfo, RouteInfo};
use bin_state::{Health, InstanceState, InstanceStatus, MetricsTick, PeerSnapshot, Rate, TopologyDiff};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// 实例
// ---------------------------------------------------------------------------

/// 运行期信息。只有真的被本进程托管时才有。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningView {
    pub pid: u32,
    pub rpc_port: u16,
    pub log_path: String,
    /// Job Object 是否挂上；`false` 意味着退出时可能残留子进程。
    pub job_attached: bool,
}

/// 前端的「一个实例」= 配置 + 状态 + 运行期 + 冲突提示。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceView {
    pub id: String,
    pub name: String,
    pub kind: InstanceKind,
    pub kernel_version: String,

    pub network_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<String>,
    pub dhcp: bool,
    pub hostname: String,
    pub listeners: ListenersSection,
    pub peers: Vec<PeerEntry>,
    pub proxy_networks: Vec<ProxyNetwork>,
    /// `kind = proxy` 的本机 SOCKS5 端口；其他 kind 为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socks5_port: Option<u16>,
    /// EasyTier `[flags]` 高级开关（低延迟优先 / 私有模式 / KCP…）。
    #[serde(default)]
    pub advanced: AdvancedFlags,

    pub status: InstanceStatus,
    /// 落盘事件流里该实例的最后一条事件时间（毫秒）。
    ///
    /// 侧栏的「x 秒前」用它，不用 `status.since` —— 原因同
    /// [`DashboardInstance::last_event_at_ms`]：`since` 在跨进程时会被填成当前时间。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_at_ms: Option<u64>,
    pub state_label: String,
    pub health: Health,
    pub health_label: String,
    /// 是否存在可用密钥（**不返回密钥本身，也不返回 secret_ref**）。
    pub has_secret: bool,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<RunningView>,
    pub dir: String,
    /// 与哪些实例的虚拟网段冲突（本机自冲突，启动必失败）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subnet_conflicts_with: Vec<String>,
}

/// 创建实例的入参。
///
/// 密钥走独立字段，绝不塞进 `InstanceConfig`——那条路径一旦被打通，
/// 迟早有人把它序列化进 `instance.bin.toml`。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInstanceInput {
    pub name: String,
    /// EasyTier `network_name`，留空则与 `name` 相同。
    #[serde(default)]
    pub network_name: Option<String>,
    /// 明文密钥，落盘前立即转成平台密钥引用。
    pub secret: String,
    #[serde(default)]
    pub kind: Option<InstanceKind>,
    #[serde(default)]
    pub ipv4: Option<String>,
    #[serde(default)]
    pub dhcp: bool,
    /// `kind = proxy` 时的本机 SOCKS5 监听端口；其他 kind 忽略。
    #[serde(default)]
    pub socks5_port: Option<u16>,
    /// 留空则继承 `global.default_kernel_version`。
    #[serde(default)]
    pub kernel_version: Option<String>,
    #[serde(default)]
    pub listeners: Option<ListenersSection>,
    #[serde(default)]
    pub peers: Vec<String>,
    #[serde(default)]
    pub proxy_networks: Vec<String>,
    #[serde(default)]
    pub advanced: Option<AdvancedFlags>,
}

/// 更新实例的入参。**全部可选**：`None` = 不改动。
///
/// 语义细节：
/// - `ipv4: Some("")` 表示清空（切到 relay 时必须）；
/// - `peers` / `proxy_networks` 是**整体替换**，不是追加；
/// - `secret` 留空表示不轮换密钥。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstanceInput {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub network_name: Option<String>,
    #[serde(default)]
    pub kind: Option<InstanceKind>,
    #[serde(default)]
    pub ipv4: Option<String>,
    #[serde(default)]
    pub dhcp: Option<bool>,
    /// `Some(端口)` = 设置（proxy 模式必填）；`Some(0)` = 清除；
    /// `None` = 不改动。
    #[serde(default)]
    pub socks5_port: Option<u16>,
    #[serde(default)]
    pub kernel_version: Option<String>,
    #[serde(default)]
    pub listeners: Option<ListenersSection>,
    #[serde(default)]
    pub peers: Option<Vec<String>>,
    #[serde(default)]
    pub proxy_networks: Option<Vec<String>>,
    #[serde(default)]
    pub advanced: Option<AdvancedFlags>,
    #[serde(default)]
    pub secret: Option<String>,
}

// ---------------------------------------------------------------------------
// 启动前置检查
// ---------------------------------------------------------------------------

/// 一条会阻断启动的问题。文案直接取 `FaultCode`，前端不再自造。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightIssue {
    pub code: String,
    pub message: String,
    pub hint: String,
}

/// 前置检查结果：`ok == issues.is_empty()`，由后端算，前端不再重算。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightReport {
    pub id: String,
    pub ok: bool,
    pub issues: Vec<PreflightIssue>,
}

// ---------------------------------------------------------------------------
// 内核
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelView {
    pub version: String,
    /// 是否为客户端唯一支持的版本（EasyTier 2.7.1）。
    ///
    /// 旧版本目录仍会列出以便清理，但不可用于任何实例。
    #[serde(default)]
    pub supported: bool,
    /// `stable` / `prerelease` / `local`。
    pub channel: String,
    /// `bundled` / `local` / `downloaded`。
    pub origin: String,
    pub os: String,
    pub arch: String,
    pub installed_at: String,
    pub is_stable: bool,
    pub modified: bool,
    pub capability_count: usize,
    pub capabilities: Vec<String>,
    pub limits: Vec<String>,
    pub core_path: String,
    pub cli_path: String,
    /// 正在（或将要）使用这个内核的实例名。内核中心的「占用」提示与卸载守卫都靠它。
    #[serde(default)]
    pub used_by: Vec<String>,
    /// 是否为全局默认内核（新建实例继承它）。
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyView {
    pub version: String,
    pub ok: bool,
    pub core_ok: bool,
    pub cli_ok: bool,
    pub expected_core: String,
    pub actual_core: String,
    pub expected_cli: String,
    pub actual_cli: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportKernelInput {
    pub version: String,
    pub core_path: String,
    pub cli_path: String,
}

/// 远端可下载内核（GitHub Releases 目录）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteKernelView {
    pub version: String,
    /// `stable` / `prerelease`。
    pub channel: String,
    /// GitHub tag，如 `v2.6.4`。
    pub tag: String,
    pub published_at: String,
    pub asset_name: String,
    pub asset_size: u64,
    pub download_url: String,
    pub html_url: String,
    /// 本机是否已装同版本。
    pub installed: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadKernelInput {
    /// 要下载的版本号，如 `2.6.4`。必须在 `list_remote_kernels` 结果里出现过。
    pub version: String,
}

// ---------------------------------------------------------------------------
// 观测
// ---------------------------------------------------------------------------

/// 一个采样点（速率由后端算，前端只画）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricsSample {
    pub id: String,
    pub tick: MetricsTick,
    pub rate: Rate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_latency_ms: Option<f64>,
    /// 字节数来源。`peer_fallback` / `none` 时 UI 必须标注「估算」，不能假装精确。
    #[serde(default)]
    pub traffic_source: bin_instance::TrafficSource,
}

/// 完整的环形缓冲，用于面板首次绘制。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricsView {
    pub id: String,
    pub capacity: usize,
    pub samples: Vec<MetricsTick>,
    pub rate: Rate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_latency_ms: Option<f64>,
    /// 最近一次采样的字节来源（精确/估算）。
    #[serde(default)]
    pub traffic_source: bin_instance::TrafficSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopologyView {
    pub id: String,
    pub diff: TopologyDiff,
    pub peers: Vec<PeerSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeView(pub NodeInfo);

/// 详情页一次拿全的三个视图。
///
/// 前端原先分别调 `instance_metrics` / `instance_topology` / `instance_node`，
/// 而 metrics 与 topology 各自又会采样一次——同一个 1.5s 周期里最多四个
/// `easytier-cli` 子进程排在同一把全局锁上。合成一条后 metrics 与 topology
/// 共用同一份采样，子进程减半，且数据来自同一时刻。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceDetailView {
    pub metrics: MetricsView,
    pub topology: TopologyView,
    /// 读不到 node 不算失败：详情页其余部分照常展示。
    pub node: Option<NodeView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutesView(pub Vec<RouteInfo>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogTail {
    pub path: String,
    pub lines: Vec<String>,
    /// 文件比请求的行数更长（UI 可提示"仅显示末尾"）。
    pub truncated: bool,
}

// ---------------------------------------------------------------------------
// 仪表盘（总览页）
// ---------------------------------------------------------------------------

/// 单个实例在总览页的投影。
///
/// 比 [`InstanceView`] 轻：不带配置细节（listeners / advanced / peers 列表），
/// 只带「一眼要看到的东西」+ 采样新鲜度。总览页一次拿全量，不再逐个实例
/// 调 `metrics` / `topology` / `node`（那是 3N 次调用、N 次子进程）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardInstance {
    pub id: String,
    pub name: String,
    pub kind: InstanceKind,
    pub state: InstanceState,
    pub state_label: String,
    pub health: Health,
    pub health_label: String,
    pub network_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<String>,

    /// `kind = proxy` 的本机 SOCKS5 端口；卡片角标与「复制代理地址」用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socks5_port: Option<u16>,

    /// 远端节点分项计数（`local` 成本不计入，与拓扑 diff 口径一致）。
    pub online: usize,
    pub p2p: usize,
    pub relay: usize,
    pub unknown: usize,

    pub rate: Rate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_latency_ms: Option<f64>,
    /// 流量来源。`stats` 之外都是估算，总览必须标注。
    pub traffic_source: bin_instance::TrafficSource,

    pub since: String,
    /// 该实例在事件流里的最后一条事件时间（毫秒）。
    ///
    /// 卡片上的「x 分钟前停止」必须用它，不能用 `since`：`Manager` 的状态缓存是
    /// **内存态**，跨进程读取时 `since` 会被填成「现在」，算相对时间永远是
    /// 「1 秒前停止」。事件流是落盘的，跨进程、跨重启都还在。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_at_ms: Option<u64>,
    pub restart_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<FaultCodeType>,
    /// 与其它实例虚拟 IP 重复的数量。
    pub conflict_count: usize,

    /// 最近一次采样距今毫秒。`has_data == false` 时为 0。
    pub stale_ms: u64,
    /// 是否采到过数据。`false` 时前端显示「等待采样」，不能显示 0 B/s。
    pub has_data: bool,
}

/// `FaultCode` 的公开别名：DTO 里出现的是错误码（`E1001`），不是内部枚举细节。
pub type FaultCodeType = bin_state::FaultCode;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DashboardTotals {
    pub instances: usize,
    pub running: usize,
    /// 非运行态（含已停止 / 已创建 / 异常）。
    pub idle: usize,
    pub faulted: usize,
    pub degraded: usize,
    pub online: usize,
    pub p2p: usize,
    pub relay: usize,
    pub unknown: usize,
    /// 各实例瞬时速率之和。**近似值**：各实例采样时刻不同，前端必须标 `≈`。
    pub tx_bps: u64,
    pub rx_bps: u64,
    /// 按在线节点数加权的平均延迟；无权重时退化为算术平均。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_latency_ms: Option<f64>,
    /// 吞吐为估算值的实例数（`traffic_source != stats`）。
    pub estimated: usize,
    /// 参与虚拟 IP 冲突的实例数。
    pub conflicts: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardSampling {
    /// 本轮真正触发了采样的实例数（正常情况下应接近 0：采集线程已按 1Hz 填环）。
    pub sampled: usize,
    /// 直接复用环形缓冲的实例数。
    pub cached: usize,
    /// 采样失败数（单实例失败不冒泡，只在卡片上体现为「数据滞后」）。
    pub failed: usize,
    /// 未采样：未运行，或仍在启动宽限内。
    pub skipped: usize,
    /// 本轮是否为 fast 模式（只读缓存，不采样）。
    pub fast: bool,
}

/// 事件流条目：一条「刚刚发生了什么」。
///
/// 它不是日志（日志在实例目录里，按行看），只记用户需要知道的四类事：
/// 状态迁移、故障与恢复、启停、配置变更。目的是回答两个问题：
/// **刚才是什么让实例停了**，以及 **谁把它自己拉起来了**。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub at_ms: u64,
    /// `info` / `warn` / `error`
    pub level: String,
    /// `lifecycle`（新建/启停/删除/改配置）、`fault`（故障与恢复）、`system`
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// 事件发生时的实例名。实例被删后仍然保留 —— 否则那条「已删除」就没有主语。
    pub instance_name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardView {
    pub generated_at_ms: u64,
    pub instances: Vec<DashboardInstance>,
    pub totals: DashboardTotals,
    pub sampling: DashboardSampling,
    /// 最近事件，**新→旧**。前端直接顺序渲染，不用再排。
    #[serde(default)]
    pub recent: Vec<TimelineEntry>,
    /// 指向已删除实例的事件条数。前端据此决定是否露出「清理」入口：
    /// 为 0 时不该出现一个点了没反应的按钮。
    #[serde(default)]
    pub orphan_events: usize,
}

/// 清理失效事件的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurgeEventsView {
    pub removed: usize,
    pub kept: usize,
}

/// 一个「网络」：同一 EasyTier 网络下的全部实例。
///
/// 聚合键是 `network.name`。**注意**：EasyTier 用 name + secret 共同标识网络，
/// 而 secret 在本地是逐实例的 DPAPI 引用（`dpapi:inst:<id>`），彼此不可比，
/// 所以这里只能按名字分组 —— 同名不同密钥的两组会被合并成一组。等 secret
/// 有了可比较的指纹（哈希前缀）再收紧口径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkView {
    /// 分组键。空网络名用空串，前端按空串显示「未命名网络」。
    pub key: String,
    pub name: String,
    /// 该网络下的实例 id，按实例名排序。
    pub instance_ids: Vec<String>,
    pub total: usize,
    pub running: usize,
    /// 网络档案里的备注（没有档案时为空白）。
    #[serde(default)]
    pub note: String,
    /// 网络档案里规划的网段（`a.b.c.d/len`），没有则为 `null`。
    #[serde(default)]
    pub cidr: Option<String>,
}

/// 写一条网络档案。`note` 为空串即清空；`cidr` 为空串 / `null` 即清空。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpsertNetworkInput {
    /// 网络名，必须与实例里的 `network.name` 一致（大小写敏感）。
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub cidr: Option<String>,
}

/// 一条服务器节点档案（对端地址簿）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerView {
    pub id: String,
    pub name: String,
    /// 对端地址，形如 `tcp://host:port`。
    pub addr: String,
    #[serde(default)]
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

/// 新增服务器节点。备注可空。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddServerInput {
    /// 显示名，全局唯一（重名报错）。
    pub name: String,
    /// 对端地址，形如 `tcp://host:port`。
    pub addr: String,
    #[serde(default)]
    pub note: String,
}

/// 更新服务器节点（全量替换字段；`note` 空串即清空）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateServerInput {
    pub name: String,
    pub addr: String,
    #[serde(default)]
    pub note: String,
}

// ---------------------------------------------------------------------------
// 系统
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemView {
    pub app_version: String,
    pub platform: String,
    pub base_dir: String,
    pub elevated: bool,
    /// `os_protected`（DPAPI）或 `weak_file`。
    pub secret_strength: String,
    pub default_kernel_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_kernel_version: Option<String>,
    pub kernel_download_enabled: bool,
    pub instance_count: usize,
    pub running_count: usize,
}

/// 中心会话视图。
///
/// **绝不包含中心服务器地址**：地址只存在于编译产物内部，展示层只能看到
/// 账号、设备标识与连接状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterView {
    /// 是否已登录中心（组网的前置条件）。
    pub logged_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub machine_id: String,
    pub kernel_version: String,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default)]
    pub rpc_port: u16,
    pub state_label: String,
    pub health_label: String,
    /// 上次组网因 TUN 内核未能启动中断（未授权或虚拟网卡异常）。
    #[serde(default)]
    pub needs_admin: bool,
    /// 会话是否按用户选择保存到系统密钥存储，供下次启动自动登录。
    #[serde(default)]
    pub remember_login: bool,
}

impl From<bin_instance::CenterStatus> for CenterView {
    fn from(s: bin_instance::CenterStatus) -> Self {
        Self {
            logged_in: s.logged_in,
            username: s.username,
            machine_id: s.machine_id,
            kernel_version: s.kernel_version,
            running: s.running,
            pid: s.pid,
            rpc_port: s.rpc_port,
            state_label: s.state_label,
            health_label: s.health_label,
            needs_admin: s.needs_admin,
            remember_login: s.remember_login,
        }
    }
}

/// 用户等级中可供客户端展示的权益字段（白名单，不含内部配置标识）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterProfileTierView {
    pub tier_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub max_owned_rooms: u64,
    pub max_room_members: u64,
    #[serde(default)]
    pub allow_all_server_groups: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_bps: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_bps: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_period: Option<String>,
}

/// 客户端个人页。只包含账号展示资料与安全权益字段。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterProfileView {
    pub username: String,
    pub is_admin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_at: Option<String>,
    pub owned_rooms: u64,
    pub effective_max_owned_rooms: u64,
    pub room_remaining: u64,
    pub room_limit_source: String,
    pub tier: CenterProfileTierView,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier_expires_at: Option<i64>,
    #[serde(default)]
    pub server_groups: Vec<CenterServerGroupView>,
}

impl From<bin_instance::ProfileInfo> for CenterProfileView {
    fn from(value: bin_instance::ProfileInfo) -> Self {
        Self {
            username: value.username,
            is_admin: value.is_admin,
            registered_at: value.registered_at,
            owned_rooms: value.owned_rooms,
            effective_max_owned_rooms: value.effective_max_owned_rooms,
            room_remaining: value.room_remaining,
            room_limit_source: value.room_limit_source,
            tier: CenterProfileTierView {
                tier_id: value.tier.tier_id,
                name: value.tier.name,
                description: value.tier.description,
                max_owned_rooms: value.tier.max_owned_rooms,
                max_room_members: value.tier.max_room_members,
                allow_all_server_groups: value.tier.allow_all_server_groups,
                upload_bps: value.tier.upload_bps,
                download_bps: value.tier.download_bps,
                quota_bytes: value.tier.quota_bytes,
                quota_period: value.tier.quota_period,
            },
            tier_expires_at: value.tier_expires_at,
            server_groups: value.server_groups.into_iter().map(Into::into).collect(),
        }
    }
}

/// 中心组网运行态：网络名、虚拟 IP、节点与流量。
///
/// peers 在进入 DTO 前已经过 `redact::scrub_peers`：服务器节点只以
/// 「接入网关」出现，地址与主机名一律清空。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CenterNetworkView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_ipv4: Option<String>,
    #[serde(default)]
    pub peer_count: usize,
    #[serde(default)]
    pub peers: Vec<bin_state::PeerSnapshot>,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
    /// 是否成功从控制面拿到实例列表；false 时界面显示等待/未采样。
    #[serde(default)]
    pub sampled: bool,
    /// 所有房间的 peer 是否都采样成功。
    #[serde(default)]
    pub peers_sampled: bool,
    /// 所有房间的流量是否都采样成功。
    #[serde(default)]
    pub traffic_sampled: bool,
    /// 每个房间各自的运行态。服务器 peer 已在出口统一脱敏。
    #[serde(default)]
    pub rooms: Vec<CenterRoomNetworkView>,
}

/// 单个房间的运行态视图。字段与 `bin_instance::CenterRoomNetwork` 对应。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CenterRoomNetworkView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_ipv4: Option<String>,
    #[serde(default)]
    pub peer_count: usize,
    #[serde(default)]
    pub peers: Vec<bin_state::PeerSnapshot>,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
    #[serde(default)]
    pub peers_sampled: bool,
    #[serde(default)]
    pub traffic_sampled: bool,
}

impl From<bin_instance::CenterRoomNetwork> for CenterRoomNetworkView {
    fn from(r: bin_instance::CenterRoomNetwork) -> Self {
        Self {
            network_name: r.network_name,
            virtual_ipv4: r.virtual_ipv4,
            peer_count: r.peer_count,
            peers: r.peers,
            rx_bytes: r.rx_bytes,
            tx_bytes: r.tx_bytes,
            peers_sampled: r.peers_sampled,
            traffic_sampled: r.traffic_sampled,
        }
    }
}

impl From<bin_instance::CenterNetwork> for CenterNetworkView {
    fn from(n: bin_instance::CenterNetwork) -> Self {
        Self {
            network_name: n.network_name,
            virtual_ipv4: n.virtual_ipv4,
            peer_count: n.peer_count,
            peers: n.peers,
            rx_bytes: n.rx_bytes,
            tx_bytes: n.tx_bytes,
            sampled: n.sampled,
            peers_sampled: n.peers_sampled,
            traffic_sampled: n.traffic_sampled,
            rooms: n.rooms.into_iter().map(Into::into).collect(),
        }
    }
}

/// 组网延迟 / 流量历史视图。
///
/// 历史来自本机后台采样（每 30 秒一次，保留 24 小时），按登录账号隔离。
/// 房间只以实例名出现，不含任何对端或服务器地址。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CenterHistoryView {
    /// 实际查询的窗口（小时）。
    pub hours: u64,
    /// 实际选中的房间实例名；窗口内没有数据时为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    /// 窗口内出现过的房间（含只有连接事件、没有采样的），最近的排前面。
    #[serde(default)]
    pub rooms: Vec<CenterHistoryRoomView>,
    /// 选中房间的曲线，旧→新。
    #[serde(default)]
    pub points: Vec<CenterHistoryPointView>,
    /// 选中房间的连接事件，旧→新，最多 60 条。
    #[serde(default)]
    pub events: Vec<CenterHistoryEventView>,
    /// 窗口内的连接 / 中断总数。可能大于 `events.len()`。
    #[serde(default)]
    pub events_connected: usize,
    #[serde(default)]
    pub events_disconnected: usize,
    /// `events` 是否因为条数上限被截断，界面据此提示只显示了最近一段。
    #[serde(default)]
    pub events_truncated: bool,
}

/// 历史窗口内的一个房间。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterHistoryRoomView {
    pub room: String,
    pub samples: usize,
    pub last_ms: u64,
}

impl From<crate::center_history::HistoryRoom> for CenterHistoryRoomView {
    fn from(r: crate::center_history::HistoryRoom) -> Self {
        Self {
            room: r.room,
            samples: r.samples,
            last_ms: r.last_ms,
        }
    }
}

/// 一个历史采样点。`rx_bps` / `tx_bps` 为 `None` 表示这一段不可计算
/// （计数器回退或采样中断），界面应断线而不是补 0。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CenterHistoryPointView {
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,
    #[serde(default)]
    pub users: usize,
    #[serde(default)]
    pub peers_sampled: bool,
    #[serde(default)]
    pub traffic_sampled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rx_bps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_bps: Option<f64>,
}

impl From<crate::center_history::HistoryPoint> for CenterHistoryPointView {
    fn from(p: crate::center_history::HistoryPoint) -> Self {
        Self {
            at_ms: p.at_ms,
            latency_ms: p.latency_ms,
            users: p.users,
            peers_sampled: p.peers_sampled,
            traffic_sampled: p.traffic_sampled,
            rx_bps: p.rx_bps,
            tx_bps: p.tx_bps,
        }
    }
}

/// 一条连接事件。`kind` 只会是 `connected` / `disconnected`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterHistoryEventView {
    pub at_ms: u64,
    pub kind: String,
}

impl From<crate::center_history::ConnectionEvent> for CenterHistoryEventView {
    fn from(e: crate::center_history::ConnectionEvent) -> Self {
        Self {
            at_ms: e.at_ms,
            kind: e.kind.as_str().to_string(),
        }
    }
}

/// 账号安全视图：登录会话与最近登录记录。
///
/// 不含 Bearer 令牌、cookie 或 machine_id；`id` 只是服务端会话的展示标识。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CenterSecurityView {
    #[serde(default)]
    pub sessions: Vec<CenterSecuritySessionView>,
    #[serde(default)]
    pub logins: Vec<CenterSecurityLoginView>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CenterSecuritySessionView {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub last_seen: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CenterSecurityLoginView {
    #[serde(default)]
    pub ts: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub result: String,
}

impl From<bin_instance::SecurityInfo> for CenterSecurityView {
    fn from(info: bin_instance::SecurityInfo) -> Self {
        Self {
            sessions: info.sessions.into_iter().map(Into::into).collect(),
            logins: info.logins.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<bin_instance::SecuritySessionInfo> for CenterSecuritySessionView {
    fn from(s: bin_instance::SecuritySessionInfo) -> Self {
        Self {
            id: s.id,
            label: s.label,
            current: s.current,
            created_at: s.created_at,
            last_seen: s.last_seen,
        }
    }
}

impl From<bin_instance::SecurityLoginInfo> for CenterSecurityLoginView {
    fn from(l: bin_instance::SecurityLoginInfo) -> Self {
        Self {
            ts: l.ts,
            action: l.action,
            result: l.result,
        }
    }
}

/// 服务快捷入口（个人书签）。只含访问参数，不含服务器地址或密钥。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterServiceView {
    pub id: String,
    pub network_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_name: Option<String>,
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl From<bin_instance::CenterServiceInfo> for CenterServiceView {
    fn from(s: bin_instance::CenterServiceInfo) -> Self {
        Self {
            id: s.id,
            network_id: s.network_id,
            room_name: s.room_name,
            name: s.name,
            kind: s.kind,
            host: s.host,
            port: s.port,
            username: s.username,
            note: s.note,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

/// 新增 / 修改服务快捷入口的输入。字段由前端表单填写，后端再次校验。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CenterServiceInput {
    pub network_id: String,
    pub name: String,
    pub kind: String,
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub note: String,
}

impl CenterServiceInput {
    pub fn into_draft(self) -> bin_instance::ServiceDraft {
        bin_instance::ServiceDraft {
            network_id: self.network_id,
            name: self.name,
            kind: self.kind,
            host: self.host,
            port: self.port,
            username: self.username,
            note: self.note,
        }
    }
}

/// 房间成员视图（官方成员 + 好友共享合并后的展示字段）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CenterRoomMemberView {
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_ipv4: Option<String>,
    /// 房主设置的固定虚拟 IP；缺省表示自动分配。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_ipv4: Option<String>,
    #[serde(default)]
    pub online: bool,
    /// `device` / `invite` / `friend`。
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub is_self: bool,
    #[serde(default)]
    pub removable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friend_user_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friend_username: Option<String>,
    /// 共享记录的稳定标识，房主用它通过 / 拒绝加入申请。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_state: Option<String>,
    /// 好友共享的访问级别：`connect` / `view`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_access: Option<String>,
    /// 配置下发失败，可在成员面板重试。
    #[serde(default)]
    pub sync_failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// 房主可维护备注与固定虚拟 IP。
    #[serde(default)]
    pub editable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CenterRoomMembersView {
    #[serde(default)]
    pub can_manage: bool,
    #[serde(default)]
    pub members: Vec<CenterRoomMemberView>,
}

impl From<bin_instance::RoomMembersInfo> for CenterRoomMembersView {
    fn from(v: bin_instance::RoomMembersInfo) -> Self {
        Self {
            can_manage: v.can_manage,
            members: v
                .members
                .into_iter()
                .map(|m| CenterRoomMemberView {
                    key: m.key,
                    name: m.name,
                    virtual_ipv4: m.virtual_ipv4,
                    fixed_ipv4: m.fixed_ipv4,
                    online: m.online,
                    kind: m.kind,
                    is_self: m.is_self,
                    removable: m.removable,
                    friend_user_id: m.friend_user_id,
                    friend_username: m.friend_username,
                    share_id: m.share_id,
                    share_state: m.share_state,
                    share_access: m.share_access,
                    sync_failed: m.sync_failed,
                    os: m.os,
                    version: m.version,
                    last_seen: m.last_seen,
                    note: m.note,
                    editable: m.editable,
                })
                .collect(),
        }
    }
}

/// 中心房间视图（展示字段）。
///
/// 中心从不下发对等入口、网络密钥或服务器地址：这里没有可泄露的字段，
/// 客户端只需要知道房间名、模式、成员数与「本机是否已加入」。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterRoomView {
    pub network_id: String,
    pub display_name: String,
    pub network_name: String,
    pub networking_method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_cidr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_ipv4: Option<String>,
    #[serde(default)]
    pub member_count: usize,
    #[serde(default)]
    pub online_member_count: usize,
    pub joined: bool,
    /// 好友共享给我的房间。
    #[serde(default)]
    pub shared: bool,
    /// 通过邀请码加入的房间。
    #[serde(default)]
    pub invited: bool,
    /// 当前账号是否房主；旧中心缺省。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_owner: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_state: Option<String>,
    /// 好友共享的访问级别：`connect` / `view`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_access: Option<String>,
    /// 我的房间已共享给多少位好友。
    #[serde(default)]
    pub friend_share_count: usize,
    #[serde(default)]
    pub friend_share_online_count: usize,
    /// 等待房主确认的加入申请数量。
    #[serde(default)]
    pub pending_request_count: usize,
    /// 配置下发失败、等待重试的共享设备数。
    #[serde(default)]
    pub sync_failed_count: usize,
    /// 动态绑定的服务器组（仅展示字段）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_group: Option<CenterRoomServerGroup>,
}

/// 房间绑定的服务器组展示信息（不含任何节点端点）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterRoomServerGroup {
    pub group_id: String,
    pub name: String,
    pub enabled_node_count: usize,
    pub available: bool,
}

/// 客户端可选择的服务器组（只含展示字段）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterServerGroupView {
    pub group_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub enabled_node_count: usize,
    pub available: bool,
}

impl From<bin_instance::ServerGroupInfo> for CenterServerGroupView {
    fn from(g: bin_instance::ServerGroupInfo) -> Self {
        Self {
            group_id: g.group_id,
            name: g.name,
            description: g.description,
            enabled_node_count: g.enabled_node_count,
            available: g.available,
        }
    }
}

impl From<bin_instance::RoomServerGroupInfo> for CenterRoomServerGroup {
    fn from(g: bin_instance::RoomServerGroupInfo) -> Self {
        Self {
            group_id: g.group_id,
            name: g.name,
            enabled_node_count: g.enabled_node_count,
            available: g.available,
        }
    }
}

impl From<bin_instance::RoomInfo> for CenterRoomView {
    fn from(r: bin_instance::RoomInfo) -> Self {
        Self {
            network_id: r.network_id,
            display_name: r.display_name,
            network_name: r.network_name,
            networking_method: r.networking_method,
            virtual_cidr: r.virtual_cidr,
            virtual_ipv4: r.virtual_ipv4,
            member_count: r.member_count,
            online_member_count: r.online_member_count,
            joined: r.joined,
            shared: r.shared,
            invited: r.invited,
            is_owner: r.is_owner,
            owner_username: r.owner_username,
            share_state: r.share_state,
            share_access: r.share_access,
            friend_share_count: r.friend_share_count,
            friend_share_online_count: r.friend_share_online_count,
            pending_request_count: r.pending_request_count,
            sync_failed_count: r.sync_failed_count,
            server_group: r.server_group.map(Into::into),
        }
    }
}

/// 轮换房间密钥的结果。新密钥不出现在返回值里。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterRotateSecretView {
    #[serde(default)]
    pub reconnect_required: bool,
    #[serde(default)]
    pub shares_synced: usize,
    #[serde(default)]
    pub share_errors: usize,
}

/// 房主重试同步的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterShareResyncView {
    #[serde(default)]
    pub synced: usize,
    #[serde(default)]
    pub sync_errors: usize,
}

impl From<bin_instance::ShareResyncOutcome> for CenterShareResyncView {
    fn from(o: bin_instance::ShareResyncOutcome) -> Self {
        Self {
            synced: o.synced,
            sync_errors: o.sync_errors,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterRoomMemberUpdateView {
    #[serde(default)]
    pub sync_errors: usize,
}

impl From<bin_instance::RoomMemberUpdateOutcome> for CenterRoomMemberUpdateView {
    fn from(o: bin_instance::RoomMemberUpdateOutcome) -> Self {
        Self {
            sync_errors: o.sync_errors,
        }
    }
}

impl From<bin_instance::RotateSecretOutcome> for CenterRotateSecretView {
    fn from(o: bin_instance::RotateSecretOutcome) -> Self {
        Self {
            reconnect_required: o.reconnect_required,
            shares_synced: o.shares_synced,
            share_errors: o.share_errors,
        }
    }
}

/// 房间邀请码视图。列表里不含明文邀请码。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterRoomInviteView {
    pub invite_id: String,
    pub network_id: String,
    #[serde(default)]
    pub max_uses: i64,
    #[serde(default)]
    pub used_count: i64,
    #[serde(default)]
    pub expires_at: i64,
    #[serde(default)]
    pub revoked: bool,
    /// 加入需要房主确认。
    #[serde(default)]
    pub requires_approval: bool,
    #[serde(default)]
    pub created_at: i64,
}

impl From<bin_instance::RoomInviteInfo> for CenterRoomInviteView {
    fn from(v: bin_instance::RoomInviteInfo) -> Self {
        Self {
            invite_id: v.invite_id,
            network_id: v.network_id,
            max_uses: v.max_uses,
            used_count: v.used_count,
            expires_at: v.expires_at,
            revoked: v.revoked,
            requires_approval: v.requires_approval,
            created_at: v.created_at,
        }
    }
}

/// 新建邀请码的结果：`code` 是唯一一次出现的明文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterCreatedRoomInviteView {
    pub invite: CenterRoomInviteView,
    pub code: String,
}

impl From<bin_instance::CreatedRoomInvite> for CenterCreatedRoomInviteView {
    fn from(v: bin_instance::CreatedRoomInvite) -> Self {
        Self {
            invite: v.invite.into(),
            code: v.code,
        }
    }
}

/// 邀请码使用记录视图。房主可见，不含机器标识等内部字段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterRoomInviteUseView {
    pub username: String,
    pub device_name: String,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub share_state: Option<String>,
}

impl From<bin_instance::InviteUseInfo> for CenterRoomInviteUseView {
    fn from(v: bin_instance::InviteUseInfo) -> Self {
        Self {
            username: v.username,
            device_name: v.device_name,
            status: v.status,
            created_at: v.created_at,
            updated_at: v.updated_at,
            share_state: v.share_state,
        }
    }
}

/// 通知中心条目。`target_page` / `target_id` 用于点击后跳转。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationView {
    pub id: u64,
    pub at_ms: u64,
    pub level: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(default)]
    pub read: bool,
}

impl From<crate::notifications::NotificationEntry> for NotificationView {
    fn from(entry: crate::notifications::NotificationEntry) -> Self {
        Self {
            id: entry.id,
            at_ms: entry.at_ms,
            level: entry.level,
            kind: entry.kind,
            title: entry.title,
            body: entry.body,
            target_page: entry.target_page,
            target_id: entry.target_id,
            read: entry.read,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationsView {
    #[serde(default)]
    pub unread: usize,
    #[serde(default)]
    pub total: usize,
    /// 新→旧。
    #[serde(default)]
    pub items: Vec<NotificationView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationSummaryView {
    #[serde(default)]
    pub unread: usize,
    #[serde(default)]
    pub total: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearNotificationsView {
    #[serde(default)]
    pub removed: usize,
    #[serde(default)]
    pub unread: usize,
    #[serde(default)]
    pub total: usize,
}

/// 设备参与的房间（展示字段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterDeviceRoomView {
    pub network_id: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_ipv4: Option<String>,
    /// `member` / `shared`
    #[serde(default)]
    pub kind: String,
}

impl From<bin_instance::DeviceRoomInfo> for CenterDeviceRoomView {
    fn from(v: bin_instance::DeviceRoomInfo) -> Self {
        Self {
            network_id: v.network_id,
            display_name: v.display_name,
            virtual_ipv4: v.virtual_ipv4,
            kind: v.kind,
        }
    }
}

/// 「我的设备」条目。`key` 是 machine_id，只给 React key / 重命名请求用，
/// 界面不展示。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterDeviceView {
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub is_self: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_time: Option<String>,
    #[serde(default)]
    pub rooms: Vec<CenterDeviceRoomView>,
}

/// 已封禁设备视图。`key` 只用于解除封禁，界面不展示。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterBlockedDeviceView {
    pub key: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub blocked_time: String,
    #[serde(default)]
    pub attempt_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt_time: Option<String>,
}

impl From<bin_instance::BlockedDeviceInfo> for CenterBlockedDeviceView {
    fn from(v: bin_instance::BlockedDeviceInfo) -> Self {
        Self {
            key: v.key,
            hostname: v.hostname,
            blocked_time: v.blocked_time,
            attempt_count: v.attempt_count,
            last_attempt_time: v.last_attempt_time,
        }
    }
}

impl From<bin_instance::CenterDeviceInfo> for CenterDeviceView {
    fn from(v: bin_instance::CenterDeviceInfo) -> Self {
        let name = v
            .name
            .trim()
            .to_string();
        Self {
            key: v.machine_id,
            name: if name.is_empty() {
                "未命名设备".to_string()
            } else {
                name
            },
            alias: v.alias,
            hostname: v.hostname,
            os: v.os,
            version: v.version,
            online: v.online,
            is_self: v.is_self,
            last_seen_time: v.last_seen_time,
            rooms: v.rooms.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterFriendSharedRoomView {
    pub network_id: String,
    pub display_name: String,
    pub state: String,
    /// `connect`（可加入）/ `view`（只读）。
    #[serde(default)]
    pub access: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterFriendView {
    pub user_id: i64,
    pub username: String,
    pub online: bool,
    pub device_count: usize,
    pub shared_rooms: Vec<CenterFriendSharedRoomView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterFriendRequestView {
    pub request_id: i64,
    pub user_id: i64,
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterFriendsView {
    #[serde(default)]
    pub friends: Vec<CenterFriendView>,
    #[serde(default)]
    pub incoming: Vec<CenterFriendRequestView>,
    #[serde(default)]
    pub outgoing: Vec<CenterFriendRequestView>,
}

impl From<bin_instance::FriendsInfo> for CenterFriendsView {
    fn from(v: bin_instance::FriendsInfo) -> Self {
        Self {
            friends: v
                .friends
                .into_iter()
                .map(|f| CenterFriendView {
                    user_id: f.user_id,
                    username: f.username,
                    online: f.online,
                    device_count: f.device_count,
                    shared_rooms: f
                        .shared_rooms
                        .into_iter()
                        .map(|r| CenterFriendSharedRoomView {
                            network_id: r.network_id,
                            display_name: r.display_name,
                            state: r.state,
                            access: r.access,
                        })
                        .collect(),
                })
                .collect(),
            incoming: v
                .incoming
                .into_iter()
                .map(|r| CenterFriendRequestView {
                    request_id: r.request_id,
                    user_id: r.user_id,
                    username: r.username,
                    message: r.message,
                    created_at: r.created_at,
                })
                .collect(),
            outgoing: v
                .outgoing
                .into_iter()
                .map(|r| CenterFriendRequestView {
                    request_id: r.request_id,
                    user_id: r.user_id,
                    username: r.username,
                    message: r.message,
                    created_at: r.created_at,
                })
                .collect(),
        }
    }
}

/// 中心注册 / 登录入参。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CenterAuthInput {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub remember_login: bool,
}

/// 设置页读到的全局开关。
///
/// 只放**真的会改变行为**的字段：theme / locale 还没有对应的界面能力，
/// 放进来只会让设置页出现两个点了没反应的开关。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsView {
    pub auto_start: bool,
    pub resume_on_launch: bool,
    /// 进入可连接房间后断线自动重连；启动、登录与打开设置页不会自动连接。
    pub auto_connect: bool,
    pub log_retain_days: u32,
    pub base_dir: String,
    pub app_version: String,
    pub platform: String,
    pub default_kernel_version: String,
}

/// 修改设置。字段缺省 = 不改，避免前端每次都要回传整张表。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsInput {
    #[serde(default)]
    pub auto_start: Option<bool>,
    #[serde(default)]
    pub resume_on_launch: Option<bool>,
    #[serde(default)]
    pub auto_connect: Option<bool>,
    #[serde(default)]
    pub log_retain_days: Option<u32>,
}

/// ACL 规则（本机 Windows 防火墙代偿）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclRuleView {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub action: bin_config::AclAction,
    pub direction: bin_config::AclDirection,
    pub protocol: bin_config::AclProtocol,
    #[serde(default)]
    pub local_port: Option<u16>,
    pub remote_cidr: String,
    #[serde(default)]
    pub note: String,
    /// `tcp/8080` / `udp/*` / `any`，列表展示用。
    pub port_label: String,
    pub created_at: String,
    pub updated_at: String,
}

/// 新增 / 更新 ACL 规则。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertAclRuleInput {
    pub name: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub action: bin_config::AclAction,
    pub direction: bin_config::AclDirection,
    pub protocol: bin_config::AclProtocol,
    #[serde(default)]
    pub local_port: Option<u16>,
    pub remote_cidr: String,
    #[serde(default)]
    pub note: String,
}

fn default_enabled() -> bool {
    true
}

/// 应用结果：实际写入条数 + 本次执行的脚本（透明展示，便于排查）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyAclView {
    pub applied: usize,
    pub script: String,
}

/// 本地成员簿里的一位成员。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberView {
    pub id: String,
    pub name: String,
    pub role: bin_config::MemberRole,
    #[serde(default)]
    pub instance_id: Option<String>,
    /// 绑定实例的现名；未绑定或实例已删为空串。
    #[serde(default)]
    pub instance_name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub last_invited_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 新增 / 更新成员。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertMemberInput {
    pub name: String,
    pub role: bin_config::MemberRole,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

/// 邀请结果：链接 + 刷新后的整张成员表（最近邀请时间已更新）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberInviteView {
    pub link: String,
    pub includes_secret: bool,
    pub members: Vec<MemberView>,
}

/// 诊断包导出结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsView {
    pub path: String,
    pub files: usize,
    pub bytes: u64,
}

/// 一条服务：虚拟网内某个可访问端点的书签。
///
/// `instance_name` / `instance_running` 是**连接信息**而不是档案本体：
/// 实例改名或删除时服务档案不动，列表按 id 现查，查不到就显示「实例已删除」。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceView {
    pub id: String,
    pub name: String,
    pub kind: bin_config::ServiceKind,
    pub instance_id: String,
    pub instance_name: String,
    pub instance_running: bool,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub note: String,
    /// 展示用 `host:port`（custom 且端口 0 时只有 host）。
    pub address: String,
    pub created_at: String,
    pub updated_at: String,
}

/// 新增服务。`port = 0` 只对 custom 合法。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddServiceInput {
    pub name: String,
    pub kind: bin_config::ServiceKind,
    pub instance_id: String,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub note: String,
}

/// 全量更新服务（字段全带，避免「只想改端口」时漏字段）。
pub type UpdateServiceInput = AddServiceInput;

/// 一条分享链接。链接本身由后端拼（含密钥时要读平台凭据），前端只展示。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareLinkView {
    pub link: String,
    /// 链接里是否真的带了密钥。前端据此显示「对方不用再问密钥」的提示。
    pub includes_secret: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_view_never_carries_secret_material() {
        let st = InstanceStatus::new("i1", "2.6.4", "t0");
        let view = InstanceView {
            id: "i1".into(),
            name: "home".into(),
            kind: InstanceKind::Tun,
            kernel_version: "2.6.4".into(),
            network_name: "home".into(),
            ipv4: Some("10.126.126.10".into()),
            socks5_port: None,
            dhcp: false,
            hostname: "bintier-home".into(),
            listeners: ListenersSection::default(),
            peers: vec![PeerEntry {
                uri: "tcp://public.easytier.cn:11010".into(),
            }],
            proxy_networks: Vec::new(),
            advanced: Default::default(),
            last_event_at_ms: None,
            status: st,
            state_label: "已创建".into(),
            health: Health::Down,
            health_label: "未运行".into(),
            has_secret: true,
            running: None,
            dir: "C:/x".into(),
            subnet_conflicts_with: Vec::new(),
        };
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("secret_ref"));
        assert!(!json.contains("dpapi:"));
        assert!(json.contains("\"has_secret\":true"));
    }

    #[test]
    fn history_event_view_carries_only_time_and_kind() {
        use crate::center_history::{ConnectionEvent, ConnectionEventKind};
        let event = ConnectionEvent {
            at_ms: 1_700_000_000_000,
            account: "alice".into(),
            room: "room-a".into(),
            kind: ConnectionEventKind::Disconnected,
        };
        let json = serde_json::to_value(CenterHistoryEventView::from(event)).unwrap();
        assert_eq!(json["at_ms"], 1_700_000_000_000u64);
        assert_eq!(json["kind"], "disconnected");
        // 账号与房间只用于本地存储，不进 IPC 响应。
        assert!(json.get("account").is_none());
        assert!(json.get("room").is_none());
    }

    #[test]
    fn create_input_defaults_are_permissive() {
        let raw = r#"{ "name": "a", "secret": "s" }"#;
        let input: CreateInstanceInput = serde_json::from_str(raw).unwrap();
        assert_eq!(input.name, "a");
        assert!(input.kind.is_none());
        assert!(input.peers.is_empty());
        assert!(!input.dhcp);
    }

    #[test]
    fn update_input_accepts_partial_payload() {
        let raw = r#"{ "name": "renamed" }"#;
        let input: UpdateInstanceInput = serde_json::from_str(raw).unwrap();
        assert_eq!(input.name.as_deref(), Some("renamed"));
        assert!(input.ipv4.is_none());
        assert!(input.peers.is_none());
    }

    #[test]
    fn empty_string_is_distinguishable_from_missing() {
        let input: UpdateInstanceInput = serde_json::from_str(r#"{ "ipv4": "" }"#).unwrap();
        assert_eq!(input.ipv4.as_deref(), Some(""), "empty means clear");
    }

    #[test]
    fn input_dtos_take_camel_case_keys() {
        // 入参由前端手写，键名跟 JS 习惯；返回值才沿用 Rust 的 snake_case。
        let input: CreateInstanceInput = serde_json::from_str(
            r#"{ "name": "a", "secret": "s", "networkName": "net", "kernelVersion": "2.6.4",
                 "proxyNetworks": ["192.168.1.0/24"] }"#,
        )
        .unwrap();
        assert_eq!(input.network_name.as_deref(), Some("net"));
        assert_eq!(input.kernel_version.as_deref(), Some("2.6.4"));
        assert_eq!(input.proxy_networks.len(), 1);

        let patch: UpdateInstanceInput =
            serde_json::from_str(r#"{ "networkName": "n", "kernelVersion": "2.6.4" }"#).unwrap();
        assert_eq!(patch.network_name.as_deref(), Some("n"));
        assert_eq!(patch.kernel_version.as_deref(), Some("2.6.4"));

        let imp: ImportKernelInput =
            serde_json::from_str(r#"{ "version": "2.6.4", "corePath": "c", "cliPath": "l" }"#)
                .unwrap();
        assert_eq!(imp.core_path, "c");
        assert_eq!(imp.cli_path, "l");
    }

    #[test]
    fn metrics_view_roundtrip() {
        let v = MetricsView {
            id: "i1".into(),
            capacity: 300,
            samples: vec![MetricsTick {
                at_ms: 1,
                tx_bytes: 2,
                rx_bytes: 3,
                latency_ms: None,
            }],
            rate: Rate {
                tx_bps: 10,
                rx_bps: 20,
            },
            avg_latency_ms: Some(12.5),
            traffic_source: bin_instance::TrafficSource::Stats,
        };
        let s = serde_json::to_string(&v).unwrap();
        let back: MetricsView = serde_json::from_str(&s).unwrap();
        assert_eq!(back, v);
    }

    #[test]
    fn preflight_ok_matches_empty_issues() {
        let empty = PreflightReport {
            id: "i1".into(),
            ok: true,
            issues: Vec::new(),
        };
        assert!(empty.issues.is_empty() && empty.ok);
    }
}
