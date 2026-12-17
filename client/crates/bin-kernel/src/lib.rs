//! 内核版本目录：版本语义、manifest、能力探测、校验与导入。

pub mod capability;
pub mod download;
pub mod error;
pub mod manifest;
pub mod store;
pub mod version;

pub use capability::Capabilities;
pub use download::{
    download_and_install, fetch_catalog, parse_catalog, KernelProgress, RemoteKernel,
};
pub use error::{KernelError, Result};
pub use manifest::{
    current_arch, current_os, dir_name_for, FileDigests, KernelManifest, Origin, MANIFEST_FILE,
};
pub use store::{
    bundled_kernel_dir, cli_file_name, core_file_name, detect_version, parse_version_text,
    sha256_file, KernelInstall, KernelStore, VerifyReport, CAP_FILE,
};
pub use version::KernelVersion;

/// 客户端唯一支持的内核版本。
pub const REQUIRED_KERNEL_VERSION: &str = bin_config::REQUIRED_KERNEL_VERSION;

/// 出厂内置的稳定内核版本（等同 [`REQUIRED_KERNEL_VERSION`]）。
pub const DEFAULT_KERNEL_VERSION: &str = bin_config::DEFAULT_KERNEL_VERSION;
