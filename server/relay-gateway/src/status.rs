use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use crate::gateway::GatewayHealth;
use crate::relay::GatewayStats;

#[derive(Debug, Clone)]
pub struct StatusConfig {
    pub listen: SocketAddr,
    pub token: Option<String>,
    pub previous_token: Option<String>,
}

impl StatusConfig {
    pub fn validate(&self) -> anyhow::Result<()> {
        let current = configured_token(self.token.as_deref());
        let previous = configured_token(self.previous_token.as_deref());
        if previous.is_some() && current.is_none() {
            anyhow::bail!(
                "BINTIER_RELAY_STATUS_TOKEN_PREVIOUS 需要同时配置 BINTIER_RELAY_STATUS_TOKEN"
            );
        }
        if current.is_some() && current == previous {
            anyhow::bail!(
                "BINTIER_RELAY_STATUS_TOKEN_PREVIOUS 不能与 BINTIER_RELAY_STATUS_TOKEN 相同"
            );
        }
        if !self.listen.ip().is_loopback() && current.is_none() {
            anyhow::bail!(
                "BINTIER_RELAY_STATUS_LISTEN 监听非回环地址时必须配置 BINTIER_RELAY_STATUS_TOKEN"
            );
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct StatusState {
    pub started: Instant,
    pub stats: Arc<GatewayStats>,
    pub health: Arc<GatewayHealth>,
}

impl StatusState {
    pub fn new(stats: Arc<GatewayStats>, health: Arc<GatewayHealth>) -> Self {
        Self {
            started: Instant::now(),
            stats,
            health,
        }
    }
}

pub async fn serve(
    listener: TcpListener,
    state: StatusState,
    config: StatusConfig,
    mut shutdown: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    loop {
        tokio::select! {
            biased;
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let state = state.clone();
                    let config = config.clone();
                    tokio::spawn(async move {
                        let _ = handle_http(stream, state, config).await;
                    });
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    }
    Ok(())
}

async fn handle_http(
    mut stream: TcpStream,
    state: StatusState,
    config: StatusConfig,
) -> std::io::Result<()> {
    let mut buffer = [0_u8; 8_192];
    let read = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer)).await {
        Ok(result) => result?,
        Err(_) => return Ok(()),
    };
    if read == 0 {
        return Ok(());
    }
    let request = String::from_utf8_lossy(&buffer[..read]);
    let mut lines = request.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let path = target.split('?').next().unwrap_or("/");
    if method != "GET" {
        return respond(
            &mut stream,
            "405 Method Not Allowed",
            "application/json",
            "{\"error\":\"method_not_allowed\"}\n".to_string(),
        )
        .await;
    }

    let mut authorization: Option<String> = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("authorization") {
                authorization = Some(value.trim().to_string());
            }
        }
    }
    if !status_authorized(&config, path, authorization.as_deref()) {
        return respond(
            &mut stream,
            "401 Unauthorized",
            "application/json",
            "{\"error\":\"unauthorized\"}\n".to_string(),
        )
        .await;
    }

    match path {
        "/healthz" => {
            let body = serde_json::json!({
                "service": "bintier-relay-gateway",
                "version": crate::SERVICE_VERSION,
                "status": "ok",
            })
            .to_string();
            respond(
                &mut stream,
                "200 OK",
                "application/json",
                body + "\n",
            )
            .await
        }
        "/readyz" => {
            let health = state.health.snapshot();
            let status = if health.ready {
                "200 OK"
            } else {
                "503 Service Unavailable"
            };
            let body = serde_json::json!({
                "service": "bintier-relay-gateway",
                "version": crate::SERVICE_VERSION,
                "leader": health.leader,
                "ready": health.ready,
                "uptime_seconds": state.started.elapsed().as_secs(),
                "desired_routes": health.desired_routes,
                "active_listeners": health.active_listeners,
                "reconcile_failures": health.reconcile_failures,
                "listener_start_failures": health.listener_start_failures,
                "last_reconcile_unix_secs": health.last_reconcile_unix_secs,
            })
            .to_string();
            respond(&mut stream, status, "application/json", body + "\n").await
        }
        "/metrics" => {
            respond(
                &mut stream,
                "200 OK",
                "text/plain; version=0.0.4; charset=utf-8",
                render_metrics(&state),
            )
            .await
        }
        _ => {
            respond(
                &mut stream,
                "404 Not Found",
                "application/json",
                "{\"error\":\"not_found\"}\n".to_string(),
            )
            .await
        }
    }
}

fn configured_token(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|token| !token.is_empty())
}

fn bearer_token(authorization: Option<&str>) -> Option<&str> {
    authorization.and_then(|value| {
        value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "))
    })
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (left, right) in a.iter().zip(b) {
        diff |= left ^ right;
    }
    diff == 0
}

