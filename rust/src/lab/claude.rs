//! AI 擂台选手「Claude」（id: `lab-claude`）。会战部分沿用「合围歼灭」（encircle.rs）的战术层，外面加了一层战略：
//!
//! 1. 突击队（胜负手）：开局抽 1/7 步兵（11 个连）沿己方左手边的地图边缘（离边 6 行，在敌军主力视野外）绕到
//!    敌方大本营侧后，在 12 行外集结，到齐后各占大本营的一个相邻格同时夹击（6 路夹击每回合能打掉守军约 30 兵力）。
//!    大本营被守军围了一圈时，先打外圈空位最多的几格，打下一格只留一个连，其余转打旁边的格子。
//!    赶路时用代价场绕开看得见的敌军（迎面撞上对方的迂回部队会被拖住）。打光了隔 100 回合再组一支。
//! 2. 守家：大本营格 + 周围 6 格各一个连围成一圈（敌人得先打下外圈才贴得到大本营）；两个哨兵守在大本营两侧
//!    靠边缘处，看着沿边缘绕过来的迂回部队；敌军摸到大本营 14 格内、或绕到主力身后，就近抽 2 倍兵力回援。
//! 3. 不啃硬骨头：对方在自己大本营附近据壕固守（工事 ≥ 30）的阵地战术层当作看不见，主力不去硬冲
//!    （实测冲 cq战线 的壕沟一换二还多），优势达到 1.5 倍后才打。
//! 4. 残局：600 回合后炮比对方多一半、家门口安静，炮群开向敌方大本营一路轰过去；外面没兵时守军只留 2 个。
//! 5. 红蓝对称：所有平手时的排序键、寻路的平手顺序，红方都用旋转 180° 后的坐标（否则同样的代码执红执蓝
//!    结果天差地别）。
//!
//! 战术层（合围歼灭原有）：同步接敌、凑方向围攻、集中打击、步炮协同、不扎堆，见 encircle.rs 开头的说明。

use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub const ID: &str = "lab-claude";
pub const NAME: &str = "Claude";

/// 列阵距离：离最近敌军这么远时停下等主力（敌步兵射程 2，留一格余量）。
const STAGE_DIST: i32 = 4;
/// 多少比例的步兵进入列阵距离后全线冲击。
const ASSAULT_READY: f64 = 0.6;
/// 无论是否列阵完毕，到这一回合也开始冲击。
const ASSAULT_DEADLINE: i32 = 160;
/// 攻击位搜索半径（格）。
const SLOT_RADIUS: i32 = 14;
/// 炮兵保持与最近敌军的距离。
const ART_STANDOFF: i32 = 8;
/// 敌步兵进入这么近，炮兵后撤。
const ART_RETREAT: i32 = 3;
/// 步兵离最近己方炮兵不超过这么远（炮兵射程 10，留出余量），否则原地等炮兵跟上。
const ART_LEASH: i32 = 9;
/// 炮兵离最近己方步兵超过这么远就向步兵靠拢。
const INF_LEASH: i32 = 7;
/// 敌军进入己方炮阵这么近，步兵优先回援拦截。
const GUARD_RADIUS: i32 = 5;
const GUARD_BONUS: f64 = 90.0;
/// 多少比例的炮兵能打到敌军，才算炮兵到位。
const ART_READY: f64 = 0.5;
/// 记住看见过的敌军多少回合。
const MEMORY_TICKS: i32 = 40;
/// 敌军进入己方大本营这么近，全军优先回援。
const HQ_ALERT: i32 = 14;
const HQ_BONUS: f64 = 160.0;
/// 敌方大本营空着且在这么近时，派最近的连去抢。
const HQ_GRAB: i32 = 18;
/// 偷袭小队：开局抽步兵连数的 1/30（2～5 个连），沿地图边缘绕过敌军视野，直扑敌方大本营。
const RAID_SHARE: usize = 7;
const RAID_MIN: usize = 2;
const RAID_MAX: usize = 12;
/// 在离敌方大本营这么多行处集结（敌方大本营守军视野 10 格外一点）。
const RAID_STAGE: i32 = 12;
/// 集结点最多等这么多回合。
const RAID_WAIT: i32 = 30;
/// 攻击位上已有 3 个连时，最多再等这么多回合就开打。
const RAID_SLOT_WAIT: i32 = 6;
/// 优势达到这么多（×100）就派突击队；最晚这一回合派。
const RAID_ADV: i32 = 125;
const RAID_LATE: i32 = 450;
const RAID_LOSE: i32 = 85;
/// 哨兵个数与位置（大本营往前几列、上下几行）。
const SENTRIES: usize = 2;
const SENTRY_COL: i32 = 8;
const SENTRY_ROW: i32 = 22;
/// 残局炮攻最早从这一回合开始。
const SIEGE_TICK: i32 = 600;
/// 突击队打光后隔这么多回合再组一支。
const RERAID_GAP: i32 = 100;
/// 对方大本营附近记得的守军超过这么多就不再派。
const RERAID_MAX_DEF: usize = 5;
/// 这一回合后，外面没兵时守军可以只留 2 个。
const RELEASE_TICK: i32 = 700;
/// 冲大本营这么多回合还没拿下，就改去抄炮兵。
const RAID_STRIKE_MAX: i32 = 60;
/// 绕行航道离地图边缘几格。
const RAID_LANE: i32 = 6;
/// 航道上折向集结点的那一列（相对敌方大本营所在列，往敌后为正）。
const RAID_L1_OFF: i32 = 2;
/// 敌方可见炮兵数 × 这个倍数 ≤ 己方炮兵数，才算炮战占上风、可以全线冲击。
const COUNTER_BATTERY_RATIO: usize = 2;
/// 炮战没打赢时，总攻最晚推迟到这一回合。
const ASSAULT_DEADLINE_GUNS: i32 = 420;
/// 步炮协同：敌格工事数值达到这么多（0～240）、且己方炮兵够得着时，步兵先不冲，等炮火把工事轰下来。
const PREP_LEVEL: i32 = 120;
/// 炮兵对“步兵正在冲 / 等着冲”的敌格的火力加成（压制守军、拆工事）。
const ASSAULT_FIRE_BONUS: f64 = 2.0;
const PREP_FIRE_BONUS: f64 = 2.5;
/// 每这么多个步兵连出一个大本营守军（最多 7 个：大本营 + 周围一圈）。
const GARRISON_PER: usize = 11;
/// 每这么多门炮留一门守家。
const HOME_GUN_PER: usize = 0;
/// 敌格工事达到这么多、又在对方半场，就当作固守阵地不去打。
const FORT_LVL: i32 = 30;
/// 离对方大本营这么近的固守阵地才回避（中场列阵等待的敌军照打）。
const FORT_DEPTH: i32 = 24;
/// “己方半场”的判定余量（格）。
const HALF_MARGIN: i32 = 0;
/// 到这一回合后不再回避固守阵地。
const LATE_TICK: i32 = 5000;
/// 己方存活连数达到敌方估计存活数的这么多倍（×10）后，固守阵地也打。
const ADV_RATIO: i32 = 15;
/// 防御阵位：开局位置往前这么多列。
const DEF_SHIFT: i32 = 20;
/// 炮群中心在主力步兵后面这么多列。
const BAT_BACK: i32 = 4;
/// 敌军离己方大本营比主力（中位数）近这么多格，就算绕到身后来偷家；超过 REAR_MAX 格不管。
const REAR_GAP: i32 = 8;
const REAR_MAX: i32 = 40;
/// 大规模会战每回合分给各连的 A* 扩展预算。
const LARGE_BATTLE_PATH_BUDGET: usize = 160_000;
const MAX_PATH_EXPANSIONS: usize = 20_000;

fn casualties(atk: f64, def: f64) -> f64 {
    // 与引擎 compute_casualties 相同的公式（引擎未公开该函数，这里按规则文档复写）
    if atk <= 0.0 {
        return 0.0;
    }
    let raw = if atk <= def { f64::max(1.5, atk * 0.14) } else { f64::max(1.5, def * 0.14 + (atk - def) * 0.38) };
    raw * LETHALITY_FACTOR
}

fn ratio(u: &Unit) -> f64 {
    f64::max(0.25, u.strength / tpl(u.kind).max_strength)
}

/// 跨回合记忆（指挥官进程常驻，可以保留状态）。
#[derive(Default)]
pub struct Ai {
    assault: bool,
    /// 大本营守军（连 ID）：全部叠在大本营格上据壕固守，只守不攻。
    garrison: Vec<String>,
    /// 守军各自的岗位（大本营格或周围一格）。
    post: HashMap<String, Axial>,
    /// 留守炮兵及其阵位。
    home_guns: HashMap<String, Axial>,
    home_formed: bool,
    /// 主力的防御阵位（开局位置往前几列）。
    home_post: HashMap<String, Axial>,
    /// 见过对方在自己半场据壕固守。
    fort_seen: bool,
    /// 敌军每个连最后一次看见的位置与回合；确认歼灭的敌连。
    last_seen: HashMap<String, (Axial, i32)>,
    foe_dead: std::collections::HashSet<String>,
    /// 记住的敌军炮兵位置。
    gun_mem: HashMap<String, (Axial, i32)>,
    raid_hunt: bool,
    raid_l0: i32,
    raid_dead: i32,
    reraid: bool,
    siege: bool,
    sentries: HashMap<String, Axial>,
    sentries_formed: bool,
    strike_since: i32,
    /// 迷雾下的记忆：最近见过的敌军位置与回合（视野里确认不在了就忘掉）。
    memory: HashMap<String, (Axial, i32)>,
    /// 每个连上次下达的目的地与回合，避免每回合重复寻路。
    last_dest: HashMap<String, (Axial, i32)>,
    astar: AStar,
    /// 偷袭小队（连 ID）与是否已经编组；`raid_leg` 是当前要去的航点序号。
    raiders: Vec<String>,
    raid_formed: bool,
    raid_leg: u8,
    raid_since: i32,
    raid_lane: i32,
    /// 不派偷袭小队（供「侦察集中」当战术层用）。
    no_raid: bool,
    /// 反炮兵：炮兵已在敌炮射程外集结完毕、正在一起推进
    gun_push: bool,
}

struct Grid {
    cols: i32,
    rows: i32,
}

impl Grid {
    fn cell(&self, a: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(a);
        if c < 0 || r < 0 || c >= self.cols || r >= self.rows { None } else { Some((r * self.cols + c) as usize) }
    }
}

impl Ai {
    pub fn new() -> Ai {
        Ai::default()
    }

    /// 不派偷袭小队的版本（其余战术不变）。
    pub fn without_raid() -> Ai {
        Ai { no_raid: true, ..Ai::default() }
    }

    /// 大本营守军（连 ID）。
    pub fn garrison(&self) -> &[String] {
        &self.garrison
    }

    /// 忘掉某个连的上次目的地：下回合重新寻路（这期间它的路线被别人改过）。
    pub fn forget_route(&mut self, id: &str) {
        self.last_dest.remove(id);
    }

    /// 是否已经发起全线冲击（诊断用）。
    pub fn assault_started(&self) -> bool {
        self.assault
    }

    /// 为 `me` 生成本回合命令。`w` 是指挥官按局面还原的世界（己方部队带路线 / 炮击目标）。
    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let g = Grid { cols: w.cols, rows: w.rows };
        let n = (w.cols * w.rows) as usize;

