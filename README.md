# BinTier Control · 中心化组网平台

基于 **EasyTier 2.7.1** 的中心化组网平台：官方 `easytier-web` 承担控制面，自建管理台管理所有服务器节点。

方案文档：[docs/中心化组网平台-开发方案.md](docs/中心化组网平台-开发方案.md)

## 客户端界面

桌面客户端采用 **Google Workspace / Material 3** 视觉语言：浅灰蓝工作区、白色圆角卡片、Google Blue 主色与明暗主题，不使用绿色主导色；一级导航为「概览 / 房间 / 联系人 / 设备 / 设置」，顶部提供全局搜索胶囊（`Ctrl/Cmd+K`）、组网状态、通知、主题与账户入口，窄屏切换为底部五项导航。点击右上角账户进入独立「个人资料」页，展示注册时间、当前等级与有效期、房间余量、成员上限、速率/流量权益和可用服务器组，并可继续进入账户与安全设置。通知中心、运行组件、房间历史、服务入口、账号安全、诊断与登录门禁均使用同一套 Material 3 卡片、表单与弹窗体系，可读性基线为可交互文字不小于 11px。完整说明与验收边界见 [docs/Google-Material-UI改造方案.md](docs/Google-Material-UI改造方案.md)；`docs/Calm-Precision-UI改造方案.md` 与 Hearth、Signal Deck 文档保留为历史方案。

客户端界面只使用中心下发配置，不显示服务器地址、网络密钥、peer URL、`machine_id`、令牌或 cookie；只读共享继续隐藏虚拟 IP、流量与连接详情。浏览器 mock 登录为 `demo / demo123456`。

登录与注册页提供「记住登录状态，下次自动登录」选项（默认开启）。勾选后只把中心会话令牌保存到系统密钥存储，不保存密码；启动时客户端必须调用中心 `/api/client/profile` 校验会话，校验通过前主界面不会挂载。中心返回会话失效时立即清理本地令牌；离线或网络失败只显示恢复失败并允许重试，不会把本地令牌当作已登录。未勾选时令牌只保存在当前进程内存；退出登录会清除持久令牌。自动登录只恢复中心账号会话，不会自动发起组网。

桌面应用对外名称统一为 **BinTierControl**。`crates/bintier-desktop/tauri.conf.json` 的更新源默认留空：没有配置真实更新地址时，客户端不会查询旧 `BinTier` 发布渠道，设置页也不显示旧发布页或在线更新入口。

## 管理台界面

管理中心同步采用 **Google Workspace / Material 3** 视觉语言，与客户端共享浅灰蓝工作区、白色圆角卡片、Google Blue 主色、无衬线字体与明暗主题；不使用绿色主导色。桌面端为左侧七项导航「总览 / 全局 / 节点 / 服务器组 / 房间 / 用户 / 审计」与顶栏，窄屏切换为可横向滚动的底部导航，支持 Hash 路由、可读性基线、统一确认弹窗与完整响应式；普通用户只显示「总览 / 房间」。总览「在线成员」指标整卡可点击并进入在线成员明细；“全局”页统一设置全部房间为 `P2P 优先` 或 `强制中继`；“节点”页仅面向管理员管理中心登记的 EasyTier 服务器节点，不调用用户设备接口、不混入用户设备，登记、更换端点或重新启用前必须通过 EasyTier 2.7.1 内核版本验证，接入端点仅在管理员节点页回显并可编辑，节点只能通过服务器组参与组网。完整说明见 [docs/Google-Material-管理台改造方案.md](docs/Google-Material-管理台改造方案.md)（[客户端方案](docs/Google-Material-UI改造方案.md)）。

管理台创建房间时填写展示名，并必须选择一个可用服务器组；EasyTier 服务器节点只能通过服务器组参与组网，不能单独使用。所有房间统一使用 EasyTier 2.7.1 标准加密模式（`secure_mode=false`），不强制 Noise 独立握手；服务器节点仍必须先通过 EasyTier 2.7.1 内核版本验证才能登记、更换端点或重新启用。组网模式、网段、入口与密钥由中心生成并保留。节点、成员和邀请码使用不透明引用；除管理员节点管理接口外，浏览器响应不返回 `machine_id`、`client_url`、`peer_urls`、`credential_id` 或网络密钥，服务器节点接入端点仅在管理员节点页回显，客户端始终不可见。邀请码明文只在创建响应中显示一次。

## 目录

```
client/               桌面客户端（Tauri 2 + React + Rust workspace）
server/control-api/   Rust 业务后端（axum），对接 easytier-web REST
server/relay-gateway/ Rust 受管中继网关（按房间计量、限速与流量额度）
web/control-web/      React 管理台（Vite + TS）
vendor/               EasyTier 2.7.1 二进制（不入库，见下）
scripts/              构建与运行脚本
.runtime/             运行时数据（数据库、日志，不入库）
docs/                 设计与方案文档
```

## 前置

- Rust（本机用免安装 MSVC 链，见 `scripts/build-api.sh`）
- Node 18+
- EasyTier 2.7.1 Windows 包，解压到 `vendor/easytier-2.7.1-win64/`：

```powershell
gh release download v2.7.1 --repo EasyTier/EasyTier --pattern "easytier-windows-x86_64-v2.7.1.zip" --dir vendor
powershell -Command "Expand-Archive vendor/easytier-windows-x86_64-v2.7.1.zip -DestinationPath vendor/easytier-2.7.1-win64"
```

## 本机开发与演示启动

以下流程使用本机回环地址、开发默认令牌和明文 HTTP，只用于本机开发与演示，不得直接作为生产配置。四个进程，各开一个终端：

```powershell
# 1. 中心控制面（官方 easytier-web）
vendor\easytier-2.7.1-win64\easytier-windows-x86_64\easytier-web.exe `
  --db .runtime\center\et.db --config-server-protocol udp --config-server-port 22020 `
  --api-server-port 11211 --api-server-addr 127.0.0.1 `
  --allow-auto-create-user --internal-auth-token dev-internal-token
```

```powershell
# 2. 业务后端（BINTIER_WEB_DB 必须指向 easytier-web 实际使用的库）
$env:BINTIER_WEB_DB="D:\WorkCode\BinTierControl\.runtime\center\et.db"
scripts\build-api.sh run
```

```powershell
# 3. 管理台
cd web\control-web; npm run dev
```

```powershell
# 4.（可选）让一台节点接入中心（2.7.1 的 config-server token 就是用户名）
vendor\easytier-2.7.1-win64\easytier-windows-x86_64\easytier-core.exe `
  --config-server udp://127.0.0.1:22020/<用户名> --machine-id <uuid> --hostname <name> --no-tun
```

打开 http://localhost:5173 注册自己的账号；管理员使用官方初始 `admin` 账号登录后应立即修改口令。不要沿用官方默认口令，也不要把默认口令写入脚本、文档或生产配置。非回环监听时，控制面会在启动阶段直接拒绝仍在使用官方默认 `admin` 口令的数据库。

### 生产部署要求

