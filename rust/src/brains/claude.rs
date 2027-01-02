//! 集中决战派。作者：Claude Code（Claude Opus 5.6，2027-01-01）。
//!
//! 每一路都先凑够守军的 [`ODDS`] 倍才一起出发，守军里算上藏在城里看不见的嫡系；打了就打到底；
//! 挑“又肥又虚又近”的县打，刚易手、保安团还没补起来的优先。残营回家补满再上。
use super::*;

/// 集结够守军的几倍才动手。
const ODDS: f64 = 1.2;
/// 估出来的隐藏嫡系，按几成算在城里。
const HIDE: f64 = 0.3;
/// 最多同时打几路。
const FRONTS: usize = 4;
/// 每个营留多少工业当补给，再谈征兵。
const LARDER: f64 = 200.0;
/// 不到这么多个满员连的营，不参加新的进攻。
const FIT: f64 = 6.0;

/// 一路进攻：打哪个县、从哪天开始、派了哪些营、出发了没有。
#[derive(Serialize, Deserialize)]
struct Strike {
    town: usize,
    since: f64,
    bats: Vec<u16>,
    going: bool,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Claude {
    strikes: Vec<Strike>,
    /// 打不动、走不到的，过几天再说：县 → 哪天解禁。
    avoid: HashMap<usize, f64>,
}

impl Claude {
    /// 看不见的嫡系：守方附近各县的人力够造几个营，打个折（有的派出去了、有的打光了）。
    fn hidden(v: &View, i: usize) -> f64 {
        let t = &v.towns[i];
        let (low, high) = v.nigh[i].split_at(v.nigh[i].partition_point(|&j| (j as usize) < i));
        // 附近的县已经挑好了（半径更大），按编号加，次序和翻全图一样
        let near = low.iter().map(|&j| j as usize).chain([i]).chain(high.iter().map(|&j| j as usize));
        let men: f64 = near.map(|j| &v.towns[j]).filter(|x| x.owner == t.owner && hex_distance(x.at, t.at) <= 60).map(|x| x.cap / 2.0 + x.men * v.day).sum();
        (men / COST_MEN).floor().min(2.0) * BATTALION as f64 * HIDE
    }

    /// 打第 `i` 个县要多少个满员连。至少两个营：单个营去，碰上一个营守城就白送。
    fn need(v: &View, i: usize) -> f64 {
        let seen: f64 = v.foes.iter().filter(|f| !f.militia && hex_distance(f.at, v.towns[i].at) <= 24).map(|f| f.men).sum();
        ((v.towns[i].guard + seen.max(Self::hidden(v, i))) * ODDS).max(16.0)
    }

    /// 又肥又虚又近的县，和打它要派的营（近的先派）。
    fn pick(&self, v: &View, fit: &[&Bat]) -> Option<(usize, Vec<u16>)> {
        (0..v.towns.len())
            .filter(|&i| !v.ours(i) && self.avoid.get(&i).is_none_or(|&d| v.day > d) && self.strikes.iter().all(|s| s.town != i))
            .filter_map(|i| {
                let t = &v.towns[i];
                let mut near: Vec<&Bat> = fit.iter().copied().filter(|b| hex_distance(b.at, t.at) <= FAR && v.hop(b, i) == Some(i)).collect();
                if near.is_empty() {
                    return None;
                }
                let need = Self::need(v, i);
                near.sort_by_key(|b| (hex_distance(b.at, t.at), b.id));
                let (mut sum, mut take, mut far) = (0.0, Vec::new(), 0);
                for b in near {
                    if sum < need {
                        (sum, far) = (sum + b.men, hex_distance(b.at, t.at));
                        take.push(b.id);
                    }
                }
                // 一天大约走 60 格；清大城更慢；刚好够的不如绰绰有余的
                let days = far as f64 / 60.0 + t.size as f64 / 150.0 + 1.0;
                (sum >= need).then(|| (t.worth * 80.0 / (need + 6.0) / days, i, take))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|x| (x.1, x.2))
    }
}

impl Brain for Claude {
    keeps!();

    fn think(&mut self, v: &View) -> Vec<Cmd> {
        let mut out = v.govern();
        for (c, why) in v.refused {
            if let (Cmd::Send(b, ..), true) = (c, why.contains("走不到")) {
                let avoid = &mut self.avoid;
                self.strikes.retain(|s| {
                    let bad = s.going && b.iter().any(|x| s.bats.contains(x));
                    if bad {
                        avoid.insert(s.town, v.day + 20.0);
                    }
                    !bad
                });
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
        // 各路进攻：拿下了、打光了、等太久没凑齐，就撤掉
        let men = |ids: &[u16]| v.bats.iter().filter(|b| ids.contains(&b.id)).map(|b| b.men).sum::<f64>();
        for s in &mut self.strikes {
            s.bats.retain(|x| v.bats.iter().any(|b| b.id == *x));
        }
        let avoid = &mut self.avoid;
        self.strikes.retain(|s| {
            let force = men(&s.bats);
            let over = v.ours(s.town) || if s.going { force < 4.0 } else { force < Self::need(v, s.town) * 0.9 || v.day - s.since > 4.0 };
            if over && !v.ours(s.town) {
                avoid.insert(s.town, v.day + if s.going { 4.0 } else { 1.0 });
            }
            !over
        });
        // 出征的营不抽回去救火：抽走一个，剩下的就成了以少打多
        let busy: HashSet<u16> = self.strikes.iter().flat_map(|s| s.bats.clone()).collect();
        let mut free: Vec<&Bat> = v.bats.iter().filter(|b| !busy.contains(&b.id)).collect();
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
        // 剩下的整营够打哪里，就再开一路
        while self.strikes.len() < FRONTS {
            let fit: Vec<&Bat> = free.iter().copied().filter(|b| b.men >= FIT && b.food > 0.45 && b.org > 0.4).collect();
            let Some((town, bats)) = self.pick(v, &fit) else { break };
            free.retain(|b| !bats.contains(&b.id));
            self.strikes.push(Strike { town, since: v.day, bats, going: false });
        }
        for s in &mut self.strikes {
            let goal = v.towns[s.town].at;
            if s.going {
                continue;
            }
            // 先到离目标最近的自家县集结；离目标差不多远的直接一起走
            let Some(camp) = (0..v.towns.len()).filter(|&k| v.ours(k)).min_by_key(|&k| (hex_distance(v.towns[k].at, goal), k)) else { continue };
            let go: Vec<&Bat> = v.bats.iter().filter(|b| s.bats.contains(&b.id)).collect();
            let d: Vec<i32> = go.iter().map(|b| hex_distance(b.at, goal)).collect();
            let even = d.iter().max().unwrap_or(&0) - d.iter().min().unwrap_or(&0) <= 15;
            if even || go.iter().all(|b| hex_distance(b.at, v.towns[camp].at) <= 14 || hex_distance(b.at, goal) <= 30) {
                s.going = true;
                out.push(v.go(&s.bats, s.town));
                continue;
            }
            for b in go {
                if let Some(k) = v.hop(b, camp) {
                    out.push(v.go(&[b.id], k));
                }
            }
        }
        self.rest(v, &free, out)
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
