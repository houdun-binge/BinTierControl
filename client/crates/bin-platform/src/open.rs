//! 用系统自带客户端打开服务地址。
//!
//! 只负责「拉起进程」，不校验输入 —— 主机名/用户名在 `bin-config` 的
//! 服务档案校验里已经限制成字母数字与 `.-_`，拼不出命令注入。
//! 所有参数都作为独立 argv 传递，不经过 shell 字符串拼接。
//!
//! 入参刻意用原始类型（`kind: &str`）而不是 `bin_config::ServiceProfile`：
//! 平台层不反向依赖配置层，CLI / 桌面壳都能调用。

use std::process::Command;

use crate::error::{PlatformError, Result};

fn address(host: &str, port: u16) -> String {
    if port == 0 {
        host.to_string()
    } else {
        format!("{host}:{port}")
    }
}

/// 按服务类型拉起对应客户端，返回一句给人看的结果说明。
pub fn open_service(kind: &str, host: &str, port: u16, username: &str) -> Result<String> {
    #[cfg(not(windows))]
    {
        let _ = (kind, host, port, username);
        return Err(PlatformError::NotSupported("open_service"));
    }

    #[cfg(windows)]
    match kind {
        "http" | "https" => {
            let url = format!("{kind}://{}", address(host, port));
            let mut cmd = Command::new("rundll32.exe");
            cmd.arg("url.dll,FileProtocolHandler").arg(&url);
            spawn(cmd, format!("已在浏览器打开 {url}"))
        }
        "rdp" => {
            let target = address(host, port);
            let mut cmd = Command::new("mstsc.exe");
            cmd.arg(format!("/v:{target}"));
            spawn(cmd, format!("已打开远程桌面 {target}"))
        }
        "ssh" => {
            let target = if username.is_empty() {
                host.to_string()
            } else {
                format!("{username}@{host}")
            };
            // Windows Terminal 不一定装了（Win10 可能没有），失败就退回控制台。
            let mut wt = Command::new("wt.exe");
            wt.arg("ssh").arg("-p").arg(port.to_string()).arg(&target);
            if wt.spawn().is_ok() {
                return Ok(format!("已在新终端连接 ssh {target}"));
            }
            let mut cmd = Command::new("cmd.exe");
            cmd.args(["/C", "start", "", "ssh", "-p"])
                .arg(port.to_string())
                .arg(&target);
            spawn(cmd, format!("已打开 ssh {target}"))
        }
        "smb" => {
            let mut cmd = Command::new("explorer.exe");
            cmd.arg(format!("\\\\{host}"));
            spawn(cmd, format!("已在资源管理器打开 \\\\{host}"))
        }
        other => Err(PlatformError::Open(format!(
            "不认识的打开方式：{other}（自定义服务请用「复制地址」）"
        ))),
    }
}

#[cfg(windows)]
fn spawn(mut cmd: Command, ok_message: String) -> Result<String> {
    match cmd.spawn() {
        Ok(_) => Ok(ok_message),
        Err(e) => Err(PlatformError::Open(format!(
            "{ok_message} 失败：{e}（对应的系统客户端可能没有安装）"
        ))),
    }
}

/// 复制到剪贴板的文本（界面上「复制地址」用）。
pub fn service_clipboard_text(kind: &str, host: &str, port: u16, username: &str) -> String {
    match kind {
        "http" => format!("http://{}", address(host, port)),
        "https" => format!("https://{}", address(host, port)),
        "smb" => format!("\\\\{host}"),
        "ssh" => {
            let target = if username.is_empty() {
                host.to_string()
            } else {
                format!("{username}@{host}")
            };
            format!("ssh -p {port} {target}")
        }
        _ => address(host, port),
    }
}

/// 用默认浏览器打开一个固定 URL（发布页等）。
pub fn open_url(url: &str) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = url;
        return Err(PlatformError::NotSupported("open_url"));
    }

    #[cfg(windows)]
    {
        Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
            .map(|_| ())
            .map_err(|e| PlatformError::Open(format!("打开链接失败：{e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_text_matches_kind() {
        assert_eq!(
            service_clipboard_text("http", "10.0.0.2", 8080, ""),
            "http://10.0.0.2:8080"
        );
        assert_eq!(
            service_clipboard_text("ssh", "10.0.0.3", 2222, "ops"),
            "ssh -p 2222 ops@10.0.0.3"
        );
        assert_eq!(service_clipboard_text("smb", "nas", 445, ""), "\\\\nas");
        assert_eq!(service_clipboard_text("custom", "nas.local", 0, ""), "nas.local");
    }
}
