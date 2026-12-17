//! 滑动窗口限流，生产使用共享 SQLite，测试与无数据库场景使用进程内实现。
//!
//! 不需要精确到毫秒：登录失败、邀请码兑换、审批和好友申请都是低频操作，
//! 共享表只存键的 SHA-256 摘要，不记 IP、地址或原始账号标识。

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tokio::sync::Mutex;

enum LimiterBackend {
    Memory(Mutex<HashMap<String, VecDeque<Instant>>>),
    Shared { pool: SqlitePool, bucket: String },
}

pub struct RateLimiter {
    limit: usize,
    window: Duration,
    backend: LimiterBackend,
}

impl RateLimiter {
    pub fn new(limit: usize, window: Duration) -> Self {
        Self {
            limit,
            window,
            backend: LimiterBackend::Memory(Mutex::new(HashMap::new())),
        }
    }

    fn shared(pool: SqlitePool, bucket: &str, limit: usize, window: Duration) -> Self {
        Self {
            limit,
            window,
            backend: LimiterBackend::Shared {
                pool,
                bucket: bucket.to_string(),
            },
        }
    }

    /// 是否已经达到上限（不写入）。
    pub async fn blocked(&self, key: &str) -> bool {
        match &self.backend {
            LimiterBackend::Memory(attempts) => {
                let now = Instant::now();
                let mut map = attempts.lock().await;
                clean_expired(&mut map, now, self.window);
                map.get(key)
                    .is_some_and(|queue| queue.len() >= self.limit)
            }
            LimiterBackend::Shared { pool, bucket } => {
                let cutoff = cutoff_ms(now_millis(), self.window);
                let key_hash = key_hash(bucket, key);
                match sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM bintier_control_rate_limits \
                     WHERE bucket = ?1 AND key_hash = ?2 AND attempted_at_ms > ?3",
                )
                .bind(bucket)
                .bind(&key_hash)
                .bind(cutoff)
                .fetch_one(pool)
                .await
                {
                    Ok(count) => count >= self.limit as i64,
                    Err(_) => {
                        tracing::warn!(
                            event = "rate_limit_store_failed",
                            "共享限流存储读取失败，按受限处理"
                        );
                        true
                    }
                }
            }
        }
    }

    /// 记一次尝试；返回 false 表示这次也应该被拒绝（已超限）。
    pub async fn record(&self, key: &str) -> bool {
        match &self.backend {
            LimiterBackend::Memory(attempts) => {
                let now = Instant::now();
                let mut map = attempts.lock().await;
                clean_expired(&mut map, now, self.window);
                let queue = map.entry(key.to_string()).or_default();
                if queue.len() >= self.limit {
                    return false;
                }
                queue.push_back(now);
                true
            }
            LimiterBackend::Shared { pool, bucket } => {
                match self.record_shared(pool, bucket, key).await {
                    Ok(allowed) => allowed,
                    Err(_) => {
                        tracing::warn!(
                            event = "rate_limit_store_failed",
                            "共享限流存储写入失败，按受限处理"
                        );
                        false
                    }
                }
            }
        }
    }

    /// 成功后清空该键，避免正常用户被之前的失败拖住。
    pub async fn reset(&self, key: &str) {
        match &self.backend {
            LimiterBackend::Memory(attempts) => {
                attempts.lock().await.remove(key);
            }
            LimiterBackend::Shared { pool, bucket } => {
                let key_hash = key_hash(bucket, key);
                if sqlx::query(
                    "DELETE FROM bintier_control_rate_limits \
                     WHERE bucket = ?1 AND key_hash = ?2",
                )
                .bind(bucket)
                .bind(&key_hash)
                .execute(pool)
                .await
                .is_err()
                {
                    tracing::warn!(
                        event = "rate_limit_store_failed",
                        "共享限流存储清理失败"
                    );
                }
            }
        }
    }

    async fn record_shared(
        &self,
        pool: &SqlitePool,
        bucket: &str,
        key: &str,
    ) -> Result<bool, sqlx::Error> {
        let now = now_millis();
        let cutoff = cutoff_ms(now, self.window);
        let key_hash = key_hash(bucket, key);
        let mut tx = crate::sqlite_tx::begin_immediate(pool).await?;
        sqlx::query(
            "DELETE FROM bintier_control_rate_limits \
             WHERE bucket = ?1 AND attempted_at_ms <= ?2",
        )
        .bind(bucket)
        .bind(cutoff)
        .execute(&mut *tx)
        .await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_control_rate_limits \
             WHERE bucket = ?1 AND key_hash = ?2 AND attempted_at_ms > ?3",
        )
        .bind(bucket)
        .bind(&key_hash)
        .bind(cutoff)
        .fetch_one(&mut *tx)
        .await?;
        if count >= i64::try_from(self.limit).unwrap_or(i64::MAX) {
            tx.commit().await?;
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO bintier_control_rate_limits \
             (bucket, key_hash, attempted_at_ms) VALUES (?1, ?2, ?3)",
        )
        .bind(bucket)
        .bind(&key_hash)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn cutoff_ms(now: i64, window: Duration) -> i64 {
    let span = i64::try_from(window.as_millis()).unwrap_or(i64::MAX);
    now.saturating_sub(span)
}

