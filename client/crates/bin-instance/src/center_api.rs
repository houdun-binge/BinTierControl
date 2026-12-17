//! 中心 REST 客户端：注册、登录、领取组网入口。
//!
//! 所有 URL 都从编译期绑定的 `BINTIER_CENTER_SERVER` 拼出，运行时没有改地址的
//! 入口。响应里的 `config_server` 只在内存中使用，不落盘、不进 DTO。

use std::io::Read;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CenterApiError {
    #[error("无法连接中心服务")]
    Network,
    #[error("{message}")]
    Rejected { status: u16, message: String },
    #[error("中心响应异常：{0}")]
    Protocol(String),
}

impl CenterApiError {
    /// 会话失效（需要重新登录）。
    pub fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Rejected { status: 401 | 403, .. })
    }

    /// 服务端明确拒绝的业务错误通常重试不会自愈；超时与限流仍可退避重试。
    pub fn is_permanent_rejection(&self) -> bool {
        matches!(
            self,
            Self::Rejected { status, .. }
                if (400..500).contains(status) && !matches!(status, 408 | 429)
        )
    }
}

/// 登录/注册成功的响应。字段只取客户端需要的部分。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionResp {
    pub token: String,
    pub username: String,
    #[serde(default)]
    pub is_admin: bool,
    /// 中心下发的 config-server 入口（不含账号令牌）。
    pub config_server: String,
}

/// 组网前领取的入口信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CenterInfoResp {
    pub username: String,
    pub config_server: String,
    #[serde(default)]
    pub kernel_version: Option<String>,
}

/// 当前账号的一个登录会话。
///
/// `id` 是服务端给会话生成的展示标识，不是 Bearer 令牌；下线时用它定位。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecuritySessionInfo {
    #[serde(default)]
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

/// 一条登录 / 注册记录。只含时间、动作与结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecurityLoginInfo {
    #[serde(default)]
    pub ts: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub result: String,
}

/// 账号安全快照：登录会话 + 最近登录记录。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecurityInfo {
    #[serde(default)]
    pub sessions: Vec<SecuritySessionInfo>,
    #[serde(default)]
    pub logins: Vec<SecurityLoginInfo>,
}

/// 中心房间（展示字段）。
///
/// 中心从不下发对等入口与网络密钥，这里也没有任何服务器地址字段：
/// 客户端只需要知道「有哪些房间、本机是否已加入」。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoomInfo {
    pub network_id: String,
    pub display_name: String,
    pub network_name: String,
    pub networking_method: String,
    #[serde(default)]
    pub virtual_cidr: Option<String>,
    #[serde(default)]
    pub virtual_ipv4: Option<String>,
    #[serde(default)]
    pub member_count: usize,
    #[serde(default)]
    pub online_member_count: usize,
    #[serde(default)]
    pub joined: bool,
    /// 好友共享给我的房间（由中心 managed-config 推送）。
    #[serde(default)]
    pub shared: bool,
    /// 通过邀请码加入的房间。
    #[serde(default)]
    pub invited: bool,
    /// 当前账号是否房主；旧中心没有该字段时为 `None`，由 `!shared` 兜底。
    #[serde(default)]
    pub is_owner: Option<bool>,
    #[serde(default)]
    pub owner_username: Option<String>,
    #[serde(default)]
    pub share_state: Option<String>,
    /// 好友共享的访问级别：`connect`（可加入）/ `view`（只读）。
    #[serde(default)]
    pub share_access: Option<String>,
    #[serde(default)]
    pub friend_share_count: usize,
    #[serde(default)]
    pub friend_share_online_count: usize,
    /// 等待房主确认的加入申请数量。
    #[serde(default)]
    pub pending_request_count: usize,
    /// 配置下发失败、等待重试的共享设备数（仅房主视角）。
    #[serde(default)]
    pub sync_failed_count: usize,
    /// 动态绑定的服务器组（仅安全展示字段；旧中心没有该字段时为 `None`）。
    #[serde(default)]
    pub server_group: Option<RoomServerGroupInfo>,
}

/// 房间绑定的服务器组展示信息（不含任何节点端点或成员明细）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoomServerGroupInfo {
    #[serde(default)]
    pub group_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub enabled_node_count: usize,
    #[serde(default)]
    pub available: bool,
}

/// 客户端可选择的服务器组（中心只下发组名、说明与启用节点数量）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServerGroupInfo {
    #[serde(default)]
    pub group_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub enabled_node_count: usize,
    #[serde(default)]
    pub available: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfileTierInfo {
    #[serde(default)]
    pub tier_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub max_owned_rooms: u64,
    #[serde(default)]
    pub max_room_members: u64,
    #[serde(default)]
    pub allow_all_server_groups: bool,
    #[serde(default)]
    pub upload_bps: Option<u64>,
    #[serde(default)]
    pub download_bps: Option<u64>,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
    #[serde(default)]
    pub quota_period: Option<String>,
}

/// 当前账号个人资料。只接收界面白名单字段，不反序列化任何入口或设备标识。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfileInfo {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub is_admin: bool,
    #[serde(default)]
    pub registered_at: Option<String>,
    #[serde(default)]
    pub owned_rooms: u64,
    #[serde(default)]
    pub effective_max_owned_rooms: u64,
    #[serde(default)]
    pub room_remaining: u64,
    #[serde(default)]
    pub room_limit_source: String,
    #[serde(default)]
    pub tier: ProfileTierInfo,
    #[serde(default)]
    pub tier_expires_at: Option<i64>,
    #[serde(default)]
    pub server_groups: Vec<ServerGroupInfo>,
}

/// 房间成员（官方成员 + 好友共享合并后的展示字段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoomMemberInfo {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub virtual_ipv4: Option<String>,
    /// 房主设置的固定虚拟 IP；`None` 表示自动分配。
    #[serde(default)]
    pub fixed_ipv4: Option<String>,
    #[serde(default)]
    pub online: bool,
    /// `device` / `invite`（邀请码入网）/ `friend`（好友共享）。
    #[serde(default)]
    pub kind: String,
    /// 是不是当前这台设备。
    #[serde(default)]
    pub is_self: bool,
    /// 房主可以撤销的好友共享成员。
    #[serde(default)]
    pub removable: bool,
    #[serde(default)]
    pub friend_user_id: Option<i64>,
    #[serde(default)]
    pub friend_username: Option<String>,
    /// 共享记录的稳定标识，房主用它通过 / 拒绝加入申请。
    #[serde(default)]
    pub share_id: Option<String>,
    #[serde(default)]
    pub share_state: Option<String>,
    /// 好友共享的访问级别：`connect` / `view`。
    #[serde(default)]
    pub share_access: Option<String>,
    /// 配置下发失败，可在成员面板重试。
    #[serde(default)]
    pub sync_failed: bool,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub last_seen: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// 房主可维护备注与固定虚拟 IP。
    #[serde(default)]
    pub editable: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoomMembersInfo {
    #[serde(default)]
    pub can_manage: bool,
    #[serde(default)]
    pub members: Vec<RoomMemberInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoomMemberUpdateOutcome {
    #[serde(default)]
    pub sync_errors: usize,
}

/// 设备参与的房间（只含展示字段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceRoomInfo {
    #[serde(default)]
    pub network_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub virtual_ipv4: Option<String>,
    /// `member`（自己加入）或 `shared`（好友共享 / 邀请加入）。
    #[serde(default)]
    pub kind: String,
}

/// 已封禁设备的展示字段。`key` 只用于解除封禁，界面不展示。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlockedDeviceInfo {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub blocked_time: String,
    #[serde(default)]
    pub attempt_count: i64,
    #[serde(default)]
    pub last_attempt_time: Option<String>,
}

