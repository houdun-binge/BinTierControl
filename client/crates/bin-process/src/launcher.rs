//! 启动参数渲染与子进程托管。
//!
//! 参数模板见方案 v2.0 §2.2。三条不可省略：
//! 1. `-r 127.0.0.1:<port>` 显式指定（默认会绑 `0.0.0.0` 且端口会漂移）；
//! 2. 清空全部 `ET_*` 环境变量（clap `env =` 的优先级高于配置文件）；
//! 3. 结果进程挂进 Job Object，主进程退出时不留残骸。

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use bin_config::InstanceKind;
use bin_kernel::KernelInstall;
use bin_platform::ProcessJob;

use crate::error::{ProcessError, Result};
use crate::ports::PortPair;

pub struct LaunchSpec {
    pub instance_id: String,
    pub kind: InstanceKind,
    pub kernel: KernelInstall,
    /// 本地 `core.toml`。中心模式为 `None`：不加载任何本地网络配置。
    pub core_toml: Option<PathBuf>,
    pub log_path: PathBuf,
    pub ports: PortPair,
    pub hostname: String,
    /// `true` = 分离式拉起：内核不随宿主进程退出被 Job 收割（CLI `instance start`）。
    /// `false` = 宿主强绑定：宿主被强杀时内核一起走（桌面壳默认）。
    pub detach: bool,
    /// 中心模式：内核只连编译期绑定的中心，由中心下发网络与服务器。
    pub center: Option<CenterLaunch>,
}

/// 中心模式的启动参数。
///
/// `config_server_url` 已经包含账号令牌（形如 `udp://center:22020/bob`）。
/// 内核 2.7.1 只支持通过命令行传 `-w/--config-server`，不能写进 TOML。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CenterLaunch {
    pub config_server_url: String,
    pub machine_id: String,
}

#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub log_path: PathBuf,
    /// `true` = 分离式（见 `LaunchSpec::detach`）。
    pub detach: bool,
    /// 需要从子进程环境里摘掉的变量名。
    pub removed_env: Vec<String>,
}

impl LaunchPlan {
    pub fn build(spec: &LaunchSpec) -> Self {
        let caps = spec.kernel.capabilities();
        let mut args: Vec<String> = Vec::new();

        // 中心模式下不给 `-c`：内核不加载任何本地网络配置，网络全部由中心下发。
        // 这是「客户端只能使用中心提供的服务器」的第一道闸门。
        if let Some(core_toml) = &spec.core_toml {
            args.push("-c".into());
            args.push(core_toml.display().to_string());
        }

        args.push("-r".into());
        args.push(format!("127.0.0.1:{}", spec.ports.rpc));

        if caps.rpc_portal_whitelist() {
            args.push("--rpc-portal-whitelist".into());
            args.push("127.0.0.1/32".into());
        }

        // `--instance-name` 只对本地实例有意义；中心模式下由中心给实例命名。
        if spec.core_toml.is_some() {
            args.push("--instance-name".into());
            args.push(spec.instance_id.clone());
        }

        args.push("--hostname".into());
        args.push(spec.hostname.clone());

        if caps.dev_name() && spec.kind == InstanceKind::Tun && spec.core_toml.is_some() {
            args.push("--dev-name".into());
            args.push(dev_name(&spec.instance_id));
        }

        // 中心隧道：只在这里出现，且 URL 由编译期中心 + 运行时账号拼成。
        if let Some(center) = &spec.center {
            args.push("--config-server".into());
            args.push(center.config_server_url.clone());
            args.push("--machine-id".into());
            args.push(center.machine_id.clone());
        }

        if caps.disable_env_parsing() {
            args.push("--disable-env-parsing".into());
        }

        let cwd = spec
            .core_toml
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .or_else(|| spec.log_path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));

        Self {
            program: spec.kernel.core_path(),
            args,
            cwd,
            log_path: spec.log_path.clone(),
            detach: spec.detach,
            removed_env: collect_et_env(),
        }
    }

    /// 便于诊断：完整命令行。
    ///
    /// `--config-server` 的最后一节是中心账号令牌，必须脱敏；其它参数不含密钥。
    pub fn command_line(&self) -> String {
        let mut s = self.program.display().to_string();
        let mut hide_next = false;
        for a in &self.args {
            s.push(' ');
            if hide_next {
                s.push_str(&redact_config_server(a));
                hide_next = false;
            } else {
                s.push_str(a);
                hide_next = a == "--config-server";
            }
        }
        s
    }

    fn command(&self) -> Result<Command> {
        if let Some(parent) = self.log_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ProcessError::io(parent, e))?;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
            .map_err(|e| ProcessError::LogOpen {
                path: self.log_path.clone(),
                source: e,
            })?;
        let log_err = log.try_clone().map_err(|e| ProcessError::LogOpen {
            path: self.log_path.clone(),
            source: e,
        })?;

        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args)
            .current_dir(&self.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err));

        for name in &self.removed_env {
            cmd.env_remove(name);
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        Ok(cmd)
    }
}

