<div align="center">

# BinTierControl

**基于 EasyTier 2.7.1 的中心化组网控制、运维与桌面 / Android 接入平台**

把服务器、密钥与组网配置留在中心，让客户端只需登录、进房与组网。

[![Version](https://img.shields.io/badge/version-b1.0.0-2563eb?style=flat-square)](https://github.com/houdun-binge/BinTierControl/releases)
[![EasyTier](https://img.shields.io/badge/EasyTier-2.7.1-2563eb?style=flat-square)](https://github.com/EasyTier/EasyTier)
[![Desktop](https://img.shields.io/badge/desktop-Windows%2010%20%7C%2011-0078d4?style=flat-square&logo=windows11&logoColor=white)](#版本与兼容性)
[![Android](https://img.shields.io/badge/android-8.0%2B%20arm64-3b82f6?style=flat-square&logo=android&logoColor=white)](#版本与兼容性)
[![Rust](https://img.shields.io/badge/Rust-stable-ce422b?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Tauri-2-24c8db?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app/)
[![React](https://img.shields.io/badge/React-18%20%2F%2019-149eca?style=flat-square&logo=react&logoColor=white)](https://react.dev/)
[![License](https://img.shields.io/badge/license-Apache--2.0-475569?style=flat-square)](https://github.com/houdun-binge/BinTierControl/blob/master/LICENSE)

**在线体验：** [打开 BinTierControl 后台管理演示站 →](https://bintiercontrol.wenwu.me/)

[快速开始](#快速开始) · [核心能力](#核心能力) · [界面预览](#界面预览) · [系统架构](#系统架构) · [一键部署](#linux-服务端一键部署) · [Wiki](https://github.com/houdun-binge/BinTierControl/wiki) · [Issues](https://github.com/houdun-binge/BinTierControl/issues)

</div>

---

> [!IMPORTANT]
> **自行编译客户端必读：`BINTIER_CENTER_SERVER`**
>
> 编译 BinTierControl 客户端前，必须通过环境变量 `BINTIER_CENTER_SERVER` 填写**中心服务器地址**——中心业务控制面 `control-api` 的 HTTP(S) API 入口，格式为 `http(s)://host[:port]`：
>
> - **生产环境**：填写客户端可访问的 HTTPS 域名，例如 `https://center.example.com`；
> - **直连部署**：可填写 `http://<服务器IP>:18080`，并限制端口暴露范围；
> - **本地开发**：仅当中心与客户端同机时才可填 `http://127.0.0.1:18080`，**不要**在分发给其他机器的客户端中保留该回环地址；
> - **不要填**：`udp://...:22020`（EasyTier 配置服务地址）或 EasyTier 服务器节点地址；不能带 `/api` 等路径、查询参数、`#` 片段或令牌；
> - **编译期绑定**：地址写入客户端二进制，运行时不可修改，界面中也没有更换中心的入口；更换中心地址必须重新编译客户端；
> - **失败行为**：未设置或格式非法时，客户端编译直接失败。`cargo test --workspace`、Tauri 桌面壳与 Android 构建都会校验该变量。

---

## 本页导航

| 快速了解 | 使用与部署 | 开发与参考 |
| --- | --- | --- |
| [项目简介](#项目简介) · [界面预览](#界面预览) · [核心能力](#核心能力) · [版本与兼容性](#版本与兼容性) | [快速开始](#快速开始) · [Linux 服务端一键部署](#linux-服务端一键部署) · [最小可用组网流程](#最小可用组网流程) · [安全与隐私边界](#安全与隐私边界) | [系统架构](#系统架构) · [构建与测试](#构建与测试) · [已知边界](#已知边界) · [文档导航](#文档导航) · [参与与许可](#参与与许可) |

## 项目简介

**BinTierControl** 是一个中心化的 EasyTier 组网管理平台，由 Rust 业务控制面、受管中继网关、React 管理中心、Windows 桌面客户端与 Android 客户端组成。平台将网络配置、节点选择、邀请审批、会话与权限收口到中心，客户端只使用中心下发或托管的配置完成组网。

> BinTierControl is a centralized control plane, admin console, Windows desktop client, and Android client for EasyTier 2.7.1 networking. Network endpoints, keys, and peer configuration stay under central management and are never exposed in the client UI.

### 设计原则

| 原则 | 含义 |
| --- | --- |
| **中心统一配置** | 服务器组、网段、入口与网络密钥由中心生成和下发，客户端不提供手动服务器、对等入口或公网节点扫描 |
| **最小暴露面** | 服务器地址、网络密钥、peer URL、`machine_id`、令牌与 cookie 不进入客户端展示、通知、普通错误、日志、指标或审计 |
| **节点通过服务器组使用** | EasyTier 服务器节点不能由客户端单独选择，管理员通过服务器组将多个节点动态绑定到房间 |
| **严格内核准入** | 桌面端、Android 客户端与节点准入统一固定为 EasyTier **2.7.1**，其他版本一律拒绝 |
| **可运维与可审计** | 会话持久化、SSE 实时更新与轮询降级、限流、审计脱敏导出、备份恢复与令牌轮换均内建 |

## 界面预览

以下截图来自 `b1.0.0` 源码的演示数据，不包含真实服务器地址、网络密钥、设备标识或令牌。

### 管理中心

| 管理中心总览 | 全局组网模式 |
| --- | --- |
| ![管理中心总览](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-overview.png) | ![全局组网模式](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-global.png) |
| **总览**：在线设备、房间、在线成员与账号指标；在线成员整卡可点击下钻 | **全局**：统一设置 `P2P 优先` 或 `强制中继`，能力不足时锁定并说明原因 |
| **EasyTier 服务器节点** | **服务器组** |
| ![EasyTier 服务器节点](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-nodes.png) | ![服务器组](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-server-groups.png) |
| **节点**：登记、验证和管理 EasyTier 2.7.1 服务器节点，不混入用户设备 | **服务器组**：多个服务器节点组成可被房间动态绑定的逻辑集合 |
| **在线成员明细** | **房间详情** |
| ![在线成员明细](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-online-members.png) | ![房间详情](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-room-detail.png) |
| **在线成员**：按成员、账号、房间、系统或版本筛选，不展示虚拟地址 | **房间详情**：成员、固定地址、邀请码与只读管理边界 |
| **用户与等级** | **审计日志** |
| ![用户与等级](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-users.png) | ![审计日志](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-audit.png) |
| **用户**：账号状态、限时等级、房间上限、重置密码与会话管理 | **审计**：按时间、动作与操作者筛选，支持脱敏 CSV / JSONL 导出 |

### 桌面客户端

| 登录与注册门禁 | 网络概览 |
| --- | --- |
| ![客户端登录](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/client-login.png) | ![客户端网络概览](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/client-home.png) |
| **登录**：未登录不挂载主界面，支持记住登录状态与自动登录校验 | **概览**：登录不会自动组网，连接需显式进入已加入房间 |
| **房间与服务器组** | **房间成员详情** |
| ![客户端房间页](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/client-room.png) | ![客户端房间成员](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/client-room-members.png) |
| **房间**：选择中心可用服务器组创建或加入房间，进入后按需授权 TUN | **成员**：在线状态、系统、内核版本、最后在线、备注与固定虚拟 IP |

### Android 客户端

以下为 `android/design-preview` 的界面预览（演示数据，不代表真机实拍），不包含真实服务器地址、网络密钥、设备标识或令牌。正式 APK 在未登录时只显示登录门禁，不挂载主界面底部导航；具体行为以 Android 客户端说明为准。

| 登录与个人资料 | 房间与组网 |
| --- | --- |
| ![Android 登录预览](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-login.png) | ![Android 网络概览](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-home.png) |
| **登录门禁**：中心统一账号；仅保存 Android Keystore 加密令牌，不保存密码 | **概览**：登录不自动组网，进入已加入房间后才请求系统 VPN 授权 |
| ![Android 房间列表](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-rooms.png) | ![Android 房间详情](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-room-detail.png) |
| **房间**：选择中心服务器组创建或加入，管理邀请码、待确认申请与只读共享 | **房间详情**：系统、版本、最后在线、备注与固定虚拟 IP；当前设备受保护 |
| ![Android 联系人与共享](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-contacts.png) | ![Android 个人资料（深色）](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-profile-dark.png) |
| **联系人**：好友关系与按房间授权共享；不提供聊天或文件传输 | **个人资料**：等级有效期、房间余量、服务器组范围；支持浅色 / 深色主题 |

更多页面说明与操作步骤见 [管理中心使用指南](https://github.com/houdun-binge/BinTierControl/wiki/管理台使用指南)、[桌面客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南)、[Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南) 与 [快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始)。

## 核心能力

| 领域 | 能力 |
| --- | --- |
| 账号与会话 | 中心注册 / 登录、Argon2 密码哈希、共享 SQLite 限流、持久化会话、记住登录、单会话 / 全部会话下线、账号禁用与启用 |
| 房间 | 创建、加入、退出、重命名、删除、网络密钥轮换、一次性邀请码、审批、失败重试、历史与诊断 |
| 服务器组 | 登记并验证 EasyTier 2.7.1 服务器节点，组成服务器组；成员或启停变化立即刷新绑定房间，官方发布新修订后桌面端与 Android 自动有序重建并恢复（非无损热切换） |
| 用户等级 | 内置「普通 / Plus / Pro」及自定义等级；支持房间上限、单房成员上限、可用服务器组范围、限时等级到期自动回退 |
| 成员管理 | 系统 / 版本 / 最后在线 / 房主备注、固定虚拟 IP 校验与冲突处理、回收与脱敏审计 |
| Android 客户端 | Jetpack Compose 五栏底部导航、中心登录门禁、个人资料与等级权益、房间与邀请审批、联系人共享、设备管理、Android Keystore 记住登录、按需 `VpnService` + EasyTier 2.7.1 共享 TUN |
| 强制下线 | 吊销中心会话、关闭 SSE，并阻断官方配置服务在重新登录前的自动重连；普通 P2P 数据面的边界见下文 |
| 受管中继数据面 | `relay-gateway` 按房间计量、令牌桶限速、周期流量额度与超额阻断；默认关闭，需完成部署验证后开启 |
| 可观测性 | `x-request-id`、脱敏访问日志、健康 / 就绪探针、令牌保护 `/metrics`、审计 180 天分批清理与脱敏导出 |
| 实时更新 | 客户端订阅 `/api/client/events` SSE，断线退避并保留轮询降级；服务端跨实例转发会话撤销与变更提示 |
| 部署运维 | SQLite `VACUUM INTO` 在线备份、停机恢复、多实例共享 SQLite、主备网关租约与运维脚本 |

### 版本与兼容性

- 对外产品版本为 **`b1.0.0`**；Cargo、Tauri 与 npm 元数据使用 SemVer `1.0.0`；
- 桌面客户端固定使用 **EasyTier 2.7.1**，安装、导入和启动均执行版本检查；
- 房间统一使用 EasyTier 2.7.1 **标准加密模式**（`secure_mode=false`），不强制 Noise 独立握手；
- 控制面在登记、变更端点或重新启用服务器节点前，使用受控探针验证对端内核版本，仅精确 **2.7.1** 可通过；
- 桌面客户端当前支持 **Windows 10/11**；管理中心、控制面与中继网关可在支持 Rust、Node.js 与 SQLite 的环境运行；
- Android 客户端当前支持 **Android 8.0+（`arm64-v8a`）**，包名 `dev.bintier.control`；真实 APK 已通过按需 VPN 组网、共享 TUN 多房间绑定、动态配置恢复与成员计数刷新验收，剩余边界见下文；
- 应用更新源默认留空，未配置真实更新源时不会访问旧发布渠道。

## 系统架构

```text
                    ┌──────────────────────────────┐
                    │  web/control-web 管理中心     │
                    │  React 19 + Vite + Material 3 │
                    └──────────────┬───────────────┘
                                   │ HTTPS / 同源 /api
                                   ▼
┌────────────────┐  内部接口  ┌─────────────────────────────┐
│ easytier-web   │◄──────────►│ server/control-api          │
│ EasyTier 2.7.1 │            │ Rust / axum / SQLite        │
│ 官方控制面     │            │ 会话、房间、等级、审计、SSE │
└───────┬────────┘            └──────────────┬──────────────┘
        │ 共享 SQLite（WAL）                 │ 策略与路由
        │                                    ▼
        │                     ┌────────────────────────────┐
        │                     │ server/relay-gateway       │
        │                     │ 房间 TCP 中继、限速、额度  │
        │                     └────────────────────────────┘
        │ 配置同步 / 重连
        ▼
┌──────────────────────────────────────────────────────────┐
│ 桌面端 client/（Tauri 2 + React + Rust）+ Android 客户端  │
│ 登录门禁 → 房间 / 成员 → 按需 UAC / 系统 VPN → TUN       │
└──────────────────────────┬───────────────────────────────┘
                           │ EasyTier 2.7.1 / 标准加密模式
                           ▼
             中心下发的服务器组（多个 EasyTier 服务器节点）
```

| 组件 | 路径 | 职责 |
| --- | --- | --- |
| 官方中心 | 外部 `easytier-web` 2.7.1 | 用户、设备、房间与配置修订；与业务面共享 SQLite |
| 业务控制面 | `server/control-api` | 会话、限流、等级、服务器组、房间生命周期、审计、SSE、指标与强制下线 |
| 受管中继网关 | `server/relay-gateway` | 房间级 TCP 转发、令牌桶限速、周期流量账本、主备领导租约 |
| 管理中心 | `web/control-web` | 管理员运维、全局策略、节点与服务器组、用户等级、审计 |
| 桌面客户端 | `client/` | Tauri 2 桌面壳、React UI、登录门禁、按需提权与 Wintun 组网 |
| Android 客户端 | `android/` | Kotlin + Jetpack Compose、五栏底部导航、同一中心接口、按需 `VpnService` 与 EasyTier 2.7.1 原生库 |
| 运维脚本 | `scripts/` | Linux 安装、数据库备份恢复、真实进程验收与 SSE 降级代理 |
| 文档 | `wiki/` | 使用、部署、安全与测试手册 |

## 快速开始

下面的流程从空环境启动本机开发环境，使用回环地址、明文 HTTP 与开发令牌，**仅用于开发与演示**。生产部署请阅读 [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维)。

### 1. 环境要求

- Windows 10/11（桌面客户端、Wintun）
- Rust stable（客户端 workspace 最低 Rust 1.80）
- Node.js 20 LTS 或更高版本
- Git、MSVC Build Tools、WebView2 Runtime
- 管理员权限仅在客户端进入房间创建 Wintun 时按需请求 UAC
- 可选：Android 构建环境（JDK、Android SDK、Gradle，详见 Android 说明）

### 2. 获取代码与 EasyTier 2.7.1

```powershell
git clone https://github.com/houdun-binge/BinTierControl.git
cd BinTierControl

New-Item -ItemType Directory -Force vendor | Out-Null
gh release download v2.7.1 --repo EasyTier/EasyTier --pattern "easytier-windows-x86_64-v2.7.1.zip" --dir vendor
Expand-Archive vendor\easytier-windows-x86_64-v2.7.1.zip -DestinationPath vendor\easytier-2.7.1-win64
```

`vendor\easytier-2.7.1-win64\easytier-windows-x86_64\` 应包含 `easytier-web.exe`、`easytier-core.exe` 与 `easytier-cli.exe`。`vendor/easytier-*` 已被 `.gitignore` 排除。

### 3. 启动官方中心 `easytier-web`

```powershell
New-Item -ItemType Directory -Force .runtime\center | Out-Null
vendor\easytier-2.7.1-win64\easytier-windows-x86_64\easytier-web.exe `
  --db .runtime\center\et.db `
  --config-server-protocol udp `
  --config-server-port 22020 `
  --api-server-port 11211 `
  --api-server-addr 127.0.0.1 `
  --allow-auto-create-user `
  --internal-auth-token dev-internal-token
```

### 4. 启动业务控制面 `control-api`

```powershell
cd server\control-api
$env:BINTIER_WEB_DB = (Resolve-Path ..\..\.runtime\center\et.db).Path
$env:BINTIER_EASYTIER_WEB_URL = "http://127.0.0.1:11211"
$env:BINTIER_CONFIG_SERVER_URL = "udp://127.0.0.1:22020"
$env:BINTIER_INTERNAL_TOKEN = "dev-internal-token"
cargo run
```

控制面默认监听 `http://127.0.0.1:18080`，可用以下命令检查：

```powershell
Invoke-RestMethod http://127.0.0.1:18080/api/health
Invoke-RestMethod http://127.0.0.1:18080/api/ready
```

### 5. 启动管理中心

```powershell
cd web\control-web
npm ci
npm run dev
```

浏览器打开 `http://127.0.0.1:5173`。首次使用官方 `easytier-web` 初始管理员账号 `admin` 登录后，应立即修改默认口令；非回环部署不得继续使用默认口令或 `dev-internal-token`。

### 6. 构建并启动桌面客户端

> [!WARNING]
> 编译 BinTierControl 客户端前必须设置中心服务器地址 `BINTIER_CENTER_SERVER`。它是中心业务控制面 `control-api` 的 HTTP(S) API 入口，格式为 `http(s)://host[:port]`（例如生产环境 `https://center.example.com`，直连 `http://<服务器IP>:18080`），不能带 `/api` 等路径、查询参数、片段或令牌，也不是 `udp://...:22020` 的 EasyTier 配置服务地址或 EasyTier 服务器节点地址。该地址会在编译期写入客户端二进制，运行时无法修改，界面中也没有更换中心的入口；更换中心地址必须重新编译客户端。未设置或格式非法时，客户端编译会直接失败。
>
> 下文示例中的 `http://127.0.0.1:18080` **仅适用于中心、管理台与客户端都在本机运行的本地开发**。实际构建请替换为客户端所在机器能够访问到的真实中心服务器地址（生产环境为对外 HTTPS 域名）。

```powershell
cd client\ui
npm ci
npm run build

cd ..
# 本地开发示例；实际构建请替换为客户端可访问的真实中心服务器地址，例如 "https://center.example.com"
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"
cargo test --workspace

cd crates\bintier-desktop
# 在新终端编译桌面壳时同样需要先设置 BINTIER_CENTER_SERVER；同一终端会沿用上面的值
cargo +stable-x86_64-pc-windows-msvc build --release --features updater
```

构建产物为 `client\crates\bintier-desktop\target\release\BinTierControl.exe`。首次进入已加入房间时按需请求一次管理员授权，无需以管理员身份重启客户端；关闭窗口默认最小化到托盘，只有「退出应用」会停止内核并退出。

## Linux 服务端一键部署

`scripts/install-easytier-2.7.1-linux.sh` 用于在 systemd Linux 服务器上安装或升级 EasyTier 2.7.1 服务端节点：自动识别架构、下载官方 Release、按内置官方 SHA-256 校验并创建 `easytier@<instance>.service`。脚本不配置或启动 `easytier-web`，也不修改防火墙或云安全组。

### 一键安装

无需克隆仓库，在 Linux 服务器直接执行：

```bash
curl -fsSL https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/scripts/install-easytier-2.7.1-linux.sh \
  -o /tmp/install-easytier-2.7.1-linux.sh && \
sudo bash /tmp/install-easytier-2.7.1-linux.sh --accelerated
```

- 全新安装交互询问 EasyTier 网络名与网络密钥，密钥输入时不回显；
- `--accelerated` 通过加速镜像下载官方 GitHub Release，镜像不可用或 SHA-256 不符时回退官方直连，不跳过校验；
- 已克隆仓库时可执行 `sudo bash scripts/install-easytier-2.7.1-linux.sh --accelerated`；
- 缺少 `unzip`、`sha256sum` 或下载工具时，脚本会通过现有包管理器自动补齐。

<details>
<summary><b>无交互、离线安装与常用选项</b>（点击展开）</summary>

非交互环境通过环境变量提供网络密钥，避免写入命令历史：

```bash
read -rsp "EasyTier 网络密钥: " EASYTIER_NETWORK_SECRET; echo
export EASYTIER_NETWORK_SECRET
sudo --preserve-env=EASYTIER_NETWORK_SECRET \
  bash /tmp/install-easytier-2.7.1-linux.sh \
  --network-name bintier-server \
  --accelerated
unset EASYTIER_NETWORK_SECRET
```

离线安装（示例为 `x86_64`，请使用与当前架构匹配的官方 ZIP）：

```bash
sudo bash /tmp/install-easytier-2.7.1-linux.sh \
  --network-name bintier-server \
  --package /tmp/easytier-linux-x86_64-v2.7.1.zip
```

| 选项 | 说明 |
| --- | --- |
| `--instance NAME` | systemd 实例名，默认 `default` |
| `--package FILE` | 使用本地官方 ZIP，仍执行内置 SHA-256 校验 |
| `--url URL` | 从自定义镜像获取官方 ZIP，仍执行内置 SHA-256 校验 |
| `--accelerated` | 加速镜像下载，失败或校验不符时回退官方直连 |
| `--network-name` / `--network-secret` | 全新安装的网络身份；建议交互输入或通过 `EASYTIER_NETWORK_SECRET` 提供 |
| `--peer URI` | 为全新配置添加初始 peer，可重复指定 |
| `--with-tun` | 全新配置启用 TUN / DHCP；默认 `no_tun=true`（中继服务端模式） |
| `--dry-run` | 只检查环境并输出计划，不修改系统 |

安装后检查与接入中心：

```bash
sudo systemctl status easytier@default.service --no-pager
sudo journalctl -u easytier@default.service -n 100 --no-pager
```

1. 仅向需要访问的来源放通节点入口（至少 `11010/tcp+udp`；按需放通 `11011` / `11012`），不要公开回环 RPC 端口 `15888`；
2. 在管理中心「节点」页登记 `tcp://<服务器IP>:11010` 或实际使用的其他入口；
3. 控制面通过 2.7.1 受控探针校验通过后保存节点；
4. 将节点加入服务器组后，房间才能使用该节点，客户端不能单独选择某个节点。

</details>

## 最小可用组网流程

```text
管理员登记 EasyTier 2.7.1 节点
        ↓
创建服务器组并加入节点
        ↓
配置全局组网模式与用户等级
        ↓
用户登录桌面端或 Android 客户端，选择服务器组创建房间
        ↓
生成邀请码，受邀用户兑换并等待审批
        ↓
点击“进入房间”，按需完成 UAC / Android 系统 VPN 授权后启动 TUN
        ↓
验证在线成员、连接状态、固定虚拟 IP 与流量统计
```

## 安全与隐私边界

- 客户端始终不展示服务器地址、接入端点、网络密钥、peer URL、`machine_id`、令牌或 cookie；
- 服务器节点仅通过管理员节点页回显，且节点只能经服务器组参与组网；
- 待确认申请不显示成员 / 地址、不分配配置、不计入成员数；
- 当前设备不能移除或封禁，不能下线自己的当前会话；
- 登录门禁不可绕过，主界面在会话校验通过前不会挂载；
- 邀请码明文只在创建响应中出现一次，数据库只保存哈希；
- 房间所有权不可转让；管理员查看他人房间保持只读；
- 用户禁用是中心侧本地状态；强制下线覆盖中心会话与 SSE，普通 P2P 数据面连接的即时断流取决于是否部署并验证了受管路径。

详细威胁与隐私说明见 [安全与隐私](https://github.com/houdun-binge/BinTierControl/wiki/安全与隐私)、[client/SECURITY.md](https://github.com/houdun-binge/BinTierControl/blob/master/client/SECURITY.md) 与 [client/PRIVACY.md](https://github.com/houdun-binge/BinTierControl/blob/master/client/PRIVACY.md)。

## 构建与测试

### 服务端

```powershell
cd server\control-api
cargo test

cd ..\relay-gateway
cargo test
```

### 管理中心

```powershell
cd web\control-web
npm ci
npm run build
npm run lint
npm run test:e2e
```

### 桌面客户端

> [!IMPORTANT]
> `cargo test --workspace` 与桌面壳编译都需要 `BINTIER_CENTER_SERVER`，请将其替换为客户端可访问的真实中心服务器地址；`http://127.0.0.1:18080` 仅用于本机开发。该地址在编译期绑定，运行时不可修改，更换中心必须重新编译。

```powershell
cd client\ui
npm ci
npm run build
npm run test:e2e

cd ..
# 本地开发示例；实际构建请替换为真实中心服务器地址
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"
cargo test --workspace
```

桌面壳需要 Windows MSVC 工具链：

```powershell
cd client\crates\bintier-desktop
# 新终端需重新设置 BINTIER_CENTER_SERVER；示例地址仅用于本机开发
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"
cargo +stable-x86_64-pc-windows-msvc test --features updater
cargo +stable-x86_64-pc-windows-msvc check --release --features updater
```

### Android 客户端

Android 客户端是独立的 Jetpack Compose 工程（包名 `dev.bintier.control`，`arm64-v8a`，Android 8.0+），内置 EasyTier 2.7.1 原生库与共享 TUN。构建同样必须设置 `BINTIER_CENTER_SERVER`；debug 构建允许明文 HTTP，release 构建关闭明文流量、生产环境必须使用 HTTPS。

```powershell
cd android
$env:BINTIER_CENTER_SERVER = "https://center.example.com"
gradle :app:testDebugUnitTest :app:assembleDebug :app:lintDebug --offline --no-daemon --console=plain
```

APK 输出到 `android/app/build/outputs/apk/debug/app-debug.apk`。当前基线：85 项 JVM 单测通过、Debug 构建与 Lint 通过、原生库 16 KB ELF 对齐与 `zipalign -c -P 16 4` 通过；真机完成按需 VPN 组网、共享 TUN 多房间绑定、动态服务器组切换恢复与成员计数实时刷新。操作说明见 [Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南)，完整范围与边界见 [android/README.md](https://github.com/houdun-binge/BinTierControl/blob/master/android/README.md)。

### 运维脚本与真实进程验收

```powershell
node --test scripts/center-db-backup.test.mjs
node scripts/e2e-production.mjs
node scripts/e2e-member-fixed-ip.mjs
node scripts/e2e-managed-relay.mjs
node scripts/e2e-relay-failover.mjs
node scripts/e2e-relay-load.mjs
```

真实 TUN 受管中继脚本需要 Windows 管理员权限。测试命令细节、最新基线与边界见 [开发与测试](https://github.com/houdun-binge/BinTierControl/wiki/开发与测试) 与 [scripts/README.md](https://github.com/houdun-binge/BinTierControl/blob/master/scripts/README.md)。

## 已知边界

- **跨主机 TUN 吞吐未验证**：单客户端真实 Tauri + Wintun + 公网 2.7.1 节点已验证；双受控 TUN 主机跨机吞吐、多机房时延与多节点故障切换仍需独立环境验收；
- **受管中继不是对抗性强制路径**：修改客户端的用户仍可能绕过透明 TCP 网关，`BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED` 默认保持 `false`；
- **强制下线侧重控制面**：已验证阻断官方配置服务自动重连，已建立的普通 P2P 数据面连接不保证即时断开；
- **多实例范围**：当前验证单主机多进程共享 SQLite；跨主机共享数据库、跨机高并发压测、异地备份与自动令牌轮换尚未完成；
- **管理员权限边界**：管理员可查看他人房间但不能修改成员、邀请或房间设置；官方 API 不支持房间所有权转让或跨账号代封设备；
- **房间成员移除**：不会立即切断已建立的 P2P 连接，变更在下次配置同步或重连时生效；
- **Android 验证边界**：系统设置页撤销 VPN 仅由单测覆盖；通知权限授予后的系统通知可见性、长时间后台存活、Doze / 厂商省电策略、大字号与横竖屏回归、release 签名仍未完成真机验收；
- **Android 动态切换**：服务器组双节点切换已验证自动有序重建并恢复，但存在约 2 秒级中断窗口，不是无损热切换；复杂 NAT、跨运营商、跨区时延与长时间压力仍需专项验收；
- **更新源与签名**：默认更新源为空；启用自动更新前必须配置真实发布源与签名策略。

完整状态以 [常见问题](https://github.com/houdun-binge/BinTierControl/wiki/常见问题) 为准。

## 文档导航

| GitHub Wiki 页面 | 内容概要 |
| --- | --- |
| [Wiki 首页](https://github.com/houdun-binge/BinTierControl/wiki) | 文档地图与按角色找文档 |
| [快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始) | 从零启动系统并完成第一次组网 |
| [系统架构](https://github.com/houdun-binge/BinTierControl/wiki/系统架构) | 组件、端口、数据表、权限与受管中继 |
| [管理中心使用指南](https://github.com/houdun-binge/BinTierControl/wiki/管理台使用指南) | 七个导航逐页操作说明 |
| [桌面客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南) | 桌面端登录、房间、邀请、成员、共享与设置 |
| [Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南) | 安卓登录、五栏导航、按需 VPN 组网、房间、联系人、设备与隐私边界 |
| [服务器节点与服务器组](https://github.com/houdun-binge/BinTierControl/wiki/服务器节点与服务器组) | 2.7.1 节点准入、受控探针与动态绑定 |
| [用户等级与配额](https://github.com/houdun-binge/BinTierControl/wiki/用户等级与配额) | 内置 / 自定义等级、限时到期与权益计算 |
| [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维) | TLS、环境变量、备份恢复、令牌轮换与受管中继 |
| [安全与隐私](https://github.com/houdun-binge/BinTierControl/wiki/安全与隐私) | 产品红线、可见性矩阵与威胁模型 |
| [开发与测试](https://github.com/houdun-binge/BinTierControl/wiki/开发与测试) | 构建命令、测试矩阵、CI 与验收边界 |
| [常见问题](https://github.com/houdun-binge/BinTierControl/wiki/常见问题) | 42 条高频问题速查 |

### 仓库内文档

- [Linux 部署脚本说明](https://github.com/houdun-binge/BinTierControl/blob/master/scripts/README.md)
- [客户端安全说明](https://github.com/houdun-binge/BinTierControl/blob/master/client/SECURITY.md)
- [客户端隐私说明](https://github.com/houdun-binge/BinTierControl/blob/master/client/PRIVACY.md)
- [第三方组件声明](https://github.com/houdun-binge/BinTierControl/blob/master/client/THIRD-PARTY-NOTICES.md)
- [Android 客户端说明](https://github.com/houdun-binge/BinTierControl/blob/master/android/README.md)
- [Android 第三方组件声明](https://github.com/houdun-binge/BinTierControl/blob/master/android/THIRD-PARTY-NOTICES.md)

## 参与与许可

- 仓库：<https://github.com/houdun-binge/BinTierControl>
- 问题与建议：通过 [GitHub Issues](https://github.com/houdun-binge/BinTierControl/issues) 提交，并附版本、复现步骤与脱敏日志；
- 提交问题前请不要公开服务器地址、网络密钥、令牌、cookie、`machine_id` 或未脱敏配置；
- 项目代码采用 [Apache-2.0](https://github.com/houdun-binge/BinTierControl/blob/master/LICENSE) 许可；
- 第三方组件与分发声明见 [client/THIRD-PARTY-NOTICES.md](https://github.com/houdun-binge/BinTierControl/blob/master/client/THIRD-PARTY-NOTICES.md)。
