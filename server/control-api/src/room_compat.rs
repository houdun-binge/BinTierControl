//! EasyTier 2.7.1 标准加密模式的运行时迁移。
//!
//! 平台统一使用 EasyTier 2.7.1 的标准加密模式（`secure_mode=false`），
//! 不再强制 Noise 独立握手。本模块通过独立迁移标记执行一次性升级：房间
//! 恢复标准加密，旧验证体系下的服务器节点停用并清除验证信息，直到管理员
//! 重新启用并通过 2.7.1 版本验证。

use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::SqlitePool;

const ROOM_STANDARD_ENCRYPTION_MIGRATION: &str = "room-standard-2.7.1-v3";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoomEncryptionMigrationReport {
    pub rooms: usize,
    pub nodes: usize,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// 将所有房间恢复为标准加密，并重置旧验证体系下服务器节点的验证状态。
pub async fn migrate_room_standard_encryption(
    pool: &SqlitePool,
) -> Result<RoomEncryptionMigrationReport, sqlx::Error> {
    let mut tx = crate::sqlite_tx::begin_immediate(pool).await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS bintier_room_runtime_migrations ( \
            migration_id TEXT PRIMARY KEY, \
            applied_at INTEGER NOT NULL)",
    )
    .execute(&mut *tx)
    .await?;
    let applied: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM bintier_room_runtime_migrations WHERE migration_id = ?1",
    )
    .bind(ROOM_STANDARD_ENCRYPTION_MIGRATION)
    .fetch_optional(&mut *tx)
    .await?;
    if applied.is_some() {
        tx.commit().await?;
        return Ok(RoomEncryptionMigrationReport::default());
    }

    let rooms = sqlx::query(
        "UPDATE networks SET secure_mode = 0 \
         WHERE secure_mode IS NULL OR secure_mode <> 0",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected() as usize;
    let nodes = sqlx::query(
        "UPDATE bintier_server_nodes \
         SET enabled = 0, kernel_version = '', verified_at = 0 \
         WHERE enabled <> 0 OR kernel_version <> '' OR verified_at <> 0",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected() as usize;
    sqlx::query(
        "INSERT INTO bintier_room_runtime_migrations (migration_id, applied_at) \
         VALUES (?1, ?2)",
    )
    .bind(ROOM_STANDARD_ENCRYPTION_MIGRATION)
    .bind(now_secs())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(RoomEncryptionMigrationReport { rooms, nodes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "bintier-room-encryption-migration-{}.db",
            uuid::Uuid::new_v4()
        ))
    }

    async fn create_schema(pool: &SqlitePool) {
        sqlx::query(
            "CREATE TABLE networks ( \
                user_id INTEGER NOT NULL, \
                id TEXT NOT NULL, \
                display_name TEXT NOT NULL, \
                network_secret TEXT NOT NULL, \
                peer_urls TEXT NOT NULL, \
                secure_mode INTEGER NOT NULL, \
                PRIMARY KEY (user_id, id))",
        )
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE bintier_server_nodes ( \
                node_id TEXT PRIMARY KEY, \
                name TEXT NOT NULL, \
                endpoint TEXT NOT NULL, \
                enabled INTEGER NOT NULL, \
                kernel_version TEXT NOT NULL DEFAULT '', \
                verified_at INTEGER NOT NULL DEFAULT 0)",
        )
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn migrates_rooms_to_standard_encryption_and_resets_node_verification_once() {
        let path = temp_db_path();
        let db = path.to_string_lossy().to_string();
        let pool = SqlitePool::connect(&format!("sqlite://{db}?mode=rwc"))
            .await
            .unwrap();
        create_schema(&pool).await;
        sqlx::query(
            "INSERT INTO networks \
             (user_id, id, display_name, network_secret, peer_urls, secure_mode) \
             VALUES \
             (1, 'legacy-standard-room', '旧标准房间', 'test-secret-only', \
              '[\"tcp://test.invalid:11010\"]', 0), \
             (2, 'noise-room', 'Noise 房间', 'another-test-secret', '[]', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO bintier_server_nodes \
             (node_id, name, endpoint, enabled, kernel_version, verified_at) \
             VALUES \
             ('legacy-node', '旧节点', 'tcp://test.invalid:11010', 1, '', 0), \
             ('verified-node', '已验证节点', 'tcp://verified.invalid:11010', 1, '2.7.1', 100), \
             ('disabled-node', '已停用节点', 'tcp://disabled.invalid:11010', 0, '', 0)",
        )
        .execute(&pool)
        .await
        .unwrap();

        assert_eq!(
            migrate_room_standard_encryption(&pool).await.unwrap(),
            RoomEncryptionMigrationReport { rooms: 1, nodes: 2 }
        );
        let migrated: (String, String, String, i64) = sqlx::query_as(
            "SELECT display_name, network_secret, peer_urls, secure_mode \
             FROM networks WHERE user_id = 2 AND id = 'noise-room'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(migrated.0, "Noise 房间");
        assert_eq!(migrated.1, "another-test-secret");
        assert_eq!(migrated.2, "[]");
        assert_eq!(migrated.3, 0);
        let remaining_noise: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM networks WHERE secure_mode <> 0")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(remaining_noise, 0);

        let legacy: (i64, String, i64) = sqlx::query_as(
            "SELECT enabled, kernel_version, verified_at \
             FROM bintier_server_nodes WHERE node_id = 'legacy-node'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(legacy, (0, String::new(), 0));
        let verified: (i64, String, i64) = sqlx::query_as(
            "SELECT enabled, kernel_version, verified_at \
             FROM bintier_server_nodes WHERE node_id = 'verified-node'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(verified, (0, String::new(), 0));
        let disabled: (i64, String, i64) = sqlx::query_as(
            "SELECT enabled, kernel_version, verified_at \
             FROM bintier_server_nodes WHERE node_id = 'disabled-node'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(disabled, (0, String::new(), 0));

        sqlx::query(
            "UPDATE networks SET secure_mode = 1 \
             WHERE user_id = 2 AND id = 'noise-room'",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE bintier_server_nodes \
             SET enabled = 1, kernel_version = '2.7.1', verified_at = 100 \
             WHERE node_id = 'legacy-node'",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            migrate_room_standard_encryption(&pool).await.unwrap(),
            RoomEncryptionMigrationReport::default()
        );
        let preserved: i64 = sqlx::query_scalar(
            "SELECT secure_mode FROM networks \
             WHERE user_id = 2 AND id = 'noise-room'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(preserved, 1, "迁移标记写入后不得反复覆盖数据库");
        let preserved_node: i64 = sqlx::query_scalar(
            "SELECT enabled FROM bintier_server_nodes WHERE node_id = 'legacy-node'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(preserved_node, 1, "迁移标记写入后不得反复停用节点");

        drop(pool);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn concurrent_migration_is_applied_by_one_instance() {
        let path = temp_db_path();
        let db = path.to_string_lossy().to_string();
        let first = SqlitePool::connect(&format!("sqlite://{db}?mode=rwc"))
            .await
            .unwrap();
        create_schema(&first).await;
        for index in 0..6 {
            sqlx::query(
                "INSERT INTO networks \
                 (user_id, id, display_name, network_secret, peer_urls, secure_mode) \
                 VALUES (?1, ?2, '房间', 'test-secret', '[]', 1)",
            )
            .bind(index)
            .bind(format!("room-{index}"))
            .execute(&first)
            .await
            .unwrap();
        }
        let second = SqlitePool::connect(&format!("sqlite://{db}?mode=rwc"))
            .await
            .unwrap();

        let (left, right) = tokio::join!(
            migrate_room_standard_encryption(&first),
            migrate_room_standard_encryption(&second)
        );
        assert_eq!(left.unwrap().rooms + right.unwrap().rooms, 6);
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM networks WHERE secure_mode <> 0")
                .fetch_one(&first)
                .await
                .unwrap();
        assert_eq!(remaining, 0);

        drop(second);
        drop(first);
        let _ = std::fs::remove_file(path);
    }
}