        // ---- 占位统计
        let mut own_cnt = vec![0i32; n];
        let mut foe_cnt = vec![0i32; n];
        let mut foe_units: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, u) in w.units.iter().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            let Some(c) = g.cell(u.pos) else { continue };
            if u.faction == me {
                own_cnt[c] += 1;
            } else {
                foe_cnt[c] += 1;
                foe_units.entry(c).or_default().push(i);
            }
        }
        // ---- 寻路预算（本回合所有寻路共用）
        let own_total = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).count();
        let path_limit = if w.per_side_count() > 250 {
            (LARGE_BATTLE_PATH_BUDGET / own_total.max(1)).min(MAX_PATH_EXPANSIONS)
        } else {
            MAX_PATH_EXPANSIONS
        };
        self.astar.begin_turn(&g, &own_cnt, &foe_cnt, path_limit, me == Faction::Red);

        // ---- 大本营与视野
        let my_hq = headquarters(w.cols, w.rows, me);
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let seen = crate::arena::vision_mask(w.cols, w.rows, w.units.iter().filter(|u| u.faction == me).map(|u| u.pos), VISION_RANGE);
        let in_sight = |a: Axial| g.cell(a).is_some_and(|c| seen[c]);
        // 战损统计：上回合还看得见、这回合不见了、而它周围一格都在视野里（走不出去）→ 确认歼灭
        {
            let now: HashMap<&str, &Unit> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).map(|u| (u.id.as_str(), u)).collect();
            for (id, (p, t)) in self.last_seen.iter() {
                if *t == w.tick - 1 && !now.contains_key(id.as_str()) && in_sight(*p) && p.neighbors().iter().all(|&b| g.cell(b).is_none() || in_sight(b)) {
                    self.foe_dead.insert(id.clone());
                }
            }
            for (id, u) in &now {
                self.last_seen.insert(id.to_string(), (u.pos, w.tick));
                if u.kind == UnitKind::Artillery {
                    self.gun_mem.insert(id.to_string(), (u.pos, w.tick));
                }
            }
            let dead = &self.foe_dead;
            self.gun_mem.retain(|id, (p, t)| !dead.contains(id) && (now.contains_key(id.as_str()) || (!in_sight(*p) && w.tick - *t <= 60)));
        }
        // 记忆：记下看见的；视野里确认不在了、或太久没见的忘掉
        for u in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            self.memory.insert(u.id.clone(), (u.pos, w.tick));
        }
        let visible_ids: std::collections::HashSet<&str> = w.units.iter().filter(|u| u.faction != me).map(|u| u.id.as_str()).collect();
        self.memory.retain(|id, (pos, t)| visible_ids.contains(id.as_str()) || (!in_sight(*pos) && w.tick - *t <= MEMORY_TICKS));
        let mut ghosts: Vec<Axial> = self.memory.iter().filter(|(id, _)| !visible_ids.contains(id.as_str())).map(|(_, (p, _))| *p).collect();
        ghosts.sort_by_key(|&a| key(a, me));
        ghosts.dedup();

        let mut orders: Vec<Order> = Vec::new();
        let mut decided = vec![false; w.units.len()];
        if self.home_post.is_empty() {
            self.fort_seen = knob(me, "DEFSTART", 0) != 0;
            let fwd = if axial_to_offset(my_hq).0 < w.cols / 2 { 1 } else { -1 };
            let shift = knob(me, "DEFSHIFT", DEF_SHIFT);
            for u in w.units.iter().filter(|u| u.faction == me) {
                let (c, r) = axial_to_offset(u.pos);
                self.home_post.insert(u.id.clone(), offset_to_axial((c + fwd * shift).clamp(0, w.cols - 1), r));
            }
        }

        // ---- 大本营守军：大本营格 + 周围 6 格各一个连围成一圈。敌人要先打下外圈才能贴到大本营，
        //      多路同时夹击大本营这一招（偷袭小队的杀手锏）就用不上了。
        {
            let all_inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry).collect();
            let alive: std::collections::HashSet<&str> = all_inf.iter().map(|&i| w.units[i].id.as_str()).collect();
            self.garrison.retain(|id| alive.contains(id.as_str()));
            self.post.retain(|id, _| alive.contains(id.as_str()));
            let mut posts: Vec<Axial> = vec![my_hq];
            posts.extend(neighbors_for(my_hq, me).into_iter().filter(|&b| g.cell(b).is_some()));
            let mut want = (all_inf.len() / GARRISON_PER).clamp(1, posts.len()).min(all_inf.len());
            // 残局：外面没兵了、家门口也没敌人，守军只留 2 个，其余去组突击队
            let free_inf = all_inf.iter().filter(|&&i| !self.garrison.contains(&w.units[i].id) && !self.raiders.contains(&w.units[i].id)).count();
            let quiet = !w.units.iter().any(|u| u.faction != me && u.strength > 0.0 && hex_distance(u.pos, my_hq) <= 20);
            if w.tick >= knob(me, "RELEASE", RELEASE_TICK) && free_inf < 4 && quiet {
                want = want.min(2);
                while self.garrison.len() > want {
                    // 先放外圈的
                    let k = (0..self.garrison.len()).rev().find(|&k| self.post.get(&self.garrison[k]) != Some(&my_hq)).unwrap_or(self.garrison.len() - 1);
                    let id = self.garrison.remove(k);
                    self.post.remove(&id);
                }
            }
            while self.garrison.len() < want {
                let Some(&slot) = posts.iter().find(|p| !self.post.values().any(|q| q == *p)) else { break };
                let pick = all_inf.iter().copied().filter(|&i| !self.garrison.contains(&w.units[i].id) && !self.raiders.contains(&w.units[i].id) && !self.sentries.contains_key(&w.units[i].id)).min_by_key(|&i| (hex_distance(w.units[i].pos, slot), i));
                match pick {
                    Some(i) => {
                        self.garrison.push(w.units[i].id.clone());
                        self.post.insert(w.units[i].id.clone(), slot);
                    }
                    None => break,
                }
            }
            for id in self.garrison.clone().iter() {
                let Some(i) = (0..w.units.len()).find(|&i| &w.units[i].id == id) else { continue };
                decided[i] = true;
                let post = self.post.get(id).copied().unwrap_or(my_hq);
                let u = &w.units[i];
                if u.pos == post {
                    // 贴上来的敌人扎堆（反击弱）或已残血：主动打，否则据壕固守
                    // 两个以上守军格同时贴着的敌格：从两个方向一起打（夹击 +20%，反击由两家平摊，很划算）
                    let multi = knob(me, "RINGHIT", 1) != 0;
                    let tgt = post.neighbors().into_iter().filter_map(|b| {
                        let c = g.cell(b)?;
                        if foe_cnt[c] == 0 { return None; }
                        let lead = foe_units[&c].iter().map(|&k| w.units[k].strength).fold(0.0, f64::max);
                        let guards = b.neighbors().iter().filter(|&&x| g.cell(x).is_some_and(|xc| own_cnt[xc] > 0) && self.post.values().any(|&p| p == x)).count();
                        (foe_cnt[c] >= 3 || lead <= 35.0 || (multi && guards >= 2 && foe_cnt[c] <= 2)).then_some((foe_cnt[c] * 100 + guards as i32 * 50 - lead as i32, b))
                    }).max_by_key(|x| (x.0, key(x.1, me)));
                    match tgt {
                        Some((_, b)) => {
                            if u.path.first() != Some(&b) || u.path.len() != 1 {
                                orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                            }
                        }
                        None => hold(&mut orders, u),
                    }
                } else if g.cell(post).is_some_and(|c| foe_cnt[c] == 0) {
                    self.go(w, &g, &foe_cnt, i, post, None, &mut orders);
                } else if hex_distance(u.pos, post) == 1 {
                    // 外圈的格子被敌人占了：夺回来
                    if u.path.first() != Some(&post) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![post]), ..Default::default() });
                    }
                } else {
                    self.go(w, &g, &foe_cnt, i, post, Some(1), &mut orders);
                }
            }
        }

        // ---- 哨兵：两个连守在大本营两侧靠地图边缘的地方，看着沿边缘绕过来的迂回部队（主力视野够不到那里）
        {
            let fwd = if axial_to_offset(my_hq).0 < w.cols / 2 { 1 } else { -1 };
            let (hc, hr) = axial_to_offset(my_hq);
            let n_sent = knob(me, "SENTRY", SENTRIES as i32) as usize;
            let spots: Vec<Axial> = [-1, 1].iter().map(|&side| offset_to_axial((hc + fwd * SENTRY_COL).clamp(0, w.cols - 1), (hr + side * SENTRY_ROW).clamp(0, (w.rows - 1).max(0)))).take(n_sent).collect();
            let alive: std::collections::HashSet<&str> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.id.as_str()).collect();
            self.sentries.retain(|id, _| alive.contains(id.as_str()));
            if !self.sentries_formed && w.units.iter().filter(|u| u.faction == me && u.kind == UnitKind::Infantry).count() >= 30 {
                self.sentries_formed = true;
                for &spot in &spots {
                    let pick = (0..w.units.len()).filter(|&i| {
                        let u = &w.units[i];
                        u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry && !decided[i] && !self.garrison.contains(&u.id) && !self.sentries.contains_key(&u.id)
                    }).min_by_key(|&i| (hex_distance(w.units[i].pos, spot), i));
                    if let Some(i) = pick {
                        self.sentries.insert(w.units[i].id.clone(), spot);
                    }
                }
            }
            for i in 0..w.units.len() {
                let Some(&spot) = self.sentries.get(&w.units[i].id) else { continue };
                decided[i] = true;
                let u = &w.units[i];
                if u.pos == spot || !g.cell(spot).is_some_and(|c| foe_cnt[c] == 0) {
                    hold(&mut orders, u);
                } else {
                    self.go(w, &g, &foe_cnt, i, spot, None, &mut orders);
                }
            }
        }

        // ---- 留守炮兵：几门炮留在大本营前方，轰击摸到家门口的敌军（偷袭部队往往扎堆，一炮打一摞）
        {
            let fwd = if axial_to_offset(my_hq).0 < w.cols / 2 { 1 } else { -1 };
            let (hc, hr) = axial_to_offset(my_hq);
            let posts: Vec<Axial> = [(3, -2), (3, 2), (4, -4), (4, 4), (3, 0), (4, -6), (4, 6)]
                .iter()
                .map(|&(dc, dr)| offset_to_axial((hc + fwd * dc).clamp(0, w.cols - 1), (hr + dr).clamp(0, w.rows - 1)))
                .collect();
            let all_art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery).collect();
            self.home_guns.retain(|id, _| all_art.iter().any(|&i| &w.units[i].id == id));
            if !self.home_formed {
                self.home_formed = true;
                let per = knob(me, "HOMEGUN", HOME_GUN_PER as i32) as usize;
                let want = if per == 0 { 0 } else { (all_art.len() / per).min(posts.len()) };
                for k in 0..want {
                    let slot = posts[k];
                    if let Some(&i) = all_art.iter().filter(|&&i| !self.home_guns.contains_key(&w.units[i].id)).min_by_key(|&&i| (hex_distance(w.units[i].pos, slot), i)) {
                        self.home_guns.insert(w.units[i].id.clone(), slot);
                    }
                }
            }
            for &i in &all_art {
                let Some(&post) = self.home_guns.get(&w.units[i].id) else { continue };
                decided[i] = true;
                let u = &w.units[i];
                let tgt = foe_units.values().filter_map(|v| {
                    let e = w.units[v[0]].pos;
                    let d = hex_distance(u.pos, e);
                    (2..=ARTILLERY.range).contains(&d).then_some((v.len() as i32 * 10 - hex_distance(e, my_hq), e))
                }).max_by_key(|x| (x.0, key(x.1, me))).map(|x| x.1);
                if hex_distance(u.pos, post) <= 1 {
                    if let Some(e) = tgt {
                        if u.bombard_target != Some(e) {
                            orders.push(Order { unit: u.id.clone(), bombard: Some(e), ..Default::default() });
                        }
                                                continue;
                    }
                }
                if u.pos == post {
                    hold(&mut orders, u);
                } else {
                    self.go(w, &g, &foe_cnt, i, post, None, &mut orders);
                }
            }
        }

        self.raid(w, me, &g, &foe_cnt, foe_hq, &mut decided, &mut orders);

        // ---- 偷家警报：看见敌军摸到大本营附近，就近抽步兵回援（每个来犯的敌连派 2 个，外加 1 个）
        {
            let alert = knob(me, "ALERT", HQ_ALERT);
            // 绕到主力身后、离大本营比主力还近得多的敌军，也算偷家（迂回部队往往沿地图边缘绕过来）
            let mut md: Vec<i32> = w.units.iter().enumerate().filter(|(i, u)| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry && !decided[*i]).map(|(_, u)| hex_distance(u.pos, my_hq)).collect();
            md.sort_unstable();
            let median_d = md.get(md.len() / 2).copied().unwrap_or(0);
            let rear = knob(me, "REAR", REAR_GAP);
            let fwd_sign = if axial_to_offset(my_hq).0 < w.cols / 2 { 1 } else { -1 };
            let mut acols: Vec<i32> = w.units.iter().enumerate().filter(|(i, u)| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry && !decided[*i]).map(|(_, u)| axial_to_offset(u.pos).0).collect();
            acols.sort_unstable();
            let army_col = acols.get(acols.len() / 2).copied().unwrap_or(axial_to_offset(my_hq).0);
            let threats: Vec<Axial> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && {
                let d = hex_distance(u.pos, my_hq);
                // 在主力身后（比主力的中位数列更靠己方）的敌军
                let behind = fwd_sign * (axial_to_offset(u.pos).0 - army_col) < -2 && d <= REAR_MAX;
                d <= alert || (rear > 0 && d + rear < median_d && d <= REAR_MAX) || (knob(me, "BEHIND", 1) != 0 && behind)
            }).map(|u| u.pos).collect();
            if !threats.is_empty() {
                let mut cand: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !decided[i]).collect();
                cand.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), i));
                for &i in cand.iter().take(threats.len() * knob(me, "RESP", 20) as usize / 10 + 2) {
                    let u = &w.units[i];
                    let t = *threats.iter().min_by_key(|&&t| (hex_distance(u.pos, t), key(t, me))).unwrap();
                    // 已经贴上了就交给下面的近战逻辑去打
                    if hex_distance(u.pos, t) <= 1 {
                        continue;
                    }
                    decided[i] = true;
                    self.go(w, &g, &foe_cnt, i, t, Some(1), &mut orders);
                }
            }
        }

        if knob(me, "IDLE", 0) != 0 {
            return orders;
        }
        // ---- 残局炮攻：拖到后半场、炮比对方（记得住的）多一半以上、家门口安静，炮群开向敌方大本营，
        //      一路轰过去（炮击打格内每一个连，对方缩成一团的守军最怕这个）
        let my_guns: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !decided[i]).collect();
        let foe_guns_known = self.gun_mem.iter().filter(|(_, (_, t))| w.tick - *t <= 300).count().max(
            w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && u.kind == UnitKind::Artillery).count(),
        );
        let home_quiet = !w.units.iter().any(|u| u.faction != me && u.strength > 0.0 && hex_distance(u.pos, my_hq) <= 15);
        if !self.siege && w.tick >= knob(me, "SIEGE", SIEGE_TICK) && home_quiet && my_guns.len() >= 4 && my_guns.len() * 2 >= foe_guns_known * 3 {
            self.siege = true;
        }
        if self.siege && my_guns.len() < 3 {
            self.siege = false;
        }
        if self.siege {
            for &i in &my_guns {
                decided[i] = true;
                let u = &w.units[i];
                let tgt = foe_units.values().filter_map(|v| {
                    let e = w.units[v[0]].pos;
                    let d = hex_distance(u.pos, e);
                    if !(2..=ARTILLERY.range).contains(&d) {
                        return None;
                    }
                    let art = v.iter().filter(|&&k| w.units[k].kind == UnitKind::Artillery).count() as i32;
                    Some((art * 30 + v.len() as i32 * 10 - d, e))
                }).max_by_key(|x| (x.0, key(x.1, me))).map(|x| x.1);
                if let Some(e) = tgt {
                    if u.bombard_target != Some(e) {
                        orders.push(Order { unit: u.id.clone(), bombard: Some(e), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
                // 贴身的敌步兵：往回撤一步
                if w.units.iter().any(|f| f.faction != me && f.strength > 0.0 && f.kind == UnitKind::Infantry && hex_distance(f.pos, u.pos) <= 1) {
                    hold(&mut orders, u);
                    continue;
                }
                let goal = ghosts.iter().copied().filter(|&p| hex_distance(p, foe_hq) <= 12).min_by_key(|&p| (hex_distance(p, u.pos), key(p, me))).unwrap_or(foe_hq);
                self.go(w, &g, &foe_cnt, i, goal, Some(ARTILLERY.range - 1), &mut orders);
            }
        }
        // ---- 不啃硬骨头：对方在自己那半边据壕固守的阵地（工事 ≥ FORT_LVL）战术层当作看不见，
        //      主力不去硬冲（实测冲 cq战线 的壕沟一换二还多），留在己方半场打送上门来的敌人。
        let foe_all = foe_cnt.clone();
        let late = self.siege || w.tick >= knob(me, "LATE", LATE_TICK) || self.advantage(w, me) >= knob(me, "ADV", ADV_RATIO) as f64 / 10.0;
        let fort_lvl = knob(me, "FORT", FORT_LVL);
        let fort_depth = knob(me, "DEPTH", FORT_DEPTH);
        let mut fort_now = 0;
        foe_units.retain(|&c, v| {
            let pos = w.units[v[0]].pos;
            let ent = v.iter().map(|&k| w.units[k].entrench).max().unwrap_or(0);
            let my_half = hex_distance(pos, my_hq) <= hex_distance(pos, foe_hq) + HALF_MARGIN;
            let deep = hex_distance(pos, foe_hq) <= fort_depth;
            let keep = late || ent < fort_lvl || my_half || !deep;
            if !keep {
                foe_cnt[c] = 0;
                fort_now += 1;
            }
            keep
        });
        if fort_now > 0 {
            self.fort_seen = true;
        }
        if self.fort_seen && !late {
            ghosts.retain(|&p| hex_distance(p, my_hq) <= hex_distance(p, foe_hq) + HALF_MARGIN || hex_distance(p, foe_hq) > fort_depth);
        }
        if foe_units.is_empty() {
            // 敌方大本营看得见且空着：最近的步兵直接去抢
            if in_sight(foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_all[c] == 0) {
                if let Some(i) = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !decided[i] && hex_distance(w.units[i].pos, foe_hq) <= HQ_GRAB).min_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i)) {
                    decided[i] = true;
                    self.go(w, &g, &foe_all, i, foe_hq, None, &mut orders);
                }
            }
            self.march(w, me, &g, &foe_all, &ghosts, foe_hq, &decided, &mut orders);
            return orders;
        }
        // 敌格列表（按格去重）
        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|&a| key(a, me));
        let foe_adj = |a: Axial| a.neighbors().iter().filter(|&&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0)).count() as i32;

        let own_inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !decided[i]).collect();
        let own_art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !decided[i]).collect();


        // ---- 距离场（多源 BFS，网格内的 BFS 距离即六角距离）：到最近敌军 / 己方炮兵 / 己方步兵
        let edist = bfs(&g, foe_hexes.iter().copied());
        let adist = bfs(&g, own_art.iter().map(|&i| w.units[i].pos));
        let idist = bfs(&g, own_inf.iter().map(|&i| w.units[i].pos));
        let dist_of = |a: Axial| g.cell(a).map(|c| edist[c]).unwrap_or(i32::MAX);
        let art_dist = |a: Axial| g.cell(a).map(|c| adist[c]).unwrap_or(i32::MAX);
        let has_art = !own_art.is_empty();
        // 己方炮兵本回合够得着（已在射程内、能马上开火）的敌格：冲这些格子时炮兵会同时压制守军
        let gun_reach = |e: Axial| own_art.iter().any(|&i| {
            let d = hex_distance(w.units[i].pos, e);
            (2..=ARTILLERY.range).contains(&d)
        });
        // 看得见的敌方炮兵：步兵列阵时躲在它们射程外，炮兵先跟它们打炮战（反炮兵），炮战占上风再全线冲击
        let foe_guns_at: Vec<Axial> = foe_hexes.iter().copied().filter(|&e| foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Artillery)).collect();
        let foe_gun_count: usize = foe_guns_at.iter().map(|&e| foe_units[&g.cell(e).unwrap()].iter().filter(|&&k| w.units[k].kind == UnitKind::Artillery).count()).sum();
        let near_foe_gun = |a: Axial| foe_guns_at.iter().map(|&e| hex_distance(e, a)).min().unwrap_or(i32::MAX);
        let duel_won = foe_gun_count * COUNTER_BATTERY_RATIO <= own_art.len();
        // 需要先炮火准备的敌格（战壕高、炮够得着）：步兵先不冲
        let mut prep: std::collections::HashSet<Axial> = std::collections::HashSet::new();

        // ---- 何时全线冲击
        if !self.assault {
            let ready = own_inf.iter().filter(|&&i| dist_of(w.units[i].pos) <= STAGE_DIST + 1).count();
            let contact = own_inf.iter().filter(|&&i| dist_of(w.units[i].pos) <= 1).count();
            let guns_ready = own_art.iter().filter(|&&i| dist_of(w.units[i].pos) <= ARTILLERY.range).count();
            let art_ok = !has_art || guns_ready as f64 >= ART_READY * own_art.len() as f64;
            // 炮战没打赢（敌炮还多）时推迟总攻，最晚推到 ASSAULT_DEADLINE_GUNS
            let deadline = if duel_won { ASSAULT_DEADLINE } else { ASSAULT_DEADLINE_GUNS };
            if own_inf.is_empty()
                || (ready as f64 >= ASSAULT_READY * own_inf.len() as f64 && art_ok && duel_won)
                || (contact * 10 >= own_inf.len() && duel_won)
                || contact * 3 >= own_inf.len()
                || w.tick >= deadline
            {
                self.assault = true;
            }
        }

        // ---- 敌方大本营空着且看得见：派最近的连直接去抢
        if in_sight(foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_all[c] == 0) {
            if let Some(&i) = own_inf.iter().filter(|&&i| !decided[i] && hex_distance(w.units[i].pos, foe_hq) <= HQ_GRAB).min_by_key(|&&i| (hex_distance(w.units[i].pos, foe_hq), i)) {
                decided[i] = true;
                self.go(w, &g, &foe_all, i, foe_hq, None, &mut orders);
            }
        }

        // ================= A. 贴敌步兵：集中攻击 =================
        let atk_of = |i: usize| {
            let u = &w.units[i];
            let pen = stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            tpl(u.kind).attack * ratio(u) * pen
        };
        let contact: Vec<usize> = own_inf.iter().copied().filter(|&i| !decided[i] && dist_of(w.units[i].pos) == 1).collect();

        // 散开：清格推进后进攻者会挤进同一格（只剩一个方向、还吃堆叠惩罚）。
        // 每个贴敌堆叠格只留最强的一个连原地打，其余侧移到相邻空格，从新方向夹击同一目标。
        let mut taken = vec![false; n];
        let mut by_hex: HashMap<usize, Vec<usize>> = HashMap::new();
        for &i in &contact {
            by_hex.entry(g.cell(w.units[i].pos).unwrap()).or_default().push(i);
        }
        let mut stack_cells: Vec<usize> = by_hex.keys().copied().collect();
        stack_cells.sort_unstable_by_key(|&c| if me == Faction::Blue { c as i64 } else { -(c as i64) });
        {
            for c in stack_cells {
                let mut v = by_hex[&c].clone();
                if v.len() < 2 {
                    continue;
                }
                v.sort_by(|&a, &b| w.units[b].strength.total_cmp(&w.units[a].strength).then(a.cmp(&b)));
                let here = w.units[v[0]].pos;
                let targets: Vec<Axial> = here.neighbors().into_iter().filter(|&b| g.cell(b).is_some_and(|x| foe_cnt[x] > 0)).collect();
                for &i in &v[1..] {
                    let mut best: Option<(i32, Axial)> = None;
                    for nb in neighbors_for(here, me) {
                        let Some(nc) = g.cell(nb) else { continue };
                        if foe_all[nc] > 0 || own_cnt[nc] > 0 || taken[nc] {
                            continue;
                        }
                        let shared = nb.neighbors().iter().filter(|x| targets.contains(x)).count() as i32;
                        if shared == 0 {
                            continue;
                        }
                        let sc = shared * 10 - (foe_adj(nb) - shared).max(0) * 4;
                        if best.is_none_or(|b| sc > b.0) {
                            best = Some((sc, nb));
                        }
                    }
                    if let Some((_, nb)) = best {
                        taken[g.cell(nb).unwrap()] = true;
                        decided[i] = true;
                        let u = &w.units[i];
                        if u.path.first() != Some(&nb) || u.path.len() != 1 {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![nb]), ..Default::default() });
                        }
                        self.last_dest.remove(&u.id);
                    }
                }
            }
        }
        let mut by_target: HashMap<Axial, Vec<usize>> = HashMap::new();
        for &i in contact.iter().filter(|&&i| !decided[i]) {
            for b in w.units[i].pos.neighbors() {
                if g.cell(b).is_some_and(|c| foe_cnt[c] > 0) {
                    by_target.entry(b).or_default().push(i);
                }
            }
        }
        let mut melee_targets: Vec<_> = by_target.into_iter().collect();
        melee_targets.sort_by_key(|(a, _)| key(*a, me));
        let mut focus: HashMap<Axial, f64> = HashMap::new(); // 己方本回合围攻的敌格 → 预计伤害
        let mut scores = vec![None; melee_targets.len()];
        loop {
            let mut best = None;
            for (k, (t, attackers)) in melee_targets.iter_mut().enumerate() {
                let (score, dmg) = *scores[k].get_or_insert_with(|| {
                    attackers.retain(|&i| !decided[i]);
                    if attackers.is_empty() {
                        return (0.0, 0.0);
                    }
                    let atts = &*attackers;
                    let defs = &foe_units[&g.cell(*t).unwrap()];
                    let mut dirs: Vec<Axial> = atts.iter().map(|&i| w.units[i].pos).collect();
                    dirs.sort_by_key(|a| (a.q, a.r));
                    dirs.dedup();
                    let flank = 1.0 + 0.2 * (dirs.len() as f64 - 1.0);
                    let power: f64 = atts.iter().map(|&i| atk_of(i) * flank).sum();
                    let att_def: f64 = atts.iter().map(|&i| tpl(w.units[i].kind).defense * ratio(&w.units[i])).sum();
                    let lead = *defs.iter().max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength)).unwrap();
                    let eff_def = tpl(w.units[lead].kind).defense * ratio(&w.units[lead]);
                    let def_pen = stack_attack_efficiency(defs.len() as i32);
                    // 步炮协同：炮兵够得着的格子本回合会挨炮，守军被压制、反击减半
                    let covered = gun_reach(*t);
                    let pin = if covered { SUPPRESSED_RETURN_FIRE } else { 1.0 };
                    let def_fire: f64 = defs.iter().map(|&d| tpl(w.units[d].kind).attack * ratio(&w.units[d]) * def_pen * pin).sum();
                    let dmg = casualties(power, eff_def) * entrench_factor(w.units[lead].entrench);
                    let back = casualties(def_fire, att_def);
                    // 工事完好又有炮可以先轰：先不冲，等炮火把战壕打下来（能一口气打死的除外）
                    if covered && w.units[lead].entrench >= PREP_LEVEL && dmg < w.units[lead].strength {
                        return (0.0, 0.0);
                    }
                    let kill = if dmg >= w.units[lead].strength { 30.0 } else { 0.0 };
                    let art = if w.units[lead].kind == UnitKind::Artillery { 1.5 } else { 1.0 };
                    let score = dmg * art - 0.6 * back + kill;
                    (score, dmg)
                });
                if score > 0.0 && best.is_none_or(|(_, high, _)| score > high) {
                    best = Some((k, score, dmg));
                }
            }
            let Some((k, _, dmg)) = best else { break };
            let (t, atts) = &melee_targets[k];
            focus.insert(*t, dmg);
            for &i in atts {
                decided[i] = true;
                let u = &w.units[i];
                if u.path.first() != Some(t) || u.path.len() != 1 {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![*t]), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
                // 只有与这个连相邻的目标失去了一个候选进攻者。
                for b in u.pos.neighbors() {
                    if let Ok(j) = melee_targets.binary_search_by_key(&key(b, me), |(p, _)| key(*p, me)) {
                        scores[j] = None;
                    }
                }
            }
        }
        // 记下等炮火准备的敌格（贴着它、但上面因为工事完好没有冲的）
        for (t, atts) in &melee_targets {
            if !focus.contains_key(t) && !atts.is_empty() {
                let defs = &foe_units[&g.cell(*t).unwrap()];
                if defs.iter().any(|&d| w.units[d].entrench >= PREP_LEVEL) && gun_reach(*t) {
                    prep.insert(*t);
                }
            }
        }
        // 贴敌但交换比不利 / 等炮火准备：原地固守，等友军凑方向、等炮
        for &i in &contact {
            if !decided[i] {
                decided[i] = true;
                hold(&mut orders, &w.units[i]);
                self.last_dest.remove(&w.units[i].id);
            }
        }

        // ================= B. 未贴敌步兵 =================
        let mut free_inf: Vec<usize> = own_inf.iter().copied().filter(|&i| !decided[i]).collect();
        free_inf.sort_by_key(|&i| (dist_of(w.units[i].pos), i));

        let mut dirs_on = vec![0i32; n]; // 敌格 → 己方已占 / 将占的进攻方向数（合围进度）
        if !self.assault {
            // 列阵推进：冒头的等主力，到列阵距离就停
            let mut ds: Vec<i32> = free_inf.iter().map(|&i| dist_of(w.units[i].pos)).collect();
            ds.sort_unstable();
            let median = ds.get(ds.len() / 2).copied().unwrap_or(0);
            for &i in &free_inf {
                let u = &w.units[i];
                let d = dist_of(u.pos);
                let leashed = has_art && art_dist(u.pos) >= ART_LEASH;
                // 还没冲击、炮战也没打赢：不进敌方炮兵射程，在射程外一格等着（已经在射程里的往外退）
                let dg = near_foe_gun(u.pos);
                if !duel_won && d > 1 && dg <= ARTILLERY.range {
                    let back = neighbors_for(u.pos, me).into_iter().filter(|&b| g.cell(b).is_some_and(|c| foe_all[c] == 0) && near_foe_gun(b) > dg).max_by_key(|&b| (near_foe_gun(b), -own_cnt[g.cell(b).unwrap()]));
                    match back {
                        Some(b) if u.path.first() != Some(&b) => orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() }),
                        Some(_) => {}
                        None => hold(&mut orders, u),
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
                if !duel_won && dg == ARTILLERY.range + 1 {
                    hold(&mut orders, u);
                    self.last_dest.remove(&u.id);
                    continue;
                }
                if d <= STAGE_DIST || d + 2 < median || leashed {
                    // 列阵时也不扎堆：堆叠格里的连挪到旁边不更靠近敌人的空格
                    let c = g.cell(u.pos).unwrap();
                    let mut moved = false;
                    if own_cnt[c] > 1 {
                        let mates: Vec<usize> = own_inf.iter().copied().filter(|&k| w.units[k].pos == u.pos).collect();
                        if mates.first() != Some(&i) {
                            for nb in neighbors_for(u.pos, me) {
                                let Some(nc) = g.cell(nb) else { continue };
                                if foe_all[nc] == 0 && own_cnt[nc] == 0 && !taken[nc] && edist[nc] >= d.min(STAGE_DIST) {
                                    taken[nc] = true;
                                    moved = true;
                                    if u.path.first() != Some(&nb) || u.path.len() != 1 {
                                        orders.push(Order { unit: u.id.clone(), path: Some(vec![nb]), ..Default::default() });
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    if !moved {
                        hold(&mut orders, u);
                    }
                    self.last_dest.remove(&u.id);
                } else {
                    let goal = nearest_foe(&foe_hexes, u.pos, me);
                    self.go(w, &g, &foe_all, i, goal, Some(STAGE_DIST), &mut orders);
                }
            }
        } else {
            // 合围：抢攻击位。敌格价值随己方已占方向增加
            let mut slot_claim = vec![0i32; n];
            for &i in &contact {
                let p = w.units[i].pos;
                slot_claim[g.cell(p).unwrap()] += 1;
                for b in p.neighbors() {
                    if let Some(c) = g.cell(b).filter(|&c| foe_cnt[c] > 0) {
                        dirs_on[c] += 1;
                    }
                }
            }
            // 每个敌格的地形与兵力评分在本回合固定，分配时只更新进攻方向数。
            let mut foe_values = vec![(0.0, 0.0, 0.0, 0.0, 0.0); n];
            for &e in &foe_hexes {
                let c = g.cell(e).unwrap();
                let units = &foe_units[&c];
                let strength: f64 = units.iter().map(|&k| w.units[k].strength).sum();
                let art = units.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                let support = foe_adj(e);
                // 己方炮兵够得着的敌格优先（炮兵帮着打开缺口）；够不着的扣分，避免步兵脱离炮火掩护
                let cover = if !has_art { 0.0 } else if art_dist(e) <= ARTILLERY.range { 25.0 } else { -20.0 };
                // 护炮：摸到己方炮阵附近的敌军最优先
                let guard = if has_art && art_dist(e) <= GUARD_RADIUS { GUARD_BONUS } else { 0.0 };
                // 保卫己方大本营 / 拔掉敌方大本营守军
                let hq = if hex_distance(e, my_hq) <= HQ_ALERT { HQ_BONUS } else if e == foe_hq { HQ_BONUS * 0.75 } else { 0.0 };
                foe_values[c] = (9.0 * support as f64, 0.12 * strength, if art { 30.0 } else { 0.0 }, cover, guard + hq);
            }
            // 候选攻击位：与敌格相邻的空格
            let mut slots: Vec<Axial> = Vec::new();
            for &e in &foe_hexes {
                for b in e.neighbors() {
                    if g.cell(b).is_some_and(|c| foe_all[c] == 0) {
                        slots.push(b);
                    }
                }
            }
            slots.sort_by_key(|&a| key(a, me));
            slots.dedup();
            let slots: Vec<_> = slots.into_iter().map(|s| {
                let c = g.cell(s).unwrap();
                let enemies: Vec<_> = s.neighbors().into_iter()
                    .filter_map(|b| g.cell(b).filter(|&bc| foe_cnt[bc] > 0))
                    .collect();
                let danger = (enemies.len() as i32 - 1).max(0) as f64 * 12.0;
                let threat = (has_art && adist[c] <= GUARD_RADIUS + 1) || hex_distance(s, my_hq) <= HQ_ALERT + 1;
                let radius = if threat { SLOT_RADIUS + 8 } else { SLOT_RADIUS };
                (s, c, enemies, danger, radius)
            }).collect();

            for &i in &free_inf {
                let u = &w.units[i];
                let mut best: Option<(f64, Axial, usize, usize)> = None;
                for &(s, c, ref enemies, danger, radius) in &slots {
                    let d = hex_distance(u.pos, s);
                    if d > radius {
                        continue;
                    }
                    let mut tv = f64::MIN;
                    let mut tgt = c;
                    for &e in enemies {
                        let (support, strength, artillery, cover, guard) = foe_values[e];
                        let v = 40.0 + 18.0 * dirs_on[e] as f64 - support - strength + artillery + cover + guard;
                        if v > tv {
                            tv = v;
                            tgt = e;
                        }
                    }
                    let crowd = slot_claim[c] as f64 * 35.0;
                    let sc = tv - danger - crowd - 6.0 * d as f64;
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, s, c, tgt));
                    }
                }
                match best {
                    Some((_, s, c, tgt)) => {
                        if slot_claim[c] == 0 {
                            dirs_on[tgt] += 1;
                        }
                        slot_claim[c] += 1;
                        self.go(w, &g, &foe_all, i, s, None, &mut orders);
                    }
                    None => {
                        let goal = nearest_foe(&foe_hexes, u.pos, me);
                        self.go(w, &g, &foe_all, i, goal, Some(1), &mut orders);
                    }
                }
            }
        }

        // ================= C. 炮兵 =================
        let artillery_duel = foe_units.values().flatten().all(|&i| w.units[i].kind == UnitKind::Artillery);
        let duel_started = artillery_duel && own_art.iter().any(|&i| dist_of(w.units[i].pos) <= ARTILLERY.range);
        let mut gun_moves = vec![false; n];
        let mut remaining: HashMap<usize, f64> = HashMap::new(); // 敌连 → 本回合已分配炮火后的预计剩余兵力
        // 反炮兵集结：八成炮兵到了敌炮射程外一格（或更近），就一起推进
        if !self.gun_push && !foe_guns_at.is_empty() && !own_art.is_empty() {
            let staged = own_art.iter().filter(|&&i| near_foe_gun(w.units[i].pos) <= ARTILLERY.range + 2).count();
            if staged * 10 >= own_art.len() * 8 && knob(me, "NOPUSH", 0) == 0 {
                self.gun_push = true;
            }
        }
        if duel_won || self.assault {
            self.gun_push = false;
        }
        let gun_push_now = self.gun_push;
        let bat_on = knob(me, "BATTERY", 0) != 0;
        let gun_slot: HashMap<usize, Axial> = if bat_on {
            let inf_pos: Vec<Axial> = own_inf.iter().map(|&k| w.units[k].pos).collect();
            assign_slots(w, &own_art, &battery_slots(&g, me, &inf_pos, own_art.len(), knob(me, "BATBACK", BAT_BACK)))
        } else {
            HashMap::new()
        };
        for &i in &own_art {
            let u = &w.units[i];
            let d = dist_of(u.pos);
            // 敌步兵逼近（3 格内）：向己方步兵方向后撤
            let retreat_d = knob(me, "RETREAT", ART_RETREAT);
            let foe_inf_near = foe_hexes.iter().any(|&e| hex_distance(e, u.pos) <= retreat_d && foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Infantry));
            if foe_inf_near {
                let mut best: Option<(i32, Axial)> = None;
                for b in neighbors_for(u.pos, me) {
                    let Some(c) = g.cell(b) else { continue };
                    if foe_all[c] > 0 {
                        continue;
                    }
                    let sc = edist[c] * 10 - idist[c].min(50) * 4 - own_cnt[c] * 3;
                    if best.is_none_or(|x| sc > x.0) {
                        best = Some((sc, b));
                    }
                }
                if let Some((_, b)) = best {
                    if edist[g.cell(b).unwrap()] >= d {
                        if u.path.first() != Some(&b) {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                        }
                        continue;
                    }
                }
            }
            // 反炮兵：还没全线冲击、炮战也没打赢时，炮兵先在敌炮射程外一格集结，多数到位后一起推进、同时开火
            //（一门门挪进去会被对方已经架好、挖了壕的炮挨个打掉）
            let dg = near_foe_gun(u.pos);
            if !self.assault && !duel_won && dg != i32::MAX && !foe_inf_near {
                if !gun_push_now && dg <= ARTILLERY.range + 1 {
                    // 已经到集结线（或误入射程）：在射程内能打炮就打，否则原地等
                    if dg <= ARTILLERY.range {
                        let gun = *foe_guns_at.iter().min_by_key(|&&e| (hex_distance(e, u.pos), key(e, me))).unwrap();
                        if u.bombard_target != Some(gun) && hex_distance(gun, u.pos) >= 2 {
                            orders.push(Order { unit: u.id.clone(), bombard: Some(gun), ..Default::default() });
                        }
                    } else {
                        hold(&mut orders, u);
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
                if dg > ARTILLERY.range {
                    let gun = *foe_guns_at.iter().min_by_key(|&&e| (hex_distance(e, u.pos), key(e, me))).unwrap();
                    let stop = if gun_push_now { ARTILLERY.range - 1 } else { ARTILLERY.range + 1 };
                    self.go(w, &g, &foe_all, i, gun, Some(stop), &mut orders);
                    continue;
                }
                // 推进中且已在射程内：优先打敌炮
                let gun = *foe_guns_at.iter().min_by_key(|&&e| (hex_distance(e, u.pos), key(e, me))).unwrap();
                if hex_distance(gun, u.pos) >= 2 {
                    if u.bombard_target != Some(gun) {
                        orders.push(Order { unit: u.id.clone(), bombard: Some(gun), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
            }
            // 射程内：按预期伤害挑目标（逐个敌连核算剩余兵力，算到能打死就换目标）
            let my_atk = tpl(u.kind).attack * f64::max(0.30, u.strength / ARTILLERY.max_strength) * stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            let range = tpl(u.kind).range;
            let mut best: Option<(f64, Axial, f64)> = None;
            if d <= range {
                for &e in &foe_hexes {
                    let dd = hex_distance(u.pos, e);
                    if dd < 2 || dd > range {
                        continue;
                    }
                    let units = &foe_units[&g.cell(e).unwrap()];
                    let mut dmg = 0.0;
                    let mut art = false;
                    let mut kills = 0;
                    for &k in units {
                        let t = &w.units[k];
                        let rem = remaining.get(&k).copied().unwrap_or(t.strength);
                        if rem <= 0.0 {
                            continue;
                        }
                        let shot = casualties(my_atk, tpl(t.kind).defense * ratio(t)) * entrench_factor_art(t.entrench);
                        dmg += shot.min(rem);
                        if shot >= rem {
                            kills += 1;
                        }
                        art |= t.kind == UnitKind::Artillery;
                    }
                    if dmg <= 0.0 {
                        continue;
                    }
                    let mut sc = dmg * if art { knob(me, "ARTTGT", 20) as f64 / 10.0 } else { 1.0 } + kills as f64 * 6.0;
                    // 步炮协同：优先轰步兵正在冲的格子（压制守军），其次是步兵等着冲、工事还完好的格子（拆工事）
                    if focus.contains_key(&e) {
                        sc *= ASSAULT_FIRE_BONUS;
                    } else if prep.contains(&e) {
                        sc *= PREP_FIRE_BONUS;
                    } else {
                        let lvl = units.iter().map(|&k| w.units[k].entrench).max().unwrap_or(0);
                        let c2 = g.cell(e).unwrap();
                        if lvl >= PREP_LEVEL && idist[c2] <= STAGE_DIST + 1 {
                            sc *= 1.6;
                        }
                    }
                    // 打开缺口：冲击时集中轰击己方正在合围的敌格；列阵时轰击离己方战线最近、马上要进攻的敌军
                    let c = g.cell(e).unwrap();
                    if dirs_on[c] > 0 {
                        sc *= 1.0 + 0.3 * dirs_on[c].min(3) as f64;
                    } else if !self.assault && idist[c] <= STAGE_DIST + 1 {
                        sc *= 1.5;
                    }
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, e, my_atk));
                    }
                }
            }
            if let Some((_, e, atk)) = best {
                for &k in &foe_units[&g.cell(e).unwrap()] {
                    let t = &w.units[k];
                    let rem = remaining.entry(k).or_insert(t.strength);
                    *rem -= casualties(atk, tpl(t.kind).defense * ratio(t)) * entrench_factor_art(t.entrench);
                }
                if u.bombard_target != Some(e) {
                    orders.push(Order { unit: u.id.clone(), bombard: Some(e), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
                continue;
            }
            // 炮战已经开始时，让尚未进入射程的炮兵分散跟进，避免前排独自挨打。
            if duel_started && d > range {
                let step = neighbors_for(u.pos, me).into_iter().filter_map(|b| {
                    let c = g.cell(b)?;
                    (edist[c] < d).then_some((b, c))
                }).min_by_key(|&(b, c)| (
                    own_cnt[c] + i32::from(gun_moves[c]),
                    u.path.first() != Some(&b),
                ));
                if let Some((b, c)) = step {
                    gun_moves[c] = true;
                    if u.path.first() != Some(&b) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                    }
                    continue;
                }
            }
            // 己方步兵已打光且尚未接战：原地等敌炮进入射程。
            if own_inf.is_empty() {
                hold(&mut orders, u);
                continue;
            }
            // 抱团：没有目标时回到炮群阵位
            if let Some(&slot) = gun_slot.get(&i) {
                let foe_art: Vec<Axial> = foe_hexes.iter().copied().filter(|&e| foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Artillery)).collect();
                let near_foe_art = foe_art.iter().map(|&e| hex_distance(e, slot)).min().unwrap_or(i32::MAX);
                if u.pos == slot || (near_foe_art <= ARTILLERY.range && !duel_won && !self.assault) {
                    hold(&mut orders, u);
                } else {
                    self.go(w, &g, &foe_all, i, slot, None, &mut orders);
                }
                continue;
            }
            // 没有目标且离步兵偏远：向步兵靠拢（有目标时持续开火优先，实测停火去跟步兵得不偿失）
            let i_d = g.cell(u.pos).map(|c| idist[c]).unwrap_or(i32::MAX);
            if i_d > knob(me, "LEASH", INF_LEASH) && i_d != i32::MAX {
                let goal = own_inf.iter().map(|&k| w.units[k].pos).min_by_key(|&p| (hex_distance(u.pos, p), key(p, me))).unwrap();
                self.go(w, &g, &foe_all, i, goal, Some(2), &mut orders);
                continue;
            }
            // 以少打多时不开进敌炮射程（留给步兵去冲）
            let foe_art: Vec<Axial> = foe_hexes.iter().copied().filter(|&e| foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Artillery)).collect();
            let foe_guns: usize = foe_art.iter().map(|&e| foe_units[&g.cell(e).unwrap()].len()).sum();
            let near_foe_art = foe_art.iter().map(|&e| hex_distance(e, u.pos)).min().unwrap_or(i32::MAX);
            if own_art.len() < foe_guns && near_foe_art <= ARTILLERY.range + 2 {
                hold(&mut orders, u);
                continue;
            }
            // 射程外：向前推进到与敌保持 ART_STANDOFF
            let standoff = knob(me, "STANDOFF", ART_STANDOFF);
            if d > standoff {
                let goal = nearest_foe(&foe_hexes, u.pos, me);
                self.go(w, &g, &foe_all, i, goal, Some(standoff), &mut orders);
            } else {
                hold(&mut orders, u);
            }
        }
        orders
    }

    /// 一个敌人都看不见时的行军：有记忆就去最近见过敌军的地方，否则保持横向队形向敌方大本营推进；
    /// 冒头的连等主力、步兵不甩开炮兵；接近大本营所在列后直扑大本营。
    #[allow(clippy::too_many_arguments)]
    fn march(&mut self, w: &World, me: Faction, g: &Grid, foe_cnt: &[i32], ghosts: &[Axial], foe_hq: Axial, decided: &[bool], orders: &mut Vec<Order>) {
        let (hq_col, _) = axial_to_offset(foe_hq);
        let inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !decided[i]).collect();
        let art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !decided[i]).collect();
        // 见过对方的固守阵地：主力回到己方阵地（开局位置往前 DEF_SHIFT 列）挖壕待敌
        if self.fort_seen && w.tick < knob(me, "LATE", LATE_TICK) {
            for &i in inf.iter().chain(art.iter()) {
                let u = &w.units[i];
                let post = self.home_post.get(&u.id).copied().unwrap_or(u.pos);
                if u.pos == post {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, g, foe_cnt, i, post, None, orders);
                }
            }
            return;
        }
        let goal_of = |p: Axial| -> Axial {
            if let Some(&gh) = ghosts.iter().min_by_key(|&&gh| (hex_distance(p, gh), key(gh, me))) {
                return gh;
            }
            let (c, r) = axial_to_offset(p);
            if (c - hq_col).abs() <= 2 || hex_distance(p, foe_hq) <= HQ_GRAB { foe_hq } else { offset_to_axial(hq_col, r) }
        };
        // 推进进度：离目标的距离；冒头超过中位数 3 格的连原地等主力
        let mut ds: Vec<i32> = inf.iter().map(|&i| hex_distance(w.units[i].pos, goal_of(w.units[i].pos))).collect();
        ds.sort_unstable();
        let median = ds.get(ds.len() / 2).copied().unwrap_or(0);
        let art_pos: Vec<Axial> = art.iter().map(|&i| w.units[i].pos).collect();
        for &i in &inf {
            let u = &w.units[i];
            let goal = goal_of(u.pos);
            let d = hex_distance(u.pos, goal);
            let leashed = !art_pos.is_empty() && art_pos.iter().map(|&a| hex_distance(a, u.pos)).min().unwrap_or(0) >= ART_LEASH;
            let grabbing = goal == foe_hq && d <= HQ_GRAB;
            if !grabbing && (d + 3 < median || leashed) {
                hold(orders, u);
                self.last_dest.remove(&u.id);
            } else {
                self.go(w, g, foe_cnt, i, goal, None, orders);
            }
        }
        // 炮兵跟着步兵走，停在步兵后面
        let inf_pos: Vec<Axial> = inf.iter().map(|&i| w.units[i].pos).collect();
        if knob(me, "BATTERY", 0) != 0 && !inf_pos.is_empty() {
            let slots = assign_slots(w, &art, &battery_slots(g, me, &inf_pos, art.len(), knob(me, "BATBACK", BAT_BACK)));
            for &i in &art {
                let u = &w.units[i];
                match slots.get(&i) {
                    Some(&s) if s != u.pos => self.go(w, g, foe_cnt, i, s, None, orders),
                    _ => {
                        hold(orders, u);
                        self.last_dest.remove(&u.id);
                    }
                }
            }
            return;
        }
        for &i in &art {
            let u = &w.units[i];
            let goal = goal_of(u.pos);
            let near_inf = inf_pos.iter().map(|&p| hex_distance(p, u.pos)).min().unwrap_or(i32::MAX);
            let ahead = inf_pos.iter().any(|&p| hex_distance(p, goal) + 2 < hex_distance(u.pos, goal));
            if near_inf <= INF_LEASH && !ahead {
                hold(orders, u);
                self.last_dest.remove(&u.id);
            } else {
                self.go(w, g, foe_cnt, i, goal, Some(3), orders);
            }
        }
    }

    /// 让第 `i` 个连前往 `goal`；`stop_at` 给出时，在离 goal 还剩这么多格时停（走不到敌占格上）。
    /// 偷袭：开局抽一支突击队（步兵连数的 1/RAID_SHARE），沿地图边缘（敌军主力视野外）绕到敌方大本营侧后，
    /// 在大本营 RAID_STAGE 格外集结，到齐后一起冲：各占大本营的一个相邻格，全部到位后同时夹击
    /// （6 路夹击一个连每回合能打掉约 30 兵力，守军叠几个都扛不了多久），打空后开进去即胜。
    /// 大本营周围也被敌人占满时，挑外圈空位最多的那一格先打。
    #[allow(clippy::too_many_arguments)]
    fn raid(&mut self, w: &World, me: Faction, g: &Grid, foe_cnt: &[i32], foe_hq: Axial, decided: &mut [bool], orders: &mut Vec<Order>) {
        let inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry).collect();
        let (hq_col, hq_row) = axial_to_offset(foe_hq);
        let fwd = if hq_col > w.cols / 2 { 1 } else { -1 };
        // 什么时候派：对方缩在自己那边固守（主力不会来打我，抽得出人），或者会战已经占了上风，或者拖到很晚。
        // 双方都在野战时不派（实测少 8 个连，势均力敌的会战就会输掉）。
        let trigger = knob(me, "RAIDNOW", 1) != 0
            || self.fort_seen
            || (w.tick >= 60 && self.advantage(w, me) >= knob(me, "RAIDADV", RAID_ADV) as f64 / 100.0)
            // 会战打输了：主力反正保不住，派突击队搏一把（对方大本营多半没人守）
            || (w.tick >= 60 && self.advantage(w, me) <= knob(me, "RAIDLOSE", RAID_LOSE) as f64 / 100.0)
            || w.tick >= knob(me, "RAIDLATE", RAID_LATE);
        if !self.raid_formed && trigger {
            self.raid_formed = true;
            self.raid_since = -1;
            self.strike_since = -1;
            self.raid_dead = -1;
            if self.no_raid || knob(me, "NORAID", 0) != 0 {
                return;
            }
            // 北边还是南边：红蓝互为镜像（蓝走北、红走南，各自都是“左手边”）
            let lane = knob(me, "LANE", RAID_LANE);
            self.raid_lane = if fwd == 1 { lane } else { w.rows - 1 - lane };
            let lane_row = self.raid_lane;
            let mut want = (inf.len() / knob(me, "RAIDSHARE", RAID_SHARE as i32).max(1) as usize).clamp(RAID_MIN, RAID_MAX);
            if self.reraid {
                want = want.max(6);
            }
            if inf.len() >= want * 5 || self.reraid {
                let foes: Vec<Axial> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).map(|u| u.pos).collect();
                let busy = |p: Axial| foes.iter().any(|&f| hex_distance(f, p) <= 3);
                let mut cand: Vec<usize> = inf.iter().copied().filter(|&i| !self.garrison.contains(&w.units[i].id) && !self.sentries.contains_key(&w.units[i].id) && !busy(w.units[i].pos) && w.units[i].strength >= 60.0).collect();
                cand.sort_by_key(|&i| (hex_distance(w.units[i].pos, offset_to_axial(axial_to_offset(w.units[i].pos).0, lane_row)) * 3 - fwd * axial_to_offset(w.units[i].pos).0, i));
                self.raiders = cand.into_iter().take(want).map(|i| w.units[i].id.clone()).collect();
                let cols: Vec<i32> = self.raiders.iter().filter_map(|id| w.units.iter().find(|u| &u.id == id)).map(|u| axial_to_offset(u.pos).0).collect();
                let mean = if cols.is_empty() { w.cols / 2 } else { cols.iter().sum::<i32>() / cols.len() as i32 };
                self.raid_l0 = if fwd == 1 { mean.max(w.cols / 2) } else { mean.min(w.cols / 2) };
            }
        }
        self.raiders.retain(|id| inf.iter().any(|&i| &w.units[i].id == id));
        if self.raiders.is_empty() {
            // 突击队打光了：隔一阵子再组一支（残局里常常是对方大本营只剩几个守军）
            if self.raid_formed && !self.no_raid && knob(me, "NORAID", 0) == 0 {
                if self.raid_dead < 0 {
                    self.raid_dead = w.tick;
                } else if w.tick - self.raid_dead >= RERAID_GAP && {
                    // 上次看到对方大本营附近守着很多人，就别再去送
                    let dead = &self.foe_dead;
                    self.last_seen.iter().filter(|(id, (p, t))| !dead.contains(*id) && hex_distance(*p, foe_hq) <= 8 && w.tick - *t <= 400).count() <= RERAID_MAX_DEF
                } {
                    self.raid_formed = false;
                    self.raid_leg = 0;
                    self.raid_hunt = false;
                    self.raid_dead = -1;
                    self.reraid = true;
                }
            }
            return;
        }
        let lane_row = self.raid_lane;
        let side = if lane_row < w.rows / 2 { -1 } else { 1 };
        let stage = offset_to_axial((hq_col + fwd * 2).clamp(0, w.cols - 1), (hq_row + side * knob(me, "STAGE", RAID_STAGE)).clamp(0, w.rows - 1));
        let mut legs = vec![offset_to_axial(self.raid_l0, lane_row), offset_to_axial((hq_col + fwd * knob(me, "L1OFF", RAID_L1_OFF)).clamp(0, w.cols - 1), lane_row), stage];
        if knob(me, "RAIDL1", 1) == 0 {
            legs.remove(1);
        }
        let members: Vec<usize> = inf.iter().copied().filter(|&i| self.raiders.contains(&w.units[i].id)).collect();
        let free = |b: Axial| g.cell(b).is_some_and(|c| foe_cnt[c] == 0);
        if knob(me, "DEBUG", 0) != 0 && w.tick % 10 == 0 {
            eprintln!("t{} {:?} raid leg {} n {} pos {:?}", w.tick, me, self.raid_leg, members.len(), members.iter().map(|&i| axial_to_offset(w.units[i].pos)).collect::<Vec<_>>());
        }
        if (self.raid_leg as usize) < legs.len() {
            let goal = legs[self.raid_leg as usize];
            let near = members.iter().filter(|&&i| hex_distance(w.units[i].pos, goal) <= 3).count();
            let is_stage = self.raid_leg as usize == legs.len() - 1;
            if near > 0 && self.raid_since < 0 {
                self.raid_since = w.tick;
            }
            let need = if is_stage { (members.len() * 8).div_ceil(10) } else { 1 };
            let waited = self.raid_since >= 0 && w.tick - self.raid_since >= RAID_WAIT;
            if near >= need || (is_stage && waited) {
                self.raid_leg += 1;
                self.raid_since = -1;
            }
        }
        if (self.raid_leg as usize) < legs.len() {
            let goal = legs[self.raid_leg as usize];
            let lag = members.iter().map(|&i| hex_distance(w.units[i].pos, goal)).max().unwrap_or(0);
            // 赶路时绕开看得见的敌军（贴着敌人走会被拖进近战，迎面撞上对方的迂回部队两边都走不动）
            let field = sneak_field(g, foe_cnt, goal);
            for &i in &members {
                decided[i] = true;
                let u = &w.units[i];
                let d = hex_distance(u.pos, goal);
                if (d > 4 && d + 4 < lag) || d <= 1 {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                    continue;
                }
                let path = descend(g, &field, foe_cnt, u.pos, 8, me);
                self.last_dest.remove(&u.id);
                if path.is_empty() {
                    hold(orders, u);
                } else if u.path.first() != path.first() || u.path.len() < 3 {
                    orders.push(Order { unit: u.id.clone(), path: Some(path), ..Default::default() });
                }
            }
            return;
        }
        // ---- 冲击：目标格 = 大本营；大本营周围空位太少（被守军围住）时先打外圈空位最多的那一格
        let hq_free = foe_hq.neighbors().into_iter().filter(|&b| free(b)).count();
        if self.strike_since < 0 {
            self.strike_since = w.tick;
        }
        // 大本营被守军围了一圈（啃不动），或者冲了很久没拿下：改去抄敌军炮兵的后路
        let ringed = foe_cnt[g.cell(foe_hq).unwrap()] > 0 && hq_free < 3;
        if !self.raid_hunt && knob(me, "HUNT", 0) != 0 && (ringed || w.tick - self.strike_since > RAID_STRIKE_MAX) {
            self.raid_hunt = true;
        }
        if self.raid_hunt {
            self.hunt(w, me, g, foe_cnt, &members, decided, orders);
            return;
        }
        let hq_c = g.cell(foe_hq).unwrap();
        if foe_cnt[hq_c] == 0 {
            // 空着：直接开进去
            for &i in &members {
                decided[i] = true;
                self.go(w, g, foe_cnt, i, foe_hq, None, orders);
            }
            return;
        }
        // 目标格（按优先级）：大本营周围空位够多就直接打大本营；否则先打外圈——空位多、守军少的格子优先，
        // 一次可以同时打两三格，打下来一格只留一个连，其余的去打旁边的格子
        let mut targets: Vec<Axial> = Vec::new();
        if hq_free >= 3 {
            targets.push(foe_hq);
        }
        let mut ring: Vec<Axial> = foe_hq.neighbors().into_iter().filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0)).collect();
        ring.sort_by_key(|&b| (-(b.neighbors().into_iter().filter(|&x| free(x)).count() as i32), foe_cnt[g.cell(b).unwrap()], key(b, me)));
        targets.extend(ring);
        if hq_free < 3 && hq_free > 0 {
            targets.push(foe_hq);
        }
        let mut claimed: Vec<(usize, Axial, Axial)> = Vec::new(); // (raider, 攻击位, 目标)
        let mut used: Vec<Axial> = Vec::new();
        let mut left: Vec<usize> = Vec::new();
        for &i in &members {
            let p = w.units[i].pos;
            let t = if used.contains(&p) { None } else { targets.iter().copied().find(|t| hex_distance(*t, p) == 1) };
            match t {
                Some(t) => {
                    used.push(p);
                    claimed.push((i, p, t));
                }
                None => left.push(i),
            }
        }
        for &t in &targets {
            let mut slots: Vec<Axial> = neighbors_for(t, me).into_iter().filter(|&b| free(b) && !used.contains(&b)).collect();
            while !left.is_empty() && !slots.is_empty() {
                let mut best = (i32::MAX, 0, 0);
                for (a, &i) in left.iter().enumerate() {
                    for (b, &s) in slots.iter().enumerate() {
                        let d = hex_distance(w.units[i].pos, s);
                        if d < best.0 {
                            best = (d, a, b);
                        }
                    }
                }
                let i = left.remove(best.1);
                let s = slots.remove(best.2);
                used.push(s);
                claimed.push((i, s, t));
            }
        }
        if claimed.iter().any(|(i, s, _)| w.units[*i].pos == *s) && self.raid_since < 0 {
            self.raid_since = w.tick;
        }
        let waited = self.raid_since >= 0 && w.tick - self.raid_since >= RAID_SLOT_WAIT;
        for &t in &targets {
            let mine: Vec<&(usize, Axial, Axial)> = claimed.iter().filter(|c| c.2 == t).collect();
            if mine.is_empty() {
                continue;
            }
            let on = mine.iter().filter(|(i, s, _)| w.units[*i].pos == *s).count();
            let need = if t == foe_hq { mine.len().min(5) } else { mine.len().min(3) };
            let go_now = on >= need || (on >= 2 && waited);
            for &&(i, s, t) in &mine {
                decided[i] = true;
                let u = &w.units[i];
                self.last_dest.remove(&u.id);
                if u.pos == s {
                    if go_now {
                        if u.path.first() != Some(&t) || u.path.len() != 1 {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                        }
                    } else {
                        hold(orders, u);
                    }
                } else {
                    self.go(w, g, foe_cnt, i, s, None, orders);
                }
            }
        }
        // 没分到攻击位的：跟在后面
        for &i in &left {
            decided[i] = true;
            self.go(w, g, foe_cnt, i, foe_hq, Some(2), orders);
        }
    }

    /// 抄炮兵：突击队转去打敌军炮兵（防御 10、反击弱，三路夹击两三回合就打掉一门）。
    /// 贴着炮的连直接打（挑己方贴得最多的那门）；其余绕开敌步兵摸向最近的炮。不知道炮在哪就交还主力。
    #[allow(clippy::too_many_arguments)]
    fn hunt(&mut self, w: &World, _me: Faction, g: &Grid, foe_cnt: &[i32], members: &[usize], decided: &mut [bool], orders: &mut Vec<Order>) {
        let mut guns: Vec<Axial> = self.gun_mem.values().map(|&(p, _)| p).collect();
        guns.sort_by_key(|&a| key(a, _me));
        guns.dedup();
        if guns.is_empty() {
            return;
        }
        let is_gun = |a: Axial| guns.contains(&a) && g.cell(a).is_some_and(|c| foe_cnt[c] > 0);
        // 每门炮旁边已有几个突击队员
        let mut adj: HashMap<Axial, usize> = HashMap::new();
        for &i in members {
            for b in w.units[i].pos.neighbors() {
                if is_gun(b) {
                    *adj.entry(b).or_default() += 1;
                }
            }
        }
        let n = (g.cols * g.rows) as usize;
        let field = sneak_multi(g, foe_cnt, &guns, n);
        for &i in members {
            decided[i] = true;
            let u = &w.units[i];
            self.last_dest.remove(&u.id);
            let tgt = u.pos.neighbors().into_iter().filter(|&b| is_gun(b)).max_by_key(|&b| (adj[&b], key(b, _me)));
            if let Some(t) = tgt {
                if u.path.first() != Some(&t) || u.path.len() != 1 {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                }
                continue;
            }
            let path = descend(g, &field, foe_cnt, u.pos, 6, _me);
            // 走到头的那一步若贴着炮，就顺势冲上去
            if path.is_empty() {
                hold(orders, u);
            } else if u.path.first() != path.first() || u.path.len() < 3 {
                orders.push(Order { unit: u.id.clone(), path: Some(path), ..Default::default() });
            }
        }
    }

    /// 兵力优势：己方存活连数 / 敌方估计存活连数（开局总数减去确认歼灭的）。
    fn advantage(&self, w: &World, me: Faction) -> f64 {
        let mine = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).count() as f64;
        let foe = (w.per_side_count().max(1) as usize).saturating_sub(self.foe_dead.len()).max(1) as f64;
        mine / foe
    }

    /// 偷袭小队成员（诊断用）。
    pub fn raiders(&self) -> &[String] {
        &self.raiders
    }

    fn go(&mut self, w: &World, g: &Grid, foe_cnt: &[i32], i: usize, goal: Axial, stop_at: Option<i32>, orders: &mut Vec<Order>) {
        let u = &w.units[i];
        if u.pos == goal {
            hold(orders, u);
            return;
        }
        // 目的地没变、路线还在走，每 4 回合才重新寻路一次
        if let Some(&(d, t)) = self.last_dest.get(&u.id) {
            let blocked = u.path.iter().take(2).any(|&a| g.cell(a).is_some_and(|c| foe_cnt[c] > 0));
            if d == goal && !u.path.is_empty() && !blocked && w.tick - t < 4 {
                return;
            }
        }
        let (mut path, reached_goal) = self.astar.find(g, foe_cnt, u.pos, goal);
        if let Some(k) = stop_at {
            if reached_goal {
                path.truncate(path.len().saturating_sub(k as usize));
            } else if let Some(p) = path.iter().position(|&a| hex_distance(a, goal) <= k) {
                path.truncate(p + 1);
            }
        }
        // 不要走进敌占格（只有攻击时才这么做）
        if let Some(p) = path.iter().position(|&a| g.cell(a).is_some_and(|c| foe_cnt[c] > 0)) {
            path.truncate(p);
        }
        self.last_dest.insert(u.id.clone(), (goal, w.tick));
        if path.is_empty() {
            hold(orders, u);
        } else if u.path != path {
            orders.push(Order { unit: u.id.clone(), path: Some(path), ..Default::default() });
        }
    }
}

