# 脚本

## `install-easytier-2.7.1-linux.sh`

在 systemd Linux 服务器上安装或升级 EasyTier 2.7.1 服务端。脚本自动识别 `x86_64`、`aarch64`、`armv7hf`、`armv7`、`loongarch64`、`riscv64`、`ppc64le`、`mips`、`mipsel`，从官方 release 下载对应 ZIP，并用内置官方 SHA-256 校验；也支持离线包。缺少 `unzip`、`sha256sum` 或下载工具时，会通过现有包管理器自动补齐。

全新安装最简命令如下；脚本会交互询问网络名和网络密钥，密钥输入时不回显：

```bash
sudo bash scripts/install-easytier-2.7.1-linux.sh --accelerated
```

无交互环境执行时，用参数或环境变量提供配置，避免密钥进入命令历史：

```bash
sudo --preserve-env=EASYTIER_NETWORK_SECRET \
  bash scripts/install-easytier-2.7.1-linux.sh \
  --network-name my-relay-node \
  --accelerated
```

已有 `/opt/easytier/config/<instance>.conf` 时直接重跑脚本即可，默认使用 `default` 实例并保留现有配置：

```bash
sudo bash scripts/install-easytier-2.7.1-linux.sh
sudo bash scripts/install-easytier-2.7.1-linux.sh --dry-run
sudo bash scripts/install-easytier-2.7.1-linux.sh --accelerated
sudo bash scripts/install-easytier-2.7.1-linux.sh \
  --package /tmp/easytier-linux-x86_64-v2.7.1.zip
```

可选参数：

- `--instance NAME`：systemd 实例名，默认 `default`；对应 `easytier@<instance>.service` 和 `/opt/easytier/config/<instance>.conf`。
- `--package FILE` / `--url URL`：离线 ZIP 或自定义镜像；无论来源都会校验固定 SHA-256。
- `--accelerated`：优先通过 `https://gh-proxy.com/` 加速下载官方 GitHub release；镜像不可用或 SHA-256 不符时自动回退 GitHub 官方直连。可用 `EASYTIER_ACCELERATED_PREFIX` 替换加速前缀。
- `--network-name NAME` / `--network-secret SECRET`：全新安装的网络身份；交互模式下省略后由脚本询问，非交互模式必须通过参数或 `EASYTIER_NETWORK_SECRET` 提供。
- `--peer URI`：全新配置的初始 peer，可重复传入。
- `--with-tun`：全新配置启用 TUN 和 DHCP；默认 `no_tun=true`，作为不创建 TUN 的中继服务端运行。
- `--dry-run`：只检查环境和输出计划，不修改系统。

默认行为与边界：

- 二进制安装到 `/opt/easytier/`，服务为 `easytier@<instance>.service`，在 `/usr/local/bin/` 建立或更新命令链接；已有 `/usr/sbin/easytier-*` 符号链接也会指向新路径。
- 默认下载源是 EasyTier 官方 GitHub Release，核心压缩包始终按内置官方 SHA-256 校验；加速通道只改变传输路径，不会放宽校验。
- 全新配置默认监听 `11010/tcp+udp`、`11011`、`11012`，RPC 只监听 `127.0.0.1:15888`，配置权限为 `0600`。已有配置不会被覆盖，只把 2.6.x 的 `foreign_network_whitelist` 等价迁移为 2.7.1 的 `relay_network_whitelist`；两键同时存在时拒绝继续。
- 安装前将现有 `/opt/easytier` 与 unit 备份到 `/var/backups/easytier/pre-2.7.1-<UTC 时间>-<PID>`；启动检查或 3 秒健康检查失败时自动回滚并恢复旧服务状态。全新安装失败时撤销本次文件和服务。
- 脚本要求 root 和 systemd，不修改防火墙或云安全组，也不配置、启动 `easytier-web`。多实例场景下脚本只重启指定实例，其他正在运行的实例需在升级后按需重启。

## `center-db-backup.mjs`

