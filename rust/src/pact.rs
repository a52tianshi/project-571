//! 首领之间的停战和结盟。只有首领能谈；手下跟着首领走，归顺了别人，原来谈的就作废。
//! 停战：互相打不着，对方站着的格子进不去，插不了对方的旗。结盟：再加上可以借道、可以进盟友的城帮着守。
//! 这里只管办不办得成；谈不谈、答不答应由军阀自己定（玩家，或 `brains::pact`）。
use crate::court::{OFFER_DAYS, SNUB_DAYS};
use crate::engine::*;
use crate::grand::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 一次管多少天；到期前这么多天起可以续。
pub const PACT_DAYS: i32 = 20;
pub const RENEW_DAYS: i32 = 5;
/// 最多几个盟友。
pub const MAX_ALLIES: usize = 2;
/// 毁约要提前多少小时宣布；掉多少信用。
pub const NOTICE_HOURS: i32 = 24;
pub const BREAK_TRUST: f64 = 30.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pact {
    pub a: u16,
    pub b: u16,
    /// 是结盟，不只是停战。
    pub ally: bool,
    /// 到哪一回合为止。
    pub until: i32,
    /// 谁宣布了毁约。
    pub broken: Option<u16>,
}

impl Pact {
    /// 和 `k` 订约的另一方；跟他无关是 None。
    pub fn other(&self, k: u16) -> Option<u16> {
        if self.a == k { Some(self.b) } else { (self.b == k).then_some(self.a) }
    }

    /// 还剩几天（进一）。
    pub fn left(&self, tick: i32) -> i32 {
        days(self.until - tick)
    }
}

/// `from` 提议和 `to` 停战（或结盟），等答复。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bid {
    pub from: u16,
    pub to: u16,
    pub ally: bool,
    pub at: i32,
}

/// 这么多回合是几天，零头算一天。
fn days(ticks: i32) -> i32 {
    (ticks.max(0) + DAY as i32 - 1) / DAY as i32
}

fn title(ally: bool) -> &'static str {
    if ally { "结盟" } else { "停战" }
}

impl Grand {
    /// 两家首领之间现在的约。
    pub fn pact(&self, a: u16, b: u16) -> Option<&Pact> {
        self.pacts.iter().find(|p| p.other(a) == Some(b))
    }

    pub fn allies(&self, k: u16) -> usize {
        self.pacts.iter().filter(|p| p.ally && p.other(k).is_some()).count()
    }

    /// 两家首领谈约，办不办得成。
    fn may_pact(&self, me: u16, to: u16, ally: bool) -> Result<(), String> {
        let chief = |k: u16| self.lords.get(k as usize).is_some_and(|l| !l.out && l.up.is_none());
        if !chief(me) {
            return Err("只有首领能和别家谈停战、结盟".into());
        }
        if me == to || !chief(to) {
            return Err("要找别家的首领谈".into());
        }
        let now = self.pact(me, to);
        if let Some(p) = now {
            if p.broken.is_some() {
                return Err("已经宣布毁约了，等散了伙再谈".into());
            }
            if p.ally && !ally {
                return Err("已经是盟友了".into());
            }
            if p.ally == ally && p.until - self.world.tick > RENEW_DAYS * DAY as i32 {
                return Err(format!("还有 {} 天，到期前 {RENEW_DAYS} 天再续", p.left(self.world.tick)));
            }
        }
        if ally && !now.is_some_and(|p| p.ally) {
            for k in [me, to] {
                if self.allies(k) >= MAX_ALLIES {
                    return Err(format!("{}已经有 {MAX_ALLIES} 个盟友了", self.lords[k as usize].name));
                }
            }
        }
        Ok(())
    }

    /// `me` 被 `to` 回绝过，还要等几天才能再谈。
    pub fn cold(&self, me: u16, to: u16) -> i32 {
        self.colds.get(&(me, to)).map_or(0, |&t| days(t - self.world.tick))
    }

    /// 向 `to` 提议停战或结盟。
    pub fn parley(&mut self, me: u16, to: u16, ally: bool) -> Result<(), String> {
        self.may_pact(me, to, ally)?;
        if self.bids.iter().any(|b| b.from == me && b.to == to) {
            return Err("已经派人去谈了，等他答复".into());
        }
        let wait = self.cold(me, to);
        if wait > 0 {
            return Err(format!("{}刚回绝过，{wait} 天后再谈", self.lords[to as usize].name));
        }
        self.bids.push(Bid { from: me, to, ally, at: self.world.tick });
        Ok(())
    }

    /// 答复 `from` 的提议。`why` 是回绝的理由。
    pub fn treat(&mut self, me: u16, from: u16, yes: bool, why: &str) -> Result<(), String> {
        let n = self.bids.iter().position(|b| b.from == from && b.to == me).ok_or("他没有提过，或者已经作废了")?;
        let b = self.bids.remove(n);
        let at = self.sites[self.lords[me as usize].home].at;
        if !yes {
            self.colds.insert((from, me), self.world.tick + SNUB_DAYS * DAY as i32);
            let what = format!("找{}谈{}，被回绝了{}{why}", self.lords[me as usize].name, title(b.ally), if why.is_empty() { "" } else { "：" });
            self.told(from, what, at);
            return Ok(());
        }
        self.may_pact(from, me, b.ally)?;
        let until = self.world.tick + PACT_DAYS * DAY as i32;
        let old = self.pacts.iter().position(|p| p.other(me) == Some(from));
        let fresh = old.is_none_or(|i| self.pacts[i].ally != b.ally);
        if let Some(i) = old {
            self.pacts.remove(i);
        }
        self.pacts.push(Pact { a: me.min(from), b: me.max(from), ally: b.ally, until, broken: None });
        self.pacts.sort_by_key(|p| (p.a, p.b));
        self.bids.retain(|x| !(x.from == me && x.to == from || x.from == from && x.to == me));
        // 互相插了一半的旗都拔掉
        for s in &mut self.sites {
            if [(me, from), (from, me)].iter().any(|x| s.owner.0 == x.0 && s.flag.is_some_and(|f| f.0.0 == x.1)) {
                s.flag = None;
            }
        }
        self.tie_up();
        let what = format!("和{}{}{}，{PACT_DAYS} 天", self.lords[from as usize].name, if fresh { "" } else { "续约" }, title(b.ally));
        self.told(me, what, at);
        Ok(())
    }

