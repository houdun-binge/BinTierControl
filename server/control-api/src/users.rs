//! 用户体系：直接读写官方 easytier-web 的 SQLite 库。
//!
//! 官方注册接口强制图形验证码，不适合后台管理；这里写入同一张 `users` 表，
//! 密码用与官方一致的 argon2 哈希，因此两边登录互通。

use sqlx::{Row, SqlitePool};

pub const MAX_ROOM_LIMIT: i64 = 10_000;

#[derive(Debug, Clone)]
pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub is_admin: bool,
    /// 中心侧禁用标记；官方 easytier-web 没有这个字段。
    pub disabled: bool,
    pub disabled_at: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum UserError {
    #[error("数据库错误：{0}")]
    Db(#[from] sqlx::Error),
    #[error("用户名已存在")]
    Exists,
    #[error("用户名或密码错误")]
    BadCredentials,
    #[error("用户名不能为空或过长")]
    InvalidName,
    #[error("密码长度必须为 6..=128 位")]
    InvalidPassword,
    #[error("新密码不能与当前密码相同")]
    PasswordUnchanged,
    #[error("用户不存在")]
    NotFound,
    #[error("房间创建上限必须是 0..=10000 的整数")]
    InvalidRoomLimit,
}

pub type Result<T> = std::result::Result<T, UserError>;

fn user_from_row(row: &sqlx::sqlite::SqliteRow) -> UserRow {
    let disabled: Option<i64> = row.get("disabled");
    UserRow {
        id: row.get("id"),
        username: row.get("username"),
        is_admin: row.get::<i64, _>("is_admin") != 0,
        disabled: disabled.unwrap_or(0) != 0,
        disabled_at: row.get("disabled_at"),
    }
}

fn user_select(where_clause: &str) -> String {
    format!(
        "SELECT u.id, u.username, \
                EXISTS(SELECT 1 FROM users_groups ug JOIN groups g ON g.id = ug.group_id \
                       WHERE ug.user_id = u.id AND g.name = 'admins') AS is_admin, \
                st.disabled AS disabled, st.updated_at AS disabled_at \
         FROM users u LEFT JOIN bintier_user_status st ON st.user_id = u.id {where_clause}"
    )
}

pub struct Users {
    pool: SqlitePool,
}

impl Users {
    pub async fn open(db_path: &str) -> Result<Self> {
        let dsn = format!("sqlite://{db_path}?mode=rwc");
        let pool = SqlitePool::connect(&dsn).await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS bintier_user_status (\
                user_id INTEGER PRIMARY KEY, \
                disabled INTEGER NOT NULL DEFAULT 0, \
                updated_at TEXT NOT NULL, \
                updated_by INTEGER)",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS bintier_user_room_limits (\
                user_id INTEGER PRIMARY KEY, \
                max_rooms INTEGER NOT NULL CHECK(max_rooms >= 0), \
                updated_at TEXT NOT NULL, \
                updated_by INTEGER)",
        )
        .execute(&pool)
        .await?;
        crate::sqlite_lock::init(&pool).await?;
        Ok(Self { pool })
    }

    pub async fn create(&self, username: &str, password: &str) -> Result<UserRow> {
        let name = username.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(|c| c.is_control()) {
            return Err(UserError::InvalidName);
        }
        let password_len = password.chars().count();
        if !(6..=128).contains(&password_len) {
            return Err(UserError::InvalidPassword);
        }
        if self.find_by_name(name).await?.is_some() {
            return Err(UserError::Exists);
        }

        let hash = tokio::task::spawn_blocking({
            let pwd = password.to_string();
            move || password_auth::generate_hash(pwd.as_str())
        })
        .await
        .map_err(|_| UserError::BadCredentials)?;

        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let res = sqlx::query("INSERT INTO users (username, password) VALUES (?1, ?2)")
            .bind(name)
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
        let id = res.last_insert_rowid();

        // 官方把普通用户放进 `users` 组；管理员组是 `admins`。
        if let Some(group_id) = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM groups WHERE name = 'users' LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?
        {
            sqlx::query("INSERT INTO users_groups (user_id, group_id) VALUES (?1, ?2)")
                .bind(id)
                .bind(group_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;

        Ok(UserRow {
            id,
            username: name.to_string(),
            is_admin: false,
            disabled: false,
            disabled_at: None,
        })
    }

    pub async fn find_by_name(&self, username: &str) -> Result<Option<UserRow>> {
        let sql = user_select("WHERE u.username = ?1 LIMIT 1");
        let row = sqlx::query(&sql)
            .bind(username)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.as_ref().map(user_from_row))
    }

    pub async fn find_by_id(&self, user_id: i64) -> Result<Option<UserRow>> {
        let sql = user_select("WHERE u.id = ?1 LIMIT 1");
        let row = sqlx::query(&sql)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.as_ref().map(user_from_row))
    }

    pub async fn authenticate(&self, username: &str, password: &str) -> Result<UserRow> {
        let row = sqlx::query("SELECT id, username, password FROM users WHERE username = ?1")
            .bind(username)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(UserError::BadCredentials)?;

        let hash: String = row.get("password");
        let pwd = password.to_string();
        let ok = tokio::task::spawn_blocking(move || {
            password_auth::verify_password(pwd, &hash).is_ok()
        })
        .await
        .map_err(|_| UserError::BadCredentials)?;
        if !ok {
            return Err(UserError::BadCredentials);
        }

        let id: i64 = row.get("id");
        self.find_by_id(id).await?.ok_or(UserError::NotFound)
    }

    /// 检查官方 `admin` 账号是否仍在使用官方种子口令。非回环部署启动时调用；
    /// 数据库错误向上返回，避免把未知状态误判为安全。
    pub async fn official_default_admin_in_use(&self) -> Result<bool> {
        match self
            .authenticate("admin", crate::config::DEFAULT_OFFICIAL_ADMIN_PASSWORD)
            .await
        {
            Ok(user) => Ok(!user.disabled),
            Err(UserError::BadCredentials) | Err(UserError::NotFound) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// 修改密码：校验当前密码后写入新的 argon2 哈希。
    ///
    /// 错误语义刻意分开：当前密码不对与长度不合法都返回可展示的业务错误，
    /// **不是 401**——客户端把 401 当会话失效，会在改密码填错旧密码时把人踢回登录页。
    pub async fn change_password(
        &self,
        user_id: i64,
        current: &str,
        new: &str,
    ) -> Result<()> {
        if !(6..=128).contains(&new.chars().count()) {
            return Err(UserError::InvalidPassword);
        }
        let hash: String =
            sqlx::query_scalar("SELECT password FROM users WHERE id = ?1 LIMIT 1")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(UserError::BadCredentials)?;

        let old = current.to_string();
        let ok = tokio::task::spawn_blocking(move || {
            password_auth::verify_password(old, &hash).is_ok()
        })
        .await
        .map_err(|_| UserError::BadCredentials)?;
        if !ok {
            return Err(UserError::BadCredentials);
        }
        if current == new {
            return Err(UserError::PasswordUnchanged);
        }

        let hash = tokio::task::spawn_blocking({
            let pwd = new.to_string();
            move || password_auth::generate_hash(pwd.as_str())
        })
        .await
        .map_err(|_| UserError::InvalidPassword)?;

        let res = sqlx::query("UPDATE users SET password = ?2 WHERE id = ?1")
            .bind(user_id)
            .bind(&hash)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() != 1 {
            return Err(UserError::BadCredentials);
        }
        Ok(())
    }

    
    pub async fn list(&self) -> Result<Vec<UserRow>> {
        let sql = user_select("ORDER BY u.id");
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await?;
        Ok(rows.iter().map(user_from_row).collect())
    }

    /// 重置密码（管理员操作）；不校验旧密码。
    pub async fn reset_password(&self, user_id: i64, new: &str) -> Result<()> {
        if !(6..=128).contains(&new.chars().count()) {
            return Err(UserError::InvalidPassword);
        }
        let hash = tokio::task::spawn_blocking({
            let pwd = new.to_string();
            move || password_auth::generate_hash(pwd.as_str())
        })
        .await
        .map_err(|_| UserError::InvalidPassword)?;
        let res = sqlx::query("UPDATE users SET password = ?2 WHERE id = ?1")
            .bind(user_id)
            .bind(&hash)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() != 1 {
            return Err(UserError::NotFound);
        }
        Ok(())
    }

    /// 设置中心侧禁用标记；禁用是本地状态，不写官方 users 表。
    pub async fn set_disabled(
        &self,
        user_id: i64,
        disabled: bool,
        actor_id: i64,
    ) -> Result<()> {
        if self.find_by_id(user_id).await?.is_none() {
            return Err(UserError::NotFound);
        }
        if disabled {
            sqlx::query(
                "INSERT INTO bintier_user_status (user_id, disabled, updated_at, updated_by) \
                 VALUES (?1, 1, datetime('now','localtime'), ?2) \
                 ON CONFLICT(user_id) DO UPDATE SET disabled = 1, \
                   updated_at = excluded.updated_at, updated_by = excluded.updated_by",
            )
            .bind(user_id)
            .bind(actor_id)
            .execute(&self.pool)
            .await?;
        } else {
            sqlx::query("DELETE FROM bintier_user_status WHERE user_id = ?1")
                .bind(user_id)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    /// 仍可登录的管理员数量，用于阻止禁用最后一个管理员。
    pub async fn enabled_admin_count(&self) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT COUNT(*) FROM users u \
             WHERE EXISTS(SELECT 1 FROM users_groups ug JOIN groups g ON g.id = ug.group_id \
                          WHERE ug.user_id = u.id AND g.name = 'admins') \
               AND NOT EXISTS(SELECT 1 FROM bintier_user_status st \
                              WHERE st.user_id = u.id AND st.disabled = 1)",
        )
        .fetch_one(&self.pool)
        .await?)
    }

    /// 每用户单独房间创建上限；没有记录表示跟随所属用户等级。
    pub async fn room_limit(&self, user_id: i64) -> Result<Option<i64>> {
        Ok(sqlx::query_scalar(
            "SELECT max_rooms FROM bintier_user_room_limits WHERE user_id = ?1",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    /// 设置或清除每用户房间创建上限；不会删除该用户已经创建的房间。
    pub async fn set_room_limit(
        &self,
        user_id: i64,
        max_rooms: Option<i64>,
        actor_id: i64,
    ) -> Result<()> {
        if self.find_by_id(user_id).await?.is_none() {
            return Err(UserError::NotFound);
        }
        match max_rooms {
            Some(limit) => {
                if !(0..=MAX_ROOM_LIMIT).contains(&limit) {
                    return Err(UserError::InvalidRoomLimit);
                }
                sqlx::query(
                    "INSERT INTO bintier_user_room_limits \
                        (user_id, max_rooms, updated_at, updated_by) \
                     VALUES (?1, ?2, datetime('now','localtime'), ?3) \
                     ON CONFLICT(user_id) DO UPDATE SET max_rooms = excluded.max_rooms, \
                       updated_at = excluded.updated_at, updated_by = excluded.updated_by",
                )
                .bind(user_id)
                .bind(limit)
                .bind(actor_id)
                .execute(&self.pool)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM bintier_user_room_limits WHERE user_id = ?1")
                    .bind(user_id)
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(())
    }

    /// 将「检查上限 + 创建房间」串行化，避免并发请求同时通过计数检查。
    pub async fn lock_room_create(
        &self,
        user_id: i64,
    ) -> std::result::Result<
        crate::sqlite_lock::LeaseLockGuard,
        crate::sqlite_lock::LeaseLockError,
    > {
        crate::sqlite_lock::acquire(&self.pool, &format!("room-create:{user_id}")).await
    }

    /// 将同一房间的成员容量检查与新增操作串行化。
    pub async fn lock_room_members(
        &self,
        owner_user_id: i64,
        network_id: &str,
    ) -> std::result::Result<
        crate::sqlite_lock::LeaseLockGuard,
        crate::sqlite_lock::LeaseLockError,
    > {
        crate::sqlite_lock::acquire(
            &self.pool,
            &format!("room-members:{owner_user_id}:{network_id}"),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_users() -> Users {
        // 内存库每个连接各自一份，必须限制为单连接。
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for ddl in [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT NOT NULL, password TEXT NOT NULL)",
            "CREATE TABLE groups (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
            "CREATE TABLE users_groups (user_id INTEGER NOT NULL, group_id INTEGER NOT NULL)",
            "CREATE TABLE bintier_user_status (user_id INTEGER PRIMARY KEY, \
                disabled INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL, \
                updated_by INTEGER)",
            "CREATE TABLE bintier_user_room_limits (user_id INTEGER PRIMARY KEY, \
                max_rooms INTEGER NOT NULL CHECK(max_rooms >= 0), updated_at TEXT NOT NULL, \
                updated_by INTEGER)",
        ] {
            sqlx::query(ddl).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO groups (id, name) VALUES (1, 'users'), (2, 'admins')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO users_groups (user_id, group_id) VALUES (1, 2)")
            .execute(&pool)
            .await
            .unwrap();
        let hash = password_auth::generate_hash("oldpass123");
        sqlx::query("INSERT INTO users (id, username, password) VALUES (1, 'alice', ?1)")
            .bind(hash)
            .execute(&pool)
            .await
            .unwrap();
        crate::sqlite_lock::init(&pool).await.unwrap();
        Users { pool }
    }

    #[tokio::test]
    async fn password_change_checks_current_password_and_applies_new_hash() {
        let users = test_users().await;
        assert!(matches!(
            users.change_password(1, "wrongpass", "newpass123").await,
            Err(UserError::BadCredentials)
        ));
        // 与当前密码相同不是 401：只作为表单错误返回。
        assert!(matches!(
            users.change_password(1, "oldpass123", "oldpass123").await,
            Err(UserError::PasswordUnchanged)
        ));
        assert!(matches!(
            users.change_password(1, "oldpass123", "short").await,
            Err(UserError::InvalidPassword)
        ));

        users
            .change_password(1, "oldpass123", "newpass123")
            .await
            .unwrap();
        assert!(users.authenticate("alice", "newpass123").await.is_ok());
        assert!(users.authenticate("alice", "oldpass123").await.is_err());
    }

    #[tokio::test]
    async fn default_official_admin_credentials_are_detected_until_password_changes() {
        let users = test_users().await;
        assert!(!users.official_default_admin_in_use().await.unwrap());
        let hash =
            password_auth::generate_hash(crate::config::DEFAULT_OFFICIAL_ADMIN_PASSWORD);
        sqlx::query("INSERT INTO users (id, username, password) VALUES (2, 'admin', ?1)")
            .bind(hash)
            .execute(&users.pool)
            .await
            .unwrap();
        assert!(users.official_default_admin_in_use().await.unwrap());
        users.reset_password(2, "new-strong-pass").await.unwrap();
        assert!(!users.official_default_admin_in_use().await.unwrap());
    }

    #[tokio::test]
    async fn disable_reset_and_admin_count_are_center_local() {
        let users = test_users().await;
        let alice = users.find_by_id(1).await.unwrap().unwrap();
        assert!(alice.is_admin);
        assert!(!alice.disabled);

        users.set_disabled(1, true, 1).await.unwrap();
        let alice = users.find_by_id(1).await.unwrap().unwrap();
        assert!(alice.disabled);
        assert!(alice.disabled_at.is_some());
        // 登录失败语义不变：密码正确但账号被禁用时仍返回用户行。
        let authenticated = users.authenticate("alice", "oldpass123").await.unwrap();
        assert!(authenticated.disabled);
        assert!(matches!(
            users.authenticate("alice", "wrongpass").await,
            Err(UserError::BadCredentials)
        ));
        assert_eq!(users.enabled_admin_count().await.unwrap(), 0);

        users.set_disabled(1, false, 1).await.unwrap();
        assert!(!users.find_by_id(1).await.unwrap().unwrap().disabled);
        assert_eq!(users.enabled_admin_count().await.unwrap(), 1);

        assert!(matches!(
            users.reset_password(1, "short").await,
            Err(UserError::InvalidPassword)
        ));
        assert!(matches!(
            users.reset_password(99, "newpass123").await,
            Err(UserError::NotFound)
        ));
        users.reset_password(1, "newpass123").await.unwrap();
        assert!(users.authenticate("alice", "newpass123").await.is_ok());
        assert!(users.authenticate("alice", "oldpass123").await.is_err());
    }

    #[tokio::test]
    async fn room_limit_can_be_set_and_cleared_per_user() {
        let users = test_users().await;
        assert_eq!(users.room_limit(1).await.unwrap(), None);
        users.set_room_limit(1, Some(0), 1).await.unwrap();
        assert_eq!(users.room_limit(1).await.unwrap(), Some(0));
        users.set_room_limit(1, Some(12), 1).await.unwrap();
        assert_eq!(users.room_limit(1).await.unwrap(), Some(12));
        assert!(matches!(
            users.set_room_limit(1, Some(-1), 1).await,
            Err(UserError::InvalidRoomLimit)
        ));
        assert!(matches!(
            users.set_room_limit(1, Some(MAX_ROOM_LIMIT + 1), 1).await,
            Err(UserError::InvalidRoomLimit)
        ));
        assert!(matches!(
            users.set_room_limit(99, Some(3), 1).await,
            Err(UserError::NotFound)
        ));
        users.set_room_limit(1, None, 1).await.unwrap();
        assert_eq!(users.room_limit(1).await.unwrap(), None);
    }

}
