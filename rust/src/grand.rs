//! 大地图战争：每个县是人力点（人口），每个地级市有一个工业点（GDP）。占住就有产出，攒够了手动部署新部队。
//! 引擎管走路和打仗；这里管资源点、部署和胜负，以及替营一级行军的参谋、会抢点的 AI。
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
/// 每个县的人力最多攒这么多天的产出；开局先有一半。
pub const CAP_DAYS: f64 = 20.0;
/// 开局兵力 = 全图人口攒这么多天；七成由双方平分，三成看各自控制的人口（按浙江图电脑对打调的）。
pub const START_DAYS: f64 = 10.0;
/// 敌军离部署点这么近就不能部署。
pub const DEPLOY_CLEAR: i32 = 8;
/// 控制全图这么多资源就赢（人力、工业各算份额再平均）。
pub const WIN_SHARE: f64 = 0.75;
/// 开局一个军团大约多少个营。
const CORPS: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Men = 0,
    Works = 1,
}

/// 一个资源点。
pub struct Site {
    pub name: String,
    pub kind: Kind,
    pub at: Axial,
    /// 每天产出：人力（万人）或工业（亿元）。
    pub yields: f64,
    /// 最后站在上面的是谁，就归谁；开局按中线划分。
    pub owner: Faction,
    /// 攒下的人力，到 `cap` 为止。工业点不在本地攒，直接进全国总库。
    pub pool: f64,
}

impl Site {
    pub fn cap(&self) -> f64 {
        self.yields * CAP_DAYS
    }
}

pub struct Grand {
    pub world: World,
    pub sites: Vec<Site>,
    /// 双方工业总库 [蓝, 红]。
    pub industry: [f64; 2],
    /// 双方开战以来部署了多少个营。
    pub raised: [u32; 2],
    /// 双方各军团的名字；每个营归哪个军团。
    pub corps: [Vec<String>; 2],
    pub corps_of: [HashMap<u16, u8>; 2],
    /// 最近发生的占领、部署：回合、谁、说什么、在哪。
    pub news: Vec<(i32, Faction, String, Axial)>,
    total: [f64; 2],
    next: [u32; 2],
}

pub fn unit_battalion(id: &str) -> u16 {
    id[1..5].parse().unwrap_or(0)
}

