//! 主机模式：游戏本体作为独立进程常驻，接受任意多个观众（如桌面观战程序）连入。
//!
//! - 蓝红双方各由一个独立的指挥官进程指挥（自带 AI `p571-bot` 或自定义命令），与 `run_match` 同一套协议；
//! - 观众发 `{"type":"watch","name":..}` 接入，之后每回合收到一份完整局面 `frame`（读得慢只保留最新一份）；
//! - 观众可发 `control` 命令：暂停 / 继续、倍速、单步、重开、换流派（见 `arena::Control`）。
//!
//! 游戏本体线程只做“处理控制命令 → 到点推进回合 → 生成局面数据”，序列化与网络收发都在连接线程里。

use crate::arena::{builtin_ai_name, ClientMsg, Conn, Control, Remote, Session};
use crate::engine::*;
use std::io;
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 一方的指挥官。
#[derive(Clone, Debug)]
pub enum Commander {
    /// 自带 AI：与本程序同目录的 `p571-bot --doctrine <id>`，id 见 `arena::all_builtin_ais()`
    Builtin(String),
    /// 自定义命令（`sh -c`，带 P571_ADDR / P571_SIDE 环境变量），如你自己写的 AI
    Cmd(String),
}

#[derive(Clone, Debug)]
pub struct HostConfig {
    pub units_per_side: i32,
    pub blue: Commander,
    pub red: Commander,
    pub tick_ms: u64,
    pub max_ticks: i32,
    /// 启动后先暂停，等观众点“继续”。
    pub start_paused: bool,
    /// 有过观众、且观众全部断开后退出（桌面程序启动的本体用，避免残留进程）。
    pub exit_when_alone: bool,
    /// 用随机起伏的地图（测试 AI 用；默认平地）。
    pub hills: bool,
    /// 打战役（忽略 units_per_side）。
    pub campaign: Option<&'static crate::campaign::Campaign>,
}

impl Default for HostConfig {
    fn default() -> Self {
        HostConfig {
            units_per_side: DEFAULT_UNITS_PER_SIDE,
            blue: Commander::Builtin("encircle".to_string()),
            red: Commander::Builtin("counter".to_string()),
            tick_ms: 1000,
            max_ticks: i32::MAX,
            start_paused: true,
            exit_when_alone: false,
            hills: false,
            campaign: None,
        }
    }
}

/// 世界里记录的流派（只用于开局战报等文字；新 AI 不属于五个流派，记为均衡）。
fn doctrine_of(c: &Commander) -> Doctrine {
    match c {
        Commander::Builtin(id) => Doctrine::parse(crate::ai::canonical_id(id)).unwrap_or(Doctrine::Spearhead),
        Commander::Cmd(_) => Doctrine::Spearhead,
    }
}

/// 校验并规范化自带 AI 的 ID；未知 ID 沿用 `fallback`。
pub fn ai_id(s: &str, fallback: &str) -> String {
    if builtin_ai_name(s).is_some() { crate::ai::canonical_id(s).to_string() } else { fallback.to_string() }
}

fn builtin_id(c: &Commander) -> &str {
    match c {
        Commander::Builtin(id) => id,
        Commander::Cmd(_) => "",
    }
}

/// 新开一局：建世界与内部端口，按配置启动双方指挥官。失败时返回已建好的会话与错误说明。
fn new_session(cfg: &HostConfig) -> (Option<Session>, Option<String>) {
    let mut world = match cfg.campaign {
        Some(c) => World::new_campaign(c, random_u64(), random_u64()),
        None => World::new_scaled(GameMode::Ext, doctrine_of(&cfg.blue), doctrine_of(&cfg.red), cfg.units_per_side),
    };
    if cfg.hills {
        world.raise_hills(random_u64());
    }
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) => return (None, Some(format!("无法开指挥官端口：{e}"))),
    };
    let mut sess = Session::new(world, listener, cfg.tick_ms, cfg.max_ticks);
    let mut err = None;
    for (side, c) in [(Faction::Blue, &cfg.blue), (Faction::Red, &cfg.red)] {
        let r = match c {
            Commander::Builtin(id) => sess.launch_builtin(side, id),
            Commander::Cmd(cmd) => sess.launch(side, cmd, Duration::from_secs(60)),
        };
        match r {
            Ok(who) => eprintln!("[p571-match] {} 方指挥官：{who}", if side == Faction::Blue { "蓝" } else { "红" }),
            Err(e) => err = Some(format!("启动{}方指挥官失败：{e}", if side == Faction::Blue { "蓝" } else { "红" })),
        }
    }
    // 开局战报写上真实的双方指挥官（新 AI 不属于内置流派，世界里记录的流派名不准）
    let n = sess.world.per_side;
    let opening = format!(
        "[T+00] {n} vs {n} {}就绪：蓝方【{}】 vs 红方【{}】。战争迷雾：白天视野 {} 格（{} km）、夜里 {} 格；攻占敌方大本营或全歼对手获胜。",
        echelon_name(n),
        sess.side_name(Faction::Blue),
        sess.side_name(Faction::Red),
        VISION_RANGE,
        VISION_RANGE as f32 * 0.5,
        NIGHT_VISION_RANGE
    );
    match sess.world.logs.first_mut() {
        Some(l) => *l = opening,
        None => sess.world.logs.push(opening),
    }
    sess.start();
    (Some(sess), err)
}

