//! 大地图战争：每个县城开局是一个独立势力。城镇出人力和工业，攒够了手动部署新部队；占城要插旗，插满几小时才易手。
//! 每个县有保安团守城；要把整片城区里的别家部队都清掉，才能插旗。
//! 引擎管走路、坐船和打仗；这里管城镇、部署和胜负，以及替营一级行军的参谋、会抢城的 AI。
use crate::campaign::{OUTSIDE, WATER};
use crate::engine::*;
use crate::nation::{muster, Nation};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// 一天多少回合。
pub const DAY: f64 = (86_400 / SECONDS_PER_TICK) as f64;
/// 一个营：9 个步兵连 + 1 个炮兵连。
pub const BATTALION: usize = 10;
/// 部署一个营要多少人力（万人·天）和工业（亿元·天）。
pub const COST_MEN: f64 = 700.0;
pub const COST_IND: f64 = 5200.0;
/// 人力从部署点周围这么多格以内的本方县里抽（100 格 = 50 公里），近的先出。
pub const LEVY: i32 = 100;
/// 每个县的人力最多攒这么多天的产出（小县至少够部署一个营）；开局先有一半。
pub const CAP_DAYS: f64 = 20.0;
/// 敌军离部署点这么近就不能部署。
pub const DEPLOY_CLEAR: i32 = 8;
/// 离县城中心这么近算市中心：插旗要有人站在这里；这一圈也并进控制区。
pub const CENTER: i32 = 5;
/// 保安团：每县一个满编步兵团，3 个营 × 4 个连，没有炮。
pub const MILITIA_SIZE: usize = 12;
/// 每隔多少小时补一次：补满一个残连，或者新建一个连。人力从本县出，和部署同价；本县人力攒过一半才动用，留一半给部署。
pub const MILITIA_HOURS: i32 = 6;
/// 营号从这里起是保安团：9000 + 第几个县。
pub const MILITIA: u16 = 9000;
/// 占住市中心、兵力是残敌这么多倍时，残敌的位置藏不住。
pub const REVEAL: usize = 5;
/// 插旗要多少小时：控制区里只有自己的战斗部队，连续占住才易手。
pub const FLAG_HOURS: i32 = 6;
pub const FLAG_TICKS: i32 = FLAG_HOURS * 3600 / SECONDS_PER_TICK;
/// 控制全图这么多资源就赢（人力、工业各算份额再平均）。
pub const WIN_SHARE: f64 = 0.75;

/// 一座县城：人力、工业都出在这里。
pub struct Site {
    pub name: String,
    /// 城区中心，以及城区的全部格子。
    pub at: Axial,
    pub cells: Vec<Axial>,
    /// 控制区：城区加上市中心一圈。里面只剩一家才能插旗。
    pub zone: Vec<Axial>,
    /// 每天产出：人力（万人）、工业（亿元）。
    pub men: f64,
    pub ind: f64,
    pub owner: Faction,
    /// 攒下的人力，到 `cap` 为止。工业直接进势力的总库。
    pub pool: f64,
    /// 谁在插旗、插了几回合。
    pub flag: Option<(Faction, i32)>,
    /// 控制区里有外来部队，而且不止一家在里面。
    pub contested: bool,
    /// 控制区里有外来部队（保安团不再补人）。
    pub invaded: bool,
    /// 哪一回合换的主人；0 = 开局到现在没换过。
    pub taken: i32,
}

pub fn is_militia(u: &Unit) -> bool {
    unit_battalion(&u.id) >= MILITIA
}

pub fn men_cap(men: f64) -> f64 {
    (men * CAP_DAYS).max(COST_MEN)
}

impl Site {
    /// 外人估计这里的保安团有几个连：没换过主人的是满编，换过的按人口推算补了多少。
    fn guess(&self, tick: i32) -> f64 {
        let all = MILITIA_SIZE as f64;
        if self.taken == 0 { all } else { ((tick - self.taken) as f64 / DAY * self.men / 2.0 / (COST_MEN / BATTALION as f64)).min(all) }
    }

    pub fn cap(&self) -> f64 {
        men_cap(self.men)
    }
}

/// 一个势力。编号和它起家的县一样。
#[derive(Default)]
pub struct Power {
    pub name: String,
    pub industry: f64,
    /// 开战以来部署了多少个营。
    pub raised: u32,
    /// 开战以来补保安团用掉多少人力。
    pub guard_men: f64,
    /// 各军团的名字；每个营归哪个军团。
    pub corps: Vec<String>,
    pub corps_of: HashMap<u16, u8>,
    next: u32,
}

pub struct Grand {
    pub world: World,
    pub sites: Vec<Site>,
    pub powers: Vec<Power>,
    /// 最近发生的占领、部署：回合、谁、说什么、在哪。
    pub news: Vec<(i32, Faction, String, Axial)>,
    total: [f64; 2],
    /// 哪一格在哪个县的控制区里。
    zones: HashMap<Axial, usize>,
    /// 藏不住的残敌：谁看得见、第几个单位。每回合重算。
    pub revealed: Vec<(Faction, usize)>,
}

