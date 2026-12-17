use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bintier_relay_gateway::clock::{Clock, ManualClock};
use bintier_relay_gateway::gateway::{GatewayOptions, RelayGateway};
use bintier_relay_gateway::ledger::QuotaLedger;
use bintier_relay_gateway::policy::RoomPolicy;
use bintier_relay_gateway::relay::GatewayStats;
use bintier_relay_gateway::store::{PolicyCache, RelayRoute, RelayStore, RoomKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_db(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "bintier-relay-leader-{label}-{}-{id}.db",
        std::process::id()
    ))
}

fn room() -> RoomKey {
    RoomKey {
        user_id: 21,
        network_id: "room-leader".to_string(),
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

async fn wait_until(label: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{label} 超时");
}

fn gateway(
    store: Arc<RelayStore>,
    ledger: Arc<QuotaLedger>,
    clock: Arc<dyn Clock>,
) -> RelayGateway {
    RelayGateway::new(
        store,
        ledger,
        PolicyCache::empty(),
        clock,
        GatewayOptions {
            reconcile_interval: Duration::from_millis(30),
            leader_lease: Duration::from_millis(300),
            ..GatewayOptions::default()
        },
        Arc::new(GatewayStats::default()),
    )
}

#[tokio::test]
async fn leader_lease_is_exclusive_renewable_and_released() {
    let path = temp_db("store");
    let store = RelayStore::open(&path).await.unwrap();
    assert!(
        store
            .acquire_or_renew_leader("leader-a", 1_000, 500)
            .await
            .unwrap()
    );
    assert!(
        !store
            .acquire_or_renew_leader("leader-b", 1_200, 500)
            .await
            .unwrap()
    );
    assert!(
        store
            .acquire_or_renew_leader("leader-a", 1_450, 500)
            .await
            .unwrap()
    );
    assert!(
        !store
            .acquire_or_renew_leader("leader-b", 1_949, 500)
            .await
            .unwrap()
    );
    assert!(
        store
            .acquire_or_renew_leader("leader-b", 1_951, 500)
            .await
            .unwrap()
    );
    store.release_leader("leader-a").await.unwrap();
    assert!(
        !store
            .acquire_or_renew_leader("leader-a", 1_960, 500)
            .await
            .unwrap()
    );
    store.release_leader("leader-b").await.unwrap();
    assert!(
        store
            .acquire_or_renew_leader("leader-a", 1_960, 500)
            .await
            .unwrap()
    );
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn standby_gateway_takes_over_only_after_lease_expiry() {
    let path = temp_db("failover");
    let store_a = Arc::new(open_store(&path).await);
    let store_b = Arc::new(open_store(&path).await);
    let clock = Arc::new(ManualClock::new(1_797_379_200_000));
    let clock_trait: Arc<dyn Clock> = clock.clone();
    let ledger_a = Arc::new(QuotaLedger::new(
        store_a.pool().clone(),
        clock_trait.clone(),
    ));
    let ledger_b = Arc::new(QuotaLedger::new(
        store_b.pool().clone(),
        clock_trait.clone(),
    ));
    let room = room();
    store_a
        .upsert_policy(&room, &RoomPolicy::unlimited("room-leader"), 1)
        .await
        .unwrap();
    let (upstream_address, mut collected) = spawn_collector().await;
    let gateway_port = unused_local_port().await;
    store_a
        .upsert_route(
            &RelayRoute {
                route_id: "route-leader".to_string(),
                room,
                node_id: "node-leader".to_string(),
                bind_host: "127.0.0.1".to_string(),
                bind_port: gateway_port,
                upstream_endpoint: format!("tcp://{upstream_address}"),
            },
            1,
        )
        .await
        .unwrap();

    let leader = gateway(store_a.clone(), ledger_a.clone(), clock_trait.clone());
    let leader_health = leader.health();
    let (_leader_stop_tx, leader_stop_rx) = watch::channel(false);
    let leader_task = tokio::spawn(leader.run(leader_stop_rx));
    wait_until("主网关就绪", || {
        let snapshot = leader_health.snapshot();
        snapshot.leader && snapshot.ready && snapshot.active_listeners == 1
    })
    .await;

    let standby = gateway(store_b.clone(), ledger_b.clone(), clock_trait);
    let standby_health = standby.health();
    let (standby_stop_tx, standby_stop_rx) = watch::channel(false);
    let standby_task = tokio::spawn(standby.run(standby_stop_rx));
    tokio::time::sleep(Duration::from_millis(160)).await;
    let snapshot = standby_health.snapshot();
    assert!(!snapshot.leader, "备用网关不能同时成为领导者");
    assert!(!snapshot.ready, "备用网关未持租约时不能就绪");
    assert_eq!(snapshot.active_listeners, 0, "备用网关不能并行监听");

    leader_task.abort();
    let _ = leader_task.await;
    tokio::time::sleep(Duration::from_millis(40)).await;
    clock.advance_millis(301);
    wait_until("备用网关接管监听", || {
        let snapshot = standby_health.snapshot();
        snapshot.leader && snapshot.ready && snapshot.active_listeners == 1
    })
    .await;

    let mut client = TcpStream::connect(("127.0.0.1", gateway_port))
        .await
        .unwrap();
    client.write_all(b"after-failover").await.unwrap();
    client.shutdown().await.unwrap();
    let received = tokio::time::timeout(Duration::from_secs(2), collected.recv())
        .await
        .expect("接管后应继续转发")
        .unwrap();
    assert_eq!(received, b"after-failover");

    standby_stop_tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(2), standby_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        store_a
            .acquire_or_renew_leader("next-leader", clock.now_millis() as i64, 300)
            .await
            .unwrap(),
        "主网关正常退出后应立即释放领导租约"
    );
    drop(ledger_a);
    drop(ledger_b);
    drop(store_a);
    drop(store_b);
    let _ = std::fs::remove_file(&path);
}
