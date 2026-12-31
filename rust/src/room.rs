//! 大地图战争的房间：收命令、推进、按各方视野出画面。单机时房间就在窗口程序里；联机时在服务器上，窗口用 TCP 连。
//! 两种情况窗口拿到的都是一个 [`Mail`]：往里放 [`Cmd`]，从里取 [`Shot`]。看不见的敌军不会放进画面，联机时也就不会发出去。
use crate::engine::*;
use crate::grand::{unit_battalion, Grand, Staff};
use crate::nation::Nation;
use crate::terrain::Terrain;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 5712;
/// 对不上就不让进：两边程序版本不同，画面会解不开。
pub const VERSION: u32 = 1;
const MAX_ROOMS: usize = 8;
const MAX_CLIENTS: usize = 64;
/// 房间里没人这么久就关掉。
const EMPTY_FOR: Duration = Duration::from_secs(600);
/// 客户端隔多久报一次平安；服务器这么久没收到就算掉线。
const BEAT: Duration = Duration::from_secs(2);
const LOST: Duration = Duration::from_secs(12);
/// 一条消息最大多少（压缩后 / 解开后）。
const MAX_IN: usize = 64 << 10;
const MAX_OUT: usize = 8 << 20;
const MAX_PLAIN: u64 = 64 << 20;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Dot {
    pub col: u16,
    pub row: u16,
    pub red: bool,
    pub gun: bool,
    pub routing: bool,
    pub marching: bool,
    pub dug: u8,
    pub strength: u8,
    pub org: u8,
    pub group: u16,
    pub no: u8,
}

/// 模拟线程每回合交出来的一张照片。
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Shot {
    pub tick: i32,
    pub dots: Vec<Dot>,
    /// 交火的格子。
    pub fights: Vec<(u16, u16)>,
    pub count: [usize; 2],
    pub lost: [i32; 2],
    pub routing: usize,
    pub engine_ms: f32,
    pub over: String,
    /// 每个资源点归谁（true = 红）、攒了多少人力。先是各县，再是各工业点，顺序同地图文件。
    pub owner: Vec<(bool, f32)>,
    /// 我方各军团的名字；每个营归哪个军团。
    pub corps: Vec<String>,
    pub corps_of: HashMap<u16, u8>,
    pub share: [f64; 2],
    pub income: [[f64; 2]; 2],
    pub industry: [f64; 2],
    pub raised: [u32; 2],
    pub news: Vec<(i32, bool, String, i32, i32)>,
    /// 我方各营的目标。
    pub goals: Vec<(u16, i32, i32)>,
    pub note: String,
    pub playing: bool,
    /// 每秒几回合。
    pub speed: u32,
    /// 双方在不在（AI 总是在）。
    pub here: [bool; 2],
}

/// 玩家在窗口里下的命令，交给房间执行。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Cmd {
    Send(Vec<u16>, i32, i32),
    Halt(Vec<u16>),
    Release(Vec<u16>),
    Auto(bool),
    /// 在第几个县部署、编进第几军团（None = 新建一个）。
    Deploy(usize, Option<u8>),
    Play(bool),
    Speed(u32),
}

/// 一个座位的信箱。
#[derive(Default)]
pub struct Mail {
    pub shot: Mutex<Arc<Shot>>,
    pub cmds: Mutex<Vec<Cmd>>,
    /// 第几张画面：网络线程据此知道有没有新的。
    seq: AtomicU64,
    online: AtomicBool,
}

impl Mail {
    fn put(&self, s: Shot) {
        *self.shot.lock().unwrap() = Arc::new(s);
        self.seq.fetch_add(1, SeqCst);
    }

    pub fn send(&self, c: Cmd) {
        self.cmds.lock().unwrap().push(c);
    }
}

