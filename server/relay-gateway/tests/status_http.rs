use std::sync::Arc;
use std::time::Duration;

use bintier_relay_gateway::gateway::GatewayHealth;
use bintier_relay_gateway::relay::GatewayStats;
use bintier_relay_gateway::status::{serve, StatusConfig, StatusState};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

async fn http_get(address: std::net::SocketAddr, path: &str, authorization: Option<&str>) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let auth = authorization
        .map(|value| format!("Authorization: {value}\r\n"))
        .unwrap_or_default();
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{auth}Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    String::from_utf8(response).unwrap()
}

#[tokio::test]
async fn status_endpoints_separate_liveness_and_token_protected_metrics() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = StatusState::new(
        Arc::new(GatewayStats::default()),
        Arc::new(GatewayHealth::default()),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(serve(
        listener,
        state,
        StatusConfig {
            listen: address,
            token: Some("status-secret".to_string()),
            previous_token: Some("previous-status-secret".to_string()),
        },
        shutdown_rx,
    ));

    let health = http_get(address, "/healthz", None).await;
    assert!(health.starts_with("HTTP/1.1 200 OK"));
    assert!(health.contains("\"status\":\"ok\""));
    assert!(health.contains("\"version\":\"b1.0.0\""));
    assert!(!health.contains("status-secret"));

    let unauthorized = http_get(address, "/metrics", None).await;
    assert!(unauthorized.starts_with("HTTP/1.1 401 Unauthorized"));
    assert!(!unauthorized.contains("bintier_relay_connections"));
    assert!(!unauthorized.contains("status-secret"));
    assert!(!unauthorized.contains("previous-status-secret"));

    for token in ["status-secret", "previous-status-secret"] {
        let metrics =
            http_get(address, "/metrics", Some(&format!("Bearer {token}"))).await;
        assert!(metrics.starts_with("HTTP/1.1 200 OK"));
        assert!(metrics.contains("bintier_relay_up 1"));
        assert!(metrics.contains("bintier_relay_leader 0"));
        assert!(metrics.contains("bintier_relay_build_info{version=\"b1.0.0\"} 1"));
        assert!(metrics.contains(
            "bintier_relay_connections_rejected_total{reason=\"connection_limit\"} 0"
        ));
        assert!(!metrics.contains(token));
        for forbidden in [
            "user_id",
            "network_id",
            "machine_id",
            "tcp://",
            "http://",
            "cookie",
        ] {
            assert!(!metrics.contains(forbidden), "状态指标不得泄露 {forbidden}");
        }
    }

    let invalid = http_get(
        address,
        "/metrics",
        Some("Bearer invalid-status-secret"),
    )
    .await;
    assert!(invalid.starts_with("HTTP/1.1 401 Unauthorized"));
    assert!(!invalid.contains("status-secret"));
    assert!(!invalid.contains("previous-status-secret"));
    assert!(!invalid.contains("invalid-status-secret"));

    let ready = http_get(address, "/readyz", Some("Bearer status-secret")).await;
    assert!(ready.starts_with("HTTP/1.1 503 Service Unavailable"));
    assert!(ready.contains("\"leader\":false"));
    assert!(ready.contains("\"ready\":false"));

    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        async {
            let _ = shutdown_tx.send(true);
            let _ = task.await.unwrap();
        },
    )
    .await;
}
