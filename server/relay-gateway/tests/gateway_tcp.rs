use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bintier_relay_gateway::clock::{Clock, ManualClock};
use bintier_relay_gateway::gateway::{GatewayOptions, RelayGateway};
use bintier_relay_gateway::ledger::QuotaLedger;
use bintier_relay_gateway::policy::{RoomPolicy, TrafficPeriod};
use bintier_relay_gateway::relay::GatewayStats;
use bintier_relay_gateway::store::{PolicyCache, RelayRoute, RelayStore, RoomKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_db(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "bintier-relay-tcp-{label}-{}-{id}.db",
        std::process::id()
    ))
}

fn room() -> RoomKey {
    RoomKey {
        user_id: 11,
        network_id: "room-tcp".to_string(),
    }
}

async fn open_store(path: &Path) -> RelayStore {
    let store = RelayStore::open(path).await.unwrap();
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS networks (\
            user_id INTEGER NOT NULL, id TEXT NOT NULL, PRIMARY KEY(user_id, id))",
    )
    .execute(store.pool())
    .await
    .unwrap();
    let room = room();
    sqlx::query("INSERT OR IGNORE INTO networks (user_id, id) VALUES (?1, ?2)")
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(store.pool())
        .await
        .unwrap();
    store
}

fn policy(quota: Option<u64>, upload_bps: Option<u64>) -> RoomPolicy {
    let mut policy = RoomPolicy::unlimited("room-tcp");
    policy.quota_bytes = quota;
    policy.quota_period = quota.map(|_| TrafficPeriod::Daily);
    policy.upload_bps = upload_bps;
    policy
}

async fn unused_local_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

async fn spawn_collector() -> (SocketAddr, mpsc::UnboundedReceiver<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                let _ = stream.read_to_end(&mut bytes).await;
                let _ = tx.send(bytes);
            });
        }
    });
    (address, rx)
}

async fn spawn_echo() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = [0_u8; 4096];
                loop {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if stream.write_all(&buffer[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    address
}

async fn connect_with_retry(address: SocketAddr) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match TcpStream::connect(address).await {
            Ok(stream) => return stream,
            Err(_) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(err) => panic!("受管中继监听未启动：{err}"),
        }
    }
}

