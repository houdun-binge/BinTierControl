//! `~/.bintier` 目录布局。
//!
//! 目录以实例 **id** 命名（而非 name），这样用户改名不需要搬目录。

use std::path::{Path, PathBuf};

use crate::error::{ConfigError, Result};

pub const BASE_DIR_NAME: &str = ".bintier";
pub const GLOBAL_FILE: &str = "global.bin.toml";
pub const INSTANCE_FILE: &str = "instance.bin.toml";
pub const CORE_FILE: &str = "core.toml";
/// 网络档案：单文件存全部网络（网络名不能当路径分量，见 [`BinPaths::safe_id`]）。
pub const NETWORKS_FILE: &str = "networks.bin.toml";
/// 服务器节点档案：单文件存全部对端地址簿（理由同网络档案）。
pub const SERVERS_FILE: &str = "servers.bin.toml";
/// 服务档案：虚拟网内可访问端点的书签（单文件，理由同网络档案）。
pub const SERVICES_FILE: &str = "services.bin.toml";
/// ACL 规则档案（本机防火墙代偿）。
pub const ACL_FILE: &str = "acl.bin.toml";
/// 本地成员簿。
pub const MEMBERS_FILE: &str = "members.bin.toml";
/// 中心设备身份（machine_id + 账号）。**不存中心地址**。
pub const CENTER_FILE: &str = "center.bin.toml";
/// 应用内通知中心（JSONL，最多 200 条）。
pub const NOTIFICATIONS_FILE: &str = "notifications.jsonl";
/// 通知中心的好友/房间轮询基线（跨重启去重）。
pub const NOTIFICATIONS_STATE_FILE: &str = "notifications-state.json";

#[derive(Debug, Clone)]
pub struct BinPaths {
    base: PathBuf,
}

impl BinPaths {
    /// 解析 `~/.bintier`。
    pub fn resolve() -> Result<Self> {
        let home = home_dir().ok_or(ConfigError::NoHomeDir)?;
        Ok(Self::with_base(home.join(BASE_DIR_NAME)))
    }

    /// 指定根目录（测试、便携模式、迁移工具用）。
    pub fn with_base(base: impl Into<PathBuf>) -> Self {
        Self { base: base.into() }
    }

    pub fn base(&self) -> &Path {
        &self.base
    }

    pub fn global_file(&self) -> PathBuf {
        self.base.join(GLOBAL_FILE)
    }

    pub fn notifications_file(&self) -> PathBuf {
        self.base.join(NOTIFICATIONS_FILE)
    }

    pub fn notifications_state_file(&self) -> PathBuf {
        self.base.join(NOTIFICATIONS_STATE_FILE)
    }

    pub fn instances_dir(&self) -> PathBuf {
        self.base.join("instances")
    }

    /// 网络档案文件。
    ///
    /// 不做成 `networks/<name>.toml`：网络名允许中文和空格，直接当路径分量既会
    /// 撞上 `safe_id` 的限制，又要处理大小写不敏感文件系统的合并问题。单文件更省事。
    pub fn networks_file(&self) -> PathBuf {
        self.base.join(NETWORKS_FILE)
    }

    /// 服务器节点档案文件。
    pub fn servers_file(&self) -> PathBuf {
        self.base.join(SERVERS_FILE)
    }

    /// 服务档案文件。
    pub fn services_file(&self) -> PathBuf {
        self.base.join(SERVICES_FILE)
    }

    pub fn acl_file(&self) -> PathBuf {
        self.base.join(ACL_FILE)
    }

    pub fn members_file(&self) -> PathBuf {
        self.base.join(MEMBERS_FILE)
    }

    /// 中心设备身份文件。
    pub fn center_file(&self) -> PathBuf {
        self.base.join(CENTER_FILE)
    }

    /// 中心会话内核日志目录。与实例日志分开，便于诊断「中心连不上」。
    pub fn center_logs_dir(&self) -> PathBuf {
        self.base.join("center").join("logs")
    }

    /// 实例目录：`instances/<id>/`。
    pub fn instance_dir(&self, id: &str) -> PathBuf {
        self.instances_dir().join(id)
    }

    pub fn instance_config(&self, id: &str) -> PathBuf {
        self.instance_dir(id).join(INSTANCE_FILE)
    }

