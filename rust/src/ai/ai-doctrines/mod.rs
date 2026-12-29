//! 内置四个流派（引擎自带的战术 AI，最早的 Go 版移植过来）：每回合给一方全部部队下命令。
//! 初级 AI = `attrition`（稳扎护炮·集火残血），中级 AI = `counter`（机动防御·集火反击）；
//! 另外两个 `spearhead` / `dispersed` 只能在命令行或对战设置里按 ID 选（原来的 `balanced` 已删掉）。
//!
//! 这是 `engine` 的子模块（`engine.rs` 里用 `#[path]` 引进来），所以能直接读写 `World` 的内部状态。
//! 四个流派共用同一套打法，区别只在 `doctrine_weights` 的几组权重。说明见同目录 README.md。
use super::*;

/// 弱点突破参数：局部兵力统计半径、离己方中心距离的权重、突破口加分扇区半径。
pub const BREACH_RADIUS: i32 = 3;
pub const BREACH_DIST_WEIGHT: f64 = 4.0;
pub const BREACH_SECTOR_RADIUS: i32 = 2;
/// 机动防御：炮兵目标格每多一个敌连的加分。
pub const COUNTER_DENSITY_BONUS: f64 = 12.0;
/// 机动防御：待命的判定半径（离己方炮阵中心几格内出现敌军就出击）与最长待命回合数。
pub const COUNTER_HOLD_RADIUS: i32 = 12;
pub const COUNTER_HOLD_TICKS: i32 = 90;

struct DoctrineWeights {
    dist_penalty: f64,
    wounded_bonus: f64,
    artillery_bonus: f64,
    slot_crowd_cost: i32,
    path_crowd_weight: i32,
    protect_own_art: bool,
    focus_single_point: bool,
    density_bonus: f64,  // 炮兵选目标时，目标格每多一个敌连的额外加分
    hold_defense: bool,  // 机动防御：敌军未逼近己方炮阵前，步兵与炮兵原地待命
}

fn doctrine_weights(d: Doctrine) -> DoctrineWeights {
    match d {
        Doctrine::Spearhead => DoctrineWeights {
            dist_penalty: 9.0,
            wounded_bonus: 28.0,
            artillery_bonus: 40.0,
            slot_crowd_cost: 35,
            path_crowd_weight: 4,
            protect_own_art: false,
            focus_single_point: true,
            density_bonus: 0.0,
            hold_defense: false,
        },
        Doctrine::Dispersed => DoctrineWeights {
            dist_penalty: 12.0,
            wounded_bonus: 42.0,
            artillery_bonus: 24.0,
            slot_crowd_cost: 85,
            path_crowd_weight: 14,
            protect_own_art: false,
            focus_single_point: false,
            density_bonus: 0.0,
            hold_defense: false,
        },
        Doctrine::Attrition => DoctrineWeights {
            dist_penalty: 15.0,
            wounded_bonus: 88.0,
            artillery_bonus: 18.0,
            slot_crowd_cost: 40,
            path_crowd_weight: 5,
            protect_own_art: true,
            focus_single_point: false,
            density_bonus: 0.0,
            hold_defense: false,
        },
        Doctrine::Counter => DoctrineWeights {
            dist_penalty: 13.0,
            wounded_bonus: 48.0,
            artillery_bonus: 28.0,
            slot_crowd_cost: 35,
            path_crowd_weight: 4,
            protect_own_art: true,
            focus_single_point: false,
            density_bonus: COUNTER_DENSITY_BONUS,
            hold_defense: true,
        },
    }
}

/// 这个格子上有没有真正的威胁：敌方运输队、溃退中的连不算（规则 4.5/4.6）。
fn has_enemy_threat(w: &World, pos: Axial, ef: Faction) -> bool {
    w.units_at(pos, ef)
        .iter()
        .any(|&j| is_combat(w.units[j].kind) && !w.is_routing(&w.units[j].id))
}

impl World {
    // ------------------------------------------------------------ 战术 AI

