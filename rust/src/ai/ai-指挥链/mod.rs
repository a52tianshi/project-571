//! ai-指挥链（DeepSeek-V4.1-Flash）：**编队整编派**，独立实现（不复用其它 ai 的代码）。
//!
//! 编制（100 对 100 时：80 步兵 + 20 炮兵）：
//! - **守备营**（8 连）：大本营 2 连叠守 + 6 邻格各 1 连成「刺猬环」，全部停着挖壕。
//! - **步兵旅**（约 32 连，隔行一个连）：守在 `hq_col + fwd*16` 列的偶数行上，
//!   停满 4 回合自动展开形成控制区；中间空格同时在两侧控制区里，敌军挪一格要 12 点进度。
//! - **突击支队**（南北两翼，每翼约 11 连）：沿地图最外侧两行绕到敌方大本营上下 11 行处集齐，
//!   然后按「多方向夹击」分配攻击位，清掉大本营守军后占格，夺城后 2 连钉在大本营、其余占邻格死守 96 回合。
//! - **预备营**（余下步兵）：待命在战线后，补线、侧击贴线之敌、回援大本营。
//! - **师属炮兵群**（20 门）：在战线后错列一格一炮，逐门核算杀伤（炮击覆盖整格、优先敌炮兵），
//!   敌情远（最近可见敌军离战线 ≥6 列）时炮群前出到战线后 4 列，敌情近时退回 8 列。
//! - 情报（迷雾记忆）保留 60 回合；只用 `plan()` 拿到的迷雾局面。

use crate::arena::vision_mask;
use crate::engine::*;
use std::collections::HashMap;

pub const ID: &str = "ai-指挥链";
/// 写这个 AI 的模型。
pub const MODEL: &str = "DeepSeek-V4.1-Flash";
pub const NAME: &str = "ai-指挥链（DeepSeek-V4.1-Flash）";

/// 战线在大本营前方多少列。
const LINE_AHEAD: i32 = 16;
/// 突击支队集结点离敌方大本营上下多少行（对方视野 10 格，留 1 格余量）。
/// 炮兵营护卫连数（师从预备营抽调，编进炮兵群名下）
const GUARD_N: usize = 2;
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
const STAGE_DIST: i32 = 11;
/// 集结点最多等多少回合。
const STAGE_WAIT: i32 = 20;
/// 每翼步兵占步兵总数的比例。
const WING_SHARE: f64 = 0.08;
/// 大本营警戒半径。
const HQ_ALERT: i32 = 18;
/// 情报保留回合数。
const INTEL_TTL: i32 = 60;
/// 航点等待超时。
const WP_TIMEOUT: i32 = 34;
/// 总攻：最早第几回合、看得见的敌军不超过几个连、我方总兵力 ≥ 敌方几倍。
/// 原来还要求我方总兵力 ≥1100，残局永远达不到，赢面局全拖成平局。
const ALLOUT_TICK: i32 = 1000;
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

fn ratio(u: &Unit) -> f64 {
    (u.strength / tpl(u.kind).max_strength).max(0.25)
}

#[derive(Clone, Copy)]
struct Grid {
    cols: i32,
    rows: i32,
}

impl Grid {
    fn of(w: &World) -> Grid {
        Grid { cols: w.cols, rows: w.rows }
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
    // 进入同一格的代价与来向无关，第一次入队已得到最短距离。
    // 边权为 1..=4，用 5 个循环桶代替堆。
    let mut buckets: [Vec<usize>; 5] = std::array::from_fn(|_| Vec::new());
    buckets[0].push(start);
    let mut pending = 1;
    let mut distance = 0usize;
    while pending != 0 {
        let bucket = distance % buckets.len();
        while let Some(c) = buckets[bucket].pop() {
            pending -= 1;
            for nb in g.pos(c).neighbors() {
                let Some(nc) = g.cell(nb) else { continue };
                if dist[nc] != i32::MAX || foe_cnt[nc] > 0 {
                    continue;
                }
                let step = 1 + usize::from(zoc[nc]) + 2 * usize::from(threat[nc] > 0);
                let next = distance + step;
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
        let mut next: Option<(i32, Axial)> = None;
        for nb in g.pos(cur).neighbors() {
            if let Some(nc) = g.cell(nb) {
                let d = dist[nc];
                if d < cur_d && next.is_none_or(|(nd, _)| d < nd) {
                    next = Some((d, nb));
                }
            }
        }
        match next {
            Some((d, nb)) => {
                path.push(nb);
                cur = g.cell(nb).unwrap();
                cur_d = d;
            }
            None => break,
        }
    }
    path
}

fn order_go(orders: &mut Vec<Order>, u: &Unit, path: &[Axial]) {
    if path.is_empty() {
        return;
    }
    if u.path.as_slice() == path {
        return;
    }
    orders.push(Order { unit: u.id.clone(), path: Some(path.to_vec()), ..Default::default() });
}

fn order_hold(orders: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
    }
}

fn order_attack(orders: &mut Vec<Order>, u: &Unit, target: Axial) {
    if u.path.len() != 1 || u.path[0] != target || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), path: Some(vec![target]), ..Default::default() });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    March,
    Stage,
    Fight,
}

struct Wing {
    ids: Vec<String>,
    #[allow(dead_code)]
    north: bool,
    wp: Vec<Axial>,
    wp_i: usize,
    wp_since: i32,
    phase: Phase,
    phase_since: i32,
    regroups: u8,
}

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
    /// 突击支队/营：绕后行军
    Flank,
    /// 突击支队/营：集结点待机
    Stage,
    /// 突击支队/营：围城强攻敌方大本营
    Assault,
    /// 突击支队/营：打不动了，撤回集结点整队再攻
    Regroup,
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