中心 SQLite（默认 `.runtime/center/et.db`，与官方 `easytier-web`、控制面、受管中继网关共用）的在线备份与停机恢复工具，默认只输出路径、字节数、SHA-256 与阶段结果，不输出账号、令牌或数据库内容。

```powershell
node scripts/center-db-backup.mjs backup
node scripts/center-db-backup.mjs backup --db .runtime/center/et.db --out .runtime/backups/manual.db
node scripts/center-db-backup.mjs backup --keep 14
node scripts/center-db-backup.mjs backup --every 86400 --keep 14
node scripts/center-db-backup.mjs restore .runtime/backups/center-et-<时间>.db --yes
node --test scripts/center-db-backup.test.mjs
```

- `backup` 用 SQLite `VACUUM INTO` 生成一致快照（包含尚未 checkpoint 的 WAL 数据），对快照执行 `PRAGMA integrity_check` 与 `users/devices/networks` 必需表检查，并写入同名 `.sha256`；拒绝覆盖已存在的快照文件。`--keep N` 只轮换 `center-et-<14位UTC时间>.db` 命名的快照（同步删除旧 `.sha256`），不触碰其他文件，非约定命名与 `--keep` 同用会被拒绝。
- `--every <秒>` 启动前台调度循环（1..604800 秒），启动后立即执行一轮，每轮结束后等待该间隔；单轮失败记录 `FAIL scheduled_backup` 后继续，`SIGINT` / `SIGTERM` 等待当前轮完成再退出。`--every` 不能与固定文件名 `--out` 同用，需要指定目录时使用 `--out-dir`；常驻进程由外部服务管理器负责拉起和重启。
- `restore` 必须显式传 `--yes`，先校验快照 `.sha256`（若存在）与完整性；目标库存在时先生成 `<目标库>.pre-restore-<时间>.bak` 回滚快照，再移走旧 `-wal` / `-shm` 并替换，恢复后再执行完整性检查。若当前库无法在线快照则原样复制为 `.raw` 及其 sidecar。
- 恢复前必须停止 `easytier-web`、`control-api` 与 `relay-gateway`；脚本不负责跨主机复制或异地存储，也不能在进程持续写入时安全热恢复。运行产物只留在 `.runtime/`，不得复制到文档。
- 定时备份示例：由服务管理器持续运行 `node scripts/center-db-backup.mjs backup --every 86400 --keep 14`；Windows 任务计划程序请填写实际仓库路径，例如 `node C:\path\to\BinTierControl\scripts\center-db-backup.mjs backup --keep 14`；Linux cron 可用 `0 3 * * * cd /srv/BinTierControl && node scripts/center-db-backup.mjs backup --keep 14`。

## `e2e-production.mjs`

真实进程验收脚本，默认只输出阶段名称，不输出账号口令、Bearer 令牌、服务器地址、网络密钥、peer URL 或机器标识。

前置：

1. 已按根 `README.md` 准备 `vendor/easytier-2.7.1-win64/easytier-windows-x86_64/`。
2. 控制面已构建为 `server/control-api/target-e2e/debug/control-api.exe`。
3. 本机 Node.js 支持内置 `node:sqlite`。

运行：

```powershell
node scripts/e2e-production.mjs
```

覆盖阶段：

- 启动真实 `easytier-web` 与两个共享同一 SQLite 的自研 `control-api` 实例；
- 注册账号、提升验收管理员并登录；
- 启动两台真实 `easytier-core --no-tun` 接入真实配置服务；
- 先启动三台真实 EasyTier 2.7.1 服务器节点并等待监听就绪，再由管理员接口通过真实 2.7.1 准入并登记服务器组，校验客户端安全字段；
- 创建绑定服务器组的房间，由真实中心编译 managed config；重启内核触发重新同步后，从真实内核日志核对 `network_instance_id` 已载入且尝试连接组内节点；
- 动态新增与移除服务器组成员，等待真实中心产生新 managed config 修订；内核重连后核对新增节点被使用、移除节点不再出现；
- 生成邀请码、跨账号兑换并由第二台真实内核接收配置；
- 创建限时等级，验证服务器组范围限制与到期自动恢复；
- 通过主实例修改用户等级、备实例 SSE 接收 `rooms`，验证跨实例失效提示；
- 同一用户在两个实例合计建立 8 条 SSE 后，第 9 条在主、备实例都被 `429` 拒绝，关闭连接后共享名额可回收；
- 建立真实 SSE 流，吊销会话后收到 `session` 并关闭流；
- 同一会话同时在主、备实例建立 SSE，主实例强制下线后两个实例都收到 `session` 并关闭流；
- 强制下线后验证官方配置会话不自动恢复、重新登录才恢复；
- 禁用后拒绝登录与自动重连，重新启用后恢复。