fn photograph(g: &mut Grand, me: Option<Faction>, staff: Option<&Staff>, note: &str, engine_ms: f32) -> Shot {
    // 亲手指挥时只画看得见的敌军
    let seen: Option<HashSet<usize>> = me.map(|f| g.world.visible_foes(f).into_iter().collect());
    let w = &g.world;
    let mut s = Shot { tick: w.tick, lost: [w.blue_lost, w.red_destroyed], routing: w.routing.len(), engine_ms, over: w.win_reason.clone(), note: note.into(), ..Default::default() };
    let show = |i: usize, u: &Unit| me.is_none_or(|f| f == u.faction) || seen.as_ref().is_some_and(|v| v.contains(&i));
    for (i, u) in w.units.iter().enumerate() {
        let ((c, r), t, red) = (axial_to_offset(u.pos), tpl(u.kind), u.faction == Faction::Red);
        s.count[red as usize] += 1;
        if show(i, u) {
            s.dots.push(Dot {
                col: c as u16,
                row: r as u16,
                red,
                gun: u.kind == UnitKind::Artillery,
                routing: w.is_routing(&u.id),
                marching: !u.path.is_empty(),
                dug: (u.entrench * 100 / ENTRENCH_MAX) as u8,
                strength: (u.strength / t.max_strength * 100.0).ceil() as u8,
                org: (u.morale / t.max_morale * 100.0).ceil() as u8,
                group: unit_battalion(&u.id),
                no: u.id[6..].parse().unwrap_or(0),
            });
        }
    }
    let known: Option<HashSet<(u16, u16)>> = me.map(|_| s.dots.iter().map(|d| (d.col, d.row)).collect());
    s.fights = w.events.iter().map(|e| axial_to_offset(e.at)).map(|(c, r)| (c as u16, r as u16)).filter(|k| known.as_ref().is_none_or(|v| v.contains(k))).collect();
    s.owner = g.sites.iter().map(|x| (x.owner == Faction::Red, x.pool as f32)).collect();
    if let Some(f) = me {
        (s.corps, s.corps_of) = (g.corps[side_no(f)].clone(), g.corps_of[side_no(f)].clone());
    }
    let both = [Faction::Blue, Faction::Red];
    (s.share, s.income) = (both.map(|f| g.share(f)), both.map(|f| g.income(f)));
    (s.industry, s.raised) = (g.industry, g.raised);
    // 占领是公开消息；部署只告诉自己人
    let open = |f: Faction, t: &str| me.is_none_or(|m| m == f) || t.starts_with("占领");
    s.news = g.news.iter().rev().filter(|n| open(n.1, &n.2)).take(6).map(|n| (n.0, n.1 == Faction::Red, n.2.clone(), axial_to_offset(n.3).0, axial_to_offset(n.3).1)).collect();
    if let Some(st) = staff {
        let mine: HashSet<u16> = s.dots.iter().filter(|d| (d.red as usize) == side_no(st.me)).map(|d| d.group).collect();
        s.goals = mine.into_iter().filter_map(|b| st.goal_of(b).map(axial_to_offset).map(|(c, r)| (b, c, r))).collect();
    }
    s
}

struct Room {
    g: Grand,
    staff: [Staff; 2],
    /// 人坐的座位；None = AI。
    seats: [Option<Arc<Mail>>; 2],
    /// 两边都是 AI 时的观众。
    watcher: Option<Arc<Mail>>,
    notes: [String; 2],
    playing: bool,
    speed: u32,
}

impl Room {
    fn new(map: &Nation, seed: u64, seats: [Option<Arc<Mail>>; 2], watcher: Option<Arc<Mail>>, speed: u32) -> Room {
        let staff = [Faction::Blue, Faction::Red].map(|f| Staff::new(f, seats[side_no(f)].is_none()));
        // 有人指挥就先停着，看清形势、下完令再开打
        let playing = watcher.is_some();
        let mut r = Room { g: Grand::new(map, seed), staff, seats, watcher, notes: Default::default(), playing, speed };
        r.publish(0.0);
        r
    }

    fn here(&self) -> [bool; 2] {
        [0, 1].map(|k| self.seats[k].as_ref().is_none_or(|m| m.online.load(SeqCst)))
    }

    fn say(&mut self, text: String) {
        self.notes = [text.clone(), text];
    }

    fn publish(&mut self, ms: f32) {
        let here = self.here();
        for f in [Faction::Blue, Faction::Red] {
            let k = side_no(f);
            if let Some(m) = self.seats[k].clone() {
                let mut s = photograph(&mut self.g, Some(f), Some(&self.staff[k]), &self.notes[k], ms);
                (s.playing, s.speed, s.here) = (self.playing, self.speed, here);
                m.put(s);
            }
        }
        if let Some(m) = &self.watcher {
            let mut s = photograph(&mut self.g, None, None, "", ms);
            (s.playing, s.speed, s.here) = (self.playing, self.speed, here);
            m.put(s);
        }
    }

