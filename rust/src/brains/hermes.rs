//! 后发制人派。作者：Hermes Agent（deepseek/deepseek-v4.1-flash-1214，2027-01-01）。
//!
//! 流派：稳扎稳打的防守反击。先把自家的县守成铁桶，盯着邻居在攻城里拼光之后，
//! 再从最虚的那块连片吃下去。
//! 思路：
//!   1. 看家第一：每个自家县都算“看得见的敌军 vs 保安团＋已驻守的营”，
//!      有人插旗、被争夺、或敌军压过守军就打告急，最近的能打到的营立刻回援。
//!   2. 每回合给闲着的营按边界的“缺口”布防；离前线越近、越值钱、越缺兵的县先补。
//!      伤营、断粮的营退回最近的安稳县补员。
//!   3. 征兵留足一天的补给钱（昨天补给花多少就留多少），在离前线最近、能部署的县征。
//!   4. 反击只打看得见把握的仗：
//!      - 刚易手、保安团还没补起来的软柿子（估计守军 < SOFT）：一个健康营就去拿；
//!      - 满编的县（守军约 12 连）：要凑够 1.65 倍、而且出手后家里至少还留 HOME 个连看门；
//!       不够就按兵不动，先把营摆在最虚的边界县。
//!      - 打分偏向连片的县：紧挨自家地盘的优先，远的、飞地的不去。
//!   5. 硬目标先在离目标最近的自家县集结，到位后再一起压上去；打不动、走不到的
//!      记进黑名单，过几天再看。打下的新县由守备营驻着，等保安团补起来再挪窝。
//!   6. 收税、提拔下属沿用 `View::govern`。
//!
//! 所有遍历都用下标/BTreeMap，排序都有下标兜底，同样的局势必给同样的命令。
use super::*;
use std::collections::BTreeMap;

/// 打满编县要的兵力倍数。
const ODDS: f64 = 1.55;
/// 估计守军少于这个连数的县，算刚易手的软柿子，一个营就敢去。
const SOFT: f64 = 3.0;
/// 参加进攻的最低兵力（连）。
const FIT: f64 = 6.0;
/// 出手进攻时，家里至少留下的兵力（连）。
const HOME: f64 = 8.0;
/// 集合 / 到位判定距离（格）。
const NEAR: i32 = 20;

#[derive(Serialize, Deserialize)]
pub struct Hermes {
    /// 主攻目标和开始盯它的那天。
    target: Option<(usize, f64)>,
    /// 已经下令出发。
    going: bool,
    /// 打不动、走不到的：县 → 哪天解禁。
    avoid: BTreeMap<usize, f64>,
    /// 上次看到的归属和易手时刻。
    seen: Vec<(u16, f64)>,
}

impl Default for Hermes {
    fn default() -> Self {
        Hermes { target: None, going: false, avoid: BTreeMap::new(), seen: Vec::new() }
    }
}

impl Hermes {
    /// `p` 周围 `d` 格里真在野外的敌军兵力：蹲在自家县城里的保安团不算威胁。
    fn threat(v: &View, p: Axial, d: i32) -> f64 {
        v.foes
            .iter()
            .filter(|f| hex_distance(f.at, p) <= d)
            .filter(|f| !(f.militia && v.towns.iter().any(|t| t.at == f.at && t.owner == f.who)))
            .map(|f| f.men)
            .sum()
    }

    /// 打第 `i` 个县大概要多少兵力（连）。
    fn need(v: &View, i: usize) -> f64 {
        // 看得见的敌军按大一圈算，免得人家近在眼前还当空城
        let g = v.guard(i).max(v.foes_near(v.towns[i].at, 16));
        if g < SOFT {
            10.0
        } else {
            (g * ODDS).max(10.0)
        }
    }
}

impl Brain for Hermes {
    keeps!();

