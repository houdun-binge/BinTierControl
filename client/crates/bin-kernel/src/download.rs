//! 内核在线下载：GitHub Releases 发现 + `curl.exe` 下载 + `tar.exe` 解压。
//!
//! 为什么是外部命令而不是 HTTP/zip crate：本仓测试与 `build-msvc.sh` 都跑在
//! **没有 C 编译器** 的环境（`x86_64-pc-windows-gnu` + cargo-xwin），`ring` /
//! `zlib-rs` / `cc-rs` 一族会直接把离线构建打断。Windows 10 1803+ 自带
//! `curl.exe` 与 `tar.exe`（bsdtar，可解 zip），零新依赖、零 C 编译。
//!
//! 代理：`curl.exe` 认 `HTTPS_PROXY` 境变量，**不读** Windows 系统代理。
//! 所以这里先从环境变量 / 注册表探测系统代理，有就显式 `-x` 传给 curl——
//! 否则国内用户直连 GitHub 会挂。
//!
//! 目录来源两级：
//! 1. GitHub API（精确资产名/体积）——未认证限流 60 /时；
//! 2. Atom feed（`releases.atom`，不限流）——只有 tag，资产名按官方命名规则构造。
//! 再加 10 分钟磁盘缓存，普通用户一个会话里碰不到限流。

use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use bin_config::KernelChannel;
use serde::{Deserialize, Serialize};

use crate::error::{KernelError, Result};
use crate::store::{detect_version, KernelInstall, KernelStore};
use crate::version::KernelVersion;

/// EasyTier 官方 releases API。`per_page=30` 覆盖近几个大版本足够。
pub const RELEASES_API: &str =
    "https://api.github.com/repos/EasyTier/EasyTier/releases?per_page=30";

/// Atom feed：不限流的目录兜底。条目有 tag / 发布时间，无资产清单。
pub const RELEASES_ATOM: &str = "https://github.com/EasyTier/EasyTier/releases.atom";

/// 只认这个资产名模式：`easytier-windows-x86_64-vX.Y.Z.zip`。
/// 一 release 里还有 arm64 / i686 / apk / gui / web-dashboard，全部跳过。
const ASSET_PREFIX: &str = "easytier-windows-x86_64-";

/// 解压目录里官方包的固定布局：`easytier-windows-x86_64/easytier-core.exe` 。
const CORE_BIN: &str = "easytier-core.exe";
const CLI_BIN: &str = "easytier-cli.exe";

/// 目录磁盘缓存有效期（秒）。
const CATALOG_TTL_SECS: u64 = 600;

// ---------------------------------------------------------------------------
// 远端条目
// ---------------------------------------------------------------------------

/// 远端可下载的一个内核版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteKernel {
    pub version: KernelVersion,
    pub channel: KernelChannel,
    /// GitHub tag，如 `v2.6.4`。保留原样便于跳转 release 页。
    pub tag: String,
    pub published_at: String,
    pub asset_name: String,
    pub asset_size: u64,
    pub download_url: String,
    pub html_url: String,
}

// ---------------------------------------------------------------------------
// GitHub API 应（只取用得到的字段，其余忽略）
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    published_at: String,
    html_url: String,
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

// ---------------------------------------------------------------------------
// 对外入口
// ---------------------------------------------------------------------------

/// 取远端可下载列表（按版本号降序）。只返回当前平台（windows-x86_64）的资产。
///
/// 顺序：磁盘缓存（10 分钟）→ GitHub API → Atom feed 底。
/// API 限流/失败不致命，Atom 一定能给出版本列表（体积字段可能为 0）。
pub fn fetch_catalog() -> Result<Vec<RemoteKernel>> {
    if let Some(list) = load_catalog_cache().map(retain_supported).filter(|l| !l.is_empty()) {
        return Ok(list);
    }

    let mut last_err: Option<KernelError> = None;
    let mut list = match http_get(RELEASES_API) {
        Ok(body) => match parse_catalog(&body) {
            Ok(l) => {
                let l = retain_supported(l);
                if l.is_empty() {
                    None
                } else {
                    Some(l)
                }
            }
            Err(e) => {
                last_err = Some(e);
                None
            }
        },
        Err(e) => {
            last_err = Some(e);
            None
        }
    };

    if list.is_none() {
        match http_get(RELEASES_ATOM) {
            Ok(body) => match parse_atom_catalog(&body) {
                Ok(l) => {
                    let l = retain_supported(l);
                    if !l.is_empty() {
                        list = Some(l);
                    }
                }
                Err(e) => last_err = Some(e),
            },
            Err(e) => last_err = Some(e),
        }
    }

    let list = list.ok_or_else(|| {
        last_err.unwrap_or_else(|| KernelError::Download {
            stage: "fetch-catalog",
            reason: "GitHub API 与 Atom feed 未返回可用版本".into(),
        })
    })?;

    save_catalog_cache(&list);
    Ok(list)
}

