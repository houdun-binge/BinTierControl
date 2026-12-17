//! 中心 SSE 订阅线程。
//!
//! 只在登录后连接 `/api/client/events`，把事件名映射为极简的刷新主题发给界面；
//! 断线时指数退避重连，服务端不支持 SSE 时静默回到现有轮询。读取流期间不持有
//! `Backend` 锁，也不把任何事件 data 转发给界面或写入日志。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bin_instance::center_api::{self, EventStreamEnd, EventStreamError};

use crate::backend::Backend;
use crate::events::{AppEvent, CenterSyncTopic};

pub const CENTER_EVENTS_IDLE: Duration = Duration::from_secs(1);
pub const CENTER_EVENTS_UNSUPPORTED_WAIT: Duration = Duration::from_secs(60);
pub const CENTER_EVENTS_STABLE_AFTER: Duration = Duration::from_secs(30);
pub const CENTER_EVENTS_BACKOFF: [Duration; 7] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(32),
    Duration::from_secs(60),
];

/// 线程节奏参数（测试可缩短）。
#[derive(Debug, Clone)]
pub struct CenterEventConfig {
    pub idle_poll: Duration,
    pub unsupported_wait: Duration,
    pub stable_after: Duration,
    pub backoff: Vec<Duration>,
}

impl Default for CenterEventConfig {
    fn default() -> Self {
        Self {
            idle_poll: CENTER_EVENTS_IDLE,
            unsupported_wait: CENTER_EVENTS_UNSUPPORTED_WAIT,
            stable_after: CENTER_EVENTS_STABLE_AFTER,
            backoff: CENTER_EVENTS_BACKOFF.to_vec(),
        }
    }
}

pub type CenterEventSink = Arc<dyn Fn(AppEvent) + Send + Sync>;

/// 事件名 → 界面刷新主题。未知事件忽略；`data` 一律不解析。
pub fn map_sse_event(name: &str) -> Option<CenterSyncTopic> {
    match name {
        "ready" | "resync" => Some(CenterSyncTopic::All),
        "friends" => Some(CenterSyncTopic::Friends),
        "rooms" => Some(CenterSyncTopic::Rooms),
        "notifications" => Some(CenterSyncTopic::Notifications),
        _ => None,
    }
}

/// 第 `attempt` 次退避（从 0 开始），超过上限后保持最后一档。
pub fn backoff_delay(backoff: &[Duration], attempt: usize) -> Duration {
    if backoff.is_empty() {
        return Duration::from_secs(1);
    }
    backoff[attempt.min(backoff.len() - 1)]
}

fn sleep_interruptible(stop: &AtomicBool, total: Duration) -> bool {
    let deadline = Instant::now() + total;
    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        let slice = (deadline - now).min(Duration::from_millis(200));
        thread::park_timeout(slice);
    }
    false
}

/// 中心实时事件订阅器。必须被持有：`Drop` 是停止信号。
pub struct CenterEventStream {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl CenterEventStream {
    pub fn start(backend: Arc<Backend>, sink: CenterEventSink) -> std::io::Result<Self> {
        Self::with_config(backend, sink, CenterEventConfig::default())
    }

    pub fn with_config(
        backend: Arc<Backend>,
        sink: CenterEventSink,
        cfg: CenterEventConfig,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name("bintier-center-events".to_string())
            .spawn(move || run(backend, sink, cfg, thread_stop))?;
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for CenterEventStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            // 与监督线程一致：不 join，避免阻塞退出；读超时会自行结束。
            drop(handle);
        }
    }
}