fn company(f: Faction, g: u32, k: usize, pos: Axial) -> Unit {
    let kind = if k == 0 { UnitKind::Artillery } else { UnitKind::Infantry };
    let (s, (tag, side)) = (tpl(kind), if f == Faction::Blue { ("蓝", "b") } else { ("红", "r") });
    Unit {
        id: format!("{side}{g:04}-{k:02}"),
        name: format!("{tag}{g}营{}连", k + 1),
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
    /// 开局：沿双方首都的连线切一刀，两边资源各占一半；按人口驻军，几个营编一个军团。
    pub fn new(map: &Nation, seed: u64) -> Grand {
        let t = &map.terrain;
        let xy = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            (c as f64, r as f64 * 0.866)
        };
        let (hb, hr) = (xy(t.hq(Faction::Blue)), xy(t.hq(Faction::Red)));
        let axis = (hb.0 - hr.0, hb.1 - hr.1);
        let along = |a: Axial| xy(a).0 * axis.0 + xy(a).1 * axis.1;
        let across = |a: Axial| xy(a).0 * axis.1 - xy(a).1 * axis.0;
        let men = map.extra.counties.iter().map(|p| (p.0.clone(), Kind::Men, offset_to_axial(p.1, p.2), p.3));
        let works = map.extra.works.iter().map(|p| (p.0.clone(), Kind::Works, offset_to_axial(p.1, p.2), p.3));
        let mut sites: Vec<Site> = men.chain(works).map(|(name, kind, at, yields)| Site { name, kind, at, yields, owner: Faction::Blue, pool: if kind == Kind::Men { yields * CAP_DAYS / 2.0 } else { 0.0 } }).collect();
        let mut total = [0.0; 2];
        for s in &sites {
            total[s.kind as usize] += s.yields;
        }
        let mut order: Vec<usize> = (0..sites.len()).collect();
        order.sort_by(|&a, &b| along(sites[a].at).total_cmp(&along(sites[b].at)).then(a.cmp(&b)));
        let mut sum = 0.0;
        for i in order {
            let w = sites[i].yields / total[sites[i].kind as usize] / 2.0;
            if sum + w / 2.0 < 0.5 {
                sites[i].owner = Faction::Red;
            }
            sum += w;
        }
        let mut world = World::from_units(GameMode::Ext, t.cols, t.rows, 128, 0, Vec::new(), seed, seed ^ 0x571);
        world.terrain = t.clone();
        world.ai_external = true;
        let mut g = Grand { world, sites, industry: [0.0; 2], raised: [0; 2], corps: Default::default(), corps_of: Default::default(), news: Vec::new(), total, next: [1; 2] };
        let mut taken = HashSet::new();
        for f in [Faction::Blue, Faction::Red] {
            // 顺着战线从一头排到另一头，相邻的营编进同一个军团
            let mut mine: Vec<usize> = (0..g.sites.len()).filter(|&i| g.sites[i].kind == Kind::Men && g.sites[i].owner == f).collect();
            mine.sort_by(|&a, &b| across(g.sites[a].at).total_cmp(&across(g.sites[b].at)).then(a.cmp(&b)));
            let men: f64 = mine.iter().map(|&i| g.sites[i].yields).sum();
            let scale = (g.total[0] / 2.0 * 0.7 + men * 0.3) / men.max(1.0) * START_DAYS / COST_MEN;
            let (mut due, mut n) = (0.5, 0);
            for i in mine {
                due += g.sites[i].yields * scale;
                while due >= 1.0 {
                    due -= 1.0;
                    if n % CORPS == 0 {
                        g.new_corps(f);
                    }
                    let c = g.corps[side_no(f)].len() - 1;
                    n += g.raise(i, c as u8, &mut taken).is_some() as usize;
                }
            }
        }
        g.raised = [0; 2];
        g.news.clear();
        g.world.rebuild_occupancy();
        g
    }

    /// 一方控制了全图多少资源（0～1）。
    pub fn share(&self, f: Faction) -> f64 {
        let s = self.income(f);
        (s[0] / self.total[0] + s[1] / self.total[1]) / 2.0
    }

    /// 一方每天产出多少 [人力, 工业]。
    pub fn income(&self, f: Faction) -> [f64; 2] {
        let mut s = [0.0; 2];
        for p in self.sites.iter().filter(|p| p.owner == f) {
            s[p.kind as usize] += p.yields;
        }
        s
    }

    /// 新建一个军团，返回编号。
    pub fn new_corps(&mut self, f: Faction) -> u8 {
        let v = &mut self.corps[side_no(f)];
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
        let side = side_no(f);
        if cells.len() < BATTALION || self.next[side] > 9999 {
            return None;
        }
        let g = self.next[side];
        self.next[side] += 1;
        self.raised[side] += 1;
        taken.extend(cells.iter().copied());
        // 步兵先占靠近县城的格子，炮兵放最外面
        for (k, &pos) in cells.iter().rev().enumerate() {
            self.world.units.push(company(f, g, k, pos));
        }
        self.corps_of[side].insert(g as u16, c);
        let what = format!("在{}部署{g}营（{}）", self.sites[i].name, self.corps[side].get(c as usize).map_or("", |s| s));
        self.news.push((self.world.tick, f, what, at));
        Some(g as u16)
    }

    /// 在第 `i` 个县部署能抽到的县：由近到远。
    fn levy(&self, i: usize) -> Vec<usize> {
        let (at, f) = (self.sites[i].at, self.sites[i].owner);
        let mut v: Vec<(i32, usize)> = self.sites.iter().enumerate().filter(|(_, s)| s.kind == Kind::Men && s.owner == f && s.pool > 0.0).map(|(k, s)| (hex_distance(s.at, at), k)).filter(|x| x.0 <= LEVY).collect();
        v.sort_unstable();
        v.into_iter().map(|x| x.1).collect()
    }

    /// 部署一个营到第 `i` 个县，编进第 `c` 军团（None = 新建一个）：扣附近各县的人力、全国的工业。
    pub fn deploy(&mut self, f: Faction, i: usize, c: Option<u8>) -> Result<u16, String> {
        let s = self.sites.get(i).ok_or("没有这个地方")?;
        if s.kind != Kind::Men || s.owner != f {
            return Err("只能部署到自己控制的县".into());
        }
        if c.is_some_and(|c| c as usize >= self.corps[side_no(f)].len()) {
            return Err("没有这个军团".into());
        }
        if self.industry[side_no(f)] < COST_IND {
            return Err(format!("全国工业不够：{:.0} / {COST_IND:.0}", self.industry[side_no(f)]));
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
                self.corps[side_no(f)].pop();
            }
            return Err("附近没有空地".into());
        };
        let mut left = COST_MEN;
        for k in from {
            let take = self.sites[k].pool.min(left);
            self.sites[k].pool -= take;
            left -= take;
        }
        self.industry[side_no(f)] -= COST_IND;
        self.world.rebuild_occupancy();
        Ok(b)
    }

    /// 推进一回合：打仗 → 占点 → 产出 → 判胜负。
    pub fn advance(&mut self) {
        if self.world.winner.is_some() {
            return;
        }
        self.world.advance();
        // 引擎自带的“占大本营 / 全歼”在这里不算数：还能再部署，只看资源
        self.world.winner = None;
        self.world.win_reason.clear();
        self.world.hq_hold = [0; 2];
        self.capture();
        for s in &mut self.sites {
            match s.kind {
                Kind::Men => s.pool = (s.pool + s.yields / DAY).min(s.cap()),
                Kind::Works => self.industry[side_no(s.owner)] += s.yields / DAY,
            }
        }
        for f in [Faction::Blue, Faction::Red] {
            let v = self.share(f);
            if v >= WIN_SHARE {
                self.world.winner = Some(f);
                self.world.win_reason = format!("{}控制了全图 {:.0}% 的资源，赢得战争！", if f == Faction::Blue { "蓝方" } else { "红方" }, v * 100.0);
            }
        }
        let old = self.news.len().saturating_sub(200);
        self.news.drain(..old);
    }

    /// 战斗部队站在点上、点上没有对方，就归它；走开以后仍然归它。溃退的不算。
    fn capture(&mut self) {
        let spots: HashMap<Axial, usize> = self.sites.iter().enumerate().map(|(i, s)| (s.at, i)).collect();
        let mut on: BTreeMap<usize, [bool; 2]> = BTreeMap::new();
        for u in &self.world.units {
            if u.strength > 0.0 && is_combat(u.kind) {
                if let Some(&k) = spots.get(&u.pos).filter(|_| !self.world.is_routing(&u.id)) {
                    on.entry(k).or_default()[side_no(u.faction)] = true;
                }
            }
        }
        for (i, who) in on {
            let f = match who {
                [true, false] => Faction::Blue,
                [false, true] => Faction::Red,
                _ => continue,
            };
            let s = &mut self.sites[i];
            if s.owner != f {
                s.owner = f;
                // 换了主人，攒下的人力就散了
                s.pool = 0.0;
                self.news.push((self.world.tick, f, format!("占领{}{}", s.name, if s.kind == Kind::Works { "工业点" } else { "" }), s.at));
            }
        }
    }
}