/// 下载解压后的二进制必须自称固定版本，且与请求版本一致。
fn verify_downloaded_version(detected: &KernelVersion, requested: &KernelVersion) -> Result<()> {
    if !detected.is_supported() {
        return Err(KernelError::UnsupportedVersion {
            found: detected.to_string(),
            required: crate::REQUIRED_KERNEL_VERSION,
        });
    }
    if detected != requested {
        return Err(KernelError::Download {
            stage: "verify",
            reason: format!("下载的内核实际版本 {detected} 与请求版本 {requested} 不一致"),
        });
    }
    Ok(())
}

/// 客户端只提供固定版本（2.7.1）的下载。
///
/// 2.7.1 在 GitHub 上被标成预发布，但它是产品基线，统一按 stable 展示，
/// 避免 UI 出现「预发布」警告。
fn retain_supported(mut list: Vec<RemoteKernel>) -> Vec<RemoteKernel> {
    list.retain_mut(|r| {
        if r.version.is_supported() {
            r.channel = KernelChannel::Stable;
            true
        } else {
            false
        }
    });
    list
}

/// 解析 releases API 的 JSON 响应。纯函数，方便单测喂 fixture。
pub fn parse_catalog(body: &str) -> Result<Vec<RemoteKernel>> {
    let releases: Vec<GhRelease> = serde_json::from_str(body).map_err(|e| KernelError::Download {
        stage: "parse-catalog",
        reason: format!("GitHub releases JSON 解析失败: {e}"),
    })?;

    let mut out = Vec::new();
    for rel in releases {
        let Some(asset) = rel
            .assets
            .iter()
            .find(|a| a.name.starts_with(ASSET_PREFIX) && a.name.ends_with(".zip"))
        else {
            continue;
        };
        // 无版本号的 tag（nightly 之类）进不了 `KernelVersion` 的数字段语义，
        // 装进目录也没法被实例引用，直接跳过。
        let tag = rel.tag_name.trim().to_string();
        let ver_text = tag.trim_start_matches('v');
        let Ok(version) = KernelVersion::parse(ver_text) else {
            continue;
        };
        let channel = if rel.prerelease || tag.contains("rc") || tag.contains("beta") {
            KernelChannel::Prerelease
        } else {
            KernelChannel::Stable
        };
        out.push(RemoteKernel {
            version,
            channel,
            tag,
            published_at: rel.published_at,
            asset_name: asset.name.clone(),
            asset_size: asset.size,
            download_url: asset.browser_download_url.clone(),
            html_url: rel.html_url,
        });
    }
    out.sort_by(|a, b| b.version.cmp(&a.version));
    Ok(out)
}

/// 解析 `releases.atom`。只有 tag / 发布时间，资产名与下载 URL 官方命名规则构造。
///
/// 这是 API 限流时的兜底：版本列表仍然可用，只是 `asset_size` 为 0（UI 显示「—」）。
pub fn parse_atom_catalog(body: &str) -> Result<Vec<RemoteKernel>> {
    let mut out = Vec::new();
    for entry in split_atom_entries(body) {
        // link 是 `<link rel="alternate" ... href=".../tag/vX.Y.Z"/>`
        let Some(href) = atom_attr(&entry, "link", "href") else {
            continue;
        };
        let tag = href.rsplit('/').next().unwrap_or("").trim().to_string();
        let ver_text = tag.trim_start_matches('v');
        let Ok(version) = KernelVersion::parse(ver_text) else {
            continue; // nightly 等无语义版本
        };
        let published = atom_text(&entry, "updated").unwrap_or_default();
        let title = atom_text(&entry, "title").unwrap_or_default();
        let channel = if title.contains("Pre") || tag.contains("rc") || tag.contains("beta") {
            KernelChannel::Prerelease
        } else {
            KernelChannel::Stable
        };
        let asset_name = format!("{ASSET_PREFIX}{tag}.zip");
        let download_url = format!(
            "https://github.com/EasyTier/EasyTier/releases/download/{tag}/{asset_name}"
        );
        out.push(RemoteKernel {
            version,
            channel,
            tag: tag.clone(),
            published_at: published,
            asset_name,
            asset_size: 0,
            download_url,
            html_url: format!("https://github.com/EasyTier/EasyTier/releases/tag/{tag}"),
        });
    }
    out.sort_by(|a, b| b.version.cmp(&a.version));
    Ok(out)
}

/// 把 `<entry>...</entry>` 块切出来。Atom 无嵌套 entry，朴素切分够用。
fn split_atom_entries(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("<entry") {
        let Some(end) = rest[start..].find("</entry>") else {
            break;
        };
        out.push(rest[start..start + end + 8].to_string());
        rest = &rest[start + end + 8..];
    }
    out
}

