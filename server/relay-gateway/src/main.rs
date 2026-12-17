use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bintier_relay_gateway::clock::{Clock, SystemClock};
use bintier_relay_gateway::gateway::{GatewayOptions, RelayGateway};
use bintier_relay_gateway::ledger::QuotaLedger;
use bintier_relay_gateway::relay::GatewayStats;
use bintier_relay_gateway::status::{self, StatusConfig, StatusState};
use bintier_relay_gateway::store::{PolicyCache, RelayStore};
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    let db_path = std::env::var("BINTIER_RELAY_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(".runtime/center/et.db"));
    let reconcile_ms = std::env::var("BINTIER_RELAY_RECONCILE_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value >= 100)
        .unwrap_or(500);
    let max_connections_per_room = parse_usize_env(
        "BINTIER_RELAY_MAX_CONNECTIONS_PER_ROOM",
        512,
        1,
        65_535,
    )?;
    let max_total_connections = parse_usize_env(
        "BINTIER_RELAY_MAX_TOTAL_CONNECTIONS",
        8_192,
        1,
        1_000_000,
    )?;
    let max_pending_connections = parse_usize_env(
        "BINTIER_RELAY_MAX_PENDING_CONNECTIONS",
        4_096,
        1,
        1_000_000,
    )?;
    let connect_timeout = Duration::from_millis(parse_usize_env(
        "BINTIER_RELAY_CONNECT_TIMEOUT_MS",
        5_000,
        100,
        60_000,
    )? as u64);
    let first_byte_timeout = Duration::from_millis(parse_usize_env(
        "BINTIER_RELAY_FIRST_BYTE_TIMEOUT_MS",
        10_000,
        100,
        120_000,
    )? as u64);
    let idle_timeout = Duration::from_millis(parse_usize_env(
        "BINTIER_RELAY_IDLE_TIMEOUT_MS",
        300_000,
        1_000,
        86_400_000,
    )? as u64);
    let leader_lease = Duration::from_millis(parse_usize_env(
        "BINTIER_RELAY_LEADER_LEASE_MS",
        10_000,
        300,
        300_000,
    )? as u64);
    let status_config = parse_status_config()?;
    let store = Arc::new(RelayStore::open(&db_path).await?);
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let stats = Arc::new(GatewayStats::default());
    let gateway = RelayGateway::new(
        store,
        ledger,
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(reconcile_ms),
            leader_lease,
            max_connections_per_room,
            max_total_connections,
            max_pending_connections,
            connect_timeout,
            first_byte_timeout,
            idle_timeout,
        },
        stats.clone(),
    );
    let health = gateway.health();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let status_task = if let Some(config) = status_config {
        let listener = tokio::net::TcpListener::bind(config.listen).await?;
        tracing::info!(
            service = "bintier-relay-status",
            "受管中继状态端点已启动"
        );
        Some(tokio::spawn(status::serve(
            listener,
            StatusState::new(stats, health),
            config,
            shutdown_rx.clone(),
        )))
    } else {
        None
    };
    tracing::info!(service = "bintier-relay-gateway", "受管中继网关已启动");
    let signal = async move {
        let _ = tokio::signal::ctrl_c().await;
        let _ = shutdown_tx.send(true);
    };
    let result = tokio::select! {
        result = gateway.run(shutdown_rx) => result,
        _ = signal => Ok(()),
    };
    if let Some(task) = status_task {
        task.abort();
        let _ = task.await;
    }
    result
}

fn parse_status_config() -> anyhow::Result<Option<StatusConfig>> {
    let Some(raw) = std::env::var("BINTIER_RELAY_STATUS_LISTEN")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let listen: SocketAddr = raw.parse().map_err(|_| {
        anyhow::anyhow!("BINTIER_RELAY_STATUS_LISTEN 必须是 IP:端口 形式")
    })?;
    let token = std::env::var("BINTIER_RELAY_STATUS_TOKEN")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let previous_token = std::env::var("BINTIER_RELAY_STATUS_TOKEN_PREVIOUS")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let config = StatusConfig {
        listen,
        token,
        previous_token,
    };
    config.validate()?;
    Ok(Some(config))
}

fn parse_usize_env(
    name: &str,
    default: usize,
    min: usize,
    max: usize,
) -> anyhow::Result<usize> {
    let Some(raw) = std::env::var(name).ok() else {
        return Ok(default);
    };
    let value: usize = raw
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("{name} 必须是整数"))?;
    if !(min..=max).contains(&value) {
        anyhow::bail!("{name} 必须在 {min}..={max} 之间");
    }
    Ok(value)
}
