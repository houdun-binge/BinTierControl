# BinTierControl 桌面客户端

基于 **EasyTier 2.7.1** 的中心化组网 Windows 客户端，产品版本 **`b1.0.0`**。客户端只使用中心下发或托管的配置与服务器组，不提供手动服务器、对等入口、节点扫描、聊天或文件传输。

> 完整项目说明、部署与管理台文档见仓库根目录 [README.md](../README.md) 和 [Wiki 首页](../wiki/首页.md)。

> **重要提示（编译客户端必读）**：编译 BinTierControl 客户端前必须通过环境变量 `BINTIER_CENTER_SERVER` 填写中心服务器地址。它是中心业务控制面 `control-api` 的 HTTP(S) API 入口（`http(s)://host[:port]`），例如生产环境 `https://center.example.com` 或直连 `http://<服务器IP>:18080`；不是 `udp://...:22020` 的 EasyTier 配置服务地址，也不是 EasyTier 服务器节点地址。地址不能带 `/api` 等路径、查询参数、片段或令牌；会在编译期写入二进制，运行时无法修改，更换中心地址必须重新编译。示例中的 `http://127.0.0.1:18080` 仅用于本机开发，实际构建请填写客户端所在机器能够访问到的真实中心服务器地址。

## 当前界面与能力

- 采用 Google Workspace / Material 3 视觉语言，支持浅色、深色与窄屏布局；
- 一级导航为「概览 / 房间 / 联系人 / 设备 / 设置」，顶栏提供全局搜索（`Ctrl/Cmd+K`）、连接状态、通知、主题与账户入口；
- 点击右上角账户进入独立「个人资料」页，展示注册时间、当前等级与有效期、房间余量、成员上限、速率/流量权益和可用服务器组；
- 登录支持“记住登录状态，下次自动登录”：只保存会话令牌到系统密钥存储，启动时必须经中心校验，不保存密码，也不会自动组网；
- 房间创建必须选择中心下发的可用服务器组；服务器节点只能通过服务器组使用；
- 登录、启动和打开设置都不会启动组网内核；只有显式进入已加入的可连接房间，或执行创建/加入/兑换等显式操作时才进入连接流程；
- 进入房间时通过受限提权助手按需请求 UAC 并启动 EasyTier 2.7.1 TUN 内核/Wintun，无需重启整个客户端；
- 支持邀请码一次性明文、审批与同步重试、成员系统/版本/最后在线/备注、固定虚拟 IP、联系人共享、通知中心、运行组件、诊断、服务快捷入口、历史与账号安全；
- 关闭窗口默认最小化到托盘；选择「退出应用」或托盘退出会停止内核并回收 Wintun。

安全与隐私边界：

- 客户端界面、通知、错误、诊断与剪贴板报告不显示服务器地址、网络密钥、peer URL、真实 `machine_id`、令牌或 cookie；
- 只读共享不显示虚拟 IP、实时流量与连接详情；
- 待确认申请不显示成员/地址且不计成员数；
- 当前设备不可移除或封禁；
- 登录门禁不可绕过；
- 邀请码明文只在创建响应出现一次；
- 房间所有权不可转让。

## 目录结构

```text
crates/
  bin-config/         配置模型与路径解析
  bin-kernel/         EasyTier 2.7.1 导入、下载与完整性校验
  bin-rpc/            EasyTier RPC 客户端
  bin-platform/       提权、命名管道与 Windows 平台能力
  bin-process/        子进程托管与 Windows Job Object
  bin-state/          运行态模型、采样与故障码
  bin-instance/       中心 REST/SSE、会话恢复、内核生命周期
  bin-ipc/            IPC 命令、DTO、dispatch、通知与 SSE 后台线程
  bintier-app/        CLI 入口
  bintier-desktop/    Tauri 2 桌面壳（独立 MSVC workspace）
ui/                   React 18 + Vite 前端与 Playwright 回归
docs/                 客户端补充文档
```

