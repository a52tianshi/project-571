//! 新 AI「合围歼灭」（id: `encircle`）：独立实现，只读局面、输出命令，不依赖也不改动内置五个流派的代码。
//!
//! 依据的规则事实（见 engine.rs 结算部分）：
//! - 近战伤害非线性：攻击力超过防御的部分按 0.38 计伤，低于防御只按 0.14；每多一个进攻方向再 +20%。
//!   一个连单打一个连每回合约 1 点，多方向围攻一格能到几十点。
//! - 守军的反击由全部进攻者平摊；人越多、方向越多，进攻越便宜。
//!
//! 因此本 AI 的打法：
//! 1. 同步接敌：远距离时按整条战线推进，冒头的连原地等主力；在敌步兵火力外列阵，多数就位后全线冲击。
//! 2. 凑方向围攻：每个连去抢“攻击位”（与敌格相邻的空格）；某敌格周围己方占的方向越多，它的攻击位越值钱，
//!    自然形成包围圈；优先孤立、缺少友邻支援的敌格。
//! 3. 集中打击：贴敌的连先算交换比，把相邻部队集中到少数能打死的目标上；交换比不利就固守。
//! 4. 炮兵：按预期伤害逐门分配火力，优先敌炮兵与己方正在围攻的格子，算到能打死就换目标；敌军逼近就后撤。
//! 5. 步炮协同：
//!    - 不脱节：步兵不走出己方炮兵的掩护范围（离最近己方炮兵超过 ART_LEASH 就停下等炮）；炮兵离步兵太远就跟上；
//!    - 炮兵到位才冲击：全线冲击要等多数炮兵已能打到敌军；
//!    - 打开缺口：列阵时炮火集中在己方步兵即将进攻的敌格（离己方战线最近的敌军），冲击时集中在己方正在合围的敌格；
//!      步兵也优先进攻己方炮兵够得着的敌格；
//!    - 护炮：敌军摸到己方炮阵 5 格内，附近步兵优先回援；敌步兵 3 格内炮兵向己方步兵方向后撤；
//!    - 敌方只剩炮兵且炮战已开始时，有目标的炮兵继续开火，射程外的炮兵分散跟进；
//!      己方步兵打光且敌炮尚未进入射程时，炮兵原地等待。
//! 6. 不扎堆：清格推进后进攻者会挤进同一格（只剩一个方向、还吃堆叠惩罚），贴敌堆叠格只留最强的一个连原地打，
//!    其余侧移到相邻空格从新方向夹击；列阵等待时也散开。这一条是实测中提升最大的一条（对弱点突破 2/20 → 16/20）。

use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub const ID: &str = "encircle";
pub const NAME: &str = "合围歼灭";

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
const INF_LEASH: i32 = 4;
/// 敌军进入己方炮阵这么近，步兵优先回援拦截。
const GUARD_RADIUS: i32 = 5;
const GUARD_BONUS: f64 = 90.0;
/// 多少比例的炮兵能打到敌军，才算炮兵到位。
const ART_READY: f64 = 0.5;
/// 记住看见过的敌军多少回合。
const MEMORY_TICKS: i32 = 40;
/// 敌军进入己方大本营这么近，全军优先回援。
const HQ_ALERT: i32 = 8;
const HQ_BONUS: f64 = 160.0;
/// 敌方大本营空着且在这么近时，派最近的连去抢。
const HQ_GRAB: i32 = 18;
/// 偷袭小队：开局抽步兵连数的 1/30（2～5 个连），沿地图边缘绕过敌军视野，直扑敌方大本营。
const RAID_SHARE: usize = 30;
const RAID_MIN: usize = 2;
const RAID_MAX: usize = 5;
/// 绕行航道离地图边缘几格。
const RAID_LANE: i32 = 2;
/// 沿航道走到离敌方大本营这么多列处，再折向大本营。
const RAID_FLANK: i32 = 12;
/// 敌方可见炮兵数 × 这个倍数 ≤ 己方炮兵数，才算炮战占上风、可以全线冲击。
const COUNTER_BATTERY_RATIO: usize = 2;
/// 炮战没打赢时，总攻最晚推迟到这一回合。
const ASSAULT_DEADLINE_GUNS: i32 = 420;
/// 步炮协同：敌格工事数值达到这么多（0～240）、且己方炮兵够得着时，步兵先不冲，等炮火把工事轰下来。
const PREP_LEVEL: i32 = 120;
/// 炮兵对“步兵正在冲 / 等着冲”的敌格的火力加成（压制守军、拆工事）。
const ASSAULT_FIRE_BONUS: f64 = 2.0;
const PREP_FIRE_BONUS: f64 = 2.5;
/// 单局上限 7 天（2688 回合），打满算平局：最后这么多回合内、兵力明显占优就转入收尾。
const ENDGAME_TICKS: i32 = 480;
/// 收尾门槛：己方战斗兵力 ≥ 看得见的敌方战斗兵力 × 这个倍数。
const ENDGAME_RATIO: f64 = 1.5;
/// 收尾时派几个连去抢敌方大本营。
const ENDGAME_GRAB: usize = 3;
/// 大规模会战每回合分给各连的 A* 扩展预算。
const LARGE_BATTLE_PATH_BUDGET: usize = 160_000;
const MAX_PATH_EXPANSIONS: usize = 20_000;

