use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use bintier_relay_gateway::clock::{Clock, ManualClock};
use bintier_relay_gateway::ledger::QuotaLedger;
use bintier_relay_gateway::policy::{RoomPolicy, TrafficPeriod};
use bintier_relay_gateway::store::{PolicyCache, RelayStore, RoomKey};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_db(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "bintier-relay-{label}-{}-{id}.db",
        std::process::id()
    ))
}

fn room() -> RoomKey {
    RoomKey {
        user_id: 7,
        network_id: "room-1".to_string(),
    }
}

fn daily_quota(bytes: u64) -> RoomPolicy {
    let mut policy = RoomPolicy::unlimited("room-1");
    policy.quota_bytes = Some(bytes);
    policy.quota_period = Some(TrafficPeriod::Daily);
    policy
}

#[tokio::test]
async fn quota_allows_exact_amount_then_blocks_until_next_utc_day() {
    let path = temp_db("quota");
    let store = RelayStore::open(&path).await.unwrap();
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = QuotaLedger::new(store.pool().clone(), clock.clone());
    let policy = daily_quota(100);
    let room = room();

    let first = ledger.consume(&room, &policy, 60).await.unwrap();
    assert_eq!(first.allowed_bytes, 60);
    assert_eq!(first.remaining_bytes, Some(40));
    assert!(!first.exhausted);

    let second = ledger.consume(&room, &policy, 60).await.unwrap();
    assert_eq!(second.allowed_bytes, 40);
    assert_eq!(second.remaining_bytes, Some(0));
    assert!(second.exhausted);

    let blocked = ledger.consume(&room, &policy, 1).await.unwrap();
    assert_eq!(blocked.allowed_bytes, 0);
    assert!(blocked.exhausted);
    assert_eq!(store.usage_bytes(&room, "D2026-12-16").await.unwrap(), 100);

    let manual = Arc::new(ManualClock::new(1_797_379_200_000));
    let resetting_clock: Arc<dyn Clock> = manual.clone();
    let same_clock_ledger = QuotaLedger::new(store.pool().clone(), resetting_clock);
    manual.advance_secs(86_400);
    let next_day = same_clock_ledger
        .consume(&room, &policy, 50)
        .await
        .unwrap();
    assert_eq!(next_day.allowed_bytes, 50);
    assert_eq!(store.usage_bytes(&room, "D2026-12-17").await.unwrap(), 50);

    drop(ledger);
    drop(same_clock_ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn clock_rollback_cannot_reset_an_exhausted_quota() {
    let path = temp_db("rollback");
    let store = RelayStore::open(&path).await.unwrap();
    let policy = daily_quota(10);
    let room = room();

    let later_clock: Arc<dyn Clock> =
        Arc::new(ManualClock::new(1_797_465_600_000));
    let later = QuotaLedger::new(store.pool().clone(), later_clock);
    assert_eq!(
        later.consume(&room, &policy, 10).await.unwrap().allowed_bytes,
        10
    );
    drop(later);

    let earlier_clock: Arc<dyn Clock> =
        Arc::new(ManualClock::new(1_797_379_200_000));
    let reopened = QuotaLedger::new(store.pool().clone(), earlier_clock);
    let decision = reopened.consume(&room, &policy, 1).await.unwrap();
    assert_eq!(decision.allowed_bytes, 0);
    assert!(decision.exhausted);
    assert_eq!(store.usage_bytes(&room, "D2026-12-17").await.unwrap(), 10);
    assert_eq!(store.usage_bytes(&room, "D2026-12-16").await.unwrap(), 0);

    drop(reopened);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn concurrent_connections_cannot_overspend_quota() {
    let path = temp_db("concurrent");
    let store = Arc::new(RelayStore::open(&path).await.unwrap());
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = Arc::new(QuotaLedger::new(store.pool().clone(), clock));
    let policy = daily_quota(1_000);
    let room = room();

    let mut tasks = Vec::new();
    for _ in 0..32 {
        let ledger = ledger.clone();
        let policy = policy.clone();
        let room = room.clone();
        tasks.push(tokio::spawn(async move {
            ledger.consume(&room, &policy, 100).await.unwrap().allowed_bytes
        }));
    }
    let mut total = 0;
    for task in tasks {
        total += task.await.unwrap();
    }
    assert_eq!(total, 1_000);
    assert_eq!(store.usage_bytes(&room, "D2026-12-16").await.unwrap(), 1_000);
    assert_eq!(
        ledger.consume(&room, &policy, 1).await.unwrap().allowed_bytes,
        0
    );

    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn multiple_gateway_ledgers_share_one_room_quota() {
    let path = temp_db("multi-instance-concurrent");
    let store_a = Arc::new(RelayStore::open(&path).await.unwrap());
    let store_b = Arc::new(RelayStore::open(&path).await.unwrap());
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger_a = Arc::new(QuotaLedger::new(store_a.pool().clone(), clock.clone()));
    let ledger_b = Arc::new(QuotaLedger::new(store_b.pool().clone(), clock));
    let policy = daily_quota(1_000);
    let room = room();

    let mut tasks = Vec::new();
    for index in 0..32 {
        let ledger = if index % 2 == 0 {
            ledger_a.clone()
        } else {
            ledger_b.clone()
        };
        let policy = policy.clone();
        let room = room.clone();
        tasks.push(tokio::spawn(async move {
            ledger
                .consume(&room, &policy, 100)
                .await
                .unwrap()
                .allowed_bytes
        }));
    }
    let mut total = 0;
    for task in tasks {
        total += task.await.unwrap();
    }
    assert_eq!(total, 1_000);
    assert_eq!(store_a.usage_bytes(&room, "D2026-12-16").await.unwrap(), 1_000);
    assert_eq!(store_b.usage_bytes(&room, "D2026-12-16").await.unwrap(), 1_000);
    assert_eq!(
        ledger_b
            .consume(&room, &policy, 1)
            .await
            .unwrap()
            .allowed_bytes,
        0
    );

    drop(ledger_a);
    drop(ledger_b);
    drop(store_a);
    drop(store_b);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn unlimited_policy_records_no_artificial_usage_and_store_roundtrips() {
    let path = temp_db("unlimited");
    let store = RelayStore::open(&path).await.unwrap();
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_797_379_200_000));
    let ledger = QuotaLedger::new(store.pool().clone(), clock);
    let room = room();
    let policy = RoomPolicy::unlimited("room-1");

    store.upsert_policy(&room, &policy, 1).await.unwrap();
    let loaded = store.list_policies().await.unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].0, room);
    assert_eq!(loaded[0].1, policy);
    let decision = ledger.consume(&room, &policy, 1_000_000).await.unwrap();
    assert_eq!(decision.allowed_bytes, 1_000_000);
    assert_eq!(decision.remaining_bytes, None);
    assert!(!decision.exhausted);
    assert_eq!(store.usage_bytes(&room, "D2026-12-16").await.unwrap(), 0);

    drop(ledger);
    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn policy_refresh_failure_discards_stale_snapshot() {
    let path = temp_db("policy-refresh-failure");
    let store = RelayStore::open(&path).await.unwrap();
    let cache = PolicyCache::empty();
    let room = room();
    let policy = daily_quota(100);

    store.upsert_policy(&room, &policy, 1).await.unwrap();
    cache.refresh_from(&store).await.unwrap();
    assert_eq!(cache.get(&room).await, Some(policy));

    sqlx::query("DROP TABLE bintier_relay_policies")
        .execute(store.pool())
        .await
        .unwrap();
    assert!(cache.refresh_from(&store).await.is_err());
    assert!(
        cache.get(&room).await.is_none(),
        "策略刷新失败后必须清空旧快照，不能沿用旧策略继续放行"
    );

    drop(store);
    let _ = std::fs::remove_file(&path);
}
