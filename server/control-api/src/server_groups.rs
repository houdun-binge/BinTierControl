//! EasyTier 服务器节点与服务器组（动态绑定）。
//!
//! 服务器节点是中心托管的 EasyTier 服务器，不是 `devices` 表里的用户设备。
//! 房间只保存服务器组引用（`bintier_room_server_groups`），不复制节点快照：
//! 组成员、启停或端点发生变化后，控制面会立即刷新所有绑定房间在官方
//! `networks` 表中的 `peer_urls` / `networking_method`；官方 easytier-web
//! 的 central reconciler 会重新编译并发布 managed config，客户端在下次
//! 配置同步或重连时拿到新的全部可用节点。
//!
//! 服务器节点的接入端点仅对管理员节点管理接口回显；服务器组视图、客户端
//! 响应、日志、审计、指标与错误文案都不会返回它。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use bintier_relay_gateway::store::{RelayStore, RelayStoreError, RoomKey};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::config::RelayConfig;

#[derive(Debug, thiserror::Error)]
pub enum ServerGroupError {
    #[error("数据库错误：{0}")]
    Db(#[from] sqlx::Error),
    #[error("{0}")]
    NotFound(&'static str),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error("序列化错误：{0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Relay(#[from] RelayStoreError),
}

impl From<crate::sqlite_lock::LeaseLockError> for ServerGroupError {
    fn from(error: crate::sqlite_lock::LeaseLockError) -> Self {
        match error {
            crate::sqlite_lock::LeaseLockError::Db(db) => ServerGroupError::Db(db),
            crate::sqlite_lock::LeaseLockError::Busy => {
                ServerGroupError::Conflict("服务器组正在更新，请稍后重试".to_string())
            }
            crate::sqlite_lock::LeaseLockError::Lost => {
                ServerGroupError::Conflict("服务器组更新租约已失效，请重试".to_string())
            }
        }
    }
}

type Result<T> = std::result::Result<T, ServerGroupError>;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ServerNodeView {
    pub node_id: String,
    pub name: String,
    pub endpoint: String,
    pub enabled: bool,
    pub kernel_version: Option<String>,
    pub verified: bool,
    pub verified_at: Option<i64>,
    pub group_count: usize,
    pub groups: Vec<ServerNodeGroupRef>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ServerNodeGroupRef {
    pub group_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GlobalNetworkingMode {
    P2pFirst,
    RelayRequired,
}

impl GlobalNetworkingMode {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim() {
            "p2p_first" => Ok(Self::P2pFirst),
            "relay_required" => Ok(Self::RelayRequired),
            _ => Err(ServerGroupError::Invalid(
                "全局组网模式只能是 p2p_first 或 relay_required".to_string(),
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::P2pFirst => "p2p_first",
            Self::RelayRequired => "relay_required",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NetworkPolicyView {
    pub mode: GlobalNetworkingMode,
    pub updated_at: Option<i64>,
    pub gateway_enabled: bool,
    pub traffic_limits_available: bool,
    pub relay_required_available: bool,
    pub relay_required_reason: Option<String>,
    pub bound_room_count: usize,
    pub unbound_room_count: usize,
    pub quota_protected_room_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerGroupNodeView {
    pub node_id: String,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerGroupView {
    pub group_id: String,
    pub name: String,
    pub description: String,
    pub node_count: usize,
    pub enabled_node_count: usize,
    pub bound_room_count: usize,
    pub nodes: Vec<ServerGroupNodeView>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientServerGroupView {
    pub group_id: String,
    pub name: String,
    pub description: String,
    pub enabled_node_count: usize,
    pub available: bool,
}

#[derive(Debug, Default)]
pub struct ServerNodePatch {
    pub name: Option<String>,
    pub endpoint: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct NodeVerification {
    pub endpoint: String,
    pub kernel_version: String,
    pub verified_at: i64,
}

impl NodeVerification {
    pub fn verified_271(endpoint: impl Into<String>, verified_at: i64) -> Self {
        Self {
            endpoint: endpoint.into(),
            kernel_version: crate::node_verify::REQUIRED_EASYTIER_VERSION.to_string(),
            verified_at,
        }
    }

    fn matches_endpoint(&self, endpoint: &str) -> bool {
        self.endpoint == endpoint
            && self.kernel_version == crate::node_verify::REQUIRED_EASYTIER_VERSION
            && self.verified_at > 0
    }
}

#[derive(Debug, Clone)]
pub struct ServerNodeVerificationState {
    pub endpoint: String,
    pub enabled: bool,
    pub verified: bool,
}

pub struct ServerGroupStore {
    pool: SqlitePool,
    relay_store: Arc<RelayStore>,
    relay_config: Option<RelayConfig>,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn parse_override_object(raw: Option<&str>) -> Result<serde_json::Map<String, Value>> {
    let Some(raw) = raw else {
        return Ok(serde_json::Map::new());
    };
    let value: Value = serde_json::from_str(raw).map_err(|_| {
        ServerGroupError::Conflict(
            "受管房间的成员覆盖配置格式无效，请由管理员核对".to_string(),
        )
    })?;
    value.as_object().cloned().ok_or_else(|| {
        ServerGroupError::Conflict(
            "受管房间的成员覆盖配置必须是 JSON 对象，请由管理员核对".to_string(),
        )
    })
}

pub(crate) fn normalize_name(raw: &str, what: &str) -> Result<String> {
    let name = raw.trim();
    let len = name.chars().count();
    if len == 0 {
        return Err(ServerGroupError::Invalid(format!("{what}不能为空")));
    }
    if len > 64 {
        return Err(ServerGroupError::Invalid(format!("{what}不能超过 64 个字符")));
    }
    Ok(name.to_string())
}

fn normalize_description(raw: &str) -> Result<String> {
    let text = raw.trim();
    if text.chars().count() > 200 {
        return Err(ServerGroupError::Invalid(
            "服务器组说明不能超过 200 个字符".to_string(),
        ));
    }
    Ok(text.to_string())
}

fn policy_has_traffic_limits(
    policy: &bintier_relay_gateway::policy::RoomPolicy,
) -> bool {
    policy.upload_bps.is_some()
        || policy.download_bps.is_some()
        || policy.quota_bytes.is_some()
        || policy.quota_period.is_some()
}

/// 校验 EasyTier 服务器节点接入端点；保存后仅管理员节点管理接口回显。
pub(crate) fn normalize_endpoint(raw: &str) -> Result<String> {
    let endpoint = raw.trim();
    if endpoint.is_empty() {
        return Err(ServerGroupError::Invalid(
            "EasyTier 服务器节点接入端点不能为空".to_string(),
        ));
    }
    if endpoint.len() > 512 || endpoint.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ServerGroupError::Invalid(
            "EasyTier 服务器节点接入端点格式不合法".to_string(),
        ));
    }
    let Some((scheme, rest)) = endpoint.split_once("://") else {
        return Err(ServerGroupError::Invalid(
            "接入端点必须形如 tcp://host:11010 或 udp://host:11010".to_string(),
        ));
    };
    if scheme.is_empty()
        || rest.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return Err(ServerGroupError::Invalid(
            "接入端点必须形如 tcp://host:11010 或 udp://host:11010".to_string(),
        ));
    }
    Ok(endpoint.to_string())
}

fn is_tcp_endpoint(raw: &str) -> bool {
    raw.trim()
        .split_once("://")
        .map(|(scheme, _)| scheme.eq_ignore_ascii_case("tcp"))
        .unwrap_or(false)
}

impl ServerGroupStore {
    pub async fn open(db_path: &str) -> Result<Self> {
        let dsn = format!("sqlite://{db_path}?mode=rwc");
        let pool = SqlitePool::connect(&dsn).await?;
        let relay_store = Arc::new(RelayStore::from_pool(pool.clone()).await?);
        let store = Self {
            pool,
            relay_store,
            relay_config: None,
        };
        store.init().await?;
        Ok(store)
    }

    pub async fn open_with_relay(
        db_path: &str,
        relay_store: Arc<RelayStore>,
        relay_config: RelayConfig,
    ) -> Result<Self> {
        let dsn = format!("sqlite://{db_path}?mode=rwc");
        let pool = SqlitePool::connect(&dsn).await?;
        let store = Self {
            pool,
            relay_store,
            relay_config: Some(relay_config),
        };
        store.init().await?;
        Ok(store)
    }

    pub fn relay_store(&self) -> Arc<RelayStore> {
        self.relay_store.clone()
    }

    async fn init(&self) -> Result<()> {
        let statements = [
            "CREATE TABLE IF NOT EXISTS bintier_server_nodes ( \
                node_id TEXT PRIMARY KEY, \
                name TEXT NOT NULL UNIQUE, \
                endpoint TEXT NOT NULL UNIQUE, \
                enabled INTEGER NOT NULL DEFAULT 1, \
                kernel_version TEXT NOT NULL DEFAULT '', \
                verified_at INTEGER NOT NULL DEFAULT 0, \
                created_at INTEGER NOT NULL, \
                updated_at INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS bintier_server_groups ( \
                group_id TEXT PRIMARY KEY, \
                name TEXT NOT NULL UNIQUE, \
                description TEXT NOT NULL DEFAULT '', \
                created_at INTEGER NOT NULL, \
                updated_at INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS bintier_server_group_members ( \
                group_id TEXT NOT NULL, \
                node_id TEXT NOT NULL, \
                added_at INTEGER NOT NULL, \
                PRIMARY KEY (group_id, node_id))",
            "CREATE TABLE IF NOT EXISTS bintier_room_server_groups ( \
                user_id INTEGER NOT NULL, \
                network_id TEXT NOT NULL, \
                group_id TEXT NOT NULL, \
                bound_at INTEGER NOT NULL, \
                config_generation TEXT NOT NULL DEFAULT '', \
                PRIMARY KEY (user_id, network_id))",
            "CREATE INDEX IF NOT EXISTS idx_bintier_rsg_group \
                ON bintier_room_server_groups(group_id)",
            "CREATE INDEX IF NOT EXISTS idx_bintier_sgm_node \
                ON bintier_server_group_members(node_id)",
            "CREATE TABLE IF NOT EXISTS bintier_relay_member_overrides ( \
                user_id INTEGER NOT NULL, \
                network_id TEXT NOT NULL, \
                member_id TEXT NOT NULL, \
                original_keys TEXT NOT NULL, \
                original_was_null INTEGER NOT NULL, \
                applied_override TEXT, \
                updated_at INTEGER NOT NULL, \
                PRIMARY KEY (user_id, network_id, member_id))",
            "CREATE TABLE IF NOT EXISTS bintier_network_policy ( \
                id INTEGER PRIMARY KEY CHECK(id = 1), \
                mode TEXT NOT NULL CHECK(mode IN ('p2p_first', 'relay_required')), \
                updated_at INTEGER NOT NULL)",
        ];
        for sql in statements {
            sqlx::query(sql).execute(&self.pool).await?;
        }
        let node_columns = sqlx::query("PRAGMA table_info(bintier_server_nodes)")
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|row| row.get::<String, _>("name"))
            .collect::<HashSet<_>>();
        if !node_columns.contains("kernel_version") {
            sqlx::query(
                "ALTER TABLE bintier_server_nodes \
                 ADD COLUMN kernel_version TEXT NOT NULL DEFAULT ''",
            )
            .execute(&self.pool)
            .await?;
        }
        if !node_columns.contains("verified_at") {
            sqlx::query(
                "ALTER TABLE bintier_server_nodes \
                 ADD COLUMN verified_at INTEGER NOT NULL DEFAULT 0",
            )
            .execute(&self.pool)
            .await?;
        }
        let room_group_columns =
            sqlx::query("PRAGMA table_info(bintier_room_server_groups)")
                .fetch_all(&self.pool)
                .await?
                .into_iter()
                .map(|row| row.get::<String, _>("name"))
                .collect::<HashSet<_>>();
        if !room_group_columns.contains("config_generation") {
            sqlx::query(
                "ALTER TABLE bintier_room_server_groups \
                 ADD COLUMN config_generation TEXT NOT NULL DEFAULT ''",
            )
            .execute(&self.pool)
            .await?;
        }
        let unversioned: Vec<(i64, String)> = sqlx::query(
            "SELECT user_id, network_id FROM bintier_room_server_groups \
             WHERE config_generation = ''",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|row| (row.get("user_id"), row.get("network_id")))
        .collect();
        for (user_id, network_id) in unversioned {
            sqlx::query(
                "UPDATE bintier_room_server_groups SET config_generation = ?1 \
                 WHERE user_id = ?2 AND network_id = ?3",
            )
            .bind(new_config_generation())
            .bind(user_id)
            .bind(network_id)
            .execute(&self.pool)
            .await?;
        }
        crate::sqlite_lock::init(&self.pool).await?;
        Ok(())
    }

    async fn acquire_topology_lock(
        &self,
    ) -> Result<crate::sqlite_lock::LeaseLockGuard> {
        self.acquire_shared_lock("server-group-topology").await
    }

    async fn acquire_refresh_lock(
        &self,
        group_id: &str,
    ) -> Result<crate::sqlite_lock::LeaseLockGuard> {
        self.acquire_shared_lock(&format!("server-group-refresh:{group_id}"))
            .await
    }

    async fn acquire_shared_lock(
        &self,
        name: &str,
    ) -> Result<crate::sqlite_lock::LeaseLockGuard> {
        crate::sqlite_lock::acquire(&self.pool, name)
            .await
            .map_err(ServerGroupError::from)
    }

    // -- 服务器节点 ---------------------------------------------------------

    pub async fn list_nodes(&self) -> Result<Vec<ServerNodeView>> {
        let rows = sqlx::query(
            "SELECT n.node_id, n.name, n.endpoint, n.enabled, \
                    n.kernel_version, n.verified_at, n.created_at, n.updated_at, \
                    (SELECT COUNT(*) FROM bintier_server_group_members m \
                      WHERE m.node_id = n.node_id) AS group_count \
             FROM bintier_server_nodes n \
             ORDER BY n.name COLLATE NOCASE, n.node_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut nodes = Vec::with_capacity(rows.len());
        for row in rows {
            let mut view = node_view_from_row(row);
            view.groups = self
                .node_groups(&view.node_id)
                .await?
                .into_iter()
                .map(|(group_id, name)| ServerNodeGroupRef { group_id, name })
                .collect();
            nodes.push(view);
        }
        Ok(nodes)
    }

    async fn node_view(&self, node_id: &str) -> Result<ServerNodeView> {
        let row = sqlx::query(
            "SELECT n.node_id, n.name, n.endpoint, n.enabled, \
                    n.kernel_version, n.verified_at, n.created_at, n.updated_at, \
                    (SELECT COUNT(*) FROM bintier_server_group_members m \
                      WHERE m.node_id = n.node_id) AS group_count \
             FROM bintier_server_nodes n WHERE n.node_id = ?1",
        )
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ServerGroupError::NotFound("服务器节点不存在"))?;
        let mut view = node_view_from_row(row);
        view.groups = self
            .node_groups(node_id)
            .await?
            .into_iter()
            .map(|(group_id, name)| ServerNodeGroupRef { group_id, name })
            .collect();
        Ok(view)
    }

    pub async fn create_verified_node(
        &self,
        name: &str,
        endpoint: &str,
        enabled: bool,
        verification: &NodeVerification,
    ) -> Result<ServerNodeView> {
        let topology_guard = self.acquire_topology_lock().await?;
        let name = normalize_name(name, "服务器节点名称")?;
        let endpoint = normalize_endpoint(endpoint)?;
        if !verification.matches_endpoint(&endpoint) {
            return Err(ServerGroupError::Conflict(
                "节点必须先通过 EasyTier 2.7.1 版本验证才能登记".to_string(),
            ));
        }
        let node_id = uuid::Uuid::new_v4().to_string();
        let now = now_secs();
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        topology_guard.verify_in(&mut *tx).await?;
        if let Some(existing) = sqlx::query_scalar::<_, String>(
            "SELECT node_id FROM bintier_server_nodes WHERE name = ?1",
        )
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await?
        {
            let _ = existing;
            return Err(ServerGroupError::Conflict(
                "已存在同名服务器节点".to_string(),
            ));
        }
        if sqlx::query_scalar::<_, String>(
            "SELECT node_id FROM bintier_server_nodes WHERE endpoint = ?1",
        )
        .bind(&endpoint)
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
        {
            return Err(ServerGroupError::Conflict(
                "该接入端点已被其他 EasyTier 服务器节点使用".to_string(),
            ));
        }
        sqlx::query(
            "INSERT INTO bintier_server_nodes \
                (node_id, name, endpoint, enabled, kernel_version, verified_at, \
                 created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        )
        .bind(&node_id)
        .bind(&name)
        .bind(&endpoint)
        .bind(if enabled { 1_i64 } else { 0_i64 })
        .bind(&verification.kernel_version)
        .bind(verification.verified_at)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.node_view(&node_id).await
    }

    #[cfg(test)]
    pub async fn create_node(
        &self,
        name: &str,
        endpoint: &str,
        enabled: bool,
    ) -> Result<ServerNodeView> {
        let endpoint = normalize_endpoint(endpoint)?;
        let verification = NodeVerification::verified_271(endpoint.clone(), now_secs());
        self.create_verified_node(name, &endpoint, enabled, &verification)
            .await
    }

    /// 更新节点。返回 `(节点视图, 需要通知/重新下发共享的房间)`。
    pub async fn update_node_verified(
        &self,
        node_id: &str,
        patch: ServerNodePatch,
        verification: Option<&NodeVerification>,
    ) -> Result<(ServerNodeView, Vec<(i64, String)>)> {
        let topology_guard = self.acquire_topology_lock().await?;
        let row = sqlx::query(
            "SELECT node_id, name, endpoint, enabled, kernel_version, verified_at \
             FROM bintier_server_nodes WHERE node_id = ?1",
        )
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ServerGroupError::NotFound("服务器节点不存在"))?;
        let old_name: String = row.get("name");
        let old_endpoint: String = row.get("endpoint");
        let old_enabled: i64 = row.get("enabled");
        let old_kernel_version: String = row.get("kernel_version");
        let old_verified_at: i64 = row.get("verified_at");

        let name = match patch.name {
            Some(raw) => normalize_name(&raw, "服务器节点名称")?,
            None => old_name.clone(),
        };
        let endpoint = match patch.endpoint {
            Some(raw) => normalize_endpoint(&raw)?,
            None => old_endpoint.clone(),
        };
        let enabled = patch.enabled.unwrap_or(old_enabled != 0);
        let endpoint_changed = endpoint != old_endpoint;
        let old_verified = old_kernel_version == crate::node_verify::REQUIRED_EASYTIER_VERSION
            && old_verified_at > 0;
        let enabling = enabled && (old_enabled == 0 || !old_verified);
        let needs_verification = endpoint_changed || enabling;
        let accepted_verification = match verification {
            Some(value) if value.matches_endpoint(&endpoint) => Some(value),
            Some(_) => {
                return Err(ServerGroupError::Conflict(
                    "节点版本验证结果与当前接入端点不匹配，请重新验证".to_string(),
                ));
            }
            None if needs_verification => {
                return Err(ServerGroupError::Conflict(
                    "修改接入端点或启用节点前必须完成 EasyTier 2.7.1 版本验证".to_string(),
                ));
            }
            None => None,
        };
        let verification_changed = accepted_verification.is_some();
        let (kernel_version, verified_at) = accepted_verification
            .map(|value| (value.kernel_version.clone(), value.verified_at))
            .unwrap_or((old_kernel_version, old_verified_at));

        if name != old_name
            && sqlx::query_scalar::<_, String>(
                "SELECT node_id FROM bintier_server_nodes \
                 WHERE name = ?1 AND node_id != ?2",
            )
            .bind(&name)
            .bind(node_id)
            .fetch_optional(&self.pool)
            .await?
            .is_some()
        {
            return Err(ServerGroupError::Conflict(
                "已存在同名服务器节点".to_string(),
            ));
        }
        if endpoint != old_endpoint
            && sqlx::query_scalar::<_, String>(
                "SELECT node_id FROM bintier_server_nodes \
                 WHERE endpoint = ?1 AND node_id != ?2",
            )
            .bind(&endpoint)
            .bind(node_id)
            .fetch_optional(&self.pool)
            .await?
            .is_some()
        {
            return Err(ServerGroupError::Conflict(
                "该接入端点已被其他 EasyTier 服务器节点使用".to_string(),
            ));
        }

        let groups = self.node_groups(node_id).await?;
        if enabled && !is_tcp_endpoint(&endpoint) {
            let group_ids: Vec<String> = groups.iter().map(|(id, _)| id.clone()).collect();
            if self.groups_have_enforced_rooms(&group_ids).await? {
                return Err(ServerGroupError::Conflict(
                    "该节点所在服务器组有房间启用了速率或流量额度，必须使用 tcp:// 接入端点"
                        .to_string(),
                ));
            }
        }
        if old_enabled != 0 && !enabled {
            self.ensure_groups_remain_usable(
                &groups
                    .iter()
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>(),
                Some(node_id),
            )
            .await?;
        }

        if name != old_name
            || endpoint_changed
            || (old_enabled != 0) != enabled
            || verification_changed
        {
            let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
            topology_guard.verify_in(&mut *tx).await?;
            sqlx::query(
                "UPDATE bintier_server_nodes \
                 SET name = ?1, endpoint = ?2, enabled = ?3, \
                     kernel_version = ?4, verified_at = ?5, updated_at = ?6 \
                 WHERE node_id = ?7",
            )
            .bind(&name)
            .bind(&endpoint)
            .bind(if enabled { 1_i64 } else { 0_i64 })
            .bind(&kernel_version)
            .bind(verified_at)
            .bind(now_secs())
            .bind(node_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }

        let mut changed = Vec::new();
        if endpoint_changed || (old_enabled != 0) != enabled || verification_changed {
            for (group_id, _) in &groups {
                changed.extend(self.refresh_group_rooms(group_id).await?);
            }
        }
        Ok((self.node_view(node_id).await?, changed))
    }

    #[cfg(test)]
    pub async fn update_node(
        &self,
        node_id: &str,
        patch: ServerNodePatch,
    ) -> Result<(ServerNodeView, Vec<(i64, String)>)> {
        let target_endpoint = match patch.endpoint.as_deref() {
            Some(raw) => normalize_endpoint(raw)?,
            None => sqlx::query_scalar::<_, String>(
                "SELECT endpoint FROM bintier_server_nodes WHERE node_id = ?1",
            )
            .bind(node_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(ServerGroupError::NotFound("服务器节点不存在"))?,
        };
        let verification = NodeVerification::verified_271(target_endpoint, now_secs());
        self.update_node_verified(node_id, patch, Some(&verification))
            .await
    }

    pub async fn node_verification_state(
        &self,
        node_id: &str,
    ) -> Result<ServerNodeVerificationState> {
        let row = sqlx::query(
            "SELECT endpoint, enabled, kernel_version, verified_at \
             FROM bintier_server_nodes WHERE node_id = ?1",
        )
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ServerGroupError::NotFound("服务器节点不存在"))?;
        let kernel_version: String = row.get("kernel_version");
        let verified_at: i64 = row.get("verified_at");
        Ok(ServerNodeVerificationState {
            endpoint: row.get("endpoint"),
            enabled: row.get::<i64, _>("enabled") != 0,
            verified: kernel_version == crate::node_verify::REQUIRED_EASYTIER_VERSION
                && verified_at > 0,
        })
    }

    /// 删除节点，返回需要重新下发共享的房间。
    pub async fn delete_node(&self, node_id: &str) -> Result<Vec<(i64, String)>> {
        let topology_guard = self.acquire_topology_lock().await?;
        let row = sqlx::query(
            "SELECT node_id, enabled FROM bintier_server_nodes WHERE node_id = ?1",
        )
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ServerGroupError::NotFound("服务器节点不存在"))?;
        let enabled: i64 = row.get("enabled");
        let groups = self.node_groups(node_id).await?;
        if enabled != 0 {
            self.ensure_groups_remain_usable(
                &groups
                    .iter()
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>(),
                Some(node_id),
            )
            .await?;
        }
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        topology_guard.verify_in(&mut *tx).await?;
        sqlx::query("DELETE FROM bintier_server_group_members WHERE node_id = ?1")
            .bind(node_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM bintier_server_nodes WHERE node_id = ?1")
            .bind(node_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        let mut changed = Vec::new();
        for (group_id, _) in &groups {
            changed.extend(self.refresh_group_rooms(group_id).await?);
        }
        Ok(changed)
    }

    async fn node_groups(&self, node_id: &str) -> Result<Vec<(String, String)>> {
        let rows = sqlx::query(
            "SELECT g.group_id, g.name FROM bintier_server_group_members m \
             JOIN bintier_server_groups g ON g.group_id = m.group_id \
             WHERE m.node_id = ?1 ORDER BY g.name COLLATE NOCASE",
        )
        .bind(node_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| (r.get("group_id"), r.get("name")))
            .collect())
    }

    /// 确认这些组在移除/禁用指定节点后仍有至少一个启用节点（仅约束已绑定房间的组）。
    async fn ensure_groups_remain_usable(
        &self,
        group_ids: &[String],
        removed_node: Option<&str>,
    ) -> Result<()> {
        for group_id in group_ids {
            if self.bound_room_count(group_id).await? == 0 {
                continue;
            }
            let row = sqlx::query(
                "SELECT g.name, \
                    (SELECT COUNT(*) FROM bintier_server_group_members m \
                     JOIN bintier_server_nodes n ON n.node_id = m.node_id \
                     WHERE m.group_id = g.group_id AND n.enabled = 1 \
                       AND n.kernel_version = '2.7.1' AND n.verified_at > 0) AS enabled_count \
                 FROM bintier_server_groups g WHERE g.group_id = ?1",
            )
            .bind(group_id)
            .fetch_optional(&self.pool)
            .await?;
            let Some(row) = row else { continue };
            let group_name: String = row.get("name");
            let enabled_count: i64 = row.get("enabled_count");
            let mut remaining = enabled_count;
            if let Some(node_id) = removed_node {
                let node_row = sqlx::query(
                    "SELECT enabled, kernel_version, verified_at \
                     FROM bintier_server_nodes WHERE node_id = ?1",
                )
                .bind(node_id)
                .fetch_optional(&self.pool)
                .await?;
                let node_usable = node_row
                    .map(|row| {
                        row.get::<i64, _>("enabled") != 0
                            && row.get::<String, _>("kernel_version")
                                == crate::node_verify::REQUIRED_EASYTIER_VERSION
                            && row.get::<i64, _>("verified_at") > 0
                    })
                    .unwrap_or(false);
                if node_usable {
                    remaining -= 1;
                }
            }
            if remaining <= 0 {
                return Err(ServerGroupError::Conflict(format!(
                    "服务器组「{group_name}」仍有房间在使用，至少保留一个已启用的 EasyTier 服务器节点"
                )));
            }
        }
        Ok(())
    }

    // -- 服务器组 -----------------------------------------------------------

    pub async fn list_groups(&self) -> Result<Vec<ServerGroupView>> {
        let rows = sqlx::query(
            "SELECT group_id, name, description, created_at, updated_at \
             FROM bintier_server_groups \
             ORDER BY name COLLATE NOCASE, created_at",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.group_view_from_row(&row).await?);
        }
        Ok(out)
    }

    async fn group_view(&self, group_id: &str) -> Result<ServerGroupView> {
        let row = sqlx::query(
            "SELECT group_id, name, description, created_at, updated_at \
             FROM bintier_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ServerGroupError::NotFound("服务器组不存在"))?;
        self.group_view_from_row(&row).await
    }

    async fn group_view_from_row(&self, row: &sqlx::sqlite::SqliteRow) -> Result<ServerGroupView> {
        let group_id: String = row.get("group_id");
        let nodes = sqlx::query(
            "SELECT n.node_id, n.name, n.enabled \
             FROM bintier_server_group_members m \
             JOIN bintier_server_nodes n ON n.node_id = m.node_id \
             WHERE m.group_id = ?1 ORDER BY n.name COLLATE NOCASE, n.node_id",
        )
        .bind(&group_id)
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|r| ServerGroupNodeView {
            node_id: r.get("node_id"),
            name: r.get("name"),
            enabled: r.get::<i64, _>("enabled") != 0,
        })
        .collect::<Vec<_>>();
        let enabled_node_count = nodes.iter().filter(|n| n.enabled).count();
        Ok(ServerGroupView {
            group_id: group_id.clone(),
            name: row.get("name"),
            description: row.get("description"),
            node_count: nodes.len(),
            enabled_node_count,
            bound_room_count: self.bound_room_count(&group_id).await?,
            nodes,
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
    }

    pub async fn create_group(
        &self,
        name: &str,
        description: &str,
        node_ids: &[String],
    ) -> Result<ServerGroupView> {
        let topology_guard = self.acquire_topology_lock().await?;
        let name = normalize_name(name, "服务器组名称")?;
        let description = normalize_description(description)?;
        let node_ids = self.validate_node_ids(node_ids).await?;
        let group_id = uuid::Uuid::new_v4().to_string();
        let now = now_secs();
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        topology_guard.verify_in(&mut *tx).await?;
        if sqlx::query_scalar::<_, String>(
            "SELECT group_id FROM bintier_server_groups WHERE name = ?1",
        )
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
        {
            return Err(ServerGroupError::Conflict(
                "已存在同名服务器组".to_string(),
            ));
        }
        sqlx::query(
            "INSERT INTO bintier_server_groups \
                (group_id, name, description, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?4)",
        )
        .bind(&group_id)
        .bind(&name)
        .bind(&description)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        for node_id in &node_ids {
            sqlx::query(
                "INSERT OR IGNORE INTO bintier_server_group_members \
                    (group_id, node_id, added_at) VALUES (?1, ?2, ?3)",
            )
            .bind(&group_id)
            .bind(node_id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.group_view(&group_id).await
    }

    pub async fn update_group(
        &self,
        group_id: &str,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<ServerGroupView> {
        let topology_guard = self.acquire_topology_lock().await?;
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        topology_guard.verify_in(&mut *tx).await?;
        let row = sqlx::query(
            "SELECT name, description FROM bintier_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ServerGroupError::NotFound("服务器组不存在"))?;
        let old_name: String = row.get("name");
        let old_desc: String = row.get("description");
        let new_name = match name {
            Some(raw) => normalize_name(raw, "服务器组名称")?,
            None => old_name.clone(),
        };
        let new_desc = match description {
            Some(raw) => normalize_description(raw)?,
            None => old_desc.clone(),
        };
        if new_name != old_name
            && sqlx::query_scalar::<_, String>(
                "SELECT group_id FROM bintier_server_groups \
                 WHERE name = ?1 AND group_id != ?2",
            )
            .bind(&new_name)
            .bind(group_id)
            .fetch_optional(&mut *tx)
            .await?
            .is_some()
        {
            return Err(ServerGroupError::Conflict(
                "已存在同名服务器组".to_string(),
            ));
        }
        sqlx::query(
            "UPDATE bintier_server_groups \
             SET name = ?1, description = ?2, updated_at = ?3 WHERE group_id = ?4",
        )
        .bind(&new_name)
        .bind(&new_desc)
        .bind(now_secs())
        .bind(group_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.group_view(group_id).await
    }

    pub async fn delete_group(&self, group_id: &str) -> Result<()> {
        let topology_guard = self.acquire_topology_lock().await?;
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        topology_guard.verify_in(&mut *tx).await?;
        let exists = sqlx::query_scalar::<_, String>(
            "SELECT group_id FROM bintier_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&mut *tx)
        .await?;
        if exists.is_none() {
            return Err(ServerGroupError::NotFound("服务器组不存在"));
        }
        let bound: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_room_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_one(&mut *tx)
        .await?;
        if bound > 0 {
            return Err(ServerGroupError::Conflict(format!(
                "服务器组仍有 {bound} 个房间在使用，请先删除这些房间或解除绑定"
            )));
        }
        sqlx::query("DELETE FROM bintier_server_group_members WHERE group_id = ?1")
            .bind(group_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM bintier_server_groups WHERE group_id = ?1")
            .bind(group_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// 整体替换服务器组成员；返回 `(组视图, 需要重新下发的房间)`。
    pub async fn set_group_nodes(
        &self,
        group_id: &str,
        node_ids: &[String],
    ) -> Result<(ServerGroupView, Vec<(i64, String)>)> {
        let topology_guard = self.acquire_topology_lock().await?;
        let exists = sqlx::query_scalar::<_, String>(
            "SELECT group_id FROM bintier_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&self.pool)
        .await?;
        if exists.is_none() {
            return Err(ServerGroupError::NotFound("服务器组不存在"));
        }
        let node_ids = self.validate_node_ids(node_ids).await?;
        if self.group_has_enforced_rooms(group_id).await? {
            for node_id in &node_ids {
                let row = sqlx::query(
                    "SELECT endpoint, enabled FROM bintier_server_nodes WHERE node_id = ?1",
                )
                .bind(node_id)
                .fetch_one(&self.pool)
                .await?;
                let endpoint: String = row.get("endpoint");
                let enabled: i64 = row.get("enabled");
                if enabled != 0 && !is_tcp_endpoint(&endpoint) {
                    return Err(ServerGroupError::Conflict(
                        "该服务器组有房间启用了速率或流量额度，只能加入已启用的 tcp:// 节点"
                            .to_string(),
                    ));
                }
            }
        }
        if self.bound_room_count(group_id).await? > 0 && !node_ids.is_empty() {
            let mut enabled = 0usize;
            for node_id in &node_ids {
                let usable: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM bintier_server_nodes \
                     WHERE node_id = ?1 AND enabled = 1 \
                       AND kernel_version = '2.7.1' AND verified_at > 0",
                )
                .bind(node_id)
                .fetch_one(&self.pool)
                .await?;
                if usable > 0 {
                    enabled += 1;
                }
            }
            if enabled == 0 {
                return Err(ServerGroupError::Conflict(
                    "服务器组仍有房间在使用，至少保留一个已启用的 EasyTier 服务器节点"
                        .to_string(),
                ));
            }
        } else if self.bound_room_count(group_id).await? > 0 && node_ids.is_empty() {
            return Err(ServerGroupError::Conflict(
                "服务器组仍有房间在使用，至少保留一个已启用的 EasyTier 服务器节点"
                    .to_string(),
            ));
        }
        let now = now_secs();
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        topology_guard.verify_in(&mut *tx).await?;
        sqlx::query("DELETE FROM bintier_server_group_members WHERE group_id = ?1")
            .bind(group_id)
            .execute(&mut *tx)
            .await?;
        for node_id in &node_ids {
            sqlx::query(
                "INSERT OR IGNORE INTO bintier_server_group_members \
                    (group_id, node_id, added_at) VALUES (?1, ?2, ?3)",
            )
            .bind(group_id)
            .bind(node_id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("UPDATE bintier_server_groups SET updated_at = ?1 WHERE group_id = ?2")
            .bind(now)
            .bind(group_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let changed = self.refresh_group_rooms(group_id).await?;
        Ok((self.group_view(group_id).await?, changed))
    }

    async fn validate_node_ids(&self, node_ids: &[String]) -> Result<Vec<String>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for raw in node_ids {
            let id = raw.trim();
            if id.is_empty() || !seen.insert(id.to_string()) {
                continue;
            }
            let exists = sqlx::query_scalar::<_, String>(
                "SELECT node_id FROM bintier_server_nodes WHERE node_id = ?1",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
            if exists.is_none() {
                return Err(ServerGroupError::Invalid(
                    "选择的 EasyTier 服务器节点不存在".to_string(),
                ));
            }
            out.push(id.to_string());
        }
        Ok(out)
    }

    async fn bound_room_count(&self, group_id: &str) -> Result<usize> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_room_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(count.max(0) as usize)
    }

    // -- 客户端可读的安全视图 ------------------------------------------------

    pub async fn client_groups(&self) -> Result<Vec<ClientServerGroupView>> {
        let rows = sqlx::query(
            "SELECT g.group_id, g.name, g.description, \
                    (SELECT COUNT(*) FROM bintier_server_group_members m \
                     JOIN bintier_server_nodes n ON n.node_id = m.node_id \
                     WHERE m.group_id = g.group_id AND n.enabled = 1 \
                       AND n.kernel_version = '2.7.1' AND n.verified_at > 0) AS enabled_node_count \
             FROM bintier_server_groups g \
             ORDER BY g.name COLLATE NOCASE, g.created_at",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let enabled_node_count: i64 = r.get("enabled_node_count");
                ClientServerGroupView {
                    group_id: r.get("group_id"),
                    name: r.get("name"),
                    description: r.get("description"),
                    enabled_node_count: enabled_node_count.max(0) as usize,
                    available: enabled_node_count > 0,
                }
            })
            .collect())
    }

    /// 组内全部已启用节点端点（仅中心内部与管理员节点管理接口使用）。
    async fn enabled_endpoints(&self, group_id: &str) -> Result<Vec<String>> {
        Ok(self
            .enabled_nodes(group_id)
            .await?
            .into_iter()
            .map(|(_, endpoint)| endpoint)
            .collect())
    }

    async fn enabled_nodes(&self, group_id: &str) -> Result<Vec<(String, String)>> {
        let rows = sqlx::query(
            "SELECT n.node_id, n.endpoint FROM bintier_server_group_members m \
             JOIN bintier_server_nodes n ON n.node_id = m.node_id \
             WHERE m.group_id = ?1 AND n.enabled = 1 \
               AND n.kernel_version = '2.7.1' AND n.verified_at > 0 \
             ORDER BY n.name COLLATE NOCASE, n.node_id",
        )
        .bind(group_id)
        .fetch_all(&self.pool)
        .await?;
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let endpoint: String = row.get("endpoint");
            if seen.insert(endpoint.clone()) {
                out.push((row.get("node_id"), endpoint));
            }
        }
        Ok(out)
    }

    async fn groups_have_enforced_rooms(&self, group_ids: &[String]) -> Result<bool> {
        for group_id in group_ids {
            if self.group_has_enforced_rooms(group_id).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn group_has_enforced_rooms(&self, group_id: &str) -> Result<bool> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_room_server_groups rg \
             JOIN bintier_relay_policies p \
               ON p.user_id = rg.user_id AND p.network_id = rg.network_id \
             WHERE rg.group_id = ?1",
        )
        .bind(group_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(count > 0)
    }

    pub async fn validate_group_relay_capable(&self, group_id: &str) -> Result<()> {
        let nodes = self.enabled_nodes(group_id).await?;
        if nodes.is_empty() {
            return Err(ServerGroupError::Conflict(
                "所选服务器组暂无可用的 EasyTier 服务器节点，无法启用受管速率或流量额度"
                    .to_string(),
            ));
        }
        if nodes.iter().any(|(_, endpoint)| !is_tcp_endpoint(endpoint)) {
            return Err(ServerGroupError::Conflict(
                "所选服务器组包含非 tcp:// 节点，无法保证全部节点经过受管数据面"
                    .to_string(),
            ));
        }
        Ok(())
    }

    pub async fn validate_users_relay_capable(&self, user_ids: &[i64]) -> Result<()> {
        for user_id in user_ids {
            let room_ids: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM networks WHERE user_id = ?1 ORDER BY id",
            )
            .bind(user_id)
            .fetch_all(&self.pool)
            .await?;
            for network_id in room_ids {
                let group_id: Option<String> = sqlx::query_scalar(
                    "SELECT group_id FROM bintier_room_server_groups \
                     WHERE user_id = ?1 AND network_id = ?2",
                )
                .bind(user_id)
                .bind(&network_id)
                .fetch_optional(&self.pool)
                .await?;
                let Some(group_id) = group_id else {
                    return Err(ServerGroupError::Conflict(
                        "账号存在未绑定可用服务器组的历史房间，不能启用受管速率或流量额度"
                            .to_string(),
                    ));
                };
                self.validate_group_relay_capable(&group_id).await?;
            }
        }
        Ok(())
    }

    pub async fn global_networking_mode(&self) -> Result<GlobalNetworkingMode> {
        let raw: Option<String> =
            sqlx::query_scalar("SELECT mode FROM bintier_network_policy WHERE id = 1")
                .fetch_optional(&self.pool)
                .await?;
        match raw.as_deref() {
            None => Ok(GlobalNetworkingMode::P2pFirst),
            Some(mode) => GlobalNetworkingMode::parse(mode),
        }
    }

    async fn validate_global_relay_required(&self) -> Result<()> {
        if !self
            .relay_config
            .as_ref()
            .map(|config| config.enabled)
            .unwrap_or(false)
        {
            return Err(ServerGroupError::Conflict(
                "当前部署未启用受管中继数据面，不能切换到强制中继".to_string(),
            ));
        }
        let total_rooms: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM networks")
            .fetch_one(&self.pool)
            .await?;
        let bound_rooms: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_room_server_groups rg \
             JOIN networks n ON n.user_id = rg.user_id AND n.id = rg.network_id",
        )
        .fetch_one(&self.pool)
        .await?;
        let unbound = (total_rooms - bound_rooms).max(0);
        if unbound > 0 {
            return Err(ServerGroupError::Conflict(format!(
                "强制中继要求所有现有房间绑定可用服务器组，仍有 {unbound} 个房间未绑定"
            )));
        }
        let group_ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT group_id FROM bintier_room_server_groups \
             ORDER BY group_id",
        )
        .fetch_all(&self.pool)
        .await?;
        for group_id in group_ids {
            self.validate_group_relay_capable(&group_id).await?;
        }
        Ok(())
    }

    pub async fn network_policy(&self) -> Result<NetworkPolicyView> {
        let mode = self.global_networking_mode().await?;
        let updated_at: Option<i64> =
            sqlx::query_scalar("SELECT updated_at FROM bintier_network_policy WHERE id = 1")
                .fetch_optional(&self.pool)
                .await?;
        let total_rooms: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM networks")
            .fetch_one(&self.pool)
            .await?;
        let bound_room_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_room_server_groups rg \
             JOIN networks n ON n.user_id = rg.user_id AND n.id = rg.network_id",
        )
        .fetch_one(&self.pool)
        .await?;
        let quota_protected_room_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_relay_policies \
             WHERE upload_bps IS NOT NULL OR download_bps IS NOT NULL \
                OR quota_bytes IS NOT NULL",
        )
        .fetch_one(&self.pool)
        .await?;
        let gateway_enabled = self
            .relay_config
            .as_ref()
            .map(|config| config.enabled)
            .unwrap_or(false);
        let traffic_limits_available = self
            .relay_config
            .as_ref()
            .map(|config| config.enabled && config.traffic_limits_enabled)
            .unwrap_or(false);
        let (relay_required_available, relay_required_reason) =
            match self.validate_global_relay_required().await {
                Ok(()) => (true, None),
                Err(ServerGroupError::Conflict(message) | ServerGroupError::Invalid(message)) => {
                    (false, Some(message))
                }
                Err(error) => return Err(error),
            };
        Ok(NetworkPolicyView {
            mode,
            updated_at,
            gateway_enabled,
            traffic_limits_available,
            relay_required_available,
            relay_required_reason,
            bound_room_count: bound_room_count.max(0) as usize,
            unbound_room_count: (total_rooms - bound_room_count).max(0) as usize,
            quota_protected_room_count: quota_protected_room_count.max(0) as usize,
        })
    }

    pub async fn set_global_networking_mode(&self, mode: GlobalNetworkingMode) -> Result<()> {
        let policy_guard = self.acquire_shared_lock("network-policy").await?;
        if mode == GlobalNetworkingMode::RelayRequired {
            self.validate_global_relay_required().await?;
        }
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        policy_guard.verify_in(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO bintier_network_policy (id, mode, updated_at) \
             VALUES (1, ?1, ?2) \
             ON CONFLICT(id) DO UPDATE SET \
                mode = excluded.mode, updated_at = excluded.updated_at",
        )
        .bind(mode.as_str())
        .bind(now_secs())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn group_peer_urls(&self, group_id: &str) -> Result<Vec<String>> {
        let exists = sqlx::query_scalar::<_, String>(
            "SELECT group_id FROM bintier_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&self.pool)
        .await?;
        if exists.is_none() {
            return Err(ServerGroupError::NotFound("服务器组不存在"));
        }
        let urls = self.enabled_endpoints(group_id).await?;
        if urls.is_empty() {
            return Err(ServerGroupError::Conflict(
                "该服务器组暂无可用的 EasyTier 服务器节点".to_string(),
            ));
        }
        Ok(urls)
    }

    // -- 房间动态绑定 --------------------------------------------------------

    pub async fn bind_room(
        &self,
        user_id: i64,
        network_id: &str,
        group_id: &str,
    ) -> Result<()> {
        let topology_guard = self.acquire_topology_lock().await?;
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        topology_guard.verify_in(&mut *tx).await?;
        let exists = sqlx::query_scalar::<_, String>(
            "SELECT group_id FROM bintier_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&mut *tx)
        .await?;
        if exists.is_none() {
            return Err(ServerGroupError::NotFound("服务器组不存在"));
        }
        sqlx::query(
            "INSERT INTO bintier_room_server_groups \
                (user_id, network_id, group_id, bound_at, config_generation) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(user_id, network_id) DO UPDATE SET \
                group_id = excluded.group_id, bound_at = excluded.bound_at, \
                config_generation = excluded.config_generation",
        )
        .bind(user_id)
        .bind(network_id)
        .bind(group_id)
        .bind(now_secs())
        .bind(new_config_generation())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn unbind_room(&self, user_id: i64, network_id: &str) -> Result<()> {
        let topology_guard = self.acquire_topology_lock().await?;
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        topology_guard.verify_in(&mut *tx).await?;
        sqlx::query(
            "DELETE FROM bintier_room_server_groups \
             WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(user_id)
        .bind(network_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.relay_store
            .delete_room_routes(&RoomKey {
                user_id,
                network_id: network_id.to_string(),
            })
            .await?;
        Ok(())
    }

    pub async fn room_group_peer_urls(
        &self,
        user_id: i64,
        network_id: &str,
    ) -> Result<Option<Vec<String>>> {
        let group_id: Option<String> = sqlx::query_scalar(
            "SELECT group_id FROM bintier_room_server_groups \
             WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(user_id)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(group_id) = group_id else {
            return Ok(None);
        };
        let room = RoomKey {
            user_id,
            network_id: network_id.to_string(),
        };
        if let Some(policy) = self.relay_store.policy_for_room(&room).await? {
            let Some(config) = self
                .relay_config
                .as_ref()
                .filter(|config| {
                    config.enabled
                        && (!policy_has_traffic_limits(&policy) || config.traffic_limits_enabled)
                })
            else {
                self.relay_store.delete_room_routes(&room).await?;
                self.fail_closed_room_peers(user_id, network_id).await?;
                return Err(ServerGroupError::Conflict(
                    "受管中继未启用或强制能力未验证，无法下发受管房间入口".to_string(),
                ));
            };
            let routes = self.relay_store.list_routes_for_room(&room).await?;
            if routes.is_empty() {
                return Err(ServerGroupError::Conflict(
                    "受管中继入口尚未就绪，请稍后重试".to_string(),
                ));
            }
            return Ok(Some(
                routes
                    .iter()
                    .map(|route| config.public_endpoint(route.bind_port))
                    .collect(),
            ));
        }
        Ok(Some(self.group_peer_urls(&group_id).await?))
    }

    /// 用服务器组当前全部已启用节点刷新某个组的全部绑定房间。
    ///
    /// 只修改官方 `networks` 表的 `peer_urls` / `networking_method`；官方
    /// easytier-web 的 central reconciler 会据此重新编译并发布新 revision。
    /// 返回配置确实发生变化的房间（`user_id`, `network_id`）。
    pub async fn refresh_group_rooms(&self, group_id: &str) -> Result<Vec<(i64, String)>> {
        let refresh_guard = self.acquire_refresh_lock(group_id).await?;
        let exists = sqlx::query_scalar::<_, String>(
            "SELECT group_id FROM bintier_server_groups WHERE group_id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&self.pool)
        .await?;
        if exists.is_none() {
            return Err(ServerGroupError::NotFound("服务器组不存在"));
        }
        let bindings = sqlx::query(
            "SELECT user_id, network_id FROM bintier_room_server_groups \
             WHERE group_id = ?1 ORDER BY user_id, network_id",
        )
        .bind(group_id)
        .fetch_all(&self.pool)
        .await?;
        if bindings.is_empty() {
            return Ok(Vec::new());
        }
        let nodes = self.enabled_nodes(group_id).await?;
        let direct_urls: Vec<String> = nodes
            .iter()
            .map(|(_, endpoint)| endpoint.clone())
            .collect();
        let mut changed = Vec::new();
        let mut degraded_rooms = 0usize;
        for row in bindings {
            refresh_guard.verify().await?;
            let user_id: i64 = row.get("user_id");
            let network_id: String = row.get("network_id");
            let existing = sqlx::query(
                "SELECT peer_urls, networking_method FROM networks \
                 WHERE user_id = ?1 AND id = ?2",
            )
            .bind(user_id)
            .bind(&network_id)
            .fetch_optional(&self.pool)
            .await?;
            let Some(existing) = existing else {
                sqlx::query(
                    "DELETE FROM bintier_room_server_groups \
                     WHERE user_id = ?1 AND network_id = ?2",
                )
                .bind(user_id)
                .bind(&network_id)
                .execute(&self.pool)
                .await?;
                continue;
            };
            let room = RoomKey {
                user_id,
                network_id: network_id.clone(),
            };
            let policy = self.relay_store.policy_for_room(&room).await?;
            let enforced = policy.is_some();
            let traffic_limited = policy
                .as_ref()
                .map(policy_has_traffic_limits)
                .unwrap_or(false);
            let flags_changed = if enforced {
                self.enforce_room_p2p_flags(&room).await?
            } else {
                self.restore_room_p2p_flags(&room).await?
            };
            let old_peers: Option<String> = existing.try_get("peer_urls").ok();
            let old_method: Option<String> = existing.try_get("networking_method").ok();
            let (networking_method, peer_json, degraded) = if enforced {
                let ready_config = self.relay_config.as_ref().filter(|config| {
                    config.enabled && (!traffic_limited || config.traffic_limits_enabled)
                });
                if ready_config.is_none() || nodes.is_empty() {
                    self.relay_store
                        .clear_room_routes_with_network_entry(&room, "Standalone", "[]")
                        .await?;
                    ("Standalone", "[]".to_string(), true)
                } else if nodes.iter().any(|(_, endpoint)| !is_tcp_endpoint(endpoint)) {
                    self.relay_store
                        .clear_room_routes_with_network_entry(&room, "Standalone", "[]")
                        .await?;
                    ("Standalone", "[]".to_string(), true)
                } else {
                    let config = ready_config.expect("ready_config 已在上面检查");
                    match self
                        .relay_store
                        .reconcile_node_routes_with_network_entry(
                            &room,
                            &config.bind_host,
                            config.port_start,
                            config.port_end,
                            &nodes,
                            now_secs(),
                            "Manual",
                            |port| config.public_endpoint(port),
                        )
                        .await
                    {
                        Ok(peer_json) => ("Manual", peer_json, false),
                        Err(_) => {
                            self.relay_store
                                .clear_room_routes_with_network_entry(
                                    &room,
                                    "Standalone",
                                    "[]",
                                )
                                .await?;
                            ("Standalone", "[]".to_string(), true)
                        }
                    }
                }
            } else {
                let (networking_method, peer_urls, degraded) = if direct_urls.is_empty() {
                    ("Standalone", Vec::new(), true)
                } else {
                    ("Manual", direct_urls.clone(), false)
                };
                let peer_json = serde_json::to_string(&peer_urls)?;
                self.relay_store
                    .clear_room_routes_with_network_entry(
                        &room,
                        networking_method,
                        &peer_json,
                    )
                    .await?;
                (networking_method, peer_json, degraded)
            };
            if degraded {
                degraded_rooms += 1;
            }
            let peers_changed = old_peers.as_deref() != Some(peer_json.as_str())
                || old_method.as_deref() != Some(networking_method);
            if peers_changed || flags_changed {
                sqlx::query(
                    "UPDATE bintier_room_server_groups SET config_generation = ?1 \
                     WHERE user_id = ?2 AND network_id = ?3",
                )
                .bind(new_config_generation())
                .bind(user_id)
                .bind(&network_id)
                .execute(&self.pool)
                .await?;
                changed.push((user_id, network_id));
            }
        }
        if degraded_rooms > 0 {
            tracing::warn!(
                degraded_rooms,
                "部分受管房间因服务器组或中继不可用已 fail-closed"
            );
        }
        Ok(changed)
    }

    /// 刷新单个房间所绑定服务器组的配置，用于成员变化后立即补齐覆盖配置。
    pub async fn refresh_room(
        &self,
        user_id: i64,
        network_id: &str,
    ) -> Result<Vec<(i64, String)>> {
        let group_id: Option<String> = sqlx::query_scalar(
            "SELECT group_id FROM bintier_room_server_groups \
             WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(user_id)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?;
        match group_id {
            Some(group_id) => self.refresh_group_rooms(&group_id).await,
            None => Ok(Vec::new()),
        }
    }

    fn enforced_p2p_keys() -> [(&'static str, Value); 6] {
        [
            ("disable_p2p", json!(true)),
            ("need_p2p", json!(false)),
            ("lazy_p2p", json!(false)),
            ("p2p_only", json!(false)),
            ("disable_udp_hole_punching", json!(true)),
            ("disable_tcp_hole_punching", json!(true)),
        ]
    }

    async fn enforce_room_p2p_flags(&self, room: &RoomKey) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let has_members_table: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name = 'network_members'",
        )
        .fetch_one(&mut *tx)
        .await?;
        if has_members_table == 0 {
            tx.commit().await?;
            return Ok(false);
        }
        let members = sqlx::query(
            "SELECT id, override_config FROM network_members \
             WHERE user_id = ?1 AND network_id = ?2 ORDER BY device_id, id",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .fetch_all(&mut *tx)
        .await?;
        let states = sqlx::query(
            "SELECT member_id, original_keys, original_was_null, applied_override \
             FROM bintier_relay_member_overrides \
             WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut states: HashMap<String, (Value, bool, Option<String>)> = states
            .into_iter()
            .map(|row| {
                let raw: String = row.get("original_keys");
                let parsed: Value = serde_json::from_str(&raw).map_err(|_| {
                    ServerGroupError::Conflict(
                        "受管房间的成员覆盖状态损坏，请由管理员核对".to_string(),
                    )
                })?;
                Ok((
                    row.get("member_id"),
                    (
                        parsed,
                        row.get::<i64, _>("original_was_null") != 0,
                        row.get("applied_override"),
                    ),
                ))
            })
            .collect::<Result<_>>()?;
        let now = now_secs();
        let enforced = Self::enforced_p2p_keys();
        let mut member_changed = false;
        for row in members {
            let member_id: String = row.get("id");
            let current_raw: Option<String> = row.get("override_config");
            let was_null = current_raw.is_none();
            let mut current = parse_override_object(current_raw.as_deref())?;
            let (original_keys, original_was_null, applied) = match states.remove(&member_id) {
                Some((original_keys, original_was_null, applied)) => {
                    let mut original_keys = original_keys
                        .as_object()
                        .cloned()
                        .ok_or_else(|| {
                            ServerGroupError::Conflict(
                                "受管房间的成员覆盖状态损坏，请由管理员核对".to_string(),
                            )
                        })?;
                    for (key, expected) in &enforced {
                        if current.get(*key) != Some(expected) {
                            match current.get(*key) {
                                Some(value) => {
                                    original_keys.insert((*key).to_string(), value.clone());
                                }
                                None => {
                                    original_keys.remove(*key);
                                }
                            }
                        }
                    }
                    (
                        Value::Object(original_keys),
                        original_was_null,
                        applied,
                    )
                }
                None => {
                    let mut original_keys = serde_json::Map::new();
                    for (key, _) in &enforced {
                        if let Some(value) = current.get(*key) {
                            original_keys.insert((*key).to_string(), value.clone());
                        }
                    }
                    (Value::Object(original_keys), was_null, None)
                }
            };
            for (key, value) in &enforced {
                current.insert((*key).to_string(), value.clone());
            }
            let next_raw = serde_json::to_string(&Value::Object(current))?;
            if applied.as_deref() != Some(next_raw.as_str()) {
                let result = sqlx::query(
                    "UPDATE network_members SET override_config = ?1 \
                     WHERE user_id = ?2 AND network_id = ?3 AND id = ?4",
                )
                .bind(&next_raw)
                .bind(room.user_id)
                .bind(&room.network_id)
                .bind(&member_id)
                .execute(&mut *tx)
                .await?;
                if result.rows_affected() > 0 {
                    member_changed = true;
                }
            }
            sqlx::query(
                "INSERT INTO bintier_relay_member_overrides \
                 (user_id, network_id, member_id, original_keys, original_was_null, \
                  applied_override, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                 ON CONFLICT(user_id, network_id, member_id) DO UPDATE SET \
                  original_keys = excluded.original_keys, \
                  original_was_null = excluded.original_was_null, \
                  applied_override = excluded.applied_override, \
                  updated_at = excluded.updated_at",
            )
            .bind(room.user_id)
            .bind(&room.network_id)
            .bind(&member_id)
            .bind(serde_json::to_string(&original_keys)?)
            .bind(i64::from(original_was_null))
            .bind(&next_raw)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "DELETE FROM bintier_relay_member_overrides \
             WHERE user_id = ?1 AND network_id = ?2 AND member_id NOT IN ( \
               SELECT id FROM network_members WHERE user_id = ?1 AND network_id = ?2)",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(member_changed)
    }

    async fn restore_room_p2p_flags(&self, room: &RoomKey) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let has_members_table: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name = 'network_members'",
        )
        .fetch_one(&mut *tx)
        .await?;
        if has_members_table == 0 {
            sqlx::query(
                "DELETE FROM bintier_relay_member_overrides \
                 WHERE user_id = ?1 AND network_id = ?2",
            )
            .bind(room.user_id)
            .bind(&room.network_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(false);
        }
        let states = sqlx::query(
            "SELECT member_id, original_keys, original_was_null, applied_override \
             FROM bintier_relay_member_overrides \
             WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .fetch_all(&mut *tx)
        .await?;
        let enforced = Self::enforced_p2p_keys();
        let mut member_changed = false;
        for state in states {
            let member_id: String = state.get("member_id");
            let original_raw: String = state.get("original_keys");
            let original_keys: Value = serde_json::from_str(&original_raw).map_err(|_| {
                ServerGroupError::Conflict(
                    "受管房间的成员覆盖状态损坏，请由管理员核对".to_string(),
                )
            })?;
            let original_keys = original_keys.as_object().ok_or_else(|| {
                ServerGroupError::Conflict(
                    "受管房间的成员覆盖状态损坏，请由管理员核对".to_string(),
                )
            })?;
            let original_was_null = state.get::<i64, _>("original_was_null") != 0;
            let applied: Option<String> = state.get("applied_override");
            let current_raw: Option<String> = sqlx::query_scalar(
                "SELECT override_config FROM network_members \
                 WHERE user_id = ?1 AND network_id = ?2 AND id = ?3",
            )
            .bind(room.user_id)
            .bind(&room.network_id)
            .bind(&member_id)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
            if let Some(current_raw) = current_raw {
                let mut current = parse_override_object(Some(&current_raw))?;
                for (key, expected) in &enforced {
                    if current.get(*key) == Some(expected) {
                        match original_keys.get(*key) {
                            Some(value) => {
                                current.insert((*key).to_string(), value.clone());
                            }
                            None => {
                                current.remove(*key);
                            }
                        }
                    }
                }
                let next_raw = if original_was_null
                    && current.is_empty()
                    && applied.as_deref() == Some(current_raw.as_str())
                {
                    None
                } else {
                    Some(serde_json::to_string(&Value::Object(current))?)
                };
                if next_raw.as_deref() != Some(current_raw.as_str()) {
                    let result = sqlx::query(
                        "UPDATE network_members SET override_config = ?1 \
                         WHERE user_id = ?2 AND network_id = ?3 AND id = ?4",
                    )
                    .bind(next_raw)
                    .bind(room.user_id)
                    .bind(&room.network_id)
                    .bind(&member_id)
                    .execute(&mut *tx)
                    .await?;
                    if result.rows_affected() > 0 {
                        member_changed = true;
                    }
                }
            }
        }
        sqlx::query(
            "DELETE FROM bintier_relay_member_overrides \
             WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(member_changed)
    }

    pub async fn refresh_user_rooms(&self, user_id: i64) -> Result<Vec<(i64, String)>> {
        let group_ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT group_id FROM bintier_room_server_groups WHERE user_id = ?1",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        let mut changed = Vec::new();
        for group_id in group_ids {
            changed.extend(self.refresh_group_rooms(&group_id).await?);
        }
        Ok(changed)
    }

    async fn fail_closed_room_peers(&self, user_id: i64, network_id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE networks SET networking_method = 'Standalone', peer_urls = '[]' \
             WHERE user_id = ?1 AND id = ?2",
        )
        .bind(user_id)
        .bind(network_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 进程启动与定期对账：确保所有绑定房间与服务器组当前成员一致。
    pub async fn refresh_all_bound_rooms(&self) -> Result<Vec<(i64, String)>> {
        let mut tx = crate::sqlite_tx::begin_immediate(&self.pool).await?;
        sqlx::query(
            "DELETE FROM bintier_room_server_groups \
             WHERE NOT EXISTS ( \
               SELECT 1 FROM networks n \
               WHERE n.user_id = bintier_room_server_groups.user_id \
                 AND n.id = bintier_room_server_groups.network_id \
             )",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM bintier_relay_member_overrides \
             WHERE NOT EXISTS ( \
               SELECT 1 FROM networks n \
               WHERE n.user_id = bintier_relay_member_overrides.user_id \
                 AND n.id = bintier_relay_member_overrides.network_id \
             )",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let group_ids: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT group_id FROM bintier_room_server_groups")
                .fetch_all(&self.pool)
                .await?;
        let mut changed = Vec::new();
        for group_id in group_ids {
            match self.refresh_group_rooms(&group_id).await {
                Ok(list) => changed.extend(list),
                Err(ServerGroupError::Conflict(_)) => {
                    tracing::warn!("服务器组暂无可用的 EasyTier 服务器节点，跳过房间配置刷新");
                }
                Err(e) => return Err(e),
            }
        }
        Ok(changed)
    }

    pub async fn attach_room_groups(
        &self,
        rooms: &mut Value,
        default_owner: Option<i64>,
    ) -> Result<()> {
        let map = self.room_group_map().await?;
        let Some(list) = rooms.get_mut("rooms").and_then(Value::as_array_mut) else {
            return Ok(());
        };
        for room in list.iter_mut() {
            if room.get("is_owner").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            let Some(network_id) = room.get("network_id").and_then(Value::as_str) else {
                continue;
            };
            let owner = room
                .get("user_id")
                .and_then(Value::as_i64)
                .or(default_owner);
            let Some(owner) = owner else { continue };
            let value = map
                .get(&(owner, network_id.to_string()))
                .cloned()
                .unwrap_or(Value::Null);
            if let Some(obj) = room.as_object_mut() {
                obj.insert("server_group".into(), value);
            }
        }
        Ok(())
    }

    pub async fn attach_room_group(&self, room: &mut Value, owner: i64) -> Result<()> {
        let Some(network_id) = room.get("network_id").and_then(Value::as_str) else {
            return Ok(());
        };
        let value = self.room_group_value(owner, network_id).await?;
        if let Some(obj) = room.as_object_mut() {
            obj.insert("server_group".into(), value.unwrap_or(Value::Null));
        }
        Ok(())
    }

    /// 客户端房间列表：补充不透明配置代际与“官方已发布”标记。
    ///
    /// 只有当前查看设备确实为可连接成员时，才检查其官方 managed-config；
    /// 待确认、只读共享不返回服务器组元数据，也不会触发客户端重载。
    pub async fn attach_client_room_groups(
        &self,
        rooms: &mut Value,
        viewer_user_id: i64,
        machine_id: &str,
    ) -> Result<()> {
        let Some(list) = rooms.get_mut("rooms").and_then(Value::as_array_mut) else {
            return Ok(());
        };
        for room in list.iter_mut() {
            let value = self
                .client_room_group_value(room, viewer_user_id, machine_id)
                .await?;
            if let Some(obj) = room.as_object_mut() {
                obj.insert("server_group".into(), value.unwrap_or(Value::Null));
            }
        }
        Ok(())
    }

    pub async fn attach_client_room_group(
        &self,
        room: &mut Value,
        viewer_user_id: i64,
        machine_id: &str,
    ) -> Result<()> {
        let value = self
            .client_room_group_value(room, viewer_user_id, machine_id)
            .await?;
        if let Some(obj) = room.as_object_mut() {
            obj.insert("server_group".into(), value.unwrap_or(Value::Null));
        }
        Ok(())
    }

    async fn client_room_group_value(
        &self,
        room: &Value,
        viewer_user_id: i64,
        machine_id: &str,
    ) -> Result<Option<Value>> {
        let Some(network_id) = room.get("network_id").and_then(Value::as_str) else {
            return Ok(None);
        };
        let shared = room.get("shared").and_then(Value::as_bool).unwrap_or(false);
        let joined = room.get("joined").and_then(Value::as_bool).unwrap_or(false);
        let (owner, instance_id, connectable) = if shared {
            if !joined
                || room.get("share_state").and_then(Value::as_str) != Some("active")
                || room.get("share_access").and_then(Value::as_str) != Some("connect")
            {
                return Ok(None);
            }
            let Some((owner, share_id)) = sqlx::query(
                "SELECT owner_user_id, share_id FROM bintier_room_shares \
                 WHERE friend_user_id = ?1 AND network_id = ?2 AND machine_id = ?3 \
                   AND state = 'active' AND access = 'connect' \
                 ORDER BY rowid DESC LIMIT 1",
            )
            .bind(viewer_user_id)
            .bind(network_id)
            .bind(machine_id)
            .fetch_optional(&self.pool)
            .await?
            .map(|row| (row.get::<i64, _>("owner_user_id"), row.get::<String, _>("share_id")))
            else {
                return Ok(None);
            };
            (owner, share_id, true)
        } else {
            (viewer_user_id, network_id.to_string(), joined)
        };

        let row = sqlx::query(
            "SELECT g.group_id, g.name, rg.config_generation, \
                    (SELECT COUNT(*) FROM bintier_server_group_members m \
                     JOIN bintier_server_nodes n ON n.node_id = m.node_id \
                     WHERE m.group_id = g.group_id AND n.enabled = 1 \
                       AND n.kernel_version = '2.7.1' AND n.verified_at > 0) AS enabled_node_count \
             FROM bintier_room_server_groups rg \
             JOIN bintier_server_groups g ON g.group_id = rg.group_id \
             WHERE rg.user_id = ?1 AND rg.network_id = ?2",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let enabled: i64 = row.get("enabled_node_count");
        let available = enabled > 0;
        let config_synced = if connectable && available {
            self.room_config_synced(
                owner,
                network_id,
                viewer_user_id,
                machine_id,
                &instance_id,
            )
            .await?
        } else {
            false
        };
        Ok(Some(json!({
            "group_id": row.get::<String, _>("group_id"),
            "name": row.get::<String, _>("name"),
            "enabled_node_count": enabled.max(0),
            "available": available,
            "config_generation": row.get::<String, _>("config_generation"),
            "config_synced": config_synced,
        })))
    }

    async fn room_config_synced(
        &self,
        owner: i64,
        network_id: &str,
        viewer_user_id: i64,
        machine_id: &str,
        instance_id: &str,
    ) -> Result<bool> {
        if !self.table_exists("managed_config_revisions").await?
            || !self.table_exists("user_running_network_configs").await?
        {
            return Ok(false);
        }
        let has_revision: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM managed_config_revisions \
             WHERE user_id = ?1 AND device_id = ?2",
        )
        .bind(viewer_user_id)
        .bind(machine_id)
        .fetch_one(&self.pool)
        .await?;
        if has_revision == 0 {
            return Ok(false);
        }
        let expected = sqlx::query(
            "SELECT networking_method, peer_urls FROM networks \
             WHERE user_id = ?1 AND id = ?2",
        )
        .bind(owner)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(expected) = expected else {
            return Ok(false);
        };
        let expected_method: Option<String> = expected.try_get("networking_method").ok();
        let expected_peers_raw: Option<String> = expected.try_get("peer_urls").ok();
        let expected_peers: Vec<String> = expected_peers_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default();

        let actual = sqlx::query(
            "SELECT network_config, disabled FROM user_running_network_configs \
             WHERE user_id = ?1 AND device_id = ?2 AND network_instance_id = ?3 \
               AND source = 'web'",
        )
        .bind(viewer_user_id)
        .bind(machine_id)
        .bind(instance_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(actual) = actual else {
            return Ok(false);
        };
        if actual.get::<i64, _>("disabled") != 0 {
            return Ok(false);
        }
        let raw: String = actual.get("network_config");
        let Ok(config) = serde_json::from_str::<Value>(&raw) else {
            return Ok(false);
        };
        let actual_method = config
            .get("networking_method")
            .or_else(|| config.get("networkingMethod"))
            .and_then(Value::as_str);
        let actual_peers: Vec<String> = config
            .get("peer_urls")
            .or_else(|| config.get("peerUrls"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Ok(methods_match(expected_method.as_deref(), actual_method)
            && peers_match(&expected_peers, &actual_peers))
    }

    async fn table_exists(&self, name: &str) -> Result<bool> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        )
        .bind(name)
        .fetch_one(&self.pool)
        .await?;
        Ok(count > 0)
    }

    async fn room_group_value(&self, user_id: i64, network_id: &str) -> Result<Option<Value>> {
        let row = sqlx::query(
            "SELECT g.group_id, g.name, rg.config_generation, \
                    (SELECT COUNT(*) FROM bintier_server_group_members m \
                     JOIN bintier_server_nodes n ON n.node_id = m.node_id \
                     WHERE m.group_id = g.group_id AND n.enabled = 1 \
                       AND n.kernel_version = '2.7.1' AND n.verified_at > 0) AS enabled_node_count \
             FROM bintier_room_server_groups rg \
             JOIN bintier_server_groups g ON g.group_id = rg.group_id \
             WHERE rg.user_id = ?1 AND rg.network_id = ?2",
        )
        .bind(user_id)
        .bind(network_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| {
            let enabled: i64 = r.get("enabled_node_count");
            json!({
                "group_id": r.get::<String, _>("group_id"),
                "name": r.get::<String, _>("name"),
                "enabled_node_count": enabled.max(0),
                "available": enabled > 0,
                "config_generation": r.get::<String, _>("config_generation"),
                "config_synced": false,
            })
        }))
    }

    async fn room_group_map(&self) -> Result<HashMap<(i64, String), Value>> {
        let rows = sqlx::query(
            "SELECT rg.user_id, rg.network_id, g.group_id, g.name, rg.config_generation, \
                    (SELECT COUNT(*) FROM bintier_server_group_members m \
                     JOIN bintier_server_nodes n ON n.node_id = m.node_id \
                     WHERE m.group_id = g.group_id AND n.enabled = 1 \
                       AND n.kernel_version = '2.7.1' AND n.verified_at > 0) AS enabled_node_count \
             FROM bintier_room_server_groups rg \
             JOIN bintier_server_groups g ON g.group_id = rg.group_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut map = HashMap::new();
        for r in rows {
            let enabled: i64 = r.get("enabled_node_count");
            let value = json!({
                "group_id": r.get::<String, _>("group_id"),
                "name": r.get::<String, _>("name"),
                "enabled_node_count": enabled.max(0),
                "available": enabled > 0,
                "config_generation": r.get::<String, _>("config_generation"),
                "config_synced": false,
            });
            map.insert(
                (r.get::<i64, _>("user_id"), r.get::<String, _>("network_id")),
                value,
            );
        }
        Ok(map)
    }
}

fn new_config_generation() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn methods_match(expected: Option<&str>, actual: Option<&str>) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    match expected.unwrap_or("") {
        "Standalone" => actual == "Standalone",
        "PublicServer" => actual == "PublicServer",
        "Manual" => actual == "Manual",
        _ => false,
    }
}

fn peers_match(expected: &[String], actual: &[String]) -> bool {
    if expected.len() != actual.len() {
        return false;
    }
    let mut expected = expected.to_vec();
    let mut actual = actual.to_vec();
    expected.sort();
    actual.sort();
    expected == actual
}

fn node_view_from_row(row: sqlx::sqlite::SqliteRow) -> ServerNodeView {
    let kernel_version: String = row.get("kernel_version");
    let verified_at: i64 = row.get("verified_at");
    let verified = kernel_version == crate::node_verify::REQUIRED_EASYTIER_VERSION
        && verified_at > 0;
    ServerNodeView {
        node_id: row.get("node_id"),
        name: row.get("name"),
        endpoint: row.get("endpoint"),
        enabled: row.get::<i64, _>("enabled") != 0,
        kernel_version: verified.then_some(kernel_version),
        verified,
        verified_at: verified.then_some(verified_at),
        group_count: row.get::<i64, _>("group_count").max(0) as usize,
        groups: Vec::new(),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_store() -> (ServerGroupStore, String) {
        let path = std::env::temp_dir().join(format!(
            "bintier-server-groups-{}.db",
            uuid::Uuid::new_v4()
        ));
        let dsn = format!("sqlite://{}?mode=rwc", path.display());
        let pool = SqlitePool::connect(&dsn).await.unwrap();
        sqlx::query(
            "CREATE TABLE networks (user_id INTEGER, id TEXT, display_name TEXT, \
                network_name TEXT, networking_method TEXT, virtual_cidr TEXT, \
                secure_mode INTEGER, create_time TEXT, peer_urls TEXT DEFAULT '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, \
                networking_method, virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (7, 'room-1', '华南房间', 'room-1', 'Standalone', '10.144.2.0/24', 1, '1', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        drop(pool);
        let db = path.to_string_lossy().to_string();
        let store = ServerGroupStore::open(&db).await.unwrap();
        (store, db)
    }

    async fn client_config_store() -> (ServerGroupStore, String) {
        let path = std::env::temp_dir().join(format!(
            "bintier-server-group-sync-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = path.to_string_lossy().to_string();
        let pool = SqlitePool::connect(&format!("sqlite://{db}?mode=rwc"))
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE networks (user_id INTEGER, id TEXT, display_name TEXT, \
                network_name TEXT, networking_method TEXT, virtual_cidr TEXT, \
                secure_mode INTEGER, create_time TEXT, peer_urls TEXT DEFAULT '[]')",
            "INSERT INTO networks (user_id, id, display_name, network_name, \
                networking_method, virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (7, 'room-1', '华南房间', 'room-1', 'Standalone', '10.144.2.0/24', 1, '1', '[]')",
            "CREATE TABLE managed_config_revisions ( \
                user_id INTEGER, device_id TEXT, config_revision TEXT)",
            "CREATE TABLE user_running_network_configs ( \
                user_id INTEGER, device_id TEXT, network_instance_id TEXT, \
                network_config TEXT, source TEXT, disabled INTEGER DEFAULT 0)",
            "CREATE TABLE bintier_room_shares ( \
                share_id TEXT PRIMARY KEY, owner_user_id INTEGER, network_id TEXT, \
                friend_user_id INTEGER, machine_id TEXT, state TEXT, access TEXT)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        drop(pool);
        let store = ServerGroupStore::open(&db).await.unwrap();
        (store, db)
    }

    #[tokio::test]
    async fn node_write_paths_enforce_matching_271_verification() {
        let (store, _) = test_store().await;
        let endpoint = "tcp://10.1.1.9:11010";
        let matching = NodeVerification::verified_271(endpoint, now_secs());
        let mismatch =
            NodeVerification::verified_271("tcp://10.1.1.10:11010", now_secs());
        assert!(matches!(
            store
                .create_verified_node("错误端点节点", endpoint, true, &mismatch)
                .await,
            Err(ServerGroupError::Conflict(_))
        ));
        let created = store
            .create_verified_node("已验证节点", endpoint, true, &matching)
            .await
            .unwrap();
        assert_eq!(created.kernel_version.as_deref(), Some("2.7.1"));
        assert!(created.verified);

        let new_endpoint = "udp://10.1.1.11:11010";
        let missing = store
            .update_node_verified(
                &created.node_id,
                ServerNodePatch {
                    name: None,
                    endpoint: Some(new_endpoint.to_string()),
                    enabled: None,
                },
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(missing, ServerGroupError::Conflict(_)));
        let still_old: String = sqlx::query_scalar(
            "SELECT endpoint FROM bintier_server_nodes WHERE node_id = ?1",
        )
        .bind(&created.node_id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(still_old, endpoint);

        let updated_verification = NodeVerification::verified_271(new_endpoint, now_secs());
        let (updated, _) = store
            .update_node_verified(
                &created.node_id,
                ServerNodePatch {
                    name: None,
                    endpoint: Some(new_endpoint.to_string()),
                    enabled: Some(false),
                },
                Some(&updated_verification),
            )
            .await
            .unwrap();
        assert_eq!(updated.endpoint, new_endpoint);
        assert!(!updated.enabled);
        assert!(updated.verified);

        let enable_without_verification = store
            .update_node_verified(
                &created.node_id,
                ServerNodePatch {
                    name: None,
                    endpoint: None,
                    enabled: Some(true),
                },
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            enable_without_verification,
            ServerGroupError::Conflict(_)
        ));
        let enabled = store
            .update_node_verified(
                &created.node_id,
                ServerNodePatch {
                    name: None,
                    endpoint: None,
                    enabled: Some(true),
                },
                Some(&updated_verification),
            )
            .await
            .unwrap()
            .0;
        assert!(enabled.enabled);
        assert!(enabled.verified);
    }

    #[tokio::test]
    async fn unverified_node_rows_fail_closed_in_queries_and_room_refresh() {
        let (store, db) = test_store().await;
        let endpoint = "tcp://10.1.1.8:11010";
        let node = store
            .create_node("历史节点", endpoint, true)
            .await
            .unwrap();
        let group = store
            .create_group("华南节点", "", &[node.node_id.clone()])
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        store.refresh_group_rooms(&group.group_id).await.unwrap();

        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        let initial_peers = serde_json::to_string(&vec![endpoint]).unwrap();
        let (method, peers): (String, String) = sqlx::query_as(
            "SELECT networking_method, peer_urls FROM networks \
             WHERE user_id = 7 AND id = 'room-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(method, "Manual");
        assert_eq!(peers, initial_peers);

        // 模拟旧库或手工改库：enabled 仍为 1，但验证记录被清空。
        sqlx::query(
            "UPDATE bintier_server_nodes \
             SET enabled = 1, kernel_version = '', verified_at = 0 \
             WHERE node_id = ?1",
        )
        .bind(&node.node_id)
        .execute(&pool)
        .await
        .unwrap();

        let groups = store.client_groups().await.unwrap();
        let group_view = groups
            .iter()
            .find(|item| item.group_id == group.group_id)
            .unwrap();
        assert_eq!(group_view.enabled_node_count, 0);
        assert!(!group_view.available);
        assert!(store.enabled_nodes(&group.group_id).await.unwrap().is_empty());
        assert!(store.group_peer_urls(&group.group_id).await.is_err());
        let membership_error = store
            .set_group_nodes(&group.group_id, &[node.node_id.clone()])
            .await
            .unwrap_err();
        assert!(matches!(membership_error, ServerGroupError::Conflict(_)));

        let changed = store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(changed, vec![(7_i64, "room-1".to_string())]);
        let (method, peers): (String, String) = sqlx::query_as(
            "SELECT networking_method, peer_urls FROM networks \
             WHERE user_id = 7 AND id = 'room-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(method, "Standalone");
        assert_eq!(peers, "[]");
    }

    #[tokio::test]
    async fn group_changes_dynamically_refresh_bound_rooms() {
        let (store, db) = test_store().await;
        let n1 = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let n2 = store
            .create_node("华南二区", "udp://10.1.1.2:11010", true)
            .await
            .unwrap();
        let n3 = store
            .create_node("华东备用", "tcp://10.1.1.3:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group("华南节点", "华南机房", &[n1.node_id.clone()])
            .await
            .unwrap();
        let urls = store.group_peer_urls(&group.group_id).await.unwrap();
        assert_eq!(urls, vec!["tcp://10.1.1.1:11010"]);

        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        // 加入第二个节点后，已有房间自动跟随。
        let (_, changed) = store
            .set_group_nodes(
                &group.group_id,
                &[n1.node_id.clone(), n2.node_id.clone()],
            )
            .await
            .unwrap();
        assert_eq!(changed, vec![(7_i64, "room-1".to_string())]);

        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        let (method, peers): (String, String) = sqlx::query_as(
            "SELECT networking_method, peer_urls FROM networks WHERE user_id = 7 AND id = 'room-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(method, "Manual");
        let parsed: Vec<String> = serde_json::from_str(&peers).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains(&"tcp://10.1.1.1:11010".to_string()));
        assert!(parsed.contains(&"udp://10.1.1.2:11010".to_string()));

        // 禁用节点后，配置只保留启用的节点。
        let (_, changed) = store
            .update_node(
                &n1.node_id,
                ServerNodePatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(changed.len(), 1);
        let peers: String = sqlx::query_scalar(
            "SELECT peer_urls FROM networks WHERE user_id = 7 AND id = 'room-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let parsed: Vec<String> = serde_json::from_str(&peers).unwrap();
        assert_eq!(parsed, vec!["udp://10.1.1.2:11010"]);

        // 仍绑定房间时，不允许把最后一个启用节点也禁用或删除。
        let err = store
            .update_node(
                &n2.node_id,
                ServerNodePatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ServerGroupError::Conflict(_)));
        // 也不允许删除仍有房间绑定的服务器组。
        let err = store.delete_group(&group.group_id).await.unwrap_err();
        assert!(matches!(err, ServerGroupError::Conflict(_)));

        // 替换成员为另一个启用节点，房间继续跟随。
        store
            .set_group_nodes(&group.group_id, &[n3.node_id.clone()])
            .await
            .unwrap();
        let peers: String = sqlx::query_scalar(
            "SELECT peer_urls FROM networks WHERE user_id = 7 AND id = 'room-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let parsed: Vec<String> = serde_json::from_str(&peers).unwrap();
        assert_eq!(parsed, vec!["tcp://10.1.1.3:11010"]);
    }

    #[tokio::test]
    async fn concurrent_node_disables_cannot_empty_a_bound_group() {
        let (store, db) = test_store().await;
        let store = Arc::new(store);
        let first = store
            .create_node("并发节点一", "tcp://10.2.0.1:11010", true)
            .await
            .unwrap();
        let second = store
            .create_node("并发节点二", "tcp://10.2.0.2:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group(
                "并发保护组",
                "",
                &[first.node_id.clone(), second.node_id.clone()],
            )
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();

        let first_store = store.clone();
        let second_store = store.clone();
        let first_id = first.node_id.clone();
        let second_id = second.node_id.clone();
        let (first_result, second_result) = tokio::join!(
            first_store.update_node(
                &first_id,
                ServerNodePatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            ),
            second_store.update_node(
                &second_id,
                ServerNodePatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
        );
        assert_eq!(
            usize::from(first_result.is_ok()) + usize::from(second_result.is_ok()),
            1,
            "两个并发停用请求只能有一个成功"
        );
        assert!(matches!(
            first_result.err().or_else(|| second_result.err()),
            Some(ServerGroupError::Conflict(_))
        ));

        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        let enabled: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_server_group_members m \
             JOIN bintier_server_nodes n ON n.node_id = m.node_id \
             WHERE m.group_id = ?1 AND n.enabled = 1",
        )
        .bind(&group.group_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(enabled, 1, "仍有房间绑定时必须保留至少一个启用节点");
    }

    #[tokio::test]
    async fn concurrent_node_disables_are_serialized_across_stores() {
        let (first_store, db) = test_store().await;
        let second_store = ServerGroupStore::open(&db).await.unwrap();
        let first_store = Arc::new(first_store);
        let second_store = Arc::new(second_store);
        let first = first_store
            .create_node("跨实例节点一", "tcp://10.2.1.1:11010", true)
            .await
            .unwrap();
        let second = first_store
            .create_node("跨实例节点二", "tcp://10.2.1.2:11010", true)
            .await
            .unwrap();
        let group = first_store
            .create_group(
                "跨实例保护组",
                "",
                &[first.node_id.clone(), second.node_id.clone()],
            )
            .await
            .unwrap();
        first_store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();

        let first_id = first.node_id.clone();
        let second_id = second.node_id.clone();
        let (first_result, second_result) = tokio::join!(
            first_store.update_node(
                &first_id,
                ServerNodePatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            ),
            second_store.update_node(
                &second_id,
                ServerNodePatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
        );
        assert_eq!(
            usize::from(first_result.is_ok()) + usize::from(second_result.is_ok()),
            1,
            "共享数据库的两个控制面实例只能有一个停用最后节点"
        );
        assert!(matches!(
            first_result.err().or_else(|| second_result.err()),
            Some(ServerGroupError::Conflict(_))
        ));

        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        let enabled: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM bintier_server_group_members m \
             JOIN bintier_server_nodes n ON n.node_id = m.node_id \
             WHERE m.group_id = ?1 AND n.enabled = 1",
        )
        .bind(&group.group_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(enabled, 1, "跨实例并发停用后仍必须保留一个启用节点");
    }

    #[tokio::test]
    async fn topology_lease_lock_is_exclusive_across_stores() {
        let (first_store, db) = test_store().await;
        let second_store = Arc::new(ServerGroupStore::open(&db).await.unwrap());
        let guard = first_store.acquire_topology_lock().await.unwrap();
        let waiting = tokio::spawn(async move { second_store.acquire_topology_lock().await });
        tokio::time::sleep(std::time::Duration::from_millis(90)).await;
        assert!(!waiting.is_finished());
        guard.release().await;
        let next_guard = tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        next_guard.release().await;
    }

    #[tokio::test]
    async fn refresh_lease_locks_are_scoped_by_group_across_stores() {
        let (first_store, db) = test_store().await;
        let second_store = Arc::new(ServerGroupStore::open(&db).await.unwrap());
        let first = Arc::new(first_store);
        let held = first.acquire_refresh_lock("group-a").await.unwrap();
        let other_group = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            second_store.acquire_refresh_lock("group-b"),
        )
        .await
        .unwrap()
        .unwrap();
        other_group.release().await;

        let waiting_store = second_store.clone();
        let waiting = tokio::spawn(async move {
            waiting_store.acquire_refresh_lock("group-a").await
        });
        tokio::time::sleep(std::time::Duration::from_millis(90)).await;
        assert!(!waiting.is_finished(), "同一服务器组的刷新必须跨实例互斥");
        held.release().await;
        let next = tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        next.release().await;
    }

    #[tokio::test]
    async fn admin_node_views_echo_endpoint_while_group_and_client_views_do_not() {
        let (store, _db) = test_store().await;
        let node = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group("华南节点", "华南机房", &[node.node_id.clone()])
            .await
            .unwrap();
        let admin_json = serde_json::to_string(&store.list_nodes().await.unwrap()).unwrap();
        assert!(admin_json.contains("\"endpoint\":\"tcp://10.1.1.1:11010\""));
        let groups_json = serde_json::to_string(&store.list_groups().await.unwrap()).unwrap();
        assert!(!groups_json.contains("10.1.1.1"));
        assert!(!groups_json.contains("tcp://"));
        let client_json =
            serde_json::to_string(&store.client_groups().await.unwrap()).unwrap();
        assert!(client_json.contains("华南节点"));
        assert!(!client_json.contains("10.1.1.1"));
        assert!(!client_json.contains("tcp://"));
        assert!(!client_json.contains("华南一区"));
        assert_eq!(group.enabled_node_count, 1);
    }

    #[tokio::test]
    async fn client_room_group_waits_for_official_config_and_exposes_no_endpoints() {
        let (store, db) = client_config_store().await;
        let first = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let second = store
            .create_node("华南二区", "tcp://10.1.1.2:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group("华南节点", "华南机房", &[first.node_id.clone()])
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        let changed = store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(changed, vec![(7, "room-1".to_string())]);
        let generation_one: String = sqlx::query_scalar(
            "SELECT config_generation FROM bintier_room_server_groups \
             WHERE user_id = 7 AND network_id = 'room-1'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        let expected_one: Vec<String> = vec!["tcp://10.1.1.1:11010".to_string()];
        let config_one = json!({
            "networking_method": "Manual",
            "peer_urls": expected_one,
        });

        let mut rooms = json!({"rooms": [{
            "network_id": "room-1",
            "joined": true,
            "shared": false,
            "is_owner": true
        }]});
        store
            .attach_client_room_groups(&mut rooms, 7, "machine-1")
            .await
            .unwrap();
        assert_eq!(rooms["rooms"][0]["server_group"]["config_synced"], false);
        assert_eq!(
            rooms["rooms"][0]["server_group"]["config_generation"],
            generation_one
        );
        let visible = serde_json::to_string(&rooms).unwrap();
        assert!(!visible.contains("10.1.1.1"));
        assert!(!visible.contains("tcp://"));

        sqlx::query(
            "INSERT INTO managed_config_revisions \
             (user_id, device_id, config_revision) VALUES (7, 'machine-1', 'revision-1')",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO user_running_network_configs \
             (user_id, device_id, network_instance_id, network_config, source, disabled) \
             VALUES (7, 'machine-1', 'room-1', ?1, 'web', 0)",
        )
        .bind(config_one.to_string())
        .execute(&store.pool)
        .await
        .unwrap();
        store
            .attach_client_room_groups(&mut rooms, 7, "machine-1")
            .await
            .unwrap();
        assert_eq!(rooms["rooms"][0]["server_group"]["config_synced"], true);

        store
            .set_group_nodes(
                &group.group_id,
                &[first.node_id.clone(), second.node_id.clone()],
            )
            .await
            .unwrap();
        let generation_two: String = sqlx::query_scalar(
            "SELECT config_generation FROM bintier_room_server_groups \
             WHERE user_id = 7 AND network_id = 'room-1'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_ne!(generation_one, generation_two);
        store
            .attach_client_room_groups(&mut rooms, 7, "machine-1")
            .await
            .unwrap();
        assert_eq!(rooms["rooms"][0]["server_group"]["config_synced"], false);
        assert_eq!(
            rooms["rooms"][0]["server_group"]["config_generation"],
            generation_two
        );

        let expected_two = vec![
            "tcp://10.1.1.1:11010".to_string(),
            "tcp://10.1.1.2:11010".to_string(),
        ];
        sqlx::query(
            "UPDATE user_running_network_configs SET network_config = ?1 \
             WHERE user_id = 7 AND device_id = 'machine-1' \
               AND network_instance_id = 'room-1'",
        )
        .bind(
            json!({
                "networking_method": "Manual",
                "peer_urls": expected_two,
            })
            .to_string(),
        )
        .execute(&store.pool)
        .await
        .unwrap();
        store
            .attach_client_room_groups(&mut rooms, 7, "machine-1")
            .await
            .unwrap();
        assert_eq!(rooms["rooms"][0]["server_group"]["config_synced"], true);

        sqlx::query(
            "INSERT INTO bintier_room_shares \
             (share_id, owner_user_id, network_id, friend_user_id, machine_id, state, access) \
             VALUES ('share-1', 7, 'room-1', 9, 'machine-2', 'active', 'connect')",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO managed_config_revisions \
             (user_id, device_id, config_revision) VALUES (9, 'machine-2', 'revision-2')",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO user_running_network_configs \
             (user_id, device_id, network_instance_id, network_config, source, disabled) \
             VALUES (9, 'machine-2', 'share-1', ?1, 'web', 0)",
        )
        .bind(
            json!({
                "networking_method": "Manual",
                "peer_urls": [
                    "tcp://10.1.1.1:11010",
                    "tcp://10.1.1.2:11010"
                ],
            })
            .to_string(),
        )
        .execute(&store.pool)
        .await
        .unwrap();
        let mut shared = json!({"rooms": [{
            "network_id": "room-1",
            "joined": true,
            "shared": true,
            "is_owner": false,
            "share_state": "active",
            "share_access": "connect"
        }]});
        store
            .attach_client_room_groups(&mut shared, 9, "machine-2")
            .await
            .unwrap();
        assert_eq!(shared["rooms"][0]["server_group"]["config_synced"], true);
        let shared_visible = serde_json::to_string(&shared).unwrap();
        assert!(!shared_visible.contains("10.1.1.2"));
        assert!(!shared_visible.contains("tcp://"));

        let mut read_only = json!({"rooms": [{
            "network_id": "room-1",
            "joined": false,
            "shared": true,
            "is_owner": false,
            "share_state": "active",
            "share_access": "view"
        }]});
        store
            .attach_client_room_groups(&mut read_only, 9, "machine-2")
            .await
            .unwrap();
        assert!(read_only["rooms"][0]["server_group"].is_null());
        let _ = std::fs::remove_file(db);
    }

    async fn relay_test_store() -> (ServerGroupStore, Arc<RelayStore>, String) {
        let path = std::env::temp_dir().join(format!(
            "bintier-server-groups-relay-{}.db",
            uuid::Uuid::new_v4()
        ));
        let db = path.to_string_lossy().to_string();
        let pool = SqlitePool::connect(&format!("sqlite://{db}?mode=rwc"))
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE networks (user_id INTEGER, id TEXT, display_name TEXT, \
                network_name TEXT, networking_method TEXT, virtual_cidr TEXT, \
                secure_mode INTEGER, create_time TEXT, peer_urls TEXT DEFAULT '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO networks (user_id, id, display_name, network_name, \
                networking_method, virtual_cidr, secure_mode, create_time, peer_urls) \
             VALUES (7, 'room-1', '华南房间', 'room-1', 'Standalone', '10.144.2.0/24', 1, '1', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE network_members (user_id INTEGER, network_id TEXT, \
                id TEXT, device_id TEXT, override_config TEXT)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO network_members \
             (user_id, network_id, id, device_id, override_config) \
             VALUES (7, 'room-1', 'member-1', 'device-1', ?1)",
        )
        .bind(r#"{"proxy_cidrs":["198.51.100.0/24"],"disable_p2p":false}"#)
        .execute(&pool)
        .await
        .unwrap();
        drop(pool);
        let relay_store = Arc::new(RelayStore::open(&db).await.unwrap());
        let store = ServerGroupStore::open_with_relay(
            &db,
            relay_store.clone(),
            RelayConfig {
                enabled: true,
                traffic_limits_enabled: true,
                bind_host: "127.0.0.1".to_string(),
                public_host: "relay.test.invalid".to_string(),
                port_start: 44_000,
                port_end: 44_010,
            },
        )
        .await
        .unwrap();
        (store, relay_store, db)
    }

    fn enforced_policy() -> bintier_relay_gateway::policy::RoomPolicy {
        let mut policy =
            bintier_relay_gateway::policy::RoomPolicy::unlimited("room-1");
        policy.upload_bps = Some(64 * 1024);
        policy.download_bps = Some(128 * 1024);
        policy
    }

    async fn stored_peers(db: &str) -> Vec<String> {
        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        let raw: String = sqlx::query_scalar(
            "SELECT peer_urls FROM networks WHERE user_id = 7 AND id = 'room-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    async fn stored_method(db: &str) -> String {
        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        sqlx::query_scalar(
            "SELECT networking_method FROM networks WHERE user_id = 7 AND id = 'room-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    }

    async fn stored_member_override(db: &str) -> Value {
        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT override_config FROM network_members \
             WHERE user_id = 7 AND network_id = 'room-1' AND id = 'member-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        serde_json::from_str(raw.as_deref().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn enforced_rooms_use_only_gateway_ports_and_follow_group_changes() {
        let (store, relay_store, db) = relay_test_store().await;
        let n1 = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let n2 = store
            .create_node("华南二区", "tcp://10.1.1.2:11010", true)
            .await
            .unwrap();
        let n3 = store
            .create_node("华东三区", "tcp://10.1.1.3:11010", true)
            .await
            .unwrap();
        let udp = store
            .create_node("UDP 节点", "udp://10.1.1.4:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group(
                "华南节点",
                "华南机房",
                &[n1.node_id.clone(), n2.node_id.clone()],
            )
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        let room = RoomKey {
            user_id: 7,
            network_id: "room-1".to_string(),
        };
        relay_store
            .upsert_policy(&room, &enforced_policy(), 1)
            .await
            .unwrap();
        let changed = store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(changed, vec![(7, "room-1".to_string())]);

        let peers = stored_peers(&db).await;
        assert_eq!(peers.len(), 2);
        assert!(peers.iter().all(|url| url.starts_with("tcp://relay.test.invalid:")));
        assert!(peers.iter().all(|url| !url.contains("10.1.1.")));
        let member_override = stored_member_override(&db).await;
        assert_eq!(member_override["disable_p2p"], true);
        assert_eq!(member_override["need_p2p"], false);
        assert_eq!(member_override["lazy_p2p"], false);
        assert_eq!(member_override["p2p_only"], false);
        assert_eq!(member_override["disable_udp_hole_punching"], true);
        assert_eq!(member_override["disable_tcp_hole_punching"], true);
        assert_eq!(
            member_override["proxy_cidrs"][0],
            "198.51.100.0/24",
            "已有成员覆盖配置必须保留"
        );
        let routes = relay_store.list_routes_for_room(&room).await.unwrap();
        assert_eq!(routes.len(), 2);
        let mut ports: Vec<u16> = routes.iter().map(|route| route.bind_port).collect();
        ports.sort_unstable();
        assert_eq!(ports, vec![44_000, 44_001]);

        let (_, changed) = store
            .set_group_nodes(
                &group.group_id,
                &[n1.node_id.clone(), n2.node_id.clone(), n3.node_id.clone()],
            )
            .await
            .unwrap();
        assert_eq!(changed, vec![(7, "room-1".to_string())]);
        let routes = relay_store.list_routes_for_room(&room).await.unwrap();
        assert_eq!(routes.len(), 3);
        assert!(routes
            .iter()
            .any(|route| route.node_id == n1.node_id && route.bind_port == 44_000));
        assert!(routes
            .iter()
            .any(|route| route.node_id == n2.node_id && route.bind_port == 44_001));
        assert!(routes
            .iter()
            .any(|route| route.node_id == n3.node_id && route.bind_port == 44_002));

        let err = store
            .update_node(
                &n2.node_id,
                ServerNodePatch {
                    endpoint: Some("udp://10.1.1.2:11010".to_string()),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ServerGroupError::Conflict(_)));
        let err = store
            .set_group_nodes(
                &group.group_id,
                &[n3.node_id.clone(), udp.node_id.clone()],
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ServerGroupError::Conflict(_)));

        let (_, changed) = store
            .update_node(
                &n1.node_id,
                ServerNodePatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(changed.len(), 1);
        let routes = relay_store.list_routes_for_room(&room).await.unwrap();
        assert_eq!(routes.len(), 2);
        assert!(routes.iter().all(|route| route.node_id != n1.node_id));
        let peers = stored_peers(&db).await;
        assert_eq!(peers.len(), 2);
        assert!(peers.iter().all(|url| !url.contains("10.1.1.")));

        relay_store.delete_policy(&room).await.unwrap();
        let changed = store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(changed, vec![(7, "room-1".to_string())]);
        assert!(relay_store
            .list_routes_for_room(&room)
            .await
            .unwrap()
            .is_empty());
        let peers = stored_peers(&db).await;
        assert_eq!(peers.len(), 2);
        assert!(peers.iter().all(|url| url.starts_with("tcp://10.1.1.")));
        let member_override = stored_member_override(&db).await;
        assert_eq!(member_override["disable_p2p"], false);
        assert_eq!(member_override["proxy_cidrs"][0], "198.51.100.0/24");
        assert!(member_override.get("need_p2p").is_none());
        assert!(member_override.get("lazy_p2p").is_none());
        assert!(member_override.get("p2p_only").is_none());
        assert!(member_override.get("disable_udp_hole_punching").is_none());
        assert!(member_override.get("disable_tcp_hole_punching").is_none());
    }

    #[tokio::test]
    async fn missing_relay_deployment_fails_closed_instead_of_leaking_direct_peers() {
        let (store, db) = test_store().await;
        let node = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group("华南节点", "华南机房", &[node.node_id.clone()])
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        let room = RoomKey {
            user_id: 7,
            network_id: "room-1".to_string(),
        };
        store
            .relay_store
            .upsert_policy(&room, &enforced_policy(), 1)
            .await
            .unwrap();
        let changed = store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert!(changed.is_empty(), "已处于无入口状态时无需重复改写");
        assert!(stored_peers(&db).await.is_empty());
        assert_eq!(stored_method(&db).await, "Standalone");
        assert!(matches!(
            store.room_group_peer_urls(7, "room-1").await,
            Err(ServerGroupError::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn member_override_changes_are_reported_even_when_peers_are_unchanged() {
        let (store, relay_store, db) = relay_test_store().await;
        let node = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group("华南节点", "华南机房", &[node.node_id.clone()])
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        let room = RoomKey {
            user_id: 7,
            network_id: "room-1".to_string(),
        };
        relay_store
            .upsert_policy(&room, &enforced_policy(), 1)
            .await
            .unwrap();
        assert_eq!(
            store.refresh_group_rooms(&group.group_id).await.unwrap(),
            vec![(7, "room-1".to_string())]
        );
        assert!(
            store
                .refresh_group_rooms(&group.group_id)
                .await
                .unwrap()
                .is_empty(),
            "覆盖配置与入口都未变化时不应重复通知"
        );

        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        sqlx::query(
            "INSERT INTO network_members \
             (user_id, network_id, id, device_id, override_config) \
             VALUES (7, 'room-1', 'member-2', 'device-2', NULL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            store.refresh_group_rooms(&group.group_id).await.unwrap(),
            vec![(7, "room-1".to_string())],
            "新成员补齐强制覆盖配置时必须触发好友共享同步"
        );
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT override_config FROM network_members \
             WHERE user_id = 7 AND network_id = 'room-1' AND id = 'member-2'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let override_config: Value =
            serde_json::from_str(raw.as_deref().unwrap()).unwrap();
        assert_eq!(override_config["disable_p2p"], true);
        assert_eq!(override_config["need_p2p"], false);
        assert!(
            store
                .refresh_group_rooms(&group.group_id)
                .await
                .unwrap()
                .is_empty()
        );

        relay_store.delete_policy(&room).await.unwrap();
        assert_eq!(
            store.refresh_room(7, "room-1").await.unwrap(),
            vec![(7, "room-1".to_string())]
        );
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT override_config FROM network_members \
             WHERE user_id = 7 AND network_id = 'room-1' AND id = 'member-2'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(
            raw.is_none(),
            "持续恢复后，原本为 NULL 的新成员覆盖配置应恢复为 NULL"
        );
    }

    #[tokio::test]
    async fn unusable_group_restores_overrides_and_fails_closed_per_room() {
        let (store, relay_store, db) = relay_test_store().await;
        let node = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group("华南节点", "华南机房", &[node.node_id.clone()])
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        let room = RoomKey {
            user_id: 7,
            network_id: "room-1".to_string(),
        };
        relay_store
            .upsert_policy(&room, &enforced_policy(), 1)
            .await
            .unwrap();
        store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(stored_member_override(&db).await["disable_p2p"], true);

        relay_store.delete_policy(&room).await.unwrap();
        let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
        sqlx::query("UPDATE bintier_server_nodes SET enabled = 0 WHERE node_id = ?1")
            .bind(&node.node_id)
            .execute(&pool)
            .await
            .unwrap();
        let changed = store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(changed, vec![(7, "room-1".to_string())]);
        assert!(stored_peers(&db).await.is_empty());
        let restored = stored_member_override(&db).await;
        assert_eq!(restored["disable_p2p"], false);
        assert!(restored.get("need_p2p").is_none());
        assert!(store
            .refresh_group_rooms(&group.group_id)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn unverified_traffic_limits_fail_closed_even_when_gateway_is_enabled() {
        let (mut store, relay_store, db) = relay_test_store().await;
        let node = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group("华南节点", "华南机房", &[node.node_id.clone()])
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        let room = RoomKey {
            user_id: 7,
            network_id: "room-1".to_string(),
        };
        relay_store
            .upsert_policy(&room, &enforced_policy(), 1)
            .await
            .unwrap();
        store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(relay_store.list_routes_for_room(&room).await.unwrap().len(), 1);
        assert_eq!(stored_peers(&db).await.len(), 1);

        store
            .relay_config
            .as_mut()
            .expect("测试配置必须包含中继部署参数")
            .traffic_limits_enabled = false;
        let changed = store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(changed, vec![(7, "room-1".to_string())]);
        assert!(stored_peers(&db).await.is_empty());
        assert_eq!(stored_method(&db).await, "Standalone");
        assert!(
            relay_store
                .list_routes_for_room(&room)
                .await
                .unwrap()
                .is_empty(),
            "强制能力关闭后必须删除残留的受管入口，不能继续监听旧路由"
        );
        assert_eq!(stored_member_override(&db).await["disable_p2p"], true);
        assert!(matches!(
            store.room_group_peer_urls(7, "room-1").await,
            Err(ServerGroupError::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn port_exhaustion_fails_closed_and_removes_previous_routes() {
        let (mut store, relay_store, db) = relay_test_store().await;
        let config = store
            .relay_config
            .as_mut()
            .expect("测试配置必须包含中继部署参数");
        config.port_start = 44_000;
        config.port_end = 44_001;
        let n1 = store
            .create_node("华南一区", "tcp://10.1.1.1:11010", true)
            .await
            .unwrap();
        let n2 = store
            .create_node("华南二区", "tcp://10.1.1.2:11010", true)
            .await
            .unwrap();
        let n3 = store
            .create_node("华南三区", "tcp://10.1.1.3:11010", true)
            .await
            .unwrap();
        let group = store
            .create_group(
                "华南节点",
                "华南机房",
                &[n1.node_id.clone(), n2.node_id.clone()],
            )
            .await
            .unwrap();
        store
            .bind_room(7, "room-1", &group.group_id)
            .await
            .unwrap();
        let room = RoomKey {
            user_id: 7,
            network_id: "room-1".to_string(),
        };
        relay_store
            .upsert_policy(&room, &enforced_policy(), 1)
            .await
            .unwrap();
        store.refresh_group_rooms(&group.group_id).await.unwrap();
        assert_eq!(relay_store.list_routes_for_room(&room).await.unwrap().len(), 2);
        assert_eq!(stored_peers(&db).await.len(), 2);

        let (_, changed) = store
            .set_group_nodes(
                &group.group_id,
                &[n1.node_id.clone(), n2.node_id.clone(), n3.node_id.clone()],
            )
            .await
            .unwrap();
        assert_eq!(changed, vec![(7, "room-1".to_string())]);
        assert!(stored_peers(&db).await.is_empty());
        assert_eq!(stored_method(&db).await, "Standalone");
        assert!(
            relay_store
                .list_routes_for_room(&room)
                .await
                .unwrap()
                .is_empty(),
            "端口池耗尽导致路由对账失败时，必须清除旧的监听路由并 fail-closed"
        );
    }
}
