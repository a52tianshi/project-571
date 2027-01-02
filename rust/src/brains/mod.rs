//! 大地图战争的各派 AI。一个势力（首领和他的各级下属）用同一派 AI，每个军阀各有一个独立的脑子。
//!
//! 规矩：AI 和玩家用同一双眼、同一双手。每隔 [`EVERY`] 回合拿到一张带迷雾的局势 [`View`]，交回一串 [`Cmd`]（玩家在窗口里点的也是这些命令）。
//! 怎么沿路线行军、接敌、分头清城，由参谋部（`grand::Staff`）统一代劳，AI 只管把哪个营派去哪个县、在哪征兵、派谁收税。
//! 加一派：新建一个文件，实现 [`Brain`]，登记到 [`ALL`]。
mod claude;
mod court;
mod gemini;
mod gpt;
mod hermes;
mod pact;
mod revolt;

pub(crate) use revolt::Plan;

use crate::court::{Job, Task};
use crate::engine::*;
use crate::grand::*;
use crate::room::Cmd;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// 隔多少回合想一次（16 回合 = 1 小时）。
pub const EVERY: i32 = 16;
/// 派往县城的路线最远多少格（约 65 公里）；更远的要一站一站走，见 [`View::hop`]。
pub const FAR: i32 = 130;
/// `View::nigh` 里算“邻县”的距离。
pub const NIGH: i32 = 65;

pub trait Brain: Send + Sync {
    /// 看局势，下命令。命令按先后执行；办不到的会跳过，原因下次写在 `View::refused` 里。
    /// 必须是确定的：同样的局势给同样的命令，不许用系统时间、系统随机数、文件、网络。
    fn think(&mut self, v: &View) -> Vec<Cmd>;
    /// 首领 `from` 提议停战（`ally` = 结盟），答不答应；不答应给个理由。默认用各派共用的 [`View::weigh_pact`]。
    fn treat(&self, v: &View, from: u16, ally: bool) -> Result<(), &'static str> {
        v.weigh_pact(from, ally)
    }
    /// 每天一次：找谁谈停战、结盟。默认用共用的 [`View::parley`]。毁约（`Cmd::Denounce`）在 `think` 里随时可以下。
    fn parley(&self, v: &View) -> Vec<Cmd> {
        v.parley()
    }
    /// 存档、读档：脑子里记着的全部东西。用 `keeps!()` 写。
    fn save(&self) -> serde_json::Value;
    fn load(&mut self, v: serde_json::Value) -> serde_json::Result<()>;
}

/// `Brain` 的存档、读档：结构体能 `Serialize`、`Deserialize` 就行。
macro_rules! keeps {
    () => {
        fn save(&self) -> serde_json::Value {
            serde_json::to_value(self).expect("AI 的记忆都写得成 JSON")
        }
        fn load(&mut self, v: serde_json::Value) -> serde_json::Result<()> {
            *self = serde_json::from_value(v)?;
            Ok(())
        }
    };
}
use keeps;

/// 一派 AI：编号、中文名、怎么造。
pub struct School {
    pub id: &'static str,
    pub name: &'static str,
    pub make: fn() -> Box<dyn Brain>,
}

/// 内置的老参谋：不走 [`Brain`]，写在 `grand::Staff` 里，留作对照。
pub const OLD: &str = "old";

pub const ALL: &[School] = &[
    School { id: "claude", name: "集中决战", make: || Box::new(claude::Claude::default()) },
    School { id: "gpt", name: "经略派", make: || Box::new(gpt::Steward::default()) },
    School { id: "gemini", name: "疾风袭虚", make: || Box::new(gemini::Gemini::default()) },
    School { id: "hermes", name: "后发制人", make: || Box::new(hermes::Hermes::default()) },
];

pub fn school(id: &str) -> Option<&'static School> {
    ALL.iter().find(|s| s.id == id)
}

/// 界面上显示的名字。
pub fn title(id: &str) -> &str {
    if id == OLD { "老参谋" } else { school(id).map_or(id, |s| s.name) }
}

/// 全部可用的编号，老参谋在前。
pub fn ids() -> Vec<&'static str> {
    std::iter::once(OLD).chain(ALL.iter().map(|s| s.id)).collect()
}

/// 一个县。归谁、谁在插旗、人口产出是公开的；别人的存粮存税看不见，是 -1。
#[derive(Clone, Copy, Debug)]
pub struct Town {
    pub at: Axial,
    /// 每天产多少人力、多少工业。
    pub men: f64,
    pub ind: f64,
    /// 占全图资源的几成（人力、工业各算份额再平均）；直辖的加起来超过 0.5 就赢。
    pub worth: f64,
    /// 城区加市中心一共几格：要把这一整片清干净才能插旗。
    pub size: usize,
    /// 控制它的首领；收税的军阀；他收不收得到；谁能在这里征兵。
    pub owner: u16,
    pub lord: u16,
    pub taxed: bool,
    /// 是哪个下属刚打下来、等他自己处置的；首领抢先派给别人，他记仇。
    pub prize: Option<u16>,
    pub recruiter: u16,
    /// 税率，百分之几。
    pub law: u8,
    pub law_wait: i32,
    /// 存着没收的税、攒下的人力、人力上限。
    pub held: f64,
    pub pool: f64,
    pub cap: f64,
    /// 谁在插旗、插了几成（0～1）。
    pub flag: Option<(u16, f64)>,
    /// 控制区里不止一家。
    pub contested: bool,
    /// 保安团有几个连：自己这边的是实数，别人的是按公开消息估的（没易手过 = 满编 12）。
    pub guard: f64,
}

