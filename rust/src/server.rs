//! 对战服务器（`p571-server`）：部署在公网服务器上的“匹配器 + 后台”。
//!
//! 对战端口（默认 5710），同一个端口接三种连接（按第一条消息区分）：
//! - 指挥官 `hello`：可带 `room`（进指定房间）、`vs`（新开房间并请服务器派自带 AI 当对手）、`size`。
//!   不带 room 就自动配对：进一个正在等人的公开房间，没有就新开一个。这类房间凑齐两方自动开打。
//! - 大厅 `lobby`（桌面客户端）：每秒收到房间列表；可以建房（自己当房主）、改座位（等人 / 自带 AI）、开局、关房。
//!   房主建的房间要房主点“开始”才开打，开局时定速度。
//! - 观众 `watch`（带 `room`）：每回合收到完整局面；带房主密钥的观众可以调速、暂停。
//!
//! 后台端口（默认 5711）：HTTP。`/` 是监控页面（TypeScript 写的单页，编译产物嵌在程序里），
//! `/api/status` 返回 JSON：本机 CPU / 内存 / 网络、对战服务器每帧耗时与可靠性统计、各房间概况。
//!
//! 只用标准库实现网络与 HTTP，不引入额外依赖；本机指标读 Linux 的 /proc，其他系统上显示为 0。

use crate::arena::{brain_by_id, bot_path, builtin_ai_name, ClientMsg, Conn, Control, Remote, RoomInfo, ServerMsg, Session, WatchFrame};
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
/// 每回合间隔的允许范围（毫秒）。
pub const TICK_MS_MIN: u64 = 33;
pub const TICK_MS_MAX: u64 = 2000;
/// 对局结束后，房间还给观众留着看结果的时间。
const LINGER: Duration = Duration::from_secs(60);
const MAX_WATCHERS_PER_ROOM: usize = 16;
const MAX_LOBBIES: usize = 64;
/// 服务器派出的自带 AI 的名字前缀（玩家的名字不能用这个前缀）。
const BOT_PREFIX: &str = "服务器AI·";

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub game_addr: String,
    pub admin_addr: String,
    pub tick_ms: u64,
    pub max_ticks: i32,
    pub default_size: i32,
    pub max_size: i32,
    pub max_rooms: usize,
    /// 房间多久没动静就自动关闭（秒，默认 300）：等人 / 等开局时没人操作（入座、离座、改设置、开局），
    /// 或对局中双方都没下任何命令（含暂停着没人管）。
    pub wait_secs: u64,
    /// 后台密码（HTTP Basic，用户名 admin）；None 表示不设密码。
    pub admin_password: Option<String>,
    /// 每局结束后把复盘存到这个目录（后台 GET /replays 列出、GET /replays/<文件> 下载）；None 不存。
    pub replay_dir: Option<std::path::PathBuf>,
    /// 复盘目录最多留多少个文件（旧的先删）。
    pub replay_keep: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            game_addr: "0.0.0.0:5710".into(),
            admin_addr: "0.0.0.0:5711".into(),
            tick_ms: 200,
            max_ticks: crate::engine::MATCH_MAX_TICKS,
            default_size: 100,
            max_size: 250,
            max_rooms: 6,
            wait_secs: 300,
            admin_password: None,
            replay_dir: Some("replays".into()),
            replay_keep: 1000,
        }
    }
}

// ---------------------------------------------------------------- 后台数据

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
    watchers: usize,
    lobbies: usize,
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
    tx: mpsc::Sender<RoomEvent>,
    /// 自动配对的公开房间里已经占了几个座位（只有公开房间用它判断能否再进人）。
    seats: usize,
    /// 自动配对开的房间（别人不带房间名也能进来）。
    public: bool,
    /// 房主密钥；自动开的房间为空。
    key: String,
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
    lobbies: AtomicUsize,
}

/// 等着进房间的指挥官。
struct Joiner {
    conn: Conn,
    leftover: Vec<u8>,
    name: String,
    side: Option<Faction>,
}

/// 发给房间线程的事件。
enum RoomEvent {
    Join(Joiner),
    Watch { conn: Conn, leftover: Vec<u8>, owner: bool, side: Faction },
    Seat { side: Faction, ai: Option<String> },
    Start { tick_ms: Option<u64> },
    Config { size: Option<i32> },
    Close,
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

fn random_key() -> String {
    let mut b = [0u8; 12];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        b[..12].copy_from_slice(&t.to_le_bytes()[..12]);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn clamp_tick(ms: u64) -> u64 {
    ms.clamp(TICK_MS_MIN, TICK_MS_MAX)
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
        lobbies: AtomicUsize::new(0),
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
        let _ = std::thread::Builder::new().name("conn".into()).spawn(move || {
            if let Err(e) = handshake(&s, stream) {
                eprintln!("[p571-server] 连接握手失败：{e}");
            }
        });
    }
    Ok(())
}

// ---------------------------------------------------------------- 握手与匹配

fn reject(mut conn: Conn, reason: &str) {
    let _ = conn.send_server(&ServerMsg::End { tick: 0, winner: None, reason: reason.to_string() });
}

fn clean_name(name: &str, fallback: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(32).collect();
    let n = n.trim().trim_start_matches(BOT_PREFIX).to_string();
    if n.is_empty() { fallback.to_string() } else { n }
}

fn clean_room_name(r: &str) -> Option<String> {
    let n: String = r.trim().chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.')).take(32).collect();
    (!n.is_empty()).then_some(n)
}

fn handshake(s: &Arc<Shared>, stream: TcpStream) -> io::Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let local_bot = stream.peer_addr().map(|a| a.ip().is_loopback()).unwrap_or(false);
    let mut conn = Conn::new(stream)?;
    let mut buf = Vec::new();
    let msg = conn.recv_client(&mut buf, Instant::now() + Duration::from_secs(10)).ok().flatten();
    conn.reader.get_ref().set_read_timeout(None)?;
    let Some(msg) = msg else {
        s.rejected_total.fetch_add(1, Ordering::Relaxed);
        reject(conn, "第一条消息必须是 hello / lobby / watch（protobuf，见 docs/protocol.md）");
        return Ok(());
    };
    match msg {
        ClientMsg::Hello { name, side, room, vs, size } => {
            // 只有服务器自己在本机启动的 AI 可以用“服务器AI·”开头的名字
            let name = if local_bot && name.starts_with(BOT_PREFIX) { name } else { clean_name(&name, "无名指挥官") };
            match route(s, room, vs, size, side, &name) {
                Ok(tx) => {
                    let _ = tx.send(RoomEvent::Join(Joiner { conn, leftover: buf, name, side }));
                }
                Err(reason) => {
                    s.rejected_total.fetch_add(1, Ordering::Relaxed);
                    reject(conn, &reason);
                }
            }
        }
        ClientMsg::Lobby { name } => {
            if s.lobbies.load(Ordering::Relaxed) >= MAX_LOBBIES {
                reject(conn, "大厅人数已满，请稍后再试");
                return Ok(());
            }
            s.lobbies.fetch_add(1, Ordering::Relaxed);
            let r = lobby_session(s, conn, buf, clean_name(&name, "无名玩家"));
            s.lobbies.fetch_sub(1, Ordering::Relaxed);
            return r;
        }
        ClientMsg::Watch { room, key, side, .. } => {
            let side = side.unwrap_or(Faction::Blue);
            let Some(room) = room.and_then(|r| clean_room_name(&r)) else {
                reject(conn, "观战请指定房间（room）");
                return Ok(());
            };
            let lobby = s.lobby.lock().unwrap();
            match lobby.rooms.get(&room) {
                Some(e) => {
                    let owner = !e.key.is_empty() && key.as_deref() == Some(e.key.as_str());
                    let _ = e.tx.send(RoomEvent::Watch { conn, leftover: buf, owner, side });
                }
                None => {
                    drop(lobby);
                    reject(conn, &format!("没有房间 {room}"));
                }
            }
        }
        _ => {
            s.rejected_total.fetch_add(1, Ordering::Relaxed);
            reject(conn, "第一条消息必须是 hello / lobby / watch");
        }
    }
    Ok(())
}

