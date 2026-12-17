//! 平台适配：提权检测、进程生命周期绑定（Job Object）。
//!
//! Windows 上创建 TUN 需要管理员权限，且必须保证 BinTierControl 退出时
//! `easytier-core` 子进程不残留 —— 这两件事都在这里。

pub mod autostart;
pub mod archive;
pub mod elevated;
pub mod error;
pub mod firewall;
pub mod job;
pub mod net;
pub mod open;
pub mod privilege;

pub use autostart::set_auto_start;
pub use archive::{open_folder, zip_dir};
pub use elevated::{
    helper_token_from_args, NamedPipeClient, NamedPipeServer, PipeConnection, HELPER_ARG_PREFIX,
};
pub use error::{PlatformError, Result};
pub use firewall::{apply_acl, build_script, AclSpec, RULE_PREFIX};
pub use job::{is_pid_alive, terminate_pid, ProcessJob};
pub use net::{first_free_port, port_bindable};
pub use open::{open_service, open_url, service_clipboard_text};
pub use privilege::{is_elevated, relaunch_elevated, relaunch_elevated_with_args, require_elevated};
