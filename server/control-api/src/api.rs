use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, MatchedPath, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, post, put},
    Json, Router,
};
use std::convert::Infallible;
use tokio::sync::broadcast::error::RecvError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    trace::TraceLayer,
};

use crate::{
    audit::Audit,
    central_db::CentralDb,
    device_access::DeviceAccessStore,
    easytier::WebClient,
    events::{BusEvent, EventBus, EventKind, SseLeaseError, SubscribeError},
    metrics::Metrics,
    node_verify::{NodeVerifyError, ServerNodeVerifier},
    rate_limit::RateLimiters,
    server_groups::{
        GlobalNetworkingMode, NodeVerification, ServerGroupError, ServerGroupStore,
        ServerNodePatch,
    },
    sessions::{Session, SessionStore},
    social::SocialDb,
    user_tiers::{
        TrafficEntitlement, UserTierError, UserTierInput, UserTierStore,
    },
    users::Users,
};
use bintier_relay_gateway::policy::{OverQuotaPolicy, RoomPolicy};
use bintier_relay_gateway::store::{RelayStore, RelayStoreError, RoomKey};
use crate::config::RelayConfig;

use tower_http::trace::DefaultOnResponse;
use tracing::Level;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 管理台使用不透明引用调用节点、成员与邀请码操作，响应与 DOM 均不携带
/// 真实 `machine_id`、接入地址或凭据标识。
fn admin_ref(kind: &str, raw: &str) -> String {
    let digest = Sha256::digest(format!("bintier-admin:{kind}:{raw}").as_bytes());
    format!("{kind}_{}", &hex::encode(digest)[..24])
}

fn device_ref(machine_id: &str) -> String {
    admin_ref("dev", machine_id)
}

fn credential_ref(credential_id: &str) -> String {
    admin_ref("inv", credential_id)
}

/// 新建一个登录会话。令牌由调用方生成，会话 id 单独生成，
/// 避免把 Bearer 令牌暴露给「登录设备列表」。
fn new_session(
    user: crate::users::UserRow,
    cookie: String,
    machine_id: Option<String>,
) -> Session {
    let now = now_secs();
    Session {
        id: uuid::Uuid::new_v4().to_string(),
        user_id: user.id,
        username: user.username,
        is_admin: user.is_admin,
        cookie,
        machine_id,
        created_at: now,
        last_seen: now,
    }
}

#[derive(Clone)]
pub struct AppState {
    pub web: Arc<WebClient>,
    pub sessions: Arc<SessionStore>,
    pub device_access: Arc<DeviceAccessStore>,
    pub limiters: Arc<RateLimiters>,
    pub central: Arc<CentralDb>,
    pub social: Arc<SocialDb>,
    pub users: Arc<Users>,
    pub user_tiers: Arc<UserTierStore>,
    pub audit: Arc<Audit>,
    /// EasyTier 服务器节点与服务器组（动态绑定）。
    pub server_groups: Arc<ServerGroupStore>,
    /// EasyTier 服务器节点内核版本准入验证器。
    pub node_verifier: Arc<dyn ServerNodeVerifier>,
    /// 下发给已登录客户端的 config-server 入口（不含令牌）。
    pub config_server_url: String,
    pub metrics: Arc<Metrics>,
    /// `/metrics` 的独立访问令牌；空表示不挂载指标路由。
    pub metrics_token: Option<String>,
    /// 指标令牌轮换窗口内仍可接受的旧令牌。
    pub metrics_token_previous: Option<String>,
    pub events: Arc<EventBus>,
    /// 受管数据面的房间策略与路由（内部标识，永不返回给客户端）。
    pub relay_store: Arc<RelayStore>,
    pub relay_config: RelayConfig,
    /// 浏览器跨域 Origin 白名单；为空时不启用 CORS。
    pub cors_origins: Vec<String>,
    /// 优雅停机信号；触发后 SSE 长连接主动结束，避免阻塞进程退出。
    pub shutdown: Option<tokio::sync::watch::Receiver<bool>>,
}

/// 单个 API 请求体的上限。控制面只接收小型 JSON 命令与备注，不需要上传大文件。
pub const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;

pub fn router(state: AppState) -> Router {
    let mut api = Router::new()
        .route("/api/health", get(health))
        .route("/api/ready", get(readiness))
        .route("/api/session", post(login))
        .route("/api/session", axum::routing::delete(logout))
        .route("/api/session/me", get(me))
        .route("/api/register", post(register))
        .route("/api/client/center-info", get(center_info))
        .route("/api/client/profile", get(client_profile))
        .route("/api/client/events", get(client_events))
        .route(
            "/api/client/networks",
            get(client_networks).post(client_room_create),
        )
        .route(
            "/api/client/networks/{id}",
            put(client_room_rename).delete(client_room_delete),
        )
        .route(
            "/api/client/networks/sync-hostname",
            post(client_sync_hostname),
        )
        .route("/api/client/devices", get(client_devices))
        .route(
            "/api/client/devices/{machine_id}/alias",
            put(client_device_alias),
        )
        .route(
            "/api/client/devices/blocked",
            get(client_blocked_devices),
        )
        .route(
            "/api/client/devices/blocked/{machine_id}",
            delete(client_device_unblock),
        )
        .route(
            "/api/client/devices/{machine_id}",
            delete(client_device_remove),
        )
        .route(
            "/api/client/services",
            get(client_services).post(client_service_create),
        )
        .route(
            "/api/client/services/{id}",
            put(client_service_update).delete(client_service_delete),
        )
        .route("/api/client/security", get(client_security))
        .route("/api/client/security/password", post(client_password_change))
        .route(
            "/api/client/security/sessions",
            axum::routing::delete(client_revoke_other_sessions),
        )
        .route(
            "/api/client/security/sessions/{id}",
            axum::routing::delete(client_revoke_session),
        )
        .route("/api/client/friends", get(client_friends))
        .route("/api/client/friends/requests", post(client_friend_request))
        .route(
            "/api/client/friends/requests/{id}/respond",
            post(client_friend_respond),
        )
        .route(
            "/api/client/friends/{user_id}",
            axum::routing::delete(client_friend_remove),
        )
        .route(
            "/api/client/networks/{id}/share",
            post(client_share_room),
        )
        .route(
            "/api/client/networks/{id}/rotate-secret",
            post(client_rotate_room_secret),
        )
        .route(
            "/api/client/networks/{id}/share/{friend_id}",
            axum::routing::delete(client_unshare_room),
        )
        .route(
            "/api/client/networks/{id}/members",
            get(client_network_members),
        )
        .route(
            "/api/client/networks/{id}/members/{member}",
            axum::routing::delete(client_room_member_remove).patch(client_room_member_update),
        )
        .route(
            "/api/client/networks/{id}/invites",
            get(client_list_invites).post(client_create_invite),
        )
        .route(
            "/api/client/networks/{id}/invites/{invite_id}",
            axum::routing::delete(client_revoke_invite),
        )
        .route(
            "/api/client/networks/{id}/invites/{invite_id}/uses",
            get(client_invite_uses),
        )
        .route("/api/client/invites/redeem", post(client_redeem_invite))
        .route(
            "/api/client/networks/{id}/shares/resync",
            post(client_resync_shares),
        )
        .route(
            "/api/client/networks/{id}/shares/{share_id}/approve",
            post(client_approve_share),
        )
        .route(
            "/api/client/networks/{id}/shares/{share_id}/reject",
            post(client_reject_share),
        )
        .route("/api/client/networks/{id}/join", post(client_room_join))
        .route("/api/client/networks/{id}/leave", post(client_room_leave))
        .route(
            "/api/user-tiers",
            get(admin_user_tiers).post(admin_create_user_tier),
        )
        .route(
            "/api/user-tiers/{tier_id}",
            axum::routing::patch(admin_update_user_tier).delete(admin_delete_user_tier),
        )
        .route("/api/users", get(list_users).post(admin_create_user))
        .route("/api/users/{id}", get(admin_user_detail))
        .route(
            "/api/users/{id}/password",
            post(admin_reset_password),
        )
        .route("/api/users/{id}/disable", post(admin_disable_user))
        .route("/api/users/{id}/enable", post(admin_enable_user))
        .route(
            "/api/users/{id}/room-limit",
            put(admin_set_user_room_limit),
        )
        .route("/api/users/{id}/tier", put(admin_set_user_tier))
        .route(
            "/api/users/{id}/sessions/revoke-all",
            post(admin_revoke_user_sessions),
        )
        .route(
            "/api/users/{id}/sessions/{session_id}",
            axum::routing::delete(admin_revoke_user_session),
        )
        .route("/api/overview", get(overview))
        .route("/api/online-members", get(online_members))
        .route("/api/audit", get(audit_list))
        .route("/api/audit/export", get(audit_export))
        .route(
            "/api/network-policy",
            get(admin_network_policy).put(admin_update_network_policy),
        )
        .route(
            "/api/server-nodes",
            get(admin_server_nodes).post(admin_create_server_node),
        )
        .route(
            "/api/server-nodes/{node_id}",
            axum::routing::patch(admin_update_server_node)
                .delete(admin_delete_server_node),
        )
        .route(
            "/api/server-groups",
            get(admin_server_groups).post(admin_create_server_group),
        )
        .route(
            "/api/server-groups/{group_id}",
            axum::routing::patch(admin_update_server_group)
                .delete(admin_delete_server_group),
        )
        .route(
            "/api/server-groups/{group_id}/nodes",
            put(admin_set_server_group_nodes),
        )
        .route("/api/client/server-groups", get(client_server_groups))
        .route("/api/servers", get(servers))
        .route("/api/networks", get(networks).post(create_network))
        .route(
            "/api/networks/{id}",
            get(network_detail)
                .patch(update_network)
                .delete(delete_network),
        )
        .route("/api/networks/{id}/members", get(network_members).post(add_members))
        .route(
            "/api/networks/{id}/members/{member_ref}",
            axum::routing::patch(update_member).delete(remove_member),
        )
        .route(
            "/api/networks/{id}/credentials",
            get(list_credentials).post(generate_credential),
        )
        .route(
            "/api/networks/{id}/credentials/{credential_ref}",
            axum::routing::delete(revoke_credential),
        )
        .route("/api/servers/{device_ref}/rooms", get(server_rooms))
        .route(
            "/api/servers/{device_ref}/disconnect",
            post(disconnect_server),
        )
        .route("/api/servers/{device_ref}/block", post(block_server))
        .route("/api/join", post(join_room));
    if state.metrics_token.is_some() {
        api = api.route("/metrics", get(metrics_endpoint));
    }
    let metrics = state.metrics.clone();
    let cors_origins = state.cors_origins.clone();
    let api = api.with_state(state);

    let mut app = Router::new()
        .merge(api)
        // 指标层在路由之后，能读到 MatchedPath；放在 Trace 内层避免重复计数。
        .layer(middleware::from_fn_with_state(metrics, record_http))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|req: &axum::http::Request<Body>| {
                    let id = req
                        .extensions()
                        .get::<RequestId>()
                        .map(|r| r.0.as_str())
                        .unwrap_or("unknown");
                    let route = req
                        .extensions()
                        .get::<MatchedPath>()
                        .map(|p| p.as_str())
                        .unwrap_or("unmatched");
                    tracing::info_span!(
                        "http_request",
                        request_id = %id,
                        method = %req.method(),
                        route = %route
                    )
                })
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        // 最外层：先生成请求 ID，再让 span/指标读取；响应路上补响应头。
        .layer(middleware::from_fn(request_id_middleware))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES));
    if let Some(cors) = cors_layer(&cors_origins) {
        app = app.layer(cors);
    }
    // 安全响应头放在最外层，保证包括 413、404、CORS 预检与错误响应在内的所有响应都携带。
    app.layer(middleware::from_fn(security_headers_middleware))
}

fn cors_layer(origins: &[String]) -> Option<CorsLayer> {
    if origins.is_empty() {
        return None;
    }
    let allowed: Vec<HeaderValue> = origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect();
    if allowed.is_empty() {
        return None;
    }
    Some(
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(allowed))
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::PATCH,
                Method::DELETE,
                Method::OPTIONS,
            ])
            .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
            .max_age(std::time::Duration::from_secs(600)),
    )
}

async fn security_headers_middleware(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

async fn wait_for_shutdown(mut rx: Option<tokio::sync::watch::Receiver<bool>>) {
    match rx.as_mut() {
        Some(rx) => {
            while rx.changed().await.is_ok() {
                if *rx.borrow() {
                    return;
                }
            }
        }
        None => std::future::pending::<()>().await,
    }
}

/// 请求 ID 只接受服务端生成的 UUID，不信任入站值，避免日志注入。
#[derive(Clone)]
struct RequestId(String);

async fn request_id_middleware(mut req: Request, next: Next) -> Response {
    let id = uuid::Uuid::new_v4().to_string();
    req.extensions_mut().insert(RequestId(id.clone()));
    let mut response = next.run(req).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}

fn method_label(method: &axum::http::Method) -> &'static str {
    match method.as_str() {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        _ => "OTHER",
    }
}

async fn record_http(
    State(metrics): State<Arc<Metrics>>,
    req: Request,
    next: Next,
) -> Response {
    let method = method_label(req.method());
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "unmatched".to_string());
    let skip = route == "/metrics";
    let started = std::time::Instant::now();
    metrics.request_started();
    let response = next.run(req).await;
    metrics.request_finished();
    if !skip {
        let status = response.status().as_u16();
        if route == "/api/client/events" {
            // 长连接只计请求数，不记耗时；活跃连接数看 sse_connections。
            metrics.observe_http_stream(method, &route, status);
        } else {
            metrics.observe_http(method, &route, status, started.elapsed());
        }
    }
    response
}

struct SseMetricsGuard(Arc<Metrics>);

impl Drop for SseMetricsGuard {
    fn drop(&mut self) {
        self.0.sse_disconnected();
    }
}

/// 实时事件流：只推送失效提示与每用户修订号，客户端收到后自行拉取视图。
async fn client_events(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let token = bearer(&headers).ok_or_else(|| ApiError::unauthorized("请先登录中心"))?;
    let s = require_session(&st, &headers).await?;
    let (subscription, mut rx) = st
        .events
        .subscribe(s.user_id, s.id.clone())
        .map_err(|e| match e {
            SubscribeError::TooMany => ApiError::too_many("实时连接过多，请关闭部分设备后再试"),
        })?;
    let lease = st
        .events
        .acquire_sse_lease(s.user_id)
        .await
        .map_err(|error| match error {
            SseLeaseError::TooMany => {
                ApiError::too_many("实时连接过多，请关闭部分设备后再试")
            }
            SseLeaseError::Db(error) => {
                tracing::warn!(error = %error, "共享 SSE 连接名额获取失败");
                ApiError::internal("实时连接名额暂时不可用，请稍后重试")
            }
        })?;
    st.metrics.sse_connected();
    let guard = SseMetricsGuard(st.metrics.clone());
    let sessions = st.sessions.clone();
    let metrics = st.metrics.clone();
    let shutdown = st.shutdown.clone();
    let stream = async_stream::stream! {
        let _guard = guard;
        let _subscription = subscription;
        let _lease = lease;
        let mut revalidate = tokio::time::interval(std::time::Duration::from_secs(30));
        revalidate.tick().await;
        let mut lease_tick = tokio::time::interval(crate::events::SSE_LEASE_RENEW_INTERVAL);
        lease_tick.tick().await;
        yield Ok::<SseEvent, Infallible>(SseEvent::default().event("ready").data("{}"));
        loop {
            tokio::select! {
                _ = wait_for_shutdown(shutdown.clone()) => break,
                msg = rx.recv() => match msg {
                    Ok(BusEvent::Change { kind, revision }) => {
                        let data = serde_json::json!({ "revision": revision }).to_string();
                        yield Ok(SseEvent::default().event(kind.as_str()).data(data));
                    }
                    Ok(BusEvent::Session { target, reason }) => {
                        if _subscription.session_matches(&target) {
                            let data = serde_json::json!({ "reason": reason }).to_string();
                            yield Ok(SseEvent::default().event("session").data(data));
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        metrics.sse_lagged();
                        yield Ok(SseEvent::default().event("resync").data("{}"));
                    }
                    Err(RecvError::Closed) => break,
                },
                _ = revalidate.tick() => {
                    match sessions.is_valid(&token).await {
                        Ok(false) => {
                            yield Ok(SseEvent::default()
                                .event("session")
                                .data("{\"reason\":\"expired\"}"));
                            break;
                        }
                        Ok(true) => {}
                        Err(e) => {
                            tracing::warn!(error = %e, "SSE 会话校验失败");
                        }
                    }
                }
                _ = lease_tick.tick() => {
                    match _lease.renew().await {
                        Ok(true) => {}
                        Ok(false) => break,
                        Err(e) => {
                            tracing::warn!(error = %e, "SSE 连接名额续期失败");
                        }
                    }
                }
            }
        }
    };
    let mut response = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(std::time::Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response();
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(response)
}

async fn health(State(st): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "service": "bintier-control-api",
        "version": crate::SERVICE_VERSION,
        "uptime_seconds": st.metrics.uptime_secs(),
    }))
}

/// 就绪检查：同时校验共享 SQLite 与官方 easytier-web 的内部接口。
///
/// 只返回服务名与布尔结果，不包含上游地址、数据库路径或令牌。
async fn readiness(State(st): State<AppState>) -> Response {
    let database_ok = sqlx::query_scalar::<_, i64>("SELECT 1")
        .fetch_one(st.central.pool())
        .await
        .is_ok();
    let easytier_web_ok = st.web.probe_readiness().await;
    let ready = database_ok && easytier_web_ok;
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(json!({
            "ok": ready,
            "service": "bintier-control-api",
            "version": crate::SERVICE_VERSION,
            "checks": {
                "database": database_ok,
                "easytier_web": easytier_web_ok,
            },
        })),
    )
        .into_response()
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Prometheus 文本格式。只在配置了独立令牌时挂载。
async fn metrics_endpoint(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Response {
    if let Some(expected) = st.metrics_token.as_deref() {
        let authorized = bearer(&headers)
            .map(|token| {
                constant_time_eq(&token, expected)
                    || st
                        .metrics_token_previous
                        .as_deref()
                        .is_some_and(|previous| constant_time_eq(&token, previous))
            })
            .unwrap_or(false);
        if !authorized {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer")],
                Json(json!({"error": "需要指标访问令牌"})),
            )
                .into_response();
        }
    }
    let active = st.sessions.count_active().await.ok();
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        st.metrics.render(active),
    )
        .into_response()
}

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
    /// 客户端本机标识，只用于「登录设备列表」展示，不返回给任何客户端。
    #[serde(default)]
    machine_id: Option<String>,
}

#[derive(Serialize)]
struct LoginResp {
    token: String,
    user_id: i64,
    username: String,
    is_admin: bool,
    /// 客户端组网用的 config-server 入口（不含账号令牌）。
    config_server: String,
}

async fn login(
    State(st): State<AppState>,
    Json(req): Json<LoginReq>,
) -> Result<Json<LoginResp>, ApiError> {
    let machine_id = req
        .machine_id
        .as_deref()
        .map(validate_machine_id)
        .transpose()?;
    // 进程内全局入口限流先于数据库与 Argon2 校验，避免轮换用户名耗尽校验资源。
    if !st.limiters.login_global.record("global").await {
        st.metrics.inc_login("rate_limited");
        st.metrics.inc_rate_limited("login");
        return Err(ApiError::too_many("登录尝试过于频繁，请稍后再试"));
    }
    // 登录失败按账号记窗口；成功一次就清空，正常用户不会积攒失败次数。
    let login_key = format!("login:{}", req.username.trim().to_lowercase());
    // 在密码校验前原子占用一次尝试名额，避免并发请求同时通过先检查后记录。
    // 本地认证成功后立即清零；禁用账号也先证明口令正确，因此同样清零。
    if !st.limiters.login.record(&login_key).await {
        st.metrics.inc_login("rate_limited");
        st.metrics.inc_rate_limited("login");
        st.audit
            .log(
                0,
                req.username.trim(),
                "auth.login",
                None,
                Some("rate_limited"),
                "denied",
            )
            .await;
        return Err(ApiError::too_many("登录尝试过于频繁，请稍后再试"));
    }
    let user = match st.users.authenticate(&req.username, &req.password).await {
        Ok(user) => user,
        Err(e) => {
            // 失败也记登录历史。未知用户名记 actor_id=0，不会出现在任何账号的历史里。
            let actor_id = st
                .users
                .find_by_name(req.username.trim())
                .await
                .ok()
                .flatten()
                .map(|u| u.id)
                .unwrap_or(0);
            st.audit
                .log(
                    actor_id,
                    req.username.trim(),
                    "auth.login",
                    None,
                    Some("bad_credentials"),
                    "denied",
                )
                .await;
            let failed = match e {
                crate::users::UserError::Db(err) => {
                    st.metrics.inc_login("db_error");
                    tracing::error!("登录查询用户失败：{err}");
                    ApiError::internal("登录失败，请稍后重试")
                }
                _ => {
                    st.metrics.inc_login("bad_credentials");
                    ApiError::unauthorized("用户名或密码错误")
                }
            };
            return Err(failed);
        }
    };
    if user.disabled {
        st.limiters.login.reset(&login_key).await;
        st.metrics.inc_login("disabled");
        st.audit
            .log(
                user.id,
                &user.username,
                "auth.login",
                None,
                Some("disabled"),
                "denied",
            )
            .await;
        return Err(ApiError::forbidden("账号已被禁用，请联系管理员"));
    }
    let auth = match st.web.login(&req.username, &req.password).await {
        Ok(auth) => auth,
        Err(e) => {
            st.audit
                .log(
                    user.id,
                    &user.username,
                    "auth.login",
                    None,
                    Some("upstream"),
                    "denied",
                )
                .await;
            st.metrics.inc_login("upstream");
            tracing::warn!(error = %e.safe_summary(), "官方控制面登录失败");
            return Err(ApiError::unauthorized("官方控制面登录失败，请稍后重试"));
        }
    };
    st.limiters.login.reset(&login_key).await;
    st.metrics.inc_login("ok");
    if let Some(machine_id) = machine_id.as_deref() {
        if let Err(error) = st
            .device_access
            .release_after_login(user.id, machine_id)
            .await
        {
            tracing::error!("登录后解除设备强制下线失败：{error}");
            return Err(ApiError::internal(
                "登录成功，但解除设备强制下线状态失败，请重试",
            ));
        }
    }
    // 同一台设备重新登录时作废旧会话，避免「登录设备」里堆同一台机器的多个令牌。
    match st
        .sessions
        .revoke_device(user.id, machine_id.as_deref())
        .await
    {
        Ok(ids) => {
            for sid in ids {
                st.events.disconnect_session(user.id, &sid, "replaced");
            }
        }
        Err(e) => tracing::warn!("清理同设备旧会话失败：{e}"),
    }
    let token = uuid::Uuid::new_v4().to_string();
    let session = new_session(user.clone(), auth.cookie, machine_id);
    if let Err(e) = st.sessions.insert(&token, &session).await {
        tracing::error!("登录会话写入失败：{e}");
        return Err(ApiError::internal("登录会话保存失败，请稍后重试"));
    }
    st.audit
        .log(user.id, &user.username, "auth.login", None, None, "ok")
        .await;
    Ok(Json(LoginResp {
        token,
        user_id: user.id,
        username: user.username,
        is_admin: user.is_admin,
        config_server: st.config_server_url.clone(),
    }))
}

#[derive(Deserialize)]
struct RegisterReq {
    username: String,
    password: String,
    /// 客户端本机标识，只用于「登录设备列表」展示。
    #[serde(default)]
    machine_id: Option<String>,
}

async fn register(
    State(st): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> Result<Json<LoginResp>, ApiError> {
    let machine_id = req
        .machine_id
        .as_deref()
        .map(validate_machine_id)
        .transpose()?;
    let register_key = format!("register:{}", req.username.trim().to_lowercase());
    if !st.limiters.register.record(&register_key).await {
        st.metrics.inc_register("rate_limited");
        st.metrics.inc_rate_limited("register");
        return Err(ApiError::too_many("注册尝试过于频繁，请稍后再试"));
    }
    let user = match st.users.create(&req.username, &req.password).await {
        Ok(user) => user,
        Err(e) => {
            st.metrics.inc_register("failed");
            return Err(match e {
                crate::users::UserError::Db(err) => {
                    tracing::error!("注册写入用户失败：{err}");
                    ApiError::internal("注册失败，请稍后重试")
                }
                _ => ApiError::bad_request(&e.to_string()),
            });
        }
    };
    st.user_tiers
        .ensure_user_default(user.id, None)
        .await
        .map_err(user_tier_error)?;
    let auth = match st.web.login(&req.username, &req.password).await {
        Ok(auth) => auth,
        Err(e) => {
            st.metrics.inc_register("upstream");
            st.audit
                .log(
                    user.id,
                    &user.username,
                    "auth.register",
                    None,
                    Some("upstream"),
                    "denied",
                )
                .await;
            tracing::warn!(error = %e.safe_summary(), "官方控制面登录失败");
            return Err(ApiError::unauthorized("官方控制面登录失败，请稍后重试"));
        }
    };
    st.limiters.register.reset(&register_key).await;
    st.metrics.inc_register("ok");
    match st
        .sessions
        .revoke_device(user.id, machine_id.as_deref())
        .await
    {
        Ok(ids) => {
            for sid in ids {
                st.events.disconnect_session(user.id, &sid, "replaced");
            }
        }
        Err(e) => tracing::warn!("清理同设备旧会话失败：{e}"),
    }
    let token = uuid::Uuid::new_v4().to_string();
    let session = new_session(user.clone(), auth.cookie, machine_id);
    if let Err(e) = st.sessions.insert(&token, &session).await {
        tracing::error!("登录会话写入失败：{e}");
        return Err(ApiError::internal("登录会话保存失败，请稍后重试"));
    }
    st.audit
        .log(user.id, &user.username, "auth.register", None, None, "ok")
        .await;
    Ok(Json(LoginResp {
        token,
        user_id: user.id,
        username: user.username,
        is_admin: user.is_admin,
        config_server: st.config_server_url.clone(),
    }))
}

#[derive(Serialize)]
struct MeResp {
    user_id: i64,
    username: String,
    is_admin: bool,
}

async fn me(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<MeResp>, ApiError> {
    let s = require_session(&st, &headers).await?;
    Ok(Json(MeResp {
        user_id: s.user_id,
        username: s.username,
        is_admin: s.is_admin,
    }))
}

#[derive(Serialize)]
struct CenterInfoResp {
    username: String,
    /// 客户端组网入口；只在登录会话有效期内返回。
    config_server: String,
    kernel_version: &'static str,
}

/// 客户端组网前调用：验证登录会话，并下发本次组网入口。
///
/// 未登录 / 会话失效一律 401，客户端据此拒绝启动中心组网内核。
async fn center_info(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<CenterInfoResp>, ApiError> {
    let s = require_session(&st, &headers).await?;
    Ok(Json(CenterInfoResp {
        username: s.username,
        config_server: st.config_server_url.clone(),
        kernel_version: "2.7.1",
    }))
}

/// 客户端个人页：只返回当前账号的展示资料与权益，不含配置入口、令牌、
/// 设备标识、虚拟地址或任何服务器节点信息。
async fn client_profile(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let user = st
        .users
        .find_by_id(s.user_id)
        .await
        .map_err(|_| ApiError::internal("个人资料暂时不可用，请稍后重试"))?
        .ok_or_else(|| ApiError::not_found("账号不存在"))?;
    let tier_state = st
        .user_tiers
        .tier_state_for_user(user.id)
        .await
        .map_err(user_tier_error)?;
    let owned_rooms = st
        .central
        .owned_room_count(user.id)
        .await
        .map_err(ApiError::from)?;
    let override_limit = st
        .users
        .room_limit(user.id)
        .await
        .map_err(|_| ApiError::internal("读取房间额度失败"))?;
    let effective_max_owned_rooms =
        override_limit.unwrap_or(tier_state.tier.max_owned_rooms);
    let room_remaining = (effective_max_owned_rooms - owned_rooms).max(0);
    let allowed_groups = st
        .user_tiers
        .allowed_server_group_ids(user.id)
        .await
        .map_err(user_tier_error)?;
    let mut server_groups = st
        .server_groups
        .client_groups()
        .await
        .map_err(ApiError::from)?;
    if let Some(allowed) = allowed_groups {
        server_groups.retain(|group| allowed.iter().any(|id| id == &group.group_id));
    }
    let registered_at = st
        .audit
        .registration_time(user.id, &user.username)
        .await
        .map_err(|_| ApiError::internal("读取注册时间失败"))?;
    Ok(Json(json!({
        "username": user.username,
        "is_admin": user.is_admin,
        "registered_at": registered_at,
        "owned_rooms": owned_rooms,
        "effective_max_owned_rooms": effective_max_owned_rooms,
        "room_remaining": room_remaining,
        "room_limit_source": room_limit_source(override_limit),
        "tier": tier_state.tier,
        "tier_expires_at": tier_state.expires_at,
        "server_groups": server_groups,
    })))
}

async fn list_users(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    if !s.is_admin {
        return Err(ApiError::unauthorized("需要管理员权限"));
    }
    let list = st
        .users
        .list()
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let mut arr = Vec::with_capacity(list.len());
    for u in list {
        let owned_rooms = st.central.owned_room_count(u.id).await.unwrap_or(0);
        let max_owned_rooms = st
            .users
            .room_limit(u.id)
            .await
            .map_err(|e| ApiError::internal(&e.to_string()))?;
        let tier_state = st
            .user_tiers
            .tier_state_for_user(u.id)
            .await
            .map_err(user_tier_error)?;
        let tier = tier_state.tier;
        let effective_max_owned_rooms = max_owned_rooms.unwrap_or(tier.max_owned_rooms);
        let limit_source = room_limit_source(max_owned_rooms);
        arr.push(json!({
            "id": u.id,
            "username": u.username,
            "is_admin": u.is_admin,
            "disabled": u.disabled,
            "disabled_at": u.disabled_at,
            "owned_rooms": owned_rooms,
            "max_owned_rooms": max_owned_rooms,
            "effective_max_owned_rooms": effective_max_owned_rooms,
            "room_limit_source": limit_source,
            "tier": tier,
            "tier_expires_at": tier_state.expires_at,
        }));
    }
    Ok(Json(json!({"users": arr})))
}

fn require_admin(s: &Session) -> Result<(), ApiError> {
    if s.is_admin {
        Ok(())
    } else {
        Err(ApiError::forbidden("需要管理员权限"))
    }
}

#[derive(Deserialize)]
struct AdminCreateUserReq {
    username: String,
    password: String,
}

fn create_user_error(e: crate::users::UserError) -> ApiError {
    use crate::users::UserError;
    match e {
        UserError::Exists => ApiError::conflict("用户名已存在"),
        UserError::InvalidName => ApiError::bad_request("用户名不能为空且不超过 64 个字符"),
        UserError::InvalidPassword => ApiError::bad_request("密码长度必须为 6..=128 位"),
        UserError::Db(_) => ApiError::internal("创建账号失败"),
        other => password_error(other),
    }
}

/// 管理员创建普通账号。响应与审计只记录安全字段，不回显密码。
async fn admin_create_user(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<AdminCreateUserReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let user = st
        .users
        .create(&req.username, &req.password)
        .await
        .map_err(create_user_error)?;
    st.user_tiers
        .ensure_user_default(user.id, Some(s.user_id))
        .await
        .map_err(user_tier_error)?;
    let tier_state = st
        .user_tiers
        .tier_state_for_user(user.id)
        .await
        .map_err(user_tier_error)?;
    let tier = tier_state.tier;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user.create",
            Some(&user.username),
            None,
            "ok",
        )
        .await;
    Ok(Json(json!({
        "user": {
            "id": user.id,
            "username": user.username,
            "is_admin": user.is_admin,
            "disabled": user.disabled,
            "disabled_at": user.disabled_at,
            "owned_rooms": 0,
            "max_owned_rooms": Value::Null,
            "effective_max_owned_rooms": tier.max_owned_rooms,
            "room_limit_source": room_limit_source(None),
            "tier": tier,
            "tier_expires_at": tier_state.expires_at,
        }
    })))
}

/// 管理台用户详情：只返回展示字段，绝不带密码哈希、machine_id 或接入地址。
async fn admin_user_detail(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let user = st
        .users
        .find_by_id(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?
        .ok_or_else(|| ApiError::not_found("用户不存在"))?;
    let online = online_devices(&st).await;
    let devices = st
        .central
        .devices(Some(id))
        .await
        .map_err(ApiError::from)?;
    let mut session_labels: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for d in &devices {
        let label = d
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .or_else(|| (!d.hostname.trim().is_empty()).then(|| d.hostname.clone()))
            .unwrap_or_else(|| "未知设备".to_string());
        session_labels.insert(d.machine_id.clone(), label);
    }
    let device_list: Vec<Value> = devices
        .into_iter()
        .map(|d| {
            let name = d
                .alias
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or(&d.hostname)
                .to_string();
            json!({
                "name": name,
                "hostname": d.hostname,
                "os": d.os,
                "version": d.version,
                "online": online.contains(&d.machine_id),
                "last_seen_time": d.last_seen_time,
            })
        })
        .collect();
    let rooms = st
        .central
        .list_networks(Some(id), &online)
        .await
        .map_err(ApiError::from)?;
    let room_list: Vec<Value> = rooms
        .get("networks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            json!({
                "network_id": r.get("network_id").cloned().unwrap_or(Value::Null),
                "display_name": r.get("display_name").cloned().unwrap_or(Value::Null),
                "network_name": r.get("network_name").cloned().unwrap_or(Value::Null),
                "member_count": r.get("member_count").cloned().unwrap_or(json!(0)),
                "online_member_count": r.get("online_member_count").cloned().unwrap_or(json!(0)),
                "secure_mode": r
                    .get("secure_mode")
                    .cloned()
                    .unwrap_or(json!(ROOM_STANDARD_SECURE_MODE)),
            })
        })
        .collect();
    let sessions = st
        .sessions
        .list_for_user(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let last_seen = sessions.iter().map(|x| x.last_seen).max().unwrap_or(0);
    let mut session_items: Vec<Value> = sessions
        .iter()
        .map(|item| {
            let label = item
                .machine_id
                .as_deref()
                .and_then(|m| session_labels.get(m).cloned())
                .unwrap_or_else(|| "未知设备".to_string());
            json!({
                "id": item.id,
                "label": label,
                "current": item.user_id == s.user_id && item.id == s.id,
                "created_at": item.created_at,
                "last_seen": item.last_seen,
            })
        })
        .collect();
    session_items.sort_by(|a, b| {
        b["current"]
            .as_bool()
            .unwrap_or(false)
            .cmp(&a["current"].as_bool().unwrap_or(false))
            .then_with(|| {
                b["last_seen"]
                    .as_i64()
                    .unwrap_or(0)
                    .cmp(&a["last_seen"].as_i64().unwrap_or(0))
            })
    });
    let logins = st
        .audit
        .logins_for_actor(id, 20)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let max_owned_rooms = st
        .users
        .room_limit(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let tier_state = st
        .user_tiers
        .tier_state_for_user(id)
        .await
        .map_err(user_tier_error)?;
    let tier = tier_state.tier;
    let effective_max_owned_rooms = max_owned_rooms.unwrap_or(tier.max_owned_rooms);
    let limit_source = room_limit_source(max_owned_rooms);
    Ok(Json(json!({
        "user": {
            "id": user.id,
            "username": user.username,
            "is_admin": user.is_admin,
            "disabled": user.disabled,
            "disabled_at": user.disabled_at,
            "owned_rooms": st.central.owned_room_count(id).await.unwrap_or(0),
            "max_owned_rooms": max_owned_rooms,
            "effective_max_owned_rooms": effective_max_owned_rooms,
            "room_limit_source": limit_source,
            "tier": tier,
            "tier_expires_at": tier_state.expires_at,
        },
        "devices": device_list,
        "rooms": room_list,
        "sessions": {
            "active": sessions.len(),
            "last_seen": last_seen,
            "items": session_items,
        },
        "logins": logins,
    })))
}

fn validated_session_id(raw: &str) -> Result<&str, ApiError> {
    let id = raw.trim();
    if id.is_empty()
        || id.len() > 64
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(ApiError::bad_request("会话标识格式不合法"));
    }
    Ok(id)
}

async fn disconnect_device_best_effort(st: &AppState, user_id: i64, machine_id: &str) -> usize {
    match st.web.disconnect_device(user_id, machine_id).await {
        Ok(()) => 1,
        Err(e) => {
            tracing::warn!(
                error = %e.safe_summary(),
                "下线会话后断开 EasyTier 设备连接失败"
            );
            0
        }
    }
}

async fn disconnect_devices_best_effort(
    st: &AppState,
    user_id: i64,
    machine_ids: &[String],
) -> usize {
    let mut unique = std::collections::BTreeSet::new();
    for machine_id in machine_ids {
        let trimmed = machine_id.trim();
        if !trimmed.is_empty() {
            unique.insert(trimmed.to_string());
        }
    }
    let mut disconnected = 0;
    for machine_id in unique {
        disconnected += disconnect_device_best_effort(st, user_id, &machine_id).await;
    }
    disconnected
}

async fn enforce_devices_offline(
    st: &AppState,
    user_id: i64,
    machine_ids: &[String],
) -> Result<usize, ApiError> {
    let mut unique = std::collections::BTreeSet::new();
    for machine_id in machine_ids {
        let trimmed = machine_id.trim();
        if !trimmed.is_empty() {
            unique.insert(trimmed.to_string());
        }
    }
    let count = unique.len();
    for machine_id in unique {
        st.device_access
            .enforce_offline(user_id, &machine_id)
            .await
            .map_err(|error| {
                tracing::error!("写入设备强制下线状态失败：{error}");
                ApiError::internal("强制下线策略保存失败，请稍后重试")
            })?;
    }
    Ok(count)
}

fn machine_ids_for_revoked(
    sessions: &[Session],
    revoked_ids: &[String],
    protected_machine: Option<&str>,
) -> Vec<String> {
    let revoked: std::collections::HashSet<&str> =
        revoked_ids.iter().map(String::as_str).collect();
    let remaining: std::collections::HashSet<&str> = sessions
        .iter()
        .filter(|item| !revoked.contains(item.id.as_str()))
        .filter_map(|item| item.machine_id.as_deref())
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for item in sessions {
        if !revoked.contains(item.id.as_str()) {
            continue;
        }
        if let Some(machine_id) = item.machine_id.as_deref() {
            if Some(machine_id) == protected_machine {
                continue;
            }
            if remaining.contains(machine_id) {
                continue;
            }
            if seen.insert(machine_id.to_string()) {
                out.push(machine_id.to_string());
            }
        }
    }
    out
}

/// 管理员下线某个账号的指定会话。不能下线当前登录会话。
async fn admin_revoke_user_session(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, session_id)): axum::extract::Path<(i64, String)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let sid = validated_session_id(&session_id)?;
    let target = st
        .users
        .find_by_id(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?
        .ok_or_else(|| ApiError::not_found("用户不存在"))?;
    if id == s.user_id && sid == s.id {
        return Err(ApiError::bad_request("不能下线当前会话，请直接退出登录"));
    }
    let sessions = st
        .sessions
        .list_for_user(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let target_session = sessions
        .iter()
        .find(|item| item.id == sid)
        .cloned()
        .ok_or_else(|| ApiError::not_found("会话不存在或已下线"))?;
    let same_machine_remains = target_session.machine_id.as_deref().is_some_and(|machine_id| {
        sessions
            .iter()
            .any(|item| item.id != sid && item.machine_id.as_deref() == Some(machine_id))
    });
    let force_machine_ids = if same_machine_remains {
        Vec::new()
    } else {
        target_session.machine_id.clone().into_iter().collect()
    };
    let forced_offline = enforce_devices_offline(&st, id, &force_machine_ids).await?;
    let removed = st
        .sessions
        .remove_by_id(id, sid)
        .await
        .map_err(|e| {
            tracing::error!("下线用户会话失败：{e}");
            ApiError::internal("下线会话失败，请稍后重试")
        })?;
    if !removed {
        return Err(ApiError::not_found("会话不存在或已下线"));
    }
    st.events.disconnect_session(id, sid, "revoked");
    let disconnected = disconnect_devices_best_effort(&st, id, &force_machine_ids).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user.session.revoke",
            Some(&target.username),
            Some(&format!(
                "forced_offline:{forced_offline} disconnected:{disconnected}"
            )),
            "ok",
        )
        .await;
    Ok(Json(json!({
        "ok": true,
        "forced_offline": forced_offline,
        "disconnected": disconnected
    })))
}

/// 管理员下线目标账号的全部会话；目标是自己时保留当前会话。
async fn admin_revoke_user_sessions(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let target = st
        .users
        .find_by_id(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?
        .ok_or_else(|| ApiError::not_found("用户不存在"))?;
    let sessions = st
        .sessions
        .list_for_user(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let protected_machine = if id == s.user_id {
        sessions
            .iter()
            .find(|item| item.id == s.id)
            .and_then(|item| item.machine_id.clone())
    } else {
        None
    };
    let machine_ids = {
        let revoked_guards: Vec<String> = sessions
            .iter()
            .filter(|item| id != s.user_id || item.id != s.id)
            .map(|item| item.id.clone())
            .collect();
        machine_ids_for_revoked(&sessions, &revoked_guards, protected_machine.as_deref())
    };
    let forced_offline = enforce_devices_offline(&st, id, &machine_ids).await?;
    let result = if id == s.user_id {
        st.sessions.revoke_except(id, &s.id).await
    } else {
        st.sessions.revoke_user(id).await
    };
    let revoked = match result {
        Ok(ids) => {
            if id == s.user_id {
                for sid in &ids {
                    st.events.disconnect_session(id, sid, "revoked");
                }
            } else {
                st.events.disconnect_user(id, "revoked");
            }
            ids.len()
        }
        Err(e) => {
            tracing::warn!("下线用户全部会话失败：{e}");
            return Err(ApiError::internal("下线会话失败，请稍后重试"));
        }
    };
    let disconnected = disconnect_devices_best_effort(&st, id, &machine_ids).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user.session.revoke_all",
            Some(&target.username),
            Some(&format!(
                "revoked_sessions:{revoked} forced_offline:{forced_offline} disconnected:{disconnected}"
            )),
            "ok",
        )
        .await;
    Ok(Json(
        json!({
            "ok": true,
            "revoked": revoked,
            "forced_offline": forced_offline,
            "disconnected": disconnected
        }),
    ))
}

#[derive(Deserialize)]
struct AdminPasswordReq {
    new_password: String,
}

async fn admin_reset_password(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(req): Json<AdminPasswordReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    st.users
        .reset_password(id, &req.new_password)
        .await
        .map_err(password_error)?;
    let sessions = st
        .sessions
        .list_for_user(id)
        .await
        .map_err(|_| ApiError::internal("读取活动会话失败，请稍后重试"))?;
    let protected_machine = if id == s.user_id {
        s.machine_id.as_deref()
    } else {
        None
    };
    // 重置自己也保留当前会话；重置他人则全部下线。先写不可重连策略，
    // 再吊销会话并断开当前连接，避免两步之间出现可自动重连的窗口。
    let revoked_session_ids: Vec<String> = if id == s.user_id {
        sessions
            .iter()
            .filter(|item| item.id != s.id)
            .map(|item| item.id.clone())
            .collect()
    } else {
        sessions.iter().map(|item| item.id.clone()).collect()
    };
    let disconnected_ids =
        machine_ids_for_revoked(&sessions, &revoked_session_ids, protected_machine);
    let forced_offline = enforce_devices_offline(&st, id, &disconnected_ids).await?;
    let revoked_ids = if id == s.user_id {
        st.sessions.revoke_except(id, &s.id).await
    } else {
        st.sessions.revoke_user(id).await
    };
    let revoked = match revoked_ids {
        Ok(ids) => {
            if id == s.user_id {
                for sid in &ids {
                    st.events.disconnect_session(id, sid, "revoked");
                }
            } else {
                st.events.disconnect_user(id, "revoked");
            }
            ids.len()
        }
        Err(e) => {
            tracing::warn!("重置密码后下线会话失败：{e}");
            return Err(ApiError::internal("重置密码后下线会话失败，请重试"));
        }
    };
    let disconnected = disconnect_devices_best_effort(&st, id, &disconnected_ids).await;
    let target = st.users.find_by_id(id).await.ok().flatten();
    let resource = target
        .as_ref()
        .map(|u| u.username.clone())
        .unwrap_or_else(|| format!("#{id}"));
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user.password.reset",
            Some(&resource),
            Some(&format!(
                "revoked_sessions:{revoked} forced_offline:{forced_offline} disconnected:{disconnected}"
            )),
            "ok",
        )
        .await;
    Ok(Json(
        json!({
            "ok": true,
            "revoked": revoked,
            "forced_offline": forced_offline,
            "disconnected": disconnected
        }),
    ))
}

async fn admin_disable_user(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    if id == s.user_id {
        return Err(ApiError::bad_request("不能禁用当前登录的账号"));
    }
    let user = st
        .users
        .find_by_id(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?
        .ok_or_else(|| ApiError::not_found("用户不存在"))?;
    if user.is_admin && !user.disabled {
        let admins = st
            .users
            .enabled_admin_count()
            .await
            .map_err(|e| ApiError::internal(&e.to_string()))?;
        if admins <= 1 {
            return Err(ApiError::bad_request("不能禁用最后一个可登录的管理员"));
        }
    }
    st.users
        .set_disabled(id, true, s.user_id)
        .await
        .map_err(password_error)?;
    let mut offline_machine_ids = std::collections::BTreeSet::new();
    for session in st.sessions.list_for_user(id).await.unwrap_or_default() {
        if let Some(machine_id) = session.machine_id {
            offline_machine_ids.insert(machine_id);
        }
    }
    for device in st
        .central
        .devices(Some(id))
        .await
        .unwrap_or_default()
    {
        offline_machine_ids.insert(device.machine_id);
    }
    let offline_machine_ids: Vec<String> = offline_machine_ids.into_iter().collect();
    let forced_offline = enforce_devices_offline(&st, id, &offline_machine_ids).await?;
    let revoked = match st.sessions.revoke_user(id).await {
        Ok(ids) => {
            st.events.disconnect_user(id, "revoked");
            ids.len()
        }
        Err(e) => {
            tracing::warn!("禁用账号后下线会话失败：{e}");
            0
        }
    };
    let disconnected = disconnect_devices_best_effort(&st, id, &offline_machine_ids).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user.disable",
            Some(&user.username),
            Some(&format!(
                "revoked_sessions:{revoked} forced_offline:{forced_offline} disconnected:{disconnected}"
            )),
            "ok",
        )
        .await;
    Ok(Json(json!({
        "ok": true,
        "revoked": revoked,
        "forced_offline": forced_offline,
        "disconnected": disconnected,
    })))
}

async fn admin_enable_user(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let user = st
        .users
        .find_by_id(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?
        .ok_or_else(|| ApiError::not_found("用户不存在"))?;
    st.users
        .set_disabled(id, false, s.user_id)
        .await
        .map_err(password_error)?;
    let released_forced_offline = st
        .device_access
        .release_all_forced_offline(id)
        .await
        .map_err(|error| {
            tracing::error!("解除账号强制下线状态失败：{error}");
            ApiError::internal("账号已启用，但解除设备下线状态失败，请重试")
        })?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user.enable",
            Some(&user.username),
            Some(&format!(
                "released_forced_offline:{released_forced_offline}"
            )),
            "ok",
        )
        .await;
    Ok(Json(json!({
        "ok": true,
        "released_forced_offline": released_forced_offline
    })))
}

fn room_limit_error(e: crate::users::UserError) -> ApiError {
    use crate::users::UserError;
    match e {
        UserError::InvalidRoomLimit => ApiError::bad_request(&e.to_string()),
        UserError::NotFound => ApiError::not_found("用户不存在"),
        UserError::Db(_) => ApiError::internal("保存房间创建上限失败"),
        other => password_error(other),
    }
}

fn user_tier_error(e: UserTierError) -> ApiError {
    match e {
        UserTierError::NotFound(msg) => ApiError::not_found(msg),
        UserTierError::Invalid(msg) => ApiError::bad_request(&msg),
        UserTierError::Conflict(msg) => ApiError::conflict(&msg),
        UserTierError::Db(_) => ApiError::internal("用户等级数据暂时不可用，请稍后重试"),
    }
}

fn relay_store_error(e: RelayStoreError) -> ApiError {
    match e {
        RelayStoreError::Invalid(message) => ApiError::conflict(&message),
        RelayStoreError::Db(_) => ApiError::internal("受管网关策略数据暂时不可用，请稍后重试"),
    }
}

fn input_has_traffic_limits(input: &UserTierInput) -> bool {
    input.upload_bps.is_some()
        || input.download_bps.is_some()
        || input.quota_bytes.is_some()
        || input.quota_period.is_some()
}

async fn ensure_traffic_enforcement_capable(
    st: &AppState,
    user_ids: &[i64],
) -> Result<(), ApiError> {
    if !st.relay_config.enabled {
        return Err(ApiError::conflict(
            "当前部署未启用受管中继数据面，不能设置房间速率或流量额度",
        ));
    }
    if !st.relay_config.traffic_limits_enabled {
        return Err(ApiError::conflict(
            "当前部署尚未验证受管数据面的强制能力，不能设置房间速率或流量额度",
        ));
    }
    st.server_groups
        .validate_users_relay_capable(user_ids)
        .await
        .map_err(ApiError::from)
}

async fn reconcile_user_relay_policy(
    st: &AppState,
    user_id: i64,
) -> Result<Vec<(i64, String)>, ApiError> {
    let networking_mode = st
        .server_groups
        .global_networking_mode()
        .await
        .map_err(ApiError::from)?;
    let entitlement = st
        .user_tiers
        .traffic_entitlement_for_user(user_id)
        .await
        .map_err(user_tier_error)?;
    if entitlement.is_some() {
        ensure_traffic_enforcement_capable(st, &[user_id]).await?;
    } else if networking_mode == GlobalNetworkingMode::RelayRequired
        && !st.relay_config.enabled
    {
        return Err(ApiError::conflict(
            "当前部署未启用受管中继数据面，无法执行全局强制中继",
        ));
    }
    let room_ids = st
        .user_tiers
        .owned_network_ids(user_id)
        .await
        .map_err(user_tier_error)?;
    for network_id in room_ids {
        let room = RoomKey {
            user_id,
            network_id: network_id.clone(),
        };
        let requires_relay =
            entitlement.is_some() || networking_mode == GlobalNetworkingMode::RelayRequired;
        if requires_relay {
            let previous_version = st
                .relay_store
                .policy_for_room(&room)
                .await
                .map_err(relay_store_error)?
                .map(|policy| policy.version)
                .unwrap_or(0);
            let version = previous_version
                .max(now_secs().max(0) as u64)
                .saturating_add(1);
            let policy = RoomPolicy {
                room_id: network_id,
                version,
                upload_bps: entitlement.as_ref().and_then(|value| value.upload_bps),
                download_bps: entitlement.as_ref().and_then(|value| value.download_bps),
                quota_bytes: entitlement.as_ref().and_then(|value| value.quota_bytes),
                quota_period: entitlement.as_ref().and_then(|value| value.quota_period),
                over_quota: OverQuotaPolicy::Block,
            };
            st.relay_store
                .upsert_policy(&room, &policy, now_secs())
                .await
                .map_err(relay_store_error)?;
        } else {
            st.relay_store
                .delete_policy(&room)
                .await
                .map_err(relay_store_error)?;
        }
    }
    st.server_groups
        .refresh_user_rooms(user_id)
        .await
        .map_err(ApiError::from)
}

pub(crate) async fn reconcile_all_relay_policies(
    st: &AppState,
) -> Result<Vec<(i64, String)>, ApiError> {
    let user_ids = st
        .user_tiers
        .room_owner_user_ids()
        .await
        .map_err(user_tier_error)?;
    let mut changed = Vec::new();
    for user_id in user_ids {
        changed.extend(reconcile_user_relay_policy(st, user_id).await?);
    }
    let pruned = st
        .relay_store
        .delete_orphan_room_state()
        .await
        .map_err(relay_store_error)?;
    if pruned > 0 {
        tracing::info!(rooms = pruned, "已清理删除房间遗留的受管策略与路由");
    }
    if !changed.is_empty() {
        sync_changed_room_configs(st, &changed).await;
    }
    Ok(changed)
}

async fn room_creation_requires_relay(
    st: &AppState,
    user_id: i64,
    server_group_id: &str,
) -> Result<bool, ApiError> {
    let networking_mode = st
        .server_groups
        .global_networking_mode()
        .await
        .map_err(ApiError::from)?;
    let entitlement: Option<TrafficEntitlement> = st
        .user_tiers
        .traffic_entitlement_for_user(user_id)
        .await
        .map_err(user_tier_error)?;
    if entitlement.is_none() && networking_mode == GlobalNetworkingMode::P2pFirst {
        return Ok(false);
    }
    if !st.relay_config.enabled {
        return Err(ApiError::conflict(
            "当前部署未启用受管中继数据面，无法按当前组网策略创建房间",
        ));
    }
    if entitlement.is_some() && !st.relay_config.traffic_limits_enabled {
        return Err(ApiError::conflict(
            "当前部署尚未验证受管数据面的强制能力，不能创建受速率或流量额度限制的房间",
        ));
    }
    st.server_groups
        .validate_group_relay_capable(server_group_id)
        .await
        .map_err(ApiError::from)?;
    Ok(true)
}

pub(crate) async fn expire_due_user_tiers(st: &AppState) -> Result<usize, ApiError> {
    let expired = st
        .user_tiers
        .expire_due_assignments()
        .await
        .map_err(user_tier_error)?;
    let count = expired.len();
    let mut affected_users = Vec::new();
    for item in expired {
        st.audit
            .log(
                0,
                "system",
                "user.tier.expire",
                item.username.as_deref(),
                Some(&format!(
                    "{}->{} (expired)",
                    item.previous_tier_name, item.new_tier_name
                )),
                "ok",
            )
            .await;
        st.events.publish(item.user_id, EventKind::Rooms);
        affected_users.push(item.user_id);
    }
    let mut changed = Vec::new();
    for user_id in affected_users {
        if let Ok(rooms) = reconcile_user_relay_policy(st, user_id).await {
            changed.extend(rooms);
        }
    }
    if !changed.is_empty() {
        sync_changed_room_configs(st, &changed).await;
    }
    Ok(count)
}

fn room_limit_source(user_limit: Option<i64>) -> &'static str {
    if user_limit.is_some() {
        "user"
    } else {
        "tier"
    }
}

fn room_limit_audit_label(value: Option<i64>) -> String {
    value
        .map(|v| v.to_string())
        .unwrap_or_else(|| "unlimited".to_string())
}

fn parse_room_limit_value(value: &Value) -> Result<Option<i64>, ApiError> {
    match value {
        Value::Null => Ok(None),
        Value::Number(n) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| ApiError::bad_request("房间创建上限必须是整数")),
        _ => Err(ApiError::bad_request(
            "房间创建上限必须是整数，或 null 表示不设置",
        )),
    }
}

#[derive(Deserialize)]
struct AdminUserTierReq {
    name: String,
    #[serde(default)]
    description: String,
    max_owned_rooms: i64,
    max_room_members: i64,
    allow_all_server_groups: bool,
    #[serde(default)]
    server_group_ids: Vec<String>,
    #[serde(default)]
    upload_bps: Option<u64>,
    #[serde(default)]
    download_bps: Option<u64>,
    #[serde(default)]
    quota_bytes: Option<u64>,
    #[serde(default)]
    quota_period: Option<bintier_relay_gateway::policy::TrafficPeriod>,
}

impl From<AdminUserTierReq> for UserTierInput {
    fn from(value: AdminUserTierReq) -> Self {
        Self {
            name: value.name,
            description: value.description,
            max_owned_rooms: value.max_owned_rooms,
            max_room_members: value.max_room_members,
            allow_all_server_groups: value.allow_all_server_groups,
            server_group_ids: value.server_group_ids,
            upload_bps: value.upload_bps,
            download_bps: value.download_bps,
            quota_bytes: value.quota_bytes,
            quota_period: value.quota_period,
        }
    }
}

fn user_tier_audit_detail(tier: &crate::user_tiers::UserTierView) -> String {
    fn optional(value: Option<u64>) -> String {
        value
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unlimited".to_string())
    }
    format!(
        "{} rooms:{} members:{} groups:{} upload_bps:{} download_bps:{} \
         quota_bytes:{} quota_period:{}",
        tier.name,
        tier.max_owned_rooms,
        tier.max_room_members,
        if tier.allow_all_server_groups {
            "all".to_string()
        } else {
            format!("selected:{}", tier.server_group_ids.len())
        },
        optional(tier.upload_bps),
        optional(tier.download_bps),
        optional(tier.quota_bytes),
        tier.quota_period
            .map(|period| match period {
                bintier_relay_gateway::policy::TrafficPeriod::Daily => "daily",
                bintier_relay_gateway::policy::TrafficPeriod::Monthly => "monthly",
            })
            .unwrap_or("none")
    )
}

async fn admin_user_tiers(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let tiers = st
        .user_tiers
        .list_tiers()
        .await
        .map_err(user_tier_error)?;
    let gateway_enabled = st.relay_config.enabled;
    let enforcement_verified = st.relay_config.traffic_limits_enabled;
    Ok(Json(json!({
        "tiers": tiers,
        "capabilities": {
            "traffic_limits": {
                "available": gateway_enabled && enforcement_verified,
                "gateway_enabled": gateway_enabled,
                "enforcement_verified": enforcement_verified,
            }
        }
    })))
}

async fn admin_create_user_tier(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<AdminUserTierReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let input: UserTierInput = req.into();
    if input_has_traffic_limits(&input) {
        ensure_traffic_enforcement_capable(&st, &[]).await?;
    }
    let tier = st
        .user_tiers
        .create_tier(&input)
        .await
        .map_err(user_tier_error)?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user_tier.create",
            Some(&tier.tier_id),
            Some(&user_tier_audit_detail(&tier)),
            "ok",
        )
        .await;
    Ok(Json(json!({"tier": tier})))
}

async fn admin_update_user_tier(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(tier_id): axum::extract::Path<String>,
    Json(req): Json<AdminUserTierReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let affected_users = st
        .user_tiers
        .user_ids_for_tier(&tier_id)
        .await
        .map_err(user_tier_error)?;
    let input: UserTierInput = req.into();
    if input_has_traffic_limits(&input) {
        ensure_traffic_enforcement_capable(&st, &affected_users).await?;
    }
    let tier = st
        .user_tiers
        .update_tier(&tier_id, &input)
        .await
        .map_err(user_tier_error)?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user_tier.update",
            Some(&tier.tier_id),
            Some(&user_tier_audit_detail(&tier)),
            "ok",
        )
        .await;
    let mut changed = Vec::new();
    for user_id in &affected_users {
        changed.extend(
            reconcile_user_relay_policy(&st, *user_id)
                .await
                .map_err(|error| {
                    tracing::warn!("更新等级后刷新受管策略失败：{}", error.message);
                    error
                })?,
        );
    }
    if !changed.is_empty() {
        sync_changed_room_configs(&st, &changed).await;
    }
    for user_id in affected_users {
        st.events.publish(user_id, EventKind::Rooms);
    }
    Ok(Json(json!({"tier": tier})))
}

async fn admin_delete_user_tier(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(tier_id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let tier = st
        .user_tiers
        .tier(&tier_id)
        .await
        .map_err(user_tier_error)?;
    st.user_tiers
        .delete_tier(&tier_id)
        .await
        .map_err(user_tier_error)?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user_tier.delete",
            Some(&tier.tier_id),
            Some(&tier.name),
            "ok",
        )
        .await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct AdminRoomLimitReq {
    max_owned_rooms: Value,
}

/// 管理台按用户设置显式例外。`null` 表示回到所属等级的额度。
async fn admin_set_user_room_limit(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(req): Json<AdminRoomLimitReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let user = st
        .users
        .find_by_id(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?
        .ok_or_else(|| ApiError::not_found("用户不存在"))?;
    let limit = parse_room_limit_value(&req.max_owned_rooms)?;
    let previous = st
        .users
        .room_limit(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    st.users
        .set_room_limit(id, limit, s.user_id)
        .await
        .map_err(room_limit_error)?;
    let tier_state = st
        .user_tiers
        .tier_state_for_user(id)
        .await
        .map_err(user_tier_error)?;
    let tier = tier_state.tier;
    let effective_limit = limit.unwrap_or(tier.max_owned_rooms);
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user.room_limit.update",
            Some(&user.username),
            Some(&format!(
                "max_owned_rooms:{}->{}",
                room_limit_audit_label(previous),
                room_limit_audit_label(limit)
            )),
            "ok",
        )
        .await;
    let owned_rooms = st
        .central
        .owned_room_count(id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({
        "ok": true,
        "user": {
            "id": user.id,
            "username": user.username,
            "owned_rooms": owned_rooms,
            "max_owned_rooms": limit,
            "effective_max_owned_rooms": effective_limit,
            "room_limit_source": room_limit_source(limit),
            "tier": tier,
            "tier_expires_at": tier_state.expires_at,
        }
    })))
}

#[derive(Deserialize)]
struct AdminUserTierAssignReq {
    tier_id: String,
    #[serde(default)]
    duration_seconds: Option<i64>,
}

async fn admin_set_user_tier(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(req): Json<AdminUserTierAssignReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let user = st
        .users
        .find_by_id(id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?
        .ok_or_else(|| ApiError::not_found("用户不存在"))?;
    let previous = st
        .user_tiers
        .tier_for_user(id)
        .await
        .map_err(user_tier_error)?;
    let next = st
        .user_tiers
        .tier(&req.tier_id)
        .await
        .map_err(user_tier_error)?;
    if next.traffic_entitlement().is_some() {
        ensure_traffic_enforcement_capable(&st, &[id]).await?;
    }
    let expires_at = st
        .user_tiers
        .assign_user_for(id, &next.tier_id, s.user_id, req.duration_seconds)
        .await
        .map_err(user_tier_error)?;
    let expiry_detail = expires_at
        .map(|value| format!("expires_at:{value}"))
        .unwrap_or_else(|| "permanent".to_string());
    st.audit
        .log(
            s.user_id,
            &s.username,
            "user.tier.update",
            Some(&user.username),
            Some(&format!(
                "{}->{}, {expiry_detail}",
                previous.name, next.name
            )),
            "ok",
        )
        .await;
    let changed = reconcile_user_relay_policy(&st, id).await?;
    if !changed.is_empty() {
        sync_changed_room_configs(&st, &changed).await;
    }
    st.events.publish(id, EventKind::Rooms);
    Ok(Json(json!({
        "ok": true,
        "user": {
            "id": user.id,
            "username": user.username,
            "tier": next,
            "tier_expires_at": expires_at,
        }
    })))
}

async fn logout(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    if let Some(t) = bearer(&headers) {
        if let Ok(Some(session)) = st.sessions.get(&t).await {
            st.events.disconnect_session(session.user_id, &session.id, "revoked");
        }
        if let Err(e) = st.sessions.remove(&t).await {
            tracing::warn!("删除登录会话失败：{e}");
        }
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Serialize)]
struct Overview {
    online_devices: usize,
    servers: usize,
    web_ok: bool,
}

async fn overview(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Overview>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let all = st.web.list_sessions().await.unwrap_or_default();
    let visible = all
        .iter()
        .filter(|x| s.is_admin || x.user_id == s.user_id)
        .count();
    Ok(Json(Overview {
        online_devices: visible,
        servers: visible,
        web_ok: true,
    }))
}

#[derive(Serialize)]
struct ServerRow {
    device_ref: String,
    user_id: i64,
    current: bool,
    online: bool,
    hostname: Option<String>,
    alias: Option<String>,
    version: Option<String>,
    os: Option<String>,
    last_seen_time: Option<String>,
}

// -- EasyTier 服务器节点与服务器组（管理台） --------------------------------
//
// 节点接入端点仅由管理员节点接口回显，服务器组与客户端响应不返回；服务器组
// 的成员变化会动态刷新所有绑定房间的官方网络配置（见 server_groups::refresh_group_rooms）。

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
struct CreateServerNodeReq {
    name: String,
    endpoint: String,
    #[serde(default = "default_true")]
    enabled: bool,
}

#[derive(Deserialize, Default)]
struct UpdateServerNodeReq {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Deserialize)]
struct CreateServerGroupReq {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    node_ids: Vec<String>,
}

#[derive(Deserialize, Default)]
struct UpdateServerGroupReq {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize, Default)]
struct SetServerGroupNodesReq {
    #[serde(default)]
    node_ids: Vec<String>,
}

async fn admin_server_nodes(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let nodes = st
        .server_groups
        .list_nodes()
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({ "nodes": nodes })))
}

async fn admin_create_server_node(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<CreateServerNodeReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let name = crate::server_groups::normalize_name(&req.name, "服务器节点名称")
        .map_err(ApiError::from)?;
    let endpoint = crate::server_groups::normalize_endpoint(&req.endpoint)
        .map_err(ApiError::from)?;
    let verified = st
        .node_verifier
        .verify(&endpoint)
        .await
        .map_err(api_node_verify_error)?;
    if verified.kernel_version != crate::node_verify::REQUIRED_EASYTIER_VERSION {
        return Err(ApiError::conflict(
            "节点未通过 EasyTier 2.7.1 版本验证，无法登记",
        ));
    }
    let verification = NodeVerification::verified_271(endpoint.clone(), now_secs());
    let node = st
        .server_groups
        .create_verified_node(&name, &endpoint, req.enabled, &verification)
        .await
        .map_err(ApiError::from)?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "server_node.create",
            Some(&node.node_id),
            Some(&node.name),
            "ok",
        )
        .await;
    Ok(Json(json!({ "node": node })))
}

async fn admin_update_server_node(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node_id): axum::extract::Path<String>,
    Json(req): Json<UpdateServerNodeReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let current = st
        .server_groups
        .node_verification_state(&node_id)
        .await
        .map_err(ApiError::from)?;
    let normalized_endpoint = match req.endpoint.as_deref() {
        Some(raw) => Some(
            crate::server_groups::normalize_endpoint(raw).map_err(ApiError::from)?,
        ),
        None => None,
    };
    let target_endpoint = normalized_endpoint
        .clone()
        .unwrap_or_else(|| current.endpoint.clone());
    let endpoint_changed = target_endpoint != current.endpoint;
    let enabling = req.enabled == Some(true) && !current.enabled;
    let invalid_enabled_state =
        req.enabled != Some(false) && current.enabled && !current.verified;
    let needs_verification = endpoint_changed || enabling || invalid_enabled_state;
    let verification = if needs_verification {
        let verified = st
            .node_verifier
            .verify(&target_endpoint)
            .await
            .map_err(api_node_verify_error)?;
        if verified.kernel_version != crate::node_verify::REQUIRED_EASYTIER_VERSION {
            return Err(ApiError::conflict(
                "节点未通过 EasyTier 2.7.1 版本验证，无法保存",
            ));
        }
        Some(NodeVerification::verified_271(target_endpoint, now_secs()))
    } else {
        None
    };
    let (node, changed) = st
        .server_groups
        .update_node_verified(
            &node_id,
            ServerNodePatch {
                name: req.name,
                endpoint: normalized_endpoint,
                enabled: req.enabled,
            },
            verification.as_ref(),
        )
        .await
        .map_err(ApiError::from)?;
    sync_changed_room_configs(&st, &changed).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "server_node.update",
            Some(&node.node_id),
            Some(&node.name),
            "ok",
        )
        .await;
    Ok(Json(json!({ "node": node })))
}

async fn admin_delete_server_node(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node_id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let changed = st
        .server_groups
        .delete_node(&node_id)
        .await
        .map_err(ApiError::from)?;
    sync_changed_room_configs(&st, &changed).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "server_node.delete",
            Some("server-node"),
            None,
            "ok",
        )
        .await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateNetworkPolicyReq {
    mode: String,
}

async fn admin_network_policy(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let policy = st
        .server_groups
        .network_policy()
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({ "policy": policy })))
}

async fn admin_update_network_policy(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<UpdateNetworkPolicyReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let next = GlobalNetworkingMode::parse(&req.mode).map_err(ApiError::from)?;
    let previous = st
        .server_groups
        .global_networking_mode()
        .await
        .map_err(ApiError::from)?;
    st.server_groups
        .set_global_networking_mode(next)
        .await
        .map_err(ApiError::from)?;
    let changed = match reconcile_all_relay_policies(&st).await {
        Ok(changed) => changed,
        Err(error) => {
            if let Err(rollback_error) = st
                .server_groups
                .set_global_networking_mode(previous)
                .await
            {
                tracing::warn!(
                    error = %rollback_error,
                    "全局组网策略保存失败后回滚模式失败"
                );
            } else if let Err(reconcile_error) = reconcile_all_relay_policies(&st).await {
                tracing::warn!(
                    error = %reconcile_error,
                    "全局组网策略回滚后重新对账失败"
                );
            }
            return Err(error);
        }
    };
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network_policy.update",
            Some("global"),
            Some(&format!(
                "{}->{}",
                previous.as_str(),
                next.as_str()
            )),
            "ok",
        )
        .await;
    let policy = st
        .server_groups
        .network_policy()
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({
        "policy": policy,
        "refreshed_rooms": changed.len(),
    })))
}

async fn admin_server_groups(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let groups = st
        .server_groups
        .list_groups()
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({ "groups": groups })))
}

async fn admin_create_server_group(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<CreateServerGroupReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let group = st
        .server_groups
        .create_group(&req.name, &req.description, &req.node_ids)
        .await
        .map_err(ApiError::from)?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "server_group.create",
            Some(&group.group_id),
            Some(&group.name),
            "ok",
        )
        .await;
    Ok(Json(json!({ "group": group })))
}

async fn admin_update_server_group(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(group_id): axum::extract::Path<String>,
    Json(req): Json<UpdateServerGroupReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let group = st
        .server_groups
        .update_group(&group_id, req.name.as_deref(), req.description.as_deref())
        .await
        .map_err(ApiError::from)?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "server_group.update",
            Some(&group.group_id),
            Some(&group.name),
            "ok",
        )
        .await;
    Ok(Json(json!({ "group": group })))
}

async fn admin_delete_server_group(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(group_id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    st.server_groups
        .delete_group(&group_id)
        .await
        .map_err(ApiError::from)?;
    st.user_tiers
        .remove_server_group(&group_id)
        .await
        .map_err(user_tier_error)?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "server_group.delete",
            Some("server-group"),
            None,
            "ok",
        )
        .await;
    Ok(Json(json!({ "ok": true })))
}

async fn admin_set_server_group_nodes(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(group_id): axum::extract::Path<String>,
    Json(req): Json<SetServerGroupNodesReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let (group, changed) = st
        .server_groups
        .set_group_nodes(&group_id, &req.node_ids)
        .await
        .map_err(ApiError::from)?;
    sync_changed_room_configs(&st, &changed).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "server_group.members.update",
            Some(&group.group_id),
            Some(&group.name),
            "ok",
        )
        .await;
    Ok(Json(json!({
        "group": group,
        "refreshed_rooms": changed.len(),
    })))
}

/// 服务器组变更后：对受影响房间的好友共享做一次同步（只读共享不涉及），
/// 同时把 `rooms` 事件推给房主，让界面尽快刷新。房间自身的 managed config
/// 由官方 easytier-web 的 central reconciler 依据更新后的 `networks` 重新发布。
pub(crate) async fn sync_changed_room_configs(st: &AppState, changed: &[(i64, String)]) {
    for (user_id, network_id) in changed {
        let mut friends = Vec::new();
        if let Ok(targets) = st.social.network_share_targets(network_id).await {
            if !targets.is_empty() {
                for e in st.social.sync(&st.web, &targets).await {
                    tracing::warn!("服务器组变更后同步好友共享失败：{e}");
                }
                friends = targets.iter().map(|t| t.friend_user_id).collect();
            }
        }
        publish_room_changed(st, *user_id, network_id, &friends).await;
    }
}

/// 成员增删或成员配置变化后立即重新对齐受管覆盖配置与入口。
async fn refresh_room_after_member_change(st: &AppState, user_id: i64, network_id: &str) {
    match st.server_groups.refresh_room(user_id, network_id).await {
        Ok(changed) => {
            if !changed.is_empty() {
                sync_changed_room_configs(st, &changed).await;
            }
        }
        Err(e) => {
            tracing::warn!("房间成员变化后刷新受管策略失败：{e}");
        }
    }
}

/// 客户端可选的服务器组列表：只返回组名称、说明与启用节点数量，不含节点名/端点。
async fn client_server_groups(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let allowed = st
        .user_tiers
        .allowed_server_group_ids(s.user_id)
        .await
        .map_err(user_tier_error)?;
    let mut groups = st
        .server_groups
        .client_groups()
        .await
        .map_err(ApiError::from)?;
    if let Some(allowed) = allowed {
        groups.retain(|group| allowed.iter().any(|id| id == &group.group_id));
    }
    Ok(Json(json!({ "groups": groups })))
}

async fn servers(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Vec<ServerRow>>, ApiError> {
    let me = require_session(&st, &headers).await?;
    let sessions = st.web.list_sessions().await.unwrap_or_default();
    // 只保存在线身份，不把接入地址带进管理台响应。
    let live: std::collections::HashSet<(i64, String)> = sessions
        .iter()
        .filter(|s| me.is_admin || s.user_id == me.user_id)
        .map(|s| (s.user_id, s.machine_id.clone()))
        .collect();

    let devices = st
        .central
        .devices(me.viewer())
        .await
        .map_err(ApiError::from)?;
    let known: std::collections::HashSet<(i64, String)> = devices
        .iter()
        .map(|d| (d.user_id, d.machine_id.clone()))
        .collect();
    let mut rows: Vec<ServerRow> = devices
        .into_iter()
        .map(|d| ServerRow {
            online: live.contains(&(d.user_id, d.machine_id.clone())),
            current: me.machine_id.as_deref() == Some(d.machine_id.as_str()),
            device_ref: device_ref(&d.machine_id),
            user_id: d.user_id,
            hostname: Some(d.hostname).filter(|h| !h.is_empty()),
            alias: d.alias,
            version: Some(d.version).filter(|v| !v.is_empty()),
            os: Some(d.os).filter(|o| !o.is_empty() && o != "unknown"),
            last_seen_time: Some(d.last_seen_time),
        })
        .collect();

    // 刚接入、尚未写入 devices 表的会话也先展示出来。
    for key in live {
        if known.contains(&key) {
            continue;
        }
        rows.push(ServerRow {
            device_ref: device_ref(&key.1),
            user_id: key.0,
            current: me.machine_id.as_deref() == Some(key.1.as_str()),
            online: true,
            hostname: None,
            alias: None,
            version: None,
            os: None,
            last_seen_time: None,
        });
    }

    rows.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| a.hostname.cmp(&b.hostname))
            .then_with(|| a.device_ref.cmp(&b.device_ref))
    });
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct AuditQuery {
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn audit_list(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<AuditQuery>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let entries = st
        .audit
        .list(q.limit.unwrap_or(200), q.offset.unwrap_or(0))
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?
        .into_iter()
        .map(|mut row| {
            for key in ["resource", "detail"] {
                if let Some(value) = row.get(key).and_then(Value::as_str) {
                    row[key] = json!(scrub_audit_text(value));
                }
            }
            row
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({"entries": entries})))
}

#[derive(Deserialize)]
struct AuditExportQuery {
    from: Option<String>,
    to: Option<String>,
    format: Option<String>,
    limit: Option<i64>,
}

fn normalize_audit_bound(raw: Option<&str>, end: bool) -> Result<Option<String>, ApiError> {
    let Some(raw) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let (date, time) = match raw.len() {
        10 => (raw, None),
        19 if raw.as_bytes()[10] == b' ' => (&raw[..10], Some(&raw[11..])),
        _ => return Err(ApiError::bad_request("时间格式应为 YYYY-MM-DD 或 YYYY-MM-DD HH:MM:SS")),
    };
    if !valid_audit_date(date) {
        return Err(ApiError::bad_request("日期不合法"));
    }
    if let Some(time) = time {
        if !valid_audit_time(time) {
            return Err(ApiError::bad_request("时间不合法"));
        }
        return Ok(Some(raw.to_string()));
    }
    Ok(Some(if end {
        format!("{date} 23:59:59")
    } else {
        format!("{date} 00:00:00")
    }))
}

fn valid_audit_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| {
        bytes[range].iter().all(u8::is_ascii_digit)
    };
    if !digits(0..4) || !digits(5..7) || !digits(8..10) {
        return false;
    }
    let month: u32 = date[5..7].parse().unwrap_or(0);
    let day: u32 = date[8..10].parse().unwrap_or(0);
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn valid_audit_time(time: &str) -> bool {
    let bytes = time.as_bytes();
    if bytes.len() != 8 || bytes[2] != b':' || bytes[5] != b':' {
        return false;
    }
    let parts = [&time[0..2], &time[3..5], &time[6..8]];
    if !parts.iter().all(|p| p.as_bytes().iter().all(u8::is_ascii_digit)) {
        return false;
    }
    let h: u32 = time[0..2].parse().unwrap_or(99);
    let m: u32 = time[3..5].parse().unwrap_or(99);
    let s: u32 = time[6..8].parse().unwrap_or(99);
    h < 24 && m < 60 && s < 60
}

/// 导出前脱敏：地址/对等入口整体替换，UUID（机器/对象标识）替换为占位符。
fn scrub_audit_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for (i, token) in raw.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if token.contains("://")
            || looks_like_address(token)
            || looks_like_secret_token(token)
        {
            out.push_str("[redacted]");
        } else {
            out.push_str(&mask_uuids(token));
        }
    }
    out
}

fn looks_like_address(token: &str) -> bool {
    let Some((host, port)) = token.rsplit_once(':') else {
        return false;
    };
    !host.is_empty()
        && !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
        && host
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.')
}

fn looks_like_secret_token(token: &str) -> bool {
    let trimmed = token.trim_matches(|c: char| matches!(c, ',' | ';' | '"' | '\'' | '(' | ')'));
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if ["secret", "token", "credential", "invite"].iter().any(|marker| lower.contains(marker))
        && trimmed.len() >= 8
    {
        return true;
    }
    trimmed.len() >= 24
        && trimmed
            .chars()
            .all(|c| c.is_ascii_hexdigit() || matches!(c, '-' | '_'))
        && !(trimmed.len() == 36 && is_uuid_slice(trimmed.as_bytes()))
}

fn mask_uuids(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 36 <= bytes.len() && is_uuid_slice(&bytes[i..i + 36]) {
            out.push_str("[device]");
            i += 36;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_uuid_slice(bytes: &[u8]) -> bool {
    if bytes.len() != 36 {
        return false;
    }
    for (i, b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if *b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn csv_safe(value: &str) -> String {
    let guarded = if matches!(
        value.chars().next(),
        Some('=' | '+' | '-' | '@' | '\t' | '\r')
    ) {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

fn audit_value(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .map(scrub_audit_text)
        .unwrap_or_default()
}

async fn audit_export(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<AuditExportQuery>,
) -> Result<Response, ApiError> {
    let s = require_session(&st, &headers).await?;
    require_admin(&s)?;
    let format = q.format.as_deref().unwrap_or("csv");
    if !matches!(format, "csv" | "jsonl") {
        return Err(ApiError::bad_request("导出格式只支持 csv 或 jsonl"));
    }
    let from = normalize_audit_bound(q.from.as_deref(), false)?;
    let to = normalize_audit_bound(q.to.as_deref(), true)?;
    if let (Some(from), Some(to)) = (&from, &to) {
        if from > to {
            return Err(ApiError::bad_request("开始时间不能晚于结束时间"));
        }
    }
    let limit = q.limit.unwrap_or(10_000).clamp(1, 100_000);
    let mut rows = st
        .audit
        .export(from.as_deref(), to.as_deref(), limit + 1)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let truncated = rows.len() as i64 > limit;
    if truncated {
        rows.truncate(limit as usize);
    }
    let count = rows.len();
    let (content_type, body) = if format == "jsonl" {
        let mut text = String::new();
        for row in &rows {
            let item = json!({
                "id": row.get("id").cloned().unwrap_or(Value::Null),
                "ts": audit_value(row, "ts"),
                "actor_id": row.get("actor_id").cloned().unwrap_or(Value::Null),
                "actor": audit_value(row, "actor"),
                "action": audit_value(row, "action"),
                "resource": row.get("resource").and_then(Value::as_str).map(scrub_audit_text),
                "detail": row.get("detail").and_then(Value::as_str).map(scrub_audit_text),
                "result": audit_value(row, "result"),
            });
            text.push_str(&serde_json::to_string(&item).unwrap_or_default());
            text.push('\n');
        }
        ("application/x-ndjson; charset=utf-8", text)
    } else {
        let mut text = String::from("id,ts,actor_id,actor,action,resource,detail,result\n");
        for row in &rows {
            let cells = [
                row.get("id").and_then(Value::as_i64).map(|v| v.to_string()).unwrap_or_default(),
                csv_safe(&audit_value(row, "ts")),
                row.get("actor_id")
                    .and_then(Value::as_i64)
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                csv_safe(&audit_value(row, "actor")),
                csv_safe(&audit_value(row, "action")),
                csv_safe(&audit_value(row, "resource")),
                csv_safe(&audit_value(row, "detail")),
                csv_safe(&audit_value(row, "result")),
            ];
            text.push_str(&cells.join(","));
            text.push('\n');
        }
        ("text/csv; charset=utf-8", text)
    };
    if body.len() > 32 * 1024 * 1024 {
        return Err(ApiError::payload_too_large("导出数据过大，请缩小时间范围"));
    }
    st.audit
        .log(
            s.user_id,
            &s.username,
            "audit.export",
            Some(&format!("rows:{count}")),
            Some(&format!(
                "format:{format} from:{} to:{} truncated:{truncated}",
                from.as_deref().unwrap_or("-"),
                to.as_deref().unwrap_or("-")
            )),
            "ok",
        )
        .await;
    let mut out_headers = HeaderMap::new();
    out_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    let ext = if format == "jsonl" { "jsonl" } else { "csv" };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(value) = HeaderValue::from_str(&format!(
        "attachment; filename=\"bintier-audit-{stamp}.{ext}\""
    )) {
        out_headers.insert(header::CONTENT_DISPOSITION, value);
    }
    out_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out_headers.insert(
        "x-audit-truncated",
        HeaderValue::from_static(if truncated { "true" } else { "false" }),
    );
    Ok((StatusCode::OK, out_headers, body).into_response())
}

/// 踢下线：通过官方内部接口断开指定会话，管理员可操作任意节点。
async fn disconnect_server(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(ref_id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let me = require_session(&st, &headers).await?;
    let sessions = st.web.list_sessions().await?;
    let session = sessions
        .into_iter()
        .find(|s| {
            (me.is_admin || s.user_id == me.user_id) && device_ref(&s.machine_id) == ref_id
        })
        .ok_or_else(|| ApiError::not_found("服务器节点不在线"))?;
    let machine_id = session.machine_id.clone();
    st.web
        .disconnect_device(session.user_id, &machine_id)
        .await?;
    let label = st
        .central
        .find_device_for_user(session.user_id, &machine_id)
        .await
        .ok()
        .flatten()
        .map(|d| d.alias.unwrap_or(d.hostname))
        .unwrap_or_else(|| "设备".to_string());
    st.audit
        .log(
            me.user_id,
            &me.username,
            "device.disconnect",
            Some(&label),
            Some(&format!("owner_id={}", session.user_id)),
            "ok",
        )
        .await;
    Ok(Json(json!({"ok": true})))
}

/// 封禁设备：官方只允许设备所有者操作（删除设备并加入封禁表）。
async fn block_server(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(ref_id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let me = require_session(&st, &headers).await?;
    let devices = st
        .central
        .devices(Some(me.user_id))
        .await
        .map_err(ApiError::from)?;
    let device = devices
        .into_iter()
        .find(|d| device_ref(&d.machine_id) == ref_id)
        .ok_or_else(|| ApiError::not_found("设备不存在"))?;
    let machine_id = device.machine_id.clone();
    if me.machine_id.as_deref() == Some(machine_id.as_str()) {
        return Err(ApiError::bad_request("不能封禁当前正在使用的设备"));
    }
    // 官方接口只允许设备所有者操作；管理员也不能封禁他人设备。
    let auth = crate::easytier::SessionAuth {
        cookie: me.cookie.clone(),
    };
    st.web
        .delete_machine(&auth, &machine_id, true)
        .await
        .map_err(device_web_error)?;
    st.audit
        .log(
            me.user_id,
            &me.username,
            "device.block",
            Some(&device.hostname),
            Some("来源:管理台"),
            "ok",
        )
        .await;
    Ok(Json(json!({"ok": true})))
}

/// 以当前登录用户在官方控制面上的身份执行写操作。
async fn with_user<T>(
    st: &AppState,
    s: &Session,
    f: impl Fn(&WebClient, crate::easytier::SessionAuth) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::easytier::Result<T>> + Send + '_>>,
) -> Result<T, ApiError> {
    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    f(&st.web, auth).await.map_err(ApiError::from)
}

/// 当前在线的设备集合（官方 sessions 里的都是活跃会话）。
async fn online_devices(st: &AppState) -> std::collections::HashSet<String> {
    st.web
        .list_sessions()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.machine_id)
        .collect()
}

/// 把 `rooms` 变更事件广播给房间全部相关成员（房主、共享成员及额外指定用户）。
async fn publish_room_changed(
    st: &AppState,
    owner_user_id: i64,
    network_id: &str,
    extra: &[i64],
) {
    let mut audience = vec![owner_user_id];
    match st
        .social
        .room_participant_user_ids(owner_user_id, network_id)
        .await
    {
        Ok(ids) => audience.extend(ids),
        Err(e) => tracing::warn!("查询房间通知对象失败：{e}"),
    }
    audience.extend_from_slice(extra);
    audience.sort_unstable();
    audience.dedup();
    st.events.publish_many(&audience, EventKind::Rooms);
}

/// 对比两次在线设备集合，返回发生变化的设备。
pub(crate) fn changed_online_machines(
    before: &std::collections::HashSet<String>,
    after: &std::collections::HashSet<String>,
) -> Vec<String> {
    let mut changed: Vec<String> = before.symmetric_difference(after).cloned().collect();
    changed.sort_unstable();
    changed
}

/// 官方会话集合变化后，只向展示口径包含这些设备的房间广播 `rooms`。
pub(crate) async fn publish_presence_changes(
    st: &AppState,
    before: &std::collections::HashSet<String>,
    after: &std::collections::HashSet<String>,
) {
    for machine_id in changed_online_machines(before, after) {
        match st.social.rooms_watching_machine(&machine_id).await {
            Ok(rooms) => {
                for (owner_user_id, network_id) in rooms {
                    publish_room_changed(st, owner_user_id, &network_id, &[]).await;
                }
            }
            Err(e) => tracing::warn!("查询设备相关房间失败：{e}"),
        }
    }
}

async fn networks(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let online = online_devices(&st).await;
    let mut v = st
        .central
        .list_networks(s.viewer(), &online)
        .await
        .map_err(ApiError::from)?;
    v = scrub_networks(v);
    st.server_groups
        .attach_room_groups(&mut v, None)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(v))
}

/// 在线成员下钻列表。只能看到与房间列表相同范围的房间，且仅返回展示字段。
async fn online_members(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let online = online_devices(&st).await;
    let rows = st
        .central
        .online_members(s.viewer(), &online)
        .await
        .map_err(ApiError::from)?;
    let members: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            json!({
                "member_ref": admin_ref(
                    "member",
                    &format!("{}:{}", row.user_id, row.machine_id)
                ),
                "network_id": row.network_id,
                "room_name": row.room_name,
                "account": row.owner_username,
                "display_name": row.display_name,
                "os": row.os,
                "version": row.version,
                "last_seen_time": row.last_seen_time,
            })
        })
        .collect();
    Ok(Json(json!({
        "total": members.len(),
        "members": members,
    })))
}

/// 展示层脱敏：移除网络密钥与对等入口地址，避免泄露服务器信息。
fn scrub_networks(mut v: Value) -> Value {
    let remove = |obj: &mut serde_json::Map<String, Value>| {
        obj.remove("network_secret");
        obj.remove("peer_urls");
        obj.remove("public_server_url");
    };
    if let Some(list) = v.get_mut("networks").and_then(Value::as_array_mut) {
        for item in list {
            if let Some(obj) = item.as_object_mut() {
                remove(obj);
            }
        }
    } else if let Some(obj) = v.as_object_mut() {
        remove(obj);
    }
    v
}

fn scrub_admin_members(mut v: Value) -> Value {
    if let Some(list) = v.get_mut("members").and_then(Value::as_array_mut) {
        for item in list {
            let Some(obj) = item.as_object_mut() else {
                continue;
            };
            if let Some(device_id) = obj.get("device_id").and_then(Value::as_str) {
                obj.insert("member_ref".into(), json!(device_ref(device_id)));
            }
            obj.remove("device_id");
            obj.remove("credential_id");
        }
    }
    v
}

fn scrub_admin_credentials(v: Value) -> Value {
    let list = v
        .get("credentials")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("credential_id").and_then(Value::as_str)?;
                    Some(json!({
                        "credential_ref": credential_ref(id),
                        "expiry_unix": item.get("expiry_unix").cloned().unwrap_or(Value::Null),
                        "reusable": item.get("reusable").cloned().unwrap_or(json!(false)),
                        "online_peers": item
                            .get("online_peers")
                            .and_then(Value::as_array)
                            .map(|peers| peers.len())
                            .unwrap_or(0),
                    }))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({"credentials": list})
}

fn admin_server_rooms(info: &Value) -> Value {
    let instances = info
        .pointer("/info/map")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(network_id, value)| {
                    json!({
                        "network_id": network_id,
                        "running": value.get("running").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({"instances": instances})
}

async fn resolve_room_member(
    st: &AppState,
    viewer: Option<i64>,
    network_id: &str,
    member_ref: &str,
) -> Result<String, ApiError> {
    let owner = st
        .central
        .network_owner(viewer, network_id)
        .await
        .map_err(ApiError::from)?;
    let empty = std::collections::HashSet::new();
    let members = st
        .central
        .list_members(Some(owner), network_id, &empty)
        .await
        .map_err(ApiError::from)?;
    members
        .get("members")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find_map(|member| {
                let device_id = member.get("device_id").and_then(Value::as_str)?;
                (device_ref(device_id) == member_ref).then(|| device_id.to_string())
            })
        })
        .ok_or_else(|| ApiError::not_found("房间成员不存在"))
}

async fn resolve_credential(
    st: &AppState,
    viewer: i64,
    network_id: &str,
    target_ref: &str,
) -> Result<String, ApiError> {
    let owner = st
        .central
        .network_owner(Some(viewer), network_id)
        .await
        .map_err(ApiError::from)?;
    let list = st
        .central
        .list_credentials(Some(owner), network_id)
        .await
        .map_err(ApiError::from)?;
    list.get("credentials")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find_map(|item| {
                let id = item.get("credential_id").and_then(Value::as_str)?;
                (credential_ref(id) == target_ref).then(|| id.to_string())
            })
        })
        .ok_or_else(|| ApiError::not_found("邀请码不存在"))
}

async fn ensure_room_quota(st: &AppState, user_id: i64) -> Result<(), ApiError> {
    let tier_limit = st
        .user_tiers
        .max_owned_rooms_for_user(user_id)
        .await
        .map_err(user_tier_error)?;
    let override_limit = st
        .users
        .room_limit(user_id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let limit = override_limit.unwrap_or(tier_limit);
    let owned = st
        .central
        .owned_room_count(user_id)
        .await
        .map_err(ApiError::from)?;
    if owned >= limit {
        return Err(ApiError::conflict(&format!(
            "该账号最多可创建 {limit} 个房间，当前已有 {owned} 个"
        )));
    }
    Ok(())
}

async fn ensure_room_server_group_allowed(
    st: &AppState,
    user_id: i64,
    server_group_id: &str,
) -> Result<(), ApiError> {
    if !st
        .user_tiers
        .can_use_server_group(user_id, server_group_id)
        .await
        .map_err(user_tier_error)?
    {
        return Err(ApiError::forbidden("当前用户等级不可使用所选服务器组"));
    }
    Ok(())
}

async fn ensure_room_member_capacity(
    st: &AppState,
    owner_user_id: i64,
    network_id: &str,
    additional: i64,
) -> Result<(), ApiError> {
    if additional <= 0 {
        return Ok(());
    }
    let limit = st
        .user_tiers
        .max_room_members_for_user(owner_user_id)
        .await
        .map_err(user_tier_error)?;
    let current = st
        .social
        .room_member_seat_count(owner_user_id, network_id)
        .await
        .map_err(ApiError::from)?;
    if current + additional > limit {
        return Err(ApiError::conflict(&format!(
            "该房间最多可容纳 {limit} 名成员（含房主设备），当前已有 {current} 名"
        )));
    }
    Ok(())
}

async fn rollback_created_room(
    st: &AppState,
    session: &Session,
    user_id: i64,
    network_id: &str,
) {
    let target = network_id.to_string();
    if let Err(e) = with_user(st, session, move |web, auth| {
        let target = target.clone();
        Box::pin(async move { web.delete_network(&auth, &target).await })
    })
    .await
    {
        tracing::warn!(
            network_id = %network_id,
            status = e.status.as_u16(),
            "创建房间后续初始化失败，回滚官方房间失败"
        );
    }
    if let Err(e) = st.server_groups.unbind_room(user_id, network_id).await {
        tracing::warn!(
            network_id = %network_id,
            "创建房间后续初始化失败，清理服务器组绑定失败：{e}"
        );
    }
    if let Err(e) = st
        .relay_store
        .delete_policy(&RoomKey {
            user_id,
            network_id: network_id.to_string(),
        })
        .await
    {
        tracing::warn!(
            network_id = %network_id,
            "创建房间后续初始化失败，清理受管策略失败：{e}"
        );
    }
}

async fn create_network(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let raw_name = payload
        .get("display_name")
        .or_else(|| payload.pointer("/settings/display_name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let display_name = normalized_room_display_name(raw_name)?;
    let server_group_id = required_server_group_id(
        payload.get("server_group_id").and_then(Value::as_str),
    )?;
    let room_create_guard = st
        .users
        .lock_room_create(s.user_id)
        .await
        .map_err(shared_lock_error)?;
    ensure_room_quota(&st, s.user_id).await?;
    ensure_room_server_group_allowed(&st, s.user_id, &server_group_id).await?;
    let enforce_relay =
        room_creation_requires_relay(&st, s.user_id, &server_group_id).await?;
    let (networking_method, peer_urls) = if enforce_relay {
        ("Standalone".to_string(), Vec::new())
    } else {
        room_peers_for_server_group(&st, &server_group_id).await?
    };
    let used = st
        .central
        .used_virtual_cidrs(s.user_id)
        .await
        .map_err(ApiError::from)?;
    // 服务器节点只能通过服务器组使用；模式、入口、网段与密钥统一由中心生成。
    let upstream = json!({
        "settings": {
            "display_name": &display_name,
            "network_name": room_network_name(&display_name),
            "networking_method": networking_method,
            "peer_urls": peer_urls,
            "virtual_cidr": next_room_cidr(&used),
            "secure_mode": ROOM_STANDARD_SECURE_MODE,
        },
        "network_secret": room_secret(),
    });
    room_create_guard
        .verify()
        .await
        .map_err(shared_lock_error)?;
    let v = with_user(&st, &s, move |web, auth| {
        let upstream = upstream.clone();
        Box::pin(async move { web.create_network(&auth, &upstream).await })
    })
    .await?;
    let network_id = v
        .get("network_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if network_id.is_empty() {
        return Err(ApiError::internal("中心未返回房间标识"));
    }
    if let Err(e) = st
        .server_groups
        .bind_room(s.user_id, &network_id, &server_group_id)
        .await
    {
        rollback_created_room(&st, &s, s.user_id, &network_id).await;
        return Err(ApiError::from(e));
    }
    if enforce_relay {
        let changed = match reconcile_user_relay_policy(&st, s.user_id).await {
            Ok(changed) => changed,
            Err(e) => {
                rollback_created_room(&st, &s, s.user_id, &network_id).await;
                return Err(e);
            }
        };
        if let Err(e) = ensure_managed_room_entry(&st, s.user_id, &network_id).await {
            rollback_created_room(&st, &s, s.user_id, &network_id).await;
            return Err(e);
        }
        if !changed.is_empty() {
            sync_changed_room_configs(&st, &changed).await;
        }
    }
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.create",
            Some(&network_id),
            Some(&display_name),
            "ok",
        )
        .await;
    Ok(Json(json!({"ok": true})))
}

async fn update_network(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let raw_name = payload
        .get("display_name")
        .or_else(|| payload.pointer("/settings/display_name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let display_name = normalized_room_display_name(raw_name)?;
    let online = online_devices(&st).await;
    let current = st
        .central
        .get_network(Some(s.user_id), &id, &online)
        .await
        .map_err(ApiError::from)?;
    let mut upstream = room_rename_payload(&current, &display_name);
    apply_room_group_peers(&st, s.user_id, &id, &mut upstream).await?;
    let target = id.clone();
    let v = with_user(&st, &s, move |web, auth| {
        let target = target.clone();
        let upstream = upstream.clone();
        Box::pin(async move { web.update_network(&auth, &target, &upstream).await })
    })
    .await?;
    refresh_room_after_member_change(&st, s.user_id, &id).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.update",
            Some(&id),
            Some(&display_name),
            "ok",
        )
        .await;
    let _ = v;
    Ok(Json(json!({"ok": true})))
}

async fn delete_network(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let target = id.clone();
    with_user(&st, &s, move |web, auth| {
        let target = target.clone();
        Box::pin(async move { web.delete_network(&auth, &target).await })
    })
    .await?;
    if let Err(e) = st.server_groups.unbind_room(s.user_id, &id).await {
        tracing::warn!("删除房间后解除服务器组绑定失败：{e}");
    }
    if let Err(e) = st
        .relay_store
        .delete_policy(&RoomKey {
            user_id: s.user_id,
            network_id: id.clone(),
        })
        .await
    {
        tracing::warn!("删除房间后清理受管策略失败：{e}");
    }
    let audience = st
        .social
        .room_participant_user_ids(s.user_id, &id)
        .await
        .unwrap_or_default();
    // 房间删除后清掉所有好友共享实例，避免好友设备上留下已删除房间。
    if let Ok(targets) = st.social.revoke_network(&id).await {
        for e in st.social.sync(&st.web, &targets).await {
            tracing::warn!("删除房间后清理好友共享失败：{e}");
        }
    }
    let mut room_audience = audience;
    room_audience.push(s.user_id);
    room_audience.sort_unstable();
    room_audience.dedup();
    st.events.publish_many(&room_audience, EventKind::Rooms);
    st.audit
        .log(s.user_id, &s.username, "network.delete", Some(&id), None, "ok")
        .await;
    Ok(Json(json!({"ok": true})))
}

async fn network_members(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let online = online_devices(&st).await;
    let mut v = st
        .central
        .list_members(s.viewer(), &id, &online)
        .await
        .map_err(ApiError::from)?;
    let owner = st
        .central
        .network_owner(s.viewer(), &id)
        .await
        .map_err(ApiError::from)?;
    let notes = st
        .social
        .room_member_notes(owner, &id)
        .await
        .map_err(ApiError::from)?;
    if let Some(members) = v.get_mut("members").and_then(Value::as_array_mut) {
        for member in members {
            let Some(device) = member
                .get("device_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            if let Some(obj) = member.as_object_mut() {
                obj.insert(
                    "note".into(),
                    notes
                        .get(&device_note_key(&device))
                        .cloned()
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                );
            }
        }
    }

    // 在线成员并发采集一次实例运行时信息，补充延迟与流量。
    let devices: Vec<String> = v
        .get("members")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|m| m.get("online").and_then(Value::as_bool).unwrap_or(false))
                .filter_map(|m| m.get("device_id").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let mut stats = std::collections::HashMap::new();
    if !devices.is_empty() {
        let mut set = tokio::task::JoinSet::new();
        for device in devices {
            let web = st.web.clone();
            set.spawn(async move {
                let info = web.collect_network_info(owner, &device).await.ok();
                (device, info)
            });
        }
        while let Some(joined) = set.join_next().await {
            if let Ok((device, Some(info))) = joined {
                stats.insert(device, parse_member_runtime(&info, &id));
            }
        }
    }

    if let Some(arr) = v.get_mut("members").and_then(Value::as_array_mut) {
        for m in arr {
            let Some(device) = m.get("device_id").and_then(Value::as_str) else {
                continue;
            };
            let Some(rt) = stats.remove(device) else {
                continue;
            };
            if let Some(obj) = m.as_object_mut() {
                obj.insert("runtime_virtual_ipv4".into(), json!(rt.ip));
                obj.insert("latency_ms".into(), json!(rt.latency_ms));
                obj.insert("rx_bytes".into(), json!(rt.rx));
                obj.insert("tx_bytes".into(), json!(rt.tx));
            }
        }
    }
    Ok(Json(scrub_admin_members(v)))
}

struct MemberRuntime {
    ip: Option<String>,
    latency_ms: Option<f64>,
    rx: u64,
    tx: u64,
}

/// 从官方 `NetworkInstanceRunningInfo` 里取虚拟 IP、连接延迟与收发字节。
fn parse_member_runtime(info: &Value, network_id: &str) -> MemberRuntime {
    let empty = MemberRuntime {
        ip: None,
        latency_ms: None,
        rx: 0,
        tx: 0,
    };
    let Some(inst) = info.pointer(&format!("/info/map/{network_id}")) else {
        return empty;
    };
    let ip = inst
        .pointer("/my_node_info/virtual_ipv4/address/addr")
        .and_then(Value::as_u64)
        .map(ipv4_string);
    let mut rx = 0u64;
    let mut tx = 0u64;
    let mut lat_sum = 0u64;
    let mut lat_n = 0u64;
    if let Some(peers) = inst.get("peers").and_then(Value::as_array) {
        for peer in peers {
            let Some(conns) = peer.get("conns").and_then(Value::as_array) else {
                continue;
            };
            for conn in conns {
                if conn.get("is_closed").and_then(Value::as_bool).unwrap_or(false) {
                    continue;
                }
                if let Some(s) = conn.get("stats") {
                    rx += s.get("rx_bytes").and_then(Value::as_u64).unwrap_or(0);
                    tx += s.get("tx_bytes").and_then(Value::as_u64).unwrap_or(0);
                    let l = s.get("latency_us").and_then(Value::as_u64).unwrap_or(0);
                    if l > 0 {
                        lat_sum += l;
                        lat_n += 1;
                    }
                }
            }
        }
    }
    MemberRuntime {
        ip,
        latency_ms: (lat_n > 0).then(|| lat_sum as f64 / lat_n as f64 / 1000.0),
        rx,
        tx,
    }
}

fn ipv4_string(v: u64) -> String {
    let a = v as u32;
    format!(
        "{}.{}.{}.{}",
        (a >> 24) & 0xff,
        (a >> 16) & 0xff,
        (a >> 8) & 0xff,
        a & 0xff
    )
}

async fn add_members(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let requested: Vec<String> = payload
        .get("member_refs")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if requested.is_empty() {
        return Err(ApiError::bad_request("请选择要加入房间的设备"));
    }
    let devices = st
        .central
        .devices(Some(owner))
        .await
        .map_err(ApiError::from)?;
    let mut device_ids = Vec::with_capacity(requested.len());
    for item in &requested {
        let device = devices
            .iter()
            .find(|d| device_ref(&d.machine_id) == *item)
            .ok_or_else(|| ApiError::bad_request("设备引用无效，请刷新后重试"))?;
        if !device_ids.contains(&device.machine_id) {
            device_ids.push(device.machine_id.clone());
        }
    }
    let member_guard = st
        .users
        .lock_room_members(owner, &id)
        .await
        .map_err(shared_lock_error)?;
    let mut additional = 0i64;
    for device_id in &device_ids {
        if !st
            .central
            .is_room_member(owner, &id, device_id)
            .await
            .map_err(ApiError::from)?
        {
            additional += 1;
        }
    }
    ensure_room_member_capacity(&st, owner, &id, additional).await?;
    member_guard.verify().await.map_err(shared_lock_error)?;
    let upstream = json!({"device_ids": device_ids});
    let count = device_ids.len();
    let target = id.clone();
    let v = with_user(&st, &s, move |web, auth| {
        let target = target.clone();
        let upstream = upstream.clone();
        Box::pin(async move { web.add_members(&auth, &target, &upstream).await })
    })
    .await?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.member.add",
            Some(&id),
            Some(&format!("members:{count}")),
            "ok",
        )
        .await;
    let _ = v;
    refresh_room_after_member_change(&st, owner, &id).await;
    publish_room_changed(&st, owner, &id, &[]).await;
    Ok(Json(json!({"ok": true})))
}

async fn network_detail(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let online = online_devices(&st).await;
    let mut v = st
        .central
        .get_network(s.viewer(), &id, &online)
        .await
        .map_err(ApiError::from)?;
    v = scrub_networks(v);
    let owner = v.get("user_id").and_then(Value::as_i64).unwrap_or(s.user_id);
    st.server_groups
        .attach_room_group(&mut v, owner)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(v))
}

async fn update_member(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, member_ref)): axum::extract::Path<(String, String)>,
    Json(req): Json<AdminRoomMemberUpdateReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let device = resolve_room_member(&st, Some(s.user_id), &id, &member_ref).await?;
    if req.virtual_ipv4.is_none() && req.hostname_override.is_none() && req.note.is_none() {
        return Err(ApiError::bad_request("请至少修改一项成员信息"));
    }
    let note = match req.note.as_deref() {
        Some(raw) => Some(normalize_member_note(raw)?),
        None => None,
    };
    let mut upstream = serde_json::Map::new();
    if let Some(value) = req.hostname_override.as_deref() {
        let value = value.trim();
        if value.chars().count() > 64 || value.chars().any(char::is_control) {
            return Err(ApiError::bad_request("成员显示名需为不超过 64 个可见字符"));
        }
        upstream.insert("hostname_override".into(), json!(value));
    }

    let member_guard = st
        .users
        .lock_room_members(owner, &id)
        .await
        .map_err(shared_lock_error)?;
    let fixed_ip = match req.virtual_ipv4.as_deref() {
        Some(raw) if raw.trim().is_empty() => Some(String::new()),
        Some(raw) => Some(
            resolve_member_fixed_ip(&st, owner, &id, Some(&device), None, raw).await?,
        ),
        None => None,
    };
    if let Some(value) = &fixed_ip {
        upstream.insert("virtual_ipv4".into(), json!(value));
    }
    if !upstream.is_empty() {
        member_guard.verify().await.map_err(shared_lock_error)?;
        let payload = Value::Object(upstream);
        let target = id.clone();
        let device_id = device.clone();
        with_user(&st, &s, move |web, auth| {
            let target = target.clone();
            let device_id = device_id.clone();
            let payload = payload.clone();
            Box::pin(async move { web.update_member(&auth, &target, &device_id, &payload).await })
        })
        .await?;
    }
    if let Some(note) = &note {
        member_guard.verify().await.map_err(shared_lock_error)?;
        st.social
            .set_room_member_note(
                owner,
                &id,
                &device_note_key(&device),
                note.as_deref(),
                s.user_id,
            )
            .await
            .map_err(ApiError::from)?;
    }
    drop(member_guard);

    if let Some(value) = &fixed_ip {
        st.audit
            .log(
                s.user_id,
                &s.username,
                "network.member.ip.update",
                Some(&id),
                Some(if value.is_empty() {
                    "member.ip.auto"
                } else {
                    "member.ip.fixed"
                }),
                "ok",
            )
            .await;
    }
    if req.hostname_override.is_some() {
        st.audit
            .log(
                s.user_id,
                &s.username,
                "network.member.update",
                Some(&id),
                Some("member.hostname"),
                "ok",
            )
            .await;
    }
    if let Some(note) = &note {
        st.audit
            .log(
                s.user_id,
                &s.username,
                "network.member.note.update",
                Some(&id),
                Some(if note.is_some() {
                    "member.note.set"
                } else {
                    "member.note.clear"
                }),
                "ok",
            )
            .await;
    }
    if fixed_ip.is_some() {
        refresh_room_after_member_change(&st, owner, &id).await;
    }
    publish_room_changed(&st, owner, &id, &[]).await;
    Ok(Json(json!({"ok": true})))
}

async fn remove_member(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, member_ref)): axum::extract::Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let device = resolve_room_member(&st, Some(s.user_id), &id, &member_ref).await?;
    let target = id.clone();
    let remove_device = device.clone();
    let v = with_user(&st, &s, move |web, auth| {
        let target = target.clone();
        let device = remove_device.clone();
        Box::pin(async move { web.remove_member(&auth, &target, &device).await })
    })
    .await?;
    let _ = st
        .social
        .delete_room_member_note(owner, &id, &device_note_key(&device))
        .await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.member.remove",
            Some(&id),
            Some("member.remove"),
            "ok",
        )
        .await;
    let _ = v;
    refresh_room_after_member_change(&st, owner, &id).await;
    publish_room_changed(&st, owner, &id, &[]).await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdminRoomMemberUpdateReq {
    #[serde(default)]
    virtual_ipv4: Option<String>,
    #[serde(default)]
    hostname_override: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

async fn list_credentials(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    // 明文只在生成瞬间返回一次，列表里从不回传。
    let v = st
        .central
        .list_credentials(s.viewer(), &id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(scrub_admin_credentials(v)))
}

async fn generate_credential(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    st.central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let upstream = json!({
        "ttl_seconds": payload.get("ttl_seconds").cloned().unwrap_or(json!(30 * 86400)),
        "reusable": payload.get("reusable").and_then(Value::as_bool).unwrap_or(true),
    });
    let target = id.clone();
    let v = with_user(&st, &s, move |web, auth| {
        let target = target.clone();
        let upstream = upstream.clone();
        Box::pin(async move { web.generate_credential(&auth, &target, &upstream).await })
    })
    .await?;
    let credential_id = v
        .get("credential_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let credential_secret = v
        .get("credential_secret")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if credential_id.is_empty() || credential_secret.is_empty() {
        return Err(ApiError::internal("中心未返回完整邀请码"));
    }
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.credential.generate",
            Some(&id),
            Some("invite.generated"),
            "ok",
        )
        .await;
    // 明文只在这一个创建响应中返回，列表接口永远不回传。
    Ok(Json(json!({
        "ok": true,
        "credential_ref": credential_ref(&credential_id),
        "invite_code": format!("{credential_id}:{credential_secret}"),
        "expiry_unix": v.get("expiry_unix").cloned().unwrap_or(Value::Null),
        "reusable": v.get("reusable").cloned().unwrap_or(json!(true)),
    })))
}

async fn revoke_credential(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, credential_ref)): axum::extract::Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let credential_id = resolve_credential(&st, s.user_id, &id, &credential_ref).await?;
    let target = id.clone();
    let v = with_user(&st, &s, move |web, auth| {
        let target = target.clone();
        let credential_id = credential_id.clone();
        Box::pin(async move { web.revoke_credential(&auth, &target, &credential_id).await })
    })
    .await?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.credential.revoke",
            Some(&id),
            Some("invite.revoked"),
            "ok",
        )
        .await;
    let _ = v;
    Ok(Json(json!({"ok": true})))
}

/// 服务器节点下的房间：该机器实际运行中的网络实例。
async fn server_rooms(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(ref_id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let me = require_session(&st, &headers).await?;
    let sessions = st.web.list_sessions().await?;
    let session = sessions
        .into_iter()
        .find(|s| {
            (me.is_admin || s.user_id == me.user_id) && device_ref(&s.machine_id) == ref_id
        })
        .ok_or_else(|| ApiError::not_found("服务器节点不在线"))?;
    let machine_id = session.machine_id.clone();
    let info = st
        .web
        .collect_network_info(session.user_id, &machine_id)
        .await
        .map_err(|e| match e {
            // 节点刚好掉线时官方 RPC 会超时；给出可操作的提示而不是原始 504。
            crate::easytier::WebError::Status {
                status: 502 | 503 | 504,
                ..
            } => ApiError {
                status: StatusCode::GATEWAY_TIMEOUT,
                message: "节点未响应，可能刚刚离线；请刷新节点列表后重试".to_string(),
                code: None,
            },
            other => other.into(),
        })?;
    Ok(Json(admin_server_rooms(&info)))
}

// -- 客户端房间管理 --------------------------------------------------------
//
// 客户端只能管理**自己账号**的房间：列表、创建、加入、退出。中心在这里
// 注入组网入口与网络密钥，客户端既不填写、也永远看不到它们。

/// 客户端房间列表。`machine_id` 用于标注当前设备是否已加入。
async fn client_networks(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let machine_id = q
        .get("machine_id")
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
        .unwrap_or("");
    if !machine_id.is_empty() {
        validate_machine_id(machine_id)?;
    }
    let online = online_devices(&st).await;
    let mut v = st
        .central
        .client_rooms(s.user_id, machine_id, &online)
        .await
        .map_err(ApiError::from)?;
    st.social
        .decorate_rooms(s.user_id, machine_id, &mut v, &online)
        .await
        .map_err(ApiError::from)?;
    st.server_groups
        .attach_client_room_groups(&mut v, s.user_id, machine_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(v))
}

/// 客户端房间成员：官方成员 + 好友共享成员合并后的展示视图。
///
/// 房主看到全部成员，并能撤销好友共享；被共享的好友只能读（`can_manage=false`）。
/// 共享成员不在官方 `network_members` 里，来自 `bintier_room_shares`。
async fn client_network_members(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let machine_id = validate_machine_id(
        q.get("machine_id").map(String::as_str).unwrap_or(""),
    )?;
    let online = online_devices(&st).await;

    // 房主读自己的房间；否则必须当前设备确实收到过这个房间的共享。
    let (owner, can_manage, viewer_read_only) =
        match st.central.network_owner(Some(s.user_id), &id).await {
        Ok(owner) => (owner, true, false),
        Err(crate::central_db::CentralDbError::NotFound) => {
            let shared = st
                .social
                .shared_room_state(s.user_id, &id, &machine_id)
                .await
                .map_err(ApiError::from)?;
            let Some((share_state, share_access)) = shared else {
                return Err(ApiError::not_found("房间不存在"));
            };
            // 待房主确认的申请还没拿到任何房间信息，不能提前枚举成员与地址。
            if share_state == "requested" {
                // 这是业务状态，不是认证失败；用 409 避免客户端误清登录态。
                return Err(ApiError::conflict(
                    "加入申请还在等待房主确认，通过后才能查看成员",
                ));
            }
            let owner = st
                .central
                .network_owner(None, &id)
                .await
                .map_err(ApiError::from)?;
            (owner, false, share_access == "view")
        }
        Err(e) => return Err(ApiError::from(e)),
    };

    let viewer = if can_manage { Some(s.user_id) } else { None };
    let mut v = st
        .central
        .list_members(viewer, &id, &online)
        .await
        .map_err(ApiError::from)?;

    let shares = st
        .social
        .room_friend_shares(owner, &id, &online)
        .await
        .map_err(ApiError::from)?;
    let notes = if can_manage {
        st.social
            .room_member_notes(owner, &id)
            .await
            .map_err(ApiError::from)?
    } else {
        std::collections::HashMap::new()
    };

    if let Some(members) = v.get_mut("members").and_then(Value::as_array_mut) {
        // 官方成员：只保留展示字段。`temporary` 表示凭邀请码入网。
        for member in members.iter_mut() {
            let device = member
                .get("device_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = member
                .get("hostname")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("未命名设备")
                .to_string();
            let fixed_ipv4 = member
                .get("virtual_ipv4")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let ip = fixed_ipv4
                .clone()
                .or_else(|| {
                    member
                        .get("allocated_ipv4")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
            let details_visible = !viewer_read_only;
            let os = if details_visible {
                non_empty_json_string(member.get("os"))
            } else {
                None
            };
            let version = if details_visible {
                non_empty_json_string(member.get("version"))
            } else {
                None
            };
            let last_seen = if details_visible {
                non_empty_json_string(member.get("last_seen_time"))
            } else {
                None
            };
            let note = if can_manage {
                notes.get(&device_note_key(&device)).cloned()
            } else {
                None
            };
            let ip = if viewer_read_only { None } else { ip };
            let fixed_ipv4 = if viewer_read_only { None } else { fixed_ipv4 };
            let os = if viewer_read_only { None } else { os };
            let version = if viewer_read_only { None } else { version };
            let last_seen = if viewer_read_only { None } else { last_seen };
            let note = if viewer_read_only { None } else { note };
            let online = member
                .get("online")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let temporary = member
                .get("temporary")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_self = device == machine_id;
            // 房主可以移出房间内除本机以外的设备；共享成员走撤销共享，不在这里。
            let removable = can_manage && !is_self;
            *member = json!({
                "key": format!("device:{device}"),
                "name": name,
                "virtual_ipv4": ip,
                "fixed_ipv4": fixed_ipv4,
                "online": online,
                "kind": if temporary { "invite" } else { "device" },
                "is_self": is_self,
                "removable": removable,
                "friend_user_id": Value::Null,
                "friend_username": Value::Null,
                "share_id": Value::Null,
                "share_state": Value::Null,
                "share_access": Value::Null,
                "sync_failed": false,
                "os": os,
                "version": version,
                "last_seen": last_seen,
                "note": note,
                "editable": can_manage,
            });
        }

        // 好友共享成员：每台接收设备一条，房主可撤销。
        for share in shares {
            let share_id = share
                .get("share_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let friend_username = share
                .get("friend_username")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let hostname = share
                .get("hostname")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());
            let is_self = share
                .get("machine_id")
                .and_then(Value::as_str)
                .map(|m| m == machine_id)
                .unwrap_or(false);
            let invited = share
                .get("invited")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let state = share
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let requested = state == "requested";
            let access = share
                .get("access")
                .and_then(Value::as_str)
                .unwrap_or("connect")
                .to_string();
            let is_view = access == "view";
            let editable = can_manage && !requested && !is_view;
            let hide_ip = viewer_read_only || is_view;
            // 可连接成员之间可查看设备基础详情；房主备注始终只给房主。
            // 只读共享和待确认申请不展示系统、版本与最后在线时间。
            let details_visible = !viewer_read_only && !requested && !is_view;
            let os = if details_visible {
                non_empty_json_string(share.get("device_os"))
                    .map(|raw| crate::central_db::os_display(&raw))
                    .filter(|value| !value.trim().is_empty())
            } else {
                None
            };
            let version = if details_visible {
                non_empty_json_string(share.get("version"))
            } else {
                None
            };
            let last_seen = if details_visible {
                non_empty_json_string(share.get("last_seen_time"))
            } else {
                None
            };
            let note = if can_manage && details_visible {
                notes.get(&share_note_key(&share_id)).cloned()
            } else {
                None
            };
            let fixed_ipv4 = if editable
                && share.get("ip_fixed").and_then(Value::as_bool).unwrap_or(false)
            {
                non_empty_json_string(share.get("virtual_ipv4"))
            } else {
                None
            };
            members.push(json!({
                "key": format!("share:{share_id}"),
                "name": hostname.unwrap_or(&friend_username),
                // 待审批的申请还没分配地址，也不在线。
                "virtual_ipv4": if requested || hide_ip {
                    Value::Null
                } else {
                    share.get("virtual_ipv4").cloned().unwrap_or(Value::Null)
                },
                "fixed_ipv4": fixed_ipv4,
                "online": !requested
                    && share.get("online").and_then(Value::as_bool).unwrap_or(false),
                "kind": if requested {
                    "request"
                } else if invited {
                    "invite"
                } else {
                    "friend"
                },
                "is_self": is_self,
                "removable": can_manage && !requested,
                // 被共享的好友只读：不把其他好友的内部 user_id 暴露出去。
                "friend_user_id": if can_manage {
                    share.get("friend_user_id").cloned().unwrap_or(Value::Null)
                } else {
                    Value::Null
                },
                "friend_username": friend_username,
                "share_id": share_id,
                "share_state": state,
                "share_access": access,
                "sync_failed": share.get("sync_failed").and_then(Value::as_bool).unwrap_or(false),
                "os": os,
                "version": version,
                "last_seen": last_seen,
                "note": note,
                "editable": editable,
            }));
        }

        // 在线优先，再按名称排序：每次刷新顺序稳定。
        members.sort_by(|a, b| {
            let oa = a.get("online").and_then(Value::as_bool).unwrap_or(false);
            let ob = b.get("online").and_then(Value::as_bool).unwrap_or(false);
            ob.cmp(&oa).then_with(|| {
                a.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .cmp(b.get("name").and_then(Value::as_str).unwrap_or(""))
            })
        });
    }

    if let Some(obj) = v.as_object_mut() {
        obj.insert("room_id".into(), json!(id));
        obj.insert("can_manage".into(), json!(can_manage));
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
struct ClientRoomRenameReq {
    display_name: String,
}

/// 重命名房间。只允许改展示名：组网模式、网段与密钥保持中心原值，
/// 官方 PATCH 需要的完整 settings 由中心从库里原样拼回。
async fn client_room_rename(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
    Json(req): Json<ClientRoomRenameReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let machine_id = q
        .get("machine_id")
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
        .unwrap_or("");
    if !machine_id.is_empty() {
        validate_machine_id(machine_id)?;
    }
    let display_name = normalized_room_display_name(&req.display_name)?;
    // 管理员在客户端里同样只能管理自己创建的房间。
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;

    let online = online_devices(&st).await;
    let current = st
        .central
        .get_network(Some(s.user_id), &id, &online)
        .await
        .map_err(ApiError::from)?;
    let mut payload = room_rename_payload(&current, &display_name);
    apply_room_group_peers(&st, s.user_id, &id, &mut payload).await?;
    let payload = payload;
    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    st.web
        .update_network(&auth, &id, &payload)
        .await
        .map_err(upstream_room_error)?;
    refresh_room_after_member_change(&st, s.user_id, &id).await;

    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.rename",
            Some(&id),
            Some(&display_name),
            "ok",
        )
        .await;

    let mut room = st
        .central
        .client_room(s.user_id, &id, machine_id, &online)
        .await
        .map_err(ApiError::from)?;
    st.social
        .decorate_room_member_counts(s.user_id, &id, &mut room, &online, false)
        .await
        .map_err(ApiError::from)?;
    st.server_groups
        .attach_client_room_group(&mut room, s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?;
    publish_room_changed(&st, owner, &id, &[s.user_id]).await;
    Ok(Json(json!({"room": room})))
}

/// 轮换房间网络密钥：房主专属。
///
/// 新密钥只在发往官方控制面的 PATCH 里出现，不返回客户端、不写审计。
/// 轮换后重新下发所有 `connect` 好友共享；返回同步失败数量，界面据此提示
/// 「部分设备下次同步重试」。已有成员的内核需要重连一次才会用上新密钥。
async fn client_rotate_room_secret(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    st.central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;

    let online = online_devices(&st).await;
    let current = st
        .central
        .get_network(Some(s.user_id), &id, &online)
        .await
        .map_err(ApiError::from)?;
    let secret = room_secret();
    let mut payload = room_rotate_payload(&current, &secret);
    apply_room_group_peers(&st, s.user_id, &id, &mut payload).await?;
    let payload = payload;
    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    st.web
        .update_network(&auth, &id, &payload)
        .await
        .map_err(upstream_room_error)?;
    refresh_room_after_member_change(&st, s.user_id, &id).await;

    // 好友共享重新下发：只读共享没有配置，network_share_targets 已过滤。
    let targets = st
        .social
        .network_share_targets(&id)
        .await
        .map_err(ApiError::from)?;
    let share_total = targets.len();
    let failures = st.social.sync(&st.web, &targets).await;
    let share_errors = failures.len();
    for e in failures {
        tracing::warn!("轮换密钥后同步共享失败：{e}");
    }
    let shared_friends: Vec<i64> = targets.iter().map(|t| t.friend_user_id).collect();
    publish_room_changed(&st, s.user_id, &id, &shared_friends).await;

    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.rotate_secret",
            Some(&id),
            Some(&format!(
                "shares:{share_total} failures:{share_errors}"
            )),
            "ok",
        )
        .await;

    let member_count = current
        .get("member_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Ok(Json(json!({
        "ok": true,
        "reconnect_required": member_count > 0,
        "shares_synced": share_total.saturating_sub(share_errors),
        "share_errors": share_errors,
    })))
}

/// 删除房间：房主专属。好友共享一并撤销并同步到对方设备，避免留下失效实例。
async fn client_room_delete(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    st.central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;

    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    st.web
        .delete_network(&auth, &id)
        .await
        .map_err(upstream_room_error)?;
    let _ = st.social.delete_room_member_notes(s.user_id, &id).await;
    if let Err(e) = st.server_groups.unbind_room(s.user_id, &id).await {
        tracing::warn!("删除房间后解除服务器组绑定失败：{e}");
    }
    if let Err(e) = st
        .relay_store
        .delete_policy(&RoomKey {
            user_id: s.user_id,
            network_id: id.clone(),
        })
        .await
    {
        tracing::warn!("删除房间后清理受管策略失败：{e}");
    }

    let audience = st
        .social
        .room_participant_user_ids(s.user_id, &id)
        .await
        .unwrap_or_default();
    // 房间删除后清掉所有好友共享实例，避免好友设备上留下已删除房间。
    if let Ok(targets) = st.social.revoke_network(&id).await {
        let friends: Vec<i64> = targets.iter().map(|t| t.friend_user_id).collect();
        for e in st.social.sync(&st.web, &targets).await {
            tracing::warn!(network_id = %id, "删除房间后清理好友共享失败：{e}");
        }
        st.events.publish_many(&friends, EventKind::Notifications);
    }
    let mut room_audience = audience;
    room_audience.push(s.user_id);
    room_audience.sort_unstable();
    room_audience.dedup();
    st.events.publish_many(&room_audience, EventKind::Rooms);
    st.events.publish(s.user_id, EventKind::Friends);
    st.audit
        .log(s.user_id, &s.username, "network.delete", Some(&id), None, "ok")
        .await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientRoomMemberUpdateReq {
    #[serde(default)]
    virtual_ipv4: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

/// 房主更新房间内单个成员的备注或固定虚拟 IP。
async fn client_room_member_update(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, member)): axum::extract::Path<(String, String)>,
    Json(req): Json<ClientRoomMemberUpdateReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let member_ref = parse_room_member_ref(&member)?;
    if req.virtual_ipv4.is_none() && req.note.is_none() {
        return Err(ApiError::bad_request("请至少修改一项成员信息"));
    }
    let note = match req.note.as_deref() {
        Some(raw) => Some(normalize_member_note(raw)?),
        None => None,
    };
    let raw_ip = match req.virtual_ipv4.as_deref() {
        Some(raw) if raw.trim().is_empty() => Some(None),
        Some(raw) => Some(Some(raw.trim().to_string())),
        None => None,
    };

    let member_guard = st
        .users
        .lock_room_members(owner, &id)
        .await
        .map_err(shared_lock_error)?;
    let mut sync_errors = 0usize;
    let mut ip_audit: Option<&'static str> = None;
    let mut share_friend: Option<i64> = None;
    let mut refresh_room = false;

    match &member_ref {
        RoomMemberRef::Device(device) => {
            if !st
                .central
                .is_room_member(owner, &id, device)
                .await
                .map_err(ApiError::from)?
            {
                return Err(ApiError::not_found("房间成员不存在"));
            }
            let validated = match &raw_ip {
                Some(Some(ip)) => Some(
                    resolve_member_fixed_ip(&st, owner, &id, Some(device), None, ip).await?,
                ),
                Some(None) => Some(String::new()),
                None => None,
            };
            if let Some(value) = validated {
                member_guard.verify().await.map_err(shared_lock_error)?;
                let auth = crate::easytier::SessionAuth {
                    cookie: s.cookie.clone(),
                };
                let payload = json!({ "virtual_ipv4": value });
                st.web
                    .update_member(&auth, &id, device, &payload)
                    .await
                    .map_err(upstream_room_error)?;
                ip_audit = Some(if value.is_empty() {
                    "member.ip.auto"
                } else {
                    "member.ip.fixed"
                });
                refresh_room = true;
            }
            if let Some(note_opt) = &note {
                member_guard.verify().await.map_err(shared_lock_error)?;
                st.social
                    .set_room_member_note(
                        owner,
                        &id,
                        &member_ref.note_key(),
                        note_opt.as_deref(),
                        s.user_id,
                    )
                    .await
                    .map_err(ApiError::from)?;
            }
        }
        RoomMemberRef::Share(share_id) => {
            let share = st
                .social
                .share_member(owner, &id, share_id)
                .await
                .map_err(ApiError::from)?
                .ok_or_else(|| ApiError::not_found("房间成员不存在"))?;
            if share.state == "requested" {
                return Err(ApiError::conflict("待确认的申请不能编辑"));
            }
            if share.state != "pending" && share.state != "active" {
                return Err(ApiError::not_found("房间成员不存在"));
            }
            if share.access != "connect" {
                return Err(ApiError::bad_request("只读共享不参与地址分配"));
            }
            let fixed: Option<Option<String>> = match &raw_ip {
                Some(Some(ip)) => Some(Some(
                    resolve_member_fixed_ip(&st, owner, &id, None, Some(share_id), ip).await?,
                )),
                Some(None) => Some(None),
                None => None,
            };
            if let Some(fixed) = fixed {
                member_guard.verify().await.map_err(shared_lock_error)?;
                let updated = st
                    .social
                    .set_share_address(owner, &id, share_id, fixed.as_deref())
                    .await
                    .map_err(ApiError::from)?;
                ip_audit = Some(if fixed.is_some() {
                    "member.ip.fixed"
                } else {
                    "member.ip.auto"
                });
                share_friend = Some(updated.friend_user_id);
                if let Some(machine_id) = updated.machine_id {
                    let targets = vec![crate::social::ShareTarget {
                        friend_user_id: updated.friend_user_id,
                        machine_id,
                        share_id: share_id.clone(),
                    }];
                    sync_errors = st.social.sync(&st.web, &targets).await.len();
                }
            }
            if let Some(note_opt) = &note {
                member_guard.verify().await.map_err(shared_lock_error)?;
                st.social
                    .set_room_member_note(
                        owner,
                        &id,
                        &member_ref.note_key(),
                        note_opt.as_deref(),
                        s.user_id,
                    )
                    .await
                    .map_err(ApiError::from)?;
            }
        }
    }
    drop(member_guard);

    if refresh_room {
        refresh_room_after_member_change(&st, owner, &id).await;
    }
    let extra: Vec<i64> = share_friend.into_iter().collect();
    publish_room_changed(&st, owner, &id, &extra).await;
    if let Some(detail) = ip_audit {
        st.audit
            .log(
                s.user_id,
                &s.username,
                "network.member.ip.update",
                Some(&id),
                Some(detail),
                "ok",
            )
            .await;
    }
    if let Some(note_opt) = &note {
        st.audit
            .log(
                s.user_id,
                &s.username,
                "network.member.note.update",
                Some(&id),
                Some(if note_opt.is_some() {
                    "member.note.set"
                } else {
                    "member.note.clear"
                }),
                "ok",
            )
            .await;
    }
    Ok(Json(json!({"ok": true, "sync_errors": sync_errors})))
}

/// 把成员移出房间。成员用列表里的 `key`（`device:<id>`）标识，
/// 共享成员仍走「撤销共享」，两条路径分开，避免误伤好友的其它设备。
async fn client_room_member_remove(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, member)): axum::extract::Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let device = member_device_id(&member)?;
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;

    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    st.web
        .remove_member(&auth, &id, &device)
        .await
        .map_err(upstream_room_error)?;
    let _ = st
        .social
        .delete_room_member_note(s.user_id, &id, &device_note_key(&device))
        .await;
    refresh_room_after_member_change(&st, owner, &id).await;
    publish_room_changed(&st, owner, &id, &[]).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.member.remove",
            Some(&id),
            Some("member.remove"),
            "ok",
        )
        .await;
    Ok(Json(json!({"ok": true})))
}

/// 轮换密钥的 PATCH：保留展示名与全部组网设置，只替换密钥。
///
/// 与改名共用同一份 payload 构造，避免轮换时把 `peer_urls` / 网段 /
/// `secure_mode` 之类的字段漏掉。密钥只出现在发往中心的请求里，不进响应与审计。
fn room_rotate_payload(current: &Value, secret: &str) -> Value {
    let display_name = current
        .get("display_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut payload = room_rename_payload(current, display_name);
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("network_secret".into(), json!(secret));
    }
    payload
}

/// 官方 PATCH 需要完整 settings：保留库里除展示名以外的组网字段，
/// 但 `secure_mode` 始终统一为标准加密，不能沿用历史 Noise 配置。
/// `network_secret: null` 表示沿用原密钥，明文永不下发客户端。
fn room_rename_payload(current: &Value, display_name: &str) -> Value {
    json!({
        "settings": {
            "display_name": display_name,
            "network_name": current.get("network_name").cloned().unwrap_or(Value::Null),
            "networking_method": current
                .get("networking_method")
                .cloned()
                .unwrap_or(Value::Null),
            "peer_urls": current.get("peer_urls").cloned().unwrap_or_else(|| json!([])),
            "virtual_cidr": current.get("virtual_cidr").cloned().unwrap_or(Value::Null),
            "secure_mode": ROOM_STANDARD_SECURE_MODE,
        },
        "network_secret": Value::Null,
    })
}

/// 创建房间必须选择一个服务器组；节点只能通过组内当前全部已启用节点参与组网。
fn required_server_group_id(raw: Option<&str>) -> Result<String, ApiError> {
    raw.map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| ApiError::bad_request("创建房间必须选择一个可用的服务器组"))
}

async fn room_peers_for_server_group(
    st: &AppState,
    server_group_id: &str,
) -> Result<(String, Vec<String>), ApiError> {
    let urls = st
        .server_groups
        .group_peer_urls(server_group_id)
        .await
        .map_err(ApiError::from)?;
    Ok(("Manual".to_string(), urls))
}

async fn ensure_managed_room_entry(
    st: &AppState,
    user_id: i64,
    network_id: &str,
) -> Result<(), ApiError> {
    let peers = st
        .server_groups
        .room_group_peer_urls(user_id, network_id)
        .await
        .map_err(ApiError::from)?;
    match peers {
        Some(urls) if !urls.is_empty() => Ok(()),
        _ => Err(ApiError::conflict("受管网关入口尚未就绪，请稍后重试")),
    }
}

/// 改名/轮换密钥等 PATCH 前，把绑定房间的 `peer_urls` 对齐为服务器组当前
/// 全部已启用节点，确保下一次配置同步使用最新成员。
async fn apply_room_group_peers(
    st: &AppState,
    user_id: i64,
    network_id: &str,
    payload: &mut Value,
) -> Result<(), ApiError> {
    let Some(urls) = st
        .server_groups
        .room_group_peer_urls(user_id, network_id)
        .await
        .map_err(ApiError::from)?
    else {
        return Ok(());
    };
    if let Some(settings) = payload.get_mut("settings").and_then(Value::as_object_mut) {
        settings.insert("networking_method".into(), json!("Manual"));
        settings.insert("peer_urls".into(), json!(urls));
    }
    Ok(())
}

/// 官方房间接口的状态码映射：让客户端能区分「没权限 / 不存在 / 参数不对」。
fn upstream_room_error(e: crate::easytier::WebError) -> ApiError {
    use crate::easytier::WebError;
    match &e {
        // 官方会话失效与「没有权限」要分开：前者让客户端退回登录页。
        WebError::Status { status: 401, .. } => {
            ApiError::unauthorized("中心会话已失效，请重新登录")
        }
        WebError::Status { status: 403, .. } => {
            ApiError::forbidden("没有权限执行这个房间操作")
        }
        WebError::Status { status: 404, .. } => ApiError::not_found("房间或成员不存在"),
        WebError::Status { status: 400, .. } => ApiError::bad_request("中心拒绝了这次房间操作"),
        _ => ApiError::from(e),
    }
}

#[derive(Deserialize)]
struct ClientRoomCreateReq {
    machine_id: String,
    display_name: String,
    #[serde(default)]
    server_group_id: Option<String>,
}

/// 创建房间：网络模式、对等入口与密钥全部由中心决定，创建者自动加入。
async fn client_room_create(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ClientRoomCreateReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let machine_id = validate_machine_id(&req.machine_id)?;
    let display_name = normalized_room_display_name(&req.display_name)?;
    let server_group_id = required_server_group_id(req.server_group_id.as_deref())?;
    let room_create_guard = st
        .users
        .lock_room_create(s.user_id)
        .await
        .map_err(shared_lock_error)?;
    ensure_room_quota(&st, s.user_id).await?;
    ensure_room_server_group_allowed(&st, s.user_id, &server_group_id).await?;
    let enforce_relay =
        room_creation_requires_relay(&st, s.user_id, &server_group_id).await?;
    let (networking_method, peer_urls) = if enforce_relay {
        ("Standalone".to_string(), Vec::new())
    } else {
        room_peers_for_server_group(&st, &server_group_id).await?
    };

    // 同一用户下给每个房间分配不同的 /24，避免多房间在同机运行时网段冲突。
    let used = st
        .central
        .used_virtual_cidrs(s.user_id)
        .await
        .map_err(ApiError::from)?;
    let payload = json!({
        "settings": {
            "display_name": &display_name,
            "network_name": room_network_name(&display_name),
            "networking_method": networking_method,
            // 入口只用于成员之间建立连接，响应里已由 scrub_networks 移除。
            "peer_urls": peer_urls,
            "virtual_cidr": next_room_cidr(&used),
            "secure_mode": ROOM_STANDARD_SECURE_MODE,
        },
        // 网络密钥由中心生成，随配置下发给成员内核；客户端展示层拿不到。
        "network_secret": room_secret(),
    });
    room_create_guard
        .verify()
        .await
        .map_err(shared_lock_error)?;
    let v = with_user(&st, &s, move |web, auth| {
        let payload = payload.clone();
        Box::pin(async move { web.create_network(&auth, &payload).await })
    })
    .await?;
    let network_id = v
        .get("network_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::internal("中心未返回房间标识"))?
        .to_string();
    if let Err(e) = st
        .server_groups
        .bind_room(s.user_id, &network_id, &server_group_id)
        .await
    {
        rollback_created_room(&st, &s, s.user_id, &network_id).await;
        return Err(ApiError::from(e));
    }
    if enforce_relay {
        let changed = match reconcile_user_relay_policy(&st, s.user_id).await {
            Ok(changed) => changed,
            Err(e) => {
                rollback_created_room(&st, &s, s.user_id, &network_id).await;
                return Err(e);
            }
        };
        if let Err(e) = ensure_managed_room_entry(&st, s.user_id, &network_id).await {
            rollback_created_room(&st, &s, s.user_id, &network_id).await;
            return Err(e);
        }
        if !changed.is_empty() {
            sync_changed_room_configs(&st, &changed).await;
        }
    }

    // 创建者本人自动加入。失败不吞掉房间：列表里仍会显示「未加入」，
    // 用户可以重试，而不是得到一个「创建失败」但其实已经存在的房间。
    //
    // 设备只有在内核连接过中心后才会登记；刚注册还没连接过的客户端此时
    // 无法成为成员，跳过自动加入并交给界面提示。
    let member_guard = st
        .users
        .lock_room_members(s.user_id, &network_id)
        .await
        .map_err(shared_lock_error)?;
    let registered = st
        .central
        .device_exists(s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?;
    if registered {
        match member_guard.verify().await {
            Ok(()) => {
                ensure_room_member_capacity(&st, s.user_id, &network_id, 1).await?;
                let join_id = network_id.clone();
                let join_machine = machine_id.clone();
                let joined = with_user(&st, &s, move |web, auth| {
                    let id = join_id.clone();
                    let payload = json!({"device_ids": [join_machine]});
                    Box::pin(async move { web.add_members(&auth, &id, &payload).await })
                })
                .await;
                match joined {
                    Ok(_) => {
                        if let Err(e) =
                            ensure_member_hostname(&st, &s, &network_id, &machine_id).await
                        {
                            tracing::warn!(network_id = %network_id, "组网名称同步失败（不影响加入）：{e}");
                        }
                    }
                    Err(e) => {
                        tracing::warn!(network_id = %network_id, "房间已创建，但自动加入成员失败：{e}");
                    }
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, "成员容量租约失效，跳过创建者自动加入");
            }
        }
    } else {
        tracing::info!(network_id = %network_id, "设备尚未注册，跳过自动加入");
    }
    refresh_room_after_member_change(&st, s.user_id, &network_id).await;

    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.create",
            Some(&network_id),
            Some(&display_name),
            "ok",
        )
        .await;
    let online = online_devices(&st).await;
    let mut room = st
        .central
        .client_room(s.user_id, &network_id, &machine_id, &online)
        .await
        .map_err(ApiError::from)?;
    st.social
        .decorate_room_member_counts(s.user_id, &network_id, &mut room, &online, false)
        .await
        .map_err(ApiError::from)?;
    st.server_groups
        .attach_client_room_group(&mut room, s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?;
    publish_room_changed(&st, s.user_id, &network_id, &[]).await;
    Ok(Json(json!({"room": room})))
}

/// 加入房间：把本机 machine_id 写成成员，内核会从配置服务收到该网络。
async fn client_room_join(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<ClientRoomMemberReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let machine_id = validate_machine_id(&req.machine_id)?;
    // 好友共享给我的房间：加入是自动的，手动加入直接拒绝。
    if let Some((state, access)) = st
        .social
        .shared_room_state(s.user_id, &id, &machine_id)
        .await
        .map_err(ApiError::from)?
    {
        if state == "requested" {
            return Err(ApiError::conflict(
                "加入申请还在等待房主确认，通过后会自动下发配置",
            ));
        }
        if access == "view" {
            return Err(ApiError::conflict(
                "这是只读共享，不能加入组网；需要访问请让房主改为「可加入」",
            ));
        }
        return Err(ApiError::conflict(&format!(
            "共享房间会自动下发（当前状态：{state}），无需手动加入"
        )));
    }
    // 只能操作自己的房间（管理员在客户端里同样只看自己的房间）。
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    if !st
        .central
        .device_exists(s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?
    {
        return Err(ApiError::conflict(
            "设备尚未在中心注册：请先连接中心，设备上线后再加入房间",
        ));
    }

    let member_guard = st
        .users
        .lock_room_members(s.user_id, &id)
        .await
        .map_err(shared_lock_error)?;
    // 已经是成员时直接返回当前视图：重复点击「加入」不应该变成 409。
    let online = online_devices(&st).await;
    let mut room = st
        .central
        .client_room(s.user_id, &id, &machine_id, &online)
        .await
        .map_err(ApiError::from)?;
    if room.get("joined").and_then(Value::as_bool).unwrap_or(false) {
        if let Err(e) = ensure_member_hostname(&st, &s, &id, &machine_id).await {
            tracing::warn!(network_id = %id, "组网名称同步失败（不影响加入）：{e}");
        }
        st.social
            .decorate_room_member_counts(s.user_id, &id, &mut room, &online, false)
            .await
            .map_err(ApiError::from)?;
        st.server_groups
            .attach_client_room_group(&mut room, s.user_id, &machine_id)
            .await
            .map_err(ApiError::from)?;
        return Ok(Json(json!({"room": room})));
    }

    ensure_room_member_capacity(&st, s.user_id, &id, 1).await?;
    member_guard.verify().await.map_err(shared_lock_error)?;
    let join_id = id.clone();
    let join_machine = machine_id.clone();
    with_user(&st, &s, move |web, auth| {
        let id = join_id.clone();
        let payload = json!({"device_ids": [join_machine]});
        Box::pin(async move { web.add_members(&auth, &id, &payload).await })
    })
    .await?;
    refresh_room_after_member_change(&st, s.user_id, &id).await;
    if let Err(e) = ensure_member_hostname(&st, &s, &id, &machine_id).await {
        tracing::warn!(network_id = %id, "组网名称同步失败（不影响加入）：{e}");
    }
    st.audit
        .log(
            s.user_id,
            &s.username,
            "network.member.add",
            Some(&id),
            Some(&format!("self:{machine_id}")),
            "ok",
        )
        .await;
    let online = online_devices(&st).await;
    let mut room = st
        .central
        .client_room(s.user_id, &id, &machine_id, &online)
        .await
        .map_err(ApiError::from)?;
    st.social
        .decorate_room_member_counts(s.user_id, &id, &mut room, &online, false)
        .await
        .map_err(ApiError::from)?;
    st.server_groups
        .attach_client_room_group(&mut room, s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?;
    publish_room_changed(&st, owner, &id, &[s.user_id]).await;
    Ok(Json(json!({"room": room})))
}

#[derive(Deserialize)]
struct ClientRoomMemberReq {
    machine_id: String,
}

#[derive(Deserialize)]
struct ClientSyncHostnameReq {
    machine_id: String,
}

/// 把账号名同步到已加入房间的成员显示名（`hostname_override`）。
///
/// 客户端在拉起组网内核前调用一次，修复升级前加入、或管理员尚未设置显示名
/// 的成员。管理员手工改过的非空显示名不覆盖；单个房间失败不阻断组网。
async fn client_sync_hostname(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ClientSyncHostnameReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let machine_id = validate_machine_id(&req.machine_id)?;
    let online = online_devices(&st).await;
    let rooms = st
        .central
        .client_rooms(s.user_id, &machine_id, &online)
        .await
        .map_err(ApiError::from)?;

    let mut checked = 0u32;
    let mut updated = 0u32;
    let mut failed = 0u32;
    if let Some(list) = rooms.get("rooms").and_then(Value::as_array) {
        for room in list {
            if room.get("shared").and_then(Value::as_bool).unwrap_or(false) {
                continue;
            }
            if !room.get("joined").and_then(Value::as_bool).unwrap_or(false) {
                continue;
            }
            let Some(network_id) = room.get("network_id").and_then(Value::as_str) else {
                continue;
            };
            checked += 1;
            match ensure_member_hostname(&st, &s, network_id, &machine_id).await {
                Ok(true) => updated += 1,
                Ok(false) => {}
                Err(e) => {
                    failed += 1;
                    tracing::warn!(network_id, "组网名称同步失败（继续其它房间）：{e}");
                }
            }
        }
    }

    Ok(Json(json!({
        "hostname": network_hostname(&s.username),
        "checked": checked,
        "updated": updated,
        "failed": failed,
    })))
}

// -- 我的设备 --------------------------------------------------------------

/// 当前账号注册到中心的设备。只返回展示字段，绝不包含接入地址或内部 ID。
async fn client_devices(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let self_id = q
        .get("machine_id")
        .map(|m| m.trim())
        .filter(|m| !m.is_empty());
    if let Some(id) = self_id {
        validate_machine_id(id)?;
    }

    let devices = st
        .central
        .devices(Some(s.user_id))
        .await
        .map_err(ApiError::from)?;
    let sessions = st.web.list_sessions().await.unwrap_or_default();
    let online: std::collections::HashSet<String> = sessions
        .into_iter()
        .filter(|session| session.user_id == s.user_id)
        .map(|session| session.machine_id)
        .collect();

    let mut rooms = st
        .central
        .device_rooms(s.user_id)
        .await
        .map_err(ApiError::from)?;
    for (machine, list) in st
        .social
        .device_shared_rooms(s.user_id)
        .await
        .map_err(ApiError::from)?
    {
        rooms.entry(machine).or_default().extend(list);
    }

    let mut out = Vec::with_capacity(devices.len());
    for device in devices {
        let is_self = self_id == Some(device.machine_id.as_str());
        let config_ready = if is_self {
            st.social
                .has_config_revision(s.user_id, &device.machine_id)
                .await
                .map_err(ApiError::from)?
        } else {
            false
        };
        let online_flag = online.contains(&device.machine_id);
        let name = device
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|alias| !alias.is_empty())
            .map(str::to_string)
            .or_else(|| {
                (!device.hostname.trim().is_empty()).then(|| device.hostname.clone())
            })
            .unwrap_or_else(|| "未命名设备".to_string());
        let mut device_rooms = rooms.remove(&device.machine_id).unwrap_or_default();
        device_rooms.sort_by(|a, b| {
            a.display_name
                .cmp(&b.display_name)
                .then_with(|| a.network_id.cmp(&b.network_id))
        });
        out.push(json!({
            "machine_id": device.machine_id,
            "name": name,
            "alias": device.alias,
            "hostname": device.hostname,
            "os": device.os,
            "version": device.version,
            "online": online_flag,
            "is_self": is_self,
            "config_ready": config_ready,
            "last_seen_time": device.last_seen_time,
            "rooms": device_rooms,
        }));
    }
    out.sort_by(|a, b| {
        b["is_self"]
            .as_bool()
            .unwrap_or(false)
            .cmp(&a["is_self"].as_bool().unwrap_or(false))
            .then_with(|| {
                b["online"]
                    .as_bool()
                    .unwrap_or(false)
                    .cmp(&a["online"].as_bool().unwrap_or(false))
            })
            .then_with(|| {
                a["name"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["name"].as_str().unwrap_or(""))
            })
    });
    Ok(Json(json!({
        "current_machine_id": self_id,
        "devices": out,
    })))
}

#[derive(Deserialize)]
struct ClientDeviceAliasReq {
    #[serde(default)]
    alias: String,
}

/// 重命名设备（官方 `devices.alias`，只影响「我的设备」展示，不改房间内显示名）。
async fn client_device_alias(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(machine_id): axum::extract::Path<String>,
    Json(req): Json<ClientDeviceAliasReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let machine_id = canonical_machine_id(&machine_id)?;
    let alias = req.alias.trim();
    if alias.chars().count() > 64 {
        return Err(ApiError::bad_request("设备名称最多 64 个字符"));
    }
    if alias.chars().any(char::is_control) {
        return Err(ApiError::bad_request("设备名称不能包含控制字符"));
    }

    let device = st
        .central
        .find_device_for_user(s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("设备不存在"))?;
    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    match st.web.set_device_alias(&auth, &machine_id, alias).await {
        Ok(()) => {}
        Err(crate::easytier::WebError::Status {
            status: 401 | 403, ..
        }) => {
            return Err(ApiError::unauthorized("中心会话已过期，请重新登录"));
        }
        Err(crate::easytier::WebError::Status { status: 404, .. }) => {
            return Err(ApiError::not_found("设备不存在"));
        }
        Err(crate::easytier::WebError::Status { status: 400, .. }) => {
            return Err(ApiError::bad_request("设备名称不合法"));
        }
        Err(e) => return Err(ApiError::from(e)),
    }
    st.audit
        .log(
            s.user_id,
            &s.username,
            "device.rename",
            Some(&machine_id),
            Some(&format!("hostname:{} alias:{alias}", device.hostname)),
            "ok",
        )
        .await;
    Ok(Json(json!({
        "ok": true,
        "alias": if alias.is_empty() { Value::Null } else { json!(alias) },
    })))
}

#[derive(Deserialize)]
struct ClientDeviceRemoveReq {
    #[serde(default)]
    block: bool,
    #[serde(default)]
    current_machine_id: Option<String>,
}

/// 官方设备接口错误：401 才清登录态；403/404 统一按「设备不存在」处理，
/// 避免客户端把权限问题误判为会话失效。
fn device_web_error(e: crate::easytier::WebError) -> ApiError {
    match e {
        crate::easytier::WebError::Status { status: 401, .. } => {
            ApiError::unauthorized("中心会话已过期，请重新登录")
        }
        crate::easytier::WebError::Status {
            status: 403 | 404, ..
        } => ApiError::not_found("设备不存在"),
        crate::easytier::WebError::Status { status: 409, .. } => ApiError::conflict(
            "设备正在使用中心下发的组网配置，请先在该设备上断开组网后重试",
        ),
        e => ApiError::from(e),
    }
}

/// 移除（`block=false`）或封禁（`block=true`）当前账号的一台设备。
///
/// 官方删除不会清理成员关系与共享记录，这里在删除成功后补做清理：
/// 退出官方房间、撤回好友共享/邀请申请、吊销该设备的控制面会话。
async fn client_device_remove(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(machine_id): axum::extract::Path<String>,
    Json(req): Json<ClientDeviceRemoveReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let machine_id = canonical_machine_id(&machine_id)?;
    let current = match req.current_machine_id.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => Some(canonical_machine_id(raw)?),
        _ => s.machine_id.clone(),
    };
    if current.as_deref() == Some(machine_id.as_str()) {
        return Err(ApiError::bad_request("不能移除或封禁当前正在使用的设备"));
    }
    let device = st
        .central
        .find_device_for_user(s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("设备不存在"))?;
    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    let previous_block_marker = if req.block {
        Some(
            st.device_access
                .begin_permanent_block(s.user_id, &machine_id)
                .await
                .map_err(|error| {
                    tracing::error!("记录永久封禁意图失败：{error}");
                    ApiError::internal("保存设备封禁状态失败，请稍后重试")
                })?,
        )
    } else {
        None
    };
    if let Err(error) = st.web.delete_machine(&auth, &machine_id, req.block).await {
        if let Some(previous) = previous_block_marker {
            if let Err(restore_error) = st
                .device_access
                .restore_block_marker(s.user_id, &machine_id, previous)
                .await
            {
                tracing::error!("恢复封禁辅助状态失败：{restore_error}");
            }
        }
        return Err(device_web_error(error));
    }

    // 删除成功后再清成员关系：官方删除设备不会动 network_members。
    let mut room_errors = 0usize;
    let mut owned_rooms: Vec<String> = Vec::new();
    match st.central.device_rooms(s.user_id).await {
        Ok(rooms) => {
            if let Some(list) = rooms.get(&machine_id) {
                for room in list {
                    owned_rooms.push(room.network_id.clone());
                    if let Err(e) = st
                        .web
                        .remove_member(&auth, &room.network_id, &machine_id)
                        .await
                    {
                        room_errors += 1;
                        tracing::warn!(network_id = %room.network_id, "移除设备后清理房间成员失败：{e}");
                    }
                }
            }
        }
        Err(e) => {
            room_errors += 1;
            tracing::warn!("移除设备后读取房间成员失败：{e}");
        }
    }
    let shared_room_owners = st
        .social
        .device_shared_room_owners(s.user_id, &machine_id)
        .await
        .unwrap_or_default();
    let mut share_errors = 0usize;
    match st.social.leave_device_shares(s.user_id, &machine_id).await {
        Ok(targets) if !targets.is_empty() => {
            share_errors = st.social.sync(&st.web, &targets).await.len();
        }
        Ok(_) => {}
        Err(e) => {
            share_errors += 1;
            tracing::warn!("移除设备后清理共享失败：{e}");
        }
    }
    let revoked = match st
        .sessions
        .revoke_device(s.user_id, Some(&machine_id))
        .await
    {
        Ok(ids) => {
            for sid in &ids {
                st.events.disconnect_session(s.user_id, sid, "revoked");
            }
            ids.len()
        }
        Err(e) => {
            tracing::warn!("移除设备后下线会话失败：{e}");
            0
        }
    };
    let mut affected_rooms: Vec<(i64, String)> = owned_rooms
        .into_iter()
        .map(|network_id| (s.user_id, network_id))
        .collect();
    affected_rooms.extend(shared_room_owners);
    affected_rooms.sort_unstable();
    affected_rooms.dedup();
    for (owner_user_id, network_id) in &affected_rooms {
        let extra: &[i64] = if *owner_user_id == s.user_id {
            &[]
        } else {
            &[s.user_id]
        };
        publish_room_changed(&st, *owner_user_id, network_id, extra).await;
    }
    st.events.publish(s.user_id, EventKind::Friends);
    st.audit
        .log(
            s.user_id,
            &s.username,
            if req.block { "device.block" } else { "device.remove" },
            Some(&device.hostname),
            Some(&format!(
                "revoked_sessions:{revoked} room_errors:{room_errors} share_errors:{share_errors}"
            )),
            "ok",
        )
        .await;
    Ok(Json(json!({ "ok": true })))
}

/// 当前账号在官方控制面的封禁设备列表；不返回 machine_id 以外的内部字段。
async fn client_blocked_devices(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    let blocked = st
        .web
        .list_blocked_devices(&auth)
        .await
        .map_err(device_web_error)?;
    let forced_offline: std::collections::HashSet<String> = st
        .device_access
        .forced_offline_for_user(s.user_id)
        .await
        .map_err(|error| {
            tracing::error!("读取临时强制下线集合失败：{error}");
            ApiError::internal("读取封禁设备失败，请稍后重试")
        })?
        .into_iter()
        .map(|machine_id| machine_id.to_ascii_lowercase())
        .collect();
    let list: Vec<Value> = blocked
        .into_iter()
        .filter(|d| !forced_offline.contains(&d.id.to_ascii_lowercase()))
        .map(|d| {
            json!({
                "key": d.id,
                "hostname": d.hostname,
                "blocked_time": d.blocked_time,
                "attempt_count": d.attempt_count,
                "last_attempt_time": d.last_attempt_time,
            })
        })
        .collect();
    Ok(Json(json!({ "blocked": list })))
}

/// 解除封禁。官方不需要设备当前存在，但必须先确认它确实在封禁列表里。
async fn client_device_unblock(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(machine_id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let machine_id = canonical_machine_id(&machine_id)?;
    let auth = crate::easytier::SessionAuth {
        cookie: s.cookie.clone(),
    };
    let blocked = st
        .web
        .list_blocked_devices(&auth)
        .await
        .map_err(device_web_error)?;
    let Some(entry) = blocked
        .into_iter()
        .find(|d| d.id.eq_ignore_ascii_case(&machine_id))
    else {
        return Err(ApiError::not_found("该设备不在封禁列表中"));
    };
    st.web
        .unblock_device(&auth, &machine_id)
        .await
        .map_err(device_web_error)?;
    st.device_access
        .clear_marker(s.user_id, &machine_id)
        .await
        .map_err(|error| {
            tracing::error!("清除设备封禁辅助状态失败：{error}");
            ApiError::internal("解除设备封禁后清理状态失败，请重试")
        })?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "device.unblock",
            Some(&entry.hostname),
            None,
            "ok",
        )
        .await;
    Ok(Json(json!({ "ok": true })))
}

// -- 账号安全 ---------------------------------------------------------------

/// 当前账号的登录会话与登录历史。
///
/// 只返回标签、时间与当前标记：**不返回 Bearer 令牌、cookie、machine_id**。
/// 标签来自设备别名/主机名；设备已被删除或老客户端没上报 machine_id 时显示「未知设备」。
async fn client_security(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;

    let mut names: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if let Ok(devices) = st.central.devices(Some(s.user_id)).await {
        for d in devices {
            let label = d
                .alias
                .as_deref()
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(str::to_string)
                .or_else(|| (!d.hostname.trim().is_empty()).then(|| d.hostname.clone()))
                .unwrap_or_else(|| "未知设备".to_string());
            names.insert(d.machine_id, label);
        }
    }

    let stored = st
        .sessions
        .list_for_user(s.user_id)
        .await
        .map_err(|e| {
            tracing::error!("读取登录会话失败：{e}");
            ApiError::internal("读取登录设备失败，请稍后重试")
        })?;
    let mut sessions: Vec<Value> = stored
        .iter()
        .map(|item| {
            let label = item
                .machine_id
                .as_deref()
                .and_then(|m| names.get(m).cloned())
                .unwrap_or_else(|| "未知设备".to_string());
            json!({
                "id": item.id,
                "label": label,
                "current": item.id == s.id,
                "created_at": item.created_at,
                "last_seen": item.last_seen,
            })
        })
        .collect();
    sessions.sort_by(|a, b| {
        b["current"]
            .as_bool()
            .unwrap_or(false)
            .cmp(&a["current"].as_bool().unwrap_or(false))
            .then_with(|| {
                b["last_seen"]
                    .as_i64()
                    .unwrap_or(0)
                    .cmp(&a["last_seen"].as_i64().unwrap_or(0))
            })
    });

    // 最近 20 条登录/注册记录（含失败），给「登录历史」用。
    let logins = st
        .audit
        .logins_for_actor(s.user_id, 20)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;

    Ok(Json(json!({ "sessions": sessions, "logins": logins })))
}

#[derive(Deserialize)]
struct ClientPasswordChangeReq {
    current_password: String,
    new_password: String,
}

/// 修改密码。当前密码错误是 400 而不是 401：401 会让客户端退回登录页。
async fn client_password_change(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ClientPasswordChangeReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    st.users
        .change_password(s.user_id, &req.current_password, &req.new_password)
        .await
        .map_err(password_error)?;

    let sessions = st
        .sessions
        .list_for_user(s.user_id)
        .await
        .map_err(|_| ApiError::internal("读取活动会话失败，请稍后重试"))?;
    // 改密码后其他设备上的会话立即失效；当前会话保留，避免用户还必须重新登录。
    let revoked_session_ids: Vec<String> = sessions
        .iter()
        .filter(|item| item.id != s.id)
        .map(|item| item.id.clone())
        .collect();
    let disconnected_ids =
        machine_ids_for_revoked(&sessions, &revoked_session_ids, s.machine_id.as_deref());
    let forced_offline = enforce_devices_offline(&st, s.user_id, &disconnected_ids).await?;
    let revoked = match st.sessions.revoke_except(s.user_id, &s.id).await {
        Ok(ids) => {
            for sid in &ids {
                st.events.disconnect_session(s.user_id, sid, "revoked");
            }
            ids.len()
        }
        Err(e) => {
            tracing::error!("下线其他会话失败：{e}");
            return Err(ApiError::internal("修改密码后下线其他会话失败，请重试"));
        }
    };
    let disconnected = disconnect_devices_best_effort(&st, s.user_id, &disconnected_ids).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "auth.password",
            None,
            Some(&format!(
                "revoked_sessions={revoked} forced_offline:{forced_offline} disconnected:{disconnected}"
            )),
            "ok",
        )
        .await;
    Ok(Json(
        json!({
            "ok": true,
            "revoked": revoked,
            "forced_offline": forced_offline,
            "disconnected": disconnected
        }),
    ))
}

fn password_error(e: crate::users::UserError) -> ApiError {
    use crate::users::UserError;
    match e {
        UserError::BadCredentials => ApiError::bad_request("当前密码不正确"),
        UserError::InvalidPassword => ApiError::bad_request("新密码长度必须为 6..=128 位"),
        UserError::PasswordUnchanged => ApiError::bad_request("新密码不能与当前密码相同"),
        UserError::Exists | UserError::InvalidName => ApiError::bad_request(&e.to_string()),
        UserError::InvalidRoomLimit => ApiError::bad_request(&e.to_string()),
        UserError::NotFound => ApiError::not_found("用户不存在"),
        UserError::Db(_) => ApiError::internal("修改密码失败"),
    }
}

/// 下线指定的其他会话。不能下线当前会话（那等同于退出登录）。
async fn client_revoke_session(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validated_session_id(&id)?;
    if id == s.id {
        return Err(ApiError::bad_request("不能下线当前设备，请直接退出登录"));
    }
    let sessions = st
        .sessions
        .list_for_user(s.user_id)
        .await
        .map_err(|e| ApiError::internal(&e.to_string()))?;
    let target_session = sessions
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or_else(|| ApiError::not_found("会话不存在或已下线"))?;
    let same_machine_remains = target_session.machine_id.as_deref().is_some_and(|machine_id| {
        sessions
            .iter()
            .any(|item| item.id != id && item.machine_id.as_deref() == Some(machine_id))
    });
    let force_machine_ids = if same_machine_remains {
        Vec::new()
    } else {
        target_session.machine_id.clone().into_iter().collect()
    };
    let forced_offline = enforce_devices_offline(&st, s.user_id, &force_machine_ids).await?;
    let removed = st
        .sessions
        .remove_by_id(s.user_id, id)
        .await
        .map_err(|e| {
            tracing::error!("下线登录会话失败：{e}");
            ApiError::internal("下线设备失败，请稍后重试")
        })?;
    if !removed {
        return Err(ApiError::not_found("会话不存在或已下线"));
    }
    st.events.disconnect_session(s.user_id, id, "revoked");
    let disconnected = disconnect_devices_best_effort(&st, s.user_id, &force_machine_ids).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "auth.session.revoke",
            Some(id),
            Some(&format!(
                "forced_offline:{forced_offline} disconnected:{disconnected}"
            )),
            "ok",
        )
        .await;
    Ok(Json(json!({
        "ok": true,
        "forced_offline": forced_offline,
        "disconnected": disconnected
    })))
}

/// 下线当前账号以外的全部会话。
async fn client_revoke_other_sessions(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let sessions = st.sessions.list_for_user(s.user_id).await.unwrap_or_default();
    let revoked_session_ids: Vec<String> = sessions
        .iter()
        .filter(|item| item.id != s.id)
        .map(|item| item.id.clone())
        .collect();
    let machine_ids =
        machine_ids_for_revoked(&sessions, &revoked_session_ids, s.machine_id.as_deref());
    let forced_offline = enforce_devices_offline(&st, s.user_id, &machine_ids).await?;
    let revoked = match st.sessions.revoke_except(s.user_id, &s.id).await {
        Ok(ids) => {
            for sid in &ids {
                st.events.disconnect_session(s.user_id, sid, "revoked");
            }
            ids.len()
        }
        Err(e) => {
            tracing::error!("下线其他会话失败：{e}");
            return Err(ApiError::internal("下线其他会话失败，请稍后重试"));
        }
    };
    let disconnected = disconnect_devices_best_effort(&st, s.user_id, &machine_ids).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "auth.session.revoke_others",
            None,
            Some(&format!(
                "revoked={revoked} forced_offline:{forced_offline} disconnected:{disconnected}"
            )),
            "ok",
        )
        .await;
    Ok(Json(
        json!({
            "ok": true,
            "revoked": revoked,
            "forced_offline": forced_offline,
            "disconnected": disconnected
        }),
    ))
}

// -- 服务快捷入口 ----------------------------------------------------------
//
// 服务只是「怎么访问某个虚拟网地址」的书签，不代理流量、不改内核配置。
// 书签属于登录账号，并且只能绑定本人创建的房间；响应不含服务器地址、
// 密钥、machine_id 或房间内部标识以外的任何运行信息。

#[derive(Deserialize)]
struct ClientServiceReq {
    network_id: String,
    name: String,
    kind: String,
    host: String,
    #[serde(default)]
    port: i64,
    #[serde(default)]
    username: String,
    #[serde(default)]
    note: String,
}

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

fn validated_service_input(
    req: ClientServiceReq,
) -> Result<crate::social::ServiceInput, ApiError> {
    let network_id = validate_room_id(&req.network_id)?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad_request("服务名不能为空"));
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request("服务名需为 1..=64 个可见字符"));
    }
    let kind = req.kind.trim().to_ascii_lowercase();
    if !matches!(
        kind.as_str(),
        "http" | "https" | "rdp" | "ssh" | "smb" | "custom"
    ) {
        return Err(ApiError::bad_request("服务类型不正确"));
    }
    let host = req.host.trim().to_string();
    if !valid_service_host(&host) {
        return Err(ApiError::bad_request("地址格式不正确（只支持主机名或 IPv4）"));
    }
    if req.port < 0 || req.port > 65535 {
        return Err(ApiError::bad_request("端口需在 0 到 65535 之间"));
    }
    let port = req.port as u16;
    if kind != "custom" && port == 0 {
        return Err(ApiError::bad_request("端口需在 1 到 65535 之间"));
    }
    let username = req.username.trim().to_string();
    if username.chars().count() > 64
        || (!username.is_empty()
            && !username
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
    {
        return Err(ApiError::bad_request(
            "用户名需为字母、数字或 . _ -，最多 64 个字符",
        ));
    }
    let note = req.note.trim().to_string();
    if note.chars().count() > 200 || note.chars().any(char::is_control) {
        return Err(ApiError::bad_request("备注最多 200 个字符"));
    }
    Ok(crate::social::ServiceInput {
        network_id,
        name,
        kind,
        host,
        port,
        username,
        note,
    })
}

/// 服务 id 与官方/客户端其他 UUID 一样先规范化，避免拼进 URL。
fn canonical_service_id(raw: &str) -> Result<String, ApiError> {
    uuid::Uuid::parse_str(raw.trim())
        .map(|id| id.to_string())
        .map_err(|_| ApiError::bad_request("服务标识格式不正确"))
}

async fn client_services(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let services = st
        .social
        .list_services(s.user_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({"services": services})))
}

async fn client_service_create(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ClientServiceReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let input = validated_service_input(req)?;
    st.central
        .network_owner(Some(s.user_id), &input.network_id)
        .await
        .map_err(ApiError::from)?;
    let service = st
        .social
        .create_service(s.user_id, &input)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({"service": service})))
}

async fn client_service_update(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<ClientServiceReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = canonical_service_id(&id)?;
    let input = validated_service_input(req)?;
    st.central
        .network_owner(Some(s.user_id), &input.network_id)
        .await
        .map_err(ApiError::from)?;
    let service = st
        .social
        .update_service(s.user_id, &id, &input)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({"service": service})))
}

async fn client_service_delete(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = canonical_service_id(&id)?;
    st.social
        .delete_service(s.user_id, &id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({"ok": true})))
}

// -- 好友与房间共享 --------------------------------------------------------

async fn friend_snapshot(
    st: &AppState,
    s: &Session,
    machine_id: &str,
) -> Result<crate::social::FriendsSnapshot, ApiError> {
    let online = online_devices(st).await;
    st.social
        .snapshot(s.user_id, machine_id, &online)
        .await
        .map_err(ApiError::from)
}

async fn client_friends(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let machine_id = q.get("machine_id").map(String::as_str).unwrap_or("");
    let snap = friend_snapshot(&st, &s, machine_id).await?;
    Ok(Json(serde_json::to_value(snap).map_err(|e| ApiError::internal(&e.to_string()))?))
}

#[derive(Deserialize)]
struct ClientFriendRequestReq {
    username: String,
    #[serde(default)]
    message: Option<String>,
}

async fn client_friend_request(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ClientFriendRequestReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let username = req.username.trim();
    if username.is_empty() {
        return Err(ApiError::bad_request("账号名称不能为空"));
    }
    let limit_key = format!("friend-request:{}", s.user_id);
    if !st.limiters.friend_request.record(&limit_key).await {
        st.metrics.inc_rate_limited("friend_request");
        return Err(ApiError::too_many("好友申请过于频繁，请稍后再试"));
    }
    let message = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let target = st
        .social
        .send_request(s.user_id, username, message)
        .await
        .map_err(ApiError::from)?;
    st.events
        .publish_many(&[s.user_id, target], EventKind::Friends);
    st.events.publish(target, EventKind::Notifications);
    st.audit
        .log(
            s.user_id,
            &s.username,
            "friend.request",
            Some(username),
            None,
            "ok",
        )
        .await;
    let snap = friend_snapshot(&st, &s, "").await?;
    Ok(Json(serde_json::to_value(snap).map_err(|e| ApiError::internal(&e.to_string()))?))
}

#[derive(Deserialize)]
struct ClientFriendRespondReq {
    accept: bool,
}

async fn client_friend_respond(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(req): Json<ClientFriendRespondReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let requester = st
        .social
        .respond(s.user_id, id, req.accept)
        .await
        .map_err(ApiError::from)?;
    st.events
        .publish_many(&[s.user_id, requester], EventKind::Friends);
    st.events
        .publish_many(&[s.user_id, requester], EventKind::Notifications);
    st.audit
        .log(
            s.user_id,
            &s.username,
            if req.accept {
                "friend.accept"
            } else {
                "friend.decline"
            },
            Some(&id.to_string()),
            None,
            "ok",
        )
        .await;
    let snap = friend_snapshot(&st, &s, "").await?;
    Ok(Json(serde_json::to_value(snap).map_err(|e| ApiError::internal(&e.to_string()))?))
}

async fn client_friend_remove(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(friend_id): axum::extract::Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let targets = st
        .social
        .remove_friend(s.user_id, friend_id)
        .await
        .map_err(ApiError::from)?;
    for e in st.social.sync(&st.web, &targets).await {
        tracing::warn!("删除好友后同步共享房间失败：{e}");
    }
    st.events
        .publish_many(&[s.user_id, friend_id], EventKind::Friends);
    st.events
        .publish_many(&[s.user_id, friend_id], EventKind::Rooms);
    st.audit
        .log(
            s.user_id,
            &s.username,
            "friend.remove",
            Some(&friend_id.to_string()),
            None,
            "ok",
        )
        .await;
    let snap = friend_snapshot(&st, &s, "").await?;
    Ok(Json(serde_json::to_value(snap).map_err(|e| ApiError::internal(&e.to_string()))?))
}

#[derive(Deserialize)]
struct ClientShareRoomReq {
    friend_user_id: i64,
    /// `connect`（可加入组网，默认）/ `view`（只读查看）。
    #[serde(default = "default_share_access")]
    access: String,
}

fn default_share_access() -> String {
    "connect".to_string()
}

/// 共享权限白名单。未知值直接拒绝，不悄悄回落到「可连接」。
fn validated_share_access(raw: &str) -> Result<&'static str, ApiError> {
    match raw.trim() {
        "connect" => Ok("connect"),
        "view" => Ok("view"),
        _ => Err(ApiError::bad_request("共享权限只能是只读或可连接")),
    }
}

#[derive(Deserialize)]
struct ClientInviteCreateReq {
    #[serde(default = "default_invite_expires_hours")]
    expires_hours: i64,
    #[serde(default = "default_invite_max_uses")]
    max_uses: i64,
    /// 加入需要房主确认。旧客户端不传，保持原来的直接加入行为。
    #[serde(default)]
    requires_approval: bool,
}

fn default_invite_expires_hours() -> i64 {
    24
}

fn default_invite_max_uses() -> i64 {
    1
}

/// 房主生成邀请码。邀请码明文只在这次响应里出现一次。
async fn client_create_invite(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<ClientInviteCreateReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    if !(1..=168).contains(&req.expires_hours) {
        return Err(ApiError::bad_request("有效期需在 1 到 168 小时之间"));
    }
    if !(1..=50).contains(&req.max_uses) {
        return Err(ApiError::bad_request("可用次数需在 1 到 50 之间"));
    }
    let created = st
        .social
        .create_invite(
            s.user_id,
            &id,
            req.expires_hours,
            req.max_uses,
            req.requires_approval,
        )
        .await
        .map_err(ApiError::from)?;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "room.invite.create",
            Some(&id),
            Some(&created.invite.invite_id),
            "ok",
        )
        .await;
    Ok(Json(json!({
        "invite": created.invite,
        "code": created.code,
    })))
}

async fn client_list_invites(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let invites = st
        .social
        .list_invites(s.user_id, &id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({
        "room_id": id,
        "invites": invites,
    })))
}

/// 邀请码使用记录：房主可见，只返回账号名、设备显示名、状态与时间。
async fn client_invite_uses(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, invite_id)): axum::extract::Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let invite_id = validated_uuid(&invite_id, "邀请码标识不正确")?;
    let uses = st
        .social
        .invite_uses(s.user_id, &id, &invite_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({"uses": uses})))
}

async fn client_revoke_invite(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, invite_id)): axum::extract::Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    if invite_id.is_empty() || invite_id.len() > 64 {
        return Err(ApiError::bad_request("邀请码标识不正确"));
    }
    let targets = st
        .social
        .revoke_invite(s.user_id, &id, &invite_id)
        .await
        .map_err(ApiError::from)?;
    for target in &targets {
        let _ = st
            .social
            .delete_room_member_note(s.user_id, &id, &share_note_key(&target.share_id))
            .await;
    }
    for e in st.social.sync(&st.web, &targets).await {
        tracing::warn!("吊销邀请码时同步失败：{e}");
    }
    let friends: Vec<i64> = targets.iter().map(|t| t.friend_user_id).collect();
    publish_room_changed(&st, s.user_id, &id, &friends).await;
    st.events.publish(s.user_id, EventKind::Notifications);
    st.audit
        .log(
            s.user_id,
            &s.username,
            "room.invite.revoke",
            Some(&id),
            Some(&invite_id),
            "ok",
        )
        .await;
    Ok(Json(json!({"ok": true, "invite_id": invite_id})))
}

#[derive(Deserialize)]
struct ClientRedeemInviteReq {
    code: String,
    machine_id: String,
}

/// 用邀请码加入房间：给当前设备创建共享，再走 managed-config 下发。
async fn client_redeem_invite(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<ClientRedeemInviteReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let machine_id = validate_machine_id(&req.machine_id)?;
    if req.code.trim().is_empty() {
        return Err(ApiError::bad_request("请输入邀请码"));
    }
    let limit_key = format!("redeem:{}:{}", s.user_id, machine_id);
    if !st.limiters.redeem.record(&limit_key).await {
        st.metrics.inc_rate_limited("redeem");
        return Err(ApiError::too_many("兑换尝试过于频繁，请稍后再试"));
    }
    let (owner, network_id) = st
        .social
        .invite_target(&req.code)
        .await
        .map_err(ApiError::from)?;
    let outcome = {
        let member_guard = st
            .users
            .lock_room_members(owner, &network_id)
            .await
            .map_err(shared_lock_error)?;
        let max_members = st
            .user_tiers
            .max_room_members_for_user(owner)
            .await
            .map_err(user_tier_error)?;
        member_guard.verify().await.map_err(shared_lock_error)?;
        st.social
            .redeem_invite_limited(
                s.user_id,
                &machine_id,
                &req.code,
                Some(max_members),
            )
            .await
            .map_err(ApiError::from)?
    };
    // 待房主确认时不创建任何配置；targets 为空，sync 自然跳过。
    for e in st.social.sync(&st.web, &outcome.targets).await {
        tracing::warn!("兑换邀请码后同步失败：{e}");
    }
    publish_room_changed(
        &st,
        outcome.owner_user_id,
        &outcome.network_id,
        &[s.user_id],
    )
    .await;
    st.events.publish(s.user_id, EventKind::Notifications);
    if outcome.pending_approval {
        st.events
            .publish(outcome.owner_user_id, EventKind::Notifications);
    }
    st.audit
        .log(
            s.user_id,
            &s.username,
            "room.invite.redeem",
            Some(&outcome.network_id),
            None,
            "ok",
        )
        .await;
    let online = online_devices(&st).await;
    let mut view = st
        .social
        .invited_room_view(s.user_id, &outcome.network_id, &machine_id, &online)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::conflict("邀请码已兑换，但房间下发失败，请稍后重试"))?;
    st.server_groups
        .attach_client_room_group(&mut view, s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({"room": view})))
}

/// 房主重试同步：把房间内所有还没下发成功的共享重新推一遍。
async fn client_resync_shares(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let limit_key = format!("share-resync:{}", s.user_id);
    if !st.limiters.share_decide.record(&limit_key).await {
        st.metrics.inc_rate_limited("share_resync");
        return Err(ApiError::too_many("同步操作过于频繁，请稍后再试"));
    }
    st.central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let targets = st
        .social
        .pending_sync_targets(s.user_id, &id)
        .await
        .map_err(ApiError::from)?;
    let total = targets.len();
    let errors = st.social.sync(&st.web, &targets).await;
    let friends: Vec<i64> = targets.iter().map(|t| t.friend_user_id).collect();
    publish_room_changed(&st, s.user_id, &id, &friends).await;
    st.audit
        .log(
            s.user_id,
            &s.username,
            "room.share.resync",
            Some(&id),
            Some(&format!("targets:{total} sync_errors:{}", errors.len())),
            "ok",
        )
        .await;
    Ok(Json(json!({
        "ok": true,
        "synced": total.saturating_sub(errors.len()),
        "sync_errors": errors.len(),
    })))
}

/// 房主通过一条加入申请：只在真正批准后才下发配置。
async fn client_approve_share(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, share_id)): axum::extract::Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let share_id = validated_share_id(&share_id)?;
    let limit_key = format!("share-decide:{}", s.user_id);
    if !st.limiters.share_decide.record(&limit_key).await {
        st.metrics.inc_rate_limited("share_decide");
        return Err(ApiError::too_many("审批操作过于频繁，请稍后再试"));
    }
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let targets = {
        let member_guard = st
            .users
            .lock_room_members(owner, &id)
            .await
            .map_err(shared_lock_error)?;
        let max_members = st
            .user_tiers
            .max_room_members_for_user(owner)
            .await
            .map_err(user_tier_error)?;
        member_guard.verify().await.map_err(shared_lock_error)?;
        st.social
            .approve_request_limited(s.user_id, &id, &share_id, Some(max_members))
            .await
            .map_err(ApiError::from)?
    };
    let errors = st.social.sync(&st.web, &targets).await;
    let friends: Vec<i64> = targets.iter().map(|t| t.friend_user_id).collect();
    publish_room_changed(&st, owner, &id, &friends).await;
    for target in &targets {
        st.events
            .publish(target.friend_user_id, EventKind::Notifications);
    }
    st.audit
        .log(
            s.user_id,
            &s.username,
            "room.share.approve",
            Some(&format!("{id}/{share_id}")),
            Some(&format!("sync_errors:{}", errors.len())),
            "ok",
        )
        .await;
    Ok(Json(json!({"ok": true, "sync_errors": errors.len()})))
}

/// 房主拒绝加入申请：作废申请并退回邀请名额，不产生配置下发。
async fn client_reject_share(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, share_id)): axum::extract::Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let share_id = validated_share_id(&share_id)?;
    let limit_key = format!("share-decide:{}", s.user_id);
    if !st.limiters.share_decide.record(&limit_key).await {
        st.metrics.inc_rate_limited("share_decide");
        return Err(ApiError::too_many("审批操作过于频繁，请稍后再试"));
    }
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let guest = st
        .social
        .reject_request(s.user_id, &id, &share_id)
        .await
        .map_err(ApiError::from)?;
    let _ = st
        .social
        .delete_room_member_note(s.user_id, &id, &share_note_key(&share_id))
        .await;
    let extra: Vec<i64> = if guest > 0 { vec![guest] } else { Vec::new() };
    publish_room_changed(&st, owner, &id, &extra).await;
    st.events.publish(s.user_id, EventKind::Notifications);
    if guest > 0 {
        st.events.publish(guest, EventKind::Notifications);
    }
    st.audit
        .log(
            s.user_id,
            &s.username,
            "room.share.reject",
            Some(&format!("{id}/{share_id}")),
            None,
            "ok",
        )
        .await;
    Ok(Json(json!({"ok": true})))
}

/// 共享标识是服务端生成的 UUID；只接受这个形态，避免把任意字符串拼进 SQL 条件。
fn validated_uuid(raw: &str, message: &str) -> Result<String, ApiError> {
    let id = raw.trim();
    let bytes = id.as_bytes();
    // 标准 UUID：8-4-4-4-12 的十六进制，连字符只出现在固定位置。
    let valid = bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    if valid {
        Ok(id.to_string())
    } else {
        Err(ApiError::bad_request(message))
    }
}

fn validated_share_id(raw: &str) -> Result<String, ApiError> {
    validated_uuid(raw, "共享标识不正确")
}

async fn client_share_room(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<ClientShareRoomReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let access = validated_share_access(&req.access)?;
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;
    let member_guard = st
        .users
        .lock_room_members(owner, &id)
        .await
        .map_err(shared_lock_error)?;
    let max_members = st
        .user_tiers
        .max_room_members_for_user(owner)
        .await
        .map_err(user_tier_error)?;
    member_guard.verify().await.map_err(shared_lock_error)?;
    let targets = st
        .social
        .share_room_limited(s.user_id, &id, req.friend_user_id, access, Some(max_members))
        .await
        .map_err(ApiError::from)?;
    for e in st.social.sync(&st.web, &targets).await {
        tracing::warn!("好友共享房间同步失败：{e}");
    }
    publish_room_changed(&st, owner, &id, &[req.friend_user_id]).await;
    st.events.publish(s.user_id, EventKind::Friends);
    st.events
        .publish(req.friend_user_id, EventKind::Notifications);
    st.audit
        .log(
            s.user_id,
            &s.username,
            "room.share",
            Some(&id),
            Some(&format!("friend:{} access:{access}", req.friend_user_id)),
            "ok",
        )
        .await;
    let snap = friend_snapshot(&st, &s, "").await?;
    Ok(Json(serde_json::to_value(snap).map_err(|e| ApiError::internal(&e.to_string()))?))
}

async fn client_unshare_room(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((id, friend_id)): axum::extract::Path<(String, i64)>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let targets = st
        .social
        .revoke_room(s.user_id, &id, friend_id)
        .await
        .map_err(ApiError::from)?;
    for target in &targets {
        let _ = st
            .social
            .delete_room_member_note(s.user_id, &id, &share_note_key(&target.share_id))
            .await;
    }
    for e in st.social.sync(&st.web, &targets).await {
        tracing::warn!("撤销好友共享失败：{e}");
    }
    publish_room_changed(&st, s.user_id, &id, &[friend_id]).await;
    st.events.publish(s.user_id, EventKind::Friends);
    st.events.publish(friend_id, EventKind::Notifications);
    st.audit
        .log(
            s.user_id,
            &s.username,
            "room.unshare",
            Some(&id),
            Some(&format!("friend:{friend_id}")),
            "ok",
        )
        .await;
    let snap = friend_snapshot(&st, &s, "").await?;
    Ok(Json(serde_json::to_value(snap).map_err(|e| ApiError::internal(&e.to_string()))?))
}

/// 组网内显示名：注册用户名去掉控制字符并去掉首尾空白。
fn network_hostname(username: &str) -> String {
    username
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// 成员显示名以账号名为准；管理员手工设置过非空显示名时保留。
async fn ensure_member_hostname(
    st: &AppState,
    s: &Session,
    network_id: &str,
    machine_id: &str,
) -> Result<bool, ApiError> {
    if st
        .central
        .member_hostname_override(s.user_id, network_id, machine_id)
        .await
        .map_err(ApiError::from)?
        .is_some()
    {
        return Ok(false);
    }
    let hostname = network_hostname(&s.username);
    if hostname.is_empty() {
        return Ok(false);
    }
    let network = network_id.to_string();
    let device = machine_id.to_string();
    with_user(st, s, move |web, auth| {
        let id = network.clone();
        let device = device.clone();
        let hostname = hostname.clone();
        Box::pin(async move {
            web.update_member(
                &auth,
                &id,
                &device,
                &json!({"hostname_override": hostname}),
            )
            .await
        })
    })
    .await?;
    Ok(true)
}

/// 退出房间。幂等：本来就不是成员时直接返回当前房间视图。
async fn client_room_leave(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(req): Json<ClientRoomMemberReq>,
) -> Result<Json<Value>, ApiError> {
    let s = require_session(&st, &headers).await?;
    let id = validate_room_id(&id)?;
    let machine_id = validate_machine_id(&req.machine_id)?;
    // 好友共享房间：退出即撤销这条共享，并让中心删掉好友设备上的实例。
    let shared_view = st
        .social
        .shared_room_view(s.user_id, &id, &machine_id)
        .await
        .map_err(ApiError::from)?;
    let shared_owner = st.central.network_owner(None, &id).await.ok();
    if let Some(targets) = st
        .social
        .leave_shared(s.user_id, &id, &machine_id)
        .await
        .map_err(ApiError::from)?
    {
        for e in st.social.sync(&st.web, &targets).await {
            tracing::warn!("退出共享房间时同步失败：{e}");
        }
        match shared_owner {
            Some(owner) => {
                publish_room_changed(&st, owner, &id, &[s.user_id]).await;
            }
            None => st.events.publish(s.user_id, EventKind::Rooms),
        }
        st.events.publish(s.user_id, EventKind::Notifications);
        st.audit
            .log(
                s.user_id,
                &s.username,
                "room.share.leave",
                Some(&id),
                None,
                "ok",
            )
            .await;
        // 同步成功后共享行会被清掉；用退出前捕获的视图回显，客户端才能
        // 正常解析并将这一行从列表移除。
        return Ok(Json(json!({ "room": shared_view })));
    }
    let owner = st
        .central
        .network_owner(Some(s.user_id), &id)
        .await
        .map_err(ApiError::from)?;

    let online = online_devices(&st).await;
    let room = st
        .central
        .client_room(s.user_id, &id, &machine_id, &online)
        .await
        .map_err(ApiError::from)?;
    if room.get("joined").and_then(Value::as_bool).unwrap_or(false) {
        let leave_id = id.clone();
        let leave_machine = machine_id.clone();
        with_user(&st, &s, move |web, auth| {
            let id = leave_id.clone();
            let device = leave_machine.clone();
            Box::pin(async move { web.remove_member(&auth, &id, &device).await })
        })
        .await?;
        let _ = st
            .social
            .delete_room_member_note(s.user_id, &id, &device_note_key(&machine_id))
            .await;
        st.audit
            .log(
                s.user_id,
                &s.username,
                "network.member.remove",
                Some(&id),
                Some("member.self.leave"),
                "ok",
            )
            .await;
    }
    let online = online_devices(&st).await;
    let mut room = st
        .central
        .client_room(s.user_id, &id, &machine_id, &online)
        .await
        .map_err(ApiError::from)?;
    st.social
        .decorate_room_member_counts(s.user_id, &id, &mut room, &online, false)
        .await
        .map_err(ApiError::from)?;
    st.server_groups
        .attach_client_room_group(&mut room, s.user_id, &machine_id)
        .await
        .map_err(ApiError::from)?;
    publish_room_changed(&st, owner, &id, &[s.user_id]).await;
    Ok(Json(json!({"room": room})))
}

/// 房间标识由官方 web 生成（UUID）；拒绝任何可能被拼进 URL 的字符。
fn validate_room_id(raw: &str) -> Result<String, ApiError> {
    let id = raw.trim();
    if id.is_empty()
        || id.len() > 64
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(ApiError::bad_request("房间标识格式不合法"));
    }
    Ok(id.to_string())
}

/// machine_id 来自客户端持久化文件；只接受 UUID 形态，避免任意字符串进库。
fn validate_machine_id(raw: &str) -> Result<String, ApiError> {
    let id = raw.trim();
    if id.is_empty() {
        return Err(ApiError::bad_request("缺少设备标识 machine_id"));
    }
    if id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(ApiError::bad_request("设备标识格式不合法"));
    }
    Ok(id.to_string())
}

/// 官方设备接口用 `Path<Uuid>`；统一成小写规范形式后再查库/转发。
fn canonical_machine_id(raw: &str) -> Result<String, ApiError> {
    uuid::Uuid::parse_str(raw.trim())
        .map(|id| id.to_string())
        .map_err(|_| ApiError::bad_request("设备标识格式不正确"))
}

/// 客户端房间展示名：去首尾空白后 1..=40 个可见字符。
fn normalized_room_display_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("房间名不能为空"));
    }
    if name.chars().count() > 40 || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request("房间名需为 1..=40 个可见字符"));
    }
    Ok(name.to_string())
}

/// 房间成员列表里的 `key` → 官方设备标识。共享成员不是官方成员，走撤销共享。
fn member_device_id(raw: &str) -> Result<String, ApiError> {
    let device = raw
        .trim()
        .strip_prefix("device:")
        .ok_or_else(|| ApiError::bad_request("共享成员请使用撤销共享"))?;
    canonical_machine_id(device)
}

enum RoomMemberRef {
    Device(String),
    Share(String),
}

impl RoomMemberRef {
    fn note_key(&self) -> String {
        match self {
            RoomMemberRef::Device(device) => device_note_key(device),
            RoomMemberRef::Share(share_id) => share_note_key(share_id),
        }
    }
}

fn parse_room_member_ref(raw: &str) -> Result<RoomMemberRef, ApiError> {
    let raw = raw.trim();
    if let Some(id) = raw.strip_prefix("device:") {
        return Ok(RoomMemberRef::Device(canonical_machine_id(id)?));
    }
    if let Some(id) = raw.strip_prefix("share:") {
        let share = uuid::Uuid::parse_str(id.trim())
            .map_err(|_| ApiError::bad_request("共享标识不正确"))?;
        return Ok(RoomMemberRef::Share(share.to_string()));
    }
    Err(ApiError::bad_request("成员标识格式不正确"))
}

fn canonical_uuid_or_raw(raw: &str) -> String {
    uuid::Uuid::parse_str(raw.trim())
        .map(|id| id.to_string())
        .unwrap_or_else(|_| raw.trim().to_string())
}

fn device_note_key(device_id: &str) -> String {
    format!("device:{}", canonical_uuid_or_raw(device_id))
}

fn share_note_key(share_id: &str) -> String {
    format!("share:{}", share_id.trim().to_ascii_lowercase())
}

fn non_empty_json_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// 成员备注：去首尾空白后 1..=60 个可见字符；空串清除。
fn normalize_member_note(raw: &str) -> Result<Option<String>, ApiError> {
    let note = raw.trim();
    if note.is_empty() {
        return Ok(None);
    }
    if note.chars().count() > 60 || note.chars().any(char::is_control) {
        return Err(ApiError::bad_request("备注需为 1..=60 个可见字符"));
    }
    Ok(Some(note.to_string()))
}

/// 校验固定虚拟 IP：必须是房间网段内的可用主机地址（排除网络、网关与广播地址）。
fn validate_member_ipv4(cidr: &str, raw: &str) -> Result<String, ApiError> {
    let addr = parse_ipv4(raw)
        .ok_or_else(|| ApiError::bad_request("虚拟 IP 格式不正确，请填写 IPv4 地址"))?;
    let Some((base, prefix)) = cidr.trim().split_once('/') else {
        return Err(ApiError::bad_request(
            "房间未配置可用网段，无法设置固定虚拟 IP",
        ));
    };
    let (Some(base), Ok(prefix)) = (parse_ipv4(base), prefix.parse::<u32>()) else {
        return Err(ApiError::bad_request(
            "房间网段格式不正确，无法设置固定虚拟 IP",
        ));
    };
    if prefix > 30 {
        return Err(ApiError::bad_request("房间网段不支持固定虚拟 IP"));
    }
    let mask = prefix_mask(prefix);
    let network = base & mask;
    let broadcast = network | !mask;
    if addr <= network + 1 || addr >= broadcast {
        return Err(ApiError::bad_request(
            "不能使用网络地址、网关地址或广播地址",
        ));
    }
    Ok(ipv4_string(addr as u64))
}

async fn resolve_member_fixed_ip(
    st: &AppState,
    owner: i64,
    network_id: &str,
    exclude_device: Option<&str>,
    exclude_share: Option<&str>,
    raw: &str,
) -> Result<String, ApiError> {
    let cidr = st
        .central
        .room_virtual_cidr(owner, network_id)
        .await
        .map_err(ApiError::from)?
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| ApiError::bad_request("房间未配置可用网段，无法设置固定虚拟 IP"))?;
    let ip = validate_member_ipv4(&cidr, raw)?;
    let target = parse_ipv4(&ip).unwrap_or(0);
    let used = st
        .social
        .room_in_use_addresses(owner, network_id, exclude_device, exclude_share)
        .await
        .map_err(ApiError::from)?;
    if used.iter().any(|item| parse_ipv4(item) == Some(target)) {
        return Err(ApiError::conflict("该虚拟 IP 已被房间内其他成员占用"));
    }
    Ok(ip)
}

/// 所有房间统一使用 EasyTier 2.7.1 标准加密，不强制 Noise 独立握手。
const ROOM_STANDARD_SECURE_MODE: bool = false;

/// 房间内部网络名：展示名只给人看，网络名保持 ASCII 且带随机后缀避免重名。
fn room_network_name(display_name: &str) -> String {
    let slug: String = display_name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "room" } else { slug };
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    format!("{slug}-{}", &suffix[..8])
}

/// 从 10.144.1.0/24 起挑一个与其他房间不重叠的网段；用尽后交回中心默认值。
fn next_room_cidr(used: &[String]) -> Option<String> {
    (1u8..=254)
        .find(|third| !used.iter().any(|cidr| cidr_overlaps_room(cidr, *third)))
        .map(|third| format!("10.144.{third}.0/24"))
}

fn parse_ipv4(value: &str) -> Option<u32> {
    let mut octets = value.trim().split('.');
    let mut addr = 0u32;
    for _ in 0..4 {
        let octet: u32 = octets.next()?.parse().ok()?;
        if octet > 255 {
            return None;
        }
        addr = (addr << 8) | octet;
    }
    octets.next().is_none().then_some(addr)
}

fn prefix_mask(prefix: u32) -> u32 {
    match prefix {
        0 => 0,
        32.. => u32::MAX,
        n => u32::MAX << (32 - n),
    }
}

/// 已占用网段是否与候选房间网段 `10.144.<third>.0/24` 重叠。
///
/// 管理台可以建任意前缀（如 `10.144.0.0/16`），所以不能只比字符串：
/// 两个网段重叠 ⇔ 一方的网络地址落在另一方的范围内。
fn cidr_overlaps_room(used: &str, third: u8) -> bool {
    let Some((addr, prefix)) = used.trim().split_once('/') else {
        return false;
    };
    let (Some(addr), Ok(prefix)) = (parse_ipv4(addr), prefix.parse::<u32>()) else {
        return false;
    };
    let used_net = addr & prefix_mask(prefix);
    let room_net: u32 = 0x0A90_0000 | ((third as u32) << 8); // 10.144.<third>.0
    (room_net & prefix_mask(prefix)) == used_net || (used_net & prefix_mask(24)) == room_net
}

/// 房间网络密钥：只在中心生成，随配置下发给成员内核，客户端永远拿不到明文。
fn room_secret() -> String {
    let a = uuid::Uuid::new_v4().simple().to_string();
    let b = uuid::Uuid::new_v4().simple().to_string();
    format!("{a}{b}")
}

/// 用户用邀请码加入房间：凭据节点以 `network_name + credential_secret` 入网，
/// 不依赖 device 归属同一用户（官方 add_members 的跨用户限制）。
async fn join_room(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<JoinReq>,
) -> Result<Json<Value>, ApiError> {
    require_auth(&st, &headers).await?;
    // 生成一个「凭据节点」的客户端配置。客户端拿到后可直接起内核入网。
    let config = serde_json::json!({
        "network_name": req.network_name,
        "credential_id": req.credential_id,
        "credential_secret": req.credential_secret,
        "instance_name": req.instance_name,
        "hostname": req.hostname,
        "dhcp": true,
        "peer_urls": [],   // 由中心下发；不在此暴露
    });
    Ok(Json(serde_json::json!({
        "ok": true,
        "join_config": config,
    })))
}

#[derive(Deserialize)]
struct JoinReq {
    network_name: String,
    credential_id: String,
    credential_secret: String,
    instance_name: String,
    hostname: String,
}

fn bearer(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string)
}

async fn require_session(
    st: &AppState,
    headers: &axum::http::HeaderMap,
) -> Result<Session, ApiError> {
    let token = bearer(headers).ok_or_else(|| ApiError::unauthorized("缺少令牌"))?;
    st.sessions
        .get(&token)
        .await
        .map_err(|e| {
            tracing::error!("会话校验失败：{e}");
            ApiError::internal("会话校验失败，请稍后重试")
        })?
        .ok_or_else(|| ApiError::unauthorized("令牌无效"))
}

async fn require_auth(st: &AppState, headers: &axum::http::HeaderMap) -> Result<(), ApiError> {
    require_session(st, headers).await.map(|_| ())
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
    code: Option<&'static str>,
}

impl From<crate::social::SocialError> for ApiError {
    fn from(e: crate::social::SocialError) -> Self {
        let code = e.code();
        let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        Self {
            status,
            message: e.to_string(),
            code: Some(code),
        }
    }
}

impl ApiError {
    fn unauthorized(msg: &str) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: msg.to_string(),
            code: None,
        }
    }

    fn not_found(msg: &str) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.to_string(),
            code: None,
        }
    }

    fn forbidden(msg: &str) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: msg.to_string(),
            code: None,
        }
    }

    fn bad_request(msg: &str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.to_string(),
            code: None,
        }
    }

    fn too_many(msg: &str) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            message: msg.to_string(),
            code: None,
        }
    }

    fn conflict(msg: &str) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: msg.to_string(),
            code: None,
        }
    }

    fn payload_too_large(msg: &str) -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            message: msg.to_string(),
            code: None,
        }
    }

    fn internal(msg: &str) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.to_string(),
            code: None,
        }
    }

    fn service_unavailable(msg: &str) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: msg.to_string(),
            code: None,
        }
    }
}

fn api_node_verify_error(error: NodeVerifyError) -> ApiError {
    match error {
        NodeVerifyError::Rejected(msg) => ApiError::conflict(&msg),
        NodeVerifyError::Unavailable(msg) => ApiError::service_unavailable(&msg),
    }
}

fn shared_lock_error(error: crate::sqlite_lock::LeaseLockError) -> ApiError {
    match error {
        crate::sqlite_lock::LeaseLockError::Db(_) => {
            ApiError::internal("数据库暂时不可用，请稍后重试")
        }
        crate::sqlite_lock::LeaseLockError::Busy => {
            ApiError::conflict("操作正在处理中，请稍后重试")
        }
        crate::sqlite_lock::LeaseLockError::Lost => {
            ApiError::conflict("操作租约已失效，请重新加载后重试")
        }
    }
}

impl From<crate::central_db::CentralDbError> for ApiError {
    fn from(e: crate::central_db::CentralDbError) -> Self {
        use crate::central_db::CentralDbError;
        Self {
            status: match e {
                CentralDbError::NotFound => StatusCode::NOT_FOUND,
                CentralDbError::Db(_) => StatusCode::INTERNAL_SERVER_ERROR,
            },
            message: e.to_string(),
            code: None,
        }
    }
}

impl From<ServerGroupError> for ApiError {
    fn from(e: ServerGroupError) -> Self {
        use crate::server_groups::ServerGroupError;
        match e {
            ServerGroupError::NotFound(msg) => Self::not_found(msg),
            ServerGroupError::Invalid(msg) => Self::bad_request(&msg),
            ServerGroupError::Conflict(msg) => Self::conflict(&msg),
            ServerGroupError::Relay(RelayStoreError::Invalid(message)) => {
                Self::conflict(&message)
            }
            ServerGroupError::Relay(RelayStoreError::Db(_)) => {
                tracing::warn!("受管网关路由数据访问失败");
                Self::internal("受管网关路由数据暂时不可用，请稍后重试")
            }
            ServerGroupError::Db(_) | ServerGroupError::Json(_) => {
                tracing::warn!("服务器组数据访问失败");
                Self::internal("服务器组数据暂时不可用，请稍后重试")
            }
        }
    }
}

impl From<crate::easytier::WebError> for ApiError {
    fn from(e: crate::easytier::WebError) -> Self {
        // 上游错误可能带内部地址或响应体：日志只留错误类别，不写响应体。
        tracing::warn!(error = %e.safe_summary(), "官方控制面请求失败");
        let unauthorized = matches!(
            e,
            crate::easytier::WebError::Status { status: 401, .. }
        );
        Self {
            status: if unauthorized {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::BAD_GATEWAY
            },
            message: if unauthorized {
                "官方控制面会话已过期，请重新登录".to_string()
            } else {
                "官方控制面暂时不可用，请稍后重试".to_string()
            },
            code: None,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({"error": self.message});
        if let Some(code) = self.code {
            body["code"] = json!(code);
        }
        (self.status, Json(body)).into_response()
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{Method, Request};
    use tokio_stream::StreamExt;
    use tower::ServiceExt;

    #[derive(Clone)]
    struct TestNodeVerifier {
        outcomes: Arc<
            std::sync::Mutex<
                std::collections::VecDeque<
                    Result<crate::node_verify::VerifiedServerNode, NodeVerifyError>,
                >,
            >,
        >,
        fallback: Result<crate::node_verify::VerifiedServerNode, NodeVerifyError>,
        calls: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl TestNodeVerifier {
        fn ok() -> Self {
            Self {
                outcomes: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new())),
                fallback: Ok(crate::node_verify::VerifiedServerNode {
                    kernel_version: crate::node_verify::REQUIRED_EASYTIER_VERSION.to_string(),
                }),
                calls: Arc::new(std::sync::Mutex::new(Vec::new())),
            }
        }

        fn scripted(
            outcomes: Vec<
                Result<crate::node_verify::VerifiedServerNode, NodeVerifyError>,
            >,
        ) -> Self {
            let mut verifier = Self::ok();
            verifier.outcomes =
                Arc::new(std::sync::Mutex::new(outcomes.into_iter().collect()));
            verifier
        }

    }

    impl ServerNodeVerifier for TestNodeVerifier {
        fn verify<'a>(&'a self, endpoint: &'a str) -> crate::node_verify::VerifyFuture<'a> {
            self.calls.lock().unwrap().push(endpoint.to_string());
            let next = self
                .outcomes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| self.fallback.clone());
            Box::pin(async move { next })
        }
    }

    async fn test_state() -> (AppState, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "bintier-api-http-{}.db",
            uuid::Uuid::new_v4()
        ));
        let dsn = format!("sqlite://{}?mode=rwc", path.display());
        let pool = sqlx::SqlitePool::connect(&dsn).await.unwrap();
        for sql in [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT, password TEXT)",
            "CREATE TABLE devices ( \
                user_id INTEGER, machine_id TEXT, hostname TEXT, alias TEXT, \
                easytier_version TEXT, device_os TEXT, client_url TEXT, last_seen_time TEXT)",
            "CREATE TABLE managed_config_revisions ( \
                user_id INTEGER, device_id TEXT, config_revision TEXT)",
            "CREATE TABLE blocked_devices ( \
                user_id INTEGER NOT NULL, machine_id TEXT NOT NULL, \
                hostname TEXT NOT NULL DEFAULT '', blocked_time TEXT NOT NULL, \
                attempt_count INTEGER NOT NULL DEFAULT 0 CHECK(attempt_count >= 0), \
                last_attempt_time TEXT, PRIMARY KEY(user_id, machine_id))",
            "CREATE TABLE groups (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
            "CREATE TABLE users_groups (user_id INTEGER NOT NULL, group_id INTEGER NOT NULL)",
            "CREATE TABLE networks (user_id INTEGER, id TEXT, display_name TEXT, \
                network_name TEXT, networking_method TEXT, virtual_cidr TEXT, \
                secure_mode INTEGER, create_time TEXT, peer_urls TEXT DEFAULT '[]')",
            "CREATE TABLE network_members (user_id INTEGER, network_id TEXT, id TEXT, \
                device_id TEXT, hostname TEXT, virtual_ipv4 TEXT, allocated_ipv4 TEXT, \
                override_config TEXT)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO groups (id, name) VALUES (1, 'users'), (2, 'admins')")
            .execute(&pool)
            .await
            .unwrap();
        drop(pool);

        let db = path.to_str().unwrap();
        let users = Arc::new(Users::open(db).await.unwrap());
        let central = Arc::new(CentralDb::open(db).await.unwrap());
        let social = Arc::new(SocialDb::open(db).await.unwrap());
        let server_groups = Arc::new(ServerGroupStore::open(db).await.unwrap());
        let relay_store = server_groups.relay_store();
        let user_tiers = Arc::new(UserTierStore::open(db).await.unwrap());
        let audit = Arc::new(Audit::open(db).await.unwrap());
        let sessions = Arc::new(SessionStore::open(db).await.unwrap());
        let device_access = Arc::new(DeviceAccessStore::open(db).await.unwrap());
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: "http://127.0.0.1:9".to_string(),
            internal_token: "test-token".to_string(),
            web_db_path: db.to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: Some("test-metrics-token".to_string()),
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: crate::config::RelayConfig::disabled(),
        };
        let state = AppState {
            web: Arc::new(WebClient::new(&cfg)),
            sessions,
            device_access,
            limiters: Arc::new(RateLimiters::default()),
            central,
            social,
            server_groups,
            node_verifier: Arc::new(TestNodeVerifier::ok()),
            users,
            user_tiers,
            audit,
            config_server_url: cfg.config_server_url,
            metrics: Arc::new(Metrics::new()),
            metrics_token: cfg.metrics_token,
            metrics_token_previous: cfg.metrics_token_previous,
            events: Arc::new(EventBus::new()),
            relay_store,
            relay_config: cfg.relay.clone(),
            cors_origins: cfg.cors_origins.clone(),
            shutdown: None,
        };
        (state, path)
    }

    async fn call(
        app: &Router,
        method: Method,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        let request = match body {
            Some(body) => builder
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// 原始响应：用于断言响应头、CSV/JSONL 与指标文本。
    async fn call_raw(
        app: &Router,
        method: Method,
        uri: &str,
        token: Option<&str>,
        headers: &[(&str, &str)],
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, String) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let request = match body {
            Some(body) => builder
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        (
            status,
            headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    #[tokio::test]
    async fn client_routes_require_a_session() {
        let (state, path) = test_state().await;
        let app = router(state.clone());
        for uri in [
            "/api/client/networks",
            "/api/client/profile",
            "/api/client/security",
            "/api/client/devices",
            "/api/client/events",
            "/api/online-members",
        ] {
            let (status, _) = call(&app, Method::GET, uri, None, None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        }
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/client/networks/room-a/shares/resync",
            None,
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = call(
            &app,
            Method::DELETE,
            "/api/client/devices/11111111-2222-3333-4444-555555555555",
            None,
            Some(json!({"block": false})),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = call(
            &app,
            Method::GET,
            "/api/client/devices/blocked",
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/session",
            None,
            Some(json!({"username": "nobody", "password": "wrong-pass"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn client_profile_returns_only_whitelisted_account_and_benefit_fields() {
        let (state, path) = test_state().await;
        let alice = state.users.create("alice", "alicepass123").await.unwrap();
        state
            .audit
            .log(alice.id, &alice.username, "auth.register", None, None, "ok")
            .await;
        seed_session(&state, "alice-profile-token", alice.id, "alice", false).await;
        let app = router(state.clone());

        let (status, body) = call(
            &app,
            Method::GET,
            "/api/client/profile",
            Some("alice-profile-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["username"], "alice");
        assert_eq!(body["is_admin"], false);
        assert!(body["registered_at"].as_str().is_some_and(|v| !v.is_empty()));
        assert_eq!(body["owned_rooms"], 0);
        assert!(body["effective_max_owned_rooms"].as_u64().unwrap() > 0);
        assert_eq!(body["room_limit_source"], "tier");
        assert!(body["tier"]["name"].as_str().is_some_and(|v| !v.is_empty()));
        assert!(body["server_groups"].is_array());

        let object = body.as_object().unwrap();
        for forbidden in [
            "machine_id",
            "peer_urls",
            "network_secret",
            "config_server",
            "token",
            "cookie",
            "endpoint",
            "nodes",
        ] {
            assert!(!object.contains_key(forbidden), "个人资料泄露字段：{forbidden}");
        }
        assert!(
            !body.to_string().contains("127.0.0.1:22020"),
            "个人资料不得返回中心组网入口"
        );

        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn client_devices_marks_self_config_ready_only_after_managed_revision_exists() {
        let (state, path) = test_state().await;
        let alice = state.users.create("alice", "alicepass123").await.unwrap();
        seed_session(&state, "alice-devices-token", alice.id, "alice", false).await;
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        for (machine, hostname) in [("device-self", "alice-pc"), ("device-other", "alice-laptop")] {
            sqlx::query(
                "INSERT INTO devices (user_id, machine_id, hostname, alias, easytier_version, \
                 device_os, client_url, last_seen_time) \
                 VALUES (?1, ?2, ?3, NULL, '2.7.1', '{}', NULL, '100')",
            )
            .bind(alice.id)
            .bind(machine)
            .bind(hostname)
            .execute(&pool)
            .await
            .unwrap();
        }
        drop(pool);

        let app = router(state.clone());
        let (status, body) = call(
            &app,
            Method::GET,
            "/api/client/devices?machine_id=device-self",
            Some("alice-devices-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let devices = body["devices"].as_array().unwrap();
        let myself = devices
            .iter()
            .find(|device| device["machine_id"] == "device-self")
            .unwrap();
        let other = devices
            .iter()
            .find(|device| device["machine_id"] == "device-other")
            .unwrap();
        assert_eq!(myself["is_self"], true);
        assert_eq!(myself["config_ready"], false);
        assert_eq!(other["is_self"], false);
        assert_eq!(other["config_ready"], false);

        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO managed_config_revisions (user_id, device_id, config_revision) \
             VALUES (?1, 'device-self', 'rev-1')",
        )
        .bind(alice.id)
        .execute(&pool)
        .await
        .unwrap();
        drop(pool);

        let (status, body) = call(
            &app,
            Method::GET,
            "/api/client/devices?machine_id=device-self",
            Some("alice-devices-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let myself = body["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|device| device["machine_id"] == "device-self")
            .unwrap();
        assert_eq!(myself["config_ready"], true);
        let text = body.to_string();
        assert!(!text.contains("client_url"));
        assert!(!text.contains("network_secret"));
        assert!(!text.contains("peer_urls"));
        assert!(!text.contains("config_revision"));

        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn repeated_login_failures_return_429() {
        let (state, path) = test_state().await;
        let app = router(state.clone());
        let body = json!({"username": "victim", "password": "wrong-pass"});
        for _ in 0..10 {
            let (status, _) = call(&app, Method::POST, "/api/session", None, Some(body.clone())).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
        let (status, body) = call(&app, Method::POST, "/api/session", None, Some(body)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert!(body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("频繁"));

        let mut attempts = tokio::task::JoinSet::new();
        for _ in 0..20 {
            let app = app.clone();
            attempts.spawn(async move {
                call(
                    &app,
                    Method::POST,
                    "/api/session",
                    None,
                    Some(json!({"username": "concurrent-victim", "password": "wrong-pass"})),
                )
                .await
                .0
                .as_u16()
            });
        }
        let mut unauthorized = 0usize;
        let mut limited = 0usize;
        while let Some(status) = attempts.join_next().await {
            match status.unwrap() {
                401 => unauthorized += 1,
                429 => limited += 1,
                other => panic!("并发登录出现了意外状态：{other}"),
            }
        }
        assert_eq!(unauthorized, 10, "并发失败尝试最多只能放行 10 次");
        assert_eq!(limited, 10, "超过窗口上限的并发登录必须立即返回 429");
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn device_remove_rejects_the_current_device() {
        let (state, path) = test_state().await;
        let now = now_secs();
        let machine = "11111111-2222-3333-4444-555555555555";
        let session = Session {
            id: "s1".to_string(),
            user_id: 7,
            username: "alice".to_string(),
            is_admin: false,
            cookie: "session=secret".to_string(),
            machine_id: Some(machine.to_string()),
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("token-1", &session).await.unwrap();
        let app = router(state.clone());
        let (status, body) = call(
            &app,
            Method::DELETE,
            &format!("/api/client/devices/{machine}"),
            Some("token-1"),
            Some(json!({"block": false})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap_or("").contains("当前"));
        // 显式传入 current_machine_id 同样受保护（老会话没有 machine_id 时）。
        let (status, _) = call(
            &app,
            Method::DELETE,
            "/api/client/devices/22222222-3333-4444-5555-666666666666",
            Some("token-1"),
            Some(json!({
                "block": true,
                "current_machine_id": "22222222-3333-4444-5555-666666666666"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn admin_can_set_per_user_room_limit_and_zero_blocks_creation() {
        let (state, path) = test_state().await;
        let bob = state.users.create("bob", "bobpass123").await.unwrap();
        let tier_limit = state
            .user_tiers
            .max_owned_rooms_for_user(bob.id)
            .await
            .unwrap();
        assert_eq!(tier_limit, 2);
        let now = now_secs();
        let admin = Session {
            id: "admin-room-limit".to_string(),
            user_id: 99,
            username: "root".to_string(),
            is_admin: true,
            cookie: "session=admin".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("admin-room-limit-token", &admin)
            .await
            .unwrap();
        let normal = Session {
            id: "bob-room-limit".to_string(),
            user_id: bob.id,
            username: bob.username.clone(),
            is_admin: false,
            cookie: "session=bob".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("bob-room-limit-token", &normal)
            .await
            .unwrap();
        let app = router(state.clone());
        let uri = format!("/api/users/{}/room-limit", bob.id);

        let (status, _) = call(
            &app,
            Method::PUT,
            &uri,
            Some("bob-room-limit-token"),
            Some(json!({"max_owned_rooms": 3})),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, _) = call(
            &app,
            Method::PUT,
            &uri,
            Some("admin-room-limit-token"),
            Some(json!({"max_owned_rooms": -1})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, body) = call(
            &app,
            Method::PUT,
            &uri,
            Some("admin-room-limit-token"),
            Some(json!({"max_owned_rooms": 0})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["user"]["max_owned_rooms"], 0);
        assert_eq!(body["user"]["effective_max_owned_rooms"], 0);
        assert_eq!(body["user"]["room_limit_source"], "user");

        let (status, detail) = call(
            &app,
            Method::GET,
            &format!("/api/users/{}", bob.id),
            Some("admin-room-limit-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(detail["user"]["max_owned_rooms"], 0);
        assert_eq!(detail["user"]["effective_max_owned_rooms"], 0);
        assert_eq!(detail["user"]["room_limit_source"], "user");
        assert_eq!(detail["user"]["owned_rooms"], 0);

        let (status, blocked) = call(
            &app,
            Method::POST,
            "/api/client/networks",
            Some("bob-room-limit-token"),
            Some(json!({
                "machine_id": "11111111-2222-3333-4444-555555555555",
                "display_name": "不能创建",
                "server_group_id": "group-any"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(blocked["error"]
            .as_str()
            .unwrap_or_default()
            .contains("最多可创建 0 个房间"));

        let (status, blocked) = call(
            &app,
            Method::POST,
            "/api/networks",
            Some("bob-room-limit-token"),
            Some(json!({
                "display_name": "管理台也不能创建",
                "server_group_id": "group-any"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{blocked}");

        let (status, body) = call(
            &app,
            Method::PUT,
            &uri,
            Some("admin-room-limit-token"),
            Some(json!({"max_owned_rooms": null})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["user"]["max_owned_rooms"].is_null());
        assert_eq!(body["user"]["effective_max_owned_rooms"], tier_limit);
        assert_eq!(body["user"]["room_limit_source"], "tier");
        assert_eq!(body["user"]["tier"]["name"], "普通");
        assert_eq!(state.users.room_limit(bob.id).await.unwrap(), None);

        let audit = state.audit.list(50, 0).await.unwrap();
        assert!(audit.iter().any(|row| {
            row["action"] == "user.room_limit.update"
                && row["resource"] == bob.username.as_str()
        }));

        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn admin_can_manage_user_tiers_and_new_accounts_default_to_normal() {
        let (state, path) = test_state().await;
        let bob = state.users.create("bob", "bobpass123").await.unwrap();
        let group = state
            .server_groups
            .create_group("华南节点", "测试服务器组", &[])
            .await
            .unwrap();
        let now = now_secs();
        let admin = Session {
            id: "admin-room-policy".to_string(),
            user_id: 99,
            username: "root".to_string(),
            is_admin: true,
            cookie: "session=admin".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("admin-room-policy-token", &admin)
            .await
            .unwrap();
        let normal = Session {
            id: "bob-room-policy".to_string(),
            user_id: bob.id,
            username: bob.username.clone(),
            is_admin: false,
            cookie: "session=bob".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("bob-room-policy-token", &normal)
            .await
            .unwrap();
        let app = router(state.clone());

        let (status, _) = call(
            &app,
            Method::GET,
            "/api/user-tiers",
            Some("bob-room-policy-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/user-tiers",
            Some("bob-room-policy-token"),
            Some(json!({
                "name": "越权等级",
                "max_owned_rooms": 1,
                "max_room_members": 2,
                "allow_all_server_groups": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, body) = call(
            &app,
            Method::GET,
            "/api/user-tiers",
            Some("admin-room-policy-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let names: Vec<&str> = body["tiers"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tier| tier["name"].as_str())
            .collect();
        assert_eq!(names, vec!["普通", "Plus", "Pro"]);
        assert!(body
            .as_array()
            .is_none());
        assert!(!body.to_string().contains("tcp://"));

        let (status, _) = call(
            &app,
            Method::POST,
            "/api/user-tiers",
            Some("admin-room-policy-token"),
            Some(json!({
                "name": "无效额度",
                "max_owned_rooms": 10_001,
                "max_room_members": 5,
                "allow_all_server_groups": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, missing_group) = call(
            &app,
            Method::POST,
            "/api/user-tiers",
            Some("admin-room-policy-token"),
            Some(json!({
                "name": "缺失组",
                "max_owned_rooms": 3,
                "max_room_members": 4,
                "allow_all_server_groups": false,
                "server_group_ids": ["missing"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{missing_group}");

        let (status, created) = call(
            &app,
            Method::POST,
            "/api/user-tiers",
            Some("admin-room-policy-token"),
            Some(json!({
                "name": "协作团队",
                "description": "仅使用指定服务器组",
                "max_owned_rooms": 6,
                "max_room_members": 8,
                "allow_all_server_groups": false,
                "server_group_ids": [group.group_id]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let custom_id = created["tier"]["tier_id"].as_str().unwrap().to_string();
        assert_eq!(created["tier"]["max_owned_rooms"], 6);
        assert_eq!(created["tier"]["max_room_members"], 8);
        assert_eq!(created["tier"]["allow_all_server_groups"], false);
        assert!(!created.to_string().contains("tcp://"));

        let (status, assigned) = call(
            &app,
            Method::PUT,
            &format!("/api/users/{}/tier", bob.id),
            Some("admin-room-policy-token"),
            Some(json!({"tier_id": custom_id})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{assigned}");
        assert_eq!(assigned["user"]["tier"]["name"], "协作团队");

        let (status, detail) = call(
            &app,
            Method::GET,
            &format!("/api/users/{}", bob.id),
            Some("admin-room-policy-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(detail["user"]["tier"]["tier_id"], custom_id);
        assert_eq!(detail["user"]["effective_max_owned_rooms"], 6);
        assert_eq!(detail["user"]["room_limit_source"], "tier");

        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/user-tiers/{custom_id}"),
            Some("admin-room-policy-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);

        let (status, updated) = call(
            &app,
            Method::PATCH,
            &format!("/api/user-tiers/{custom_id}"),
            Some("admin-room-policy-token"),
            Some(json!({
                "name": "协作团队+",
                "description": "调整后",
                "max_owned_rooms": 7,
                "max_room_members": 9,
                "allow_all_server_groups": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["tier"]["max_owned_rooms"], 7);
        assert_eq!(updated["tier"]["user_count"], 1);

        let (status, created_user) = call(
            &app,
            Method::POST,
            "/api/users",
            Some("admin-room-policy-token"),
            Some(json!({"username": "newcomer", "password": "newcomer123"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created_user}");
        assert_eq!(created_user["user"]["tier"]["name"], "普通");
        assert_eq!(created_user["user"]["room_limit_source"], "tier");

        let (status, _) = call(
            &app,
            Method::PUT,
            &format!("/api/users/{}/tier", bob.id),
            Some("admin-room-policy-token"),
            Some(json!({"tier_id": crate::user_tiers::DEFAULT_TIER_ID})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/user-tiers/{custom_id}"),
            Some("admin-room-policy-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/user-tiers/{}", crate::user_tiers::DEFAULT_TIER_ID),
            Some("admin-room-policy-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = call(
            &app,
            Method::GET,
            "/api/room-policy",
            Some("admin-room-policy-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let audit = state.audit.list(50, 0).await.unwrap();
        assert!(audit
            .iter()
            .any(|row| row["action"] == "user_tier.create"));
        assert!(audit
            .iter()
            .any(|row| row["action"] == "user_tier.update"));
        assert!(audit
            .iter()
            .any(|row| row["action"] == "user_tier.delete"));
        assert!(audit
            .iter()
            .any(|row| row["action"] == "user.tier.update"));

        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn temporary_tier_assignment_reverts_to_normal_at_expiry() {
        let (state, path) = test_state().await;
        let bob = state.users.create("bob", "bobpass123").await.unwrap();
        let first = state
            .server_groups
            .create_group("华南节点", "", &[])
            .await
            .unwrap();
        let second = state
            .server_groups
            .create_group("北美节点", "", &[])
            .await
            .unwrap();
        seed_session(&state, "admin-tier-expiry", 99, "root", true).await;
        seed_session(&state, "bob-tier-expiry", bob.id, &bob.username, false).await;
        let app = router(state.clone());

        let (status, created) = call(
            &app,
            Method::POST,
            "/api/user-tiers",
            Some("admin-tier-expiry"),
            Some(json!({
                "name": "限时专享",
                "description": "仅允许华南节点",
                "max_owned_rooms": 9,
                "max_room_members": 12,
                "allow_all_server_groups": false,
                "server_group_ids": [first.group_id]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let tier_id = created["tier"]["tier_id"].as_str().unwrap().to_string();

        let (status, invalid) = call(
            &app,
            Method::PUT,
            &format!("/api/users/{}/tier", bob.id),
            Some("admin-tier-expiry"),
            Some(json!({"tier_id": tier_id, "duration_seconds": 0})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
        let (status, invalid) = call(
            &app,
            Method::PUT,
            &format!("/api/users/{}/tier", bob.id),
            Some("admin-tier-expiry"),
            Some(json!({"tier_id": crate::user_tiers::DEFAULT_TIER_ID, "duration_seconds": 60})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");

        let (status, assigned) = call(
            &app,
            Method::PUT,
            &format!("/api/users/{}/tier", bob.id),
            Some("admin-tier-expiry"),
            Some(json!({"tier_id": tier_id, "duration_seconds": 3600})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{assigned}");
        let expires_at = assigned["user"]["tier_expires_at"].as_i64().unwrap();
        assert!(expires_at > now_secs());
        assert_eq!(assigned["user"]["tier"]["tier_id"], tier_id);

        let (status, detail) = call(
            &app,
            Method::GET,
            &format!("/api/users/{}", bob.id),
            Some("admin-tier-expiry"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(detail["user"]["tier"]["tier_id"], tier_id);
        assert_eq!(detail["user"]["tier_expires_at"], expires_at);
        assert_eq!(detail["user"]["effective_max_owned_rooms"], 9);

        let (status, visible) = call(
            &app,
            Method::GET,
            "/api/client/server-groups",
            Some("bob-tier-expiry"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(visible["groups"].as_array().unwrap().len(), 1);
        assert_eq!(visible["groups"][0]["group_id"], first.group_id);

        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query(
            "UPDATE bintier_user_tier_assignments SET expires_at = ?1 WHERE user_id = ?2",
        )
        .bind(now_secs() - 1)
        .bind(bob.id)
        .execute(&pool)
        .await
        .unwrap();

        // 尚未执行后台落库时，读取与权限判断也必须已经按普通等级生效。
        let (status, expired_detail) = call(
            &app,
            Method::GET,
            &format!("/api/users/{}", bob.id),
            Some("admin-tier-expiry"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(expired_detail["user"]["tier"]["name"], "普通");
        assert!(expired_detail["user"]["tier_expires_at"].is_null());
        assert_eq!(expired_detail["user"]["effective_max_owned_rooms"], 2);
        let (status, visible) = call(
            &app,
            Method::GET,
            "/api/client/server-groups",
            Some("bob-tier-expiry"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(visible["groups"].as_array().unwrap().len(), 2);
        assert!(visible.to_string().contains(&second.name));

        let reverted = expire_due_user_tiers(&state).await.unwrap();
        assert_eq!(reverted, 1);
        assert_eq!(expire_due_user_tiers(&state).await.unwrap(), 0);
        let (tier_id_now, expiry): (String, Option<i64>) = sqlx::query_as(
            "SELECT tier_id, expires_at FROM bintier_user_tier_assignments WHERE user_id = ?1",
        )
        .bind(bob.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(tier_id_now, crate::user_tiers::DEFAULT_TIER_ID);
        assert_eq!(expiry, None);
        let audit = state.audit.list(100, 0).await.unwrap();
        assert!(audit.iter().any(|row| {
            row["action"] == "user.tier.expire"
                && row["actor"] == "system"
                && row["resource"] == bob.username.as_str()
        }));

        drop(app);
        drop(pool);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn user_tier_restricts_server_groups_without_changing_existing_rooms() {
        let (state, path) = test_state().await;
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query("INSERT INTO users (id, username, password) VALUES (2, 'alice', 'test-only')")
            .execute(&pool)
            .await
            .unwrap();
        let south_node = state
            .server_groups
            .create_node("华南节点", "tcp://10.30.0.1:11010", true)
            .await
            .unwrap();
        let north_node = state
            .server_groups
            .create_node("北美节点", "udp://10.30.0.2:11010", true)
            .await
            .unwrap();
        let south = state
            .server_groups
            .create_group("华南节点组", "华南", &[south_node.node_id])
            .await
            .unwrap();
        let north = state
            .server_groups
            .create_group("北美节点组", "北美", &[north_node.node_id])
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, networking_method, \
                virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (2, 'room-old', '已有房间', 'room-old', 'Manual', '10.144.2.0/24', 1, '1', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        state
            .server_groups
            .bind_room(2, "room-old", &north.group_id)
            .await
            .unwrap();
        let tier = state
            .user_tiers
            .create_tier(&UserTierInput {
                name: "华南专享".to_string(),
                description: "仅允许华南节点组".to_string(),
                max_owned_rooms: 5,
                max_room_members: 5,
                allow_all_server_groups: false,
                server_group_ids: vec![south.group_id.clone()],
                upload_bps: None,
                download_bps: None,
                quota_bytes: None,
                quota_period: None,
            })
            .await
            .unwrap();
        state
            .user_tiers
            .assign_user(2, &tier.tier_id, 1)
            .await
            .unwrap();
        seed_session(&state, "tier-user-token", 2, "alice", false).await;
        let app = router(state.clone());

        let (status, visible) = call(
            &app,
            Method::GET,
            "/api/client/server-groups",
            Some("tier-user-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{visible}");
        assert_eq!(visible["groups"].as_array().unwrap().len(), 1);
        assert_eq!(visible["groups"][0]["name"], "华南节点组");
        let visible_text = visible.to_string();
        assert!(!visible_text.contains("北美节点组"));
        assert!(!visible_text.contains("10.30.0"));

        for (uri, body) in [
            (
                "/api/client/networks",
                json!({
                    "machine_id": "11111111-2222-3333-4444-555555555555",
                    "display_name": "越权房间",
                    "server_group_id": north.group_id
                }),
            ),
            (
                "/api/networks",
                json!({
                    "display_name": "管理台越权房间",
                    "server_group_id": north.group_id
                }),
            ),
        ] {
            let (status, denied) = call(
                &app,
                Method::POST,
                uri,
                Some("tier-user-token"),
                Some(body),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
            assert!(denied["error"]
                .as_str()
                .unwrap_or("")
                .contains("等级不可使用"));
        }

        let (status, rooms) = call(
            &app,
            Method::GET,
            "/api/client/networks?machine_id=11111111-2222-3333-4444-555555555555",
            Some("tier-user-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{rooms}");
        assert_eq!(rooms["rooms"][0]["network_id"], "room-old");
        assert_eq!(rooms["rooms"][0]["server_group"]["name"], "北美节点组");
        let old_peers = state
            .server_groups
            .room_group_peer_urls(2, "room-old")
            .await
            .unwrap();
        assert_eq!(
            old_peers,
            Some(vec!["udp://10.30.0.2:11010".to_string()])
        );

        let updated = state
            .user_tiers
            .update_tier(
                &tier.tier_id,
                &UserTierInput {
                    name: tier.name,
                    description: tier.description,
                    max_owned_rooms: tier.max_owned_rooms,
                    max_room_members: tier.max_room_members,
                    allow_all_server_groups: true,
                    server_group_ids: Vec::new(),
                    upload_bps: tier.upload_bps,
                    download_bps: tier.download_bps,
                    quota_bytes: tier.quota_bytes,
                    quota_period: tier.quota_period,
                },
            )
            .await
            .unwrap();
        assert!(updated.allow_all_server_groups);
        let (status, visible) = call(
            &app,
            Method::GET,
            "/api/client/server-groups",
            Some("tier-user-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(visible["groups"].as_array().unwrap().len(), 2);

        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn admin_user_management_controls_disable_and_reset() {
        let (state, path) = test_state().await;
        let bob = state.users.create("bob", "bobpass123").await.unwrap();
        let now = now_secs();
        let admin = Session {
            id: "admin-session".to_string(),
            user_id: 99,
            username: "root".to_string(),
            is_admin: true,
            cookie: "session=admin".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("admin-token", &admin).await.unwrap();
        let normal = Session {
            id: "normal-session".to_string(),
            user_id: bob.id,
            username: "bob".to_string(),
            is_admin: false,
            cookie: "session=bob".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("bob-token", &normal).await.unwrap();

        // 设备与房间只用于验证详情响应的脱敏。
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname, alias, easytier_version, \
             device_os, client_url, last_seen_time) \
             VALUES (?1, 'm-secret', 'bob-pc', NULL, '2.7.1', 'Windows', 'tcp://10.9.9.9:11010', 'now')",
        )
        .bind(bob.id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, networking_method, \
             virtual_cidr, secure_mode, create_time) \
             VALUES (?1, 'room-bob', 'Bob 房间', 'bob-room', 'manual', '10.144.9.0/24', 0, 'now')",
        )
        .bind(bob.id)
        .execute(&pool)
        .await
        .unwrap();
        drop(pool);

        let app = router(state.clone());
        let (status, _) = call(
            &app,
            Method::GET,
            &format!("/api/users/{}", bob.id),
            Some("bob-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, body) = call(
            &app,
            Method::GET,
            &format!("/api/users/{}", bob.id),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let text = body.to_string();
        for secret in [
            "m-secret",
            "10.9.9.9",
            "client_url",
            "machine_id",
            "password",
            "argon2",
        ] {
            assert!(!text.contains(secret), "用户详情不能包含 {secret}");
        }
        assert_eq!(body["user"]["username"], "bob");
        assert_eq!(body["devices"].as_array().unwrap().len(), 1);
        assert_eq!(body["rooms"].as_array().unwrap().len(), 1);

        let (status, _) = call(
            &app,
            Method::POST,
            &format!("/api/users/{}/disable", bob.id),
            Some("admin-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(state.users.find_by_id(bob.id).await.unwrap().unwrap().disabled);
        assert!(state.sessions.get("bob-token").await.unwrap().is_none());
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        let blocked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM blocked_devices WHERE user_id = ?1 AND machine_id = 'm-secret'",
        )
        .bind(bob.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(blocked, 1, "禁用账号后设备重连必须被中心拒绝");

        // 正确密码也必须在官方登录前被禁用状态拦下。
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/session",
            None,
            Some(json!({"username": "bob", "password": "bobpass123"})),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, _) = call(
            &app,
            Method::POST,
            &format!("/api/users/{}/password", bob.id),
            Some("admin-token"),
            Some(json!({"new_password": "newpass123"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(state
            .users
            .authenticate("bob", "newpass123")
            .await
            .unwrap()
            .disabled);
        assert!(state.users.authenticate("bob", "bobpass123").await.is_err());

        let (status, _) = call(
            &app,
            Method::POST,
            &format!("/api/users/{}/enable", bob.id),
            Some("admin-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(!state.users.find_by_id(bob.id).await.unwrap().unwrap().disabled);
        let blocked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM blocked_devices WHERE user_id = ?1 AND machine_id = 'm-secret'",
        )
        .bind(bob.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(blocked, 0, "重新启用账号应解除强制下线阻断");
        drop(pool);

        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn admin_user_management_creates_accounts_and_revokes_sessions() {
        let (state, path) = test_state().await;
        let root = state.users.create("root", "rootpass123").await.unwrap();
        let bob = state.users.create("bob", "bobpass123").await.unwrap();
        let now = now_secs();
        let admin = Session {
            id: "admin-current".to_string(),
            user_id: root.id,
            username: root.username.clone(),
            is_admin: true,
            cookie: "session=admin-current".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("admin-token", &admin).await.unwrap();
        let admin_other = Session {
            id: "admin-other".to_string(),
            user_id: root.id,
            username: root.username.clone(),
            is_admin: true,
            cookie: "session=admin-other".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now - 5,
        };
        state
            .sessions
            .insert("admin-other-token", &admin_other)
            .await
            .unwrap();
        let bob_session = Session {
            id: "bob-session".to_string(),
            user_id: bob.id,
            username: bob.username.clone(),
            is_admin: false,
            cookie: "session=bob".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("bob-token", &bob_session)
            .await
            .unwrap();

        let app = router(state.clone());
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/users",
            Some("bob-token"),
            Some(json!({"username": "carol", "password": "carolpass123"})),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, body) = call(
            &app,
            Method::POST,
            "/api/users",
            Some("admin-token"),
            Some(json!({"username": "carol", "password": "carolpass123"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let carol_id = body["user"]["id"].as_i64().unwrap();
        assert_eq!(body["user"]["username"], "carol");
        assert_eq!(body["user"]["is_admin"], false);
        let created_text = body.to_string();
        assert!(!created_text.contains("carolpass123"));
        assert!(!created_text.contains("password"));
        let carol = state.users.authenticate("carol", "carolpass123").await.unwrap();
        assert!(!carol.disabled);

        let (status, _) = call(
            &app,
            Method::POST,
            "/api/users",
            Some("admin-token"),
            Some(json!({"username": "carol", "password": "carolpass123"})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/users",
            Some("admin-token"),
            Some(json!({"username": "dave", "password": "short"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname, alias, easytier_version, \
             device_os, client_url, last_seen_time) \
             VALUES (?1, 'carol-machine-secret', 'carol-pc', 'Carol 工作站', '2.7.1', \
             'Windows', 'tcp://10.9.9.9:11010', 'now')",
        )
        .bind(carol_id)
        .execute(&pool)
        .await
        .unwrap();
        let audit_row: (Option<String>, String) = sqlx::query_as(
            "SELECT detail, resource FROM bintier_audit_log \
             WHERE action = 'user.create' ORDER BY id DESC LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(audit_row.0.is_none());
        assert_eq!(audit_row.1, "carol");

        let carol_session_1 = Session {
            id: "carol-session-1".to_string(),
            user_id: carol_id,
            username: "carol".to_string(),
            is_admin: false,
            cookie: "session=carol-cookie-1".to_string(),
            machine_id: Some("carol-machine-secret".to_string()),
            created_at: now - 20,
            last_seen: now - 10,
        };
        state
            .sessions
            .insert("carol-token-1", &carol_session_1)
            .await
            .unwrap();
        let carol_session_2 = Session {
            id: "carol-session-2".to_string(),
            user_id: carol_id,
            username: "carol".to_string(),
            is_admin: false,
            cookie: "session=carol-cookie-2".to_string(),
            machine_id: Some("carol-machine-unknown".to_string()),
            created_at: now - 5,
            last_seen: now,
        };
        state
            .sessions
            .insert("carol-token-2", &carol_session_2)
            .await
            .unwrap();

        let (status, body) = call(
            &app,
            Method::GET,
            &format!("/api/users/{carol_id}"),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let detail_text = body.to_string();
        for secret in [
            "carol-machine-secret",
            "carol-machine-unknown",
            "carol-cookie",
            "carol-token",
            "machine_id",
            "cookie",
        ] {
            assert!(!detail_text.contains(secret), "用户详情不能包含 {secret}");
        }
        assert_eq!(body["sessions"]["active"], 2);
        let items = body["sessions"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["id"], "carol-session-2");
        assert_eq!(items[0]["label"], "未知设备");
        assert_eq!(items[1]["id"], "carol-session-1");
        assert_eq!(items[1]["label"], "Carol 工作站");
        assert_eq!(items[0]["current"], false);

        let (status, own) = call(
            &app,
            Method::GET,
            &format!("/api/users/{}", root.id),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let own_items = own["sessions"]["items"].as_array().unwrap();
        assert_eq!(own_items[0]["id"], "admin-current");
        assert_eq!(own_items[0]["current"], true);

        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/users/{carol_id}/sessions/carol-session-1"),
            Some("bob-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/users/{carol_id}/sessions/not-a-session!"),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/users/{carol_id}/sessions/carol-session-1"),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(state.sessions.get("carol-token-1").await.unwrap().is_none());
        assert!(state.sessions.get("carol-token-2").await.unwrap().is_some());

        let (status, _) = call(
            &app,
            Method::POST,
            &format!("/api/users/{carol_id}/sessions/revoke-all"),
            Some("bob-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = call(
            &app,
            Method::POST,
            &format!("/api/users/{carol_id}/sessions/revoke-all"),
            Some("admin-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["revoked"], 1);
        assert_eq!(body["disconnected"], 0);
        assert!(state.sessions.get("carol-token-2").await.unwrap().is_none());

        // 当前管理员会话不可被单条下线，也不能被「下线全部」误伤。
        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/users/{}/sessions/admin-current", root.id),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(state.sessions.get("admin-token").await.unwrap().is_some());
        let (status, body) = call(
            &app,
            Method::POST,
            &format!("/api/users/{}/sessions/revoke-all", root.id),
            Some("admin-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["revoked"], 1);
        assert_eq!(body["disconnected"], 0);
        assert!(state.sessions.get("admin-token").await.unwrap().is_some());
        assert!(state
            .sessions
            .get("admin-other-token")
            .await
            .unwrap()
            .is_none());

        let actions: Vec<String> =
            sqlx::query_scalar("SELECT action FROM bintier_audit_log ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert!(actions.contains(&"user.session.revoke".to_string()));
        assert!(actions.contains(&"user.session.revoke_all".to_string()));
        drop(pool);
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[derive(Clone)]
    struct DisconnectMock {
        calls: Arc<std::sync::Mutex<Vec<(i64, String)>>>,
    }

    async fn mock_disconnect(
        State(mock): State<DisconnectMock>,
        axum::extract::Path((user_id, machine_id)): axum::extract::Path<(i64, String)>,
    ) -> Json<Value> {
        mock.calls.lock().unwrap().push((user_id, machine_id));
        Json(json!({}))
    }

    async fn mock_web_login() -> impl axum::response::IntoResponse {
        (
            [(
                axum::http::header::SET_COOKIE,
                "easytier_session=test; Path=/; HttpOnly",
            )],
            Json(json!({ "ok": true })),
        )
    }

    async fn mock_blocked_devices() -> Json<Value> {
        Json(json!({
            "blocked": [
                {
                    "id": "11111111-2222-3333-4444-555555555555",
                    "hostname": "Bob 工作站",
                    "blocked_time": "2026-12-15T00:00:00+00:00",
                    "attempt_count": 2,
                    "last_attempt_time": "2026-12-15T00:05:00+00:00"
                },
                {
                    "id": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
                    "hostname": "Bob 笔记本",
                    "blocked_time": "2026-12-15T00:00:00+00:00",
                    "attempt_count": 0,
                    "last_attempt_time": null
                }
            ]
        }))
    }

    #[tokio::test]
    async fn admin_session_revoke_disconnects_easytier_devices_safely() {
        let (mut state, path) = test_state().await;
        let root = state.users.create("root", "rootpass123").await.unwrap();
        let bob = state.users.create("bob", "bobpass123").await.unwrap();
        let now = now_secs();
        let calls = Arc::new(std::sync::Mutex::new(Vec::<(i64, String)>::new()));
        let mock = Router::new()
            .route(
                "/api/internal/users/{user_id}/sessions/{machine_id}",
                axum::routing::delete(mock_disconnect),
            )
            .with_state(DisconnectMock {
                calls: calls.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: format!("http://{addr}"),
            internal_token: "test-token".to_string(),
            web_db_path: path.to_string_lossy().to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: None,
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: crate::config::RelayConfig::disabled(),
        };
        state.web = Arc::new(WebClient::new(&cfg));
        let specs = [
            ("admin-token", root.id, "root", true, "admin-current", "admin-machine"),
            ("admin-token-2", root.id, "root", true, "admin-s2", "admin-machine"),
            ("admin-token-3", root.id, "root", true, "admin-s3", "admin-other-machine"),
            ("bob-token-1", bob.id, "bob", false, "bob-s1", "bob-machine-1"),
            ("bob-token-2", bob.id, "bob", false, "bob-s2", "bob-machine-1"),
            ("bob-token-3", bob.id, "bob", false, "bob-s3", "bob-machine-2"),
        ];
        for (token, user_id, username, is_admin, sid, machine_id) in specs {
            let session = Session {
                id: sid.to_string(),
                user_id,
                username: username.to_string(),
                is_admin,
                cookie: format!("session={token}"),
                machine_id: Some(machine_id.to_string()),
                created_at: now,
                last_seen: now,
            };
            state.sessions.insert(token, &session).await.unwrap();
        }
        let app = router(state.clone());

        // 同一设备还有有效会话时，只删会话不下线该设备的 EasyTier 连接。
        let (status, body) = call(
            &app,
            Method::DELETE,
            &format!("/api/users/{}/sessions/bob-s1", bob.id),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["disconnected"], 0);
        assert_eq!(body["forced_offline"], 0);
        assert!(calls.lock().unwrap().is_empty());

        // 该设备最后一个会话被下线时，才断开其 EasyTier 连接。
        let (status, body) = call(
            &app,
            Method::DELETE,
            &format!("/api/users/{}/sessions/bob-s2", bob.id),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["disconnected"], 1);
        assert_eq!(body["forced_offline"], 1);
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            &[(bob.id, "bob-machine-1".to_string())]
        );

        let (status, body) = call(
            &app,
            Method::POST,
            &format!("/api/users/{}/sessions/revoke-all", bob.id),
            Some("admin-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["revoked"], 1);
        assert_eq!(body["disconnected"], 1);
        assert_eq!(body["forced_offline"], 1);
        assert_eq!(
            calls.lock().unwrap().last(),
            Some(&(bob.id, "bob-machine-2".to_string()))
        );

        // 管理员下线自己的其他会话时，当前会话所在设备必须保持连接。
        let (status, body) = call(
            &app,
            Method::POST,
            &format!("/api/users/{}/sessions/revoke-all", root.id),
            Some("admin-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["revoked"], 2);
        assert_eq!(body["disconnected"], 1);
        assert_eq!(body["forced_offline"], 1);
        let captured = calls.lock().unwrap().clone();
        assert_eq!(captured.len(), 3);
        assert_eq!(
            captured.last(),
            Some(&(root.id, "admin-other-machine".to_string()))
        );
        assert!(state.sessions.get("admin-token").await.unwrap().is_some());
        assert!(!captured.iter().any(|(_, m)| m == "admin-machine"));

        // 客户端自助下线其他会话同样尝试断开连接，但保护当前设备。
        for (token, sid, machine_id) in [
            ("bob-token-self", "bob-self", "bob-machine-3"),
            ("bob-token-other", "bob-other", "bob-machine-4"),
            ("bob-token-same", "bob-same", "bob-machine-3"),
        ] {
            let session = Session {
                id: sid.to_string(),
                user_id: bob.id,
                username: "bob".to_string(),
                is_admin: false,
                cookie: format!("session={token}"),
                machine_id: Some(machine_id.to_string()),
                created_at: now,
                last_seen: now,
            };
            state.sessions.insert(token, &session).await.unwrap();
        }
        let (status, body) = call(
            &app,
            Method::DELETE,
            "/api/client/security/sessions/bob-other",
            Some("bob-token-self"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["disconnected"], 1);
        assert_eq!(body["forced_offline"], 1);
        assert_eq!(
            calls.lock().unwrap().last(),
            Some(&(bob.id, "bob-machine-4".to_string()))
        );
        let (status, body) = call(
            &app,
            Method::DELETE,
            "/api/client/security/sessions",
            Some("bob-token-self"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["revoked"], 1);
        assert_eq!(body["disconnected"], 0);
        assert_eq!(body["forced_offline"], 0);
        assert!(!calls
            .lock()
            .unwrap()
            .iter()
            .any(|(_, machine)| machine == "bob-machine-3"));

        let password_session = Session {
            id: "bob-password-other".to_string(),
            user_id: bob.id,
            username: "bob".to_string(),
            is_admin: false,
            cookie: "session=bob-password-other".to_string(),
            machine_id: Some("bob-machine-5".to_string()),
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("bob-token-password", &password_session)
            .await
            .unwrap();
        let (status, body) = call(
            &app,
            Method::POST,
            "/api/client/security/password",
            Some("bob-token-self"),
            Some(json!({
                "current_password": "bobpass123",
                "new_password": "bobnewpass123"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["revoked"], 1);
        assert_eq!(body["disconnected"], 1);
        assert_eq!(body["forced_offline"], 1);
        assert!(calls
            .lock()
            .unwrap()
            .contains(&(bob.id, "bob-machine-5".to_string())));

        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        let audit_text: String = sqlx::query_scalar(
            "SELECT COALESCE(GROUP_CONCAT(detail, ' '), '') FROM bintier_audit_log",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        for secret in [
            "admin-machine",
            "admin-other-machine",
            "bob-machine-1",
            "bob-machine-2",
            "bob-machine-3",
            "bob-machine-4",
            "bob-machine-5",
        ] {
            assert!(!audit_text.contains(secret), "审计不能包含 {secret}");
        }
        let blocked: Vec<String> = sqlx::query_scalar(
            "SELECT machine_id FROM blocked_devices ORDER BY machine_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            blocked,
            vec![
                "admin-other-machine".to_string(),
                "bob-machine-1".to_string(),
                "bob-machine-2".to_string(),
                "bob-machine-4".to_string(),
                "bob-machine-5".to_string(),
            ]
        );
        drop(pool);
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn forced_offline_blocks_reconnect_until_login_and_preserves_permanent_blocks() {
        let (mut state, path) = test_state().await;
        let root = state.users.create("root", "rootpass123").await.unwrap();
        let bob = state.users.create("bob", "bobpass123").await.unwrap();
        let now = now_secs();
        let calls = Arc::new(std::sync::Mutex::new(Vec::<(i64, String)>::new()));
        let mock = Router::new()
            .route("/api/v1/auth/login", axum::routing::post(mock_web_login))
            .route(
                "/api/v1/blocked-devices",
                axum::routing::get(mock_blocked_devices),
            )
            .route(
                "/api/internal/users/{user_id}/sessions/{machine_id}",
                axum::routing::delete(mock_disconnect),
            )
            .with_state(DisconnectMock {
                calls: calls.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: format!("http://{addr}"),
            internal_token: "test-token".to_string(),
            web_db_path: path.to_string_lossy().to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: None,
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: crate::config::RelayConfig::disabled(),
        };
        state.web = Arc::new(WebClient::new(&cfg));
        let machine_a = "11111111-2222-3333-4444-555555555555";
        let machine_b = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let admin = Session {
            id: "admin-current".to_string(),
            user_id: root.id,
            username: "root".to_string(),
            is_admin: true,
            cookie: "session=admin-current".to_string(),
            machine_id: Some("admin-machine".to_string()),
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("admin-token", &admin).await.unwrap();
        let bob_a = Session {
            id: "bob-a".to_string(),
            user_id: bob.id,
            username: "bob".to_string(),
            is_admin: false,
            cookie: "session=bob-a".to_string(),
            machine_id: Some(machine_a.to_string()),
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("bob-a-token", &bob_a).await.unwrap();
        let bob_observer = Session {
            id: "bob-observer".to_string(),
            user_id: bob.id,
            username: "bob".to_string(),
            is_admin: false,
            cookie: "session=bob-observer".to_string(),
            machine_id: Some("bob-observer-machine".to_string()),
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("bob-observer-token", &bob_observer)
            .await
            .unwrap();
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        // 先写入用户自有的永久封禁，验证后续过滤与重新登录都不会误删。
        sqlx::query(
            "INSERT INTO blocked_devices \
             (user_id, machine_id, hostname, blocked_time, attempt_count, last_attempt_time) \
             VALUES (?1, ?2, 'bob-laptop', '2026-12-15T00:00:00+00:00', 0, NULL)",
        )
        .bind(bob.id)
        .bind(machine_b)
        .execute(&pool)
        .await
        .unwrap();
        let app = router(state.clone());

        // 管理员下线该设备最后一个会话：先写官方设备拒绝，再断开当前连接。
        let (status, kicked) = call(
            &app,
            Method::DELETE,
            &format!("/api/users/{}/sessions/bob-a", bob.id),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{kicked}");
        assert_eq!(kicked["forced_offline"], 1);
        assert_eq!(kicked["disconnected"], 1);
        assert!(!kicked.to_string().contains(machine_a));
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            &[(bob.id, machine_a.to_string())]
        );

        let blocked_count = |machine: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM blocked_devices \
                     WHERE user_id = ?1 AND machine_id = ?2",
                )
                .bind(bob.id)
                .bind(machine)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        assert_eq!(blocked_count(machine_a).await, 1);
        let created_by_control: i64 = sqlx::query_scalar(
            "SELECT created_block FROM bintier_forced_offline \
             WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(bob.id)
        .bind(machine_a)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(created_by_control, 1);

        // 客户端封禁列表只展示用户自己的永久封禁，不把管理员强制下线误报为封禁。
        let (status, blocked) = call(
            &app,
            Method::GET,
            "/api/client/devices/blocked",
            Some("bob-observer-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{blocked}");
        let rows = blocked["blocked"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["hostname"], "Bob 笔记本");
        state
            .sessions
            .remove_by_id(bob.id, "bob-observer")
            .await
            .unwrap();

        // 同一设备重新登录中心后只解除临时拒绝；新的 EasyTier 连接才能恢复。
        let (status, relogin) = call(
            &app,
            Method::POST,
            "/api/session",
            None,
            Some(json!({
                "username": "bob",
                "password": "bobpass123",
                "machine_id": machine_a
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{relogin}");
        assert_eq!(blocked_count(machine_a).await, 0);
        let markers: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_forced_offline \
             WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(bob.id)
        .bind(machine_a)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(markers, 0);

        // 用户主动永久封禁的记录不能被设备重新登录误删。
        assert!(!state
            .device_access
            .enforce_offline(bob.id, machine_b)
            .await
            .unwrap());
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/session",
            None,
            Some(json!({
                "username": "bob",
                "password": "bobpass123",
                "machine_id": machine_b
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(blocked_count(machine_b).await, 1);

        // 禁用在所有设备上写入拒绝；启用只解除本系统创建的临时拒绝。
        let (status, disabled) = call(
            &app,
            Method::POST,
            &format!("/api/users/{}/disable", bob.id),
            Some("admin-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{disabled}");
        assert!(disabled["forced_offline"].as_u64().unwrap() >= 2);
        assert_eq!(blocked_count(machine_a).await, 1);
        assert_eq!(blocked_count(machine_b).await, 1);
        let (status, enabled) = call(
            &app,
            Method::POST,
            &format!("/api/users/{}/enable", bob.id),
            Some("admin-token"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{enabled}");
        assert_eq!(enabled["released_forced_offline"], 1);
        assert_eq!(blocked_count(machine_a).await, 0);
        assert_eq!(blocked_count(machine_b).await, 1);

        let response_text = format!("{kicked}{disabled}{enabled}");
        assert!(!response_text.contains(machine_a));
        assert!(!response_text.contains(machine_b));
        let audit_text: String = sqlx::query_scalar(
            "SELECT COALESCE(GROUP_CONCAT(detail, ' '), '') FROM bintier_audit_log",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(!audit_text.contains(machine_a));
        assert!(!audit_text.contains(machine_b));
        drop(pool);
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn admin_console_responses_use_opaque_refs_and_scrub_sensitive_fields() {
        let (state, path) = test_state().await;
        let admin_machine = "11111111-2222-3333-4444-555555555555";
        let member_machine = "bbbbbbbb-cccc-dddd-eeee-ffffffffffff";
        let now = now_secs();
        let admin = Session {
            id: "admin-console".to_string(),
            user_id: 1,
            username: "root".to_string(),
            is_admin: true,
            cookie: "session=admin".to_string(),
            machine_id: Some(admin_machine.to_string()),
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("admin-token", &admin)
            .await
            .unwrap();

        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        for sql in [
            "ALTER TABLE network_members ADD COLUMN hostname_override TEXT",
            "ALTER TABLE network_members ADD COLUMN credential_id TEXT",
            "ALTER TABLE network_members ADD COLUMN create_time TEXT",
            "CREATE TABLE network_credentials (user_id INTEGER, network_id TEXT, \
             credential_id TEXT, expiry_unix INTEGER, reusable INTEGER)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query(
            "INSERT INTO devices VALUES \
             (1, ?1, 'admin-pc', '管理员电脑', '2.7.1', 'Linux', \
              'tcp://10.9.9.9:11010', '2026-12-15 10:00:00'), \
             (1, ?2, 'member-pc', '成员电脑', '2.7.1', 'Windows', \
              'tcp://10.8.8.8:11010', '2026-12-15 09:00:00')",
        )
        .bind(admin_machine)
        .bind(member_machine)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO networks VALUES \
             (1, 'room-private', '研发房间', 'room-private', 'manual', \
              '10.144.1.0/24', 1, '2026-12-15', \
              '[\"tcp://relay.internal:11010\"]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO network_members \
             (user_id, network_id, id, device_id, hostname, virtual_ipv4, \
              allocated_ipv4, credential_id, create_time) \
             VALUES (1, 'room-private', 'member-1', ?1, 'member-pc', \
                     '10.144.1.8', '10.144.1.8', 'credential-secret-id', '2026-12-15')",
        )
        .bind(member_machine)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO network_credentials VALUES \
             (1, 'room-private', 'credential-secret-id', 1893456000, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        drop(pool);

        state
            .audit
            .log(
                1,
                "root",
                "network.member.add",
                Some(member_machine),
                Some("tcp://10.9.9.9:11010 credential-secret-id"),
                "ok",
            )
            .await;

        let app = router(state.clone());
        let (status, servers) =
            call(&app, Method::GET, "/api/servers", Some("admin-token"), None).await;
        assert_eq!(status, StatusCode::OK);
        let servers_text = servers.to_string();
        for secret in [
            admin_machine,
            member_machine,
            "10.9.9.9",
            "10.8.8.8",
            "client_url",
            "machine_id",
        ] {
            assert!(!servers_text.contains(secret), "节点响应不能包含 {secret}");
        }
        assert!(servers.as_array().unwrap()[0].get("device_ref").is_some());
        assert!(servers
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["current"] == true));

        let (status, detail) = call(
            &app,
            Method::GET,
            "/api/networks/room-private",
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let detail_text = detail.to_string();
        assert!(!detail_text.contains("peer_urls"));
        assert!(!detail_text.contains("relay.internal"));
        assert!(!detail_text.contains("network_secret"));

        let (status, members) = call(
            &app,
            Method::GET,
            "/api/networks/room-private/members",
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let members_text = members.to_string();
        assert!(!members_text.contains(member_machine));
        assert!(!members_text.contains("device_id"));
        assert!(!members_text.contains("credential_id"));
        assert!(members["members"][0].get("member_ref").is_some());

        let (status, credentials) = call(
            &app,
            Method::GET,
            "/api/networks/room-private/credentials",
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let credentials_text = credentials.to_string();
        assert!(!credentials_text.contains("credential-secret-id"));
        assert!(!credentials_text.contains("credential_id"));
        assert!(credentials["credentials"][0]
            .get("credential_ref")
            .is_some());

        let (status, audit) =
            call(&app, Method::GET, "/api/audit", Some("admin-token"), None).await;
        assert_eq!(status, StatusCode::OK);
        let audit_text = audit.to_string();
        assert!(!audit_text.contains(member_machine));
        assert!(!audit_text.contains("10.9.9.9"));
        assert!(!audit_text.contains("credential-secret-id"));
        assert!(audit_text.contains("[device]"));
        assert!(audit_text.contains("[redacted]"));

        let runtime = json!({
            "info": {"map": {
                "room-private": {"running": true, "listeners": ["tcp://10.9.9.9:11010"]}
            }}
        });
        let safe = admin_server_rooms(&runtime);
        assert_eq!(safe["instances"][0]["running"], true);
        assert!(!safe.to_string().contains("listeners"));
        assert!(!safe.to_string().contains("10.9.9.9"));

        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn request_ids_are_generated_and_metrics_hide_identifiers() {
        let (state, path) = test_state().await;
        let app = router(state.clone());
        let (status, headers, _) = call_raw(
            &app,
            Method::GET,
            "/api/health",
            None,
            &[("x-request-id", "attacker-controlled")],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let first = headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        assert_ne!(first, "attacker-controlled");
        assert!(uuid::Uuid::parse_str(&first).is_ok());
        let (_, headers, _) =
            call_raw(&app, Method::GET, "/api/health", None, &[], None).await;
        let second = headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        assert_ne!(first, second);

        let (status, _, _) =
            call_raw(&app, Method::GET, "/metrics", None, &[], None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let machine = "11111111-2222-3333-4444-555555555555";
        call_raw(
            &app,
            Method::GET,
            &format!("/api/client/devices/{machine}"),
            None,
            &[],
            None,
        )
        .await;
        let (status, headers, body) = call_raw(
            &app,
            Method::GET,
            "/metrics",
            Some("test-metrics-token"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .starts_with("text/plain"));
        assert!(body.contains(
            "control_api_http_requests_total{method=\"GET\",route=\"/api/health\",status=\"200\"}"
        ));
        assert!(body.contains("control_api_uptime_seconds"));
        assert!(body.contains("route=\"/api/client/devices/{machine_id}\""));
        assert!(!body.contains(machine), "指标不能包含真实 machine_id");
        assert!(!body.contains("attacker-controlled"));
        assert!(!body.contains("route=\"/metrics\""), "抓取自身不应计数");
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn metrics_accept_current_and_previous_tokens_during_rotation() {
        let (mut state, path) = test_state().await;
        state.metrics_token_previous = Some("old-metrics-token".to_string());
        let app = router(state.clone());

        for token in ["test-metrics-token", "old-metrics-token"] {
            let (status, _, body) =
                call_raw(&app, Method::GET, "/metrics", Some(token), &[], None).await;
            assert_eq!(status, StatusCode::OK);
            assert!(body.contains("control_api_uptime_seconds"));
            assert!(!body.contains(token));
        }

        let (status, _, body) = call_raw(
            &app,
            Method::GET,
            "/metrics",
            Some("invalid-metrics-token"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(!body.contains("test-metrics-token"));
        assert!(!body.contains("old-metrics-token"));
        assert!(!body.contains("invalid-metrics-token"));

        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn security_headers_are_applied_to_success_and_error_responses() {
        let (state, path) = test_state().await;
        let app = router(state.clone());
        for (method, uri) in [
            (Method::GET, "/api/health"),
            (Method::GET, "/api/client/networks"),
            (Method::GET, "/api/does-not-exist"),
        ] {
            let (_, headers, _) = call_raw(&app, method, uri, None, &[], None).await;
            assert_eq!(
                headers
                    .get(header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some("no-store"),
                "{uri}"
            );
            assert_eq!(
                headers
                    .get(header::X_CONTENT_TYPE_OPTIONS)
                    .and_then(|v| v.to_str().ok()),
                Some("nosniff"),
                "{uri}"
            );
            assert_eq!(
                headers
                    .get("referrer-policy")
                    .and_then(|v| v.to_str().ok()),
                Some("no-referrer"),
                "{uri}"
            );
            assert_eq!(
                headers
                    .get(header::X_FRAME_OPTIONS)
                    .and_then(|v| v.to_str().ok()),
                Some("DENY"),
                "{uri}"
            );
            assert_eq!(
                headers
                    .get("cross-origin-resource-policy")
                    .and_then(|v| v.to_str().ok()),
                Some("same-origin"),
                "{uri}"
            );
            assert!(headers
                .get("content-security-policy")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .contains("frame-ancestors 'none'"));
        }
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn cors_is_disabled_by_default_and_limited_to_configured_origins() {
        let preflight_headers = [
            ("origin", "https://admin.example.com"),
            ("access-control-request-method", "POST"),
            ("access-control-request-headers", "authorization,content-type"),
        ];
        let (state, path) = test_state().await;
        let app = router(state.clone());
        let (_, headers, _) = call_raw(
            &app,
            Method::OPTIONS,
            "/api/session",
            None,
            &preflight_headers,
            None,
        )
        .await;
        assert!(headers.get("access-control-allow-origin").is_none());
        let (_, headers, _) = call_raw(
            &app,
            Method::GET,
            "/api/health",
            None,
            &[("origin", "https://admin.example.com")],
            None,
        )
        .await;
        assert!(headers.get("access-control-allow-origin").is_none());
        drop(app);

        let mut state_allowed = state.clone();
        state_allowed.cors_origins = vec!["https://admin.example.com".to_string()];
        let app = router(state_allowed);
        let (status, headers, _) = call_raw(
            &app,
            Method::OPTIONS,
            "/api/session",
            None,
            &preflight_headers,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            headers
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some("https://admin.example.com")
        );
        let (_, headers, _) = call_raw(
            &app,
            Method::GET,
            "/api/health",
            None,
            &[("origin", "https://admin.example.com")],
            None,
        )
        .await;
        assert_eq!(
            headers
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some("https://admin.example.com")
        );
        let (_, headers, _) = call_raw(
            &app,
            Method::GET,
            "/api/health",
            None,
            &[("origin", "https://evil.example.com")],
            None,
        )
        .await;
        assert!(headers.get("access-control-allow-origin").is_none());
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn oversized_request_bodies_are_rejected() {
        let (state, path) = test_state().await;
        let app = router(state.clone());
        let huge = "a".repeat(super::MAX_REQUEST_BODY_BYTES + 1024);
        let (status, _, _) = call_raw(
            &app,
            Method::POST,
            "/api/session",
            None,
            &[],
            Some(json!({ "username": huge, "password": "x" })),
        )
        .await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn readiness_checks_database_and_upstream_without_leaking_addresses() {
        let (mut state, path) = test_state().await;
        let app = router(state.clone());
        let (status, _, body) =
            call_raw(&app, Method::GET, "/api/ready", None, &[], None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["checks"]["database"], true);
        assert_eq!(parsed["checks"]["easytier_web"], false);
        assert!(!body.contains("127.0.0.1"));
        assert!(!body.contains("test-token"));
        drop(app);

        let mock = Router::new().route(
            "/api/internal/sessions",
            get(|| async { Json(json!([])) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: format!("http://{addr}"),
            internal_token: "test-token".to_string(),
            web_db_path: path.to_string_lossy().to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: None,
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: crate::config::RelayConfig::disabled(),
        };
        state.web = Arc::new(WebClient::new(&cfg));
        let app = router(state.clone());
        let (status, _, body) =
            call_raw(&app, Method::GET, "/api/ready", None, &[], None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["version"], "b1.0.0");
        assert_eq!(parsed["checks"]["database"], true);
        assert_eq!(parsed["checks"]["easytier_web"], true);
        assert!(!body.contains("127.0.0.1"));
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn graceful_shutdown_signal_closes_active_sse_streams() {
        let (mut state, path) = test_state().await;
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        state.shutdown = Some(shutdown_rx);
        let now = now_secs();
        let session = Session {
            id: "sse-shutdown".to_string(),
            user_id: 7,
            username: "alice".to_string(),
            is_admin: false,
            cookie: "session=secret".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state
            .sessions
            .insert("sse-shutdown-token", &session)
            .await
            .unwrap();
        let app = router(state.clone());
        let req = Request::builder()
            .method(Method::GET)
            .uri("/api/client/events")
            .header("authorization", "Bearer sse-shutdown-token")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let mut stream = response.into_body().into_data_stream();
        let first = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
            .await
            .expect("ready 帧超时")
            .expect("流提前结束")
            .unwrap();
        assert!(String::from_utf8_lossy(&first).contains("event: ready"));
        shutdown_tx.send(true).unwrap();
        let end = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
            .await
            .expect("停机后 SSE 流未关闭");
        assert!(end.is_none());
        drop(stream);
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn audit_export_is_admin_only_and_redacted() {
        let (state, path) = test_state().await;
        let now = now_secs();
        let admin = Session {
            id: "admin-export".to_string(),
            user_id: 1,
            username: "root".to_string(),
            is_admin: true,
            cookie: "session=admin".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("admin-token", &admin).await.unwrap();
        let machine = "11111111-2222-3333-4444-555555555555";
        for (action, resource, detail) in [
            ("device.disconnect", machine, "tcp://10.9.9.9:11010"),
            ("=cmd", "room-1", "self:11111111-2222-3333-4444-555555555555"),
            ("network.create", "room-2", "普通中文"),
        ] {
            state
                .audit
                .log(1, "root", action, Some(resource), Some(detail), "ok")
                .await;
        }
        let app = router(state.clone());
        let (status, _, _) =
            call_raw(&app, Method::GET, "/api/audit/export", None, &[], None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, headers, body) = call_raw(
            &app,
            Method::GET,
            "/api/audit/export?format=csv&limit=2",
            Some("admin-token"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .starts_with("text/csv"));
        assert!(headers
            .get(header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .contains("attachment"));
        assert_eq!(
            headers.get("x-audit-truncated").and_then(|v| v.to_str().ok()),
            Some("true")
        );
        assert!(body.starts_with("id,ts,actor_id,actor,action,resource,detail,result\n"));
        assert!(body.contains("'=cmd"));
        assert!(body.contains("[device]"));
        assert!(body.contains("[redacted]"));
        assert!(!body.contains(machine));
        assert!(!body.contains("10.9.9.9"));

        let (status, headers, body) = call_raw(
            &app,
            Method::GET,
            "/api/audit/export?format=jsonl",
            Some("admin-token"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .starts_with("application/x-ndjson"));
        for line in body.lines().filter(|l| !l.trim().is_empty()) {
            let value: Value = serde_json::from_str(line).unwrap();
            assert!(value.get("id").is_some());
            assert!(!line.contains(machine));
        }

        let (status, _, _) = call_raw(
            &app,
            Method::GET,
            "/api/audit/export?from=2025-13-40",
            Some("admin-token"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn audit_csv_and_scrub_helpers_are_safe() {
        assert_eq!(csv_safe("普通中文"), "普通中文");
        assert_eq!(csv_safe("a,b"), "\"a,b\"");
        assert_eq!(csv_safe("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_safe("=HYPERLINK(1)"), "'=HYPERLINK(1)");
        assert_eq!(
            scrub_audit_text("tcp://10.9.9.9:11010 self:11111111-2222-3333-4444-555555555555"),
            "[redacted] self:[device]"
        );
        assert_eq!(scrub_audit_text("演示房间"), "演示房间");
        assert!(valid_audit_date("2026-12-15"));
        assert!(!valid_audit_date("2026-13-15"));
        assert!(valid_audit_time("23:59:59"));
        assert!(!valid_audit_time("24:00:00"));
    }

    #[tokio::test]
    async fn sse_streams_revision_hints_and_closes_on_logout() {
        let (state, path) = test_state().await;
        let now = now_secs();
        let session = Session {
            id: "sse-s1".to_string(),
            user_id: 7,
            username: "alice".to_string(),
            is_admin: false,
            cookie: "session=secret".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("sse-token", &session).await.unwrap();
        let app = router(state.clone());
        let req = Request::builder()
            .method(Method::GET)
            .uri("/api/client/events")
            .header("authorization", "Bearer sse-token")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .starts_with("text/event-stream"));
        assert_eq!(
            response
                .headers()
                .get("x-accel-buffering")
                .and_then(|v| v.to_str().ok()),
            Some("no")
        );
        assert!(response.headers().get("x-request-id").is_some());
        assert!(state.metrics.render(None).contains("control_api_sse_connections 1"));

        let mut stream = response.into_body().into_data_stream();
        let first = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
            .await
            .expect("ready 帧超时")
            .expect("流提前结束")
            .unwrap();
        let first = String::from_utf8_lossy(&first);
        assert!(first.contains("event: ready"), "{first}");

        state.events.publish(7, EventKind::Friends);
        let chunk = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
            .await
            .expect("事件帧超时")
            .expect("流提前结束")
            .unwrap();
        let chunk = String::from_utf8_lossy(&chunk);
        assert!(chunk.contains("event: friends"), "{chunk}");
        assert!(chunk.contains("\"revision\":1"), "{chunk}");
        for secret in ["sse-token", "session=secret", "alice"] {
            assert!(!chunk.contains(secret), "SSE 帧不能包含 {secret}");
        }

        // 退出登录应立即结束流。
        let (status, _, _) = call_raw(
            &app,
            Method::DELETE,
            "/api/session",
            Some("sse-token"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let chunk = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
            .await
            .expect("session 帧超时")
            .expect("流提前结束")
            .unwrap();
        let chunk = String::from_utf8_lossy(&chunk);
        assert!(chunk.contains("event: session"), "{chunk}");
        assert!(chunk.contains("revoked"), "{chunk}");
        let end = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
            .await
            .expect("EOF 超时");
        assert!(end.is_none(), "会话结束后流应关闭");
        drop(stream);
        tokio::task::yield_now().await;
        assert_eq!(state.events.subscriber_count(7), 0);
        assert!(state.metrics.render(None).contains("control_api_sse_connections 0"));
        drop(app);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn room_changes_notify_shared_participants_and_presence_changes_only_relevant_rooms() {
        let (state, path) = test_state().await;
        {
            let pool = state.central.pool();
            sqlx::query(
                "INSERT OR IGNORE INTO users (id, username, password) VALUES \
                 (1, 'alice', ''), (2, 'bob', ''), (3, 'carol', ''), (4, 'dave', '')",
            )
            .execute(pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO bintier_room_shares \
                 (share_id, owner_user_id, network_id, friend_user_id, machine_id, \
                  state, access, created_at, updated_at) \
                 VALUES ('share-connect', 1, 'room-1', 2, 'm2', 'active', 'connect', 0, 0), \
                        ('share-view', 1, 'room-1', 3, 'm3', 'active', 'view', 0, 0), \
                        ('share-revoked', 1, 'room-1', 4, 'm4', 'revoked', 'connect', 0, 0)",
            )
            .execute(pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO network_members (user_id, network_id, device_id) \
                 VALUES (1, 'room-1', 'owner-pc')",
            )
            .execute(pool)
            .await
            .unwrap();
        }
        let (guard1, mut rx1) = state.events.subscribe(1, "s1".into()).unwrap();
        let (guard2, mut rx2) = state.events.subscribe(2, "s2".into()).unwrap();
        let (guard3, mut rx3) = state.events.subscribe(3, "s3".into()).unwrap();
        let (guard4, mut rx4) = state.events.subscribe(4, "s4".into()).unwrap();

        publish_room_changed(&state, 1, "room-1", &[]).await;
        for rx in [&mut rx1, &mut rx2, &mut rx3] {
            let event = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
                .await
                .expect("成员变化事件超时")
                .unwrap();
            assert!(matches!(
                event,
                crate::events::BusEvent::Change {
                    kind: EventKind::Rooms,
                    ..
                }
            ));
        }
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(80), rx4.recv())
                .await
                .is_err(),
            "已撤销共享不接收成员变化事件"
        );

        let empty = std::collections::HashSet::new();
        let owner_online: std::collections::HashSet<String> =
            ["owner-pc".to_string()].into_iter().collect();
        assert_eq!(
            changed_online_machines(&empty, &owner_online),
            vec!["owner-pc".to_string()]
        );
        publish_presence_changes(&state, &empty, &owner_online).await;
        for rx in [&mut rx1, &mut rx2, &mut rx3] {
            let event = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
                .await
                .expect("在线状态事件超时")
                .unwrap();
            assert!(matches!(
                event,
                crate::events::BusEvent::Change {
                    kind: EventKind::Rooms,
                    ..
                }
            ));
        }
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(80), rx4.recv())
                .await
                .is_err(),
            "已撤销共享不接收在线状态事件"
        );

        // 共享成员上线同样命中房间；与任何房间无关的设备变化不触发通知。
        let both_online: std::collections::HashSet<String> = ["owner-pc", "m2"]
            .into_iter()
            .map(String::from)
            .collect();
        publish_presence_changes(&state, &owner_online, &both_online).await;
        for rx in [&mut rx1, &mut rx2, &mut rx3] {
            let event = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
                .await
                .expect("共享成员在线状态事件超时")
                .unwrap();
            assert!(matches!(
                event,
                crate::events::BusEvent::Change {
                    kind: EventKind::Rooms,
                    ..
                }
            ));
        }
        let mut with_unrelated = both_online.clone();
        with_unrelated.insert("unrelated-device".to_string());
        publish_presence_changes(&state, &both_online, &with_unrelated).await;
        for rx in [&mut rx1, &mut rx2, &mut rx3, &mut rx4] {
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(80), rx.recv())
                    .await
                    .is_err(),
                "无关设备上下线不应触发通知"
            );
        }

        drop(guard1);
        drop(guard2);
        drop(guard3);
        drop(guard4);
        drop(rx1);
        drop(rx2);
        drop(rx3);
        drop(rx4);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn persisted_session_works_across_router_rebuild_and_expires() {
        let (state, path) = test_state().await;
        let now = now_secs();
        let session = Session {
            id: "s1".to_string(),
            user_id: 7,
            username: "alice".to_string(),
            is_admin: false,
            cookie: "session=secret".to_string(),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert("token-1", &session).await.unwrap();
        let app = router(state.clone());
        let (status, body) = call(
            &app,
            Method::GET,
            "/api/client/security",
            Some("token-1"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let text = body.to_string();
        assert!(!text.contains("session=secret"), "响应不能带官方 cookie");
        assert!(!text.contains("token-1"), "响应不能带 Bearer 令牌");

        // 同一存储上重建 router，等价于进程重启后的新路由。
        let restarted = router(state.clone());
        let (status, _) = call(
            &restarted,
            Method::GET,
            "/api/client/security",
            Some("token-1"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let expired = Session {
            id: "s2".to_string(),
            created_at: now - crate::sessions::SESSION_MAX_SECS - 1,
            ..session
        };
        state.sessions.insert("token-2", &expired).await.unwrap();
        let (status, _) = call(
            &restarted,
            Method::GET,
            "/api/client/security",
            Some("token-2"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        drop(app);
        drop(restarted);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn room_cidrs_skip_taken_segments() {
        let used = vec!["10.144.1.0/24".to_string(), "10.144.2.0/24".to_string()];
        assert_eq!(next_room_cidr(&used).as_deref(), Some("10.144.3.0/24"));
        assert_eq!(next_room_cidr(&[]).as_deref(), Some("10.144.1.0/24"));
    }

    #[test]
    fn room_cidrs_avoid_overlapping_prefixes() {
        // 管理台建了 /16：整个 10.144.0.0/16 都已被占用。
        let used = vec!["10.144.0.0/16".to_string()];
        assert_eq!(next_room_cidr(&used), None);
        // 一个更小的前缀落在候选 /24 里，同样算重叠。
        let used = vec!["10.144.1.128/25".to_string()];
        assert_eq!(next_room_cidr(&used).as_deref(), Some("10.144.2.0/24"));
        // 非法条目忽略，不影响分配。
        let used = vec!["not-a-cidr".to_string(), "10.144.1.0/24".to_string()];
        assert_eq!(next_room_cidr(&used).as_deref(), Some("10.144.2.0/24"));
    }

    #[test]
    fn room_names_are_ascii_and_unique() {
        let a = room_network_name("研发 房间");
        let b = room_network_name("研发 房间");
        assert_ne!(a, b, "网络名必须唯一");
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        assert!(a.starts_with("room-"));
        assert!(room_network_name("E2E Room").starts_with("e2e-room-"));
    }

    #[test]
    fn machine_id_is_validated() {
        assert!(validate_machine_id("24d7328f-fa99-4483-b586-a680182468ac").is_ok());
        assert!(validate_machine_id("").is_err());
        assert!(validate_machine_id("bad id").is_err());
        assert!(validate_machine_id("../../etc").is_err());
    }

    #[test]
    fn room_id_is_validated_before_url_use() {
        assert!(validate_room_id("4abcf8d1-3c72-46f0-9589-9816117f15f3").is_ok());
        assert!(validate_room_id("").is_err());
        assert!(validate_room_id("../users/1").is_err());
        assert!(validate_room_id("a?b=c").is_err());
    }

    #[test]
    fn network_hostname_keeps_unicode_and_strips_controls() {
        assert_eq!(network_hostname(" 研发-张三 "), "研发-张三");
        assert_eq!(network_hostname("a\u{0}b\nc"), "abc");
        assert_eq!(network_hostname("   "), "");
    }

    #[test]
    fn room_secret_is_long_and_unique() {
        let a = room_secret();
        assert_eq!(a.len(), 64);
        assert_ne!(a, room_secret());
    }

    #[test]
    fn room_display_name_is_trimmed_and_bounded() {
        assert_eq!(
            normalized_room_display_name("  研发 房间 ").ok().as_deref(),
            Some("研发 房间")
        );
        assert!(normalized_room_display_name("").is_err());
        assert!(normalized_room_display_name("   ").is_err());
        assert!(normalized_room_display_name("a\u{0}b").is_err());
        assert!(normalized_room_display_name(&"房".repeat(40)).is_ok());
        assert!(normalized_room_display_name(&"房".repeat(41)).is_err());
    }

    #[test]
    fn member_key_only_accepts_device_entries() {
        // 大写 UUID 统一成小写规范形式。
        let id = member_device_id("device:4ABCF8D1-3C72-46F0-9589-9816117F15F3").ok();
        assert_eq!(id.as_deref(), Some("4abcf8d1-3c72-46f0-9589-9816117f15f3"));
        // 共享成员必须走撤销共享，不能被当作官方设备移出。
        assert!(member_device_id("share:abc").is_err());
        assert!(member_device_id("device:not-a-uuid").is_err());
        assert!(member_device_id("").is_err());
    }

    #[test]
    fn share_id_only_accepts_uuid_shape() {
        assert!(validated_share_id("4abcf8d1-3c72-46f0-9589-9816117f15f3").is_ok());
        assert!(validated_share_id("share:abc").is_err());
        assert!(validated_share_id("../../etc/passwd").is_err());
        assert!(validated_share_id("").is_err());
        // 只检查长度和字符集不够：连字符位置不对、无分隔的 36 位串都要拒绝。
        assert!(validated_share_id("------------------------------------").is_err());
        assert!(validated_share_id("4abcf8d13c7246f095899816117f15f3abcd").is_err());
        assert!(validated_share_id("4abcf8d13-c72-46f0-9589-9816117f15f3").is_err());
    }

    #[test]
    fn room_rename_payload_preserves_settings_and_hides_secret() {
        let current = json!({
            "display_name": "旧名字",
            "network_name": "room-a",
            "networking_method": "manual",
            "peer_urls": ["tcp://relay.example.com:11010"],
            "virtual_cidr": "10.144.1.0/24",
            "secure_mode": false,
            "network_secret": "must-not-appear"
        });
        let payload = room_rename_payload(&current, "新名字");
        assert_eq!(
            payload.pointer("/settings/display_name"),
            Some(&json!("新名字"))
        );
        assert_eq!(
            payload.pointer("/settings/network_name"),
            Some(&json!("room-a"))
        );
        assert_eq!(
            payload.pointer("/settings/networking_method"),
            Some(&json!("manual"))
        );
        assert_eq!(
            payload.pointer("/settings/peer_urls/0"),
            Some(&json!("tcp://relay.example.com:11010"))
        );
        assert_eq!(
            payload.pointer("/settings/virtual_cidr"),
            Some(&json!("10.144.1.0/24"))
        );
        assert_eq!(
            payload.pointer("/settings/secure_mode"),
            Some(&json!(false))
        );
        assert_eq!(payload.get("network_secret"), Some(&Value::Null));
        assert!(!payload.to_string().contains("must-not-appear"));
    }

    #[test]
    fn room_rename_payload_uses_standard_encryption() {
        let current = json!({
            "display_name": "旧房间",
            "network_name": "room-a",
            "networking_method": "Manual",
            "peer_urls": [],
            "virtual_cidr": "10.144.1.0/24",
            "secure_mode": true
        });
        let payload = room_rename_payload(&current, "新名字");
        assert_eq!(
            payload.pointer("/settings/secure_mode"),
            Some(&json!(false))
        );
    }

    #[test]
    fn room_rotate_payload_keeps_settings_and_replaces_secret() {
        let current = json!({
            "display_name": "研发房间",
            "network_name": "room-a",
            "networking_method": "manual",
            "peer_urls": ["tcp://relay.example.com:11010"],
            "virtual_cidr": "10.144.1.0/24",
            "secure_mode": true
        });
        let payload = room_rotate_payload(&current, "new-secret-value");
        assert_eq!(
            payload.pointer("/settings/display_name"),
            Some(&json!("研发房间"))
        );
        assert_eq!(
            payload.pointer("/settings/peer_urls/0"),
            Some(&json!("tcp://relay.example.com:11010"))
        );
        assert_eq!(
            payload.get("network_secret"),
            Some(&json!("new-secret-value"))
        );
        assert_eq!(
            payload.pointer("/settings/secure_mode"),
            Some(&json!(false))
        );
    }

    #[test]
    fn service_input_is_validated() {
        let base = || ClientServiceReq {
            network_id: "4abcf8d1-3c72-46f0-9589-9816117f15f3".into(),
            name: "NAS 管理页".into(),
            kind: "http".into(),
            host: "10.144.1.5".into(),
            port: 80,
            username: String::new(),
            note: "家里的 NAS".into(),
        };
        assert!(validated_service_input(base()).is_ok());
        assert!(validated_service_input(ClientServiceReq {
            name: "  ".into(),
            ..base()
        })
        .is_err());
        assert!(validated_service_input(ClientServiceReq {
            kind: "ftp".into(),
            ..base()
        })
        .is_err());
        assert!(validated_service_input(ClientServiceReq {
            host: "http://10.144.1.5/path".into(),
            ..base()
        })
        .is_err());
        assert!(validated_service_input(ClientServiceReq {
            port: 0,
            ..base()
        })
        .is_err());
        assert!(validated_service_input(ClientServiceReq {
            kind: "custom".into(),
            port: 0,
            ..base()
        })
        .is_ok());
        assert!(validated_service_input(ClientServiceReq {
            username: "ops@host".into(),
            ..base()
        })
        .is_err());
        assert!(validated_service_input(ClientServiceReq {
            note: "备".repeat(201),
            ..base()
        })
        .is_err());
        assert!(validated_service_input(ClientServiceReq {
            network_id: "../other".into(),
            ..base()
        })
        .is_err());
    }

    #[test]
    fn service_hosts_and_ids_are_strict() {
        assert!(valid_service_host("10.144.1.5"));
        assert!(valid_service_host("nas.home"));
        assert!(!valid_service_host(""));
        assert!(!valid_service_host("http://nas"));
        assert!(!valid_service_host("nas:445"));
        assert!(!valid_service_host("-nas"));
        assert!(!valid_service_host("nas..home"));
        assert!(canonical_service_id("4ABCF8D1-3C72-46F0-9589-9816117F15F3").is_ok());
        assert!(canonical_service_id("../services/1").is_err());
    }

    #[test]
    fn upstream_room_errors_keep_actionable_statuses() {
        let status = |s: u16| {
            upstream_room_error(crate::easytier::WebError::Status {
                status: s,
                body: String::new(),
            })
            .status
        };
        assert_eq!(status(401), StatusCode::UNAUTHORIZED);
        assert_eq!(status(403), StatusCode::FORBIDDEN);
        assert_eq!(status(404), StatusCode::NOT_FOUND);
        assert_eq!(status(400), StatusCode::BAD_REQUEST);
        assert_eq!(status(500), StatusCode::BAD_GATEWAY);
    }

    #[test]
    fn share_access_only_accepts_known_levels() {
        assert_eq!(validated_share_access("connect").ok(), Some("connect"));
        assert_eq!(validated_share_access(" view ").ok(), Some("view"));
        assert_eq!(
            validated_share_access("readonly").err().map(|e| e.status),
            Some(StatusCode::BAD_REQUEST)
        );
    }

    #[test]
    fn password_errors_are_form_errors_not_auth_failures() {
        use crate::users::UserError;
        // 401 会被客户端当成会话失效并踢回登录页；改密码填错旧密码必须是 400。
        assert_eq!(
            password_error(UserError::BadCredentials).status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            password_error(UserError::InvalidPassword).status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            password_error(UserError::PasswordUnchanged).status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            password_error(UserError::Db(sqlx::Error::RowNotFound)).status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    async fn seed_session(
        state: &AppState,
        token: &str,
        user_id: i64,
        username: &str,
        is_admin: bool,
    ) {
        let now = now_secs();
        let session = Session {
            id: format!("sess-{token}"),
            user_id,
            username: username.to_string(),
            is_admin,
            cookie: format!("session={token}"),
            machine_id: None,
            created_at: now,
            last_seen: now,
        };
        state.sessions.insert(token, &session).await.unwrap();
    }

    async fn enable_relay_for_test(
        state: &mut AppState,
        path: &std::path::Path,
        port_start: u16,
    ) -> RelayConfig {
        enable_relay_with_capability_for_test(state, path, port_start, true).await
    }

    async fn enable_relay_with_capability_for_test(
        state: &mut AppState,
        path: &std::path::Path,
        port_start: u16,
        traffic_limits_enabled: bool,
    ) -> RelayConfig {
        let db = path.to_string_lossy().to_string();
        let config = RelayConfig {
            enabled: true,
            traffic_limits_enabled,
            bind_host: "127.0.0.1".to_string(),
            public_host: "relay.test.invalid".to_string(),
            port_start,
            port_end: port_start.saturating_add(20),
        };
        let relay_store = Arc::new(RelayStore::open(&db).await.unwrap());
        state.relay_store = relay_store.clone();
        state.relay_config = config.clone();
        state.server_groups = Arc::new(
            ServerGroupStore::open_with_relay(&db, relay_store, config.clone())
                .await
                .unwrap(),
        );
        config
    }

    fn tier_body_without_traffic(name: &str) -> Value {
        json!({
            "name": name,
            "description": "受管数据面测试",
            "max_owned_rooms": 5,
            "max_room_members": 10,
            "allow_all_server_groups": true,
            "server_group_ids": []
        })
    }

    #[tokio::test]
    async fn traffic_tier_requires_enabled_relay_and_expiry_restores_direct_peers() {
        let (mut state, path) = test_state().await;
        let dsn = format!("sqlite://{}?mode=rwc", path.display());
        let pool = sqlx::SqlitePool::connect(&dsn).await.unwrap();
        sqlx::query(
            "INSERT INTO users (id, username, password) VALUES (2, 'alice', 'test-only')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, \
                networking_method, virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (2, 'room-traffic', '受管房间', 'room-traffic', 'Manual', \
                '10.145.1.0/24', 1, '1', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let node = state
            .server_groups
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let group = state
            .server_groups
            .create_group("受管节点组", "", &[node.node_id.clone()])
            .await
            .unwrap();
        state
            .server_groups
            .bind_room(2, "room-traffic", &group.group_id)
            .await
            .unwrap();
        seed_session(&state, "admin-token", 99, "root", true).await;

        let disabled_app = router(state.clone());
        let mut disabled_body = tier_body_without_traffic("Pro");
        disabled_body["upload_bps"] = json!(65_536);
        let (status, body) = call(
            &disabled_app,
            Method::PATCH,
            "/api/user-tiers/pro",
            Some("admin-token"),
            Some(disabled_body),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("未启用受管中继"));
        assert!(state
            .user_tiers
            .tier("pro")
            .await
            .unwrap()
            .upload_bps
            .is_none());

        enable_relay_with_capability_for_test(&mut state, &path, 45_000, false).await;
        let unverified_app = router(state.clone());
        let mut unverified_body = tier_body_without_traffic("Pro");
        unverified_body["upload_bps"] = json!(65_536);
        let (status, body) = call(
            &unverified_app,
            Method::PATCH,
            "/api/user-tiers/pro",
            Some("admin-token"),
            Some(unverified_body),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("尚未验证"));
        let (status, capability) = call(
            &unverified_app,
            Method::GET,
            "/api/user-tiers",
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{capability}");
        assert_eq!(
            capability["capabilities"]["traffic_limits"]["available"],
            false
        );
        assert_eq!(
            capability["capabilities"]["traffic_limits"]["gateway_enabled"],
            true
        );
        assert_eq!(
            capability["capabilities"]["traffic_limits"]["enforcement_verified"],
            false
        );

        enable_relay_for_test(&mut state, &path, 45_000).await;
        let app = router(state.clone());
        let mut invalid_body = tier_body_without_traffic("Pro");
        invalid_body["quota_bytes"] = json!(1_000_000);
        let (status, body) = call(
            &app,
            Method::PATCH,
            "/api/user-tiers/pro",
            Some("admin-token"),
            Some(invalid_body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

        let mut valid_body = tier_body_without_traffic("Pro");
        valid_body["upload_bps"] = json!(65_536);
        valid_body["download_bps"] = json!(131_072);
        valid_body["quota_bytes"] = json!(1_000_000);
        valid_body["quota_period"] = json!("daily");
        let (status, body) = call(
            &app,
            Method::PATCH,
            "/api/user-tiers/pro",
            Some("admin-token"),
            Some(valid_body),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["tier"]["upload_bps"], 65_536);
        assert_eq!(body["tier"]["quota_bytes"], 1_000_000);
        assert_eq!(body["tier"]["quota_period"], "daily");
        assert_eq!(body["tier"]["over_quota"], "block");
        assert!(!body.to_string().contains("relay.test.invalid"));

        let (status, body) = call(
            &app,
            Method::PUT,
            "/api/users/2/tier",
            Some("admin-token"),
            Some(json!({"tier_id": "pro", "duration_seconds": 3600})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!body.to_string().contains("relay.test.invalid"));
        assert!(!body.to_string().contains("10.1.1.1"));

        let room = RoomKey {
            user_id: 2,
            network_id: "room-traffic".to_string(),
        };
        let policy = state
            .relay_store
            .policy_for_room(&room)
            .await
            .unwrap()
            .expect("等级权益应生成房间强制策略");
        assert_eq!(policy.upload_bps, Some(65_536));
        assert_eq!(policy.download_bps, Some(131_072));
        assert_eq!(policy.quota_bytes, Some(1_000_000));
        let routes = state
            .relay_store
            .list_routes_for_room(&room)
            .await
            .unwrap();
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].bind_port, 45_000);
        let peers: String = sqlx::query_scalar(
            "SELECT peer_urls FROM networks WHERE user_id = 2 AND id = 'room-traffic'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let peers: Vec<String> = serde_json::from_str(&peers).unwrap();
        assert_eq!(peers, vec!["tcp://relay.test.invalid:45000".to_string()]);

        sqlx::query(
            "UPDATE bintier_user_tier_assignments SET expires_at = 0 WHERE user_id = 2",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(expire_due_user_tiers(&state).await.unwrap(), 1);
        assert!(state
            .relay_store
            .policy_for_room(&room)
            .await
            .unwrap()
            .is_none());
        assert!(state
            .relay_store
            .list_routes_for_room(&room)
            .await
            .unwrap()
            .is_empty());
        let peers: String = sqlx::query_scalar(
            "SELECT peer_urls FROM networks WHERE user_id = 2 AND id = 'room-traffic'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let peers: Vec<String> = serde_json::from_str(&peers).unwrap();
        assert_eq!(peers, vec!["tcp://10.1.1.1:11010".to_string()]);

        let orphan = RoomKey {
            user_id: 2,
            network_id: "deleted-room-orphan".to_string(),
        };
        state
            .relay_store
            .upsert_policy(&orphan, &RoomPolicy::unlimited("deleted-room-orphan"), 1)
            .await
            .unwrap();
        state
            .relay_store
            .upsert_route(
                &bintier_relay_gateway::store::RelayRoute {
                    route_id: "orphan-route".to_string(),
                    room: orphan.clone(),
                    node_id: "orphan-node".to_string(),
                    bind_host: "127.0.0.1".to_string(),
                    bind_port: 45_099,
                    upstream_endpoint: "tcp://10.1.1.1:11010".to_string(),
                },
                1,
            )
            .await
            .unwrap();
        reconcile_all_relay_policies(&state).await.unwrap();
        assert!(state
            .relay_store
            .policy_for_room(&orphan)
            .await
            .unwrap()
            .is_none());
        assert!(state
            .relay_store
            .list_routes_for_room(&orphan)
            .await
            .unwrap()
            .is_empty());
        sqlx::query(
            "INSERT INTO bintier_room_server_groups \
             (user_id, network_id, group_id, bound_at) VALUES (2, 'deleted-room-orphan', ?1, 1)",
        )
        .bind(&group.group_id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO bintier_relay_member_overrides \
             (user_id, network_id, member_id, original_keys, original_was_null, \
              applied_override, updated_at) \
             VALUES (2, 'deleted-room-orphan', 'orphan-member', '{}', 1, NULL, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        state.server_groups.refresh_all_bound_rooms().await.unwrap();
        let orphan_links: i64 = sqlx::query_scalar(
            "SELECT \
               (SELECT COUNT(*) FROM bintier_room_server_groups \
                WHERE user_id = 2 AND network_id = 'deleted-room-orphan') + \
               (SELECT COUNT(*) FROM bintier_relay_member_overrides \
                WHERE user_id = 2 AND network_id = 'deleted-room-orphan')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(orphan_links, 0);
    }

    #[tokio::test]
    async fn limited_room_creation_starts_fail_closed_then_uses_gateway_ports() {
        let (mut state, path) = test_state().await;
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO users (id, username, password) VALUES (2, 'alice', 'test-only')",
        )
        .execute(&pool)
        .await
        .unwrap();
        enable_relay_for_test(&mut state, &path, 46_000).await;
        let node = state
            .server_groups
            .create_node("华南一区", "tcp://10.20.0.1:11010", true)
            .await
            .unwrap();
        let group = state
            .server_groups
            .create_group("华南节点", "", &[node.node_id.clone()])
            .await
            .unwrap();
        let limited = state
            .user_tiers
            .create_tier(&UserTierInput {
                name: "限速等级".to_string(),
                description: String::new(),
                max_owned_rooms: 5,
                max_room_members: 4,
                allow_all_server_groups: true,
                server_group_ids: Vec::new(),
                upload_bps: Some(32_768),
                download_bps: Some(65_536),
                quota_bytes: Some(10_000_000),
                quota_period: Some(bintier_relay_gateway::policy::TrafficPeriod::Daily),
            })
            .await
            .unwrap();
        state
            .user_tiers
            .assign_user(2, &limited.tier_id, 1)
            .await
            .unwrap();
        let captured = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let mock = Router::new()
            .route("/api/v1/networks", post(mock_create_network))
            .route(
                "/api/v1/networks/{id}",
                axum::routing::delete(mock_delete_network),
            )
            .route(
                "/api/v1/networks/{id}/members",
                post(mock_create_room_add_member),
            )
            .route(
                "/api/v1/networks/{id}/members/{device}",
                axum::routing::patch(mock_ok).delete(mock_ok),
            )
            .route("/api/internal/sessions", get(mock_empty_sessions))
            .with_state(MockWebState {
                pool: pool.clone(),
                captured: captured.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: format!("http://{addr}"),
            internal_token: "test-token".to_string(),
            web_db_path: path.to_string_lossy().to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: None,
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: state.relay_config.clone(),
        };
        state.web = Arc::new(WebClient::new(&cfg));
        seed_session(&state, "user-token", 2, "alice", false).await;
        let machine = "11111111-2222-3333-4444-555555555555";
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname, alias, \
                easytier_version, device_os, client_url, last_seen_time) \
             VALUES (2, ?1, 'pc', '', '', '', '', '')",
        )
        .bind(machine)
        .execute(&pool)
        .await
        .unwrap();
        let app = router(state.clone());
        let (status, created) = call(
            &app,
            Method::POST,
            "/api/client/networks",
            Some("user-token"),
            Some(json!({
                "machine_id": machine,
                "display_name": "受管新房",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert!(!created.to_string().contains("relay.test.invalid"));
        assert!(!created.to_string().contains("10.20.0.1"));
        let sent = captured.lock().unwrap().clone();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["settings"]["networking_method"], "Standalone");
        assert_eq!(sent[0]["settings"]["peer_urls"], json!([]));

        let method: String = sqlx::query_scalar(
            "SELECT networking_method FROM networks WHERE user_id = 2 AND id = 'room-grp-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(method, "Manual");
        let peers: String = sqlx::query_scalar(
            "SELECT peer_urls FROM networks WHERE user_id = 2 AND id = 'room-grp-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let peers: Vec<String> = serde_json::from_str(&peers).unwrap();
        assert_eq!(peers, vec!["tcp://relay.test.invalid:46000".to_string()]);
        let routes = state
            .relay_store
            .list_routes_for_room(&RoomKey {
                user_id: 2,
                network_id: "room-grp-1".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].bind_port, 46_000);
        let override_raw: Option<String> = sqlx::query_scalar(
            "SELECT override_config FROM network_members \
             WHERE user_id = 2 AND network_id = 'room-grp-1' ORDER BY id LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let override_config: Value =
            serde_json::from_str(override_raw.as_deref().unwrap()).unwrap();
        assert_eq!(
            override_config["disable_p2p"], true,
            "自动加入的新成员也必须立即写入受管覆盖配置"
        );
        assert_eq!(override_config["need_p2p"], false);

        let mut tight_relay = state.relay_config.clone();
        tight_relay.port_end = tight_relay.port_start;
        let db = path.to_string_lossy().to_string();
        state.relay_config = tight_relay.clone();
        state.server_groups = Arc::new(
            ServerGroupStore::open_with_relay(
                &db,
                state.relay_store.clone(),
                tight_relay,
            )
            .await
            .unwrap(),
        );
        let exhausted_app = router(state.clone());
        let (status, rejected) = call(
            &exhausted_app,
            Method::POST,
            "/api/client/networks",
            Some("user-token"),
            Some(json!({
                "machine_id": machine,
                "display_name": "端口耗尽房",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
        assert!(rejected.to_string().contains("入口尚未就绪"), "{rejected}");
        let network_ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM networks WHERE user_id = 2 ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(network_ids, vec!["room-grp-1"]);
        let orphan_bindings: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_room_server_groups \
             WHERE user_id = 2 AND network_id = 'room-grp-2'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(orphan_bindings, 0);
        let orphan_policies: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_relay_policies \
             WHERE user_id = 2 AND network_id = 'room-grp-2'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(orphan_policies, 0);
        let orphan_routes: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_relay_routes \
             WHERE user_id = 2 AND network_id = 'room-grp-2'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(orphan_routes, 0);
        assert!(
            state
                .relay_store
                .policy_for_room(&RoomKey {
                    user_id: 2,
                    network_id: "room-grp-1".to_string()
                })
                .await
                .unwrap()
                .is_some(),
            "回滚失败的新房不能影响原有受管房间"
        );
    }

    #[tokio::test]
    async fn room_creation_requires_available_server_group() {
        let (state, _path) = test_state().await;
        seed_session(&state, "admin-token", 1, "root", true).await;
        seed_session(&state, "user-token", 2, "alice", false).await;
        let app = router(state.clone());
        let machine = "11111111-2222-3333-4444-555555555555";

        // 管理台与客户端都不能绕过服务器组直接创建房间。
        for (uri, token, body) in [
            (
                "/api/networks",
                "admin-token",
                json!({"display_name": "未分组房间"}),
            ),
            (
                "/api/client/networks",
                "user-token",
                json!({"machine_id": machine, "display_name": "未分组房间"}),
            ),
        ] {
            let (status, rejected) = call(&app, Method::POST, uri, Some(token), Some(body)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {rejected}");
            assert!(rejected.to_string().contains("服务器组"), "{rejected}");
        }

        // 空服务器组也不能用于创建房间。
        let group = state
            .server_groups
            .create_group("空节点组", "", &[])
            .await
            .unwrap();
        let (status, rejected) = call(
            &app,
            Method::POST,
            "/api/networks",
            Some("admin-token"),
            Some(json!({
                "display_name": "空组房间",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    }

    #[tokio::test]
    async fn server_node_admin_flow_echoes_endpoints_and_drives_bound_room_configs() {
        let (state, path) = test_state().await;
        seed_session(&state, "admin-token", 1, "root", true).await;
        seed_session(&state, "user-token", 2, "alice", false).await;
        let app = router(state.clone());

        // 普通用户不能管理 EasyTier 服务器节点/服务器组。
        let (status, _) = call(
            &app,
            Method::GET,
            "/api/server-nodes",
            Some("user-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, created) = call(
            &app,
            Method::POST,
            "/api/server-nodes",
            Some("admin-token"),
            Some(json!({"name": "华南一区", "endpoint": "tcp://10.20.0.1:11010"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["node"]["endpoint"], "tcp://10.20.0.1:11010");
        let node1 = created["node"]["node_id"].as_str().unwrap().to_string();

        let (status, created) = call(
            &app,
            Method::POST,
            "/api/server-nodes",
            Some("admin-token"),
            Some(json!({"name": "华南二区", "endpoint": "udp://10.20.0.2:11010"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["node"]["endpoint"], "udp://10.20.0.2:11010");
        let node2 = created["node"]["node_id"].as_str().unwrap().to_string();

        let (_, nodes) = call(
            &app,
            Method::GET,
            "/api/server-nodes",
            Some("admin-token"),
            None,
        )
        .await;
        let nodes_text = nodes.to_string();
        assert!(nodes_text.contains("tcp://10.20.0.1:11010"));
        assert!(nodes_text.contains("udp://10.20.0.2:11010"));

        // 管理员可以回显并修改接入端点，更新响应与后续列表一致。
        let (status, updated) = call(
            &app,
            Method::PATCH,
            &format!("/api/server-nodes/{node2}"),
            Some("admin-token"),
            Some(json!({"endpoint": "udp://10.20.0.3:11010"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["node"]["endpoint"], "udp://10.20.0.3:11010");
        let (_, nodes) = call(
            &app,
            Method::GET,
            "/api/server-nodes",
            Some("admin-token"),
            None,
        )
        .await;
        let nodes_text = nodes.to_string();
        assert!(nodes_text.contains("udp://10.20.0.3:11010"));
        assert!(!nodes_text.contains("udp://10.20.0.2:11010"));

        let (status, created) = call(
            &app,
            Method::POST,
            "/api/server-groups",
            Some("admin-token"),
            Some(json!({
                "name": "华南节点",
                "description": "华南机房",
                "node_ids": [node1, node2]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert!(!created.to_string().contains("10.20.0"));
        let gid = created["group"]["group_id"].as_str().unwrap().to_string();
        assert_eq!(created["group"]["enabled_node_count"], 2);

        // 客户端只看到组名与启用节点数量，看不到节点名与端点。
        let (status, groups) = call(
            &app,
            Method::GET,
            "/api/client/server-groups",
            Some("user-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let text = groups.to_string();
        assert!(text.contains("华南节点"));
        assert!(text.contains("\"enabled_node_count\":2"));
        assert!(!text.contains("10.20.0"));
        assert!(!text.contains("tcp://"));
        assert!(!text.contains("华南一区"));

        // 准备一个已绑定该服务器组的房间。
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, \
                networking_method, virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (2, 'room-a', '华南房间', 'room-a', 'Standalone', '10.144.2.0/24', 1, '1', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        state
            .server_groups
            .bind_room(2, "room-a", &gid)
            .await
            .unwrap();

        // 组成员变化后，绑定房间的官方 networks.peer_urls 立即跟随。
        let (status, updated) = call(
            &app,
            Method::PUT,
            &format!("/api/server-groups/{gid}/nodes"),
            Some("admin-token"),
            Some(json!({"node_ids": [node1]})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["refreshed_rooms"], 1);
        assert!(!updated.to_string().contains("10.20.0"));
        let (method, peers): (String, String) = sqlx::query_as(
            "SELECT networking_method, peer_urls FROM networks WHERE user_id = 2 AND id = 'room-a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(method, "Manual");
        assert_eq!(peers, "[\"tcp://10.20.0.1:11010\"]");

        // 客户端房间列表带安全的服务器组展示信息，不含任何地址。
        let (status, list) = call(
            &app,
            Method::GET,
            "/api/client/networks",
            Some("user-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["rooms"][0]["server_group"]["name"], "华南节点");
        assert_eq!(list["rooms"][0]["server_group"]["enabled_node_count"], 1);
        assert!(!list.to_string().contains("10.20.0"));

        // 仍有绑定房间时，不允许禁用最后一个启用节点或删除该服务器组。
        let (status, _) = call(
            &app,
            Method::PATCH,
            &format!("/api/server-nodes/{node1}"),
            Some("admin-token"),
            Some(json!({"enabled": false})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/server-groups/{gid}"),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);

        state.server_groups.unbind_room(2, "room-a").await.unwrap();
        let (status, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/server-groups/{gid}"),
            Some("admin-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn server_node_admission_requires_271_for_create_endpoint_change_and_enable() {
        let (mut state, path) = test_state().await;
        seed_session(&state, "admin-token", 1, "root", true).await;
        let ok = Ok(crate::node_verify::VerifiedServerNode {
            kernel_version: "2.7.1".to_string(),
        });
        let rejected = Err(NodeVerifyError::Rejected(
            "目标服务器节点的 EasyTier 内核版本为 2.6.4，仅允许接入 EasyTier 2.7.1"
                .to_string(),
        ));
        let verifier = TestNodeVerifier::scripted(vec![
            rejected.clone(),
            ok.clone(),
            rejected.clone(),
            ok.clone(),
            rejected.clone(),
            ok.clone(),
        ]);
        let calls = verifier.calls.clone();
        state.node_verifier = Arc::new(verifier);
        let app = router(state.clone());
        let first_endpoint = "tcp://203.0.113.10:11010";

        let (status, rejected_create) = call(
            &app,
            Method::POST,
            "/api/server-nodes",
            Some("admin-token"),
            Some(json!({"name": "旧版本节点", "endpoint": first_endpoint})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{rejected_create}");
        assert!(rejected_create.to_string().contains("2.6.4"));
        assert!(!rejected_create.to_string().contains(first_endpoint));

        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        let blocked_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_server_nodes WHERE name = '旧版本节点'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(blocked_count, 0, "验证失败时不得写入服务器节点");

        let (status, created) = call(
            &app,
            Method::POST,
            "/api/server-nodes",
            Some("admin-token"),
            Some(json!({"name": "华南 2.7.1 节点", "endpoint": first_endpoint})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["node"]["kernel_version"], "2.7.1");
        assert_eq!(created["node"]["verified"], true);
        assert!(created["node"]["verified_at"].as_i64().unwrap_or(0) > 0);
        let node_id = created["node"]["node_id"].as_str().unwrap().to_string();

        let bad_endpoint = "tcp://203.0.113.11:11010";
        let (status, rejected_update) = call(
            &app,
            Method::PATCH,
            &format!("/api/server-nodes/{node_id}"),
            Some("admin-token"),
            Some(json!({"endpoint": bad_endpoint})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{rejected_update}");
        assert!(!rejected_update.to_string().contains(bad_endpoint));
        let stored_endpoint: String = sqlx::query_scalar(
            "SELECT endpoint FROM bintier_server_nodes WHERE node_id = ?1",
        )
        .bind(&node_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(stored_endpoint, first_endpoint);

        let good_endpoint = "udp://203.0.113.12:11010";
        let (status, updated) = call(
            &app,
            Method::PATCH,
            &format!("/api/server-nodes/{node_id}"),
            Some("admin-token"),
            Some(json!({"endpoint": good_endpoint})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["node"]["endpoint"], good_endpoint);
        assert_eq!(updated["node"]["kernel_version"], "2.7.1");
        let calls_after_update = calls.lock().unwrap().len();
        assert_eq!(calls_after_update, 4);

        let (status, disabled) = call(
            &app,
            Method::PATCH,
            &format!("/api/server-nodes/{node_id}"),
            Some("admin-token"),
            Some(json!({"enabled": false})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{disabled}");
        assert_eq!(disabled["node"]["enabled"], false);
        assert_eq!(
            calls.lock().unwrap().len(),
            calls_after_update,
            "停用节点不应触发版本验证"
        );

        let (status, rejected_enable) = call(
            &app,
            Method::PATCH,
            &format!("/api/server-nodes/{node_id}"),
            Some("admin-token"),
            Some(json!({"enabled": true})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{rejected_enable}");
        let still_disabled: i64 = sqlx::query_scalar(
            "SELECT enabled FROM bintier_server_nodes WHERE node_id = ?1",
        )
        .bind(&node_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(still_disabled, 0);

        let (status, enabled) = call(
            &app,
            Method::PATCH,
            &format!("/api/server-nodes/{node_id}"),
            Some("admin-token"),
            Some(json!({"enabled": true})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{enabled}");
        assert_eq!(enabled["node"]["enabled"], true);
        let calls_before_rename = calls.lock().unwrap().len();
        assert_eq!(calls_before_rename, 6);

        let (status, renamed) = call(
            &app,
            Method::PATCH,
            &format!("/api/server-nodes/{node_id}"),
            Some("admin-token"),
            Some(json!({
                "name": "华南 2.7.1 节点（主）",
                "endpoint": good_endpoint,
                "enabled": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{renamed}");
        assert_eq!(
            calls.lock().unwrap().len(),
            calls_before_rename,
            "仅改名且端点与启用状态未变化时不应重复探测"
        );
        let recorded = calls.lock().unwrap().clone();
        assert_eq!(
            recorded,
            vec![
                first_endpoint.to_string(),
                first_endpoint.to_string(),
                bad_endpoint.to_string(),
                good_endpoint.to_string(),
                good_endpoint.to_string(),
                good_endpoint.to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn server_node_admission_maps_missing_verifier_to_503_without_endpoint() {
        let (mut state, _) = test_state().await;
        seed_session(&state, "admin-token", 1, "root", true).await;
        state.node_verifier = Arc::new(TestNodeVerifier::scripted(vec![Err(
            NodeVerifyError::Unavailable(
                "EasyTier 2.7.1 节点版本验证组件暂不可用，请联系管理员检查验证组件配置"
                    .to_string(),
            ),
        )]));
        let app = router(state);
        let endpoint = "tcp://203.0.113.20:11010";
        let (status, body) = call(
            &app,
            Method::POST,
            "/api/server-nodes",
            Some("admin-token"),
            Some(json!({"name": "无法验证节点", "endpoint": endpoint})),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(body.to_string().contains("验证组件"));
        assert!(!body.to_string().contains(endpoint));
    }

    #[derive(Clone)]
    struct MockWebState {
        pool: sqlx::SqlitePool,
        captured: Arc<std::sync::Mutex<Vec<Value>>>,
    }

    async fn mock_create_network(
        axum::extract::State(ms): axum::extract::State<MockWebState>,
        Json(payload): Json<Value>,
    ) -> Result<Json<Value>, StatusCode> {
        ms.captured.lock().unwrap().push(payload.clone());
        let settings = payload.get("settings").cloned().unwrap_or(Value::Null);
        let display_name = settings
            .get("display_name")
            .and_then(Value::as_str)
            .unwrap_or("room")
            .to_string();
        let method = settings
            .get("networking_method")
            .and_then(Value::as_str)
            .unwrap_or("Manual")
            .to_string();
        let peer_values = settings
            .get("peer_urls")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if method == "Manual" && peer_values.is_empty() {
            return Err(StatusCode::BAD_REQUEST);
        }
        let peer_urls = serde_json::to_string(&peer_values).unwrap();
        let cidr = settings
            .get("virtual_cidr")
            .and_then(Value::as_str)
            .unwrap_or("10.144.2.0/24")
            .to_string();
        let sequence = ms.captured.lock().unwrap().len();
        let network_id = format!("room-grp-{sequence}");
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, \
                networking_method, virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (2, ?1, ?2, ?3, ?4, ?5, 1, '1', ?6)",
        )
        .bind(&network_id)
        .bind(&display_name)
        .bind(format!("room-{network_id}"))
        .bind(&method)
        .bind(&cidr)
        .bind(&peer_urls)
        .execute(&ms.pool)
        .await
        .unwrap();
        Ok(Json(json!({"network_id": network_id})))
    }

    async fn mock_delete_network(
        axum::extract::State(ms): axum::extract::State<MockWebState>,
        axum::extract::Path(network_id): axum::extract::Path<String>,
    ) -> Json<Value> {
        sqlx::query("DELETE FROM networks WHERE user_id = 2 AND id = ?1")
            .bind(&network_id)
            .execute(&ms.pool)
            .await
            .unwrap();
        Json(json!({}))
    }

    async fn mock_create_room_add_member(
        axum::extract::State(ms): axum::extract::State<MockWebState>,
        axum::extract::Path(network_id): axum::extract::Path<String>,
        Json(payload): Json<Value>,
    ) -> Json<Value> {
        let devices: Vec<String> = payload
            .get("device_ids")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        for device in devices {
            sqlx::query(
                "INSERT OR IGNORE INTO network_members \
                 (user_id, network_id, id, device_id, override_config) \
                 VALUES (2, ?1, ?2, ?3, NULL)",
            )
            .bind(&network_id)
            .bind(format!("member-{device}"))
            .bind(&device)
            .execute(&ms.pool)
            .await
            .unwrap();
        }
        Json(json!({}))
    }

    async fn mock_ok() -> Json<Value> {
        Json(json!({}))
    }

    async fn mock_empty_sessions() -> Json<Value> {
        Json(json!([]))
    }

    #[derive(Clone)]
    struct MockJoinState {
        pool: sqlx::SqlitePool,
        added: Arc<std::sync::Mutex<Vec<Vec<String>>>>,
    }

    async fn mock_add_members(
        axum::extract::State(ms): axum::extract::State<MockJoinState>,
        axum::extract::Path(network_id): axum::extract::Path<String>,
        Json(payload): Json<Value>,
    ) -> Json<Value> {
        let devices: Vec<String> = payload
            .get("device_ids")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        ms.added.lock().unwrap().push(devices.clone());
        // 模拟较慢的上游，放大并发加入时缺少房间锁导致的超员窗口。
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        for (index, device) in devices.iter().enumerate() {
            let exists: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM network_members \
                 WHERE user_id = 2 AND network_id = ?1 AND device_id = ?2",
            )
            .bind(&network_id)
            .bind(device)
            .fetch_one(&ms.pool)
            .await
            .unwrap();
            if exists == 0 {
                sqlx::query(
                    "INSERT INTO network_members \
                     (user_id, network_id, id, device_id, hostname, virtual_ipv4, allocated_ipv4) \
                     VALUES (2, ?1, ?2, ?3, 'member', '', '')",
                )
                .bind(&network_id)
                .bind(format!("member-{index}-{device}"))
                .bind(device)
                .execute(&ms.pool)
                .await
                .unwrap();
            }
        }
        Json(json!({}))
    }

    #[tokio::test]
    async fn room_member_cap_is_enforced_for_join_duplicates_and_concurrent_requests() {
        let (mut state, path) = test_state().await;
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query("INSERT INTO users (id, username, password) VALUES (2, 'alice', 'test-only')")
            .execute(&pool)
            .await
            .unwrap();
        let owner_machine = "11111111-2222-3333-4444-555555555555";
        let second_machine = "22222222-3333-4444-5555-666666666666";
        let third_machine = "33333333-4444-5555-6666-777777777777";
        for machine in [owner_machine, second_machine, third_machine] {
            sqlx::query(
                "INSERT INTO devices (user_id, machine_id, hostname, alias, \
                    easytier_version, device_os, client_url, last_seen_time) \
                 VALUES (2, ?1, 'pc', '', '', '', '', '')",
            )
            .bind(machine)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, networking_method, \
                virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (2, 'room-cap', '容量房间', 'room-cap', 'Manual', '10.144.3.0/24', 1, '1', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO network_members \
             (user_id, network_id, id, device_id, hostname, virtual_ipv4, allocated_ipv4) \
             VALUES (2, 'room-cap', 'owner-member', ?1, 'owner', '', '')",
        )
        .bind(owner_machine)
        .execute(&pool)
        .await
        .unwrap();
        let tier = state
            .user_tiers
            .create_tier(&UserTierInput {
                name: "单人房".to_string(),
                description: "先限制为 1 人，稍后调整为 2 人".to_string(),
                max_owned_rooms: 5,
                max_room_members: 1,
                allow_all_server_groups: true,
                server_group_ids: Vec::new(),
                upload_bps: None,
                download_bps: None,
                quota_bytes: None,
                quota_period: None,
            })
            .await
            .unwrap();
        state
            .user_tiers
            .assign_user(2, &tier.tier_id, 1)
            .await
            .unwrap();
        let added = Arc::new(std::sync::Mutex::new(Vec::<Vec<String>>::new()));
        let mock = Router::new()
            .route(
                "/api/v1/networks/{id}/members",
                post(mock_add_members),
            )
            .route(
                "/api/v1/networks/{id}/members/{device}",
                axum::routing::patch(mock_ok),
            )
            .route("/api/internal/sessions", get(mock_empty_sessions))
            .with_state(MockJoinState {
                pool: pool.clone(),
                added: added.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: format!("http://{addr}"),
            internal_token: "test-token".to_string(),
            web_db_path: path.to_string_lossy().to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: None,
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: crate::config::RelayConfig::disabled(),
        };
        state.web = Arc::new(WebClient::new(&cfg));
        seed_session(&state, "cap-user-token", 2, "alice", false).await;
        let app = router(state.clone());

        let (status, blocked) = call(
            &app,
            Method::POST,
            "/api/client/networks/room-cap/join",
            Some("cap-user-token"),
            Some(json!({"machine_id": second_machine})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
        assert!(blocked["error"]
            .as_str()
            .unwrap_or("")
            .contains("最多可容纳 1 名成员"));
        assert!(added.lock().unwrap().is_empty());

        // 已经是成员时重复加入仍成功，即使当前已满。
        let (status, duplicate) = call(
            &app,
            Method::POST,
            "/api/client/networks/room-cap/join",
            Some("cap-user-token"),
            Some(json!({"machine_id": owner_machine})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{duplicate}");

        state
            .user_tiers
            .update_tier(
                &tier.tier_id,
                &UserTierInput {
                    name: tier.name,
                    description: tier.description,
                    max_owned_rooms: tier.max_owned_rooms,
                    max_room_members: 2,
                    allow_all_server_groups: true,
                    server_group_ids: Vec::new(),
                    upload_bps: tier.upload_bps,
                    download_bps: tier.download_bps,
                    quota_bytes: tier.quota_bytes,
                    quota_period: tier.quota_period,
                },
            )
            .await
            .unwrap();

        let app_second = app.clone();
        let (left, right) = tokio::join!(
            call(
                &app,
                Method::POST,
                "/api/client/networks/room-cap/join",
                Some("cap-user-token"),
                Some(json!({"machine_id": second_machine})),
            ),
            call(
                &app_second,
                Method::POST,
                "/api/client/networks/room-cap/join",
                Some("cap-user-token"),
                Some(json!({"machine_id": third_machine})),
            ),
        );
        let statuses = [left.0, right.0];
        assert_eq!(
            statuses.iter().filter(|status| **status == StatusCode::OK).count(),
            1,
            "{left:?} {right:?}"
        );
        assert_eq!(
            statuses
                .iter()
                .filter(|status| **status == StatusCode::CONFLICT)
                .count(),
            1
        );
        assert_eq!(added.lock().unwrap().len(), 1);
        assert_eq!(
            state.social.room_member_seat_count(2, "room-cap").await.unwrap(),
            2
        );

        drop(app);
        drop(app_second);
        drop(state);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn client_room_create_with_server_group_uses_all_enabled_nodes_and_binds() {
        let (mut state, path) = test_state().await;
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO users (id, username, password) VALUES (2, 'alice', 'test-only')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let normal = state
            .user_tiers
            .tier(crate::user_tiers::DEFAULT_TIER_ID)
            .await
            .unwrap();
        state
            .user_tiers
            .update_tier(
                crate::user_tiers::DEFAULT_TIER_ID,
                &UserTierInput {
                    name: normal.name,
                    description: normal.description,
                    max_owned_rooms: 1,
                    max_room_members: normal.max_room_members,
                    allow_all_server_groups: normal.allow_all_server_groups,
                    server_group_ids: normal.server_group_ids,
                    upload_bps: normal.upload_bps,
                    download_bps: normal.download_bps,
                    quota_bytes: normal.quota_bytes,
                    quota_period: normal.quota_period,
                },
            )
            .await
            .unwrap();
        state.users.set_room_limit(2, Some(1), 1).await.unwrap();
        let captured = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let mock_state = MockWebState {
            pool: pool.clone(),
            captured: captured.clone(),
        };
        let mock = Router::new()
            .route("/api/v1/networks", post(mock_create_network))
            .route(
                "/api/v1/networks/{id}",
                axum::routing::delete(mock_delete_network),
            )
            .route("/api/v1/networks/{id}/members", post(mock_ok))
            .route(
                "/api/v1/networks/{id}/members/{device}",
                axum::routing::patch(mock_ok).delete(mock_ok),
            )
            .route("/api/internal/sessions", get(mock_empty_sessions))
            .with_state(mock_state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: format!("http://{addr}"),
            internal_token: "test-token".to_string(),
            web_db_path: path.to_string_lossy().to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: None,
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: crate::config::RelayConfig::disabled(),
        };
        state.web = Arc::new(WebClient::new(&cfg));
        seed_session(&state, "user-token", 2, "alice", false).await;
        let machine = "11111111-2222-3333-4444-555555555555";
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname, alias, \
                easytier_version, device_os, client_url, last_seen_time) \
             VALUES (2, ?1, 'pc', '', '', '', '', '')",
        )
        .bind(machine)
        .execute(&pool)
        .await
        .unwrap();
        let n1 = state
            .server_groups
            .create_node("华南一区", "tcp://10.20.0.1:11010", true)
            .await
            .unwrap();
        let n2 = state
            .server_groups
            .create_node("华南二区", "udp://10.20.0.2:11010", true)
            .await
            .unwrap();
        let group = state
            .server_groups
            .create_group(
                "华南节点",
                "华南机房",
                &[n1.node_id.clone(), n2.node_id.clone()],
            )
            .await
            .unwrap();
        let app = router(state.clone());
        let (status, created) = call(
            &app,
            Method::POST,
            "/api/client/networks",
            Some("user-token"),
            Some(json!({
                "machine_id": machine,
                "display_name": "华南房间",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert!(!created.to_string().contains("10.20.0"));
        assert_eq!(created["room"]["server_group"]["name"], "华南节点");
        assert_eq!(created["room"]["server_group"]["enabled_node_count"], 2);
        let sent = captured.lock().unwrap().clone();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["settings"]["networking_method"], "Manual");
        assert_eq!(
            sent[0]["settings"]["secure_mode"], false,
            "客户端建房统一使用 EasyTier 2.7.1 标准加密"
        );
        let peers: Vec<String> =
            serde_json::from_value(sent[0]["settings"]["peer_urls"].clone()).unwrap();
        assert_eq!(peers.len(), 2);
        assert!(peers.contains(&"tcp://10.20.0.1:11010".to_string()));
        assert!(peers.contains(&"udp://10.20.0.2:11010".to_string()));
        let bound = state
            .server_groups
            .room_group_peer_urls(2, "room-grp-1")
            .await
            .unwrap();
        assert_eq!(bound.unwrap().len(), 2);

        let (status, blocked) = call(
            &app,
            Method::POST,
            "/api/client/networks",
            Some("user-token"),
            Some(json!({
                "machine_id": machine,
                "display_name": "第二个房间",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(blocked["error"]
            .as_str()
            .unwrap_or_default()
            .contains("最多可创建 1 个房间"));

        let (status, blocked) = call(
            &app,
            Method::POST,
            "/api/networks",
            Some("user-token"),
            Some(json!({
                "display_name": "管理台第二个房间",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
        assert_eq!(captured.lock().unwrap().len(), 1);

        // 清除单独配置后回落到等级上限 1，两个创建入口都继续阻止新建。
        state.users.set_room_limit(2, None, 1).await.unwrap();
        let (status, blocked) = call(
            &app,
            Method::POST,
            "/api/client/networks",
            Some("user-token"),
            Some(json!({
                "machine_id": machine,
                "display_name": "等级限制第二个房间",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
        assert!(blocked["error"]
            .as_str()
            .unwrap_or_default()
            .contains("最多可创建 1 个房间"));
        let (status, blocked) = call(
            &app,
            Method::POST,
            "/api/networks",
            Some("user-token"),
            Some(json!({
                "display_name": "等级限制管理台房间",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
        assert_eq!(captured.lock().unwrap().len(), 1);

        // 已有房间动态跟随服务器组成员变化：加入第三个节点后立即更新全部节点。
        let n3 = state
            .server_groups
            .create_node("华南三区", "tcp://10.20.0.3:11010", true)
            .await
            .unwrap();
        let (_, changed) = state
            .server_groups
            .set_group_nodes(
                &group.group_id,
                &[n1.node_id.clone(), n2.node_id.clone(), n3.node_id.clone()],
            )
            .await
            .unwrap();
        assert_eq!(changed, vec![(2_i64, "room-grp-1".to_string())]);
        let peers: String = sqlx::query_scalar(
            "SELECT peer_urls FROM networks WHERE user_id = 2 AND id = 'room-grp-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let peers: Vec<String> = serde_json::from_str(&peers).unwrap();
        assert_eq!(peers.len(), 3);
        assert!(peers.contains(&"tcp://10.20.0.3:11010".to_string()));

        // 移除节点后，绑定房间不再保留被移除的节点。
        state
            .server_groups
            .set_group_nodes(&group.group_id, &[n2.node_id.clone()])
            .await
            .unwrap();
        let peers: String = sqlx::query_scalar(
            "SELECT peer_urls FROM networks WHERE user_id = 2 AND id = 'room-grp-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let peers: Vec<String> = serde_json::from_str(&peers).unwrap();
        assert_eq!(peers, vec!["udp://10.20.0.2:11010"]);

        // 放宽房间上限后，再核对管理台创建入口使用相同的兼容加密配置。
        state.users.set_room_limit(2, Some(2), 1).await.unwrap();
        let (status, admin_created) = call(
            &app,
            Method::POST,
            "/api/networks",
            Some("user-token"),
            Some(json!({
                "display_name": "管理台兼容房间",
                "server_group_id": group.group_id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{admin_created}");
        let sent = captured.lock().unwrap().clone();
        assert_eq!(sent.len(), 2);
        assert_eq!(
            sent[1]["settings"]["secure_mode"], false,
            "管理台建房统一使用 EasyTier 2.7.1 标准加密"
        );
    }

    #[derive(Clone)]
    struct MemberMockState {
        pool: sqlx::SqlitePool,
        patches: Arc<std::sync::Mutex<Vec<(String, Value)>>>,
        removed: Arc<std::sync::Mutex<Vec<String>>>,
    }

    async fn mock_member_patch(
        axum::extract::State(ms): axum::extract::State<MemberMockState>,
        axum::extract::Path((network_id, device)): axum::extract::Path<(String, String)>,
        Json(payload): Json<Value>,
    ) -> Json<Value> {
        ms.patches
            .lock()
            .unwrap()
            .push((device.clone(), payload.clone()));
        if let Some(ip) = payload.get("virtual_ipv4").and_then(Value::as_str) {
            sqlx::query(
                "UPDATE network_members \
                 SET virtual_ipv4 = ?1, \
                     allocated_ipv4 = CASE WHEN ?1 = '' THEN '10.144.1.20' ELSE '' END \
                 WHERE user_id = 1 AND network_id = ?2 AND device_id = ?3",
            )
            .bind(ip)
            .bind(&network_id)
            .bind(&device)
            .execute(&ms.pool)
            .await
            .unwrap();
        }
        Json(json!({}))
    }

    async fn mock_member_delete(
        axum::extract::State(ms): axum::extract::State<MemberMockState>,
        axum::extract::Path((network_id, device)): axum::extract::Path<(String, String)>,
    ) -> Json<Value> {
        ms.removed.lock().unwrap().push(device.clone());
        sqlx::query(
            "DELETE FROM network_members \
             WHERE user_id = 1 AND network_id = ?1 AND device_id = ?2",
        )
        .bind(&network_id)
        .bind(&device)
        .execute(&ms.pool)
        .await
        .unwrap();
        Json(json!({}))
    }

    #[tokio::test]
    async fn room_member_details_fixed_ip_validation_and_privacy() {
        let (mut state, path) = test_state().await;
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        for sql in [
            "ALTER TABLE network_members ADD COLUMN hostname_override TEXT",
            "ALTER TABLE network_members ADD COLUMN credential_id TEXT",
            "ALTER TABLE network_members ADD COLUMN create_time TEXT",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO users (id, username, password) VALUES (1, 'alice', 'x'), (2, 'bob', 'x')")
            .execute(&pool)
            .await
            .unwrap();
        let owner_machine = "11111111-1111-4111-8111-111111111111";
        let laptop = "22222222-2222-4222-8222-222222222222";
        let guest_machine = "33333333-3333-4333-8333-333333333333";
        let view_share = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        for (user_id, machine, hostname, version, os, last_seen) in [
            (
                1,
                owner_machine,
                "alice-pc",
                "2.7.1",
                r#"{"os_type":"Windows","version":"11","distribution":"Windows"}"#,
                "2026-12-16T09:00:00Z",
            ),
            (
                1,
                laptop,
                "laptop-02",
                "2.7.1",
                r#"{"os_type":"Linux","version":"24.04","distribution":"Ubuntu"}"#,
                "2026-12-16T08:00:00Z",
            ),
            (
                2,
                guest_machine,
                "bob-pc",
                "2.7.0",
                r#"{"os_type":"Windows","version":"10","distribution":"Windows"}"#,
                "2026-12-15T08:00:00Z",
            ),
        ] {
            sqlx::query(
                "INSERT INTO devices (user_id, machine_id, hostname, alias, \
                    easytier_version, device_os, client_url, last_seen_time) \
                 VALUES (?1, ?2, ?3, '', ?4, ?5, '', ?6)",
            )
            .bind(user_id)
            .bind(machine)
            .bind(hostname)
            .bind(version)
            .bind(os)
            .bind(last_seen)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, \
                networking_method, virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (1, 'room-1', '研发房间', 'room-1', 'Manual', '10.144.1.0/24', 1, '1', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        for (member_id, device, virtual_ipv4, allocated_ipv4) in [
            ("m-owner", owner_machine, "", "10.144.1.2"),
            ("m-laptop", laptop, "", "10.144.1.3"),
        ] {
            sqlx::query(
                "INSERT INTO network_members \
                 (user_id, network_id, id, device_id, hostname, virtual_ipv4, allocated_ipv4) \
                 VALUES (1, 'room-1', ?1, ?2, 'member', ?3, ?4)",
            )
            .bind(member_id)
            .bind(device)
            .bind(virtual_ipv4)
            .bind(allocated_ipv4)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO bintier_room_shares \
             (share_id, owner_user_id, network_id, friend_user_id, machine_id, \
              allocated_ipv4, ip_fixed, state, access, created_at, updated_at) \
             VALUES (?1, 1, 'room-1', 2, ?2, '10.144.1.9', 0, 'active', 'view', 1, 1)",
        )
        .bind(view_share)
        .bind(guest_machine)
        .execute(&pool)
        .await
        .unwrap();

        let patches = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
        let removed = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let mock = Router::new()
            .route("/api/internal/sessions", get(mock_empty_sessions))
            .route(
                "/api/v1/networks/{id}/members/{device}",
                axum::routing::patch(mock_member_patch).delete(mock_member_delete),
            )
            .with_state(MemberMockState {
                pool: pool.clone(),
                patches: patches.clone(),
                removed: removed.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: format!("http://{addr}"),
            internal_token: "test-token".to_string(),
            web_db_path: path.to_string_lossy().to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: None,
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: crate::config::RelayConfig::disabled(),
        };
        state.web = Arc::new(WebClient::new(&cfg));
        seed_session(&state, "owner-token", 1, "alice", false).await;
        seed_session(&state, "guest-token", 2, "bob", false).await;
        let app = router(state.clone());

        let list_uri = format!(
            "/api/client/networks/room-1/members?machine_id={owner_machine}"
        );
        let (status, body) = call(&app, Method::GET, &list_uri, Some("owner-token"), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["can_manage"], true);
        let members = body["members"].as_array().unwrap();
        let laptop_row = members
            .iter()
            .find(|m| m["key"] == format!("device:{laptop}"))
            .expect("laptop member");
        assert_eq!(laptop_row["os"], "Ubuntu 24.04");
        assert_eq!(laptop_row["version"], "2.7.1");
        assert_eq!(laptop_row["last_seen"], "2026-12-16T08:00:00Z");
        assert_eq!(laptop_row["editable"], true);
        assert!(laptop_row.get("device_id").is_none());
        let view_row = members
            .iter()
            .find(|m| m["key"] == format!("share:{view_share}"))
            .expect("view share");
        assert!(view_row["virtual_ipv4"].is_null());
        assert!(view_row["note"].is_null());
        assert_eq!(view_row["editable"], false);

        let patch_uri = format!(
            "/api/client/networks/room-1/members/device%3A{laptop}"
        );
        let (status, body) = call(
            &app,
            Method::PATCH,
            &patch_uri,
            Some("owner-token"),
            Some(json!({"virtual_ipv4": "10.144.1.50", "note": "研发测试机"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        {
            let recorded = patches.lock().unwrap();
            let (_, payload) = recorded.last().unwrap();
            assert_eq!(payload["virtual_ipv4"], "10.144.1.50");
            assert!(payload.get("note").is_none());
        }
        let (_, body) = call(&app, Method::GET, &list_uri, Some("owner-token"), None).await;
        let laptop_row = body["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["key"] == format!("device:{laptop}"))
            .unwrap();
        assert_eq!(laptop_row["fixed_ipv4"], "10.144.1.50");
        assert_eq!(laptop_row["virtual_ipv4"], "10.144.1.50");
        assert_eq!(laptop_row["note"], "研发测试机");
        let (status, admin_list) = call(
            &app,
            Method::GET,
            "/api/networks/room-1/members",
            Some("owner-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{admin_list}");
        let admin_laptop = admin_list["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["note"] == "研发测试机")
            .expect("admin laptop member");
        assert_eq!(admin_laptop["os"], "Ubuntu 24.04");
        assert_eq!(admin_laptop["last_seen_time"], "2026-12-16T08:00:00Z");
        assert_eq!(admin_laptop["note"], "研发测试机");
        assert!(admin_laptop.get("device_id").is_none());
        assert!(admin_laptop.get("credential_id").is_none());
        let admin_text = serde_json::to_string(&admin_list).unwrap();
        assert!(!admin_text.contains(laptop));

        let patch_count = patches.lock().unwrap().len();
        for (bad_ip, expected) in [
            ("10.144.1.2", StatusCode::CONFLICT),
            ("10.144.1.1", StatusCode::BAD_REQUEST),
            ("10.144.1.0", StatusCode::BAD_REQUEST),
            ("10.144.1.255", StatusCode::BAD_REQUEST),
            ("10.144.2.5", StatusCode::BAD_REQUEST),
            ("not-an-ip", StatusCode::BAD_REQUEST),
        ] {
            let (status, _) = call(
                &app,
                Method::PATCH,
                &patch_uri,
                Some("owner-token"),
                Some(json!({"virtual_ipv4": bad_ip})),
            )
            .await;
            assert_eq!(status, expected, "{bad_ip}");
        }
        assert_eq!(patches.lock().unwrap().len(), patch_count);
        let (status, _) = call(
            &app,
            Method::PATCH,
            &patch_uri,
            Some("owner-token"),
            Some(json!({"note": "x".repeat(61)})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = call(
            &app,
            Method::PATCH,
            &patch_uri,
            Some("owner-token"),
            Some(json!({"virtual_ipv4": ""})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(patches.lock().unwrap().last().unwrap().1["virtual_ipv4"], "");
        let (_, body) = call(&app, Method::GET, &list_uri, Some("owner-token"), None).await;
        let laptop_row = body["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["key"] == format!("device:{laptop}"))
            .unwrap();
        assert!(laptop_row["fixed_ipv4"].is_null());
        assert_eq!(laptop_row["virtual_ipv4"], "10.144.1.20");
        let (status, _) = call(
            &app,
            Method::PATCH,
            &patch_uri,
            Some("owner-token"),
            Some(json!({"note": ""})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, body) = call(&app, Method::GET, &list_uri, Some("owner-token"), None).await;
        let laptop_row = body["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["key"] == format!("device:{laptop}"))
            .unwrap();
        assert!(laptop_row["note"].is_null());

        let audit_text = serde_json::to_string(&state.audit.list(100, 0).await.unwrap()).unwrap();
        assert!(!audit_text.contains("10.144.1.50"));
        assert!(!audit_text.contains("研发测试机"));
        assert!(!audit_text.contains(laptop));
        let audits = state.audit.list(100, 0).await.unwrap();
        assert!(audits.iter().any(|row| {
            row["action"] == "network.member.ip.update" && row["detail"] == "member.ip.fixed"
        }));
        assert!(audits.iter().any(|row| {
            row["action"] == "network.member.ip.update" && row["detail"] == "member.ip.auto"
        }));
        assert!(audits.iter().any(|row| {
            row["action"] == "network.member.note.update" && row["detail"] == "member.note.set"
        }));
        assert!(audits.iter().any(|row| {
            row["action"] == "network.member.note.update" && row["detail"] == "member.note.clear"
        }));

        let (status, _) = call(
            &app,
            Method::PATCH,
            &patch_uri,
            Some("owner-token"),
            Some(json!({"note": "待移出清理"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(
            &app,
            Method::DELETE,
            &patch_uri,
            Some("owner-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(removed.lock().unwrap().contains(&laptop.to_string()));
        assert!(state
            .social
            .room_member_notes(1, "room-1")
            .await
            .unwrap()
            .get(&format!("device:{laptop}"))
            .is_none());

        let self_patch = format!(
            "/api/client/networks/room-1/members/device%3A{owner_machine}"
        );
        let (status, _) = call(
            &app,
            Method::PATCH,
            &self_patch,
            Some("owner-token"),
            Some(json!({"note": "自机备注"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, leave_body) = call(
            &app,
            Method::POST,
            "/api/client/networks/room-1/leave",
            Some("owner-token"),
            Some(json!({"machine_id": owner_machine})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{leave_body}");
        assert!(removed.lock().unwrap().contains(&owner_machine.to_string()));
        assert!(state
            .social
            .room_member_notes(1, "room-1")
            .await
            .unwrap()
            .get(&device_note_key(owner_machine))
            .is_none());
        let audit_text = serde_json::to_string(&state.audit.list(100, 0).await.unwrap()).unwrap();
        assert!(!audit_text.contains(owner_machine));
        assert!(!audit_text.contains("自机备注"));
        assert!(state
            .audit
            .list(100, 0)
            .await
            .unwrap()
            .iter()
            .any(|row| row["action"] == "network.member.remove"
                && row["detail"] == "member.self.leave"));

        let guest_uri =
            format!("/api/client/networks/room-1/members?machine_id={guest_machine}");
        let (status, body) = call(&app, Method::GET, &guest_uri, Some("guest-token"), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["can_manage"], false);
        for member in body["members"].as_array().unwrap() {
            assert!(member["virtual_ipv4"].is_null());
            assert!(member["fixed_ipv4"].is_null());
            assert!(member["os"].is_null());
            assert!(member["version"].is_null());
            assert!(member["last_seen"].is_null());
            assert!(member["note"].is_null());
            assert_eq!(member["editable"], false);
        }
        let guest_text = serde_json::to_string(&body).unwrap();
        assert!(!guest_text.contains("10.144."));
        assert!(!guest_text.contains("Ubuntu"));
        assert!(!guest_text.contains("研发测试机"));
    }

    #[tokio::test]
    async fn connect_share_viewer_details_privacy_and_fixed_ip_recycling() {
        let (mut state, path) = test_state().await;
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        for sql in [
            "ALTER TABLE network_members ADD COLUMN hostname_override TEXT",
            "ALTER TABLE network_members ADD COLUMN credential_id TEXT",
            "ALTER TABLE network_members ADD COLUMN create_time TEXT",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query(
            "INSERT INTO users (id, username, password) VALUES (1, 'alice', 'x'), (2, 'bob', 'x')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let owner_machine = "11111111-1111-4111-8111-111111111111";
        let laptop = "22222222-2222-4222-8222-222222222222";
        let tablet = "55555555-5555-4555-8555-555555555555";
        let guest_machine = "33333333-3333-4333-8333-333333333333";
        let view_machine = "44444444-4444-4444-8444-444444444444";
        let share_connect = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let share_view = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        for (user_id, machine, hostname, version, os, last_seen) in [
            (
                1,
                owner_machine,
                "alice-pc",
                "2.7.1",
                r#"{"os_type":"Windows","version":"11","distribution":"Windows"}"#,
                "2026-12-16T09:00:00Z",
            ),
            (
                1,
                laptop,
                "laptop-02",
                "2.7.1",
                r#"{"os_type":"Linux","version":"24.04","distribution":"Ubuntu"}"#,
                "2026-12-16T08:00:00Z",
            ),
            (
                1,
                tablet,
                "tablet-03",
                "2.7.1",
                r#"{"os_type":"Android","version":"15","distribution":"Android"}"#,
                "2026-12-16T07:00:00Z",
            ),
            (
                2,
                guest_machine,
                "bob-pc",
                "2.7.0",
                r#"{"os_type":"Windows","version":"10","distribution":"Windows"}"#,
                "2026-12-15T08:00:00Z",
            ),
            (
                2,
                view_machine,
                "bob-tablet",
                "2.7.0",
                r#"{"os_type":"Linux","version":"24.04","distribution":"Ubuntu"}"#,
                "2026-12-15T07:00:00Z",
            ),
        ] {
            sqlx::query(
                "INSERT INTO devices (user_id, machine_id, hostname, alias, \
                    easytier_version, device_os, client_url, last_seen_time) \
                 VALUES (?1, ?2, ?3, '', ?4, ?5, '', ?6)",
            )
            .bind(user_id)
            .bind(machine)
            .bind(hostname)
            .bind(version)
            .bind(os)
            .bind(last_seen)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, \
                networking_method, virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (1, 'room-1', '研发房间', 'room-1', 'Manual', '10.144.1.0/24', 1, '1', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        for (member_id, device, allocated) in [
            ("m-owner", owner_machine, "10.144.1.2"),
            ("m-laptop", laptop, "10.144.1.3"),
        ] {
            sqlx::query(
                "INSERT INTO network_members \
                 (user_id, network_id, id, device_id, hostname, virtual_ipv4, allocated_ipv4) \
                 VALUES (1, 'room-1', ?1, ?2, 'member', '', ?3)",
            )
            .bind(member_id)
            .bind(device)
            .bind(allocated)
            .execute(&pool)
            .await
            .unwrap();
        }
        for (share_id, machine, shared_ip, access) in [
            (share_connect, guest_machine, "10.144.1.9", "connect"),
            (share_view, view_machine, "10.144.1.10", "view"),
        ] {
            sqlx::query(
                "INSERT INTO bintier_room_shares \
                 (share_id, owner_user_id, network_id, friend_user_id, machine_id, \
                  allocated_ipv4, ip_fixed, state, access, created_at, updated_at) \
                 VALUES (?1, 1, 'room-1', 2, ?2, ?3, 0, 'active', ?4, 1, 1)",
            )
            .bind(share_id)
            .bind(machine)
            .bind(shared_ip)
            .bind(access)
            .execute(&pool)
            .await
            .unwrap();
        }

        let patches = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
        let removed = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let mock = Router::new()
            .route("/api/internal/sessions", get(mock_empty_sessions))
            .route(
                "/api/v1/networks/{id}/members/{device}",
                axum::routing::patch(mock_member_patch).delete(mock_member_delete),
            )
            .with_state(MemberMockState {
                pool: pool.clone(),
                patches: patches.clone(),
                removed: removed.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock).await.unwrap();
        });
        let cfg = crate::config::Config {
            listen: "127.0.0.1:0".to_string(),
            easytier_web_url: format!("http://{addr}"),
            internal_token: "test-token".to_string(),
            web_db_path: path.to_string_lossy().to_string(),
            config_server_url: "udp://127.0.0.1:22020".to_string(),
            audit_retention_days: 180,
            metrics_token: None,
            metrics_token_previous: None,
            cors_origins: Vec::new(),
            relay: crate::config::RelayConfig::disabled(),
        };
        state.web = Arc::new(WebClient::new(&cfg));
        seed_session(&state, "owner-token", 1, "alice", false).await;
        seed_session(&state, "guest-token", 2, "bob", false).await;
        let app = router(state.clone());

        let device_uri = |uuid: &str| {
            format!("/api/client/networks/room-1/members/device%3A{uuid}")
        };
        let laptop_uri = device_uri(laptop);
        let owner_uri = device_uri(owner_machine);
        let tablet_uri = device_uri(tablet);
        let connect_uri = format!(
            "/api/client/networks/room-1/members/share%3A{share_connect}"
        );
        let view_uri = format!("/api/client/networks/room-1/members/share%3A{share_view}");
        let owner_list_uri =
            format!("/api/client/networks/room-1/members?machine_id={owner_machine}");
        let guest_list_uri =
            format!("/api/client/networks/room-1/members?machine_id={guest_machine}");

        let (status, body) = call(
            &app,
            Method::PATCH,
            &laptop_uri,
            Some("owner-token"),
            Some(json!({"virtual_ipv4": "10.144.1.51", "note": "仅房主可见备注"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, body) = call(
            &app,
            Method::PATCH,
            &connect_uri,
            Some("owner-token"),
            Some(json!({"note": "共享成员备注"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, _) = call(
            &app,
            Method::PATCH,
            &view_uri,
            Some("owner-token"),
            Some(json!({"note": "只读不得编辑"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, body) = call(
            &app,
            Method::GET,
            &owner_list_uri,
            Some("owner-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let members = body["members"].as_array().unwrap();
        let laptop_row = members
            .iter()
            .find(|m| m["key"] == format!("device:{laptop}"))
            .unwrap();
        assert_eq!(laptop_row["fixed_ipv4"], "10.144.1.51");
        assert_eq!(laptop_row["virtual_ipv4"], "10.144.1.51");
        assert_eq!(laptop_row["note"], "仅房主可见备注");
        assert_eq!(laptop_row["os"], "Ubuntu 24.04");
        let connect_row = members
            .iter()
            .find(|m| m["key"] == format!("share:{share_connect}"))
            .unwrap();
        assert_eq!(connect_row["note"], "共享成员备注");
        assert_eq!(connect_row["os"], "Windows 10");
        assert_eq!(connect_row["version"], "2.7.0");
        assert_eq!(connect_row["last_seen"], "2026-12-15T08:00:00Z");
        let view_row = members
            .iter()
            .find(|m| m["key"] == format!("share:{share_view}"))
            .unwrap();
        assert!(view_row["virtual_ipv4"].is_null());
        assert!(view_row["os"].is_null());
        assert!(view_row["note"].is_null());
        assert_eq!(view_row["editable"], false);

        // 非房主的可连接共享成员：可看基础设备详情与地址，但看不到房主备注，也不能编辑。
        let (status, guest) = call(
            &app,
            Method::GET,
            &guest_list_uri,
            Some("guest-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{guest}");
        assert_eq!(guest["can_manage"], false);
        let guest_members = guest["members"].as_array().unwrap();
        let guest_laptop = guest_members
            .iter()
            .find(|m| m["key"] == format!("device:{laptop}"))
            .unwrap();
        assert_eq!(guest_laptop["os"], "Ubuntu 24.04");
        assert_eq!(guest_laptop["version"], "2.7.1");
        assert_eq!(guest_laptop["last_seen"], "2026-12-16T08:00:00Z");
        assert!(guest_laptop["note"].is_null());
        assert_eq!(guest_laptop["editable"], false);
        let guest_connect = guest_members
            .iter()
            .find(|m| m["key"] == format!("share:{share_connect}"))
            .unwrap();
        assert_eq!(guest_connect["virtual_ipv4"], "10.144.1.9");
        assert_eq!(guest_connect["os"], "Windows 10");
        assert!(guest_connect["note"].is_null());
        let guest_view = guest_members
            .iter()
            .find(|m| m["key"] == format!("share:{share_view}"))
            .unwrap();
        assert!(guest_view["virtual_ipv4"].is_null());
        assert!(guest_view["fixed_ipv4"].is_null());
        assert!(guest_view["os"].is_null());
        assert!(guest_view["version"].is_null());
        assert!(guest_view["last_seen"].is_null());
        assert!(guest_view["note"].is_null());
        let guest_text = serde_json::to_string(&guest).unwrap();
        assert!(!guest_text.contains("仅房主可见备注"));
        assert!(!guest_text.contains("共享成员备注"));
        assert!(!guest_text.contains("\"device_id\""));
        assert!(!guest_text.contains("\"machine_id\""));
        assert!(!guest_text.contains("\"credential_id\""));

        // 固定 IP 冲突：占用其他成员（设备或共享）地址必须 409，且不写入上游。
        let patch_count = patches.lock().unwrap().len();
        for occupied in ["10.144.1.2", "10.144.1.9"] {
            let (status, _) = call(
                &app,
                Method::PATCH,
                &laptop_uri,
                Some("owner-token"),
                Some(json!({"virtual_ipv4": occupied})),
            )
            .await;
            assert_eq!(status, StatusCode::CONFLICT, "{occupied}");
        }
        assert_eq!(patches.lock().unwrap().len(), patch_count);

        // 移出设备后原固定 IP 释放，可被其他成员复用。
        let (status, _) = call(
            &app,
            Method::DELETE,
            &laptop_uri,
            Some("owner-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(removed.lock().unwrap().contains(&laptop.to_string()));
        let (status, body) = call(
            &app,
            Method::PATCH,
            &owner_uri,
            Some("owner-token"),
            Some(json!({"virtual_ipv4": "10.144.1.51"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (_, body) = call(
            &app,
            Method::GET,
            &owner_list_uri,
            Some("owner-token"),
            None,
        )
        .await;
        let owner_row = body["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["key"] == format!("device:{owner_machine}"))
            .unwrap()
            .clone();
        assert_eq!(owner_row["fixed_ipv4"], "10.144.1.51");
        assert!(body["members"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["key"] != format!("device:{laptop}")));

        // 共享成员固定 IP 生效，被其他成员占用校验拦截；退出后地址与备注回收。
        let (status, body) = call(
            &app,
            Method::PATCH,
            &connect_uri,
            Some("owner-token"),
            Some(json!({"virtual_ipv4": "10.144.1.52"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (_, body) = call(
            &app,
            Method::GET,
            &owner_list_uri,
            Some("owner-token"),
            None,
        )
        .await;
        let connect_row = body["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["key"] == format!("share:{share_connect}"))
            .unwrap()
            .clone();
        assert_eq!(connect_row["fixed_ipv4"], "10.144.1.52");
        assert_eq!(connect_row["virtual_ipv4"], "10.144.1.52");
        let (status, _) = call(
            &app,
            Method::PATCH,
            &owner_uri,
            Some("owner-token"),
            Some(json!({"virtual_ipv4": "10.144.1.52"})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, body) = call(
            &app,
            Method::POST,
            "/api/client/networks/room-1/leave",
            Some("guest-token"),
            Some(json!({"machine_id": guest_machine})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(state
            .social
            .room_member_notes(1, "room-1")
            .await
            .unwrap()
            .get(&share_note_key(share_connect))
            .is_none());
        let (status, body) = call(
            &app,
            Method::PATCH,
            &owner_uri,
            Some("owner-token"),
            Some(json!({"virtual_ipv4": "10.144.1.52"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        // 并发抢占同一地址：房间成员锁串行化后只能一个成功，另一个 409。
        sqlx::query(
            "INSERT INTO network_members \
             (user_id, network_id, id, device_id, hostname, virtual_ipv4, allocated_ipv4) \
             VALUES (1, 'room-1', 'm-tablet', ?1, 'member', '', '10.144.1.4')",
        )
        .bind(tablet)
        .execute(&pool)
        .await
        .unwrap();
        let (first, second) = tokio::join!(
            call(
                &app,
                Method::PATCH,
                &owner_uri,
                Some("owner-token"),
                Some(json!({"virtual_ipv4": "10.144.1.53"})),
            ),
            call(
                &app,
                Method::PATCH,
                &tablet_uri,
                Some("owner-token"),
                Some(json!({"virtual_ipv4": "10.144.1.53"})),
            ),
        );
        let mut statuses = [first.0, second.0];
        statuses.sort_by_key(|s| s.as_u16());
        assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
        let (_, body) = call(
            &app,
            Method::GET,
            &owner_list_uri,
            Some("owner-token"),
            None,
        )
        .await;
        let holders = body["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["fixed_ipv4"] == "10.144.1.53")
            .count();
        assert_eq!(holders, 1);
        let list_text = serde_json::to_string(&body).unwrap();
        assert!(!list_text.contains("\"device_id\""));
        assert!(!list_text.contains("\"machine_id\""));
        assert!(!list_text.contains("\"credential_id\""));

        let audit_text = serde_json::to_string(&state.audit.list(100, 0).await.unwrap()).unwrap();
        assert!(!audit_text.contains("10.144.1.5"));
        assert!(!audit_text.contains("仅房主可见备注"));
        assert!(!audit_text.contains("共享成员备注"));
        assert!(!audit_text.contains(owner_machine));
        assert!(!audit_text.contains(laptop));
        assert!(!audit_text.contains(tablet));
    }

    }
