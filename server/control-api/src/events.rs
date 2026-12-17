//! 按用户分发的事件总线，用于 SSE 推送轻量失效提示。
//!
//! 事件只包含类别与每用户修订号；真正的数据仍由客户端带着会话令牌重新拉取。
//! 因此推送帧里不会出现用户名、machine_id、地址、密钥或令牌。多实例共享
//! SQLite 中的失效事件；本实例仍立即分发，其他实例轮询后只转发给本地连接。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use tokio::sync::{broadcast, mpsc};

/// 客户端需要重新拉取的视图类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Friends,
    Rooms,
    Notifications,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Friends => "friends",
            EventKind::Rooms => "rooms",
            EventKind::Notifications => "notifications",
        }
    }
}

/// 需要终止的会话范围。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionTarget {
    /// 值始终是会话 ID 的 SHA-256 摘要，不保存明文会话 ID。
    Only(String),
    Except(String),
    All,
}

impl SessionTarget {
    fn matches_hash(&self, session_hash: &str) -> bool {
        match self {
            SessionTarget::Only(hash) => hash == session_hash,
            SessionTarget::Except(hash) => hash != session_hash,
            SessionTarget::All => true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum BusEvent {
    Change { kind: EventKind, revision: u64 },
    Session { target: SessionTarget, reason: &'static str },
}

#[derive(Debug, PartialEq, Eq)]
pub enum SubscribeError {
    TooMany,
}

const DEFAULT_CAPACITY: usize = 32;
const DEFAULT_MAX_SUBSCRIBERS: usize = 8;
const SHARED_QUEUE_CAPACITY: usize = 1024;
const SHARED_EVENT_BATCH: i64 = 256;
const SHARED_EVENT_RETENTION_MS: i64 = 60 * 60 * 1000;
const SHARED_POLL_INTERVAL: Duration = Duration::from_millis(200);
const SHARED_CLEANUP_INTERVAL: Duration = Duration::from_secs(30);
const SSE_LEASE_TTL_MS: i64 = 30_000;
pub const SSE_LEASE_RENEW_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
struct SharedConfig {
    poll_interval: Duration,
    cleanup_interval: Duration,
    retention_ms: i64,
}

impl Default for SharedConfig {
    fn default() -> Self {
        Self {
            poll_interval: SHARED_POLL_INTERVAL,
            cleanup_interval: SHARED_CLEANUP_INTERVAL,
            retention_ms: SHARED_EVENT_RETENTION_MS,
        }
    }
}

#[derive(Debug, Clone)]
enum EventPayload {
    Change {
        kind: EventKind,
    },
    Session {
        target: SessionTarget,
        reason: &'static str,
    },
}

#[derive(Debug, Clone)]
struct QueuedEvent {
    origin_id: String,
    user_id: i64,
    payload: EventPayload,
}

#[derive(Clone)]
struct SharedSink {
    tx: mpsc::Sender<QueuedEvent>,
    instance_id: String,
}

struct UserState {
    tx: broadcast::Sender<BusEvent>,
    revision: u64,
    subscribers: usize,
}

pub struct EventBus {
    users: Mutex<HashMap<i64, UserState>>,
    capacity: usize,
    max_subscribers: usize,
    shared: Option<SharedSink>,
    pool: Option<SqlitePool>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_CAPACITY, DEFAULT_MAX_SUBSCRIBERS)
    }

    pub fn with_limits(capacity: usize, max_subscribers: usize) -> Self {
        Self {
            users: Mutex::new(HashMap::new()),
            capacity: capacity.max(1),
            max_subscribers: max_subscribers.max(1),
            shared: None,
            pool: None,
        }
    }

    /// 创建共享 SQLite 事件总线。其他实例写入的事件会在本地连接间分发。
    pub async fn shared(pool: SqlitePool) -> Result<Arc<Self>, sqlx::Error> {
        Self::shared_with_config(pool, SharedConfig::default()).await
    }

    async fn shared_with_config(
        pool: SqlitePool,
        config: SharedConfig,
    ) -> Result<Arc<Self>, sqlx::Error> {
        init_shared_events(&pool).await?;
        let now = now_millis();
        purge_expired_shared_events(&pool, config.retention_ms, now).await?;
        let cursor: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(id), 0) FROM bintier_control_events",
        )
        .fetch_one(&pool)
        .await?;
        let instance_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = mpsc::channel(SHARED_QUEUE_CAPACITY);
        let bus = Arc::new(Self {
            users: Mutex::new(HashMap::new()),
            capacity: DEFAULT_CAPACITY,
            max_subscribers: DEFAULT_MAX_SUBSCRIBERS,
            shared: Some(SharedSink {
                tx,
                instance_id: instance_id.clone(),
            }),
            pool: Some(pool.clone()),
        });
        tokio::spawn(run_shared_writer(pool.clone(), rx));
        tokio::spawn(run_shared_poller(
            pool,
            instance_id,
            cursor,
            Arc::downgrade(&bus),
            config,
        ));
        Ok(bus)
    }

