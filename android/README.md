# BinTierControl Android 客户端（P1–P4）

`android/` 是 BinTierControl 的独立 Android 客户端工程，使用 Kotlin + Jetpack Compose 构建，包名为 `dev.bintier.control`，版本为 `b1.0.0`。当前已完成 **P1 基础工程、P2 房间与邀请审批、P3 联系人与设备管理、P4 EasyTier 2.7.1 与 Android VPN/TUN 接入**。

> 登录、恢复会话、管理房间、联系人与设备不会自动启动组网。只有用户在已加入房间中显式进入并授予系统 VPN 权限后，才启动中心下发的配置服务客户端、建立 `VpnService` TUN 并绑定全部可连接房间。

## 当前已完成范围

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 中心账号登录与注册 | 已完成 | 对接 `POST /api/session`、`POST /api/register` |
| 启动会话门禁 | 已完成 | 启动先调用 `GET /api/client/profile` 校验；未通过前停留在恢复页或登录页 |
| 记住登录状态并自动登录 | 已完成 | 勾选后仅在 Android Keystore 加密保存会话令牌；不保存密码 |
| 个人资料与等级权益 | 已完成 | 展示注册时间、当前等级与有效期、房间上限与余量、速率/流量权益、可用服务器组 |
| 实时同步 | 已完成 | 订阅 `GET /api/client/events`；断线退避重连，404/405 或非 SSE 时切换为 20 秒轮询 |
| 成员计数与在线状态 | 已完成 | 房间概览合并官方成员与可连接共享（`pending`/`active`）；待确认申请、只读共享与已撤销共享不计成员数；收到 `rooms` 变更或在线会话变化后自动刷新 |
| 浅色/深色主题 | 已完成 | `跟随系统 / 浅色 / 深色`，统一语义色 token，不使用绿色主色调 |
| 五栏底部导航 | 已完成 | `概览 / 房间 / 联系人 / 设备 / 我`，无侧边栏、无抽屉 |
| 房间与邀请码 | 已完成 | 列表、创建、兑换邀请码、加入/退出、重命名、删除、轮换网络密钥、共享同步重试 |
| 邀请码与审批 | 已完成 | 创建邀请码（明文仅在创建响应展示一次）、吊销、使用记录；待确认共享申请同意/拒绝 |
| 房间成员详情与固定 IP | 已完成 | 系统、版本、最后在线、备注、固定虚拟 IP 编辑与移除；只读共享不显示成员详情 |
| 联系人 | 已完成 | 搜索、发送/接受/拒绝好友申请、移除联系人、按房间授权共享与撤销、只读/可加入权限切换 |
| 设备管理 | 已完成 | 设备列表、重命名、移除、封禁、解除封禁；当前设备不提供移除或封禁操作 |
| 状态与隐私脱敏 | 已完成 | 白名单 DTO；错误与展示文本过滤 URL、IPv4、UUID、长十六进制与敏感字段名 |
| EasyTier 2.7.1 / Android TUN | 已完成（真机主链路通过） | `arm64-v8a` 原生库（16 KB ELF 对齐）、配置服务客户端、共享 TUN、`VpnService`、前台服务与进入房间才组网 |

### 当前阶段边界