/// 能当步兵打的兵种：步兵和骑兵（骑兵属性同步兵，只是每回合能多走）。
fn is_foot(kind: UnitKind) -> bool {
    matches!(kind, UnitKind::Infantry | UnitKind::Cavalry)
}

/// 组织度低于上限 30% 的连发不起近战（引擎直接不接），只能先退下来休整。
fn can_melee(u: &Unit) -> bool {
    u.morale >= ORG_ATTACK_MIN_FRAC * org_max(u.kind)
}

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
pub struct Encircle {
    assault: bool,
    /// 大本营守军（连 ID）：全部叠在大本营格上据壕固守，只守不攻。
    garrison: Vec<String>,
    /// 迷雾下的记忆：最近见过的敌军位置与回合（视野里确认不在了就忘掉）。
    memory: HashMap<String, (Axial, i32)>,
    /// 每个连上次下达的目的地与回合，避免每回合重复寻路。
    last_dest: HashMap<String, (Axial, i32)>,
    astar: AStar,
    /// 偷袭小队（连 ID）与是否已经编组；`raid_leg` 是当前要去的航点序号。
    raiders: Vec<String>,
    raid_formed: bool,
    raid_leg: u8,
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

impl Encircle {
    pub fn new() -> Encircle {
        Encircle::default()
    }

