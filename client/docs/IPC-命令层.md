# IPC 命令层契约

命令的**唯一**实现体在 `crates/bin-ipc`：

```
前端 invoke("start_instance", {instanceId})  ─┐
                                              ├─→ bin_ipc::Backend  →  InstanceManager
bintier-cli ipc call start_instance '{...}'  ─┘        │
                                                    错误统一为 IpcError{code,message,hint,detail}
```

- 名字表：`bin_ipc::COMMANDS`（以代码为准；桌面壳另有 `dispatch_cmd` / `restart_elevated` / `open_service` / `service_copy_text` / `open_diagnostics_dir` / `hide_main_window` / `quit_and_stop_all` 等壳内命令不在表中）
- JSON 路由：`bin_ipc::dispatch(backend, name, args)`
- Tauri 薄壳：`crates/bintier-desktop/src/commands.rs`（1–3 行/条，只做类型映射）
- CLI 入口：`bintier-cli ipc call <name> '<json>'`（走 `dispatch`，与前端同一条路径）

## 参数约定

- 入参键名 **camelCase**（Tauri 2 会把 `instanceId` 映射到 Rust 的 `instance_id`）；
  入参结构体带 `#[serde(rename_all = "camelCase")]`，所以 `networkName` / `kernelVersion` /
  `corePath` 也是 camelCase。
- **返回值保持 snake_case**：`InstanceView` 等是从 Rust 数据直接序列化的只读视图，
  前端按 TS 类型读即可，不做二次改名（改名会让「后端视图」和「前端模型」两套字段漂移）。
- 缺参数 → `B1005`；键名不存在时 `detail` 只写键名，**绝不 dump 整个 args**（`create_instance` 的 args 含明文密钥）。
- 所有 `Result` 失败一律是 `IpcError`，前端按 `code` 分支，不解析文案。

## 命令表

| 命令 | 入参 | 返回 | 主要错误码 |
|---|---|---|---|
| `system_info` | — | `SystemView` | — |
| `dashboard_summary` | `fast?`（只读缓存不采样） | `DashboardView` | — |
| `listener_defaults` | — | `ListenersSection` | — |
| `list_networks` | — | `NetworkView[]` | — |
| `upsert_network` | `input: UpsertNetworkInput` | `NetworkView[]`（整表） | `B1005` |
| `list_servers` | — | `ServerView[]` | — |
| `add_server` | `input: AddServerInput` | `ServerView[]`（整表） | `B1005` |
| `update_server` | `serverId` + `input: UpdateServerInput` | `ServerView[]`（整表） | `B1005` |
| `remove_server` | `serverId` | `ServerView[]`（整表） | — |
| `list_services` | — | `ServiceView[]` | — |
| `add_service` | `input: AddServiceInput` | `ServiceView[]`（整表） | `B1005` |
| `update_service` | `serviceId` + `input: UpdateServiceInput` | `ServiceView[]`（整表） | `B1005` |
| `remove_service` | `serviceId` | `ServiceView[]`（整表） | — |
| `list_acl_rules` | — | `AclRuleView[]` | — |
| `upsert_acl_rule` | `ruleId?` + `input: UpsertAclRuleInput` | `AclRuleView[]`（整表） | `B1005` |
| `remove_acl_rule` | `ruleId` | `AclRuleView[]`（整表） | — |
| `preview_acl` | — | `string`（PowerShell 脚本，不执行） | — |
| `apply_acl` | — | `ApplyAclView {applied, script}` | `E5001`（未提权）`B1008`（防火墙写入失败） |
| `list_members` | — | `MemberView[]` | — |
| `upsert_member` | `memberId?` + `input: UpsertMemberInput` | `MemberView[]`（整表） | `B1005` |
| `remove_member` | `memberId` | `MemberView[]`（整表） | — |
| `invite_member` | `memberId` + `instanceId` + `includeSecret?` | `MemberInviteView {link, includes_secret, members}` | `B1005` |
| `export_diagnostics` | — | `DiagnosticsView {path, files, bytes}` | `B1900` |
| `purge_events` | — | `PurgeEventsView` | — |
| `list_instances` | — | `InstanceView[]` | — |
| `get_instance` | `instanceId` | `InstanceView` | `B1004` |
| `preflight_instance` | `instanceId` | `PreflightReport` | `B1004` |
| `instance_dir_path` | `instanceId` | `string` | `B1004` |
| `create_instance` | `input: CreateInstanceInput` | `InstanceView` | `E3001` `E3002` |

