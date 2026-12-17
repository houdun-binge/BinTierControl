#!/usr/bin/env bash
# bintier-desktop 免管理员 MSVC 构建（本机无 VS/MSVC 时的完整替代链）
#
# 链路（2026-12-08 实测打通）：
#   rustc(msvc 工具链) ──> rust-lld 以 lld-link 模式（D:/tools/msvc-shim/link.exe）
#   库来源：cargo-xwin 下载并 splat 的官方 MSVC CRT + Windows SDK .lib
#   C 编译（vswhom-sys）：cl.exe/lib.exe/rc.exe shim -> WinLibs g++/ar/windres
#   （mingw GCC 的 COFF 目标文件可直接被 lld-link 链接）
#
# 前置（一次性，全部免管理员）：
#   1. WinLibs 便携版解压到 D:/tools/mingw64（gcc/g++/ar/windres）
#   2. cargo-xwin 至少触发一次下载（库已落在
#      C:/Users/32422/AppData/Local/cargo-xwin/xwin/{crt,sdk}/lib/x86_64），
#      头文件 splat 的 symlink 失败属预期，可忽略——纯 Rust 构建不需要头文件
#   3. D:/tools/msvc-shim 下有 link.exe(rust-lld 副本) + cl/lib/rc.exe(shim)
#      shim 源码在 D:/tools/msvc-shim/shim.rs，用 rustc 重编：
#        rustc shim.rs -o cl.exe && cp cl.exe lib.exe && cp cl.exe rc.exe
#   4. rustup 里有 stable-x86_64-pc-windows-msvc 工具链
#
# 为什么需要这条链：rustc 1.100/1.102 的 windows-gnu 目标（自带 rust-lld）
# 在链接 tauri 2.13 这类超大 build script 时会生成「跳进 .rdata 的间接调用」
# 的坏二进制（STATUS_ACCESS_VIOLATION, op=8, pre-main），真 GNU ld 2.47 同样
# 复现，属 rustc 生成物缺陷，非链接器问题——换 msvc 目标即绕开。

set -e

export RC=D:/tools/msvc-shim/rc.exe
export PATH="/d/tools/msvc-shim:/d/tools/mingw64/bin:$PATH"

XWIN=C:/Users/32422/AppData/Local/cargo-xwin/xwin
# 本机 mingw 版本会变（15.x / 16.x），自动探测 libgcc 目录。
GCC_LIB=$(ls -d /d/tools/mingw64/lib/gcc/x86_64-w64-mingw32/*/ 2>/dev/null | head -1 | sed 's|^/d/|D:/|')

RUSTFLAGS="\
-C linker=D:/tools/msvc-shim/link.exe \
-C link-arg=/libpath:$XWIN/crt/lib/x86_64 \
-C link-arg=/libpath:$XWIN/sdk/lib/ucrt/x86_64 \
-C link-arg=/libpath:$XWIN/sdk/lib/um/x86_64 \
-C link-arg=${GCC_LIB}libgcc_eh.a \
-C link-arg=D:/tools/mingw64/lib/libstdc++.dll.a \
"

cd "$(dirname "$0")"
exec env RUSTFLAGS="$RUSTFLAGS" cargo +stable-x86_64-pc-windows-msvc "$@"
