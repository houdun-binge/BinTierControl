# Calm Precision「沉静精密」· 客户端与管理台 UI 改造

> 状态：桌面客户端与管理台均已由 Google Workspace / Material 3 取代（2026-12-16）。
> 现行文档：客户端见 `docs/Google-Material-UI改造方案.md`，管理台见 `docs/Google-Material-管理台改造方案.md`。
> 历史范围：`.runtime/client-work/BinTier/ui` 的 Calm Precision 视觉；`docs/Hearth-UI改造方案.md`、`docs/Hearth-管理台改造方案.md` 与 `docs/UI颠覆性改造方案.md` 仅保留为更早的历史视觉方案。

## 1. 设计目标

在保留 Hearth 阶段已经成型的页面结构与排版方向的基础上，彻底重做视觉语言与文案：

- **视觉**：去除绿色调，改用雾白 / 石墨蓝 / 暖铜的克制配色；浅色与深色主题共用同一套语义变量。
- **字体**：中文标题继续使用 Noto Serif SC 子集，正文使用无衬线字体，数字与状态使用清晰对齐的等宽/表格数字。
- **图标**：统一几何线性图标与三节点品牌标识，不使用表情符号或手绘生活化插画。
- **文案**：去掉情调化、生活化、格言式表达，改为专业、严谨、可核对的描述；所有状态文案以真实数据为准。
- **结构**：保留顶部品牌、居中胶囊导航、右侧状态/通知/主题/账户，以及概览、房间、联系人、设备、设置的一级信息架构。

## 2. 视觉体系

- `ui/src/styles/calm.css` 作为最终覆盖层，在 `styles/index.css` 的 CSS 分层中最后导入；旧 `hearth.css` 仅作为底层结构样式，最终颜色、字体、间距、圆角与阴影均由 Calm Precision 覆盖。
- 语义色板覆盖背景、面板、次级面板、主文本、次级文本、分隔线、品牌蓝、暖铜强调与危险色；正常界面元素不再出现绿色主导色。
- 图表与历史曲线 fallback 色改为蓝 / 暖铜，不再使用高饱和绿色。
- 深色主题同步覆盖登录门禁、顶栏、导航、卡片、表单、弹窗、诊断、通知、运行组件与空态。
- `BrandMark` 改为深蓝底三节点网络图形；`BrandGlyph` 用于登录页、首页轨道场景与房间海报；内部图标组件名保留 `HearthIcon` 以避免无意义的重命名，但图标本身已替换为 Calm Precision 几何造型。

## 3. 信息架构与专业文案

一级导航保持五项，但文案调整为更准确的术语：

| 原 Hearth 文案 | Calm Precision 文案 | 说明 |
|---|---|---|
| 此刻 | 概览 | 展示连接状态、设备、房间、联系人与待确认申请的汇总 |
| 房间 | 房间 | 当前房间海报、概览、创建/加入、切换器与房间管理 |
| 朋友 | 联系人 | 联系人关系、联系人申请、共享与权限 |
| 设备 | 设备 | 已登记设备、在线状态、重命名/移除/封禁 |
| 设置 | 设置 | 客户端行为、运行组件、诊断、账号安全与隐私说明 |

同步调整：

- 品牌副文案改为「安全组网控制台」，账户入口副文案改为「账户中心」。
- 连接状态改为「组网运行中 / 组网未连接」。
- 首页标题改为「设备与房间，统一管理，状态清晰。」，摘要根据真实设备数、在线数、房间数、待确认申请数与连接状态生成。
- 房间页标题根据真实连接状态生成：「组网运行中，配置已同步。」或「组网未连接，配置仍可管理。」。
- 「一键诊断」改为「运行连接诊断」；「暂时断开」改为「断开组网」；「服务快捷入口」改为「服务入口」并说明仅保存虚拟网络内主机名或 IPv4 参数，不修改内核、不代理流量。
- 通知中心统一使用联系人、房间、共享、同步等专业分类与标题。
- 账号安全中的「登录设备」改为「中心会话」，「下线其他设备」改为「终止其他会话」，并明确说明终止会话会结束中心登录与 SSE、请求 EasyTier 配置服务断开当前活动配置会话，并在重新登录前阻止设备自动重连。
- 登录门禁、关闭窗口确认、故障卡片、诊断弹窗、运行组件页与服务入口卡片均完成去生活化文案调整；登录门禁焦点循环与不可绕过行为保持不变。