/// 自己的一个嫡系营（满编 10 个连）。
#[derive(Clone, Debug)]
pub struct Bat {
    pub id: u16,
    pub corps: u16,
    /// 编制里几个炮兵连（普通营 1，炮营 4）。
    pub guns: u8,
    pub at: Axial,
    /// 离得最近的县。
    pub near: usize,
    /// 还剩几个连；加起来相当于几个满员的连。
    pub companies: usize,
    pub men: f64,
    /// 平均组织度、平均补给（0～1）；溃退的有几个连。补给不到 0.5 攻击打折。
    pub org: f64,
    pub food: f64,
    pub routing: usize,
    /// 正奉命去哪里；到了以后目标还在，直到改派或者 Halt。
    pub goal: Option<Axial>,
}

/// 看得见的一个敌军连。
#[derive(Clone, Debug)]
pub struct Foe {
    pub who: u16,
    pub at: Axial,
    pub gun: bool,
    pub militia: bool,
    /// 兵力还剩几成。
    pub men: f64,
}

/// 同势力别的军阀的一个营。
#[derive(Clone, Debug)]
pub struct Ally {
    pub lord: u16,
    pub at: Axial,
    pub men: f64,
}

#[derive(Clone, Debug)]
pub struct Power {
    /// 他的首领、直属上级。
    pub head: u16,
    pub up: Option<u16>,
    pub out: bool,
    /// 首领才有：控制几个县、占全图几成资源。
    pub towns: usize,
    pub share: f64,
    /// 首领才有：直辖全图几成资源。
    pub direct: f64,
    /// 首领才有：外界传说他一共有几个嫡系连，误差三成以内，见 `Grand::rumour`。
    pub rumour: f64,
    /// 直接收几个县的税、带几个下属军阀。
    pub holds: usize,
    pub subs: usize,
    /// 他这一支（连同手下）收税的县数；最多带几个直属下属；刚改隶过，还不能再调。
    pub clan: usize,
    pub most: usize,
    pub fixed: bool,
    /// 几个嫡系营；别的势力的看不见。
    pub bats: Option<usize>,
    /// 金库里的工业；别的势力的看不见。
    pub chest: Option<f64>,
    /// 手上的差事；别的势力的看不见。
    pub job: Option<Job>,
    /// 对上级的怨气：自己、自己的直属下属、同一个上级的同僚才看得见。在请求减税。
    pub grudge: Option<f64>,
    pub plea: bool,
    /// 今天已经被拨款消了多少怨气（一天最多 10）；是被我这边打垮的，不肯来。
    pub eased: f64,
    pub sulky: bool,
    /// 还能不能请求减税。
    pub may_plead: bool,
    /// 信用（0～100）；刚换过旗，还不能再换。
    pub trust: f64,
    /// 有几个盟友，公开。
    pub allies: usize,
    pub settled: bool,
    pub human: bool,
}

/// 和某家的约：是不是盟友、还剩几天、有没有人宣布毁约。
#[derive(Clone, Copy, Debug)]
pub struct Tie {
    pub ally: bool,
    pub left: i32,
    pub broken: bool,
}

