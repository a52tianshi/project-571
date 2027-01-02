//! 军阀之间的规矩：收编（开价、答复、改旗）和对直属下属下指令。
//! 这里只管办不办得成；答不答应、听不听令由军阀自己定（玩家，或 `brains::court`）。
use crate::engine::*;
use crate::grand::*;
use crate::revolt::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 开价以后多少天没答复就作废；被回绝以后多少天内不能再开口。
pub const OFFER_DAYS: i32 = 2;
pub const SNUB_DAYS: i32 = 5;

/// 改隶：丢了人的原上级记多少怨气；被调的人升到首领直属消多少、调给别人记多少。
const ROBBED: f64 = 15.0;
const RAISED: f64 = -10.0;
const PASSED: f64 = 10.0;

/// `from` 劝独立军阀 `to` 归顺，答应就送 `gift` 工业；`under` = 来了挂在谁名下。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub from: u16,
    pub to: u16,
    pub gift: f64,
    pub at: i32,
    #[serde(default)]
    pub under: Option<u16>,
}

/// 上级交代的差事：进攻某县、防守某县、增援某人。没有差事就是自便。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Job {
    Take(usize),
    Hold(usize),
    Help(u16),
}

/// 下属的答复。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Wait,
    Yes,
    /// 讲条件。
    But,
    No,
}

impl Reply {
    pub fn title(self) -> &'static str {
        match self {
            Reply::Wait => "还没答复",
            Reply::Yes => "照办",
            Reply::But => "讲条件",
            Reply::No => "推脱",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub job: Job,
    pub at: i32,
    pub reply: Reply,
    pub why: String,
}

/// 一次换旗：哪一回合、谁、归了哪个首领、挂在谁名下、带去几个县；怎么来的，原来的首领是谁（归顺的是他自己）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Joined {
    pub at: i32,
    pub who: u16,
    pub head: u16,
    pub up: u16,
    pub towns: usize,
    pub gift: f64,
    pub how: How,
    pub old: u16,
}

impl Grand {
    /// 各军阀这一支（自己和手下）收税的县数。
    pub fn clans(&self) -> Vec<usize> {
        let mut n = vec![0; self.lords.len()];
        for k in (0..self.sites.len()).filter_map(|i| self.taxed(i)) {
            std::iter::successors(Some(k), |&x| self.lords[x as usize].up).take(MAX_LORDS).for_each(|x| n[x as usize] += 1);
        }
        n
    }

    /// `k` 能带几个直属下属。
    pub fn sub_cap(&self, k: u16) -> usize {
        most_subs(self.clans()[k as usize])
    }

    /// `x` 在 `k` 手下第几层；0 = 本人，None = 不是他手下的。
    fn layer(&self, x: u16, k: u16) -> Option<usize> {
        std::iter::successors(Some(x), |&y| self.lords[y as usize].up).take(MAX_LORDS).position(|y| y == k)
    }

    /// `from` 收编来的 `to` 挂在谁名下：指定了谁、他又有空位就归他；没指定就归自己；满了就在手下里挑一个离得近、层数少的。
    fn place(&self, from: u16, to: u16, under: Option<u16>) -> Option<u16> {
        let clans = self.clans();
        let room = |k: u16| !self.lords[k as usize].out && self.subs(k) < most_subs(clans[k as usize]);
        if let Some(u) = under.or(Some(from)).filter(|&u| (u as usize) < self.lords.len() && self.layer(u, from).is_some() && room(u)) {
            return Some(u);
        }
        let home = self.sites[self.lords[to as usize].home].at;
        let mut near: BTreeMap<u16, i32> = BTreeMap::new();
        for i in 0..self.sites.len() {
            if let Some(k) = self.taxed(i) {
                let d = hex_distance(self.sites[i].at, home);
                near.entry(k).and_modify(|x| *x = d.min(*x)).or_insert(d);
            }
        }
        (0..self.lords.len() as u16).filter(|&k| room(k)).filter_map(|k| Some((near.get(&k).copied().unwrap_or(9999) + 40 * self.layer(k, from)? as i32, k))).min().map(|x| x.1)
    }