/// 观众的握手：读到 watch 后交给主循环。
fn spawn_acceptor(listener: TcpListener, tx: mpsc::Sender<(Remote, String)>) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = stream.set_nodelay(true);
                let Ok(mut conn) = Conn::new(stream) else { return };
                let mut buf = Vec::new();
                let msg = conn.recv_client(&mut buf, Instant::now() + Duration::from_secs(10)).ok().flatten();
                let _ = conn.reader.get_ref().set_read_timeout(None);
                match msg {
                    Some(ClientMsg::Watch { name, .. }) => {
                        if let Ok(r) = Remote::spawn(conn, buf, Faction::Blue) {
                            let _ = tx.send((r, name));
                        }
                    }
                    Some(ClientMsg::Hello { .. }) => eprintln!("[p571-match] 主机端口只接受观众；指挥官由本体自己启动"),
                    _ => eprintln!("[p571-match] 一个连接没有发送 watch，已忽略"),
                }
            });
        }
    });
}

/// 主机模式主循环：直到（有过观众且）观众全部离开才返回（`exit_when_alone`），否则一直运行。
pub fn run_host(listener: TcpListener, mut cfg: HostConfig) -> io::Result<()> {
    let (tx, rx) = mpsc::channel();
    spawn_acceptor(listener, tx);

    let (mut sess, mut error) = new_session(&cfg);
    let mut paused = cfg.start_paused;
    let mut watchers: Vec<(Remote, String)> = Vec::new();
    let mut ever_watched = false;
    let mut next_due = Instant::now();
    let mut dirty = true;

    loop {
        // 新观众
        while let Ok((r, name)) = rx.try_recv() {
            eprintln!("[p571-match] 观众连入：{name}");
            watchers.push((r, name));
            ever_watched = true;
            dirty = true;
        }
        // 控制命令
        let mut cmds = Vec::new();
        for (r, _) in &watchers {
            for m in r.drain() {
                if let ClientMsg::Control { cmd } = m {
                    cmds.push(cmd);
                }
            }
        }
        let mut step = 0u32;
        for cmd in cmds {
            dirty = true;
            match cmd {
                Control::Pause => paused = true,
                Control::Resume => {
                    paused = false;
                    next_due = Instant::now();
                }
                Control::Speed { tick_ms } => {
                    cfg.tick_ms = tick_ms.clamp(10, 60_000);
                    if let Some(s) = sess.as_mut() {
                        s.tick_ms = cfg.tick_ms;
                    }
                    next_due = Instant::now();
                }
                Control::Step { n } => {
                    paused = true;
                    step += n.min(1000);
                }
                Control::Reset { size, blue, red } => {
                    if let Some(n) = size {
                        cfg.units_per_side = n.clamp(1, MAX_UNITS_PER_SIDE);
                    }
                    if let Some(b) = blue {
                        cfg.blue = Commander::Builtin(ai_id(&b, builtin_id(&cfg.blue)));
                    }
                    if let Some(r) = red {
                        cfg.red = Commander::Builtin(ai_id(&r, builtin_id(&cfg.red)));
                    }
                    drop(sess.take()); // 先关掉旧对局的指挥官进程
                    let (s, e) = new_session(&cfg);
                    sess = s;
                    error = e;
                    paused = true;
                }
                Control::Doctrine { side, doctrine } => {
                    let d = ai_id(&doctrine, "counter");
                    if side == Faction::Blue {
                        cfg.blue = Commander::Builtin(d.clone());
                    } else {
                        cfg.red = Commander::Builtin(d.clone());
                    }
                    if let Some(s) = sess.as_mut() {
                        match s.launch_builtin(side, &d) {
                            Ok(_) => {
                                let (b, r) = (doctrine_of(&cfg.blue), doctrine_of(&cfg.red));
                                let _ = s.world.set_doctrines(b.id(), r.id());
                                error = None;
                            }
                            Err(e) => error = Some(format!("更换流派失败：{e}")),
                        }
                    }
                }
            }
        }

        // 推进
        if let Some(s) = sess.as_mut() {
            for _ in 0..step {
                if s.is_over() {
                    break;
                }
                s.round();
                dirty = true;
            }
            if !paused && !s.is_over() {
                let now = Instant::now();
                let interval = Duration::from_millis(cfg.tick_ms);
                if now >= next_due {
                    s.round();
                    dirty = true;
                    next_due += interval;
                    if next_due + interval * 20 < now {
                        next_due = now + interval; // 落后太多（如机器卡顿）就不再追
                    }
                }
            }
            if s.is_over() && !paused {
                paused = true;
                dirty = true;
            }
        }

        // 发布
        let (alive, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut watchers).into_iter().partition(|(r, _)| r.is_alive());
        watchers = alive;
        for (r, name) in gone {
            eprintln!("[p571-match] 观众离开：{name}");
            r.close();
        }
        if dirty && !watchers.is_empty() {
            let mut wf = sess.as_ref().map(|s| s.watch_frame()).unwrap_or_default();
            wf.paused = paused;
            wf.tick_ms = cfg.tick_ms;
            wf.blue_doctrine = builtin_id(&cfg.blue).to_string();
            wf.red_doctrine = builtin_id(&cfg.red).to_string();
            wf.error = error.clone();
            let wf = Arc::new(wf);
            for (r, _) in &watchers {
                r.post_watch(wf.clone());
            }
        }
        dirty = false;

        if cfg.exit_when_alone && ever_watched && watchers.is_empty() {
            return Ok(());
        }

        // 等到下一回合或最多 2 毫秒（及时响应控制命令）
        let wait = if paused { Duration::from_millis(2) } else { next_due.saturating_duration_since(Instant::now()).min(Duration::from_millis(2)) };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
}
