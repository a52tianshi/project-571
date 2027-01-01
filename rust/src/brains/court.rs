//! 各派共用的人情世故：劝谁归顺、答不答应、给下属派什么差事、上级的差事听不听。
//! 和打仗一样只看 [`View`]：公开的地盘、自己的兵、看得见的敌人。同样的局面，结果一样。
use super::*;
use crate::court::{Job, Reply};

/// 态度到这个分就答应归顺。
const AGREE: f64 = 45.0;
/// 被人打上门，多这么多分。
const PRESSED: f64 = 20.0;
/// 离得比这还远就不谈（格）：他护不住我，也吓不着我。
const REACH: i32 = 80;
/// 占到全图这么多，就自己当家，谁也不跟。
const PROUD: f64 = 0.08;
/// 首领开价时，至少比对方大这么多倍才开口。
const BIGGER: f64 = 2.5;
/// 手头至少给每个营留这么多工业当补给，多的才拿去送人。
pub(super) const LARDER: f64 = 600.0;

/// 一份礼顶几分：一个营的工业 5 分，最多 10 分。
pub(super) fn gift_worth(gift: f64) -> f64 {
    (5.0 * gift / COST_IND).min(10.0)
}

impl View<'_> {
    fn of(&self, head: u16) -> impl Iterator<Item = &Town> {
        self.seats.get(head as usize).into_iter().flatten().map(|&i| &self.towns[i])
    }

    /// 两家的地盘最近隔多少格。
    pub fn gap(&self, a: u16, b: u16) -> i32 {
        self.of(a).flat_map(|x| self.of(b).map(move |y| hex_distance(x.at, y.at))).min().unwrap_or(999)
    }

    /// 双方都知道的那部分账：他比我大多少、送多少礼。
    fn terms(&self, big: u16, small: u16, gift: f64) -> f64 {
        let (a, b) = (self.lords[big as usize].share, self.lords[small as usize].share.max(1e-4));
        10.0 * (a / b).log2().clamp(-2.0, 4.0) + gift_worth(gift) - 300.0 * b
    }

    /// 我（独立的）跟不跟 `from`：分数，和不跟的理由。
    pub fn weigh(&self, from: u16, gift: f64) -> Result<f64, &'static str> {
        if !self.is_head() {
            return self.turn(from, gift);
        }
        if self.lords[self.me as usize].share >= PROUD {
            return Err("自己也想当老大");
        }
        if self.gap(from, self.me) > REACH {
            return Err("离得太远，靠不住");
        }
        let men: f64 = self.bats.iter().map(|b| b.men).sum();
        let pressed = (0..self.towns.len()).any(|i| self.ours(i) && (self.towns[i].flag.is_some() || self.foes_near(self.towns[i].at, 16) > self.towns[i].guard * 0.5));
        let x = self.terms(from, self.me, gift) - (100.0 - self.lords[from as usize].trust) * 0.2 - men * 0.4 + if pressed { PRESSED } else { 0.0 };
        if x >= AGREE {
            Ok(x)
        } else if men * 0.4 > 8.0 && x + men * 0.4 >= AGREE {
            Err("手里有兵，不急着投靠")
        } else if x + 10.0 - gift_worth(gift) >= AGREE {
            Err("礼太轻")
        } else {
            Err("你还不够强")
        }
    }

    /// 首领每天看一遍：有没有值得劝、多半劝得动的邻居。多余的工业拿来送礼。
    pub fn court(&self) -> Vec<Cmd> {
        if !self.is_head() {
            return Vec::new();
        }
        let spare = ((self.industry - COST_IND - LARDER * self.bats.len() as f64) / COST_IND).floor().clamp(0.0, 2.0);
        let share = |k: u16| self.lords[k as usize].share;
        // 他的县有人插旗，或者我的兵正开过去
        let hurt = |k: u16| self.seats[k as usize].iter().any(|&i| (self.towns[i].flag.is_some() || !self.going(i).is_empty()));
        let best = (0..self.lords.len() as u16)
            .filter(|&k| {
                let l = &self.lords[k as usize];
                l.head == k && k != self.me && !l.out && share(k) > 0.0 && share(k) < PROUD && share(self.me) >= BIGGER * share(k) && !self.closed.contains(&k)
            })
            .filter_map(|k| {
                let gap = self.gap(self.me, k);
                if gap > REACH {
                    return None;
                }
                // 送得越少越好，猜他手里有一个营
                let gift = (0..=spare as i32).map(|n| n as f64 * COST_IND).find(|&g| self.terms(self.me, k, g) - 4.0 + if hurt(k) { PRESSED } else { 0.0 } >= AGREE)?;
                Some((share(k) / (gap as f64 + 40.0), k, gift))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        // 顺便看看别家有没有税重的下属可以挖
        let poach = (0..self.lords.len() as u16)
            .filter(|&k| {
                let l = &self.lords[k as usize];
                l.up.is_some() && l.head != self.me && !l.out && !l.settled && l.holds > 0 && !self.closed.contains(&k)
            })
            .filter_map(|k| {
                let gap = self.towns.iter().filter(|t| t.taxed && t.lord == k).flat_map(|t| self.of(self.me).map(move |x| hex_distance(x.at, t.at))).min()?;
                (gap <= REACH).then_some(((self.rate(k) + 20.0) / (gap as f64 + 40.0), k))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|(_, k)| Cmd::Woo(k, if spare >= 1.0 { COST_IND } else { 0.0 }));
        best.map(|(_, k, gift)| Cmd::Woo(k, gift)).into_iter().chain(poach).collect()
    }

    /// 第 `i` 个县告急：有人插旗，或者来的人压过守军。
    fn alarm(&self, i: usize) -> bool {
        self.towns[i].flag.is_some() || self.foes_near(self.towns[i].at, 16) > self.towns[i].guard.max(3.0)
    }

    /// 养兵：税收上来了，下属没钱补给，就从自己金库里拨。
    pub fn pay(&self) -> Vec<Cmd> {
        let mut left = self.industry - LARDER * self.bats.len() as f64;
        let mut out = Vec::new();
        for (k, l) in self.lords.iter().enumerate().filter(|(_, l)| l.up == Some(self.me) && !l.out) {
            // 他自己和他手下都要养，中间层再往下拨
            let n = self.allies.iter().filter(|a| self.under(a.lord, k as u16)).count() as f64;
            let need = n * LARDER - l.chest.unwrap_or(0.0);
            if n > 0.0 && need > 0.5 * n * LARDER && left >= need {
                left -= need;
                out.push(Cmd::Give(k as u16, need));
            } else if self.rate(k as u16) >= 50.0 && l.chest.unwrap_or(0.0) < COST_IND + n * LARDER && left >= 3.0 * COST_IND {
                // 税都交上来了，他要添兵也得中央出钱
                left -= COST_IND;
                out.push(Cmd::Give(k as u16, COST_IND));
            }
        }
        out
    }

    /// `x` 是不是 `k` 本人或他手下的。
    pub(super) fn under(&self, x: u16, k: u16) -> bool {
        let mut at = Some(x);
        for _ in 0..MAX_LORDS {
            match at {
                Some(y) if y == k => return true,
                Some(y) => at = self.lords[y as usize].up,
                None => return false,
            }
        }
        false
    }

    /// 给直属下属派差事：自家的县告急就叫近处的去守；自己正在打的县，叫近处的一起上；都没有就自便。
    pub fn instruct(&self) -> Vec<Cmd> {
        let mut out = Vec::new();
        let going: Vec<usize> = (0..self.towns.len()).filter(|&i| !self.ours(i) && !self.going(i).is_empty()).collect();
        let help: Vec<usize> = (0..self.towns.len()).filter(|&i| self.ours(i) && self.alarm(i)).collect();
        for k in 0..self.lords.len() as u16 {
            let l = &self.lords[k as usize];
            if l.up != Some(self.me) || l.out || l.bats.unwrap_or(0) == 0 {
                continue;
            }
            let far = |i: usize| self.allies.iter().filter(|a| a.lord == k).map(|a| hex_distance(a.at, self.towns[i].at)).min().unwrap_or(999);
            let near = |v: &[usize], d: i32| v.iter().copied().filter(|&i| far(i) <= d).min_by_key(|&i| (far(i), i));
            let job = near(&help, 70).map(Job::Hold).or_else(|| near(&going, 90).map(Job::Take));
            if job != l.job {
                out.push(Cmd::Task(k, job));
            }
        }
        out
    }

    /// 接到差事：答复、理由、派哪些营去哪个县。`on` 是已经在办这件差事的营。
    pub fn comply(&self, job: Job, on: &HashSet<u16>) -> (Reply, &'static str, Vec<(u16, usize)>) {
        let to = match job {
            Job::Take(i) | Job::Hold(i) => i,
            // 增援某人：去他最吃紧的县，都不急就去他离前线最近的县
            Job::Help(x) => match (0..self.towns.len()).filter(|&i| self.ours(i) && self.towns[i].recruiter == x).min_by_key(|&i| (!self.alarm(i), self.front(self.towns[i].at), i)) {
                Some(i) => i,
                None => return (Reply::No, "他那边没有县可守", Vec::new()),
            },
        };
        if matches!(job, Job::Take(_)) && self.lords[self.me as usize].grudge.unwrap_or(0.0) >= 60.0 {
            return (Reply::No, "弟兄们不想再卖命了", Vec::new());
        }
        if self.mine().iter().any(|&i| i != to && self.alarm(i)) {
            return (Reply::No, "自己的县正告急", Vec::new());
        }
        if self.bats.is_empty() {
            return if self.industry < COST_IND { (Reply::But, "手上没兵，给一个营的工业就去", Vec::new()) } else { (Reply::No, "手上没兵", Vec::new()) };
        }
        // 已经出发的接着办，打残了才撤
        let mut team: Vec<&Bat> = self.bats.iter().filter(|b| on.contains(&b.id) && b.men >= 3.0).collect();
        let at = self.towns[to].at;
        if team.is_empty() {
            team = self.bats.iter().filter(|b| b.men >= 6.0 && b.food > 0.45 && b.org > 0.4 && self.hop(b, to).is_some()).collect();
            team.sort_by_key(|b| (hex_distance(b.at, at), b.id));
            if team.is_empty() {
                return (Reply::No, "部队要休整，或者走不到", Vec::new());
            }
            let friends: f64 = self.allies.iter().filter(|a| hex_distance(a.at, at) <= 60).map(|a| a.men).sum();
            let mine: f64 = team.iter().map(|b| b.men).sum();
            if matches!(job, Job::Take(_)) && mine + friends < self.guard(to) * 1.1 {
                return (Reply::No, "守军太多，打不下来", Vec::new());
            }
            // 守城一半去就够，留人看家
            if !matches!(job, Job::Take(_)) {
                team.truncate(team.len().div_ceil(2));
            }
        }
        (Reply::Yes, "", team.iter().filter_map(|b| Some((b.id, self.hop(b, to)?))).collect())
    }
}