#[tokio::test]
async fn gateway_enforces_exact_quota_policy_reload_and_daily_reset() {
    let path = temp_db("quota");
    let store = Arc::new(open_store(&path).await);
    let clock = Arc::new(ManualClock::new(1_797_379_200_000));
    let clock_dyn: Arc<dyn Clock> = clock.clone();
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock_dyn.clone()));
    let policies = PolicyCache::empty();
    let stats = Arc::new(GatewayStats::default());
    let room = room();
    store
        .upsert_policy(&room, &policy(Some(64), None), 1)
        .await
        .unwrap();
    let (upstream_address, mut collected) = spawn_collector().await;
    let gateway_port = unused_local_port().await;
    let route = RelayRoute {
        route_id: "route-1".to_string(),
        room: room.clone(),
        node_id: "node-1".to_string(),
        bind_host: "127.0.0.1".to_string(),
        bind_port: gateway_port,
        upstream_endpoint: format!("tcp://{upstream_address}"),
    };
    store.upsert_route(&route, 1).await.unwrap();
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies.clone(),
        clock_dyn.clone(),
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            ..GatewayOptions::default()
        },
        stats.clone(),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();

    let mut first = connect_with_retry(gateway_address).await;
    first.write_all(&vec![7_u8; 100]).await.unwrap();
    let first_bytes = tokio::time::timeout(Duration::from_secs(2), collected.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first_bytes.len(), 64);
    drop(first);

    let mut second = connect_with_retry(gateway_address).await;
    second.write_all(&vec![9_u8; 32]).await.unwrap();
    let second_bytes = tokio::time::timeout(Duration::from_secs(2), collected.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(second_bytes.is_empty());
    drop(second);

    let mut unlimited = policy(None, None);
    unlimited.version = 2;
    store.upsert_policy(&room, &unlimited, 2).await.unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    let mut third = connect_with_retry(gateway_address).await;
    third.write_all(b"hello").await.unwrap();
    drop(third);
    let third_bytes = tokio::time::timeout(Duration::from_secs(2), collected.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(third_bytes, b"hello");

    let mut reset_policy = policy(Some(16), None);
    reset_policy.version = 3;
    store
        .upsert_policy(&room, &reset_policy, 3)
        .await
        .unwrap();
    clock.advance_secs(86_400);
    tokio::time::sleep(Duration::from_millis(120)).await;
    let mut fourth = connect_with_retry(gateway_address).await;
    fourth.write_all(b"0123456789abcdefXYZ").await.unwrap();
    drop(fourth);
    let fourth_bytes = tokio::time::timeout(Duration::from_secs(2), collected.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fourth_bytes, b"0123456789abcdef");

    let snapshot = stats.snapshot();
    assert!(snapshot.completed_connections >= 4);
    assert!(snapshot.quota_blocked_connections >= 2);

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(policies);
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

struct SteppingClock {
    started: Instant,
    base_millis: u64,
}

impl Clock for SteppingClock {
    fn now_millis(&self) -> u64 {
        self.base_millis
            .saturating_add(self.started.elapsed().as_millis() as u64)
    }
}

#[tokio::test]
async fn gateway_rate_limits_real_tcp_stream() {
    let path = temp_db("rate");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(SteppingClock {
        started: Instant::now(),
        base_millis: 1_797_379_200_000,
    });
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let stats = Arc::new(GatewayStats::default());
    let room = room();
    store
        .upsert_policy(&room, &policy(None, Some(32 * 1024)), 1)
        .await
        .unwrap();
    let (upstream_address, mut collected) = spawn_collector().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-rate".to_string(),
                room,
                node_id: "node-rate".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            ..GatewayOptions::default()
        },
        stats,
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();
    let mut client = connect_with_retry(gateway_address).await;
    let payload = vec![1_u8; 64 * 1024];
    let started = Instant::now();
    client.write_all(&payload).await.unwrap();
    client.shutdown().await.unwrap();
    let received = tokio::time::timeout(Duration::from_secs(4), collected.recv())
        .await
        .unwrap()
        .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(received.len(), payload.len());
    assert!(
        elapsed >= Duration::from_millis(800),
        "32 KiB/s、32 KiB 突发传 64 KiB 应至少耗时约 1 秒，实际 {elapsed:?}"
    );

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn gateway_shares_one_rate_limit_across_connections_in_a_room() {
    let path = temp_db("shared-rate");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(SteppingClock {
        started: Instant::now(),
        base_millis: 1_797_379_200_000,
    });
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    let mut limited = RoomPolicy::unlimited("room-tcp");
    limited.upload_bps = Some(8 * 1024);
    store.upsert_policy(&room, &limited, 1).await.unwrap();
    let (upstream_address, mut collected) = spawn_collector().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-shared-rate".to_string(),
                room,
                node_id: "node-shared-rate".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            ..GatewayOptions::default()
        },
        Arc::new(GatewayStats::default()),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();
    let mut first = connect_with_retry(gateway_address).await;
    let mut second = connect_with_retry(gateway_address).await;
    let payload = vec![2_u8; 16 * 1024];
    let started = Instant::now();
    let (first_write, second_write) = tokio::join!(
        async {
            first.write_all(&payload).await.unwrap();
            first.shutdown().await.unwrap();
        },
        async {
            second.write_all(&payload).await.unwrap();
            second.shutdown().await.unwrap();
        }
    );
    let _ = (first_write, second_write);
    let mut received_bytes = 0usize;
    for _ in 0..2 {
        let bytes = tokio::time::timeout(Duration::from_secs(6), collected.recv())
            .await
            .expect("共享限速下两条连接都应在观察窗口内传完")
            .unwrap();
        received_bytes += bytes.len();
    }
    let elapsed = started.elapsed();
    assert_eq!(received_bytes, 32 * 1024);
    assert!(
        elapsed >= Duration::from_millis(1_500),
        "8 KiB/s 房间共享桶在 16 KiB 突发后，第二条连接不能立即再传 16 KiB；实际耗时 {elapsed:?}"
    );

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn gateway_shares_one_rate_limit_across_nodes_of_one_room() {
    let path = temp_db("shared-rate-nodes");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(SteppingClock {
        started: Instant::now(),
        base_millis: 1_797_379_200_000,
    });
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    let mut limited = RoomPolicy::unlimited("room-tcp");
    limited.upload_bps = Some(8 * 1024);
    store.upsert_policy(&room, &limited, 1).await.unwrap();

    let (first_upstream, mut first_collected) = spawn_collector().await;
    let (second_upstream, mut second_collected) = spawn_collector().await;
    let first_gateway_port = unused_local_port().await;
    let second_gateway_port = unused_local_port().await;
    for (route_id, node_id, port, upstream) in [
        (
            "route-shared-node-a",
            "node-shared-rate-a",
            first_gateway_port,
            first_upstream,
        ),
        (
            "route-shared-node-b",
            "node-shared-rate-b",
            second_gateway_port,
            second_upstream,
        ),
    ] {
        store
            .upsert_route(
                &RelayRoute {
                    route_id: route_id.to_string(),
                    room: room.clone(),
                    node_id: node_id.to_string(),
                    bind_host: "127.0.0.1".to_string(),
                    bind_port: port,
                    upstream_endpoint: format!("tcp://{upstream}"),
                },
                1,
            )
            .await
            .unwrap();
    }
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            ..GatewayOptions::default()
        },
        Arc::new(GatewayStats::default()),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let first_address: SocketAddr = format!("127.0.0.1:{first_gateway_port}").parse().unwrap();
    let second_address: SocketAddr = format!("127.0.0.1:{second_gateway_port}").parse().unwrap();
    let mut first = connect_with_retry(first_address).await;
    let mut second = connect_with_retry(second_address).await;
    let payload = vec![3_u8; 16 * 1024];
    let started = Instant::now();
    let (first_write, second_write) = tokio::join!(
        async {
            first.write_all(&payload).await.unwrap();
            first.shutdown().await.unwrap();
        },
        async {
            second.write_all(&payload).await.unwrap();
            second.shutdown().await.unwrap();
        }
    );
    let _ = (first_write, second_write);
    let first_bytes = tokio::time::timeout(Duration::from_secs(6), first_collected.recv())
        .await
        .expect("共享限速下第一条路由应在观察窗口内传完")
        .unwrap();
    let second_bytes = tokio::time::timeout(Duration::from_secs(6), second_collected.recv())
        .await
        .expect("共享限速下第二条路由应在观察窗口内传完")
        .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(first_bytes.len(), 16 * 1024);
    assert_eq!(second_bytes.len(), 16 * 1024);
    assert!(
        elapsed >= Duration::from_millis(1_500),
        "同一房间两个节点路由必须共享令牌桶，不能各自获得 16 KiB 突发；实际耗时 {elapsed:?}"
    );

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn gateway_keeps_upload_and_download_buckets_independent() {
    let path = temp_db("separate-direction-rate");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(SteppingClock {
        started: Instant::now(),
        base_millis: 1_797_379_200_000,
    });
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    let mut limited = RoomPolicy::unlimited("room-tcp");
    limited.upload_bps = Some(1_024);
    limited.download_bps = Some(1_024);
    store.upsert_policy(&room, &limited, 1).await.unwrap();
    let upstream_address = spawn_echo().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-separate-rate".to_string(),
                room,
                node_id: "node-separate-rate".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            ..GatewayOptions::default()
        },
        Arc::new(GatewayStats::default()),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();
    let mut client = connect_with_retry(gateway_address).await;
    let payload = vec![3_u8; 16 * 1024];
    let started = Instant::now();
    client.write_all(&payload).await.unwrap();
    let mut received = vec![0_u8; payload.len()];
    tokio::time::timeout(Duration::from_secs(3), client.read_exact(&mut received))
        .await
        .expect("下行应使用独立的满额令牌桶立即回显，而不是等待上行桶补充")
        .unwrap();
    assert_eq!(received, payload);
    assert!(started.elapsed() < Duration::from_secs(2));

    drop(client);
    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn removing_enforced_route_closes_existing_connection() {
    let path = temp_db("revoke");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    store
        .upsert_policy(&room, &policy(None, None), 1)
        .await
        .unwrap();
    let upstream_address = spawn_echo().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-revoke".to_string(),
                room: room.clone(),
                node_id: "node-revoke".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let stats = Arc::new(GatewayStats::default());
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            ..GatewayOptions::default()
        },
        stats.clone(),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();
    let mut client = connect_with_retry(gateway_address).await;
    client.write_all(b"before").await.unwrap();
    let mut echoed = [0_u8; 6];
    tokio::time::timeout(Duration::from_secs(2), client.read_exact(&mut echoed))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&echoed, b"before");

    store.delete_policy(&room).await.unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let _ = client.write_all(b"after").await;
    let mut trailing = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(2), client.read_to_end(&mut trailing))
        .await
        .expect("撤销策略后现有连接应在观察窗口内关闭");
    assert!(result.is_ok() || trailing.is_empty());
    let deadline = Instant::now() + Duration::from_secs(2);
    while stats.snapshot().active_connections != 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stats.snapshot().active_connections, 0);

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn deleting_official_network_stops_managed_listener_without_state_cleanup() {
    let path = temp_db("deleted-network");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    store
        .upsert_policy(&room, &policy(None, None), 1)
        .await
        .unwrap();
    let upstream_address = spawn_echo().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-deleted-network".to_string(),
                room: room.clone(),
                node_id: "node-deleted-network".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let stats = Arc::new(GatewayStats::default());
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            ..GatewayOptions::default()
        },
        stats.clone(),
    );
    let health = gateway.health();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();
    let mut client = connect_with_retry(gateway_address).await;
    client.write_all(b"before").await.unwrap();
    let mut echoed = [0_u8; 6];
    tokio::time::timeout(Duration::from_secs(2), client.read_exact(&mut echoed))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&echoed, b"before");

    sqlx::query("DELETE FROM networks WHERE user_id = ?1 AND id = ?2")
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(store.pool())
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while (!health.snapshot().ready || health.snapshot().active_listeners != 0)
        && Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let snapshot = health.snapshot();
    assert!(snapshot.ready);
    assert_eq!(snapshot.desired_routes, 0);
    assert_eq!(snapshot.active_listeners, 0);
    assert!(store.policy_for_room(&room).await.unwrap().is_some());
    assert!(!store.list_routes_for_room(&room).await.unwrap().is_empty());

    let _ = client.write_all(b"after").await;
    let mut trailing = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(2), client.read_to_end(&mut trailing))
        .await
        .expect("官方房间消失后现有连接应在观察窗口内关闭");
    assert!(result.is_ok() || trailing.is_empty());
    assert!(TcpStream::connect(gateway_address).await.is_err());

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn route_reconcile_failure_stops_listeners_and_existing_connections() {
    let path = temp_db("route-query-failure");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    store
        .upsert_policy(&room, &policy(None, None), 1)
        .await
        .unwrap();
    let upstream_address = spawn_echo().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-query-failure".to_string(),
                room,
                node_id: "node-query-failure".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            ..GatewayOptions::default()
        },
        Arc::new(GatewayStats::default()),
    );
    let health = gateway.health();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();
    let mut client = connect_with_retry(gateway_address).await;
    client.write_all(b"before").await.unwrap();
    let mut echoed = [0_u8; 6];
    tokio::time::timeout(Duration::from_secs(2), client.read_exact(&mut echoed))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&echoed, b"before");

    sqlx::query("DROP TABLE bintier_relay_routes")
        .execute(store.pool())
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while health.snapshot().ready && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!health.snapshot().ready);
    assert_eq!(health.snapshot().active_listeners, 0);

    let _ = client.write_all(b"after").await;
    let mut trailing = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(2), client.read_to_end(&mut trailing))
        .await
        .expect("路由对账失败后现有连接必须在观察窗口内关闭");
    assert!(result.is_ok() || trailing.is_empty());
    assert!(
        TcpStream::connect(gateway_address).await.is_err(),
        "路由对账失败后不能继续接受新连接"
    );

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn per_room_connection_limit_rejects_new_connections_and_releases_on_close() {
    let path = temp_db("connection-limit");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    store
        .upsert_policy(&room, &policy(None, None), 1)
        .await
        .unwrap();
    let upstream_address = spawn_echo().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-limit".to_string(),
                room,
                node_id: "node-limit".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let stats = Arc::new(GatewayStats::default());
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            max_connections_per_room: 1,
            max_total_connections: 4,
            ..GatewayOptions::default()
        },
        stats.clone(),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();

    let mut first = connect_with_retry(gateway_address).await;
    first.write_all(b"first").await.unwrap();
    let mut echoed = [0_u8; 5];
    tokio::time::timeout(Duration::from_secs(2), first.read_exact(&mut echoed))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&echoed, b"first");

    let mut second = TcpStream::connect(gateway_address).await.unwrap();
    let _ = second.write_all(b"must-not-pass").await;
    let mut refused = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), second.read_to_end(&mut refused))
        .await
        .expect("超过房间连接上限的连接应被网关主动关闭");
    assert!(refused.is_empty());
    let deadline = Instant::now() + Duration::from_secs(2);
    while stats.snapshot().rejected_connections == 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stats.snapshot().rejected_connections, 1);

    drop(first);
    let deadline = Instant::now() + Duration::from_secs(2);
    while stats.snapshot().active_connections != 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stats.snapshot().active_connections, 0);
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut third = connect_with_retry(gateway_address).await;
    third.write_all(b"third").await.unwrap();
    let mut echoed = [0_u8; 5];
    tokio::time::timeout(Duration::from_secs(2), third.read_exact(&mut echoed))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&echoed, b"third");

    drop(third);
    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn idle_connection_does_not_consume_room_permit_before_first_byte() {
    let path = temp_db("first-byte");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    store
        .upsert_policy(&room, &policy(None, None), 1)
        .await
        .unwrap();
    let upstream_address = spawn_echo().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-first-byte".to_string(),
                room,
                node_id: "node-first-byte".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let stats = Arc::new(GatewayStats::default());
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            max_connections_per_room: 1,
            max_total_connections: 4,
            first_byte_timeout: Duration::from_millis(400),
            ..GatewayOptions::default()
        },
        stats.clone(),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();

    let mut idle = connect_with_retry(gateway_address).await;
    tokio::time::sleep(Duration::from_millis(80)).await;

    let mut active = connect_with_retry(gateway_address).await;
    active.write_all(b"active").await.unwrap();
    let mut echoed = [0_u8; 6];
    tokio::time::timeout(Duration::from_secs(2), active.read_exact(&mut echoed))
        .await
        .expect("空闲连接不应抢占房间连接许可")
        .unwrap();
    assert_eq!(&echoed, b"active");
    drop(active);

    let mut trailing = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), idle.read_to_end(&mut trailing))
        .await
        .expect("空闲连接应在首包超时后被关闭")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while stats.snapshot().rejected_first_byte_timeout == 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let snapshot = stats.snapshot();
    assert_eq!(snapshot.rejected_first_byte_timeout, 1);
    assert_eq!(snapshot.rejected_connection_limit, 0);

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn pending_connections_are_bounded_before_first_byte() {
    let path = temp_db("pending-limit");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    store
        .upsert_policy(&room, &policy(None, None), 1)
        .await
        .unwrap();
    let upstream_address = spawn_echo().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-pending-limit".to_string(),
                room,
                node_id: "node-pending-limit".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let stats = Arc::new(GatewayStats::default());
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            max_connections_per_room: 2,
            max_total_connections: 4,
            max_pending_connections: 1,
            first_byte_timeout: Duration::from_secs(2),
            ..GatewayOptions::default()
        },
        stats.clone(),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();

    let mut idle = connect_with_retry(gateway_address).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let mut extra = connect_with_retry(gateway_address).await;
    let mut rejected = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), extra.read_to_end(&mut rejected))
        .await
        .expect("超过等待首包上限的连接必须立即关闭")
        .unwrap();
    assert!(rejected.is_empty());
    let deadline = Instant::now() + Duration::from_secs(2);
    while stats.snapshot().rejected_pending_limit == 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stats.snapshot().rejected_pending_limit, 1);

    idle.write_all(b"ok").await.unwrap();
    let mut echoed = [0_u8; 2];
    tokio::time::timeout(Duration::from_secs(2), idle.read_exact(&mut echoed))
        .await
        .expect("发送首包后应释放等待名额并正常转发")
        .unwrap();
    assert_eq!(&echoed, b"ok");
    drop(idle);

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn idle_timeout_resets_on_activity_and_releases_connection() {
    let path = temp_db("idle-timeout");
    let store = Arc::new(open_store(&path).await);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock.clone()));
    let policies = PolicyCache::empty();
    let room = room();
    store
        .upsert_policy(&room, &policy(None, None), 1)
        .await
        .unwrap();
    let upstream_address = spawn_echo().await;
    let gateway_port = unused_local_port().await;
    store
        .upsert_route(
            &RelayRoute {
                route_id: "route-idle-timeout".to_string(),
                room,
                node_id: "node-idle-timeout".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();
    let stats = Arc::new(GatewayStats::default());
    let gateway = RelayGateway::new(
        store.clone(),
        ledger.clone(),
        policies,
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            idle_timeout: Duration::from_millis(250),
            ..GatewayOptions::default()
        },
        stats.clone(),
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(gateway.run(shutdown_rx));
    let gateway_address: SocketAddr = format!("127.0.0.1:{gateway_port}").parse().unwrap();
    let mut client = connect_with_retry(gateway_address).await;

    for byte in [b'a', b'b', b'c', b'd'] {
        tokio::time::sleep(Duration::from_millis(100)).await;
        client.write_all(&[byte]).await.unwrap();
        let mut echoed = [0_u8; 1];
        tokio::time::timeout(Duration::from_secs(1), client.read_exact(&mut echoed))
            .await
            .expect("持续有数据时连接不能被空闲超时误断")
            .unwrap();
        assert_eq!(echoed[0], byte);
    }

    let closed_at = Instant::now();
    let mut trailing = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), client.read_to_end(&mut trailing))
        .await
        .expect("最后活动超过空闲阈值后连接必须关闭")
        .unwrap();
    assert!(closed_at.elapsed() >= Duration::from_millis(120));
    assert!(trailing.is_empty());
    let deadline = Instant::now() + Duration::from_secs(2);
    while stats.snapshot().active_connections != 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stats.snapshot().active_connections, 0);

    drop(shutdown_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}
