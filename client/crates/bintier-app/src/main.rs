//! BinTierControl CLI —— Phase 1 的后端验证入口。
//!
//! 刻意不依赖 Tauri：先证明「配置 → 内核 → 端口 → 进程 → 控制面」这条链路，
//! 再接 UI。命令与将来的 Tauri invoke 一一对应。

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use bin_config::{BinPaths, InstanceConfig, InstanceKind};
use bin_instance::InstanceManager;
use bin_kernel::KernelVersion;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "bintier-cli",
    version,
    about = "BinTierControl 客户端 CLI（Phase 1 后端验证）",
    long_about = None
)]
struct Cli {
    /// 以 JSON 输出，便于脚本断言。
    #[arg(long, global = true)]
    json: bool,

    /// 覆盖默认根目录（默认 ~/.bintier）。
    #[arg(long, global = true)]
    base: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 环境自检：路径、权限、密钥强度、内核、端口。
    Doctor,
    /// 实例管理。
    Instance {
        #[command(subcommand)]
        cmd: InstanceCmd,
    },
    /// 内核管理。
    Kernel {
        #[command(subcommand)]
        cmd: KernelCmd,
    },
    /// 中心会话：客户端唯一的组网入口。
    Center {
        #[command(subcommand)]
        cmd: CenterCmd,
    },
    /// 直接调用 IPC 命令层（与前端 invoke 走同一条路径、同一套错误码）。
    Ipc {
        #[command(subcommand)]
        cmd: IpcCmd,
    },
}

#[derive(Subcommand)]
enum IpcCmd {
    /// 列出全部命令名。
    Commands,
    /// 调用一条命令：ipc call get_instance '{"instanceId":"..."}'
    Call {
        name: String,
        /// JSON 入参；省略即 `{}`。
        #[arg(default_value = "")]
        args: String,
    },
}

#[derive(Subcommand)]
enum InstanceCmd {
    List,
    Create {
        name: String,
        #[arg(long)]
        ipv4: Option<String>,
        /// 只转发、不建 TUN。
        #[arg(long)]
        relay: bool,
        /// 网络密钥（必填，会写入平台密钥存储）。
        #[arg(long)]
        secret: String,
        /// EasyTier network_name，默认与实例名一致。
        #[arg(long)]
        network: Option<String>,
        /// 初始 peer，可重复，如 tcp://public.easytier.cn:11010
        #[arg(long = "peer")]
        peers: Vec<String>,
    },
    Start {
        id: String,
    },
    Stop {
        id: String,
    },
    Status {
        id: String,
    },
    /// 采一次 peer 列表并输出 diff。
    Peers {
        id: String,
    },
    /// 在前台运行实例并以 1Hz 输出事件流（与桌面端采集线程
    /// 同一条代码路径）。Ctrl-C / 回车结束并停止实例。
    Run {
        id: String,
        /// 跟随秒数；0 表示一直跑到回车 / stdin 关闭。
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    Remove {
        id: String,
    },
}

#[derive(Subcommand)]
enum KernelCmd {
    List,
    /// 重新探测 `--help` 能力指纹。
    Probe { version: String },
    /// 导入本地内核二进制。
    Import {
        version: String,
        #[arg(long)]
        core: PathBuf,
        #[arg(long)]
        cli: PathBuf,
    },
}

#[derive(Subcommand)]
enum CenterCmd {
    /// 注册中心账号并自动登录。
    Register {
        username: String,
        /// 不传则读环境变量 BINTIER_CENTER_PASSWORD（避免密码留在命令历史里）。
        #[arg(long)]
        password: Option<String>,
        /// 将会话令牌保存到系统密钥存储，供后续命令自动登录。
        #[arg(long)]
        remember: bool,
    },
    /// 登录中心（组网前必须登录）。
    Login {
        username: String,
        /// 不传则读环境变量 BINTIER_CENTER_PASSWORD。
        #[arg(long)]
        password: Option<String>,
        /// 将会话令牌保存到系统密钥存储，供后续命令自动登录。
        #[arg(long)]
        remember: bool,
    },
    /// 退出登录（保留本机 machine_id 与最近账号）。
    Logout,
    /// 查看中心会话状态（不会显示服务器地址）。
    Status,
    /// 连接中心：只拉起 `--config-server` 内核，不加载本地网络配置。
    Connect,
    /// 断开中心。
    Disconnect,
    /// 列出我的房间（只含展示字段）。
    Rooms,
    /// 创建房间并自动加入本机（必须绑定服务器组，节点只能通过组参与组网）。
    CreateRoom {
        name: String,
        /// 房间必须绑定一个可用的服务器组。
        #[arg(long)]
        server_group: String,
    },
    /// 加入已有房间。
    JoinRoom { network_id: String },
    /// 退出房间。
    LeaveRoom { network_id: String },
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let paths = match &cli.base {
        Some(base) => BinPaths::with_base(base),
        None => match BinPaths::resolve() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        },
    };

