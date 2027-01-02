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
pub(super) const LARDER: f64 = 200.0;
/// 比我强这么多倍、我又没有嫡系：不用送礼也跟。
const MIGHTY: f64 = 32.0;
/// 首领一天最多劝几家独立的；第几层以内的下属也替自己劝邻居（一天一家）。
const ASKS: usize = 3;
const ENVOY: usize = 2;
/// 首领下面超过这么多层，就把长链往上提；一天最多调几个。
const LAYERS: usize = 3;
const SHIFTS: usize = 2;
/// 原上级怨气到了这个数，就不抽他的人。
const TENDER: f64 = 40.0;
/// 下属的县离别家这么近（格）就算前线，闲钱先给他们扩军。
const FRONT: i32 = 130;
/// 一次最多替一个军阀备下几个营的工业。
const RAISE: usize = 4;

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
        // 来劝的可能是他家的下属，掂量的是他背后的首领
        let from = self.lords[from as usize].head;
        if self.lords[self.me as usize].share >= PROUD {
            return Err("自己也想当老大");
        }
        if self.gap(from, self.me) > REACH {
            return Err("离得太远，靠不住");
        }
        let weak = self.bats.is_empty() && self.away == 0 && self.lords[from as usize].share >= MIGHTY * self.lords[self.me as usize].share;
        let men: f64 = self.bats.iter().map(|b| b.men).sum();
        let pressed = (0..self.towns.len()).any(|i| self.ours(i) && (self.towns[i].flag.is_some() || self.foes_near(self.towns[i].at, 16) > self.towns[i].guard * 0.5));
        let x = self.terms(from, self.me, gift) - (100.0 - self.lords[from as usize].trust) * 0.2 - men * 0.4 + if pressed { PRESSED } else { 0.0 };
        if weak || x >= AGREE {
            Ok(x.max(AGREE))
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
        let (head, mine) = (self.is_head(), self.held_by(self.me));
        let my = &self.lords[self.me as usize];
        // 下属替自己劝：有空位、层数不深才去，不然链子越拖越长
        if !head && (my.subs >= my.most || mine.is_empty() || self.layer(self.me) > ENVOY) {
            return Vec::new();
        }
        let big = self.head;
        let near = |k: u16| if head { self.gap(self.me, k) } else { self.of(k).flat_map(|y| mine.iter().map(move |&i| hex_distance(self.towns[i].at, y.at))).min().unwrap_or(999) };
        let mut spare = ((self.industry - COST_IND - LARDER * self.bats.len() as f64) / COST_IND).floor().clamp(0.0, 2.0);
        if !head {
            spare = 0.0;
        }
        let share = |k: u16| self.lords[k as usize].share;
        // 他的县有人插旗，或者我的兵正开过去
        let hurt = |k: u16| self.seats[k as usize].iter().any(|&i| self.towns[i].flag.is_some() || !self.going(i).is_empty());
        let mut best: Vec<(f64, u16, f64)> = (0..self.lords.len() as u16)
            .filter(|&k| {
                let l = &self.lords[k as usize];
                l.head == k && k != big && !l.out && share(k) > 0.0 && share(k) < PROUD && share(big) >= BIGGER * share(k) && !self.closed.contains(&k)
            })
            .filter_map(|k| {
                let gap = near(k);
                if gap > REACH {
                    return None;
                }
                // 送得越少越好，猜他手里有一个营
                let gift = (0..=spare as i32).map(|n| n as f64 * COST_IND).find(|&g| share(big) >= MIGHTY * share(k) || self.terms(big, k, g) - 4.0 + if hurt(k) { PRESSED } else { 0.0 } >= AGREE)?;
                Some((share(k) / (gap as f64 + 40.0), k, gift))
            })
            .collect();
        best.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        // 礼加起来不能超过闲钱
        let mut left = spare * COST_IND;
        let asks: Vec<Cmd> = best.into_iter().filter(|x| { let ok = x.2 <= left; if ok { left -= x.2; } ok }).take(if head { ASKS } else { 1 }).map(|(_, k, gift)| Cmd::Woo(k, gift, (!head).then_some(self.me))).collect();
        if !head {
            return asks;
        }
        // 顺便看看别家有没有税重的下属可以挖
        let poach = (0..self.lords.len() as u16)
            .filter(|&k| {
                let l = &self.lords[k as usize];
                l.up.is_some() && l.head != self.me && !l.out && !l.settled && l.holds > 0 && !self.closed.contains(&k)
            })
            .filter_map(|k| {
                let gap = self.held_by(k).into_iter().flat_map(|i| self.of(self.me).map(move |x| hex_distance(x.at, self.towns[i].at))).min()?;
                (gap <= REACH).then_some(((self.rate(k) + 20.0) / (gap as f64 + 40.0), k))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|(_, k)| Cmd::Woo(k, if left >= COST_IND { COST_IND } else { 0.0 }, None));
        asks.into_iter().chain(poach).chain(self.reshape()).collect()
    }

    /// 我这边的 `k` 在首领下面第几层。
    fn layer(&self, k: u16) -> usize {
        std::iter::successors(self.lords[k as usize].up, |&x| self.lords[x as usize].up).take(MAX_LORDS).count()
    }

    /// 首领理顺上下级：层数太多，就沿着最长的那条链挑一个人往上提，提到能让这条链最短的地方。
    pub(crate) fn reshape(&self) -> Vec<Cmd> {
        let family: Vec<u16> = (0..self.lords.len() as u16).filter(|&k| !self.lords[k as usize].out && self.lords[k as usize].head == self.me).collect();
        let mut up: HashMap<u16, Option<u16>> = family.iter().map(|&k| (k, self.lords[k as usize].up)).collect();
        let mut subs: HashMap<u16, usize> = family.iter().map(|&k| (k, self.lords[k as usize].subs)).collect();
        let mut robbed: HashSet<u16> = family.iter().copied().filter(|&k| self.lords[k as usize].grudge.is_some_and(|g| g >= TENDER)).collect();
        let (mut done, mut out) = (HashSet::new(), Vec::new());
        for _ in 0..SHIFTS {
            // 从 k 往上数到首领
            let line = |k: u16| -> Vec<u16> { std::iter::successors(Some(k), |x| up.get(x).copied().flatten()).take(MAX_LORDS).collect() };
            let lines: HashMap<u16, Vec<u16>> = family.iter().map(|&k| (k, line(k))).collect();
            let Some(path) = lines.values().max_by_key(|l| (l.len(), std::cmp::Reverse(l[0]))) else { break };
            let deep = path.len() - 1;
            if deep <= LAYERS {
                break;
            }
            let mut pick: Option<((usize, bool, i32), u16, u16)> = None;
            for (below, &k) in path.iter().enumerate().take(deep - 1) {
                let old = path[below + 1];
                if self.lords[k as usize].fixed || done.contains(&k) || robbed.contains(&old) {
                    continue;
                }
                let own = self.held_by(k);
                for &t in family.iter().filter(|&&t| lines[&t].len() <= LAYERS && subs[&t] < self.lords[t as usize].most && !lines[&t].contains(&k)) {
                    let new = lines[&t].len() + below;
                    if new >= deep {
                        continue;
                    }
                    let far = self.held_by(t).iter().flat_map(|&i| own.iter().map(move |&j| hex_distance(self.towns[i].at, self.towns[j].at))).min().unwrap_or(999);
                    let x = ((new, t != self.me, far), k, t);
                    if pick.is_none_or(|p| x < p) {
                        pick = Some(x);
                    }
                }
            }
            let Some((_, k, t)) = pick else { break };
            let old = up.insert(k, Some(t)).flatten().unwrap();
            *subs.get_mut(&old).unwrap() -= 1;
            *subs.get_mut(&t).unwrap() += 1;
            robbed.insert(old);
            done.insert(k);
            out.push(Cmd::Shift(k, t));
        }
        out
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
        out.extend(self.equip(left - 3.0 * COST_IND));
        out
    }

    /// 军阀 `k`（我这边的）最多能有几个嫡系营，同 `Grand::quota`。
    fn quota_of(&self, k: u16) -> usize {
        let paid = self.seats[self.head as usize].iter().filter(|&&i| { let t = &self.towns[i]; t.law == FULL && t.taxed && t.lord != k && self.under(t.lord, k) }).count();
        (BASE_BATS + paid).min(MOST_BATS)
    }

    /// 扩军：养完兵还有 `spare` 的闲钱，就拨给前线的直属下属去征兵，离敌人近的先拨。
    /// 他家（连同他的手下）有多少人力、多少编制，就按能征几个营拨；怨气大、又压不住的不给。
    fn equip(&self, mut spare: f64) -> Vec<Cmd> {
        if spare < COST_IND || self.lords[self.me as usize].subs == 0 {
            return Vec::new();
        }
        let ours = &self.seats[self.head as usize];
        let foreign: Vec<Axial> = (0..self.towns.len()).filter(|&i| self.foe(i)).map(|i| self.towns[i].at).collect();
        let mut subs: Vec<(i32, u16, f64)> = Vec::new();
        for k in (0..self.lords.len() as u16).filter(|&k| self.lords[k as usize].up == Some(self.me) && !self.lords[k as usize].out) {
            if !self.trusted(k) {
                continue;
            }
            let kin: Vec<u16> = (0..self.lords.len() as u16).filter(|&x| self.lords[x as usize].head == self.head && !self.lords[x as usize].out && self.under(x, k)).collect();
            let near = ours.iter().filter(|&&i| self.towns[i].taxed && kin.contains(&self.towns[i].lord)).flat_map(|&i| foreign.iter().map(move |&p| hex_distance(self.towns[i].at, p))).min().unwrap_or(i32::MAX);
            if near > FRONT {
                continue;
            }
            let want: f64 = kin.iter().map(|&x| {
                let (l, men) = (&self.lords[x as usize], ours.iter().filter(|&&i| self.towns[i].recruiter == x).map(|&i| self.towns[i].pool).sum::<f64>());
                let bats = l.bats.unwrap_or(0);
                let more = ((men / COST_MEN) as usize).min(RAISE).min(if bats + RAISE <= BASE_BATS { RAISE } else { self.quota_of(x).saturating_sub(bats) });
                // 他还有手下的话，自己也要留底才肯往下拨
                let keep = if l.subs > 0 { 3.0 * COST_IND } else { 0.0 };
                if more == 0 { 0.0 } else { more as f64 * COST_IND + LARDER * (bats + more) as f64 + keep - l.chest.unwrap_or(0.0) }
            }).map(|x| x.max(0.0)).sum();
            subs.push((near, k, want));
        }
        subs.sort_by_key(|x| (x.0, x.1));
        let mut out = Vec::new();
        for (_, k, want) in subs {
            let x = want.min(spare);
            if x >= COST_IND {
                spare -= x;
                out.push(Cmd::Give(k, x));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grand::Grand;

    /// 首领有闲钱就拨给前线、有人力、还服气的直属下属扩军；钱只够养兵、没人力、记仇的都不给
    #[test]
    fn idle_industry_arms_front_line_subordinates() {
        let mut g = Grand::new(&crate::nation::Nation::load_war("data/zhejiang.map").unwrap(), 7);
        let at = |g: &Grand, n: &str| g.sites.iter().position(|s| s.name == n).unwrap();
        let (top, a, b) = (at(&g, "瑞安市"), at(&g, "平阳县"), at(&g, "苍南县"));
        for x in [a, b] {
            g.lords[x].up = Some(top as u16);
            g.sites[x].owner = crate::engine::Faction(top as u16);
            g.sites[x].law = 1;
            g.lords[x].industry = 0.0;
        }
        (g.sites[a].pool, g.sites[b].pool) = (2.5 * COST_MEN, 0.0);
        let given = |g: &mut Grand, chest: f64| {
            g.lords[top].industry = chest;
            g.world.rebuild_occupancy();
            let none = HashSet::new();
            look(g, &Common::of(g), top as u16, &HashMap::new(), &HashSet::new(), &[], &none).pay()
        };
        // 两个营的征兵钱，加上养这两个营的补给
        assert_eq!(given(&mut g, 1e6), vec![Cmd::Give(a as u16, 2.0 * (COST_IND + LARDER))]);
        assert!(given(&mut g, 3.5 * COST_IND).is_empty(), "没有闲钱不拨");
        g.lords[a].grudge = 50.0;
        assert!(given(&mut g, 1e6).is_empty(), "记仇又压不住的不给");
    }

    /// 一条直线的长链会被一步步提平；没兵的小县，强得多的首领空口就能劝来
    #[test]
    fn long_chains_are_flattened_and_weak_counties_submit() {
        let mut g = Grand::new(&crate::nation::Nation::load_war("data/zhejiang.map").unwrap(), 7);
        for k in 1..8usize {
            g.lords[k].up = Some(k as u16 - 1);
            g.sites[k].owner = crate::engine::Faction(0);
        }
        let none = HashSet::new();
        let deep = |g: &Grand| (0..8u16).map(|k| std::iter::successors(g.lords[k as usize].up, |&x| g.lords[x as usize].up).count()).max().unwrap();
        for _ in 0..6 {
            let cmds = look(&g, &Common::of(&g), 0, &HashMap::new(), &HashSet::new(), &[], &none).reshape();
            for c in cmds {
                let Cmd::Shift(k, to) = c else { panic!() };
                g.shift(0, k, to).unwrap();
            }
        }
        assert!(deep(&g) <= LAYERS, "{}", deep(&g));
        let poor = (8..g.sites.len()).min_by(|&a, &b| g.sites[a].ind.total_cmp(&g.sites[b].ind)).unwrap();
        for i in (0..g.sites.len()).filter(|&i| i != poor) {
            g.sites[i].owner = crate::engine::Faction(0);
        }
        g.lords[0].trust = 0.0;
        let v = |g: &Grand| look(g, &Common::of(g), poor as u16, &HashMap::new(), &HashSet::new(), &[], &none).weigh(0, 0.0);
        assert!(v(&g).is_ok());
    }
}