/// 当前账号的设备（展示字段；不含接入地址）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CenterDeviceInfo {
    /// 稳定标识，只用于 UI key 与重命名请求，界面不展示。
    #[serde(default)]
    pub machine_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub is_self: bool,
    #[serde(default)]
    pub last_seen_time: Option<String>,
    #[serde(default)]
    pub rooms: Vec<DeviceRoomInfo>,
}

/// 中心服务快捷入口（个人书签）。只含访问参数，不含服务器地址或密钥。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CenterServiceInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub network_id: String,
    #[serde(default)]
    pub room_name: Option<String>,
    #[serde(default)]
    pub name: String,
    /// `http` / `https` / `rdp` / `ssh` / `smb` / `custom`。
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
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

/// 新增 / 修改服务时提交给中心的字段（已由调用方校验）。
#[derive(Debug, Clone, Serialize)]
pub struct ServiceDraft {
    pub network_id: String,
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendSharedRoom {
    pub network_id: String,
    pub display_name: String,
    #[serde(default)]
    pub state: String,
    /// `connect`（可加入）/ `view`（只读）。
    #[serde(default = "default_share_access")]
    pub access: String,
}

pub fn default_share_access() -> String {
    "connect".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendInfo {
    pub user_id: i64,
    pub username: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub device_count: usize,
    #[serde(default)]
    pub shared_rooms: Vec<FriendSharedRoom>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendRequestInfo {
    pub request_id: i64,
    pub user_id: i64,
    pub username: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FriendsInfo {
    #[serde(default)]
    pub friends: Vec<FriendInfo>,
    #[serde(default)]
    pub incoming: Vec<FriendRequestInfo>,
    #[serde(default)]
    pub outgoing: Vec<FriendRequestInfo>,
}

/// 房间邀请码（展示字段）。明文邀请码只在创建响应里出现一次。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomInviteInfo {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatedRoomInvite {
    pub invite: RoomInviteInfo,
    pub code: String,
}

/// 账号名同步到组网成员显示名的结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostnameSync {
    pub hostname: String,
    #[serde(default)]
    pub checked: u32,
    #[serde(default)]
    pub updated: u32,
    #[serde(default)]
    pub failed: u32,
}

#[derive(Serialize)]
struct MachineReq<'a> {
    machine_id: &'a str,
}

#[derive(Serialize)]
struct CreateRoomReq<'a> {
    machine_id: &'a str,
    display_name: &'a str,
    server_group_id: &'a str,
}

#[derive(Serialize)]
struct Credentials<'a> {
    username: &'a str,
    password: &'a str,
    /// 只用于「登录设备列表」的展示标签，服务端不会回传。
    machine_id: &'a str,
}

#[derive(Serialize)]
struct PasswordChangeReq<'a> {
    current_password: &'a str,
    new_password: &'a str,
}

#[derive(Serialize)]
struct CreateInviteReq {
    expires_hours: i64,
    max_uses: i64,
    requires_approval: bool,
}

#[derive(Serialize)]
struct RedeemInviteReq<'a> {
    code: &'a str,
    machine_id: &'a str,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // 4xx/5xx 也要读到 JSON 里的 error 文案，不能直接折叠成 status code。
        .http_status_as_error(false)
        .build()
        .into()
}

fn network_error(_: impl std::fmt::Display) -> CenterApiError {
    CenterApiError::Network
}

/// 实时事件流的正常结束原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventStreamEnd {
    Eof,
    SessionEnded,
    Stopped,
}

/// 实时事件流失败分类。错误文本不含 URL、令牌、machine_id 或响应体。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventStreamError {
    Unauthorized,
    Unsupported,
    Retryable(String),
}

impl EventStreamError {
    pub fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Unauthorized)
    }

    pub fn is_unsupported(&self) -> bool {
        matches!(self, Self::Unsupported)
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Unauthorized => "unauthorized".to_string(),
            Self::Unsupported => "unsupported".to_string(),
            Self::Retryable(kind) => format!("retryable:{kind}"),
        }
    }
}

fn stream_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        // 长连接不能有全局超时；空闲由服务端心跳与 per-read 超时兜底。
        .timeout_global(None)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(45)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

/// 只根据状态码与 Content-Type 分类，便于单测。
pub fn classify_stream_response(
    status: u16,
    content_type: Option<&str>,
) -> Result<(), EventStreamError> {
    if status == 401 || status == 403 {
        return Err(EventStreamError::Unauthorized);
    }
    if status == 404 || status == 405 {
        return Err(EventStreamError::Unsupported);
    }
    if status != 200 {
        return Err(EventStreamError::Retryable(format!("status_{status}")));
    }
    let content_type = content_type.unwrap_or("").to_ascii_lowercase();
    if !content_type.starts_with("text/event-stream") {
        return Err(EventStreamError::Unsupported);
    }
    Ok(())
}

/// 订阅中心的 SSE 事件流（阻塞调用，需在工作线程里运行）。
///
/// `on_activity` 在连接建立后每个数据块/心跳前调用，返回 `false` 会尽快结束；
/// `on_event` 只应看事件名，不应把 `data` 写入日志或界面。
pub fn stream_events<F, G>(
    session_token: &str,
    on_activity: F,
    on_event: G,
) -> Result<EventStreamEnd, EventStreamError>
where
    F: FnMut() -> bool,
    G: FnMut(&crate::sse::SseEvent),
{
    let url = bin_config::center::api_url("/api/client/events");
    stream_events_from(&url, session_token, on_activity, on_event)
}

fn stream_events_from<F, G>(
    url: &str,
    session_token: &str,
    mut on_activity: F,
    mut on_event: G,
) -> Result<EventStreamEnd, EventStreamError>
where
    F: FnMut() -> bool,
    G: FnMut(&crate::sse::SseEvent),
{
    let response = stream_agent()
        .get(url)
        .header("Authorization", format!("Bearer {session_token}"))
        .header("Accept", "text/event-stream")
        .call()
        .map_err(|_| EventStreamError::Retryable("connect".to_string()))?;
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    classify_stream_response(status, content_type.as_deref())?;

    let mut reader = response.into_body().into_reader();
    let mut parser = crate::sse::SseParser::new();
    let mut buf = [0u8; 4096];
    loop {
        if !on_activity() {
            return Ok(EventStreamEnd::Stopped);
        }
        match reader.read(&mut buf) {
            Ok(0) => return Ok(EventStreamEnd::Eof),
            Ok(n) => {
                if !on_activity() {
                    return Ok(EventStreamEnd::Stopped);
                }
                for event in parser.feed(&buf[..n]) {
                    on_event(&event);
                    if event.event == "session" {
                        return Ok(EventStreamEnd::SessionEnded);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                if !on_activity() {
                    return Ok(EventStreamEnd::Stopped);
                }
                return Err(EventStreamError::Retryable("read".to_string()));
            }
        }
    }
}

fn decode(status: u16, text: &str) -> Result<serde_json::Value, CenterApiError> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| {
        CenterApiError::Protocol(format!("HTTP {status}，响应不是 JSON：{e}"))
    })?;
    if status >= 400 {
        let message = value
            .get("error")
            .or_else(|| value.get("message"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("中心拒绝了请求")
            .to_string();
        return Err(CenterApiError::Rejected { status, message });
    }
    Ok(value)
}

fn send_json<T: Serialize>(
    url: &str,
    body: &T,
) -> Result<serde_json::Value, CenterApiError> {
    let mut response = agent()
        .post(url)
        .send_json(body)
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(network_error)?;
    decode(status, &text)
}

fn to_session(value: serde_json::Value) -> Result<SessionResp, CenterApiError> {
    serde_json::from_value(value)
        .map_err(|e| CenterApiError::Protocol(format!("登录响应字段缺失：{e}")))
}

/// 注册并自动登录。`machine_id` 只用于服务端「登录设备列表」的展示标签。
pub fn register(
    username: &str,
    password: &str,
    machine_id: &str,
) -> Result<SessionResp, CenterApiError> {
    let url = bin_config::center::api_url("/api/register");
    to_session(send_json(
        &url,
        &Credentials {
            username,
            password,
            machine_id,
        },
    )?)
}

/// 登录中心。`machine_id` 只用于服务端「登录设备列表」的展示标签。
pub fn login(
    username: &str,
    password: &str,
    machine_id: &str,
) -> Result<SessionResp, CenterApiError> {
    let url = bin_config::center::api_url("/api/session");
    to_session(send_json(
        &url,
        &Credentials {
            username,
            password,
            machine_id,
        },
    )?)
}

/// 轮换房间密钥的结果。新密钥不会出现在响应里。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RotateSecretOutcome {
    #[serde(default)]
    pub reconnect_required: bool,
    #[serde(default)]
    pub shares_synced: usize,
    #[serde(default)]
    pub share_errors: usize,
}

/// 当前账号的登录会话与登录历史。
pub fn security(session_token: &str) -> Result<SecurityInfo, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/security");
    serde_json::from_value(get_auth(&url, session_token)?)
        .map_err(|e| CenterApiError::Protocol(format!("账号安全响应字段缺失：{e}")))
}

