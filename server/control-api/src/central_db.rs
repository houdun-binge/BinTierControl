//! 房间数据的只读视图：直接查官方 easytier-web 的 `et.db`。
//!
//! 官方 REST 严格按 `user_id` 做租户隔离，管理员并不具备跨租户读权限，
//! 而我们又不能在平台侧保存用户明文口令去代用户登录。因此读路径统一走这里：
//! 普通用户只看到自己的行，管理员看全部。

use std::collections::HashMap;

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

#[derive(Debug, thiserror::Error)]
pub enum CentralDbError {
    #[error("数据库错误：{0}")]
    Db(#[from] sqlx::Error),
    #[error("房间不存在")]
    NotFound,
}

type Result<T> = std::result::Result<T, CentralDbError>;

fn device_from_row(r: &sqlx::sqlite::SqliteRow) -> DeviceInfo {
    let raw_os: String = r.get("device_os");
    DeviceInfo {
        user_id: r.get("user_id"),
        machine_id: r.get("machine_id"),
        hostname: r.get("hostname"),
        alias: Option::<String>::from(r.get::<String, _>("alias")).filter(|s| !s.is_empty()),
        version: r.get("easytier_version"),
        os: os_display(&raw_os),
        last_seen_time: r.get("last_seen_time"),
    }
}

/// `devices.device_os` 是官方序列化的 `{os_type, version, distribution}` JSON。
pub(crate) fn os_display(raw: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return raw.to_string();
    };
    let dist = v.get("distribution").and_then(Value::as_str).unwrap_or("");
    let ver = v.get("version").and_then(Value::as_str).unwrap_or("");
    let os_type = v.get("os_type").and_then(Value::as_str).unwrap_or("");
    match (dist.is_empty(), ver.is_empty()) {
        (false, false) => format!("{dist} {ver}"),
        (false, true) => dist.to_string(),
        (true, false) => ver.to_string(),
        (true, true) => os_type.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub user_id: i64,
    pub machine_id: String,
    pub hostname: String,
    pub alias: Option<String>,
    pub version: String,
    pub os: String,
    pub last_seen_time: String,
}

/// 设备参与的房间（只含展示字段）。
#[derive(Debug, Clone, Serialize)]
pub struct DeviceRoom {
    pub network_id: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub virtual_ipv4: Option<String>,
    /// `member`（自己加入）或 `shared`（好友共享 / 邀请加入）。
    pub kind: String,
}

/// 在线成员聚合的数据库行。`machine_id` 只供 API 脱敏为不可逆引用，
/// 不得直接序列化或返回给管理台。
#[derive(Debug, Clone)]
pub struct OnlineMemberRow {
    pub user_id: i64,
    pub network_id: String,
    pub room_name: String,
    pub owner_username: String,
    pub machine_id: String,
    pub display_name: String,
    pub version: Option<String>,
    pub os: Option<String>,
    pub last_seen_time: Option<String>,
}

pub struct CentralDb {
    pool: SqlitePool,
}

impl CentralDb {
    pub async fn open(db_path: &str) -> Result<Self> {
        let dsn = format!("sqlite://{db_path}?mode=rwc");
        let pool = SqlitePool::connect(&dsn).await?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// 服务器节点（设备）列表：注册过中心的机器，含离线记录。
    /// `viewer` 为 `None` 表示管理员视角（全部用户）。
    pub async fn devices(&self, viewer: Option<i64>) -> Result<Vec<DeviceInfo>> {
        let rows = sqlx::query(
            "SELECT user_id, machine_id, hostname, alias, easytier_version, \
                    device_os, client_url, last_seen_time \
             FROM devices \
             WHERE (?1 IS NULL OR user_id = ?1) \
             ORDER BY user_id, hostname, machine_id",
        )
        .bind(viewer)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|r| device_from_row(&r)).collect())
    }

