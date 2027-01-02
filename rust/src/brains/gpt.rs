//! 经略派。作者：Codex CLI（gpt-6.2-sol，2027-01-01）。
//! 按新增产出、夺县所需的兵力与工业、以及战线变化给候选县定价。
//! 先留补给和补员的钱，再征兵；有限的人力优先用于恢复已有营和组成有胜算的攻城队。
//! 每支队伍独立领任务，能同时吃下多个相邻弱县；打不动就撤回补充，隔几天再估价。
//! 防守优先保住税源和新占县，超出就近援军能力的战斗交给保安团拖延。

use super::*;

#[derive(Default, Serialize, Deserialize)]
pub struct Steward {
    attacks: Vec<Attack>,
    cooldown: Vec<i32>,
}

#[derive(Serialize, Deserialize)]
struct Attack {
    town: usize,
    bats: Vec<u16>,
    started: f64,
}

#[derive(Default)]
struct Local {
    enemy: f64,
    regular: f64,
    approaching: f64,
    ally: f64,
    supply: i32,
    border: f64,
}

struct Bid {
    town: usize,
    bats: Vec<usize>,
    score: f64,
}

impl Steward {
    fn ready(b: &Bat) -> bool {
        b.men >= 5.5 && b.food >= 0.55 && b.org >= 0.58 && b.routing == 0
    }

    fn reach(v: &View, b: &Bat, i: usize, limit: i32) -> bool {
        hex_distance(b.at, v.towns[i].at) <= limit && !v.dead.contains(&(b.near, i))
    }