/// 部队编号 `f012-0003-07` = 第 12 个势力、第 3 营、第 8 连。
pub fn unit_battalion(id: &str) -> u16 {
    id[5..9].parse().unwrap_or(0)
}

pub fn unit_company(id: &str) -> u8 {
    id[10..].parse().unwrap_or(0)
}

fn company(f: Faction, name: &str, g: u32, k: usize, pos: Axial) -> Unit {
    let kind = if k == 0 { UnitKind::Artillery } else { UnitKind::Infantry };
    let s = tpl(kind);
    Unit {
        id: format!("f{:03}-{g:04}-{k:02}", f.0),
        name: format!("{name}{g}营{}连", k + 1),
        faction: f,
        kind,
        pos,
        strength: s.max_strength,
        morale: s.max_morale,
        supply: s.max_supply,
        path: Vec::new(),
        bombard_target: None,
        move_progress: 0,
        move_required: 0,
        attack_penalty: 1.0,
        entrench: 0,
        dug_ticks: 0,
        still: 0,
    }
}

impl Grand {
    /// 开局：每个县一个独立势力，只有保安团。`map` 要用 `Nation::load_war` 读。
    /// 工业 = 所属地级市的 GDP 按人口分到各县。
    pub fn new(map: &Nation, seed: u64) -> Grand {
        let t = &map.terrain;
        let mut people: HashMap<&str, f64> = HashMap::new();
        for c in &map.extra.counties {
            *people.entry(&c.4).or_default() += c.3;
        }
        let gdp: HashMap<&str, f64> = map.extra.works.iter().map(|w| (w.0.as_str(), w.3)).collect();
        let sites: Vec<Site> = map
            .extra
            .counties
            .iter()
            .zip(&map.towns)
            .enumerate()
            .map(|(i, (c, cells))| Site {
                name: c.0.clone(),
                at: cells[0],
                cells: cells.clone(),
                zone: map.zone(i, CENTER),
                men: c.3,
                ind: gdp.get(c.4.as_str()).copied().unwrap_or(0.0) * c.3 / people[c.4.as_str()],
                owner: Faction(i as u8),
                pool: men_cap(c.3) / 2.0,
                flag: None,
                contested: false,
                invaded: false,
                taken: 0,
            })
            .collect();
        let total = [sites.iter().map(|s| s.men).sum(), sites.iter().map(|s| s.ind).sum()];
        let powers = (0..sites.len()).map(|i| Power { name: map.power_name(i), next: 1, corps: vec!["第1军团".into()], ..Default::default() }).collect();
        let mut world = World::from_units(GameMode::Ext, t.cols, t.rows, 128, 0, Vec::new(), seed, seed ^ 0x571);
        world.terrain = t.clone();
        world.ai_external = true;
        world.many = true;
        let zones = sites.iter().enumerate().flat_map(|(i, s)| s.zone.iter().map(move |&c| (c, i))).collect();
        let mut g = Grand { world, sites, powers, news: Vec::new(), total, zones, revealed: Vec::new() };
        // 开局只有保安团；军阀的嫡系部队要自己攒人力、工业去造
        for i in 0..g.sites.len() {
            for k in 0..MILITIA_SIZE {
                let u = g.guard(i, k);
                g.world.units.push(u);
            }
        }
        g.world.rebuild_occupancy();
        g
    }

    pub fn power(&self, f: Faction) -> &Power {
        &self.powers[f.0 as usize]
    }

    fn power_mut(&mut self, f: Faction) -> &mut Power {
        &mut self.powers[f.0 as usize]
    }

    /// 各势力控制了全图多少资源（0～1）。
    pub fn shares(&self) -> Vec<f64> {
        let mut out = vec![0.0; self.powers.len()];
        for s in &self.sites {
            out[s.owner.0 as usize] += (s.men / self.total[0] + s.ind / self.total[1]) / 2.0;
        }
        out
    }

    /// 一方每天产出多少 [人力, 工业]。
    pub fn income(&self, f: Faction) -> [f64; 2] {
        let mine = self.sites.iter().filter(|p| p.owner == f);
        mine.fold([0.0; 2], |a, p| [a[0] + p.men, a[1] + p.ind])
    }

    /// 还有城或者还有兵。
    pub fn alive(&self, f: Faction) -> bool {
        self.sites.iter().any(|s| s.owner == f) || self.world.units.iter().any(|u| u.faction == f)
    }

    /// 新建一个军团，返回编号。
    pub fn new_corps(&mut self, f: Faction) -> u8 {
        let v = &mut self.power_mut(f).corps;
        // 编号只有一个字节；满了就编进最后一个
        if v.len() < 250 {
            v.push(format!("第{}军团", v.len() + 1));
        }
        (v.len() - 1) as u8
    }

