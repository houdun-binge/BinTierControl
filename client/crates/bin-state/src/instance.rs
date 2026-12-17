//! 实例状态机与状态快照。
//!
//! 两条硬规则：
//! 1. `Running` **不等于**健康——进程活着但 RPC 死时必须显示为 `rpc_unreachable`，
//!    否则用户会看到一个「运行中」却什么都读不到的实例；
//! 2. 状态迁移只允许走白名单，禁止前端随意 set。

use serde::{Deserialize, Serialize};

use crate::fault::FaultCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstanceState {
    Created,
    Starting,
    Running,
    Stopping,
    Stopped,
    Faulted,
}

impl InstanceState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Created => "已创建",
            Self::Starting => "启动中",
            Self::Running => "运行中",
            Self::Stopping => "停止中",
            Self::Stopped => "已停止",
            Self::Faulted => "异常",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Stopped | Self::Faulted)
    }

    pub fn is_busy(self) -> bool {
        matches!(self, Self::Starting | Self::Stopping)
    }
}

/// 允许的迁移。`(from, to)` 不在表内即非法。
pub fn can_transition(from: InstanceState, to: InstanceState) -> bool {
    use InstanceState::*;
    match (from, to) {
        (Created, Starting) | (Created, Stopped) | (Created, Faulted) => true,
        (Starting, Running) | (Starting, Faulted) | (Starting, Stopping) => true,
        (Running, Stopping) | (Running, Faulted) => true,
        // 崩溃自动重启：进程没了之后回到「启动中」，退避窗口里界面不该显示
        // 「已停止」——用户没点停止，内核马上还会回来。
        (Running, Starting) => true,
        (Stopping, Stopped) | (Stopping, Faulted) => true,
        // 从已停止/异常重新拉起
        (Stopped, Starting) | (Faulted, Starting) => true,
        // 清理路径
        (Faulted, Stopped) => true,
        _ => false,
    }
}

/// UI 展示用的健康度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Healthy,
    /// 进程在，但控制面读不到数据。
    Degraded,
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceStatus {
    pub id: String,
    pub kernel_version: String,
    pub state: InstanceState,
    /// 控制面是否失联（仅 `Running` 下有意义）。
    #[serde(default)]
    pub rpc_unreachable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<FaultCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default)]
    pub rpc_port: u16,
    /// 本次进入当前状态的时间（UTC ISO-8601）。
    pub since: String,
    #[serde(default)]
    pub restart_count: u32,
}

impl InstanceStatus {
    pub fn new(id: impl Into<String>, kernel_version: impl Into<String>, since: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kernel_version: kernel_version.into(),
            state: InstanceState::Created,
            rpc_unreachable: false,
            fault: None,
            pid: None,
            rpc_port: 0,
            since: since.into(),
            restart_count: 0,
        }
    }

    pub fn is_running(&self) -> bool {
        self.state == InstanceState::Running
    }

    /// 中文健康标签，供 CLI / UI 直接使用。
    pub fn health_label(&self) -> &'static str {
        match self.health() {
            Health::Healthy => "健康",
            Health::Degraded => "控制面失联",
            Health::Down => "未运行",
        }
    }

    pub fn health(&self) -> Health {
        match self.state {
            InstanceState::Running if self.rpc_unreachable => Health::Degraded,
            InstanceState::Running => Health::Healthy,
            _ => Health::Down,
        }
    }

    /// 迁移到新状态；非法迁移返回 `false` 且不改动自身。
    pub fn transition(&mut self, to: InstanceState, since: impl Into<String>) -> bool {
        if !can_transition(self.state, to) {
            return false;
        }
        self.state = to;
        self.since = since.into();
        if to != InstanceState::Faulted {
            self.fault = None;
        }
        if to == InstanceState::Running {
            self.rpc_unreachable = false;
        }
        if to == InstanceState::Stopped {
            self.rpc_unreachable = false;
            self.pid = None;
        }
        true
    }

    /// 标记控制面失联（不改变主状态）。
    pub fn mark_rpc_unreachable(&mut self) {
        if self.state == InstanceState::Running {
            self.rpc_unreachable = true;
        }
    }

    pub fn mark_rpc_ok(&mut self) {
        self.rpc_unreachable = false;
    }

    pub fn fail(&mut self, fault: FaultCode, since: impl Into<String>) {
        self.state = InstanceState::Faulted;
        self.fault = Some(fault);
        self.rpc_unreachable = false;
        self.since = since.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path_transitions() {
        let mut s = InstanceStatus::new("i1", "2.6.4", "t0");
        assert!(s.transition(InstanceState::Starting, "t1"));
        assert!(s.transition(InstanceState::Running, "t2"));
        assert_eq!(s.health(), Health::Healthy);
        assert!(s.transition(InstanceState::Stopping, "t3"));
        assert!(s.transition(InstanceState::Stopped, "t4"));
        assert_eq!(s.health(), Health::Down);
    }

    #[test]
    fn illegal_transitions_are_rejected() {
        assert!(!can_transition(InstanceState::Created, InstanceState::Running));
        assert!(!can_transition(InstanceState::Stopped, InstanceState::Running));
        assert!(!can_transition(InstanceState::Running, InstanceState::Running));

        let mut s = InstanceStatus::new("i1", "2.6.4", "t0");
        assert!(!s.transition(InstanceState::Running, "t1"));
        assert_eq!(s.state, InstanceState::Created);
    }

    #[test]
    fn rpc_unreachable_degrades_running() {
        let mut s = InstanceStatus::new("i1", "2.6.4", "t0");
        s.transition(InstanceState::Starting, "t1");
        s.transition(InstanceState::Running, "t2");
        s.mark_rpc_unreachable();
        assert_eq!(s.health(), Health::Degraded);
        assert!(s.state == InstanceState::Running, "process is still alive");

        s.mark_rpc_ok();
        assert_eq!(s.health(), Health::Healthy);
    }

    #[test]
    fn rpc_flag_ignored_when_not_running() {
        let mut s = InstanceStatus::new("i1", "2.6.4", "t0");
        s.mark_rpc_unreachable();
        assert!(!s.rpc_unreachable);
    }

    #[test]
    fn fault_clears_previous_fault_on_restart() {
        let mut s = InstanceStatus::new("i1", "2.6.4", "t0");
        s.fail(FaultCode::PortConflict, "t1");
        assert_eq!(s.fault, Some(FaultCode::PortConflict));
        assert!(s.transition(InstanceState::Starting, "t2"));
        assert!(s.fault.is_none(), "retry must clear stale fault");
    }

    #[test]
    fn faulted_can_be_retried() {
        let mut s = InstanceStatus::new("i1", "2.6.4", "t0");
        s.fail(FaultCode::CrashLoop, "t1");
        assert!(s.transition(InstanceState::Starting, "t2"));
        assert!(s.transition(InstanceState::Running, "t3"));
    }
}
