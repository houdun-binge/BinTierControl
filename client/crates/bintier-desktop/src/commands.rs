//! Tauri 命令层。
//!
//! 每个命令都是**三行以内**：取状态 → 调 `Backend` → 返回。所有判断都在
//! `bin-ipc` 里，这里一旦出现 `if`，说明语义放错了层。
//!
//! 约定：
//! - 返回值一律 `Result<T, IpcError>`，前端拿到的是 `{code, message, hint}`；
//! - 参数用 camelCase（Tauri 2 默认把 JS 的 `instanceId` 映射到 `instance_id`）；
//! - 不在这里 `spawn` 子进程、不在这里读磁盘。

use tauri::{Emitter, Manager, State};

use bin_config::ListenersSection;
use bin_ipc::{
    AclRuleView, AddServerInput, AddServiceInput, ApplyAclView, CenterAuthInput,
    CenterBlockedDeviceView, CenterCreatedRoomInviteView, CenterDeviceView, CenterFriendsView,
    CenterHistoryView,
    CenterNetworkView, CenterRoomInviteUseView, CenterRoomInviteView,
    CenterProfileView,
    CenterRoomMemberUpdateView, CenterRoomMembersView,
    CenterRoomView, CenterServerGroupView,
    CenterRotateSecretView, CenterSecurityView, CenterServiceInput,
    CenterShareResyncView,
    CenterServiceView, CenterView, ClearNotificationsView,
    CreateInstanceInput, DashboardView, DiagnosticReportView, DiagnosticsView, DownloadKernelInput,
    ImportKernelInput,
    InstanceDetailView, InstanceView, IpcError, KernelProgress, KernelView, LogTail,
    MemberInviteView, MemberView, MetricsView, NetworkView, NodeView, NotificationSummaryView,
    NotificationsView, PreflightReport, PurgeEventsView, RemoteKernelView, RoutesView, ServerView,
    ServiceView, SettingsView, ShareLinkView, SystemView, TopologyView, UpdateInstanceInput,
    UpdateServerInput, UpdateServiceInput, UpdateSettingsInput, UpsertAclRuleInput,
    UpsertMemberInput, UpsertNetworkInput, VerifyView,
};

use crate::AppState;