/// 从 entry 块里取 `<tag ... attr="X" ...>` 的属性值。
fn atom_attr(entry: &str, tag: &str, attr: &str) -> Option<String> {
    let open = format!("<{tag}");
    let idx = entry.find(&open)?;
    let rest = &entry[idx..];
    let end = rest.find('>').unwrap_or(rest.len());
    let head = &rest[..end];
    if attr.is_empty() {
        return Some(String::new());
    }
    let key = format!("{attr}=\"");
    let a = head.find(&key)? + key.len();
    let b = head[a..].find('"')? + a;
    Some(head[a..b].to_string())
}

/// 取 `<title>文本</title>`（只看 entry 内第一处）。
fn atom_text(entry: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let a = entry.find(&open)? + open.len();
    let b = entry[a..].find(&close)? + a;
    Some(entry[a..b].trim().to_string())
}

// ---------------------------------------------------------------------------
// 目录磁盘缓存
// ---------------------------------------------------------------------------

fn catalog_cache_path() -> PathBuf {
    std::env::temp_dir().join("bintier-kernel-catalog.json")
}

fn load_catalog_cache() -> Option<Vec<RemoteKernel>> {
    let path = catalog_cache_path();
    let meta = std::fs::metadata(&path).ok()?;
    let modified = meta.modified().ok()?;
    let age = SystemTime::now().duration_since(modified).ok()?;
    if age.as_secs() > CATALOG_TTL_SECS {
        return None;
    }
    let body = std::fs::read_to_string(&path).ok()?;
    let raw: Vec<CachedKernel> = serde_json::from_str(&body).ok()?;
    let mut out = Vec::new();
    for c in raw {
        let Ok(version) = KernelVersion::parse(&c.version) else {
            continue;
        };
        out.push(RemoteKernel {
            version,
            channel: if c.channel == "prerelease" {
                KernelChannel::Prerelease
            } else {
                KernelChannel::Stable
            },
            tag: c.tag,
            published_at: c.published_at,
            asset_name: c.asset_name,
            asset_size: c.asset_size,
            download_url: c.download_url,
            html_url: c.html_url,
        });
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn save_catalog_cache(list: &[RemoteKernel]) {
    let cached: Vec<CachedKernel> = list
        .iter()
        .map(|r| CachedKernel {
            version: r.version.as_str().to_string(),
            channel: match r.channel {
                KernelChannel::Stable => "stable".into(),
                KernelChannel::Prerelease => "prerelease".into(),
            },
            tag: r.tag.clone(),
            published_at: r.published_at.clone(),
            asset_name: r.asset_name.clone(),
            asset_size: r.asset_size,
            download_url: r.download_url.clone(),
            html_url: r.html_url.clone(),
        })
        .collect();
    if let Ok(json) = serde_json::to_string(&cached) {
        let _ = std::fs::write(catalog_cache_path(), json);
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct CachedKernel {
    version: String,
    channel: String,
    tag: String,
    published_at: String,
    asset_name: String,
    asset_size: u64,
    download_url: String,
    html_url: String,
}

/// 下载进度回调负载。逐次回调（curl 每秒刷新数次），UI 节流自便。
#[derive(Debug, Clone, Serialize)]
pub struct KernelProgress {
    /// 阶段文案（「下载中…」/「解压中…」/「导入中…」）。
    pub stage: String,
    /// 已下载字节数（由百分比 × 总体积推得；总体积未知时为 0）。
    pub downloaded: u64,
    /// 总字节数（来自 releases 目录的 asset_size）；未知为 0。
    pub total: u64,
    /// 百分比 0.0–100.0（curl 自己算的，目录体积未知时 UI 靠它画条）。
    /// 速度 UI 自己用相邻回调差值算——`-#` 进度条不输出速度。
    pub percent: f64,
}

/// GUI 进程（`windows_subsystem = "windows"`）拉起控制台程序会弹黑窗——
/// curl / tar / reg 全是控制台子系统。一律压掉：不弹窗、不打扰前台。
#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_cmd: &mut Command) {}

/// 下载并安装指定远端内核。
///
/// 已装同版本时**覆盖重装**（用户点了「下载」就是明确意图，顺带当修复用）。
/// `progress` 报阶段与字节进度（见 [`KernelProgress`]），UI 显示进度条用。
pub fn download_and_install(
    store: &KernelStore,
    remote: &RemoteKernel,
    progress: &mut dyn FnMut(KernelProgress),
) -> Result<KernelInstall> {
    if !remote.version.is_supported() {
        return Err(KernelError::UnsupportedVersion {
            found: remote.version.to_string(),
            required: crate::REQUIRED_KERNEL_VERSION,
        });
    }
    let work = work_dir(&remote.version)?;

    progress(KernelProgress {
        stage: "下载中…".into(),
        downloaded: 0,
        total: remote.asset_size,
        percent: 0.0,
    });
    let zip_path = work.join(&remote.asset_name);
    http_download(&remote.download_url, &zip_path, remote.asset_size, progress)?;

    progress(KernelProgress {
        stage: "解压中…".into(),
        downloaded: 0,
        total: 0,
        percent: 0.0,
    });
    let extract_dir = work.join("extract");
    std::fs::create_dir_all(&extract_dir).map_err(|e| KernelError::io(&extract_dir, e))?;
    unzip(&zip_path, &extract_dir)?;

    // 官方包有一层 `easytier-windows-x86_64/` 目录；兼容两种布局。
    let bin_dir = find_bin_dir(&extract_dir)?;
    let core_src = bin_dir.join(CORE_BIN);
    let cli_src = bin_dir.join(CLI_BIN);
    if !core_src.is_file() || !cli_src.is_file() {
        return Err(KernelError::Download {
            stage: "extract",
            reason: format!(
                "解压结果缺少 {CORE_BIN} / {CLI_BIN}（目录 {}）",
                bin_dir.display()
            ),
        });
    }

    // 版本是唯一硬约束：不能相信目录/缓存里的版本标签，必须问二进制自己。
    // 在删除旧安装之前完成，避免下载到错误版本后把可用的 2.7.1 弄丢。
    let detected = detect_version(&core_src)?;
    verify_downloaded_version(&detected, &remote.version)?;

    // 覆盖重装：先清掉旧目录，否则 import_inner 会以 "already installed" 拒绝。
    let dest = store.dir_for(&remote.version);
    if dest.exists() {
        std::fs::remove_dir_all(&dest).map_err(|e| KernelError::io(&dest, e))?;
    }

    progress(KernelProgress {
        stage: "导入中…".into(),
        downloaded: 0,
        total: 0,
        percent: 0.0,
    });
    let install = store.import_downloaded(&remote.version, remote.channel, &core_src, &cli_src)?;

    // 清理临时目录。失败不影响结果——垃圾留在 %TEMP% 手动清。
    let _ = std::fs::remove_dir_all(&work);

    Ok(install)
}

// ---------------------------------------------------------------------------
// HTTP（curl.exe）
// ---------------------------------------------------------------------------

fn curl_base() -> Command {
    let mut cmd = Command::new("curl.exe");
    // 注意：这里**不**带 `-s`——`-s` 会连进度模板一起关掉。静默需求（catalog
    // 抓取）在 http_get 里单独加。`-S` 保证出错信息照常输出。
    // GitHub API 没有 User-Agent 会 403。
    // 超时与速度闸：连不上 20s 就断、整次传输 10 分钟封顶、连续 30s 低于
    // 1KB/s 视为死链 —— 没有这几条时卡在一个半死的连接上会永久挂住，
    // 界面上的表现就是「点下载没反应」。
    cmd.args([
        "-S",
        "-L",
        "--fail",
        "--retry",
        "2",
        "--retry-delay",
        "1",
        "--connect-timeout",
        "20",
        "--max-time",
        "600",
        "--speed-limit",
        "1024",
        "--speed-time",
        "30",
    ]);
    cmd.args(["-H", "User-Agent: BinTierControl/1.0"]);
    cmd.args(["-H", "Accept: application/vnd.github+json"]);
    // 可选 token：设置 GITHUB_TOKEN 后限流从 60/时 提到 5000/时。
    if let Ok(token) = std::env::var("GITHUB_TOKEN") {
        let t = token.trim();
        if !t.is_empty() {
            cmd.arg("-H");
            cmd.arg(format!("Authorization: Bearer {t}"));
        }
    }
    if let Some(proxy) = system_proxy() {
        cmd.arg("-x");
        cmd.arg(&proxy);
    }
    cmd
}

/// GET 到内存（catalog 用）。响应体是 JSON/XML，几十 KB。
fn http_get(url: &str) -> Result<String> {
    let mut cmd = curl_base();
    cmd.arg("-sS").arg(url);
    hide_window(&mut cmd);
    let out = cmd.output().map_err(|e| KernelError::Download {
            stage: "fetch-catalog",
            reason: format!("curl.exe 启动失败: {e}"),
        })?;
    if !out.status.success() {
        return Err(KernelError::Download {
            stage: "fetch-catalog",
            reason: format!(
                "curl 退出码 {}：{}",
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        });
    }
    String::from_utf8(out.stdout).map_err(|e| KernelError::Download {
        stage: "fetch-catalog",
        reason: format!("响应不是 UTF-8: {e}"),
    })
}

/// GET 到文件（资产下载用）。32MB 量级，直接落盘，边下边报进度。
///
/// 进度原理：curl `-#` 进度条把 `xx.x%` 写到 stderr（实测 Windows 自带的
/// curl 8.x **裁剪掉了** `--progress-template`，`-#` 是唯一可靠的流式进度）。
/// 这里逐行读 stderr 解析百分比，换算成字节数回调。
/// 目录体积未知（Atom 兜底）时 `total` 为 0，UI 靠回调里的 percent 画条。
fn http_download(
    url: &str,
    dest: &Path,
    total: u64,
    progress: &mut dyn FnMut(KernelProgress),
) -> Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| KernelError::io(parent, e))?;
    }

    // 第一次按系统 DNS 走；失败（典型是被污染到假 IP，TCP 连上了但永远没数据）
    // 时再试一次 IPv4 优先 —— 国内不少网络里 github.com 的 A 记录会解析到
    // 一个黑洞地址，而 releases 资产实际可用的 CDN 只走 IPv4。
    let attempts: [&[&str]; 2] = [&[], &["-4"]];
    let mut last: Option<String> = None;

    for (i, extra) in attempts.iter().enumerate() {
        if i > 0 {
            progress(KernelProgress {
                stage: "重试下载…".into(),
                downloaded: 0,
                total,
                percent: 0.0,
            });
        }
        let mut cmd = curl_base();
        cmd.arg("-#");
        for a in *extra {
            cmd.arg(a);
        }
        cmd.arg("-o").arg(dest).arg(url);
        hide_window(&mut cmd);

        let (status, stderr_text) =
            run_curl_with_progress(&mut cmd, total, progress).map_err(|e| {
                KernelError::Download {
                    stage: "download",
                    reason: format!("curl.exe 启动失败: {e}"),
                }
            })?;
        if status.success() && dest.is_file() {
            return Ok(());
        }
        last = Some(format!(
            "curl 退出码 {}：{}",
            status.code().unwrap_or(-1),
            stderr_text.trim()
        ));
        // 半截文件必须清掉，否则第二轮会拿旧字节续写出一个坏 zip。
        let _ = std::fs::remove_file(dest);
    }

    Err(KernelError::Download {
        stage: "download",
        reason: last.unwrap_or_else(|| "curl 多次尝试均失败".to_string()),
    })
}

/// 跑 curl，边读 stderr 边解析 `-#` 进度条的百分比。返回退出码和错误信息。
///
/// 进度条刷新用 `\r` 不换行，收尾才有 `\n`——所以按块读字节、按 `\r`/`\n`
/// 双分隔符切行。`xx.x%` 行换算成字节数回调；其余行（curl 的报错）攒进
/// errbuf 供失败时展示。
fn run_curl_with_progress(
    cmd: &mut Command,
    total: u64,
    progress: &mut dyn FnMut(KernelProgress),
) -> std::io::Result<(std::process::ExitStatus, String)> {
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let stderr = child.stderr.take().expect("stderr was just piped");
    let mut reader = BufReader::new(stderr);

    let mut last_pct = -1.0f64;
    let mut errbuf = String::new();
    let mut carry = String::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        carry.push_str(&String::from_utf8_lossy(&buf[..n]));
        while let Some(pos) = carry.find(['\r', '\n']) {
            let fragment = carry[..pos].trim().to_owned();
            let rest = carry[pos + 1..].to_owned();
            carry = rest;
            match pct_of_fragment(&fragment) {
                Some(pct) => {
                    if pct > last_pct {
                        last_pct = pct;
                        progress(KernelProgress {
                            stage: "下载中…".into(),
                            downloaded: (pct / 100.0 * total as f64) as u64,
                            total,
                            percent: pct,
                        });
                    }
                }
                None => {
                    // 进度条的装饰行（`#=#=#`）和真错误混在一起；错误以 curl: 开头。
                    if fragment.starts_with("curl:") || !fragment.starts_with('#') {
                        errbuf.push_str(&fragment);
                        errbuf.push('\n');
                    }
                }
            }
        }
    }
    let status = child.wait()?;
    Ok((status, errbuf))
}

/// 从进度条行 `… 34.5%` 里抠出百分比。非百分比行返回 None。
fn pct_of_fragment(fragment: &str) -> Option<f64> {
    let frag = fragment.trim();
    let rest = frag.strip_suffix('%')?;
    let token = rest.split_whitespace().next_back()?;
    token.parse::<f64>().ok().filter(|p| (0.0..=100.0).contains(p))
}

// ---------------------------------------------------------------------------
// 解压（tar.exe，Windows 10+ 自带 bsdtar，认 zip）
// ---------------------------------------------------------------------------

fn unzip(zip: &Path, dest: &Path) -> Result<()> {
    let mut cmd = Command::new("tar.exe");
    cmd.arg("-xf").arg(zip).arg("-C").arg(dest);
    hide_window(&mut cmd);
    let out = cmd.output().map_err(|e| KernelError::Download {
            stage: "extract",
            reason: format!("tar.exe 启动失败: {e}"),
        })?;
    if !out.status.success() {
        return Err(KernelError::Download {
            stage: "extract",
            reason: format!(
                "tar 退出码 {}：{}",
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        });
    }
    Ok(())
}

/// 找到包含 core/cli 的目录：可能是解压根，也可能在唯一的子目录里。
fn find_bin_dir(root: &Path) -> Result<PathBuf> {
    if root.join(CORE_BIN).is_file() && root.join(CLI_BIN).is_file() {
        return Ok(root.to_path_buf());
    }
    let entries = std::fs::read_dir(root).map_err(|e| KernelError::io(root, e))?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if dir.is_dir() && dir.join(CORE_BIN).is_file() && dir.join(CLI_BIN).is_file() {
            return Ok(dir);
        }
    }
    Err(KernelError::Download {
        stage: "extract",
        reason: format!(
            "解压目录下找不到 {CORE_BIN} + {CLI_BIN}：{}",
            root.display()
        ),
    })
}

// ---------------------------------------------------------------------------
// 统代理探测
// ---------------------------------------------------------------------------

/// 返回 curl `-x` 参数。优先环境变量，其次 Windows 注册表（IE/系统代理）。
fn system_proxy() -> Option<String> {
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    windows_ie_proxy()
}

/// 读 `HKCU\...\Internet Settings`。
///
/// Windows 上 `ProxyServer` 的值**即使关掉代理也会留着**（用户或代理软件只把
/// `ProxyEnable` 置 0）。只读 ProxyServer 会把一条已失效的代理硬塞给 curl，
/// 于是所有请求都连不上 —— 之前就是这样把「在线下载内核」全打挂的。
/// 所以必须先看 `ProxyEnable`，再确认代理端口真的在监听。
#[cfg(windows)]
fn windows_ie_proxy() -> Option<String> {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";

    // 1) 系统代理关着 = 没有代理，ProxyServer 只是残留值。
    let enabled = reg_query(key, "ProxyEnable")
        .and_then(|v| v.trim().to_string().parse::<u32>().ok())
        .map(|v| v != 0)
        .unwrap_or(false);
    if !enabled {
        return None;
    }

    let raw = reg_query(key, "ProxyServer")?;
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    // 优先 https 段；没有就整串（裸 host:port）。
    let picked = raw
        .split(';')
        .find_map(|seg| {
            let (k, v) = seg.split_once('=')?;
            k.trim()
                .eq_ignore_ascii_case("https")
                .then(|| v.trim().to_string())
        })
        .unwrap_or_else(|| {
            raw.trim_start_matches("http=")
                .trim_start_matches("https=")
                .to_string()
        });
    if picked.is_empty() {
        return None;
    }
    let with_scheme = if picked.contains("://") {
        picked
    } else {
        format!("http://{picked}")
    };
    // 2) 端口没人监听 = 代理软件没开，宁可直连也不要连一个死端口。
    if !proxy_reachable(&with_scheme) {
        return None;
    }
    Some(with_scheme)
}

/// 代理主机:端口是否真的能建连（150ms 超时，探测失败按不可用处理）。
#[cfg(windows)]
fn proxy_reachable(proxy: &str) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;

    let hostport = proxy
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let Some((host, port)) = hostport.rsplit_once(':') else {
        return false;
    };
    let Ok(port) = port.trim().parse::<u16>() else {
        return false;
    };
    let mut addrs = match (host.trim_matches(['[', ']']), port).to_socket_addrs() {
        Ok(a) => a,
        Err(_) => return false,
    };
    matches!(
        addrs.next(),
        Some(addr) if TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok()
    )
}