/// 读取当前账号的个人资料，同时作为启动时对保存会话的中心校验。
pub fn profile(session_token: &str) -> Result<ProfileInfo, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/profile");
    serde_json::from_value(get_auth(&url, session_token)?)
        .map_err(|e| CenterApiError::Protocol(format!("个人资料响应字段缺失：{e}")))
}

/// 修改密码；返回被顺带下线的其他会话数。
pub fn change_password(
    session_token: &str,
    current: &str,
    new: &str,
) -> Result<u64, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/security/password");
    let value = post_auth(
        &url,
        session_token,
        &PasswordChangeReq {
            current_password: current,
            new_password: new,
        },
    )?;
    Ok(value.get("revoked").and_then(serde_json::Value::as_u64).unwrap_or(0))
}

/// 下线指定的其他会话。
pub fn revoke_session(session_token: &str, session_id: &str) -> Result<(), CenterApiError> {
    if !safe_id(session_id) {
        return Err(CenterApiError::Protocol("会话标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/security/sessions/{}",
        session_id.trim()
    ));
    delete_auth(&url, session_token)?;
    Ok(())
}

/// 下线当前账号以外的全部会话；返回下线数量。
pub fn revoke_other_sessions(session_token: &str) -> Result<u64, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/security/sessions");
    let value = delete_auth(&url, session_token)?;
    Ok(value.get("revoked").and_then(serde_json::Value::as_u64).unwrap_or(0))
}

/// 轮换房间网络密钥；返回共享重下发结果与是否需要重连。
pub fn rotate_room_secret(
    session_token: &str,
    network_id: &str,
) -> Result<RotateSecretOutcome, CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/rotate-secret",
        network_id.trim()
    ));
    serde_json::from_value(post_auth(&url, session_token, &serde_json::json!({}))?)
        .map_err(|e| CenterApiError::Protocol(format!("轮换响应字段缺失：{e}")))
}

/// 用会话令牌领取本次组网入口。
///
/// 这是「登录后才允许组网」的服务端校验点：未登录/会话过期返回 401。
pub fn center_info(session_token: &str) -> Result<CenterInfoResp, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/center-info");
    let mut response = agent()
        .get(&url)
        .header("Authorization", format!("Bearer {session_token}"))
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(network_error)?;
    let value = decode(status, &text)?;
    serde_json::from_value(value)
        .map_err(|e| CenterApiError::Protocol(format!("入口响应字段缺失：{e}")))
}

/// 主动登出（失败不阻断本地清理）。
pub fn logout(session_token: &str) {
    let url = bin_config::center::api_url("/api/session");
    let _ = agent()
        .delete(&url)
        .header("Authorization", format!("Bearer {session_token}"))
        .call();
}

// -- 房间管理 ---------------------------------------------------------------
//
// 所有请求都带 Bearer 会话；中心只返回展示字段，对等入口与网络密钥
// 不会出现在响应里。

/// machine_id / network_id 只允许 UUID 形态，避免把任意字符串拼进 URL。
fn safe_id(raw: &str) -> bool {
    let id = raw.trim();
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// 共享标识由中心生成，只接受标准 UUID 形态（8-4-4-4-12 的十六进制）。
fn uuid_id(raw: &str) -> bool {
    let bytes = raw.trim().as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn get_auth(url: &str, token: &str) -> Result<serde_json::Value, CenterApiError> {
    let mut response = agent()
        .get(url)
        .header("Authorization", format!("Bearer {token}"))
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(network_error)?;
    decode(status, &text)
}

fn post_auth<T: Serialize>(
    url: &str,
    token: &str,
    body: &T,
) -> Result<serde_json::Value, CenterApiError> {
    let mut response = agent()
        .post(url)
        .header("Authorization", format!("Bearer {token}"))
        .send_json(body)
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(network_error)?;
    decode(status, &text)
}

fn put_auth<T: Serialize>(
    url: &str,
    token: &str,
    body: &T,
) -> Result<serde_json::Value, CenterApiError> {
    let mut response = agent()
        .put(url)
        .header("Authorization", format!("Bearer {token}"))
        .send_json(body)
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(network_error)?;
    decode(status, &text)
}

fn patch_auth<T: Serialize>(
    url: &str,
    token: &str,
    body: &T,
) -> Result<serde_json::Value, CenterApiError> {
    let mut response = agent()
        .patch(url)
        .header("Authorization", format!("Bearer {token}"))
        .send_json(body)
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(network_error)?;
    decode(status, &text)
}

fn delete_auth(url: &str, token: &str) -> Result<serde_json::Value, CenterApiError> {
    let mut response = agent()
        .delete(url)
        .header("Authorization", format!("Bearer {token}"))
        .call()
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(network_error)?;
    decode(status, &text)
}

fn delete_auth_json<T: Serialize>(
    url: &str,
    token: &str,
    body: &T,
) -> Result<serde_json::Value, CenterApiError> {
    let mut response = agent()
        .delete(url)
        .header("Authorization", format!("Bearer {token}"))
        .force_send_body()
        .send_json(body)
        .map_err(network_error)?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(network_error)?;
    decode(status, &text)
}

fn friends_from(value: serde_json::Value) -> Result<FriendsInfo, CenterApiError> {
    serde_json::from_value(value)
        .map_err(|e| CenterApiError::Protocol(format!("好友响应字段缺失：{e}")))
}

fn room_from(value: serde_json::Value) -> Result<RoomInfo, CenterApiError> {
    let room = value
        .get("room")
        .cloned()
        .ok_or_else(|| CenterApiError::Protocol("房间响应缺少 room 字段".into()))?;
    serde_json::from_value(room)
        .map_err(|e| CenterApiError::Protocol(format!("房间响应字段缺失：{e}")))
}

/// 把账号名同步为已加入房间里的成员显示名。
pub fn sync_hostname(
    session_token: &str,
    machine_id: &str,
) -> Result<HostnameSync, CenterApiError> {
    if !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url("/api/client/networks/sync-hostname");
    let value = post_auth(
        &url,
        session_token,
        &MachineReq {
            machine_id: machine_id.trim(),
        },
    )?;
    serde_json::from_value(value)
        .map_err(|e| CenterApiError::Protocol(format!("名称同步响应字段缺失：{e}")))
}

/// 好友、待处理申请与我的共享房间。
pub fn friends(session_token: &str, machine_id: &str) -> Result<FriendsInfo, CenterApiError> {
    if !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/friends?machine_id={}",
        machine_id.trim()
    ));
    friends_from(get_auth(&url, session_token)?)
}

/// 按账号名发送好友申请。
pub fn friend_add(session_token: &str, username: &str) -> Result<FriendsInfo, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/friends/requests");
    friends_from(post_auth(
        &url,
        session_token,
        &serde_json::json!({ "username": username }),
    )?)
}

