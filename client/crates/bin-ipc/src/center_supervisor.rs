//! 中心会话监督线程。
//!
//! 只做一件事：周期性调用 [`Backend::center_supervise`]，让用户进入房间后的
//! 「内核意外退出后自动重连」不依赖某个页面是否打开。策略、退避与故障判定
//! 全在 `bin-instance`；登录/启动阶段没有房间连接意图，监督只做空闲检查。
//!
//! 退出时**不 join**：`center_supervise` 里可能有一次最长 10 秒的中心请求，
//! 用户点退出时不该被它拖住。线程持有 `Arc<Backend>`，停在请求里也不会悬空；
//! 进程退出时由操作系统回收。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::backend::Backend;

/// 默认轮询间隔。
///
/// 2 秒是「断线后尽快恢复」与「空闲时不做无用 I/O」之间的折中：未进入房间时
/// 每拍只读一个小配置文件并检查进程句柄，成本可以忽略。
pub const CENTER_SUPERVISOR_TICK: Duration = Duration::from_secs(2);

/// 中心会话监督器。必须被持有：`Drop` 才是停止信号。
pub struct CenterSupervisor {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl CenterSupervisor {
    /// 以默认节奏启动。
    pub fn start(backend: Arc<Backend>) -> std::io::Result<Self> {
        Self::with_tick(backend, CENTER_SUPERVISOR_TICK)
    }

    pub fn with_tick(backend: Arc<Backend>, tick: Duration) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let stop = Arc::clone(&stop);
            thread::Builder::new()
                .name("bintier-center-supervisor".to_string())
                .spawn(move || {
                    // 先执行一拍，及时观察已进入房间后的内核状态与退避窗口；
                    // 未进入房间时 `center_supervise` 会直接返回 Idle。
                    while !stop.load(Ordering::Relaxed) {
                        let _ = backend.center_supervise();
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        thread::park_timeout(tick);
                        // park 可能因为上一轮的 unpark 令牌立即返回；循环条件兜底。
                    }
                })?
        };
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for CenterSupervisor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            // 刻意不 join：见文件头注释。
            drop(handle);
        }
    }
}
