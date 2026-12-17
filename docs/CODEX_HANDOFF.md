# BinTierControl 开发交接（给 Codex）

更新时间：2026-12-17
用途：让接手者在不翻聊天记录的情况下快速理解项目、约束、已完成工作、验证结果与未完成边界。

---

## A. 工作区与硬约束

- 只允许修改 `D:/WorkCode/BinTierControl` 和 `D:/WorkCode/BinTierControl/.runtime/client-work/BinTier`。
- 不修改 `D:/WorkCode/BinTier`、`BinPage`、`BinTierForAndroid` 等其他仓库。
- 控制面仓库当前没有 commit，文件均为 untracked；客户端 worktree 有大量跨轮次未提交变更。不要执行 `checkout`、`reset`、`stash`、`clean` 或覆盖现有文件，先查看 `git status --short` 和必要的 `git diff`。
- 未获明确要求不 commit、不建分支。验证生成的 `target-*`、`dist`、`.runtime` 数据不能当源码提交。
- 始终使用简体中文；代码标识符、命令、路径和原始报错保留英文。

### 产品红线

- 只使用中心下发或托管的服务器和配置；不提供手动服务器、对等入口、公网节点扫描、内置聊天或文件传输。
- 进入房间组网必须启动 TUN 内核；当前统一要求 TUN，不区分强制中继是否免提权，也不以无 TUN 模式替代。
- 界面、列表、通知、错误、日志、指标、审计与浏览器响应永远不显示服务器地址、网络密钥、peer URL、真实 `machine_id`、令牌、cookie 或凭据秘密。
- 只读共享不显示虚拟 IP、实时流量和连接详情；待确认申请不显示成员或地址，也不计成员数。
- 当前设备不能移除、封禁、离线自己或终止自己的当前会话；登录门禁不可绕过。
- 邀请码明文只在创建响应中出现一次；房间所有权不可转让，只能明确提示。
- EasyTier 服务器节点只能通过服务器组使用；客户端创建或加入房间只能选择中心下发的可用服务器组。
- 所有房间统一使用 EasyTier 2.7.1 标准加密模式（`secure_mode=false`）；后台登记、更换接入端点或重新启用 EasyTier 服务器节点前，必须通过受控探针以标准加密连接并验证对端内核版本精确为 2.7.1，不能把未验证或旧版本节点写入可用配置。
- 无真实强制能力的速率或流量额度不得只做展示型开关。EasyTier 2.7.1 的普通 P2P 数据不经过控制面，必须以“受管且强制经过的数据面”实现后再开放对应等级字段。

### 开发纪律

- 新 API、DTO 和通知必须白名单化，并补“额外敏感字段不渲染/不返回”的测试。
- 新客户端 IPC 命令必须同步 `COMMANDS`、dispatch、DTO、Tauri command 注册和测试。
- 修改后至少保持服务端 `cargo test`、客户端 `cargo test --workspace`、两端 `npm run build` 与两端 Playwright 通过。
- 真实链路证据必须来自真实进程；浏览器 mock、SQLite 单测和模拟上游测试不能写成真实 Tauri 或真实 TUN 验收。
- 用户要求后台处理时只运行命令行构建、测试和脚本，不启动、截图或操作桌面控制软件；真实进程验收也必须以隐藏进程运行。

---

## B. 项目地图

| 部分 | 路径 | 技术 |
|---|---|---|
| 官方中心 | `vendor/easytier-2.7.1-win64/.../easytier-web.exe` | EasyTier 2.7.1，SQLite 共用中心库 |
| 自研控制面 | `server/control-api` | Rust、axum 0.8、sqlx SQLite、reqwest |
| 受管中继网关 | `server/relay-gateway` | Rust、Tokio、SQLite，按房间 TCP 转发、共享限速与周期额度 |
| 管理台 | `web/control-web` | React 19、TypeScript、Vite、Google Workspace / Material 3、Playwright |
| 桌面客户端工作副本 | `.runtime/client-work/BinTier` | 独立 git 仓，Tauri 2 + React + TS |
| 客户端 UI | `.runtime/client-work/BinTier/ui` | React、Google Workspace / Material 3 样式、Playwright |
| 客户端中心 API | `crates/bin-instance` | REST、SSE、身份与令牌管理 |
| 客户端 IPC/后台 | `crates/bin-ipc` | Backend、DTO、dispatch、通知、SSE 订阅 |
| 桌面 Tauri 壳 | `crates/bintier-desktop` | 独立 Cargo workspace；Tauri 命令薄壳 |
| 运行数据 | `.runtime/center` 等 | SQLite、日志与验收产物，不入库 |

关键环境变量：

- `BINTIER_LISTEN`：控制面监听地址，默认 `127.0.0.1:18080`。
- `BINTIER_EASYTIER_WEB_URL`：官方中心 REST 地址，默认 `http://127.0.0.1:11211`。
- `BINTIER_INTERNAL_TOKEN`：与官方中心 `internal-auth-token` 对齐。
- `BINTIER_WEB_DB`：与官方中心共用的 SQLite 路径。
- `BINTIER_CORS_ORIGINS`：浏览器跨域 Origin 的精确白名单，默认空表示不启用 CORS；非回环生产入口优先同源部署。
- `BINTIER_CONFIG_SERVER_URL`：客户端登录后获知的配置服务入口；客户端展示层不显示。
- `BINTIER_EASYTIER_BIN_DIR`：控制面做服务器节点准入验证所用的 EasyTier 2.7.1 `easytier-core` 与 `easytier-cli` 目录；未配置时自动查找 `vendor/easytier-2.7.1-*`，组件缺失或自身版本不是 2.7.1 时节点登记/换端点/重新启用以 `503` 失败关闭。
- `BINTIER_AUDIT_RETENTION_DAYS`：审计保留天数，默认 180。
- `BINTIER_METRICS_TOKEN`：独立 `/metrics` Bearer 令牌；未配置时不挂载。
- `BINTIER_METRICS_TOKEN_PREVIOUS`：指标令牌轮换窗口内仍接受的旧令牌；必须与当前令牌同时配置且不能相同。
- `BINTIER_RELAY_STATUS_TOKEN_PREVIOUS`：受管中继状态端点轮换窗口内的旧令牌；必须在启用状态监听时与当前令牌同时配置且不能相同。
- `BINTIER_RELAY_ENABLED`：是否部署受管中继网关，默认 `false`。
- `BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED`：是否显式开放受管速率/流量额度配置，默认 `false`；仍不代表已经解决普通 P2P 绕过边界。
- `BINTIER_RELAY_BIND_HOST` / `BINTIER_RELAY_PUBLIC_HOST`：网关本机监听主机与写入内核配置的公网入口；不进入任何展示响应。
- `BINTIER_RELAY_PORT_START` / `BINTIER_RELAY_PORT_END`：房间节点路由端口池。

---

## C. 已完成工作

### C1. 会话、安全与控制面