    match run(cli, paths) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli, paths: BinPaths) -> Result<(), String> {
    let json = cli.json;

    // IPC 通路优先：它和桌面端的 invoke 是同一条代码路径，验收靠它。
    // CLI 不是常驻宿主，start 一律分离式（内核不随本进程退出被收割）。
    if let Cmd::Ipc { cmd } = &cli.cmd {
        let backend = bin_ipc::Backend::new_detached(paths).map_err(|e| e.to_string())?;
        return match cmd {
            IpcCmd::Commands => {
                for name in bin_ipc::COMMANDS {
                    println!("{name}");
                }
                Ok(())
            }
            IpcCmd::Call { name, args } => {
                // PowerShell 会把 JSON 里的双引号剥掉，`'{"k":"v"}'` 到不了这里。
                // 允许 `@path` 形式从文件读参数（临时文件写 JSON，最稳）；
                // 也顺便容忍单引号包裹的 JSON。
                let args = read_args(&args);
                match bin_ipc::dispatch_str(&backend, name, &args) {
                    Ok(value) => print_json(&value),
                    Err(e) => {
                        if json {
                            print_json(&e)?;
                        }
                        Err(e.to_string())
                    }
                }
            }
        };
    }

    if let Cmd::Instance {
        cmd: InstanceCmd::Run { id, seconds },
    } = &cli.cmd
    {
        return run_instance(paths, id, *seconds, json);
    }

    // 中心会话走同一条 InstanceManager 路径；CLI 一律分离式，命令退出后内核继续跑。
    if let Cmd::Center { cmd } = &cli.cmd {
        let mut mgr = InstanceManager::new(paths).map_err(|e| e.to_string())?;
        return match cmd {
            CenterCmd::Register {
                username,
                password,
                remember,
            } => {
                let password = center_password(password.as_deref())?;
                let st = mgr
                    .center_register(username, &password, *remember)
                    .map_err(|e| e.to_string())?;
                print_center(&st, json)
            }
            CenterCmd::Login {
                username,
                password,
                remember,
            } => {
                let password = center_password(password.as_deref())?;
                let st = mgr
                    .center_login(username, &password, *remember)
                    .map_err(|e| e.to_string())?;
                print_center(&st, json)
            }
            CenterCmd::Logout => {
                let st = mgr.center_logout().map_err(|e| e.to_string())?;
                print_center(&st, json)
            }
            cmd => {
                // CLI 每个子命令都是独立进程；只有通过中心校验后，保存的会话
                // 才能用于后续命令，不能仅凭本地令牌越过登录门禁。
                mgr.center_restore_session()
                    .map_err(|e| e.to_string())?;
                match cmd {
                    CenterCmd::Status => {
                        let st = mgr.center_status().map_err(|e| e.to_string())?;
                        print_center(&st, json)
                    }
                    CenterCmd::Connect => {
                        let st = mgr.center_connect(true).map_err(|e| e.to_string())?;
                        print_center(&st, json)
                    }
                    CenterCmd::Disconnect => {
                        let st = mgr.center_disconnect(1_500).map_err(|e| e.to_string())?;
                        print_center(&st, json)
                    }
                    CenterCmd::Rooms => {
                        let rooms = mgr.center_rooms().map_err(|e| e.to_string())?;
                        print_rooms(&rooms, json)
                    }
                    CenterCmd::CreateRoom { name, server_group } => {
                        let room = mgr
                            .center_room_create(name, &server_group)
                            .map_err(|e| e.to_string())?;
                        print_room(&room, json)
                    }
                    CenterCmd::JoinRoom { network_id } => {
                        let room = mgr
                            .center_room_join(network_id)
                            .map_err(|e| e.to_string())?;
                        print_room(&room, json)
                    }
                    CenterCmd::LeaveRoom { network_id } => {
                        let room = mgr
                            .center_room_leave(network_id)
                            .map_err(|e| e.to_string())?;
                        print_room(&room, json)
                    }
                    CenterCmd::Register { .. }
                    | CenterCmd::Login { .. }
                    | CenterCmd::Logout => unreachable!("已在前面的分支处理"),
                }
            }
        };
    }

    let mut mgr = InstanceManager::new(paths).map_err(|e| e.to_string())?;

    match cli.cmd {
        Cmd::Doctor => doctor(&mgr, json),
        Cmd::Kernel { cmd } => match cmd {
            KernelCmd::List => {
                let list = mgr.kernels().list().map_err(|e| e.to_string())?;
                if json {
                    print_json(&list)?;
                } else if list.is_empty() {
                    println!("没有已安装内核。用 `kernel import` 导入。");
                } else {
                    for m in list {
                        println!(
                            "{:<10} {:<10} {:<10} caps={} limits={}{}",
                            m.version.as_str(),
                            m.channel_label(),
                            m.origin.as_str(),
                            m.capabilities.len(),
                            m.limits.join(","),
                            if m.version.is_supported() {
                                ""
                            } else {
                                "（不支持，仅可卸载）"
                            }
                        );
                    }
                }
                Ok(())
            }
            KernelCmd::Probe { version } => {
                let v = KernelVersion::parse(&version).map_err(|e| e.to_string())?;
                if !v.is_supported() {
                    return Err(format!(
                        "客户端固定使用 EasyTier {}，{v} 不受支持",
                        bin_config::REQUIRED_KERNEL_VERSION
                    ));
                }
                let caps = mgr.kernels().probe(&v).map_err(|e| e.to_string())?;
                if json {
                    print_json(&caps.to_vec())?;
                } else {
                    println!("{} 探测到 {} 个能力位：", v.as_str(), caps.len());
                    for f in caps.to_vec() {
                        println!("  {f}");
                    }
                }
                Ok(())
            }
            KernelCmd::Import { version, core, cli } => {
                let v = KernelVersion::parse(&version).map_err(|e| e.to_string())?;
                if !v.is_supported() {
                    return Err(format!(
                        "客户端固定使用 EasyTier {}，{v} 不受支持",
                        bin_config::REQUIRED_KERNEL_VERSION
                    ));
                }
                let detected = bin_kernel::detect_version(&core).map_err(|e| e.to_string())?;
                if detected != v {
                    return Err(format!("版本号与内核二进制不一致：填写 {v}，实际 {detected}"));
                }
                let install = mgr
                    .kernels()
                    .import_local(&v, bin_config::KernelChannel::Stable, &core, &cli)
                    .map_err(|e| e.to_string())?;
                let _ = mgr.kernels().probe(&v);
                if json {
                    print_json(&install.manifest)?;
                } else {
                    println!(
                        "已导入 {}（core sha256={}…）",
                        v.as_str(),
                        &install.manifest.sha256.core[..16.min(install.manifest.sha256.core.len())]
                    );
                }
                Ok(())
            }
        },
        Cmd::Instance { cmd } => match cmd {
            // Run 在 run() 顶部已经提前返回了：它需要 Arc<Backend>，
            // 而 Backend 内部自己持有 InstanceManager，两者不能同时打开 ports.json。
            InstanceCmd::Run { .. } => {
                unreachable!("run is dispatched before InstanceManager is created")
            }
            InstanceCmd::List => {
                let list = mgr.list().map_err(|e| e.to_string())?;
                if json {
                    print_json(&list)?;
                } else if list.is_empty() {
                    println!("没有实例。用 `instance create <name> --secret ...` 创建。");
                } else {
                    for c in list {
                        let st = mgr.status(&c.id).unwrap_or_else(|_| {
                            bin_state::InstanceStatus::new(&c.id, &c.kernel_version, "")
                        });
                        println!(
                            "{:<28} {:<12} {:<10} {:<9} {}",
                            c.id,
                            c.name,
                            c.kernel_version,
                            st.state.label(),
                            st.health_label()
                        );
                    }
                }
                Ok(())
            }
            InstanceCmd::Create {
                name,
                ipv4,
                relay,
                secret,
                network,
                peers,
            } => {
                let mut cfg = InstanceConfig::new(name.clone());
                cfg.kind = if relay {
                    InstanceKind::Relay
                } else {
                    InstanceKind::Tun
                };
                cfg.network.name = network.unwrap_or(name);
                // 默认 DHCP 自动分配；给了静态 IP 才关掉 DHCP。
                match ipv4 {
                    Some(ip) => {
                        cfg.network.ipv4 = Some(ip);
                        cfg.network.dhcp = false;
                    }
                    None => {
                        cfg.network.ipv4 = None;
                        cfg.network.dhcp = !relay;
                    }
                }
                for p in peers {
                    cfg.peers.push(bin_config::PeerEntry { uri: p });
                }

                let created = mgr.create(cfg, &secret).map_err(|e| e.to_string())?;
                if json {
                    print_json(&created)?;
                } else {
                    println!("已创建实例 {}（id={}）", created.name, created.id);
                    println!("目录: {}", mgr.paths().instance_dir(&created.id).display());
                }
                Ok(())
            }
            InstanceCmd::Start { id } => {
                // CLI `instance start` = 后台拉起：分离式，内核不随本进程退出被收割。
                // 之后的 `instance stop` / `instance status` 靠落盘 pid 跨进程接管。
                let st = mgr.start(&id, true).map_err(|e| e.to_string())?;
                print_status(&st, json)
            }
            InstanceCmd::Stop { id } => {
                let st = mgr.stop(&id, 1_500).map_err(|e| e.to_string())?;
                print_status(&st, json)
            }
            InstanceCmd::Status { id } => {
                // 先 tick 一次，避免显示过期状态。
                let _ = mgr.tick(&id);
                let st = mgr.status(&id).map_err(|e| e.to_string())?;
                print_status(&st, json)
            }
            InstanceCmd::Peers { id } => {
                let diff = mgr.sample_topology(&id).map_err(|e| e.to_string())?;
                if json {
                    print_json(&diff)?;
                } else {
                    println!(
                        "online={} p2p={} relay={} unknown={}",
                        diff.online, diff.p2p, diff.relay, diff.unknown
                    );
                    for p in &diff.upserts {
                        println!(
                            "  + {:<20} {:<16} {:<6} {:?}ms",
                            p.hostname.clone().unwrap_or_default(),
                            p.ipv4.clone().unwrap_or_default(),
                            p.cost.as_str(),
                            p.latency_ms
                        );
                    }
                    for k in &diff.removed {
                        println!("  - {k}");
                    }
                }
                Ok(())
            }
            InstanceCmd::Remove { id } => {
                mgr.remove(&id).map_err(|e| e.to_string())?;
                println!("已删除 {id}");
                Ok(())
            }
        },
        // 已在函数开头提前返回。
        Cmd::Ipc { .. } => Ok(()),
        // 已在函数开头提前返回。
        Cmd::Center { .. } => unreachable!("center is dispatched before the main manager"),
    }
}

