// 与 `crates/bin-ipc/src/dto.rs` 一一对应的前端类型。
//
// 契约要点：
// - **返回值**是 snake_case（Rust 序列化的原样），不要在这里改成 camelCase，
//   否则每次后端加字段都要同步改两遍；
// - **入参**是 camelCase（后端 `#[serde(rename_all = "camelCase")]`）；
// - 密钥永不出现在任何 DTO 里，只有 `has_secret: boolean`。

export type InstanceKind = 'tun' | 'relay' | 'proxy';

export type InstanceState =
  | 'created'
  | 'starting'
  | 'running'
  | 'stopping'
  | 'stopped'
  | 'faulted';

export type Health = 'healthy' | 'degraded' | 'down';

/** 字节数来源。非 `stats` 时曲线是估算值，UI 必须标注。 */
export type TrafficSource = 'stats' | 'peer_fallback' | 'none';

export interface ListenersSection {
  tcp: number;
  udp: number;
  wg: number;
  ws: boolean;
}

export interface PeerEntry {
  uri: string;
}

export interface ProxyNetwork {
  cidr: string;
}

export interface InstanceStatus {
  id: string;
  kernel_version: string;
  state: InstanceState;
  rpc_unreachable: boolean;
  fault?: FaultCodeName;
  pid?: number;
  rpc_port: number;
  since: string;
  restart_count: number;
}

/** 与 Rust `FaultCode` 的 snake_case 变体名一致。 */
export type FaultCodeName =
  | 'kernel_missing'
  | 'kernel_not_executable'
  | 'kernel_probe_failed'
  | 'kernel_checksum_mismatch'
  | 'kernel_unsupported'
  | 'kernel_download_failed'
  | 'launch_failed'
  | 'port_conflict'
  | 'crash_loop'
  | 'subnet_conflict'
  | 'config_invalid'
  | 'secret_unavailable'
  | 'rpc_unreachable'
  | 'permission_required'
  | 'tun_driver_missing'
  | 'tun_name_in_use';

export interface RunningView {
  pid: number;
  rpc_port: number;
  log_path: string;
  job_attached: boolean;
}

/** EasyTier `[flags]` 高级开关（对齐 BinEasyTier）。字段名 snake_case。 */
export interface AdvancedFlags {
  latency_first: boolean;
  private_mode: boolean;
  enable_encryption: boolean;
  encryption_algorithm: string;
  enable_kcp_proxy: boolean;
  disable_kcp_input: boolean;
  enable_quic_proxy: boolean;
  disable_quic_input: boolean;
  disable_relay_kcp: boolean;
  disable_relay_quic: boolean;
  enable_relay_foreign_network_kcp: boolean;
  enable_relay_foreign_network_quic: boolean;
  default_protocol: string;
  p2p_only: boolean;
  disable_p2p: boolean;
  need_p2p: boolean;
  lazy_p2p: boolean;
  disable_udp_hole_punching: boolean;
  disable_tcp_hole_punching: boolean;
  disable_upnp: boolean;
  disable_sym_hole_punching: boolean;
  relay_all_peer_rpc: boolean;
  bind_device: boolean;
  multi_thread: boolean;
  use_smoltcp: boolean;
  no_tun: boolean;
  enable_ipv6: boolean;
  mtu: number;
  dev_name: string;
  enable_exit_node: boolean;
  proxy_forward_by_system: boolean;
  accept_dns: boolean;
  enable_foreign_network_whitelist: boolean;
  foreign_network_whitelist: string;
  secure_mode_enabled: boolean;
  local_private_key: string;
}

export function defaultAdvanced(): AdvancedFlags {
  return {
    latency_first: false,
    private_mode: true,
    enable_encryption: true,
    encryption_algorithm: 'aes-gcm',
    enable_kcp_proxy: false,
    disable_kcp_input: false,
    enable_quic_proxy: false,
    disable_quic_input: false,
    disable_relay_kcp: false,
    disable_relay_quic: false,
    enable_relay_foreign_network_kcp: false,
    enable_relay_foreign_network_quic: false,
    default_protocol: 'tcp',
    p2p_only: false,
    disable_p2p: false,
    need_p2p: false,
    lazy_p2p: false,
    disable_udp_hole_punching: false,
    disable_tcp_hole_punching: false,
    disable_upnp: false,
    disable_sym_hole_punching: false,
    relay_all_peer_rpc: false,
    bind_device: true,
    multi_thread: true,
    use_smoltcp: false,
    no_tun: false,
    enable_ipv6: true,
    mtu: 1380,
    dev_name: '',
    enable_exit_node: false,
    proxy_forward_by_system: false,
    accept_dns: false,
    enable_foreign_network_whitelist: false,
    foreign_network_whitelist: '',
    secure_mode_enabled: false,
    local_private_key: '',
  };
}

