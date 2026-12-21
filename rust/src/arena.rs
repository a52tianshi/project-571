//! 对战竞技场：游戏本体（`run_match`）与指挥官（`run_bot`）通过 TCP 按行收发 JSON。
//! 协议说明见 `docs/protocol.md`。任何语言写的程序，只要遵守协议就能接入，人机、PvP、机机都走同一套流程。

use crate::engine::*;
use serde::{Deserialize, Serialize};
use std::io::{self, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command};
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
    /// 实时模式下尚未发完的字节（对方读得慢时暂存，绝不阻塞游戏本体）。
    out: Vec<u8>,
}

impl Conn {
    fn new(stream: TcpStream) -> io::Result<Conn> {
        stream.set_nodelay(true)?;
        let writer = stream.try_clone()?;
        Ok(Conn { reader: BufReader::new(stream), writer, out: Vec::new() })
    }

    /// 不阻塞地尽量把暂存字节写出去；返回是否已全部写完。
    fn try_flush(&mut self) -> io::Result<bool> {
        if self.out.is_empty() {
            return Ok(true);
        }
        self.writer.set_nonblocking(true)?;
        let mut res = Ok(());
        while !self.out.is_empty() {
            match self.writer.write(&self.out) {
                Ok(0) => {
                    res = Err(io::Error::new(io::ErrorKind::WriteZero, "连接已关闭"));
                    break;
                }
                Ok(n) => {
                    self.out.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    res = Err(e);
                    break;
                }
            }
        }
        self.writer.set_nonblocking(false)?;
        res.map(|_| self.out.is_empty())
    }

    /// 实时模式发送：对方还没收完上一条时，丢弃这一条（返回 false），保证游戏本体永不被慢的一方卡住。
    fn send_nonblocking<T: Serialize>(&mut self, msg: &T) -> io::Result<bool> {
        if !self.try_flush()? {
            return Ok(false);
        }
        self.out = serde_json::to_vec(msg).map_err(io::Error::other)?;
        self.out.push(b'\n');
        self.try_flush()?;
        Ok(true)
    }

    fn send<T: Serialize>(&mut self, msg: &T) -> io::Result<()> {
        // 先把实时模式残留的半条消息发完，避免两条消息交错
        if !self.out.is_empty() {
            let pending = std::mem::take(&mut self.out);
            self.writer.write_all(&pending)?;
        }
        let mut line = serde_json::to_vec(msg).map_err(io::Error::other)?;
        line.push(b'\n');
        self.writer.write_all(&line)
    }

    /// 不阻塞：把套接字里已经到达的数据全部读进缓冲，返回其中所有完整的行（实时模式用）。
    fn drain_lines(&mut self, buf: &mut Vec<u8>) -> io::Result<Vec<String>> {
        let stream = self.reader.get_ref();
        stream.set_nonblocking(true)?;
        let mut eof = false;
        loop {
            let mut chunk = [0u8; 65536];
            match self.reader.read(&mut chunk) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    let _ = self.reader.get_ref().set_nonblocking(false);
                    return Err(e);
                }
            }
        }
        self.reader.get_ref().set_nonblocking(false)?;
        let mut lines = Vec::new();
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            lines.push(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned());
        }
        if eof && lines.is_empty() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "对方断开连接"));
        }
        Ok(lines)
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
    /// 给定时为实时模式：每回合固定间隔推进，不等任何一方；不给则为锁步模式（双方回令或超时后才推进）。
    pub tick_ms: Option<u64>,
}