    /// 看不见敌方战斗单位时的收尾（规则 7）：全部战斗单位开向敌方大本营。
    /// 大本营空着就开进去、连守 96 回合取胜；有守军就先压到最近的空邻格。
    fn doctrine_march_to_enemy_hq(&mut self, faction: Faction) {
        let ef = faction.enemy();
        let hq = headquarters(self.cols, self.rows, ef);
        let hq_guarded = self
            .units
            .iter()
            .any(|e| e.faction == ef && e.strength > 0.0 && e.pos == hq);
        let mut goals: Vec<(usize, Vec<Axial>)> = Vec::new();
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.faction != faction
                || u.strength <= 0.0
                || !is_combat(u.kind)
                || self.is_routing(&u.id)
                || u.pos == hq
            {
                continue;
            }
            let goal = if hq_guarded {
                neighbors_for(hq, faction)
                    .iter()
                    .copied()
                    .filter(|nb| {
                        !self.units.iter().any(|e| {
                            e.faction == ef
                                && e.strength > 0.0
                                && is_combat(e.kind)
                                && e.pos == *nb
                        })
                    })
                    .min_by_key(|nb| hex_distance(u.pos, *nb))
                    .unwrap_or(hq)
            } else {
                hq
            };
            if u.path.last() == Some(&goal) {
                continue;
            }
            let (pos, goal_copy) = (u.pos, goal);
            let path = self.plan_path(pos, faction, goal_copy, 4);
            if !path.is_empty() {
                goals.push((i, path));
            }
        }
        for (i, path) in goals {
            let u = &mut self.units[i];
            u.path = path;
            u.move_required = HEX_MOVE_COST;
        }
    }

    pub(super) fn run_faction_ai(&mut self, faction: Faction, doctrine: Doctrine) {
        let cfg = doctrine_weights(doctrine);
        let enemy_faction = faction.enemy();

        let mut enemy_indices: Vec<usize> = Vec::new();
        let mut own_art_positions: Vec<Axial> = Vec::new();
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.strength <= 0.0 {
                continue;
            }
            if u.faction == enemy_faction {
                enemy_indices.push(i);
            } else if u.faction == faction
                && u.kind == UnitKind::Artillery
                && !self.is_routing(&u.id)
            {
                own_art_positions.push(u.pos);
            }
        }
        // 没有看得见的敌方战斗单位：按规则 7 收尾（占敌方大本营连守 96 回合）。
        // 运输队不算威胁、也不算全歼判定，所以不追它们，直奔敌方大本营。
        let has_enemy_combat = enemy_indices
            .iter()
            .any(|&i| is_combat(self.units[i].kind) && !self.is_routing(&self.units[i].id));
        if !has_enemy_combat {
            self.doctrine_march_to_enemy_hq(faction);
            return;
        }

        // 溃退的连、运输队由引擎接管：不算进自己的兵力、编组与堆叠。
        let mut slot_load = vec![0i32; (self.cols * self.rows) as usize];
        for u in &self.units {
            if u.faction == faction
                && u.strength > 0.0
                && is_combat(u.kind)
                && !self.is_routing(&u.id)
            {
                let idx = grid_cell(u.pos, self.cols, self.rows);
                if idx >= 0 {
                    slot_load[idx as usize] += 1;
                }
            }
        }

        // 弱点突破：对每个敌军统计其周围 BREACH_RADIUS 格内的敌方总兵力，
        // 选“最薄弱且离己方中心近”的位置为突破口。
        let mut spearhead_anchor: Option<Axial> = None;
        if cfg.focus_single_point {
            let (mut sum_q, mut sum_r, mut cnt) = (0i32, 0i32, 0i32);
            for u in &self.units {
                if u.faction == faction
                    && u.strength > 0.0
                    && is_combat(u.kind)
                    && !self.is_routing(&u.id)
                {
                    sum_q += u.pos.q;
                    sum_r += u.pos.r;
                    cnt += 1;
                }
            }
            let c = cnt.max(1);
            let center = Axial { q: (sum_q as f64 / c as f64).round() as i32, r: (sum_r as f64 / c as f64).round() as i32 };
            let mut enemy_str = vec![0.0f64; (self.cols * self.rows) as usize];
            for &e_idx in &enemy_indices {
                let e = &self.units[e_idx];
                // 敌方运输队、溃退中的连已经不构成防御，不算进突破口统计。
                if !is_combat(e.kind) || self.is_routing(&e.id) {
                    continue;
                }
                let cell = self.grid_index(e.pos);
                if cell >= 0 {
                    enemy_str[cell as usize] += e.strength;
                }
            }
            let rad = BREACH_RADIUS;
            let mut best_anchor_score = -1e18f64;
            for &e_idx in &enemy_indices {
                let e = &self.units[e_idx];
                if !is_combat(e.kind) || self.is_routing(&e.id) {
                    continue;
                }
                let epos = e.pos;
                let mut local = 0.0f64;
                for dq in -rad..=rad {
                    let lo = i32::max(-rad, -dq - rad);
                    let hi = i32::min(rad, -dq + rad);
                    for dr in lo..=hi {
                        let cell = self.grid_index(Axial { q: epos.q + dq, r: epos.r + dr });
                        if cell >= 0 {
                            local += enemy_str[cell as usize];
                        }
                    }
                }
                let sc = -local - hex_distance(center, epos) as f64 * BREACH_DIST_WEIGHT;
                if sc > best_anchor_score {
                    best_anchor_score = sc;
                    spearhead_anchor = Some(epos);
                }
            }
        }

        let has_own_art = !own_art_positions.is_empty();
        let mut art_center = Axial::default();
        if has_own_art {
            let (mut sq, mut sr) = (0i32, 0i32);
            for ap in &own_art_positions {
                sq += ap.q;
                sr += ap.r;
            }
            let n = own_art_positions.len() as i32;
            art_center = Axial { q: (sq as f64 / n as f64).round() as i32, r: (sr as f64 / n as f64).round() as i32 };
        }

        // 机动防御：开战 COUNTER_HOLD_TICKS 回合内，若没有敌军进入己方炮阵 COUNTER_HOLD_RADIUS 格内，就原地待命
        let holding = cfg.hold_defense
            && self.tick <= COUNTER_HOLD_TICKS
            && has_own_art
            && !enemy_indices.iter().any(|&e| {
                let eu = &self.units[e];
                is_combat(eu.kind)
                    && !self.is_routing(&eu.id)
                    && hex_distance(eu.pos, art_center) <= COUNTER_HOLD_RADIUS
            });

        // 敌军紧凑视图：与"打分点"无关的各项预先算好（浮点运算顺序与逐项计算时完全一致，
        // 未命中的加项为 0，x+0.0 恒等于 x），热循环只剩距离、一次随机抖动和三次加法。
        struct EnemyView {
            pos: Axial,
            q: i32,
            r: i32,
            s: i32,
            wound: f64,
            art: f64,
            anc: f64,
            prt: f64,
            dens: f64,     // 炮兵用：目标格扎堆加分
            strength: f64, // 用于残局估双方兵力
            weak: bool,    // 运输队或溃退的连：不算威胁，只顺手打
        }
        let enemies: Vec<EnemyView> = enemy_indices
            .iter()
            .map(|&i| {
                let e = &self.units[i];
                let e_tpl = tpl(e.kind);
                let hp_ratio = e.strength / f64::max(1.0, e_tpl.max_strength);
                let mut prt = 0.0;
                if cfg.protect_own_art && has_own_art {
                    let art_dist = hex_distance(art_center, e.pos);
                    if art_dist <= 5 {
                        prt = (6 - art_dist) as f64 * 18.0;
                    } else if art_dist > 9 {
                        prt = -((art_dist - 9) as f64 * 9.0);
                    }
                }
                EnemyView {
                    pos: e.pos,
                    q: e.pos.q,
                    r: e.pos.r,
                    s: -e.pos.q - e.pos.r,
                    wound: (1.0 - hp_ratio) * cfg.wounded_bonus,
                    art: if e.kind == UnitKind::Artillery { cfg.artillery_bonus } else { 0.0 },
                    anc: match spearhead_anchor { Some(a) if hex_distance(e.pos, a) <= BREACH_SECTOR_RADIUS => 65.0, _ => 0.0 },
                    prt,
                    dens: (self.faction_count_at(e.pos, enemy_faction) - 1).max(0) as f64 * cfg.density_bonus,
                    strength: e.strength,
                    // 敌方运输队、溃退中的连不是威胁（规则 4.5/4.6）：只顺手打，不专门去追。
                    weak: !is_combat(e.kind) || self.is_routing(&e.id),
                }
            })
            .collect();

        // 残局判断（规则 7：单局 7 天 2688 回合封顶，打满算平局）：
        // 只剩最后两小时多的窗口、兵力明显占优时，不再原地对耗，改去占敌方大本营守满 96 回合收尾。
        let own_strength: f64 = self
            .units
            .iter()
            .filter(|u| {
                u.faction == faction
                    && u.strength > 0.0
                    && is_combat(u.kind)
                    && !self.is_routing(&u.id)
            })
            .map(|u| u.strength)
            .sum();
        let enemy_strength: f64 = enemies.iter().filter(|e| !e.weak).map(|e| e.strength).sum();
        let enemy_hq = headquarters(self.cols, self.rows, enemy_faction);
        let endgame_push = MATCH_MAX_TICKS - self.tick <= HQ_HOLD_TICKS + 160
            && own_strength > enemy_strength * 1.5;

        // sf = 补给系数（规则 4.6）：补给低于一半攻击打折，估交换比时乘进收益项。
        let score_enemy = |jitter: f64, uq: i32, ur: i32, us: i32, e: &EnemyView, sf: f64| -> f64 {
            let dist = ((uq - e.q).abs() + (ur - e.r).abs() + (us - e.s).abs()) / 2;
            let benefit = (e.wound + e.art + e.anc + e.prt) * sf;
            let mut score = 160.0 - dist as f64 * cfg.dist_penalty + benefit + jitter;
            if e.weak {
                score -= 80.0;
            }
            score
        };

        let mut ord: i32 = -1;
        for i in 0..self.units.len() {
            if self.units[i].faction != faction || self.units[i].strength <= 0.0 {
                continue;
            }
            // 己方内部序号，用于错峰重寻路
            ord += 1;
            let kind = self.units[i].kind;
            // 运输队、溃退的连由引擎接管（规则 4.5/4.6）：不给它们下命令。
            if !is_combat(kind) || self.is_routing(&self.units[i].id) {
                continue;
            }
            let t = tpl(kind);
            let upos = self.units[i].pos;
            let u_idx = self.grid_index(upos);
            // 补给不足一半时攻击打折（规则 4.6），估交换比时乘进去。
            let sf = supply_factor(self.units[i].supply, t.max_supply);

            // ---------------- 普通炮兵（射程 10 格 ≈ 5 km） ----------------
            if kind == UnitKind::Artillery {
                let mut adjacent_threats: Vec<Axial> = Vec::new();
                for nb in upos.neighbors() {
                    if has_enemy_threat(self, nb, enemy_faction) {
                        adjacent_threats.push(nb);
                    }
                }
                if !adjacent_threats.is_empty() {
                    let mut best_retreat: Option<Axial> = None;
                    let mut best_retreat_score = -9999;
                    for nb in neighbors_for(upos, faction) {
                        let nb_idx = self.grid_index(nb);
                        if nb_idx < 0 || has_enemy_threat(self, nb, enemy_faction) {
                            continue;
                        }
                        let mut min_dist = 999;
                        for th in &adjacent_threats {
                            let d = hex_distance(nb, *th);
                            if d < min_dist {
                                min_dist = d;
                            }
                        }
                        if min_dist < 2 {
                            continue;
                        }
                        let sc = min_dist * 20 - slot_load[nb_idx as usize] * 22;
                        if sc > best_retreat_score {
                            best_retreat_score = sc;
                            best_retreat = Some(nb);
                        }
                    }
                    if let Some(br) = best_retreat {
                        if u_idx >= 0 {
                            slot_load[u_idx as usize] -= 1;
                        }
                        let r_idx = self.grid_index(br);
                        if r_idx >= 0 {
                            slot_load[r_idx as usize] += 1;
                        }
                        let u = &mut self.units[i];
                        u.bombard_target = None;
                        if u.path.is_empty() || u.path[0] != br {
                            u.move_progress = 0;
                            u.path = vec![br];
                            u.move_required = HEX_MOVE_COST;
                        }
                        continue;
                    }
                }

                let mut best_in_range: Option<Axial> = None;
                let mut best_in_range_score = -999999.0f64;
                let (uq, ur, us) = (upos.q, upos.r, -upos.q - upos.r);
                for e in &enemies {
                    let d = hex_distance(upos, e.pos);
                    if d >= 2 && d <= t.range {
                        let jitter = self.roll_jitter(2.5);
                        let sc = score_enemy(jitter, uq, ur, us, e, sf) + e.dens * sf;
                        if sc > best_in_range_score {
                            best_in_range_score = sc;
                            best_in_range = Some(e.pos);
                        }
                    }
                }
                if let Some(b) = best_in_range {
                    let u = &mut self.units[i];
                    u.bombard_target = Some(b);
                    u.path.clear();
                    u.move_progress = 0;
                    u.move_required = 0;
                    continue;
                }

                let mut best_far: Option<Axial> = None;
                let mut best_far_score = -999999.0f64;
                for e in &enemies {
                    let jitter = self.roll_jitter(2.5);
                    let sc = score_enemy(jitter, uq, ur, us, e, sf);
                    if sc > best_far_score {
                        best_far_score = sc;
                        best_far = Some(e.pos);
                    }
                }
                if let (Some(bf), false) = (best_far, holding) {
                    if self.units[i].path.is_empty() || (self.tick + ord) % 3 == 0 {
                        self.units[i].bombard_target = None;
                        let path = self.plan_path(upos, faction, bf, i32::max(4, cfg.path_crowd_weight));
                        let u = &mut self.units[i];
                        u.path = path;
                        if !u.path.is_empty() {
                            u.move_required = HEX_MOVE_COST;
                        }
                    }
                }
                continue;
            }

            // 组织度低于上限 30% 发不起近战（规则 4.5）：撤一步躲开敌军，原地休整；
            // 炮兵不受这条限制（上面的炮兵分支已经出过手），骑兵照样按快步兵处理。
            if self.units[i].morale < org_max(kind) * ORG_ATTACK_MIN_FRAC {
                let mut best_rest: Option<Axial> = None;
                let mut best_rest_score = -99999;
                for nb in neighbors_for(upos, faction) {
                    let nb_idx = self.grid_index(nb);
                    if nb_idx < 0 || has_enemy_threat(self, nb, enemy_faction) {
                        continue;
                    }
                    let mut min_d = 99;
                    for e in enemies.iter().filter(|e| !e.weak) {
                        let d = hex_distance(nb, e.pos);
                        if d < min_d {
                            min_d = d;
                        }
                    }
                    let sc = min_d * 20 - slot_load[nb_idx as usize] * 6;
                    if sc > best_rest_score {
                        best_rest_score = sc;
                        best_rest = Some(nb);
                    }
                }
                let u = &mut self.units[i];
                u.bombard_target = None;
                if let Some(br) = best_rest {
                    if u.path.is_empty() || u.path[0] != br {
                        u.move_progress = 0;
                        u.path = vec![br];
                        u.move_required = HEX_MOVE_COST;
                    }
                } else {
                    u.path.clear();
                    u.move_progress = 0;
                    u.move_required = 0;
                }
                continue;
            }

            // 残局明显占优：不再缠斗，去敌方大本营（没人守就直接开进去，守满 96 回合收尾）。
            if endgame_push {
                if upos == enemy_hq {
                    let u = &mut self.units[i];
                    u.path.clear();
                    u.move_progress = 0;
                    u.move_required = 0;
                    continue;
                }
                let goal = if self.faction_count_at(enemy_hq, enemy_faction) == 0 {
                    enemy_hq
                } else {
                    let mut best: Option<Axial> = None;
                    let mut bd = 99;
                    for nb in neighbors_for(enemy_hq, faction) {
                        if self.faction_count_at(nb, enemy_faction) > 0 {
                            continue;
                        }
                        let d = hex_distance(upos, nb);
                        if d < bd {
                            bd = d;
                            best = Some(nb);
                        }
                    }
                    best.unwrap_or(enemy_hq)
                };
                if self.units[i].path.last() != Some(&goal) || (self.tick + ord) % 3 == 0 {
                    let path = self.plan_path(upos, faction, goal, cfg.path_crowd_weight);
                    if !path.is_empty() {
                        let u = &mut self.units[i];
                        u.path = path;
                        u.move_required = HEX_MOVE_COST;
                    }
                }
                continue;
            }

            // ---------------- 普通步兵（射程 2，骑兵同样按这个分支） ----------------
            if holding {
                let u = &mut self.units[i];
                u.path.clear();
                u.move_progress = 0;
                u.move_required = 0;
                continue;
            }
            let (uq, ur, us) = (upos.q, upos.r, -upos.q - upos.r);
            let mut target_pos: Option<Axial> = None;
            let mut best_score = -999999.0f64;
            for e in &enemies {
                let jitter = self.roll_jitter(2.5);
                let sc = score_enemy(jitter, uq, ur, us, e, sf);
                if sc > best_score {
                    best_score = sc;
                    target_pos = Some(e.pos);
                }
            }
            let Some(tp) = target_pos else { continue };

            let dist = hex_distance(upos, tp);
            if dist == 1 {
                if u_idx >= 0 && slot_load[u_idx as usize] > 1 {
                    let mut flank_step: Option<Axial> = None;
                    for nb in neighbors_for(tp, faction) {
                        let nb_idx = self.grid_index(nb);
                        if nb_idx < 0 || hex_distance(upos, nb) != 1 {
                            continue;
                        }
                        if self.faction_count_at(nb, enemy_faction) == 0 && slot_load[nb_idx as usize] == 0 {
                            flank_step = Some(nb);
                            break;
                        }
                    }
                    if let Some(fs) = flank_step {
                        slot_load[u_idx as usize] -= 1;
                        let fi = self.grid_index(fs);
                        slot_load[fi as usize] += 1;
                        let u = &mut self.units[i];
                        u.path = vec![fs, tp];
                        u.move_required = HEX_MOVE_COST;
                        continue;
                    }
                }
                let u = &mut self.units[i];
                u.path = vec![tp];
                u.move_progress = 0;
                u.move_required = HEX_MOVE_COST;
                continue;
            }

            if !self.units[i].path.is_empty() && (self.tick + ord) % 3 != 0 {
                continue;
            }
            let mut best_slot: Option<Axial> = None;
            let mut best_slot_cost = 999999.0f64;
            for nb in neighbors_for(tp, faction) {
                let nb_idx = self.grid_index(nb);
                if nb_idx < 0 || self.faction_count_at(nb, enemy_faction) > 0 {
                    continue;
                }
                let base = (hex_distance(upos, nb) * 10 + slot_load[nb_idx as usize] * cfg.slot_crowd_cost) as f64;
                let c = base + self.roll_jitter(1.8);
                if c < best_slot_cost {
                    best_slot_cost = c;
                    best_slot = Some(nb);
                }
            }

            if let Some(bs) = best_slot {
                if u_idx >= 0 {
                    slot_load[u_idx as usize] -= 1;
                }
                let bi = self.grid_index(bs);
                slot_load[bi as usize] += 1;
                let mut path = self.plan_path(upos, faction, bs, cfg.path_crowd_weight);
                path.push(tp);
                let u = &mut self.units[i];
                if u.path.is_empty() || (!path.is_empty() && u.path[0] != path[0]) {
                    u.move_progress = 0;
                }
                u.path = path;
                u.move_required = HEX_MOVE_COST;
            } else {
                let path = self.plan_path(upos, faction, tp, cfg.path_crowd_weight);
                if !path.is_empty() {
                    let u = &mut self.units[i];
                    u.path = path;
                    u.move_required = HEX_MOVE_COST;
                }
            }
        }
    }
}
