#!/usr/bin/env bash
# control-api 构建脚本。复用 BinTierControl 的免管理员 MSVC 链（本机无 VS/MSVC）。
#
# 依赖（一次性，均在 D 盘）：
#   D:/tools/msvc-shim     link.exe(rust-lld) + cl/lib/rc.exe shim
#   D:/tools/mingw64       WinLibs gcc/g++/ar/windres
#   C:/Users/32422/AppData/Local/cargo-xwin/xwin  cargo-xwin 下载的 MSVC CRT/SDK

set -e

export RC=D:/tools/msvc-shim/rc.exe
export PATH="/d/tools/msvc-shim:/d/tools/mingw64/bin:$PATH"

XWIN=C:/Users/32422/AppData/Local/cargo-xwin/xwin
GCC_LIB=$(ls -d /d/tools/mingw64/lib/gcc/x86_64-w64-mingw32/*/ 2>/dev/null | head -1 | sed 's|^/d/|D:/|')

RUSTFLAGS="\
-C linker=D:/tools/msvc-shim/link.exe \
-C link-arg=/libpath:$XWIN/crt/lib/x86_64 \
-C link-arg=/libpath:$XWIN/sdk/lib/ucrt/x86_64 \
-C link-arg=/libpath:$XWIN/sdk/lib/um/x86_64 \
-C link-arg=${GCC_LIB}libgcc.a \
-C link-arg=${GCC_LIB}libgcc_eh.a \
-C link-arg=D:/tools/mingw64/x86_64-w64-mingw32/lib/libmingwex.a \
-C link-arg=D:/tools/mingw64/lib/libstdc++.dll.a \
-C link-arg=D:/WorkCode/BinTierControl/scripts/shims/chkstk.o \
"

cd "$(dirname "$0")/../server/control-api"
exec env RUSTFLAGS="$RUSTFLAGS" cargo +stable-x86_64-pc-windows-msvc "$@"