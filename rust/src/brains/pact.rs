//! 各派共用：和谁停战、和谁结盟、盟友告急救不救。只看公开的地盘、信用和自己看得见的敌人。
//! 总要给自己留一家打得过的邻居，不然大家都停战，仗就打不下去了。
use super::*;
use crate::pact::MAX_ALLIES;

/// 比我小到这个程度的是肥肉，不跟他停战。
const PREY: f64 = 0.6;
/// 留着打的邻居，最多比我大这么多倍。
const MATCH: f64 = 1.3;
/// 比双方都大这么多倍，才算共同的威胁。
const THREAT: f64 = 1.3;
/// 信用低于这个数，不停战；低于下一个数，不结盟。
const SHADY: f64 = 50.0;
const TRUSTY: f64 = 70.0;
/// 盟友的县离我的营这么近（格）才去救；最多派出几分之一的营。
const RESCUE: i32 = 100;
const LEND: usize = 4;

impl View<'_> {
    /// 第 `i` 个县能打：不是自己的，也没有和县主停战、结盟。
    pub fn foe(&self, i: usize) -> bool {
        !self.ours(i) && !self.ties.contains_key(&self.towns[i].owner)
    }

    pub(super) fn share(&self, k: u16) -> f64 {
        self.lords[k as usize].share
    }

    /// 和 `k` 挨着的各家首领，从小到大。
    pub(super) fn next_to(&self, k: u16) -> std::collections::BTreeSet<u16> {
        self.seats[k as usize].iter().flat_map(|&i| &self.nigh[i]).map(|&j| self.towns[j as usize].owner).filter(|&o| o != k).collect()
    }

    /// 我被人打着：有县被插旗，或者敌军压过守军。
    pub(super) fn pressed_by(&self) -> std::collections::BTreeSet<u16> {
        let mut out = std::collections::BTreeSet::new();
        for &i in &self.seats[self.me as usize] {
            let t = &self.towns[i];
            out.extend(t.flag.map(|f| f.0).filter(|&f| f != self.me));
            let near: Vec<&Foe> = self.foes.iter().filter(|f| !f.militia && hex_distance(f.at, t.at) <= 16).collect();
            if near.iter().map(|f| f.men).sum::<f64>() > t.guard * 0.5 {
                out.extend(near.iter().map(|f| f.who));
            }
        }
        out
    }

    /// 愿不愿意和 `k` 停战（或结盟）；不愿意的理由。
    pub fn weigh_pact(&self, k: u16, ally: bool) -> Result<(), &'static str> {
        let (mine, his) = (self.share(self.me), self.share(k));
        if self.lords[k as usize].trust < if ally { TRUSTY } else { SHADY } {
            return Err("信不过你");
        }
        let around = self.next_to(self.me);
        if !around.contains(&k) {
            return Err("隔得太远，没什么好谈");
        }
        let pressed = self.pressed_by();
        if ally {
            let his_side = self.next_to(k);
            let big = mine.max(his) * THREAT;
            let common = around.iter().any(|x| *x != k && his_side.contains(x) && !self.ties.contains_key(x) && self.share(*x) >= big);
            if !common {
                return Err("没有共同的敌人");
            }
            return if his < mine / 3.0 { Err("你帮不上忙") } else { Ok(()) };
        }
        if his < mine * PREY && !pressed.contains(&k) {
            return Err("你还不够格");
        }
        // 正打着他、又没吃亏，不停
        if !pressed.contains(&k) && self.bats.iter().any(|b| b.goal.is_some_and(|p| self.seats[k as usize].iter().any(|&i| self.towns[i].at == p))) {
            return Err("正打在兴头上");
        }
        let left: Vec<u16> = around.iter().copied().filter(|x| *x != k && !self.ties.contains_key(x)).collect();
        if !left.iter().any(|&x| self.share(x) <= mine * MATCH) {
            return Err("别处没仗可打");
        }
        if left.len() < around.len() - left.len() {
            return Err("停战的已经够多了");
        }
        Ok(())
    }

    /// 首领每天看一遍：一天最多提一个停战、一个结盟。
    pub fn parley(&self) -> Vec<Cmd> {
        if !self.is_head() {
            return Vec::new();
        }
        let around = self.next_to(self.me);
        let mine = self.share(self.me);
        // 还没到期的约不用再谈
        let open = |k: u16, ally: bool| !self.cold.contains(&k) && match self.ties.get(&k) {
            None => true,
            Some(t) => !t.broken && (t.ally == ally && t.left <= crate::pact::RENEW_DAYS || ally && !t.ally),
        };
        let pressed = self.pressed_by();
        let pick = |ally: bool| around.iter().copied()
            .filter(|&k| open(k, ally) && self.weigh_pact(k, ally).is_ok())
            // 比我大太多的看不上我；盟友名额
            .filter(|&k| if ally { self.lords[k as usize].allies < MAX_ALLIES && self.lords[self.me as usize].allies < MAX_ALLIES || self.ties.get(&k).is_some_and(|t| t.ally) } else { mine >= PREY * self.share(k) })
            // 先找正打我的，再找最大的
            .max_by(|&a, &b| pressed.contains(&a).cmp(&pressed.contains(&b)).then(self.share(a).total_cmp(&self.share(b))).then(b.cmp(&a)));
        let ally = pick(true);
        let truce = pick(false).filter(|k| Some(*k) != ally);
        ally.map(|k| Cmd::Parley(k, true)).into_iter().chain(truce.map(|k| Cmd::Parley(k, false))).collect()
    }

    /// 盟友的哪个县告急、派哪些营去：只派闲着的，最多四分之一。`sent` = 已经派出去几个。
    pub(crate) fn rescue(&self, sent: usize) -> Vec<(u16, usize)> {
        let most = ((self.bats.len() + sent) / LEND).saturating_sub(sent);
        if most == 0 || !self.pressed_by().is_empty() {
            return Vec::new();
        }
        let sos: Vec<usize> = (0..self.towns.len()).filter(|&i| {
            let t = &self.towns[i];
            self.ties.get(&t.owner).is_some_and(|x| x.ally && !x.broken) && (t.flag.is_some() || t.contested)
        }).collect();
        let mut out: Vec<(i32, u16, usize)> = self.bats.iter()
            .filter(|b| b.men >= 7.0 && b.food >= 0.7 && b.org >= 0.7 && b.routing == 0 && self.ours(b.near) && b.goal.is_none_or(|p| p == self.towns[b.near].at))
            .filter_map(|b| sos.iter().map(|&i| (hex_distance(b.at, self.towns[i].at), b.id, i)).filter(|x| x.0 <= RESCUE && !self.dead.contains(&(b.near, x.2))).min())
            .collect();
        out.sort_unstable();
        out.into_iter().take(most).map(|x| (x.1, x.2)).collect()
    }
}