> **组网模式（`kind`）**：`tun`（默认，TUN 网卡，要管理员）/ `proxy`（无 TUN，本机 SOCKS5 端口进虚拟网，免管理员，`socks5Port` 必填）/ `relay`（无 TUN 纯转发，免管理员）。`proxy` 渲染 `[flags] no_tun = true` + 顶层 `socks5 = 端口`；preflight 仅 `tun` 检查提权，SOCKS5 端口并入占用检查；同 IP 冲突检测覆盖 `tun` + `proxy`。
| `update_instance` | `instanceId`, `patch: UpdateInstanceInput` | `InstanceView` | `B1001` `E1001` `E3001` |
| `remove_instance` | `instanceId` | `null` | `B1004` |
| `start_instance` | `instanceId` | `InstanceView` | `E1001` `E1004` `E2002` `E2004` `E3002` |
| `stop_instance` | `instanceId` | `InstanceView` | `B1002` |
| `restart_instance` | `instanceId` | `InstanceView` | 同上 |
| `list_kernels` | — | `KernelView[]` | — |
| `probe_kernel` | `version` | `string[]`（能力位） | `E1003` `E1005` |
| `import_kernel` | `input: {version, corePath, cliPath}` | `KernelView` | `E1002` |
| `verify_kernel` | `version` | `VerifyView` | `E1001` |
| `set_default_kernel` | `version` | `SystemView` | `E1001`（未安装） |
| `uninstall_kernel` | `version` | `KernelView[]` | `E3001`（默认内核 / 被实例占用）`E1001`（未安装） |
| `list_remote_kernels` | — | `RemoteKernelView[]` | `E1006` |
| `download_kernel` | `input: {version}` | `KernelView` | `E1001` `E1006` |
| `instance_metrics` | `instanceId` | `MetricsView` | — |
| `instance_detail` | `instanceId` | `InstanceDetailView` | — |
| `instance_topology` | `instanceId` | `TopologyView` | `B1002` `E4001` |
| `instance_node` | `instanceId` | `NodeView` | `B1002` `E4001` |
| `instance_routes` | `instanceId` | `RoutesView` | `B1002` `E4001` |

> `instance_detail` 是详情页的复合读：后端持有全局锁后只调用一次 `sample()`，同时产出
> `metrics` 与 `topology`，再单独补一次 `node`。两者出自同一拍，避免前端并发调
> `instance_metrics` / `instance_topology` 时各采一次样、peer 数与吞吐对不上。
> 非运行实例返回空 `metrics` 与空 `topology`、`node = null`；`node` 读取失败不影响整包。
| `instance_log` | `instanceId`, `lines?` | `LogTail` | `B1005` |

## 中心组网与服务命令（账号级）

这些命令走中心的 `/api/client/*`，数据属于登录账号；服务快捷入口只存访问参数，
**绑定本人创建的房间**，不含服务器地址、密钥或 machine_id。