    /// 第 `i` 个县保安团的第 `k` 个连，站在市中心自己的岗位上。
    fn guard(&self, i: usize, k: usize) -> Unit {
        let s = &self.sites[i];
        let mut u = company(s.owner, "", 0, k + 1, self.post(i, k));
        u.id = format!("f{i:03}-{}-{k:02}", MILITIA as usize + i);
        u.name = format!("{}保安团{}连", s.name, k + 1);
        u
    }

    /// `p` 离第 `i` 个县城最近，就算在这个县里。
    fn inside(&self, i: usize, p: Axial) -> bool {
        self.zones.get(&p) == Some(&i) || {
            let d = hex_distance(p, self.sites[i].at);
            self.sites.iter().all(|s| hex_distance(p, s.at) >= d)
        }
    }

    /// 岗位：控制区里离市中心第 `k` 近的格。
    fn post(&self, i: usize, k: usize) -> Axial {
        let s = &self.sites[i];
        s.zone[k.min(s.zone.len() - 1)]
    }

    /// 保安团只守本县：被打散跑开的，收拢后回岗位；没有敌人时用本县人力慢慢补。
    fn drill(&mut self) {
        let tick = self.world.tick;
        let every = MILITIA_HOURS * 3600 / SECONDS_PER_TICK;
        let due: Vec<usize> = (0..self.sites.len()).filter(|&i| (tick + i as i32) % 16 == 0).collect();
        if due.is_empty() {
            return;
        }
        let mut team: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for (x, u) in self.world.units.iter().enumerate().filter(|(_, u)| is_militia(u) && u.strength > 0.0) {
            team.entry((unit_battalion(&u.id) - MILITIA) as usize).or_default().push((unit_company(&u.id) as usize, x));
        }
        let full = tpl(UnitKind::Infantry).max_strength;
        let per = COST_MEN / BATTALION as f64 / full;
        for i in due {
            let mine = team.remove(&i).unwrap_or_default();
            let f = self.sites[i].owner;
            let mut back = Vec::new();
            for &(k, x) in &mine {
                let (u, post) = (&self.world.units[x], self.post(i, k));
                if u.pos != post && !self.world.is_routing(&u.id) && u.path.last() != Some(&post) {
                    back.push(Order { unit: u.id.clone(), move_to: Some(post), ..Default::default() });
                }
            }
            self.world.apply_orders(f, &back);
            if (tick + i as i32) % every != 0 || self.sites[i].invaded || self.sites[i].flag.is_some() {
                continue;
            }
            // 先补残连，再建新连
            let hurt = mine.iter().map(|m| m.1).filter(|&x| self.world.units[x].strength < full).min_by(|&a, &b| self.world.units[a].strength.total_cmp(&self.world.units[b].strength));
            let free = (0..MILITIA_SIZE).find(|k| mine.iter().all(|m| m.0 != *k));
            let want = hurt.map_or(if free.is_some() { full } else { 0.0 }, |x| full - self.world.units[x].strength);
            if want <= 0.0 || self.sites[i].pool < self.sites[i].cap() / 2.0 + want * per {
                continue;
            }
            self.sites[i].pool -= want * per;
            self.powers[f.0 as usize].guard_men += want * per;
            match (hurt, free) {
                (Some(x), _) => self.world.units[x].strength = full,
                (None, Some(k)) => {
                    let u = self.guard(i, k);
                    self.world.units.push(u);
                }
                _ => {}
            }
        }
    }

    /// 在第 `i` 个县放一个营，编进第 `c` 军团。只管放人，不算账。
    fn raise(&mut self, i: usize, c: u8, taken: &mut HashSet<Axial>) -> Option<u16> {
        let (at, f) = (self.sites[i].at, self.sites[i].owner);
        let (col, row) = axial_to_offset(at);
        let cells = muster(&self.world.terrain, (col as f64, row as f64), BATTALION, taken);
        let p = &mut self.powers[f.0 as usize];
        if cells.len() < BATTALION || p.next >= MILITIA as u32 {
            return None;
        }
        let g = p.next;
        p.next += 1;
        p.raised += 1;
        taken.extend(cells.iter().copied());
        // 步兵先占靠近县城的格子，炮兵放最外面
        for (k, &pos) in cells.iter().rev().enumerate() {
            self.world.units.push(company(f, &p.name, g, k, pos));
        }
        p.corps_of.insert(g as u16, c);
        let what = format!("在{}征兵：新建{g}营 {BATTALION} 个连，用 {COST_MEN:.0} 人力、{COST_IND:.0} 工业（{}）", self.sites[i].name, p.corps.get(c as usize).map_or("", |s| s));
        self.news.push((self.world.tick, f, what, at));
        Some(g as u16)
    }