    /// 生成物：每次启动重写。
    pub fn core_toml(&self, id: &str) -> PathBuf {
        self.instance_dir(id).join(CORE_FILE)
    }

    pub fn logs_dir(&self, id: &str) -> PathBuf {
        self.instance_dir(id).join("logs")
    }

    pub fn kernels_dir(&self) -> PathBuf {
        self.base.join("kernels")
    }

    pub fn kernel_dir(&self, dir_name: &str) -> PathBuf {
        self.kernels_dir().join(dir_name)
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.base.join("runtime")
    }

    pub fn ports_file(&self) -> PathBuf {
        self.runtime_dir().join("ports.json")
    }

    pub fn state_file(&self) -> PathBuf {
        self.runtime_dir().join("state.json")
    }

    pub fn secrets_dir(&self) -> PathBuf {
        self.base.join("secrets")
    }

    pub fn share_file(&self, name: &str) -> PathBuf {
        self.base.join(format!("{name}.binshare"))
    }

    /// 建目录骨架（幂等）。
    pub fn ensure_layout(&self) -> Result<()> {
        for dir in [
            self.base.clone(),
            self.instances_dir(),
            self.kernels_dir(),
            self.runtime_dir(),
            self.secrets_dir(),
            self.center_logs_dir(),
        ] {
            std::fs::create_dir_all(&dir).map_err(|e| ConfigError::io(&dir, e))?;
        }
        Ok(())
    }

    /// 校验 id 只能作为单层路径分量，阻断 `..` 穿越。
    pub fn safe_id(id: &str) -> Result<&str> {
        let ok = !id.is_empty()
            && id.len() <= 64
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if ok {
            Ok(id)
        } else {
            Err(ConfigError::validation(
                "id",
                format!("`{id}` is not a safe path component"),
            ))
        }
    }
}

/// Windows 用 `USERPROFILE`，类 Unix 用 `HOME`。
fn home_dir() -> Option<PathBuf> {
    pick_home_dir(
        std::env::var_os("BINTIER_HOME_OVERRIDE"),
        option_env!("BINTIER_ACCEPTANCE_HOME"),
        std::env::var_os("USERPROFILE"),
        std::env::var_os("HOME"),
    )
}

fn pick_home_dir(
    runtime_override: Option<std::ffi::OsString>,
    compile_time_override: Option<&str>,
    user_profile: Option<std::ffi::OsString>,
    unix_home: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    if let Some(value) = runtime_override.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(value));
    }
    if let Some(value) = compile_time_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(PathBuf::from(value));
    }
    user_profile
        .filter(|value| !value.is_empty())
        .or_else(|| unix_home.filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_stable() {
        let p = BinPaths::with_base("/tmp/bintier");
        assert!(p.global_file().ends_with("global.bin.toml"));
        assert!(p.instance_config("abc").ends_with("instances/abc/instance.bin.toml"));
        assert!(p.core_toml("abc").ends_with("instances/abc/core.toml"));
        assert!(p.ports_file().ends_with("runtime/ports.json"));
        assert!(p.networks_file().ends_with("networks.bin.toml"));
        assert!(p.servers_file().ends_with("servers.bin.toml"));
    }

    #[test]
    fn ids_cannot_escape() {
        assert!(BinPaths::safe_id("01JE7ZK3Q9X2M4T8").is_ok());
        assert!(BinPaths::safe_id("../etc").is_err());
        assert!(BinPaths::safe_id("a/b").is_err());
        assert!(BinPaths::safe_id("").is_err());
    }

    #[test]
    fn compiled_acceptance_home_survives_elevation_environment_reset() {
        let selected = pick_home_dir(
            None,
            Some("D:/isolated/acceptance-home"),
            Some("C:/Users/example".into()),
            None,
        )
        .expect("compiled acceptance home");
        assert_eq!(selected, PathBuf::from("D:/isolated/acceptance-home"));

        let runtime = pick_home_dir(
            Some("D:/runtime/home".into()),
            Some("D:/isolated/acceptance-home"),
            Some("C:/Users/example".into()),
            None,
        )
        .expect("runtime override");
        assert_eq!(runtime, PathBuf::from("D:/runtime/home"));
    }
}
