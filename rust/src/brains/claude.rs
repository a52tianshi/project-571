//! 流派：集中决战。作者：Claude Code（Claude Opus 5.6，2027-01-01）；
//! 2027-01-02 由 Claude Opus 5.6 子代理改得更狡诈、更有攻击性。
//!
//! 思路：每一路都先凑够守军的 [`ODDS`] 倍才一起出发；挑“又肥又虚又近”的县打，残营回家补满再上。
//! 开局头几天小县还没有嫡系，一个整营就去抢；以后至少两个营。
//! 出发后守军变多，就近的整营赶去增援；凑不够又还没到城下，就撤回来，不白送。
//!
//! 狡诈的招数：
//!   1. 远交近攻：每天找比自己强的、正打自己的邻居停战，腾出手吃弱的；已经盯上的那家来求和，不答应。
//!   2. 到期就打：比自己弱的不续约；约剩两天就往边境集结，散伙当天动手。
//!   3. 翻脸：没别的可打、兵还闲着，挑正被第三家打的、或者不比自己强多少的约伙毁约，宣布当天集结，一天后开打。
//!      信用够高才干，毁完别人还肯跟我谈。
//!   4. 趁火打劫：正被第三家插旗、争夺的人家优先打；已经开战的那家接着打，先打垮一个。
//!   5. 挖墙脚：正在打谁，就每天去策反他手下税重的，闲钱当见面礼。
use super::*;

/// 集结够守军的几倍才动手。
const ODDS: f64 = 1.5;
/// 守军不超过这么多连的算软柿子，一个整营（这么多连）就去；别的至少这么多连。
const SOFT: f64 = 3.5;
const LONE: f64 = 9.0;
/// 开局这么多天里，小县多半还没有嫡系，才敢单营去。
const EARLY: f64 = 12.0;
const PAIR: f64 = 16.0;
/// 约还剩这么多天就开始往边境摆兵。
const STAGE: i32 = 2;
/// 信用不低于这个数才毁约：毁完还在 50 以上，别人照样肯停战。
const CREDIT: f64 = 82.0;
/// 翻脸的对象，地盘最多是我的几倍（正挨第三家打的不论）。
const EQUAL: f64 = 1.3;
/// 正被第三家打的、已经和我开战的，划算程度加成。
const LOOT: f64 = 1.5;
const FOCUS: f64 = 1.25;
/// 出发以后，兵力不到要的几成就叫增援；增援从多远以内来（格）。
const SHORT: f64 = 0.9;
const CHASE: i32 = 70;
/// 离城这么近就不撤了；守军超过来的兵这么多倍才撤。
const GATE: i32 = 8;
const QUIT: f64 = 1.0;
/// 一天最多策反几个对手的下属。
const AGENTS: usize = 2;
/// 比我小到这个程度的是肥肉，不跟他停战。
const PREY: f64 = 0.6;
/// 最多同时打几路。
const FRONTS: usize = 6;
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
    /// 上次派人去策反是哪天。
    #[serde(default)]
    wooed: f64,
}

impl Claude {
    /// 打第 `i` 个县要多少个满员连。`guard` 里已经估了赶得来的援兵，和眼前看得见的取多的。
    /// 只有几个保安连、又没有援兵的小县，一个整营就够；别的至少两个营。
    fn need(v: &View, i: usize) -> f64 {
        let t = &v.towns[i];
        let seen: f64 = v.foes.iter().filter(|f| f.who == t.owner && !f.militia && hex_distance(f.at, t.at) <= 24).map(|f| f.men).sum();
        let guard = t.guard + seen;
        (guard * ODDS).max(if guard <= SOFT && v.day < EARLY { LONE } else { PAIR })
    }

    /// 正在倒霉的人家：有县被第三家插旗、争夺。趁火打劫的对象。
    fn reeling(v: &View, k: u16) -> bool {
        v.seats[k as usize].iter().any(|&i| v.towns[i].contested || v.towns[i].flag.is_some_and(|f| f.0 != v.head))
    }

    /// 和县主的约快到头了（一两天内到期，或者已经宣布毁约）：先把兵摆好，散伙那天就动手。
    fn ripe(v: &View, i: usize) -> bool {
        v.ties.get(&v.towns[i].owner).is_some_and(|t| t.broken || !t.ally && t.left <= STAGE)
    }