    fn think(&mut self, v: &View) -> Vec<Cmd> {
        let n = v.towns.len();
        let mut out = v.govern();
        let m = v.bats.len();

        // ---- 记忆：县归谁、什么时候易手（用来认刚打下来的虚县） ----
        if self.seen.len() != n {
            self.seen = (0..n).map(|i| (v.towns[i].owner, -99.0)).collect();
        }
        for i in 0..n {
            if self.seen[i].0 != v.towns[i].owner {
                self.seen[i] = (v.towns[i].owner, v.day);
            }
        }
        // 走不到的目标记黑名单
        for (c, why) in v.refused {
            if let Cmd::Send(_, x, y) = c {
                if why.contains("走不到") {
                    let at = offset_to_axial(*x, *y);
                    if let Some(i) = v.towns.iter().position(|t| t.at == at) {
                        self.avoid.insert(i, v.day + 12.0);
                        if self.target.is_some_and(|(t, _)| t == i) {
                            (self.target, self.going) = (None, false);
                        }
                    }
                }
            }
        }

        // ---- 征兵：留足明天的补给钱 ----
        let larder = v.fed * 1.1 + 120.0;
        if v.industry >= COST_IND + larder {
            let mut at: Vec<usize> = v.mine();
            at.sort_by_key(|&i| (v.front(v.towns[i].at), -(v.towns[i].pool as i64), i));
            if let Some((i, c)) = at.into_iter().find_map(|i| v.can_deploy(i).map(|c| (i, c))) {
                out.push(Cmd::Deploy(i, c));
            }
        }

        // ---- 每营现在瞄着哪个县 ----
        let gidx: Vec<Option<usize>> = v
            .bats
            .iter()
            .map(|b| b.goal.and_then(|p| (0..n).find(|&i| v.towns[i].at == p)))
            .collect();
        let mut used = vec![false; m];

        // ---- 1. 看家：自家县告急就回援 ----
        let mut threat = vec![0.0f64; n];
        let mut alarm: Vec<usize> = Vec::new();
        for i in 0..n {
            if !v.ours(i) {
                continue;
            }
            let t = &v.towns[i];
            let f = Self::threat(v, t.at, 16);
            threat[i] = f;
            let flagging = t.flag.is_some() || t.contested;
            if flagging || f > t.guard * 0.8 + 2.0 {
                alarm.push(i);
            }
        }
        alarm.sort_by(|&a, &b| {
            let ua = (v.towns[a].flag.is_some() || v.towns[a].contested) as u8;
            let ub = (v.towns[b].flag.is_some() || v.towns[b].contested) as u8;
            ub.cmp(&ua)
                .then(v.towns[b].worth.total_cmp(&v.towns[a].worth))
                .then(a.cmp(&b))
        });
        // 各营已经压在哪座自家的县上（在路上的也算，免得都挤到一处）
        let mut def = vec![0.0f64; n];
        for k in 0..m {
            if let Some(i) = gidx[k] {
                if v.ours(i) {
                    def[i] += v.bats[k].men;
                }
            }
        }
        for &i in &alarm {
            let t = &v.towns[i];
            let flagging = t.flag.is_some() || t.contested;
            let want = threat[i] * 1.15 + if flagging { 8.0 } else { 0.0 };
            let mut cur = t.guard + def[i];
            if cur >= want {
                continue;
            }
            let at = t.at;
            let mut cand: Vec<usize> = (0..m)
                .filter(|&k| !used[k] && v.bats[k].men >= 2.5 && v.bats[k].routing == 0)
                .collect();
            cand.sort_by_key(|&k| (hex_distance(v.bats[k].at, at), v.bats[k].id));
            let mut ids: Vec<u16> = Vec::new();
            for k in cand {
                if cur >= want {
                    break;
                }
                let b = &v.bats[k];
                if b.near == i || v.hop(b, i) == Some(i) {
                    used[k] = true;
                    cur += b.men;
                    ids.push(b.id);
                }
            }
            if !ids.is_empty() {
                out.push(v.go(&ids, i));
            }
        }

        // ---- 2. 能打的营 ----
        let fit: Vec<usize> = (0..m)
            .filter(|&k| {
                let b = &v.bats[k];
                !used[k] && b.men >= FIT && b.food > 0.4 && b.org > 0.35 && b.routing == 0
            })
            .collect();

        // ---- 3. 目标复核 ----
        if let Some((i, since)) = self.target {
            let around: f64 = v
                .bats
                .iter()
                .filter(|b| b.goal == Some(v.towns[i].at) || hex_distance(b.at, v.towns[i].at) <= 45)
                .map(|b| b.men)
                .sum();
            // 半路发现守军比估计的多（看见了人家的营）：掉头，别送
            // 打起来了就别因为减员掉头；只有还在路上、看见守军比估计的多才撤
            let outmatched = self.going && !v.towns[i].contested && v.guard(i) > around;
            let lost = self.going && ((around < Self::need(v, i) * 0.5 && !v.towns[i].contested) || outmatched);
            if v.ours(i) {
                (self.target, self.going) = (None, false);
            } else if lost || v.day - since > 12.0 {
                if lost {
                    self.avoid.insert(i, v.day + 2.5);
                } else {
                    self.avoid.insert(i, v.day + 3.0);
                }
                (self.target, self.going) = (None, false);
                // 把人叫回最近的自家县，别让他们自己撞上去
                let home = (0..n)
                    .filter(|&k| v.ours(k) && !v.towns[k].contested)
                    .min_by_key(|&k| (v.foes_near(v.towns[k].at, 16).ceil() as i32, hex_distance(v.towns[k].at, v.towns[i].at), k));
                if let Some(k) = home {
                    let ids: Vec<u16> = v.bats.iter().filter(|b| b.goal == Some(v.towns[i].at)).map(|b| b.id).collect();
                    if !ids.is_empty() && k != i {
                        out.push(v.go(&ids, k));
                    }
                }
            }
        }

        // ---- 4. 选目标：又虚、又近、又挨着自家地盘 ----
        let free_men: f64 = fit.iter().map(|&k| v.bats[k].men).sum();
        // 家门口（50 公里内）看不见敌军才敢全押；看见敌人就留一个营看门
        let quiet = (0..n).filter(|&i| v.ours(i)).all(|i| Self::threat(v, v.towns[i].at, 100) == 0.0);
        let keep_home = if m < 2 { 999.0 } else if quiet { 0.0 } else { HOME };
        let budget = (free_men - keep_home).max(0.0);
        if self.target.is_none() {
            let mut best: Option<(f64, usize)> = None;
            for i in 0..n {
                if v.ours(i) {
                    continue;
                }
                if self.avoid.get(&i).is_some_and(|&d| v.day < d) {
                    continue;
                }
                let need = Self::need(v, i);
                if need > budget {
                    continue;
                }
                let far = fit
                    .iter()
                    .filter(|&&k| v.hop(&v.bats[k], i).is_some())
                    .map(|&k| hex_distance(v.bats[k].at, v.towns[i].at))
                    .min();
                let Some(far) = far else { continue };
                let near_own = (0..n)
                    .filter(|&k| v.ours(k))
                    .map(|k| hex_distance(v.towns[k].at, v.towns[i].at))
                    .min()
                    .unwrap_or(999);
                let t = &v.towns[i];
                let days = far as f64 / 55.0 + t.size as f64 / 180.0 + 1.5 + near_own as f64 / 80.0;
                let mut val = t.worth * 100.0 / (need + 4.0) / days;
                // 连片优先
                if near_own <= 50 {
                    val *= 1.35;
                }
                // 刚易手、后台空虚的县优先
                if self.seen[i].1 >= 0.0 && v.day - self.seen[i].1 <= 6.0 && t.guard < SOFT {
                    val *= 1.3;
                }
                if best.is_none_or(|(s, b)| val > s || (val == s && i < b)) {
                    best = Some((val, i));
                }
            }
            if let Some((_, i)) = best {
                self.target = Some((i, v.day));
                self.going = false;
            }
        }

        // ---- 5. 出击 ----
        if let Some((i, _)) = self.target {
            // 已经在往目标走的营归进攻指挥，别让守备那一段又把人叫回家
            for k in 0..m {
                if gidx[k] == Some(i) && !v.ours(i) {
                    used[k] = true;
                }
            }
            if !v.ours(i) && self.avoid.get(&i).is_none_or(|&d| v.day >= d) {
                let need = Self::need(v, i);
                let goal = v.towns[i].at;
                let on_target: f64 = v.bats.iter().filter(|b| b.goal == Some(goal)).map(|b| b.men).sum();
                let soft = need <= 10.0;
                // 软柿子：一个营直接去；否则要凑够兵力再动，不零敲碎打
                let ready = soft || on_target + (free_men - keep_home).max(0.0) >= need * 0.98;
                if ready {
                    // 已经在目标上的算上，再挑离目标最近的
                    let mut add: Vec<usize> = fit.iter().copied().filter(|&k| gidx[k] != Some(i)).collect();
                    add.sort_by_key(|&k| (hex_distance(v.bats[k].at, goal), v.bats[k].id));
                    let mut sum = on_target;
                    let mut picked: Vec<usize> = Vec::new();
                    let mut left = free_men;
                    for k in add {
                        if sum >= need * 1.05 {
                            break;
                        }
                        let men = v.bats[k].men;
                        if soft && !self.going && men < 7.5 {
                            continue;
                        }
                        // 留足看门的
                        if self.going && left - men < keep_home {
                            continue;
                        }
                        if !self.going && !soft && left - men < keep_home && sum + men < need {
                            continue;
                        }
                        left -= men;
                        sum += men;
                        picked.push(k);
                        used[k] = true;
                    }
                    if sum >= need * 0.98 {
                        // 硬目标先集结：比集合点远太多的先去最近的自家县等着
                        let camp = if soft {
                            None
                        } else {
                            (0..n)
                                .filter(|&k| v.ours(k) && !v.towns[k].contested)
                                .min_by_key(|&k| (hex_distance(v.towns[k].at, goal), k))
                        };
                        let mut direct: Vec<u16> = Vec::new();
                        let mut rally: Vec<u16> = Vec::new();
                        for &k in &picked {
                            let b = &v.bats[k];
                            match camp {
                                Some(c) if !soft && hex_distance(b.at, v.towns[c].at) > NEAR && hex_distance(b.at, goal) > NEAR => {
                                    if let Some(dest) = v.hop(b, c) {
                                        if dest == c {
                                            rally.push(b.id);
                                        } else {
                                            out.push(v.go(&[b.id], dest));
                                        }
                                    }
                                }
                                _ => {
                                    if let Some(dest) = v.hop(b, i) {
                                        if dest == i {
                                            direct.push(b.id);
                                        } else {
                                            out.push(v.go(&[b.id], dest));
                                        }
                                    }
                                }
                            }
                        }
                        // 到位的够了就压上去
                        let at_hand: f64 = on_target
                            + picked
                                .iter()
                                .filter(|&&k| {
                                    gidx[k] == Some(i)
                                        || hex_distance(v.bats[k].at, goal) <= NEAR + 4
                                        || camp.is_some_and(|c| hex_distance(v.bats[k].at, v.towns[c].at) <= NEAR)
                                })
                                .map(|&k| v.bats[k].men)
                                .sum::<f64>();
                        if at_hand >= need * 0.98 || soft {
                            if !rally.is_empty() {
                                out.push(v.go(&rally, i));
                            }
                            if !direct.is_empty() {
                                out.push(v.go(&direct, i));
                            }
                            self.going = true;
                        } else {
                            if !rally.is_empty() {
                                out.push(v.go(&rally, camp.map_or(0, |c| c)));
                            }
                        }
                    }
                }
            }
        }

        // ---- 6. 闲着的营：伤的回血，好的守最虚的边县 ----
        // 自家安稳的县：（县，离前线多远，附近的敌军），和哪个营无关，算一次
        let calm: Vec<(usize, i32, i32)> = if m == 0 { Vec::new() } else { v.seats[v.head as usize].iter().copied().filter(|&i| !v.towns[i].contested).map(|i| (i, v.front(v.towns[i].at), v.foes_near(v.towns[i].at, 16).ceil() as i32)).collect() };
        for k in 0..m {
            if used[k] || gidx[k].is_some_and(|j| !v.ours(j)) {
                continue;
            }
            let b = &v.bats[k];
            let hurt = b.men < FIT || b.food <= 0.4 || b.org <= 0.35;
            if hurt {
                // 回最近的安稳自家县补充
                let home = calm.iter().min_by_key(|x| (x.2, hex_distance(v.towns[x.0].at, b.at), x.0)).map(|x| x.0);
                if let Some(i) = home {
                    if hex_distance(v.towns[i].at, b.at) > 8 {
                        if let Some(dest) = v.hop(b, i) {
                            out.push(v.go(&[b.id], dest));
                        }
                    }
                }
                continue;
            }
            // 守备：补到缺口最大的边县
            let mut pick: Option<usize> = None;
            let mut best = (f64::MIN, 0i32, 0.0);
            for &(i, front, _) in &calm {
                let t = &v.towns[i];
                let want = threat[i] * 1.2 + if front <= 70 { 4.0 } else { 0.0 } + if t.recruiter == v.me { 2.0 } else { 0.0 };
                let gap = want - (t.guard + def[i]);
                // 缺口一样先近前线，再先值钱，最后按编号
                let better = gap.total_cmp(&best.0).then((-front).cmp(&best.1)).then(t.worth.total_cmp(&best.2));
                if pick.is_none() || better.is_gt() {
                    pick = Some(i);
                    best = (gap, -front, t.worth);
                }
            }
            if let Some(i) = pick {
                let t = &v.towns[i];
                if hex_distance(t.at, b.at) > 10 || b.goal != Some(t.at) {
                    if let Some(dest) = v.hop(b, i) {
                        out.push(v.go(&[b.id], dest));
                        def[i] += b.men;
                    }
                }
            }
        }
        out
    }
}
