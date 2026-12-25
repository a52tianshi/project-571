//! AI 擂台选手「Gemini」（id: `ai-gemini`（旧名 `lab-gemini`））—— 第二轮进化版。
//!
//! 核心架构：「全域展开控制网 + 纵深侦察哨 + 步炮双机动预备队 + 引擎克隆多回合前瞻推演 + 匈牙利最优分配」
//! 1. 全幅视野与隔格展开控制区防线（ZOC Screen & Recon Net）：
//!    - 利用“停满 4 回合自动展开、控制区横挪翻倍至 12 点进度、直射减速 1、挨炮 ×0.7”新规，正面以隔格（stride=2）
//!      展开步兵封锁宽正面，南北两翼走廊布设拒绝护翼哨位，仅用约 1/3 步兵即构建横跨全图 0..rows 的无死角视野与控制区网。
//!    - 前出 6 路纵深机动侦察哨实时点亮中场迷雾（与敌保持 7~8 格安全距离弹性伸缩），彻底杜绝敌军偷渡盲区。
//! 2. 步炮双机动预备队与零看戏动态调度（Dual Mobile Reserves & Zero Idleness）：
//!    - 步兵与火炮均保留高机动预备队：哪里吃紧（两翼走廊反偷袭伏击、正面承压补口、大本营告急）即向哪里机动合围；
//!    - 动态释放静默防区：一旦全图视野与战损情报确认敌主力方位，无敌情方向的冗余防线连自动转入机动预备队投入主战场包抄，
//!      仅保留极少量视野警戒哨，确保全军无一连远离战场“看戏”。
//! 3. 侦察先行两翼机动群 + 96 回合控制区外环护城（Recon-First Wings & ZOC Siege Ring）：
//!    - 两翼推进途中优先配合预备队在走廊内合围歼灭敌方偷家分队；抵达敌后迷雾外先派单哨探明敌大本营虚实并通过前瞻模拟验算：
//!      敌后空虚则果断夺城，占领后以“城内 3~4 连抗炮 + 外环展开控制区阻援圈”稳守 96 回合；敌后重兵铁桶则绝不送死，立即内切夹击敌炮阵与主力侧后。
//! 4. 铁壁护家与 96 回合紧急反夺城（HQ Fortress & Defcon-1 Recapture）：
//!    - 核心驻军据守大本营深壕展开，遇袭时预备队在 1~2 环展开控制区阻截敌多路夹击；一旦大本营遭敌逼近或踩占，立即按最高优先级抽调内线步炮多路合围清剿。
//! 5. 计算量赋能（20 ms 预算）：
//!    - 最小费用增广路二分图最优匹配（Min-Cost Bipartite Assignment）：防线驻位、走廊伏击位、多路围攻位全局零交叉同步分配；
//!    - 控制区与火炮威胁感知寻路（ZOC & Threat-Aware A*）：精确折算敌展开控制区 12 点行军进度、直射减速与炮火暴露代价；
//!    - 引擎级克隆多回合前瞻推演（Multi-Tick `World` Rollout Simulator）：接战时克隆局部战场并内置敌方响应策略，对“控制区固守反击 /
//!      北翼尖卷击 / 南翼尖或弱点突破 / 反炮兵对决”等候选方案推演 8 回合，择优执行。

use crate::arena::vision_mask;
use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::time::Instant;

pub const ID: &str = "ai-gemini";
/// 写这个 AI 的模型。
pub const MODEL: &str = "Gemini 4 Carbon";
pub const NAME: &str = "ai-gemini（Gemini 4 Carbon）";

// ---- 战略与兵力编组常量
const SCOUT_KEEP_DIST: i32 = 7;
const SCOUT_RETREAT_DIST: i32 = 5;
const INTEL_TTL_TAC: i32 = 55;
const INTEL_TTL_REAR: i32 = 85;
const HQ_ALERT_RADIUS: i32 = 18;
const HQ_CRISIS_RADIUS: i32 = 10;

// ---- 交战与步炮协同常量
const STAGE_DIST: i32 = 4;
const ART_STANDOFF: i32 = 8;
const ART_RETREAT_DIST: i32 = 3;
const ART_LEASH: i32 = 9;
const GUARD_RADIUS: i32 = 5;
const SLOT_SEARCH_RADIUS: i32 = 18;