/// 指挥官 hello：决定进哪个房间（必要时新开一个自动开打的房间）；返回该房间的信箱。
fn route(s: &Arc<Shared>, room: Option<String>, vs: Option<String>, size: Option<i32>, side: Option<Faction>, name: &str) -> Result<mpsc::Sender<RoomEvent>, String> {
    let wanted = match room {
        Some(r) => Some(clean_room_name(&r).ok_or("房间名只能用字母、数字、汉字和 - _ .")?),
        None => None,
    };
    {
        let mut lobby = s.lobby.lock().unwrap();
        if let Some(n) = &wanted {
            if let Some(e) = lobby.rooms.get_mut(n) {
                // 房主建的房间由房间线程判断有没有空位；公开房间在这里数座位
                if e.public {
                    if e.seats >= 2 {
                        return Err(format!("房间 {n} 已满"));
                    }
                    e.seats += 1;
                }
                return Ok(e.tx.clone());
            }
        } else if vs.is_none() {
            if let Some(e) = lobby.rooms.values_mut().find(|e| e.public && e.seats == 1) {
                e.seats += 1;
                return Ok(e.tx.clone());
            }
        }
    }
    if let Some(id) = &vs {
        if brain_by_id(id).is_none() {
            return Err(unknown_ai(id));
        }
    }
    // 新开自动开打的房间：请了 AI 就把 AI 放在另一边
    let mut seats: [Option<String>; 2] = [None, None];
    if let Some(id) = vs.clone() {
        let ai_side = side.map(|f| f.enemy()).unwrap_or(Faction::Red);
        seats[side_idx(ai_side)] = Some(id);
    }
    let public = wanted.is_none() && vs.is_none();
    let (_, _, tx) = open_room(s, wanted, size, None, seats, String::new(), false, public)?;
    let _ = name;
    Ok(tx)
}

fn unknown_ai(id: &str) -> String {
    let ids: Vec<&str> = crate::arena::all_builtin_ais().iter().map(|a| a.0).collect();
    format!("未知 AI {id}，可选 {}", ids.join(" / "))
}

fn side_idx(f: Faction) -> usize {
    if f == Faction::Blue { 0 } else { 1 }
}

/// 新开房间并启动房间线程；返回（房间名，房主密钥，信箱）。
#[allow(clippy::too_many_arguments)]
fn open_room(s: &Arc<Shared>, wanted: Option<String>, size: Option<i32>, tick_ms: Option<u64>, seats: [Option<String>; 2], owner: String, manual: bool, public: bool) -> Result<(String, String, mpsc::Sender<RoomEvent>), String> {
    for id in seats.iter().flatten() {
        if brain_by_id(id).is_none() {
            return Err(unknown_ai(id));
        }
    }
    let mut lobby = s.lobby.lock().unwrap();
    // 自动配对：在同一把锁里再找一次正在等人的公开房间（两个人同时连进来时，避免各开一间）
    if public {
        if let Some((n, e)) = lobby.rooms.iter_mut().find(|(_, e)| e.public && e.seats == 1) {
            e.seats += 1;
            return Ok((n.clone(), String::new(), e.tx.clone()));
        }
    }
    if lobby.rooms.len() >= s.cfg.max_rooms {
        return Err(format!("服务器房间数已达上限 {}，请稍后再试", s.cfg.max_rooms));
    }
    lobby.next_id += 1;
    let name = wanted.unwrap_or_else(|| format!("room-{}", lobby.next_id));
    if lobby.rooms.contains_key(&name) {
        return Err(format!("房间 {name} 已存在"));
    }
    let size = size.unwrap_or(s.cfg.default_size).clamp(50, s.cfg.max_size.max(50));
    let tick_ms = clamp_tick(tick_ms.unwrap_or(s.cfg.tick_ms));
    let key = if manual { random_key() } else { String::new() };
    let info = Arc::new(Mutex::new(RoomInfo {
        name: name.clone(),
        state: "waiting".into(),
        owner,
        size,
        max_ticks: s.cfg.max_ticks,
        tick_ms,
        created: unix_now(),
        ..Default::default()
    }));
    let (tx, rx) = mpsc::channel();
    lobby.rooms.insert(name.clone(), RoomEntry { info: info.clone(), tx: tx.clone(), seats: public as usize, public, key: key.clone() });
    drop(lobby);
    let s2 = s.clone();
    let n2 = name.clone();
    std::thread::Builder::new()
        .name(format!("room {name}"))
        .spawn(move || run_room(s2, n2, info, rx, size, tick_ms, seats, manual))
        .map_err(|e| e.to_string())?;
    // 公开房间：开房的这个人先占了一个座位（seats 已记 1）
    Ok((name, key, tx))
}