    fn obey(&mut self, f: Option<Faction>, c: Cmd) {
        let name = f.map_or("", |f| if f == Faction::Blue { "蓝方" } else { "红方" });
        // 暂停、调速：两边都能动，会告诉对方是谁动的
        match c {
            Cmd::Play(v) => {
                self.playing = v;
                return self.say(format!("{name}{}", if v { "继续" } else { "暂停了" }));
            }
            Cmd::Speed(v) => {
                self.speed = v.clamp(1, 60);
                return self.say(format!("{name}把速度调到每秒 {} 回合", self.speed));
            }
            _ => {}
        }
        let Some(f) = f else { return };
        let k = side_no(f);
        let (g, st) = (&mut self.g, &mut self.staff[k]);
        // 只认本方现有的营，编号重复的只算一次
        let own = |b: Vec<u16>, g: &Grand| -> Vec<u16> {
            let live: HashSet<u16> = g.world.units.iter().filter(|u| u.faction == f).map(|u| unit_battalion(&u.id)).collect();
            let ask: std::collections::BTreeSet<u16> = b.into_iter().filter(|b| live.contains(b)).collect();
            ask.into_iter().collect()
        };
        self.notes[k] = match c {
            Cmd::Send(b, c, r) => {
                let b = own(b, g);
                if !(0..g.world.cols).contains(&c) || !(0..g.world.rows).contains(&r) {
                    "目标在地图外".into()
                } else {
                    let ok = st.send(g, &b, offset_to_axial(c, r));
                    if ok == b.len() { format!("{ok} 个营出发") } else { format!("{ok} 个营出发，{} 个营走不到那里", b.len() - ok) }
                }
            }
            Cmd::Halt(b) => {
                let b = own(b, g);
                st.halt(g, &b);
                format!("{} 个营原地固守", b.len())
            }
            Cmd::Release(b) => {
                let b = own(b, g);
                st.release(&b);
                format!("{} 个营交回参谋", b.len())
            }
            Cmd::Auto(v) => {
                st.auto = v;
                if v { "闲着的营交给参谋".into() } else { "全部由你指挥".into() }
            }
            Cmd::Deploy(i, c) => {
                let to = c.unwrap_or(g.corps[k].len().min(249) as u8);
                match g.deploy(f, i, c) {
                    Ok(b) => format!("{}部署了{b}营，编入{}", g.sites[i].name, g.corps[k][to as usize]),
                    Err(e) => e,
                }
            }
            Cmd::Play(_) | Cmd::Speed(_) => unreachable!(),
        };
    }

    /// 处理命令、推进至多一回合。返回这一轮有没有推进。
    fn turn(&mut self) -> bool {
        let t = Instant::now();
        let mut changed = false;
        for k in 0..2 {
            let cmds = self.seats[k].as_ref().map(|m| std::mem::take(&mut *m.cmds.lock().unwrap())).unwrap_or_default();
            for c in cmds {
                self.obey(Some([Faction::Blue, Faction::Red][k]), c);
                changed = true;
            }
        }
        let cmds = self.watcher.as_ref().map(|m| std::mem::take(&mut *m.cmds.lock().unwrap())).unwrap_or_default();
        for c in cmds {
            self.obey(None, c);
            changed = true;
        }
        // 有一方不在就等着
        let run = self.playing && self.here() == [true; 2] && self.g.world.winner.is_none();
        if run {
            for s in &mut self.staff {
                s.command(&mut self.g);
            }
            self.g.advance();
        }
        if run || changed {
            self.publish(t.elapsed().as_secs_f32() * 1e3);
        }
        run
    }

    fn run(mut self, stop: &AtomicBool) {
        let (mut before, mut empty) = (self.here(), Instant::now());
        while !stop.load(SeqCst) {
            let t = Instant::now();
            let run = self.turn();
            let here = self.here();
            if here != before {
                let who = |k: usize| ["蓝方", "红方"][k];
                for k in 0..2 {
                    if here[k] != before[k] {
                        self.say(format!("{}{}", who(k), if here[k] { "进来了" } else { "掉线了，先停下来等" }));
                    }
                }
                before = here;
                self.publish(0.0);
            }
            if self.seats.iter().flatten().any(|m| m.online.load(SeqCst)) || self.watcher.is_some() {
                empty = Instant::now();
            } else if empty.elapsed() > EMPTY_FOR {
                return;
            }
            let beat = if run { Duration::from_secs_f32(1.0 / self.speed as f32) } else { Duration::from_millis(30) };
            std::thread::sleep(beat.saturating_sub(t.elapsed()));
        }
    }
}

/// 单机：房间开在本程序里，`me` 由人指挥（None = 两边都是 AI，只看）。
pub fn solo(map: &Nation, me: Option<Faction>, seed: u64, speed: u32) -> Arc<Mail> {
    let mail = Arc::new(Mail { online: AtomicBool::new(true), ..Default::default() });
    let mut seats = [None, None];
    if let Some(f) = me {
        seats[side_no(f)] = Some(mail.clone());
    }
    let room = Room::new(map, seed, seats, me.is_none().then(|| mail.clone()), speed);
    std::thread::spawn(move || room.run(&AtomicBool::new(false)));
    mail
}