// ---- 推演与计算预算常量（确保单回合远低于 80ms，平均 ~4-12ms）
const ROLLOUT_TICKS: usize = 10;
const ROLLOUT_RADIUS: i32 = 18;
const TURN_SOFT_BUDGET_MS: u128 = 26;
const LARGE_BATTLE_PATH_BUDGET: usize = 180_000;
const MAX_PATH_EXPANSIONS: usize = 18_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NavMode {
    Combat,
    Stealth,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TacticalPosture {
    ZocHoldCounter,
    EnvelopPrimary,
    EnvelopSecondary,
    CounterBatteryStand,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WingState {
    Advance,
    Probe,
    SiegeHq,
    PivotFlank,
}

struct WingGroup {
    members: Vec<String>,
    north: bool,
    lane_row: i32,
    inward: i32,
    state: WingState,
    waypoints: Vec<Axial>,
    wp_idx: usize,
    wp_since: i32,
    probe_since: Option<i32>,
}

#[derive(Clone, Copy)]
struct EnemyIntel {
    pos: Axial,
    kind: UnitKind,
    strength: f64,
    entrench: i32,
    deployed: bool,
    tick: i32,
}

struct Grid {
    cols: i32,
    rows: i32,
}

impl Grid {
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
    fn inside(&self, a: Axial) -> bool {
        self.cell(a).is_some()
    }
}

/// 180° 中心对称排序键：确保执蓝与执红在所有平手决策上完全镜像对称。
#[inline]
fn sym_key(a: Axial, me: Faction) -> (i32, i32) {
    if me == Faction::Blue {
        (a.q, a.r)
    } else {
        (-a.q, -a.r)
    }
}

#[inline]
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

#[inline]
fn melee_ratio(u: &Unit) -> f64 {
    f64::max(0.25, u.strength / tpl(u.kind).max_strength)
}

#[inline]
fn ranged_ratio(u: &Unit) -> f64 {
    f64::max(0.30, u.strength / tpl(u.kind).max_strength)
}

#[inline]
fn art_dmg_mult(u: &Unit) -> f64 {
    entrench_factor_art(u.entrench) * if u.deployed() { DEPLOYED_ART_FACTOR } else { 1.0 }
}

#[derive(Default)]
pub struct Ai {
    formed: bool,
    line_col: i32,
    art_col: i32,

    /// 核心大本营守军 ID
    garrison: Vec<String>,
    /// 前出机动侦察哨：(连 ID, 负责行)
    scouts: Vec<(String, i32)>,
    /// 全幅展开控制区防线桩位：(坐标, 是否为两翼走廊警戒桩, 当前绑定的连 ID)
    screen_posts: Vec<(Axial, bool, Option<String>)>,
    /// 机动步兵预备队 ID
    reserve_inf: Vec<String>,
    /// 两翼侦察突击群
    wings: Vec<WingGroup>,
    /// 核心阵地火炮（ID -> 预设阵位）与机动火炮预备队（ID 列表）
    core_guns: HashMap<String, Axial>,
    mobile_guns: Vec<String>,

    /// 全局战役态势
    offensive_mode: bool,
    offensive_since: Option<i32>,
    relaunch_done: bool,
    focus_anchor: Option<(Axial, i32)>,
    cached_posture: Option<(TacticalPosture, i32, usize)>,
    last_front_clash_tick: i32,
    est_my_hq_hold: i32,
    est_foe_hq_hold: i32,

    /// 战场记忆与战损确认
    known_dug: Vec<[i32; 6]>,
    known_cols: i32,
    known_rows: i32,
    intel: HashMap<String, EnemyIntel>,
    prev_visible: HashMap<String, Axial>,
    confirmed_dead: HashSet<String>,
    ever_seen_inf: HashSet<String>,

    /// 寻路缓存与战术导航器
    last_dest: HashMap<String, (Axial, i32, NavMode)>,
    nav: TacticalNav,
}

impl Ai {
    pub fn new() -> Self {
        Self::default()
    }

    fn build_wing_waypoints(&self, w: &World, me: Faction, lane_row: i32, inward: i32) -> Vec<Axial> {
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let edge_col = if fwd == 1 { (w.cols - 2).max(0) } else { 1.min(w.cols - 1) };
        let (foe_hq_col, foe_hq_row) = axial_to_offset(headquarters(w.cols, w.rows, me.enemy()));

        let mut wps = Vec::new();
        let mut c = self.line_col + fwd * 8;
        let stop_col = (foe_hq_col + fwd * 3).clamp(1, w.cols - 2);
        while fwd * (stop_col - c) > 0 {
            wps.push(offset_to_axial(c.clamp(1, w.cols - 2), lane_row));
            c += fwd * 12;
        }
        wps.push(offset_to_axial(edge_col, lane_row));

        let probe_dist = if w.per_side_count() < 40 { 6 } else { 12 };
        let stage_row = (foe_hq_row - inward * probe_dist).clamp(2, w.rows - 3);
        let mut r = lane_row;
        while inward * (stage_row - r) > 8 {
            r += inward * 9;
            wps.push(offset_to_axial(edge_col, r.clamp(1, w.rows - 2)));
        }
        wps.push(offset_to_axial(edge_col, stage_row));
        wps
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.formed = true;
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let my_hq = headquarters(w.cols, w.rows, me);
        let (hq_col, hq_row) = axial_to_offset(my_hq);

        let mine: Vec<&Unit> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).collect();
        let spawn_front = mine
            .iter()
            .map(|u| fwd * axial_to_offset(u.pos).0)
            .max()
            .unwrap_or(fwd * hq_col)
            * fwd;

        let ahead_hq = if w.per_side_count() < 40 { 12 } else { 15 };
        self.line_col = if fwd == 1 {
            (hq_col + ahead_hq).max(spawn_front + 4)
        } else {
            (hq_col - ahead_hq).min(spawn_front - 4)
        }
        .clamp(3, w.cols - 4);
        self.art_col = (hq_col + fwd * 9).clamp(2, w.cols - 3);
        if fwd * (self.line_col - self.art_col) > 6 {
            self.art_col = (self.line_col - fwd * 5).clamp(2, w.cols - 3);
        }

        let mut inf: Vec<&Unit> = mine.iter().copied().filter(|u| u.kind == UnitKind::Infantry).collect();
        let n_inf = inf.len();

        // 1. 核心大本营守军（100 档 3 连：2 连驻大本营深壕 + 1 连正前护卫）
        let gar_n = if n_inf >= 30 {
            (n_inf / 26).clamp(3, 6)
        } else if n_inf >= 10 {
            2
        } else {
            1
        }
        .min(n_inf);
        inf.sort_by_key(|u| (hex_distance(u.pos, my_hq), sym_key(u.pos, me)));
        self.garrison = inf.drain(..gar_n).map(|u| u.id.clone()).collect();

        // 2. 前出机动侦察哨（100 档 6 连，均匀覆盖全图南北各走廊与中场航道）
        let scout_n = if n_inf >= 40 {
            (n_inf / 13).clamp(4, 8)
        } else if n_inf >= 18 {
            2
        } else {
            0
        }
        .min(inf.len());
        if scout_n > 0 {
            let mut lanes = Vec::with_capacity(scout_n);
            for k in 0..scout_n {
                let r_sym = 3 + ((w.rows - 7) * (2 * k as i32 + 1)) / (2 * scout_n as i32);
                let r = if me == Faction::Blue { r_sym } else { w.rows - 1 - r_sym };
                lanes.push(r.clamp(1, w.rows - 2));
            }
            lanes.sort_unstable();
            // 从最前排就近抽调侦察哨
            inf.sort_by_key(|u| (-fwd * axial_to_offset(u.pos).0, sym_key(u.pos, me)));
            let mut pool: Vec<&Unit> = inf.drain(..(scout_n * 3).min(inf.len())).collect();
            for &lr in &lanes {
                if let Some(best_k) = (0..pool.len()).min_by_key(|&k| ((axial_to_offset(pool[k].pos).1 - lr).abs(), k)) {
                    let u = pool.remove(best_k);
                    self.scouts.push((u.id.clone(), lr));
                }
            }
            inf.extend(pool);
        }

        // 3. 构建全幅隔格展开控制区防线（ZOC Screen）：
        //    - 中央正面（hq_row ± 18 行）：每隔 2 行一个展开控制区支点（约 18~19 个连封锁 38 行正面！）
        //    - 南北两翼走廊（直至距边 2 行）：每隔 3 行一个微向后折的拒绝护翼警戒支点（各 4 个连，重叠 10 格视野 + 控制区锁死全走廊！）
        let mut raw_posts: Vec<(Axial, bool)> = Vec::new();
        let center_half = (w.rows / 4 + 2).min(w.rows / 2 - 2).max(4);
        let c_top = (hq_row - center_half).max(2);
        let c_bot = (hq_row + center_half).min(w.rows - 3);

        // 为保证蓝红严格中心对称，按对称行偏移生成桩位
        let mut r = c_top;
        while r <= c_bot {
            let actual_r = if me == Faction::Blue { r } else { w.rows - 1 - r };
            raw_posts.push((offset_to_axial(self.line_col, actual_r.clamp(1, w.rows - 2)), false));
            r += 2;
        }
        // 北走廊与南走廊拒绝护翼桩位（向后缩 2 列防包抄，视野与控制区直抵地图极边 row 0 与 rows-1）
        let flank_col = (self.line_col - fwd * 2).clamp(2, w.cols - 3);
        let mut fr = c_top - 3;
        while fr >= 2 {
            let actual_r = if me == Faction::Blue { fr } else { w.rows - 1 - fr };
            raw_posts.push((offset_to_axial(flank_col, actual_r.clamp(1, w.rows - 2)), true));
            fr -= 3;
        }
        if c_top >= 4 {
            let edge_r = if me == Faction::Blue { 1 } else { w.rows - 2 };
            if !raw_posts.iter().any(|(p, _)| (axial_to_offset(*p).1 - edge_r).abs() <= 1) {
                raw_posts.push((offset_to_axial(flank_col, edge_r), true));
            }
        }
        let mut sr = c_bot + 3;
        while sr <= w.rows - 3 {
            let actual_r = if me == Faction::Blue { sr } else { w.rows - 1 - sr };
            raw_posts.push((offset_to_axial(flank_col, actual_r.clamp(1, w.rows - 2)), true));
            sr += 3;
        }
        if c_bot <= w.rows - 5 {
            let edge_r = if me == Faction::Blue { w.rows - 2 } else { 1 };
            if !raw_posts.iter().any(|(p, _)| (axial_to_offset(*p).1 - edge_r).abs() <= 1) {
                raw_posts.push((offset_to_axial(flank_col, edge_r), true));
            }
        }
        raw_posts.sort_by_key(|(p, _)| (axial_to_offset(*p).1, sym_key(*p, me)));
        raw_posts.dedup_by_key(|(p, _)| *p);

        // 小规模对局裁剪桩位数，留足机动部队
        let max_screen = (inf.len() * 45 / 100).max(4).min(raw_posts.len());
        if raw_posts.len() > max_screen {
            raw_posts.sort_by_key(|(p, _)| ((axial_to_offset(*p).1 - hq_row).abs(), sym_key(*p, me)));
            raw_posts.truncate(max_screen);
            raw_posts.sort_by_key(|(p, _)| (axial_to_offset(*p).1, sym_key(*p, me)));
        }

        // 4. 两翼侦察突击群（100 档各 9 连 = 共 18 连；小局不拆两翼直接转机动主力）
        let wing_each = if n_inf >= 36 {
            (n_inf * 11 / 100).clamp(5, 14)
        } else {
            0
        };
        if wing_each * 2 <= inf.len().saturating_sub(raw_posts.len() + 4) && wing_each > 0 {
            inf.sort_by_key(|u| (axial_to_offset(u.pos).1, -fwd * axial_to_offset(u.pos).0, sym_key(u.pos, me)));
            let north_ids: Vec<String> = inf.drain(..wing_each).map(|u| u.id.clone()).collect();
            let south_ids: Vec<String> = inf.drain(inf.len() - wing_each..).map(|u| u.id.clone()).collect();
            let n_lane = 1.min(w.rows - 1);
            let s_lane = (w.rows - 2).max(0);
            let n_wps = self.build_wing_waypoints(w, me, n_lane, 1);
            let s_wps = self.build_wing_waypoints(w, me, s_lane, -1);
            self.wings.push(WingGroup {
                members: north_ids,
                north: true,
                lane_row: n_lane,
                inward: 1,
                state: WingState::Advance,
                waypoints: n_wps,
                wp_idx: 0,
                wp_since: w.tick,
                probe_since: None,
            });
            self.wings.push(WingGroup {
                members: south_ids,
                north: false,
                lane_row: s_lane,
                inward: -1,
                state: WingState::Advance,
                waypoints: s_wps,
                wp_idx: 0,
                wp_since: w.tick,
                probe_since: None,
            });
        }

        // 5. 用最小费用二分图匹配将控制区桩位分给就近步兵，剩余全部编入高机动步兵预备队（100 档约 25~27 个连！）
        let cost_fn = |u_idx: usize, p_idx: usize| -> i64 {
            (hex_distance(inf[u_idx].pos, raw_posts[p_idx].0) as i64) * 10
        };
        let matching = min_cost_assign(inf.len(), raw_posts.len(), cost_fn);
        let mut assigned_inf = vec![false; inf.len()];
        self.screen_posts = raw_posts.into_iter().map(|(p, fl)| (p, fl, None)).collect();
        for (u_idx, opt_p) in matching.into_iter().enumerate() {
            if let Some(p_idx) = opt_p {
                assigned_inf[u_idx] = true;
                self.screen_posts[p_idx].2 = Some(inf[u_idx].id.clone());
            }
        }
        for (u_idx, u) in inf.into_iter().enumerate() {
            if !assigned_inf[u_idx] {
                self.reserve_inf.push(u.id.clone());
            }
        }

        // 6. 火炮编组：60% 核心骨干火炮（100 档 12 门，黄金点同时覆盖正面与大本营）+ 40% 机动预备火炮（100 档 8 门，随时跨区增援集火）
        let mut guns: Vec<&Unit> = mine.iter().copied().filter(|u| u.kind == UnitKind::Artillery).collect();
        guns.sort_by_key(|u| (axial_to_offset(u.pos).1, sym_key(u.pos, me)));
        let gn = guns.len();
        if gn > 0 {
            let mob_n = if gn >= 8 { (gn * 2) / 5 } else { gn / 3 };
            let core_n = gn - mob_n;

            // 生成一格一炮错列核心炮位（围绕 hq_row 展开，确保距 my_hq <= 10 且距正面 <= 7）
            let mut candidate_posts: Vec<Axial> = Vec::with_capacity(core_n);
            let start_r = hq_row - (core_n as i32) + 1;
            for k in 0..core_n as i32 {
                let r_sym = (start_r + k * 2).clamp(3, w.rows - 4);
                let c = (self.art_col + fwd * (k % 2)).clamp(2, w.cols - 3);
                candidate_posts.push(offset_to_axial(c, r_sym));
            }
            // 去重确保一格一炮
            let mut used: HashSet<Axial> = HashSet::new();
            for p in candidate_posts.iter_mut() {
                if !used.insert(*p) {
                    if let Some(nb) = neighbors_for(*p, me).into_iter().find(|nb| {
                        let (nc, nr) = axial_to_offset(*nb);
                        nc >= 1 && nr >= 1 && nc < w.cols - 1 && nr < w.rows - 1 && !used.contains(nb)
                    }) {
                        *p = nb;
                        used.insert(nb);
                    }
                }
            }

            let g_match = min_cost_assign(guns.len(), candidate_posts.len(), |gi, pi| {
                let d = hex_distance(guns[gi].pos, candidate_posts[pi]) as i64;
                // 优先把靠近中心的炮留作核心炮，外侧炮作为两翼高机动预备炮
                let center_bias = (axial_to_offset(guns[gi].pos).1 - hq_row).abs() as i64;
                d * 10 + center_bias * 2
            });
            for (gi, opt_p) in g_match.into_iter().enumerate() {
                if let Some(pi) = opt_p {
                    self.core_guns.insert(guns[gi].id.clone(), candidate_posts[pi]);
                } else {
                    self.mobile_guns.push(guns[gi].id.clone());
                }
            }
        }
    }

    #[inline]
    fn enemy_trench_vs(&self, w: &World, g: &Grid, foe_idx: usize, from: Axial) -> i32 {
        let e = &w.units[foe_idx];
        if e.entrench <= 0 {
            return 0;
        }
        match (g.cell(e.pos), hex_dir_toward(e.pos, from)) {
            (Some(ti), Some(d)) if ti < self.known_dug.len() => trench_from(&self.known_dug[ti], d),
            _ => e.entrench,
        }
    }

    fn update_intel(&mut self, w: &World, me: Faction, g: &Grid, seen: &[bool]) {
        let n = (w.cols * w.rows) as usize;
        if self.known_dug.len() != n || self.known_cols != w.cols || self.known_rows != w.rows {
            self.known_dug = vec![[0; 6]; n];
            self.known_cols = w.cols;
            self.known_rows = w.rows;
        }
        for c in 0..n {
            if seen[c] {
                self.known_dug[c] = w.tiles[c].dug;
            }
        }
        let in_sight = |a: Axial| g.cell(a).is_some_and(|c| seen[c]);

        let mut curr_vis: HashMap<String, Axial> = HashMap::new();
        for u in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            curr_vis.insert(u.id.clone(), u.pos);
            self.confirmed_dead.remove(&u.id);
            if u.kind == UnitKind::Infantry {
                self.ever_seen_inf.insert(u.id.clone());
            }
            self.intel.insert(
                u.id.clone(),
                EnemyIntel {
                    pos: u.pos,
                    kind: u.kind,
                    strength: u.strength,
                    entrench: u.entrench,
                    deployed: u.deployed(),
                    tick: w.tick,
                },
            );
        }

        // 战损确认：上回合可见、本回合消失，且原位置及全部相邻格均在视野内（不可能走出视野）-> 确认歼灭！
        for (id, prev_pos) in &self.prev_visible {
            if !curr_vis.contains_key(id)
                && in_sight(*prev_pos)
                && prev_pos.neighbors().iter().all(|&nb| !g.inside(nb) || in_sight(nb))
            {
                self.confirmed_dead.insert(id.clone());
                self.intel.remove(id);
            }
        }
        self.prev_visible = curr_vis;

        let dead = &self.confirmed_dead;
        let vis = &self.prev_visible;
        self.intel.retain(|id, rec| {
            !dead.contains(id)
                && (vis.contains_key(id) || (!in_sight(rec.pos) && w.tick - rec.tick <= INTEL_TTL_REAR))
        });

        // 跟踪双方大本营占领倒计时（用于精确评估攻城/回援紧迫度）
        let my_hq = headquarters(w.cols, w.rows, me);
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let foe_on_my_hq = w.units.iter().any(|u| u.faction != me && u.strength > 0.0 && u.pos == my_hq);
        let me_on_foe_hq = w.units.iter().any(|u| u.faction == me && u.strength > 0.0 && u.pos == foe_hq);
        self.est_foe_hq_hold = if foe_on_my_hq { self.est_foe_hq_hold + 1 } else { 0 };
        self.est_my_hq_hold = if me_on_foe_hq { self.est_my_hq_hold + 1 } else { 0 };
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let turn_start = Instant::now();
        let g = Grid { cols: w.cols, rows: w.rows };
        let n = (w.cols * w.rows) as usize;

        if !self.formed {
            self.form(w, me);
        }

        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let my_hq = headquarters(w.cols, w.rows, me);
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let (hq_col, hq_row) = axial_to_offset(my_hq);

        // ---- 1. 占位统计、全军视野与情报记忆更新
        let mut own_cnt = vec![0i32; n];
        let mut foe_cnt = vec![0i32; n];
        let mut foe_units: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut own_id_to_idx: HashMap<&str, usize> = HashMap::new();

        for (i, u) in w.units.iter().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            let Some(c) = g.cell(u.pos) else { continue };
            if u.faction == me {
                own_cnt[c] += 1;
                own_id_to_idx.insert(u.id.as_str(), i);
            } else {
                foe_cnt[c] += 1;
                foe_units.entry(c).or_default().push(i);
            }
        }

        let seen = vision_mask(
            w.cols,
            w.rows,
            w.units
                .iter()
                .filter(|u| u.faction == me && u.strength > 0.0)
                .map(|u| u.pos),
            VISION_RANGE,
        );
        self.update_intel(w, me, &g, &seen);
        let in_sight = |a: Axial| g.cell(a).is_some_and(|c| seen[c]);

        // 清理阵亡编制并回收走散单位
        self.garrison.retain(|id| own_id_to_idx.contains_key(id.as_str()));
        self.scouts.retain(|(id, _)| own_id_to_idx.contains_key(id.as_str()));
        self.reserve_inf.retain(|id| own_id_to_idx.contains_key(id.as_str()));
        self.core_guns.retain(|id, _| own_id_to_idx.contains_key(id.as_str()));
        self.mobile_guns.retain(|id| own_id_to_idx.contains_key(id.as_str()));
        for wg in self.wings.iter_mut() {
            wg.members.retain(|id| own_id_to_idx.contains_key(id.as_str()));
        }
        for sp in self.screen_posts.iter_mut() {
            if sp.2.as_ref().is_some_and(|id| !own_id_to_idx.contains_key(id.as_str())) {
                sp.2 = None;
            }
        }

        // 确保所有存活步兵与火炮都在编制内（零遗漏、零发呆）
        {
            let mut new_res_inf = Vec::new();
            let mut new_mob_guns = Vec::new();
            {
                let mut tracked: HashSet<&str> = HashSet::new();
                for id in &self.garrison {
                    tracked.insert(id.as_str());
                }
                for (id, _) in &self.scouts {
                    tracked.insert(id.as_str());
                }
                for id in &self.reserve_inf {
                    tracked.insert(id.as_str());
                }
                for wg in &self.wings {
                    for id in &wg.members {
                        tracked.insert(id.as_str());
                    }
                }
                for sp in &self.screen_posts {
                    if let Some(id) = &sp.2 {
                        tracked.insert(id.as_str());
                    }
                }
                for id in self.core_guns.keys() {
                    tracked.insert(id.as_str());
                }
                for id in &self.mobile_guns {
                    tracked.insert(id.as_str());
                }
                for u in w.units.iter().filter(|u| u.faction == me && u.strength > 0.0) {
                    if !tracked.contains(u.id.as_str()) {
                        if u.kind == UnitKind::Infantry {
                            new_res_inf.push(u.id.clone());
                        } else {
                            new_mob_guns.push(u.id.clone());
                        }
                    }
                }
            }
            self.reserve_inf.extend(new_res_inf);
            self.mobile_guns.extend(new_mob_guns);
        }

        // 维护大本营核心驻军满编（至少 2 连驻大本营，敌近时补至 3 连）
        {
            let all_inf_cnt = w
                .units
                .iter()
                .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry)
                .count();
            let foe_near_home = self.intel.values().any(|r| hex_distance(r.pos, my_hq) <= 20);
            let want_gar = if all_inf_cnt >= 20 {
                if foe_near_home { 3 } else { 2 }
            } else {
                1.min(all_inf_cnt)
            };
            while self.garrison.len() < want_gar {
                if !self.reserve_inf.is_empty() {
                    let best_k = (0..self.reserve_inf.len())
                        .min_by_key(|&k| {
                            let ui = own_id_to_idx[self.reserve_inf[k].as_str()];
                            (hex_distance(w.units[ui].pos, my_hq), k)
                        })
                        .unwrap();
                    self.garrison.push(self.reserve_inf.remove(best_k));
                } else if let Some(sp_k) = (0..self.screen_posts.len())
                    .filter(|&k| self.screen_posts[k].2.is_some())
                    .min_by_key(|&k| {
                        let id = self.screen_posts[k].2.as_ref().unwrap();
                        hex_distance(w.units[own_id_to_idx[id.as_str()]].pos, my_hq)
                    })
                {
                    self.garrison.push(self.screen_posts[sp_k].2.take().unwrap());
                } else {
                    break;
                }
            }
        }

        // 构建控制区（ZOC）、直射减速带与敌炮火力覆盖场，初始化战术寻路器
        let known_foe_guns: Vec<Axial> = self
            .intel
            .values()
            .filter(|r| r.kind == UnitKind::Artillery && w.tick - r.tick <= INTEL_TTL_TAC)
            .map(|r| r.pos)
            .collect();
        let own_total = own_id_to_idx.len();
        let path_limit = if w.per_side_count() > 250 {
            (LARGE_BATTLE_PATH_BUDGET / own_total.max(1)).min(MAX_PATH_EXPANSIONS)
        } else {
            MAX_PATH_EXPANSIONS
        };
        self.nav.begin_turn(w, me, &g, &own_cnt, &foe_cnt, &known_foe_guns, path_limit);

        let mut orders: Vec<Order> = Vec::new();
        let mut decided = vec![false; w.units.len()];

        // ---- 2. 后方与两翼走廊敌情态势研判
        let mut home_threats: Vec<(Axial, f64, i32)> = Vec::new(); // (位置, 兵力, 距 my_hq)
        for rec in self.intel.values() {
            let (ec, er) = axial_to_offset(rec.pos);
            let d_hq = hex_distance(rec.pos, my_hq);
            let behind_line = fwd * (self.line_col - ec) >= 2;
            let corridor_push = fwd * (ec - hq_col) <= 34 && (er <= 10 || er >= w.rows - 11);
            if d_hq <= HQ_ALERT_RADIUS || behind_line || corridor_push {
                home_threats.push((rec.pos, rec.strength, d_hq));
            }
        }
        home_threats.sort_by_key(|&(p, _, d)| (d, sym_key(p, me)));

        let front_contact = w.units.iter().any(|e| {
            e.faction != me
                && e.strength > 0.0
                && fwd * (axial_to_offset(e.pos).0 - self.line_col) >= -2
                && fwd * (axial_to_offset(e.pos).0 - self.line_col) <= 12
        });
        if front_contact {
            self.last_front_clash_tick = w.tick;
        }
        let pressing_front_foes = w
            .units
            .iter()
            .filter(|e| {
                let (ec, er) = axial_to_offset(e.pos);
                e.faction != me
                    && e.strength > 0.0
                    && er > 9
                    && er < w.rows - 10
                    && fwd * (ec - self.line_col) >= -2
                    && fwd * (ec - self.line_col) <= 20
            })
            .count();

        // 估算敌我全局兵力优势比（结合确认歼灭与已知战损）
        let own_inf_alive = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry)
            .count();
        let own_art_alive = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Artillery)
            .count();
        let est_foe_total_units = (w.per_side_count().max(1) as usize)
            .saturating_sub(self.confirmed_dead.len())
            .max(w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).count())
            .max(1);
        let force_ratio = (own_inf_alive + own_art_alive) as f64 / (est_foe_total_units as f64);

        // 全局攻势切换判定（严禁敌军大兵团正压向我方战壕控制区时盲目冲出战壕送死；敌被挫败或龟缩时果断重锤卷击！）：
        let urgent_home_crisis = self.est_foe_hq_hold > 0
            || home_threats
                .iter()
                .filter(|&&(_, _, d)| d <= HQ_CRISIS_RADIUS + 2)
                .map(|&(_, s, _)| s)
                .sum::<f64>()
                >= 220.0;

        if !self.offensive_mode && !urgent_home_crisis {
            let quiet_ticks = w.tick - self.last_front_clash_tick;
            let enemy_pushing = pressing_front_foes >= 8 && quiet_ticks < 45;
            let advantage_push = w.tick >= 160
                && home_threats.is_empty()
                && ((force_ratio >= 1.15 && !enemy_pushing) || force_ratio >= 1.42);
            let stalemate_push = w.tick >= 220 && quiet_ticks >= 85 && home_threats.is_empty() && force_ratio >= 0.95;
            let late_push = w.tick >= 520 && quiet_ticks >= 60 && home_threats.is_empty();
            if advantage_push || stalemate_push || late_push {
                self.offensive_mode = true;
                self.offensive_since = Some(w.tick);
            }
        }

        // 二波极边穿插奇兵：若首波两翼已转内切或消耗，且我方已占优（>=1.18x）、后方安全，而敌大本营守备单薄（如 cqline 仅 2 连驻城且无近距护城炮），
        // 立即从侧翼组建 12 连快速穿插支队沿无敌极边直捣敌大本营，配合正面重锤形成前后绝杀！
        if !self.relaunch_done
            && w.tick >= 270
            && own_inf_alive >= 42
            && home_threats.is_empty()
            && force_ratio >= 1.18
        {
            let active_wing_n: usize = self
                .wings
                .iter()
                .filter(|wg| wg.state != WingState::PivotFlank)
                .map(|wg| wg.members.len())
                .sum();
            let known_hq_defs = self
                .intel
                .values()
                .filter(|r| w.tick - r.tick <= 240 && hex_distance(r.pos, foe_hq) <= 8)
                .count();
            let known_hq_guns = self
                .intel
                .values()
                .filter(|r| r.kind == UnitKind::Artillery && w.tick - r.tick <= 240 && hex_distance(r.pos, foe_hq) <= 11)
                .count();
            if active_wing_n < 5 && known_hq_defs <= 4 && known_hq_guns <= 2 {
                // 选择敌军情报最少的一条极边走廊（北边 row 1 或 南边 rows-2）
                let north_foes = self
                    .intel
                    .values()
                    .filter(|r| axial_to_offset(r.pos).1 <= 10)
                    .count();
                let south_foes = self
                    .intel
                    .values()
                    .filter(|r| axial_to_offset(r.pos).1 >= w.rows - 11)
                    .count();
                let go_north = if north_foes != south_foes {
                    north_foes < south_foes
                } else {
                    me == Faction::Blue
                };
                let lane_r = if go_north { 1.min(w.rows - 1) } else { (w.rows - 2).max(0) };
                let inward = if go_north { 1 } else { -1 };

                let vis_foes_now: Vec<Axial> = w
                    .units
                    .iter()
                    .filter(|e| e.faction != me && e.strength > 0.0)
                    .map(|e| e.pos)
                    .collect();
                let mut pool: Vec<usize> = (0..w.units.len())
                    .filter(|&i| {
                        let u = &w.units[i];
                        u.faction == me
                            && u.strength >= 55.0
                            && u.kind == UnitKind::Infantry
                            && !self.garrison.contains(&u.id)
                            && !self.scouts.iter().any(|(sid, _)| sid == &u.id)
                            && vis_foes_now.iter().all(|&ep| hex_distance(ep, u.pos) > 3)
                    })
                    .collect();
                pool.sort_by_key(|&i| {
                    let (_, r) = axial_to_offset(w.units[i].pos);
                    ((r - lane_r).abs(), i)
                });
                let take_n = 12.min(pool.len() / 3);
                if take_n >= 6 {
                    self.relaunch_done = true;
                    let picked_ids: Vec<String> = pool.into_iter().take(take_n).map(|i| w.units[i].id.clone()).collect();
                    let picked_set: HashSet<&str> = picked_ids.iter().map(|s| s.as_str()).collect();
                    self.reserve_inf.retain(|id| !picked_set.contains(id.as_str()));
                    for wg in self.wings.iter_mut() {
                        wg.members.retain(|id| !picked_set.contains(id.as_str()));
                    }
                    for sp in self.screen_posts.iter_mut() {
                        if sp.2.as_ref().is_some_and(|id| picked_set.contains(id.as_str())) {
                            sp.2 = None;
                        }
                    }
                    let wps = self.build_wing_waypoints(w, me, lane_r, inward);
                    self.wings.push(WingGroup {
                        members: picked_ids,
                        north: go_north,
                        lane_row: lane_r,
                        inward,
                        state: WingState::Advance,
                        waypoints: wps,
                        wp_idx: 0,
                        wp_since: w.tick,
                        probe_since: None,
                    });
                }
            }
        }

        // ---- 3. 大本营核心守军 + DEFCON-1 紧急反夺城机制（绝不允许敌军守满 96 回合！）
        let foe_on_my_hq = g.cell(my_hq).is_some_and(|c| foe_cnt[c] > 0);
        {
            let mut hq_ring: Vec<Axial> = neighbors_for(my_hq, me)
                .into_iter()
                .filter(|&b| g.inside(b) && g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                .collect();
            if let Some(&(th_pos, _, _)) = home_threats.first() {
                hq_ring.sort_by_key(|&b| (hex_distance(b, th_pos), sym_key(b, me)));
            }
            for (idx_g, id) in self.garrison.clone().into_iter().enumerate() {
                let Some(&ui) = own_id_to_idx.get(id.as_str()) else { continue };
                decided[ui] = true;
                let u = &w.units[ui];
                // 前 2 个连死守 my_hq 本体（叠 2 连 = 200HP 缓冲 + 展开防炮），第 3+ 个连站正前 1 环展开控制区阻挡敌围攻
                let post = if idx_g < 2 || hq_ring.is_empty() || foe_on_my_hq {
                    my_hq
                } else {
                    hq_ring[(idx_g - 2) % hq_ring.len()]
                };

                if foe_on_my_hq {
                    if hex_distance(u.pos, my_hq) == 1 {
                        self.issue_step(&mut orders, u, my_hq);
                    } else {
                        self.go(w, me, &g, &foe_cnt, ui, my_hq, Some(1), NavMode::Combat, &mut orders);
                    }
                } else if u.pos == post {
                    // 若在 1 环桩位上且紧邻残血或孤立偷袭者且有友军夹击，可就地反击；在 my_hq 本体上则死守深壕不动！
                    let mut counter_tgt = None;
                    if post != my_hq {
                        for nb in neighbors_for(post, me) {
                            if let Some(nc) = g.cell(nb).filter(|&c| foe_cnt[c] > 0) {
                                let lead_hp = foe_units[&nc]
                                    .iter()
                                    .map(|&k| w.units[k].strength)
                                    .fold(0.0, f64::max);
                                if lead_hp <= 32.0 || foe_cnt[nc] >= 3 {
                                    counter_tgt = Some(nb);
                                    break;
                                }
                            }
                        }
                    }
                    if let Some(t) = counter_tgt {
                        self.issue_step(&mut orders, u, t);
                    } else {
                        hold(&mut orders, u);
                        self.last_dest.remove(&u.id);
                    }
                } else {
                    self.go(w, me, &g, &foe_cnt, ui, post, None, NavMode::Combat, &mut orders);
                }
            }
        }

        // 若 my_hq 已被敌军踩占或 12 格内爆发夺城危机：不分模式（哪怕在总攻中！）立即抽调最近步兵回援反夺城！
        let mut crisis_defenders: Vec<usize> = Vec::new();
        if foe_on_my_hq || urgent_home_crisis {
            let crisis_foe_hp: f64 = w
                .units
                .iter()
                .filter(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, my_hq) <= 13)
                .map(|e| e.strength)
                .sum();
            let want_rescue = (((crisis_foe_hp / 55.0).ceil() as usize) + 4).clamp(5, 28);
            let mut cands: Vec<usize> = (0..w.units.len())
                .filter(|&i| {
                    w.units[i].faction == me
                        && w.units[i].strength > 0.0
                        && w.units[i].kind == UnitKind::Infantry
                        && !decided[i]
                        // 正在敌方大本营上读秒夺胜的核心占领军不撤（除非已快输掉且比我方慢）
                        && !(w.units[i].pos == foe_hq && self.est_my_hq_hold > self.est_foe_hq_hold + 10)
                })
                .collect();
            cands.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), i));
            for ui in cands.into_iter().take(want_rescue) {
                decided[ui] = true;
                crisis_defenders.push(ui);
            }
            self.execute_home_defense_and_ambush(
                w,
                me,
                &g,
                &own_cnt,
                &foe_cnt,
                &foe_units,
                &crisis_defenders,
                &home_threats,
                foe_on_my_hq,
                &mut orders,
            );
        }

        // ---- 4. 两翼侦察突击群：走廊反偷袭 + 单哨探城 + 前瞻验算夺城/96回合控制区护城 vs 内切包抄主力
        self.run_wings(
            w,
            me,
            &g,
            &own_cnt,
            &foe_cnt,
            &foe_units,
            &own_id_to_idx,
            &known_foe_guns,
            in_sight,
            &turn_start,
            &mut decided,
            &mut orders,
        );

        // ---- 5. 前出机动侦察哨（6 路弹性视野网：保持 7~8 格距离点亮全场，敌退我进、敌进我退、敌空摸后排）
        self.run_scouts(
            w,
            me,
            &g,
            &foe_cnt,
            &own_id_to_idx,
            &known_foe_guns,
            in_sight,
            &mut decided,
            &mut orders,
        );

        // ---- 6. 动态释放静默防区 & 后方/走廊机动伏击调度（彻底消灭“看戏”现象！）
        // 检查哪些控制区桩位处于完全无威胁的静默侧（16 格内无敌情，且非极边最低限度视野警戒哨）
        // 在总攻模式或另一翼激烈交火时，释放冗余防线连并入机动部队投入战斗！
        let active_battle_centers: Vec<Axial> = w
            .units
            .iter()
            .filter(|e| e.faction != me && e.strength > 0.0)
            .map(|e| e.pos)
            .collect();

        // 保留至少 4 个走廊远端警戒哨位（南北各 2 个），防止敌军二波偷家无人看见
        let mut mandatory_sentry_posts: HashSet<usize> = HashSet::new();
        {
            let mut flank_indices: Vec<usize> = (0..self.screen_posts.len())
                .filter(|&k| self.screen_posts[k].1)
                .collect();
            flank_indices.sort_by_key(|&k| axial_to_offset(self.screen_posts[k].0).1);
            if let Some(&first) = flank_indices.first() {
                mandatory_sentry_posts.insert(first);
            }
            if flank_indices.len() >= 3 {
                mandatory_sentry_posts.insert(flank_indices[1]);
                mandatory_sentry_posts.insert(flank_indices[flank_indices.len() - 2]);
            }
            if let Some(&last) = flank_indices.last() {
                mandatory_sentry_posts.insert(last);
            }
        }

        // 若未进入全军攻势，处理两翼走廊及后方拦截伏击（调动机动预备队 + 静默防区支援）
        if !home_threats.is_empty() && crisis_defenders.is_empty() {
            let threat_hp: f64 = home_threats.iter().map(|&(_, s, _)| s).sum();
            let want_ambush = (((threat_hp / 65.0).ceil() as usize) + 3).clamp(3, 24);
            let mut ambushers: Vec<usize> = self
                .reserve_inf
                .iter()
                .filter_map(|id| own_id_to_idx.get(id.as_str()).copied())
                .filter(|&i| !decided[i])
                .collect();
            let th_anchor = home_threats[0].0;
            ambushers.sort_by_key(|&i| (hex_distance(w.units[i].pos, th_anchor), i));
            ambushers.truncate(want_ambush);

            // 若预备队人数不够吃掉这股绕后军团，从远离敌军（>15 格）的静默防线桩位临时借兵合围！
            if ambushers.len() < want_ambush {
                let need = want_ambush - ambushers.len();
                let mut borrow: Vec<(i32, usize)> = Vec::new();
                for (k, (sp_pos, _, opt_id)) in self.screen_posts.iter().enumerate() {
                    if mandatory_sentry_posts.contains(&k) {
                        continue;
                    }
                    let Some(id) = opt_id else { continue };
                    let Some(&ui) = own_id_to_idx.get(id.as_str()) else { continue };
                    if decided[ui] {
                        continue;
                    }
                    let near_front_foe = active_battle_centers
                        .iter()
                        .any(|&ep| hex_distance(ep, *sp_pos) <= 14 && fwd * (axial_to_offset(ep).0 - self.line_col) >= -1);
                    if !near_front_foe {
                        borrow.push((hex_distance(w.units[ui].pos, th_anchor), ui));
                    }
                }
                borrow.sort_by_key(|&(d, ui)| (d, ui));
                for (_, ui) in borrow.into_iter().take(need) {
                    ambushers.push(ui);
                }
            }
            for &ui in &ambushers {
                decided[ui] = true;
            }
            self.execute_home_defense_and_ambush(
                w,
                me,
                &g,
                &own_cnt,
                &foe_cnt,
                &foe_units,
                &ambushers,
                &home_threats,
                false,
                &mut orders,
            );
        }

        // ---- 7. 全军攻势模式 vs 弹性控制区防御反击模式
        if self.offensive_mode {
            // 即使在全军攻势下，依然保留南北走廊 4 个关键雷达警戒哨 + 2 个内线机动看家卫兵，彻底封死敌二波偷家！
            for &k in &mandatory_sentry_posts {
                let (sp_pos, _, ref opt_id) = self.screen_posts[k];
                if let Some(id) = opt_id {
                    if let Some(&ui) = own_id_to_idx.get(id.as_str()) {
                        if !decided[ui] {
                            decided[ui] = true;
                            let u = &w.units[ui];
                            if u.pos == sp_pos {
                                hold(&mut orders, u);
                                self.last_dest.remove(&u.id);
                            } else {
                                self.go(w, me, &g, &foe_cnt, ui, sp_pos, None, NavMode::Combat, &mut orders);
                            }
                        }
                    }
                }
            }
            if home_threats.is_empty() {
                let guard_col = (hq_col + fwd * 4).clamp(2, w.cols - 3);
                let mut rear_cands: Vec<usize> = (0..w.units.len())
                    .filter(|&i| {
                        w.units[i].faction == me
                            && w.units[i].strength > 0.0
                            && w.units[i].kind == UnitKind::Infantry
                            && !decided[i]
                    })
                    .collect();
                rear_cands.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), i));
                let keep_n = if rear_cands.len() >= 24 { 2 } else { 0 };
                for (gk, &ui) in rear_cands.iter().take(keep_n).enumerate() {
                    decided[ui] = true;
                    let gr = (hq_row + if gk == 0 { -3 } else { 3 }).clamp(2, w.rows - 3);
                    let post = offset_to_axial(guard_col, gr);
                    if w.units[ui].pos == post {
                        hold(&mut orders, &w.units[ui]);
                        self.last_dest.remove(&w.units[ui].id);
                    } else {
                        self.go(w, me, &g, &foe_cnt, ui, post, None, NavMode::Combat, &mut orders);
                    }
                }
            }

            self.run_offensive_hammer(
                w,
                me,
                &g,
                &own_cnt,
                &foe_cnt,
                &foe_units,
                &home_threats,
                &known_foe_guns,
                force_ratio,
                in_sight,
                &turn_start,
                &mut decided,
                &mut orders,
            );
            return orders;
        }

        // ---- 8. 一阶段：展开控制区防线（ZOC Screen）动态维护 + 接战段加密与侧翼反包抄（零看戏！）
        // 8.1 用匈牙利匹配为缺失驻兵且需要驻防的控制区桩位补位；若某段完全无敌情且另一段正激烈交火，则释放非哨位防线兵去增援主战区！
        let intense_clash_pos: Option<Axial> = {
            let front_foes: Vec<Axial> = w
                .units
                .iter()
                .filter(|e| {
                    e.faction != me
                        && e.strength > 0.0
                        && hex_distance(e.pos, offset_to_axial(self.line_col, axial_to_offset(e.pos).1)) <= 8
                })
                .map(|e| e.pos)
                .collect();
            if front_foes.len() >= 10 {
                let sum_q: i32 = front_foes.iter().map(|a| a.q).sum();
                let sum_r: i32 = front_foes.iter().map(|a| a.r).sum();
                let cnt = front_foes.len() as i32;
                Some(Axial { q: sum_q / cnt, r: sum_r / cnt })
            } else {
                None
            }
        };

        let mut active_screen_slots: Vec<usize> = Vec::new();
        let mut released_to_combat: Vec<usize> = Vec::new();
        for k in 0..self.screen_posts.len() {
            let sp_pos = self.screen_posts[k].0;
            let is_flank_sentry = mandatory_sentry_posts.contains(&k) || self.screen_posts[k].1;
            let foe_within_18 = self.intel.values().any(|r| hex_distance(r.pos, sp_pos) <= 18);

            // 避免看戏：若主战场正在远端（>22 格）激战，且本桩位既非走廊视野警戒哨、18 格内也毫无敌踪，则隔一个抽一个支援主战场！
            if let Some(clash_c) = intense_clash_pos {
                if !is_flank_sentry && !foe_within_18 && hex_distance(sp_pos, clash_c) > 22 && k % 2 == 1 {
                    if let Some(id) = &self.screen_posts[k].2 {
                        if let Some(&ui) = own_id_to_idx.get(id.as_str()) {
                            if !decided[ui] {
                                released_to_combat.push(ui);
                            }
                        }
                    }
                    continue;
                }
            }
            active_screen_slots.push(k);
        }

        // 补齐空缺的活跃控制区桩位（优先在桩位 8 格内有敌情，或预备队充裕 >= 6 时补位）
        let mut unfilled_slots: Vec<usize> = active_screen_slots
            .iter()
            .copied()
            .filter(|&k| {
                let empty = self.screen_posts[k].2.is_none();
                if !empty {
                    return false;
                }
                let sp_pos = self.screen_posts[k].0;
                let urgent = self.intel.values().any(|r| hex_distance(r.pos, sp_pos) <= 10)
                    || mandatory_sentry_posts.contains(&k);
                urgent || self.reserve_inf.len() > 6
            })
            .collect();
        if !unfilled_slots.is_empty() {
            let avail_res: Vec<usize> = (0..self.reserve_inf.len())
                .filter(|&rj| {
                    own_id_to_idx
                        .get(self.reserve_inf[rj].as_str())
                        .is_some_and(|&ui| !decided[ui])
                })
                .collect();
            unfilled_slots.truncate(avail_res.len());
            if !avail_res.is_empty() && !unfilled_slots.is_empty() {
                let m = min_cost_assign(avail_res.len(), unfilled_slots.len(), |ri, si| {
                    let ui = own_id_to_idx[self.reserve_inf[avail_res[ri]].as_str()];
                    let sp_pos = self.screen_posts[unfilled_slots[si]].0;
                    (hex_distance(w.units[ui].pos, sp_pos) as i64) * 10
                });
                let mut remove_res: Vec<usize> = Vec::new();
                for (ri, opt_si) in m.into_iter().enumerate() {
                    if let Some(si) = opt_si {
                        let rj = avail_res[ri];
                        let sk = unfilled_slots[si];
                        self.screen_posts[sk].2 = Some(self.reserve_inf[rj].clone());
                        remove_res.push(rj);
                    }
                }
                remove_res.sort_unstable_by(|a, b| b.cmp(a));
                for rj in remove_res {
                    self.reserve_inf.remove(rj);
                }
            }
        }

        // 执行活跃控制区桩位驻防（已展开的连稳守控制区与战壕；若桩位相邻出现残血或被多路夹击敌格则协同反击）
        let mut screen_combat_candidates: Vec<usize> = Vec::new();
        for &k in &active_screen_slots {
            let sp_pos = self.screen_posts[k].0;
            let Some(&ui) = self.screen_posts[k]
                .2
                .as_ref()
                .and_then(|id| own_id_to_idx.get(id.as_str()))
            else {
                continue;
            };
            if decided[ui] {
                continue;
            }
            let u = &w.units[ui];
            let adj_foe = u
                .pos
                .neighbors()
                .iter()
                .any(|&nb| g.cell(nb).is_some_and(|c| foe_cnt[c] > 0));
            if u.pos == sp_pos && adj_foe {
                // 交给前瞻推演与局部近战协同器评估：是原地保持展开控制区射击，还是与预备队联手反击斩杀！
                screen_combat_candidates.push(ui);
                continue;
            }
            decided[ui] = true;
            if u.pos == sp_pos {
                hold(&mut orders, u);
                self.last_dest.remove(&u.id);
            } else if g.cell(sp_pos).is_some_and(|c| foe_cnt[c] == 0) {
                self.go(w, me, &g, &foe_cnt, ui, sp_pos, None, NavMode::Combat, &mut orders);
            } else if hex_distance(u.pos, sp_pos) == 1 {
                self.issue_step(&mut orders, u, sp_pos);
            } else {
                self.go(w, me, &g, &foe_cnt, ui, sp_pos, Some(1), NavMode::Combat, &mut orders);
            }
        }

        // 8.2 机动步兵预备队 + 释放的支援步兵 + 贴敌控制区桩位：运行前瞻推演驱动的反击、加密补缝与侧翼包抄！
        let mut mobile_pool: Vec<usize> = self
            .reserve_inf
            .iter()
            .filter_map(|id| own_id_to_idx.get(id.as_str()).copied())
            .filter(|&i| !decided[i])
            .collect();
        for ui in released_to_combat {
            if !decided[ui] && !mobile_pool.contains(&ui) {
                mobile_pool.push(ui);
            }
        }

        self.run_active_defense_and_reserves(
            w,
            me,
            &g,
            &own_cnt,
            &foe_cnt,
            &foe_units,
            &screen_combat_candidates,
            &mobile_pool,
            &known_foe_guns,
            &turn_start,
            &mut decided,
            &mut orders,
        );

        // ---- 9. 一阶段双层火炮协同（核心骨干炮群 + 机动预备火炮跨区增援与精确集火）
        let empty_focus: HashMap<Axial, f64> = HashMap::new();
        self.run_artillery_system(
            w,
            me,
            &g,
            &own_cnt,
            &foe_cnt,
            &foe_units,
            &own_id_to_idx,
            &home_threats,
            &known_foe_guns,
            &empty_focus,
            None,
            &mut decided,
            &mut orders,
        );

        orders
    }

    /// 后方刺猬保卫与两翼走廊控制区伏击圈（匈牙利最优分配阻截位 + 多路合围清剿）
    #[allow(clippy::too_many_arguments)]
    fn execute_home_defense_and_ambush(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        defenders: &[usize],
        home_threats: &[(Axial, f64, i32)],
        foe_on_my_hq: bool,
        orders: &mut Vec<Order>,
    ) {
        if defenders.is_empty() {
            return;
        }
        let my_hq = headquarters(w.cols, w.rows, me);
        let fwd = if me == Faction::Blue { 1 } else { -1 };

        // 若敌军已踩上 my_hq：全员分占 my_hq 6 个邻格发动 6 路满夹击强行清场！
        if foe_on_my_hq {
            let ring: Vec<Axial> = neighbors_for(my_hq, me)
                .into_iter()
                .filter(|&b| g.inside(b))
                .collect();
            let mut slot_list: Vec<Axial> = Vec::new();
            for layer in 0..4 {
                for &b in &ring {
                    if g.cell(b).is_some_and(|c| foe_cnt[c] == 0) || layer >= 2 {
                        slot_list.push(b);
                    }
                }
            }
            let m = min_cost_assign(defenders.len(), slot_list.len(), |di, si| {
                let u = &w.units[defenders[di]];
                let s = slot_list[si];
                (hex_distance(u.pos, s) as i64) * 10 + ((si / ring.len().max(1)) as i64) * 35
            });
            for (di, opt_si) in m.into_iter().enumerate() {
                let ui = defenders[di];
                let u = &w.units[ui];
                if hex_distance(u.pos, my_hq) == 1 {
                    self.issue_step(orders, u, my_hq);
                } else if let Some(si) = opt_si {
                    let s = slot_list[si];
                    if g.cell(s).is_some_and(|c| foe_cnt[c] == 0) {
                        self.go(w, me, g, foe_cnt, ui, s, None, NavMode::Combat, orders);
                    } else {
                        self.go(w, me, g, foe_cnt, ui, my_hq, Some(1), NavMode::Combat, orders);
                    }
                } else {
                    self.go(w, me, g, foe_cnt, ui, my_hq, Some(1), NavMode::Combat, orders);
                }
            }
            return;
        }

        // 找出当前可见的后方/走廊入侵敌格
        let vis_intruders: Vec<Axial> = foe_units
            .values()
            .map(|v| w.units[v[0]].pos)
            .filter(|&p| {
                let (ec, er) = axial_to_offset(p);
                hex_distance(p, my_hq) <= HQ_ALERT_RADIUS + 2
                    || fwd * (self.line_col - ec) >= 2
                    || (fwd * (ec - axial_to_offset(my_hq).0) <= 26 && (er <= 11 || er >= w.rows - 12))
            })
            .collect();

        let primary_threat = vis_intruders
            .iter()
            .copied()
            .min_by_key(|&p| (hex_distance(p, my_hq), sym_key(p, me)))
            .or_else(|| home_threats.first().map(|x| x.0))
            .unwrap_or(my_hq);

        // 计算局部兵力比：若我方在场守军已占优（或敌军在走廊行军无工事），主动构建多路包围网吃掉入侵者；
        // 若敌军重兵逼近大本营且我方援军尚在途中，先在大本营朝敌一侧 1~2 环展开控制区盾墙迟滞敌军！
        let local_foe_hp: f64 = vis_intruders
            .iter()
            .filter(|&&p| hex_distance(p, primary_threat) <= 6)
            .map(|&p| {
                foe_units[&g.cell(p).unwrap()]
                    .iter()
                    .map(|&k| w.units[k].strength)
                    .sum::<f64>()
            })
            .sum();
        let local_def_hp: f64 = defenders
            .iter()
            .filter(|&&ui| hex_distance(w.units[ui].pos, primary_threat) <= 8)
            .map(|&ui| w.units[ui].strength)
            .sum();

        let should_envelop = !vis_intruders.is_empty()
            && (local_def_hp >= local_foe_hp * 0.95 || hex_distance(primary_threat, my_hq) >= 11);

        if should_envelop {
            // 构建针对入侵敌格的多方向围攻槽位（优先挡在敌军与 my_hq 之间的阻截格！）
            let mut attack_slots: Vec<(Axial, Axial, i64)> = Vec::new(); // (slot, target_foe, bonus)
            let mut seen_s: HashSet<Axial> = HashSet::new();
            let mut sorted_intruders = vis_intruders.clone();
            sorted_intruders.sort_by_key(|&p| (hex_distance(p, my_hq), sym_key(p, me)));
            for &ep in sorted_intruders.iter().take(6) {
                let ec = g.cell(ep).unwrap();
                let foe_hp: f64 = foe_units[&ec].iter().map(|&k| w.units[k].strength).sum();
                for nb in neighbors_for(ep, me) {
                    if !g.inside(nb) || g.cell(nb).is_some_and(|c| foe_cnt[c] > 0) {
                        continue;
                    }
                    // 阻截加成：处在敌格与 my_hq 之间的格子优先抢占，既断敌去路又打夹击！
                    let blocks_hq = i64::from(hex_distance(nb, my_hq) < hex_distance(ep, my_hq)) * 28;
                    let base_bonus = blocks_hq + (200 - (foe_hp as i64).min(200)) / 5
                        - (hex_distance(ep, my_hq) as i64) * 4;
                    if seen_s.insert(nb) {
                        attack_slots.push((nb, ep, base_bonus));
                    }
                }
            }
            // 允许第 2 层堆叠（每格至多 2 连 = 1.64x 输出）
            let base_len = attack_slots.len();
            for k in 0..base_len {
                let (s, ep, b) = attack_slots[k];
                attack_slots.push((s, ep, b - 38));
            }

            let m = min_cost_assign(defenders.len(), attack_slots.len(), |di, si| {
                let u = &w.units[defenders[di]];
                let (s, _, bonus) = attack_slots[si];
                (hex_distance(u.pos, s) as i64) * 10 - bonus - if u.pos == s { 18 } else { 0 }
            });

            // 统计每个目标敌格本回合已就位可立即发起近战的方向数
            let mut ready_dirs: HashMap<Axial, usize> = HashMap::new();
            for (di, opt_si) in m.iter().enumerate() {
                let ui = defenders[di];
                let u = &w.units[ui];
                if let Some(si) = *opt_si {
                    let (_, ep, _) = attack_slots[si];
                    if hex_distance(u.pos, ep) == 1 {
                        *ready_dirs.entry(ep).or_insert(0) += 1;
                    }
                }
            }

            for (di, opt_si) in m.into_iter().enumerate() {
                let ui = defenders[di];
                let u = &w.units[ui];
                if let Some(si) = opt_si {
                    let (s, ep, _) = attack_slots[si];
                    if u.pos == s && hex_distance(u.pos, ep) == 1 {
                        let ec = g.cell(ep).unwrap();
                        let lead_hp = foe_units[&ec]
                            .iter()
                            .map(|&k| w.units[k].strength)
                            .fold(0.0, f64::max);
                        let dirs = ready_dirs.get(&ep).copied().unwrap_or(1);
                        // 2 路以上到位、或敌单兵残血、或敌已贴近大本营 3 格内 -> 立即齐攻！否则原地展开用控制区锁死敌军等队友合围！
                        if dirs >= 2 || lead_hp <= 55.0 || hex_distance(ep, my_hq) <= 3 || own_cnt[g.cell(u.pos).unwrap()] >= 2 {
                            self.issue_step(orders, u, ep);
                        } else {
                            hold(orders, u);
                            self.last_dest.remove(&u.id);
                        }
                    } else {
                        self.go(w, me, g, foe_cnt, ui, s, None, NavMode::Combat, orders);
                    }
                } else {
                    self.go(w, me, g, foe_cnt, ui, primary_threat, Some(1), NavMode::Combat, orders);
                }
            }
        } else {
            // 构建大本营 1~2 环朝向来袭敌军方向的展开控制区盾墙
            let mut shield_posts: Vec<Axial> = Vec::new();
            let mut r1: Vec<Axial> = neighbors_for(my_hq, me)
                .into_iter()
                .filter(|&b| g.inside(b) && g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                .collect();
            r1.sort_by_key(|&b| (hex_distance(b, primary_threat), sym_key(b, me)));
            shield_posts.extend(r1.iter().copied());
            let mut r2: Vec<Axial> = Vec::new();
            for &p1 in &r1 {
                for b in neighbors_for(p1, me) {
                    if hex_distance(b, my_hq) == 2
                        && g.inside(b)
                        && g.cell(b).is_some_and(|c| foe_cnt[c] == 0)
                        && !r2.contains(&b)
                    {
                        r2.push(b);
                    }
                }
            }
            r2.sort_by_key(|&b| (hex_distance(b, primary_threat), sym_key(b, me)));
            shield_posts.extend(r2);

            let m = min_cost_assign(defenders.len(), shield_posts.len(), |di, si| {
                let u = &w.units[defenders[di]];
                let p = shield_posts[si];
                (hex_distance(u.pos, p) as i64) * 10
                    + ((si / 6) as i64) * 30
                    - if u.pos == p && u.deployed() { 25 } else { 0 }
            });
            for (di, opt_si) in m.into_iter().enumerate() {
                let ui = defenders[di];
                let u = &w.units[ui];
                if let Some(si) = opt_si {
                    let p = shield_posts[si];
                    if u.pos == p {
                        hold(orders, u);
                        self.last_dest.remove(&u.id);
                    } else {
                        self.go(w, me, g, foe_cnt, ui, p, None, NavMode::Combat, orders);
                    }
                } else {
                    self.go(w, me, g, foe_cnt, ui, my_hq, Some(2), NavMode::Combat, orders);
                }
            }
        }
    }

    /// 前出 6 路机动侦察哨：保持与最近敌军 7~8 格距离、避开敌炮射程，实时点亮中场与两翼敌情；航道无敌时顺势摸向敌后侦察大本营！
    #[allow(clippy::too_many_arguments)]
    fn run_scouts(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        foe_cnt: &[i32],
        own_id_to_idx: &HashMap<&str, usize>,
        known_foe_guns: &[Axial],
        in_sight: impl Fn(Axial) -> bool,
        decided: &mut [bool],
        orders: &mut Vec<Order>,
    ) {
        if self.scouts.is_empty() {
            return;
        }
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let (foe_hq_col, _) = axial_to_offset(foe_hq);
        let vis_foes: Vec<Axial> = w
            .units
            .iter()
            .filter(|e| e.faction != me && e.strength > 0.0)
            .map(|e| e.pos)
            .collect();

        for (id, lane_row) in self.scouts.clone() {
            let Some(&ui) = own_id_to_idx.get(id.as_str()) else { continue };
            if decided[ui] {
                continue;
            }
            decided[ui] = true;
            let u = &w.units[ui];

            // 若侦察哨已摸到敌空大本营旁 5 格内且确认空城，直接踩上去迫使敌全军回救！
            if hex_distance(u.pos, foe_hq) <= 6 && in_sight(foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0) {
                self.go(w, me, g, foe_cnt, ui, foe_hq, None, NavMode::Stealth, orders);
                continue;
            }

            let d_foe = vis_foes.iter().map(|&ep| hex_distance(u.pos, ep)).min().unwrap_or(99);
            let d_gun = known_foe_guns.iter().map(|&gp| hex_distance(u.pos, gp)).min().unwrap_or(99);

            // 敌军逼近至 5 格内或误入敌炮 10 格射程内：立即沿航道向安全格弹性后撤！
            if d_foe <= SCOUT_RETREAT_DIST || d_gun <= ARTILLERY.range {
                let best_back = neighbors_for(u.pos, me)
                    .into_iter()
                    .filter(|&nb| g.inside(nb) && g.cell(nb).is_some_and(|c| foe_cnt[c] == 0))
                    .max_by_key(|&nb| {
                        let nf = vis_foes.iter().map(|&ep| hex_distance(nb, ep)).min().unwrap_or(20);
                        let ng = known_foe_guns.iter().map(|&gp| hex_distance(nb, gp)).min().unwrap_or(20);
                        let (_, nr) = axial_to_offset(nb);
                        nf.min(10) * 14 + ng.min(12) * 12 - (nr - lane_row).abs() * 3
                    });
                if let Some(b) = best_back {
                    self.issue_step(orders, u, b);
                } else {
                    hold(orders, u);
                }
                continue;
            }

            // 处于理想观察距离（6..=8 格且在敌炮射程外）：原地展开成控制区哨兵，既不挨打又持续盯死敌军动向！
            if d_foe <= SCOUT_KEEP_DIST + 1 && d_gun > ARTILLERY.range {
                hold(orders, u);
                self.last_dest.remove(&u.id);
                continue;
            }

            // 前方无敌军：沿分配的侦察航道隐蔽前推，探明敌两翼与纵深部署
            let (uc, ur) = axial_to_offset(u.pos);
            let target_col = if fwd * (foe_hq_col - uc) <= 6 {
                foe_hq_col
            } else {
                (uc + fwd * 10).clamp(2, w.cols - 3)
            };
            let goal = if (uc - foe_hq_col).abs() <= 4 {
                offset_to_axial(foe_hq_col, lane_row)
            } else if (ur - lane_row).abs() > 2 {
                offset_to_axial((uc + fwd * 4).clamp(1, w.cols - 2), lane_row)
            } else {
                offset_to_axial(target_col, lane_row)
            };
            self.go(w, me, g, foe_cnt, ui, goal, None, NavMode::Stealth, orders);
        }
    }

    /// 两翼侦察突击群：
    /// 1) 走廊遭遇无炮掩护的敌偷袭小队时，就地分格包抄吃掉敌尖兵；遇敌主阵地火炮则贴极边隐蔽绕行；
    /// 2) 抵达敌大本营 12 格外进入 `Probe`：仅派 1 个尖兵前探至 9 格揭开敌大本营迷雾，并做量化可行性与前瞻推演；
    /// 3) 若可拔城：同步发动 6 路攻城，占领后以“城内 3~4 连 + 外圈展开控制区阻援盾墙”稳守 96 回合！
    /// 4) 若敌大本营驻有重兵（如 Claude 7 连环防 + 主力回援、Recon 重兵护家、Hermes 10 连铁桶、cqline 炮群）：
    ///    绝不送死！立即切换为 `PivotFlank`，内切抄袭敌军主力侧后与火炮阵地，与我方正面主力形成前后夹击！
    #[allow(clippy::too_many_arguments)]
    fn run_wings(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        own_id_to_idx: &HashMap<&str, usize>,
        known_foe_guns: &[Axial],
        in_sight: impl Fn(Axial) -> bool,
        turn_start: &Instant,
        decided: &mut [bool],
        orders: &mut Vec<Order>,
    ) {
        if self.wings.is_empty() {
            return;
        }
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let (foe_hq_col, foe_hq_row) = axial_to_offset(foe_hq);

        // 若某翼已切换为 PivotFlank 且我方已开启全军攻势，直接将该翼编入全军攻势统一调度，前后夹击零脱节！
        for wg in &self.wings {
            if wg.state == WingState::PivotFlank && self.offensive_mode {
                continue;
            }
            for id in &wg.members {
                if let Some(&ui) = own_id_to_idx.get(id.as_str()) {
                    decided[ui] = true;
                }
            }
        }

        // 统计敌大本营周边已知与可见防御力量
        let hq_visible = in_sight(foe_hq);
        let hq_empty = hq_visible && g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0);
        let mut foe_hq_def_hp = 0.0f64;
        let mut foe_hq_def_cnt = 0usize;
        let mut foe_hq_guns = 0usize;
        for rec in self.intel.values() {
            if w.tick - rec.tick > INTEL_TTL_TAC {
                continue;
            }
            let dh = hex_distance(rec.pos, foe_hq);
            if dh <= 8 {
                foe_hq_def_cnt += 1;
                if rec.kind == UnitKind::Infantry {
                    foe_hq_def_hp += rec.strength * (1.0 + 0.45 * (rec.entrench as f64 / 240.0));
                } else {
                    foe_hq_def_hp += rec.strength * 1.5;
                }
            }
            if rec.kind == UnitKind::Artillery && dh <= ARTILLERY.range + 1 {
                foe_hq_guns += 1;
            }
        }

        // 数学空城判定：若敌方全体步兵均已在前线现身（未现身步兵 <= 1）且已知情报敌大本营 8 格内无敌军 -> 100% 空城！
        let total_foe_inf = (w.per_side_count().max(0) - w.per_side_count().max(0) / 5) as usize;
        let unseen_inf = total_foe_inf.saturating_sub(self.ever_seen_inf.len());
        let confirmed_empty_hq = (hq_empty && foe_hq_def_cnt == 0)
            || (total_foe_inf >= 16 && unseen_inf <= 1 && foe_hq_def_cnt == 0);

        // 1. 更新各翼航点与状态机
        let total_wing_hp: f64 = self
            .wings
            .iter()
            .filter(|wg| wg.state != WingState::PivotFlank)
            .flat_map(|wg| wg.members.iter())
            .filter_map(|id| own_id_to_idx.get(id.as_str()))
            .map(|&ui| w.units[ui].strength)
            .sum();

        for wi in 0..self.wings.len() {
            if self.wings[wi].members.is_empty() {
                continue;
            }
            if self.wings[wi].state == WingState::PivotFlank && self.offensive_mode {
                continue;
            }

            if confirmed_empty_hq {
                let passed_half = self.wings[wi].members.iter().any(|id| {
                    let pos = w.units[own_id_to_idx[id.as_str()]].pos;
                    fwd * (axial_to_offset(pos).0 - w.cols / 2) >= 4 || hex_distance(pos, foe_hq) <= 18
                });
                if passed_half {
                    self.wings[wi].state = WingState::SiegeHq;
                }
            }

            if self.wings[wi].state == WingState::Advance {
                let wp = self.wings[wi].waypoints[self.wings[wi].wp_idx];
                let is_last = self.wings[wi].wp_idx + 1 == self.wings[wi].waypoints.len();
                let arrived = self.wings[wi]
                    .members
                    .iter()
                    .filter(|id| {
                        let pos = w.units[own_id_to_idx[id.as_str()]].pos;
                        hex_distance(pos, wp) <= if is_last { 3 } else { 4 }
                    })
                    .count();
                let need = ((self.wings[wi].members.len() as f64) * if is_last { 0.78 } else { 0.62 }).ceil() as usize;
                let max_wait = if is_last { 34 } else { 24 };
                if arrived >= need.max(1) || w.tick - self.wings[wi].wp_since >= max_wait {
                    if is_last {
                        self.wings[wi].state = WingState::Probe;
                        self.wings[wi].probe_since = Some(w.tick);
                    } else {
                        self.wings[wi].wp_idx += 1;
                        self.wings[wi].wp_since = w.tick;
                    }
                }
            }
        }

        // 2. Probe / SiegeHq 可行性实时验算（杜绝向重兵防守的大本营白送 18 个连！）
        let any_probing_or_sieging = self
            .wings
            .iter()
            .any(|wg| matches!(wg.state, WingState::Probe | WingState::SiegeHq));

        if any_probing_or_sieging {
            let ready_wing_hp: f64 = self
                .wings
                .iter()
                .flat_map(|wg| wg.members.iter())
                .filter_map(|id| own_id_to_idx.get(id.as_str()).copied())
                .filter(|&ui| hex_distance(w.units[ui].pos, foe_hq) <= 20)
                .map(|ui| w.units[ui].strength)
                .sum();

            // 攻占并守住 96 回合的硬门槛：
            // 我方到位攻城兵力必须明显压过敌大本营周边守军有效战力 + 火炮折算威胁！
            // 若敌大本营有 >= 5 个掘壕守军（如 Claude 7 连环阵、Hermes 10 连铁桶、Recon 14 连守备）或重炮群，
            // 单靠 18 连无炮步兵强冲必被全歼，必须果断转为 PivotFlank 配合正面主力夹击敌野战军！
            let effective_resistance = foe_hq_def_hp + (foe_hq_guns as f64) * 145.0;
            let doomed_siege = self.est_my_hq_hold == 0
                && !confirmed_empty_hq
                && (effective_resistance > ready_wing_hp.max(total_wing_hp * 0.85) * 0.72
                    || foe_hq_def_cnt >= 6
                    || (foe_hq_def_cnt >= 3 && foe_hq_guns >= 3));

            let all_wings_ready = self
                .wings
                .iter()
                .filter(|wg| wg.members.len() >= 3 && wg.state != WingState::PivotFlank)
                .all(|wg| wg.state != WingState::Advance);
            let probe_waited = self
                .wings
                .iter()
                .filter_map(|wg| wg.probe_since.map(|t| w.tick - t))
                .max()
                .unwrap_or(0);

            if doomed_siege {
                for wg in self.wings.iter_mut() {
                    if matches!(wg.state, WingState::Probe | WingState::SiegeHq) {
                        wg.state = WingState::PivotFlank;
                    }
                }
            } else if hq_visible && (all_wings_ready || probe_waited >= 36 || confirmed_empty_hq) {
                // 若有充足计算预算且敌大本营有少量守军（1..=5 连），用 8 回合引擎推演做最终拔城胜率核验！
                let mut rollout_ok = true;
                if foe_hq_def_cnt > 0
                    && turn_start.elapsed().as_millis() < TURN_SOFT_BUDGET_MS / 2
                    && w.per_side_count() <= 200
                {
                    rollout_ok = self.verify_hq_siege_rollout(w, me, g, foe_hq);
                }
                for wg in self.wings.iter_mut() {
                    if wg.state == WingState::Probe {
                        wg.state = if rollout_ok {
                            WingState::SiegeHq
                        } else {
                            WingState::PivotFlank
                        };
                    }
                }
            } else if probe_waited >= 52 && !hq_visible {
                // 探哨被挡在 10 格外说明敌外围有防线，直接转内切包抄
                for wg in self.wings.iter_mut() {
                    if wg.state == WingState::Probe {
                        wg.state = WingState::PivotFlank;
                    }
                }
            }
        }

        // 3. 分状态执行两翼指令
        let mut siege_pool: Vec<usize> = Vec::new();
        let mut pivot_pool: Vec<usize> = Vec::new();

        for wi in 0..self.wings.len() {
            let state = self.wings[wi].state;
            if state == WingState::PivotFlank && self.offensive_mode {
                continue;
            }
            let members = self.wings[wi].members.clone();
            let lane_row = self.wings[wi].lane_row;
            let inward = self.wings[wi].inward;
            let north = self.wings[wi].north;

            match state {
                WingState::Advance => {
                    let wp = self.wings[wi].waypoints[self.wings[wi].wp_idx];
                    // 走廊遭遇战检测：若走廊内（距边 <= 6 行）发现孤立无敌炮掩护的敌方偷家分队，且我方局部人数不吃亏，主动就地包抄吃掉！
                    let corridor_foes: Vec<Axial> = foe_units
                        .values()
                        .map(|v| w.units[v[0]].pos)
                        .filter(|&ep| {
                            let (_, er) = axial_to_offset(ep);
                            let in_lane = if north { er <= 7 } else { er >= w.rows - 8 };
                            let gun_covered = known_foe_guns.iter().any(|&gp| hex_distance(gp, ep) <= ARTILLERY.range);
                            in_lane
                                && !gun_covered
                                && hex_distance(ep, foe_hq) > 15
                                && members
                                    .iter()
                                    .any(|id| hex_distance(w.units[own_id_to_idx[id.as_str()]].pos, ep) <= 4)
                        })
                        .collect();

                    let corridor_foe_cnt: usize = corridor_foes
                        .iter()
                        .map(|&ep| foe_units[&g.cell(ep).unwrap()].len())
                        .sum();

                    if !corridor_foes.is_empty() && members.len() + 2 >= corridor_foe_cnt {
                        let unit_idxs: Vec<usize> = members.iter().map(|id| own_id_to_idx[id.as_str()]).collect();
                        self.envelop_local_targets(w, me, g, own_cnt, foe_cnt, foe_units, &unit_idxs, &corridor_foes, orders);
                        continue;
                    }

                    // 紧凑隐蔽推进（3 列并排纵队，避开敌炮与控制区）
                    let (wc, wr) = axial_to_offset(wp);
                    let edge_col = if fwd == 1 { w.cols - 1 } else { 0 };
                    let vertical = (wc - edge_col).abs() <= 2 && (wr - lane_row).abs() > 3;
                    for (k, id) in members.iter().enumerate() {
                        let ui = own_id_to_idx[id.as_str()];
                        let u = &w.units[ui];
                        let (lat, depth) = ((k as i32) % 3, (k as i32) / 3);
                        let (sc, sr) = if vertical {
                            (edge_col - fwd * lat, wr - inward * depth)
                        } else {
                            (wc - fwd * depth, lane_row + inward * lat)
                        };
                        let slot = offset_to_axial(sc.clamp(0, w.cols - 1), sr.clamp(0, w.rows - 1));
                        if u.pos == slot {
                            hold(orders, u);
                            self.last_dest.remove(&u.id);
                        } else {
                            self.go(w, me, g, foe_cnt, ui, slot, None, NavMode::Stealth, orders);
                        }
                    }
                }
                WingState::Probe => {
                    // 仅派离敌大本营最近的 1 个尖兵前探至距 foe_hq 9 格处开视野，其余主力停在 12 格迷雾外隐蔽待命！
                    let mut idxs: Vec<usize> = members.iter().map(|id| own_id_to_idx[id.as_str()]).collect();
                    idxs.sort_by_key(|&ui| (hex_distance(w.units[ui].pos, foe_hq), ui));
                    let edge_col = if fwd == 1 { w.cols - 2 } else { 1 };
                    for (rank, ui) in idxs.into_iter().enumerate() {
                        let u = &w.units[ui];
                        if rank == 0 && !hq_visible {
                            let peek_r = (foe_hq_row - inward * 9).clamp(1, w.rows - 2);
                            let peek = offset_to_axial(foe_hq_col.clamp(1, w.cols - 2), peek_r);
                            self.go(w, me, g, foe_cnt, ui, peek, None, NavMode::Stealth, orders);
                        } else {
                            let hold_r = (foe_hq_row - inward * (12 + (rank as i32) / 3)).clamp(1, w.rows - 2);
                            let hold_c = (edge_col - fwd * ((rank as i32) % 3)).clamp(0, w.cols - 1);
                            let perch = offset_to_axial(hold_c, hold_r);
                            if u.pos == perch {
                                hold(orders, u);
                                self.last_dest.remove(&u.id);
                            } else {
                                self.go(w, me, g, foe_cnt, ui, perch, None, NavMode::Stealth, orders);
                            }
                        }
                    }
                }
                WingState::SiegeHq => {
                    for id in &members {
                        siege_pool.push(own_id_to_idx[id.as_str()]);
                    }
                }
                WingState::PivotFlank => {
                    for id in &members {
                        pivot_pool.push(own_id_to_idx[id.as_str()]);
                    }
                }
            }
        }

        // 4. 执行敌大本营拔城 + 96 回合控制区外环阻援护城阵！
        if !siege_pool.is_empty() {
            siege_pool.sort_by_key(|&ui| (hex_distance(w.units[ui].pos, foe_hq), ui));
            let own_on_hq: Vec<usize> = siege_pool
                .iter()
                .copied()
                .filter(|&ui| w.units[ui].pos == foe_hq)
                .collect();

            if !own_on_hq.is_empty() || hq_empty {
                // 已占领（或空城抢占）：保持 3~4 个高血量连驻守 foe_hq 本体防炮溅射，其余全部在外围 2~3 格朝敌方向展开控制区阻援圈！
                let want_core = 4.min(siege_pool.len());
                let mut core_set: HashSet<usize> = HashSet::new();
                for &ui in &own_on_hq {
                    if core_set.len() < want_core {
                        core_set.insert(ui);
                    }
                }
                for &ui in &siege_pool {
                    if core_set.len() >= want_core {
                        break;
                    }
                    core_set.insert(ui);
                }

                // 构建朝向敌军回援方向（foe_hq_col - fwd * 2..3）的隔格展开控制区阻援桩位
                let mut zoc_ring: Vec<Axial> = Vec::new();
                let shield_col = (foe_hq_col - fwd * 2).clamp(1, w.cols - 2);
                for dr in [-4, -2, 0, 2, 4, -1, 1, -3, 3] {
                    let p = offset_to_axial(shield_col, (foe_hq_row + dr).clamp(1, w.rows - 2));
                    if p != foe_hq && g.cell(p).is_some_and(|c| foe_cnt[c] == 0) && !zoc_ring.contains(&p) {
                        zoc_ring.push(p);
                    }
                }
                for nb in neighbors_for(foe_hq, me) {
                    if g.inside(nb) && g.cell(nb).is_some_and(|c| foe_cnt[c] == 0) && !zoc_ring.contains(&nb) {
                        zoc_ring.push(nb);
                    }
                }

                let mut screen_units: Vec<usize> = Vec::new();
                for &ui in &siege_pool {
                    let u = &w.units[ui];
                    if core_set.contains(&ui) {
                        if u.pos == foe_hq {
                            hold(orders, u);
                            self.last_dest.remove(&u.id);
                        } else {
                            self.go(w, me, g, foe_cnt, ui, foe_hq, None, NavMode::Combat, orders);
                        }
                    } else {
                        screen_units.push(ui);
                    }
                }

                // 若 3 格内有回援敌军孤立逼近且我方外环占优则夹击驱离，否则严守展开控制区拖过 96 回合！
                let close_returning: Vec<Axial> = foe_units
                    .values()
                    .map(|v| w.units[v[0]].pos)
                    .filter(|&ep| hex_distance(ep, foe_hq) <= 2)
                    .collect();
                if !close_returning.is_empty() && screen_units.len() >= close_returning.len() * 2 {
                    self.envelop_local_targets(w, me, g, own_cnt, foe_cnt, foe_units, &screen_units, &close_returning, orders);
                } else {
                    let m = min_cost_assign(screen_units.len(), zoc_ring.len(), |si, pi| {
                        let u = &w.units[screen_units[si]];
                        let p = zoc_ring[pi];
                        (hex_distance(u.pos, p) as i64) * 10
                            + (pi as i64) * 4
                            - if u.pos == p && u.deployed() { 30 } else { 0 }
                    });
                    for (si, opt_pi) in m.into_iter().enumerate() {
                        let ui = screen_units[si];
                        let u = &w.units[ui];
                        if let Some(pi) = opt_pi {
                            let p = zoc_ring[pi];
                            if u.pos == p {
                                hold(orders, u);
                                self.last_dest.remove(&u.id);
                            } else {
                                self.go(w, me, g, foe_cnt, ui, p, None, NavMode::Combat, orders);
                            }
                        } else {
                            self.go(w, me, g, foe_cnt, ui, foe_hq, Some(2), NavMode::Combat, orders);
                        }
                    }
                }
            } else {
                // 6 路反堆叠强攻拔除 foe_hq 轻守军（优先背面 0 工事盲区！）
                let targets = if g.cell(foe_hq).is_some_and(|c| foe_cnt[c] > 0) {
                    vec![foe_hq]
                } else {
                    foe_units
                        .values()
                        .map(|v| w.units[v[0]].pos)
                        .filter(|&p| hex_distance(p, foe_hq) <= 5)
                        .collect()
                };
                if !targets.is_empty() {
                    self.envelop_local_targets(w, me, g, own_cnt, foe_cnt, foe_units, &siege_pool, &targets, orders);
                } else {
                    for &ui in &siege_pool {
                        self.go(w, me, g, foe_cnt, ui, foe_hq, None, NavMode::Combat, orders);
                    }
                }
            }
        }

        // 5. PivotFlank（未进入全局总攻时）：两翼机动群切向中场敌军火炮侧后或孤立哨兵，绝不白白滞留敌后看戏！
        if !pivot_pool.is_empty() {
            // 优先猎杀远离敌大本营铁桶圈（>9 格）的敌方火炮或侧翼薄弱敌军；若无可见目标则向中场我方战线前侧回卷夹击！
            let flank_prey: Vec<Axial> = foe_units
                .values()
                .map(|v| w.units[v[0]].pos)
                .filter(|&ep| hex_distance(ep, foe_hq) > 9)
                .collect();
            if !flank_prey.is_empty() {
                let mut best_prey = flank_prey.clone();
                best_prey.sort_by_key(|&ep| {
                    let ec = g.cell(ep).unwrap();
                    let has_art = foe_units[&ec].iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                    let d_avg: i32 = pivot_pool
                        .iter()
                        .map(|&ui| hex_distance(w.units[ui].pos, ep))
                        .sum::<i32>()
                        / (pivot_pool.len().max(1) as i32);
                    (if has_art { -40 } else { 0 } + d_avg, sym_key(ep, me))
                });
                best_prey.truncate(6);
                self.envelop_local_targets(w, me, g, own_cnt, foe_cnt, foe_units, &pivot_pool, &best_prey, orders);
            } else {
                let rally_col = (w.cols / 2 + fwd * 4).clamp(4, w.cols - 5);
                for &ui in &pivot_pool {
                    let (_, ur) = axial_to_offset(w.units[ui].pos);
                    let target_r = if ur < w.rows / 2 {
                        (w.rows / 4).max(4)
                    } else {
                        (w.rows * 3 / 4).min(w.rows - 5)
                    };
                    let goal = offset_to_axial(rally_col, target_r);
                    self.go(w, me, g, foe_cnt, ui, goal, Some(2), NavMode::Stealth, orders);
                }
            }
        }
    }

    /// 局部多路包抄合围分配器（匈牙利最优分配攻击位 + 背面 0 工事优先 + 同步齐攻）
    #[allow(clippy::too_many_arguments)]
    fn envelop_local_targets(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        attackers: &[usize],
        targets: &[Axial],
        orders: &mut Vec<Order>,
    ) {
        if attackers.is_empty() || targets.is_empty() {
            return;
        }
        let mut slots: Vec<(Axial, Axial, i64)> = Vec::new(); // (slot_pos, foe_pos, bonus)
        for &ep in targets {
            let Some(ec) = g.cell(ep) else { continue };
            let Some(defs) = foe_units.get(&ec) else { continue };
            let lead = *defs
                .iter()
                .max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength))
                .unwrap();
            let is_art = defs.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
            let hp_sum: f64 = defs.iter().map(|&k| w.units[k].strength).sum();

            for nb in neighbors_for(ep, me) {
                if !g.inside(nb) || g.cell(nb).is_some_and(|c| foe_cnt[c] > 0) {
                    continue;
                }
                let tr = self.enemy_trench_vs(w, g, lead, nb);
                let zero_trench_bonus = ((240 - tr) as i64) / 8; // 背面 0 工事最高 +30 分！
                let base = zero_trench_bonus
                    + if is_art { 45 } else { 0 }
                    - (hp_sum as i64) / 12;
                slots.push((nb, ep, base));
            }
        }
        if slots.is_empty() {
            let t0 = targets[0];
            for &ui in attackers {
                self.go(w, me, g, foe_cnt, ui, t0, Some(1), NavMode::Combat, orders);
            }
            return;
        }

        // 支持每格第 2、第 3 层（先铺满 6 方向再叠加！）
        let first_layer = slots.len();
        for layer in 1..=2 {
            for k in 0..first_layer {
                let (s, ep, b) = slots[k];
                slots.push((s, ep, b - (layer as i64) * 42));
            }
        }

        let m = min_cost_assign(attackers.len(), slots.len(), |ai, si| {
            let u = &w.units[attackers[ai]];
            let (s, _, bonus) = slots[si];
            (hex_distance(u.pos, s) as i64) * 10 - bonus - if u.pos == s { 16 } else { 0 }
        });

        let mut ready_on: HashMap<Axial, usize> = HashMap::new();
        for (ai, opt_si) in m.iter().enumerate() {
            if let Some(si) = *opt_si {
                let (_, ep, _) = slots[si];
                if hex_distance(w.units[attackers[ai]].pos, ep) == 1 {
                    *ready_on.entry(ep).or_insert(0) += 1;
                }
            }
        }

        for (ai, opt_si) in m.into_iter().enumerate() {
            let ui = attackers[ai];
            let u = &w.units[ui];
            if let Some(si) = opt_si {
                let (s, ep, _) = slots[si];
                if u.pos == s && hex_distance(u.pos, ep) == 1 {
                    let rdy = ready_on.get(&ep).copied().unwrap_or(1);
                    let ec = g.cell(ep).unwrap();
                    let defs = &foe_units[&ec];
                    let is_art = defs.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                    let hp_sum: f64 = defs.iter().map(|&k| w.units[k].strength).sum();
                    if rdy >= 2 || is_art || hp_sum <= 55.0 || attackers.len() <= 2 || own_cnt[g.cell(u.pos).unwrap()] >= 2 {
                        self.issue_step(orders, u, ep);
                    } else {
                        hold(orders, u);
                        self.last_dest.remove(&u.id);
                    }
                } else {
                    self.go(w, me, g, foe_cnt, ui, s, None, NavMode::Combat, orders);
                }
            } else {
                self.go(w, me, g, foe_cnt, ui, targets[0], Some(1), NavMode::Combat, orders);
            }
        }
    }

    /// 一阶段积极防御：前瞻模拟（Rollout）指导下的正面控制区反击、承压段加密与预备队侧翼反包抄
    #[allow(clippy::too_many_arguments)]
    fn run_active_defense_and_reserves(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        screen_contacts: &[usize],
        mobile_pool: &[usize],
        known_foe_guns: &[Axial],
        turn_start: &Instant,
        decided: &mut [bool],
        orders: &mut Vec<Order>,
    ) {
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let my_hq = headquarters(w.cols, w.rows, me);
        let (_, hq_row) = axial_to_offset(my_hq);

        // 找出逼近我方正面防线（<= 10 格）的敌军格子
        let front_foes: Vec<Axial> = foe_units
            .values()
            .map(|v| w.units[v[0]].pos)
            .filter(|&ep| {
                let (ec, _) = axial_to_offset(ep);
                fwd * (ec - self.line_col) <= 10 && fwd * (ec - self.line_col) >= -3
            })
            .collect();

        // 若正面尚无敌军逼近：机动步兵预备队分成南北两个内线快速反应群（距战线 4 列、一格一兵展开防炮），随时支援任意方向！
        if front_foes.is_empty() {
            for &ui in screen_contacts {
                if !decided[ui] {
                    decided[ui] = true;
                    hold(orders, &w.units[ui]);
                    self.last_dest.remove(&w.units[ui].id);
                }
            }
            if mobile_pool.is_empty() {
                return;
            }
            let res_col = (self.line_col - fwd * 4).clamp(2, w.cols - 3);
            let mut staging_posts: Vec<Axial> = Vec::new();
            // 南北双枢纽分布（hq_row ± 8 为中心），确保往两翼走廊与中央正面均只需 6~10 格！
            for layer in 0..3 {
                let c = (res_col - fwd * layer).clamp(2, w.cols - 3);
                for &base_off in &[-9, 9, -6, 6, -12, 12, -3, 3, 0, -15, 15] {
                    let r = (hq_row + base_off + (layer % 2)).clamp(3, w.rows - 4);
                    let p = offset_to_axial(c, r);
                    if !staging_posts.contains(&p) && g.cell(p).is_some_and(|cell| foe_cnt[cell] == 0) {
                        staging_posts.push(p);
                    }
                }
            }
            let m = min_cost_assign(mobile_pool.len(), staging_posts.len(), |mi, pi| {
                let u = &w.units[mobile_pool[mi]];
                let p = staging_posts[pi];
                (hex_distance(u.pos, p) as i64) * 10
                    + (pi as i64) * 2
                    - if u.pos == p && u.deployed() { 25 } else { 0 }
            });
            for (mi, opt_pi) in m.into_iter().enumerate() {
                let ui = mobile_pool[mi];
                decided[ui] = true;
                let u = &w.units[ui];
                if let Some(pi) = opt_pi {
                    let p = staging_posts[pi];
                    if u.pos == p {
                        hold(orders, u);
                        self.last_dest.remove(&u.id);
                    } else {
                        self.go(w, me, g, foe_cnt, ui, p, None, NavMode::Combat, orders);
                    }
                } else {
                    hold(orders, u);
                }
            }
            return;
        }

        // 正面有敌军接敌！用多回合前瞻模拟（Rollout）在“控制区稳守补缝反击”与“侧翼主动出击卷击”之间择优！
        let mut active_units: Vec<usize> = Vec::with_capacity(screen_contacts.len() + mobile_pool.len());
        for &ui in screen_contacts.iter().chain(mobile_pool.iter()) {
            if !decided[ui] {
                active_units.push(ui);
            }
        }
        if active_units.is_empty() {
            return;
        }

        // 先识别需要加密填补的正面隔格空隙（距逼近敌军 <= 5 格的空战线行）
        let mut gap_posts: Vec<Axial> = Vec::new();
        for &ep in &front_foes {
            let (_, er) = axial_to_offset(ep);
            for dr in -2..=2 {
                let r = (er + dr).clamp(2, w.rows - 3);
                let cand = offset_to_axial(self.line_col, r);
                if g.cell(cand).is_some_and(|c| foe_cnt[c] == 0 && own_cnt[c] == 0)
                    && !self.screen_posts.iter().any(|(sp, _, id)| *sp == cand && id.is_some())
                    && !gap_posts.contains(&cand)
                {
                    gap_posts.push(cand);
                }
            }
        }
        gap_posts.sort_by_key(|&gp| {
            let min_d = front_foes.iter().map(|&ep| hex_distance(gp, ep)).min().unwrap_or(99);
            (min_d, sym_key(gp, me))
        });

        // 选取候选主反击锚点（敌阵最靠北/最靠南孤立翼尖，以及最残血突入敌格）
        let primary_anchor = *front_foes
            .iter()
            .min_by_key(|&&ep| {
                let neighbors_foe = ep
                    .neighbors()
                    .iter()
                    .filter(|&&nb| g.cell(nb).is_some_and(|c| foe_cnt[c] > 0))
                    .count() as i32;
                let eguns = known_foe_guns
                    .iter()
                    .filter(|&&gp| hex_distance(gp, ep) <= ARTILLERY.range)
                    .count() as i32;
                (neighbors_foe * 12 + eguns * 8, sym_key(ep, me))
            })
            .unwrap();
        let secondary_anchor = *front_foes
            .iter()
            .min_by_key(|&&ep| {
                let ec = g.cell(ep).unwrap();
                let hp: f64 = foe_units[&ec].iter().map(|&k| w.units[k].strength).sum();
                let d_line = (axial_to_offset(ep).0 - self.line_col).abs();
                ((hp as i32) + d_line * 18, sym_key(ep, me))
            })
            .unwrap();

        // 运行 10 回合引擎克隆前瞻推演，选择最优战术姿态！
        let chosen_posture = if turn_start.elapsed().as_millis() < TURN_SOFT_BUDGET_MS && w.per_side_count() <= 250 {
            self.select_posture_by_rollout(
                w,
                me,
                g,
                own_cnt,
                foe_cnt,
                foe_units,
                &active_units,
                &front_foes,
                &gap_posts,
                primary_anchor,
                secondary_anchor,
                &[
                    TacticalPosture::ZocHoldCounter,
                    TacticalPosture::EnvelopPrimary,
                    TacticalPosture::EnvelopSecondary,
                ],
                turn_start,
            )
        } else {
            TacticalPosture::ZocHoldCounter
        };

        let posture_orders = self.generate_posture_orders(
            w,
            me,
            g,
            own_cnt,
            foe_cnt,
            foe_units,
            &active_units,
            &front_foes,
            &gap_posts,
            primary_anchor,
            secondary_anchor,
            chosen_posture,
            true,
        );
        for &ui in &active_units {
            decided[ui] = true;
        }
        orders.extend(posture_orders);
    }

    /// 二阶段全军协同斜行重锤（反炮兵集结压制 + 引擎推演选翼尖 + 匈牙利多路包围卷击）
    #[allow(clippy::too_many_arguments)]
    fn run_offensive_hammer(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        home_threats: &[(Axial, f64, i32)],
        known_foe_guns: &[Axial],
        force_ratio: f64,
        in_sight: impl Fn(Axial) -> bool,
        turn_start: &Instant,
        decided: &mut [bool],
        orders: &mut Vec<Order>,
    ) {
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let my_hq = headquarters(w.cols, w.rows, me);
        let (_, my_hq_row) = axial_to_offset(my_hq);

        let own_inf: Vec<usize> = (0..w.units.len())
            .filter(|&i| {
                w.units[i].faction == me
                    && w.units[i].strength > 0.0
                    && w.units[i].kind == UnitKind::Infantry
                    && !decided[i]
            })
            .collect();
        let own_art: Vec<usize> = (0..w.units.len())
            .filter(|&i| {
                w.units[i].faction == me
                    && w.units[i].strength > 0.0
                    && w.units[i].kind == UnitKind::Artillery
                    && !decided[i]
            })
            .collect();

        // 若敌大本营可见且空虚：就近抽 4 个连直取敌大本营！
        if in_sight(foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0) {
            let mut grabbers = own_inf.clone();
            grabbers.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
            for &ui in grabbers.iter().take(4) {
                if hex_distance(w.units[ui].pos, foe_hq) <= 22 {
                    decided[ui] = true;
                    self.go(w, me, g, foe_cnt, ui, foe_hq, None, NavMode::Combat, orders);
                }
            }
        }

        let own_inf: Vec<usize> = own_inf.into_iter().filter(|&i| !decided[i]).collect();

        // 全视野内暂无敌军时：向记忆中的最近敌踪或敌主阵一侧翼尖聚拢推进（步兵绝不甩开己方火炮！）
        if foe_units.is_empty() {
            let mut ghosts: Vec<Axial> = self
                .intel
                .values()
                .filter(|r| w.tick - r.tick <= INTEL_TTL_REAR)
                .map(|r| r.pos)
                .collect();
            ghosts.sort_by_key(|&a| sym_key(a, me));
            ghosts.dedup();

            let (foe_hq_col, foe_hq_row) = axial_to_offset(foe_hq);
            let wing_r = if me == Faction::Blue {
                (w.rows / 4).max(5)
            } else {
                (w.rows - 1 - (w.rows / 4).max(5)).max(5)
            };

            let goal_of = |p: Axial| -> Axial {
                if let Some(&gh) = ghosts.iter().min_by_key(|&&gh| (hex_distance(p, gh), sym_key(gh, me))) {
                    return gh;
                }
                let (c, r) = axial_to_offset(p);
                if (c - foe_hq_col).abs() <= 5 || hex_distance(p, foe_hq) <= 18 {
                    foe_hq
                } else {
                    let _ = foe_hq_row;
                    offset_to_axial(foe_hq_col, ((r + wing_r * 2) / 3).clamp(4, w.rows - 5))
                }
            };

            let mut dists: Vec<i32> = own_inf
                .iter()
                .map(|&i| hex_distance(w.units[i].pos, goal_of(w.units[i].pos)))
                .collect();
            dists.sort_unstable();
            let median_d = dists.get(dists.len() / 2).copied().unwrap_or(0);
            let art_positions: Vec<Axial> = own_art.iter().map(|&i| w.units[i].pos).collect();

            for &ui in &own_inf {
                decided[ui] = true;
                let u = &w.units[ui];
                let goal = goal_of(u.pos);
                let d = hex_distance(u.pos, goal);
                let far_from_art = !art_positions.is_empty()
                    && art_positions.iter().map(|&ap| hex_distance(ap, u.pos)).min().unwrap_or(0) >= ART_LEASH;
                if goal != foe_hq && (d + 3 < median_d || far_from_art) {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, me, g, foe_cnt, ui, goal, None, NavMode::Combat, orders);
                }
            }

            let inf_positions: Vec<Axial> = own_inf.iter().map(|&i| w.units[i].pos).collect();
            for &ai in &own_art {
                decided[ai] = true;
                let u = &w.units[ai];
                let goal = goal_of(u.pos);
                let near_inf = inf_positions.iter().map(|&ip| hex_distance(ip, u.pos)).min().unwrap_or(99);
                let inf_ahead = inf_positions
                    .iter()
                    .any(|&ip| hex_distance(ip, goal) + 2 < hex_distance(u.pos, goal));
                if near_inf <= 4 && !inf_ahead {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, me, g, foe_cnt, ai, goal, Some(3), NavMode::Combat, orders);
                }
            }
            return;
        }

        // 有可见敌军！计算我方主力步炮重心，选定最优翼尖突破锚点（绝不锁定 60 格外重兵铁桶大本营而无视眼前野战敌军！）
        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|&a| sym_key(a, me));

        let army_center = {
            let mut sq = 0i64;
            let mut sr = 0i64;
            let mut cnt = 0i64;
            for &i in own_inf.iter().chain(own_art.iter()) {
                // 以炮群和主力中坚为重心权重（火炮权重 ×3，避免远处单哨拉偏重心）
                let wt = if w.units[i].kind == UnitKind::Artillery { 3 } else { 1 };
                sq += (w.units[i].pos.q as i64) * wt;
                sr += (w.units[i].pos.r as i64) * wt;
                cnt += wt;
            }
            if cnt > 0 {
                Axial { q: (sq / cnt) as i32, r: (sr / cnt) as i32 }
            } else {
                my_hq
            }
        };

        // 计算可见敌军阵型中心行，客观评估南北两端孤立翼尖（谁敌炮少、密度低、离我主力近就打哪一端，不被固定南北偏见束缚！）
        let foe_mean_row: f64 = {
            let sum_r: i32 = foe_hexes.iter().map(|&e| axial_to_offset(e).1).sum();
            (sum_r as f64) / (foe_hexes.len().max(1) as f64)
        };

        let primary_anchor = {
            let keep = self.focus_anchor.and_then(|(anc, t)| {
                (foe_hexes.iter().any(|&e| hex_distance(e, anc) <= 3)
                    && hex_distance(anc, army_center) <= 28
                    && w.tick - t < 18)
                    .then_some(anc)
            });
            if let Some(anc) = keep {
                anc
            } else {
                let best = foe_hexes
                    .iter()
                    .copied()
                    .max_by(|&a, &b| {
                        let score_fn = |e: Axial| -> f64 {
                            let ec = g.cell(e).unwrap();
                            let hex_hp: f64 = foe_units[&ec].iter().map(|&k| w.units[k].strength).sum();
                            let (_, er) = axial_to_offset(e);
                            let flank_extremity = ((er as f64) - foe_mean_row).abs() * 1.45;
                            let sym_nudge = if me == Faction::Blue {
                                (my_hq_row - er) as f64 * 0.25
                            } else {
                                (er - my_hq_row) as f64 * 0.25
                            };
                            let local_density = foe_hexes.iter().filter(|&&x| hex_distance(x, e) <= 3).count() as f64;
                            let e_guns = known_foe_guns
                                .iter()
                                .filter(|&&gp| hex_distance(gp, e) <= ARTILLERY.range)
                                .count() as f64;
                            let has_art = foe_units[&ec]
                                .iter()
                                .any(|&k| w.units[k].kind == UnitKind::Artillery);
                            let d_army = hex_distance(e, army_center) as f64;
                            let hq_b = if e == foe_hq && (d_army <= 22.0 || hex_hp <= 240.0) {
                                80.0
                            } else {
                                0.0
                            };
                            flank_extremity + sym_nudge - local_density * 6.8 - e_guns * 5.8 - d_army * 2.4 - hex_hp * 0.08
                                + if has_art { 34.0 } else { 0.0 }
                                + hq_b
                        };
                        score_fn(a).total_cmp(&score_fn(b))
                    })
                    .unwrap_or(foe_hq);
                self.focus_anchor = Some((best, w.tick));
                best
            }
        };

        // 次锚点强制与主锚点拉开空间间隔（>= 5 格，除非敌军仅剩一团），让前瞻推演真正对比两个不同的突破方向！
        let secondary_anchor = foe_hexes
            .iter()
            .copied()
            .filter(|&e| foe_hexes.len() <= 3 || hex_distance(e, primary_anchor) >= 5)
            .max_by(|&a, &b| {
                let score_fn = |e: Axial| -> f64 {
                    let ec = g.cell(e).unwrap();
                    let has_art = foe_units[&ec].iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                    let hp: f64 = foe_units[&ec].iter().map(|&k| w.units[k].strength).sum();
                    let adj = e
                        .neighbors()
                        .iter()
                        .filter(|&&nb| g.cell(nb).is_some_and(|c| foe_cnt[c] > 0))
                        .count() as f64;
                    let d_army = hex_distance(e, army_center) as f64;
                    let hq_b = if e == foe_hq && (d_army <= 22.0 || hp <= 240.0) {
                        90.0
                    } else {
                        0.0
                    };
                    (if has_art { 68.0 } else { 0.0 }) - hp * 0.16 - adj * 10.0 - d_army * 2.2 + hq_b
                };
                score_fn(a).total_cmp(&score_fn(b))
            })
            .unwrap_or(primary_anchor);

        // 反炮兵对峙纪律：仅在刚转入攻势（<75 回合）、我方火炮尚未集结到位且兵力未形成碾压（<1.22x）时允许列阵等炮；
        // 一旦火炮就位或兵力占优（如已歼灭 cqline 两翼），严禁在敌战壕外久站不动导致消极拖延！
        let local_foe_guns = known_foe_guns
            .iter()
            .filter(|&&gp| hex_distance(gp, primary_anchor) <= ARTILLERY.range + 2)
            .count();
        let local_own_guns = own_art
            .iter()
            .filter(|&&ai| hex_distance(w.units[ai].pos, primary_anchor) <= ARTILLERY.range + 2)
            .count();
        let off_elapsed = self.offensive_since.map(|t| w.tick - t).unwrap_or(999);
        let allow_standoff = off_elapsed < 75 && local_foe_guns >= 4 && local_own_guns < local_foe_guns && force_ratio < 1.22;

        let candidates: &[TacticalPosture] = if allow_standoff {
            &[
                TacticalPosture::CounterBatteryStand,
                TacticalPosture::EnvelopPrimary,
                TacticalPosture::EnvelopSecondary,
            ]
        } else {
            &[
                TacticalPosture::EnvelopPrimary,
                TacticalPosture::EnvelopSecondary,
            ]
        };

        let chosen = if turn_start.elapsed().as_millis() < TURN_SOFT_BUDGET_MS && w.per_side_count() <= 250 {
            self.select_posture_by_rollout(
                w,
                me,
                g,
                own_cnt,
                foe_cnt,
                foe_units,
                &own_inf,
                &foe_hexes,
                &[],
                primary_anchor,
                secondary_anchor,
                candidates,
                turn_start,
            )
        } else {
            candidates[0]
        };

        let inf_orders = self.generate_posture_orders(
            w,
            me,
            g,
            own_cnt,
            foe_cnt,
            foe_units,
            &own_inf,
            &foe_hexes,
            &[],
            primary_anchor,
            secondary_anchor,
            chosen,
            true,
        );

        // 提取本回合发起近战冲锋的目标敌格，供火炮第一优先级压制（触发 -50% 反击！）
        let mut melee_focus: HashMap<Axial, f64> = HashMap::new();
        for o in &inf_orders {
            if let Some(p) = &o.path {
                if p.len() == 1 && g.cell(p[0]).is_some_and(|c| foe_cnt[c] > 0) {
                    *melee_focus.entry(p[0]).or_insert(0.0) += 25.0;
                }
            }
        }
        for &ui in &own_inf {
            decided[ui] = true;
        }
        orders.extend(inf_orders);

        let anchor_for_art = match chosen {
            TacticalPosture::EnvelopSecondary => secondary_anchor,
            _ => primary_anchor,
        };
        let own_id_to_idx: HashMap<&str, usize> = w
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.faction == me && u.strength > 0.0)
            .map(|(i, u)| (u.id.as_str(), i))
            .collect();
        self.run_artillery_system(
            w,
            me,
            g,
            own_cnt,
            foe_cnt,
            foe_units,
            &own_id_to_idx,
            home_threats,
            known_foe_guns,
            &melee_focus,
            Some(anchor_for_art),
            decided,
            orders,
        );
    }

    /// 生成指定战术姿态（`TacticalPosture`）下的步兵协同命令：
    /// - `ZocHoldCounter`：控制区锚点固守战壕 + 预备队加密缺口 + 仅对高胜算/多路夹击目标发起反击；
    /// - `EnvelopPrimary` / `EnvelopSecondary`：以匈牙利全局匹配围绕目标锚点构建多路反堆叠包围网（背面 0 工事优先）；
    /// - `CounterBatteryStand`：步兵在敌炮射程外 / 距离 4 格处展开控制区护炮列阵，等待己方集中炮群拔除敌炮。
    #[allow(clippy::too_many_arguments)]
    fn generate_posture_orders(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        inf_units: &[usize],
        foe_hexes: &[Axial],
        gap_posts: &[Axial],
        primary_anchor: Axial,
        secondary_anchor: Axial,
        posture: TacticalPosture,
        commit_nav_cache: bool,
    ) -> Vec<Order> {
        let mut out = Vec::new();
        if inf_units.is_empty() {
            return out;
        }
        let n = (w.cols * w.rows) as usize;
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let my_hq = headquarters(w.cols, w.rows, me);

        let own_art: Vec<Axial> = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Artillery)
            .map(|u| u.pos)
            .collect();
        let foe_guns: Vec<Axial> = foe_hexes
            .iter()
            .copied()
            .filter(|&e| {
                foe_units[&g.cell(e).unwrap()]
                    .iter()
                    .any(|&k| w.units[k].kind == UnitKind::Artillery)
            })
            .collect();
        let gun_reach = |e: Axial| {
            own_art.iter().any(|&ap| {
                let d = hex_distance(ap, e);
                (2..=ARTILLERY.range).contains(&d)
            })
        };

        let mut handled = vec![false; w.units.len()];
        let active_set: HashSet<usize> = inf_units.iter().copied().collect();

        // ---- 步骤 A：已贴敌步兵（距离 1）侧移散开反堆叠 + 精确交换比近战决策
        let contact: Vec<usize> = inf_units
            .iter()
            .copied()
            .filter(|&i| {
                w.units[i]
                    .pos
                    .neighbors()
                    .iter()
                    .any(|&nb| g.cell(nb).is_some_and(|c| foe_cnt[c] > 0))
            })
            .collect();

        let mut taken_hex = vec![false; n];
        let mut by_cell: HashMap<usize, Vec<usize>> = HashMap::new();
        for &i in &contact {
            by_cell.entry(g.cell(w.units[i].pos).unwrap()).or_default().push(i);
        }
        let mut stack_cells: Vec<usize> = by_cell.keys().copied().collect();
        stack_cells.sort_unstable_by_key(|&c| {
            let a = offset_to_axial(c as i32 % g.cols, c as i32 / g.cols);
            sym_key(a, me)
        });
        for c in stack_cells {
            let mut v = by_cell[&c].clone();
            if v.len() < 2 {
                continue;
            }
            v.sort_by(|&a, &b| w.units[b].strength.total_cmp(&w.units[a].strength).then(a.cmp(&b)));
            let here = w.units[v[0]].pos;
            let adj_targets: Vec<Axial> = here
                .neighbors()
                .into_iter()
                .filter(|&b| g.cell(b).is_some_and(|x| foe_cnt[x] > 0))
                .collect();
            for &i in &v[1..] {
                let mut best_side: Option<(i32, Axial)> = None;
                for nb in neighbors_for(here, me) {
                    let Some(nc) = g.cell(nb) else { continue };
                    if foe_cnt[nc] > 0 || own_cnt[nc] > 0 || taken_hex[nc] {
                        continue;
                    }
                    let shared = nb.neighbors().iter().filter(|x| adj_targets.contains(x)).count() as i32;
                    if shared == 0 {
                        continue;
                    }
                    let extra_foes = nb
                        .neighbors()
                        .iter()
                        .filter(|&&x| g.cell(x).is_some_and(|xc| foe_cnt[xc] > 0))
                        .count() as i32
                        - shared;
                    let sc = shared * 14 - extra_foes.max(0) * 5;
                    if best_side.is_none_or(|b| sc > b.0) {
                        best_side = Some((sc, nb));
                    }
                }
                if let Some((_, nb)) = best_side {
                    taken_hex[g.cell(nb).unwrap()] = true;
                    handled[i] = true;
                    let u = &w.units[i];
                    if u.path.first() != Some(&nb) || u.path.len() != 1 {
                        out.push(Order { unit: u.id.clone(), path: Some(vec![nb]), ..Default::default() });
                    }
                    if commit_nav_cache {
                        self.last_dest.remove(&u.id);
                    }
                }
            }
        }

        // 近战目标收益核算
        let mut by_target: HashMap<Axial, Vec<usize>> = HashMap::new();
        for &i in contact.iter().filter(|&&i| !handled[i]) {
            for nb in w.units[i].pos.neighbors() {
                if g.cell(nb).is_some_and(|c| foe_cnt[c] > 0) {
                    by_target.entry(nb).or_default().push(i);
                }
            }
        }
        let mut melee_list: Vec<(Axial, Vec<usize>)> = by_target.into_iter().collect();
        melee_list.sort_by_key(|(a, _)| sym_key(*a, me));

        let aggressiveness = match posture {
            TacticalPosture::ZocHoldCounter => 0.95,
            TacticalPosture::CounterBatteryStand => 1.15,
            TacticalPosture::EnvelopPrimary | TacticalPosture::EnvelopSecondary => 0.52,
        };
        let anchor = match posture {
            TacticalPosture::EnvelopSecondary => secondary_anchor,
            _ => primary_anchor,
        };

        loop {
            let mut best_pick: Option<(usize, f64)> = None;
            for (k, (t, atts)) in melee_list.iter_mut().enumerate() {
                atts.retain(|&i| !handled[i] && active_set.contains(&i));
                if atts.is_empty() {
                    continue;
                }
                let defs = &foe_units[&g.cell(*t).unwrap()];
                let mut dirs: Vec<Axial> = atts.iter().map(|&i| w.units[i].pos).collect();
                dirs.sort_by_key(|&a| sym_key(a, me));
                dirs.dedup();
                let flank = 1.0 + 0.20 * (dirs.len() as f64 - 1.0);
                let atk_power: f64 = atts
                    .iter()
                    .map(|&i| {
                        let u = &w.units[i];
                        let pen = stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
                        tpl(u.kind).attack * melee_ratio(u) * pen * flank
                    })
                    .sum();
                let att_def: f64 = atts
                    .iter()
                    .map(|&i| tpl(w.units[i].kind).defense * melee_ratio(&w.units[i]))
                    .sum();

                let lead = *defs
                    .iter()
                    .max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength))
                    .unwrap();
                let eff_def = tpl(w.units[lead].kind).defense * melee_ratio(&w.units[lead]);
                let def_pen = stack_attack_efficiency(defs.len() as i32);
                let covered = gun_reach(*t);
                let pin = if covered { SUPPRESSED_RETURN_FIRE } else { 1.0 };
                let def_fire: f64 = defs
                    .iter()
                    .map(|&d| tpl(w.units[d].kind).attack * melee_ratio(&w.units[d]) * def_pen * pin)
                    .sum();

                let trench_mult: f64 = dirs
                    .iter()
                    .map(|&p| entrench_factor(self.enemy_trench_vs(w, g, lead, p)))
                    .sum::<f64>()
                    / (dirs.len() as f64);
                let dmg = casualties(atk_power, eff_def) * trench_mult;
                let back = casualties(def_fire, att_def);

                // 防线保持展开纪律：在 ZocHoldCounter 姿态下，若交换比未明显占优且不能斩杀，宁可原地保持展开控制区+战壕射击！
                let deploys_lost = atts.iter().filter(|&&i| w.units[i].deployed() && w.units[i].entrench >= 20).count() as f64;
                let kill_bonus = if dmg >= w.units[lead].strength { 42.0 } else { 0.0 };
                let is_art = w.units[lead].kind == UnitKind::Artillery;
                let near_anchor_b = if matches!(posture, TacticalPosture::EnvelopPrimary | TacticalPosture::EnvelopSecondary)
                    && hex_distance(*t, anchor) <= 4
                {
                    1.35
                } else {
                    1.0
                };
                let sc = dmg * (if is_art { 2.2 } else { 1.0 }) * near_anchor_b + kill_bonus
                    - back * aggressiveness
                    - if posture == TacticalPosture::ZocHoldCounter { deploys_lost * 0.45 } else { 0.0 };

                if sc > 0.15 && best_pick.is_none_or(|b| sc > b.1) {
                    best_pick = Some((k, sc));
                }
            }
            let Some((k, _)) = best_pick else { break };
            let (t, ref atts) = melee_list[k];
            for &i in atts {
                handled[i] = true;
                let u = &w.units[i];
                if u.path.first() != Some(&t) || u.path.len() != 1 {
                    out.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                }
                if commit_nav_cache {
                    self.last_dest.remove(&u.id);
                }
            }
        }
        for &i in &contact {
            if !handled[i] {
                handled[i] = true;
                hold(&mut out, &w.units[i]);
                if commit_nav_cache {
                    self.last_dest.remove(&w.units[i].id);
                }
            }
        }

        // ---- 步骤 B：未贴敌步兵按姿态分配
        let free_inf: Vec<usize> = inf_units.iter().copied().filter(|&i| !handled[i]).collect();
        if free_inf.is_empty() {
            return out;
        }

        match posture {
            TacticalPosture::ZocHoldCounter => {
                // 优先填补承压战线隔格缺口（gap_posts），富余预备队抢占侧翼反包抄位！
                let mut def_slots: Vec<(Axial, i64)> = Vec::new();
                for (gi, &gp) in gap_posts.iter().take(free_inf.len()).enumerate() {
                    def_slots.push((gp, 120 - (gi as i64) * 5));
                }
                for &e in foe_hexes {
                    if hex_distance(e, primary_anchor) <= 6 {
                        for nb in neighbors_for(e, me) {
                            if g.inside(nb) && g.cell(nb).is_some_and(|c| foe_cnt[c] == 0) && !def_slots.iter().any(|x| x.0 == nb) {
                                def_slots.push((nb, 75));
                            }
                        }
                    }
                }
                let m = min_cost_assign(free_inf.len(), def_slots.len(), |fi, si| {
                    let u = &w.units[free_inf[fi]];
                    let (p, bonus) = def_slots[si];
                    (hex_distance(u.pos, p) as i64) * 10 - bonus - if u.pos == p && u.deployed() { 25 } else { 0 }
                });
                for (fi, opt_si) in m.into_iter().enumerate() {
                    let ui = free_inf[fi];
                    let u = &w.units[ui];
                    if let Some(si) = opt_si {
                        let (p, _) = def_slots[si];
                        if u.pos == p {
                            hold(&mut out, u);
                        } else {
                            self.go_opt(w, me, g, foe_cnt, ui, p, None, NavMode::Combat, commit_nav_cache, &mut out);
                        }
                    } else {
                        self.go_opt(w, me, g, foe_cnt, ui, primary_anchor, Some(2), NavMode::Combat, commit_nav_cache, &mut out);
                    }
                }
            }
            TacticalPosture::CounterBatteryStand => {
                // 在敌炮 11 格外或敌步兵 4 格外展开控制区护炮屏障，不贸然冲入敌炮群杀伤区
                for &ui in &free_inf {
                    let u = &w.units[ui];
                    let dg = foe_guns.iter().map(|&gp| hex_distance(u.pos, gp)).min().unwrap_or(99);
                    let de = foe_hexes.iter().map(|&ep| hex_distance(u.pos, ep)).min().unwrap_or(99);
                    let da = own_art.iter().map(|&ap| hex_distance(u.pos, ap)).min().unwrap_or(0);
                    if dg <= ARTILLERY.range && de > 1 {
                        if let Some(back) = neighbors_for(u.pos, me)
                            .into_iter()
                            .filter(|&nb| g.inside(nb) && g.cell(nb).is_some_and(|c| foe_cnt[c] == 0))
                            .max_by_key(|&nb| {
                                let ng = foe_guns.iter().map(|&gp| hex_distance(nb, gp)).min().unwrap_or(20);
                                ng * 12 - own_cnt[g.cell(nb).unwrap()] * 6
                            })
                        {
                            if foe_guns.iter().map(|&gp| hex_distance(back, gp)).min().unwrap_or(20) > dg {
                                if u.path.first() != Some(&back) || u.path.len() != 1 {
                                    out.push(Order { unit: u.id.clone(), path: Some(vec![back]), ..Default::default() });
                                }
                                continue;
                            }
                        }
                        hold(&mut out, u);
                    } else if de <= STAGE_DIST || dg == ARTILLERY.range + 1 || (!own_art.is_empty() && da >= ART_LEASH) {
                        hold(&mut out, u);
                    } else {
                        self.go_opt(w, me, g, foe_cnt, ui, anchor, Some(STAGE_DIST), NavMode::Combat, commit_nav_cache, &mut out);
                    }
                }
            }
            TacticalPosture::EnvelopPrimary | TacticalPosture::EnvelopSecondary => {
                // 围绕选定突破锚点及一切已接敌区域构建匈牙利全局匹配包围槽位（绝不无视眼前 12 格内野战敌军，背面 0 工事优先！）
                let focus_foes: Vec<Axial> = foe_hexes
                    .iter()
                    .copied()
                    .filter(|&e| {
                        hex_distance(e, anchor) <= 11
                            || e == foe_hq
                            || hex_distance(e, my_hq) <= 15
                            || own_art.iter().any(|&ap| hex_distance(ap, e) <= GUARD_RADIUS + 2)
                            || free_inf.iter().any(|&ui| hex_distance(w.units[ui].pos, e) <= 11)
                    })
                    .collect();
                let src_foes = if focus_foes.is_empty() { foe_hexes } else { &focus_foes[..] };

                let mut slot_map: HashMap<Axial, i64> = HashMap::new();
                for &e in src_foes {
                    let ec = g.cell(e).unwrap();
                    let units = &foe_units[&ec];
                    let hp: f64 = units.iter().map(|&k| w.units[k].strength).sum();
                    let is_art = units.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                    let lead = units[0];
                    let adj_foes = e
                        .neighbors()
                        .iter()
                        .filter(|&&nb| g.cell(nb).is_some_and(|c| foe_cnt[c] > 0))
                        .count() as i64;
                    let d_anc = hex_distance(e, anchor) as i64;
                    let art_cover = if own_art.is_empty() || gun_reach(e) { 25 } else { -18 };
                    let guard_b = if own_art.iter().any(|&ap| hex_distance(ap, e) <= GUARD_RADIUS) {
                        95
                    } else {
                        0
                    };
                    let hq_b = if hex_distance(e, my_hq) <= 14 {
                        140
                    } else if e == foe_hq {
                        115
                    } else {
                        0
                    };
                    let base_val = 60 - adj_foes * 9 - (hp as i64) / 9
                        + if is_art { 42 } else { 0 }
                        + art_cover
                        + guard_b
                        + hq_b
                        + (10 - d_anc.min(10)) * 6;

                    for nb in neighbors_for(e, me) {
                        if !g.inside(nb) || g.cell(nb).is_some_and(|c| foe_cnt[c] > 0) {
                            continue;
                        }
                        let tr = self.enemy_trench_vs(w, g, lead, nb);
                        let flank_blind_b = ((w.units[lead].entrench - tr).max(0) as i64) / 8;
                        let multi_danger = (nb
                            .neighbors()
                            .iter()
                            .filter(|&&x| g.cell(x).is_some_and(|xc| foe_cnt[xc] > 0))
                            .count() as i64
                            - 1)
                        .max(0)
                            * 11;
                        let val = base_val + flank_blind_b - multi_danger;
                        let entry = slot_map.entry(nb).or_insert(i64::MIN);
                        if val > *entry {
                            *entry = val;
                        }
                    }
                }

                let mut cand_slots: Vec<(Axial, i64)> = slot_map.into_iter().collect();
                cand_slots.sort_by_key(|&(s, v)| (-v, sym_key(s, me)));
                cand_slots.truncate(72);

                let layer1_n = cand_slots.len();
                for k in 0..layer1_n {
                    let (s, v) = cand_slots[k];
                    cand_slots.push((s, v - 38)); // 第 2 层叠加（2 连/格）
                }

                if cand_slots.is_empty() {
                    for &ui in &free_inf {
                        self.go_opt(w, me, g, foe_cnt, ui, anchor, Some(1), NavMode::Combat, commit_nav_cache, &mut out);
                    }
                } else {
                    let m = min_cost_assign(free_inf.len(), cand_slots.len(), |fi, si| {
                        let u = &w.units[free_inf[fi]];
                        let (s, val) = cand_slots[si];
                        let d = hex_distance(u.pos, s) as i64;
                        let rad = SLOT_SEARCH_RADIUS as i64;
                        let far_pen = if d > rad { (d - rad) * 20 } else { 0 };
                        d * 52 / 10 + far_pen - val - if u.pos == s { 14 } else { 0 }
                    });
                    for (fi, opt_si) in m.into_iter().enumerate() {
                        let ui = free_inf[fi];
                        if let Some(si) = opt_si {
                            let (s, _) = cand_slots[si];
                            self.go_opt(w, me, g, foe_cnt, ui, s, None, NavMode::Combat, commit_nav_cache, &mut out);
                        } else {
                            self.go_opt(w, me, g, foe_cnt, ui, anchor, Some(1), NavMode::Combat, commit_nav_cache, &mut out);
                        }
                    }
                }
            }
        }
        out
    }

    /// 引擎级克隆多回合前瞻推演（Multi-Tick `World` Rollout Evaluator）：
    /// 裁剪交战活跃区（含敌我参战单位及记忆中的敌炮、双向 6 向工事），内置敌方理性响应策略推进 `ROLLOUT_TICKS` 回合，
    /// 对比各候选战术姿态的净战果、火炮存活率、大本营安全度与合围态势分，选出最优方案！
    #[allow(clippy::too_many_arguments)]
    fn select_posture_by_rollout(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        inf_units: &[usize],
        foe_hexes: &[Axial],
        gap_posts: &[Axial],
        primary_anchor: Axial,
        secondary_anchor: Axial,
        candidates: &[TacticalPosture],
        turn_start: &Instant,
    ) -> TacticalPosture {
        if candidates.len() <= 1 || foe_hexes.is_empty() {
            return candidates.first().copied().unwrap_or(TacticalPosture::ZocHoldCounter);
        }
        if candidates.len() == 2
            && primary_anchor == secondary_anchor
            && candidates.contains(&TacticalPosture::EnvelopPrimary)
            && candidates.contains(&TacticalPosture::EnvelopSecondary)
        {
            return candidates[0];
        }

        // 步兵 2 回合移动 1 格：在近战接触人数未剧变时复用上一回合 10 步深度推演结论，兼顾 10 步远见与极低耗时！
        let contact_now = inf_units
            .iter()
            .filter(|&&i| {
                w.units[i]
                    .pos
                    .neighbors()
                    .iter()
                    .any(|&nb| g.cell(nb).is_some_and(|c| foe_cnt[c] > 0))
            })
            .count();
        if let Some((prev_p, prev_t, prev_c)) = self.cached_posture {
            if w.tick - prev_t == 1 && prev_c == contact_now && candidates.contains(&prev_p) {
                return prev_p;
            }
        }

        // 确定局部交战推演活跃集合（距任一可见敌格 <= ROLLOUT_RADIUS 的所有己方/敌方单位）
        let mut sim_units: Vec<Unit> = Vec::new();
        let mut active_inf_ids: HashSet<&str> = HashSet::new();
        for &ui in inf_units {
            let u = &w.units[ui];
            if foe_hexes.iter().any(|&e| hex_distance(u.pos, e) <= ROLLOUT_RADIUS) {
                active_inf_ids.insert(u.id.as_str());
            }
        }
        if active_inf_ids.is_empty() {
            return candidates[0];
        }

        let mut visible_ids: HashSet<&str> = HashSet::new();
        for u in &w.units {
            if u.strength <= 0.0 {
                continue;
            }
            if u.faction != me {
                visible_ids.insert(u.id.as_str());
                sim_units.push(u.clone());
            } else if foe_hexes.iter().any(|&e| hex_distance(u.pos, e) <= ROLLOUT_RADIUS) {
                sim_units.push(u.clone());
            }
        }
        // 注入刚刚脱离视野但记忆不超过 25 回合的敌方火炮（防止步兵推演时忽视迷雾边缘敌炮！）
        for (id, rec) in &self.intel {
            if rec.kind == UnitKind::Artillery
                && !visible_ids.contains(id.as_str())
                && w.tick - rec.tick <= 25
                && foe_hexes.iter().any(|&e| hex_distance(rec.pos, e) <= 14)
            {
                sim_units.push(Unit {
                    id: id.clone(),
                    name: id.clone(),
                    faction: me.enemy(),
                    kind: UnitKind::Artillery,
                    pos: rec.pos,
                    strength: rec.strength,
                    morale: 100.0,
                    path: Vec::new(),
                    bombard_target: None,
                    move_progress: 0,
                    move_required: 0,
                    attack_penalty: 1.0,
                    entrench: rec.entrench,
                    dug_ticks: rec.entrench,
                    still: if rec.deployed { DEPLOY_TICKS } else { 0 },
                });
            }
        }
        // 各加一个极远角哨兵，防止局部全歼提前触发整局胜负结束
        let corner_b = offset_to_axial(0, 0);
        let corner_r = offset_to_axial(w.cols - 1, w.rows - 1);
        if !sim_units.iter().any(|u| u.faction == Faction::Blue && u.pos == corner_b) {
            sim_units.push(dummy_anchor_unit("__sim_b", Faction::Blue, corner_b));
        }
        if !sim_units.iter().any(|u| u.faction == Faction::Red && u.pos == corner_r) {
            sim_units.push(dummy_anchor_unit("__sim_r", Faction::Red, corner_r));
        }

        // 先为每个候选姿态生成首回合命令
        let mut cand_orders: Vec<(TacticalPosture, Vec<Order>)> = Vec::with_capacity(candidates.len());
        for &posture in candidates {
            let ord = self.generate_posture_orders(
                w,
                me,
                g,
                own_cnt,
                foe_cnt,
                foe_units,
                inf_units,
                foe_hexes,
                gap_posts,
                primary_anchor,
                secondary_anchor,
                posture,
                false,
            );
            cand_orders.push((posture, ord));
        }

        let base_score = evaluate_sim_world(&sim_units, me, w.cols, w.rows, Some(primary_anchor));
        let mut best_posture = candidates[0];
        let mut best_gain = f64::NEG_INFINITY;

        for (idx_c, (posture, init_orders)) in cand_orders.into_iter().enumerate() {
            // 逐候选硬墙钟保护：即使多选手并发占满宿主机 CPU，单回合最慢也严控在 25~30ms 内（远低于 80ms 红线）
            if idx_c > 0 && turn_start.elapsed().as_millis() >= TURN_SOFT_BUDGET_MS {
                break;
            }
            let mut sim = World::from_units(
                GameMode::Ext,
                w.cols,
                w.rows,
                w.tick,
                w.per_side_count(),
                sim_units.clone(),
                17,
                31,
            );
            sim.disable_variance = true;
            sim.ai_external = true;
            for (ti, dug) in self.known_dug.iter().enumerate() {
                if ti < sim.tiles.len() && *dug != [0; 6] {
                    sim.tiles[ti].dug = *dug;
                }
            }
            sim.apply_orders(me, &init_orders);

            for step in 0..ROLLOUT_TICKS {
                // 模拟我方火炮集火与敌方理性反击/炮击
                let my_art_orders = sim_quick_artillery_orders(&sim, me);
                if !my_art_orders.is_empty() {
                    sim.apply_orders(me, &my_art_orders);
                }
                if step % 2 == 0 {
                    let foe_orders = predict_enemy_orders(&sim, me.enemy());
                    if !foe_orders.is_empty() {
                        sim.apply_orders(me.enemy(), &foe_orders);
                    }
                    if step > 0 {
                        let follow_inf = sim_followup_infantry_orders(&sim, me, posture, primary_anchor, secondary_anchor);
                        if !follow_inf.is_empty() {
                            sim.apply_orders(me, &follow_inf);
                        }
                    }
                }
                sim.advance();
            }

            // 微小先验偏置（0.15 分）使同分时优先保持第一顺位姿态，防抖动
            let target_anc = if posture == TacticalPosture::EnvelopSecondary {
                Some(secondary_anchor)
            } else {
                Some(primary_anchor)
            };
            let end_score = evaluate_sim_world(&sim.units, me, w.cols, w.rows, target_anc);
            let gain = (end_score - base_score) - (idx_c as f64) * 0.15;
            if gain > best_gain {
                best_gain = gain;
                best_posture = posture;
            }
        }

        self.cached_posture = Some((best_posture, w.tick, contact_now));
        best_posture
    }

    /// 两翼攻城前瞻模拟验算：克隆敌大本营周边 16 格局部战场推演 10 回合，验证两翼强攻是否能有效削弱敌大本营守军而不遭团灭！
    fn verify_hq_siege_rollout(&self, w: &World, me: Faction, _g: &Grid, foe_hq: Axial) -> bool {
        let mut sim_units: Vec<Unit> = Vec::new();
        for u in &w.units {
            if u.strength > 0.0 && hex_distance(u.pos, foe_hq) <= 18 {
                sim_units.push(u.clone());
            }
        }
        let own_n = sim_units.iter().filter(|u| u.faction == me).count();
        let foe_n = sim_units.iter().filter(|u| u.faction != me).count();
        if foe_n == 0 {
            return true;
        }
        if own_n < foe_n {
            return false;
        }
        let corner_b = offset_to_axial(0, 0);
        let corner_r = offset_to_axial(w.cols - 1, w.rows - 1);
        sim_units.push(dummy_anchor_unit("__sim_b", Faction::Blue, corner_b));
        sim_units.push(dummy_anchor_unit("__sim_r", Faction::Red, corner_r));

        let own_hp0: f64 = sim_units
            .iter()
            .filter(|u| u.faction == me && !u.id.starts_with("__sim"))
            .map(|u| u.strength)
            .sum();
        let foe_hq_hp0: f64 = sim_units
            .iter()
            .filter(|u| u.faction != me && !u.id.starts_with("__sim") && hex_distance(u.pos, foe_hq) <= 2)
            .map(|u| u.strength)
            .sum();

        let mut sim = World::from_units(GameMode::Ext, w.cols, w.rows, w.tick, w.per_side_count(), sim_units, 23, 47);
        sim.disable_variance = true;
        sim.ai_external = true;
        for (ti, dug) in self.known_dug.iter().enumerate() {
            if ti < sim.tiles.len() && *dug != [0; 6] {
                sim.tiles[ti].dug = *dug;
            }
        }

        for step in 0..10 {
            if step % 2 == 0 {
                let mut my_ord = Vec::new();
                let mut ring_claim: HashMap<Axial, i32> = HashMap::new();
                let ring: Vec<Axial> = neighbors_for(foe_hq, me)
                    .into_iter()
                    .filter(|&nb| {
                        let (c, r) = axial_to_offset(nb);
                        c >= 0 && r >= 0 && c < sim.cols && r < sim.rows
                    })
                    .collect();
                for u in sim.units.iter().filter(|u| u.faction == me && !u.id.starts_with("__sim")) {
                    if hex_distance(u.pos, foe_hq) <= 1 {
                        my_ord.push(Order { unit: u.id.clone(), move_to: Some(foe_hq), ..Default::default() });
                    } else if let Some(&best_s) = ring.iter().min_by_key(|&&s| {
                        hex_distance(u.pos, s) * 6 + ring_claim.get(&s).copied().unwrap_or(0) * 20
                    }) {
                        *ring_claim.entry(best_s).or_insert(0) += 1;
                        my_ord.push(Order { unit: u.id.clone(), move_to: Some(best_s), ..Default::default() });
                    }
                }
                sim.apply_orders(me, &my_ord);
                let foe_ord = predict_enemy_orders(&sim, me.enemy());
                sim.apply_orders(me.enemy(), &foe_ord);
            }
            sim.advance();
        }

        let own_hp1: f64 = sim
            .units
            .iter()
            .filter(|u| u.faction == me && !u.id.starts_with("__sim"))
            .map(|u| u.strength)
            .sum();
        let foe_hq_hp1: f64 = sim
            .units
            .iter()
            .filter(|u| u.faction != me && !u.id.starts_with("__sim") && hex_distance(u.pos, foe_hq) <= 2)
            .map(|u| u.strength)
            .sum();
        let took_hq = sim.units.iter().any(|u| u.faction == me && u.pos == foe_hq);
        let foe_loss = (foe_hq_hp0 - foe_hq_hp1).max(0.0);
        let own_loss = (own_hp0 - own_hp1).max(0.0);

        took_hq || (foe_loss >= own_loss * 0.75 && own_hp1 >= own_hp0 * 0.55)
    }

    /// 双层火炮协同系统（核心阵地炮 + 机动预备炮）：
    /// 1) 精确贴脸防身（敌步兵 <= 3 格立即向友军掩护方向后撤）；
    /// 2) 两阶段集火求解：
    ///    - 第一阶段：为本回合我方步兵正在冲击的近战敌格各指派 1 门压制炮（使敌全格反击减半 + 拆壕！）；
    ///    - 第二阶段：精确计入敌军 `deployed`（×0.7）与工事减伤、按 0.90 下限核算击杀阈值，极高优先级点杀残血敌炮与未展开堆叠敌群；
    /// 3) 机动预备炮（及无目标空闲炮）零看戏移位：优先回援大本营威胁 -> 其次集中到主交战热点 / 突破锚点 8 格射程黄金位（一格一炮防敌反炮溅射！）。
    #[allow(clippy::too_many_arguments)]
    fn run_artillery_system(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        own_id_to_idx: &HashMap<&str, usize>,
        home_threats: &[(Axial, f64, i32)],
        known_foe_guns: &[Axial],
        melee_focus: &HashMap<Axial, f64>,
        offensive_anchor: Option<Axial>,
        decided: &mut [bool],
        orders: &mut Vec<Order>,
    ) {
        let my_hq = headquarters(w.cols, w.rows, me);
        let fwd = if me == Faction::Blue { 1 } else { -1 };

        let mut all_guns: Vec<usize> = (0..w.units.len())
            .filter(|&i| {
                w.units[i].faction == me
                    && w.units[i].strength > 0.0
                    && w.units[i].kind == UnitKind::Artillery
                    && !decided[i]
            })
            .collect();
        if all_guns.is_empty() {
            return;
        }
        all_guns.sort_by_key(|&i| (sym_key(w.units[i].pos, me), i));

        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|&a| sym_key(a, me));

        let own_inf_pos: Vec<Axial> = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry)
            .map(|u| u.pos)
            .collect();
        let line_cells: Vec<Axial> = self.screen_posts.iter().map(|s| s.0).collect();
        let line_dist = bfs(g, line_cells.iter().copied());
        let inf_dist = bfs(g, own_inf_pos.iter().copied());

        let mut remaining_hp: HashMap<usize, f64> = HashMap::new();
        let mut hex_bombarded: HashSet<Axial> = HashSet::new();
        let mut gun_ready: Vec<usize> = Vec::new();

        // 1. 贴身规避：3 格内出现敌步兵（或 4 格内出现无我方步兵阻拦的敌突击步兵）时立即向友军掩护后撤拉扯！
        for &gi in &all_guns {
            decided[gi] = true;
            let u = &w.units[gi];
            let danger_close = foe_hexes.iter().any(|&e| {
                let d = hex_distance(u.pos, e);
                if d > 4 {
                    return false;
                }
                let ec = g.cell(e).unwrap();
                let has_inf = foe_units[&ec].iter().any(|&k| w.units[k].kind == UnitKind::Infantry);
                has_inf && (d <= ART_RETREAT_DIST || (d == 4 && inf_dist[ec] > 2))
            });
            if danger_close {
                let cur_min = foe_hexes.iter().map(|&e| hex_distance(u.pos, e)).min().unwrap_or(10);
                if let Some(back) = neighbors_for(u.pos, me)
                    .into_iter()
                    .filter(|&nb| {
                        g.inside(nb)
                            && g.cell(nb).is_some_and(|c| foe_cnt[c] == 0)
                            && foe_hexes.iter().map(|&e| hex_distance(nb, e)).min().unwrap_or(10) >= cur_min
                    })
                    .max_by_key(|&nb| {
                        let c = g.cell(nb).unwrap();
                        let min_e = foe_hexes.iter().map(|&e| hex_distance(nb, e)).min().unwrap_or(10);
                        min_e * 14 - inf_dist[c].min(30) * 3 - own_cnt[c] * 9
                    })
                {
                    self.issue_step(orders, u, back);
                    continue;
                }
            }
            gun_ready.push(gi);
        }

        // 2. 第一阶段压制分配：确保本回合我方步兵正在围攻的每个敌格至少吃 1 炮压制（敌反击减半！）
        let mut gun_fired: HashSet<usize> = HashSet::new();
        let mut focus_targets: Vec<Axial> = melee_focus.keys().copied().collect();
        focus_targets.sort_by_key(|&e| sym_key(e, me));
        for &ft in &focus_targets {
            if hex_bombarded.contains(&ft) {
                continue;
            }
            let Some(ec) = g.cell(ft) else { continue };
            let Some(units) = foe_units.get(&ec) else { continue };
            let def_atk_sum: f64 = units.iter().map(|&k| tpl(w.units[k].kind).attack * melee_ratio(&w.units[k])).sum();
            if def_atk_sum < 8.0 {
                continue;
            }
            // 选够得着 ft、且自身射程内没有残血敌炮可点的火炮执行压制
            let pick = gun_ready
                .iter()
                .copied()
                .filter(|&gi| !gun_fired.contains(&gi))
                .filter(|&gi| {
                    let d = hex_distance(w.units[gi].pos, ft);
                    (2..=ARTILLERY.range).contains(&d)
                })
                .min_by_key(|&gi| {
                    let can_hit_foe_art = foe_hexes.iter().any(|&e| {
                        let d = hex_distance(w.units[gi].pos, e);
                        (2..=ARTILLERY.range).contains(&d)
                            && foe_units[&g.cell(e).unwrap()]
                                .iter()
                                .any(|&k| w.units[k].kind == UnitKind::Artillery)
                    });
                    (i32::from(can_hit_foe_art), hex_distance(w.units[gi].pos, ft))
                });
            if let Some(gi) = pick {
                let u = &w.units[gi];
                let my_atk = ARTILLERY.attack
                    * ranged_ratio(u)
                    * stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
                hex_bombarded.insert(ft);
                gun_fired.insert(gi);
                for &k in units {
                    let t = &w.units[k];
                    let shot = casualties(my_atk, tpl(t.kind).defense * melee_ratio(t)) * art_dmg_mult(t);
                    *remaining_hp.entry(k).or_insert(t.strength) -= shot * 0.90;
                }
                if u.bombard_target != Some(ft) {
                    orders.push(Order { unit: u.id.clone(), bombard: Some(ft), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
            }
        }

        // 确定火炮机动支援热点（大本营告急优先 -> 攻势突破锚点 -> 当前主交战中心）
        let hotspot: Option<Axial> = if let Some(&(th_p, _, th_d)) = home_threats.first() {
            if th_d <= 15 {
                Some(th_p)
            } else {
                offensive_anchor.or_else(|| foe_hexes.first().copied())
            }
        } else {
            offensive_anchor.or_else(|| {
                // 取离我方战线或炮群最近的活跃敌群热点
                foe_hexes
                    .iter()
                    .copied()
                    .min_by_key(|&e| (line_dist[g.cell(e).unwrap()], sym_key(e, me)))
            })
        };

        // 预生成围绕热点的紧凑蜂窝一格一炮阵位（防堆叠降攻、防敌反炮兵一炮双响！）
        let mut claimed_gun_hex: HashSet<Axial> = HashSet::new();
        for &gi in &gun_fired {
            claimed_gun_hex.insert(w.units[gi].pos);
        }

        // 3. 第二阶段：逐门精确核算边际杀伤收益开火，射程内无目标者向热点/预设位机动（零看戏！）
        for &gi in &gun_ready {
            if gun_fired.contains(&gi) {
                continue;
            }
            let u = &w.units[gi];
            let is_mobile = !self.core_guns.contains_key(&u.id) || self.offensive_mode;
            let assigned_post = self.core_guns.get(&u.id).copied();

            // 若在全军攻势下该炮远离主攻锚点（>12 格）且射程内无敌炮、无大本营威胁，则优先向主攻锚点集中 20 门火炮！
            let pull_to_hammer = if let Some(anc) = offensive_anchor {
                hex_distance(u.pos, anc) > ARTILLERY.range + 2
                    && home_threats.is_empty()
                    && !foe_hexes.iter().any(|&e| {
                        let dd = hex_distance(u.pos, e);
                        (2..=ARTILLERY.range).contains(&dd)
                            && (foe_units[&g.cell(e).unwrap()]
                                .iter()
                                .any(|&k| w.units[k].kind == UnitKind::Artillery)
                                || hex_distance(e, my_hq) <= 13)
                    })
            } else {
                false
            };

            let my_atk = ARTILLERY.attack
                * ranged_ratio(u)
                * stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));

            let mut best_target: Option<(f64, Axial)> = None;
            if !pull_to_hammer {
                for &e in &foe_hexes {
                    let dd = hex_distance(u.pos, e);
                    if !(2..=ARTILLERY.range).contains(&dd) {
                        continue;
                    }
                    let ec = g.cell(e).unwrap();
                    let units = &foe_units[&ec];
                    let mut total_dmg = 0.0;
                    let mut has_art = false;
                    let mut wounded_art_bonus = 0.0;
                    let mut kills = 0;

                    for &k in units {
                        let t = &w.units[k];
                        let rem = remaining_hp.get(&k).copied().unwrap_or(t.strength);
                        if rem <= 0.0 {
                            continue;
                        }
                        let shot = casualties(my_atk, tpl(t.kind).defense * melee_ratio(t)) * art_dmg_mult(t);
                        total_dmg += shot.min(rem / 0.90);
                        if shot * 0.90 >= rem {
                            kills += 1;
                        }
                        if t.kind == UnitKind::Artillery {
                            has_art = true;
                            // 残血敌炮防御跌破 10 后触发 0.38 超额斜率，集中点杀收益极高！
                            let wound_frac = (1.0 - rem / ARTILLERY.max_strength).clamp(0.0, 1.0);
                            wounded_art_bonus = f64::max(wounded_art_bonus, wound_frac * 18.0);
                        }
                    }
                    if total_dmg <= 0.0 {
                        continue;
                    }

                    let d_hq = hex_distance(e, my_hq);
                    let d_line = line_dist[ec];
                    let first_hit = !hex_bombarded.contains(&e);

                    let mut sc = total_dmg * if has_art { 4.2 } else { 1.0 }
                        + wounded_art_bonus
                        + (kills as f64) * if has_art { 26.0 } else { 8.5 };

                    if d_hq <= 14 {
                        sc += (16 - d_hq) as f64 * 9.5 + if first_hit { 22.0 } else { 0.0 };
                    }
                    if melee_focus.contains_key(&e) {
                        sc += if first_hit { 18.0 } else { 3.5 };
                    } else if d_line <= 2 {
                        sc += (3 - d_line) as f64 * 3.0 + if first_hit { 8.0 } else { 0.0 };
                    }
                    if let Some(anc) = offensive_anchor {
                        if hex_distance(e, anc) <= 5 {
                            sc += 4.5;
                        }
                    }

                    if best_target.is_none_or(|b| sc > b.0) {
                        best_target = Some((sc, e));
                    }
                }
            }

            if let Some((_, target)) = best_target {
                hex_bombarded.insert(target);
                claimed_gun_hex.insert(u.pos);
                for &k in &foe_units[&g.cell(target).unwrap()] {
                    let t = &w.units[k];
                    let shot = casualties(my_atk, tpl(t.kind).defense * melee_ratio(t)) * art_dmg_mult(t);
                    *remaining_hp.entry(k).or_insert(t.strength) -= shot * 0.90;
                }
                if u.bombard_target != Some(target) {
                    orders.push(Order { unit: u.id.clone(), bombard: Some(target), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
                continue;
            }

            // 射程内无目标！绝不白白发呆：
            // - 若有后方威胁且当前打不到，机动炮（及空闲核心炮）立即移至能覆盖大本营与威胁格的安全炮位；
            // - 若为机动预备炮（或处于全军攻势 / 核心炮在自己岗位上依然无任何目标而远方正激战），向交战热点后方 8 格黄金射击位机动！
            if let Some(hot) = hotspot {
                let core_idle_far = assigned_post.is_some_and(|p| u.pos == p && hex_distance(p, hot) > ARTILLERY.range + 3);
                if is_mobile || core_idle_far || !home_threats.is_empty() {
                    // 反炮兵“白嫖悬垂位（Free-Shot Overhang）”几何：
                    // 若热点附近有优势敌炮群且我方火炮尚未齐集，集结于敌炮射程外 1 格（min_egun_d >= 11），
                    // 同时优先挑选仍能白嫖轰击敌前排步兵（2..=10 格）的悬垂炮位！齐集后再同步压进 8~9 格集火点杀敌炮！
                    let hot_foe_guns: Vec<Axial> = known_foe_guns
                        .iter()
                        .copied()
                        .filter(|&gp| hex_distance(gp, hot) <= 12)
                        .collect();
                    let staged_own = all_guns
                        .iter()
                        .filter(|&&x| hex_distance(w.units[x].pos, hot) <= 12)
                        .count();
                    let staging_outside_guns = hot_foe_guns.len() >= 4 && staged_own * 4 < all_guns.len() * 3;
                    let desired_standoff = if staging_outside_guns {
                        ARTILLERY.range
                    } else {
                        ART_STANDOFF
                    };

                    let (hc, hr) = axial_to_offset(hot);
                    let target_c = (hc - fwd * (desired_standoff - 1)).clamp(2, w.cols - 3);
                    let mut best_gun_post: Option<(i32, Axial)> = None;
                    for dr in -7..=7 {
                        for dc in -3..=3 {
                            let cand = offset_to_axial(
                                (target_c + dc).clamp(1, w.cols - 2),
                                (hr + dr).clamp(1, w.rows - 2),
                            );
                            let Some(cc) = g.cell(cand) else { continue };
                            if foe_cnt[cc] > 0
                                || claimed_gun_hex.contains(&cand)
                                || (own_cnt[cc] > 0 && cand != u.pos)
                                || foe_hexes.iter().any(|&e| hex_distance(cand, e) <= 4)
                            {
                                continue;
                            }
                            let dh = hex_distance(cand, hot);
                            if staging_outside_guns {
                                let min_egun = hot_foe_guns
                                    .iter()
                                    .map(|&gp| hex_distance(cand, gp))
                                    .min()
                                    .unwrap_or(99);
                                if !(ARTILLERY.range + 1..=ARTILLERY.range + 3).contains(&min_egun) {
                                    continue;
                                }
                            } else if dh < desired_standoff - 1 || dh > desired_standoff + 1 {
                                continue;
                            }
                            let free_shot_b = if staging_outside_guns
                                && foe_hexes.iter().any(|&e| (2..=ARTILLERY.range).contains(&hex_distance(cand, e)))
                            {
                                -16
                            } else {
                                0
                            };
                            let exposed_side_pen = if hex_distance(cand, my_hq) > hex_distance(hot, my_hq) {
                                18
                            } else {
                                0
                            };
                            let cost = hex_distance(u.pos, cand) * 4
                                + (dh - desired_standoff).abs() * 6
                                + inf_dist[cc].min(12) * 3
                                + exposed_side_pen
                                + free_shot_b;
                            if best_gun_post.is_none_or(|b| cost < b.0) {
                                best_gun_post = Some((cost, cand));
                            }
                        }
                    }
                    if let Some((_, gp)) = best_gun_post {
                        claimed_gun_hex.insert(gp);
                        if u.pos == gp {
                            hold(orders, u);
                            self.last_dest.remove(&u.id);
                        } else {
                            self.go(w, me, g, foe_cnt, gi, gp, None, NavMode::Combat, orders);
                        }
                        continue;
                    }
                    self.go(w, me, g, foe_cnt, gi, hot, Some(desired_standoff), NavMode::Combat, orders);
                    continue;
                }
            }

            // 默认回归各自预设不堆叠炮位待命展开（享受 ×0.7 防炮加成）
            if let Some(post) = assigned_post {
                claimed_gun_hex.insert(post);
                if u.pos == post {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, me, g, foe_cnt, gi, post, None, NavMode::Combat, orders);
                }
            } else {
                let fallback_c = (self.art_col - fwd).clamp(2, w.cols - 3);
                let fallback = offset_to_axial(fallback_c, axial_to_offset(u.pos).1.clamp(2, w.rows - 3));
                if u.pos == fallback {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, me, g, foe_cnt, gi, fallback, None, NavMode::Combat, orders);
                }
            }
        }
        let _ = own_id_to_idx;
    }

    #[inline]
    fn issue_step(&mut self, orders: &mut Vec<Order>, u: &Unit, step: Axial) {
        if u.path.first() != Some(&step) || u.path.len() != 1 {
            orders.push(Order { unit: u.id.clone(), path: Some(vec![step]), ..Default::default() });
        }
        self.last_dest.remove(&u.id);
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn go(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        foe_cnt: &[i32],
        i: usize,
        goal: Axial,
        stop_at: Option<i32>,
        mode: NavMode,
        orders: &mut Vec<Order>,
    ) {
        self.go_opt(w, me, g, foe_cnt, i, goal, stop_at, mode, true, orders);
    }

    /// 零顿步战术寻路下令：保留正在迈出的半步进度（`move_progress > 0`），自动绕开敌方展开控制区（ZOC）泥潭与炮火覆盖带！
    #[allow(clippy::too_many_arguments)]
    fn go_opt(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        foe_cnt: &[i32],
        i: usize,
        goal: Axial,
        stop_at: Option<i32>,
        mode: NavMode,
        update_cache: bool,
        orders: &mut Vec<Order>,
    ) {
        let u = &w.units[i];
        if u.pos == goal {
            hold(orders, u);
            return;
        }
        if let Some(k) = stop_at {
            if hex_distance(u.pos, goal) <= k {
                hold(orders, u);
                return;
            }
        }
        if update_cache {
            if let Some(&(d, t, prev_mode)) = self.last_dest.get(&u.id) {
                let blocked = u.path.iter().take(2).any(|&a| g.cell(a).is_some_and(|c| foe_cnt[c] > 0));
                if d == goal && prev_mode == mode && !u.path.is_empty() && !blocked && w.tick - t < 4 {
                    return;
                }
            }
        }

        // 保留已积累的行军进度，防止改道重置 move_progress 造成“原地踏步”
        let preserve_step = if u.move_progress > 0 && !u.path.is_empty() {
            let s0 = u.path[0];
            let s0_free = g.cell(s0).is_some_and(|c| foe_cnt[c] == 0);
            if s0_free
                && hex_distance(s0, goal) <= hex_distance(u.pos, goal)
                && stop_at.is_none_or(|k| hex_distance(s0, goal) >= k)
            {
                Some(s0)
            } else {
                None
            }
        } else {
            None
        };

        let start = preserve_step.unwrap_or(u.pos);
        let (mut path, reached_goal) = if start == goal {
            (Vec::new(), true)
        } else {
            self.nav.find_path(g, foe_cnt, start, goal, mode, me)
        };
        if let Some(s0) = preserve_step {
            path.insert(0, s0);
        }

        if let Some(k) = stop_at {
            if reached_goal {
                path.truncate(path.len().saturating_sub(k as usize));
            } else if let Some(p) = path.iter().position(|&a| hex_distance(a, goal) <= k) {
                path.truncate(p + 1);
            }
        }
        if let Some(p) = path.iter().position(|&a| g.cell(a).is_some_and(|c| foe_cnt[c] > 0)) {
            path.truncate(p);
        }
        if update_cache {
            self.last_dest.insert(u.id.clone(), (goal, w.tick, mode));
        }
        if path.is_empty() {
            hold(orders, u);
        } else if u.path != path {
            orders.push(Order { unit: u.id.clone(), path: Some(path), ..Default::default() });
        }
    }
}

// ================================================================
// 模块 1：最小费用增广路二分图最优匹配（Successive Shortest Augmenting Path）
// ================================================================

/// 求解 `n_workers` 个单位分配到 `n_slots` 个槽位的全局最小总代价匹配。
/// 返回 `Vec<Option<usize>>`（长度为 `n_workers`，值为分到的槽位下标）。
fn min_cost_assign(
    n_workers: usize,
    n_slots: usize,
    mut cost_fn: impl FnMut(usize, usize) -> i64,
) -> Vec<Option<usize>> {
    if n_workers == 0 || n_slots == 0 {
        return vec![None; n_workers];
    }
    // 当工人多于槽位时，转置矩阵使左部行数 <= 右部列数，应用经典 O(N^2 * M) Hungarian / Potentials 算法
    let transposed = n_workers > n_slots;
    let (rows, cols) = if transposed {
        (n_slots, n_workers)
    } else {
        (n_workers, n_slots)
    };

    let mut mat = vec![0i64; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            mat[r * cols + c] = if transposed { cost_fn(c, r) } else { cost_fn(r, c) };
        }
    }

    // 1-indexed Kuhn-Munkres / Jonker-Volgenant 最短增广路（极其紧凑，70×120 仅需 ~0.12 ms）
    let mut u = vec![0i64; rows + 1];
    let mut v = vec![0i64; cols + 1];
    let mut p = vec![0usize; cols + 1];
    let mut way = vec![0usize; cols + 1];
    let inf_cost: i64 = i64::MAX / 4;

    for i in 1..=rows {
        p[0] = i;
        let mut j0 = 0usize;
        let mut minv = vec![inf_cost; cols + 1];
        let mut used = vec![false; cols + 1];
        loop {
            used[j0] = true;
            let i0 = p[j0];
            let mut delta = inf_cost;
            let mut j1 = 0usize;
            let row_off = (i0 - 1) * cols;
            for j in 1..=cols {
                if !used[j] {
                    let cur = mat[row_off + (j - 1)] - u[i0] - v[j];
                    if cur < minv[j] {
                        minv[j] = cur;
                        way[j] = j0;
                    }
                    if minv[j] < delta {
                        delta = minv[j];
                        j1 = j;
                    }
                }
            }
            for j in 0..=cols {
                if used[j] {
                    u[p[j]] += delta;
                    v[j] -= delta;
                } else {
                    minv[j] -= delta;
                }
            }
            j0 = j1;
            if p[j0] == 0 {
                break;
            }
        }
        loop {
            let j1 = way[j0];
            p[j0] = p[j1];
            j0 = j1;
            if j0 == 0 {
                break;
            }
        }
    }

    let mut out = vec![None; n_workers];
    for j in 1..=cols {
        let i = p[j];
        if i > 0 {
            if transposed {
                out[j - 1] = Some(i - 1);
            } else {
                out[i - 1] = Some(j - 1);
            }
        }
    }
    out
}