export interface InstanceView {
  id: string;
  name: string;
  kind: InstanceKind;
  kernel_version: string;
  network_name: string;
  ipv4?: string;
  dhcp: boolean;
  hostname: string;
  listeners: ListenersSection;
  peers: PeerEntry[];
  proxy_networks: ProxyNetwork[];
  /** `kind = proxy` 的本机 SOCKS5 端口；其他模式缺省。 */
  socks5_port?: number;
  advanced?: AdvancedFlags;
  status: InstanceStatus;
  /** 落盘事件流里该实例最后一条事件的时间（毫秒）；`list_instances` 才会填。 */
  last_event_at_ms?: number;
  state_label: string;
  health: Health;
  health_label: string;
  has_secret: boolean;
  running?: RunningView;
  dir: string;
  subnet_conflicts_with?: string[];
}

export type RouteCostKind = 'local' | 'p2p' | 'relay' | 'unknown';

/**
 * Rust 是 `enum RouteCost { Local, P2p, Relay, Unknown(String) }`（外部标签 + lowercase）。
 * 单元变体序列化成**字符串**，带数据的变体才是对象 —— 这里必须写对，
 * 写成 `{local: null}` 会让每一行都判成 unknown。
 */
export type RouteCost = 'local' | 'p2p' | 'relay' | { unknown: string };

/** 节点角色：拓扑上区分自己 / 其他用户 / 服务器。 */
export type PeerRole = 'self_node' | 'user' | 'server';

export interface PeerSnapshot {
  key: string;
  hostname?: string;
  ipv4?: string;
  cost: RouteCost;
  latency_ms?: number;
  tunnel_proto?: string;
  role?: PeerRole;
}

export interface TopologyDiff {
  upserts: PeerSnapshot[];
  removed: string[];
  online: number;
  p2p: number;
  relay: number;
  unknown: number;
}

export interface TopologyView {
  id: string;
  diff: TopologyDiff;
  peers: PeerSnapshot[];
}

export interface MetricsTick {
  at_ms: number;
  tx_bytes: number;
  rx_bytes: number;
  latency_ms?: number;
}

export interface Rate {
  tx_bps: number;
  rx_bps: number;
}

export interface MetricsSample {
  id: string;
  tick: MetricsTick;
  rate: Rate;
  avg_latency_ms?: number;
  traffic_source: TrafficSource;
}

export interface MetricsView {
  id: string;
  capacity: number;
  samples: MetricsTick[];
  rate: Rate;
  avg_latency_ms?: number;
  traffic_source?: TrafficSource;
}

/**
 * 详情页一次拿全的聚合视图。
 *
 * 后端用同一次采样同时产出 metrics 与 topology，node 读不到时为 null。
 */
export interface InstanceDetailView {
  metrics: MetricsView;
  topology: TopologyView;
  node: NodeInfo | null;
}

/** 与 Rust `NatType` 一致：单元变体是字符串，`Other(String)` 是 `{ other: "..." }`。 */
export type NatType =
  | 'unknown'
  | 'open_internet'
  | 'no_pat'
  | 'full_cone'
  | 'restricted'
  | 'port_restricted'
  | 'symmetric'
  | 'sym_udp_firewall'
  | 'symmetric_easy_inc'
  | 'symmetric_easy_dec'
  | { other: string };

export interface NodeInfo {
  hostname?: string;
  ipv4?: string;
  ipv4_cidr?: string;
  peer_id?: string;
  version?: string;
  nat_type: NatType;
  public_ip?: string;
  inst_id?: string;
  listeners: string[];
  proxy_cidrs: string[];
}

export interface RouteInfo {
  ipv4?: string;
  hostname?: string;
  proxy_cidrs: string[];
  next_hop_ipv4?: string;
  next_hop_hostname?: string;
  cost: RouteCost;
  path_len: number;
  next_hop_latency_ms?: number;
  path_latency_ms?: number;
}

export interface LogTail {
  path: string;
  lines: string[];
  truncated: boolean;
}

export interface SystemView {
  app_version: string;
  platform: string;
  base_dir: string;
  elevated: boolean;
  secret_strength: string;
  default_kernel_version: string;
  recommended_kernel_version?: string;
  kernel_download_enabled: boolean;
  instance_count: number;
  running_count: number;
}

/**
 * 中心会话状态。
 *
 * 刻意没有「中心服务器地址」字段：地址在编译期固定，展示层不可见。
 */
