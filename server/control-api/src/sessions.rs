//! 客户端登录会话。
//!
//! 会话落在官方 easytier-web 同一个 SQLite 库里，进程重启后仍然有效。
//! 库里只保存 Bearer 令牌的 SHA-256，令牌本身不落盘；官方会话 cookie 是
//! 代表用户执行房间写操作的凭据，和用户数据同库保存，不写日志、不进响应。
//!
//! 过期规则：
//! - 闲置超过 [`SESSION_IDLE_SECS`] 失效；
//! - 从创建起超过 [`SESSION_MAX_SECS`] 失效；
//! - 每次校验只做一次读，最近活动时间最多每分钟写一次，避免把轮询放大成写压力。

use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};

/// 闲置过期：7 天没有请求就要求重新登录。
pub const SESSION_IDLE_SECS: i64 = 7 * 24 * 60 * 60;
/// 绝对过期：从登录起最多保留 30 天。
pub const SESSION_MAX_SECS: i64 = 30 * 24 * 60 * 60;
/// 最近活动时间的写入节流。
const TOUCH_INTERVAL_SECS: i64 = 60;

#[derive(Clone, Debug)]
pub struct Session {
    /// 对外可展示的会话标识（不是令牌本身）。下线其他会话时用它定位。
    pub id: String,
    pub user_id: i64,
    pub username: String,
    pub is_admin: bool,
    /// 该用户在官方 easytier-web 上的会话 cookie，登录时建立。
    pub cookie: String,
    /// 登录时客户端上报的本机 machine_id；老客户端可能没有。
    pub machine_id: Option<String>,
    pub created_at: i64,
    /// 最近一次带令牌请求的时间。
    pub last_seen: i64,
}

impl Session {
    /// 读视角：管理员看全部（`None`），普通用户只看自己。
    pub fn viewer(&self) -> Option<i64> {
        if self.is_admin {
            None
        } else {
            Some(self.user_id)
        }
    }
}

pub struct SessionStore {
    pool: SqlitePool,
}