    /// 在第 `i` 个县部署能抽到的县：由近到远。
    fn levy(&self, i: usize) -> Vec<usize> {
        let (at, f) = (self.sites[i].at, self.sites[i].owner);
        let mut v: Vec<(i32, usize)> = self.sites.iter().enumerate().filter(|(_, s)| s.owner == f && s.pool > 0.0).map(|(k, s)| (hex_distance(s.at, at), k)).filter(|x| x.0 <= LEVY).collect();
        v.sort_unstable();
        v.into_iter().map(|x| x.1).collect()
    }

    /// 部署一个营到第 `i` 个县，编进第 `c` 军团（None = 新建一个）：扣附近各县的人力、全势力的工业。
    pub fn deploy(&mut self, f: Faction, i: usize, c: Option<u8>) -> Result<u16, String> {
        let s = self.sites.get(i).ok_or("没有这个地方")?;
        if s.owner != f {
            return Err("只能部署到自己控制的县".into());
        }
        let p = self.power(f);
        if c.is_some_and(|c| c as usize >= p.corps.len()) {
            return Err("没有这个军团".into());
        }
        if p.industry < COST_IND {
            return Err(format!("工业不够：{:.0} / {COST_IND:.0}", p.industry));
        }
        let from = self.levy(i);
        let have: f64 = from.iter().map(|&k| self.sites[k].pool).sum();
        if have < COST_MEN {
            return Err(format!("{}附近 {} 公里的人力不够：{have:.0} / {COST_MEN:.0}", s.name, LEVY / 2));
        }
        if self.world.units.iter().any(|u| u.faction != f && is_combat(u.kind) && hex_distance(u.pos, s.at) <= DEPLOY_CLEAR) {
            return Err(format!("{}城外有敌军，不能部署", s.name));
        }
        let at = s.at;
        let mut taken: HashSet<Axial> = self.world.units.iter().map(|u| u.pos).filter(|&p| hex_distance(p, at) < 200).collect();
        let fresh = c.is_none();
        let c = c.unwrap_or_else(|| self.new_corps(f));
        let Some(b) = self.raise(i, c, &mut taken) else {
            if fresh {
                self.power_mut(f).corps.pop();
            }
            return Err("附近没有空地".into());
        };
        let mut left = COST_MEN;
        for k in from {
            let take = self.sites[k].pool.min(left);
            self.sites[k].pool -= take;
            left -= take;
        }
        self.power_mut(f).industry -= COST_IND;
        self.world.rebuild_occupancy();
        Ok(b)
    }

    /// 推进一回合：打仗 → 插旗 → 产出 → 判胜负。
    pub fn advance(&mut self) {
        if self.world.winner.is_some() {
            return;
        }
        self.drill();
        self.world.advance();
        // 保安团不离开本县：溃逃跑出县界的就散了
        let gone: HashSet<String> = self.world.units.iter().filter(|u| is_militia(u) && !self.inside((unit_battalion(&u.id) - MILITIA) as usize, u.pos)).map(|u| u.id.clone()).collect();
        if !gone.is_empty() {
            self.world.units.retain(|u| !gone.contains(&u.id));
            self.world.rebuild_occupancy();
        }
        self.plant_flags();
        for s in &mut self.sites {
            s.pool = (s.pool + s.men / DAY).min(s.cap());
            self.powers[s.owner.0 as usize].industry += s.ind / DAY;
        }
        if let Some((k, v)) = self.shares().into_iter().enumerate().find(|x| x.1 >= WIN_SHARE) {
            self.world.winner = Some(Faction(k as u8));
            self.world.win_reason = format!("{}控制了全图 {:.0}% 的资源，赢得战争！", self.powers[k].name, v * 100.0);
        }
        let old = self.news.len().saturating_sub(200);
        self.news.drain(..old);
    }

