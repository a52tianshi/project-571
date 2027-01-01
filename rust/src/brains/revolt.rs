//! 各派共用：当下属的什么时候反，当上级的怎么加税、怎么稳住人。
//! 三个条件凑齐才动手：想反（怨气）、敢反（附近的兵够）、有机会。不掷骰子。
use super::court::{gift_worth, LARDER};
use super::*;
use crate::revolt::*;

/// 怨气到多少：请求减税；想反；愿意跟着别人一起反。
const SORE: f64 = 40.0;
const FED_UP: f64 = 60.0;
const JOIN_IN: f64 = 50.0;
/// 看附近多远的兵（格，100 格 = 50 公里）。
const AROUND: i32 = 100;
/// 投靠别人时，加上他家在附近的兵，够原势力的几成就敢。
const TURN_ODDS: f64 = 0.7;
/// 把兵调回自己的县，最多等几天。
const GATHER_DAYS: i32 = 2;
/// 营离县城这么近，才算进了控制区。
const INSIDE: i32 = 5;

/// 下属下一步打算。
pub(crate) enum Plan {
    Calm,
    /// 先把兵调回自己的县：哪个营去哪个县。
    Gather(Vec<(u16, usize)>),
    /// 兵到位了，等机会。
    Ready,
    Act(Cmd),
}