- 会话持久化在 `bintier_client_sessions`，只存 Bearer 令牌 SHA-256；闲置 7 天、绝对 30 天过期。
- 客户端登录支持“记住登录状态，下次自动登录”：未勾选时令牌只存在当前进程内存；勾选时只把会话令牌写入系统密钥存储并在 `center.bin.toml` 记录引用，不保存密码或服务器地址。启动时 `center_restore` 必须调用中心 `/api/client/profile` 校验，校验前 `center_verified=false`，所有受保护命令仍拒绝；401/403 立即清理本地令牌，网络失败保留令牌供重试但继续停留在登录门禁。升级前没有明确 `remember_login=true` 的旧持久会话会在启动时删除。个人资料接口只返回账号、注册时间、等级与权益、房间余量及可用服务器组白名单字段。
- 登录失败、注册、邀请码兑换、加入审批和好友申请均使用共享 SQLite 滑动窗口限流，多个连接同一数据库的控制面实例共用名额；表 `bintier_control_rate_limits` 只存 bucket、带 bucket 前缀的键 SHA-256 摘要与尝试时间，过期记录在对应 bucket 有新尝试时清理；写入使用 `BEGIN IMMEDIATE` 原子计数，存储不可用时拒绝放行。跨主机部署依赖主机时钟同步。登录入口另设每实例进程内 300 次/分钟前置限流，先于共享数据库与 Argon2 校验拦截突发流量；进程内额度随重启清零，账号级共享窗口仍是跨实例主约束。
- `x-request-id` 覆盖入站值；访问日志使用路由模板；日志与上游错误不输出地址、密钥或响应体。
- CORS 已移除 permissive 策略，默认不开放跨域；配置 `BINTIER_CORS_ORIGINS` 后只接受精确 `http(s)://host[:port]`，拒绝通配符、路径、查询参数、片段和内嵌凭据，仅放行固定方法与 `Authorization` / `Content-Type` 请求头。所有 API 响应（含错误、413 与预检）统一带 `Cache-Control: no-store`、`X-Content-Type-Options: nosniff`、`Referrer-Policy: no-referrer`、`X-Frame-Options: DENY`、`Content-Security-Policy: default-src 'none'; frame-ancestors 'none'` 与 `Cross-Origin-Resource-Policy: same-origin`；单个请求体上限 64 KiB。
- 启动门禁：`BINTIER_WEB_DB` 先以只读连接校验官方必需表；非回环监听拒绝 `dev-internal-token` 与少于 16 位的内部令牌，并拒绝仍使用官方默认 `admin` 口令的中心库。生产入口需终止 TLS、同源提供管理台与 API，并隔离官方中心、指标和中继管理端口，操作步骤见 `docs/多实例部署与运维.md`。
- `/api/health` 是进程存活探针，返回服务名、版本与 uptime，不探测依赖；`/api/ready` 只读检查共享 SQLite 与官方 `easytier-web` 内部接口，就绪返回 200、失败返回 503，仅输出服务名、版本与布尔 `checks`，不泄露地址、路径或令牌。`Ctrl+C` / `SIGTERM` 会触发优雅停机并向活动 SSE 流发出结束信号，避免长连接阻塞退出。
- `/metrics` 使用独立令牌，标签为固定模板。
- 审计按 180 天分批清理；CSV/JSONL 导出做地址、IP/UUID 脱敏与 CSV 公式注入防护。
- 用户管理支持创建账号、重置密码、禁用/启用、单个或全部会话下线、账号单独房间上限。
- 用户等级支持默认「普通 / Plus / Pro」和自定义等级；等级限制房间创建数、单房成员数和可用服务器组，非默认等级可限时并到期自动回退。详见 `docs/用户等级制度.md`。
- 房间所有权通过 `is_owner` 明确；管理员对他人房间只读；不支持所有权转让。
- 管理员与客户端会话操作均执行强制下线闭环：
  1. `server/control-api/src/device_access.rs` 先把临时阻断持久化，并确保目标设备写入官方 `blocked_devices`；`bintier_forced_offline` 记录哪些阻断由本系统创建。
  2. 吊销目标控制面会话、立即断开 SSE，再请求官方配置服务断开当前活动配置会话。
  3. 重新登录只释放本系统创建的临时阻断，不删除用户原有永久封禁；禁用账号拒绝登录并阻断在线设备，启用时释放临时阻断。
  4. 真实 `easytier-web` + 真实 `easytier-core --no-tun` 已验证：下线后在观察窗口内无活动配置会话，重新登录后自动恢复；禁用后重连被拒，重新启用后恢复。
- 该闭环保证的是 EasyTier 官方配置服务会话与重新登录前的自动重连阻断；普通 P2P/TUN 数据面的即时断流仍属于独立数据面能力，不作为当前已完成承诺。
- 控制面与官方 `easytier-web` 共享同一 WAL 数据库。`server/control-api/src/sqlite_tx.rs` 为所有写事务统一使用 `BEGIN IMMEDIATE`，在事务开始时获取写锁并按 `busy_timeout` 等待，避免 `BEGIN DEFERRED` 先读后写在官方中心并发提交时立即触发 `SQLITE_BUSY_SNAPSHOT`；`sqlite_tx` 测试复现了旧行为并验证新行为可等待并发写者提交后成功。
- `server/control-api/src/sqlite_lock.rs` 在共享 SQLite 的 `bintier_control_locks` 表实现 10 秒租约互斥锁，每 3 秒续期，等待上限 12 秒，正常结束立即删除记录，异常退出由租约到期接管。服务器组拓扑全局锁、按 `group_id` 隔离的刷新锁、每用户房间创建锁、每房间成员容量锁和邀请码兑换锁均已迁移到该共享机制；所有实例必须共享同一数据库并同步主机时钟。续期任务检测到租约丢失或本地到期时会把租约标记为失效；服务器组所有 SQLite 写路径在 `BEGIN IMMEDIATE` 事务内通过 `verify_in` 复核锁归属（复核成功后至提交前其他实例无法接管），控制面建房/成员/共享/邀请码与按组刷新在关键写入前通过 `verify` 复核。该机制不是跨资源 fencing token：涉及官方 `easytier-web` 外部写入的多步流程仍存在极短非事务窗口，不能视为对任意外部写操作的强一致分布式锁最终保证。
- `scripts/center-db-backup.mjs` 提供中心 SQLite 在线备份与停机恢复：`backup` 用 `VACUUM INTO` 生成一致快照、执行 `integrity_check` 与必需表检查并写 `.sha256`，默认快照名固定为 14 位 UTC 时间，`--keep N` 只轮换 `center-et-<14位UTC时间>.db` 命名的历史快照；`restore` 需显式 `--yes`，校验快照后生成恢复前快照（`VACUUM INTO` 或原始复制），移走旧 `-wal`/`-shm` 再替换并复核。`backup --every <秒> --keep N` 提供前台周期调度：启动即备份、单轮失败记录后继续、`SIGINT`/`SIGTERM` 等待当前轮结束后退出，拒绝与固定 `--out` 同用；常驻进程仍由服务管理器托管。`scripts/center-db-backup.test.mjs` 6 项通过，真实中心库备份冒烟通过；恢复必须先停止 `easytier-web`、`control-api`、`relay-gateway`；跨主机备份与异地复制未实现。
- 控制面 `/metrics` 与受管中继状态端点均支持令牌手工平滑轮换：滚动期间当前与旧令牌均有效，启动时拒绝只配置旧令牌或两者相同；Prometheus 切换后移除旧令牌再滚动。回归覆盖新旧令牌成功访问、错误令牌 401 与响应不回显令牌；尚未实现自动轮换编排，内部令牌也仍无无中断双令牌过渡。
- 登录限流在进入密码校验前通过共享事务占用尝试名额，成功认证后清零，避免并发请求或多个实例同时通过“先检查、失败后再记录”的窗口；禁用账号在确认口令正确后也清零。

### C2. 房间、共享、邀请与设备

- 客户端只管理本人账号的房间；跨用户加入走邀请码凭据和 managed-config 共享。
- 创建房间必须选择可用服务器组；组网模式、网段、入口与密钥由中心生成并保留。
- **标准加密与 EasyTier 2.7.1**：所有房间统一使用 EasyTier 2.7.1 标准加密模式（`secure_mode=false`），不强制 Noise 独立握手。客户端与管理台建房、改名、轮换密钥都固定写入 `secure_mode=false`，好友 `connect` 共享下发的 managed config 固定注入 `secureMode.enabled=false`。控制面启动时通过 `bintier_room_runtime_migrations` 的 `room-standard-2.7.1-v3` 一次性迁移把历史房间统一改为标准加密，并停用原服务器节点、清空验证状态；管理员需重新启用并通过验证后再使用。管理台统一标注「标准加密」。
- 邀请码支持有效期、次数、审批、吊销、使用记录与失败退款；待确认申请不占成员数、不分配地址、不下发配置。
- 房主审批、撤回、同步失败和整屋重试具有事务与幂等约束；变更通过 SSE 提示刷新。
- 好友共享支持 `connect` 与 `view`；只读共享不返回虚拟 IP、组网模式或实时流量。
- 设备移除、封禁、解除封禁、重命名均有当前设备保护和服务端校验；普通成员不能越权操作。
- **成员详情与固定虚拟 IP**：`GET /api/client/networks/{id}/members` 返回系统、EasyTier 版本、最后在线、房主备注与固定/自动地址状态；房主通过 `PATCH /api/client/networks/{id}/members/{member}` 编辑可连接成员的备注（`bintier_room_member_notes`，≤60 可见字符）与固定虚拟 IP（设备成员写官方 `network_members.virtual_ipv4`，共享成员写 `bintier_room_shares.allocated_ipv4` / `ip_fixed` 并重推 managed config）。服务端校验地址在房间网段内且排除网络/网关/广播地址，与其他成员冲突返回 `409`；`virtual_ipv4: ""` 清除固定地址并恢复自动分配；房间成员租约锁串行化控制面写路径，并发抢同一地址只有一个成功（跨官方 HTTP 写入仍有极短非事务窗口）。移出成员、共享退出/撤销后地址与备注回收并可复用；审计仅记 `network.member.ip.update`（`member.ip.fixed` / `member.ip.auto`）与 `network.member.note.update`（`member.note.set` / `member.note.clear`）摘要，不含 IP、备注原文或设备标识。只读共享与待确认申请不展示系统/版本/最后在线/备注/编辑入口；非房主可连接共享查看者可看基础成员详情但看不到房主备注且不能编辑。移出成员不等于立即断开既有 P2P 连接，变更在下次配置同步或重连时生效；子网路由与房间级禁入不在本次范围。详见 `docs/房间成员详情与固定虚拟IP.md`。
- 启动、登录、重新登录和打开设置页都不会自动启动组网；只有显式进入已加入的可连接房间，或执行创建 / 加入 / 兑换邀请码等需要同步配置的显式操作时才启动中心内核。退出或删除最后一个可连接房间时自动断开；只读共享和待确认申请不触发连接。详见 C8。
- 受管房间在官方中心创建后若绑定、策略或入口初始化失败，会补偿删除新房及本地绑定、策略与路由；入口配置与路由端口租约在同一 SQLite 事务内提交或回滚，服务器组刷新通过共享 SQLite 租约按组跨实例串行化；周期对账继续清理官方房间已删除的孤儿策略、路由、服务器组绑定与成员覆盖记录，保留周期用量账本。网关只激活官方 `networks` 中仍存在的房间，清理中断时也不会继续使用残留路由监听。