/// 收集当前环境中的 `ET_*` 变量名。
pub fn collect_et_env() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(k, _)| k.to_str().map(str::to_string))
        .filter(|k| k.starts_with("ET_"))
        .collect()
}

/// 把 `schema://host[:port]/<token>` 的 token 段替换成 `***`。
///
/// 只用于诊断输出。进程命令行本身仍会带 token —— 这是 EasyTier 2.7.1
/// 只支持 CLI 参数决定的，无法避免；但任何 UI / 日志 / 分享都不许出现。
fn redact_config_server(raw: &str) -> String {
    let Some(scheme_end) = raw.find("://") else {
        return raw.to_string();
    };
    let authority_start = scheme_end + 3;
    let Some(slash) = raw[authority_start..]
        .find('/')
        .map(|i| i + authority_start)
    else {
        return raw.to_string();
    };
    let (base, token) = raw.split_at(slash);
    if token.trim_matches('/').is_empty() {
        raw.to_string()
    } else {
        format!("{base}/***")
    }
}

/// 稳定的 TUN 网卡名：`bintier-<8位>`。
///
/// 取 UUID **末段**而不是开头：uuid v7 开头是时间戳前缀，同一秒创建的
/// 实例前 8 位完全相同（`01a25456-9a00-…` / `01a25456-9a91-…`），两个
/// TUN 会抢同一块网卡名，后启动的必失败。
/// Windows 上 2.6.x 的网卡复用问题靠固定名字兜底（见方案 §5.6 K1）。
pub fn dev_name(instance_id: &str) -> String {
    let cleaned: String = instance_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    let short: String = cleaned
        .chars()
        .rev()
        .take(8)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if short.is_empty() {
        "bintier-0".to_string()
    } else {
        format!("bintier-{short}")
    }
}

pub struct LaunchedProcess {
    child: Child,
    job: ProcessJob,
    job_warning: Option<String>,
    log_path: PathBuf,
    rpc_port: u16,
}

