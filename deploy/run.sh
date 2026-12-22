#!/usr/bin/env bash
# 在服务器上启动 p571-server（已在运行就什么都不做）。cron 每分钟调用一次保活，开机也调用一次。
# 后台端口：系统允许普通用户绑定 571 时用 571，否则先用 5711（见 docs/server.md 放开低端口的命令）。
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/rust/target/release/p571-server"
PW="$HOME/.config/p571/admin-password"
LOG="$HOME/p571-server.log"
pgrep -u "$(id -u)" -x p571-server >/dev/null && exit 0
[ -x "$BIN" ] || { echo "$(date '+%F %T') 找不到 $BIN" >> "$LOG"; exit 1; }
LOW=$(sysctl -n net.ipv4.ip_unprivileged_port_start 2>/dev/null || echo 1024)
ADMIN_PORT=571
[ "$LOW" -le 571 ] || ADMIN_PORT=5711
# 日志超过 20 MB 就轮转一次
[ -f "$LOG" ] && [ "$(stat -c %s "$LOG")" -gt 20000000 ] && mv "$LOG" "$LOG.1"
echo "$(date '+%F %T') 启动 p571-server（后台端口 $ADMIN_PORT）" >> "$LOG"
nohup "$BIN" --game 0.0.0.0:5710 --admin "0.0.0.0:$ADMIN_PORT" --password-file "$PW" >> "$LOG" 2>&1 &