fn bfs(g: &Grid, sources: impl Iterator<Item = Axial>) -> Vec<i32> {
    let mut dist = vec![i32::MAX; (g.cols * g.rows) as usize];
    let mut queue = std::collections::VecDeque::new();
    for a in sources {
        if let Some(c) = g.cell(a) {
            if dist[c] != 0 {
                dist[c] = 0;
                queue.push_back(a);
            }
        }
    }
    while let Some(a) = queue.pop_front() {
        let d = dist[g.cell(a).unwrap()];
        for b in a.neighbors() {
            if let Some(c) = g.cell(b) {
                if dist[c] == i32::MAX {
                    dist[c] = d + 1;
                    queue.push_back(b);
                }
            }
        }
    }
    dist
}

/// 偷袭小队赶路用的代价场（从目标倒推的 Dijkstra）：贴着敌格的格子代价很高，隔一格的也加价，敌占格不可走。
fn sneak_field(g: &Grid, foe_cnt: &[i32], goal: Axial) -> Vec<i32> {
    let n = (g.cols * g.rows) as usize;
    let near = bfs(g, (0..n).filter(|&c| foe_cnt[c] > 0).map(|c| offset_to_axial(c as i32 % g.cols, c as i32 / g.cols)));
    let cost = |c: usize| 10 + match near[c] { 1 => 80, 2 => 25, 3 => 6, _ => 0 };
    let mut dist = vec![i32::MAX; n];
    let Some(gc) = g.cell(goal) else { return dist };
    let mut heap = BinaryHeap::new();
    dist[gc] = 0;
    heap.push(Reverse((0, gc)));
    while let Some(Reverse((d, c))) = heap.pop() {
        if d > dist[c] {
            continue;
        }
        let a = offset_to_axial(c as i32 % g.cols, c as i32 / g.cols);
        for b in a.neighbors() {
            let Some(bc) = g.cell(b) else { continue };
            if foe_cnt[bc] > 0 {
                continue;
            }
            let nd = d + cost(c);
            if nd < dist[bc] {
                dist[bc] = nd;
                heap.push(Reverse((nd, bc)));
            }
        }
    }
    dist
}