impl Default for MatchConfig {
    fn default() -> Self {
        MatchConfig {
            units_per_side: DEFAULT_UNITS_PER_SIDE,
            max_ticks: 2000,
            order_timeout: Duration::from_millis(2000),
            connect_timeout: Duration::from_secs(60),
            seed: None,
            tick_ms: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SideStats {
    pub name: String,
    pub orders: usize,
    pub rejected: usize,
    pub timeouts: usize,
    /// 实时模式：收到的命令批次数、命令生效时比它依据的局面晚了几回合（合计 / 最大）。
    pub batches: usize,
    pub lag_sum: i64,
    pub lag_max: i32,
    /// 实时模式：因对方还没读完上一份而跳过发送的局面数。
    pub skipped_observations: usize,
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
    pub timing: RoundTiming,
}

struct Player {
    conn: Conn,
    buf: Vec<u8>,
    rejected: Vec<String>,
    alive: bool,
}

/// 一方的指挥者：外部进程（经 TCP 连入）或本地（网页玩家直接改世界，本体不向其收发消息）。
struct SideSlot {
    player: Option<Player>,
    stats: SideStats,
    child: Option<Child>,
}

/// 推进节奏。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pacing {
    /// 锁步：每回合等双方都回命令（或超时）才推进。结果可复现，适合批量统计。
    Lockstep,
    /// 实时：每回合只执行已经送到的命令，然后立刻推进，不等任何一方；迟到的命令下一回合生效。
    Realtime,
}

/// 游戏本体每回合各阶段的累计耗时（纳秒），用于分析性能瓶颈。
#[derive(Clone, Debug, Default)]
pub struct RoundTiming {
    pub rounds: u64,
    /// 生成局面并序列化、发送给双方
    pub observe_ns: u128,
    /// 等待并解析双方命令（含指挥官进程的思考时间）
    pub wait_ns: u128,
    /// 执行命令（含 move 命令的寻路）
    pub apply_ns: u128,
    /// 纯结算：推进一回合
    pub advance_ns: u128,
}

/// 一场可以逐回合推进的对战：`round()` 推进一回合（发局面 → 收命令 → 执行 → 推进）。
/// 命令行 `run_match` 与网页观战共用它；网页的暂停 / 倍速 / 单步就是控制何时调用 `round()`。
pub struct Session {
    pub world: World,
    listener: TcpListener,
    sides: [SideSlot; 2],
    pub order_timeout: Duration,
    pub max_ticks: i32,
    ended: bool,
    pub timing: RoundTiming,
    pub pacing: Pacing,
    /// 实时模式下是否已经发出第一份局面。
    started: bool,
}

fn side_idx(f: Faction) -> usize {
    if f == Faction::Blue { 0 } else { 1 }
}

impl Session {
    /// `world` 会被设为外部指挥（引擎内不跑 AI）。
    pub fn new(mut world: World, listener: TcpListener, order_timeout: Duration, max_ticks: i32) -> Session {
        world.ai_external = true;
        let empty = || SideSlot { player: None, stats: SideStats::default(), child: None };
        Session { world, listener, sides: [empty(), empty()], order_timeout, max_ticks, ended: false, timing: RoundTiming::default(), pacing: Pacing::Lockstep, started: false }
    }

    pub fn addr(&self) -> String {
        self.listener.local_addr().map(|a| a.to_string()).unwrap_or_default()
    }

    fn rules(&self) -> Rules {
        Rules {
            hex_move_cost: HEX_MOVE_COST,
            infantry: tpl_view(&INFANTRY),
            artillery: tpl_view(&ARTILLERY),
            max_ticks: self.max_ticks,
            order_timeout_ms: self.order_timeout.as_millis() as u64,
        }
    }

    /// 等一个指挥官连入并发来 hello；返回连接、名字与它要求的阵营。
    fn accept_one(&self, timeout: Duration) -> io::Result<(Conn, Vec<u8>, String, Option<Faction>)> {
        let deadline = Instant::now() + timeout;
        self.listener.set_nonblocking(true)?;
        loop {
            if Instant::now() >= deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "等待指挥官连入超时"));
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    let mut conn = Conn::new(stream)?;
                    let mut buf = Vec::new();
                    let line = conn.recv_line(&mut buf, Instant::now() + Duration::from_secs(10))?;
                    match line.and_then(|l| serde_json::from_str::<ClientMsg>(&l).ok()) {
                        Some(ClientMsg::Hello { name, side }) => return Ok((conn, buf, name, side)),
                        _ => eprintln!("[arena] 一个连接没有按协议发送 hello，已忽略"),
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => return Err(e),
            }
        }
    }

