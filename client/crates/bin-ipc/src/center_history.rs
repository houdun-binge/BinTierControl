//! 中心组网的延迟 / 流量历史。
//!
//! 中心只给「此刻」的快照：`center_network()` 每次现场跑 `easytier-cli`
//! 读 peer 延迟与累计流量，下一次调用整体覆盖。界面轮询只在这一页可见时
//! 发生，离开页面就什么都不剩，跨重启更是全丢。所以历史由客户端自己采：
//!
//! - 后台线程每 [`CENTER_HISTORY_SAMPLE`] 抽样一次，**不依赖任何页面**；
//! - 每个房间一行 JSONL，累计计数器原样落盘，速率在读取时差分；
//! - 只保留最近 24 小时，文件超过上限时顺带裁剪；
//! - 记录只含房间实例名、用户设备数与平均延迟，不含任何服务器地址。
//!
//! 为什么不放中心：历史是「本机看到的网络质量」，不同设备、不同线路各自的
//! 视角不同；中心多存一份反而多一处隐私面。放本机也天然按账号隔离（记录里
//! 带用户名，读取时过滤）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::backend::Backend;

/// 历史文件名（位于 `~/.bintier/`）。
pub const CENTER_HISTORY_FILE: &str = "center-history.jsonl";

/// 连接事件文件名（位于 `~/.bintier/`）。
///
/// 与采样分开一个文件：事件是稀疏的「开始 / 中断」，采样是 30 秒一条的曲线。
/// 混在一起会让读取曲线的一方不得不逐行过滤，旧版本客户端也会把事件行
/// 当成一条没有流量的采样点。
pub const CENTER_EVENTS_FILE: &str = "center-events.jsonl";

/// 采样间隔。
///
/// 30 秒是「曲线看得清抖动」与「一天只写约 2880 行/房间」之间的折中。
/// 再密一点对排障帮助不大，却会成倍放大磁盘与裁剪开销。
pub const CENTER_HISTORY_SAMPLE: Duration = Duration::from_secs(30);

/// 保留窗口：24 小时。与界面上的最长档位一致。
pub const CENTER_HISTORY_KEEP_MS: u64 = 24 * 60 * 60 * 1000;

/// 行数上限，防止异常情况下文件无限增长。
const CENTER_HISTORY_MAX_LINES: usize = 24_000;

/// 文件超过这个大小就裁剪一次。检查 `metadata` 很便宜，可以每次采样都做。
const CENTER_HISTORY_TRIM_ABOVE: u64 = 2 * 1024 * 1024;

/// 两次采样间隔超过它，就认为中间断开过，不画跨断点的速率。
const RATE_MAX_GAP_MS: u64 = 5 * 60 * 1000;

/// 事件文件的行数上限。事件比采样稀疏得多，6000 条足够覆盖长期反复重连。
const CENTER_EVENTS_MAX_LINES: usize = 6_000;

/// 事件文件超过这个大小就裁剪一次。
const CENTER_EVENTS_TRIM_ABOVE: u64 = 512 * 1024;

/// 一次响应最多返回多少条连接事件：时间线只展示最近一段，多了反而没人看。
pub const CENTER_EVENTS_RETURN: usize = 60;

/// 一行采样。
///
/// `rx_bytes` / `tx_bytes` 是内核的**累计**计数器，保留原值，
/// 速率在 [`points_for`] 里差分——这样中途漏采也不会把历史算错。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub at_ms: u64,
    /// 采样时的登录账号。历史按账号隔离，切换账号看不到别人的曲线。
    pub account: String,
    /// 房间的实例名（`network_name`），不是展示名：展示名可以改，实例名稳定。
    pub room: String,
    /// 用户设备数（不含本机与接入网关）。
    #[serde(default)]
    pub users: usize,
    /// 用户设备的平均延迟。没有可用的用户设备时为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
    #[serde(default)]
    pub peers_sampled: bool,
    #[serde(default)]
    pub traffic_sampled: bool,
}

/// 一行的读取视图：计数器已经变成速率。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HistoryPoint {
    pub at_ms: u64,
    pub latency_ms: Option<f64>,
    pub users: usize,
    pub peers_sampled: bool,
    pub traffic_sampled: bool,
    /// 差分后的收发速率；计数器回退或间隔过长时为 `None`（界面断线）。
    pub rx_bps: Option<f64>,
    pub tx_bps: Option<f64>,
}