    /// 订阅某个用户的变更事件。返回的 `Subscription` 释放时自动减员。
    pub fn subscribe(
        self: &Arc<Self>,
        user_id: i64,
        session_id: String,
    ) -> Result<(Subscription, broadcast::Receiver<BusEvent>), SubscribeError> {
        let mut map = self.users.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = map.get(&user_id) {
            if state.subscribers >= self.max_subscribers {
                return Err(SubscribeError::TooMany);
            }
        }
        let state = map.entry(user_id).or_insert_with(|| UserState {
            tx: broadcast::channel(self.capacity).0,
            revision: 0,
            subscribers: 0,
        });
        state.subscribers += 1;
        let rx = state.tx.subscribe();
        drop(map);
        Ok((
            Subscription {
                bus: Arc::clone(self),
                user_id,
                session_hash: hash_session_id(&session_id),
            },
            rx,
        ))
    }

    /// 占用一个跨实例的 SSE 连接名额。仅共享模式会写库；单实例内存模式直接返回空租约。
    pub async fn acquire_sse_lease(
        &self,
        user_id: i64,
    ) -> Result<SseLease, SseLeaseError> {
        let Some(pool) = &self.pool else {
            return Ok(SseLease { shared: None });
        };
        let lease_id = uuid::Uuid::new_v4().to_string();
        let now = now_millis();
        let mut tx = crate::sqlite_tx::begin_immediate(pool).await?;
        sqlx::query("DELETE FROM bintier_control_sse_leases WHERE expires_at_ms <= ?1")
            .bind(now)
            .execute(&mut *tx)
            .await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_control_sse_leases WHERE user_id = ?1",
        )
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await?;
        if count >= self.max_subscribers as i64 {
            tx.rollback().await?;
            return Err(SseLeaseError::TooMany);
        }
        sqlx::query(
            "INSERT INTO bintier_control_sse_leases \
                (lease_id, user_id, expires_at_ms) VALUES (?1, ?2, ?3)",
        )
        .bind(&lease_id)
        .bind(user_id)
        .bind(now.saturating_add(SSE_LEASE_TTL_MS))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(SseLease {
            shared: Some(SharedSseLease {
                pool: pool.clone(),
                lease_id,
            }),
        })
    }

    pub fn subscriber_count(&self, user_id: i64) -> usize {
        self.users
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user_id)
            .map(|s| s.subscribers)
            .unwrap_or(0)
    }

    /// 通知某个用户的视图可能已变化。本地无订阅者时跳过广播，共享模式仍写入通道供其他实例分发。
    pub fn publish(&self, user_id: i64, kind: EventKind) {
        self.deliver_local_change(user_id, kind);
        self.enqueue(user_id, EventPayload::Change { kind });
    }

    pub fn publish_many(&self, user_ids: &[i64], kind: EventKind) {
        let unique: HashSet<i64> = user_ids.iter().copied().collect();
        for user_id in unique {
            self.publish(user_id, kind);
        }
    }

    pub fn disconnect_session(&self, user_id: i64, session_id: &str, reason: &'static str) {
        self.send_session(
            user_id,
            SessionTarget::Only(hash_session_id(session_id)),
            reason,
        );
    }

    pub fn disconnect_user_except(
        &self,
        user_id: i64,
        keep_session_id: &str,
        reason: &'static str,
    ) {
        self.send_session(
            user_id,
            SessionTarget::Except(hash_session_id(keep_session_id)),
            reason,
        );
    }

    pub fn disconnect_user(&self, user_id: i64, reason: &'static str) {
        self.send_session(user_id, SessionTarget::All, reason);
    }

    fn send_session(&self, user_id: i64, target: SessionTarget, reason: &'static str) {
        let reason = safe_reason(reason);
        self.deliver_local_session(user_id, target.clone(), reason);
        self.enqueue(
            user_id,
            EventPayload::Session {
                target,
                reason,
            },
        );
    }

    fn deliver_local_change(&self, user_id: i64, kind: EventKind) {
        let mut map = self.users.lock().unwrap_or_else(|e| e.into_inner());
        let Some(state) = map.get_mut(&user_id) else {
            return;
        };
        state.revision = state.revision.wrapping_add(1);
        let revision = state.revision;
        let _ = state.tx.send(BusEvent::Change { kind, revision });
    }

    fn deliver_local_session(&self, user_id: i64, target: SessionTarget, reason: &'static str) {
        let map = self.users.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = map.get(&user_id) {
            let _ = state.tx.send(BusEvent::Session { target, reason });
        }
    }

    fn deliver_remote(&self, user_id: i64, payload: EventPayload) {
        match payload {
            EventPayload::Change { kind } => self.deliver_local_change(user_id, kind),
            EventPayload::Session { target, reason } => {
                self.deliver_local_session(user_id, target, reason)
            }
        }
    }

    fn enqueue(&self, user_id: i64, payload: EventPayload) {
        let Some(shared) = &self.shared else {
            return;
        };
        let event = QueuedEvent {
            origin_id: shared.instance_id.clone(),
            user_id,
            payload,
        };
        match shared.tx.try_send(event) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                tracing::warn!(
                    event = "shared_event_queue_full",
                    "共享事件队列已满，跳过本次实时推送"
                );
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                tracing::warn!(
                    event = "shared_event_queue_closed",
                    "共享事件队列已关闭，跳过本次实时推送"
                );
            }
        }
    }

    fn unsubscribe(&self, user_id: i64) {
        let mut map = self.users.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = map.get_mut(&user_id) {
            state.subscribers = state.subscribers.saturating_sub(1);
            if state.subscribers == 0 {
                map.remove(&user_id);
            }
        }
    }
}

