#!/usr/bin/env bash
# 把对战服务器部署到 VPS（ssh 别名 bd）：本机交叉编译 → 上传程序 → 装 cron 保活 → 重启。
# 用法：deploy/bd.sh [ssh 主机别名=bd]
set -euo pipefail
HOST="${1:-bd}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="apps/project-571"
echo "== 本机交叉编译静态 Linux 程序（服务器上没有 C 编译器，也不用装）"
rustup target add x86_64-unknown-linux-musl >/dev/null
( cd "$ROOT/rust" && CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
    cargo build --release --no-default-features --target x86_64-unknown-linux-musl --bin p571-server --bin p571-bot )
OUT="$ROOT/rust/target/x86_64-unknown-linux-musl/release"
echo "== 上传到 $HOST:~/$DEST"
ssh "$HOST" "mkdir -p $DEST/bin $DEST/deploy"
rsync -az "$OUT/p571-server" "$OUT/p571-bot" "$HOST:$DEST/bin.new/"
rsync -az "$ROOT/deploy/run.sh" "$HOST:$DEST/deploy/"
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
# 换上新程序（先停后换，避免“文件正忙”）
rm -rf ~/apps/project-571/bin && mv ~/apps/project-571/bin.new ~/apps/project-571/bin
~/apps/project-571/deploy/run.sh
sleep 2
pgrep -u "$(id -u)" -x p571-server >/dev/null && echo "p571-server 已启动" || { echo "启动失败，日志："; tail -20 ~/p571-server.log; exit 1; }
tail -2 ~/p571-server.log
REMOTE