fn spawn_bot(s: &Shared, room: &str, ai: &str, side: Faction) -> io::Result<Child> {
    let name = format!("{BOT_PREFIX}{}", builtin_ai_name(ai).unwrap_or(ai));
    Command::new(bot_path()?)
        .args(["--doctrine", ai, "--name", &name])
        .env("P571_ADDR", format!("127.0.0.1:{}", s.game_port))
        .env("P571_ROOM", room)
        .env("P571_SIDE", if side == Faction::Blue { "blue" } else { "red" })
        .spawn()
}

/// 房间里的连接是否已经断开（不消耗数据）。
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

// ---------------------------------------------------------------- 大厅

fn lobby_session(s: &Arc<Shared>, mut conn: Conn, mut buf: Vec<u8>, name: String) -> io::Result<()> {
    let mut next_push = Instant::now();
    loop {
        if Instant::now() >= next_push {
            let (rooms, finished) = {
                let lobby = s.lobby.lock().unwrap();
                (lobby.rooms.values().map(|e| e.info.lock().unwrap().clone()).collect::<Vec<_>>(), lobby.finished.iter().take(10).cloned().collect::<Vec<_>>())
            };
            conn.send_server(&ServerMsg::Rooms { rooms, finished })?;
            next_push = Instant::now() + Duration::from_secs(1);
        }
        let Some(frame) = conn.recv_frame(&mut buf, next_push)? else { continue };
        let Ok(msg) = crate::wire::decode_client(&frame) else {
            conn.send_server(&ServerMsg::LobbyError { reason: "看不懂的大厅命令".into() })?;
            continue;
        };
        let reply = match msg {
            ClientMsg::CreateRoom { room, size, tick_ms, blue, red } => {
                let wanted = match room.filter(|r| !r.trim().is_empty()) {
                    Some(r) => match clean_room_name(&r) {
                        Some(n) => Some(n),
                        None => {
                            conn.send_server(&ServerMsg::LobbyError { reason: "房间名只能用字母、数字、汉字和 - _ .".into() })?;
                            continue;
                        }
                    },
                    None => None,
                };
                match open_room(s, wanted, size, tick_ms, [blue, red], name.clone(), true, false) {
                    Ok((room, key, _)) => ServerMsg::RoomCreated { room, key },
                    Err(reason) => ServerMsg::LobbyError { reason },
                }
            }
            ClientMsg::SetSeat { room, key, side, ai } => owner_cmd(s, &room, &key, RoomEvent::Seat { side, ai }),
            ClientMsg::StartRoom { room, key, tick_ms } => owner_cmd(s, &room, &key, RoomEvent::Start { tick_ms }),
            ClientMsg::CloseRoom { room, key } => owner_cmd(s, &room, &key, RoomEvent::Close),
            ClientMsg::ConfigRoom { room, key, size } => owner_cmd(s, &room, &key, RoomEvent::Config { size }),
            _ => ServerMsg::LobbyError { reason: "大厅里不能发这条消息".into() },
        };
        if !matches!(reply, ServerMsg::Rooms { .. }) {
            conn.send_server(&reply)?;
        }
        next_push = Instant::now(); // 命令之后马上推一次最新列表
    }
}

fn owner_cmd(s: &Shared, room: &str, key: &str, ev: RoomEvent) -> ServerMsg {
    let lobby = s.lobby.lock().unwrap();
    match lobby.rooms.get(room) {
        None => ServerMsg::LobbyError { reason: format!("没有房间 {room}") },
        Some(e) if e.key.is_empty() || e.key != key => ServerMsg::LobbyError { reason: "只有房主可以这样做".into() },
        Some(e) => {
            if let RoomEvent::Seat { ai: Some(id), .. } = &ev {
                if brain_by_id(id).is_none() {
                    return ServerMsg::LobbyError { reason: format!("未知 AI {id}") };
                }
            }
            let _ = e.tx.send(ev);
            ServerMsg::Rooms { rooms: Vec::new(), finished: Vec::new() } // 占位：不回消息
        }
    }
}

// ---------------------------------------------------------------- 房间

/// 一边的座位：想要什么（None = 等人连入，Some = 自带 AI），以及已经坐进来的指挥官。
#[derive(Default)]
struct Seat {
    want: Option<String>,
    joiner: Option<Joiner>,
    bot: Option<Child>,
}

impl Seat {
    fn kill_bot(&mut self) {
        if let Some(mut b) = self.bot.take() {
            let _ = b.kill();
            let _ = b.wait();
        }
    }
}

struct Watcher {
    remote: Remote,
    owner: bool,
    /// 比赛中看到的视角（服务器按这一方的视野过滤后再发）
    side: Faction,
}

/// 一方视角的观战画面：比赛中观众只能看到这一方知道的东西（防止开观战连接看全图作弊）。
/// 每回合都要更新（不管有没有这一方的观众），中途进来的观众看到的也只是这一方一路看到的。
struct SideView {
    side: Faction,
    /// 这一方记得的地图归属：视野内实时更新，视野外保持最后看到的样子
    ctrl: Vec<u8>,
    /// 这一方记得的每格工事（同上）
    trench: Vec<u64>,
    /// 这一方看得见的交战（最新的在前）
    logs: VecDeque<String>,
    last_tick: i32,
    frame: Option<Arc<WatchFrame>>,
}

impl SideView {
    fn new(side: Faction) -> SideView {
        SideView { side, ctrl: Vec::new(), trench: Vec::new(), logs: VecDeque::new(), last_tick: -1, frame: None }
    }