- 管理台静态文件与 `/api` 应通过同一 HTTPS 入口提供，由反向代理终止 TLS；`control-api` 默认只监听 `127.0.0.1` 或私网地址。不要把官方 `easytier-web` REST 接口、配置服务端口、SQLite 文件、`/metrics` 或受管中继状态端口直接暴露到公网。
- 非回环 `BINTIER_LISTEN` 必须显式配置至少 16 位的高强度 `BINTIER_INTERNAL_TOKEN`，并与 `easytier-web` 保持一致；开发默认 `dev-internal-token` 只允许本机回环使用。启动时会只读检查 `BINTIER_WEB_DB` 中官方中心必需表，路径错误不会静默创建空库。
- 优先同源部署，浏览器跨域默认关闭；只有管理台或受信工具必须跨 Origin 时，才在 `BINTIER_CORS_ORIGINS` 中逐项列出精确 Origin。前端静态资源需由入口层配置 CSP 与安全响应头。
- 探针、防火墙边界、停机顺序、TLS 参考配置与凭据轮换见 [docs/多实例部署与运维.md](docs/多实例部署与运维.md)。

## 环境变量（control-api）

| 变量 | 默认 | 说明 |
|---|---|---|
| `BINTIER_LISTEN` | `127.0.0.1:18080` | 后端监听地址 |
| `BINTIER_EASYTIER_WEB_URL` | `http://127.0.0.1:11211` | easytier-web 基地址 |
| `BINTIER_INTERNAL_TOKEN` | `dev-internal-token` | 与 easytier-web 的 internal-auth-token 一致；非回环监听必须显式配置至少 16 位随机值，禁止使用开发默认值 |
| `BINTIER_WEB_DB` | `.runtime/center/et.db` | 官方 easytier-web 的 SQLite 库（建议绝对路径） |
| `BINTIER_CONFIG_SERVER_URL` | `udp://127.0.0.1:22020` | 登录成功后下发给客户端的 config-server 入口（不含账号令牌；客户端展示层不显示） |
| `BINTIER_EASYTIER_BIN_DIR` | 自动查找 `vendor/easytier-2.7.1-*` | 控制面做服务器节点准入验证所用的 EasyTier 2.7.1 `easytier-core` 与 `easytier-cli` 目录；生产部署建议显式配置，缺失时节点登记、更换端点或重新启用会以 `503` 失败关闭 |
| `BINTIER_AUDIT_RETENTION_DAYS` | `180` | 审计日志保留天数（正整数）；启动时与每 6 小时分批清理一次 |
| `BINTIER_METRICS_TOKEN` | 空 | `/metrics` 的独立访问令牌；未设置时不挂载指标路由（返回 404）。不要复用 `BINTIER_INTERNAL_TOKEN` |
| `BINTIER_METRICS_TOKEN_PREVIOUS` | 空 | 指标令牌轮换窗口内仍可接受的旧令牌；必须与 `BINTIER_METRICS_TOKEN` 同时配置且不能相同，抓取端完成切换后移除 |
| `BINTIER_CORS_ORIGINS` | 空 | 浏览器跨域 Origin 白名单，逗号分隔的精确 `http(s)://host[:port]`；空表示不启用 CORS，拒绝通配符、路径、查询参数与内嵌凭据。同源部署无需配置 |
| `BINTIER_RELAY_ENABLED` | `false` | 是否声明部署了受管中继网关 |
| `BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED` | `false` | 是否显式验证并开放等级速率/流量额度写入；不能替代不可绕过数据面验收 |
| `BINTIER_RELAY_BIND_HOST` / `BINTIER_RELAY_PUBLIC_HOST` | `127.0.0.1` / 空 | 网关本机监听主机与写入内核配置的入口主机；均不进入展示响应 |
| `BINTIER_RELAY_PORT_START` / `BINTIER_RELAY_PORT_END` | `41000` / `41999` | 房间节点路由端口池 |

## 环境变量（relay-gateway）

受管网关与官方中心、控制面共用 SQLite；完整说明见 `docs/受管中继数据面.md`。

| 变量 | 默认 | 说明 |
|---|---|---|
| `BINTIER_RELAY_DB` | `.runtime/center/et.db` | 与官方中心、控制面共用的 SQLite 数据库 |
| `BINTIER_RELAY_RECONCILE_MS` | `500` | 策略与路由对账周期，最小 100 毫秒 |
| `BINTIER_RELAY_LEADER_LEASE_MS` | `10000` | 单活领导租约时长，范围 300 至 300000 毫秒；备用实例在租约到期后接管 |
| `BINTIER_RELAY_MAX_CONNECTIONS_PER_ROOM` | `512` | 单房间连接上限 |
| `BINTIER_RELAY_MAX_TOTAL_CONNECTIONS` | `8192` | 全局连接上限 |
| `BINTIER_RELAY_MAX_PENDING_CONNECTIONS` | `4096` | 等待首包的全局连接上限 |
| `BINTIER_RELAY_CONNECT_TIMEOUT_MS` | `5000` | 上游连接超时 |
| `BINTIER_RELAY_FIRST_BYTE_TIMEOUT_MS` | `10000` | 连接首包等待超时 |
| `BINTIER_RELAY_IDLE_TIMEOUT_MS` | `300000` | 最后成功转发后的空闲关闭阈值，范围 1 秒至 24 小时 |
| `BINTIER_RELAY_STATUS_LISTEN` / `BINTIER_RELAY_STATUS_TOKEN` | 空 | 可选状态监听与 Bearer 令牌；非回环监听必须配置令牌 |
| `BINTIER_RELAY_STATUS_TOKEN_PREVIOUS` | 空 | 状态端点令牌轮换窗口内仍接受的旧令牌；启用状态监听时必须与当前令牌同时配置且不能相同 |

## 已实现

