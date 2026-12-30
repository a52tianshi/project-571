//! AI 擂台选手「Hermes」（id: `ai-hermes`）。
//! 只用 `plan()` 传进来的（迷雾还原的）局面，不看任何隐藏信息。
//!
//! 新规则（组织度 4.5 + 补给/骑兵/运输队 4.6）下的适配：
//! 1. **兵种分类修正**：以前“不是步兵就归炮兵”，会把骑兵派去炮击、给运输队下命令（全被拒收）。
//!    现在 步兵+骑兵 → 近战编组（骑兵当快步兵，速度 6 每回合 1 格），只有炮兵吃炮击命令，
//!    **运输队一律不下命令**（引擎自动调度），也不计入堆叠/威胁/友军掩护。
//! 2. **溃退 / 低组织度**：`World::is_routing(id)` 的连不下命令、不进战斗编组；组织度低于上限 30%
//!    （引擎不让发起近战）的连排进 `resting`，撤到 8 格内最近的「4 格内无敌军」的格子休整，
//!    组织度回到 30% 以上自动归队。实测「原地待命」明显更差（62% vs 83%），必须后撤。
//! 3. **补给进估算**：`supply_factor` 乘进近战攻方/守方反击和炮兵火力；补给<50% 攻击打折，
//!    敌方运输队不计入 `enemy_inf`（它是 4 防的软目标，也不是威胁）。近战主守军只在战斗单位里挑。
//!    第 7 轮补上：溃退中的敌连反击按规则 4.5 只剩一半（`ROUT_RETURN_FIRE`），以前按满血估反击，
//!    会把能收掉的溃兵当成硬骨头放过。
//! 4. **失联搜索**：第 1000 回合后若既看不到敌方战斗单位也没有 48 回合内的情报，全军按 12 格网格
//!    撒出去搜索（专治残敌躲角落拖到 3000 回合和局）；情报记忆不再记录运输队；我军少于 5 个连时
//!    不再留大本营守备（原来最后一个连会被锁死在老家）。
//!
//! 第 4 轮（旧规则）的核心没变：`RATIO`=1.60 只有杀伤/损失比过线的仗才打（1.45/1.40 在无随机浮动
//! 屏幕里更亮眼，但带随机浮动的正式赛掉点，仍固定 1.60）；炮兵端炮优先（敌炮权重 8.5）、贴着友军
//! 站（cover ×1.6）、大本营刺猬阵 + 隔行战线 + 双翼钳击；近战估算按规则 4.3 逐项复刻，含炮击拆壕、
//! 压制减半、夹击 +20%、反击按攻方连数平摊 ×1.37。曾试过给敌运输队加炮兵目标权重（-13%）、
//! 炮火省弹（-4%）、骑兵专截运输队（-4%）、提前到 45% 组织度换防（-27%）、补给<50% 换防（-50%）：
//! 都被数据否掉，已退回。
//!
//! 结构：
//! - **统一竞价**：每 4 回合重新生成“进攻位 / 2 格外火力位 / 大本营守备 / 散兵侦察位 / 战线推进位 /
//!   敌方大本营抢占位”，每个连按“价值 − 距离”竞标一格。
//! - **端炮优先**：步兵进攻位的价值里敌方炮兵按 9.0×门数计，炮兵目标权重敌炮 8.5。
//! - **炮兵贴着自己人站**：炮位评分里“周围我方步兵兵力”（cover）权重 1.6；老家留 2 门炮看门。
//! - **进攻位偏好工事薄的一面**；**大本营守备** 3 个连（敌人在老家 3 格内加到 5 个连）。
//! - **迷雾**：只用看得见的部队 + 最近 48 回合的情报记忆（`contacts`，只记战斗单位）。

use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub const ID: &str = "ai-hermes";
/// 写这个 AI 的模型。
pub const MODEL: &str = "DeepSeek V4.1 Flash";
pub const NAME: &str = "ai-hermes（DeepSeek V4.1 Flash）";

/// 进攻门槛：杀伤/损失比超过这个值才冲（调参用，交付前固定）。
const RATIO: f64 = 1.60;

#[derive(Default)]
pub struct Ai {
    board: Board,
    goals: HashMap<String, usize>,
    contacts: HashMap<String, Contact>,
    guard: Vec<String>,
    reserve: Vec<(String, usize)>,
    alert_until: i32,
    rear_strength: f64,
    sentries: Vec<(String, usize)>,
}

struct Contact {
    cell: usize,
    tick: i32,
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
    blue: bool,
    objective: usize,
}

