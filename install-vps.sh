#!/bin/sh
set -eu
umask 027
base=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
[ "$(id -u)" = 0 ] || { echo '请使用 sudo 运行安装脚本' >&2; exit 1; }
[ -x "$base/netgoctl" ] || { echo '请从 Rust VPS 构建包运行安装脚本' >&2; exit 1; }
"$base/netgoctl" install --source "$base" --vps "$@"
echo '安装完成。运行 ngv 导入 LAN 生成的配对包并启动服务。'
