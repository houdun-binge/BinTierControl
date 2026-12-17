// 浏览器里跑界面用的假后端。
//
// 目的只有一个：在没有 Tauri（本机是 mingw 工具链，构建不了 Tauri）的情况下，
// 也能把布局、曲线、拓扑图调出来。**它不模拟任何内核行为**：没有子进程、
// 不创建网卡、不写配置。数据形状严格照抄 `bin-ipc` 的 DTO，字段名写错会立刻
// 在界面上表现为空白，因此它同时也是契约的冒烟测试。
//
// 真机上永远走 `api.ts` 的 Tauri 分支，这个文件不会被打进产物之外的路径
// （`import()` 会在 Tauri 分支里被摇掉）。

import type {
  AppEvent,
  CenterState,
  CenterNetworkState,
  CenterHistoryEventState,
  CenterHistoryPointState,
  CenterSecurityLoginState,
  CenterSecuritySessionState,
  CenterFriendsState,
  CenterCreatedRoomInviteState,
  CenterBlockedDeviceState,
  CenterDeviceState,
  CenterRoomInviteUseState,
  CenterRoomInviteState,
  CenterRoomMembersState,
  CenterRoomState,
  CenterServerGroupState,
  CenterServiceInputState,
  CenterServiceState,
  DiagnosticCheckState,
  DiagnosticReportState,
  DiagnosticStatus,
  NotificationItem,
  NotificationsState,
  KernelProgress,
  KernelView,
  SettingsView,
} from './types';

const BOOT = Date.now();

function isoAgo(ms: number): string {
  return new Date(BOOT - ms).toISOString().replace(/\.\d{3}Z$/, 'Z');
}



const kernels: KernelView[] = [
  {
    version: '2.7.1',
    supported: true,
    channel: 'stable',
    origin: 'local',
    os: 'windows',
    arch: 'x86_64',
    installed_at: isoAgo(1000 * 60 * 60 * 26),
    is_stable: true,
    modified: false,
    capability_count: 78,
    capabilities: ['rpc-portal-whitelist', 'disable-env-parsing', 'config-dir'],
    limits: ['无 UDP FEC', '无 DHCPv6'],
    core_path: '~/.bintier/kernels/easytier-2.7.1/easytier-core.exe',
    cli_path: '~/.bintier/kernels/easytier-2.7.1/easytier-cli.exe',
    used_by: ['办公室'],
    is_default: true,
  },
];


/**
 * demo 里人为造一次连接中断：曲线在这里断口，连接事件时间线也正好对得上。
 * 只给主房间造，其它房间保持连续，方便对比。
 */
function mockHistoryGap(
  room: string,
  hours: number,
  now: number,
): [number, number] | null {
  if (room !== 'bintier-demo') return null;
  const start = now - hours * 3_600_000;
  // 对齐到 30 秒采样网格，事件时间和曲线断口才能对得上。
  const gapStart =
    Math.ceil((start + (now - start) * 0.62) / 30_000) * 30_000;
  return [gapStart, gapStart + 8 * 60_000];
}

/**
 * 窗口内的连接事件。只造真实采样会产生的「变化」：
 * 断口前后的断开 / 恢复，以及已在断开状态时的最后一次中断；
 * 不凭空在窗口起点放一条「连接开始」。
 */
function mockCenterHistoryEvents(
  room: string,
  hours: number,
  now: number,
  running: boolean,
): CenterHistoryEventState[] {
  const step = 30_000;
  const start = Math.ceil((now - hours * 3_600_000) / step) * step;
  const events: CenterHistoryEventState[] = [];
  const gap = mockHistoryGap(room, hours, now);
  if (gap && gap[1] <= now) {
    const before = gap[0] - 5 * 60_000;
    if (before >= start) events.push({ at_ms: before, kind: 'connected' });
    events.push({ at_ms: gap[0], kind: 'disconnected' });
    events.push({ at_ms: gap[1], kind: 'connected' });
  }
  if (!running) events.push({ at_ms: now, kind: 'disconnected' });
  return events;
}

/** 组网历史（demo）：按 30 秒间隔、以确定性的正弦叠加造曲线。 */
function mockCenterHistory(
  room: string,
  hours: number,
  now: number,
): CenterHistoryPointState[] {
  const step = 30_000;
  const seed = room === 'bintier-demo' ? 0 : 1.7;
  const start = Math.ceil((now - hours * 3_600_000) / step) * step;
  const gap = mockHistoryGap(room, hours, now);
  const points: CenterHistoryPointState[] = [];
  let rx = 0;
  let tx = 0;
  let lastAt: number | null = null;
  for (let at = start; at <= now; at += step) {
    // 断开期间没有采样：与真实后端一致，曲线留缺口而不是补 0。
    if (gap && at >= gap[0] && at < gap[1]) continue;
    const phase = (at - start) / step;
    const hour = new Date(at).getHours();
    // 白天更忙、深夜更闲，让 24 小时视图有形状。
    const busy = hour >= 8 && hour <= 23 ? 1 : 0.3;
    const wobble =
      Math.sin(phase / 17 + seed) * 0.5 +
      Math.sin(phase / 4.3 + seed * 2) * 0.28 +
      Math.sin(phase / 1.6 + seed) * 0.14;
    const rxBps = busy * (52_000 + wobble * 30_000);
    const txBps = busy * (13_000 + wobble * 7_500);
    rx += rxBps * (step / 1000);
    tx += txBps * (step / 1000);
    const latency =
      (room === 'bintier-demo' ? 14 : 34) +
      Math.sin(phase / 19 + seed) * 6 +
      Math.sin(phase / 5.1) * 2 +
      (hour >= 20 ? 4 : 0);
    // 与真实后端一致：断档超过 5 分钟后的第一个点不计算速率。
    const stale = lastAt != null && at - lastAt > 5 * 60_000;
    points.push({
      at_ms: at,
      latency_ms: Math.round(latency * 10) / 10,
      users: room === 'bintier-demo' ? 2 : 1,
      peers_sampled: true,
      traffic_sampled: true,
      rx_bps: stale ? undefined : Math.round(rxBps),
      tx_bps: stale ? undefined : Math.round(txBps),
    });
    lastAt = at;
  }
  return points;
}