/// 多目标版的 `sneak_field`（目标格本身可以是敌占格）。
fn sneak_multi(g: &Grid, foe_cnt: &[i32], goals: &[Axial], n: usize) -> Vec<i32> {
    let near = bfs(g, (0..n).filter(|&c| foe_cnt[c] > 0).map(|c| offset_to_axial(c as i32 % g.cols, c as i32 / g.cols)));
    let cost = |c: usize| 10 + match near[c] { 1 => 30, 2 => 12, _ => 0 };
    let mut dist = vec![i32::MAX; n];
    let mut heap = BinaryHeap::new();
    for &a in goals {
        if let Some(c) = g.cell(a) {
            dist[c] = 0;
            heap.push(Reverse((0, c)));
        }
    }
    while let Some(Reverse((d, c))) = heap.pop() {
        if d > dist[c] {
            continue;
        }
        let a = offset_to_axial(c as i32 % g.cols, c as i32 / g.cols);
        for b in a.neighbors() {
            let Some(bc) = g.cell(b) else { continue };
            if foe_cnt[bc] > 0 {
                continue;
            }
            let nd = d + if dist[c] == 0 { 10 } else { cost(c) };
            if nd < dist[bc] {
                dist[bc] = nd;
                heap.push(Reverse((nd, bc)));
            }
        }
    }
    dist
}