#[derive(Debug)]
pub enum SseLeaseError {
    TooMany,
    Db(sqlx::Error),
}

impl From<sqlx::Error> for SseLeaseError {
    fn from(error: sqlx::Error) -> Self {
        SseLeaseError::Db(error)
    }
}

struct SharedSseLease {
    pool: SqlitePool,
    lease_id: String,
}

/// SSE 连接名额租约：`renew` 返回 `false` 表示租约已过期或被回收，调用方应结束该连接。
pub struct SseLease {
    shared: Option<SharedSseLease>,
}

impl SseLease {
    pub async fn renew(&self) -> Result<bool, sqlx::Error> {
        let Some(shared) = &self.shared else {
            return Ok(true);
        };
        let now = now_millis();
        let done = sqlx::query(
            "UPDATE bintier_control_sse_leases SET expires_at_ms = ?1 \
             WHERE lease_id = ?2 AND expires_at_ms > ?3",
        )
        .bind(now.saturating_add(SSE_LEASE_TTL_MS))
        .bind(&shared.lease_id)
        .bind(now)
        .execute(&shared.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }
}

impl Drop for SseLease {
    fn drop(&mut self) {
        let Some(shared) = self.shared.take() else {
            return;
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = sqlx::query(
                    "DELETE FROM bintier_control_sse_leases WHERE lease_id = ?1",
                )
                .bind(&shared.lease_id)
                .execute(&shared.pool)
                .await;
            });
        }
    }
}

/// 订阅凭据：释放时从总线摘除连接。
pub struct Subscription {
    bus: Arc<EventBus>,
    user_id: i64,
    session_hash: String,
}

impl Subscription {
    /// 该事件是否应终止当前 SSE 连接。
    pub fn session_ended(&self, event: &BusEvent) -> Option<&'static str> {
        match event {
            BusEvent::Session { target, reason } if target.matches_hash(&self.session_hash) => {
                Some(reason)
            }
            _ => None,
        }
    }

    pub fn session_matches(&self, target: &SessionTarget) -> bool {
        target.matches_hash(&self.session_hash)
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.bus.unsubscribe(self.user_id);
    }
}

fn hash_session_id(session_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"bintier-event-session:");
    hasher.update(session_id.as_bytes());
    hex::encode(hasher.finalize())
}

