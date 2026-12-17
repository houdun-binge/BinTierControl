//! 后端 → 前端的事件。
//!
//! 只开**一个**通道（`bintier://event`），事件体自带 `kind` 判别字段。
//! 理由：前端只需要注册一次监听，新增事件类型不必改进 UI 的订阅代码；
//! 也避免 N 个通道各自定义 payload 后逐渐语义不一致。
//!
//! 事件是「状态变化」通知，不是「全量同步」：`instance` 只在
//! [`bin_state::InstanceStatus`] 真的变化时才发，`metrics` 才按 1Hz 发。

use bin_state::TopologyDiff;
use serde::{Deserialize, Serialize};

use crate::dto::{InstanceView, MetricsSample};
use crate::error::IpcError;

pub const EVENT_CHANNEL: &str = "bintier://event";

/// SSE 推送触发的刷新主题。负载只有主题名，没有任何账号或网络信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CenterSyncTopic {
    Friends,
    Rooms,
    Notifications,
    All,
    Status,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum AppEvent {
    /// 实例状态变化（启动/停止/崩溃/控制面失联恢复）。
    Instance { view: InstanceView },
    /// 拓扑增量。`diff` 为空时后端不会发。
    Topology { id: String, diff: TopologyDiff },
    /// 指标采样点，1Hz。
    Metrics { sample: MetricsSample },
    /// 后台轮询产生的错误（实例没崩，但读不到数据）。
    Fault { id: String, error: IpcError },
    /// 中心 SSE 推送的刷新提示（只在主题变化时发）。
    CenterSync { topic: CenterSyncTopic },
}

impl AppEvent {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Instance { .. } => "instance",
            Self::Topology { .. } => "topology",
            Self::Metrics { .. } => "metrics",
            Self::Fault { .. } => "fault",
            Self::CenterSync { .. } => "center-sync",
        }
    }

    pub fn instance_id(&self) -> &str {
        match self {
            Self::Instance { view } => &view.id,
            Self::Topology { id, .. } => id,
            Self::Metrics { sample } => &sample.id,
            Self::Fault { id, .. } => id,
            Self::CenterSync { .. } => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bin_state::{InstanceStatus, MetricsTick, Rate};

    fn view() -> InstanceView {
        InstanceView {
            id: "i1".into(),
            name: "home".into(),
            kind: bin_config::InstanceKind::Tun,
            kernel_version: "2.6.4".into(),
            network_name: "home".into(),
            ipv4: Some("10.126.126.10".into()),
            socks5_port: None,
            dhcp: false,
            hostname: "bintier-home".into(),
            listeners: bin_config::ListenersSection::default(),
            peers: Vec::new(),
            proxy_networks: Vec::new(),
            advanced: Default::default(),
            last_event_at_ms: None,
            status: InstanceStatus::new("i1", "2.6.4", "t0"),
            state_label: "已创建".into(),
            health: bin_state::Health::Down,
            health_label: "未运行".into(),
            has_secret: true,
            running: None,
            dir: "C:/x".into(),
            subnet_conflicts_with: Vec::new(),
        }
    }

    #[test]
    fn events_are_tagged_for_single_channel_dispatch() {
        let ev = AppEvent::Instance { view: view() };
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["kind"], "instance");
        assert_eq!(v["view"]["id"], "i1");
        assert_eq!(ev.kind(), "instance");
    }

    #[test]
    fn metrics_event_is_small() {
        let ev = AppEvent::Metrics {
            sample: MetricsSample {
                id: "i1".into(),
                tick: MetricsTick {
                    at_ms: 1,
                    tx_bytes: 2,
                    rx_bytes: 3,
                    latency_ms: None,
                },
                rate: Rate {
                    tx_bps: 4,
                    rx_bps: 5,
                },
                avg_latency_ms: None,
                traffic_source: bin_instance::TrafficSource::Stats,
            },
        };
        let s = serde_json::to_string(&ev).unwrap();
        assert!(s.len() < 300, "per-second payload must stay tiny: {s}");
        assert!(s.contains("\"kind\":\"metrics\""));
    }

    #[test]
    fn fault_event_carries_renderable_error() {
        let ev = AppEvent::Fault {
            id: "i1".into(),
            error: IpcError::not_running("i1"),
        };
        assert_eq!(ev.instance_id(), "i1");
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["error"]["code"], crate::error::code::NOT_RUNNING);
    }

    #[test]
    fn topology_event_roundtrips() {
        let ev = AppEvent::Topology {
            id: "i1".into(),
            diff: TopologyDiff {
                upserts: Vec::new(),
                removed: vec!["id:2".into()],
                online: 0,
                p2p: 0,
                relay: 0,
                unknown: 0,
            },
        };
        let s = serde_json::to_string(&ev).unwrap();
        let back: AppEvent = serde_json::from_str(&s).unwrap();
        assert_eq!(back, ev);
    }
}
