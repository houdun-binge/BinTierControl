//! 权限检测。
//!
//! 对应错误码 `E5001`：需要管理员权限。UI 据此显示提权按钮，而不是让用户
//! 看着「启动失败」发呆。

use crate::error::{PlatformError, Result};

/// 当前进程是否已提权。
pub fn is_elevated() -> bool {
    imp::is_elevated()
}

/// 需要提权的操作在此前置校验。
pub fn require_elevated() -> Result<()> {
    if is_elevated() {
        Ok(())
    } else {
        Err(PlatformError::PermissionRequired)
    }
}

/// 以管理员身份拉起当前可执行文件（UAC）。
///
/// 桌面端在进入房间时用它启动受限提权助手来托管 TUN 内核；也保留给旧版
/// 整进程提权入口使用，后者不再作为中心组网的前置流程。
pub fn relaunch_elevated() -> Result<()> {
    imp::relaunch_elevated(&[])
}

/// 同上，但给新进程带上额外命令行参数。
///
/// 桌面端用它传「等旧进程退出」的标记：单实例锁上线后，提权重启必须让
/// 新进程知道它是来接班的，而不是用户手滑二次双击。
pub fn relaunch_elevated_with_args(extra_args: &[&str]) -> Result<()> {
    imp::relaunch_elevated(extra_args)
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    #[repr(C)]
    struct TokenElevation {
        token_is_elevated: u32,
    }

    #[allow(non_snake_case)]
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn CloseHandle(handle: isize) -> i32;
    }

    #[allow(non_snake_case)]
    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: isize, desired_access: u32, token: *mut isize) -> i32;
        fn GetTokenInformation(
            token: isize,
            class: u32,
            info: *mut c_void,
            info_len: u32,
            return_len: *mut u32,
        ) -> i32;
    }

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION_CLASS: u32 = 20; // TokenElevation

    pub fn is_elevated() -> bool {
        unsafe {
            let mut token: isize = 0;
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }

            let mut info = TokenElevation {
                token_is_elevated: 0,
            };
            let mut returned: u32 = 0;
            let size = std::mem::size_of::<TokenElevation>() as u32;

            let ok = GetTokenInformation(
                token,
                TOKEN_ELEVATION_CLASS,
                &mut info as *mut TokenElevation as *mut c_void,
                size,
                &mut returned,
            );

            CloseHandle(token);

            ok != 0 && info.token_is_elevated != 0
        }
    }

    #[allow(non_snake_case)]
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            verb: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }

    const SW_SHOWNORMAL: i32 = 1;

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        s.encode_wide().chain(Some(0)).collect()
    }

    pub fn relaunch_elevated(extra_args: &[&str]) -> crate::error::Result<()> {
        use crate::error::PlatformError;
        let exe = std::env::current_exe()
            .map_err(|e| PlatformError::JobObject(format!("current_exe: {e}")))?;
        let dir = exe.parent().map(|p| p.to_path_buf());
        let verb = wide(std::ffi::OsStr::new("runas"));
        let file = wide(exe.as_os_str());
        let params = wide(std::ffi::OsStr::new(&extra_args.join(" ")));
        let dir_w = dir.as_deref().map(|p| wide(p.as_os_str()));

        let rc = unsafe {
            ShellExecuteW(
                0,
                verb.as_ptr(),
                file.as_ptr(),
                params.as_ptr(),
                dir_w
                    .as_ref()
                    .map(|d| d.as_ptr())
                    .unwrap_or(std::ptr::null()),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW 返回值 > 32 表示成功；32=SE_ERR_ACCESSDENIED 等。
        if rc <= 32 {
            if rc == 5 {
                return Err(PlatformError::ElevationCancelled);
            }
            return Err(PlatformError::JobObject(format!(
                "ShellExecuteW runas failed rc={rc}"
            )));
        }
        Ok(())
    }
}

#[cfg(unix)]
mod imp {
    pub fn is_elevated() -> bool {
        // Linux: 直接读 /proc 的 real uid；其它 unix 保守返回 false。
        #[cfg(target_os = "linux")]
        {
            if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
                for line in status.lines() {
                    if let Some(rest) = line.strip_prefix("Uid:") {
                        let first = rest.split_whitespace().next().unwrap_or("");
                        return first == "0";
                    }
                }
            }
            false
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub fn relaunch_elevated(_extra_args: &[&str]) -> crate::error::Result<()> {
        Err(crate::error::PlatformError::NotSupported(
            "relaunch_elevated",
        ))
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    pub fn is_elevated() -> bool {
        false
    }

    pub fn relaunch_elevated(_extra_args: &[&str]) -> crate::error::Result<()> {
        Err(crate::error::PlatformError::NotSupported(
            "relaunch_elevated",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_does_not_panic() {
        let _ = is_elevated();
    }

    #[test]
    fn require_matches_detection() {
        assert_eq!(require_elevated().is_ok(), is_elevated());
    }
}