### C3. 服务器组动态绑定

- `server/control-api/src/server_groups.rs` 维护 EasyTier 服务器节点、服务器组、成员关系和房间绑定。
- **服务器节点 2.7.1 准入**：`server/control-api/src/node_verify.rs` 先确认验证组件 `easytier-core` / `easytier-cli` 自身均为 2.7.1，再用随机网络名与密钥、`--secure-mode false`、`--no-tun true`、禁用监听和 UPnP 的受控探针连接目标节点，通过仅回环的 RPC 读取非 Local 对端版本；只有精确 `2.7.1` 才通过。错误只包含固定业务原因或规范化版本号，不回显端点、网络密钥或探针 RPC 地址。验证失败返回 `409`，验证组件缺失或异常返回 `503` 并拒绝写入。
- 节点探针在握手同步期间若对端版本暂时为空或 `unknown`，会继续等待后续有效版本；直到握手截止仍无有效版本才拒绝，避免把 EasyTier 2.7.1 的瞬态同步状态误判为无效版本。该竞态已由 `waits_for_transient_unknown_peer_version` 回归测试覆盖。
- `bintier_server_nodes` 保存 `kernel_version`、`verified_at`；创建、更换端点和重新启用都必须提供与目标端点匹配的 2.7.1 验证，重新启用不能沿用旧验证。仅改名不重复探测，停用不探测。客户端可见组计数、端点查询与房间刷新均双重过滤 `enabled=1 AND kernel_version='2.7.1' AND verified_at>0`，即使手工改库写入伪启用旧节点也会 fail-closed，不向房间下发该端点。
- 房间只保存服务器组引用，不保存节点快照；成员新增、移除、启停或端点更新后立即刷新所有绑定房间的官方 `networks.peer_urls`。
- 成员变更后中心立即重算 managed config 修订；官方配置服务向在线内核推送新修订的时机取决于该会话的同步/重连节奏，因此客户端承诺在下次配置同步或重连时使用组内全部启用节点。控制面启动时和每 30 秒另有兜底对账。真实链路验收通过重启真实内核触发“下次重连”并核对日志确认新节点生效、旧节点不再出现。
- 已绑定房间的组不能清空最后一个可用节点或删除；服务器组拓扑变更通过共享 SQLite 租约跨控制面实例串行执行，并发停用最后两个节点时只有一个能成功；服务器组删除与房间绑定在同一 SQLite 写事务内判定，避免删除孤儿绑定；节点接入端点仅对管理员节点管理接口与节点页回显，客户端、服务器组视图、日志、指标与审计不返回。
- 客户端的服务器组以及管理台建房选择器只显示组名、说明、可用节点数和可用性，不返回节点明细或端点。详见 `docs/服务器组动态绑定.md`。

### C4. UI：客户端与管理台统一 Google Workspace / Material 3

- 桌面客户端采用 Google Workspace / Material 3：浅灰蓝工作区、白色圆角卡片、Google Blue 主色与明暗主题，无绿色主导色；统一线性图标、可见焦点、44px 触控热区与不小于 11px 的可交互文字，历史图表坐标同步提升至 12px。
- 客户端外壳为左侧五项主导航与顶栏（全局搜索胶囊 `Ctrl/Cmd+K`、组网状态、通知、主题、账户），窄屏切换底部导航；点击账户进入独立「个人资料」页，展示注册时间、当前等级、房间余量、成员/速率/流量权益与可用服务器组，并可继续进入账户与安全设置。概览、房间、联系人、设备、设置、个人资料、通知中心、运行组件、房间历史、服务入口、账号安全、诊断与登录门禁均已迁移到统一卡片、表单与弹窗体系；登录页提供默认勾选的“记住登录状态，下次自动登录”，启动恢复错误提供重试，但不会越过门禁。
- 客户端业务边界保持不变：只使用中心下发配置与服务器组，不在界面、通知或错误中显示服务器地址、密钥、peer URL、`machine_id`、令牌或 cookie；启动和登录不组网，显式进入已加入的可连接房间才连接，只读共享隐私与当前设备保护继续成立。
- 中心状态刷新以版本号阻止旧轮询覆盖显式登录、连接或断开结果；待确认申请不计入“已加入”，待确认卡片不显示在线成员数；仅剩一个已加入房间时仍保留“进入房间”入口并启动连接。首个邀请码兑换遇到“尚未在中心注册 / 尚未连接过中心”时使用 16×800ms 自动重试。
- 成员审批与保存的业务错误只显示中心返回原因，不附加“检查账号密码与中心服务连接后重试”的误导后缀。
- 管理台同步迁移至 Google Workspace / Material 3：浅灰蓝工作区、白色圆角卡片、Google Blue 主色、无衬线字体与明暗主题，无绿色主导色；`src/google.css` 在旧样式之后作为最终表现层，登录门禁、总览、节点、服务器组、房间、成员详情、邀请码、用户等级、审计、弹窗与表单全部覆盖。
- 管理台外壳为左侧七项主导航「总览 / 全局 / 节点 / 服务器组 / 房间 / 用户 / 审计」、托管边界说明与顶栏（当前页、中心统一托管、主题、账户、退出）；普通用户只显示「总览 / 房间」，窄屏切换为七项可横向滚动的底部导航，弹窗遮罩位于导航之上。强制下线、禁用、启用、重置密码和会话终止文案保持“断开当前配置会话并阻止重新登录前自动重连”的准确口径。
- 管理台“节点”页仅对管理员开放，并只调用管理员接口读取 `bintier_server_nodes` 中管理员登记的 EasyTier 服务器节点；不再包含“已连接设备”分段，不调用 `/api/servers`，不渲染用户设备或设备断开/封禁操作。管理员可登记、编辑、启停和删除 EasyTier 服务器节点，节点卡片与编辑弹窗回显当前接入端点，并显示 `EasyTier 2.7.1` 验证状态或“内核待验证”；登记、换端点或重新启用时提示“正在验证并保存…”，拒绝原因直接展示且不含端点。总览把用户终端统一称为“在线设备”，不提供跳转到服务器节点页的“全部节点”入口。“全局”页统一设置全部房间为 `P2P 优先` 或 `强制中继`，能力不足时锁定并显示原因；总览“在线成员”指标整卡可点击进入只读明细页，不新增额外按钮或导航项。数字输入框与密码输入框风格一致，管理台可见交互与辅助文字不低于 11.5px；八个管理/明细页面、五个客户端一级页面及个人资料、通知、运行组件、房间历史在 `375 / 900 / 1280` 视口均无横向溢出。
- 真实后台页面走查（2026-12-16）：使用最近一次生产链路验收的 SQLite 快照，在随机端口以隐藏进程启动真实 `easytier-web`、`control-api` 与构建后的管理台，无头 Chrome 覆盖六个管理页、房间详情与邀请码、用户详情与等级编辑、普通用户与管理员、`1440 / 1280 / 900 / 375` 视口及明暗主题；51 项检查、0 问题、39 张截图，报告在 `.runtime/ui-previews/google-admin/walkthrough/`（运行时脚本与产物，不入库）。走查修复了普通用户创建房间时服务器组列表为空（改用 `/api/client/server-groups`）、长账号名撑破 375px 用户详情、弹窗焦点未进入与不支持 Escape 关闭、弹窗/用户标题孤字换行及审计头像字号偏小；走查不等同真实 Tauri 桌面壳或真实 TUN 验收。
- 现行文档：客户端 `docs/Google-Material-UI改造方案.md`，管理台 `docs/Google-Material-管理台改造方案.md`；Calm Precision、Hearth 与 Signal Deck 文档仅作历史保留。

