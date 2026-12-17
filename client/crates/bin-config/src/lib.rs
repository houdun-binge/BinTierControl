//! BinTierControl 配置层：`.bin.toml` 数据模型、`core.toml` 渲染、密钥引用、路径布局。
//!
//! 设计约定（见方案 v2.0 §4.3 / §6）：
//! - 唯一真相源是 `instance.bin.toml`；
//! - `core.toml` 是渲染产物，每次启动重写，用户不应手改；
//! - `rpc_portal` 不写进 `core.toml`，只走命令行 `-r`（2.6.x 忽略该字段）。

pub const APP_VERSION: &str = "b1.0.0";

pub mod acl;
pub mod center;
pub mod error;
pub mod member;
pub mod network;
pub mod paths;
pub mod render;
pub mod schema;
pub mod secrets;
pub mod server;
pub mod service;
pub mod store;
pub mod time;

pub use acl::{
    is_private_scope, AclAction, AclBook, AclDirection, AclProtocol, AclRule, ACL_SCHEMA_VERSION,
};
pub use center::{
    api as center_api, api_url, config_server_url, validate_config_server, CenterApi,
    CenterIdentity, CenterStore, CENTER_KERNEL_VERSION, CENTER_ONLY, CENTER_SERVER,
    FAULT_NEEDS_ADMIN,
};
pub use error::{ConfigError, Result};
pub use member::{MemberBook, MemberProfile, MemberRole, MEMBER_SCHEMA_VERSION};
pub use network::{
    normalize_cidr, parse_cidr, validate_cidr, NetworkBook, NetworkProfile, NETWORK_SCHEMA_VERSION,
    NOTE_MAX_CHARS,
};
pub use paths::BinPaths;
pub use render::{build_core_toml, CoreDoc};
pub use server::{
    validate_server_addr, validate_server_name, ServerBook, ServerProfile, SERVER_SCHEMA_VERSION,
};
pub use service::{
    validate_host, validate_service_name, ServiceBook, ServiceKind, ServiceProfile,
    SERVICE_SCHEMA_VERSION,
};
pub use schema::{
    AdvancedFlags, GlobalConfig, InstanceConfig, InstanceKind, KernelChannel, ListenersSection,
    NetworkSection, PeerEntry, ProxyNetwork, RuntimeSection, DEFAULT_KERNEL_VERSION,
    RECOMMENDED_KERNEL_VERSION, REQUIRED_KERNEL_VERSION, SCHEMA_VERSION,
};
pub use secrets::{SecretRef, SecretStore};
pub use store::ConfigStore;