**P1**
- 用户登录 / 注册 / 退出（会话持久化在中心库，闲置 7 天或登录满 30 天失效）；注册密码长度 6..=128。客户端可显式勾选“记住登录状态，下次自动登录”：只将中心会话令牌保存到系统密钥存储，不保存密码；启动恢复必须经 `/api/client/profile` 中心校验，401/403 清理本地令牌，离线时不放行主界面。未勾选时令牌仅保留在当前进程内存；自动登录不会自动组网
- **客户端登录门禁**：`GET /api/client/center-info` 只对有效会话下发 config-server 入口；未登录或会话过期返回 `401`，客户端不能拉起中心组网
- **操作限流**：服务端用共享 SQLite 滑动窗口限制登录失败（同账号 10 次/15 分钟）、注册（5 次/小时）、邀请码兑换（同设备 20 次/分钟）、加入审批（同房主 30 次/分钟）与好友申请（20 次/分钟）；共享同一数据库的控制面实例通过 `BEGIN IMMEDIATE` 原子占用同一窗口，表中只存键的 SHA-256 摘要，不保存原始账号、设备标识或地址；存储不可用时按受限处理。登录尝试在认证前占用名额，成功后清零，避免并发绕过；超限返回 `429`，不触碰上游，并记录登录失败审计。登录入口另有每实例进程内 300 次/分钟的突发保护，先于共享数据库与 Argon2 校验拒绝过量请求；账号级共享窗口仍是跨实例的主要防暴力约束
- **客户端房间管理**：`GET/POST /api/client/networks`、`PUT/DELETE /api/client/networks/{id}`、`POST /api/client/networks/{id}/join|leave`、`DELETE /api/client/networks/{id}/members/{member}`
  - 客户端只能看到、操作**自己账号**的房间；管理员在客户端里同样只管理自己的房间
  - 客户端启动、登录、重新登录或重新打开设置页都不会自动拉起组网内核；只有显式进入已加入的可连接房间，或执行创建 / 加入 / 兑换邀请码等需要同步配置的显式操作时，才会发起中心内核连接。退出或删除最后一个可连接房间时自动断开；只读共享与待确认申请不会触发连接，运行组件缺失或管理员权限不足仍按既有提示处理。设置中的 `auto_connect` 仅表示“进入房间后的断线自动重连权限”，不代表登录后自动组网
  - 托盘“退出”和界面“退出应用”共用一条幂等退出路径：先阻止新的连接与后台采样，再在有限时间内断开中心组网并停止内核；清理超时由独立 watchdog 兜底结束进程，未正常收尾的内核由 Windows Job Object 回收。登录门禁页同样提供退出应用操作，重复点击不会叠加清理
  - 房间视图带 `is_owner`：自己的房间为 `true`，好友共享/邀请加入为 `false`。官方 2.7.1 无所有权转移或共同管理员 API，当前版本不支持转让；账号异常时通过管理员重置密码恢复，其他成员无法接管
  - 创建房间必须选择服务器组；EasyTier 服务器节点只能通过服务器组参与组网，不能单独使用。组网模式、对等入口、网络密钥、虚拟网段全部由中心决定；客户端既不填写也看不到
  - 每个房间自动分配不冲突的 `10.144.x.0/24` 网段；网络密钥由中心生成，随配置推送给成员内核
  - 设备必须先连接过一次中心（配置服务心跳登记）才能加入房间；未登记时返回 `409` 与可操作提示
  - 加入/退出后由官方配置服务把新网络推送给运行中的内核，无需重新登录
  - **重命名**只改官方 `display_name`；中心从库里拼回组网模式、网段与对等入口，客户端无法修改这些字段，`network_secret: null` 表示保留原密钥
  - **轮换网络密钥**：`POST /api/client/networks/{id}/rotate-secret`，房主专属。新密钥只写入官方控制面，不返回客户端、不写审计；轮换后重新下发所有 `connect` 好友共享，只读共享跳过。已有成员与本机内核需要重连后才会使用新密钥；部分共享同步失败时返回失败数，界面提示下次同步重试
  - **删除房间**由房主发起：删除后撤销全部好友共享并同步移除对方 managed 实例，审计记录 `network.delete`
  - **移出成员**按成员列表的 `device:<machine_id>` 标识调用官方成员删除；好友共享成员仍走撤销共享，避免误伤好友的其它设备
  - **成员详情与固定虚拟 IP**：`GET /api/client/networks/{id}/members` 返回系统、EasyTier 版本、最后在线、房主备注与固定/自动地址状态；房主通过 `PATCH /api/client/networks/{id}/members/{member}` 编辑可连接成员的备注（≤60 可见字符）与固定虚拟 IP，`virtual_ipv4: ""` 清除固定地址并恢复自动分配。服务端校验地址必须位于房间网段且不能是网络/网关/广播地址，与其他成员冲突返回 `409`，房间成员租约锁串行化控制面写路径；成员移出、共享退出/撤销后地址与备注回收并可复用；审计仅记录 `network.member.ip.update`（`member.ip.fixed` / `member.ip.auto`）与 `network.member.note.update`（`member.note.set` / `member.note.clear`），不含 IP、备注原文或设备标识。只读共享与待确认申请不展示系统/版本/最后在线/备注/编辑入口；非房主可连接共享查看者可看可连接成员基础详情但看不到房主备注、不能编辑。移出成员不等于立即断开已建立的 P2P 连接，变更在下次配置同步或重连时生效。本能力不包含子网路由与房间级禁入。详见 [docs/房间成员详情与固定虚拟IP.md](docs/房间成员详情与固定虚拟IP.md)
  - **账号名即组网名**：创建 / 加入房间后自动把成员 `hostname_override` 写成账号名；`POST /api/client/networks/sync-hostname` 用于修复升级前加入的成员；管理员手工改过的非空显示名保留
- **好友与房间共享**：`GET /api/client/friends`、`POST /api/client/friends/requests`、`POST /api/client/friends/requests/{id}/respond`、`DELETE /api/client/friends/{user_id}`、`POST /api/client/networks/{id}/share`、`DELETE /api/client/networks/{id}/share/{friend_user_id}`
  - 好友关系与申请存储在 `bintier_friend_requests` / `bintier_friendships`；按账号名精确查找，禁止加自己、重复申请与重复好友
  - 共享不使用官方 `network_members`（跨用户设备无法通过归属校验），而是通过 easytier-web 内部 managed-config PATCH 把房主网络作为额外实例推送给好友设备；只增删共享实例，不覆盖好友自己的网络
  - 共享地址从房主网段内分配（跳过官方成员与已有共享），状态区分 `pending` / `active`；好友在客户端「组网 → 好友共享」中看到并只能退出（只读共享可以移除）
  - **共享权限**：共享接口支持 `access` = `connect`（默认，可加入组网）或 `view`（只读查看）。只读共享不下发 managed-config、不分配虚拟 IP，也不返回网络标识、网段与组网模式；好友能看到房间名称、房主与在线数，但 `join` 会返回 409
  - 调整已有共享的权限对该好友的所有设备生效；可加入 → 只读会同步删除对方设备上的实例，只读 → 可加入会补发配置并重新分配 IP
  - 好友必须至少连接过一次中心（存在配置修订）才能接收共享；好友删除、退出或房主撤销都会同步删除 managed 实例
- **客户端邀请码**：`GET/POST /api/client/networks/{id}/invites`、`GET /api/client/networks/{id}/invites/{invite_id}/uses`、`DELETE /api/client/networks/{id}/invites/{invite_id}`、`POST /api/client/invites/redeem`、`POST /api/client/networks/{id}/shares/{share_id}/approve|reject`、`POST /api/client/networks/{id}/shares/resync`
  - 房主生成带有效期与使用次数上限的邀请码，可选「加入需房主确认」；明文只在创建响应里返回一次，库里只存 SHA-256，收起邀请区、吊销对应邀请码或离开房间后界面立即丢弃明文与二维码，重新展开不会恢复；吊销、兑换、通过与拒绝都记审计
  - 直接加入的邀请码兑换后复用好友共享的 managed-config 推送路径；需确认的邀请码只创建 `requested` 申请，不分配 IP、不下发配置，房主通过后才转为待下发并同步
  - 拒绝、邀请者撤回申请、吊销邀请码或撤销房间/网络都会退回待审批占用的邀请名额；被拒或撤回后重新申请要重新占一次名额。待确认申请不计入成员数，也不出现在设备房间列表里
  - 房主通过后若配置下发失败，共享停留在「同步中」，成员面板提供「重试下发」；批准与撤回在同一事务里校验状态，不会出现撤回后仍被拉进房间
  - 待确认申请数量增加时，房主客户端的通知中心会收到「有新的加入申请」，点击跳到对应房间；数量下降只更新基线，不重复提醒
- 房间列表带 `sync_failed_count`（仅房主视角，只统计留下 `last_error` 的待下发共享）；数量增加时客户端通知中心收到「房间同步失败」，房主可对整屋调用 `shares/resync` 重试，成员接口同时返回 `sync_failed` 供成员面板标记
  - 同一个邀请码兑换多次不会重复计数；吊销邀请码会撤销由它创建、仍生效的共享实例并取消待审批申请
  - 房主可按邀请码查看使用记录：账号、设备名、确认状态、共享状态与时间；接口只返回展示字段，不含 `machine_id`、`share_id`，非房主不可见
