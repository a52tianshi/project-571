//! 大地图战争的房间：收命令、推进、按各方视野出画面。单机时房间就在窗口程序里；联机时在服务器上，窗口用 TCP 连。
//! 两种情况窗口拿到的都是一个 [`Mail`]：往里放 [`Cmd`]，从里取 [`Shot`]。看不见的敌军不会放进画面，联机时也就不会发出去。
use crate::pact::{Bid, Pact};
use crate::court::{Job, Offer, Task};
use crate::engine::*;
use crate::tape::Tape;
use crate::grand::{enlist, unit_battalion, unit_company, Grand, Staff, FLAG_TICKS, MILITIA};
use crate::chronicle::Chronicle;
use crate::nation::Nation;
use crate::save;
use crate::terrain::Terrain;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 5712;
/// 对不上就不让进：两边程序版本不同，画面会解不开。
pub const VERSION: u32 = 18;
/// 每张照片带最近多少条战报；窗口自己把它们攒成全程记录。
const NEWS: usize = 60;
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
    /// 哪个势力的（首领的编号）、哪个军阀的（保安团 = 首领）、是他的第几营。
    pub who: u16,
    pub lord: u16,
    pub nth: u16,
    pub gun: bool,
    pub routing: bool,
    pub marching: bool,
    pub dug: u8,
    pub strength: u8,
    pub org: u8,
    /// 补给百分比；别的势力的看不见，是 255。
    pub supply: u8,
    pub group: u16,
    pub no: u8,
}

/// 一座城现在的样子。
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Town {
    pub owner: u16,
    /// 税籍在谁手里；在不在收（不在就存在县里）；谁能在这里征兵。
    pub lord: u16,
    pub taxed: bool,
    /// 是哪个下属刚打下来、等他自己处置的。
    #[serde(default)]
    pub prize: Option<u16>,
    pub recruiter: u16,
    /// 税率（百分之几），还要几天才能改。`law` 是老复盘里的档位，读进来就换算掉。
    #[serde(default)]
    pub rate: u8,
    #[serde(default, skip_serializing)]
    pub law: u8,
    pub law_wait: u8,
    /// 存在县里的税；控制方和税籍那一方看得见，别人是 -1。
    pub held: f32,
    /// 攒了多少人力；别人的城看不见，是 -1。
    pub pool: f32,
    /// 谁在插旗、插了几成（0～1）。
    pub flag: Option<(u16, f32)>,
    /// 控制区里不止一家：谁也插不了旗。
    pub contested: bool,
}

/// 一个军阀的兵和开战以来的开销。
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Tally {
    pub bats: u16,
    pub raised: u32,
    pub lost: u32,
    /// 征兵和补充一共花了 [人力, 工业]；其中补充。
    pub spent: [f32; 2],
    pub refilled: [f32; 2],
    /// 补给花掉的工业。
    pub fed: f32,
    /// 金库里的工业、每天留下的税。
    pub chest: f32,
    pub income: f32,
    /// [直辖, 下属, 保安团] 的（连数，人数）。
    pub force: [(u32, f32); 3],
}

/// 一个军阀的情况，顺序同军阀编号。
#[derive(Clone, Serialize, Deserialize)]
pub struct LordView {
    pub name: String,
    pub up: Option<u16>,
    /// 他的首领。
    pub head: u16,
    pub out: bool,
    /// 首领才有：控制几个县、占全图多少资源。
    pub towns: u16,
    pub share: f32,
    /// 首领才有：直辖全图多少资源；超过一半就赢。
    #[serde(default)]
    pub direct: f32,
    /// 直接收几个县的税。
    pub holds: u8,
    /// 兵和开销；别的势力的看不见，是 None。
    pub tally: Option<Tally>,
    /// 被谁打垮的（在野时有用）。
    pub beaten: Option<u16>,
    /// 用的是哪一派 AI。
    pub ai: String,
    /// None = AI 管着；Some = 有玩家，在不在线。
    pub player: Option<bool>,
    /// 上级交代的差事；别的势力的看不见。
    #[serde(default)]
    pub task: Option<Task>,
    /// 对直属上级的怨气和来由：自己和直属上级才看得见。还要几天才能换旗。
    #[serde(default)]
    pub grudge: Option<f32>,
    #[serde(default)]
    pub why: Vec<(String, f32)>,
    #[serde(default)]
    pub loyal: u8,
    /// 信用（0～100），公开。
    #[serde(default)]
    pub trust: f32,
    /// 首领才有：外界传说他一共有几个嫡系营，误差三成以内。
    #[serde(default)]
    pub rumour: f32,
    /// 正在请求减税；立了誓要反（只有自己知道）。
    #[serde(default)]
    pub plea: bool,
    #[serde(default)]
    pub oath: bool,
}