/// 窗口内出现过的房间。
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryRoom {
    pub room: String,
    pub samples: usize,
    pub last_ms: u64,
}

/// 连接事件的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionEventKind {
    /// 这个房间开始被观察到（本机连上组网）。
    Connected,
    /// 房间从观察列表里消失（本机断开、组网停止或退出登录）。
    Disconnected,
}

impl ConnectionEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Disconnected => "disconnected",
        }
    }
}

/// 一条连接事件。只含房间实例名与时间，不含任何地址。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionEvent {
    pub at_ms: u64,
    /// 事件发生时的登录账号。和曲线一样按账号隔离。
    pub account: String,
    /// 房间实例名（`network_name`）。
    pub room: String,
    pub kind: ConnectionEventKind,
}

/// 把一次房间快照转成记录。没有房间名、或 peer / 流量都没采到的跳过：
/// 写入一行全 `false` 的空记录只会让图看起来「断了一下」。
pub fn record_from_room(
    account: &str,
    at_ms: u64,
    room: &bin_instance::CenterRoomNetwork,
) -> Option<HistoryRecord> {
    let name = room
        .network_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if !room.peers_sampled && !room.traffic_sampled {
        return None;
    }
    let users: Vec<&bin_state::PeerSnapshot> = room
        .peers
        .iter()
        .filter(|p| p.role == bin_state::PeerRole::User)
        .collect();
    let latency_ms = if room.peers_sampled {
        let values: Vec<f64> = users
            .iter()
            .filter_map(|p| p.latency_ms)
            .filter(|v| v.is_finite() && *v >= 0.0)
            .collect();
        if values.is_empty() {
            None
        } else {
            Some(values.iter().sum::<f64>() / values.len() as f64)
        }
    } else {
        None
    };
    Some(HistoryRecord {
        at_ms,
        account: account.to_string(),
        room: name.to_string(),
        users: users.len(),
        latency_ms,
        rx_bytes: room.rx_bytes,
        tx_bytes: room.tx_bytes,
        peers_sampled: room.peers_sampled,
        traffic_sampled: room.traffic_sampled,
    })
}

/// 追加一次采样的全部房间。返回写入行数。
pub fn append_samples(
    path: &Path,
    account: &str,
    at_ms: u64,
    rooms: &[bin_instance::CenterRoomNetwork],
) -> std::io::Result<usize> {
    let mut lines = String::new();
    for room in rooms {
        let Some(record) = record_from_room(account, at_ms, room) else {
            continue;
        };
        match serde_json::to_string(&record) {
            Ok(line) => {
                lines.push_str(&line);
                lines.push('\n');
            }
            Err(_) => continue,
        }
    }
    if lines.is_empty() {
        return Ok(0);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(lines.as_bytes())?;
    Ok(lines.lines().count())
}

/// 读全部记录。坏行（升级残留、半行）直接跳过：历史是尽力而为的数据，
/// 不能因为一行坏了就让整页报错。
pub fn read_records(path: &Path) -> Vec<HistoryRecord> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<HistoryRecord>(line.trim()).ok())
        .collect()
}

/// 追加一批同类型的连接事件（每个房间一行）。返回写入行数。
pub fn append_events(
    path: &Path,
    account: &str,
    at_ms: u64,
    rooms: &BTreeSet<String>,
    kind: ConnectionEventKind,
) -> std::io::Result<usize> {
    if rooms.is_empty() {
        return Ok(0);
    }
    let mut lines = String::new();
    for room in rooms {
        let event = ConnectionEvent {
            at_ms,
            account: account.to_string(),
            room: room.clone(),
            kind,
        };
        match serde_json::to_string(&event) {
            Ok(line) => {
                lines.push_str(&line);
                lines.push('\n');
            }
            Err(_) => continue,
        }
    }
    if lines.is_empty() {
        return Ok(0);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(lines.as_bytes())?;
    Ok(lines.lines().count())
}

/// 读全部连接事件。坏行跳过，事件是尽力而为的数据。
pub fn read_events(path: &Path) -> Vec<ConnectionEvent> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<ConnectionEvent>(line.trim()).ok())
        .collect()
}

