//! 对战服务器（`p571-server`）：部署在公网服务器上的“匹配器 + 后台”。
//!
//! - 对战端口（默认 5710）：指挥官按 `docs/protocol.md` 的协议连入，hello 里可带 `room`（进指定房间）、
//!   `vs`（新开房间并请服务器派自带 AI 当对手）、`size`（每方连数）。不带 room 就自动配对：
//!   进一个正在等人的公开房间，没有就新开一个等别人来。每个房间一条线程，凑齐两方就开打，实时推进。
//! - 后台端口（默认 571）：HTTP。`/` 是监控页面（TypeScript 写的单页，编译产物嵌在程序里），
//!   `/api/status` 返回 JSON：本机 CPU / 内存 / 网络、对战服务器每帧耗时与可靠性统计、各房间概况（谁打谁、第几回合）。
//!   设置了密码时用 HTTP Basic 认证（用户名 admin）。
//!
//! 只用标准库实现网络与 HTTP，不引入额外依赖；本机指标读 Linux 的 /proc，其他系统上显示为 0。

use crate::arena::{brain_by_id, bot_path, builtin_ai_name, ClientMsg, Conn, ServerMsg, Session};
use crate::engine::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 游戏本体每回合的耗时预算（毫秒）：超过就记一次“超预算帧”。
pub const FRAME_BUDGET_MS: f64 = 10.0;
/// 后台曲线保留的采样点数（每秒一个）。
const HISTORY_SAMPLES: usize = 600;
/// 已结束的对局保留多少条。
const FINISHED_KEEP: usize = 100;
/// 每帧耗时统计窗口（秒）。
const FRAME_WINDOW_SECS: u64 = 60;
/// 对局中一方断线超过这么多秒判负。
const DISCONNECT_GRACE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub game_addr: String,
    pub admin_addr: String,
    pub tick_ms: u64,
    pub max_ticks: i32,
    pub default_size: i32,
    pub max_size: i32,
    pub max_rooms: usize,
    /// 房间等对手的时限（秒）。
    pub wait_secs: u64,
    /// 后台密码（HTTP Basic，用户名 admin）；None 表示不设密码。
    pub admin_password: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            game_addr: "0.0.0.0:5710".into(),
            admin_addr: "0.0.0.0:571".into(),
            tick_ms: 200,
            max_ticks: 3000,
            default_size: 100,
            max_size: 250,
            max_rooms: 6,
            wait_secs: 600,
            admin_password: None,
        }
    }
}

// ---------------------------------------------------------------- 后台数据

/// 一个房间的概况（不含局面细节）。
#[derive(Clone, Debug, Serialize, Default)]
pub struct RoomInfo {
    pub name: String,
    /// waiting / playing / finished
    pub state: &'static str,
    pub blue: String,
    pub red: String,
    pub blue_online: bool,
    pub red_online: bool,
    /// 服务器派出的自带 AI（ID），没有为 None。
    pub vs_ai: Option<String>,
    pub size: i32,
    pub tick: i32,
    pub max_ticks: i32,
    pub blue_left: usize,
    pub red_left: usize,
    pub winner: Option<String>,
    pub reason: String,
    pub created: u64,
    pub started: u64,
    pub finished: u64,
    /// 本房间每帧（游戏本体一回合）耗时：最近一帧 / 最近 60 秒 P95 / 整局最大（毫秒）。
    pub frame_last_ms: f64,
    pub frame_p95_ms: f64,
    pub frame_max_ms: f64,
    /// 超过 10 ms 预算的帧数、比预定时刻晚了半个回合以上才开始的帧数。
    pub over_budget: u64,
    pub late: u64,
}