说明：

- 验收机没有管理员权限时，托管实例会在真实内核里反复尝试创建 TUN 适配器失败；脚本只验证真实内核收到并尝试载入配置，不把这种情况写成真实 TUN 数据面验收。
- 服务器组变更后，“下次配置同步或重连使用新节点”通过重启真实内核触发并核对，不依赖官方配置服务的推送时序。

可选参数：

- `--keep`：验收后保留本次启动的进程，并在 `.runtime/e2e-production-*/handles.json` 写入本地实测句柄；不终止已有用户进程。
- `--ports=control,web,config,rpc1,rpc2,node1,node2`：使用固定端口，便于预先以相同中心端口构建 Tauri 壳；第二个控制面实例使用自动选择的空闲端口。

运行产物位于 `.runtime/e2e-production-*`，可能包含测试专用日志和本地口令，只能在本机验收使用，不得提交、复制到文档或对外发送。脚本不会删除产物目录。

## `e2e-member-fixed-ip.mjs`

房间成员详情与固定虚拟 IP 的真实进程验收脚本，默认只输出阶段名称，不输出账号口令、Bearer 令牌、服务器地址、网络密钥、peer URL、机器标识、虚拟 IP 或备注原文。

前置：

1. 已按根 `README.md` 准备 `vendor/easytier-2.7.1-win64/easytier-windows-x86_64/`。
2. 控制面已构建为 `server/control-api/target-e2e/debug/control-api.exe`（或通过 `BINTIER_API_EXE` 指定独立构建产物）。
3. 本机 Node.js 支持内置 `node:sqlite`。

运行：

```powershell
node scripts/e2e-member-fixed-ip.mjs
```

覆盖阶段（15 个）：

- 启动隔离端口的真实 `easytier-web`、`control-api`、一台先监听就绪并通过 2.7.1 准入的真实 EasyTier 服务器节点，以及三台真实 `easytier-core --no-tun`（房主两台设备、受邀账号一台）；
- 成员列表返回真实系统、EasyTier 版本与最后在线时间；
- 设备成员设置固定虚拟 IP 与备注后，真实中心修订 managed config，真实内核重连载入；
- 冲突返回 `409`，网关等保留地址返回 `400`；
- 清空固定 IP 后恢复自动分配并更新编译配置；
- 移出设备成员后原固定地址可复用；
- 共享成员固定 IP 写入 managed config 并经真实内核载入；非房主看不到房主备注且不能编辑；
- 共享成员退出后固定 IP 与备注回收并可复用；
- 管理台审计与审计库记录只有脱敏动作摘要，不含地址、备注原文或设备标识。

脚本使用临时中心库与自动端口，不触碰本机正在运行的中心或用户进程；运行产物位于 `.runtime/e2e-member-fixed-ip-*`，可能包含测试专用日志与本地口令，只允许本机验收使用，不得提交或复制到文档。

## `e2e-managed-relay.mjs`

受管中继真实进程验收脚本，默认只输出阶段结果，不输出账号口令、Bearer 令牌、服务器地址、网络密钥、peer URL、`machine_id` 或网关入口。

前置：

