//! 集中决战派（Claude）。一次只打一个目标：先在离目标最近的自家县集结，兵力够守军的 [`ODDS`] 倍才一起出发；
//! 挑“又肥又虚又近”的县打，刚易手、保安团还没补起来的优先。残营回家补满再上。
use super::*;

/// 集结够守军的几倍才动手。
const ODDS: f64 = 1.5;
/// 每个营留多少工业当补给，再谈征兵。
const LARDER: f64 = 500.0;
/// 不到这么多个满员连的营，不参加新的进攻。
const FIT: f64 = 6.0;

#[derive(Default)]
pub struct Claude {
    /// 主攻目标、从哪天开始盯着它。
    target: Option<(usize, f64)>,
    /// 已经下令出发。
    going: bool,
    /// 打不动、走不到的，过几天再说：县 → 哪天解禁。
    avoid: HashMap<usize, f64>,
}

impl Claude {
    fn need(v: &View, i: usize) -> f64 {
        (v.guard(i) * ODDS).max(8.0)
    }

    fn pick(&self, v: &View, fit: &[&Bat]) -> Option<usize> {
        let have: f64 = fit.iter().map(|b| b.men).sum();
        (0..v.towns.len())
            .filter(|&i| !v.ours(i) && self.avoid.get(&i).is_none_or(|&d| v.day > d))
            .filter(|&i| Self::need(v, i) <= have && fit.iter().any(|b| v.hop(b, i) == Some(i)))
            .map(|i| {
                let t = &v.towns[i];
                let far = fit.iter().map(|b| hex_distance(b.at, t.at)).min().unwrap_or(0) as f64;
                // 一天大约走 60 格；清大城更慢
                let days = far / 60.0 + t.size as f64 / 150.0 + 1.0;
                (t.worth * 80.0 / (Self::need(v, i) + 6.0) / days, i)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|x| x.1)
    }
}

impl Brain for Claude {
    fn think(&mut self, v: &View) -> Vec<Cmd> {
        let mut out = v.govern();
        for (c, why) in v.refused {
            if matches!(c, Cmd::Send(..)) && why.contains("走不到") {
                if let Some((i, _)) = self.target.take() {
                    self.avoid.insert(i, v.day + 20.0);
                    self.going = false;
                }
            }
        }
        // 征兵：留够补给，在离前线最近、能部署的县
        if v.industry > COST_IND + LARDER * v.bats.len() as f64 {
            let mut at: Vec<usize> = v.mine();
            at.sort_by_key(|&i| (v.front(v.towns[i].at), i));
            if let Some((i, c)) = at.into_iter().find_map(|i| v.can_deploy(i).map(|c| (i, c))) {
                out.push(Cmd::Deploy(i, c));
            }
        }
        let mut free: Vec<&Bat> = v.bats.iter().collect();
        // 自家的县有人在插旗、或者敌军压过守军：就近派够得着、打得过的去救
        let mut alarm: Vec<(f64, usize)> = (0..v.towns.len())
            .filter(|&i| v.ours(i) && (v.towns[i].flag.is_some() || v.foes_near(v.towns[i].at, 14) > 3.0))
            .map(|i| (v.towns[i].worth * if v.towns[i].recruiter == v.me { 2.0 } else { 1.0 }, i))
            .collect();
        alarm.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, i) in alarm {
            let at = v.towns[i].at;
            let want = (v.foes_near(at, 16) * 1.2 - v.towns[i].guard).max(4.0);
            let mut near: Vec<&Bat> = free.iter().copied().filter(|b| hex_distance(b.at, at) <= 70 && b.men >= 3.0 && v.hop(b, i) == Some(i)).collect();
            near.sort_by_key(|b| (hex_distance(b.at, at), b.id));
            let (mut sum, mut send) = (0.0, Vec::new());
            for b in near {
                if sum < want {
                    sum += b.men;
                    send.push(b.id);
                }
            }
            if sum >= want * 0.8 {
                free.retain(|b| !send.contains(&b.id));
                out.push(v.go(&send, i));
            }
        }
        let fit: Vec<&Bat> = free.iter().copied().filter(|b| b.men >= FIT && b.food > 0.45 && b.org > 0.4).collect();
        // 目标拿下了、守军变多了、拖太久了：换一个
        if let Some((i, since)) = self.target {
            let force: f64 = free.iter().filter(|b| b.goal == Some(v.towns[i].at)).map(|b| b.men).sum();
            let lost = if self.going { force < v.guard(i).min(v.foes_near(v.towns[i].at, 16)) * 0.7 || force < 4.0 } else { fit.iter().map(|b| b.men).sum::<f64>() < Self::need(v, i) };
            if v.ours(i) || lost || v.day - since > 8.0 {
                if !v.ours(i) && self.going {
                    self.avoid.insert(i, v.day + 4.0);
                }
                (self.target, self.going) = (None, false);
            }
        }
        if self.target.is_none() {
            self.target = self.pick(v, &fit).map(|i| (i, v.day));
            self.going = false;
        }
        let Some((i, _)) = self.target else {
            return self.rest(v, &free, out);
        };
        let goal = v.towns[i].at;
        if self.going {
            // 已经在打：新来的整营跟上，打残的继续打完
            let add: Vec<u16> = fit.iter().filter(|b| b.goal != Some(goal) && hex_distance(b.at, goal) <= 60).map(|b| b.id).collect();
            if !add.is_empty() {
                out.push(v.go(&add, i));
            }
            let rest: Vec<&Bat> = free.into_iter().filter(|b| b.goal != Some(goal) && !add.contains(&b.id)).collect();
            return self.rest(v, &rest, out);
        }
        // 集结：离目标最近的自家县
        let Some(camp) = (0..v.towns.len()).filter(|&k| v.ours(k)).min_by_key(|&k| (hex_distance(v.towns[k].at, goal), k)) else { return out };
        let mut ready: Vec<&Bat> = Vec::new();
        let mut come: Vec<&Bat> = fit.clone();
        come.sort_by_key(|b| (hex_distance(b.at, goal), b.id));
        let need = Self::need(v, i);
        let (mut sum, mut taken) = (0.0, Vec::new());
        for b in come {
            if sum >= need * 1.3 {
                break;
            }
            sum += b.men;
            taken.push(b.id);
            if hex_distance(b.at, v.towns[camp].at) <= 14 || hex_distance(b.at, goal) <= 30 {
                ready.push(b);
            } else if let Some(k) = v.hop(b, camp) {
                out.push(v.go(&[b.id], k));
            }
        }
        if ready.iter().map(|b| b.men).sum::<f64>() >= need {
            self.going = true;
            out.push(v.go(&ready.iter().map(|b| b.id).collect::<Vec<_>>(), i));
        }
        let rest: Vec<&Bat> = free.into_iter().filter(|b| !taken.contains(&b.id)).collect();
        self.rest(v, &rest, out)
    }
}

impl Claude {
    /// 没任务的：残营和断粮的回最近的自家县补充，整营守在最靠前线的自家县。
    fn rest(&self, v: &View, bats: &[&Bat], mut out: Vec<Cmd>) -> Vec<Cmd> {
        for b in bats {
            let home = (0..v.towns.len()).filter(|&k| v.ours(k) && !v.towns[k].contested).min_by_key(|&k| (hex_distance(v.towns[k].at, b.at), k));
            if let Some(k) = home.filter(|&k| hex_distance(v.towns[k].at, b.at) > 8) {
                if let Some(k) = v.hop(b, k) {
                    out.push(v.go(&[b.id], k));
                }
            }
        }
        out
    }
}