    /// 首领改隶：把手下隔了层的 `k`（连同他的手下）调到自己直属，或者调给自己这边的 `to`。
    pub fn shift(&mut self, me: u16, k: u16, to: u16) -> Result<(), String> {
        let n = self.lords.len();
        if self.lords[me as usize].up.is_some() {
            return Err("只有首领能改隶".into());
        }
        if k as usize >= n || to as usize >= n || k == me || self.lords[k as usize].out || self.lords[to as usize].out || self.layer(k, me).is_none() || self.layer(to, me).is_none() {
            return Err("只能在自己这边的人里调".into());
        }
        if self.layer(to, k).is_some() {
            return Err("不能调给他自己的手下".into());
        }
        let old = self.lords[k as usize].up.unwrap();
        if old == to {
            return Err("他本来就归这个人".into());
        }
        let wait = self.fixed(k);
        if wait > 0 {
            return Err(format!("刚调过，{wait} 天后才能再调"));
        }
        if self.subs(to) >= self.sub_cap(to) {
            return Err(format!("{}带满下属了", self.lords[to as usize].name));
        }
        let tick = self.world.tick;
        let l = &mut self.lords[k as usize];
        (l.up, l.shifted, l.task, l.plea, l.oath) = (Some(to), Some(tick), None, None, None);
        self.stirred += 1;
        self.sour(k, if to == me { RAISED } else { PASSED }, "改隶");
        self.sour(old, ROBBED, "部下被调走");
        let at = self.sites[self.lords[k as usize].home].at;
        let what = format!("把{}从{}手下调归{}", self.lords[k as usize].name, self.lords[old as usize].name, if to == me { "自己直属" } else { &self.lords[to as usize].name });
        self.told(me, what, at);
        self.titles();
        Ok(())
    }

    /// 还要几天才能再给 `k` 改隶。
    pub fn fixed(&self, k: u16) -> i32 {
        let left = self.lords[k as usize].shifted.map_or(0, |t| SHIFT_DAYS * DAY as i32 - (self.world.tick - t)).max(0);
        (left as f64 / DAY).ceil() as i32
    }

    /// 首领 `head` 这边，新来的 `to` 挂在谁名下。
    pub fn host(&self, head: u16, to: u16) -> Option<u16> {
        self.place(head, to, None)
    }

    /// `to` 回绝过 `me` 这一家，还要几天才能再开口。
    pub fn snubbed(&self, me: u16, to: u16) -> i32 {
        let left = self.snubs.get(&(self.head(me).0, to)).map_or(0, |t| t - self.world.tick).max(0);
        (left as f64 / DAY).ceil() as i32
    }

    /// `me` 开价收编 `to`，来了挂在谁名下由规矩定，见 `woo_for`。
    pub fn woo(&mut self, me: u16, to: u16, gift: f64) -> Result<(), String> {
        self.woo_for(me, to, gift, None)
    }

    /// `me` 开价收编独立军阀 `to`，来了挂在自己或者手下 `under` 名下；首领还能策反别家的下属。工业等他答应了才付。
    pub fn woo_for(&mut self, me: u16, to: u16, gift: f64, under: Option<u16>) -> Result<(), String> {
        let l = self.lords.get(to as usize).ok_or("没有这个军阀")?;
        let head = self.head(me);
        if self.lords[me as usize].out || self.lords[me as usize].up.is_some() && l.up.is_some() {
            return Err("只有首领能出面策反别家的下属".into());
        }
        if l.out {
            return Err(format!("{}在野，可以起用他", l.name));
        }
        if self.head(to) == head {
            return Err(format!("{}本来就是你这边的", l.name));
        }
        if l.up.is_some() && self.loyal(to) > 0 {
            return Err(format!("{}刚换过旗，{} 天后再谈", l.name, self.loyal(to)));
        }
        if self.offers.iter().any(|o| self.head(o.from) == head && o.to == to) {
            return Err("已经开过价了，等他答复".into());
        }
        let wait = self.snubbed(me, to);
        if wait > 0 {
            return Err(format!("{}刚回绝过，{wait} 天后再谈", l.name));
        }
        if !gift.is_finite() || gift < 0.0 || gift > self.lords[me as usize].industry {
            return Err("金库里没有这么多工业".into());
        }
        if under.is_some_and(|u| u as usize >= self.lords.len() || self.layer(u, me).is_none() || self.subs(u) >= self.sub_cap(u)) {
            return Err("只能挂在自己或者手下名下，他还得有空位".into());
        }
        if self.place(me, to, under).is_none() {
            return Err("你这边每个人都带满下属了，没有空位".into());
        }
        let (what, at) = (format!("{}{}", if l.up.is_some() { format!("派人策反{}", l.name) } else { format!("劝{}归顺", l.name) }, if gift > 0.0 { format!("，答应送 {gift:.0} 工业") } else { String::new() }), self.sites[l.home].at);
        self.offers.push(Offer { from: me, to, gift, at: self.world.tick, under });
        self.told(me, what, at);
        Ok(())
    }