/// 我方自己才知道的账。观战时没有。
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Books {
    pub units: usize,
    pub guard_men: f64,
    pub industry: f64,
    /// 照现在这样每天 [留下的税, 交给上级的税]。
    pub income: [f64; 2],
    /// 昨天补给花了多少工业。
    pub fed: f64,
    /// 今天还能不能改派收税人（只有首领能）。
    pub can_reassign: bool,
    /// 嫡系自动补充开着没有。
    pub refill: bool,
    /// 最多能有几个嫡系营。
    #[serde(default)]
    pub quota: usize,
    /// 各团的名字；每个营归哪个团；各营的目标。
    pub corps: Vec<String>,
    pub corps_of: HashMap<u16, u16>,
    pub goals: Vec<(u16, i32, i32)>,
    /// 别人劝我的、我劝别人还没答复的；回绝过我的人和还要等几天。
    #[serde(default)]
    pub offers: Vec<Offer>,
    #[serde(default)]
    pub snubs: Vec<(u16, i32)>,
    /// 首领才有：手下谁刚改隶过，还要几天才能再调。
    #[serde(default)]
    pub fixed: Vec<(u16, i32)>,
    /// 我这边和别家还没答复的停战、结盟提议；回绝过我的人和还要等几天。
    #[serde(default)]
    pub bids: Vec<Bid>,
    #[serde(default)]
    pub colds: Vec<(u16, i32)>,
}

/// 房间每回合交出来的一张照片。
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Shot {
    pub tick: i32,
    pub dots: Vec<Dot>,
    /// 交火的格子。
    pub fights: Vec<(u16, u16)>,
    pub engine_ms: f32,
    pub over: String,
    /// 各县，顺序同地图文件；各军阀。
    pub towns: Vec<Town>,
    pub lords: Vec<LordView>,
    pub books: Books,
    /// 各家的停战、结盟，公开。
    #[serde(default)]
    pub pacts: Vec<Pact>,
    pub news: Vec<(i32, u16, String, i32, i32)>,
    pub note: String,
    pub playing: bool,
    /// 每秒几回合。
    pub speed: u32,
    /// 放复盘时：从第几回合到第几回合。
    #[serde(default)]
    pub span: Option<(i32, i32)>,
    /// 在哪张图上打的（`Nation::spec`）；老复盘没有。
    #[serde(default)]
    pub map: String,
}

/// 玩家在窗口里下的命令，交给房间执行。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Cmd {
    Send(Vec<u16>, i32, i32),
    Halt(Vec<u16>),
    Release(Vec<u16>),
    Auto(bool),
    /// 在第几个县部署、编进第几团（None = 新建一个）。
    Deploy(usize, Option<u16>),
    /// 同上，部署的是炮营。
    Battery(usize, Option<u16>),
    /// 嫡系要不要自动补充。
    Refill(bool),
    /// 第几个县的税改派给哪个军阀、定多少税率。
    Reassign(usize, u16, u8),
    /// 第几个县的税率改成百分之几。
    Law(usize, u8),
    /// 拨出一个县和一个营，提拔新军阀（None）或者起用在野的；定多少税率。
    Appoint(usize, u16, Option<u16>, u8),
    /// 劝独立军阀归顺（首领还能策反别家的下属），答应送多少工业，来了挂在谁名下（None = 自动）；答复某人的劝说。
    Woo(u16, f64, Option<u16>),
    /// 首领把隔层的下属改隶：谁、改归谁直属。
    Shift(u16, u16),
    Answer(u16, bool),
    /// 首领找别家首领谈：停战（false）或结盟（true）；答复别人的提议；宣布毁约。
    Parley(u16, bool),
    Treat(u16, bool),
    Denounce(u16),
    /// 给直属下属派差事（None = 自便）；下属答复照不照办。
    Task(u16, Option<Job>),
    Reply(bool),
    /// 拨工业、拨一个营给直属下属。
    Give(u16, f64),
    Lend(u16, u16),
    /// 下属脱离上级；立誓（反悔）和同僚一起反；请求减税。
    Secede,
    Swear(bool),
    Plead,
    Play(bool),
    Speed(u32),
    /// 放复盘时跳到第几回合。
    Seek(i32),
}

