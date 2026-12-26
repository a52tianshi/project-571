//! AI 擂台选手「Claude」（id: `ai-claude`（旧名 `lab-claude`））。会战部分沿用「合围歼灭」（encircle.rs）的战术层，外面加了一层战略：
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
//! 6. 第四轮（新近战规则）：近战按“每个攻方连各算、反击按攻方连数平分 ×1.37”估算；防线连贴敌时原地出击抢先手、
//!    挨打的只守；炮群集中在防线中段后面，先压制步兵要冲的格子再打敌炮；安静地段的防线抽空当预备队；
//!    偷家小队错开走，见对方大本营守得严就撤；不再定时出击。
//!
//! 战术层（合围歼灭原有）：同步接敌、凑方向围攻、集中打击、步炮协同、不扎堆，见 encircle.rs 开头的说明。

use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub const ID: &str = "ai-claude";
/// 写这个 AI 的模型。
pub const MODEL: &str = "Claude Opus 5.5";
pub const NAME: &str = "ai-claude（Claude Opus 5.5）";

/// 列阵距离：离最近敌军这么远时停下等主力（敌步兵射程 2，留一格余量）。
const STAGE_DIST: i32 = 4;
/// 多少比例的步兵进入列阵距离后全线冲击。
const ASSAULT_READY: f64 = 0.6;
/// 一个攻击位最多分给几个连；分不到的在几格外当第二梯队。
const SLOT_CAP: i32 = 2;
const SECOND_ECHELON: i32 = 3;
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
/// 哨兵个数与位置（大本营往前几列、上下几行）。
/// 残局炮攻最早从这一回合开始。
const SIEGE_TICK: i32 = 600;
/// 突击队打光后隔这么多回合再组一支。
const RERAID_GAP: i32 = 100;
/// 对方大本营附近记得的守军超过这么多就不再派。
const RERAID_MAX_DEF: usize = 5;
/// 这一回合后，外面没兵时守军可以只留 2 个。
const RELEASE_TICK: i32 = 700;
/// 外面能打的步兵少于这么多时放守军和哨兵出去（残局别让人干看着）。
const RELEASE_FREE: usize = 6;
/// 冲大本营这么多回合还没拿下，就改去抄炮兵。
const RAID_STRIKE_MAX: i32 = 60;
/// 突击队一个航段走了这么多回合还没到，就算被堵住了。
const RAID_STUCK: i32 = 150;
/// 绕行航道离地图边缘几格。
const RAID_LANE: i32 = 6;
/// 航道上折向集结点的那一列（相对敌方大本营所在列，往敌后为正）。
const RAID_L1_OFF: i32 = 2;
/// 敌方可见炮兵数 × 这个倍数 ≤ 己方炮兵数，才算炮战占上风、可以全线冲击。
const COUNTER_BATTERY_RATIO: usize = 2;
/// 步炮协同：敌格工事数值达到这么多（0～240）、且己方炮兵够得着时，步兵先不冲，等炮火把工事轰下来。
const PREP_LEVEL: i32 = 120;
/// 炮兵对“步兵正在冲 / 等着冲”的敌格的火力加成（压制守军、拆工事）。
const ASSAULT_FIRE_BONUS: f64 = 2.0;
/// 炮兵挑目标时敌炮的权重（相对同样伤害的步兵）。
const GUN_TARGET_W: f64 = 4.0;
/// 近战打分里己方损失的权重。
const MELEE_LOSS_W: f64 = 1.0;
/// 贴着敌军、上回合掉了这么多兵力，就算正在挨近战。
const PRESS_DROP: f64 = 0.2;
/// 防线收缩：这么多格内看不见也记不得敌军的地段每 4 行只留 1 个连。
const THREAT_R: i32 = 12;
/// 炮群集中在防线中段上下这么多行以内。
const GUN_SPAN: i32 = 12;
/// 突击队到了集结点附近，看见这么多门敌炮罩着、或大本营一圈有这么多守军，就撤回来。
const RAID_ABORT_GUNS: usize = 5;
const RAID_ABORT_GUARDS: usize = 6;
const PREP_FIRE_BONUS: f64 = 2.5;
/// 每这么多个步兵连出一个大本营守军（最多 7 个：大本营 + 周围一圈）。
const GARRISON_PER: usize = 11;
/// 防御阵位：开局位置往前这么多列。
const DEF_SHIFT: i32 = 20;
/// 炮群中心在主力步兵后面这么多列。
/// 敌军离己方大本营比主力（中位数）近这么多格，就算绕到身后来偷家；超过 REAR_MAX 格不管。
const REAR_GAP: i32 = 8;
const REAR_MAX: i32 = 40;
/// 大规模会战每回合分给各连的 A* 扩展预算。
const LARGE_BATTLE_PATH_BUDGET: usize = 160_000;
const MAX_PATH_EXPANSIONS: usize = 20_000;
/// 一回合所有寻路加起来最多扩展这么多格（100 对 100 平时一回合只用几千）。
const TURN_PATH_BUDGET: usize = 400_000;

/// 警戒幕：哨位在大本营往前这么多列；南北走廊里离地图边缘这么多行各一个（外侧、内侧）。
const PICKET_COL: i32 = 16;
const PICKET_ROW_OUT: i32 = 5;
const PICKET_ROW_IN: i32 = 14;
/// 入侵者：离己方大本营这么近、或在己方纵深这么多列以内。
const HOME_R: i32 = 20;
const HOME_DEPTH: i32 = 18;
/// 回援兵力 = 入侵兵力 × 这个倍数。
const RESPOND_RATIO: f64 = 1.5;
/// 大本营告急（敌军贴到大本营 2 格内）时，这么近的步兵、再远 4 格的炮兵全部回援。
const EMERGENCY_R: i32 = 18;

/// 防线：在大本营往前这么多列（蓝方坐标），隔一行一个连从北排到南。
const LINE_COL: i32 = 16;
/// 防线最多占（非守军、非突击队）步兵的这么多百分比，其余做预备队。
const LINE_MAX_PCT: usize = 60;
/// 敌军进到防线前这么多列以内，预备队出击；炮兵打防线前这么多列以内的敌军。
const LINE_ZONE: i32 = 2;
const GUN_ZONE: i32 = 6;
/// 每这么多门炮留一门在大本营前面（大本营往前 HOME_BAT_COL 列）。
const HOME_BAT_PER: usize = 7;
const HOME_BAT_COL: i32 = 4;
/// 增援防线格：守军兵力低于这么多算打残了；一格最多再叠几个预备队；从多远调人。
const REINFORCE_STR: f64 = 60.0;
const REINFORCE_MAX: i32 = 2;
const REINFORCE_R: i32 = 12;
/// 防线被突破时，正面这么多格内没有敌军的防线连才抽得走。
const QUIET_R: i32 = 8;
/// 预备队在防线后几列；炮兵在防线后几列。
const RES_BACK: i32 = 4;
const GUN_BACK: i32 = 2;
/// 转入进攻：最早这一回合起兵力优势达到 ATTACK_ADV；或到 ATTACK_TICK 后防线前安静了 QUIET_TICKS 回合。
const ATTACK_MIN_TICK: i32 = 150;
const ATTACK_ADV: f64 = 1.3;
const ATTACK_TICK: i32 = 100000;
const QUIET_TICKS: i32 = 120;
/// 出击：这一回合后防线前安静了 QUIET_TICKS 回合，预备队（至少 2×PROBE_MIN 个连）带着炮兵出击，
/// 留 PROBE_HOME_GUNS 门炮守家；出击部队剩不到 PROBE_MIN 个连就收回来，PROBE_COOL 回合内不再出击。
const PROBE_TICK: i32 = i32::MAX;
const PROBE_MIN: usize = 8;
const PROBE_COOL: i32 = 300;
const PROBE_HOME_GUNS: usize = 4;
/// 围攻时步兵离对方步兵这么多格排开。
const SCREEN_D: i32 = 6;
/// 围攻时炮火向残血目标集中的程度。
const SIEGE_FOCUS: f64 = 2.0;
/// 围攻：进攻阶段开始后至少围这么多回合、最多这么多回合才全线冲击；对方前沿步兵平均兵力低于 WEAK_FRONT、
/// 或兵力优势达到 ASSAULT_ADV 就提前冲。
const SIEGE_MIN: i32 = 60;
const SIEGE_MAX: i32 = 400;
const WEAK_FRONT: f64 = 60.0;
/// 对方前沿步兵展开的比例（×10）达到这么多才算固守阵地、要围。
const DUG_PCT: usize = 6;
const ASSAULT_ADV: f64 = 1.25;

fn casualties(atk: f64, def: f64) -> f64 {
    // 与引擎 compute_casualties 相同的公式（引擎未公开该函数，这里按规则文档复写）
    if atk <= 0.0 {
        return 0.0;
    }
    let raw = if atk <= def { f64::max(1.5, atk * 0.14) } else { f64::max(1.5, def * 0.14 + (atk - def) * 0.38) };
    raw * LETHALITY_FACTOR
}

