//! 对战竞技场：游戏本体（`run_match`）与指挥官（`run_bot`）通过 TCP 按行收发 JSON。
//! 协议说明见 `docs/protocol.md`。任何语言写的程序，只要遵守协议就能接入，人机、PvP、机机都走同一套流程。

use crate::engine::*;
use serde::{Deserialize, Serialize};
use std::io::{self, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

pub const PROTOCOL_VERSION: u32 = 1;

// ---------------------------------------------------------------- 消息

/// 指挥官 → 游戏本体。
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// 连上后第一条：报名字，可选指定阵营（"blue" / "red"），不指定则先到先得蓝方。
    Hello {
        name: String,
        #[serde(default)]
        side: Option<Faction>,
    },
    /// 对第 `tick` 回合局面的应答（可以是空列表）。
    Orders { tick: i32, orders: Vec<Order> },
}

/// 游戏本体 → 指挥官。
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Welcome {
        protocol: u32,
        side: Faction,
        opponent: String,
        cols: i32,
        rows: i32,
        units_per_side: i32,
        rules: Rules,
    },
    Observe(Observation),
    End {
        tick: i32,
        winner: Option<Faction>,
        reason: String,
    },
}

/// 固定规则参数，开局发一次，方便指挥官自己估算。
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Rules {
    pub hex_move_cost: i32,
    pub infantry: TemplateView,
    pub artillery: TemplateView,
    pub max_ticks: i32,
    pub order_timeout_ms: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TemplateView {
    pub max_strength: f64,
    pub attack: f64,
    pub defense: f64,
    pub range: i32,
    pub speed: i32,
}

/// 每回合发给一方的局面。双方都能看到全部部队的位置与兵力；只有己方部队带路线和炮击目标。
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Observation {
    pub tick: i32,
    pub you: Faction,
    pub units: Vec<UnitView>,
    pub events: Vec<EventView>,
    /// 上一回合你的命令中被拒绝或被截断的说明。
    pub rejected: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UnitView {
    pub id: String,
    pub faction: Faction,
    pub kind: UnitKind,
    pub pos: Axial,
    pub strength: f64,
    #[serde(default)]
    pub path: Vec<Axial>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bombard_target: Option<Axial>,
    #[serde(default)]
    pub move_progress: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct EventView {
    pub kind: String,
    pub at: Axial,
    pub from: Vec<Axial>,
    pub summary: String,
    pub destroyed: i32,
}

fn tpl_view(t: &UnitTemplate) -> TemplateView {
    TemplateView { max_strength: t.max_strength, attack: t.attack, defense: t.defense, range: t.range, speed: t.speed }
}

/// 生成发给 `you` 的局面：敌方部队隐藏路线与炮击目标（意图）。
pub fn observe(w: &World, you: Faction, rejected: Vec<String>) -> Observation {
    Observation {
        tick: w.tick,
        you,
        units: w
            .units
            .iter()
            .filter(|u| u.strength > 0.0)
            .map(|u| {
                let mine = u.faction == you;
                UnitView {
                    id: u.id.clone(),
                    faction: u.faction,
                    kind: u.kind,
                    pos: u.pos,
                    strength: u.strength,
                    path: if mine { u.path.clone() } else { Vec::new() },
                    bombard_target: if mine { u.bombard_target } else { None },
                    move_progress: if mine { u.move_progress } else { 0 },
                }
            })
            .collect(),
        events: w
            .events
            .iter()
            .map(|e| EventView { kind: e.kind.to_string(), at: e.at, from: e.from.clone(), summary: e.summary.clone(), destroyed: e.destroyed })
            .collect(),
        rejected,
    }
}

// ---------------------------------------------------------------- 按行读写（带超时）

struct Conn {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Conn {
    fn new(stream: TcpStream) -> io::Result<Conn> {
        stream.set_nodelay(true)?;
        let writer = stream.try_clone()?;
        Ok(Conn { reader: BufReader::new(stream), writer })
    }

    fn send<T: Serialize>(&mut self, msg: &T) -> io::Result<()> {
        let mut line = serde_json::to_vec(msg).map_err(io::Error::other)?;
        line.push(b'\n');
        self.writer.write_all(&line)
    }

    /// 读一行；超过 `deadline` 返回 Ok(None)。已读到一半的行保留在缓冲里，下次继续读。
    fn recv_line(&mut self, buf: &mut Vec<u8>, deadline: Instant) -> io::Result<Option<String>> {
        loop {
            if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                return Ok(Some(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned()));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            self.reader.get_ref().set_read_timeout(Some((deadline - now).max(Duration::from_millis(1))))?;
            let mut chunk = [0u8; 65536];
            match self.reader.read(&mut chunk) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "对方断开连接")),
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }
}

// ---------------------------------------------------------------- 游戏本体

#[derive(Clone, Debug)]
pub struct MatchConfig {
    pub units_per_side: i32,
    pub max_ticks: i32,
    /// 每回合等待双方命令的时限；超时则该方本回合不下令。
    pub order_timeout: Duration,
    /// 等待两名指挥官连入的时限。
    pub connect_timeout: Duration,
    pub seed: Option<(u64, u64)>,
}

impl Default for MatchConfig {
    fn default() -> Self {
        MatchConfig {
            units_per_side: DEFAULT_UNITS_PER_SIDE,
            max_ticks: 2000,
            order_timeout: Duration::from_millis(2000),
            connect_timeout: Duration::from_secs(60),
            seed: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SideStats {
    pub name: String,
    pub orders: usize,
    pub rejected: usize,
    pub timeouts: usize,
}

#[derive(Clone, Debug)]
pub struct MatchSummary {
    pub tick: i32,
    pub winner: Option<Faction>,
    pub reason: String,
    pub blue: SideStats,
    pub red: SideStats,
    pub blue_left: usize,
    pub red_left: usize,
}

struct Player {
    conn: Conn,
    buf: Vec<u8>,
    stats: SideStats,
    rejected: Vec<String>,
    alive: bool,
}

/// 运行一场对战：等两名指挥官连入 → 每回合同时发局面、收命令（各自限时）→ 执行 → 推进，直到分出胜负或到达回合上限。
pub fn run_match(listener: TcpListener, cfg: &MatchConfig) -> io::Result<MatchSummary> {
    let deadline = Instant::now() + cfg.connect_timeout;
    listener.set_nonblocking(true)?;
    let mut pending: Vec<(Conn, Vec<u8>, String, Option<Faction>)> = Vec::new();
    while pending.len() < 2 {
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, format!("等待指挥官连入超时（已连入 {} 个）", pending.len())));
        }
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                let mut conn = Conn::new(stream)?;
                let mut buf = Vec::new();
                let line = conn.recv_line(&mut buf, Instant::now() + Duration::from_secs(10))?;
                match line.and_then(|l| serde_json::from_str::<ClientMsg>(&l).ok()) {
                    Some(ClientMsg::Hello { name, side }) => pending.push((conn, buf, name, side)),
                    _ => eprintln!("[arena] 一个连接没有按协议发送 hello，已忽略"),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e),
        }
    }

    // 分配阵营：尊重各自的要求；冲突或未指定时按连入顺序补位
    let want: Vec<Option<Faction>> = pending.iter().map(|p| p.3).collect();
    let first_blue = match (want[0], want[1]) {
        (Some(Faction::Red), _) => false,
        (_, Some(Faction::Blue)) if want[0] != Some(Faction::Blue) => false,
        _ => true,
    };
    let (b, r) = if first_blue { (0, 1) } else { (1, 0) };
    let mut it: Vec<Option<(Conn, Vec<u8>, String, Option<Faction>)>> = pending.into_iter().map(Some).collect();
    let (bc, bbuf, bname, _) = it[b].take().unwrap();
    let (rc, rbuf, rname, _) = it[r].take().unwrap();

    let (s1, s2) = cfg.seed.unwrap_or_else(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(571);
        (t, t.rotate_left(17) ^ 0x571)
    });
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Balanced, Doctrine::Balanced, cfg.units_per_side, s1, s2);
    w.mode = GameMode::Ext;

    let mk = |conn: Conn, buf: Vec<u8>, name: String| Player {
        conn,
        buf,
        stats: SideStats { name, ..Default::default() },
        rejected: Vec::new(),
        alive: true,
    };
    let mut players = [mk(bc, bbuf, bname.clone()), mk(rc, rbuf, rname.clone())];
    let sides = [Faction::Blue, Faction::Red];
    let rules = Rules {
        hex_move_cost: HEX_MOVE_COST,
        infantry: tpl_view(&INFANTRY),
        artillery: tpl_view(&ARTILLERY),
        max_ticks: cfg.max_ticks,
        order_timeout_ms: cfg.order_timeout.as_millis() as u64,
    };
    for (k, p) in players.iter_mut().enumerate() {
        let opponent = if k == 0 { rname.clone() } else { bname.clone() };
        let msg = ServerMsg::Welcome {
            protocol: PROTOCOL_VERSION,
            side: sides[k],
            opponent,
            cols: w.cols,
            rows: w.rows,
            units_per_side: w.per_side,
            rules: rules.clone(),
        };
        if p.conn.send(&msg).is_err() {
            p.alive = false;
        }
    }

    while w.winner.is_none() && w.tick < cfg.max_ticks {
        // 同时发局面
        for (k, p) in players.iter_mut().enumerate() {
            if !p.alive {
                continue;
            }
            let obs = observe(&w, sides[k], std::mem::take(&mut p.rejected));
            if p.conn.send(&ServerMsg::Observe(obs)).is_err() {
                p.alive = false;
            }
        }
        // 同时等命令：双方共享同一个截止时间，谁先回都不占便宜
        let deadline = Instant::now() + cfg.order_timeout;
        let mut got: [Option<Vec<Order>>; 2] = [None, None];
        for k in 0..2 {
            let p = &mut players[k];
            if !p.alive {
                continue;
            }
            loop {
                match p.conn.recv_line(&mut p.buf, deadline) {
                    Ok(Some(line)) => match serde_json::from_str::<ClientMsg>(&line) {
                        Ok(ClientMsg::Orders { tick, orders }) if tick == w.tick => {
                            got[k] = Some(orders);
                            break;
                        }
                        Ok(ClientMsg::Orders { .. }) => continue, // 过期回合的迟到命令，丢弃
                        Ok(ClientMsg::Hello { .. }) => continue,
                        Err(e) => {
                            p.rejected.push(format!("无法解析的消息：{e}"));
                            continue;
                        }
                    },
                    Ok(None) => {
                        p.stats.timeouts += 1;
                        break;
                    }
                    Err(_) => {
                        p.alive = false;
                        break;
                    }
                }
            }
        }
        // 先各自下令（互不影响：只改本方部队的路线与目标），再推进一回合
        for k in 0..2 {
            if let Some(orders) = &got[k] {
                players[k].stats.orders += orders.len();
                let rej = w.apply_orders(sides[k], orders);
                players[k].stats.rejected += rej.len();
                players[k].rejected.extend(rej);
            }
        }
        w.advance();
    }

    let reason = if w.winner.is_some() { w.win_reason.clone() } else { format!("达到回合上限 {}，未分胜负", cfg.max_ticks) };
    for p in players.iter_mut() {
        if p.alive {
            let _ = p.conn.send(&ServerMsg::End { tick: w.tick, winner: w.winner, reason: reason.clone() });
        }
    }
    let [blue, red] = players;
    Ok(MatchSummary {
        tick: w.tick,
        winner: w.winner,
        reason,
        blue: blue.stats,
        red: red.stats,
        blue_left: w.units.iter().filter(|u| u.faction == Faction::Blue).count(),
        red_left: w.units.iter().filter(|u| u.faction == Faction::Red).count(),
    })
}