export function createMockBridge() {
  /** 内核下载进度订阅者（同一时刻至多一个内核中心页面在听）。 */
  let progressHandler: ((p: KernelProgress) => void) | null = null;
  /** 模拟下载的计时器。 */
  let dlTimer: number | undefined;
  /** 仅演示模式：模拟用户取消/拒绝管理员授权，用于验证按需授权提示。 */
  const denyElevation = (() => {
    try {
      return new URLSearchParams(window.location.search).get('deny-elevation') === '1';
    } catch {
      return false;
    }
  })();


  const rememberKey = 'bintier.demo.rememberLogin';
  const usernameKey = 'bintier.demo.rememberedUsername';
  const readStored = (key: string): string | null => {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  };
  const writeStored = (key: string, value: string | null) => {
    try {
      if (value === null) window.localStorage.removeItem(key);
      else window.localStorage.setItem(key, value);
    } catch {
      /* 演示模式存储不可用时只保留进程内状态 */
    }
  };
  const rememberedOnLaunch = readStored(rememberKey) === '1';
  const rememberedUsername = readStored(usernameKey)?.trim() || 'demo';

  /** 中心会话（demo）：界面只展示账号与状态，不展示服务器地址。 */
  let mockCenter: CenterState = {
    logged_in: rememberedOnLaunch,
    username: rememberedUsername,
    machine_id: '018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11',
    kernel_version: '2.7.1',
    running: false,
    rpc_port: 0,
    state_label: '未连接',
    health_label: '未连接',
    needs_admin: false,
    remember_login: rememberedOnLaunch,
  };

  /** demo 账号密码：登录/注册时记住，修改密码时校验。 */
  let mockCenterPassword = 'demo123456';
  /** demo 里最后一次断开组网的时间；历史曲线到那里为止，并补一条中断事件。 */
  let mockHistoryStoppedAt: number | null = null;
  /** 曾经加入过的房间：退出房间后历史仍保留在窗口里，和真实采样一致。 */
  const mockHistoryRooms = new Set<string>();
  let mockSessionSeq = 1;
  /** demo 登录会话：当前设备 + 一台可被下线的其他设备。 */
  let mockSecuritySessions: CenterSecuritySessionState[] = [
    {
      id: 'sess-demo-current',
      label: '演示设备',
      current: true,
      created_at: Math.floor(BOOT / 1000) - 7_200,
      last_seen: Math.floor(BOOT / 1000),
    },
    {
      id: 'sess-demo-other',
      label: '备用工作站',
      current: false,
      created_at: Math.floor(BOOT / 1000) - 86_400,
      last_seen: Math.floor(BOOT / 1000) - 3_600,
    },
  ];
  let mockSecurityLogins: CenterSecurityLoginState[] = [
    { ts: '2026-12-14 09:12:40', action: 'auth.login', result: 'ok' },
    { ts: '2026-12-13 21:45:03', action: 'auth.login', result: 'ok' },
    { ts: '2026-12-13 20:02:11', action: 'auth.login', result: 'denied' },
  ];

  function mockStamp(): string {
    const d = new Date();
    const p = (n: number) => String(n).padStart(2, '0');
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(
      d.getHours(),
    )}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
  }

  /** 中心组网运行态（demo）：服务器 peer 已按展示层规则脱敏。 */
  const mockCenterNetwork: CenterNetworkState = {
    network_name: 'bintier-e2e',
    virtual_ipv4: '10.144.0.1',
    peer_count: 2,
    peers: [
      {
        key: 'ip:10.144.0.2',
        hostname: 'laptop-02',
        ipv4: '10.144.0.2',
        cost: 'p2p',
        latency_ms: 8.4,
        tunnel_proto: 'udp',
        role: 'user',
      },
      {
        key: 'server:5b8f0c1d2e3a4b5c',
        hostname: '接入网关',
        cost: 'relay',
        latency_ms: 23,
        tunnel_proto: 'udp',
        role: 'server',
      },
    ],
    rx_bytes: 1_234_567,
    tx_bytes: 765_432,
    sampled: true,
    peers_sampled: true,
    traffic_sampled: true,
    rooms: [
      {
        network_name: 'bintier-demo',
        virtual_ipv4: '10.144.1.1',
        peer_count: 2,
        peers: [
          {
            key: 'ip:10.144.1.2',
            hostname: 'laptop-02',
            ipv4: '10.144.1.2',
            cost: 'p2p',
            latency_ms: 8.4,
            tunnel_proto: 'udp',
            role: 'user',
          },
          {
            key: 'server:5b8f0c1d2e3a4b5c',
            hostname: '接入网关',
            cost: 'relay',
            latency_ms: 23,
            tunnel_proto: 'udp',
            role: 'server',
          },
        ],
        rx_bytes: 1_234_567,
        tx_bytes: 765_432,
        peers_sampled: true,
        traffic_sampled: true,
      },
      {
        network_name: 'zhouye-demo',
        virtual_ipv4: '10.144.9.2',
        peer_count: 1,
        peers: [
          {
            key: 'server:91af02c3d4e5f607',
            hostname: '接入网关',
            cost: 'relay',
            latency_ms: 31,
            tunnel_proto: 'udp',
            role: 'server',
          },
        ],
        rx_bytes: 20_224,
        tx_bytes: 8_192,
        peers_sampled: true,
        traffic_sampled: true,
      },
    ],
  };

  /** 中心房间（demo）：只有展示字段，没有任何服务器信息。 */
  let mockCenterRooms: CenterRoomState[] = [
    {
      network_id: 'room-demo-1',
      display_name: '演示房间',
      network_name: 'bintier-demo',
      networking_method: 'manual',
      virtual_cidr: '10.144.1.0/24',
      member_count: 2,
      online_member_count: 1,
      joined: true,
      is_owner: true,
      friend_share_count: 1,
      friend_share_online_count: 1,
      pending_request_count: 1,
      sync_failed_count: 1,
      server_group: {
        group_id: 'group-demo-south',
        name: '华南节点',
        enabled_node_count: 2,
        available: true,
      },
    },
    {
      network_id: 'room-friend-1',
      display_name: '周野的测试间',
      network_name: 'zhouye-demo',
      networking_method: 'manual',
      virtual_cidr: '10.144.9.0/24',
      virtual_ipv4: '10.144.9.2',
      member_count: 0,
      online_member_count: 0,
      joined: true,
      shared: true,
      is_owner: false,
      owner_username: '周野',
      share_state: 'active',
      share_access: 'connect',
    },
    {
      network_id: 'room-view-1',
      display_name: '只读演示房间',
      network_name: '',
      networking_method: '',
      virtual_cidr: null,
      member_count: 0,
      online_member_count: 0,
      joined: false,
      shared: true,
      is_owner: false,
      owner_username: '陈默',
      share_state: 'active',
      share_access: 'view',
    },
  ];

  /** 服务器组（demo）：只含安全展示字段，不包含任何节点端点。 */
  const mockCenterServerGroups: CenterServerGroupState[] = [
    {
      group_id: 'group-demo-south',
      name: '华南节点',
      description: '华南双机房 EasyTier 服务器组',
      enabled_node_count: 2,
      available: true,
    },
    {
      group_id: 'group-demo-east',
      name: '华东备用',
      description: '维护中的备用服务器组',
      enabled_node_count: 0,
      available: false,
    },
  ];

  /** 服务快捷入口（demo）：绑定自己的房间，只存访问参数。 */
  let mockCenterServices: CenterServiceState[] = [
    {
      id: 'svc-demo-nas',
      network_id: 'room-demo-1',
      room_name: '演示房间',
      name: 'NAS 管理页',
      kind: 'http',
      host: '10.144.1.5',
      port: 5000,
      username: '',
      note: 'NAS 管理后台',
      created_at: Math.floor(BOOT / 1000) - 7_200,
      updated_at: Math.floor(BOOT / 1000) - 7_200,
    },
    {
      id: 'svc-demo-ssh',
      network_id: 'room-demo-1',
      room_name: '演示房间',
      name: '开发机 SSH',
      kind: 'ssh',
      host: '10.144.1.6',
      port: 22,
      username: 'dev',
      note: '',
      created_at: Math.floor(BOOT / 1000) - 3_600,
      updated_at: Math.floor(BOOT / 1000) - 3_600,
    },
  ];
  let mockServiceSeq = 0;

  function serviceWithRoom(s: CenterServiceState): CenterServiceState {
    const room = mockCenterRooms.find((r) => r.network_id === s.network_id);
    return { ...s, room_name: room?.display_name ?? null };
  }

  function mockServiceAddress(s: CenterServiceState): string {
    return s.port > 0 ? `${s.host}:${s.port}` : s.host;
  }

  function mockServiceCopyText(s: CenterServiceState): string {
    switch (s.kind) {
      case 'http':
        return `http://${mockServiceAddress(s)}`;
      case 'https':
        return `https://${mockServiceAddress(s)}`;
      case 'smb':
        return `\\\\${s.host}`;
      case 'ssh':
        return `ssh -p ${s.port} ${s.username ? `${s.username}@` : ''}${s.host}`;
      default:
        return mockServiceAddress(s);
    }
  }

  function mockServiceDraft(input: CenterServiceInputState) {
    const networkId = String(input?.networkId ?? '');
    if (
      !mockCenterRooms.some((r) => r.network_id === networkId && !r.shared)
    ) {
      throw new Error('B1008: 请选择自己创建的房间');
    }
    const name = String(input?.name ?? '').trim();
    if (!name) throw new Error('B1010: 服务名不能为空');
    if (Array.from(name).length > 64 || /[\u0000-\u001f\u007f]/.test(name)) {
      throw new Error('B1010: 服务名需为 1..=64 个可见字符');
    }
    const kind = String(input?.kind ?? 'custom');
    if (!['http', 'https', 'rdp', 'ssh', 'smb', 'custom'].includes(kind)) {
      throw new Error('B1010: 服务类型不正确');
    }
    const host = String(input?.host ?? '').trim();
    if (
      !host ||
      host.length > 253 ||
      !/^[A-Za-z0-9._-]+$/.test(host) ||
      host.split('.').some((label) => !label || label.length > 63)
    ) {
      throw new Error('B1010: 地址格式不正确（只支持主机名或 IPv4）');
    }
    const port = Number(input?.port ?? 0);
    if (!Number.isInteger(port) || port < 0 || port > 65535) {
      throw new Error('B1010: 端口需在 0 到 65535 之间');
    }
    if (kind !== 'custom' && port === 0) {
      throw new Error('B1010: 端口需在 1 到 65535 之间');
    }
    const username = String(input?.username ?? '').trim();
    if (
      Array.from(username).length > 64 ||
      (username !== '' && !/^[A-Za-z0-9._-]+$/.test(username))
    ) {
      throw new Error('B1010: 用户名需为字母、数字或 . _ -，最多 64 个字符');
    }
    const note = String(input?.note ?? '').trim();
    if (Array.from(note).length > 200) {
      throw new Error('B1010: 备注最多 200 个字符');
    }
    return { networkId, name, kind, host, port, username, note };
  }

  /** 房间成员（demo）：官方成员 + 好友共享 + 邀请码入网。 */
  const mockRoomMembers: Record<string, CenterRoomMembersState> = {
    'room-demo-1': {
      can_manage: true,
      members: [
        {
          key: 'device:self',
          name: 'demo',
          virtual_ipv4: '10.144.1.1',
          fixed_ipv4: null,
          online: true,
          kind: 'device',
          is_self: true,
          removable: false,
          os: 'Windows 11',
          version: '2.7.1',
          last_seen: '2026-12-16T09:30:00Z',
          note: '办公室主机',
          editable: true,
        },
        {
          key: 'device:laptop-02',
          name: 'laptop-02',
          virtual_ipv4: '10.144.1.2',
          fixed_ipv4: '10.144.1.2',
          online: true,
          kind: 'device',
          removable: true,
          os: 'Ubuntu 24.04',
          version: '2.7.1',
          last_seen: '2026-12-16T08:15:00Z',
          note: '研发测试机',
          editable: true,
        },
        {
          key: 'share:bob',
          name: 'bob-pc',
          virtual_ipv4: '10.144.1.3',
          fixed_ipv4: null,
          online: false,
          kind: 'friend',
          removable: true,
          friend_user_id: 7,
          friend_username: 'bob',
          share_state: 'active',
          share_access: 'connect',
          os: 'Windows 10',
          version: '2.7.0',
          last_seen: '2026-12-15T16:40:00Z',
          note: '华南协作方',
          editable: true,
        },
        {
          key: 'share:carol',
          name: 'carol-pc',
          virtual_ipv4: null,
          fixed_ipv4: null,
          online: false,
          kind: 'friend',
          removable: true,
          friend_user_id: 8,
          friend_username: 'carol',
          share_state: 'active',
          share_access: 'view',
          os: null,
          version: null,
          last_seen: null,
          note: null,
          editable: false,
        },
        {
          key: 'device:invite-1',
          name: '临时协作',
          virtual_ipv4: '10.144.1.5',
          fixed_ipv4: null,
          online: false,
          kind: 'invite',
          removable: true,
          os: 'macOS 15',
          version: '2.7.1',
          last_seen: '2026-12-14T03:20:00Z',
          note: '',
          editable: true,
        },
        {
          key: 'share:sync-1',
          name: 'linke-pc',
          virtual_ipv4: null,
          fixed_ipv4: null,
          online: false,
          kind: 'invite',
          removable: true,
          friend_user_id: 10,
          friend_username: 'linke',
          share_id: '22222222-3333-4444-5555-666666666666',
          share_state: 'pending',
          share_access: 'connect',
          sync_failed: true,
          os: 'Windows 11',
          version: '2.7.1',
          last_seen: '2026-12-16T06:05:00Z',
          note: '',
          editable: true,
        },
        {
          key: 'share:request-1',
          name: '周野的平板',
          virtual_ipv4: null,
          online: false,
          kind: 'request',
          removable: false,
          friend_user_id: 9,
          friend_username: 'zhouye',
          share_id: '11111111-2222-3333-4444-555555555555',
          share_state: 'requested',
          share_access: 'connect',
          editable: false,
        },
      ],
    },
    'room-friend-1': {
      can_manage: false,
      members: [
        {
          key: 'device:zhouye',
          name: '周野',
          virtual_ipv4: '10.144.9.1',
          fixed_ipv4: null,
          online: true,
          kind: 'device',
          removable: false,
          os: null,
          version: null,
          last_seen: null,
          note: null,
          editable: false,
        },
        {
          key: 'share:guest',
          name: 'demo',
          virtual_ipv4: '10.144.9.2',
          fixed_ipv4: null,
          online: true,
          kind: 'friend',
          is_self: true,
          removable: false,
          friend_username: 'demo',
          share_state: 'active',
          os: null,
          version: null,
          last_seen: null,
          note: null,
          editable: false,
        },
      ],
    },
    // 防御性演示：即使响应夹带只读共享本不该返回的字段，界面也必须隐藏。
    'room-view-1': {
      can_manage: false,
      members: [
        {
          key: 'share:view-1',
          name: '陈默的只读设备',
          virtual_ipv4: '10.144.9.9',
          fixed_ipv4: '10.144.9.9',
          online: true,
          kind: 'friend',
          removable: false,
          friend_username: '陈默',
          share_state: 'active',
          share_access: 'view',
          os: 'Windows 11',
          version: '2.7.1',
          last_seen: '2026-12-16T08:00:00Z',
          note: '仅房主可见的备注',
          editable: true,
        },
      ],
    },
  };
  const MOCK_ROOM_MEMBER_LIMIT = 5;

  /** 与中心席位口径一致：官方成员与可连接共享计入，只读共享和待确认申请不计入。 */
  function mockRoomSeatCount(view: CenterRoomMembersState): number {
    return view.members.filter((member) => {
      if (member.kind === 'request') return false;
      if (member.kind === 'device' || member.friend_user_id == null) return true;
      return (
        member.share_access === 'connect' &&
        (member.share_state === 'active' || member.share_state === 'pending')
      );
    }).length;
  }

  /** 邀请码（demo）：列表不含明文，明文只留在创建响应里。 */
  const DEMO_GUEST_CODE = '9F8E-7D6C-5B4A-3928-1706-F5E4';
  /** 需要房主确认的邀请码：兑换后只出现一张「等待确认」的房间卡。 */
  const DEMO_PENDING_CODE = '8A7B-6C5D-4E3F-2A1B-0C9D-8E7F';
  /** 首次兑换模拟设备尚未完成中心注册，用于验证前端自动重试。 */
  const DEMO_REGISTERING_CODE = '7A6B-5C4D-3E2F-1A0B-9C8D-7E6F';
  let mockInviteSeq = 1;
  let mockRegisteringRedeemAttempted = false;
  let mockRoomInvites: Record<string, CenterRoomInviteState[]> = {
    'room-demo-1': [
      {
        invite_id: 'invite-demo-1',
        network_id: 'room-demo-1',
        max_uses: 3,
        used_count: 1,
        expires_at: Math.floor(BOOT / 1000) + 86_400,
        revoked: false,
        requires_approval: true,
        created_at: Math.floor(BOOT / 1000) - 3_600,
      },
    ],
  };
  const mockInviteCodes: Record<string, string> = {
    'invite-demo-1': 'B1A2-C3D4-E5F6-7890-ABCD-EF12',
  };
  /** 邀请码使用记录（demo）：一条已生效、一条待确认。 */
  let mockInviteUses: Record<string, CenterRoomInviteUseState[]> = {
    'invite-demo-1': [
      {
        username: 'demo',
        device_name: '演示笔记本',
        status: 'active',
        created_at: Math.floor(BOOT / 1000) - 3_000,
        updated_at: Math.floor(BOOT / 1000) - 2_400,
        share_state: 'active',
      },
      {
        username: 'lin',
        device_name: '办公电脑',
        status: 'pending',
        created_at: Math.floor(BOOT / 1000) - 600,
        updated_at: Math.floor(BOOT / 1000) - 600,
        share_state: 'pending',
      },
    ],
  };
  /** demo 中邀请码兑换出的共享，吊销邀请码时一并撤销。 */
  let mockInviteShares: Record<string, string[]> = {
    'invite-demo-1': ['11111111-2222-3333-4444-555555555555'],
  };

  /** 通知中心（demo）：好友申请、共享房间与系统提示各一条。 */
  let mockNotifications: NotificationItem[] = [
    {
      id: 5,
      at_ms: BOOT - 30_000,
      level: 'warn',
      kind: 'room_sync_failed',
      title: '房间配置同步失败',
      body: '「演示房间」有 1 台设备配置下发失败，可在成员面板重试。',
      target_page: 'center',
      target_id: 'room-demo-1',
      read: false,
    },
    {
      id: 4,
      at_ms: BOOT - 60_000,
      level: 'info',
      kind: 'room_request',
      title: '新的房间加入申请',
      body: '「演示房间」有 1 个加入申请等待确认。',
      target_page: 'center',
      target_id: 'room-demo-1',
      read: false,
    },
    {
      id: 3,
      at_ms: BOOT - 120_000,
      level: 'info',
      kind: 'friend_request',
      title: '收到联系人申请',
      body: '周野 申请添加你为联系人。',
      target_page: 'friends',
      target_id: '1',
      read: false,
    },
    {
      id: 2,
      at_ms: BOOT - 3_600_000,
      level: 'info',
      kind: 'room_invited',
      title: '收到房间邀请',
      body: '周野 邀请你加入「周野的测试间」。',
      target_page: 'center',
      target_id: 'room-friend-1',
      read: false,
    },
    {
      id: 1,
      at_ms: BOOT - 7_200_000,
      level: 'info',
      kind: 'system',
      title: '通知中心已启用',
      body: '房间申请、联系人变更与运行组件状态将在此汇总。',
      target_page: null,
      target_id: null,
      read: true,
    },
  ];

  /** 我的设备（demo）：本机 + 一台在线 + 一台离线。 */
  let mockDevices: CenterDeviceState[] = [
    {
      key: mockCenter.machine_id,
      name: '办公电脑',
      alias: '办公电脑',
      hostname: 'demo-pc',
      os: 'Windows 11 26100',
      version: '2.7.1',
      online: true,
      is_self: true,
      last_seen_time: new Date(BOOT).toISOString(),
      rooms: [
        {
          network_id: 'room-demo-1',
          display_name: '演示房间',
          virtual_ipv4: '10.144.1.1',
          kind: 'member',
        },
        {
          network_id: 'room-friend-1',
          display_name: '周野的测试间',
          virtual_ipv4: '10.144.9.2',
          kind: 'shared',
        },
      ],
    },
    {
      key: '018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e22',
      name: '周野的笔记本',
      alias: null,
      hostname: 'zhouye-laptop',
      os: 'Ubuntu 24.04',
      version: '2.7.1',
      online: true,
      is_self: false,
      last_seen_time: new Date(BOOT - 60_000).toISOString(),
      rooms: [
        {
          network_id: 'room-demo-1',
          display_name: '演示房间',
          virtual_ipv4: '10.144.1.2',
          kind: 'member',
        },
      ],
    },
    {
      key: '018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e33',
      name: '旧办公终端',
      alias: null,
      hostname: 'old-desktop',
      os: 'Windows 10 19045',
      version: '2.7.1',
      online: false,
      is_self: false,
      last_seen_time: new Date(BOOT - 86_400_000).toISOString(),
      rooms: [],
    },
  ];

  /** 已封禁设备（demo）：封禁操作会往这里追加。 */
  let mockBlockedDevices: CenterBlockedDeviceState[] = [];

  const notificationsView = (): NotificationsState => {
    const items = [...mockNotifications].sort((a, b) => b.at_ms - a.at_ms);
    return {
      unread: items.filter((n) => !n.read).length,
      total: items.length,
      items,
    };
  };

  /** 好友与申请（demo）。 */
  let mockFriends: CenterFriendsState = {
    friends: [
      {
        user_id: 101,
        username: '陈默',
        online: true,
        device_count: 2,
        shared_rooms: [
          {
            network_id: 'room-demo-1',
            display_name: '演示房间',
            state: 'active',
            access: 'connect',
          },
        ],
      },
      {
        user_id: 102,
        username: '林一',
        online: false,
        device_count: 1,
        shared_rooms: [],
      },
    ],
    incoming: [
      {
        request_id: 1,
        user_id: 103,
        username: '周野',
        message: '申请加入共享组网',
        created_at: Math.floor(BOOT / 1000),
      },
    ],
    outgoing: [],
  };


  /** 全局设置只活在内存里；DEMO 重启后回到默认值。 */
  let mockSettings: SettingsView = {
    auto_start: false,
    resume_on_launch: true,
    auto_connect: true,
    log_retain_days: 14,
    base_dir: '~/.bintier',
    app_version: 'b1.0.0',
    platform: 'windows',
    default_kernel_version: '2.7.1',
  };


  const call = async <T,>(name: string, args?: Record<string, unknown>): Promise<T> => {

    switch (name) {
      case 'system_info':
        return {
          app_version: 'b1.0.0',
          platform: 'windows',
          base_dir: '~/.bintier',
          elevated: false,
          secret_strength: 'os_protected',
          default_kernel_version: '2.7.1',
          recommended_kernel_version: '2.7.1',
          kernel_download_enabled: false,
          instance_count: 0,
          running_count: 0,
        } as T;

      case 'center_status':
      case 'center_restore':
        return { ...mockCenter } as T;

      case 'center_profile': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const ownedRooms = mockCenterRooms.filter((room) => !room.shared).length;
        const maxRooms = 5;
        return {
          username: mockCenter.username ?? '',
          is_admin: true,
          registered_at: '2026-03-18 09:30:00',
          owned_rooms: ownedRooms,
          effective_max_owned_rooms: maxRooms,
          room_remaining: Math.max(0, maxRooms - ownedRooms),
          room_limit_source: 'tier',
          tier: {
            tier_id: 'plus',
            name: 'Plus',
            description: '面向日常协作的进阶组网权益',
            max_owned_rooms: maxRooms,
            max_room_members: 30,
            allow_all_server_groups: false,
            upload_bps: null,
            download_bps: null,
            quota_bytes: null,
            quota_period: null,
          },
          tier_expires_at: 1_830_000_000,
          server_groups: mockCenterServerGroups.map((group) => ({ ...group })),
        } as T;
      }

      case 'center_register':
      case 'center_login': {
        const input = (args?.input ?? {}) as {
          username?: string;
          password?: string;
          rememberLogin?: boolean;
        };
        const username = (input.username ?? '').trim();
        const password = input.password ?? '';
        if (!username) throw new Error('B1010: 中心账号不能为空');
        if (password.length < 6) throw new Error('B1010: 密码至少 6 位');
        mockCenterPassword = password;
        const rememberLogin = input.rememberLogin === true;
        writeStored(rememberKey, rememberLogin ? '1' : null);
        writeStored(usernameKey, rememberLogin ? username : null);
        const now = Math.floor(Date.now() / 1000);
        mockSecuritySessions = [
          {
            id: `sess-demo-${++mockSessionSeq}`,
            label: '演示设备',
            current: true,
            created_at: now,
            last_seen: now,
          },
          {
            id: 'sess-demo-other',
            label: '备用工作站',
            current: false,
            created_at: now - 86_400,
            last_seen: now - 3_600,
          },
        ];
        mockSecurityLogins = [
          {
            ts: mockStamp(),
            action: name === 'center_register' ? 'auth.register' : 'auth.login',
            result: 'ok',
          },
          ...mockSecurityLogins,
        ].slice(0, 20);
        mockCenter = {
          ...mockCenter,
          logged_in: true,
          username,
          running: false,
          pid: undefined,
          rpc_port: 0,
          state_label: '未连接',
          health_label: '未连接',
          needs_admin: false,
          remember_login: rememberLogin,
        };
        return { ...mockCenter } as T;
      }

      case 'center_logout':
        writeStored(rememberKey, null);
        writeStored(usernameKey, null);
        mockCenter = {
          ...mockCenter,
          logged_in: false,
          running: false,
          pid: undefined,
          rpc_port: 0,
          state_label: '未连接',
          health_label: '未连接',
          needs_admin: false,
          remember_login: false,
        };
        return { ...mockCenter } as T;

      case 'center_connect':
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        if (denyElevation) {
          mockCenter = {
            ...mockCenter,
            running: false,
            pid: undefined,
            rpc_port: 0,
            state_label: '未连接',
            health_label: 'TUN 内核未启动（待授权或虚拟网卡异常）',
            needs_admin: true,
          };
          return { ...mockCenter } as T;
        }
        mockHistoryStoppedAt = null;
        mockCenter = {
          ...mockCenter,
          running: true,
          pid: 4242,
          rpc_port: 15890,
          state_label: '已连接',
          health_label: '正常',
          needs_admin: false,
        };
        return { ...mockCenter } as T;

      case 'center_disconnect':
        if (mockCenter.running) mockHistoryStoppedAt = Date.now();
        mockCenter = {
          ...mockCenter,
          running: false,
          pid: undefined,
          rpc_port: 0,
          state_label: '未连接',
          health_label: '未连接',
          needs_admin: false,
        };
        return { ...mockCenter } as T;

      case 'center_network':
        return (mockCenter.running
          ? {
              ...mockCenterNetwork,
              peers: mockCenterNetwork.peers.map((p) => ({ ...p })),
              rooms: mockCenterNetwork.rooms.map((r) => ({
                ...r,
                peers: r.peers.map((p) => ({ ...p })),
              })),
            }
          : {
              peer_count: 0,
              peers: [],
              rx_bytes: 0,
              tx_bytes: 0,
              sampled: false,
              peers_sampled: false,
              traffic_sampled: false,
              rooms: [],
            }) as T;

      case 'center_history': {
        const hours = Math.min(
          24,
          Math.max(1, Math.round(Number(args?.hours ?? 24) || 24)),
        );
        if (!mockCenter.logged_in) {
          return {
            hours,
            rooms: [],
            points: [],
            events: [],
            events_connected: 0,
            events_disconnected: 0,
            events_truncated: false,
          } as T;
        }
        for (const r of mockCenterRooms) {
          if (r.joined) mockHistoryRooms.add(r.network_name);
        }
        const rooms = Array.from(mockHistoryRooms);
        const requested = typeof args?.room === 'string' ? args.room : null;
        const room =
          requested && rooms.includes(requested) ? requested : (rooms[0] ?? null);
        const now = Date.now();
        // 断开组网后曲线到断开时刻为止，并补一条中断事件，与真实采样一致。
        const end = mockCenter.running ? now : (mockHistoryStoppedAt ?? now);
        const pointsByRoom = new Map(
          rooms.map((r) => [r, mockCenterHistory(r, hours, end)] as const),
        );
        const points = room ? (pointsByRoom.get(room) ?? []) : [];
        const events = room
          ? mockCenterHistoryEvents(room, hours, end, mockCenter.running)
          : [];
        return {
          hours,
          room: room ?? undefined,
          rooms: rooms.map((r) => {
            const pts = pointsByRoom.get(r) ?? [];
            return {
              room: r,
              samples: pts.length,
              last_ms: pts.at(-1)?.at_ms ?? now,
            };
          }),
          points,
          events,
          events_connected: events.filter((e) => e.kind === 'connected').length,
          events_disconnected: events.filter((e) => e.kind === 'disconnected').length,
          events_truncated: false,
        } as T;
      }

      case 'center_rooms':
        return (mockCenter.logged_in
          ? mockCenterRooms.map((r) => ({ ...r }))
          : []) as T;

      case 'center_server_groups':
        return (mockCenter.logged_in
          ? mockCenterServerGroups.map((g) => ({ ...g }))
          : []) as T;

      case 'center_devices':
        return (mockCenter.logged_in
          ? mockDevices.map((d) => ({
              ...d,
              rooms: d.rooms.map((r) => ({ ...r })),
            }))
          : []) as T;

      case 'center_device_rename': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const key = String(args?.machineId ?? '');
        const alias = String(args?.alias ?? '').trim();
        if (alias.length > 64 || /[\u0000-\u001f\u007f]/.test(alias)) {
          throw new Error('B1010: 设备名称不合法');
        }
        const device = mockDevices.find((d) => d.key === key);
        if (!device) throw new Error('B1008: 设备不存在');
        device.alias = alias || null;
        device.name = alias || device.hostname || '未命名设备';
        return undefined as T;
      }

      case 'center_device_remove': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const key = String(args?.machineId ?? '');
        if (key === mockCenter.machine_id) {
          throw new Error('B1010: 不能移除或封禁当前正在使用的设备');
        }
        const device = mockDevices.find((d) => d.key === key);
        if (!device) throw new Error('B1008: 设备不存在');
        if (args?.block === true) {
          mockBlockedDevices = [
            {
              key,
              hostname: device.hostname ?? device.name,
              blocked_time: new Date().toISOString(),
              attempt_count: 0,
              last_attempt_time: null,
            },
            ...mockBlockedDevices,
          ];
        }
        mockDevices = mockDevices.filter((d) => d.key !== key);
        return undefined as T;
      }

      case 'center_blocked_devices':
        return (mockCenter.logged_in
          ? mockBlockedDevices.map((d) => ({ ...d }))
          : []) as T;

      case 'center_device_unblock': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const key = String(args?.machineId ?? '');
        if (!mockBlockedDevices.some((d) => d.key === key)) {
          throw new Error('B1008: 该设备不在封禁列表中');
        }
        mockBlockedDevices = mockBlockedDevices.filter((d) => d.key !== key);
        return undefined as T;
      }

      case 'center_security': {
        if (!mockCenter.logged_in) {
          return { sessions: [], logins: [] } as T;
        }
        const now = Math.floor(Date.now() / 1000);
        mockSecuritySessions = mockSecuritySessions.map((s) =>
          s.current ? { ...s, last_seen: now } : s,
        );
        return {
          sessions: mockSecuritySessions.map((s) => ({ ...s })),
          logins: mockSecurityLogins.map((l) => ({ ...l })),
        } as T;
      }

      case 'center_password_change': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const current = String(args?.currentPassword ?? '');
        const next = String(args?.newPassword ?? '');
        if (current !== mockCenterPassword) {
          throw new Error('B1010: 当前密码不正确');
        }
        if (next.length < 6 || next.length > 128) {
          throw new Error('B1010: 新密码长度必须为 6..=128 位');
        }
        if (next === current) {
          throw new Error('B1010: 新密码不能与当前密码相同');
        }
        mockCenterPassword = next;
        const revoked = mockSecuritySessions.filter((s) => !s.current).length;
        mockSecuritySessions = mockSecuritySessions.filter((s) => s.current);
        return revoked as T;
      }

      case 'center_session_revoke': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.sessionId ?? '');
        const target = mockSecuritySessions.find((s) => s.id === id);
        if (!target) throw new Error('B1008: 会话不存在或已下线');
        if (target.current) {
          throw new Error('B1010: 不能下线当前设备，请直接退出登录');
        }
        mockSecuritySessions = mockSecuritySessions.filter((s) => s.id !== id);
        return undefined as T;
      }

      case 'center_sessions_revoke_others': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const revoked = mockSecuritySessions.filter((s) => !s.current).length;
        mockSecuritySessions = mockSecuritySessions.filter((s) => s.current);
        return revoked as T;
      }

      case 'center_services':
        return (mockCenter.logged_in
          ? mockCenterServices.map(serviceWithRoom)
          : []) as T;

      case 'center_service_create': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const input = mockServiceDraft(args?.input as CenterServiceInputState);
        const now = Math.floor(Date.now() / 1000);
        const service: CenterServiceState = {
          id: `svc-demo-${++mockServiceSeq}`,
          network_id: input.networkId,
          room_name: null,
          name: input.name,
          kind: input.kind as CenterServiceState['kind'],
          host: input.host,
          port: input.port,
          username: input.username,
          note: input.note,
          created_at: now,
          updated_at: now,
        };
        mockCenterServices = [service, ...mockCenterServices];
        return serviceWithRoom(service) as T;
      }

      case 'center_service_update': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.serviceId ?? '');
        const input = mockServiceDraft(args?.input as CenterServiceInputState);
        const index = mockCenterServices.findIndex((s) => s.id === id);
        if (index < 0) throw new Error('B1008: 服务不存在');
        const updated: CenterServiceState = {
          ...mockCenterServices[index],
          network_id: input.networkId,
          name: input.name,
          kind: input.kind as CenterServiceState['kind'],
          host: input.host,
          port: input.port,
          username: input.username,
          note: input.note,
          updated_at: Math.floor(Date.now() / 1000),
        };
        mockCenterServices = mockCenterServices.map((s) =>
          s.id === id ? updated : s,
        );
        return serviceWithRoom(updated) as T;
      }

      case 'center_service_delete': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.serviceId ?? '');
        if (!mockCenterServices.some((s) => s.id === id)) {
          throw new Error('B1008: 服务不存在');
        }
        mockCenterServices = mockCenterServices.filter((s) => s.id !== id);
        return null as T;
      }

      case 'center_service_open': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.serviceId ?? '');
        const service = mockCenterServices.find((s) => s.id === id);
        if (!service) throw new Error('B1008: 服务不存在');
        if (service.kind === 'custom') {
          throw new Error('B1010: 自定义服务请用「复制地址」');
        }
        const address = mockServiceAddress(service);
        if (service.kind === 'rdp') return `已打开远程桌面 ${address}` as T;
        if (service.kind === 'ssh') {
          return `已在新终端连接 ssh ${service.username ? `${service.username}@` : ''}${service.host}` as T;
        }
        if (service.kind === 'smb') {
          return `已在资源管理器打开 \\\\${service.host}` as T;
        }
        return `已在浏览器打开 ${mockServiceCopyText(service)}` as T;
      }

      case 'center_service_copy': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.serviceId ?? '');
        const service = mockCenterServices.find((s) => s.id === id);
        if (!service) throw new Error('B1008: 服务不存在');
        return mockServiceCopyText(service) as T;
      }

      case 'center_room_members': {
        if (!mockCenter.logged_in) throw { code: 'B1009', message: '请先登录中心' };
        const id = String(args?.networkId ?? '');
        const view = mockRoomMembers[id];
        return {
          can_manage: view?.can_manage ?? false,
          members: (view?.members ?? []).map((m) => ({ ...m })),
        } as T;
      }

      case 'center_room_invites': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        return (mockRoomInvites[id] ?? []).map((i) => ({ ...i })) as T;
      }

      case 'center_room_share_resync': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const networkId = String(args?.networkId ?? '');
        let synced = 0;
        const view = mockRoomMembers[networkId];
        if (view) {
          view.members = view.members.map((m) => {
            if (m.share_state !== 'pending' || !m.sync_failed) return m;
            synced += 1;
            return {
              ...m,
              sync_failed: false,
              share_state: 'active',
              online: true,
              virtual_ipv4: m.virtual_ipv4 ?? '10.144.1.6',
            };
          });
        }
        mockCenterRooms = mockCenterRooms.map((r) =>
          r.network_id === networkId ? { ...r, sync_failed_count: 0 } : r,
        );
        return { synced, sync_errors: 0 } as T;
      }

      case 'center_room_invite_uses': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const inviteId = String(args?.inviteId ?? '');
        return (mockInviteUses[inviteId] ?? []).map((u) => ({ ...u })) as T;
      }

      case 'center_room_invite_create': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const networkId = String(args?.networkId ?? '');
        const expiresHours = Math.max(1, Math.min(168, Number(args?.expiresHours ?? 24)));
        const maxUses = Math.max(1, Math.min(50, Number(args?.maxUses ?? 1)));
        const requiresApproval = args?.requiresApproval !== false;
        const now = Math.floor(Date.now() / 1000);
        const invite: CenterRoomInviteState = {
          invite_id: `invite-demo-${++mockInviteSeq}`,
          network_id: networkId,
          max_uses: maxUses,
          used_count: 0,
          expires_at: now + expiresHours * 3600,
          revoked: false,
          requires_approval: requiresApproval,
          created_at: now,
        };
        const code = Array.from(
          { length: 24 },
          () => '0123456789ABCDEF'[Math.floor(Math.random() * 16)],
        )
          .join('')
          .match(/.{4}/g)!
          .join('-');
        mockInviteCodes[invite.invite_id] = code;
        mockRoomInvites = {
          ...mockRoomInvites,
          [networkId]: [invite, ...(mockRoomInvites[networkId] ?? [])],
        };
        return { invite: { ...invite }, code } as CenterCreatedRoomInviteState as T;
      }

      case 'center_room_invite_revoke': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const networkId = String(args?.networkId ?? '');
        const inviteId = String(args?.inviteId ?? '');
        // 与服务端一致：吊销时撤销由它产生的共享，待确认申请同时退回名额。
        const shares = mockInviteShares[inviteId] ?? [];
        let refunded = 0;
        if (shares.length > 0) {
          const view = mockRoomMembers[networkId];
          if (view) {
            const remaining = view.members.filter((m) => {
              const hit = !!m.share_id && shares.includes(m.share_id);
              if (hit && m.share_state === 'requested') refunded += 1;
              return !hit;
            });
            mockRoomMembers[networkId] = { ...view, members: remaining };
          }
          delete mockInviteShares[inviteId];
        }
        mockRoomInvites = {
          ...mockRoomInvites,
          [networkId]: (mockRoomInvites[networkId] ?? []).map((i) =>
            i.invite_id === inviteId
              ? {
                  ...i,
                  revoked: true,
                  used_count: Math.max(i.used_count - refunded, 0),
                }
              : i,
          ),
        };
        if (refunded > 0) {
          mockCenterRooms = mockCenterRooms.map((r) =>
            r.network_id === networkId
              ? {
                  ...r,
                  pending_request_count: Math.max(
                    (r.pending_request_count ?? 0) - refunded,
                    0,
                  ),
                }
              : r,
          );
        }
        return undefined as T;
      }

      case 'center_room_invite_redeem': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        let code = String(args?.code ?? '')
          .trim()
          .toUpperCase()
          .replace(/[\s-]/g, '');
        if (code === DEMO_REGISTERING_CODE.replace(/-/g, '')) {
          if (!mockRegisteringRedeemAttempted) {
            mockRegisteringRedeemAttempted = true;
            throw new Error('本机尚未连接过中心，请先连接一次后再兑换');
          }
          code = DEMO_GUEST_CODE.replace(/-/g, '');
        }
        if (code === DEMO_PENDING_CODE.replace(/-/g, '')) {
          let room = mockCenterRooms.find((r) => r.network_id === 'room-pending-demo');
          if (!room) {
            room = {
              network_id: 'room-pending-demo',
              display_name: '周野的协作间',
              network_name: '',
              networking_method: '',
              virtual_cidr: null,
              virtual_ipv4: null,
              member_count: 0,
              online_member_count: 0,
              joined: false,
              shared: true,
              invited: true,
              owner_username: '周野',
              share_state: 'requested',
              share_access: 'connect',
            };
            mockCenterRooms = [...mockCenterRooms, room];
            mockRoomMembers['room-pending-demo'] = { can_manage: false, members: [] };
          }
          return { ...room } as T;
        }
        if (code === DEMO_GUEST_CODE.replace(/-/g, '')) {
          let room = mockCenterRooms.find((r) => r.network_id === 'room-invited-demo');
          if (!room) {
            room = {
              network_id: 'room-invited-demo',
              display_name: '林可的协作间',
              network_name: 'linke-demo',
              networking_method: 'manual',
              virtual_cidr: '10.144.12.0/24',
              virtual_ipv4: '10.144.12.2',
              member_count: 0,
              online_member_count: 0,
              joined: true,
              shared: true,
              invited: true,
              owner_username: '林可',
              share_state: 'active',
            };
            mockCenterRooms = [...mockCenterRooms, room];
            mockRoomMembers['room-invited-demo'] = {
              can_manage: false,
              members: [
                {
                  key: 'device:linke',
                  name: '林可',
                  virtual_ipv4: '10.144.12.1',
                  online: true,
                  kind: 'device',
                  removable: false,
                },
                {
                  key: 'share:me',
                  name: 'demo',
                  virtual_ipv4: '10.144.12.2',
                  online: true,
                  kind: 'invite',
                  is_self: true,
                  removable: false,
                  share_state: 'active',
                },
              ],
            };
          }
          return { ...room } as T;
        }
        for (const [inviteId, value] of Object.entries(mockInviteCodes)) {
          if (value.replace(/-/g, '') !== code) continue;
          const invite = Object.values(mockRoomInvites)
            .flat()
            .find((i) => i.invite_id === inviteId);
          if (!invite || invite.revoked || invite.expires_at <= Date.now() / 1000) {
            throw new Error('B1008: 邀请码不存在或已失效');
          }
          throw new Error('B1010: 不能兑换自己房间的邀请码');
        }
        throw new Error('B1008: 邀请码不存在或已失效');
      }

      case 'center_room_share_approve': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        const shareId = String(args?.shareId ?? '');
        const view = mockRoomMembers[id];
        if (!view?.can_manage) throw new Error('B1011: 只有房主可以处理申请');
        const member = view.members.find((m) => m.share_id === shareId);
        if (!member) {
          throw new Error('B1010: 申请不存在或已经处理');
        }
        if (member.kind !== 'request') {
          // 已通过但下发失败：再次调用只重试同步。
          if (member.share_state !== 'pending') {
            throw new Error('B1010: 申请不存在或已经处理');
          }
          mockRoomMembers[id] = {
            ...view,
            members: view.members.map((m) =>
              m.share_id === shareId
                ? {
                    ...m,
                    share_state: 'active',
                    virtual_ipv4: m.virtual_ipv4 ?? '10.144.1.7',
                  }
                : m,
            ),
          };
          return 0 as T;
        }
        const seatCount = mockRoomSeatCount(view);
        if (seatCount >= MOCK_ROOM_MEMBER_LIMIT) {
          throw {
            code: 'B1010',
            message: `该房间最多可容纳 ${MOCK_ROOM_MEMBER_LIMIT} 名成员（含房主设备），当前已有 ${seatCount} 名`,
            hint: '',
          };
        }
        mockRoomMembers[id] = {
          ...view,
          members: view.members.map((m) =>
            m.share_id === shareId
              ? {
                  ...m,
                  kind: 'invite',
                  // 真实 approve 在响应前已完成同步，返回 0 错误即已加入。
                  share_state: 'active',
                  virtual_ipv4: '10.144.1.6',
                  removable: true,
                }
              : m,
          ),
        };
        // 共享设备不计入官方成员数；通过申请只改变待确认计数。
        mockCenterRooms = mockCenterRooms.map((r) =>
          r.network_id === id
            ? {
                ...r,
                pending_request_count: Math.max(
                  (r.pending_request_count ?? 0) - 1,
                  0,
                ),
              }
            : r,
        );
        const alreadyMapped = Object.values(mockInviteShares).some((shares) =>
          shares.includes(shareId),
        );
        if (!alreadyMapped) {
          const approvalInvite = (mockRoomInvites[id] ?? []).find(
            (i) => i.requires_approval && !i.revoked,
          );
          if (approvalInvite) {
            mockInviteShares[approvalInvite.invite_id] = [
              ...(mockInviteShares[approvalInvite.invite_id] ?? []),
              shareId,
            ];
          }
        }
        return 0 as T;
      }

      case 'center_room_share_reject': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        const shareId = String(args?.shareId ?? '');
        const view = mockRoomMembers[id];
        if (!view?.can_manage) throw new Error('B1011: 只有房主可以处理申请');
        if (!view.members.some((m) => m.share_id === shareId && m.kind === 'request')) {
          throw new Error('B1010: 申请不存在或已经处理');
        }
        mockRoomMembers[id] = {
          ...view,
          members: view.members.filter((m) => m.share_id !== shareId),
        };
        mockCenterRooms = mockCenterRooms.map((r) =>
          r.network_id === id
            ? {
                ...r,
                pending_request_count: Math.max(
                  (r.pending_request_count ?? 0) - 1,
                  0,
                ),
              }
            : r,
        );
        // 与服务端一致：拒绝后邀请名额退回。
        let refundedInvite: string | null = null;
        for (const [inviteId, shares] of Object.entries(mockInviteShares)) {
          if (shares.includes(shareId)) {
            refundedInvite = inviteId;
            mockInviteShares[inviteId] = shares.filter((s) => s !== shareId);
          }
        }
        if (refundedInvite) {
          const target = refundedInvite;
          mockRoomInvites = {
            ...mockRoomInvites,
            [id]: (mockRoomInvites[id] ?? []).map((i) =>
              i.invite_id === target
                ? { ...i, used_count: Math.max(i.used_count - 1, 0) }
                : i,
            ),
          };
        }
        return undefined as T;
      }

      case 'list_notifications':
        return notificationsView() as T;

      case 'notification_summary': {
        const view = notificationsView();
        return { unread: view.unread, total: view.total } as T;
      }

      case 'mark_notifications_read': {
        const ids = args?.ids as number[] | undefined;
        mockNotifications = mockNotifications.map((n) => ({
          ...n,
          read: n.read || !ids || ids.includes(n.id),
        }));
        return notificationsView() as T;
      }

      case 'clear_notifications': {
        const removed = mockNotifications.length;
        mockNotifications = [];
        return { removed, unread: 0, total: 0 } as T;
      }

      case 'refresh_notifications':
        return notificationsView() as T;

      case 'center_room_create': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const name = String(args?.displayName ?? '').trim();
        if (!name) throw new Error('B1010: 房间名不能为空');
        const groupId = String(args?.serverGroupId ?? '').trim();
        if (!groupId) throw new Error('B1010: 创建房间必须选择一个可用的服务器组');
        const group = mockCenterServerGroups.find((g) => g.group_id === groupId);
        if (!group) throw new Error('B1010: 服务器组不存在');
        if (!group.available) {
          throw new Error('B1010: 该服务器组暂无可用的 EasyTier 服务器节点');
        }
        const seq = mockCenterRooms.length + 1;
        const room: CenterRoomState = {
          network_id: `room-demo-${seq}`,
          display_name: name,
          network_name: `bintier-demo-${seq}`,
          networking_method: 'manual',
          virtual_cidr: `10.144.${Math.min(seq + 1, 254)}.0/24`,
          member_count: 1,
          online_member_count: mockCenter.running ? 1 : 0,
          joined: true,
          friend_share_count: 0,
          friend_share_online_count: 0,
          server_group: {
            group_id: group.group_id,
            name: group.name,
            enabled_node_count: group.enabled_node_count,
            available: group.available,
          },
        };
        mockCenterRooms = [...mockCenterRooms, room];
        return { ...room } as T;
      }

      case 'center_room_join':
      case 'center_room_leave': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        const found = mockCenterRooms.find((r) => r.network_id === id);
        if (!found) throw new Error('B1008: 房间不存在');
        if (found.shared) {
          if (name === 'center_room_join') {
            if (found.share_access === 'view') {
              throw new Error('B1010: 这是只读共享，不能加入组网');
            }
            throw new Error('B1010: 好友共享房间会自动下发，无需手动加入');
          }
          mockCenterRooms = mockCenterRooms.filter((r) => r.network_id !== id);
          return { ...found, joined: false } as unknown as T;
        }
        const joined = name === 'center_room_join';
        mockCenterRooms = mockCenterRooms.map((r) =>
          r.network_id === id
            ? {
                ...r,
                joined,
                member_count: Math.max(joined ? 1 : 0, r.member_count + (joined ? 1 : -1)),
                online_member_count: joined && mockCenter.running ? 1 : 0,
              }
            : r,
        );
        return { ...mockCenterRooms.find((r) => r.network_id === id)! } as T;
      }

      case 'center_room_rename': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        const name = String(args?.displayName ?? '').trim();
        if (!name) throw new Error('B1010: 房间名不能为空');
        if (Array.from(name).length > 40 || /[\u0000-\u001f\u007f]/.test(name)) {
          throw new Error('B1010: 房间名需为 1..=40 个可见字符');
        }
        const found = mockCenterRooms.find((r) => r.network_id === id && !r.shared);
        if (!found) throw new Error('B1008: 房间不存在');
        mockCenterRooms = mockCenterRooms.map((r) =>
          r.network_id === id ? { ...r, display_name: name } : r,
        );
        for (const device of mockDevices) {
          device.rooms = device.rooms.map((r) =>
            r.network_id === id ? { ...r, display_name: name } : r,
          );
        }
        return { ...mockCenterRooms.find((r) => r.network_id === id)! } as T;
      }

      case 'center_room_rotate_secret': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        const room = mockCenterRooms.find((r) => r.network_id === id && !r.shared);
        if (!room) throw new Error('B1008: 房间不存在');
        return {
          reconnect_required: room.joined && mockCenter.running,
          shares_synced: room.friend_share_count ?? 0,
          share_errors: 0,
        } as T;
      }

      case 'center_room_delete': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        const found = mockCenterRooms.find((r) => r.network_id === id && !r.shared);
        if (!found) throw new Error('B1008: 房间不存在');
        mockCenterRooms = mockCenterRooms.filter((r) => r.network_id !== id);
        delete mockRoomMembers[id];
        delete mockRoomInvites[id];
        for (const device of mockDevices) {
          device.rooms = device.rooms.filter((r) => r.network_id !== id);
        }
        return null as T;
      }

      case 'center_room_member_update': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        const key = String(args?.memberKey ?? '');
        const view = mockRoomMembers[id];
        if (!view?.can_manage) throw new Error('B1011: 只有房主可以编辑成员');
        const target = view.members.find((m) => m.key === key);
        if (!target || target.kind === 'request') {
          throw new Error('B1008: 成员不存在');
        }
        if (target.editable === false) {
          throw new Error('B1010: 该成员不允许编辑');
        }
        const hasIp = Object.prototype.hasOwnProperty.call(args ?? {}, 'virtualIpv4');
        const hasNote = Object.prototype.hasOwnProperty.call(args ?? {}, 'note');
        if (!hasIp && !hasNote) throw new Error('B1010: 请至少修改一项成员信息');
        let nextIp = target.fixed_ipv4 ?? null;
        let nextNote = target.note ?? null;
        if (hasIp) {
          const raw = String((args as Record<string, unknown>).virtualIpv4 ?? '').trim();
          if (!raw) {
            nextIp = null;
          } else {
            const octets = raw.split('.');
            if (
              octets.length !== 4 ||
              octets.some((part) => !/^\d{1,3}$/.test(part) || Number(part) > 255)
            ) {
              throw new Error('B1010: 虚拟 IP 格式不正确，请填写 IPv4 地址');
            }
            const last = Number(octets[3]);
            if (!raw.startsWith('10.144.1.') || last <= 1 || last >= 255) {
              throw new Error('B1010: 不能使用网络地址、网关地址或广播地址');
            }
            if (
              view.members.some(
                (m) => m.key !== key && m.virtual_ipv4 === raw,
              )
            ) {
              throw {
                code: 'B1010',
                message: '该虚拟 IP 已被房间内其他成员占用',
                hint: '',
              };
            }
            nextIp = raw;
          }
        }
        if (hasNote) {
          const raw = String((args as Record<string, unknown>).note ?? '').trim();
          if (Array.from(raw).length > 60) {
            throw new Error('B1010: 备注需为 1..=60 个可见字符');
          }
          nextNote = raw || null;
        }
        let effectiveIp = target.virtual_ipv4 ?? null;
        if (hasIp) {
          if (nextIp) {
            effectiveIp = nextIp;
          } else {
            const used = new Set(
              view.members
                .filter((m) => m.key !== key)
                .map((m) => m.virtual_ipv4)
                .filter(Boolean),
            );
            effectiveIp =
              Array.from({ length: 200 }, (_, i) => `10.144.1.${i + 4}`).find(
                (ip) => !used.has(ip),
              ) ?? effectiveIp;
          }
        }
        const nextMembers = view.members.map((m) =>
          m.key === key
            ? {
                ...m,
                fixed_ipv4: nextIp,
                virtual_ipv4: effectiveIp,
                note: nextNote,
              }
            : m,
        );
        mockRoomMembers[id] = { ...view, members: nextMembers };
        return { sync_errors: target.sync_failed ? 1 : 0 } as T;
      }

      case 'center_room_member_remove': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const id = String(args?.networkId ?? '');
        const key = String(args?.memberKey ?? '');
        const view = mockRoomMembers[id];
        if (!view?.can_manage) throw new Error('B1011: 只有房主可以移出成员');
        const member = view.members.find((m) => m.key === key);
        if (!member) throw new Error('B1008: 成员不存在');
        if (member.kind === 'friend' || member.friend_user_id != null) {
          throw new Error('B1010: 共享成员请使用撤销共享');
        }
        if (member.is_self || !member.removable) {
          throw new Error('B1011: 不能移出这台设备');
        }
        mockRoomMembers[id] = {
          ...view,
          members: view.members.filter((m) => m.key !== key),
        };
        mockCenterRooms = mockCenterRooms.map((r) =>
          r.network_id === id
            ? {
                ...r,
                member_count: Math.max(0, r.member_count - 1),
                online_member_count: Math.max(
                  0,
                  r.online_member_count - (member.online ? 1 : 0),
                ),
              }
            : r,
        );
        return null as T;
      }

      case 'center_friends':
        return JSON.parse(JSON.stringify(mockFriends)) as T;

      case 'center_friend_add': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const username = String(args?.username ?? '').trim();
        if (!username) throw new Error('B1010: 账号名称不能为空');
        if (username === mockCenter.username) throw new Error('B1011: 不能添加自己为好友');
        if (mockFriends.friends.some((f) => f.username === username)) {
          throw new Error('B1011: 你们已经是好友');
        }
        if (
          mockFriends.outgoing.some((r) => r.username === username) ||
          mockFriends.incoming.some((r) => r.username === username)
        ) {
          throw new Error('B1011: 已有一条待处理的好友申请');
        }
        mockFriends = {
          ...mockFriends,
          outgoing: [
            ...mockFriends.outgoing,
            {
              request_id: Date.now(),
              user_id: 900 + mockFriends.outgoing.length,
              username,
              message: null,
              created_at: Math.floor(Date.now() / 1000),
            },
          ],
        };
        return JSON.parse(JSON.stringify(mockFriends)) as T;
      }

      case 'center_friend_respond': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const requestId = Number(args?.requestId ?? 0);
        const accept = Boolean(args?.accept);
        const req = mockFriends.incoming.find((r) => r.request_id === requestId);
        if (!req) throw new Error('B1008: 好友申请不存在');
        mockFriends = {
          ...mockFriends,
          incoming: mockFriends.incoming.filter((r) => r.request_id !== requestId),
          friends: accept
            ? [
                ...mockFriends.friends,
                {
                  user_id: req.user_id,
                  username: req.username,
                  online: false,
                  device_count: 0,
                  shared_rooms: [],
                },
              ]
            : mockFriends.friends,
        };
        return JSON.parse(JSON.stringify(mockFriends)) as T;
      }

      case 'center_friend_remove': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const userId = Number(args?.friendUserId ?? 0);
        const friend = mockFriends.friends.find((f) => f.user_id === userId);
        mockFriends = {
          ...mockFriends,
          friends: mockFriends.friends.filter((f) => f.user_id !== userId),
        };
        if (friend) {
          const sharedIds = new Set(friend.shared_rooms.map((r) => r.network_id));
          mockCenterRooms = mockCenterRooms
            .filter((r) => !(r.shared && r.owner_username === friend.username))
            .map((r) =>
              sharedIds.has(r.network_id)
                ? {
                    ...r,
                    friend_share_count: Math.max(0, (r.friend_share_count ?? 1) - 1),
                  }
                : r,
            );
        }
        return JSON.parse(JSON.stringify(mockFriends)) as T;
      }

      case 'center_room_share': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const networkId = String(args?.networkId ?? '');
        const friendUserId = Number(args?.friendUserId ?? 0);
        const access = args?.access === 'view' ? 'view' : 'connect';
        const friend = mockFriends.friends.find((f) => f.user_id === friendUserId);
        const room = mockCenterRooms.find((r) => r.network_id === networkId && !r.shared);
        if (!friend) throw new Error('B1008: 好友不存在');
        if (!room) throw new Error('B1008: 房间不存在');
        if (friend.device_count === 0) {
          throw new Error('B1011: 对方暂无可用设备，请对方先连接中心');
        }
        const existing = friend.shared_rooms.find((r) => r.network_id === networkId);
        if (!existing) {
          mockFriends = {
            ...mockFriends,
            friends: mockFriends.friends.map((f) =>
              f.user_id === friendUserId
                ? {
                    ...f,
                    shared_rooms: [
                      ...f.shared_rooms,
                      {
                        network_id: networkId,
                        display_name: room.display_name,
                        state: 'active',
                        access,
                      },
                    ],
                  }
                : f,
            ),
          };
          mockCenterRooms = mockCenterRooms.map((r) =>
            r.network_id === networkId
              ? {
                  ...r,
                  friend_share_count: (r.friend_share_count ?? 0) + 1,
                  friend_share_online_count:
                    (r.friend_share_online_count ?? 0) + (friend.online ? 1 : 0),
                }
              : r,
          );
        } else if (existing.access !== access) {
          mockFriends = {
            ...mockFriends,
            friends: mockFriends.friends.map((f) =>
              f.user_id === friendUserId
                ? {
                    ...f,
                    shared_rooms: f.shared_rooms.map((r) =>
                      r.network_id === networkId ? { ...r, access } : r,
                    ),
                  }
                : f,
            ),
          };
        }
        return JSON.parse(JSON.stringify(mockFriends)) as T;
      }

      case 'center_room_unshare': {
        if (!mockCenter.logged_in) throw new Error('B1009: 请先登录中心');
        const networkId = String(args?.networkId ?? '');
        const friendUserId = Number(args?.friendUserId ?? 0);
        const friend = mockFriends.friends.find((f) => f.user_id === friendUserId);
        mockFriends = {
          ...mockFriends,
          friends: mockFriends.friends.map((f) =>
            f.user_id === friendUserId
              ? {
                  ...f,
                  shared_rooms: f.shared_rooms.filter((r) => r.network_id !== networkId),
                }
              : f,
          ),
        };
        mockCenterRooms = mockCenterRooms.map((r) =>
          r.network_id === networkId
            ? {
                ...r,
                friend_share_count: Math.max(0, (r.friend_share_count ?? 1) - 1),
                friend_share_online_count: Math.max(
                  0,
                  (r.friend_share_online_count ?? 0) - (friend?.online ? 1 : 0),
                ),
              }
            : r,
        );
        // 撤销共享后成员行也要消失，和真实服务端保持一致。
        const view = mockRoomMembers[networkId];
        if (view) {
          for (const m of view.members) {
            if (m.friend_user_id !== friendUserId || !m.share_id) continue;
            for (const [inviteId, shares] of Object.entries(mockInviteShares)) {
              if (shares.includes(m.share_id)) {
                mockInviteShares[inviteId] = shares.filter(
                  (s) => s !== m.share_id,
                );
              }
            }
          }
          mockRoomMembers[networkId] = {
            ...view,
            members: view.members.filter(
              (m) => m.friend_user_id !== friendUserId,
            ),
          };
        }
        return JSON.parse(JSON.stringify(mockFriends)) as T;
      }

      case 'run_diagnostics': {
        const checks: DiagnosticCheckState[] = [];
        const add = (
          id: string,
          title: string,
          status: DiagnosticStatus,
          detail: string,
          hint?: string,
          action?: DiagnosticCheckState['action'],
        ) => checks.push({ id, title, status, detail, hint, action });

        add('client', '客户端', 'ok', 'b1.0.0 · windows');
        add(
          'elevation',
          '管理员权限',
          'warn',
          '当前为普通权限；进入房间时会按需请求管理员授权以启动 TUN 虚拟网卡',
          '在房间页确认系统授权即可，无需重启客户端',
          'elevate',
        );
        add('secret_store', '密钥保护', 'ok', '登录令牌由系统凭据保护');
        add('kernel', '运行组件', 'ok', '已安装 EasyTier 2.7.1');
        add('kernel_default', '默认运行组件', 'ok', '默认使用 EasyTier 2.7.1');

        if (mockCenter.logged_in) {
          add('center_session', '中心账号', 'ok', `已登录 ${mockCenter.username}`);
          add('center_live', '中心服务', 'ok', '中心服务响应正常');
          add('device_registered', '设备登记', 'ok', '本机已在中心登记');
        } else {
          add(
            'center_session',
            '中心账号',
            'fail',
            '尚未登录中心，无法组网',
            '登录中心后再运行一次诊断',
            'login',
          );
          add('center_live', '中心服务', 'skip', '未登录中心，跳过连通性检查');
          add('device_registered', '设备登记', 'skip', '未登录中心，跳过设备登记检查');
        }

        if (!mockCenter.logged_in) {
          add('network', '组网连接', 'skip', '未登录中心，跳过组网检查');
          add('virtual_ip', '虚拟 IP', 'skip', '未登录中心，跳过组网检查');
          add('room_state', '房间运行态', 'skip', '未登录中心，跳过组网检查');
        } else if (!mockCenter.running) {
          add(
            'network',
            '组网连接',
            'fail',
            '组网未连接',
            '在「组网」页点「连接组网」',
            'open_center',
          );
          add('virtual_ip', '虚拟 IP', 'skip', '组网未运行，跳过虚拟 IP 检查');
          add('room_state', '房间运行态', 'skip', '组网未运行，跳过房间检查');
        } else {
          add('network', '组网连接', 'ok', '组网内核运行中');
          const ip = mockCenterNetwork.virtual_ipv4;
          if (ip) {
            add('virtual_ip', '虚拟 IP', 'ok', `已获得虚拟 IP ${ip}`);
          } else {
            add(
              'virtual_ip',
              '虚拟 IP',
              'warn',
              '尚未取得虚拟 IP',
              '内核可能仍在启动，稍等片刻后重新检查',
              'retry',
            );
          }
          const roomCount = mockCenterNetwork.rooms.length;
          add(
            'room_state',
            '房间运行态',
            roomCount > 0 ? 'ok' : 'warn',
            roomCount > 0
              ? `${roomCount} 个房间运行态采样正常`
              : '已连接，但暂无运行中的房间',
            roomCount > 0 ? undefined : '去「组网」创建或加入一个房间',
            roomCount > 0 ? undefined : 'open_center',
          );
        }

        const summary = { ok: 0, warn: 0, fail: 0, skip: 0 };
        for (const c of checks) summary[c.status] += 1;
        const tag: Record<DiagnosticStatus, string> = {
          ok: '正常',
          warn: '提醒',
          fail: '异常',
          skip: '跳过',
        };
        const lines = checks.flatMap((c) => [
          `[${tag[c.status]}] ${c.title}：${c.detail}`,
          ...(c.hint ? [`  建议：${c.hint}`] : []),
        ]);
        lines.push(
          `结论：正常 ${summary.ok} 项，提醒 ${summary.warn} 项，异常 ${summary.fail} 项，跳过 ${summary.skip} 项`,
        );
        return {
          generated_at_ms: Date.now(),
          summary,
          checks,
          report_text: lines.join('\n'),
        } as DiagnosticReportState as T;
      }

      case 'export_diagnostics':
        return {
          path: '~/.bintier/diagnostics/bintier-diag-demo.zip',
          files: 14,
          bytes: 48213,
        } as unknown as T;

      case 'open_diagnostics_dir':
        return null as unknown as T;

      case 'open_logs_dir':
        return null as unknown as T;

      case 'get_settings':
        // 默认内核跟着内核列表走，避免设置页和内核页各说一套。
        return {
          ...mockSettings,
          default_kernel_version: kernels.find((k) => k.is_default)?.version ?? '2.7.1',
        } as T;

      case 'update_settings': {
        const input = (args?.input ?? {}) as {
          autoStart?: boolean;
          resumeOnLaunch?: boolean;
          autoConnect?: boolean;
          logRetainDays?: number;
        };
        if (input.autoStart !== undefined) mockSettings.auto_start = input.autoStart;
        if (input.resumeOnLaunch !== undefined)
          mockSettings.resume_on_launch = input.resumeOnLaunch;
        if (input.autoConnect !== undefined)
          mockSettings.auto_connect = input.autoConnect;
        if (input.logRetainDays !== undefined)
          mockSettings.log_retain_days = Math.max(1, input.logRetainDays);
        return call('get_settings', args) as T;
      }

      case 'list_kernels':
        return kernels.map((k) => ({ ...k })) as unknown as T;

      case 'import_kernel': {
        const input = (args?.input ?? {}) as Record<string, unknown>;
        const version = String(input.version ?? '0.0.0');
        if (version !== '2.7.1') {
          throw { code: 'E1005', message: '客户端固定使用 EasyTier 2.7.1' };
        }
        const k = {
          version,
          supported: true,
          channel: 'local',
          origin: 'local',
          os: 'windows',
          arch: 'x86_64',
          installed_at: new Date().toISOString().replace(/\.\d{3}Z$/, 'Z'),
          is_stable: false,
          modified: false,
          capability_count: 0,
          capabilities: [],
          limits: [],
          core_path: String(input.corePath ?? ''),
          cli_path: String(input.cliPath ?? ''),
        } as KernelView;
        const i = kernels.findIndex((x) => x.version === version);
        if (i >= 0) kernels[i] = k;
        else kernels.push(k);
        return { ...k } as unknown as T;
      }

      case 'verify_kernel': {
        const version = String(args?.version ?? '');
        return {
          version,
          ok: true,
          core_ok: true,
          cli_ok: true,
          expected_core: '',
          actual_core: '',
          expected_cli: '',
          actual_cli: '',
        } as unknown as T;
      }

      case 'probe_kernel': {
        const version = String(args?.version ?? '2.7.1');
        const foundK = kernels.find((k) => k.version === version) ?? kernels[0];
        if (!foundK) throw { code: 'B1004', message: `内核 ${version} 不存在` };
        return { ...foundK } as unknown as T;
      }

      case 'list_remote_kernels': {
        // 浏览器 DEMO：客户端固定只提供 2.7.1，installed 按本地列表实时算。
        const mk = (version: string, channel: string, size: number, days: number) => ({
          version,
          channel,
          tag: `v${version}`,
          published_at: isoAgo(1000 * 60 * 60 * 24 * days),
          asset_name: `easytier-windows-x86_64-v${version}.zip`,
          asset_size: size,
          download_url: `https://github.com/EasyTier/EasyTier/releases/download/v${version}/easytier-windows-x86_64-v${version}.zip`,
          html_url: `https://github.com/EasyTier/EasyTier/releases/tag/v${version}`,
          installed: kernels.some((k) => k.version === version),
        });
        return [mk('2.7.1', 'stable', 33_128_448, 24)] as unknown as T;
      }

      case 'download_kernel': {
        const input = (args?.input ?? {}) as Record<string, unknown>;
        const version = String(input.version ?? '');
        const known = ['2.7.1'];
        if (!known.includes(version)) {
          throw { code: 'E1001', message: `版本 ${version} 不在远端目录里` };
        }
        const k = {
          version,
          supported: true,
          channel: 'stable',
          origin: 'downloaded',
          os: 'windows',
          arch: 'x86_64',
          installed_at: new Date().toISOString().replace(/\.\d{3}Z$/, 'Z'),
          is_stable: true,
          modified: false,
          capability_count: 80,
          capabilities: ['rpc-portal-whitelist', 'disable-env-parsing'],
          limits: ['no-checksum-vs-upstream'],
          core_path: `~/.bintier/kernels/easytier-${version}/core.exe`,
          cli_path: `~/.bintier/kernels/easytier-${version}/cli.exe`,
          used_by: [],
          is_default: false,
        } as KernelView;
        const i = kernels.findIndex((x) => x.version === version);
        if (i >= 0) kernels[i] = k;
        else kernels.push(k);
        // DEMO：模拟 33MB 下载在 ~2.5 秒内跑完，进度条有东西可看。
        if (dlTimer !== undefined) window.clearInterval(dlTimer);
        const total = 33_128_448;
        let dl = 0;
        dlTimer = window.setInterval(() => {
          dl += total / 14;
          if (dl >= total) {
            window.clearInterval(dlTimer);
            dlTimer = undefined;
            progressHandler?.({ stage: '解压中…', downloaded: total, total, percent: 100 });
            window.setTimeout(
              () => progressHandler?.({ stage: '导入中…', downloaded: total, total, percent: 100 }),
              350,
            );
            return;
          }
          progressHandler?.({
            stage: '下载中…',
            downloaded: Math.floor(dl),
            total,
            percent: (dl / total) * 100,
          });
        }, 180);
        return { ...k } as unknown as T;
      }

      case 'set_default_kernel': {
        const version = String(args?.version ?? '');
        if (!kernels.some((x) => x.version === version)) {
          throw { code: 'E1001', message: `内核 ${version} 未安装` };
        }
        for (const k of kernels) k.is_default = k.version === version;
        return { default_kernel_version: version } as unknown as T;
      }

      case 'uninstall_kernel': {
        const version = String(args?.version ?? '');
        const k = kernels.find((x) => x.version === version);
        if (!k) throw { code: 'E1001', message: `内核 ${version} 未安装` };
        if (k.origin === 'bundled') {
          throw { code: 'E3001', message: '随包内核不可卸载' };
        }
        if (k.is_default) {
          throw { code: 'E3001', message: `内核 ${version} 是默认内核，先切换默认` };
        }
        if ((k.used_by?.length ?? 0) > 0) {
          throw { code: 'E3001', message: `被实例占用：${k.used_by!.join('、')}` };
        }
        kernels.splice(kernels.indexOf(k), 1);
        return [...kernels] as unknown as T;
      }

      case 'restart_elevated':
      // 浏览器 DEMO 无 UAC：假装成功并标记已提权。
      case 'hide_main_window':
      case 'quit_and_stop_all':
        // 浏览器没有托盘/关窗流程，这两个命令只会在误调用时到达，安全返回。
        return null as unknown as T;

      default:
        throw { code: 'B1006', message: `未知命令 ${name}` };
    }
  };

  return {
    demo: true,
    call,
    listen: async (_handler: (e: AppEvent) => void) => {
      // 中心化界面用轮询刷新，不再有本地实例事件流。
      return () => {};
    },
    onCloseAsk: async () => () => {
      /* 浏览器没有关窗流程，事件永远不会发。 */
    },
    onKernelProgress: async (handler: (p: KernelProgress) => void) => {
      progressHandler = handler;
      return () => {
        if (progressHandler === handler) progressHandler = null;
      };
    },
  };
}
