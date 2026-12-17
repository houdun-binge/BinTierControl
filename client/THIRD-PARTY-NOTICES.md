# 第三方组件与许可声明（THIRD-PARTY NOTICES）

BinTierControl 自身代码以 [Apache-2.0](./LICENSE) 许可发布。本软件分发包中捆绑了以下第三方组件，它们各自的许可条款适用于其自身，详细条款请访问对应上游链接获取。

## 捆绑的二进制组件

| 组件 | 来源 | 许可证 | 用途 |
|---|---|---|---|
| `easytier-core.exe` / `easytier-cli.exe`（包内 `kernel/` 目录） | [EasyTier](https://github.com/EasyTier/EasyTier) 官方 Releases | **LGPL-3.0** | 组网内核，独立进程运行 |
| `WinDivert64.sys` | [WinDivert](https://reqrypt.org/windivert.html) | LGPL-3.0 或 GPL-3.0（双许可） | 流量观测/内核级抓包驱动 |
| `wintun.dll` | [Wintun](https://www.wintun.net/)（WireGuard 项目） | 官方免费再分发许可（专有二进制，允许随软件再分发，需保留本声明） | TUN 虚拟网卡驱动 |
| `Packet.dll` | 随 EasyTier 官方 Windows 压缩包一并分发 | 出处与许可条款以 EasyTier 官方 Release 为准 | 底层抓包支持 |

**LGPL 合规说明**：上述内核程序以**独立进程二进制聚合**方式随包分发——BinTierControl 未修改、未静态或动态链接其任何源码/库，二者通过进程间命令行/RPC 边界交互。该分发方式符合 LGPL-3.0 对"独立派生作品"的界定，BinTierControl 自身代码不受 LGPL 传染。内核源码可从 [EasyTier 官方仓库](https://github.com/EasyTier/EasyTier) 及其 Releases 页面获取。

**在线下载的内核**：通过「在线下载」功能获取的内核均来自 EasyTier 官方 GitHub Releases，同样适用 LGPL-3.0。

## 前端依赖

| 组件 | 许可证 |
|---|---|
| React / React DOM | MIT |
| Vite | MIT |
| TypeScript | Apache-2.0 |
| @xyflow/react | MIT |
| @tauri-apps/api | MIT 或 Apache-2.0 |

## Rust 依赖

主要依赖（serde、serde_json、toml、thiserror、uuid、sha2、hex、clap、tauri 等）均以 **MIT 或 Apache-2.0** 双许可发布。完整清单可由 `cargo license` 生成，或查阅 `Cargo.lock` 中各条目对应的上游仓库。

## 字体资源

| 资源 | 来源 | 许可证 | 用途 |
|---|---|---|---|
| `ui/src/assets/noto-serif-sc-ui-subset.woff2` | [Noto Serif SC](https://github.com/google/fonts/tree/main/ofl/notoserifsc) 的界面文案子集 | **SIL Open Font License 1.1** | 中文标题、页面大标题与登录封面衬线字体 |

许可证全文随资源保存在 `ui/src/assets/OFL-NotoSerifSC.txt`。该子集只包含当前界面源码使用到的字符、ASCII 与常用标点；缺失字符会回退到系统宋体 / 衬线字体。

## 声明

BinTierControl 与 EasyTier、Wintun、WinDivert 各自的作者无关。各商标归其各自所有者。
