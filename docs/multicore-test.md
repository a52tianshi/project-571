# 多核测速

用 `war_bench` 看大地图战争在一台机器上每回合要多少毫秒、多开几个核能快多少。它把同一局用不同的线程数各打一遍，最后核对结果是不是一样。不开窗口，不写录像文件。

Windows 上只验证过能通过编译检查，还没有在真机上跑过。遇到问题把整段输出发回来。

## Windows 上怎么跑

1. 装 [Git](https://git-scm.com/download/win) 和 [Rust](https://rustup.rs)。Rust 安装程序会提示装 Visual Studio 的 C++ 生成工具，照着装。
2. 打开 PowerShell：

```powershell
chcp 65001                     # 让中文正常显示
git clone https://github.com/a52tianshi/project-571.git
cd project-571\rust
cargo build --release --no-default-features --example war_bench
.\target\release\examples\war_bench.exe
```

已经拉过仓库的，用 `git pull` 更新就行。第一次编译要几分钟。**要在 `rust` 目录里运行**，不然找不到地图。

不带参数就是：全国图（2518 个县、约 3 万个连），打 2 天（768 回合），线程数从 1 翻倍到这台机器的逻辑核数。

测之前关掉别的大程序，笔记本插上电源，电源模式选“最佳性能”。

## 参数

| 参数 | 默认 | 说明 |
|---|---|---|
| `--map` | `china` | `china` 全国，`three` 浙赣闽，`zhejiang` 浙江；也可以写地区名，如 `浙江+上海+江苏` |
| `--days` | 2 | 打几天，一天 384 回合 |
| `--threads` | 1、2、4……到全部 | 例如 `--threads 1,8,16,32` |
| `--seed` | 1 | 同一个种子每次打得一样 |

开局兵少，后期兵多更慢。想看后期：

```powershell
.\target\release\examples\war_bench.exe --days 60 --threads 16
```

这一局在 10 核的 Mac 上要十几分钟。

## 怎么看结果

- **每回合毫秒** = AI + 引擎 + 抄录像。压缩录像在另一个线程上做，不算在里面；所以写 1 线程时，实际也会多用一点别的核。
- **倍数**：和表里第一行比快了几倍。默认第一行是 1 个线程。
- **指纹**：打完以后局面的摘要。同一台机器上各行必须一样；不一样程序会报错，那是 bug。
- 不同系统之间指纹一般也该一样；要是 Windows 和下表不同，也请告诉我们。

有些步骤必须按先后来（下令、抢格子、换旗），所以核再多也有上限。大小核混合的处理器，线程数超过大核以后提升会很小。

## 对照：10 核 Mac（4 大核 6 小核）

| 线程 | 每回合毫秒 | AI | 引擎 | 抄录像 | 最慢一回合 | 倍数 | 指纹 |
|---:|---:|---:|---:|---:|---:|---:|---|
| 1 | 41.6 | 26.3 | 14.2 | 1.1 | 73 | 1.00 | e41c256aee3a53e0 |
| 2 | 27.6 | 16.3 | 10.8 | 0.6 | 39 | 1.50 | e41c256aee3a53e0 |
| 4 | 19.5 | 10.1 | 8.9 | 0.4 | 34 | 2.14 | e41c256aee3a53e0 |
| 8 | 17.8 | 8.7 | 8.6 | 0.4 | 43 | 2.34 | e41c256aee3a53e0 |
| 10 | 17.3 | 8.2 | 8.6 | 0.5 | 26 | 2.41 | e41c256aee3a53e0 |

## 请发回来

1. 程序的整段输出。
2. 处理器型号和内存。PowerShell 里：`Get-CimInstance Win32_Processor | Select-Object Name, NumberOfCores, NumberOfLogicalProcessors`
3. 跑的时候任务管理器里 CPU 大概占多少。
