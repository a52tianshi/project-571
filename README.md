# Project 571

六角格战棋：蓝红双方各由一个 AI、你写的程序或你本人指挥，实时推进、互相看不见（战争迷雾）。规则引擎、对战服务器、桌面客户端都是 Rust，服务器后台网页是 TypeScript。

- **兵种**：步兵、炮兵、骑兵，加上由引擎自动调度的运输队。默认每方 80 步兵 + 20 炮兵 + 4 骑兵 + 15 运输队，地图 68 × 56 格。
- **主要规则**：组织度归零就溃退、被围投降；补给靠运输队送，缺补给攻击打折；会挖工事、展开成控制区；同格堆叠降攻击，多路夹击加攻击。
- **胜负**：攻占敌方大本营并守住 6 小时，或全歼对手；打满 7 天（2688 回合）算平局。
- **12 个自带 AI**：流派、作者和最新排名见 [AI 目录](./rust/src/ai/README.md)。

## 文档

- **[规则总览](./docs/rules.md)**：先看这一页，数值由测试和源码比对。网页版在对战服务器后台的 `/rules`，桌面客户端里点「规则」也能看。
- [文档索引](./docs/README.md)：地图与机动、兵种与开局、战斗结算、程序架构、对战协议、对战服务器、复盘与战报。

## 桌面客户端（macOS / Windows / Linux）

默认 3D 战场，可切 2D。启动后进联网大厅；也可以本机看 AI 对打、亲手指挥一方、放复盘、录视频。

```bash
cd rust && cargo build --release
./target/release/p571-desktop                                                   # 联网大厅
./target/release/p571-desktop --blue encircle --red counter --speed 100 --play   # 本机看两个 AI 对打
./target/release/p571-desktop --red-cmd "python3 ../bots/python/charge_bot.py"   # 红方换成你写的程序
./target/release/p571-desktop --solo counter                                     # 单机：你指挥一方，对手是这个 AI
./target/release/p571-nation                                                    # 大地图战争（浙江、江西、福建），先挑一个县；--map data/zhejiang.map 只打浙江，--map 全国 或 浙江+上海+江苏 用地区拼图（先用 scripts/nation/region.py 生成）；--as 瑞安 直接开局，--watch 看 AI 混战
./target/release/p571-grand-server                                              # 大地图战争的联机服务器，端口 5712
./target/release/p571-desktop --solo ai-守城 --campaign wenzhou1941               # 已归档，大厅没有入口。温州战役：你指挥日军（--view red 指挥国军）；另有 wenzhou1942、wenzhou1944
./target/release/p571-desktop --solo ai-围歼 --campaign menglianggu               # 孟良崮：你指挥国军（指挥解放军用 --solo ai-解围 --view red），按师、团下令
./target/release/p571-desktop --replay 文件.p571                                 # 放复盘（带解说）
```

## 程序对战

游戏本体只管规则和推进回合，双方各由一个独立进程下令，可以用任何语言写（TCP + protobuf，定义在 `proto/p571.proto`）。详见 [对战协议](./docs/protocol.md)。

```bash
cd rust
./target/release/p571-match --port 0 --replay 对局.p571 \
  --blue "python3 ../bots/python/charge_bot.py" \
  --red  "./target/release/p571-bot --doctrine counter"
```

## 测试

```bash
cd rust && cargo test --release
```