fn doctor(mgr: &InstanceManager, json: bool) -> Result<(), String> {
    let elevated = bin_platform::is_elevated();
    let strength = mgr.secret_strength();
    let kernels = mgr.kernels().list().map_err(|e| e.to_string())?;
    let instances = mgr.list().map_err(|e| e.to_string())?;

    if json {
        let report = serde_json::json!({
            "base": mgr.paths().base().display().to_string(),
            "elevated": elevated,
            "secret_strength": if strength.is_weak() { "weak_file" } else { "os_protected" },
            "kernels": kernels.iter().map(|k| k.version.as_str()).collect::<Vec<_>>(),
            "instances": instances.len(),
        });
        return print_json(&report);
    }

    println!("base            : {}", mgr.paths().base().display());
    println!("elevated        : {}", if elevated { "yes" } else { "no (TUN 需要管理员)" });
    println!(
        "secret strength : {}",
        if strength.is_weak() {
            "weak (文件权限) — Windows 上应为 os_protected"
        } else {
            "os_protected (DPAPI)"
        }
    );
    println!("kernels         : {}", if kernels.is_empty() { "无".into() } else {
        kernels
            .iter()
            .map(|k| k.version.as_str().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    });
    println!("instances       : {}", instances.len());
    Ok(())
}

fn print_status(st: &bin_state::InstanceStatus, json: bool) -> Result<(), String> {
    if json {
        return print_json(st);
    }
    println!(
        "{}  {}  kernel={}  pid={}  rpc={}",
        st.id,
        st.state.label(),
        st.kernel_version,
        st.pid.map(|p| p.to_string()).unwrap_or_else(|| "-".into()),
        st.rpc_port
    );
    println!("health: {}", st.health_label());
    if let Some(f) = st.fault {
        println!("fault : {} {} — {}", f.code(), f.message(), f.hint());
    }
    Ok(())
}

/// 中心状态输出。**不打印中心服务器地址**。
fn print_center(st: &bin_instance::CenterStatus, json: bool) -> Result<(), String> {
    if json {
        return print_json(st);
    }
    println!(
        "中心账号 : {}",
        st.username.as_deref().unwrap_or("未登录")
    );
    println!("登录状态 : {}", if st.logged_in { "已登录" } else { "未登录" });
    println!("设备标识 : {}", st.machine_id);
    println!("内核版本 : {}", st.kernel_version);
    if st.running {
        println!(
            "组网状态 : 已连接（pid {}，rpc {}）",
            st.pid.unwrap_or(0),
            st.rpc_port
        );
    } else if st.needs_admin {
        println!("组网状态 : TUN 网络内核未启动（请重新授权并连接，并检查内核 wintun.dll）");
    } else {
        println!("组网状态 : 未连接");
    }
    Ok(())
}

/// 房间列表输出。**不含对等入口与网络密钥**。
fn print_rooms(rooms: &[bin_instance::RoomInfo], json: bool) -> Result<(), String> {
    if json {
        return print_json(&rooms);
    }
    if rooms.is_empty() {
        println!("还没有房间，用 `bintier-cli center create-room <名称>` 创建。");
        return Ok(());
    }
    for r in rooms {
        println!(
            "{} [{}] {} · {} 台设备 · {}",
            r.display_name,
            if r.joined { "已加入" } else { "未加入" },
            r.networking_method,
            r.member_count,
            r.virtual_cidr.as_deref().unwrap_or("自动网段"),
        );
    }
    Ok(())
}

/// 单个房间输出。
fn print_room(room: &bin_instance::RoomInfo, json: bool) -> Result<(), String> {
    if json {
        return print_json(room);
    }
    println!("房间名称 : {}", room.display_name);
    println!("房间标识 : {}", room.network_id);
    println!("组网模式 : {}", room.networking_method);
    println!(
        "网段     : {}",
        room.virtual_cidr.as_deref().unwrap_or("自动")
    );
    println!(
        "成员     : {} 台（在线 {}）",
        room.member_count, room.online_member_count
    );
    println!(
        "本机状态 : {}",
        if room.joined { "已加入" } else { "未加入" }
    );
    Ok(())
}

/// 密码优先用 `--password`，否则读 `BINTIER_CENTER_PASSWORD`。
fn center_password(arg: Option<&str>) -> Result<String, String> {
    if let Some(p) = arg.filter(|p| !p.is_empty()) {
        return Ok(p.to_string());
    }
    match std::env::var("BINTIER_CENTER_PASSWORD") {
        Ok(p) if !p.is_empty() => Ok(p),
        _ => Err("缺少中心密码：用 --password 或环境变量 BINTIER_CENTER_PASSWORD 提供".into()),
    }
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), String> {
    let s = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    println!("{s}");
    Ok(())
}

/// 把 `--args` 归一化：`@file` 读文件，外层成对单引号剥掉。
///
/// PowerShell 5.1 给原生程序传参时会吞掉参数内部的双引号，`'{"k":"v"}'`
/// 到进程里变成 `{k:v}`，JSON 解析必失败。为此允许把参数写进文件再用
/// `@path` 传入 —— 这是唯一在 PowerShell / cmd / git-bash 下都稳的写法。
fn read_args(raw: &str) -> String {
    let t = raw.trim();
    if let Some(path) = t.strip_prefix('@') {
        return std::fs::read_to_string(path.trim()).unwrap_or_else(|_| raw.to_string());
    }
    if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
        return t[1..t.len() - 1].to_string();
    }
    raw.to_string()
}