/// 每秒一个的本机与服务器采样点。
#[derive(Clone, Debug, Serialize, Default)]
pub struct Sample {
    pub t: u64,
    /// 整机 CPU 占用（%）、本进程 CPU 占用（占整机的 %）。
    pub cpu: f64,
    pub proc_cpu: f64,
    pub load1: f64,
    pub mem_total_mb: f64,
    pub mem_used_mb: f64,
    /// 本进程常驻内存（MB）。
    pub rss_mb: f64,
    /// 整机网卡收 / 发（KB/s，不含回环）。
    pub rx_kbs: f64,
    pub tx_kbs: f64,
    pub rooms_playing: usize,
    pub players: usize,
    /// 这一秒内所有房间的帧数、帧耗时 P95 与最大值（毫秒）。
    pub frames: u64,
    pub frame_p95_ms: f64,
    pub frame_max_ms: f64,
}

#[derive(Serialize)]
struct Status<'a> {
    version: &'static str,
    uptime_s: u64,
    game_addr: &'a str,
    tick_ms: u64,
    max_rooms: usize,
    frame_budget_ms: f64,
    cores: usize,
    now: Sample,
    history: Vec<Sample>,
    matcher: MatcherStats,
    rooms: Vec<RoomInfo>,
    finished: Vec<RoomInfo>,
}

#[derive(Serialize, Default, Clone)]
struct MatcherStats {
    rooms_playing: usize,
    rooms_waiting: usize,
    players_online: usize,
    matches_total: u64,
    connections_total: u64,
    rejected_total: u64,
    frames_total: u64,
    over_budget_total: u64,
    late_total: u64,
    /// 最近 60 秒所有房间的帧耗时分位数（毫秒）
    frame_p50_ms: f64,
    frame_p95_ms: f64,
    frame_p99_ms: f64,
    frame_max_ms: f64,
}

struct RoomEntry {
    info: Arc<Mutex<RoomInfo>>,
    tx: mpsc::Sender<Joiner>,
    seats: usize,
    /// 自动配对开的房间（别人不带房间名也能进来）。
    public: bool,
}

#[derive(Default)]
struct Lobby {
    rooms: BTreeMap<String, RoomEntry>,
    finished: VecDeque<RoomInfo>,
    next_id: u64,
}

struct Shared {
    cfg: ServerConfig,
    lobby: Mutex<Lobby>,
    /// 最近 60 秒所有房间的帧：(时刻, 耗时毫秒)
    frames: Mutex<VecDeque<(Instant, f64)>>,
    history: Mutex<VecDeque<Sample>>,
    started: Instant,
    game_port: u16,
    matches_total: AtomicU64,
    connections_total: AtomicU64,
    rejected_total: AtomicU64,
    frames_total: AtomicU64,
    over_budget_total: AtomicU64,
    late_total: AtomicU64,
    http_active: AtomicUsize,
}

/// 等着进房间的指挥官。
struct Joiner {
    conn: Conn,
    leftover: Vec<u8>,
    name: String,
    side: Option<Faction>,
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn percentile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * q).round() as usize]
}

// ---------------------------------------------------------------- 入口

/// 启动对战服务器：阻塞运行。
pub fn run_server(cfg: ServerConfig) -> io::Result<()> {
    let game = TcpListener::bind(&cfg.game_addr)?;
    let admin = TcpListener::bind(&cfg.admin_addr)?;
    let game_port = game.local_addr()?.port();
    eprintln!("[p571-server] 对战端口 {}，后台 http://{}（{}）", game.local_addr()?, admin.local_addr()?, if cfg.admin_password.is_some() { "需要密码，用户名 admin" } else { "未设密码" });
    let shared = Arc::new(Shared {
        cfg,
        lobby: Mutex::new(Lobby::default()),
        frames: Mutex::new(VecDeque::new()),
        history: Mutex::new(VecDeque::new()),
        started: Instant::now(),
        game_port,
        matches_total: AtomicU64::new(0),
        connections_total: AtomicU64::new(0),
        rejected_total: AtomicU64::new(0),
        frames_total: AtomicU64::new(0),
        over_budget_total: AtomicU64::new(0),
        late_total: AtomicU64::new(0),
        http_active: AtomicUsize::new(0),
    });
    {
        let s = shared.clone();
        std::thread::Builder::new().name("monitor".into()).spawn(move || monitor_loop(s))?;
    }
    {
        let s = shared.clone();
        std::thread::Builder::new().name("admin".into()).spawn(move || admin_loop(s, admin))?;
    }
    for stream in game.incoming() {
        let Ok(stream) = stream else { continue };
        shared.connections_total.fetch_add(1, Ordering::Relaxed);
        let s = shared.clone();
        let _ = std::thread::Builder::new().name("handshake".into()).spawn(move || {
            if let Err(e) = handshake(&s, stream) {
                eprintln!("[p571-server] 连接握手失败：{e}");
            }
        });
    }
    Ok(())
}

