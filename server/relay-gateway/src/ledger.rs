use std::sync::Arc;

use sqlx::Row;

use crate::clock::Clock;
use crate::policy::{period_key, RoomPolicy};

pub use crate::store::RoomKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaDecision {
    pub allowed_bytes: u64,
    pub remaining_bytes: Option<u64>,
    pub exhausted: bool,
}

pub struct QuotaLedger {
    pool: sqlx::SqlitePool,
    clock: Arc<dyn Clock>,
}

impl QuotaLedger {
    pub fn new(pool: sqlx::SqlitePool, clock: Arc<dyn Clock>) -> Self {
        Self { pool, clock }
    }

    /// 原子扣减本周期额度。返回值可能小于请求字节数，中继只转发允许的部分，
    /// 随后立即断开整个连接。剩余额度为 0 时，同一周期内不会放行新的字节。
    pub async fn consume(
        &self,
        room: &RoomKey,
        policy: &RoomPolicy,
        requested_bytes: u64,
    ) -> Result<QuotaDecision, sqlx::Error> {
        policy
            .validate()
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let Some(quota_bytes) = policy.quota_bytes else {
            return Ok(QuotaDecision {
                allowed_bytes: requested_bytes,
                remaining_bytes: None,
                exhausted: false,
            });
        };
        let quota_period = policy
            .quota_period
            .ok_or_else(|| sqlx::Error::Protocol("额度策略缺少周期".into()))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let observed = self.clock.now_secs();
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT max_observed_secs FROM bintier_relay_clock WHERE id = 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let effective_now = existing.map(|v| v.max(observed)).unwrap_or(observed);
        sqlx::query(
            "INSERT INTO bintier_relay_clock(id, max_observed_secs) VALUES (1, ?1) \
             ON CONFLICT(id) DO UPDATE SET max_observed_secs = excluded.max_observed_secs",
        )
        .bind(effective_now)
        .execute(&mut *tx)
        .await?;

        let period = period_key(quota_period, effective_now);
        let room_key = room.storage_key();
        let row = sqlx::query(
            "SELECT used_bytes FROM bintier_relay_usage \
             WHERE room_key = ?1 AND period_key = ?2",
        )
        .bind(&room_key)
        .bind(&period)
        .fetch_optional(&mut *tx)
        .await?;
        let used = row.map(|r| r.get::<i64, _>("used_bytes").max(0) as u64).unwrap_or(0);
        let remaining = quota_bytes.saturating_sub(used);
        let allowed = requested_bytes.min(remaining);
        if allowed > 0 {
            let next = used.saturating_add(allowed);
            let next_i64 = i64::try_from(next).map_err(|_| {
                sqlx::Error::Protocol("流量额度累计值超出 SQLite 整数上限".into())
            })?;
            sqlx::query(
                "INSERT INTO bintier_relay_usage \
                 (room_key, period_key, used_bytes, updated_at) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT(room_key, period_key) DO UPDATE SET \
                  used_bytes = excluded.used_bytes, updated_at = excluded.updated_at",
            )
            .bind(&room_key)
            .bind(&period)
            .bind(next_i64)
            .bind(effective_now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        let remaining_after = remaining.saturating_sub(allowed);
        Ok(QuotaDecision {
            allowed_bytes: allowed,
            remaining_bytes: Some(remaining_after),
            exhausted: remaining_after == 0,
        })
    }
}
