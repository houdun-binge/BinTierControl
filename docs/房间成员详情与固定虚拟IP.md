# 房间成员详情与固定虚拟 IP

更新时间：2026-12-16
范围：房间内成员详情（系统 / EasyTier 版本 / 最后在线 / 房主备注）与固定虚拟 IP 的客户端闭环（校验、冲突、回收、审计）。
不在本次范围：子网路由、房间级禁入（均单独立项）。

---

## 1. 成员详情

成员列表接口：`GET /api/client/networks/{id}/members?machine_id=<当前设备>`。

| 字段 | 说明 | 来源 |
|---|---|---|
| `os` | 系统显示名（如 `Ubuntu 24.04`、`Windows 11`） | `devices.device_os`，复用 `central_db::os_display` |
| `version` | 客户端上报的 EasyTier 版本 | `devices.easytier_version` |
| `last_seen` | 最后在线时间（ISO 8601 文本） | `devices.last_seen_time` |
| `note` | 房主维护的成员备注，最多 60 个可见字符；空串表示清除 | 控制面表 `bintier_room_member_notes` |
| `fixed_ipv4` | 固定虚拟 IP；`null` 表示自动分配 | 官方 `network_members.virtual_ipv4`（设备成员）/ `bintier_room_shares.ip_fixed` 与 `allocated_ipv4`（共享成员） |
| `editable` | 当前查看者是否可以编辑该成员 | 服务端按身份与成员状态计算 |

共享成员（好友共享、邀请码加入）不在官方 `network_members` 中，`room_friend_shares` 通过
`LEFT JOIN devices` 按 `(friend_user_id, machine_id)` 获取系统、版本与最后在线时间。

### 备注规则

- 仅房主可读、可写；非房主成员列表一律返回 `note: null`，服务端只对房主读取备注表。
- 去首尾空白后 1..=60 个可见字符，拒绝控制字符；空串清除备注。
- 待确认申请（`state = requested`）与只读共享（`access = view`）不接受编辑，也不展示成员详情。
- 成员退出、被移出、共享被撤销/拒绝、邀请码被吊销、房间被删除时同步清理备注。

### 可见性矩阵

| 查看者 | 房主备注 | 系统 / 版本 / 最后在线 | 虚拟地址 | 编辑 |
|---|---|---|---|---|
| 房主 | 可见、可编辑 | 可见（待确认申请除外） | 可见（只读共享成员地址除外） | 仅可连接且非待确认成员 |
| 非房主可连接共享查看者 | 不可见 | 可连接成员可见，只读共享 / 待确认成员不可见 | 可连接成员可见，只读共享不可见 | 不可编辑 |
| 只读共享查看者 | 不可见 | 全部隐藏 | 全部隐藏 | 不可编辑 |

客户端界面在 `isViewShare(room)` 或成员为待确认申请时不渲染详情与编辑入口；非房主查看者即使收到
额外敏感字段也不会渲染备注与编辑入口。管理台成员响应继续使用不透明 `member_ref`，不含
`device_id`、`credential_id` 或机器标识；管理员对他人房间只读。

---

## 2. 固定虚拟 IP

接口：`PATCH /api/client/networks/{id}/members/{member}`（房主专属），请求体支持：

```json
{ "virtual_ipv4": "10.144.1.50", "note": "研发测试机" }
```

- `member` 为成员列表中的 `key`：设备成员 `device:<uuid>`，共享成员 `share:<share_id>`。
- 字段均可省略；省略表示不修改。`virtual_ipv4: ""` 表示清除固定地址并恢复自动分配；`note: ""` 表示清除备注。
- 设备成员写入官方 `network_members.virtual_ipv4`；共享成员写入控制面
  `bintier_room_shares.allocated_ipv4` 与 `ip_fixed = 1`，随后重新下发该好友设备的 managed config。
- 共享成员变更返回 `sync_errors` 计数；设备成员地址变化会触发受管房间刷新（如有绑定服务器组）。

### 校验与冲突

1. 只能设置房间 `virtual_cidr` 内的 IPv4 主机地址。
2. 拒绝网络地址（如 `.0`）、网关地址（`.1`）与广播地址（如 `/24` 的 `.255`）；地址格式错误或超出网段返回 `400`。
3. 与房间内其他成员的地址冲突时返回 `409`：
   - 官方设备成员的 `virtual_ipv4` 与 `allocated_ipv4`；
   - 共享成员的 `allocated_ipv4`（`requested` / `pending` / `active` 状态）；
   - 编辑自身时排除自身（`device_id` / `share_id` 比较大小写不敏感）。
