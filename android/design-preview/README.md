# BinTierControl Android UI 预览

这是 Android 客户端的交互式视觉预览，用于先确认界面结构与视觉语言，不连接真实中心，也不启动真实 VPN。

## 启动

```powershell
cd D:\WorkCode\BinTierControl
node android\design-preview\serve.mjs 5193
```

打开 <http://127.0.0.1:5193/?tab=me>。

## 预览方式

- 应用内只使用底部五栏：`概览 / 房间 / 联系人 / 设备 / 我`，没有侧边栏或抽屉。
- 「我」页面合并了未登录的登录表单与已登录的个人资料，同一位置随登录状态切换。
- 点击右上角头像进入「我」，点击通知铃铛进入通知中心。
- 点击房间卡片进入房间详情，可在详情内体验 VPN 授权弹层、进入房间、创建邀请码与成员管理。
- 页面顶部的外部控制条可切换「已登录 · 资料 / 未登录 · 登录」与浅深色，仅用于预览，不属于应用界面。

支持的查询参数：`?tab=home|rooms|contacts|devices|me&auth=in|out&theme=light|dark`。