pub struct View<'a> {
    pub tick: i32,
    /// 开战第几天（带小数）。
    pub day: f64,
    pub night: bool,
    /// 我的编号；我这边首领的编号。相等 = 我就是首领。
    pub me: u16,
    pub head: u16,
    pub towns: Vec<Town>,
    /// 各势力占着哪些县；每个县 `NIGH` 格以内的邻县。都从小到大。
    pub seats: &'a [Vec<usize>],
    /// （收税的军阀，县），排好序，见 `held_by`。
    taxes: &'a [(u16, usize)],
    pub nigh: std::sync::Arc<Vec<Vec<u16>>>,
    pub lords: Vec<Power>,
    /// 归自己调动的嫡系营；正在给上级办差的不在里面，只记个数 `away`。
    pub bats: Vec<Bat>,
    pub away: usize,
    pub allies: Vec<Ally>,
    pub foes: Vec<Foe>,
    /// 眼下看得见的守军：（哪个别家的县，县主的兵相当于几个满员连，其中嫡系）。
    pub(crate) garrisons: Vec<(usize, f64, f64)>,
    /// 金库（工业）；每天 [留下的税, 上缴的税]；昨天补给花了多少。
    pub industry: f64,
    pub income: [f64; 2],
    pub fed: f64,
    /// 各团几个营（一个团最多 4 个营）。
    pub corps: Vec<usize>,
    /// 我最多能有几个嫡系营：16 个起，手下每有一个 100% 上缴的县多一个，最多 128 个。
    pub quota: usize,
    pub refill: bool,
    /// 首领今天还能不能换掉现任收税人（一天一个）；空着的县随时能派人。
    pub can_reassign: bool,
    /// 谁在劝我归顺、送多少工业；我现在不能去劝的人（等答复，或刚回绝过）。
    pub offers: Vec<(u16, f64)>,
    pub closed: Vec<u16>,
    /// 我这边首领和谁停战、结盟；谁来找我谈（是不是结盟）；刚回绝过我、现在谈不了的人。
    pub ties: HashMap<u16, Tie>,
    pub bids: Vec<(u16, bool)>,
    pub cold: Vec<u16>,
    /// 还有没有位子提拔新人；没有就只能起用在野的，见 [`View::recruit`]。
    pub can_promote: bool,
    /// 我这边最近：3 天里吃了亏；10 天里资源少了一半；1～3 天前有人反了。
    pub shaken: bool,
    pub falling: bool,
    pub uprising: bool,
    /// 上级交代的差事（参谋部会照 `comply` 去办）。
    pub task: Option<Task>,
    /// 上次的命令里没办成的：（命令, 原因）。
    pub refused: &'a [(Cmd, String)],
    /// 已经知道走不通的县到县（隔海没路、断崖）。
    pub dead: &'a HashSet<(usize, usize)>,
}