    /// 不派偷袭小队的版本（其余战术不变）。
    pub fn without_raid() -> Encircle {
        Encircle { no_raid: true, ..Encircle::default() }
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
        // 己方运输队、溃退的连由引擎接管：不下命令，也不算进兵力 / 编组 / 堆叠；
        // 敌方运输队、溃退的连不是威胁（不进攻、不占位、不当目标），但照样挡路。
        let mut own_cnt = vec![0i32; n];
        let mut foe_cnt = vec![0i32; n];
        let mut block_cnt = vec![0i32; n];
        let mut foe_units: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, u) in w.units.iter().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            let Some(c) = g.cell(u.pos) else { continue };
            if u.faction == me {
                if is_combat(u.kind) && !w.is_routing(&u.id) {
                    own_cnt[c] += 1;
                }
            } else {
                block_cnt[c] += 1;
                if is_combat(u.kind) && !w.is_routing(&u.id) {
                    foe_cnt[c] += 1;
                    foe_units.entry(c).or_default().push(i);
                }
            }
        }
        // ---- 残局：快到 7 天上限、兵力明显占优时不再列阵，转入收尾（抢大本营 / 搜残敌）
        let my_mass: f64 = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0 && is_combat(u.kind) && !w.is_routing(&u.id)).map(|u| u.strength).sum();
        let foe_mass: f64 = foe_units.values().flatten().map(|&k| w.units[k].strength).sum();
        let finish = MATCH_MAX_TICKS - w.tick <= ENDGAME_TICKS && my_mass >= ENDGAME_RATIO * foe_mass;
        // ---- 寻路预算（本回合所有寻路共用）
        let own_total = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0 && is_combat(u.kind) && !w.is_routing(&u.id)).count();
        let path_limit = if w.per_side_count() > 250 {
            (LARGE_BATTLE_PATH_BUDGET / own_total.max(1)).min(MAX_PATH_EXPANSIONS)
        } else {
            MAX_PATH_EXPANSIONS
        };
        self.astar.begin_turn(&w.terrain, &g, &own_cnt, &block_cnt, path_limit);

        // ---- 大本营与视野
        let my_hq = headquarters(w.cols, w.rows, me);
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let seen = w.seen_by(me);
        let in_sight = |a: Axial| g.cell(a).is_some_and(|c| seen[c]);
        // 记忆：记下看见的；视野里确认不在了、或太久没见的忘掉
        for u in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            self.memory.insert(u.id.clone(), (u.pos, w.tick));
        }
        let visible_ids: std::collections::HashSet<&str> = w.units.iter().filter(|u| u.faction != me).map(|u| u.id.as_str()).collect();
        self.memory.retain(|id, (pos, t)| visible_ids.contains(id.as_str()) || (!in_sight(*pos) && w.tick - *t <= MEMORY_TICKS));
        let mut ghosts: Vec<Axial> = self.memory.iter().filter(|(id, _)| !visible_ids.contains(id.as_str())).map(|(_, (p, _))| *p).collect();
        ghosts.sort_by_key(|a| (a.q, a.r));
        ghosts.dedup();

        let mut orders: Vec<Order> = Vec::new();
        let mut decided = vec![false; w.units.len()];

        // ---- 大本营守军：步兵连数的 1/25（至少 2、至多 6，比对方可能派来的偷袭小队多一个），全部叠在大本营格上；只守不攻
        {
            let all_inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !w.is_routing(&w.units[i].id)).collect();
            self.garrison.retain(|id| all_inf.iter().any(|&i| &w.units[i].id == id));
            let want = (all_inf.len() / 25).clamp(2, 6).min(all_inf.len());
            while self.garrison.len() < want {
                let pick = all_inf.iter().copied().filter(|&i| !self.garrison.contains(&w.units[i].id) && !self.raiders.contains(&w.units[i].id)).min_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), i));
                match pick {
                    Some(i) => self.garrison.push(w.units[i].id.clone()),
                    None => break,
                }
            }
            // 守军全部叠在大本营格上据壕固守：敌人得把整摞打光才能开进来
            for id in self.garrison.clone().iter() {
                let Some(i) = (0..w.units.len()).find(|&i| &w.units[i].id == id) else { continue };
                decided[i] = true;
                let post = my_hq;
                let u = &w.units[i];
                if u.pos == post {
                    hold(&mut orders, u);
                } else if g.cell(post).is_some_and(|c| block_cnt[c] == 0) {
                    self.go(w, &g, &block_cnt, i, post, None, &mut orders);
                } else {
                    hold(&mut orders, u);
                }
            }
        }

        self.raid(w, me, &g, &block_cnt, foe_hq, &mut decided, &mut orders);

        // ---- 偷家警报：看见敌军摸到大本营附近，就近抽步兵回援（每个来犯的敌连派 2 个，外加 1 个）
        {
            let threats: Vec<Axial> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && is_combat(u.kind) && !w.is_routing(&u.id) && hex_distance(u.pos, my_hq) <= HQ_ALERT).map(|u| u.pos).collect();
            if !threats.is_empty() {
                let mut cand: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && is_foot(w.units[i].kind) && !decided[i] && !w.is_routing(&w.units[i].id)).collect();
                cand.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), i));
                for &i in cand.iter().take(threats.len() * 2 + 1) {
                    let u = &w.units[i];
                    let t = *threats.iter().min_by_key(|&&t| (hex_distance(u.pos, t), t.q, t.r)).unwrap();
                    // 已经贴上了就交给下面的近战逻辑去打
                    if hex_distance(u.pos, t) <= 1 {
                        continue;
                    }
                    decided[i] = true;
                    self.go(w, &g, &block_cnt, i, t, Some(1), &mut orders);
                }
            }
        }

        if foe_units.is_empty() {
            let ghosts: &[Axial] = if finish { &[] } else { &ghosts };
            self.march(w, me, &g, &block_cnt, ghosts, foe_hq, &decided, &mut orders);
            return orders;
        }
        // 敌格列表（按格去重）
        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|a| (a.q, a.r));
        let foe_adj = |a: Axial| a.neighbors().iter().filter(|&&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0)).count() as i32;

        // 组织度低于上限 30% 的连发不起近战（引擎不接命令）：不进进攻编组，先退下来休整
        let resting: Vec<usize> = (0..w.units.len())
            .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && is_foot(w.units[i].kind) && !decided[i] && !w.is_routing(&w.units[i].id) && !can_melee(&w.units[i]))
            .collect();
        let own_inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && is_foot(w.units[i].kind) && !decided[i] && !w.is_routing(&w.units[i].id) && can_melee(&w.units[i])).collect();
        let own_art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !w.is_routing(&w.units[i].id)).collect();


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

        // ---- 低组织度休整：离敌人还近就往后撤一步，撤到敌人 4 格以外就原地养组织度
        for &i in &resting {
            decided[i] = true;
            let u = &w.units[i];
            let d = dist_of(u.pos);
            if d > STAGE_DIST {
                hold(&mut orders, u);
                self.last_dest.remove(&u.id);
                continue;
            }
            let back = neighbors_for(u.pos, me)
                .into_iter()
                .filter(|&b| g.cell(b).is_some_and(|c| block_cnt[c] == 0 && edist[c] >= d))
                .max_by_key(|&b| {
                    let c = g.cell(b).unwrap();
                    (edist[c], -hex_distance(b, my_hq), -own_cnt[c])
                });
            match back {
                Some(b) if u.path.first() != Some(&b) || u.path.len() != 1 => {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                }
                _ => hold(&mut orders, u),
            }
            self.last_dest.remove(&u.id);
        }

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

        // ---- 敌方大本营空着：派最近的连去抢（残局时不等视野、不限距离，一次派几个连守满 96 回合）
        if finish {
            self.assault = true;
        }
        let grab_reach = if finish { i32::MAX } else { HQ_GRAB };
        let grab_want = if finish { ENDGAME_GRAB } else { 1 };
        if (in_sight(foe_hq) || finish) && g.cell(foe_hq).is_some_and(|c| block_cnt[c] == 0) {
            let mut cand: Vec<usize> = own_inf.iter().copied().filter(|&i| !decided[i] && hex_distance(w.units[i].pos, foe_hq) <= grab_reach).collect();
            cand.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
            for i in cand.into_iter().take(grab_want) {
                decided[i] = true;
                self.go(w, &g, &block_cnt, i, foe_hq, None, &mut orders);
            }
        }

        // ================= A. 贴敌步兵：集中攻击 =================
        let atk_of = |i: usize| {
            let u = &w.units[i];
            let pen = stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            tpl(u.kind).attack * ratio(u) * pen * supply_factor(u.supply, tpl(u.kind).max_supply)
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
        stack_cells.sort_unstable();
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
                        if block_cnt[nc] > 0 || own_cnt[nc] > 0 || taken[nc] {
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
        melee_targets.sort_by_key(|(a, _)| (a.q, a.r));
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
                    let def_fire: f64 = defs.iter().map(|&d| tpl(w.units[d].kind).attack * ratio(&w.units[d]) * def_pen * pin * supply_factor(w.units[d].supply, tpl(w.units[d].kind).max_supply)).sum();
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
                    if let Ok(j) = melee_targets.binary_search_by_key(&(b.q, b.r), |(p, _)| (p.q, p.r)) {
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
                    let back = neighbors_for(u.pos, me).into_iter().filter(|&b| g.cell(b).is_some_and(|c| block_cnt[c] == 0) && near_foe_gun(b) > dg).max_by_key(|&b| (near_foe_gun(b), -own_cnt[g.cell(b).unwrap()]));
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
                                if block_cnt[nc] == 0 && own_cnt[nc] == 0 && !taken[nc] && edist[nc] >= d.min(STAGE_DIST) {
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
                    let goal = nearest_foe(&foe_hexes, u.pos);
                    self.go(w, &g, &block_cnt, i, goal, Some(STAGE_DIST), &mut orders);
                }
            }
        } else if finish {
            // 残局收尾：不凑合围，全线压向敌方大本营（守满 96 回合即胜）
            for &i in &free_inf {
                self.go(w, &g, &block_cnt, i, foe_hq, None, &mut orders);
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
                    if g.cell(b).is_some_and(|c| block_cnt[c] == 0) {
                        slots.push(b);
                    }
                }
            }
            slots.sort_by_key(|a| (a.q, a.r));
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
                        self.go(w, &g, &block_cnt, i, s, None, &mut orders);
                    }
                    None => {
                        let goal = nearest_foe(&foe_hexes, u.pos);
                        self.go(w, &g, &block_cnt, i, goal, Some(1), &mut orders);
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
            if staged * 10 >= own_art.len() * 8 {
                self.gun_push = true;
            }
        }
        if duel_won || self.assault {
            self.gun_push = false;
        }
        let gun_push_now = self.gun_push;
        for &i in &own_art {
            let u = &w.units[i];
            let d = dist_of(u.pos);
            // 敌步兵逼近（3 格内）：向己方步兵方向后撤
            let retreat_d = ART_RETREAT;
            let foe_inf_near = foe_hexes.iter().any(|&e| hex_distance(e, u.pos) <= retreat_d && foe_units[&g.cell(e).unwrap()].iter().any(|&k| is_foot(w.units[k].kind)));
            if foe_inf_near {
                let mut best: Option<(i32, Axial)> = None;
                for b in neighbors_for(u.pos, me) {
                    let Some(c) = g.cell(b) else { continue };
                    if block_cnt[c] > 0 {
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
                        let gun = *foe_guns_at.iter().min_by_key(|&&e| (hex_distance(e, u.pos), e.q, e.r)).unwrap();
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
                    let gun = *foe_guns_at.iter().min_by_key(|&&e| (hex_distance(e, u.pos), e.q, e.r)).unwrap();
                    let stop = if gun_push_now { ARTILLERY.range - 1 } else { ARTILLERY.range + 1 };
                    self.go(w, &g, &block_cnt, i, gun, Some(stop), &mut orders);
                    continue;
                }
                // 推进中且已在射程内：优先打敌炮
                let gun = *foe_guns_at.iter().min_by_key(|&&e| (hex_distance(e, u.pos), e.q, e.r)).unwrap();
                if hex_distance(gun, u.pos) >= 2 {
                    if u.bombard_target != Some(gun) {
                        orders.push(Order { unit: u.id.clone(), bombard: Some(gun), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
            }
            // 射程内：按预期伤害挑目标（逐个敌连核算剩余兵力，算到能打死就换目标）
            let my_atk = tpl(u.kind).attack * f64::max(0.30, u.strength / ARTILLERY.max_strength) * stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1)) * supply_factor(u.supply, tpl(u.kind).max_supply);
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
                    let mut sc = dmg * if art { 2.0 } else { 1.0 } + kills as f64 * 6.0;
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
            // 没有目标且离步兵偏远：向步兵靠拢（有目标时持续开火优先，实测停火去跟步兵得不偿失）
            let i_d = g.cell(u.pos).map(|c| idist[c]).unwrap_or(i32::MAX);
            if i_d > INF_LEASH && i_d != i32::MAX {
                let goal = own_inf.iter().map(|&k| w.units[k].pos).min_by_key(|&p| (hex_distance(u.pos, p), p.q, p.r)).unwrap();
                self.go(w, &g, &block_cnt, i, goal, Some(2), &mut orders);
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
            let standoff = ART_STANDOFF;
            if d > standoff {
                let goal = nearest_foe(&foe_hexes, u.pos);
                self.go(w, &g, &block_cnt, i, goal, Some(standoff), &mut orders);
            } else {
                hold(&mut orders, u);
            }
        }
        orders
    }

    /// 一个敌人都看不见时的行军：有记忆就去最近见过敌军的地方，否则保持横向队形向敌方大本营推进；
    /// 冒头的连等主力、步兵不甩开炮兵；接近大本营所在列后直扑大本营。
    #[allow(clippy::too_many_arguments)]
    fn march(&mut self, w: &World, me: Faction, g: &Grid, block_cnt: &[i32], ghosts: &[Axial], foe_hq: Axial, decided: &[bool], orders: &mut Vec<Order>) {
        let (hq_col, _) = axial_to_offset(foe_hq);
        let inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && is_foot(w.units[i].kind) && !decided[i] && !w.is_routing(&w.units[i].id)).collect();
        let art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !w.is_routing(&w.units[i].id)).collect();
        let goal_of = |p: Axial| -> Axial {
            if let Some(&gh) = ghosts.iter().min_by_key(|&&gh| (hex_distance(p, gh), gh.q, gh.r)) {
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
                self.go(w, g, block_cnt, i, goal, None, orders);
            }
        }
        // 炮兵跟着步兵走，停在步兵后面
        let inf_pos: Vec<Axial> = inf.iter().map(|&i| w.units[i].pos).collect();
        for &i in &art {
            let u = &w.units[i];
            let goal = goal_of(u.pos);
            let near_inf = inf_pos.iter().map(|&p| hex_distance(p, u.pos)).min().unwrap_or(i32::MAX);
            let ahead = inf_pos.iter().any(|&p| hex_distance(p, goal) + 2 < hex_distance(u.pos, goal));
            if near_inf <= INF_LEASH && !ahead {
                hold(orders, u);
                self.last_dest.remove(&u.id);
            } else {
                self.go(w, g, block_cnt, i, goal, Some(3), orders);
            }
        }
    }

    /// 让第 `i` 个连前往 `goal`；`stop_at` 给出时，在离 goal 还剩这么多格时停（走不到敌占格上）。
    #[allow(clippy::too_many_arguments)]
    /// 偷袭：开局从离地图某侧边缘最近的步兵里抽一支小队，先走到该侧边缘航道的中线位置
    /// （敌军主力在中路，边缘在其视野外），再从侧后直扑敌方大本营。小队只管赶路，不参与会战。
    fn raid(&mut self, w: &World, me: Faction, g: &Grid, block_cnt: &[i32], foe_hq: Axial, decided: &mut [bool], orders: &mut Vec<Order>) {
        let inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && is_foot(w.units[i].kind) && !w.is_routing(&w.units[i].id)).collect();
        if !self.raid_formed {
            self.raid_formed = true;
            if self.no_raid {
                return;
            }
            // 绕行哪一侧：离己方开局阵型更远的那条边（双方阵型同排，那边也离敌军更远，更不容易被看见）
            let rows_of = inf.iter().map(|&i| axial_to_offset(w.units[i].pos).1);
            let (top, bottom) = (rows_of.clone().min().unwrap_or(0), rows_of.max().unwrap_or(0));
            let north_gap = top - RAID_LANE;
            let south_gap = (w.rows - 1 - RAID_LANE) - bottom;
            self.raid_lane = if north_gap > south_gap { RAID_LANE } else { w.rows - 1 - RAID_LANE };
            let lane_row = self.raid_lane;
            let want = (inf.len() / RAID_SHARE).clamp(RAID_MIN, RAID_MAX);
            if inf.len() >= want * 8 {
                let mut cand: Vec<usize> = inf.iter().copied().filter(|&i| !self.garrison.contains(&w.units[i].id)).collect();
                cand.sort_by_key(|&i| ((axial_to_offset(w.units[i].pos).1 - lane_row).abs(), i));
                self.raiders = cand.into_iter().take(want).map(|i| w.units[i].id.clone()).collect();
            }
        }
        self.raiders.retain(|id| inf.iter().any(|&i| &w.units[i].id == id));
        if self.raiders.is_empty() {
            return;
        }
        let lane_row = self.raid_lane;
        // 航点：边缘航道中线 → 边缘航道上敌方大本营一侧 → 大本营（沿边缘走到敌后再折向大本营，不从中路穿过去）
        let (hq_col, _) = axial_to_offset(foe_hq);
        let flank_col = if hq_col > w.cols / 2 { hq_col - RAID_FLANK } else { hq_col + RAID_FLANK };
        let legs = [offset_to_axial(w.cols / 2, lane_row), offset_to_axial(flank_col, lane_row), foe_hq];
        let members: Vec<usize> = inf.iter().copied().filter(|&i| self.raiders.contains(&w.units[i].id)).collect();
        while (self.raid_leg as usize) < legs.len() - 1 && members.iter().any(|&i| hex_distance(w.units[i].pos, legs[self.raid_leg as usize]) <= 3) {
            self.raid_leg += 1;
        }
        let last_leg = self.raid_leg as usize == legs.len() - 1;
        let goal = legs[self.raid_leg as usize];
        // 小队不拉开：跑在前面的等落后的
        let lag = members.iter().map(|&i| hex_distance(w.units[i].pos, goal)).max().unwrap_or(0);
        // 冲大本营：到了跟前各占一个相邻空格，从不同方向同时夹击（一格挤两个连只算一个方向，还吃堆叠惩罚）
        let mut slot_taken: Vec<Axial> = Vec::new();
        for &i in &members {
            decided[i] = true;
            let u = &w.units[i];
            let d = hex_distance(u.pos, goal);
            if last_leg && d <= 3 {
                let free = |b: &Axial| g.cell(*b).is_some_and(|c| block_cnt[c] == 0);
                let mut slots: Vec<Axial> = foe_hq.neighbors().into_iter().filter(|b| free(b) && !slot_taken.contains(b)).collect();
                slots.sort_by_key(|b| (hex_distance(u.pos, *b), b.q, b.r));
                match slots.first() {
                    Some(&slot) if slot != u.pos => {
                        slot_taken.push(slot);
                        self.go(w, g, block_cnt, i, slot, None, orders);
                    }
                    _ => {
                        // 已在攻击位（或没有空位）：直接冲大本营
                        slot_taken.push(u.pos);
                        if d == 1 && u.path.first() != Some(&foe_hq) {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![foe_hq]), ..Default::default() });
                        } else if d > 1 {
                            self.go(w, g, block_cnt, i, foe_hq, None, orders);
                        }
                    }
                }
                continue;
            }
            if d > 6 && d + 4 < lag {
                hold(orders, u);
                self.last_dest.remove(&u.id);
                continue;
            }
            self.go(w, g, block_cnt, i, goal, None, orders);
        }
    }

    /// 偷袭小队成员（诊断用）。
    pub fn raiders(&self) -> &[String] {
        &self.raiders
    }

    fn go(&mut self, w: &World, g: &Grid, block_cnt: &[i32], i: usize, goal: Axial, stop_at: Option<i32>, orders: &mut Vec<Order>) {
        let u = &w.units[i];
        if u.pos == goal {
            hold(orders, u);
            return;
        }
        // 目的地没变、路线还在走，每 4 回合才重新寻路一次
        if let Some(&(d, t)) = self.last_dest.get(&u.id) {
            let blocked = u.path.iter().take(2).any(|&a| g.cell(a).is_some_and(|c| block_cnt[c] > 0));
            if d == goal && !u.path.is_empty() && !blocked && w.tick - t < 4 {
                return;
            }
        }
        let (mut path, reached_goal) = self.astar.find(g, block_cnt, u.pos, goal);
        if let Some(k) = stop_at {
            if reached_goal {
                path.truncate(path.len().saturating_sub(k as usize));
            } else if let Some(p) = path.iter().position(|&a| hex_distance(a, goal) <= k) {
                path.truncate(p + 1);
            }
        }
        // 不要走进敌占格（只有攻击时才这么做）
        if let Some(p) = path.iter().position(|&a| g.cell(a).is_some_and(|c| block_cnt[c] > 0)) {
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

fn hold(orders: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
    }
}

fn nearest_foe(foe_hexes: &[Axial], from: Axial) -> Axial {
    *foe_hexes.iter().min_by_key(|&&e| (hex_distance(from, e), e.q, e.r)).unwrap()
}

/// 带“危险代价”的 A*：贴着敌格走代价高，己方拥挤处略高，敌占格不可通行（终点除外）。
#[derive(Default)]
struct AStar {
    cols: i32,
    positions: Vec<Axial>,
    neighbors: Vec<[Option<usize>; 6]>,
    step_cost: Vec<i32>,
    terrain: Option<std::sync::Arc<Terrain>>,
    expansion_limit: usize,
    g: Vec<i32>,
    from: Vec<i32>,
    stamp: Vec<u32>,
    epoch: u32,
}

impl AStar {
    fn begin_turn(&mut self, terrain: &std::sync::Arc<Terrain>, grid: &Grid, own_cnt: &[i32], foe_cnt: &[i32], expansion_limit: usize) {
        self.expansion_limit = expansion_limit;
        let n = own_cnt.len();
        if self.positions.len() != n || self.cols != grid.cols {
            self.cols = grid.cols;
            self.positions = (0..n as i32)
                .map(|c| offset_to_axial(c % grid.cols, c / grid.cols))
                .collect();
            self.neighbors = self.positions.iter()
                .map(|a| a.neighbors().map(|b| grid.cell(b).filter(|_| !terrain.cliff(*a, b))))
                .collect();
            self.terrain = Some(terrain.clone());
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
        open.push(Reverse((start_dist * 10, 0i32, sc)));
        let mut expanded = 0;
        let mut frontier = (start_dist, 0, sc);
        let mut end = None;
        while let Some(Reverse((estimate, gcost, c))) = open.pop() {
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
                let climb = self.terrain.as_ref().map_or(0, |t| t.climb(self.positions[c], self.positions[bc])) * 10 / 6;
                let ng = gcost + self.step_cost[bc] + climb;
                if self.stamp[bc] != self.epoch || ng < self.g[bc] {
                    self.stamp[bc] = self.epoch;
                    self.g[bc] = ng;
                    self.from[bc] = c as i32;
                    open.push(Reverse((ng + hex_distance(self.positions[bc], goal) * 10, ng, bc)));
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