/// 按新近战规则估算一次进攻：返回（守方主守军掉的兵力，攻方合计掉的兵力）。
/// 每个攻方连各自（攻击 × 残血 × 堆叠 × 夹击）对主守军防御算一份、按来袭方向吃工事；
/// 守方每个连的反击（被压制减半）对每个攻方连算一份，按攻方连数平分，再 × 1.37。
fn melee_est(w: &World, g: &Grid, own_cnt: &[i32], atts: &[usize], defs: &[usize], pinned: bool) -> (f64, f64) {
    if atts.is_empty() || defs.is_empty() {
        return (0.0, 0.0);
    }
    let mut dirs: Vec<Axial> = atts.iter().map(|&i| w.units[i].pos).collect();
    dirs.sort_by_key(|a| (a.q, a.r));
    dirs.dedup();
    let flank = 1.0 + 0.2 * (dirs.len() as f64 - 1.0);
    let lead = *defs.iter().max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength)).unwrap();
    let lu = &w.units[lead];
    let eff_def = tpl(lu.kind).defense * ratio(lu);
    let dug = g.cell(lu.pos).and_then(|c| w.tiles.get(c)).map(|t| t.dug).unwrap_or([0; 6]);
    let def_pen = stack_attack_efficiency(defs.len() as i32);
    let pin = if pinned { SUPPRESSED_RETURN_FIRE } else { 1.0 };
    let n_att = atts.len() as f64;
    let mut dmg = 0.0;
    let mut back = 0.0;
    for &i in atts {
        let u = &w.units[i];
        let pen = stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
        let atk = tpl(u.kind).attack * ratio(u) * pen * flank;
        let tr = if lu.entrench > 0 { hex_dir_toward(lu.pos, u.pos).map_or(0, |d| trench_from(&dug, d)) } else { 0 };
        dmg += casualties(atk, eff_def) * entrench_factor(tr);
        let my_def = tpl(u.kind).defense * ratio(u);
        back += defs.iter().map(|&d| casualties(tpl(w.units[d].kind).attack * ratio(&w.units[d]) * def_pen * pin, my_def)).sum::<f64>() / n_att * ATTACKER_LOSS_FACTOR;
    }
    (dmg, back)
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
    /// 警戒幕哨兵（连 ID → 哨位）。
    sentries: HashMap<String, Axial>,
    sentries_formed: bool,
    /// 机动预备队步兵（连 ID → 待命位置）；预备队炮兵放在 `home_guns`。
    reserve: HashMap<String, Axial>,
    /// 已转入进攻阶段。
    attack_mode: bool,
    /// 防线上的连（连 ID → 防线格）。
    line: HashMap<String, Axial>,
    /// 突击队当前航段开始的回合；被堵住放弃了就不再派。
    raid_leg_tick: i32,
    raid_given_up: bool,
    /// 突击队见对方大本营守得太严，正在原路撤回。
    raid_return: bool,
    /// 防守阶段里预备队正在出击；出击失利后到这一回合前不再出击。
    probe: bool,
    probe_cool: i32,
    /// 转入进攻（或出击）的回合。
    attack_start: i32,
    /// 最近一次有敌军摸到防线附近的回合。
    last_contact: i32,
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
    /// 上回合各连兵力（判断谁正在挨近战）。
    prev_str: HashMap<String, f64>,
    /// 本回合：正被近战进攻的己方连（只能守，下进攻命令反而丢掉工事）；只许原地出击、不许挪动的连（防线）。
    pressed: Vec<bool>,
    anchor: Vec<bool>,
    /// 防守阶段炮兵不越过的列（防线所在列, 前进方向）。
    gun_leash: Option<(i32, i32)>,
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
        // 谁正在挨近战：贴着敌军、上回合掉了兵力（炮击对展开、挖了壕的连每门只掉零点几）
        self.anchor = vec![false; w.units.len()];
        self.pressed = (0..w.units.len()).map(|i| {
            let u = &w.units[i];
            if u.faction != me || u.strength <= 0.0 {
                return false;
            }
            let drop = self.prev_str.get(&u.id).map_or(0.0, |&p| p - u.strength);
            drop > PRESS_DROP && u.pos.neighbors().iter().any(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0))
        }).collect();
        self.prev_str = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| (u.id.clone(), u.strength)).collect();
        if self.home_post.is_empty() {
            self.fort_seen = false;
            let fwd = if axial_to_offset(my_hq).0 < w.cols / 2 { 1 } else { -1 };
            let shift = DEF_SHIFT;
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
            let free_inf = all_inf.iter().filter(|&&i| !self.garrison.contains(&w.units[i].id) && !self.raiders.contains(&w.units[i].id) && !self.sentries.contains_key(&w.units[i].id)).count();
            let quiet = !w.units.iter().any(|u| u.faction != me && u.strength > 0.0 && hex_distance(u.pos, my_hq) <= 20);
            if w.tick >= RELEASE_TICK && free_inf < RELEASE_FREE && quiet {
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
                    let multi = true;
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

        // ---- 阶段：开局先守（全线展开封住正面和两翼走廊，预备队和炮兵在后面机动），
        //      把来犯的敌军放血到兵力占优、或对面一直不来，再转入进攻（合围歼灭的会战打法）。
        if !self.attack_mode {
            let adv = self.advantage(w, me);
            let quiet = w.tick - self.last_contact;
            if (w.tick >= ATTACK_MIN_TICK && adv >= ATTACK_ADV) || (w.tick >= ATTACK_TICK && quiet >= QUIET_TICKS) {
                self.attack_mode = true;
                self.attack_start = w.tick;
                self.assault = false;
                self.line.clear();
            }
        }
        if self.attack_mode {
            // ---- 警戒幕：几个连分散守在两翼走廊（地图南北两侧），停下展开，给全军提供视野、用控制区拖慢
            //      沿边缘绕过来的迂回部队；被大股敌军贴上就往大本营方向退一步，继续盯着。
            self.pickets(w, me, &g, &own_cnt, &foe_cnt, my_hq, &mut decided, &mut orders);
        }
        self.raid(w, me, &g, &foe_cnt, foe_hq, &mut decided, &mut orders);
        if !self.attack_mode {
            self.defend(w, me, &g, &own_cnt, &foe_cnt, my_hq, foe_hq, &mut decided, &mut orders);
            return orders;
        }

        // ---- 回援：摸进己方半场（大本营附近、己方纵深、或绕到主力身后）的敌军算入侵者，
        //      预备队先上；不够就按入侵兵力的 1.5 倍就近从主力里抽；大本营告急时附近的炮兵也全部回来轰。
        self.respond(w, me, &g, &own_cnt, &foe_cnt, my_hq, foe_hq, &mut decided, &mut orders);
        // ---- 残局炮攻：拖到后半场、炮比对方（记得住的）多一半以上、家门口安静，炮群开向敌方大本营，
        //      一路轰过去（炮击打格内每一个连，对方缩成一团的守军最怕这个）
        let my_guns: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !decided[i]).collect();
        let foe_guns_known = self.gun_mem.iter().filter(|(_, (_, t))| w.tick - *t <= 300).count().max(
            w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && u.kind == UnitKind::Artillery).count(),
        );
        let home_quiet = !w.units.iter().any(|u| u.faction != me && u.strength > 0.0 && hex_distance(u.pos, my_hq) <= 15);
        if !self.siege && w.tick >= (SIEGE_TICK) && home_quiet && my_guns.len() >= 4 && my_guns.len() * 2 >= foe_guns_known * 3 {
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
        let foe_all = foe_cnt.clone();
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
        // 敌方大本营空着且看得见：派最近的连直接去抢
        if in_sight(foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_all[c] == 0) {
            if let Some(i) = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !decided[i] && hex_distance(w.units[i].pos, foe_hq) <= HQ_GRAB).min_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i)) {
                decided[i] = true;
                self.go(w, &g, &foe_all, i, foe_hq, None, &mut orders);
            }
        }
        let own_inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !decided[i]).collect();
        let own_art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !decided[i]).collect();
        self.battle(w, me, &g, &own_cnt, &foe_all, &foe_cnt, &foe_units, own_inf, own_art, true, my_hq, foe_hq, &mut decided, &mut orders);
        orders
    }

    /// 战术层（合围歼灭）：让 `own_inf` / `own_art` 这批连去打 `foe_units` 里的敌格。
    /// `foe_all` 是所有看得见的敌军（寻路避让用），`foe_cnt` 只含要打的目标格。
    /// `main` 为真时是主力（决定何时全线冲击、反炮兵集结）；否则是预备队 / 回援部队，直接冲击。
    #[allow(clippy::too_many_arguments)]
    fn battle(&mut self, w: &World, me: Faction, g: &Grid, own_cnt: &[i32], foe_all: &[i32], foe_cnt: &[i32], foe_units: &HashMap<usize, Vec<usize>>, own_inf: Vec<usize>, own_art: Vec<usize>, main: bool, my_hq: Axial, foe_hq: Axial, decided: &mut [bool], orders: &mut Vec<Order>) {
        let n = (g.cols * g.rows) as usize;
        let mut assault = if main { self.assault } else { true };
        // 敌格列表（按格去重）
        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|&a| key(a, me));
        let foe_adj = |a: Axial| a.neighbors().iter().filter(|&&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0)).count() as i32;



        // ---- 距离场（多源 BFS，网格内的 BFS 距离即六角距离）：到最近敌军 / 己方炮兵 / 己方步兵
        let edist = bfs(g, foe_hexes.iter().copied());
        let adist = bfs(g, own_art.iter().map(|&i| w.units[i].pos));
        let idist = bfs(g, own_inf.iter().map(|&i| w.units[i].pos));
        // 护炮：预备队 / 回援部队（自己不带炮）也要优先打摸到己方任何一门炮附近的敌人
        let guard_all = own_art.is_empty();
        let gdist = if guard_all { bfs(g, w.units.iter().filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Artillery).map(|u| u.pos)) } else { Vec::new() };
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
        if main && !self.assault {
            let ready = own_inf.iter().filter(|&&i| dist_of(w.units[i].pos) <= STAGE_DIST + 1).count();
            let contact = own_inf.iter().filter(|&&i| dist_of(w.units[i].pos) <= 1).count();
            let guns_ready = own_art.iter().filter(|&&i| dist_of(w.units[i].pos) <= ARTILLERY.range).count();
            let art_ok = !has_art || guns_ready as f64 >= ART_READY * own_art.len() as f64;
            // 围攻：进攻阶段开始后先列阵、用炮火削弱对方（对着挖好壕、展开的阵地硬冲一换一），
            // 兵力占优、对方前沿被打残、或围了 SIEGE_MAX 回合后才全线冲击；对方反扑上来（三成步兵贴敌）就地开打
            let since = w.tick - self.attack_start;
            // 只围“挖好壕、展开了”的阵地；对方还在机动（没展开）就按合围歼灭的老办法直接打
            let front: Vec<usize> = foe_units.values().flatten().copied().filter(|&k| w.units[k].kind == UnitKind::Infantry && own_inf.iter().any(|&i| hex_distance(w.units[i].pos, w.units[k].pos) <= STAGE_DIST + 3)).collect();
            let dug = front.len() >= 3 && front.iter().filter(|&&k| w.units[k].deployed()).count() * 10 >= front.len() * DUG_PCT;
            let weak = front.len() >= 3 && front.iter().map(|&k| w.units[k].strength).sum::<f64>() / (front.len() as f64) < WEAK_FRONT;
            let adv = self.advantage(w, me);
            let siege_done = !dug || (since >= SIEGE_MIN && (adv >= ASSAULT_ADV || weak));
            // 对方炮多（炮战没打赢）就不冲：冲进几十门炮的火网一换四，宁可在射程外围着
            if own_inf.is_empty()
                || (!dug && !front.is_empty() && duel_won)
                || (ready as f64 >= ASSAULT_READY * own_inf.len() as f64 && art_ok && siege_done && duel_won)
                || contact * 3 >= own_inf.len()
                || (since >= SIEGE_MAX && duel_won)
            {
                self.assault = true;
                assault = true;
            }
        }

        // ================= A. 贴敌步兵：集中攻击 =================
        // 正挨打的连只守（下了进攻命令也会被取消，还丢掉工事）
        for &i in &own_inf {
            if !decided[i] && self.pressed.get(i).copied().unwrap_or(false) && dist_of(w.units[i].pos) == 1 {
                decided[i] = true;
                hold(orders, &w.units[i]);
                self.last_dest.remove(&w.units[i].id);
            }
        }
        let anchor = self.anchor.clone();
        let anchored = |i: usize| anchor.get(i).copied().unwrap_or(false);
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
                v.retain(|&i| !anchored(i));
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
                    let lead = *defs.iter().max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength)).unwrap();
                    // 步炮协同：炮兵够得着的格子本回合会挨炮，守军被压制、反击减半
                    let covered = gun_reach(*t);
                    let (dmg, back) = melee_est(w, g, own_cnt, atts, defs, covered);
                    // 工事完好又有炮可以先轰：先不冲，等炮火把战壕打下来（能一口气打死的除外）
                    if covered && w.units[lead].entrench >= PREP_LEVEL && dmg < w.units[lead].strength {
                        return (0.0, 0.0);
                    }
                    let kill = if dmg >= w.units[lead].strength { 30.0 } else { 0.0 };
                    let art = if w.units[lead].kind == UnitKind::Artillery { 1.5 } else { 1.0 };
                    let score = dmg * art - MELEE_LOSS_W * back + kill;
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
                hold(orders, &w.units[i]);
                self.last_dest.remove(&w.units[i].id);
            }
        }

        // ================= B. 未贴敌步兵 =================
        for &i in &own_inf {
            if !decided[i] && anchored(i) {
                decided[i] = true;
                hold(orders, &w.units[i]);
                self.last_dest.remove(&w.units[i].id);
            }
        }
        let mut free_inf: Vec<usize> = own_inf.iter().copied().filter(|&i| !decided[i]).collect();
        free_inf.sort_by_key(|&i| (dist_of(w.units[i].pos), i));

        let mut dirs_on = vec![0i32; n]; // 敌格 → 己方已占 / 将占的进攻方向数（合围进度）
        if !assault {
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
                        None => hold(orders, u),
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
                if !duel_won && dg == ARTILLERY.range + 1 {
                    hold(orders, u);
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
                        hold(orders, u);
                    }
                    self.last_dest.remove(&u.id);
                } else {
                    let goal = nearest_foe(&foe_hexes, u.pos, me);
                    self.go(w, g, foe_all, i, goal, Some(STAGE_DIST), orders);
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
                let guard = if (has_art && art_dist(e) <= GUARD_RADIUS) || (guard_all && gdist[c] <= GUARD_RADIUS) { GUARD_BONUS } else { 0.0 };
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
                let threat = (has_art && adist[c] <= GUARD_RADIUS + 1) || (guard_all && gdist[c] <= GUARD_RADIUS + 1) || hex_distance(s, my_hq) <= HQ_ALERT + 1;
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
                    if slot_claim[c] >= SLOT_CAP {
                        continue;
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
                        self.go(w, g, foe_all, i, s, None, orders);
                    }
                    None => {
                        // 攻击位都满了：在两三格外当第二梯队，不往前挤（挤进同一格攻击力只剩两成）
                        let goal = nearest_foe(&foe_hexes, u.pos, me);
                        self.go(w, g, foe_all, i, goal, Some(SECOND_ECHELON), orders);
                    }
                }
            }
        }

        // ================= C. 炮兵 =================
        let artillery_duel = foe_units.values().flatten().all(|&i| w.units[i].kind == UnitKind::Artillery);
        let duel_started = artillery_duel && own_art.iter().any(|&i| dist_of(w.units[i].pos) <= ARTILLERY.range);
        let mut gun_moves = vec![false; n];
        let mut remaining: HashMap<usize, f64> = HashMap::new(); // 敌连 → 本回合已分配炮火后的预计剩余兵力
        let mut shot: std::collections::HashSet<Axial> = std::collections::HashSet::new();
        // 反炮兵集结：八成炮兵到了敌炮射程外一格（或更近），就一起推进
        if main && !self.gun_push && !foe_guns_at.is_empty() && !own_art.is_empty() {
            let staged = own_art.iter().filter(|&&i| near_foe_gun(w.units[i].pos) <= ARTILLERY.range + 2).count();
            if staged * 10 >= own_art.len() * 8 {
                self.gun_push = true;
            }
        }
        if main && (duel_won || assault) {
            self.gun_push = false;
        }
        let gun_push_now = main && self.gun_push;
        for &i in &own_art {
            let u = &w.units[i];
            let d = dist_of(u.pos);
            // 敌步兵逼近（3 格内）：向己方步兵方向后撤
            let retreat_d = ART_RETREAT;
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
            if !assault && !duel_won && dg != i32::MAX && !foe_inf_near {
                if !gun_push_now && dg <= ARTILLERY.range + 1 {
                    // 已经到集结线（或误入射程）：在射程内能打炮就打，否则原地等
                    if dg <= ARTILLERY.range {
                        let gun = *foe_guns_at.iter().min_by_key(|&&e| (hex_distance(e, u.pos), key(e, me))).unwrap();
                        if u.bombard_target != Some(gun) && hex_distance(gun, u.pos) >= 2 {
                            orders.push(Order { unit: u.id.clone(), bombard: Some(gun), ..Default::default() });
                        }
                    } else {
                        hold(orders, u);
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
                if dg > ARTILLERY.range {
                    let gun = *foe_guns_at.iter().min_by_key(|&&e| (hex_distance(e, u.pos), key(e, me))).unwrap();
                    let stop = if gun_push_now { ARTILLERY.range - 1 } else { ARTILLERY.range + 1 };
                    self.go(w, g, foe_all, i, gun, Some(stop), orders);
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
                    let mut sc = dmg * if art { GUN_TARGET_W } else { 1.0 } + kills as f64 * 6.0;
                    // 步炮协同：步兵本回合要冲的格子先保证挨一发（守军被压制、反击减半，一发就够），
                    // 其余炮火集中打敌炮（炮打步兵几乎打不动，打掉一门炮整局都少挨一份炮火）
                    if focus.contains_key(&e) && !shot.contains(&e) {
                        sc += 1000.0;
                    } else if focus.contains_key(&e) {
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
                    } else if !assault && idist[c] <= STAGE_DIST + 1 {
                        sc *= 1.5;
                    }
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, e, my_atk));
                    }
                }
            }
            if let Some((_, e, atk)) = best {
                shot.insert(e);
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
                hold(orders, u);
                continue;
            }
            // 没有目标且离步兵偏远：向步兵靠拢（有目标时持续开火优先，实测停火去跟步兵得不偿失）
            let i_d = g.cell(u.pos).map(|c| idist[c]).unwrap_or(i32::MAX);
            if i_d > (INF_LEASH) && i_d != i32::MAX {
                let goal = own_inf.iter().map(|&k| w.units[k].pos).min_by_key(|&p| (hex_distance(u.pos, p), key(p, me))).unwrap();
                self.go(w, g, foe_all, i, goal, Some(2), orders);
                continue;
            }
            // 以少打多时不开进敌炮射程（留给步兵去冲）
            let foe_art: Vec<Axial> = foe_hexes.iter().copied().filter(|&e| foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Artillery)).collect();
            let foe_guns: usize = foe_art.iter().map(|&e| foe_units[&g.cell(e).unwrap()].len()).sum();
            let near_foe_art = foe_art.iter().map(|&e| hex_distance(e, u.pos)).min().unwrap_or(i32::MAX);
            if own_art.len() < foe_guns && near_foe_art <= ARTILLERY.range + 2 {
                hold(orders, u);
                continue;
            }
            // 射程外：向前推进到与敌保持 ART_STANDOFF（防守时不越过防线）
            let standoff = ART_STANDOFF;
            let leashed = self.gun_leash.is_some_and(|(col, fwd)| fwd * (axial_to_offset(u.pos).0 - col) >= -1);
            if d > standoff && !leashed {
                let goal = nearest_foe(&foe_hexes, u.pos, me);
                self.go(w, g, foe_all, i, goal, Some(standoff), orders);
            } else {
                hold(orders, u);
            }
        }
    }


    /// 按蓝方坐标给出的格子换成己方坐标（红方绕地图中心旋转 180°）。
    fn spot(w: &World, me: Faction, col: i32, row: i32) -> Axial {
        let (c, r) = (col.clamp(0, w.cols - 1), row.clamp(0, w.rows - 1));
        if me == Faction::Blue { offset_to_axial(c, r) } else { offset_to_axial(w.cols - 1 - c, w.rows - 1 - r) }
    }

    /// 警戒幕哨位（蓝方坐标）：大本营往前 PICKET_COL 列，南北两条走廊各两个。
    fn picket_spots(w: &World, me: Faction) -> Vec<Axial> {
        let hc = axial_to_offset(headquarters(w.cols, w.rows, Faction::Blue)).0;
        let c = hc + PICKET_COL;
        let rows = [PICKET_ROW_OUT, PICKET_ROW_IN, w.rows - 1 - PICKET_ROW_IN, w.rows - 1 - PICKET_ROW_OUT];
        rows.iter().map(|&r| Self::spot(w, me, c, r)).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn pickets(&mut self, w: &World, me: Faction, g: &Grid, own_cnt: &[i32], foe_cnt: &[i32], my_hq: Axial, decided: &mut [bool], orders: &mut Vec<Order>) {
        let spots = Self::picket_spots(w, me);
        let alive: std::collections::HashSet<&str> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.id.as_str()).collect();
        self.sentries.retain(|id, _| alive.contains(id.as_str()));
        let n_inf = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry).count();
        let foes: Vec<Axial> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && u.kind == UnitKind::Infantry).map(|u| u.pos).collect();
        // 残局：外面能打的没几个了、家门口也没敌人，哨兵也出去打
        let field = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry && !self.garrison.contains(&u.id) && !self.raiders.contains(&u.id) && !self.sentries.contains_key(&u.id)).count();
        let quiet = !foes.iter().any(|&f| hex_distance(f, my_hq) <= 20);
        if field < RELEASE_FREE && quiet && w.tick >= RELEASE_TICK {
            self.sentries.clear();
            return;
        }
        // 开局编组；哨兵阵亡后、哨位附近没敌人时补一个
        if n_inf >= 30 && field >= 12 && (!self.sentries_formed || w.tick % 20 == 0) {
            self.sentries_formed = true;
            for &spot in &spots {
                if self.sentries.values().any(|&p| p == spot) || foes.iter().any(|&f| hex_distance(f, spot) <= 6) {
                    continue;
                }
                let pick = (0..w.units.len()).filter(|&i| {
                    let u = &w.units[i];
                    u.faction == me && u.strength >= 50.0 && u.kind == UnitKind::Infantry && !decided[i] && !self.garrison.contains(&u.id) && !self.sentries.contains_key(&u.id) && !self.raiders.contains(&u.id) && !self.reserve.contains_key(&u.id)
                        && !foes.iter().any(|&f| hex_distance(f, u.pos) <= 4)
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
            let dmin = foes.iter().map(|&f| hex_distance(f, u.pos)).min().unwrap_or(i32::MAX);
            let near = foes.iter().filter(|&&f| hex_distance(f, u.pos) <= 4).count();
            if dmin <= 2 && near >= 2 {
                // 大股敌军贴上来：往大本营方向退一步，保持接触、继续提供视野
                let best = neighbors_for(u.pos, me).into_iter().filter_map(|b| {
                    let c = g.cell(b)?;
                    if foe_cnt[c] > 0 {
                        return None;
                    }
                    let d = foes.iter().map(|&f| hex_distance(f, b)).min().unwrap_or(99).min(6);
                    Some((d * 10 - hex_distance(b, my_hq) * 3 - own_cnt[c] * 5, b))
                }).max_by_key(|x| (x.0, key(x.1, me)));
                if let Some((_, b)) = best {
                    if foes.iter().map(|&f| hex_distance(f, b)).min().unwrap_or(99) > dmin {
                        if u.path.first() != Some(&b) || u.path.len() != 1 {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                        }
                        self.last_dest.remove(&u.id);
                        continue;
                    }
                }
                hold(orders, u);
                continue;
            }
            if u.pos == spot {
                hold(orders, u);
            } else if g.cell(spot).is_some_and(|c| foe_cnt[c] == 0) && !foes.iter().any(|&f| hex_distance(f, spot) <= 3) {
                self.go(w, g, foe_cnt, i, spot, None, orders);
            } else {
                hold(orders, u);
            }
        }
    }

    /// 回援：找出己方半场里的入侵者，派预备队（不够再就近抽主力）用战术层去打。
    #[allow(clippy::too_many_arguments)]
    fn respond(&mut self, w: &World, me: Faction, g: &Grid, own_cnt: &[i32], foe_all: &[i32], my_hq: Axial, foe_hq: Axial, decided: &mut [bool], orders: &mut Vec<Order>) {
        let n = (g.cols * g.rows) as usize;
        let (hq_c, _) = axial_to_offset(my_hq);
        let fwd = if hq_c < w.cols / 2 { 1 } else { -1 };
        let mine = |i: usize| w.units[i].faction == me && w.units[i].strength > 0.0 && !decided[i];
        let res_inf: Vec<usize> = (0..w.units.len()).filter(|&i| mine(i) && self.reserve.contains_key(&w.units[i].id)).collect();
        let res_art: Vec<usize> = (0..w.units.len()).filter(|&i| mine(i) && self.home_guns.contains_key(&w.units[i].id)).collect();
        let main_inf: Vec<usize> = (0..w.units.len()).filter(|&i| mine(i) && w.units[i].kind == UnitKind::Infantry && !self.reserve.contains_key(&w.units[i].id)).collect();
        let main_art: Vec<usize> = (0..w.units.len()).filter(|&i| mine(i) && w.units[i].kind == UnitKind::Artillery && !self.home_guns.contains_key(&w.units[i].id)).collect();
        let mut md: Vec<i32> = main_inf.iter().map(|&i| hex_distance(w.units[i].pos, my_hq)).collect();
        md.sort_unstable();
        let median_d = md.get(md.len() / 2).copied().unwrap_or(0);
        let mut acols: Vec<i32> = main_inf.iter().map(|&i| axial_to_offset(w.units[i].pos).0).collect();
        acols.sort_unstable();
        let army_col = acols.get(acols.len() / 2).copied().unwrap_or(hq_c);
        let intr: Vec<usize> = (0..w.units.len()).filter(|&k| {
            let u = &w.units[k];
            if u.faction == me || u.strength <= 0.0 {
                return false;
            }
            let d = hex_distance(u.pos, my_hq);
            let depth = fwd * (axial_to_offset(u.pos).0 - hq_c);
            let behind = fwd * (axial_to_offset(u.pos).0 - army_col) < -2 && d <= REAR_MAX;
            d <= HOME_R || depth <= HOME_DEPTH || behind || (d + REAR_GAP < median_d && d <= REAR_MAX)
        }).collect();
        if intr.is_empty() {
            // 平时：预备队在待命位置展开（同时是第二道警戒线）；炮兵在阵位上，有目标就打
            for &i in &res_inf {
                decided[i] = true;
                let post = self.reserve[&w.units[i].id];
                let u = &w.units[i];
                if u.pos == post || g.cell(post).is_some_and(|c| foe_all[c] > 0) {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, g, foe_all, i, post, None, orders);
                }
            }
            for &i in &res_art {
                decided[i] = true;
                let post = self.home_guns[&w.units[i].id];
                let u = &w.units[i];
                let tgt = (0..w.units.len()).filter(|&k| w.units[k].faction != me && w.units[k].strength > 0.0 && (2..=ARTILLERY.range).contains(&hex_distance(w.units[k].pos, u.pos))).map(|k| w.units[k].pos).min_by_key(|&e| (hex_distance(e, my_hq), key(e, me)));
                if let Some(e) = tgt {
                    if u.bombard_target != Some(e) {
                        orders.push(Order { unit: u.id.clone(), bombard: Some(e), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                } else if u.pos == post {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, g, foe_all, i, post, None, orders);
                }
            }
            return;
        }
        let mut intr_cnt = vec![0i32; n];
        let mut intr_units: HashMap<usize, Vec<usize>> = HashMap::new();
        for &k in &intr {
            let c = g.cell(w.units[k].pos).unwrap();
            intr_cnt[c] += 1;
            intr_units.entry(c).or_default().push(k);
        }
        let loose: Vec<usize> = intr.clone();
        let threat: f64 = loose.iter().map(|&k| if w.units[k].kind == UnitKind::Infantry { w.units[k].strength / 100.0 } else { 0.3 }).sum();
        let emergency = intr.iter().any(|&k| hex_distance(w.units[k].pos, my_hq) <= 2);
        let mut inf = res_inf.clone();
        let mut have: f64 = inf.iter().map(|&i| w.units[i].strength / 100.0).sum();
        let need = threat * RESPOND_RATIO;
        if have < need && !loose.is_empty() {
            let mut cand: Vec<(i32, usize)> = main_inf.iter().map(|&i| (loose.iter().map(|&k| hex_distance(w.units[k].pos, w.units[i].pos)).min().unwrap(), i)).collect();
            cand.sort_by_key(|&(d, i)| (d, key(w.units[i].pos, me)));
            for (_, i) in cand {
                if have >= need {
                    break;
                }
                inf.push(i);
                have += w.units[i].strength / 100.0;
            }
        }
        let mut art = res_art.clone();
        if emergency {
            for &i in &main_inf {
                if !inf.contains(&i) && hex_distance(w.units[i].pos, my_hq) <= EMERGENCY_R {
                    inf.push(i);
                }
            }
            for &i in &main_art {
                if hex_distance(w.units[i].pos, my_hq) <= EMERGENCY_R + 4 {
                    art.push(i);
                }
            }
        }
        self.battle(w, me, g, own_cnt, foe_all, &intr_cnt, &intr_units, inf.clone(), art.clone(), false, my_hq, foe_hq, decided, orders);
        for &i in inf.iter().chain(art.iter()) {
            decided[i] = true;
        }
    }


    /// 防守阶段：一条展开的防线（隔一格一个连）从地图北边一直排到南边；其余步兵编成三群预备队，
    /// 敌军贴近防线或钻过来就用战术层合围歼灭；炮兵排在防线后面，轰防线前面的敌军。
    #[allow(clippy::too_many_arguments)]
    fn defend(&mut self, w: &World, me: Faction, g: &Grid, own_cnt: &[i32], foe_all: &[i32], my_hq: Axial, foe_hq: Axial, decided: &mut [bool], orders: &mut Vec<Order>) {
        let n = (g.cols * g.rows) as usize;
        let hc = axial_to_offset(headquarters(w.cols, w.rows, Faction::Blue)).0;
        let lc = hc + LINE_COL;
        let slots: Vec<Axial> = (0..w.rows).filter(|r| r % 2 == 1).map(|r| Self::spot(w, me, lc, r)).collect();
        let fwd = if axial_to_offset(my_hq).0 < w.cols / 2 { 1 } else { -1 };
        let lc_mine = axial_to_offset(slots[0]).0;
        let depth = |p: Axial| fwd * (axial_to_offset(p).0 - lc_mine);
        let inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !decided[i]).collect();
        let art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !decided[i]).collect();
        let ids: std::collections::HashSet<&str> = inf.iter().map(|&i| w.units[i].id.as_str()).collect();
        self.line.retain(|id, _| ids.contains(id.as_str()));
        let foes: Vec<usize> = (0..w.units.len()).filter(|&k| w.units[k].faction != me && w.units[k].strength > 0.0).collect();
        // 防线被突破：大股敌军已经钻到防线后面、预备队不够打，就从没有敌情的地段抽防线上的连回援
        //（敌人都到身后了，守着正面没有意义）；大本营告急时附近的全部回来。突破期间不补位。
        let behind: Vec<usize> = foes.iter().copied().filter(|&k| depth(w.units[k].pos) < 0 && w.units[k].kind == UnitKind::Infantry).collect();
        let emergency = foes.iter().any(|&k| hex_distance(w.units[k].pos, my_hq) <= 3);
        let breach = !behind.is_empty();
        if breach {
            let threat: f64 = behind.iter().map(|&k| w.units[k].strength / 100.0).sum();
            let res_str: f64 = inf.iter().filter(|&&i| !self.line.contains_key(&w.units[i].id)).map(|&i| w.units[i].strength / 100.0).sum();
            let mut need = threat * RESPOND_RATIO - res_str;
            let mut cand: Vec<(i32, usize)> = inf.iter().copied()
                .filter(|&i| self.line.contains_key(&w.units[i].id))
                .filter(|&i| !foes.iter().any(|&k| depth(w.units[k].pos) >= 0 && hex_distance(w.units[k].pos, w.units[i].pos) <= QUIET_R))
                .map(|i| (behind.iter().map(|&k| hex_distance(w.units[k].pos, w.units[i].pos)).min().unwrap(), i))
                .collect();
            cand.sort_by_key(|&(d, i)| (d, key(w.units[i].pos, me)));
            for (_, i) in cand {
                let close = emergency && hex_distance(w.units[i].pos, my_hq) <= EMERGENCY_R;
                if need <= 0.0 && !close {
                    continue;
                }
                self.line.remove(&w.units[i].id);
                need -= w.units[i].strength / 100.0;
            }
        }
        // 防线收缩：附近（THREAT_R 格内）看不见也记不得敌军的地段，每 4 行只留 1 个连警戒，
        // 其余抽出来当预备队，到打仗的地段去（不让大批部队守着没人来的地方干等）
        let threat_r = THREAT_R;
        let foe_pts: Vec<Axial> = foes.iter().map(|&k| w.units[k].pos).chain(self.memory.values().filter(|(_, t)| w.tick - *t <= 40).map(|(p, _)| *p)).collect();
        let active = |s: Axial| -> bool {
            let r = axial_to_offset(s).1;
            let r_blue = if me == Faction::Blue { r } else { w.rows - 1 - r };
            r_blue % 4 == 1 || foe_pts.iter().any(|&f| hex_distance(f, s) <= threat_r)
        };
        if !breach {
            let drop: Vec<String> = self.line.iter().filter(|(_, s)| !active(**s)).map(|(id, _)| id.clone()).collect();
            for id in drop {
                self.line.remove(&id);
            }
        }
        // 补位：空着的防线格由最近的空闲步兵补上（全局最近的一对先配）
        if !breach {
            let mut open: Vec<Axial> = slots.iter().copied().filter(|s| active(*s) && !self.line.values().any(|p| p == s)).collect();
            let mut free: Vec<usize> = inf.iter().copied().filter(|&i| !self.line.contains_key(&w.units[i].id) && w.units[i].strength >= 40.0).collect();
            // 正被敌人压着的格子先不补（送上去会被各个击破）
            open.retain(|&s| !foes.iter().any(|&k| hex_distance(w.units[k].pos, s) <= 1));
            let busy = |i: usize| foes.iter().any(|&k| hex_distance(w.units[k].pos, w.units[i].pos) <= 2);
            free.retain(|&i| !busy(i));
            // 保留足够的预备队：防线最多占步兵的 LINE_MAX_SHARE
            let cap = (inf.len() * LINE_MAX_PCT / 100).saturating_sub(self.line.len());
            let mut added = 0;
            while !open.is_empty() && !free.is_empty() && added < cap {
                let mut best = (i32::MAX, 0, 0);
                for (a, &s) in open.iter().enumerate() {
                    for (b, &i) in free.iter().enumerate() {
                        let d = hex_distance(s, w.units[i].pos);
                        if d < best.0 {
                            best = (d, a, b);
                        }
                    }
                }
                let s = open.swap_remove(best.1);
                let i = free.swap_remove(best.2);
                self.line.insert(w.units[i].id.clone(), s);
                added += 1;
            }
        }
        // 防线上的连：到位后原地展开固守；防线格被敌人占了就夺回来。
        // 贴着敌军、自己没挨打的防线连交给战术层：凑够方向就原地出击（不离开防线格）
        let mut line_strikers: Vec<usize> = Vec::new();
        for &i in &inf {
            let Some(&slot) = self.line.get(&w.units[i].id) else { continue };
            decided[i] = true;
            let u = &w.units[i];
            let sc = g.cell(slot).unwrap();
            if u.pos == slot {
                let adj = slot.neighbors().iter().any(|&b| g.cell(b).is_some_and(|c| foe_all[c] > 0));
                if adj {
                    decided[i] = false;
                    self.anchor[i] = true;
                    line_strikers.push(i);
                    continue;
                }
                hold(orders, u);
                self.last_dest.remove(&u.id);
            } else if foe_all[sc] > 0 {
                if hex_distance(u.pos, slot) == 1 {
                    if u.path.first() != Some(&slot) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![slot]), ..Default::default() });
                    }
                } else {
                    self.go(w, g, foe_all, i, slot, Some(1), orders);
                }
            } else {
                self.go(w, g, foe_all, i, slot, None, orders);
            }
        }
        // 敌军摸到防线跟前（防线前 LINE_ZONE 列以内）或已经钻到防线后面：预备队去打
        let mut t_cnt = vec![0i32; n];
        let mut t_units: HashMap<usize, Vec<usize>> = HashMap::new();
        for &k in &foes {
            if depth(w.units[k].pos) <= LINE_ZONE {
                let c = g.cell(w.units[k].pos).unwrap();
                t_cnt[c] += 1;
                t_units.entry(c).or_default().push(k);
            }
        }
        // 增援防线格：被两个以上敌连贴着、或守军打残了的防线格，就近派预备队进去和守军叠在一起
        //（近战只打格里最强的那个连，叠两三个连这一格就多扛两三倍时间，还共用挖好的工事、反击也更多）
        if !self.probe {
            let mut need: Vec<(i32, Axial, usize)> = Vec::new();
            for &i in &inf {
                let Some(&slot) = self.line.get(&w.units[i].id) else { continue };
                if w.units[i].pos != slot {
                    continue;
                }
                let adj = slot.neighbors().iter().filter(|&&b| g.cell(b).is_some_and(|c| foe_all[c] > 0)).count() as i32;
                let adj_units: i32 = slot.neighbors().iter().filter_map(|&b| g.cell(b)).map(|c| foe_all[c]).sum();
                let weak = w.units[i].strength < REINFORCE_STR;
                if adj >= 2 || (adj >= 1 && weak) || adj_units >= 2 {
                    let c = g.cell(slot).unwrap();
                    let want = if adj >= 3 || weak { REINFORCE_MAX } else { REINFORCE_MAX - 1 };
                    if own_cnt[c] < want + 1 {
                        need.push((adj * 10 + if weak { 15 } else { 0 }, slot, (want + 1 - own_cnt[c]) as usize));
                    }
                }
            }
            need.sort_by_key(|&(p, s, _)| (-p, key(s, me)));
            for (_, slot, k) in need {
                for _ in 0..k {
                    let pick = inf.iter().copied().filter(|&i| !decided[i] && !self.line.contains_key(&w.units[i].id) && w.units[i].strength >= 50.0 && hex_distance(w.units[i].pos, slot) <= REINFORCE_R)
                        .min_by_key(|&i| (hex_distance(w.units[i].pos, slot), key(w.units[i].pos, me)));
                    let Some(i) = pick else { break };
                    decided[i] = true;
                    let u = &w.units[i];
                    if u.pos == slot {
                        // 叠进来的连也原地出击（不挪窝）
                        decided[i] = false;
                        self.anchor[i] = true;
                        line_strikers.push(i);
                    } else {
                        self.go(w, g, foe_all, i, slot, None, orders);
                    }
                }
            }
        }
        let reserve: Vec<usize> = inf.iter().copied().filter(|&i| !decided[i] && !self.anchor[i]).collect();
        // 出击：防线前一直安静，预备队和大部分炮兵出去找对方（先列阵、炮火削弱，对方没挖壕就直接合围），
        // 防线和几门炮留在家里；出击部队打残了就收回来
        if self.probe && reserve.len() < PROBE_MIN {
            self.probe = false;
            self.probe_cool = w.tick + PROBE_COOL;
            self.assault = false;
        }
        if !self.probe && w.tick >= PROBE_TICK && w.tick >= self.probe_cool && w.tick - self.last_contact >= QUIET_TICKS && reserve.len() >= PROBE_MIN * 2 {
            self.probe = true;
            self.attack_start = w.tick;
            self.assault = false;
            self.home_guns.clear();
            let mut by_d: Vec<usize> = art.clone();
            by_d.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), key(w.units[i].pos, me)));
            for &i in by_d.iter().take(PROBE_HOME_GUNS) {
                self.home_guns.insert(w.units[i].id.clone(), w.units[i].pos);
            }
        }
        if self.probe && t_units.is_empty() {
            let fwd_art: Vec<usize> = art.iter().copied().filter(|&i| !self.home_guns.contains_key(&w.units[i].id)).collect();
            let mut f_cnt = vec![0i32; n];
            let mut f_units: HashMap<usize, Vec<usize>> = HashMap::new();
            for &k in &foes {
                let c = g.cell(w.units[k].pos).unwrap();
                f_cnt[c] += 1;
                f_units.entry(c).or_default().push(k);
            }
            if f_units.is_empty() {
                self.march(w, me, g, foe_all, &[], foe_hq, decided, orders);
            } else {
                self.siege(w, me, g, own_cnt, foe_all, &f_units, &reserve, &fwd_art, my_hq, foe_hq, decided, orders);
            }
            for &i in reserve.iter().chain(fwd_art.iter()) {
                decided[i] = true;
            }
        } else if !t_units.is_empty() {
            self.last_contact = w.tick;
            let mut force = reserve.clone();
            force.extend(line_strikers.iter().copied());
            self.battle(w, me, g, own_cnt, foe_all, &t_cnt, &t_units, force, Vec::new(), false, my_hq, foe_hq, decided, orders);
        } else {
            // 平时：三群预备队在防线后面待命
            let centers: Vec<i32> = vec![w.rows / 2 - 4, w.rows / 2 + 4];
            let mut posts: Vec<Axial> = Vec::new();
            for dr in [0, -2, 2, -4, 4, -6, 6, -8, 8, -10, 10, -12, 12] {
                for &cr in &centers {
                    for dc in [RES_BACK, RES_BACK + 2] {
                        posts.push(Self::spot(w, me, lc - dc, cr + dr));
                    }
                }
            }
            let mut left: Vec<usize> = reserve.clone();
            left.sort_by_key(|&i| (w.units[i].id.clone(),));
            for p in posts {
                if left.is_empty() {
                    break;
                }
                let k = (0..left.len()).min_by_key(|&k| (hex_distance(w.units[left[k]].pos, p), k)).unwrap();
                let i = left.swap_remove(k);
                let u = &w.units[i];
                if u.pos == p {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, g, foe_all, i, p, None, orders);
                }
            }
        }
        for &i in &reserve {
            decided[i] = true;
        }
        for &i in &line_strikers {
            if !decided[i] {
                decided[i] = true;
                hold(orders, &w.units[i]);
                self.last_dest.remove(&w.units[i].id);
            }
        }
        // 炮兵：防线前 GUN_ZONE 列以内的敌军都打；没有就回防线后面的炮位
        let mut a_cnt = vec![0i32; n];
        let mut a_units: HashMap<usize, Vec<usize>> = HashMap::new();
        for &k in &foes {
            if depth(w.units[k].pos) <= GUN_ZONE || (w.units[k].kind == UnitKind::Artillery && depth(w.units[k].pos) <= GUN_ZONE + 6) {
                let c = g.cell(w.units[k].pos).unwrap();
                a_cnt[c] += 1;
                a_units.entry(c).or_default().push(k);
            }
        }
        let art: Vec<usize> = art.into_iter().filter(|&i| !decided[i]).collect();
        if !a_units.is_empty() {
            self.gun_leash = Some((lc_mine, fwd));
            self.battle(w, me, g, own_cnt, foe_all, &a_cnt, &a_units, Vec::new(), art.clone(), false, my_hq, foe_hq, decided, orders);
            self.gun_leash = None;
        } else {
            // 几门炮留在大本营前面（够得着大本营一圈，专打摸进来的偷袭部队），其余紧贴防线后面排开：
            // 射程能盖住防线前 9 格，对方架炮轰防线就进了我方炮兵（已经挖了壕）的射程
            let span = GUN_SPAN;
            let home_n = (art.len() / HOME_BAT_PER).min(3);
            let k = (art.len() - home_n).max(1) as i32;
            let gb = GUN_BACK;
            let mut posts: Vec<Axial> = (0..k).map(|j| {
                // 集中：炮群排在防线中段后面两列交错（炮慢，开局就放在敌人最可能来的中路，射程盖住大半个正面；
                // 沿整条防线摆开的话，对方集中十几门炮只够得着我两三门，被一门门敲掉，两翼的炮还会被迂回部队摸掉）
                let r = w.rows / 2 - span + 2 * span * j / (k - 1).max(1);
                Self::spot(w, me, lc - gb - 2 * (j % 2), r)
            }).collect();
            let mid = w.rows / 2;
            for d in [-2, 2, -6, 6, -10, 10].iter().take(home_n) {
                posts.push(Self::spot(w, me, hc + HOME_BAT_COL, mid + d));
            }
            let mut left = art.clone();
            while let Some(p) = posts.pop() {
                if left.is_empty() {
                    break;
                }
                let k = (0..left.len()).min_by_key(|&k| (hex_distance(w.units[left[k]].pos, p), k)).unwrap();
                let i = left.swap_remove(k);
                let u = &w.units[i];
                if u.pos == p {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, g, foe_all, i, p, None, orders);
                }
            }
        }
        for &i in &art {
            decided[i] = true;
        }
    }


    /// 围攻（出击部队）：步兵在对方步兵 SCREEN_D 格外排开展开（对方直射和反扑够不着，又挡在炮兵前面），
    /// 炮兵开到最大射程上轰对方前沿：每门炮尽量打不同的格子（一格只要挨炮，工事每回合就掉 3，
    /// 分散开火能同时把一长段壕沟轰平），优先打炮兵和扎堆的格子。对方冲出来（没展开的步兵贴近）就地合围。
    #[allow(clippy::too_many_arguments)]
    fn siege(&mut self, w: &World, me: Faction, g: &Grid, own_cnt: &[i32], foe_all: &[i32], foe_units: &HashMap<usize, Vec<usize>>, inf: &[usize], art: &[usize], my_hq: Axial, foe_hq: Axial, decided: &mut [bool], orders: &mut Vec<Order>) {
        let n = (g.cols * g.rows) as usize;
        let mut cells: Vec<usize> = foe_units.keys().copied().collect();
        cells.sort_unstable_by_key(|&c| if me == Faction::Blue { c as i64 } else { -(c as i64) });
        let foe_inf_cells: Vec<Axial> = cells.iter().filter(|c| foe_units[c].iter().any(|&k| w.units[k].kind == UnitKind::Infantry)).map(|&c| w.units[foe_units[&c][0]].pos).collect();
        let einf = bfs(g, foe_inf_cells.iter().copied());
        let ed = |a: Axial| g.cell(a).map(|c| einf[c]).unwrap_or(i32::MAX);
        // 对方出击：没展开的敌步兵摸到出击部队 4 格内
        let mut s_cnt = vec![0i32; n];
        let mut s_units: HashMap<usize, Vec<usize>> = HashMap::new();
        for &c in &cells {
            let v: Vec<usize> = foe_units[&c].iter().copied().filter(|&k| {
                let u = &w.units[k];
                u.kind == UnitKind::Infantry && !u.deployed() && inf.iter().chain(art.iter()).any(|&i| hex_distance(w.units[i].pos, u.pos) <= 4)
            }).collect();
            if !v.is_empty() {
                s_cnt[c] = v.len() as i32;
                s_units.insert(c, v);
            }
        }
        if !s_units.is_empty() {
            self.battle(w, me, g, own_cnt, foe_all, &s_cnt, &s_units, inf.to_vec(), Vec::new(), false, my_hq, foe_hq, decided, orders);
        } else {
            let mut taken = vec![false; n];
            let mut order: Vec<usize> = inf.to_vec();
            order.sort_by_key(|&i| (ed(w.units[i].pos), key(w.units[i].pos, me)));
            for &i in &order {
                let u = &w.units[i];
                let d = ed(u.pos);
                let c = g.cell(u.pos).unwrap();
                let crowded = own_cnt[c] > 1 && taken[c];
                if d < SCREEN_D || crowded {
                    // 太近（或扎堆）：退到 / 挪到离敌不更近的空格
                    let best = neighbors_for(u.pos, me).into_iter().filter_map(|b| {
                        let bc = g.cell(b)?;
                        if foe_all[bc] > 0 || taken[bc] || (own_cnt[bc] > 0 && b != u.pos) {
                            return None;
                        }
                        let bd = einf[bc];
                        let ok = if d < SCREEN_D { bd > d } else { bd >= SCREEN_D };
                        ok.then_some(((bd - SCREEN_D).abs(), b, bc))
                    }).min_by_key(|x| (x.0, key(x.1, me)));
                    if let Some((_, b, bc)) = best {
                        taken[bc] = true;
                        if u.path.first() != Some(&b) || u.path.len() != 1 {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                        }
                        self.last_dest.remove(&u.id);
                        continue;
                    }
                }
                if d > SCREEN_D + 1 {
                    let all: Vec<Axial> = cells.iter().map(|&c| w.units[foe_units[&c][0]].pos).collect();
                    let goal = nearest_foe(if foe_inf_cells.is_empty() { &all } else { &foe_inf_cells }, u.pos, me);
                    self.go(w, g, foe_all, i, goal, Some(SCREEN_D), orders);
                } else {
                    taken[c] = true;
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                }
            }
        }
        // 炮兵
        let mut fired = vec![0i32; n];
        let mut guns: Vec<usize> = art.to_vec();
        guns.sort_by_key(|&i| key(w.units[i].pos, me));
        for &i in &guns {
            let u = &w.units[i];
            let d = ed(u.pos);
            if d <= ART_RETREAT {
                let best = neighbors_for(u.pos, me).into_iter().filter_map(|b| {
                    let bc = g.cell(b)?;
                    (foe_all[bc] == 0 && einf[bc] > d).then_some((einf[bc], b))
                }).max_by_key(|x| (x.0, key(x.1, me)));
                if let Some((_, b)) = best {
                    if u.path.first() != Some(&b) {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
            }
            let my_atk = ARTILLERY.attack * f64::max(0.30, u.strength / ARTILLERY.max_strength) * stack_attack_efficiency(own_cnt[g.cell(u.pos).unwrap()]);
            let mut best: Option<(f64, Axial, usize)> = None;
            for &c in &cells {
                let e = w.units[foe_units[&c][0]].pos;
                let dd = hex_distance(u.pos, e);
                if !(2..=ARTILLERY.range).contains(&dd) {
                    continue;
                }
                let mut dmg = 0.0;
                let mut gun = false;
                let mut lvl = 0;
                for &k in &foe_units[&c] {
                    let t = &w.units[k];
                    let spread = if t.deployed() { DEPLOYED_ART_FACTOR } else { 1.0 };
                    dmg += casualties(my_atk, tpl(t.kind).defense * ratio(t)) * entrench_factor_art(t.entrench) * spread;
                    gun |= t.kind == UnitKind::Artillery;
                    lvl = lvl.max(t.entrench);
                }
                // 残血的优先（打死才算数：兵力优势够了就能转入总攻）
                let weakest = foe_units[&c].iter().map(|&k| w.units[k].strength / tpl(w.units[k].kind).max_strength).fold(1.0, f64::min);
                let mut sc = dmg * if gun { 2.5 } else { 1.0 } * (1.0 + (1.0 - weakest) * SIEGE_FOCUS);
                // 分散开火拆壕：还没人打的有壕格子加分，已经有人打的递减
                if lvl >= 30 && fired[c] == 0 {
                    sc *= 1.0 + lvl as f64 / 120.0;
                }
                sc /= 1.0 + fired[c] as f64 * 0.5;
                if best.is_none_or(|b| sc > b.0) {
                    best = Some((sc, e, c));
                }
            }
            if let Some((_, e, c)) = best {
                fired[c] += 1;
                if u.bombard_target != Some(e) {
                    orders.push(Order { unit: u.id.clone(), bombard: Some(e), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
                continue;
            }
            // 够不着：开到离最近敌军 ARTILLERY.range - 1 格处（不超过步兵屏护）
            if let Some(&goal) = cells.iter().map(|&c| w.units[foe_units[&c][0]].pos).collect::<Vec<_>>().iter().min_by_key(|&&e| (hex_distance(e, u.pos), key(e, me))) {
                self.go(w, g, foe_all, i, goal, Some(ARTILLERY.range - 1), orders);
            } else {
                hold(orders, u);
            }
        }
    }

    /// 一个敌人都看不见时的行军：有记忆就去最近见过敌军的地方，否则保持横向队形向敌方大本营推进；
    /// 冒头的连等主力、步兵不甩开炮兵；接近大本营所在列后直扑大本营。
    #[allow(clippy::too_many_arguments)]
    fn march(&mut self, w: &World, me: Faction, g: &Grid, foe_cnt: &[i32], ghosts: &[Axial], foe_hq: Axial, decided: &[bool], orders: &mut Vec<Order>) {
        let (hq_col, _) = axial_to_offset(foe_hq);
        let inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry && !decided[i]).collect();
        let art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery && !decided[i]).collect();
        // 见过对方的固守阵地：主力回到己方阵地（开局位置往前 DEF_SHIFT 列）挖壕待敌
        if false {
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
        // 开局就派（规则改成要守 6 小时后，越早到越好：对方回援要时间）
        let trigger = true;
        if !self.raid_formed && trigger {
            self.raid_formed = true;
            self.raid_leg_tick = w.tick;
            self.raid_since = -1;
            self.strike_since = -1;
            self.raid_dead = -1;
            if self.no_raid {
                return;
            }
            // 北边还是南边：红蓝互为镜像（蓝走北、红走南，各自都是“左手边”）
            let lane = RAID_LANE;
            self.raid_lane = if fwd == 1 { lane } else { w.rows - 1 - lane };
            let lane_row = self.raid_lane;
            let mut want = (inf.len() / RAID_SHARE.max(1)).clamp(RAID_MIN, RAID_MAX);
            if self.reraid {
                want = want.max(6);
            }
            if inf.len() >= want * 5 || self.reraid {
                let foes: Vec<Axial> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).map(|u| u.pos).collect();
                let busy = |p: Axial| foes.iter().any(|&f| hex_distance(f, p) <= 3);
                let mut cand: Vec<usize> = inf.iter().copied().filter(|&i| !self.garrison.contains(&w.units[i].id) && !self.sentries.contains_key(&w.units[i].id) && !self.reserve.contains_key(&w.units[i].id) && !busy(w.units[i].pos) && w.units[i].strength >= 60.0).collect();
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
            if self.raid_formed && !self.no_raid && !self.raid_given_up {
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
        let stage = offset_to_axial((hq_col + fwd * 2).clamp(0, w.cols - 1), (hq_row + side * (RAID_STAGE)).clamp(0, w.rows - 1));
        let legs = vec![offset_to_axial(self.raid_l0, lane_row), offset_to_axial((hq_col + fwd * (RAID_L1_OFF)).clamp(0, w.cols - 1), lane_row), stage];
        let members: Vec<usize> = inf.iter().copied().filter(|&i| self.raiders.contains(&w.units[i].id)).collect();
        let free = |b: Axial| g.cell(b).is_some_and(|c| foe_cnt[c] == 0);
        // 对方大本营是硬骨头（周围一圈守军、或一大群炮罩着集结点）：不去送，原路撤回来当预备队，以后也不再派
        if !self.raid_return && (self.raid_leg as usize) + 1 >= legs.len() {
            let guns = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && u.kind == UnitKind::Artillery && hex_distance(u.pos, stage) <= ARTILLERY.range + 1).count();
            let guards = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && u.kind == UnitKind::Infantry && hex_distance(u.pos, foe_hq) <= 1).count();
            if guns >= RAID_ABORT_GUNS || guards >= RAID_ABORT_GUARDS {
                self.raid_return = true;
                self.raid_given_up = true;
            }
        }
        if self.raid_return {
            let back = [offset_to_axial((hq_col + fwd * RAID_L1_OFF).clamp(0, w.cols - 1), lane_row), offset_to_axial(self.raid_l0, lane_row), offset_to_axial((w.cols / 2 - fwd * 12).clamp(0, w.cols - 1), lane_row)];
            let mut k = 0;
            // 走到哪一段了：离己方最近的那个航点之前的都算走过
            while k < back.len() - 1 && members.iter().any(|&i| fwd * (axial_to_offset(w.units[i].pos).0 - axial_to_offset(back[k]).0) <= 2) {
                k += 1;
            }
            let home_side = members.iter().all(|&i| fwd * (axial_to_offset(w.units[i].pos).0 - w.cols / 2) < -6);
            if home_side || members.is_empty() {
                self.raiders.clear();
                return;
            }
            let goal = back[k];
            let field = sneak_field(g, foe_cnt, goal);
            for &i in &members {
                decided[i] = true;
                let u = &w.units[i];
                self.last_dest.remove(&u.id);
                let path = descend(g, &field, foe_cnt, u.pos, 8, me);
                if path.is_empty() {
                    hold(orders, u);
                } else if u.path.first() != path.first() || u.path.len() < 3 {
                    orders.push(Order { unit: u.id.clone(), path: Some(path), ..Default::default() });
                }
            }
            return;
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
                self.raid_leg_tick = w.tick;
            } else if w.tick - self.raid_leg_tick > RAID_STUCK {
                // 被对方防线堵在半路（走廊被展开的连封住）：不在那里干等，解散回来当预备队，也不再派
                self.raiders.clear();
                self.raid_given_up = true;
                return;
            }
        }
        if (self.raid_leg as usize) < legs.len() {
            let goal = legs[self.raid_leg as usize];
            let lag = members.iter().map(|&i| hex_distance(w.units[i].pos, goal)).max().unwrap_or(0);
            // 赶路时绕开看得见的敌军（贴着敌人走会被拖进近战，迎面撞上对方的迂回部队两边都走不动）
            let field = sneak_field(g, foe_cnt, goal);
            let mut claimed = vec![false; (g.cols * g.rows) as usize];
            for &i in &members {
                decided[i] = true;
                let u = &w.units[i];
                let d = hex_distance(u.pos, goal);
                if (d > 4 && d + 4 < lag) || d <= 1 {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                    continue;
                }
                let path = descend_spread(g, &field, foe_cnt, u.pos, 8, me, &mut claimed);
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
        if false && !self.raid_hunt && (ringed || w.tick - self.strike_since > RAID_STRIKE_MAX) {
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
        if self.astar.budget == 0 && !u.path.is_empty() {
            return;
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

/// 同 `descend`，但每一步尽量不和别的队员走进同一格（第一步互相错开，免得整队挤成一摞挨打）。
fn descend_spread(g: &Grid, field: &[i32], foe_cnt: &[i32], from: Axial, steps: usize, me: Faction, claimed: &mut [bool]) -> Vec<Axial> {
    let mut path = Vec::new();
    let mut cur = from;
    for s in 0..steps {
        let here = g.cell(cur).map(|c| field[c]).unwrap_or(i32::MAX);
        let next = cur.neighbors().into_iter().filter_map(|b| g.cell(b).filter(|&c| foe_cnt[c] == 0 && field[c] < here.saturating_add(if s == 0 { 12 } else { 0 })).map(|c| (field[c] + if claimed[c] { 25 } else { 0 }, b, c))).min_by_key(|x| (x.0, key(x.1, me)));
        match next {
            Some((_, b, c)) => {
                if s == 0 {
                    claimed[c] = true;
                }
                path.push(b);
                cur = b;
            }
            None => break,
        }
    }
    path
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

/// 平手时的排序键：红方用旋转 180° 后的坐标，红蓝两边的决策互为镜像。
fn key(a: Axial, me: Faction) -> (i32, i32) {
    if me == Faction::Blue { (a.q, a.r) } else { (-a.q, -a.r) }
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
    /// 本回合所有寻路共用的扩展预算（防止个别回合一大批连同时寻不到路、把单回合耗时顶上去）。
    budget: usize,
    flip: bool,
    g: Vec<i32>,
    from: Vec<i32>,
    stamp: Vec<u32>,
    epoch: u32,
}

impl AStar {
    fn begin_turn(&mut self, grid: &Grid, own_cnt: &[i32], foe_cnt: &[i32], expansion_limit: usize, flip: bool) {
        self.expansion_limit = expansion_limit;
        self.budget = TURN_PATH_BUDGET;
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
        let limit = self.expansion_limit.min(self.budget);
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
            if expanded > limit {
                if limit < MAX_PATH_EXPANSIONS {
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
        self.budget = self.budget.saturating_sub(expanded);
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