### C5. SSE 与轮询降级

- 服务端 `/api/client/events` 只发送 `ready/resync/friends/rooms/notifications/session` 等失效提示与修订号，不携带凭据或内部标识。
- 每用户跨共享同一 SQLite 的控制面实例合计最多 8 条连接，15 秒心跳；会话吊销会立即发送 `session` 并关闭流，另有 30 秒只读有效性兜底检查。连接名额记录在 `bintier_control_sse_leases`，30 秒租约每 10 秒续期，断开即删除，实例异常退出后最迟 30 秒回收；续期返回已过期或被接管时关闭该流。表内仅保存随机租约 ID、内部用户序号与到期时间。
- 共享同一 SQLite 的控制面实例通过 `bintier_control_events` 交换失效提示：本实例立即分发到本地 SSE，其他实例每 200ms 轮询后仅转发给本地连接；会话目标只写 SHA-256 摘要与固定原因码，不保存明文会话 ID。事件保留 1 小时、每 30 秒清理过期行；队列容量 1024，满队列或存储失败时跳过跨实例实时提示，客户端轮询降级仍有效。
- 客户端后台线程以退避策略订阅 SSE，将提示映射为 `CenterSyncTopic`；遇到 404/405/非 SSE 时静默降级。
- 原 15 秒/60 秒轮询与 `visibilitychange` 刷新仍是兜底路径。
- `scripts/e2e-production.mjs` 启动两个共享同一数据库的真实 `control-api`：主实例变更用户等级后，备实例上的 SSE 收到 `rooms`；主实例吊销会话后，两个实例上的同一会话 SSE 都收到 `session` 并关闭。
- 2026-12-17 最新隐藏窗口真实 Tauri 壳经 `scripts/sse-degrade-proxy.mjs` 对接真实中心复验：代理连续两次对 `/api/client/events` 返回 404，客户端无错误横幅与实时连接失败文案，约 4973ms 后通过轮询刷新服务器组节点数；页面 HTML 不含敏感地址。证据位于 `.runtime/acceptance-20261217/sse-degrade-results.json`（运行时产物，不提交）。

### C6. 受管中继数据面

- `server/relay-gateway` 提供按房间共享的上下行令牌桶、周期累计字节账本、超额断连、路由对账、连接上限、首包等待上限、活动重置的空闲超时和策略刷新失败清空缓存；控制面负责改写受管入口与成员覆盖，并在网关能力关闭、组无可用节点、包含非 `tcp://` 节点或路由失败时收敛为 `Standalone` 空入口，不回落直连。
- 网关通过共享 SQLite 中的 `bintier_relay_leader` 获取并续约单活领导租约：只有领导者开启监听，备用实例保持未就绪且不绑定端口；正常退出立即释放租约，异常退出在租约到期后由备用实例接管，避免多个网关并行拆分进程内速率桶。网关默认 300 秒空闲关闭，成功转发字节会重置计时，避免首包后长期无流量或慢消费连接占满房间许可；路由对账查询失败会停止旧监听、断开现有连接并标记未就绪；瞬时撤路时仍被连接持有的许可与速率桶会保留到最后一个持有者释放；官方房间消失后，即使策略或路由清理尚未完成，网关也会停止对应监听并断开活动连接。
- 受管房间先以官方可编译的 `Standalone` 无入口状态创建，完成服务器组绑定、策略写入和每个启用节点的网关路由记录后，确认路由非空才切换到 `Manual` 网关入口，随后才允许自动加入成员与下发配置；记录就绪不等于网关进程已绑定端口，实际监听由网关对账与就绪探针确认。官方 EasyTier 2.7.1 拒绝空入口的 `Manual`，因此所有 fail-closed 路径均写回 `Standalone`。
- 等级可配置总上行速率、总下行速率、周期流量额度与每日/每月 UTC 周期；管理台在部署能力未验证时锁定相关字段，已有受限等级的编辑弹窗保持只读并禁止保存。`BINTIER_RELAY_ENABLED` 与 `BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED` 默认均为 `false`。
- 真实进程验收 `scripts/e2e-managed-relay.mjs` 已通过 6 个阶段：真实 `easytier-web`、控制面、网关、两台真实 EasyTier 服务器节点与 `easytier-core` 启动，双节点服务器组生成两条网关路由、房间入口包含全部网关端口且真实内核同时经两条网关路由建立连接并进入账本，官方房间消失后真实网关独立停止监听并关闭活动连接，周期额度耗尽后关闭连接且不超发，限时等级到期后撤销网关策略并恢复服务器组双节点直连配置。验收显式设置 `no_tun=true` 与 `bind_device=false`，不等同于真实 TUN、真实多节点吞吐或恶意客户端不可绕过证明。
- 真实 TUN 验收 `scripts/e2e-managed-relay-tun.mjs` 已在管理员权限下通过 8 个阶段：启动真实 `easytier-web`、控制面、中继网关、两台真实 EasyTier 服务器节点与两台使用真实 Wintun 的 `easytier-core`，验证双节点受管握手、真实 TUN 上下行内容 SHA-256、上行与下行令牌桶实际限速、周期额度耗尽后阻断且账本不超发。该证据只代表诚实客户端本机多进程路径，不证明跨主机吞吐、真实多节点吞吐或恶意客户端无法绕过。
- 真实主备验收 `scripts/e2e-relay-failover.mjs` 已通过 3 个阶段：两个真实网关进程共享同一 SQLite 时仅领导者监听，备用实例保持未就绪，强制终止领导者后备用实例在租约到期后接管并恢复真实 TCP 转发。
- 高并发额度验收 `scripts/e2e-relay-load.mjs` 已通过 2 个阶段：192 条真实并发 TCP 连接共享 512 KiB 周期额度，账本与上游实收严格等于上限，连接释放且触发额度阻断计数。
- 当前已知边界：EasyTier 2.7.1 普通 P2P 在对端声明 `need_p2p=true` 时仍可能尝试直连；透明 TCP 网关也无法在 EasyTier 认证前识别恶意成员。因此不得对外宣称已提供不可绕过的断网、限速或流量额度承诺；用户已明确不要求严格强制中继，默认门禁仍保持关闭。完整规则见 `docs/受管中继数据面.md`。

### C7. 自动化回归

