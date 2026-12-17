# Signal Deck · 客户端界面改造

本文件记录桌面客户端当前的 Signal Deck P0 基础层与后续迁移边界。完整的信息架构和 P0–P5 路线以控制面仓库的 `docs/UI颠覆性改造方案.md` 为准。

## 当前已实现：P0 基础层

- **语义视觉系统**：`ui/src/styles/tokens.css` 定义纸 / 表面 / 墨色 / 状态色、字体、圆角、动效和布局尺寸；旧视图变量统一映射到新 tokens，避免在迁移过程中出现两套配色。
- **中文标题字体**：打包 `ui/src/assets/noto-serif-sc-ui-subset.woff2`（Noto Serif SC，OFL 1.1），页面标题、封面和大数字不再在 Windows 上回落为中文无衬线。许可证见 `ui/src/assets/OFL-NotoSerifSC.txt`。
- **CSS 分层**：`ui/src/styles/index.css` 按 `legacy → tokens → base → primitives → components → views` 声明 cascade layers。尚未迁移的旧样式留在低优先级 `legacy` 层，新组件不依赖它，也不会被其覆盖。
- **新外壳**：左侧 76px 图标轨道只显示线性图标，悬停 / 聚焦显示中文提示；`aria-current="page"` 标示当前页；窄窗口改为底部导航。
- **常驻顶栏**：显示当前视图、连接状态胶囊、通知入口、主题切换和账号。连接状态胶囊复用现有 `center_connect` / `center_disconnect`，不新增 IPC 或网络入口。
- **Welcome Cover**：未登录时只渲染全屏封面，主壳不会挂载。登录 / 注册不可关闭，注册提供确认密码与强度提示；表单有初始焦点、焦点循环和清楚的错误提示，Esc 不能绕过门禁。
- **可访问性与动效**：全局 2px 可见焦点环、键盘可操作控件、最小字号基线、`prefers-reduced-motion` 下关闭呼吸 / 过渡动画和骨架闪烁。

## 当前保留的旧结构

- 一级导航暂保留现有的组网、好友、我的设备、运行组件、设置五项；通知已提升为顶栏全局入口。Signal Deck 的「驾驶舱 / 房间 / 关系 / 系统」四区会在 P1–P3 随页面工作台一起切换，避免 P0 阶段出现两个重复入口。
- `CenterView`、好友、设备、运行组件、设置与通知页的业务内容和数据流保持原样，所有隐私、只读共享、待确认申请与登录门禁规则不变。
- `ui/src/styles.css` 仍是未迁移视图的兼容样式，位于最低优先级 `legacy` 层。P1–P3 每迁走一个视图就删除对应旧样式，P4 再统一管理台视觉语言，P5 完成截图、键盘 / 读屏与 AA 对比度验收。

## 文件边界

- 外壳与顶栏：`ui/src/App.tsx`
- 登录封面：`ui/src/components/LoginModal.tsx`
- 样式入口与 tokens：`ui/src/styles/index.css`、`ui/src/styles/tokens.css`
- 基础与基础控件：`ui/src/styles/base.css`、`ui/src/styles/primitives.css`
- 外壳与封面：`ui/src/styles/shell.css`、`ui/src/styles/welcome.css`
- 组网状态回传：`ui/src/views/CenterView.tsx`

## 本地验证

```powershell
cd D:\WorkCode\BinTierControl\.runtime\client-work\BinTier\ui
npm run build
```

浏览器 mock（`demo / demo123456`）用于核对：

1. 未登录时 `.shell` 不存在，Esc 不关闭，Tab / Shift+Tab 在封面内循环。
2. 顶栏连接胶囊能调用现有连接 / 断开命令，通知入口能回到通知页。
3. 跟随系统、浅色、深色三种主题即时切换，标题使用打包衬线字体。
4. 约 700px 宽度时轨道变为底部导航，内容不被遮挡。
