//! 大地图战争：每个县城开局是一个独立势力。城镇出人力和工业，攒够了手动部署新部队；占城要插旗，插满几小时才易手。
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
/// 开局兵力 = 本县人口攒这么多天，四舍五入，至少一个营。
pub const START_DAYS: f64 = 10.0;
/// 敌军离部署点这么近就不能部署。
pub const DEPLOY_CLEAR: i32 = 8;
/// 插旗要多少小时：城区里只有自己的战斗部队，连续占住才易手。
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
    /// 每天产出：人力（万人）、工业（亿元）。
    pub men: f64,
    pub ind: f64,
    pub owner: Faction,
    /// 攒下的人力，到 `cap` 为止。工业直接进势力的总库。
    pub pool: f64,
    /// 谁在插旗、插了几回合。
    pub flag: Option<(Faction, i32)>,
}

pub fn men_cap(men: f64) -> f64 {
    (men * CAP_DAYS).max(COST_MEN)
}

impl Site {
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
    /// 开局：每个县一个独立势力，驻军按人口。`map` 要用 `Nation::load_war` 读。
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
                men: c.3,
                ind: gdp.get(c.4.as_str()).copied().unwrap_or(0.0) * c.3 / people[c.4.as_str()],
                owner: Faction(i as u8),
                pool: men_cap(c.3) / 2.0,
                flag: None,
            })
            .collect();
        let total = [sites.iter().map(|s| s.men).sum(), sites.iter().map(|s| s.ind).sum()];
        let powers = (0..sites.len()).map(|i| Power { name: map.power_name(i), next: 1, corps: vec!["第1军团".into()], ..Default::default() }).collect();
        let mut world = World::from_units(GameMode::Ext, t.cols, t.rows, 128, 0, Vec::new(), seed, seed ^ 0x571);
        world.terrain = t.clone();
        world.ai_external = true;
        world.many = true;
        let mut g = Grand { world, sites, powers, news: Vec::new(), total };
        let mut taken = HashSet::new();
        for i in 0..g.sites.len() {
            for _ in 0..(g.sites[i].men * START_DAYS / COST_MEN).round().max(1.0) as usize {
                g.raise(i, 0, &mut taken);
            }
        }
        for p in &mut g.powers {
            p.raised = 0;
        }
        g.news.clear();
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

    /// 在第 `i` 个县放一个营，编进第 `c` 军团。只管放人，不算账。
    fn raise(&mut self, i: usize, c: u8, taken: &mut HashSet<Axial>) -> Option<u16> {
        let (at, f) = (self.sites[i].at, self.sites[i].owner);
        let (col, row) = axial_to_offset(at);
        let cells = muster(&self.world.terrain, (col as f64, row as f64), BATTALION, taken);
        let p = &mut self.powers[f.0 as usize];
        if cells.len() < BATTALION || p.next > 9999 {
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
        let what = format!("在{}部署{g}营（{}）", self.sites[i].name, p.corps.get(c as usize).map_or("", |s| s));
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
        self.world.advance();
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

    /// 城区里只有一家外来的战斗部队：旗往上插，插满就易手。主人还在城里、或者几家外来的挤在一起：停住。
    /// 外来的走光了：旗一点点落回去。溃退的不算。
    fn plant_flags(&mut self) {
        let spots: HashMap<Axial, usize> = self.sites.iter().enumerate().flat_map(|(i, s)| s.cells.iter().map(move |&c| (c, i))).collect();
        let mut on: BTreeMap<usize, u128> = BTreeMap::new();
        for u in &self.world.units {
            if u.strength > 0.0 && is_combat(u.kind) {
                if let Some(&k) = spots.get(&u.pos).filter(|_| !self.world.is_routing(&u.id)) {
                    *on.entry(k).or_default() |= 1 << u.faction.0;
                }
            }
        }
        for (i, s) in self.sites.iter_mut().enumerate() {
            let here = on.get(&i).copied().unwrap_or(0);
            let strangers = here & !(1 << s.owner.0);
            if strangers == 0 {
                s.flag = s.flag.map(|(f, n)| (f, n - 1)).filter(|x| x.1 > 0);
            } else if here == strangers && strangers.count_ones() == 1 {
                let f = Faction(strangers.trailing_zeros() as u8);
                let n = s.flag.filter(|x| x.0 == f).map_or(0, |x| x.1) + 1;
                s.flag = Some((f, n));
                if n >= FLAG_TICKS {
                    let old = std::mem::replace(&mut s.owner, f);
                    // 换了主人，攒下的人力就散了
                    (s.flag, s.pool) = (None, 0.0);
                    self.news.push((self.world.tick, f, format!("从{}手里占领{}", self.powers[old.0 as usize].name, s.name), s.at));
                }
            }
        }
    }
}

// ------------------------------------------------------------ 参谋：把“这个营去哪”变成每个连的命令

/// 每个营隔多少回合重新下一次命令。
const THINK: i32 = 16;
/// 派出去打别人的营，要留几分之一看家（至少一个）。
const RESERVE: usize = 4;
/// 行军时一次往前走多少格。
const STRIDE: usize = 20;
/// 比这远的目标分几站走（格）。
const FAR: i32 = 130;
/// 敌人这么近就打。
const CONTACT: i32 = 6;

struct Mission {
    goal: Axial,
    route: Arc<Vec<Axial>>,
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
                self.missions.insert(b, Mission { goal, route: Arc::new(route) });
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
        for (i, u) in w.units.iter().enumerate().filter(|(_, u)| u.faction == self.me && u.strength > 0.0) {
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
        let seen = g.world.visible_foes(self.me);
        let seen: Vec<Axial> = seen.into_iter().map(|i| g.world.units[i].pos).collect();
        let foes = Foes::new(seen.into_iter());
        let due: Vec<u16> = groups.keys().copied().filter(|&b| due(b)).collect();
        if self.auto {
            self.assign(g, &groups, &due, &foes);
        }
        let mut out = Vec::new();
        for b in due {
            self.march(&g.world, b, &groups[&b], &foes, &mut out);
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
        let most = groups.len() - (groups.len() / RESERVE).max(1).min(groups.len());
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
                    let need = if mine { 1.0 } else { 2.0 } + threat as f64 / 8.0;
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
                    self.missions.insert(b, Mission { goal: p, route });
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
