use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::{Row, SqlitePool};
use tokio::sync::RwLock;

use crate::policy::{OverQuotaPolicy, RoomPolicy, TrafficPeriod};

#[derive(Debug, thiserror::Error)]
pub enum RelayStoreError {
    #[error("中继数据库错误：{0}")]
    Db(#[from] sqlx::Error),
    #[error("{0}")]
    Invalid(String),
}

type Result<T> = std::result::Result<T, RelayStoreError>;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RoomKey {
    pub user_id: i64,
    pub network_id: String,
}

impl RoomKey {
    pub fn storage_key(&self) -> String {
        format!("{}:{}", self.user_id, self.network_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayRoute {
    pub route_id: String,
    pub room: RoomKey,
    pub node_id: String,
    pub bind_host: String,
    pub bind_port: u16,
    pub upstream_endpoint: String,
}

pub struct RelayStore {
    pool: SqlitePool,
}

impl RelayStore {
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options)
            .await?;
        let store = Self { pool };
        store.init().await?;
        Ok(store)
    }

    pub async fn from_pool(pool: SqlitePool) -> Result<Self> {
        let store = Self { pool };
        store.init().await?;
        Ok(store)
    }

    async fn init(&self) -> Result<()> {
        for sql in [
            "CREATE TABLE IF NOT EXISTS bintier_relay_policies (\
                user_id INTEGER NOT NULL, \
                network_id TEXT NOT NULL, \
                version INTEGER NOT NULL CHECK(version >= 1), \
                upload_bps INTEGER, \
                download_bps INTEGER, \
                quota_bytes INTEGER, \
                quota_period TEXT, \
                over_quota TEXT NOT NULL DEFAULT 'block', \
                updated_at INTEGER NOT NULL, \
                PRIMARY KEY(user_id, network_id))",
            "CREATE TABLE IF NOT EXISTS bintier_relay_clock (\
                id INTEGER PRIMARY KEY CHECK(id = 1), \
                max_observed_secs INTEGER NOT NULL)",
            "CREATE TABLE IF NOT EXISTS bintier_relay_usage (\
                room_key TEXT NOT NULL, \
                period_key TEXT NOT NULL, \
                used_bytes INTEGER NOT NULL CHECK(used_bytes >= 0), \
                updated_at INTEGER NOT NULL, \
                PRIMARY KEY(room_key, period_key))",
            "CREATE TABLE IF NOT EXISTS bintier_relay_routes (\
                route_id TEXT PRIMARY KEY, \
                user_id INTEGER NOT NULL, \
                network_id TEXT NOT NULL, \
                node_id TEXT NOT NULL, \
                bind_host TEXT NOT NULL, \
                bind_port INTEGER NOT NULL CHECK(bind_port BETWEEN 1 AND 65535), \
                upstream_endpoint TEXT NOT NULL, \
                updated_at INTEGER NOT NULL, \
                UNIQUE(bind_host, bind_port), \
                UNIQUE(user_id, network_id, node_id))",
            "CREATE INDEX IF NOT EXISTS idx_bintier_relay_routes_room \
                ON bintier_relay_routes(user_id, network_id)",
            "CREATE TABLE IF NOT EXISTS bintier_relay_leader (\
                id INTEGER PRIMARY KEY CHECK(id = 1), \
                holder_id TEXT NOT NULL, \
                lease_until_ms INTEGER NOT NULL)",
        ] {
            sqlx::query(sql).execute(&self.pool).await?;
        }
        Ok(())
    }

    pub async fn upsert_policy(
        &self,
        room: &RoomKey,
        policy: &RoomPolicy,
        now_secs: i64,
    ) -> Result<()> {
        policy.validate().map_err(|e| RelayStoreError::Invalid(e.to_string()))?;
        if policy.version == 0 {
            return Err(RelayStoreError::Invalid("策略版本必须大于 0".to_string()));
        }
        let period = policy.quota_period.map(period_to_db);
        let over_quota = over_quota_to_db(policy.over_quota);
        sqlx::query(
            "INSERT INTO bintier_relay_policies \
             (user_id, network_id, version, upload_bps, download_bps, quota_bytes, \
              quota_period, over_quota, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
             ON CONFLICT(user_id, network_id) DO UPDATE SET \
              version = excluded.version, upload_bps = excluded.upload_bps, \
              download_bps = excluded.download_bps, quota_bytes = excluded.quota_bytes, \
              quota_period = excluded.quota_period, over_quota = excluded.over_quota, \
              updated_at = excluded.updated_at",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .bind(to_i64(policy.version, "策略版本")?)
        .bind(opt_u64_to_i64(policy.upload_bps, "上行速率")?)
        .bind(opt_u64_to_i64(policy.download_bps, "下行速率")?)
        .bind(opt_u64_to_i64(policy.quota_bytes, "流量额度")?)
        .bind(period)
        .bind(over_quota)
        .bind(now_secs)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_policy(&self, room: &RoomKey) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "DELETE FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn list_policies(&self) -> Result<Vec<(RoomKey, RoomPolicy)>> {
        let rows = sqlx::query(
            "SELECT user_id, network_id, version, upload_bps, download_bps, \
                    quota_bytes, quota_period, over_quota \
             FROM bintier_relay_policies ORDER BY user_id, network_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut policies = Vec::with_capacity(rows.len());
        for row in rows {
            let network_id: String = row.get("network_id");
            let period: Option<String> = row.get("quota_period");
            let over_quota: String = row.get("over_quota");
            let policy = RoomPolicy {
                room_id: network_id.clone(),
                version: row.get::<i64, _>("version").max(1) as u64,
                upload_bps: row.get::<Option<i64>, _>("upload_bps").map(|v| v as u64),
                download_bps: row
                    .get::<Option<i64>, _>("download_bps")
                    .map(|v| v as u64),
                quota_bytes: row.get::<Option<i64>, _>("quota_bytes").map(|v| v as u64),
                quota_period: period.as_deref().map(period_from_db).transpose()?,
                over_quota: over_quota_from_db(&over_quota)?,
            };
            if policy.validate().is_err() {
                return Err(RelayStoreError::Invalid(
                    "bintier_relay_policies 包含无效策略".to_string(),
                ));
            }
            policies.push((
                RoomKey {
                    user_id: row.get("user_id"),
                    network_id,
                },
                policy,
            ));
        }
        Ok(policies)
    }

    pub async fn policy_for_room(&self, room: &RoomKey) -> Result<Option<RoomPolicy>> {
        let row = sqlx::query(
            "SELECT version, upload_bps, download_bps, quota_bytes, quota_period, over_quota \
             FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let period: Option<String> = row.get("quota_period");
        let over_quota: String = row.get("over_quota");
        let policy = RoomPolicy {
            room_id: room.network_id.clone(),
            version: row.get::<i64, _>("version").max(1) as u64,
            upload_bps: row.get::<Option<i64>, _>("upload_bps").map(|v| v as u64),
            download_bps: row.get::<Option<i64>, _>("download_bps").map(|v| v as u64),
            quota_bytes: row.get::<Option<i64>, _>("quota_bytes").map(|v| v as u64),
            quota_period: period
                .as_deref()
                .map(period_from_db)
                .transpose()?,
            over_quota: over_quota_from_db(&over_quota)?,
        };
        policy
            .validate()
            .map_err(|e| RelayStoreError::Invalid(e.to_string()))?;
        Ok(Some(policy))
    }

    pub async fn upsert_route(
        &self,
        route: &RelayRoute,
        now_secs: i64,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO bintier_relay_routes \
             (route_id, user_id, network_id, node_id, bind_host, bind_port, \
              upstream_endpoint, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(route_id) DO UPDATE SET \
              user_id = excluded.user_id, network_id = excluded.network_id, \
              node_id = excluded.node_id, \
              bind_host = excluded.bind_host, bind_port = excluded.bind_port, \
              upstream_endpoint = excluded.upstream_endpoint, updated_at = excluded.updated_at",
        )
        .bind(&route.route_id)
        .bind(route.room.user_id)
        .bind(&route.room.network_id)
        .bind(&route.node_id)
        .bind(&route.bind_host)
        .bind(i64::from(route.bind_port))
        .bind(&route.upstream_endpoint)
        .bind(now_secs)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn replace_room_routes(
        &self,
        room: &RoomKey,
        routes: &[RelayRoute],
        now_secs: i64,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "DELETE FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&mut *tx)
        .await?;
        for route in routes {
            sqlx::query(
                "INSERT INTO bintier_relay_routes \
                 (route_id, user_id, network_id, node_id, bind_host, bind_port, \
                  upstream_endpoint, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .bind(&route.route_id)
            .bind(room.user_id)
            .bind(&room.network_id)
            .bind(&route.node_id)
            .bind(&route.bind_host)
            .bind(i64::from(route.bind_port))
            .bind(&route.upstream_endpoint)
            .bind(now_secs)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn delete_room_routes(&self, room: &RoomKey) -> Result<()> {
        sqlx::query(
            "DELETE FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 清理官方房间已经删除、但后续补偿或人工维护中断留下的受管策略与路由。
    /// 只删除策略与路由，保留周期用量账本用于审计与额度追溯。
    pub async fn delete_orphan_room_state(&self) -> Result<usize> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "DELETE FROM bintier_relay_routes \
             WHERE NOT EXISTS ( \
               SELECT 1 FROM networks n \
               WHERE n.user_id = bintier_relay_routes.user_id \
                 AND n.id = bintier_relay_routes.network_id \
             )",
        )
        .execute(&mut *tx)
        .await?;
        let deleted = sqlx::query(
            "DELETE FROM bintier_relay_policies \
             WHERE NOT EXISTS ( \
               SELECT 1 FROM networks n \
               WHERE n.user_id = bintier_relay_policies.user_id \
                 AND n.id = bintier_relay_policies.network_id \
             )",
        )
        .execute(&mut *tx)
        .await?
        .rows_affected() as usize;
        tx.commit().await?;
        Ok(deleted)
    }

    /// 只返回仍有强制策略的房间路由；缺失策略时网关 fail-closed，不自动放行。
    pub async fn list_routes_for_room(&self, room: &RoomKey) -> Result<Vec<RelayRoute>> {
        let rows = sqlx::query(
            "SELECT route_id, user_id, network_id, node_id, bind_host, bind_port, \
                    upstream_endpoint \
             FROM bintier_relay_routes \
             WHERE user_id = ?1 AND network_id = ?2 ORDER BY node_id, route_id",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(row_to_route).collect())
    }

    /// 在一个写事务内分配端口并同步某房间的全部节点路由。
    ///
    /// 保留仍存在节点的端口；新增节点分配区间内最小空闲端口；已移除节点
    /// 的路由删除。SQLite `BEGIN IMMEDIATE` 保证多个控制面进程不会重复占端口。
    pub async fn reconcile_node_routes(
        &self,
        room: &RoomKey,
        bind_host: &str,
        port_start: u16,
        port_end: u16,
        nodes: &[(String, String)],
        now_secs: i64,
    ) -> Result<Vec<RelayRoute>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let routes = self
            .reconcile_node_routes_in_tx(
                &mut tx,
                room,
                bind_host,
                port_start,
                port_end,
                nodes,
                now_secs,
            )
            .await?;
        tx.commit().await?;
        Ok(routes)
    }

    /// 在同一个写事务中收敛房间路由并发布入口，避免房间配置与端口租约
    /// 在进程中断或并发刷新时出现跨房间错配。
    pub async fn reconcile_node_routes_with_network_entry<F>(
        &self,
        room: &RoomKey,
        bind_host: &str,
        port_start: u16,
        port_end: u16,
        nodes: &[(String, String)],
        now_secs: i64,
        networking_method: &str,
        public_endpoint: F,
    ) -> Result<String>
    where
        F: Fn(u16) -> String,
    {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let routes = self
            .reconcile_node_routes_in_tx(
                &mut tx,
                room,
                bind_host,
                port_start,
                port_end,
                nodes,
                now_secs,
            )
            .await?;
        let peer_urls: Vec<String> = routes
            .iter()
            .map(|route| public_endpoint(route.bind_port))
            .collect();
        let peer_json = serde_json::to_string(&peer_urls).map_err(|_| {
            RelayStoreError::Invalid("无法序列化受管中继入口".to_string())
        })?;
        let updated = sqlx::query(
            "UPDATE networks SET networking_method = ?1, peer_urls = ?2 \
             WHERE user_id = ?3 AND id = ?4",
        )
        .bind(networking_method)
        .bind(&peer_json)
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(RelayStoreError::Invalid(
                "受管房间不存在，已撤回尚未发布的路由".to_string(),
            ));
        }
        tx.commit().await?;
        Ok(peer_json)
    }

    /// 原子清除房间路由并写入降级后的官方网络配置，防止释放的端口
    /// 被其他房间复用后仍被旧配置引用。
    pub async fn clear_room_routes_with_network_entry(
        &self,
        room: &RoomKey,
        networking_method: &str,
        peer_urls_json: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "DELETE FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&mut *tx)
        .await?;
        let updated = sqlx::query(
            "UPDATE networks SET networking_method = ?1, peer_urls = ?2 \
             WHERE user_id = ?3 AND id = ?4",
        )
        .bind(networking_method)
        .bind(peer_urls_json)
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(RelayStoreError::Invalid(
                "受管房间不存在，已撤回未提交的路由清理".to_string(),
            ));
        }
        tx.commit().await?;
        Ok(())
    }

    async fn reconcile_node_routes_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        room: &RoomKey,
        bind_host: &str,
        port_start: u16,
        port_end: u16,
        nodes: &[(String, String)],
        now_secs: i64,
    ) -> Result<Vec<RelayRoute>> {
        if bind_host.trim().is_empty() {
            return Err(RelayStoreError::Invalid("中继绑定主机不能为空".to_string()));
        }
        if port_start == 0 || port_start > port_end {
            return Err(RelayStoreError::Invalid(
                "中继端口范围必须满足 1 <= start <= end".to_string(),
            ));
        }
        let existing_rows = sqlx::query(
            "SELECT route_id, user_id, network_id, node_id, bind_host, bind_port, \
                    upstream_endpoint \
             FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2",
        )
        .bind(room.user_id)
        .bind(&room.network_id)
        .fetch_all(&mut **tx)
        .await?;
        let mut existing: HashMap<String, RelayRoute> = existing_rows
            .into_iter()
            .map(|row| {
                let route = row_to_route(row);
                (route.node_id.clone(), route)
            })
            .collect();
        let used_rows = sqlx::query(
            "SELECT route_id, bind_port FROM bintier_relay_routes WHERE bind_host = ?1",
        )
        .bind(bind_host)
        .fetch_all(&mut **tx)
        .await?;
        let mut used_ports: HashMap<u16, String> = HashMap::new();
        for row in used_rows {
            let port = row.get::<i64, _>("bind_port") as u16;
            let route_id: String = row.get("route_id");
            used_ports.insert(port, route_id);
        }
        let desired_ids: std::collections::HashSet<&str> =
            nodes.iter().map(|(node_id, _)| node_id.as_str()).collect();
        for (node_id, route) in &existing {
            if !desired_ids.contains(node_id.as_str()) {
                sqlx::query("DELETE FROM bintier_relay_routes WHERE route_id = ?1")
                    .bind(&route.route_id)
                    .execute(&mut **tx)
                    .await?;
                if used_ports.get(&route.bind_port) == Some(&route.route_id) {
                    used_ports.remove(&route.bind_port);
                }
            }
        }
        let mut result = Vec::with_capacity(nodes.len());
        for (node_id, upstream_endpoint) in nodes {
            let prior = existing.remove(node_id);
            let keep_port = prior.as_ref().and_then(|route| {
                if route.bind_host == bind_host
                    && used_ports.get(&route.bind_port) == Some(&route.route_id)
                {
                    Some(route.bind_port)
                } else {
                    None
                }
            });
            let route_id = prior
                .as_ref()
                .map(|route| route.route_id.clone())
                .unwrap_or_else(|| format!("relay_{}", uuid::Uuid::new_v4().simple()));
            let bind_port = if let Some(port) = keep_port {
                port
            } else {
                if let Some(old) = &prior {
                    if used_ports.get(&old.bind_port) == Some(&old.route_id) {
                        used_ports.remove(&old.bind_port);
                    }
                }
                let port = (port_start..=port_end)
                    .find(|port| !used_ports.contains_key(port))
                    .ok_or_else(|| {
                        RelayStoreError::Invalid(
                            "受管中继端口范围已耗尽，请扩大端口池".to_string(),
                        )
                    })?;
                used_ports.insert(port, route_id.clone());
                port
            };
            let route = RelayRoute {
                route_id,
                room: room.clone(),
                node_id: node_id.clone(),
                bind_host: bind_host.to_string(),
                bind_port,
                upstream_endpoint: upstream_endpoint.clone(),
            };
            sqlx::query(
                "INSERT INTO bintier_relay_routes \
                 (route_id, user_id, network_id, node_id, bind_host, bind_port, \
                  upstream_endpoint, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                 ON CONFLICT(route_id) DO UPDATE SET \
                  node_id = excluded.node_id, bind_host = excluded.bind_host, \
                  bind_port = excluded.bind_port, \
                  upstream_endpoint = excluded.upstream_endpoint, \
                  updated_at = excluded.updated_at",
            )
            .bind(&route.route_id)
            .bind(room.user_id)
            .bind(&room.network_id)
            .bind(&route.node_id)
            .bind(&route.bind_host)
            .bind(i64::from(route.bind_port))
            .bind(&route.upstream_endpoint)
            .bind(now_secs)
            .execute(&mut **tx)
            .await
            .map_err(|err| {
                if err.to_string().contains("UNIQUE") {
                    RelayStoreError::Invalid("受管中继监听端口发生冲突".to_string())
                } else {
                    RelayStoreError::Db(err)
                }
            })?;
            result.push(route);
        }
        Ok(result)
    }

    pub async fn list_active_routes(&self) -> Result<Vec<RelayRoute>> {
        let rows = sqlx::query(
            "SELECT r.route_id, r.user_id, r.network_id, r.node_id, r.bind_host, r.bind_port, \
                    r.upstream_endpoint \
             FROM bintier_relay_routes r \
             JOIN bintier_relay_policies p \
               ON p.user_id = r.user_id AND p.network_id = r.network_id \
             JOIN networks n \
               ON n.user_id = r.user_id AND n.id = r.network_id \
             ORDER BY r.route_id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(row_to_route).collect())
    }

    pub async fn usage_bytes(
        &self,
        room: &RoomKey,
        period_key: &str,
    ) -> Result<u64> {
        let used: Option<i64> = sqlx::query_scalar(
            "SELECT used_bytes FROM bintier_relay_usage \
             WHERE room_key = ?1 AND period_key = ?2",
        )
        .bind(room.storage_key())
        .bind(period_key)
        .fetch_optional(&self.pool)
        .await?;
        Ok(used.unwrap_or(0) as u64)
    }

    pub async fn acquire_or_renew_leader(
        &self,
        holder_id: &str,
        now_ms: i64,
        lease_ms: i64,
    ) -> Result<bool> {
        if holder_id.trim().is_empty() || lease_ms <= 0 {
            return Err(RelayStoreError::Invalid(
                "中继网关领导租约参数无效".to_string(),
            ));
        }
        let lease_until_ms = now_ms.saturating_add(lease_ms);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let existing = sqlx::query(
            "SELECT holder_id, lease_until_ms FROM bintier_relay_leader WHERE id = 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let allowed = match &existing {
            Some(row) => {
                let holder: String = row.get("holder_id");
                let until_ms: i64 = row.get("lease_until_ms");
                holder == holder_id || until_ms <= now_ms
            }
            None => true,
        };
        if allowed {
            sqlx::query(
                "INSERT INTO bintier_relay_leader (id, holder_id, lease_until_ms) \
                 VALUES (1, ?1, ?2) \
                 ON CONFLICT(id) DO UPDATE SET \
                  holder_id = excluded.holder_id, \
                  lease_until_ms = excluded.lease_until_ms",
            )
            .bind(holder_id)
            .bind(lease_until_ms)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(allowed)
    }

    pub async fn release_leader(&self, holder_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM bintier_relay_leader WHERE id = 1 AND holder_id = ?1")
            .bind(holder_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

fn row_to_route(row: sqlx::sqlite::SqliteRow) -> RelayRoute {
    RelayRoute {
        route_id: row.get("route_id"),
        room: RoomKey {
            user_id: row.get("user_id"),
            network_id: row.get("network_id"),
        },
        node_id: row.get("node_id"),
        bind_host: row.get("bind_host"),
        bind_port: row.get::<i64, _>("bind_port") as u16,
        upstream_endpoint: row.get("upstream_endpoint"),
    }
}

fn to_i64(value: u64, what: &str) -> Result<i64> {
    i64::try_from(value).map_err(|_| {
        RelayStoreError::Invalid(format!("{what}超出 SQLite 整数上限"))
    })
}

fn opt_u64_to_i64(value: Option<u64>, what: &str) -> Result<Option<i64>> {
    value.map(|v| to_i64(v, what)).transpose()
}

fn period_to_db(period: TrafficPeriod) -> &'static str {
    match period {
        TrafficPeriod::Daily => "daily",
        TrafficPeriod::Monthly => "monthly",
    }
}

fn period_from_db(raw: &str) -> Result<TrafficPeriod> {
    match raw {
        "daily" => Ok(TrafficPeriod::Daily),
        "monthly" => Ok(TrafficPeriod::Monthly),
        _ => Err(RelayStoreError::Invalid("未知流量额度周期".to_string())),
    }
}

fn over_quota_to_db(policy: OverQuotaPolicy) -> &'static str {
    match policy {
        OverQuotaPolicy::Block => "block",
    }
}

fn over_quota_from_db(raw: &str) -> Result<OverQuotaPolicy> {
    match raw {
        "block" => Ok(OverQuotaPolicy::Block),
        _ => Err(RelayStoreError::Invalid("未知超额策略".to_string())),
    }
}

#[derive(Clone)]
pub struct PolicyCache {
    policies: Arc<RwLock<HashMap<RoomKey, RoomPolicy>>>,
}

impl PolicyCache {
    pub fn empty() -> Self {
        Self {
            policies: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn from_policies(items: impl IntoIterator<Item = (RoomKey, RoomPolicy)>) -> Self {
        Self {
            policies: Arc::new(RwLock::new(items.into_iter().collect())),
        }
    }

    pub async fn refresh_from(&self, store: &RelayStore) -> Result<()> {
        match store.list_policies().await {
            Ok(items) => {
                *self.policies.write().await = items.into_iter().collect();
                Ok(())
            }
            Err(error) => {
                // 刷新失败时不能继续沿用上一份策略快照：撤销或降级可能尚未
                // 读到，继续放行会突破已撤销的限速、额度或下线策略。
                self.policies.write().await.clear();
                Err(error)
            }
        }
    }

    pub async fn get(&self, room: &RoomKey) -> Option<RoomPolicy> {
        self.policies.read().await.get(room).cloned()
    }

    pub async fn set_for_test(&self, room: RoomKey, policy: Option<RoomPolicy>) {
        let mut guard = self.policies.write().await;
        match policy {
            Some(policy) => {
                guard.insert(room, policy);
            }
            None => {
                guard.remove(&room);
            }
        }
    }
}

