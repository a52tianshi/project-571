//! 新 AI「cq战线」（id: `cqline`）：正面一条连续战线死守，两翼派部队绕到敌后夺大本营。
//!
//! 编制（三三制，只在 AI 内部用）：4 个连一个营，3 个营一个团，2 个团一个旅；100 档是 80 个步兵连 = 20 个营
//! = 6 个团（72 个连）+ 2 个独立营（8 个连），3 个旅；20 个炮兵连 = 5 个炮兵营。
//! - 第 1、2 旅守战线，一个北段一个南段，一个营守相邻的 4 格，各配 1 个炮兵营；
//! - 第 3 旅绕后，两个团一个走北翼、一个走南翼；
//! - 独立营是师预备队（其中 2 个连守大本营）：补战线缺口、打钻到战线后面的敌军、回援大本营；
//! - 其余炮兵营是师属炮兵群，集中在战线中段后方（炮兵只能跑或打，跟不上绕后的步兵）。
//! 步兵编不出 5 个团时（小规模对局），按比例分：两翼 30%、预备队 10%、其余上战线。
//!
//! 打法（用户设计）：
//! 1. 战线：在己方前方选一列，一格一个连排成连续的竖线（偏移坐标同一列相邻两行的格子必相邻），
//!    到位后原地不动，工事朝敌一直往深里挖。
//! 2. 炮兵：排在战线后 ART_BACK 列；优先炮击贴近战线的敌军。
//! 3. 两翼：先在战线两端后方集结；战线大部分工事到 LAUNCH_DUG（或到 LAUNCH_DEADLINE 回合）后出击。
//!    路线避开敌军火力：先沿地图上/下边缘走到敌方底边，再沿底边走到敌方大本营所在行附近，
//!    在那里整队，然后一起冲进大本营（站上去就赢）。路上不停下来打仗，只打挡在路上（相邻）的敌军。
//!    实测之前“看见敌人就打”时，两翼会在敌军阵地的拐角处跟挖满工事的敌军硬拼，被 20 门炮打光。

use crate::engine::*;
use std::collections::{HashMap, HashSet};

pub const ID: &str = "cqline";
pub const NAME: &str = "cq战线";

/// 大本营守军（从预备队里出）。
const GARRISON: usize = 2;
/// 编不成 3 个团时按比例分。
const FLANK_SHARE: f64 = 0.30;
const RESERVE_SHARE: f64 = 0.10;
/// 一个营几个连、一个团几个营。
const BN: usize = 4;
const RGT: usize = 3;
/// 至少编得出这么多个团才按编制分（两翼各 1 个团，其余守战线）；少了战线太短，按比例分。
const MIN_RGTS: usize = 5;
/// 战线比开局最前排再往前多少列。
const LINE_AHEAD: i32 = 8;
/// 炮兵在战线后多少列。
const ART_BACK: i32 = 3;
/// 战线这么多比例的格子工事挖到 LAUNCH_DUG 就放两翼出击。
const LAUNCH_DUG: i32 = 40;
const LAUNCH_READY: f64 = 0.8;
const LAUNCH_DEADLINE: i32 = 130;
/// 两翼队形宽度（并排几个连），航点间距（格）。
const LANE_WIDTH: i32 = 3;
const WAYPOINT_STEP: i32 = 10;
/// 队伍里这么多比例的连到了航点附近，才往下一个航点走；在一个航点最多等这么多回合。
const REGROUP: f64 = 0.7;
const REGROUP_FINAL: f64 = 0.85;
const REGROUP_WAIT: i32 = 40;
/// 冲击前在敌方大本营上/下方这么多行处整队。
const STAGE_ROWS: i32 = 3;
/// 大本营这么近有敌军，预备队回援。
const HQ_ALERT: i32 = 12;
/// 战线后方这么多列内出现敌军（突破了），预备队去打。
const BREACH_DEPTH: i32 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Wait,
    Go,
    Strike,
}