/// 沿代价场往下走，最多 `steps` 步。
fn descend(g: &Grid, field: &[i32], foe_cnt: &[i32], from: Axial, steps: usize, me: Faction) -> Vec<Axial> {
    let mut path = Vec::new();
    let mut cur = from;
    for _ in 0..steps {
        let here = g.cell(cur).map(|c| field[c]).unwrap_or(i32::MAX);
        let next = cur.neighbors().into_iter().filter_map(|b| g.cell(b).filter(|&c| foe_cnt[c] == 0 && field[c] < here).map(|c| (field[c], b))).min_by_key(|x| (x.0, key(x.1, me)));
        match next {
            Some((_, b)) => {
                path.push(b);
                cur = b;
            }
            None => break,
        }
    }
    path
}

/// 炮兵阵位：主力步兵（中位数行、中位数列往后 `back` 列）为中心，由内向外一圈圈排开（一格一门）。
/// 炮兵抱团：同样 20 门炮，挤在一小块里时能同时打到对方最近的几门炮，而对方排成长线的炮只有一小段够得着我。
fn battery_slots(g: &Grid, me: Faction, inf: &[Axial], n_guns: usize, back: i32) -> Vec<Axial> {
    if inf.is_empty() || n_guns == 0 {
        return Vec::new();
    }
    let fwd = if me == Faction::Blue { 1 } else { -1 };
    let mut cols: Vec<i32> = inf.iter().map(|&a| axial_to_offset(a).0).collect();
    let mut rows: Vec<i32> = inf.iter().map(|&a| axial_to_offset(a).1).collect();
    cols.sort_unstable();
    rows.sort_unstable();
    let (mc, mr) = (cols[cols.len() / 2], rows[rows.len() / 2]);
    let center = offset_to_axial((mc - fwd * back).clamp(0, g.cols - 1), mr.clamp(0, g.rows - 1));
    let mut out = Vec::new();
    let mut ring = 0;
    while out.len() < n_guns && ring < 12 {
        let mut cells: Vec<Axial> = Vec::new();
        for c in 0..g.cols {
            for r in 0..g.rows {
                let a = offset_to_axial(c, r);
                if hex_distance(a, center) == ring {
                    cells.push(a);
                }
            }
        }
        // 同一圈里先放靠后（离敌远）的格子
        cells.sort_by_key(|&a| (fwd * axial_to_offset(a).0, key(a, me)));
        out.extend(cells);
        ring += 1;
    }
    out.truncate(n_guns);
    out
}