- **我的设备**：`GET /api/client/devices`、`PUT /api/client/devices/{machine_id}/alias`、`DELETE /api/client/devices/{machine_id}`、`GET /api/client/devices/blocked`、`DELETE /api/client/devices/blocked/{machine_id}`
  - 只返回当前会话账号的设备；在线状态来自官方实时 sessions 并按 `user_id` 过滤，离线设备保留最后心跳时间
  - 响应白名单字段：显示名、别名、主机名、系统、EasyTier 版本、在线、最后在线与所在房间；不含 `user_id`、`client_url`、令牌或网络密钥
  - 重命名写官方 `devices.alias`（≤64 字符），只影响设备列表展示，不修改房间成员显示名，也不改变「账号名即组网名」的约束
  - 删除请求体 `{block, current_machine_id}`：`block=false` 移除登记，`block=true` 同时写入官方封禁表；当前设备由服务端与客户端双重拒绝。删除成功后补清官方房间成员、好友共享/邀请申请与设备控制面会话；官方返回 409 时提示先在该设备断开组网
  - 封禁列表只返回主机名、封禁时间、尝试次数与最近尝试时间；`key` 仅用于解除封禁，不展示 machine_id。解除封禁后设备重新连接会重新登记
- **账号安全（客户端）**：`center_security`、`center_password_change`、`center_session_revoke`、`center_sessions_revoke_others`
  - 登录会话列表只返回展示标签、登录 / 最近活动时间与「当前设备」标记；不含 Bearer 令牌、cookie 或 `machine_id`
  - 修改密码校验当前密码后写入官方 `users` 表的 argon2 哈希；当前密码错误是 400（不是 401），成功后保留当前会话并下线其他会话
  - 登录历史取审计表中本人的 `auth.login` / `auth.register`，包含失败记录，最多 20 条；不展示 IP、客户端地址或令牌
- **运行连接诊断（客户端）**：`run_diagnostics` 汇总客户端环境、管理员权限、密钥保护、运行组件、中心会话/设备登记与组网/房间运行态
  - 本地检查一次性取快照；中心侧只在锁外做一次只读设备列表探测，不新增服务端端点
  - 异常项附带下一步动作（去运行组件 / 去房间按需授权并连接 / 重新检查）；报告可复制
  - 报告不含服务器地址、网络密钥、`machine_id`、对等入口或令牌；读取内核目录失败时按「未安装」报告而不是让诊断整体失败
- **服务快捷入口**：`GET/POST /api/client/services`、`PUT/DELETE /api/client/services/{id}`
  - 书签属于登录账号，只能绑定本人创建的房间；字段为名称、类型、地址、端口、用户名与备注
  - 类型白名单 `http` / `https` / `rdp` / `ssh` / `smb` / `custom`；地址只接受主机名或 IPv4，拒绝 URL、端口与路径；端口 1..65535（`custom` 可为 0）
  - 房间删除后书签保留，响应里 `room_name` 为空，界面提示「房间已删除」并只允许复制地址
  - 打开 / 复制时客户端先从中心取回书签，再交给系统客户端；响应不含服务器地址、密钥或 `machine_id`
- **延迟 / 流量历史（客户端）**：`center_history`
  - 客户端后台每 30 秒采样一次逐房间累计收发计数与用户设备平均延迟，写入本机 `~/.bintier/center-history.jsonl`
  - 按登录账号与房间实例名隔离；只保留最近 24 小时，文件超限自动裁剪；不依赖组网页是否打开
  - 速率在读取时由累计计数器差分；计数器回退或采样中断（间隔 >5 分钟）返回 `null`，界面断线而不是补 0
  - 响应只含房间实例名、设备数、平均延迟、速率与连接事件，不含服务器地址、对端地址、密钥或 `machine_id`
- **连接事件（客户端）**：随 `center_history` 一起返回
  - 后台采样把「房间集合变化」写成连接 / 中断事件，存 `~/.bintier/center-events.jsonl`，同样按账号隔离、保留约 24 小时（每小时按时间窗裁剪）
  - 持续在线不会重复记录；退出登录、停止组网、退出应用或切换账号都会把上一段连接记成中断
  - 落盘行带登录账号（读取时按账号隔离）；界面时间线只有房间实例名与时间，不含服务器地址、对端地址或密钥
- 总览：在线设备、房间、在线成员、控制面状态
- **在线设备（管理台）**：只返回主机名/别名、所属账号、在线状态、EasyTier 版本、操作系统与最后在线时间，并以不透明 `device_ref` 定位操作；不返回机器 ID 或接入地址。用户设备与管理员登记的 EasyTier 服务器节点使用不同接口和页面，不会出现在「节点」页
- **EasyTier 服务器节点与服务器组（动态绑定）**：管理员登记中心托管的 EasyTier 2.7.1 服务器节点并组合成服务器组（如「华南节点」）；`GET/POST/DELETE /api/server-nodes*`、`GET/POST/PATCH/DELETE /api/server-groups*`、`PUT /api/server-groups/{id}/nodes` 管理节点与成员，客户端 `GET /api/client/server-groups` 只看到组名、说明与启用节点数。登记、更换端点和重新启用节点前，控制面用受控 2.7.1 探针以随机网络和标准加密（`secure_mode=false`）连接目标节点并读取对端版本，仅版本精确为 `2.7.1` 才保存；验证失败或验证组件缺失分别返回 `409` / `503`，错误不包含端点与密钥。节点视图返回 `kernel_version`、`verified`、`verified_at` 供管理员页展示。房间只绑定服务器组引用，不复制节点快照；成员新增、移除、启停或端点变化后立即刷新所有绑定房间的官方 `networks.peer_urls`，官方 central reconciler 每 5 秒发布新修订，客户端在下次配置同步或重连时使用组内当前全部启用节点；另有启动时与每 30 秒兜底对账。仍被房间绑定的组不能变为零可用节点或删除；端点仅对管理员节点管理接口回显，客户端、服务器组视图、日志、指标与审计均不返回。详见 [docs/服务器组动态绑定.md](docs/服务器组动态绑定.md)

**P2 · 房间**
- 房间列表：房间名、网络标识、模式、网段、成员数、加密状态
- 创建房间：客户端与管理台填写房间展示名，并且必须选择中心下发的可用服务器组；EasyTier 服务器节点只能通过服务器组使用。组网模式、网段、对等入口和密钥全部由中心决定，管理台与客户端响应不回传对等入口和密钥
- **标准加密与 EasyTier 2.7.1 节点准入**：客户端与管理台建房、改名、轮换密钥以及房间迁移统一使用 EasyTier 2.7.1 标准加密（`secure_mode=false`），好友可连接共享的 managed config 固定注入 `secureMode.enabled=false`，不强制 Noise 独立握手；客户端内核固定为 EasyTier 2.7.1，服务器节点也必须通过受控 2.7.1 探针以标准加密连接并完成版本探测才能写入或启用。控制面启动时通过 `bintier_room_runtime_migrations` 中的 `room-standard-2.7.1-v3` 一次性迁移，把历史房间恢复为标准加密，并将原有服务器节点停用、清除验证状态；管理员需重新启用并验证通过后再使用。版本不是 2.7.1 的节点不能作为平台服务器节点使用。
- **编辑房间**：管理台只支持重命名，服务端从现有房间回填并保留其余配置；`POST /api/client/networks/{id}/rotate-secret` 仍为客户端房主的显式密钥轮换动作
- **房间详情（管理台）**：成员使用不透明 `member_ref`，展示展示名、虚拟地址（固定/自动）、系统、EasyTier 版本、最后在线、备注、在线状态、延迟、流量、加入方式与移除操作，不返回 `machine_id` 或凭据 ID；管理员对他人房间为只读，自己的房间可整行编辑固定虚拟 IP 与备注（仅提交发生变化的字段）
- **邀请码**：按天设有效期生成，列表使用不透明 `credential_ref`，不返回原始凭据 ID；明文只在创建响应和一次性展示卡中出现，可吊销并显示可复用标记与在线数
- **用户设备与运行实例**：`device_ref` 只用于不透明定位用户设备，响应不含机器 ID 或接入地址；管理员节点管理接口只返回 `bintier_server_nodes` 中的 EasyTier 服务器节点