/// 绕后的一个团。
struct Flank {
    name: String,
    members: Vec<String>,
    /// 航道最靠边的一行和朝内的方向（北翼 +1，南翼 -1）。
    lane_row: i32,
    inward: i32,
    phase: Phase,
    /// 航点：(格子, 是否沿底边竖着走)
    route: Vec<(Axial, bool)>,
    step: usize,
    step_since: i32,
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
    /// 番号（连 ID → “第1旅2团3营B连”之类），诊断用。
    labels: HashMap<String, String>,
    /// 上一次给每个连下的目的地（避免每回合重复下令）。
    sent: HashMap<String, Axial>,
}

fn company_letter(k: usize) -> char {
    (b'A' + (k % 26) as u8) as char
}

impl Frontline {
    pub fn new() -> Frontline {
        Frontline::default()
    }

    /// 诊断用：两翼是否已出击。
    pub fn flanks_launched(&self) -> bool {
        self.flanks.iter().any(|f| f.phase != Phase::Wait)
    }

    /// 诊断用：某个连的番号。
    pub fn label(&self, id: &str) -> Option<&str> {
        self.labels.get(id).map(|s| s.as_str())
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.formed = true;
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let my_hq = headquarters(w.cols, w.rows, me);
        let (_, hq_row) = axial_to_offset(my_hq);
        let mine: Vec<&Unit> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).collect();
        let front = mine.iter().map(|u| fwd * axial_to_offset(u.pos).0).max().unwrap_or(0) * fwd;
        self.line_col = (front + fwd * LINE_AHEAD).clamp(2, w.cols - 3);
        let max_line = (w.rows - 2 * (LANE_WIDTH + 2)).max(1) as usize;

        let mut inf: Vec<&Unit> = mine.iter().copied().filter(|u| u.kind == UnitKind::Infantry).collect();
        let n = inf.len();
        // ---- 定编：营 / 团 / 旅
        let bns = n / BN;
        let rgts = bns / RGT;
        let (flank_n, line_n) = if rgts >= MIN_RGTS {
            // 两翼各一个团；其余的团上战线（放不下的营进预备队）
            let line_bns = ((rgts - 2) * RGT).min(max_line / BN);
            (2 * RGT * BN, line_bns * BN)
        } else {
            let f = ((n as f64 * FLANK_SHARE) as usize / 2) * 2;
            let r = ((n as f64 * RESERVE_SHARE) as usize).max(1);
            (f, n.saturating_sub(f + r).min(max_line))
        };
        let reserve_n = n - flank_n - line_n;

        // 预备队（独立营）：离大本营最近的；其中 GARRISON 个守大本营
        inf.sort_by_key(|u| (hex_distance(u.pos, my_hq), u.id.clone()));
        let reserve: Vec<String> = inf.drain(..reserve_n.min(inf.len())).map(|u| u.id.clone()).collect();
        let g = GARRISON.min(reserve.len().saturating_sub(1));
        self.garrison = reserve[..g].to_vec();
        self.reserve = reserve[g..].to_vec();
        for (k, id) in reserve.iter().enumerate() {
            self.labels.insert(id.clone(), format!("独立{}营{}连", k / BN + 1, company_letter(k % BN)));
        }

        // 战线：以大本营所在行为中心的一段连续的行
        let top = (hq_row - line_n as i32 / 2).clamp(LANE_WIDTH + 1, (w.rows - LANE_WIDTH - 1 - line_n as i32).max(LANE_WIDTH + 1));
        let bottom = top + line_n as i32 - 1;

        // 两翼（第 3 旅）：按行分，行号小的走北翼，大的走南翼
        inf.sort_by_key(|u| (axial_to_offset(u.pos).1, u.id.clone()));
        let half = flank_n / 2;
        let north: Vec<String> = inf.drain(..half.min(inf.len())).map(|u| u.id.clone()).collect();
        let south: Vec<String> = inf.drain(inf.len() - (flank_n - half).min(inf.len())..).map(|u| u.id.clone()).collect();
        let line_brigades = if rgts >= MIN_RGTS { 2 } else { 1 };
        let flank_bde = line_brigades + 1;
        for (r, ids) in [&north, &south].iter().enumerate() {
            for (k, id) in ids.iter().enumerate() {
                self.labels.insert(id.clone(), format!("第{}旅{}团{}营{}连", flank_bde, r + 1, k / BN + 1, company_letter(k % BN)));
            }
        }
        self.flanks = vec![
            Flank { name: format!("第{flank_bde}旅1团（北翼）"), members: north, lane_row: (top - LANE_WIDTH - 1).max(0), inward: 1, phase: Phase::Wait, route: Vec::new(), step: 0, step_since: 0 },
            Flank { name: format!("第{flank_bde}旅2团（南翼）"), members: south, lane_row: (bottom + LANE_WIDTH + 1).min(w.rows - 1), inward: -1, phase: Phase::Wait, route: Vec::new(), step: 0, step_since: 0 },
        ];

