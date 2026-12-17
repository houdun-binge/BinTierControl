//! 应用内通知中心的持久化存储。
//!
//! 和 `timeline.jsonl` 一样使用「读旧文件 → 截断 → 追加 → 原子替换」的 JSONL，
//! 但通知额外带 `id`、`read` 与跳转目标。单独一个文件：事件流是诊断记录，
//! 通知是给人看的收件箱，两者的保留与已读语义不同。
//!
//! 写盘失败统一由调用方降级为 `eprintln!`：通知是观测/提醒，不能因为磁盘
//! 问题阻断组网、登录或退出。

use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// 通知保留条数。200 条足够覆盖几周的好友/连接事件。
pub const NOTIFICATIONS_KEEP: usize = 200;

/// 一条通知。`dedupe_key` 只用于存储层去重，不进入 IPC 视图。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationEntry {
    pub id: u64,
    pub at_ms: u64,
    /// `info` / `warn` / `error`
    pub level: String,
    /// `friend_request` / `room_shared` / `room_invited` / `center` / `invite` / `system`
    pub kind: String,
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(default)]
    pub read: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedupe_key: Option<String>,
}

impl NotificationEntry {
    pub fn new(
        level: impl Into<String>,
        kind: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            id: 0,
            at_ms: now_ms(),
            level: level.into(),
            kind: kind.into(),
            title: title.into(),
            body: body.into(),
            target_page: None,
            target_id: None,
            read: false,
            dedupe_key: None,
        }
    }

    pub fn target(mut self, page: impl Into<String>, id: Option<String>) -> Self {
        self.target_page = Some(page.into());
        self.target_id = id;
        self
    }

    pub fn dedupe(mut self, key: impl Into<String>) -> Self {
        self.dedupe_key = Some(key.into());
        self
    }
}

/// 好友/房间轮询基线。只记录「已经见过」的集合，跨重启避免把旧数据
/// 当成新通知重放。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationState {
    #[serde(default)]
    pub username: String,
    /// 上次轮询时是否处于已登录状态，用于识别会话失效。
    #[serde(default)]
    pub logged_in: bool,
    /// 是否已经建立过基线。首次成功轮询只记录、不通知。
    #[serde(default)]
    pub initialized: bool,
    #[serde(default)]
    pub request_ids: Vec<i64>,
    #[serde(default)]
    pub room_ids: Vec<String>,
    /// 房主侧每个房间上次见到的待确认申请数：只在数量增加时提醒。
    #[serde(default)]
    pub pending_requests: std::collections::BTreeMap<String, usize>,
    /// 房主侧每个房间上次见到的同步失败数：只在数量增加时提醒。
    #[serde(default)]
    pub sync_failures: std::collections::BTreeMap<String, usize>,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 读全部通知，按写入顺序 **旧→新**。
pub fn read_all(path: &Path) -> Vec<NotificationEntry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<NotificationEntry>(l.trim()).ok())
        .collect()
}

/// 读最近 `limit` 条，**新→旧**。
pub fn read_latest(path: &Path, limit: usize) -> Vec<NotificationEntry> {
    let mut all = read_all(path);
    all.reverse();
    all.truncate(limit);
    all
}