/// 一个座位的信箱。
#[derive(Default)]
pub struct Mail {
    pub shot: Mutex<Arc<Shot>>,
    pub cmds: Mutex<Vec<Cmd>>,
    /// 第几张画面：网络线程据此知道有没有新的。
    seq: AtomicU64,
    online: AtomicBool,
    /// 单机：要存到哪；存好了没有。联机的房间在服务器上，不理这个。
    file: Mutex<Option<PathBuf>>,
    filed: Mutex<Option<Result<PathBuf, String>>>,
}

impl Mail {
    fn put(&self, s: Shot) {
        *self.shot.lock().unwrap() = Arc::new(s);
        self.seq.fetch_add(1, SeqCst);
    }

    /// 叫房间存档。存好以后 `filed` 里有结果。
    pub fn save(&self, file: PathBuf) {
        *self.file.lock().unwrap() = Some(file);
    }

    /// 上次存档的结果，取走就没了。
    pub fn filed(&self) -> Option<Result<PathBuf, String>> {
        self.filed.lock().unwrap().take()
    }

    pub fn send(&self, c: Cmd) {
        self.cmds.lock().unwrap().push(c);
    }
}

/// 看得见的兵牌。`show(第几个, 部队)` 决定画不画；`me` = 从哪一方看，别家的补给看不见。
pub(crate) fn dots(g: &Grand, show: impl Fn(usize, &Unit) -> bool + Sync, me: Option<Faction>) -> Vec<Dot> {
    let w = &g.world;
    let all: Vec<usize> = (0..w.units.len()).collect();
    spread_if(4000, &all, |&i| {
        let u = &w.units[i];
        if !show(i, u) {
            return None;
        }
        let ((c, r), t) = (axial_to_offset(u.pos), tpl(u.kind));
        let bat = g.bats.get(&unit_battalion(&u.id)).filter(|_| unit_battalion(&u.id) < MILITIA);
        Some(Dot {
            col: c as u16,
            row: r as u16,
            who: u.faction.0,
            lord: bat.map_or(u.faction.0, |b| b.lord),
            nth: bat.map_or(0, |b| b.nth),
            gun: u.kind == UnitKind::Artillery,
            routing: w.is_routing(&u.id),
            marching: !u.path.is_empty(),
            dug: (u.entrench * 100 / ENTRENCH_MAX) as u8,
            strength: (u.strength / t.max_strength * 100.0).ceil() as u8,
            org: (u.morale / t.max_morale * 100.0).ceil() as u8,
            supply: if me.is_none_or(|f| f == u.faction) { (u.supply / t.max_supply * 100.0).ceil() as u8 } else { 255 },
            group: unit_battalion(&u.id),
            no: unit_company(&u.id),
        })
    })
    .into_iter()
    .flatten()
    .collect()
}

/// 第 `i` 个县现在的样子。
pub(crate) fn town(g: &Grand, i: usize, me: Option<Faction>) -> Town {
    let (x, mine) = (&g.sites[i], |f: Faction| me.is_none_or(|m| m == f));
    let taxed = g.taxed(i).is_some();
    let known = !taxed && (mine(x.owner) || mine(g.head(x.lord)));
    Town {
        owner: x.owner.0,
        lord: x.lord,
        taxed,
        prize: g.prize(i).filter(|_| mine(x.owner)),
        recruiter: g.recruiter(i),
        rate: x.law,
        law: 0,
        law_wait: g.law_wait(i) as u8,
        held: if known { x.tax as f32 } else { -1.0 },
        pool: if mine(x.owner) { x.pool as f32 } else { -1.0 },
        flag: x.flag.map(|(f, n)| (f.0, n as f32 / FLAG_TICKS as f32)),
        contested: x.contested,
    }
}

