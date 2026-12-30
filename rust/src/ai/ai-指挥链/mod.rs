//! ai-指挥链（DeepSeek-V4.1-Flash）：**编队整编派**，独立实现（不复用其它 ai 的代码）。
//!
//! 编制（100 对 100 时：80 步兵 + 20 炮兵）：
//! - **守备营**（8 连）：大本营 2 连叠守 + 6 邻格各 1 连成「刺猬环」，全部停着挖壕。
//! - **步兵旅**（约 32 连，隔行一个连）：守在 `hq_col + fwd*16` 列的偶数行上，
//!   停满 4 回合自动展开形成控制区；中间空格同时在两侧控制区里，敌军挪一格要 12 点进度。
//! - **预备营**（余下步兵）：待命在战线后，补线、侧击贴线之敌、回援大本营。
//! - **师属炮兵群**（20 门）：在战线后错列一格一炮，逐门核算杀伤（炮击覆盖整格、优先敌炮兵），
//!   敌情远（最近可见敌军离战线 ≥6 列）时炮群前出到战线后 4 列，敌情近时退回 8 列。
//! - 情报（迷雾记忆）保留 60 回合；只用 `plan()` 拿到的迷雾局面。
//! - 指挥链骨架在 `chain.rs`：编制表是唯一记录，调动只能由共同上级做，Policy 只能由直属上级下，
//!   给连下命令必须凭直属编队领到的指挥权——从代码上杜绝越级指挥。

mod chain;

use crate::engine::*;
use chain::{Co, Fid, Org, Orders};
use std::collections::HashMap;

pub const ID: &str = "ai-指挥链";
/// 写这个 AI 的模型。
pub const MODEL: &str = "DeepSeek-V4.1-Flash";
pub const NAME: &str = "ai-指挥链（DeepSeek-V4.1-Flash）";

/// 战线在大本营前方多少列。
const LINE_AHEAD: i32 = 16;
/// 炮兵营护卫连数（师从预备营抽调，编进炮兵群名下）
const GUARD_N: usize = 4;
/// 开局组建时师就给炮兵群配满护卫连（离炮群最近的连），不等预备营有人再补（预备营整局常是空的，炮被摸掉一多半）
const GUARD_AT_START: bool = true;
/// 清剿线后之敌：敌步兵越过一线、待在某团防区后面 → 师令该团清剿，团令各营从第二线抽最多 MOP_N 个没交战的连去打
const MOP_N: usize = 1;
/// 迟滞敌军：团令各营再从第二线抽最多 DELAY_N 个连，挡在越线敌连和我方炮阵地 / 大本营之间（离敌 2 格展开固守，用控制区拖慢它）
const DELAY_N: usize = 2;
/// 炮位离一线几列：有敌炮可打时前出到 GUN_BACK_FWD 列，否则退到 GUN_BACK_REAR 列
const GUN_BACK_FWD: i32 = 6;
const GUN_BACK_REAR: i32 = 6;
/// 团属炮：开局把前 12 门炮（按行从北到南）编给四个团、每团 3 门，由团指挥，站在本团防区中段后方；其余归炮兵群
const REG_GUNS: bool = false;
/// 盯人：师把贴近我方一线（线前 0..=MARK_AHEAD 列）的敌连按行分给负责那段的团，团再分给离它最近的营；
/// 营只盯分给自己的敌连：本营 MARK_R 格内至少 MARK_MIN 个连、兵力 ≥ 敌方局部兵力 × MARK_ODDS 时，派最多 MARK_MAX 个连多面围歼
const MARK: bool = true;
const MARK_AHEAD: i32 = 3;
const MARK_R: i32 = 3;
const MARK_MIN: usize = 2;
const MARK_ODDS: f64 = 1.5;
const MARK_MAX: usize = 4;
/// 盯人和守线分工：一线哨位上的连只打贴脸的、盯给本营的敌连（不离开哨位去别处围，免得开口子让敌渗透），第二线的连才在 MARK_R 格内机动去围
const MARK_FRONT_ADJ_ONLY: bool = true;
/// 富余兵力突击：看得见没人护的敌炮时，师把第二线周围安静的连调给反炮兵突击营（补到 STRIKE_N），
/// 连续 SURPLUS_RETURN 回合没目标就调回预备营（再去补空哨位）；开了它整编就不再从预备营给突击营补人
const SURPLUS: bool = true;
const SURPLUS_RETURN: i32 = 24;
const SURPLUS_QUIET: i32 = 4;
/// 富余兵力突击给第二线留底：每个营第二线至少留 SURPLUS_KEEP 个连不抽；SURPLUS_WIDE_ONLY 时只在师判明「展开两翼」后才抽
const SURPLUS_KEEP: usize = 2;
const SURPLUS_WIDE_ONLY: bool = true;
/// 护卫连追击范围：离护卫连 GUARD_REACH 格内、且离它自己或某门炮 GUARD_GUN_R 格内的敌兵才去打
const GUARD_REACH: i32 = 10;
const GUARD_GUN_R: i32 = 5;
/// 固定炮位：每门炮开局分一个固定的行位（按开局顺序），死了的炮把位置空着，其余的炮不跟着重排行军（行军中不吃工事、最容易被摸）
const FIX_GUN_SLOT: bool = true;
/// 护卫连守炮线两端：第 k 个护卫连轮流配给最北 / 最南的炮（Claude 从中翼进来，正对炮线两端）
const GUARD_ENDS: bool = true;
/// 【会诊 1】反炮兵突击按定额波次（只在展开两翼时）：一波 WAVE_N0 连、波内不补员；波满 WAVE_TICKS 回合 / 连续 WAVE_IDLE 回合没目标 /
/// 损失 ≥ 出发兵力 WAVE_LOSS 或死 WAVE_DEAD 连就收兵归建。收兵时端炮 < 2 门 → 冷却 WAVE_COOL 回合、下一波仍 WAVE_N0；
/// 端炮 ≥2 门且每门代价 ≤ WAVE_COST → 下一波扩到 STRIKE_N。展开两翼时整编不再从预备营给突击营补人。每个敌炮格最多 WAVE_PER_TGT 连、从不同邻格上
const WAVE: bool = false;
const WAVE_N0: usize = 4;
const WAVE_TICKS: i32 = 48;
const WAVE_IDLE: i32 = 12;
const WAVE_LOSS: f64 = 0.35;
const WAVE_DEAD: usize = 2;
const WAVE_COOL: i32 = 144;
const WAVE_COST: f64 = 100.0;
const WAVE_PER_TGT: usize = 2;
/// 【会诊 2】展开两翼时团级突击只做浅反击：首次接敌 RA_WAIT 回合后、兵力比 ≥ RA_RATIO、只打线前 RA_DEPTH 列内、最长 RA_TICKS 回合；
/// 本团防区有敌步兵到我方活炮 5 格内就收兵
const RA_SHALLOW: bool = true;
const RA_WAIT: i32 = 24;
const RA_RATIO: f64 = 1.8;
const RA_DEPTH: i32 = 4;
const RA_TICKS: i32 = 36;
/// 【会诊 3】护卫连只追离某门活炮 GUARD_GUN_R 格内的敌兵（不再因为「离护卫自己近」就追到线前）
const GUARD_NEAR_GUN: bool = false;
/// 【会诊 4】迟滞优先拦摸炮通路：每个团的第一个迟滞连优先挡「已越线且离我方活炮 ≤5 格」的敌连
const DELAY_PRIO: bool = true;
/// 【会诊二 1】突击营端炮账：师记突击营累计自损 L 和端炮当量 G（突击连贴着的敌炮掉的兵力 ×5）；
/// L > LEDGER_B + G 就把突击营转「预备」、连调回预备营，暂停 LEDGER_PAUSE 回合（期间 2.8 段不抽兵、整编不补员）；
/// 暂停结束清账，下一轮额度 LEDGER_B2。只在展开两翼时记账。LEDGER_PAUSE = 0 表示永久停
const LEDGER: bool = true;
const LEDGER_B: f64 = 400.0;
const LEDGER_B2: f64 = 200.0;
const LEDGER_PAUSE: i32 = 240;
/// 突击连分格进场：同一敌炮的进攻邻格不重复（原来绑在 WAVE 上）
const STRIKE_SPREAD: bool = true;
/// 【会诊二 2】逐门反炮兵：展开两翼时，炮打不到全群反炮兵目标、本来要打步兵，但射程内有（还没被打够的）敌炮 → 改打那门炮；
/// 步兵目标是 hot / 突破口 / 大本营 13 格内威胁的照打步兵
const PER_GUN_CB: bool = true;
/// 反炮兵目标的粘滞加分（原 1000：粘在只有 1 门炮够得着的目标上，别的炮全去打步兵）
const ART_STICK: f64 = 15.0;
/// 【会诊二 3】炮不叠格：撤退防叠（GUN_RETREAT_SPREAD）+ 叠格的炮不享受「炮位 2 格内不挪窝」
const GUN_UNSTACK: bool = false;
/// 【会诊二 4】收官按状态：END_TICK 回合后、敌全军 ≤ END_FOE 连、我大本营 20 格内连续 END_QUIET 回合无敌 → 提前总攻
const END_EARLY: bool = true;
const END_TICK: i32 = 600;
const END_FOE: usize = 3;
const END_QUIET: i32 = 96;
/// 总攻时非守备步兵 < 6 连 → 守备营外环也出，大本营留 3 连
const END_GUARD: bool = true;
/// 反炮兵突击营也打孤立的敌残兵（格里最强的敌连兵力 < STRIKE_WEAK、身边没有别的敌格）；0 = 只打敌炮
const STRIKE_WEAK: f64 = 0.0;
/// 富余兵力突击只为离我方哨位 SURPLUS_REACH 格内的目标抽兵（别追太深）
const SURPLUS_REACH: i32 = 14;
/// 富余兵力突击按团均匀抽：每个团最多抽 SURPLUS_PER_REG 个连（0 = 不限），免得在同一段连抽出一大块空当
const SURPLUS_PER_REG: usize = 2;
/// 清剿 / 盯人按「实际前沿」算：全线纵深防御时一线哨位后撤 2 列，越线判断和盯人范围跟着后移
const EFF_LINE: bool = false;
/// 炮撤退时不挤进已有己方部队 / 本回合别的炮选过的格（一格叠几门会被一锅端）
const GUN_RETREAT_SPREAD: bool = false || GUN_UNSTACK;
/// 护卫连站在所护那门炮靠前线一侧几格
const GUARD_AHEAD: i32 = 2;
/// 反炮兵突击营的连数
const STRIKE_N: usize = 8;
/// 突击营出击的最远距离（格）
const STRIKE_R: i32 = 14;
/// 敌炮身边几格内有敌步兵就算有人护着、不去碰
const ESCORT_R: i32 = 2;
/// 抽调突击营：某团正面我方兵力至少是敌方几倍，师才在那里抽调突击营
const ASSAULT_RATIO: f64 = 1.5;
/// 突击营一次出击最长持续回合
const ASSAULT_TICKS: i32 = 48;
/// 突击营抽调的连数（一半预备营、一半各营走得开的哨位连）
const ASSAULT_N: usize = 8;
/// 围歼残兵：敌格周围至少几个我方连贴着才一起打
const GANG_MIN: i32 = 2;
/// 围歼残兵：敌连兵力低于多少才算残
const GANG_LEAD: f64 = 80.0;
/// 邻营收拢接防：最远从几格外的安静哨位调人
const COVER_R: i32 = 6;
/// 大本营警戒半径。
const HQ_ALERT: i32 = 18;
/// 情报保留回合数。
const INTEL_TTL: i32 = 60;
/// 总攻：最早第几回合、看得见的敌军不超过几个连、我方总兵力 ≥ 敌方几倍。
/// 原来还要求我方总兵力 ≥1100，残局永远达不到，赢面局全拖成平局。
const ALLOUT_TICK: i32 = 1000;
/// 残局收尾：单局上限 7 天（`MATCH_MAX_TICKS` = 2688 回合），到了算平局。
/// 最后 END_LATE 回合内兵力明显占优就去收尾（搜残敌 / 占敌方大本营守 96 回合），别守着不动。
const END_LATE: i32 = 288;
const END_LATE_ODDS: f64 = 2.0;
const ALLOUT_FOE_MAX: usize = 5;
const ALLOUT_ODDS: f64 = 5.0;
/// 兵力低于编制的这个比例 → 撤出战线休整（规则里不回血，撤下来当大本营前的第二道防线）。
const REFIT_RATIO: f64 = 0.35;
/// 休整营驻地：大本营前方多少列。
const REFIT_AHEAD: i32 = 5;
/// 营里活着的步兵连少于这个数 → 解散，剩下的连编进最近的营。
const DISSOLVE_MIN: usize = 2;
/// 出击：营附近多少格内的敌军算「旁边的敌兵」；团整体没接敌时半径放大。
const SORTIE_R: i32 = 9;
const SORTIE_R_IDLE: i32 = 14;
/// 打敌炮兵时可以多追几格。
const SORTIE_R_ART: i32 = 12;
/// 附近我方步兵兵力 ≥ 敌方的这个倍数 → 出击围歼。
const SORTIE_ODDS: f64 = 1.6;
/// 炮兵稳固时，每营最多派几个连去收拾正挨我方炮击的敌军。
const FOLLOW_UP_MAX: usize = 2;
/// 集火：别的炮已经在打的格子，打分乘这个倍数。
const FOCUS_MULT: f64 = 1.25;
/// 出击连的最低兵力比例（太弱的留在线上）。
const SORTIE_MIN_RATIO: f64 = 0.5;
/// 出击最多打到战线前方多少列（再远进了敌方炮火圈）。
const SORTIE_DEPTH: i32 = 11;
/// 团里一大半没接敌时自动找敌人：最远找到战线前方多少列。
const HUNT_DEPTH: i32 = 0;
/// 自动找敌时至少留在哨位上的比例。
const HOLD_MIN: f64 = 0.5;
/// 开局两道防线铺宽到大本营行 ±WIDE_HALF（防敌全宽压上包两翼）。
/// 师部敌情判断：JUDGE_TICK 回合前，线前 RUSH_COLS 列内看到的敌兵力到 RUSH_MASS → 判敌全军急冲中路，
/// 收拢中路：只留 ±NARROW_HALF 行的哨位，两翼的连撤回预备营做反冲击；到 JUDGE_TICK 没看到急冲 → 保持宽正面
const JUDGE_TICK: i32 = 52;
const RUSH_COLS: i32 = 10;
const RUSH_MASS: f64 = 3000.0;
const WIDE_HALF: i32 = 18;
const NARROW_HALF: i32 = 6;
/// 团级突击：本团每个营最多拿出几个连（师另可拨预备营 ASSAULT_N/2 连加强）
const REG_PER_BAT: usize = 2;

fn casualties(atk: f64, def: f64) -> f64 {
    if atk <= 0.0 {
        return 0.0;
    }
    let raw = if atk <= def {
        f64::max(1.5, atk * 0.14)
    } else {
        f64::max(1.5, def * 0.14 + (atk - def) * 0.38)
    };
    raw * LETHALITY_FACTOR
}

/// 反炮兵突击营的目标：身边 ESCORT_R 格内没有敌步兵护着的敌炮格；STRIKE_WEAK > 0 时也算孤立的敌残兵格
fn strike_targets(w: &World, g: Grid, foe_cells: &[usize], foe_units: &HashMap<usize, Vec<usize>>, foe_cnt: &[i32]) -> Vec<Axial> {
    foe_cells
        .iter()
        .copied()
        .filter(|ec| {
            let p = g.pos(*ec);
            let art = foe_units[ec].iter().any(|&k| w.units[k].kind == UnitKind::Artillery)
                && !foe_cells.iter().any(|oc| hex_distance(g.pos(*oc), p) <= ESCORT_R && foe_units[oc].iter().any(|&k| foot(w.units[k].kind)));
            let lead = foe_units[ec].iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max);
            let alone = !p.neighbors().iter().any(|&nb| g.cell(nb).is_some_and(|c| foe_cnt[c] > 0));
            art || (STRIKE_WEAK > 0.0 && lead < STRIKE_WEAK && alone)
        })
        .map(|ec| g.pos(ec))
        .collect()
}

fn ratio(u: &Unit) -> f64 {
    (u.strength / tpl(u.kind).max_strength).max(0.25)
}

/// 真正听指挥的战斗连：运输队由引擎自动调度、溃退中的连也由引擎接管，两者都不算兵力、不算堆叠、不当威胁。
fn live_in(w: &World, f: Faction, u: &Unit) -> bool {
    u.faction == f && u.strength > 0.0 && is_combat(u.kind) && !w.is_routing(&u.id)
}

/// 步兵类（普通步兵 / 骑兵）：能近战、能直射，不能炮击。判断炮兵一律用 `== UnitKind::Artillery`。
fn foot(k: UnitKind) -> bool {
    matches!(k, UnitKind::Infantry | UnitKind::Cavalry)
}

/// 估算交换比用的「有效兵力」：补给不到一半时攻击打折（站在己方大本营或相邻格会直接补满）。
fn eff(u: &Unit) -> f64 {
    u.strength * supply_factor(u.supply, tpl(u.kind).max_supply)
}

#[derive(Clone, Copy)]
struct Grid<'t> {
    cols: i32,
    rows: i32,
    terrain: &'t Terrain,
}

/// 上坡折成步数：30～80 米算 1 步，90～100 米算 2 步（平地一步 = 6 点行军进度）。
fn climb_steps(g: Grid, a: Axial, b: Axial) -> i32 {
    (g.terrain.climb(a, b) + 3) / 6
}

impl<'t> Grid<'t> {
    fn of(w: &'t World) -> Grid<'t> {
        Grid { cols: w.cols, rows: w.rows, terrain: &w.terrain }
    }
    #[inline]
    fn cell(&self, a: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(a);
        if c < 0 || r < 0 || c >= self.cols || r >= self.rows {
            None
        } else {
            Some((r * self.cols + c) as usize)
        }
    }
    #[inline]
    fn pos(&self, i: usize) -> Axial {
        offset_to_axial((i % self.cols as usize) as i32, (i / self.cols as usize) as i32)
    }
}

/// 反向 Dijkstra：从 goal 出发算到全图的步数（敌方占格不可通行；踏入敌方控制区算两步）。
fn build_field(g: Grid, goal: Axial, foe_cnt: &[i32], zoc: &[bool], threat: &[i32]) -> Vec<i32> {
    let n = (g.cols * g.rows) as usize;
    let mut dist = vec![i32::MAX; n];
    let Some(start) = g.cell(goal) else { return dist };
    dist[start] = 0;
    // 平地上进入同一格的代价与来向无关，第一次入队已得到最短距离；有坡时可能再改短，旧的出队时跳过。
    // 边权为 1..=6，用 7 个循环桶代替堆。
    let mut buckets: [Vec<usize>; 7] = std::array::from_fn(|_| Vec::new());
    buckets[0].push(start);
    let mut pending = 1;
    let mut distance = 0usize;
    while pending != 0 {
        let bucket = distance % buckets.len();
        while let Some(c) = buckets[bucket].pop() {
            pending -= 1;
            if dist[c] != distance as i32 {
                continue;
            }
            let here = g.pos(c);
            for nb in here.neighbors() {
                let Some(nc) = g.cell(nb) else { continue };
                if foe_cnt[nc] > 0 || g.terrain.cliff(nb, here) {
                    continue;
                }
                let step = 1 + usize::from(zoc[nc]) + 2 * usize::from(threat[nc] > 0) + climb_steps(g, nb, here) as usize;
                let next = distance + step;
                if next as i32 >= dist[nc] {
                    continue;
                }
                dist[nc] = next as i32;
                let next_bucket = next % buckets.len();
                buckets[next_bucket].push(nc);
                pending += 1;
            }
        }
        distance += 1;
    }
    dist
}

fn field_get<'a>(
    cache: &'a mut HashMap<usize, Vec<i32>>,
    g: Grid,
    foe_cnt: &[i32],
    zoc: &[bool],
    threat: &[i32],
    goal: Axial,
) -> &'a [i32] {
    let key = g.cell(goal).unwrap_or(usize::MAX);
    if !cache.contains_key(&key) {
        let f = build_field(g, goal, foe_cnt, zoc, threat);
        cache.insert(key, f);
    }
    cache.get(&key).unwrap()
}

/// 沿场下坡得到一条路线（不含起点，末格是 goal 或最近可达格）。
fn route(g: Grid, dist: &[i32], from: Axial) -> Vec<Axial> {
    let mut path = Vec::new();
    let Some(start) = g.cell(from) else { return path };
    let mut cur = start;
    let mut cur_d = dist[cur];
    let mut guard = 0;
    while cur_d > 0 && cur_d != i32::MAX && guard < 400 {
        guard += 1;
        let mut next: Option<(i32, i32, Axial)> = None;
        for nb in g.pos(cur).neighbors() {
            if let Some(nc) = g.cell(nb) {
                let d = dist[nc];
                let score = d.saturating_add(climb_steps(g, g.pos(cur), nb));
                if d < cur_d && !g.terrain.cliff(g.pos(cur), nb) && next.is_none_or(|(best, _, _)| score < best) {
                    next = Some((score, d, nb));
                }
            }
        }
        match next {
            Some((_, d, nb)) => {
                path.push(nb);
                cur = g.cell(nb).unwrap();
                cur_d = d;
            }
            None => break,
        }
    }
    path
}

// ---- 骑兵营（见 README「骑兵营」）
/// 截击：敌步骑离我活炮不超过几格 / 越过一线且离大本营不超过几格
const CAV_GUN_R: i32 = 8;
const CAV_HQ_R: i32 = 12;
/// 截击：几个方向贴住才一起打
const CAV_DIRS: i32 = 3;
/// 截击：骑兵离目标不超过几格（满速 1 格 / 回合）才去；目标 2 格内敌步骑多于几个不去
const CAV_ETA: i32 = 8;
const CAV_CROWD: usize = 2;
/// 袭击敌炮：离目标不超过几格；目标 10 格内别的敌炮不超过几门
const CAV_RAID_R: i32 = 14;
const CAV_RAID_GUNS: usize = 8;
/// 待命点在炮群后几列
const CAV_BACK: i32 = 2;
/// 组织度低于这个比例的骑兵连退回待命点
const CAV_FIT: f64 = 0.5;