- 建房、加入与兑换邀请前会短暂启动配置服务客户端完成中心设备登记，随后立即停止，不创建 VPN/TUN；进入房间才进入完整组网流程。
- 组网前通过中心信息校验固定 EasyTier `2.7.1` 与标准加密模式（`secure_mode=false`），调用房间显示名同步接口；非 401/403 的同步失败不阻断组网，401/403 按会话失效处理。
- 手动断开后不会自动重连；网络切换或健康监控发现配置客户端、房间实例丢失时可重连；退出登录、清除本地会话、会话失效与系统撤销 VPN 会清理配置客户端、共享 TUN 与 VPN 接口。
- 服务器组节点增删或房间配置意图变化会更新不透明 `server_group.config_generation`；只有官方 managed config 发布完成后 `config_synced` 才为真。Android 检测到已发布的新代际后自动有序重建内核并恢复组网，未发布时等待，不提前重载；手动断开后不会因晚到配置自动恢复。真实双端验收（Android 真机 + Windows 桌面端）：节点集合 `[A,B] → [A] → [B] → [A,B]` 全程无需手动重连；官方发布约 0.9–3.5 秒，双端恢复存在约 2.1–2.5 秒中断窗口，双向 ping 正常、吞吐约 2.21–2.61 Mbps，属于有序自动恢复而非无损热切换。
- 房间概览的「中心成员」合并官方成员与 `connect` 共享（`pending`/`active`），在线人数按官方会话匹配；待确认申请、只读共享与已撤销共享不计成员数。中心 `rooms` 事件广播给房主与全部共享成员，官方会话集合变化时控制面约 8 秒内向相关房间补发刷新；真机实测真实邀请加入/退出后概览约 0.8 秒内自动 `2 → 3 → 2` 更新且与 API 一致。
- P4 主链路已在 Android 17 / API 37 真机（型号 `2509FPN0BC`）的隔离真实中心上通过：系统 VPN 授权后 `TunnelVpnService` 前台运行并完成中心设备在线登记，单个共享 `tun0` / MTU `1380` 同时绑定两个房间；登录、资料加载和加入房间不创建 VPN/TUN。验证了手动断开、网络变化重连、退出登录与管理员强制下线清理且不自动重连；退出后同一 Activity 重登不再授权的问题已由 `VpnConsentPolicy.kt` 修复，Android 13+ 在 VPN 授权前按序申请通知权限，拒绝通知权限不阻断组网。
- 系统设置页撤销 VPN 尚未完成真机复验，仅由单元测试覆盖；通知权限已在真机选择拒绝并验证不阻断建连，因此系统通知抽屉中的实际可见通知尚未验证。前台服务运行状态已通过系统服务信息确认。
- 房间邀请码、成员、共享与设备管理均已接入真实控制面接口；中心返回的 `GET /api/client/networks` 同时兼容顶层数组与 `{"rooms":[...]}` 包装体。
- 服务器地址、网络密钥、peer URL、真实 `machine_id`、令牌、cookie 不进入界面、错误、日志或通知；客户端不提供手动服务器、对等入口或公网节点扫描。

## 工程结构

```text
android/
├─ app/
│  └─ src/main/java/dev/bintier/control/
│     ├─ MainActivity.kt                 入口、主题切换、门禁到主壳切换
│     ├─ VpnConsentPolicy.kt             VPN 授权请求序号与重置策略
│     ├─ AppViewModel.kt                 登录/恢复/资料/房间/联系人/设备/SSE 状态机
│     ├─ BinTierControlApplication.kt    应用级依赖容器
│     ├─ data/
│     │  ├─ CenterContract.kt            中心网关与 SessionStore 契约
│     │  ├─ CenterApiClient.kt           REST 客户端（HttpURLConnection）
│     │  ├─ CenterEventStream.kt         SSE 订阅与退避重连
│     │  ├─ CenterRepository.kt          会话、房间、联系人、设备与令牌管理
│     │  ├─ Models.kt                    白名单 DTO 与响应解码
│     │  ├─ Redactor.kt                  错误与敏感文本过滤
│     │  └─ AndroidStores.kt             Keystore、设备身份与主题偏好
│     ├─ domain/
│     │  ├─ AuthValidation.kt            登录/注册输入校验
│     │  └─ CenterPolicy.kt              角色、只读共享、当前设备等策略判定
│     ├─ network/
│     │  ├─ TunnelNetworkController.kt   设备登记、建连、重连、监控与会话清理状态机
│     │  ├─ EasyTierBridge.kt            EasyTier JNI 契约、原生库装载与 TUN 绑定解析
│     │  ├─ TunnelVpnService.kt          前台 VpnService、VPN 接口与撤销回调
│     │  ├─ AndroidVpnGateway.kt         主线程服务启动与建立接口适配
│     │  ├─ ConfigServerEndpoint.kt      中心下发的配置服务入口校验
│     │  ├─ NetworkInfoParser.kt         房间实例就绪解析
│     │  └─ TunModels.kt                 VPN 地址/路由、网关与状态模型
│     └─ ui/
│        ├─ CenterFormat.kt              安全展示文案与时间/系统格式化
│        ├─ ProfileFormat.kt             等级、时间与额度格式化
│        ├─ theme/Theme.kt               浅深色语义 token
│        ├─ components/                  通用卡片、按钮、表单、弹窗与指标组件
│        └─ screens/                     登录、恢复、主壳、房间、房间详情、联系人、设备、个人资料
│  ├─ src/main/java/com/easytier/jni/EasyTierJNI.kt
│  └─ src/main/jniLibs/arm64-v8a/libeasytier_android_jni.so
└─ design-preview/                       P0 浏览器交互预览（不连接真实中心）
```

## 环境与离线构建

构建只依赖本机已有的 JDK、Android SDK、Gradle 与已缓存依赖，**不需要额外下载工具或依赖库**。以下为本机验证使用的工具版本：