    /// 整片控制区里只剩一家外来的战斗部队，而且市中心有他的人：旗往上插，插满就易手。
    /// 主人（包括保安团）还在、或者几家外来的都在、或者市中心没人：停住。外来的走光了：旗一点点落回去。溃退的不算。
    fn plant_flags(&mut self) {
        // 每个县：各家几个连、谁在市中心、都是第几个单位
        #[derive(Default)]
        struct Here {
            count: BTreeMap<Faction, usize>,
            center: u128,
            units: Vec<usize>,
        }
        let mut on: BTreeMap<usize, Here> = BTreeMap::new();
        for (x, u) in self.world.units.iter().enumerate().filter(|(_, u)| u.strength > 0.0 && is_combat(u.kind)) {
            let Some(&i) = self.zones.get(&u.pos).filter(|_| !self.world.is_routing(&u.id)) else { continue };
            let h = on.entry(i).or_default();
            *h.count.entry(u.faction).or_default() += 1;
            if hex_distance(u.pos, self.sites[i].at) <= CENTER {
                h.center |= u.faction.bit();
            }
            h.units.push(x);
        }
        self.revealed.clear();
        let mut fallen = Vec::new();
        for (i, s) in self.sites.iter_mut().enumerate() {
            let h = on.remove(&i).unwrap_or_default();
            let strangers: Vec<Faction> = h.count.keys().copied().filter(|&f| f != s.owner).collect();
            s.invaded = !strangers.is_empty();
            s.contested = s.invaded && h.count.len() > 1;
            for (&f, &n) in h.count.iter().filter(|(f, _)| h.center & f.bit() != 0) {
                if n >= REVEAL * (h.units.len() - n) {
                    self.revealed.extend(h.units.iter().filter(|&&x| self.world.units[x].faction != f).map(|&x| (f, x)));
                }
            }
            if strangers.is_empty() {
                s.flag = s.flag.map(|(f, n)| (f, n - 1)).filter(|x| x.1 > 0);
            } else if !s.contested && h.center & strangers[0].bit() != 0 {
                let f = strangers[0];
                let n = s.flag.filter(|x| x.0 == f).map_or(0, |x| x.1) + 1;
                s.flag = Some((f, n));
                if n >= FLAG_TICKS {
                    let old = std::mem::replace(&mut s.owner, f);
                    // 换了主人，攒下的人力就散了
                    (s.flag, s.pool, s.taken) = (None, 0.0, self.world.tick);
                    fallen.push(MILITIA + i as u16);
                    self.news.push((self.world.tick, f, format!("从{}手里占领{}", self.powers[old.0 as usize].name, s.name), s.at));
                }
            }
        }
        if !fallen.is_empty() {
            // 旧保安团里还在外面溃逃的，就地散掉；新主人从零重建
            self.world.units.retain(|u| !fallen.contains(&unit_battalion(&u.id)));
            self.world.rebuild_occupancy();
            self.revealed.clear();
        }
    }
}

// ------------------------------------------------------------ 参谋：把“这个营去哪”变成每个连的命令

/// 每个营隔多少回合重新下一次命令。
const THINK: i32 = 16;
/// 派出去打别人的营，要留几分之一机动（守城靠保安团）。
const RESERVE: usize = 4;
/// 攻城至少要有守军的几倍才去。
const ODDS: f64 = 1.2;
/// 行军时一次往前走多少格。
const STRIDE: usize = 20;
/// 比这远的目标分几站走（格）。
const FAR: i32 = 130;
/// 敌人这么近就打。
const CONTACT: i32 = 6;

struct Mission {
    goal: Axial,
    route: Arc<Vec<Axial>>,
    /// 进过市中心了：接着分头清城。
    arrived: bool,
}

/// 一方的参谋部。玩家只给营定目标；`auto` 打开时，闲着的营由 AI 派去抢点、守点。
pub struct Staff {
    pub me: Faction,
    pub auto: bool,
    /// AI 自己决定在哪部署；玩家的参谋不会替玩家部署。
    pub deploys: bool,
    missions: BTreeMap<u16, Mission>,
    /// 玩家亲自下过令的营，AI 不碰。
    manual: HashSet<u16>,
    /// 县到县的路线；空 = 走不通。
    roads: HashMap<(usize, usize), Arc<Vec<Axial>>>,
    /// 看着近、其实过不去的（隔着海或者断崖）。
    dead: HashSet<(usize, usize)>,
}

#[derive(Default, Clone)]
struct Group {
    members: Vec<usize>,
    q: i64,
    r: i64,
    org: f64,
    routing: usize,
}

impl Group {
    fn mid(&self) -> Axial {
        let n = self.members.len().max(1) as i64;
        Axial { q: (self.q / n) as i32, r: (self.r / n) as i32 }
    }
}

/// 按 16 格一块分好的敌军位置，找附近的敌人不用查全场。
struct Foes(HashMap<(i32, i32), Vec<Axial>>);

impl Foes {
    fn new(at: impl Iterator<Item = Axial>) -> Foes {
        let mut m: HashMap<(i32, i32), Vec<Axial>> = HashMap::new();
        for p in at {
            m.entry((p.q >> 4, p.r >> 4)).or_default().push(p);
        }
        Foes(m)
    }

    fn within(&self, at: Axial, d: i32) -> impl Iterator<Item = Axial> + '_ {
        let k = (d >> 4) + 1;
        let (a, b) = (at.q >> 4, at.r >> 4);
        (a - k..=a + k).flat_map(move |x| (b - k..=b + k).map(move |y| (x, y))).filter_map(|c| self.0.get(&c)).flatten().copied().filter(move |&p| hex_distance(p, at) <= d)
    }
}

impl Staff {
    pub fn new(me: Faction, auto: bool) -> Staff {
        Staff { me, auto, deploys: auto, missions: BTreeMap::new(), manual: HashSet::new(), roads: HashMap::new(), dead: HashSet::new() }
    }

