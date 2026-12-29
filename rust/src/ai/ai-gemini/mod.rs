//! AI 擂台选手「Gemini」（id: `ai-gemini`，旧名 `lab-gemini`）—— 第三轮新规决胜版（V3.1）。
//!
//! 核心架构：「全幅零盲区雷达网 + 步炮一体斜行重锤 + 耦合压制精确近战 + 局部引擎克隆 6 回合推演 + 弹性反包围与比例反偷家」
//! 1. 严格适配新近战规则（逐连结算 + 反击均摊 + 1.37 进攻代价 + 钢铁雄心式先手压制）：
//!    - 逐连精确仿真引擎近战公式（计入本回合远程炮击先行扣血、削壕、压制减半反击与来袭方向 120° 工事盲区）；
//!    - 严禁劣势单挑硬冲：正面接敌未凑齐多面夹击或炮火压制前就地展开控制区（ZOC）与二线 2 格免费减速直射弧；
//!    - 最小过杀子集突击（Precision Minimum-Overkill）：斩杀残血敌格时仅派必要数量连队进占，避免 4~5 连同格扎堆吃炮火全额溅射；
//!    - 钢铁雄心式先手钉死、侧翼护航钉死（Flank-Pin）与动量保持：贴近敌炮或护炮/护家紧急目标时主动发起近战打断敌行军进度并钉死敌军；
//!    - 6 回合局部 `World` 克隆前瞻推演（Micro-Rollout）：对边界交换比与先手钉死方案克隆真实引擎（注入 `attacking` 先手态与 6 向工事）推演 6 回合，识破诱敌深入陷阱并把握破阵良机。
//! 2. 步炮一体双阶段耦合与中场护炮（Coupled Counter-Battery, Melee Suppression & Anti-Dive Kiting）：
//!    - 火炮自走寻位：利用敌炮威胁场（含迷雾边缘火炮记忆）抢占“射程悬垂白嫖位”，集中优势炮群时同步压进逐门点杀敌炮；
//!    - 步炮同回合耦合：先锁定残血敌炮集火歼灭（严控 0.91 浮动下限不浪费过杀火力），同时为本回合步兵多路围攻目标精准分配 1 门压制炮（触发守军反击减半），再结算步兵突击；
//!    - 防突脸猎炮：任何敌步兵逼近我方任意火炮 5 格内立即触发最高级护炮拦截槽位；敌步兵进至 2 格（或无掩护 3 格）时火炮无条件提前后撤一步，杜绝被贴脸近战永久钉死。
//! 3. 斜行序列破阵（Oblique Flank Roll-Up）：
//!    - 自动识别敌阵薄弱翼尖、孤立突出部与火炮盲区作为主攻锚点，引导全军主力与 20 门火炮形成局部 4:1 合围，并优先绕向敌工事背面 0 减伤盲区逐格卷击。
//! 4. 针对真人战术的全方位反制：
//!    - 防三面合围：接敌前实时监测局部兵力比，孤立承压连在被近战钉死前弹性后撤一步，诱敌深入我方控制区与炮火杀伤带；
//!    - 防偷大本营（96 回合）：侧后哨贴 `depth+3` 触达地图底边 `col 0` 彻底封死极边绕后盲区，潜入敌情全程追踪并派兵清盲区；大本营 2 连深壕 + 外环控制区盾墙防炮溅射，遇占领立即多向围轰夺回；
//!    - 防佯攻牵制：按入侵兵力严格比例就近调拨拦截与后卫火炮，绝不被小股佯攻调动主力；全局 Kuhn-Munkres 最小费用匹配带驻位滞回，彻底杜绝摇摆顿步与后方看戏。
//! 5. 100% 确定性与极致性能：全平坦数组与 `BTreeMap`/`BTreeSet` 确定性序，180° 红蓝严格镜像对称，100v100 平均耗时 ~1.5–3.0 ms/回合。

use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

pub const ID: &str = "ai-gemini";
/// 写这个 AI 的模型。
pub const MODEL: &str = "Gemini 4 Carbon";
pub const NAME: &str = "ai-gemini（Gemini 4 Carbon）";

/// 战术视野外敌情保留回合数（中场机动目标）。
const TAC_MEMORY_TICKS: i32 = 52;
/// 己方半场/两翼走廊潜入敌情保留回合数（防止敌偷家小队躲在视野盲区集结被遗忘）。
const REAR_MEMORY_TICKS: i32 = 175;
/// 迷雾边缘敌方火炮记忆保留回合数（防止在 10 格视野边缘反复误入敌炮阵）。
const GUN_FOG_TICKS: i32 = 34;
/// 局部前瞻推演步数、裁剪半径与局部参战单位上限（纯确定性门槛，消除墙钟抖动）。
const MICRO_ROLLOUT_TICKS: usize = 6;
const MICRO_ROLLOUT_RADIUS: i32 = 11;
const ROLLOUT_MAX_UNITS: usize = 90;

#[derive(Clone, Copy)]
struct Contact {
    cell: usize,
    kind: UnitKind,
    strength: f64,
    tick: i32,
    rear_intruder: bool,
}

#[derive(Default)]
struct Board {
    cols: i32,
    rows: i32,
    positions: Vec<Axial>,
    neighbors: Vec<[Option<usize>; 6]>,
    depth: Vec<i32>,
    row: Vec<i32>,
    home: usize,
    objective: usize,
    blue: bool,
}

impl Board {
    fn new(w: &World, me: Faction) -> Self {
        let mut board = Self {
            cols: w.cols,
            rows: w.rows,
            blue: me == Faction::Blue,
            positions: w.tiles.iter().map(|t| t.pos).collect(),
            ..Self::default()
        };
        board.home = board.cell(headquarters(w.cols, w.rows, me)).unwrap();
        board.objective = board
            .cell(headquarters(w.cols, w.rows, me.enemy()))
            .unwrap();
        for &p in &board.positions {
            let (c, r) = axial_to_offset(p);
            board
                .neighbors
                .push(neighbors_for(p, me).map(|n| board.cell(n)));
            board.depth.push(if me == Faction::Blue {
                c
            } else {
                w.cols - 1 - c
            });
            board.row.push(if me == Faction::Blue {
                r
            } else {
                w.rows - 1 - r
            });
        }
        board
    }

    #[inline]
    fn cell(&self, p: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(p);
        (c >= 0 && c < self.cols && r >= 0 && r < self.rows).then_some((r * self.cols + c) as usize)
    }

    #[inline]
    fn at(&self, depth: i32, row: i32) -> usize {
        let c = depth.clamp(0, self.cols - 1);
        let r = row.clamp(0, self.rows - 1);
        if self.blue {
            (r * self.cols + c) as usize
        } else {
            ((self.rows - 1 - r) * self.cols + self.cols - 1 - c) as usize
        }
    }

    #[inline]
    fn distance(&self, a: usize, b: usize) -> i32 {
        hex_distance(self.positions[a], self.positions[b])
    }

    #[inline]
    fn disk(&self, c: usize, radius: i32, mut visit: impl FnMut(usize, i32)) {
        let p = self.positions[c];
        for dq in -radius..=radius {
            for dr in (-radius).max(-radius - dq)..=radius.min(radius - dq) {
                if let Some(n) = self.cell(Axial {
                    q: p.q + dq,
                    r: p.r + dr,
                }) {
                    visit(n, dq.abs().max(dr.abs()).max((dq + dr).abs()));
                }
            }
        }
    }
}

#[derive(Default, Clone)]
struct Cell {
    friends: i32,
    own_inf: i32,
    own_guns: i32,
    foes: Vec<usize>,
    foe_combat_cnt: i32,
    enemy_transports: i32,
    enemy_inf: f64,
    enemy_guns: f64,
    enemy_near: f64,
    foe_inf_d2: bool,
    foe_inf_d3: bool,
    shell: f64,
    own_shell: f64,
    cover: f64,
    near_own_gun: i32,
    foe_zoc: bool,
    foe_slow: u8,
    seen: bool,
    claimed: i32,
}

struct Front<'a> {
    w: &'a World,
    me: Faction,
    board: &'a Board,
    known_dug: &'a [[i32; 6]],
    cells: Vec<Cell>,
    location: Vec<usize>,
    infantry: Vec<usize>,
    cavalry: Vec<usize>,
    guns: Vec<usize>,
    own_transports: Vec<usize>,
    hostile: Vec<usize>,
    damage: Vec<f64>,
    shot_count: Vec<u16>,
    order: Vec<Option<usize>>,
    priority: Vec<f64>,
    path_budget: usize,
    search_cost: Vec<i32>,
    search_parent: Vec<usize>,
    search_stamp: Vec<u32>,
    search_id: u32,
}

#[derive(Clone, Copy)]
struct Slot {
    cell: usize,
    target: usize,
    value: f64,
}

#[inline]
fn move_one(out: &mut Vec<Order>, u: &Unit, next: Axial) {
    if u.path.first() != Some(&next) || u.path.len() != 1 || u.bombard_target.is_some() {
        out.push(Order {
            unit: u.id.clone(),
            path: Some(vec![next]),
            ..Order::default()
        });
    }
}

#[inline]
fn hold(out: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        out.push(Order {
            unit: u.id.clone(),
            hold: true,
            ..Order::default()
        });
    }
}

#[inline]
fn damage(atk: f64, def: f64) -> f64 {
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
    (u.strength / tpl(u.kind).max_strength).max(0.25)
}

#[inline]
fn ranged_ratio(u: &Unit) -> f64 {
    (u.strength / tpl(u.kind).max_strength).max(0.30)
}

#[inline]
fn supply_mult(u: &Unit) -> f64 {
    supply_factor(u.supply, tpl(u.kind).max_supply)
}

#[inline]
fn can_melee(w: &World, u: &Unit) -> bool {
    is_combat(u.kind)
        && !w.is_routing(&u.id)
        && u.morale >= org_max(u.kind) * ORG_ATTACK_MIN_FRAC
}

#[inline]
fn dir_trench(u: &Unit, dug: &[i32; 6], from: Axial) -> i32 {
    if u.entrench > 0 {
        hex_dir_toward(u.pos, from).map_or(u.entrench, |d| trench_from(dug, d))
    } else {
        0
    }
}

impl<'a> Front<'a> {
    fn new(
        w: &'a World,
        me: Faction,
        board: &'a Board,
        known_dug: &'a [[i32; 6]],
        contacts: &BTreeMap<String, Contact>,
    ) -> Self {
        let n = board.positions.len();
        let count = w.units.len();
        let mut cells = vec![Cell::default(); n];
        for cell in &mut cells {
            cell.near_own_gun = 99;
        }
        let mut f = Self {
            w,
            me,
            board,
            known_dug,
            cells,
            location: w.units.iter().map(|u| board.cell(u.pos).unwrap_or(0)).collect(),
            infantry: Vec::new(),
            cavalry: Vec::new(),
            guns: Vec::new(),
            own_transports: Vec::new(),
            hostile: Vec::new(),
            damage: vec![0.0; count],
            shot_count: vec![0; n],
            order: vec![None; count],
            priority: vec![0.0; n],
            path_budget: 68_000,
            search_cost: vec![0; n],
            search_parent: vec![0; n],
            search_stamp: vec![0; n],
            search_id: 0,
        };

        let mut observers: Vec<usize> = Vec::new();
        for (i, u) in w.units.iter().enumerate().filter(|(_, u)| u.strength > 0.0) {
            let c = f.location[i];
            if u.faction == me {
                observers.push(c);
                if u.kind == UnitKind::Transport {
                    f.own_transports.push(i);
                    continue;
                }
                // 堆叠计数含所有己方战斗单位（含溃退中的战斗单位，不含运输队）
                f.cells[c].friends += 1;
                if w.is_routing(&u.id) {
                    continue;
                }
                match u.kind {
                    UnitKind::Infantry => {
                        f.cells[c].own_inf += 1;
                        f.infantry.push(i);
                    }
                    UnitKind::Cavalry => {
                        f.cells[c].own_inf += 1;
                        f.infantry.push(i);
                        f.cavalry.push(i);
                    }
                    UnitKind::Artillery => {
                        f.cells[c].own_guns += 1;
                        f.guns.push(i);
                    }
                    UnitKind::Transport => {}
                }
            } else {
                if f.cells[c].foes.is_empty() {
                    f.hostile.push(c);
                }
                f.cells[c].foes.push(i);
                if u.kind == UnitKind::Transport {
                    f.cells[c].enemy_transports += 1;
                    continue;
                }
                f.cells[c].foe_combat_cnt += 1;
                let routing = w.is_routing(&u.id);
                if u.kind == UnitKind::Artillery {
                    if !routing {
                        f.cells[c].enemy_guns += ranged_ratio(u) * supply_mult(u);
                    }
                } else {
                    let w_inf = melee_ratio(u) * if routing { 0.35 } else { 1.0 };
                    f.cells[c].enemy_inf += w_inf;
                    if !routing && u.deployed() {
                        for &nb in board.neighbors[c].iter().flatten() {
                            f.cells[nb].foe_zoc = true;
                            f.cells[nb].foe_slow = f.cells[nb].foe_slow.saturating_add(1);
                        }
                        board.disk(c, 2, |nb, d| {
                            if d == 2 {
                                f.cells[nb].foe_slow = f.cells[nb].foe_slow.saturating_add(1);
                            }
                        });
                    }
                }
            }
        }

        // 己方步兵掩护场、己方火炮覆盖场与近距护炮场（防真人/突击流直扑中场炮阵）
        for &i in &f.infantry {
            let c = f.location[i];
            let s = melee_ratio(&w.units[i]);
            board.disk(c, 4, |nb, d| {
                f.cells[nb].cover += s * [1.0, 1.0, 0.72, 0.44, 0.22][d as usize];
            });
        }
        for &i in &f.guns {
            let c = f.location[i];
            let s = ranged_ratio(&w.units[i])
                * supply_mult(&w.units[i])
                * stack_attack_efficiency(f.cells[c].friends);
            board.disk(c, ARTILLERY.range, |nb, d| {
                if d <= 5 && d < f.cells[nb].near_own_gun {
                    f.cells[nb].near_own_gun = d;
                }
                if d >= 2 {
                    f.cells[nb].own_shell += s;
                }
            });
        }

        // 标注全军视野（含运输队与溃退连，引擎按全部己方存活单位计算视野）
        observers.sort_unstable();
        observers.dedup();
        for c in observers {
            board.disk(c, VISION_RANGE, |nb, _| f.cells[nb].seen = true);
        }

        // 可见敌军威胁场、敌炮火力场、大本营与中场护炮优先级
        for &c in &f.hostile {
            let guns = f.cells[c].enemy_guns;
            let inf = f.cells[c].enemy_inf;
            if guns > 0.0 {
                let salvo = guns * stack_attack_efficiency(f.cells[c].foe_combat_cnt);
                board.disk(c, ARTILLERY.range, |nb, d| {
                    if d >= 2 {
                        f.cells[nb].shell += salvo;
                    }
                });
            }
            if inf > 0.0 {
                let has_active_inf = f.cells[c].foes.iter().any(|&j| {
                    let eu = &w.units[j];
                    matches!(eu.kind, UnitKind::Infantry | UnitKind::Cavalry)
                        && !w.is_routing(&eu.id)
                });
                board.disk(c, 4, |nb, d| {
                    f.cells[nb].enemy_near += inf * [1.5, 1.0, 0.65, 0.32, 0.15][d as usize];
                    if has_active_inf {
                        if d <= 2 {
                            f.cells[nb].foe_inf_d2 = true;
                        }
                        if d <= 3 {
                            f.cells[nb].foe_inf_d3 = true;
                        }
                    }
                });
            }
            if f.cells[c].foe_combat_cnt == 0 {
                continue;
            }
            let home_d = board.distance(c, board.home);
            let depth_rel = board.depth[c] - board.depth[board.home];
            let mut prio = if c == board.home {
                78.0
            } else if home_d <= 13 {
                35.0 - f64::from(home_d) * 0.9
            } else if depth_rel <= 25 && (home_d <= 22 || inf >= 1.8) {
                11.5
            } else {
                0.0
            };

            // 中场护炮紧急拦截：任何敌步兵突入我方任意火炮 4 格内立即赋予高拦截优先级！
            let d_gun = f.cells[c].near_own_gun;
            if inf > 0.0 && d_gun <= 4 {
                let gun_guard_prio = f64::from(6 - d_gun) * 3.8;
                prio = prio.max(gun_guard_prio);
            }
            f.priority[c] = prio;
        }

        // 注入刚脱离视野（<= GUN_FOG_TICKS）的敌方火炮记忆威胁，杜绝视野边缘反复挨炸
        for rec in contacts.values() {
            if rec.kind == UnitKind::Artillery
                && !f.cells[rec.cell].seen
                && w.tick - rec.tick <= GUN_FOG_TICKS
            {
                let est_salvo = (rec.strength / ARTILLERY.max_strength).max(0.30) * 0.65;
                board.disk(rec.cell, ARTILLERY.range, |nb, d| {
                    if d >= 2 {
                        f.cells[nb].shell += est_salvo;
                    }
                });
            }
        }

        f
    }

