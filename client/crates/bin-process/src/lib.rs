//! 进程托管：端口分配、启动参数渲染、守护退避。

pub mod error;
pub mod launcher;
pub mod ports;
pub mod supervisor;

pub use error::{ProcessError, Result};
pub use launcher::{CenterLaunch, LaunchPlan, LaunchSpec, LaunchedProcess};
pub use ports::{PortAllocator, PortPair, DEFAULT_LISTEN_BASE, DEFAULT_RPC_BASE};
pub use supervisor::{Action, BackoffPolicy, RestartDecision};