    /// 按账号 + machine_id 查设备。客户端接口一律用这个，避免跨租户命中。
    pub async fn find_device_for_user(
        &self,
        user_id: i64,
        machine_id: &str,
    ) -> Result<Option<DeviceInfo>> {
        let row = sqlx::query(
            "SELECT user_id, machine_id, hostname, alias, easytier_version, \
                    device_os, client_url, last_seen_time \
             FROM devices WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(device_from_row))
    }

    /// 每台设备通过官方成员关系加入的房间。
    pub async fn device_rooms(&self, user_id: i64) -> Result<HashMap<String, Vec<DeviceRoom>>> {
        let rows = sqlx::query(
            "SELECT m.device_id, m.network_id, n.display_name, \
                    COALESCE(NULLIF(m.virtual_ipv4, ''), m.allocated_ipv4) AS ip \
             FROM network_members m \
             JOIN networks n ON n.user_id = m.user_id AND n.id = m.network_id \
             WHERE m.user_id = ?1 \
             ORDER BY n.display_name, m.network_id",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out: HashMap<String, Vec<DeviceRoom>> = HashMap::new();
        for row in rows {
            out.entry(row.get("device_id"))
                .or_default()
                .push(DeviceRoom {
                    network_id: row.get("network_id"),
                    display_name: row.get("display_name"),
                    virtual_ipv4: row.get::<Option<String>, _>("ip"),
                    kind: "member".to_string(),
                });
        }
        Ok(out)
    }

    /// 按 machine_id 查设备（不区分用户），用于权限判断。
    #[allow(dead_code)]
    pub async fn find_device(&self, machine_id: &str) -> Result<Option<DeviceInfo>> {
        let row = sqlx::query(
            "SELECT user_id, machine_id, hostname, alias, easytier_version, \
                    device_os, client_url, last_seen_time \
             FROM devices WHERE machine_id = ?1 \
             ORDER BY last_seen_time DESC LIMIT 1",
        )
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(device_from_row))
    }

    /// 用户创建的房间数量（管理台用户页用于提示禁用影响）。
    pub async fn owned_room_count(&self, user_id: i64) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT COUNT(*) FROM networks WHERE user_id = ?1")
            .bind(user_id)
            .fetch_one(&self.pool)
            .await?)
    }

    /// 当前可见房间中处于真实在线状态的官方成员。
    ///
    /// 与房间列表的 `online_member_count` 使用同一组 `network_members` 和
    /// 在线设备集合，因此总览数字与下钻列表严格一致；待确认申请及只读共享
    /// 不在官方成员表中，不会进入结果。
    pub async fn online_members(
        &self,
        viewer: Option<i64>,
        online_devices: &std::collections::HashSet<String>,
    ) -> Result<Vec<OnlineMemberRow>> {
        let rows = sqlx::query(
            "SELECT n.user_id, n.id AS network_id, n.display_name AS room_name, \
                    u.username AS owner_username, m.device_id, m.hostname_override, \
                    d.hostname AS device_hostname, d.alias AS device_alias, \
                    d.easytier_version, d.device_os, d.last_seen_time \
             FROM network_members m \
             JOIN networks n ON n.user_id = m.user_id AND n.id = m.network_id \
             JOIN users u ON u.id = n.user_id \
             LEFT JOIN devices d \
               ON d.user_id = n.user_id AND d.machine_id = m.device_id \
             WHERE (?1 IS NULL OR n.user_id = ?1) \
             ORDER BY n.display_name COLLATE NOCASE, n.id, m.create_time, m.id",
        )
        .bind(viewer)
        .fetch_all(&self.pool)
        .await?;
        let mut members = Vec::new();
        for row in rows {
            let machine_id: String = row.get("device_id");
            if !online_devices.contains(&machine_id) {
                continue;
            }
            let nonempty = |value: Option<String>| {
                value
                    .map(|text| text.trim().to_string())
                    .filter(|text| !text.is_empty())
            };
            let display_name = nonempty(row.get("hostname_override"))
                .or_else(|| nonempty(row.get("device_alias")))
                .or_else(|| nonempty(row.get("device_hostname")))
                .unwrap_or_else(|| "未命名成员".to_string());
            let raw_os: Option<String> = row.get("device_os");
            let os = raw_os
                .and_then(|raw| {
                    let display = os_display(&raw);
                    (!display.trim().is_empty()).then_some(display)
                });
            let version = nonempty(row.get("easytier_version"));
            let last_seen_time = nonempty(row.get("last_seen_time"));
            members.push(OnlineMemberRow {
                user_id: row.get("user_id"),
                network_id: row.get("network_id"),
                room_name: row.get("room_name"),
                owner_username: row.get("owner_username"),
                machine_id,
                display_name,
                version,
                os,
                last_seen_time,
            });
        }
        Ok(members)
    }

    /// 房间列表。`viewer` 为 `None` 表示管理员视角（全部用户）。
    pub async fn list_networks(
        &self,
        viewer: Option<i64>,
        online_devices: &std::collections::HashSet<String>,
    ) -> Result<Value> {
        let rows = sqlx::query(
            "SELECT user_id, id, display_name, network_name, networking_method, \
                    virtual_cidr, secure_mode, create_time \
             FROM networks \
             WHERE (?1 IS NULL OR user_id = ?1) \
             ORDER BY create_time, id",
        )
        .bind(viewer)
        .fetch_all(&self.pool)
        .await?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let user_id: i64 = r.get("user_id");
            let id: String = r.get("id");
            let (member_count, online_count) =
                self.member_counts(user_id, &id, online_devices).await?;
            out.push(json!({
                "user_id": user_id,
                "network_id": id,
                "display_name": r.get::<String, _>("display_name"),
                "network_name": r.get::<String, _>("network_name"),
                "networking_method": r.get::<String, _>("networking_method"),
                "virtual_cidr": r.get::<Option<String>, _>("virtual_cidr"),
                "secure_mode": r.get::<i64, _>("secure_mode") != 0,
                "member_count": member_count,
                "online_member_count": online_count,
            }));
        }
        Ok(json!({"networks": out}))
    }

    /// 房间详情。管理员可看任意房间。
    pub async fn get_network(
        &self,
        viewer: Option<i64>,
        network_id: &str,
        online_devices: &std::collections::HashSet<String>,
    ) -> Result<Value> {
        let owner = self.network_owner(viewer, network_id).await?;
        let row = sqlx::query(
            "SELECT id, display_name, network_name, networking_method, virtual_cidr, \
                    secure_mode, peer_urls, create_time \
             FROM networks WHERE user_id = ?1 AND id = ?2",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(CentralDbError::NotFound)?;
        let (member_count, online_count) =
            self.member_counts(owner, network_id, online_devices).await?;
        let peer_urls: Vec<String> =
            serde_json::from_str(&row.get::<String, _>("peer_urls")).unwrap_or_default();
        Ok(json!({
            "user_id": owner,
            "network_id": row.get::<String, _>("id"),
            "display_name": row.get::<String, _>("display_name"),
            "network_name": row.get::<String, _>("network_name"),
            "networking_method": row.get::<String, _>("networking_method"),
            "virtual_cidr": row.get::<Option<String>, _>("virtual_cidr"),
            "peer_urls": peer_urls,
            "secure_mode": row.get::<i64, _>("secure_mode") != 0,
            "member_count": member_count,
            "online_member_count": online_count,
        }))
    }

    /// 客户端房间列表：只含展示字段，并标注当前设备是否已加入。
    ///
    /// 客户端永远是「本人视角」：即使账号是管理员，也只列自己创建的房间，
    /// 避免把管理台的跨租户视野带进客户端。
    pub async fn client_rooms(
        &self,
        user_id: i64,
        machine_id: &str,
        online_devices: &std::collections::HashSet<String>,
    ) -> Result<Value> {
        let rows = sqlx::query(
            "SELECT n.id, n.display_name, n.network_name, n.networking_method, n.virtual_cidr, \
                    EXISTS(SELECT 1 FROM network_members m \
                           WHERE m.user_id = n.user_id AND m.network_id = n.id \
                             AND m.device_id = ?2) AS joined \
             FROM networks n WHERE n.user_id = ?1 \
             ORDER BY n.create_time, n.id",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_all(&self.pool)
        .await?;

        let mut rooms = Vec::with_capacity(rows.len());
        for r in rows {
            let id: String = r.get("id");
            let (member_count, online_count) =
                self.member_counts(user_id, &id, online_devices).await?;
            rooms.push(json!({
                "network_id": id,
                "display_name": r.get::<String, _>("display_name"),
                "network_name": r.get::<String, _>("network_name"),
                "networking_method": r.get::<String, _>("networking_method"),
                "virtual_cidr": r.get::<Option<String>, _>("virtual_cidr"),
                "member_count": member_count,
                "online_member_count": online_count,
                "joined": r.get::<i64, _>("joined") != 0,
                "is_owner": true,
            }));
        }
        Ok(json!({"rooms": rooms}))
    }

    /// 单个房间的客户端视图。房间不存在或不属于该用户时统一报 `NotFound`。
    pub async fn client_room(
        &self,
        user_id: i64,
        network_id: &str,
        machine_id: &str,
        online_devices: &std::collections::HashSet<String>,
    ) -> Result<Value> {
        let r = sqlx::query(
            "SELECT n.id, n.display_name, n.network_name, n.networking_method, n.virtual_cidr, \
                    EXISTS(SELECT 1 FROM network_members m \
                           WHERE m.user_id = n.user_id AND m.network_id = n.id \
                             AND m.device_id = ?3) AS joined \
             FROM networks n WHERE n.user_id = ?1 AND n.id = ?2",
        )
        .bind(user_id)
        .bind(network_id)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(CentralDbError::NotFound)?;

        let (member_count, online_count) =
            self.member_counts(user_id, network_id, online_devices).await?;
        Ok(json!({
            "network_id": r.get::<String, _>("id"),
            "display_name": r.get::<String, _>("display_name"),
            "network_name": r.get::<String, _>("network_name"),
            "networking_method": r.get::<String, _>("networking_method"),
            "virtual_cidr": r.get::<Option<String>, _>("virtual_cidr"),
            "member_count": member_count,
            "online_member_count": online_count,
            "joined": r.get::<i64, _>("joined") != 0,
            "is_owner": true,
        }))
    }

    /// 成员在房间里的显示名覆盖值（管理员可在管理台手工修改）。
    pub async fn member_hostname_override(
        &self,
        user_id: i64,
        network_id: &str,
        machine_id: &str,
    ) -> Result<Option<String>> {
        let row = sqlx::query(
            "SELECT hostname_override FROM network_members \
             WHERE user_id = ?1 AND network_id = ?2 AND device_id = ?3",
        )
        .bind(user_id)
        .bind(network_id)
        .bind(machine_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row
            .and_then(|r| r.get::<Option<String>, _>("hostname_override"))
            .filter(|s| !s.trim().is_empty()))
    }

    /// 设备是否已在该用户名下注册。
    ///
    /// 设备在内核第一次连上中心（配置服务心跳）时登记；房间成员只能从
    /// 已登记的设备里选，因此加入房间前必须先连接过一次中心。
    pub async fn device_exists(&self, user_id: i64, machine_id: &str) -> Result<bool> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM devices WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(machine_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(count > 0)
    }

    pub async fn is_room_member(
        &self,
        owner_user_id: i64,
        network_id: &str,
        machine_id: &str,
    ) -> Result<bool> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM network_members \
             WHERE user_id = ?1 AND network_id = ?2 AND device_id = ?3",
        )
        .bind(owner_user_id)
        .bind(network_id)
        .bind(machine_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(count > 0)
    }

    /// 房间的虚拟网段（用于固定虚拟 IP 校验）。
    pub async fn room_virtual_cidr(
        &self,
        user_id: i64,
        network_id: &str,
    ) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT virtual_cidr FROM networks WHERE user_id = ?1 AND id = ?2",
        )
        .bind(user_id)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?
        .flatten())
    }

    /// 该用户已经占用的虚拟网段（给新房间挑一个不冲突的 /24）。
    pub async fn used_virtual_cidrs(&self, user_id: i64) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT virtual_cidr FROM networks \
             WHERE user_id = ?1 AND virtual_cidr IS NOT NULL AND virtual_cidr != ''",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?)
    }

    /// 房间成员。`online_devices` 是当前在线的 machine_id 集合。
    pub async fn list_members(
        &self,
        viewer: Option<i64>,
        network_id: &str,
        online_devices: &std::collections::HashSet<String>,
    ) -> Result<Value> {
        let owner = self.network_owner(viewer, network_id).await?;
        let rows = sqlx::query(
            "SELECT id, device_id, hostname_override, virtual_ipv4, allocated_ipv4, \
                    credential_id, create_time \
             FROM network_members WHERE user_id = ?1 AND network_id = ?2 \
             ORDER BY create_time, id",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;

        let mut members = Vec::with_capacity(rows.len());
        for r in rows {
            let device_id: String = r.get("device_id");
            let meta = self.device_meta(owner, &device_id).await?;
            let credential_id: Option<String> = r.get("credential_id");
            let expiry = match credential_id.as_deref() {
                Some(cid) => self.credential_expiry(owner, network_id, cid).await?,
                None => None,
            };
            members.push(json!({
                "member_id": r.get::<String, _>("id"),
                "device_id": device_id,
                "hostname": r.get::<Option<String>, _>("hostname_override").or(meta.hostname),
                "hostname_override": r.get::<Option<String>, _>("hostname_override"),
                "alias": meta.alias,
                "virtual_ipv4": r.get::<Option<String>, _>("virtual_ipv4"),
                "allocated_ipv4": r.get::<Option<String>, _>("allocated_ipv4"),
                "online": online_devices.contains(&device_id),
                "version": meta.version,
                "os": meta.os,
                "last_seen_time": meta.last_seen_time,
                "temporary": credential_id.is_some(),
                "credential_id": credential_id,
                "credential_expiry_unix": expiry,
            }));
        }
        Ok(json!({"members": members, "temporary_peers": []}))
    }

    /// 邀请码列表。`credential_secret` 恒为 `None`：明文只在生成时返回一次。
    pub async fn list_credentials(&self, viewer: Option<i64>, network_id: &str) -> Result<Value> {
        let owner = self.network_owner(viewer, network_id).await?;
        let rows = sqlx::query(
            "SELECT credential_id, expiry_unix, reusable \
             FROM network_credentials WHERE user_id = ?1 AND network_id = ?2 \
             ORDER BY credential_id",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        let list: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                json!({
                    "credential_id": r.get::<String, _>("credential_id"),
                    "expiry_unix": r.get::<i64, _>("expiry_unix"),
                    "reusable": r.get::<i64, _>("reusable") != 0,
                    "online_peers": [],
                })
            })
            .collect();
        Ok(json!({"credentials": list}))
    }

    /// 解析房间归属用户；`viewer = None`（管理员）时返回真实 owner。
    /// 房间对非管理员不可见时一律报 `NotFound`，避免探测他人房间是否存在。
    pub async fn network_owner(&self, viewer: Option<i64>, network_id: &str) -> Result<i64> {
        let owner: Option<i64> = match viewer {
            Some(uid) => sqlx::query_scalar(
                "SELECT user_id FROM networks WHERE user_id = ?1 AND id = ?2",
            )
            .bind(uid)
            .bind(network_id)
            .fetch_optional(&self.pool)
            .await?,
            None => sqlx::query_scalar("SELECT user_id FROM networks WHERE id = ?1")
                .bind(network_id)
                .fetch_optional(&self.pool)
                .await?,
        };
        owner.ok_or(CentralDbError::NotFound)
    }

    async fn member_counts(
        &self,
        user_id: i64,
        network_id: &str,
        online_devices: &std::collections::HashSet<String>,
    ) -> Result<(i64, i64)> {
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT device_id FROM network_members WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(user_id)
        .bind(network_id)
        .fetch_all(&self.pool)
        .await?;
        let total = rows.len() as i64;
        let online = rows
            .iter()
            .filter(|d| online_devices.contains(d.as_str()))
            .count() as i64;
        Ok((total, online))
    }

    async fn device_meta(
        &self,
        user_id: i64,
        device_id: &str,
    ) -> Result<DeviceMeta> {
        let row = sqlx::query(
            "SELECT hostname, alias, easytier_version, device_os, last_seen_time \
             FROM devices \
             WHERE user_id = ?1 AND machine_id = ?2",
        )
        .bind(user_id)
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(match row {
            Some(r) => {
                let raw_os: String = r.get::<String, _>("device_os");
                let os = os_display(&raw_os);
                let last_seen: String = r.get::<String, _>("last_seen_time");
                DeviceMeta {
                    hostname: Some(r.get::<String, _>("hostname")),
                    alias: Option::<String>::from(r.get::<String, _>("alias"))
                        .filter(|s| !s.is_empty()),
                    version: Some(r.get::<String, _>("easytier_version")),
                    os: (!os.trim().is_empty()).then_some(os),
                    last_seen_time: (!last_seen.trim().is_empty()).then_some(last_seen),
                }
            }
            None => DeviceMeta::default(),
        })
    }

    async fn credential_expiry(
        &self,
        user_id: i64,
        network_id: &str,
        credential_id: &str,
    ) -> Result<Option<i64>> {
        Ok(sqlx::query_scalar(
            "SELECT expiry_unix FROM network_credentials \
             WHERE user_id = ?1 AND network_id = ?2 AND credential_id = ?3",
        )
        .bind(user_id)
        .bind(network_id)
        .bind(credential_id)
        .fetch_optional(&self.pool)
        .await?)
    }
}