// ================================================================
// 模块 2：控制区（ZOC）、直射减速与敌炮威胁感知 A* 战术寻路器
// ================================================================

#[derive(Default)]
struct TacticalNav {
    cols: i32,
    rows: i32,
    positions: Vec<Axial>,
    neighbors: Vec<[Option<usize>; 6]>,
    foe_zoc: Vec<bool>,
    foe_slow_fire: Vec<u8>,
    foe_gun_cov: Vec<u8>,
    foe_adj: Vec<u8>,
    own_crowd: Vec<i32>,
    expansion_limit: usize,
    g: Vec<i32>,
    from: Vec<i32>,
    stamp: Vec<u32>,
    epoch: u32,
}

impl TacticalNav {
    #[allow(clippy::too_many_arguments)]
    fn begin_turn(
        &mut self,
        w: &World,
        _me: Faction,
        grid: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        known_foe_guns: &[Axial],
        expansion_limit: usize,
    ) {
        self.expansion_limit = expansion_limit;
        let n = own_cnt.len();
        if self.positions.len() != n || self.cols != grid.cols || self.rows != grid.rows {
            self.cols = grid.cols;
            self.rows = grid.rows;
            self.positions = (0..n as i32)
                .map(|c| offset_to_axial(c % grid.cols, c / grid.cols))
                .collect();
            self.neighbors = self
                .positions
                .iter()
                .map(|a| a.neighbors().map(|b| grid.cell(b)))
                .collect();
            self.foe_zoc.resize(n, false);
            self.foe_slow_fire.resize(n, 0);
            self.foe_gun_cov.resize(n, 0);
            self.foe_adj.resize(n, 0);
            self.own_crowd.resize(n, 0);
            self.g.resize(n, 0);
            self.from.resize(n, -1);
            self.stamp.resize(n, 0);
        }

        self.foe_zoc.fill(false);
        self.foe_slow_fire.fill(0);
        self.foe_gun_cov.fill(0);
        self.foe_adj.fill(0);
        self.own_crowd.copy_from_slice(own_cnt);

        for (c, &cnt) in foe_cnt.iter().enumerate() {
            if cnt > 0 {
                for &nb in self.neighbors[c].iter().flatten() {
                    self.foe_adj[nb] = self.foe_adj[nb].saturating_add(1);
                }
            }
        }

        // 精确标注敌展开步兵 1 格控制区（ZOC）与 2 格减速直射带
        for u in w.units.iter() {
            if u.strength <= 0.0 || u.faction == _me {
                continue;
            }
            if u.kind == UnitKind::Infantry && (u.deployed() || u.entrench >= 4) {
                if let Some(uc) = grid.cell(u.pos) {
                    for &nb in self.neighbors[uc].iter().flatten() {
                        self.foe_zoc[nb] = true;
                        self.foe_slow_fire[nb] = self.foe_slow_fire[nb].saturating_add(1);
                        for &nb2 in self.neighbors[nb].iter().flatten() {
                            if hex_distance(u.pos, self.positions[nb2]) == 2 {
                                self.foe_slow_fire[nb2] = self.foe_slow_fire[nb2].saturating_add(1);
                            }
                        }
                    }
                }
            }
        }

        // 标注已知敌方火炮 2..=10 格覆盖密度
        for &gp in known_foe_guns {
            for dq in -ARTILLERY.range..=ARTILLERY.range {
                let lo = (-ARTILLERY.range).max(-dq - ARTILLERY.range);
                let hi = ARTILLERY.range.min(-dq + ARTILLERY.range);
                for dr in lo..=hi {
                    let p = Axial { q: gp.q + dq, r: gp.r + dr };
                    let d = hex_distance(gp, p);
                    if (2..=ARTILLERY.range).contains(&d) {
                        if let Some(c) = grid.cell(p) {
                            self.foe_gun_cov[c] = self.foe_gun_cov[c].saturating_add(1);
                        }
                    }
                }
            }
        }
    }