    /// 由完整画面生成这一方视角的画面。同一回合重复调用不会重复记战报。
    fn observe(&mut self, full: &WatchFrame) -> Arc<WatchFrame> {
        if full.tick == self.last_tick {
            if let Some(f) = &self.frame {
                let mut f = (**f).clone();
                f.paused = full.paused;
                f.tick_ms = full.tick_ms;
                return Arc::new(f);
            }
        }
        let (cols, rows) = (full.cols, full.rows);
        let mask = crate::arena::vision_mask(cols, rows, full.units.iter().filter(|u| u.faction == self.side).map(|u| u.pos), full.vision_range);
        let seen = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            c >= 0 && r >= 0 && c < cols && r < rows && mask[(r * cols + c) as usize]
        };
        let tiles = full.tile_ctrl.as_bytes();
        if self.ctrl.len() != tiles.len() {
            self.ctrl = tiles.to_vec(); // 开局：双方各占一半，公开信息
        }
        for (i, &t) in tiles.iter().enumerate() {
            if mask.get(i).copied().unwrap_or(false) {
                self.ctrl[i] = t;
            }
        }
        // 工事：只更新视野内的格子，视野外是上次看到的样子（开局都没有工事）
        if self.trench.len() != full.tile_trench.len() {
            self.trench = vec![0; full.tile_trench.len()];
        }
        for (i, &t) in full.tile_trench.iter().enumerate() {
            if mask.get(i).copied().unwrap_or(false) {
                self.trench[i] = t;
            }
        }
        let events: Vec<_> = full.events.iter().filter(|e| seen(e.at)).map(|e| crate::arena::EventView { from: e.from.iter().copied().filter(|&f| seen(f)).collect(), ..e.clone() }).collect();
        if full.tick != self.last_tick {
            for e in &events {
                self.logs.push_front(format!("[{}] {}", crate::engine::battle_clock(full.tick), e.summary));
            }
            self.logs.truncate(40);
        }
        self.last_tick = full.tick;
        let units = full
            .units
            .iter()
            .filter(|u| u.faction == self.side || seen(u.pos))
            .map(|u| if u.faction == self.side { u.clone() } else { crate::arena::WatchUnit { next: None, path_len: 0, bombard_target: None, move_progress: 0, ..u.clone() } })
            .collect();
        let f = Arc::new(WatchFrame {
            units,
            events,
            tile_ctrl: String::from_utf8_lossy(&self.ctrl).into_owned(),
            tile_trench: self.trench.clone(),
            logs: self.logs.iter().cloned().collect(),
            ..full.clone()
        });
        self.frame = Some(f.clone());
        f
    }
}