#[derive(Debug, Default)]
struct DeviceMeta {
    hostname: Option<String>,
    alias: Option<String>,
    version: Option<String>,
    os: Option<String>,
    last_seen_time: Option<String>,
}

/// 官方 easytier-web 的核心数据表；启动时用于确认 `BINTIER_WEB_DB` 指向真实中心库。
const REQUIRED_CENTER_TABLES: &[&str] = &[
    "users",
    "groups",
    "users_groups",
    "networks",
    "network_members",
    "devices",
    "blocked_devices",
];

pub async fn missing_center_tables(
    pool: &SqlitePool,
) -> std::result::Result<Option<&'static str>, sqlx::Error> {
    for table in REQUIRED_CENTER_TABLES {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        )
        .bind(*table)
        .fetch_optional(pool)
        .await?;
        if found.is_none() {
            return Ok(Some(table));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn device_queries_are_user_scoped_and_group_rooms() {
        let path = std::env::temp_dir().join(format!(
            "bintier-central-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = CentralDb::open(path.to_str().unwrap()).await.unwrap();
        let pool = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE devices ( \
                user_id INTEGER, machine_id TEXT, hostname TEXT, alias TEXT, \
                easytier_version TEXT, device_os TEXT, client_url TEXT, last_seen_time TEXT)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE networks (user_id INTEGER, id TEXT, display_name TEXT, \
             network_name TEXT, networking_method TEXT, virtual_cidr TEXT, create_time TEXT)",
        )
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
        sqlx::query(
            "INSERT INTO devices VALUES \
             (1, 'm1', 'alice-pc', '办公电脑', '2.7.1', '{}', '', '2026-12-14T00:00:00Z'), \
             (2, 'm2', 'bob-pc', '', '2.7.1', '{}', '', '2026-12-14T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO networks VALUES \
             (1, 'room-1', '研发房间', 'room-1', 'manual', '10.144.1.0/24', '2026-12-14')",
        )
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO network_members VALUES \
             (1, 'room-1', 'm1', '', '10.144.1.2')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let list = db.devices(Some(1)).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].machine_id, "m1");
        assert_eq!(list[0].alias.as_deref(), Some("办公电脑"));
        assert!(db.find_device_for_user(2, "m1").await.unwrap().is_none());
        assert!(db.find_device_for_user(1, "m1").await.unwrap().is_some());

        let rooms = db.device_rooms(1).await.unwrap();
        let room = &rooms["m1"][0];
        assert_eq!(room.network_id, "room-1");
        assert_eq!(room.display_name, "研发房间");
        assert_eq!(room.virtual_ipv4.as_deref(), Some("10.144.1.2"));
        assert_eq!(room.kind, "member");

        // 客户端房间视图必须显式标记房主，供界面区分「房主」与共享房间。
        let online: std::collections::HashSet<String> = std::collections::HashSet::new();
        let rooms = db.client_rooms(1, "m1", &online).await.unwrap();
        assert_eq!(rooms["rooms"][0]["is_owner"], true);
        let single = db.client_room(1, "room-1", "m1", &online).await.unwrap();
        assert_eq!(single["is_owner"], true);

        drop(pool);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn center_schema_probe_reports_missing_official_tables() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        assert_eq!(missing_center_tables(&pool).await.unwrap(), Some("users"));
        for table in REQUIRED_CENTER_TABLES {
            sqlx::query(&format!("CREATE TABLE {table} (id INTEGER)"))
                .execute(&pool)
                .await
                .unwrap();
        }
        assert_eq!(missing_center_tables(&pool).await.unwrap(), None);
    }
}
