#!/usr/bin/env bash
# 在服务器上启动 p571-server（已在运行就什么都不做）。cron 每分钟调用一次保活，开机也调用一次。
# 后台端口固定 5711。
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/bin/p571-server"
LOG="$HOME/p571-server.log"
pgrep -u "$(id -u)" -x p571-server >/dev/null && exit 0
[ -x "$BIN" ] || { echo "$(date '+%F %T') 找不到 $BIN" >> "$LOG"; exit 1; }
ADMIN_PORT=5711
# 日志超过 20 MB 就轮转一次
[ -f "$LOG" ] && [ "$(stat -c %s "$LOG")" -gt 20000000 ] && mv "$LOG" "$LOG.1"
echo "$(date '+%F %T') 启动 p571-server（后台端口 $ADMIN_PORT）" >> "$LOG"
nohup "$BIN" --game 0.0.0.0:5710 --admin "0.0.0.0:$ADMIN_PORT" --replays "$ROOT/replays" >> "$LOG" 2>&1 &