fn run(
    backend: Arc<Backend>,
    sink: CenterEventSink,
    cfg: CenterEventConfig,
    stop: Arc<AtomicBool>,
) {
    let mut backoff_idx = 0usize;
    let mut unsupported_gen: Option<u64> = None;

    while !stop.load(Ordering::Relaxed) {
        let Some(target) = backend.center_stream_target() else {
            backoff_idx = 0;
            unsupported_gen = None;
            if !sleep_interruptible(&stop, cfg.idle_poll) {
                break;
            }
            continue;
        };
        if unsupported_gen == Some(target.generation) {
            if !sleep_interruptible(&stop, cfg.unsupported_wait) {
                break;
            }
            continue;
        }

        let started = Instant::now();
        let mut saw_event = false;
        let mut saw_session_event = false;
        let result = center_api::stream_events(
            &target.token,
            || !stop.load(Ordering::Relaxed) && backend.center_stream_valid(target.generation),
            |event| match event.event.as_str() {
                "session" => {
                    saw_session_event = true;
                    sink(AppEvent::CenterSync {
                        topic: CenterSyncTopic::Status,
                    });
                }
                name => {
                    if let Some(topic) = map_sse_event(name) {
                        if !matches!(name, "ready" | "resync") {
                            saw_event = true;
                        }
                        sink(AppEvent::CenterSync { topic });
                    }
                }
            },
        );

        if stop.load(Ordering::Relaxed) {
            break;
        }
        // 账号切换或退出后旧流的结果直接丢弃，由下一轮取新代际快照。
        if !backend.center_stream_valid(target.generation) {
            backoff_idx = 0;
            continue;
        }

        match result {
            Ok(EventStreamEnd::SessionEnded) => {
                let _ = saw_session_event;
                backend.center_stream_unauthorized(target.generation);
                sink(AppEvent::CenterSync {
                    topic: CenterSyncTopic::Status,
                });
                backoff_idx = 0;
            }
            Ok(EventStreamEnd::Stopped) => {
                backoff_idx = 0;
            }
            Ok(EventStreamEnd::Eof) => {
                if saw_event || started.elapsed() >= cfg.stable_after {
                    backoff_idx = 0;
                }
                let delay = backoff_delay(&cfg.backoff, backoff_idx);
                backoff_idx = backoff_idx.saturating_add(1);
                if !sleep_interruptible(&stop, delay) {
                    break;
                }
            }
            Err(EventStreamError::Unauthorized) => {
                backend.center_stream_unauthorized(target.generation);
                sink(AppEvent::CenterSync {
                    topic: CenterSyncTopic::Status,
                });
                backoff_idx = 0;
            }
            Err(EventStreamError::Unsupported) => {
                unsupported_gen = Some(target.generation);
                if !sleep_interruptible(&stop, cfg.unsupported_wait) {
                    break;
                }
            }
            Err(EventStreamError::Retryable(_)) => {
                if saw_event || started.elapsed() >= cfg.stable_after {
                    backoff_idx = 0;
                }
                let delay = backoff_delay(&cfg.backoff, backoff_idx);
                backoff_idx = backoff_idx.saturating_add(1);
                if !sleep_interruptible(&stop, delay) {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_names_map_to_fixed_topics_and_unknown_is_ignored() {
        assert_eq!(map_sse_event("ready"), Some(CenterSyncTopic::All));
        assert_eq!(map_sse_event("resync"), Some(CenterSyncTopic::All));
        assert_eq!(map_sse_event("friends"), Some(CenterSyncTopic::Friends));
        assert_eq!(map_sse_event("rooms"), Some(CenterSyncTopic::Rooms));
        assert_eq!(
            map_sse_event("notifications"),
            Some(CenterSyncTopic::Notifications)
        );
        assert_eq!(map_sse_event("session"), None);
        assert_eq!(map_sse_event("anything-else"), None);
    }

    #[test]
    fn backoff_grows_and_caps() {
        let delays: Vec<u64> = (0..9)
            .map(|i| backoff_delay(&CENTER_EVENTS_BACKOFF, i).as_secs())
            .collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 16, 32, 60, 60, 60]);
    }

    #[test]
    fn center_sync_event_has_no_payload_besides_topic() {
        let event = AppEvent::CenterSync {
            topic: CenterSyncTopic::Notifications,
        };
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(value["kind"], "center-sync");
        assert_eq!(value["topic"], "notifications");
        assert_eq!(value.as_object().unwrap().len(), 2);
    }
}