    #[inline]
    fn reserve_step(&mut self, i: usize, n: usize) {
        self.order[i] = Some(n);
        if n != self.location[i] {
            self.cells[n].claimed += 1;
        }
    }

    #[inline]
    fn route_cost(&self, i: usize, c: usize, n: usize, goal: usize) -> i32 {
        let unit = &self.w.units[i];
        let cell = &self.cells[n];
        let gun = unit.kind == UnitKind::Artillery;
        let shell = (cell.shell * if gun { 9.0 } else { 1.45 }) as i32;
        let threat = (cell.enemy_near * if gun { 26.0 } else { 2.6 }) as i32;
        let congestion = (cell.friends + cell.claimed - i32::from(n == self.location[i]))
            .max(0)
            .min(6);
        let zoc_slow = if cell.foe_zoc && self.cells[c].foe_zoc {
            10
        } else {
            0
        };
        let rifle_slow = if cell.foe_slow > 0 { 3 } else { 0 };
        let extra = if n == goal {
            0
        } else {
            congestion * if gun { 6 } else { 3 }
        };
        10 + shell + threat + zoc_slow + rifle_slow + extra
    }

    fn go(&mut self, i: usize, goal: usize) {
        let from = self.location[i];
        if from == goal {
            self.reserve_step(i, from);
            return;
        }
        let u = &self.w.units[i];
        let old_step = u.path.first().and_then(|&p| self.board.cell(p));
        let gun = u.kind == UnitKind::Artillery;
        let keep_bonus = if u.move_progress > 0 {
            if gun { 14 } else { 10 }
        } else {
            6
        };

        let local = self.board.neighbors[from]
            .iter()
            .flatten()
            .copied()
            .filter(|&n| self.cells[n].foes.is_empty())
            .min_by_key(|&n| {
                self.board.distance(n, goal) * 12 + self.route_cost(i, from, n, goal)
                    - if Some(n) == old_step { keep_bonus } else { 0 }
            });
        let Some(local) = local else {
            self.reserve_step(i, from);
            return;
        };

        let distance = self.board.distance(from, goal);
        if (self.board.distance(local, goal) < distance
            && self.route_cost(i, from, local, goal) <= if gun { 16 } else { 17 })
            || self.path_budget == 0
        {
            self.reserve_step(i, local);
            return;
        }

        // ZOC + 敌炮威胁感知受限 A*：半径足够绕开 10 格敌炮火网与控制区泥潭
        self.search_id = self.search_id.wrapping_add(1);
        if self.search_id == 0 {
            self.search_stamp.fill(0);
            self.search_id = 1;
        }
        let stamp = self.search_id;
        self.search_stamp[from] = stamp;
        self.search_cost[from] = 0;
        let mut queue = BinaryHeap::from([Reverse((distance * 13, 0i32, from))]);
        let mut best = from;
        let mut best_score = distance * 17 + 24;
        let limit = self.path_budget.min(if gun { 500 } else { 380 });
        for _ in 0..limit {
            let Some(Reverse((_, cost, c))) = queue.pop() else {
                break;
            };
            self.path_budget -= 1;
            if cost != self.search_cost[c] {
                continue;
            }
            let d = self.board.distance(c, goal);
            let score = cost + 17 * d;
            if (c != from && score < best_score) || c == goal {
                best_score = score;
                best = c;
            }
            if c == goal {
                break;
            }
            for &n in self.board.neighbors[c].iter().flatten() {
                if !self.cells[n].foes.is_empty() {
                    continue;
                }
                let step = self.route_cost(i, c, n, goal);
                let next = cost + step
                    - if c == from && Some(n) == old_step {
                        keep_bonus
                    } else {
                        0
                    };
                if self.search_stamp[n] != stamp || next < self.search_cost[n] {
                    self.search_stamp[n] = stamp;
                    self.search_cost[n] = next;
                    self.search_parent[n] = c;
                    queue.push(Reverse((next + self.board.distance(n, goal) * 13, next, n)));
                }
            }
        }
        if best != from {
            while self.search_parent[best] != from {
                best = self.search_parent[best];
            }
            self.reserve_step(i, best);
        } else {
            self.reserve_step(i, local);
        }
    }

    /// 核算一门攻击力为 `attack` 的火炮轰击 `target` 格的边际价值（严防过杀浪费，极高优先级集火点杀残血敌炮）。
    fn volley_value(&self, target: usize, attack: f64) -> f64 {
        let mut value = 0.0;
        for &j in &self.cells[target].foes {
            let e = &self.w.units[j];
            let guaranteed_left = e.strength - self.damage[j] * 0.91;
            if guaranteed_left <= 0.0 {
                continue;
            }
            let expected_left = (e.strength - self.damage[j]).max(0.15);
            let amount = damage(attack, tpl(e.kind).defense * melee_ratio(e))
                * entrench_factor_art(e.entrench)
                * if e.deployed() {
                    DEPLOYED_ART_FACTOR
                } else {
                    1.0
                };
            let (weight, horizon) = match e.kind {
                UnitKind::Artillery => (6.0, 16.0),
                UnitKind::Transport => (0.08, 4.0),
                _ => (1.0, 13.0),
            };
            let projected = amount * horizon;
            let wound_progress = (1.0 - expected_left / tpl(e.kind).max_strength).clamp(0.0, 1.0);
            let kill_bonus = if amount * 0.91 >= guaranteed_left {
                match e.kind {
                    UnitKind::Artillery => 2.6,
                    UnitKind::Transport => 0.15,
                    _ => 0.9,
                }
            } else {
                0.0
            };
            value += weight
                * (amount.min(guaranteed_left) * (1.0 + 0.95 * wound_progress)
                    + 0.28 * amount * (projected / expected_left).min(2.2))
                + kill_bonus;
        }
        value
    }

    fn record_volley(&mut self, target: usize, attack: f64) {
        self.shot_count[target] += 1;
        for &j in &self.cells[target].foes {
            let e = &self.w.units[j];
            self.damage[j] += damage(attack, tpl(e.kind).defense * melee_ratio(e))
                * entrench_factor_art(e.entrench)
                * if e.deployed() {
                    DEPLOYED_ART_FACTOR
                } else {
                    1.0
                };
        }
    }

    /// 新规则精确逐连近战核算：
    /// 返回 `(dealt_to_lead, total_received_by_attackers, distinct_directions, lead_remaining_hp, total_remaining_hp)`。
    fn exact_melee(&self, target: usize, units: &[usize]) -> (f64, f64, usize, f64, f64) {
        if units.is_empty() {
            return (0.0, 0.0, 0, 0.0, 0.0);
        }
        let defenders = &self.cells[target].foes;
        let mut alive_defs: Vec<(usize, f64)> = Vec::with_capacity(defenders.len());
        let mut total_rem = 0.0;
        for &j in defenders {
            let rem = (self.w.units[j].strength - self.damage[j] * 0.92).max(0.0);
            if rem > 0.0 {
                alive_defs.push((j, rem));
                total_rem += rem;
            }
        }
        if alive_defs.is_empty() {
            return (999.0, 0.0, 1, 0.0, 0.0);
        }
        let &(lead_idx, lead_rem) = alive_defs
            .iter()
            .max_by(|&&(ia, ra), &&(ib, rb)| {
                is_combat(self.w.units[ia].kind)
                    .cmp(&is_combat(self.w.units[ib].kind))
                    .then_with(|| ra.total_cmp(&rb))
            })
            .unwrap();
        let lead_u = &self.w.units[lead_idx];
        let lead_tpl = tpl(lead_u.kind);
        let eff_def = lead_tpl.defense * (lead_rem / lead_tpl.max_strength).max(0.25);

        let mut dir_mask = [false; 6];
        let mut distinct_dirs = 0usize;
        for &i in units {
            if let Some(d) = hex_dir_toward(lead_u.pos, self.w.units[i].pos) {
                if !dir_mask[d] {
                    dir_mask[d] = true;
                    distinct_dirs += 1;
                }
            }
        }
        distinct_dirs = distinct_dirs.max(1);
        let flank_bonus = 1.0 + 0.20 * (distinct_dirs as f64 - 1.0);

        let combat_defs = alive_defs
            .iter()
            .filter(|&&(j, _)| is_combat(self.w.units[j].kind))
            .count() as i32;
        let def_stack_eff = stack_attack_efficiency(combat_defs);
        let pin_mult = if self.shot_count[target] > 0 {
            SUPPRESSED_RETURN_FIRE
        } else {
            1.0
        };
        let mut def_fires: Vec<f64> = Vec::with_capacity(alive_defs.len());
        for &(j, rem) in &alive_defs {
            let du = &self.w.units[j];
            if !is_combat(du.kind) {
                continue;
            }
            let dt = tpl(du.kind);
            let r = (rem / dt.max_strength).max(0.25);
            let rout_mult = if self.w.is_routing(&du.id) {
                ROUT_RETURN_FIRE
            } else {
                1.0
            };
            def_fires.push(dt.attack * r * def_stack_eff * pin_mult * rout_mult * supply_mult(du));
        }

        let dug = &self.known_dug[target];
        let dig_loss = (self.shot_count[target] as i32) * BOMBARD_DIG_LOSS;
        let n_att = units.len() as f64;
        let mut dealt = 0.0;
        let mut received = 0.0;

        for &i in units {
            let att = &self.w.units[i];
            let at = tpl(att.kind);
            let c = self.location[i];
            let r = melee_ratio(att);
            let att_eff = stack_attack_efficiency(self.cells[c].friends);
            let atk = at.attack * r * att_eff * flank_bonus * supply_mult(att);
            let tr = (dir_trench(lead_u, dug, att.pos) - dig_loss).max(0);
            dealt += damage(atk, eff_def) * entrench_factor(tr);

            let my_def = at.defense * r;
            let hit_me: f64 = def_fires.iter().map(|&f| damage(f, my_def)).sum::<f64>() / n_att
                * ATTACKER_LOSS_FACTOR;
            received += hit_me;
        }

        (dealt, received, distinct_dirs, lead_rem, total_rem)
    }
}