**P3 · 多用户**
- 用户体系直接复用官方 `users` 表（与 easytier-web 共用库、共用 argon2 哈希），平台注册即可登录官方控制面
- 登录时用该用户自己的账号口令建立**独立的官方会话**，房间的创建/成员/邀请码等写操作全部以该用户身份执行
- 房间读接口直读 `et.db`：普通用户只能看到自己的房间，管理员（`admins` 组）看到全部房间并显示归属用户
- 管理员打开他人房间时为**只读视图**（官方多租户模型下管理员没有跨租户写权限），自己的房间可正常管理
- 跨用户访问他人房间返回 `404`，不泄露房间是否存在
- **用户管理（管理台）**：`GET /api/users`、`POST /api/users`、`GET /api/users/{id}`、`POST /api/users/{id}/password|disable|enable`、`GET/POST /api/user-tiers`、`PATCH/DELETE /api/user-tiers/{tier_id}`、`PUT /api/users/{id}/tier`、`PUT /api/users/{id}/room-limit`、`DELETE /api/users/{id}/sessions/{session_id}`、`POST /api/users/{id}/sessions/revoke-all`
  - 列表含角色、禁用状态、已创建房间数、所属等级 `tier`、限时到期时间 `tier_expires_at`、单独上限 `max_owned_rooms`（`null` 表示跟随等级）、实际生效上限 `effective_max_owned_rooms` 与来源 `room_limit_source`（`user` / `tier`），管理台支持按全部 / 管理员 / 普通账号 / 已禁用筛选；`POST /api/users` 由管理员创建账号，初始密码（6..128 位）只在创建请求中出现，响应、审计与列表均不回显
  - 默认创建「普通」「Plus」「Pro」三个等级，并可继续创建自定义等级；默认「普通」不可删除，新注册和管理员新建账号始终归入默认等级，等级只能在后台调整。每级独立配置最大房间创建数（`0..=10000`）、单房成员上限（`1..=10000`）和可用服务器组范围，不再存在全局房间上限。详见 [docs/用户等级制度.md](docs/用户等级制度.md)
  - 房间创建数按“账号单独上限优先，否则归属等级上限”在同一共享 SQLite 每用户租约锁内原子校验并返回 `409`；单独值或等级值为 `0` 表示禁止新建，调低不删除或转移已有房间。单房成员上限取房主当前实际生效等级，包含房主设备与可加入共享，待确认申请和只读共享不占席位；可用服务器组限制在新建房间与管理台可见组范围时生效，不回收或改写已有房间
  - 调整到非默认等级可设置 1 秒至 10 年的有效期，省略 `duration_seconds` 或传 `null` 表示永久；默认等级不可限时。权限读取在到期瞬间立即按默认等级计算，后台定时任务再分批原子落库并写 `user.tier.expire` 审计。到期或等级变更不会删除房间、移出已有成员或改变服务器组动态绑定
  - 详情只返回账号、设备、房间、活动会话列表与登录记录，不含密码哈希、`machine_id`、`client_url`、`peer_urls` 或网络密钥；会话列表只含设备展示标签、登录 / 最近活动时间与当前会话标记，不含 Bearer 令牌、cookie 或 `machine_id`
  - 管理员可下线单个会话或目标账号的全部会话（目标是自己时保留当前会话及其设备连接），客户端账号安全中的终止其他会话、修改密码吊销其他会话，以及管理员重置密码吊销会话采用同一闭环：控制面先把目标设备的临时阻断写入官方 `blocked_devices` 并在 `bintier_forced_offline` 记录本系统创建状态，再吊销会话、立即断开 SSE，并请求 EasyTier 配置服务断开当前活动配置会话；同一设备仍有其他有效会话时不会误断。
  - 临时阻断会让官方配置服务拒绝该设备的心跳与自动重连，直到设备持有有效账号凭据重新登录，或管理员重新启用账号。重新登录只释放本系统创建的临时阻断，不会删除用户原有的永久设备封禁；禁用账号会拒绝后续登录并阻断在线设备，启用后释放本系统创建的临时阻断。不能禁用当前账号或最后一个可登录管理员。重置密码由管理员直接设置（6..128 位），目标账号的其他会话全部下线。
  - 该闭环已通过真实 `easytier-web` 与真实 `easytier-core` 验证：下线后在观察窗口内没有恢复配置会话，重新登录后自动恢复；禁用后重连被拒，重新启用后恢复。它验证的是官方配置服务会话与重连阻断；真实 TUN 数据面的即时断流仍属于独立数据面验收范围。创建 / 禁用 / 启用 / 重置 / 等级及房间上限调整 / 限时等级到期 / 会话下线都会写审计（`user.create` / `user.password.reset` / `user.disable` / `user.enable` / `user_tier.create` / `user_tier.update` / `user_tier.delete` / `user.tier.update` / `user.tier.expire` / `user.room_limit.update` / `user.session.revoke` / `user.session.revoke_all`）
  - **速率与流量额度**：等级支持可选的总上行、总下行、周期流量额度与每日/每月 UTC 周期，初始默认均不限制；受管房间先以官方可编译的 `Standalone` 无入口状态创建，完成服务器组绑定和网关路由记录后才切换到网关入口，能力关闭或对账失败时写回 `Standalone` 空入口。初始化失败会补偿删除新房，周期对账清理删除房间遗留的策略与路由；房间入口、路由端口租约在同一 SQLite 事务内提交或回滚，网关只激活官方 `networks` 中仍存在的房间，避免清理中断留下的路由继续监听。网关通过共享 SQLite 领导租约保持单活并支持主备切换，支持同房间跨连接与跨节点路由共享限速、原子额度、连接/首包限制、按最后活动重置的空闲超时与撤销断流。`e2e-managed-relay.mjs` 已完成实际计量、额度耗尽断连且不超发及到期撤路；`e2e-managed-relay-tun.mjs` 在管理员权限与真实 Wintun 上完成双节点受管握手、真实上下行 SHA-256、上下行限速和额度阻断，但只代表诚实客户端本机多进程路径，不证明跨主机吞吐或恶意客户端不可绕过。EasyTier 2.7.1 的普通 P2P 仍存在绕过透明网关的上游边界，因此 `BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED` 默认 `false`，不得作为“不可绕过断网/限速”承诺

**P3 · 设备与审计**
- **踢下线**：管理员可断开任意在线设备，设备所有者也可操作自己的设备；设备会自动重连
- **封禁设备**：设备所有者可封禁自己的设备（官方接口限制，管理员不能代封他人设备），封禁后重连被拒绝
- **删除房间**：房间所有者可在详情页删除房间
- **审计日志**：登录/注册、房间创建/删除、成员增删改、邀请码生成/吊销、设备移除/封禁/解除封禁、管理员重置密码/禁用/启用、用户等级与房间上限调整、限时等级到期、EasyTier 服务器节点与服务器组变更全部落库（`et.db` 的 `bintier_audit_log`），管理员可在「审计日志」页查看