impl View<'_> {
    /// 现在一个军阀最多直接收几个县的税：开局 4 个，每 60 天加 1 个。
    pub fn most_sites(&self) -> usize {
        most_sites(self.tick)
    }

    pub fn is_head(&self) -> bool {
        self.me == self.head
    }

    /// 第 `i` 个县是不是我这边控制的。
    pub fn ours(&self, i: usize) -> bool {
        self.towns[i].owner == self.head
    }

    /// 我能征兵的县。
    pub fn mine(&self) -> Vec<usize> {
        (0..self.towns.len()).filter(|&i| self.ours(i) && self.towns[i].recruiter == self.me).collect()
    }

    /// 离 `p` 最近的县。
    pub fn nearest(&self, p: Axial) -> usize {
        (0..self.towns.len()).min_by_key(|&i| (hex_distance(self.towns[i].at, p), i)).unwrap()
    }

    /// 离 `p` 最近的能打的别家县有多远（格）。
    pub fn front(&self, p: Axial) -> i32 {
        (0..self.towns.len()).filter(|&i| self.foe(i)).map(|i| hex_distance(self.towns[i].at, p)).min().unwrap_or(999)
    }

    /// `p` 周围 `d` 格以内看得见几个满员敌军连。
    pub fn foes_near(&self, p: Axial, d: i32) -> f64 {
        self.foes.iter().filter(|f| hex_distance(f.at, p) <= d).map(|f| f.men).sum()
    }

    /// 第 `i` 个县的守军大约几个连：估计的保安团和看得见的敌军，取多的。
    pub fn guard(&self, i: usize) -> f64 {
        self.towns[i].guard.max(self.foes_near(self.towns[i].at, 16))
    }

    /// 目标是第 `i` 个县的有哪些营。
    pub fn going(&self, i: usize) -> Vec<&Bat> {
        self.bats.iter().filter(|b| b.goal == Some(self.towns[i].at)).collect()
    }

    /// 营 `b` 想去第 `to` 个县，这一程该先去哪个县：够近就是 `to`；太远就是顺路的自家县；没有就是 None。
    pub fn hop(&self, b: &Bat, to: usize) -> Option<usize> {
        let goal = self.towns[to].at;
        if hex_distance(b.at, goal) <= FAR {
            return (!self.dead.contains(&(b.near, to))).then_some(to);
        }
        let from = self.towns[b.near].at;
        self.seats[self.head as usize].iter().copied()
            .filter(|&k| k != b.near && hex_distance(self.towns[k].at, from) <= FAR && !self.dead.contains(&(b.near, k)))
            .filter(|&k| hex_distance(self.towns[k].at, goal) < hex_distance(from, goal) - 10)
            .min_by_key(|&k| (hex_distance(self.towns[k].at, goal), k))
    }

    /// 第 `i` 个县挨着能打的别家的县。
    fn border(&self, i: usize) -> bool {
        self.nigh[i].iter().any(|&j| self.foe(j as usize))
    }

    /// 各派共用：离敌人太远（超过 `FAR`）、手头没事的营往前线调，一站一站走，到了再由各派自己用。
    /// 后方的县有保安团看着；真有敌人、有人插旗的不算后方。上路了就走到，不理会各派让他们换个后方县待着的命令。
    pub(crate) fn forward(&self, out: &mut Vec<Cmd>) {
        let rear = |p: Axial, near: usize| self.ours(near) && !self.border(near) && self.front(p) > FAR;
        let calm = |i: usize| !self.towns[i].contested && self.towns[i].flag.is_none() && self.foes_near(self.towns[i].at, 24) == 0.0;
        let given: HashSet<u16> = out.iter().filter_map(|c| if let Cmd::Appoint(_, b, ..) = c { Some(*b) } else { None }).collect();
        // 手头没事：没目标，或者已经到了自家的县。残的、饿的先休整
        let idle: Vec<&Bat> = self.bats.iter()
            .filter(|b| !given.contains(&b.id) && b.routing == 0 && b.men >= 6.0 && b.food >= 0.5 && b.org >= 0.5 && rear(b.at, b.near) && calm(b.near))
            .filter(|b| b.goal.is_none_or(|p| self.towns.iter().position(|t| t.at == p).is_some_and(|i| self.ours(i) && calm(i))))
            .collect();
        if idle.is_empty() {
            return;
        }
        // 各派刚下的命令：去打仗、去救急、去前线的照办，别的作废
        let goal = |c: &Cmd| match c {
            Cmd::Send(b, x, y) => self.towns.iter().position(|t| t.at == offset_to_axial(*x, *y)).map(|i| (b.clone(), i)),
            _ => None,
        };
        let busy: HashSet<u16> = out.iter().filter_map(goal).filter(|&(_, i)| !self.ours(i) || !calm(i) || !rear(self.towns[i].at, i)).flat_map(|x| x.0).collect();
        let fronts: Vec<usize> = self.seats[self.head as usize].iter().copied().filter(|&i| self.border(i)).collect();
        // 每个前线县附近已经有几个营，挤的往后排
        let mut load: Vec<i32> = fronts.iter().map(|&i| {
            let at = self.towns[i].at;
            (self.allies.iter().filter(|a| hex_distance(a.at, at) <= 30).count() + self.bats.iter().filter(|b| b.goal == Some(at) || hex_distance(b.at, at) <= 30).count()) as i32
        }).collect();
        let mut moved = HashSet::new();
        let mut orders = Vec::new();
        for b in idle.into_iter().filter(|b| !busy.contains(&b.id)) {
            // 还在去下一站的路上
            if b.goal.is_some_and(|p| hex_distance(p, b.at) > 12) {
                moved.insert(b.id);
                continue;
            }
            let mut order: Vec<usize> = (0..fronts.len()).collect();
            order.sort_by_key(|&n| (hex_distance(self.towns[fronts[n]].at, b.at) + 12 * load[n], n));
            if let Some((n, step)) = order.into_iter().take(6).find_map(|n| Some((n, self.hop(b, fronts[n])?))) {
                load[n] += 1;
                moved.insert(b.id);
                orders.push(self.go(&[b.id], step));
            }
        }
        for c in out.iter_mut() {
            if let Cmd::Send(b, ..) | Cmd::Halt(b) = c {
                b.retain(|x| !moved.contains(x));
            }
        }
        out.retain(|c| !matches!(c, Cmd::Send(b, ..) | Cmd::Halt(b) if b.is_empty()));
        out.extend(orders);
    }

    /// 命令：派这些营去第 `i` 个县（攻、守、转场都是它）。
    pub fn go(&self, bats: &[u16], i: usize) -> Cmd {
        let (c, r) = axial_to_offset(self.towns[i].at);
        Cmd::Send(bats.to_vec(), c, r)
    }

    /// 能不能在第 `i` 个县部署一个营（工业、周围人力、编制够，城外没敌军）；够的话编进哪个团。
    pub fn can_deploy(&self, i: usize) -> Option<Option<u16>> {
        let t = &self.towns[i];
        let men: f64 = self.towns.iter().filter(|x| x.owner == self.head && hex_distance(x.at, t.at) <= LEVY).map(|x| x.pool).sum();
        if !self.ours(i) || t.recruiter != self.me || self.industry < COST_IND || men < COST_MEN || self.bats.len() + self.away >= self.quota || self.foes_near(t.at, DEPLOY_CLEAR) > 0.0 {
            return None;
        }
        // 先补进在附近的团
        let mut room: Vec<u16> = (0..self.corps.len() as u16).filter(|&c| self.corps[c as usize] < CORPS_SIZE).collect();
        room.sort_by_key(|&c| (self.bats.iter().filter(|b| b.corps == c).map(|b| hex_distance(b.at, t.at)).min().unwrap_or(500), c));
        Some(room.first().copied())
    }

    /// 在野的人里谁肯来。
    pub fn recruit(&self) -> Option<u16> {
        (0..self.lords.len() as u16).find(|&k| self.lords[k as usize].out && !self.lords[k as usize].human && !self.lords[k as usize].sulky)
    }

    /// `k` 是不是我手下的（隔几层都算）。
    fn under_me(&self, k: u16) -> bool {
        std::iter::successors(self.lords[k as usize].up, |&x| self.lords[x as usize].up).take(MAX_LORDS).any(|x| x == self.me)
    }

    /// 我当下属时打下来的县：自己有空位就自己收，满了派给最近的下属；下属也没空位，就拨一个县、一个营提拔新人，腾出位子。
    pub(crate) fn spoils(&self) -> Vec<Cmd> {
        let mut out = Vec::new();
        let mut room: std::collections::BTreeMap<u16, usize> = (0..self.lords.len() as u16).filter(|&k| k == self.me || !self.lords[k as usize].out && self.under_me(k)).map(|k| (k, self.most_sites().saturating_sub(self.lords[k as usize].holds))).collect();
        let held = |k: u16| self.held_by(k).into_iter();
        for i in (0..self.towns.len()).filter(|&i| self.towns[i].prize == Some(self.me)) {
            let far = |k: u16| held(k).map(|j| hex_distance(self.towns[j].at, self.towns[i].at)).min().unwrap_or(999);
            let to = room.iter().filter(|x| *x.1 > 0).map(|x| *x.0).min_by_key(|&k| (k != self.me, far(k), k));
            if let Some(k) = to {
                *room.get_mut(&k).unwrap() -= 1;
                out.push(Cmd::Reassign(i, k, LAW));
                continue;
            }
            if self.lords[self.me as usize].subs < self.lords[self.me as usize].most && self.bats.len() >= 2 {
                let Some(j) = held(self.me).min_by(|&a, &b| self.towns[a].ind.total_cmp(&self.towns[b].ind).then(a.cmp(&b))) else { break };
                let b = self.bats.iter().min_by_key(|b| (hex_distance(b.at, self.towns[j].at), b.id)).unwrap();
                let who = if self.can_promote { None } else { self.recruit() };
                out.push(Cmd::Appoint(j, b.id, who, self.towns[j].law));
                out.push(Cmd::Reassign(i, self.me, LAW));
            }
            break;
        }
        out
    }

    /// 首领给空着的县派收税人：最值钱的先派；自己有空位就自己收，没有就给地盘最近的下属。派到没人有空位、或者够多为止。
    pub(crate) fn fill(&self, mut idle: Vec<usize>, family: &[u16]) -> Vec<Cmd> {
        let rich = |i: usize| self.towns[i].held.max(0.0) + 5.0 * self.towns[i].ind;
        idle.sort_by(|&a, &b| rich(b).total_cmp(&rich(a)).then(a.cmp(&b)));
        // 还有空位的人：（谁，现在管哪几个县）
        let mut room: Vec<(u16, Vec<usize>)> = family.iter().filter(|&&k| self.lords[k as usize].holds < self.most_sites()).map(|&k| (k, self.held_by(k))).collect();
        let mut out = Vec::new();
        // 一次下的命令有限，留些给打仗
        for i in idle.into_iter().take(32) {
            let far = |x: &(u16, Vec<usize>)| x.1.iter().map(|&j| hex_distance(self.towns[j].at, self.towns[i].at)).min().unwrap_or(999);
            let Some(n) = (0..room.len()).min_by_key(|&n| (room[n].0 != self.me, far(&room[n]), room[n].0)) else { break };
            out.push(Cmd::Reassign(i, room[n].0, FULL));
            room[n].1.push(i);
            if room[n].1.len() >= self.most_sites() {
                room.swap_remove(n);
            }
        }
        out
    }

    /// 首领的例行公事：给收不到税的县派收税人，一家子管不过来就提拔新人。多数 AI 直接用它就行。
    pub fn govern(&self) -> Vec<Cmd> {
        let mut out = Vec::new();
        let idle: Vec<usize> = (0..self.towns.len()).filter(|&i| self.ours(i) && !self.towns[i].taxed && self.towns[i].prize.is_none()).collect();
        if idle.is_empty() {
            return out;
        }
        let family: Vec<u16> = (0..self.lords.len() as u16).filter(|&k| !self.lords[k as usize].out && self.lords[k as usize].head == self.head).collect();
        if self.is_head() {
            out = self.fill(idle.clone(), &family);
            if !out.is_empty() {
                return out;
            }
        }
        let room: usize = family.iter().map(|&k| self.most_sites() - self.lords[k as usize].holds.min(self.most_sites())).sum();
        let me = &self.lords[self.me as usize];
        if idle.len() > room && me.holds >= self.most_sites() && me.subs < me.most && self.bats.len() >= 2 {
            // 拨出最穷的县，和离它最近的营
            let i = self.held_by(self.me).into_iter().min_by(|&a, &b| self.towns[a].ind.total_cmp(&self.towns[b].ind).then(a.cmp(&b))).unwrap();
            let b = self.bats.iter().min_by_key(|b| (hex_distance(b.at, self.towns[i].at), b.id)).unwrap();
            let who = if self.can_promote { None } else { self.recruit() };
            out.push(Cmd::Appoint(i, b.id, who, if self.is_head() { FULL } else { self.towns[i].law }));
        }
        out
    }
}

