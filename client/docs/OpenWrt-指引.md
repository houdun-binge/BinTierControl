# 在 OpenWrt 上接入 BinTierControl 网络

BinTierControl 是桌面管理器，不直接管理路由器。OpenWrt 侧只需要跑 EasyTier，
再让 BinTierControl 里的实例连上同一个网络名 + 密钥即可。

> 具体包名、配置文件和命令以 EasyTier 官方与 OpenWrt 软件源为准；
> 本页给的是最小可用的接入步骤，不锁定版本。

## 1. 路由器侧

1. 安装 EasyTier（官方 ipk 或软件源里的 `easytier`）。
2. 准备与 BinTierControl 实例相同的网络名和密钥。
3. 启动时至少指定：
   - 网络名与密钥
   - 一个对端（可以填 BinTierControl 所在电脑的地址，也可以填公共节点）
   - TUN 模式（路由器要转发/访问虚拟网段时）

典型进程参数形态：

```sh
easytier-core \
  --network-name <网络名> \
  --network-secret <密钥> \
  -p tcp://<对端地址>:11010 \
  --ipv4 <路由器在虚拟网内的地址>/24
```

OpenWrt 上如果使用 procd 服务，把上面的参数写进 `/etc/config/easytier`
（或对应 init 脚本），再 `service easytier restart`。

## 2. BinTierControl 侧

1. 在中心管理台把路由器所在的网络规划好；客户端登录中心并加入对应房间。
2. 客户端组网入口与网关由中心下发，没有手动填写服务器地址的入口。
3. 启动实例后，在拓扑里应能看到路由器节点；用虚拟 IP 互 ping 验证。

## 3. 常见问题

- **看不到节点**：先确认路由器能访问对端地址；UDP/TCP 11010 是否被防火墙放行。
- **能 ping 通但访问不了内网**：路由器需要开启转发，并给虚拟网段加 NAT/路由。
- **桌面端要访问路由器后面的设备**：在 BinTierControl 实例里把对应内网网段加到「代理网段」。
- **权限**：桌面端 TUN 模式需要管理员；路由器侧本来就以 root 运行。

## 4. 边界

BinTierControl 不会远程改路由器配置，也不做 OpenWrt 插件本体；
ACL 只作用于本机 Windows 防火墙，不是网络级策略。