pub(crate) fn photograph(g: &mut Grand, lord: Option<u16>, staff: Option<&Staff>, note: &str, engine_ms: f32) -> Shot {
    let me = lord.map(|k| g.head(k));
    // 亲手指挥时只画看得见的敌军
    let seen: Option<HashSet<usize>> = me.map(|f| g.world.visible_foes(f).into_iter().chain(g.revealed.iter().filter(|x| x.0 == f).map(|x| x.1)).collect());
    let w = &g.world;
    let mut s = Shot { tick: w.tick, engine_ms, over: w.win_reason.clone(), note: note.into(), map: g.map.clone(), ..Default::default() };
    let show = |i: usize, u: &Unit| me.is_none_or(|f| f == u.faction) || seen.as_ref().is_some_and(|v| v.contains(&i));
    s.dots = dots(g, show, me);
    let known: Option<HashSet<(u16, u16)>> = me.map(|_| s.dots.iter().map(|d| (d.col, d.row)).collect());
    s.fights = w.events.iter().map(|e| axial_to_offset(e.at)).map(|(c, r)| (c as u16, r as u16)).filter(|k| known.as_ref().is_none_or(|v| v.contains(k))).collect();
    let mine = |f: Faction| me.is_none_or(|m| m == f);
    s.pacts = g.pacts.clone();
    s.towns = (0..g.sites.len()).map(|i| town(g, i, me)).collect();
    let (share, direct, force, income) = (g.shares(), g.direct(), g.forces(), g.daily());
    // 每家几个县、收几个县的税、几个营，一次数完
    let mut n = vec![[0u16; 3]; g.lords.len()];
    for (i, x) in g.sites.iter().enumerate() {
        n[x.owner.0 as usize][0] += 1;
        if let Some(k) = g.taxed(i) {
            n[k as usize][1] += 1;
        }
    }
    g.bats.values().for_each(|b| n[b.lord as usize][2] += 1);
    // 怨气只有本人和直属上级知道；观战都看得见
    let close = |k: usize| lord.is_none_or(|m| m as usize == k || g.lords[k].up == Some(m));
    s.lords = g.lords.iter().enumerate().map(|(k, l)| {
        let (id, head) = (k as u16, g.head(k as u16));
        LordView {
            name: l.name.clone(),
            up: l.up,
            head: head.0,
            out: l.out,
            towns: n[k][0],
            share: share[k] as f32,
            direct: direct[k] as f32,
            holds: n[k][1] as u8,
            tally: mine(head).then(|| Tally { bats: n[k][2], raised: l.raised, lost: l.lost, spent: l.spent.map(|v| v as f32), refilled: l.refilled.map(|v| v as f32), fed: l.fed as f32, chest: l.industry as f32, income: income[k][0] as f32, force: force[k].map(|x| (x.0, x.1 as f32)) }),
            beaten: l.beaten,
            ai: g.ai.get(k).map_or(String::new(), |a| crate::brains::title(a).into()),
            player: None,
            task: l.task.clone().filter(|_| mine(head)),
            grudge: (l.up.is_some() && close(k)).then_some(l.grudge as f32),
            why: if close(k) { l.why.iter().map(|(w, x)| (w.to_string(), *x as f32)).collect() } else { Vec::new() },
            loyal: g.loyal(id) as u8,
            trust: l.trust as f32,
            rumour: if l.up.is_none() && !l.out { (g.rumour(k as u16) / crate::grand::BATTALION as f64) as f32 } else { 0.0 },
            plea: l.plea.is_some() && close(k),
            oath: l.oath.is_some() && lord.is_none_or(|m| m == id),
        }
    }).collect();
    // 占领、下野是公开消息；征兵、任免只告诉自己人
    s.news = g.news.iter().rev().filter(|n| mine(g.head(n.1)) || ["从", "归顺", "倒戈", "独立", "起兵", "和", "撕毁"].iter().any(|w| n.2.starts_with(w)) || n.2.ends_with("下野了")).take(NEWS).map(|n| (n.0, n.1, n.2.clone(), axial_to_offset(n.3).0, axial_to_offset(n.3).1)).collect();
    if let Some(k) = lord {
        let l = &g.lords[k as usize];
        let own: HashSet<u16> = g.bats.iter().filter(|(_, b)| b.lord == k).map(|(&b, _)| b).collect();
        let goals = staff.map(|st| own.iter().filter_map(|&b| st.goal_of(b).map(axial_to_offset).map(|(c, r)| (b, c, r))).collect()).unwrap_or_default();
        s.books = Books {
            units: s.dots.iter().filter(|d| own.contains(&d.group)).count(),
            guard_men: l.guard_men,
            industry: l.industry,
            income: g.daily()[k as usize],
            fed: l.fed_day,
            can_reassign: l.up.is_none() && g.can_reassign(k),
            refill: !l.no_refill,
            quota: g.quota(k),
            corps: l.corps.clone(),
            corps_of: g.bats.iter().filter(|(_, b)| b.lord == k).map(|(&n, b)| (n, b.corps)).collect(),
            goals,
            offers: g.offers.iter().filter(|o| g.head(o.from) == g.head(k) || o.to == k).cloned().collect(),
            snubs: (0..g.lords.len() as u16).map(|x| (x, g.snubbed(k, x))).filter(|x| x.1 > 0).collect(),
            fixed: (0..g.lords.len() as u16).filter(|&x| g.head(x).0 == k).map(|x| (x, g.fixed(x))).filter(|x| x.1 > 0).collect(),
            bids: g.bids.iter().filter(|b| b.from == k || b.to == k).cloned().collect(),
            colds: if g.colds.is_empty() { Vec::new() } else { (0..g.lords.len() as u16).map(|x| (x, g.cold(k, x))).filter(|x| x.1 > 0).collect() },
        };
    }
    s
}

