//! 1Hz 采集调度器 + 200ms 事件合并窗口。
//!
//! 数据源是**拉取式**的 `easytier-cli`，没有推送，所以必须有这一层：每秒拉一次，
//! diff 成事件推给前端。前端自己不轮询——否则 N 个页面各拉一次，子进程开销乘以 N。
//!
//! 三层职责分得很死：
//! 1. [`Backend::poll`] 只负责「采一次 → 产出原始事件」，不关心节奏；
//! 2. [`Merger`] 只负责「攒 + 按 key 合并」，不知道时间从哪来（`Instant` 由调用方给），
//!    因此可被单测完全驱动；
//! 3. [`Collector`] 只负责「定时调用前两者」，一行业务判断都没有。
//!
//! 为什么需要合并窗口：1Hz 采样下同一实例每秒至少产出 1 条 `metrics`，多实例 +
//! 拓扑抖动时一轮可能十几条。逐条推到前端会让 React Flow 连做多次同构重排。
//! 合并后每 200ms 最多一批，且同一实例同一类事件只留最新一份。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::backend::Backend;
use crate::events::AppEvent;

/// 采样周期。与方案 §6.5 一致：1Hz，uPlot 侧保留 300 点（5 分钟）。
pub const DEFAULT_TICK: Duration = Duration::from_millis(1_000);

/// 事件合并窗口。
pub const DEFAULT_MERGE_WINDOW: Duration = Duration::from_millis(200);

/// 事件的落点。桌面端实现为 `app.emit(...)`，CLI / 测试实现为收集到 Vec。
pub trait EventSink: Send + 'static {
    fn deliver(&self, events: Vec<AppEvent>);
}

/// 把闭包适配成 sink，省掉每个调用点的样板结构体。
///
/// 要求 `Fn`（不是 `FnMut`）：交付只读事件，不需要可变状态；调用方若要收集，
/// 用 `Mutex<Vec<_>>` 包一层即可。这样 `FnSink` 天然 `Sync`，不需要任何 unsafe。
pub struct FnSink<F: Fn(Vec<AppEvent>) + Send + Sync + 'static>(pub F);

impl<F: Fn(Vec<AppEvent>) + Send + Sync + 'static> EventSink for FnSink<F> {
    fn deliver(&self, events: Vec<AppEvent>) {
        (self.0)(events)
    }
}

/// 采集器的运行计数，用于诊断「采集是不是卡住了」。
#[derive(Debug, Default)]
pub struct CollectorStats {
    pub ticks: AtomicU64,
    pub poll_errors: AtomicU64,
    pub events_emitted: AtomicU64,
    pub batches: AtomicU64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatsSnapshot {
    pub ticks: u64,
    pub poll_errors: u64,
    pub events_emitted: u64,
    pub batches: u64,
}

impl CollectorStats {
    pub fn snapshot(&self) -> StatsSnapshot {
        StatsSnapshot {
            ticks: self.ticks.load(Ordering::Relaxed),
            poll_errors: self.poll_errors.load(Ordering::Relaxed),
            events_emitted: self.events_emitted.load(Ordering::Relaxed),
            batches: self.batches.load(Ordering::Relaxed),
        }
    }
}

/// 事件合并缓冲。**不持有线程、不读时钟**，`now` 一律由调用方传入。
pub struct Merger {
    window: Duration,
    pending: Vec<AppEvent>,
    /// 窗口开启时刻；`None` 表示当前没有待发事件。
    opened_at: Option<Instant>,
}

impl Merger {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            pending: Vec::new(),
            opened_at: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// 收下一条事件。窗口从第一条事件到达时开启。
    pub fn push(&mut self, event: AppEvent, now: Instant) {
        if self.opened_at.is_none() {
            self.opened_at = Some(now);
        }
        merge_into(&mut self.pending, event);
    }

    /// 窗口到期则交出这一批；未到期交出空 Vec（不阻塞调用方）。
    pub fn flush_if_due(&mut self, now: Instant) -> Vec<AppEvent> {
        match self.opened_at {
            Some(t) if now.duration_since(t) >= self.window => self.take(),
            _ => Vec::new(),
        }
    }

    /// 强制交出（停止时用，避免最后一秒的数据丢掉）。
    pub fn force_flush(&mut self) -> Vec<AppEvent> {
        self.take()
    }