/// 局势里人人一样的部分：外人眼里的各县、各军阀。一回合抄一次，大家共用。
pub(crate) struct Common {
    army: std::sync::Arc<Army>,
    towns: Vec<Town>,
    lords: Vec<Power>,
    /// 各势力的人；各势力控制的县；（收税的军阀，县）；没人收税的县；（军阀，打垮他的人）。
    family: Vec<Vec<u16>>,
    seats: Vec<Vec<usize>>,
    taxes: Vec<(u16, usize)>,
    idle: Vec<usize>,
    beaten: Vec<(usize, u16)>,
    daily: Vec<[f64; 2]>,
    snubs: HashMap<u16, Vec<u16>>,
    can_promote: bool,
    /// 各县被打时，县主大约有几个嫡系连在家或者赶得过来。
    pub(crate) relief: Vec<f64>,
}

impl Common {
    /// `k` 收税的县，从小到大。
    pub(crate) fn held_by(&self, k: u16) -> impl Iterator<Item = usize> + '_ {
        let from = self.taxes.partition_point(|x| x.0 < k);
        self.taxes[from..].iter().take_while(move |x| x.0 == k).map(|x| x.1)
    }

    pub(crate) fn of(g: &Grand) -> Common {
        let (n, tick, all) = (g.lords.len(), g.world.tick, g.total[0]);
        let (mut family, mut seats) = (vec![Vec::new(); n], vec![Vec::new(); n]);
        g.sites.iter().enumerate().for_each(|(i, s)| seats[s.owner.0 as usize].push(i));
        let (mut taxes, mut idle) = (Vec::new(), Vec::new());
        for i in 0..g.sites.len() {
            match g.taxed(i) {
                Some(k) => taxes.push((k, i)),
                None => idle.push(i),
            }
        }
        let (share, direct, clans) = (g.shares(), g.direct(), g.clans());
        let mut lords: Vec<Power> = (0..n).map(|k| {
            let (l, head) = (&g.lords[k], g.head(k as u16).0);
            family[head as usize].push(k as u16);
            Power { head, up: l.up, out: l.out, towns: seats[k].len(), share: share[k], direct: direct[k], rumour: if head as usize == k { g.rumour(head) } else { 0.0 }, holds: 0, subs: 0, clan: clans[k], most: most_subs(clans[k]), fixed: g.fixed(k as u16) > 0, bats: None, chest: None, job: None, grudge: None, plea: false, eased: 0.0, sulky: false, may_plead: l.plea.is_none() && l.pleaded.is_none_or(|t| tick - t >= LAW_DAYS * DAY as i32), trust: l.trust, allies: if g.pacts.is_empty() { 0 } else { g.allies(k as u16) }, settled: g.loyal(k as u16) > 0, human: l.human }
        }).collect();
        taxes.iter().for_each(|x: &(u16, usize)| lords[x.0 as usize].holds += 1);
        g.lords.iter().filter_map(|l| l.up).for_each(|u| lords[u as usize].subs += 1);
        let towns = g.sites.iter().enumerate().map(|(i, s)| Town {
            at: s.at,
            men: s.men,
            ind: s.ind,
            worth: (s.men / all + s.ind / g.total[1]) / 2.0,
            size: s.zone.len(),
            owner: s.owner.0,
            lord: s.lord,
            taxed: idle.binary_search(&i).is_err(),
            prize: None,
            recruiter: g.recruiter(i),
            law: s.law,
            law_wait: g.law_wait(i),
            held: -1.0,
            pool: -1.0,
            cap: s.cap(),
            flag: s.flag.map(|(f, n)| (f.0, n as f64 / FLAG_TICKS as f64)),
            contested: s.contested,
            guard: s.guess(tick),
        }).collect();
        taxes.sort_unstable();
        let mut snubs: HashMap<u16, Vec<u16>> = HashMap::new();
        for (&(me, to), _) in g.snubs.iter().filter(|x| *x.1 > tick) {
            snubs.entry(me).or_default().push(to);
        }
        // 兵多半摆在边境上：传说的总数按边境县摊，离这个县近的那几份赶得过来
        let edge: Vec<bool> = (0..g.sites.len()).map(|i| g.nigh[i].iter().any(|&j| g.sites[j as usize].owner != g.sites[i].owner)).collect();
        let mut edges = vec![0usize; n];
        (0..g.sites.len()).filter(|&i| edge[i]).for_each(|i| edges[g.sites[i].owner.0 as usize] += 1);
        let relief = (0..g.sites.len()).map(|i| {
            let o = g.sites[i].owner.0 as usize;
            let near = std::iter::once(i).chain(g.nigh[i].iter().map(|&j| j as usize)).filter(|&j| edge[j] && g.sites[j].owner.0 as usize == o).count();
            lords[o].rumour * (near as f64 / edges[o].max(1) as f64).min(1.0)
        }).collect();
        let beaten = (0..n).filter_map(|k| Some((k, g.lords[k].beaten?))).collect();
        Common { army: g.army(), towns, lords, family, seats, taxes, idle, beaten, daily: g.daily(), snubs, can_promote: g.can_promote(), relief }
    }
}