// ---------------------------------------------------------------- 匹配

fn reject(mut conn: Conn, reason: &str) {
    let _ = conn.send(&ServerMsg::End { tick: 0, winner: None, reason: reason.to_string() });
}

fn handshake(s: &Arc<Shared>, stream: TcpStream) -> io::Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut conn = Conn::new(stream)?;
    let mut buf = Vec::new();
    let line = conn.recv_line(&mut buf, Instant::now() + Duration::from_secs(10))?;
    conn.reader.get_ref().set_read_timeout(None)?;
    let Some(msg) = line.and_then(|l| serde_json::from_str::<ClientMsg>(&l).ok()) else {
        s.rejected_total.fetch_add(1, Ordering::Relaxed);
        reject(conn, "第一条消息必须是 hello（见 docs/protocol.md）");
        return Ok(());
    };
    let ClientMsg::Hello { name, side, room, vs, size } = msg else {
        s.rejected_total.fetch_add(1, Ordering::Relaxed);
        reject(conn, "对战服务器暂不支持观战；后台请看 HTTP 监控页");
        return Ok(());
    };
    let name: String = name.chars().filter(|c| !c.is_control()).take(32).collect();
    let name = if name.trim().is_empty() { "无名指挥官".to_string() } else { name };
    match route(s, room, vs, size, side) {
        Ok(tx) => {
            let _ = tx.send(Joiner { conn, leftover: buf, name, side });
        }
        Err(reason) => {
            s.rejected_total.fetch_add(1, Ordering::Relaxed);
            reject(conn, &reason);
        }
    }
    Ok(())
}

fn clean_room_name(r: &str) -> Option<String> {
    let n: String = r.trim().chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.')).take(32).collect();
    (!n.is_empty()).then_some(n)
}

/// 决定进哪个房间（必要时新开）；返回该房间的信箱。
fn route(s: &Arc<Shared>, room: Option<String>, vs: Option<String>, size: Option<i32>, side: Option<Faction>) -> Result<mpsc::Sender<Joiner>, String> {
    let mut lobby = s.lobby.lock().unwrap();
    let wanted = match room {
        Some(r) => Some(clean_room_name(&r).ok_or("房间名只能用字母、数字、汉字和 - _ .")?),
        None => None,
    };
    if let Some(name) = &wanted {
        if let Some(e) = lobby.rooms.get_mut(name) {
            if e.seats >= 2 {
                return Err(format!("房间 {name} 已满"));
            }
            e.seats += 1;
            return Ok(e.tx.clone());
        }
    } else if vs.is_none() {
        // 自动配对：进一个正在等人的公开房间
        if let Some(e) = lobby.rooms.values_mut().find(|e| e.public && e.seats == 1) {
            e.seats += 1;
            return Ok(e.tx.clone());
        }
    }
    // 新开房间
    if lobby.rooms.len() >= s.cfg.max_rooms {
        return Err(format!("服务器房间数已达上限 {}，请稍后再试", s.cfg.max_rooms));
    }
    let vs_ai = match vs {
        Some(id) => {
            if brain_by_id(&id).is_none() {
                return Err(format!("未知 AI {id}，可选 easy / medium / hard"));
            }
            Some(id)
        }
        None => None,
    };
    let public = wanted.is_none() && vs_ai.is_none();
    lobby.next_id += 1;
    let name = wanted.unwrap_or_else(|| format!("room-{}", lobby.next_id));
    let size = size.unwrap_or(s.cfg.default_size).clamp(50, s.cfg.max_size.max(50));
    let info = Arc::new(Mutex::new(RoomInfo {
        name: name.clone(),
        state: "waiting",
        vs_ai: vs_ai.clone(),
        size,
        max_ticks: s.cfg.max_ticks,
        created: unix_now(),
        ..Default::default()
    }));
    let (tx, rx) = mpsc::channel();
    lobby.rooms.insert(name.clone(), RoomEntry { info: info.clone(), tx: tx.clone(), seats: 1, public }); // 自带 AI 连进来时再占第二个座位
    drop(lobby);
    // 请服务器派的 AI：本机启动一个 p571-bot，连回本服务器、指定进这个房间
    let bot = match &vs_ai {
        Some(id) => match spawn_bot(s, &name, id, side.map(|f| f.enemy()).unwrap_or(Faction::Red)) {
            Ok(c) => Some(c),
            Err(e) => {
                s.lobby.lock().unwrap().rooms.remove(&name);
                return Err(format!("启动自带 AI 失败：{e}"));
            }
        },
        None => None,
    };
    let s2 = s.clone();
    std::thread::Builder::new()
        .name(format!("room {name}"))
        .spawn(move || run_room(s2, name, info, rx, size, bot))
        .map_err(|e| e.to_string())?;
    Ok(tx)
}