- 服务端：控制面 132 个 `cargo test` 测试（0 failed，另有 3 个需真实外部组件的 `#[ignore]` 探测测试），包含标准加密 2.7.1 房间迁移的幂等与多实例并发、历史未验证节点停用与验证状态清理、节点新增/换端点/重新启用必须通过 2.7.1 验证、握手同步瞬时空版本或 `unknown` 继续等待、查询与刷新层对未验证节点 fail-closed、版本解析与错误不泄露端点、客户端与管理台建房及改名/轮换固定 `secure_mode=false`、共享 managed config 固定标准加密、客户端个人资料白名单与注册时间口径、成员详情/固定 IP 校验、冲突、清空恢复自动、移出/退出回收、并发冲突、备注隐私与审计脱敏、强制下线阻断、用户等级、跨实例服务器组并发拓扑与按组刷新保护、SQLite 租约互斥/过期接管/分组隔离/失效租约写入前复核、受管入口切换与空 `Manual` 回归、创建失败补偿回滚、原子入口与端口租约、孤儿策略清理、并发登录限流、跨连接池共享限流窗口、过期恢复、存储故障关闭、共享 SSE 跨实例变更与会话终止、跨实例 SSE 连接名额上限与过期回收、摘要隐私、事件清理、共享 SQLite 并发写、审计脱敏、指标双令牌轮换与导出安全、非回环默认令牌与默认 admin 门禁、CORS 白名单、64 KiB 请求体限制、统一安全响应头、`/api/ready` 依赖探测与优雅停机关闭 SSE；网关 36 个 `cargo test` 测试，覆盖速率桶、单活领导租约与主备接管、同房间跨连接与跨节点路由共享速率、多实例共享 SQLite 账本并发、真实 TCP 转发、连接与首包上限、活动重置的空闲超时、策略缓存、路由对账、同节点跨房间端口隔离、入口与端口租约原子提交/回滚、官方房间删除后停止监听、撤路竞态、路由失败断流、状态端点双令牌轮换及指标脱敏。
- 客户端 UI Playwright：30 项，使用浏览器 mock 覆盖登录门禁、勾选后跨启动恢复与未勾选不持久化、独立个人资料页、Google Workspace / Material 3 外壳、命令面板检索与焦点恢复、通知筛选与跳转、运行组件固定版本与校验、房间历史与服务弹窗、可读性字号下限（含移动导航角标不低于 11px）、浅色/深色主题无绿色残留、只读共享、当前设备保护、登录后不自动组网且显式进入已加入房间才连接、仅剩一个已加入房间时仍可从卡片进入、创建房间绑定可用服务器组、邀请码直接加入与待确认申请状态、首次兑换遇设备尚未连接中心时自动重试、待确认申请不计入已加入且兑换后不组网、成员详情/固定 IP 冲突/清空恢复自动、审批容量不足仅显示业务原因、只读共享隐藏成员详情与备注、强制下线文案、取消管理员授权后重新授权并连接、新增次级页面敏感字段不渲染及 `375 / 900 / 1280` 响应式。
- 管理台 Playwright：24 项，使用构建产物预览与浏览器路由模拟，覆盖登录门禁、Google Workspace / Material 3 外壳与侧栏路由、总览在线成员整卡下钻、在线设备与服务器节点语义隔离、EasyTier 节点页只请求管理员服务器节点接口且不混入用户设备、EasyTier 节点增删改启停与管理员端点回显、全局策略切换与能力锁定、普通用户导航裁剪、普通用户选择可用服务器组创建房间、长账号名不撑破用户详情、弹窗焦点进入与 Escape 关闭、375px 底部导航触控热区与横向滚动、明暗主题无绿色残留、可读性基线、接口额外敏感字段不渲染、审计页成员固定 IP/备注中文摘要、强制下线提示、控件样式、受管额度能力门禁、成员详情/固定 IP 冲突与清空、等级编辑弹窗与底部导航层级、375px 成员编辑面板不横向溢出和多视口响应式。
- 管理台真实后台走查：`node .runtime/ui-previews/google-admin/walkthrough/background-walkthrough.mjs`，真实 `easytier-web + control-api` 快照 + 构建后管理台，无头 Chrome，51 项检查、0 问题、39 张截图；覆盖六页、房间详情/邀请码、用户详情/等级编辑、普通用户/管理员、`1440 / 1280 / 900 / 375` 与明暗主题，检查横向溢出、视口外元素、小字号、裁切、低对比度、无标签控件、弹窗焦点、标题孤字、控制台错误与 DOM 敏感值泄露。脚本不随仓库提交。
- 真实进程：`node scripts/e2e-member-fixed-ip.mjs` 15 个阶段通过（真实 `easytier-web` + `control-api` + 三台真实 `easytier-core --no-tun`）：成员详情真实数据、设备/共享固定 IP 写入 managed config 并经真实内核重连载入、冲突 409 与网关 400、清空恢复自动、移出设备与共享退出后地址/备注回收、非房主隐私、审计脱敏。该脚本不包含 TUN 数据面验收。
- 真实 TUN：`node scripts/e2e-managed-relay-tun.mjs` 8 个阶段通过（管理员权限，真实 Wintun）：双节点受管握手、真实 TUN 上下行 SHA-256、上下行令牌桶限速、周期额度耗尽阻断且账本不超发；仅限诚实客户端本机多进程证据，不代表跨主机吞吐或恶意客户端不可绕过。
- 真实 Tauri 补充验收（2026-12-17，隐藏窗口 + 运行时 WebView2 CDP）：只读共享面板不显示虚拟 IP、系统、版本、最后在线、备注与编辑入口，无“进入房间”且保持未组网；审批容量错误仅显示 `B1010` 业务原因并保留待确认申请；SSE 404 轮询降级约 4973ms 刷新且无错误横幅。生产二进制不含 `remote-debugging-port`，CDP 仅在验收运行时通过 WebView2 环境变量临时开启；证据位于 `.runtime/acceptance-20261217/`，与 `--no-tun` 本机回环中心边界一致。
- 管理台真实页面点击（2026-12-17）：无头 Chrome 直接登录真实 `control-api`，在用户详情选择 `Plus` 与 `1 天` 并点击“应用等级”；界面显示到期时间，PUT 响应、详情接口与 SQLite `bintier_user_tier_assignments.expires_at` 三处一致，有效期为 86399 秒；随后在同一页面恢复“普通”，接口与数据库到期时间清空。无页面错误、控制台错误或失败请求，证据位于 `.runtime/acceptance-20261217/admin-timed-tier-results.json` 与两张截图。
- 两端 CI 均已加入 Playwright Chromium 安装与 `npm run test:e2e`。
- 2026-12-17 晚真实进程复验（本机回环、非提权、不操作桌面）：`e2e-production.mjs` 13 阶段、`e2e-member-fixed-ip.mjs` 15 阶段、`e2e-managed-relay.mjs` 6 阶段、`e2e-relay-failover.mjs` 3 阶段、`e2e-relay-load.mjs` 2 阶段全部通过。脚本在登记服务器节点前启动并等待真实 EasyTier 2.7.1 服务器节点，覆盖 2.7.1 节点准入、服务器组与内核配置、成员固定 IP、受管计量/额度/撤路、主备接管和并发额度；本轮定位并修复节点探针对瞬时空版本/`unknown` 的竞态。脱敏汇总见 `.runtime/acceptance-20261217/real-process-results.json`，详细运行产物在各 `.runtime/e2e-*` 目录，含测试凭据，不得提交或外发。本轮没有管理员权限，未重新执行需交互式 UAC 的 `e2e-managed-relay-tun.mjs`，也未重新操作真实 Tauri UI；不得据此宣称真实 Tauri + Wintun、公网跨主机 TUN 吞吐或恶意客户端绕过已复验。
- 备份恢复：`node --test scripts/center-db-backup.test.mjs` 6 项通过，覆盖在线备份包含 WAL 数据、拒绝覆盖已有快照、未带 `--yes` 拒绝恢复、恢复前回滚快照、校验和或损坏快照拒绝恢复、`--keep` 只轮换约定命名快照、周期调度失败重试与停止、真实周期快照生成及调度参数校验。

### C8. 桌面端连接意图与退出收尾

- `bin-instance::InstanceManager::center_supervise` 不再因“已登录 + `auto_connect=true`”自行拉起内核；启动、登录、重新登录与设置页开关都保持 `center_desired = None`。`auto_connect` 仅表示进入可连接房间后的断线自动重连权限，只有显式进入已加入的可连接房间或建房 / 加入 / 兑换等需要同步配置的操作才通过 `center_connect_manual` 进入连接态；退出或删除最后一个可连接房间后断开，失败路径只撤销本次临时连接。
- `crates/bintier-desktop/src/commands.rs` 的普通 Tauri 命令均使用 `#[tauri::command(async)]` 在线程池执行，避免同步网络 / 内核操作阻塞窗口事件循环。
- `Backend::begin_shutdown()` 以原子位阻止退出期间的新连接与后台采样；`tray::QuitFlag` 将退出请求幂等串行化。清理线程最多等待 1.5 秒完成中心组网断开，独立 watchdog 最迟 4 秒调用 `process::exit(0)` 兜底，未收尾内核由 Windows Job Object 回收；退出时历史采样使用 `try_lock`，不会反被后台请求锁住。托盘“退出”、界面“退出应用”和登录门禁页退出共用同一路径。
- 2026-12-17 在管理员权限、隐藏窗口和隔离 `BINTIER_HOME_OVERRIDE` 的真实 Tauri 构建上验收：登录不自动组网；真实 UI 建房并绑定服务器组；邀请码明文仅展示一次；新账号首次兑换经延长自动重试验收成功；待确认申请不组网、不显示地址/成员数；房主审批；非房主共享入口裁剪；仅剩一个已加入房间时点击“进入房间”可启动真实 `core.exe` 与 Wintun；断开后进程与适配器消失；再次进入后退出应用，Tauri 与自有内核均在 5 秒内结束；通过管理台使用的同一管理员接口设置约 25 秒限时等级，真实 Tauri 约 1.3 秒生效、约 1.4 秒到期恢复且保留已有房间和绑定。
- 2026-12-17 最终源码执行 `build-msvc.sh test/check/build --features updater`：13 tests、检查与重建均通过，仅有既有链接器调试信息告警；不带 `TAURI_CONFIG` 的普通产物位于 `crates/bintier-desktop/target/debug/BinTierControl.exe`，并同步覆盖 `.runtime/tauri-ui-accept/BinTierControl.prod.exe`，二进制不含 `remote-debugging-port`。随后以该普通产物配合隐藏窗口和仅运行时启用的 WebView2 CDP 完成只读共享隐私、审批容量错误与 SSE 404 降级复验，结果见 C7。测试中心仍为本机回环，不能写成跨机双端互连成功。

