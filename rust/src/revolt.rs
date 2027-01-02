//! 下属军阀会不会反：怨气怎么记、独立、倒戈、几个人抱团叛乱，以及反了以后县和兵怎么分。
//! 这里只管记账和结算；反不反由军阀自己定（玩家，或 `brains::revolt`）。
use crate::court::*;
use crate::engine::*;
use crate::grand::*;
use std::collections::{BTreeMap, HashSet};

/// 换过旗以后，多少天内不能再换。
pub const LOYAL_DAYS: i32 = 10;
/// 税率每 `LAW_DAYS` 天最多加几个点；减税不限，也不用等。
pub const LAW_STEP: u8 = 2;
/// 请求减税，几天没有回音就算被拒。
pub const PLEA_DAYS: i32 = 3;
/// 立誓以后几天没等到同伙就作罢。
pub const OATH_DAYS: i32 = 2;
/// 首领或上级走了，怨气到这个数的下属不跟他走。
pub const STAY: f64 = 50.0;
/// 兵强马壮就不服管：手下（连同他的手下）的兵和上级一样多，每天添这么多怨气，按比例，最多也就这么多。
pub const PRIDE: f64 = 2.0;
/// 一个营一天大约要花多少工业的补给；零点结税后金库不够这个数就是欠饷，每天添这么多怨气。
pub const UPKEEP: f64 = 100.0;
pub const UNPAID: f64 = 4.0;
/// 谈成归顺时的怨气。
pub const JOIN_GRUDGE: f64 = 10.0;
/// 拨一个营的工业消多少怨气，一天最多消多少。
const GIFT: f64 = 5.0;
const GIFT_MAX: f64 = 10.0;

/// 一次换旗是怎么来的。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum How {
    /// 独立军阀归顺。
    Join,
    /// 下属换了首领。
    Turn,
    /// 下属自立门户。
    Secede,
    /// 几个下属一起反。
    Revolt,
}

impl How {
    pub fn title(self) -> &'static str {
        match self {
            How::Join => "收编",
            How::Turn => "倒戈",
            How::Secede => "独立",
            How::Revolt => "叛乱",
        }
    }
}

/// 名下各县平均税率 `rate`（百分之几）每天添多少怨气：10% 以下不添，30% +1，50% +4，100% +8，中间按比例。
pub fn tax_grudge(rate: f64) -> f64 {
    const AT: [(f64, f64); 4] = [(10.0, 0.0), (30.0, 1.0), (50.0, 4.0), (100.0, 8.0)];
    if rate <= AT[0].0 {
        return AT[0].1;
    }
    let n = AT.iter().position(|p| rate <= p.0).unwrap_or(3);
    let (a, b) = (AT[n - 1], AT[n]);
    a.1 + (b.1 - a.1) * ((rate - a.0) / (b.0 - a.0)).min(1.0)
}

impl Grand {
    /// 下属 `k` 对直属上级的怨气加 `x`（负数 = 消气）。首领没有上级，不记。
    pub(crate) fn sour(&mut self, k: u16, x: f64, why: &'static str) {
        let l = &mut self.lords[k as usize];
        if l.up.is_none() || l.out || x == 0.0 {
            return;
        }
        l.grudge = (l.grudge + x).clamp(0.0, 100.0);
        *l.why.entry(why).or_default() += x;
    }

    /// 改了税率以后记账：按这个县占他名下几分之一算。
    pub(crate) fn taxed_more(&mut self, k: u16, points: f64) {
        let part = 1.0 / self.holds(k).max(1) as f64;
        self.sour(k, points * 0.7 * part, if points > 0.0 { "加税" } else { "减税" });
        if points < 0.0 {
            self.lords[k as usize].plea = None;
        }
    }

    /// 上级拨来 `ind` 工业：消气，一天有上限。
    pub(crate) fn soothed(&mut self, k: u16, ind: f64) {
        let x = (GIFT * ind / COST_IND).min(GIFT_MAX - self.lords[k as usize].eased).max(0.0);
        self.lords[k as usize].eased += x;
        self.sour(k, -x, "拨款");
    }