fn spawn_bot(s: &Shared, room: &str, ai: &str, side: Faction) -> io::Result<Child> {
    let name = format!("服务器AI·{}", builtin_ai_name(ai).unwrap_or(ai));
    Command::new(bot_path()?)
        .args(["--doctrine", ai, "--name", &name])
        .env("P571_ADDR", format!("127.0.0.1:{}", s.game_port))
        .env("P571_ROOM", room)
        .env("P571_SIDE", if side == Faction::Blue { "blue" } else { "red" })
        .spawn()
}

/// 等房间里的连接是否已经断开（不消耗数据）。
fn hung_up(conn: &Conn) -> bool {
    let sock = conn.reader.get_ref();
    if sock.set_nonblocking(true).is_err() {
        return true;
    }
    let mut b = [0u8; 1];
    let gone = match sock.peek(&mut b) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => e.kind() != io::ErrorKind::WouldBlock,
    };
    let _ = sock.set_nonblocking(false);
    gone
}

fn run_room(s: Arc<Shared>, name: String, info: Arc<Mutex<RoomInfo>>, rx: mpsc::Receiver<Joiner>, size: i32, mut bot: Option<Child>) {
    let finish_room = |s: &Shared, info: &Arc<Mutex<RoomInfo>>| {
        let mut lobby = s.lobby.lock().unwrap();
        lobby.rooms.remove(&name);
        let snapshot = info.lock().unwrap().clone();
        lobby.finished.push_front(snapshot);
        lobby.finished.truncate(FINISHED_KEEP);
    };

    // ---- 等对手
    let deadline = Instant::now() + Duration::from_secs(s.cfg.wait_secs);
    let mut joined: Vec<Joiner> = Vec::new();
    while joined.len() < 2 {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(j) => {
                let mut i = info.lock().unwrap();
                if i.blue.is_empty() { i.blue = j.name.clone() } else { i.red = j.name.clone() }
                drop(i);
                joined.push(j);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        // 等人时有人走了：空出座位
        let before = joined.len();
        joined.retain(|j| !hung_up(&j.conn));
        if joined.len() < before {
            let mut lobby = s.lobby.lock().unwrap();
            if let Some(e) = lobby.rooms.get_mut(&name) {
                e.seats -= before - joined.len();
            }
            let mut i = info.lock().unwrap();
            i.blue = joined.first().map(|j| j.name.clone()).unwrap_or_default();
            i.red.clear();
        }
        // 请了自带 AI 的房间，开房的人走了就直接关掉
        let creator_left = bot.is_some() && joined.len() < before;
        let empty = creator_left || joined.is_empty() && s.lobby.lock().unwrap().rooms.get(&name).is_none_or(|e| e.seats == 0);
        if Instant::now() >= deadline || empty {
            for j in joined.drain(..) {
                reject(j.conn, "等待对手超时，房间已关闭");
            }
            if let Some(mut b) = bot.take() {
                let _ = b.kill();
                let _ = b.wait();
            }
            info.lock().unwrap().reason = if empty { "等人时都离开了".into() } else { "等待对手超时".into() };
            info.lock().unwrap().state = "finished";
            info.lock().unwrap().finished = unix_now();
            finish_room(&s, &info);
            return;
        }
    }
    drop(rx);

    // ---- 分阵营：尊重各自要求，冲突时先到的优先
    let second = joined.pop().unwrap();
    let first = joined.pop().unwrap();
    let first_blue = match (first.side, second.side) {
        (Some(Faction::Red), _) => false,
        (f, Some(Faction::Blue)) if f != Some(Faction::Blue) => false,
        _ => true,
    };
    let (b, r) = if first_blue { (first, second) } else { (second, first) };
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(571);
    let world = World::new_scaled_seeded(GameMode::Ext, Doctrine::Balanced, Doctrine::Balanced, size, t, t.rotate_left(17) ^ 0x571);
    let mut sess = Session::detached(world, s.cfg.tick_ms, s.cfg.max_ticks);
    let mut end_note: Option<String> = None;
    let (bn, rn) = (b.name.clone(), r.name.clone());
    let ok = sess.seat(Faction::Blue, b.conn, b.leftover, bn.clone(), rn.clone()).is_ok() && sess.seat(Faction::Red, r.conn, r.leftover, rn.clone(), bn.clone()).is_ok();
    {
        let mut i = info.lock().unwrap();
        i.blue = bn;
        i.red = rn;
        i.state = "playing";
        i.started = unix_now();
    }
    if !ok {
        end_note = Some("开局时有一方连接失败".into());
        sess.max_ticks = 0;
    }

    // ---- 实时推进
    sess.start();
    let interval = Duration::from_millis(s.cfg.tick_ms);
    let mut next = Instant::now() + interval;
    let mut gone_since: [Option<Instant>; 2] = [None, None];
    let mut room_frames: VecDeque<(Instant, f64)> = VecDeque::new();
    let (mut over, mut late, mut fmax) = (0u64, 0u64, 0.0f64);
    while !sess.is_over() {
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        }
        let begin = Instant::now();
        let lateness = begin.saturating_duration_since(next);
        next += interval;
        if lateness > interval / 2 {
            late += 1;
            s.late_total.fetch_add(1, Ordering::Relaxed);
            // 落后太多就不追了（避免连推多帧），从现在重新排
            if lateness > interval * 4 {
                next = begin + interval;
            }
        }
        // 断线：一方断线超过 DISCONNECT_GRACE 判负；双方都断线超过 5 秒判平
        let online = [sess.side_connected(Faction::Blue), sess.side_connected(Faction::Red)];
        for k in 0..2 {
            gone_since[k] = if online[k] { None } else { gone_since[k].or(Some(begin)) };
        }
        let both = gone_since.iter().all(|g| g.is_some_and(|t| begin - t > Duration::from_secs(5)));
        if both {
            end_note = Some("双方都断线，对局作废".into());
            sess.max_ticks = sess.world.tick;
        } else {
            for (k, f) in [Faction::Blue, Faction::Red].into_iter().enumerate() {
                if gone_since[k].is_some_and(|t| begin - t > DISCONNECT_GRACE) && sess.world.winner.is_none() {
                    sess.world.winner = Some(f.enemy());
                    sess.world.win_reason = format!("{}方（{}）断线超过 {} 秒，判负", if k == 0 { "蓝" } else { "红" }, sess.side_name(f), DISCONNECT_GRACE.as_secs());
                }
            }
        }
        sess.round();
        let ms = sess.timing.engine_ns.last().map(|&n| n as f64 / 1e6).unwrap_or(0.0);
        // 每帧记录只留最近 1 万帧，避免长局占内存
        if sess.timing.engine_ns.len() > 10_000 {
            sess.timing.engine_ns.drain(..5_000);
        }
        if ms > FRAME_BUDGET_MS {
            over += 1;
            s.over_budget_total.fetch_add(1, Ordering::Relaxed);
        }
        fmax = fmax.max(ms);
        s.frames_total.fetch_add(1, Ordering::Relaxed);
        s.frames.lock().unwrap().push_back((begin, ms));
        room_frames.push_back((begin, ms));
        while room_frames.front().is_some_and(|f| begin - f.0 > Duration::from_secs(FRAME_WINDOW_SECS)) {
            room_frames.pop_front();
        }
        let mut v: Vec<f64> = room_frames.iter().map(|f| f.1).collect();
        let p95 = percentile(&mut v, 0.95);
        let w = &sess.world;
        let mut i = info.lock().unwrap();
        i.tick = w.tick;
        i.blue_left = w.units.iter().filter(|u| u.faction == Faction::Blue && u.strength > 0.0).count();
        i.red_left = w.units.iter().filter(|u| u.faction == Faction::Red && u.strength > 0.0).count();
        i.blue_online = online[0];
        i.red_online = online[1];
        i.frame_last_ms = ms;
        i.frame_p95_ms = p95;
        i.frame_max_ms = fmax;
        i.over_budget = over;
        i.late = late;
    }
    sess.finish();
    let sum = sess.summary();
    {
        let mut i = info.lock().unwrap();
        i.state = "finished";
        i.finished = unix_now();
        i.tick = sum.tick;
        i.blue_left = sum.blue_left;
        i.red_left = sum.red_left;
        i.winner = sum.winner.map(|f| if f == Faction::Blue { format!("蓝方 {}", sum.blue.name) } else { format!("红方 {}", sum.red.name) });
        i.reason = end_note.unwrap_or(sum.reason.clone());
        i.blue_online = false;
        i.red_online = false;
    }
    drop(sess); // 关掉两边连接（先把结束消息送完）
    if let Some(mut b) = bot.take() {
        // 自带 AI 收到结束消息会自己退出；稍等一下再收尸
        for _ in 0..20 {
            if matches!(b.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = b.kill();
        let _ = b.wait();
    }
    s.matches_total.fetch_add(1, Ordering::Relaxed);
    finish_room(&s, &info);
}

// ---------------------------------------------------------------- 本机监控（Linux /proc）

#[derive(Default)]
struct ProcCounters {
    cpu_total: u64,
    cpu_idle: u64,
    proc_ticks: u64,
    rx: u64,
    tx: u64,
    at: Option<Instant>,
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn read_counters() -> ProcCounters {
    let mut c = ProcCounters { at: Some(Instant::now()), ..Default::default() };
    if let Some(line) = read("/proc/stat").lines().next() {
        let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        if v.len() >= 5 {
            c.cpu_total = v.iter().take(8).sum();
            c.cpu_idle = v[3] + v[4];
        }
    }
    let st = read("/proc/self/stat");
    // 第 2 个字段（进程名）带括号且可能有空格，从最后一个 ')' 后面开始数
    if let Some(rest) = st.rsplit_once(')').map(|x| x.1) {
        let f: Vec<&str> = rest.split_whitespace().collect();
        // rest 从第 3 个字段开始；utime / stime 是第 14、15 个字段
        if f.len() > 13 {
            c.proc_ticks = f[11].parse::<u64>().unwrap_or(0) + f[12].parse::<u64>().unwrap_or(0);
        }
    }
    for line in read("/proc/net/dev").lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        if iface.trim() == "lo" {
            continue;
        }
        let v: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if v.len() >= 9 {
            c.rx += v[0];
            c.tx += v[8];
        }
    }
    c
}

fn meminfo_mb(key: &str, text: &str) -> f64 {
    text.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0) / 1024.0
}

fn monitor_loop(s: Arc<Shared>) {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    let mut prev = read_counters();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let cur = read_counters();
        let dt = cur.at.zip(prev.at).map(|(a, b)| (a - b).as_secs_f64()).unwrap_or(1.0).max(0.001);
        let dtot = cur.cpu_total.saturating_sub(prev.cpu_total) as f64;
        let didle = cur.cpu_idle.saturating_sub(prev.cpu_idle) as f64;
        let mem = read("/proc/meminfo");
        let total = meminfo_mb("MemTotal:", &mem);
        let avail = meminfo_mb("MemAvailable:", &mem);
        let status = read("/proc/self/status");
        let rss = meminfo_mb("VmRSS:", &status);
        let load1 = read("/proc/loadavg").split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
        // 最近 1 秒的帧
        let now = Instant::now();
        let (frames, p95, fmax) = {
            let mut f = s.frames.lock().unwrap();
            while f.front().is_some_and(|x| now - x.0 > Duration::from_secs(FRAME_WINDOW_SECS)) {
                f.pop_front();
            }
            let mut last: Vec<f64> = f.iter().filter(|x| now - x.0 <= Duration::from_secs(1)).map(|x| x.1).collect();
            let n = last.len() as u64;
            let mx = last.iter().copied().fold(0.0, f64::max);
            (n, percentile(&mut last, 0.95), mx)
        };
        let (rooms_playing, players) = {
            let lobby = s.lobby.lock().unwrap();
            let infos: Vec<RoomInfo> = lobby.rooms.values().map(|e| e.info.lock().unwrap().clone()).collect();
            (infos.iter().filter(|i| i.state == "playing").count(), infos.iter().map(players_in).sum())
        };
        let sample = Sample {
            t: unix_now(),
            cpu: if dtot > 0.0 { 100.0 * (1.0 - didle / dtot) } else { 0.0 },
            // 时钟滴答按 100 Hz（Linux 默认 USER_HZ）
            proc_cpu: 100.0 * cur.proc_ticks.saturating_sub(prev.proc_ticks) as f64 / 100.0 / dt / cores,
            load1,
            mem_total_mb: total,
            mem_used_mb: (total - avail).max(0.0),
            rss_mb: rss,
            rx_kbs: cur.rx.saturating_sub(prev.rx) as f64 / 1024.0 / dt,
            tx_kbs: cur.tx.saturating_sub(prev.tx) as f64 / 1024.0 / dt,
            rooms_playing,
            players,
            frames,
            frame_p95_ms: p95,
            frame_max_ms: fmax,
        };
        let mut h = s.history.lock().unwrap();
        h.push_back(sample);
        while h.len() > HISTORY_SAMPLES {
            h.pop_front();
        }
        drop(h);
        prev = cur;
    }
}