    fn survey(v: &View) -> Vec<Local> {
        v.towns
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut local = Local {
                    supply: 999,
                    ..Local::default()
                };
                for f in &v.foes {
                    let d = hex_distance(t.at, f.at);
                    let force = f.men * if f.gun { 1.3 } else { 1.0 };
                    if !f.militia && d <= 32 {
                        local.approaching += force * (1.0 - f64::from((d - 15).max(0)) / 25.0);
                    }
                    if d <= 17 {
                        local.enemy += force;
                        if !f.militia {
                            local.regular += force;
                        }
                    }
                }
                for a in &v.allies {
                    if hex_distance(t.at, a.at) <= 12 {
                        local.ally += a.men;
                    }
                }
                for &j in &v.seats[v.head as usize] {
                    local.supply = local.supply.min(hex_distance(t.at, v.towns[j].at));
                }
                // 65 格以内别家的县
                local.border += v.nigh[i].iter().filter(|&&j| v.towns[j as usize].owner != v.head).count() as f64;
                local
            })
            .collect()
    }

    fn need(v: &View, local: &[Local], i: usize) -> f64 {
        let t = &v.towns[i];
        let intel = &local[i];
        let resistance = (t.guard + 0.5 * intel.regular).max(intel.enemy);
        (resistance * 1.50 + 0.6 - intel.ally * 0.35).max(6.5)
    }

    fn yield_value(t: &Town) -> f64 {
        // 前几天工业先变成出征的炮弹，剩下的才可投资。人力还要先建保安团。
        t.ind * 0.65 + t.men * 1.5 + t.worth * 9_000.0
    }

    fn deploy(v: &View, local: &[Local], out: &mut Vec<Cmd>) {
        if v.bats.len() >= v.quota {
            return;
        }
        let active = v
            .bats
            .iter()
            .filter(|b| {
                b.goal
                    .is_some_and(|p| v.towns.iter().any(|t| t.at == p && t.owner != v.head))
            })
            .count();
        let repair: f64 = v.bats.iter().map(|b| (10.0 - b.men).max(0.0) * 90.0).sum();
        let upkeep = (v.bats.len() as f64 * 255.0 + active as f64 * 300.0).max(v.fed * 0.7);
        let to_tax = 1.0 - (v.day + f64::from(BATTLE_START_HOUR) / 24.0).fract();
        let reserve =
            (upkeep * (to_tax + 0.3) + repair.min(900.0)).max(180.0 + v.bats.len() as f64 * 115.0);
        if v.industry < COST_IND + reserve {
            return;
        }
        if v.bats.len() >= 2
            && v.income[0] < upkeep + 240.0
            && v.industry < COST_IND + upkeep * 3.0 + repair
        {
            return;
        }
        let best = v
            .mine()
            .into_iter()
            .filter_map(|i| {
                let corps = v.can_deploy(i)?;
                let t = &v.towns[i];
                let front = v
                    .towns
                    .iter()
                    .enumerate()
                    .filter(|&(j, x)| x.owner != v.head && !v.dead.contains(&(i, j)))
                    .map(|(j, x)| {
                        let d = hex_distance(t.at, x.at);
                        Self::yield_value(x).sqrt()
                            / (20.0 + f64::from(d) + Self::need(v, local, j))
                    })
                    .fold(0.0, f64::max);
                let support = v
                    .bats
                    .iter()
                    .map(|b| hex_distance(t.at, b.at))
                    .min()
                    .unwrap_or(0);
                let score =
                    front / (1.0 + f64::from(support) / 125.0) / (1.0 + local[i].regular * 0.15);
                Some((score, i, corps))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        if let Some((_, i, corps)) = best {
            out.push(Cmd::Deploy(i, corps));
        }
    }

    fn send(v: &View, i: usize, bats: impl Iterator<Item = usize>, out: &mut Vec<Cmd>) {
        let ids: Vec<_> = bats
            .map(|b| &v.bats[b])
            .filter(|b| b.goal != Some(v.towns[i].at))
            .map(|b| b.id)
            .collect();
        if !ids.is_empty() {
            out.push(v.go(&ids, i));
        }
    }

    fn defend(v: &View, local: &[Local], free: &mut [bool], out: &mut Vec<Cmd>) {
        let mut danger: Vec<_> = v
            .towns
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let l = &local[i];
                let threatened = t.contested || t.flag.is_some() || l.regular >= 2.0;
                let core = t.recruiter == v.me && t.worth >= 0.016;
                let visible = if core {
                    l.approaching.max(l.regular)
                } else {
                    l.regular
                };
                let enemy = if t.flag.is_some() {
                    visible.max(4.0)
                } else {
                    visible
                };
                let need = enemy - t.guard * 0.65 - l.ally;
                if !v.ours(i) || need <= 2.5 || !threatened && !core {
                    return None;
                }
                let urgency = if t.flag.is_some() { 1.6 } else { 1.0 };
                let tax = if t.recruiter == v.me { 1.0 } else { 0.6 };
                let weak = 1.0 + (8.0 - t.guard).max(0.0) / 10.0;
                Some((Self::yield_value(t) * urgency * tax * weak, i, need))
            })
            .collect();
        danger.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, i, need) in danger {
            let mut available: Vec<_> = v
                .bats
                .iter()
                .enumerate()
                .filter(|&(j, b)| {
                    free[j]
                        && b.men >= 4.0
                        && b.food >= 0.4
                        && Self::reach(v, b, i, if v.towns[i].flag.is_some() { 25 } else { 42 })
                })
                .collect();
            available.sort_unstable_by_key(|&(_, b)| (hex_distance(b.at, v.towns[i].at), b.id));
            let mut team = Vec::new();
            let mut force = 0.0;
            for (j, b) in available {
                team.push(j);
                force += b.men;
                // 有保安团掩护时，足够拖住敌军就可以先增援。
                if force >= need * 0.95 {
                    for &j in &team {
                        free[j] = false;
                    }
                    Self::send(v, i, team.into_iter(), out);
                    break;
                }
            }
        }
    }

    fn bid(&self, v: &View, local: &[Local], free: &[bool]) -> Option<Bid> {
        let ready: Vec<_> = v
            .bats
            .iter()
            .enumerate()
            .filter(|&(j, b)| free[j] && Self::ready(b))
            .collect();
        let total: f64 = ready.iter().map(|&(_, b)| b.men).sum();
        if total < 6.5 {
            return None;
        }
        // 三天内可用的人力越少，损失一个连占用的未来征兵额度就越大。
        let recruit: f64 = v
            .towns
            .iter()
            .filter(|t| t.owner == v.head && t.recruiter == v.me)
            .map(|t| t.pool + t.men * if t.guard >= 11.9 { 3.0 } else { 1.5 })
            .sum();
        let manpower_price = 95.0 + 150.0 * COST_MEN / (COST_MEN + recruit);
        let ongoing: usize = self.attacks.iter().map(|a| a.bats.len()).sum();
        let mut best: Option<Bid> = None;
        for (i, t) in v.towns.iter().enumerate() {
            if v.ours(i) || self.cooldown[i] > v.tick || self.attacks.iter().any(|a| a.town == i) {
                continue;
            }
            let l = &local[i];
            if l.supply > SUPPLY_RANGE || t.flag.is_some_and(|(head, p)| head != v.head && p > 0.6)
            {
                continue;
            }
            // 新占空城的保安团很弱，远处正在靠近的嫡系仍可能抢先进城。
            let need = Self::need(v, local, i) + (l.approaching - l.regular).max(0.0) * 0.35;
            if need > total {
                continue;
            }
            let mut team: Vec<_> = ready
                .iter()
                .copied()
                .filter(|&(_, b)| Self::reach(v, b, i, FAR))
                .map(|(j, b)| (hex_distance(b.at, t.at), b.id, j))
                .collect();
            team.sort_unstable();
            let collector = &v.lords[t.lord as usize];
            let taxable = !collector.out && collector.head == v.head;
            let value = Self::yield_value(t) + if taxable { t.ind * 0.25 } else { 0.0 };
            let exposure = 1.0
                + f64::from(l.supply) / 105.0
                + l.border * 0.14
                + (l.approaching - l.regular).max(0.0) * 0.05;
            let income = (v.income[0] * 0.7 - ongoing as f64 * 220.0).max(0.0);
            let mut force = 0.0;
            let mut cost = 0.0;
            let mut bats = Vec::new();
            let first = team.first().map_or(0, |&(d, _, _)| d);
            for (d, _, j) in team {
                // 相距过远的营很可能轮流接敌，合计兵力再多也先等集结。
                if d - first > 30 {
                    break;
                }
                bats.push(j);
                let b = &v.bats[j];
                force += b.men * (0.8 + 0.1 * b.food + 0.1 * b.org);
                let march = f64::from(d);
                cost += 250.0 + march * 10.0;
                if force < need {
                    continue;
                }
                // 逐一比较就近加一个营的收益。优势越大，清城和阵亡补员的成本越低。
                let margin = (force / need).min(1.7);
                let days = march / 50.0 + (0.85 + t.size as f64 / 420.0) / margin;
                let losses = (need * 0.26 + l.regular * 0.30) / margin;
                let replacement = losses * (COST_IND / 10.0);
                let buffer = v.industry + income * days;
                if cost + replacement > buffer * 1.65 && (t.guard >= 5.0 || march > 55.0) {
                    continue;
                }
                let confidence = 0.45 + 0.32 * margin;
                let score = value * confidence
                    / (cost + replacement + losses * manpower_price + 350.0)
                    / days
                    / exposure;
                if best.as_ref().is_none_or(|b| score > b.score) {
                    best = Some(Bid {
                        town: i,
                        bats: bats.clone(),
                        score,
                    });
                }
                if margin >= 1.7 {
                    break;
                }
            }
        }
        best
    }

    fn assemble(&self, v: &View, local: &[Local], free: &mut [bool], out: &mut Vec<Cmd>) {
        let team: Vec<_> = v
            .bats
            .iter()
            .enumerate()
            .filter(|&(j, b)| free[j] && Self::ready(b) && v.ours(b.near))
            .collect();
        let force: f64 = team.iter().map(|&(_, b)| b.men).sum();
        if team.len() < 2 || force < 14.0 {
            return;
        }
        let mut best = None;
        for (i, t) in v.towns.iter().enumerate() {
            if !v.ours(i)
                || local[i].approaching > 4.0
                || !team.iter().all(|&(_, b)| Self::reach(v, b, i, 105))
            {
                continue;
            }
            let move_cost: i32 = team.iter().map(|&(_, b)| hex_distance(b.at, t.at)).sum();
            for (j, target) in v.towns.iter().enumerate() {
                let d = hex_distance(t.at, target.at);
                if v.ours(j)
                    || d > 85
                    || self.cooldown[j] > v.tick
                    || v.dead.contains(&(i, j))
                    || self.attacks.iter().any(|a| a.town == j)
                {
                    continue;
                }
                let need = Self::need(v, local, j);
                if need > force {
                    continue;
                }
                let score = Self::yield_value(target)
                    / (25.0 + f64::from(d) + need)
                    / (36.0 + f64::from(move_cost));
                if best.is_none_or(|(old, _)| score > old) {
                    best = Some((score, i));
                }
            }
        }
        if let Some((_, i)) = best {
            // 已经在向同一安全县集结的营保持原命令。
            for &(j, _) in &team {
                free[j] = false;
            }
            Self::send(v, i, team.into_iter().map(|(j, _)| j), out);
        }
    }

    fn rest(v: &View, local: &[Local], free: &[bool], out: &mut Vec<Cmd>) {
        for (j, b) in v.bats.iter().enumerate() {
            if !free[j] {
                continue;
            }
            let within_home = v.ours(b.near) && local[b.near].regular < 2.0;
            let hostile_goal = b
                .goal
                .is_some_and(|p| v.towns.iter().any(|t| t.at == p && t.owner != v.head));
            if within_home && !hostile_goal {
                continue;
            }
            let home = v
                .towns
                .iter()
                .enumerate()
                .filter(|&(i, _)| v.ours(i) && Self::reach(v, b, i, FAR))
                .min_by(|&(i, a), &(j, c)| {
                    let risk =
                        |k: usize, p| f64::from(hex_distance(b.at, p)) + local[k].regular * 5.0;
                    risk(i, a.at).total_cmp(&risk(j, c.at)).then(i.cmp(&j))
                });
            if let Some((i, _)) = home {
                Self::send(v, i, std::iter::once(j), out);
            } else if hostile_goal {
                out.push(Cmd::Halt(vec![b.id]));
            }
        }
    }
}

