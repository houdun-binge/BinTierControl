//! 系统托盘与「关闭到托盘」。
//!
//! 关窗 ≠ 退出：EasyTier 内核是独立进程，窗口关掉它们照样在跑。所以点 X 只隐藏
//! 窗口，托盘图标继续常驻；真正的退出放在托盘右键菜单里，要用户明确选一次。
//!
//! 左键直接唤起窗口而不是弹菜单——Windows 上托盘图标的左键就是「打开」，
//! 弹菜单是 macOS 的习惯，照搬过来每次都要多点一次。
//!
//! 菜单里的实例条目是**动态**的：运行中的实例给「停止」，停着的给「启动」，
//! 让用户不开主窗就能启停组网。后台线程每 2 秒重建一次菜单，兜住「在 UI 里
//! 启停、托盘菜单还没刷新」的窗口期；启停动作本身在独立线程里跑，不阻塞
//! 事件循环，失败时把主窗亮出来——错误详情（比如 TUN 提权 E5001）只有 UI 有。

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

use crate::AppState;

const TRAY_ID: &str = "main";
const TIP_IDLE: &str = "BinTierControl · 中心组网";
const TIP_HIDDEN: &str = "BinTierControl · 组网连接在后台保持，右键可退出";
const REFRESH_INTERVAL: Duration = Duration::from_secs(2);
/// 退出清理最多等待多久；到点后直接请求退出，由 Job Object 回收仍未停下的内核。
const QUIT_CLEANUP_WAIT: Duration = Duration::from_millis(1_500);
/// 最终兜底：即使事件循环被异常阻塞，也在此时限后结束进程。
const QUIT_FORCE_AFTER: Duration = Duration::from_secs(4);

/// 点 X 后不是直接藏窗口，而是交给前端弹「最小化 / 退出」询问框，
/// 这个事件就是通知。决定权在前端：选最小化回 `hide_main_window`，
/// 选退出回 `quit_and_stop_all`（都在 commands.rs）。
pub const CLOSE_ASK_EVENT: &str = "bintier://close-ask";

/// 退出流程状态：`0` = 正常运行，`1` = 正在断开清理，`2` = 允许窗口关闭。
///
/// 清理完成前 `is_set()` 仍为 false：若此时用户再点窗口 X，仍走正常询问
/// 而不是提前销毁窗口打断收尾。
#[derive(Default)]
pub struct QuitFlag(AtomicU8);

impl QuitFlag {
    const IDLE: u8 = 0;
    const IN_PROGRESS: u8 = 1;
    const ALLOW_CLOSE: u8 = 2;