/// 人坐的座位：军阀编号 → 信箱。没人坐的由 AI 管。
type Seats = Arc<Mutex<BTreeMap<u16, Arc<Mail>>>>;

struct Room {
    g: Grand,
    staff: Vec<Staff>,
    seats: Seats,
    /// 上一轮每个座位上的人在不在；玩家有没有把闲着的营交给参谋。
    here: BTreeMap<u16, bool>,
    handed: HashMap<u16, bool>,
    /// 只看不下令的观众。
    watcher: Option<Arc<Mail>>,
    notes: HashMap<u16, String>,
    /// 复盘存到哪（None = 不存）；开始走了才建文件夹。
    save: Option<PathBuf>,
    record: Option<Chronicle>,
    playing: bool,
    speed: u32,
}

impl Room {
    fn new(map: &Nation, seed: u64, seats: Seats, watcher: Option<Arc<Mail>>, speed: u32, playing: bool) -> Room {
        let mut g = Grand::new(map, seed);
        let mut staff = Vec::new();
        enlist(&mut staff, &mut g);
        Room::open(g, staff, HashMap::new(), seats, watcher, speed, playing)
    }

    fn open(g: Grand, staff: Vec<Staff>, handed: HashMap<u16, bool>, seats: Seats, watcher: Option<Arc<Mail>>, speed: u32, playing: bool) -> Room {
        let mut r = Room { g, staff, seats, here: BTreeMap::new(), handed, watcher, notes: HashMap::new(), save: None, record: None, playing, speed };
        r.roll_call();
        r.publish(0.0);
        r
    }