    /// 零点结税以后：记各家的家底，更新所有人的怨气和信用，立了誓的一起反。
    pub(crate) fn mood(&mut self) {
        let mut now: Vec<(usize, usize, f64)> = self.shares().into_iter().map(|s| (0, 0, s)).collect();
        for s in &self.sites {
            now[s.owner.0 as usize].0 += 1;
        }
        // 嫡系都在哪：哪个军阀、哪一格
        let troops: Vec<(u16, Axial)> = self.world.units.iter().filter(|u| u.strength > 0.0 && !is_militia(u)).filter_map(|u| Some((self.bats.get(&unit_battalion(&u.id))?.lord, u.pos))).collect();
        for t in &troops {
            now[self.head(t.0).0 as usize].1 += 1;
        }
        self.past.push_back(now);
        if self.past.len() > 11 {
            self.past.pop_front();
        }
        // 各军阀收税的县、自己的嫡系连在哪、连同手下一共几个连
        let n = self.lords.len();
        let (mut seats, mut camps, mut might) = (vec![Vec::new(); n], vec![Vec::new(); n], vec![0usize; n]);
        (0..self.sites.len()).filter_map(|i| Some((self.taxed(i)?, i))).for_each(|(k, i)| seats[k as usize].push(i));
        troops.iter().for_each(|t| camps[t.0 as usize].push(t.1));
        for (x, c) in camps.iter().enumerate().filter(|x| !x.1.is_empty()) {
            let mut at = Some(x as u16);
            while let Some(y) = at {
                might[y as usize] += c.len();
                at = self.lords[y as usize].up;
            }
        }
        for k in 0..self.lords.len() as u16 {
            let l = &mut self.lords[k as usize];
            (l.eased, l.trust) = (0.0, (l.trust + 1.0).min(100.0));
            let Some(up) = l.up else { continue };
            let plea = l.plea;
            let (own, camp) = (&seats[k as usize], &camps[up as usize]);
            if !own.is_empty() {
                // 派他来时就讲好的税率不算重
                let x = own.iter().map(|&i| (tax_grudge(self.sites[i].law as f64) - tax_grudge(self.sites[i].deal as f64)).max(0.0)).sum::<f64>() / own.len() as f64;
                self.sour(k, x, "税重");
            }
            // 结完税金库里还不够养一天兵
            if self.lords[k as usize].industry < UPKEEP * self.battalions(k) as f64 {
                self.sour(k, UNPAID, "欠饷");
            }
            let pride = PRIDE * (might[k as usize] as f64 / (camp.len() as f64).max(1.0)).min(1.0);
            self.sour(k, pride, "兵强马壮");
            let near = |i: usize, d: i32| camp.iter().any(|&p| hex_distance(p, self.sites[i].at) <= d);
            // 仗打到家门口，上级来救是恩；平时驻着他的兵是怨
            let saved = own.iter().any(|&i| self.sites[i].invaded && near(i, 16));
            let watched = own.iter().filter(|&&i| !self.sites[i].invaded && near(i, CENTER)).count();
            self.sour(k, watched as f64 * 2.0, "上级驻军");
            if saved {
                self.sour(k, -10.0, "上级来救");
            }
            if plea.is_some_and(|t| self.world.tick - t >= PLEA_DAYS * DAY as i32) {
                self.lords[k as usize].plea = None;
                self.sour(k, 10.0, "减税被拒");
            }
        }
        self.rise();
    }

    /// 势力 `f` 正在走下坡：3 天里丢了县，或者少了两成以上的连。
    pub fn shaken(&self, f: u16) -> bool {
        let n = self.past.len();
        let (Some(a), Some(b)) = (n.checked_sub(4).and_then(|i| self.past[i].get(f as usize)), self.past.back().and_then(|p| p.get(f as usize))) else { return false };
        b.0 < a.0 || (b.1 as f64) < a.1 as f64 * 0.8
    }

    /// 势力 `f` 快完了：10 天里资源少了一半。
    pub fn falling(&self, f: u16) -> bool {
        if self.past.len() < 11 {
            return false;
        }
        let (Some(a), Some(b)) = (self.past[0].get(f as usize), self.past[10].get(f as usize)) else { return false };
        b.2 < a.2 * 0.5
    }

    /// 势力 `f` 里 1～3 天前有人反了。当天还没传开。
    pub fn uprising(&self, f: u16) -> bool {
        let day = DAY as i32;
        self.joined.iter().rev().any(|j| j.old == f && j.how != How::Join && (day..=3 * day).contains(&(self.world.tick - j.at)))
    }