**P2 · 可观测性**
- **请求 ID**：每个响应带 `x-request-id`（服务端生成的 UUID，覆盖客户端传入值，避免日志注入）；访问日志 span 只记录 `request_id`、HTTP 方法、路由模板与状态码，不记录查询串、真实路径参数、请求头或地址
- **日志卫生**：启动日志不再输出监听地址、上游地址或数据库路径；上游 easytier-web 报错只记录状态类别（`upstream_status_<code>` / `transport_error`），不把可能包含 `peer_urls`、地址或密钥的响应体写入日志
- **健康检查与就绪探针**：`GET /api/health` 是存活探针，返回 `{ok, service, version, uptime_seconds}`，不做外部依赖探测；`GET /api/ready` 是就绪探针，只读检查共享 SQLite 与官方 `easytier-web` 内部接口，就绪返回 200、任一失败返回 503，响应只含服务名、版本与布尔 `checks.database` / `checks.easytier_web`，不返回地址、路径或令牌
- **API 防护基线**：单个请求体上限 64 KiB；所有 API 响应（含 404、413、CORS 预检与错误响应）统一带 `Cache-Control: no-store`、`X-Content-Type-Options: nosniff`、`Referrer-Policy: no-referrer`、`X-Frame-Options: DENY`、`Content-Security-Policy: default-src 'none'; frame-ancestors 'none'` 与 `Cross-Origin-Resource-Policy: same-origin`。CORS 默认关闭，开启后只接受 `BINTIER_CORS_ORIGINS` 中的精确 Origin、方法与请求头
- **优雅停机**：`control-api` 收到 `Ctrl+C` 或 `SIGTERM` 后停止接收新连接，并主动结束活动 SSE 长连接，避免实时流阻塞进程退出。生产环境应先从入口摘除实例并完成排空，再停止官方中心
- **指标**：`GET /metrics`（需 `Authorization: Bearer <BINTIER_METRICS_TOKEN>`；轮换窗口内也可使用 `BINTIER_METRICS_TOKEN_PREVIOUS`；未配置当前令牌时路由不存在），Prometheus 文本格式 0.0.4，包含 `control_api_info`、`control_api_uptime_seconds`、`control_api_http_requests_in_flight`、`control_api_active_sessions`、`control_api_http_requests_total{method,route,status}`、`control_api_http_request_duration_seconds` 直方图、`control_api_login_attempts_total{result}`、`control_api_register_attempts_total{result}` 与 `control_api_rate_limited_total{result}`
  - 路由标签只用路由模板（未匹配统一为 `unmatched`），不使用用户名、令牌、`machine_id`、网络/邀请码 ID 或地址；抓取 `/metrics` 本身不计入指标
  - 指标令牌独立于内部令牌；支持在有限轮换窗口内同时接受当前与旧令牌，操作步骤见 `docs/多实例部署与运维.md`；`/metrics` 不应暴露到公网，建议只监听本机或由反向代理限制来源
- **审计保留与导出**：`bintier_audit_log` 增加时间与操作者索引；按 `BINTIER_AUDIT_RETENTION_DAYS` 分批清理，避免长时间占用与官方 easytier-web 共用的 SQLite 写锁
  - 管理台「审计日志」可按开始/结束日期导出 CSV 或 JSONL（`GET /api/audit/export?from=&to=&format=csv|jsonl&limit=`，仅管理员；默认 10000 行、上限 100000 行、响应上限 32 MiB）
  - 导出前脱敏：`scheme://...` 与 `IP:端口` 替换为 `[redacted]`，UUID 替换为 `[device]`；CSV 对以 `= + - @` 开头的字符串加单引号防公式注入，并设置 `Content-Disposition: attachment`、`Cache-Control: no-store`、`X-Content-Type-Options: nosniff`
  - 导出动作本身写入审计 `audit.export`（只记行数与筛选条件）；返回 `x-audit-truncated: true` 表示达到行数上限

**P2 · 实时推送（SSE）**
- 服务端 `GET /api/client/events`：仅接受 `Authorization: Bearer`，返回 `text/event-stream`、`x-accel-buffering: no`，每 15 秒注释心跳；共享同一 SQLite 的控制面实例对同一用户合计最多 8 条并发连接（超限 429），名额以 30 秒租约记录、每 10 秒续期，断开即释放，实例异常退出后最迟 30 秒回收
  - 事件只携带失效提示：`ready` / `resync`、`friends`、`rooms`、`notifications`，`data` 只有 `{"revision":N}`；`session` 事件带 `{"reason":"revoked|expired"}` 后关闭流。帧内不含用户名、令牌、`machine_id`、地址或密钥
  - 好友申请/处理/删除、共享/撤销共享、邀请码兑换/审批/拒绝/吊销、房间创建/加入/退出/删除、密钥轮换、成员移除、设备移除与封禁、会话吊销都会向相关用户发布提示；共享同一 SQLite 的控制面实例每 200ms 拉取失效事件并分发给各自本地 SSE 连接，事件保留 1 小时后清理；队列满或存储失败只跳过实时提示，客户端既有轮询降级继续生效
  - 共享事件表只保存事件类别、目标类型、会话 ID 的 SHA-256 摘要、固定原因码与时间，不保存明文会话 ID、令牌、账号、地址或机器标识
  - 连接名额表 `bintier_control_sse_leases` 只保存随机租约 ID、内部用户序号与到期时间，不保存会话 ID、令牌、机器标识或地址；续期发现租约已过期或被接管时主动关闭该流，由客户端重连重新取得名额
  - 会话失效即时断开：退出登录、挤下线、改密码、管理员重置密码/禁用、移除设备都会向对应会话发送 `session` 事件，并通过共享通道关闭其他控制面实例上的同一会话 SSE；另每 30 秒用只读 `is_valid` 校验会话（不刷新 `last_seen`，不延长闲置过期）
  - 指标新增 `control_api_sse_connections` 与 `control_api_sse_lagged_total`；SSE 请求只计请求数，不计入耗时直方图
- 桌面客户端：后台线程订阅 SSE，事件名映射为固定 `CenterSyncTopic` 并通过 `bintier://event` 的 `center-sync` 事件通知界面，界面收到后触发既有的通知/好友/房间刷新（并发刷新自动合并为一次补刷新）
  - 断线按 1→2→4→8→16→32→60 秒退避重连；服务端返回 404/405/非 SSE 时视为不支持并静默降级；原 15 秒/60 秒轮询与 `visibilitychange` 刷新保持不变作为兜底
  - 流读取不持有 `Backend` 锁；登录/退出/会话失效会递增会话代际使旧流作废；令牌只存在客户端内存并放在 Authorization 头，不进入 URL 或日志
- 反向代理：SSE 路径需关闭缓冲并放宽读超时，例如 Nginx `proxy_buffering off; proxy_cache off; gzip off; proxy_read_timeout 3600s; proxy_set_header Connection "";`；管理台当前不使用 SSE

### 房间与跨用户加入

官方 `add_members` 要求设备与房间属于同一 `user_id`。跨用户加入走**凭据（credential）**路径：房主生成邀请码，外部设备以「网络名 + 凭据密钥」入网，不依赖 device 归属（`NetworkIdentity::new_credential`）。

## 备份与恢复