fn players_in(i: &RoomInfo) -> usize {
    match i.state {
        "playing" => i.blue_online as usize + i.red_online as usize,
        "waiting" => (!i.blue.is_empty()) as usize + (!i.red.is_empty()) as usize,
        _ => 0,
    }
}

fn status_json(s: &Shared) -> Vec<u8> {
    let (rooms, finished) = {
        let lobby = s.lobby.lock().unwrap();
        (lobby.rooms.values().map(|e| e.info.lock().unwrap().clone()).collect::<Vec<_>>(), lobby.finished.iter().take(30).cloned().collect::<Vec<_>>())
    };
    let mut window: Vec<f64> = s.frames.lock().unwrap().iter().map(|f| f.1).collect();
    let history: Vec<Sample> = s.history.lock().unwrap().iter().cloned().collect();
    let mut m = MatcherStats {
        rooms_playing: rooms.iter().filter(|r| r.state == "playing").count(),
        rooms_waiting: rooms.iter().filter(|r| r.state == "waiting").count(),
        players_online: rooms.iter().map(players_in).sum(),
        matches_total: s.matches_total.load(Ordering::Relaxed),
        connections_total: s.connections_total.load(Ordering::Relaxed),
        rejected_total: s.rejected_total.load(Ordering::Relaxed),
        frames_total: s.frames_total.load(Ordering::Relaxed),
        over_budget_total: s.over_budget_total.load(Ordering::Relaxed),
        late_total: s.late_total.load(Ordering::Relaxed),
        ..Default::default()
    };
    m.frame_max_ms = window.iter().copied().fold(0.0, f64::max);
    m.frame_p50_ms = percentile(&mut window, 0.5);
    m.frame_p95_ms = percentile(&mut window, 0.95);
    m.frame_p99_ms = percentile(&mut window, 0.99);
    let st = Status {
        version: env!("CARGO_PKG_VERSION"),
        uptime_s: s.started.elapsed().as_secs(),
        game_addr: &s.cfg.game_addr,
        tick_ms: s.cfg.tick_ms,
        max_rooms: s.cfg.max_rooms,
        frame_budget_ms: FRAME_BUDGET_MS,
        cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        now: history.last().cloned().unwrap_or_default(),
        history,
        matcher: m,
        rooms,
        finished,
    };
    serde_json::to_vec(&st).unwrap_or_default()
}

