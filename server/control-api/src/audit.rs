//! 平台操作审计：自建表存于官方 `et.db`，记录所有管理操作。

use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

pub struct Audit {
    pool: SqlitePool,
}

impl Audit {
    pub async fn open(db_path: &str) -> Result<Self, sqlx::Error> {
        let dsn = format!("sqlite://{db_path}?mode=rwc");
        let pool = SqlitePool::connect(&dsn).await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS bintier_audit_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts TEXT NOT NULL,
                actor_id INTEGER,
                actor TEXT NOT NULL,
                action TEXT NOT NULL,
                resource TEXT,
                detail TEXT,
                result TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await?;
        for ddl in [
            "CREATE INDEX IF NOT EXISTS idx_bintier_audit_log_ts \
             ON bintier_audit_log(ts)",
            "CREATE INDEX IF NOT EXISTS idx_bintier_audit_log_actor \
             ON bintier_audit_log(actor_id, id)",
        ] {
            if let Err(e) = sqlx::query(ddl).execute(&pool).await {
                tracing::warn!("创建审计索引失败：{e}");
            }
        }
        Ok(Self { pool })
    }

    /// 分批删除早于 `cutoff` 的记录，返回删除总数。
    pub async fn purge_before(&self, cutoff: &str, batch: usize) -> Result<u64, sqlx::Error> {
        let batch = batch.clamp(1, 5000) as i64;
        let mut deleted = 0u64;
        loop {
            let affected = sqlx::query(
                "DELETE FROM bintier_audit_log WHERE id IN ( \
                    SELECT id FROM bintier_audit_log WHERE ts < ?1 \
                    ORDER BY ts ASC LIMIT ?2)",
            )
            .bind(cutoff)
            .bind(batch)
            .execute(&self.pool)
            .await?
            .rows_affected();
            deleted += affected;
            if affected == 0 {
                break;
            }
            // 与官方 easytier-web 共用 et.db，分批之间让出写锁。
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if affected < batch as u64 {
                break;
            }
        }
        Ok(deleted)
    }

    /// 按保留天数清理；截止时间用 localtime，与写入格式一致。
    pub async fn purge_older_than(&self, days: i64, batch: usize) -> Result<u64, sqlx::Error> {
        let cutoff: String = sqlx::query_scalar(
            "SELECT datetime('now','localtime', ?1)",
        )
        .bind(format!("-{} days", days.max(1)))
        .fetch_one(&self.pool)
        .await?;
        self.purge_before(&cutoff, batch).await
    }