4. 校验与写入在同一控制面房间成员租约锁（`bintier_control_locks` 的 `room-members:<owner>:<network>`）内串行执行；
   并发请求同一地址时只有一个成功，其余返回 `409`。涉及官方 `easytier-web` HTTP 写入的步骤跨进程无法与
   SQLite 组成原子事务，多实例部署仍存在极短非事务窗口，不能作为任意外部写操作的强一致保证。

### 清空后恢复自动分配

- 设备成员：`PATCH` 后调用官方 `update_member` 写入 `virtual_ipv4: ""`。EasyTier 2.7.1 的 central reconciler
  重新编译时清除固定覆盖并按房间网段重新分配地址（写回 `allocated_ipv4`，`dhcp = false`）。
- 共享成员：`set_share_address(fixed = None)` 在同一控制面事务内跳过已用地址重新分配，`ip_fixed` 置 0。
- 清空后返回成员详情中 `fixed_ipv4` 为 `null`、`virtual_ipv4` 为新的自动地址；界面上移除「固定 IP」标记。

### 回收

- 移出设备成员（`network_members` 行删除）后，其原固定地址可立即被其他成员复用。
- 共享成员退出（`state = left`）或被撤销/拒绝/吊销（`state = revoked`）后，不再计入占用地址，原地址可复用；
  同步成功后清理终态共享行与备注。
- 删除房间、撤销房间全部共享等路径继续清理共享记录与备注。
- **边界**：移出成员或撤销共享不会立即切断已经建立的 P2P 连接；变更在下次配置同步或重连时生效。
  固定 IP 仅约束房间 CIDR 内的虚拟地址，不提供子网路由或房间级禁入能力。

### 审计

- `network.member.ip.update`：`detail` 仅为 `member.ip.fixed` 或 `member.ip.auto`。
- `network.member.note.update`：`detail` 仅为 `member.note.set` 或 `member.note.clear`。
- 审计、管理台响应与导出不记录固定 IP、备注原文、`machine_id` 或设备标识；管理台审计接口继续执行
  `scrub_audit_text`。

---

## 3. 客户端与管理台

- 客户端成员列表展示系统、版本、最后在线、备注与「固定 IP / 自动」标记；房主可展开行内编辑面板修改
  固定虚拟 IP 与备注，冲突时显示服务端返回的错误文案且保留输入；只读共享不显示地址、系统详情、备注
  与编辑入口。
- 管理台「房间详情 → 成员」展示系统、版本、最后在线、备注、固定/自动状态，并提供整行编辑面板；
  只提交发生变化的 IP 或备注字段；管理员对他人房间保持只读。
- 移除成员确认文案说明“将在下次配置同步或重连时失效”，不宣称即时断开 P2P。

---

## 4. 验证

- 控制面单测/HTTP 集成：`server/control-api/src/social.rs`、`server/control-api/src/api.rs`
  （`room_member_details_fixed_ip_validation_and_privacy`、
  `connect_share_viewer_details_privacy_and_fixed_ip_recycling`、`share_fixed_address_mode_and_note_cleanup`）覆盖：
  校验、冲突、清空恢复自动、大小写不敏感排除自身、移出/退出回收、并发冲突 409、备注可见性与清理、审计脱敏。
- 客户端 Rust：`crates/bin-instance`（URL 成员引用编码、本地预校验、DTO 解析）与 `crates/bin-ipc`（命令注册与 dispatch）。
- 浏览器回归：客户端 UI 与 `web/control-web` 的 `google-material.spec.ts` 覆盖成员详情、固定 IP 冲突与清空、
  只读隐私、非房主不显示备注/编辑入口与 375px 视口不横向溢出（浏览器 mock，不等同真实 Tauri/TUN）。
- 真实进程验收：`node scripts/e2e-member-fixed-ip.mjs`（真实 `easytier-web` + `control-api` + 三台真实
  `easytier-core --no-tun`）已通过 15 个阶段：成员详情真实数据、设备/共享固定 IP 编译进 managed config 并经真实内核重连载入、
  冲突 409 与保留地址 400、清空恢复自动、移出设备与共享退出后地址/备注回收、非房主隐私、审计脱敏。