export interface CenterState {
  logged_in: boolean;
  username?: string;
  machine_id: string;
  kernel_version: string;
  running: boolean;
  pid?: number;
  rpc_port: number;
  state_label: string;
  health_label: string;
  /** 上次组网因 TUN 内核未能启动中断（未授权或虚拟网卡异常）。 */
  needs_admin: boolean;
  /** 会话令牌是否保存在系统密钥存储中，供下次启动校验后自动登录。 */
  remember_login?: boolean;
}

/** 用户等级在客户端个人页展示的权益摘要。 */
export interface CenterProfileTierState {
  tier_id: string;
  name: string;
  description: string;
  max_owned_rooms: number;
  max_room_members: number;
  allow_all_server_groups: boolean;
  upload_bps?: number | null;
  download_bps?: number | null;
  quota_bytes?: number | null;
  quota_period?: 'daily' | 'monthly' | string | null;
}

/** 当前账号的个人资料与权益，不含配置入口、令牌或设备标识。 */
export interface CenterProfileState {
  username: string;
  is_admin: boolean;
  registered_at?: string | null;
  owned_rooms: number;
  effective_max_owned_rooms: number;
  room_remaining: number;
  room_limit_source: 'tier' | 'user' | string;
  tier: CenterProfileTierState;
  tier_expires_at?: number | null;
  server_groups: CenterServerGroupState[];
}

/** 轮换房间密钥的结果；新密钥不会出现在返回值里。 */
export interface CenterRotateSecretState {
  reconnect_required: boolean;
  shares_synced: number;
  share_errors: number;
}

/** 房主重试同步的结果。 */
export interface CenterShareResyncState {
  synced: number;
  sync_errors: number;
}

/** 一个登录会话（不含令牌）。`id` 只用于下线操作。 */
export interface CenterSecuritySessionState {
  id: string;
  label: string;
  current: boolean;
  created_at: number;
  last_seen: number;
}

/** 一条登录 / 注册记录。 */
export interface CenterSecurityLoginState {
  ts: string;
  action: string;
  result: string;
}

/** 账号安全快照：登录会话与最近登录记录。 */
export interface CenterSecurityState {
  sessions: CenterSecuritySessionState[];
  logins: CenterSecurityLoginState[];
}

/** 中心组网运行态：网络名、虚拟 IP、远端节点与流量。 */
export interface CenterNetworkState {
  network_name?: string;
  virtual_ipv4?: string;
  peer_count: number;
  peers: PeerSnapshot[];
  rx_bytes: number;
  tx_bytes: number;
  /** 是否成功从控制面拿到实例列表；false 时界面显示等待 / 未采样。 */
  sampled: boolean;
  /** 所有房间的 peer 是否都采样成功。 */
  peers_sampled: boolean;
  /** 所有房间的流量是否都采样成功。 */
  traffic_sampled: boolean;
  /** 每个房间各自的运行态。 */
  rooms: CenterRoomNetworkState[];
}

/** 单个房间（EasyTier 网络实例）的运行态。 */
export interface CenterRoomNetworkState {
  /** 实例名，即房间的网络标识；界面用它把运行态映射回房间卡片。 */
  network_name?: string;
  virtual_ipv4?: string;
  peer_count: number;
  peers: PeerSnapshot[];
  rx_bytes: number;
  tx_bytes: number;
  /** 本次是否采到了 peer 列表；false 时设备数显示「—」而不是 0。 */
  peers_sampled: boolean;
  /** 本次是否采到了 stats；false 时流量显示「未采样」而不是 0。 */
  traffic_sampled: boolean;
}

/** 一个历史采样点（本机每 30 秒记录一次，保留 24 小时）。 */
export interface CenterHistoryPointState {
  at_ms: number;
  latency_ms?: number;
  /** 用户设备数（不含本机与接入网关）。 */
  users: number;
  peers_sampled: boolean;
  traffic_sampled: boolean;
  /** 差分后的收发速率；缺失表示计数器回退或采样中断。 */
  rx_bps?: number;
  tx_bps?: number;
}

/** 历史窗口内出现过的房间。 */
export interface CenterHistoryRoomState {
  /** 房间实例名，对应 `CenterRoomState.network_name`。 */
  room: string;
  samples: number;
  last_ms: number;
}

/** 一条连接事件：本机连上 / 断开某个房间。 */
export interface CenterHistoryEventState {
  at_ms: number;
  /** `connected` / `disconnected`。 */
  kind: 'connected' | 'disconnected';
}