/// 接受 / 拒绝好友申请。
pub fn friend_respond(
    session_token: &str,
    request_id: i64,
    accept: bool,
) -> Result<FriendsInfo, CenterApiError> {
    let url = bin_config::center::api_url(&format!(
        "/api/client/friends/requests/{request_id}/respond"
    ));
    friends_from(post_auth(
        &url,
        session_token,
        &serde_json::json!({ "accept": accept }),
    )?)
}

/// 删除好友（同时撤销双方共享）。
pub fn friend_remove(
    session_token: &str,
    friend_user_id: i64,
) -> Result<FriendsInfo, CenterApiError> {
    let url = bin_config::center::api_url(&format!("/api/client/friends/{friend_user_id}"));
    friends_from(delete_auth(&url, session_token)?)
}

/// 把房间共享给好友。
pub fn share_room(
    session_token: &str,
    network_id: &str,
    friend_user_id: i64,
    access: &str,
) -> Result<FriendsInfo, CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let access = match access.trim() {
        "connect" | "view" => access.trim(),
        _ => return Err(CenterApiError::Protocol("共享权限只能是只读或可连接".into())),
    };
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/share",
        network_id.trim()
    ));
    friends_from(post_auth(
        &url,
        session_token,
        &serde_json::json!({ "friend_user_id": friend_user_id, "access": access }),
    )?)
}

/// 撤销某个好友对房间的共享。
pub fn unshare_room(
    session_token: &str,
    network_id: &str,
    friend_user_id: i64,
) -> Result<FriendsInfo, CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/share/{friend_user_id}",
        network_id.trim()
    ));
    friends_from(delete_auth(&url, session_token)?)
}

/// 房间成员：官方成员与好友共享成员合并后的展示字段。
pub fn room_members(
    session_token: &str,
    network_id: &str,
    machine_id: &str,
) -> Result<RoomMembersInfo, CenterApiError> {
    if !safe_id(network_id) || !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("房间或设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/members?machine_id={}",
        network_id.trim(),
        machine_id.trim()
    ));
    let value = get_auth(&url, session_token)?;
    serde_json::from_value(value)
        .map_err(|e| CenterApiError::Protocol(format!("成员响应字段缺失：{e}")))
}

/// 房主生成邀请码：明文只在这次响应里返回。
pub fn create_invite(
    session_token: &str,
    network_id: &str,
    expires_hours: i64,
    max_uses: i64,
    requires_approval: bool,
) -> Result<CreatedRoomInvite, CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/invites",
        network_id.trim()
    ));
    let value = post_auth(
        &url,
        session_token,
        &CreateInviteReq {
            expires_hours,
            max_uses,
            requires_approval,
        },
    )?;
    serde_json::from_value(value)
        .map_err(|e| CenterApiError::Protocol(format!("邀请码响应字段缺失：{e}")))
}

/// 房主通过一条加入申请，返回配置下发失败的数量。
pub fn approve_share(
    session_token: &str,
    network_id: &str,
    share_id: &str,
) -> Result<usize, CenterApiError> {
    if !safe_id(network_id) || !uuid_id(share_id) {
        return Err(CenterApiError::Protocol("房间或申请标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/shares/{}/approve",
        network_id.trim(),
        share_id.trim()
    ));
    let value = post_auth(&url, session_token, &serde_json::json!({}))?;
    Ok(value
        .get("sync_errors")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize)
}

/// 房主重试同步：返回同步成功与失败的目标数量。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShareResyncOutcome {
    #[serde(default)]
    pub synced: usize,
    #[serde(default)]
    pub sync_errors: usize,
}

pub fn resync_shares(
    session_token: &str,
    network_id: &str,
) -> Result<ShareResyncOutcome, CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/shares/resync",
        network_id.trim()
    ));
    let value = post_auth(&url, session_token, &serde_json::json!({}))?;
    serde_json::from_value(value)
        .map_err(|e| CenterApiError::Protocol(format!("同步结果字段缺失：{e}")))
}

/// 房主拒绝一条加入申请（不产生配置下发）。
pub fn reject_share(
    session_token: &str,
    network_id: &str,
    share_id: &str,
) -> Result<(), CenterApiError> {
    if !safe_id(network_id) || !uuid_id(share_id) {
        return Err(CenterApiError::Protocol("房间或申请标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/shares/{}/reject",
        network_id.trim(),
        share_id.trim()
    ));
    post_auth(&url, session_token, &serde_json::json!({}))?;
    Ok(())
}

/// 邀请码使用记录（房主可见的展示字段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InviteUseInfo {
    pub username: String,
    pub device_name: String,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub share_state: Option<String>,
}

/// 房主查看某个邀请码的使用记录。
pub fn invite_uses(
    session_token: &str,
    network_id: &str,
    invite_id: &str,
) -> Result<Vec<InviteUseInfo>, CenterApiError> {
    if !safe_id(network_id) || !uuid_id(invite_id) {
        return Err(CenterApiError::Protocol("房间或邀请码标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/invites/{}/uses",
        network_id.trim(),
        invite_id.trim()
    ));
    let value = get_auth(&url, session_token)?;
    let list = value
        .get("uses")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    serde_json::from_value(list)
        .map_err(|e| CenterApiError::Protocol(format!("邀请码记录字段缺失：{e}")))
}

pub fn invites(
    session_token: &str,
    network_id: &str,
) -> Result<Vec<RoomInviteInfo>, CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/invites",
        network_id.trim()
    ));
    let value = get_auth(&url, session_token)?;
    let list = value
        .get("invites")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    serde_json::from_value(list)
        .map_err(|e| CenterApiError::Protocol(format!("邀请码列表字段缺失：{e}")))
}

/// 吊销邀请码（同时撤销由它加入的共享实例）。
pub fn revoke_invite(
    session_token: &str,
    network_id: &str,
    invite_id: &str,
) -> Result<(), CenterApiError> {
    if !safe_id(network_id) || !safe_id(invite_id) {
        return Err(CenterApiError::Protocol("房间或邀请码标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/invites/{}",
        network_id.trim(),
        invite_id.trim()
    ));
    delete_auth(&url, session_token)?;
    Ok(())
}

/// 用邀请码加入房间。
pub fn redeem_invite(
    session_token: &str,
    machine_id: &str,
    code: &str,
) -> Result<RoomInfo, CenterApiError> {
    if !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url("/api/client/invites/redeem");
    room_from(post_auth(
        &url,
        session_token,
        &RedeemInviteReq {
            code: code.trim(),
            machine_id: machine_id.trim(),
        },
    )?)
}

/// 当前账号的设备列表；`machine_id` 只用于标记本机。
pub fn devices(
    session_token: &str,
    machine_id: &str,
) -> Result<Vec<CenterDeviceInfo>, CenterApiError> {
    if !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/devices?machine_id={}",
        machine_id.trim()
    ));
    let value = get_auth(&url, session_token)?;
    let list = value
        .get("devices")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    serde_json::from_value(list)
        .map_err(|e| CenterApiError::Protocol(format!("设备列表字段缺失：{e}")))
}

/// 重命名设备；空字符串表示恢复默认名称。
pub fn rename_device(
    session_token: &str,
    machine_id: &str,
    alias: &str,
) -> Result<(), CenterApiError> {
    if !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/devices/{}/alias",
        machine_id.trim()
    ));
    put_auth(
        &url,
        session_token,
        &serde_json::json!({ "alias": alias }),
    )?;
    Ok(())
}