// ---------------------------------------------------------------- 自带 AI 指挥官

#[derive(Clone, Debug)]
pub struct BotSummary {
    pub side: Faction,
    pub ticks: i32,
    pub winner: Option<Faction>,
    pub reason: String,
    pub orders_sent: usize,
}

/// 自带 AI 指挥官：连上游戏本体后，每回合在自己进程里还原局面、运行指定流派的 AI，把结果作为命令发回。
pub fn run_bot(addr: &str, name: &str, side: Option<Faction>, doctrine: Doctrine, seed: u64) -> io::Result<BotSummary> {
    let stream = TcpStream::connect(addr)?;
    let mut conn = Conn::new(stream)?;
    conn.send(&ClientMsg::Hello { name: name.to_string(), side })?;
    let mut buf = Vec::new();
    let far = || Instant::now() + Duration::from_secs(3600);
    let welcome = loop {
        let Some(line) = conn.recv_line(&mut buf, far())? else { continue };
        if let Ok(ServerMsg::Welcome { side, cols, rows, units_per_side, .. }) = serde_json::from_str::<ServerMsg>(&line) {
            break (side, cols, rows, units_per_side);
        }
    };
    let (me, cols, rows, per_side) = welcome;
    let mut sent = 0usize;
    loop {
        let Some(line) = conn.recv_line(&mut buf, far())? else { continue };
        match serde_json::from_str::<ServerMsg>(&line) {
            Ok(ServerMsg::Observe(obs)) => {
                let units: Vec<Unit> = obs
                    .units
                    .iter()
                    .map(|v| Unit {
                        id: v.id.clone(),
                        name: v.id.clone(),
                        faction: v.faction,
                        kind: v.kind,
                        pos: v.pos,
                        strength: v.strength,
                        morale: 100.0,
                        path: v.path.clone(),
                        bombard_target: v.bombard_target,
                        move_progress: v.move_progress,
                        move_required: if v.path.is_empty() { 0 } else { HEX_MOVE_COST },
                        attack_penalty: 1.0,
                    })
                    .collect();
                let mut local = World::from_units(GameMode::Ext, cols, rows, obs.tick, per_side, units, seed ^ obs.tick as u64, seed.rotate_left(13));
                let orders = local.plan_ai_orders(me, doctrine);
                sent += orders.len();
                conn.send(&ClientMsg::Orders { tick: obs.tick, orders })?;
            }
            Ok(ServerMsg::End { tick, winner, reason }) => {
                return Ok(BotSummary { side: me, ticks: tick, winner, reason, orders_sent: sent });
            }
            _ => {}
        }
    }
}

/// 仅供命令行工具读参数用。
pub fn parse_side(s: &str) -> Option<Faction> {
    match s {
        "blue" => Some(Faction::Blue),
        "red" => Some(Faction::Red),
        _ => None,
    }
}

