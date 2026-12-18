//! 好友、好友申请与好友房间共享。
//!
//! 好友关系与共享记录写在官方 easytier-web 的同一个 SQLite 库里（`bintier_*`
//! 表）。共享房间**不写入**官方 `network_members`：跨用户设备无法通过官方
//! `add_members` 的归属校验。实际下发走 easytier-web 的内部 managed-config
//! PATCH，把房主的网络配置作为额外实例推给好友的设备；只增删我们自己的
//! `share_id`，不覆盖好友自己的 central 网络。
//!
//! 红线：`network_secret` / `peer_urls` 只存在于这里与下发给内核的配置中，
//! 绝不进入 `/api/client/*` 响应、日志或审计详情。

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::central_db::DeviceRoom;
use crate::easytier::{WebClient, WebError};

#[derive(Debug, thiserror::Error)]
pub enum SocialError {
    #[error("{message}")]
    App {
        code: &'static str,
        status: u16,
        message: String,
    },
    #[error("数据库错误：{0}")]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Web(#[from] WebError),
}

impl From<crate::sqlite_lock::LeaseLockError> for SocialError {
    fn from(error: crate::sqlite_lock::LeaseLockError) -> Self {
        match error {
            crate::sqlite_lock::LeaseLockError::Db(db) => SocialError::Db(db),
            crate::sqlite_lock::LeaseLockError::Busy => {
                SocialError::app("invite_busy", "邀请码兑换正在处理中，请稍后重试")
            }
            crate::sqlite_lock::LeaseLockError::Lost => {
                SocialError::app("invite_busy", "邀请码兑换已超时，请重新尝试")
            }
        }
    }
}

pub type Result<T> = std::result::Result<T, SocialError>;