impl View<'_> {
    /// 军阀 `k` 正在收税的县。
    pub(super) fn held_by(&self, k: u16) -> Vec<usize> {
        let from = self.taxes.partition_point(|x| x.0 < k);
        self.taxes[from..].iter().take_while(|x| x.0 == k).map(|x| x.1).collect()
    }

    /// 军阀 `k` 名下各县的平均税率。
    pub(crate) fn rate(&self, k: u16) -> f64 {
        let own = self.held_by(k);
        own.iter().map(|&i| self.towns[i].law as f64).sum::<f64>() / own.len().max(1) as f64
    }

    /// 这几个军阀（连同手下）要反，是原势力在他们各县周围的几倍：（他们的兵，别人的兵）。
    fn sides(&self, team: &[u16]) -> (f64, f64) {
        let towns: Vec<Axial> = team.iter().flat_map(|&k| self.held_by(k)).map(|i| self.towns[i].at).collect();
        let rebel = |x: u16| team.iter().any(|&k| self.under(x, k));
        let (mut ours, mut theirs) = (0.0, 0.0);
        let mine = self.bats.iter().map(|b| (self.me, b.at, b.men));
        for (k, at, men) in mine.chain(self.allies.iter().map(|a| (a.lord, a.at, a.men))) {
            if rebel(k) {
                ours += men;
            } else if towns.iter().any(|&t| hex_distance(t, at) <= AROUND) {
                theirs += men;
            }
        }
        (ours, theirs)
    }

    /// 首领 `from` 来策反我这个下属，跟不跟。
    pub(crate) fn turn(&self, from: u16, gift: f64) -> Result<f64, &'static str> {
        let me = &self.lords[self.me as usize];
        if me.settled {
            return Err("刚换过旗");
        }
        if me.bats.unwrap_or(0) == 0 {
            return Err("手上没兵，走不了");
        }
        if self.gap(from, self.head) > AROUND {
            return Err("离得太远，靠不住");
        }
        let friends: f64 = self.foes.iter().filter(|f| f.who == from && !f.militia && self.mine().iter().any(|&i| hex_distance(self.towns[i].at, f.at) <= AROUND)).map(|f| f.men).sum();
        let (ours, theirs) = self.sides(&[self.me]);
        let share = self.lords[from as usize].share;
        // 原势力眼看要完，不看怨气就走
        if self.falling {
            return if share > self.lords[self.head as usize].share { Ok(100.0 + share) } else { Err("你也自身难保") };
        }
        let want = me.grudge.unwrap_or(0.0) + gift_worth(gift) - (100.0 - self.lords[from as usize].trust) * 0.2;
        if want < FED_UP {
            return Err("现在的上级待我不薄");
        }
        if ours + friends < TURN_ODDS * theirs {
            return Err("他的兵就在旁边，不敢动");
        }
        Ok(want + 10.0 * share)
    }

    /// 当下属的盘算。`since` = 从哪一回合开始收兵的。
    pub(crate) fn brew(&self, since: Option<i32>) -> Plan {
        let me = &self.lords[self.me as usize];
        let grudge = me.grudge.unwrap_or(0.0);
        let troops = |k: u16| self.lords[k as usize].bats.unwrap_or(0);
        if me.up.is_none() || me.settled || grudge < JOIN_IN || troops(self.me) == 0 || me.holds == 0 {
            return Plan::Calm;
        }
        // 同一个上级手下，一样不满的人
        let mut team: Vec<u16> = (0..self.lords.len() as u16)
            .filter(|&k| {
                let l = &self.lords[k as usize];
                k != self.me && l.up == me.up && !l.out && !l.human && !l.settled && troops(k) > 0 && l.holds > 0 && l.grudge.unwrap_or(0.0) >= JOIN_IN
            })
            .collect();
        let dare = |t: &[u16]| {
            let (ours, theirs) = self.sides(t);
            ours >= theirs
        };
        let alone = grudge >= FED_UP && dare(&[self.me]);
        team.push(self.me);
        team.sort_unstable();
        let angry = team.iter().any(|&k| self.lords[k as usize].grudge.unwrap_or(0.0) >= FED_UP);
        if !alone && !(team.len() > 1 && angry && dare(&team)) {
            return Plan::Calm;
        }
        // 每个县至少要有自己的一个营，反了才带得走
        let own = self.held_by(self.me);
        let near = |i: usize, b: &Bat| hex_distance(b.at, self.towns[i].at);
        let lack: Vec<usize> = own.iter().copied().filter(|&i| !self.bats.iter().any(|b| near(i, b) <= INSIDE)).collect();
        let mut free: Vec<&Bat> = self.bats.iter().filter(|b| own.iter().all(|&i| near(i, b) > INSIDE)).collect();
        let mut go = Vec::new();
        for i in lack.iter().copied() {
            let Some(n) = (0..free.len()).filter(|&n| self.hop(free[n], i).is_some()).min_by_key(|&n| (near(i, free[n]), free[n].id)) else { continue };
            go.push((free.swap_remove(n).id, i));
        }
        let waited = since.is_some_and(|t| self.tick - t >= GATHER_DAYS * DAY as i32);
        if lack.len() == own.len() || !go.is_empty() && !waited {
            return Plan::Gather(go);
        }
        let boss = me.up.unwrap();
        let far = !self.allies.iter().any(|a| a.lord == boss && own.iter().any(|&i| hex_distance(a.at, self.towns[i].at) <= AROUND));
        if grudge < 100.0 && !self.shaken && !self.uprising && !far {
            return Plan::Ready;
        }
        Plan::Act(if alone { Cmd::Secede } else { Cmd::Swear(true) })
    }

    /// 怨气够了就请求减税。
    pub(crate) fn beg(&self) -> bool {
        let me = &self.lords[self.me as usize];
        me.up.is_some() && me.may_plead && me.grudge.unwrap_or(0.0) >= SORE && self.rate(self.me) > 10.0
    }

    /// 下属 `k` 靠得住：还算服气，或者周围全是我这边的兵、反不了。
    pub(super) fn trusted(&self, k: u16) -> bool {
        let (ours, theirs) = self.sides(&[k]);
        self.lords[k as usize].grudge.unwrap_or(0.0) < SORE * 0.75 || ours < 0.7 * theirs
    }

    /// 削藩：只要下属还算服气，或者他周围全是我这边的兵、反不了，就一点点加税。
    /// 有怨气又压不住的：先拨工业安抚，最恨的先拨；没钱拨了，又在求减税，才减 1 个点。
    pub(crate) fn squeeze(&self) -> Vec<Cmd> {
        let mut out = Vec::new();
        let mut spare = self.industry - LARDER * self.bats.len() as f64;
        let sore = |k: u16| self.lords[k as usize].grudge.unwrap_or(0.0);
        let mut subs: Vec<u16> = (0..self.lords.len() as u16).filter(|&k| self.lords[k as usize].up == Some(self.me) && !self.lords[k as usize].out).collect();
        subs.sort_by(|&a, &b| sore(b).total_cmp(&sore(a)).then(a.cmp(&b)));
        for k in subs {
            let l = &self.lords[k as usize];
            let (ours, theirs) = self.sides(&[k]);
            let (sore, safe) = (sore(k), ours < 0.7 * theirs);
            let angry = sore >= SORE * 0.75 && !safe;
            let paid = angry && l.eased < 10.0 && spare >= COST_IND;
            if paid {
                spare -= COST_IND;
                out.push(Cmd::Give(k, COST_IND));
            }
            for i in self.held_by(k) {
                let t = &self.towns[i];
                if t.law < FULL && t.law_wait == 0 && (safe || sore < SORE * 0.75) {
                    out.push(Cmd::Law(i, t.law.saturating_add(LAW_STEP).min(FULL)));
                } else if angry && !paid && l.eased < 5.0 && l.plea && t.law > 10 {
                    out.push(Cmd::Law(i, t.law - 1));
                }
            }
        }
        out
    }
}