    /// 把一个已连入的指挥官放到 `side`，发 welcome。
    fn seat(&mut self, side: Faction, conn: Conn, buf: Vec<u8>, name: String, opponent: String) {
        let welcome = ServerMsg::Welcome {
            protocol: PROTOCOL_VERSION,
            side,
            opponent,
            cols: self.world.cols,
            rows: self.world.rows,
            units_per_side: self.world.per_side,
            rules: self.rules(),
        };
        let mut player = Player { conn, buf, rejected: Vec::new(), alive: true };
        if player.conn.send(&welcome).is_err() {
            player.alive = false;
        }
        let slot = &mut self.sides[side_idx(side)];
        slot.player = Some(player);
        slot.stats.name = name;
    }

    /// 启动一个指挥官进程（`sh -c cmd`，带 P571_ADDR / P571_SIDE），等它连入后坐到 `side`。
    /// 若该方已有进程，先关掉旧的（用于对局中途更换流派）。
    pub fn launch(&mut self, side: Faction, cmd: &str, timeout: Duration) -> io::Result<String> {
        let i = side_idx(side);
        if let Some(mut old) = self.sides[i].child.take() {
            let _ = old.kill();
            let _ = old.wait();
        }
        self.sides[i].player = None;
        let side_s = if side == Faction::Blue { "blue" } else { "red" };
        let child = Command::new("sh").arg("-c").arg(cmd).env("P571_ADDR", self.addr()).env("P571_SIDE", side_s).spawn()?;
        let pid = child.id();
        self.sides[i].child = Some(child);
        let (conn, buf, name, _) = self.accept_one(timeout)?;
        let opponent = self.sides[1 - i].stats.name.clone();
        self.seat(side, conn, buf, name.clone(), opponent);
        if self.pacing == Pacing::Realtime && self.started {
            self.send_observe(i);
        }
        Ok(format!("{name}（进程 {pid}）"))
    }

    /// 该方改为本地指挥（网页玩家）：不收发消息，命令由调用方直接改世界。
    pub fn set_local(&mut self, side: Faction, name: &str) {
        let i = side_idx(side);
        if let Some(mut old) = self.sides[i].child.take() {
            let _ = old.kill();
            let _ = old.wait();
        }
        self.sides[i].player = None;
        self.sides[i].stats.name = name.to_string();
    }

    pub fn is_over(&self) -> bool {
        self.world.winner.is_some() || self.world.tick >= self.max_ticks
    }

    fn send_observe(&mut self, k: usize) {
        let side = if k == 0 { Faction::Blue } else { Faction::Red };
        let slot = &mut self.sides[k];
        if let Some(p) = slot.player.as_mut() {
            if p.alive {
                // 对方还没读完上一份就跳过，这时也不清空 rejected，留到下一份局面里再告诉它
                if !p.conn.try_flush().unwrap_or(false) {
                    slot.stats.skipped_observations += 1;
                    return;
                }
                let obs = observe(&self.world, side, std::mem::take(&mut p.rejected));
                match p.conn.send_nonblocking(&ServerMsg::Observe(obs)) {
                    Ok(true) => {}
                    Ok(false) => slot.stats.skipped_observations += 1,
                    Err(_) => p.alive = false,
                }
            }
        }
    }

    /// 实时模式：发出第一份局面，让指挥官提前开始思考。
    pub fn start(&mut self) {
        if self.pacing == Pacing::Realtime && !self.started {
            self.started = true;
            for k in 0..2 {
                self.send_observe(k);
            }
        }
    }