    /// `me` 答复首领 `from` 的价码。`why` 是回绝的理由。
    pub fn answer(&mut self, me: u16, from: u16, yes: bool, why: &str) -> Result<(), String> {
        let n = self.offers.iter().position(|o| o.from == from && o.to == me).ok_or("他没有开过价，或者已经作废了")?;
        let o = self.offers.remove(n);
        let at = self.sites[self.lords[me as usize].home].at;
        if !yes {
            self.snubs.insert((self.head(from).0, me), self.world.tick + SNUB_DAYS * DAY as i32);
            let what = format!("派人去劝{}，被回绝了{}{why}", self.lords[me as usize].name, if why.is_empty() { "" } else { "：" });
            self.told(from, what, at);
            return Ok(());
        }
        // 开价以后情况可能变了
        let turn = self.lords[me as usize].up.is_some();
        if self.lords[from as usize].out || self.head(me) == self.head(from) || turn && self.lords[from as usize].up.is_some() {
            return Err("他现在已经做不了主了".into());
        }
        if self.lords[from as usize].industry < o.gift {
            return Err("他拿不出答应的工业了".into());
        }
        if turn {
            self.may_leave(me)?;
        }
        let up = self.place(from, me, o.under).ok_or("他那边没有空位了")?;
        self.lords[from as usize].industry -= o.gift;
        self.lords[me as usize].industry += o.gift;
        if turn {
            self.depart(&[me], Some(up), How::Turn);
            self.joined.last_mut().unwrap().gift = o.gift;
        } else {
            // 不想跟着走的手下先自立门户
            for x in 0..self.lords.len() as u16 {
                if self.lords[x as usize].up == Some(me) && self.lords[x as usize].grudge >= STAY && self.battalions(x) > 0 {
                    self.depart(&[x], None, How::Secede);
                }
            }
            self.join(me, up, o.gift);
        }
        Ok(())
    }

    /// 独立军阀 `k` 带着全家归到 `up` 名下：县和兵一起改旗，各县改成象征性上缴，`LAW_DAYS` 天内不能再改。
    fn join(&mut self, k: u16, up: u16, gift: f64) {
        let (old, new, tick) = (Faction(k), self.head(up), self.world.tick);
        let at = self.sites[self.lords[k as usize].home].at;
        let mut towns = 0;
        for i in 0..self.sites.len() {
            if self.taxed(i).is_some() && self.sites[i].owner == old {
                (self.sites[i].law, self.sites[i].deal, self.sites[i].law_at) = (TOKEN, TOKEN, Some(tick));
            }
            let s = &mut self.sites[i];
            if s.owner == old {
                s.owner = new;
                towns += 1;
                // 新老两家插的旗都不算了
                s.flag = s.flag.filter(|f| f.0 != new);
            } else if s.owner == new {
                s.flag = s.flag.filter(|f| f.0 != old);
            }
        }
        let l = &mut self.lords[k as usize];
        (l.up, l.grudge, l.moved) = (Some(up), JOIN_GRUDGE, Some(tick));
        l.why.clear();
        self.offers.retain(|o| o.from != k && o.to != k);
        self.regroup();
        // 他原来谈的停战、结盟都不算了
        if !self.pacts.is_empty() {
            self.drop_pacts(|_| false);
        }
        // 正在互相开炮的，停火
        for u in self.world.units.iter_mut().filter(|u| u.faction == new) {
            u.bombard_target = None;
        }
        self.joined.push(Joined { at: tick, who: k, head: new.0, up, towns, gift, how: How::Join, old: k });
        let under = if up == new.0 { String::new() } else { format!("，挂在{}名下", self.lords[up as usize].name) };
        self.told(k, format!("归顺{}，{towns} 个县改旗{under}，上缴 {TOKEN}%", self.lords[new.0 as usize].name), at);
        self.titles();
    }

    /// 每回合：没人理的价码作废，过期的差事收掉。
    pub(crate) fn tidy(&mut self) {
        let tick = self.world.tick;
        let late: Vec<Offer> = self.offers.iter().filter(|o| tick - o.at > OFFER_DAYS * DAY as i32 || self.lords[o.to as usize].out || self.head(o.to) == self.head(o.from) || self.lords[o.from as usize].out).cloned().collect();
        for o in late {
            let _ = self.answer(o.to, o.from, false, "没有答复");
        }
        for k in 0..self.lords.len() {
            let Some(t) = &self.lords[k].task else { continue };
            let head = self.head(k as u16);
            let over = self.lords[k].out || self.lords[k].up.is_none() || match t.job {
                Job::Take(i) => self.sites[i].owner == head,
                Job::Hold(i) => self.sites[i].owner != head,
                Job::Help(x) => self.lords[x as usize].out || self.head(x) != head,
            };
            if over {
                self.lords[k].task = None;
            }
        }
    }