    fn find_path(
        &mut self,
        grid: &Grid,
        foe_cnt: &[i32],
        start: Axial,
        goal: Axial,
        mode: NavMode,
        me: Faction,
    ) -> (Vec<Axial>, bool) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.stamp.fill(0);
            self.epoch = 1;
        }
        let (Some(sc), Some(gc)) = (grid.cell(start), grid.cell(goal)) else {
            return (Vec::new(), false);
        };
        let n = self.positions.len();
        let flip = me == Faction::Red;
        let tie = |c: usize| if flip { n - 1 - c } else { c };
        let rot = if flip { 3 } else { 0 };

        let mut open = BinaryHeap::new();
        self.stamp[sc] = self.epoch;
        self.g[sc] = 0;
        self.from[sc] = -1;
        let start_dist = hex_distance(start, goal);
        open.push(Reverse((start_dist * 20, 0i32, tie(sc), sc)));
        let mut expanded = 0usize;
        let mut frontier = (start_dist, 0i32, sc);
        let mut end = None;

        while let Some(Reverse((est, gcost, _, c))) = open.pop() {
            if c == gc {
                end = Some(gc);
                break;
            }
            if gcost > self.g[c] {
                continue;
            }
            expanded += 1;
            frontier = frontier.min(((est - gcost) / 20, gcost, c));
            if expanded > self.expansion_limit {
                end = Some(frontier.2);
                break;
            }

            let in_zoc_here = self.foe_zoc[c];
            for k in 0..6 {
                let Some(bc) = self.neighbors[c][(k + rot) % 6] else {
                    continue;
                };
                if foe_cnt[bc] > 0 && bc != gc {
                    continue;
                }
                // 基础步进代价 = 20（对应步兵正常 2.0 回合/格）；控制区 -> 控制区翻倍至 40（挨减速直射或炮击压制时高达 60 = 6.0 回合/格！）
                let slowed = self.foe_slow_fire[c] > 0 || self.foe_gun_cov[c] > 0;
                let zoc_mult = if in_zoc_here && self.foe_zoc[bc] { 2 } else { 1 };
                let mut step_c = (if slowed { 30 } else { 20 }) * zoc_mult;

                match mode {
                    NavMode::Combat => {
                        step_c += self.own_crowd[bc] * 5 + (self.foe_adj[bc] as i32) * 7 + (self.foe_gun_cov[bc] as i32) * 3;
                    }
                    NavMode::Stealth => {
                        step_c += self.own_crowd[bc] * 4
                            + (self.foe_adj[bc] as i32) * 95
                            + (self.foe_slow_fire[bc] as i32) * 35
                            + (self.foe_gun_cov[bc] as i32) * 28;
                    }
                }

                let ng = gcost + step_c;
                if self.stamp[bc] != self.epoch || ng < self.g[bc] {
                    self.stamp[bc] = self.epoch;
                    self.g[bc] = ng;
                    self.from[bc] = c as i32;
                    let h = hex_distance(self.positions[bc], goal) * 20;
                    open.push(Reverse((ng + h, ng, tie(bc), bc)));
                }
            }
        }

        let Some(end) = end else {
            return (Vec::new(), false);
        };
        let mut path = Vec::new();
        let mut cur = end as i32;
        while cur >= 0 && cur as usize != sc {
            path.push(self.positions[cur as usize]);
            cur = self.from[cur as usize];
        }
        path.reverse();
        (path, end == gc)
    }
}