/// 编队（指挥链上的一个节点）：师 → 旅/团/营 → 连（units 是叶子节点的连队 id）。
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
    units: Vec<String>,
    /// 编制满员时的连数（判断缺编）
    full: usize,
    state: State,
    since: i32,
    anchor: Axial,
    /// 上级下发的默认作战策略
    policy: Policy,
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
    garrison: Vec<String>,
    ring: Vec<(Axial, String)>,
    slots: Vec<Slot>,
    reserve: Vec<String>,
    /// 师直属侦察连（4 个）
    scouts: Vec<String>,
    /// 炮兵营护卫连（2 个步兵连，堵对面突脸兵）
    gun_guard: Vec<String>,
    /// 反炮兵突击营：师从预备营拨的步兵连，专门用近战端掉没有步兵护着的敌炮
    strike: Vec<String>,
    /// 抽调突击营：出击的正面（行范围）、抽来的连、截止回合、出发时兵力
    assault_sec: Option<(i32, i32)>,
    assault_ids: Vec<String>,
    assault_until: i32,
    assault_str0: f64,
    /// 团级突击：哪个团在突击
    assault_reg: Option<usize>,
    /// 师部敌情判断：0 未判明 / 1 展开两翼 / 2 收拢中路
    posture: i32,
    /// 步兵旅直属支援连（3 个，随时补口/侧击）
    line_support: Vec<String>,
    /// 三个扇区（北/中/南）是否已判明敌军集火 → 收拢进阵地
    fortify: [bool; 3],
    /// 整编后的战线间距：1=每行一个连（满编）；2/3=隔行/隔两行（兵力不足时收缩）
    line_spacing: i32,
    /// 各扇区 14 格内可见敌连数
    sector_mass: [usize; 3],
    wings: Vec<Wing>,
    guns: Vec<String>,
    intel: HashMap<String, Rec>,
    all_out: bool,
    /// 反冲击目标格（本回合突破口），炮兵优先压制
    breach_cell: Option<Axial>,
    /// 最后一次看见敌军的回合
    last_contact: i32,
    /// 指挥链：forms[0] 是师部，往下是旅/团/营，叶子节点挂着连。
    forms: Vec<Formation>,
    /// 撤出战线休整的连（兵力 < REFIT_RATIO）
    refit: Vec<String>,
    /// 炮群行中心（带滞回：敌重心小动不重排炮位，免得炮兵一直挪窝掉壕）
    gun_center: Option<i32>,
    /// 全群反炮兵集火目标格（粘住不放，直到那一格的敌炮被打光/打不到，免得伤害摊到多门敌炮上谁都打不死）
    art_target: Option<Axial>,
    /// 炮群前出反炮兵保持到第几回合（带滞回：敌炮进射程才前出，敌炮没了/出射程后再等一会才退回去）
    gun_fwd_until: i32,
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
        let (fq_col, fq_row) = axial_to_offset(self.foe_hq);
        let fwd = self.fwd;
        self.line_col = (hq_col + fwd * LINE_AHEAD).clamp(3, w.cols - 4);

        let g = Grid::of(w);
        let mut inf: Vec<usize> = (0..w.units.len())
            .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry)
            .collect();
        let n = inf.len();
        if n == 0 {
            return;
        }
        inf.sort_by_key(|&i| (hex_distance(w.units[i].pos, self.my_hq), w.units[i].id.clone()));

        // ---- 守备营：大本营 2 连 + 6 邻格各 1 连
        let gar_n = if n >= 16 { 2 } else { 1 }.min(n);
        for _ in 0..gar_n {
            let i = inf.remove(0);
            self.garrison.push(w.units[i].id.clone());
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

        // ---- 两道防线：前沿 12 哨位（line_col 一行一个连）+ 第二线 12 哨位（线后 3 列、行错开 1 格）
        //      前沿被突破后第二线还在，敌人得再打穿一遍；预备营仍有 40+ 连，够排两道线。
        let half = if w.rows >= 56 { WIDE_HALF } else { w.rows / 3 }; // B: 前沿只留 12 个哨位当薄幕，其余进预备营做纵深/反冲击 // 小图(68x56)纵队太薄：48→32 个哨位，空出 16 连做预备/反冲击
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
        for i in pool {
            self.reserve.push(w.units[i].id.clone());
        }
        // 侦察营 ×2（各 3 连）：从预备池抽 6 个
        for _ in 0..6 {
            if let Some(id) = self.reserve.pop() {
                self.scouts.push(id);
            }
        }

        // ---- 炮兵：4 团 × 3 门（每营 1 门）+ 炮兵群 8 门
        let mut gs: Vec<usize> = (0..w.units.len())
            .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery)
            .collect();
        gs.sort_by_key(|&i| (axial_to_offset(w.units[i].pos).1, w.units[i].id.clone()));
        for i in gs {
            self.guns.push(w.units[i].id.clone());
        }

        // ---- 指挥链：师 → 守备营 / 一~四团(各 3 营) / 侦察营×2 / 预备营 / 炮兵群
        let mk = |name: &'static str, level: u8, parent: Option<usize>, children: Vec<usize>, units: Vec<String>, anchor: Axial| {
            let full = units.len();
            Formation { name, level, parent, children, units, full, state: State::Command, since: w.tick, anchor, policy: Policy::HoldLine, dissolved: false, sortie: false }
        };
        let gar_units: Vec<String> = self.garrison.iter().chain(self.ring.iter().map(|(_, id)| id)).cloned().collect();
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
        let sc_a: Vec<String> = self.scouts.iter().take(3).cloned().collect();
        let sc_b: Vec<String> = self.scouts.iter().skip(3).take(3).cloned().collect();
        let mut forms: Vec<Formation> = Vec::new();
        forms.push(mk("师", 0, None, vec![1, 2, 3, 4, 5, 6, 7, 8, 25, 24, 22, 9], vec![], self.my_hq));
        forms.push(mk("守备营", 2, Some(0), vec![], gar_units, self.my_hq));
        for k in 0..4 {
            forms.push(mk(rnames[k], 1, Some(0), vec![10 + 3 * k, 11 + 3 * k, 12 + 3 * k], vec![],
                offset_to_axial(self.line_col, (hq_row - 18 + (k as i32) * 12).clamp(1, w.rows - 2))));
        }
        forms.push(mk("侦察一营", 2, Some(0), vec![], sc_a, offset_to_axial((self.line_col + 6).clamp(2, w.cols - 3), hq_row)));
        forms.push(mk("侦察二营", 2, Some(0), vec![], sc_b, offset_to_axial((self.line_col + 6).clamp(2, w.cols - 3), hq_row)));
        forms.push(mk("预备营", 2, Some(0), vec![], self.reserve.clone(), offset_to_axial((self.line_col - fwd * 4).clamp(2, w.cols - 3), hq_row)));
        let gun_units: Vec<String> = self.guns.iter().skip(12).cloned().collect();
        forms.push(mk("炮兵群", 1, Some(0), vec![23], gun_units, offset_to_axial((hq_col + fwd * 8).clamp(2, w.cols - 3), hq_row)));
        for k in 0..4 {
            let seg = &seg_units[k];
            let m = seg.len();
            for j in 0..3 {
                let a = j * m / 3;
                let b = (j + 1) * m / 3;
                let mut units: Vec<String> = seg[a..b].to_vec();
                if let Some(gid) = self.guns.get(3 * k + j) {
                    units.push(gid.clone());
                }
                let anchor = offset_to_axial(self.line_col, (hq_row - 18 + (k as i32) * 12 + (j as i32) * 4).clamp(1, w.rows - 2));
                forms.push(mk(bnames[3 * k + j], 2, Some(2 + k), vec![], units, anchor));
            }
        }
        // 22：休整营（撤下来的残连）
        forms.push(mk("休整营", 2, Some(0), vec![], vec![], offset_to_axial((hq_col + fwd * REFIT_AHEAD).clamp(2, w.cols - 3), hq_row)));
        forms[22].state = State::Refit;
        // 23：炮兵护卫连（师从预备营抽调，归炮兵群指挥：只打摸到炮位附近的敌步兵）
        forms.push(mk("炮兵护卫连", 2, Some(9), vec![], vec![], offset_to_axial((hq_col + fwd * 8).clamp(2, w.cols - 3), hq_row)));
        // 24：反炮兵突击营（下面）；25：突击营（师临时抽调，见 plan 2.5）
        // 24：反炮兵突击营（师直属，平时线后待命，发现无人护的敌炮就由师下令出击）
        forms.push(mk("反炮兵突击营", 2, Some(0), vec![], vec![], offset_to_axial((self.line_col - fwd * 3).clamp(2, w.cols - 3), hq_row)));
        forms.push(mk("突击营", 2, Some(0), vec![], vec![], offset_to_axial(self.line_col, hq_row)));
        self.forms = forms;
        for f in self.forms.iter_mut() {
            f.policy = match f.name {
                "师" => Policy::Command,
                "守备营" => Policy::Garrison,
                "预备营" => Policy::Reserve,
                "炮兵群" => Policy::FireSupport,
                "炮兵护卫连" => Policy::GunGuard,
                "反炮兵突击营" => Policy::Reserve,
                "突击营" => Policy::Reserve,
                "侦察一营" | "侦察二营" => Policy::Screen,
                _ => Policy::HoldLine,
            };
        }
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
            if u.faction == me {
                own_cnt[c] += 1;
                own_idx.insert(u.id.as_str(), i);
            } else {
                foe_cnt[c] += 1;
                foe_units.entry(c).or_default().push(i);
            }
        }

        // ---- 视野与敌情记忆
        let seen = vision_mask(
            w.cols,
            w.rows,
            w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.pos),
            VISION_RANGE,
        );
        let mut visible: Vec<&str> = Vec::new();
        for u in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            visible.push(u.id.as_str());
            self.intel.insert(u.id.clone(), Rec { pos: u.pos, tick: w.tick });
        }
        self.intel
            .retain(|id, r| visible.contains(&id.as_str()) || (!g.cell(r.pos).is_some_and(|c| seen[c]) && w.tick - r.tick <= INTEL_TTL));

        // ---- 敌方控制区（已展开的敌方步兵相邻 6 格）
        let mut zoc = vec![false; n];
        for e in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && u.kind == UnitKind::Infantry) {
            if e.deployed() {
                for nb in e.pos.neighbors() {
                    if let Some(c) = g.cell(nb) {
                        zoc[c] = true;
                    }
                }
            }
        }

        // ---- 敌方相邻格（威胁区：寻路时绕行）
        let mut threat = vec![0i32; n];
        for e in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            for nb in e.pos.neighbors() {
                if let Some(c) = g.cell(nb) {
                    threat[c] += 1;
                }
            }
        }

        // ---- 清理阵亡的编制
        self.garrison.retain(|id| own_idx.contains_key(id.as_str()));
        self.ring.retain(|(_, id)| own_idx.contains_key(id.as_str()));
        self.reserve.retain(|id| own_idx.contains_key(id.as_str()));
        self.scouts.retain(|id| own_idx.contains_key(id.as_str()));
        self.guns.retain(|id| own_idx.contains_key(id.as_str()));
        self.refit.retain(|id| own_idx.contains_key(id.as_str()));
        // ---- 休整：兵力不到编制 REFIT_RATIO 的哨位连 / 预备连撤出战线（总攻时不撤）
        if !self.all_out {
            let weak = |id: &str| {
                own_idx.get(id).is_some_and(|&i| {
                    let u = &w.units[i];
                    u.kind == UnitKind::Infantry && u.strength < REFIT_RATIO * tpl(u.kind).max_strength
                })
            };
            // 只在附近 3 格没敌人、且预备营有满编以上的连能顶上时才撤（不然撤了就是开口子）
            let mut spare = self
                .reserve
                .iter()
                .filter(|id| own_idx.get(id.as_str()).is_some_and(|&i| w.units[i].strength >= 0.6 * tpl(w.units[i].kind).max_strength))
                .count();
            for s in self.slots.iter_mut() {
                if let Some(id) = s.owner.clone() {
                    let safe = own_idx.get(id.as_str()).is_some_and(|&i| {
                        !w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, w.units[i].pos) <= 2)
                    });
                    if weak(id.as_str()) && safe && spare > 0 {
                        spare -= 1;
                        s.owner = None;
                        self.refit.push(id);
                    }
                }
            }
            // 把「Policy=撤二线整补」的营里、3 格内无敌的哨位连也撤到休整营
            let mut pol_refit: std::collections::HashSet<String> = std::collections::HashSet::new();
            for i in 10usize..22 {
                if let Some(f) = self.forms.get(i) {
                    if f.policy == Policy::Refit {
                        for id in &f.units {
                            pol_refit.insert(id.clone());
                        }
                    }
                }
            }
            if !pol_refit.is_empty() {
                for s in self.slots.iter_mut() {
                    if let Some(id) = s.owner.clone() {
                        let safe = own_idx.get(id.as_str()).is_some_and(|&i| {
                            !w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, w.units[i].pos) <= 3)
                        });
                        if pol_refit.contains(&id) && safe {
                            s.owner = None;
                            self.refit.push(id);
                        }
                    }
                }
            }
            let (out, keep): (Vec<String>, Vec<String>) = self.reserve.drain(..).partition(|id| weak(id.as_str()));
            self.reserve = keep;
            self.refit.extend(out);
            let refit = self.refit.clone();
            for f in self.forms.iter_mut() {
                f.units.retain(|id| !refit.contains(id));
            }
            if let Some(f) = self.forms.get_mut(22) {
                f.units = refit;
            }
        }
        for s in self.slots.iter_mut() {
            if s.owner.as_ref().is_some_and(|id| !own_idx.contains_key(id.as_str())) {
                s.owner = None;
            }
        }
        for wg in self.wings.iter_mut() {
            wg.ids.retain(|id| own_idx.contains_key(id.as_str()));
        }

        let mut fields: HashMap<usize, Vec<i32>> = HashMap::new();
        let mut orders: Vec<Order> = Vec::new();
        let mut decided = vec![false; w.units.len()];

        let mut foe_cells: Vec<usize> = foe_units.keys().copied().collect();
        foe_cells.sort_unstable();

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
                .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry)
                .count() as i32;
            let sp = if alive_inf < 30 { 3 } else if alive_inf < 45 { 2 } else { 1 };
            if sp != self.line_spacing {
                self.line_spacing = sp;
                for k in 0..self.slots.len() {
                    if (k as i32) % sp != 0 {
                        if let Some(id) = self.slots[k].owner.take() {
                            self.reserve.push(id);
                        }
                    }
                }
                self.refresh_org(w, me);
            }
            self.directives();
        }
        // ---- 指挥链状态刷新（师 → 旅/团/营）
        self.update_states(w, &foe_units, &own_idx, my_hq, w.tick);
        // =============== 1. 守备营 ===============
        for id in self.garrison.clone() {
            let Some(&i) = own_idx.get(id.as_str()) else { continue };
            decided[i] = true;
            let u = &w.units[i];
            if u.pos == my_hq {
                order_hold(&mut orders, u);
            } else if g.cell(my_hq).is_some_and(|c| foe_cnt[c] > 0) {
                order_attack(&mut orders, u, my_hq);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, my_hq);
                let p = route(g, d, u.pos);
                order_go(&mut orders, u, &p);
            }
        }
        for (post, id) in self.ring.clone() {
            let Some(&i) = own_idx.get(id.as_str()) else { continue };
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            if u.pos == post {
                order_hold(&mut orders, u);
            } else if g.cell(post).is_some_and(|c| foe_cnt[c] > 0) {
                order_attack(&mut orders, u, post);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                let p = route(g, d, u.pos);
                order_go(&mut orders, u, &p);
            }
        }

        // =============== 2. 突击支队 ===============
        let hq_in_sight_empty = g.cell(foe_hq).is_some_and(|c| seen[c] && foe_cnt[c] == 0);
        for k in 0..self.wings.len() {
            let members: Vec<usize> = self.wings[k].ids.iter().filter_map(|id| own_idx.get(id.as_str()).copied()).collect();
            if members.is_empty() {
                continue;
            }
            for &i in &members {
                decided[i] = true;
            }
            match self.wings[k].phase {
                Phase::March => {
                    let wp = self.wings[k].wp[self.wings[k].wp_i];
                    let near = members.iter().filter(|&&i| hex_distance(w.units[i].pos, wp) <= 3).count();
                    let last = self.wings[k].wp_i + 1 == self.wings[k].wp.len();
                    if near * 10 >= members.len() * 6 || w.tick - self.wings[k].wp_since >= WP_TIMEOUT {
                        if last {
                            self.wings[k].phase = Phase::Stage;
                            self.wings[k].phase_since = w.tick;
                        } else {
                            self.wings[k].wp_i += 1;
                            self.wings[k].wp_since = w.tick;
                        }
                    }
                }
                Phase::Stage => {
                    let stage = *self.wings[k].wp.last().unwrap();
                    let near = members.iter().filter(|&&i| hex_distance(w.units[i].pos, stage) <= 4).count();
                    if near * 10 >= members.len() * 6
                        || w.tick - self.wings[k].phase_since >= STAGE_WAIT
                        || hq_in_sight_empty
                        || members.len() <= 4
                    {
                        self.wings[k].phase = Phase::Fight;
                        self.wings[k].phase_since = w.tick;
                    }
                }
                Phase::Fight => {}
            }
            if self.wings[k].phase == Phase::Fight
                && w.tick - self.wings[k].phase_since > 90
                && self.wings[k].regroups < 2
                && !g.cell(foe_hq).is_some_and(|c| own_cnt[c] > 0)
            {
                self.wings[k].phase = Phase::Stage;
                self.wings[k].phase_since = w.tick;
                self.wings[k].regroups += 1;
            }
            match self.wings[k].phase {
                Phase::March | Phase::Stage => {
                    let goal = if self.wings[k].phase == Phase::March {
                        self.wings[k].wp[self.wings[k].wp_i]
                    } else {
                        *self.wings[k].wp.last().unwrap()
                    };
                    for &i in &members {
                        let u = &w.units[i];
                        if u.pos == goal {
                            order_hold(&mut orders, u);
                        } else {
                            let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, goal);
                            let p = route(g, d, u.pos);
                            order_go(&mut orders, u, &p);
                        }
                    }
                }
                Phase::Fight => {
                    let targets: Vec<Axial> = foe_cells
                        .iter()
                        .map(|&c| g.pos(c))
                        .filter(|&t| {
                            hex_distance(t, foe_hq) <= 8 || members.iter().any(|&m| w.units[m].pos.neighbors().contains(&t))
                        })
                        .collect();
                    if targets.is_empty() {
                        self.hold_foe_hq(w, g, &foe_cnt, &zoc, &threat, &members, &mut fields, &mut orders);
                    } else {
                        self.assault_foe_hq(
                            w, g, &own_cnt, &foe_cnt, &foe_units, &members, &targets, &zoc, &threat, &mut fields, &mut orders,
                        );
                    }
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
                        self.reserve.push(id);
                    }
                }
                self.slots = keep;
                self.refresh_org(w, me);
            } else if w.tick >= JUDGE_TICK {
                self.posture = 1;
            }
        }
        if let Some(f) = self.forms.get_mut(0) {
            match self.posture {
                1 => f.policy = Policy::WideFront,
                2 => f.policy = Policy::CenterHold,
                _ => {}
            }
        }

        // =============== 2.5 抽调突击营：师在占优的团正面临时抽调各营闲着的连编成突击营去围歼，各团照常守线 ===============
        {
            let reg_inf = |s: &Self, r: usize| -> Vec<usize> {
                let k = r - 2;
                (0..3)
                    .flat_map(|j| s.forms[10 + 3 * k + j].units.iter())
                    .filter_map(|id| own_idx.get(id.as_str()).copied())
                    .filter(|&i| w.units[i].kind == UnitKind::Infantry)
                    .collect()
            };
            // 团的正面：本团连所在行 ±2、战线往敌方 12 列以内
            let sector = |ids: &[usize]| -> Option<(i32, i32)> {
                let rows: Vec<i32> = ids.iter().map(|&i| axial_to_offset(w.units[i].pos).1).collect();
                Some((*rows.iter().min()? - 2, *rows.iter().max()? + 2))
            };
            let in_front = |p: Axial, (lo, hi): (i32, i32)| -> bool {
                let (c, rr) = axial_to_offset(p);
                let ahead = (c - self.line_col) * fwd;
                rr >= lo && rr <= hi && ahead >= -2 && ahead <= 12
            };
            let foe_str_in = |sec: (i32, i32)| -> f64 {
                foe_cells.iter().filter(|&&c| in_front(g.pos(c), sec)).flat_map(|c| foe_units[c].iter()).map(|&k| w.units[k].strength).sum()
            };
            // 这个连现在走得开吗：2 格内没有敌人（正在顶着的连不抽）
            let free = |i: usize| -> bool { !foe_cells.iter().any(|&c| hex_distance(g.pos(c), w.units[i].pos) <= 2) };
            self.assault_ids.retain(|id| own_idx.contains_key(id.as_str()));
            // 收兵：到期 / 打掉四成 / 正面没敌人 → 抽来的连各回原建制（哨位一直记在原营名下）
            if let Some((lo, hi)) = self.assault_sec {
                let now: f64 = self.assault_ids.iter().filter_map(|id| own_idx.get(id.as_str())).map(|&i| w.units[i].strength).sum();
                if w.tick >= self.assault_until || now < 0.6 * self.assault_str0 || foe_str_in((lo, hi)) <= 0.0 || self.all_out || self.assault_ids.len() < 3 {
                    self.assault_sec = None;
                    self.assault_ids.clear();
                }
            }
            // 师：每 12 回合挑正面我方 / 敌方兵力比最高（≥ ASSAULT_RATIO）的团，在它正面抽调突击营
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
                    if ratio >= ASSAULT_RATIO && best.is_none_or(|(b, _, _)| ratio > b) {
                        best = Some((ratio, r, sec));
                    }
                }
                if let Some((_, r, sec)) = best {
                    let center = offset_to_axial(self.line_col, (sec.0 + sec.1) / 2);
                    // 抽调：先抽预备营闲着的，再从本团和邻团每个营抽最强的 1 个走得开的哨位连
                    let mut picked: Vec<usize> = self
                        .reserve
                        .iter()
                        .filter_map(|id| own_idx.get(id.as_str()).copied())
                        .filter(|&i| !decided[i] && w.units[i].strength >= 0.6 * tpl(w.units[i].kind).max_strength)
                        .collect();
                    picked.sort_by_key(|&i| (hex_distance(w.units[i].pos, center), i));
                    picked.truncate(ASSAULT_N / 2);
                    // 团级突击：师只给这个团下「突击」，团让本团每个营拿出最多 REG_PER_BAT 个走得开的最强连（不跨团抽兵）
                    let k = r - 2;
                    for j in 0..3 {
                        let mut cand: Vec<usize> = self.forms[10 + 3 * k + j]
                            .units
                            .iter()
                            .filter_map(|id| own_idx.get(id.as_str()).copied())
                            .filter(|&i| w.units[i].kind == UnitKind::Infantry && !decided[i] && free(i) && !picked.contains(&i))
                            .collect();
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
                        self.assault_until = w.tick + ASSAULT_TICKS;
                    }
                }
            }
            let active = self.assault_sec.is_some();
            if active {
                // 指令走指挥链：团 = 突击，出了兵的营 = 突击
                if let Some(r) = self.assault_reg {
                    self.forms[r].policy = Policy::Assault;
                    let aset: std::collections::HashSet<&str> = self.assault_ids.iter().map(|x| x.as_str()).collect();
                    for j in 0..3 {
                        let bi = 10 + 3 * (r - 2) + j;
                        if self.forms[bi].units.iter().any(|x| aset.contains(x.as_str())) {
                            self.forms[bi].policy = Policy::Assault;
                        }
                    }
                }
            }
            if let Some(f) = self.forms.get_mut(25) {
                f.policy = if active { Policy::Assault } else { Policy::Reserve };
                f.units = self.assault_ids.clone();
            }
            if let Some(sec) = self.assault_sec {
                let ids: Vec<usize> = self.assault_ids.iter().filter_map(|id| own_idx.get(id.as_str()).copied()).filter(|&i| !decided[i]).collect();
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
                for (ui, &i) in ids.iter().enumerate() {
                    for (ti, &(sc, t)) in targets.iter().enumerate() {
                        pairs.push((hex_distance(w.units[i].pos, t) * 20 - sc as i32, ui, ti));
                    }
                }
                pairs.sort_unstable();
                let mut load = vec![0usize; targets.len()];
                let mut used_u = vec![false; ids.len()];
                for (_, ui, ti) in pairs {
                    if used_u[ui] || load[ti] >= 3 {
                        continue;
                    }
                    used_u[ui] = true;
                    load[ti] += 1;
                    let i = ids[ui];
                    decided[i] = true;
                    let u = &w.units[i];
                    let t = targets[ti].1;
                    if hex_distance(u.pos, t) == 1 {
                        order_attack(&mut orders, u, t);
                    } else {
                        let dest = t
                            .neighbors()
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                            .min_by_key(|&b| (hex_distance(b, u.pos), b.q, b.r))
                            .unwrap_or(t);
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                        let p2 = route(g, dd, u.pos);
                        order_go(&mut orders, u, &p2);
                    }
                }
                self.set_state(25, State::Assault, w.tick);
                // 被抽走的哨位连：哨位由预备营派人临时接防
                let idset: std::collections::HashSet<&str> = self.assault_ids.iter().map(|s| s.as_str()).collect();
                let mut covered = 0;
                for si in 0..self.slots.len() {
                    let Some(owner) = self.slots[si].owner.clone() else { continue };
                    if !idset.contains(owner.as_str()) {
                        continue;
                    }
                    let cell = self.slots[si].pos;
                    let pick = self
                        .reserve
                        .iter()
                        .filter_map(|id| own_idx.get(id.as_str()).copied())
                        .filter(|&i| !decided[i])
                        .min_by_key(|&i| (hex_distance(w.units[i].pos, cell), i));
                    // 预备营派不出人：由邻近、4 格内没敌人的其他哨位连收拢过来接防（它自己的哨位在安静地段，先空着）
                    let pick = pick.or_else(|| {
                        self.slots
                            .iter()
                            .filter_map(|sl| sl.owner.as_ref().map(|o| (sl.pos, o)))
                            .filter(|(_, o)| !idset.contains(o.as_str()))
                            .filter_map(|(sp, o)| own_idx.get(o.as_str()).map(|&i| (sp, i)))
                            .filter(|&(sp, i)| {
                                !decided[i]
                                    && hex_distance(sp, cell) <= COVER_R
                                    && !foe_cells.iter().any(|&c| hex_distance(g.pos(c), sp) <= 4)
                            })
                            .min_by_key(|&(sp, i)| (hex_distance(sp, cell), i))
                            .map(|(_, i)| i)
                    });
                    let Some(i) = pick else { continue };
                    decided[i] = true;
                    covered += 1;
                    let u = &w.units[i];
                    if u.pos == cell {
                        order_hold(&mut orders, u);
                    } else {
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, cell);
                        let p2 = route(g, dd, u.pos);
                        order_go(&mut orders, u, &p2);
                    }
                }
                if covered > 0 {
                    self.set_state(8, State::Reinforce, w.tick);
                }
            } else {
                self.set_state(25, State::Reserve, w.tick);
            }
        }

        // =============== 3. 步兵旅（隔行哨位） ===============
        for k in 0..self.slots.len() {
            if self.slots[k].owner.is_some() || (k as i32) % self.line_spacing.max(1) != 0 {
                continue;
            }
            let cell = self.slots[k].pos;
            let urgent = w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, cell) <= 6);
            if !urgent && self.reserve.len() <= 1 {
                continue;
            }
            let j = (0..self.reserve.len())
                .filter(|&j| own_idx.get(self.reserve[j].as_str()).is_some_and(|&i| !decided[i]))
                .min_by_key(|&j| {
                    let ui = own_idx[self.reserve[j].as_str()];
                    (hex_distance(w.units[ui].pos, cell), self.reserve[j].clone())
                });
            if let Some(j) = j {
                let id = self.reserve.remove(j);
                self.slots[k].owner = Some(id);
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
                    self.slots[k].owner = self.slots[o].owner.take();
                }
            }
        }
        let depth_owners: std::collections::HashSet<_> = self.forms.get(10..22).unwrap_or_default().iter()
            .filter(|f| f.policy == Policy::DefenceInDepth && !f.dissolved)
            .flat_map(|f| f.units.iter().cloned())
            .collect();
        for si in 0..self.slots.len() {
            let mut cell = self.slots[si].pos;
            let Some(id) = self.slots[si].owner.clone() else { continue };
            let Some(&i) = own_idx.get(id.as_str()) else { continue };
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
                    order_attack(&mut orders, u, tgt);
                } else {
                    order_hold(&mut orders, u);
                }
            } else if foe_cnt[sc] > 0 {
                order_attack(&mut orders, u, cell);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, cell);
                let p = route(g, d, u.pos);
                order_go(&mut orders, u, &p);
            }
        }

        // =============== 3.4 直属侦察连 + 敌集火判断 → 收拢进阵地 ===============
        let half_sector = ((w.rows - 2) / 6).max(4);
        let s_lo = [(hq_row - half_sector * 2).max(1), hq_row - half_sector, hq_row + 1];
        let s_hi = [hq_row - half_sector, hq_row, (hq_row + half_sector * 2).min(w.rows - 2)];
        for si in 0..3 {
            let mut n = 0usize;
            for e in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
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
            let mut owners: Vec<usize> = Vec::new();
            for s in &self.slots {
                let (_, sr) = axial_to_offset(s.pos);
                if sr >= s_lo[si] && sr <= s_hi[si] {
                    if let Some(id) = &s.owner {
                        if depth_owners.contains(id) { continue; }
                        if let Some(&i) = own_idx.get(id.as_str()) {
                            if !decided[i] && w.units[i].strength > 0.0 {
                                owners.push(i);
                            }
                        }
                    }
                }
            }
            owners.sort_by_key(|&i| axial_to_offset(w.units[i].pos).1);
            for j in 0..owners.len() {
                let i = owners[j];
                let row = axial_to_offset(w.units[owners[(j / 2) * 2]].pos).1;
                let dest = offset_to_axial(self.line_col, row);
                let u = &w.units[i];
                decided[i] = true;
                orders.retain(|o| o.unit != u.id);
                if u.pos == dest {
                    order_hold(&mut orders, u);
                } else {
                    let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                    let p = route(g, d, u.pos);
                    order_go(&mut orders, u, &p);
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
        for (si, id) in self.scouts.clone().iter().enumerate() {
            let Some(&i) = own_idx.get(id.as_str()) else { continue };
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            let row = scout_rows[si % scout_rows.len()].clamp(1, w.rows - 2);
            let danger = foe_cells.iter().any(|&c| hex_distance(g.pos(c), u.pos) <= 6);
            let goal = if danger {
                offset_to_axial((self.line_col - 2).max(1), axial_to_offset(u.pos).1)
            } else {
                offset_to_axial((self.line_col + 6).min(w.cols - 2), row)
            };
            if u.pos == goal {
                order_hold(&mut orders, u);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, goal);
                let p = route(g, d, u.pos);
                order_go(&mut orders, u, &p);
            }
        }

        // =============== 3.5 总攻 ===============
        let own_str_total: f64 = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.strength).sum();
        let vis_foe_units = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).count();
        let vis_foe_str: f64 = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).map(|u| u.strength).sum();
        if vis_foe_units > 0 {
            self.last_contact = w.tick;
        }
        // 只有兵力绝对优势且战场已清空/敌人少到个位数时才总攻（太松会在 800 回合被反杀）
        let own_inf_n = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry)
            .count();
        if !self.all_out
            && w.tick >= ALLOUT_TICK
            && vis_foe_units <= ALLOUT_FOE_MAX
            && own_inf_n >= 8
            && own_str_total >= ALLOUT_ODDS * vis_foe_str
        {
            self.all_out = true;
        }
        if self.all_out {
            let mut squad: Vec<usize> = Vec::new();
            for s in &self.slots {
                if let Some(id) = &s.owner {
                    if let Some(&i) = own_idx.get(id.as_str()) {
                        if w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry {
                            squad.push(i);
                        }
                    }
                }
            }
            for id in self.reserve.iter().chain(self.scouts.iter()).chain(self.refit.iter()) {
                if let Some(&i) = own_idx.get(id.as_str()) {
                    if w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry {
                        squad.push(i);
                    }
                }
            }
            // 守备营不跟着总攻（迷雾下看不到的敌人会来偷大本营，实测出动守备营对 Hermes 1 胜 11 负）
            squad.sort_unstable();
            squad.dedup();
            for &i in &squad {
                decided[i] = true;
            }
            // 修 bug：第 3 节已经给这批单位下过 hold/路径，必须清掉，否则两套命令逐回合互相覆盖 → move_progress 清零、原地不动
            orders.retain(|o| !squad.iter().any(|&i| w.units[i].id == o.unit));
            if !squad.is_empty() {
                let targets: Vec<Axial> = foe_cells
                    .iter()
                    .map(|&c| g.pos(c))
                    .filter(|&t| hex_distance(t, foe_hq) <= 20)
                    .collect();
                if targets.is_empty() {
                    self.hold_foe_hq(w, g, &foe_cnt, &zoc, &threat, &squad, &mut fields, &mut orders);
                } else {
                    self.assault_foe_hq(
                        w, g, &own_cnt, &foe_cnt, &foe_units, &squad, &targets, &zoc, &threat, &mut fields, &mut orders,
                    );
                }
            }
        }

        // =============== 3.9 休整营：退到大本营前当第二道防线，敌人贴脸才还手 ===============
        for (k, id) in self.refit.clone().iter().enumerate() {
            let Some(&i) = own_idx.get(id.as_str()) else { continue };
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
                order_attack(&mut orders, u, t);
                continue;
            }
            let off = ((k as i32 + 1) / 2) * 3 * if k % 2 == 0 { 1 } else { -1 };
            let post = offset_to_axial((hq_col + fwd * REFIT_AHEAD).clamp(2, w.cols - 3), (hq_row + off).clamp(1, w.rows - 2));
            if u.pos == post {
                order_hold(&mut orders, u);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                let p = route(g, d, u.pos);
                order_go(&mut orders, u, &p);
            }
        }

        // =============== 4.2 反炮兵突击营：师下令端掉没有步兵护着的敌炮 ===============
        {
            // 师的判断：看得见、STRIKE_R 格内、身边 ESCORT_R 格内没有敌步兵的敌炮格
            let mine: Vec<usize> = self.strike.iter().filter_map(|id| own_idx.get(id.as_str()).copied()).filter(|&i| !decided[i]).collect();
            let targets: Vec<Axial> = foe_cells
                .iter()
                .copied()
                .filter(|ec| foe_units[ec].iter().any(|&k| w.units[k].kind == UnitKind::Artillery))
                .filter(|ec| {
                    let p = g.pos(*ec);
                    !foe_cells.iter().any(|oc| {
                        hex_distance(g.pos(*oc), p) <= ESCORT_R && foe_units[oc].iter().any(|&k| w.units[k].kind == UnitKind::Infantry)
                    })
                })
                .map(|ec| g.pos(ec))
                .filter(|&p| mine.iter().any(|&i| hex_distance(w.units[i].pos, p) <= STRIKE_R))
                .collect();
            let go = !targets.is_empty() && !self.all_out;
            if let Some(f) = self.forms.get_mut(24) {
                f.policy = if go { Policy::StrikeBattery } else { Policy::Reserve };
            }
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
                    if used_m[mi] || load[ti] >= 3 {
                        continue;
                    }
                    used_m[mi] = true;
                    load[ti] += 1;
                    assign.push((mine[mi], ti));
                }
                for (i, ti) in assign {
                    decided[i] = true;
                    let u = &w.units[i];
                    let t = targets[ti];
                    if hex_distance(u.pos, t) == 1 {
                        order_attack(&mut orders, u, t);
                    } else {
                        let dest = t
                            .neighbors()
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                            .min_by_key(|&b| (hex_distance(b, u.pos), b.q, b.r))
                            .unwrap_or(t);
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                        let p2 = route(g, dd, u.pos);
                        order_go(&mut orders, u, &p2);
                    }
                }
                self.set_state(24, State::Assault, w.tick);
            } else {
                self.set_state(24, State::Reserve, w.tick);
            }
            // 没分到目标的：当预备队用（交给下面的预备营逻辑之外的待命位：线后 3 列、正对敌重心）
            for &i in &mine {
                if decided[i] {
                    continue;
                }
                decided[i] = true;
                let u = &w.units[i];
                let k = (i % 5) as i32 - 2;
                let post = offset_to_axial((self.line_col - fwd * 3).clamp(1, w.cols - 2), (hq_row + k * 3).clamp(1, w.rows - 2));
                if u.pos == post {
                    order_hold(&mut orders, u);
                } else if let Some(near) = foe_cells.iter().map(|&c| g.pos(c)).filter(|&p| hex_distance(p, u.pos) == 1).min_by_key(|p| (p.q, p.r)) {
                    order_attack(&mut orders, u, near);
                } else {
                    let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                    let p2 = route(g, dd, u.pos);
                    order_go(&mut orders, u, &p2);
                }
            }
        }

        // =============== 4. 预备营 ===============
        let mut free_res: Vec<usize> = self
            .reserve
            .iter()
            .filter_map(|id| own_idx.get(id.as_str()).copied())
            .filter(|&i| !decided[i])
            .collect();
        free_res.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), i));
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
            for &i in &free_res {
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
                    order_attack(&mut orders, u, t);
                    *dirs.entry(t).or_default() += 1;
                } else {
                    *claim.entry(s).or_default() += 1;
                    *dirs.entry(t).or_default() += 1;
                    if s == u.pos {
                        order_hold(&mut orders, u);
                    } else {
                        let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, s);
                        let p = route(g, d, u.pos);
                        order_go(&mut orders, u, &p);
                    }
                }
            }
        }
        // 其余预备队回待命点：线后 4~5 列铺开成一格一个连——别再 42 个连挤在 5 个格子里挨炮
        let mut res_posts: Vec<Axial> = Vec::new();
        for back in [4, 5] {
            let col = (self.line_col - fwd * back).clamp(2, w.cols - 3);
            for r in (hq_row - 10).max(1)..=(hq_row + 10).min(w.rows - 2) {
                let p = offset_to_axial(col, r);
                if g.cell(p).is_some_and(|c| own_cnt[c] == 0) {
                    res_posts.push(p);
                }
            }
        }
        if res_posts.is_empty() {
            res_posts.push(offset_to_axial((self.line_col - fwd * 4).clamp(2, w.cols - 3), hq_row.clamp(1, w.rows - 2)));
        }
        let mut used_posts = vec![0usize; res_posts.len()];
        for &i in &free_res {
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            let k = (0..res_posts.len()).min_by_key(|&k| (used_posts[k], hex_distance(u.pos, res_posts[k]))).unwrap();
            used_posts[k] += 1;
            let p = res_posts[k];
            if u.pos == p {
                order_hold(&mut orders, u);
            } else {
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, p);
                let path = route(g, d, u.pos);
                order_go(&mut orders, u, &path);
            }
        }

        // =============== 4.5 反冲击预备队：敌穿到我方线后 → 抽预备营最近的 4 连，凑够 >=3 方向 + 炮火压制后同时打 ===============
        {
            let mut breach: Option<(i32, Axial)> = None;
            for &ec in &foe_cells {
                let p = g.pos(ec);
                let (pc, _) = axial_to_offset(p);
                if (pc - self.line_col).abs() <= 1 || pc < self.line_col {
                    let d = hex_distance(p, my_hq);
                    if breach.is_none_or(|(bd, _)| d < bd) {
                        breach = Some((d, p));
                    }
                }
            }
            self.breach_cell = breach.map(|(_, p)| p);
            if let Some((_, bp)) = breach {
                let mut cand: Vec<(i32, usize)> = Vec::new();
                if let Some(f) = self.forms.get(8) {
                    for id in &f.units {
                        if let Some(&i) = own_idx.get(id.as_str()) {
                            if !decided[i] && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry {
                                cand.push((hex_distance(w.units[i].pos, bp), i));
                            }
                        }
                    }
                }
                cand.sort_by_key(|&(d, _)| d);
                let adj_own = w
                    .units
                    .iter()
                    .filter(|u| u.faction == me && u.strength > 0.0 && hex_distance(u.pos, bp) == 1)
                    .count();
                // 3 方向夹击才是 25.2 > 防 24 的跳变：凑够就同回合压上，凑不够先就位
                // 反冲击规模 4 → 8 连：4 连只够勉强凑 3 方向，被敌 4~6 路清格逐个吃掉。
                let go = adj_own + cand.iter().take(8).filter(|&&(d, _)| d == 1).count() >= 3;
                for &(d, i) in cand.iter().take(8) {
                    let u = &w.units[i];
                    decided[i] = true;
                    if d == 1 {
                        if go {
                            order_attack(&mut orders, u, bp);
                        } else {
                            order_hold(&mut orders, u);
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
                                order_attack(&mut orders, u, bp);
                            }
                        } else {
                            let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                            let path = route(g, dd, u.pos);
                            order_go(&mut orders, u, &path);
                        }
                    }
                }
            }
        }

        // =============== 5.5 混编：炮兵营护卫连 + 步兵旅支援连 ===============
        {
            let gun_row: i32 = {
                let rows: Vec<i32> = self
                    .guns
                    .iter()
                    .filter_map(|id| own_idx.get(id.as_str()))
                    .map(|&i| axial_to_offset(w.units[i].pos).1)
                    .collect();
                if rows.is_empty() { hq_row } else { rows.iter().sum::<i32>() / rows.len() as i32 }
            };
            for (idx, id) in self.gun_guard.clone().iter().chain(self.line_support.clone().iter()).enumerate() {
                let Some(&i) = own_idx.get(id.as_str()) else { continue };
                if decided[i] {
                    continue;
                }
                decided[i] = true;
                let u = &w.units[i];
                let is_guard = idx < self.gun_guard.len();
                let near = foe_cells
                    .iter()
                    .map(|&c| (hex_distance(g.pos(c), u.pos), g.pos(c)))
                    .min_by_key(|&(d, _)| d);
                let reach = if is_guard { 10 } else { 11 };
                // 护卫连守炮：只打贴到炮群 5 格内（或贴到护卫自己 5 格内）的敌兵，别看见线前敌人就离开炮群
                let near = if is_guard {
                    let gun_pts: Vec<Axial> = self
                        .guns
                        .iter()
                        .filter_map(|gid| own_idx.get(gid.as_str()).map(|&gi| w.units[gi].pos))
                        .collect();
                    near.filter(|(d, tgt)| {
                        *d <= reach && (*d <= 5 || gun_pts.iter().any(|&gp| hex_distance(gp, *tgt) <= 5))
                    })
                } else {
                    near.filter(|(d, _)| *d <= reach)
                };
                if let Some((d, tgt)) = near {
                    if d == 1 {
                        order_attack(&mut orders, u, tgt);
                    } else {
                        let dest = tgt
                            .neighbors()
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                            .min_by_key(|&b| hex_distance(b, u.pos))
                            .unwrap_or(tgt);
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, dest);
                        let p2 = route(g, dd, u.pos);
                        order_go(&mut orders, u, &p2);
                    }
                } else {
                    let k = (idx % 3) as i32 - 1;
                    let post = if is_guard {
                        // 护卫连各对一门炮：站在那门炮靠前线一侧 2 格（炮挪到哪跟到哪）
                        let gun_pts: Vec<Axial> = self.guns.iter().filter_map(|gid| own_idx.get(gid.as_str()).map(|&gi| w.units[gi].pos)).collect();
                        if gun_pts.is_empty() {
                            let gcol = (hq_col + fwd * (self.line_col_distance().max(6) - 8)).clamp(2, w.cols - 3);
                            offset_to_axial(gcol, (gun_row + k * 4).clamp(1, w.rows - 2))
                        } else {
                            let ng = self.gun_guard.len().max(1);
                            let gp = gun_pts[(idx * gun_pts.len() / ng + gun_pts.len() / (2 * ng)).min(gun_pts.len() - 1)];
                            let (gc, gr) = axial_to_offset(gp);
                            offset_to_axial((gc + fwd * GUARD_AHEAD).clamp(1, w.cols - 2), gr)
                        }
                    } else {
                        offset_to_axial((self.line_col - 2).clamp(1, w.cols - 2), (hq_row + k * 8).clamp(1, w.rows - 2))
                    };
                    if u.pos == post {
                        order_hold(&mut orders, u);
                    } else {
                        let dd = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                        let p2 = route(g, dd, u.pos);
                        order_go(&mut orders, u, &p2);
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
        let gun_back = if w.tick < self.gun_fwd_until { 6 } else { 9 };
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
        let gun_n = self.guns.len() as i32;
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
                let inf_n = units.iter().filter(|&&k| w.units[k].kind == UnitKind::Infantry).count();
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
                self.guns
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
                    sc += 1000.0; // 粘住上一回合的反炮兵目标
                }
                if std::env::var("DS_ART_DBG").is_ok() && w.tick % 50 == 0 {
                    eprintln!(
                        "[dbg t{}] art cell {:?} art_str={:.0} reach={} near_line={} sc={:.0}",
                        w.tick, axial_to_offset(epos), art_str, reach, near_line, sc
                    );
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
        if let Some(gun_group) = self.forms.get_mut(9) {
            gun_group.policy = gun_policy;
        }
        let mut remaining: HashMap<usize, f64> = HashMap::new();
        let mut bombarded: HashMap<Axial, i32> = HashMap::new();
        let mut any_bombard = false;
        for (gk, id) in self.guns.clone().iter().enumerate() {
            let Some(&gi) = own_idx.get(id.as_str()) else { continue };
            decided[gi] = true;
            let u = &w.units[gi];
            let inf_close = foe_cells.iter().any(|&ec| {
                hex_distance(g.pos(ec), u.pos) <= 2
                    && foe_units[&ec].iter().any(|&k| w.units[k].kind == UnitKind::Infantry)
            });
            if inf_close {
                let back = neighbors_for(u.pos, me)
                    .into_iter()
                    .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                    .max_by_key(|&b| {
                        let min_e = foe_cells.iter().map(|&ec| hex_distance(g.pos(ec), b)).min().unwrap_or(10);
                        min_e * 10 - hex_distance(b, my_hq)
                    });
                if let Some(b) = back {
                    if u.path.len() != 1 || u.path[0] != b {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                    }
                    continue;
                }
            }
            let stack_f = stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            let my_atk = tpl(u.kind).attack * ratio(u) * stack_f;
            let mut best: Option<(f64, Axial)> = None;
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
                    let inf_n = units.iter().filter(|&&k| w.units[k].kind == UnitKind::Infantry).count();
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
            if std::env::var("DS_ART_DBG").is_ok() && w.tick % 50 == 0 {
                if let Some((_, t)) = best {
                    eprintln!(
                        "[dbg t{}] gun {} pos {:?} -> target {:?} art_focus={:?}",
                        w.tick, u.id, axial_to_offset(u.pos), axial_to_offset(t), art_focus.map(axial_to_offset)
                    );
                } else {
                    eprintln!("[dbg t{}] gun {} pos {:?} -> none art_focus={:?}", w.tick, u.id, axial_to_offset(u.pos), art_focus.map(axial_to_offset));
                }
            }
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
                    orders.push(Order { unit: u.id.clone(), bombard: Some(target), ..Default::default() });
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
                order_go(&mut orders, u, &p);
            } else if self.all_out && hex_distance(u.pos, foe_hq) > 8 {
                // 总攻：射程内没目标就往敌方大本营推进，推到 8 格内开火
                let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, foe_hq);
                let mut p = route(g, d, u.pos);
                let keep = p.iter().position(|&x| hex_distance(x, foe_hq) <= 8).map(|k| k + 1).unwrap_or(p.len());
                p.truncate(keep);
                order_go(&mut orders, u, &p);
            } else {
                let prow = (focus_row - gun_n / 2 + gk as i32).clamp(1, w.rows - 2);
                let pcol = if gk % 2 == 0 { art_c } else { (art_c + fwd).clamp(2, w.cols - 3) };
                let post = offset_to_axial(pcol, prow);
                if u.pos == post || (u.deployed() && hex_distance(u.pos, post) <= 2) {
                    // 已展开且炮位就在脚边：别为 1~2 格挪窝（挪一步就掉展开、掉所在格工事）
                    order_hold(&mut orders, u);
                } else {
                    let d = field_get(&mut fields, g, &foe_cnt, &zoc, &threat, post);
                    let p = route(g, d, u.pos);
                    order_go(&mut orders, u, &p);
                }
            }
        }

        self.set_state(9, if any_bombard { State::Support } else { State::FirePrep }, w.tick);

        // 指挥链快照（调试/回放用）：设了 DS_CHAIN_FILE 就每 8 回合把整棵树写进文件
        if w.tick % 8 == 0 {
            if let Ok(path) = std::env::var("DS_CHAIN_FILE") {
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    use std::io::Write;
                    let _ = writeln!(f, "=== {} ===\n{}", w.tick, self.chain_report(w));
                }
            }
        }

        orders
    }

    /// 换编：把在建制里的连刷新成当前还活着的；步兵旅三个营按哨位所在行重新切（北/中/南 各 1/3），
    /// 预备营 = 还没编进作战建制的活步兵连。
    fn refresh_org(&mut self, w: &World, me: Faction) {
        let alive: Vec<String> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.id.clone()).collect();
        let is_alive = |id: &str| alive.iter().any(|a| a == id);
        // 哨位连按行序切给「还没解散」的营（每营至少 DISSOLVE_MIN 连，不够就从最北/最南的营开始撤编）
        let mut su: Vec<(i32, String)> = Vec::new();
        for s in &self.slots {
            if let Some(id) = &s.owner {
                if is_alive(id.as_str()) {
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
            self.forms[drop].units.clear();
        }
        let m = active.len().max(1);
        for (k, &idx) in active.iter().enumerate() {
            let a = k * n / m;
            let b = (k + 1) * n / m;
            let units: Vec<String> = su[a..b].iter().map(|(_, id)| id.clone()).collect();
            let row = if a < b { su[(a + b) / 2].0 } else { axial_to_offset(self.forms[idx].anchor).1 };
            self.forms[idx].units = units;
            self.forms[idx].anchor = offset_to_axial(self.line_col, row);
        }
        // 团属炮（前 12 门）：本营还在就跟本营，否则跟锚点最近的营
        for gk in 0..12usize {
            let Some(gid) = self.guns.get(gk).cloned() else { continue };
            if !is_alive(gid.as_str()) || active.is_empty() {
                continue;
            }
            let own = 10 + gk;
            let to = if active.contains(&own) {
                own
            } else {
                let a = self.forms[own].anchor;
                *active.iter().min_by_key(|&&i| (hex_distance(self.forms[i].anchor, a), i)).unwrap()
            };
            self.forms[to].units.push(gid);
        }
        for k in 0..4 {
            if let Some(f) = self.forms.get_mut(2 + k) {
                f.units.clear();
            }
            if (0..3).all(|j| self.forms[10 + 3 * k + j].dissolved) {
                self.forms[2 + k].dissolved = true;
                self.forms[2 + k].state = State::Dissolved;
            }
        }
        for (ci, idx) in [6usize, 7].iter().enumerate() {
            if let Some(f) = self.forms.get_mut(*idx) {
                f.units = self.scouts.iter().skip(ci * 3).take(3).filter(|id| is_alive(id.as_str())).cloned().collect();
            }
        }
        if let Some(f) = self.forms.get_mut(1) {
            f.units.retain(|id| is_alive(id.as_str()));
        }
        if let Some(f) = self.forms.get_mut(9) {
            f.units = self.guns.iter().skip(12).filter(|id| is_alive(id.as_str())).cloned().collect();
        }
        // 预备营 = 没编进其它建制的活步兵连
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (idx, f) in self.forms.iter().enumerate() {
            if idx == 8 || idx == 23 || idx == 24 {
                continue;
            }
            for id in &f.units {
                used.insert(id.clone());
            }
        }
        for id in &self.scouts {
            used.insert(id.clone());
        }
        for id in &self.guns {
            used.insert(id.clone());
        }
        let rest: Vec<String> = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry && !used.contains(&u.id))
            .map(|u| u.id.clone())
            .collect();
        // 炮兵营护卫连：从预备营抽 2 个步兵连（缺编时补），编进 gun_guard 就不算预备营
        let rest_set: std::collections::HashSet<String> = rest.iter().cloned().collect();
        let mut guard: Vec<String> = self.gun_guard.iter().filter(|id| rest_set.contains(*id)).cloned().collect();
        guard.truncate(GUARD_N);
        let mut remain: Vec<String> = rest.iter().filter(|id| !guard.contains(*id)).cloned().collect();
        if guard.len() < GUARD_N && !remain.is_empty() {
            let gun_pos: Vec<Axial> = self
                .guns
                .iter()
                .filter_map(|id| w.units.iter().find(|u| &u.id == id && u.strength > 0.0).map(|u| u.pos))
                .collect();
            let center = if gun_pos.is_empty() {
                self.my_hq
            } else {
                let pts: Vec<(i32, i32)> = gun_pos.iter().map(|p| axial_to_offset(*p)).collect();
                offset_to_axial(
                    pts.iter().map(|p| p.0).sum::<i32>() / pts.len() as i32,
                    pts.iter().map(|p| p.1).sum::<i32>() / pts.len() as i32,
                )
            };
            while guard.len() < GUARD_N && !remain.is_empty() {
                let k = remain
                    .iter()
                    .enumerate()
                    .min_by_key(|(k, id)| {
                        w.units
                            .iter()
                            .find(|u| &u.id == *id)
                            .map(|u| (hex_distance(u.pos, center), *k))
                            .unwrap_or((999, *k))
                    })
                    .map(|(k, _)| k)
                    .unwrap();
                guard.push(remain.remove(k));
            }
        }
        // 编进护卫连的就不再是预备营的人（否则预备营先把它们派走，护卫连形同虚设）
        self.reserve.retain(|id| !guard.contains(id));
        if let Some(f) = self.forms.get_mut(23) {
            f.units = guard.clone();
        }
        self.gun_guard = guard;
        // 反炮兵突击营：保持 STRIKE_N 个连，缺了从预备营里挑最强的补
        let mut strike: Vec<String> = self.strike.iter().filter(|id| remain.contains(*id)).cloned().collect();
        strike.truncate(STRIKE_N);
        remain.retain(|id| !strike.contains(id));
        while strike.len() < STRIKE_N && !remain.is_empty() {
            let k = (0..remain.len())
                .max_by(|&a, &b| {
                    let sa = w.units.iter().find(|u| u.id == remain[a]).map(|u| u.strength).unwrap_or(0.0);
                    let sb = w.units.iter().find(|u| u.id == remain[b]).map(|u| u.strength).unwrap_or(0.0);
                    sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal).then(b.cmp(&a))
                })
                .unwrap();
            strike.push(remain.remove(k));
        }
        self.reserve.retain(|id| !strike.contains(id));
        if let Some(f) = self.forms.get_mut(24) {
            f.units = strike.clone();
        }
        self.strike = strike;
        if let Some(f) = self.forms.get_mut(8) {
            f.units = remain;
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
            State::Flank => "迂回",
            State::Stage => "集结",
            State::Assault => "强攻",
            State::Regroup => "重整",
            State::Reserve => "预备",
            State::Reinforce => "增援",
            State::Counter => "反冲击",
            State::FirePrep => "炮火准备",
            State::Support => "炮火支援",
            State::Dissolved => "解散",
        }
    }

    /// 指挥链快照（调试/展示用）：每行一个建制单位，带层级缩进、中文状态、
    /// 包含的全部连里「活着/编制」的步兵与炮兵数。
    /// 指令时间表用：每个编队（没解散的）的 (名字, 层级, 上级, 策略, 状态, 下属连 id)。只读，不影响决策。
    pub fn formation_table(&self) -> Vec<(String, u8, Option<usize>, String, String, Vec<String>)> {
        self.forms
            .iter()
            .filter(|f| !f.dissolved)
            .map(|f| {
                (
                    f.name.to_string(),
                    f.level,
                    f.parent,
                    f.policy.cn().to_string(),
                    if f.sortie { "出击".to_string() } else { Ai::state_cn(f.state).to_string() },
                    f.units.clone(),
                )
            })
            .collect()
    }

    pub fn chain_report(&self, w: &World) -> String {
        fn tally(f: &Formation, forms: &[Formation], w: &World, acc: &mut [i32; 4]) {
            for id in &f.units {
                if let Some(u) = w.units.iter().find(|u| &u.id == id) {
                    let base = match u.kind {
                        UnitKind::Infantry => 0,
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
                    tally(&forms[c], forms, w, acc);
                }
            }
        }
        fn walk(forms: &[Formation], i: usize, depth: usize, w: &World, out: &mut String) {
            let f = &forms[i];
            if f.dissolved {
                return;
            }
            let mut acc = [0i32; 4]; // 步活, 步编, 炮活, 炮编
            tally(f, forms, w, &mut acc);
            out.push_str(&format!(
                "{}{} (L{},上级{:?}) [{}] 步{}/{} 炮{}/{} 锚点({},{}) 策略={}\n",
                "  ".repeat(depth),
                f.name,
                f.level,
                f.parent,
                if f.sortie { "出击" } else { Ai::state_cn(f.state) },
                acc[0], acc[1], acc[2], acc[3],
                axial_to_offset(f.anchor).0,
                axial_to_offset(f.anchor).1,
                f.policy.cn()
            ));
            for &c in &f.children {
                if c < forms.len() {
                    walk(forms, c, depth + 1, w, out);
                }
            }
        }
        let mut out = String::new();
        if !self.forms.is_empty() {
            walk(&self.forms, 0, 0, w, &mut out);
        }
        out
    }

    /// 师部每 12 回合根据预备兵力决定防御姿态，团部向各营下发。
    /// 固守期间，团部可令剩两连或更少的营撤下，由预备营顶替。
    fn directives(&mut self) {
        let reserves = self.reserve.len();
        let Some(division) = self.forms.first_mut() else { return };
        let line_policy = if reserves < 4 {
            division.policy = Policy::DefenceInDepth;
            Policy::DefenceInDepth
        } else {
            division.policy = Policy::Command;
            Policy::HoldLine
        };
        for regiment in 2..=5 {
            self.forms[regiment].policy = line_policy;
            let regiment_policy = self.forms[regiment].policy;
            for battalion in self.forms[regiment].children.clone() {
                let f = &mut self.forms[battalion];
                f.policy = if regiment_policy == Policy::HoldLine && f.units.len() <= 2 {
                    Policy::Refit
                } else {
                    regiment_policy
                };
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
        for f in self.forms.iter_mut() {
            f.units.retain(|id| own_idx.contains_key(id.as_str()));
        }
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
                for id in &f.units {
                    if let Some(&ui) = own_idx.get(id.as_str()) {
                        let p = w.units[ui].pos;
                        if foe_pos.iter().any(|&e| hex_distance(e, p) <= 2) {
                            contact = true;
                            break;
                        }
                    }
                }
            }
            let under_force = self.forms.get(idx).is_some_and(|f| f.units.len() < f.full);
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
            let _ = under_force;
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
        orders: &mut Vec<Order>,
    ) {
        for f in self.forms.iter_mut() {
            f.sortie = false;
        }
        let slot_owner: std::collections::HashSet<&str> =
            self.slots.iter().filter_map(|s| s.owner.as_deref()).collect();
        let fwd = self.fwd;
        // 我方炮兵正在轰击的格子（上回合下的炮击命令）；炮兵是否稳固
        let my_guns: Vec<usize> = self.guns.iter().filter_map(|id| own_idx.get(id.as_str()).copied()).collect();
        let shelled_cells: std::collections::HashSet<Axial> = my_guns.iter().filter_map(|&i| w.units[i].bombard_target).collect();
        let guns_secure = !my_guns.is_empty()
            && !my_guns.iter().any(|&i| {
                foe_cells.iter().any(|&c| {
                    hex_distance(g.pos(c), w.units[i].pos) <= 4 && foe_units[&c].iter().any(|&j| w.units[j].kind == UnitKind::Infantry)
                })
            });
        let mut taken: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for idx in 10usize..22 {
            let Some(f) = self.forms.get(idx) else { continue };
            if f.dissolved || f.policy != Policy::HoldLine {
                continue;
            }
            // 团里三个营都没接敌 → 团「没事干」，看得更远
            let reg = f.parent.unwrap_or(0);
            let idle_reg = self.forms.get(reg).is_some_and(|r| {
                r.children.iter().all(|&c| self.forms.get(c).is_none_or(|b| b.dissolved || b.state == State::Hold))
            });
            let mut comps: Vec<usize> = f
                .units
                .iter()
                .filter(|id| slot_owner.contains(id.as_str()))
                .filter_map(|id| own_idx.get(id.as_str()).copied())
                .filter(|&i| {
                    let u = &w.units[i];
                    u.kind == UnitKind::Infantry && u.strength >= SORTIE_MIN_RATIO * tpl(u.kind).max_strength && !taken.contains(&i)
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
                        if e.kind == UnitKind::Infantry {
                            foe_str += e.strength;
                            inf_hit = true;
                        } else {
                            foe_str += 0.3 * e.strength;
                            art_hit = true;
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
                .filter(|u| u.faction != w.units[comps[0]].faction.enemy() && u.strength > 0.0 && u.kind == UnitKind::Infantry)
                .filter(|u| hex_distance(u.pos, center) <= radius)
                .map(|u| u.strength)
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
                    orders.retain(|o| o.unit != u.id);
                    taken.insert(i);
                    self.forms[idx].sortie = true;
                    if adj {
                        order_attack(orders, u, t);
                    } else if s2 != u.pos {
                        let d = field_get(fields, g, foe_cnt, zoc, threat, s2);
                        let p = route(g, d, u.pos);
                        order_go(orders, u, &p);
                    } else {
                        order_hold(orders, u);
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
                orders.retain(|o| o.unit != u.id);
                taken.insert(i);
                sent = true;
                *dirs.entry(t).or_default() += 1;
                if adj {
                    order_attack(orders, u, t);
                } else {
                    *claim.entry(s).or_default() += 1;
                    if s == u.pos {
                        order_hold(orders, u);
                    } else {
                        let d = field_get(fields, g, foe_cnt, zoc, threat, s);
                        let p = route(g, d, u.pos);
                        order_go(orders, u, &p);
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
            if kids.iter().any(|&b| self.forms[b].sortie || self.forms[b].policy != Policy::HoldLine) {
                continue;
            }
            let mut comps: Vec<(usize, usize)> = Vec::new();
            for &b in &kids {
                for id in &self.forms[b].units {
                    if !slot_owner.contains(id.as_str()) {
                        continue;
                    }
                    if let Some(&i) = own_idx.get(id.as_str()) {
                        if w.units[i].kind == UnitKind::Infantry && !taken.contains(&i) {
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
                if let Some(goal) = march_to {
                    orders.retain(|o| o.unit != u.id);
                    taken.insert(i);
                    self.forms[b].sortie = true;
                    let d = field_get(fields, g, foe_cnt, zoc, threat, goal);
                    let p = route(g, d, u.pos);
                    order_go(orders, u, &p);
                    continue;
                }
                let Some((t, s, adj)) = self.best_attack_slot(w, g, own_cnt, foe_cnt, foe_units, &targets, &dirs, &claim, center, 60.0, u)
                else {
                    continue;
                };
                orders.retain(|o| o.unit != u.id);
                taken.insert(i);
                self.forms[b].sortie = true;
                *dirs.entry(t).or_default() += 1;
                if adj {
                    order_attack(orders, u, t);
                } else {
                    *claim.entry(s).or_default() += 1;
                    if s == u.pos {
                        order_hold(orders, u);
                    } else {
                        let d = field_get(fields, g, foe_cnt, zoc, threat, s);
                        let p = route(g, d, u.pos);
                        order_go(orders, u, &p);
                    }
                }
            }
        }
    }

    /// 解散：活步兵连 < DISSOLVE_MIN 的营撤销番号，剩下的连（含团属炮）编进锚点最近的营（不限本团）。
    fn dissolve_small(&mut self, w: &World, own_idx: &HashMap<&str, usize>, tick: i32) {
        loop {
            let inf_alive = |f: &Formation| {
                f.units.iter().filter(|id| own_idx.get(id.as_str()).is_some_and(|&i| w.units[i].kind == UnitKind::Infantry)).count()
            };
            let active: Vec<usize> = (10usize..22).filter(|&i| self.forms.get(i).is_some_and(|f| !f.dissolved)).collect();
            if active.len() <= 1 {
                return;
            }
            let Some(&small) = active.iter().find(|&&i| inf_alive(&self.forms[i]) < DISSOLVE_MIN) else { return };
            let anchor = self.forms[small].anchor;
            let to = *active
                .iter()
                .filter(|&&i| i != small)
                .min_by_key(|&&i| (hex_distance(self.forms[i].anchor, anchor), i))
                .unwrap();
            let moved = std::mem::take(&mut self.forms[small].units);
            self.forms[small].dissolved = true;
            self.set_state(small, State::Dissolved, tick);
            self.forms[to].units.extend(moved);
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
        members: &[usize],
        fields: &mut HashMap<usize, Vec<i32>>,
        orders: &mut Vec<Order>,
    ) {
        let foe_hq = self.foe_hq;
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
            order_hold(orders, &w.units[i]);
        }
        for &i in &extra {
            let u = &w.units[i];
            if u.pos == foe_hq {
                order_hold(orders, u);
            } else if u.pos.neighbors().contains(&foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0) {
                order_attack(orders, u, foe_hq);
            } else {
                let d = field_get(fields, g, foe_cnt, zoc, threat, foe_hq);
                let p = route(g, d, u.pos);
                order_go(orders, u, &p);
            }
        }
        rest.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
        for &i in &rest {
            let u = &w.units[i];
            if posts.contains(&u.pos) && claim[&u.pos] <= 2 {
                order_hold(orders, u);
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
                    order_hold(orders, u);
                } else {
                    let d = field_get(fields, g, foe_cnt, zoc, threat, p);
                    let path = route(g, d, u.pos);
                    order_go(orders, u, &path);
                }
            } else {
                order_hold(orders, u);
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
        members: &[usize],
        targets: &[Axial],
        zoc: &[bool],
        threat: &[i32],
        fields: &mut HashMap<usize, Vec<i32>>,
        orders: &mut Vec<Order>,
    ) {
        let foe_hq = self.foe_hq;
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
            order_hold(orders, &w.units[i]);
        }
        for &i in &free {
            let u = &w.units[i];
            let Some((t, s, adj)) =
                self.best_attack_slot(w, g, own_cnt, foe_cnt, foe_units, targets, &dirs, &claim, foe_hq, 60.0, u)
            else {
                let d = field_get(fields, g, foe_cnt, zoc, threat, foe_hq);
                let p = route(g, d, u.pos);
                order_go(orders, u, &p);
                continue;
            };
            if adj {
                order_attack(orders, u, t);
                *dirs.entry(t).or_default() += 1;
            } else {
                *claim.entry(s).or_default() += 1;
                *dirs.entry(t).or_default() += 1;
                if s == u.pos {
                    order_hold(orders, u);
                } else {
                    let d = field_get(fields, g, foe_cnt, zoc, threat, s);
                    let p = route(g, d, u.pos);
                    order_go(orders, u, &p);
                }
            }
        }
    }
}