/// 整表重写，入参 **旧→新**。
pub fn write_all(path: &Path, entries: &[NotificationEntry]) -> io::Result<()> {
    let mut body = String::new();
    for entry in entries {
        let line = serde_json::to_string(entry)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
        body.push_str(&line);
        body.push('\n');
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// 追加一条通知，自动分配 `id` 并裁剪到 [`NOTIFICATIONS_KEEP`]。
///
/// `dedupe_window_ms` 为 `Some` 且新通知带 `dedupe_key` 时，窗口内已有同 key
/// 的通知就跳过并返回 `false`。
pub fn append_unique(
    path: &Path,
    mut entry: NotificationEntry,
    dedupe_window_ms: Option<u64>,
) -> io::Result<bool> {
    let mut all = read_all(path);
    if let (Some(window), Some(key)) = (dedupe_window_ms, entry.dedupe_key.as_deref()) {
        let now = entry.at_ms;
        if all.iter().rev().any(|existing| {
            existing.dedupe_key.as_deref() == Some(key)
                && now.saturating_sub(existing.at_ms) < window
        }) {
            return Ok(false);
        }
    }
    entry.id = all.iter().map(|e| e.id).max().unwrap_or(0) + 1;
    all.push(entry);
    if all.len() > NOTIFICATIONS_KEEP {
        let drop = all.len() - NOTIFICATIONS_KEEP;
        all.drain(..drop);
    }
    write_all(path, &all)?;
    Ok(true)
}

/// 标记已读。`ids = None` 表示全部未读。返回实际改变的条数。
pub fn mark_read(path: &Path, ids: Option<&[u64]>) -> io::Result<usize> {
    let mut all = read_all(path);
    let mut changed = 0;
    for entry in &mut all {
        let hit = match ids {
            None => !entry.read,
            Some(list) => !entry.read && list.contains(&entry.id),
        };
        if hit {
            entry.read = true;
            changed += 1;
        }
    }
    if changed > 0 {
        write_all(path, &all)?;
    }
    Ok(changed)
}

/// 清空收件箱，返回删除条数。
pub fn clear(path: &Path) -> io::Result<usize> {
    let count = read_all(path).len();
    if count > 0 {
        write_all(path, &[])?;
    }
    Ok(count)
}

pub fn summary(path: &Path) -> (usize, usize) {
    let all = read_all(path);
    (all.iter().filter(|e| !e.read).count(), all.len())
}

pub fn read_state(path: &Path) -> NotificationState {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn write_state(path: &Path, state: &NotificationState) -> io::Result<()> {
    let body = serde_json::to_string_pretty(state)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "bintier-notifications-{}-{name}",
            uuid::Uuid::new_v4()
        ))
    }

    #[test]
    fn append_assigns_increasing_ids_and_returns_newest_first() {
        let path = temp_path("ids.jsonl");
        append_unique(&path, NotificationEntry::new("info", "system", "一", "a"), None).unwrap();
        append_unique(&path, NotificationEntry::new("warn", "center", "二", "b"), None).unwrap();
        let latest = read_latest(&path, 10);
        assert_eq!(latest.len(), 2);
        assert_eq!(latest[0].title, "二");
        assert_eq!(latest[1].title, "一");
        assert!(latest[0].id > latest[1].id);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn dedupe_window_suppresses_repeats() {
        let path = temp_path("dedupe.jsonl");
        let first = NotificationEntry::new("warn", "center", "断开", "重连中")
            .dedupe("center:retrying");
        assert!(append_unique(&path, first, Some(60_000)).unwrap());
        let second = NotificationEntry::new("warn", "center", "断开", "重连中")
            .dedupe("center:retrying");
        assert!(!append_unique(&path, second, Some(60_000)).unwrap());
        assert_eq!(read_all(&path).len(), 1);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn mark_read_and_clear_are_idempotent() {
        let path = temp_path("read.jsonl");
        for i in 0..3 {
            append_unique(
                &path,
                NotificationEntry::new("info", "system", format!("n{i}"), "b"),
                None,
            )
            .unwrap();
        }
        let ids: Vec<u64> = read_all(&path).iter().map(|e| e.id).collect();
        assert_eq!(mark_read(&path, Some(&ids[..1])).unwrap(), 1);
        assert_eq!(summary(&path), (2, 3));
        assert_eq!(mark_read(&path, Some(&ids[..1])).unwrap(), 0);
        assert_eq!(mark_read(&path, None).unwrap(), 2);
        assert_eq!(summary(&path), (0, 3));
        assert_eq!(clear(&path).unwrap(), 3);
        assert_eq!(summary(&path), (0, 0));
        assert_eq!(clear(&path).unwrap(), 0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn cap_keeps_newest_entries() {
        let path = temp_path("cap.jsonl");
        for i in 0..(NOTIFICATIONS_KEEP + 5) {
            append_unique(
                &path,
                NotificationEntry::new("info", "system", format!("n{i}"), "b"),
                None,
            )
            .unwrap();
        }
        let all = read_all(&path);
        assert_eq!(all.len(), NOTIFICATIONS_KEEP);
        assert_eq!(all.last().unwrap().title, format!("n{}", NOTIFICATIONS_KEEP + 4));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn state_round_trips() {
        let path = temp_path("state.json");
        let state = NotificationState {
            username: "alice".into(),
            logged_in: true,
            initialized: true,
            request_ids: vec![3, 4],
            room_ids: vec!["room-1".into()],
            pending_requests: [("room-1".to_string(), 2usize)].into_iter().collect(),
            sync_failures: [("room-1".to_string(), 1usize)].into_iter().collect(),
        };
        write_state(&path, &state).unwrap();
        assert_eq!(read_state(&path), state);
        let _ = std::fs::remove_file(path);
    }
}