impl Board {
    fn new(w: &World, me: Faction) -> Self {
        let mut board = Self {
            cols: w.cols,
            blue: me == Faction::Blue,
            rows: w.rows,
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
                .push(neighbors_for(p, me).map(|n| board.cell(n).filter(|_| !w.terrain.cliff(p, n))));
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

    fn cell(&self, p: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(p);
        (c >= 0 && c < self.cols && r >= 0 && r < self.rows).then_some((r * self.cols + c) as usize)
    }

    fn at(&self, depth: i32, row: i32) -> usize {
        let c = depth.clamp(0, self.cols - 1);
        let r = row.clamp(0, self.rows - 1);
        if self.blue {
            (r * self.cols + c) as usize
        } else {
            ((self.rows - 1 - r) * self.cols + self.cols - 1 - c) as usize
        }
    }

    fn distance(&self, a: usize, b: usize) -> i32 {
        hex_distance(self.positions[a], self.positions[b])
    }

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

#[derive(Default)]
struct Cell {
    friends: i32,
    foes: Vec<usize>,
    enemy_inf: f64,
    enemy_guns: f64,
    enemy_near: f64,
    shell: f64,
    cover: f64,
    zoc: bool,
    seen: bool,
    claimed: i32,
}

struct Front<'a> {
    w: &'a World,
    board: &'a Board,
    cells: Vec<Cell>,
    location: Vec<usize>,
    infantry: Vec<usize>,
    resting: Vec<usize>,
    guns: Vec<usize>,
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

fn move_one(out: &mut Vec<Order>, u: &Unit, next: Axial) {
    if u.path.first() != Some(&next) || u.path.len() != 1 {
        out.push(Order {
            unit: u.id.clone(),
            path: Some(vec![next]),
            ..Order::default()
        });
    }
}

fn hold(out: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        out.push(Order {
            unit: u.id.clone(),
            hold: true,
            ..Order::default()
        });
    }
}

fn damage(atk: f64, def: f64) -> f64 {
    (atk.min(def) * 0.14 + (atk - def).max(0.0) * 0.38).max(1.5) * LETHALITY_FACTOR
}

fn ratio(u: &Unit) -> f64 {
    (u.strength / tpl(u.kind).max_strength).max(0.25)
}

/// 补给对攻击的倍率（1 / 0.25..1），只影响攻击不影响防御。
fn supply_mult(u: &Unit) -> f64 {
    supply_factor(u.supply, tpl(u.kind).max_supply)
}

/// 组织度低于上限 30% 的连不能发起近战（引擎会拦住），别给它排进攻任务。
fn can_attack(u: &Unit) -> bool {
    u.morale >= tpl(u.kind).max_morale * ORG_ATTACK_MIN_FRAC
}

#[derive(Clone, Copy)]
struct Slot {
    cell: usize,
    target: usize,
    value: f64,
}

impl<'a> Front<'a> {
    fn new(w: &'a World, me: Faction, board: &'a Board) -> Self {
        let n = board.positions.len();
        let count = w.units.len();
        let mut f = Self {
            w,
            board,
            cells: (0..n).map(|_| Cell::default()).collect(),
            location: w.units.iter().map(|u| board.cell(u.pos).unwrap()).collect(),
            infantry: Vec::new(),
            resting: Vec::new(),
            guns: Vec::new(),
            hostile: Vec::new(),
            damage: vec![0.0; count],
            shot_count: vec![0; n],
            order: vec![None; count],
            priority: vec![0.0; n],
            path_budget: 24_000,
            search_cost: vec![0; n],
            search_parent: vec![0; n],
            search_stamp: vec![0; n],
            search_id: 0,
        };
        for (i, u) in w.units.iter().enumerate().filter(|(_, u)| u.strength > 0.0) {
            let c = f.location[i];
            if u.faction == me {
                // 运输队由引擎调度、溃退中的连不听指挥：两者都不下命令、也不算进战斗编组。
                if !is_combat(u.kind) || w.is_routing(&u.id) {
                    continue;
                }
                f.cells[c].friends += 1;
                match u.kind {
                    UnitKind::Artillery => f.guns.push(i),
                    _ if can_attack(u) => f.infantry.push(i),
                    _ => f.resting.push(i),
                }
            } else {
                if f.cells[c].foes.is_empty() {
                    f.hostile.push(c);
                }
                f.cells[c].foes.push(i);
                match u.kind {
                    UnitKind::Artillery => f.cells[c].enemy_guns += ratio(u),
                    UnitKind::Transport => {}
                    kind => {
                        f.cells[c].enemy_inf += ratio(u);
                        if u.deployed() && is_combat(kind) {
                            for &n in board.neighbors[c].iter().flatten() {
                                f.cells[n].zoc = true;
                            }
                        }
                    }
                }
            }
        }
        for &c in &f.hostile {
            let guns = f.cells[c].enemy_guns;
            let inf = f.cells[c].enemy_inf;
            if guns > 0.0 {
                let salvo = guns * stack_attack_efficiency(f.cells[c].foes.len() as i32);
                board.disk(c, 10, |n, d| {
                    if d >= 2 {
                        f.cells[n].shell += salvo;
                    }
                });
            }
            if inf > 0.0 {
                board.disk(c, 4, |n, d| {
                    f.cells[n].enemy_near += inf * [1.5, 1.0, 0.65, 0.32, 0.15][d as usize];
                });
            }
            let home = board.distance(c, board.home);
            let depth = board.depth[c] - board.depth[board.home];
            f.priority[c] = if c == board.home {
                52.0
            } else if home <= 13 {
                28.0 - f64::from(home) * 0.8
            } else if depth <= 25 && (home <= 22 || inf >= 2.0) {
                10.0
            } else {
                0.0
            };
        }
        for &i in &f.infantry {
            let c = f.location[i];
            let strength = ratio(&w.units[i]);
            board.disk(c, 4, |n, d| {
                f.cells[n].cover += strength * [1.0, 1.0, 0.7, 0.42, 0.22][d as usize];
            });
        }
        f
    }

    fn reserve_step(&mut self, i: usize, n: usize) {
        self.order[i] = Some(n);
        if n != self.location[i] {
            self.cells[n].claimed += 1;
        }
    }

    fn route_cost(&self, i: usize, c: usize, n: usize, goal: usize) -> i32 {
        let unit = &self.w.units[i];
        let cell = &self.cells[n];
        let gun = unit.kind == UnitKind::Artillery;
        let shell = (cell.shell * if gun { 8.0 } else { 1.35 }) as i32;
        let threat = (cell.enemy_near * if gun { 24.0 } else { 2.5 }) as i32;
        let congestion = (cell.friends + cell.claimed - 1).max(0).min(6);
        let slow = if cell.zoc && self.cells[c].zoc { 9 } else { 0 };
        let extra = if n == goal {
            0
        } else {
            congestion * if gun { 5 } else { 3 }
        };
        let climb = self.w.terrain.climb(self.board.positions[c], self.board.positions[n]) * 10 / 6;
        10 + climb + shell + threat + slow + extra
    }

    fn go(&mut self, i: usize, goal: usize) {
        let from = self.location[i];
        if from == goal {
            self.reserve_step(i, from);
            return;
        }
        let old_step = self.w.units[i]
            .path
            .first()
            .and_then(|&p| self.board.cell(p));
        let gun = self.w.units[i].kind == UnitKind::Artillery;
        let local = self.board.neighbors[from]
            .iter()
            .flatten()
            .copied()
            .filter(|&n| self.cells[n].foes.is_empty())
            .min_by_key(|&n| {
                self.board.distance(n, goal) * 12 + self.route_cost(i, from, n, goal)
                    - if Some(n) == old_step { 8 } else { 0 }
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

        // 限长搜索绕开已知敌占格。远距离只求下一步，避免为每个连重算全图。
        self.search_id += 1;
        let stamp = self.search_id;
        self.search_stamp[from] = stamp;
        self.search_cost[from] = 0;
        let mut queue = BinaryHeap::from([Reverse((distance * 14, 0, from))]);
        let mut best = from;
        let mut best_score = distance * 17 + 22;
        let limit = self.path_budget.min(if gun { 180 } else { 115 });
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
                        8
                    } else {
                        0
                    };
                if self.search_stamp[n] != stamp || next < self.search_cost[n] {
                    self.search_stamp[n] = stamp;
                    self.search_cost[n] = next;
                    self.search_parent[n] = c;
                    queue.push(Reverse((next + self.board.distance(n, goal) * 14, next, n)));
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

    fn mark_vision(&mut self) {
        let mut observers = self
            .infantry
            .iter()
            .chain(&self.guns)
            .map(|&i| self.location[i])
            .collect::<Vec<_>>();
        observers.sort_unstable();
        observers.dedup();
        for c in observers {
            self.board
                .disk(c, self.w.vision(), |n, _| self.cells[n].seen = true);
        }
    }

    fn volley(&self, target: usize, attack: f64) -> f64 {
        let mut value = 0.0;
        for &j in &self.cells[target].foes {
            let e = &self.w.units[j];
            let amount = damage(attack, tpl(e.kind).defense * ratio(e))
                * entrench_factor_art(e.entrench)
                * if e.deployed() {
                    DEPLOYED_ART_FACTOR
                } else {
                    1.0
                };
            let left = e.strength - self.damage[j];
            if left <= 0.0 {
                continue;
            }
            let (weight, horizon) = if e.kind == UnitKind::Artillery {
                (8.5, 16.0)
            } else {
                (1.0, 13.0)
            };
            let projected = amount * horizon;
            let completion = (self.damage[j] * horizon / e.strength).min(1.0);
            value += weight
                * (amount.min(left) * (1.0 + 0.8 * completion)
                    + 0.27 * amount * (projected / left.max(0.2)).min(2.0));
        }
        value
    }

    fn record_volley(&mut self, target: usize, attack: f64) {
        self.shot_count[target] += 1;
        for &j in &self.cells[target].foes {
            let e = &self.w.units[j];
            self.damage[j] += damage(attack, tpl(e.kind).defense * ratio(e))
                * entrench_factor_art(e.entrench)
                * if e.deployed() {
                    DEPLOYED_ART_FACTOR
                } else {
                    1.0
                };
        }
    }

    /// 精确复刻 `docs/rules.md` 4.3 的近战结算，返回（本回合对守军主连的杀伤, 攻方合计挨的反击）。
    ///
    /// - 每个攻方连**各算一份**伤害（残血 × 本格堆叠效率 × 夹击加成），对守方主守军的防御比，
    ///   工事按这个连自己来袭的方向算——所以从背后打进来的不吃工事；
    /// - 夹击加成 = 1 + 20% ×（不同来袭格子数 − 1）；
    /// - 守军每个连的反击**按攻方连数平分**，攻方再多挨 1.37 倍；被炮火压制的守军反击减半。
    fn melee(&self, target: usize, units: &[usize]) -> (f64, f64) {
        let defenders = &self.cells[target].foes;
        let pick = |combat_only: bool| {
            defenders
                .iter()
                .copied()
                .filter(|&j| !combat_only || is_combat(self.w.units[j].kind))
                .max_by(|&a, &b| {
                    (self.w.units[a].strength - self.damage[a])
                        .total_cmp(&(self.w.units[b].strength - self.damage[b]))
                })
        };
        let Some(lead) = pick(true).or_else(|| pick(false)) else {
            return (0.0, 0.0);
        };
        let enemy = &self.w.units[lead];
        let template = tpl(enemy.kind);
        let eff_def =
            template.defense * ((enemy.strength - self.damage[lead]) / template.max_strength).max(0.25);
        let def_cnt = defenders.len() as i32;
        let suppressed = self.shot_count[target] > 0;
        let def_fire: Vec<f64> = defenders
            .iter()
            .map(|&j| {
                let u = &self.w.units[j];
                if u.strength <= self.damage[j] {
                    0.0
                } else {
                    tpl(u.kind).attack
                        * ratio(u)
                        * supply_mult(u)
                        * stack_attack_efficiency(def_cnt)
                        * if suppressed { SUPPRESSED_RETURN_FIRE } else { 1.0 }
                        // 溃退中的守军反击减半（规则 4.5），别把它当满血威胁估反击。
                        * if self.w.is_routing(&u.id) {
                            ROUT_RETURN_FIRE
                        } else {
                            1.0
                        }
                }
            })
            .collect();
        let dug: [i32; 6] = self.w.tiles[target]
            .dug
            .map(|v| (v - BOMBARD_DIG_LOSS * i32::from(self.shot_count[target])).max(0));
        let mut directions = [false; 6];
        let mut count = 0;
        for &i in units {
            if let Some(d) = hex_dir_toward(enemy.pos, self.w.units[i].pos) {
                if !directions[d] {
                    directions[d] = true;
                    count += 1;
                }
            }
        }
        let flank = 1.0 + 0.2 * (count as f64 - 1.0);
        let n_att = units.len().max(1) as f64;
        let mut dealt = 0.0;
        let mut received = 0.0;
        for &i in units {
            let u = &self.w.units[i];
            let c = self.location[i];
            let atk = tpl(u.kind).attack
                * ratio(u)
                * supply_mult(u)
                * stack_attack_efficiency(self.cells[c].friends)
                * flank;
            let tv = hex_dir_toward(enemy.pos, u.pos).map_or(0, |d| trench_from(&dug, d));
            dealt += damage(atk, eff_def) * entrench_factor(tv);
            let my_def = tpl(u.kind).defense * ratio(u);
            let back: f64 = def_fire.iter().map(|&f| damage(f, my_def)).sum();
            received += back / n_att * ATTACKER_LOSS_FACTOR * entrench_factor(u.entrench);
        }
        (dealt, received)
    }
}

impl Ai {
    pub fn new() -> Self {
        Self::default()
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.alert_until = -1;
        self.board = Board::new(w, me);
        let board = &self.board;
        let mut infantry: Vec<_> = w
            .units
            .iter()
            .filter(|u| u.faction == me && u.kind == UnitKind::Infantry && u.strength > 0.0)
            .collect();
        infantry.sort_by_key(|u| hex_distance(u.pos, board.positions[board.home]));
        let guard = if infantry.len() >= 35 { 3 } else { 1 };
        for u in infantry.iter().take(guard) {
            self.guard.push(u.id.clone());
        }
        infantry.drain(..guard.min(infantry.len()));
        let watch = (infantry.len() / 12).min((w.rows / 8) as usize).min(10);
        for k in 0..watch {
            let row = if k == 0 {
                3
            } else if k + 1 == watch {
                w.rows - 4
            } else {
                ((2 * k + 1) as i32 * w.rows / (2 * watch) as i32).clamp(2, w.rows - 3)
            };
            let depth = board.depth[board.home] + if k == 0 || k + 1 == watch { 24 } else { 17 };
            let post = board.at(depth, row);
            if let Some((n, _)) = infantry
                .iter()
                .enumerate()
                .min_by_key(|(_, u)| hex_distance(u.pos, board.positions[post]))
            {
                self.sentries
                    .push((infantry.swap_remove(n).id.clone(), post));
            }
        }
        let reserve = (infantry.len() / 8).min(14);
        for k in 0..reserve {
            let row = board.row[board.home] + (k as i32 - reserve as i32 / 2) * 4;
            let post = board.at(board.depth[board.home] + 11 + (k % 2) as i32 * 4, row);
            if let Some((n, _)) = infantry
                .iter()
                .enumerate()
                .min_by_key(|(_, u)| hex_distance(u.pos, board.positions[post]))
            {
                self.reserve
                    .push((infantry.swap_remove(n).id.clone(), post));
            }
        }
    }

    fn home_alert(f: &mut Front<'_>, alert_until: &mut i32, rear_strength: &mut f64) -> f64 {
        let tick = f.w.tick;
        let mut strength = 0.0;
        let mut close = false;
        let b = f.board;
        for &c in &f.hostile {
            let distance = b.distance(b.home, c);
            let behind = b.depth[c] <= b.depth[b.home] + 25;
            let flank = (b.row[c] - b.row[b.home]).abs() >= b.rows / 4;
            if distance <= 20 || behind && flank && distance <= 38 {
                let mass = f.cells[c].enemy_inf + 0.8 * f.cells[c].enemy_guns;
                strength += mass * if distance <= 20 { 1.0 } else { 0.48 };
                f.priority[c] = f.priority[c].max(12.0 + f64::from((26 - distance).max(0)) * 0.78);
                close |= distance <= 13;
            }
        }
        if strength >= 1.2 || close {
            *alert_until = tick + if close { 32 } else { 20 };
            *rear_strength = strength;
        } else if tick > *alert_until {
            *rear_strength = 0.0;
        }
        *rear_strength
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        if self.board.positions.is_empty() {
            self.form(w, me);
        }
        let mut f = Front::new(w, me, &self.board);
        let rear = Self::home_alert(&mut f, &mut self.alert_until, &mut self.rear_strength);
        let mut out = Vec::new();
        let home = f.board.home;
        let objective = f.board.objective;
        let breach = f.hostile.iter().any(|&c| f.board.distance(home, c) <= 3);
        let regroup = self.goals.is_empty() || w.tick % 4 == 0 || breach;
        if regroup {
            f.mark_vision();
            self.contacts
                .retain(|_, rec| w.tick - rec.tick <= 48 && !f.cells[rec.cell].seen);
            for &c in &f.hostile {
                for &i in &f.cells[c].foes {
                    if !is_combat(w.units[i].kind) {
                        continue;
                    }
                    self.contacts.insert(
                        w.units[i].id.clone(),
                        Contact {
                            cell: c,
                            tick: w.tick,
                        },
                    );
                }
            }
        }

        let hunt = w.tick >= 1000
            && f.hostile
                .iter()
                .all(|&c| f.cells[c].enemy_inf == 0.0 && f.cells[c].enemy_guns == 0.0)
            && self.contacts.is_empty();
        let mut locked = vec![false; w.units.len()];
        self.guard
            .retain(|id| f.infantry.iter().any(|&i| w.units[i].id == *id));
        let guard_size = if hunt {
            0
        } else if f.infantry.len() >= 25 {
            if breach { 5 } else { 3 }
        } else {
            usize::from(f.infantry.len() >= 5)
        };
        self.guard.truncate(guard_size.max(1));
        if hunt || guard_size == 0 {
            self.guard.clear();
        } else if self.guard.len() < guard_size {
            let nearest = f
                .infantry
                .iter()
                .copied()
                .filter(|&i| !self.guard.contains(&w.units[i].id))
                .min_by_key(|&i| {
                    f.board.distance(home, f.location[i])
                        + ((100.0 - w.units[i].strength) / 10.0) as i32
                });
            if let Some(i) = nearest {
                self.guard.push(w.units[i].id.clone());
            }
        }

        let in_danger = rear > 0.0;
        let keep_watch = f.infantry.len() >= 18
            && !hunt
            && (w.tick < 450
                || f.hostile
                    .iter()
                    .any(|&e| f.board.depth[e] < f.board.cols / 2));
        if regroup && keep_watch && !in_danger {
            for k in 0..self.sentries.len() {
                let (id, post) = &self.sentries[k];
                if f.infantry.iter().any(|&i| w.units[i].id == *id) {
                    continue;
                }
                let next = f
                    .infantry
                    .iter()
                    .copied()
                    .filter(|&i| f.cells[f.location[i]].enemy_near < 0.5)
                    .filter(|&i| {
                        !self.guard.contains(&w.units[i].id)
                            && !self.sentries.iter().any(|(id, _)| w.units[i].id == *id)
                    })
                    .min_by_key(|&i| {
                        f.board.distance(f.location[i], *post)
                            + ((100.0 - w.units[i].strength) / 8.0) as i32
                    });
                if let Some(i) = next {
                    self.sentries[k].0.clone_from(&w.units[i].id);
                }
            }
        }

        let mut occupiers: Vec<_> = f
            .infantry
            .iter()
            .copied()
            .filter(|&i| f.location[i] == objective)
            .collect();
        let defense = if f.cells[objective].enemy_near > 1.5 || f.cells[objective].shell > 5.0 {
            4
        } else {
            2
        };
        occupiers.sort_by_key(|&i| Reverse(w.units[i].strength as i32));
        if hunt {
            occupiers.clear();
        }
        occupiers.truncate(defense);
        // 大本营守备：3 个连叠在老家格上（两个连一起反击时反击量 1.64 倍，要打穿得先啃掉 300 兵），
        // 老家格被人踩了就走下面的 assaults（`c == b.home` 是强制进攻），成员一定会去夺回来。
        for i in f.infantry.clone() {
            let u = &w.units[i];
            let c = f.location[i];
            if self.guard.iter().any(|g| g == &u.id) && f.cells[home].foes.is_empty() {
                locked[i] = true;
                f.go(i, home);
            } else if occupiers.contains(&i) {
                locked[i] = true;
                f.reserve_step(i, c);
            } else if keep_watch
                && !in_danger
                && let Some(&(_, post)) = self.sentries.iter().find(|(id, _)| *id == u.id)
                && f.cells[post].enemy_near < 0.65
            {
                locked[i] = true;
                f.go(i, post);
            } else if !in_danger
                && w.tick < 320
                && f.infantry.len() >= 24
                && let Some(&(_, post)) = self.reserve.iter().find(|(id, _)| *id == u.id)
                && f.cells[c].enemy_near < 0.5
            {
                locked[i] = true;
                f.go(i, post);
            }
        }

        if regroup {
            Self::infantry_goals(&f, &locked, rear, &self.contacts, &mut self.goals);
            Self::gun_goals(&f, rear, &self.contacts, &mut self.goals);
        }
        if hunt {
            // 失联（敌人躲起来拖和局）：全图分格搜索，别原地蹲到 3000 回合。
            let cols_n = ((f.board.cols - 1) / 12).max(1);
            let rows_n = ((f.board.rows - 1) / 12).max(1);
            let posts = cols_n * rows_n;
            let phase = (w.tick / 60) as usize;
            for (k, &i) in f.infantry.iter().enumerate() {
                if locked[i] {
                    continue;
                }
                let idx = (phase * 7 + k * 13 + k * k) % posts as usize;
                let depth = 6 + (idx % cols_n as usize) as i32 * 12;
                let row = 6 + (idx / cols_n as usize) as i32 * 12;
                let cell = f.board.at(depth, row);
                if f.cells[cell].foes.is_empty() {
                    self.goals.insert(w.units[i].id.clone(), cell);
                }
            }
        }
        Self::fire(&mut f, &locked, &self.goals, &mut out);
        Self::assaults(&mut f, &locked, &self.goals);
        for i in f.infantry.clone() {
            if f.order[i].is_none() {
                let from = f.location[i];
                let goal = self.goals.get(&w.units[i].id).copied().unwrap_or(from);
                f.go(i, goal);
            }
        }
        // 组织度过低不能进攻的连撤到安静处休整，组织度回到 30% 以上自然归队。
        for i in f.resting.clone() {
            let c = f.location[i];
            if f.cells[c].enemy_near < 0.3 {
                f.reserve_step(i, c);
                continue;
            }
            let mut best = c;
            let mut best_score = f64::INFINITY;
            f.board.disk(c, 8, |n, d| {
                let cell = &f.cells[n];
                if !cell.foes.is_empty() || cell.enemy_near >= 0.3 || n == home {
                    return;
                }
                let score = f64::from(d) * 10.0
                    + f64::from(f.board.distance(n, home)) * 0.4
                    + cell.enemy_near * 30.0
                    + cell.shell * 1.5;
                if score < best_score {
                    best_score = score;
                    best = n;
                }
            });
            f.go(i, best);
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

    fn infantry_goals(
        f: &Front<'_>,
        locked: &[bool],
        rear: f64,
        contacts: &HashMap<String, Contact>,
        goals: &mut HashMap<String, usize>,
    ) {
        let b = f.board;
        let mobile: Vec<_> = f.infantry.iter().copied().filter(|&i| !locked[i]).collect();
        if mobile.is_empty() {
            return;
        }
        let mut slots = Vec::new();
        let mut load = vec![0; b.positions.len()];
        let mut enemies = f.hostile.clone();
        enemies.sort_by_key(|&c| {
            Reverse((f.priority[c] * 10.0 + f.cells[c].enemy_guns * 35.0) as i32)
        });
        let mut support = Vec::new();
        for target in enemies {
            let e = &f.cells[target];
            let close = e.cover >= 0.65;
            let importance = f.priority[target]
                + 9.0 * e.enemy_guns.min(2.0)
                + if target == b.objective { 18.0 } else { 0.0 };
            let exposed = (e.enemy_near - 1.5 * e.enemy_inf).max(0.0);
            for &n in b.neighbors[target].iter().flatten() {
                if !f.cells[n].foes.is_empty() || n == b.home {
                    continue;
                }
                let danger = f.cells[n].enemy_near - e.enemy_inf;
                // 工事只护正面 120°，从薄的一面（多半是侧后）打进去，守军的减伤能少一半
                let cover = e
                    .foes
                    .iter()
                    .map(|&i| {
                        let u = &f.w.units[i];
                        if u.entrench > 0 {
                            hex_dir_toward(b.positions[target], b.positions[n])
                                .map_or(0, |d| trench_from(&f.w.tiles[target].dug, d))
                        } else {
                            0
                        }
                    })
                    .max()
                    .unwrap_or(0);
                let base = 22.0 + importance
                    - 2.4 * danger
                    - 0.7 * e.shell
                    - 2.5 * f64::from(load[n])
                    - f64::from(cover) * 0.014;
                slots.push(Slot {
                    cell: n,
                    target,
                    value: base,
                });
                load[n] += 1;
                if close || e.foes.len() >= 2 || importance >= 16.0 {
                    support.push(Slot {
                        cell: n,
                        target,
                        value: base - 6.0 - exposed.min(5.0),
                    });
                }
            }
            if e.foes.len() >= 5 || target == b.objective || target == b.home {
                b.disk(target, 2, |n, d| {
                    if d == 2 && f.cells[n].foes.is_empty() && n != b.home {
                        support.push(Slot {
                            cell: n,
                            target,
                            value: 8.0 + importance - f.cells[n].enemy_near,
                        });
                    }
                });
            }
        }
        slots.extend(support);
        let urgent = f
            .hostile
            .iter()
            .filter(|&&c| b.distance(c, b.home) <= 12)
            .map(|&c| f.cells[c].enemy_inf)
            .sum::<f64>();
        if rear >= 2.0 && f.cells[b.home].foes.is_empty() {
            // 内圈必须先站住。外圈拦截槽仍按抵达距离和局部兵力分配。
            let drill = if urgent > 0.0 { 41.0 } else { 25.0 };
            for _ in 0..(rear.ceil() as usize / 3).clamp(2, 6) {
                slots.push(Slot {
                    cell: b.home,
                    target: b.home,
                    value: drill + 3.0,
                });
            }
            for &n in b.neighbors[b.home].iter().flatten() {
                if f.cells[n].foes.is_empty() {
                    slots.push(Slot {
                        cell: n,
                        target: n,
                        value: drill,
                    });
                    if urgent >= 7.0 {
                        slots.push(Slot {
                            cell: n,
                            target: n,
                            value: drill - 5.5,
                        });
                    }
                }
            }
        }
        let median_depth = {
            let mut depths: Vec<_> = mobile.iter().map(|&i| b.depth[f.location[i]]).collect();
            let middle = depths.len() / 2;
            *depths.select_nth_unstable(middle).1
        };
        let row = b.row[b.objective];
        let opening = f.w.tick < 58 && f.hostile.is_empty();
        if opening {
            // 每隔两行占一格，先展开屏护炮兵，再逐段推进。
            let depth = (b.cols / 2 - 6)
                .max(b.depth[b.home] + 8)
                .min(b.depth[b.objective]);
            let span = ((mobile.len() as i32 / 2).max(6)).min(b.rows - 1);
            for r in (row - span / 2..=row + span / 2).step_by(2) {
                let c = b.at(depth, r);
                slots.push(Slot {
                    cell: c,
                    target: c,
                    value: 20.0,
                });
            }
            for r in (row - span / 2 - 6..=row + span / 2 + 6).step_by(2) {
                for back in [3, 6, 9] {
                    let c = b.at(depth - back, r);
                    slots.push(Slot {
                        cell: c,
                        target: c,
                        value: 13.0 - f64::from(back),
                    });
                }
            }
        } else {
            let hq_threat = f.hostile.iter().any(|&c| b.distance(c, b.home) <= 11);
            if f.cells[b.objective].foes.is_empty() && !hq_threat {
                let grab = if f.cells[b.objective].seen { 23.0 } else { 8.0 };
                for _ in 0..if f.cells[b.objective].friends > 0 {
                    1
                } else {
                    4
                } {
                    slots.push(Slot {
                        cell: b.objective,
                        target: b.objective,
                        value: grab,
                    });
                }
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
                            value: 9.0 + 0.65 * f.priority[c],
                        });
                    }
                });
            }
            let mut ghosts: Vec<_> = contacts.values().map(|rec| rec.cell).collect();
            ghosts.sort_unstable();
            ghosts.dedup();
            for c in ghosts {
                if b.distance(c, b.home) <= 25 {
                    slots.push(Slot {
                        cell: c,
                        target: c,
                        value: 13.0,
                    });
                }
            }
            if !hq_threat {
                let mut approach = Vec::new();
                b.disk(b.objective, 6, |n, d| {
                    if (3..=6).contains(&d) && f.cells[n].foes.is_empty() {
                        let v = 17.0 + f64::from(6 - d) * 1.2 - f.cells[n].enemy_near;
                        approach.push(Slot {
                            cell: n,
                            target: n,
                            value: v,
                        });
                    }
                });
                approach.sort_by_key(|s| Reverse((s.value * 100.0) as i32));
                let pressure = f.hostile.iter().map(|&c| f.cells[c].enemy_inf).sum::<f64>();
                let n = if pressure < 13.0 && f.w.tick >= 120 {
                    28
                } else {
                    14
                };
                slots.extend(approach.into_iter().take(n));
            }
            let advance =
                (median_depth + if f.w.tick >= 480 { 15 } else { 9 }).min(b.depth[b.objective]);
            for r in (1..b.rows - 1).step_by(2) {
                for depth in [advance, advance - 3, advance - 6, advance - 9] {
                    let n = b.at(depth, r);
                    if f.cells[n].foes.is_empty() && load[n] == 0 && n != b.home {
                        let bias = (r - row).abs() as f64 * 0.19;
                        let value = 2.0 - bias - f.cells[n].enemy_near * 2.6
                            + f64::from(depth - advance) * 0.2;
                        slots.push(Slot {
                            cell: n,
                            target: n,
                            value,
                        });
                    }
                }
            }
            for r in [2, b.rows - 3] {
                let n = b.at((advance + 3).min(b.depth[b.objective]), r);
                if f.cells[n].foes.is_empty() {
                    slots.push(Slot {
                        cell: n,
                        target: n,
                        value: 13.0,
                    });
                }
            }
        }

        // 竞价时加入旧任务和当前格的价值，让阵地成员在没有更急任务时继续展开。
        let total = mobile.len().min(320);
        let mut candidates = Vec::with_capacity(total * slots.len().min(512));
        for (k, &i) in mobile.iter().take(total).enumerate() {
            let c = f.location[i];
            let old = goals.get(&f.w.units[i].id).copied();
            for (s, slot) in slots.iter().enumerate() {
                let d = b.distance(c, slot.cell);
                if d > 39
                    && !opening
                    && f.priority[slot.target] == 0.0
                    && b.distance(slot.cell, b.objective) > 6
                {
                    continue;
                }
                let combat = slot.target != slot.cell;
                let station = f.w.units[i].deployed() && c == slot.cell;
                let previous = old == Some(slot.cell);
                let mut value = slot.value - f64::from(d) * if opening { 1.18 } else { 1.48 };
                if station {
                    value += 2.4;
                }
                if previous {
                    value += 1.7;
                }
                if slot.cell == b.home && c == b.home {
                    value += 7.0;
                }
                if slot.target == b.home && combat {
                    value += 15.0;
                }
                if combat {
                    value += 5.0 * ratio(&f.w.units[i]) - 0.6 * f.cells[slot.cell].shell;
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
            let i = mobile[k];
            goals.insert(f.w.units[i].id.clone(), slots[s].cell);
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

    fn gun_goals(
        f: &Front<'_>,
        rear: f64,
        contacts: &HashMap<String, Contact>,
        goals: &mut HashMap<String, usize>,
    ) {
        let b = f.board;
        let mut value = vec![0.0; b.positions.len()];
        let mut guns_in_range = vec![0.0; b.positions.len()];
        let mut best_range = vec![11; b.positions.len()];
        for &c in &f.hostile {
            let e = &f.cells[c];
            let weight = (e.foes.len() as f64).sqrt()
                + 5.0 * e.enemy_guns.min(2.0)
                + f.priority[c] * 0.16
                + if c == b.objective { 4.0 } else { 0.0 };
            b.disk(c, 10, |n, d| {
                if d >= 2 {
                    value[n] = f64::max(value[n], weight) + weight * 0.08;
                    guns_in_range[n] += e.enemy_guns;
                    best_range[n] = best_range[n].min(d);
                }
            });
        }
        let mut ghost_cells: Vec<_> = contacts.values().map(|c| c.cell).collect();
        ghost_cells.sort_unstable();
        ghost_cells.dedup();
        let mut claimed = vec![false; b.positions.len()];
        let mut batteries = f.guns.clone();
        batteries.sort_by_key(|&i| b.distance(f.location[i], b.home));
        let rear_guns = if f.guns.len() < 6 {
            0
        } else if rear >= 2.0 {
            ((rear * 0.42).ceil() as usize + 2).min(f.guns.len() * 3 / 4)
        } else if f.w.tick < 315 {
            (f.guns.len() / 5).min(7)
        } else {
            2
        };
        for (rank, i) in batteries.into_iter().enumerate() {
            if rank < rear_guns {
                let c = f.location[i];
                let mut best = None;
                b.disk(b.home, 9, |n, d| {
                    if !(3..=9).contains(&d) || claimed[n] || !f.cells[n].foes.is_empty() {
                        return;
                    }
                    let side = b.depth[n] - b.depth[b.home];
                    let x = if rear >= 2.0 {
                        side.max(-2) * 2
                    } else {
                        -(side - 6).abs() * 2
                    };
                    let score = x as f64 + value[n].min(10.0) * 2.7 + f.cells[n].cover.min(3.0)
                        - 0.56 * b.distance(c, n) as f64
                        - 8.0 * f.cells[n].enemy_near
                        - 2.0 * f.cells[n].shell
                        - 1.7 * f.cells[n].friends as f64
                        + if n == c { 2.0 } else { 0.0 };
                    if best.is_none_or(|(_, prev)| score > prev) {
                        best = Some((n, score));
                    }
                });
                if let Some((n, _)) = best {
                    claimed[n] = true;
                    goals.insert(f.w.units[i].id.clone(), n);
                    continue;
                }
            }
            let c = f.location[i];
            let u = &f.w.units[i];
            let old = goals.get(&u.id).copied();
            let mut best = c;
            let mut best_value = f64::NEG_INFINITY;
            b.disk(c, 14, |n, d| {
                let cell = &f.cells[n];
                if claimed[n] || !cell.foes.is_empty() || n == b.home || cell.cover < 0.21 {
                    return;
                }
                let contact = value[n] > 0.0;
                let depth = b.depth[n];
                let r = b.row[n];
                let mut score = 1.5 * value[n].min(21.0) + cell.cover.min(4.0) * 1.6
                    - cell.enemy_near * 9.0
                    - cell.shell * 1.4
                    - d as f64 * 1.07
                    - f64::from(cell.friends - i32::from(n == c)) * 2.5;
                if contact {
                    score += (best_range[n] as f64 - 9.0) * 0.95 + guns_in_range[n].min(2.0);
                } else {
                    score += f64::from(depth - b.depth[c]) * 1.95;
                    score -= (r - b.row[b.home]).abs() as f64 * 0.23;
                    if ghost_cells.iter().any(|&p| b.distance(n, p) <= 10) {
                        score += 2.6;
                    }
                }
                if old == Some(n) || n == c {
                    score += 1.2;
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
                    .min_by_key(|&n| b.distance(c, n) + (f.cells[n].enemy_near * 6.0) as i32)
                    .unwrap_or_else(|| b.at((b.depth[c] + 6).min(b.depth[b.objective]), b.row[c]));
            }
            claimed[best] = true;
            goals.insert(u.id.clone(), best);
        }
    }

    fn fire(
        f: &mut Front<'_>,
        locked: &[bool],
        goals: &HashMap<String, usize>,
        out: &mut Vec<Order>,
    ) {
        let b = f.board;
        // 步炮协同：这个回合就要被我步兵压上去的格子，多值一门压制炮（守军反击减半才值钱）。
        let mut assault_support = vec![0.0; f.cells.len()];
        for &target in &f.hostile {
            if f.cells[target].cover < 1.1 || f.cells[target].enemy_inf == 0.0 {
                continue;
            }
            let nearby: Vec<_> = f
                .infantry
                .iter()
                .copied()
                .filter(|&i| !locked[i] && b.distance(f.location[i], target) == 1)
                .collect();
            if nearby.len() >= 2 {
                let (dealt, received) = f.melee(target, &nearby);
                if dealt >= 0.65 && dealt > received * 0.85 {
                    assault_support[target] = (received * 0.6).min(0.65);
                }
            }
        }
        let mut guns = f.guns.clone();
        guns.sort_by_key(|&i| {
            let c = f.location[i];
            let options = f
                .hostile
                .iter()
                .filter(|&&n| (2..=10).contains(&b.distance(c, n)))
                .count();
            (options, Reverse(f.w.units[i].strength as i32))
        });
        for i in guns {
            let c = f.location[i];
            let u = &f.w.units[i];
            let goal = goals.get(&u.id).copied().unwrap_or(c);
            let atk = ARTILLERY.attack
                * ratio(u).max(0.30)
                * supply_mult(u)
                * stack_attack_efficiency(f.cells[c].friends);
            let mut target = None;
            let mut best = 0.0;
            for &n in &f.hostile {
                let d = b.distance(c, n);
                if !(2..=10).contains(&d) {
                    continue;
                }
                let e = &f.cells[n];
                // 炮火压制：挨过炮的守军这一回合近战反击减半（新规则 4.3），
                // 所以头一轮炮优先砸在还有反击能力的格子上。
                let suppress = if f.shot_count[n] == 0 {
                    (e.cover.min(4.0) * 0.14 + f.priority[n] * 0.028)
                        * (e.enemy_inf + e.enemy_guns).min(1.0)
                        + assault_support[n]
                } else {
                    0.0
                };
                let threat = if e.enemy_guns > 0.0 {
                    1.0 + 0.08 * (10 - d) as f64
                } else {
                    1.0
                };
                let score = f.volley(n, atk) * threat
                    + suppress
                    + if f.shot_count[n] > 0 { 0.10 } else { 0.0 };
                if score > best {
                    best = score;
                    target = Some(n);
                }
            }
            let unsafe_here = f.cells[c].enemy_near > 0.90 || f.cells[c].friends > 1;
            let safer = f.cells[goal].enemy_near + 0.45 < f.cells[c].enemy_near
                || (f.cells[c].friends > 1 && f.cells[goal].friends == 0);
            let redeploy = b.distance(goal, b.home) <= 9 && b.distance(c, b.home) > 15;
            let shift = goal != c
                && (redeploy
                    || (unsafe_here && safer && best < 3.5)
                    || best < 0.80
                        && f.cells[goal].shell + 5.0 >= f.cells[c].shell
                        && f.hostile.iter().any(|&n| {
                            b.distance(goal, n) <= 10
                                && f.cells[n].enemy_guns > 0.0
                                && b.distance(c, n) > 10
                        }));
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

    fn assaults(f: &mut Front<'_>, locked: &[bool], goals: &HashMap<String, usize>) {
        let mut adjacent = vec![Vec::new(); f.hostile.len()];
        let mut choices = Vec::new();
        for (k, &c) in f.hostile.iter().enumerate() {
            for &i in &f.infantry {
                if !locked[i] && f.board.distance(c, f.location[i]) == 1 {
                    adjacent[k].push(i);
                }
            }
            if adjacent[k].is_empty() {
                continue;
            }
            let (dealt, received) = f.melee(c, &adjacent[k]);
            let score = dealt - 1.6 * received
                + f.priority[c] * 0.07
                + f.cells[c].enemy_guns.min(1.0) * 0.6;
            choices.push((score, k));
        }
        choices.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, k) in choices {
            let c = f.hostile[k];
            adjacent[k].retain(|&i| f.order[i].is_none());
            if adjacent[k].is_empty() {
                continue;
            }
            let (dealt, received) = f.melee(c, &adjacent[k]);
            let foe = &f.cells[c];
            let mut strength = 0.0;
            let mut weakest = f64::INFINITY;
            for &j in &foe.foes {
                let left = (f.w.units[j].strength - f.damage[j]).max(0.0);
                strength += left;
                weakest = weakest.min(left);
            }
            let committed = adjacent[k]
                .iter()
                .filter(|&&i| {
                    let u = &f.w.units[i];
                    u.path.first() == Some(&f.board.positions[c])
                        || goals.get(&u.id).is_some_and(|&g| g == f.location[i])
                })
                .count();
            let isolated = foe.enemy_near - foe.enemy_inf * 1.5 < 1.10;
            let exposed = adjacent[k]
                .iter()
                .map(|&i| f.cells[f.location[i]].shell)
                .sum::<f64>()
                / adjacent[k].len() as f64;
            // 已经贴着打起来的那一格，续战可比新开辟战场略微亏一点也继续打（先手压制别松手）
            let continuing = adjacent[k]
                .iter()
                .any(|&i| f.w.units[i].path.first() == Some(&f.board.positions[c]));
            let attack_ratio = if continuing { 1.45 } else { RATIO };
            if dealt >= strength * 0.95
                || c == f.board.home
                || foe.enemy_inf == 0.0 && (received < 0.75 || dealt * 3.0 >= weakest)
                || dealt >= 0.78
                    && dealt > received * attack_ratio
                    && (committed > 0 || isolated || f.priority[c] > 0.0)
                    && (exposed < 8.5 || dealt > 2.0)
                || isolated
                    && foe.foes.len() == 1
                    && weakest <= 46.0
                    && dealt > received * 1.25
                    && committed > 0
            {
                for &i in &adjacent[k] {
                    f.reserve_step(i, c);
                }
            }
        }
    }
}