//! 开机自启（Windows 注册表 Run 键）。
//!
//! 走 `reg.exe` 而不是自己调 `RegSetValueExW`：这是低频的一次性写操作，
//! 起一个进程的开销可以忽略，换来的是不用再拉一组 win32 绑定。
//!
//! 只写 `HKCU`：不需要管理员权限，也不会影响这台机器上的其它用户。

use crate::error::Result;

/// 注册表值名。改名会让旧版本写下的自启项变成孤儿，别动。
pub const AUTOSTART_VALUE: &str = "BinTier";

/// 打开 / 关闭当前用户的开机自启（幂等）。
///
/// `enabled = true` 时把**当前 exe 的绝对路径**写进 Run 键——用户挪动安装目录后
/// 重新打开一次这个开关即可修正，比在注册表里留一条指向旧路径的死链好查。
pub fn set_auto_start(enabled: bool) -> Result<()> {
    imp::set_auto_start(enabled)
}

#[cfg(windows)]
mod imp {
    use std::process::{Command, Output};

    use super::AUTOSTART_VALUE;
    use crate::error::{PlatformError, Result};

    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

    fn reg(args: &[&str]) -> Result<Output> {
        Command::new("reg")
            .args(args)
            .output()
            .map_err(|e| PlatformError::Autostart(e.to_string()))
    }

    /// reg.exe 失败时 stderr 是本地化文本，只能原样带出去给人看。
    fn failure(out: &Output) -> PlatformError {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        PlatformError::Autostart(if err.is_empty() {
            format!("reg.exe 退出码 {:?}", out.status.code())
        } else {
            err
        })
    }

    pub fn set_auto_start(enabled: bool) -> Result<()> {
        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| PlatformError::Autostart(e.to_string()))?
                .to_string_lossy()
                .to_string();
            let value = format!("\"{exe}\"");
            let out = reg(&[
                "add",
                RUN_KEY,
                "/v",
                AUTOSTART_VALUE,
                "/t",
                "REG_SZ",
                "/d",
                &value,
                "/f",
            ])?;
            if out.status.success() {
                Ok(())
            } else {
                Err(failure(&out))
            }
        } else {
            let out = reg(&["delete", RUN_KEY, "/v", AUTOSTART_VALUE, "/f"])?;
            if out.status.success() {
                return Ok(());
            }
            // 本来就没有这一项时 reg 也返回非零。再查一次，区分「没有什么可删」
            // 和「有但删不掉（权限 / 组策略）」——前者不该报错。
            let probe = reg(&["query", RUN_KEY, "/v", AUTOSTART_VALUE])?;
            if probe.status.success() {
                Err(failure(&out))
            } else {
                Ok(())
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::error::{PlatformError, Result};

    pub fn set_auto_start(_enabled: bool) -> Result<()> {
        Err(PlatformError::NotSupported("autostart"))
    }
}