    /// 点名：谁来了、谁掉线了。掉线就先停下；别人要是接着打，掉线的由 AI 代管，回来再交还。返回有没有变化。
    fn roll_call(&mut self) -> bool {
        let now: BTreeMap<u16, bool> = self.seats.lock().unwrap().iter().map(|(&k, m)| (k, m.online.load(SeqCst))).collect();
        if now == self.here {
            return false;
        }
        let first = self.here.is_empty();
        let mut said = Vec::new();
        for (&k, &on) in &now {
            if self.here.get(&k).copied().unwrap_or(false) == on {
                continue;
            }
            self.g.lords[k as usize].human = true;
            let st = &mut self.staff[k as usize];
            (st.auto, st.deploys) = if on { (self.handed.get(&k).copied().unwrap_or(false), false) } else { (true, true) };
            if on {
                said.push(format!("{}由玩家指挥", self.g.lords[k as usize].name));
            } else {
                self.playing = false;
                said.push(format!("{}掉线了，先停下；接着播放就由 AI 代管", self.g.lords[k as usize].name));
            }
        }
        self.here = now;
        if !first && !said.is_empty() {
            self.say(said.join("；"));
        }
        true
    }

    fn say(&mut self, text: String) {
        for &k in self.here.keys() {
            self.notes.insert(k, text.clone());
        }
    }

    fn publish(&mut self, ms: f32) {
        let seats: Vec<(u16, Arc<Mail>)> = self.seats.lock().unwrap().iter().map(|(&k, m)| (k, m.clone())).collect();
        let to = seats.into_iter().map(|(k, m)| (Some(k), m)).chain(self.watcher.clone().map(|m| (None, m)));
        for (k, m) in to {
            let note = k.and_then(|k| self.notes.get(&k)).cloned().unwrap_or_default();
            let mut s = photograph(&mut self.g, k, k.map(|k| &self.staff[k as usize]), &note, ms);
            (s.playing, s.speed) = (self.playing, self.speed);
            for (&k, &on) in &self.here {
                s.lords[k as usize].player = Some(on);
            }
            m.put(s);
        }
    }

    fn obey(&mut self, k: Option<u16>, c: Cmd) {
        let name = k.map_or(String::new(), |k| self.g.lords[k as usize].name.clone());
        // 暂停、调速：谁都能动，会告诉大家是谁动的
        match c {
            Cmd::Play(v) => {
                self.playing = v;
                return self.say(format!("{name}{}", if v { "继续" } else { "暂停了" }));
            }
            Cmd::Seek(_) => return,
            Cmd::Speed(v) => {
                self.speed = v.clamp(1, 60);
                return self.say(format!("{name}把速度调到每秒 {} 回合", self.speed));
            }
            _ => {}
        }
        let Some(k) = k else { return };
        if let Cmd::Auto(v) = c {
            self.handed.insert(k, v);
        }
        let note = self.staff[k as usize].obey(&mut self.g, c).unwrap_or_else(|e| e);
        self.notes.insert(k, note);
    }

    /// 处理命令、推进至多一回合。返回这一轮有没有推进。
    fn turn(&mut self) -> bool {
        let t = Instant::now();
        let mut changed = self.roll_call();
        let mut cmds: Vec<(Option<u16>, Cmd)> = Vec::new();
        for (&k, m) in self.seats.lock().unwrap().iter() {
            cmds.extend(std::mem::take(&mut *m.cmds.lock().unwrap()).into_iter().map(|c| (Some(k), c)));
        }
        if let Some(m) = &self.watcher {
            cmds.extend(std::mem::take(&mut *m.cmds.lock().unwrap()).into_iter().map(|c| (None, c)));
        }
        for (f, c) in cmds {
            self.obey(f, c);
            changed = true;
        }
        let run = self.playing && self.g.world.winner.is_none();
        if run {
            enlist(&mut self.staff, &mut self.g);
            crate::grand::turn(&mut self.staff, &mut self.g);
            self.g.advance();
            self.write_down();
        }
        if run || changed {
            self.publish(t.elapsed().as_secs_f32() * 1e3);
        }
        run
    }

