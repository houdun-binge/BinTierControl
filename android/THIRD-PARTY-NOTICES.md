# Android 第三方组件与许可声明

BinTierControl Android 客户端自身代码采用项目根目录的 [Apache-2.0](../LICENSE) 许可。APK 内捆绑的原生组件适用以下独立条款。

## EasyTier 2.7.1 原生库

| 项目 | 内容 |
| --- | --- |
| 文件 | `app/src/main/jniLibs/arm64-v8a/libeasytier_android_jni.so` |
| 上游项目 | [EasyTier](https://github.com/EasyTier/EasyTier) |
| 固定版本 | `2.7.1`（上游标签 `v2.7.1`，提交前缀 `0d9c52b`） |
| 许可证 | [GNU LGPL-3.0](https://www.gnu.org/licenses/lgpl-3.0.html) |
| 当前二进制 SHA-256 | `F3AEC6E64036B28103AEF4FD362F674C7B8B336EFB4453D769024BBF9C9DD412` |
| 用途 | EasyTier 配置服务客户端、组网实例与 Android 共享 TUN 数据面 |

该原生库包含 BinTierControl 对 EasyTier 的 Android 适配：新增 `easytier-android-jni` 绑定，并基于上游 2.7.1 的移动 TUN 能力接入 Android 共享文件描述符与多房间实例。Android 构建在 `easytier-android-jni/build.rs` 中固定使用 16 KB ELF 段对齐（`-Wl,-z,max-page-size=16384` 与 `-Wl,-z,common-page-size=16384`），最终原生库的 ELF `LOAD` 段均为 `0x4000` 对齐。

对应修改源码与构建工作区位于开发目录 `.runtime/easytier-android-workspace`；该目录不进入普通 Git 提交。对外分发 APK 或原生库时，必须同时提供该修改版对应源码或有效的书面源码获取方式，并随附 LGPL-3.0 许可证全文。上游未修改源码可从上游 `v2.7.1` 标签获取。

## 其他依赖

Jetpack Compose、AndroidX、Kotlin 与 `kotlinx.serialization` 等依赖按其各自许可证分发。EasyTier 与 BinTierControl 作者互不隶属，相关商标归各自权利人所有。