struct Slot {
    pos: Axial,
    owner: Option<String>,
}

/// 编制状态（每个建制单位一个，指挥链自上而下）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    /// 师部：正常指挥
    Command,
    /// 全师：总攻
    AllOut,
    /// 守备营：守卫大本营刺猬阵
    Garrison,
    /// 步兵旅/营：固守阵地
    Hold,
    /// 步兵旅/营：接敌（贴线敌军）
    Engage,
    /// 侦察营：只侦察/放偷袭
    Scout,
    /// 步兵旅/营：整补（有缺编，从预备营补）
    Refit,
    /// 步兵旅/营：反击（接敌久了，主动打出去）
    CounterPush,
    /// 突击支队/营：围城强攻敌方大本营
    Assault,
    /// 预备营：待命
    Reserve,
    /// 预备营：增援补线
    Reinforce,
    /// 预备营：反冲击（大本营告急）
    Counter,
    /// 炮兵群：转移/就位
    FirePrep,
    /// 炮兵群：火力支援
    Support,
    /// 已解散（人编进别的营）
    Dissolved,
}

/// 编队（指挥链上的一个节点）：师 → 团 / 师直属营 → 营 → 连。哪个连归谁、当前 Policy 都在编制表 `Ai::org` 里。
/// 上级下发的默认作战策略（授权/意图），与 State（本级上报的实况）配对使用。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Policy {
    Command,
    Garrison,
    HoldLine,
    DefenceInDepth,
    Refit,
    Reserve,
    Screen,
    FireSupport,
    CounterBatteryFire,
    GunGuard,
    StrikeBattery,
    Assault,
    /// 团：清剿越过本团一线、待在防区后面的敌步兵（各营从第二线抽连去打）
    Mopup,
    /// 团：迟滞突破的敌军（各营从第二线抽连挡在它和炮阵地之间，展开固守拖慢它）
    Delay,
    /// 团：盯人围歼（师分给本团的敌连再分给各营，营局部占优就多面围歼）
    Mark,
    /// 骑兵营：炮群后待命
    CavReserve,
    /// 骑兵营：截住摸到炮群 / 大本营附近的敌步骑，多面夹击
    CavIntercept,
    /// 骑兵营：绕开步兵，端掉没人护的敌炮
    CavRaid,
    /// 师：判明敌军没有急冲中路（稳步全宽压上）→ 展开两翼
    WideFront,
    /// 师：判明敌军全军急冲 → 收拢中路、留大预备队反冲击
    CenterHold,
}
impl Policy {
    fn cn(self) -> &'static str {
        match self {
            Policy::Command => "统筹",
            Policy::Garrison => "守备",
            Policy::HoldLine => "固守哨位",
            Policy::DefenceInDepth => "纵深防御",
            Policy::Refit => "撤二线整补",
            Policy::Reserve => "预备",
            Policy::Screen => "只侦察",
            Policy::FireSupport => "炮火支援",
            Policy::CounterBatteryFire => "集中反炮兵",
            Policy::GunGuard => "护炮",
            Policy::StrikeBattery => "反炮兵突击",
            Policy::Assault => "突击",
            Policy::Mopup => "清剿线后之敌",
            Policy::Delay => "迟滞敌军",
            Policy::Mark => "盯人围歼",
            Policy::CavReserve => "骑兵待命",
            Policy::CavIntercept => "机动截击",
            Policy::CavRaid => "袭击敌炮",
            Policy::WideFront => "展开两翼",
            Policy::CenterHold => "收拢中路",
        }
    }
}

struct Formation {
    name: &'static str,
    level: u8,
    parent: Option<usize>,
    children: Vec<usize>,
    state: State,
    since: i32,
    anchor: Axial,
    /// 已解散：不再出现在指挥链里，也不再分到人
    dissolved: bool,
    /// 本回合在出击（围歼附近之敌 / 突击敌炮兵）
    sortie: bool,
}

#[derive(Clone, Copy)]
struct Rec {
    pos: Axial,
    tick: i32,
}

#[derive(Default)]
pub struct Ai {
    ready: bool,
    fwd: i32,
    my_hq: Axial,
    foe_hq: Axial,
    line_col: i32,
    /// 编制表：哪个连归哪个编队直接指挥、各编队当前 Policy（唯一真相，见 chain.rs）
    org: Org<Policy>,
    /// 守备营刺猬环：哨位 → 守它的连（只是任务分配，编制在守备营）
    ring: Vec<(Axial, String)>,
    slots: Vec<Slot>,
    /// 团级突击：出击的正面（行范围）、出击的连（各自仍归原营 / 预备营指挥）、截止回合、出发时兵力
    assault_sec: Option<(i32, i32)>,
    assault_ids: Vec<String>,
    assault_until: i32,
    assault_str0: f64,
    /// 团级突击：哪个团在突击
    assault_reg: Option<usize>,
    /// 反炮兵突击营连续几回合没有目标（富余兵力突击：久了调回预备营）
    strike_idle: i32,
    /// 固定炮位：每门炮开局时的序号，和开局炮数
    gun_slot: HashMap<String, i32>,
    gun_n0: i32,
    /// 定额波次：本波是否在进行、开始回合、出发兵力、出发连数、端掉的敌炮数、冷却到哪回合、下一波连数
    wave_on: bool,
    wave_start: i32,
    wave_str0: f64,
    wave_n: usize,
    wave_kills: i32,
    wave_cool: i32,
    wave_next: usize,
    /// 上回合看得见的敌炮（id → 位置），用来给突击营记端炮战果
    seen_foe_art: HashMap<String, Axial>,
    /// 首次接敌回合（任何敌军到我方哨位 3 格内），0 = 还没接敌
    first_contact: i32,
    /// 端炮账：突击营累计自损 / 端炮当量 / 暂停到哪回合 / 当前额度；上回合突击连兵力、可见敌炮（位置, 兵力）
    led_l: f64,
    led_g: f64,
    led_pause: i32,
    led_b: f64,
    led_prev_strike: HashMap<String, f64>,
    led_prev_art: HashMap<String, (Axial, f64)>,
    /// 我大本营 20 格内最后一次有敌的回合
    hq_threat_t: i32,
    /// 每个哨位归哪个营（forms 下标）：哨位上的连必须编在这个营
    slot_bat: Vec<usize>,
    /// 师部敌情判断：0 未判明 / 1 展开两翼 / 2 收拢中路
    posture: i32,
    /// 三个扇区（北/中/南）是否已判明敌军集火 → 收拢进阵地
    fortify: [bool; 3],
    /// 整编后的战线间距：1=每行一个连（满编）；2/3=隔行/隔两行（兵力不足时收缩）
    line_spacing: i32,
    /// 各扇区 14 格内可见敌连数
    sector_mass: [usize; 3],
    intel: HashMap<String, Rec>,
    all_out: bool,
    /// 反冲击目标格（本回合突破口），炮兵优先压制
    breach_cell: Option<Axial>,
    /// 最后一次看见敌军的回合
    last_contact: i32,
    /// 指挥链：forms[0] 是师部，往下是旅/团/营，叶子节点挂着连。
    forms: Vec<Formation>,
    /// 炮群行中心（带滞回：敌重心小动不重排炮位，免得炮兵一直挪窝掉壕）
    gun_center: Option<i32>,
    /// 全群反炮兵集火目标格（粘住不放，直到那一格的敌炮被打光/打不到，免得伤害摊到多门敌炮上谁都打不死）
    art_target: Option<Axial>,
    /// 炮群前出反炮兵保持到第几回合（带滞回：敌炮进射程才前出，敌炮没了/出射程后再等一会才退回去）
    gun_fwd_until: i32,
    /// 骑兵营当前任务目标（敌连 id）
    cav_target: Option<String>,
}

impl Ai {
    pub fn new() -> Self {
        Self::default()
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.ready = true;
        self.fwd = if me == Faction::Blue { 1 } else { -1 };
        self.my_hq = headquarters(w.cols, w.rows, me);
        self.foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let (hq_col, hq_row) = axial_to_offset(self.my_hq);
        let fwd = self.fwd;
        self.line_col = (hq_col + fwd * LINE_AHEAD).clamp(3, w.cols - 4);

        let g = Grid::of(w);
        let mut inf: Vec<usize> = (0..w.units.len())
            .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && foot(w.units[i].kind))
            .collect();
        // 骑兵单独编成师直属骑兵营，不进哨位
        let mut cav: Vec<String> = Vec::new();
        if inf.len() >= 40 {
            cav = inf.iter().filter(|&&i| w.units[i].kind == UnitKind::Cavalry).map(|&i| w.units[i].id.clone()).collect();
            inf.retain(|&i| w.units[i].kind != UnitKind::Cavalry);
        }
        let n = inf.len();
        if n == 0 {
            return;
        }
        inf.sort_by_key(|&i| (hex_distance(w.units[i].pos, self.my_hq), w.units[i].id.clone()));

        // ---- 守备营：大本营 2 连 + 6 邻格各 1 连
        let gar_n = if n >= 16 { 2 } else { 1 }.min(n);
        let mut garrison: Vec<String> = Vec::new();
        for _ in 0..gar_n {
            let i = inf.remove(0);
            garrison.push(w.units[i].id.clone());
        }
        if n >= 16 {
            let mut posts: Vec<Axial> = self.my_hq.neighbors().into_iter().filter(|&p| g.cell(p).is_some()).collect();
            posts.sort_by_key(|&p| (axial_to_offset(p).1, axial_to_offset(p).0));
            for p in posts {
                if inf.is_empty() {
                    break;
                }
                let k = (0..inf.len())
                    .min_by_key(|&k| (hex_distance(w.units[inf[k]].pos, p), w.units[inf[k]].id.clone()))
                    .unwrap();
                let i = inf.remove(k);
                self.ring.push((p, w.units[i].id.clone()));
            }
        }

