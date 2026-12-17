# 支持与报障

## 报障前先准备

1. 应用版本（设置页「应用版本」）
2. Windows 版本（`winver`）
3. 设置页 →「导出诊断包」，得到 zip
4. 设置页 →「打开应用日志」，取最新 `app-*.log`

## 去哪里报

- GitHub Issues：<https://github.com/houdun-binge/bintier/issues>
- Gitee Issues：<https://gitee.com/Ru_Liu/bintier/issues>

## 不要贴什么

- 网络密钥、含密钥的 `bin://` 链接
- 公网 IP、成员真实姓名（诊断包里可能有备注，发之前先打开检查）

## 常见问题

- TUN 启动失败 `E5001`：用「以管理员重启」
- 拓扑为空：先确认实例在运行、对端可达
- 安装/运行被 SmartScreen 拦：当前版本未做代码签名，属已知限制