fn status_authorized(config: &StatusConfig, path: &str, authorization: Option<&str>) -> bool {
    let Some(current) = configured_token(config.token.as_deref()) else {
        return true;
    };
    if path == "/healthz" {
        return true;
    }
    let Some(provided) = bearer_token(authorization) else {
        return false;
    };
    let matches_current = constant_time_eq(provided, current);
    let matches_previous = configured_token(config.previous_token.as_deref())
        .is_some_and(|previous| constant_time_eq(provided, previous));
    matches_current || matches_previous
}

async fn respond(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: String,
) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

pub fn render_metrics(state: &StatusState) -> String {
    let stats = state.stats.snapshot();
    let health = state.health.snapshot();
    let mut out = String::new();
    let _ = writeln!(out, "bintier_relay_up 1");
    let _ = writeln!(
        out,
        "bintier_relay_leader {}",
        if health.leader { 1 } else { 0 }
    );
    let _ = writeln!(
        out,
        "bintier_relay_ready {}",
        if health.ready { 1 } else { 0 }
    );
    let _ = writeln!(
        out,
        "bintier_relay_build_info{{version=\"{}\"}} 1",
        crate::SERVICE_VERSION
    );
    let _ = writeln!(
        out,
        "bintier_relay_uptime_seconds {}",
        state.started.elapsed().as_secs()
    );
    let _ = writeln!(
        out,
        "bintier_relay_routes_desired {}",
        health.desired_routes
    );
    let _ = writeln!(
        out,
        "bintier_relay_listeners_active {}",
        health.active_listeners
    );
    let _ = writeln!(
        out,
        "bintier_relay_reconcile_failures_total {}",
        health.reconcile_failures
    );
    let _ = writeln!(
        out,
        "bintier_relay_listener_start_failures_total {}",
        health.listener_start_failures
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_accepted_total {}",
        stats.accepted_connections
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_active {}",
        stats.active_connections
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_completed_total {}",
        stats.completed_connections
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_rejected_all_total {}",
        stats.rejected_connections
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_rejected_total{{reason=\"connection_limit\"}} {}",
        stats.rejected_connection_limit
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_rejected_total{{reason=\"pending_limit\"}} {}",
        stats.rejected_pending_limit
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_rejected_total{{reason=\"policy_missing\"}} {}",
        stats.rejected_policy_missing
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_rejected_total{{reason=\"invalid_policy\"}} {}",
        stats.rejected_invalid_policy
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_rejected_total{{reason=\"first_byte_timeout\"}} {}",
        stats.rejected_first_byte_timeout
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_upstream_failures_total {}",
        stats.upstream_failures
    );
    let _ = writeln!(
        out,
        "bintier_relay_connections_quota_blocked_total {}",
        stats.quota_blocked_connections
    );
    let _ = writeln!(
        out,
        "bintier_relay_bytes_uploaded_total {}",
        stats.uploaded_bytes
    );
    let _ = writeln!(
        out,
        "bintier_relay_bytes_downloaded_total {}",
        stats.downloaded_bytes
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_loopback_status_listener_requires_a_token() {
        let mut config = StatusConfig {
            listen: "0.0.0.0:18082".parse().unwrap(),
            token: None,
            previous_token: None,
        };
        assert!(config.validate().is_err());
        config.token = Some("status-token".to_string());
        assert!(config.validate().is_ok());
        config.listen = "127.0.0.1:18082".parse().unwrap();
        config.token = None;
        assert!(config.validate().is_ok());
        config.previous_token = Some("old-status-token".to_string());
        assert!(config.validate().is_err());
        config.token = Some("same-status-token".to_string());
        config.previous_token = Some("same-status-token".to_string());
        assert!(config.validate().is_err());
        config.previous_token = Some("old-status-token".to_string());
        assert!(config.validate().is_ok());
    }

    #[test]
    fn metrics_are_aggregate_only_and_reasoned() {
        let state = StatusState::new(
            Arc::new(GatewayStats::default()),
            Arc::new(GatewayHealth::default()),
        );
        let text = render_metrics(&state);
        assert!(text.contains(
            "bintier_relay_connections_rejected_total{reason=\"connection_limit\"} 0"
        ));
        assert!(text.contains(
            "bintier_relay_connections_rejected_total{reason=\"pending_limit\"} 0"
        ));
        assert!(text.contains(
            "bintier_relay_connections_rejected_total{reason=\"first_byte_timeout\"} 0"
        ));
        for forbidden in [
            "user_id",
            "network_id",
            "machine_id",
            "endpoint",
            "tcp://",
            "http://",
            "token",
            "cookie",
        ] {
            assert!(!text.contains(forbidden), "指标不得包含 {forbidden}");
        }
    }
}
