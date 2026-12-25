//! GPT 的双翼进攻与大本营防御。规划只使用传入的迷雾局面。

use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub const ID: &str = "lab-gpt";
pub const NAME: &str = "GPT";

const GARRISON_DIVISOR: usize = 8;
const RESERVE_DIVISOR: usize = 6;
const FIELD_PERIOD: i32 = 6;

#[derive(Clone, Copy)]
enum Role {
    Garrison,
    Reserve(Axial),
    Gun(Axial),
    Wing { lane: usize, committed: bool },
}

#[derive(Default)]
pub struct Ai {
    roles: HashMap<String, Role>,
    board: Board,
    gates: [Axial; 2],
    routes: [Vec<i32>; 3],
    siege: Option<Siege>,
    last_home_threat: i32,
}

#[derive(Default)]
struct Siege {
    batteries: Vec<Axial>,
    advancing: bool,
    assault: bool,
}

#[derive(Default)]
struct Board {
    cols: i32,
    rows: i32,
    positions: Vec<Axial>,
    neighbors: Vec<[Option<usize>; 6]>,
}

impl Board {
    fn new(w: &World, me: Faction) -> Self {
        let mut board = Self {
            cols: w.cols,
            rows: w.rows,
            ..Self::default()
        };
        board.positions = w.tiles.iter().map(|t| t.pos).collect();
        board.neighbors = board
            .positions
            .iter()
            .map(|&p| neighbors_for(p, me).map(|n| board.cell(n)))
            .collect();
        board
    }

    fn cell(&self, p: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(p);
        (c >= 0 && c < self.cols && r >= 0 && r < self.rows).then_some((r * self.cols + c) as usize)
    }

    fn field(&self, goal: Axial, cost: &[i32]) -> Vec<i32> {
        let mut distance = vec![i32::MAX; self.positions.len()];
        let g = self.cell(goal).unwrap();
        distance[g] = 0;
        let mut queue = BinaryHeap::from([Reverse((0, g))]);
        while let Some(Reverse((d, c))) = queue.pop() {
            if d != distance[c] {
                continue;
            }
            let next = d + cost[c];
            for &n in self.neighbors[c].iter().flatten() {
                if next < distance[n] {
                    distance[n] = next;
                    queue.push(Reverse((next, n)));
                }
            }
        }
        distance
    }
}

#[derive(Default)]
struct Cell {
    friends: i32,
    enemies: Vec<usize>,
    claimed: i32,
    danger: i32,
    pinned: bool,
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
    let normal = atk.min(def) * 0.14;
    let excess = (atk - def).max(0.0) * 0.38;
    (normal + excess).max(1.5) * LETHALITY_FACTOR
}

fn ratio(u: &Unit) -> f64 {
    (u.strength / tpl(u.kind).max_strength).max(0.25)
}

fn battery_distance(p: Axial, batteries: &[Axial]) -> i32 {
    batteries
        .iter()
        .map(|&b| hex_distance(p, b))
        .min()
        .unwrap_or(i32::MAX)
}