// ================================================================
// 模块 3：前瞻模拟（Rollout Simulator）辅助评估与敌我快速响应模型
// ================================================================

fn dummy_anchor_unit(id: &str, faction: Faction, pos: Axial) -> Unit {
    Unit {
        id: id.to_string(),
        name: id.to_string(),
        faction,
        kind: UnitKind::Infantry,
        pos,
        strength: 100.0,
        morale: 100.0,
        path: Vec::new(),
        bombard_target: None,
        move_progress: 0,
        move_required: 0,
        attack_penalty: 1.0,
        entrench: 0,
        dug_ticks: 0,
        still: DEPLOY_TICKS,
    }
}

/// 对推演后的局面打分（综合步兵净兵力、火炮高权重存活、击杀奖励、大本营控制、展开控制区、同格扎堆风险及合围逼近势能）
fn evaluate_sim_world(units: &[Unit], me: Faction, cols: i32, rows: i32, anchor: Option<Axial>) -> f64 {
    let my_hq = headquarters(cols, rows, me);
    let foe_hq = headquarters(cols, rows, me.enemy());

    let mut score = 0.0f64;
    let mut own_hex_cnt: HashMap<Axial, i32> = HashMap::new();
    let mut foe_positions: Vec<Axial> = Vec::new();

    for u in units {
        if u.strength <= 0.0 || u.id.starts_with("__sim") {
            continue;
        }
        if u.faction == me {
            *own_hex_cnt.entry(u.pos).or_insert(0) += 1;
            let unit_val = match u.kind {
                UnitKind::Infantry => u.strength * 1.0 + 38.0,
                UnitKind::Artillery => u.strength * 6.8 + 145.0,
            };
            score += unit_val;
            if u.pos == foe_hq {
                score += 650.0;
            }
            if u.deployed() && u.kind == UnitKind::Infantry {
                score += 2.2;
            }
            if let Some(anc) = anchor {
                if u.kind == UnitKind::Infantry {
                    let da = hex_distance(u.pos, anc);
                    if da <= 8 {
                        score += (9 - da) as f64 * 0.55;
                    }
                }
            }
        } else {
            foe_positions.push(u.pos);
            let foe_val = match u.kind {
                UnitKind::Infantry => u.strength * 1.05 + 42.0,
                UnitKind::Artillery => u.strength * 7.0 + 150.0,
            };
            score -= foe_val;
            if u.pos == my_hq {
                score -= 1200.0;
            } else {
                let d_hq = hex_distance(u.pos, my_hq);
                if d_hq <= 6 {
                    score -= (7 - d_hq) as f64 * 25.0;
                }
            }
        }
    }

    // 惩罚交战区过度同格堆叠（吃炮兵全额溅射且掉攻击力），奖励对敌格的多向包抄夹击！
    for (&pos, &cnt) in &own_hex_cnt {
        if cnt >= 2 && pos != my_hq {
            score -= ((cnt - 1) as f64) * 7.5;
        }
    }
    for &ep in &foe_positions {
        let mut adj_dirs = 0;
        for nb in ep.neighbors() {
            if own_hex_cnt.get(&nb).copied().unwrap_or(0) > 0 {
                adj_dirs += 1;
            }
        }
        if adj_dirs >= 2 {
            score += ((adj_dirs - 1) as f64) * 5.0;
        }
    }
    score
}