    /// 记复盘。存不了就说一声，不耽误打仗。
    fn write_down(&mut self) {
        if let Some(dir) = self.save.take() {
            let seed = self.g.seed();
            match Chronicle::new(&dir, &mut self.g, seed) {
                Ok(c) => self.record = Some(c),
                Err(e) => self.say(format!("复盘存不了：{e}")),
            }
        }
        let Some(c) = &mut self.record else {
            self.staff.iter_mut().for_each(|s| s.log.clear());
            return;
        };
        let over = self.g.world.winner.is_some();
        let mut r = c.step(&mut self.g, &mut self.staff);
        if r.is_ok() && (over || self.g.world.tick % crate::grand::DAY as i32 == 0) {
            r = c.report(&self.g);
        }
        if let Err(e) = r {
            self.record = None;
            self.say(format!("复盘存到一半出错，后面的不存了：{e}"));
        }
    }

    /// 单机窗口叫存档就存。抄一份很快，压缩、写文件放到别的线程，不耽误打仗。
    fn file(&mut self) {
        let asked: Vec<(Option<u16>, Arc<Mail>)> = self.seats.lock().unwrap().iter().map(|(&k, m)| (Some(k), m.clone())).chain(self.watcher.clone().map(|m| (None, m))).collect();
        for (k, m) in asked {
            let Some(path) = m.file.lock().unwrap().take() else { continue };
            let (card, body) = (save::card(&self.g, k), save::freeze(&self.g, &self.staff, &self.handed));
            // 只拿着结果箱的弱引用：窗口关没关是数引用的
            let m = Arc::downgrade(&m);
            std::thread::spawn(move || {
                let r = body.and_then(|b| save::write(&path, &card, &b));
                if let Some(m) = m.upgrade() {
                    *m.filed.lock().unwrap() = Some(r.map(|_| path).map_err(|e| e.to_string()));
                }
            });
        }
    }

    /// 一直跑到没人要：单机是窗口关了，联机是所有人离开超过 `EMPTY_FOR`。
    fn run(mut self, local: bool) {
        let mut empty = Instant::now();
        // 下一回合该在什么时候走
        let mut due = Instant::now();
        loop {
            let run = self.turn();
            if local {
                self.file();
                // 只剩房间自己的引用 = 窗口不看了
                let gone = self.watcher.as_ref().is_none_or(|m| Arc::strong_count(m) == 1) && self.seats.lock().unwrap().values().all(|m| Arc::strong_count(m) == 1);
                if gone {
                    if let Some(c) = &mut self.record {
                        let _ = c.report(&self.g);
                    }
                    return;
                }
            } else if self.here.values().any(|&on| on) {
                empty = Instant::now();
            } else if empty.elapsed() > EMPTY_FOR {
                return;
            }
            let now = Instant::now();
            due = if run {
                // 窗口不在前台时，系统会让我们睡过头：醒来把欠的回合补上，最多补半秒
                (due + Duration::from_secs_f32(1.0 / self.speed as f32)).max(now.checked_sub(Duration::from_millis(500)).unwrap_or(now))
            } else {
                now + Duration::from_millis(30)
            };
            std::thread::sleep(due.saturating_duration_since(now));
        }
    }
}

/// 单机：房间开在本程序里，`me` 由人指挥（None = 全是 AI，只看）。`playing` = 一开始就走。
pub fn solo(map: &Nation, me: Option<u16>, seed: u64, speed: u32, playing: bool, save: Option<PathBuf>) -> Arc<Mail> {
    let mail = Arc::new(Mail { online: AtomicBool::new(true), ..Default::default() });
    let seats = Seats::default();
    if let Some(k) = me {
        seats.lock().unwrap().insert(k, mail.clone());
    }
    let mut room = Room::new(map, seed, seats, me.is_none().then(|| mail.clone()), speed, playing);
    room.save = save;
    std::thread::spawn(move || room.run(true));
    mail
}

/// 接着打存档里的那一局：先停着，坐回原来的位子。`record` = 新的复盘存在哪，从读档这一刻录起。
pub fn resume(game: save::Game, speed: u32, record: Option<PathBuf>) -> Arc<Mail> {
    let mail = Arc::new(Mail { online: AtomicBool::new(true), ..Default::default() });
    let seats = Seats::default();
    let save::Game { card, g, staff, handed } = game;
    if let Some(k) = card.me {
        seats.lock().unwrap().insert(k, mail.clone());
    }
    let mut room = Room::open(g, staff, handed, seats, card.me.is_none().then(|| mail.clone()), speed, false);
    room.save = record;
    std::thread::spawn(move || room.run(true));
    mail
}