1. 已按根 `README.md` 准备 `vendor/easytier-2.7.1-win64/easytier-windows-x86_64/`。
2. 控制面已构建为 `server/control-api/target-e2e/debug/control-api.exe`。
3. 网关已构建；脚本依次查找 `server/relay-gateway/target-e2e/debug/bintier-relay-gateway.exe`、`target-alt/debug/` 与 `target/debug/`，也可用 `BINTIER_RELAY_GATEWAY_EXE` 指定。
4. 本机 Node.js 支持内置 `node:sqlite`。

运行：

```powershell
node scripts/e2e-managed-relay.mjs
```

覆盖阶段：

- 启动真实 `easytier-web`、`control-api` 与 `bintier-relay-gateway`；
- 注册管理员与普通账号，启动真实 `easytier-core` 接入官方配置服务；
- 先启动两台真实 EasyTier 2.7.1 服务器节点并等待监听就绪，经真实 2.7.1 准入后创建仅包含这两个 `tcp://` 节点的服务器组和带速率/额度的限时等级；
- 创建受管房间，验证双节点服务器组生成两条网关路由，官方中心把房间从 `Standalone` 安全切换为包含全部网关入口的配置；
- 通过真实内核同时经两条受管网关路由连接两台已准入服务器节点并产生流量，核对网关接收计数和账本累计；
- 缩小周期额度后验证真实网关在额度耗尽时关闭连接且账本不超过额度；
- 等待限时等级到期，核对策略、路由与成员强制覆盖配置撤销，房间恢复服务器组直连入口并关闭旧网关监听。

说明：

- 验收机不要求创建 TUN；脚本给房主真实内核显式设置 `no_tun=true` 与 `bind_device=false`，服务器节点使用 `--no-tun`。这两个成员覆盖项只用于无管理员权限的后台验收，不改变产品默认配置。
- 该脚本证明真实进程的双节点受管入口、功能计量、额度阻断与到期撤销；不证明真实 TUN 吞吐、真实多节点吞吐上限，也不证明恶意客户端无法通过 EasyTier 2.7.1 普通 P2P 绕过透明网关。
- 脚本只终止自己启动的子进程，不终止已有的中心、控制面或用户内核。
- 运行产物位于 `.runtime/e2e-managed-relay-*`，包含测试凭据、数据库、日志与临时端口，只能在本机诊断使用，不得提交、复制到文档或对外发送。

## `e2e-managed-relay-tun.mjs`

受管中继真实 TUN 验收脚本，面向 Windows，默认只输出阶段结果，不输出账号口令、Bearer 令牌、服务器地址、网络密钥、peer URL、`machine_id` 或虚拟 IP。

前置：

1. Windows 且可获取管理员权限（脚本会通过 UAC 自动提权；没有管理员权限无法创建 Wintun 适配器）。
2. 已按根 `README.md` 准备 `vendor/easytier-2.7.1-win64/easytier-windows-x86_64/`。
3. 控制面已构建为 `server/control-api/target-e2e/debug/control-api.exe`；网关已构建，也可用 `BINTIER_RELAY_GATEWAY_EXE` 指定。
4. 本机 Node.js 支持内置 `node:sqlite`。

运行：

```powershell
node scripts/e2e-managed-relay-tun.mjs
```

覆盖阶段（共 8 个）：

- 启动真实 `easytier-web`、`control-api` 与受管中继网关；
- 注册管理员、房主与独立受邀账号，启动真实 EasyTier 内核接入真实中心；
- 先启动两台真实 EasyTier 2.7.1 服务器节点并等待监听就绪，经真实 2.7.1 准入后创建绑定双节点服务器组的房间；
- 通过邀请码让独立受邀设备加入并载入真实 TUN 配置；
- 在真实 Wintun 适配器与系统路由上完成双节点受管对等握手；
- 通过真实 TUN 完成上下行传输并校验 SHA-256，同时核对网关卡账本；
- 分别调整上行与下行令牌桶，验证真实 TUN 上传/下载受实际限速且内容完整；
- 缩小周期额度，验证真实 TUN 连接在额度耗尽后被阻断且账本严格不超发。

说明：