/// 移除（`block=false`）或封禁（`block=true`）当前账号的一台设备。
pub fn remove_device(
    session_token: &str,
    machine_id: &str,
    current_machine_id: Option<&str>,
    block: bool,
) -> Result<(), CenterApiError> {
    if !uuid_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    if let Some(current) = current_machine_id {
        if !uuid_id(current) {
            return Err(CenterApiError::Protocol("当前设备标识格式不合法".into()));
        }
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/devices/{}",
        machine_id.trim()
    ));
    delete_auth_json(
        &url,
        session_token,
        &serde_json::json!({
            "block": block,
            "current_machine_id": current_machine_id.map(str::trim),
        }),
    )?;
    Ok(())
}

/// 当前账号的封禁设备列表。
pub fn blocked_devices(session_token: &str) -> Result<Vec<BlockedDeviceInfo>, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/devices/blocked");
    let value = get_auth(&url, session_token)?;
    let list = value
        .get("blocked")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    serde_json::from_value(list)
        .map_err(|e| CenterApiError::Protocol(format!("封禁列表字段缺失：{e}")))
}

/// 解除设备封禁。
pub fn unblock_device(session_token: &str, machine_id: &str) -> Result<(), CenterApiError> {
    if !uuid_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/devices/blocked/{}",
        machine_id.trim()
    ));
    delete_auth(&url, session_token)?;
    Ok(())
}

fn service_from(value: serde_json::Value) -> Result<CenterServiceInfo, CenterApiError> {
    let service = value
        .get("service")
        .cloned()
        .ok_or_else(|| CenterApiError::Protocol("服务响应缺少 service 字段".into()))?;
    serde_json::from_value(service)
        .map_err(|e| CenterApiError::Protocol(format!("服务字段缺失：{e}")))
}

/// 我的服务快捷入口列表。
pub fn services(session_token: &str) -> Result<Vec<CenterServiceInfo>, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/services");
    let value = get_auth(&url, session_token)?;
    let list = value
        .get("services")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    serde_json::from_value(list)
        .map_err(|e| CenterApiError::Protocol(format!("服务列表字段缺失：{e}")))
}

/// 新增服务快捷入口。
pub fn create_service(
    session_token: &str,
    draft: &ServiceDraft,
) -> Result<CenterServiceInfo, CenterApiError> {
    if !safe_id(&draft.network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let url = bin_config::center::api_url("/api/client/services");
    service_from(post_auth(&url, session_token, draft)?)
}

/// 修改服务快捷入口。
pub fn update_service(
    session_token: &str,
    service_id: &str,
    draft: &ServiceDraft,
) -> Result<CenterServiceInfo, CenterApiError> {
    if !safe_id(service_id) || !safe_id(&draft.network_id) {
        return Err(CenterApiError::Protocol("服务或房间标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/services/{}",
        service_id.trim()
    ));
    service_from(put_auth(&url, session_token, draft)?)
}

/// 删除服务快捷入口。
pub fn delete_service(
    session_token: &str,
    service_id: &str,
) -> Result<(), CenterApiError> {
    if !safe_id(service_id) {
        return Err(CenterApiError::Protocol("服务标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/services/{}",
        service_id.trim()
    ));
    let value = delete_auth(&url, session_token)?;
    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        Ok(())
    } else {
        Err(CenterApiError::Protocol("删除服务的响应缺少 ok".into()))
    }
}

/// 我的房间列表。
pub fn rooms(session_token: &str, machine_id: &str) -> Result<Vec<RoomInfo>, CenterApiError> {
    if !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks?machine_id={}",
        machine_id.trim()
    ));
    let value = get_auth(&url, session_token)?;
    let list = value
        .get("rooms")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    serde_json::from_value(list)
        .map_err(|e| CenterApiError::Protocol(format!("房间列表字段缺失：{e}")))
}

/// 客户端可选择的服务器组列表（只含展示字段，不含服务器端点）。
pub fn server_groups(session_token: &str) -> Result<Vec<ServerGroupInfo>, CenterApiError> {
    let url = bin_config::center::api_url("/api/client/server-groups");
    let value = get_auth(&url, session_token)?;
    let list = value
        .get("groups")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    serde_json::from_value(list)
        .map_err(|e| CenterApiError::Protocol(format!("服务器组列表字段缺失：{e}")))
}

/// 创建房间并绑定服务器组（节点只能通过服务器组参与组网），创建者自动加入。
pub fn create_room(
    session_token: &str,
    machine_id: &str,
    display_name: &str,
    server_group_id: &str,
) -> Result<RoomInfo, CenterApiError> {
    if !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("设备标识格式不合法".into()));
    }
    let server_group_id = server_group_id.trim();
    if !safe_id(server_group_id) {
        return Err(CenterApiError::Protocol(
            "创建房间必须选择一个有效的服务器组".into(),
        ));
    }
    let url = bin_config::center::api_url("/api/client/networks");
    room_from(post_auth(
        &url,
        session_token,
        &CreateRoomReq {
            machine_id: machine_id.trim(),
            display_name,
            server_group_id,
        },
    )?)
}

/// 加入房间。
pub fn join_room(
    session_token: &str,
    network_id: &str,
    machine_id: &str,
) -> Result<RoomInfo, CenterApiError> {
    if !safe_id(network_id) || !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("房间或设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/join",
        network_id.trim()
    ));
    room_from(post_auth(
        &url,
        session_token,
        &MachineReq {
            machine_id: machine_id.trim(),
        },
    )?)
}

/// 退出房间（幂等）。
pub fn leave_room(
    session_token: &str,
    network_id: &str,
    machine_id: &str,
) -> Result<RoomInfo, CenterApiError> {
    if !safe_id(network_id) || !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("房间或设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/leave",
        network_id.trim()
    ));
    room_from(post_auth(
        &url,
        session_token,
        &MachineReq {
            machine_id: machine_id.trim(),
        },
    )?)
}

/// 重命名房间（只改展示名，组网模式、网段与密钥保持中心原值）。
pub fn rename_room(
    session_token: &str,
    network_id: &str,
    machine_id: &str,
    display_name: &str,
) -> Result<RoomInfo, CenterApiError> {
    if !safe_id(network_id) || !safe_id(machine_id) {
        return Err(CenterApiError::Protocol("房间或设备标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}?machine_id={}",
        network_id.trim(),
        machine_id.trim()
    ));
    room_from(put_auth(
        &url,
        session_token,
        &serde_json::json!({ "display_name": display_name }),
    )?)
}

/// 删除房间（房主专属；中心会一并撤销好友共享并同步到对方设备）。
pub fn delete_room(session_token: &str, network_id: &str) -> Result<(), CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}",
        network_id.trim()
    ));
    let value = delete_auth(&url, session_token)?;
    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        Ok(())
    } else {
        Err(CenterApiError::Protocol("删除房间的响应缺少 ok".into()))
    }
}

/// 把房间成员列表里的 `device:<id>` 条目转成可放进 URL 的路径片段。
fn member_path(raw: &str) -> Result<String, CenterApiError> {
    let id = raw
        .trim()
        .strip_prefix("device:")
        .ok_or_else(|| CenterApiError::Protocol("共享成员请使用撤销共享".into()))?;
    if !safe_id(id) {
        return Err(CenterApiError::Protocol("成员标识格式不合法".into()));
    }
    Ok(format!("device%3A{}", id.trim()))
}

fn member_ref_path(raw: &str) -> Result<String, CenterApiError> {
    let raw = raw.trim();
    if let Some(id) = raw.strip_prefix("device:") {
        if !safe_id(id) {
            return Err(CenterApiError::Protocol("成员标识格式不合法".into()));
        }
        return Ok(format!("device%3A{}", id.trim()));
    }
    if let Some(id) = raw.strip_prefix("share:") {
        if !uuid_id(id) {
            return Err(CenterApiError::Protocol("共享成员标识格式不合法".into()));
        }
        return Ok(format!("share%3A{}", id.trim().to_ascii_lowercase()));
    }
    Err(CenterApiError::Protocol("成员标识格式不合法".into()))
}

#[derive(Serialize)]
struct UpdateRoomMemberReq<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    virtual_ipv4: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'a str>,
}