// ---------------------------------------------------------------- 后台 HTTP

const INDEX_HTML: &str = include_str!("../../web/admin/index.html");
const APP_JS: &str = include_str!("../../web/admin/dist/app.js");

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn admin_loop(s: Arc<Shared>, listener: TcpListener) {
    let expected = s.cfg.admin_password.as_ref().map(|p| format!("Basic {}", base64(format!("admin:{p}").as_bytes())));
    let expected = Arc::new(expected);
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if s.http_active.load(Ordering::Relaxed) >= 32 {
            continue; // 丢弃：并发太多
        }
        s.http_active.fetch_add(1, Ordering::Relaxed);
        let (s2, exp) = (s.clone(), expected.clone());
        let _ = std::thread::Builder::new().name("http".into()).spawn(move || {
            let _ = serve_http(&s2, stream, exp.as_deref());
            s2.http_active.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn serve_http(s: &Shared, mut stream: TcpStream, expected_auth: Option<&str>) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut req = Vec::new();
    let mut chunk = [0u8; 2048];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk)?;
        if n == 0 || req.len() > 16 * 1024 {
            return Ok(());
        }
        req.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&req);
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let headers: HashMap<String, String> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    let respond = |stream: &mut TcpStream, code: &str, ctype: &str, extra: &str, body: &[u8]| -> io::Result<()> {
        let head = format!("HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n{extra}\r\n", body.len());
        stream.write_all(head.as_bytes())?;
        stream.write_all(body)
    };
    if let Some(exp) = expected_auth {
        if headers.get("authorization").map(|v| v.as_str()) != Some(exp) {
            return respond(&mut stream, "401 Unauthorized", "text/plain; charset=utf-8", "WWW-Authenticate: Basic realm=\"p571\", charset=\"UTF-8\"\r\n", "需要登录（用户名 admin）".as_bytes());
        }
    }
    if method != "GET" && method != "HEAD" {
        return respond(&mut stream, "405 Method Not Allowed", "text/plain; charset=utf-8", "", b"GET only");
    }
    let path = path.split('?').next().unwrap_or("/");
    match path {
        "/" | "/index.html" => respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", INDEX_HTML.as_bytes()),
        "/app.js" => respond(&mut stream, "200 OK", "application/javascript; charset=utf-8", "", APP_JS.as_bytes()),
        "/api/status" => respond(&mut stream, "200 OK", "application/json; charset=utf-8", "", &status_json(s)),
        "/healthz" => respond(&mut stream, "200 OK", "text/plain", "", b"ok"),
        _ => respond(&mut stream, "404 Not Found", "text/plain; charset=utf-8", "", b"not found"),
    }
}