/// 通用入口：`name + JSON`，与 `bin_ipc::dispatch` 完全同一张表。
///
/// 类型化命令是糖；这条是兜底。前端新增一个按钮时如果忘了加薄壳，
/// 走这里也不会 404，且错误码与 CLI 一致。
#[tauri::command(async)]
pub fn dispatch_cmd(
    state: State<'_, AppState>,
    name: String,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, IpcError> {
    bin_ipc::dispatch(&state.backend, &name, args.unwrap_or_default())
}

// -- 系统 -------------------------------------------------------------------

#[tauri::command(async)]
pub fn system_info(state: State<'_, AppState>) -> Result<SystemView, IpcError> {
    state.backend.system_info()
}

// -- 中心会话 -----------------------------------------------------------------

#[tauri::command(async)]
pub fn center_status(state: State<'_, AppState>) -> Result<CenterView, IpcError> {
    state.backend.center_status()
}

#[tauri::command(async)]
pub fn center_restore(state: State<'_, AppState>) -> Result<CenterView, IpcError> {
    state.backend.center_restore()
}

#[tauri::command(async)]
pub fn center_profile(state: State<'_, AppState>) -> Result<CenterProfileView, IpcError> {
    state.backend.center_profile()
}

#[tauri::command(async)]
pub fn center_register(
    state: State<'_, AppState>,
    input: CenterAuthInput,
) -> Result<CenterView, IpcError> {
    state.backend.center_register(input)
}

#[tauri::command(async)]
pub fn center_login(
    state: State<'_, AppState>,
    input: CenterAuthInput,
) -> Result<CenterView, IpcError> {
    state.backend.center_login(input)
}

#[tauri::command(async)]
pub fn center_logout(state: State<'_, AppState>) -> Result<CenterView, IpcError> {
    state.backend.center_logout()
}

#[tauri::command(async)]
pub fn center_connect(state: State<'_, AppState>) -> Result<CenterView, IpcError> {
    state.backend.center_connect()
}

#[tauri::command(async)]
pub fn center_disconnect(state: State<'_, AppState>) -> Result<CenterView, IpcError> {
    state.backend.center_disconnect()
}

#[tauri::command(async)]
pub fn center_network(state: State<'_, AppState>) -> Result<CenterNetworkView, IpcError> {
    state.backend.center_network()
}

/// 本机采样的房间延迟 / 流量历史（最近 `hours` 小时）。
#[tauri::command(async)]
pub fn center_history(
    state: State<'_, AppState>,
    hours: u64,
    room: Option<String>,
) -> Result<CenterHistoryView, IpcError> {
    state.backend.center_history(hours, room.as_deref())
}

#[tauri::command(async)]
pub fn center_rooms(state: State<'_, AppState>) -> Result<Vec<CenterRoomView>, IpcError> {
    state.backend.center_rooms()
}

#[tauri::command(async)]
pub fn center_devices(
    state: State<'_, AppState>,
) -> Result<Vec<CenterDeviceView>, IpcError> {
    state.backend.center_devices()
}

#[tauri::command(async)]
pub fn center_device_rename(
    state: State<'_, AppState>,
    machine_id: String,
    alias: String,
) -> Result<(), IpcError> {
    state.backend.center_device_rename(&machine_id, &alias)
}

/// 当前账号的登录会话与最近登录记录。
#[tauri::command(async)]
pub fn center_device_remove(
    state: State<'_, AppState>,
    machine_id: String,
    block: bool,
) -> Result<(), IpcError> {
    state.backend.center_device_remove(&machine_id, block)
}

#[tauri::command(async)]
pub fn center_blocked_devices(
    state: State<'_, AppState>,
) -> Result<Vec<CenterBlockedDeviceView>, IpcError> {
    state.backend.center_blocked_devices()
}

#[tauri::command(async)]
pub fn center_device_unblock(
    state: State<'_, AppState>,
    machine_id: String,
) -> Result<(), IpcError> {
    state.backend.center_device_unblock(&machine_id)
}

/// 当前账号的登录会话与最近登录记录。
#[tauri::command(async)]
pub fn center_security(state: State<'_, AppState>) -> Result<CenterSecurityView, IpcError> {
    state.backend.center_security()
}

/// 修改密码；返回被顺带下线的其他会话数。
#[tauri::command(async)]
pub fn center_password_change(
    state: State<'_, AppState>,
    current_password: String,
    new_password: String,
) -> Result<u64, IpcError> {
    state
        .backend
        .center_password_change(&current_password, &new_password)
}

/// 下线指定的其他登录会话。
#[tauri::command(async)]
pub fn center_session_revoke(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), IpcError> {
    state.backend.center_session_revoke(&session_id)
}

/// 下线当前账号的其他全部会话。
#[tauri::command(async)]
pub fn center_sessions_revoke_others(state: State<'_, AppState>) -> Result<u64, IpcError> {
    state.backend.center_sessions_revoke_others()
}

#[tauri::command(async)]
pub fn center_server_groups(
    state: State<'_, AppState>,
) -> Result<Vec<CenterServerGroupView>, IpcError> {
    state.backend.center_server_groups()
}

#[tauri::command(async)]
pub fn center_room_create(
    state: State<'_, AppState>,
    display_name: String,
    server_group_id: String,
) -> Result<CenterRoomView, IpcError> {
    state
        .backend
        .center_room_create(&display_name, &server_group_id)
}

#[tauri::command(async)]
pub fn center_room_join(
    state: State<'_, AppState>,
    network_id: String,
) -> Result<CenterRoomView, IpcError> {
    state.backend.center_room_join(&network_id)
}

#[tauri::command(async)]
pub fn center_room_leave(
    state: State<'_, AppState>,
    network_id: String,
) -> Result<CenterRoomView, IpcError> {
    state.backend.center_room_leave(&network_id)
}

#[tauri::command(async)]
pub fn center_room_rename(
    state: State<'_, AppState>,
    network_id: String,
    display_name: String,
) -> Result<CenterRoomView, IpcError> {
    state.backend.center_room_rename(&network_id, &display_name)
}

#[tauri::command(async)]
pub fn center_room_delete(
    state: State<'_, AppState>,
    network_id: String,
) -> Result<(), IpcError> {
    state.backend.center_room_delete(&network_id)
}

/// 轮换房间网络密钥。新密钥不会返回客户端。
#[tauri::command(async)]
pub fn center_room_rotate_secret(
    state: State<'_, AppState>,
    network_id: String,
) -> Result<CenterRotateSecretView, IpcError> {
    state.backend.center_room_rotate_secret(&network_id)
}

#[tauri::command(async)]
pub fn center_room_member_remove(
    state: State<'_, AppState>,
    network_id: String,
    member_key: String,
) -> Result<(), IpcError> {
    state.backend.center_room_member_remove(&network_id, &member_key)
}

#[tauri::command(async)]
pub fn center_room_member_update(
    state: State<'_, AppState>,
    network_id: String,
    member_key: String,
    virtual_ipv4: Option<String>,
    note: Option<String>,
) -> Result<CenterRoomMemberUpdateView, IpcError> {
    state.backend.center_room_member_update(
        &network_id,
        &member_key,
        virtual_ipv4,
        note,
    )
}

#[tauri::command(async)]
pub fn center_services(
    state: State<'_, AppState>,
) -> Result<Vec<CenterServiceView>, IpcError> {
    state.backend.center_services()
}

#[tauri::command(async)]
pub fn center_service_create(
    state: State<'_, AppState>,
    input: CenterServiceInput,
) -> Result<CenterServiceView, IpcError> {
    state.backend.center_service_create(input)
}

#[tauri::command(async)]
pub fn center_service_update(
    state: State<'_, AppState>,
    service_id: String,
    input: CenterServiceInput,
) -> Result<CenterServiceView, IpcError> {
    state.backend.center_service_update(&service_id, input)
}

#[tauri::command(async)]
pub fn center_service_delete(
    state: State<'_, AppState>,
    service_id: String,
) -> Result<(), IpcError> {
    state.backend.center_service_delete(&service_id)
}

#[tauri::command(async)]
pub fn center_service_open(
    state: State<'_, AppState>,
    service_id: String,
) -> Result<String, IpcError> {
    state.backend.center_service_open(&service_id)
}

#[tauri::command(async)]
pub fn center_service_copy(
    state: State<'_, AppState>,
    service_id: String,
) -> Result<String, IpcError> {
    state.backend.center_service_copy(&service_id)
}

#[tauri::command(async)]
pub fn center_room_members(
    state: State<'_, AppState>,
    network_id: String,
) -> Result<CenterRoomMembersView, IpcError> {
    state.backend.center_room_members(&network_id)
}

#[tauri::command(async)]
pub fn center_room_invites(
    state: State<'_, AppState>,
    network_id: String,
) -> Result<Vec<CenterRoomInviteView>, IpcError> {
    state.backend.center_room_invites(&network_id)
}

#[tauri::command(async)]
pub fn center_room_share_resync(
    state: State<'_, AppState>,
    network_id: String,
) -> Result<CenterShareResyncView, IpcError> {
    state.backend.center_room_share_resync(&network_id)
}

#[tauri::command(async)]
pub fn center_room_invite_uses(
    state: State<'_, AppState>,
    network_id: String,
    invite_id: String,
) -> Result<Vec<CenterRoomInviteUseView>, IpcError> {
    state.backend.center_room_invite_uses(&network_id, &invite_id)
}

#[tauri::command(async)]
pub fn center_room_invite_create(
    state: State<'_, AppState>,
    network_id: String,
    expires_hours: i64,
    max_uses: i64,
    requires_approval: Option<bool>,
) -> Result<CenterCreatedRoomInviteView, IpcError> {
    state.backend.center_room_invite_create(
        &network_id,
        expires_hours,
        max_uses,
        requires_approval.unwrap_or(false),
    )
}

#[tauri::command(async)]
pub fn center_room_invite_revoke(
    state: State<'_, AppState>,
    network_id: String,
    invite_id: String,
) -> Result<(), IpcError> {
    state
        .backend
        .center_room_invite_revoke(&network_id, &invite_id)
}

#[tauri::command(async)]
pub fn center_room_invite_redeem(
    state: State<'_, AppState>,
    code: String,
) -> Result<CenterRoomView, IpcError> {
    state.backend.center_room_invite_redeem(&code)
}

#[tauri::command(async)]
pub fn center_room_share_approve(
    state: State<'_, AppState>,
    network_id: String,
    share_id: String,
) -> Result<usize, IpcError> {
    state
        .backend
        .center_room_share_approve(&network_id, &share_id)
}

#[tauri::command(async)]
pub fn center_room_share_reject(
    state: State<'_, AppState>,
    network_id: String,
    share_id: String,
) -> Result<(), IpcError> {
    state
        .backend
        .center_room_share_reject(&network_id, &share_id)
}

#[tauri::command(async)]
pub fn list_notifications(
    state: State<'_, AppState>,
) -> Result<NotificationsView, IpcError> {
    state.backend.notifications()
}

#[tauri::command(async)]
pub fn notification_summary(
    state: State<'_, AppState>,
) -> Result<NotificationSummaryView, IpcError> {
    state.backend.notification_summary()
}

#[tauri::command(async)]
pub fn mark_notifications_read(
    state: State<'_, AppState>,
    ids: Option<Vec<u64>>,
) -> Result<NotificationsView, IpcError> {
    state.backend.mark_notifications_read(ids)
}

#[tauri::command(async)]
pub fn clear_notifications(
    state: State<'_, AppState>,
) -> Result<ClearNotificationsView, IpcError> {
    state.backend.clear_notifications()
}

#[tauri::command(async)]
pub fn refresh_notifications(
    state: State<'_, AppState>,
) -> Result<NotificationsView, IpcError> {
    state.backend.refresh_notifications()
}

#[tauri::command(async)]
pub fn center_friends(state: State<'_, AppState>) -> Result<CenterFriendsView, IpcError> {
    state.backend.center_friends()
}

#[tauri::command(async)]
pub fn center_friend_add(
    state: State<'_, AppState>,
    username: String,
) -> Result<CenterFriendsView, IpcError> {
    state.backend.center_friend_add(&username)
}

#[tauri::command(async)]
pub fn center_friend_respond(
    state: State<'_, AppState>,
    request_id: i64,
    accept: bool,
) -> Result<CenterFriendsView, IpcError> {
    state.backend.center_friend_respond(request_id, accept)
}

#[tauri::command(async)]
pub fn center_friend_remove(
    state: State<'_, AppState>,
    friend_user_id: i64,
) -> Result<CenterFriendsView, IpcError> {
    state.backend.center_friend_remove(friend_user_id)
}

#[tauri::command(async)]
pub fn center_room_share(
    state: State<'_, AppState>,
    network_id: String,
    friend_user_id: i64,
    access: Option<String>,
) -> Result<CenterFriendsView, IpcError> {
    let access = access.unwrap_or_else(|| "connect".to_string());
    state
        .backend
        .center_room_share(&network_id, friend_user_id, &access)
}

#[tauri::command(async)]
pub fn center_room_unshare(
    state: State<'_, AppState>,
    network_id: String,
    friend_user_id: i64,
) -> Result<CenterFriendsView, IpcError> {
    state.backend.center_room_unshare(&network_id, friend_user_id)
}

/// 设置页读全局开关（开机自启、启动恢复、日志保留）。
#[tauri::command(async)]
pub fn get_settings(state: State<'_, AppState>) -> Result<SettingsView, IpcError> {
    state.backend.settings()
}

/// 增量保存设置。只传改动的字段，没传的保持原值。
#[tauri::command(async)]
pub fn update_settings(
    state: State<'_, AppState>,
    input: UpdateSettingsInput,
) -> Result<SettingsView, IpcError> {
    state.backend.update_settings(input)
}

/// 生成实例分享链接。`includeSecret = true` 时由后端读凭据并打包进链接。
#[tauri::command(async)]
pub fn share_instance(
    state: State<'_, AppState>,
    instance_id: String,
    include_secret: Option<bool>,
) -> Result<ShareLinkView, IpcError> {
    state.backend
        .share_instance(&instance_id, include_secret.unwrap_or(false))
}

/// 新建实例对话框的默认值来源（前端不要硬编码 11010）。
#[tauri::command(async)]
pub fn listener_defaults() -> ListenersSection {
    bin_ipc::default_listeners()
}

/// 全部服务：档案 + 目标实例的现名与运行状态。
#[tauri::command(async)]
pub fn list_services(state: State<'_, AppState>) -> Result<Vec<ServiceView>, IpcError> {
    state.backend.services()
}

#[tauri::command(async)]
pub fn add_service(
    state: State<'_, AppState>,
    input: AddServiceInput,
) -> Result<Vec<ServiceView>, IpcError> {
    state.backend.add_service(input)
}

#[tauri::command(async)]
pub fn update_service(
    state: State<'_, AppState>,
    service_id: String,
    input: UpdateServiceInput,
) -> Result<Vec<ServiceView>, IpcError> {
    state.backend.update_service(&service_id, input)
}

#[tauri::command(async)]
pub fn remove_service(
    state: State<'_, AppState>,
    service_id: String,
) -> Result<Vec<ServiceView>, IpcError> {
    state.backend.remove_service(&service_id)
}

/// 用系统自带客户端打开服务（浏览器 / mstsc / ssh / 资源管理器）。
///
/// 「拉起进程」属于平台层，这里只取档案再转交 `bin_platform::open_service`。
#[tauri::command(async)]
pub fn open_service(
    state: State<'_, AppState>,
    service_id: String,
) -> Result<String, IpcError> {
    let s = state.backend.service(&service_id)?;
    bin_platform::open_service(s.kind.as_str(), &s.host, s.port, &s.username)
        .map_err(|e| IpcError::internal(e.to_string()))
}

/// 「复制地址」的文本：与打开逻辑共用同一份拼装规则。
#[tauri::command(async)]
pub fn service_copy_text(
    state: State<'_, AppState>,
    service_id: String,
) -> Result<String, IpcError> {
    let s = state.backend.service(&service_id)?;
    Ok(bin_platform::service_clipboard_text(
        s.kind.as_str(),
        &s.host,
        s.port,
        &s.username,
    ))
}

// -- ACL（本机防火墙代偿） ---------------------------------------------------

#[tauri::command(async)]
pub fn list_acl_rules(state: State<'_, AppState>) -> Result<Vec<AclRuleView>, IpcError> {
    state.backend.acl_rules()
}

#[tauri::command(async)]
pub fn upsert_acl_rule(
    state: State<'_, AppState>,
    rule_id: Option<String>,
    input: UpsertAclRuleInput,
) -> Result<Vec<AclRuleView>, IpcError> {
    state.backend.upsert_acl_rule(rule_id.as_deref(), input)
}

#[tauri::command(async)]
pub fn remove_acl_rule(
    state: State<'_, AppState>,
    rule_id: String,
) -> Result<Vec<AclRuleView>, IpcError> {
    state.backend.remove_acl_rule(&rule_id)
}

#[tauri::command(async)]
pub fn preview_acl(state: State<'_, AppState>) -> Result<String, IpcError> {
    state.backend.preview_acl()
}

#[tauri::command(async)]
pub fn apply_acl(state: State<'_, AppState>) -> Result<ApplyAclView, IpcError> {
    state.backend.apply_acl()
}

// -- 成员 ---------------------------------------------------------------

#[tauri::command(async)]
pub fn list_members(state: State<'_, AppState>) -> Result<Vec<MemberView>, IpcError> {
    state.backend.members()
}

#[tauri::command(async)]
pub fn upsert_member(
    state: State<'_, AppState>,
    member_id: Option<String>,
    input: UpsertMemberInput,
) -> Result<Vec<MemberView>, IpcError> {
    state.backend.upsert_member(member_id.as_deref(), input)
}

#[tauri::command(async)]
pub fn remove_member(
    state: State<'_, AppState>,
    member_id: String,
) -> Result<Vec<MemberView>, IpcError> {
    state.backend.remove_member(&member_id)
}

#[tauri::command(async)]
pub fn invite_member(
    state: State<'_, AppState>,
    member_id: String,
    instance_id: String,
    include_secret: Option<bool>,
) -> Result<MemberInviteView, IpcError> {
    state.backend.invite_member(
        &member_id,
        &instance_id,
        include_secret.unwrap_or(false),
    )
}

// -- 诊断 ---------------------------------------------------------------

#[tauri::command(async)]
pub fn export_diagnostics(state: State<'_, AppState>) -> Result<DiagnosticsView, IpcError> {
    state.backend.export_diagnostics()
}

/// 一键诊断：本地检查 + 一次中心会话探测，结果已脱敏。
#[tauri::command(async)]
pub fn run_diagnostics(state: State<'_, AppState>) -> Result<DiagnosticReportView, IpcError> {
    state.backend.run_diagnostics()
}

#[tauri::command(async)]
pub fn open_diagnostics_dir(state: State<'_, AppState>) -> Result<(), IpcError> {
    let dir = state.backend.diagnostics_dir();
    bin_platform::open_folder(std::path::Path::new(&dir))
        .map_err(|e| IpcError::internal(e.to_string()))
}

/// 打开应用日志目录（`<base>/logs`）。
#[tauri::command(async)]
pub fn open_logs_dir() -> Result<(), IpcError> {
    let dir = crate::logging::dir()
        .ok_or_else(|| IpcError::internal("日志目录未初始化（数据目录不可用）"))?;
    bin_platform::open_folder(&dir).map_err(|e| IpcError::internal(e.to_string()))
}

fn updater_endpoints_configured(config: &serde_json::Value) -> bool {
    config
        .get("endpoints")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|endpoints| !endpoints.is_empty())
}