        // 战线（第 1、2 旅）：剩下的按行就近分配格子；连续 4 格一个营
        self.slots = (0..line_n as i32).map(|k| (offset_to_axial(self.line_col, top + k), None)).collect();
        let per_bde = line_n.div_ceil(line_brigades).max(1);
        for (k, u) in inf.iter().enumerate() {
            if k < self.slots.len() {
                self.slots[k].1 = Some(u.id.clone());
                let (bde, in_bde) = (k / per_bde, k % per_bde);
                let bn = in_bde / BN;
                self.labels.insert(u.id.clone(), format!("第{}旅{}团{}营{}连", bde + 1, bn / RGT + 1, bn % RGT + 1, company_letter(in_bde % BN)));
            } else {
                self.reserve.push(u.id.clone());
            }
        }

        // 炮兵：4 门一个营。各旅段后方各一个营，其余是师属炮兵群、集中在战线中段后方
        let mut guns: Vec<&Unit> = mine.iter().copied().filter(|u| u.kind == UnitKind::Artillery).collect();
        guns.sort_by_key(|u| (axial_to_offset(u.pos).1, u.id.clone()));
        let center = (top + bottom) / 2;
        let gun_bns = guns.len() / BN;
        let mut posts: Vec<i32> = Vec::new(); // 每门炮的行
        if gun_bns >= line_brigades + 1 && line_n >= 8 {
            for b in 0..line_brigades {
                let mid = top + (per_bde as i32) * b as i32 + per_bde as i32 / 2;
                posts.extend((0..BN as i32).map(|k| mid - 3 + 2 * k));
            }
            let rest = guns.len() - posts.len();
            posts.extend((0..rest as i32).map(|k| center + if k % 2 == 0 { k } else { -k - 1 }));
            posts.sort();
        } else {
            let gn = guns.len().max(1) as i32;
            let span = (bottom - top).max(1);
            posts.extend((0..guns.len() as i32).map(|k| top + (span * (2 * k + 1)) / (2 * gn)));
        }
        for (k, u) in guns.iter().enumerate() {
            let row = posts[k].clamp(0, w.rows - 1);
            let col = self.line_col - fwd * (ART_BACK + (k as i32 % 2));
            self.guns.insert(u.id.clone(), offset_to_axial(col.clamp(0, w.cols - 1), row));
            let bn = k / BN;
            let who = if gun_bns >= line_brigades + 1 && bn < line_brigades { format!("第{}旅炮兵营", bn + 1) } else { format!("师炮兵群{}营", bn + 1) };
            self.labels.insert(u.id.clone(), format!("{}{}连", who, company_letter(k % BN)));
        }
    }

    /// 两翼出击路线：沿边缘走到敌方底边，再沿底边走到敌方大本营上/下方整队。
    fn flank_route(&self, w: &World, me: Faction, f: &Flank) -> Vec<(Axial, bool)> {
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let edge = if fwd == 1 { w.cols - 1 } else { 0 };
        let (_, foe_row) = axial_to_offset(headquarters(w.cols, w.rows, me.enemy()));
        let mut route = Vec::new();
        let mut col = self.line_col;
        loop {
            col += fwd * WAYPOINT_STEP;
            if fwd * (col - edge) >= 0 {
                break;
            }
            route.push((offset_to_axial(col, f.lane_row), false));
        }
        route.push((offset_to_axial(edge, f.lane_row), false));
        let stage = foe_row - f.inward * STAGE_ROWS;
        let mut row = f.lane_row;
        loop {
            row += f.inward * (WAYPOINT_STEP - 2);
            if f.inward * (row - stage) >= 0 {
                break;
            }
            route.push((offset_to_axial(edge, row), true));
        }
        route.push((offset_to_axial(edge, stage), true));
        route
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

        // ---- 两翼（第 3 旅）
        let line_ready = {
            let manned: Vec<&Unit> = self.slots.iter().filter_map(|s| s.1.as_ref().map(|id| units[id.as_str()])).filter(|u| line_cells.contains(&u.pos)).collect();
            manned.iter().filter(|u| u.entrench >= LAUNCH_DUG).count() as f64 >= LAUNCH_READY * self.slots.len().max(1) as f64
        };
        let routes: Vec<Vec<(Axial, bool)>> = self.flanks.iter().map(|f| if f.route.is_empty() { self.flank_route(w, me, f) } else { Vec::new() }).collect();
        let edge = if fwd == 1 { w.cols - 1 } else { 0 };
        let back_col = self.line_col - fwd;
        for (fi, f) in self.flanks.iter_mut().enumerate() {
            if f.members.is_empty() {
                continue;
            }
            if f.phase == Phase::Wait && (line_ready || w.tick >= LAUNCH_DEADLINE) {
                f.phase = Phase::Go;
                f.route = routes[fi].clone();
                f.step = 0;
                f.step_since = w.tick;
            }
            // 队形：横着走时沿航道并排 LANE_WIDTH 个、往后排；沿底边竖着走时贴着底边并排、往来路排
            let (lane_row, inward) = (f.lane_row, f.inward);
            let slot_of = |k: usize, wp: Axial, vertical: bool| {
                let (lat, depth) = ((k as i32) % LANE_WIDTH, (k as i32) / LANE_WIDTH);
                let (c, r) = axial_to_offset(wp);
                let (c, r) = if vertical { (edge - fwd * lat, r - inward * depth) } else { (c - fwd * depth, lane_row + inward * lat) };
                offset_to_axial(c.clamp(0, w.cols - 1), r.clamp(0, w.rows - 1))
            };
            if f.phase == Phase::Go {
                let (wp, vertical) = f.route[f.step];
                let near = f.members.iter().enumerate().filter(|(k, id)| hex_distance(units[id.as_str()].pos, slot_of(*k, wp, vertical)) <= 2).count();
                let last = f.step + 1 == f.route.len();
                let need = if last { REGROUP_FINAL } else { REGROUP };
                if near as f64 >= need * f.members.len() as f64 || w.tick - f.step_since >= REGROUP_WAIT {
                    if last {
                        f.phase = Phase::Strike;
                    } else {
                        f.step += 1;
                    }
                    f.step_since = w.tick;
                }
            }
            for (k, id) in f.members.iter().enumerate() {
                let u = units[id.as_str()];
                let goal = match f.phase {
                    Phase::Wait => slot_of(k, offset_to_axial(back_col, lane_row), false),
                    // 冲进敌方大本营：有守军就打（走到相邻格发起近战），没有就站上去
                    Phase::Strike => foe_hq,
                    Phase::Go => {
                        let (wp, vertical) = f.route[f.step];
                        let slot = slot_of(k, wp, vertical);
                        // 只打挡在路上（相邻、并且离航点比自己更近）的敌军
                        let block = foes.iter().filter(|e| hex_distance(e.pos, u.pos) == 1 && hex_distance(e.pos, slot) < hex_distance(u.pos, slot)).min_by_key(|e| (e.strength as i64, e.pos.q, e.pos.r));
                        block.map(|e| e.pos).unwrap_or(slot)
                    }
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

    /// 诊断用：两翼各团的名字、阶段、剩余连数。
    pub fn flank_status(&self) -> Vec<(String, &'static str, usize)> {
        self.flanks
            .iter()
            .map(|f| (f.name.clone(), match f.phase { Phase::Wait => "集结", Phase::Go => "迂回", Phase::Strike => "冲击" }, f.members.len()))
            .collect()
    }
}