#[derive(Default)]
pub struct Ai {
    board: Board,
    last_tick: i32,
    known_dug: Vec<[i32; 6]>,
    goals: BTreeMap<String, usize>,
    contacts: BTreeMap<String, Contact>,
    prev_visible: BTreeMap<String, usize>,
    confirmed_dead: BTreeSet<String>,
    ever_seen_foes: BTreeSet<String>,
    prev_attacking: BTreeSet<String>,
    guard: Vec<String>,
    sentries: Vec<(String, usize)>,
    reserve: Vec<(String, usize)>,
    alert_until: i32,
    rear_strength: f64,
    focus_anchor: Option<(usize, i32)>,
}

impl Ai {
    pub fn new() -> Self {
        Self::default()
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.alert_until = -1;
        self.board = Board::new(w, me);
        self.known_dug = vec![[0; 6]; self.board.positions.len()];
        let board = &self.board;
        let home_depth = board.depth[board.home];
        let home_row = board.row[board.home];

        let mut infantry: Vec<&Unit> = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.kind == UnitKind::Infantry && u.strength > 0.0)
            .collect();
        infantry.sort_by(|a, b| {
            hex_distance(a.pos, board.positions[board.home])
                .cmp(&hex_distance(b.pos, board.positions[board.home]))
                .then_with(|| a.id.cmp(&b.id))
        });

        // 1. 大本营核心驻军（100 档 3 连：2 连驻大本营深壕 + 1 连外环控制区护卫；大规模自动扩容至 5 连）
        let guard_n = if infantry.len() >= 100 {
            (infantry.len() / 32).clamp(3, 5)
        } else if infantry.len() >= 25 {
            3
        } else if infantry.len() >= 12 {
            2
        } else {
            usize::from(!infantry.is_empty())
        };
        for u in infantry.iter().take(guard_n) {
            self.guard.push(u.id.clone());
        }
        infantry.drain(..guard_n.min(infantry.len()));

        // 2. 零盲区几何三角雷达哨网（大中型会战 6 连，中小型按 ~7.5% 比例缩放，绝不挤占决战主力）：
        //    - 前出南北极边走廊哨 (depth+23, row 5 / rows-6)：10 格视野覆盖 row 0..15 与 row 48..63；
        //    - 侧后极边防潜伏哨 (depth+3, row ±15)：10 格视野直抵地图最底边 col 0，彻底封死敌贴 col 0 绕后及盲区集结！
        //    - 中场两翼衔接哨 (depth+17, row ±10)：全半场无缝拼接！
        let mut watch_posts: Vec<usize> = Vec::new();
        if infantry.len() >= 58 && w.rows >= 56 {
            watch_posts.push(board.at(home_depth + 23, 5));
            watch_posts.push(board.at(home_depth + 23, w.rows - 6));
            watch_posts.push(board.at(home_depth + 3, (home_row - 15).clamp(4, w.rows - 5)));
            watch_posts.push(board.at(home_depth + 3, (home_row + 15).clamp(4, w.rows - 5)));
            watch_posts.push(board.at(home_depth + 17, (home_row - 10).clamp(4, w.rows - 5)));
            watch_posts.push(board.at(home_depth + 17, (home_row + 10).clamp(4, w.rows - 5)));
        } else {
            let watch = (infantry.len() / 12).min((w.rows / 8) as usize).min(6);
            for k in 0..watch {
                let r = if k == 0 {
                    4.min(w.rows - 1)
                } else if k + 1 == watch {
                    (w.rows - 5).max(0)
                } else {
                    ((2 * k + 1) as i32 * w.rows / (2 * watch) as i32).clamp(2, w.rows - 3)
                };
                let d = home_depth + if k == 0 || k + 1 == watch { 20 } else { 14 };
                watch_posts.push(board.at(d, r));
            }
        }
        watch_posts.dedup();
        for post in watch_posts {
            if infantry.is_empty() {
                break;
            }
            if let Some((idx, _)) = infantry.iter().enumerate().min_by(|(ia, ua), (ib, ub)| {
                hex_distance(ua.pos, board.positions[post])
                    .cmp(&hex_distance(ub.pos, board.positions[post]))
                    .then_with(|| ia.cmp(ib))
            }) {
                self.sentries.push((infantry.remove(idx).id.clone(), post));
            }
        }

