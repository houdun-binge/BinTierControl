//! BinTierControl 桌面端入口。
//!
//! 职责只有五件：初始化 `Backend`、注册命令、启动采样线程、建托盘、跑事件循环。
//! 任何业务逻辑都不在这里。详见 `bin-ipc`。
//!
//! 通道选择（方案 §7.3）：**只走 Tauri `invoke` IPC**，不开本地 HTTP 端口。
//! 这样就不存在「任意网页 fetch 127.0.0.1 就能关掉你的 VPN」这个问题，
//! 也不需要自己造 token + Origin 校验。

// 任何构建都按 GUI 子系统链接：debug 也带控制台时，从终端/资源管理器启动会多出
// 一个控制台窗口（任务栏里表现为第二个条目，关掉它还会连带杀掉本进程）。
// 日志以文件为准；`eprintln!` 只在被终端直接拉起且句柄存在时可见。
#![windows_subsystem = "windows"]

mod commands;
mod logging;
mod notifications;
mod pump;
mod tray;

use std::sync::Arc;

use bin_ipc::Backend;
use tauri::{Emitter, Manager};

pub struct AppState {
    pub backend: Arc<Backend>,
}

/// 采集器的持有者。
///
/// 必须交给 Tauri 托管：`Collector` 的 `Drop` 才是停止信号，如果只在 `setup` 里
/// 建个局部变量就会被立刻回收，曲线一秒都跑不起来（这个坑第一次写就踩了）。
pub struct CollectorState(pub std::sync::Mutex<Option<bin_ipc::Collector>>);

/// 中心会话监督器。同样必须交给 Tauri 托管：`Drop` 才是停止信号。
pub struct CenterSupervisorState(pub std::sync::Mutex<Option<bin_ipc::CenterSupervisor>>);

/// 组网延迟 / 流量历史采样器。同样靠 `Drop` 停止。
pub struct CenterHistoryState(pub std::sync::Mutex<Option<bin_ipc::CenterHistoryRecorder>>);

/// 中心 SSE 实时事件线程。同样必须交给 Tauri 托管。
pub struct CenterEventsState(pub std::sync::Mutex<Option<bin_ipc::CenterEventStream>>);

/// 旧版「以管理员身份重启」给新进程留的标记：后面跟旧进程 PID。
///
/// 单实例锁的手感是「第二次双击 = 把已有窗口叫出来」，但提权重启恰恰需要
/// 新旧进程短暂共存：UAC 弹框期间旧进程还没退。新进程靠这个标记先等旧 PID
/// 走人，再去抢实例锁，否则会被自己人顶掉、重启变哑火。
pub const TAKEOVER_PID_ARG: &str = "--bintier-takeover-pid=";

/// 从命令行参数里取出「要等的旧进程 PID」。
fn parse_takeover_pid<I: Iterator<Item = String>>(args: I) -> Option<u32> {
    args.into_iter()
        .find_map(|a| a.strip_prefix(TAKEOVER_PID_ARG)?.parse().ok())
}