    /// 发起退出。只有第一个调用者返回 true；重复请求不会启动第二套清理。
    pub fn begin(&self) -> bool {
        self.0
            .compare_exchange(Self::IDLE, Self::IN_PROGRESS, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub fn set(&self) {
        self.0.store(Self::ALLOW_CLOSE, Ordering::SeqCst);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst) == Self::ALLOW_CLOSE
    }

}

fn tray_id() -> tauri::tray::TrayIconId {
    TRAY_ID.into()
}

/// 托盘实例条目的动作前缀。
const ACT_START: &str = "start";
const ACT_STOP: &str = "stop";

/// 把菜单项 id 拆回 `(动作, 实例 id)`。普通条目（show/quit）返回 None。
fn parse_menu_id(id: &str) -> Option<(&str, &str)> {
    let (action, instance_id) = id.split_once(':')?;
    matches!(action, ACT_START | ACT_STOP).then_some((action, instance_id))
}

/// 一个实例在托盘里的投影。
struct InstanceEntry {
    id: String,
    name: String,
    running: bool,
    /// 有故障码就说明这个实例需要用户处理；运行中也可能有（控制面失联）。
    faulted: bool,
}

/// 当前实例清单，供菜单与提示语共用。
fn instance_entries(app: &AppHandle) -> Vec<InstanceEntry> {
    let Some(state) = app.try_state::<AppState>() else {
        return Vec::new();
    };
    state
        .backend
        .list_instances()
        .unwrap_or_default()
        .into_iter()
        .map(|i| InstanceEntry {
            id: i.id,
            name: i.name,
            running: i.running.is_some(),
            faulted: i.status.fault.is_some(),
        })
        .collect()
}

/// 重建托盘菜单。返回菜单、运行中实例数与需要处理的实例数。
fn build_menu(app: &AppHandle) -> tauri::Result<(Menu<tauri::Wry>, usize, usize)> {
    // 中心化客户端没有本地实例菜单：托盘只负责显示窗口与退出。
    if bin_config::CENTER_ONLY {
        let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "退出 BinTierControl", true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&show, &quit])?;
        return Ok((menu, 0, 0));
    }
    let entries = instance_entries(app);
    let running_count = entries.iter().filter(|e| e.running).count();
    let fault_count = entries.iter().filter(|e| e.faulted).count();

    let show_label = if fault_count > 0 {
        format!("⚠ 查看 {fault_count} 个需要处理的实例")
    } else {
        "显示主窗口".to_string()
    };
    let show = MenuItem::with_id(app, "show", show_label, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出 BinTierControl", true, None::<&str>)?;
    let head_sep = PredefinedMenuItem::separator(app)?;
    let tail_sep = PredefinedMenuItem::separator(app)?;

    let mut items: Vec<Box<dyn IsMenuItem<tauri::Wry>>> = vec![
        Box::new(show),
        Box::new(head_sep),
    ];
    if entries.is_empty() {
        // 占位条目置灰，让用户知道这里应该有东西而不是菜单断了。
        let empty = MenuItem::with_id(app, "no-instance", "（暂无实例）", false, None::<&str>)?;
        items.push(Box::new(empty));
    }
    for e in &entries {
        // 运行中优先给「停止」；没运行但异常时给「重试」，让用户在托盘里
        // 就能把最常见的故障直接再来一次。
        let (action, prefix, verb) = if e.running {
            (ACT_STOP, if e.faulted { "⚠" } else { "⏹" }, "停止")
        } else if e.faulted {
            (ACT_START, "⚠", "重试")
        } else {
            (ACT_START, "▶", "启动")
        };
        let label = format!("{prefix} {verb} · {}", e.name);
        let item = MenuItem::with_id(app, format!("{action}:{}", e.id), label, true, None::<&str>)?;
        items.push(Box::new(item));
    }
    items.push(Box::new(tail_sep));
    items.push(Box::new(quit));

    let refs: Vec<&dyn IsMenuItem<tauri::Wry>> = items.iter().map(|b| &**b).collect();
    let menu = Menu::with_items(app, &refs)?;
    Ok((menu, running_count, fault_count))
}

/// 提示语优先级：需要处理 > 隐藏提示 > 运行中 > 空闲。
///
/// 异常数必须能覆盖窗口隐藏时的 TIP_HIDDEN：用户把窗口收进托盘后，
/// tooltip 是唯一还能提醒「有实例坏了」的入口。
fn tooltip_text(visible: bool, running: usize, faults: usize) -> String {
    if faults > 0 {
        return if visible {
            format!("BinTierControl · {faults} 个实例需要处理")
        } else {
            format!("BinTierControl · {faults} 个实例需要处理，右键查看")
        };
    }
    if !visible {
        return TIP_HIDDEN.to_string();
    }
    if running > 0 {
        format!("BinTierControl · {running} 个实例运行中")
    } else {
        TIP_IDLE.to_string()
    }
}

/// 重建菜单并更新提示语。
pub fn refresh(app: &AppHandle) {
    let (menu, running, faults) = match build_menu(app) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("托盘菜单刷新失败：{e}");
            return;
        }
    };
    if let Some(tray) = app.tray_by_id(&tray_id()) {
        let _ = tray.set_menu(Some(menu));
        let visible = app
            .get_webview_window("main")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        let _ = tray.set_tooltip(Some(tooltip_text(visible, running, faults)));
    }
}

