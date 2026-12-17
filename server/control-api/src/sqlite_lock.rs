//! 基于共享 SQLite 的短时租约互斥锁。
//!
//! 锁名称只由服务端内部生成；租约持续续期，正常释放立即删除记录，
//! 进程异常退出后由其他实例在租约到期后接管。所有实例必须共享同一
//! 数据库并保持主机时钟同步。

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sqlx::{SqliteConnection, SqlitePool};
use tokio::task::JoinHandle;

const LEASE_MS: i64 = 10_000;
const WAIT_LIMIT: Duration = Duration::from_millis(12_000);
const RETRY_INTERVAL: Duration = Duration::from_millis(20);
const RENEW_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Debug, thiserror::Error)]
pub enum LeaseLockError {
    #[error("数据库错误：{0}")]
    Db(#[from] sqlx::Error),
    #[error("共享资源正忙")]
    Busy,
    #[error("共享租约已失效")]
    Lost,
}

pub struct LeaseLockGuard {
    pool: SqlitePool,
    name: String,
    owner_id: String,
    local_expiry_ms: Arc<AtomicI64>,
    renewal: JoinHandle<()>,
    released: bool,
}

impl LeaseLockGuard {
    fn locally_valid(&self, now: i64) -> bool {
        now < self.local_expiry_ms.load(Ordering::SeqCst)
    }

    /// 在事务外复核当前实例仍持有未过期租约。
    pub async fn verify(&self) -> Result<(), LeaseLockError> {
        let now = now_millis();
        if !self.locally_valid(now) {
            return Err(LeaseLockError::Lost);
        }
        let held: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM bintier_control_locks \
             WHERE name = ?1 AND owner_id = ?2 AND expires_at_ms > ?3",
        )
        .bind(&self.name)
        .bind(&self.owner_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        if held.is_some() {
            Ok(())
        } else {
            self.local_expiry_ms.store(0, Ordering::SeqCst);
            Err(LeaseLockError::Lost)
        }
    }

    /// 在 `BEGIN IMMEDIATE` 写事务内复核租约归属；成功后至提交前其他实例无法接管。
    pub async fn verify_in(
        &self,
        conn: &mut SqliteConnection,
    ) -> Result<(), LeaseLockError> {
        let now = now_millis();
        if !self.locally_valid(now) {
            return Err(LeaseLockError::Lost);
        }
        let held: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM bintier_control_locks \
             WHERE name = ?1 AND owner_id = ?2 AND expires_at_ms > ?3",
        )
        .bind(&self.name)
        .bind(&self.owner_id)
        .bind(now)
        .fetch_optional(&mut *conn)
        .await?;
        if held.is_some() {
            Ok(())
        } else {
            self.local_expiry_ms.store(0, Ordering::SeqCst);
            Err(LeaseLockError::Lost)
        }
    }

    #[cfg(test)]
    pub async fn release(mut self) {
        self.local_expiry_ms.store(0, Ordering::SeqCst);
        self.released = true;
        self.renewal.abort();
        let _ = release_row(&self.pool, &self.name, &self.owner_id).await;
    }
}

impl Drop for LeaseLockGuard {
    fn drop(&mut self) {
        self.local_expiry_ms.store(0, Ordering::SeqCst);
        if self.released {
            return;
        }
        self.renewal.abort();
        let pool = self.pool.clone();
        let name = self.name.clone();
        let owner_id = self.owner_id.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = release_row(&pool, &name, &owner_id).await;
            });
        }
    }
}

pub async fn init(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS bintier_control_locks (\
            name TEXT PRIMARY KEY, \
            owner_id TEXT NOT NULL, \
            expires_at_ms INTEGER NOT NULL)",
    )
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM bintier_control_locks WHERE expires_at_ms <= ?1")
        .bind(now_millis())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn acquire(
    pool: &SqlitePool,
    name: &str,
) -> Result<LeaseLockGuard, LeaseLockError> {
    let owner_id = uuid::Uuid::new_v4().to_string();
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let now = now_millis();
        let expires_at = now.saturating_add(LEASE_MS);
        let mut tx = crate::sqlite_tx::begin_immediate(pool).await?;
        sqlx::query(
            "DELETE FROM bintier_control_locks \
             WHERE name = ?1 AND expires_at_ms <= ?2",
        )
        .bind(name)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT owner_id FROM bintier_control_locks WHERE name = ?1",
        )
        .bind(name)
        .fetch_optional(&mut *tx)
        .await?;
        if existing.is_none() {
            sqlx::query(
                "INSERT INTO bintier_control_locks \
                    (name, owner_id, expires_at_ms) VALUES (?1, ?2, ?3)",
            )
            .bind(name)
            .bind(&owner_id)
            .bind(expires_at)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            let local_expiry_ms = Arc::new(AtomicI64::new(expires_at));
            let renewal = spawn_renewal(
                pool.clone(),
                name.to_string(),
                owner_id.clone(),
                Arc::clone(&local_expiry_ms),
            );
            return Ok(LeaseLockGuard {
                pool: pool.clone(),
                name: name.to_string(),
                owner_id,
                local_expiry_ms,
                renewal,
                released: false,
            });
        }
        tx.rollback().await?;
        if Instant::now() >= deadline {
            return Err(LeaseLockError::Busy);
        }
        tokio::time::sleep(RETRY_INTERVAL).await;
    }
}