| 命令 | 入参 | 返回 | 主要错误码 |
|---|---|---|---|
| `center_status` | — | `CenterView` | — |
| `center_restore` | — | `CenterView`（仅中心校验通过后为已登录） | `B1010` |
| `center_profile` | — | `CenterProfileView`（个人资料与权益白名单） | `B1009` |
| `center_login` / `center_register` | `input: {username, password, rememberLogin}` | `CenterView` | `B1005` `B1010` |
| `center_server_groups` | — | `CenterServerGroupView[]`（仅组名、说明、启用节点数与可用性） | `B1009` |
| `center_room_create` | `displayName`、`serverGroupId`（必填，可用服务器组） | `CenterRoomState`（房间带安全 `server_group` 展示字段） | `B1005` `B1009` `B1010` |
| `center_history` | `hours?`（1–24，默认 24）、`room?`（房间实例名） | `CenterHistoryView` | — |
| `center_room_rotate_secret` | `networkId` | `CenterRotateSecretView` | `B1008` `B1009` |
| `center_device_remove` | `machineId`、`block` | `null` | `B1008` `B1009` `B1010` |
| `center_blocked_devices` | — | `CenterBlockedDeviceView[]` | `B1009` |
| `center_device_unblock` | `machineId` | `null` | `B1008` `B1009` |
| `center_room_invites` | `networkId` | `CenterRoomInviteView[]` | `B1008` `B1009` |
| `center_room_invite_uses` | `networkId`、`inviteId` | `CenterRoomInviteUseView[]` | `B1008` `B1009` |
| `center_room_share_resync` | `networkId` | `CenterShareResyncView` | `B1008` `B1009` `B1010` |
| `center_room_invite_create` | `networkId`、`expiresHours`、`maxUses`、`requiresApproval?` | `CenterCreatedRoomInviteView` | `B1005` `B1009` `B1010` |
| `center_room_invite_revoke` | `networkId`、`inviteId` | `null` | `B1008` `B1009` |
| `center_room_invite_redeem` | `code` | `CenterRoomView` | `B1008` `B1009` `B1010` |
| `center_room_share_approve` | `networkId`、`shareId` | `number`（配置下发失败数） | `B1008` `B1009` `B1010` |
| `center_room_share_reject` | `networkId`、`shareId` | `null` | `B1008` `B1009` `B1010` |
| `center_room_share` | `networkId`、`friendUserId`、`access?`（`connect` 默认 / `view`） | `CenterFriendsView` | `B1008` `B1009` `B1010` |
| `center_security` | — | `CenterSecurityView` | `B1009` |
| `center_password_change` | `currentPassword`、`newPassword` | `number`（顺带下线的其他会话数） | `B1005` `B1009` `B1010` |
| `center_session_revoke` | `sessionId` | `null` | `B1008` `B1009` `B1010` |
| `center_sessions_revoke_others` | — | `number`（下线数量） | `B1009` |
| `center_services` | — | `CenterServiceView[]` | `B1009` `B1010` |
| `center_service_create` | `input: CenterServiceInput` | `CenterServiceView` | `B1005` `B1009` `B1010` |
| `center_service_update` | `serviceId` + `input` | `CenterServiceView` | `B1005` `B1009` `B1010` |
| `center_service_delete` | `serviceId` | `null` | `B1009` `B1010` |
| `center_service_open` | `serviceId` | `string`（给人看的打开结果） | `B1009` `B1010` `B1900` |
| `center_service_copy` | `serviceId` | `string`（URL / ssh 命令 / UNC 路径） | `B1009` `B1010` |
| `run_diagnostics` | — | `DiagnosticReportView` | — |

`center_service_open` 会先从中心取回书签再交给 `bin_platform::open_service`，
前端不透传主机名；打开前会再次校验主机与类型，避免被篡改的数据进入系统客户端。

`center_login` 与 `center_register` 的 `rememberLogin` 默认 `false`：未勾选时令牌只保存在
当前进程内存，中心身份文件不写会话引用；勾选时只把会话令牌写入系统密钥存储，不保存密码。
`center_restore` 只在启动时恢复用户明确选择保存的会话：先调用中心 `/api/client/profile`
校验，通过后才允许后续命令；`401/403` 清理持久令牌，网络失败保留令牌供重试但继续保持
未登录。`center_profile` 只返回账号、注册时间、房间/成员/速率/流量权益和可用服务器组等
白名单字段，不含服务器地址、peer URL、`machine_id`、令牌或 cookie，且不会自动组网。

`center_connect` 手动进入房间时必须启动 TUN 内核：桌面端在普通权限下按需弹出一次系统授权，
由受限提权助手托管内核，不重启主界面；用户取消时返回 `needs_admin=true` 的未连接状态而不是
要求重启。后台 `center_supervise` 以 `allow_elevation=false` 重连，不会静默弹出 UAC，失败时
保留 `needs_admin` 故障并由房间页「重新授权并连接」再次触发授权。旧 `restart_elevated`
仅作为兼容命令保留。

