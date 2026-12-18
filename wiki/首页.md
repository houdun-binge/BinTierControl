<div align="center">

# BinTierControl 使用文档

**基于 EasyTier 2.7.1 的中心化组网控制、运维与桌面 / Android 接入平台**

把服务器、密钥与组网配置留在中心，让客户端只需登录、进房与组网。

![Version](https://img.shields.io/badge/version-b1.0.0-2563eb?style=flat-square)
![EasyTier](https://img.shields.io/badge/EasyTier-2.7.1-2563eb?style=flat-square)
![Desktop](https://img.shields.io/badge/desktop-Windows%2010%20%7C%2011-0078d4?style=flat-square&logo=windows11&logoColor=white)
![Android](https://img.shields.io/badge/android-8.0%2B%20arm64-3b82f6?style=flat-square&logo=android&logoColor=white)
![License](https://img.shields.io/badge/license-Apache--2.0-475569?style=flat-square)

[主仓库](https://github.com/houdun-binge/BinTierControl) · [问题反馈](https://github.com/houdun-binge/BinTierControl/issues) · [快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始) · [常见问题](https://github.com/houdun-binge/BinTierControl/wiki/常见问题)

</div>

---

> [!IMPORTANT]
> **自行编译客户端必读：`BINTIER_CENTER_SERVER`**
>
> 编译 BinTierControl 客户端前，必须通过环境变量 `BINTIER_CENTER_SERVER` 填写**中心服务器地址**——中心业务控制面 `control-api` 的 HTTP(S) API 入口，格式为 `http(s)://host[:port]`：
>
> - **生产环境**：填写客户端可访问的 HTTPS 域名，例如 `https://center.example.com`；
> - **直连部署**：可填写 `http://<服务器IP>:18080`；
> - **本地开发**：仅当中心与客户端同机时才可填 `http://127.0.0.1:18080`；
> - **不要填**：`udp://...:22020`（EasyTier 配置服务地址）或 EasyTier 服务器节点地址；不能带 `/api` 等路径、查询参数、`#` 片段或令牌；
> - **编译期绑定**：地址写入客户端二进制，运行时不可修改，界面中也没有更换中心的入口；更换中心地址必须重新编译客户端；
> - **失败行为**：未设置或格式非法时，客户端编译直接失败。

---

欢迎使用 **BinTierControl `b1.0.0`**。本项目是基于 EasyTier 2.7.1 的中心化组网平台，包含管理中心、业务控制面、受管中继网关、Windows 桌面客户端与 Android 客户端。

平台把复杂的组网配置收口到中心：

| 角色 | 平台提供的能力 |
| --- | --- |
| 管理员 | 登记并验证 EasyTier 2.7.1 服务器节点、编排服务器组、配置全局模式与用户等级、查看房间与脱敏审计 |
| 房主 / 成员 | 登录桌面端或 Android 客户端，选择中心下发的服务器组创建或加入房间，生成一次性邀请码，按需完成 UAC / Android 系统 VPN 授权后组网 |
| 部署 / 开发者 | 单主机多进程部署控制面、管理台与可选受管中继网关；使用备份恢复、令牌轮换、探针与真实进程验收 |

> 中心始终掌握服务器地址、网络密钥、peer URL、`machine_id`、令牌与 cookie；它们不会进入客户端展示、通知、普通错误、日志、指标或审计。

## 按角色找文档

| 你的目标 | 推荐阅读顺序 |
| --- | --- |
| 第一次把系统跑起来 | [快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始) → [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维) |
| 管理节点、服务器组与用户 | [管理中心使用指南](https://github.com/houdun-binge/BinTierControl/wiki/管理台使用指南) → [服务器节点与服务器组](https://github.com/houdun-binge/BinTierControl/wiki/服务器节点与服务器组) → [用户等级与配额](https://github.com/houdun-binge/BinTierControl/wiki/用户等级与配额) |
| 使用桌面客户端 | [客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南) → [快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始) |
| 使用 Android 客户端 | [Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南) → [快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始) |
| 上线前做安全与部署核对 | [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维) → [安全与隐私](https://github.com/houdun-binge/BinTierControl/wiki/安全与隐私) |
| 开发、测试与验收 | [开发与测试](https://github.com/houdun-binge/BinTierControl/wiki/开发与测试) → [系统架构](https://github.com/houdun-binge/BinTierControl/wiki/系统架构) → [常见问题](https://github.com/houdun-binge/BinTierControl/wiki/常见问题) |

## 文档地图

| 文档 | 内容概要 |
| --- | --- |
| [快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始) | 从零启动 `easytier-web`、`control-api`、管理中心与桌面客户端，完成第一次组网 |
| [系统架构](https://github.com/houdun-binge/BinTierControl/wiki/系统架构) | 组件、端口、数据表、权限模型、关键业务流程与受管中继数据面 |
| [管理中心使用指南](https://github.com/houdun-binge/BinTierControl/wiki/管理台使用指南) | 总览、全局、节点、服务器组、房间、用户、等级、审计逐页操作说明 |
| [桌面客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南) | 桌面端登录门禁、个人资料、房间、邀请码、成员、共享、通知、设置与退出 |
| [Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南) | 安卓登录、五栏导航、按需 VPN 组网、房间、成员、联系人、设备与隐私边界 |
| [服务器节点与服务器组](https://github.com/houdun-binge/BinTierControl/wiki/服务器节点与服务器组) | EasyTier 2.7.1 节点准入、受控探针、动态绑定与客户端可见范围 |
| [用户等级与配额](https://github.com/houdun-binge/BinTierControl/wiki/用户等级与配额) | 内置 / 自定义等级、限时等级、房间与成员上限、服务器组范围、速率流量额度 |
| [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维) | TLS 反代、环境变量、多实例、Prometheus、备份恢复、令牌轮换与受管中继 |
| [安全与隐私](https://github.com/houdun-binge/BinTierControl/wiki/安全与隐私) | 核心资产、产品红线、会话安全、可见性矩阵、威胁模型与上线清单 |
| [开发与测试](https://github.com/houdun-binge/BinTierControl/wiki/开发与测试) | 构建命令、测试矩阵、验证基线、CI 发布与真实 Tauri / Wintun 验收边界 |
| [常见问题](https://github.com/houdun-binge/BinTierControl/wiki/常见问题) | 登录、房间、节点、等级、安全、编译等 42 条高频问题速查 |

## 推荐阅读顺序

1. **[快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始)**：从空环境启动中心、管理台和客户端，并完成第一次组网。
2. **[系统架构](https://github.com/houdun-binge/BinTierControl/wiki/系统架构)**：了解进程、数据表、配置下发路径与权限划分。
3. **[管理中心使用指南](https://github.com/houdun-binge/BinTierControl/wiki/管理台使用指南)**：完成全局策略、EasyTier 节点、服务器组、用户等级和审计操作。
4. **[客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南)**：完成登录、个人资料、建房、邀请、连接、成员管理与退出。
5. **[Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南)**：完成安卓登录、按需 VPN 授权、房间、联系人、设备与隐私核对。
6. **[服务器节点与服务器组](https://github.com/houdun-binge/BinTierControl/wiki/服务器节点与服务器组)**：理解节点准入、服务器组与房间的动态绑定。
7. **[用户等级与配额](https://github.com/houdun-binge/BinTierControl/wiki/用户等级与配额)**：配置普通 / Plus / Pro、自定义等级、限时回退与权益范围。
8. **[部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维)**：准备 TLS、反向代理、备份恢复、指标、多实例和受管网关。
9. **[安全与隐私](https://github.com/houdun-binge/BinTierControl/wiki/安全与隐私)**：上线前核对不可突破的产品边界。
10. **[开发与测试](https://github.com/houdun-binge/BinTierControl/wiki/开发与测试)**：本地构建、自动化测试与真实进程验收。
11. **[常见问题](https://github.com/houdun-binge/BinTierControl/wiki/常见问题)**：排障与能力边界说明。

## 能力总览

| 能力 | 状态 | 入口 |
| --- | --- | --- |
| 中心账号、会话持久化、记住登录、自动登录校验 | 可用 | [客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南) |
| 创建 / 加入 / 退出 / 删除房间，一次性邀请码与审批 | 可用 | [客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南) |
| Android 客户端：登录、个人资料、房间、联系人、设备与按需 VPN/TUN | 可用（真机主链路已验收） | [Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南) |
| EasyTier 2.7.1 节点准入与受控探针 | 可用 | [服务器节点与服务器组](https://github.com/houdun-binge/BinTierControl/wiki/服务器节点与服务器组) |
| 服务器组动态绑定与房间配置刷新 | 可用；官方发布新修订后桌面端与 Android 自动有序重建并恢复（非无损热切换） | [服务器节点与服务器组](https://github.com/houdun-binge/BinTierControl/wiki/服务器节点与服务器组) |
| 普通 / Plus / Pro 与自定义等级、限时到期回退 | 可用 | [用户等级与配额](https://github.com/houdun-binge/BinTierControl/wiki/用户等级与配额) |
| 成员详情、房主备注、固定虚拟 IP、冲突与回收 | 可用 | [客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南) |
| 全局 `P2P 优先` / `强制中继` 模式 | 可用；强制中继需满足部署门禁 | [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维) |
| 登录 / 注册 / 邀请 / 审批共享限流、SSE 实时提示与轮询降级 | 可用 | [安全与隐私](https://github.com/houdun-binge/BinTierControl/wiki/安全与隐私) / [系统架构](https://github.com/houdun-binge/BinTierControl/wiki/系统架构) |
| 强制下线、账号禁用、会话全部下线 | 控制面会话已闭环；不保证已建立 P2P 即时断流 | [安全与隐私](https://github.com/houdun-binge/BinTierControl/wiki/安全与隐私) |
| 受管中继速率 / 流量额度 | 已实现且默认关闭；恶意客户端绕过边界未完全解决 | [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维) |
| 审计 180 天保留、脱敏 CSV / JSONL 导出 | 可用 | [管理中心使用指南](https://github.com/houdun-binge/BinTierControl/wiki/管理台使用指南) |
| SQLite 在线备份与停机恢复 | 可用 | [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维) |
| 真实 Tauri + Wintun + 公网 2.7.1 节点单客户端接入 | 已验收 | [开发与测试](https://github.com/houdun-binge/BinTierControl/wiki/开发与测试) |
| Android 真机 + 桌面端真实房间互通、双节点动态切换与成员计数刷新 | 已验收；切换存在约 2 秒级恢复窗口 | [Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南) |
| 两台受控主机的跨机 TUN 吞吐 | 未验证 | [开发与测试](https://github.com/houdun-binge/BinTierControl/wiki/开发与测试) |

## 界面预览

以下截图来自 `b1.0.0` 源码的演示数据，不包含真实服务器地址、网络密钥、设备标识或令牌。

| 桌面客户端 | 管理中心 |
| --- | --- |
| ![客户端登录](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/client-login.png) | ![管理中心总览](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-overview.png) |
| **登录门禁**：未登录不挂载主界面 | **总览**：在线设备、房间、在线成员与账号指标 |
| ![客户端网络概览](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/client-home.png) | ![全局组网模式](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-global.png) |
| **网络概览**：登录不自动组网，连接需显式进房 | **全局模式**：`P2P 优先` 或 `强制中继` |
| ![客户端房间页](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/client-room.png) | ![EasyTier 服务器节点](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-nodes.png) |
| **房间与服务器组**：选择中心可用组创建 / 加入房间 | **节点**：登记并验证 EasyTier 2.7.1 服务器节点 |
| ![客户端房间成员](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/client-room-members.png) | ![服务器组](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/admin-server-groups.png) |
| **成员详情**：在线状态、版本、备注与固定虚拟 IP | **服务器组**：多个节点组成可动态绑定的逻辑集合 |

### Android 客户端

以下为 `android/design-preview` 的 Android 界面预览（演示数据，不代表真机实拍），不包含真实服务器地址、网络密钥、设备标识或令牌。正式 APK 在未登录时只显示登录门禁，不挂载主界面底部导航。

| 登录与个人资料 | 房间与组网 |
| --- | --- |
| ![Android 登录预览](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-login.png) | ![Android 网络概览](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-home.png) |
| **登录门禁**：中心统一账号；仅保存 Keystore 加密令牌，不保存密码 | **概览**：登录不自动组网，进入已加入房间后才请求系统 VPN 授权 |
| ![Android 房间列表](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-rooms.png) | ![Android 房间详情](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-room-detail.png) |
| **房间**：选择中心服务器组创建或加入，管理邀请码、审批与只读共享 | **房间详情**：系统、版本、最后在线、备注与固定虚拟 IP；当前设备受保护 |
| ![Android 联系人与共享](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-contacts.png) | ![Android 个人资料（深色）](https://raw.githubusercontent.com/houdun-binge/BinTierControl/master/wiki/images/android-profile-dark.png) |
| **联系人**：好友关系与按房间授权共享；不提供聊天或文件传输 | **个人资料**：等级有效期、房间余量、服务器组范围与浅深色主题 |

更多截图与页面说明见 [管理中心使用指南](https://github.com/houdun-binge/BinTierControl/wiki/管理台使用指南)、[客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/客户端使用指南) 与 [Android 客户端使用指南](https://github.com/houdun-binge/BinTierControl/wiki/Android客户端使用指南)。

## 版本说明

- 产品对外版本统一为 **`b1.0.0`**；Cargo、Tauri 与 npm 元数据使用合法 SemVer `1.0.0`；
- 桌面端、Android 客户端与服务器节点固定使用 **EasyTier 2.7.1**，其他版本一律拒绝；
- 所有房间统一使用 EasyTier 2.7.1 **标准加密模式**（`secure_mode=false`），不强制 Noise 独立握手；
- 更新源默认留空，未配置真实发布源与签名策略时不会访问旧发布渠道。

## 获取项目

- GitHub 仓库：<https://github.com/houdun-binge/BinTierControl>
- 主仓库 README：[README.md](https://github.com/houdun-binge/BinTierControl/blob/master/README.md)
- 运维脚本：[scripts/README.md](https://github.com/houdun-binge/BinTierControl/blob/master/scripts/README.md)
- 客户端安全与隐私：[client/SECURITY.md](https://github.com/houdun-binge/BinTierControl/blob/master/client/SECURITY.md) · [client/PRIVACY.md](https://github.com/houdun-binge/BinTierControl/blob/master/client/PRIVACY.md)
- Android 客户端说明：[android/README.md](https://github.com/houdun-binge/BinTierControl/blob/master/android/README.md) · [第三方组件声明](https://github.com/houdun-binge/BinTierControl/blob/master/android/THIRD-PARTY-NOTICES.md)

## 最小使用路径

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

完整步骤见 [快速开始](https://github.com/houdun-binge/BinTierControl/wiki/快速开始)；上线前请完成 [部署与运维](https://github.com/houdun-binge/BinTierControl/wiki/部署与运维) 与 [安全与隐私](https://github.com/houdun-binge/BinTierControl/wiki/安全与隐私) 中的检查清单。