/// 托盘菜单触发的实例启停。动作在后台线程执行：起内核不是瞬时操作，
/// 阻塞菜单回调会把整个事件循环卡住。
fn handle_instance_action(app: &AppHandle, action: &str, instance_id: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let backend = Arc::clone(&state.backend);
    let app = app.clone();
    let action = action.to_string();
    let instance_id = instance_id.to_string();
    std::thread::spawn(move || {
        let result = match action.as_str() {
            ACT_START => backend.start_instance(&instance_id),
            ACT_STOP => backend.stop_instance(&instance_id),
            _ => return,
        };
        if let Err(e) = &result {
            eprintln!("托盘{}实例失败：{e}", if action == ACT_START { "启动" } else { "停止" });
        }
        // 不等下个周期，立刻反映新状态。
        refresh(&app);
        // 启动失败（典型：TUN 未提权 E5001）要把主窗亮出来，
        // 错误详情和提权重启入口都在 UI 里，托盘没有地方展示。
        if action == ACT_START && result.is_err() {
            reveal(&app);
        }
    });
}

/// 建托盘：图标 + 菜单 + 左键唤起 + 周期刷新线程。
pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let (menu, _, _) = build_menu(app)?;

    let mut builder = TrayIconBuilder::with_id(tray_id())
        .tooltip(TIP_IDLE)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| {
            let id = e.id.as_ref();
            match id {
                "show" => reveal(app),
                "quit" => {
                    quit_stopping_all(app);
                }
                _ => {
                    if let Some((action, instance_id)) = parse_menu_id(id) {
                        handle_instance_action(app, action, instance_id);
                    }
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                reveal(tray.app_handle());
            }
        });

    // 图标直接取窗口图标：conf 里的 bundle.icon 已在编译期解码进 context，
    // 不需要额外的 image-png / image-ico feature（那会拖进 image crate）。
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    } else {
        eprintln!("托盘：没有可用的窗口图标，托盘位置会显示为空白");
    }

    builder.build(app)?;
    // 启动时可能已经有异常实例：先刷一次，别让 tooltip 停在空闲文案。
    refresh(app);

    // 中心化客户端菜单是静态的，不需要 2 秒重建线程。
    if bin_config::CENTER_ONLY {
        return Ok(());
    }

    // 周期刷新：UI 里启停实例后托盘菜单最多滞后 2 秒。进程退出时线程随进程消亡。
    let handle = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(REFRESH_INTERVAL);
        refresh(&handle);
    });
    Ok(())
}

/// 把主窗口亮出来（可能已隐藏，也可能只是最小化）。
pub fn reveal(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    refresh(app);
}

/// 只把主窗藏起来、更新托盘提示，不动实例。关窗询问框选「最小化」走这里。
pub fn hide_to_tray(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    refresh(app);
}

/// 等清理线程最多 `wait`；返回 false 表示超时。清理线程可以继续在后台收尾，
/// 但退出流程不能再被它无限拖住。
fn run_cleanup_with_deadline<F>(work: F, wait: Duration) -> bool
where
    F: FnOnce() + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        work();
        let _ = tx.send(());
    });
    rx.recv_timeout(wait).is_ok()
}

