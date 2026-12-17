// 与后端通信的唯一入口。
//
// 两种运行形态：
// 1. **Tauri**（生产）：走 `invoke` / `listen`，不做本地 HTTP —— 从根上不存
//    「任意网页 fetch 127.0.0.1 就能关掉你的 VPN」这个问题（方案 §7.3）。
// 2. **浏览器**（`npm run dev` 单独看界面）：走 `mock.ts` 的内部实现，1Hz 造数据。
//    这条路径只是为了能在没有 MSVC 的机器上把界面看出来，不模拟任何内核行为。

import type {
  AppEvent,
  CenterAuthInput,
  CenterCreatedRoomInviteState,
  CenterBlockedDeviceState,
  CenterDeviceState,
  CenterFriendsState,
  CenterHistoryState,
  CenterNetworkState,
  CenterProfileState,
  CenterRotateSecretState,
  CenterShareResyncState,
  CenterSecurityState,
  CenterRoomInviteUseState,
  CenterRoomInviteState,
  CenterRoomMemberUpdateState,
  CenterRoomMembersState,
  CenterRoomState,
  CenterServerGroupState,
  CenterServiceInputState,
  CenterServiceState,
  ClearNotificationsState,
  DiagnosticReportState,
  DiagnosticsView,
  DownloadKernelInput,
  ImportKernelInput,
  IpcError,
  KernelProgress,
  KernelView,
  NotificationSummaryState,
  NotificationsState,
  CenterState,
  RemoteKernelView,
  SettingsView,
  SystemView,
  UpdateSettingsInput,
  VerifyView,
} from './types';
import { createMockBridge } from './mock';

export const EVENT_CHANNEL = 'bintier://event';
/** 点 X 后桌面壳发来的询问事件：前端据此弹「最小化 / 退出」对话框。 */
export const CLOSE_ASK_EVENT = 'bintier://close-ask';
/** 内核下载进度事件：阶段 + 字节数，内核中心画进度条。 */
export const KERNEL_PROGRESS_EVENT = 'bintier://kernel-progress';

export interface Bridge {
  call<T>(name: string, args?: Record<string, unknown>): Promise<T>;
  listen(handler: (event: AppEvent) => void): Promise<() => void>;
  /** 订阅关窗询问事件。浏览器 mock 永远不会触发，返回空退订。 */
  onCloseAsk(handler: () => void): Promise<() => void>;
  /** 订阅内核下载进度。mock 模式模拟推进，见 `mock.ts`。 */
  onKernelProgress(handler: (progress: KernelProgress) => void): Promise<() => void>;
  /** `true` 表示正在跑 mock（界面右上角会显示 DEMO 角标）。 */
  readonly demo: boolean;
}

/** 判断是否运行在 Tauri webview 里。Tauri 2 注入 `__TAURI_INTERNALS__`。 */
export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

async function makeTauriBridge(): Promise<Bridge> {
  const [{ invoke }, { listen }] = await Promise.all([
    import('@tauri-apps/api/core'),
    import('@tauri-apps/api/event'),
  ]);

  return {
    demo: false,
    call: <T,>(name: string, args?: Record<string, unknown>) => invoke<T>(name, args),
    listen: async (handler) => {
      const un = await listen<AppEvent>(EVENT_CHANNEL, (e) => handler(e.payload));
      return un;
    },
    onCloseAsk: async (handler) => {
      const un = await listen<null>(CLOSE_ASK_EVENT, () => handler());
      return un;
    },
    onKernelProgress: async (handler) => {
      const un = await listen<KernelProgress>(KERNEL_PROGRESS_EVENT, (e) => handler(e.payload));
      return un;
    },
  };
}

let cached: Promise<Bridge> | null = null;

export function getBridge(): Promise<Bridge> {
  if (!cached) {
    cached = isTauri() ? makeTauriBridge() : Promise.resolve(createMockBridge());
  }
  return cached;
}

// ---------------------------------------------------------------------------
// 类型化的命令封装。名字必须与 `bin_ipc::COMMANDS` 完全一致 ——
// 改错一个字母就会在运行时收到 B1006「未知命令」，而不是编译错误。
// ---------------------------------------------------------------------------

