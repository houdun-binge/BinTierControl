//! 应用级滚动日志。
//!
//! 内核日志只记录 EasyTier 子进程；桌面壳自己的启动、托盘、提权、崩溃
//! 之前没有任何落盘位置，用户报「打不开/闪退」时无从查起。
//! 这里写 `<base>/logs/app-YYYY-MM-DD.log`，按天分文件，保留 7 天。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static LOG_FILE: OnceLock<Mutex<std::fs::File>> = OnceLock::new();

/// 初始化日志并挂上 panic hook。失败时静默降级（不能因为日志起不来就不启动）。
pub fn init() {
    let Ok(paths) = bin_config::BinPaths::resolve() else {
        return;
    };
    let dir = paths.base().join("logs");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    rotate(&dir);

    let day = bin_config::time::now_iso8601();
    let day = day.get(..10).unwrap_or("unknown");
    let path = dir.join(format!("app-{day}.log"));
    let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let _ = LOG_PATH.set(path);
    let _ = LOG_FILE.set(Mutex::new(file));

    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log("PANIC", &info.to_string());
        previous(info);
    }));

    log(
        "INFO",
        &format!(
            "BinTierControl {} 启动（elevated={}, pid={}）",
            bin_config::APP_VERSION,
            bin_platform::is_elevated(),
            std::process::id()
        ),
    );
}

pub fn log(level: &str, message: &str) {
    let Some(file) = LOG_FILE.get() else {
        return;
    };
    let Ok(mut file) = file.lock() else {
        return;
    };
    let ts = bin_config::time::now_iso8601();
    let _ = writeln!(file, "{ts} [{level}] {message}");
    let _ = file.flush();
}

/// 日志目录；未初始化时返回 `None`。
pub fn dir() -> Option<PathBuf> {
    LOG_PATH.get().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// 删除 7 天前的 `app-*.log`。
fn rotate(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(7 * 24 * 3600));
    let Some(cutoff) = cutoff else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("app-") || !name.ends_with(".log") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if modified < cutoff {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}