    fn take(&mut self) -> Vec<AppEvent> {
        if self.pending.is_empty() {
            self.opened_at = None;
            return Vec::new();
        }
        self.opened_at = None;
        std::mem::take(&mut self.pending)
    }
}

/// 同 `id` + 同类事件合成一条。
fn merge_into(buf: &mut Vec<AppEvent>, event: AppEvent) {
    match event {
        AppEvent::Instance { view } => {
            if let Some(slot) = buf.iter_mut().find_map(|e| match e {
                AppEvent::Instance { view: v } if v.id == view.id => Some(v),
                _ => None,
            }) {
                *slot = view;
            } else {
                buf.push(AppEvent::Instance { view });
            }
        }
        AppEvent::Metrics { sample } => {
            if let Some(slot) = buf.iter_mut().find_map(|e| match e {
                AppEvent::Metrics { sample: s } if s.id == sample.id => Some(s),
                _ => None,
            }) {
                *slot = sample;
            } else {
                buf.push(AppEvent::Metrics { sample });
            }
        }
        AppEvent::Fault { id, error } => {
            if let Some(slot) = buf.iter_mut().find_map(|e| match e {
                AppEvent::Fault { id: i, error: err } if *i == id => Some(err),
                _ => None,
            }) {
                *slot = error;
            } else {
                buf.push(AppEvent::Fault { id, error });
            }
        }
        AppEvent::CenterSync { .. } => buf.push(event),
        AppEvent::Topology { id, diff } => {
            if let Some(slot) = buf.iter_mut().find_map(|e| match e {
                AppEvent::Topology { id: i, diff: d } if *i == id => Some(d),
                _ => None,
            }) {
                slot.absorb(diff);
            } else {
                buf.push(AppEvent::Topology { id, diff });
            }
        }
    }
}

/// 后台采集线程。`Drop` 会停线程并强制冲掉最后一批。
pub struct Collector {
    stop: Arc<AtomicBool>,
    stats: Arc<CollectorStats>,
    handle: Option<JoinHandle<()>>,
}

impl Collector {
    /// 以默认节奏启动（1Hz 采样 / 200ms 合并）。
    pub fn start(backend: Arc<Backend>, sink: impl EventSink) -> std::io::Result<Self> {
        Self::with_config(backend, DEFAULT_TICK, DEFAULT_MERGE_WINDOW, sink)
    }

    pub fn with_config(
        backend: Arc<Backend>,
        tick: Duration,
        merge_window: Duration,
        sink: impl EventSink,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(CollectorStats::default());
        let handle = {
            let stop = Arc::clone(&stop);
            let stats = Arc::clone(&stats);
            thread::Builder::new()
                .name("bintier-collector".to_string())
                .spawn(move || run(backend, tick, merge_window, sink, stop, stats))?
        };
        Ok(Self {
            stop,
            stats,
            handle: Some(handle),
        })
    }

    pub fn stats(&self) -> StatsSnapshot {
        self.stats.snapshot()
    }

    /// 停止并等待线程退出。可重复调用。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Collector {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(
    backend: Arc<Backend>,
    tick: Duration,
    merge_window: Duration,
    sink: impl EventSink,
    stop: Arc<AtomicBool>,
    stats: Arc<CollectorStats>,
) {
    let tick = tick.max(Duration::from_millis(20));
    let merge_window = merge_window.max(Duration::from_millis(1));
    let mut merger = Merger::new(merge_window);
    // 首次采样不等待，避免打开窗口后要空等一秒才看到数据。
    let mut next_tick = Instant::now();

    while !stop.load(Ordering::SeqCst) {
        let now = Instant::now();
        if now >= next_tick {
            match catch_poll(&backend) {
                Ok(events) => {
                    stats.ticks.fetch_add(1, Ordering::Relaxed);
                    for ev in events {
                        merger.push(ev, Instant::now());
                    }
                }
                Err(_) => {
                    stats.poll_errors.fetch_add(1, Ordering::Relaxed);
                }
            }
            next_tick = now + tick;
        }

        // 合并窗口到期就交一批；窗口只有 200ms，用 25ms 的粒度检查足够，
        // 又不至于把 CPU 叫醒太频繁。
        let batch = merger.flush_if_due(Instant::now());
        if !batch.is_empty() {
            stats.batches.fetch_add(1, Ordering::Relaxed);
            stats
                .events_emitted
                .fetch_add(batch.len() as u64, Ordering::Relaxed);
            sink.deliver(batch);
        }

        thread::sleep(Duration::from_millis(25));
    }

    // 退出前把剩下的交出去，否则最后一秒的曲线会缺一格。
    let tail = merger.force_flush();
    if !tail.is_empty() {
        stats.batches.fetch_add(1, Ordering::Relaxed);
        stats
            .events_emitted
            .fetch_add(tail.len() as u64, Ordering::Relaxed);
        sink.deliver(tail);
    }
}

/// `Backend::poll` 内部已经把单实例错误转成 `Fault` 事件；这里兜的是整个
/// 轮次 panic 的情况（例如状态机 bug）。采集线程不能因为一次 panic 就永久死掉。
fn catch_poll(backend: &Arc<Backend>) -> std::thread::Result<Vec<AppEvent>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| backend.poll()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{InstanceView, MetricsSample};
    use bin_config::{InstanceKind, ListenersSection};
    use bin_instance::TrafficSource;
    use bin_state::{InstanceStatus, MetricsTick, PeerSnapshot, Rate, TopologyDiff};