/** 房间延迟 / 流量历史。 */
export interface CenterHistoryState {
  hours: number;
  /** 实际选中的房间实例名；窗口内没有数据时缺失。 */
  room?: string;
  rooms: CenterHistoryRoomState[];
  points: CenterHistoryPointState[];
  /** 选中房间的连接事件，旧→新，最多 60 条。 */
  events: CenterHistoryEventState[];
  /** 窗口内的连接 / 中断总数；可能大于 `events.length`。 */
  events_connected: number;
  events_disconnected: number;
  /** `events` 是否因为上限被截断。 */
  events_truncated: boolean;
}

/** 房间成员（官方成员 + 好友共享合并后的展示字段）。 */
export interface CenterRoomMemberState {
  key: string;
  name: string;
  virtual_ipv4?: string | null;
  /** 房主设置的固定虚拟 IP；为空表示自动分配。 */
  fixed_ipv4?: string | null;
  online: boolean;
  /** `device` / `invite`（邀请码入网）/ `friend`（好友共享）/ `request`（待确认申请）。 */
  kind: 'device' | 'invite' | 'friend' | 'request' | string;
  /** 是不是当前这台设备。 */
  is_self?: boolean;
  /** 房主可以撤销的好友共享成员。 */
  removable: boolean;
  friend_user_id?: number | null;
  friend_username?: string | null;
  /** 共享记录标识，房主用它通过 / 拒绝申请。 */
  share_id?: string | null;
  share_state?: string | null;
  /** 好友共享的访问级别：`connect` / `view`。 */
  share_access?: string | null;
  /** 配置下发失败，可在成员面板重试。 */
  sync_failed?: boolean;
  /** 设备系统类型（房主可见）。 */
  os?: string | null;
  /** EasyTier / 客户端版本（房主可见）。 */
  version?: string | null;
  /** 最后在线时间（房主可见）。 */
  last_seen?: string | null;
  /** 房主维护的房间内备注（仅房主可见）。 */
  note?: string | null;
  /** 当前成员是否允许房主编辑固定 IP 与备注。 */
  editable?: boolean;
}

export interface CenterRoomMembersState {
  can_manage: boolean;
  members: CenterRoomMemberState[];
}

export interface CenterRoomMemberUpdateState {
  sync_errors: number;
}

/** 中心房间（展示字段）。中心不下发对等入口与网络密钥。 */
export interface CenterRoomState {
  network_id: string;
  display_name: string;
  network_name: string;
  networking_method: string;
  virtual_cidr?: string | null;
  /** 好友共享房间分配给我的虚拟 IP（普通房间为空）。 */
  virtual_ipv4?: string | null;
  member_count: number;
  online_member_count: number;
  /** 本机是否已加入该房间。 */
  joined: boolean;
  /** 好友共享给我的房间。 */
  shared?: boolean;
  /** 通过邀请码加入的房间。 */
  invited?: boolean;
  /** 当前账号是否房主；旧中心可能缺省。 */
  is_owner?: boolean;
  owner_username?: string | null;
  share_state?: string | null;
  /** 好友共享的访问级别：`connect`（可加入）/ `view`（只读）。 */
  share_access?: string | null;
  /** 我的房间已经共享给多少位好友。 */
  friend_share_count?: number;
  friend_share_online_count?: number;
  /** 等待房主确认的加入申请数量。 */
  pending_request_count?: number;
  /** 配置下发失败、等待重试的共享设备数（仅房主视角）。 */
  sync_failed_count?: number;
  /** 动态绑定的服务器组（仅展示字段，不含节点端点）。 */
  server_group?: CenterRoomServerGroupState | null;
}

/** 房间绑定的服务器组展示信息。 */
export interface CenterRoomServerGroupState {
  group_id: string;
  name: string;
  enabled_node_count: number;
  available: boolean;
}

/** 客户端可选择的服务器组（不含节点端点）。 */
export interface CenterServerGroupState {
  group_id: string;
  name: string;
  description: string;
  enabled_node_count: number;
  available: boolean;
}

/** 设备参与的房间（展示字段）。 */
export interface CenterDeviceRoomState {
  network_id: string;
  display_name: string;
  virtual_ipv4?: string | null;
  /** `member`（自己加入）/ `shared`（好友共享或邀请加入） */
  kind: string;
}

/** 当前账号的设备。`key` 是内部 ID，只用于 React key 与重命名，不展示。 */
export interface CenterDeviceState {
  key: string;
  name: string;
  alias?: string | null;
  hostname?: string | null;
  os?: string | null;
  version?: string | null;
  online: boolean;
  is_self: boolean;
  last_seen_time?: string | null;
  rooms: CenterDeviceRoomState[];
}

