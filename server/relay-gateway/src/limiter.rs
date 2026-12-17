use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::clock::Clock;
use crate::policy::burst_bytes_for;
use crate::store::RoomKey;

/// 整数令牌桶：令牌以 1/1000 字节为单位，1 B/s 恰好等于 1 单位/毫秒，避免浮点漂移。
#[derive(Debug)]
pub struct TokenBucket {
    rate_bps: u64,
    capacity_bytes: u64,
    tokens_milli: u128,
    last_ms: u64,
}

impl TokenBucket {
    pub fn new(rate_bps: u64, capacity_bytes: u64, now_ms: u64) -> Self {
        assert!(rate_bps > 0, "速率上限必须大于 0");
        assert!(capacity_bytes > 0, "令牌桶容量必须大于 0");
        Self {
            rate_bps,
            capacity_bytes,
            tokens_milli: capacity_bytes as u128 * 1_000,
            last_ms: now_ms,
        }
    }

    pub fn capacity_bytes(&self) -> u64 {
        self.capacity_bytes
    }

    fn refill(&mut self, now_ms: u64) {
        let elapsed = now_ms.saturating_sub(self.last_ms);
        if elapsed == 0 {
            return;
        }
        let refill = elapsed as u128 * self.rate_bps as u128;
        let cap = self.capacity_bytes as u128 * 1_000;
        self.tokens_milli = (self.tokens_milli + refill).min(cap);
        self.last_ms = now_ms;
    }