// ------------------------------------------------------------ 联机

#[derive(Serialize, Deserialize)]
struct Hello {
    version: u32,
    /// 房间暗号：两个人填一样的就进同一局。
    room: String,
    red: bool,
    /// 地图指纹：两边地图不同就不让进。
    map: u64,
}

#[derive(Serialize, Deserialize)]
struct Welcome {
    error: Option<String>,
}

fn fingerprint(map: &Nation) -> u64 {
    let t: &Terrain = &map.terrain;
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |b: u8| h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    t.heights().iter().chain(t.ground_map()).for_each(|&b| add(b));
    let points = map.extra.counties.iter().map(|p| (p.1, p.2, p.3)).chain(map.extra.works.iter().map(|p| (p.1, p.2, p.3)));
    points.flat_map(|p| [p.0 as u64, p.1 as u64, p.2.to_bits()]).flat_map(u64::to_le_bytes).for_each(add);
    h
}

/// 一条消息：4 字节长度 + gzip 过的 JSON。
fn write_msg<T: Serialize>(s: &mut TcpStream, v: &T) -> io::Result<()> {
    let mut z = flate2::write::GzEncoder::new(vec![0; 4], flate2::Compression::fast());
    serde_json::to_writer(&mut z, v)?;
    let mut b = z.finish()?;
    let n = (b.len() - 4) as u32;
    b[..4].copy_from_slice(&n.to_le_bytes());
    s.write_all(&b)
}

fn read_msg<T: DeserializeOwned>(s: &mut TcpStream, most: usize) -> io::Result<T> {
    let mut n = [0; 4];
    s.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > most {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "消息太大"));
    }
    let mut b = vec![0; n];
    s.read_exact(&mut b)?;
    let plain = flate2::read::GzDecoder::new(&b[..]).take(if most == MAX_IN { 1 << 20 } else { MAX_PLAIN });
    serde_json::from_reader(io::BufReader::new(plain)).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

type Rooms = Arc<Mutex<HashMap<String, [Arc<Mail>; 2]>>>;

/// 开服务器，一直运行。每个暗号一局，先到的人进来就建房。
pub fn serve(listener: TcpListener, map: Arc<Nation>) -> io::Result<()> {
    let (rooms, clients, print) = (Rooms::default(), Arc::new(AtomicUsize::new(0)), fingerprint(&map));
    for s in listener.incoming() {
        let Ok(s) = s else { continue };
        if clients.load(SeqCst) >= MAX_CLIENTS {
            continue;
        }
        clients.fetch_add(1, SeqCst);
        let (rooms, map, clients) = (rooms.clone(), map.clone(), clients.clone());
        std::thread::spawn(move || {
            let _ = client(s, &rooms, &map, print);
            clients.fetch_sub(1, SeqCst);
        });
    }
    Ok(())
}

/// 找到（或新建）房间，占住座位。
fn sit(h: &Hello, rooms: &Rooms, map: &Arc<Nation>, print: u64) -> Result<Arc<Mail>, String> {
    if h.version != VERSION {
        return Err(format!("版本对不上：服务器 {VERSION}，你的 {}，请换成同一个版本", h.version));
    }
    if h.map != print {
        return Err("地图对不上，请换成同一个版本".into());
    }
    let name = h.room.trim();
    if name.is_empty() || name.chars().count() > 20 {
        return Err("房间暗号要 1 到 20 个字".into());
    }
    let mut all = rooms.lock().unwrap();
    if !all.contains_key(name) {
        if all.len() >= MAX_ROOMS {
            return Err(format!("服务器满了（最多 {MAX_ROOMS} 局），过一会儿再来"));
        }
        let mails: [Arc<Mail>; 2] = Default::default();
        all.insert(name.into(), mails.clone());
        let (rooms, map, key) = (rooms.clone(), map.clone(), name.to_string());
        std::thread::spawn(move || {
            Room::new(&map, random_u64(), mails.map(Some), None, 5).run(&AtomicBool::new(false));
            rooms.lock().unwrap().remove(&key);
        });
    }
    let mail = all[name][h.red as usize].clone();
    if mail.online.swap(true, SeqCst) {
        return Err(format!("{}已经有人了，换一方或者换个暗号", if h.red { "红方" } else { "蓝方" }));
    }
    Ok(mail)
}