/// 读一个 REG_SZ / REG_DWORD 值（`reg query` 的原始后半段）。
#[cfg(windows)]
fn reg_query(key: &str, value: &str) -> Option<String> {
    let mut cmd = Command::new("reg");
    cmd.args(["query", key, "/v", value]);
    hide_window(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    // 行形如 `    ProxyEnable    REG_DWORD    0x0` / `    ProxyServer    REG_SZ    127.0.0.1:7890`
    text.lines()
        .find(|l| l.trim_start().starts_with(value))
        .and_then(|l| {
            let parts: Vec<&str> = l.split_whitespace().collect();
            (parts.len() > 2).then(|| parts[2..].join(" "))
        })
}

#[cfg(not(windows))]
fn windows_ie_proxy() -> Option<String> {
    None
}

// ---------------------------------------------------------------------------
// 临时目录
// ---------------------------------------------------------------------------

fn work_dir(version: &KernelVersion) -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "bintier-dl-{}-{}",
        std::process::id(),
        version.as_str().replace('.', "_")
    ));
    // 每次下载前重置，避免上次失败的半截 zip 干扰。
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| KernelError::io(&dir, e))?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| KernelError::io(&dir, e))?;
    Ok(dir)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"[
      {
        "tag_name": "nightly",
        "published_at": "2026-10-14T00:00:00Z",
        "html_url": "https://github.com/EasyTier/EasyTier/releases/tag/nightly",
        "prerelease": true,
        "assets": [
          {"name": "easytier-windows-x86_64-v2.7.1.zip", "size": 1, "browser_download_url": "https://example.com/n.zip"}
        ]
      },
      {
        "tag_name": "v2.7.1",
        "published_at": "2026-11-16T00:00:00Z",
        "html_url": "https://github.com/EasyTier/EasyTier/releases/tag/v2.7.1",
        "prerelease": true,
        "assets": [
          {"name": "easytier-freebsd-13.2-x86_64-v2.7.1.zip", "size": 2, "browser_download_url": "https://example.com/f.zip"},
          {"name": "easytier-windows-x86_64-v2.7.1.zip", "size": 32657720, "browser_download_url": "https://example.com/w271.zip"},
          {"name": "easytier-gui_2.7.1_x64-setup.exe", "size": 3, "browser_download_url": "https://example.com/g.exe"}
        ]
      },
      {
        "tag_name": "v2.6.4",
        "published_at": "2026-05-12T00:00:00Z",
        "html_url": "https://github.com/EasyTier/EasyTier/releases/tag/v2.6.4",
        "prerelease": false,
        "assets": [
          {"name": "easytier-windows-x86_64-v2.6.4.zip", "size": 32657720, "browser_download_url": "https://example.com/w264.zip"}
        ]
      },
      {
        "tag_name": "v2.6.3",
        "published_at": "2026-05-02T00:00:00Z",
        "html_url": "https://github.com/EasyTier/EasyTier/releases/tag/v2.6.3",
        "prerelease": false,
        "assets": []
      }
    ]"#;

    const ATOM_FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>tag:github.com,2008:Repository/698328708/nightly</id>
    <updated>2026-12-05T20:23:21Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/EasyTier/EasyTier/releases/tag/nightly"/>
    <title>Nightly</title>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/698328708/v2.7.1</id>
    <updated>2026-11-16T08:00:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/EasyTier/EasyTier/releases/tag/v2.7.1"/>
    <title>v2.7.1</title>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/698328708/v2.6.4</id>
    <updated>2026-05-12T08:00:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/EasyTier/EasyTier/releases/tag/v2.6.4"/>
    <title>v2.6.4</title>
  </entry>