    /// 成功返回 `Ok(())`；令牌不足返回 `Err(wait_ms)`，不扣除且不修改令牌（除按时间补充外）。
    pub fn try_take(&mut self, bytes: u64, now_ms: u64) -> Result<(), u64> {
        assert!(
            bytes <= self.capacity_bytes,
            "单次请求不能超过令牌桶容量"
        );
        self.refill(now_ms);
        let need = bytes as u128 * 1_000;
        if self.tokens_milli >= need {
            self.tokens_milli -= need;
            Ok(())
        } else {
            let deficit = need - self.tokens_milli;
            let wait = deficit.div_ceil(self.rate_bps as u128);
            Err(u64::try_from(wait).unwrap_or(u64::MAX).max(1))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RateDirection {
    Upload,
    Download,
}

#[derive(Debug)]
struct AdaptiveBucket {
    rate_bps: Option<u64>,
    bucket: Option<TokenBucket>,
}

/// 可在运行中切换速率上限的令牌桶。
///
/// 同一个实例会交给某房间某方向的全部连接共享；策略版本刷新但速率不变时
/// 保留已有令牌状态，速率变化时才按新速率与突发容量重建。
pub struct AdaptiveRateLimiter {
    bucket: Mutex<AdaptiveBucket>,
    clock: Arc<dyn Clock>,
}

impl AdaptiveRateLimiter {
    fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            bucket: Mutex::new(AdaptiveBucket {
                rate_bps: None,
                bucket: None,
            }),
            clock,
        }
    }

    /// 单次尝试；调用方用取消信号控制等待与关闭时机。
    ///
    /// `rate_bps == None` 表示不限速并直接放行。成功会扣除令牌；令牌不足
    /// 返回建议等待的毫秒数且不扣令牌。
    pub async fn try_acquire(
        &self,
        rate_bps: Option<u64>,
        bytes: u64,
    ) -> Result<(), u64> {
        if bytes == 0 {
            return Ok(());
        }
        let now = self.clock.now_millis();
        let mut state = self.bucket.lock().await;
        if state.rate_bps != rate_bps {
            state.rate_bps = rate_bps;
            state.bucket = rate_bps.map(|rate| {
                TokenBucket::new(rate, burst_bytes_for(rate), now)
            });
        }
        let Some(bucket) = state.bucket.as_mut() else {
            return Ok(());
        };
        bucket.try_take(bytes, now)
    }
}

/// 房间级限速器注册表。所有路由与连接通过 `(room, direction)` 共享令牌桶。
#[derive(Clone)]
pub struct RateLimiterRegistry {
    limiters: Arc<Mutex<HashMap<(RoomKey, RateDirection), Arc<AdaptiveRateLimiter>>>>,
    clock: Arc<dyn Clock>,
}

impl RateLimiterRegistry {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            limiters: Arc::new(Mutex::new(HashMap::new())),
            clock,
        }
    }

    pub async fn limiter(
        &self,
        room: &RoomKey,
        direction: RateDirection,
    ) -> Arc<AdaptiveRateLimiter> {
        let key = (room.clone(), direction);
        let mut limiters = self.limiters.lock().await;
        limiters
            .entry(key)
            .or_insert_with(|| Arc::new(AdaptiveRateLimiter::new(self.clock.clone())))
            .clone()
    }

    /// 只清理已经没有活动路由的房间，避免长期运行时无界累积。
    pub async fn retain_rooms(&self, active_rooms: &HashSet<RoomKey>) {
        self.limiters
            .lock()
            .await
            .retain(|(room, _), limiter| {
                active_rooms.contains(room) || Arc::strong_count(limiter) > 1
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_starts_full_and_paces_by_integer_tokens() {
        let mut bucket = TokenBucket::new(1_000, 2_000, 0);
        assert!(bucket.try_take(2_000, 0).is_ok());
        assert_eq!(bucket.try_take(1, 0), Err(1));
        assert!(bucket.try_take(500, 500).is_ok());
        assert_eq!(bucket.try_take(500, 500), Err(500));
        assert!(bucket.try_take(500, 1_000).is_ok());
    }

    #[test]
    fn bucket_never_exceeds_capacity_after_idle() {
        let mut bucket = TokenBucket::new(10_000, 4_000, 0);
        assert!(bucket.try_take(4_000, 0).is_ok());
        assert!(bucket.try_take(4_000, 10_000_000).is_ok());
        assert_eq!(bucket.try_take(1, 10_000_000), Err(1));
    }

    #[tokio::test]
    async fn shared_adaptive_limiter_drains_one_room_bucket() {
        let clock = Arc::new(crate::clock::ManualClock::new(0));
        let registry = RateLimiterRegistry::new(clock.clone());
        let room = RoomKey {
            user_id: 1,
            network_id: "shared-room".to_string(),
        };
        let first = registry.limiter(&room, RateDirection::Upload).await;
        let second = registry.limiter(&room, RateDirection::Upload).await;
        assert!(Arc::ptr_eq(&first, &second));

        assert!(first.try_acquire(Some(1_024), 16_000).await.is_ok());
        assert_eq!(
            second.try_acquire(Some(1_024), 500).await,
            Err(114),
            "第二个连接不能获得独立令牌桶"
        );
        assert!(second.try_acquire(Some(1_024), 384).await.is_ok());
        assert!(second.try_acquire(Some(1_024), 1).await.is_err());

        clock.advance_millis(2);
        assert!(second.try_acquire(Some(1_024), 2).await.is_ok());
    }

    #[tokio::test]
    async fn adaptive_limiter_switches_rate_and_retains_only_active_rooms() {
        let clock = Arc::new(crate::clock::ManualClock::new(0));
        let registry = RateLimiterRegistry::new(clock.clone());
        let room = RoomKey {
            user_id: 1,
            network_id: "rate-change".to_string(),
        };
        let limiter = registry.limiter(&room, RateDirection::Download).await;
        assert!(limiter.try_acquire(Some(1_024), 16_384).await.is_ok());
        assert!(limiter.try_acquire(Some(1_024), 1).await.is_err());

        clock.advance_millis(500);
        assert!(limiter.try_acquire(Some(2_048), 1_024).await.is_ok());
        assert!(limiter.try_acquire(None, u64::MAX).await.is_ok());

        let previous = Arc::downgrade(&limiter);
        drop(limiter);
        registry.retain_rooms(&HashSet::new()).await;
        let fresh = registry.limiter(&room, RateDirection::Download).await;
        assert!(previous.upgrade().is_none());
        assert!(fresh.try_acquire(Some(1_024), 16_000).await.is_ok());
    }

    #[tokio::test]
    async fn active_limiter_survives_transient_route_removal() {
        let clock = Arc::new(crate::clock::ManualClock::new(0));
        let registry = RateLimiterRegistry::new(clock);
        let room = RoomKey {
            user_id: 1,
            network_id: "active-rate".to_string(),
        };
        let active = registry.limiter(&room, RateDirection::Upload).await;

        registry.retain_rooms(&HashSet::new()).await;
        let acquired_again = registry.limiter(&room, RateDirection::Upload).await;
        assert!(
            Arc::ptr_eq(&active, &acquired_again),
            "仍有连接持有的令牌桶不能因瞬间撤路而被替换"
        );

        let previous = Arc::downgrade(&acquired_again);
        drop(active);
        drop(acquired_again);
        registry.retain_rooms(&HashSet::new()).await;
        let fresh = registry.limiter(&room, RateDirection::Upload).await;
        assert!(previous.upgrade().is_none());
        assert!(fresh.try_acquire(Some(1_024), 16_000).await.is_ok());
    }
}
