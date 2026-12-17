use sqlx::{Sqlite, SqlitePool, Transaction};

/// 在与其他进程（官方 `easytier-web`）共享的 WAL 数据库上开启写事务。
///
/// SQLite 的 `BEGIN DEFERRED` 在事务内先读后写时，如果其他连接在此期间提交，
/// 升级写锁会直接返回 `SQLITE_BUSY_SNAPSHOT`，不等待 `busy_timeout`。
/// `BEGIN IMMEDIATE` 在事务开始时就获取写锁并按 `busy_timeout` 等待，适合共享库写入。
pub async fn begin_immediate(
    pool: &SqlitePool,
) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
    pool.begin_with("BEGIN IMMEDIATE").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
    use std::path::Path;
    use std::time::Duration;

    async fn temp_pool(path: &Path) -> SqlitePool {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(2));
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn deferred_read_then_write_fails_against_concurrent_writer() {
        let path = std::env::temp_dir().join(format!(
            "bintier-sqlite-tx-deferred-{}.db",
            uuid::Uuid::new_v4()
        ));
        let writer = temp_pool(&path).await;
        let reader_writer = temp_pool(&path).await;
        sqlx::query("CREATE TABLE items (id INTEGER PRIMARY KEY, value TEXT NOT NULL)")
            .execute(&writer)
            .await
            .unwrap();
        sqlx::query("INSERT INTO items(id, value) VALUES (1, 'a')")
            .execute(&writer)
            .await
            .unwrap();

        let mut blocking = begin_immediate(&writer).await.unwrap();
        sqlx::query("UPDATE items SET value = 'b' WHERE id = 1")
            .execute(&mut *blocking)
            .await
            .unwrap();
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            blocking.commit().await.unwrap();
        });

        let mut tx = reader_writer.begin().await.unwrap();
        let value: String = sqlx::query_scalar("SELECT value FROM items WHERE id = 1")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(value, "a");
        let result = sqlx::query("UPDATE items SET value = 'c' WHERE id = 1")
            .execute(&mut *tx)
            .await;
        assert!(
            result.is_err(),
            "BEGIN DEFERRED 先读后写不应在并发提交下静默成功"
        );
        let _ = tx.rollback().await;
        release.await.unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn begin_immediate_waits_for_concurrent_writer() {
        let path = std::env::temp_dir().join(format!(
            "bintier-sqlite-tx-immediate-{}.db",
            uuid::Uuid::new_v4()
        ));
        let writer = temp_pool(&path).await;
        let reader_writer = temp_pool(&path).await;
        sqlx::query("CREATE TABLE items (id INTEGER PRIMARY KEY, value TEXT NOT NULL)")
            .execute(&writer)
            .await
            .unwrap();
        sqlx::query("INSERT INTO items(id, value) VALUES (1, 'a')")
            .execute(&writer)
            .await
            .unwrap();

        let mut blocking = begin_immediate(&writer).await.unwrap();
        sqlx::query("UPDATE items SET value = 'b' WHERE id = 1")
            .execute(&mut *blocking)
            .await
            .unwrap();
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            blocking.commit().await.unwrap();
        });

        let started = std::time::Instant::now();
        let mut tx = begin_immediate(&reader_writer).await.unwrap();
        assert!(started.elapsed() >= Duration::from_millis(150));
        let value: String = sqlx::query_scalar("SELECT value FROM items WHERE id = 1")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(value, "b");
        sqlx::query("UPDATE items SET value = 'c' WHERE id = 1")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        release.await.unwrap();

        let final_value: String = sqlx::query_scalar("SELECT value FROM items WHERE id = 1")
            .fetch_one(&writer)
            .await
            .unwrap();
        assert_eq!(final_value, "c");
        let _ = std::fs::remove_file(&path);
    }
}