    /// 还要几天才能再换旗。
    pub fn loyal(&self, k: u16) -> i32 {
        let left = self.lords[k as usize].moved.map_or(0, |t| LOYAL_DAYS * DAY as i32 - (self.world.tick - t)).max(0);
        (left as f64 / DAY).ceil() as i32
    }

    /// `k` 现在能不能反。
    pub fn may_leave(&self, k: u16) -> Result<(), String> {
        let l = &self.lords[k as usize];
        if l.up.is_none() || l.out {
            return Err("你没有上级".into());
        }
        let wait = self.loyal(k);
        if wait > 0 {
            return Err(format!("刚换过旗，还要等 {wait} 天"));
        }
        if self.battalions(k) == 0 {
            return Err("手上没有嫡系，反不了".into());
        }
        Ok(())
    }

    /// 下属 `k` 脱离上级，自己当首领。
    pub fn secede(&mut self, k: u16) -> Result<(), String> {
        self.may_leave(k)?;
        self.depart(&[k], None, How::Secede);
        Ok(())
    }

    /// 立誓（或反悔）：下一个零点，同一个上级手下立了誓的人一起反。
    pub fn swear(&mut self, k: u16, yes: bool) -> Result<(), String> {
        if yes {
            self.may_leave(k)?;
        }
        let l = &mut self.lords[k as usize];
        l.oath = yes.then(|| l.oath.unwrap_or(self.world.tick));
        Ok(())
    }

    /// 请直属上级减税。
    pub fn plead(&mut self, k: u16) -> Result<(), String> {
        let l = &self.lords[k as usize];
        let Some(up) = l.up else { return Err("你没有上级".into()) };
        if l.plea.is_some() {
            return Err("已经请求过了，等他回音".into());
        }
        if l.pleaded.is_some_and(|t| self.world.tick - t < LAW_DAYS * DAY as i32) {
            return Err(format!("{LAW_DAYS} 天里只能请求一次"));
        }
        let (what, at) = (format!("请{}减税", self.lords[up as usize].name), self.sites[l.home].at);
        (self.lords[k as usize].plea, self.lords[k as usize].pleaded) = (Some(self.world.tick), Some(self.world.tick));
        self.told(k, what, at);
        Ok(())
    }

    /// 零点：同一个上级手下至少两个人立了誓，就一起反；等不到同伙的作罢。
    fn rise(&mut self) {
        let mut pacts: BTreeMap<u16, Vec<u16>> = BTreeMap::new();
        for k in 0..self.lords.len() as u16 {
            let Some(at) = self.lords[k as usize].oath else { continue };
            if self.may_leave(k).is_err() || self.world.tick - at > OATH_DAYS * DAY as i32 {
                self.lords[k as usize].oath = None;
                continue;
            }
            pacts.entry(self.lords[k as usize].up.unwrap()).or_default().push(k);
        }
        for team in pacts.into_values().filter(|t| t.len() > 1) {
            self.depart(&team, None, How::Revolt);
        }
    }