`bintier-desktop` 单独作为 Cargo workspace，是因为 Tauri 官方只支持 MSVC 工具链；所有业务逻辑位于 `bin-ipc`，可在 GNU 工具链下由普通测试覆盖。

## 构建

### 1. 前端

```powershell
cd client/ui
npm ci
npm run build
```

Tauri 的 `frontendDist` 指向 `ui/dist`，因此必须先构建前端。

### 2. 客户端 Rust workspace

`BINTIER_CENTER_SERVER` 是编译期必填变量，必须填写客户端实际要连接的中心服务器地址（中心业务控制面 `control-api` 的 HTTP(S) API 入口，例如 `https://center.example.com` 或 `http://<服务器IP>:18080`）。下方示例 `http://127.0.0.1:18080` 仅用于本机开发：

```powershell
cd client
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"
cargo test --workspace
cargo build --release -p bintier-app
```

环境变量规则：

- 只接受 `http://` 或 `https://` + `host[:port]`；
- 不能包含 `/api` 等路径、查询参数、片段或令牌；
- 不能填写 `udp://...:22020` 配置服务地址或 EasyTier 服务器节点地址；
- 地址会写入二进制，运行时不可修改；更换中心地址必须重新编译；
- 未设置或格式非法时编译直接失败。

### 3. 桌面壳（Windows MSVC）

桌面壳编译同样依赖 `BINTIER_CENTER_SERVER`，请填写客户端可访问的真实中心服务器地址（示例仅用于本机开发）：

```powershell
cd client/crates/bintier-desktop
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"
cargo +stable-x86_64-pc-windows-msvc build --release --features updater
```

产物位于 `crates/bintier-desktop/target/release/BinTierControl.exe`。

仓库内的 `crates/bintier-desktop/build-msvc.sh` 是作者本机免安装 MSVC 工具链的辅助脚本，依赖本机口袋工具目录；通用环境使用标准 MSVC Build Tools 与 WebView2 Runtime。

## 运行

```powershell
# Tauri 桌面端
client\crates\bintier-desktop\target\release\BinTierControl.exe

# CLI
client\target\release\bintier-cli.exe ipc commands
client\target\release\bintier-cli.exe ipc call system_info "{}"
```

数据目录默认为 `~/.bintier/`（沿用历史目录名，不随产品显示名改变）。其中保存本地内核日志、组网历史与连接事件；记住登录的会话令牌只写入系统密钥存储。

## 测试

```powershell
cd client/ui
npm run build
npm run test:e2e

cd client
# 本地开发示例；实际构建请替换为真实中心服务器地址
$env:BINTIER_CENTER_SERVER = "http://127.0.0.1:18080"
cargo test --workspace

cd client/crates/bintier-desktop
cargo +stable-x86_64-pc-windows-msvc test --features updater
cargo +stable-x86_64-pc-windows-msvc check --release --features updater
```

最近验证基线（2026-12-17）：

- 客户端 Rust workspace：390 passed、0 failed、1 ignored；
- 客户端 UI Playwright：30 passed；
- 桌面壳 MSVC `test`：13 passed；`check` 通过。

## 限制

- 仅支持 Windows 桌面运行（依赖 Wintun、提权与 Job Object）；
- 只支持中心化模式，不提供单机手动组网入口；
- 固定只接受 EasyTier 2.7.1；
- 应用更新源默认留空，启用自动更新前需配置真实更新源；
- 浏览器 mock 回归不等同真实 Tauri/Wintun 验收。

## 相关文档

- [项目 README](../README.md)
- [快速开始](../wiki/快速开始.md)
- [客户端使用指南](../wiki/客户端使用指南.md)
- [安全与隐私](../wiki/安全与隐私.md)
- [开发与测试](../wiki/开发与测试.md)
- [安全策略](SECURITY.md)
- [隐私说明](PRIVACY.md)