| 工具 | 验证版本 |
| --- | --- |
| JDK | 21（源码目标 Java 17） |
| Android SDK | compileSdk / targetSdk 35，minSdk 26 |
| Gradle | 8.9 |
| Compose BOM | `2024.10.01` |
| Kotlin | `2.0.21` |
| Android Gradle Plugin | `8.7.3` |

PowerShell 示例（路径按本机实际安装位置替换）：

```powershell
$env:JAVA_HOME = "D:\dev\jdk21"
$env:ANDROID_HOME = "D:\dev\android-sdk"
$env:ANDROID_SDK_ROOT = "D:\dev\android-sdk"
$env:GRADLE_USER_HOME = "D:\dev\gradle-home"
$env:BINTIER_CENTER_SERVER = "https://center.example.com"

& "D:\dev\gradle-8.9\bin\gradle.bat" `
  -p "D:\WorkCode\BinTierControl\android" `
  :app:assembleDebug --offline --no-daemon --console=plain
```

构建产物：

```text
android/app/build/outputs/apk/debug/app-debug.apk
```

当前 APK 仅包含 `arm64-v8a` 原生库：

```text
android/app/src/main/jniLibs/arm64-v8a/libeasytier_android_jni.so
```

该库基于 EasyTier 2.7.1 并包含 Android 共享 TUN/JNI 适配，按 LGPL-3.0 分发；构建通过 `-Wl,-z,max-page-size=16384` 与 `-Wl,-z,common-page-size=16384` 固定 16 KB ELF 段对齐，二进制校验与对应源码/许可说明见 [Android 第三方组件声明](THIRD-PARTY-NOTICES.md)。

16 KB 页大小对齐检查（`zipalign` 路径按本机 Android SDK 实际安装位置替换）：

```powershell
& "D:\dev\android-sdk\build-tools\35.0.0\zipalign.exe" `
  -c -P 16 4 `
  "D:\WorkCode\BinTierControl\android\app\build\outputs\apk\debug\app-debug.apk"
```

> 仓库提供标准 `gradlew` / `gradlew.bat`。离线机器若没有已缓存的 Gradle 8.9 Wrapper 分发包，请直接使用本机已安装的 Gradle 8.9；Wrapper 首次运行可能尝试联网下载，不属于离线构建路径。

### 中心地址规则

`BINTIER_CENTER_SERVER` 是编译期必填项，只能填写中心业务控制面 `control-api` 的入口，格式为 `http(s)://host[:port]`：

- 只接受 `http://` 或 `https://`，不能包含路径、查询参数、`#` 片段或内嵌凭据；
- 不能填写 EasyTier 服务器节点地址或配置服务地址；
- 地址写入 `BuildConfig.CENTER_SERVER`，运行时不提供修改入口，界面中不显示；
- debug 构建允许明文 HTTP；release 构建关闭明文流量，生产环境必须使用 HTTPS；
- 本机真机调试可通过 `adb reverse tcp:18080 tcp:18080` 将设备的 `127.0.0.1:18080` 转到主机控制面，此时使用 `BINTIER_CENTER_SERVER=http://127.0.0.1:18080`。

## 接口契约

客户端只使用控制面白名单接口，未知字段由 `ignoreUnknownKeys` 忽略，不进入 UI：

| 模块 | 方法与路径 | 用途 |
| --- | --- | --- |
| 会话 | `POST /api/session`、`POST /api/register`、`DELETE /api/session` | 登录、注册、退出撤销会话 |
| 会话校验 | `GET /api/client/profile` | 启动恢复、个人资料与等级权益 |
| 中心组网信息 | `GET /api/client/center-info` | 校验 EasyTier 2.7.1、账号显示名与中心下发的配置服务入口 |
| 实时同步 | `GET /api/client/events` | SSE 失效提示；不支持时轮询降级 |
| 房间 | `GET/POST /api/client/networks`、`GET/PATCH/DELETE /api/client/networks/{id}` | 列表、创建、详情、重命名、删除 |
| 组网名称 | `POST /api/client/networks/sync-hostname` | 建连前同步账号显示名到已加入房间成员 |
| 房间成员 | `POST /api/client/networks/{id}/join`、`/leave`、`/rotate-secret`、`/shares/resync` | 加入、退出、轮换密钥、整屋共享重试 |
| 成员管理 | `GET/PATCH/DELETE /api/client/networks/{id}/members/{key}`、`/shares/{shareId}/approve`、`/reject` | 成员详情、备注/固定 IP、移除、审批 |
| 邀请码 | `POST /api/client/invites/redeem`、`GET/POST /api/client/networks/{id}/invites`、`DELETE .../{inviteId}`、`GET .../uses` | 兑换、创建、吊销、使用记录 |
| 联系人 | `GET/POST /api/client/friends`、`POST /api/client/friends/requests`、`POST /api/client/friends/requests/{id}/respond`、`DELETE /api/client/friends/{id}` | 好友列表、申请、回应、移除 |
| 房间共享 | `POST /api/client/networks/{id}/share`、`DELETE /api/client/networks/{id}/share/{friendId}` | 授权共享、调整权限、撤销共享 |
| 设备 | `GET /api/client/devices`、`PATCH /api/client/devices/{id}/alias`、`DELETE /api/client/devices/{id}`、`GET /api/client/devices/blocked`、`POST/DELETE /api/client/devices/blocked/{id}` | 设备列表、重命名、移除、封禁与解封 |