    /// 又肥又虚又近的县：（划算程度，县，要派的营），近的营先派。`may` = 哪些县可以挑。
    fn pick(&self, v: &View, fit: &[&Bat], may: impl Fn(usize) -> bool) -> Option<(f64, usize, Vec<u16>)> {
        let at_war: HashSet<u16> = self.strikes.iter().map(|s| v.towns[s.town].owner).collect();
        (0..v.towns.len())
            .filter(|&i| may(i) && self.avoid.get(&i).is_none_or(|&d| v.day > d) && self.strikes.iter().all(|s| s.town != i))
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
                if sum < need {
                    return None;
                }
                // 一天大约走 60 格；清大城更慢；刚好够的不如绰绰有余的
                let days = far as f64 / 60.0 + t.size as f64 / 150.0 + 1.0;
                // 正被第三家打着的、已经跟我开战的，先打垮他
                let luck = if Self::reeling(v, t.owner) { LOOT } else { 1.0 } * if at_war.contains(&t.owner) { FOCUS } else { 1.0 };
                Some((t.worth * 80.0 / (need + 6.0) / days * luck, i, take))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
    }

    /// 该不该翻脸：兵闲着、信用还经得起、没人正打我，约还长，对方又正虚。返回要打的县和派的营。
    fn betray(&self, v: &View, fit: &[&Bat]) -> Option<(usize, Vec<u16>)> {
        let calm = v.is_head() && v.lords[v.me as usize].trust >= CREDIT && v.ties.values().all(|t| !t.broken) && v.pressed_by().is_empty();
        if !calm || fit.is_empty() {
            return None;
        }
        let mine = v.share(v.me);
        let weak = |k: u16| Self::reeling(v, k) || v.share(k) <= mine * EQUAL;
        self.pick(v, fit, |i| {
            let k = v.towns[i].owner;
            v.ties.get(&k).is_some_and(|t| !t.broken && t.left > STAGE) && weak(k)
        }).map(|x| (x.1, x.2))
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
            let over = !(v.foe(s.town) || !s.going && Self::ripe(v, s.town)) || if s.going { force < 4.0 } else { force < Self::need(v, s.town) * 0.9 || v.day - s.since > 4.0 };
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
        // 已经出发的：守军比出发时多了，就近的整营赶上去；凑不够又还没进城的，撤回来不白送
        let avoid = &mut self.avoid;
        self.strikes.retain_mut(|s| {
            if !s.going {
                return true;
            }
            let (at, need) = (v.towns[s.town].at, Self::need(v, s.town));
            let mut force = men(&s.bats);
            if force < need * SHORT {
                let mut near: Vec<&Bat> = free.iter().copied().filter(|b| b.men >= FIT && b.food > 0.45 && b.org > 0.4 && hex_distance(b.at, at) <= CHASE && v.hop(b, s.town) == Some(s.town)).collect();
                near.sort_by_key(|b| (hex_distance(b.at, at), b.id));
                let mut more = Vec::new();
                for b in near {
                    if force < need {
                        force += b.men;
                        more.push(b.id);
                    }
                }
                if !more.is_empty() {
                    free.retain(|b| !more.contains(&b.id));
                    out.push(v.go(&more, s.town));
                    s.bats.extend(more);
                }
            }
            let near = v.bats.iter().filter(|b| s.bats.contains(&b.id)).map(|b| hex_distance(b.at, at)).min().unwrap_or(0);
            let keep = near <= GATE || force * QUIT >= need / ODDS;
            if !keep {
                avoid.insert(s.town, v.day + 2.0);
                free.extend(v.bats.iter().filter(|b| s.bats.contains(&b.id)));
            }
            keep
        });
        // 剩下的整营够打哪里，就再开一路
        while self.strikes.len() < FRONTS {
            let fit: Vec<&Bat> = free.iter().copied().filter(|b| b.men >= FIT && b.food > 0.45 && b.org > 0.4).collect();
            let Some((_, town, bats)) = self.pick(v, &fit, |i| v.foe(i) || Self::ripe(v, i)) else { break };
            free.retain(|b| !bats.contains(&b.id));
            self.strikes.push(Strike { town, since: v.day, bats, going: false });
        }
        // 没别的可打、兵还闲着：挑个正虚的约伙翻脸，宣布当天就去边境集结
        if self.strikes.len() < FRONTS {
            let fit: Vec<&Bat> = free.iter().copied().filter(|b| b.men >= FIT && b.food > 0.45 && b.org > 0.4).collect();
            if let Some((town, bats)) = self.betray(v, &fit) {
                out.push(Cmd::Denounce(v.towns[town].owner));
                free.retain(|b| !bats.contains(&b.id));
                self.strikes.push(Strike { town, since: v.day, bats, going: false });
            }
        }
        out.extend(self.subvert(v));
        for s in &mut self.strikes {
            let goal = v.towns[s.town].at;
            if s.going {
                continue;
            }
            // 先到离目标最近的自家县集结；离目标差不多远的直接一起走
            let Some(camp) = (0..v.towns.len()).filter(|&k| v.ours(k)).min_by_key(|&k| (hex_distance(v.towns[k].at, goal), k)) else { continue };
            let go: Vec<&Bat> = v.bats.iter().filter(|b| s.bats.contains(&b.id)).collect();
            let d: Vec<i32> = go.iter().map(|b| hex_distance(b.at, goal)).collect();
            let open = v.foe(s.town);
            let even = open && d.iter().max().unwrap_or(&0) - d.iter().min().unwrap_or(&0) <= 15;
            if even || open && go.iter().all(|b| hex_distance(b.at, v.towns[camp].at) <= 14 || hex_distance(b.at, goal) <= 30) {
                s.going = true;
                out.push(v.go(&s.bats, s.town));
                continue;
            }
            for b in go.into_iter().filter(|b| hex_distance(b.at, v.towns[camp].at) > 8 && b.goal != Some(v.towns[camp].at)) {
                if let Some(k) = v.hop(b, camp) {
                    out.push(v.go(&[b.id], k));
                }
            }
        }
        self.rest(v, &free, out)
    }