    /// 玩家命令：这些营去 `goal`。返回有几个营走得到。
    pub fn send(&mut self, g: &mut Grand, battalions: &[u16], goal: Axial) -> usize {
        let groups = self.groups(&g.world);
        let mut ok = 0;
        for &b in battalions {
            let Some(at) = groups.get(&b).map(Group::mid) else { continue };
            let start = groups[&b].members.iter().map(|&i| g.world.units[i].pos).min_by_key(|&p| (hex_distance(p, at), p.q, p.r)).unwrap();
            let route = g.world.find_route(start, self.me, goal);
            if !route.is_empty() {
                self.missions.insert(b, Mission { goal, route: Arc::new(route), arrived: false });
                self.manual.insert(b);
                ok += 1;
            }
        }
        ok
    }

    /// 玩家命令：停下固守。
    pub fn halt(&mut self, g: &mut Grand, battalions: &[u16]) {
        let mut out = Vec::new();
        for u in &g.world.units {
            if u.faction == self.me && battalions.contains(&unit_battalion(&u.id)) {
                out.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
            }
        }
        for b in battalions {
            self.missions.remove(b);
            self.manual.insert(*b);
        }
        g.world.apply_orders(self.me, &out);
    }

    /// 交回参谋自动指挥。
    pub fn release(&mut self, battalions: &[u16]) {
        for b in battalions {
            self.manual.remove(b);
        }
    }

    pub fn goal_of(&self, b: u16) -> Option<Axial> {
        self.missions.get(&b).map(|m| m.goal)
    }

    fn groups(&self, w: &World) -> BTreeMap<u16, Group> {
        let mut out: BTreeMap<u16, Group> = BTreeMap::new();
        for (i, u) in w.units.iter().enumerate().filter(|(_, u)| u.faction == self.me && u.strength > 0.0 && !is_militia(u)) {
            let g = out.entry(unit_battalion(&u.id)).or_default();
            g.members.push(i);
            g.q += u.pos.q as i64;
            g.r += u.pos.r as i64;
            g.org += u.morale / tpl(u.kind).max_morale;
            g.routing += w.is_routing(&u.id) as usize;
        }
        out
    }

    /// 每回合调用一次：派目标、赶路、接敌。只用本方看得见的敌军；各城归谁、谁在插旗是公开的。
    pub fn command(&mut self, g: &mut Grand) {
        let tick = g.world.tick;
        // 各势力、各营错开想，免得都挤在同一回合
        let shift = self.me.0 as i32 * 7 + tick;
        let due = |b: u16| (b as i32 * 5 + shift) % THINK == 0;
        if self.deploys && (tick + self.me.0 as i32) % THINK == 0 {
            self.build(g);
        }
        let groups = self.groups(&g.world);
        self.missions.retain(|b, _| groups.contains_key(b));
        self.manual.retain(|b| groups.contains_key(b));
        if !groups.keys().any(|&b| due(b)) {
            return;
        }
        let mut seen = g.world.visible_foes(self.me);
        seen.extend(g.revealed.iter().filter(|x| x.0 == self.me).map(|x| x.1));
        let seen: Vec<Axial> = seen.into_iter().map(|i| g.world.units[i].pos).collect();
        let foes = Foes::new(seen.into_iter());
        let due: Vec<u16> = groups.keys().copied().filter(|&b| due(b)).collect();
        if self.auto {
            self.assign(g, &groups, &due, &foes);
        }
        let mut out = Vec::new();
        for b in due {
            let grp = &groups[&b];
            let Some(m) = self.missions.get_mut(&b) else { continue };
            m.arrived |= hex_distance(grp.mid(), m.goal) <= CENTER;
            // 到了市中心，城里还不干净：分头去清
            let city = g.sites.iter().find(|s| m.arrived && s.at == m.goal && s.contested);
            match city {
                Some(s) => self.sweep(&g.world, b, grp, s, &foes, &mut out),
                None => self.march(&g.world, b, grp, &foes, &mut out),
            }
        }
        g.world.apply_orders(self.me, &out);
    }

    /// AI 部署：工业够就在人力攒够的县里，挑离别人最近的部署，编进最近的军团。
    fn build(&mut self, g: &mut Grand) {
        if g.power(self.me).industry < COST_IND {
            return;
        }
        let foe: Vec<Axial> = g.sites.iter().filter(|s| s.owner != self.me).map(|s| s.at).collect();
        let mut own: Vec<(i32, usize)> = g.sites.iter().enumerate().filter(|(_, s)| s.owner == self.me && s.pool > 0.3 * s.cap()).map(|(i, s)| (foe.iter().map(|&p| hex_distance(p, s.at)).min().unwrap_or(0), i)).collect();
        own.sort_unstable();
        let groups = self.groups(&g.world);
        for (_, i) in own.into_iter().take(40) {
            if g.power(self.me).industry < COST_IND {
                break;
            }
            let at = g.sites[i].at;
            let near = groups.iter().min_by_key(|(b, x)| (hex_distance(x.mid(), at), **b)).and_then(|(b, _)| g.power(self.me).corps_of.get(b).copied()).unwrap_or(0);
            let _ = g.deploy(self.me, i, Some(near));
        }
    }

