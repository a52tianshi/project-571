//! 军阀之间的规矩：收编（开价、答复、改旗）和对直属下属下指令。
//! 这里只管办不办得成；答不答应、听不听令由军阀自己定（玩家，或 `brains::court`）。
use crate::engine::*;
use crate::grand::*;
use crate::revolt::*;
use serde::{Deserialize, Serialize};

/// 开价以后多少天没答复就作废；被回绝以后多少天内不能再开口。
pub const OFFER_DAYS: i32 = 2;
pub const SNUB_DAYS: i32 = 5;

/// 首领 `from` 劝独立军阀 `to` 归顺，答应就送 `gift` 工业。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub from: u16,
    pub to: u16,
    pub gift: f64,
    pub at: i32,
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
#[derive(Clone, Debug)]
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
    /// 新收编的 `to` 挂在谁名下：首领自己有空位就归首领，满了就挂到地盘离他最近的、有空位的下属名下。
    pub fn host(&self, head: u16, to: u16) -> Option<u16> {
        if self.subs(head) < MAX_SUBS {
            return Some(head);
        }
        let home = self.sites[self.lords[to as usize].home].at;
        let near = |k: u16| (0..self.sites.len()).filter(|&i| self.taxed(i) == Some(k)).map(|i| hex_distance(self.sites[i].at, home)).min().unwrap_or(9999);
        (0..self.lords.len() as u16).filter(|&k| !self.lords[k as usize].out && self.head(k).0 == head && self.subs(k) < MAX_SUBS).min_by_key(|&k| (near(k), k))
    }

    /// `to` 回绝过 `me`，还要几天才能再开口。
    pub fn snubbed(&self, me: u16, to: u16) -> i32 {
        let left = self.snubs.get(&(me, to)).map_or(0, |t| t - self.world.tick).max(0);
        (left as f64 / DAY).ceil() as i32
    }

    /// 首领 `me` 开价收编独立军阀 `to`。工业等他答应了才付。
    pub fn woo(&mut self, me: u16, to: u16, gift: f64) -> Result<(), String> {
        let l = self.lords.get(to as usize).ok_or("没有这个军阀")?;
        if self.lords[me as usize].up.is_some() {
            return Err("只有首领能出面收编".into());
        }
        if l.out {
            return Err(format!("{}在野，可以起用他", l.name));
        }
        if self.head(to).0 == me {
            return Err(format!("{}本来就是你这边的", l.name));
        }
        if l.up.is_some() && self.loyal(to) > 0 {
            return Err(format!("{}刚换过旗，{} 天后再谈", l.name, self.loyal(to)));
        }
        if self.offers.iter().any(|o| o.from == me && o.to == to) {
            return Err("已经开过价了，等他答复".into());
        }
        let wait = self.snubbed(me, to);
        if wait > 0 {
            return Err(format!("{}刚回绝过，{wait} 天后再谈", l.name));
        }
        if !gift.is_finite() || gift < 0.0 || gift > self.lords[me as usize].industry {
            return Err("金库里没有这么多工业".into());
        }
        if self.host(me, to).is_none() {
            return Err(format!("你这边每个人都带满 {MAX_SUBS} 个下属了，没有空位"));
        }
        let (what, at) = (format!("{}{}", if l.up.is_some() { format!("派人策反{}", l.name) } else { format!("劝{}归顺", l.name) }, if gift > 0.0 { format!("，答应送 {gift:.0} 工业") } else { String::new() }), self.sites[l.home].at);
        self.offers.push(Offer { from: me, to, gift, at: self.world.tick });
        self.told(me, what, at);
        Ok(())
    }

    /// `me` 答复首领 `from` 的价码。`why` 是回绝的理由。
    pub fn answer(&mut self, me: u16, from: u16, yes: bool, why: &str) -> Result<(), String> {
        let n = self.offers.iter().position(|o| o.from == from && o.to == me).ok_or("他没有开过价，或者已经作废了")?;
        let o = self.offers.remove(n);
        let at = self.sites[self.lords[me as usize].home].at;
        if !yes {
            self.snubs.insert((from, me), self.world.tick + SNUB_DAYS * DAY as i32);
            let what = format!("派人去劝{}，被回绝了{}{why}", self.lords[me as usize].name, if why.is_empty() { "" } else { "：" });
            self.told(from, what, at);
            return Ok(());
        }
        // 开价以后情况可能变了
        if self.lords[from as usize].up.is_some() || self.lords[from as usize].out || self.head(me).0 == from {
            return Err("他现在已经做不了主了".into());
        }
        if self.lords[from as usize].industry < o.gift {
            return Err("他拿不出答应的工业了".into());
        }
        let turn = self.lords[me as usize].up.is_some();
        if turn {
            self.may_leave(me)?;
        }
        let up = self.host(from, me).ok_or("他那边没有空位了")?;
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
        let late: Vec<Offer> = self.offers.iter().filter(|o| tick - o.at > OFFER_DAYS * DAY as i32 || self.lords[o.to as usize].out || self.head(o.to).0 == o.from || self.lords[o.from as usize].out || self.lords[o.from as usize].up.is_some()).cloned().collect();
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
        if self.battalions(k) >= MAX_CORPS * CORPS_SIZE {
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