/** 已封禁设备。`key` 只用于解除封禁，界面不展示。 */
export interface CenterBlockedDeviceState {
  key: string;
  hostname: string;
  blocked_time: string;
  attempt_count: number;
  last_attempt_time?: string | null;
}

/** 服务快捷入口（个人书签）。只含访问参数，不含服务器地址或密钥。 */
export interface CenterServiceState {
  id: string;
  network_id: string;
  room_name?: string | null;
  name: string;
  kind: ServiceKind;
  host: string;
  port: number;
  username: string;
  note: string;
  created_at: number;
  updated_at: number;
}

/** 新增 / 修改服务快捷入口的表单输入。 */
export interface CenterServiceInputState {
  networkId: string;
  name: string;
  kind: ServiceKind;
  host: string;
  port: number;
  username: string;
  note: string;
}

/** 通知中心条目。`target_page` / `target_id` 用于点击跳转。 */
export interface NotificationItem {
  id: number;
  at_ms: number;
  level: 'info' | 'warn' | 'error' | string;
  kind:
    | 'friend_request'
    | 'room_shared'
    | 'room_invited'
    | 'room_sync_failed'
    | 'center'
    | 'invite'
    | 'system'
    | string;
  title: string;
  body: string;
  target_page?: 'center' | 'friends' | 'settings' | string | null;
  target_id?: string | null;
  read: boolean;
}

export interface NotificationsState {
  unread: number;
  total: number;
  /** 新→旧。 */
  items: NotificationItem[];
}

export interface NotificationSummaryState {
  unread: number;
  total: number;
}

export interface ClearNotificationsState {
  removed: number;
  unread: number;
  total: number;
}

/** 房间邀请码（列表项不含明文）。 */
export interface CenterRoomInviteState {
  invite_id: string;
  network_id: string;
  max_uses: number;
  used_count: number;
  expires_at: number;
  revoked: boolean;
  /** 加入需要房主确认。 */
  requires_approval: boolean;
  created_at: number;
}

/** 新建邀请码：`code` 是唯一一次出现的明文。 */
export interface CenterCreatedRoomInviteState {
  invite: CenterRoomInviteState;
  code: string;
}

/** 邀请码使用记录（房主可见，不含机器标识等内部字段）。 */
export interface CenterRoomInviteUseState {
  username: string;
  device_name: string;
  /** pending / active / rejected。 */
  status: string;
  created_at: number;
  updated_at: number;
  /** 共享实例状态：requested / pending / active / revoked / left。 */
  share_state?: string | null;
}

export interface CenterFriendSharedRoomState {
  network_id: string;
  display_name: string;
  state: string;
  /** `connect`（可加入）/ `view`（只读）。 */
  access: string;
}

export interface CenterFriendState {
  user_id: number;
  username: string;
  online: boolean;
  device_count: number;
  shared_rooms: CenterFriendSharedRoomState[];
}

export interface CenterFriendRequestState {
  request_id: number;
  user_id: number;
  username: string;
  message?: string | null;
  created_at: number;
}

export interface CenterFriendsState {
  friends: CenterFriendState[];
  incoming: CenterFriendRequestState[];
  outgoing: CenterFriendRequestState[];
}

export interface CenterAuthInput {
  username: string;
  password: string;
  rememberLogin: boolean;
}

/** 设置页读到的全局开关。字段与 `bin_ipc::SettingsView` 一一对应。 */
export interface SettingsView {
  auto_start: boolean;
  resume_on_launch: boolean;
  /** 用户进入可连接房间后，断线时自动重连；启动/登录不会自动连接。 */
  auto_connect: boolean;
  log_retain_days: number;
  base_dir: string;
  app_version: string;
  platform: string;
  default_kernel_version: string;
}

/** `update_settings` 入参。只传改动的字段，缺省 = 不改。 */
export interface UpdateSettingsInput {
  autoStart?: boolean;
  resumeOnLaunch?: boolean;
  autoConnect?: boolean;
  logRetainDays?: number;
}

/** 一条 `bin://` 分享链接。含密钥时由后端读凭据拼好，明文不经过前端。 */
export interface ShareLinkView {
  link: string;
  includes_secret: boolean;
}

export interface KernelView {
  version: string;
  /** 是否为客户端唯一支持的 EasyTier 2.7.1。 */
  supported: boolean;
  channel: string;
  origin: string;
  os: string;
  arch: string;
  installed_at: string;
  is_stable: boolean;
  modified: boolean;
  capability_count: number;
  capabilities: string[];
  limits: string[];
  core_path: string;
  cli_path: string;
  /** 使用该内核的实例名（内核中心的占用提示与卸载守卫）。 */
  used_by?: string[];
  /** 是否为全局默认内核（新建实例继承）。 */
  is_default?: boolean;
}

