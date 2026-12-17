//! 桌面端的采集接入层。
//!
//! 这里**不再有采样循环**：节奏、200ms 合并窗口、停止语义都在 `bin_ipc::Collector`
//! 里，由单测覆盖。本文件只剩一件事——把一批事件交给 Tauri 的事件通道。
//!
//! 之前在这里 sleep + poll 的写法被删掉了：同一段采集逻辑存在两份
//! （桌面端有一份、CLI 侧没有），改一处忘一处。

use std::sync::Arc;

use bin_ipc::{AppEvent, Backend, Collector, FnSink, EVENT_CHANNEL};
use tauri::{AppHandle, Emitter, Manager};

use crate::notifications::Notifier;

/// 启动采集。返回值必须被持有：`Collector` 的 `Drop` 会停线程并冲掉最后一批事件。
pub fn spawn(app: AppHandle, backend: Arc<Backend>) -> std::io::Result<Collector> {
    let sink = FnSink(move |events: Vec<AppEvent>| {
        // 通知先于 emit：窗口隐藏时 emit 仍会成功（前端只是看不见），
        // 不能把「窗口不可见」误判成「用户已经知道」。
        if let Some(notifier) = app.try_state::<Notifier>() {
            notifier.observe(&app, &events);
        }
        for event in events {
            // 窗口已销毁时 emit 会失败：这一批直接丢掉即可，采集线程不因此退出
            // （用户可能只是关了窗口又开，子进程由 Job Object 兜底回收）。
            let _ = app.emit(EVENT_CHANNEL, &event);
        }
    });

    Collector::start(backend, sink)
}