/// 事件文件是否已经大到需要裁剪。
pub fn needs_events_trim(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.len() > CENTER_EVENTS_TRIM_ABOVE)
        .unwrap_or(false)
}

/// 裁掉窗口外与超出行数上限的连接事件。写临时文件再改名，避免留下半截。
pub fn trim_events(path: &Path, now_ms: u64, keep_ms: u64) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut events = read_events(path);
    events.sort_by_key(|e| e.at_ms);
    events.retain(|e| now_ms.saturating_sub(e.at_ms) <= keep_ms);
    if events.len() > CENTER_EVENTS_MAX_LINES {
        let drop = events.len() - CENTER_EVENTS_MAX_LINES;
        events.drain(..drop);
    }

    let tmp = path.with_extension("jsonl.tmp");
    {
        let mut file = fs::File::create(&tmp)?;
        for event in &events {
            if let Ok(line) = serde_json::to_string(event) {
                file.write_all(line.as_bytes())?;
                file.write_all(b"\n")?;
            }
        }
        file.flush()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// 比较两次观察到的房间集合，返回 (新连上的, 断开的)。
///
/// 这是事件记录的唯一判定点：后台采样每 30 秒拿当前房间集合和上一次比，
/// 只把集合变化写成事件，持续的在线状态不会重复刷屏。
pub fn diff_rooms(
    previous: &BTreeSet<String>,
    current: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    let connected = current.difference(previous).cloned().collect();
    let disconnected = previous.difference(current).cloned().collect();
    (connected, disconnected)
}

/// 某房间在窗口内的连接事件，旧→新。
pub fn events_for(
    events: &[ConnectionEvent],
    account: &str,
    room: &str,
    since_ms: u64,
) -> Vec<ConnectionEvent> {
    let mut filtered: Vec<ConnectionEvent> = events
        .iter()
        .filter(|e| e.account == account && e.room == room && e.at_ms >= since_ms)
        .cloned()
        .collect();
    filtered.sort_by_key(|e| e.at_ms);
    filtered
}

/// 这个房间最后一次记录的事件类型。
///
/// 进程刚启动时用它判断「上次退出前本来就是连接状态」：这种情况不应该
/// 再补一条 `connected`，否则每次启动都会凭空多出一次「连接开始」。
pub fn latest_kind_for(
    events: &[ConnectionEvent],
    account: &str,
    room: &str,
) -> Option<ConnectionEventKind> {
    events
        .iter()
        .filter(|e| e.account == account && e.room == room)
        .max_by_key(|e| e.at_ms)
        .map(|e| e.kind)
}

/// 文件是否已经大到需要裁剪。
pub fn needs_trim(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.len() > CENTER_HISTORY_TRIM_ABOVE)
        .unwrap_or(false)
}