`center_room_rotate_secret` 只返回 `reconnect_required`、`shares_synced`、`share_errors`，
**不返回新密钥**。新密钥只写入官方控制面；轮换后会重新下发所有 `connect` 好友共享，
只读共享跳过。已有成员与本机内核需要重连一次才会使用新密钥；共享同步失败的数量
会返回给界面提示。

`center_room_share` 的 `access` 只接受 `connect` / `view`：`view` 是只读共享，
不下发 managed-config、不分配虚拟 IP，好友能看到房间但不能加入；对已有共享再次
调用即调整权限（对该好友的所有设备生效）。只读共享的 `join` 会被服务端以 409 拒绝。

`center_room_invite_create` 的 `requiresApproval` 默认 `false`（旧客户端行为不变）。
开启后兑换不会创建成员、不分配虚拟 IP、不下发 managed-config：共享进入 `requested`
状态，邀请者看到「待房主确认」的房间卡，房主在成员列表里用
`center_room_share_approve` / `center_room_share_reject` 处理。通过后才转为待下发并
同步配置；拒绝会作废申请并把邀请次数退回。邀请者撤回申请、房主吊销邀请码或撤销房间/网络同样退回待审批占用的次数；重新申请要重新占一次。
`shareId` 是服务端生成的 UUID，只在房主视角出现；接口响应仍不含邀请码明文、
网络密钥、服务器地址或 `machine_id`。

`center_security` 的会话 `id` 是服务端为展示生成的标识，**不是 Bearer 令牌**；
响应里没有令牌、cookie 或 `machine_id`，设备标签来自官方设备表的别名/主机名。
修改密码会先校验当前密码（错误返回 400，不是 401），再写入官方 `users` 表的
argon2 哈希；成功后保留当前会话并下线其余会话，返回下线数量。`sessionId` 只能
下线本人的其他会话，当前会话会被拒绝（等同退出登录，请走 `center_logout`）。
登录历史取审计表中本人的 `auth.login` / `auth.register`，包含失败记录，最多 20 条。
登录 / 注册时客户端会上报 `machine_id`；同一台设备重新登录会作废该设备的旧会话，
列表里不会堆同一台机器的多个令牌。

`center_history` 的数据**不来自中心**：中心只提供当前快照。客户端后台线程每 30 秒
采样一次逐房间的累计收发计数与用户设备平均延迟，追加写入本机
`~/.bintier/center-history.jsonl`，按登录账号与房间实例名隔离，只保留最近 24 小时
（每小时按时间窗裁剪一次，文件超限也会裁剪）。速率在读取时由累计计数器差分；
计数器回退或采样中断（间隔超过 5 分钟）时 `rx_bps` / `tx_bps` 为 `null`，
界面断线而不是补 0。
响应只含房间实例名、设备数、延迟与速率，不含服务器地址、对端地址或 `machine_id`。

同一次采样还会比较「当前房间集合」与上一次，把变化追加到
`~/.bintier/center-events.jsonl`：新出现记 `connected`，消失记 `disconnected`。
退出登录、停止组网、退出应用或切换账号都会把上一段连接记成中断（主动断开时
立刻补记，不等下一轮采样）；内核 RPC 尚未就绪
（采不到数据）时先不做判断，连续两轮仍看不到实例列表才按「房间已全部退出」记断开——
既不把一次采样失败误报成断线，也不会在最后一个房间退出后让时间线一直停在连接中。
事件文件同样只保留最近 24 小时。`CenterHistoryView.events` 返回选中房间最近 60 条
事件（旧→新），`events_connected` / `events_disconnected` 是窗口内的总数，
`events_truncated` 表示列表被截断；只有事件、没有采样的房间也会出现在 `rooms` 里，
`samples` 为 0。
落盘的每一行还带登录账号（读取时按账号过滤），返回给界面的 `events` 只有时间与
类型，不含账号、地址或密钥。
进程启动后的第一次采样如果发现文件里最后一条已经是 `connected`，不会重复补记，
避免每次启动都凭空多出一次「连接开始」。

## 错误码空间