- 在线备份（不停止服务）：`node scripts/center-db-backup.mjs backup`，默认读取 `.runtime/center/et.db` 并写入 `.runtime/backups/center-et-<UTC 时间>.db` 与同名 `.sha256`；可用 `--db`、`--out`、`--out-dir` 指定路径，`--keep N` 只保留最近 N 份 `center-et-<14位UTC时间>.db` 快照并同步删除旧 `.sha256`。脚本用 SQLite `VACUUM INTO` 生成一致快照，并对快照执行 `PRAGMA integrity_check` 与 `users/devices/networks` 表检查。
- 停机恢复：先停止 easytier-web、control-api 与 relay-gateway，再执行 `node scripts/center-db-backup.mjs restore .runtime/backups/<快照>.db --yes`，可用 `--db` 指定目标库。恢复前校验 `.sha256`（存在时）与完整性，自动生成 `<目标库>.pre-restore-<时间>.bak` 回滚快照，移走旧 `-wal` / `-shm` 后替换并再次执行完整性检查。
- 自测：`node --test scripts/center-db-backup.test.mjs` 当前 6 项通过，覆盖 WAL 数据进入快照、拒绝覆盖已有快照、未带 `--yes` 拒绝恢复、恢复前回滚快照、校验和或损坏快照拒绝恢复、`--keep` 保留策略、周期调度失败重试、停止信号与真实快照生成。
- 定时执行：`node scripts/center-db-backup.mjs backup --every <秒> --keep 14` 使用内置前台调度循环，启动后立即备份并在每轮结束后按间隔等待；`--every` 范围为 1..604800 秒，不能与固定文件名 `--out` 同用。单轮失败会记录 `FAIL scheduled_backup` 后继续下一轮，`SIGINT` / `SIGTERM` 会等待当前轮完成再退出；常驻运行仍需由服务管理器或任务计划程序托管。也可继续由 cron / 任务计划程序每次执行一次 `backup --keep 14`，并另行保留异地或离线副本。
- 边界：工具适用于单机共享同一 SQLite 文件的部署；不要在进程仍写入数据库时执行恢复。跨主机备份、在线热恢复与异地副本复制尚未实现。

## 质量与测试

- 服务端：`cd server/control-api && cargo test` 当前 132 passed、0 failed（另有 3 个需真实外部组件的 `#[ignore]` 探测测试），包含标准加密 2.7.1 房间迁移的幂等与并发、旧服务器节点停用与验证状态清理、节点登记/换端点/重新启用必须通过 2.7.1 验证、节点握手同步期间的瞬时空版本或 `unknown` 继续等待且超时仍拒绝、查询与房间刷新层对未验证节点 fail-closed、版本解析与错误不泄露端点、客户端与管理台建房及改名/轮换固定 `secure_mode=false`、共享 managed config 固定标准加密、成员详情与固定虚拟 IP 校验/冲突/清空恢复/移出与退出回收/并发冲突/备注隐私/审计脱敏、客户端个人资料白名单与注册时间口径、跨连接池并发共享限流窗口、故障关闭、共享 SSE 跨实例变更与会话终止、跨实例 SSE 连接名额上限与过期回收、会话摘要隐私与事件清理、SQLite 租约锁互斥、过期接管与写入前复核、跨实例服务器组拓扑/按组刷新保护、受限审计脱敏、指标双令牌轮换与防回显、强制下线阻断与共享 SQLite 并发写、非回环令牌与默认 admin 口令启动门禁、CORS 精确白名单、64 KiB 请求体上限、统一安全响应头、`/api/ready` 依赖检查与优雅停机关闭 SSE；`cd server/relay-gateway && cargo test` 当前 36 tests，覆盖令牌桶、单活领导租约与主备接管、同房间跨连接与跨节点路由共享速率、多实例共享账本并发与回拨、真实 TCP 限速、额度与撤销、首包等待与空闲超时、策略刷新失败清空缓存、路由原子对账、同节点跨房间端口隔离、入口与端口租约原子提交/回滚、已删除官方房间停止监听、路由对账失败断流、状态端点双令牌轮换与指标脱敏
- 运维脚本：`node --test scripts/center-db-backup.test.mjs` 当前 6 项通过，覆盖在线备份、恢复前回滚、校验和与损坏快照拒绝、`--keep` 快照保留、调度参数校验、失败重试、停止信号与真实周期快照；真实中心库结构备份冒烟通过
- 管理台：`cd web/control-web && npm ci && npm run build && npm run lint && npm run test:e2e`；Playwright 当前 24 项浏览器回归，包含 Google Workspace / Material 3 外壳、普通用户导航裁剪、普通用户选择可用服务器组创建房间、总览在线成员整卡下钻、EasyTier 节点页仅展示管理员服务器节点且不混入用户设备、节点增删改启停与管理员端点回显、全局组网模式切换与能力门禁、长账号名不撑破用户详情、弹窗焦点进入与 Escape 关闭、底部导航触控热区、明暗主题无绿色残留、可读性基线、成员详情、固定虚拟 IP 校验与清空、备注编辑、审计中文摘要、弹窗层级与多视口不溢出；真实后台页面走查见 [docs/Google-Material-管理台改造方案.md](docs/Google-Material-管理台改造方案.md)
- 客户端：`cargo test --workspace`（需设置 `BINTIER_CENTER_SERVER`）、`ui/npm run build` 与 `ui/npm run test:e2e`；当前 workspace 390 passed、1 ignored；Playwright 当前 30 项浏览器回归，包含 Google Workspace / Material 3 外壳、记住登录 / 未勾选不持久化与启动恢复、个人资料页、命令面板、通知中心、运行组件、房间历史、服务弹窗、创建房间绑定可用服务器组、邀请码直接加入与待确认申请状态、首次兑换自动重试、待确认申请不计入已加入且不触发组网、单房间卡片进入、成员详情与固定 IP 编辑、审批容量错误提示、只读共享隐藏成员详情与备注、取消管理员授权后重新授权并连接，以及登录页与各页面可见交互文字不低于 11px 的可读性基线
- 客户端 workspace 测试与客户端 UI 构建当前通过（389 passed、1 ignored 的网络测试被忽略）；桌面 Tauri 壳使用仓库内 `crates/bintier-desktop/build-msvc.sh` 在具备 MSVC shim 的环境构建，2026-12-17 `test` 为 13 passed，`check` 与不含调试端口的 `build` 通过，CI 另设 Windows MSVC 检查
- 真实进程验收：先构建 `server/control-api/target-e2e/debug/control-api.exe` 与 `server/relay-gateway`，再执行 `node scripts/e2e-production.mjs`。脚本使用随机临时端口与独立数据目录启动真实 `easytier-web`、两个共享 SQLite 的控制面及两台真实 `easytier-core --no-tun`，覆盖账号与管理员、双控制面跨实例 SSE 与每用户 8 条连接名额、真实内核载入房间实例、服务器组动态增删（重启内核核对新节点生效/旧节点移除）、跨账号邀请、限时等级、跨实例会话关闭、强制下线阻断、重新登录恢复、禁用与启用。`node scripts/e2e-member-fixed-ip.mjs` 用真实 `easytier-web`、`control-api` 与三台真实 `easytier-core --no-tun` 验证成员详情、设备/共享固定虚拟 IP 写入 managed config、冲突 409、清空恢复自动、移出/退出回收、非房主隐私与审计脱敏（15 个阶段）。`node scripts/e2e-managed-relay.mjs` 另用真实进程启动两台真实 EasyTier 服务器节点，验证双网关路由与房间入口、实际计量、额度耗尽不超发、限时等级到期撤路与网关监听撤销；其成员覆盖配置显式设置 `no_tun=true`、`bind_device=false`，不构成真实 TUN 或不可绕过证明。`node scripts/e2e-managed-relay-tun.mjs` 在管理员权限下启动真实 `easytier-web`、控制面、中继网关、两台真实 EasyTier 服务器节点与真实 Wintun 内核，8 个阶段覆盖双节点受管握手、真实 TUN 上下行 SHA-256、上下行令牌桶限速及额度耗尽阻断且账本不超发；该脚本只证明诚实客户端本机多进程路径，不证明跨主机吞吐或恶意客户端不可绕过。`node scripts/e2e-relay-failover.mjs` 用两个真实网关进程验证共享 SQLite 单活租约、备用实例不并行监听、领导进程强制终止后租约到期接管并恢复转发。`node scripts/e2e-relay-load.mjs` 用 192 条并发真实 TCP 连接验证房间共享周期额度严格不超发、账本与上游实收一致且连接可释放。六个脚本默认只输出阶段结果，不打印令牌、口令、地址或机器标识；产物仅保留在 `.runtime/e2e-*`，不得提交或复制到文档。详见 `scripts/README.md`。
- 真实 Tauri 验收（2026-12-17）：在管理员权限、隔离数据目录的真实构建上验证登录后不自动组网、建房并绑定服务器组、邀请码一次性明文与首次兑换自动重试、待确认申请不触发组网、房主审批、非房主共享入口裁剪、单房间进入后启动真实内核与 Wintun、显式断开停止内核、退出应用回收内核、无重启限时等级生效与到期恢复。通过隐藏窗口与临时运行时 WebView2 CDP，又完成只读共享隐私、审批容量业务错误无连接误导、SSE 404 约 5 秒轮询降级、记住登录跨重启自动登录、独立个人资料页与房间在线状态自动刷新复验；最终生产二进制不含 `remote-debugging-port`。管理台另以真实无头浏览器页面直接选择 Plus 与 1 天，核对界面、接口、SQLite 到期时间一致后恢复默认等级。上述证据均为本机回环且桌面壳使用 `--no-tun` 测试中心，不等同跨机 TUN 互连或恶意客户端绕过。
- 标准加密与 2.7.1 节点探测验收（2026-12-17）：`cargo test real_probe_accepts_271_standard_server -- --ignored` 用受控 EasyTier 2.7.1 探针以标准加密连接本机真实 2.7.1 服务端并读出 `2.7.1`；`cargo test real_probe_accepts_271_server_with_noise_flag -- --ignored` 验证 2.7.1 服务端即使配置了 Noise 标志也仍按内核版本通过准入；旧版本节点由拒绝测试验证且错误文本不包含端点。真实 `control-api` 重启后已通过管理员接口重新启用现有公网 EasyTier 2.7.1 节点并通过标准加密探针验证，3 个绑定房间恢复入口、19 个房间全部为标准加密；真实管理台节点页仅渲染管理员服务器节点，不渲染用户设备。随后在隔离真实 Tauri 中通过真实 UAC 提权助手启动真实 EasyTier 2.7.1 内核与 Wintun，完成登录不组网、个人资料、服务器组回显、真实 UI 建房、与公网 2.7.1 对端的 `p2p/tcp` 握手及双向流量、断开回收、重连和退出回收；`ShellExecuteW` 不继承运行时 `BINTIER_HOME_OVERRIDE` 的验收问题通过构建期隔离目录修复，命名管道不接受任意目录。证据见 `.runtime/acceptance-20261217-wintun-public/tauri-wintun-results.json`。公网跨主机 TUN 吞吐仍需第二台受控 TUN 主机，本轮未执行。
- GitHub Actions（`.github/workflows/ci.yml` 与客户端 worktree 内的 `.github/workflows/ci.yml`）在 push / PR 时运行 Rust、前端构建和 Playwright 回归
- 2026-12-17 晚真实进程复验（本机回环、非提权、不操作桌面）：`e2e-production.mjs` 13 阶段、`e2e-member-fixed-ip.mjs` 15 阶段、`e2e-managed-relay.mjs` 6 阶段、`e2e-relay-failover.mjs` 3 阶段、`e2e-relay-load.mjs` 2 阶段全部通过。上述脚本在登记 EasyTier 服务器节点前启动并等待真实 2.7.1 服务器节点监听就绪，覆盖节点准入探针、服务器组与内核配置、成员固定 IP、受管计量/额度/撤路、主备接管和并发额度。控制面 132 项、网关 36 项、客户端 workspace 389 项（1 ignored）、两端 Playwright 24/30 项与备份恢复 6 项均通过；脱敏汇总见 `.runtime/acceptance-20261217/real-process-results.json`，详细运行产物含测试凭据，不得提交或外发。本轮未取得管理员权限，未重新执行需 UAC 的 `e2e-managed-relay-tun.mjs`，也未重新操作真实 Tauri UI，因此不把本轮结果表述为真实 Tauri + Wintun 或跨主机 TUN 吞吐验收