</feed>"#;

    #[test]
    fn catalog_keeps_only_windows_x86_64_with_semver_tags() {
        let list = parse_catalog(FIXTURE).unwrap();
        // nightly / 无资产 / 非 windows 的全部滤掉，只剩 2.7.1 + 2.6.4。
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].version.as_str(), "2.7.1");
        assert_eq!(list[0].tag, "v2.7.1");
        assert_eq!(list[0].channel, KernelChannel::Prerelease);
        assert_eq!(list[0].asset_name, "easytier-windows-x86_64-v2.7.1.zip");
        assert_eq!(list[1].version.as_str(), "2.6.4");
        assert_eq!(list[1].channel, KernelChannel::Stable);
        assert_eq!(list[1].asset_size, 32657720);
    }

    #[test]
    fn catalog_sorted_by_version_desc() {
        let list = parse_catalog(FIXTURE).unwrap();
        assert!(list[0].version > list[1].version);
    }

    #[test]
    fn downloaded_binary_must_match_requested_version() {
        let required = KernelVersion::parse("2.7.1").unwrap();
        assert!(verify_downloaded_version(&required, &required).is_ok());

        let old = KernelVersion::parse("2.6.4").unwrap();
        assert!(matches!(
            verify_downloaded_version(&old, &required),
            Err(KernelError::UnsupportedVersion { .. })
        ));

        let other_request = KernelVersion::parse("2.7.2").unwrap();
        assert!(matches!(
            verify_downloaded_version(&required, &other_request),
            Err(KernelError::Download { stage: "verify", .. })
        ));
        assert!(matches!(
            verify_downloaded_version(&other_request, &required),
            Err(KernelError::UnsupportedVersion { .. })
        ));
    }

    #[test]
    fn catalog_offers_only_supported_version() {
        let list = retain_supported(parse_catalog(FIXTURE).unwrap());
        assert_eq!(list.len(), 1, "2.6.4 必须被过滤");
        assert_eq!(list[0].version.as_str(), "2.7.1");
        assert_eq!(
            list[0].channel,
            KernelChannel::Stable,
            "固定版本按 stable 展示"
        );

        let atom = retain_supported(parse_atom_catalog(ATOM_FIXTURE).unwrap());
        assert_eq!(atom.len(), 1);
        assert!(atom[0].version.is_supported());
    }

    #[test]
    fn catalog_rejects_garbage_json() {
        assert!(parse_catalog("not json").is_err());
        assert!(parse_catalog("[]").unwrap().is_empty());
    }

    #[test]
    fn atom_catalog_constructs_asset_urls() {
        let list = parse_atom_catalog(ATOM_FIXTURE).unwrap();
        assert_eq!(list.len(), 2, "nightly 无语义版本要跳过");
        assert_eq!(list[0].version.as_str(), "2.7.1");
        assert_eq!(list[0].tag, "v2.7.1");
        assert_eq!(list[0].asset_size, 0, "atom 不给体积");
        assert_eq!(
            list[0].download_url,
            "https://github.com/EasyTier/EasyTier/releases/download/v2.7.1/easytier-windows-x86_64-v2.7.1.zip"
        );
        assert_eq!(list[1].version.as_str(), "2.6.4");
        assert_eq!(list[1].channel, KernelChannel::Stable);
        assert_eq!(list[1].published_at, "2026-05-12T08:00:00Z");
    }

    #[test]
    fn find_bin_dir_walks_into_wrapper() {
        let root = std::env::temp_dir().join(format!("bintier-fbd-{}", std::process::id()));
        let inner = root.join("easytier-windows-x86_64");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join(CORE_BIN), b"c").unwrap();
        std::fs::write(inner.join(CLI_BIN), b"l").unwrap();

        let got = find_bin_dir(&root).unwrap();
        assert_eq!(got, inner);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn parse_version_from_tag_strips_v() {
        // 间接验证：tag `v2.6.4` 进 KernelVersion。
        let ok = KernelVersion::parse("2.6.4").unwrap();
        assert_eq!(ok.as_str(), "2.6.4");
        assert!(KernelVersion::parse("nightly").is_err());
    }

    /// `-#` 进度条行的百分比解析：裸百分比、`\r` 残留、装饰行、错误行。
    #[test]
    fn pct_of_fragment_parses_progress_bar_lines() {
        assert_eq!(pct_of_fragment("                                                    34.5%"), Some(34.5));
        assert_eq!(pct_of_fragment("0.2%"), Some(0.2));
        assert_eq!(pct_of_fragment("####                                   100.0%"), Some(100.0));
        // 装饰行 / 错误行 / 空行 → None（错误行由调用方进 errbuf）。
        assert_eq!(pct_of_fragment("#=#=#"), None);
        assert_eq!(pct_of_fragment("##O#-#"), None);
        assert_eq!(pct_of_fragment("curl: (22) The requested URL returned error: 404"), None);
        assert_eq!(pct_of_fragment(""), None);
        // 混入非百分比尾巴的行不能误判。
        assert_eq!(pct_of_fragment("0.3%32657720"), None);
        assert_eq!(pct_of_fragment("abc 150.0%"), None, "超出 100% 的一律不认");
    }

    /// 真网 E2E：拉目录 + 下载固定版本 2.7.1。默认 ignore，本地手动跑：
    /// `cargo test -p bin-kernel -- --ignored download_e2e`
    #[test]
    #[ignore = "requires network + curl.exe + tar.exe"]
    fn download_e2e_fetch_and_install() {
        let list = fetch_catalog().expect("catalog fetch");
        assert_eq!(list.len(), 1, "catalog must only offer 2.7.1");
        let pick = list
            .iter()
            .find(|r| r.version.is_supported())
            .expect("2.7.1 must be in catalog");

        let root = std::env::temp_dir().join(format!("bintier-dl-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let store = KernelStore::new(&root);

        let mut stages = Vec::new();
        let install =
            download_and_install(&store, pick, &mut |p: KernelProgress| stages.push(p.stage))
                .expect("download_and_install");
        assert_eq!(install.manifest.origin, crate::manifest::Origin::Downloaded);
        assert!(install.core_path().is_file());
        assert!(install.cli_path().is_file());
        // 伴生库至少要有一个（wintun.dll / Packet.dll）。
        assert!(!install.manifest.companions.is_empty(), "companions must be copied");
        assert!(stages.iter().any(|s| s.contains("下载")));
        assert!(stages.iter().any(|s| s.contains("解压")));
        assert!(stages.iter().any(|s| s.contains("导入")));

        let _ = std::fs::remove_dir_all(root);
    }
}