`CredentialsRequest`、`SessionPayload` 等 DTO 的 `toString()` 已脱敏；网络错误统一返回通用文案，不回显中心地址、响应体或令牌。

## 隐私与安全边界

- 界面、错误、日志与通知不显示服务器地址、网络密钥、peer URL、真实 `machine_id`、令牌或 cookie；
- 不提供手动服务器、对等入口、公网节点扫描、内置聊天或文件传输入口；
- `machine_id` 使用应用本地持久随机 UUID，不读取 Android ID；设备页不展示设备标识、连接地址或房间虚拟 IP；
- 只读共享房间与共享成员不显示虚拟 IP、系统、版本、最后在线、备注或实时流量；
- 待确认申请不展示申请人信息、不显示成员地址、不计入房间成员数；
- 当前设备受保护，不提供移除或封禁操作，并明确提示“当前设备受保护，不可移除或封禁”；
- 邀请码明文只在创建响应中显示一次，列表与使用记录不保留明文；
- 房间所有权不可转让，客户端管理入口仅对自己创建的房间开放；
- 勾选“记住登录状态并自动登录”时，会话令牌经 Android Keystore AES-GCM 加密后保存；未勾选时仅保存在当前进程内存，不保存密码；
- 启动恢复必须通过中心 `/api/client/profile` 校验；401/403 清除本地令牌，网络失败阻断进入主界面但保留令牌供重试；
- SSE 返回 401/403 时进入终止状态并清理本地会话，不继续重试；SSE 404/405 或非 `text/event-stream` 时切换为轮询；
- 登录、恢复主界面、创建或加入房间均不会建立 VPN/TUN；建房、加入、兑换邀请只短暂启动配置服务客户端登记设备并在完成后停止；
- 只有显式进入已加入房间且授予系统 VPN 权限后，才建立 TUN、等待房间实例就绪、创建系统 VPN 并绑定共享 TUN；
- 手动断开后禁止自动重连；退出登录、清理本地会话、会话失效或系统撤销 VPN 时停止配置服务客户端并释放共享 TUN/VPN；
- 原生库与 JNI 调用运行在 IO 线程；配置服务客户端和实例健康异常时可触发重建，但系统 VPN 权限拒绝时不会建立隧道。

## 测试、Lint 与构建

```powershell
$env:JAVA_HOME = "D:\dev\jdk21"
$env:ANDROID_HOME = "D:\dev\android-sdk"
$env:ANDROID_SDK_ROOT = "D:\dev\android-sdk"
$env:GRADLE_USER_HOME = "D:\dev\gradle-home"
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"

& "D:\dev\gradle-8.9\bin\gradle.bat" -p "D:\WorkCode\BinTierControl\android" `
  :app:testDebugUnitTest :app:assembleDebug :app:lintDebug `
  --offline --no-daemon --console=plain
```

当前基线（2026-12-18）：