| 段 | 含义 | 来源 |
|---|---|---|
| `E1xxx` | 内核 | `bin_state::FaultCode`（与日志一字不差） |
| `E2xxx` | 进程 / 端口 / 网段 | 同上 |
| `E3xxx` | 配置 / 密钥 | 同上 |
| `E4xxx` | 控制面 | 同上 |
| `E5xxx` | 平台权限 / 驱动 | 同上 |
| `B1001` | 运行中不可编辑 | 命令层 |
| `B1002` | 未运行 | 命令层 |
| `B1003` | 已在运行 | 命令层 |
| `B1004` | 找不到实例 | 命令层 |
| `B1005` | 参数非法 | 命令层 |
| `B1006` | 未知命令 | 命令层 |
| `B1009` | 中心会话失效，需要重新登录 | 命令层 |
| `B1010` | 中心请求失败 | 命令层 |
| `B1900` | 内部错误 | 命令层 |

`B` 段刻意不复用 `E` 段：`E` 码会被写进日志、诊断包和用户截图，语义一旦固定就不能再挪作他用。

## 事件（单通道）

`bintier://event`，1Hz 由 `backend.poll()` 产生，`kind` 判别：

| kind | 触发条件 | payload |
|---|---|---|
| `instance` | `InstanceStatus` **变化**才发（含 degraded 恢复） | `{ view: InstanceView }` |
| `topology` | peer diff 非空 | `{ id, diff }` |
| `metrics` | 每 1s，运行中的实例 | `{ sample: {id, tick, rate, avg_latency_ms} }` |
| `fault` | 控制面无响应（进程仍活） | `{ id, error: IpcError }` |

`instance` 必须去重：1Hz 无脑推会让前端每秒重渲染一次（有单测守着）。

## 语义边界（容易踩的三条）

1. **前置拒绝 ≠ 启动失败。**
   `start_instance` 先跑 preflight，缺内核/缺密钥/网段冲突直接返回 `E1xxx`/`E3002`/`E2004`，
   **不改状态机**——否则一次「缺内核」会把实例永久涂红，用户补好内核还得手动清故障。
   真正的启动失败（端口占用、spawn 失败、崩溃）才进 `Faulted`。

2. **运行中不可改配置。** `update_instance` 返回 `B1001`。改完不重启内核是不生效的，
   静默「改了但没用」比报错更坏。

3. **拓扑与流量来自同一次 `cli peer`。** 1Hz 采样里两个数字若分两次拉，曲线和拓扑会短暂对不上。

---

### 后加命令的边界

- **`list_networks` 只按网络名分组。** EasyTier 用 `name + secret` 共同标识网络，但 secret
  在本地是逐实例的 `dpapi:inst:<id>` 引用，彼此不可比，所以同名不同密钥的两组会被并成一组。
  等 secret 有可比较的指纹（哈希前缀）再收紧口径。UI 侧只在网络数 ≥2 时显示侧栏。

- **`upsert_network` 写的是档案，不是配置。** 档案（`networks.bin.toml`）只存备注与
  规划网段，**不参与 `core.toml` 生成**，因此运行中也能改，不需要先停实例。主键是网络名：
  改实例的网络名等于换了一个网络，旧档案留在盘上（再建同名网络时备注会回来）；
  `list_networks` 只返回至少有一个实例的网络，所以不会在侧栏留一个点进去是空的行。

- **`add/update/remove_server` 是实例的对端地址簿。** 档案（`servers.bin.toml`）按 **id** 主键、
  名字全局唯一，只存「名字 + `tcp://host:port` 地址 + 备注」，**不参与 `core.toml` 生成**——
  选了哪个地址是实例自己的 `peers` 字段（编辑时从下拉快选，落进实例配置后与地址簿解耦），
  删除地址簿条目不影响已填进实例的地址。地址只做形态校验（`scheme://host[:port]`），
  连通性由内核报错。四个命令都返回刷新后的整张列表，前端直接整体替换。

- **`purge_events` 不提供「全部清空」。** 它只删 `instance_id` 指向已删除实例的事件。
  原因：卡片上的「x 分钟前停止」只有事件流这一个可信来源（`status.since` 跨进程会被填成
  本次读取时刻），一键清空会把活实例的时间线一起抹掉。`OrphanEvents` 计数由
  `dashboard_summary.orphan_events` 给出，为 0 时前端不显示入口。