/// 优雅退出：后台尽力停实例/断开中心组网，但有严格时限和最终兜底。
///
/// 正常路径会先优雅停止内核；若后台线程正卡在超时网络请求、拿不到状态锁，
/// 到 `QUIT_CLEANUP_WAIT` 后直接请求退出，由 Windows Job Object
/// （KILL_ON_JOB_CLOSE）回收子进程；若事件循环本身被阻塞，`QUIT_FORCE_AFTER`
/// 后由独立 watchdog 结束进程。退出请求是幂等的，重复点击不会叠加清理线程。
pub fn quit_stopping_all(app: &AppHandle) {
    let Some(flag) = app.try_state::<QuitFlag>() else {
        app.exit(0);
        return;
    };
    if !flag.begin() {
        if flag.is_set() {
            app.exit(0);
        }
        return;
    }
    crate::logging::log("INFO", "开始退出 BinTierControl");
    let backend = app.try_state::<AppState>().map(|s| Arc::clone(&s.backend));
    if let Some(backend) = backend.as_ref() {
        backend.begin_shutdown();
    }

    let watchdog = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(QUIT_FORCE_AFTER);
        crate::logging::log("WARN", "退出清理超时，强制结束进程（内核交由 Job Object 回收）");
        if let Some(f) = watchdog.try_state::<QuitFlag>() {
            f.set();
        }
        watchdog.exit(0);
        std::thread::sleep(Duration::from_millis(250));
        std::process::exit(0);
    });

    let app = app.clone();
    std::thread::spawn(move || {
        let finished = run_cleanup_with_deadline(
            move || {
                if let Some(backend) = backend {
                    if bin_config::CENTER_ONLY {
                        // 退出前主动断开中心组网：停内核、删 TUN，避免分离式内核残留。
                        if let Err(e) = backend.center_disconnect_for_exit() {
                            eprintln!("退出前断开中心组网失败：{e}（Job Object 会兜底回收）");
                        }
                    } else {
                        // 先记快照再停实例：顺序反过来就永远是空的，下次启动没得恢复。
                        // 快照失败不影响退出——顶多这次不恢复。
                        if let Err(e) = backend.save_last_running() {
                            eprintln!("退出前保存运行快照失败：{e}");
                        }
                        match backend.list_instances() {
                            Ok(instances) => {
                                for inst in instances {
                                    if inst.running.is_some() {
                                        if let Err(e) = backend.stop_instance(&inst.id) {
                                            eprintln!("退出前停止实例 {} 失败：{e}", inst.name);
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                eprintln!("退出前列举实例失败：{e}（内核交给 Job Object 兜底）")
                            }
                        }
                    }
                }
            },
            QUIT_CLEANUP_WAIT,
        );
        if !finished {
            crate::logging::log(
                "WARN",
                "退出清理超过等待上限，直接退出并交由 Job Object 回收内核",
            );
        }
        if let Some(f) = app.try_state::<QuitFlag>() {
            f.set();
        }
        app.exit(0);
    });
}

/// 拦截关闭：交给前端询问「最小化到托盘还是退出」。
///
/// 事件发出去就不管了：选了什么由前端回对应的命令。极端情况下前端没起来
/// （刚双击图标立刻点 X），事件没人接、窗口保持打开——再点一次 X 即可，
/// 比起在 Rust 里造一套 UI 或盲藏窗口（用户以为退出了其实没有）都更可控。
pub fn hook_close(app: &AppHandle) {
    if app.get_webview_window("main").is_none() {
        eprintln!("托盘：找不到 main 窗口，关闭到托盘不生效");
        return;
    }
    let handle = app.clone();
    let Some(win) = app.get_webview_window("main") else {
        eprintln!("托盘：找不到 main 窗口，关闭到托盘不生效");
        return;
    };
    win.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            let quitting = handle
                .try_state::<QuitFlag>()
                .map(|f| f.is_set())
                .unwrap_or(false);
            // 托盘点了「退出」或退出命令已置标志：放行，让窗口正常销毁。
            if quitting {
                return;
            }
            api.prevent_close();
            let _ = handle.emit(CLOSE_ASK_EVENT, ());
            // eval 直达兜底：不走 ACL 也不受 CSP 管（WebView2 ExecuteScript）。
            // 若 listen 通道因权限或时机丢失，前端弹窗仍能被叫起来。
            if let Some(w) = handle.get_webview_window("main") {
                let _ = w.eval("window.__bintierOnCloseAsk && window.__bintierOnCloseAsk();");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        parse_menu_id, run_cleanup_with_deadline, tooltip_text, QuitFlag, ACT_START, ACT_STOP,
        TIP_HIDDEN, TIP_IDLE,
    };

    /// 默认值必须是「不退出」。
    ///
    /// 写反了的后果很隐蔽：编译、启动、点 X 都正常，只是进程直接没了，
    /// 用户以为程序崩了。这条测试就守这一个默认值。
    #[test]
    fn quit_flag_defaults_to_false() {
        let f = QuitFlag::default();
        assert!(!f.is_set(), "默认必须是 false，否则点 X 会直接杀掉进程");
        assert!(f.begin(), "第一次退出请求应发起清理");
        assert!(!f.is_set(), "清理完成前仍应拦截窗口提前关闭");
        assert!(!f.begin(), "重复退出请求不得叠加第二套清理");
        f.set();
        assert!(f.is_set());
    }

    #[test]
    fn overdue_cleanup_no_longer_blocks_exit() {
        let started = std::time::Instant::now();
        let finished = run_cleanup_with_deadline(
            || std::thread::sleep(std::time::Duration::from_millis(250)),
            std::time::Duration::from_millis(25),
        );
        assert!(!finished, "超时的清理必须被判定为未完成");
        assert!(
            started.elapsed() < std::time::Duration::from_millis(180),
            "退出请求不能被卡住的清理无限拖住"
        );

        let finished_quickly = run_cleanup_with_deadline(
            || {},
            std::time::Duration::from_millis(500),
        );
        assert!(finished_quickly, "正常清理应在时限内完成");
    }

    #[test]
    fn menu_id_parses_into_action_and_instance() {
        let id = format!("{ACT_START}:0197abcd-1234-5678-9abc-def012345678");
        let (action, instance) = parse_menu_id(&id).expect("实例菜单项必须能解析");
        assert_eq!(action, ACT_START);
        assert_eq!(instance, "0197abcd-1234-5678-9abc-def012345678");

        let id = format!("{ACT_STOP}:xyz");
        let (action, instance) = parse_menu_id(&id).expect("实例菜单项必须能解析");
        assert_eq!(action, ACT_STOP);
        assert_eq!(instance, "xyz");
    }

    /// show / quit 这类普通条目绝不能被当成实例动作，
    /// 否则点「退出」会去启动一个叫 "quit" 的实例。
    #[test]
    fn plain_menu_ids_are_not_instance_actions() {
        assert!(parse_menu_id("show").is_none());
        assert!(parse_menu_id("quit").is_none());
        assert!(parse_menu_id("no-instance").is_none());
        // 未知动作前缀同样拒绝，防止未来加条目时误触发启停。
        assert!(parse_menu_id("remove:some-id").is_none());
        assert!(parse_menu_id(":").is_none());
    }

    /// 异常数必须压过「运行中」和「已隐藏」两种提示：
    /// 窗口收进托盘后，tooltip 是唯一还能提醒用户处理故障的入口。
    #[test]
    fn fault_count_wins_in_tooltip() {
        assert_eq!(
            tooltip_text(true, 3, 1),
            "BinTierControl · 1 个实例需要处理",
            "可见时也要先说异常，而不是 3 个运行中"
        );
        assert_eq!(
            tooltip_text(false, 0, 2),
            "BinTierControl · 2 个实例需要处理，右键查看",
            "隐藏时的固定提示必须让位给异常数"
        );
    }

    #[test]
    fn tooltip_falls_back_to_hidden_or_running() {
        assert_eq!(tooltip_text(false, 2, 0), TIP_HIDDEN);
        assert_eq!(tooltip_text(true, 2, 0), "BinTierControl · 2 个实例运行中");
        assert_eq!(tooltip_text(true, 0, 0), TIP_IDLE);
    }
}