    /// 宣布和 `to` 毁约：过 `NOTICE_HOURS` 小时才能打，当场掉信用。
    pub fn denounce(&mut self, me: u16, to: u16) -> Result<(), String> {
        let end = self.world.tick + NOTICE_HOURS * 3600 / SECONDS_PER_TICK;
        let p = self.pacts.iter_mut().find(|p| p.other(me) == Some(to)).ok_or("和他没有约")?;
        if p.broken.is_some() {
            return Err("已经宣布过毁约了".into());
        }
        (p.until, p.broken) = (p.until.min(end), Some(me));
        let ally = p.ally;
        let l = &mut self.lords[me as usize];
        l.trust = (l.trust - BREAK_TRUST).max(0.0);
        let at = self.sites[self.lords[me as usize].home].at;
        let what = format!("撕毁和{}的{}，{NOTICE_HOURS} 小时后开战", self.lords[to as usize].name, if ally { "盟约" } else { "停战" });
        self.told(me, what, at);
        Ok(())
    }

    /// 每回合：到期的约散掉，没人理的提议作废。
    pub(crate) fn tidy_pacts(&mut self) {
        let tick = self.world.tick;
        if !self.bids.is_empty() {
            let chief = |g: &Grand, k: u16| !g.lords[k as usize].out && g.lords[k as usize].up.is_none();
            let late: Vec<Bid> = self.bids.iter().filter(|b| tick - b.at > OFFER_DAYS * DAY as i32).cloned().collect();
            for b in late {
                let _ = self.treat(b.to, b.from, false, "没有答复");
            }
            let mut bids = std::mem::take(&mut self.bids);
            bids.retain(|b| chief(self, b.from) && chief(self, b.to));
            self.bids = bids;
        }
        if tick % DAY as i32 == 0 {
            self.colds.retain(|_, t| *t > tick);
        }
        if self.pacts.iter().any(|p| p.until <= tick || self.void(p)) {
            self.drop_pacts(|p| p.until <= tick);
        }
    }

    /// 有一方下野或者归顺了别人。
    fn void(&self, p: &Pact) -> bool {
        [p.a, p.b].iter().any(|&k| self.lords[k as usize].out || self.lords[k as usize].up.is_some())
    }

    /// 去掉作废的约和 `gone` 挑出来的约；散了伙还挤在一格的分开。
    pub(crate) fn drop_pacts(&mut self, gone: impl Fn(&Pact) -> bool) {
        let all = std::mem::take(&mut self.pacts);
        let (out, keep): (Vec<Pact>, Vec<Pact>) = all.into_iter().partition(|p| gone(p) || self.void(p));
        self.pacts = keep;
        self.tie_up();
        if out.iter().any(|p| p.ally) {
            self.untangle();
        }
    }

    /// 把名单交给引擎。
    pub(crate) fn tie_up(&mut self) {
        self.world.occ.set_ties(self.pacts.iter().map(|p| (Faction(p.a), Faction(p.b), p.ally)));
        self.stirred += 1;
    }

    /// 挤在一格、又不再是一伙的：保安团和县主的兵留下，别人退到最近的空格。
    pub(crate) fn untangle(&mut self) {
        let mut on: HashMap<Axial, Vec<Faction>> = HashMap::new();
        let units = &self.world.units;
        let mut order: Vec<usize> = (0..units.len()).filter(|&x| units[x].strength > 0.0).collect();
        order.sort_by_key(|&x| (!is_militia(&units[x]), self.zones.get(&units[x].pos).is_none_or(|&i| self.sites[i].owner != units[x].faction), x));
        let mut moved = Vec::new();
        for x in order {
            let (at, f) = (self.world.units[x].pos, self.world.units[x].faction);
            let here = on.entry(at).or_default();
            if here.iter().any(|&o| self.world.occ.bars(f, o)) {
                moved.push(x);
            } else if !here.contains(&f) {
                here.push(f);
            }
        }
        for x in moved {
            let (at, f) = (self.world.units[x].pos, self.world.units[x].faction);
            let t = &self.world.terrain;
            let wet = t.ground(at) == crate::campaign::WATER;
            let spot = nearest_free(at, |p| t.cell(p).is_some() && t.ground(p) != crate::campaign::OUTSIDE && (t.ground(p) == crate::campaign::WATER) == wet && on.get(&p).is_none_or(|v| v.iter().all(|&o| !self.world.occ.bars(f, o))));
            on.entry(spot).or_default().push(f);
            let u = &mut self.world.units[x];
            (u.pos, u.bombard_target, u.move_progress) = (spot, None, 0);
            u.path.clear();
        }
        self.world.occ.calm(false);
        self.world.rebuild_occupancy();
    }
}
