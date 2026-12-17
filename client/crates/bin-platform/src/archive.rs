//! 诊断包压缩与目录打开。
//!
//! 用 Windows 自带的 `tar.exe`（bsdtar，Win10 1803+）以 `-a` 自动按扩展名
//! 选 zip，不引入 zip 依赖；失败时把原始输出交给上层展示。

use std::path::Path;
use std::process::Command;

use crate::error::{PlatformError, Result};

/// 把 `dir` 压成 `zip`（zip 内保留 `dir` 的目录名）。
pub fn zip_dir(dir: &Path, zip: &Path) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = (dir, zip);
        return Err(PlatformError::NotSupported("zip_dir"));
    }

    #[cfg(windows)]
    {
        let parent = dir
            .parent()
            .ok_or_else(|| PlatformError::Archive(format!("目录没有父级：{}", dir.display())))?;
        let name = dir
            .file_name()
            .ok_or_else(|| PlatformError::Archive(format!("目录名无效：{}", dir.display())))?;
        let output = Command::new("tar.exe")
            .args(["-a", "-c", "-f"])
            .arg(zip)
            .arg("-C")
            .arg(parent)
            .arg(name)
            .output()
            .map_err(|e| PlatformError::Archive(format!("无法启动 tar.exe：{e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(PlatformError::Archive(stderr.trim().to_string()));
        }
        Ok(())
    }
}

/// 在资源管理器里打开一个目录（诊断包导出后定位用）。
pub fn open_folder(dir: &Path) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = dir;
        return Err(PlatformError::NotSupported("open_folder"));
    }

    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| PlatformError::Archive(format!("打开目录失败：{e}")))
    }
}