fn key_hash(bucket: &str, key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"bintier-rate-limit:");
    hasher.update(bucket.as_bytes());
    hasher.update(b":");
    hasher.update(key.as_bytes());
    hex::encode(hasher.finalize())
}

/// 清掉过期记录；键没有剩余记录时从表里移除。
fn clean_expired(
    map: &mut HashMap<String, VecDeque<Instant>>,
    now: Instant,
    window: Duration,
) {
    // 顺手回收其它键的空队列，避免长期运行后表无限增长。
    map.retain(|_, queue| {
        while queue
            .front()
            .is_some_and(|at| now.duration_since(*at) >= window)
        {
            queue.pop_front();
        }
        !queue.is_empty()
    });
}

/// 各类操作的限流器集合。
pub struct RateLimiters {
    /// 登录失败：同一账号 15 分钟最多 10 次。
    pub login: RateLimiter,
    /// 进程内全局登录入口限流，先于数据库与密码校验拦截突发请求，避免
    /// 轮换用户名绕过按账号限流耗尽 Argon2 校验资源。
    pub login_global: RateLimiter,
    /// 注册：同一账号 1 小时最多 5 次。
    pub register: RateLimiter,
    /// 邀请码兑换：同一设备 1 分钟最多 20 次。
    pub redeem: RateLimiter,
    /// 审批/拒绝加入申请：同一房主 1 分钟最多 30 次。
    pub share_decide: RateLimiter,
    /// 好友申请：同一账号 1 分钟最多 20 次。
    pub friend_request: RateLimiter,
}

impl Default for RateLimiters {
    fn default() -> Self {
        Self {
            login: RateLimiter::new(10, Duration::from_secs(15 * 60)),
            login_global: RateLimiter::new(300, Duration::from_secs(60)),
            register: RateLimiter::new(5, Duration::from_secs(60 * 60)),
            redeem: RateLimiter::new(20, Duration::from_secs(60)),
            share_decide: RateLimiter::new(30, Duration::from_secs(60)),
            friend_request: RateLimiter::new(20, Duration::from_secs(60)),
        }
    }
}

