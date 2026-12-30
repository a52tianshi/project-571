# Project 571 · Rust

游戏的全部代码：规则引擎、游戏本体（对战协议 / 主机模式）、对战服务器、自带 AI 指挥官、桌面客户端。

| 路径 | 内容 |
|---|---|
| `src/engine.rs` | 规则引擎：开局部署、寻路、炮击 / 直射 / 近战、组织度与溃退、补给与运输队、工事、胜负 |
| `src/arena.rs`、`src/wire.rs` | 游戏本体与对战协议（TCP + protobuf，实时结算），见 `../docs/protocol.md` |
| `src/ai/` | 全部自带 AI，一个 AI 一个文件夹；`cavalry.rs` 是公共骑兵队。见 [AI 目录](./src/ai/README.md) |
| `src/host.rs` | 主机模式：本体常驻、启动双方指挥官、接受观众与控制命令 |
| `src/server.rs` | 对战服务器：房间、大厅、后台网页，见 `../docs/server.md` |
| `src/replay.rs`、`src/commentary.rs` | 复盘文件与战报、复盘解说 |
| `src/bin/p571-match.rs` | 游戏本体（对战模式 / `--host` 主机模式） |
| `src/bin/p571-bot.rs` | 自带 AI 指挥官 |
| `src/bin/p571-server.rs` | 对战服务器 |
| `src/bin/p571-desktop/` | 桌面客户端（egui / eframe）：大厅、观战、单机、复盘；`view3d.rs` 为 3D 战场视图 |
| `tests/` | 规则、协议、复盘、服务器与 AI 测试；`rules_doc.rs` 比对文档和源码的数值 |
| `examples/` | 统计与诊断工具：`lab_tournament`（循环赛、抢四排名）、`balance`（流派克制矩阵）、`fairness`（蓝红公平）、`balance_probe`、`duel`、`lethality`、`bench`、`wire_size` 等 |

## 运行

```bash
cargo build --release
./target/release/p571-match --port 0 \
  --blue "./target/release/p571-bot --doctrine counter" \
  --red  "./target/release/p571-bot --doctrine spearhead"
```

## 桌面客户端

```bash
cargo build --release        # 生成 p571-desktop、p571-match、p571-bot（需在同一目录）
./target/release/p571-desktop --size 1000 --blue counter --red spearhead --speed 100 --play
```

- 视图：默认 3D（自写透视相机，地图、兵牌、弹道投影成三角形交给 egui 在 GPU 上绘制，无额外依赖）；兵牌仿钢铁雄心 3，正面朝上平躺、带厚度与投影，左侧北约兵种符号、右侧竖向兵力条与数字，同格像筹码一样叠起；拉远后退化为平面小牌、色点。`--2d` 以 2D 启动。局面每回合才来一份，观战端在两份之间做补间动画：兵牌按行军进度在两格之间匀速滑行，炮弹沿弹道飞行、落地出冲击圈，阵亡的连淡出，兵力条渐变；动画时长按实际到达间隔自适应，任何倍速下都连贯。`--demo` 自动演示（启动即开打，镜头自动巡游，动鼠标即交还手动控制）；`--record 演示.mp4 --record-secs 41` 把画面录成视频（需要 ffmpeg）；高清整局：`--window 1440x810 --record-size 1920x1080 --record-until-end`（录到分出胜负后 4 秒停止）；放复盘时录视频见 `../docs/replay.md`。
- 操作：左键拖动平移、右键拖动旋转 / 俯仰、滚轮 / 捏合缩放、点击格子查看驻军；空格暂停 / 继续，N 单步，F 适配全图，Q / E 旋转、R 复位视角。1000 档全图约 3 ms/帧。
- 启动参数：`--size` 每方连数、`--blue` / `--red` 自带 AI 的 ID、`--speed` 每回合毫秒、`--play` 启动即开始；调试用 `--screenshot 路径 --after 秒数`（运行若干秒后把窗口存成 PNG 并退出）。
- 架构：本机对战时桌面程序启动 `p571-match --host --exit-when-alone` 子进程并以观众身份连入；`--connect 地址` 则观看已在运行的本体；`--blue-cmd` / `--red-cmd` 让某方由你的程序指挥。
- 渲染：只画屏幕内可见的格子，底图合成一个网格一次提交给 GPU；缩得很小时兵牌简化成色块。实测 1000 对 1000、10× 倍速稳定每秒约 10 回合（每份局面约 360 KB），游戏本体每回合约 0.7~1.2 ms。
- 中文字体：从系统加载（macOS 冬青黑体 / 华文黑体，Windows 微软雅黑 / 黑体，Linux Noto Sans CJK / 文泉驿）。

## 测试与统计

```bash
cargo test --release
cargo run --release --example lab_tournament -- --first-to 4 --players ai-指挥链,ai-炮台,ai-gemini,counter   # 抢四排名，--players 写要参赛的 AI
cargo run --release --example balance -- 100 30     # 每对流派双方各执蓝红 30 局
cargo run --release --example fairness -- 100 300   # 同流派对打，检查蓝红是否公平
```

规则是确定的：相同种子必得相同对局（`tests/engine.rs` 的 `same_seed_gives_identical_battle`）。