    /// `team`（同一个上级的下属）离开原势力。`to` = 新上级；None = 自立，人多就推营最多的当首领。
    /// 结算顺序：换上级 → 手下表态 → 交接县 → 部队改旗、分开。
    pub(crate) fn depart(&mut self, team: &[u16], to: Option<u16>, how: How) {
        let (old, tick) = (self.head(team[0]), self.world.tick);
        let chief = *team.iter().max_by_key(|&&k| (self.battalions(k), std::cmp::Reverse(k))).unwrap();
        for &k in team {
            self.lords[k as usize].up = to;
        }
        if to.is_none() {
            for &k in team.iter().filter(|&&k| k != chief) {
                if self.subs(chief) < self.sub_cap(chief) {
                    self.lords[k as usize].up = Some(chief);
                }
            }
        }
        // 手下表态：恨他的留在原势力，别的跟着走，再问跟着走的人的手下
        let mut ask: Vec<(u16, u16)> = team.iter().map(|&k| (k, k)).collect();
        // 走的人 → 是谁带走的
        let mut gone: BTreeMap<u16, u16> = ask.iter().copied().collect();
        while let Some((k, root)) = ask.pop() {
            let under: Vec<u16> = (0..self.lords.len() as u16).filter(|&x| self.lords[x as usize].up == Some(k) && !team.contains(&x)).collect();
            for x in under {
                if self.lords[x as usize].grudge >= STAY {
                    self.lords[x as usize].up = None;
                    if let Some(u) = self.host(old.0, x) {
                        let l = &mut self.lords[x as usize];
                        (l.up, l.grudge, l.task) = (Some(u), JOIN_GRUDGE, None);
                        l.why.clear();
                        let (what, at) = (format!("没有跟{}走，改归{}", self.lords[k as usize].name, self.lords[u as usize].name), self.sites[self.lords[x as usize].home].at);
                        self.told(x, what, at);
                        continue;
                    }
                    self.lords[x as usize].up = Some(k);
                }
                gone.insert(x, root);
                ask.push((x, root));
            }
        }
        // 交接县：控制区里只有走的人的嫡系，没有原势力别人的，就跟着换旗
        let mut inside: BTreeMap<usize, HashSet<Faction>> = BTreeMap::new();
        for u in self.world.units.iter().filter(|u| u.strength > 0.0 && u.faction == old && !is_militia(u) && !self.world.is_routing(&u.id)) {
            if let (Some(&i), Some(b)) = (self.zones.get(&u.pos), self.bats.get(&unit_battalion(&u.id))) {
                inside.entry(i).or_default().insert(self.head(b.lord));
            }
        }
        let mut towns: BTreeMap<u16, usize> = BTreeMap::new();
        for (i, who) in inside {
            if self.sites[i].owner != old || who.len() != 1 || who.contains(&old) {
                continue;
            }
            let new = *who.iter().next().unwrap();
            let s = &mut self.sites[i];
            s.owner = new;
            s.flag = s.flag.filter(|f| f.0 != new);
            *towns.entry(gone.get(&s.lord).copied().unwrap_or(chief)).or_default() += 1;
        }
        let mut seen = HashSet::new();
        for &k in team {
            // 换了上级的，税率从头谈起
            if self.lords[k as usize].up.is_some() {
                for i in (0..self.sites.len()).filter(|&i| self.taxed(i) == Some(k)).collect::<Vec<_>>() {
                    (self.sites[i].law, self.sites[i].deal, self.sites[i].law_at) = (TOKEN, TOKEN, Some(tick));
                }
            }
            let up = self.lords[k as usize].up;
            let l = &mut self.lords[k as usize];
            (l.grudge, l.task, l.plea, l.oath, l.moved) = (if up.is_some() { JOIN_GRUDGE } else { 0.0 }, None, None, None, Some(tick));
            l.trust = (l.trust - 20.0).max(0.0);
            l.why.clear();
            seen.insert(self.head(k));
        }
        for &k in gone.keys() {
            (self.lords[k as usize].moved, self.lords[k as usize].task) = (Some(tick), None);
        }
        self.offers.retain(|o| !team.contains(&o.to) && !team.contains(&o.from));
        self.regroup();
        if self.allies(old.0) > 0 {
            self.untangle();
        }
        for u in self.world.units.iter_mut().filter(|u| seen.contains(&u.faction)) {
            u.bombard_target = None;
        }
        let boss = self.lords[old.0 as usize].name.clone();
        for &k in team {
            let (head, up) = (self.head(k), self.lords[k as usize].up);
            let n = towns.get(&k).copied().unwrap_or(0);
            self.joined.push(Joined { at: tick, who: k, head: head.0, up: up.unwrap_or(k), towns: n, gift: 0.0, how, old: old.0 });
            let with = format!("{n} 个县跟着改旗");
            let what = match how {
                How::Turn | How::Join => format!("倒戈，离开{boss}投了{}，{with}", self.lords[head.0 as usize].name),
                How::Secede => format!("独立，不再听{boss}的，{with}"),
                How::Revolt if up.is_none() => format!("起兵反{boss}，{} 人一起，{with}", team.len()),
                How::Revolt => format!("起兵反{boss}，推{}当首领，{with}", self.lords[head.0 as usize].name),
            };
            let at = self.sites[self.lords[k as usize].home].at;
            self.told(k, what, at);
        }
        self.titles();
    }
}