/// 推演内部的快速火炮集火器（供模拟步中己方火炮自动挑选高价值敌炮/近战压制格）
fn sim_quick_artillery_orders(sim: &World, side: Faction) -> Vec<Order> {
    let mut orders = Vec::new();
    let mut foe_by_pos: HashMap<Axial, (usize, bool, f64)> = HashMap::new(); // (count, has_art, min_hp)
    for u in &sim.units {
        if u.strength <= 0.0 || u.faction == side || u.id.starts_with("__sim") {
            continue;
        }
        let e = foe_by_pos.entry(u.pos).or_insert((0, false, 999.0));
        e.0 += 1;
        if u.kind == UnitKind::Artillery {
            e.1 = true;
        }
        if u.strength < e.2 {
            e.2 = u.strength;
        }
    }
    if foe_by_pos.is_empty() {
        return orders;
    }

    for u in &sim.units {
        if u.strength <= 0.0 || u.faction != side || u.kind != UnitKind::Artillery || u.id.starts_with("__sim") {
            continue;
        }
        // 贴脸后撤
        let close_inf = sim.units.iter().any(|e| {
            e.strength > 0.0
                && e.faction != side
                && e.kind == UnitKind::Infantry
                && hex_distance(e.pos, u.pos) <= 2
        });
        if close_inf {
            if let Some(back) = neighbors_for(u.pos, side).into_iter().find(|&nb| {
                let (c, r) = axial_to_offset(nb);
                c >= 0
                    && r >= 0
                    && c < sim.cols
                    && r < sim.rows
                    && !foe_by_pos.contains_key(&nb)
                    && foe_by_pos.keys().all(|&ep| hex_distance(nb, ep) >= 2)
            }) {
                orders.push(Order { unit: u.id.clone(), path: Some(vec![back]), ..Default::default() });
                continue;
            }
        }
        let best = foe_by_pos
            .iter()
            .filter(|&(&ep, _)| {
                let d = hex_distance(u.pos, ep);
                (2..=ARTILLERY.range).contains(&d)
            })
            .max_by(|&(&pa, &(ca, aa, ha)), &(&pb, &(cb, ab, hb))| {
                let sa = (if aa { 80.0 } else { 0.0 }) + (ca as f64) * 14.0 - ha * 0.15;
                let sb = (if ab { 80.0 } else { 0.0 }) + (cb as f64) * 14.0 - hb * 0.15;
                sa.total_cmp(&sb).then_with(|| sym_key(pa, side).cmp(&sym_key(pb, side)))
            })
            .map(|(&ep, _)| ep);
        if let Some(tgt) = best {
            if u.bombard_target != Some(tgt) {
                orders.push(Order { unit: u.id.clone(), bombard: Some(tgt), ..Default::default() });
            }
        }
    }
    orders
}