    fn sample(id: &str, at_ms: u64, tx: u64) -> MetricsSample {
        MetricsSample {
            id: id.into(),
            tick: MetricsTick {
                at_ms,
                tx_bytes: tx,
                rx_bytes: 0,
                latency_ms: None,
            },
            rate: Rate {
                tx_bps: tx,
                rx_bps: 0,
            },
            avg_latency_ms: None,
            traffic_source: TrafficSource::Stats,
        }
    }

    fn snap(key: &str, cost: bin_rpc::RouteCost) -> PeerSnapshot {
        PeerSnapshot {
            key: key.into(),
            hostname: Some(key.into()),
            ipv4: Some("10.0.0.1".into()),
            cost,
            latency_ms: None,
            tunnel_proto: None,
            role: bin_state::PeerRole::User,
        }
    }

    fn topology(id: &str, upserts: Vec<PeerSnapshot>, p2p: usize) -> AppEvent {
        AppEvent::Topology {
            id: id.into(),
            diff: TopologyDiff {
                upserts,
                removed: Vec::new(),
                online: p2p,
                p2p,
                relay: 0,
                unknown: 0,
            },
        }
    }

    fn view(id: &str, name: &str) -> InstanceView {
        InstanceView {
            id: id.into(),
            name: name.into(),
            kind: InstanceKind::Tun,
            kernel_version: "2.6.4".into(),
            network_name: "net".into(),
            ipv4: None,
            socks5_port: None,
            dhcp: false,
            hostname: "h".into(),
            listeners: ListenersSection::default(),
            peers: Vec::new(),
            proxy_networks: Vec::new(),
            advanced: Default::default(),
            last_event_at_ms: None,
            status: InstanceStatus::new(id, "2.6.4", "t0"),
            state_label: "运行中".into(),
            health: bin_state::Health::Healthy,
            health_label: "健康".into(),
            has_secret: true,
            running: None,
            dir: "d".into(),
            subnet_conflicts_with: Vec::new(),
        }
    }

    #[test]
    fn window_holds_events_until_due() {
        let t0 = Instant::now();
        let mut m = Merger::new(Duration::from_millis(200));
        m.push(AppEvent::Metrics { sample: sample("a", 1, 1) }, t0);
        assert_eq!(m.len(), 1);
        // 199ms 后仍未到期
        assert!(m.flush_if_due(t0 + Duration::from_millis(199)).is_empty());
        assert_eq!(m.len(), 1, "未到期不能丢事件");
        // 200ms 到期
        let batch = m.flush_if_due(t0 + Duration::from_millis(200));
        assert_eq!(batch.len(), 1);
        assert!(m.is_empty());
    }