- 脚本使用独立临时中心、随机端口与管理员提权的子进程，只终止自己启动的进程。
- 该验收证明的是**诚实客户端、本机多进程**的真实 Wintun/TUN 数据路径、双节点服务器组、实际限速与周期额度；运行夹具对受邀设备显式设置 `bind_device=false` 以规避本机回环绑定错误。它不证明恶意客户端不能绕过受管网关，也不代表跨主机吞吐已经验证；因此 `BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED` 仍默认 `false`。
- 运行产物位于 `.runtime/e2e-managed-relay-tun-*`，可能包含测试凭据、数据库、日志与 Wintun 调试信息，只能在本机验收使用，不得提交、复制到文档或对外发送。

## `e2e-relay-failover.mjs`

受管中继网关真实进程主备验收脚本，默认只输出阶段结果，不输出令牌、服务器地址、peer URL 或机器标识。

前置：

1. 网关已构建为 `server/relay-gateway/target-e2e/debug/bintier-relay-gateway.exe`，或通过 `BINTIER_RELAY_GATEWAY_EXE` 指定二进制。
2. 本机 Node.js 支持内置 `node:sqlite`。

运行：

```powershell
node scripts/e2e-relay-failover.mjs
```

覆盖阶段：

- 启动真实主网关并获取领导租约，创建测试策略与路由后通过真实 TCP 回显上游验证转发；
- 启动共享同一 SQLite 的真实备用网关，核对 `leader=false`、`ready=false`、`active_listeners=0` 且不并行监听；
- 强制终止主网关进程，核对备用网关在领导租约到期后接管监听并通过同一路由恢复真实 TCP 转发。

说明：

- 脚本使用隐藏子进程与随机临时端口，只终止自己启动的网关进程。
- 该脚本验证同机共享 SQLite 的真实进程互斥与故障接管，不替代跨主机时钟同步、跨主机故障切换或真实 TUN 吞吐验收。
- 运行产物位于 `.runtime/e2e-relay-failover-*`，包含测试数据库、日志与临时端口，只能在本机诊断使用，不得提交、复制到文档或对外发送。

## `e2e-relay-load.mjs`

受管中继网关高并发额度验收脚本，默认只输出阶段结果，不输出令牌、地址、peer URL 或机器标识。

前置：

1. 网关已构建为 `server/relay-gateway/target-e2e/debug/bintier-relay-gateway.exe`，或通过 `BINTIER_RELAY_GATEWAY_EXE` 指定二进制。
2. 本机 Node.js 支持内置 `node:sqlite`。

运行：

```powershell
node scripts/e2e-relay-load.mjs
```

覆盖阶段：

- 启动真实网关并配置 512 KiB 周期额度，同时发起 192 条真实并发 TCP 连接，每条尝试发送 16 KiB；
- 核对网关保持存活与就绪，账本累计字节与真实上游实际接收字节均严格等于 512 KiB，活跃连接归零且记录并发额度阻断。

说明：

- 该脚本是短时并发额度一致性验收，不等同于长时间浸泡压测、跨机高并发压测或真实 TUN 吞吐测试。
- 运行产物位于 `.runtime/e2e-relay-load-*`，包含测试数据库、日志与临时端口，只能在本机诊断使用，不得提交、复制到文档或对外发送。

## `sse-degrade-proxy.mjs`

本地验收代理：普通请求原样转发到真实控制面，`/api/client/events` 固定返回 404，用于验证客户端在 SSE 入口不可用时静默降级到轮询。

```powershell
node scripts/sse-degrade-proxy.mjs --listen=54620 --upstream=54611 --log=.runtime/sse-degrade.log
```

- `--listen`：代理监听端口；受客户端编译期 `BINTIER_CENTER_SERVER` 限制，Tauri 壳需以该端口重新构建。
- `--upstream`：真实控制面端口。
- `--log`：每次命中 `/api/client/events` 追加一行 `events=404`，仅用于本机核对降级路径被实际触发。

该代理只用于验收，不进入生产部署。日志文件只包含命中计数标记，可安全查看；但它连接的真实控制面产物仍可能包含测试口令，按 `.runtime` 规则处理。