impl Brain for Steward {
    keeps!();

    fn think(&mut self, v: &View) -> Vec<Cmd> {
        let mut out = v.govern();
        if v.bats.is_empty() && v.industry < COST_IND + 180.0 {
            self.attacks.clear();
            return out;
        }
        self.cooldown.resize(v.towns.len(), 0);
        let local = Self::survey(v);
        if out.is_empty() {
            Self::deploy(v, &local, &mut out);
        }
        let appointed = out.iter().find_map(|cmd| match cmd {
            Cmd::Appoint(_, b, _, _) => Some(*b),
            _ => None,
        });
        let mut free: Vec<_> = v.bats.iter().map(|b| Some(b.id) != appointed).collect();
        let assigned: Vec<_> = self
            .attacks
            .iter()
            .flat_map(|a| a.bats.iter().copied())
            .collect();
        self.attacks.retain_mut(|attack| {
            let i = attack.town;
            if v.ours(i) {
                return false;
            }
            let mut team: Vec<_> = v
                .bats
                .iter()
                .enumerate()
                .filter(|&(j, b)| free[j] && attack.bats.contains(&b.id))
                .collect();
            let mut force: f64 = team.iter().map(|&(_, b)| b.men).sum();
            let holding = v.towns[i].flag.is_some_and(|(head, _)| head == v.head);
            let elapsed = v.day - attack.started;
            let timed_out = elapsed > 5.0 + v.towns[i].size as f64 / 210.0;
            let intel = &local[i];
            let at = v.towns[i].at;
            let on_site = team.iter().any(|&(_, b)| hex_distance(b.at, at) <= 12);
            let mut need = Self::need(v, &local, i);
            if on_site {
                // 贴近市中心后用现场所见修正保安团估算。留出余量给未发现的残敌。
                need = need.min(intel.enemy * 1.5 + 3.0);
            }
            // 已经接敌时，仅动用能及时赶到、并且足以恢复优势的增援。
            if !holding
                && !timed_out
                && force >= 4.0
                && force < need * 0.93
                && local[i].regular >= 2.5
            {
                let reinforcement = v
                    .bats
                    .iter()
                    .enumerate()
                    .filter(|&(j, b)| {
                        free[j]
                            && !assigned.contains(&b.id)
                            && Self::ready(b)
                            && force + b.men >= need
                            && Self::reach(v, b, i, 28)
                    })
                    .min_by_key(|&(_, b)| (hex_distance(b.at, v.towns[i].at), b.id));
                if let Some((j, b)) = reinforcement {
                    attack.bats.push(b.id);
                    team.push((j, b));
                    force += b.men;
                }
            }
            let minimum = if on_site && intel.enemy < 2.0 {
                2.4
            } else {
                3.8
            };
            let weak = force < minimum || (elapsed > 0.55 && force < need * 0.68);
            let stranded = !team
                .iter()
                .any(|&(_, b)| b.goal == Some(v.towns[i].at) || Self::reach(v, b, i, FAR));
            if stranded || !holding && (weak || timed_out) {
                self.cooldown[i] = v.tick + (2.0 * DAY) as i32;
                return false;
            }
            for &(j, _) in &team {
                free[j] = false;
            }
            Self::send(
                v,
                i,
                team.into_iter()
                    .filter(|&(_, b)| Self::reach(v, b, i, FAR))
                    .map(|(j, _)| j),
                &mut out,
            );
            true
        });
        Self::defend(v, &local, &mut free, &mut out);
        // 每小时最多发起一路，给参谋留出查长路线的余量。
        if let Some(bid) = self.bid(v, &local, &free) {
            for &j in &bid.bats {
                free[j] = false;
            }
            Self::send(v, bid.town, bid.bats.iter().copied(), &mut out);
            self.attacks.push(Attack {
                town: bid.town,
                bats: bid.bats.into_iter().map(|j| v.bats[j].id).collect(),
                started: v.day,
            });
        } else {
            self.assemble(v, &local, &mut free, &mut out);
        }
        Self::rest(v, &local, &free, &mut out);
        out
    }
}
