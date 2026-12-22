#!/usr/bin/env bash
# 把对战服务器部署到 VPS（ssh 别名 bd）：同步源码 → 服务器上编译 → 装 cron 保活 → 重启。
# 用法：deploy/bd.sh [ssh 主机别名=bd]
set -euo pipefail
HOST="${1:-bd}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="apps/project-571"
echo "== 同步源码到 $HOST:~/$DEST"
rsync -az --delete --exclude .git --exclude rust/target --exclude web/admin/node_modules --exclude backend --exclude '*.mp4' \
  "$ROOT/" "$HOST:$DEST/"
echo "== 在服务器上编译（单核小内存：关掉 fat LTO，几分钟）"
ssh "$HOST" "cd $DEST/rust && CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=4 nice ~/.cargo/bin/cargo build --release --no-default-features --bin p571-server --bin p571-bot 2>&1 | tail -3"
echo "== 后台密码与 cron 保活"
ssh "$HOST" bash -s <<'REMOTE'
set -e
mkdir -p ~/.config/p571 && chmod 700 ~/.config/p571
if [ ! -s ~/.config/p571/admin-password ]; then
  head -c 18 /dev/urandom | base64 | tr -d '/+=' > ~/.config/p571/admin-password
  chmod 600 ~/.config/p571/admin-password
  echo "已生成后台密码：~/.config/p571/admin-password"
fi
chmod +x ~/apps/project-571/deploy/run.sh
( crontab -l 2>/dev/null | grep -v 'project-571/deploy/run.sh'
  echo '@reboot sleep 30 && $HOME/apps/project-571/deploy/run.sh'
  echo '* * * * * $HOME/apps/project-571/deploy/run.sh' ) | crontab -
pkill -u "$(id -u)" -x p571-server || true
sleep 1
~/apps/project-571/deploy/run.sh
sleep 2
pgrep -u "$(id -u)" -x p571-server >/dev/null && echo "p571-server 已启动" || { echo "启动失败，日志："; tail -20 ~/p571-server.log; exit 1; }
tail -2 ~/p571-server.log
REMOTE