/// 给军阀 `me` 照一张局势。
pub(crate) fn look<'a>(g: &Grand, c: &'a Common, me: u16, goals: &HashMap<u16, Axial>, duty: &HashSet<u16>, refused: &'a [(Cmd, String)], dead: &'a HashSet<(usize, usize)>) -> View<'a> {
    let f = g.head(me);
    let mut seen = g.world.foes_in_sight(f);
    seen.extend(g.revealed.iter().filter(|x| x.0 == f).map(|x| x.1));
    seen.sort_unstable();
    seen.dedup();
    let full = |u: &Unit| u.strength / tpl(u.kind).max_strength;
    let foes = seen.iter().map(|&i| &g.world.units[i]).map(|u| Foe { who: u.faction.0, at: u.pos, gun: u.kind == UnitKind::Artillery, militia: is_militia(u), men: full(u) }).collect();
    // 守军按营算到县头上：保安团算本县的，嫡系算县主离得最近的县
    let mut squads: std::collections::BTreeMap<u16, (u16, i64, i64, i64, f64)> = Default::default();
    for &i in &seen {
        let u = &g.world.units[i];
        let e = squads.entry(unit_battalion(&u.id)).or_insert((u.faction.0, 0, 0, 0, 0.0));
        (e.1, e.2, e.3, e.4) = (e.1 + u.pos.q as i64, e.2 + u.pos.r as i64, e.3 + 1, e.4 + full(u));
    }
    let mut held: std::collections::BTreeMap<usize, (f64, f64)> = Default::default();
    for (b, (who, q, r, n, men)) in squads {
        let militia = b >= MILITIA;
        let at = Axial { q: (q / n) as i32, r: (r / n) as i32 };
        let i = if militia { Some((b - MILITIA) as usize) } else { c.seats[who as usize].iter().copied().min_by_key(|&i| (hex_distance(g.sites[i].at, at), i)).filter(|&i| hex_distance(g.sites[i].at, at) <= 24) };
        if let Some(i) = i.filter(|&i| g.sites[i].owner.0 == who) {
            let e = held.entry(i).or_default();
            (e.0, e.1) = (e.0 + men, e.1 + if militia { 0.0 } else { men });
        }
    }
    // 自己这边的各营和保安团
    let mut groups: std::collections::BTreeMap<u16, Vec<usize>> = Default::default();
    for &i in &c.army.teams[f.0 as usize] {
        let u = &g.world.units[i];
        if u.strength <= 0.0 {
            continue;
        }
        groups.entry(unit_battalion(&u.id)).or_default().push(i);
    }
    let tick = g.world.tick;
    // 只有自己这边才知道的，补到共用的那份上
    let mut towns = c.towns.clone();
    for &i in &c.seats[f.0 as usize] {
        let t = &mut towns[i];
        (t.prize, t.pool) = (g.prize(i), g.sites[i].pool);
        t.guard = groups.get(&(MILITIA + i as u16)).map_or(0.0, |m| m.iter().map(|&k| full(&g.world.units[k])).sum());
    }
    for &i in &c.idle {
        let s = &g.sites[i];
        if s.owner == f || c.lords[s.lord as usize].head == f.0 {
            towns[i].held = s.tax;
        }
    }
    let mut lords = c.lords.clone();
    let boss = g.lords[me as usize].up;
    for &k in &c.family[f.0 as usize] {
        let (l, x) = (&g.lords[k as usize], &mut lords[k as usize]);
        (x.bats, x.chest, x.job) = (Some(c.army.of[k as usize].len()), Some(l.industry), l.task.as_ref().map(|t| t.job));
        x.grudge = (k == me || l.up == Some(me) || l.up.is_some() && l.up == boss).then_some(l.grudge);
        x.plea = l.plea.is_some() && (l.up == Some(me) || k == me);
        x.eased = if l.up == Some(me) { l.eased } else { 0.0 };
    }
    for &(k, x) in &c.beaten {
        lords[k].sulky = c.lords[x as usize].head == f.0;
    }
    let mut closed: Vec<u16> = c.snubs.get(&f.0).cloned().unwrap_or_default();
    closed.extend(g.offers.iter().filter(|o| c.lords[o.from as usize].head == f.0).map(|o| o.to));
    closed.sort_unstable();
    closed.dedup();
    let mut v = View {
        quota: if g.battalions(me) < BASE_BATS { BASE_BATS } else { g.quota(me) },
        tick,
        day: tick as f64 / DAY,
        night: is_night(tick),
        me,
        head: f.0,
        towns,
        lords,
        seats: &c.seats,
        taxes: &c.taxes,
        nigh: g.nigh.clone(),
        bats: Vec::new(),
        away: 0,
        allies: Vec::new(),
        foes,
        garrisons: held.into_iter().map(|(i, (all, own))| (i, all, own)).collect(),
        industry: g.lords[me as usize].industry,
        income: c.daily[me as usize],
        fed: g.lords[me as usize].fed_day,
        corps: (0..g.lords[me as usize].corps.len() as u16).map(|c| g.corps_load(me, c)).collect(),
        refill: !g.lords[me as usize].no_refill,
        can_reassign: f.0 == me && g.can_reassign(me),
        offers: g.offers.iter().filter(|o| o.to == me).map(|o| (o.from, o.gift)).collect(),
        closed,
        ties: g.pacts.iter().filter_map(|p| Some((p.other(f.0)?, Tie { ally: p.ally, left: p.left(tick), broken: p.broken.is_some() }))).collect(),
        bids: g.bids.iter().filter(|b| b.to == me).map(|b| (b.from, b.ally)).collect(),
        cold: g.colds.iter().filter(|x| x.0.0 == me && *x.1 > tick).map(|x| x.0.1).collect(),
        can_promote: c.can_promote,
        shaken: g.shaken(f.0),
        falling: g.falling(f.0),
        uprising: g.uprising(f.0),
        task: g.lords[me as usize].task.clone(),
        refused,
        dead,
    };
    for (b, m) in groups.range(..MILITIA) {
        let Some(x) = g.bats.get(b) else { continue };
        let u = |i: usize| &g.world.units[i];
        let n = m.len() as i64;
        let at = Axial { q: (m.iter().map(|&i| u(i).pos.q as i64).sum::<i64>() / n) as i32, r: (m.iter().map(|&i| u(i).pos.r as i64).sum::<i64>() / n) as i32 };
        let men: f64 = m.iter().map(|&i| full(u(i))).sum();
        if x.lord != me {
            v.allies.push(Ally { lord: x.lord, at, men });
            continue;
        }
        if duty.contains(b) {
            v.away += 1;
            continue;
        }
        let avg = |f: &dyn Fn(&Unit) -> f64| m.iter().map(|&i| f(u(i))).sum::<f64>() / n as f64;
        v.bats.push(Bat {
            id: *b,
            corps: x.corps,
            guns: x.guns,
            at,
            near: v.nearest(at),
            companies: m.len(),
            men,
            org: avg(&|u| u.morale / tpl(u.kind).max_morale),
            food: avg(&|u| u.supply / tpl(u.kind).max_supply),
            routing: m.iter().filter(|&&i| g.world.is_routing(&u(i).id)).count(),
            goal: goals.get(b).copied(),
        });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 离敌人太远的闲营往前线一站站走；到了前线附近、手上有仗要打的，不归这里管
    #[test]
    fn idle_battalions_in_the_rear_move_up() {
        let mut g = Grand::new(&crate::nation::Nation::load_war("data/zhejiang.map").unwrap(), 7);
        let at = |g: &Grand, n: &str| g.sites.iter().position(|s| s.name == n).unwrap();
        let (top, far) = (at(&g, "瑞安市"), at(&g, "长兴县"));
        for i in (0..g.sites.len()).filter(|&i| i != far) {
            g.sites[i].owner = crate::engine::Faction(top as u16);
        }
        g.world.units.clear();
        (g.sites[top].pool, g.lords[top].industry) = (1e5, 1e6);
        let b = g.deploy(top as u16, top, None).unwrap();
        g.world.rebuild_occupancy();
        let (none, c) = (HashSet::new(), Common::of(&g));
        let forward = |goals: &HashMap<u16, Axial>, mut out: Vec<Cmd>| {
            look(&g, &c, top as u16, goals, &HashSet::new(), &[], &none).forward(&mut out);
            out
        };
        let goal = g.sites[far].at;
        let out = forward(&HashMap::new(), vec![Cmd::Halt(vec![b])]);
        let [Cmd::Send(who, x, y)] = &out[..] else { panic!("{out:?}") };
        let next = offset_to_axial(*x, *y);
        assert!(*who == vec![b] && hex_distance(next, g.sites[top].at) <= FAR && hex_distance(next, goal) < hex_distance(g.sites[top].at, goal) - 50);
        // 路上不改主意；各派让他去打仗的照办
        assert!(forward(&HashMap::from([(b, next)]), Vec::new()).is_empty());
        let (x, y) = axial_to_offset(goal);
        assert_eq!(forward(&HashMap::new(), vec![Cmd::Send(vec![b], x, y)]), vec![Cmd::Send(vec![b], x, y)]);
    }

    /// 估援兵：只有一个县的，兵都在家；地盘大的，只有附近边境县那几份赶得过来
    #[test]
    fn relief_is_the_share_of_rumoured_troops_close_by() {
        let mut g = Grand::new(&crate::nation::Nation::load_war("data/zhejiang.map").unwrap(), 7);
        let at = |g: &Grand, n: &str| g.sites.iter().position(|s| s.name == n).unwrap();
        let (a, b, lone) = (at(&g, "瑞安市"), at(&g, "长兴县"), at(&g, "开化县"));
        g.sites[b].owner = crate::engine::Faction(a as u16);
        g.past.push_back((0..g.lords.len()).map(|k| (1, if k == a || k == lone { 40 } else { 0 }, 0.0)).collect());
        let c = Common::of(&g);
        assert_eq!(c.relief[lone], g.rumour(lone as u16));
        assert!((c.relief[a] - g.rumour(a as u16) / 2.0).abs() < 1e-9 && c.relief[a] == c.relief[b]);
        assert_eq!(c.relief[at(&g, "平阳县")], 0.0);
    }
}