## 已知边界

- 会话持久化在中心库（`bintier_client_sessions`）：只保存 Bearer 令牌的 SHA-256，官方 easytier-web 会话 cookie 与用户数据同库保存；闲置 7 天或登录满 30 天后失效，进程重启不掉线
- 平台登录会同时向官方 easytier-web 建立会话，官方不可达时无法登录
- 管理员对他人房间只读；跨用户加入一律走邀请码凭据
- 管理员不能代封他人设备（官方只允许设备所有者封禁），但可以踢下线
- 强制下线阻断 EasyTier 官方配置服务会话与重新登录前的自动重连；普通 P2P 数据是否已经建立的数据面连接需由受管数据面单独控制和验收
- 成员延迟/流量来自节点运行时采集；`--no-tun` 的模拟节点无法建立 P2P，显示 `—` / `0 B`，真实 TUN 节点可有数值
- 当前已用真实探测进程与真实管理员节点接口验证公网 EasyTier 2.7.1 标准加密节点可通过、非 2.7.1 节点会被拒绝；真实 Tauri + 真实 Wintun + 公网 2.7.1 节点接入已通过。双客户端跨机 TUN 数据面通信与跨机吞吐仍需第二台受控 TUN 主机，多机房时延以及同组多节点冗余/故障切换需部署环境专项验收
- 管理台节点信息对节点所有者/管理员可见，但仅含安全展示字段与不透明引用；管理台与客户端均不暴露服务器地址、机器标识、对等入口或网络密钥（方案 §4.3.5）
- 房间成员页的「添加设备」仅对同用户设备有效，跨用户请用邀请码
- 多实例边界：会话、操作限流、SSE 失效提示与每用户 8 条连接名额以及服务器组拓扑/按组刷新、房间创建上限、房间成员容量和邀请码兑换的并发互斥均已使用共享 SQLite，受管中继网关使用单活领导租约。多实例部署必须共享同一数据库并同步主机时钟；登录入口 300 次/分钟限额与指标计数属于各实例内存状态，账号级限流仍由共享 SQLite 执行。每个实例的 `/metrics` 分别抓取、由 Prometheus/PromQL 聚合（无中心聚合端点）；单机 SQLite 在线备份/停机恢复与内置前台周期调度已提供，控制面与受管中继状态端点支持双令牌手工平滑轮换；跨机压力测试、跨主机备份、异地复制、自动轮换编排与内部令牌无中断轮换尚未完成
- 多实例拓扑、Prometheus 多目标抓取与聚合、备份恢复及密钥轮换步骤详见 [docs/多实例部署与运维.md](docs/多实例部署与运维.md)