    /// 实时推进一回合：执行已经送到的全部命令（按到达顺序，后到的覆盖先到的）→ 推进 → 立即发出新局面。
    fn round_realtime(&mut self) {
        self.start();
        let sides = [Faction::Blue, Faction::Red];
        let t0 = Instant::now();
        let mut batches: [Vec<(i32, Vec<Order>)>; 2] = [Vec::new(), Vec::new()];
        for k in 0..2 {
            let Some(p) = self.sides[k].player.as_mut() else { continue };
            if !p.alive {
                continue;
            }
            match p.conn.drain_lines(&mut p.buf) {
                Ok(lines) => {
                    for line in lines {
                        match serde_json::from_str::<ClientMsg>(&line) {
                            Ok(ClientMsg::Orders { tick, orders }) => batches[k].push((tick, orders)),
                            Ok(_) => {}
                            Err(e) => p.rejected.push(format!("无法解析的消息：{e}")),
                        }
                    }
                }
                Err(_) => p.alive = false,
            }
        }
        let t1 = Instant::now();
        for k in 0..2 {
            if batches[k].is_empty() && self.sides[k].player.is_some() {
                self.sides[k].stats.timeouts += 1; // 这一回合没有送到任何命令
            }
            for (tick, orders) in std::mem::take(&mut batches[k]) {
                let lag = (self.world.tick - tick).max(0);
                let st = &mut self.sides[k].stats;
                st.batches += 1;
                st.lag_sum += lag as i64;
                st.lag_max = st.lag_max.max(lag);
                st.orders += orders.len();
                let rej = self.world.apply_orders(sides[k], &orders);
                self.sides[k].stats.rejected += rej.len();
                if let Some(p) = self.sides[k].player.as_mut() {
                    p.rejected.extend(rej);
                }
            }
        }
        let t2 = Instant::now();
        self.world.advance();
        let t3 = Instant::now();
        if self.is_over() {
            self.finish();
        } else {
            for k in 0..2 {
                self.send_observe(k);
            }
        }
        let t4 = Instant::now();
        self.timing.rounds += 1;
        self.timing.wait_ns += (t1 - t0).as_nanos();
        self.timing.apply_ns += (t2 - t1).as_nanos();
        self.timing.advance_ns += (t3 - t2).as_nanos();
        self.timing.observe_ns += (t4 - t3).as_nanos();
    }

    /// 推进一回合：同时向外部指挥官发局面 → 共享截止时间收命令 → 执行 → 推进。结束时通知双方。
    pub fn round(&mut self) {
        if self.is_over() {
            self.finish();
            return;
        }
        if self.pacing == Pacing::Realtime {
            self.round_realtime();
            return;
        }
        let sides = [Faction::Blue, Faction::Red];
        let t0 = Instant::now();
        for k in 0..2 {
            if let Some(p) = self.sides[k].player.as_mut() {
                if !p.alive {
                    continue;
                }
                let obs = observe(&self.world, sides[k], std::mem::take(&mut p.rejected));
                if p.conn.send(&ServerMsg::Observe(obs)).is_err() {
                    p.alive = false;
                }
            }
        }
        let t1 = Instant::now();
        let deadline = Instant::now() + self.order_timeout;
        let mut got: [Option<Vec<Order>>; 2] = [None, None];
        for k in 0..2 {
            let tick = self.world.tick;
            let slot = &mut self.sides[k];
            let Some(p) = slot.player.as_mut() else { continue };
            if !p.alive {
                continue;
            }
            loop {
                match p.conn.recv_line(&mut p.buf, deadline) {
                    Ok(Some(line)) => match serde_json::from_str::<ClientMsg>(&line) {
                        Ok(ClientMsg::Orders { tick: t, orders }) if t == tick => {
                            got[k] = Some(orders);
                            break;
                        }
                        Ok(_) => continue, // 迟到的旧回合命令或多余的 hello，丢弃
                        Err(e) => {
                            p.rejected.push(format!("无法解析的消息：{e}"));
                            continue;
                        }
                    },
                    Ok(None) => {
                        slot.stats.timeouts += 1;
                        break;
                    }
                    Err(_) => {
                        p.alive = false;
                        break;
                    }
                }
            }
        }
        let t2 = Instant::now();
        for k in 0..2 {
            if let Some(orders) = &got[k] {
                self.sides[k].stats.orders += orders.len();
                let rej = self.world.apply_orders(sides[k], orders);
                self.sides[k].stats.rejected += rej.len();
                if let Some(p) = self.sides[k].player.as_mut() {
                    p.rejected.extend(rej);
                }
            }
        }
        let t3 = Instant::now();
        self.world.advance();
        let t4 = Instant::now();
        self.timing.rounds += 1;
        self.timing.observe_ns += (t1 - t0).as_nanos();
        self.timing.wait_ns += (t2 - t1).as_nanos();
        self.timing.apply_ns += (t3 - t2).as_nanos();
        self.timing.advance_ns += (t4 - t3).as_nanos();
        if self.is_over() {
            self.finish();
        }
    }