// ------------------------------------------------------------ 参谋：把“这个营去哪”变成每个连的命令

/// 每个营隔多少回合重新下一次命令。
const THINK: i32 = 16;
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
    /// 城到城的路线；空 = 走不通。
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

    /// 每回合调用一次：派目标、赶路、接敌。只用本方看得见的敌军；各城归谁是公开的。
    pub fn command(&mut self, g: &mut Grand) {
        let tick = g.world.tick;
        let due = |b: u16| (b as i32 + tick) % THINK == 0;
        if self.deploys && tick % THINK == 0 {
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

    /// AI 部署：工业够就在人力攒够的县里，挑离前线最近的部署，编进最近的军团。
    fn build(&mut self, g: &mut Grand) {
        let side = side_no(self.me);
        if g.industry[side] < COST_IND {
            return;
        }
        let foe: Vec<Axial> = g.sites.iter().filter(|s| s.owner != self.me).map(|s| s.at).collect();
        // 人力满了的县先用，免得白白浪费
        let mut own: Vec<(i32, usize)> = g.sites.iter().enumerate().filter(|(_, s)| s.kind == Kind::Men && s.owner == self.me && s.pool > 0.3 * s.cap()).map(|(i, s)| (foe.iter().map(|&p| hex_distance(p, s.at)).min().unwrap_or(0), i)).collect();
        own.sort_unstable();
        let groups = self.groups(&g.world);
        for (_, i) in own.into_iter().take(40) {
            if g.industry[side] < COST_IND {
                break;
            }
            let at = g.sites[i].at;
            let near = groups.iter().min_by_key(|(b, x)| (hex_distance(x.mid(), at), **b)).and_then(|(b, _)| g.corps_of[side].get(b).copied()).unwrap_or(0);
            let _ = g.deploy(self.me, i, Some(near));
        }
    }

    /// 给闲着的营派目标：抢最近、最值钱、还没人去的点；自家的点告急就回防。
    fn assign(&mut self, g: &mut Grand, groups: &BTreeMap<u16, Group>, due: &[u16], foes: &Foes) {
        let spots: Vec<(usize, Axial)> = g.sites.iter().enumerate().map(|(i, s)| (i, s.at)).collect();
        let threats: Vec<usize> = spots.iter().map(|&(_, p)| foes.within(p, 16).count()).collect();
        let mut going: HashMap<Axial, usize> = HashMap::new();
        for m in self.missions.values() {
            *going.entry(m.goal).or_default() += 1;
        }
        let mean: [f64; 2] = std::array::from_fn(|k| g.total[k] / g.sites.iter().filter(|s| s.kind as usize == k).count().max(1) as f64);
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
            }
            if self.manual.contains(&b) || grp.org < 0.5 * grp.members.len() as f64 {
                continue;
            }
            let mut options: Vec<(f64, usize, Axial)> = spots
                .iter()
                .filter_map(|&(i, p)| {
                    let (s, threat) = (&g.sites[i], threats[i]);
                    let mine = s.owner == self.me;
                    if mine && threat == 0 {
                        return None;
                    }
                    let crowd = going.get(&p).copied().unwrap_or(0) as f64;
                    // 县派一个营、工业点派两个；看得见的守军越多，派得越多
                    let need = if s.kind == Kind::Works { 2.0 } else { 1.0 } + threat as f64 / 8.0;
                    let worth = (s.yields / mean[s.kind as usize]).clamp(0.3, 4.0).sqrt();
                    let d = hex_distance(at, p) as f64 + 20.0;
                    Some((d * (1.0 + crowd / need).powi(2) / worth * if mine { 0.6 } else { 1.0 }, i, p))
                })
                .collect();
            options.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.2.q, a.2.r).cmp(&(b.2.q, b.2.r))));
            let home = (0..g.sites.len()).min_by_key(|&i| (hex_distance(g.sites[i].at, at), i)).unwrap();
            for &(_, i, p) in options.iter().take(6) {
                // 目标太远：先去顺路的自家县，一站一站往前走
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
                    self.missions.insert(b, Mission { goal: p, route });
                    break;
                }
            }
        }
    }

    /// 从 `at` 去 `goal`（第 `to` 个城市的点）。离得远就先查城到城的老路线，不用每个营都找一遍。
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
        let ok = |p: Axial| w.terrain.cell(p).is_some() && !matches!(w.terrain.ground(p), WATER | OUTSIDE);
        for (n, &i) in grp.members.iter().enumerate() {
            let u = &w.units[i];
            if w.is_routing(&u.id) || u.bombard_target.is_some() {
                continue;
            }
            let foe = foes.within(u.pos, CONTACT).min_by_key(|&p| (hex_distance(p, u.pos), p.q, p.r));
            let gun = u.kind == UnitKind::Artillery;
            if tired || gun && foe.is_some() {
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