    /// 给闲着的营派目标：几个营凑在一起抢最近、最值钱的城；自家的城告急就回防；总留一部分看家。
    fn assign(&mut self, g: &mut Grand, groups: &BTreeMap<u16, Group>, due: &[u16], foes: &Foes) {
        let spots: Vec<(usize, Axial)> = g.sites.iter().enumerate().map(|(i, s)| (i, s.at)).collect();
        // 自家的城有人在插旗，就当那里至少来了半个营
        let threats: Vec<usize> = spots.iter().map(|&(i, p)| foes.within(p, 16).count().max(if g.sites[i].owner == self.me && g.sites[i].flag.is_some() { 5 } else { 0 })).collect();
        let mut going: HashMap<Axial, usize> = HashMap::new();
        for m in self.missions.values() {
            *going.entry(m.goal).or_default() += 1;
        }
        let worth = |s: &Site| (s.men / g.total[0] + s.ind / g.total[1]) / 2.0 * g.sites.len() as f64;
        let value: Vec<f64> = g.sites.iter().map(|s| worth(s).clamp(0.3, 4.0).sqrt()).collect();
        let held: HashSet<Axial> = g.sites.iter().filter(|s| s.owner == self.me).map(|s| s.at).collect();
        let ours = |p: Axial| held.contains(&p);
        let mut raids = self.missions.values().filter(|m| !ours(m.goal)).count();
        let most = groups.len() - groups.len() / RESERVE;
        // 手头还能派出去几个营
        let mut idle = groups.iter().filter(|(b, x)| !self.missions.contains_key(b) && !self.manual.contains(b) && x.org >= 0.5 * x.members.len() as f64).count();
        // 找长路很慢：一回合最多新找几条，没轮到的营下次再说
        let mut budget = 4;
        for &b in due {
            let grp = &groups[&b];
            let at = grp.mid();
            // 目标还没拿下、或者还有敌人在附近，就继续
            if let Some(m) = self.missions.get(&b) {
                let mine = spots.iter().any(|&(i, p)| p == m.goal && g.sites[i].owner == self.me);
                if self.manual.contains(&b) || !mine || foes.within(m.goal, 12).next().is_some() {
                    continue;
                }
                let goal = m.goal;
                self.missions.remove(&b);
                going.entry(goal).and_modify(|n| *n -= 1);
                raids = raids.saturating_sub(!mine as usize);
            }
            if self.manual.contains(&b) || grp.org < 0.5 * grp.members.len() as f64 {
                continue;
            }
            let mut options: Vec<(f64, usize, Axial)> = spots
                .iter()
                .filter_map(|&(i, p)| {
                    let (s, threat) = (&g.sites[i], threats[i]);
                    let mine = s.owner == self.me;
                    if mine && threat == 0 || !mine && raids >= most {
                        return None;
                    }
                    let crowd = going.get(&p).copied().unwrap_or(0) as f64;
                    // 打别人的城至少凑两个营；看得见的守军越多，派得越多
                    let guard = s.guess(g.world.tick).max(threat as f64);
                    let need = if mine { 1.0 + threat as f64 / 8.0 } else { (guard * ODDS / BATTALION as f64).ceil().max(2.0) };
                    // 凑不够就先攒着，不零敲碎打
                    if !mine && crowd + (idle.min(most.saturating_sub(raids)) as f64) < need {
                        return None;
                    }
                    let d = hex_distance(at, p) as f64 + 20.0;
                    let join = if crowd == 0.0 { 1.0 } else if crowd < need { 0.6 } else { (crowd / need + 1.0).powi(2) };
                    Some((d * join / value[i] * if mine { 0.5 } else { 1.0 }, i, p))
                })
                .collect();
            options.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.2.q, a.2.r).cmp(&(b.2.q, b.2.r))));
            let home = (0..g.sites.len()).min_by_key(|&i| (hex_distance(g.sites[i].at, at), i)).unwrap();
            for &(_, i, p) in options.iter().take(6) {
                // 目标太远：先去顺路的自家县，一站一站往前走；没有就不去了
                let (mut i, mut p) = (i, p);
                if hex_distance(at, p) > FAR {
                    let far = hex_distance(g.sites[home].at, p);
                    let hop = (0..g.sites.len())
                        .filter(|&k| g.sites[k].owner == self.me && k != home && hex_distance(g.sites[k].at, g.sites[home].at) <= FAR)
                        .filter(|&k| hex_distance(g.sites[k].at, p) < far - 10 && !self.roads.get(&(home, k)).is_some_and(|r| r.is_empty()))
                        .min_by_key(|&k| (hex_distance(g.sites[k].at, p), k));
                    let Some(k) = hop else { continue };
                    (i, p) = (k, g.sites[k].at);
                }
                let near = hex_distance(at, p) <= 40 && !self.dead.contains(&(home, i));
                if !near && !self.roads.contains_key(&(home, i)) {
                    if budget == 0 {
                        break;
                    }
                    budget -= 1;
                }
                let route = self.route(g, home, i, at, p);
                if !route.is_empty() {
                    *going.entry(p).or_default() += 1;
                    raids += !ours(p) as usize;
                    idle = idle.saturating_sub(1);
                    self.missions.insert(b, Mission { goal: p, route, arrived: false });
                    break;
                }
            }
        }
    }

    /// 从 `at` 去 `goal`（第 `to` 个县）。离得远就先查县到县的老路线，不用每个营都找一遍。
    fn route(&mut self, g: &mut Grand, from: usize, to: usize, at: Axial, goal: Axial) -> Arc<Vec<Axial>> {
        if hex_distance(at, goal) <= 40 && !self.dead.contains(&(from, to)) {
            let r = g.world.find_route(at, self.me, goal);
            if r.is_empty() && at != goal {
                self.dead.insert((from, to));
            }
            return Arc::new(r);
        }
        let me = self.me;
        let (a, b) = (g.sites[from].at, g.sites[to].at);
        let road = self.roads.entry((from, to)).or_insert_with(|| Arc::new(g.world.find_route(a, me, b))).clone();
        road
    }

    /// 清城：头三个连守住市中心，其余各连分头去找；看得见的敌人先打，看不见就在城区里一片片搜。
    fn sweep(&self, w: &World, b: u16, grp: &Group, s: &Site, foes: &Foes, out: &mut Vec<Order>) {
        let zone: HashSet<Axial> = s.zone.iter().copied().collect();
        let known: Vec<Axial> = foes.within(s.at, 60).filter(|p| zone.contains(p)).collect();
        for (n, &i) in grp.members.iter().enumerate() {
            let u = &w.units[i];
            if w.is_routing(&u.id) || u.bombard_target.is_some() {
                continue;
            }
            let near = known.iter().copied().min_by_key(|&p| (hex_distance(p, u.pos), p.q, p.r));
            let close = near.is_some_and(|p| hex_distance(p, u.pos) <= CONTACT);
            let weak = u.morale < 0.35 * tpl(u.kind).max_morale;
            if weak || u.kind == UnitKind::Artillery && close {
                out.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
                continue;
            }
            let to = if n < 3 && !close {
                s.at.neighbors()[n]
            } else if let Some(p) = near {
                p
            } else if !u.path.is_empty() {
                continue;
            } else {
                // 每个连搜不同的地方，走到了再换下一处
                s.zone[(n * 37 + b as usize * 101 + (w.tick / THINK) as usize * 53) % s.zone.len()]
            };
            if to != u.pos && u.path.last() != Some(&to) {
                out.push(Order { unit: u.id.clone(), move_to: Some(to), ..Default::default() });
            }
        }
    }

    fn march(&self, w: &World, b: u16, grp: &Group, foes: &Foes, out: &mut Vec<Order>) {
        let Some(m) = self.missions.get(&b) else { return };
        let at = grp.mid();
        let tired = grp.org < 0.35 * grp.members.len() as f64;
        // 路线上离本营最近的一点往前 STRIDE 格，就是这一程的集合点
        let k = (0..m.route.len()).min_by_key(|&k| (hex_distance(m.route[k], at), std::cmp::Reverse(k))).unwrap_or(0);
        let next = m.route.get(k + STRIDE).copied().unwrap_or(m.goal);
        let sea = |p: Axial| w.terrain.ground(p) == WATER;
        // 集合点在岸上就都上岸，在水上才可以散在水上
        let ok = |p: Axial| w.terrain.cell(p).is_some() && w.terrain.ground(p) != OUTSIDE && (!sea(p) || sea(next));
        for (n, &i) in grp.members.iter().enumerate() {
            let u = &w.units[i];
            if w.is_routing(&u.id) || u.bombard_target.is_some() {
                continue;
            }
            // 在船上打不了人，只管靠岸
            let foe = foes.within(u.pos, if sea(u.pos) { -1 } else { CONTACT }).min_by_key(|&p| (hex_distance(p, u.pos), p.q, p.r));
            let gun = u.kind == UnitKind::Artillery;
            if tired && !sea(u.pos) || gun && foe.is_some() || foe.is_some_and(sea) {
                out.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
                continue;
            }
            let to = match foe {
                Some(p) => p,
                // 一个连占目标格，其余在周围散开；炮兵跟在后面
                None if n == grp.members.len() - 1 => next,
                None => {
                    let ring = next.neighbors();
                    let p = ring[n % 6];
                    let q = if n < 6 { p } else { Axial { q: next.q + (p.q - next.q) * 2, r: next.r + (p.r - next.r) * 2 } };
                    if ok(q) { q } else { next }
                }
            };
            if to != u.pos && u.path.last() != Some(&to) {
                out.push(Order { unit: u.id.clone(), move_to: Some(to), ..Default::default() });
            }
        }
    }
}