impl LaunchedProcess {
    pub fn spawn(plan: &LaunchPlan, rpc_port: u16) -> Result<Self> {
        let job = if plan.detach {
            ProcessJob::create_detached()?
        } else {
            ProcessJob::create()?
        };
        let mut cmd = plan.command()?;
        let child = cmd.spawn().map_err(|e| ProcessError::Spawn(e.to_string()))?;

        if let Some(parent) = plan.log_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ProcessError::io(parent, e))?;
        }

        // 绑定失败不阻断启动，但要留痕：没有 Job 会留下孤儿进程。
        let job_warning = job
            .assign_pid(child.id())
            .err()
            .map(|e| format!("job object not attached: {e}"));

        Ok(Self {
            child,
            job,
            job_warning,
            log_path: plan.log_path.clone(),
            rpc_port,
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn rpc_port(&self) -> u16 {
        self.rpc_port
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    pub fn job_warning(&self) -> Option<&str> {
        self.job_warning.as_deref()
    }

    pub fn job_is_native(&self) -> bool {
        self.job.is_native()
    }

    /// 非阻塞查询是否已退出。
    pub fn try_wait(&mut self) -> Option<ExitStatus> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => None,
        }
    }

    /// 先给宽限期，再强杀。
    pub fn stop(&mut self, grace_ms: u64) -> Result<()> {
        let deadline = Instant::now() + Duration::from_millis(grace_ms);
        loop {
            if self.try_wait().is_some() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let _ = self.child.kill();
        let hard_deadline = Instant::now() + Duration::from_millis(2_000);
        loop {
            if self.try_wait().is_some() {
                return Ok(());
            }
            if Instant::now() >= hard_deadline {
                return Err(ProcessError::StopTimeout(grace_ms));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bin_kernel::{FileDigests, KernelManifest, KernelVersion, Origin};
    use bin_config::time::now_iso8601;

    fn spec(caps: &[&str]) -> LaunchSpec {
        let dir = std::env::temp_dir().join("bintier-launch-test");
        let mut manifest = KernelManifest::new(
            KernelVersion::parse("2.6.4").unwrap(),
            Origin::Bundled,
            FileDigests::default(),
            now_iso8601(),
        );
        manifest.capabilities = caps.iter().map(|s| s.to_string()).collect();
        LaunchSpec {
            instance_id: "01JE7ZK3Q9X2M4T8ABCD".into(),
            kind: InstanceKind::Tun,
            kernel: KernelInstall {
                manifest,
                dir: dir.clone(),
            },
            core_toml: Some(dir.join("core.toml")),
            log_path: dir.join("logs").join("core.log"),
            ports: PortPair {
                rpc: 15891,
                listen: 11010,
            },
            hostname: "bintier-home".into(),
            detach: false,
            center: None,
        }
    }

    fn center_spec() -> LaunchSpec {
        let mut s = spec(&["--rpc-portal-whitelist", "--disable-env-parsing"]);
        s.core_toml = None;
        s.center = Some(CenterLaunch {
            config_server_url: "udp://center.example.com:22020/bob".into(),
            machine_id: "018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11".into(),
        });
        s
    }

    #[test]
    fn center_mode_has_no_local_config_and_only_center_tunnel() {
        let plan = LaunchPlan::build(&center_spec());
        let joined = plan.args.join(" ");
        assert!(!plan.args.iter().any(|a| a == "-c"), "{joined}");
        assert!(!plan.args.iter().any(|a| a == "--instance-name"), "{joined}");
        assert!(!plan.args.iter().any(|a| a == "--dev-name"), "{joined}");
        assert!(joined.contains("--config-server udp://center.example.com:22020/bob"));
        assert!(
            joined.contains("--machine-id 018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11"),
            "{joined}"
        );
        assert!(joined.contains("-r 127.0.0.1:15891"), "{joined}");
    }

    #[test]
    fn center_token_is_redacted_in_diagnostics() {
        let plan = LaunchPlan::build(&center_spec());
        let line = plan.command_line();
        assert!(!line.contains("/bob"), "{line}");
        assert!(line.contains("udp://center.example.com:22020/***"), "{line}");
        assert!(line.contains("--machine-id"), "{line}");
    }

    #[test]
    fn local_mode_never_adds_center_flags() {
        let plan = LaunchPlan::build(&spec(&[]));
        let joined = plan.args.join(" ");
        assert!(!joined.contains("--config-server"), "{joined}");
        assert!(!joined.contains("--machine-id"), "{joined}");
    }

    #[test]
    fn always_pins_rpc_to_loopback() {
        let plan = LaunchPlan::build(&spec(&[]));
        let joined = plan.args.join(" ");
        assert!(joined.contains("-r 127.0.0.1:15891"), "{joined}");
        assert!(!joined.contains("0.0.0.0:15891"), "must never bind all interfaces");
    }

    #[test]
    fn optional_flags_follow_capabilities() {
        let bare = LaunchPlan::build(&spec(&[]));
        assert!(!bare.args.iter().any(|a| a == "--rpc-portal-whitelist"));
        assert!(!bare.args.iter().any(|a| a == "--dev-name"));
        assert!(!bare.args.iter().any(|a| a == "--disable-env-parsing"));

        let full = LaunchPlan::build(&spec(&[
            "--rpc-portal-whitelist",
            "--dev-name",
            "--disable-env-parsing",
        ]));
        assert!(full.args.iter().any(|a| a == "--rpc-portal-whitelist"));
        assert!(full.args.iter().any(|a| a == "127.0.0.1/32"));
        assert!(full.args.iter().any(|a| a == "--dev-name"));
        assert!(full.args.iter().any(|a| a == "--disable-env-parsing"));
    }

    #[test]
    fn relay_has_no_dev_name() {
        let mut s = spec(&["--dev-name"]);
        s.kind = InstanceKind::Relay;
        let plan = LaunchPlan::build(&s);
        assert!(!plan.args.iter().any(|a| a == "--dev-name"));
    }

    #[test]
    fn dev_name_is_stable_and_short() {
        assert_eq!(dev_name("01JE7ZK3Q9X2M4T8"), "bintier-q9x2m4t8");
        assert_eq!(dev_name("!!!"), "bintier-0");
        assert!(dev_name("x").len() <= 17);
    }

    #[test]
    fn dev_name_survives_same_second_uuid_prefix() {
        // 同一秒创建的 uuid v7：前 8 位时间戳前缀相同，网卡名必须不同。
        let a = dev_name("01a25456-9a00-719c-8e54-ee6254223cd3");
        let b = dev_name("01a25456-9a91-70a1-b4ca-909f772ba20b");
        assert_ne!(a, b, "same-prefix uuids must not share a TUN name: {a}");
        assert!(a.starts_with("bintier-") && b.starts_with("bintier-"));
    }

    #[test]
    fn core_toml_is_passed_by_absolute_path() {
        let plan = LaunchPlan::build(&spec(&[]));
        let idx = plan.args.iter().position(|a| a == "-c").unwrap();
        assert!(Path::new(&plan.args[idx + 1]).is_absolute());
    }
}