    /// 远交近攻：打算动手的那家不谈；比我强的、正打我的都先稳住，只要手边还留着一家能打的。
    fn treat(&self, v: &View, from: u16, ally: bool) -> Result<(), &'static str> {
        if self.strikes.iter().any(|s| v.towns[s.town].owner == from) && !v.pressed_by().contains(&from) {
            return Err("箭在弦上，不谈了");
        }
        if ally {
            return v.weigh_pact(from, true);
        }
        if v.lords[from as usize].trust < 50.0 {
            return Err("信不过你");
        }
        let around = v.next_to(v.me);
        if !around.contains(&from) {
            return Err("隔得太远，没什么好谈");
        }
        let (mine, his) = (v.share(v.me), v.share(from));
        if v.pressed_by().contains(&from) {
            return Ok(());
        }
        if his < mine * PREY {
            return Err("你还不够格");
        }
        if !around.iter().any(|&x| x != from && !v.ties.contains_key(&x) && v.share(x) <= mine * EQUAL) {
            return Err("别处没仗可打");
        }
        Ok(())
    }

    /// 每天一次：找比自己强的、正打自己的邻居停战，一天最多两家，腾出手来打弱的；结盟照共用的办法。
    fn parley(&self, v: &View) -> Vec<Cmd> {
        if !v.is_head() {
            return Vec::new();
        }
        let mut out: Vec<Cmd> = v.parley().into_iter().filter(|c| matches!(c, Cmd::Parley(k, true) if self.treat(v, *k, true).is_ok())).collect();
        let pressed = v.pressed_by();
        let mut who: Vec<u16> = v.next_to(v.me).into_iter()
            .filter(|k| !v.cold.contains(k) && !out.contains(&Cmd::Parley(*k, true)))
            .filter(|k| v.ties.get(k).is_none_or(|t| !t.broken && !t.ally && t.left <= crate::pact::RENEW_DAYS))
            // 续约：还比我强才续；比我弱了就等它到期，那天动手
            .filter(|&k| v.share(k) >= v.share(v.me) || pressed.contains(&k))
            .filter(|&k| self.treat(v, k, false).is_ok())
            .collect();
        who.sort_by(|&a, &b| pressed.contains(&b).cmp(&pressed.contains(&a)).then(v.share(b).total_cmp(&v.share(a))).then(a.cmp(&b)));
        out.extend(who.into_iter().take(2).map(|k| Cmd::Parley(k, false)));
        out
    }
}

impl Claude {
    /// 每天一次：正在打谁，就派人去策反他手下税重的；闲钱当见面礼，答应了才付。
    fn subvert(&mut self, v: &View) -> Vec<Cmd> {
        if !v.is_head() || v.day - self.wooed < 1.0 {
            return Vec::new();
        }
        let prey: HashSet<u16> = self.strikes.iter().map(|s| v.towns[s.town].owner).collect();
        let mut who: Vec<(f64, u16)> = (0..v.lords.len() as u16)
            .filter(|&k| {
                let l = &v.lords[k as usize];
                l.up.is_some() && !l.out && !l.settled && l.holds > 0 && prey.contains(&l.head) && !v.closed.contains(&k)
            })
            .filter(|&k| v.held_by(k).into_iter().any(|i| v.nigh[i].iter().any(|&j| v.ours(j as usize))))
            .map(|k| (v.rate(k), k))
            .collect();
        if who.is_empty() {
            return Vec::new();
        }
        self.wooed = v.day;
        who.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let spare = ((v.industry - LARDER * v.bats.len() as f64) / COST_IND / AGENTS as f64).floor().clamp(0.0, 2.0) * COST_IND;
        who.into_iter().take(AGENTS).map(|x| Cmd::Woo(x.1, spare, None)).collect()
    }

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