    fn mine(&self, me: u16, k: u16) -> Result<(), String> {
        let l = self.lords.get(k as usize).ok_or("没有这个军阀")?;
        if l.up != Some(me) || l.out { Err(format!("{}不是你的直属下属", l.name)) } else { Ok(()) }
    }

    /// `me` 给直属下属 `k` 派差事；None = 自便。
    pub fn order(&mut self, me: u16, k: u16, job: Option<Job>) -> Result<(), String> {
        self.mine(me, k)?;
        let head = self.head(me);
        match job {
            Some(Job::Take(i) | Job::Hold(i)) if i >= self.sites.len() => return Err("没有这个地方".into()),
            Some(Job::Take(i)) if self.sites[i].owner == head => return Err("这个县已经是自己的了".into()),
            Some(Job::Hold(i)) if self.sites[i].owner != head => return Err("这个县不是自己的，守不了".into()),
            Some(Job::Help(x)) if x == k || x as usize >= self.lords.len() || self.lords[x as usize].out || self.head(x) != head => return Err("只能增援自己这边的别人".into()),
            _ => {}
        }
        let at = self.sites[self.lords[k as usize].home].at;
        let what = format!("命{}{}", self.lords[k as usize].name, job.map_or("自便".into(), |j| self.says(j)));
        self.lords[k as usize].task = job.map(|job| Task { job, at: self.world.tick, reply: Reply::Wait, why: String::new() });
        self.told(me, what, at);
        Ok(())
    }

    /// 差事说成话。
    pub fn says(&self, j: Job) -> String {
        match j {
            Job::Take(i) => format!("进攻{}", self.sites[i].name),
            Job::Hold(i) => format!("防守{}", self.sites[i].name),
            Job::Help(x) => format!("增援{}", self.lords[x as usize].name),
        }
    }

    /// 下属 `k` 答复手上的差事；和上次一样就不重复说。
    pub fn reply(&mut self, k: u16, r: Reply, why: &str) -> Result<(), String> {
        let l = &mut self.lords[k as usize];
        let t = l.task.as_mut().ok_or("上级没有派差事")?;
        if t.reply == r {
            return Ok(());
        }
        (t.reply, t.why) = (r, why.into());
        let (job, home) = (t.job, l.home);
        let what = format!("答复“{}”：{}{}{why}", self.says(job), r.title(), if why.is_empty() { "" } else { "，" });
        self.told(k, what, self.sites[home].at);
        Ok(())
    }

    /// `me` 从自己金库拨工业给直属下属。
    pub fn give(&mut self, me: u16, k: u16, ind: f64) -> Result<(), String> {
        self.mine(me, k)?;
        if !ind.is_finite() || ind <= 0.0 || ind > self.lords[me as usize].industry {
            return Err("金库里没有这么多工业".into());
        }
        self.lords[me as usize].industry -= ind;
        self.lords[k as usize].industry += ind;
        self.soothed(k, ind);
        let (what, at) = (format!("拨给{} {ind:.0} 工业", self.lords[k as usize].name), self.sites[self.lords[k as usize].home].at);
        self.told(me, what, at);
        Ok(())
    }

    /// `me` 把自己的一个营拨给直属下属。
    pub fn lend(&mut self, me: u16, k: u16, b: u16) -> Result<(), String> {
        self.mine(me, k)?;
        if self.bats.get(&b).is_none_or(|x| x.lord != me) {
            return Err("只能拨自己的营".into());
        }
        if self.at_quota(k) {
            return Err(format!("{}的营已经满了", self.lords[k as usize].name));
        }
        let room = (0..self.lords[k as usize].corps.len() as u16).find(|&c| self.corps_load(k, c) < CORPS_SIZE);
        let c = match room {
            Some(c) => c,
            None => self.new_corps(k)?,
        };
        let nth = self.numbered(k);
        let x = self.bats.get_mut(&b).unwrap();
        (x.lord, x.corps, x.nth) = (k, c, nth);
        self.stirred += 1;
        let (what, at) = (format!("把一个营拨给{}", self.lords[k as usize].name), self.sites[self.lords[k as usize].home].at);
        self.told(me, what, at);
        self.titles();
        Ok(())
    }
}