    fn reason(&self) -> String {
        if self.world.winner.is_some() {
            self.world.win_reason.clone()
        } else {
            format!("达到回合上限 {}，未分胜负", self.max_ticks)
        }
    }

    fn finish(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        let msg = ServerMsg::End { tick: self.world.tick, winner: self.world.winner, reason: self.reason() };
        for slot in self.sides.iter_mut() {
            if let Some(p) = slot.player.as_mut() {
                if p.alive {
                    let _ = p.conn.send(&msg);
                }
            }
        }
    }

    pub fn summary(&self) -> MatchSummary {
        MatchSummary {
            tick: self.world.tick,
            winner: self.world.winner,
            reason: self.reason(),
            blue: self.sides[0].stats.clone(),
            red: self.sides[1].stats.clone(),
            blue_left: self.world.units.iter().filter(|u| u.faction == Faction::Blue).count(),
            red_left: self.world.units.iter().filter(|u| u.faction == Faction::Red).count(),
            timing: self.timing.clone(),
        }
    }

    /// 等待自己启动的指挥官进程退出（命令行用，避免留下僵尸进程）。
    pub fn wait_children(&mut self) {
        for slot in self.sides.iter_mut() {
            if let Some(mut c) = slot.child.take() {
                let _ = c.wait();
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.finish();
        for slot in self.sides.iter_mut() {
            slot.player = None; // 关闭连接，进程读到 EOF 后自行退出
            if let Some(mut c) = slot.child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

/// 命令行对战：等两名指挥官连入（尊重各自要求的阵营，冲突时按连入顺序补位）→ 逐回合推进到结束。
pub fn run_match(listener: TcpListener, cfg: &MatchConfig) -> io::Result<MatchSummary> {
    let (s1, s2) = cfg.seed.unwrap_or_else(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(571);
        (t, t.rotate_left(17) ^ 0x571)
    });
    let mut world = World::new_scaled_seeded(GameMode::Ext, Doctrine::Balanced, Doctrine::Balanced, cfg.units_per_side, s1, s2);
    world.mode = GameMode::Ext;
    let mut sess = Session::new(world, listener, cfg.order_timeout, cfg.max_ticks);

    let deadline = Instant::now() + cfg.connect_timeout;
    let first = sess.accept_one(deadline.saturating_duration_since(Instant::now()))?;
    let second = sess.accept_one(deadline.saturating_duration_since(Instant::now()))?;
    let first_blue = match (first.3, second.3) {
        (Some(Faction::Red), _) => false,
        (f, Some(Faction::Blue)) if f != Some(Faction::Blue) => false,
        _ => true,
    };
    let (b, r) = if first_blue { (first, second) } else { (second, first) };
    let (bname, rname) = (b.2.clone(), r.2.clone());
    sess.seat(Faction::Blue, b.0, b.1, bname.clone(), rname.clone());
    sess.seat(Faction::Red, r.0, r.1, rname, bname);

    if let Some(ms) = cfg.tick_ms {
        sess.pacing = Pacing::Realtime;
        sess.start();
        let interval = Duration::from_millis(ms);
        let mut next = Instant::now() + interval;
        while !sess.is_over() {
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            }
            next += interval;
            sess.round();
        }
    } else {
        while !sess.is_over() {
            sess.round();
        }
    }
    sess.finish();
    Ok(sess.summary())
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
        let mut msg = serde_json::from_str::<ServerMsg>(&line);
        // 实时模式下若积压了多份局面，直接跳到最新的一份（过时的局面没必要再算）
        if matches!(msg, Ok(ServerMsg::Observe(_))) {
            for newer in conn.drain_lines(&mut buf)? {
                if let Ok(m) = serde_json::from_str::<ServerMsg>(&newer) {
                    let is_end = matches!(m, ServerMsg::End { .. });
                    msg = Ok(m);
                    if is_end {
                        break;
                    }
                }
            }
        }
        match msg {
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