export interface PreflightIssue {
  code: string;
  message: string;
  hint: string;
}

export interface PreflightReport {
  id: string;
  ok: boolean;
  issues: PreflightIssue[];
}

// -- 仪表盘（总览页） ---------------------------------------------------------
// 与 `bin-ipc/src/dto.rs` 的 Dashboard* 一一对应。总览一次拿全量，
// 不再对每个实例调 metrics/topology/node（那是 3N 次调用 + N 次子进程）。

export interface DashboardInstance {
  id: string;
  name: string;
  kind: InstanceKind;
  state: InstanceState;
  state_label: string;
  health: Health;
  health_label: string;
  network_name: string;
  ipv4?: string;
  /** `kind = proxy` 的本机 SOCKS5 端口；卡片角标用。 */
  socks5_port?: number;
  online: number;
  p2p: number;
  relay: number;
  unknown: number;
  rate: Rate;
  avg_latency_ms?: number;
  traffic_source: TrafficSource;
  since: string;
  /**
   * 该实例最后一条事件的时间（毫秒），来自落盘的 timeline.jsonl。
   * 「x 分钟前停止」必须用它：`since` 在跨进程读取时会被后端填成「现在」，
   * 拿它算相对时间永远显示「1 秒前」。
   */
  last_event_at_ms?: number;
  restart_count: number;
  fault?: FaultCodeName;
  conflict_count: number;
  /** 最近一次采样距今毫秒；`has_data === false` 时为 0。 */
  stale_ms: number;
  /** false 表示从未采到数据，界面要显示「等待采样」而不是 0 B/s。 */
  has_data: boolean;
}

export interface DashboardTotals {
  instances: number;
  running: number;
  idle: number;
  faulted: number;
  degraded: number;
  online: number;
  p2p: number;
  relay: number;
  unknown: number;
  /** 各实例瞬时速率之和。**近似值**，界面必须标 `≈`。 */
  tx_bps: number;
  rx_bps: number;
  avg_latency_ms?: number;
  /** 吞吐为估算值的实例数。 */
  estimated: number;
  conflicts: number;
}

export interface DashboardSampling {
  sampled: number;
  cached: number;
  failed: number;
  skipped: number;
  fast: boolean;
}

export interface DashboardView {
  generated_at_ms: number;
  instances: DashboardInstance[];
  totals: DashboardTotals;
  sampling: DashboardSampling;
  /** 最近事件，**新→旧**。 */
  recent: TimelineEntry[];
  /** 指向已删除实例的事件条数。0 时不显示清理入口。 */
  orphan_events?: number;
}

/** 清理失效事件的结果。 */
export interface PurgeEventsView {
  removed: number;
  kept: number;
}

/**
 * 一个网络 = 同一 network.name 下的实例集合。
 *
 * 后端只能按名字聚合：secret 在本地是逐实例的 DPAPI 引用，彼此不可比。
 */
export interface NetworkView {
  key: string;
  name: string;
  instance_ids: string[];
  total: number;
  running: number;
  /** 网络档案里的备注，没有档案时为空串。 */
  note: string;
  /** 网络档案里规划的网段，没有则为 null。 */
  cidr: string | null;
}

/** 写网络档案。`note` 空串即清空，`cidr` 空串 / null 即清空。 */
export interface UpsertNetworkInput {
  name: string;
  note: string;
  cidr: string | null;
}

/** 一条服务器节点（对端地址簿），「服务器」页维护，实例对话框可直接引用。 */
export interface ServerView {
  id: string;
  /** 显示名，全局唯一。 */
  name: string;
  /** 对端地址，形如 `tcp://host:port`。 */
  addr: string;
  note: string;
  created_at: string;
  updated_at: string;
}

/** 新增服务器节点。`note` 可空。 */
export interface AddServerInput {
  name: string;
  addr: string;
  note: string;
}

/** 更新服务器节点（全量替换；`note` 空串即清空）。 */
export interface UpdateServerInput {
  name: string;
  addr: string;
  note: string;
}

/** 服务的打开方式；`custom` 只复制地址，不自动打开。 */
export type ServiceKind = 'http' | 'https' | 'rdp' | 'ssh' | 'smb' | 'custom';

/** 一条服务：虚拟网内某个可访问端点的书签。 */
export interface ServiceView {
  id: string;
  name: string;
  kind: ServiceKind;
  /** 通过哪个实例进入这个网络；实例删了档案保留。 */
  instance_id: string;
  /** 目标实例现名；空串表示实例已删除。 */
  instance_name: string;
  instance_running: boolean;
  host: string;
  port: number;
  username: string;
  note: string;
  /** 展示用 `host:port`（custom 且端口 0 时只有 host）。 */
  address: string;
  created_at: string;
  updated_at: string;
}