/// 在前台运行实例并以 1Hz 输出事件流。
///
/// 这条命令存在的意义：它是**桌面端采集线程的同一条代码路径**（同一个
/// `bin_ipc::Collector`、同一个 `Backend::poll`、同一个 200ms 合并窗口）。
/// 没有 MSVC 工具链、构建不了 Tauri 的机器上，用它可以验证采集、合并、
/// 速率计算、拓扑 diff 是否按预期工作。
///
/// 结束方式：`--seconds` 到点、回车（stdin 关闭同样生效）、或 Ctrl-C。
/// 正常退出会顺手停掉这里启动的实例；Ctrl-C 直接杀进程，由 Job Object 的
/// `KILL_ON_JOB_CLOSE` 兜底清理内核进程，不留孤儿。
fn run_instance(paths: BinPaths, id: &str, seconds: u64, json: bool) -> Result<(), String> {
    use bin_ipc::{AppEvent, Collector, FnSink};
    use std::sync::atomic::{AtomicBool, Ordering};

    let backend = Arc::new(bin_ipc::Backend::new(paths).map_err(|e| e.to_string())?);

    // 先确认实例存在，否则用户会盯着一个「没有任何事件」的空屏白等。
    let view = backend
        .instance(id)
        .map_err(|e| format!("{} {}", e.code, e.message))?;

    // 前台语义：没在跑就拉起；已在跑（比如桌面端启动的）就附着观察，不抢。
    let started_here = view.status.state != bin_state::InstanceState::Running;
    if started_here {
        let v = backend
            .start_instance(id)
            .map_err(|e| format!("{} {}", e.code, e.message))?;
        if !json {
            if seconds == 0 {
                eprintln!(
                    "实例 {} 已启动（pid {}），1Hz 事件流开始；回车或 Ctrl-C 结束",
                    v.id,
                    v.status.pid.unwrap_or(0)
                );
            } else {
                eprintln!(
                    "实例 {} 已启动（pid {}），1Hz 事件流开始；{} 秒后自动结束",
                    v.id,
                    v.status.pid.unwrap_or(0),
                    seconds
                );
            }
        }
    } else if !json {
        if seconds == 0 {
            eprintln!("实例 {} 已在运行，附着观察；回车或 Ctrl-C 结束", id);
        } else {
            eprintln!("实例 {} 已在运行，附着观察；{} 秒后自动结束", id, seconds);
        }
    }

    // 退出信号：仅交互模式（seconds=0）监听「回车 / stdin EOF」。
    // 定时模式若也监听 stdin，后台调用（stdin 关闭 / 重定向自 /dev/null）
    // 会把 EOF 当成回车，`--seconds` 形同虚设、一启动就退。
    let quit = Arc::new(AtomicBool::new(false));
    if seconds == 0 {
        let quit = Arc::clone(&quit);
        std::thread::spawn(move || {
            use std::io::Read;
            let mut one = [0u8; 1];
            let _ = std::io::stdin().read(&mut one);
            quit.store(true, Ordering::Relaxed);
        });
    }

    let id_owned = id.to_string();
    let sink = FnSink(move |events: Vec<AppEvent>| {
        for ev in events {
            if json {
                if let Ok(s) = serde_json::to_string(&ev) {
                    println!("{s}");
                }
                continue;
            }
            match &ev {
                AppEvent::Metrics { sample } if sample.id == id_owned => {
                    println!(
                        "{}  ↑ {:>10}  ↓ {:>10}  rtt {:<8} [{}]",
                        stamp(sample.tick.at_ms),
                        rate_text(sample.rate.tx_bps),
                        rate_text(sample.rate.rx_bps),
                        sample
                            .avg_latency_ms
                            .map(|v| format!("{v:.1}ms"))
                            .unwrap_or_else(|| "—".to_string()),
                        traffic_source_label(sample.traffic_source),
                    );
                }
                AppEvent::Topology { id: tid, diff } if tid == &id_owned => {
                    println!(
                        "{}  拓扑 在线={} p2p={} relay={} 未知={} +{} -{}",
                        stamp(now_ms()),
                        diff.online,
                        diff.p2p,
                        diff.relay,
                        diff.unknown,
                        diff.upserts.len(),
                        diff.removed.len()
                    );
                }
                AppEvent::Instance { view } if view.id == id_owned => {
                    println!(
                        "{}  状态 {} / {}",
                        stamp(now_ms()),
                        view.state_label,
                        view.health_label
                    );
                }
                AppEvent::Fault { id: fid, error } if fid == &id_owned => {
                    println!("{}  故障 {} {}", stamp(now_ms()), error.code, error.message);
                }
                _ => {}
            }
        }
    });

    let mut collector = Collector::start(Arc::clone(&backend), sink).map_err(|e| e.to_string())?;

    // seconds=0：一直跑到回车 / stdin 关闭；否则跑到点。
    let deadline = if seconds == 0 {
        None
    } else {
        Some(std::time::Instant::now() + Duration::from_secs(seconds))
    };
    while !quit.load(Ordering::Relaxed) {
        if let Some(d) = deadline {
            if std::time::Instant::now() >= d {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    collector.stop();

    // 正常收尾：把这里启动的实例停掉。附着模式下进程不归这个 Backend
    // 管，stop 会报 NotRunning——那不是错误，忽略即可。
    if started_here {
        if let Err(e) = backend.stop_instance(id) {
            eprintln!("停止实例失败：{} {}", e.code, e.message);
        }
    }

    let st = collector.stats();
    if json {
        let _ = print_json(&serde_json::json!({
            "ticks": st.ticks,
            "batches": st.batches,
            "events": st.events_emitted,
            "poll_errors": st.poll_errors,
        }));
    } else {
        eprintln!(
            "\n采样 {} 次，合并成 {} 批（{} 条事件），轮次异常 {} 次",
            st.ticks, st.batches, st.events_emitted, st.poll_errors
        );
    }
    Ok(())
}

/// 单个方向的速率文案。`human_rate` 取的是双向上界的单位，直接用它格式单值
/// 会出现「↑ 0.4」这种缺单位的输出。
fn rate_text(bps: u64) -> String {
    let v = bps as f64;
    if v >= 1024.0 * 1024.0 {
        format!("{:.2} MiB/s", v / (1024.0 * 1024.0))
    } else if v >= 1024.0 {
        format!("{:.1} KiB/s", v / 1024.0)
    } else {
        format!("{bps} B/s")
    }
}

fn traffic_source_label(src: bin_instance::TrafficSource) -> &'static str {
    match src {
        bin_instance::TrafficSource::Stats => "内核计数器",
        bin_instance::TrafficSource::PeerFallback => "链路估算",
        bin_instance::TrafficSource::None => "无数据",
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `HH:MM:SSZ`（**UTC**）。
///
/// 刻意不用本地时区：std 没有跨平台的 localtime，猜环境变量 TZ 在 Windows 上
/// 必然错。界面侧由浏览器换算成本地时间；CLI 输出统一 UTC 并标 `Z`，
/// 与日志文件里的 ISO 串同源，不会出现「CLI 说 12:00、日志说 04:00」的对不上。
fn stamp(at_ms: u64) -> String {
    let secs = (at_ms / 1000) as i64;
    let sod = secs.rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}Z",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}