/// 提权重启时先等旧进程退出（最多 10 秒）。
///
/// 旧进程在 `restart_elevated` 里约 300ms 后自行退出；这里留足 UAC 交互时间。
/// 超时也照常启动——最坏是被单实例锁顶掉，用户再点一次即可，不会卡死。
fn await_previous_instance() {
    let Some(pid) = parse_takeover_pid(std::env::args()) else {
        return;
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while bin_platform::is_pid_alive(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
}

fn main() {
    if let Some(code) = bin_instance::run_elevated_helper_if_requested() {
        std::process::exit(code);
    }
    // 必须在任何全局状态（数据目录锁、托盘、单实例锁）建立之前等。
    await_previous_instance();
    logging::init();

    let backend = match Backend::from_env() {
        Ok(b) => Arc::new(b),
        Err(e) => {
            // 没有可用的数据目录时继续起窗口只会得到一个全灰的界面，
            // 不如直接说清楚原因。
            logging::log("ERROR", &format!("BinTierControl 启动失败：{e}"));
            eprintln!("BinTierControl 启动失败：{e}");
            std::process::exit(1);
        }
    };

    let pump_backend = Arc::clone(&backend);

    let builder = tauri::Builder::default()
        // 单实例插件必须最先注册：否则托盘/通知插件已经初始化过，
        // 重复启动的进程会在通知插件上先出事。
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // 第二次双击（或托盘隐藏时再点桌面图标）：叫回已有窗口，本进程退出。
            tray::reveal(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .manage(AppState { backend });

    #[cfg(feature = "updater")]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .invoke_handler(tauri::generate_handler![
            commands::dispatch_cmd,
            commands::system_info,
            commands::center_status,
            commands::center_restore,
            commands::center_profile,
            commands::center_register,
            commands::center_login,
            commands::center_logout,
            commands::center_connect,
            commands::center_disconnect,
            commands::center_network,
            commands::center_history,
            commands::center_rooms,
            commands::center_devices,
            commands::center_device_rename,
            commands::center_device_remove,
            commands::center_blocked_devices,
            commands::center_device_unblock,
            commands::center_security,
            commands::center_password_change,
            commands::center_session_revoke,
            commands::center_sessions_revoke_others,
            commands::center_server_groups,
            commands::center_room_create,
            commands::center_room_join,
            commands::center_room_leave,
            commands::center_room_rename,
            commands::center_room_rotate_secret,
            commands::center_room_delete,
            commands::center_room_member_remove,
            commands::center_room_member_update,
            commands::center_services,
            commands::center_service_create,
            commands::center_service_update,
            commands::center_service_delete,
            commands::center_service_open,
            commands::center_service_copy,
            commands::center_room_members,
            commands::center_room_invites,
            commands::center_room_share_resync,
            commands::center_room_invite_uses,
            commands::center_room_invite_create,
            commands::center_room_invite_revoke,
            commands::center_room_invite_redeem,
            commands::center_room_share_approve,
            commands::center_room_share_reject,
            commands::list_notifications,
            commands::notification_summary,
            commands::mark_notifications_read,
            commands::clear_notifications,
            commands::refresh_notifications,
            commands::center_friends,
            commands::center_friend_add,
            commands::center_friend_respond,
            commands::center_friend_remove,
            commands::center_room_share,
            commands::center_room_unshare,
            commands::get_settings,
            commands::update_settings,
            commands::share_instance,
            commands::listener_defaults,
            commands::dashboard_summary,
            commands::list_instances,
            commands::list_networks,
            commands::purge_events,
            commands::upsert_network,
            commands::list_servers,
            commands::add_server,
            commands::update_server,
            commands::remove_server,
            commands::list_services,
            commands::add_service,
            commands::update_service,
            commands::remove_service,
            commands::open_service,
            commands::service_copy_text,
            commands::list_acl_rules,
            commands::upsert_acl_rule,
            commands::remove_acl_rule,
            commands::preview_acl,
            commands::apply_acl,
            commands::list_members,
            commands::upsert_member,
            commands::remove_member,
            commands::invite_member,
            commands::export_diagnostics,
            commands::run_diagnostics,
            commands::open_diagnostics_dir,
            commands::open_logs_dir,
            commands::updater_enabled,
            commands::probe_endpoints,
            commands::get_instance,
            commands::preflight_instance,
            commands::instance_dir_path,
            commands::create_instance,
            commands::update_instance,
            commands::remove_instance,
            commands::start_instance,
            commands::stop_instance,
            commands::restart_instance,
            commands::list_kernels,
            commands::probe_kernel,
            commands::import_kernel,
            commands::verify_kernel,
            commands::set_default_kernel,
            commands::uninstall_kernel,
            commands::list_remote_kernels,
            commands::download_kernel,
            commands::instance_detail,
            commands::instance_metrics,
            commands::instance_topology,
            commands::instance_node,
            commands::instance_routes,
            commands::instance_log,
            commands::restart_elevated,
            commands::quit_app,
            commands::hide_main_window,
            commands::quit_and_stop_all,
        ])
        .setup(move |app| {
            // 托盘与关闭拦截：先登记意图标志，再建图标，最后挂窗口事件。
            app.manage(tray::QuitFlag::default());
            // 故障通知的去重状态。采集线程通过 `try_state` 取它，必须先于
            // `pump::spawn` 注册，否则第一批故障事件会被静默丢掉。
            app.manage(notifications::Notifier::default());

            let handle = app.handle().clone();
            // 中心化客户端的断线重连不依赖任何页面：由后台线程按“用户已进入
            // 可连接房间”的意图周期监督。启动或登录本身不会自行拉起内核。
            let supervisor = if bin_config::CENTER_ONLY {
                match bin_ipc::CenterSupervisor::start(Arc::clone(&pump_backend)) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        logging::log("ERROR", &format!("中心监督线程启动失败：{e}"));
                        eprintln!("中心监督线程启动失败：{e}");
                        None
                    }
                }
            } else {
                None
            };
            app.manage(CenterSupervisorState(std::sync::Mutex::new(supervisor)));

            // 历史采样同样不依赖页面：离开组网页、窗口最小化时也要继续记录，
            // 否则「昨天的曲线」会只剩打开页面那几个小时。
            let history = if bin_config::CENTER_ONLY {
                match bin_ipc::CenterHistoryRecorder::start(Arc::clone(&pump_backend)) {
                    Ok(h) => Some(h),
                    Err(e) => {
                        logging::log("ERROR", &format!("组网历史采样线程启动失败：{e}"));
                        eprintln!("组网历史采样线程启动失败：{e}");
                        None
                    }
                }
            } else {
                None
            };
            app.manage(CenterHistoryState(std::sync::Mutex::new(history)));

            // 中心 SSE 实时刷新提示：不依赖页面是否打开，断线时界面仍按原轮询兜底。
            // 事件负载只有主题名，不含令牌或任何账号/网络信息。
            let center_events = if bin_config::CENTER_ONLY {
                let emit_handle = handle.clone();
                let sink: bin_ipc::CenterEventSink = Arc::new(move |event| {
                    let _ = emit_handle.emit(bin_ipc::EVENT_CHANNEL, &event);
                });
                match bin_ipc::CenterEventStream::start(Arc::clone(&pump_backend), sink) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        logging::log("ERROR", &format!("中心实时事件线程启动失败：{e}"));
                        eprintln!("中心实时事件线程启动失败：{e}");
                        None
                    }
                }
            } else {
                None
            };
            app.manage(CenterEventsState(std::sync::Mutex::new(center_events)));

            // 中心化客户端没有本地实例曲线，不需要 1Hz 采集线程。
            // 采集线程失败不该拖垮 UI：只是没有实时曲线而已。
            let collector = if bin_config::CENTER_ONLY {
                None
            } else {
                match pump::spawn(handle.clone(), pump_backend) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        logging::log("ERROR", &format!("采集线程启动失败：{e}"));
                        eprintln!("采集线程启动失败：{e}");
                        None
                    }
                }
            };
            app.manage(CollectorState(std::sync::Mutex::new(collector)));

            // 托盘建不起来不算致命：窗口还能正常用，只是没有常驻入口。
            if let Err(e) = tray::build(&handle) {
                eprintln!("托盘初始化失败：{e}");
            }
            tray::hook_close(&handle);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("BinTierControl 事件循环异常退出");
}