/// 房主更新成员的固定虚拟 IP 或备注；空字符串表示恢复自动分配 / 清除备注。
pub fn update_room_member(
    session_token: &str,
    network_id: &str,
    member_key: &str,
    virtual_ipv4: Option<&str>,
    note: Option<&str>,
) -> Result<RoomMemberUpdateOutcome, CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    if virtual_ipv4.is_none() && note.is_none() {
        return Err(CenterApiError::Protocol("请至少修改一项成员信息".into()));
    }
    let member = member_ref_path(member_key)?;
    let ip = virtual_ipv4.map(str::trim);
    if let Some(raw) = ip {
        if !raw.is_empty() && raw.parse::<std::net::Ipv4Addr>().is_err() {
            return Err(CenterApiError::Protocol(
                "虚拟 IP 格式不正确，请填写 IPv4 地址".into(),
            ));
        }
    }
    let note = note.map(str::trim);
    if let Some(raw) = note {
        if raw.chars().count() > 60 || raw.chars().any(char::is_control) {
            return Err(CenterApiError::Protocol("备注需为 1..=60 个可见字符".into()));
        }
    }
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/members/{member}",
        network_id.trim()
    ));
    let value = patch_auth(
        &url,
        session_token,
        &UpdateRoomMemberReq {
            virtual_ipv4: ip,
            note,
        },
    )?;
    if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        return Err(CenterApiError::Protocol("更新成员信息的响应缺少 ok".into()));
    }
    Ok(RoomMemberUpdateOutcome {
        sync_errors: value
            .get("sync_errors")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize,
    })
}

