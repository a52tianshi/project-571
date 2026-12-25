//! 新 AI「cq战线」（id: `cqline`）：正面一条连续战线挖到最高级死守，两翼派部队绕到敌后打背面。
//!
//! 打法（用户设计）：
//! 1. 战线：在己方前方选一列，大部分步兵一格一个连排成一条连续的竖线（偏移坐标同一列相邻两行的格子必相邻），
//!    到位后原地不动，工事朝敌一直往深里挖。连死了由预备队补位。
//! 2. 炮兵：排在战线后 ART_BACK 列，沿战线均匀分开；优先炮击贴近战线的敌军。
//! 3. 预备队：战线中段后方待命，补战线缺口、清理突进战线后方的敌军、回援大本营。大本营上留 GARRISON 个连。
//! 4. 两翼：上下两支突击队先在战线两端后方集结；战线大部分工事到 LAUNCH_DUG（或到 LAUNCH_DEADLINE 回合）后，
//!    沿地图上下边缘向敌后推进（按航点整队前进），绕过敌军正面后转向，打敌军背面（背后不吃工事）、夺敌方大本营。

use crate::engine::*;
use std::collections::{HashMap, HashSet};

pub const ID: &str = "cqline";
pub const NAME: &str = "cq战线";

/// 大本营守军。
const GARRISON: usize = 2;
/// 两翼突击队占步兵的比例（两翼合计）。
const FLANK_SHARE: f64 = 0.30;
/// 预备队占步兵的比例。
const RESERVE_SHARE: f64 = 0.10;
/// 战线比开局最前排再往前多少列。
const LINE_AHEAD: i32 = 8;
/// 炮兵在战线后多少列。
const ART_BACK: i32 = 3;
/// 战线这么多比例的格子工事挖到 LAUNCH_DUG 就放两翼出击。
const LAUNCH_DUG: i32 = 72;
const LAUNCH_READY: f64 = 0.8;
const LAUNCH_DEADLINE: i32 = 220;
/// 两翼航道宽度（行），航点间距（列）。
const LANE_WIDTH: i32 = 3;
const WAYPOINT_STEP: i32 = 10;
/// 队伍里这么多比例的连到了航点附近，才往下一个航点走。
const REGROUP: f64 = 0.7;
/// 突击队员这么近看见敌军就打。
const FLANK_ENGAGE: i32 = 2;
/// 大本营这么近有敌军，预备队回援。
const HQ_ALERT: i32 = 12;
/// 战线后方这么多列内出现敌军（突破了），预备队去打。
const BREACH_DEPTH: i32 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Wait,
    Go,
}

struct Flank {
    members: Vec<String>,
    /// 航道最靠边的一行和朝内的方向（上翼 +1，下翼 -1）。
    lane_row: i32,
    inward: i32,
    phase: Phase,
    /// 当前航点所在列。
    wp_col: i32,
}

#[derive(Default)]
pub struct Frontline {
    formed: bool,
    line_col: i32,
    /// 战线格子 → 守这一格的连。
    slots: Vec<(Axial, Option<String>)>,
    reserve: Vec<String>,
    garrison: Vec<String>,
    guns: HashMap<String, Axial>,
    flanks: Vec<Flank>,
    /// 上一次给每个连下的目的地（避免每回合重复下令）。
    sent: HashMap<String, Axial>,
}

impl Frontline {
    pub fn new() -> Frontline {
        Frontline::default()
    }

    /// 诊断用：两翼是否已出击。
    pub fn flanks_launched(&self) -> bool {
        self.flanks.iter().any(|f| f.phase == Phase::Go)
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.formed = true;
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let my_hq = headquarters(w.cols, w.rows, me);
        let (_, hq_row) = axial_to_offset(my_hq);
        let mine: Vec<&Unit> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).collect();
        let front = mine.iter().map(|u| fwd * axial_to_offset(u.pos).0).max().unwrap_or(0) * fwd;
        self.line_col = (front + fwd * LINE_AHEAD).clamp(2, w.cols - 3);