impl SocialError {
    fn app(code: &'static str, message: impl Into<String>) -> Self {
        let status = match code {
            "cannot_friend_self" | "invalid_invite_code" | "cannot_redeem_own_invite" => 400,
            "user_not_found"
            | "request_not_found"
            | "not_room_owner"
            | "share_not_found"
            | "service_not_found"
            | "invite_not_found"
            | "invite_revoked"
            | "invite_expired"
            | "invite_exhausted" => 404,
            "not_request_recipient" => 403,
            _ => 409,
        };
        Self::App {
            code,
            status,
            message: message.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::App { code, .. } => code,
            Self::Db(_) => "db_error",
            Self::Web(_) => "web_error",
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::App { status, .. } => *status,
            Self::Db(_) => 500,
            Self::Web(_) => 502,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FriendLite {
    pub user_id: i64,
    pub username: String,
    pub online: bool,
    pub device_count: i64,
    pub shared_rooms: Vec<SharedRoomLite>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SharedRoomLite {
    pub network_id: String,
    pub display_name: String,
    pub state: String,
    /// `connect`（可加入组网）/ `view`（只读查看）。
    pub access: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FriendRequestLite {
    pub request_id: i64,
    pub user_id: i64,
    pub username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub created_at: i64,
}

/// 邀请码展示信息。邀请码明文只在创建时返回一次，库里只存哈希。
#[derive(Debug, Clone, Serialize)]
pub struct InviteLite {
    pub invite_id: String,
    pub network_id: String,
    pub max_uses: i64,
    pub used_count: i64,
    pub expires_at: i64,
    pub revoked: bool,
    pub requires_approval: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct CreatedInvite {
    pub invite: InviteLite,
    pub code: String,
}

#[derive(Debug, Clone)]
pub struct RedeemOutcome {
    pub network_id: String,
    pub owner_user_id: i64,
    pub targets: Vec<ShareTarget>,
    /// 需要房主确认：此时 targets 为空，不能下发配置。
    pub pending_approval: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct FriendsSnapshot {
    pub friends: Vec<FriendLite>,
    pub incoming: Vec<FriendRequestLite>,
    pub outgoing: Vec<FriendRequestLite>,
}

#[derive(Debug, Clone)]
pub struct ShareTarget {
    pub friend_user_id: i64,
    pub machine_id: String,
    #[allow(dead_code)]
    pub share_id: String,
}

#[derive(Debug, Clone)]
pub struct ShareMember {
    pub friend_user_id: i64,
    pub machine_id: Option<String>,
    pub state: String,
    pub access: String,
    pub allocated_ipv4: Option<String>,
    pub ip_fixed: bool,
}

struct RoomRow {
    network_name: String,
    network_secret: String,
    networking_method: String,
    peer_urls: String,
    public_server_url: Option<String>,
    virtual_cidr: Option<String>,
    enforced: bool,
}

/// 服务快捷入口（个人书签）。`network_id` 必须是本人创建的房间；
/// 房间被删除后书签保留，`room_name` 变为空，界面提示「房间已删除」。
#[derive(Debug, Clone, Serialize)]
pub struct ServiceRow {
    pub id: String,
    pub network_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_name: Option<String>,
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub note: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 已校验的服务输入。
#[derive(Debug, Clone)]
pub struct ServiceInput {
    pub network_id: String,
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub note: String,
}

fn service_from_row(row: &sqlx::sqlite::SqliteRow) -> ServiceRow {
    let port: i64 = row.get("port");
    ServiceRow {
        id: row.get("id"),
        network_id: row.get("network_id"),
        room_name: row.get("room_name"),
        name: row.get("name"),
        kind: row.get("kind"),
        host: row.get("host"),
        port: port.clamp(0, 65535) as u16,
        username: row.get("username"),
        note: row.get("note"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

pub struct SocialDb {
    pool: SqlitePool,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn enforce_member_capacity(limit: i64, current: i64, additional: i64) -> Result<()> {
    if current + additional > limit {
        return Err(SocialError::app(
            "room_member_limit",
            format!(
                "该房间最多可容纳 {limit} 名成员（含房主设备），当前已有 {current} 名"
            ),
        ));
    }
    Ok(())
}

fn canonical(a: i64, b: i64) -> (i64, i64) {
    if a < b { (a, b) } else { (b, a) }
}

impl SocialDb {
    pub async fn open(db_path: &str) -> Result<Self> {
        let dsn = format!("sqlite://{db_path}?mode=rwc");
        let pool = SqlitePool::connect(&dsn).await?;
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS bintier_friend_requests (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_a INTEGER NOT NULL,
                user_b INTEGER NOT NULL,
                requested_by INTEGER NOT NULL,
                message TEXT,
                status TEXT NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending','accepted','declined')),
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                resolved_at INTEGER,
                CHECK (user_a < user_b),
                CHECK (requested_by IN (user_a, user_b)),
                UNIQUE (user_a, user_b),
                FOREIGN KEY (user_a) REFERENCES users(id) ON DELETE CASCADE,
                FOREIGN KEY (user_b) REFERENCES users(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS bintier_friendships (
                user_a INTEGER NOT NULL,
                user_b INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (user_a, user_b),
                CHECK (user_a < user_b),
                FOREIGN KEY (user_a) REFERENCES users(id) ON DELETE CASCADE,
                FOREIGN KEY (user_b) REFERENCES users(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS bintier_room_shares (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                share_id TEXT NOT NULL UNIQUE,
                owner_user_id INTEGER NOT NULL,
                network_id TEXT NOT NULL,
                friend_user_id INTEGER NOT NULL,
                machine_id TEXT,
                allocated_ipv4 TEXT,
                ip_fixed INTEGER NOT NULL DEFAULT 0,
                state TEXT NOT NULL DEFAULT 'pending'
                    CHECK (state IN ('requested','pending','active','revoked','left')),
                access TEXT NOT NULL DEFAULT 'connect'
                    CHECK (access IN ('connect','view')),
                last_error TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                CHECK (owner_user_id <> friend_user_id),
                FOREIGN KEY (owner_user_id) REFERENCES users(id) ON DELETE CASCADE,
                FOREIGN KEY (friend_user_id) REFERENCES users(id) ON DELETE CASCADE
            );
            CREATE UNIQUE INDEX IF NOT EXISTS idx_bintier_share_machine
                ON bintier_room_shares(owner_user_id, network_id, friend_user_id, machine_id)
                WHERE machine_id IS NOT NULL AND state IN ('requested','pending','active');
            CREATE UNIQUE INDEX IF NOT EXISTS idx_bintier_share_ip
                ON bintier_room_shares(owner_user_id, network_id, allocated_ipv4)
                WHERE allocated_ipv4 IS NOT NULL AND state IN ('requested','pending','active');
            CREATE TABLE IF NOT EXISTS bintier_room_invites (
                invite_id TEXT PRIMARY KEY,
                owner_user_id INTEGER NOT NULL,
                network_id TEXT NOT NULL,
                code_hash TEXT NOT NULL UNIQUE,
                max_uses INTEGER NOT NULL,
                used_count INTEGER NOT NULL DEFAULT 0,
                expires_at INTEGER NOT NULL,
                revoked_at INTEGER,
                requires_approval INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                FOREIGN KEY (owner_user_id) REFERENCES users(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_bintier_room_invites_room
                ON bintier_room_invites(owner_user_id, network_id);
            CREATE TABLE IF NOT EXISTS bintier_room_invite_uses (
                invite_id TEXT NOT NULL,
                user_id INTEGER NOT NULL,
                machine_id TEXT NOT NULL,
                share_id TEXT,
                status TEXT NOT NULL DEFAULT 'active',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (invite_id, machine_id)
            );
            CREATE INDEX IF NOT EXISTS idx_bintier_room_invite_uses_share
                ON bintier_room_invite_uses(share_id);
            CREATE TABLE IF NOT EXISTS bintier_services (
                id TEXT PRIMARY KEY,
                user_id INTEGER NOT NULL,
                network_id TEXT NOT NULL,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                username TEXT NOT NULL DEFAULT '',
                note TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_bintier_services_user
                ON bintier_services(user_id, updated_at);
            "#,
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS bintier_room_member_notes (
                owner_user_id INTEGER NOT NULL,
                network_id TEXT NOT NULL,
                member_key TEXT NOT NULL,
                note TEXT NOT NULL,
                updated_by INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (owner_user_id, network_id, member_key)
            )",
        )
        .execute(&pool)
        .await?;
        bintier_relay_gateway::store::RelayStore::from_pool(pool.clone())
            .await
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;

        // 老库升级：共享权限是后加的列。已有共享保持原来的「可加入」行为。
        let has_access: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('bintier_room_shares') \
             WHERE name = 'access'",
        )
        .fetch_one(&pool)
        .await?;
        if has_access == 0 {
            sqlx::query(
                "ALTER TABLE bintier_room_shares \
                 ADD COLUMN access TEXT NOT NULL DEFAULT 'connect'",
            )
            .execute(&pool)
            .await?;
        }

        // 老库升级：共享增加「待房主确认」状态。SQLite 不能改 CHECK，只能重建表。
        // 唯一索引也要把 requested 算进去，避免同一设备重复申请、抢占同一个 IP。
        let shares_sql: Option<String> = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master \
             WHERE type = 'table' AND name = 'bintier_room_shares'",
        )
        .fetch_optional(&pool)
        .await?;
        if shares_sql
            .as_deref()
            .map(|sql| !sql.contains("'requested'"))
            .unwrap_or(false)
        {
            // 重建必须在一个事务里完成：中途失败时原表与数据都要保持可用。
            let mut tx = crate::sqlite_tx::begin_immediate(&pool).await?;
            for sql in [
                "DROP TABLE IF EXISTS bintier_room_shares_v2",
                r#"CREATE TABLE bintier_room_shares_v2 (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    share_id TEXT NOT NULL UNIQUE,
                    owner_user_id INTEGER NOT NULL,
                    network_id TEXT NOT NULL,
                    friend_user_id INTEGER NOT NULL,
                    machine_id TEXT,
                    allocated_ipv4 TEXT,
                    ip_fixed INTEGER NOT NULL DEFAULT 0,
                    state TEXT NOT NULL DEFAULT 'pending'
                        CHECK (state IN ('requested','pending','active','revoked','left')),
                    access TEXT NOT NULL DEFAULT 'connect'
                        CHECK (access IN ('connect','view')),
                    last_error TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    CHECK (owner_user_id <> friend_user_id),
                    FOREIGN KEY (owner_user_id) REFERENCES users(id) ON DELETE CASCADE,
                    FOREIGN KEY (friend_user_id) REFERENCES users(id) ON DELETE CASCADE
                )"#,
                r#"INSERT INTO bintier_room_shares_v2
                    (id, share_id, owner_user_id, network_id, friend_user_id, machine_id,
                     allocated_ipv4, state, access, last_error, created_at, updated_at)
                SELECT id, share_id, owner_user_id, network_id, friend_user_id, machine_id,
                       allocated_ipv4, state, access, last_error, created_at, updated_at
                FROM bintier_room_shares"#,
                "DROP TABLE bintier_room_shares",
                "ALTER TABLE bintier_room_shares_v2 RENAME TO bintier_room_shares",
                r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_bintier_share_machine
                    ON bintier_room_shares(owner_user_id, network_id, friend_user_id, machine_id)
                    WHERE machine_id IS NOT NULL AND state IN ('requested','pending','active')"#,
                r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_bintier_share_ip
                    ON bintier_room_shares(owner_user_id, network_id, allocated_ipv4)
                    WHERE allocated_ipv4 IS NOT NULL AND state IN ('requested','pending','active')"#,
            ] {
                sqlx::query(sql).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }

        // 老库升级：区分共享成员的固定地址与自动分配地址。
        let has_ip_fixed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('bintier_room_shares') \
             WHERE name = 'ip_fixed'",
        )
        .fetch_one(&pool)
        .await?;
        if has_ip_fixed == 0 {
            sqlx::query(
                "ALTER TABLE bintier_room_shares \
                 ADD COLUMN ip_fixed INTEGER NOT NULL DEFAULT 0",
            )
            .execute(&pool)
            .await?;
        }

        let has_requires_approval: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('bintier_room_invites') \
             WHERE name = 'requires_approval'",
        )
        .fetch_one(&pool)
        .await?;
        if has_requires_approval == 0 {
            sqlx::query(
                "ALTER TABLE bintier_room_invites \
                 ADD COLUMN requires_approval INTEGER NOT NULL DEFAULT 0",
            )
            .execute(&pool)
            .await?;
        }

        let has_use_status: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('bintier_room_invite_uses') \
             WHERE name = 'status'",
        )
        .fetch_one(&pool)
        .await?;
        if has_use_status == 0 {
            // 老数据都已经兑现，默认 active。
            sqlx::query(
                "ALTER TABLE bintier_room_invite_uses \
                 ADD COLUMN status TEXT NOT NULL DEFAULT 'active'",
            )
            .execute(&pool)
            .await?;
        }

        // 使用记录的时间线：申请时间 + 最近一次状态变化时间。
        let has_use_updated: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('bintier_room_invite_uses') \
             WHERE name = 'updated_at'",
        )
        .fetch_one(&pool)
        .await?;
        if has_use_updated == 0 {
            sqlx::query(
                "ALTER TABLE bintier_room_invite_uses \
                 ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0",
            )
            .execute(&pool)
            .await?;
            sqlx::query(
                "UPDATE bintier_room_invite_uses SET updated_at = created_at \
                 WHERE updated_at = 0",
            )
            .execute(&pool)
            .await?;
        }

        crate::sqlite_lock::init(&pool).await?;
        Ok(Self { pool })
    }

    async fn user_id_by_name(&self, username: &str) -> Result<i64> {
        let id: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ?1")
            .bind(username.trim())
            .fetch_optional(&self.pool)
            .await?;
        id.ok_or_else(|| SocialError::app("user_not_found", "找不到这个中心账号"))
    }

    async fn user_name(&self, user_id: i64) -> Result<String> {
        let name: Option<String> = sqlx::query_scalar("SELECT username FROM users WHERE id = ?1")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        name.ok_or_else(|| SocialError::app("user_not_found", "账号不存在"))
    }

    async fn are_friends(&self, a: i64, b: i64) -> Result<bool> {
        let (low, high) = canonical(a, b);
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM bintier_friendships WHERE user_a = ?1 AND user_b = ?2",
        )
        .bind(low)
        .bind(high)
        .fetch_optional(&self.pool)
        .await?;
        Ok(found.is_some())
    }

    pub async fn send_request(&self, me: i64, username: &str, message: Option<&str>) -> Result<i64> {
        let target = self.user_id_by_name(username).await?;
        if target == me {
            return Err(SocialError::app("cannot_friend_self", "不能添加自己为好友"));
        }
        if self.are_friends(me, target).await? {
            return Err(SocialError::app("already_friends", "你们已经是好友"));
        }
        let (a, b) = canonical(me, target);
        let existing = sqlx::query(
            "SELECT requested_by, status FROM bintier_friend_requests \
             WHERE user_a = ?1 AND user_b = ?2",
        )
        .bind(a)
        .bind(b)
        .fetch_optional(&self.pool)
        .await?;
        let now = now_secs();
        if let Some(row) = existing {
            let requested_by: i64 = row.get("requested_by");
            let status: String = row.get("status");
            if status == "pending" {
                return if requested_by == me {
                    Err(SocialError::app(
                        "request_already_pending",
                        "好友申请已发送，等待对方处理",
                    ))
                } else {
                    Err(SocialError::app(
                        "incoming_request_pending",
                        "对方已经向你发送了好友申请，请在好友申请中接受",
                    ))
                };
            }
            if status == "accepted" {
                return Err(SocialError::app("already_friends", "你们已经是好友"));
            }
            sqlx::query(
                "UPDATE bintier_friend_requests \
                 SET requested_by = ?1, message = ?2, status = 'pending', \
                     updated_at = ?3, resolved_at = NULL \
                 WHERE user_a = ?4 AND user_b = ?5",
            )
            .bind(me)
            .bind(message)
            .bind(now)
            .bind(a)
            .bind(b)
            .execute(&self.pool)
            .await?;
            return Ok(target);
        }
        sqlx::query(
            "INSERT INTO bintier_friend_requests \
             (user_a, user_b, requested_by, message, status, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, 'pending', ?5, ?5)",
        )
        .bind(a)
        .bind(b)
        .bind(me)
        .bind(message)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(target)
    }

    pub async fn respond(&self, me: i64, request_id: i64, accept: bool) -> Result<i64> {
        let row = sqlx::query(
            "SELECT user_a, user_b, requested_by, status FROM bintier_friend_requests WHERE id = ?1",
        )
        .bind(request_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| SocialError::app("request_not_found", "好友申请不存在"))?;
        let a: i64 = row.get("user_a");
        let b: i64 = row.get("user_b");
        let requested_by: i64 = row.get("requested_by");
        let status: String = row.get("status");
        if me != a && me != b {
            return Err(SocialError::app("request_not_found", "好友申请不存在"));
        }
        if requested_by == me {
            return Err(SocialError::app(
                "not_request_recipient",
                "只能处理别人发给你的好友申请",
            ));
        }
        if status != "pending" {
            return Err(SocialError::app(
                "request_not_found",
                "好友申请已经处理过了",
            ));
        }
        let now = now_secs();
        let next = if accept { "accepted" } else { "declined" };
        sqlx::query(
            "UPDATE bintier_friend_requests \
             SET status = ?1, updated_at = ?2, resolved_at = ?2 WHERE id = ?3",
        )
        .bind(next)
        .bind(now)
        .bind(request_id)
        .execute(&self.pool)
        .await?;
        if accept {
            sqlx::query(
                "INSERT OR IGNORE INTO bintier_friendships (user_a, user_b, created_at) \
                 VALUES (?1, ?2, ?3)",
            )
            .bind(a)
            .bind(b)
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        Ok(if me == a { b } else { a })
    }

    pub async fn snapshot(
        &self,
        me: i64,
        machine_id: &str,
        online: &HashSet<String>,
    ) -> Result<FriendsSnapshot> {
        let friend_rows = sqlx::query(
            "SELECT u.id, u.username FROM bintier_friendships f \
             JOIN users u ON u.id = CASE WHEN f.user_a = ?1 THEN f.user_b ELSE f.user_a END \
             WHERE f.user_a = ?1 OR f.user_b = ?1 ORDER BY u.username",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        let mut friends = Vec::with_capacity(friend_rows.len());
        for row in friend_rows {
            let user_id: i64 = row.get("id");
            let username: String = row.get("username");
            let devices: Vec<String> =
                sqlx::query_scalar("SELECT machine_id FROM devices WHERE user_id = ?1")
                    .bind(user_id)
                    .fetch_all(&self.pool)
                    .await?;
            let online_now = devices.iter().any(|d| online.contains(d));
            let rooms = sqlx::query(
                // 同一好友可能有多台设备，按房间聚合，避免界面出现重复 chips。
                "SELECT s.network_id, n.display_name, MAX(s.state) AS state, \
                        MIN(s.access) AS access \
                 FROM bintier_room_shares s \
                 JOIN networks n ON n.user_id = s.owner_user_id AND n.id = s.network_id \
                 WHERE s.owner_user_id = ?1 AND s.friend_user_id = ?2 \
                   AND s.state IN ('pending','active') \
                 GROUP BY s.network_id, n.display_name \
                 ORDER BY n.display_name",
            )
            .bind(me)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await?;
            let shared_rooms = rooms
                .into_iter()
                .map(|r| SharedRoomLite {
                    network_id: r.get("network_id"),
                    display_name: r.get("display_name"),
                    state: r.get("state"),
                    access: r.get("access"),
                })
                .collect();
            friends.push(FriendLite {
                user_id,
                username,
                online: online_now,
                device_count: devices.len() as i64,
                shared_rooms,
            });
        }

        let requests = sqlx::query(
            "SELECT r.id, r.requested_by, u.id AS user_id, u.username, r.message, r.created_at \
             FROM bintier_friend_requests r \
             JOIN users u ON u.id = CASE WHEN r.user_a = ?1 THEN r.user_b ELSE r.user_a END \
             WHERE (r.user_a = ?1 OR r.user_b = ?1) AND r.status = 'pending' \
             ORDER BY r.created_at DESC",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        let mut incoming = Vec::new();
        let mut outgoing = Vec::new();
        for row in requests {
            let requested_by: i64 = row.get("requested_by");
            let item = FriendRequestLite {
                request_id: row.get("id"),
                user_id: row.get("user_id"),
                username: row.get("username"),
                message: row.get("message"),
                created_at: row.get("created_at"),
            };
            if requested_by == me {
                outgoing.push(item);
            } else {
                incoming.push(item);
            }
        }
        let _ = machine_id;
        Ok(FriendsSnapshot {
            friends,
            incoming,
            outgoing,
        })
    }

    pub async fn remove_friend(&self, me: i64, friend_id: i64) -> Result<Vec<ShareTarget>> {
        if !self.are_friends(me, friend_id).await? {
            return Err(SocialError::app("not_friends", "对方不是你的好友"));
        }
        let (a, b) = canonical(me, friend_id);
        sqlx::query("DELETE FROM bintier_friendships WHERE user_a = ?1 AND user_b = ?2")
            .bind(a)
            .bind(b)
            .execute(&self.pool)
            .await?;
        let targets = self.revoke_shares_between(me, friend_id).await?;
        Ok(targets)
    }

    async fn revoke_shares_between(&self, a: i64, b: i64) -> Result<Vec<ShareTarget>> {
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let rows = sqlx::query(
            "SELECT share_id, friend_user_id, machine_id, state FROM bintier_room_shares \
             WHERE ((owner_user_id = ?1 AND friend_user_id = ?2) \
                 OR (owner_user_id = ?2 AND friend_user_id = ?1)) \
               AND state IN ('requested','pending','active')",
        )
        .bind(a)
        .bind(b)
        .fetch_all(&mut *tx)
        .await?;
        let mut targets = Vec::new();
        for row in rows {
            let machine: Option<String> = row.get("machine_id");
            let share_id: String = row.get("share_id");
            let state: String = row.get("state");
            if state == "requested" {
                let changed = sqlx::query(
                    "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
                     WHERE share_id = ?2 AND state = 'requested'",
                )
                .bind(now_secs())
                .bind(&share_id)
                .execute(&mut *tx)
                .await?;
                if changed.rows_affected() == 0 {
                    continue;
                }
                cancel_pending_uses_in(&mut tx, &share_id).await?;
                continue;
            }
            let changed = sqlx::query(
                "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
                 WHERE share_id = ?2 AND state IN ('pending','active')",
            )
            .bind(now_secs())
            .bind(&share_id)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                continue;
            }
            // 还没同步成功的共享也要退回邀请名额。
            cancel_pending_uses_in(&mut tx, &share_id).await?;
            if let Some(machine_id) = machine {
                targets.push(ShareTarget {
                    friend_user_id: row.get("friend_user_id"),
                    machine_id,
                    share_id,
                });
            }
        }
        tx.commit().await?;
        Ok(targets)
    }

    /// 实际占用席位的成员数：官方成员 + 已接受或待下发的可连接共享。
    /// 待确认申请与只读共享不计入。
    pub async fn room_member_seat_count(
        &self,
        owner: i64,
        network_id: &str,
    ) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT \
                (SELECT COUNT(*) FROM network_members \
                 WHERE user_id = ?1 AND network_id = ?2) + \
                (SELECT COUNT(*) FROM bintier_room_shares \
                 WHERE owner_user_id = ?1 AND network_id = ?2 \
                   AND access = 'connect' AND state IN ('pending','active'))",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_one(&self.pool)
        .await?)
    }

    async fn ensure_new_member_capacity(
        &self,
        owner: i64,
        network_id: &str,
        max_members: Option<i64>,
        pending_approval: bool,
    ) -> Result<()> {
        let Some(limit) = max_members else {
            return Ok(());
        };
        if pending_approval {
            return Ok(());
        }
        let current = self.room_member_seat_count(owner, network_id).await?;
        enforce_member_capacity(limit, current, 1)
    }

    async fn room_row(&self, owner: i64, network_id: &str) -> Result<RoomRow> {
        let row = sqlx::query(
            "SELECT network_name, network_secret, networking_method, peer_urls, \
                    public_server_url, virtual_cidr, \
                    EXISTS(SELECT 1 FROM bintier_relay_policies p \
                           WHERE p.user_id = ?1 AND p.network_id = ?2) AS enforced \
             FROM networks WHERE user_id = ?1 AND id = ?2",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| SocialError::app("not_room_owner", "只有房主可以共享这个房间"))?;
        Ok(RoomRow {
            network_name: row.get("network_name"),
            network_secret: row.get("network_secret"),
            networking_method: row.get("networking_method"),
            peer_urls: row.get("peer_urls"),
            public_server_url: row.get("public_server_url"),
            virtual_cidr: row.get("virtual_cidr"),
            enforced: row.get::<i64, _>("enforced") != 0,
        })
    }

    /// 共享房间给好友，或调整已有共享的访问级别。
    ///
    /// `access`：
    /// - `connect`：完整加入组网（现有行为），分配虚拟 IP 并下发 managed-config；
    /// - `view`：只读，不下发配置、不分配 IP；好友能在列表里看到房间但不能加入。
    ///
    /// 调整已有共享时对所有设备生效。只读 → 可加入会在本次同步里补发配置；
    /// 可加入 → 只读会把已下发的实例从对方设备删除。
    pub async fn share_room(
        &self,
        owner: i64,
        network_id: &str,
        friend_id: i64,
        access: &str,
    ) -> Result<Vec<ShareTarget>> {
        self.share_room_limited(owner, network_id, friend_id, access, None)
            .await
    }

    /// 与 [`Self::share_room`] 相同，但在写入任何共享前按房主等级预留席位。
    pub async fn share_room_limited(
        &self,
        owner: i64,
        network_id: &str,
        friend_id: i64,
        access: &str,
        max_members: Option<i64>,
    ) -> Result<Vec<ShareTarget>> {
        let access = match access.trim() {
            "connect" => "connect",
            "view" => "view",
            _ => {
                return Err(SocialError::app(
                    "bad_share_access",
                    "共享权限只能是只读或可连接",
                ))
            }
        };
        if !self.are_friends(owner, friend_id).await? {
            return Err(SocialError::app("not_friends", "只能把房间共享给好友"));
        }
        let room = self.room_row(owner, network_id).await?;
        let devices: Vec<String> = sqlx::query_scalar(
            "SELECT machine_id FROM devices WHERE user_id = ?1 ORDER BY last_seen_time DESC",
        )
        .bind(friend_id)
        .fetch_all(&self.pool)
        .await?;
        if devices.is_empty() {
            return Err(SocialError::app(
                "friend_no_device",
                "对方还没有可用设备，请对方先登录并连接一次中心",
            ));
        }
        for device in &devices {
            let has_rev: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM managed_config_revisions WHERE user_id = ?1 AND device_id = ?2",
            )
            .bind(friend_id)
            .bind(device)
            .fetch_optional(&self.pool)
            .await?;
            if has_rev.is_none() {
                return Err(SocialError::app(
                    "friend_not_connected",
                    "对方尚未连接过中心，请对方先连接一次后再拉入房间",
                ));
            }
        }

        if access == "connect" {
            if let Some(limit) = max_members {
                let mut additional = 0i64;
                for device in &devices {
                    let existing: Option<(String, String)> = sqlx::query_as(
                        "SELECT state, access FROM bintier_room_shares \
                         WHERE owner_user_id = ?1 AND network_id = ?2 \
                           AND friend_user_id = ?3 AND machine_id = ?4 \
                           AND state IN ('requested','pending','active')",
                    )
                    .bind(owner)
                    .bind(network_id)
                    .bind(friend_id)
                    .bind(device)
                    .fetch_optional(&self.pool)
                    .await?;
                    let already_reserved = existing
                        .as_ref()
                        .map(|(state, access)| {
                            access == "connect" && matches!(state.as_str(), "pending" | "active")
                        })
                        .unwrap_or(false);
                    if !already_reserved {
                        additional += 1;
                    }
                }
                let current = self.room_member_seat_count(owner, network_id).await?;
                enforce_member_capacity(limit, current, additional)?;
            }
        }

        let mut used = self.used_addresses(owner, network_id).await?;
        let mut targets = Vec::new();
        for device in devices {
            let existing: Option<(String, String, String, Option<String>)> = sqlx::query_as(
                "SELECT share_id, state, access, allocated_ipv4 \
                 FROM bintier_room_shares \
                 WHERE owner_user_id = ?1 AND network_id = ?2 AND friend_user_id = ?3 \
                   AND machine_id = ?4 AND state IN ('requested','pending','active')",
            )
            .bind(owner)
            .bind(network_id)
            .bind(friend_id)
            .bind(&device)
            .fetch_optional(&self.pool)
            .await?;
            if let Some((share_id, state, old_access, old_ip)) = existing {
                let next_ip = if access == "connect" {
                    old_ip.clone().or_else(|| {
                        room.virtual_cidr
                            .as_deref()
                            .and_then(|cidr| allocate_ip(cidr, &mut used))
                    })
                } else {
                    None
                };
                let next_state = if access == "view" {
                    "active"
                } else if state == "requested" {
                    // 房主直接把这个设备拉进房间，等于通过它的加入申请。
                    "pending"
                } else if old_access == "connect" {
                    state.as_str()
                } else {
                    // 只读 → 可加入要等配置真正下发后才算加入。
                    "pending"
                };
                if old_access != access || next_ip != old_ip || state != next_state {
                    let changed = sqlx::query(
                        "UPDATE bintier_room_shares \
                         SET access = ?1, allocated_ipv4 = ?2, state = ?3, updated_at = ?4 \
                         WHERE share_id = ?5 AND state IN ('requested','pending','active')",
                    )
                    .bind(access)
                    .bind(&next_ip)
                    .bind(next_state)
                    .bind(now_secs())
                    .bind(&share_id)
                    .execute(&self.pool)
                    .await?;
                    if changed.rows_affected() == 0 {
                        // 并发撤销已经处理了这条共享，不能把它复活。
                        continue;
                    }
                }
                if state == "requested" {
                    sqlx::query(
                        "UPDATE bintier_room_invite_uses SET status = 'active', updated_at = ?2 \
                         WHERE share_id = ?1 AND status = 'pending'",
                    )
                    .bind(&share_id)
                    .bind(now_secs())
                    .execute(&self.pool)
                    .await?;
                }
                // 只有曾经/现在需要配置的情况才同步：只读共享本身不需要下发。
                if access == "connect" || old_access == "connect" {
                    targets.push(ShareTarget {
                        friend_user_id: friend_id,
                        machine_id: device,
                        share_id,
                    });
                }
                continue;
            }
            let ip = if access == "connect" {
                room.virtual_cidr
                    .as_deref()
                    .and_then(|cidr| allocate_ip(cidr, &mut used))
            } else {
                None
            };
            let state = if access == "view" { "active" } else { "pending" };
            let share_id = Uuid::new_v4().to_string();
            let now = now_secs();
            sqlx::query(
                "INSERT INTO bintier_room_shares \
                 (share_id, owner_user_id, network_id, friend_user_id, machine_id, \
                  allocated_ipv4, state, access, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            )
            .bind(&share_id)
            .bind(owner)
            .bind(network_id)
            .bind(friend_id)
            .bind(&device)
            .bind(&ip)
            .bind(state)
            .bind(access)
            .bind(now)
            .execute(&self.pool)
            .await?;
            // 只读共享也同步一次：如果对方设备上残留过这个房间的旧实例，
        // sync_machine 会把它列入 delete_instance_ids 清掉。
        targets.push(ShareTarget {
            friend_user_id: friend_id,
            machine_id: device,
            share_id,
        });
        }
        Ok(targets)
    }

    pub async fn revoke_room(
        &self,
        owner: i64,
        network_id: &str,
        friend_id: i64,
    ) -> Result<Vec<ShareTarget>> {
        self.room_row(owner, network_id).await?;
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let rows = sqlx::query(
            "SELECT share_id, machine_id, state FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 AND friend_user_id = ?3 \
               AND state IN ('requested','pending','active')",
        )
        .bind(owner)
        .bind(network_id)
        .bind(friend_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut targets = Vec::new();
        for row in rows {
            let share_id: String = row.get("share_id");
            let machine: Option<String> = row.get("machine_id");
            let state: String = row.get("state");
            if state == "requested" {
                let changed = sqlx::query(
                    "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
                     WHERE share_id = ?2 AND state = 'requested'",
                )
                .bind(now_secs())
                .bind(&share_id)
                .execute(&mut *tx)
                .await?;
                if changed.rows_affected() == 0 {
                    continue;
                }
                cancel_pending_uses_in(&mut tx, &share_id).await?;
                continue;
            }
            let changed = sqlx::query(
                "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
                 WHERE share_id = ?2 AND state IN ('pending','active')",
            )
            .bind(now_secs())
            .bind(&share_id)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                continue;
            }
            // 还没同步成功就撤销的共享同样要退回邀请名额。
            cancel_pending_uses_in(&mut tx, &share_id).await?;
            if let Some(machine_id) = machine {
                targets.push(ShareTarget {
                    friend_user_id: friend_id,
                    machine_id,
                    share_id,
                });
            }
        }
        tx.commit().await?;
        Ok(targets)
    }

    /// 房间密钥轮换后，需要重新下发配置的共享设备。
    ///
    /// 只包含 `connect` 共享：只读共享没有 managed-config，不参与下发。
    pub async fn network_share_targets(&self, network_id: &str) -> Result<Vec<ShareTarget>> {
        let rows = sqlx::query(
            "SELECT share_id, friend_user_id, machine_id FROM bintier_room_shares \
             WHERE network_id = ?1 AND state IN ('pending','active') \
               AND access = 'connect' AND machine_id IS NOT NULL",
        )
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| ShareTarget {
                friend_user_id: row.get("friend_user_id"),
                machine_id: row.get("machine_id"),
                share_id: row.get("share_id"),
            })
            .collect())
    }

    /// 房间被删除时撤销它的全部共享，返回需要同步的设备。
    pub async fn revoke_network(&self, network_id: &str) -> Result<Vec<ShareTarget>> {
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let rows = sqlx::query(
            "SELECT share_id, friend_user_id, machine_id, state FROM bintier_room_shares \
             WHERE network_id = ?1 AND state IN ('requested','pending','active')",
        )
        .bind(network_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut targets = Vec::new();
        for row in rows {
            let share_id: String = row.get("share_id");
            let state: String = row.get("state");
            let changed = sqlx::query(
                "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
                 WHERE share_id = ?2 AND state IN ('requested','pending','active')",
            )
            .bind(now_secs())
            .bind(&share_id)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                continue;
            }
            // 待审批/待下发占用的名额各自退回一次。
            cancel_pending_uses_in(&mut tx, &share_id).await?;
            if state == "requested" {
                continue;
            }
            if let Some(machine_id) = row.get::<Option<String>, _>("machine_id") {
                targets.push(ShareTarget {
                    friend_user_id: row.get("friend_user_id"),
                    machine_id,
                    share_id,
                });
            }
        }
        tx.commit().await?;
        Ok(targets)
    }

    /// 本人全部服务快捷入口。房间名来自本人名下的 `networks`；
    /// 房间已删除时 `room_name` 为空，书签本身保留。
    pub async fn list_services(&self, user_id: i64) -> Result<Vec<ServiceRow>> {
        let rows = sqlx::query(
            "SELECT s.id, s.network_id, s.name, s.kind, s.host, s.port, s.username, \
                    s.note, s.created_at, s.updated_at, n.display_name AS room_name \
             FROM bintier_services s \
             LEFT JOIN networks n ON n.user_id = s.user_id AND n.id = s.network_id \
             WHERE s.user_id = ?1 \
             ORDER BY s.updated_at DESC, s.id",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(service_from_row).collect())
    }

    async fn service_row(&self, user_id: i64, service_id: &str) -> Result<ServiceRow> {
        let row = sqlx::query(
            "SELECT s.id, s.network_id, s.name, s.kind, s.host, s.port, s.username, \
                    s.note, s.created_at, s.updated_at, n.display_name AS room_name \
             FROM bintier_services s \
             LEFT JOIN networks n ON n.user_id = s.user_id AND n.id = s.network_id \
             WHERE s.user_id = ?1 AND s.id = ?2",
        )
        .bind(user_id)
        .bind(service_id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref()
            .map(service_from_row)
            .ok_or_else(|| SocialError::app("service_not_found", "服务不存在"))
    }

    pub async fn create_service(&self, user_id: i64, input: &ServiceInput) -> Result<ServiceRow> {
        let id = Uuid::new_v4().to_string();
        let now = now_secs();
        sqlx::query(
            "INSERT INTO bintier_services \
             (id, user_id, network_id, name, kind, host, port, username, note, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
        )
        .bind(&id)
        .bind(user_id)
        .bind(&input.network_id)
        .bind(&input.name)
        .bind(&input.kind)
        .bind(&input.host)
        .bind(i64::from(input.port))
        .bind(&input.username)
        .bind(&input.note)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.service_row(user_id, &id).await
    }

    pub async fn update_service(
        &self,
        user_id: i64,
        service_id: &str,
        input: &ServiceInput,
    ) -> Result<ServiceRow> {
        let affected = sqlx::query(
            "UPDATE bintier_services \
             SET network_id = ?3, name = ?4, kind = ?5, host = ?6, port = ?7, \
                 username = ?8, note = ?9, updated_at = ?10 \
             WHERE user_id = ?1 AND id = ?2",
        )
        .bind(user_id)
        .bind(service_id)
        .bind(&input.network_id)
        .bind(&input.name)
        .bind(&input.kind)
        .bind(&input.host)
        .bind(i64::from(input.port))
        .bind(&input.username)
        .bind(&input.note)
        .bind(now_secs())
        .execute(&self.pool)
        .await?
        .rows_affected();
        if affected == 0 {
            return Err(SocialError::app("service_not_found", "服务不存在"));
        }
        self.service_row(user_id, service_id).await
    }

    pub async fn delete_service(&self, user_id: i64, service_id: &str) -> Result<()> {
        let affected = sqlx::query("DELETE FROM bintier_services WHERE user_id = ?1 AND id = ?2")
            .bind(user_id)
            .bind(service_id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if affected == 0 {
            return Err(SocialError::app("service_not_found", "服务不存在"));
        }
        Ok(())
    }

/// 生成邀请码。明文只在返回值里出现一次，库里只存 SHA-256。
    pub async fn create_invite(
        &self,
        owner: i64,
        network_id: &str,
        expires_hours: i64,
        max_uses: i64,
        requires_approval: bool,
    ) -> Result<CreatedInvite> {
        self.room_row(owner, network_id).await?;
        let now = now_secs();
        let expires_at = now + expires_hours.max(1) * 3600;
        for _ in 0..4 {
            let normalized = Uuid::new_v4().simple().to_string()[..24].to_string();
            let invite_id = Uuid::new_v4().to_string();
            let hash = invite_hash(&normalized);
            let result = sqlx::query(
                "INSERT INTO bintier_room_invites \
                 (invite_id, owner_user_id, network_id, code_hash, max_uses, used_count, \
                  expires_at, requires_approval, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?8)",
            )
            .bind(&invite_id)
            .bind(owner)
            .bind(network_id)
            .bind(&hash)
            .bind(max_uses.max(1))
            .bind(expires_at)
            .bind(i64::from(requires_approval))
            .bind(now)
            .execute(&self.pool)
            .await;
            match result {
                Ok(_) => {
                    return Ok(CreatedInvite {
                        invite: InviteLite {
                            invite_id,
                            network_id: network_id.to_string(),
                            max_uses: max_uses.max(1),
                            used_count: 0,
                            expires_at,
                            revoked: false,
                            requires_approval,
                            created_at: now,
                        },
                        code: format_invite_code(&normalized),
                    });
                }
                Err(sqlx::Error::Database(e)) if e.is_unique_violation() => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(SocialError::app(
            "invite_code_failed",
            "邀请码生成失败，请重试",
        ))
    }

    pub async fn list_invites(&self, owner: i64, network_id: &str) -> Result<Vec<InviteLite>> {
        self.room_row(owner, network_id).await?;
        let rows = sqlx::query(
            "SELECT invite_id, network_id, max_uses, used_count, expires_at, revoked_at, \
                    requires_approval, created_at \
             FROM bintier_room_invites \
             WHERE owner_user_id = ?1 AND network_id = ?2 \
             ORDER BY created_at DESC, invite_id",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(invite_from_row).collect())
    }

    /// 邀请码使用记录。房主可见，只返回账号名、设备显示名、状态与时间，
/// 不含 machine_id、share_id、令牌或任何地址。
pub async fn invite_uses(
        &self,
        owner: i64,
        network_id: &str,
        invite_id: &str,
    ) -> Result<Vec<Value>> {
        self.room_row(owner, network_id).await?;
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM bintier_room_invites \
             WHERE invite_id = ?1 AND owner_user_id = ?2 AND network_id = ?3",
        )
        .bind(invite_id)
        .bind(owner)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?;
        if exists.is_none() {
            return Err(SocialError::app("invite_not_found", "邀请码不存在"));
        }
        let rows = sqlx::query(
            "SELECT u.status, u.created_at, u.updated_at, s.state AS share_state, \
                    COALESCE(us.username, '未知账号') AS username, \
                    COALESCE(NULLIF(TRIM(d.alias), ''), NULLIF(TRIM(d.hostname), ''), \
                             '未知设备') AS device_name \
             FROM bintier_room_invite_uses u \
             LEFT JOIN bintier_room_shares s ON s.share_id = u.share_id \
             LEFT JOIN users us ON us.id = u.user_id \
             LEFT JOIN devices d ON d.user_id = u.user_id AND d.machine_id = u.machine_id \
             WHERE u.invite_id = ?1 \
             ORDER BY u.created_at DESC, u.machine_id",
        )
        .bind(invite_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                json!({
                    "username": row.get::<String, _>("username"),
                    "device_name": row.get::<String, _>("device_name"),
                    "status": row.get::<String, _>("status"),
                    "created_at": row.get::<i64, _>("created_at"),
                    "updated_at": row.get::<i64, _>("updated_at"),
                    "share_state": row.get::<Option<String>, _>("share_state"),
                })
            })
            .collect())
    }

    /// 吊销邀请码，并撤销由它创建、仍然有效的共享实例。
    pub async fn revoke_invite(
        &self,
        owner: i64,
        network_id: &str,
        invite_id: &str,
    ) -> Result<Vec<ShareTarget>> {
        self.room_row(owner, network_id).await?;
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM bintier_room_invites \
             WHERE invite_id = ?1 AND owner_user_id = ?2 AND network_id = ?3",
        )
        .bind(invite_id)
        .bind(owner)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?;
        if found.is_none() {
            return Err(SocialError::app("invite_not_found", "邀请码不存在"));
        }
        let now = now_secs();
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        sqlx::query(
            "UPDATE bintier_room_invites SET revoked_at = COALESCE(revoked_at, ?1), \
             updated_at = ?1 WHERE invite_id = ?2",
        )
        .bind(now)
        .bind(invite_id)
        .execute(&mut *tx)
        .await?;

        let rows = sqlx::query(
            "SELECT s.share_id, s.friend_user_id, s.machine_id, s.state \
             FROM bintier_room_invite_uses u \
             JOIN bintier_room_shares s ON s.share_id = u.share_id \
             WHERE u.invite_id = ?1 AND s.state IN ('requested','pending','active')",
        )
        .bind(invite_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut targets = Vec::new();
        for row in rows {
            let share_id: String = row.get("share_id");
            let friend_id: i64 = row.get("friend_user_id");
            let state: String = row.get("state");
            let changed = sqlx::query(
                "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
                 WHERE share_id = ?2 AND state IN ('requested','pending','active')",
            )
            .bind(now)
            .bind(&share_id)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                continue;
            }
            // 待审批/待下发占用的名额要退回；吊销的邀请码本身也随之失效。
            cancel_pending_uses_in(&mut tx, &share_id).await?;
            // 待审批的共享从没下发过配置，不需要同步删除。
            if state == "requested" {
                continue;
            }
            if let Some(machine_id) = row.get::<Option<String>, _>("machine_id") {
                targets.push(ShareTarget {
                    friend_user_id: friend_id,
                    machine_id,
                    share_id,
                });
            }
        }
        tx.commit().await?;
        Ok(targets)
    }

    /// 只为定位房间以获取房主等级限制；正式兑换仍会重新校验邀请码。
    pub async fn invite_target(&self, raw_code: &str) -> Result<(i64, String)> {
        let normalized = normalize_invite_code(raw_code)
            .ok_or_else(|| SocialError::app("invalid_invite_code", "邀请码格式不正确"))?;
        let hash = invite_hash(&normalized);
        let row = sqlx::query(
            "SELECT owner_user_id, network_id, expires_at, revoked_at \
             FROM bintier_room_invites WHERE code_hash = ?1",
        )
        .bind(&hash)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| SocialError::app("invite_not_found", "邀请码不存在或已失效"))?;
        if row.get::<Option<i64>, _>("revoked_at").is_some() {
            return Err(SocialError::app("invite_revoked", "邀请码已被吊销"));
        }
        if row.get::<i64, _>("expires_at") <= now_secs() {
            return Err(SocialError::app("invite_expired", "邀请码已过期"));
        }
        Ok((row.get("owner_user_id"), row.get("network_id")))
    }

    /// 兑换邀请码：给兑换者的指定设备创建共享，并返回需要同步的设备。
    ///
    /// 邀请码、网络密钥都不写进客户端响应；客户端只拿到房间视图。
    pub async fn redeem_invite(
        &self,
        guest: i64,
        machine_id: &str,
        raw_code: &str,
    ) -> Result<RedeemOutcome> {
        self.redeem_invite_limited(guest, machine_id, raw_code, None)
            .await
    }

    /// 按房主等级限制兑换；需房主确认的申请不占席位，批准时再校验。
    pub async fn redeem_invite_limited(
        &self,
        guest: i64,
        machine_id: &str,
        raw_code: &str,
        max_members: Option<i64>,
    ) -> Result<RedeemOutcome> {
        let redeem_guard =
            crate::sqlite_lock::acquire(&self.pool, "room-invite-redeem").await?;
        let normalized = normalize_invite_code(raw_code)
            .ok_or_else(|| SocialError::app("invalid_invite_code", "邀请码格式不正确"))?;
        let hash = invite_hash(&normalized);
        let row = sqlx::query(
            "SELECT invite_id, owner_user_id, network_id, max_uses, used_count, \
                    expires_at, revoked_at, requires_approval \
             FROM bintier_room_invites WHERE code_hash = ?1",
        )
        .bind(&hash)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| SocialError::app("invite_not_found", "邀请码不存在或已失效"))?;
        let invite_id: String = row.get("invite_id");
        let owner: i64 = row.get("owner_user_id");
        let network_id: String = row.get("network_id");
        let requires_approval = row.get::<i64, _>("requires_approval") != 0;
        let initial_state = if requires_approval { "requested" } else { "pending" };
        if row.get::<Option<i64>, _>("revoked_at").is_some() {
            return Err(SocialError::app("invite_revoked", "邀请码已被吊销"));
        }
        if row.get::<i64, _>("expires_at") <= now_secs() {
            return Err(SocialError::app("invite_expired", "邀请码已过期"));
        }
        if owner == guest {
            return Err(SocialError::app(
                "cannot_redeem_own_invite",
                "不能兑换自己房间的邀请码",
            ));
        }

        let registered: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM devices WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(guest)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?;
        if registered.is_none() {
            return Err(SocialError::app(
                "invite_device_not_registered",
                "本机尚未在中心注册，请先连接中心再兑换",
            ));
        }
        let has_revision: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM managed_config_revisions WHERE user_id = ?1 AND device_id = ?2",
        )
        .bind(guest)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?;
        if has_revision.is_none() {
            return Err(SocialError::app(
                "invite_device_not_connected",
                "本机尚未连接过中心，请先连接一次后再兑换",
            ));
        }

        // 已经兑换过的设备：申请/共享还生效就直接复用；被拒或撤回后重新申请
    // 要再占一次名额（上次的名额已经退还）。
    let existing: Option<(i64, String)> = sqlx::query_as(
        "SELECT user_id, COALESCE(share_id, '') FROM bintier_room_invite_uses \
         WHERE invite_id = ?1 AND machine_id = ?2",
    )
    .bind(&invite_id)
    .bind(machine_id)
    .fetch_optional(&self.pool)
    .await?;
    if let Some((use_user, share_id)) = existing {
        if use_user != guest {
            return Err(SocialError::app(
                "invite_device_claimed",
                "这台设备已用该邀请码由其他账号兑换，请换一台设备或让房主重新邀请",
            ));
        }
        let live_state: Option<String> = sqlx::query_scalar(
            "SELECT state FROM bintier_room_shares WHERE share_id = ?1 \
             AND state IN ('requested','pending','active')",
        )
        .bind(&share_id)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(state) = live_state {
            return Ok(redeem_outcome(
                &network_id,
                owner,
                guest,
                machine_id,
                share_id,
                &state,
            ));
        }
        self.ensure_new_member_capacity(
            owner,
            &network_id,
            max_members,
            initial_state == "requested",
        )
        .await?;
        redeem_guard.verify().await?;
        // 上一次的共享已经结束（被拒/撤回/退出），重新申请要重新占一个名额。
        self.consume_invite_slot(&invite_id).await?;
        let fresh = match self
            .create_share_to_machine(owner, &network_id, guest, machine_id, initial_state)
            .await
        {
            Ok(id) => id,
            Err(e) => {
                self.refund_invite_slot(&invite_id).await;
                return Err(e);
            }
        };
        let state = self.share_state(&fresh).await?;
        let updated = sqlx::query(
            "UPDATE bintier_room_invite_uses SET share_id = ?1, status = ?2, updated_at = ?5 \
             WHERE invite_id = ?3 AND machine_id = ?4",
        )
        .bind(&fresh)
        .bind(use_status_for(&state))
        .bind(&invite_id)
        .bind(machine_id)
        .bind(now_secs())
        .execute(&self.pool)
        .await;
        if let Err(e) = updated {
            // 名额已经占用但使用记录没写成功，退回去避免永久丢失。
            self.refund_invite_slot(&invite_id).await;
            return Err(e.into());
        }
        return Ok(redeem_outcome(
            &network_id,
            owner,
            guest,
            machine_id,
            fresh,
            &state,
        ));
    }

    self
        .ensure_new_member_capacity(
            owner,
            &network_id,
            max_members,
            initial_state == "requested",
        )
        .await?;

        redeem_guard.verify().await?;
        // 原子占用一次名额，避免并发兑换超发。
        self.consume_invite_slot(&invite_id).await?;

        let share = self
            .create_share_to_machine(owner, &network_id, guest, machine_id, initial_state)
            .await;
        let share_id = match share {
            Ok(id) => id,
            Err(e) => {
                self.refund_invite_slot(&invite_id).await;
                return Err(e);
            }
        };
        let state = self.share_state(&share_id).await?;
        let now = now_secs();
        let recorded = sqlx::query(
            "INSERT INTO bintier_room_invite_uses \
             (invite_id, user_id, machine_id, share_id, status, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
             ON CONFLICT(invite_id, machine_id) DO UPDATE SET \
               user_id = excluded.user_id, share_id = excluded.share_id, \
               status = excluded.status, created_at = excluded.created_at, \
               updated_at = excluded.updated_at",
        )
        .bind(&invite_id)
        .bind(guest)
        .bind(machine_id)
        .bind(&share_id)
        .bind(use_status_for(&state))
        .bind(now)
        .execute(&self.pool)
        .await;
        if let Err(e) = recorded {
            self.refund_invite_slot(&invite_id).await;
            return Err(e.into());
        }

        Ok(redeem_outcome(
            &network_id,
            owner,
            guest,
            machine_id,
            share_id,
            &state,
        ))
    }

    /// 原子占用一次邀请名额；被拒 / 撤回后重新申请也走这里。
    async fn consume_invite_slot(&self, invite_id: &str) -> Result<()> {
        let consumed = sqlx::query(
            "UPDATE bintier_room_invites SET used_count = used_count + 1, updated_at = ?1 \
             WHERE invite_id = ?2 AND revoked_at IS NULL AND expires_at > ?1 \
               AND used_count < max_uses",
        )
        .bind(now_secs())
        .bind(invite_id)
        .execute(&self.pool)
        .await?;
        if consumed.rows_affected() == 0 {
            return Err(SocialError::app("invite_exhausted", "邀请码已被用完或已失效"));
        }
        Ok(())
    }

    /// 退还一次邀请名额。只在申请被拒 / 被撤回时调用，且由状态更新保证只退一次。
    async fn refund_invite_slot(&self, invite_id: &str) {
        let _ = sqlx::query(
            "UPDATE bintier_room_invites SET used_count = MAX(used_count - 1, 0), \
             updated_at = ?1 WHERE invite_id = ?2",
        )
        .bind(now_secs())
        .bind(invite_id)
        .execute(&self.pool)
        .await;
    }

    async fn share_state(&self, share_id: &str) -> Result<String> {
        Ok(sqlx::query_scalar(
            "SELECT state FROM bintier_room_shares WHERE share_id = ?1",
        )
        .bind(share_id)
        .fetch_one(&self.pool)
        .await?)
    }

    async fn create_share_to_machine(
        &self,
        owner: i64,
        network_id: &str,
        friend_id: i64,
        machine_id: &str,
        initial_state: &str,
    ) -> Result<String> {
        if let Some((share_id, access)) = sqlx::query_as::<_, (String, String)>(
            "SELECT share_id, access FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 AND friend_user_id = ?3 \
               AND machine_id = ?4 AND state IN ('requested','pending','active')",
        )
        .bind(owner)
        .bind(network_id)
        .bind(friend_id)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?
        {
            if access == "view" {
                // 房主之前给的是只读共享：兑换邀请码表示要真正加入，升级为可加入。
                let room = self.room_row(owner, network_id).await?;
                let mut used = self.used_addresses(owner, network_id).await?;
                let ip = room
                    .virtual_cidr
                    .as_deref()
                    .and_then(|cidr| allocate_ip(cidr, &mut used));
                let changed = sqlx::query(
                    "UPDATE bintier_room_shares SET access = 'connect', allocated_ipv4 = ?1, \
                     state = ?2, updated_at = ?3 \
                     WHERE share_id = ?4 AND state IN ('requested','pending','active')",
                )
                .bind(&ip)
                .bind(initial_state)
                .bind(now_secs())
                .bind(&share_id)
                .execute(&self.pool)
                .await?;
                if changed.rows_affected() == 0 {
                    return Err(SocialError::app("share_not_found", "共享已被撤销，请重新兑换"));
                }
            }
            return Ok(share_id);
        }
        let room = self.room_row(owner, network_id).await?;
        let mut used = self.used_addresses(owner, network_id).await?;
        let ip = room
            .virtual_cidr
            .as_deref()
            .and_then(|cidr| allocate_ip(cidr, &mut used));
        let share_id = Uuid::new_v4().to_string();
        let now = now_secs();
        sqlx::query(
            "INSERT INTO bintier_room_shares \
             (share_id, owner_user_id, network_id, friend_user_id, machine_id, \
              allocated_ipv4, state, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        )
        .bind(&share_id)
        .bind(owner)
        .bind(network_id)
        .bind(friend_id)
        .bind(machine_id)
        .bind(&ip)
        .bind(initial_state)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(share_id)
    }

    pub async fn leave_shared(
        &self,
        friend_id: i64,
        network_id: &str,
        machine_id: &str,
    ) -> Result<Option<Vec<ShareTarget>>> {
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let rows = sqlx::query(
            "SELECT share_id, machine_id, state, owner_user_id, network_id \
             FROM bintier_room_shares \
             WHERE friend_user_id = ?1 AND network_id = ?2 AND machine_id = ?3 \
               AND state IN ('requested','pending','active')",
        )
        .bind(friend_id)
        .bind(network_id)
        .bind(machine_id)
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            tx.rollback().await?;
            return Ok(None);
        }
        let mut targets = Vec::new();
        for row in rows {
            let share_id: String = row.get("share_id");
            let machine: Option<String> = row.get("machine_id");
            let state: String = row.get("state");
            let owner_user_id: i64 = row.get("owner_user_id");
            let row_network_id: String = row.get("network_id");
            sqlx::query(
                "DELETE FROM bintier_room_member_notes \
                 WHERE owner_user_id = ?1 AND network_id = ?2 AND member_key = ?3",
            )
            .bind(owner_user_id)
            .bind(&row_network_id)
            .bind(format!("share:{share_id}"))
            .execute(&mut *tx)
            .await?;
            if state == "requested" {
                // 撤回一条还没被批准的申请：不产生配置同步，名额退回去。
                // 状态守卫命中 0 行说明房主刚通过或已撤销，撤回方不能抢做决定。
                let changed = sqlx::query(
                    "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
                     WHERE share_id = ?2 AND state = 'requested'",
                )
                .bind(now_secs())
                .bind(&share_id)
                .execute(&mut *tx)
                .await?;
                if changed.rows_affected() == 0 {
                    continue;
                }
                cancel_pending_uses_in(&mut tx, &share_id).await?;
                continue;
            }
            let changed = sqlx::query(
                "UPDATE bintier_room_shares SET state = 'left', updated_at = ?1 \
                 WHERE share_id = ?2 AND state IN ('pending','active')",
            )
            .bind(now_secs())
            .bind(&share_id)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                continue;
            }
            if let Some(machine_id) = machine {
                targets.push(ShareTarget {
                    friend_user_id: friend_id,
                    machine_id,
                    share_id,
                });
            }
        }
        tx.commit().await?;
        Ok(Some(targets))
    }

    /// 设备被移除/封禁前，清掉它在所有房间的共享关系。
    /// 返回需要同步 tombstone 的目标（同一台设备，去重后只同步一次）。
    pub async fn leave_device_shares(
        &self,
        friend_id: i64,
        machine_id: &str,
    ) -> Result<Vec<ShareTarget>> {
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let rows = sqlx::query(
            "SELECT share_id, state, owner_user_id, network_id FROM bintier_room_shares \
             WHERE friend_user_id = ?1 AND machine_id = ?2 \
               AND state IN ('requested','pending','active')",
        )
        .bind(friend_id)
        .bind(machine_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut targets = Vec::new();
        for row in rows {
            let share_id: String = row.get("share_id");
            let state: String = row.get("state");
            let owner_user_id: i64 = row.get("owner_user_id");
            let row_network_id: String = row.get("network_id");
            sqlx::query(
                "DELETE FROM bintier_room_member_notes \
                 WHERE owner_user_id = ?1 AND network_id = ?2 AND member_key = ?3",
            )
            .bind(owner_user_id)
            .bind(&row_network_id)
            .bind(format!("share:{share_id}"))
            .execute(&mut *tx)
            .await?;
            if state == "requested" {
                let changed = sqlx::query(
                    "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
                     WHERE share_id = ?2 AND state = 'requested'",
                )
                .bind(now_secs())
                .bind(&share_id)
                .execute(&mut *tx)
                .await?;
                if changed.rows_affected() > 0 {
                    cancel_pending_uses_in(&mut tx, &share_id).await?;
                }
                continue;
            }
            let changed = sqlx::query(
                "UPDATE bintier_room_shares SET state = 'left', updated_at = ?1 \
                 WHERE share_id = ?2 AND state IN ('pending','active')",
            )
            .bind(now_secs())
            .bind(&share_id)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                continue;
            }
            targets.push(ShareTarget {
                friend_user_id: friend_id,
                machine_id: machine_id.to_string(),
                share_id,
            });
        }
        tx.commit().await?;
        Ok(targets)
    }

    /// 房主通过加入申请：requested → pending，并返回需要下发配置的设备。
    /// 已经通过但下发失败的记录可以重复调用，只重试同步。
    pub async fn approve_request(
        &self,
        owner: i64,
        network_id: &str,
        share_id: &str,
    ) -> Result<Vec<ShareTarget>> {
        self.approve_request_limited(owner, network_id, share_id, None)
            .await
    }

    /// 批准加入申请时按房主当前等级重新检查席位；满员时保留待确认申请。
    pub async fn approve_request_limited(
        &self,
        owner: i64,
        network_id: &str,
        share_id: &str,
        max_members: Option<i64>,
    ) -> Result<Vec<ShareTarget>> {
        self.room_row(owner, network_id).await?;
        // 审批与撤回可能并发：状态迁移、使用记录和名额必须在同一个事务里。
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let row: Option<(i64, Option<String>, String)> = sqlx::query_as(
            "SELECT friend_user_id, machine_id, state FROM bintier_room_shares \
             WHERE share_id = ?1 AND owner_user_id = ?2 AND network_id = ?3",
        )
        .bind(share_id)
        .bind(owner)
        .bind(network_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((friend_id, machine, state)) = row else {
            tx.rollback().await?;
            return Err(SocialError::app("share_not_found", "加入申请不存在"));
        };
        if state != "requested" && state != "pending" {
            tx.rollback().await?;
            return Err(SocialError::app(
                "share_not_pending",
                "这条申请已经处理过了",
            ));
        }
        // 待确认申请不占席位；批准时才实际占用一个席位。已 pending 的重试不重复计数。
        if state == "requested" {
            if let Some(limit) = max_members {
                let official: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM network_members WHERE user_id = ?1 AND network_id = ?2",
                )
                .bind(owner)
                .bind(network_id)
                .fetch_one(&mut *tx)
                .await?;
                let shared: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM bintier_room_shares \
                     WHERE owner_user_id = ?1 AND network_id = ?2 \
                       AND access = 'connect' AND state IN ('pending','active')",
                )
                .bind(owner)
                .bind(network_id)
                .fetch_one(&mut *tx)
                .await?;
                if official + shared + 1 > limit {
                    tx.rollback().await?;
                    return Err(SocialError::app(
                        "room_member_limit",
                        format!(
                            "该房间最多可容纳 {limit} 名成员（含房主设备），当前已有 {} 名",
                            official + shared
                        ),
                    ));
                }
            }
        }
        if state == "requested" {
            let changed = sqlx::query(
                "UPDATE bintier_room_shares SET state = 'pending', updated_at = ?1 \
                 WHERE share_id = ?2 AND state = 'requested'",
            )
            .bind(now_secs())
            .bind(share_id)
            .execute(&mut *tx)
            .await?;
            if changed.rows_affected() == 0 {
                tx.rollback().await?;
                return Err(SocialError::app(
                    "share_not_pending",
                    "这条申请已经处理过了",
                ));
            }
        }
        let activated = sqlx::query(
            "UPDATE bintier_room_invite_uses SET status = 'active', updated_at = ?2 \
             WHERE share_id = ?1 AND status = 'pending'",
        )
        .bind(share_id)
        .bind(now_secs())
        .execute(&mut *tx)
        .await?;
        if state == "requested" && activated.rows_affected() == 0 {
            // 使用记录已经被撤回/吊销，不能把一条已取消的申请放进来。
            tx.rollback().await?;
            return Err(SocialError::app("invite_revoked", "邀请码已失效，申请已取消"));
        }
        let Some(machine) = machine else {
            tx.rollback().await?;
            return Err(SocialError::app("share_not_found", "申请缺少设备信息"));
        };
        tx.commit().await?;
        Ok(vec![ShareTarget {
            friend_user_id: friend_id,
            machine_id: machine,
            share_id: share_id.to_string(),
        }])
    }

    /// 房主拒绝加入申请：申请作废、名额退回，不产生任何配置同步。
    pub async fn reject_request(
        &self,
        owner: i64,
        network_id: &str,
        share_id: &str,
    ) -> Result<i64> {
        self.room_row(owner, network_id).await?;
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let friend_id: Option<i64> = sqlx::query_scalar(
            "SELECT friend_user_id FROM bintier_room_shares \
             WHERE share_id = ?1 AND owner_user_id = ?2 AND network_id = ?3 LIMIT 1",
        )
        .bind(share_id)
        .bind(owner)
        .bind(network_id)
        .fetch_optional(&mut *tx)
        .await?;
        let changed = sqlx::query(
            "UPDATE bintier_room_shares SET state = 'revoked', updated_at = ?1 \
             WHERE share_id = ?2 AND owner_user_id = ?3 AND network_id = ?4 \
               AND state = 'requested'",
        )
        .bind(now_secs())
        .bind(share_id)
        .bind(owner)
        .bind(network_id)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 0 {
            tx.rollback().await?;
            return Err(SocialError::app(
                "share_not_pending",
                "这条申请已经处理过了",
            ));
        }
        // 同一个设备可能用不同邀请码指向同一条共享；每条待审批使用记录都要退名额。
        let invite_ids: Vec<String> = sqlx::query_scalar(
            "SELECT invite_id FROM bintier_room_invite_uses \
             WHERE share_id = ?1 AND status = 'pending'",
        )
        .bind(share_id)
        .fetch_all(&mut *tx)
        .await?;
        if !invite_ids.is_empty() {
            sqlx::query(
                "UPDATE bintier_room_invite_uses SET status = 'rejected', updated_at = ?2 \
                 WHERE share_id = ?1 AND status = 'pending'",
            )
            .bind(share_id)
            .bind(now_secs())
            .execute(&mut *tx)
            .await?;
            for invite_id in invite_ids {
                sqlx::query(
                    "UPDATE bintier_room_invites SET used_count = MAX(used_count - 1, 0), \
                     updated_at = ?1 WHERE invite_id = ?2",
                )
                .bind(now_secs())
                .bind(&invite_id)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(friend_id.unwrap_or(0))
    }

    /// 好友设备上这个房间的共享状态与访问级别。
    pub async fn shared_room_state(
        &self,
        friend_id: i64,
        network_id: &str,
        machine_id: &str,
    ) -> Result<Option<(String, String)>> {
        Ok(sqlx::query_as(
            "SELECT state, access FROM bintier_room_shares \
             WHERE friend_user_id = ?1 AND network_id = ?2 AND machine_id = ?3 \
               AND state IN ('requested','pending','active') LIMIT 1",
        )
        .bind(friend_id)
        .bind(network_id)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    async fn used_addresses(&self, owner: i64, network_id: &str) -> Result<HashSet<u32>> {
        let mut used = HashSet::new();
        let rows = sqlx::query(
            "SELECT virtual_ipv4, allocated_ipv4 FROM network_members \
             WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            for key in ["virtual_ipv4", "allocated_ipv4"] {
                if let Some(ip) = row.get::<Option<String>, _>(key) {
                    if let Some(v) = parse_ipv4(&ip) {
                        used.insert(v);
                    }
                }
            }
        }
        let rows = sqlx::query(
            "SELECT allocated_ipv4 FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 \
               AND state IN ('requested','pending','active')",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            if let Some(ip) = row.get::<Option<String>, _>("allocated_ipv4") {
                if let Some(v) = parse_ipv4(&ip) {
                    used.insert(v);
                }
            }
        }
        Ok(used)
    }

    /// 房间内成员备注（房主私有元数据，仅存控制面）。
    pub async fn room_member_notes(
        &self,
        owner: i64,
        network_id: &str,
    ) -> Result<HashMap<String, String>> {
        let rows = sqlx::query(
            "SELECT member_key, note FROM bintier_room_member_notes \
             WHERE owner_user_id = ?1 AND network_id = ?2",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r.get::<String, _>("member_key"),
                    r.get::<String, _>("note"),
                )
            })
            .collect())
    }

    pub async fn set_room_member_note(
        &self,
        owner: i64,
        network_id: &str,
        member_key: &str,
        note: Option<&str>,
        updated_by: i64,
    ) -> Result<()> {
        match note.map(str::trim).filter(|value| !value.is_empty()) {
            Some(note) => {
                sqlx::query(
                    "INSERT INTO bintier_room_member_notes \
                     (owner_user_id, network_id, member_key, note, updated_by, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                     ON CONFLICT(owner_user_id, network_id, member_key) DO UPDATE SET \
                     note = excluded.note, updated_by = excluded.updated_by, \
                     updated_at = excluded.updated_at",
                )
                .bind(owner)
                .bind(network_id)
                .bind(member_key)
                .bind(note)
                .bind(updated_by)
                .bind(now_secs())
                .execute(&self.pool)
                .await?;
            }
            None => {
                self.delete_room_member_note(owner, network_id, member_key)
                    .await?
            }
        }
        Ok(())
    }

    pub async fn delete_room_member_note(
        &self,
        owner: i64,
        network_id: &str,
        member_key: &str,
    ) -> Result<()> {
        sqlx::query(
            "DELETE FROM bintier_room_member_notes \
             WHERE owner_user_id = ?1 AND network_id = ?2 AND member_key = ?3",
        )
        .bind(owner)
        .bind(network_id)
        .bind(member_key)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_room_member_notes(&self, owner: i64, network_id: &str) -> Result<()> {
        sqlx::query(
            "DELETE FROM bintier_room_member_notes \
             WHERE owner_user_id = ?1 AND network_id = ?2",
        )
        .bind(owner)
        .bind(network_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 房间已占用的虚拟地址（官方成员固定/分配地址 + 共享成员地址）。
    /// `exclude_device_id` / `exclude_share_id` 用于编辑单个成员时排除自身。
    pub async fn room_in_use_addresses(
        &self,
        owner: i64,
        network_id: &str,
        exclude_device_id: Option<&str>,
        exclude_share_id: Option<&str>,
    ) -> Result<Vec<String>> {
        let mut addresses = Vec::new();
        let rows = sqlx::query(
            "SELECT virtual_ipv4, allocated_ipv4 FROM network_members \
             WHERE user_id = ?1 AND network_id = ?2 \
               AND (?3 IS NULL OR lower(device_id) <> lower(?3))",
        )
        .bind(owner)
        .bind(network_id)
        .bind(exclude_device_id)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            for key in ["virtual_ipv4", "allocated_ipv4"] {
                if let Some(ip) = row.get::<Option<String>, _>(key) {
                    if !ip.trim().is_empty() {
                        addresses.push(ip);
                    }
                }
            }
        }
        let rows = sqlx::query(
            "SELECT allocated_ipv4 FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 \
               AND state IN ('requested','pending','active') \
               AND allocated_ipv4 IS NOT NULL \
               AND (?3 IS NULL OR lower(share_id) <> lower(?3))",
        )
        .bind(owner)
        .bind(network_id)
        .bind(exclude_share_id)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            if let Some(ip) = row.get::<Option<String>, _>("allocated_ipv4") {
                if !ip.trim().is_empty() {
                    addresses.push(ip);
                }
            }
        }
        Ok(addresses)
    }

    pub async fn share_member(
        &self,
        owner: i64,
        network_id: &str,
        share_id: &str,
    ) -> Result<Option<ShareMember>> {
        let row = sqlx::query(
            "SELECT friend_user_id, machine_id, state, access, allocated_ipv4, ip_fixed \
             FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 AND share_id = ?3",
        )
        .bind(owner)
        .bind(network_id)
        .bind(share_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| ShareMember {
            friend_user_id: r.get("friend_user_id"),
            machine_id: r.get("machine_id"),
            state: r.get("state"),
            access: r.get("access"),
            allocated_ipv4: r.get("allocated_ipv4"),
            ip_fixed: r.get::<i64, _>("ip_fixed") != 0,
        }))
    }

    async fn used_addresses_in(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        owner: i64,
        network_id: &str,
        exclude_share_id: &str,
    ) -> Result<HashSet<u32>> {
        let mut used = HashSet::new();
        let rows = sqlx::query(
            "SELECT virtual_ipv4, allocated_ipv4 FROM network_members \
             WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_all(&mut **tx)
        .await?;
        for row in rows {
            for key in ["virtual_ipv4", "allocated_ipv4"] {
                if let Some(ip) = row.get::<Option<String>, _>(key) {
                    if let Some(v) = parse_ipv4(&ip) {
                        used.insert(v);
                    }
                }
            }
        }
        let rows = sqlx::query(
            "SELECT allocated_ipv4 FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 \
               AND state IN ('requested','pending','active') \
               AND (?3 IS NULL OR share_id <> ?3)",
        )
        .bind(owner)
        .bind(network_id)
        .bind(exclude_share_id)
        .fetch_all(&mut **tx)
        .await?;
        for row in rows {
            if let Some(ip) = row.get::<Option<String>, _>("allocated_ipv4") {
                if let Some(v) = parse_ipv4(&ip) {
                    used.insert(v);
                }
            }
        }
        Ok(used)
    }

    /// 更新共享成员的虚拟地址；`fixed = None` 时在房间网段内重新自动分配。
    pub async fn set_share_address(
        &self,
        owner: i64,
        network_id: &str,
        share_id: &str,
        fixed: Option<&str>,
    ) -> Result<ShareMember> {
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let row = sqlx::query(
            "SELECT s.friend_user_id, s.machine_id, s.state, s.access, s.allocated_ipv4, \
                    s.ip_fixed, \
                    n.virtual_cidr \
             FROM bintier_room_shares s \
             JOIN networks n ON n.user_id = s.owner_user_id AND n.id = s.network_id \
             WHERE s.owner_user_id = ?1 AND s.network_id = ?2 AND s.share_id = ?3",
        )
        .bind(owner)
        .bind(network_id)
        .bind(share_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| SocialError::app("member_not_found", "房间成员不存在"))?;
        let state: String = row.get("state");
        let access: String = row.get("access");
        if state != "pending" && state != "active" {
            return Err(SocialError::app("member_not_found", "房间成员不存在"));
        }
        if access != "connect" {
            return Err(SocialError::app(
                "read_only_share",
                "只读共享不参与地址分配",
            ));
        }
        let friend_user_id: i64 = row.get("friend_user_id");
        let machine_id: Option<String> = row.get("machine_id");
        let next_fixed = fixed.is_some();
        let chosen = match fixed {
            Some(ip) => ip.to_string(),
            None => {
                let cidr: Option<String> = row.get("virtual_cidr");
                let Some(cidr) = cidr.filter(|value| !value.trim().is_empty()) else {
                    return Err(SocialError::app(
                        "no_room_cidr",
                        "房间未配置可用网段，无法分配地址",
                    ));
                };
                let mut used = self
                    .used_addresses_in(&mut tx, owner, network_id, share_id)
                    .await?;
                let Some(ip) = allocate_ip(&cidr, &mut used) else {
                    return Err(SocialError::app(
                        "no_address_available",
                        "房间网段内的可用地址已用完",
                    ));
                };
                ip
            }
        };
        sqlx::query(
            "UPDATE bintier_room_shares \
             SET allocated_ipv4 = ?1, ip_fixed = ?2, last_error = NULL, updated_at = ?3 \
             WHERE owner_user_id = ?4 AND network_id = ?5 AND share_id = ?6",
        )
        .bind(&chosen)
        .bind(if next_fixed { 1 } else { 0 })
        .bind(now_secs())
        .bind(owner)
        .bind(network_id)
        .bind(share_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ShareMember {
            friend_user_id,
            machine_id,
            state,
            access,
            allocated_ipv4: Some(chosen),
            ip_fixed: next_fixed,
        })
    }

    pub async fn sync(&self, web: &WebClient, targets: &[ShareTarget]) -> Vec<String> {
        let mut errors = Vec::new();
        let mut done = HashSet::new();
        for target in targets {
            let key = (target.friend_user_id, target.machine_id.clone());
            if !done.insert(key) {
                continue;
            }
            if let Err(e) = self
                .sync_machine(web, target.friend_user_id, &target.machine_id)
                .await
            {
                // 日志只留安全摘要：上游响应体可能包含地址或网络密钥。
                errors.push(match e {
                    SocialError::Web(w) => w.safe_summary(),
                    SocialError::App { message, .. } => message,
                    SocialError::Db(_) => "database_error".to_string(),
                });
            }
        }
        errors
    }

    /// 房主重试同步：收集房间内所有还没下发成功的共享目标。
    pub async fn pending_sync_targets(
        &self,
        owner: i64,
        network_id: &str,
    ) -> Result<Vec<ShareTarget>> {
        self.room_row(owner, network_id).await?;
        let rows = sqlx::query(
            "SELECT friend_user_id, machine_id, share_id FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 AND state = 'pending' \
               AND machine_id IS NOT NULL \
             ORDER BY created_at, share_id",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| ShareTarget {
                friend_user_id: r.get("friend_user_id"),
                machine_id: r.get("machine_id"),
                share_id: r.get("share_id"),
            })
            .collect())
    }

    async fn revision(&self, user_id: i64, machine_id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT config_revision FROM managed_config_revisions \
             WHERE user_id = ?1 AND device_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn has_config_revision(&self, user_id: i64, machine_id: &str) -> Result<bool> {
        Ok(self.revision(user_id, machine_id).await?.is_some())
    }

    /// 按当前库状态计算一次同步内容。409 重试时必须重新计算，
    /// 否则会把重试期间已被撤销的共享重新写回对方设备。
    async fn sync_payload(
        &self,
        friend_id: i64,
        machine_id: &str,
        hostname: &str,
    ) -> Result<(Vec<Value>, Vec<String>, Vec<String>, Vec<String>)> {
        let rows = sqlx::query(
            "SELECT s.share_id, s.owner_user_id, s.network_id, s.allocated_ipv4, s.access \
             FROM bintier_room_shares s \
             WHERE s.friend_user_id = ?1 AND s.machine_id = ?2 \
               AND s.state IN ('pending','active')",
        )
        .bind(friend_id)
        .bind(machine_id)
        .fetch_all(&self.pool)
        .await?;
        let mut upserts = Vec::with_capacity(rows.len());
        let mut live_ids = Vec::with_capacity(rows.len());
        let mut view_ids: Vec<String> = Vec::new();
        for row in rows {
            let share_id: String = row.get("share_id");
            let access: String = row.get("access");
            if access == "view" {
                // 只读共享不下发配置。如果对方设备上还留着升级前的实例，
                // 用 delete_instance_ids 清掉；共享行本身保留。
                view_ids.push(share_id);
                continue;
            }
            let owner: i64 = row.get("owner_user_id");
            let network_id: String = row.get("network_id");
            let allocated: Option<String> = row.get("allocated_ipv4");
            let room = self.room_row(owner, &network_id).await?;
            let config = network_config(&room, allocated.as_deref(), hostname)?;
            upserts.push(json!({
                "instance_id": share_id,
                "network_config": config,
            }));
            live_ids.push(share_id);
        }
        let tombstones: Vec<String> = sqlx::query_scalar(
            "SELECT share_id FROM bintier_room_shares \
             WHERE friend_user_id = ?1 AND machine_id = ?2 \
               AND state IN ('revoked','left')",
        )
        .bind(friend_id)
        .bind(machine_id)
        .fetch_all(&self.pool)
        .await?;
        Ok((upserts, live_ids, view_ids, tombstones))
    }

    async fn sync_machine(
        &self,
        web: &WebClient,
        friend_id: i64,
        machine_id: &str,
    ) -> Result<()> {
        let hostname = self.user_name(friend_id).await?;
        let mut current: Option<String> = None;
        let mut last_error = None;
        let mut last_live: Vec<String> = Vec::new();
        for _ in 0..4 {
            let (upserts, live_ids, view_ids, tombstones) =
                self.sync_payload(friend_id, machine_id, &hostname).await?;
            let mut delete_ids = view_ids.clone();
            delete_ids.extend(tombstones.iter().cloned());
            if upserts.is_empty() && delete_ids.is_empty() {
                return Ok(());
            }
            last_live = live_ids.clone();
            let expected = match &current {
                Some(value) => value.clone(),
                None => self
                    .revision(friend_id, machine_id)
                    .await?
                    .ok_or_else(|| {
                        SocialError::app(
                            "friend_not_connected",
                            "对方尚未连接过中心，请对方先连接一次",
                        )
                    })?,
            };
            let target = format!("share:{}", Uuid::new_v4());
            let payload = json!({
                "upserts": upserts,
                "delete_instance_ids": delete_ids,
                "config_revision": target,
                "expected_config_revision": expected,
            });
            match web
                .patch_managed_configs(friend_id, machine_id, &payload)
                .await
            {
                Ok(()) => {
                    let now = now_secs();
                    for id in live_ids.iter().chain(view_ids.iter()) {
                        sqlx::query(
                            "UPDATE bintier_room_shares \
                             SET state = 'active', last_error = NULL, updated_at = ?1 \
                             WHERE share_id = ?2 AND state IN ('pending','active')",
                        )
                        .bind(now)
                        .bind(id)
                        .execute(&self.pool)
                        .await?;
                    }
                    for id in &tombstones {
                        sqlx::query(
                            "DELETE FROM bintier_room_shares \
                             WHERE share_id = ?1 AND state IN ('revoked','left')",
                        )
                        .bind(id)
                        .execute(&self.pool)
                        .await?;
                    }
                    return Ok(());
                }
                Err(WebError::Status { status: 409, body }) => {
                    let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    if value.get("code").and_then(Value::as_str)
                        == Some("managed_config_revision_conflict")
                    {
                        if let Some(next) =
                            value.get("current_config_revision").and_then(Value::as_str)
                        {
                            current = Some(next.to_string());
                            continue;
                        }
                        if let Some(next) = self.revision(friend_id, machine_id).await? {
                            current = Some(next);
                            continue;
                        }
                    }
                    tracing::warn!("同步组网配置冲突（upstream_status_409）");
                    last_error = Some("组网配置同步失败，请稍后重试".to_string());
                    break;
                }
                Err(e) => {
                    tracing::warn!(error = %e.safe_summary(), "同步组网配置失败");
                    last_error = Some("组网配置同步失败，请稍后重试".to_string());
                    break;
                }
            }
        }
        let message = last_error.unwrap_or_else(|| "组网配置同步失败".to_string());
        let now = now_secs();
        for id in &last_live {
            sqlx::query(
                "UPDATE bintier_room_shares SET last_error = ?1, updated_at = ?2 \
                 WHERE share_id = ?3",
            )
            .bind(&message)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        }
        Err(SocialError::app("share_sync_failed", message))
    }

    /// 房间展示口径的成员总数与在线数：官方成员 + 已生效或待同步的 connect 共享。
    ///
    /// 待确认申请（requested）和只读共享（view）既不计成员数，也不计在线数。
    pub async fn room_member_counts(
        &self,
        owner_user_id: i64,
        network_id: &str,
        online: &HashSet<String>,
    ) -> Result<(i64, i64)> {
        let devices: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT device_id FROM network_members WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(owner_user_id)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        let mut total = 0i64;
        let mut online_count = 0i64;
        for device in devices {
            total += 1;
            if device
                .as_deref()
                .map(|m| online.contains(m))
                .unwrap_or(false)
            {
                online_count += 1;
            }
        }
        let share_machines: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT machine_id FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 \
               AND state IN ('pending','active') AND access = 'connect'",
        )
        .bind(owner_user_id)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        for machine in share_machines {
            total += 1;
            if machine
                .as_deref()
                .map(|m| online.contains(m))
                .unwrap_or(false)
            {
                online_count += 1;
            }
        }
        Ok((total, online_count))
    }

    /// 房间当前所有相关用户的 ID：房主之外还包含申请中、待同步与已连接的共享成员。
    ///
    /// 成员变化时用它把 `rooms` 事件广播给全部参与者，避免只有房主刷新、
    /// 其他在线成员的房间概览停留在旧人数。
    pub async fn room_participant_user_ids(
        &self,
        owner_user_id: i64,
        network_id: &str,
    ) -> Result<Vec<i64>> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT DISTINCT friend_user_id FROM bintier_room_shares \
             WHERE owner_user_id = ?1 AND network_id = ?2 \
               AND state IN ('requested','pending','active')",
        )
        .bind(owner_user_id)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(ids)
    }

    /// 设备被移除前，找出它作为共享成员参与的房间（房主, 房间）。
    pub async fn device_shared_room_owners(
        &self,
        friend_user_id: i64,
        machine_id: &str,
    ) -> Result<Vec<(i64, String)>> {
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT DISTINCT owner_user_id, network_id FROM bintier_room_shares \
             WHERE friend_user_id = ?1 AND machine_id = ?2 \
               AND state IN ('requested','pending','active')",
        )
        .bind(friend_user_id)
        .bind(machine_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// 某台设备上线状态变化时，找出展示口径包含它的房间（房主, 房间）。
    ///
    /// 官方成员按 `network_members.device_id` 匹配，共享成员按可连接的
    /// `pending`/`active` 共享匹配；只读共享与申请不参与在线人数。
    pub async fn rooms_watching_machine(
        &self,
        machine_id: &str,
    ) -> Result<Vec<(i64, String)>> {
        let mut rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT DISTINCT user_id, network_id FROM network_members \
             WHERE device_id = ?1",
        )
        .bind(machine_id)
        .fetch_all(&self.pool)
        .await?;
        let shared: Vec<(i64, String)> = sqlx::query_as(
            "SELECT DISTINCT owner_user_id, network_id FROM bintier_room_shares \
             WHERE machine_id = ?1 AND state IN ('pending','active') \
               AND access = 'connect'",
        )
        .bind(machine_id)
        .fetch_all(&self.pool)
        .await?;
        rows.extend(shared);
        rows.sort_unstable();
        rows.dedup();
        Ok(rows)
    }

    /// 用合并后的成员口径覆盖客户端房间视图中的计数；待确认/只读视图保持 0。
    pub async fn decorate_room_member_counts(
        &self,
        owner_user_id: i64,
        network_id: &str,
        room: &mut Value,
        online: &HashSet<String>,
        masked: bool,
    ) -> Result<()> {
        let (total, online_count) = if masked {
            (0, 0)
        } else {
            self.room_member_counts(owner_user_id, network_id, online)
                .await?
        };
        if let Some(obj) = room.as_object_mut() {
            obj.insert("member_count".into(), json!(total));
            obj.insert("online_member_count".into(), json!(online_count));
        }
        Ok(())
    }

    /// 给客户端房间列表补充好友共享信息，并追加好友共享给我的房间。
    pub async fn decorate_rooms(
        &self,
        user_id: i64,
        machine_id: &str,
        rooms: &mut Value,
        online: &HashSet<String>,
    ) -> Result<()> {
        if let Some(list) = rooms.get_mut("rooms").and_then(Value::as_array_mut) {
            for room in list.iter_mut() {
                let Some(network_id) = room.get("network_id").and_then(Value::as_str) else {
                    continue;
                };
                let network_id = network_id.to_string();
                let shares = sqlx::query(
                    "SELECT friend_user_id, machine_id, state, last_error \
                     FROM bintier_room_shares \
                     WHERE owner_user_id = ?1 AND network_id = ?2 \
                       AND state IN ('requested','pending','active')",
                )
                .bind(user_id)
                .bind(&network_id)
                .fetch_all(&self.pool)
                .await?;
                let (member_count, online_count) = self
                    .room_member_counts(user_id, &network_id, online)
                    .await?;
                let mut friends = HashSet::new();
                let mut online_friends = HashSet::new();
                let mut pending_requests = 0usize;
                let mut sync_failed = 0usize;
                for row in shares {
                    let state: String = row.get("state");
                    if state == "requested" {
                        pending_requests += 1;
                        continue;
                    }
                    // 只有下发失败才会留下 last_error；初次待下发不算失败。
                    if state == "pending"
                        && row.get::<Option<String>, _>("last_error").is_some()
                    {
                        sync_failed += 1;
                    }
                    let friend: i64 = row.get("friend_user_id");
                    friends.insert(friend);
                    if let Some(machine) = row.get::<Option<String>, _>("machine_id") {
                        if online.contains(&machine) {
                            online_friends.insert(friend);
                        }
                    }
                }
                if let Some(obj) = room.as_object_mut() {
                    obj.insert("member_count".into(), json!(member_count));
                    obj.insert("online_member_count".into(), json!(online_count));
                    obj.insert("friend_share_count".into(), json!(friends.len()));
                    obj.insert(
                        "friend_share_online_count".into(),
                        json!(online_friends.len()),
                    );
                    obj.insert("pending_request_count".into(), json!(pending_requests));
                    obj.insert("sync_failed_count".into(), json!(sync_failed));
                }
            }
        }

        if machine_id.is_empty() {
            return Ok(());
        }
        let shared = sqlx::query(
            "SELECT s.share_id, s.owner_user_id, s.network_id, s.state, s.access, s.allocated_ipv4, \
                    n.display_name, n.network_name, n.networking_method, n.virtual_cidr, \
                    u.username AS owner_username, \
                    EXISTS(SELECT 1 FROM bintier_room_invite_uses iu \
                           WHERE iu.share_id = s.share_id) AS invited \
             FROM bintier_room_shares s \
             JOIN networks n ON n.user_id = s.owner_user_id AND n.id = s.network_id \
             JOIN users u ON u.id = s.owner_user_id \
             WHERE s.friend_user_id = ?1 AND s.machine_id = ?2 \
               AND s.state IN ('requested','pending','active') \
             ORDER BY n.display_name",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_all(&self.pool)
        .await?;
        let mut shared_entries = Vec::with_capacity(shared.len());
        for row in shared {
            let state: String = row.get("state");
            let access: String = row.get("access");
            let view = access == "view";
            // 待审批与只读共享都不入网：不暴露网络标识、网段与分配地址。
            let masked = view || state == "requested";
            let owner_user_id: i64 = row.get("owner_user_id");
            let network_id: String = row.get("network_id");
            let mut entry = json!({
                "network_id": network_id.clone(),
                "display_name": row.get::<String, _>("display_name"),
                "network_name": if masked { String::new() } else { row.get::<String, _>("network_name") },
                "networking_method": if masked { String::new() } else { row.get::<String, _>("networking_method") },
                "virtual_cidr": if masked { Value::Null } else { json!(row.get::<Option<String>, _>("virtual_cidr")) },
                "virtual_ipv4": if masked { Value::Null } else { json!(row.get::<Option<String>, _>("allocated_ipv4")) },
                "member_count": 0,
                "online_member_count": 0,
                "joined": !view && state == "active",
                "shared": true,
                "is_owner": false,
                "invited": row.get::<i64, _>("invited") != 0,
                "owner_username": row.get::<String, _>("owner_username"),
                "share_state": state,
                "share_access": access,
                "friend_share_count": 0,
                "friend_share_online_count": 0,
            });
            self.decorate_room_member_counts(
                owner_user_id,
                &network_id,
                &mut entry,
                online,
                masked,
            )
            .await?;
            shared_entries.push(entry);
        }
        if let Some(list) = rooms.get_mut("rooms").and_then(Value::as_array_mut) {
            list.extend(shared_entries);
        }
        Ok(())
    }

    /// 每台设备通过好友共享 / 邀请加入的房间。
    pub async fn device_shared_rooms(
        &self,
        friend_id: i64,
    ) -> Result<HashMap<String, Vec<DeviceRoom>>> {
        let rows = sqlx::query(
            "SELECT s.machine_id, s.network_id, n.display_name, s.allocated_ipv4 \
             FROM bintier_room_shares s \
             JOIN networks n ON n.user_id = s.owner_user_id AND n.id = s.network_id \
             WHERE s.friend_user_id = ?1 AND s.machine_id IS NOT NULL \
               AND s.state IN ('pending','active') AND s.access = 'connect' \
             ORDER BY n.display_name, s.network_id",
        )
        .bind(friend_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out: HashMap<String, Vec<DeviceRoom>> = HashMap::new();
        for row in rows {
            out.entry(row.get::<String, _>("machine_id"))
                .or_default()
                .push(DeviceRoom {
                    network_id: row.get("network_id"),
                    display_name: row.get("display_name"),
                    virtual_ipv4: row.get::<Option<String>, _>("allocated_ipv4"),
                    kind: "shared".to_string(),
                });
        }
        Ok(out)
    }

    /// 房主视角：某个房间的好友共享成员（每台接收设备一条）。
///
/// 这些设备不在官方 `network_members` 里（跨用户共享走 managed-config），
/// 所以成员列表必须把它和官方成员合并展示。
pub async fn room_friend_shares(
    &self,
    owner: i64,
    network_id: &str,
    online: &HashSet<String>,
) -> Result<Vec<serde_json::Value>> {
    let rows = sqlx::query(
        "SELECT s.share_id, s.friend_user_id, s.machine_id, s.allocated_ipv4, s.ip_fixed, \
                s.state, s.access, u.username, d.hostname AS device_hostname, \
                d.device_os, d.easytier_version, d.last_seen_time, \
                s.last_error IS NOT NULL AS sync_failed, \
                EXISTS(SELECT 1 FROM bintier_room_invite_uses iu \
                       WHERE iu.share_id = s.share_id) AS invited \
         FROM bintier_room_shares s \
         JOIN users u ON u.id = s.friend_user_id \
         LEFT JOIN devices d \
           ON d.user_id = s.friend_user_id AND d.machine_id = s.machine_id \
         WHERE s.owner_user_id = ?1 AND s.network_id = ?2 \
           AND s.state IN ('requested','pending','active') \
         ORDER BY s.created_at, s.share_id",
    )
    .bind(owner)
    .bind(network_id)
    .fetch_all(&self.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| {
            let machine: Option<String> = r.get("machine_id");
            serde_json::json!({
                "share_id": r.get::<String, _>("share_id"),
                "friend_user_id": r.get::<i64, _>("friend_user_id"),
                "friend_username": r.get::<String, _>("username"),
                "hostname": r.get::<Option<String>, _>("device_hostname"),
                "device_os": r.get::<Option<String>, _>("device_os"),
                "version": r.get::<Option<String>, _>("easytier_version"),
                "last_seen_time": r.get::<Option<String>, _>("last_seen_time"),
                "machine_id": machine,
                "virtual_ipv4": r.get::<Option<String>, _>("allocated_ipv4"),
                "ip_fixed": r.get::<i64, _>("ip_fixed") != 0,
                "state": r.get::<String, _>("state"),
                "access": r.get::<String, _>("access"),
                "invited": r.get::<i64, _>("invited") != 0,
                "sync_failed": r.get::<i64, _>("sync_failed") != 0,
                "online": machine
                    .as_deref()
                    .map(|m| online.contains(m))
                    .unwrap_or(false),
            })
        })
        .collect())
}

pub async fn shared_room_view(
        &self,
        friend_id: i64,
        network_id: &str,
        machine_id: &str,
    ) -> Result<Option<Value>> {
        let row = sqlx::query(
            "SELECT s.state, s.access, s.allocated_ipv4, n.display_name, n.network_name, \
                    n.networking_method, n.virtual_cidr, u.username AS owner_username, \
                    EXISTS(SELECT 1 FROM bintier_room_invite_uses iu \
                           WHERE iu.share_id = s.share_id) AS invited \
             FROM bintier_room_shares s \
             JOIN networks n ON n.user_id = s.owner_user_id AND n.id = s.network_id \
             JOIN users u ON u.id = s.owner_user_id \
             WHERE s.friend_user_id = ?1 AND s.network_id = ?2 AND s.machine_id = ?3 \
               AND s.state IN ('requested','pending','active') \
             ORDER BY s.rowid DESC LIMIT 1",
        )
        .bind(friend_id)
        .bind(network_id)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| {
            let access: String = r.get("access");
            let state: String = r.get("state");
            // 待房主确认的申请尚未下发配置，视图里也不能暴露网络细节。
            let masked = access == "view" || state == "requested";
            json!({
                "network_id": network_id,
                "display_name": r.get::<String, _>("display_name"),
                "network_name": if masked { String::new() } else { r.get::<String, _>("network_name") },
                "networking_method": if masked { String::new() } else { r.get::<String, _>("networking_method") },
                "virtual_cidr": if masked { Value::Null } else { json!(r.get::<Option<String>, _>("virtual_cidr")) },
                "virtual_ipv4": if masked { Value::Null } else { json!(r.get::<Option<String>, _>("allocated_ipv4")) },
                "member_count": 0,
                "online_member_count": 0,
                "joined": false,
                "shared": true,
                "is_owner": false,
                "invited": r.get::<i64, _>("invited") != 0,
                "owner_username": r.get::<String, _>("owner_username"),
                "share_state": "left",
                "share_access": access,
                "friend_share_count": 0,
                "friend_share_online_count": 0,
            })
        }))
    }

    /// 兑换成功后返回给客户端的房间视图（仅展示字段）。
    pub async fn invited_room_view(
        &self,
        guest: i64,
        network_id: &str,
        machine_id: &str,
        online: &HashSet<String>,
    ) -> Result<Option<Value>> {
        let row = sqlx::query(
            "SELECT s.owner_user_id, s.state, s.access, s.allocated_ipv4, n.display_name, n.network_name, \
                    n.networking_method, n.virtual_cidr, u.username AS owner_username \
             FROM bintier_room_shares s \
             JOIN networks n ON n.user_id = s.owner_user_id AND n.id = s.network_id \
             JOIN users u ON u.id = s.owner_user_id \
             WHERE s.friend_user_id = ?1 AND s.network_id = ?2 AND s.machine_id = ?3 \
               AND s.state IN ('requested','pending','active') \
             LIMIT 1",
        )
        .bind(guest)
        .bind(network_id)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(r) = row else {
            return Ok(None);
        };
        {
            let state: String = r.get("state");
            let access: String = r.get("access");
            // 只读共享与待审批申请一样：不下发配置，也不暴露网络细节。
            let masked = state == "requested" || access == "view";
            let owner_user_id: i64 = r.get("owner_user_id");
            let mut entry = json!({
                "network_id": network_id,
                "display_name": r.get::<String, _>("display_name"),
                "network_name": if masked { String::new() } else { r.get::<String, _>("network_name") },
                "networking_method": if masked { String::new() } else { r.get::<String, _>("networking_method") },
                "virtual_cidr": if masked { Value::Null } else { json!(r.get::<Option<String>, _>("virtual_cidr")) },
                "virtual_ipv4": if masked { Value::Null } else { json!(r.get::<Option<String>, _>("allocated_ipv4")) },
                "member_count": 0,
                "online_member_count": 0,
                "joined": state == "active" && access == "connect",
                "shared": true,
                "is_owner": false,
                "invited": true,
                "owner_username": r.get::<String, _>("owner_username"),
                "share_state": state,
                "share_access": access,
                "friend_share_count": 0,
                "friend_share_online_count": 0,
            });
            self.decorate_room_member_counts(
                owner_user_id,
                network_id,
                &mut entry,
                online,
                masked,
            )
            .await?;
            Ok(Some(entry))
        }
    }
}

/// 在调用方事务里取消一条共享上的全部待审批使用记录，并逐条退回名额。
async fn cancel_pending_uses_in(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    share_id: &str,
) -> Result<()> {
    let invite_ids: Vec<String> = sqlx::query_scalar(
        "SELECT invite_id FROM bintier_room_invite_uses \
         WHERE share_id = ?1 AND status = 'pending'",
    )
    .bind(share_id)
    .fetch_all(&mut **tx)
    .await?;
    if invite_ids.is_empty() {
        return Ok(());
    }
    let marked = sqlx::query(
        "UPDATE bintier_room_invite_uses SET status = 'cancelled', updated_at = ?2 \
         WHERE share_id = ?1 AND status = 'pending'",
    )
    .bind(share_id)
    .bind(now_secs())
    .execute(&mut **tx)
    .await?;
    if marked.rows_affected() == 0 {
        return Ok(());
    }
    for invite_id in invite_ids {
        sqlx::query(
            "UPDATE bintier_room_invites SET used_count = MAX(used_count - 1, 0), \
             updated_at = ?1 WHERE invite_id = ?2",
        )
        .bind(now_secs())
        .bind(&invite_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

fn invite_from_row(row: sqlx::sqlite::SqliteRow) -> InviteLite {
    InviteLite {
        invite_id: row.get("invite_id"),
        network_id: row.get("network_id"),
        max_uses: row.get("max_uses"),
        used_count: row.get("used_count"),
        expires_at: row.get("expires_at"),
        revoked: row.get::<Option<i64>, _>("revoked_at").is_some(),
        requires_approval: row.get::<i64, _>("requires_approval") != 0,
        created_at: row.get("created_at"),
    }
}

/// 邀请码兑换记录的状态：待审批为 pending，直接生效为 active。
fn use_status_for(share_state: &str) -> &'static str {
    if share_state == "requested" {
        "pending"
    } else {
        "active"
    }
}

/// 兑换结果：待审批时不返回同步目标，避免把未批准的共享下发出去。
fn redeem_outcome(
    network_id: &str,
    owner_user_id: i64,
    guest: i64,
    machine_id: &str,
    share_id: String,
    state: &str,
) -> RedeemOutcome {
    let pending = state == "requested";
    RedeemOutcome {
        network_id: network_id.to_string(),
        owner_user_id,
        targets: if pending {
            Vec::new()
        } else {
            vec![ShareTarget {
                friend_user_id: guest,
                machine_id: machine_id.to_string(),
                share_id,
            }]
        },
        pending_approval: pending,
    }
}

fn invite_hash(normalized: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    hex::encode(hasher.finalize())
}

/// 接受带分隔符、大小写混合的输入；只保留十六进制字符。
fn normalize_invite_code(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(24);
    for c in raw.trim().chars() {
        if c == '-' || c.is_whitespace() {
            continue;
        }
        if !c.is_ascii_hexdigit() {
            return None;
        }
        out.push(c.to_ascii_lowercase());
    }
    (out.len() == 24).then_some(out)
}

fn format_invite_code(normalized: &str) -> String {
    normalized
        .as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("-")
        .to_uppercase()
}

fn parse_ipv4(value: &str) -> Option<u32> {
    let mut parts = value.trim().split('.');
    let mut addr = 0u32;
    for _ in 0..4 {
        let part: u32 = parts.next()?.parse().ok()?;
        if part > 255 {
            return None;
        }
        addr = (addr << 8) | part;
    }
    parts.next().is_none().then_some(addr)
}

fn parse_cidr(cidr: &str) -> Option<(u32, u32)> {
    let (addr, prefix) = cidr.trim().split_once('/')?;
    let addr = parse_ipv4(addr)?;
    let prefix: u32 = prefix.parse().ok()?;
    if prefix > 32 {
        return None;
    }
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    Some((addr & mask, prefix))
}

fn ipv4_string(value: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        (value >> 24) & 0xff,
        (value >> 16) & 0xff,
        (value >> 8) & 0xff,
        value & 0xff
    )
}

fn allocate_ip(cidr: &str, used: &mut HashSet<u32>) -> Option<String> {
    let (base, prefix) = parse_cidr(cidr)?;
    if prefix >= 31 {
        return None;
    }
    let size = 1u64 << (32 - prefix);
    let last = base as u64 + size - 2;
    let first = base as u64 + 2;
    let mut current = last;
    while current >= first {
        let candidate = current as u32;
        if !used.contains(&candidate) {
            used.insert(candidate);
            return Some(ipv4_string(candidate));
        }
        if current == first {
            break;
        }
        current -= 1;
    }
    None
}

fn network_config(room: &RoomRow, allocated: Option<&str>, hostname: &str) -> Result<Value> {
    let method = match room.networking_method.as_str() {
        "PublicServer" => "PublicServer",
        "Standalone" => "Standalone",
        _ => "Manual",
    };
    let peer_urls: Vec<String> = serde_json::from_str(&room.peer_urls).unwrap_or_default();
    let prefix = room
        .virtual_cidr
        .as_deref()
        .and_then(parse_cidr)
        .map(|(_, p)| p as i64)
        .unwrap_or(24);
    let mut config = json!({
        "networkName": room.network_name,
        "networkingMethod": method,
        "peerUrls": peer_urls,
        "networkLength": prefix,
        "dhcp": allocated.is_none(),
        "hostname": hostname,
    });
    let obj = config.as_object_mut().expect("json object");
    if !room.network_secret.trim().is_empty() {
        obj.insert("networkSecret".into(), json!(room.network_secret));
    }
    if let Some(ip) = allocated {
        obj.insert("virtualIpv4".into(), json!(ip));
    }
    // 共享 managed config 与房间统一使用标准加密，不强制 Noise 独立握手。
    obj.insert("secureMode".into(), json!({"enabled": false}));
    if method == "PublicServer" {
        if let Some(url) = &room.public_server_url {
            obj.insert("publicServerUrl".into(), json!(url));
        }
    }
    if room.enforced {
        obj.insert("disableP2p".into(), json!(true));
        obj.insert("needP2p".into(), json!(false));
        obj.insert("lazyP2p".into(), json!(false));
        obj.insert("p2pOnly".into(), json!(false));
        obj.insert("disableUdpHolePunching".into(), json!(true));
        obj.insert("disableTcpHolePunching".into(), json!(true));
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn member_seats_exclude_pending_requests_and_readonly_shares() {
        let path = std::env::temp_dir().join(format!(
            "bintier-seats-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = SocialDb::open(path.to_str().unwrap()).await.unwrap();
        let pool = SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query("CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE network_members ( \
                user_id INTEGER, network_id TEXT, device_id TEXT, \
                virtual_ipv4 TEXT, allocated_ipv4 TEXT)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO users VALUES (1, 'owner'), (2, 'guest')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO network_members VALUES \
             (1, 'room-1', 'owner-pc', '10.0.0.2', '10.0.0.2')",
        )
        .execute(&pool)
        .await
        .unwrap();
        for (share_id, machine, state, access) in [
            ("requested", "m-requested", "requested", "connect"),
            ("pending", "m-pending", "pending", "connect"),
            ("active", "m-active", "active", "connect"),
            ("view", "m-view", "active", "view"),
            ("revoked", "m-revoked", "revoked", "connect"),
        ] {
            sqlx::query(
                "INSERT INTO bintier_room_shares \
                 (share_id, owner_user_id, network_id, friend_user_id, machine_id, state, access, \
                  created_at, updated_at) \
                 VALUES (?1, 1, 'room-1', 2, ?2, ?3, ?4, 1, 1)",
            )
            .bind(share_id)
            .bind(machine)
            .bind(state)
            .bind(access)
            .execute(&pool)
            .await
            .unwrap();
        }
        assert_eq!(db.room_member_seat_count(1, "room-1").await.unwrap(), 3);
        let online: HashSet<String> = [
            "owner-pc",
            "m-active",
            "m-requested",
            "m-view",
            "m-revoked",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        assert_eq!(
            db.room_member_counts(1, "room-1", &online).await.unwrap(),
            (3, 2),
            "只有官方成员与 connect 共享计入成员数；待确认、只读和已撤销共享均排除"
        );

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn share_fixed_address_mode_and_note_cleanup() {
        let path = std::env::temp_dir().join(format!(
            "bintier-share-ip-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = SocialDb::open(path.to_str().unwrap()).await.unwrap();
        let pool = SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        for sql in [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)",
            "CREATE TABLE networks (user_id INTEGER, id TEXT, virtual_cidr TEXT)",
            "CREATE TABLE network_members ( \
                user_id INTEGER, network_id TEXT, device_id TEXT, \
                virtual_ipv4 TEXT, allocated_ipv4 TEXT)",
            "CREATE TABLE devices ( \
                user_id INTEGER, machine_id TEXT, hostname TEXT, device_os TEXT, \
                easytier_version TEXT, last_seen_time TEXT)",
            "INSERT INTO users VALUES (1, 'owner'), (2, 'guest')",
            "INSERT INTO networks VALUES (1, 'room-1', '10.144.1.0/24')",
            "INSERT INTO network_members VALUES \
             (1, 'room-1', 'owner-pc', '10.144.1.2', '10.144.1.2'), \
             (1, 'room-1', 'laptop', '', '10.144.1.3')",
            "INSERT INTO devices VALUES \
             (2, 'guest-m1', 'guest-pc', '{\"distribution\":\"Ubuntu\",\"version\":\"24.04\"}', \
              '2.7.1', '2026-12-16T08:00:00Z')",
            "INSERT INTO bintier_room_shares \
             (share_id, owner_user_id, network_id, friend_user_id, machine_id, \
              allocated_ipv4, state, access, created_at, updated_at) \
             VALUES ('share-1', 1, 'room-1', 2, 'guest-m1', '10.144.1.4', \
                     'active', 'connect', 1, 1)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }

        db.set_room_member_note(1, "room-1", "share:share-1", Some("协作节点"), 1)
            .await
            .unwrap();
        let notes = db.room_member_notes(1, "room-1").await.unwrap();
        assert_eq!(notes.get("share:share-1").map(String::as_str), Some("协作节点"));

        let used = db
            .room_in_use_addresses(1, "room-1", None, Some("share-1"))
            .await
            .unwrap();
        assert!(used.contains(&"10.144.1.2".to_string()));
        assert!(used.contains(&"10.144.1.3".to_string()));
        assert!(!used.contains(&"10.144.1.4".to_string()));

        // 排除自身时大小写不敏感，避免同一条目大小写不同被误判为冲突地址。
        let used_upper = db
            .room_in_use_addresses(1, "room-1", Some("OWNER-PC"), Some("SHARE-1"))
            .await
            .unwrap();
        assert!(!used_upper.contains(&"10.144.1.2".to_string()));
        assert!(!used_upper.contains(&"10.144.1.4".to_string()));
        assert!(used_upper.contains(&"10.144.1.3".to_string()));

        let fixed = db
            .set_share_address(1, "room-1", "share-1", Some("10.144.1.50"))
            .await
            .unwrap();
        assert!(fixed.ip_fixed);
        assert_eq!(fixed.allocated_ipv4.as_deref(), Some("10.144.1.50"));
        let shares = db
            .room_friend_shares(1, "room-1", &HashSet::new())
            .await
            .unwrap();
        assert_eq!(shares[0]["ip_fixed"], true);
        assert_eq!(shares[0]["device_os"], "{\"distribution\":\"Ubuntu\",\"version\":\"24.04\"}");
        assert_eq!(shares[0]["version"], "2.7.1");
        assert_eq!(shares[0]["last_seen_time"], "2026-12-16T08:00:00Z");

        let auto = db
            .set_share_address(1, "room-1", "share-1", None)
            .await
            .unwrap();
        assert!(!auto.ip_fixed);
        let auto_ip = auto.allocated_ipv4.as_deref().unwrap();
        assert_ne!(auto_ip, "10.144.1.50");
        assert_ne!(auto_ip, "10.144.1.2");
        assert_ne!(auto_ip, "10.144.1.3");

        db.set_room_member_note(1, "room-1", "share:share-1", Some("退出清理"), 1)
            .await
            .unwrap();
        let targets = db
            .leave_shared(2, "room-1", "guest-m1")
            .await
            .unwrap();
        assert!(targets.is_some());
        assert!(db
            .room_member_notes(1, "room-1")
            .await
            .unwrap()
            .get("share:share-1")
            .is_none());

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn address_allocation_skips_used_and_broadcast() {
        let mut used = HashSet::new();
        assert_eq!(
            allocate_ip("10.144.2.0/24", &mut used).as_deref(),
            Some("10.144.2.254")
        );
        used.insert(parse_ipv4("10.144.2.254").unwrap());
        assert_eq!(
            allocate_ip("10.144.2.0/24", &mut used).as_deref(),
            Some("10.144.2.253")
        );
        assert!(allocate_ip("10.0.0.0/31", &mut used).is_none());
    }

    #[test]
    fn network_config_uses_lower_camel_and_never_leaks_fields() {
        let room = RoomRow {
            network_name: "room-a".into(),
            network_secret: "secret".into(),
            networking_method: "Manual".into(),
            peer_urls: r#"["tcp://relay:11013"]"#.into(),
            public_server_url: None,
            virtual_cidr: Some("10.144.2.0/24".into()),
            enforced: false,
        };
        let config = network_config(&room, Some("10.144.2.254"), "alice").unwrap();
        assert_eq!(config["networkName"], "room-a");
        assert_eq!(config["networkSecret"], "secret");
        assert_eq!(config["networkingMethod"], "Manual");
        assert_eq!(config["virtualIpv4"], "10.144.2.254");
        assert_eq!(config["networkLength"], 24);
        assert_eq!(config["dhcp"], false);
        assert_eq!(config["secureMode"]["enabled"], false);
        assert_eq!(config["peerUrls"][0], "tcp://relay:11013");
        assert!(config.get("disableP2p").is_none());

        let enforced = RoomRow {
            enforced: true,
            ..room
        };
        let config = network_config(&enforced, Some("10.144.2.254"), "alice").unwrap();
        assert_eq!(config["disableP2p"], true);
        assert_eq!(config["needP2p"], false);
        assert_eq!(config["lazyP2p"], false);
        assert_eq!(config["p2pOnly"], false);
        assert_eq!(config["disableUdpHolePunching"], true);
        assert_eq!(config["disableTcpHolePunching"], true);
    }

    #[test]
    fn canonical_pair_is_ordered() {
        assert_eq!(canonical(9, 3), (3, 9));
        assert_eq!(canonical(3, 9), (3, 9));
    }

    #[tokio::test]
    async fn friend_share_members_merge_device_and_online_state() {
        let path = std::env::temp_dir().join(format!(
            "bintier-social-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = SocialDb::open(path.to_str().unwrap()).await.unwrap();

        // 官方 users / devices 表由 easytier-web 建；测试里补最小字段。
        let pool = SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query("CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE devices (user_id INTEGER, machine_id TEXT, hostname TEXT, \
                alias TEXT, easytier_version TEXT, device_os TEXT, last_seen_time TEXT)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO users VALUES (1, 'alice'), (2, 'bob')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname) VALUES (2, 'm1', 'bob-pc')",
        )
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO bintier_room_shares \
             (share_id, owner_user_id, network_id, friend_user_id, machine_id, \
              allocated_ipv4, state, created_at, updated_at) \
             VALUES ('s1', 1, 'room-1', 2, 'm1', '10.144.1.3', 'active', 0, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();

        let online: HashSet<String> = ["m1".to_string()].into_iter().collect();
        let shares = db.room_friend_shares(1, "room-1", &online).await.unwrap();
        assert_eq!(shares.len(), 1);
        assert_eq!(shares[0]["friend_username"], "bob");
        assert_eq!(shares[0]["hostname"], "bob-pc");
        assert_eq!(shares[0]["virtual_ipv4"], "10.144.1.3");
        assert_eq!(shares[0]["online"], true);

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn service_bookmarks_are_user_scoped_and_keep_room_name() {
        let path = std::env::temp_dir().join(format!(
            "bintier-services-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = SocialDb::open(path.to_str().unwrap()).await.unwrap();
        let pool = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::query("CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE networks (user_id INTEGER, id TEXT, display_name TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO users VALUES (1, 'alice'), (2, 'bob')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO networks VALUES (1, 'room-1', '研发房间')")
            .execute(&pool)
            .await
            .unwrap();

        let input = ServiceInput {
            network_id: "room-1".into(),
            name: "NAS 管理页".into(),
            kind: "http".into(),
            host: "10.144.1.5".into(),
            port: 5000,
            username: String::new(),
            note: "家里的 NAS".into(),
        };
        let created = db.create_service(1, &input).await.unwrap();
        assert_eq!(created.room_name.as_deref(), Some("研发房间"));
        assert_eq!(created.port, 5000);

        // 其他账号看不到、也改不了。
        assert!(db.list_services(2).await.unwrap().is_empty());
        assert!(db
            .update_service(2, &created.id, &input)
            .await
            .is_err());

        let updated = db
            .update_service(
                1,
                &created.id,
                &ServiceInput {
                    name: "NAS 安全入口".into(),
                    kind: "https".into(),
                    port: 443,
                    ..input
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.name, "NAS 安全入口");
        assert_eq!(updated.kind, "https");
        assert_eq!(updated.port, 443);
        assert_eq!(db.list_services(1).await.unwrap().len(), 1);

        db.delete_service(1, &created.id).await.unwrap();
        assert!(db.list_services(1).await.unwrap().is_empty());

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn invite_create_redeem_idempotent_and_revoke() {
        let path = std::env::temp_dir().join(format!(
            "bintier-invite-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = SocialDb::open(path.to_str().unwrap()).await.unwrap();
        let pool = SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        for sql in [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)",
            "CREATE TABLE devices (user_id INTEGER, machine_id TEXT, hostname TEXT, \
                alias TEXT, easytier_version TEXT, device_os TEXT, last_seen_time TEXT)",
            "CREATE TABLE managed_config_revisions (user_id INTEGER, device_id TEXT, config_revision TEXT)",
            "CREATE TABLE network_members (user_id INTEGER, network_id TEXT, device_id TEXT, virtual_ipv4 TEXT, allocated_ipv4 TEXT)",
            "CREATE TABLE networks ( \
                user_id INTEGER, id TEXT, display_name TEXT, network_name TEXT, \
                network_secret TEXT, networking_method TEXT, peer_urls TEXT, \
                public_server_url TEXT, virtual_cidr TEXT, secure_mode INTEGER)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO users VALUES (1, 'alice'), (2, 'bob')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO networks VALUES \
             (1, 'room-1', '演示房间', 'room-1', 'secret', 'Manual', '[]', NULL, '10.144.1.0/24', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname) \
             VALUES (2, 'm2', 'bob-pc'), (2, 'm3', 'bob-laptop')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO managed_config_revisions VALUES (2, 'm2', 'r1'), (2, 'm3', 'r2')")
            .execute(&pool)
            .await
            .unwrap();

        let created = db.create_invite(1, "room-1", 24, 1, false).await.unwrap();
        assert_eq!(created.code.matches('-').count(), 5);
        assert_eq!(created.invite.used_count, 0);
        assert!(created.invite.expires_at > now_secs());

        let list = db.list_invites(1, "room-1").await.unwrap();
        assert_eq!(list.len(), 1);
        assert!(!list[0].revoked);

        let blocked = db
            .redeem_invite_limited(2, "m2", &created.code, Some(0))
            .await
            .unwrap_err();
        assert_eq!(blocked.code(), "room_member_limit");
        assert_eq!(
            db.list_invites(1, "room-1").await.unwrap()[0].used_count,
            0,
            "席位不足不能消耗邀请码名额"
        );
        assert_eq!(db.room_member_seat_count(1, "room-1").await.unwrap(), 0);

        let first = db.redeem_invite(2, "m2", &created.code).await.unwrap();
        assert_eq!(first.network_id, "room-1");
        assert_eq!(first.targets.len(), 1);
        let share_id = first.targets[0].share_id.clone();
        assert_eq!(first.targets[0].machine_id, "m2");

        // 同一设备重复兑换不消耗次数，也不会重复建共享。
        let again = db.redeem_invite(2, "m2", &created.code).await.unwrap();
        assert_eq!(again.targets[0].share_id, share_id);
        let list = db.list_invites(1, "room-1").await.unwrap();
        assert_eq!(list[0].used_count, 1);

        // 第二台设备超过次数限制。
        let exhausted = db.redeem_invite(2, "m3", &created.code).await.unwrap_err();
        assert_eq!(exhausted.code(), "invite_exhausted");

        // 兑换出的共享在成员列表和房间列表里都标记为邀请来源。
        let shares = db
            .room_friend_shares(1, "room-1", &HashSet::new())
            .await
            .unwrap();
        assert_eq!(shares[0]["invited"], true);
        let online: HashSet<String> = ["m2".to_string()].into_iter().collect();
        let mut rooms = json!({"rooms": []});
        db.decorate_rooms(2, "m2", &mut rooms, &online)
            .await
            .unwrap();
        assert_eq!(rooms["rooms"][0]["invited"], true);
        assert_eq!(rooms["rooms"][0]["shared"], true);
        assert_eq!(rooms["rooms"][0]["member_count"], 1);
        assert_eq!(rooms["rooms"][0]["online_member_count"], 1);
        let mut owner_rooms = json!({"rooms": [{"network_id": "room-1"}]});
        db.decorate_rooms(1, "owner-pc", &mut owner_rooms, &online)
            .await
            .unwrap();
        assert_eq!(owner_rooms["rooms"][0]["member_count"], 1);
        assert_eq!(owner_rooms["rooms"][0]["online_member_count"], 1);

        // 新邀请码兑换后吊销：共享被撤销并返回要同步的设备。
        let second = db.create_invite(1, "room-1", 24, 5, false).await.unwrap();
        db.redeem_invite(2, "m3", &second.code).await.unwrap();
        let targets = db
            .revoke_invite(1, "room-1", &second.invite.invite_id)
            .await
            .unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].machine_id, "m3");
        let revoked = db.list_invites(1, "room-1").await.unwrap();
        let revoked = revoked
            .iter()
            .find(|i| i.invite_id == second.invite.invite_id)
            .unwrap();
        assert!(revoked.revoked);
        let dead = db.redeem_invite(2, "m3", &second.code).await.unwrap_err();
        assert_eq!(dead.code(), "invite_revoked");

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn room_audience_queries_cover_connect_members_and_ignore_readonly_or_revoked() {
        let path = std::env::temp_dir().join(format!(
            "bintier-room-audience-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = SocialDb::open(path.to_str().unwrap()).await.unwrap();
        let pool = SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        sqlx::query("CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO users VALUES (1, 'alice'), (2, 'bob'), (3, 'carol'), \
             (4, 'dave'), (5, 'erin'), (6, 'frank'), (7, 'gina')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE network_members (user_id INTEGER, network_id TEXT, device_id TEXT)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO network_members (user_id, network_id, device_id) \
             VALUES (1, 'room-1', 'owner-pc'), (1, 'room-1', 'm-connect')",
        )
        .execute(&pool)
        .await
        .unwrap();
        for (share_id, friend_id, machine_id, state, access) in [
            ("s-connect", 2, "m-connect", "active", "connect"),
            ("s-pending", 4, "m-pending", "pending", "connect"),
            ("s-requested", 5, "m-requested", "requested", "connect"),
            ("s-revoked", 6, "m-revoked", "revoked", "connect"),
            ("s-left", 7, "m-left", "left", "connect"),
            ("s-view", 3, "m-view", "active", "view"),
        ] {
            sqlx::query(
                "INSERT INTO bintier_room_shares \
                 (share_id, owner_user_id, network_id, friend_user_id, machine_id, \
                  state, access, created_at, updated_at) \
                 VALUES (?1, 1, 'room-1', ?2, ?3, ?4, ?5, 0, 0)",
            )
            .bind(share_id)
            .bind(friend_id)
            .bind(machine_id)
            .bind(state)
            .bind(access)
            .execute(&pool)
            .await
            .unwrap();
        }

        // 通知对象包含申请中、待同步、已连接与只读共享成员；
        // 已撤销/已退出共享不再属于房间，不接收事件。
        let mut participant_ids = db.room_participant_user_ids(1, "room-1").await.unwrap();
        participant_ids.sort_unstable();
        assert_eq!(participant_ids, vec![2, 3, 4, 5]);

        // 在线设备反查：官方成员和可连接共享都要命中，并去重。
        assert_eq!(
            db.rooms_watching_machine("m-connect").await.unwrap(),
            vec![(1, "room-1".to_string())]
        );
        assert_eq!(
            db.rooms_watching_machine("owner-pc").await.unwrap(),
            vec![(1, "room-1".to_string())]
        );
        assert_eq!(
            db.rooms_watching_machine("m-pending").await.unwrap(),
            vec![(1, "room-1".to_string())]
        );
        for excluded in ["m-view", "m-requested", "m-revoked", "m-left", "unknown"] {
            assert!(
                db.rooms_watching_machine(excluded).await.unwrap().is_empty(),
                "{excluded} 不应触发房间在线人数刷新"
            );
        }

        // 移除设备时的共享房主反查：仍然有效的 connect/view 共享都要返回，
        // 已撤销的共享不再返回。
        assert_eq!(
            db.device_shared_room_owners(2, "m-connect").await.unwrap(),
            vec![(1, "room-1".to_string())]
        );
        assert_eq!(
            db.device_shared_room_owners(3, "m-view").await.unwrap(),
            vec![(1, "room-1".to_string())]
        );
        assert!(db
            .device_shared_room_owners(6, "m-revoked")
            .await
            .unwrap()
            .is_empty());

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn invite_approval_gates_config_and_refunds_slots() {
        let path = std::env::temp_dir().join(format!(
            "bintier-invite-approval-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = SocialDb::open(path.to_str().unwrap()).await.unwrap();
        let pool = SqlitePool::connect(&format!(
            "sqlite://{}?mode=rwc",
            path.display()
        ))
        .await
        .unwrap();
        for sql in [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)",
            "CREATE TABLE devices (user_id INTEGER, machine_id TEXT, hostname TEXT, \
                alias TEXT, easytier_version TEXT, device_os TEXT, last_seen_time TEXT)",
            "CREATE TABLE managed_config_revisions (user_id INTEGER, device_id TEXT, config_revision TEXT)",
            "CREATE TABLE network_members (user_id INTEGER, network_id TEXT, device_id TEXT, virtual_ipv4 TEXT, allocated_ipv4 TEXT)",
            "CREATE TABLE networks ( \
                user_id INTEGER, id TEXT, display_name TEXT, network_name TEXT, \
                network_secret TEXT, networking_method TEXT, peer_urls TEXT, \
                public_server_url TEXT, virtual_cidr TEXT, secure_mode INTEGER)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO users VALUES (1, 'alice'), (2, 'bob')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO networks VALUES \
             (1, 'room-1', '演示房间', 'room-1', 'secret', 'Manual', '[]', NULL, '10.144.1.0/24', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname, alias, last_seen_time) \
             VALUES (2, 'm2', 'bob-pc', NULL, NULL), (2, 'm3', 'bob-laptop', NULL, NULL)",
        )
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO managed_config_revisions VALUES (2, 'm2', 'r1'), (2, 'm3', 'r2')")
            .execute(&pool)
            .await
            .unwrap();

        let created = db.create_invite(1, "room-1", 24, 1, true).await.unwrap();
        assert!(created.invite.requires_approval);
        let pending = db.redeem_invite(2, "m2", &created.code).await.unwrap();
        assert!(pending.pending_approval);
        assert!(pending.targets.is_empty(), "待审批不能下发配置");
        let share_id = sqlx::query_scalar::<_, String>(
            "SELECT share_id FROM bintier_room_shares WHERE friend_user_id = 2 AND machine_id = 'm2'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let state: String = sqlx::query_scalar(
            "SELECT state FROM bintier_room_shares WHERE share_id = ?1",
        )
        .bind(&share_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(state, "requested");
        assert_eq!(
            db.list_invites(1, "room-1").await.unwrap()[0].used_count,
            1
        );

        // 待审批房间：能看到名字与房主，但没有网络标识、网段或地址。
        let mut rooms = json!({"rooms": []});
        db.decorate_rooms(2, "m2", &mut rooms, &HashSet::new())
            .await
            .unwrap();
        let shared = &rooms["rooms"][0];
        assert_eq!(shared["share_state"], "requested");
        assert_eq!(shared["joined"], false);
        assert_eq!(shared["network_name"], "");
        assert!(shared["virtual_cidr"].is_null());
        assert!(shared["virtual_ipv4"].is_null());
        assert!(db
            .network_share_targets("room-1")
            .await
            .unwrap()
            .is_empty());
        assert!(db.device_shared_rooms(2).await.unwrap().is_empty());

        // 撤回申请时回显的房间视图（shared_room_view）同样要脱敏。
        let pending_view = db
            .shared_room_view(2, "room-1", "m2")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pending_view["network_name"], "");
        assert_eq!(pending_view["networking_method"], "");
        assert!(pending_view["virtual_cidr"].is_null());
        assert!(pending_view["virtual_ipv4"].is_null());

        // 使用记录只给房主展示账号名与设备名，不含 machine_id。
        let uses = db
            .invite_uses(1, "room-1", &created.invite.invite_id)
            .await
            .unwrap();
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0]["username"], "bob");
        assert_eq!(uses[0]["device_name"], "bob-pc");
        assert_eq!(uses[0]["status"], "pending");
        assert_eq!(uses[0]["created_at"], uses[0]["updated_at"]);
        assert!(uses[0].get("machine_id").is_none());
        assert!(uses[0].get("share_id").is_none());

        let shares = db
            .room_friend_shares(1, "room-1", &HashSet::new())
            .await
            .unwrap();
        assert_eq!(shares[0]["state"], "requested");

        // 房主是官方成员；待确认申请本身不占席位。满员时批准必须失败，
        // 原申请保持 requested，提升额度后可以原样再次批准。
        sqlx::query(
            "INSERT INTO network_members (user_id, network_id, virtual_ipv4, allocated_ipv4) \
             VALUES (1, 'room-1', '10.144.1.2', '10.144.1.2')",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(db.room_member_seat_count(1, "room-1").await.unwrap(), 1);
        let blocked = db
            .approve_request_limited(1, "room-1", &share_id, Some(1))
            .await
            .unwrap_err();
        assert_eq!(blocked.code(), "room_member_limit");
        let state: String = sqlx::query_scalar(
            "SELECT state FROM bintier_room_shares WHERE share_id = ?1",
        )
        .bind(&share_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(state, "requested");
        assert!(db
            .network_share_targets("room-1")
            .await
            .unwrap()
            .is_empty());

        // 房主通过后才产生同步目标，状态转为待下发。
        let targets = db
            .approve_request_limited(1, "room-1", &share_id, Some(2))
            .await
            .unwrap();
        assert_eq!(targets.len(), 1);
        let state: String = sqlx::query_scalar(
            "SELECT state FROM bintier_room_shares WHERE share_id = ?1",
        )
        .bind(&share_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(state, "pending");
        let use_status: String = sqlx::query_scalar(
            "SELECT status FROM bintier_room_invite_uses WHERE share_id = ?1",
        )
        .bind(&share_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(use_status, "active");
        let uses = db
            .invite_uses(1, "room-1", &created.invite.invite_id)
            .await
            .unwrap();
        assert_eq!(uses[0]["status"], "active");
        assert!(
            uses[0]["updated_at"].as_i64().unwrap()
                >= uses[0]["created_at"].as_i64().unwrap()
        );

        // 拒绝：申请作废、名额退回；同一设备可以重新申请。
        let second = db.create_invite(1, "room-1", 24, 1, true).await.unwrap();
        let pending = db.redeem_invite(2, "m3", &second.code).await.unwrap();
        assert!(pending.pending_approval);
        let share_m3: String = sqlx::query_scalar(
            "SELECT share_id FROM bintier_room_shares \
             WHERE friend_user_id = 2 AND machine_id = 'm3' AND state = 'requested'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        db.reject_request(1, "room-1", &share_m3).await.unwrap();
        let state: String = sqlx::query_scalar(
            "SELECT state FROM bintier_room_shares WHERE share_id = ?1",
        )
        .bind(&share_m3)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(state, "revoked");
        let invite = db
            .list_invites(1, "room-1")
            .await
            .unwrap()
            .into_iter()
            .find(|i| i.invite_id == second.invite.invite_id)
            .unwrap();
        assert_eq!(invite.used_count, 0, "拒绝后名额要退回");
        let again = db.redeem_invite(2, "m3", &second.code).await.unwrap();
        assert!(again.pending_approval);
        let invite = db
            .list_invites(1, "room-1")
            .await
            .unwrap()
            .into_iter()
            .find(|i| i.invite_id == second.invite.invite_id)
            .unwrap();
        assert_eq!(invite.used_count, 1, "重新申请要重新占名额");

        // 重新申请后库里还有旧的 revoked 行：回显必须命中新的 requested 行并脱敏。
        let again_view = db
            .shared_room_view(2, "room-1", "m3")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again_view["network_name"], "");
        assert_eq!(again_view["networking_method"], "");
        assert!(again_view["virtual_cidr"].is_null());
        assert!(again_view["virtual_ipv4"].is_null());

        // 撤回申请：同样退回名额，且不产生同步目标。
        let targets = db.leave_shared(2, "room-1", "m3").await.unwrap();
        assert_eq!(targets.unwrap().len(), 0);
        let invite = db
            .list_invites(1, "room-1")
            .await
            .unwrap()
            .into_iter()
            .find(|i| i.invite_id == second.invite.invite_id)
            .unwrap();
        assert_eq!(invite.used_count, 0);

        // 吊销邀请码会一并取消待审批申请，不返回同步目标。
        db.redeem_invite(2, "m3", &second.code).await.unwrap();
        let targets = db
            .revoke_invite(1, "room-1", &second.invite.invite_id)
            .await
            .unwrap();
        assert!(targets.is_empty(), "待审批共享没有配置需要删除");
        let revoked_invite = db
            .list_invites(1, "room-1")
            .await
            .unwrap()
            .into_iter()
            .find(|i| i.invite_id == second.invite.invite_id)
            .unwrap();
        assert_eq!(revoked_invite.used_count, 0, "吊销时要退回待审批占用的名额");

        // 同一设备用两个邀请码申请同一条共享：拒绝时两个名额都要退回。
        let a = db.create_invite(1, "room-1", 24, 1, true).await.unwrap();
        let b = db.create_invite(1, "room-1", 24, 1, true).await.unwrap();
        let first = db.redeem_invite(2, "m3", &a.code).await.unwrap();
        assert!(first.pending_approval);
        let second_apply = db.redeem_invite(2, "m3", &b.code).await.unwrap();
        assert!(second_apply.pending_approval);
        assert_eq!(
            db.list_invites(1, "room-1")
                .await
                .unwrap()
                .iter()
                .filter(|i| i.invite_id == a.invite.invite_id || i.invite_id == b.invite.invite_id)
                .map(|i| i.used_count)
                .sum::<i64>(),
            2
        );
        let shared_id: String = sqlx::query_scalar(
            "SELECT share_id FROM bintier_room_shares \
             WHERE friend_user_id = 2 AND machine_id = 'm3' AND state = 'requested'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        db.reject_request(1, "room-1", &shared_id).await.unwrap();
        let counts: Vec<i64> = db
            .list_invites(1, "room-1")
            .await
            .unwrap()
            .into_iter()
            .filter(|i| i.invite_id == a.invite.invite_id || i.invite_id == b.invite.invite_id)
            .map(|i| i.used_count)
            .collect();
        assert_eq!(counts, vec![0, 0], "两条待审批使用记录都要退名额");

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn share_access_view_skips_config_and_upgrades_cleanly() {
        let path = std::env::temp_dir().join(format!(
            "bintier-share-access-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = SocialDb::open(path.to_str().unwrap()).await.unwrap();
        let pool = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)",
            "CREATE TABLE devices (user_id INTEGER, machine_id TEXT, hostname TEXT, \
                alias TEXT, easytier_version TEXT, device_os TEXT, last_seen_time TEXT)",
            "CREATE TABLE managed_config_revisions (user_id INTEGER, device_id TEXT, config_revision TEXT)",
            "CREATE TABLE network_members (user_id INTEGER, network_id TEXT, device_id TEXT, virtual_ipv4 TEXT, allocated_ipv4 TEXT)",
            "CREATE TABLE networks ( \
                user_id INTEGER, id TEXT, display_name TEXT, network_name TEXT, \
                network_secret TEXT, networking_method TEXT, peer_urls TEXT, \
                public_server_url TEXT, virtual_cidr TEXT, secure_mode INTEGER)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO users VALUES (1, 'alice'), (2, 'bob')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO networks VALUES \
             (1, 'room-1', '演示房间', 'room-1', 'secret', 'Manual', '[]', NULL, '10.144.1.0/24', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO devices (user_id, machine_id, hostname, last_seen_time) \
             VALUES (2, 'm2', 'bob-pc', '2026-12-14')",
        )
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO managed_config_revisions VALUES (2, 'm2', 'r1')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO bintier_friendships (user_a, user_b, created_at) VALUES (1, 2, 0)")
            .execute(&pool)
            .await
            .unwrap();

        // 只读共享：不下发配置、不分配 IP，但已经 active；仍同步一次以清理残留实例。
        let targets = db.share_room(1, "room-1", 2, "view").await.unwrap();
        assert_eq!(targets.len(), 1, "只读共享也要同步一次以清理旧实例");
        let (access, ip, state): (String, Option<String>, String) = sqlx::query_as(
            "SELECT access, allocated_ipv4, state FROM bintier_room_shares LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(access, "view");
        assert!(ip.is_none());
        assert_eq!(state, "active");

        // 好友视角：列在共享分组里，但不 joined、不暴露网络名与网段。
        let mut rooms = json!({"rooms": []});
        db.decorate_rooms(2, "m2", &mut rooms, &HashSet::new())
            .await
            .unwrap();
        let room = &rooms["rooms"][0];
        assert_eq!(room["share_access"], "view");
        assert_eq!(room["joined"], false);
        assert_eq!(room["network_name"], "");
        assert!(room["virtual_cidr"].is_null());

        // 房主成员列表带访问级别。
        let shares = db
            .room_friend_shares(1, "room-1", &HashSet::new())
            .await
            .unwrap();
        assert_eq!(shares[0]["access"], "view");
        assert!(
            db.network_share_targets("room-1").await.unwrap().is_empty(),
            "只读共享不参与密钥轮换后的配置下发"
        );
        let blocked = db
            .share_room_limited(1, "room-1", 2, "connect", Some(0))
            .await
            .unwrap_err();
        assert_eq!(blocked.code(), "room_member_limit");
        let access: String = sqlx::query_scalar(
            "SELECT access FROM bintier_room_shares WHERE friend_user_id = 2",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(access, "view", "升级失败时不能修改原只读共享");

        // 兑换视图回显也只读共享要脱敏，不能把网络标识带出去。
        let view = db
            .invited_room_view(2, "room-1", "m2", &HashSet::new())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(view["share_access"], "view");
        assert_eq!(view["joined"], false);
        assert_eq!(view["network_name"], "");
        assert!(view["virtual_cidr"].is_null());

        // 好友用邀请码兑换只读共享：升级为可加入、分配 IP，并进入待下发。
        let invite = db.create_invite(1, "room-1", 24, 1, false).await.unwrap();
        let outcome = db.redeem_invite(2, "m2", &invite.code).await.unwrap();
        assert!(!outcome.pending_approval);
        assert_eq!(outcome.targets.len(), 1);
        let (access, state, ip): (String, String, Option<String>) = sqlx::query_as(
            "SELECT access, state, allocated_ipv4 FROM bintier_room_shares LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(access, "connect");
        assert_eq!(state, "pending");
        assert!(ip.is_some());

        // 升级到可加入：补发配置并分配 IP。
        let targets = db.share_room(1, "room-1", 2, "connect").await.unwrap();
        assert_eq!(targets.len(), 1);
        let (access, ip): (String, Option<String>) = sqlx::query_as(
            "SELECT access, allocated_ipv4 FROM bintier_room_shares LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(access, "connect");
        assert_eq!(ip.as_deref(), Some("10.144.1.254"));
        assert_eq!(
            db.network_share_targets("room-1").await.unwrap().len(),
            1,
            "可加入共享要参与密钥轮换后的配置下发"
        );

        // 降回只读：需要一次同步把对方设备上的实例删掉。
        let targets = db.share_room(1, "room-1", 2, "view").await.unwrap();
        assert_eq!(targets.len(), 1, "降级要触发一次删除同步");
        let (access, ip): (String, Option<String>) = sqlx::query_as(
            "SELECT access, allocated_ipv4 FROM bintier_room_shares LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(access, "view");
        assert!(ip.is_none());
        assert!(db.network_share_targets("room-1").await.unwrap().is_empty());

        // 非法级别直接拒绝，不悄悄回落到可连接。
        assert!(db.share_room(1, "room-1", 2, "readonly").await.is_err());

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn invite_code_normalization() {
        let canonical = "0123456789abcdef01234567";
        assert_eq!(
            normalize_invite_code("0123-4567-89AB-CDEF-0123-4567").as_deref(),
            Some(canonical)
        );
        assert_eq!(normalize_invite_code("0123 4567 89ab cdef 0123 4567").as_deref(), Some(canonical));
        assert!(normalize_invite_code("0123-4567").is_none());
        assert!(normalize_invite_code("zzzzzzzzzzzzzzzzzzzzzzzz").is_none());
        assert_eq!(format_invite_code(canonical), "0123-4567-89AB-CDEF-0123-4567");
    }
}