impl SessionStore {
    pub async fn open(db_path: &str) -> Result<Self, sqlx::Error> {
        let pool = SqlitePool::connect(&format!("sqlite://{db_path}?mode=rwc")).await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS bintier_client_sessions (\
                token_hash TEXT PRIMARY KEY, \
                session_id TEXT NOT NULL UNIQUE, \
                user_id INTEGER NOT NULL, \
                username TEXT NOT NULL, \
                is_admin INTEGER NOT NULL, \
                cookie TEXT NOT NULL, \
                machine_id TEXT, \
                created_at INTEGER NOT NULL, \
                last_seen INTEGER NOT NULL)",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_bintier_client_sessions_user \
             ON bintier_client_sessions(user_id, last_seen)",
        )
        .execute(&pool)
        .await?;
        let store = Self { pool };
        store.prune().await?;
        Ok(store)
    }

    pub async fn insert(&self, token: &str, session: &Session) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT OR REPLACE INTO bintier_client_sessions \
             (token_hash, session_id, user_id, username, is_admin, cookie, machine_id, \
              created_at, last_seen) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .bind(hash_token(token))
        .bind(&session.id)
        .bind(session.user_id)
        .bind(&session.username)
        .bind(i64::from(session.is_admin))
        .bind(&session.cookie)
        .bind(&session.machine_id)
        .bind(session.created_at)
        .bind(session.last_seen)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 校验令牌并返回会话；过期会话顺手删除。
    pub async fn get(&self, token: &str) -> Result<Option<Session>, sqlx::Error> {
        let hash = hash_token(token);
        let now = now_secs();
        let row = sqlx::query(
            "SELECT session_id, user_id, username, is_admin, cookie, machine_id, \
                    created_at, last_seen \
             FROM bintier_client_sessions WHERE token_hash = ?1",
        )
        .bind(&hash)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let created_at: i64 = row.get("created_at");
        let last_seen: i64 = row.get("last_seen");
        if now.saturating_sub(created_at) >= SESSION_MAX_SECS
            || now.saturating_sub(last_seen) >= SESSION_IDLE_SECS
        {
            let _ = sqlx::query("DELETE FROM bintier_client_sessions WHERE token_hash = ?1")
                .bind(&hash)
                .execute(&self.pool)
                .await;
            return Ok(None);
        }
        let mut session = Session {
            id: row.get("session_id"),
            user_id: row.get("user_id"),
            username: row.get("username"),
            is_admin: row.get::<i64, _>("is_admin") != 0,
            cookie: row.get("cookie"),
            machine_id: row.get("machine_id"),
            created_at,
            last_seen,
        };
        if now.saturating_sub(last_seen) >= TOUCH_INTERVAL_SECS {
            // 写失败不影响本次请求：下次再补。
            if sqlx::query(
                "UPDATE bintier_client_sessions SET last_seen = ?1 WHERE token_hash = ?2",
            )
            .bind(now)
            .bind(&hash)
            .execute(&self.pool)
            .await
            .is_ok()
            {
                session.last_seen = now;
            }
        }
        Ok(Some(session))
    }

    /// 只校验令牌是否仍有效，不更新 last_seen：避免长连接保活让闲置会话永不过期。
    pub async fn is_valid(&self, token: &str) -> Result<bool, sqlx::Error> {
        let hash = hash_token(token);
        let now = now_secs();
        let row = sqlx::query(
            "SELECT created_at, last_seen FROM bintier_client_sessions WHERE token_hash = ?1",
        )
        .bind(&hash)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let created_at: i64 = row.get("created_at");
        let last_seen: i64 = row.get("last_seen");
        Ok(now.saturating_sub(created_at) < SESSION_MAX_SECS
            && now.saturating_sub(last_seen) < SESSION_IDLE_SECS)
    }

    pub async fn remove(&self, token: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM bintier_client_sessions WHERE token_hash = ?1")
            .bind(hash_token(token))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn remove_by_id(&self, user_id: i64, session_id: &str) -> Result<bool, sqlx::Error> {
        let removed = sqlx::query(
            "DELETE FROM bintier_client_sessions WHERE user_id = ?1 AND session_id = ?2",
        )
        .bind(user_id)
        .bind(session_id)
        .execute(&self.pool)
        .await?;
        Ok(removed.rows_affected() > 0)
    }

    /// 下线同一账号下除当前会话以外的所有会话，返回被吊销的会话 id。
    pub async fn revoke_except(
        &self,
        user_id: i64,
        current_id: &str,
    ) -> Result<Vec<String>, sqlx::Error> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT session_id FROM bintier_client_sessions \
             WHERE user_id = ?1 AND session_id <> ?2",
        )
        .bind(user_id)
        .bind(current_id)
        .fetch_all(&self.pool)
        .await?;
        sqlx::query(
            "DELETE FROM bintier_client_sessions WHERE user_id = ?1 AND session_id <> ?2",
        )
        .bind(user_id)
        .bind(current_id)
        .execute(&self.pool)
        .await?;
        Ok(ids)
    }

    /// 同一台设备重新登录时作废旧会话；返回被吊销的会话 id。
    pub async fn revoke_device(
        &self,
        user_id: i64,
        machine_id: Option<&str>,
    ) -> Result<Vec<String>, sqlx::Error> {
        let Some(machine_id) = machine_id else {
            return Ok(Vec::new());
        };
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT session_id FROM bintier_client_sessions \
             WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_all(&self.pool)
        .await?;
        sqlx::query(
            "DELETE FROM bintier_client_sessions WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .execute(&self.pool)
        .await?;
        Ok(ids)
    }

    /// 仍有效的会话数，只用于指标；不触发清理。
    pub async fn count_active(&self) -> Result<u64, sqlx::Error> {
        let now = now_secs();
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_client_sessions \
             WHERE last_seen >= ?1 AND created_at > ?2",
        )
        .bind(now - SESSION_IDLE_SECS)
        .bind(now - SESSION_MAX_SECS)
        .fetch_one(&self.pool)
        .await?;
        Ok(count.max(0) as u64)
    }

    /// 吊销某个用户的全部控制面会话（重置密码 / 禁用账号时用），返回会话 id。
    pub async fn revoke_user(&self, user_id: i64) -> Result<Vec<String>, sqlx::Error> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT session_id FROM bintier_client_sessions WHERE user_id = ?1",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        sqlx::query("DELETE FROM bintier_client_sessions WHERE user_id = ?1")
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(ids)
    }

    pub async fn list_for_user(&self, user_id: i64) -> Result<Vec<Session>, sqlx::Error> {
        // 顺手清掉已过期的会话，避免「登录设备」里挂着早已失效的条目。
        self.prune().await?;
        let rows = sqlx::query(
            "SELECT session_id, user_id, username, is_admin, cookie, machine_id, \
                    created_at, last_seen \
             FROM bintier_client_sessions WHERE user_id = ?1 \
             ORDER BY last_seen DESC, created_at DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| Session {
                id: row.get("session_id"),
                user_id: row.get("user_id"),
                username: row.get("username"),
                is_admin: row.get::<i64, _>("is_admin") != 0,
                cookie: row.get("cookie"),
                machine_id: row.get("machine_id"),
                created_at: row.get("created_at"),
                last_seen: row.get("last_seen"),
            })
            .collect())
    }

    /// 删除已过期的会话；启动时调用一次即可，`get` 也会按需清理。
    async fn prune(&self) -> Result<(), sqlx::Error> {
        let now = now_secs();
        sqlx::query(
            "DELETE FROM bintier_client_sessions \
             WHERE created_at + ?1 <= ?2 OR last_seen + ?3 <= ?2",
        )
        .bind(SESSION_MAX_SECS)
        .bind(now)
        .bind(SESSION_IDLE_SECS)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn store() -> (SessionStore, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "bintier-sessions-{}.db",
            uuid::Uuid::new_v4()
        ));
        let store = SessionStore::open(path.to_str().unwrap()).await.unwrap();
        (store, path)
    }

    fn session(id: &str, machine: Option<&str>, created_at: i64, last_seen: i64) -> Session {
        Session {
            id: id.to_string(),
            user_id: 1,
            username: "alice".into(),
            is_admin: false,
            cookie: "session=secret".into(),
            machine_id: machine.map(str::to_string),
            created_at,
            last_seen,
        }
    }

    #[tokio::test]
    async fn token_is_hashed_and_round_trips() {
        let (store, path) = store().await;
        let now = now_secs();
        store
            .insert("token-1", &session("s1", Some("m1"), now, now))
            .await
            .unwrap();
        let got = store.get("token-1").await.unwrap().unwrap();
        assert_eq!(got.id, "s1");
        assert_eq!(store.count_active().await.unwrap(), 1);
        assert_eq!(got.cookie, "session=secret");
        assert!(store.get("token-2").await.unwrap().is_none());
        // 令牌本身不会以明文落库。
        let raw: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM bintier_client_sessions WHERE token_hash = ?1")
                .bind("token-1")
                .fetch_optional(&store.pool)
                .await
                .unwrap();
        assert!(raw.is_none());
        drop(store);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn idle_and_absolute_expiry_remove_the_session() {
        let (store, path) = store().await;
        let now = now_secs();
        store
            .insert(
                "idle",
                &session("s1", None, now - 100, now - SESSION_IDLE_SECS),
            )
            .await
            .unwrap();
        assert!(store.get("idle").await.unwrap().is_none());
        store
            .insert(
                "absolute",
                &session("s2", None, now - SESSION_MAX_SECS, now),
            )
            .await
            .unwrap();
        assert!(store.get("absolute").await.unwrap().is_none());
        assert_eq!(store.count_active().await.unwrap(), 0);
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bintier_client_sessions")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        drop(store);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn touch_is_throttled_but_updates_last_seen() {
        let (store, path) = store().await;
        let now = now_secs();
        store
            .insert(
                "token",
                &session("s1", None, now - 600, now - TOUCH_INTERVAL_SECS - 1),
            )
            .await
            .unwrap();
        let got = store.get("token").await.unwrap().unwrap();
        assert!(got.last_seen >= now, "touch 会写入当前时间");
        drop(store);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn revoke_helpers_are_scoped() {
        let (store, path) = store().await;
        let now = now_secs();
        let mut s2 = session("s2", Some("m2"), now, now);
        s2.user_id = 1;
        let mut s3 = session("s3", Some("m3"), now, now);
        s3.user_id = 1;
        let mut other = session("s4", Some("m1"), now, now);
        other.user_id = 2;
        store
            .insert("a", &session("s1", Some("m1"), now, now))
            .await
            .unwrap();
        store.insert("b", &s2).await.unwrap();
        store.insert("c", &s3).await.unwrap();
        store.insert("d", &other).await.unwrap();

        assert_eq!(store.revoke_device(1, Some("m1")).await.unwrap().len(), 1);
        assert!(store.get("a").await.unwrap().is_none());
        assert!(store.get("b").await.unwrap().is_some());
        assert!(store.get("d").await.unwrap().is_some(), "其他账号不能碰");

        assert_eq!(store.revoke_except(1, "s2").await.unwrap().len(), 1);
        assert!(store.get("b").await.unwrap().is_some());
        assert!(store.get("c").await.unwrap().is_none());
        assert!(store.get("d").await.unwrap().is_some());
        assert!(store.revoke_device(1, None).await.unwrap().is_empty());
        assert_eq!(store.list_for_user(1).await.unwrap().len(), 1);
        assert_eq!(store.revoke_user(1).await.unwrap().len(), 1);
        assert!(store.get("b").await.unwrap().is_none());
        assert!(store.get("d").await.unwrap().is_some(), "其他账号不能碰");
        drop(store);
        let _ = std::fs::remove_file(path);
    }
}