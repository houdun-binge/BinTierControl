# BinTierControl

**版本：`b1.0.0`** · 基于 **EasyTier 2.7.1** 的中心化组网控制平台

BinTierControl 由控制面、受管中继网关、管理中心与 Windows 桌面客户端组成。平台集中管理用户、等级、房间、EasyTier 服务器节点与服务器组，客户端只使用中心下发或托管的配置完成组网。

项目面向“中心统一配置、客户端零网络配置”的使用方式：

- 用户通过中心账号登录，创建或加入已授权房间；
- 所有组网模式、网段、入口与网络密钥均由中心生成和保管，客户端不提供手填服务器、对等入口或公网节点扫描；
- EasyTier 服务器节点只能通过服务器组参与组网，组成员变化后已有房间动态跟随；
- 登录、注册、邀请码、会话、等级、审计与强制下线均由中心统一处理；
- 桌面客户端与管理中心统一采用 Google Workspace / Material 3 视觉语言，支持浅色、深色与窄屏布局。

> 在线手册见 [Gitee Wiki](https://gitee.com/Ru_Liu/bin-tier-control/wikis/首页)；仓库内同时保留可版本化的 Wiki 源文件，入口为 [wiki/首页.md](wiki/首页.md)。

---

## 界面展示

以下截图由当前 `b1.0.0` 源码使用演示数据生成，不包含真实服务器地址、网络密钥、设备标识或账号令牌。

| 桌面客户端 | 管理中心 |
| --- | --- |
| ![客户端登录](wiki/images/client-login.png) | ![管理中心总览](wiki/images/admin-overview.png) |
| **网络概览**：连接状态、设备、房间与待确认申请 | **管理中心总览**：在线设备、房间、在线成员与账号指标 |
| ![个人资料](wiki/images/client-profile.png) | ![全局组网模式](wiki/images/admin-global.png) |
| **个人资料**：注册时间、当前等级、房间余量与可用服务器组 | **全局**：统一配置所有房间为 `P2P 优先` 或 `强制中继` |
| ![房间组网](wiki/images/client-room.png) | ![EasyTier 服务器节点](wiki/images/admin-nodes.png) |
| **房间**：选择服务器组创建/加入房间，进入房间后按需授权组网 | **节点**：登记、验证和管理 EasyTier 2.7.1 服务器节点 |
| ![房间成员](wiki/images/client-room-members.png) | ![服务器组](wiki/images/admin-server-groups.png) |
| **成员详情**：在线状态、系统、内核版本、备注与固定虚拟 IP | **服务器组**：将多个 EasyTier 服务器节点动态绑定到房间 |
| ![设置](wiki/images/client-settings.png) | ![用户与等级](wiki/images/admin-users.png) |
| **设置**：版本、运行组件、主题、启动行为、诊断与账号安全 | **用户与等级**：账号状态、限时等级、房间上限与会话管理 |
| ![通知中心](wiki/images/client-notifications.png) | ![房间详情](wiki/images/admin-room-detail.png) |
| **通知中心**：申请、同步失败、会话与连接状态提醒 | **房间详情**：成员、固定地址、邀请码与只读管理边界 |
| ![管理台登录](wiki/images/admin-login.png) | ![审计日志](wiki/images/admin-audit.png) |
| **管理台登录**：管理员账号登录与敏感凭据保护 | **审计**：按时间、动作和操作者筛选，支持脱敏导出 |

更多截图与页面说明见 Wiki 的 [快速开始](wiki/快速开始.md)、[客户端使用指南](wiki/客户端使用指南.md) 与 [管理台使用指南](wiki/管理台使用指南.md)。

---

## 核心能力

| 领域 | 能力 |
| --- | --- |
| 账号与会话 | 中心注册/登录、Argon2 密码哈希、共享 SQLite 限流、会话持久化、记住登录状态、单会话/全部会话下线、账号禁用与启用 |
| 房间 | 创建、加入、退出、重命名、删除、网络密钥轮换、邀请码、审批、失败重试、历史与诊断 |
| 服务器组 | 管理员登记 EasyTier 2.7.1 服务器节点，组成服务器组；成员或启停变化立即刷新绑定房间，下一次配置同步或重连生效 |
| 用户等级 | 内置「普通 / Plus / Pro」，支持自定义等级、房间创建上限、单房成员上限、可用服务器组范围与限时到期自动回退 |
| 成员管理 | 成员系统/版本/最后在线/房主备注、固定虚拟 IP 校验与冲突处理、回收与脱敏审计 |
| 强制下线 | 吊销控制面会话、断开 SSE、阻止官方配置服务在重新登录前自动重连；房间数据面的能力边界见下文 |
| 受管中继数据面 | 独立 `relay-gateway` 按房间计量、共享令牌桶限速、周期流量额度与超额阻断；默认关闭，必须显式验证后开启 |
| 可观测性 | `x-request-id`、脱敏访问日志、健康/就绪探针、令牌保护的 `/metrics`、审计 180 天保留与脱敏导出 |
| 实时更新 | 客户端订阅 `/api/client/events` SSE，断线退避并保留轮询降级；服务端跨实例转发会话撤销与数据变更提示 |
| 部署运维 | 三阶段令牌轮换、SQLite `VACUUM INTO` 在线备份、停机恢复、多实例共享 SQLite 与主备网关租约 |

### 版本与兼容性

- 对外产品版本统一为 **`b1.0.0`**；Cargo、Tauri 与 npm 元数据为满足 SemVer 使用 `1.0.0`。
- 桌面客户端固定使用 **EasyTier 2.7.1**；安装、导入和启动均执行版本检查，其他版本不会被使用。
- 所有房间统一使用 EasyTier 2.7.1 **标准加密模式**（`secure_mode=false`），不强制 Noise 独立握手。
- 管理员登记、更换接入端点或重新启用 EasyTier 服务器节点前，控制面会通过受控探针验证对端内核版本；只有精确为 **2.7.1** 的节点才允许保存。
- 桌面端当前仅支持 Windows；管理中心与后端可在支持 Rust、Node.js 与 SQLite 的环境中运行。
- 应用更新源默认留空，未配置真实更新源时不会查询旧发布渠道。

---

## 系统架构

```text
                          ┌─────────────────────────────┐
                          │   web/control-web 管理中心   │
                          │  React + Vite + Material 3  │
                          └──────────────┬──────────────┘
                                         │ HTTPS / 同源 /api
                                         ▼
┌──────────────────┐     内部接口   ┌─────────────────────────────┐
│ easytier-web     │◄──────────────►│ server/control-api          │
│ EasyTier 2.7.1   │                │ Rust / axum / SQLite        │
│ 官方控制面与配置 │                │ 会话、房间、等级、审计、SSE │
└────────┬─────────┘                └──────────────┬──────────────┘
         │ 共享 SQLite（WAL）                       │ 策略与路由
         │                                          ▼
         │                     ┌────────────────────────────────┐
         │                     │ server/relay-gateway           │
         │                     │ 房间 TCP 中继、限速、周期额度  │
         │                     └────────────────────────────────┘
         │  配置同步 / 重连
         ▼
┌──────────────────────────────────────────────────────────────┐
│ desktop client（client/，Tauri 2 + React + Rust workspace）  │
│ 登录门禁 → 个人资料/房间/联系人/设备 → 按需 UAC → Wintun     │
└───────────────────────────┬──────────────────────────────────┘
                            │ EasyTier 2.7.1
                            ▼
                 中心下发的服务器组（多个 EasyTier 服务器节点）
```

| 组件 | 路径 | 职责 |
| --- | --- | --- |
| 官方中心 | 外部 `easytier-web` 2.7.1 | 用户、设备、房间与配置修订的官方控制面；SQLite 与其他组件共享 |
| 业务控制面 | `server/control-api` | 会话、限流、等级、服务器组、房间生命周期、审计、SSE、指标与强制下线 |
| 受管中继网关 | `server/relay-gateway` | 房间级 TCP 转发、上下行令牌桶、周期流量账本、单活领导租约 |
| 管理中心 | `web/control-web` | 管理员日常运维、普通用户房间入口、等级与全局策略配置 |
| 桌面客户端 | `client/` | 登录门禁、个人资料、房间与成员管理、设备、通知、运行组件与按需 TUN 组网 |
| 运维脚本 | `scripts/` | Linux 2.7.1 安装、数据库备份恢复、真实进程验收与 SSE 降级代理 |
| 项目 Wiki | `wiki/` | 使用、部署、运维、安全与测试文档 |

---

## 目录结构

```text
BinTierControl/
├─ client/                        桌面客户端源码（Tauri 2 + React + Rust workspace）
│  ├─ crates/
│  │  ├─ bin-instance/            中心 REST/SSE、会话恢复、内核生命周期
│  │  ├─ bin-ipc/                 IPC 命令、DTO、dispatch、通知、SSE 后台线程
│  │  └─ bintier-desktop/         Tauri 桌面壳（独立 MSVC workspace）
│  └─ ui/                         React 18 前端与 Playwright 回归
├─ server/
│  ├─ control-api/                Rust axum 业务控制面
│  └─ relay-gateway/              受管中继网关
├─ web/control-web/               React 19 管理中心
├─ scripts/                       安装、备份恢复与真实进程验收入口
├─ wiki/                          可同步到 Gitee Wiki 的完整文档源与展示图
├─ vendor/                        EasyTier 2.7.1 本地文件（不入库）
└─ .runtime/                      运行数据与验收产物（不入库）
```

---

## 快速开始

下面给出从空目录启动本机开发环境的最小流程。示例使用本机回环地址、明文 HTTP 与开发令牌，**只适用于本机开发与演示**，不得直接作为生产配置。

### 1. 环境准备

- Windows 10/11（桌面客户端与 Wintun）
- Rust stable（客户端 workspace 声明最低 Rust 1.80）
- Node.js 20 LTS 或更高版本
- Git
- 管理员权限（仅客户端进入房间创建 Wintun/TUN 时按需请求 UAC）
- MSVC Build Tools 与 WebView2 Runtime（构建 Tauri 桌面壳需要；已安装 Visual Studio 的 C++ 桌面开发工作负载即可）

### 2. 获取 EasyTier 2.7.1

在仓库根目录执行：

```powershell
New-Item -ItemType Directory -Force vendor | Out-Null
gh release download v2.7.1 --repo EasyTier/EasyTier --pattern "easytier-windows-x86_64-v2.7.1.zip" --dir vendor
Expand-Archive vendor\easytier-windows-x86_64-v2.7.1.zip -DestinationPath vendor\easytier-2.7.1-win64
```

最终应能找到：

```text
vendor\easytier-2.7.1-win64\easytier-windows-x86_64\easytier-web.exe
vendor\easytier-2.7.1-win64\easytier-windows-x86_64\easytier-core.exe
vendor\easytier-2.7.1-win64\easytier-windows-x86_64\easytier-cli.exe
```

以上步骤用于本地 Windows 开发。生产环境的 Linux 服务器节点可直接使用下文的[一键部署 EasyTier 2.7.1 Linux 服务端](#一键部署-easytier-271-linux-服务端)。

### 3. 启动官方中心 `easytier-web`

打开第一个 PowerShell 终端：

```powershell
cd D:\WorkCode\BinTierControl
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

说明：

- `easytier-web` 初始化中心数据库并监听 REST 与配置服务端口；
- 非回环部署必须替换开发内部令牌，并在首次上线前修改官方 `admin` 初始口令；
- 不要把官方 REST 接口、配置服务端口或 SQLite 文件直接暴露到公网。

### 4. 启动业务控制面 `control-api`

打开第二个 PowerShell 终端：

```powershell
cd D:\WorkCode\BinTierControl\server\control-api
$env:BINTIER_WEB_DB = "D:\WorkCode\BinTierControl\.runtime\center\et.db"
$env:BINTIER_EASYTIER_WEB_URL = "http://127.0.0.1:11211"
$env:BINTIER_CONFIG_SERVER_URL = "udp://127.0.0.1:22020"
$env:BINTIER_INTERNAL_TOKEN = "dev-internal-token"
cargo run
```

服务默认监听 `http://127.0.0.1:18080`。可用以下地址检查：

```powershell
Invoke-RestMethod http://127.0.0.1:18080/api/health
Invoke-RestMethod http://127.0.0.1:18080/api/ready
```

### 5. 启动管理中心

打开第三个 PowerShell 终端：

```powershell
cd D:\WorkCode\BinTierControl\web\control-web
npm ci
npm run dev
```

浏览器打开 `http://127.0.0.1:5173`。Vite 开发服务器会把 `/api` 代理到 `http://127.0.0.1:18080`。

首次登录使用官方 `easytier-web` 的初始管理员账号 `admin`，并立即修改口令。不要在生产环境继续使用官方默认口令；`control-api` 在非回环监听时会拒绝仍使用默认 `admin` 口令的数据库。

### 6. 启动桌面客户端（可选）

客户端中心地址在编译期绑定，必须设置 `BINTIER_CENTER_SERVER`：

```powershell
cd D:\WorkCode\BinTierControl\client\ui
npm ci
npm run build

cd D:\WorkCode\BinTierControl\client
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"
cargo test --workspace

cd D:\WorkCode\BinTierControl\client\crates\bintier-desktop
cargo +stable-x86_64-pc-windows-msvc build --release --features updater
```

构建产物：

```text
client\crates\bintier-desktop\target\release\BinTierControl.exe
```

若本机已配置仓库内 `build-msvc.sh` 对应的口袋工具链，也可以执行 `build-msvc.sh build --release --features updater`。

首次运行客户端后：

1. 在登录页登录或注册中心账号；
2. 保持“记住登录状态，下次自动登录”勾选时，会话令牌仅保存在系统密钥存储，不保存密码；
3. 登录后不会自动组网，只有进入已加入的可连接房间时才启动 EasyTier 2.7.1 TUN 内核；
4. 首次进入房间会按需请求一次管理员授权，无需重启客户端；
5. 关闭窗口默认最小化到托盘，选择「退出应用」才会停止内核并退出。

### 7. 启动受管中继网关（可选）

仅在显式启用受管数据面时启动。下面只是本机示例，不代表已解决“恶意客户端不可绕过”的边界：

```powershell
cd D:\WorkCode\BinTierControl\server\relay-gateway
$env:BINTIER_RELAY_DB = "D:\WorkCode\BinTierControl\.runtime\center\et.db"
$env:BINTIER_RELAY_BIND_HOST = "127.0.0.1"
$env:BINTIER_RELAY_STATUS_LISTEN = "127.0.0.1:19100"
$env:BINTIER_RELAY_STATUS_TOKEN = "<至少 16 位随机令牌>"
cargo run
```

同时需要在 `control-api` 中设置 `BINTIER_RELAY_ENABLED=true`，并填写 `BINTIER_RELAY_PUBLIC_HOST`、端口池等参数。`BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED` 默认保持 `false`，只有完成相应环境验证后才可开启。

---

## 最小可用组网流程

从零开始让两个用户进入同一个房间并组网，建议严格按以下顺序操作。

### 管理员：准备节点、服务器组与可用账号

1. 登录管理中心 `http://127.0.0.1:5173`。
2. 打开左侧「节点」，点击「登记节点」，填写名称与真实 EasyTier 2.7.1 服务器接入端点。保存前控制面会执行版本探针，探测失败或版本不是 `2.7.1` 时不会入库。
3. 打开「服务器组」，点击「新建服务器组」（例如“华南节点”），再通过「管理成员」把刚登记的节点加入该组。
4. 打开「全局」，根据部署能力选择连接模式：
   - `P2P 优先`：默认模式，未配置速率/额度权益的房间优先建立点对点直连；
   - `强制中继`：需要已部署并验证受管中继网关，能力不足时管理台会锁定该选项并说明原因。
5. 打开「用户」，确认新账号默认处于「普通」等级，并按需设置等级、有效期或账号单独房间上限。
6. 如果等级限制了服务器组范围，确认目标服务器组已包含在该等级的可选范围内。

### 房主：创建房间并邀请成员

1. 在客户端登录中心账号，点击左侧「房间」。
2. 在「创建或加入房间」中输入新房间名称，选择中心下发的可用服务器组，点击「创建房间」。
3. 创建完成后房间卡片会显示服务器组名称和当前可用节点数。服务器节点只能通过服务器组使用，客户端不显示任何节点明细或接入端点。
4. 在房间卡片点击「邀请」，设置有效期、可用次数以及是否“加入需确认”，生成邀请码。
5. 邀请码明文只在创建成功的响应中展示一次；关闭、吊销或离开房间后不会再次恢复，请及时通过可信渠道交付给对方。
6. 点击房间卡片的「进入房间」。首次使用时 UAC 会请求管理员授权，由受限提权助手启动 EasyTier 2.7.1 TUN 内核并创建 Wintun 虚拟网卡。

### 受邀成员：兑换邀请码并进入组网

1. 登录自己的中心账号，确认设备曾连接过中心并完成登记。
2. 在客户端「房间」页输入邀请码并点击「加入房间」。
3. 若邀请码无需确认，兑换成功后房间出现在列表中；若开启“加入需确认”，房间先显示为待确认申请，不占成员席位、不分配地址，也不会启动内核。
4. 房主在房间成员区允许申请后，成员进入可连接状态，在下次配置同步或手动进入房间时获取配置。
5. 点击对应房间的「进入房间」后开始组网。同一时间只运行一个中心组网内核实例，切换房间时由中心配置驱动成员关系。

### 验证连通性

1. 房间卡片应显示「组网运行中」，并有当前在线设备、接入网关与流量统计；
2. 房主在「成员」列表中可以查看成员在线状态、系统、EasyTier 版本、最后在线、备注和固定/自动虚拟 IP；
3. 若状态未更新，等待下一次中心配置同步或执行断开后重新进入；服务器组成员变化同样在下次配置同步或重连时生效；
4. 断开连接点击「断开组网」，内核与 Wintun 适配器会被回收；彻底退出请使用「退出应用」或托盘退出。

---

## 管理中心使用指南

管理中心采用左侧导航「总览 / 全局 / 节点 / 服务器组 / 房间 / 用户 / 审计」；普通用户登录后只显示「总览 / 房间」，直接访问管理路由会被重定向。

### 总览与在线成员

- 总览展示在线设备、私人房间、在线成员与中心账号等核心指标；
- **在线成员**指标卡整卡可点击，直接进入 `#/online-members` 明细页，不额外增加按钮；
- 在线成员明细支持按成员、账号、房间、系统或版本搜索与按房间筛选；
- 明细只展示成员、所属账号、房间、系统、EasyTier 版本与最后在线，不展示虚拟地址、设备标识或内部引用；
- 用户设备统一使用“设备”语义，不会出现在管理员 EasyTier 服务器节点页。

### 全局

- `P2P 优先`：未配置速率或流量额度的房间优先 P2P 直连；
- `强制中继`：要求房间全部使用受管网关路径；不满足网关启用、节点类型与路由条件时选项会被锁定并显示原因；
- 保存后控制面立即重新对账已有房间，新策略在后续配置同步或重连时生效；
- 已有等级中的速率/流量策略独立生效，不会因切换全局模式被移除。

详见 [部署与运维](wiki/部署与运维.md)。

### 节点

- 「节点」页仅管理管理员登记的 **EasyTier 服务器节点**，不调用用户设备接口、不展示用户终端；
- 支持登记、编辑名称/接入端点、启用、停用、删除与关键字搜索；
- 管理员节点页是唯一可回显接入端点的管理界面；客户端、服务器组视图、通知、日志、指标和审计均不包含端点；
- 新增节点、更换端点或从停用重新启用时，控制面使用随机网络与标准加密参数连接目标节点并读取版本，仅精确 `2.7.1` 可通过；
- 验证组件缺失时返回 `503` 并 fail-closed；验证失败不会写入可用配置；
- 节点必须通过「服务器组」才能参与组网，不能由客户端单独选择使用。

### 服务器组

- 服务器组是一组 EasyTier 服务器节点的逻辑集合，例如“华南节点”；
- 创建后通过「管理成员」勾选组内节点，房间创建时必须绑定一个可用服务器组；
- 房间只保存服务器组引用，不保存节点快照；
- 组成员新增、移除、启停或端点变化后，控制面立即重算全部绑定房间的入口；在线内核在下一次配置同步或重连时使用最新全部启用节点；
- 仍被房间绑定的服务器组不能清空最后一个可用节点，也不能直接删除；
- 空组可以创建和编辑，但客户端创建房间时会提示没有可用节点。

详见 [服务器节点与服务器组](wiki/服务器节点与服务器组.md)。

### 用户与等级

- 「用户」页可创建账号、筛选和搜索用户、查看账号详情与活动会话；
- 支持重置密码、禁用/启用账号、下线单个会话或全部会话；
- 每个账号可设置单独房间上限；留空表示跟随等级，`0` 表示禁止创建新房间；
- 支持内置「普通 / Plus / Pro」与自定义等级，可配置：
  - 最多创建房间数；
  - 单房成员上限；
  - 可用服务器组范围（全部或指定组）；
  - 受管数据面可用时可选配置房间总上行/下行速率、周期流量额度；
- 新注册账号始终归入默认等级「普通」，等级只能由管理员调整；
- 调整到非默认等级时可设置持续时间（1 秒至 10 年）；到期瞬间权限即按默认等级计算，定时任务再分批写回数据库并记录审计；
- 等级变化不删除已有房间、不移出成员，也不改写已有房间的服务器组绑定；房主身份不可转让，成员容量与等级权益始终按房主当前生效等级计算。

详见 [用户等级与配额](wiki/用户等级与配额.md)。

### 房间与审计

- 「房间」页可查看房间、筛选、创建房间与进入详情；创建时必须选择可用服务器组；
- 管理员查看他人房间保持只读，不能修改成员、邀请码、房间设置，也不能代房主转让所有权；
- 房间详情展示成员系统、版本、最后在线、备注、固定/自动地址与流量；
- 邀请码明文只在创建响应出现一次，后端只保存哈希；
- 「审计」页支持按时间、动作、操作者筛选，按日期范围导出脱敏 CSV/JSONL；
- 审计导出会移除地址、IP、UUID 等敏感片段，CSV 单元格执行公式注入防护，导出操作本身也会记录审计。

---

## 桌面客户端使用指南

### 登录、注册与自动登录

- 未登录时只显示不可绕过的登录门禁，主界面不会挂载；
- 登录与注册页可勾选「记住登录状态，下次自动登录」；
- 勾选后只把中心会话令牌保存在系统密钥存储，不保存密码；
- 应用启动时先调用中心 `/api/client/profile` 校验会话，校验通过后才进入主界面；
- 中心返回会话失效时立即清理本地令牌；离线或网络失败只显示恢复错误并允许重试；
- 未勾选时令牌只存在当前进程内存，退出登录会清除持久令牌；
- 自动登录只恢复账号会话，不会自动发起组网。

### 个人资料

点击右上角账户入口进入独立「个人资料」页，展示：

- 账号身份与注册时间；
- 当前等级、等级有效期；
- 已创建房间数、房间创建上限与剩余可创建数量；
- 单房成员上限；
- 速率/流量权益（未配置时显示无附加额度限制）；
- 可用的服务器组及当前节点可用状态；
- 进入「账户与安全设置」的入口。

该页面只接收中心白名单字段，不展示服务器地址、网络密钥、`machine_id` 或令牌。

### 房间与组网

- 创建房间：填写房间展示名并选择可用服务器组；
- 加入房间：兑换房主生成的邀请码；
- 进入房间：点击已加入房间的「进入房间」，按需完成 UAC 后启动 EasyTier 2.7.1 TUN 内核；
- 连接状态：房间页状态条展示当前房间、在线设备数、接入网关、流量与延迟；
- 断开组网：停止内核并回收 Wintun 适配器；
- 删除/退出：房主可删除自己的房间；成员可退出已加入房间。删除或退出最后一个可连接房间会自动断开；
- 只读共享：可查看房间名称、房主与在线数，但隐藏虚拟 IP、流量、连接详情与成员备注，不能进入组网；
- 待确认申请：不分配地址、不占成员数、不触发连接，也不出现在可连接房间中；
- 房间所有权不可转让；如房主账号无法登录，应联系管理员重置口令，其他成员无法接管。

### 邀请码、审批与同步重试

- 房主可设置邀请码有效期、使用次数与“加入需确认”；
- 直接加入的邀请码兑换后由中心把房间配置推送到成员设备；
- 需要确认的申请由房主在成员面板允许或拒绝；
- 审批通过后如果配置下发失败，成员显示「同步中」，房间显示同步失败计数，可点击「重试同步」；
- 邀请码被吊销、拒绝或撤回时，相应申请与名额自动回收；
- 邀请码可查看使用记录：账号、设备名、确认状态、共享状态与时间；记录不返回内部设备标识。

### 成员详情与固定虚拟 IP

- 房主可查看可连接成员的系统、EasyTier 版本、最后在线时间、备注与固定/自动地址状态；
- 房主可编辑成员备注（最多 60 个可见字符）与固定虚拟 IP；
- 固定 IP 必须位于房间网段内，不能是网络地址、网关地址或广播地址；与其他成员冲突时返回 `409`；
- 清空固定地址后恢复自动分配，移出或退出后地址与备注可回收复用；
- 移出成员或变更地址不会立即切断已经建立的 P2P 连接，变更在下一次配置同步或重连时生效；
- 该能力不包含子网路由或房间级禁入。

详见 [客户端使用指南](wiki/客户端使用指南.md)。

### 联系人、设备、通知与运行组件

- **联系人**：按账号名发送申请，接受后可在权限允许范围内共享房间；支持「可加入组网」与「只读查看」；
- **设备**：查看当前账号的设备、在线状态、系统、内核版本与所在房间；可给设备设置别名；当前设备不可移除或封禁；
- **通知**：汇总好友申请、房间共享、加入申请、同步失败、连接状态、会话失效与 TUN 权限问题；
- **运行组件**：固定使用 EasyTier 2.7.1，支持在线下载与本地导入，非 `2.7.1` 一律拒绝；
- **连接诊断**：检查客户端环境、管理员权限、密钥保护、运行组件、中心会话、设备登记与房间状态，异常项给出操作入口；
- **服务快捷入口**：保存 HTTP/HTTPS/RDP/SSH/SMB/自定义服务书签，房间已加入且组网运行时可直接打开，否则仅复制地址；
- **延迟/流量历史**：本机按账号隔离保存约 24 小时采样与连接事件，不记录服务器或对端地址；
- **账号安全**：查看中心会话与登录记录，修改密码，下线单个会话或全部其他会话。

### 退出与托盘行为

- 关闭主窗口默认最小化到系统托盘，组网连接继续保留；
- 托盘左键唤回窗口，右键菜单可彻底退出；
- 「退出应用」、托盘退出和登录门禁页退出共用同一条幂等清理路径；
- 退出时先阻止新连接与后台采样，再在限定时间内停止中心组网与内核；超时由独立 watchdog 与 Windows Job Object 兜底回收；
- 登录后请从任务栏折叠区找到托盘图标，必要时手动固定到任务栏。

---

## 配置参考

### `control-api`

| 环境变量 | 默认值 | 说明 |
| --- | --- | --- |
| `BINTIER_LISTEN` | `127.0.0.1:18080` | 控制面监听地址 |
| `BINTIER_EASYTIER_WEB_URL` | `http://127.0.0.1:11211` | 官方 `easytier-web` REST 基地址 |
| `BINTIER_INTERNAL_TOKEN` | `dev-internal-token` | 与 `easytier-web --internal-auth-token` 一致；非回环部署必须显式设置至少 16 位随机值 |
| `BINTIER_WEB_DB` | `.runtime/center/et.db` | 与官方中心共用的 SQLite 数据库，建议使用绝对路径 |
| `BINTIER_CONFIG_SERVER_URL` | `udp://127.0.0.1:22020` | 登录后下发给客户端的配置服务入口；客户端展示层不显示 |
| `BINTIER_EASYTIER_BIN_DIR` | 自动查找 `vendor/easytier-2.7.1-*` | 节点准入验证所用的 EasyTier 2.7.1 `easytier-core` / `easytier-cli` 目录 |
| `BINTIER_AUDIT_RETENTION_DAYS` | `180` | 审计日志保留天数；启动时与之后每 6 小时分批清理 |
| `BINTIER_METRICS_TOKEN` | 空 | `/metrics` 的独立 Bearer 令牌；为空时不挂载指标路由 |
| `BINTIER_METRICS_TOKEN_PREVIOUS` | 空 | 指标令牌轮换窗口内接受的旧令牌；必须与当前令牌同时配置且不能相同 |
| `BINTIER_CORS_ORIGINS` | 空 | 精确的浏览器 Origin 白名单；同源部署无需配置，不允许通配符 |
| `BINTIER_RELAY_ENABLED` | `false` | 是否声明部署了受管中继网关 |
| `BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED` | `false` | 是否开放等级速率/流量额度写入与强制；必须显式验证后才可开启 |
| `BINTIER_RELAY_BIND_HOST` | `127.0.0.1` | 网关本机监听主机 |
| `BINTIER_RELAY_PUBLIC_HOST` | 空 | 启用受管中继时写入客户端内核的入口主机，不进入展示响应 |
| `BINTIER_RELAY_PORT_START` / `BINTIER_RELAY_PORT_END` | `41000` / `41999` | 房间节点路由端口池 |

### `relay-gateway`

| 环境变量 | 默认值 | 说明 |
| --- | --- | --- |
| `BINTIER_RELAY_DB` | `.runtime/center/et.db` | 与官方中心、控制面共用的 SQLite |
| `BINTIER_RELAY_RECONCILE_MS` | `500` | 策略与路由对账周期，最小 100 毫秒 |
| `BINTIER_RELAY_LEADER_LEASE_MS` | `10000` | 单活领导租约时长，范围 300 至 300000 毫秒 |
| `BINTIER_RELAY_MAX_CONNECTIONS_PER_ROOM` | `512` | 单房间连接上限 |
| `BINTIER_RELAY_MAX_TOTAL_CONNECTIONS` | `8192` | 全局连接上限 |
| `BINTIER_RELAY_MAX_PENDING_CONNECTIONS` | `4096` | 等待首包的全局连接上限 |
| `BINTIER_RELAY_CONNECT_TIMEOUT_MS` | `5000` | 上游连接超时 |
| `BINTIER_RELAY_FIRST_BYTE_TIMEOUT_MS` | `10000` | 连接首包等待超时 |
| `BINTIER_RELAY_IDLE_TIMEOUT_MS` | `300000` | 最后成功转发后的空闲关闭阈值 |
| `BINTIER_RELAY_STATUS_LISTEN` | 空 | 可选状态监听 `IP:端口`；为空时不开启状态端点 |
| `BINTIER_RELAY_STATUS_TOKEN` | 空 | 状态端点 Bearer 令牌；非回环监听必须配置 |
| `BINTIER_RELAY_STATUS_TOKEN_PREVIOUS` | 空 | 状态端点轮换窗口内的旧令牌 |

### 客户端构建期变量

| 环境变量 | 说明 |
| --- | --- |
| `BINTIER_CENTER_SERVER` | **必填**。中心 API 的 `http(s)://host[:port]`，不能含路径、查询参数或令牌；未设置时客户端编译直接失败 |
| `BINTIER_ACCEPTANCE_HOME` | 仅验收构建使用。把隔离数据目录编译进普通权限主进程与提权助手；正式构建无需设置 |

---

## 一键部署 EasyTier 2.7.1 Linux 服务端

`scripts/install-easytier-2.7.1-linux.sh` 用于在 systemd Linux 服务器上安装或升级 EasyTier 2.7.1 服务端节点。脚本自动识别架构、下载官方 Release、按内置官方 SHA-256 校验并创建 `easytier@<instance>.service`；不配置或启动 `easytier-web`，也不修改防火墙或云安全组。

### 一键安装

无需克隆仓库，在 Linux 服务器直接执行：

```bash
curl -fsSL https://gitee.com/Ru_Liu/bin-tier-control/raw/master/scripts/install-easytier-2.7.1-linux.sh \
  -o /tmp/install-easytier-2.7.1-linux.sh && \
sudo bash /tmp/install-easytier-2.7.1-linux.sh --accelerated
```

- 全新安装会交互询问 EasyTier 网络名与网络密钥，密钥输入时不回显；
- `--accelerated` 通过加速镜像下载官方 GitHub Release，镜像不可用或 SHA-256 不符时自动回退官方直连，不会跳过校验；
- 已克隆仓库时也可直接运行 `sudo bash scripts/install-easytier-2.7.1-linux.sh --accelerated`；
- 缺少 `unzip`、`sha256sum` 或下载工具时，脚本会通过现有包管理器自动补齐。

### 无交互、离线与升级

非交互安装时不要把密钥放入命令历史，使用环境变量：

```bash
read -rsp "EasyTier 网络密钥: " EASYTIER_NETWORK_SECRET; echo
export EASYTIER_NETWORK_SECRET
sudo --preserve-env=EASYTIER_NETWORK_SECRET \
  bash /tmp/install-easytier-2.7.1-linux.sh \
  --network-name bintier-server \
  --accelerated
unset EASYTIER_NETWORK_SECRET
```

离线安装使用与当前架构匹配的官方 ZIP（示例为 `x86_64`）；在终端中执行时脚本会继续询问网络密钥：

```bash
sudo bash /tmp/install-easytier-2.7.1-linux.sh \
  --network-name bintier-server \
  --package /tmp/easytier-linux-x86_64-v2.7.1.zip
```

常用行为与选项：

- 已存在 `/opt/easytier/config/<instance>.conf` 时直接重跑脚本即可升级，保留现有配置并自动将 2.6.x 的 `foreign_network_whitelist` 迁移为 2.7.1 的 `relay_network_whitelist`；
- `--dry-run`：只检查环境并输出计划，不修改系统（全新安装需同时提供网络名与密钥）；
- `--instance NAME`：systemd 实例名，默认 `default`；可部署多实例；
- `--peer URI`：为全新配置添加初始 peer，可重复指定；
- `--with-tun`：全新配置启用 TUN/DHCP；默认 `no_tun=true`，作为不创建 TUN 的中继服务端运行；
- `--url URL`：从自定义镜像获取官方 ZIP，仍按内置官方 SHA-256 校验；
- 支持 `x86_64`、`aarch64`、`armv7hf`、`armv7`、`loongarch64`、`riscv64`、`ppc64le`、`mips`、`mipsel`。

### 安装后检查与接入

脚本默认生成并启动 `easytier@default.service`，配置文件为 `/opt/easytier/config/default.conf`（权限 `0600`），默认监听 `11010/tcp+udp`、`11011`、`11012`，`easytier-cli` RPC 仅监听 `127.0.0.1:15888`。请在防火墙或云安全组中仅按需放通节点入口（至少 `11010/tcp+udp`），不要公开 RPC 端口。

```bash
sudo systemctl status easytier@default.service --no-pager
sudo journalctl -u easytier@default.service -n 100 --no-pager
```

确认服务正常后，在管理中心「节点」页登记 `tcp://<服务器IP>:11010`（或实际使用的其他入口）。控制面会验证对端内核精确为 `2.7.1`；节点还必须加入服务器组后才能被房间使用。完整参数、回滚说明与架构支持见 [scripts/README.md](scripts/README.md) 与 [Wiki：部署与运维](wiki/部署与运维.md)。

---

## 生产部署与运维

生产部署的最低要求：

1. **TLS 与同源入口**：由反向代理终止 HTTPS，同源提供管理台静态资源与 `/api`；
2. **网络隔离**：不要将官方 `easytier-web` REST、配置服务端口、SQLite、`/metrics`、中继状态端点直接暴露到公网；
3. **强凭据**：修改官方 `admin` 初始口令；配置至少 16 位随机 `BINTIER_INTERNAL_TOKEN`；`/metrics` 使用独立令牌；
4. **SSE 反代配置**：对 `/api/client/events` 关闭缓冲、缓存与压缩并放宽读超时；
5. **就绪探针**：负载均衡以 `/api/ready` 摘挂实例，`/api/health` 仅用于进程存活；
6. **备份**：定期执行 `node scripts/center-db-backup.mjs backup --keep 14`；恢复前必须停止所有写入方；
7. **多实例**：所有 `control-api` 与受管网关必须共享同一本机 SQLite（WAL）并同步主机时钟；当前仅验证单主机多进程拓扑。

SSE 反向代理片段：

```nginx
location = /api/client/events {
    proxy_pass http://127.0.0.1:18080;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header Connection "";
    proxy_buffering off;
    proxy_cache off;
    gzip off;
    proxy_read_timeout 3600s;
}
```

数据库备份与恢复：

```powershell
# 在线备份（使用 VACUUM INTO，并校验完整性与 SHA-256）
node scripts/center-db-backup.mjs backup --keep 14

# 停机恢复（先停止 easytier-web、control-api、relay-gateway）
node scripts/center-db-backup.mjs restore .runtime/backups/center-et-<UTC时间>.db --yes
```

完整部署、TLS/CSP、多实例跨实例行为、Prometheus 聚合、令牌轮换与未验证边界见：

- [Wiki：部署与运维](wiki/部署与运维.md)

---

## 安全与隐私边界

以下规则同时约束界面、API、通知、错误、日志、指标、审计与管理端：

- 只使用中心下发或中心托管的服务器与配置，不提供手动服务器/对等入口、公网节点扫描、内置聊天或文件传输；
- 客户端界面、列表、通知、错误、诊断与普通 API 响应不显示服务器地址、网络密钥、peer URL、真实 `machine_id`、令牌或 cookie；
- 管理员节点管理页是唯一允许回显 EasyTier 服务器节点接入端点的展示位置；服务器组视图、客户端、审计、日志与指标仍不返回端点；
- 只读共享不显示虚拟 IP、实时流量、连接详情与房主备注；
- 待确认申请不显示成员/地址、不分配配置、不计入成员数；
- 当前设备不能移除或封禁，也不能下线自己的当前会话；
- 登录门禁不可绕过，主界面在会话校验通过前不会挂载；
- 邀请码明文只在创建响应出现一次，数据库只保存哈希；
- 房间所有权不可转让，界面只给出明确提示；
- EasyTier 服务器节点只能通过服务器组使用，节点准入严格要求内核版本为 `2.7.1`；
- 所有房间使用 EasyTier 2.7.1 标准加密模式，历史 Noise 配置会被迁移为标准加密；
- 用户禁用是中心侧本地状态，不会删除房间、设备记录或成员关系；官方 `easytier-web` 不提供禁用或所有权转移 API；
- 强制下线会停止中心控制面会话、关闭 SSE，并阻断官方配置服务在重新登录前的自动重连；已经建立的普通 P2P 数据面连接不属于该承诺范围，除非部署并验证了可强制经过的数据面路径。

详细威胁与隐私说明见 [Wiki：安全与隐私](wiki/安全与隐私.md) 与 `client/SECURITY.md`、`client/PRIVACY.md`。

---

## 构建与测试

### 服务端

```powershell
cd D:\WorkCode\BinTierControl\server\control-api
cargo test

cd D:\WorkCode\BinTierControl\server\relay-gateway
cargo test
```

### 管理中心

```powershell
cd D:\WorkCode\BinTierControl\web\control-web
npm ci
npm run build
npm run lint
npm run test:e2e
```

### 桌面客户端

```powershell
cd D:\WorkCode\BinTierControl\client\ui
npm ci
npm run build
npm run test:e2e

cd D:\WorkCode\BinTierControl\client
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"
cargo test --workspace
```

桌面壳需要 Windows MSVC 工具链：

```powershell
cd D:\WorkCode\BinTierControl\client\crates\bintier-desktop
cargo +stable-x86_64-pc-windows-msvc test --features updater
cargo +stable-x86_64-pc-windows-msvc check --release --features updater
```

### 运维脚本与真实进程验收

```powershell
node --test scripts/center-db-backup.test.mjs
node scripts/e2e-production.mjs
node scripts/e2e-member-fixed-ip.mjs
node scripts/e2e-managed-relay.mjs
node scripts/e2e-relay-failover.mjs
node scripts/e2e-relay-load.mjs
```

受管中继真实 TUN 脚本需要 Windows 管理员权限：

```powershell
node scripts/e2e-managed-relay-tun.mjs
```

最近一次验证基线（2026-12-17）：

| 检查项 | 结果 |
| --- | --- |
| `server/control-api` | 132 passed、0 failed、3 ignored（需真实外部组件的探测项） |
| `server/relay-gateway` | 36 passed、0 failed |
| 客户端 `cargo test --workspace` | 390 passed、0 failed、1 ignored |
| 客户端 UI Playwright | 30 passed |
| 管理中心 Playwright | 24 passed |
| 备份/恢复脚本 | 6 passed |
| Tauri 桌面壳 | MSVC `test` 13 passed，`check` 通过 |
| 真实进程链路 | 生产 13 阶段、固定 IP 15 阶段、受管中继 6 阶段、主备 3 阶段、并发额度 2 阶段通过 |
| 真实 Tauri + Wintun | 已通过单客户端连接真实公网 EasyTier 2.7.1 服务器节点的验证 |

测试命令细节与边界见 [scripts/README.md](scripts/README.md) 与 [Wiki：开发与测试](wiki/开发与测试.md)。

---

## 已知边界

- **跨主机 TUN 吞吐未验证**：单客户端真实 Tauri + Wintun + 公网 2.7.1 服务器节点已通过；双受控 TUN 主机之间的跨机吞吐、多机房时延与同组多节点故障切换仍需独立环境验收。
- **受管中继不是对抗性强制路径**：普通 EasyTier P2P 在客户端可被修改的情况下仍可能绕过透明 TCP 网关；`BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED` 因此默认保持 `false`，不能仅靠界面开关宣称“不可绕过限速/断网”。
- **强制下线侧重控制面**：已验证可阻止官方配置服务自动重连；已建立的 P2P 数据面连接不保证即时断开。
- **多实例范围**：当前仅验证单主机多进程共享 SQLite；跨主机共享数据库、跨机高并发压测、异地备份与自动令牌轮换尚未完成。
- **管理员权限边界**：管理员可查看他人房间但不能修改成员、邀请或房间设置；官方 API 不支持房间所有权转让或跨账号代封设备。
- **房间成员移除**：不会立即切断已建立的 P2P 连接，变更在下次配置同步或重连时生效；不包含子网路由与房间级禁入。
- **更新源与签名**：默认更新源为空，安装包目前未签名；启用自动更新前必须配置真实发布源与签名策略。

完整状态以 [Wiki：常见问题](wiki/常见问题.md) 为准。

---

## 文档导航

### Wiki

- [Wiki 首页](wiki/首页.md)
- [快速开始](wiki/快速开始.md)
- [系统架构](wiki/系统架构.md)
- [客户端使用指南](wiki/客户端使用指南.md)
- [管理台使用指南](wiki/管理台使用指南.md)
- [服务器节点与服务器组](wiki/服务器节点与服务器组.md)
- [用户等级与配额](wiki/用户等级与配额.md)
- [部署与运维](wiki/部署与运维.md)
- [安全与隐私](wiki/安全与隐私.md)
- [开发与测试](wiki/开发与测试.md)
- [常见问题](wiki/常见问题.md)

### 仓库文档

- [脚本说明](scripts/README.md)

## 参与与许可

- 仓库：[Gitee · Ru_Liu/bin-tier-control](https://gitee.com/Ru_Liu/bin-tier-control)
- 问题与建议：优先通过 Gitee Issue 提交，并附版本、复现步骤与脱敏日志；
- 项目代码采用 [Apache-2.0](LICENSE) 许可；
- 第三方组件与分发声明见 [client/THIRD-PARTY-NOTICES.md](client/THIRD-PARTY-NOTICES.md)。