### C9. 按需 TUN 提权助手（2026-12-17）

- 目标：主界面保持普通权限常驻，进入房间（创建、加入、点击「进入房间」或诊断授权）时按需请求一次管理员授权，由受限助手启动 EasyTier 2.7.1 TUN 内核，不再重启整个客户端，不丢失登录态、SSE 与界面状态。
- `crates/bin-platform/src/elevated.rs`：本机命名管道（长度前缀 JSON、64 KiB 帧上限、双工、单实例、拒绝远程客户端）；`privilege.rs` 将 UAC 取消映射为 `ElevationCancelled`。
- `crates/bin-instance/src/elevated.rs`：父进程创建随机管道令牌并调用 `ShellExecuteW("runas")`；助手在 `main()` 最前识别 `--bintier-elevated-helper=<token>`，连接管道后完成挑战应答（防止同机进程抢连），再读取会话令牌与 RPC 端口，自行向编译期绑定中心校验、校验 EasyTier 2.7.1 完整性并启动 TUN 内核。助手只经命名管道收会话信息，不回显地址/令牌/`machine_id`；父进程断开或退出时管道关闭，助手在最多 400ms 宽限后强杀并回收内核。
- `crates/bin-instance/src/manager.rs`：`center_connect_manual` 在普通权限下允许一次按需授权；`center_supervise` 自动重连传 `allow_elevation=false`，不静默弹 UAC，只落 `needs_admin` 故障等待房间页「重新授权并连接」。持久化 `runtime_pid` 记内核 PID；取消授权或 TUN 失败返回 `running=false, needs_admin=true`。`center_disconnect` 等待助手回收内核（含 2.5 秒余量）。
- 客户端 UI：`CenterView` 去掉「以管理员重启」，TUN 未启动横幅改为「重新授权并连接」并显示等待系统授权状态；`App` E5001 动作改为「前往房间」，诊断动作改为「授权并连接」并调用 `center_connect`；`SettingsView` 显示「按需授权（进入房间时请求）」；`faults.ts`、通知、诊断与 `bin-state` 提示同步，不再要求重启客户端。
- 测试：`bin-instance` 74 项（新增挑战应答校验、管道离线判定、父进程断开后强杀托管子进程）、`bin-ipc` 127 项、客户端 workspace 389 项通过（1 ignored）；客户端 Playwright 30 项通过（新增 `?deny-elevation=1` mock 场景验证提示与按钮且不出现「以管理员重启」）；真实 `BinTierControl.exe` 以非提权助手模式启动并通过命名管道走完挑战应答，返回固定错误「未取得管理员权限，无法启动 TUN 虚拟网卡」后退出码 1，无 Tauri 窗口。
- 隔离目录与实机复验（后续完成）：确认 `ShellExecuteW("runas")` 不会继承运行时 `BINTIER_HOME_OVERRIDE`，曾导致提权助手落到默认用户目录并使用另一设备身份。`crates/bin-config/build.rs` 新增仅在构建期显式设置的 `BINTIER_ACCEPTANCE_HOME`，`crates/bin-config/src/paths.rs` 按运行时覆盖、编译期验收目录、`USERPROFILE`/`HOME` 顺序解析；命名管道仍不接收任意数据目录。新增 `compiled_acceptance_home_survives_elevation_environment_reset` 单测。随后在真实 Tauri 中完成 UAC「是」→ 提权助手 → 隔离目录 `core.exe` → Wintun Up → 断开回收 → 第二次 UAC 重连 → 退出全回收，详见 C11。

### C10. 真实公网 2.7.1 与非提权真实 Tauri 补充验收（2026-12-17）

- 环境：真实 `easytier-web`、真实 `control-api`、真实 EasyTier 2.7.1、真实公网 EasyTier 2.7.1 服务器节点、隐藏窗口与隔离主页目录的真实 Tauri 壳及 WebView2；当前会话为普通权限，不接受用户桌面操作。测试用户配置仅在本轮新建设备的 SQLite 行中写入 `no_tun=true`、`use_smoltcp=true`、`bind_device=false` 作为非提权验收夹具，未改产品代码或默认配置。
- 真实内核链路：按中心下发的配置启动真实 `core.exe`，加载版本为 `2.7.1-0d9c52b1-20261115`，配置确认 `no_tun=true`、`use_smoltcp=true`、`bind_device=false`、未开启 `disable_p2p`、未关闭标准加密；房间 `networks.secure_mode=0`（标准加密）且内核配置无 Noise `secure_mode` 段。`easytier-cli peer list` 同时看到本地节点与一个公网对端，远端版本同为 `2.7.1-0d9c52b1-20261115`，连接成本 `p2p`、隧道 `tcp`、丢包 `0.0%`，双向流量计数非零。中心房间详情显示成员在线 1、绑定“华南节点”且启用节点 1；停止测试内核后，中心在线成员归零，真实 Tauri 的在页状态在 25 秒观察窗内自动刷新为 0。
- 真实 Tauri 登录与资料：通过真实 UI 登录后保持未组网；勾选“记住登录状态”后退出真实 Tauri，再以同一隔离目录重启，无需重新输入账号密码即完成自动登录且仍不自动组网，Web 侧 `localStorage` 与 cookie 均为 0。点击右上角账户入口进入独立“个人资料”页，真实显示注册时间、当前等级、房间上限/已用/剩余、成员上限与“华南节点”可用范围；房间页与资料页的文本和 HTML 敏感值扫描均为 0 命中。
- 真实 Tauri 房间与管理台：实时房间页显示测试房间已加入、服务器组“华南节点（1 个节点）”；通过真实 Tauri IPC `quit_and_stop_all` 退出后进程正常结束。无头 Chrome 使用真实管理员会话打开管理台“节点”页，仅渲染 1 个管理员登记的 EasyTier 服务器节点，可增改停删，同一中心 `/api/servers` 的 17 个用户设备均未出现在节点页；普通用户访问 `#/nodes` 被重定向到 `#/overview` 且不请求管理员节点接口；“全局”页正常加载 `P2P 优先`/`强制中继` 能力说明；总览“在线成员”整卡可直接进入 `#/online-members`。
- 证据与边界：脱敏结果位于 `.runtime/real-tauri-20261217/results.json`，截图保存在同目录，测试账号与令牌不写入文档。该证据证明真实 2.7.1 内核经中心配置可与真实公网 2.7.1 节点完成标准加密握手并保持在线，但不是 Tauri 启动 Wintun 的验收；当前普通权限会话无法静默完成 UAC，故真实 Tauri + 真实 Wintun + 公网 2.7.1 节点、跨主机 TUN 吞吐与恶意客户端绕过仍待部署环境专项验收。

### C11. 真实 Tauri + Wintun + 公网 2.7.1 复验（2026-12-17）

- 环境：隔离 `e2e-production.mjs --keep` 启动的真实 `easytier-web` 与双 `control-api`、真实 EasyTier 2.7.1 内核与 Wintun、管理员已登记并验证的真实公网 EasyTier 2.7.1 服务器节点与服务器组、隐藏窗口真实 Tauri/WebView2；不操作用户桌面，也未停止用户已有中心进程。
- 验收脚本：`.runtime/acceptance-20261217-wintun-public/verify-tauri-wintun.mjs` 通过真实 WebView2 CDP 触发 UI 操作，真实 UAC 直接由用户确认；验收构建通过 `BINTIER_ACCEPTANCE_HOME` 编译期绑定隔离目录，中心绑定到隔离控制面。
- 通过阶段：
  - 登录成功；登录后未自动组网、未创建 Wintun；账户入口进入个人资料页后异步加载完成，显示注册时间、等级权益与公网服务器组；房间组显示“1 个 EasyTier 服务器节点”。
  - 真实 UI 创建房间；UAC 后提权助手启动隔离目录 `core.exe`（进程名 `core`，隔离中心日志推进）；Wintun 适配器出现且为 Up、有 IPv4；`easytier-cli peer list` 观察到公网对端版本 `2.7.1`、`p2p`、`tcp`、双向字节计数；页面文本与 HTML 对端点、节点名、网络密钥、`machine_id` 扫描均为 0 命中。
  - 点击断开后 UI 显示未连接，真实内核与 Wintun 回收；再次进入房间经第二次 UAC 启动真实内核与 Wintun，并重新连接公网 2.7.1 对端、观察到双向字节。
  - 通过真实 IPC `quit_and_stop_all` 退出，Tauri、内核与 Wintun 全部回收。