        let mut inf: Vec<&Unit> = mine.iter().copied().filter(|u| u.kind == UnitKind::Infantry).collect();
        let n = inf.len();
        // 守军：离大本营最近的
        inf.sort_by_key(|u| (hex_distance(u.pos, my_hq), u.id.clone()));
        let g = GARRISON.min(n / 8);
        self.garrison = inf.drain(..g).map(|u| u.id.clone()).collect();
        let flank_n = ((n as f64 * FLANK_SHARE) as usize / 2) * 2;
        let reserve_n = ((n as f64 * RESERVE_SHARE) as usize).max(1).min(inf.len());
        let line_n = inf.len().saturating_sub(flank_n + reserve_n).min((w.rows - 2 * (LANE_WIDTH + 2)).max(1) as usize);
        let reserve_n = inf.len() - line_n - flank_n; // 战线放不下的也进预备队

        // 战线：以大本营所在行为中心的一段连续的行
        let top = (hq_row - line_n as i32 / 2).clamp(LANE_WIDTH + 1, (w.rows - LANE_WIDTH - 1 - line_n as i32).max(LANE_WIDTH + 1));
        let cells: Vec<Axial> = (0..line_n as i32).map(|k| offset_to_axial(self.line_col, top + k)).collect();
        let bottom = top + line_n as i32 - 1;

        // 两翼：按行分，行号小的去上翼，大的去下翼
        inf.sort_by_key(|u| (axial_to_offset(u.pos).1, u.id.clone()));
        let half = flank_n / 2;
        let upper: Vec<String> = inf.drain(..half).map(|u| u.id.clone()).collect();
        let lower: Vec<String> = inf.drain(inf.len() - (flank_n - half)..).map(|u| u.id.clone()).collect();
        let back = self.line_col - fwd;
        self.flanks = vec![
            Flank { members: upper, lane_row: (top - LANE_WIDTH - 1).max(0), inward: 1, phase: Phase::Wait, wp_col: back },
            Flank { members: lower, lane_row: (bottom + LANE_WIDTH + 1).min(w.rows - 1), inward: -1, phase: Phase::Wait, wp_col: back },
        ];

        // 预备队：离战线中心最近的；其余上战线（按行就近分配格子）
        let center = offset_to_axial(self.line_col - 2 * fwd, (top + bottom) / 2);
        inf.sort_by_key(|u| (hex_distance(u.pos, center), u.id.clone()));
        self.reserve = inf.drain(..reserve_n.min(inf.len())).map(|u| u.id.clone()).collect();
        inf.sort_by_key(|u| (axial_to_offset(u.pos).1, u.id.clone()));
        self.slots = cells.iter().map(|&c| (c, None)).collect();
        for (k, u) in inf.iter().enumerate() {
            if k < self.slots.len() {
                self.slots[k].1 = Some(u.id.clone());
            } else {
                self.reserve.push(u.id.clone());
            }
        }