/// 裁掉窗口外与超出行数上限的记录。
///
/// 先写临时文件再改名：裁剪途中崩溃也不会留下写了一半的历史。
pub fn trim(path: &Path, now_ms: u64, keep_ms: u64) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut records = read_records(path);
    records.sort_by_key(|r| r.at_ms);
    records.retain(|r| now_ms.saturating_sub(r.at_ms) <= keep_ms);
    if records.len() > CENTER_HISTORY_MAX_LINES {
        let drop = records.len() - CENTER_HISTORY_MAX_LINES;
        records.drain(..drop);
    }

    let tmp = path.with_extension("jsonl.tmp");
    {
        let mut file = fs::File::create(&tmp)?;
        for record in &records {
            if let Ok(line) = serde_json::to_string(record) {
                file.write_all(line.as_bytes())?;
                file.write_all(b"\n")?;
            }
        }
        file.flush()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// 窗口内出现过的房间，按最近采样时间倒序。
pub fn rooms_in(records: &[HistoryRecord], account: &str, since_ms: u64) -> Vec<HistoryRoom> {
    rooms_in_with_events(records, &[], account, since_ms)
}

/// 窗口内出现过的房间，同时把只有连接事件、没有采样的房间算进来。
///
/// 例如本机断开后再没连上：曲线没有点，但「什么时候断的」正是用户想看的，
/// 所以房间选择器不能因为零采样就把这个房间藏掉。
pub fn rooms_in_with_events(
    records: &[HistoryRecord],
    events: &[ConnectionEvent],
    account: &str,
    since_ms: u64,
) -> Vec<HistoryRoom> {
    let mut by_room: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    for record in records {
        if record.account != account || record.at_ms < since_ms {
            continue;
        }
        let entry = by_room.entry(record.room.clone()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 = entry.1.max(record.at_ms);
    }
    for event in events {
        if event.account != account || event.at_ms < since_ms {
            continue;
        }
        let entry = by_room.entry(event.room.clone()).or_insert((0, 0));
        entry.1 = entry.1.max(event.at_ms);
    }
    let mut rooms: Vec<HistoryRoom> = by_room
        .into_iter()
        .map(|(room, (samples, last_ms))| HistoryRoom {
            room,
            samples,
            last_ms,
        })
        .collect();
    rooms.sort_by(|a, b| b.last_ms.cmp(&a.last_ms).then_with(|| a.room.cmp(&b.room)));
    rooms
}

/// 某房间在窗口内的曲线点。
///
/// 窗口外的前一条记录也参与差分，这样窗口里的第一个点就有速率；但只有
/// `since_ms` 之后的点会返回。
pub fn points_for(
    records: &[HistoryRecord],
    account: &str,
    room: &str,
    since_ms: u64,
) -> Vec<HistoryPoint> {
    let mut filtered: Vec<&HistoryRecord> = records
        .iter()
        .filter(|r| r.account == account && r.room == room)
        .collect();
    filtered.sort_by_key(|r| r.at_ms);

    let mut points = Vec::with_capacity(filtered.len());
    let mut prev: Option<&HistoryRecord> = None;
    for record in filtered {
        let mut rx_bps = None;
        let mut tx_bps = None;
        if let Some(prev) = prev {
            let dt_ms = record.at_ms.saturating_sub(prev.at_ms);
            let counters_ok = record.traffic_sampled
                && prev.traffic_sampled
                && record.rx_bytes >= prev.rx_bytes
                && record.tx_bytes >= prev.tx_bytes;
            if counters_ok && dt_ms > 0 && dt_ms <= RATE_MAX_GAP_MS {
                let dt = dt_ms as f64 / 1000.0;
                rx_bps = Some((record.rx_bytes - prev.rx_bytes) as f64 / dt);
                tx_bps = Some((record.tx_bytes - prev.tx_bytes) as f64 / dt);
            }
        }
        prev = Some(record);
        if record.at_ms < since_ms {
            continue;
        }
        points.push(HistoryPoint {
            at_ms: record.at_ms,
            latency_ms: record.latency_ms,
            users: record.users,
            peers_sampled: record.peers_sampled,
            traffic_sampled: record.traffic_sampled,
            rx_bps,
            tx_bps,
        });
    }
    points
}

/// 后台采样线程。
///
/// 与 [`crate::CenterSupervisor`] 一样，`Drop` 是停止信号；退出时**不 join**，
/// 采样里有一次最长 3 秒的中心请求，不该拖着进程退出。
pub struct CenterHistoryRecorder {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    /// 退出时用来补记最后一段连接的断开事件。
    backend: Arc<Backend>,
}

impl CenterHistoryRecorder {
    pub fn start(backend: Arc<Backend>) -> std::io::Result<Self> {
        Self::with_tick(backend, CENTER_HISTORY_SAMPLE)
    }

    pub fn with_tick(backend: Arc<Backend>, tick: Duration) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flush_backend = Arc::clone(&backend);
        let handle = {
            let stop = Arc::clone(&stop);
            thread::Builder::new()
                .name("bintier-center-history".to_string())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        if let Err(e) = backend.center_history_sample() {
                            eprintln!("[BinTierControl] 组网历史采样失败：{e}");
                        }
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        thread::park_timeout(tick);
                    }
                })?
        };
        Ok(Self {
            stop,
            handle: Some(handle),
            backend: flush_backend,
        })
    }
}

impl Drop for CenterHistoryRecorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            drop(handle);
        }
        // 正常退出 / 热重载时补记最后一轮观察到的房间已断开，
        // 否则时间线会停在「连接中」。重复调用是幂等的（房间集合已清空）。
        self.backend.center_history_flush();
    }
}

/// 采样文件的默认位置。
pub fn history_path(base: &Path) -> PathBuf {
    base.join(CENTER_HISTORY_FILE)
}