| 检查 | 结果 |
| --- | --- |
| `:app:testDebugUnitTest` | **85 passed / 0 failed**（14 个测试类） |
| `:app:assembleDebug` | BUILD SUCCESSFUL |
| `:app:lintDebug` | BUILD SUCCESSFUL，0 error、5 warnings（4 条安全同步写的 `ApplySharedPref`、1 条 `ObsoleteSdkInt` 资源目录提示） |
| APK | `android/app/build/outputs/apk/debug/app-debug.apk`，50,857,806 字节，SHA-256 `5A384F0F591AC1871711C4274B24A3A8B24392B63C471C16743C0088ECCBADFF` |
| 原生库 | `libeasytier_android_jni.so`，16,580,640 字节，SHA-256 `F3AEC6E64036B28103AEF4FD362F674C7B8B336EFB4453D769024BBF9C9DD412`；四个 ELF `LOAD` 段对齐均为 `0x4000` |
| `zipalign -c -P 16 4` | 退出码 0；APK 内解出的原生库哈希与仓库内的原生库一致 |
| 真实中心真机历史走查 | P2/P3 已在 Android 17 / API 37 真机完成登录、冷启动自动登录与页面走查，无崩溃；P4 验收结论以本表后行为准 |
| P4 真实组网主链路验收 | 已在 Android 17 / API 37 真机通过登录/管理不建隧道、系统 VPN 授权、前台服务、配置服务在线、单个共享 TUN 绑定两个房间、手动断开不重连、网络变化重连、退出登录与管理员强制下线清理；系统设置页撤销 VPN、可见通知与长时间后台仍未真机验证 |
| 真实双端动态切换与成员计数验收（2026-12-18，真实中心） | 与真实 Windows 桌面端在同一真实房间完成 `[A,B] → [A] → [B] → [A,B]` 动态切换：官方配置约 0.9–3.5 秒发布，Android 更新约 0.9–3.5 秒，桌面重建约 3.4–6.8 秒，观测到约 2.1–2.5 秒中断窗口，双向 ping 正常、吞吐约 2.21–2.61 Mbps（非无损热切换）；真实邀请加入/退出后安卓概览约 0.8 秒内自动 `2 → 3 → 2` 刷新且与 API 一致，结果见 `.runtime/accept-20261218-dynamic/` |

单元测试覆盖：白名单 DTO 与 `rooms` 包装响应、401/403/409/429 分类与脱敏、网络错误不泄露地址、登录记住/不记住凭证、启动恢复校验、401 清理、网络失败保留但阻断、注册不保存密码、退出清理、SSE 解析/取消/降级、SSE 401 终止态、仓库失效令牌定向清理、登录/注册/房间/联系人/设备/共享/组网名称同步接口契约、设备登记与建连顺序、会话失效令牌清理、手动断开抑制重连、网络变化与监控重连、VPN 撤销清理、退出重登后的 VPN 授权请求重置、角色与隐私策略、输入校验、时间/系统/等级/速率/流量/服务器组格式化。

真机验证说明：该真机系统限制了 `adb shell input` 的原始输入事件注入；页面走查使用系统自带 `uiautomator` 的无障碍节点动作完成真实登录、滚动与页面切换，不绕过应用登录门禁、不修改系统安全设置。P4 验收使用隔离真实 `easytier-web` 与 `control-api`，真机完成系统 VPN 授权、建立 `VpnService`、配置服务在线登记、共享 TUN 多房间绑定、动态服务器组配置的自动重建与恢复及清理路径；2026-12-18 后续在真实中心与真实 Windows 桌面端上复验双端动态切换和成员人数实时刷新（见交接文档 C16）。MIUI 设置页自动化受限，系统设置页撤销 VPN 未完成真机复验，仅由 `TunnelNetworkControllerTest` 覆盖；进入房间时拒绝通知权限后仍可正常建立 VPN，未验证授予后的通知抽屉可见性。

## 尚未验证与后续阶段

- 未打开全部二级弹窗逐项做真机点击（创建房间、重命名、成员编辑、邀请码创建等弹窗）；其状态与请求路径由单元测试覆盖，后续可补 UI 自动化；
- 未完成真机系统大字号、横竖屏、多厂商设备与切后台/杀进程恢复的截图回归；
- 未实现发布签名与 release 构建流水线；
- 系统设置页撤销 VPN 尚未完成真机复验；其释放配置客户端、共享 TUN 与 VPN 的本地状态机路径由单元测试覆盖；
- 未在授予通知权限后验证系统通知抽屉中的可见通知；已验证拒绝通知权限不阻断 VPN 建连与前台服务运行；
- 真实 Windows 桌面端 + Android 真机已在同一真实房间验证双向数据面互通、服务器组双节点动态切换与恢复（`[A,B] → [A] → [B] → [A,B]`）以及成员人数实时刷新；但该切换存在约 2 秒级中断窗口，并非无损热切换，复杂 NAT/防火墙、不同运营商与跨大区时延、长时间压力与稳定性仍需专项验收；
- 未完成长时间后台存活、Doze/省电策略与厂商后台限制验收。

后续顺序：

1. **P4 补验**：补系统设置页撤销 VPN、授予通知权限后的可见通知、全部二级弹窗及长时间后台/Doze 的真机验收。
2. **真实互验**：在已完成的双端动态切换基础上，补充复杂网络环境、长时间压力与稳定性、无损切换能力评估。
3. **回归固化**：补充真机 Compose UI 自动化、系统大字号与横竖屏截图回归，以及 release 签名构建。

P0 浏览器预览仍可通过以下命令查看：

```powershell
node android\design-preview\serve.mjs 5193
```

打开 `http://127.0.0.1:5193/?tab=me`。
