//! 控制面采集：以子进程方式调用 `easytier-cli -o json`。
//!
//! 为什么不用 rpc-portal 直连：
//! 1. EasyTier 是 **LGPL-3.0**，把 `easytier-proto` 链进 `bin-*` 会让整个二进制
//!    落入 LGPL 义务；子进程属聚合，不传染；
//! 2. `-o json` 的字段名比 protobuf 方法签名稳定，跨版本适配成本低。

pub mod client;
pub mod error;
pub mod models;

pub use client::{CliClient, InstanceSelector, RpcEndpoint};
pub use error::{RpcError, Result};
pub use models::{
    NatType, NodeInfo, PeerInfo, RouteCost, RouteInfo, TrafficCounters,
};
