#!/bin/sh
set -eu
umask 027
base=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
[ "$(id -u)" = 0 ] || { echo '请使用 sudo 运行安装脚本' >&2; exit 1; }
[ -x "$base/netgoctl" ] || { echo '请从 Rust 服务端构建包运行安装脚本' >&2; exit 1; }
"$base/netgoctl" install --source "$base" "$@"
echo '安装完成。运行 ng 初始化站点、创建管理员并启动服务。'