        // ---- 炮兵护卫连：开局就从离炮群最近的连里配满 GUARD_N 个（两道防线少几个连，缺口交战时再补）
        let mut guards: Vec<String> = Vec::new();
        if GUARD_AT_START {
            let gp: Vec<(i32, i32)> = (0..w.units.len())
                .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery)
                .map(|i| axial_to_offset(w.units[i].pos))
                .collect();
            if !gp.is_empty() {
                let center = offset_to_axial(gp.iter().map(|p| p.0).sum::<i32>() / gp.len() as i32, gp.iter().map(|p| p.1).sum::<i32>() / gp.len() as i32);
                for _ in 0..GUARD_N {
                    let Some(k) = (0..inf.len()).min_by_key(|&k| (hex_distance(w.units[inf[k]].pos, center), w.units[inf[k]].id.clone())) else { break };
                    guards.push(w.units[inf.remove(k)].id.clone());
                }
            }
        }

        // ---- 两道防线：前沿 + 第二线（线后 4 列、行错开 1 格）
        let half = if w.rows >= 56 { WIDE_HALF } else { w.rows / 3 };
        let mut rows: Vec<i32> = Vec::new();
        for r in (hq_row - half).max(1)..=(hq_row + half - 1).min(w.rows - 2) {
            rows.push(r);
        }
        rows.sort_unstable();
        rows.dedup();
        // 第二线：行错开 1 格，盖住前沿两个相邻哨位之间的缝
        let mut rows_b: Vec<i32> = rows.iter().map(|&r| (r + 1).clamp(1, w.rows - 2)).collect();
        rows_b.sort_unstable();
        rows_b.dedup();
        let back_col = (self.line_col - fwd * 4).clamp(3, w.cols - 4);
        let mut pool = inf;
        if !cav.is_empty() {
            // 抽走骑兵后缺的哨位摊在第二线南北两端
            let mut miss = (rows.len() + rows_b.len()).saturating_sub(pool.len()).min(rows_b.len());
            while miss > 0 {
                if miss % 2 == 0 { rows_b.pop(); } else { rows_b.remove(0); }
                miss -= 1;
            }
        }
        for (col, rr) in [(self.line_col, &rows), (back_col, &rows_b)] {
            for &r in rr.iter() {
                if pool.is_empty() {
                    break;
                }
                let j = (0..pool.len())
                    .min_by_key(|&j| {
                        (
                            (axial_to_offset(w.units[pool[j]].pos).1 - r).abs(),
                            w.units[pool[j]].id.clone(),
                        )
                    })
                    .unwrap();
                let i = pool.remove(j);
                self.slots.push(Slot { pos: offset_to_axial(col, r), owner: Some(w.units[i].id.clone()) });
            }
        }
        let mut reserve: Vec<String> = pool.iter().map(|&i| w.units[i].id.clone()).collect();
        // 侦察营 ×2（各 3 连）：从预备池抽 6 个
        let mut scouts: Vec<String> = Vec::new();
        for _ in 0..6 {
            if let Some(id) = reserve.pop() {
                scouts.push(id);
            }
        }

        // ---- 炮兵：全部 20 门归炮兵群集中指挥（分散到营 / 团试过都明显更差，见 README）
        let mut gs: Vec<usize> = (0..w.units.len())
            .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery)
            .collect();
        gs.sort_by_key(|&i| (axial_to_offset(w.units[i].pos).1, w.units[i].id.clone()));
        let guns: Vec<String> = gs.iter().map(|&i| w.units[i].id.clone()).collect();
        self.gun_slot = guns.iter().enumerate().map(|(k, id)| (id.clone(), k as i32)).collect();
        self.gun_n0 = guns.len() as i32;

        // ---- 指挥链：师 → 守备营 / 一~四团(各 3 营) / 侦察营×2 / 预备营 / 炮兵群(→ 护卫连) / 休整营 / 反炮兵突击营
        let mk = |name: &'static str, level: u8, parent: Option<usize>, children: Vec<usize>, _full: usize, anchor: Axial| {
            Formation { name, level, parent, children, state: State::Command, since: w.tick, anchor, dissolved: false, sortie: false }
        };
        let mut seg_units: Vec<Vec<String>> = vec![Vec::new(); 4];
        {
            let mut all: Vec<(i32, String)> = Vec::new();
            for sl in &self.slots {
                if let Some(id) = &sl.owner {
                    all.push((axial_to_offset(sl.pos).1, id.clone()));
                }
            }
            all.sort_by_key(|(r, _)| *r);
            let m = all.len();
            for k in 0..4 {
                let a = k * m / 4;
                let b = (k + 1) * m / 4;
                seg_units[k] = all[a..b].iter().map(|(_, id)| id.clone()).collect();
            }
        }
        let rnames: [&'static str; 4] = ["一团", "二团", "三团", "四团"];
        let bnames: [&'static str; 12] = [
            "一团一营", "一团二营", "一团三营", "二团一营", "二团二营", "二团三营",
            "三团一营", "三团二营", "三团三营", "四团一营", "四团二营", "四团三营",
        ];
        let gar_all: Vec<String> = garrison.iter().cloned().chain(self.ring.iter().map(|(_, id)| id.clone())).collect();
        let mut forms: Vec<Formation> = Vec::new();
        let mut members: Vec<Vec<String>> = Vec::new();
        forms.push(mk("师", 0, None, vec![1, 2, 3, 4, 5, 6, 7, 8, 25, 24, 22, 9], 0, self.my_hq));
        members.push(vec![]);
        forms.push(mk("守备营", 2, Some(0), vec![], gar_all.len(), self.my_hq));
        members.push(gar_all);
        for k in 0..4 {
            forms.push(mk(rnames[k], 1, Some(0), vec![10 + 3 * k, 11 + 3 * k, 12 + 3 * k], 0,
                offset_to_axial(self.line_col, (hq_row - 18 + (k as i32) * 12).clamp(1, w.rows - 2))));
            members.push(vec![]);
        }
        let sc_a: Vec<String> = scouts.iter().take(3).cloned().collect();
        let sc_b: Vec<String> = scouts.iter().skip(3).take(3).cloned().collect();
        forms.push(mk("侦察一营", 2, Some(0), vec![], sc_a.len(), offset_to_axial((self.line_col + 6).clamp(2, w.cols - 3), hq_row)));
        members.push(sc_a);
        forms.push(mk("侦察二营", 2, Some(0), vec![], sc_b.len(), offset_to_axial((self.line_col + 6).clamp(2, w.cols - 3), hq_row)));
        members.push(sc_b);
        forms.push(mk("预备营", 2, Some(0), vec![], reserve.len(), offset_to_axial((self.line_col - fwd * 4).clamp(2, w.cols - 3), hq_row)));
        members.push(reserve);
        let (reg_guns, grp_guns): (Vec<String>, Vec<String>) = if REG_GUNS {
            (guns.iter().take(12).cloned().collect(), guns.iter().skip(12).cloned().collect())
        } else {
            (Vec::new(), guns.clone())
        };
        forms.push(mk("炮兵群", 1, Some(0), vec![23], grp_guns.len(), offset_to_axial((hq_col + fwd * 8).clamp(2, w.cols - 3), hq_row)));
        members.push(grp_guns);
        for k in 0..4 {
            // 团属炮：第 k 个团（北 → 南）拿第 3k..3k+3 门（按行排序后北 → 南）
            members[2 + k] = reg_guns.iter().skip(3 * k).take(3).cloned().collect();
        }
        for k in 0..4 {
            let seg = &seg_units[k];
            let m = seg.len();
            for j in 0..3 {
                let a = j * m / 3;
                let b = (j + 1) * m / 3;
                let units: Vec<String> = seg[a..b].to_vec();
                let anchor = offset_to_axial(self.line_col, (hq_row - 18 + (k as i32) * 12 + (j as i32) * 4).clamp(1, w.rows - 2));
                forms.push(mk(bnames[3 * k + j], 2, Some(2 + k), vec![], units.len(), anchor));
                members.push(units);
            }
        }
        // 22：休整营（撤下来的残连）
        forms.push(mk("休整营", 2, Some(0), vec![], 0, offset_to_axial((hq_col + fwd * REFIT_AHEAD).clamp(2, w.cols - 3), hq_row)));
        members.push(vec![]);
        forms[22].state = State::Refit;
        // 23：炮兵护卫连（师调给炮兵群：只打摸到炮位附近的敌步兵）
        forms.push(mk("炮兵护卫连", 2, Some(9), vec![], guards.len(), offset_to_axial((hq_col + fwd * 8).clamp(2, w.cols - 3), hq_row)));
        members.push(guards);
        // 24：反炮兵突击营（师直属，平时线后待命，发现无人护的敌炮就由师下令出击）
        forms.push(mk("反炮兵突击营", 2, Some(0), vec![], 0, offset_to_axial((self.line_col - fwd * 3).clamp(2, w.cols - 3), hq_row)));
        members.push(vec![]);
        // 25：骑兵营（师直属机动部队）
        forms.push(mk("骑兵营", 2, Some(0), vec![], cav.len(), offset_to_axial((hq_col + fwd * 6).clamp(2, w.cols - 3), hq_row)));
        members.push(cav);
        let policy: Vec<Policy> = forms
            .iter()
            .map(|f| match f.name {
                "师" => Policy::Command,
                "守备营" => Policy::Garrison,
                "预备营" => Policy::Reserve,
                "炮兵群" => Policy::FireSupport,
                "炮兵护卫连" => Policy::GunGuard,
                "反炮兵突击营" => Policy::Reserve,
                "骑兵营" => Policy::CavReserve,
                "侦察一营" | "侦察二营" => Policy::Screen,
                _ => Policy::HoldLine,
            })
            .collect();
        self.org = Org::new(forms.iter().map(|f| f.parent).collect(), policy);
        for (f, ids) in members.iter().enumerate() {
            for id in ids {
                // 开局组建：师给全师入编
                self.org.enlist(0, id, f);
            }
        }
        self.forms = forms;
        self.slot_bat = self.slots.iter().map(|s| s.owner.as_ref().and_then(|o| self.org.form_of(o)).unwrap_or(10)).collect();
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let g = Grid::of(w);
        let n = (g.cols * g.rows) as usize;
        if !self.ready {
            self.form(w, me);
        }
        let fwd = self.fwd;
        let my_hq = self.my_hq;
        let foe_hq = self.foe_hq;
        let (hq_col, hq_row) = axial_to_offset(my_hq);

        // ---- 占位统计
        let mut own_cnt = vec![0i32; n];
        let mut foe_cnt = vec![0i32; n];
        let mut foe_units: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut own_idx: HashMap<&str, usize> = HashMap::new();
        for (i, u) in w.units.iter().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            let Some(c) = g.cell(u.pos) else { continue };
            let live = is_combat(u.kind) && !w.is_routing(&u.id);
            if u.faction == me {
                own_idx.insert(u.id.as_str(), i);
                if live {
                    own_cnt[c] += 1;
                }
            } else if live {
                foe_cnt[c] += 1;
                foe_units.entry(c).or_default().push(i);
            }
        }

        // ---- 视野与敌情记忆
        let seen = w.seen_by(me);
        let mut visible: Vec<&str> = Vec::new();
        for u in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            visible.push(u.id.as_str());
            self.intel.insert(u.id.clone(), Rec { pos: u.pos, tick: w.tick });
        }
        self.intel
            .retain(|id, r| visible.contains(&id.as_str()) || (!g.cell(r.pos).is_some_and(|c| seen[c]) && w.tick - r.tick <= INTEL_TTL));

        // ---- 敌方控制区（已展开的敌方步兵相邻 6 格）
        let mut zoc = vec![false; n];
        for e in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && foot(u.kind)) {
            if e.deployed() {
                for nb in e.pos.neighbors().into_iter().filter(|&nb| !w.terrain.cliff(e.pos, nb)) {
                    if let Some(c) = g.cell(nb) {
                        zoc[c] = true;
                    }
                }
            }
        }

        // ---- 敌方相邻格（威胁区：寻路时绕行）
        let mut threat = vec![0i32; n];
        for e in w.units.iter().filter(|u| live_in(w, me.enemy(), u)) {
            for nb in e.pos.neighbors() {
                if let Some(c) = g.cell(nb) {
                    threat[c] += 1;
                }
            }
        }

        // ---- 阵亡的连从编制里注销
        self.org.discharge(|id| own_idx.contains_key(id));
        self.ring.retain(|(_, id)| own_idx.contains_key(id.as_str()));
        // ---- 休整（师令）：兵力不到编制 REFIT_RATIO 的哨位连 / 预备连调进休整营（总攻时不撤）
        if !self.all_out {
            let weak = |id: &str| {
                own_idx.get(id).is_some_and(|&i| {
                    let u = &w.units[i];
                    // 兵力不到编制 REFIT_RATIO → 撤；组织度低于上限 30%（发不起近战）也撤，但敌人急冲中路时不许动（一撤就是缺口）
                    foot(u.kind)
                        && (u.strength < REFIT_RATIO * tpl(u.kind).max_strength
                            || (self.posture != 2 && u.morale < ORG_ATTACK_MIN_FRAC * tpl(u.kind).max_morale))
                })
            };
            // 只在附近 3 格没敌人、且预备营有满编以上的连能顶上时才撤（不然撤了就是开口子）
            let mut spare = self
                .org
                .members(8)
                .iter()
                .filter(|id| own_idx.get(id.as_str()).is_some_and(|&i| w.units[i].strength >= 0.6 * tpl(w.units[i].kind).max_strength))
                .count();
            let mut to_refit: Vec<String> = Vec::new();
            for s in self.slots.iter_mut() {
                if let Some(id) = s.owner.clone() {
                    let safe = own_idx.get(id.as_str()).is_some_and(|&i| {
                        !w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, w.units[i].pos) <= 2)
                    });
                    if weak(id.as_str()) && safe && spare > 0 {
                        spare -= 1;
                        s.owner = None;
                        to_refit.push(id);
                    }
                }
            }
            // 「Policy=撤二线整补」的营里、3 格内无敌的哨位连也撤到休整营
            let pol_refit: std::collections::HashSet<String> = (10usize..22)
                .filter(|&i| self.org.policy(i) == Policy::Refit)
                .flat_map(|i| self.org.members(i).to_vec())
                .collect();
            if !pol_refit.is_empty() {
                for s in self.slots.iter_mut() {
                    if let Some(id) = s.owner.clone() {
                        let safe = own_idx.get(id.as_str()).is_some_and(|&i| {
                            !w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, w.units[i].pos) <= 3)
                        });
                        if pol_refit.contains(&id) && safe {
                            s.owner = None;
                            to_refit.push(id);
                        }
                    }
                }
            }
            to_refit.extend(self.org.members(8).iter().filter(|id| weak(id.as_str())).cloned());
            for id in to_refit {
                self.org.transfer(0, &id, 22);
            }
        }
        for s in self.slots.iter_mut() {
            if s.owner.as_ref().is_some_and(|id| !own_idx.contains_key(id.as_str())) {
                s.owner = None;
            }
        }

        let mut fields: HashMap<usize, Vec<i32>> = HashMap::new();
        let mut orders = Orders::default();
        let mut decided = vec![false; w.units.len()];

        let mut foe_cells: Vec<usize> = foe_units.keys().copied().collect();
        foe_cells.sort_unstable();

        if self.first_contact == 0 && foe_cells.iter().any(|&c| self.slots.iter().any(|sl| hex_distance(sl.pos, g.pos(c)) <= 3)) {
            self.first_contact = w.tick.max(1);
        }
        // ---- 换编/整编 + 师/团两级编制调整：每 12 回合
        if w.tick % 12 == 0 {
            if self.line_spacing == 0 {
                self.line_spacing = 1;
            }
            self.refresh_org(w, me);
            // 整编：步兵少于 45 连 → 隔行守（2 行 1 连）；少于 30 连 → 3 行 1 连；空出来的连进预备营
            let alive_inf = w
                .units
                .iter()
                .filter(|u| u.faction == me && u.strength > 0.0 && foot(u.kind))
                .count() as i32;
            let sp = if alive_inf < 30 { 3 } else if alive_inf < 45 { 2 } else { 1 };
            if sp != self.line_spacing {
                self.line_spacing = sp;
                for k in 0..self.slots.len() {
                    if (k as i32) % sp != 0 {
                        if let Some(id) = self.slots[k].owner.take() {
                            self.org.transfer(0, &id, 8);
                        }
                    }
                }
                self.refresh_org(w, me);
            }
            self.directives();
        }
        // ---- 指挥链状态刷新（师 → 旅/团/营）
        self.update_states(w, &foe_units, &own_idx, my_hq, w.tick);
        // =============== 1. 守备营：守备营指挥本营的连（大本营叠守 + 刺猬环） ===============
        {
            let ring_ids: std::collections::HashSet<String> = self.ring.iter().map(|(_, id)| id.clone()).collect();
            let mut l = orders.leaf(1);
            for c in l.cos(&self.org, &own_idx) {
                let i = c.i();
                if ring_ids.contains(&w.units[i].id) {
                    continue;
                }
                decided[i] = true;
                let u = &w.units[i];
                if u.pos == my_hq {
                    l.hold(w, &c);
                } else if g.cell(my_hq).is_some_and(|cc| foe_cnt[cc] > 0) {
                    l.attack(w, &c, my_hq);
                } else {
                    let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, my_hq);
                    let p = route(g, d, u.pos);
                    l.go(w, &c, &p);
                }
            }
            for (post, id) in self.ring.clone() {
                let Some(c) = l.co(&self.org, &own_idx, &id) else { continue };
                let i = c.i();
                if decided[i] {
                    continue;
                }
                decided[i] = true;
                let u = &w.units[i];
                if u.pos == post {
                    l.hold(w, &c);
                } else if g.cell(post).is_some_and(|cc| foe_cnt[cc] > 0) {
                    l.attack(w, &c, post);
                } else {
                    let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                    let p = route(g, d, u.pos);
                    l.go(w, &c, &p);
                }
            }
        }

        // =============== 2.4 师部敌情判断：开局两翼铺宽；JUDGE_TICK 前见敌全军急冲 → 收拢中路，否则定为展开两翼 ===============
        if self.posture == 0 && !self.slots.is_empty() {
            let rush: f64 = w
                .units
                .iter()
                .filter(|u| u.faction != me && u.strength > 0.0 && (axial_to_offset(u.pos).0 - self.line_col) * fwd <= RUSH_COLS)
                .map(|u| u.strength)
                .sum();
            if rush >= RUSH_MASS {
                self.posture = 2;
                // 收拢中路：两翼哨位撤编，人回预备营
                let (lo, hi) = (hq_row - NARROW_HALF, hq_row + NARROW_HALF);
                let mut keep: Vec<Slot> = Vec::new();
                for sl in self.slots.drain(..) {
                    let r = axial_to_offset(sl.pos).1;
                    if r >= lo && r <= hi + 1 {
                        keep.push(sl);
                    } else if let Some(id) = sl.owner {
                        self.org.transfer(0, &id, 8);
                    }
                }
                self.slots = keep;
                self.refresh_org(w, me);
            } else if w.tick >= JUDGE_TICK {
                self.posture = 1;
            }
        }
        match self.posture {
            1 => {
                self.org.set_policy(0, 0, Policy::WideFront);
            }
            2 => {
                self.org.set_policy(0, 0, Policy::CenterHold);
            }
            _ => {}
        }

        // =============== 2.5 团级突击：师挑兵力占优的团下「突击」，团给出兵的营下「突击」，营指挥自己的连出击；
        //                  师可令预备营加强（预备营指挥自己的连）。各团照常守线，空出的哨位由预备营 / 邻营派自己的连临时顶上 ===============
        {
            let bat_inf = |s: &Self, b: usize| -> Vec<usize> {
                s.org.members(b).iter().filter_map(|id| own_idx.get(id.as_str()).copied()).filter(|&i| foot(w.units[i].kind)).collect()
            };
            let reg_inf = |s: &Self, r: usize| -> Vec<usize> { (0..3).flat_map(|j| bat_inf(s, 10 + 3 * (r - 2) + j)).collect() };
            // 团的正面：本团连所在行 ±2、战线往敌方 12 列以内
            let sector = |ids: &[usize]| -> Option<(i32, i32)> {
                let rows: Vec<i32> = ids.iter().map(|&i| axial_to_offset(w.units[i].pos).1).collect();
                Some((*rows.iter().min()? - 2, *rows.iter().max()? + 2))
            };
            let in_front = |p: Axial, (lo, hi): (i32, i32)| -> bool {
                let (c, rr) = axial_to_offset(p);
                let ahead = (c - self.line_col) * fwd;
                rr >= lo && rr <= hi && ahead >= -2 && ahead <= if RA_SHALLOW && self.posture == 1 { RA_DEPTH } else { 12 }
            };
            let foe_str_in = |sec: (i32, i32)| -> f64 {
                foe_cells.iter().filter(|&&c| in_front(g.pos(c), sec)).flat_map(|c| foe_units[c].iter()).map(|&k| w.units[k].strength).sum()
            };
            // 这个连现在走得开吗：2 格内没有敌人（正在顶着的连不抽）
            let free = |i: usize| -> bool { !foe_cells.iter().any(|&c| hex_distance(g.pos(c), w.units[i].pos) <= 2) };
            self.assault_ids.retain(|id| own_idx.contains_key(id.as_str()));
            // 收兵：到期 / 打掉四成 / 正面没敌人 → 出击的连回原哨位（编制一直没动）
            if let Some((lo, hi)) = self.assault_sec {
                let now: f64 = self.assault_ids.iter().filter_map(|id| own_idx.get(id.as_str())).map(|&i| w.units[i].strength).sum();
                // 浅反击：本团防区有敌步兵摸到我方活炮 5 格内就收兵
                let gun_threat = RA_SHALLOW && self.posture == 1 && {
                    let gp: Vec<Axial> = self.all_guns().iter().filter_map(|id| own_idx.get(id.as_str()).map(|&i| w.units[i].pos)).collect();
                    foe_cells.iter().any(|&c| {
                        let p = g.pos(c);
                        let rr = axial_to_offset(p).1;
                        rr >= lo && rr <= hi && foe_units[&c].iter().any(|&k| foot(w.units[k].kind)) && gp.iter().any(|&q| hex_distance(q, p) <= 5)
                    })
                };
                if w.tick >= self.assault_until || now < 0.6 * self.assault_str0 || foe_str_in((lo, hi)) <= 0.0 || self.all_out || self.assault_ids.len() < 3 || gun_threat {
                    self.assault_sec = None;
                    self.assault_ids.clear();
                }
            }
            // 师：每 12 回合挑正面我方 / 敌方兵力比最高（≥ ASSAULT_RATIO）的团
            if self.assault_sec.is_none() && w.tick % 12 == 0 && !self.all_out {
                let mut best: Option<(f64, usize, (i32, i32))> = None;
                for r in 2..=5usize {
                    if self.forms[r].dissolved {
                        continue;
                    }
                    let ids = reg_inf(self, r);
                    let Some(sec) = sector(&ids) else { continue };
                    let foe = foe_str_in(sec);
                    if foe <= 0.0 {
                        continue;
                    }
                    let own: f64 = ids.iter().map(|&i| w.units[i].strength).sum();
                    let ratio = own / foe;
                    let (need_ratio, ready) = if RA_SHALLOW && self.posture == 1 {
                        (RA_RATIO, self.first_contact > 0 && w.tick - self.first_contact >= RA_WAIT)
                    } else {
                        (ASSAULT_RATIO, true)
                    };
                    if ready && ratio >= need_ratio && best.is_none_or(|(b, _, _)| ratio > b) {
                        best = Some((ratio, r, sec));
                    }
                }
                if let Some((_, r, sec)) = best {
                    let center = offset_to_axial(self.line_col, (sec.0 + sec.1) / 2);
                    // 师令预备营加强：预备营拿出最近的 ASSAULT_N/2 个满编六成以上的连
                    let mut picked: Vec<usize> = self
                        .org
                        .members(8)
                        .iter()
                        .filter_map(|id| own_idx.get(id.as_str()).copied())
                        .filter(|&i| !decided[i] && w.units[i].strength >= 0.6 * tpl(w.units[i].kind).max_strength)
                        .collect();
                    picked.sort_by_key(|&i| (hex_distance(w.units[i].pos, center), i));
                    picked.truncate(ASSAULT_N / 2);
                    // 团令本团各营：每营拿出最多 REG_PER_BAT 个走得开的最强连（不跨团抽兵）
                    for j in 0..3 {
                        let mut cand: Vec<usize> = bat_inf(self, 10 + 3 * (r - 2) + j).into_iter().filter(|&i| !decided[i] && free(i) && !picked.contains(&i)).collect();
                        cand.sort_by(|&a, &b| w.units[b].strength.partial_cmp(&w.units[a].strength).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
                        for i in cand.into_iter().take(REG_PER_BAT) {
                            if picked.len() < ASSAULT_N + 2 {
                                picked.push(i);
                            }
                        }
                    }
                    if picked.len() >= 4 {
                        self.assault_str0 = picked.iter().map(|&i| w.units[i].strength).sum();
                        self.assault_ids = picked.iter().map(|&i| w.units[i].id.clone()).collect();
                        self.assault_sec = Some(sec);
                        self.assault_reg = Some(r);
                        self.assault_until = w.tick + if RA_SHALLOW && self.posture == 1 { RA_TICKS } else { ASSAULT_TICKS };
                    }
                }
            }
            if let (Some(sec), Some(r)) = (self.assault_sec, self.assault_reg) {
                // 指令逐级下达：师 → 团「突击」，团 → 出了兵的营「突击」
                self.org.set_policy(0, r, Policy::Assault);
                let aset: std::collections::HashSet<String> = self.assault_ids.iter().cloned().collect();
                let units_of: Vec<usize> = (0..3).map(|j| 10 + 3 * (r - 2) + j).collect();
                for &bi in &units_of {
                    if self.org.members(bi).iter().any(|x| aset.contains(x)) {
                        self.org.set_policy(r, bi, Policy::Assault);
                    }
                }
                // 出击的连：本团各营 + 预备营（加强），各由自己的营领指挥权
                let mut cos: Vec<Co> = Vec::new();
                for f in units_of.iter().copied().chain(std::iter::once(8usize)) {
                    let l = orders.leaf(f);
                    for id in &self.assault_ids {
                        if let Some(c) = l.co(&self.org, &own_idx, id) {
                            if !decided[c.i()] {
                                cos.push(c);
                            }
                        }
                    }
                }
                // 围歼：正面敌格，敌炮 / 残兵优先，每格最多 3 个连从不同方向围
                let targets: Vec<(f64, Axial)> = foe_cells
                    .iter()
                    .filter(|&&c| in_front(g.pos(c), (sec.0 - 2, sec.1 + 2)))
                    .map(|&c| {
                        let eu = &foe_units[&c];
                        let lead = eu.iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max);
                        let art = eu.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                        (if art { 200.0 } else { 0.0 } + (100.0 - lead), g.pos(c))
                    })
                    .collect();
                let mut pairs: Vec<(i32, usize, usize)> = Vec::new();
                for (ui, c) in cos.iter().enumerate() {
                    for (ti, &(sc, t)) in targets.iter().enumerate() {
                        pairs.push((hex_distance(w.units[c.i()].pos, t) * 20 - sc as i32, ui, ti));
                    }
                }
                pairs.sort_unstable();
                let mut load = vec![0usize; targets.len()];
                let mut used_u = vec![false; cos.len()];
                for (_, ui, ti) in pairs {
                    if used_u[ui] || load[ti] >= 3 {
                        continue;
                    }
                    used_u[ui] = true;
                    load[ti] += 1;
                    let c = &cos[ui];
                    decided[c.i()] = true;
                    let u = &w.units[c.i()];
                    let t = targets[ti].1;
                    let mut l = orders.by(c);
                    if hex_distance(u.pos, t) == 1 {
                        l.attack(w, c, t);
                    } else {
                        let dest = t
                            .neighbors()
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|cc| foe_cnt[cc] == 0))
                            .min_by_key(|&b| (hex_distance(b, u.pos), b.q, b.r))
                            .unwrap_or(t);
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                        let p2 = route(g, dd, u.pos);
                        l.go(w, c, &p2);
                    }
                }
                self.set_state(r, State::Assault, w.tick);
                // 出击连空出的哨位：预备营派自己的连临时顶上；派不出人就由 COVER_R 格内、4 格内没敌人的安静哨位所在营派自己的连收拢过来
                let mut covered = 0;
                for si in 0..self.slots.len() {
                    let Some(owner) = self.slots[si].owner.clone() else { continue };
                    if !aset.contains(&owner) {
                        continue;
                    }
                    let cell = self.slots[si].pos;
                    let pick: Option<Co> = {
                        let l = orders.leaf(8);
                        l.cos(&self.org, &own_idx).into_iter().filter(|c| !decided[c.i()]).min_by_key(|c| (hex_distance(w.units[c.i()].pos, cell), c.i()))
                    };
                    let pick = pick.or_else(|| {
                        let mut best: Option<(i32, usize, Co)> = None;
                        for (sj, sl) in self.slots.iter().enumerate() {
                            let Some(o) = sl.owner.as_ref() else { continue };
                            if aset.contains(o) {
                                continue;
                            }
                            let sp = sl.pos;
                            let bat = self.slot_bat.get(sj).copied().unwrap_or(0);
                            let Some(c) = orders.leaf(bat).co(&self.org, &own_idx, o) else { continue };
                            if decided[c.i()] || hex_distance(sp, cell) > COVER_R || foe_cells.iter().any(|&cc| hex_distance(g.pos(cc), sp) <= 4) {
                                continue;
                            }
                            let key = (hex_distance(sp, cell), c.i());
                            if best.as_ref().is_none_or(|b| (b.0, b.1) > key) {
                                best = Some((key.0, key.1, c));
                            }
                        }
                        best.map(|b| b.2)
                    });
                    let Some(c) = pick else { continue };
                    decided[c.i()] = true;
                    covered += 1;
                    let u = &w.units[c.i()];
                    let mut l = orders.by(&c);
                    if u.pos == cell {
                        l.hold(w, &c);
                    } else {
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, cell);
                        let p2 = route(g, dd, u.pos);
                        l.go(w, &c, &p2);
                    }
                }
                if covered > 0 {
                    self.set_state(8, State::Reinforce, w.tick);
                }
            }
        }

        // 实际前沿：全线纵深防御时一线哨位后撤 2 列
        let eff_line = if EFF_LINE && (10usize..22).any(|i| !self.forms[i].dissolved && self.org.policy(i) == Policy::DefenceInDepth) {
            self.line_col - fwd * 2
        } else {
            self.line_col
        };
        // =============== 2.6 清剿线后之敌：师见敌步兵越过一线、待在某团防区后面 → 令该团清剿；
        //                  团令本团各营从第二线抽最多 MOP_N 个没交战的连，营指挥自己的连多面围打，一线照常固守 ===============
        if !self.all_out && MOP_N > 0 {
            let back_c = (self.line_col - fwd * 4).clamp(3, w.cols - 4);
            // 越过一线（一线后 1 列及更深）的敌步兵格
            let intruders: Vec<Axial> = foe_cells
                .iter()
                .copied()
                .filter(|c| foe_units[c].iter().any(|&k| foot(w.units[k].kind)))
                .map(|c| g.pos(c))
                .filter(|&p| (axial_to_offset(p).0 - eff_line) * fwd <= -1)
                .collect();
            if !intruders.is_empty() {
                // 各团防区：本团哨位行的范围（最北的团往北、最南的团往南一直延伸到地图边）
                let mut bands: Vec<(usize, i32, i32)> = Vec::new();
                for r in 2..=5usize {
                    if self.forms[r].dissolved {
                        continue;
                    }
                    let rows: Vec<i32> = (0..self.slots.len())
                        .filter(|&k| self.forms.get(self.slot_bat.get(k).copied().unwrap_or(0)).is_some_and(|_| self.org.parent(self.slot_bat[k]) == Some(r)))
                        .map(|k| axial_to_offset(self.slots[k].pos).1)
                        .collect();
                    if let (Some(&lo), Some(&hi)) = (rows.iter().min(), rows.iter().max()) {
                        bands.push((r, lo, hi));
                    }
                }
                bands.sort_by_key(|b| b.1);
                let nb = bands.len();
                for (bi, &(r, lo, hi)) in bands.iter().enumerate() {
                    let lo = if bi == 0 { 0 } else { lo };
                    let hi = if bi + 1 == nb { w.rows } else { hi };
                    let mine: Vec<Axial> = intruders.iter().copied().filter(|&p| { let rr = axial_to_offset(p).1; rr >= lo && rr <= hi }).collect();
                    if mine.is_empty() {
                        continue;
                    }
                    // 师 → 团：清剿（有连去迟滞时显示「迟滞敌军」）
                    self.org.set_policy(0, r, Policy::Mopup);
                    let mut blocked: Vec<Axial> = Vec::new();
                    let mut delaying = false;
                    let mut prio_used = false;
                    let gun_pts_all: Vec<Axial> = self.all_guns().iter().filter_map(|id| own_idx.get(id.as_str()).map(|&i| w.units[i].pos)).collect();
                    let mut dirs: HashMap<Axial, i32> = HashMap::new();
                    for &t in &mine {
                        dirs.insert(t, t.neighbors().iter().filter(|&&nb| g.cell(nb).is_some_and(|c| own_cnt[c] > 0)).count() as i32);
                    }
                    let mut claim: HashMap<Axial, i32> = HashMap::new();
                    let center = offset_to_axial(back_c, (lo.max(1) + hi.min(w.rows - 2)) / 2);
                    // 团 → 各营：从第二线抽连；营指挥自己的连
                    for b in self.forms[r].children.clone() {
                        if self.forms[b].dissolved {
                            continue;
                        }
                        let mut l = orders.leaf(b);
                        let mut cand: Vec<Co> = Vec::new();
                        for (k, sl) in self.slots.iter().enumerate() {
                            if self.slot_bat.get(k) != Some(&b) || axial_to_offset(sl.pos).0 != back_c {
                                continue;
                            }
                            let Some(o) = sl.owner.as_ref() else { continue };
                            let Some(c) = l.co(&self.org, &own_idx, o) else { continue };
                            let u = &w.units[c.i()];
                            if decided[c.i()] || u.strength < SORTIE_MIN_RATIO * tpl(u.kind).max_strength {
                                continue;
                            }
                            // 正在顶着敌人的不抽
                            if u.pos.neighbors().iter().any(|&nb| g.cell(nb).is_some_and(|cc| foe_cnt[cc] > 0) && !mine.contains(&nb)) {
                                continue;
                            }
                            cand.push(c);
                        }
                        cand.sort_by_key(|c| (mine.iter().map(|&t| hex_distance(t, w.units[c.i()].pos)).min().unwrap_or(99), c.i()));
                        let mut cand = cand;
                        let delay_cos: Vec<Co> = if DELAY_N > 0 && cand.len() > MOP_N { cand.split_off(MOP_N.min(cand.len())).into_iter().take(DELAY_N).collect() } else { Vec::new() };
                        // 迟滞：挡在最近的越线敌连和我方炮阵地 / 大本营之间，离敌 2 格展开固守
                        for c in &delay_cos {
                            let u = &w.units[c.i()];
                            // 每团第一个迟滞连优先挡已越线、离我方活炮 ≤5 格的敌连
                            let prio = if DELAY_PRIO && !prio_used {
                                mine.iter().copied().filter(|&t| gun_pts_all.iter().any(|&gp| hex_distance(gp, t) <= 5)).min_by_key(|&t| (gun_pts_all.iter().map(|&gp| hex_distance(gp, t)).min().unwrap_or(99), t.q, t.r))
                            } else {
                                None
                            };
                            if prio.is_some() {
                                prio_used = true;
                            }
                            let Some(t) = prio.or_else(|| mine.iter().copied().min_by_key(|&t| (hex_distance(t, u.pos), t.q, t.r))) else { continue };
                            let guard_pt = gun_pts_all.iter().copied().min_by_key(|&gp| (hex_distance(gp, t), gp.q, gp.r)).unwrap_or(my_hq);
                            let block = (-2..=2)
                                .flat_map(|dq| (-2..=2).map(move |dr| Axial { q: t.q + dq, r: t.r + dr }))
                                .filter(|&p| hex_distance(p, t) == 2 && g.cell(p).is_some_and(|cc| foe_cnt[cc] == 0) && !blocked.contains(&p))
                                .min_by_key(|&p| (hex_distance(p, guard_pt), hex_distance(p, u.pos), p.q, p.r));
                            let Some(bp) = block else { continue };
                            blocked.push(bp);
                            decided[c.i()] = true;
                            delaying = true;
                            if u.pos == bp {
                                l.hold(w, c);
                            } else {
                                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, bp);
                                let p = route(g, d, u.pos);
                                l.go(w, c, &p);
                            }
                        }
                        for c in cand.into_iter().take(MOP_N) {
                            let u = &w.units[c.i()];
                            let Some((t, s2, adj)) = self.best_attack_slot(w, g, &own_cnt, &foe_cnt, &foe_units, &mine, &dirs, &claim, center, 60.0, u) else { continue };
                            decided[c.i()] = true;
                            *dirs.entry(t).or_default() += 1;
                            if adj {
                                l.attack(w, &c, t);
                            } else {
                                *claim.entry(s2).or_default() += 1;
                                if s2 == u.pos {
                                    l.hold(w, &c);
                                } else {
                                    let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, s2);
                                    let p = route(g, d, u.pos);
                                    l.go(w, &c, &p);
                                }
                            }
                        }
                    }
                    if delaying {
                        self.org.set_policy(0, r, Policy::Delay);
                    }
                }
            }
        }

        // =============== 2.7 盯人：师把贴近一线的敌连按行分给团，团分给最近的营；营局部占优时多面围歼自己盯的敌连 ===============
        if MARK && !self.all_out {
            // 各团防区（行范围；最北、最南的团延伸到地图边）
            let mut bands: Vec<(usize, i32, i32)> = Vec::new();
            for r in 2..=5usize {
                if self.forms[r].dissolved {
                    continue;
                }
                let rows: Vec<i32> = (0..self.slots.len())
                    .filter(|&k| self.org.parent(self.slot_bat.get(k).copied().unwrap_or(0)) == Some(r))
                    .map(|k| axial_to_offset(self.slots[k].pos).1)
                    .collect();
                if let (Some(&lo), Some(&hi)) = (rows.iter().min(), rows.iter().max()) {
                    bands.push((r, lo, hi));
                }
            }
            bands.sort_by_key(|b| b.1);
            let nb = bands.len();
            // 师：贴近一线的敌格 → 团
            let near: Vec<Axial> = foe_cells
                .iter()
                .map(|&c| g.pos(c))
                .filter(|&p| {
                    let d = (axial_to_offset(p).0 - self.line_col) * fwd;
                    let d = d + (self.line_col - eff_line) * fwd;
                    d >= 0 && d <= MARK_AHEAD
                })
                .collect();
            for (bi, &(r, lo, hi)) in bands.iter().enumerate() {
                let lo = if bi == 0 { 0 } else { lo };
                let hi = if bi + 1 == nb { w.rows } else { hi };
                let mine: Vec<Axial> = near.iter().copied().filter(|&p| { let rr = axial_to_offset(p).1; rr >= lo && rr <= hi }).collect();
                if mine.is_empty() {
                    continue;
                }
                // 团：每个敌格分给本团离它最近的哨位所在的营
                let kids: Vec<usize> = self.forms[r].children.iter().copied().filter(|&b| !self.forms[b].dissolved).collect();
                let mut marks: HashMap<usize, Vec<Axial>> = HashMap::new();
                for &t in &mine {
                    let b = (0..self.slots.len())
                        .filter(|&k| kids.contains(&self.slot_bat.get(k).copied().unwrap_or(0)))
                        .min_by_key(|&k| (hex_distance(self.slots[k].pos, t), k))
                        .map(|k| self.slot_bat[k]);
                    if let Some(b) = b {
                        marks.entry(b).or_default().push(t);
                    }
                }
                let mut acted = false;
                // 营：只盯分给自己的敌格，先打残的、敌炮
                for b in kids {
                    let Some(mut ts) = marks.remove(&b) else { continue };
                    let lead_of = |t: Axial| -> f64 { g.cell(t).and_then(|c| foe_units.get(&c)).map(|v| v.iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max)).unwrap_or(0.0) };
                    let art_at = |t: Axial| g.cell(t).and_then(|c| foe_units.get(&c)).is_some_and(|v| v.iter().any(|&k| w.units[k].kind == UnitKind::Artillery));
                    ts.sort_by(|&a, &c| (!art_at(a), lead_of(a) as i64, a.q, a.r).cmp(&(!art_at(c), lead_of(c) as i64, c.q, c.r)));
                    let mut l = orders.leaf(b);
                    let back_c = (self.line_col - fwd * 4).clamp(3, w.cols - 4);
                    let front_ids: std::collections::HashSet<String> = self
                        .slots
                        .iter()
                        .filter(|sl| axial_to_offset(sl.pos).0 != back_c)
                        .filter_map(|sl| sl.owner.clone())
                        .collect();
                    for t in ts {
                        let Some(tc) = g.cell(t) else { continue };
                        if foe_cnt[tc] == 0 {
                            continue;
                        }
                        // 敌方局部兵力：目标格 + 相邻敌格的一半
                        let mut foe_s: f64 = foe_units[&tc].iter().map(|&k| w.units[k].strength).sum();
                        for nb2 in t.neighbors() {
                            if let Some(c2) = g.cell(nb2) {
                                if let Some(v) = foe_units.get(&c2) {
                                    foe_s += 0.5 * v.iter().map(|&k| w.units[k].strength).sum::<f64>();
                                }
                            }
                        }
                        let mut cand: Vec<Co> = l
                            .cos(&self.org, &own_idx)
                            .into_iter()
                            .filter(|c| {
                                let u = &w.units[c.i()];
                                let reach = if MARK_FRONT_ADJ_ONLY && front_ids.contains(&u.id) { 1 } else { MARK_R };
                                !decided[c.i()] && foot(u.kind) && hex_distance(u.pos, t) <= reach && u.strength >= SORTIE_MIN_RATIO * tpl(u.kind).max_strength
                            })
                            .collect();
                        let own_s: f64 = cand.iter().map(|c| eff(&w.units[c.i()])).sum();
                        if cand.len() < MARK_MIN || own_s < MARK_ODDS * foe_s {
                            continue;
                        }
                        cand.sort_by_key(|c| (hex_distance(w.units[c.i()].pos, t), c.i()));
                        let mut dirs: HashMap<Axial, i32> = HashMap::new();
                        dirs.insert(t, t.neighbors().iter().filter(|&&nb| g.cell(nb).is_some_and(|c| own_cnt[c] > 0)).count() as i32);
                        let mut claim: HashMap<Axial, i32> = HashMap::new();
                        for c in cand.into_iter().take(MARK_MAX) {
                            let u = &w.units[c.i()];
                            let Some((tt, s2, adj)) = self.best_attack_slot(w, g, &own_cnt, &foe_cnt, &foe_units, &[t], &dirs, &claim, t, 80.0, u) else { continue };
                            decided[c.i()] = true;
                            acted = true;
                            *dirs.entry(tt).or_default() += 1;
                            if adj {
                                l.attack(w, &c, tt);
                            } else {
                                *claim.entry(s2).or_default() += 1;
                                if s2 == u.pos {
                                    l.hold(w, &c);
                                } else {
                                    let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, s2);
                                    let p = route(g, d, u.pos);
                                    l.go(w, &c, &p);
                                }
                            }
                        }
                    }
                }
                if acted && !matches!(self.org.policy(r), Policy::Mopup | Policy::Delay | Policy::Assault) {
                    self.org.set_policy(0, r, Policy::Mark);
                }
            }
        }

        // =============== 2.8 富余兵力突击：看得见没人护的敌炮（或孤立残兵）时，师把第二线周围安静的连调给反炮兵突击营 ===============
        let wave_gate = (!WAVE || (self.posture == 1 && !self.wave_on && w.tick >= self.wave_cool)) && !(LEDGER && self.led_pause > 0);
        if SURPLUS && !self.all_out && self.org.members(24).len() < STRIKE_N && (!SURPLUS_WIDE_ONLY || self.posture == 1) && wave_gate {
            let back_c = (self.line_col - fwd * 4).clamp(3, w.cols - 4);
            let tg: Vec<Axial> = strike_targets(w, g, &foe_cells, &foe_units, &foe_cnt)
                .into_iter()
                .filter(|&p| self.slots.iter().any(|sl| hex_distance(sl.pos, p) <= SURPLUS_REACH))
                .collect();
            if !tg.is_empty() {
                let mut pool: Vec<(i32, usize, String)> = Vec::new();
                for (k, sl) in self.slots.iter().enumerate() {
                    if axial_to_offset(sl.pos).0 != back_c {
                        continue;
                    }
                    let Some(o) = sl.owner.as_ref() else { continue };
                    let Some(&i) = own_idx.get(o.as_str()) else { continue };
                    let u = &w.units[i];
                    if decided[i] || u.strength < 0.6 * tpl(u.kind).max_strength || foe_cells.iter().any(|&c| hex_distance(g.pos(c), u.pos) <= SURPLUS_QUIET) {
                        continue;
                    }
                    let d = tg.iter().map(|&t| hex_distance(t, u.pos)).min().unwrap_or(99);
                    pool.push((d, k, o.clone()));
                }
                pool.sort();
                let cap = if WAVE { if self.wave_next == 0 { WAVE_N0 } else { self.wave_next } } else { STRIKE_N };
                let need = cap.saturating_sub(self.org.members(24).len());
                // 每个营第二线还有几个连在岗
                let mut back_left: HashMap<usize, usize> = HashMap::new();
                for (k, sl) in self.slots.iter().enumerate() {
                    if axial_to_offset(sl.pos).0 == back_c && sl.owner.is_some() {
                        *back_left.entry(self.slot_bat.get(k).copied().unwrap_or(0)).or_default() += 1;
                    }
                }
                let mut taken = 0;
                let mut per_reg: HashMap<usize, usize> = HashMap::new();
                for (_, k, id) in pool {
                    if taken >= need {
                        break;
                    }
                    let b = self.slot_bat.get(k).copied().unwrap_or(0);
                    if back_left.get(&b).copied().unwrap_or(0) <= SURPLUS_KEEP {
                        continue;
                    }
                    let reg = self.org.parent(b).unwrap_or(0);
                    if SURPLUS_PER_REG > 0 && per_reg.get(&reg).copied().unwrap_or(0) >= SURPLUS_PER_REG {
                        continue;
                    }
                    *per_reg.entry(reg).or_default() += 1;
                    if self.org.transfer(0, &id, 24) {
                        self.slots[k].owner = None;
                        *back_left.entry(b).or_default() -= 1;
                        taken += 1;
                    }
                }
                self.strike_idle = 0;
                if WAVE && self.org.members(24).len() > 0 {
                    self.wave_on = true;
                    self.wave_start = w.tick;
                    self.wave_n = self.org.members(24).len();
                    self.wave_str0 = self.org.members(24).iter().filter_map(|id| own_idx.get(id.as_str())).map(|&i| w.units[i].strength).sum();
                    self.wave_kills = 0;
                }
            }
        }

        // =============== 3. 步兵旅（隔行哨位） ===============
        for k in 0..self.slots.len() {
            if self.slots[k].owner.is_some() || (k as i32) % self.line_spacing.max(1) != 0 {
                continue;
            }
            let cell = self.slots[k].pos;
            let bat = self.slot_bat.get(k).copied().unwrap_or(10);
            let urgent = w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, cell) <= 6);
            if !urgent && self.org.members(8).len() <= 1 {
                continue;
            }
            // 补哨位：师把预备营最近的连调进这个哨位所在的营
            let j = self
                .org
                .members(8)
                .iter()
                .filter(|id| own_idx.get(id.as_str()).is_some_and(|&i| !decided[i]))
                .min_by_key(|id| (hex_distance(w.units[own_idx[id.as_str()]].pos, cell), (*id).clone()))
                .cloned();
            if let Some(id) = j {
                if self.org.transfer(0, &id, bat) {
                    self.slots[k].owner = Some(id);
                }
            } else if urgent {
                // 预备营空了：从 COVER_R 格内、4 格内没敌人的安静哨位调一个连过来（邻营收拢接防）
                let from = (0..self.slots.len())
                    .filter(|&o| o != k)
                    .filter(|&o| {
                        let sp = self.slots[o].pos;
                        self.slots[o].owner.as_ref().is_some_and(|id| own_idx.get(id.as_str()).is_some_and(|&i| !decided[i]))
                            && hex_distance(sp, cell) <= COVER_R
                            && !w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, sp) <= 4)
                    })
                    .min_by_key(|&o| (hex_distance(self.slots[o].pos, cell), o));
                if let Some(o) = from {
                    // 邻营收拢接防：由两个营的共同上级（同团 = 团，跨团 = 师）把连调过来
                    let id = self.slots[o].owner.clone().unwrap();
                    let src = self.slot_bat.get(o).copied().unwrap_or(10);
                    let by = self.common_superior(src, bat);
                    if self.org.transfer(by, &id, bat) {
                        self.slots[o].owner = None;
                        self.slots[k].owner = Some(id);
                    }
                }
            }
        }
        let depth_owners: std::collections::HashSet<String> = (10usize..22)
            .filter(|&i| self.org.policy(i) == Policy::DefenceInDepth && !self.forms[i].dissolved)
            .flat_map(|i| self.org.members(i).to_vec())
            .collect();
        // 守哨位：每个哨位由它所在的营指挥守它的连
        for si in 0..self.slots.len() {
            let mut cell = self.slots[si].pos;
            let Some(id) = self.slots[si].owner.clone() else { continue };
            let mut l = orders.leaf(self.slot_bat.get(si).copied().unwrap_or(10));
            let Some(c) = l.co(&self.org, &own_idx, &id) else { continue };
            let i = c.i();
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            if !self.all_out && depth_owners.contains(&id) {
                let (col, row) = axial_to_offset(cell);
                if col == self.line_col {
                    let rear = offset_to_axial(col - fwd * 2, row);
                    if g.cell(rear).is_some_and(|c| foe_cnt[c] == 0) {
                        cell = rear;
                    }
                }
            }
            let Some(sc) = g.cell(cell) else { continue };
            if u.pos == cell {
                let mut pick: Option<(f64, Axial)> = None;
                for nb in cell.neighbors() {
                    let Some(nc) = g.cell(nb) else { continue };
                    if foe_cnt[nc] == 0 {
                        continue;
                    }
                    let eu = &foe_units[&nc];
                    let lead = eu.iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max);
                    let art = eu.iter().any(|&j| w.units[j].kind == UnitKind::Artillery);
                    let counter_push = (2..=5).any(|i| self.forms.get(i).is_some_and(|f| f.state == State::CounterPush));
                    // 围歼残兵：这个敌格周围已有 GANG_MIN 个以上我方连（含自己）贴着、且敌连残了，就一起打（多面夹击 + 集火）
                    let ring: i32 = nb.neighbors().into_iter().filter_map(|p| g.cell(p)).map(|c| own_cnt[c]).sum();
                    let gang = ring >= GANG_MIN && lead < GANG_LEAD;
                    let worthy = art || nb == my_hq || lead < 24.0 || (counter_push && lead < 60.0) || gang;
                    if worthy {
                        let sc2 = if art { 1000.0 } else if nb == my_hq { 900.0 } else { -lead + 20.0 * ring as f64 };
                        if pick.is_none_or(|(b, _)| sc2 > b) {
                            pick = Some((sc2, nb));
                        }
                    }
                }
                if let Some((_, tgt)) = pick {
                    l.attack(w, &c, tgt);
                } else {
                    l.hold(w, &c);
                }
            } else if foe_cnt[sc] > 0 {
                l.attack(w, &c, cell);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, cell);
                let p = route(g, d, u.pos);
                l.go(w, &c, &p);
            }
        }

        // =============== 3.4 直属侦察连 + 敌集火判断 → 收拢进阵地 ===============
        let half_sector = ((w.rows - 2) / 6).max(4);
        let s_lo = [(hq_row - half_sector * 2).max(1), hq_row - half_sector, hq_row + 1];
        let s_hi = [hq_row - half_sector, hq_row, (hq_row + half_sector * 2).min(w.rows - 2)];
        for si in 0..3 {
            let mut n = 0usize;
            for e in w.units.iter().filter(|u| live_in(w, me.enemy(), u)) {
                let (ec, er) = axial_to_offset(e.pos);
                if er >= s_lo[si] && er <= s_hi[si] && ec >= self.line_col - 4 && (ec - self.line_col).abs() <= 14 {
                    n += 1;
                }
            }
            // 滞回：≥6 个连聚到这一扇区 → 收拢进阵地；≤2 个 → 回一线
            if n >= 10 {
                self.fortify[si] = true;
            } else if n <= 4 {
                self.fortify[si] = false;
            }
            self.sector_mass[si] = n;
        }
        for si in 0..3 {
            if !self.fortify[si] {
                continue;
            }
            // 收拢：哨位连两两叠到隔行格上（叠 2 只降攻不降防，就地挖壕）
            // 收拢进阵地：每个哨位连由它所在的营指挥
            let mut owners: Vec<Co> = Vec::new();
            for (sj, s) in self.slots.iter().enumerate() {
                let (_, sr) = axial_to_offset(s.pos);
                if sr >= s_lo[si] && sr <= s_hi[si] {
                    if let Some(id) = &s.owner {
                        if depth_owners.contains(id) { continue; }
                        if let Some(c) = orders.leaf(self.slot_bat.get(sj).copied().unwrap_or(10)).co(&self.org, &own_idx, id) {
                            if !decided[c.i()] && w.units[c.i()].strength > 0.0 {
                                owners.push(c);
                            }
                        }
                    }
                }
            }
            owners.sort_by_key(|c| axial_to_offset(w.units[c.i()].pos).1);
            for j in 0..owners.len() {
                let c = &owners[j];
                let row = axial_to_offset(w.units[owners[(j / 2) * 2].i()].pos).1;
                let dest = offset_to_axial(self.line_col, row);
                let u = &w.units[c.i()];
                decided[c.i()] = true;
                let mut l = orders.by(c);
                l.cancel(w, c);
                if u.pos == dest {
                    l.hold(w, c);
                } else {
                    let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                    let p = route(g, d, u.pos);
                    l.go(w, c, &p);
                }
            }
        }
        // =============== 3.45 出击：没接敌 / 旁边敌兵少的营直接打出去围歼，敌炮兵优先 ===============
        if !self.all_out {
            self.sortie(w, g, &own_cnt, &foe_cnt, &foe_units, &own_idx, &foe_cells, &zoc, &threat, &s_lo, &s_hi, &mut fields, &mut orders);
        }

        // 直属侦察连：贴到线前 8 列，敌人逼近 3 格就退回线后
        let scout_rows = [
            hq_row - half_sector,
            hq_row - 5,
            hq_row + 5,
            hq_row + half_sector,
        ];
        // 侦察一营 / 二营：各指挥本营的连
        let scout_cos: Vec<Co> = [6usize, 7].iter().flat_map(|&f| orders.leaf(f).cos(&self.org, &own_idx)).collect();
        for (si, c) in scout_cos.iter().enumerate() {
            let i = c.i();
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            let mut l = orders.by(c);
            let row = scout_rows[si % scout_rows.len()].clamp(1, w.rows - 2);
            let danger = foe_cells.iter().any(|&c| hex_distance(g.pos(c), u.pos) <= 6);
            let goal = if danger {
                offset_to_axial((self.line_col - 2).max(1), axial_to_offset(u.pos).1)
            } else {
                offset_to_axial((self.line_col + 6).min(w.cols - 2), row)
            };
            if u.pos == goal {
                l.hold(w, c);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, goal);
                let p = route(g, d, u.pos);
                l.go(w, c, &p);
            }
        }

        // =============== 3.5 总攻 ===============
        let own_str_total: f64 = w.units.iter().filter(|u| live_in(w, me, u)).map(|u| u.strength).sum();
        let vis_foe_units = w.units.iter().filter(|u| live_in(w, me.enemy(), u)).count();
        let vis_foe_str: f64 = w.units.iter().filter(|u| live_in(w, me.enemy(), u)).map(|u| u.strength).sum();
        if vis_foe_units > 0 {
            self.last_contact = w.tick;
        }
        // 只有兵力绝对优势且战场已清空/敌人少到个位数时才总攻（太松会在 800 回合被反杀）
        let own_inf_n = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.strength > 0.0 && foot(u.kind))
            .count();
        if foe_cells.iter().any(|&c| hex_distance(g.pos(c), my_hq) <= 20) {
            self.hq_threat_t = w.tick;
        }
        if END_EARLY && !self.all_out && w.tick >= END_TICK && vis_foe_units <= END_FOE && w.tick - self.hq_threat_t >= END_QUIET && own_str_total >= ALLOUT_ODDS * vis_foe_str {
            self.all_out = true;
        }
        if !self.all_out
            && w.tick >= ALLOUT_TICK
            && vis_foe_units <= ALLOUT_FOE_MAX
            && own_inf_n >= 8
            && own_str_total >= ALLOUT_ODDS * vis_foe_str
        {
            self.all_out = true;
        }
        // 残局：最后 END_LATE 回合（2688 - 288 = 2400）起，兵力明显占优就收尾——平局不如去拿下敌方大本营
        if !self.all_out && w.tick >= MATCH_MAX_TICKS - END_LATE && own_inf_n >= 8 && own_str_total >= END_LATE_ODDS * vis_foe_str {
            self.all_out = true;
        }
        if self.all_out {
            // 总攻：师下总攻令，各营（守哨位的营、预备营、侦察营、休整营）指挥自己的步兵连一起打
            // 守备营不跟着总攻（迷雾下看不到的敌人会来偷大本营，实测出动守备营对 Hermes 1 胜 11 负）
            let slot_ids: std::collections::HashSet<String> = self.slots.iter().filter_map(|s| s.owner.clone()).collect();
            let mut squad: Vec<Co> = Vec::new();
            for f in (10usize..22).chain([8usize, 6, 7, 22, 25]) {
                for c in orders.leaf(f).cos(&self.org, &own_idx) {
                    let u = &w.units[c.i()];
                    let ok = u.strength > 0.0 && foot(u.kind) && (f >= 10 && f < 22 && slot_ids.contains(&u.id) || f < 10 || f == 22 || f == 25);
                    if ok {
                        squad.push(c);
                    }
                }
            }
            if END_GUARD && squad.len() < 6 {
                let mut gd: Vec<Co> = orders.leaf(1).cos(&self.org, &own_idx).into_iter().filter(|c| foot(w.units[c.i()].kind) && w.units[c.i()].strength > 0.0).collect();
                gd.sort_by_key(|c| (hex_distance(w.units[c.i()].pos, my_hq), c.i()));
                squad.extend(gd.into_iter().skip(3));
            }
            squad.sort_by_key(|c| c.i());
            for c in &squad {
                decided[c.i()] = true;
                // 第 3 节已经给这批连下过命令，清掉，否则两套命令逐回合互相覆盖
                orders.by(c).cancel(w, c);
            }
            if !squad.is_empty() {
                let targets: Vec<Axial> = foe_cells
                    .iter()
                    .map(|&c| g.pos(c))
                    .filter(|&t| hex_distance(t, foe_hq) <= 20)
                    .collect();
                if targets.is_empty() {
                    self.hold_foe_hq(w, g, &foe_cnt, &zoc, &threat, &squad, &mut fields, &mut orders);
                } else {
                    self.assault_foe_hq(w, g, &own_cnt, &foe_cnt, &foe_units, &squad, &targets, &zoc, &threat, &mut fields, &mut orders);
                }
            }
        }

        // =============== 3.9 休整营：退到大本营前当第二道防线，敌人贴脸才还手 ===============
        let mut l = orders.leaf(22);
        for (k, c) in l.cos(&self.org, &own_idx).iter().enumerate() {
            let i = c.i();
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            let adj = u.pos.neighbors().into_iter().filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0)).min_by_key(|&b| {
                let c = g.cell(b).unwrap();
                (foe_units[&c].iter().map(|&j| w.units[j].strength as i64).max().unwrap_or(0), b.q, b.r)
            });
            if let Some(t) = adj {
                l.attack(w, c, t);
                continue;
            }
            let off = ((k as i32 + 1) / 2) * 3 * if k % 2 == 0 { 1 } else { -1 };
            let post = offset_to_axial((hq_col + fwd * REFIT_AHEAD).clamp(2, w.cols - 3), (hq_row + off).clamp(1, w.rows - 2));
            if u.pos == post {
                l.hold(w, c);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                let p = route(g, d, u.pos);
                l.go(w, c, &p);
            }
        }

        // =============== 4.2 反炮兵突击营：师下令端掉没有步兵护着的敌炮 ===============
        {
            // 师的判断：看得见、STRIKE_R 格内、身边 ESCORT_R 格内没有敌步兵的敌炮格；反炮兵突击营指挥本营的连执行
            let mut l = orders.leaf(24);
            let mine_c: Vec<Co> = l.cos(&self.org, &own_idx).into_iter().filter(|c| !decided[c.i()]).collect();
            let mine: Vec<usize> = mine_c.iter().map(|c| c.i()).collect();
            let targets: Vec<Axial> = strike_targets(w, g, &foe_cells, &foe_units, &foe_cnt)
                .into_iter()
                .filter(|&p| mine.iter().any(|&i| hex_distance(w.units[i].pos, p) <= STRIKE_R))
                .collect();
            let go = !targets.is_empty() && !self.all_out;
            // 富余兵力突击：久没目标，师把突击营的连调回预备营
            self.strike_idle = if go { 0 } else { self.strike_idle + 1 };
            // 端炮账
            if LEDGER && self.posture == 1 && !self.all_out {
                if self.led_b == 0.0 {
                    self.led_b = LEDGER_B;
                }
                let strike_pos: Vec<Axial> = self.org.members(24).iter().filter_map(|id| own_idx.get(id.as_str())).map(|&i| w.units[i].pos).collect();
                for (id, &(p, s0)) in self.led_prev_art.iter() {
                    let s1 = w.units.iter().find(|u| &u.id == id && u.strength > 0.0).map(|u| u.strength).unwrap_or(0.0);
                    if s1 < s0 && strike_pos.iter().any(|&q| hex_distance(q, p) <= 1) {
                        self.led_g += (s0 - s1) * 5.0;
                    }
                }
                for (id, &s0) in self.led_prev_strike.iter() {
                    let s1 = own_idx.get(id.as_str()).map(|&i| w.units[i].strength).unwrap_or(0.0);
                    if s1 < s0 {
                        self.led_l += s0 - s1;
                    }
                }
                if self.led_pause > 0 && w.tick >= self.led_pause {
                    self.led_pause = 0;
                    self.led_l = 0.0;
                    self.led_g = 0.0;
                    self.led_b = LEDGER_B2;
                }
                if self.led_pause == 0 && self.led_l > self.led_b + self.led_g {
                    self.led_pause = if LEDGER_PAUSE > 0 { w.tick + LEDGER_PAUSE } else { i32::MAX };
                    for id in self.org.members(24).to_vec() {
                        self.org.transfer(0, &id, 8);
                    }
                }
                self.led_prev_strike = self.org.members(24).iter().filter_map(|id| own_idx.get(id.as_str()).map(|&i| (id.clone(), w.units[i].strength))).collect();
                self.led_prev_art = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && u.kind == UnitKind::Artillery).map(|u| (u.id.clone(), (u.pos, u.strength))).collect();
            }
            // 定额波次：记端炮战果，到条件就收兵算账
            if WAVE && self.wave_on {
                let now_ids: std::collections::HashSet<&str> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).map(|u| u.id.as_str()).collect();
                for (id, p) in self.seen_foe_art.iter() {
                    if !now_ids.contains(id.as_str()) && mine.iter().any(|&i| hex_distance(w.units[i].pos, *p) <= 1) {
                        self.wave_kills += 1;
                    }
                }
                let now_str: f64 = mine_c.iter().map(|c| w.units[c.i()].strength).sum::<f64>()
                    + self.org.members(24).iter().filter_map(|id| own_idx.get(id.as_str())).filter(|&&i| decided[i]).map(|&i| w.units[i].strength).sum::<f64>();
                let alive = self.org.members(24).len();
                let lost = self.wave_str0 - now_str;
                let dead = self.wave_n.saturating_sub(alive);
                if w.tick - self.wave_start >= WAVE_TICKS || self.strike_idle >= WAVE_IDLE || lost >= WAVE_LOSS * self.wave_str0 || dead >= WAVE_DEAD || self.posture != 1 {
                    let cost = if self.wave_kills > 0 { lost / self.wave_kills as f64 } else { f64::MAX };
                    if self.wave_kills >= 2 && cost <= WAVE_COST {
                        self.wave_next = STRIKE_N;
                        self.wave_cool = w.tick + 24;
                    } else {
                        self.wave_next = WAVE_N0;
                        self.wave_cool = w.tick + if self.wave_kills >= 1 { WAVE_COOL / 2 } else { WAVE_COOL };
                    }
                    self.wave_on = false;
                    for id in self.org.members(24).to_vec() {
                        self.org.transfer(0, &id, 8);
                    }
                }
            }
            if WAVE {
                self.seen_foe_art = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && u.kind == UnitKind::Artillery).map(|u| (u.id.clone(), u.pos)).collect();
            }
            if SURPLUS && self.strike_idle >= SURPLUS_RETURN && self.posture == 1 {
                for id in self.org.members(24).to_vec() {
                    self.org.transfer(0, &id, 8);
                }
            }
            self.org.set_policy(0, 24, if go { Policy::StrikeBattery } else { Policy::Reserve });
            if go {
                // 每个目标最多 3 个连，按距离贪心分配
                let mut load: Vec<usize> = vec![0; targets.len()];
                let mut assign: Vec<(usize, usize)> = Vec::new();
                let mut pairs: Vec<(i32, usize, usize)> = Vec::new();
                for (mi, &i) in mine.iter().enumerate() {
                    for (ti, &t) in targets.iter().enumerate() {
                        let d = hex_distance(w.units[i].pos, t);
                        if d <= STRIKE_R {
                            pairs.push((d, mi, ti));
                        }
                    }
                }
                pairs.sort_unstable();
                let mut used_m = vec![false; mine.len()];
                for (_, mi, ti) in pairs {
                    if used_m[mi] || load[ti] >= if WAVE { WAVE_PER_TGT } else { 3 } {
                        continue;
                    }
                    used_m[mi] = true;
                    load[ti] += 1;
                    assign.push((mi, ti));
                }
                let mut strike_claim: Vec<Axial> = Vec::new();
                for (mi, ti) in assign {
                    let c = &mine_c[mi];
                    let i = c.i();
                    decided[i] = true;
                    let u = &w.units[i];
                    let t = targets[ti];
                    if hex_distance(u.pos, t) == 1 {
                        l.attack(w, c, t);
                    } else {
                        let dest = t
                            .neighbors()
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0) && !((WAVE || STRIKE_SPREAD) && strike_claim.contains(&b)))
                            .min_by_key(|&b| (hex_distance(b, u.pos), b.q, b.r))
                            .unwrap_or(t);
                        strike_claim.push(dest);
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                        let p2 = route(g, dd, u.pos);
                        l.go(w, c, &p2);
                    }
                }
                self.set_state(24, State::Assault, w.tick);
            } else {
                self.set_state(24, State::Reserve, w.tick);
            }
            // 没分到目标的：当预备队用（交给下面的预备营逻辑之外的待命位：线后 3 列、正对敌重心）
            for c in &mine_c {
                let i = c.i();
                if decided[i] {
                    continue;
                }
                decided[i] = true;
                let u = &w.units[i];
                let k = (i % 5) as i32 - 2;
                let post = offset_to_axial((self.line_col - fwd * 3).clamp(1, w.cols - 2), (hq_row + k * 3).clamp(1, w.rows - 2));
                if u.pos == post {
                    l.hold(w, c);
                } else if let Some(near) = foe_cells.iter().map(|&c| g.pos(c)).filter(|&p| hex_distance(p, u.pos) == 1).min_by_key(|p| (p.q, p.r)) {
                    l.attack(w, c, near);
                } else {
                    let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                    let p2 = route(g, dd, u.pos);
                    l.go(w, c, &p2);
                }
            }
        }

        // =============== 4. 预备营 ===============
        // 预备营指挥本营的连：补线 / 侧击贴线之敌 / 回援大本营，其余回待命点
        let mut l = orders.leaf(8);
        let mut free_res: Vec<Co> = l.cos(&self.org, &own_idx).into_iter().filter(|c| !decided[c.i()]).collect();
        free_res.sort_by_key(|c| (hex_distance(w.units[c.i()].pos, my_hq), c.i()));
        let mut threats: Vec<(i32, Axial)> = self
            .intel
            .values()
            .map(|r| (hex_distance(r.pos, my_hq), r.pos))
            .filter(|&(d, p)| d <= HQ_ALERT && g.cell(p).is_some_and(|c| foe_cnt[c] > 0))
            .collect();
        threats.sort_by_key(|t| (t.0, t.1.q, t.1.r));
        threats.dedup_by_key(|t| (t.1.q, t.1.r));
        let mut front_foes: Vec<Axial> = Vec::new();
        for s in &self.slots {
            if s.owner.is_some() {
                for nb in s.pos.neighbors() {
                    if g.cell(nb).is_some_and(|c| foe_cnt[c] > 0) && !front_foes.contains(&nb) {
                        front_foes.push(nb);
                    }
                }
            }
        }
        front_foes.sort_by_key(|a| (a.q, a.r));
        if !threats.is_empty() {
            self.set_state(8, State::Counter, w.tick);
        } else if !front_foes.is_empty() {
            self.set_state(8, State::Reinforce, w.tick);
        } else {
            self.set_state(8, State::Reserve, w.tick);
        }
        if !free_res.is_empty() {
            let targets: Vec<Axial> = if !threats.is_empty() {
                threats.iter().take(3).map(|t| t.1).collect()
            } else {
                front_foes.clone()
            };
            let limit = if threats.is_empty() { 8 } else { 10 };
            let mut used = 0usize;
            let mut dirs: HashMap<Axial, i32> = HashMap::new();
            for &t in &targets {
                let mut d = 0;
                for nb in t.neighbors() {
                    if g.cell(nb).is_some_and(|c| own_cnt[c] > 0) {
                        d += 1;
                    }
                }
                dirs.insert(t, d);
            }
            let mut claim: HashMap<Axial, i32> = HashMap::new();
            for c in &free_res {
                let i = c.i();
                if used >= limit {
                    break;
                }
                let u = &w.units[i];
                let Some((t, s, adj)) = self.best_attack_slot(
                    w, g, &own_cnt, &foe_cnt, &foe_units, &targets, &dirs, &claim, my_hq, 40.0, u,
                ) else {
                    continue;
                };
                decided[i] = true;
                used += 1;
                if adj {
                    l.attack(w, c, t);
                    *dirs.entry(t).or_default() += 1;
                } else {
                    *claim.entry(s).or_default() += 1;
                    *dirs.entry(t).or_default() += 1;
                    if s == u.pos {
                        l.hold(w, c);
                    } else {
                        let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, s);
                        let p = route(g, d, u.pos);
                        l.go(w, c, &p);
                    }
                }
            }
        }
        self.reserve_posts(w, g, &own_cnt, &foe_cnt, &zoc, &threat, &free_res, &mut decided, &mut fields, &mut orders);

        // =============== 4.5 反冲击预备队：敌穿到我方线后 → 抽预备营最近的 4 连，凑够 >=3 方向 + 炮火压制后同时打 ===============
        // 预备营再从没派出去的连里抽人反冲击突破口
        {
            let mut breach: Option<(i32, Axial)> = None;
            for &ec in &foe_cells {
                let p = g.pos(ec);
                let (pc, _) = axial_to_offset(p);
                if (pc - self.line_col).abs() <= 1 || (pc - self.line_col) * fwd < 0 {
                    let d = hex_distance(p, my_hq);
                    if breach.is_none_or(|(bd, _)| d < bd) {
                        breach = Some((d, p));
                    }
                }
            }
            self.breach_cell = breach.map(|(_, p)| p);
            if let Some((_, bp)) = breach {
                let mut l = orders.leaf(8);
                let mut cand: Vec<(i32, Co)> = l
                    .cos(&self.org, &own_idx)
                    .into_iter()
                    .filter(|c| !decided[c.i()] && w.units[c.i()].strength > 0.0 && foot(w.units[c.i()].kind))
                    .map(|c| (hex_distance(w.units[c.i()].pos, bp), c))
                    .collect();
                cand.sort_by_key(|(d, _)| *d);
                let adj_own = w
                    .units
                    .iter()
                    .filter(|u| u.faction == me && u.strength > 0.0 && hex_distance(u.pos, bp) == 1)
                    .count();
                // 3 方向夹击才是 25.2 > 防 24 的跳变：凑够就同回合压上，凑不够先就位
                // 反冲击规模 4 → 8 连：4 连只够勉强凑 3 方向，被敌 4~6 路清格逐个吃掉。
                let go = adj_own + cand.iter().take(8).filter(|(d, _)| *d == 1).count() >= 3;
                for (d, c) in cand.iter().take(8) {
                    let (d, i) = (*d, c.i());
                    let u = &w.units[i];
                    decided[i] = true;
                    if d == 1 {
                        if go {
                            l.attack(w, c, bp);
                        } else {
                            l.hold(w, c);
                        }
                    } else {
                        let dest = bp
                            .neighbors()
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                            .min_by_key(|&b| (hex_distance(b, u.pos), axial_to_offset(b).1))
                            .unwrap_or(bp);
                        if dest == u.pos {
                            if go {
                                l.attack(w, c, bp);
                            }
                        } else {
                            let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                            let path = route(g, dd, u.pos);
                            l.go(w, c, &path);
                        }
                    }
                }
            }
        }

        // =============== 5.4 骑兵营 ===============
        self.cavalry(w, g, &own_cnt, &foe_cnt, &foe_units, &foe_cells, &zoc, &threat, &own_idx, &mut decided, &mut fields, &mut orders);

        // =============== 5.5 炮兵护卫连：护卫连指挥本连守炮 ===============
        {
            let gun_ids: Vec<String> = self.all_guns();
            let gun_row: i32 = {
                let rows: Vec<i32> = gun_ids
                    .iter()
                    .filter_map(|id| own_idx.get(id.as_str()))
                    .map(|&i| axial_to_offset(w.units[i].pos).1)
                    .collect();
                if rows.is_empty() { hq_row } else { rows.iter().sum::<i32>() / rows.len() as i32 }
            };
            let mut l = orders.leaf(23);
            let guards = l.cos(&self.org, &own_idx);
            let ng = self.org.members(23).len().max(1);
            for (idx, c) in guards.iter().enumerate() {
                let i = c.i();
                if decided[i] {
                    continue;
                }
                decided[i] = true;
                let u = &w.units[i];
                let is_guard = true;
                let near = foe_cells
                    .iter()
                    .map(|&c| (hex_distance(g.pos(c), u.pos), g.pos(c)))
                    .min_by_key(|&(d, _)| d);
                let reach = if is_guard { GUARD_REACH } else { 11 };
                // 护卫连守炮：只打贴到炮群 5 格内（或贴到护卫自己 5 格内）的敌兵，别看见线前敌人就离开炮群
                let near = if is_guard {
                    let gun_pts: Vec<Axial> = gun_ids.iter().filter_map(|gid| own_idx.get(gid.as_str()).map(|&gi| w.units[gi].pos)).collect();
                    near.filter(|(d, tgt)| {
                        *d <= reach && ((!GUARD_NEAR_GUN && *d <= GUARD_GUN_R) || (GUARD_NEAR_GUN && *d <= 1) || gun_pts.iter().any(|&gp| hex_distance(gp, *tgt) <= GUARD_GUN_R))
                    })
                } else {
                    near.filter(|(d, _)| *d <= reach)
                };
                if let Some((d, tgt)) = near {
                    if d == 1 {
                        l.attack(w, c, tgt);
                    } else {
                        let dest = tgt
                            .neighbors()
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                            .min_by_key(|&b| hex_distance(b, u.pos))
                            .unwrap_or(tgt);
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                        let p2 = route(g, dd, u.pos);
                        l.go(w, c, &p2);
                    }
                } else {
                    let k = (idx % 3) as i32 - 1;
                    let post = if is_guard {
                        // 护卫连各对一门炮：站在那门炮靠前线一侧 2 格（炮挪到哪跟到哪）
                        let gun_pts: Vec<Axial> = gun_ids.iter().filter_map(|gid| own_idx.get(gid.as_str()).map(|&gi| w.units[gi].pos)).collect();
                        if gun_pts.is_empty() {
                            let gcol = (hq_col + fwd * (self.line_col_distance().max(6) - 8)).clamp(2, w.cols - 3);
                            offset_to_axial(gcol, (gun_row + k * 4).clamp(1, w.rows - 2))
                        } else {
                            let gk2 = if GUARD_ENDS {
                                if idx % 2 == 0 { (idx / 2).min(gun_pts.len() - 1) } else { gun_pts.len().saturating_sub(1 + idx / 2) }
                            } else {
                                (idx * gun_pts.len() / ng + gun_pts.len() / (2 * ng)).min(gun_pts.len() - 1)
                            };
                            let gp = gun_pts[gk2];
                            let (gc, gr) = axial_to_offset(gp);
                            offset_to_axial((gc + fwd * GUARD_AHEAD).clamp(1, w.cols - 2), gr)
                        }
                    } else {
                        offset_to_axial((self.line_col - 2).clamp(1, w.cols - 2), (hq_row + k * 8).clamp(1, w.rows - 2))
                    };
                    if u.pos == post {
                        l.hold(w, c);
                    } else {
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                        let p2 = route(g, dd, u.pos);
                        l.go(w, c, &p2);
                    }
                }
            }
        }

        // =============== 5. 师属炮兵群 ===============
        let foe_gap = self
            .intel
            .values()
            .map(|r| (axial_to_offset(r.pos).0 - self.line_col).abs())
            .min()
            .unwrap_or(i32::MAX);
        let _ = foe_gap;
        let line_dist = self.line_col_distance().max(6);
        let fwd_c = (hq_col + fwd * (line_dist - 6)).clamp(2, w.cols - 3);
        // 炮位默认退到线后 9 列（敌炮射程 10，线后 6 列会被敌炮点名）；
        // 只在有目标够得着（敌炮兵或敌兵进了前出炮位射程）时才前出，带 60 回合滞回；
        // 没目标就退回线后 9 列，免得白挨敌炮点名。
        let art_seen = self.intel.values().any(|r| {
            w.tick - r.tick <= 50 && (axial_to_offset(r.pos).0 - fwd_c).abs() <= ARTILLERY.range + 2
        });
        if art_seen {
            self.gun_fwd_until = w.tick + 60;
        }
        let gun_back = if w.tick < self.gun_fwd_until { GUN_BACK_FWD } else { GUN_BACK_REAR };
        let art_c = (hq_col + fwd * (line_dist - gun_back)).clamp(2, w.cols - 3);
        let mut sum_r = 0.0;
        let mut sum_w = 0.0;
        for e in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            let (_, r) = axial_to_offset(e.pos);
            sum_r += r as f64 * e.strength.max(20.0);
            sum_w += e.strength.max(20.0);
        }
        let raw_focus_row = if sum_w > 0.0 { (sum_r / sum_w).round() as i32 } else { hq_row };
        // 滞回：敌重心挪不到 4 行就不重排炮位（否则每回合重算 → 炮一直挪窝、掉壕掉展开）
        let focus_row = match self.gun_center {
            Some(old) if (raw_focus_row - old).abs() < 4 => old,
            _ => {
                self.gun_center = Some(raw_focus_row);
                raw_focus_row
            }
        };
        let gun_ids: Vec<String> = self.all_guns();
        let gun_n = self.org.members(9).len() as i32;
                // 被 2+ 路贴着的哨位格旁的敌人 = 本回合大概率要冲的突击群，炮兵优先压制
        let mut hot: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for sl in &self.slots {
            let adj: Vec<usize> = sl
                .pos
                .neighbors()
                .into_iter()
                .filter_map(|p| g.cell(p))
                .filter(|&c| foe_cnt[c] > 0)
                .collect();
            if adj.len() >= 2 {
                for c in adj {
                    hot.insert(c);
                }
            }
        }
        // 集中炮火：全体炮兵打同一个目标 —— 选「贴着我方哨位、或贴线 1~3 格内集结的敌步兵堆」里最厚的
        let focus_cell: Option<Axial> = {
            let mut cand: Option<(f64, Axial)> = None;
            for &ec in &foe_cells {
                let epos = g.pos(ec);
                let units = &foe_units[&ec];
                let mut sc: f64 = units.iter().map(|&k| w.units[k].strength.max(0.0)).sum();
                let col = axial_to_offset(epos).0;
                let line_d = (col - self.line_col) * fwd; // >0 在战线前（敌侧）
                let inf_n = units.iter().filter(|&&k| foot(w.units[k].kind)).count();
                let cluster = epos
                    .neighbors()
                    .into_iter()
                    .filter(|&p| g.cell(p).is_some_and(|c| foe_cnt[c] > 0))
                    .count();
                if self.slots.iter().any(|sl| hex_distance(sl.pos, epos) <= 1) {
                    sc += 120.0;
                }
                // 线前火力拦阻：贴线 1~3 格内的敌步兵堆（尤其是几路攒在一起的集结格）优先集火
                if line_d >= 1 && line_d <= 3 && inf_n > 0 {
                    sc += 30.0 + 12.0 * units.len() as f64 + 8.0 * cluster as f64;
                }
                if cand.is_none_or(|(b, _)| sc > b) {
                    cand = Some((sc, epos));
                }
            }
            cand.map(|(_, p)| p)
        };
        // 全群反炮兵集火：射程内出现敌炮兵格时，所有能打到的炮都打同一格（先把敌炮打废），不挑步兵堆。
        // 目标粘住不放（art_target），直到格内敌炮被打光/打不到；选「格内敌炮兵力最高、能打到的炮最多、离战线最近」的。
        let art_focus: Option<Axial> = {
            let reach_of = |epos: Axial| -> usize {
                gun_ids
                    .iter()
                    .filter(|id| {
                        own_idx.get(id.as_str()).is_some_and(|&gi| {
                            let d = hex_distance(w.units[gi].pos, epos);
                            d >= 2 && d <= ARTILLERY.range
                        })
                    })
                    .count()
            };
            let mut cand: Option<(f64, Axial)> = None;
            for &ec in &foe_cells {
                let units = &foe_units[&ec];
                let art_str: f64 = units
                    .iter()
                    .filter(|&&k| w.units[k].kind == UnitKind::Artillery)
                    .map(|&k| w.units[k].strength.max(0.0))
                    .sum();
                if art_str <= 0.0 {
                    continue;
                }
                let epos = g.pos(ec);
                let reach = reach_of(epos);
                if reach == 0 {
                    continue;
                }
                let col = axial_to_offset(epos).0;
                let near_line = (col - self.line_col).abs();
                let mut sc = reach as f64 * 5.0 + art_str * 3.0 - near_line as f64;
                if self.art_target == Some(epos) {
                    sc += ART_STICK; // 粘住上一回合的反炮兵目标
                }
                if cand.is_none_or(|(b, _)| sc > b) {
                    cand = Some((sc, epos));
                }
            }
            let out = cand.map(|(_, p)| p);
            self.art_target = out;
            out
        };
        // 师按当前可见敌炮目标下发炮群任务。没有全群目标时恢复炮火支援。
        let gun_policy = if art_focus.is_some() {
            Policy::CounterBatteryFire
        } else {
            Policy::FireSupport
        };
        self.org.set_policy(0, 9, gun_policy);
        let mut remaining: HashMap<usize, f64> = HashMap::new();
        let mut bombarded: HashMap<Axial, i32> = HashMap::new();
        let mut any_bombard = false;
        // 炮兵群指挥本群的炮
        // 炮兵群指挥本群的炮，各团指挥团属炮（同一套选目标 / 集火逻辑，各自领指挥权）
        let gun_cos: Vec<Co> = [9usize, 2, 3, 4, 5].iter().flat_map(|&f| orders.leaf(f).cos(&self.org, &own_idx)).collect();
        let mut gun_retreat: Vec<Axial> = Vec::new();
        for (gk, c) in gun_cos.iter().enumerate() {
            let mut l = orders.by(c);
            let gi = c.i();
            decided[gi] = true;
            let u = &w.units[gi];
            let inf_close = foe_cells.iter().any(|&ec| {
                hex_distance(g.pos(ec), u.pos) <= 2
                    && foe_units[&ec].iter().any(|&k| foot(w.units[k].kind))
            });
            if inf_close {
                let back = neighbors_for(u.pos, me)
                    .into_iter()
                    .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                    .max_by_key(|&b| {
                        let min_e = foe_cells.iter().map(|&ec| hex_distance(g.pos(ec), b)).min().unwrap_or(10);
                        let crowd = if GUN_RETREAT_SPREAD {
                            40 * (g.cell(b).map(|c| own_cnt[c]).unwrap_or(0) + gun_retreat.iter().filter(|&&x| x == b).count() as i32)
                        } else {
                            0
                        };
                        min_e * 10 - hex_distance(b, my_hq) - crowd
                    });
                if let Some(b) = back {
                    gun_retreat.push(b);
                    l.step(w, c, b);
                    continue;
                }
            }
            let stack_f = stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            let my_atk = tpl(u.kind).attack * ratio(u) * stack_f;
            let mut best: Option<(f64, Axial)> = None;
            let mut best_art: Option<(f64, Axial)> = None;
            let mut urgent: Vec<Axial> = Vec::new();
            for &ec in &foe_cells {
                let epos = g.pos(ec);
                let d = hex_distance(u.pos, epos);
                if d < 2 || d > ARTILLERY.range {
                    continue;
                }
                let units = &foe_units[&ec];
                let mut total = 0.0;
                let mut has_art = false;
                let mut kills = 0.0;
                for &k in units {
                    let t = &w.units[k];
                    let rem = remaining.get(&k).copied().unwrap_or(t.strength);
                    if rem <= 0.0 {
                        continue;
                    }
                    let mut shot = casualties(my_atk, tpl(t.kind).defense * ratio(t)) * entrench_factor_art(t.entrench);
                    if t.deployed() {
                        shot *= DEPLOYED_ART_FACTOR;
                    }
                    total += shot.min(rem);
                    if shot * 0.9 >= rem {
                        kills += 1.0;
                    }
                    if t.kind == UnitKind::Artillery {
                        has_art = true;
                    }
                }
                if total <= 0.0 {
                    continue;
                }
                let mut sc = total * if has_art { 12.0 } else { 1.0 } + kills * if has_art { 30.0 } else { 8.0 };
                let d_hq = hex_distance(epos, my_hq);
                if d_hq <= 13 {
                    sc += (14 - d_hq) as f64 * 8.0;
                }
                if self.slots.iter().any(|s| hex_distance(s.pos, epos) <= 1) {
                    sc += 18.0;
                }
                // 线前火力拦阻：贴线 1~3 格内的敌步兵堆（集结格）优先拦阻射击
                let line_d = (axial_to_offset(epos).0 - self.line_col) * fwd;
                if line_d >= 1 && line_d <= 3 {
                    let inf_n = units.iter().filter(|&&k| foot(w.units[k].kind)).count();
                    let cluster = epos
                        .neighbors()
                        .into_iter()
                        .filter(|&p| g.cell(p).is_some_and(|c| foe_cnt[c] > 0))
                        .count();
                    if inf_n > 0 {
                        sc += 20.0 + 8.0 * (units.len().saturating_sub(1)) as f64 + 8.0 * cluster as f64;
                    }
                }
                if hot.contains(&ec) {
                    sc += 35.0;
                }
                if self.breach_cell == Some(epos) {
                    sc += 60.0;
                }
                if bombarded.contains_key(&epos) {
                    sc *= FOCUS_MULT;
                }
                if self.all_out && hex_distance(epos, foe_hq) <= 3 {
                    sc += 40.0;
                }
                if hot.contains(&ec) || self.breach_cell == Some(epos) || d_hq <= 13 {
                    urgent.push(epos);
                }
                if has_art && best_art.is_none_or(|(b, _)| sc > b) {
                    best_art = Some((sc, epos));
                }
                if best.is_none_or(|(b, _)| sc > b) {
                    best = Some((sc, epos));
                }
            }
            // 敌炮兵优先：射程内有敌炮兵格时不集火（集火 target 是步兵堆，会放着敌炮不管，被反炮兵打光）
            let best_is_art = best.is_some_and(|(_, t)| {
                g.cell(t).is_some_and(|c| foe_units.get(&c).is_some_and(|v| v.iter().any(|&k| w.units[k].kind == UnitKind::Artillery)))
            });
            let best = match (focus_cell, best) {
                (Some(fc), _) if !best_is_art && {
                    let d = hex_distance(u.pos, fc);
                    d >= 2 && d <= ARTILLERY.range
                } =>
                {
                    Some((1.0, fc))
                }
                (_, b) => b,
            };
            // 全群反炮兵集火优先：能打到选定的敌炮格就打它，跳过集火/挑堆逻辑
            let best = match (gun_policy, art_focus) {
                (Policy::CounterBatteryFire, Some(af)) if {
                    let d = hex_distance(u.pos, af);
                    d >= 2 && d <= ARTILLERY.range
                } =>
                {
                    Some((1.0, af))
                }
                _ => best,
            };
            // 逐门反炮兵：本来要打步兵、射程内又有没打够的敌炮 → 打炮（紧急步兵目标除外）
            let best = match (best, best_art) {
                (Some((_, t)), Some((sa, ta)))
                    if PER_GUN_CB && !self.all_out && t != ta && hex_distance(t, my_hq) > 3 && !g.cell(t).is_some_and(|c| foe_units.get(&c).is_some_and(|v| v.iter().any(|&k| w.units[k].kind == UnitKind::Artillery))) =>
                {
                    Some((sa, ta))
                }
                (b, _) => b,
            };
            if let Some((_, target)) = best {
                *bombarded.entry(target).or_default() += 1;
                let ec = g.cell(target).unwrap();
                for &k in &foe_units[&ec] {
                    let t = &w.units[k];
                    let mut shot = casualties(my_atk, tpl(t.kind).defense * ratio(t)) * entrench_factor_art(t.entrench);
                    if t.deployed() {
                        shot *= DEPLOYED_ART_FACTOR;
                    }
                    *remaining.entry(k).or_insert(t.strength) -= shot;
                }
                if u.bombard_target != Some(target) {
                    l.bombard(w, c, target);
                }
                any_bombard = true;
            } else if let Some(step) = (|| {
                // 不让炮闲着：射程外 3 格内有敌步兵、且那一带没有已知敌炮兵 → 前出一段去打
                let tgt = foe_cells
                    .iter()
                    .map(|&c| g.pos(c))
                    .filter(|&t| {
                        let d = hex_distance(t, u.pos);
                        d > ARTILLERY.range && d <= ARTILLERY.range + 3
                    })
                    .min_by_key(|&t| (hex_distance(t, u.pos), t.q, t.r))?;
                let foe_art_near = self.intel.values().any(|r| {
                    hex_distance(r.pos, tgt) <= ARTILLERY.range + 2
                        && w.units.iter().any(|e| e.faction != me && e.pos == r.pos && e.kind == UnitKind::Artillery)
                });
                let inf_near = foe_cells.iter().any(|&c| hex_distance(g.pos(c), u.pos) <= 5);
                if foe_art_near || inf_near {
                    return None;
                }
                Some(tgt)
            })() {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, step);
                let mut p = route(g, d, u.pos);
                let keep = p.iter().position(|&x| hex_distance(x, step) <= ARTILLERY.range).map(|k| k + 1).unwrap_or(p.len());
                p.truncate(keep);
                l.go(w, c, &p);
            } else if self.all_out && hex_distance(u.pos, foe_hq) > 8 {
                // 总攻：射程内没目标就往敌方大本营推进，推到 8 格内开火
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, foe_hq);
                let mut p = route(g, d, u.pos);
                let keep = p.iter().position(|&x| hex_distance(x, foe_hq) <= 8).map(|k| k + 1).unwrap_or(p.len());
                p.truncate(keep);
                l.go(w, c, &p);
            } else {
                let reg = self.org.form_of(&u.id).filter(|f| (2..=5).contains(f));
                let prow = match reg {
                    // 团属炮：本团三个营锚点行的中段，三门上下错开一行
                    Some(r) => {
                        let rows: Vec<i32> = self.forms[r].children.iter().filter(|&&b| !self.forms[b].dissolved).map(|&b| axial_to_offset(self.forms[b].anchor).1).collect();
                        let mid = if rows.is_empty() { hq_row } else { rows.iter().sum::<i32>() / rows.len() as i32 };
                        let j = self.org.members(r).iter().position(|x| x == &u.id).unwrap_or(0) as i32;
                        mid + j - 1
                    }
                    None if FIX_GUN_SLOT => focus_row - self.gun_n0 / 2 + self.gun_slot.get(&u.id).copied().unwrap_or(gk as i32),
                    None => focus_row - gun_n / 2 + gk as i32,
                }
                .clamp(1, w.rows - 2);
                let par = if FIX_GUN_SLOT { self.gun_slot.get(&u.id).copied().unwrap_or(gk as i32) as usize } else { gk };
                let pcol = if par % 2 == 0 { art_c } else { (art_c + fwd).clamp(2, w.cols - 3) };
                let post = offset_to_axial(pcol, prow);
                let stacked = GUN_UNSTACK && w.units.iter().filter(|o| o.faction == me && o.strength > 0.0 && o.kind == UnitKind::Artillery && o.pos == u.pos).count() > 1;
                if u.pos == post || (u.deployed() && hex_distance(u.pos, post) <= 2 && !stacked) {
                    // 已展开且炮位就在脚边：别为 1~2 格挪窝（挪一步就掉展开、掉所在格工事）
                    l.hold(w, c);
                } else {
                    let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                    let p = route(g, d, u.pos);
                    l.go(w, c, &p);
                }
            }
        }

        self.set_state(9, if any_bombard { State::Support } else { State::FirePrep }, w.tick);

        // 指挥链快照（回放用，桌面客户端的指挥链面板读它）：设了 DS_CHAIN_FILE 就每 8 回合把整棵树写进文件
        if w.tick % 8 == 0 {
            if let Ok(path) = std::env::var("DS_CHAIN_FILE") {
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    use std::io::Write;
                    let _ = writeln!(f, "=== {} ===\n{}", w.tick, self.chain_report(w));
                }
            }
        }

        orders.into_vec()
    }

    /// 整编（师令，每 12 回合）：哨位连按所在行重新切给四个团的 12 个营（北→南），不守哨位的营属连回预备营；
    /// 护卫连、反炮兵突击营缺编从预备营补。所有调动都由师（共同上级）办。
    fn refresh_org(&mut self, w: &World, me: Faction) {
        let alive: std::collections::HashSet<String> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.id.clone()).collect();
        self.org.discharge(|id| alive.contains(id));
        // 哨位连按行序切给「还没解散」的营（每营至少 DISSOLVE_MIN 连，不够就从最北/最南的营开始撤编）
        let mut su: Vec<(i32, String)> = Vec::new();
        for s in &self.slots {
            if let Some(id) = &s.owner {
                if alive.contains(id) {
                    su.push((axial_to_offset(s.pos).1, id.clone()));
                }
            }
        }
        su.sort_by_key(|(r, _)| *r);
        let n = su.len();
        let mut active: Vec<usize> = (10usize..22).filter(|&i| self.forms.get(i).is_some_and(|f| !f.dissolved)).collect();
        while active.len() > 1 && n < DISSOLVE_MIN * active.len() {
            let drop = if active.len() % 2 == 0 { active.remove(0) } else { active.pop().unwrap() };
            self.forms[drop].dissolved = true;
            self.forms[drop].state = State::Dissolved;
        }
        let m = active.len().max(1);
        let mut id_bat: HashMap<String, usize> = HashMap::new();
        for (k, &idx) in active.iter().enumerate() {
            let a = k * n / m;
            let b = (k + 1) * n / m;
            for (_, id) in &su[a..b] {
                id_bat.insert(id.clone(), idx);
            }
            let row = if a < b { su[(a + b) / 2].0 } else { axial_to_offset(self.forms[idx].anchor).1 };
            self.forms[idx].anchor = offset_to_axial(self.line_col, row);
        }
        for (_, id) in &su {
            self.org.transfer(0, id, id_bat[id]);
        }
        // 营里不守哨位的连（哨位被撤掉了）回预备营
        for b in 10usize..22 {
            for id in self.org.members(b).to_vec() {
                if !id_bat.contains_key(&id) {
                    self.org.transfer(0, &id, 8);
                }
            }
        }
        // 哨位归属：有人守的哨位归守它那个连的营；空哨位归同一列里行最近的有主哨位所在的营
        let mut sb: Vec<usize> = self.slots.iter().map(|s| s.owner.as_ref().and_then(|o| id_bat.get(o).copied()).unwrap_or(usize::MAX)).collect();
        for k in 0..sb.len() {
            if sb[k] == usize::MAX {
                let (c, r) = axial_to_offset(self.slots[k].pos);
                sb[k] = (0..self.slots.len())
                    .filter(|&o| self.slots[o].owner.as_ref().is_some_and(|x| id_bat.contains_key(x)) && axial_to_offset(self.slots[o].pos).0 == c)
                    .min_by_key(|&o| ((axial_to_offset(self.slots[o].pos).1 - r).abs(), o))
                    .map(|o| id_bat[self.slots[o].owner.as_ref().unwrap()])
                    .or_else(|| active.first().copied())
                    .unwrap_or(10);
            }
        }
        self.slot_bat = sb;
        for k in 0..4 {
            if (0..3).all(|j| self.forms[10 + 3 * k + j].dissolved) {
                self.forms[2 + k].dissolved = true;
                self.forms[2 + k].state = State::Dissolved;
                // 团撤编：团属炮由师划回炮兵群
                for id in self.org.members(2 + k).to_vec() {
                    self.org.transfer(0, &id, 9);
                }
            }
        }
        // 炮兵护卫连：缺编时师从预备营调离炮群最近的连补齐 GUARD_N 个
        let unit_of = |id: &str| w.units.iter().find(|u| u.id == id);
        if self.org.members(23).len() < GUARD_N {
            let gun_pos: Vec<Axial> = self.all_guns().iter().filter_map(|id| unit_of(id).map(|u| u.pos)).collect();
            let center = if gun_pos.is_empty() {
                self.my_hq
            } else {
                let pts: Vec<(i32, i32)> = gun_pos.iter().map(|p| axial_to_offset(*p)).collect();
                offset_to_axial(pts.iter().map(|p| p.0).sum::<i32>() / pts.len() as i32, pts.iter().map(|p| p.1).sum::<i32>() / pts.len() as i32)
            };
            while self.org.members(23).len() < GUARD_N {
                let res = self.org.members(8);
                let Some(id) = res
                    .iter()
                    .enumerate()
                    .filter(|(_, id)| unit_of(id).is_some_and(|u| foot(u.kind)))
                    .min_by_key(|(k, id)| (unit_of(id).map(|u| hex_distance(u.pos, center)).unwrap_or(999), *k))
                    .map(|(_, id)| id.clone())
                else {
                    break;
                };
                self.org.transfer(0, &id, 23);
            }
        }
        // 反炮兵突击营：缺编时师从预备营调最强的连补齐 STRIKE_N 个
        while self.org.members(24).len() < STRIKE_N && !(WAVE && self.posture == 1) && !(LEDGER && self.led_pause > 0 && self.posture == 1) {
            let res = self.org.members(8);
            let Some(id) = (0..res.len())
                .filter(|&k| unit_of(&res[k]).is_some_and(|u| foot(u.kind)))
                .max_by(|&a, &b| {
                    let sa = unit_of(&res[a]).map(|u| u.strength).unwrap_or(0.0);
                    let sb = unit_of(&res[b]).map(|u| u.strength).unwrap_or(0.0);
                    sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal).then(b.cmp(&a))
                })
                .map(|k| res[k].clone())
            else {
                break;
            };
            self.org.transfer(0, &id, 24);
        }
    }

    /// 没分到任务的预备连回待命点
    #[allow(clippy::too_many_arguments)]
    fn reserve_posts(&self, w: &World, g: Grid, own_cnt: &[i32], foe_cnt: &[i32], zoc: &[bool], threat: &[i32], free_res: &[Co], decided: &mut [bool], fields: &mut HashMap<usize, Vec<i32>>, orders: &mut Orders) {
        let fwd = self.fwd;
        let hq_row = axial_to_offset(self.my_hq).1;
        let mut l = orders.leaf(8);
        // 其余预备队回待命点：线后 4~5 列铺开成一格一个连——别再 42 个连挤在 5 个格子里挨炮
        let mut res_posts: Vec<Axial> = Vec::new();
        for back in [4, 5] {
            let col = (self.line_col - fwd * back).clamp(2, w.cols - 3);
            for r in (hq_row - 10).max(1)..=(hq_row + 10).min(w.rows - 2) {
                let p = offset_to_axial(col, r);
                if g.cell(p).is_some_and(|c| own_cnt[c] == 0 || free_res.iter().any(|f| w.units[f.i()].pos == p)) {
                    res_posts.push(p);
                }
            }
        }
        if res_posts.is_empty() {
            res_posts.push(offset_to_axial((self.line_col - fwd * 4).clamp(2, w.cols - 3), hq_row.clamp(1, w.rows - 2)));
        }
        let mut used_posts = vec![0usize; res_posts.len()];
        for c in free_res {
            let i = c.i();
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            let k = (0..res_posts.len()).min_by_key(|&k| (used_posts[k], hex_distance(u.pos, res_posts[k]))).unwrap();
            used_posts[k] += 1;
            let p = res_posts[k];
            if u.pos == p {
                l.hold(w, c);
            } else {
                let d = field_get(fields, g, foe_cnt, zoc, threat, p);
                let path = route(g, d, u.pos);
                l.go(w, c, &path);
            }
        }

    }

    /// 骑兵营：师按敌情给它下一个 Policy，营自己指挥本营的连执行。
    /// 截击（保炮 / 保大本营）> 袭击敌炮 > 炮群后待命。只用看得见的敌军。
    #[allow(clippy::too_many_arguments)]
    fn cavalry(&mut self, w: &World, g: Grid, own_cnt: &[i32], foe_cnt: &[i32], foe_units: &HashMap<usize, Vec<usize>>, foe_cells: &[usize], zoc: &[bool], threat: &[i32],
               own_idx: &HashMap<&str, usize>, decided: &mut [bool], fields: &mut HashMap<usize, Vec<i32>>, orders: &mut Orders) {
        let fwd = self.fwd;
        let mut l = orders.leaf(25);
        let cos: Vec<Co> = l.cos(&self.org, own_idx).into_iter().filter(|c| !decided[c.i()] && !w.is_routing(&w.units[c.i()].id)).collect();
        if cos.is_empty() {
            return;
        }
        let col = |p: Axial| axial_to_offset(p).0;
        let ratio = |i: usize| w.units[i].morale / tpl(w.units[i].kind).max_morale.max(1.0);
        let fit: Vec<usize> = cos.iter().map(|c| c.i()).filter(|&i| ratio(i) >= CAV_FIT).collect();
        let guns: Vec<Axial> = self.all_guns().iter().filter_map(|id| own_idx.get(id.as_str())).map(|&i| w.units[i].pos).collect();
        let near_gun = |p: Axial| guns.iter().map(|&q| hex_distance(p, q)).min().unwrap_or(99);
        let eta = |p: Axial| fit.iter().map(|&i| hex_distance(w.units[i].pos, p)).min().unwrap_or(99);
        // 某格 r 格内还能打的敌步骑连数
        let foot_near = |p: Axial, r: i32| -> usize {
            foe_cells.iter().filter(|&&c| hex_distance(g.pos(c), p) <= r).map(|c| foe_units[c].iter().filter(|&&k| foot(w.units[k].kind)).count()).sum()
        };
        let keep = |id: &str| self.cav_target.as_deref() == Some(id);
        let mut mission: Option<(Policy, usize)> = None;
        if fit.len() >= 2 {
            mission = foe_cells
                .iter()
                .flat_map(|c| foe_units[c].iter().copied())
                .filter(|&k| foot(w.units[k].kind))
                .filter_map(|k| {
                    let u = &w.units[k];
                    let (dg, dh, slack) = (near_gun(u.pos), hex_distance(u.pos, self.my_hq), if keep(&u.id) { 2 } else { 0 });
                    let behind = (col(u.pos) - self.line_col) * fwd <= 0;
                    let hit = dg <= CAV_GUN_R + slack || behind && dh <= CAV_HQ_R + slack;
                    let ok = hit && (col(u.pos) - self.line_col) * fwd <= 2 && foot_near(u.pos, 2) <= CAV_CROWD && eta(u.pos) <= CAV_ETA + slack;
                    ok.then(|| (dg.min(dh) - 2 * slack, u.id.clone(), k))
                })
                .min()
                .map(|(_, _, k)| (Policy::CavIntercept, k));
        }
        // 袭击敌炮走的路：敌步骑相邻格一律不进
        let mut safe_cnt: Vec<i32> = Vec::new();
        if mission.is_none() && self.posture == 1 && fit.iter().filter(|&&i| ratio(i) >= if self.cav_target.is_some() { 0.6 } else { 0.8 }).count() >= if self.cav_target.is_some() { 2 } else { 3 } {
            mission = foe_cells
                .iter()
                .flat_map(|c| foe_units[c].iter().copied())
                .filter(|&k| w.units[k].kind == UnitKind::Artillery)
                .filter_map(|k| {
                    let u = &w.units[k];
                    let e = eta(u.pos);
                    let others = foe_cells.iter().filter(|&&c| hex_distance(g.pos(c), u.pos) <= 10).map(|c| foe_units[c].iter().filter(|&&j| w.units[j].kind == UnitKind::Artillery).count()).sum::<usize>();
                    let ok = foot_near(u.pos, 2) == 0 && foot_near(u.pos, 4) <= 1 && e <= CAV_RAID_R && others <= CAV_RAID_GUNS + 1;
                    ok.then(|| (e + others as i32 - if keep(&u.id) { 4 } else { 0 }, u.id.clone(), k))
                })
                .min()
                .map(|(_, _, k)| (Policy::CavRaid, k));
            if mission.is_some() {
                safe_cnt = foe_cnt.to_vec();
                for &c in foe_cells {
                    if foe_units[&c].iter().any(|&k| foot(w.units[k].kind)) {
                        for nb in g.pos(c).neighbors() {
                            if let Some(n) = g.cell(nb) {
                                safe_cnt[n] = safe_cnt[n].max(1);
                            }
                        }
                    }
                }
            }
        }
        // 师下令
        self.org.set_policy(0, 25, mission.map_or(Policy::CavReserve, |m| m.0));
        self.set_state(25, if mission.is_some() { State::Assault } else { State::Reserve }, w.tick);
        self.cav_target = mission.map(|(_, k)| w.units[k].id.clone());
        let (rows, cols): (Vec<i32>, Vec<i32>) = guns.iter().map(|&p| { let (c, r) = axial_to_offset(p); (r, c) }).unzip();
        let (gr, gc) = if rows.is_empty() { let (c, r) = axial_to_offset(self.my_hq); (r, c + fwd * 6) } else { (rows.iter().sum::<i32>() / rows.len() as i32, cols.iter().sum::<i32>() / cols.len() as i32) };
        let mut claim: Vec<Axial> = Vec::new();
        let mut order: Vec<&Co> = cos.iter().collect();
        if let Some((_, k)) = mission {
            order.sort_by_key(|c| (hex_distance(w.units[c.i()].pos, w.units[k].pos), c.i()));
        }
        for (n, c) in order.into_iter().enumerate() {
            let i = c.i();
            decided[i] = true;
            let u = &w.units[i];
            if let (Some((pol, k)), true) = (mission, ratio(i) >= CAV_FIT) {
                let t = w.units[k].pos;
                if hex_distance(u.pos, t) == 1 {
                    let dirs = t.neighbors().into_iter().filter(|&b| g.cell(b).is_some_and(|c| own_cnt[c] > 0)).count() as i32;
                    let weak = w.units[k].strength < 50.0 || w.units[k].morale < 8.0;
                    if pol != Policy::CavIntercept || dirs >= CAV_DIRS || weak && dirs >= 2 {
                        l.attack(w, c, t);
                    } else {
                        l.hold(w, c);
                    }
                    claim.push(u.pos);
                    continue;
                }
                let dest = t
                    .neighbors()
                    .into_iter()
                    .filter(|b| g.cell(*b).is_some_and(|c| foe_cnt[c] == 0 && (safe_cnt.is_empty() || safe_cnt[c] == 0)) && !claim.contains(b))
                    .min_by_key(|&b| (hex_distance(b, u.pos), b.q, b.r));
                if let Some(dest) = dest {
                    let path = if safe_cnt.is_empty() { route(g, field_get(fields, g, foe_cnt, zoc, threat, dest), u.pos) } else { route(g, &build_field(g, dest, &safe_cnt, zoc, threat), u.pos) };
                    if dest == u.pos {
                        l.hold(w, c);
                        claim.push(dest);
                        continue;
                    } else if !path.is_empty() {
                        l.go(w, c, &path);
                        claim.push(dest);
                        continue;
                    }
                }
            }
            // 待命：炮群后 back 列，按 -6/-2/2/6 行铺开
            let post = offset_to_axial((gc - fwd * CAV_BACK).clamp(2, w.cols - 3), (gr + 4 * (n as i32 % 4) - 6).clamp(1, w.rows - 2));
            if u.pos == post {
                l.hold(w, c);
            } else {
                let path = route(g, field_get(fields, g, foe_cnt, zoc, threat, post), u.pos);
                l.go(w, c, &path);
            }
        }
    }

    /// 状态的中文名（指挥链面板显示用）
    pub fn state_cn(st: State) -> &'static str {
        match st {
            State::Command => "指挥",
            State::Scout => "侦察",
            State::AllOut => "总攻",
            State::Garrison => "守备",
            State::Hold => "固守",
            State::Engage => "接敌",
            State::Refit => "休整",
            State::CounterPush => "反击",
            State::Assault => "强攻",
            State::Reserve => "预备",
            State::Reinforce => "增援",
            State::Counter => "反冲击",
            State::FirePrep => "炮火准备",
            State::Support => "炮火支援",
            State::Dissolved => "解散",
        }
    }

    /// 编制表里被拒绝的越级操作次数（应当永远是 0）
    pub fn chain_refused(&self) -> u64 {
        self.org.refused()
    }

    /// 指令时间表用：每个编队（没解散的）的 (名字, 层级, 上级, 策略, 状态, 直属连 id)。只读，不影响决策。
    pub fn formation_table(&self) -> Vec<(String, u8, Option<usize>, String, String, Vec<String>)> {
        self.forms
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.dissolved)
            .map(|(i, f)| {
                (
                    f.name.to_string(),
                    f.level,
                    f.parent,
                    self.org.policy(i).cn().to_string(),
                    if f.sortie { "出击".to_string() } else { Ai::state_cn(f.state).to_string() },
                    self.org.members(i).to_vec(),
                )
            })
            .collect()
    }

    /// 指挥链快照（调试/展示用）：每行一个建制单位，带层级缩进、中文状态、
    /// 包含的全部连里「活着/编制」的步兵与炮兵数。
    pub fn chain_report(&self, w: &World) -> String {
        fn tally(i: usize, forms: &[Formation], org: &Org<Policy>, w: &World, acc: &mut [i32; 4], ids: &mut Vec<String>) {
            let f = &forms[i];
            for id in org.members(i) {
                ids.push(id.clone());
                if let Some(u) = w.units.iter().find(|u| &u.id == id) {
                    let base = match u.kind {
                        UnitKind::Infantry | UnitKind::Cavalry | UnitKind::Transport => 0,
                        UnitKind::Artillery => 2,
                    };
                    acc[base + 1] += 1;
                    if u.strength > 0.0 {
                        acc[base] += 1;
                    }
                }
            }
            for &c in &f.children {
                if c < forms.len() {
                    tally(c, forms, org, w, acc, ids);
                }
            }
        }
        fn walk(forms: &[Formation], org: &Org<Policy>, i: usize, depth: usize, w: &World, out: &mut String) {
            let f = &forms[i];
            if f.dissolved {
                return;
            }
            let mut acc = [0i32; 4]; // 步活, 步编, 炮活, 炮编
            let mut ids: Vec<String> = Vec::new();
            tally(i, forms, org, w, &mut acc, &mut ids);
            // 行尾「｜连:」列出本编队及全部下属编队的连（客户端点选编队时高亮这些部队，显示时藏起来）
            out.push_str(&format!(
                "{}{} (L{},上级{:?}) [{}] 步{}/{} 炮{}/{} 锚点({},{}) 策略={}｜连:{}\n",
                "  ".repeat(depth),
                f.name,
                f.level,
                f.parent,
                if f.sortie { "出击" } else { Ai::state_cn(f.state) },
                acc[0], acc[1], acc[2], acc[3],
                axial_to_offset(f.anchor).0,
                axial_to_offset(f.anchor).1,
                org.policy(i).cn(),
                ids.join(",")
            ));
            for &c in &f.children {
                if c < forms.len() {
                    walk(forms, org, c, depth + 1, w, out);
                }
            }
        }
        let mut out = String::new();
        if !self.forms.is_empty() {
            walk(&self.forms, &self.org, 0, 0, w, &mut out);
        }
        out
    }

    /// 师部每 12 回合根据预备兵力决定防御姿态，团部向各营下发。
    /// 固守期间，团部可令剩两连或更少的营撤下，由预备营顶替。
    fn directives(&mut self) {
        if self.forms.is_empty() {
            return;
        }
        let reserves = self.org.members(8).len();
        // 师定自己的姿态，并给四个团下令
        let (div_policy, line_policy) = if reserves < 4 { (Policy::DefenceInDepth, Policy::DefenceInDepth) } else { (Policy::Command, Policy::HoldLine) };
        self.org.set_policy(0, 0, div_policy);
        for regiment in 2..=5 {
            self.org.set_policy(0, regiment, line_policy);
            // 团给自己的三个营下令：只剩 1 个连的营撤二线整补
            let regiment_policy = self.org.policy(regiment);
            for battalion in self.forms[regiment].children.clone() {
                let p = if regiment_policy == Policy::HoldLine && self.org.members(battalion).len() <= 1 { Policy::Refit } else { regiment_policy };
                self.org.set_policy(regiment, battalion, p);
            }
        }
    }

    fn set_state(&mut self, idx: usize, st: State, tick: i32) {
        if let Some(f) = self.forms.get_mut(idx) {
            if f.state != st {
                f.state = st;
                f.since = tick;
            }
        }
    }

    /// 每回合刷新指挥链状态（师、守备营、步兵旅三营、突击支队两营）。
    fn update_states(&mut self, w: &World, foe_units: &HashMap<usize, Vec<usize>>, own_idx: &HashMap<&str, usize>, my_hq: Axial, tick: i32) {
        let g = Grid::of(w);
        self.org.discharge(|id| own_idx.contains_key(id));
        self.set_state(0, if self.all_out { State::AllOut } else { State::Command }, tick);
        let foe_pos: Vec<Axial> = foe_units.keys().map(|&c| g.pos(c)).collect();
        let hq_threat = foe_pos.iter().any(|&p| hex_distance(p, my_hq) <= 8);
        self.set_state(1, if hq_threat { State::Engage } else { State::Garrison }, tick);
        // 12 个营（10..=21）
        for idx in 10usize..22 {
            let mut contact = false;
            let mut cur = State::Hold;
            let mut since = tick;
            if let Some(f) = self.forms.get(idx) {
                cur = f.state;
                since = f.since;
                for id in self.org.members(idx) {
                    if let Some(&ui) = own_idx.get(id.as_str()) {
                        let p = w.units[ui].pos;
                        if foe_pos.iter().any(|&e| hex_distance(e, p) <= 2) {
                            contact = true;
                            break;
                        }
                    }
                }
            }
            let next = if contact {
                if cur == State::Engage && tick - since >= 20 {
                    State::CounterPush
                } else if cur == State::CounterPush {
                    State::CounterPush
                } else {
                    State::Engage
                }
            } else {
                State::Hold
            };
            if !self.forms.get(idx).is_some_and(|f| f.dissolved) {
                self.set_state(idx, next, tick);
            }
        }
        self.dissolve_small(w, own_idx, tick);
        // 4 个团：汇总各自 3 个营
        for k in 0..4usize {
            let kids = [10 + 3 * k, 11 + 3 * k, 12 + 3 * k];
            let has = |forms: &[Formation], want: State| kids.iter().any(|&i| forms.get(i).is_some_and(|f| f.state == want));
            let st = if has(&self.forms, State::CounterPush) {
                State::CounterPush
            } else if has(&self.forms, State::Engage) {
                State::Engage
            } else {
                State::Hold
            };
            if kids.iter().all(|&i| self.forms.get(i).is_none_or(|f| f.dissolved)) {
                if let Some(f) = self.forms.get_mut(2 + k) {
                    f.dissolved = true;
                }
                self.set_state(2 + k, State::Dissolved, tick);
            } else {
                self.set_state(2 + k, st, tick);
            }
        }
        // 侦察营
        for idx in [6usize, 7] {
            self.set_state(idx, State::Scout, tick);
        }
    }

    /// 出击：营（及其所在团）没接敌、或附近敌兵少于我方，营里够强的连离开哨位去围歼；
    /// 射程内有敌炮兵就直接突击炮兵。每营留最弱的 1 个连守哨位（目标全是炮兵时不留）。
    #[allow(clippy::too_many_arguments)]
    fn sortie(
        &mut self,
        w: &World,
        g: Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        own_idx: &HashMap<&str, usize>,
        foe_cells: &[usize],
        zoc: &[bool],
        threat: &[i32],
        s_lo: &[i32; 3],
        s_hi: &[i32; 3],
        fields: &mut HashMap<usize, Vec<i32>>,
        orders: &mut Orders,
    ) {
        for f in self.forms.iter_mut() {
            f.sortie = false;
        }
        let slot_owner: std::collections::HashSet<&str> =
            self.slots.iter().filter_map(|s| s.owner.as_deref()).collect();
        let fwd = self.fwd;
        // 我方炮兵正在轰击的格子（上回合下的炮击命令）；炮兵是否稳固
        let my_guns: Vec<usize> = self.all_guns().iter().filter_map(|id| own_idx.get(id.as_str()).copied()).collect();
        let shelled_cells: std::collections::HashSet<Axial> = my_guns.iter().filter_map(|&i| w.units[i].bombard_target).collect();
        let guns_secure = !my_guns.is_empty()
            && !my_guns.iter().any(|&i| {
                foe_cells.iter().any(|&c| {
                    hex_distance(g.pos(c), w.units[i].pos) <= 4 && foe_units[&c].iter().any(|&j| foot(w.units[j].kind))
                })
            });
        let mut taken: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for idx in 10usize..22 {
            let Some(f) = self.forms.get(idx) else { continue };
            if f.dissolved || self.org.policy(idx) != Policy::HoldLine {
                continue;
            }
            // 团里三个营都没接敌 → 团「没事干」，看得更远
            let reg = f.parent.unwrap_or(0);
            let idle_reg = self.forms.get(reg).is_some_and(|r| {
                r.children.iter().all(|&c| self.forms.get(c).is_none_or(|b| b.dissolved || b.state == State::Hold))
            });
            // 营指挥本营的连出击
            let mut l = orders.leaf(idx);
            let mut comps: Vec<usize> = self
                .org
                .members(idx)
                .iter()
                .filter(|id| slot_owner.contains(id.as_str()))
                .filter_map(|id| own_idx.get(id.as_str()).copied())
                .filter(|&i| {
                    let u = &w.units[i];
                    foot(u.kind) && u.strength >= SORTIE_MIN_RATIO * tpl(u.kind).max_strength && !taken.contains(&i)
                })
                .collect();
            if comps.is_empty() {
                continue;
            }
            // 收拢扇区（敌集火）里的营不出击
            let in_fort = comps.iter().any(|&i| {
                let r = axial_to_offset(w.units[i].pos).1;
                (0..3).any(|si| self.fortify[si] && r >= s_lo[si] && r <= s_hi[si])
            });
            if in_fort {
                continue;
            }
            let (mut cc, mut rr) = (0i32, 0i32);
            for &i in &comps {
                let (c, r) = axial_to_offset(w.units[i].pos);
                cc += c;
                rr += r;
            }
            let center = offset_to_axial(cc / comps.len() as i32, rr / comps.len() as i32);
            let radius = if idle_reg { SORTIE_R_IDLE } else { SORTIE_R };
            let mut targets: Vec<Axial> = Vec::new();
            let mut foe_str = 0.0;
            let mut art_hit = false;
            let mut inf_hit = false;
            for &c in foe_cells {
                let t = g.pos(c);
                let depth = (axial_to_offset(t).0 - self.line_col) * fwd;
                if depth > SORTIE_DEPTH {
                    continue;
                }
                let d = hex_distance(t, center);
                let has_art = foe_units[&c].iter().any(|&j| w.units[j].kind == UnitKind::Artillery);
                if d <= radius || (has_art && d <= SORTIE_R_ART) {
                    targets.push(t);
                    for &j in &foe_units[&c] {
                        let e = &w.units[j];
                        // 只有炮兵算「炮兵目标」；骑兵按步兵算；运输队不算威胁
                        if e.kind == UnitKind::Artillery {
                            foe_str += 0.3 * e.strength * supply_factor(e.supply, tpl(e.kind).max_supply);
                            art_hit = true;
                        } else if foot(e.kind) {
                            foe_str += e.strength * supply_factor(e.supply, tpl(e.kind).max_supply);
                            inf_hit = true;
                        }
                    }
                }
            }
            if targets.is_empty() {
                continue;
            }
            let own_str: f64 = w
                .units
                .iter()
                .filter(|u| u.faction != w.units[comps[0]].faction.enemy() && u.strength > 0.0 && foot(u.kind))
                .filter(|u| hex_distance(u.pos, center) <= radius)
                .map(eff)
                .sum();
            // 炮兵稳固（我方炮 4 格内没敌步兵）且附近有正挨我方炮击的敌格 → 每营派 1~2 个连去收拾
            let shelled: Vec<Axial> = if guns_secure {
                let best_mine = comps.iter().map(|&i| w.units[i].strength).fold(0.0f64, f64::max);
                targets
                    .iter()
                    .copied()
                    .filter(|t| shelled_cells.contains(t))
                    .filter(|&t| {
                        // 只收拾被炮打残的：格里最强的敌连不到我方最强出击连的一半
                        let lead = foe_units[&g.cell(t).unwrap()].iter().map(|&j| w.units[j].strength).fold(0.0f64, f64::max);
                        lead < 0.5 * best_mine
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let follow_up = !shelled.is_empty();
            if !(art_hit || own_str >= SORTIE_ODDS * foe_str || follow_up) {
                continue;
            }
            if follow_up && !art_hit && own_str < SORTIE_ODDS * foe_str {
                targets = shelled;
                comps.sort_by(|&a, &b| w.units[b].strength.partial_cmp(&w.units[a].strength).unwrap().then(a.cmp(&b)));
                comps.truncate(FOLLOW_UP_MAX);
                for &i in &comps {
                    let u = &w.units[i];
                    let Some((t, s2, adj)) = self.best_attack_slot(w, g, own_cnt, foe_cnt, foe_units, &targets, &HashMap::new(), &HashMap::new(), center, 60.0, u) else { continue };
                    let Some(c) = l.co(&self.org, own_idx, &u.id) else { continue };
                    l.cancel(w, &c);
                    taken.insert(i);
                    self.forms[idx].sortie = true;
                    if adj {
                        l.attack(w, &c, t);
                    } else if s2 != u.pos {
                        let d = field_get(fields, g, foe_cnt, zoc, threat, s2);
                        let p = route(g, d, u.pos);
                        l.go(w, &c, &p);
                    } else {
                        l.hold(w, &c);
                    }
                }
                continue;
            }
            // 敌炮兵可打时只突击炮兵格；否则围歼附近的步兵
            if art_hit && own_str < SORTIE_ODDS * foe_str {
                targets.retain(|&t| foe_units[&g.cell(t).unwrap()].iter().any(|&j| w.units[j].kind == UnitKind::Artillery));
            }
            comps.sort_by(|&a, &b| w.units[a].strength.partial_cmp(&w.units[b].strength).unwrap().then(a.cmp(&b)));
            if inf_hit {
                // 营里较弱的一半留在哨位上维持控制区，强的一半出击（防止被调虎离山打穿）
                let keep = comps.len().div_ceil(2);
                comps.drain(..keep);
            }
            let mut dirs: HashMap<Axial, i32> = HashMap::new();
            for &t in &targets {
                let d = t.neighbors().iter().filter(|&&nb| g.cell(nb).is_some_and(|c| own_cnt[c] > 0)).count() as i32;
                dirs.insert(t, d);
            }
            let mut claim: HashMap<Axial, i32> = HashMap::new();
            let mut sent = false;
            for &i in &comps {
                let u = &w.units[i];
                let Some((t, s, adj)) = self.best_attack_slot(w, g, own_cnt, foe_cnt, foe_units, &targets, &dirs, &claim, center, 60.0, u)
                else {
                    continue;
                };
                let Some(c) = l.co(&self.org, own_idx, &u.id) else { continue };
                l.cancel(w, &c);
                taken.insert(i);
                sent = true;
                *dirs.entry(t).or_default() += 1;
                if adj {
                    l.attack(w, &c, t);
                } else {
                    *claim.entry(s).or_default() += 1;
                    if s == u.pos {
                        l.hold(w, &c);
                    } else {
                        let d = field_get(fields, g, foe_cnt, zoc, threat, s);
                        let p = route(g, d, u.pos);
                        l.go(w, &c, &p);
                    }
                }
            }
            if sent {
                self.forms[idx].sortie = true;
            }
        }
        // ---- 团级：团里一大半连没接敌、本团也没营在出击 → 留 HOLD_MIN 守线，其余自动找最近的敌人
        //      （看得见的敌军优先；看不见就按情报里记着的位置摸过去）
        let ghosts: Vec<Axial> = self
            .intel
            .values()
            .filter(|r| r.tick < w.tick && g.cell(r.pos).is_some_and(|c| foe_cnt[c] == 0))
            .map(|r| r.pos)
            .collect();
        let line_col = self.line_col;
        let depth_of = |t: Axial| (axial_to_offset(t).0 - line_col) * fwd;
        for k in 0..4usize {
            let reg = 2 + k;
            if self.forms.get(reg).is_none_or(|r| r.dissolved) {
                continue;
            }
            let kids: Vec<usize> = self.forms[reg].children.iter().copied().filter(|&b| self.forms.get(b).is_some_and(|f| !f.dissolved)).collect();
            if kids.iter().any(|&b| self.forms[b].sortie || self.org.policy(b) != Policy::HoldLine) {
                continue;
            }
            let mut comps: Vec<(usize, usize)> = Vec::new();
            for &b in &kids {
                for id in self.org.members(b) {
                    if !slot_owner.contains(id.as_str()) {
                        continue;
                    }
                    if let Some(&i) = own_idx.get(id.as_str()) {
                        if foot(w.units[i].kind) && !taken.contains(&i) {
                            comps.push((i, b));
                        }
                    }
                }
            }
            let n = comps.len();
            if n == 0 {
                continue;
            }
            let in_fort = comps.iter().any(|&(i, _)| {
                let r = axial_to_offset(w.units[i].pos).1;
                (0..3).any(|si| self.fortify[si] && r >= s_lo[si] && r <= s_hi[si])
            });
            let in_contact = |i: usize| foe_cells.iter().any(|&c| hex_distance(g.pos(c), w.units[i].pos) <= 2);
            let contact = comps.iter().filter(|&&(i, _)| in_contact(i)).count();
            if in_fort || contact * 2 >= n {
                continue;
            }
            let (mut cc, mut rr) = (0i32, 0i32);
            for &(i, _) in &comps {
                let (c, r) = axial_to_offset(w.units[i].pos);
                cc += c;
                rr += r;
            }
            let center = offset_to_axial(cc / n as i32, rr / n as i32);
            let mut cand: Vec<(i32, Axial)> =
                foe_cells.iter().map(|&c| g.pos(c)).filter(|&t| depth_of(t) <= HUNT_DEPTH).map(|t| (hex_distance(t, center), t)).collect();
            cand.sort_by_key(|&(d, t)| (d, t.q, t.r));
            let targets: Vec<Axial> = cand.iter().take(6).map(|&(_, t)| t).collect();
            let march_to = if targets.is_empty() {
                ghosts.iter().copied().filter(|&p| depth_of(p) <= HUNT_DEPTH).min_by_key(|&p| (hex_distance(p, center), p.q, p.r))
            } else {
                None
            };
            if targets.is_empty() && march_to.is_none() {
                continue;
            }
            let goal_pts: Vec<Axial> = if targets.is_empty() { vec![march_to.unwrap()] } else { targets.clone() };
            let near = |p: Axial| goal_pts.iter().map(|&t| hex_distance(t, p)).min().unwrap_or(99);
            let mut free: Vec<(usize, usize)> = comps
                .iter()
                .copied()
                .filter(|&(i, _)| !in_contact(i) && w.units[i].strength >= SORTIE_MIN_RATIO * tpl(UnitKind::Infantry).max_strength)
                .collect();
            free.sort_by_key(|&(i, _)| (near(w.units[i].pos), i));
            let hold = (n as f64 * HOLD_MIN).ceil() as usize;
            let go_n = n.saturating_sub(hold.max(contact));
            let mut dirs: HashMap<Axial, i32> = HashMap::new();
            for &t in &targets {
                let d = t.neighbors().iter().filter(|&&nb| g.cell(nb).is_some_and(|c| own_cnt[c] > 0)).count() as i32;
                dirs.insert(t, d);
            }
            let mut claim: HashMap<Axial, i32> = HashMap::new();
            for &(i, b) in free.iter().take(go_n) {
                let u = &w.units[i];
                // 团令本团的营派连去找敌：命令由各连所在的营下达
                let mut l = orders.leaf(b);
                let Some(c) = l.co(&self.org, own_idx, &u.id) else { continue };
                if let Some(goal) = march_to {
                    l.cancel(w, &c);
                    taken.insert(i);
                    self.forms[b].sortie = true;
                    let d = field_get(fields, g, foe_cnt, zoc, threat, goal);
                    let p = route(g, d, u.pos);
                    l.go(w, &c, &p);
                    continue;
                }
                let Some((t, s, adj)) = self.best_attack_slot(w, g, own_cnt, foe_cnt, foe_units, &targets, &dirs, &claim, center, 60.0, u)
                else {
                    continue;
                };
                l.cancel(w, &c);
                taken.insert(i);
                self.forms[b].sortie = true;
                *dirs.entry(t).or_default() += 1;
                if adj {
                    l.attack(w, &c, t);
                } else {
                    *claim.entry(s).or_default() += 1;
                    if s == u.pos {
                        l.hold(w, &c);
                    } else {
                        let d = field_get(fields, g, foe_cnt, zoc, threat, s);
                        let p = route(g, d, u.pos);
                        l.go(w, &c, &p);
                    }
                }
            }
        }
    }

    /// 解散：活步兵连 < DISSOLVE_MIN 的营撤销番号，剩下的连（含团属炮）编进锚点最近的营（不限本团）。
    fn dissolve_small(&mut self, w: &World, own_idx: &HashMap<&str, usize>, tick: i32) {
        loop {
            let inf_alive = |b: usize| {
                self.org.members(b).iter().filter(|id| own_idx.get(id.as_str()).is_some_and(|&i| foot(w.units[i].kind))).count()
            };
            let active: Vec<usize> = (10usize..22).filter(|&i| self.forms.get(i).is_some_and(|f| !f.dissolved)).collect();
            if active.len() <= 1 {
                return;
            }
            let Some(&small) = active.iter().find(|&&i| inf_alive(i) < DISSOLVE_MIN) else { return };
            let anchor = self.forms[small].anchor;
            let to = *active
                .iter()
                .filter(|&&i| i != small)
                .min_by_key(|&&i| (hex_distance(self.forms[i].anchor, anchor), i))
                .unwrap();
            // 撤销番号：师把剩下的连调给锚点最近的营，原来归它的哨位也划过去
            for id in self.org.members(small).to_vec() {
                self.org.transfer(0, &id, to);
            }
            for b in self.slot_bat.iter_mut() {
                if *b == small {
                    *b = to;
                }
            }
            self.forms[small].dissolved = true;
            self.set_state(small, State::Dissolved, tick);
        }
    }

    /// 全师的炮：炮兵群 + 各团团属炮（团只有炮这一种直属连）
    fn all_guns(&self) -> Vec<String> {
        [9usize, 2, 3, 4, 5].iter().flat_map(|&f| self.org.members(f).to_vec()).collect()
    }

    /// 两个编队的共同上级（同团两营 = 团；否则一路往上找）
    fn common_superior(&self, a: Fid, b: Fid) -> Fid {
        let mut x = a;
        loop {
            if self.org.above_or_self(x, b) {
                return x;
            }
            match self.org.parent(x) {
                Some(p) => x = p,
                None => return 0,
            }
        }
    }

    fn line_col_distance(&self) -> i32 {
        (self.line_col - axial_to_offset(self.my_hq).0).abs()
    }

    /// 给一个单位挑目标格与攻击位。返回 (target, slot, adjacent_now)。
    #[allow(clippy::too_many_arguments)]
    fn best_attack_slot(
        &self,
        w: &World,
        g: Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        targets: &[Axial],
        dirs: &HashMap<Axial, i32>,
        claim: &HashMap<Axial, i32>,
        center: Axial,
        base: f64,
        u: &Unit,
    ) -> Option<(Axial, Axial, bool)> {
        let mut best: Option<(f64, Axial, Axial, bool)> = None;
        for &t in targets {
            let Some(tc) = g.cell(t) else { continue };
            let Some(eu) = foe_units.get(&tc) else { continue };
            let lead = eu.iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max);
            let has_art = eu.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
            let nd = *dirs.get(&t).unwrap_or(&0);
            if nd >= 6 {
                continue;
            }
            let tv = base - 5.0 * hex_distance(t, center) as f64 - 0.12 * lead
                + if has_art { 40.0 } else { 0.0 }
                + 14.0 * nd as f64;
            if u.pos.neighbors().contains(&t) {
                let uc = g.cell(u.pos).unwrap();
                let sc = tv + 12.0 - 16.0 * (own_cnt[uc] - 1) as f64;
                if best.is_none_or(|(b, _, _, _)| sc > b) {
                    best = Some((sc, t, u.pos, true));
                }
            }
            for nb in t.neighbors() {
                let Some(sc2) = g.cell(nb) else { continue };
                if foe_cnt[sc2] > 0 {
                    continue;
                }
                let crowd = *claim.get(&nb).unwrap_or(&0);
                let sc = tv - 6.5 * hex_distance(u.pos, nb) as f64 - 30.0 * crowd as f64 - 16.0 * own_cnt[sc2] as f64;
                if best.is_none_or(|(b, _, _, _)| sc > b) {
                    best = Some((sc, t, nb, false));
                }
            }
        }
        best.map(|(_, t, s, adj)| (t, s, adj))
    }

    /// 敌方大本营周边无敌军：2 连钉在大本营，其余占邻格死守。
    #[allow(clippy::too_many_arguments)]
    fn hold_foe_hq(
        &mut self,
        w: &World,
        g: Grid,
        foe_cnt: &[i32],
        zoc: &[bool],
        threat: &[i32],
        squad: &[Co],
        fields: &mut HashMap<usize, Vec<i32>>,
        orders: &mut Orders,
    ) {
        let foe_hq = self.foe_hq;
        let members: Vec<usize> = squad.iter().map(|c| c.i()).collect();
        let co_of: HashMap<usize, &Co> = squad.iter().map(|c| (c.i(), c)).collect();
        let mut on_hq: Vec<usize> = members.iter().copied().filter(|&i| w.units[i].pos == foe_hq).collect();
        on_hq.sort_by_key(|&i| w.units[i].id.clone());
        let keep: Vec<usize> = on_hq.iter().take(2).copied().collect();
        let mut rest: Vec<usize> = members.iter().copied().filter(|&i| !keep.contains(&i)).collect();
        let mut extra: Vec<usize> = Vec::new();
        if keep.len() < 2 {
            for _ in 0..(2 - keep.len()) {
                if let Some(pos) = rest.iter().position(|&i| w.units[i].pos.neighbors().contains(&foe_hq)) {
                    extra.push(rest.remove(pos));
                } else if let Some(&i) = rest.iter().min_by_key(|&&i| (hex_distance(w.units[i].pos, foe_hq), i)) {
                    rest.retain(|&x| x != i);
                    extra.push(i);
                } else {
                    break;
                }
            }
        }
        let mut posts: Vec<Axial> = foe_hq.neighbors().into_iter().filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0)).collect();
        posts.sort_by_key(|&p| (axial_to_offset(p).1, axial_to_offset(p).0));
        let mut claim: HashMap<Axial, i32> = HashMap::new();
        for &i in &rest {
            if posts.contains(&w.units[i].pos) {
                *claim.entry(w.units[i].pos).or_default() += 1;
            }
        }
        for &i in &keep {
            { let c = co_of[&i]; orders.by(c).hold(w, c); }
        }
        for &i in &extra {
            let u = &w.units[i];
            if u.pos == foe_hq {
                { let c = co_of[&i]; orders.by(c).hold(w, c); }
            } else if u.pos.neighbors().contains(&foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0) {
                { let c = co_of[&i]; orders.by(c).attack(w, c, foe_hq); }
            } else {
                let d = field_get(fields, g, foe_cnt, zoc, threat, foe_hq);
                let p = route(g, d, u.pos);
                { let c = co_of[&i]; orders.by(c).go(w, c, &p); }
            }
        }
        rest.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
        for &i in &rest {
            let u = &w.units[i];
            if posts.contains(&u.pos) && claim[&u.pos] <= 2 {
                { let c = co_of[&i]; orders.by(c).hold(w, c); }
                continue;
            }
            let pick = posts
                .iter()
                .copied()
                .filter(|&p| g.cell(p).is_some_and(|c| foe_cnt[c] == 0))
                .min_by_key(|&p| {
                    let cnt = *claim.get(&p).unwrap_or(&0);
                    (
                        cnt as i64 * 100 + hex_distance(u.pos, p) as i64,
                        axial_to_offset(p).1,
                        axial_to_offset(p).0,
                    )
                });
            if let Some(p) = pick {
                *claim.entry(p).or_default() += 1;
                if u.pos == p {
                    { let c = co_of[&i]; orders.by(c).hold(w, c); }
                } else {
                    let d = field_get(fields, g, foe_cnt, zoc, threat, p);
                    let path = route(g, d, u.pos);
                    { let c = co_of[&i]; orders.by(c).go(w, c, &path); }
                }
            } else {
                { let c = co_of[&i]; orders.by(c).hold(w, c); }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn assault_foe_hq(
        &mut self,
        w: &World,
        g: Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        squad: &[Co],
        targets: &[Axial],
        zoc: &[bool],
        threat: &[i32],
        fields: &mut HashMap<usize, Vec<i32>>,
        orders: &mut Orders,
    ) {
        let foe_hq = self.foe_hq;
        let members: Vec<usize> = squad.iter().map(|c| c.i()).collect();
        let co_of: HashMap<usize, &Co> = squad.iter().map(|c| (c.i(), c)).collect();
        let hq_free = g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0);
        let mut pinned: Vec<usize> = Vec::new();
        if hq_free {
            let mut on: Vec<usize> = members.iter().copied().filter(|&i| w.units[i].pos == foe_hq).collect();
            on.sort_by_key(|&i| w.units[i].id.clone());
            pinned = on.into_iter().take(2).collect();
        }
        let mut dirs: HashMap<Axial, i32> = HashMap::new();
        for &t in targets {
            let mut d = 0;
            for nb in t.neighbors() {
                if g.cell(nb).is_some_and(|c| own_cnt[c] > 0) {
                    d += 1;
                }
            }
            dirs.insert(t, d);
        }
        let mut claim: HashMap<Axial, i32> = HashMap::new();
        let mut free: Vec<usize> = members.iter().copied().filter(|&i| !pinned.contains(&i)).collect();
        free.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
        for &i in &pinned {
            { let c = co_of[&i]; orders.by(c).hold(w, c); }
        }
        for &i in &free {
            let u = &w.units[i];
            let Some((t, s, adj)) =
                self.best_attack_slot(w, g, own_cnt, foe_cnt, foe_units, targets, &dirs, &claim, foe_hq, 60.0, u)
            else {
                let d = field_get(fields, g, foe_cnt, zoc, threat, foe_hq);
                let p = route(g, d, u.pos);
                { let c = co_of[&i]; orders.by(c).go(w, c, &p); }
                continue;
            };
            if adj {
                { let c = co_of[&i]; orders.by(c).attack(w, c, t); }
                *dirs.entry(t).or_default() += 1;
            } else {
                *claim.entry(s).or_default() += 1;
                *dirs.entry(t).or_default() += 1;
                if s == u.pos {
                    { let c = co_of[&i]; orders.by(c).hold(w, c); }
                } else {
                    let d = field_get(fields, g, foe_cnt, zoc, threat, s);
                    let p = route(g, d, u.pos);
                    { let c = co_of[&i]; orders.by(c).go(w, c, &p); }
                }
            }
        }
    }
}