fn client(mut s: TcpStream, rooms: &Rooms, map: &Arc<Nation>, print: u64) -> io::Result<()> {
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(LOST))?;
    s.set_write_timeout(Some(LOST))?;
    let hello: Hello = read_msg(&mut s, MAX_IN)?;
    let mail = match sit(&hello, rooms, map, print) {
        Ok(m) => m,
        Err(e) => return write_msg(&mut s, &Welcome { error: Some(e) }),
    };
    let gone = Arc::new(AtomicBool::new(false));
    let mut out = s.try_clone()?;
    let (m, g) = (mail.clone(), gone.clone());
    let writer = std::thread::spawn(move || {
        let mut last = 0;
        let mut go = || -> io::Result<()> {
            write_msg(&mut out, &Welcome { error: None })?;
            while !g.load(SeqCst) {
                let now = m.seq.load(SeqCst);
                if now != last {
                    // 网慢时中间的画面直接跳过，只发最新的
                    last = now;
                    let shot = m.shot.lock().unwrap().clone();
                    write_msg(&mut out, &*shot)?;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Ok(())
        };
        if go().is_err() {
            let _ = out.shutdown(std::net::Shutdown::Both);
        }
    });
    while let Ok(c) = read_msg::<Vec<Cmd>>(&mut s, MAX_IN) {
        let mut q = mail.cmds.lock().unwrap();
        if q.len() + c.len() > 1000 {
            break;
        }
        q.extend(c);
    }
    gone.store(true, SeqCst);
    let _ = s.shutdown(std::net::Shutdown::Both);
    let _ = writer.join();
    mail.online.store(false, SeqCst);
    Ok(())
}

fn dial(addr: &str, h: &Hello) -> io::Result<TcpStream> {
    let at = addr.to_socket_addrs()?.next().ok_or_else(|| io::Error::other(format!("找不到 {addr}")))?;
    let mut s = TcpStream::connect_timeout(&at, Duration::from_secs(6))?;
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(LOST))?;
    s.set_write_timeout(Some(LOST))?;
    write_msg(&mut s, h)?;
    match read_msg::<Welcome>(&mut s, MAX_IN)?.error {
        Some(e) => Err(io::Error::other(e)),
        None => Ok(s),
    }
}

/// 连上服务器的房间，等到第一张画面。之后掉线会自动重连，座位给你留着。
pub fn join(map: &Nation, addr: &str, room: &str, me: Faction) -> io::Result<Arc<Mail>> {
    let addr = if addr.contains(':') { addr.to_string() } else { format!("{addr}:{PORT}") };
    let hello = Hello { version: VERSION, room: room.into(), red: me == Faction::Red, map: fingerprint(map) };
    let mut s = dial(&addr, &hello)?;
    let mail = Arc::new(Mail::default());
    mail.put(read_msg(&mut s, MAX_OUT)?);
    let m = mail.clone();
    std::thread::spawn(move || loop {
        let _ = pump(&mut s, &m);
        let _ = s.shutdown(std::net::Shutdown::Both);
        let mut say = |t: String| {
            let mut x = (**m.shot.lock().unwrap()).clone();
            (x.note, x.playing) = (t, false);
            m.put(x);
        };
        say("和服务器断开了，正在重连……".into());
        s = loop {
            std::thread::sleep(BEAT);
            if Arc::strong_count(&m) == 1 {
                return;
            }
            match dial(&addr, &hello) {
                Ok(s) => break s,
                Err(e) => say(format!("和服务器断开了，正在重连……（{e}）")),
            }
        };
        m.cmds.lock().unwrap().clear();
    });
    Ok(mail)
}

/// 一条连接：一个线程发命令和心跳，这个线程收画面。
fn pump(s: &mut TcpStream, m: &Arc<Mail>) -> io::Result<()> {
    let (mut out, mail, gone) = (s.try_clone()?, m.clone(), Arc::new(AtomicBool::new(false)));
    let g = gone.clone();
    let writer = std::thread::spawn(move || {
        let mut last = Instant::now();
        while !g.load(SeqCst) {
            // 窗口关了（只剩本文件里的两份引用）就挂断
            if Arc::strong_count(&mail) <= 2 {
                let _ = out.shutdown(std::net::Shutdown::Both);
                return;
            }
            let c = std::mem::take(&mut *mail.cmds.lock().unwrap());
            if !c.is_empty() || last.elapsed() > BEAT {
                last = Instant::now();
                if write_msg(&mut out, &c).is_err() {
                    let _ = out.shutdown(std::net::Shutdown::Both);
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    // 暂停时没有新画面，不能拿读超时当掉线
    s.set_read_timeout(None)?;
    let r = loop {
        match read_msg::<Shot>(s, MAX_OUT) {
            Ok(x) => m.put(x),
            Err(e) => break Err(e),
        }
    };
    gone.store(true, SeqCst);
    let _ = writer.join();
    r
}