    /// 管理台导出：按时间范围读取，最多 `limit` 行。
    pub async fn export(
        &self,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
    ) -> Result<Vec<Value>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, ts, actor_id, actor, action, resource, detail, result \
             FROM bintier_audit_log \
             WHERE (?1 IS NULL OR ts >= ?1) AND (?2 IS NULL OR ts <= ?2) \
             ORDER BY ts ASC, id ASC LIMIT ?3",
        )
        .bind(from)
        .bind(to)
        .bind(limit.clamp(1, 100_000))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.get::<i64, _>("id"),
                    "ts": r.get::<String, _>("ts"),
                    "actor_id": r.get::<Option<i64>, _>("actor_id"),
                    "actor": r.get::<String, _>("actor"),
                    "action": r.get::<String, _>("action"),
                    "resource": r.get::<Option<String>, _>("resource"),
                    "detail": r.get::<Option<String>, _>("detail"),
                    "result": r.get::<String, _>("result"),
                })
            })
            .collect())
    }

    /// 记录一次操作。审计失败不应影响主流程，只打日志。
    pub async fn log(
        &self,
        actor_id: i64,
        actor: &str,
        action: &str,
        resource: Option<&str>,
        detail: Option<&str>,
        result: &str,
    ) {
        if let Err(e) = sqlx::query(
            "INSERT INTO bintier_audit_log (ts, actor_id, actor, action, resource, detail, result) \
             VALUES (datetime('now','localtime'), ?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(actor_id)
        .bind(actor)
        .bind(action)
        .bind(resource)
        .bind(detail)
        .bind(result)
        .execute(&self.pool)
        .await
        {
            tracing::warn!(error = %e, "写审计日志失败");
        }
    }

    pub async fn list(&self, limit: i64, offset: i64) -> Result<Vec<Value>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, ts, actor_id, actor, action, resource, detail, result \
             FROM bintier_audit_log ORDER BY id DESC LIMIT ?1 OFFSET ?2",
        )
        .bind(limit.clamp(1, 500))
        .bind(offset.max(0))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.get::<i64, _>("id"),
                    "ts": r.get::<String, _>("ts"),
                    "actor_id": r.get::<Option<i64>, _>("actor_id"),
                    "actor": r.get::<String, _>("actor"),
                    "action": r.get::<String, _>("action"),
                    "resource": r.get::<Option<String>, _>("resource"),
                    "detail": r.get::<Option<String>, _>("detail"),
                    "result": r.get::<String, _>("result"),
                })
            })
            .collect())
    }

    /// 某个账号的登录 / 注册记录（自助「登录历史」用）。
    ///
    /// 只返回时间、动作与结果，不返回 IP、令牌或客户端地址。
    pub async fn logins_for_actor(
        &self,
        actor_id: i64,
        limit: i64,
    ) -> Result<Vec<Value>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT ts, action, result FROM bintier_audit_log \
             WHERE actor_id = ?1 AND action IN ('auth.login','auth.register') \
             ORDER BY id DESC LIMIT ?2",
        )
        .bind(actor_id)
        .bind(limit.clamp(1, 100))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                json!({
                    "ts": r.get::<String, _>("ts"),
                    "action": r.get::<String, _>("action"),
                    "result": r.get::<String, _>("result"),
                })
            })
            .collect())
    }

    /// 账号首次由中心记录的注册时间。
    ///
    /// 官方 `users` 表没有可靠的注册时间列，因此只使用审计记录：
    /// 自助注册写 `auth.register`，后台建号写 `user.create`。两类记录
    /// 都不存在时返回 `None`，不把首次登录冒充注册时间。
    pub async fn registration_time(
        &self,
        user_id: i64,
        username: &str,
    ) -> Result<Option<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT MIN(ts) FROM ( \
                SELECT ts FROM bintier_audit_log \
                 WHERE actor_id = ?1 AND action = 'auth.register' AND result = 'ok' \
                UNION ALL \
                SELECT ts FROM bintier_audit_log \
                 WHERE action = 'user.create' AND resource = ?2 AND result = 'ok' \
             )",
        )
        .bind(user_id)
        .bind(username.trim())
        .fetch_one(&self.pool)
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn audit() -> Audit {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE bintier_audit_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts TEXT NOT NULL,
                actor_id INTEGER,
                actor TEXT NOT NULL,
                action TEXT NOT NULL,
                resource TEXT,
                detail TEXT,
                result TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        Audit { pool }
    }

    #[tokio::test]
    async fn login_history_is_scoped_and_excludes_other_actions() {
        let audit = audit().await;
        for (actor, action, result) in [
            (1, "auth.login", "ok"),
            (2, "auth.login", "ok"),
            (1, "auth.password", "ok"),
            (1, "auth.login", "denied"),
        ] {
            audit
                .log(actor, "someone", action, None, None, result)
                .await;
        }
        let rows = audit.logins_for_actor(1, 10).await.unwrap();
        assert_eq!(rows.len(), 2, "只取本账号的登录/注册记录");
        assert_eq!(rows[0]["result"], "denied", "最新的排前面");
        assert_eq!(rows[1]["result"], "ok");
    }

    #[tokio::test]
    async fn registration_time_uses_earliest_successful_self_or_admin_creation() {
        let audit = audit().await;
        assert_eq!(
            audit.registration_time(7, "alice").await.unwrap(),
            None,
            "首次登录不能冒充注册时间"
        );
        for (ts, actor_id, action, resource, result) in [
            ("2024-01-01 00:00:00", 7_i64, "auth.login", None, "ok"),
            ("2025-12-01 08:00:00", 1_i64, "user.create", Some("alice"), "ok"),
            ("2026-01-02 09:30:00", 7_i64, "auth.register", None, "ok"),
            ("2025-01-01 00:00:00", 1_i64, "user.create", Some("alice"), "failed"),
            ("2025-01-01 00:00:00", 1_i64, "user.create", Some("bob"), "ok"),
        ] {
            sqlx::query(
                "INSERT INTO bintier_audit_log \
                    (ts, actor_id, actor, action, resource, result) \
                 VALUES (?1, ?2, 'test', ?3, ?4, ?5)",
            )
            .bind(ts)
            .bind(actor_id)
            .bind(action)
            .bind(resource)
            .bind(result)
            .execute(&audit.pool)
            .await
            .unwrap();
        }
        assert_eq!(
            audit.registration_time(7, "alice").await.unwrap(),
            Some("2025-12-01 08:00:00".to_string())
        );
    }

    #[tokio::test]
    async fn purge_removes_only_rows_older_than_cutoff_and_is_batched() {
        let audit = audit().await;
        for (ts, name) in [
            ("2000-01-01 00:00:00", "ancient"),
            ("2025-01-01 00:00:00", "old"),
            ("2999-01-01 00:00:00", "future"),
        ] {
            sqlx::query(
                "INSERT INTO bintier_audit_log (ts, actor_id, actor, action, result) \
                 VALUES (?1, 1, ?2, 'test', 'ok')",
            )
            .bind(ts)
            .bind(name)
            .execute(&audit.pool)
            .await
            .unwrap();
        }
        let deleted = audit
            .purge_before("2025-06-01 00:00:00", 100)
            .await
            .unwrap();
        assert_eq!(deleted, 2);
        let remain: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bintier_audit_log")
            .fetch_one(&audit.pool)
            .await
            .unwrap();
        assert_eq!(remain, 1);
        let first = audit.list(1, 0).await.unwrap();
        assert_eq!(first[0]["actor"].as_str(), Some("future"));
    }

    #[tokio::test]
    async fn open_creates_retention_indexes_on_existing_table() {
        let path = std::env::temp_dir().join(format!(
            "bintier-audit-index-{}.db",
            uuid::Uuid::new_v4()
        ));
        {
            let db = Audit::open(path.to_str().unwrap()).await.unwrap();
            let names: Vec<String> = sqlx::query_scalar(
                "SELECT name FROM sqlite_master WHERE type = 'index' \
                 AND tbl_name = 'bintier_audit_log'",
            )
            .fetch_all(&db.pool)
            .await
            .unwrap();
            assert!(names.iter().any(|n| n == "idx_bintier_audit_log_ts"));
            assert!(names.iter().any(|n| n == "idx_bintier_audit_log_actor"));
        }
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn export_filters_by_range_and_limit() {
        let audit = audit().await;
        for (ts, name) in [
            ("2025-01-01 00:00:00", "a"),
            ("2025-02-01 00:00:00", "b"),
            ("2025-03-01 00:00:00", "c"),
        ] {
            sqlx::query(
                "INSERT INTO bintier_audit_log (ts, actor_id, actor, action, result) \
                 VALUES (?1, 1, ?2, 'test', 'ok')",
            )
            .bind(ts)
            .bind(name)
            .execute(&audit.pool)
            .await
            .unwrap();
        }
        let rows = audit
            .export(Some("2025-02-01 00:00:00"), Some("2025-03-31 23:59:59"), 10)
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["actor"], "b");
        let limited = audit.export(None, None, 1).await.unwrap();
        assert_eq!(limited.len(), 1);
    }
}