fn is_session_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn safe_reason(reason: &str) -> &'static str {
    match reason {
        "replaced" => "replaced",
        "expired" => "expired",
        "revoked" => "revoked",
        _ => "revoked",
    }
}

fn decode_reason(reason: Option<&str>) -> Option<&'static str> {
    match reason? {
        "replaced" => Some("replaced"),
        "expired" => Some("expired"),
        "revoked" => Some("revoked"),
        _ => None,
    }
}

fn target_columns(target: &SessionTarget) -> (&'static str, Option<&str>) {
    match target {
        SessionTarget::Only(hash) => ("only", Some(hash.as_str())),
        SessionTarget::Except(hash) => ("except", Some(hash.as_str())),
        SessionTarget::All => ("all", None),
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

async fn init_shared_events(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    for sql in [
        "CREATE TABLE IF NOT EXISTS bintier_control_events (\
            id INTEGER PRIMARY KEY AUTOINCREMENT, \
            origin_id TEXT NOT NULL, \
            user_id INTEGER NOT NULL, \
            kind TEXT NOT NULL CHECK (\
                kind IN ('friends', 'rooms', 'notifications', 'session')), \
            target_kind TEXT CHECK (\
                target_kind IS NULL OR target_kind IN ('all', 'only', 'except')), \
            session_hash TEXT, \
            reason TEXT, \
            created_at_ms INTEGER NOT NULL)",
        "CREATE INDEX IF NOT EXISTS idx_bintier_control_events_created_at \
            ON bintier_control_events(created_at_ms)",
        "CREATE TABLE IF NOT EXISTS bintier_control_sse_leases (\
            lease_id TEXT PRIMARY KEY, \
            user_id INTEGER NOT NULL, \
            expires_at_ms INTEGER NOT NULL)",
        "CREATE INDEX IF NOT EXISTS idx_bintier_control_sse_leases_user \
            ON bintier_control_sse_leases(user_id, expires_at_ms)",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}

async fn purge_expired_shared_events(
    pool: &SqlitePool,
    retention_ms: i64,
    now_ms: i64,
) -> Result<u64, sqlx::Error> {
    let cutoff = now_ms.saturating_sub(retention_ms.max(0));
    let result = sqlx::query(
        "DELETE FROM bintier_control_events WHERE created_at_ms < ?1",
    )
    .bind(cutoff)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

async fn persist_shared_event(
    pool: &SqlitePool,
    event: &QueuedEvent,
) -> Result<(), sqlx::Error> {
    let (kind, target_kind, session_hash, reason) = match &event.payload {
        EventPayload::Change { kind } => (kind.as_str(), None, None, None),
        EventPayload::Session { target, reason } => {
            let (target_kind, session_hash) = target_columns(target);
            ("session", Some(target_kind), session_hash, Some(*reason))
        }
    };
    sqlx::query(
        "INSERT INTO bintier_control_events \
            (origin_id, user_id, kind, target_kind, session_hash, reason, created_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(&event.origin_id)
    .bind(event.user_id)
    .bind(kind)
    .bind(target_kind)
    .bind(session_hash)
    .bind(reason)
    .bind(now_millis())
    .execute(pool)
    .await?;
    Ok(())
}

async fn run_shared_writer(pool: SqlitePool, mut rx: mpsc::Receiver<QueuedEvent>) {
    let mut failing = false;
    while let Some(event) = rx.recv().await {
        match persist_shared_event(&pool, &event).await {
            Ok(()) => {
                if failing {
                    failing = false;
                    tracing::info!(
                        event = "shared_event_store_recovered",
                        "共享事件存储已恢复"
                    );
                }
            }
            Err(_) => {
                if !failing {
                    failing = true;
                    tracing::warn!(
                        event = "shared_event_store_failed",
                        "共享事件写入失败，其他实例将依赖轮询刷新"
                    );
                }
            }
        }
    }
}

struct StoredEvent {
    id: i64,
    origin_id: String,
    user_id: i64,
    kind: String,
    target_kind: Option<String>,
    session_hash: Option<String>,
    reason: Option<String>,
}

fn decode_payload(row: &StoredEvent) -> Option<EventPayload> {
    match row.kind.as_str() {
        "friends" => Some(EventPayload::Change {
            kind: EventKind::Friends,
        }),
        "rooms" => Some(EventPayload::Change {
            kind: EventKind::Rooms,
        }),
        "notifications" => Some(EventPayload::Change {
            kind: EventKind::Notifications,
        }),
        "session" => {
            let target = match row.target_kind.as_deref()? {
                "all" => SessionTarget::All,
                "only" => {
                    let hash = row.session_hash.as_deref()?;
                    if !is_session_hash(hash) {
                        return None;
                    }
                    SessionTarget::Only(hash.to_string())
                }
                "except" => {
                    let hash = row.session_hash.as_deref()?;
                    if !is_session_hash(hash) {
                        return None;
                    }
                    SessionTarget::Except(hash.to_string())
                }
                _ => return None,
            };
            let reason = decode_reason(row.reason.as_deref())?;
            Some(EventPayload::Session { target, reason })
        }
        _ => None,
    }
}

async fn fetch_shared_events(
    pool: &SqlitePool,
    after_id: i64,
) -> Result<Vec<StoredEvent>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT id, origin_id, user_id, kind, target_kind, session_hash, reason \
         FROM bintier_control_events WHERE id > ?1 ORDER BY id LIMIT ?2",
    )
    .bind(after_id)
    .bind(SHARED_EVENT_BATCH)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| StoredEvent {
            id: row.get("id"),
            origin_id: row.get("origin_id"),
            user_id: row.get("user_id"),
            kind: row.get("kind"),
            target_kind: row.get("target_kind"),
            session_hash: row.get("session_hash"),
            reason: row.get("reason"),
        })
        .collect())
}

async fn run_shared_poller(
    pool: SqlitePool,
    instance_id: String,
    mut cursor: i64,
    bus: Weak<EventBus>,
    config: SharedConfig,
) {
    let mut ticker = tokio::time::interval(config.poll_interval.max(Duration::from_millis(1)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let cleanup_interval = config.cleanup_interval.max(Duration::from_millis(1));
    let mut next_cleanup = Instant::now() + cleanup_interval;
    let mut poll_failing = false;
    let mut cleanup_failing = false;
    loop {
        ticker.tick().await;
        let Some(bus_ref) = bus.upgrade() else {
            break;
        };
        loop {
            match fetch_shared_events(&pool, cursor).await {
                Ok(rows) => {
                    if poll_failing {
                        poll_failing = false;
                        tracing::info!(
                            event = "shared_event_poll_recovered",
                            "共享事件读取已恢复"
                        );
                    }
                    let batch_done = rows.len() < SHARED_EVENT_BATCH as usize;
                    for row in rows {
                        cursor = row.id;
                        if row.origin_id == instance_id {
                            continue;
                        }
                        if let Some(payload) = decode_payload(&row) {
                            bus_ref.deliver_remote(row.user_id, payload);
                        }
                    }
                    if batch_done {
                        break;
                    }
                }
                Err(_) => {
                    if !poll_failing {
                        poll_failing = true;
                        tracing::warn!(
                            event = "shared_event_poll_failed",
                            "共享事件读取失败，SSE 实时提示暂不可用"
                        );
                    }
                    break;
                }
            }
        }
        drop(bus_ref);
        if Instant::now() >= next_cleanup {
            match purge_expired_shared_events(&pool, config.retention_ms, now_millis()).await {
                Ok(_) => {
                    if cleanup_failing {
                        cleanup_failing = false;
                        tracing::info!(
                            event = "shared_event_cleanup_recovered",
                            "共享事件清理已恢复"
                        );
                    }
                }
                Err(_) => {
                    if !cleanup_failing {
                        cleanup_failing = true;
                        tracing::warn!(
                            event = "shared_event_cleanup_failed",
                            "共享事件过期清理失败"
                        );
                    }
                }
            }
            next_cleanup = Instant::now() + cleanup_interval;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_fans_out_per_user_with_revisions() {
        let bus = Arc::new(EventBus::new());
        let (sub_a, mut rx_a) = bus.subscribe(1, "s1".into()).unwrap();
        let (_sub_b, mut rx_b) = bus.subscribe(1, "s2".into()).unwrap();
        let (_sub_other, mut rx_other) = bus.subscribe(2, "s3".into()).unwrap();
        assert_eq!(bus.subscriber_count(1), 2);

        bus.publish(1, EventKind::Friends);
        bus.publish(1, EventKind::Rooms);
        assert!(matches!(
            rx_a.try_recv().unwrap(),
            BusEvent::Change { kind: EventKind::Friends, revision: 1 }
        ));
        assert!(matches!(
            rx_a.try_recv().unwrap(),
            BusEvent::Change { kind: EventKind::Rooms, revision: 2 }
        ));
        assert!(rx_b.try_recv().is_ok());
        assert!(rx_other.try_recv().is_err());

        drop(sub_a);
        assert_eq!(bus.subscriber_count(1), 1);
        drop(_sub_b);
        assert_eq!(bus.subscriber_count(1), 0);
        let _ = _sub_other;
    }

    #[test]
    fn subscription_limit_is_enforced_and_freed() {
        let bus = Arc::new(EventBus::with_limits(4, 2));
        let (a, _ra) = bus.subscribe(1, "s1".into()).unwrap();
        let _b = bus.subscribe(1, "s2".into()).unwrap();
        assert_eq!(bus.subscribe(1, "s3".into()).err(), Some(SubscribeError::TooMany));
        drop(a);
        assert!(bus.subscribe(1, "s3".into()).is_ok());
    }

    #[test]
    fn session_targets_match_only_intended_sessions() {
        let bus = Arc::new(EventBus::new());
        let (sub, mut rx) = bus.subscribe(7, "s1".into()).unwrap();
        let (_other, _rx2) = bus.subscribe(7, "s2".into()).unwrap();
        bus.disconnect_user_except(7, "s1", "revoked");
        let event = rx.try_recv().unwrap();
        assert_eq!(sub.session_ended(&event), None);
        bus.disconnect_session(7, "s1", "revoked");
        let event = rx.try_recv().unwrap();
        assert_eq!(sub.session_ended(&event), Some("revoked"));
        bus.disconnect_session(7, "s2", "revoked");
        let event = rx.try_recv().unwrap();
        assert_eq!(sub.session_ended(&event), None);
        bus.disconnect_user(7, "expired");
        let event = rx.try_recv().unwrap();
        assert_eq!(sub.session_ended(&event), Some("expired"));
    }

    #[test]
    fn lagged_subscriber_is_reported() {
        let bus = Arc::new(EventBus::with_limits(2, 2));
        let (_sub, mut rx) = bus.subscribe(1, "s1".into()).unwrap();
        for _ in 0..3 {
            bus.publish(1, EventKind::Notifications);
        }
        assert!(matches!(
            rx.try_recv(),
            Err(broadcast::error::TryRecvError::Lagged(_))
        ));
    }

    async fn temp_pool(label: &str) -> (std::path::PathBuf, SqlitePool) {
        let path = std::env::temp_dir().join(format!(
            "bintier-events-{label}-{}.db",
            uuid::Uuid::new_v4()
        ));
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(2));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .unwrap();
        (path, pool)
    }

    #[tokio::test]
    async fn shared_bus_delivers_changes_and_session_disconnect_across_instances() {
        let (path, pool) = temp_pool("shared").await;
        let config = SharedConfig {
            poll_interval: Duration::from_millis(20),
            cleanup_interval: Duration::from_secs(60),
            retention_ms: 60_000,
        };
        let bus_a = EventBus::shared_with_config(pool.clone(), config)
            .await
            .unwrap();
        let bus_b = EventBus::shared_with_config(pool.clone(), config)
            .await
            .unwrap();
        let (sub_a, mut rx_a) = bus_a.subscribe(9, "shared-session".into()).unwrap();
        let (sub_b, mut rx_b) = bus_b.subscribe(9, "shared-session".into()).unwrap();

        bus_a.publish(9, EventKind::Rooms);
        let local = tokio::time::timeout(Duration::from_secs(1), rx_a.recv())
            .await
            .unwrap()
            .unwrap();
        let remote = tokio::time::timeout(Duration::from_secs(1), rx_b.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            local,
            BusEvent::Change {
                kind: EventKind::Rooms,
                revision: 1
            }
        ));
        assert!(matches!(
            remote,
            BusEvent::Change {
                kind: EventKind::Rooms,
                revision: 1
            }
        ));

        bus_a.disconnect_session(9, "shared-session", "revoked");
        let local_session = tokio::time::timeout(Duration::from_secs(1), rx_a.recv())
            .await
            .unwrap()
            .unwrap();
        let remote_session = tokio::time::timeout(Duration::from_secs(1), rx_b.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sub_a.session_ended(&local_session), Some("revoked"));
        assert_eq!(sub_b.session_ended(&remote_session), Some("revoked"));

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(matches!(
            rx_a.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        assert!(matches!(
            rx_b.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));

        let raw_rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_control_events \
             WHERE instr(origin_id, ?1) > 0 OR instr(kind, ?1) > 0 \
                OR instr(COALESCE(target_kind, ''), ?1) > 0 \
                OR instr(COALESCE(session_hash, ''), ?1) > 0 \
                OR instr(COALESCE(reason, ''), ?1) > 0",
        )
        .bind("shared-session")
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(raw_rows, 0, "共享事件表不能保存明文会话 ID");
        let hashed_rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_control_events WHERE session_hash = ?1",
        )
        .bind(hash_session_id("shared-session"))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(hashed_rows, 1);

        drop(sub_a);
        drop(sub_b);
        drop(bus_a);
        drop(bus_b);
        tokio::time::sleep(Duration::from_millis(60)).await;
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn shared_event_cleanup_removes_only_expired_rows() {
        let (path, pool) = temp_pool("cleanup").await;
        init_shared_events(&pool).await.unwrap();
        for (origin, created_at_ms) in [("old", 1_000_i64), ("fresh", 10_000_i64)] {
            sqlx::query(
                "INSERT INTO bintier_control_events \
                    (origin_id, user_id, kind, created_at_ms) \
                 VALUES (?1, 1, 'rooms', ?2)",
            )
            .bind(origin)
            .bind(created_at_ms)
            .execute(&pool)
            .await
            .unwrap();
        }
        let removed = purge_expired_shared_events(&pool, 1_000, 10_500)
            .await
            .unwrap();
        assert_eq!(removed, 1);
        let remaining: Vec<String> = sqlx::query_scalar(
            "SELECT origin_id FROM bintier_control_events ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(remaining, vec!["fresh"]);
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn shared_sse_lease_limit_is_enforced_across_instances() {
        let (path, pool) = temp_pool("sse-lease-limit").await;
        let config = SharedConfig {
            poll_interval: Duration::from_millis(20),
            cleanup_interval: Duration::from_secs(60),
            retention_ms: 60_000,
        };
        let bus_a = EventBus::shared_with_config(pool.clone(), config)
            .await
            .unwrap();
        let bus_b = EventBus::shared_with_config(pool.clone(), config)
            .await
            .unwrap();
        let mut leases = Vec::new();
        for index in 0..DEFAULT_MAX_SUBSCRIBERS {
            let bus = if index % 2 == 0 { &bus_a } else { &bus_b };
            leases.push(bus.acquire_sse_lease(42).await.unwrap());
        }
        assert!(matches!(
            bus_b.acquire_sse_lease(42).await,
            Err(SseLeaseError::TooMany)
        ));
        assert!(bus_a.acquire_sse_lease(43).await.is_ok());

        leases.pop();
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM bintier_control_sse_leases WHERE user_id = 42",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
            if count < DEFAULT_MAX_SUBSCRIBERS as i64 {
                break;
            }
            assert!(Instant::now() < deadline, "释放后名额应在限定时间内归还");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(bus_b.acquire_sse_lease(42).await.is_ok());

        drop(pool);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn expired_sse_lease_is_reclaimed_and_cannot_be_renewed() {
        let (path, pool) = temp_pool("sse-lease-expired").await;
        init_shared_events(&pool).await.unwrap();
        let bus = EventBus::shared_with_config(
            pool.clone(),
            SharedConfig {
                poll_interval: Duration::from_secs(60),
                cleanup_interval: Duration::from_secs(60),
                retention_ms: 60_000,
            },
        )
        .await
        .unwrap();
        let stale = bus.acquire_sse_lease(7).await.unwrap();
        sqlx::query("UPDATE bintier_control_sse_leases SET expires_at_ms = 1")
            .execute(&pool)
            .await
            .unwrap();
        assert!(!stale.renew().await.unwrap());
        let fresh = bus.acquire_sse_lease(7).await.unwrap();
        assert!(fresh.renew().await.unwrap());
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_control_sse_leases WHERE user_id = 7",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(count, 1, "过期租约应在占用新名额时被清理");

        drop(fresh);
        drop(stale);
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }
}