/// 每个阵位分给离它最近、还没分到阵位的炮（里圈先分）。
fn assign_slots(w: &World, guns: &[usize], slots: &[Axial]) -> HashMap<usize, Axial> {
    let mut out = HashMap::new();
    let mut left: Vec<usize> = guns.to_vec();
    for &s in slots {
        let Some(k) = (0..left.len()).min_by_key(|&k| (hex_distance(w.units[left[k]].pos, s), left[k])) else { break };
        out.insert(left.remove(k), s);
    }
    out
}

/// 平手时的排序键：红方用旋转 180° 后的坐标，红蓝两边的决策互为镜像。
fn key(a: Axial, me: Faction) -> (i32, i32) {
    if me == Faction::Blue { (a.q, a.r) } else { (-a.q, -a.r) }
}

/// 调参开关：比赛版关掉，knob() 一律返回默认值。
const TUNING: bool = false;

/// 调参用：环境变量 CLB_xxx / CLR_xxx（分蓝红）或 CL_xxx 覆盖默认值（进程启动后读一次；比赛时不设，全用默认值）。
fn knob(me: Faction, name: &str, default: i32) -> i32 {
    static KNOBS: std::sync::OnceLock<HashMap<String, i32>> = std::sync::OnceLock::new();
    if !TUNING {
        return default;
    }
    let m = KNOBS.get_or_init(|| std::env::vars().filter(|(k, _)| k.starts_with("CL")).filter_map(|(k, v)| v.parse().ok().map(|x| (k, x))).collect());
    if m.is_empty() {
        return default;
    }
    let side = if me == Faction::Blue { "CLB_" } else { "CLR_" };
    m.get(&format!("{side}{name}")).or_else(|| m.get(&format!("CL_{name}"))).copied().unwrap_or(default)
}