fn seat_label(seat: &Seat) -> String {
    match (&seat.joiner, &seat.want) {
        (Some(j), _) => j.name.clone(),
        (None, Some(ai)) => format!("{}（启动中）", builtin_ai_name(ai).unwrap_or(ai)),
        (None, None) => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_room(s: Arc<Shared>, name: String, info: Arc<Mutex<RoomInfo>>, rx: mpsc::Receiver<RoomEvent>, mut size: i32, tick_ms: u64, wants: [Option<String>; 2], manual: bool) {
    let sides = [Faction::Blue, Faction::Red];
    let idle = Duration::from_secs(s.cfg.wait_secs.max(1));
    let new_world = |size: i32| {
        let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(571);
        World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, size, t, t.rotate_left(17) ^ 0x571)
    };
    // 等人时给观众看的局面；开局时换成新的一局，打完后留着最后的局面给大家看结果
    let mut sess = Session::detached(new_world(size), tick_ms, s.cfg.max_ticks);
    let mut seats: [Seat; 2] = [Seat::default(), Seat::default()];
    let mut watchers: Vec<Watcher> = Vec::new();
    let set_seat = |seat: &mut Seat, k: usize, want: Option<String>, info: &Mutex<RoomInfo>| {
        seat.kill_bot();
        if let Some(j) = seat.joiner.take() {
            reject(j.conn, "房主换了这个座位");
        }
        seat.want = want.clone();
        if let Some(ai) = want {
            match spawn_bot(&s, &name, &ai, sides[k]) {
                Ok(c) => seat.bot = Some(c),
                Err(e) => info.lock().unwrap().error = Some(format!("启动自带 AI 失败：{e}")),
            }
        }
    };
    for (k, w) in wants.into_iter().enumerate() {
        set_seat(&mut seats[k], k, w, &info);
    }

    // 观众帧：等人时座位写在名字栏里
    let frame_of = |sess: &Session, seats: &[Seat; 2], waiting: bool, paused: bool, err: Option<String>| -> Arc<WatchFrame> {
        let mut f = sess.watch_frame();
        if waiting {
            f.blue_name = seat_label(&seats[0]);
            f.red_name = seat_label(&seats[1]);
            f.paused = true;
        } else {
            f.paused = paused;
        }
        f.blue_doctrine = seats[0].want.clone().unwrap_or_default();
        f.red_doctrine = seats[1].want.clone().unwrap_or_default();
        f.error = err;
        Arc::new(f)
    };
    let add_watcher = |watchers: &mut Vec<Watcher>, conn: Conn, leftover: Vec<u8>, owner: bool, side: Faction| {
        if watchers.len() >= MAX_WATCHERS_PER_ROOM {
            reject(conn, "这个房间的观众已满");
            return;
        }
        if let Ok(r) = Remote::spawn(conn, leftover, Faction::Blue) {
            r.send_must(&ServerMsg::WatchRole { room: name.clone(), owner, side: Some(side) });
            watchers.push(Watcher { remote: r, owner, side });
        }
    };

    // 房主建的房间：打完一局回到等人状态，可以接着开下一局；指挥官程序自动开的房间打完就关
    loop {
    // ---------------- 等人 / 等房主开局
    let opened = Instant::now();
    let mut last_activity = Instant::now();
    let mut start_req = false;
    let mut last_push = Instant::now() - Duration::from_secs(1);
    let closed = loop {
        let ev = rx.recv_timeout(Duration::from_millis(200));
        // 有人操作（观众进出不算）
        if matches!(ev, Ok(RoomEvent::Join(_) | RoomEvent::Seat { .. } | RoomEvent::Start { .. } | RoomEvent::Config { .. })) {
            last_activity = Instant::now();
        }
        match ev {
            Ok(RoomEvent::Join(j)) => {
                let is_bot = j.name.starts_with(BOT_PREFIX);
                // 能坐的位置：AI 座位只给服务器派的 AI，等人座位只给别人
                let open: Vec<usize> = (0..2).filter(|&k| seats[k].joiner.is_none() && seats[k].want.is_some() == is_bot).collect();
                let pick = j.side.map(side_idx).filter(|k| open.contains(k)).or(open.first().copied());
                match pick {
                    Some(k) => seats[k].joiner = Some(j),
                    None => reject(j.conn, "房间没有空位"),
                }
            }
            Ok(RoomEvent::Watch { conn, leftover, owner, side }) => add_watcher(&mut watchers, conn, leftover, owner, side),
            Ok(RoomEvent::Seat { side, ai }) => {
                let k = side_idx(side);
                set_seat(&mut seats[k], k, ai, &info);
                info.lock().unwrap().error = None;
            }
            Ok(RoomEvent::Start { tick_ms }) => {
                if let Some(ms) = tick_ms {
                    sess.tick_ms = clamp_tick(ms);
                }
                start_req = true;
            }
            Ok(RoomEvent::Config { size: Some(n) }) => {
                let n = n.clamp(50, s.cfg.max_size.max(50));
                if n != size || sess.started() {
                    size = n;
                    let ms = sess.tick_ms;
                    sess = Session::detached(new_world(size), ms, s.cfg.max_ticks);
                    info.lock().unwrap().size = size;
                }
            }
            Ok(RoomEvent::Config { size: None }) => {}
            Ok(RoomEvent::Close) => break Some("房主关闭了房间".to_string()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break Some("房间已关闭".to_string()),
        }
        // 等人时有人走了：空出座位
        for seat in seats.iter_mut() {
            if seat.joiner.as_ref().is_some_and(|j| hung_up(&j.conn)) {
                seat.joiner = None;
                last_activity = Instant::now();
                if let Some(e) = s.lobby.lock().unwrap().rooms.get_mut(&name) {
                    e.seats = e.seats.saturating_sub(1);
                }
            }
        }
        watchers.retain(|w| w.remote.is_alive());
        let ready = seats.iter().all(|x| x.joiner.is_some());
        if ready && (!manual || start_req) {
            break None;
        }
        if start_req && !ready {
            start_req = false;
            info.lock().unwrap().error = Some("还有座位空着：等人连入，或把它设成自带 AI".into());
        }
        // 自动开的房间：等人座位上一个人都没有了就关（请了 AI 的房间，开房的人走了也就关了）
        if !manual && opened.elapsed() > Duration::from_secs(3) {
            let human_here = seats.iter().any(|x| x.want.is_none() && x.joiner.is_some());
            let lobby_seats = s.lobby.lock().unwrap().rooms.get(&name).map(|e| e.seats).unwrap_or(0);
            if !human_here && lobby_seats == 0 && watchers.is_empty() {
                break Some("等人时都离开了".to_string());
            }
        }
        if last_activity.elapsed() >= idle {
            break Some(format!("{} 分钟没有动静（没人开局），房间已自动关闭", (idle.as_secs() as f64 / 60.0).ceil()));
        }
        // 刷新概况，给观众推等人画面（每 0.5 秒）
        {
            let mut i = info.lock().unwrap();
            i.blue = seats[0].joiner.as_ref().map(|j| j.name.clone()).unwrap_or_default();
            i.red = seats[1].joiner.as_ref().map(|j| j.name.clone()).unwrap_or_default();
            i.blue_seat = seats[0].want.clone().unwrap_or_default();
            i.red_seat = seats[1].want.clone().unwrap_or_default();
            i.tick_ms = sess.tick_ms;
            i.watchers = watchers.len();
        }
        if !watchers.is_empty() && last_push.elapsed() >= Duration::from_millis(500) {
            last_push = Instant::now();
            let f = frame_of(&sess, &seats, true, true, info.lock().unwrap().error.clone());
            for w in &watchers {
                w.remote.post_watch(f.clone());
            }
        }
    };
    if let Some(reason) = closed {
        for seat in seats.iter_mut() {
            if let Some(j) = seat.joiner.take() {
                reject(j.conn, &reason);
            }
            seat.kill_bot();
        }
        let mut f = (*frame_of(&sess, &seats, true, true, None)).clone();
        f.win_reason = reason.clone();
        let f = Arc::new(f);
        for w in watchers.drain(..) {
            w.remote.post_watch(f.clone());
            w.remote.send_must(&ServerMsg::End { tick: 0, winner: None, reason: reason.clone() });
            w.remote.close();
        }
        {
            let mut i = info.lock().unwrap();
            i.state = "finished".into();
            i.reason = reason;
            i.finished = unix_now();
        }
        finish_room(&s, &name, &info);
        return;
    }

    // ---------------- 开局：新的一局
    let ms = sess.tick_ms;
    sess = Session::detached(new_world(size), ms, s.cfg.max_ticks);
    let mut end_note: Option<String> = None;
    let mut paused = false;
    let mut views = [SideView::new(Faction::Blue), SideView::new(Faction::Red)];
    let [b_seat, r_seat] = &mut seats;
    let (b, r) = (b_seat.joiner.take().unwrap(), r_seat.joiner.take().unwrap());
    let (bn, rn) = (b.name.clone(), r.name.clone());
    let ok = sess.seat(Faction::Blue, b.conn, b.leftover, bn.clone(), rn.clone()).is_ok() && sess.seat(Faction::Red, r.conn, r.leftover, rn.clone(), bn.clone()).is_ok();
    {
        let mut i = info.lock().unwrap();
        i.blue = bn;
        i.red = rn;
        i.state = "playing".into();
        i.started = unix_now();
        i.error = None;
    }
    if !ok {
        end_note = Some("开局时有一方连接失败".into());
        sess.note = end_note.clone();
        sess.max_ticks = 0;
    }
    sess.start();
    // 录复盘：每回合录一份全知画面（比赛中谁都拿不到，打完才能下载），格式同客户端导出的 .p571
    let mut tape = s.cfg.replay_dir.as_ref().map(|_| (crate::wire::ServerEncoder::new(), crate::replay::Tape::default()));
    let record = |tape: &mut Option<(crate::wire::ServerEncoder, crate::replay::Tape)>, f: &WatchFrame| {
        if let Some((enc, t)) = tape.as_mut() {
            let mut bytes = enc.encode_frame(f);
            if let Ok(Some(body)) = crate::wire::take_frame(&mut bytes) {
                t.push(body, f.tick);
            }
        }
    };
    info.lock().unwrap().replay.clear();
    let mut interval = Duration::from_millis(sess.tick_ms);
    let mut next = Instant::now() + interval;
    let mut gone_since: [Option<Instant>; 2] = [None, None];
    let mut room_frames: VecDeque<(Instant, f64)> = VecDeque::new();
    let (mut over, mut late, mut fmax) = (0u64, 0u64, 0.0f64);
    let mut last_paused_push = Instant::now();
    let (mut last_batches, mut last_order_at) = (0usize, Instant::now());
    let mut abandoned = false;
    while !sess.is_over() {
        // 等到下一回合的同时处理房间事件（观众进来、房主关房）
        loop {
            let now = Instant::now();
            if now >= next {
                break;
            }
            match rx.recv_timeout(next - now) {
                Ok(RoomEvent::Join(j)) => reject(j.conn, "对局已经开始"),
                Ok(RoomEvent::Watch { conn, leftover, owner, side }) => add_watcher(&mut watchers, conn, leftover, owner, side),
                Ok(RoomEvent::Close) => {
                    end_note = Some("房主关闭了房间，对局作废".into());
                    sess.note = end_note.clone();
                    sess.max_ticks = sess.world.tick;
                    break;
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                    break;
                }
            }
        }
        if sess.is_over() {
            break;
        }
        // 房主的控制命令：调速、暂停 / 继续
        for w in watchers.iter().filter(|w| w.owner) {
            for m in w.remote.drain() {
                if let ClientMsg::Control { cmd } = m {
                    match cmd {
                        Control::Speed { tick_ms } => {
                            sess.tick_ms = clamp_tick(tick_ms);
                            interval = Duration::from_millis(sess.tick_ms);
                        }
                        Control::Pause => paused = true,
                        Control::Resume => paused = false,
                        _ => {}
                    }
                }
            }
        }
        for w in watchers.iter().filter(|w| !w.owner) {
            let _ = w.remote.drain();
        }
        watchers.retain(|w| w.remote.is_alive());
        let begin = Instant::now();
        let lateness = begin.saturating_duration_since(next);
        next += interval;
        // 双方 5 分钟都没下任何命令：没人在玩，对局作废并关房
        let batches = sess.batches_total();
        if batches != last_batches {
            last_batches = batches;
            last_order_at = begin;
        } else if begin - last_order_at >= idle {
            end_note = Some(format!("双方 {} 分钟没有下任何命令，对局作废，房间已自动关闭", (idle.as_secs() as f64 / 60.0).ceil()));
            sess.note = end_note.clone();
            abandoned = true;
            sess.max_ticks = sess.world.tick;
            break;
        }
        if paused {
            next = begin + interval;
            if last_paused_push.elapsed() >= Duration::from_millis(500) {
                last_paused_push = Instant::now();
                let full = frame_of(&sess, &seats, false, true, None);
                let fogged = [views[0].observe(&full), views[1].observe(&full)];
                for w in &watchers {
                    w.remote.post_watch(fogged[side_idx(w.side)].clone());
                }
            }
            info.lock().unwrap().paused = true;
            info.lock().unwrap().watchers = watchers.len();
            continue;
        }
        if lateness > interval / 2 {
            late += 1;
            s.late_total.fetch_add(1, Ordering::Relaxed);
            if lateness > interval * 4 {
                next = begin + interval;
            }
        }
        // 断线：一方断线超过 DISCONNECT_GRACE 判负；双方都断线超过 5 秒作废
        let online = [sess.side_connected(Faction::Blue), sess.side_connected(Faction::Red)];
        for k in 0..2 {
            gone_since[k] = if online[k] { None } else { gone_since[k].or(Some(begin)) };
        }
        if gone_since.iter().all(|g| g.is_some_and(|t| begin - t > Duration::from_secs(5))) {
            end_note = Some("双方都断线，对局作废".into());
            sess.note = end_note.clone();
            sess.max_ticks = sess.world.tick;
        } else {
            for (k, f) in sides.into_iter().enumerate() {
                if gone_since[k].is_some_and(|t| begin - t > DISCONNECT_GRACE) && sess.world.winner.is_none() {
                    sess.world.winner = Some(f.enemy());
                    sess.world.win_reason = format!("{}方（{}）断线超过 {} 秒，判负", if k == 0 { "蓝" } else { "红" }, sess.side_name(f), DISCONNECT_GRACE.as_secs());
                }
            }
        }
        sess.round();
        let ms = sess.timing.engine_ns.last().map(|&n| n as f64 / 1e6).unwrap_or(0.0);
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
        // 比赛中：每回合按双方视野各生成一份画面，观众只收到自己所选一方的（视野外的敌军、地图归属、交战都不发）
        {
            let full = frame_of(&sess, &seats, false, false, None);
            record(&mut tape, &full);
            let fogged = [views[0].observe(&full), views[1].observe(&full)];
            for w in &watchers {
                w.remote.post_watch(fogged[side_idx(w.side)].clone());
            }
        }
        let mut v: Vec<f64> = room_frames.iter().map(|f| f.1).collect();
        let p95 = percentile(&mut v, 0.95);
        let w = &sess.world;
        let mut i = info.lock().unwrap();
        i.tick = w.tick;
        i.tick_ms = sess.tick_ms;
        i.paused = false;
        i.watchers = watchers.len();
        // 比赛中不公开双方剩余连数（会暴露对方兵力），打完再写
        let _ = w;
        i.blue_left = 0;
        i.red_left = 0;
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
    let reason = end_note.unwrap_or(sum.reason.clone());
    {
        let mut i = info.lock().unwrap();
        i.state = "finished".into();
        i.finished = unix_now();
        i.tick = sum.tick;
        i.blue_left = sum.blue_left;
        i.red_left = sum.red_left;
        i.winner = sum.winner.map(|f| if f == Faction::Blue { format!("蓝方 {}", sum.blue.name) } else { format!("红方 {}", sum.red.name) });
        i.reason = reason.clone();
        i.blue_online = false;
        i.red_online = false;
    }
    s.matches_total.fetch_add(1, Ordering::Relaxed);
    if sess.world.win_reason.is_empty() {
        sess.world.win_reason = reason.clone();
    }
    // 结束画面：给观众留着看结果
    let f = frame_of(&sess, &seats, false, true, None);
    record(&mut tape, &f);
    if let (Some(dir), Some((_, t))) = (s.cfg.replay_dir.as_ref(), tape.take()) {
        if sum.tick > 0 {
            match save_replay(dir, s.cfg.replay_keep, &t, s.matches_total.load(Ordering::Relaxed)) {
                Ok(file) => info.lock().unwrap().replay = file,
                Err(e) => eprintln!("[p571-server] 存复盘失败：{e}"),
            }
        }
    }
    sess.release_sides(); // 关掉两边指挥官的连接（先把结束消息送完）
    for seat in seats.iter_mut() {
        // 自带 AI 收到结束消息会自己退出；稍等一下再收尸
        if let Some(b) = seat.bot.as_mut() {
            for _ in 0..20 {
                if matches!(b.try_wait(), Ok(Some(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        seat.kill_bot();
    }
    if manual && !abandoned {
        // 回到房间：保留座位设置，自带 AI 重新就位；画面停在这一局的结果上，等房主开下一局
        for k in 0..2 {
            let want = seats[k].want.clone();
            set_seat(&mut seats[k], k, want, &info);
        }
        for w in &watchers {
            w.remote.post_watch(f.clone());
        }
        // 这一局记进“最近结束”（房间本身不关）
        {
            let mut snap = info.lock().unwrap().clone();
            snap.state = "finished".into();
            let mut lobby = s.lobby.lock().unwrap();
            lobby.finished.push_front(snap);
            lobby.finished.truncate(FINISHED_KEEP);
        }
        let mut i = info.lock().unwrap();
        i.state = "waiting".into();
        i.reason = format!("上一局：{}", i.reason);
        i.blue.clear();
        i.red.clear();
        i.paused = false;
        drop(i);
        continue;
    }
    let until = Instant::now() + LINGER;
    while Instant::now() < until && !watchers.is_empty() {
        for w in &watchers {
            w.remote.post_watch(f.clone());
        }
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(RoomEvent::Watch { conn, leftover, owner, side }) => add_watcher(&mut watchers, conn, leftover, owner, side),
            Ok(RoomEvent::Join(j)) => reject(j.conn, "对局已经结束"),
            Ok(RoomEvent::Close) => break,
            _ => {}
        }
        watchers.retain(|w| w.remote.is_alive());
    }
    for w in watchers.drain(..) {
        w.remote.send_must(&ServerMsg::End { tick: f.tick, winner: f.winner, reason: reason.clone() });
        w.remote.close();
    }
    finish_room(&s, &name, &info);
    return;
    }
}

/// 把一局的复盘存进 `dir`，文件名只用 ASCII（如 `20261225-131205-0042.p571`），返回文件名。目录里超过 `keep` 个就删最旧的。
fn save_replay(dir: &std::path::Path, keep: usize, t: &crate::replay::Tape, n: u64) -> io::Result<String> {
    std::fs::create_dir_all(dir)?;
    let stamp: String = now_rfc3339().chars().filter(|c| c.is_ascii_digit()).take(14).collect();
    let file = format!("{}-{}-{:04}.p571", &stamp[..8.min(stamp.len())], &stamp[8.min(stamp.len())..], n % 10000);
    std::fs::write(dir.join(&file), crate::replay::encode(&t.bodies, t.start)?)?;
    let mut all = replay_files(dir);
    while all.len() > keep.max(1) {
        if let Some(old) = all.pop() {
            let _ = std::fs::remove_file(dir.join(old));
        }
    }
    Ok(file)
}

/// 目录里的复盘文件名（新的在前）。
fn replay_files(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok()).filter(|n| valid_replay_name(n)).collect())
        .unwrap_or_default();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v
}

fn valid_replay_name(n: &str) -> bool {
    n.ends_with(".p571") && n.len() <= 64 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') && !n.contains("..")
}

/// GET /replays：最近的复盘（文件名、大小、文件头里的对阵与结果），JSON。
fn replays_json(s: &Shared, limit: usize) -> Vec<u8> {
    #[derive(Serialize)]
    struct Item {
        file: String,
        bytes: u64,
        #[serde(flatten)]
        meta: crate::replay::Meta,
    }
    let Some(dir) = s.cfg.replay_dir.as_ref() else { return b"[]".to_vec() };
    let items: Vec<Item> = replay_files(dir)
        .into_iter()
        .take(limit)
        .filter_map(|f| {
            let p = dir.join(&f);
            Some(Item { bytes: std::fs::metadata(&p).ok()?.len(), meta: crate::replay::read_meta(&p).unwrap_or_default(), file: f })
        })
        .collect();
    serde_json::to_vec(&items).unwrap_or_default()
}

fn finish_room(s: &Shared, name: &str, info: &Arc<Mutex<RoomInfo>>) {
    let mut lobby = s.lobby.lock().unwrap();
    lobby.rooms.remove(name);
    let snapshot = info.lock().unwrap().clone();
    lobby.finished.push_front(snapshot);
    lobby.finished.truncate(FINISHED_KEEP);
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
    match i.state.as_str() {
        "playing" => i.blue_online as usize + i.red_online as usize,
        "waiting" => (!i.blue.is_empty()) as usize + (!i.red.is_empty()) as usize,
        _ => 0,
    }
}

/// `since` 给出时，曲线只返回这个时刻之后的采样点（监控页增量刷新，省流量）。
fn status_json(s: &Shared, since: Option<u64>) -> Vec<u8> {
    let (rooms, finished) = {
        let lobby = s.lobby.lock().unwrap();
        (lobby.rooms.values().map(|e| e.info.lock().unwrap().clone()).collect::<Vec<_>>(), lobby.finished.iter().take(30).cloned().collect::<Vec<_>>())
    };
    let mut window: Vec<f64> = s.frames.lock().unwrap().iter().map(|f| f.1).collect();
    let history: Vec<Sample> = s.history.lock().unwrap().iter().filter(|x| since.is_none_or(|t| x.t > t)).cloned().collect();
    let mut m = MatcherStats {
        rooms_playing: rooms.iter().filter(|r| r.state == "playing").count(),
        rooms_waiting: rooms.iter().filter(|r| r.state == "waiting").count(),
        players_online: rooms.iter().map(players_in).sum(),
        watchers: rooms.iter().map(|r| r.watchers).sum(),
        lobbies: s.lobbies.load(Ordering::Relaxed),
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
        now: s.history.lock().unwrap().back().cloned().unwrap_or_default(),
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
const RULES_HTML: &str = include_str!("../../web/admin/rules.html");
const RULES_MD: &str = include_str!("../../docs/rules.md");

/// 网页版文档：(仓库内路径, 网址, 原文)。网址打开是同一个渲染页 rules.html，网址 + ".md" 是原文；
/// 页面从 /docs/index.json 拿到这张表，把文档之间的相对链接换成站内地址（不跳 GitHub）。
const DOCS: &[(&str, &str, &str)] = &[
    ("docs/rules.md", "/rules", RULES_MD),
    ("docs/README.md", "/docs", include_str!("../../docs/README.md")),
    ("docs/map-and-movement.md", "/docs/map-and-movement", include_str!("../../docs/map-and-movement.md")),
    ("docs/units-and-templates.md", "/docs/units-and-templates", include_str!("../../docs/units-and-templates.md")),
    ("docs/combat-and-stacking.md", "/docs/combat-and-stacking", include_str!("../../docs/combat-and-stacking.md")),
    ("docs/ai-opponent.md", "/docs/ai-opponent", include_str!("../../docs/ai-opponent.md")),
    ("docs/architecture-and-storage.md", "/docs/architecture-and-storage", include_str!("../../docs/architecture-and-storage.md")),
    ("docs/protocol.md", "/docs/protocol", include_str!("../../docs/protocol.md")),
    ("docs/server.md", "/docs/server", include_str!("../../docs/server.md")),
    ("docs/replay.md", "/docs/replay", include_str!("../../docs/replay.md")),
    ("rust/src/ai/README.md", "/docs/ai", include_str!("ai/README.md")),
    ("rust/src/ai/ai-claude/README.md", "/docs/ai/ai-claude", include_str!("ai/ai-claude/README.md")),
    ("rust/src/ai/ai-gpt/README.md", "/docs/ai/ai-gpt", include_str!("ai/ai-gpt/README.md")),
    ("rust/src/ai/ai-gemini/README.md", "/docs/ai/ai-gemini", include_str!("ai/ai-gemini/README.md")),
    ("rust/src/ai/ai-hermes/README.md", "/docs/ai/ai-hermes", include_str!("ai/ai-hermes/README.md")),
    ("rust/src/ai/ai-指挥链/README.md", "/docs/ai/ai-指挥链", include_str!("ai/ai-指挥链/README.md")),
    ("rust/src/ai/ai-炮台/README.md", "/docs/ai/ai-炮台", include_str!("ai/ai-炮台/README.md")),
    ("rust/src/ai/ai-encircle/README.md", "/docs/ai/ai-encircle", include_str!("ai/ai-encircle/README.md")),
    ("rust/src/ai/ai-recon/README.md", "/docs/ai/ai-recon", include_str!("ai/ai-recon/README.md")),
    ("rust/src/ai/ai-doctrines/README.md", "/docs/ai/ai-doctrines", include_str!("ai/ai-doctrines/README.md")),
];

/// 文档目录：[{path, url, title}]，title 取原文第一个一级标题。
fn docs_index_json() -> Vec<u8> {
    let items: Vec<serde_json::Value> = DOCS
        .iter()
        .map(|(path, url, md)| {
            let title = md.lines().find_map(|l| l.strip_prefix("# ")).unwrap_or(path).trim();
            serde_json::json!({ "path": path, "url": url, "title": title })
        })
        .collect();
    serde_json::to_vec(&items).unwrap_or_default()
}

/// 网址里的 %XX 解码（中文文件夹名），解不出来就原样返回。
fn percent_decode(p: &str) -> String {
    let b = p.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| p.to_string())
}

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
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let since = query.split('&').find_map(|kv| kv.strip_prefix("since=")).and_then(|v| v.parse::<u64>().ok());
    match path {
        "/" | "/index.html" => respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", INDEX_HTML.as_bytes()),
        "/app.js" => respond(&mut stream, "200 OK", "application/javascript; charset=utf-8", "", APP_JS.as_bytes()),
        "/rules" | "/rules.html" => respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", RULES_HTML.as_bytes()),
        "/rules.md" => respond(&mut stream, "200 OK", "text/markdown; charset=utf-8", "", RULES_MD.as_bytes()),
        "/docs/index.json" => respond(&mut stream, "200 OK", "application/json; charset=utf-8", "", &docs_index_json()),
        p if p.starts_with("/docs") => {
            let p = percent_decode(p);
            let p = p.trim_end_matches('/');
            let p = p.strip_suffix(".html").unwrap_or(p);
            if let Some((_, _, md)) = DOCS.iter().find(|(_, url, _)| p.strip_suffix(".md") == Some(url)) {
                respond(&mut stream, "200 OK", "text/markdown; charset=utf-8", "", md.as_bytes())
            } else if DOCS.iter().any(|(_, url, _)| *url == p) || p == "/docs/rules" {
                respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", RULES_HTML.as_bytes())
            } else {
                respond(&mut stream, "404 Not Found", "text/plain; charset=utf-8", "", "没有这篇文档".as_bytes())
            }
        }
        "/api/status" => respond(&mut stream, "200 OK", "application/json; charset=utf-8", "", &status_json(s, since)),
        "/healthz" => respond(&mut stream, "200 OK", "text/plain", "", b"ok"),
        "/replays" | "/replays/" => {
            let limit = query.split('&').find_map(|kv| kv.strip_prefix("limit=")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(200).min(1000);
            respond(&mut stream, "200 OK", "application/json; charset=utf-8", "Access-Control-Allow-Origin: *\r\n", &replays_json(s, limit))
        }
        p if p.starts_with("/replays/") => {
            let name = &p["/replays/".len()..];
            let file = s.cfg.replay_dir.as_ref().filter(|_| valid_replay_name(name)).map(|d| d.join(name));
            match file.and_then(|f| std::fs::read(f).ok()) {
                Some(data) => respond(
                    &mut stream,
                    "200 OK",
                    "application/octet-stream",
                    &format!("Content-Disposition: attachment; filename=\"{name}\"\r\nAccess-Control-Allow-Origin: *\r\n"),
                    &data,
                ),
                None => respond(&mut stream, "404 Not Found", "text/plain; charset=utf-8", "", "没有这个复盘".as_bytes()),
            }
        }
        _ => respond(&mut stream, "404 Not Found", "text/plain; charset=utf-8", "", b"not found"),
    }
}