- 结果与证据：`.runtime/acceptance-20261217-wintun-public/tauri-wintun-results.json` 中所有阶段为 `true`、`passed=true`；同目录有截图和验收夹具。该目录及 `.runtime/e2e-*` 含测试材料，不得复制到文档、回复或提交。
- 修复：见 C9，提权助手不再依赖被 UAC 丢弃的运行时覆盖变量，也不从管道接收路径；最小字段契约保持，`bin-config` 70 项、客户端 workspace 390 passed/1 ignored、桌面壳 13 passed。
- 边界：该结果证明真实 Tauri + Wintun + 单台受控客户端连接真实公网 2.7.1 服务器节点。它不等同于两台受控 TUN 客户端之间的公网跨主机吞吐；当前环境无第二台可控主机和远程登录凭据，跨主机 TUN 吞吐与多机房时延仍未验证。

---

## D. 工作区现场

- `D:/WorkCode/BinTierControl`：无 commit；顶层源码与文档大多为 untracked。不要依赖 Git 回滚。
- `D:/WorkCode/BinTierControl/.runtime/client-work/BinTier`：独立 git 仓，累计百余项未提交变更；包含本项目连续开发，勿覆盖。
- 运行态 `.runtime/center`、`.runtime/e2e-*`、`target-*`、`dist` 可能包含测试令牌、地址或机器标识，不能原样复制到文档、回复或提交。
- 不要杀掉用户已有的 Vite、控制面或中心进程；本地验证端口应使用独立端口和临时目录。

---

## E. 验证基线

最近一次已通过：

| 检查 | 命令 | 结果 |
|---|---|---|
| 控制面 | `cd server/control-api`；设置 `CARGO_TARGET_DIR=target-alt` 与 mingw `PATH` 后 `cargo test` | 132 passed、0 failed、3 ignored（忽略项为需本地 2.7.1 标准加密/Noise 或真实旧节点的探测测试） |
| 受管中继网关 | `cd server/relay-gateway`；设置 `CARGO_TARGET_DIR=target-alt` 与 mingw `PATH` 后 `cargo test` | 36 passed |
| 管理台构建与浏览器回归 | `cd web/control-web && npm run build && npm run lint && npm run test:e2e` | 构建通过；24 passed |
| 管理台真实后台页面走查（2026-12-16） | `node .runtime/ui-previews/google-admin/walkthrough/background-walkthrough.mjs` | 51 项检查、0 问题、39 张截图；真实快照 + 真实 `easytier-web`/`control-api` + 构建后管理台 |
| 客户端 UI 构建与浏览器回归 | `cd .runtime/client-work/BinTier/ui && npm run build && npm run test:e2e` | 构建通过；30 passed（含按需授权取消与重新连接回归） |
| 客户端 Rust workspace | `cd .runtime/client-work/BinTier`；设置 `BINTIER_CENTER_SERVER=http://127.0.0.1:18080` 后 `cargo test --workspace` | 390 passed、0 failed、1 ignored（含自动登录门禁、中心撤销清理、登录不组网、退出收尾、按需提权助手与编译期隔离目录单测） |
| 真实进程链路 | `node scripts/e2e-production.mjs` | 13 个阶段通过：双真实 `control-api` 共享 SQLite 事件通道与每用户 8 条 SSE 名额、真实内核载入房间实例、动态服务器组（重启内核核对新节点生效/旧节点移除）、邀请、限时等级、强制下线、禁用启用 |
| 真实成员详情与固定 IP 链路 | `node scripts/e2e-member-fixed-ip.mjs` | 15 个阶段通过：真实成员详情、设备/共享固定 IP、冲突 409、清空恢复自动、移出/退出回收、非房主隐私与审计脱敏 |
| 真实受管中继链路 | `node scripts/e2e-managed-relay.mjs` | 6 个阶段通过：双真实 EasyTier 节点双网关路由、真实网关计量、官方房间消失后独立停流、额度耗尽不超发、限时等级到期撤路与旧监听关闭 |
| 真实受管中继 TUN | `node scripts/e2e-managed-relay-tun.mjs`（管理员权限） | 8 个阶段通过：真实 Wintun、双节点受管握手、真实 TUN 上下行 SHA-256、上下行限速、额度耗尽阻断且账本不超发；仅代表诚实客户端本机多进程路径，不证明跨主机吞吐或恶意绕过抗性 |
| 真实受管中继主备 | `node scripts/e2e-relay-failover.mjs` | 3 个阶段通过：真实双进程租约互斥、备用不就绪、强制终止后接管恢复转发 |
| 真实受管中继高并发额度 | `node scripts/e2e-relay-load.mjs` | 2 个阶段通过：192 条并发真实 TCP 连接共享周期额度，账本与上游实收严格等于上限 |
| 备份恢复脚本 | `node --test scripts/center-db-backup.test.mjs` | 6 passed；真实中心库备份冒烟通过 |
| 桌面壳 | `crates/bintier-desktop/build-msvc.sh test/check/build --features updater`；`BINTIER_CENTER_SERVER=http://127.0.0.1:18080` | 2026-12-17 `test` 13 passed、普通 `build` 通过；仅有既有链接器调试信息告警；最新按需授权构建位于 `crates/bintier-desktop/target-e2e-tauri-v5/debug/BinTierControl.exe` 并同步到 `.runtime/tauri-ui-accept/BinTierControl.prod.exe` |
| 提权助手真实进程冒烟（2026-12-17） | 非提权启动 `BinTierControl.prod.exe --bintier-elevated-helper=<随机令牌>`，PowerShell 管道服务端完成挑战应答 | 助手入口在 Tauri 之前执行，挑战应答通过，读取请求后返回固定错误「未取得管理员权限，无法启动 TUN 虚拟网卡」，退出码 1，未泄露令牌/地址；不等同提权成功或真实 TUN |
| 真实 Tauri 全链路验收（2026-12-17） | 管理员权限、隐藏窗口与隔离 `BINTIER_HOME_OVERRIDE` 的普通构建；`e2e-production.mjs --keep` 真实中心 | 登录不组网；真实 UI 建房与服务器组绑定；邀请码一次性明文、首次兑换自动重试、待确认不组网；房主审批与非房主入口裁剪；单房间按钮进入后真实 `core.exe` 与 Wintun 启动、断开回收、退出应用 5 秒内结束；通过同一管理员接口设置 25 秒限时等级，约 1.3 秒生效、1.4 秒恢复且保留房间。回环服务器端点出现 `os error 10049`，不等同跨机互连 |
| 真实 Tauri 补充 UI 复验（2026-12-17） | 普通构建 + 隐藏窗口 + 仅运行时 WebView2 CDP；真实中心与真实 IPC | 只读共享隐私、审批容量 `B1010` 业务错误且无连接误导、SSE 404 两次后约 4973ms 轮询刷新，3 项通过；生产二进制不含 `remote-debugging-port` |
| 标准加密与 2.7.1 节点探测（2026-12-17） | `cargo test real_probe_accepts_271_standard_server -- --ignored`、`cargo test real_probe_accepts_271_server_with_noise_flag -- --ignored`；另以 `BINTIER_VERIFY_TEST_ENDPOINT` 指向非 2.7.1 节点运行拒绝测试；真实 `control-api` 重启后通过管理员接口重新启用公网节点 | 本机真实 2.7.1 标准加密服务端通过探针并读出 `2.7.1`；带 Noise 标志的 2.7.1 服务端仍按内核版本通过；非 2.7.1 节点被拒绝且错误不包含端点；公网 EasyTier 2.7.1 节点验证通过，3 个绑定房间恢复入口，19 个房间全部为标准加密。该结果不代表真实 Tauri + 真实公网 2.7.1 节点接入已复验 |
| 真实管理台节点页隔离复验（2026-12-17） | 无头 Chrome 打开真实 `http://127.0.0.1:5173/#/nodes`，读取真实管理员令牌鉴权后的接口 | 页面只渲染 1 个管理员登记的 EasyTier 服务器节点；同一中心 `/api/servers` 返回 16 个用户设备，但节点页 DOM 0 个设备名、无“已连接设备”分段、无“全部节点”入口 |
| 管理台真实限时等级点击（2026-12-17） | 无头 Chrome 直连真实 `control-api`，页面选择 `Plus` / `1 天` | 界面、PUT 响应、详情接口、SQLite 到期时间一致（86399 秒）；同页恢复“普通”后到期时间清空；0 页面错误、0 控制台错误、0 失败请求 |
| 真实公网 2.7.1 内核与非提权 Tauri 补充验收（2026-12-17） | 真实 `easytier-web` + `control-api` + `easytier-core` 2.7.1 + 公网 2.7.1 节点；隐藏窗口、隔离主页目录的真实 Tauri；测试用户夹具 `no_tun=true/use_smoltcp=true/bind_device=false` | 公网对端握手为 `p2p/tcp`、版本 `2.7.1-0d9c52b1-20261115`、丢包 0%；中心在线成员由 1 自动归零；真实 Tauri 记住登录跨重启自动登录、独立个人资料页、房间动态刷新、真实 IPC 退出均通过；管理台节点页仅 1 个管理员节点、隐藏 17 个用户设备，普通用户访问被重定向，全局页与在线成员直达通过；未完成 UAC/Wintun |
| 真实 Tauri + Wintun + 公网 2.7.1 复验（2026-12-17） | 隔离真实中心 + 隐藏窗口真实 Tauri + 真实 UAC 提权助手 + 真实 EasyTier 2.7.1/Wintun + 公网 2.7.1 服务器节点与服务器组；`BINTIER_ACCEPTANCE_HOME` 编译期隔离 | `tauri-wintun-results.json` 全阶段通过：登录不组网、资料页与隐私、服务器组、真实 UI 建房、UAC/内核/Wintun Up/IPv4、公网 `2.7.1` `p2p/tcp` 与双向字节、断开回收、二次 UAC 重连、退出全回收；脚本以隔离日志与进程名校验内核；跨主机 TUN 吞吐仍需第二台受控主机 |