fn hold(orders: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
    }
}

fn nearest_foe(foe_hexes: &[Axial], from: Axial, me: Faction) -> Axial {
    *foe_hexes.iter().min_by_key(|&&e| (hex_distance(from, e), key(e, me))).unwrap()
}

/// 带“危险代价”的 A*：贴着敌格走代价高，己方拥挤处略高，敌占格不可通行（终点除外）。
#[derive(Default)]
struct AStar {
    cols: i32,
    positions: Vec<Axial>,
    neighbors: Vec<[Option<usize>; 6]>,
    step_cost: Vec<i32>,
    expansion_limit: usize,
    flip: bool,
    g: Vec<i32>,
    from: Vec<i32>,
    stamp: Vec<u32>,
    epoch: u32,
}

impl AStar {
    fn begin_turn(&mut self, grid: &Grid, own_cnt: &[i32], foe_cnt: &[i32], expansion_limit: usize, flip: bool) {
        self.expansion_limit = expansion_limit;
        self.flip = flip;
        let n = own_cnt.len();
        if self.positions.len() != n || self.cols != grid.cols {
            self.cols = grid.cols;
            self.positions = (0..n as i32)
                .map(|c| offset_to_axial(c % grid.cols, c / grid.cols))
                .collect();
            self.neighbors = self.positions.iter()
                .map(|a| a.neighbors().map(|b| grid.cell(b)))
                .collect();
            self.step_cost.resize(n, 0);
            self.g.resize(n, 0);
            self.from.resize(n, -1);
            self.stamp.resize(n, 0);
        }
        // 同一回合的所有寻路共用占位代价；每个敌格为相邻格增加危险代价。
        for (cost, &count) in self.step_cost.iter_mut().zip(own_cnt) {
            *cost = 10 + count * 2;
        }
        for (c, _) in foe_cnt.iter().enumerate().filter(|&(_, &count)| count > 0) {
            for &b in self.neighbors[c].iter().flatten() {
                self.step_cost[b] += 4;
            }
        }
    }

