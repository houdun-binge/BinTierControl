//! 用户等级：由管理员统一配置房间额度、房间成员上限与可用服务器组。
//!
//! 默认等级「普通」不可删除；没有显式等级映射的账号（包括由官方
//! easytier-web 直接注册、尚未经过本控制面创建流程的账号）一律按默认等级
//! 计算权限。等级仅影响后续创建、加入与共享操作，不回收已有房间或成员。

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use bintier_relay_gateway::policy::{OverQuotaPolicy, TrafficPeriod};
use serde::Serialize;
use sqlx::{Row, SqlitePool};

pub const DEFAULT_TIER_ID: &str = "normal";
pub const MAX_OWNED_ROOMS: i64 = 10_000;
pub const MAX_ROOM_MEMBERS: i64 = 10_000;
pub const MAX_TIER_DURATION_SECS: i64 = 10 * 365 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UserTierView {
    pub tier_id: String,
    pub name: String,
    pub description: String,
    pub max_owned_rooms: i64,
    pub max_room_members: i64,
    pub allow_all_server_groups: bool,
    pub server_group_ids: Vec<String>,
    pub upload_bps: Option<u64>,
    pub download_bps: Option<u64>,
    pub quota_bytes: Option<u64>,
    pub quota_period: Option<TrafficPeriod>,
    pub over_quota: OverQuotaPolicy,
    pub is_default: bool,
    pub user_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct UserTierInput {
    pub name: String,
    pub description: String,
    pub max_owned_rooms: i64,
    pub max_room_members: i64,
    pub allow_all_server_groups: bool,
    pub server_group_ids: Vec<String>,
    pub upload_bps: Option<u64>,
    pub download_bps: Option<u64>,
    pub quota_bytes: Option<u64>,
    pub quota_period: Option<TrafficPeriod>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficEntitlement {
    pub upload_bps: Option<u64>,
    pub download_bps: Option<u64>,
    pub quota_bytes: Option<u64>,
    pub quota_period: Option<TrafficPeriod>,
}

impl UserTierView {
    pub fn traffic_entitlement(&self) -> Option<TrafficEntitlement> {
        if self.upload_bps.is_none()
            && self.download_bps.is_none()
            && self.quota_bytes.is_none()
        {
            return None;
        }
        Some(TrafficEntitlement {
            upload_bps: self.upload_bps,
            download_bps: self.download_bps,
            quota_bytes: self.quota_bytes,
            quota_period: self.quota_period,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserTierState {
    pub tier: UserTierView,
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredTierAssignment {
    pub user_id: i64,
    pub username: Option<String>,
    pub previous_tier_id: String,
    pub previous_tier_name: String,
    pub new_tier_name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum UserTierError {
    #[error("数据库错误：{0}")]
    Db(#[from] sqlx::Error),
    #[error("{0}")]
    NotFound(&'static str),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
}

pub type Result<T> = std::result::Result<T, UserTierError>;

pub struct UserTierStore {
    pool: SqlitePool,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn normalize_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(UserTierError::Invalid(
            "等级名称不能为空且不能超过 64 个字符".to_string(),
        ));
    }
    Ok(name.to_string())
}

fn normalize_description(raw: &str) -> Result<String> {
    let description = raw.trim();
    if description.chars().count() > 200 || description.chars().any(char::is_control) {
        return Err(UserTierError::Invalid(
            "等级说明不能超过 200 个字符".to_string(),
        ));
    }
    Ok(description.to_string())
}

fn validate_limits(input: &UserTierInput) -> Result<()> {
    if !(0..=MAX_OWNED_ROOMS).contains(&input.max_owned_rooms) {
        return Err(UserTierError::Invalid(
            "等级的房间创建上限必须是 0..=10000 的整数".to_string(),
        ));
    }
    if !(1..=MAX_ROOM_MEMBERS).contains(&input.max_room_members) {
        return Err(UserTierError::Invalid(
            "等级的单个房间成员上限必须是 1..=10000 的整数".to_string(),
        ));
    }
    for (value, label) in [
        (input.upload_bps, "上行速率上限"),
        (input.download_bps, "下行速率上限"),
    ] {
        if let Some(value) = value {
            if value == 0 || value > i64::MAX as u64 {
                return Err(UserTierError::Invalid(format!(
                    "等级{label}必须是大于 0 且不超过 SQLite 整数上限的整数"
                )));
            }
        }
    }
    match (input.quota_bytes, input.quota_period) {
        (None, None) => {}
        (Some(value), Some(_)) if value > 0 && value <= i64::MAX as u64 => {}
        (Some(_), Some(_)) => {
            return Err(UserTierError::Invalid(
                "等级流量额度必须是大于 0 且不超过 SQLite 整数上限的整数".to_string(),
            ));
        }
        (Some(_), None) => {
            return Err(UserTierError::Invalid(
                "设置流量额度时必须指定每日或每月周期".to_string(),
            ));
        }
        (None, Some(_)) => {
            return Err(UserTierError::Invalid(
                "未设置流量额度时不能指定额度周期".to_string(),
            ));
        }
    }
    Ok(())
}

fn period_to_db(period: TrafficPeriod) -> &'static str {
    match period {
        TrafficPeriod::Daily => "daily",
        TrafficPeriod::Monthly => "monthly",
    }
}

fn normalized_group_ids(raw: &[String]) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for value in raw {
        let id = value.trim();
        if id.is_empty() {
            return Err(UserTierError::Invalid(
                "服务器组标识不能为空".to_string(),
            ));
        }
        if seen.insert(id.to_string()) {
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

impl UserTierStore {
    pub async fn open(db_path: &str) -> Result<Self> {
        let dsn = format!("sqlite://{db_path}?mode=rwc");
        let pool = SqlitePool::connect(&dsn).await?;
        let store = Self { pool };
        store.init().await?;
        Ok(store)
    }

    async fn init(&self) -> Result<()> {
        for sql in [
            "CREATE TABLE IF NOT EXISTS bintier_user_tiers (\
                tier_id TEXT PRIMARY KEY, \
                name TEXT NOT NULL COLLATE NOCASE UNIQUE, \
                description TEXT NOT NULL DEFAULT '', \
                max_owned_rooms INTEGER NOT NULL CHECK(max_owned_rooms >= 0), \
                max_room_members INTEGER NOT NULL CHECK(max_room_members >= 1), \
                allow_all_server_groups INTEGER NOT NULL DEFAULT 1, \
                upload_bps INTEGER, \
                download_bps INTEGER, \
                quota_bytes INTEGER, \
                quota_period TEXT, \
                is_default INTEGER NOT NULL DEFAULT 0 CHECK(is_default IN (0,1)), \
                created_at INTEGER NOT NULL, \
                updated_at INTEGER NOT NULL)",
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_bintier_user_tiers_default \
                ON bintier_user_tiers(is_default) WHERE is_default = 1",
            "CREATE TABLE IF NOT EXISTS bintier_user_tiers_server_groups (\
                tier_id TEXT NOT NULL, \
                group_id TEXT NOT NULL, \
                PRIMARY KEY(tier_id, group_id))",
            "CREATE INDEX IF NOT EXISTS idx_bintier_user_tiers_sg_group \
                ON bintier_user_tiers_server_groups(group_id)",
            "CREATE TABLE IF NOT EXISTS bintier_user_tier_assignments (\
                user_id INTEGER PRIMARY KEY, \
                tier_id TEXT NOT NULL, \
                updated_at INTEGER NOT NULL, \
                updated_by INTEGER, \
                expires_at INTEGER)",
            "CREATE INDEX IF NOT EXISTS idx_bintier_user_tier_assignments_tier \
                ON bintier_user_tier_assignments(tier_id)",
        ] {
            sqlx::query(sql).execute(&self.pool).await?;
        }
        let has_expires_at: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('bintier_user_tier_assignments') \
             WHERE name = 'expires_at'",
        )
        .fetch_one(&self.pool)
        .await?;
        if has_expires_at == 0 {
            sqlx::query(
                "ALTER TABLE bintier_user_tier_assignments ADD COLUMN expires_at INTEGER",
            )
            .execute(&self.pool)
            .await?;
        }
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_bintier_user_tier_assignments_expires \
             ON bintier_user_tier_assignments(expires_at) \
             WHERE expires_at IS NOT NULL",
        )
        .execute(&self.pool)
        .await?;
        for (column, sql_type) in [
            ("upload_bps", "INTEGER"),
            ("download_bps", "INTEGER"),
            ("quota_bytes", "INTEGER"),
            ("quota_period", "TEXT"),
        ] {
            let exists: i64 = sqlx::query_scalar(&format!(
                "SELECT COUNT(*) FROM pragma_table_info('bintier_user_tiers') WHERE name = ?1"
            ))
            .bind(column)
            .fetch_one(&self.pool)
            .await?;
            if exists == 0 {
                sqlx::query(&format!(
                    "ALTER TABLE bintier_user_tiers ADD COLUMN {column} {sql_type}"
                ))
                .execute(&self.pool)
                .await?;
            }
        }

        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let tier_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bintier_user_tiers")
            .fetch_one(&mut *tx)
            .await?;
        if tier_count == 0 {
            let now = now_secs();
            for (tier_id, name, description, max_rooms, max_members, is_default) in [
                (
                    DEFAULT_TIER_ID,
                    "普通",
                    "默认等级，适合个人日常协作与常规组网。",
                    2_i64,
                    5_i64,
                    1_i64,
                ),
                (
                    "plus",
                    "Plus",
                    "面向高频协作，提供更高房间数量与成员规模。",
                    10,
                    20,
                    0,
                ),
                (
                    "pro",
                    "Pro",
                    "面向团队与专业场景，提供更高资源额度。",
                    50,
                    100,
                    0,
                ),
            ] {
                sqlx::query(
                    "INSERT INTO bintier_user_tiers \
                     (tier_id, name, description, max_owned_rooms, max_room_members, \
                      allow_all_server_groups, is_default, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?7)",
                )
                .bind(tier_id)
                .bind(name)
                .bind(description)
                .bind(max_rooms)
                .bind(max_members)
                .bind(is_default)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
        }
        // 历史用户和外部注册用户默认都属于「普通」。REPLACE 不会更改已有映射。
        sqlx::query(
            "INSERT OR IGNORE INTO bintier_user_tier_assignments \
             (user_id, tier_id, updated_at, updated_by, expires_at) \
             SELECT id, ?1, ?2, NULL, NULL FROM users",
        )
        .bind(DEFAULT_TIER_ID)
        .bind(now_secs())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn ensure_group_exists(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        group_id: &str,
    ) -> Result<()> {
        let exists: Option<String> = sqlx::query_scalar(
            "SELECT group_id FROM bintier_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&mut **tx)
        .await?;
        if exists.is_none() {
            return Err(UserTierError::Invalid(
                "选择的服务器组不存在，请刷新后重试".to_string(),
            ));
        }
        Ok(())
    }

    async fn ensure_unique_name(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        name: &str,
        excluding: Option<&str>,
    ) -> Result<()> {
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT tier_id FROM bintier_user_tiers \
             WHERE name = ?1 COLLATE NOCASE AND (?2 IS NULL OR tier_id <> ?2) LIMIT 1",
        )
        .bind(name)
        .bind(excluding)
        .fetch_optional(&mut **tx)
        .await?;
        if existing.is_some() {
            return Err(UserTierError::Conflict("等级名称已存在".to_string()));
        }
        Ok(())
    }

    async fn view_by_id(&self, tier_id: &str) -> Result<UserTierView> {
        let row = sqlx::query(
            "SELECT t.tier_id, t.name, t.description, t.max_owned_rooms, \
                    t.max_room_members, t.allow_all_server_groups, t.is_default, \
                    t.upload_bps, t.download_bps, t.quota_bytes, t.quota_period, \
                    t.created_at, t.updated_at, \
                    (SELECT COUNT(*) FROM bintier_user_tier_assignments a \
                     WHERE a.tier_id = t.tier_id \
                       AND (a.expires_at IS NULL OR a.expires_at > ?2)) AS user_count \
             FROM bintier_user_tiers t WHERE t.tier_id = ?1",
        )
        .bind(tier_id)
        .bind(now_secs())
        .fetch_optional(&self.pool)
        .await?
        .ok_or(UserTierError::NotFound("用户等级不存在"))?;
        let allow_all: i64 = row.get("allow_all_server_groups");
        let quota_period: Option<String> = row.get("quota_period");
        let quota_period = quota_period
            .as_deref()
            .map(|value| match value {
                "daily" => Ok(TrafficPeriod::Daily),
                "monthly" => Ok(TrafficPeriod::Monthly),
                _ => Err(UserTierError::Invalid(
                    "等级包含未知的流量额度周期".to_string(),
                )),
            })
            .transpose()?;
        let group_ids = if allow_all != 0 {
            Vec::new()
        } else {
            sqlx::query_scalar(
                "SELECT sg.group_id FROM bintier_user_tiers_server_groups sg \
                 JOIN bintier_server_groups g ON g.group_id = sg.group_id \
                 WHERE sg.tier_id = ?1 ORDER BY g.name COLLATE NOCASE, sg.group_id",
            )
            .bind(tier_id)
            .fetch_all(&self.pool)
            .await?
        };
        Ok(UserTierView {
            tier_id: row.get("tier_id"),
            name: row.get("name"),
            description: row.get("description"),
            max_owned_rooms: row.get("max_owned_rooms"),
            max_room_members: row.get("max_room_members"),
            allow_all_server_groups: allow_all != 0,
            server_group_ids: group_ids,
            upload_bps: row.get::<Option<i64>, _>("upload_bps").map(|v| v as u64),
            download_bps: row
                .get::<Option<i64>, _>("download_bps")
                .map(|v| v as u64),
            quota_bytes: row
                .get::<Option<i64>, _>("quota_bytes")
                .map(|v| v as u64),
            quota_period,
            over_quota: OverQuotaPolicy::Block,
            is_default: row.get::<i64, _>("is_default") != 0,
            user_count: row.get("user_count"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
    }

    pub async fn list_tiers(&self) -> Result<Vec<UserTierView>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT tier_id FROM bintier_user_tiers \
             ORDER BY is_default DESC, created_at, name COLLATE NOCASE",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut tiers = Vec::with_capacity(ids.len());
        for id in ids {
            tiers.push(self.view_by_id(&id).await?);
        }
        Ok(tiers)
    }

    pub async fn tier(&self, tier_id: &str) -> Result<UserTierView> {
        self.view_by_id(tier_id).await
    }

    pub async fn create_tier(&self, input: &UserTierInput) -> Result<UserTierView> {
        let name = normalize_name(&input.name)?;
        let description = normalize_description(&input.description)?;
        validate_limits(input)?;
        let group_ids = if input.allow_all_server_groups {
            Vec::new()
        } else {
            normalized_group_ids(&input.server_group_ids)?
        };
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        self.ensure_unique_name(&mut tx, &name, None).await?;
        if !input.allow_all_server_groups {
            for group_id in &group_ids {
                self.ensure_group_exists(&mut tx, group_id).await?;
            }
        }
        let tier_id = format!("tier_{}", uuid::Uuid::new_v4().simple());
        let now = now_secs();
        sqlx::query(
            "INSERT INTO bintier_user_tiers \
             (tier_id, name, description, max_owned_rooms, max_room_members, \
              allow_all_server_groups, upload_bps, download_bps, quota_bytes, \
              quota_period, is_default, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11, ?11)",
        )
        .bind(&tier_id)
        .bind(&name)
        .bind(&description)
        .bind(input.max_owned_rooms)
        .bind(input.max_room_members)
        .bind(if input.allow_all_server_groups { 1 } else { 0 })
        .bind(input.upload_bps.map(|v| v as i64))
        .bind(input.download_bps.map(|v| v as i64))
        .bind(input.quota_bytes.map(|v| v as i64))
        .bind(input.quota_period.map(period_to_db))
        .bind(now)
        .execute(&mut *tx)
        .await?;
        for group_id in &group_ids {
            sqlx::query(
                "INSERT INTO bintier_user_tiers_server_groups(tier_id, group_id) \
                 VALUES (?1, ?2)",
            )
            .bind(&tier_id)
            .bind(group_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.view_by_id(&tier_id).await
    }

    pub async fn update_tier(&self, tier_id: &str, input: &UserTierInput) -> Result<UserTierView> {
        let name = normalize_name(&input.name)?;
        let description = normalize_description(&input.description)?;
        validate_limits(input)?;
        let group_ids = if input.allow_all_server_groups {
            Vec::new()
        } else {
            normalized_group_ids(&input.server_group_ids)?
        };
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let exists: Option<String> =
            sqlx::query_scalar("SELECT tier_id FROM bintier_user_tiers WHERE tier_id = ?1")
                .bind(tier_id)
                .fetch_optional(&mut *tx)
                .await?;
        if exists.is_none() {
            tx.rollback().await?;
            return Err(UserTierError::NotFound("用户等级不存在"));
        }
        self.ensure_unique_name(&mut tx, &name, Some(tier_id))
            .await?;
        if !input.allow_all_server_groups {
            for group_id in &group_ids {
                self.ensure_group_exists(&mut tx, group_id).await?;
            }
        }
        sqlx::query(
            "UPDATE bintier_user_tiers SET name = ?2, description = ?3, \
                max_owned_rooms = ?4, max_room_members = ?5, \
                allow_all_server_groups = ?6, upload_bps = ?7, download_bps = ?8, \
                quota_bytes = ?9, quota_period = ?10, updated_at = ?11 \
             WHERE tier_id = ?1",
        )
        .bind(tier_id)
        .bind(&name)
        .bind(&description)
        .bind(input.max_owned_rooms)
        .bind(input.max_room_members)
        .bind(if input.allow_all_server_groups { 1 } else { 0 })
        .bind(input.upload_bps.map(|v| v as i64))
        .bind(input.download_bps.map(|v| v as i64))
        .bind(input.quota_bytes.map(|v| v as i64))
        .bind(input.quota_period.map(period_to_db))
        .bind(now_secs())
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM bintier_user_tiers_server_groups WHERE tier_id = ?1")
            .bind(tier_id)
            .execute(&mut *tx)
            .await?;
        for group_id in &group_ids {
            sqlx::query(
                "INSERT INTO bintier_user_tiers_server_groups(tier_id, group_id) \
                 VALUES (?1, ?2)",
            )
            .bind(tier_id)
            .bind(group_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.view_by_id(tier_id).await
    }

    pub async fn delete_tier(&self, tier_id: &str) -> Result<()> {
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let default_id: Option<String> = sqlx::query_scalar(
            "SELECT tier_id FROM bintier_user_tiers WHERE is_default = 1 LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(default_id) = default_id else {
            tx.rollback().await?;
            return Err(UserTierError::NotFound("默认用户等级不存在"));
        };
        sqlx::query(
            "UPDATE bintier_user_tier_assignments \
             SET tier_id = ?1, expires_at = NULL, updated_at = ?2, updated_by = NULL \
             WHERE tier_id = ?3 AND expires_at IS NOT NULL AND expires_at <= ?2",
        )
        .bind(&default_id)
        .bind(now_secs())
        .bind(tier_id)
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query(
            "SELECT is_default, \
                    (SELECT COUNT(*) FROM bintier_user_tier_assignments a \
                     WHERE a.tier_id = t.tier_id) AS user_count \
             FROM bintier_user_tiers t WHERE tier_id = ?1",
        )
        .bind(tier_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.rollback().await?;
            return Err(UserTierError::NotFound("用户等级不存在"));
        };
        if row.get::<i64, _>("is_default") != 0 {
            tx.rollback().await?;
            return Err(UserTierError::Conflict(
                "默认等级不能删除，请先将其他等级设为账号归属".to_string(),
            ));
        }
        if row.get::<i64, _>("user_count") > 0 {
            tx.rollback().await?;
            return Err(UserTierError::Conflict(
                "仍有账号属于该等级，请先调整这些账号的等级".to_string(),
            ));
        }
        sqlx::query("DELETE FROM bintier_user_tiers_server_groups WHERE tier_id = ?1")
            .bind(tier_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM bintier_user_tiers WHERE tier_id = ?1")
            .bind(tier_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn ensure_user_default(&self, user_id: i64, actor_id: Option<i64>) -> Result<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO bintier_user_tier_assignments \
             (user_id, tier_id, updated_at, updated_by, expires_at) \
             VALUES (?1, ?2, ?3, ?4, NULL)",
        )
        .bind(user_id)
        .bind(DEFAULT_TIER_ID)
        .bind(now_secs())
        .bind(actor_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn assign_user(
        &self,
        user_id: i64,
        tier_id: &str,
        actor_id: i64,
    ) -> Result<()> {
        self.assign_user_for(user_id, tier_id, actor_id, None)
            .await
            .map(|_| ())
    }

    /// 设置用户等级。`duration_seconds` 为 `None` 表示永久；默认等级不可设置有效期。
    pub async fn assign_user_for(
        &self,
        user_id: i64,
        tier_id: &str,
        actor_id: i64,
        duration_seconds: Option<i64>,
    ) -> Result<Option<i64>> {
        if let Some(seconds) = duration_seconds {
            if !(1..=MAX_TIER_DURATION_SECS).contains(&seconds) {
                return Err(UserTierError::Invalid(
                    "等级持续时间必须在 1 秒到 10 年之间".to_string(),
                ));
            }
        }
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        let is_default: Option<i64> = sqlx::query_scalar(
            "SELECT is_default FROM bintier_user_tiers WHERE tier_id = ?1",
        )
        .bind(tier_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(is_default) = is_default else {
            tx.rollback().await?;
            return Err(UserTierError::NotFound("用户等级不存在"));
        };
        if is_default != 0 && duration_seconds.is_some() {
            tx.rollback().await?;
            return Err(UserTierError::Invalid(
                "默认等级不支持设置有效期".to_string(),
            ));
        }
        let now = now_secs();
        let expires_at = duration_seconds.map(|seconds| now.saturating_add(seconds));
        sqlx::query(
            "INSERT INTO bintier_user_tier_assignments \
             (user_id, tier_id, updated_at, updated_by, expires_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(user_id) DO UPDATE SET tier_id = excluded.tier_id, \
               updated_at = excluded.updated_at, updated_by = excluded.updated_by, \
               expires_at = excluded.expires_at",
        )
        .bind(user_id)
        .bind(tier_id)
        .bind(now)
        .bind(actor_id)
        .bind(expires_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(expires_at)
    }

    async fn default_tier_id(&self) -> Result<String> {
        sqlx::query_scalar("SELECT tier_id FROM bintier_user_tiers WHERE is_default = 1 LIMIT 1")
            .fetch_optional(&self.pool)
            .await?
            .ok_or(UserTierError::NotFound("默认用户等级不存在"))
    }

    pub async fn tier_id_for_user(&self, user_id: i64) -> Result<String> {
        let assigned: Option<(String, Option<i64>)> = sqlx::query_as(
            "SELECT a.tier_id, a.expires_at FROM bintier_user_tier_assignments a \
             JOIN bintier_user_tiers t ON t.tier_id = a.tier_id \
             WHERE a.user_id = ?1",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        if let Some((id, expires_at)) = assigned {
            if expires_at.map(|expires| expires > now_secs()).unwrap_or(true) {
                return Ok(id);
            }
        }
        self.default_tier_id().await
    }

    /// 返回当前实际生效的等级与有效期。已到期但尚未被后台任务落库的记录
    /// 也会立即按默认等级返回，避免权限判断出现时间窗口。
    pub async fn tier_state_for_user(&self, user_id: i64) -> Result<UserTierState> {
        let assigned: Option<(String, Option<i64>)> = sqlx::query_as(
            "SELECT a.tier_id, a.expires_at FROM bintier_user_tier_assignments a \
             JOIN bintier_user_tiers t ON t.tier_id = a.tier_id \
             WHERE a.user_id = ?1",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        if let Some((tier_id, expires_at)) = assigned {
            if expires_at.map(|expires| expires > now_secs()).unwrap_or(true) {
                return Ok(UserTierState {
                    tier: self.view_by_id(&tier_id).await?,
                    expires_at,
                });
            }
        }
        let default_id = self.default_tier_id().await?;
        Ok(UserTierState {
            tier: self.view_by_id(&default_id).await?,
            expires_at: None,
        })
    }

    pub async fn tier_for_user(&self, user_id: i64) -> Result<UserTierView> {
        Ok(self.tier_state_for_user(user_id).await?.tier)
    }

    /// `None` 表示允许全部服务器组；`Some([])` 表示明确不允许任何服务器组。
    pub async fn allowed_server_group_ids(&self, user_id: i64) -> Result<Option<Vec<String>>> {
        let tier = self.tier_for_user(user_id).await?;
        if tier.allow_all_server_groups {
            return Ok(None);
        }
        Ok(Some(tier.server_group_ids))
    }

    pub async fn can_use_server_group(
        &self,
        user_id: i64,
        group_id: &str,
    ) -> Result<bool> {
        Ok(match self.allowed_server_group_ids(user_id).await? {
            None => true,
            Some(allowed) => allowed.iter().any(|id| id == group_id),
        })
    }

    pub async fn max_room_members_for_user(&self, user_id: i64) -> Result<i64> {
        Ok(self.tier_for_user(user_id).await?.max_room_members)
    }

    pub async fn max_owned_rooms_for_user(&self, user_id: i64) -> Result<i64> {
        Ok(self.tier_for_user(user_id).await?.max_owned_rooms)
    }

    pub async fn traffic_entitlement_for_user(
        &self,
        user_id: i64,
    ) -> Result<Option<TrafficEntitlement>> {
        Ok(self.tier_for_user(user_id).await?.traffic_entitlement())
    }

    pub async fn owned_network_ids(&self, user_id: i64) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT id FROM networks WHERE user_id = ?1 ORDER BY id",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn room_owner_user_ids(&self) -> Result<Vec<i64>> {
        Ok(sqlx::query_scalar(
            "SELECT DISTINCT user_id FROM networks WHERE user_id IS NOT NULL ORDER BY user_id",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn user_ids_for_tier(&self, tier_id: &str) -> Result<Vec<i64>> {
        let is_default: Option<i64> =
            sqlx::query_scalar("SELECT is_default FROM bintier_user_tiers WHERE tier_id = ?1")
                .bind(tier_id)
                .fetch_optional(&self.pool)
                .await?;
        if is_default == Some(1) {
            return Ok(sqlx::query_scalar("SELECT id FROM users ORDER BY id")
                .fetch_all(&self.pool)
                .await?);
        }
        Ok(sqlx::query_scalar(
            "SELECT user_id FROM bintier_user_tier_assignments \
             WHERE tier_id = ?1 AND (expires_at IS NULL OR expires_at > ?2)",
        )
        .bind(tier_id)
        .bind(now_secs())
        .fetch_all(&self.pool)
        .await?)
    }

    /// 将已到期的限时等级原子地退回默认等级，供后台定时任务调用。
    /// 返回实际发生转换的账号；重复调用不会重复返回。
    pub async fn expire_due_assignments(&self) -> Result<Vec<ExpiredTierAssignment>> {
        let default_id = self.default_tier_id().await?;
        let default_name: String =
            sqlx::query_scalar("SELECT name FROM bintier_user_tiers WHERE tier_id = ?1")
                .bind(&default_id)
                .fetch_one(&self.pool)
                .await?;
        let mut expired = Vec::new();
        loop {
            let now = now_secs();
            let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
            let rows = sqlx::query(
                "SELECT a.user_id, a.tier_id, t.name AS previous_tier_name, \
                        u.username \
                 FROM bintier_user_tier_assignments a \
                 JOIN bintier_user_tiers t ON t.tier_id = a.tier_id \
                 LEFT JOIN users u ON u.id = a.user_id \
                 WHERE a.expires_at IS NOT NULL AND a.expires_at <= ?1 \
                 ORDER BY a.user_id LIMIT 500",
            )
            .bind(now)
            .fetch_all(&mut *tx)
            .await?;
            let fetched = rows.len();
            if fetched == 0 {
                tx.commit().await?;
                break;
            }
            for row in rows {
                let user_id: i64 = row.get("user_id");
                let previous_tier_id: String = row.get("tier_id");
                let previous_tier_name: String = row.get("previous_tier_name");
                let username: Option<String> = row.get("username");
                let changed = sqlx::query(
                    "UPDATE bintier_user_tier_assignments \
                     SET tier_id = ?1, expires_at = NULL, updated_at = ?2, updated_by = NULL \
                     WHERE user_id = ?3 AND expires_at IS NOT NULL AND expires_at <= ?2",
                )
                .bind(&default_id)
                .bind(now)
                .bind(user_id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if changed > 0 && previous_tier_id != default_id {
                    expired.push(ExpiredTierAssignment {
                        user_id,
                        username,
                        previous_tier_id,
                        previous_tier_name,
                        new_tier_name: default_name.clone(),
                    });
                }
            }
            tx.commit().await?;
            if fetched < 500 {
                break;
            }
        }
        Ok(expired)
    }

    pub async fn remove_server_group(&self, group_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM bintier_user_tiers_server_groups WHERE group_id = ?1")
            .bind(group_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn store() -> (UserTierStore, SqlitePool, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "bintier-user-tiers-{}.db",
            uuid::Uuid::new_v4()
        ));
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)",
            "CREATE TABLE bintier_server_groups (group_id TEXT PRIMARY KEY, name TEXT)",
            "INSERT INTO bintier_server_groups VALUES ('cn', '华南节点'), ('us', '北美节点')",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        let store = UserTierStore::open(path.to_str().unwrap()).await.unwrap();
        (store, pool, path)
    }

    #[tokio::test]
    async fn opening_seeds_three_tiers_and_existing_users_are_normal() {
        let (store, pool, path) = store().await;
        let tiers = store.list_tiers().await.unwrap();
        assert_eq!(
            tiers.iter().map(|tier| tier.name.as_str()).collect::<Vec<_>>(),
            vec!["普通", "Plus", "Pro"]
        );
        assert!(tiers[0].is_default);
        assert_eq!(tiers[0].tier_id, DEFAULT_TIER_ID);
        assert_eq!(tiers[0].max_owned_rooms, 2);
        assert_eq!(tiers[0].max_room_members, 5);

        sqlx::query("INSERT INTO users VALUES (42, 'late')")
            .execute(&pool)
            .await
            .unwrap();
        let tier = store.tier_for_user(42).await.unwrap();
        assert_eq!(tier.tier_id, DEFAULT_TIER_ID);
        store.ensure_user_default(42, None).await.unwrap();
        assert_eq!(
            store.tier_id_for_user(42).await.unwrap(),
            DEFAULT_TIER_ID
        );

        drop(store);
        drop(pool);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn custom_tiers_validate_limits_groups_and_assignment() {
        let (store, pool, path) = store().await;
        sqlx::query("INSERT INTO users VALUES (1, 'alice'), (2, 'bob')")
            .execute(&pool)
            .await
            .unwrap();
        let input = UserTierInput {
            name: "团队".to_string(),
            description: "指定服务器组".to_string(),
            max_owned_rooms: 8,
            max_room_members: 12,
            allow_all_server_groups: false,
            server_group_ids: vec!["cn".to_string(), "cn".to_string()],
            upload_bps: None,
            download_bps: None,
            quota_bytes: None,
            quota_period: None,
        };
        let created = store.create_tier(&input).await.unwrap();
        assert_eq!(created.server_group_ids, vec!["cn"]);
        assert_eq!(created.max_room_members, 12);
        assert!(matches!(
            store
                .create_tier(&UserTierInput {
                    name: "团队".to_string(),
                    ..input.clone()
                })
                .await,
            Err(UserTierError::Conflict(_))
        ));

        store.assign_user(1, &created.tier_id, 99).await.unwrap();
        let tier = store.tier_for_user(1).await.unwrap();
        assert_eq!(tier.tier_id, created.tier_id);
        assert!(store.can_use_server_group(1, "cn").await.unwrap());
        assert!(!store.can_use_server_group(1, "us").await.unwrap());
        assert!(store.can_use_server_group(2, "us").await.unwrap());

        assert!(matches!(
            store.delete_tier(&created.tier_id).await,
            Err(UserTierError::Conflict(_))
        ));
        store.assign_user(1, DEFAULT_TIER_ID, 99).await.unwrap();
        store.delete_tier(&created.tier_id).await.unwrap();
        assert!(matches!(
            store.delete_tier(DEFAULT_TIER_ID).await,
            Err(UserTierError::Conflict(_))
        ));

        let no_groups = store
            .create_tier(&UserTierInput {
                name: "受限".to_string(),
                description: String::new(),
                max_owned_rooms: 0,
                max_room_members: 1,
                allow_all_server_groups: false,
                server_group_ids: Vec::new(),
                upload_bps: None,
                download_bps: None,
                quota_bytes: None,
                quota_period: None,
            })
            .await
            .unwrap();
        assert_eq!(
            store.allowed_server_group_ids(2).await.unwrap(),
            None
        );
        store.assign_user(2, &no_groups.tier_id, 99).await.unwrap();
        assert_eq!(
            store.allowed_server_group_ids(2).await.unwrap(),
            Some(Vec::new())
        );
        assert!(!store.can_use_server_group(2, "cn").await.unwrap());

        assert!(matches!(
            store
                .create_tier(&UserTierInput {
                    name: "错误成员上限".to_string(),
                    description: String::new(),
                    max_owned_rooms: 1,
                    max_room_members: 0,
                    allow_all_server_groups: true,
                    server_group_ids: Vec::new(),
                    upload_bps: None,
                    download_bps: None,
                    quota_bytes: None,
                    quota_period: None,
                })
                .await,
            Err(UserTierError::Invalid(_))
        ));
        assert!(matches!(
            store
                .create_tier(&UserTierInput {
                    name: "错误服务器组".to_string(),
                    description: String::new(),
                    max_owned_rooms: 1,
                    max_room_members: 1,
                    allow_all_server_groups: false,
                    server_group_ids: vec!["missing".to_string()],
                    upload_bps: None,
                    download_bps: None,
                    quota_bytes: None,
                    quota_period: None,
                })
                .await,
            Err(UserTierError::Invalid(_))
        ));

        drop(store);
        drop(pool);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn timed_tiers_expire_to_normal_and_sweep_is_idempotent() {
        let (store, pool, path) = store().await;
        sqlx::query("INSERT INTO users VALUES (7, 'temporary')")
            .execute(&pool)
            .await
            .unwrap();
        let plus = store
            .create_tier(&UserTierInput {
                name: "限时 Plus".to_string(),
                description: String::new(),
                max_owned_rooms: 20,
                max_room_members: 30,
                allow_all_server_groups: true,
                server_group_ids: Vec::new(),
                upload_bps: None,
                download_bps: None,
                quota_bytes: None,
                quota_period: None,
            })
            .await
            .unwrap();

        let expires_at = store
            .assign_user_for(7, &plus.tier_id, 99, Some(3600))
            .await
            .unwrap()
            .unwrap();
        assert!(expires_at > now_secs());
        let active = store.tier_state_for_user(7).await.unwrap();
        assert_eq!(active.tier.tier_id, plus.tier_id);
        assert_eq!(active.expires_at, Some(expires_at));
        assert_eq!(
            store.max_room_members_for_user(7).await.unwrap(),
            30
        );

        sqlx::query(
            "UPDATE bintier_user_tier_assignments SET expires_at = ?1 WHERE user_id = 7",
        )
        .bind(now_secs() - 1)
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            store.tier_id_for_user(7).await.unwrap(),
            DEFAULT_TIER_ID
        );
        let effective = store.tier_state_for_user(7).await.unwrap();
        assert_eq!(effective.tier.tier_id, DEFAULT_TIER_ID);
        assert_eq!(effective.expires_at, None);
        assert_eq!(
            store.max_room_members_for_user(7).await.unwrap(),
            5
        );

        let swept = store.expire_due_assignments().await.unwrap();
        assert_eq!(swept.len(), 1);
        assert_eq!(swept[0].user_id, 7);
        assert_eq!(swept[0].username.as_deref(), Some("temporary"));
        assert_eq!(swept[0].previous_tier_id, plus.tier_id);
        assert_eq!(swept[0].new_tier_name, "普通");
        let (assigned, expiry): (String, Option<i64>) = sqlx::query_as(
            "SELECT tier_id, expires_at FROM bintier_user_tier_assignments WHERE user_id = 7",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(assigned, DEFAULT_TIER_ID);
        assert_eq!(expiry, None);
        assert!(store.expire_due_assignments().await.unwrap().is_empty());

        assert!(matches!(
            store.assign_user_for(7, &plus.tier_id, 99, Some(0)).await,
            Err(UserTierError::Invalid(_))
        ));
        assert!(matches!(
            store
                .assign_user_for(7, &plus.tier_id, 99, Some(MAX_TIER_DURATION_SECS + 1))
                .await,
            Err(UserTierError::Invalid(_))
        ));
        assert!(matches!(
            store
                .assign_user_for(7, DEFAULT_TIER_ID, 99, Some(60))
                .await,
            Err(UserTierError::Invalid(_))
        ));

        drop(store);
        drop(pool);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn legacy_assignment_table_gets_expiry_column_without_losing_rows() {
        let path = std::env::temp_dir().join(format!(
            "bintier-user-tiers-legacy-{}.db",
            uuid::Uuid::new_v4()
        ));
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)",
            "CREATE TABLE bintier_server_groups (group_id TEXT PRIMARY KEY, name TEXT)",
            "CREATE TABLE bintier_user_tier_assignments (\
                user_id INTEGER PRIMARY KEY, tier_id TEXT NOT NULL, \
                updated_at INTEGER NOT NULL, updated_by INTEGER)",
            "INSERT INTO users VALUES (1, 'legacy')",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        drop(pool);

        let store = UserTierStore::open(path.to_str().unwrap()).await.unwrap();
        let plus = store
            .create_tier(&UserTierInput {
                name: "历史 Plus".to_string(),
                description: String::new(),
                max_owned_rooms: 3,
                max_room_members: 4,
                allow_all_server_groups: true,
                server_group_ids: Vec::new(),
                upload_bps: None,
                download_bps: None,
                quota_bytes: None,
                quota_period: None,
            })
            .await
            .unwrap();
        store.assign_user(1, &plus.tier_id, 1).await.unwrap();
        let state = store.tier_state_for_user(1).await.unwrap();
        assert_eq!(state.tier.tier_id, plus.tier_id);
        assert_eq!(state.expires_at, None);
        drop(store);
        let _ = std::fs::remove_file(path);
    }
}