/** 新增 / 更新服务（更新为全量替换）。 */
export interface AddServiceInput {
  name: string;
  kind: ServiceKind;
  instanceId: string;
  host: string;
  port: number;
  username: string;
  note: string;
}

export type UpdateServiceInput = AddServiceInput;

export type AclAction = 'allow' | 'block';
export type AclDirection = 'in' | 'out';
export type AclProtocol = 'tcp' | 'udp' | 'any';

/** 一条 ACL 规则：本机 Windows 防火墙代偿，只影响这台电脑。 */
export interface AclRuleView {
  id: string;
  name: string;
  enabled: boolean;
  action: AclAction;
  direction: AclDirection;
  protocol: AclProtocol;
  local_port: number | null;
  remote_cidr: string;
  note: string;
  /** `tcp/8080` / `udp/*` / `any`。 */
  port_label: string;
  created_at: string;
  updated_at: string;
}

/** 新增 / 更新规则。 */
export interface UpsertAclRuleInput {
  name: string;
  enabled: boolean;
  action: AclAction;
  direction: AclDirection;
  protocol: AclProtocol;
  localPort: number | null;
  remoteCidr: string;
  note: string;
}

/** 应用结果：生效条数 + 实际执行的脚本。 */
export interface ApplyAclView {
  applied: number;
  script: string;
}

/** 本地成员角色。访客默认拒绝（策略标签，非网络级强制）。 */
export type MemberRole = 'owner' | 'member' | 'guest';

