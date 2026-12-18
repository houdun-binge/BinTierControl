mod api;
mod audit;
mod central_db;
mod config;
mod device_access;
mod easytier;
mod events;
mod metrics;
mod node_verify;
mod rate_limit;
mod room_compat;
mod server_groups;
mod sessions;
mod social;
mod sqlite_lock;
mod sqlite_tx;
mod user_tiers;
mod users;

pub const SERVICE_VERSION: &str = "b1.0.0";

use std::sync::Arc;

use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,tower_http=warn")),
        )
        .init();

    let cfg = config::load()?;
    let schema_probe = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}?mode=ro",
        cfg.web_db_path
    ))
    .await
    .map_err(|_| {
        anyhow::anyhow!(
            "无法以只读方式打开 BINTIER_WEB_DB：请确认路径指向 easytier-web 已初始化的数据库"
        )
    })?;
    let missing_table = central_db::missing_center_tables(&schema_probe).await?;
    schema_probe.close().await;
    if let Some(table) = missing_table {
        anyhow::bail!(
            "BINTIER_WEB_DB 缺少官方中心数据表 {table}：请确认路径指向 easytier-web 实际使用的数据库，并先启动 easytier-web 完成初始化"
        );
    }
    let users = Arc::new(users::Users::open(&cfg.web_db_path).await?);
    if cfg.is_loopback_listen() {
        if cfg.internal_token == config::DEV_INTERNAL_TOKEN {
            tracing::warn!(
                "正在使用开发用默认内部令牌；该配置仅适用于本机回环环境，非回环监听会拒绝启动"
            );
        }
    } else {
        // 非回环部署禁止保留官方默认 admin 口令，避免公网暴露默认管理员凭据。
        if users.official_default_admin_in_use().await? {
            anyhow::bail!(
                "检测到官方默认 admin 口令仍在使用：请先在本机回环环境登录并修改 admin 密码，再以非回环地址启动"
            );
        }
    }
    let central = Arc::new(central_db::CentralDb::open(&cfg.web_db_path).await?);
    let social = Arc::new(social::SocialDb::open(&cfg.web_db_path).await?);
    let relay_store = Arc::new(
        bintier_relay_gateway::store::RelayStore::open(&cfg.web_db_path).await?,
    );
    let server_groups = Arc::new(
        server_groups::ServerGroupStore::open_with_relay(
            &cfg.web_db_path,
            relay_store.clone(),
            cfg.relay.clone(),
        )
        .await?,
    );
    let migrated =
        room_compat::migrate_room_standard_encryption(central.pool()).await?;
    let mut startup_changed = Vec::new();
    if migrated.rooms > 0 || migrated.nodes > 0 {
        tracing::info!(
            rooms = migrated.rooms,
            nodes = migrated.nodes,
            "房间已恢复标准加密模式，服务器节点验证状态已重置"
        );
        match server_groups.refresh_all_bound_rooms().await {
            Ok(changed) => startup_changed = changed,
            Err(_) => {
                tracing::warn!("房间加密模式迁移后刷新服务器组配置失败，将等待周期对账");
            }
        }
    }
    let user_tiers = Arc::new(user_tiers::UserTierStore::open(&cfg.web_db_path).await?);
    let audit = Arc::new(audit::Audit::open(&cfg.web_db_path).await?);
    let sessions = Arc::new(sessions::SessionStore::open(&cfg.web_db_path).await?);
    let device_access = Arc::new(device_access::DeviceAccessStore::open(&cfg.web_db_path).await?);
    let limiters = Arc::new(rate_limit::RateLimiters::shared(central.pool().clone()).await?);
    let events = events::EventBus::shared(central.pool().clone()).await?;
    let web = Arc::new(easytier::WebClient::new(&cfg));
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let state = api::AppState {
        web,
        sessions,
        device_access,
        limiters,
        central,
        social,
        users,
        user_tiers,
        audit: audit.clone(),
        server_groups: server_groups.clone(),
        node_verifier: Arc::new(node_verify::ProcessServerNodeVerifier::from_env()),
        config_server_url: cfg.config_server_url.clone(),
        metrics: Arc::new(metrics::Metrics::new()),
        metrics_token: cfg.metrics_token.clone(),
        metrics_token_previous: cfg.metrics_token_previous.clone(),
        events,
        relay_store,
        relay_config: cfg.relay.clone(),
        cors_origins: cfg.cors_origins.clone(),
        shutdown: Some(shutdown_rx),
    };
    if !startup_changed.is_empty() {
        api::sync_changed_room_configs(&state, &startup_changed).await;
    }

    // 审计保留：启动时清一次，之后每 6 小时一次。失败不影响服务。
    let retention_days = cfg.audit_retention_days;
    let cleanup_audit = audit.clone();
    tokio::spawn(async move {
        loop {
            match cleanup_audit.purge_older_than(retention_days, 1000).await {
                Ok(0) => {}
                Ok(deleted) => tracing::info!(deleted, "审计日志清理完成"),
                Err(e) => tracing::warn!(error = %e, "审计日志清理失败"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
        }
    });

    // 服务器组动态绑定的兜底对账：启动立即执行一次，之后每 30 秒一次。
    // 成员变更时已同步刷新；这里只修复极端情况下（写库中断、手工改库）的漂移，
    // 房间配置由官方 easytier-web 的 central reconciler 重新发布。
    let reconcile_state = state.clone();
    tokio::spawn(async move {
        loop {
            match api::reconcile_all_relay_policies(&reconcile_state).await {
                Ok(changed) if !changed.is_empty() => {
                    tracing::info!(rooms = changed.len(), "受管网关策略与路由对账完成");
                }
                Ok(_) => {}
                Err(_) => {
                    tracing::warn!("受管策略对账失败，保留现有强制配置");
                }
            }
            if let Ok(changed) = reconcile_state
                .server_groups
                .refresh_all_bound_rooms()
                .await
            {
                if !changed.is_empty() {
                    api::sync_changed_room_configs(&reconcile_state, &changed).await;
                    tracing::info!(rooms = changed.len(), "服务器组房间配置对账完成");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
    });

    // 限时用户等级：每 15 秒兜底落库并写审计。权限判断本身会在到期瞬间
    // 按默认等级计算，因此不依赖该任务即可阻止过期权益继续生效。
    let expiry_state = state.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(15));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            match api::expire_due_user_tiers(&expiry_state).await {
                Ok(count) if count > 0 => {
                    tracing::info!(count, "限时用户等级到期处理完成");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "限时用户等级到期处理失败"),
            }
        }
    });

    // 在线状态兜底：EasyTier 内核连接/断开导致的官方会话变化不经过控制面
    // 写接口，定期对比会话集合，只向相关房间推送 `rooms` 刷新在线人数。
    let presence_state = state.clone();
    tokio::spawn(async move {
        let mut seen: Option<std::collections::HashSet<String>> = None;
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(8));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            let Ok(sessions) = presence_state.web.list_sessions().await else {
                continue;
            };
            let current: std::collections::HashSet<String> = sessions
                .into_iter()
                .filter(|session| !session.machine_id.is_empty())
                .map(|session| session.machine_id)
                .collect();
            if let Some(previous) = seen.as_ref() {
                api::publish_presence_changes(&presence_state, previous, &current).await;
            }
            seen = Some(current);
        }
    });

    let app = api::router(state);
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!(
        service = "bintier-control-api",
        version = SERVICE_VERSION,
        metrics_enabled = cfg.metrics_token.is_some(),
        relay_enforcement_enabled = cfg.relay.enabled,
        relay_traffic_limits_enabled = cfg.relay.traffic_limits_enabled,
        audit_retention_days = cfg.audit_retention_days,
        "control-api 已启动"
    );
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        shutdown_signal().await;
        let _ = shutdown_tx.send(true);
    });
    server.await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = %error, "监听退出信号失败");
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::warn!(error = %error, "监听 SIGTERM 失败");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    tracing::info!("收到退出信号，正在优雅停机");
}