/// 把设备成员移出房间（共享成员走撤销共享）。
pub fn remove_room_member(
    session_token: &str,
    network_id: &str,
    member_key: &str,
) -> Result<(), CenterApiError> {
    if !safe_id(network_id) {
        return Err(CenterApiError::Protocol("房间标识格式不合法".into()));
    }
    let member = member_path(member_key)?;
    let url = bin_config::center::api_url(&format!(
        "/api/client/networks/{}/members/{member}",
        network_id.trim()
    ));
    let value = delete_auth(&url, session_token)?;
    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        Ok(())
    } else {
        Err(CenterApiError::Protocol("移除成员的响应缺少 ok".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn one_shot_stream_url(response: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer);
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        });
        format!("http://{address}/api/client/events")
    }

    #[test]
    fn error_body_is_surfaced() {
        let err = decode(401, r#"{"error":"用户名或密码错误"}"#).unwrap_err();
        match err {
            CenterApiError::Rejected { status, message } => {
                assert_eq!(status, 401);
                assert_eq!(message, "用户名或密码错误");
            }
            other => panic!("unexpected: {other}"),
        }
    }

    #[test]
    fn network_error_does_not_retain_transport_details() {
        let err = network_error(
            "error sending request for url (http://127.0.0.1:18080/api/session?token=secret)",
        );
        assert_eq!(err, CenterApiError::Network);
        let text = err.to_string();
        assert_eq!(text, "无法连接中心服务");
        assert!(!text.contains("127.0.0.1"));
        assert!(!text.contains("token"));
    }

    #[test]
    fn rejection_retry_policy_distinguishes_business_from_transient_statuses() {
        for status in [400, 401, 403, 404, 409, 422] {
            assert!(CenterApiError::Rejected {
                status,
                message: "业务拒绝".into()
            }
            .is_permanent_rejection());
        }
        for status in [408, 429, 500, 502, 503] {
            assert!(!CenterApiError::Rejected {
                status,
                message: "暂不可用".into()
            }
            .is_permanent_rejection());
        }
        assert!(!CenterApiError::Network.is_permanent_rejection());
    }

    #[test]
    fn session_response_requires_config_server() {
        let value = serde_json::json!({
            "token": "t",
            "username": "bob",
            "config_server": "udp://center:22020"
        });
        let s = to_session(value).unwrap();
        assert_eq!(s.username, "bob");
        assert_eq!(s.config_server, "udp://center:22020");

        let missing = serde_json::json!({"token":"t","username":"bob"});
        assert!(to_session(missing).is_err());
    }

    #[test]
    fn unauthorized_is_recognized() {
        let err = decode(401, r#"{"error":"令牌无效"}"#).unwrap_err();
        assert!(err.is_unauthorized());
        let err = decode(500, r#"{"error":"boom"}"#).unwrap_err();
        assert!(!err.is_unauthorized());
    }

    #[test]
    fn room_list_parses_display_fields_only() {
        let value = serde_json::json!({
            "rooms": [{
                "network_id": "abc",
                "display_name": "研发房间",
                "network_name": "room-abc",
                "networking_method": "standalone",
                "member_count": 2,
                "online_member_count": 1,
                "joined": true
            }]
        });
        let rooms: Vec<RoomInfo> =
            serde_json::from_value(value["rooms"].clone()).unwrap();
        assert_eq!(rooms.len(), 1);
        assert_eq!(rooms[0].display_name, "研发房间");
        assert!(rooms[0].joined);
        assert_eq!(rooms[0].virtual_cidr, None);

        let missing = serde_json::json!([{"display_name": "x"}]);
        assert!(serde_json::from_value::<Vec<RoomInfo>>(missing).is_err());
    }

    #[test]
    fn shared_room_parse_keeps_access_level() {
        let room: RoomInfo = serde_json::from_value(serde_json::json!({
            "network_id": "room-view",
            "display_name": "只读演示房间",
            "network_name": "",
            "networking_method": "",
            "member_count": 0,
            "online_member_count": 0,
            "joined": false,
            "shared": true,
            "share_access": "view",
            "share_state": "active"
        }))
        .unwrap();
        assert!(room.shared);
        assert!(!room.joined);
        assert_eq!(room.share_access.as_deref(), Some("view"));
        // 旧中心没有 is_owner：保持 None，由界面用 !shared 兜底。
        assert!(room.is_owner.is_none());

        let friends: FriendsInfo = serde_json::from_value(serde_json::json!({
            "friends": [{
                "user_id": 7,
                "username": "bob",
                "online": true,
                "device_count": 1,
                "shared_rooms": [{
                    "network_id": "room-view",
                    "display_name": "只读演示房间",
                    "state": "active",
                    "access": "view"
                }]
            }],
            "incoming": [],
            "outgoing": []
        }))
        .unwrap();
        assert_eq!(friends.friends[0].shared_rooms[0].access, "view");
    }

    #[test]
    fn room_view_carries_no_server_or_secret_fields() {
        let room = RoomInfo {
            network_id: "abc".into(),
            display_name: "a".into(),
            network_name: "room-a".into(),
            networking_method: "manual".into(),
            virtual_cidr: Some("10.144.1.0/24".into()),
            virtual_ipv4: None,
            member_count: 1,
            online_member_count: 0,
            joined: true,
            shared: false,
            invited: false,
            is_owner: Some(true),
            owner_username: None,
            share_state: None,
            share_access: None,
            friend_share_count: 0,
            friend_share_online_count: 0,
            pending_request_count: 0,
            sync_failed_count: 0,
            server_group: Some(RoomServerGroupInfo {
                group_id: "24d7328f-fa99-4483-b586-a680182468ac".into(),
                name: "华南节点".into(),
                enabled_node_count: 2,
                available: true,
            }),
        };
        let v = serde_json::to_value(&room).unwrap();
        let obj = v.as_object().unwrap();
        for key in ["peer_urls", "network_secret", "config_server", "public_server_url"] {
            assert!(!obj.contains_key(key), "展示层不应出现 {key}");
        }
        let group = obj
            .get("server_group")
            .and_then(serde_json::Value::as_object)
            .unwrap();
        assert_eq!(
            group.get("name").and_then(serde_json::Value::as_str),
            Some("华南节点")
        );
        for key in ["endpoint", "nodes", "peer_urls", "machine_id"] {
            assert!(!group.contains_key(key), "服务器组展示不应出现 {key}");
        }
    }

    #[test]
    fn invites_parse_and_keep_plaintext_only_in_creation() {
        let created: CreatedRoomInvite = serde_json::from_value(serde_json::json!({
            "invite": {
                "invite_id": "24d7328f-fa99-4483-b586-a680182468ac",
                "network_id": "room-1",
                "max_uses": 5,
                "used_count": 0,
                "expires_at": 1700003600,
                "revoked": false,
                "created_at": 1700000000
            },
            "code": "0123-4567-89AB-CDEF-0123-4567"
        }))
        .unwrap();
        assert_eq!(created.invite.max_uses, 5);
        assert_eq!(created.code, "0123-4567-89AB-CDEF-0123-4567");

        // 列表项只有展示字段，不能带 code。
        let list: Vec<RoomInviteInfo> = serde_json::from_value(serde_json::json!([{
            "invite_id": "i1",
            "network_id": "room-1",
            "max_uses": 1,
            "used_count": 1,
            "expires_at": 1700003600,
            "revoked": true,
            "created_at": 1700000000
        }]))
        .unwrap();
        assert_eq!(list[0].used_count, 1);
        assert!(list[0].revoked);

        let room: RoomInfo = serde_json::from_value(serde_json::json!({
            "network_id": "room-1",
            "display_name": "研发房间",
            "network_name": "room-1",
            "networking_method": "Manual",
            "shared": true,
            "invited": true,
            "share_state": "active",
            "owner_username": "alice"
        }))
        .unwrap();
        assert!(room.invited && room.shared);
    }

    #[test]
    fn devices_parse_rooms_and_flags() {
        let list: Vec<CenterDeviceInfo> = serde_json::from_value(serde_json::json!([{
            "machine_id": "018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11",
            "name": "办公电脑",
            "alias": "办公电脑",
            "hostname": "demo-pc",
            "os": "Windows 11 26100",
            "version": "2.7.1",
            "online": true,
            "is_self": true,
            "last_seen_time": "2026-12-14T10:00:00Z",
            "rooms": [{
                "network_id": "room-1",
                "display_name": "研发房间",
                "virtual_ipv4": "10.144.1.2",
                "kind": "member"
            }, {
                "network_id": "room-2",
                "display_name": "受邀房间",
                "kind": "shared"
            }]
        }]))
        .unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].is_self && list[0].online);
        assert_eq!(list[0].name, "办公电脑");
        assert_eq!(list[0].rooms.len(), 2);
        assert_eq!(list[0].rooms[0].virtual_ipv4.as_deref(), Some("10.144.1.2"));
        assert_eq!(list[0].rooms[1].kind, "shared");

        // 旧中心/空字段不能导致整页解析失败。
        let sparse: Vec<CenterDeviceInfo> =
            serde_json::from_value(serde_json::json!([{"machine_id": "m1"}])).unwrap();
        assert_eq!(sparse[0].name, "");
        assert!(!sparse[0].online);
    }

    #[test]
    fn room_request_ids_are_restricted() {
        assert!(safe_id("24d7328f-fa99-4483-b586-a680182468ac"));
        assert!(safe_id("room-abc"));
        assert!(!safe_id(""));
        assert!(!safe_id("../secret"));
        assert!(!safe_id("a b"));
        assert!(!safe_id("a/b"));
    }

    #[test]
    fn create_room_requires_server_group_before_network() {
        let machine = "11111111-2222-3333-4444-555555555555";
        for group in ["", "   ", "../servers"] {
            let err = create_room("token", machine, "研发房间", group).unwrap_err();
            assert!(matches!(err, CenterApiError::Protocol(_)));
        }
    }

    #[test]
    fn hostname_sync_parses_counts() {
        let sync: HostnameSync = serde_json::from_value(serde_json::json!({
            "hostname": "研发张三",
            "checked": 3,
            "updated": 2,
            "failed": 1
        }))
        .unwrap();
        assert_eq!(sync.hostname, "研发张三");
        assert_eq!((sync.checked, sync.updated, sync.failed), (3, 2, 1));

        // 旧中心可能只回 hostname；计数缺省为 0，不能因此报协议错误。
        let old: HostnameSync =
            serde_json::from_value(serde_json::json!({"hostname": "bob"})).unwrap();
        assert_eq!(old.hostname, "bob");
        assert_eq!(old.checked, 0);
    }

    #[test]
    fn friends_and_shared_rooms_parse() {
        let friends: FriendsInfo = serde_json::from_value(serde_json::json!({
            "friends": [{
                "user_id": 10,
                "username": "alice",
                "online": true,
                "device_count": 2,
                "shared_rooms": [{
                    "network_id": "room-1",
                    "display_name": "研发房间",
                    "state": "active"
                }]
            }],
            "incoming": [{
                "request_id": 3,
                "user_id": 11,
                "username": "bob",
                "message": "hi",
                "created_at": 1700000000
            }],
            "outgoing": []
        }))
        .unwrap();
        assert_eq!(friends.friends[0].shared_rooms[0].display_name, "研发房间");
        assert_eq!(friends.incoming[0].request_id, 3);

        let room: RoomInfo = serde_json::from_value(serde_json::json!({
            "network_id": "room-1",
            "display_name": "研发房间",
            "network_name": "room-1",
            "networking_method": "Manual",
            "member_count": 0,
            "online_member_count": 0,
            "joined": true,
            "shared": true,
            "owner_username": "alice",
            "share_state": "active",
            "virtual_ipv4": "10.144.2.254"
        }))
        .unwrap();
        assert!(room.shared);
        assert_eq!(room.owner_username.as_deref(), Some("alice"));
        assert_eq!(room.virtual_ipv4.as_deref(), Some("10.144.2.254"));
    }

    #[test]
    fn room_members_parse_mixed_kinds() {
        let info: RoomMembersInfo = serde_json::from_value(serde_json::json!({
            "room_id": "room-1",
            "can_manage": true,
            "members": [
                {
                    "key": "device:a",
                    "name": "alice",
                    "virtual_ipv4": "10.144.1.2",
                    "online": true,
                    "kind": "device",
                    "is_self": false,
                    "removable": false,
                    "friend_user_id": null,
                    "friend_username": null,
                    "share_state": null
                },
                {
                    "key": "share:b",
                    "name": "bob-pc",
                    "virtual_ipv4": "10.144.1.3",
                    "online": false,
                    "kind": "friend",
                    "is_self": false,
                    "removable": true,
                    "friend_user_id": 9,
                    "friend_username": "bob",
                    "share_state": "active"
                }
            ]
        }))
        .unwrap();
        assert!(info.can_manage);
        assert_eq!(info.members.len(), 2);
        assert_eq!(info.members[0].kind, "device");
        assert!(info.members[0].online);
        assert_eq!(info.members[1].friend_user_id, Some(9));
        assert_eq!(info.members[1].friend_username.as_deref(), Some("bob"));
        assert!(info.members[1].removable);

        // 旧中心没有 can_manage 字段时默认只读，绝不默认给管理权。
        let old: RoomMembersInfo =
            serde_json::from_value(serde_json::json!({"members": []})).unwrap();
        assert!(!old.can_manage);
    }

    #[test]
    fn room_member_details_and_editable_flag_parse() {
        let info: RoomMembersInfo = serde_json::from_value(serde_json::json!({
            "can_manage": true,
            "members": [{
                "key": "device:a",
                "name": "laptop-02",
                "virtual_ipv4": "10.144.1.20",
                "fixed_ipv4": "10.144.1.20",
                "online": true,
                "kind": "device",
                "removable": true,
                "os": "Ubuntu 24.04",
                "version": "2.7.1",
                "last_seen": "2026-12-16T08:00:00Z",
                "note": "研发测试机",
                "editable": true
            }]
        }))
        .unwrap();
        let member = &info.members[0];
        assert_eq!(member.fixed_ipv4.as_deref(), Some("10.144.1.20"));
        assert_eq!(member.os.as_deref(), Some("Ubuntu 24.04"));
        assert_eq!(member.version.as_deref(), Some("2.7.1"));
        assert_eq!(member.last_seen.as_deref(), Some("2026-12-16T08:00:00Z"));
        assert_eq!(member.note.as_deref(), Some("研发测试机"));
        assert!(member.editable);

        let old: RoomMemberInfo = serde_json::from_value(serde_json::json!({
            "key": "device:old",
            "name": "old"
        }))
        .unwrap();
        assert!(!old.editable);
        assert!(old.note.is_none());
    }

    #[test]
    fn room_response_requires_room_key() {
        let err = room_from(serde_json::json!({"ok": true})).unwrap_err();
        assert!(matches!(err, CenterApiError::Protocol(_)));
        let room = room_from(serde_json::json!({
            "room": {
                "network_id": "abc",
                "display_name": "a",
                "network_name": "room-a",
                "networking_method": "standalone",
                "joined": false
            }
        }))
        .unwrap();
        assert_eq!(room.network_id, "abc");
        assert!(!room.joined);
    }

    #[test]
    fn service_parse_keeps_room_name_and_defaults() {
        let service = service_from(serde_json::json!({
            "service": {
                "id": "3f1c0f0e-8f2a-4d3b-9a1e-2b7c6d5e4f30",
                "network_id": "room-1",
                "room_name": "研发房间",
                "name": "NAS 管理页",
                "kind": "http",
                "host": "10.144.1.5",
                "port": 5000
            }
        }))
        .unwrap();
        assert_eq!(service.room_name.as_deref(), Some("研发房间"));
        assert_eq!(service.port, 5000);
        assert_eq!(service.username, "");
        assert_eq!(service.note, "");
        assert_eq!(service.created_at, 0);
    }

    #[test]
    fn member_path_is_device_only_and_escaped() {
        assert_eq!(
            member_path("device:4ABCF8D1-3C72-46F0-9589-9816117F15F3").ok().as_deref(),
            Some("device%3A4ABCF8D1-3C72-46F0-9589-9816117F15F3")
        );
        // 共享成员必须走撤销共享，不能当成官方成员移除。
        assert!(member_path("share:bob").is_err());
        assert!(member_path("device:").is_err());
        assert!(member_path("device:a/b").is_err());
        assert_eq!(
            member_ref_path("share:4ABCF8D1-3C72-46F0-9589-9816117F15F3")
                .ok()
                .as_deref(),
            Some("share%3A4abcf8d1-3c72-46f0-9589-9816117f15f3")
        );
        assert!(member_ref_path("share:not-a-uuid").is_err());
        assert!(member_ref_path("device:a/b").is_err());
    }

    #[test]
    fn update_room_member_validates_before_network() {
        let device = "device:4ABCF8D1-3C72-46F0-9589-9816117F15F3";
        for (ip, note) in [
            (None, None),
            (Some("not-an-ip"), None),
            (Some("10.144.1.500"), None),
        ] {
            let err = update_room_member("token", "room-1", device, ip, note).unwrap_err();
            assert!(matches!(err, CenterApiError::Protocol(_)), "{err}");
        }
        let long_note = "x".repeat(61);
        let err = update_room_member("token", "room-1", device, None, Some(&long_note)).unwrap_err();
        assert!(matches!(err, CenterApiError::Protocol(_)));
        let err = update_room_member("token", "room-1", "share:bad", Some(""), None).unwrap_err();
        assert!(matches!(err, CenterApiError::Protocol(_)));
    }

    #[test]
    fn rotate_secret_outcome_keeps_counts() {
        let outcome: RotateSecretOutcome = serde_json::from_value(serde_json::json!({
            "ok": true,
            "reconnect_required": true,
            "shares_synced": 3,
            "share_errors": 1
        }))
        .unwrap();
        assert!(outcome.reconnect_required);
        assert_eq!(outcome.shares_synced, 3);
        assert_eq!(outcome.share_errors, 1);

        let empty: RotateSecretOutcome = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(!empty.reconnect_required);
        assert_eq!(empty.shares_synced, 0);
    }

    #[test]
    fn security_parse_keeps_current_flag_and_login_history() {
        let info: SecurityInfo = serde_json::from_value(serde_json::json!({
            "sessions": [
                {
                    "id": "8a1f",
                    "label": "办公电脑",
                    "current": true,
                    "created_at": 1_766_000_000,
                    "last_seen": 1_766_000_100
                },
                {
                    "id": "b2c3",
                    "label": "家里台式机",
                    "current": false,
                    "created_at": 1_765_000_000,
                    "last_seen": 1_765_000_500
                }
            ],
            "logins": [
                {"ts": "2026-12-14 10:00:00", "action": "auth.login", "result": "ok"},
                {"ts": "2026-12-14 09:00:00", "action": "auth.login", "result": "denied"}
            ]
        }))
        .unwrap();
        assert_eq!(info.sessions.len(), 2);
        assert!(info.sessions[0].current);
        assert_eq!(info.sessions[1].label, "家里台式机");
        assert_eq!(info.logins.len(), 2);
        assert_eq!(info.logins[1].result, "denied");
    }

    #[test]
    fn security_parse_tolerates_missing_fields() {
        let info: SecurityInfo = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(info.sessions.is_empty());
        assert!(info.logins.is_empty());
    }

    #[test]
    fn stream_response_classification_is_privacy_safe() {
        assert!(classify_stream_response(200, Some("text/event-stream")).is_ok());
        assert_eq!(
            classify_stream_response(401, Some("application/json")),
            Err(EventStreamError::Unauthorized)
        );
        assert_eq!(
            classify_stream_response(404, Some("application/json")),
            Err(EventStreamError::Unsupported)
        );
        assert_eq!(
            classify_stream_response(200, Some("text/html")),
            Err(EventStreamError::Unsupported)
        );
        let retry = classify_stream_response(503, None).unwrap_err();
        assert!(!retry.summary().contains("http"));
    }

    #[test]
    fn stream_transport_degrades_for_missing_or_disabled_sse() {
        let not_found = one_shot_stream_url(
            "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        );
        assert_eq!(
            stream_events_from(&not_found, "test-token", || true, |_| {}),
            Err(EventStreamError::Unsupported)
        );

        let method_not_allowed = one_shot_stream_url(
            "HTTP/1.1 405 Method Not Allowed\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        );
        assert_eq!(
            stream_events_from(&method_not_allowed, "test-token", || true, |_| {}),
            Err(EventStreamError::Unsupported)
        );
    }

    #[test]
    fn stream_transport_returns_session_end_without_exposing_payload() {
        let sse = one_shot_stream_url(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: ready\ndata: {\"revision\":1}\n\nevent: session\ndata: {\"reason\":\"revoked\"}\n\n",
        );
        let mut names = Vec::new();
        let end = stream_events_from(&sse, "test-token", || true, |event| {
            names.push(event.event.clone());
        })
        .unwrap();
        assert_eq!(end, EventStreamEnd::SessionEnded);
        assert_eq!(names, vec!["ready", "session"]);
    }

    #[test]
    fn device_remove_and_unblock_validate_ids_before_network() {
        let bad = remove_device("token", "not-a-uuid", None, false);
        assert!(matches!(bad, Err(CenterApiError::Protocol(_))));
        let bad_current = remove_device(
            "token",
            "11111111-2222-3333-4444-555555555555",
            Some("not-a-uuid"),
            true,
        );
        assert!(matches!(bad_current, Err(CenterApiError::Protocol(_))));
        let bad_unblock = unblock_device("token", "not-a-uuid");
        assert!(matches!(bad_unblock, Err(CenterApiError::Protocol(_))));
    }
}