impl RateLimiters {
    pub async fn shared(pool: SqlitePool) -> Result<Self, sqlx::Error> {
        for sql in [
            "CREATE TABLE IF NOT EXISTS bintier_control_rate_limits (\
                id INTEGER PRIMARY KEY AUTOINCREMENT, \
                bucket TEXT NOT NULL, \
                key_hash TEXT NOT NULL, \
                attempted_at_ms INTEGER NOT NULL)",
            "CREATE INDEX IF NOT EXISTS idx_bintier_control_rate_limits_key \
                ON bintier_control_rate_limits(bucket, key_hash, attempted_at_ms)",
            "CREATE INDEX IF NOT EXISTS idx_bintier_control_rate_limits_window \
                ON bintier_control_rate_limits(bucket, attempted_at_ms)",
        ] {
            sqlx::query(sql).execute(&pool).await?;
        }
        Ok(Self {
            login: RateLimiter::shared(
                pool.clone(),
                "login",
                10,
                Duration::from_secs(15 * 60),
            ),
            login_global: RateLimiter::new(300, Duration::from_secs(60)),
            register: RateLimiter::shared(
                pool.clone(),
                "register",
                5,
                Duration::from_secs(60 * 60),
            ),
            redeem: RateLimiter::shared(
                pool.clone(),
                "redeem",
                20,
                Duration::from_secs(60),
            ),
            share_decide: RateLimiter::shared(
                pool.clone(),
                "share_decide",
                30,
                Duration::from_secs(60),
            ),
            friend_request: RateLimiter::shared(
                pool,
                "friend_request",
                20,
                Duration::from_secs(60),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn temp_pool(label: &str) -> (std::path::PathBuf, SqlitePool) {
        let path = std::env::temp_dir().join(format!(
            "bintier-rate-limit-{label}-{}.db",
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
    async fn blocks_after_limit_and_recovers_after_window() {
        let limiter = RateLimiter::new(2, Duration::from_millis(40));
        assert!(!limiter.blocked("u").await);
        assert!(limiter.record("u").await);
        assert!(limiter.record("u").await);
        assert!(!limiter.record("u").await);
        assert!(limiter.blocked("u").await);
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!limiter.blocked("u").await);
        assert!(limiter.record("u").await);
    }

    #[tokio::test]
    async fn reset_clears_the_key_and_keys_are_independent() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        assert!(limiter.record("a").await);
        assert!(limiter.blocked("a").await);
        assert!(!limiter.blocked("b").await);
        limiter.reset("a").await;
        assert!(!limiter.blocked("a").await);
    }

    #[tokio::test]
    async fn shared_limiters_enforce_one_window_across_pools_and_hash_keys() {
        let (path, pool_a) = temp_pool("shared").await;
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(2));
        let pool_b = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .unwrap();
        let limits_a = RateLimiters::shared(pool_a.clone()).await.unwrap();
        let limits_b = RateLimiters::shared(pool_b.clone()).await.unwrap();
        for index in 0..10 {
            let allowed = if index % 2 == 0 {
                limits_a.login.record("login:alice").await
            } else {
                limits_b.login.record("login:alice").await
            };
            assert!(allowed);
        }
        assert!(!limits_a.login.record("login:alice").await);
        assert!(limits_b.login.blocked("login:alice").await);
        limits_b.login.reset("login:alice").await;
        assert!(limits_a.login.record("login:alice").await);
        let plaintext_rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_control_rate_limits \
             WHERE key_hash = 'login:alice' OR key_hash LIKE '%alice%'",
        )
        .fetch_one(&pool_a)
        .await
        .unwrap();
        assert_eq!(plaintext_rows, 0, "共享限流表不能保存原始账号或键");
        drop(limits_a);
        drop(limits_b);
        drop(pool_a);
        drop(pool_b);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn shared_rate_limiter_expires_old_attempts() {
        let (path, pool) = temp_pool("expire").await;
        let _ = RateLimiters::shared(pool.clone()).await.unwrap();
        let limiter = RateLimiter::shared(pool.clone(), "expire-test", 1, Duration::from_millis(40));
        assert!(limiter.record("u").await);
        assert!(!limiter.record("u").await);
        assert!(limiter.blocked("u").await);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!limiter.blocked("u").await);
        assert!(limiter.record("u").await);
        drop(limiter);
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn shared_concurrent_attempts_do_not_exceed_one_window() {
        let (path, pool_a) = temp_pool("concurrent").await;
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(5));
        let pool_b = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .unwrap();
        let limiter_a = std::sync::Arc::new(
            RateLimiters::shared(pool_a.clone()).await.unwrap().login,
        );
        let limiter_b = std::sync::Arc::new(
            RateLimiters::shared(pool_b.clone()).await.unwrap().login,
        );
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(32));
        let mut tasks = Vec::new();
        for index in 0..32 {
            let limiter = if index % 2 == 0 {
                limiter_a.clone()
            } else {
                limiter_b.clone()
            };
            let barrier = barrier.clone();
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                limiter.record("login:concurrent").await
            }));
        }
        let mut allowed = 0;
        for task in tasks {
            if task.await.unwrap() {
                allowed += 1;
            }
        }
        assert_eq!(allowed, 10, "两个连接池并发请求只能共用同一 10 次窗口");
        assert!(limiter_a.blocked("login:concurrent").await);
        assert!(limiter_b.blocked("login:concurrent").await);
        let stored: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_control_rate_limits \
             WHERE bucket = 'login' AND key_hash = ?1",
        )
        .bind(key_hash("login", "login:concurrent"))
        .fetch_one(&pool_a)
        .await
        .unwrap();
        assert_eq!(stored, 10);
        drop(limiter_a);
        drop(limiter_b);
        drop(pool_a);
        drop(pool_b);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn shared_limiters_fail_closed_when_store_is_unavailable() {
        let (path, pool) = temp_pool("unavailable").await;
        let limiter = RateLimiter::shared(pool.clone(), "unavailable", 2, Duration::from_secs(60));
        assert!(!limiter.record("u").await);
        assert!(limiter.blocked("u").await);
        limiter.reset("u").await;
        drop(limiter);
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }
}
