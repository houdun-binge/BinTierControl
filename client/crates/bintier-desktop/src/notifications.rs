//! 故障系统通知。
//!
//! 只在主窗不可见（或最小化）时发：窗口就在眼前时，界面上的故障人话卡
//! 已经足够，再弹一条系统通知只会打扰。
//!
//! 去重键是「实例 id + 错误码」并带冷却时间。采集线程会反复产生同一条
//! 故障事件（例如控制面失联每秒一次），没有冷却就会变成通知轰炸。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bin_ipc::AppEvent;
use bin_state::FaultCode;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

/// 同一实例的同一故障，多久之内不再重复提醒。
const COOLDOWN: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub struct Notifier {
    /// key = `{instance_id}:{error_code}`，value = 上次通知时间。
    recent: Mutex<HashMap<String, Instant>>,
}

impl Notifier {
    /// 观察一批事件；只挑「实例带故障码」和「后台采样失败」两类。
    pub fn observe(&self, app: &AppHandle, events: &[AppEvent]) {
        for event in events {
            match event {
                AppEvent::Instance { view } => {
                    if let Some(fault) = view.status.fault {
                        self.notify(app, &view.id, Some(&view.name), fault);
                    }
                }
                AppEvent::Fault { id, error } => {
                    if let Some(fault) = fault_from_code(&error.code) {
                        self.notify(app, id, None, fault);
                    }
                }
                _ => {}
            }
        }
    }

    fn notify(&self, app: &AppHandle, id: &str, name: Option<&str>, fault: FaultCode) {
        // 窗口可见时不发系统通知；用户眼前已经有界面提示。
        if window_in_front(app) {
            return;
        }

        let key = format!("{id}:{}", fault.code());
        let now = Instant::now();
        {
            let mut recent = match self.recent.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if recent
                .get(&key)
                .is_some_and(|last| now.duration_since(*last) < COOLDOWN)
            {
                return;
            }
            recent.insert(key, now);
            // 顺手清掉过期键，别让删掉的实例永远占着内存。
            recent.retain(|_, last| now.duration_since(*last) < COOLDOWN);
        }

        let (title, body) = notification_text(name, fault);
        if let Err(e) = app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
        {
            // 用户关掉系统通知、或平台拒绝时，静默失败：界面里的故障卡仍在。
            eprintln!("系统通知发送失败：{e}");
        }
    }
}

/// 主窗是否真的在用户眼前。最小化也算「不在眼前」。
fn window_in_front(app: &AppHandle) -> bool {
    let Some(win) = app.get_webview_window("main") else {
        return false;
    };
    let visible = win.is_visible().unwrap_or(false);
    let minimized = win.is_minimized().unwrap_or(false);
    visible && !minimized
}

/// 通知标题与正文。正文只用人话，不带日志、路径或原始错误文本。
fn notification_text(name: Option<&str>, fault: FaultCode) -> (String, String) {
    let title = match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("「{n}」需要处理"),
        None => "BinTierControl 有实例需要处理".to_string(),
    };
    let body = format!(
        "{}。{}。点开 BinTierControl 可查看详情。",
        fault.message(),
        fault.hint()
    );
    (title, body)
}

/// `IpcError` 里带的是稳定错误码字符串，这里转回枚举以复用统一文案。
fn fault_from_code(code: &str) -> Option<FaultCode> {
    Some(match code {
        "E1001" => FaultCode::KernelMissing,
        "E1002" => FaultCode::KernelNotExecutable,
        "E1003" => FaultCode::KernelProbeFailed,
        "E1004" => FaultCode::KernelChecksumMismatch,
        "E1005" => FaultCode::KernelUnsupported,
        "E1006" => FaultCode::KernelDownloadFailed,
        "E2001" => FaultCode::LaunchFailed,
        "E2002" => FaultCode::PortConflict,
        "E2003" => FaultCode::CrashLoop,
        "E2004" => FaultCode::SubnetConflict,
        "E3001" => FaultCode::ConfigInvalid,
        "E3002" => FaultCode::SecretUnavailable,
        "E4001" => FaultCode::RpcUnreachable,
        "E5001" => FaultCode::PermissionRequired,
        "E5002" => FaultCode::TunDriverMissing,
        "E5003" => FaultCode::TunNameInUse,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{fault_from_code, notification_text};
    use bin_state::FaultCode;

    #[test]
    fn known_codes_map_back_to_fault_names() {
        assert_eq!(fault_from_code("E2002"), Some(FaultCode::PortConflict));
        assert_eq!(fault_from_code("E5001"), Some(FaultCode::PermissionRequired));
        // 后台错误里的 BAD_INPUT / B1900 不是实例故障，不该弹系统通知。
        assert_eq!(fault_from_code("B1005"), None);
        assert_eq!(fault_from_code("B1900"), None);
    }

    #[test]
    fn notification_speaks_human_not_logs() {
        let (title, body) = notification_text(Some("home-lan"), FaultCode::PortConflict);
        assert_eq!(title, "「home-lan」需要处理");
        assert!(body.contains("端口"), "正文要直接说用户遇到的事：{body}");
        assert!(body.contains("监听端口"), "正文要给出下一步：{body}");
        assert!(!body.contains("E2002"), "错误码只留给界面折叠区：{body}");
    }

    #[test]
    fn unnamed_fault_still_has_a_readable_title() {
        let (title, _) = notification_text(None, FaultCode::RpcUnreachable);
        assert_eq!(title, "BinTierControl 有实例需要处理");
    }
}