## 4. 响应式与布局修正

- 断点覆盖 `1120px`、`900px`、`680px`、`480px`；`1440px` 下设备操作按钮重新排布，避免操作区拥挤。
- `375px` 视口顶栏自动分为两行；登录页允许纵向滚动；房间海报、表单、统计、弹窗与服务入口卡片在窄屏下完整收折。
- 修复旧样式导致 `.hearth-poster-art { left: 0 }` 的插画左偏问题，房间海报插画在桌面与 900px 宽度下保持靠右对齐。
- 切换页面时自动将 `.hearth-viewport` 滚回顶部。
- 浏览器 mock 复核 `375px`、`640px`、`900px`、`1280px`：各主要页面 `scrollWidth - innerWidth = 0`，无横向溢出。

## 5. 修改范围

客户端 UI 主要文件：

- `ui/src/styles/calm.css`（新增完整视觉覆盖层）
- `ui/src/styles/index.css`（导入 `calm.css`）
- `ui/src/App.tsx`（导航文案、外壳、状态、关闭确认与页面切换滚动）
- `ui/src/components/HearthIcon.tsx`（几何图标、`BrandGlyph`、深蓝 `BrandMark`）
- `ui/src/views/HomeView.tsx`（专业标题、真实摘要、轨道场景、待确认区文案）
- `ui/src/views/CenterView.tsx`（房间海报 SVG、动态标题、创建/接入与房间文案）
- `ui/src/views/FriendsView.tsx`、`DevicesView.tsx`、`SettingsView.tsx`、`NotificationsView.tsx`、`KernelCenterView.tsx`
- `ui/src/components/LoginModal.tsx`、`DiagnosticsModal.tsx`、`FaultHumanCard.tsx`、`AccountSecurity.tsx`、`NetworkHistory.tsx`、`ServiceShortcuts.tsx`
- `ui/src/mock.ts`（演示通知文案专业化）

未修改任何 Rust 业务、IPC、REST、SSE、权限或隐私逻辑。

## 5.1 管理台同步迁移

`web/control-web` 已同步采用 Calm Precision：品牌统一为 `BinTierControl`，登录页、总览、节点、服务器组、房间、用户与审计页面统一使用雾白 / 石墨蓝 / 暖铜语义色和专业文案；旧的绿色登录标识与情调化空状态已移除，数字输入框和密码输入框共用一致控件样式。详细页面口径、安全说明与浏览器回归见 `docs/Calm-Precision-管理台改造方案.md`。

## 6. 保留的产品红线与业务边界

- 只使用中心下发的服务器与配置；界面、通知、错误与诊断不显示服务器地址、网络密钥、peer URL、`machine_id`、令牌或 cookie。
- 不提供手动服务器/对等入口、公网节点扫描、内置聊天或文件传输。
- 只读共享不显示虚拟 IP、实时流量与连接详情；待确认申请不显示成员/地址且不计成员数。
- 当前设备不可移除或封禁；登录门禁不可绕过；邀请码明文只在创建响应出现一次；房间所有权不可转让，仅明确提示。
- EasyTier 服务器节点只能通过服务器组使用，房间动态绑定服务器组并跟随组内全部可用节点；客户端不显示节点名称或接入端点。
- SSE 订阅与 15s/60s 轮询降级保持不变；会话终止会同时请求 EasyTier 配置服务断开当前活动配置会话，并持久化临时设备阻断，阻止其在重新登录前通过官方配置服务自动重连。

