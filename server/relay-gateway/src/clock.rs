use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub trait Clock: Send + Sync {
    fn now_millis(&self) -> u64;
    fn now_secs(&self) -> i64 {
        (self.now_millis() / 1_000) as i64
    }
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_millis(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// 测试与验收可推进的时间源；生产路径使用 `SystemClock`。
pub struct ManualClock {
    now_millis: AtomicU64,
}

impl ManualClock {
    pub fn new(unix_millis: u64) -> Self {
        Self {
            now_millis: AtomicU64::new(unix_millis),
        }
    }

    pub fn advance_millis(&self, millis: u64) {
        self.now_millis.fetch_add(millis, Ordering::SeqCst);
    }

    pub fn advance_secs(&self, secs: u64) {
        self.advance_millis(secs.saturating_mul(1_000));
    }
}

impl Clock for ManualClock {
    fn now_millis(&self) -> u64 {
        self.now_millis.load(Ordering::SeqCst)
    }
}