/// 推演内部的敌方理性响应模型（模拟敌方火炮反击、深壕敌军固守射击、无壕优势敌军反扑夹击）
fn predict_enemy_orders(sim: &World, foe: Faction) -> Vec<Order> {
    let mut orders = sim_quick_artillery_orders(sim, foe);
    let me = foe.enemy();
    let foe_hq = headquarters(sim.cols, sim.rows, foe);

    let mut my_hexes: HashMap<Axial, (usize, bool, f64)> = HashMap::new();
    for u in &sim.units {
        if u.strength <= 0.0 || u.faction != me || u.id.starts_with("__sim") {
            continue;
        }
        let e = my_hexes.entry(u.pos).or_insert((0, false, 0.0));
        e.0 += 1;
        if u.kind == UnitKind::Artillery {
            e.1 = true;
        }
        e.2 = f64::max(e.2, u.strength);
    }

    for u in &sim.units {
        if u.strength <= 0.0 || u.faction != foe || u.kind != UnitKind::Infantry || u.id.starts_with("__sim") {
            continue;
        }
        // 大本营或深壕守军（entrench >= 45）：除非相邻有我方火炮或极残血单兵，否则据壕固守保持展开！
        let adj_prey = u
            .pos
            .neighbors()
            .into_iter()
            .filter_map(|nb| my_hexes.get(&nb).map(|info| (nb, *info)))
            .max_by_key(|&(_, (_, is_art, max_hp))| {
                (if is_art { 200 } else { 0 }) - (max_hp as i32)
            });

        if let Some((prey_pos, (_, is_art, max_hp))) = adj_prey {
            let dig_hold = u.pos == foe_hq || (u.entrench >= 45 && !is_art && max_hp > 38.0);
            if !dig_hold && (is_art || max_hp < u.strength * 0.85 || u.entrench < 15) {
                orders.push(Order { unit: u.id.clone(), path: Some(vec![prey_pos]), ..Default::default() });
            } else if !u.path.is_empty() {
                orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
            }
        } else if u.entrench < 12 && u.pos != foe_hq {
            // 未挖深壕的机动敌步兵在 2..=4 格内发现我方暴露火炮或部队时，模拟其继续逼近冲击（提前预判敌军冲锋！）
            if let Some((&near_my, _)) = my_hexes
                .iter()
                .filter(|&(&mp, _)| (2..=4).contains(&hex_distance(u.pos, mp)))
                .min_by_key(|&(&mp, &(_, is_art, _))| {
                    hex_distance(u.pos, mp) * 4 - if is_art { 6 } else { 0 }
                })
            {
                orders.push(Order { unit: u.id.clone(), move_to: Some(near_my), ..Default::default() });
            }
        }
    }
    orders
}