export interface MemberView {
  id: string;
  name: string;
  role: MemberRole;
  instance_id: string | null;
  instance_name: string;
  note: string;
  last_invited_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface UpsertMemberInput {
  name: string;
  role: MemberRole;
  instanceId: string | null;
  note: string;
}

export interface MemberInviteView {
  link: string;
  includes_secret: boolean;
  members: MemberView[];
}

export interface DiagnosticsView {
  path: string;
  files: number;
  bytes: number;
}

export type DiagnosticStatus = 'ok' | 'warn' | 'fail' | 'skip';

/** 运行连接诊断的一条检查。`action` 是界面动作的稳定标识。 */
export interface DiagnosticCheckState {
  id: string;
  title: string;
  status: DiagnosticStatus;
  detail: string;
  hint?: string;
  action?: 'open_kernels' | 'open_center' | 'open_settings' | 'login' | 'elevate' | 'retry';
}

export interface DiagnosticSummaryState {
  ok: number;
  warn: number;
  fail: number;
  skip: number;
}

/** 运行连接诊断报告：检查清单 + 可直接复制的纯文本。 */
export interface DiagnosticReportState {
  generated_at_ms: number;
  summary: DiagnosticSummaryState;
  checks: DiagnosticCheckState[];
  report_text: string;
}

export type TimelineLevel = 'info' | 'warn' | 'error';
export type TimelineKind = 'lifecycle' | 'fault' | 'system';

/** 事件流条目：状态迁移、故障与恢复、启停、配置变更。不是日志。 */
export interface TimelineEntry {
  at_ms: number;
  level: TimelineLevel;
  kind: TimelineKind;
  instance_id?: string;
  /** 实例被删后仍保留，事件不会失去主语。 */
  instance_name: string;
  text: string;
}

/** 全站告警/故障文案。数字码稳定，文案可改。 */
export const FAULT_LABELS: Record<FaultCodeName, string> = {
  kernel_missing: '缺少内核',
  kernel_not_executable: '内核不可执行',
  kernel_probe_failed: '内核探测失败',
  kernel_checksum_mismatch: '内核校验不通过',
  kernel_unsupported: '内核版本不支持',
  kernel_download_failed: '内核下载失败',
  launch_failed: '拉起内核失败',
  port_conflict: '端口被占用',
  crash_loop: '反复崩溃',
  subnet_conflict: '虚拟 IP 冲突',
  config_invalid: '配置不合法',
  secret_unavailable: '密钥不可用',
  rpc_unreachable: '控制面失联',
  permission_required: '需要管理员权限',
  tun_driver_missing: '缺少 TUN 驱动',
  tun_name_in_use: 'TUN 设备名被占用',
};

// -- 入参（camelCase，与 Rust `#[serde(rename_all = "camelCase")]` 对齐）------

/** `create_instance` 入参。密钥明文只走这条路径，DTO 里永不回传。 */
export interface CreateInstanceInput {
  name: string;
  networkName?: string;
  secret: string;
  kind?: InstanceKind;
  ipv4?: string;
  dhcp?: boolean;
  /** `kind = proxy` 时的 SOCKS5 监听端口；其他模式忽略。 */
  socks5Port?: number;
  kernelVersion?: string;
  listeners?: ListenersSection;
  peers?: string[];
  proxyNetworks?: string[];
  advanced?: AdvancedFlags;
}

/** `update_instance` 入参。全可选：不传 = 不改；`ipv4: ""` = 清空。 */
export interface UpdateInstanceInput {
  name?: string;
  networkName?: string;
  kind?: InstanceKind;
  ipv4?: string;
  dhcp?: boolean;
  /** `kind = proxy` 时的 SOCKS5 监听端口；其他模式忽略。 */
  socks5Port?: number;
  kernelVersion?: string;
  listeners?: ListenersSection;
  peers?: string[];
  proxyNetworks?: string[];
  advanced?: AdvancedFlags;
  secret?: string;
}

/** `import_kernel` 入参。本地路径，暂不做文件选择器。 */
export interface ImportKernelInput {
  version: string;
  corePath: string;
  cliPath: string;
}

/** 远端可下载内核（GitHub Releases 目录）。 */
export interface RemoteKernelView {
  version: string;
  channel: string;
  tag: string;
  published_at: string;
  asset_name: string;
  asset_size: number;
  download_url: string;
  html_url: string;
  installed: boolean;
}

/** `download_kernel` 入参。 */
export interface DownloadKernelInput {
  version: string;
}

export interface VerifyView {
  version: string;
  ok: boolean;
  core_ok: boolean;
  cli_ok: boolean;
  expected_core: string;
  actual_core: string;
  expected_cli: string;
  actual_cli: string;
}

/** 后端 → 前端事件信封。单通道 `bintier://event`，靠 `kind` 判别。 */
export type AppEvent =
  | { kind: 'instance'; view: InstanceView }
  | { kind: 'topology'; id: string; diff: TopologyDiff }
  | { kind: 'metrics'; sample: MetricsSample }
  | { kind: 'fault'; id: string; error: IpcError }
  | {
      kind: 'center-sync';
      topic: 'friends' | 'rooms' | 'notifications' | 'all' | 'status';
    };

/** 内核下载进度（`bintier://kernel-progress` 事件负载）。 */
export interface KernelProgress {
  /** 阶段文案：「下载中…」/「解压中…」/「导入中…」。 */
  stage: string;
  /** 已下载字节数（总体积未知时为 0，用 percent 画条）。 */
  downloaded: number;
  /** 总字节数；未知（目录走 Atom 兜底）为 0。 */
  total: number;
  /** 百分比 0–100。总体积未知时 UI 靠它画条。 */
  percent: number;
}

export interface IpcError {
  code: string;
  message: string;
  hint?: string;
  detail?: string;
}

/** `RouteCost` 是外部标签枚举，取 kind 做展示。 */
export function costKind(cost: RouteCost | undefined): RouteCostKind {
  if (!cost) return 'unknown';
  if (typeof cost === 'string') return cost;
  return 'unknown';
}

export function natLabel(nat: NatType | undefined): string {
  if (!nat) return '未知';
  if (typeof nat === 'object') return `未识别(${nat.other})`;
  switch (nat) {
    case 'open_internet':
      return '公网直连';
    case 'no_pat':
      return '无 NAT';
    case 'full_cone':
      return '全锥型';
    case 'restricted':
      return '受限锥型';
    case 'port_restricted':
      return '端口受限锥型';
    case 'symmetric':
      return '对称型';
    case 'sym_udp_firewall':
      return '对称 + UDP 防火墙';
    case 'symmetric_easy_inc':
      return '对称（易增量）';
    case 'symmetric_easy_dec':
      return '对称（易减量）';
    default:
      return '未知';
  }
}

/**
 * 硬对称 NAT：打洞成功率低，预期走中转。
 * 只把 `symmetric` / `sym_udp_firewall` 算进来——`symmetric_easy_*` 端口可预测，
 * EasyTier 仍能打洞，不能跟着一起标红。
 */
export function isSymmetricNat(nat: NatType | undefined): boolean {
  if (!nat || typeof nat === 'object') return false;
  return nat === 'symmetric' || nat === 'sym_udp_firewall';
}

/** 对称但「易打洞」（端口递增/递减可预测），不是告警。 */
export function isEasySymmetricNat(nat: NatType | undefined): boolean {
  if (!nat || typeof nat === 'object') return false;
  return nat === 'symmetric_easy_inc' || nat === 'symmetric_easy_dec';
}