/// 当前构建带更新插件且配置了至少一个更新源时，界面才显示在线检查入口。
#[tauri::command(async)]
pub fn updater_enabled(app: tauri::AppHandle) -> bool {
    cfg!(feature = "updater")
        && app
            .config()
            .plugins
            .0
            .get("updater")
            .is_some_and(updater_endpoints_configured)
}

/// 总览页聚合。一次调用覆盖所有实例，避免前端 3N 次调用。
#[tauri::command(async)]
pub fn dashboard_summary(
    state: State<'_, AppState>,
    fast: Option<bool>,
) -> Result<DashboardView, IpcError> {
    state.backend.dashboard(fast.unwrap_or(false))
}

// -- 实例查询 ----------------------------------------------------------------

#[tauri::command(async)]
pub fn list_instances(state: State<'_, AppState>) -> Result<Vec<InstanceView>, IpcError> {
    state.backend.list_instances()
}

/// 按网络名聚合，供总览左侧网络栏使用。
#[tauri::command(async)]
pub fn list_networks(state: State<'_, AppState>) -> Result<Vec<NetworkView>, IpcError> {
    state.backend.networks()
}

/// 清掉指向已删除实例的事件（不动活实例的历史）。
#[tauri::command(async)]
pub fn purge_events(state: State<'_, AppState>) -> Result<PurgeEventsView, IpcError> {
    state.backend.purge_events()
}