export const api = {
  systemInfo: () => call<SystemView>('system_info'),
  /** 中心会话状态。返回里没有服务器地址。 */
  centerStatus: () => call<CenterState>('center_status'),
  /** 启动时向中心校验已保存会话；校验通过前不会进入主界面。 */
  centerRestore: () => call<CenterState>('center_restore'),
  /** 当前账号的个人资料与等级权益。 */
  centerProfile: () => call<CenterProfileState>('center_profile'),
  /** 注册中心账号并自动登录。 */
  centerRegister: (input: CenterAuthInput) =>
    call<CenterState>('center_register', { input }),
  /** 登录中心；未登录时后端拒绝组网。 */
  centerLogin: (input: CenterAuthInput) => call<CenterState>('center_login', { input }),
  centerLogout: () => call<CenterState>('center_logout'),
  /** 连接中心：只使用中心下发的服务器组网。 */
  centerConnect: () => call<CenterState>('center_connect'),
  centerDisconnect: () => call<CenterState>('center_disconnect'),
  /** 中心组网运行态：网络名 / 虚拟 IP / 节点 / 流量（服务器已脱敏）。 */
  centerNetwork: () => call<CenterNetworkState>('center_network'),
  /** 本机采样的房间延迟 / 流量历史（最近 hours 小时）。 */
  centerHistory: (hours: number, room?: string | null) =>
    call<CenterHistoryState>('center_history', { hours, room: room ?? null }),
  /** 当前账号的登录会话与最近登录记录。 */
  centerSecurity: () => call<CenterSecurityState>('center_security'),
  /** 修改密码；返回被顺带下线的其他会话数。当前会话保留。 */
  centerPasswordChange: (currentPassword: string, newPassword: string) =>
    call<number>('center_password_change', { currentPassword, newPassword }),
  /** 下线指定的其他登录会话。 */
  centerSessionRevoke: (sessionId: string) =>
    call<void>('center_session_revoke', { sessionId }),
  /** 下线当前账号的其他全部会话。 */
  centerSessionsRevokeOthers: () =>
    call<number>('center_sessions_revoke_others'),
  /** 我的房间列表（只含展示字段，不含对等入口与密钥）。 */
  centerRooms: () => call<CenterRoomState[]>('center_rooms'),
  /** 当前账号的设备（含所在房间，不含接入地址）。 */
  centerDevices: () => call<CenterDeviceState[]>('center_devices'),
  /** 移除或封禁设备；当前设备不能在这里操作。 */
  centerDeviceRemove: (machineId: string, block: boolean) =>
    call<void>('center_device_remove', { machineId, block }),
  /** 当前账号被封禁的设备。 */
  centerBlockedDevices: () =>
    call<CenterBlockedDeviceState[]>('center_blocked_devices'),
  /** 解除设备封禁。 */
  centerDeviceUnblock: (machineId: string) =>
    call<void>('center_device_unblock', { machineId }),
  /** 重命名设备；空字符串恢复默认名称。 */
  centerDeviceRename: (machineId: string, alias: string) =>
    call<void>('center_device_rename', { machineId, alias }),
  /** 我的服务快捷入口（只含访问参数）。 */
  centerServices: () => call<CenterServiceState[]>('center_services'),
  /** 新增服务快捷入口，绑定本人创建的房间。 */
  centerServiceCreate: (input: CenterServiceInputState) =>
    call<CenterServiceState>('center_service_create', { input }),
  /** 修改服务快捷入口。 */
  centerServiceUpdate: (serviceId: string, input: CenterServiceInputState) =>
    call<CenterServiceState>('center_service_update', { serviceId, input }),
  /** 删除服务快捷入口。 */
  centerServiceDelete: (serviceId: string) =>
    call<void>('center_service_delete', { serviceId }),
  /** 用系统客户端打开服务（地址从中心取回，前端不透传主机名）。 */
  centerServiceOpen: (serviceId: string) =>
    call<string>('center_service_open', { serviceId }),
  /** 服务的复制文本（http URL / ssh 命令 / UNC 路径等）。 */
  centerServiceCopy: (serviceId: string) =>
    call<string>('center_service_copy', { serviceId }),
  /** 客户端可选择的服务器组（只含安全展示字段）。 */
  centerServerGroups: () =>
    call<CenterServerGroupState[]>('center_server_groups'),
  /** 创建房间并自动加入本机；必须绑定服务器组，入口与密钥由中心决定。 */
  centerRoomCreate: (displayName: string, serverGroupId: string) =>
    call<CenterRoomState>('center_room_create', { displayName, serverGroupId }),
  /** 加入房间。 */
  centerRoomJoin: (networkId: string) =>
    call<CenterRoomState>('center_room_join', { networkId }),
  /** 退出房间（幂等）；好友共享房间会在这里撤销共享。 */
  centerRoomLeave: (networkId: string) =>
    call<CenterRoomState>('center_room_leave', { networkId }),
  /** 重命名房间（房主专属，只改展示名）。 */
  centerRoomRename: (networkId: string, displayName: string) =>
    call<CenterRoomState>('center_room_rename', { networkId, displayName }),
  /** 删除房间（房主专属；好友共享会被一并撤销）。 */
  centerRoomDelete: (networkId: string) =>
    call<void>('center_room_delete', { networkId }),
  /** 轮换房间网络密钥；返回共享重下发结果与是否需要重连。 */
  centerRoomRotateSecret: (networkId: string) =>
    call<CenterRotateSecretState>('center_room_rotate_secret', { networkId }),
  /** 把设备成员移出房间；共享成员用 centerRoomUnshare。 */
  centerRoomMemberRemove: (networkId: string, memberKey: string) =>
    call<void>('center_room_member_remove', { networkId, memberKey }),
  /** 房主更新成员固定虚拟 IP / 备注；空字符串表示恢复自动 / 清除备注。 */
  centerRoomMemberUpdate: (
    networkId: string,
    memberKey: string,
    patch: { virtualIpv4?: string; note?: string },
  ) =>
    call<CenterRoomMemberUpdateState>('center_room_member_update', {
      networkId,
      memberKey,
      ...patch,
    }),
  /** 房间成员：官方成员 + 好友共享；房主可移除官方成员或撤销共享。 */
  centerRoomMembers: (networkId: string) =>
    call<CenterRoomMembersState>('center_room_members', { networkId }),
  /** 房主重试同步房间内下发失败的共享。 */
  centerRoomShareResync: (networkId: string) =>
    call<CenterShareResyncState>('center_room_share_resync', { networkId }),
  /** 房主的邀请码列表（不含明文）。 */
  centerRoomInvites: (networkId: string) =>
    call<CenterRoomInviteState[]>('center_room_invites', { networkId }),
  /** 房主查看某个邀请码的使用记录（不含机器标识）。 */
  centerRoomInviteUses: (networkId: string, inviteId: string) =>
    call<CenterRoomInviteUseState[]>('center_room_invite_uses', { networkId, inviteId }),
  /** 生成邀请码：明文只在返回值里出现一次。 */
  centerRoomInviteCreate: (
    networkId: string,
    expiresHours: number,
    maxUses: number,
    requiresApproval: boolean,
  ) =>
    call<CenterCreatedRoomInviteState>('center_room_invite_create', {
      networkId,
      expiresHours,
      maxUses,
      requiresApproval,
    }),
  /** 吊销邀请码（同时移出由它加入的设备）。 */
  centerRoomInviteRevoke: (networkId: string, inviteId: string) =>
    call<void>('center_room_invite_revoke', { networkId, inviteId }),
  /** 用邀请码加入房间。 */
  centerRoomInviteRedeem: (code: string) =>
    call<CenterRoomState>('center_room_invite_redeem', { code }),
  /** 房主通过一条加入申请，返回配置下发失败的设备数。 */
  centerRoomShareApprove: (networkId: string, shareId: string) =>
    call<number>('center_room_share_approve', { networkId, shareId }),
  /** 房主拒绝一条加入申请。 */
  centerRoomShareReject: (networkId: string, shareId: string) =>
    call<void>('center_room_share_reject', { networkId, shareId }),
  /** 通知中心：全部条目（新→旧）与未读数。 */
  notifications: () => call<NotificationsState>('list_notifications'),
  /** 轻量未读数。 */
  notificationSummary: () => call<NotificationSummaryState>('notification_summary'),
  /** 标记已读；不传 ids 表示全部已读。 */
  markNotificationsRead: (ids?: number[]) =>
    call<NotificationsState>('mark_notifications_read', { ids: ids ?? null }),
  /** 清空通知中心。 */
  clearNotifications: () => call<ClearNotificationsState>('clear_notifications'),
  /** 拉取好友申请与共享房间，更新通知后返回最新列表。 */
  refreshNotifications: () => call<NotificationsState>('refresh_notifications'),
  /** 好友、待处理申请与我共享给好友的房间。 */
  centerFriends: () => call<CenterFriendsState>('center_friends'),
  centerFriendAdd: (username: string) =>
    call<CenterFriendsState>('center_friend_add', { username }),
  centerFriendRespond: (requestId: number, accept: boolean) =>
    call<CenterFriendsState>('center_friend_respond', { requestId, accept }),
  centerFriendRemove: (friendUserId: number) =>
    call<CenterFriendsState>('center_friend_remove', { friendUserId }),
  centerRoomShare: (
    networkId: string,
    friendUserId: number,
    access: 'connect' | 'view' = 'connect',
  ) =>
    call<CenterFriendsState>('center_room_share', {
      networkId,
      friendUserId,
      access,
    }),
  centerRoomUnshare: (networkId: string, friendUserId: number) =>
    call<CenterFriendsState>('center_room_unshare', { networkId, friendUserId }),
  /** 设置页：全局开关 + 只读环境信息。 */
  settings: () => call<SettingsView>('get_settings'),
  /** 增量保存设置；返回保存后的完整设置。 */
  updateSettings: (input: UpdateSettingsInput) =>
    call<SettingsView>('update_settings', { input }),
  /** 导出诊断包（zip，不含密钥）。 */
  exportDiagnostics: () => call<DiagnosticsView>('export_diagnostics'),
  /** 运行连接诊断：逐项检查环境、运行组件、中心会话与组网状态。 */
  runDiagnostics: () => call<DiagnosticReportState>('run_diagnostics'),
  /** 在资源管理器里打开诊断包目录。 */
  openDiagnosticsDir: () => call<null>('open_diagnostics_dir'),
  /** 打开应用日志目录。 */
  openLogsDir: () => call<null>('open_logs_dir'),
  kernels: () => call<KernelView[]>('list_kernels'),
  importKernel: (input: ImportKernelInput) => call<KernelView>('import_kernel', { input }),
  verifyKernel: (version: string) => call<VerifyView>('verify_kernel', { version }),
  probeKernel: (version: string) => call<KernelView>('probe_kernel', { version }),
  /** 方 releases 可下载列表。会走网络，失败抛 `IpcError`。 */
  remoteKernels: () => call<RemoteKernelView[]>('list_remote_kernels'),
  /** 下载并安装指定版本（已装则覆盖重装）。 */
  downloadKernel: (input: DownloadKernelInput) => call<KernelView>('download_kernel', { input }),
  /** 设为全局默认内核（新建实例继承），返回刷新后的系统视图。 */
  setDefaultKernel: (version: string) => call<SystemView>('set_default_kernel', { version }),
  /** 卸载内核（bundled / 默认 / 被占用时拒绝），返回刷新后的内核列表。 */
  uninstallKernel: (version: string) => call<KernelView[]>('uninstall_kernel', { version }),
  /** 退出程序（与托盘菜单「退出」同一条路径：先停实例再退）。 */
  quitApp: () => call<null>('quit_app'),
  /** 关窗询问框：最小化到托盘（实例照跑）。 */
  hideMainWindow: () => call<null>('hide_main_window'),
  /** 关窗询问框：退出并关闭所有实例（优雅停止后退出）。 */
  quitAndStopAll: () => call<null>('quit_and_stop_all'),
};

