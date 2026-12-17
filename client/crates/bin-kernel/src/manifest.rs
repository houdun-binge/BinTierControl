//! 内核 `manifest.json`：版本、来源、校验和、能力指纹、已知限制。

use std::path::{Path, PathBuf};

use bin_config::KernelChannel;
use serde::{Deserialize, Serialize};

use crate::capability::Capabilities;
use crate::error::{KernelError, Result};
use crate::version::KernelVersion;

pub const MANIFEST_FILE: &str = "manifest.json";

/// 内核来源。`Local` 意味着用户自己塞进来的二进制，不做联网校验。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// 随 BinTierControl 安装包分发。
    Bundled,
    /// 用户在本地文件系统指定。
    Local,
    /// 从官方发布源下载（Phase 4）。
    Downloaded,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::Local => "local",
            Self::Downloaded => "downloaded",
        }
    }
}

/// `core` / `cli` 的 SHA256。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileDigests {
    pub core: String,
    pub cli: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KernelManifest {
    pub version: KernelVersion,
    pub channel: KernelChannel,
    pub os: String,
    pub arch: String,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub sha256: FileDigests,
    pub installed_at: String,
    /// 二进制是否被修改过。修改后的内核必须公开源码（LGPL-3.0）。
    #[serde(default)]
    pub modified: bool,
    #[serde(default = "default_license")]
    pub license: String,
    /// 随二进制一起拷进来的伴生文件（Windows 的 `wintun.dll` / `Packet.dll` 等）。
    ///
    /// 这一项不是可选装饰：`easytier-core.exe` 在 Windows 上依赖 `wintun.dll`，
    /// 少拷一个 DLL 进程会以 `0xC0000135`（STATUS_DLL_NOT_FOUND）直接退出，
    /// 而错误信息里只有一行「empty output」，排查成本极高。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companions: Vec<String>,

    /// `--help` 探测出的长参数集合。
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// 产品口径：该版本明确不支持的能力，UI 据此给出提示。
    #[serde(default)]
    pub limits: Vec<String>,
}

fn default_license() -> String {
    "LGPL-3.0".to_string()
}

pub const fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "other"
    }
}

pub const fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "arm") {
        "arm"
    } else {
        "other"
    }
}

impl KernelManifest {
    pub fn new(version: KernelVersion, origin: Origin, sha256: FileDigests, installed_at: String) -> Self {
        Self {
            version,
            channel: if origin == Origin::Local {
                // 本地导入的版本不做稳定性承诺。
                KernelChannel::Prerelease
            } else {
                KernelChannel::Stable
            },
            os: current_os().to_string(),
            arch: current_arch().to_string(),
            origin,
            source: None,
            sha256,
            installed_at,
            modified: false,
            license: default_license(),
            companions: Vec::new(),
            capabilities: Vec::new(),
            limits: Vec::new(),
        }
    }

    /// 目录名：`easytier-<version>`。
    pub fn dir_name(&self) -> String {
        dir_name_for(&self.version)
    }

    pub fn capabilities(&self) -> Capabilities {
        Capabilities::from_flags(self.capabilities.iter().cloned())
    }

    pub fn has_capability(&self, flag: &str) -> bool {
        self.capabilities.iter().any(|c| c == flag)
    }

    /// 展示用通道标签：本地导入优先标 `local`。
    pub fn channel_label(&self) -> &'static str {
        match (self.origin, self.channel) {
            (Origin::Local, _) => "local",
            (_, KernelChannel::Stable) => "stable",
            (_, KernelChannel::Prerelease) => "prerelease",
        }
    }

    pub fn is_stable(&self) -> bool {
        self.channel == KernelChannel::Stable && self.origin != Origin::Local
    }

    pub fn manifest_path(dir: &Path) -> PathBuf {
        dir.join(MANIFEST_FILE)
    }

    pub fn load(dir: &Path) -> Result<Self> {
        let path = Self::manifest_path(dir);
        let text = std::fs::read_to_string(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                KernelError::NotFound(dir.display().to_string())
            } else {
                KernelError::io(&path, e)
            }
        })?;
        serde_json::from_str(&text).map_err(|e| KernelError::Manifest {
            path,
            reason: e.to_string(),
        })
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        let path = Self::manifest_path(dir);
        let body = serde_json::to_string_pretty(self).map_err(|e| KernelError::Manifest {
            path: path.clone(),
            reason: e.to_string(),
        })?;
        std::fs::create_dir_all(dir).map_err(|e| KernelError::io(dir, e))?;
        std::fs::write(&path, body).map_err(|e| KernelError::io(&path, e))
    }
}

pub fn dir_name_for(version: &KernelVersion) -> String {
    format!("easytier-{}", version.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_name_is_version_scoped() {
        let m = KernelManifest::new(
            KernelVersion::parse("2.6.4").unwrap(),
            Origin::Bundled,
            FileDigests::default(),
            "2026-12-08T11:40:00Z".into(),
        );
        assert_eq!(m.dir_name(), "easytier-2.6.4");
        assert!(m.is_stable());
    }

    #[test]
    fn local_import_is_never_stable() {
        let m = KernelManifest::new(
            KernelVersion::parse("2.6.4").unwrap(),
            Origin::Local,
            FileDigests::default(),
            "now".into(),
        );
        assert!(!m.is_stable());
        assert_eq!(m.channel, KernelChannel::Prerelease);
    }

    #[test]
    fn manifest_roundtrip() {
        let dir = std::env::temp_dir().join(format!("bintier-km-{}", std::process::id()));
        let mut m = KernelManifest::new(
            KernelVersion::parse("2.6.4").unwrap(),
            Origin::Bundled,
            FileDigests {
                core: "aa".into(),
                cli: "bb".into(),
            },
            "2026-12-08T11:40:00Z".into(),
        );
        m.capabilities = vec!["--rpc-portal-whitelist".into()];
        m.save(&dir).unwrap();

        let back = KernelManifest::load(&dir).unwrap();
        assert_eq!(back.version.as_str(), "2.6.4");
        assert!(back.has_capability("--rpc-portal-whitelist"));
        assert_eq!(back.sha256.core, "aa");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