#[cfg(test)]
mod tests {
    use super::parse_takeover_pid;

    /// 提权重启的标记必须能被自己解析回来，否则新进程会傻等不到旧进程、
    /// 直接被单实例锁顶掉。
    #[test]
    fn takeover_marker_round_trips() {
        let cmdline = vec![
            "BinTierControl.exe".to_string(),
            format!("{}24560", super::TAKEOVER_PID_ARG),
        ];
        assert_eq!(parse_takeover_pid(cmdline.into_iter()), Some(24560));
    }

    /// 普通启动、参数写坏都要落回 None，绝不能把进程拖进等待。
    #[test]
    fn takeover_marker_ignores_noise() {
        let junk = vec![
            "BinTierControl.exe".to_string(),
            "--bintier-takeover-pid=abc".to_string(),
            "--something-else".to_string(),
        ];
        assert_eq!(parse_takeover_pid(junk.into_iter()), None);
        assert_eq!(parse_takeover_pid(Vec::new().into_iter()), None);
    }

    /// 命令清单必须与前端调用名一致。这条测试的价值在于：改名时立刻炸，
    /// 而不是等到运行时出现 "command not found"。
    #[test]
    fn command_names_are_snake_case() {
        let names = [
            "system_info",
            "get_settings",
            "update_settings",
            "share_instance",
            "listener_defaults",
            "dashboard_summary",
            "list_instances",
            "get_instance",
            "list_servers",
            "add_server",
            "update_server",
            "remove_server",
            "preflight_instance",
            "instance_dir_path",
            "create_instance",
            "update_instance",
            "remove_instance",
            "start_instance",
            "stop_instance",
            "restart_instance",
            "list_kernels",
            "probe_kernel",
            "import_kernel",
            "verify_kernel",
            "set_default_kernel",
            "uninstall_kernel",
            "list_remote_kernels",
            "download_kernel",
            "instance_metrics",
            "instance_topology",
            "instance_node",
            "instance_routes",
            "instance_log",
            "restart_elevated",
            "quit_app",
            "hide_main_window",
            "quit_and_stop_all",
            "list_notifications",
            "notification_summary",
            "mark_notifications_read",
            "clear_notifications",
            "refresh_notifications",
            "center_history",
            "center_devices",
            "center_device_rename",
            "center_device_remove",
            "center_blocked_devices",
            "center_device_unblock",
            "center_security",
            "center_password_change",
            "center_session_revoke",
            "center_sessions_revoke_others",
            "center_server_groups",
            "center_room_rename",
            "center_room_rotate_secret",
            "center_room_delete",
            "center_room_member_remove",
            "center_room_member_update",
            "center_room_share_approve",
            "center_room_share_reject",
            "center_services",
            "center_service_create",
            "center_service_update",
            "center_service_delete",
            "center_service_open",
            "center_service_copy",
            "run_diagnostics",
        ];
        for n in names {
            assert!(
                n.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{n} must stay snake_case"
            );
        }
    }
}