    #[test]
    fn metrics_for_same_instance_keep_only_latest() {
        let t0 = Instant::now();
        let mut m = Merger::new(Duration::from_millis(200));
        m.push(AppEvent::Metrics { sample: sample("a", 1, 10) }, t0);
        m.push(AppEvent::Metrics { sample: sample("a", 2, 20) }, t0);
        let batch = m.force_flush();
        assert_eq!(batch.len(), 1, "同实例只留最新一帧");
        match &batch[0] {
            AppEvent::Metrics { sample } => assert_eq!(sample.tick.tx_bytes, 20),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn metrics_for_different_instances_are_kept_separately() {
        let t0 = Instant::now();
        let mut m = Merger::new(Duration::from_millis(200));
        m.push(AppEvent::Metrics { sample: sample("a", 1, 10) }, t0);
        m.push(AppEvent::Metrics { sample: sample("b", 1, 20) }, t0);
        assert_eq!(m.force_flush().len(), 2);
    }

    #[test]
    fn topology_diffs_are_absorbed_not_stacked() {
        let t0 = Instant::now();
        let mut m = Merger::new(Duration::from_millis(200));
        m.push(topology("a", vec![snap("id:1", bin_rpc::RouteCost::P2p)], 1), t0);
        m.push(topology("a", vec![snap("id:2", bin_rpc::RouteCost::P2p)], 2), t0);

        let batch = m.force_flush();
        assert_eq!(batch.len(), 1, "同一实例的拓扑要合并成一条");
        match &batch[0] {
            AppEvent::Topology { diff, .. } => {
                assert_eq!(diff.upserts.len(), 2, "两条链路都保留");
                assert_eq!(diff.p2p, 2, "计数取最新值");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn instance_view_upsert_replaces_older_state() {
        let t0 = Instant::now();
        let mut m = Merger::new(Duration::from_millis(200));
        m.push(
            AppEvent::Instance {
                view: view("a", "old"),
            },
            t0,
        );
        m.push(
            AppEvent::Instance {
                view: view("a", "new"),
            },
            t0,
        );
        let batch = m.force_flush();
        assert_eq!(batch.len(), 1);
        match &batch[0] {
            AppEvent::Instance { view } => assert_eq!(view.name, "new"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn faults_collapse_per_instance() {
        let t0 = Instant::now();
        let mut m = Merger::new(Duration::from_millis(200));
        m.push(
            AppEvent::Fault {
                id: "a".into(),
                error: crate::error::IpcError::not_running("a"),
            },
            t0,
        );
        m.push(
            AppEvent::Fault {
                id: "a".into(),
                error: crate::error::IpcError::bad_input("x", "y"),
            },
            t0,
        );
        let batch = m.force_flush();
        assert_eq!(batch.len(), 1);
        match &batch[0] {
            AppEvent::Fault { error, .. } => assert_eq!(error.code, crate::error::code::BAD_INPUT),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn force_flush_on_empty_is_noop() {
        let mut m = Merger::new(Duration::from_millis(200));
        assert!(m.force_flush().is_empty());
        assert!(m.is_empty());
    }

    #[test]
    fn window_restarts_after_flush() {
        let t0 = Instant::now();
        let mut m = Merger::new(Duration::from_millis(200));
        m.push(AppEvent::Metrics { sample: sample("a", 1, 1) }, t0);
        let _ = m.flush_if_due(t0 + Duration::from_millis(200));

        // 第二批的窗口应从新事件到达时开始，而不是沿用上一批的时间。
        let t1 = t0 + Duration::from_millis(1000);
        m.push(AppEvent::Metrics { sample: sample("a", 2, 2) }, t1);
        assert!(m.flush_if_due(t1 + Duration::from_millis(50)).is_empty());
        assert_eq!(m.flush_if_due(t1 + Duration::from_millis(200)).len(), 1);
    }

    /// 端到端：没有运行中的实例时，采集线程应当正常空转并统计 tick。
    #[test]
    fn collector_runs_and_stops_cleanly() {
        use std::sync::Mutex;

        let base = std::env::temp_dir().join(format!(
            "bintier-collector-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();

        let backend = Arc::new(Backend::new(bin_config::BinPaths::with_base(&base)).unwrap());
        let seen: Arc<Mutex<Vec<AppEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let sink_seen = Arc::clone(&seen);
        let sink = FnSink(move |events: Vec<AppEvent>| {
            sink_seen.lock().unwrap().extend(events);
        });

        let mut c = Collector::with_config(
            backend,
            Duration::from_millis(30),
            Duration::from_millis(20),
            sink,
        )
        .unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        while c.stats().ticks < 3 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        c.stop();

        assert!(c.stats().ticks >= 3, "采集线程应当持续 tick");
        assert!(seen.lock().unwrap().is_empty(), "没有运行实例时不该有事件");

        let _ = std::fs::remove_dir_all(base);
    }
}