impl Ai {
    pub fn new() -> Self {
        Self::default()
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.board = Board::new(w, me);
        let hq = headquarters(w.cols, w.rows, me);
        let enemy = headquarters(w.cols, w.rows, me.enemy());
        let (x, y) = axial_to_offset(hq);
        let (ex, _) = axial_to_offset(enemy);
        let forward = (ex - x).signum();
        let pos = |c: i32, r: i32| offset_to_axial(c.clamp(0, w.cols - 1), r.clamp(0, w.rows - 1));
        self.gates = [pos(ex - 9 * forward, 5), pos(ex - 9 * forward, w.rows - 6)];
        let mut inf = Vec::new();
        let mut guns = Vec::new();
        for u in w
            .units
            .iter()
            .filter(|u| u.faction == me && u.strength > 0.0)
        {
            match u.kind {
                UnitKind::Infantry => inf.push(u),
                UnitKind::Artillery => guns.push(u),
            }
        }

        let guard = (inf.len() / GARRISON_DIVISOR).clamp(2, 18).min(inf.len());
        let reserve = (inf.len() / RESERVE_DIVISOR)
            .clamp(2, 44)
            .min(inf.len() - guard);
        inf.sort_by_key(|u| hex_distance(u.pos, hq));
        for u in inf.drain(..guard) {
            self.roles.insert(u.id.clone(), Role::Garrison);
        }
        let mut defenders: Vec<_> = inf.drain(..reserve).collect();
        defenders.sort_by_key(|u| axial_to_offset(u.pos).1);
        for (i, u) in defenders.into_iter().enumerate() {
            let r = y + i as i32 - reserve as i32 / 2;
            let depth = if (r - y).abs() < 3 { 4 } else { 2 };
            self.roles
                .insert(u.id.clone(), Role::Reserve(pos(x + depth * forward, r)));
        }
        inf.sort_by_key(|u| axial_to_offset(u.pos).1);
        let split = inf.len().div_ceil(2);
        for (i, u) in inf.into_iter().enumerate() {
            self.roles.insert(
                u.id.clone(),
                Role::Wing {
                    lane: usize::from(i >= split),
                    committed: false,
                },
            );
        }

        guns.sort_by_key(|u| axial_to_offset(u.pos).1);
        let gun_count = guns.len() as i32;
        for (i, u) in guns.into_iter().enumerate() {
            let i = i as i32;
            let r = y + i / 2 - gun_count / 4 + i % 2;
            let depth = if i % 2 == 0 {
                3
            } else if r == y {
                -1
            } else {
                0
            };
            self.roles
                .insert(u.id.clone(), Role::Gun(pos(x + depth * forward, r)));
        }
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        if self.board.positions.is_empty() {
            self.form(w, me);
        }
        let hq = headquarters(w.cols, w.rows, me);
        let enemy_hq = headquarters(w.cols, w.rows, me.enemy());
        let enemy_cell = self.board.cell(enemy_hq).unwrap();
        let mut cells: Vec<Cell> = (0..self.board.positions.len())
            .map(|_| Cell::default())
            .collect();
        let mut hostile = Vec::new();
        let mut wings = Vec::new();
        let mut guns = Vec::new();
        let mut reserve = Vec::new();
        let mut guard = Vec::new();
        for (i, u) in w.units.iter().enumerate().filter(|(_, u)| u.strength > 0.0) {
            let c = self.board.cell(u.pos).unwrap();
            if u.faction != me {
                if cells[c].enemies.is_empty() {
                    hostile.push(c);
                }
                cells[c].enemies.push(i);
                continue;
            }
            cells[c].friends += 1;
            let role = self.roles.get_mut(&u.id).unwrap();
            match *role {
                Role::Garrison => guard.push(i),
                Role::Reserve(post) => reserve.push((i, post)),
                Role::Gun(post) => guns.push((i, post)),
                Role::Wing { lane, committed } => {
                    let committed = committed
                        || hex_distance(u.pos, self.gates[lane]) <= 5
                        || hex_distance(u.pos, enemy_hq) <= 15;
                    *role = Role::Wing { lane, committed };
                    wings.push((i, if committed { 2 } else { lane }));
                }
            }
        }
        let board = &self.board;
        let home_threat: usize = hostile
            .iter()
            .filter(|&&c| hex_distance(board.positions[c], hq) <= 15)
            .map(|&c| cells[c].enemies.len())
            .sum();
        if home_threat >= 4 {
            self.last_home_threat = w.tick;
        }
        let enemy_batteries: Vec<_> = hostile
            .iter()
            .copied()
            .filter(|&c| hex_distance(board.positions[c], enemy_hq) <= 14)
            .filter(|&c| {
                cells[c]
                    .enemies
                    .iter()
                    .any(|&i| w.units[i].kind == UnitKind::Artillery)
            })
            .map(|c| board.positions[c])
            .collect();
        let garrison_size = cells[enemy_cell].enemies.len();
        let can_grab = garrison_size == 0
            && wings
                .iter()
                .any(|&(i, _)| hex_distance(w.units[i].pos, enemy_hq) <= VISION_RANGE);
        if self.siege.is_none()
            && (garrison_size >= 13
                || garrison_size >= 5 && enemy_batteries.len() >= 6
                || garrison_size > 0 && enemy_batteries.len() >= 10)
        {
            self.siege = Some(Siege::default());
        }
        if let Some(siege) = &mut self.siege {
            // Positions that leave vision remain relevant for staging. Drop them
            // as soon as a friendly observer confirms the battery has moved.
            siege.batteries.retain(|&p| {
                !w.units.iter().any(|u| {
                    u.faction == me && u.strength > 0.0 && hex_distance(u.pos, p) <= VISION_RANGE
                })
            });
            siege.batteries.extend(enemy_batteries);
            siege.batteries.sort_unstable_by_key(|&p| (p.q, p.r));
            siege.batteries.dedup();
        }
        for &c in &hostile {
            for &n in board.neighbors[c].iter().flatten() {
                cells[n].danger += 1;
            }
        }
        if self.routes[0].is_empty() || w.tick % FIELD_PERIOD == 0 {
            let mut cost: Vec<i32> = cells
                .iter()
                .map(|c| 10 + 16 * c.danger + if c.enemies.is_empty() { 0 } else { 115 })
                .collect();
            // Avoid taking a whole column of infantry through a visible battery's range.
            for &c in &hostile {
                if !cells[c]
                    .enemies
                    .iter()
                    .any(|&i| w.units[i].kind == UnitKind::Artillery)
                {
                    continue;
                }
                let a = board.positions[c];
                for dq in -10i32..=10 {
                    for dr in (-10).max(-10 - dq)..=10.min(10 - dq) {
                        if let Some(n) = board.cell(Axial {
                            q: a.q + dq,
                            r: a.r + dr,
                        }) {
                            cost[n] += 2;
                        }
                    }
                }
            }
            for (f, goal) in self
                .routes
                .iter_mut()
                .zip([self.gates[0], self.gates[1], enemy_hq])
            {
                *f = board.field(goal, &cost);
            }
        }

        let mut out = Vec::new();
        let mut remaining: Vec<_> = w.units.iter().map(|u| u.strength).collect();
        let can_redeploy = w.tick - self.last_home_threat > 20;
        let mut gun_posts = vec![None; w.units.len()];
        let mut expedition = vec![false; w.units.len()];
        if let Some(siege) = &mut self.siege {
            guns.sort_by_key(|&(i, post)| (hex_distance(post, hq), i));
            let home_battery = guns.len().div_ceil(5);
            let expeditionary = guns
                .iter()
                .skip(home_battery)
                .filter(|&&(i, _)| can_redeploy || hex_distance(w.units[i].pos, hq) > 20);
            let mut slots: Vec<(usize, i32)> = Vec::new();
            for &(i, _) in expeditionary.clone() {
                expedition[i] = true;
            }
            if !siege.advancing && !siege.batteries.is_empty() {
                for (c, &p) in board.positions.iter().enumerate() {
                    let d = hex_distance(p, enemy_hq);
                    if d <= 18
                        && cells[c].enemies.is_empty()
                        && battery_distance(p, &siege.batteries) == 11
                    {
                        slots.push((c, d));
                    }
                }
                let staged = expeditionary
                    .clone()
                    .filter(|&&(i, _)| battery_distance(w.units[i].pos, &siege.batteries) <= 11)
                    .count();
                let deployed = expeditionary.clone().count();
                if deployed > 0 && staged * 4 >= deployed * 3 {
                    siege.advancing = true;
                } else {
                    let mut chosen = vec![false; cells.len()];
                    for &(i, _) in expeditionary {
                        let u = &w.units[i];
                        let target = slots
                            .iter()
                            .copied()
                            .filter(|&(c, _)| !chosen[c])
                            .min_by_key(|&(c, d)| {
                                hex_distance(u.pos, board.positions[c]) * 5 + d * 2
                            });
                        if let Some((c, _)) = target {
                            chosen[c] = true;
                            gun_posts[i] = Some(board.positions[c]);
                        }
                    }
                }
            }
            let supporting = guns
                .iter()
                .filter(|&&(i, _)| {
                    expedition[i] && battery_distance(w.units[i].pos, &siege.batteries) <= 10
                })
                .count();
            let infantry = wings
                .iter()
                .filter(|&&(i, _)| hex_distance(w.units[i].pos, enemy_hq) <= 19)
                .count();
            if supporting >= 8 && infantry >= 24 {
                siege.assault = true;
            }
        }
        let batteries = self
            .siege
            .as_ref()
            .map_or(&[][..], |siege| siege.batteries.as_slice());
        for &(i, post) in &guns {
            let u = &w.units[i];
            let from = board.cell(u.pos).unwrap();
            let under_counterfire = battery_distance(u.pos, batteries) <= 10;
            let assembling = gun_posts[i].is_some_and(|p| p != u.pos);
            let atk =
                ARTILLERY.attack * ratio(u).max(0.3) * stack_attack_efficiency(cells[from].friends);
            let shot = |e: &Unit| {
                damage(atk, tpl(e.kind).defense * ratio(e)) * entrench_factor_art(e.entrench)
            };
            let target = hostile
                .iter()
                .copied()
                .filter(|&c| (2..=10).contains(&hex_distance(u.pos, board.positions[c])))
                .filter(|&c| {
                    !expedition[i]
                        || !under_counterfire
                            && (!assembling || c == enemy_cell && garrison_size >= 13)
                        || cells[c]
                            .enemies
                            .iter()
                            .any(|&j| w.units[j].kind == UnitKind::Artillery)
                })
                .map(|c| {
                    let d = hex_distance(hq, board.positions[c]);
                    let urgency = 1.0 + f64::from((10 - d).max(0)) * 0.085;
                    let mut value = 0.0;
                    for &j in &cells[c].enemies {
                        let e = &w.units[j];
                        if remaining[j] <= 0.0 {
                            continue;
                        }
                        let hit = shot(e);
                        let fragility = 1.0 + 0.8 * (1.0 - ratio(e));
                        let weight = if e.kind == UnitKind::Artillery {
                            4.5
                        } else {
                            1.0
                        };
                        let kill = if hit >= remaining[j] { 0.6 } else { 0.0 };
                        value += weight * (hit.min(remaining[j]) * fragility + kill);
                    }
                    (c, value * urgency)
                })
                .filter(|&(_, value)| value > 0.0)
                .max_by(|&(a, va), &(b, vb)| va.total_cmp(&vb).then(b.cmp(&a)));
            if let Some((c, _)) = target {
                for &j in &cells[c].enemies {
                    remaining[j] -= shot(&w.units[j]) * 0.96;
                }
                cells[c].pinned = true;
                let p = board.positions[c];
                if u.bombard_target != Some(p) {
                    out.push(Order {
                        unit: u.id.clone(),
                        bombard: Some(p),
                        ..Order::default()
                    });
                }
            } else if expedition[i] {
                let goal = gun_posts[i]
                    .or_else(|| {
                        batteries
                            .iter()
                            .copied()
                            .min_by_key(|&p| hex_distance(u.pos, p))
                    })
                    .unwrap_or(enemy_hq);
                Self::approach(board, &mut cells, &mut out, u, goal, false);
            } else {
                Self::approach(board, &mut cells, &mut out, u, post, false);
            }
        }

        // Bring fresh bodies onto the objective before artillery can finish
        // every member of a depleted garrison in the same salvo.
        let healthy = guard
            .iter()
            .filter(|&&i| w.units[i].strength >= 35.0)
            .count();
        let needed = if home_threat > 0 { 3 } else { 1 };
        for _ in healthy..needed {
            let Some((k, _)) = reserve
                .iter()
                .enumerate()
                .filter(|&(_, &(i, _))| w.units[i].strength >= 35.0 || guard.is_empty())
                .min_by_key(|&(_, &(i, _))| {
                    let u = &w.units[i];
                    (hex_distance(u.pos, hq), Reverse(u.strength as i32))
                })
            else {
                break;
            };
            let i = reserve.swap_remove(k).0;
            self.roles.insert(w.units[i].id.clone(), Role::Garrison);
            guard.push(i);
        }
        for i in guard {
            Self::approach(board, &mut cells, &mut out, &w.units[i], hq, false);
        }

        self.intercept(w, &mut cells, &mut out, reserve, &hostile, hq);

        let siege_slots = board.neighbors[enemy_cell];
        let mut support_slots = Vec::new();
        if garrison_size > 0 {
            for &c in siege_slots.iter().flatten() {
                for &n in board.neighbors[c].iter().flatten() {
                    if hex_distance(board.positions[n], enemy_hq) == 2
                        && cells[n].enemies.is_empty()
                    {
                        support_slots.push((n, 0));
                    }
                }
            }
            support_slots.sort_unstable();
            support_slots.dedup();
        }
        let assault = self.siege.as_ref().is_some_and(|siege| siege.assault);
        wings.sort_by_key(|&(i, route)| {
            let u = &w.units[i];
            (
                u8::from(garrison_size == 0 || hex_distance(u.pos, enemy_hq) != 1),
                self.routes[route][board.cell(u.pos).unwrap()],
                Reverse(u.strength as i32),
                i,
            )
        });
        let mut siege_load = [0; 6];
        for (i, route) in wings {
            let u = &w.units[i];
            let from = board.cell(u.pos).unwrap();
            let distance = hex_distance(u.pos, enemy_hq);
            if !can_grab && !assault && route == 2 && distance <= 20 && batteries.len() >= 5 {
                // Keep the wings within supporting distance, but outside the
                // overlapping arcs until the expeditionary guns reduce them.
                let exposure = |p: Axial| {
                    batteries
                        .iter()
                        .filter(|&&b| hex_distance(p, b) <= 10)
                        .count()
                };
                let current = exposure(u.pos);
                if current <= 1 && battery_distance(u.pos, batteries) <= 11 {
                    hold(&mut out, u);
                    continue;
                }
                if current > 1
                    && let Some(&n) = board.neighbors[from]
                        .iter()
                        .flatten()
                        .filter(|&&c| cells[c].enemies.is_empty())
                        .filter(|&&c| exposure(board.positions[c]) < current)
                        .min_by_key(|&&c| {
                            (
                                exposure(board.positions[c]),
                                cells[c].danger,
                                hex_distance(board.positions[c], enemy_hq),
                                cells[c].friends + cells[c].claimed,
                            )
                        })
                {
                    cells[n].claimed += 1;
                    move_one(&mut out, u, board.positions[n]);
                    continue;
                }
            }
            if !cells[enemy_cell].enemies.is_empty() && distance <= 7 {
                let slot = siege_slots
                    .iter()
                    .enumerate()
                    .filter_map(|(k, &c)| c.map(|c| (k, c)))
                    .filter(|&(k, c)| cells[c].enemies.is_empty() && siege_load[k] < 3)
                    .min_by_key(|&(k, c)| {
                        let d = hex_distance(u.pos, board.positions[c]);
                        6 * d + siege_load[k] * 11 + cells[c].danger * 4
                    });
                if let Some((k, c)) = slot {
                    siege_load[k] += 1;
                    if c == from {
                        move_one(&mut out, u, enemy_hq);
                    } else {
                        Self::approach(board, &mut cells, &mut out, u, board.positions[c], true);
                    }
                    continue;
                }
                if let Some((c, load)) = support_slots.iter_mut().min_by_key(|(c, load)| {
                    6 * hex_distance(u.pos, board.positions[*c]) + 12 * *load + 4 * cells[*c].danger
                }) {
                    *load += 1;
                    Self::approach(board, &mut cells, &mut out, u, board.positions[*c], true);
                    continue;
                }
            }
            let field = &self.routes[route];
            let score = |c: usize| {
                let p = board.positions[c];
                let blocked = if cells[c].enemies.is_empty() { 0 } else { 115 };
                field[c]
                    + 10
                    + blocked
                    + 16 * cells[c].danger
                    + 4 * cells[c].friends
                    + 5 * cells[c].claimed
                    - if u.path.first() == Some(&p) { 12 } else { 0 }
            };
            if distance == 1 && cells[enemy_cell].enemies.is_empty() {
                move_one(&mut out, u, enemy_hq);
            } else if let Some(&n) = board.neighbors[from]
                .iter()
                .flatten()
                .min_by_key(|&&c| score(c))
            {
                cells[n].claimed += 1;
                move_one(&mut out, u, board.positions[n]);
            }
        }
        out
    }

