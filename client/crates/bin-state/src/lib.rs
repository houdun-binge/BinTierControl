//! 状态派生：实例状态机、故障码、拓扑 diff、指标环形缓冲。
//!
//! 原则：**口径只在这里算一次**。前端拿到的是已归一化的计数与每秒速率，
//! 不允许各页面自己从原始 JSON 里二次推导，否则三个页面会给出三个数字。

pub mod fault;
pub mod instance;
pub mod metrics;
pub mod peerdiff;

pub use fault::FaultCode;
pub use instance::{can_transition, Health, InstanceState, InstanceStatus};
pub use metrics::{MetricsRing, MetricsTick, Rate, DEFAULT_CAPACITY};
pub use peerdiff::{diff_peers, PeerRole, PeerSnapshot, TopologyDiff};