fn spawn_renewal(
    pool: SqlitePool,
    name: String,
    owner_id: String,
    local_expiry_ms: Arc<AtomicI64>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(RENEW_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;
        let mut failing = false;
        loop {
            ticker.tick().await;
            let now = now_millis();
            if now >= local_expiry_ms.load(Ordering::SeqCst) {
                local_expiry_ms.store(0, Ordering::SeqCst);
                tracing::warn!(
                    event = "control_lock_expired",
                    "共享租约续期超时，租约已失效"
                );
                break;
            }
            let result = sqlx::query(
                "UPDATE bintier_control_locks SET expires_at_ms = ?1 \
                 WHERE name = ?2 AND owner_id = ?3 AND expires_at_ms > ?4",
            )
            .bind(now.saturating_add(LEASE_MS))
            .bind(&name)
            .bind(&owner_id)
            .bind(now)
            .execute(&pool)
            .await;
            match result {
                Ok(done) if done.rows_affected() == 0 => {
                    local_expiry_ms.store(0, Ordering::SeqCst);
                    tracing::warn!(
                        event = "control_lock_lost",
                        "共享租约已失效，后续写入需重新取得协调资格"
                    );
                    break;
                }
                Ok(_) => {
                    local_expiry_ms.store(now.saturating_add(LEASE_MS), Ordering::SeqCst);
                    if failing {
                        failing = false;
                        tracing::info!(
                            event = "control_lock_renew_recovered",
                            "共享租约续期已恢复"
                        );
                    }
                }
                Err(_) => {
                    if !failing {
                        failing = true;
                        tracing::warn!(
                            event = "control_lock_renew_failed",
                            "共享租约续期失败，将在下一周期重试"
                        );
                    }
                }
            }
        }
    })
}

async fn release_row(
    pool: &SqlitePool,
    name: &str,
    owner_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM bintier_control_locks WHERE name = ?1 AND owner_id = ?2",
    )
    .bind(name)
    .bind(owner_id)
    .execute(pool)
    .await?;
    Ok(())
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn temp_pool(label: &str) -> (std::path::PathBuf, SqlitePool) {
        let path = std::env::temp_dir().join(format!(
            "bintier-sqlite-lock-{label}-{}.db",
            uuid::Uuid::new_v4()
        ));
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(2));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(options)
            .await
            .unwrap();
        (path, pool)
    }

    #[tokio::test]
    async fn lease_lock_is_exclusive_across_pools_and_releases() {
        let (path, pool_a) = temp_pool("exclusive").await;
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(2));
        let pool_b = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(options)
            .await
            .unwrap();
        init(&pool_a).await.unwrap();
        init(&pool_b).await.unwrap();

        let guard_a = acquire(&pool_a, "server-group-topology").await.unwrap();
        let waiting_pool = pool_b.clone();
        let waiting = tokio::spawn(async move {
            acquire(&waiting_pool, "server-group-topology")
                .await
                .unwrap()
        });
        tokio::time::sleep(Duration::from_millis(90)).await;
        assert!(!waiting.is_finished(), "另一连接池不得并行取得同一锁");
        guard_a.release().await;
        let guard_b = tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .unwrap()
            .unwrap();
        guard_b.release().await;

        drop(pool_a);
        drop(pool_b);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn expired_lease_can_be_taken_over() {
        let (path, pool) = temp_pool("expired").await;
        init(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO bintier_control_locks \
                (name, owner_id, expires_at_ms) VALUES ('stale', 'crashed', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let guard = acquire(&pool, "stale").await.unwrap();
        let owner: String = sqlx::query_scalar(
            "SELECT owner_id FROM bintier_control_locks WHERE name = 'stale'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_ne!(owner, "crashed");
        guard.release().await;
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn stale_guard_is_rejected_by_verify_after_takeover() {
        let (path, pool) = temp_pool("stale-guard").await;
        init(&pool).await.unwrap();
        let first = acquire(&pool, "room-create:7").await.unwrap();
        first.verify().await.unwrap();

        sqlx::query(
            "UPDATE bintier_control_locks SET expires_at_ms = 1 \
             WHERE name = 'room-create:7'",
        )
        .execute(&pool)
        .await
        .unwrap();
        let second = acquire(&pool, "room-create:7").await.unwrap();
        assert!(matches!(
            first.verify().await,
            Err(LeaseLockError::Lost)
        ));
        second.verify().await.unwrap();

        let mut tx = crate::sqlite_tx::begin_immediate(&pool).await.unwrap();
        assert!(matches!(
            first.verify_in(&mut *tx).await,
            Err(LeaseLockError::Lost)
        ));
        second.verify_in(&mut *tx).await.unwrap();
        tx.rollback().await.unwrap();

        second.release().await;
        drop(first);
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }
}