        // 3. 内线快速机动预备队（100 档 8 连，在大本营前 11..15 列分散展开，随时拦截走廊偷袭或投入主战场）
        let res_n = (infantry.len() / 9).min(10);
        for k in 0..res_n {
            let r = (home_row + (k as i32 - res_n as i32 / 2) * 4).clamp(3, w.rows - 4);
            let post = board.at(home_depth + 11 + (k % 2) as i32 * 4, r);
            if let Some((idx, _)) = infantry.iter().enumerate().min_by(|(ia, ua), (ib, ub)| {
                hex_distance(ua.pos, board.positions[post])
                    .cmp(&hex_distance(ub.pos, board.positions[post]))
                    .then_with(|| ia.cmp(ib))
            }) {
                self.reserve.push((infantry.remove(idx).id.clone(), post));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_memory_and_alert(
        w: &World,
        f: &mut Front<'_>,
        contacts: &mut BTreeMap<String, Contact>,
        prev_visible: &mut BTreeMap<String, usize>,
        confirmed_dead: &mut BTreeSet<String>,
        ever_seen_foes: &mut BTreeSet<String>,
        alert_until: &mut i32,
        rear_strength: &mut f64,
    ) -> (f64, Vec<usize>) {
        let b = f.board;
        let home_depth = b.depth[b.home];
        let home_row = b.row[b.home];

        // 1. 战损确认：上回合可见、本回合消失，且原格及全部相邻格均在视野内 -> 确认歼灭！
        let mut curr_vis: BTreeMap<String, usize> = BTreeMap::new();
        for &c in &f.hostile {
            for &ui in &f.cells[c].foes {
                let u = &w.units[ui];
                if !is_combat(u.kind) {
                    continue;
                }
                curr_vis.insert(u.id.clone(), c);
                confirmed_dead.remove(&u.id);
                ever_seen_foes.insert(u.id.clone());
                let d_home = b.distance(b.home, c);
                let behind = b.depth[c] <= home_depth + 25;
                let flank = (b.row[c] - home_row).abs() >= b.rows / 4;
                let is_rear = d_home <= 22 || (behind && flank && d_home <= 38);
                contacts.insert(
                    u.id.clone(),
                    Contact {
                        cell: c,
                        kind: u.kind,
                        strength: u.strength,
                        tick: w.tick,
                        rear_intruder: is_rear,
                    },
                );
            }
        }
        for (id, &prev_c) in prev_visible.iter() {
            if !curr_vis.contains_key(id)
                && f.cells[prev_c].seen
                && b.neighbors[prev_c]
                    .iter()
                    .flatten()
                    .all(|&nb| f.cells[nb].seen)
            {
                confirmed_dead.insert(id.clone());
                contacts.remove(id);
            }
        }
        *prev_visible = curr_vis;

        contacts.retain(|id, rec| {
            if confirmed_dead.contains(id) {
                return false;
            }
            if prev_visible.contains_key(id) {
                return true;
            }
            if f.cells[rec.cell].seen {
                return false;
            }
            let ttl = if rec.rear_intruder {
                REAR_MEMORY_TICKS
            } else {
                TAC_MEMORY_TICKS
            };
            w.tick - rec.tick <= ttl
        });

        // 2. 后方/两翼走廊威胁核算（可见敌军 + 全部潜入己方纵深尚未现身清零的入侵记忆）
        let mut vis_strength = 0.0;
        let mut close = false;
        for &c in &f.hostile {
            let distance = b.distance(b.home, c);
            let behind = b.depth[c] <= home_depth + 25;
            let flank = (b.row[c] - home_row).abs() >= b.rows / 4;
            if distance <= 21 || (behind && flank && distance <= 38) {
                vis_strength += f.cells[c].enemy_inf + 0.8 * f.cells[c].enemy_guns;
                f.priority[c] = f.priority[c].max(13.5 + f64::from((27 - distance).max(0)) * 0.82);
                close |= distance <= 13;
            }
        }

        let mut unseen_rear_cells: Vec<usize> = Vec::new();
        let mut mem_rear_strength = 0.0;
        for (id, rec) in contacts.iter() {
            if !prev_visible.contains_key(id) && rec.rear_intruder && !f.cells[rec.cell].seen {
                let d = b.distance(b.home, rec.cell);
                let age = w.tick - rec.tick;
                // 即使在走廊 25..38 格处钻入迷雾，只要未过 85 回合也持续保持后方警戒，严防真人贴底边慢摸！
                if d <= 25 || (d <= 38 && age <= 85) {
                    let decay = if d <= 25 { 0.82 } else { 0.60 };
                    mem_rear_strength +=
                        (rec.strength / tpl(rec.kind).max_strength).max(0.3) * decay;
                    unseen_rear_cells.push(rec.cell);
                    close |= d <= 13;
                }
            }
        }
        unseen_rear_cells.sort_by_key(|&c| (b.distance(b.home, c), c));
        unseen_rear_cells.dedup();

        let total_rear = vis_strength + mem_rear_strength;
        if total_rear >= 1.1 || close {
            *alert_until = w.tick + if close { 36 } else { 24 };
            *rear_strength = total_rear.max(1.2);
        } else if w.tick > *alert_until {
            *rear_strength = 0.0;
        }
        (*rear_strength, unseen_rear_cells)
    }

    /// 斜行重锤突破锚点选择：综合翼尖孤立度、敌炮覆盖盲区、周边 5 格敌我态势与推进连贯性，选定最佳破阵点！
    fn select_breakthrough_anchor(
        f: &Front<'_>,
        focus_anchor: &mut Option<(usize, i32)>,
    ) -> Option<usize> {
        let b = f.board;
        let field_foes: Vec<usize> = f
            .hostile
            .iter()
            .copied()
            .filter(|&c| f.cells[c].foe_combat_cnt > 0 && b.distance(c, b.home) > 18)
            .collect();
        if field_foes.is_empty() {
            *focus_anchor = None;
            return None;
        }

        let (mut sum_d, mut sum_r, mut wt_sum) = (0i64, 0i64, 0i64);
        for &i in &f.infantry {
            let c = f.location[i];
            if b.distance(c, b.home) > 4 {
                sum_d += b.depth[c] as i64;
                sum_r += b.row[c] as i64;
                wt_sum += 1;
            }
        }
        for &i in &f.guns {
            let c = f.location[i];
            sum_d += (b.depth[c] as i64) * 3;
            sum_r += (b.row[c] as i64) * 3;
            wt_sum += 3;
        }
        let army_center = if wt_sum > 0 {
            b.at((sum_d / wt_sum) as i32, (sum_r / wt_sum) as i64 as i32)
        } else {
            b.home
        };

        if let Some((prev_c, since)) = *focus_anchor {
            if f.w.tick - since < 12
                && field_foes.iter().any(|&c| b.distance(c, prev_c) <= 2)
                && b.distance(prev_c, army_center) <= 32
            {
                let snapped = field_foes
                    .iter()
                    .copied()
                    .min_by_key(|&c| (b.distance(c, prev_c), c))
                    .unwrap_or(prev_c);
                return Some(snapped);
            }
        }

        let mean_foe_row: f64 = field_foes.iter().map(|&c| b.row[c] as f64).sum::<f64>()
            / (field_foes.len() as f64);

        let best = field_foes.iter().copied().max_by(|&ca, &cb| {
            let score_of = |c: usize| -> f64 {
                let e = &f.cells[c];
                let mut open_nbs = 0.0;
                let mut zero_trench_nbs = 0.0;
                let max_trench = trench_max(&f.known_dug[c]);
                for &nb in b.neighbors[c].iter().flatten() {
                    if f.cells[nb].foes.is_empty() {
                        open_nbs += 1.0;
                        if max_trench >= 30 {
                            let tr = hex_dir_toward(b.positions[c], b.positions[nb])
                                .map_or(max_trench, |d| trench_from(&f.known_dug[c], d));
                            if tr * 2 < max_trench {
                                zero_trench_nbs += 1.0;
                            }
                        }
                    }
                }
                if open_nbs == 0.0 {
                    return -1e9;
                }
                let other_inf = (e.enemy_near - 1.5 * e.enemy_inf).max(0.0);
                let flank_ext = (b.row[c] as f64 - mean_foe_row).abs() * 0.42;
                let d_army = b.distance(c, army_center) as f64;
                open_nbs * 2.2
                    + zero_trench_nbs * 1.1
                    + flank_ext
                    + e.enemy_guns.min(2.0) * 14.5
                    + e.own_shell.min(4.0) * 0.7
                    - other_inf * 3.4
                    - e.shell * 1.48
                    - d_army * 0.62
                    - (max_trench as f64) * 0.024
                    + if c == b.objective { 12.0 } else { 0.0 }
            };
            score_of(ca).total_cmp(&score_of(cb)).then_with(|| cb.cmp(&ca))
        });

        if let Some(anc) = best {
            *focus_anchor = Some((anc, f.w.tick));
        }
        best
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let n = (w.cols * w.rows).max(0) as usize;
        if self.board.positions.len() != n
            || self.board.cols != w.cols
            || self.board.rows != w.rows
            || self.board.blue != (me == Faction::Blue)
            || w.tick < self.last_tick
        {
            *self = Self::default();
            self.form(w, me);
        }
        self.last_tick = w.tick;

        // 刷新已知 6 向工事地图（视野内格子由引擎在 `w.tiles` 传入，视野外保留记忆）
        {
            let seen_now = crate::arena::vision_mask(
                w.cols,
                w.rows,
                w.units
                    .iter()
                    .filter(|u| u.faction == me && u.strength > 0.0)
                    .map(|u| u.pos),
                VISION_RANGE,
            );
            if self.known_dug.len() != n {
                self.known_dug = vec![[0; 6]; n];
            }
            for c in 0..n {
                if seen_now[c] {
                    self.known_dug[c] = w.tiles[c].dug;
                }
            }
        }

        let mut f = Front::new(w, me, &self.board, &self.known_dug, &self.contacts);
        let (rear, unseen_rear_cells) = Self::update_memory_and_alert(
            w,
            &mut f,
            &mut self.contacts,
            &mut self.prev_visible,
            &mut self.confirmed_dead,
            &mut self.ever_seen_foes,
            &mut self.alert_until,
            &mut self.rear_strength,
        );

        let mut out = Vec::new();
        let home = f.board.home;
        let objective = f.board.objective;
        let regroup = self.goals.is_empty() || w.tick % 2 == 0;

        // 维护大本营核心驻军编制（2 连驻 home 深壕防炮溅射，其余站 1 环控制区阻挡 6 路夹击！）
        let mut locked = vec![false; w.units.len()];
        self.guard
            .retain(|id| f.infantry.iter().any(|&i| w.units[i].id == *id));
        let guard_size = if f.infantry.len() >= 110 {
            (f.infantry.len() / 32).clamp(3, 5)
        } else if f.infantry.len() >= 25 {
            3
        } else if f.infantry.len() >= 12 {
            2
        } else {
            usize::from(f.infantry.len() >= 4)
        };
        while self.guard.len() < guard_size {
            let nearest = f
                .infantry
                .iter()
                .copied()
                .filter(|&i| w.units[i].kind == UnitKind::Infantry && !self.guard.contains(&w.units[i].id))
                .min_by_key(|&i| {
                    (
                        f.board.distance(home, f.location[i])
                            + ((100.0 - w.units[i].strength) / 10.0) as i32,
                        i,
                    )
                });
            if let Some(i) = nearest {
                self.guard.push(w.units[i].id.clone());
            } else {
                break;
            }
        }

        let scale = (w.per_side_count().max(10) as f64) / 100.0;
        let combat_per_side = (w.per_side_count() + w.per_side_count() / 25).max(1) as usize;
        let est_foe_alive = combat_per_side
            .saturating_sub(self.confirmed_dead.len())
            .max(self.prev_visible.len());
        let unaccounted_foes = est_foe_alive.saturating_sub(self.prev_visible.len());

        let in_danger = rear > 0.0;
        let keep_watch = f.infantry.len() >= 18
            && (w.tick < 460
                || unaccounted_foes >= ((8.0 * scale).ceil() as usize).max(3)
                || f.hostile
                    .iter()
                    .any(|&e| f.cells[e].foe_combat_cnt > 0 && f.board.depth[e] < f.board.cols / 2 + 4));

        if regroup && keep_watch && !in_danger {
            for k in 0..self.sentries.len() {
                let (ref id, post) = self.sentries[k];
                if f.infantry.iter().any(|&i| w.units[i].id == *id) {
                    continue;
                }
                let next = f
                    .infantry
                    .iter()
                    .copied()
                    .filter(|&i| w.units[i].kind == UnitKind::Infantry && f.cells[f.location[i]].enemy_near < 0.45)
                    .filter(|&i| {
                        !self.guard.contains(&w.units[i].id)
                            && !self.sentries.iter().any(|(sid, _)| w.units[i].id == *sid)
                    })
                    .min_by_key(|&i| {
                        (
                            f.board.distance(f.location[i], post)
                                + ((100.0 - w.units[i].strength) / 8.0) as i32,
                            i,
                        )
                    });
                if let Some(i) = next {
                    self.sentries[k].0.clone_from(&w.units[i].id);
                }
            }
        }

        // 敌方大本营占领读秒驻军锁定（96 回合死守）
        let mut occupiers: Vec<usize> = f
            .infantry
            .iter()
            .copied()
            .filter(|&i| f.location[i] == objective)
            .collect();
        let obj_hold_need =
            if f.cells[objective].enemy_near > 1.3 || f.cells[objective].shell > 4.5 {
                4
            } else {
                2
            };
        occupiers.sort_by_key(|&i| (Reverse(w.units[i].strength as i32), i));
        occupiers.truncate(obj_hold_need);

        // 大本营外环护卫桩位（优先朝最近后方威胁或正面展开控制区，不全部堆在 home 单格吃炮火溅射）
        let nearest_home_threat = f
            .hostile
            .iter()
            .copied()
            .filter(|&c| f.board.distance(c, home) <= 20)
            .min_by_key(|&c| (f.board.distance(c, home), c))
            .or_else(|| unseen_rear_cells.first().copied());
        let mut home_ring_posts: Vec<usize> = f.board.neighbors[home]
            .iter()
            .flatten()
            .copied()
            .filter(|&nb| f.cells[nb].foes.is_empty())
            .collect();
        if let Some(th) = nearest_home_threat {
            home_ring_posts.sort_by_key(|&nb| (f.board.distance(nb, th), nb));
        } else {
            home_ring_posts.sort_by_key(|&nb| (Reverse(f.board.depth[nb]), nb));
        }

        let keep_reserve = !in_danger
            && f.infantry.len() >= 26
            && ((w.tick < 240 && unaccounted_foes >= ((12.0 * scale).ceil() as usize).max(5))
                || (w.tick < 360 && unaccounted_foes >= ((28.0 * scale).ceil() as usize).max(10)));

        for &i in &f.infantry.clone() {
            let u = &w.units[i];
            let c = f.location[i];
            if let Some(g_rank) = self.guard.iter().position(|gid| *gid == u.id) {
                if f.cells[home].foes.is_empty() {
                    locked[i] = true;
                    let post = if g_rank < 2 || home_ring_posts.is_empty() {
                        home
                    } else {
                        home_ring_posts[(g_rank - 2) % home_ring_posts.len()]
                    };
                    f.go(i, post);
                    continue;
                }
            }
            if occupiers.contains(&i) {
                locked[i] = true;
                f.reserve_step(i, c);
            } else if keep_watch
                && !in_danger
                && let Some(&(_, post)) = self.sentries.iter().find(|(sid, _)| *sid == u.id)
                && f.cells[post].enemy_near < 0.55
                && f.cells[post].shell < 0.5
                && f.cells[c].enemy_near < 0.85
            {
                locked[i] = true;
                f.go(i, post);
            } else if keep_reserve
                && let Some(&(_, post)) = self.reserve.iter().find(|(rid, _)| *rid == u.id)
                && f.cells[c].enemy_near < 0.45
            {
                locked[i] = true;
                f.go(i, post);
            }
        }

        let anchor = Self::select_breakthrough_anchor(&f, &mut self.focus_anchor);

        if regroup {
            Self::assign_infantry_goals(
                &f,
                &locked,
                rear,
                &unseen_rear_cells,
                &self.contacts,
                &self.confirmed_dead,
                anchor,
                &mut self.goals,
            );
            Self::assign_gun_goals(
                &f,
                rear,
                unaccounted_foes,
                &self.contacts,
                anchor,
                &mut self.goals,
            );
        }

        // 双阶段步炮耦合 + 6 回合局部引擎前瞻推演决策
        Self::fire_coupled(&mut f, &locked, &self.goals, &mut out);
        let next_attacking = Self::resolve_melee_and_maneuver(
            &mut f,
            &locked,
            &self.goals,
            &self.prev_attacking,
            &out,
        );
        self.prev_attacking = next_attacking;

        for &i in &f.infantry.clone() {
            if f.order[i].is_none() {
                let from = f.location[i];
                let goal = self.goals.get(&w.units[i].id).copied().unwrap_or(from);
                f.go(i, goal);
            }
        }

        for (i, next) in f.order.into_iter().enumerate() {
            if let Some(next) = next {
                if next == f.location[i] {
                    hold(&mut out, &w.units[i]);
                } else {
                    move_one(&mut out, &w.units[i], f.board.positions[next]);
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn assign_infantry_goals(
        f: &Front<'_>,
        locked: &[bool],
        rear: f64,
        unseen_rear_cells: &[usize],
        contacts: &BTreeMap<String, Contact>,
        confirmed_dead: &BTreeSet<String>,
        anchor: Option<usize>,
        goals: &mut BTreeMap<String, usize>,
    ) {
        let b = f.board;
        let mobile: Vec<usize> = f.infantry.iter().copied().filter(|&i| !locked[i]).collect();
        if mobile.is_empty() {
            return;
        }

        let mut slots: Vec<Slot> = Vec::new();
        let mut load = vec![0i32; b.positions.len()];

        let mut enemies: Vec<usize> = f
            .hostile
            .iter()
            .copied()
            .filter(|&c| f.cells[c].foe_combat_cnt > 0 || c == b.objective)
            .collect();
        enemies.sort_by_key(|&c| {
            (
                Reverse(
                    ((f.priority[c] * 10.0 + f.cells[c].enemy_guns * 38.0) as i32)
                        + anchor
                            .map(|a| (8 - b.distance(c, a)).max(0) * 8)
                            .unwrap_or(0),
                ),
                c,
            )
        });

        let far_rear_need = ((rear * 1.85).ceil() as usize + 3).clamp(4, 36);
        let mut far_rear_slots_added = 0usize;

        let mut second_ring: Vec<Slot> = Vec::new();
        for &target in &enemies {
            let e = &f.cells[target];
            let is_far_rear = f.priority[target] > 0.0
                && b.distance(target, b.home) > 15
                && e.near_own_gun > 4;
            if is_far_rear && far_rear_slots_added >= far_rear_need {
                continue;
            }

            let focus_bonus = anchor
                .map(|anc| {
                    let da = b.distance(target, anc);
                    if da <= 6 {
                        6.8 - f64::from(da) * 0.9
                    } else {
                        0.0
                    }
                })
                .unwrap_or(0.0);

            let importance = f.priority[target]
                + focus_bonus
                + 7.5 * e.enemy_guns.min(2.0)
                + if target == b.objective { 20.0 } else { 0.0 };

            let max_dug = trench_max(&f.known_dug[target]);
            let wait_for_guns = max_dug >= 55
                && e.shell >= 2.6
                && e.own_shell < 1.4
                && f.priority[target] == 0.0
                && target != b.objective;

            let exposed = (e.enemy_near - 1.5 * e.enemy_inf).max(0.0);
            let close = e.cover >= 0.65;

            for &n in b.neighbors[target].iter().flatten() {
                if !f.cells[n].foes.is_empty() || n == b.home {
                    continue;
                }
                let danger = (f.cells[n].enemy_near - e.enemy_inf).max(0.0);
                let dir_dug = hex_dir_toward(b.positions[target], b.positions[n])
                    .map_or(max_dug, |d| trench_from(&f.known_dug[target], d));
                let blind_spot_bonus = if max_dug >= 20 {
                    f64::from((max_dug - dir_dug).max(0)) / 240.0 * 6.2
                } else {
                    0.0
                };
                // 挡在入侵者与大本营/己方火炮之间的阻截位额外加权！
                let block_home_bonus = if f.priority[target] >= 10.0
                    && b.distance(n, b.home) < b.distance(target, b.home)
                {
                    4.2
                } else {
                    0.0
                };
                let block_gun_bonus =
                    if e.near_own_gun <= 4 && f.cells[n].near_own_gun < e.near_own_gun {
                        4.8
                    } else {
                        0.0
                    };
                let premature_pen =
                    if wait_for_guns && f.cells[n].shell >= 1.5 && dir_dug >= 30 {
                        8.5
                    } else {
                        0.0
                    };

                let base = 22.5 + importance + blind_spot_bonus + block_home_bonus
                    + block_gun_bonus
                    - premature_pen
                    - 2.45 * danger
                    - 0.72 * f.cells[n].shell
                    - 2.6 * f64::from(load[n]);

                slots.push(Slot {
                    cell: n,
                    target,
                    value: base,
                });
                load[n] += 1;
                if is_far_rear {
                    far_rear_slots_added += 1;
                }

                if close || e.foes.len() >= 2 || importance >= 16.0 {
                    second_ring.push(Slot {
                        cell: n,
                        target,
                        value: base - 6.8 - exposed.min(5.0),
                    });
                }
            }

            let want_d2 = e.foes.len() >= 2
                || target == b.objective
                || target == b.home
                || wait_for_guns
                || anchor.is_some_and(|anc| b.distance(target, anc) <= 5);
            if want_d2 {
                b.disk(target, 2, |n, d| {
                    if d == 2 && f.cells[n].foes.is_empty() && n != b.home && load[n] == 0 {
                        load[n] += 1;
                        second_ring.push(Slot {
                            cell: n,
                            target: n,
                            value: 11.8 + 0.52 * importance
                                - 1.25 * f.cells[n].enemy_near
                                - 0.55 * f.cells[n].shell,
                        });
                    }
                });
            }
        }
        slots.extend(second_ring);

        // 大本营内环防卫与潜伏盲区清剿槽
        let urgent = f
            .hostile
            .iter()
            .filter(|&&c| b.distance(c, b.home) <= 12)
            .map(|&c| f.cells[c].enemy_inf)
            .sum::<f64>();
        if rear >= 1.5 && f.cells[b.home].foes.is_empty() {
            let drill = if urgent > 0.0 { 43.0 } else { 26.0 };
            for _ in 0..(rear.ceil() as usize / 4).clamp(1, 3) {
                slots.push(Slot {
                    cell: b.home,
                    target: b.home,
                    value: drill + 2.5,
                });
            }
            for &n in b.neighbors[b.home].iter().flatten() {
                if f.cells[n].foes.is_empty() {
                    slots.push(Slot {
                        cell: n,
                        target: n,
                        value: drill + 1.0,
                    });
                    if urgent >= 6.0 {
                        slots.push(Slot {
                            cell: n,
                            target: n,
                            value: drill - 5.0,
                        });
                    }
                }
            }
            // 主动搜剿潜伏在后方迷雾盲区内的敌偷家集结队
            for &uc in unseen_rear_cells.iter().take(4) {
                slots.push(Slot {
                    cell: uc,
                    target: uc,
                    value: 23.5,
                });
                for &nb in b.neighbors[uc].iter().flatten().take(2) {
                    if f.cells[nb].foes.is_empty() && nb != b.home {
                        slots.push(Slot {
                            cell: nb,
                            target: nb,
                            value: 21.0,
                        });
                    }
                }
            }
        }

        let median_depth = {
            let mut depths: Vec<i32> = mobile.iter().map(|&i| b.depth[f.location[i]]).collect();
            let mid = depths.len() / 2;
            *depths.select_nth_unstable(mid).1
        };
        let obj_row = b.row[b.objective];
        let opening = f.w.tick < 56 && f.hostile.is_empty();

        if opening {
            let depth = (b.cols / 2 - 6)
                .max(b.depth[b.home] + 8)
                .min(b.depth[b.objective]);
            let span = ((mobile.len() as i32 / 2).max(6)).min(b.rows - 2);
            for r in (obj_row - span / 2..=obj_row + span / 2).step_by(2) {
                let c = b.at(depth, r);
                slots.push(Slot {
                    cell: c,
                    target: c,
                    value: 20.5,
                });
            }
            for r in (obj_row - span / 2 - 6..=obj_row + span / 2 + 6).step_by(2) {
                for back in [3, 6, 9] {
                    let c = b.at(depth - back, r);
                    slots.push(Slot {
                        cell: c,
                        target: c,
                        value: 13.5 - f64::from(back),
                    });
                }
            }
        } else {
            // 只有真正的敌战斗连（非溃退、非运输队）逼近才算大本营威胁，
            // 避免敌方运输队/溃退残兵飘到后方就冻结整条收尾推进线。
            let hq_threat = f.hostile.iter().any(|&c| {
                b.distance(c, b.home) <= 11
                    && f.cells[c].foes.iter().any(|&j| {
                        let eu = &f.w.units[j];
                        is_combat(eu.kind) && !f.w.is_routing(&eu.id)
                    })
            });
            let we_hold_obj =
                f.cells[b.objective].friends > 0 && f.cells[b.objective].foes.is_empty();

            if f.cells[b.objective].foes.is_empty() && !hq_threat {
                let grab = if f.cells[b.objective].seen { 26.0 } else { 8.5 };
                let count = if we_hold_obj { 2 } else { 4 };
                for _ in 0..count {
                    slots.push(Slot {
                        cell: b.objective,
                        target: b.objective,
                        value: grab,
                    });
                }
            }

            if we_hold_obj && !hq_threat {
                b.disk(b.objective, 2, |n, d| {
                    if (1..=2).contains(&d) && f.cells[n].foes.is_empty() && load[n] == 0 {
                        load[n] += 1;
                        slots.push(Slot {
                            cell: n,
                            target: n,
                            value: 25.5 + f64::from(3 - d) * 1.5 - f.cells[n].shell * 0.4,
                        });
                    }
                });
            }

            for &c in f
                .hostile
                .iter()
                .filter(|&&c| b.distance(c, b.home) <= 17)
                .take(12)
            {
                b.disk(c, 3, |n, d| {
                    if (2..=3).contains(&d)
                        && f.cells[n].foes.is_empty()
                        && load[n] == 0
                        && n != b.home
                    {
                        load[n] += 1;
                        slots.push(Slot {
                            cell: n,
                            target: c,
                            value: 10.0 + 0.68 * f.priority[c],
                        });
                    }
                });
            }

            let mut ghosts: Vec<usize> = contacts
                .values()
                .filter(|rec| !f.cells[rec.cell].seen)
                .map(|rec| rec.cell)
                .collect();
            ghosts.sort_unstable();
            ghosts.dedup();
            for c in ghosts {
                let val = if b.distance(c, b.home) <= 25 {
                    14.5
                } else {
                    10.5
                };
                slots.push(Slot {
                    cell: c,
                    target: c,
                    value: val,
                });
            }

            if !hq_threat {
                let mut approach = Vec::new();
                b.disk(b.objective, 6, |n, d| {
                    if (3..=6).contains(&d) && f.cells[n].foes.is_empty() {
                        let v = 16.8 + f64::from(6 - d) * 1.15 - f.cells[n].enemy_near;
                        approach.push(Slot {
                            cell: n,
                            target: n,
                            value: v,
                        });
                    }
                });
                approach.sort_by_key(|s| (Reverse((s.value * 100.0) as i32), s.cell));
                let scale = (f.w.per_side_count().max(10) as f64) / 100.0;
                let pressure: f64 = f.hostile.iter().map(|&c| f.cells[c].enemy_inf).sum();
                let mob = mobile.len();
                let take_n = if pressure < 10.0 * scale
                    && (f.w.tick >= 240
                        || confirmed_dead.len() >= ((16.0 * scale).ceil() as usize).max(6))
                {
                    (mob * 2 / 5).min(26)
                } else if f.w.tick >= 150 && pressure < 14.0 * scale {
                    (mob / 5).min(14)
                } else {
                    (mob / 9).min(8)
                };
                slots.extend(approach.into_iter().take(take_n));
            }

            let advance =
                (median_depth + if f.w.tick >= 440 { 15 } else { 9 }).min(b.depth[b.objective]);
            for r in (1..b.rows - 1).step_by(2) {
                for depth in [advance, advance - 3, advance - 6, advance - 9] {
                    let n = b.at(depth, r);
                    if f.cells[n].foes.is_empty() && load[n] == 0 && n != b.home {
                        let bias = (r - obj_row).abs() as f64 * 0.18;
                        let value = 2.5 - bias - f.cells[n].enemy_near * 2.6
                            + f64::from(depth - advance) * 0.2;
                        slots.push(Slot {
                            cell: n,
                            target: n,
                            value,
                        });
                    }
                }
            }
            for r in [2.min(b.rows - 1), (b.rows - 3).max(0)] {
                let n = b.at((advance + 3).min(b.depth[b.objective]), r);
                if f.cells[n].foes.is_empty() {
                    slots.push(Slot {
                        cell: n,
                        target: n,
                        value: 12.5,
                    });
                }
            }
        }

        if mobile.len() <= 220 && !slots.is_empty() {
            if slots.len() > 280 {
                slots.sort_by_key(|s| (Reverse((s.value * 100.0) as i32), s.cell));
                slots.truncate(280);
            }
            let dist_w = if opening { 1.18 } else { 1.46 };
            let match_res = min_cost_assign(mobile.len(), slots.len(), |uk, sk| {
                let i = mobile[uk];
                let u = &f.w.units[i];
                let c = f.location[i];
                let slot = &slots[sk];
                let d = b.distance(c, slot.cell);
                if d > 42
                    && !opening
                    && f.priority[slot.target] == 0.0
                    && b.distance(slot.cell, b.objective) > 6
                {
                    return 500_000 + (d as i64) * 200;
                }
                let combat = slot.target != slot.cell;
                let station_bonus = if c == slot.cell {
                    if u.deployed() {
                        2.6
                    } else if u.still >= 2 {
                        1.3
                    } else {
                        0.4
                    }
                } else {
                    0.0
                };
                let prev_bonus = if goals.get(&u.id) == Some(&slot.cell) {
                    1.8
                } else {
                    0.0
                };
                let is_home_recall = b.distance(slot.target, b.home) <= 15
                    && (f.priority[slot.target] >= 20.0 || rear >= 2.0);
                let eff_dist_cost = if is_home_recall && d > 20 {
                    20.0 * dist_w + f64::from(d - 20) * 0.85
                } else {
                    f64::from(d) * dist_w
                };
                let mut val = slot.value - eff_dist_cost + station_bonus + prev_bonus;
                if slot.cell == b.home && c == b.home {
                    val += 7.5;
                }
                if slot.target == b.home && combat {
                    val += 16.0;
                }
                if combat {
                    val += 5.2 * melee_ratio(u) - 0.62 * f.cells[slot.cell].shell;
                }
                -((val * 100.0).round() as i64)
            });

            for (uk, opt_sk) in match_res.into_iter().enumerate() {
                let i = mobile[uk];
                if let Some(sk) = opt_sk {
                    let slot = &slots[sk];
                    let d = b.distance(f.location[i], slot.cell);
                    if d <= 48
                        || opening
                        || f.priority[slot.target] > 0.0
                        || b.distance(slot.cell, b.objective) <= 6
                    {
                        goals.insert(f.w.units[i].id.clone(), slot.cell);
                        continue;
                    }
                }
                let c = f.location[i];
                let r = b.row[c].clamp(1, b.rows - 2);
                let depth = (b.depth[c] + 7).min(b.depth[b.objective]);
                goals.insert(f.w.units[i].id.clone(), b.at(depth, r));
            }
        } else {
            let total = mobile.len().min(400);
            let mut candidates = Vec::with_capacity(total * slots.len().min(512));
            for (k, &i) in mobile.iter().take(total).enumerate() {
                let c = f.location[i];
                let old = goals.get(&f.w.units[i].id).copied();
                for (s, slot) in slots.iter().enumerate() {
                    let d = b.distance(c, slot.cell);
                    if d > 42
                        && !opening
                        && f.priority[slot.target] == 0.0
                        && b.distance(slot.cell, b.objective) > 6
                    {
                        continue;
                    }
                    let combat = slot.target != slot.cell;
                    let station = f.w.units[i].deployed() && c == slot.cell;
                    let previous = old == Some(slot.cell);
                    let mut value =
                        slot.value - f64::from(d) * if opening { 1.18 } else { 1.46 };
                    if station {
                        value += 2.6;
                    }
                    if previous {
                        value += 1.8;
                    }
                    if combat {
                        value += 5.2 * melee_ratio(&f.w.units[i])
                            - 0.62 * f.cells[slot.cell].shell;
                    }
                    candidates.push(((100.0 * value) as i32, Reverse(k), Reverse(s)));
                }
            }
            let mut candidates = BinaryHeap::from(candidates);
            let mut claimed = vec![false; slots.len()];
            let mut chosen = vec![false; total];
            let mut assigned = 0;
            while let Some((_, Reverse(k), Reverse(s))) = candidates.pop() {
                if chosen[k] || claimed[s] {
                    continue;
                }
                chosen[k] = true;
                claimed[s] = true;
                goals.insert(f.w.units[mobile[k]].id.clone(), slots[s].cell);
                assigned += 1;
                if assigned == total {
                    break;
                }
            }
            for (k, &i) in mobile.iter().enumerate() {
                if !chosen.get(k).copied().unwrap_or(false) {
                    let c = f.location[i];
                    let r = b.row[c].clamp(1, b.rows - 2);
                    let depth = (b.depth[c] + 7).min(b.depth[b.objective]);
                    goals.insert(f.w.units[i].id.clone(), b.at(depth, r));
                }
            }
        }
    }

    fn assign_gun_goals(
        f: &Front<'_>,
        rear: f64,
        unaccounted_foes: usize,
        contacts: &BTreeMap<String, Contact>,
        anchor: Option<usize>,
        goals: &mut BTreeMap<String, usize>,
    ) {
        let b = f.board;
        let n_cells = b.positions.len();
        let mut value = vec![0.0; n_cells];
        let mut guns_in_range = vec![0.0; n_cells];
        let mut best_range = vec![11; n_cells];

        for &c in &f.hostile {
            let e = &f.cells[c];
            if e.foe_combat_cnt == 0 {
                continue;
            }
            let anc_b = anchor
                .map(|a| if b.distance(c, a) <= 5 { 2.4 } else { 0.0 })
                .unwrap_or(0.0);
            let weight = (e.foes.len() as f64).sqrt()
                + 5.8 * e.enemy_guns.min(2.0)
                + f.priority[c] * 0.18
                + anc_b
                + if c == b.objective { 4.2 } else { 0.0 };
            b.disk(c, ARTILLERY.range, |n, d| {
                if d >= 2 {
                    value[n] = f64::max(value[n], weight) + weight * 0.085;
                    guns_in_range[n] += e.enemy_guns;
                    best_range[n] = best_range[n].min(d);
                }
            });
        }

        let mut ghost_cells: Vec<usize> = contacts
            .values()
            .filter(|rec| !f.cells[rec.cell].seen)
            .map(|c| c.cell)
            .collect();
        ghost_cells.sort_unstable();
        ghost_cells.dedup();

        let mut claimed = vec![false; n_cells];
        let mut batteries = f.guns.clone();
        batteries.sort_by_key(|&i| (b.distance(f.location[i], b.home), i));

        let scale = (f.w.per_side_count().max(10) as f64) / 100.0;
        let rear_guns = if f.guns.len() < 6 {
            0
        } else if rear >= 1.8 {
            ((rear * 0.45).ceil() as usize + 2).min(f.guns.len() * 3 / 4)
        } else if f.w.tick < 270 && unaccounted_foes >= ((16.0 * scale).ceil() as usize).max(6) {
            (f.guns.len() / 6).min(3)
        } else {
            0
        };

        for (rank, i) in batteries.into_iter().enumerate() {
            let c = f.location[i];
            let u = &f.w.units[i];
            if rank < rear_guns {
                let mut best = None;
                b.disk(b.home, 9, |n, d| {
                    if !(3..=9).contains(&d)
                        || claimed[n]
                        || !f.cells[n].foes.is_empty()
                        || f.cells[n].foe_inf_d2
                    {
                        return;
                    }
                    let side = b.depth[n] - b.depth[b.home];
                    let x = if rear >= 1.8 {
                        side.max(-2) * 2
                    } else {
                        -(side - 6).abs() * 2
                    };
                    let score = x as f64 + value[n].min(12.0) * 2.8 + f.cells[n].cover.min(3.0)
                        - 0.56 * b.distance(c, n) as f64
                        - 8.5 * f.cells[n].enemy_near
                        - 2.0 * f.cells[n].shell
                        - 1.8 * f.cells[n].friends as f64
                        + if n == c && u.deployed() { 2.4 } else { 0.0 };
                    if best.is_none_or(|(_, prev)| score > prev) {
                        best = Some((n, score));
                    }
                });
                if let Some((n, _)) = best {
                    claimed[n] = true;
                    goals.insert(u.id.clone(), n);
                    continue;
                }
            }

            let old = goals.get(&u.id).copied();
            let local_own_guns = f
                .guns
                .iter()
                .filter(|&&g| b.distance(f.location[g], c) <= 12)
                .count() as f64;

            let mut best = c;
            let mut best_value = f64::NEG_INFINITY;
            b.disk(c, 15, |n, d| {
                let cell = &f.cells[n];
                if claimed[n]
                    || !cell.foes.is_empty()
                    || n == b.home
                    || cell.cover < 0.21
                    || cell.foe_inf_d2
                {
                    return;
                }
                let contact = value[n] > 0.0;
                let depth = b.depth[n];
                let r = b.row[n];
                let mut score = 1.55 * value[n].min(23.0) + cell.cover.min(4.0) * 0.82
                    - cell.enemy_near * 10.0
                    - cell.shell * if local_own_guns >= cell.shell * 1.15 { 1.35 } else { 2.35 }
                    - d as f64 * 1.05
                    - f64::from(cell.friends - i32::from(n == c)) * 2.8;

                if contact {
                    let overhang_bonus = if cell.shell < 0.05 { 3.6 } else { 0.0 };
                    score += (best_range[n] as f64 - 8.8) * 0.92
                        + guns_in_range[n].min(2.2) * 1.25
                        + overhang_bonus;
                } else {
                    score += f64::from(depth - b.depth[c]) * 1.95;
                    let target_row = anchor.map(|a| b.row[a]).unwrap_or(b.row[b.home]);
                    score -= (r - target_row).abs() as f64 * 0.22;
                    if ghost_cells.iter().any(|&p| b.distance(n, p) <= 10) {
                        score += 2.8;
                    }
                }
                if n == c && u.deployed() {
                    score += 1.8;
                } else if old == Some(n) || n == c {
                    score += 1.1;
                }
                if score > best_value {
                    best = n;
                    best_value = score;
                }
            });

            if best_value.is_infinite() {
                best = f
                    .infantry
                    .iter()
                    .map(|&j| f.location[j])
                    .min_by_key(|&n| (b.distance(c, n) + (f.cells[n].enemy_near * 6.0) as i32, n))
                    .unwrap_or_else(|| b.at((b.depth[c] + 6).min(b.depth[b.objective]), b.row[c]));
            }
            claimed[best] = true;
            goals.insert(u.id.clone(), best);
        }
    }

    /// 双阶段步炮耦合开火 + 防突脸提前风筝后撤（避免被敌步兵贴到 1 格后永久钉死！）
    fn fire_coupled(
        f: &mut Front<'_>,
        locked: &[bool],
        goals: &BTreeMap<String, usize>,
        out: &mut Vec<Order>,
    ) {
        let b = f.board;
        let mut adj_inf_dirs = vec![0usize; b.positions.len()];
        for &c in &f.hostile {
            let mut dirs = [false; 6];
            let mut cnt = 0;
            for &i in &f.infantry {
                if !locked[i] && b.distance(c, f.location[i]) == 1 {
                    if let Some(d) = hex_dir_toward(b.positions[c], b.positions[f.location[i]]) {
                        if !dirs[d] {
                            dirs[d] = true;
                            cnt += 1;
                        }
                    }
                }
            }
            adj_inf_dirs[c] = cnt;
        }

        let mut guns = f.guns.clone();
        guns.sort_by_key(|&i| {
            let c = f.location[i];
            let options = f
                .hostile
                .iter()
                .filter(|&&n| (2..=ARTILLERY.range).contains(&b.distance(c, n)))
                .count();
            (options, Reverse(f.w.units[i].strength as i32), i)
        });

        for i in guns {
            let c = f.location[i];
            let u = &f.w.units[i];
            let goal = goals.get(&u.id).copied().unwrap_or(c);

            // 新规防钉死风筝：敌步兵进入 2 格内（或进入 3 格内且周围缺乏友军步兵屏护）时，必须赶在敌贴到 1 格前无条件后撤一步！
            let danger_dive = f.cells[c].foe_inf_d2
                || (f.cells[c].foe_inf_d3 && f.cells[c].cover < 0.85);
            if danger_dive {
                let best_escape = b.neighbors[c]
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|&nb| {
                        f.cells[nb].foes.is_empty()
                            && f.cells[nb].enemy_near + 0.15 < f.cells[c].enemy_near
                    })
                    .max_by_key(|&nb| {
                        (
                            (f.cells[nb].cover * 10.0
                                - f.cells[nb].enemy_near * 24.0
                                - f.cells[nb].friends as f64 * 5.0) as i32,
                            nb,
                        )
                    });
                if let Some(esc) = best_escape {
                    f.reserve_step(i, esc);
                    continue;
                }
            }

            let atk = ARTILLERY.attack
                * ranged_ratio(u)
                * supply_mult(u)
                * stack_attack_efficiency(f.cells[c].friends);

            let mut target = None;
            let mut best = 0.0;
            for &n in &f.hostile {
                if f.cells[n].foe_combat_cnt == 0 {
                    continue;
                }
                let d = b.distance(c, n);
                if !(2..=ARTILLERY.range).contains(&d) {
                    continue;
                }
                let e = &f.cells[n];
                let melee_pin_bonus = if f.shot_count[n] == 0 && e.enemy_inf > 0.25 {
                    if adj_inf_dirs[n] >= 2 || n == b.home {
                        1.15 + 0.35 * (adj_inf_dirs[n].min(4) as f64)
                    } else {
                        (e.cover.min(4.0) * 0.14 + f.priority[n] * 0.03)
                            * (e.enemy_inf + e.enemy_guns).min(1.0)
                    }
                } else {
                    0.0
                };
                let counter_battery_mult = if e.enemy_guns > 0.0 {
                    1.0 + 0.09 * f64::from(ARTILLERY.range - d)
                } else {
                    1.0
                };
                let score = f.volley_value(n, atk) * counter_battery_mult
                    + melee_pin_bonus
                    + if f.shot_count[n] > 0 && e.enemy_guns > 0.0 {
                        0.15
                    } else {
                        0.0
                    };
                if score > best {
                    best = score;
                    target = Some(n);
                }
            }

            let unsafe_here = f.cells[c].enemy_near > 0.90 || f.cells[c].friends > 1;
            let safer = f.cells[goal].enemy_near + 0.45 < f.cells[c].enemy_near
                || (f.cells[c].friends > 1 && f.cells[goal].friends == 0);
            let redeploy_home = b.distance(goal, b.home) <= 9 && b.distance(c, b.home) > 15;
            let mid_step_continue = u.move_progress > 0
                && goal != c
                && best < 2.2
                && u.path
                    .first()
                    .and_then(|&p| b.cell(p))
                    .is_some_and(|step_c| {
                        f.cells[step_c].foes.is_empty() && f.cells[step_c].enemy_near < 0.85
                    });

            let shift = goal != c
                && (redeploy_home
                    || mid_step_continue
                    || (unsafe_here && safer && best < 3.6)
                    || (best < 0.82
                        && f.cells[goal].shell + 4.5 >= f.cells[c].shell
                        && f.hostile.iter().any(|&n| {
                            b.distance(goal, n) <= ARTILLERY.range
                                && f.cells[n].enemy_guns > 0.0
                                && b.distance(c, n) > ARTILLERY.range
                        })));

            if let Some(n) = target.filter(|_| !shift) {
                f.record_volley(n, atk);
                if u.bombard_target != Some(b.positions[n]) {
                    out.push(Order {
                        unit: u.id.clone(),
                        bombard: Some(b.positions[n]),
                        ..Order::default()
                    });
                }
            } else {
                f.go(i, goal);
            }
        }
    }

    /// 新规则精确近战突击 + 6 回合局部引擎克隆前瞻推演（识破真人诱敌陷阱与把握先手钉死良机）+ 侧移散开与弹性后撤。
    fn resolve_melee_and_maneuver(
        f: &mut Front<'_>,
        locked: &[bool],
        goals: &BTreeMap<String, usize>,
        prev_attacking: &BTreeSet<String>,
        art_orders: &[Order],
    ) -> BTreeSet<String> {
        let b = f.board;
        let mut next_attacking = BTreeSet::new();

        let mut unit_adj_foes = vec![0usize; f.w.units.len()];
        for &i in &f.infantry {
            let c = f.location[i];
            unit_adj_foes[i] = b.neighbors[c]
                .iter()
                .flatten()
                .filter(|&&nb| f.cells[nb].foe_combat_cnt > 0)
                .count();
        }

        let mut adjacent = vec![Vec::new(); f.hostile.len()];
        let mut choices = Vec::new();
        for (k, &c) in f.hostile.iter().enumerate() {
            for &i in &f.infantry {
                if !locked[i]
                    && can_melee(f.w, &f.w.units[i])
                    && b.distance(c, f.location[i]) == 1
                {
                    adjacent[k].push(i);
                }
            }
            if adjacent[k].is_empty() {
                continue;
            }
            if f.cells[c].foe_combat_cnt == 0 && c != b.objective {
                continue;
            }
            let (dealt, received, dirs, _, _) = f.exact_melee(c, &adjacent[k]);
            let score = dealt - 1.45 * received
                + (dirs.saturating_sub(1) as f64) * 0.25
                + f.priority[c] * 0.08
                + f.cells[c].enemy_guns.min(1.0) * 0.9;
            choices.push((score, k));
        }
        choices.sort_by(|a, b| a.0.total_cmp(&b.0).reverse().then_with(|| a.1.cmp(&b.1)));

        let mut certain_commits: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut borderline_commits: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut temp_assigned = vec![false; f.w.units.len()];

        // 记录正被我方必攻目标威胁的敌格旁侧翼（用于评估 Flank-Pin 护航钉死价值）
        let mut main_assault_flankers = BTreeSet::new();

        for (_, k) in choices {
            let c = f.hostile[k];
            adjacent[k].retain(|&i| !temp_assigned[i] && f.order[i].is_none());
            if adjacent[k].is_empty() {
                continue;
            }

            let foe = &f.cells[c];
            let (dealt, received, dirs, lead_rem, total_rem) = f.exact_melee(c, &adjacent[k]);

            if total_rem <= 0.02 {
                if c == b.home || c == b.objective || foe.shell < 4.5 {
                    let best_one = *adjacent[k]
                        .iter()
                        .max_by(|&&a, &&b_idx| {
                            f.w.units[a]
                                .strength
                                .total_cmp(&f.w.units[b_idx].strength)
                        })
                        .unwrap();
                    temp_assigned[best_one] = true;
                    certain_commits.push((c, vec![best_one]));
                }
                continue;
            }

            let threatens_our_gun = b.neighbors[c]
                .iter()
                .flatten()
                .any(|&nb| f.cells[nb].own_guns > 0);
            let emergency_pin = c == b.home
                || (foe.foe_combat_cnt == 0 && c == b.objective)
                || (foe.enemy_inf == 0.0 && foe.enemy_guns > 0.0 && (received < 0.85 || dealt * 2.8 >= lead_rem))
                || (threatens_our_gun && dealt > received * 0.85);

            let continuing = adjacent[k]
                .iter()
                .any(|&i| prev_attacking.contains(&f.w.units[i].id));
            let committed = adjacent[k]
                .iter()
                .filter(|&&i| {
                    let u = &f.w.units[i];
                    u.path.first() == Some(&b.positions[c])
                        || goals.get(&u.id).is_some_and(|&g| g == f.location[i])
                })
                .count();
            let isolated_foe = foe.enemy_near - foe.enemy_inf * 1.5 < 1.15;
            let avg_shell = adjacent[k]
                .iter()
                .map(|&i| f.cells[f.location[i]].shell)
                .sum::<f64>()
                / (adjacent[k].len() as f64);

            let guaranteed_kill = foe.foes.len() == 1 && dealt * 0.89 >= total_rem;
            let heavy_kill = dealt >= total_rem * 0.88;

            // 高置信必攻门槛
            let slam_dunk = if dirs >= 3 {
                let req = if continuing { 1.32 } else { 1.48 };
                dealt > received * req && (avg_shell < 9.0 || dealt > 1.9 || f.priority[c] > 0.0)
            } else if dirs == 2 {
                let req = if f.shot_count[c] > 0 { 1.50 } else { 1.72 };
                dealt >= 0.76
                    && dealt > received * req
                    && (committed > 0 || isolated_foe || f.priority[c] > 0.0 || continuing)
                    && (avg_shell < 8.5 || dealt > 2.0)
            } else {
                isolated_foe
                    && foe.foes.len() == 1
                    && lead_rem <= 36.0
                    && dealt > received * 1.52
                    && (committed > 0 || continuing)
            };

            // 边界候选门槛（交由 6 回合真实引擎推演定夺：识破诱敌深入陷阱 vs 把握压制突破与侧翼护航钉死！）
            let is_flank_pin_target = main_assault_flankers.contains(&c)
                && adjacent[k]
                    .iter()
                    .all(|&i| unit_adj_foes[i] == 1 && f.w.units[i].strength >= 72.0);
            let borderline = !slam_dunk
                && !emergency_pin
                && !guaranteed_kill
                && !heavy_kill
                && if dirs >= 3 {
                    dealt > received * 1.15
                } else if dirs == 2 {
                    dealt >= 0.62
                        && dealt > received * if f.shot_count[c] > 0 { 1.24 } else { 1.36 }
                } else {
                    (isolated_foe
                        && foe.foes.len() == 1
                        && lead_rem <= 52.0
                        && dealt > received * 1.26)
                        || (is_flank_pin_target && dealt > received * 0.68)
                };

            if emergency_pin || guaranteed_kill || heavy_kill || slam_dunk || borderline {
                let mut chosen_atts = adjacent[k].clone();
                if (guaranteed_kill || (foe.enemy_inf == 0.0 && dealt * 0.88 >= total_rem))
                    && chosen_atts.len() >= 3
                    && (foe.shell > 1.2 || chosen_atts.len() >= 4)
                {
                    chosen_atts.sort_by_key(|&i| {
                        let u = &f.w.units[i];
                        (i32::from(u.deployed()), -(u.strength as i32), i)
                    });
                    let mut subset = Vec::new();
                    for &cand in &chosen_atts {
                        subset.push(cand);
                        let (sub_dealt, _, _, _, _) = f.exact_melee(c, &subset);
                        if sub_dealt * 0.88 >= total_rem && subset.len() >= 2 {
                            break;
                        }
                    }
                    if subset.len() < chosen_atts.len() {
                        chosen_atts = subset;
                    }
                }

                for &i in &chosen_atts {
                    temp_assigned[i] = true;
                    // 记录可能从侧面打断我方主攻连的相邻其他敌格
                    if !prev_attacking.contains(&f.w.units[i].id) && unit_adj_foes[i] >= 2 {
                        for &nb in b.neighbors[f.location[i]].iter().flatten() {
                            if nb != c && !f.cells[nb].foes.is_empty() {
                                main_assault_flankers.insert(nb);
                            }
                        }
                    }
                }

                if emergency_pin || guaranteed_kill || heavy_kill || slam_dunk {
                    certain_commits.push((c, chosen_atts));
                } else {
                    borderline_commits.push((c, chosen_atts));
                }
            }
        }

        // 先提交高置信必攻指令
        for (c, atts) in &certain_commits {
            for &i in atts {
                f.reserve_step(i, *c);
                next_attacking.insert(f.w.units[i].id.clone());
            }
        }

        // 若存在边界交战方案，且在标准地图与确定性规模内：运行 6 回合 `World` 克隆推演验证进攻 vs 展开炮轰！
        if !borderline_commits.is_empty() {
            let press_borderline = if (b.cols * b.rows) <= 8_000 && f.w.per_side_count() <= 200 {
                Self::verify_borderline_by_rollout(
                    f,
                    &certain_commits,
                    &borderline_commits,
                    prev_attacking,
                    art_orders,
                )
            } else {
                borderline_commits.iter().all(|&(c, ref atts)| {
                    let (d, r, dirs, _, _) = f.exact_melee(c, atts);
                    dirs >= 3 || (dirs == 2 && d > r * 1.38)
                })
            };

            if press_borderline {
                for (c, atts) in &borderline_commits {
                    for &i in atts {
                        f.reserve_step(i, *c);
                        next_attacking.insert(f.w.units[i].id.clone());
                    }
                }
            }
        }

        // 贴敌未冲锋步兵的微操：1) 同格堆叠侧移散开凑新夹击面；2) 孤立被围前弹性后撤一步！
        for &i in &f.infantry.clone() {
            if locked[i] || f.order[i].is_some() {
                continue;
            }
            let c = f.location[i];
            if c == b.home || c == b.objective {
                continue;
            }

            if unit_adj_foes[i] >= 1 && f.cells[c].friends > 1 {
                let first_here = f
                    .infantry
                    .iter()
                    .copied()
                    .find(|&j| f.location[j] == c && f.order[j].is_none());
                if first_here != Some(i) {
                    let adj_enemies: Vec<usize> = b.neighbors[c]
                        .iter()
                        .flatten()
                        .copied()
                        .filter(|&nb| !f.cells[nb].foes.is_empty())
                        .collect();
                    if let Some(side_nb) = b.neighbors[c]
                        .iter()
                        .flatten()
                        .copied()
                        .filter(|&nb| {
                            f.cells[nb].foes.is_empty()
                                && f.cells[nb].friends == 0
                                && f.cells[nb].claimed == 0
                                && b.neighbors[nb]
                                    .iter()
                                    .flatten()
                                    .any(|x| adj_enemies.contains(x))
                        })
                        .min_by_key(|&nb| ((f.cells[nb].enemy_near * 10.0) as i32, nb))
                    {
                        f.reserve_step(i, side_nb);
                        continue;
                    }
                }
            }

            let dist_home = b.distance(c, b.home);
            let outnumbered_close = dist_home > 7
                && ((unit_adj_foes[i] >= 2
                    && f.cells[c].enemy_near > f.cells[c].cover * 1.45 + 0.5)
                    || (unit_adj_foes[i] == 0
                        && f.cells[c].enemy_near >= 1.35
                        && f.cells[c].enemy_near > f.cells[c].cover * 1.75 + 0.85));
            if outnumbered_close {
                if let Some(retreat_nb) = b.neighbors[c]
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|&nb| {
                        f.cells[nb].foes.is_empty()
                            && f.cells[nb].enemy_near + 0.25 < f.cells[c].enemy_near
                            && f.cells[nb].friends + f.cells[nb].claimed <= 1
                    })
                    .max_by_key(|&nb| {
                        (
                            (f.cells[nb].cover * 12.0
                                - f.cells[nb].enemy_near * 18.0
                                - f.cells[nb].shell * 3.0) as i32,
                            nb,
                        )
                    })
                {
                    f.reserve_step(i, retreat_nb);
                }
            }
        }

        next_attacking
    }

    /// 局部引擎克隆 6 回合推演：对比 Plan A（执行边界突击/侧翼钉死）与 Plan B（原地展开 ZOC 配合炮击消耗），
    /// 模拟敌方理性集火反包围与火炮溅射，防止落入真人诱敌陷阱！
    fn verify_borderline_by_rollout(
        f: &Front<'_>,
        certain_commits: &[(usize, Vec<usize>)],
        borderline_commits: &[(usize, Vec<usize>)],
        prev_attacking: &BTreeSet<String>,
        art_orders: &[Order],
    ) -> bool {
        let b = f.board;
        let me = f.me;
        let focus_cells: Vec<usize> = borderline_commits.iter().map(|&(c, _)| c).collect();

        let mut base_units: Vec<Unit> = Vec::new();
        for (idx, u) in f.w.units.iter().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            let uc = f.location[idx];
            if focus_cells
                .iter()
                .any(|&fc| b.distance(uc, fc) <= MICRO_ROLLOUT_RADIUS)
            {
                base_units.push(u.clone());
            }
        }
        if base_units.len() < 3 {
            return true;
        }
        if base_units.len() > ROLLOUT_MAX_UNITS {
            return borderline_commits.iter().all(|&(c, ref atts)| {
                let (d, r, dirs, _, _) = f.exact_melee(c, atts);
                dirs >= 3 || (dirs == 2 && d > r * 1.38)
            });
        }

        let corner_b = offset_to_axial(0, 0);
        let corner_r = offset_to_axial(b.cols - 1, b.rows - 1);
        base_units.push(sim_anchor_unit("__sim_b", Faction::Blue, corner_b));
        base_units.push(sim_anchor_unit("__sim_r", Faction::Red, corner_r));

        let run_plan = |include_borderline: bool| -> f64 {
            let mut sim = World::from_units(
                GameMode::Ext,
                b.cols,
                b.rows,
                f.w.tick,
                f.w.per_side_count(),
                base_units.clone(),
                19,
                37,
            );
            sim.disable_variance = true;
            sim.ai_external = true;
            for id in prev_attacking {
                sim.attacking.insert(id.clone());
            }
            for u in &base_units {
                if f.w.is_routing(&u.id) {
                    sim.routing.insert(u.id.clone());
                }
            }
            for u in &base_units {
                if !u.id.starts_with("__sim") {
                    if let Some(c) = b.cell(u.pos) {
                        for nb in [c]
                            .into_iter()
                            .chain(b.neighbors[c].iter().flatten().copied())
                        {
                            if f.known_dug[nb] != [0; 6] {
                                sim.tiles[nb].dug = f.known_dug[nb];
                            }
                        }
                    }
                }
            }

            // 首回合应用我方炮兵命令 + 候选近战/固守命令
            let present: BTreeSet<&str> =
                base_units.iter().map(|u| u.id.as_str()).collect();
            let mut init_orders: Vec<Order> = art_orders
                .iter()
                .filter(|o| present.contains(o.unit.as_str()))
                .cloned()
                .collect();

            let mut attacking_ids: BTreeSet<&str> = BTreeSet::new();
            for &(c, ref atts) in certain_commits {
                let tgt = b.positions[c];
                for &i in atts {
                    let id = f.w.units[i].id.as_str();
                    if present.contains(id) {
                        attacking_ids.insert(id);
                        init_orders.push(Order {
                            unit: id.to_string(),
                            path: Some(vec![tgt]),
                            ..Order::default()
                        });
                    }
                }
            }
            for &(c, ref atts) in borderline_commits {
                let tgt = b.positions[c];
                for &i in atts {
                    let id = f.w.units[i].id.as_str();
                    if !present.contains(id) {
                        continue;
                    }
                    if include_borderline {
                        attacking_ids.insert(id);
                        init_orders.push(Order {
                            unit: id.to_string(),
                            path: Some(vec![tgt]),
                            ..Order::default()
                        });
                    } else {
                        init_orders.push(Order {
                            unit: id.to_string(),
                            hold: true,
                            ..Order::default()
                        });
                    }
                }
            }
            for u in base_units
                .iter()
                .filter(|u| {
                    u.faction == me
                        && matches!(u.kind, UnitKind::Infantry | UnitKind::Cavalry)
                        && !f.w.is_routing(&u.id)
                        && !u.id.starts_with("__sim")
                })
            {
                if !attacking_ids.contains(u.id.as_str()) && !u.path.is_empty() {
                    let adj_foe = u.pos.neighbors().iter().any(|&nb| {
                        b.cell(nb).is_some_and(|nc| !f.cells[nc].foes.is_empty())
                    });
                    if adj_foe {
                        init_orders.push(Order {
                            unit: u.id.clone(),
                            hold: true,
                            ..Order::default()
                        });
                    }
                }
            }

            sim.apply_orders(me, &init_orders);
            for step in 0..MICRO_ROLLOUT_TICKS {
                if step > 0 {
                    let my_art = sim_rational_artillery(&sim, me);
                    if !my_art.is_empty() {
                        sim.apply_orders(me, &my_art);
                    }
                }
                if step % 2 == 0 {
                    let foe_ord = sim_rational_enemy(&sim, me.enemy());
                    if !foe_ord.is_empty() {
                        sim.apply_orders(me.enemy(), &foe_ord);
                    }
                }
                sim.advance();
            }
            evaluate_micro_rollout(&sim, me, b.positions[b.home], b.positions[b.objective])
        };

        let score_attack = run_plan(true);
        let score_hold = run_plan(false);
        score_attack >= score_hold - 0.15
    }
}

fn sim_anchor_unit(id: &str, faction: Faction, pos: Axial) -> Unit {
    Unit {
        id: id.to_string(),
        name: id.to_string(),
        faction,
        kind: UnitKind::Infantry,
        pos,
        strength: 100.0,
        morale: INFANTRY.max_morale,
        supply: INFANTRY.max_supply,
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

fn sim_rational_artillery(sim: &World, side: Faction) -> Vec<Order> {
    let mut foes: BTreeMap<(i32, i32), (Axial, usize, bool, f64)> = BTreeMap::new();
    for u in &sim.units {
        if u.strength <= 0.0
            || u.faction == side
            || !is_combat(u.kind)
            || u.id.starts_with("__sim")
        {
            continue;
        }
        let e = foes
            .entry((u.pos.q, u.pos.r))
            .or_insert((u.pos, 0, false, 999.0));
        e.1 += 1;
        if u.kind == UnitKind::Artillery {
            e.2 = true;
        }
        e.3 = e.3.min(u.strength);
    }
    let mut orders = Vec::new();
    if foes.is_empty() {
        return orders;
    }
    for u in &sim.units {
        if u.strength <= 0.0
            || u.faction != side
            || u.kind != UnitKind::Artillery
            || sim.is_routing(&u.id)
            || u.id.starts_with("__sim")
        {
            continue;
        }
        let best = foes
            .values()
            .filter(|&&(ep, _, _, _)| (2..=ARTILLERY.range).contains(&hex_distance(u.pos, ep)))
            .max_by(|a, b| {
                let sa = (if a.2 { 85.0 } else { 0.0 }) + (a.1 as f64) * 14.0 - a.3 * 0.15;
                let sb = (if b.2 { 85.0 } else { 0.0 }) + (b.1 as f64) * 14.0 - b.3 * 0.15;
                sa.total_cmp(&sb)
            })
            .map(|x| x.0);
        if let Some(tgt) = best {
            if u.bombard_target != Some(tgt) {
                orders.push(Order {
                    unit: u.id.clone(),
                    bombard: Some(tgt),
                    ..Order::default()
                });
            }
        }
    }
    orders
}

/// 推演中的敌方理性响应：炮火优先打我方炮兵与扎堆格，敌步兵在多面夹击或占优时立即反包围突击！
fn sim_rational_enemy(sim: &World, foe: Faction) -> Vec<Order> {
    let mut orders = sim_rational_artillery(sim, foe);
    let me = foe.enemy();
    let mut my_hexes: BTreeMap<(i32, i32), (Axial, usize, bool, f64)> = BTreeMap::new();
    for u in &sim.units {
        if u.strength <= 0.0
            || u.faction != me
            || !is_combat(u.kind)
            || u.id.starts_with("__sim")
        {
            continue;
        }
        let e = my_hexes
            .entry((u.pos.q, u.pos.r))
            .or_insert((u.pos, 0, false, 0.0));
        e.1 += 1;
        if u.kind == UnitKind::Artillery {
            e.2 = true;
        }
        e.3 = e.3.max(u.strength);
    }

    // 统计我方每格被多少个敌方方向包围
    let mut foe_dirs_on_me: BTreeMap<(i32, i32), usize> = BTreeMap::new();
    let mut foe_inf_positions: BTreeSet<(i32, i32)> = BTreeSet::new();
    for u in &sim.units {
        if u.strength > 0.0
            && u.faction == foe
            && matches!(u.kind, UnitKind::Infantry | UnitKind::Cavalry)
            && can_melee(sim, u)
            && !u.id.starts_with("__sim")
        {
            foe_inf_positions.insert((u.pos.q, u.pos.r));
        }
    }
    for &(mp, _, _, _) in my_hexes.values() {
        let dirs = mp
            .neighbors()
            .iter()
            .filter(|nb| foe_inf_positions.contains(&(nb.q, nb.r)))
            .count();
        foe_dirs_on_me.insert((mp.q, mp.r), dirs);
    }

    for u in &sim.units {
        if u.strength <= 0.0
            || u.faction != foe
            || !matches!(u.kind, UnitKind::Infantry | UnitKind::Cavalry)
            || !can_melee(sim, u)
            || u.id.starts_with("__sim")
        {
            continue;
        }
        let best_prey = u
            .pos
            .neighbors()
            .into_iter()
            .filter_map(|nb| my_hexes.get(&(nb.q, nb.r)).copied())
            .max_by_key(|&(mp, _, is_art, max_hp)| {
                let dirs = foe_dirs_on_me.get(&(mp.q, mp.r)).copied().unwrap_or(1) as i32;
                (if is_art { 200 } else { 0 }) + dirs * 35 - (max_hp as i32)
            });
        if let Some((mp, _, is_art, max_hp)) = best_prey {
            let dirs = foe_dirs_on_me.get(&(mp.q, mp.r)).copied().unwrap_or(1);
            if is_art || dirs >= 2 || max_hp <= u.strength * 0.72 {
                orders.push(Order {
                    unit: u.id.clone(),
                    path: Some(vec![mp]),
                    ..Order::default()
                });
            } else if !u.path.is_empty() {
                orders.push(Order {
                    unit: u.id.clone(),
                    hold: true,
                    ..Order::default()
                });
            }
        }
    }
    orders
}

fn evaluate_micro_rollout(sim: &World, me: Faction, my_hq: Axial, foe_hq: Axial) -> f64 {
    let mut score = 0.0;
    let mut own_stacks: BTreeMap<(i32, i32), (Axial, i32)> = BTreeMap::new();
    let mut foe_guns: Vec<Axial> = Vec::new();

    for u in &sim.units {
        if u.strength <= 0.0 || u.id.starts_with("__sim") {
            continue;
        }
        let routing = sim.is_routing(&u.id);
        if u.faction == me {
            if is_combat(u.kind) {
                let e = own_stacks.entry((u.pos.q, u.pos.r)).or_insert((u.pos, 0));
                e.1 += 1;
            }
            score += match u.kind {
                UnitKind::Infantry | UnitKind::Cavalry => {
                    u.strength
                        + 36.0
                        + u.morale * 1.2
                        + if u.deployed() { 1.6 } else { 0.0 }
                        - if routing { 26.0 } else { 0.0 }
                }
                UnitKind::Artillery => {
                    u.strength * 6.6 + 150.0 + u.morale * 1.5 - if routing { 35.0 } else { 0.0 }
                }
                UnitKind::Transport => u.strength * 0.15,
            };
            if is_combat(u.kind) && u.pos == foe_hq {
                score += 480.0;
            }
        } else {
            if u.kind == UnitKind::Artillery && !routing {
                foe_guns.push(u.pos);
            }
            score -= match u.kind {
                UnitKind::Infantry | UnitKind::Cavalry => {
                    u.strength * 1.05 + 40.0 + u.morale * 1.25 - if routing { 28.0 } else { 0.0 }
                }
                UnitKind::Artillery => {
                    u.strength * 6.8 + 155.0 + u.morale * 1.5 - if routing { 38.0 } else { 0.0 }
                }
                UnitKind::Transport => u.strength * 0.15,
            };
            if is_combat(u.kind) && u.pos == my_hq {
                score -= 900.0;
            }
        }
    }

    // 惩罚在敌炮射程内扎堆挨炸
    for &(pos, cnt) in own_stacks.values() {
        if cnt >= 2 && pos != my_hq {
            let in_art = foe_guns
                .iter()
                .any(|&gp| (2..=ARTILLERY.range).contains(&hex_distance(gp, pos)));
            score -= f64::from(cnt - 1) * if in_art { 6.5 } else { 2.5 };
        }
    }
    score
}

/// Kuhn-Munkres / Jonker-Volgenant 最短增广路全局最小代价二分图匹配（确定性，75×250 仅需 ~0.09 ms）。
fn min_cost_assign(
    n_workers: usize,
    n_slots: usize,
    mut cost_fn: impl FnMut(usize, usize) -> i64,
) -> Vec<Option<usize>> {
    if n_workers == 0 || n_slots == 0 {
        return vec![None; n_workers];
    }
    let transposed = n_workers > n_slots;
    let (rows, cols) = if transposed {
        (n_slots, n_workers)
    } else {
        (n_workers, n_slots)
    };

    let mut mat = vec![0i64; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            mat[r * cols + c] = if transposed {
                cost_fn(c, r)
            } else {
                cost_fn(r, c)
            };
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::fogged_world;
    use std::time::Instant;

    #[test]
    fn deterministic_symmetric_and_within_budget() {
        let run_once = || {
            let mut w = World::new_scaled_seeded(
                GameMode::Ext,
                Doctrine::Spearhead,
                Doctrine::Spearhead,
                100,
                1007,
                2026,
            );
            w.ai_external = true;
            let mut b = Ai::new();
            let mut r = Ai::new();
            let mut total_ms = 0.0;
            let mut worst_ms = 0.0f64;
            let ticks = 160;
            for _ in 0..ticks {
                let fb = fogged_world(&w, Faction::Blue, 11);
                let t0 = Instant::now();
                let ob = b.plan(&fb, Faction::Blue);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                total_ms += dt;
                worst_ms = worst_ms.max(dt);

                let fr = fogged_world(&w, Faction::Red, 29);
                let or = r.plan(&fr, Faction::Red);
                w.apply_orders(Faction::Blue, &ob);
                w.apply_orders(Faction::Red, &or);
                w.advance();
            }
            let b_sum: i64 = w
                .units
                .iter()
                .filter(|u| u.faction == Faction::Blue)
                .map(|u| (u.strength * 1000.0) as i64)
                .sum();
            let r_sum: i64 = w
                .units
                .iter()
                .filter(|u| u.faction == Faction::Red)
                .map(|u| (u.strength * 1000.0) as i64)
                .sum();
            (b_sum, r_sum, total_ms / f64::from(ticks), worst_ms)
        };

        let (b1, r1, avg_ms, worst_ms) = run_once();
        let (b2, r2, _, _) = run_once();
        assert_eq!((b1, r1), (b2, r2), "同种子必须 100% 确定性复现");
        assert!(avg_ms < 20.0, "平均耗时 {:.2} ms 超过 20 ms 预算", avg_ms);
        assert!(worst_ms < 80.0, "最慢单回合 {:.2} ms 超过 80 ms 预算", worst_ms);
    }

    /// 模拟真人极端战术测试：15 连贴地图底边 col 0 潜行偷家 + 2 连远端佯攻，验证零盲区雷达与比例反偷家。
    #[test]
    fn resists_human_edge_sneak_and_feint() {
        let mut w = World::new_scaled_seeded(
            GameMode::Ext,
            Doctrine::Spearhead,
            Doctrine::Spearhead,
            100,
            42,
            99,
        );
        w.ai_external = true;
        let mut gemini = Ai::new();
        let blue_hq = headquarters(w.cols, w.rows, Faction::Blue);

        for _ in 0..420 {
            let fb = fogged_world(&w, Faction::Blue, 11);
            let ob = gemini.plan(&fb, Faction::Blue);

            // 模拟真人红方：15 个连沿极北边 row 0 一直摸到 col 1 再折向蓝方大本营，2 个连在南边 row 62 佯攻，其余在后方死守
            let mut red_orders = Vec::new();
            let red_inf: Vec<&Unit> = w
                .units
                .iter()
                .filter(|u| u.faction == Faction::Red && u.kind == UnitKind::Infantry && u.strength > 0.0)
                .collect();
            for (idx, u) in red_inf.iter().enumerate() {
                let (c, r) = axial_to_offset(u.pos);
                if idx < 15 {
                    let goal = if c > 2 && r < 15 {
                        offset_to_axial(1, 0)
                    } else {
                        blue_hq
                    };
                    if u.path.last() != Some(&goal) {
                        red_orders.push(Order {
                            unit: u.id.clone(),
                            move_to: Some(goal),
                            ..Order::default()
                        });
                    }
                } else if idx < 17 {
                    let feint = offset_to_axial(22, w.rows - 2);
                    if u.path.last() != Some(&feint) {
                        red_orders.push(Order {
                            unit: u.id.clone(),
                            move_to: Some(feint),
                            ..Order::default()
                        });
                    }
                }
            }
            w.apply_orders(Faction::Blue, &ob);
            w.apply_orders(Faction::Red, &red_orders);
            w.advance();
            if w.winner.is_some() {
                break;
            }
        }
        assert_ne!(
            w.winner,
            Some(Faction::Red),
            "绝不能被真人 15 连贴底边偷家得手！win_reason={}",
            w.win_reason
        );
        assert!(w.hq_hold[1] < 40, "敌军在大本营上停留过久：{}", w.hq_hold[1]);
    }

    /// 模拟真人猎炮冲锋 + 集中三面围点：验证火炮提前风筝防钉死与局部反包抄能力。
    #[test]
    fn resists_human_artillery_dive_and_pincer() {
        let mut w = World::new_scaled_seeded(
            GameMode::Ext,
            Doctrine::Spearhead,
            Doctrine::Spearhead,
            100,
            77,
            123,
        );
        w.ai_external = true;
        let mut gemini = Ai::new();

        for _ in 0..320 {
            let fb = fogged_world(&w, Faction::Blue, 11);
            let ob = gemini.plan(&fb, Faction::Blue);

            // 真人红方策略：视野内看见蓝方火炮就派 20 个步兵连直扑火炮，其余全军加 20 门炮集中猛围蓝方最靠前的一个孤立步兵连
            let fr = fogged_world(&w, Faction::Red, 29);
            let vis_blue_guns: Vec<Axial> = fr
                .units
                .iter()
                .filter(|u| u.faction == Faction::Blue && u.kind == UnitKind::Artillery)
                .map(|u| u.pos)
                .collect();
            let vis_blue_point: Option<Axial> = fr
                .units
                .iter()
                .filter(|u| u.faction == Faction::Blue && u.kind == UnitKind::Infantry)
                .max_by_key(|u| axial_to_offset(u.pos).0)
                .map(|u| u.pos);

            let mut red_orders = Vec::new();
            let mut diver_cnt = 0;
            for u in fr.units.iter().filter(|u| u.faction == Faction::Red && u.strength > 0.0) {
                if u.kind == UnitKind::Infantry {
                    if diver_cnt < 20 && !vis_blue_guns.is_empty() {
                        diver_cnt += 1;
                        let g_tgt = *vis_blue_guns
                            .iter()
                            .min_by_key(|&&gp| hex_distance(u.pos, gp))
                            .unwrap();
                        red_orders.push(Order {
                            unit: u.id.clone(),
                            move_to: Some(g_tgt),
                            ..Order::default()
                        });
                    } else if let Some(pt) = vis_blue_point {
                        red_orders.push(Order {
                            unit: u.id.clone(),
                            move_to: Some(pt),
                            ..Order::default()
                        });
                    } else {
                        let mid = offset_to_axial(w.cols / 2, axial_to_offset(u.pos).1);
                        if u.path.last() != Some(&mid) {
                            red_orders.push(Order {
                                unit: u.id.clone(),
                                move_to: Some(mid),
                                ..Order::default()
                            });
                        }
                    }
                } else if let Some(pt) = vis_blue_point {
                    let d = hex_distance(u.pos, pt);
                    if (2..=ARTILLERY.range).contains(&d) {
                        red_orders.push(Order {
                            unit: u.id.clone(),
                            bombard: Some(pt),
                            ..Order::default()
                        });
                    } else {
                        red_orders.push(Order {
                            unit: u.id.clone(),
                            move_to: Some(pt),
                            ..Order::default()
                        });
                    }
                }
            }

            w.apply_orders(Faction::Blue, &ob);
            w.apply_orders(Faction::Red, &red_orders);
            w.advance();
            if w.winner.is_some() {
                break;
            }
        }

        let blue_str: f64 = w
            .units
            .iter()
            .filter(|u| u.faction == Faction::Blue)
            .map(|u| u.strength)
            .sum();
        let red_str: f64 = w
            .units
            .iter()
            .filter(|u| u.faction == Faction::Red)
            .map(|u| u.strength)
            .sum();
        let blue_guns = w
            .units
            .iter()
            .filter(|u| u.faction == Faction::Blue && u.kind == UnitKind::Artillery)
            .count();
        assert!(
            blue_str > red_str * 1.15 && blue_guns >= 15,
            "对抗真人猎炮+围点应明显占优且保住炮群：blue_str={:.0} red_str={:.0} blue_guns={}",
            blue_str,
            red_str,
            blue_guns
        );
    }
}