/// 推演后续回合中我方步兵的持续衔接动作（贴敌后自动合围冲锋）
fn sim_followup_infantry_orders(
    sim: &World,
    me: Faction,
    posture: TacticalPosture,
    primary_anchor: Axial,
    secondary_anchor: Axial,
) -> Vec<Order> {
    if matches!(posture, TacticalPosture::ZocHoldCounter | TacticalPosture::CounterBatteryStand) {
        return Vec::new();
    }
    let anchor = if posture == TacticalPosture::EnvelopSecondary {
        secondary_anchor
    } else {
        primary_anchor
    };
    let mut foe_set: HashSet<Axial> = HashSet::new();
    for u in &sim.units {
        if u.strength > 0.0 && u.faction != me && !u.id.starts_with("__sim") {
            foe_set.insert(u.pos);
        }
    }
    let mut out = Vec::new();
    for u in &sim.units {
        if u.strength <= 0.0 || u.faction != me || u.kind != UnitKind::Infantry || u.id.starts_with("__sim") {
            continue;
        }
        if !u.path.is_empty() {
            continue;
        }
        if let Some(adj_e) = u
            .pos
            .neighbors()
            .into_iter()
            .filter(|nb| foe_set.contains(nb))
            .min_by_key(|&nb| (hex_distance(nb, anchor), sym_key(nb, me)))
        {
            out.push(Order { unit: u.id.clone(), path: Some(vec![adj_e]), ..Default::default() });
        }
    }
    out
}

fn bfs(g: &Grid, sources: impl Iterator<Item = Axial>) -> Vec<i32> {
    let mut dist = vec![i32::MAX; (g.cols * g.rows) as usize];
    let mut queue = VecDeque::new();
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

#[inline]
fn hold(orders: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
    }
}

#[cfg(test)]
mod selfplay_lab {
    use crate::arena::{brain_by_id, fogged_world, vision_mask};
    use crate::engine::*;
    use std::time::Instant;

    #[test]
    fn check_metrics_and_selfplay() {
        let mut worst_ms = 0.0f64;
        let mut total_ms = 0.0f64;
        let mut total_calls = 0usize;
        let mut sum_vis = 0.0f64;
        let mut sum_idle_ratio = 0.0f64;
        let mut samples = 0usize;

        for foe in ["lab-gemini", "lab-claude", "lab-hermes", "hard"] {
            for s in 0..2 {
                let mut w = World::new_scaled_seeded(
                    GameMode::Ext,
                    Doctrine::Spearhead,
                    Doctrine::Spearhead,
                    100,
                    1000 + s,
                    7 * s + 3,
                );
                w.ai_external = true;
                let mut b = brain_by_id("lab-gemini").unwrap();
                let mut r = brain_by_id(foe).unwrap();
                while w.winner.is_none() && w.tick < 2000 {
                    let mut fb = fogged_world(&w, Faction::Blue, 11 + s);
                    let t0 = Instant::now();
                    let ob = b.plan(&mut fb, Faction::Blue);
                    let dt = t0.elapsed().as_secs_f64() * 1000.0;
                    if dt > worst_ms {
                        worst_ms = dt;
                    }
                    total_ms += dt;
                    total_calls += 1;

                    let mut fr = fogged_world(&w, Faction::Red, 29 + s);
                    let or = r.plan(&mut fr, Faction::Red);
                    w.apply_orders(Faction::Blue, &ob);
                    w.apply_orders(Faction::Red, &or);
                    w.advance();

                    if w.tick % 25 == 0 {
                        let seen = vision_mask(
                            w.cols,
                            w.rows,
                            w.units.iter().filter(|u| u.faction == Faction::Blue).map(|u| u.pos),
                            VISION_RANGE,
                        );
                        let vis = 100.0 * seen.iter().filter(|&&x| x).count() as f64 / seen.len().max(1) as f64;
                        let foes: Vec<Axial> = w.units.iter().filter(|u| u.faction == Faction::Red).map(|u| u.pos).collect();
                        let blue_n = w.units.iter().filter(|u| u.faction == Faction::Blue).count().max(1);
                        // "看戏"定义：不在移动、不在开炮、12 格内无敌军、且不是展开的前线控制区/侦察哨/大本营驻防
                        let my_hq = headquarters(w.cols, w.rows, Faction::Blue);
                        let idle = w
                            .units
                            .iter()
                            .filter(|u| {
                                u.faction == Faction::Blue
                                    && u.path.is_empty()
                                    && u.bombard_target.is_none()
                                    && hex_distance(u.pos, my_hq) > 5
                                    && foes.iter().map(|&p| hex_distance(p, u.pos)).min().unwrap_or(99) > 14
                            })
                            .count();
                        sum_vis += vis;
                        sum_idle_ratio += (idle as f64) / (blue_n as f64) * 100.0;
                        samples += 1;
                    }
                }
                let b_left = w.units.iter().filter(|u| u.faction == Faction::Blue).count();
                let r_left = w.units.iter().filter(|u| u.faction == Faction::Red).count();
                println!(
                    "lab-gemini vs {} seed={}: tick={} winner={:?} left=({}, {}) reason={}",
                    foe, s, w.tick, w.winner, b_left, r_left, w.win_reason
                );
            }
        }
        println!(
            "METRICS: avg_ms={:.2}ms, worst_single_tick_ms={:.2}ms, avg_vision={:.1}%, avg_unengaged_stationary={:.1}%",
            total_ms / (total_calls.max(1) as f64),
            worst_ms,
            sum_vis / (samples.max(1) as f64),
            sum_idle_ratio / (samples.max(1) as f64)
        );
    }
}