/// 写一条网络档案（备注 / 网段），返回刷新后的整张网络列表。
#[tauri::command(async)]
pub fn upsert_network(
    state: State<'_, AppState>,
    input: UpsertNetworkInput,
) -> Result<Vec<NetworkView>, IpcError> {
    state.backend.upsert_network(input)
}

/// 全部服务器节点（对端地址簿）。
#[tauri::command(async)]
pub fn list_servers(state: State<'_, AppState>) -> Result<Vec<ServerView>, IpcError> {
    state.backend.servers()
}

/// 新增服务器节点，返回刷新后的整张列表。
#[tauri::command(async)]
pub fn add_server(
    state: State<'_, AppState>,
    input: AddServerInput,
) -> Result<Vec<ServerView>, IpcError> {
    state.backend.add_server(input)
}

/// 按 id 更新服务器节点，返回刷新后的整张列表。
#[tauri::command(async)]
pub fn update_server(
    state: State<'_, AppState>,
    server_id: String,
    input: UpdateServerInput,
) -> Result<Vec<ServerView>, IpcError> {
    state.backend.update_server(&server_id, input)
}

/// 按 id 删除服务器节点，返回刷新后的整张列表。
#[tauri::command(async)]
pub fn remove_server(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<Vec<ServerView>, IpcError> {
    state.backend.remove_server(&server_id)
}

#[tauri::command(async)]
pub fn get_instance(state: State<'_, AppState>, instance_id: String) -> Result<InstanceView, IpcError> {
    state.backend.instance(&instance_id)
}

#[tauri::command(async)]
pub fn preflight_instance(
    state: State<'_, AppState>,
    instance_id: String,
) -> Result<PreflightReport, IpcError> {
    state.backend.preflight(&instance_id)
}

#[tauri::command(async)]
pub fn instance_dir_path(state: State<'_, AppState>, instance_id: String) -> Result<String, IpcError> {
    state.backend.instance_dir(&instance_id)
}

// -- 实例写操作 --------------------------------------------------------------

#[tauri::command(async)]
pub fn create_instance(
    state: State<'_, AppState>,
    input: CreateInstanceInput,
) -> Result<InstanceView, IpcError> {
    state.backend.create_instance(input)
}

#[tauri::command(async)]
pub fn update_instance(
    state: State<'_, AppState>,
    instance_id: String,
    patch: UpdateInstanceInput,
) -> Result<InstanceView, IpcError> {
    state.backend.update_instance(&instance_id, patch)
}

#[tauri::command(async)]
pub fn remove_instance(state: State<'_, AppState>, instance_id: String) -> Result<(), IpcError> {
    state.backend.remove_instance(&instance_id)
}

#[tauri::command(async)]
pub fn start_instance(state: State<'_, AppState>, instance_id: String) -> Result<InstanceView, IpcError> {
    state.backend.start_instance(&instance_id)
}

#[tauri::command(async)]
pub fn stop_instance(state: State<'_, AppState>, instance_id: String) -> Result<InstanceView, IpcError> {
    state.backend.stop_instance(&instance_id)
}

#[tauri::command(async)]
pub fn restart_instance(
    state: State<'_, AppState>,
    instance_id: String,
) -> Result<InstanceView, IpcError> {
    state.backend.restart_instance(&instance_id)
}

// -- 内核 -------------------------------------------------------------------

#[tauri::command(async)]
pub fn list_kernels(state: State<'_, AppState>) -> Result<Vec<KernelView>, IpcError> {
    state.backend.list_kernels()
}

#[tauri::command(async)]
pub fn probe_kernel(state: State<'_, AppState>, version: String) -> Result<Vec<String>, IpcError> {
    state.backend.probe_kernel(&version)
}

#[tauri::command(async)]
pub fn import_kernel(
    state: State<'_, AppState>,
    input: ImportKernelInput,
) -> Result<KernelView, IpcError> {
    state.backend.import_kernel(input)
}

#[tauri::command(async)]
pub fn verify_kernel(state: State<'_, AppState>, version: String) -> Result<VerifyView, IpcError> {
    state.backend.verify_kernel(&version)
}

/// 设为全局默认内核（新建实例继承）。返回刷新后的系统视图。
#[tauri::command(async)]
pub fn set_default_kernel(state: State<'_, AppState>, version: String) -> Result<SystemView, IpcError> {
    state.backend.set_default_kernel(&version)
}

/// 卸载内核（bundled / 默认 / 被占用时拒绝），返回刷新后的内核列表。
#[tauri::command(async)]
pub fn uninstall_kernel(state: State<'_, AppState>, version: String) -> Result<Vec<KernelView>, IpcError> {
    state.backend.uninstall_kernel(&version)
}

#[tauri::command(async)]
pub fn list_remote_kernels(state: State<'_, AppState>) -> Result<Vec<RemoteKernelView>, IpcError> {
    state.backend.list_remote_kernels()
}

/// 内核下载进度事件：阶段 + 字节数。前端内核中心订阅后画进度条。
pub const KERNEL_PROGRESS_EVENT: &str = "bintier://kernel-progress";

/// 下载并安装内核。
///
/// **必须是 `async`**：Tauri 2 里同步命令在主线程执行，32MB 下载会把窗口
/// 和消息循环一起冻结（用户看到的就是「点下载卡住」）。异步命令由 Tauri
/// 丢到线程池，UI 保持响应，进度靠 `bintier://kernel-progress` 事件推送。
#[tauri::command]
pub async fn download_kernel(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    input: DownloadKernelInput,
) -> Result<KernelView, IpcError> {
    let backend = std::sync::Arc::clone(&state.backend);
    // 下载本身是阻塞 IO（curl 子进程 + 解压），放到阻塞线程池里跑。
    tauri::async_runtime::spawn_blocking(move || {
        let sink = move |p: KernelProgress| {
            // 事件要发到 webview，仍在后台线程里做，emit 本身是线程安全的。
            let _ = app.emit(KERNEL_PROGRESS_EVENT, &p);
        };
        backend.download_kernel(input, Some(&sink))
    })
    .await
    .map_err(|e| IpcError::internal(format!("下载任务异常退出: {e}")))?
}

// -- 观测 -------------------------------------------------------------------

/// 详情页一次拿全（metrics + topology + node），一次采样共用。
#[tauri::command(async)]
pub fn instance_detail(
    state: State<'_, AppState>,
    instance_id: String,
) -> Result<InstanceDetailView, IpcError> {
    state.backend.instance_detail(&instance_id)
}

#[tauri::command(async)]
pub fn instance_metrics(
    state: State<'_, AppState>,
    instance_id: String,
) -> Result<MetricsView, IpcError> {
    state.backend.metrics(&instance_id)
}

#[tauri::command(async)]
pub fn instance_topology(
    state: State<'_, AppState>,
    instance_id: String,
) -> Result<TopologyView, IpcError> {
    state.backend.topology(&instance_id)
}

#[tauri::command(async)]
pub fn instance_node(state: State<'_, AppState>, instance_id: String) -> Result<NodeView, IpcError> {
    state.backend.node(&instance_id)
}

#[tauri::command(async)]
pub fn instance_routes(
    state: State<'_, AppState>,
    instance_id: String,
) -> Result<RoutesView, IpcError> {
    state.backend.routes(&instance_id)
}

#[tauri::command(async)]
pub fn instance_log(
    state: State<'_, AppState>,
    instance_id: String,
    lines: Option<usize>,
) -> Result<LogTail, IpcError> {
    state.backend.log_tail(&instance_id, lines)
}

/// 退出程序。
///
/// Windows 托盘菜单在任务栏折叠区里可能很难点，顶栏给一个等价入口。
/// 走 `tray::quit_stopping_all`：先停所有运行中实例再退，与托盘「退出」同一条路。
#[tauri::command(async)]
pub fn quit_app(app: tauri::AppHandle) {
    crate::logging::log("INFO", "用户退出程序（托盘/顶栏）");
    crate::tray::quit_stopping_all(&app);
}

/// 关窗询问框选「最小化到托盘」：只藏窗口，实例照跑。
#[tauri::command(async)]
pub fn hide_main_window(app: tauri::AppHandle) {
    crate::tray::hide_to_tray(&app);
}

/// 关窗询问框选「退出并关闭所有实例」：优雅停完实例再退出。
#[tauri::command(async)]
pub fn quit_and_stop_all(app: tauri::AppHandle) {
    crate::tray::quit_stopping_all(&app);
}

/// 旧版整进程提权入口（UAC），保留用于兼容命令表；中心 TUN 组网已改为
/// 进入房间时由受限助手按需授权，界面不再调用本命令。
///
/// 成功后本进程自行退出，把位置让给新的提升实例——Job Object 会收走
/// 未分离的内核，避免双开抢端口。
#[tauri::command(async)]
pub fn restart_elevated(app: tauri::AppHandle) -> Result<(), IpcError> {
    crate::logging::log("INFO", "请求以管理员身份重启");
    // 带上自己的 PID：新进程要先等我们退出才能拿单实例锁（见 main.rs）。
    let marker = format!("{}{}", crate::TAKEOVER_PID_ARG, std::process::id());
    bin_platform::relaunch_elevated_with_args(&[marker.as_str()]).map_err(|e| {
        IpcError::fault(bin_state::FaultCode::PermissionRequired).with_detail(e.to_string())
    })?;
    // 用 Tauri 退出而不是 process::exit：后者不关窗口，任务栏会留幽灵条目。
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        // 托盘会拦 CloseRequested，退出前必须先表明意图。
        if let Some(f) = app.try_state::<crate::tray::QuitFlag>() {
            f.set();
        }
        app.exit(0);
    });
    Ok(())
}
// -- 可达性探测 --------------------------------------------------------------