    fn approach(
        board: &Board,
        cells: &mut [Cell],
        out: &mut Vec<Order>,
        u: &Unit,
        goal: Axial,
        fight: bool,
    ) {
        if u.pos == goal {
            hold(out, u);
            return;
        }
        let from = board.cell(u.pos).unwrap();
        let distance = hex_distance(u.pos, goal);
        let step = board.neighbors[from]
            .iter()
            .flatten()
            .copied()
            .filter(|&c| cells[c].enemies.is_empty() || fight)
            .filter(|&c| hex_distance(board.positions[c], goal) < distance)
            .min_by_key(|&c| {
                let p = board.positions[c];
                let blocked = if cells[c].enemies.is_empty() { 0 } else { 90 };
                2 * cells[c].friends + 3 * cells[c].claimed + 4 * cells[c].danger + blocked
                    - if u.path.first() == Some(&p) { 12 } else { 0 }
            });
        if let Some(c) = step {
            cells[c].claimed += 1;
            move_one(out, u, board.positions[c]);
        } else {
            hold(out, u);
        }
    }

    fn intercept(
        &self,
        w: &World,
        cells: &mut [Cell],
        out: &mut Vec<Order>,
        mut reserve: Vec<(usize, Axial)>,
        hostile: &[usize],
        hq: Axial,
    ) {
        let board = &self.board;
        let intruders: Vec<_> = hostile
            .iter()
            .copied()
            .filter(|&c| hex_distance(board.positions[c], hq) <= 14)
            .collect();
        let mut slots = Vec::new();
        for &c in &intruders {
            for &n in board.neighbors[c].iter().flatten() {
                if cells[n].enemies.is_empty() && board.positions[n] != hq {
                    slots.push((n, c));
                }
            }
        }

        // Resolve immediate attacks in groups so the first company to arrive can wait
        // for a crossfire instead of trading blows alone.
        let mut assigned = vec![false; w.units.len()];
        let mut struck = vec![false; cells.len()];
        for _ in 0..reserve.len() {
            let best = intruders
                .iter()
                .copied()
                .filter(|&c| !struck[c])
                .filter_map(|c| {
                    let p = board.positions[c];
                    let mut dirs = [false; 6];
                    let mut power = 0.0;
                    let mut defense = 0.0;
                    let mut trench = 0;
                    for &(i, _) in &reserve {
                        let u = &w.units[i];
                        if assigned[i] || hex_distance(u.pos, p) != 1 {
                            continue;
                        }
                        let dir = hex_dir_toward(p, u.pos).unwrap();
                        dirs[dir] = true;
                        trench = trench.max(trench_from(&w.tiles[c].dug, dir));
                        let from = board.cell(u.pos).unwrap();
                        power += INFANTRY.attack
                            * ratio(u)
                            * stack_attack_efficiency(cells[from].friends);
                        defense += INFANTRY.defense * ratio(u);
                    }
                    if power == 0.0 {
                        return None;
                    }
                    let targets = &cells[c].enemies;
                    let lead = targets
                        .iter()
                        .map(|&j| &w.units[j])
                        .max_by(|a, b| a.strength.total_cmp(&b.strength))
                        .unwrap();
                    let counter: f64 = targets
                        .iter()
                        .map(|&j| tpl(w.units[j].kind).attack * ratio(&w.units[j]))
                        .sum();
                    let pin = if cells[c].pinned {
                        SUPPRESSED_RETURN_FIRE
                    } else {
                        1.0
                    };
                    let flank = 1.0 + 0.2 * (dirs.iter().filter(|&&d| d).count() - 1) as f64;
                    let dealt = damage(power * flank, tpl(lead.kind).defense * ratio(lead))
                        * entrench_factor(trench);
                    let received = damage(
                        counter * pin * stack_attack_efficiency(targets.len() as i32),
                        defense,
                    );
                    let urgency = if hex_distance(hq, p) <= 3 { 1.8 } else { 1.0 };
                    Some((
                        c,
                        urgency * dealt - 0.8 * received
                            + if dealt >= lead.strength { 7.0 } else { 0.0 },
                    ))
                })
                .max_by(|&(_, a), &(_, b)| a.total_cmp(&b));
            let Some((c, value)) = best else { break };
            if value < 0.1 {
                break;
            }
            struck[c] = true;
            let p = board.positions[c];
            for &(i, _) in &reserve {
                let u = &w.units[i];
                if !assigned[i] && hex_distance(u.pos, p) == 1 {
                    assigned[i] = true;
                    move_one(out, u, p);
                }
            }
        }

        let mut posts = vec![0; cells.len()];
        reserve.sort_by_key(|&(i, _)| hex_distance(w.units[i].pos, hq));
        for (i, post) in reserve {
            if assigned[i] {
                continue;
            }
            let u = &w.units[i];
            let target = slots.iter().copied().min_by_key(|&(n, c)| {
                let enemy_dist = hex_distance(board.positions[c], hq);
                hex_distance(board.positions[n], u.pos) * 8
                    + enemy_dist * 6
                    + posts[n] * 26
                    + cells[n].danger * 4
                    - if struck[c] { 8 } else { 0 }
            });
            if let Some((n, _)) = target {
                posts[n] += 1;
                Self::approach(board, cells, out, u, board.positions[n], false);
            } else {
                Self::approach(board, cells, out, u, post, false);
            }
        }
    }
}