/// 放复盘：只认播放、暂停、调速、跳转。
pub fn replay(mut tape: Tape, speed: u32, playing: bool) -> Arc<Mail> {
    let mail = Arc::new(Mail { online: AtomicBool::new(true), ..Default::default() });
    let span = tape.span();
    let m = mail.clone();
    let mut show = move |tick: i32, playing: bool, speed: u32| match tape.at(tick) {
        Ok(mut s) => {
            (s.span, s.playing, s.speed) = (Some(span), playing, speed);
            m.put(s);
        }
        Err(e) => eprintln!("第 {tick} 回合放不出来：{e}"),
    };
    show(span.0, playing, speed);
    let m = mail.clone();
    std::thread::spawn(move || {
        let (mut at, mut now, mut playing, mut speed, mut last) = (span.0 as f64, span.0, playing, speed, Instant::now());
        while Arc::strong_count(&m) > 2 {
            let cmds = std::mem::take(&mut *m.cmds.lock().unwrap());
            let changed = !cmds.is_empty();
            for c in cmds {
                match c {
                    Cmd::Play(v) => {
                        playing = v;
                        if v && at >= span.1 as f64 {
                            at = span.0 as f64;
                        }
                    }
                    Cmd::Speed(v) => speed = v.clamp(1, 20_000),
                    Cmd::Seek(t) => at = t.clamp(span.0, span.1) as f64,
                    _ => {}
                }
            }
            if playing {
                at = (at + last.elapsed().as_secs_f64() * speed as f64).min(span.1 as f64);
                playing = at < span.1 as f64;
            }
            last = Instant::now();
            let i = at as i32;
            if changed || i != now || !playing && m.shot.lock().unwrap().playing {
                show(i, playing, speed);
                now = i;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    });
    mail
}

// ------------------------------------------------------------ 联机

#[derive(Serialize, Deserialize)]
struct Hello {
    version: u32,
    /// 房间暗号：两个人填一样的就进同一局。
    room: String,
    /// 要当哪个县的军阀（县的序号）。
    power: u16,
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

type Rooms = Arc<Mutex<HashMap<String, Seats>>>;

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

/// 找到（或新建）房间，占住座位。同一个暗号里，每个势力坐一个人，没人坐的是 AI。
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
    if h.power as usize >= map.extra.counties.len() {
        return Err("没有这个势力".into());
    }
    let mut all = rooms.lock().unwrap();
    if !all.contains_key(name) {
        if all.len() >= MAX_ROOMS {
            return Err(format!("服务器满了（最多 {MAX_ROOMS} 局），过一会儿再来"));
        }
        let seats = Seats::default();
        all.insert(name.into(), seats.clone());
        let (rooms, map, key) = (rooms.clone(), map.clone(), name.to_string());
        std::thread::spawn(move || {
            Room::new(&map, random_u64(), seats, None, 5, false).run(false);
            rooms.lock().unwrap().remove(&key);
        });
    }
    let mail = all[name].lock().unwrap().entry(h.power).or_default().clone();
    if mail.online.swap(true, SeqCst) {
        return Err(format!("{}已经有人了，换一个势力或者换个暗号", map.power_name(h.power as usize)));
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
pub fn join(map: &Nation, addr: &str, room: &str, me: u16) -> io::Result<Arc<Mail>> {
    let addr = if addr.contains(':') { addr.to_string() } else { format!("{addr}:{PORT}") };
    let hello = Hello { version: VERSION, room: room.into(), power: me, map: fingerprint(map) };
    let mut s = dial(&addr, &hello)?;
    let mail = Arc::new(Mail::default());
    mail.put(read_msg(&mut s, MAX_OUT)?);
    let m = mail.clone();
    std::thread::spawn(move || loop {
        let _ = pump(&mut s, &m);
        let _ = s.shutdown(std::net::Shutdown::Both);
        let say = |t: String| {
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
