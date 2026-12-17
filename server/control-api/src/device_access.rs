//! 中心侧设备接入强制状态。
//!
//! EasyTier 2.7.1 的配置服务在每次设备鉴权时都会检查官方
//! `blocked_devices` 表，拒绝命中的设备并使其心跳失败。这里把管理员下线
//! 会话、重置密码和禁用账号转换成短期设备拒绝记录，同时单独登记“该记录
//! 是否由强制下线创建”，从而在设备重新登录后只解除临时记录，绝不误删
//! 用户主动设置的永久封禁。

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::{Row, SqlitePool};

pub struct DeviceAccessStore {
    pool: SqlitePool,
}

impl DeviceAccessStore {
    pub async fn open(db_path: &str) -> Result<Self, sqlx::Error> {
        let pool = SqlitePool::connect(&format!("sqlite://{db_path}?mode=rwc")).await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS bintier_forced_offline (\
                user_id INTEGER NOT NULL, \
                machine_id TEXT NOT NULL, \
                created_block INTEGER NOT NULL, \
                enforced_at INTEGER NOT NULL, \
                PRIMARY KEY(user_id, machine_id))",
        )
        .execute(&pool)
        .await?;
        Ok(Self { pool })
    }

    /// 强制设备保持离线：在官方设备鉴权表里写入拒绝记录，并记住它是否是
    /// 本次操作创建的。重复调用是幂等的。
    pub async fn enforce_offline(
        &self,
        user_id: i64,
        machine_id: &str,
    ) -> Result<bool, sqlx::Error> {
        if machine_id.trim().is_empty() {
            return Ok(false);
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let marker = sqlx::query(
            "SELECT created_block FROM bintier_forced_offline \
             WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_optional(&mut *tx)
        .await?;
        let blocked_exists = sqlx::query_scalar::<_, i64>(
            "SELECT 1 FROM blocked_devices WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_optional(&mut *tx)
        .await?
        .is_some();

        let created_block = if blocked_exists {
            marker
                .as_ref()
                .map(|row| row.get::<i64, _>("created_block") != 0)
                .unwrap_or(false)
        } else {
            let hostname = sqlx::query_scalar::<_, String>(
                "SELECT hostname FROM devices WHERE user_id = ?1 AND machine_id = ?2",
            )
            .bind(user_id)
            .bind(machine_id)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or_default();
            let inserted = sqlx::query(
                "INSERT OR IGNORE INTO blocked_devices \
                 (user_id, machine_id, hostname, blocked_time, attempt_count, last_attempt_time) \
                 VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now'), 0, NULL)",
            )
            .bind(user_id)
            .bind(machine_id)
            .bind(hostname)
            .execute(&mut *tx)
            .await?;
            inserted.rows_affected() > 0
        };

        sqlx::query(
            "INSERT INTO bintier_forced_offline \
             (user_id, machine_id, created_block, enforced_at) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(user_id, machine_id) DO UPDATE SET \
                created_block = excluded.created_block, \
                enforced_at = excluded.enforced_at",
        )
        .bind(user_id)
        .bind(machine_id)
        .bind(i64::from(created_block))
        .bind(now_secs())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(created_block)
    }

    /// 设备使用新会话重新登录后解除临时拒绝。原本由用户设置的永久封禁
    /// 仍保留在官方表中，不会被这里误删。
    pub async fn release_after_login(
        &self,
        user_id: i64,
        machine_id: &str,
    ) -> Result<bool, sqlx::Error> {
        if machine_id.trim().is_empty() {
            return Ok(false);
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let marker = sqlx::query(
            "SELECT created_block FROM bintier_forced_offline \
             WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(marker) = marker else {
            tx.commit().await?;
            return Ok(false);
        };
        let created_block = marker.get::<i64, _>("created_block") != 0;
        sqlx::query(
            "DELETE FROM bintier_forced_offline WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .execute(&mut *tx)
        .await?;
        if created_block {
            sqlx::query("DELETE FROM blocked_devices WHERE user_id = ?1 AND machine_id = ?2")
                .bind(user_id)
                .bind(machine_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// 当前账号由管理员强制下线而临时阻止重连的设备集合，仅用于过滤账户侧
    /// 封禁列表。原本就存在、或由用户主动创建的永久封禁不返回。
    pub async fn forced_offline_for_user(
        &self,
        user_id: i64,
    ) -> Result<HashSet<String>, sqlx::Error> {
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT machine_id FROM bintier_forced_offline \
             WHERE user_id = ?1 AND created_block != 0",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().collect())
    }

    /// 管理员重新启用账号时解除本系统创建的临时拒绝，保留用户自有的永久
    /// 封禁。返回实际移除的临时拒绝数量。
    pub async fn release_all_forced_offline(
        &self,
        user_id: i64,
    ) -> Result<usize, sqlx::Error> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let machine_ids = sqlx::query_scalar::<_, String>(
            "SELECT machine_id FROM bintier_forced_offline \
             WHERE user_id = ?1 AND created_block != 0",
        )
        .bind(user_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut released = 0usize;
        for machine_id in machine_ids {
            let deleted =
                sqlx::query("DELETE FROM blocked_devices WHERE user_id = ?1 AND machine_id = ?2")
                    .bind(user_id)
                    .bind(&machine_id)
                    .execute(&mut *tx)
                    .await?;
            released += deleted.rows_affected() as usize;
        }
        sqlx::query("DELETE FROM bintier_forced_offline WHERE user_id = ?1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(released)
    }

    /// 用户解除了自己的永久封禁时清掉辅助标记；官方封禁行由调用方删除。
    pub async fn clear_marker(&self, user_id: i64, machine_id: &str) -> Result<(), sqlx::Error> {
        sqlx::query(
            "DELETE FROM bintier_forced_offline WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 在调用官方“永久封禁”接口前把辅助标记切到永久语义，避免与设备重新
    /// 登录并发时把刚刚确认的封禁当成临时下线误删。返回旧标记值，供调用
    /// 失败时恢复。
    pub async fn begin_permanent_block(
        &self,
        user_id: i64,
        machine_id: &str,
    ) -> Result<Option<i64>, sqlx::Error> {
        if machine_id.trim().is_empty() {
            return Ok(None);
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let previous = sqlx::query_scalar::<_, i64>(
            "SELECT created_block FROM bintier_forced_offline \
             WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_optional(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO bintier_forced_offline \
             (user_id, machine_id, created_block, enforced_at) \
             VALUES (?1, ?2, 0, ?3) \
             ON CONFLICT(user_id, machine_id) DO UPDATE SET \
                created_block = 0, enforced_at = excluded.enforced_at",
        )
        .bind(user_id)
        .bind(machine_id)
        .bind(now_secs())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(previous)
    }

    /// 官方永久封禁请求失败时恢复调用前的辅助标记；仅当标记仍是我们刚写入
    /// 的永久语义时才覆盖，避免误伤并发发生的强制下线操作。
    pub async fn restore_block_marker(
        &self,
        user_id: i64,
        machine_id: &str,
        previous: Option<i64>,
    ) -> Result<(), sqlx::Error> {
        if machine_id.trim().is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current = sqlx::query_scalar::<_, i64>(
            "SELECT created_block FROM bintier_forced_offline \
             WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_optional(&mut *tx)
        .await?;
        if current != Some(0) {
            tx.commit().await?;
            return Ok(());
        }
        match previous {
            Some(created_block) => {
                sqlx::query(
                    "UPDATE bintier_forced_offline SET created_block = ?3 \
                     WHERE user_id = ?1 AND machine_id = ?2 AND created_block = 0",
                )
                .bind(user_id)
                .bind(machine_id)
                .bind(created_block)
                .execute(&mut *tx)
                .await?;
            }
            None => {
                sqlx::query(
                    "DELETE FROM bintier_forced_offline \
                     WHERE user_id = ?1 AND machine_id = ?2 AND created_block = 0",
                )
                .bind(user_id)
                .bind(machine_id)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use sqlx::SqlitePool;

    use super::*;

    async fn fixture() -> (DeviceAccessStore, SqlitePool, PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "bintier-device-access-{}.db",
            uuid::Uuid::new_v4()
        ));
        let dsn = format!("sqlite://{}?mode=rwc", path.display());
        let pool = SqlitePool::connect(&dsn).await.unwrap();
        for sql in [
            "CREATE TABLE devices (\
                user_id INTEGER, machine_id TEXT, hostname TEXT, alias TEXT, \
                easytier_version TEXT, device_os TEXT, client_url TEXT, \
                last_seen_time TEXT, PRIMARY KEY(user_id, machine_id))",
            "CREATE TABLE blocked_devices (\
                user_id INTEGER, machine_id TEXT, hostname TEXT, blocked_time TEXT, \
                attempt_count INTEGER NOT NULL DEFAULT 0, last_attempt_time TEXT, \
                PRIMARY KEY(user_id, machine_id))",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname, alias, easytier_version, \
             device_os, client_url, last_seen_time) VALUES \
             (7, 'machine-a', 'office-pc', '', '2.7.1', '{}', '', '2026-12-15 00:00:00')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let store = DeviceAccessStore::open(path.to_str().unwrap())
            .await
            .unwrap();
        (store, pool, path)
    }

    #[tokio::test]
    async fn forced_offline_blocks_reconnect_and_relogin_releases_it() {
        let (store, pool, _path) = fixture().await;
        assert!(store.enforce_offline(7, "machine-a").await.unwrap());
        assert!(store.enforce_offline(7, "machine-a").await.unwrap());
        let blocked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM blocked_devices WHERE user_id = 7 AND machine_id = 'machine-a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(blocked, 1);
        let hostname: String = sqlx::query_scalar(
            "SELECT hostname FROM blocked_devices WHERE user_id = 7 AND machine_id = 'machine-a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(hostname, "office-pc");

        assert!(store.release_after_login(7, "machine-a").await.unwrap());
        assert!(!store.release_after_login(7, "machine-a").await.unwrap());
        let blocked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM blocked_devices WHERE user_id = 7 AND machine_id = 'machine-a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(blocked, 0);
    }

    #[tokio::test]
    async fn relogin_does_not_remove_a_user_authored_permanent_block() {
        let (store, pool, _path) = fixture().await;
        sqlx::query(
            "INSERT INTO blocked_devices \
             (user_id, machine_id, hostname, blocked_time, attempt_count, last_attempt_time) \
             VALUES (7, 'machine-a', 'office-pc', '2026-12-15T00:00:00+00:00', 0, NULL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert!(!store.enforce_offline(7, "machine-a").await.unwrap());
        assert!(store.release_after_login(7, "machine-a").await.unwrap());
        let blocked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM blocked_devices WHERE user_id = 7 AND machine_id = 'machine-a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(blocked, 1);
    }

    #[tokio::test]
    async fn enabling_an_account_releases_only_forced_offline_blocks() {
        let (store, pool, _path) = fixture().await;
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname, alias, easytier_version, \
             device_os, client_url, last_seen_time) VALUES \
             (7, 'machine-b', 'laptop', '', '2.7.1', '{}', '', '2026-12-15 00:00:00')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO blocked_devices \
             (user_id, machine_id, hostname, blocked_time, attempt_count, last_attempt_time) \
             VALUES (7, 'machine-b', 'laptop', '2026-12-15T00:00:00+00:00', 0, NULL)",
        )
        .execute(&pool)
        .await
        .unwrap();

        assert!(store.enforce_offline(7, "machine-a").await.unwrap());
        assert!(!store.enforce_offline(7, "machine-b").await.unwrap());
        assert_eq!(
            store
                .forced_offline_for_user(7)
                .await
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["machine-a".to_string()]
        );

        assert_eq!(store.release_all_forced_offline(7).await.unwrap(), 1);
        let remaining: Vec<String> = sqlx::query_scalar(
            "SELECT machine_id FROM blocked_devices WHERE user_id = 7 ORDER BY machine_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(remaining, vec!["machine-b".to_string()]);
        let markers: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM bintier_forced_offline WHERE user_id = 7")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(markers, 0);
    }
}