/// 探测目标：id 只用于回传对应关系，前端拿它匹配列表项。
#[derive(serde::Deserialize)]
pub struct ProbeTarget {
    pub id: String,
    pub host: String,
    pub port: u16,
}

#[derive(serde::Serialize)]
pub struct ProbeOutcome {
    pub id: String,
    pub ok: bool,
    pub latency_ms: u32,
}

/// 批量 TCP 建连探测（并发）。
///
/// 只做三次握手，不发应用层数据，所以对 SSH/RDP 这类协议也没有副作用。
/// 超时压到 1.5s：地址簿是给人看的，宁可标「不可达」也不要让界面等太久。
#[tauri::command(async)]
pub fn probe_endpoints(targets: Vec<ProbeTarget>) -> Vec<ProbeOutcome> {
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::{Duration, Instant};

    std::thread::scope(|scope| {
        let handles: Vec<_> = targets
            .into_iter()
            .map(|t| {
                scope.spawn(move || {
                    let started = Instant::now();
                    let ok = (t.host.as_str(), t.port)
                        .to_socket_addrs()
                        .ok()
                        .and_then(|mut it| it.next())
                        .map(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(1500)).is_ok())
                        .unwrap_or(false);
                    ProbeOutcome {
                        id: t.id,
                        ok,
                        latency_ms: if ok { started.elapsed().as_millis() as u32 } else { 0 },
                    }
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::updater_endpoints_configured;
    use serde_json::json;

    #[test]
    fn updater_requires_at_least_one_endpoint() {
        assert!(!updater_endpoints_configured(&json!({})));
        assert!(!updater_endpoints_configured(&json!({ "endpoints": [] })));
        assert!(updater_endpoints_configured(&json!({
            "endpoints": ["https://updates.example.invalid/latest.json"]
        })));
    }
}