        // 炮兵：战线后方，沿战线均匀分开
        let mut guns: Vec<&Unit> = mine.iter().copied().filter(|u| u.kind == UnitKind::Artillery).collect();
        guns.sort_by_key(|u| (axial_to_offset(u.pos).1, u.id.clone()));
        let gn = guns.len().max(1) as i32;
        let span = (bottom - top).max(1);
        for (k, u) in guns.iter().enumerate() {
            let row = top + (span * (2 * k as i32 + 1)) / (2 * gn);
            let col = self.line_col - fwd * (ART_BACK + (k as i32 % 2));
            self.guns.insert(u.id.clone(), offset_to_axial(col.clamp(0, w.cols - 1), row));
        }
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        if !self.formed {
            self.form(w, me);
        }
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let my_hq = headquarters(w.cols, w.rows, me);
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let units: HashMap<&str, &Unit> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| (u.id.as_str(), u)).collect();
        let foes: Vec<&Unit> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).collect();
        let foe_at: HashSet<Axial> = foes.iter().map(|f| f.pos).collect();
        let alive = |id: &String| units.contains_key(id.as_str());
        self.reserve.retain(alive);
        self.garrison.retain(alive);
        self.guns.retain(|id, _| units.contains_key(id.as_str()));
        for f in self.flanks.iter_mut() {
            f.members.retain(|id| units.contains_key(id.as_str()));
        }
        for s in self.slots.iter_mut() {
            if s.1.as_ref().is_some_and(|id| !units.contains_key(id.as_str())) {
                s.1 = None;
            }
        }
        let mut goals: HashMap<String, Axial> = HashMap::new();
        let mut bombard: Vec<Order> = Vec::new();

        // ---- 大本营守军
        for id in &self.garrison {
            goals.insert(id.clone(), my_hq);
        }

        // ---- 战线：空出来的格子由离得最近的预备队补
        for k in 0..self.slots.len() {
            if self.slots[k].1.is_some() {
                continue;
            }
            let cell = self.slots[k].0;
            let Some(j) = (0..self.reserve.len()).min_by_key(|&j| (hex_distance(units[self.reserve[j].as_str()].pos, cell), j)) else { break };
            let id = self.reserve.remove(j);
            self.slots[k].1 = Some(id);
        }
        for (cell, id) in &self.slots {
            if let Some(id) = id {
                goals.insert(id.clone(), *cell);
            }
        }

        // ---- 预备队：回援大本营 > 清理突进战线后方的敌军 > 战线中段后方待命
        let behind_line = |a: Axial| fwd * (self.line_col - axial_to_offset(a).0) >= 1 && fwd * (self.line_col - axial_to_offset(a).0) <= BREACH_DEPTH;
        let hq_threat: Vec<Axial> = foes.iter().filter(|f| hex_distance(f.pos, my_hq) <= HQ_ALERT).map(|f| f.pos).collect();
        let breach: Vec<Axial> = foes.iter().filter(|f| behind_line(f.pos)).map(|f| f.pos).collect();
        let (rows_lo, rows_hi) = (axial_to_offset(self.slots.first().map(|s| s.0).unwrap_or(my_hq)).1, axial_to_offset(self.slots.last().map(|s| s.0).unwrap_or(my_hq)).1);
        let mid = (rows_lo + rows_hi) / 2;
        for (k, id) in self.reserve.iter().enumerate() {
            let u = units[id.as_str()];
            let targets = if !hq_threat.is_empty() { &hq_threat } else { &breach };
            if let Some(&t) = targets.iter().min_by_key(|&&t| (hex_distance(t, u.pos), t.q, t.r)) {
                goals.insert(id.clone(), t);
            } else {
                let k = k as i32;
                let off = if k % 2 == 0 { k } else { -k - 1 };
                goals.insert(id.clone(), offset_to_axial(self.line_col - 2 * fwd, (mid + off * 2).clamp(0, w.rows - 1)));
            }
        }

        // ---- 炮兵：到位后炮击射程内离战线最近的敌军（同距打兵力多的）
        let line_cells: Vec<Axial> = self.slots.iter().map(|s| s.0).collect();
        let near_line = |a: Axial| line_cells.iter().map(|&c| hex_distance(c, a)).min().unwrap_or(99);
        for (id, &post) in &self.guns {
            let u = units[id.as_str()];
            let rng = tpl(u.kind).range;
            let target = foes
                .iter()
                .filter(|f| {
                    let d = hex_distance(u.pos, f.pos);
                    (2..=rng).contains(&d)
                })
                .min_by(|a, b| near_line(a.pos).cmp(&near_line(b.pos)).then(b.strength.total_cmp(&a.strength)).then((a.pos.q, a.pos.r).cmp(&(b.pos.q, b.pos.r))));
            if u.pos == post || hex_distance(u.pos, post) <= 1 && target.is_some() {
                if let Some(t) = target {
                    if u.bombard_target != Some(t.pos) {
                        bombard.push(Order { unit: id.clone(), bombard: Some(t.pos), ..Default::default() });
                    }
                    self.sent.remove(id);
                    continue;
                }
            }
            goals.insert(id.clone(), post);
        }

        // ---- 两翼
        let line_ready = {
            let manned: Vec<&Unit> = self.slots.iter().filter_map(|s| s.1.as_ref().map(|id| units[id.as_str()])).filter(|u| line_cells.contains(&u.pos)).collect();
            manned.iter().filter(|u| u.entrench >= LAUNCH_DUG).count() as f64 >= LAUNCH_READY * self.slots.len().max(1) as f64
        };
        let (foe_hq_col, _) = axial_to_offset(foe_hq);
        let deep_col = foe_hq_col - fwd * 2;
        for f in self.flanks.iter_mut() {
            if f.members.is_empty() {
                continue;
            }
            if f.phase == Phase::Wait && (line_ready || w.tick >= LAUNCH_DEADLINE) {
                f.phase = Phase::Go;
                f.wp_col = self.line_col + fwd * WAYPOINT_STEP;
            }
            // 整队：大部分到了当前航点附近才往前
            let slot_of = |k: usize, col: i32| {
                let k = k as i32;
                let row = f.lane_row + f.inward * (k % LANE_WIDTH);
                offset_to_axial((col - fwd * (k / LANE_WIDTH)).clamp(0, w.cols - 1), row.clamp(0, w.rows - 1))
            };
            if f.phase == Phase::Go && fwd * (deep_col - f.wp_col) > 0 {
                let near = f.members.iter().enumerate().filter(|(k, id)| hex_distance(units[id.as_str()].pos, slot_of(*k, f.wp_col)) <= 2).count();
                if near as f64 >= REGROUP * f.members.len() as f64 {
                    f.wp_col += fwd * WAYPOINT_STEP;
                    if fwd * (f.wp_col - deep_col) > 0 {
                        f.wp_col = deep_col;
                    }
                }
            }
            let arrived = f.phase == Phase::Go && f.wp_col == deep_col;
            for (k, id) in f.members.iter().enumerate() {
                let u = units[id.as_str()];
                // 身边有敌军：直接打；到了敌后：打背面（离敌方大本营近的敌军优先）、夺大本营
                let close = foes.iter().filter(|e| hex_distance(e.pos, u.pos) <= FLANK_ENGAGE).min_by_key(|e| (hex_distance(e.pos, u.pos), e.pos.q, e.pos.r));
                let goal = if f.phase == Phase::Wait {
                    slot_of(k, self.line_col - fwd)
                } else if let Some(e) = close {
                    e.pos
                } else if arrived {
                    // 转向：敌方大本营没人守就夺，否则打离己方这一翼最近的敌军（从背后打）
                    let hq_held = foes.iter().filter(|e| hex_distance(e.pos, foe_hq) <= 1).count();
                    if hq_held * 3 <= f.members.len() {
                        foe_hq
                    } else {
                        foes.iter().min_by_key(|e| (hex_distance(e.pos, u.pos), e.pos.q, e.pos.r)).map(|e| e.pos).unwrap_or(foe_hq)
                    }
                } else {
                    slot_of(k, f.wp_col)
                };
                goals.insert(id.clone(), goal);
            }
        }

        // ---- 下令：目的地变了才发；到了就原地固守
        let mut out = bombard;
        let mut ids: Vec<&String> = goals.keys().collect();
        ids.sort();
        for id in ids {
            let goal = goals[id];
            let u = units[id.as_str()];
            if u.pos == goal {
                if !u.path.is_empty() || u.bombard_target.is_some() {
                    out.push(Order { unit: id.clone(), hold: true, ..Default::default() });
                }
                self.sent.insert(id.clone(), goal);
                continue;
            }
            let stale = u.path.is_empty() && w.tick % 6 == 0;
            let attack = foe_at.contains(&goal);
            if self.sent.get(id) != Some(&goal) || stale || (attack && u.path.is_empty()) {
                out.push(Order { unit: id.clone(), move_to: Some(goal), ..Default::default() });
                self.sent.insert(id.clone(), goal);
            }
        }
        out
    }
}