PowerShell 基线命令：

```powershell
cd D:\WorkCode\BinTierControl\server\control-api
$env:CARGO_TARGET_DIR='target-e2e'
$env:PATH="D:\tools\mingw64\bin;$env:PATH"
cargo test
```

```powershell
cd D:\WorkCode\BinTierControl\.runtime\client-work\BinTier
$env:BINTIER_CENTER_SERVER='http://127.0.0.1:18080'
cargo test --workspace
```

```powershell
cd D:\WorkCode\BinTierControl\web\control-web
npm run build
npm run test:e2e
```

```powershell
cd D:\WorkCode\BinTierControl\.runtime\client-work\BinTier\ui
npm run build
npm run test:e2e
```

---

## F. 尚未完成与后续顺序

1. **可重复的真实链路验收入口**：`scripts/e2e-production.mjs` 已覆盖真实中心、控制面、两台真实内核、动态服务器组、邀请、限时等级、SSE 会话关闭、强制下线与禁用启用；`scripts/e2e-member-fixed-ip.mjs` 已覆盖真实成员详情、设备/共享固定虚拟 IP、冲突校验、清空恢复自动、移出/退出回收与审计脱敏；`scripts/e2e-managed-relay-tun.mjs` 已在管理员权限下以真实 Wintun 通过 8 个阶段，覆盖诚实客户端本机多进程的真实 TUN 上下行、限速与额度阻断，均默认不打印敏感值。`scripts/sse-degrade-proxy.mjs` 已用于真实 Tauri 的 SSE 404 降级验证。真实跨主机 TUN 吞吐与多节点吞吐仍未验证，需要第二台可控 TUN 主机和对应网络条件；当前环境无远程登录凭据，不得用同机回环替代。
2. **真实 Tauri 全链路**：已实机验证登录不自动组网、真实 UI 建房并绑定服务器组、邀请码一次性明文、首次兑换自动重试、待确认不组网且不显示地址/成员数、房主审批、非房主共享入口裁剪、仅剩一个已加入房间时从卡片进入并启动真实 `core.exe`/Wintun、断开回收、退出应用 5 秒内结束；约 25 秒限时等级约 1.3 秒生效、1.4 秒恢复并保留房间与绑定。后续完成只读共享隐私、SSE 404 轮询降级、审批容量错误提示、记住登录跨重启、独立个人资料页和在线状态刷新。2026-12-17 进一步通过真实 Tauri + UAC 提权助手 + Wintun + 公网 2.7.1 服务器组全流程：登录不组网、资料页隐私、真实 UI 建房、隔离内核与 Wintun Up、公网 `p2p/tcp` 与双向字节、断开回收、二次 UAC 重连、退出全回收（`tauri-wintun-results.json`）。该结果仍是单受控 TUN 客户端连接公网服务器节点，不等同于双客户端跨主机数据面吞吐或同组多节点冗余验收；后者仍需第二台受控主机。可重复操作见 `docs/真实Tauri全链路验收清单.md`；Playwright 仍是浏览器 mock，不能替代真实桌面壳验收。
3. **受管速率与流量额度数据面**：已实现网关、计时账本、入口安全切换、单活领导租约与主备接管，并有三节点路由共享、并发账本、192 条真实 TCP 连接短时额度及真实 Wintun 8 阶段验收。用户明确不要求严格强制中继，当前边界是 EasyTier 2.7.1 普通 P2P 仍可能绕过透明网关，透明网关也无法在认证前识别恶意成员，因此默认门禁仍关闭，不得写成不可绕过的断网、限速或流量额度承诺。后续如面向不可信客户端开放强制能力，仍需补跨主机与真实多节点吞吐、认证前伪造连接、跨主机主备切换和长时间压力测试。
4. **多实例与生产入口**：会话、操作限流、SSE 失效提示与每用户 8 条连接名额及服务器组拓扑/刷新、房间创建上限、房间成员容量和邀请码兑换互斥均已使用共享 SQLite，受管中继网关使用单活领导租约；每个实例 `/metrics` 按 Prometheus 标准做法分散抓取并由 PromQL 聚合，无中心聚合端点。单机 SQLite 在线备份/停机恢复、`--keep` 保留策略与内置前台周期调度已完成，控制面与受管中继状态端点均已支持双令牌手工平滑轮换。生产入口基线已补齐精确 CORS 白名单、安全响应头、64 KiB 请求体上限、`/api/ready`、非回环内部令牌与默认 admin 口令门禁、优雅停机关闭 SSE，并在 `docs/多实例部署与运维.md` 提供 TLS、同源管理台、静态 CSP、防火墙、探针和停机步骤。上述能力以单主机共享 SQLite 部署为上线范围；跨机压力测试、跨主机备份、异地复制、调度进程守护、自动轮换编排与内部令牌无中断轮换仍是后续增强项，具体 TLS/Ingress 也须在目标环境复验。
5. **桌面壳与实机细节**：显式退出后进程结束与自有内核回收已在 2026-12-17 真实 Tauri 中验证，退出链路的幂等、1.5 秒清理等待、4 秒 watchdog 与原子退出门禁已有单测；按需 TUN 提权助手已通过真实 UAC 启动 Wintun、断开/重连/退出回收，`ShellExecuteW` 不继承运行时覆盖变量的问题已由编译期 `BINTIER_ACCEPTANCE_HOME` 隔离目录解决且不从管道接收路径；仍需在安装版默认目录环境复验升级后托盘菜单退出、关窗询问、更新源为空设置，以及真实中心下所有页面的数据与错误态。
6. **自动登录验收边界**：令牌仅内存 / 系统密钥存储持久化、启动必须经中心校验、401/403 清理、网络失败保持门禁、旧持久会话迁移均有 `bin-instance` 单测，登录页勾选状态与跨重载恢复有 Playwright 浏览器 mock 回归；2026-12-17 已在隔离真实 Tauri 实例中完成退出后同目录重启的真实自动登录验收（无需再次输入凭据，仍不自动组网，Web 存储与 cookie 为 0）。仍需在独立用户实例中确认系统密钥存储的真实权限边界与多用户隔离表现。
7. **历史资料清理**：旧 Hearth 文档明确标为历史；客户端旧截图/旧设计资料不再作为当前验收依据。
8. **上游能力边界**：房间所有权仍不可转让；用户禁用是控制面本地状态。强制下线已通过临时设备阻断解决配置服务自动重连，但不能宣称已替代受管数据面的全部断流能力。

---

## G. 接手检查清单

1. 先读本文件、根 `README.md`，涉及 UI 再读 `docs/Google-Material-UI改造方案.md` 和 `docs/Google-Material-管理台改造方案.md`；Calm Precision、Hearth 与 Signal Deck 文档仅用于追溯历史。
2. 检查两个工作区状态，不触碰禁止目录，不使用破坏性 Git 命令。
3. 跑服务端、客户端 Rust、两端前端构建与 Playwright 建立当前基线。
4. 区分“模拟上游/浏览器 mock/真实进程/真实 TUN/真实 Tauri”五类证据，不跨级宣称。
5. 完成后报告修改文件、实际测试结果与未验证项，保持敏感信息不出现在输出中。