/// 连接事件文件的默认位置。
pub fn history_events_path(base: &Path) -> PathBuf {
    base.join(CENTER_EVENTS_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bin_instance::CenterRoomNetwork;
    use bin_rpc::RouteCost;
    use bin_state::{PeerRole, PeerSnapshot};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bintier-history-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn peer(role: PeerRole, latency: Option<f64>) -> PeerSnapshot {
        PeerSnapshot {
            key: format!("k-{role:?}-{latency:?}"),
            hostname: None,
            ipv4: if role == PeerRole::User {
                Some("10.0.0.2".into())
            } else {
                None
            },
            cost: RouteCost::P2p,
            latency_ms: latency,
            tunnel_proto: None,
            role,
        }
    }

    fn room(sampled: bool) -> CenterRoomNetwork {
        CenterRoomNetwork {
            network_name: Some("room-a".into()),
            peers: vec![
                peer(PeerRole::User, Some(10.0)),
                peer(PeerRole::User, Some(30.0)),
                peer(PeerRole::Server, Some(99.0)),
            ],
            peers_sampled: sampled,
            traffic_sampled: sampled,
            rx_bytes: 100,
            tx_bytes: 50,
            ..CenterRoomNetwork::default()
        }
    }

    #[test]
    fn record_averages_only_user_peers() {
        let record = record_from_room("alice", 1_000, &room(true)).unwrap();
        assert_eq!(record.account, "alice");
        assert_eq!(record.room, "room-a");
        assert_eq!(record.users, 2);
        assert_eq!(record.latency_ms, Some(20.0));
        assert!(record.peers_sampled && record.traffic_sampled);
    }

    #[test]
    fn record_skips_rooms_without_any_sample() {
        let mut unsampled = room(false);
        unsampled.network_name = Some("room-b".into());
        assert!(record_from_room("alice", 1_000, &unsampled).is_none());
        let mut unnamed = room(true);
        unnamed.network_name = None;
        assert!(record_from_room("alice", 1_000, &unnamed).is_none());
    }

    #[test]
    fn rates_break_on_counter_reset_and_long_gap() {
        let records = vec![
            HistoryRecord {
                at_ms: 0,
                account: "a".into(),
                room: "r".into(),
                rx_bytes: 100,
                tx_bytes: 50,
                traffic_sampled: true,
                ..Default::default()
            },
            HistoryRecord {
                at_ms: 30_000,
                account: "a".into(),
                room: "r".into(),
                rx_bytes: 1300,
                tx_bytes: 650,
                traffic_sampled: true,
                ..Default::default()
            },
            HistoryRecord {
                at_ms: 60_000,
                account: "a".into(),
                room: "r".into(),
                rx_bytes: 10,
                tx_bytes: 5,
                traffic_sampled: true,
                ..Default::default()
            },
            HistoryRecord {
                at_ms: 60_000 + RATE_MAX_GAP_MS + 1,
                account: "a".into(),
                room: "r".into(),
                rx_bytes: 1000,
                tx_bytes: 500,
                traffic_sampled: true,
                ..Default::default()
            },
        ];
        let points = points_for(&records, "a", "r", 0);
        assert_eq!(points[0].rx_bps, None);
        assert_eq!(points[1].rx_bps, Some(40.0));
        assert_eq!(points[1].tx_bps, Some(20.0));
        assert_eq!(points[2].rx_bps, None, "计数器回退不能画出负数");
        assert_eq!(points[3].rx_bps, None, "断档超过阈值不跨断点连线");
    }

    #[test]
    fn account_and_window_filter_is_strict() {
        let records = vec![
            HistoryRecord {
                at_ms: 1_000,
                account: "alice".into(),
                room: "r".into(),
                ..Default::default()
            },
            HistoryRecord {
                at_ms: 2_000,
                account: "bob".into(),
                room: "r".into(),
                ..Default::default()
            },
            HistoryRecord {
                at_ms: 5_000,
                account: "alice".into(),
                room: "r2".into(),
                ..Default::default()
            },
        ];
        let rooms = rooms_in(&records, "alice", 0);
        assert_eq!(rooms.len(), 2);
        assert_eq!(rooms[0].room, "r2", "最近采样的房间排前面");
        assert_eq!(points_for(&records, "alice", "r", 0).len(), 1);
        assert_eq!(points_for(&records, "bob", "r", 3_000).len(), 0);
    }

    #[test]
    fn trim_keeps_window_and_rewrites_atomically() {
        let dir = temp_dir("trim");
        let path = history_path(&dir);
        let now = CENTER_HISTORY_KEEP_MS + 10_000;
        let records = vec![
            HistoryRecord {
                at_ms: 1_000,
                account: "a".into(),
                room: "r".into(),
                ..Default::default()
            },
            HistoryRecord {
                at_ms: now - 1_000,
                account: "a".into(),
                room: "r".into(),
                ..Default::default()
            },
        ];
        let mut text = String::new();
        for r in &records {
            text.push_str(&serde_json::to_string(r).unwrap());
            text.push('\n');
        }
        fs::write(&path, text).unwrap();
        trim(&path, now, CENTER_HISTORY_KEEP_MS).unwrap();
        let kept = read_records(&path);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].at_ms, now - 1_000);
        assert!(!path.with_extension("jsonl.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_then_read_round_trips() {
        let dir = temp_dir("append");
        let path = history_path(&dir);
        let written = append_samples(&path, "alice", 1_000, &[room(true)]).unwrap();
        assert_eq!(written, 1);
        let records = read_records(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].room, "room-a");
        // 追加不覆盖。
        append_samples(&path, "alice", 31_000, &[room(true)]).unwrap();
        assert_eq!(read_records(&path).len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    fn rooms(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn room_diff_reports_only_changes() {
        let previous = rooms(&["a", "b"]);
        let current = rooms(&["b", "c"]);
        let (connected, disconnected) = diff_rooms(&previous, &current);
        assert_eq!(connected, vec!["c".to_string()]);
        assert_eq!(disconnected, vec!["a".to_string()]);
        let (none_connected, none_disconnected) = diff_rooms(&previous, &previous);
        assert!(none_connected.is_empty() && none_disconnected.is_empty());
    }

    #[test]
    fn events_are_scoped_and_event_only_rooms_stay_visible() {
        let dir = temp_dir("events");
        let path = history_events_path(&dir);
        let r = rooms(&["room-a"]);
        assert_eq!(
            append_events(&path, "alice", 1_000, &r, ConnectionEventKind::Connected).unwrap(),
            1
        );
        append_events(&path, "alice", 2_000, &r, ConnectionEventKind::Disconnected).unwrap();
        append_events(&path, "bob", 3_000, &r, ConnectionEventKind::Connected).unwrap();

        let events = read_events(&path);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].kind, ConnectionEventKind::Connected);
        let alice = events_for(&events, "alice", "room-a", 0);
        assert_eq!(alice.len(), 2);
        assert_eq!(alice[1].kind, ConnectionEventKind::Disconnected);
        assert_eq!(events_for(&events, "alice", "room-a", 1_500).len(), 1);
        assert!(events_for(&events, "bob", "room-a", 0).len() == 1);
        assert_eq!(
            latest_kind_for(&events, "alice", "room-a"),
            Some(ConnectionEventKind::Disconnected)
        );
        assert_eq!(
            latest_kind_for(&events, "bob", "room-a"),
            Some(ConnectionEventKind::Connected)
        );
        assert_eq!(latest_kind_for(&events, "alice", "room-b"), None);

        // 没有采样、只有事件的房间也要出现在选择器里。
        let merged = rooms_in_with_events(&[], &events, "alice", 0);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].room, "room-a");
        assert_eq!(merged[0].samples, 0);
        assert_eq!(merged[0].last_ms, 2_000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn event_trim_keeps_window_and_rewrites_atomically() {
        let dir = temp_dir("events-trim");
        let path = history_events_path(&dir);
        let now = CENTER_HISTORY_KEEP_MS + 10_000;
        let r = rooms(&["r"]);
        append_events(&path, "a", 1_000, &r, ConnectionEventKind::Connected).unwrap();
        append_events(&path, "a", now - 1_000, &r, ConnectionEventKind::Connected).unwrap();
        trim_events(&path, now, CENTER_HISTORY_KEEP_MS).unwrap();
        let kept = read_events(&path);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].at_ms, now - 1_000);
        assert!(!path.with_extension("jsonl.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}