## 7. 验证

已执行：

- 客户端 UI：`cd .runtime/client-work/BinTier/ui && npm run build` 通过（`tsc --noEmit && vite build`）。
- 客户端 Rust：`cd .runtime/client-work/BinTier && BINTIER_CENTER_SERVER="http://127.0.0.1:18080" cargo test --workspace` 全绿。
- 历史基线：客户端 Playwright 当时 14 项通过；当前桌面客户端已迁移至 Google Workspace / Material 3，最新 23 项回归见 `docs/Google-Material-UI改造方案.md`。
- 控制面：`cd server/control-api && CARGO_TARGET_DIR=target-e2e PATH=/d/tools/mingw64/bin:$PATH cargo test` 为 109 passed，包含成员详情与固定 IP 校验/冲突/清空恢复/移出与退出回收/备注隐私/审计脱敏、强制下线阻断闭环、受管入口切换、空 `Manual` 回归、跨实例服务器组拓扑与刷新租约锁及失效租约写入前复核、跨连接池共享限流窗口、共享 SSE 跨实例事件与每用户 8 条连接名额、共享 SQLite 并发写。
- 受管中继网关：`cd server/relay-gateway && CARGO_TARGET_DIR=target-e2e PATH=/d/tools/mingw64/bin:$PATH cargo test` 为 36 passed，包含速率桶、单活领导租约与主备接管、同房间跨连接与跨节点路由共享速率、多实例共享 SQLite 账本并发、周期额度账本、真实 TCP 转发、跨房间端口隔离、入口与端口租约原子提交/回滚、已删除官方房间停止监听、撤销竞态、路由失败断流、活动重置的空闲超时、连接与首包上限、策略缓存和指标脱敏。
- 管理台：`cd web/control-web && npm run build` 通过；当时 Playwright `npm run test:e2e` 为 13 passed，覆盖登录门禁、品牌与专业文案、无绿色残留、敏感字段注入不渲染、审计页成员固定 IP/备注中文摘要、强制下线提示、受管额度能力门禁、成员详情/固定 IP 冲突与清空、375px 成员编辑面板不溢出与多种视口无横向溢出。
- 真实链路：已用真实 `easytier-web` 与真实 `easytier-core --no-tun` 验证强制下线后配置会话不再自动重连、重新登录后恢复，以及禁用后拒绝重连、重新启用后恢复；`e2e-member-fixed-ip.mjs` 用真实控制面与三台真实内核验证成员详情、设备/共享固定虚拟 IP 写入 managed config、冲突 409、清空恢复自动、移出/退出回收、非房主隐私与审计脱敏（15 个阶段）。

未验证项：

- Playwright 回归使用浏览器 mock，不等同于真实中心与真实 Tauri 桌面壳的逐页验收。历史构建的真实 Tauri 手工验收已覆盖登录门禁、进入房间页时启动真实内核、服务器组节点数 SSE 约 2 秒刷新与强制下线回登录门禁；经 404 代理验证 SSE 不可用时无界面报错、约 6 秒轮询刷新服务器组节点数。最新“登录后不组网、显式进入房间才连接”和退出链路已通过单测与浏览器回归，但尚未用最新构建做真实 Tauri 手工验收；建房、邀请码、限时等级、成员详情与固定虚拟 IP 的真实 Tauri 逐步验收步骤见 `docs/真实Tauri全链路验收清单.md`，目前仍为待人工验收项。
- 真实 TUN 数据面吞吐、真实多节点 EasyTier 吞吐、恶意客户端通过普通 P2P 绕过透明网关、跨主机主备切换尚未验证；受管中继功能验收使用 `--no-tun` 且门禁默认关闭，不等同于不可绕过的最终承诺。当前强制下线验收覆盖 EasyTier 官方配置服务会话与重连阻断。