async function call<T>(name: string, args?: Record<string, unknown>): Promise<T> {
  const bridge = await getBridge();
  return bridge.call<T>(name, args);
}

/** 取出结构化错误码（如 `E5001`）；非结构化错误返回 `null`。 */
export function errorCode(e: unknown): string | null {
  if (typeof e === 'object' && e !== null && 'code' in e) {
    return String((e as { code: unknown }).code);
  }
  return null;
}

/** 统一把 `IpcError` / 网络错误转成可展示的一句话。 */
export function errorText(e: unknown): string {
  if (typeof e === 'object' && e !== null && 'code' in e) {
    const err = e as { code: string; message?: string; hint?: string; detail?: string };
    const tail = err.hint ? ` — ${err.hint}` : '';
    return `${err.code} ${err.message ?? ''}${tail}`;
  }
  if (e instanceof Error) return e.message;
  return String(e);
}

/** 把任意异常收敛成结构化错误，供故障人话卡使用。 */
export function asIpcError(e: unknown): IpcError {
  if (typeof e === 'object' && e !== null && 'code' in e) {
    const err = e as Partial<IpcError> & { code: unknown };
    return {
      code: String(err.code),
      message: err.message ? String(err.message) : '',
      hint: err.hint ? String(err.hint) : '',
      detail: err.detail ? String(err.detail) : undefined,
    };
  }
  return {
    code: 'B1900',
    message: e instanceof Error ? e.message : String(e),
    hint: '重试一次；若持续出现请展开技术细节并导出日志',
  };
}

export async function updaterEnabled(): Promise<boolean> {
  if (!isTauri()) return false;
  return call<boolean>('updater_enabled');
}

export interface UpdateNotice {
  version: string;
  currentVersion: string;
  notes: string;
}

export async function checkForUpdate(): Promise<UpdateNotice | null> {
  const { check } = await import('@tauri-apps/plugin-updater');
  const update = await check();
  if (!update) return null;
  return {
    version: update.version,
    currentVersion: update.currentVersion,
    notes: update.body ?? '',
  };
}

export async function installUpdate(): Promise<void> {
  const { check } = await import('@tauri-apps/plugin-updater');
  const update = await check();
  if (!update) return;
  await update.downloadAndInstall();
}