    fn find(&mut self, grid: &Grid, foe_cnt: &[i32], start: Axial, goal: Axial) -> (Vec<Axial>, bool) {
        self.epoch += 1;
        let (Some(sc), Some(gc)) = (grid.cell(start), grid.cell(goal)) else { return (Vec::new(), false) };
        let mut open = BinaryHeap::new();
        self.stamp[sc] = self.epoch;
        self.g[sc] = 0;
        self.from[sc] = -1;
        let start_dist = hex_distance(start, goal);
        let n = self.positions.len();
        let tie = |c: usize| if self.flip { n - 1 - c } else { c };
        open.push(Reverse((start_dist * 10, 0i32, tie(sc), sc)));
        let mut expanded = 0;
        let mut frontier = (start_dist, 0, sc);
        let mut end = None;
        while let Some(Reverse((estimate, gcost, _, c))) = open.pop() {
            if c == gc {
                end = Some(gc);
                break;
            }
            if gcost > self.g[c] {
                continue;
            }
            expanded += 1;
            // 预算用尽时先走到已找到的、最接近目标的格，下回合继续规划。
            frontier = frontier.min(((estimate - gcost) / 10, gcost, c));
            if expanded > self.expansion_limit {
                if self.expansion_limit < MAX_PATH_EXPANSIONS {
                    end = Some(frontier.2);
                }
                break;
            }
            for &bc in self.neighbors[c].iter().flatten() {
                if foe_cnt[bc] > 0 && bc != gc {
                    continue;
                }
                let ng = gcost + self.step_cost[bc];
                if self.stamp[bc] != self.epoch || ng < self.g[bc] {
                    self.stamp[bc] = self.epoch;
                    self.g[bc] = ng;
                    self.from[bc] = c as i32;
                    open.push(Reverse((ng + hex_distance(self.positions[bc], goal) * 10, ng, tie(bc), bc)));
                }
            }
        }
        let Some(end) = end else { return (Vec::new(), false) };
        let mut path = Vec::new();
        let mut c = end as i32;
        while c >= 0 && c as usize != sc {
            path.push(self.positions[c as usize]);
            c = self.from[c as usize];
        }
        path.reverse();
        (path, end == gc)
    }
}
