//! 流派名：疾风袭虚（机动偷袭派，编号 `gemini`）
//!
//! 核心思路（以“保人力、高胜率、专打富城软肋、避开硬仗、守住大城”为纲）：
//! 1. **全图虚实情报与敌营推算**：跨回合追踪全图 80 县的易手时间、交战时长（`contested`）、
//!    插旗动态与敌军外调信号，并按实际结税零点与人力产出推算单县军阀前中期在家的嫡系营数，
//!    精准区分“无嫡系纯保安团软县”“已过主力逗留期的刚易手空壳富城”“恶战后残防县”
//!    与“囤有嫡系营的硬骨头”。
//! 2. **走廊净空检测（绝不借道撞墙）**：派兵前用几何三角走廊检测起点与目标间是否横亘着
//!    敌方有防县城，杜绝远袭空城时半路撞进邻县满编守军而白白送营。
//! 3. **双营/三营齐进袭虚，专挑富县软柿子**：以超线性资源权重与人力权重优先抢占高价值富城
//!    （不把宝贵人力浪费在偏远穷山县）；常规突袭一律以健康整编的 2 营（对空城/纯保安团/多县边防）
//!    或 3 营（对重兵硬城）同步齐进，杜绝单营撞敌主力；伤营必先回安全县补至 7.0 连以上。
//! 4. **接敌前闪避 + 攻城齐进齐退**：抵近 8~16 格尚未接敌时一旦发现重兵埋伏（无力增援至优势），
//!    立刻整队撤离零损避战；一旦入城接敌则全队咬死打完，绝不因普通警报半路抽走主攻营，也不把行军
//!    时间算进攻城超时而错杀胜局。
//! 5. **守住新占大城 + 精细内政**：刚攻下的高价值富城（保安团薄弱且临敌）优先就地留营护城防反偷；
//!    闲置/休整营消除往返震荡，前出至临近富城战线待机；首领优先直辖最肥四县，动态调轻税扶持下属快出兵。
//!
//! 作者：Antigravity CLI（agy · Gemini，2027-01-01）
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// 出击门槛：人力是核心瓶颈，伤营先回后方补至较满再打，避免残营拖垮胜率。
const FIT_MEN: f64 = 7.0;
const FIT_FOOD: f64 = 0.50;
const FIT_ORG: f64 = 0.48;
/// 最多同时维持几路独立进攻任务。
const MAX_STRIKES: usize = 3;
/// 单次 think 最多发起几个新的远距离寻路目标（参谋部每回合上限为 4）。
const MAX_NEW_ROUTES: usize = 3;

#[derive(Clone, Default)]
struct TownIntel {
    last_owner: u8,
    /// 最近一次观测到易手的天数；< 0 表示未观测到易手。
    flipped_day: f64,
    /// 近期持续处于 contested 状态的小时数（估算守军暗损）。
    contested_hours: f64,
    last_contested_day: f64,
    /// 最近看到敌军在该县附近的满员连数及时间。
    seen_foes: f64,
    seen_foes_day: f64,
    /// 避战冷却截止天数。
    avoid_until: f64,
    /// 夜间部署因“城外有敌军”被拒时记录的隐形敌情截止天数。
    hidden_threat_until: f64,
    /// 我方县最近一次触发警报的时间与威胁强度（防止入夜视野缩到 4 格后误取消救火）。
    alarm_until: f64,
    alarm_threat: f64,
}

#[derive(Clone)]
struct Strike {
    started_day: f64,
    /// 首次逼近目标城 12 格以内的天数（用来判断真正攻城时长，不把行军算成僵持）。
    engaged_day: Option<f64>,
    launched: bool,
    bats: Vec<u16>,
    need: f64,
}

#[derive(Default)]
pub struct Gemini {
    inited: bool,
    intel: Vec<TownIntel>,
    strikes: BTreeMap<usize, Strike>,
    /// 起用时被拒绝的在野军阀（曾被我方打垮不肯来）。
    rejected_lords: BTreeSet<u8>,
}

/// 单回合预计算的公开/视野快照。
struct Snapshot {
    foes_16: Vec<f64>,
    foes_22: Vec<f64>,
    allies_16: Vec<f64>,
    /// 主力正在外出的敌方首领（正在别处插旗，或有正规军在离己方城 18 格外活动）。
    busy_owners: BTreeSet<u8>,
    front_dist: Vec<i32>,
    ours_dist: Vec<i32>,
    /// 每个我方县到最近“高价值敌县（worth>=0.015）”的距离，用于前出部署与驻防。
    rich_front_dist: Vec<i32>,
}

impl Gemini {
    fn build_snapshot(&self, v: &View) -> Snapshot {
        let n = v.towns.len();
        let mut foes_16 = vec![0.0; n];
        let mut foes_22 = vec![0.0; n];
        let mut allies_16 = vec![0.0; n];
        let mut busy_owners = BTreeSet::new();
        let mut front_dist = vec![999; n];
        let mut ours_dist = vec![999; n];
        let mut rich_front_dist = vec![999; n];

        let mut owner_towns: BTreeMap<u8, Vec<Axial>> = BTreeMap::new();
        for t in &v.towns {
            owner_towns.entry(t.owner).or_default().push(t.at);
            if let Some((flagger, _)) = t.flag {
                if flagger != v.head {
                    busy_owners.insert(flagger);
                }
            }
        }

        for f in &v.foes {
            for (i, t) in v.towns.iter().enumerate() {
                let d = hex_distance(f.at, t.at);
                if d <= 22 {
                    foes_22[i] += f.men;
                    if d <= 16 {
                        foes_16[i] += f.men;
                    }
                }
            }
            if !f.militia {
                if let Some(homes) = owner_towns.get(&f.who) {
                    let near_home = homes.iter().any(|&p| hex_distance(f.at, p) <= 18);
                    if !near_home {
                        busy_owners.insert(f.who);
                    }
                }
            }
        }

        for a in &v.allies {
            for (i, t) in v.towns.iter().enumerate() {
                if hex_distance(a.at, t.at) <= 16 {
                    allies_16[i] += a.men;
                }
            }
        }

        let mut our_towns = Vec::new();
        let mut foe_towns = Vec::new();
        let mut rich_foes = Vec::new();
        for i in 0..n {
            if v.ours(i) {
                our_towns.push(i);
            } else {
                foe_towns.push(i);
                if v.towns[i].worth >= 0.014 {
                    rich_foes.push(i);
                }
            }
        }
        for (i, t) in v.towns.iter().enumerate() {
            if !foe_towns.is_empty() {
                front_dist[i] = foe_towns
                    .iter()
                    .map(|&j| hex_distance(t.at, v.towns[j].at))
                    .min()
                    .unwrap_or(999);
            }
            if !rich_foes.is_empty() {
                rich_front_dist[i] = rich_foes
                    .iter()
                    .map(|&j| hex_distance(t.at, v.towns[j].at))
                    .min()
                    .unwrap_or(999);
            } else {
                rich_front_dist[i] = front_dist[i];
            }
            if !our_towns.is_empty() {
                ours_dist[i] = our_towns
                    .iter()
                    .map(|&j| hex_distance(t.at, v.towns[j].at))
                    .min()
                    .unwrap_or(999);
            }
        }

        Snapshot {
            foes_16,
            foes_22,
            allies_16,
            busy_owners,
            front_dist,
            ours_dist,
            rich_front_dist,
        }
    }

    fn update_intel(&mut self, v: &View, snap: &Snapshot) {
        let n = v.towns.len();
        if !self.inited || self.intel.len() != n {
            self.intel = (0..n)
                .map(|i| {
                    let t = &v.towns[i];
                    TownIntel {
                        last_owner: t.owner,
                        flipped_day: if t.guard < 11.9 { v.day - 1.5 } else { -1.0 },
                        contested_hours: 0.0,
                        last_contested_day: -10.0,
                        seen_foes: 0.0,
                        seen_foes_day: -10.0,
                        avoid_until: -1.0,
                        hidden_threat_until: -1.0,
                        alarm_until: -1.0,
                        alarm_threat: 0.0,
                    }
                })
                .collect();
            self.inited = true;
        }

        for (cmd, why) in v.refused {
            match cmd {
                Cmd::Send(_, col, row) if why.contains("走不到") => {
                    let p = offset_to_axial(*col, *row);
                    if let Some(i) = v.towns.iter().position(|t| t.at == p) {
                        self.intel[i].avoid_until = self.intel[i].avoid_until.max(v.day + 18.0);
                        self.strikes.remove(&i);
                    }
                }
                Cmd::Deploy(i, _) if why.contains("有敌军") && *i < n => {
                    self.intel[*i].hidden_threat_until = v.day + 0.25;
                }
                Cmd::Appoint(_, _, Some(who)) => {
                    self.rejected_lords.insert(*who);
                }
                _ => {}
            }
        }

        for (i, t) in v.towns.iter().enumerate() {
            let info = &mut self.intel[i];
            if t.owner != info.last_owner {
                info.last_owner = t.owner;
                info.flipped_day = v.day;
                info.contested_hours = 0.0;
                if info.avoid_until < v.day + 10.0 {
                    info.avoid_until = -1.0;
                }
            }
            if t.contested {
                info.contested_hours = (info.contested_hours + 1.0).min(72.0);
                info.last_contested_day = v.day;
            } else if v.day - info.last_contested_day > 0.25 {
                info.contested_hours = (info.contested_hours - 0.12).max(0.0);
            }
            if snap.foes_16[i] > 0.0 {
                info.seen_foes = snap.foes_16[i];
                info.seen_foes_day = v.day;
            }
            if v.ours(i) {
                let vis = snap.foes_22[i];
                let real_threat = t.flag.is_some()
                    || t.contested
                    || info.hidden_threat_until > v.day
                    || vis > 5.0
                    || (vis > 2.5 && t.guard < 10.0);
                if real_threat {
                    // 持续记忆至少 15 小时（覆盖整个 10 小时黑夜，防止入夜视野缩小后把救火营撤走）
                    info.alarm_until = v.day + 0.65;
                    info.alarm_threat = info.alarm_threat.max(vis).max(if t.flag.is_some() {
                        10.0
                    } else if t.contested || info.hidden_threat_until > v.day {
                        8.0
                    } else {
                        vis
                    });
                } else if v.day > info.alarm_until
                    || (!v.night && vis == 0.0 && v.day > info.alarm_until - 0.35)
                {
                    info.alarm_until = -1.0;
                    info.alarm_threat = 0.0;
                }
            } else {
                info.alarm_until = -1.0;
                info.alarm_threat = 0.0;
            }
        }
    }

    /// 推算单县独立军阀在家的嫡系营数：前 10 天准确防撞大乌龟，中后期封顶 1 营避免过度畏战。
    fn est_home_bats(v: &View, t: &Town) -> f64 {
        let midnights = (v.day + 0.25).floor().max(0.0);
        let cum_ind = if midnights >= 1.0 {
            (midnights - 0.25) * t.ind
        } else {
            0.0
        };
        let cum_men = t.cap * 0.5 + v.day * t.men;
        let by_ind: f64 = if cum_ind < COST_IND {
            0.0
        } else if cum_ind < COST_IND * 2.0 + 450.0 {
            1.0
        } else {
            2.0
        };
        let by_men = (cum_men / COST_MEN).floor().min(2.0);
        let cap = if v.day <= 11.0 { 2.0 } else { 1.0 };
        by_ind.min(by_men).min(cap)
    }

    /// 走廊净空检测：从 `from` 前往目标县 `to` 的直线走廊上，是否横亘着其他有守军的敌县？
    fn corridor_blocked(v: &View, snap: &Snapshot, from: Axial, to: usize) -> bool {
        let goal = v.towns[to].at;
        let d_fg = hex_distance(from, goal);
        if d_fg <= 18 {
            return false;
        }
        for (k, tk) in v.towns.iter().enumerate() {
            if k == to || v.ours(k) {
                continue;
            }
            if tk.guard < 4.0 && snap.foes_16[k] < 4.0 {
                continue;
            }
            let d_fk = hex_distance(from, tk.at);
            let d_kg = hex_distance(tk.at, goal);
            if d_fk >= 6 && d_kg >= 6 && d_fk < d_fg && d_kg < d_fg && d_fk + d_kg <= d_fg + 14 {
                return true;
            }
        }
        false
    }

    /// 估算攻打敌县 `i` 面对的守军强度、所需兵力、机会倍率及是否允许单营奇袭。
    fn assess_target(&self, v: &View, snap: &Snapshot, i: usize, total_bats: usize) -> (f64, f64, f64, bool) {
        let t = &v.towns[i];
        let info = &self.intel[i];
        let vis = snap.foes_16[i];
        let age = v.day - info.seen_foes_day;
        let mem_foes = if age < 1.8 {
            info.seen_foes * (1.0 - 0.30 * age).max(0.0)
        } else {
            0.0
        };

        let owner_power = &v.lords[t.owner as usize];
        let owner_busy = snap.busy_owners.contains(&t.owner);
        let mut opp_mult = 1.0;
        let mut allow_solo = false;
        let mut est_def = t.guard;

        if let Some((flagger, prog)) = t.flag {
            if flagger != v.head {
                // 别家正在插旗：原保安团已清零，只剩插旗方部队，派 2 营反杀抢城
                est_def = if vis > 0.0 {
                    vis
                } else {
                    11.5_f64.max(mem_foes)
                };
                opp_mult *= if prog > 0.50 { 1.85 } else { 1.40 };
            }
        } else if t.guard < 6.5 && !t.contested {
            // 刚易手的低防县：尤其高价值富城易手后是全场最大肥肉！
            let since_flip = if info.flipped_day >= 0.0 {
                v.day - info.flipped_day
            } else {
                2.5
            };
            if since_flip < 0.70 && !owner_busy {
                // 刚翻盘不到 17 小时，原攻城主力可能未走，带 2 营稳妥接战
                est_def = (t.guard + 10.5).max(vis).max(mem_foes);
                opp_mult *= if t.worth >= 0.020 { 2.20 } else { 1.55 };
            } else if since_flip < 1.5 && !owner_busy {
                est_def = (t.guard + 5.5).max(vis).max(mem_foes);
                opp_mult *= if t.worth >= 0.020 { 2.90 } else { 2.25 };
            } else {
                // 易手已过主力逗留期或原主外调：极品空壳！
                est_def = (t.guard + 1.5).max(vis).max(mem_foes);
                opp_mult *= if t.guard < 3.0 {
                    if t.worth >= 0.020 { 3.50 } else { 2.75 }
                } else {
                    2.20
                };
                if total_bats >= 3 && t.guard < 2.2 && vis < 2.5 && mem_foes < 3.0 {
                    allow_solo = true;
                }
            }
        } else if t.contested {
            if info.contested_hours >= 10.0 {
                est_def = (t.guard * 0.65 + 5.5).max(vis).max(mem_foes);
                opp_mult *= 1.80;
            } else {
                est_def = (t.guard + 8.5).max(vis).max(mem_foes);
                opp_mult *= 0.80;
            }
        } else if info.contested_hours >= 9.0 && v.day - info.last_contested_day <= 2.5 {
            let worn = (t.guard - 3.5).max(t.guard.min(7.5));
            est_def = worn.max(vis).max(mem_foes);
            opp_mult *= 1.75;
        } else {
            est_def = t.guard.max(vis).max(mem_foes);
        }

        // 敌方势力结构与嫡系营推算
        if owner_busy {
            opp_mult *= 1.40;
        }
        if owner_power.towns == 1
            && !owner_busy
            && t.guard >= 10.0
            && !t.contested
            && t.flag.is_none()
        {
            let home_bats = Self::est_home_bats(v, t);
            if home_bats < 0.5 {
                // 纯 12 保安团零嫡系营：前期 2 营稳吃的最佳突破口！
                opp_mult *= 1.60;
            } else if home_bats < 1.5 {
                // 可能有 1 个嫡系营在家：优先绕开吃更软目标，若无软柿子则需 2 个满状态精锐营（>=18.2连）才出击，遇重防仍由接敌前雷达闪避
                est_def = est_def.max(14.5);
                opp_mult *= 0.72;
            } else {
                // 前 11 天囤了 2 个嫡系营的超级大乌龟（30+连）：先绕开吃软邻县，攒够 3 营再围歼
                est_def = est_def.max(23.0);
                opp_mult *= 0.65;
            }
        } else if owner_power.towns >= 3 && t.guard < 10.5 {
            // 多县大势力拉长战线后的薄弱县
            opp_mult *= 1.38;
        }

        let ally_help = snap.allies_16[i] * 0.75;

        let raw_need = if allow_solo {
            (est_def * 1.35).max(8.0)
        } else if est_def <= 9.0 {
            // 软柿子默认派 2 营稳吃，防暗藏残军与第三方抢城
            15.2
        } else if est_def <= 13.5 {
            // 纯 12 保安团：2 营（16.2~20 连）高胜率速推
            (est_def * 1.35).max(16.2)
        } else if est_def <= 17.5 {
            // 可能有 1 个在家嫡系营：要求至少 2 个近满编健康营（18.2+连），优先打软柿子
            (est_def * 1.26).max(18.2)
        } else {
            // 20+ 连明确重防或早期双营大乌龟：必须 3 营以上
            (est_def * 1.24).max(27.0)
        };
        let min_cap = if allow_solo { 7.8 } else { 15.0 };
        let need = (raw_need - ally_help).max(min_cap);

        (est_def, need, opp_mult, allow_solo)
    }

    fn govern_smart(&self, v: &View, busy_bats: &BTreeSet<u16>) -> (Vec<Cmd>, Option<u16>) {
        let mut out = Vec::new();
        let mut given_bat = None;
        let mut holds_of: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        for (i, t) in v.towns.iter().enumerate() {
            if t.taxed {
                holds_of.entry(t.lord).or_default().push(i);
            }
        }
        let family: Vec<u8> = (0..v.lords.len() as u8)
            .filter(|&k| !v.lords[k as usize].out && v.lords[k as usize].head == v.head)
            .collect();

        // 动态税率：下属前期轻税（10%）助其快出兵
        let mut law_changes = 0;
        for (i, t) in v.towns.iter().enumerate() {
            if law_changes >= 2 {
                break;
            }
            if !t.taxed || t.law_wait > 0 {
                continue;
            }
            let sub = t.lord;
            if v.lords[sub as usize].up != Some(v.me) {
                continue;
            }
            let sub_bats = v.lords[sub as usize].bats.unwrap_or(0);
            let want_law = if v.bats.len() >= 10
                || (sub_bats < 4 && (v.income[0] >= 900.0 || v.industry >= 2200.0))
            {
                10
            } else if sub_bats >= 7 && v.bats.len() < 8 && v.industry < 2200.0 {
                50
            } else {
                30
            };
            // 地盘大了以后，税率交给共用的“削藩”去定
            if t.law != want_law && v.lords[v.head as usize].share < TAKE_HALF {
                out.push(Cmd::Law(i, want_law));
                law_changes += 1;
            }
        }

        let idle: Vec<usize> = (0..v.towns.len())
            .filter(|&i| v.ours(i) && !v.towns[i].taxed)
            .collect();
        if idle.is_empty() {
            return (out, given_bat);
        }

        let me_info = &v.lords[v.me as usize];
        let my_towns = holds_of.get(&v.me).cloned().unwrap_or_default();
        let rich = |i: usize| v.towns[i].held.max(0.0) + 6.0 * v.towns[i].ind;
        let best_idle = *idle
            .iter()
            .max_by(|&&a, &&b| rich(a).total_cmp(&rich(b)).then(b.cmp(&a)))
            .unwrap();

        let pick_appoint_bat = |town_i: usize| -> Option<u16> {
            let town_at = v.towns[town_i].at;
            v.bats
                .iter()
                .min_by_key(|b| {
                    let in_fight = busy_bats.contains(&b.id) as u8;
                    let attacking = b
                        .goal
                        .is_some_and(|g| v.towns.iter().any(|t| t.at == g && t.owner != v.head))
                        as u8;
                    (in_fight, attacking, hex_distance(b.at, town_at), b.id)
                })
                .map(|b| b.id)
        };

        let pick_appoint_who = || -> Option<Option<u8>> {
            if v.lords.len() < MAX_LORDS {
                Some(None)
            } else {
                (0..v.lords.len() as u8)
                    .find(|&k| {
                        v.lords[k as usize].out
                            && !v.lords[k as usize].human
                            && !self.rejected_lords.contains(&k)
                    })
                    .map(Some)
            }
        };

        if v.is_head() && v.can_reassign {
            if me_info.holds < MAX_SITES {
                out.push(Cmd::Reassign(best_idle, v.me));
                return (out, given_bat);
            }
            if me_info.subs < MAX_SUBS && v.bats.len() >= 4 && !my_towns.is_empty() {
                let poorest = *my_towns
                    .iter()
                    .min_by(|&&a, &&b| v.towns[a].ind.total_cmp(&v.towns[b].ind).then(a.cmp(&b)))
                    .unwrap();
                if v.towns[best_idle].ind > v.towns[poorest].ind * 1.60 {
                    if let (Some(bat_id), Some(who)) = (pick_appoint_bat(poorest), pick_appoint_who()) {
                        out.push(Cmd::Appoint(poorest, bat_id, who));
                        given_bat = Some(bat_id);
                        return (out, given_bat);
                    }
                }
            }
            let far = |k: u8| {
                holds_of
                    .get(&k)
                    .into_iter()
                    .flatten()
                    .map(|&j| hex_distance(v.towns[j].at, v.towns[best_idle].at))
                    .min()
                    .unwrap_or(999)
            };
            if let Some(k) = family
                .iter()
                .copied()
                .filter(|&k| v.lords[k as usize].holds < MAX_SITES)
                .min_by_key(|&k| (far(k), v.lords[k as usize].holds, k))
            {
                out.push(Cmd::Reassign(best_idle, k));
                return (out, given_bat);
            }
        }

        let room: usize = family
            .iter()
            .map(|&k| MAX_SITES - v.lords[k as usize].holds.min(MAX_SITES))
            .sum();
        if idle.len() > room
            && me_info.holds >= MAX_SITES
            && me_info.subs < MAX_SUBS
            && v.bats.len() >= 3
            && !my_towns.is_empty()
        {
            let poorest = *my_towns
                .iter()
                .min_by(|&&a, &&b| v.towns[a].ind.total_cmp(&v.towns[b].ind).then(a.cmp(&b)))
                .unwrap();
            if let (Some(bat_id), Some(who)) = (pick_appoint_bat(poorest), pick_appoint_who()) {
                out.push(Cmd::Appoint(poorest, bat_id, who));
                given_bat = Some(bat_id);
            }
        }
        (out, given_bat)
    }

    fn larder_needed(&self, v: &View, snap: &Snapshot) -> f64 {
        let n = v.bats.len();
        if n == 0 {
            return 0.0;
        }
        let mut active = 0usize;
        let mut hungry = 0usize;
        for b in &v.bats {
            let fighting = snap.foes_16[b.near] > 0.0
                || b.goal
                    .is_some_and(|g| v.towns.iter().any(|t| t.at == g && t.owner != v.head));
            if fighting {
                active += 1;
            }
            if b.food < 0.60 {
                hungry += 1;
            }
        }
        let idle = n - active;
        let base = active as f64 * 270.0 + idle as f64 * 85.0 + hungry as f64 * 230.0;
        let by_fed = v.fed * 0.62;
        let raw = base.max(by_fed) - v.income[0] * 0.32;
        let floor = 110.0 * n as f64;
        raw.clamp(floor, 450.0 * n as f64)
    }

    fn maybe_deploy(&self, v: &View, snap: &Snapshot, out: &mut Vec<Cmd>) {
        if v.bats.len() >= MAX_CORPS * CORPS_SIZE {
            return;
        }
        let keep = COST_IND + self.larder_needed(v, snap);
        if v.industry < keep {
            return;
        }
        let mut candidates: Vec<(i32, usize, Option<u8>)> = Vec::new();
        for i in v.mine() {
            if self.intel[i].hidden_threat_until > v.day {
                continue;
            }
            if let Some(corps) = v.can_deploy(i) {
                let t = &v.towns[i];
                // 优先部署在贴近富城战线或保安团空虚的新占大城，兼顾扩军与守城
                let mut score = (snap.front_dist[i] + snap.rich_front_dist[i]) / 2;
                if t.guard < 6.0 && snap.front_dist[i] <= 60 {
                    score -= if t.worth >= 0.020 { 35 } else { 20 };
                }
                if let Some(d_strike) = self
                    .strikes
                    .keys()
                    .map(|&s| hex_distance(t.at, v.towns[s].at))
                    .min()
                {
                    score = score.min(d_strike);
                }
                candidates.push((score, i, corps));
            }
        }
        candidates.sort_by_key(|&(sc, i, _)| (sc, i));
        if let Some(&(_, i, corps)) = candidates.first() {
            out.push(Cmd::Deploy(i, corps));
        }
    }

    fn safe_hop(v: &View, b: &Bat, to: usize) -> Option<usize> {
        let step = v.hop(b, to)?;
        (hex_distance(b.at, v.towns[step].at) <= FAR).then_some(step)
    }

    fn pick_best_target(
        &self,
        v: &View,
        snap: &Snapshot,
        fit: &[&Bat],
        exclude: &BTreeSet<usize>,
        total_bats: usize,
        max_commit: usize,
    ) -> Option<(usize, f64, bool)> {
        if fit.is_empty() || max_commit == 0 {
            return None;
        }
        let total_fit: f64 = fit.iter().map(|b| b.men).sum();
        let mut best: Option<(f64, usize, f64, bool)> = None;

        for (i, t) in v.towns.iter().enumerate() {
            if v.ours(i) || exclude.contains(&i) {
                continue;
            }
            if self.intel[i].avoid_until > v.day {
                continue;
            }
            let (est_def, need, mut opp_mult, allow_solo) =
                self.assess_target(v, snap, i, total_bats);

            if snap.foes_16[i] > 0.0
                && total_fit + snap.allies_16[i] * 0.75 < snap.foes_16[i] * 1.18
            {
                continue;
            }

            let mut candidates: Vec<(i32, &Bat, bool)> = fit
                .iter()
                .copied()
                .filter_map(|b| {
                    let step = Self::safe_hop(v, b, i)?;
                    let direct = step == i;
                    if direct && Self::corridor_blocked(v, snap, b.at, i) {
                        return None;
                    }
                    if !direct && Self::corridor_blocked(v, snap, v.towns[step].at, i) {
                        return None;
                    }
                    Some((hex_distance(b.at, t.at), b, direct))
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            candidates.sort_by_key(|&(d, b, _)| (d, b.id));
            candidates.truncate(max_commit);

            let reach_men: f64 = candidates.iter().map(|(_, b, _)| b.men).sum();
            if reach_men < need || (!allow_solo && candidates.len() < 2) {
                continue;
            }

            let mut acc = 0.0;
            let mut max_d = 0;
            let mut min_d = i32::MAX;
            let mut direct_any = false;
            for &(d, b, direct) in &candidates {
                acc += b.men;
                max_d = max_d.max(d);
                min_d = min_d.min(d);
                direct_any |= direct;
                if acc >= need {
                    break;
                }
            }
            if allow_solo && max_d > 42 {
                continue;
            }
            if !direct_any && max_d > FAR + 30 {
                continue;
            }
            if snap.ours_dist[i] > FAR {
                continue;
            }

            if snap.ours_dist[i] <= 42 {
                opp_mult *= 1.28;
            } else if snap.ours_dist[i] > SUPPLY_RANGE {
                opp_mult *= 0.65;
            }

            // 超线性资源 + 人力价值：宁抢一座 5% 高人力富城，也不浪费 3 营去啃 0.3% 穷山县！
            let held_bonus = if t.held > 0.0 {
                (t.held / 3500.0).min(2.0)
            } else {
                0.0
            };
            let men_bonus = (t.men / 120.0).min(2.5) * 0.45;
            let value = t.worth.max(0.001).powf(1.25) * 240.0 + men_bonus + held_bonus;

            // 大城清城用平方根平滑折算，避免把杭州/宁波/温州误罚成不如穷县
            let travel_days = (min_d as f64 * 0.4 + max_d as f64 * 0.6) / 65.0;
            let clear_days = 0.35 + (t.size as f64).sqrt() / 28.0;
            let risk_cost = need + est_def * 0.25 + 6.0;
            let score = value * opp_mult / (risk_cost * (travel_days + clear_days + 0.45));

            let better = match best {
                None => true,
                Some((bs, bi, _, _)) => score > bs || (score == bs && i < bi),
            };
            if better {
                best = Some((score, i, need, allow_solo));
            }
        }

        best.map(|(_, i, need, solo)| (i, need, solo))
    }

    fn rest_and_picket(
        &self,
        v: &View,
        snap: &Snapshot,
        bats: &[&Bat],
        route_budget: &mut usize,
        out: &mut Vec<Cmd>,
    ) {
        if bats.is_empty() {
            return;
        }
        let safe_towns: Vec<usize> = (0..v.towns.len())
            .filter(|&k| {
                v.ours(k)
                    && !v.towns[k].contested
                    && v.towns[k].flag.is_none()
                    && snap.foes_16[k] < 1.5
                    && self.intel[k].hidden_threat_until <= v.day
            })
            .collect();
        if safe_towns.is_empty() {
            return;
        }
        // 按价值排序需要守卫的前线薄弱新占县（刚打下的富城排最前！）
        let mut fragile: Vec<(f64, usize)> = safe_towns
            .iter()
            .copied()
            .filter(|&k| v.towns[k].guard < 6.5 && snap.front_dist[k] <= 65)
            .map(|k| {
                let prio = v.towns[k].worth.powf(1.2) * 200.0
                    * (7.5 - v.towns[k].guard)
                    * if v.towns[k].recruiter == v.me { 1.8 } else { 1.0 };
                (prio, k)
            })
            .collect();
        fragile.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));

        let mut guarded: BTreeSet<usize> = BTreeSet::new();
        for a in &v.allies {
            let k = v.nearest(a.at);
            if hex_distance(a.at, v.towns[k].at) <= 12 {
                guarded.insert(k);
            }
        }

        for b in bats {
            // 放宽休整门槛（防行军 1 小时掉 0.02 补给引起两城之间来回折返震荡！）
            let worn = b.men < 7.8 || b.food < 0.45 || b.org < 0.48 || b.routing > 0;

            // 若健康营已经在往某个安全自家县调动中，尽量保持稳定不反复折返
            if !worn {
                if let Some(k) = safe_towns
                    .iter()
                    .copied()
                    .find(|&k| Some(v.towns[k].at) == b.goal)
                {
                    guarded.insert(k);
                    if hex_distance(v.towns[k].at, b.at) <= 5 {
                        out.push(Cmd::Halt(vec![b.id]));
                    }
                    continue;
                }
            }

            let dest = if worn {
                safe_towns
                    .iter()
                    .copied()
                    .min_by_key(|&k| (hex_distance(v.towns[k].at, b.at), k))
            } else {
                let picket = fragile
                    .iter()
                    .map(|&(_, k)| k)
                    .find(|&k| !guarded.contains(&k) && hex_distance(v.towns[k].at, b.at) <= 85);
                if let Some(k) = picket {
                    guarded.insert(k);
                    Some(k)
                } else {
                    // 优先向高价值富城战线前出待机，避免滞留在穷山死角
                    safe_towns.iter().copied().min_by_key(|&k| {
                        let score = (snap.front_dist[k] + snap.rich_front_dist[k]) / 2
                            + hex_distance(v.towns[k].at, b.at) / 3;
                        (score, k)
                    })
                }
            };

            let Some(k) = dest else { continue };
            let dist = hex_distance(v.towns[k].at, b.at);
            if dist <= 5 {
                if b.goal.is_some_and(|g| g != v.towns[k].at) {
                    out.push(Cmd::Halt(vec![b.id]));
                }
                continue;
            }
            if let Some(step) = Self::safe_hop(v, b, k) {
                let goal_at = v.towns[step].at;
                if b.goal != Some(goal_at) {
                    let is_long = hex_distance(b.at, goal_at) > 40;
                    if !is_long || *route_budget > 0 {
                        if is_long {
                            *route_budget = route_budget.saturating_sub(1);
                        }
                        out.push(v.go(&[b.id], step));
                    }
                }
            }
        }
    }
}

impl Brain for Gemini {
    fn think(&mut self, v: &View) -> Vec<Cmd> {
        let snap = self.build_snapshot(v);
        self.update_intel(v, &snap);

        let busy_bats: BTreeSet<u16> = self
            .strikes
            .values()
            .filter(|s| s.launched)
            .flat_map(|s| s.bats.iter().copied())
            .collect();

        // 1. 内政与税率
        let (mut out, given_bat) = self.govern_smart(v, &busy_bats);
        // 2. 征兵
        self.maybe_deploy(v, &snap, &mut out);

        if v.bats.is_empty() {
            return out;
        }

        let bat_map: BTreeMap<u16, &Bat> = v.bats.iter().map(|b| (b.id, b)).collect();
        let mut free_ids: BTreeSet<u16> = v.bats.iter().map(|b| b.id).collect();
        if let Some(bid) = given_bat {
            free_ids.remove(&bid);
            for s in self.strikes.values_mut() {
                s.bats.retain(|&x| x != bid);
            }
        }
        let mut route_budget = MAX_NEW_ROUTES;

        let committed_bats: BTreeSet<u16> = self
            .strikes
            .iter()
            .filter(|(town, s)| {
                let goal = v.towns[**town].at;
                s.launched
                    && (v.towns[**town].flag.is_some_and(|(w, _)| w == v.head)
                        || s.bats.iter().any(|id| {
                            bat_map
                                .get(id)
                                .is_some_and(|b| hex_distance(b.at, goal) <= 32)
                        }))
            })
            .flat_map(|(_, s)| s.bats.iter().copied())
            .collect();

        // 3. 紧急防抄家（22 格预警 + 夜间警报记忆，核心大城遭重兵围攻时不等插旗即抢救）
        let mut alarms: Vec<(f64, usize, bool)> = Vec::new();
        for (i, t) in v.towns.iter().enumerate() {
            if !v.ours(i) {
                continue;
            }
            let vis = snap.foes_22[i];
            let urgent_flag = t.flag.is_some();
            let in_fight = t.contested;
            let hidden = self.intel[i].hidden_threat_until > v.day;
            let sticky = self.intel[i].alarm_until > v.day;
            let militia_can_hold =
                !urgent_flag && !hidden && !sticky && t.guard >= 10.0 && vis > 0.0 && vis <= 6.5;
            if urgent_flag || in_fight || hidden || sticky || (vis > 3.0 && !militia_can_hold) {
                let mut prio = t.worth.powf(1.2) * 200.0;
                if t.recruiter == v.me {
                    prio *= 2.5;
                }
                let eff_threat = vis.max(self.intel[i].alarm_threat);
                // 核心直辖县被插旗，或特大富城（>=2.5%）遭主力围城（>=12 连 / 混战），均视为灭顶之灾立刻抢救！
                let existential = (urgent_flag && t.recruiter == v.me && t.worth >= 0.012)
                    || (t.worth >= 0.025 && (in_fight || eff_threat >= 12.0));
                if urgent_flag {
                    prio *= 3.2;
                } else if t.guard < 6.0 {
                    prio *= 2.0;
                }
                alarms.push((prio, i, existential));
            }
        }
        alarms.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));

        for (_, i, existential) in alarms {
            let t = &v.towns[i];
            let max_range = if t.recruiter == v.me || t.worth >= 0.025 { 90 } else { 65 };
            let threat = snap.foes_22[i]
                .max(if self.intel[i].alarm_until > v.day {
                    self.intel[i].alarm_threat
                } else {
                    0.0
                })
                .max(if t.flag.is_some() {
                    10.0
                } else if t.contested || self.intel[i].hidden_threat_until > v.day {
                    8.0
                } else {
                    0.0
                });
            let want = (threat * 1.25 - t.guard * 0.85 - snap.allies_16[i] * 0.75)
                .max(if t.flag.is_some() || t.worth >= 0.025 { 7.5 } else { 4.5 });

            let gather = |allow_committed: bool| -> Vec<&Bat> {
                let mut near: Vec<&Bat> = free_ids
                    .iter()
                    .filter(|id| allow_committed || !committed_bats.contains(id))
                    .filter_map(|id| bat_map.get(id).copied())
                    .filter(|b| {
                        b.men >= 3.5
                            && b.org >= 0.30
                            && hex_distance(b.at, t.at) <= max_range
                            && Self::safe_hop(v, b, i) == Some(i)
                    })
                    .collect();
                near.sort_by_key(|b| (hex_distance(b.at, t.at), b.id));
                near
            };

            let mut near = gather(false);
            let non_commit_sum: f64 = near.iter().map(|b| b.men).sum();
            if non_commit_sum < want * 0.80 && existential {
                near = gather(true);
            }

            let mut sum = 0.0;
            let mut send = Vec::new();
            for b in near {
                if sum >= want {
                    break;
                }
                sum += b.men;
                send.push(b.id);
            }
            if !send.is_empty() && (sum >= want * 0.75 || t.flag.is_some()) {
                for id in &send {
                    free_ids.remove(id);
                }
                let need_send: Vec<u16> = send
                    .into_iter()
                    .filter(|id| bat_map[id].goal != Some(t.at))
                    .collect();
                if !need_send.is_empty() {
                    out.push(v.go(&need_send, i));
                }
            }
        }

        // 4. 维护现有突袭任务：接敌前闪避硬仗，接敌后齐进齐退、不误杀胜局
        let mut to_remove = Vec::new();
        let strike_towns: Vec<usize> = self.strikes.keys().copied().collect();

        for town in strike_towns {
            if v.ours(town) {
                to_remove.push(town);
                continue;
            }
            let s = self.strikes.get_mut(&town).unwrap();
            let orig_len = s.bats.len();
            s.bats.retain(|id| {
                free_ids.contains(id)
                    && bat_map.get(id).is_some_and(|b| {
                        if s.launched {
                            b.men >= 1.5
                        } else {
                            b.men >= FIT_MEN && b.food >= FIT_FOOD && b.org >= FIT_ORG
                        }
                    })
            });

            if s.bats.is_empty() {
                to_remove.push(town);
                continue;
            }

            let t = &v.towns[town];
            let min_d = s
                .bats
                .iter()
                .map(|id| hex_distance(bat_map[id].at, t.at))
                .min()
                .unwrap_or(999);
            if s.launched && min_d <= 12 && s.engaged_day.is_none() {
                s.engaged_day = Some(v.day);
            }

            let our_men: f64 = s.bats.iter().map(|id| bat_map[id].men).sum();
            let our_total = our_men + snap.allies_16[town] * 0.75;
            let vis = snap.foes_16[town];
            let flagging_by_us = t.flag.is_some_and(|(w, _)| w == v.head);
            let in_melee = min_d <= 7;

            let pre_contact_ambush =
                !flagging_by_us && !in_melee && vis >= 10.0 && our_total < vis * 1.05;
            let lost_partner = !flagging_by_us
                && !in_melee
                && s.bats.len() < orig_len
                && our_total < s.need * 0.82;
            let hopeless_melee = !flagging_by_us
                && in_melee
                && ((vis >= 8.0 && our_total < vis * 0.82) || (vis >= 5.0 && our_men < 7.0));

            if pre_contact_ambush || lost_partner || hopeless_melee {
                let target_req = if vis >= 8.0 {
                    vis * 1.30
                } else {
                    s.need * 1.02
                };
                let mut reinforced = false;
                if vis <= 22.0 && !hopeless_melee {
                    let mut extra: Vec<&Bat> = free_ids
                        .iter()
                        .filter(|id| !s.bats.contains(id))
                        .filter_map(|id| bat_map.get(id).copied())
                        .filter(|b| {
                            b.men >= FIT_MEN
                                && b.food >= FIT_FOOD
                                && b.org >= FIT_ORG
                                && hex_distance(b.at, t.at) <= 45
                                && Self::safe_hop(v, b, town) == Some(town)
                                && !Self::corridor_blocked(v, &snap, b.at, town)
                        })
                        .collect();
                    extra.sort_by_key(|b| (hex_distance(b.at, t.at), b.id));
                    let extra_men: f64 = extra.iter().map(|b| b.men).sum();
                    if our_total + extra_men >= target_req {
                        let mut acc = our_total;
                        for b in extra {
                            if acc >= target_req * 1.08 {
                                break;
                            }
                            s.bats.push(b.id);
                            acc += b.men;
                        }
                        reinforced = true;
                    }
                }
                if !reinforced {
                    if pre_contact_ambush || hopeless_melee {
                        self.intel[town].avoid_until = v.day + 5.0;
                    } else {
                        self.intel[town].avoid_until = v.day + 2.0;
                    }
                    to_remove.push(town);
                    continue;
                }
            }

            let engaged_timeout = s
                .engaged_day
                .is_some_and(|ed| v.day - ed > 3.6 && !flagging_by_us);
            let total_timeout = if s.launched {
                v.day - s.started_day > 7.0 && !flagging_by_us
            } else {
                v.day - s.started_day > 3.0
            };
            if engaged_timeout || total_timeout {
                if s.launched {
                    self.intel[town].avoid_until = v.day + 4.5;
                }
                to_remove.push(town);
                continue;
            }

            for id in &s.bats {
                free_ids.remove(id);
            }
        }
        for town in to_remove {
            self.strikes.remove(&town);
        }

        // 5. 新占特大富城护城留守：刚打下 2.5%+ 富城且保安团极虚、敌人近在咫尺时，就地留 1 营防反偷！
        let total_bats = v.bats.len();
        if total_bats >= 3 {
            let mut rich_fragile: Vec<(f64, usize)> = (0..v.towns.len())
                .filter(|&k| {
                    v.ours(k)
                        && v.towns[k].worth >= 0.024
                        && v.towns[k].guard < 3.5
                        && snap.front_dist[k] <= 48
                        && snap.allies_16[k] < 5.0
                })
                .map(|k| (v.towns[k].worth, k))
                .collect();
            rich_fragile.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            // 最多用 1 个营守最肥的新占大城，不拖垮进攻火力
            if let Some(&(_, k)) = rich_fragile.first() {
                if let Some(guard_bat) = free_ids
                    .iter()
                    .filter_map(|id| bat_map.get(id).copied())
                    .filter(|b| b.men >= 6.0 && hex_distance(b.at, v.towns[k].at) <= 14)
                    .min_by_key(|b| (hex_distance(b.at, v.towns[k].at), b.id))
                {
                    // 仅当剩余空闲健康营仍够 2 营以上，或这座大城价值 >=3.5% 时锁守
                    if free_ids.len() >= 3 || v.towns[k].worth >= 0.035 {
                        free_ids.remove(&guard_bat.id);
                        if guard_bat.goal.is_some_and(|g| g != v.towns[k].at) {
                            if hex_distance(guard_bat.at, v.towns[k].at) <= 5 {
                                out.push(Cmd::Halt(vec![guard_bat.id]));
                            } else {
                                out.push(v.go(&[guard_bat.id], k));
                            }
                        }
                    }
                }
            }
        }

        // 6. 开辟新的多路突袭任务（大势力 >=4 营时留机动预备队）
        let has_front = (0..v.towns.len()).any(|i| v.ours(i) && snap.front_dist[i] <= 65);
        let reserve_count = if total_bats >= 4 && has_front {
            (total_bats / 4).min(2)
        } else {
            0
        };

        while self.strikes.len() < MAX_STRIKES {
            let max_commit = free_ids.len().saturating_sub(reserve_count);
            if max_commit == 0 {
                break;
            }
            let fit: Vec<&Bat> = free_ids
                .iter()
                .filter_map(|id| bat_map.get(id).copied())
                .filter(|b| {
                    b.men >= FIT_MEN && b.food >= FIT_FOOD && b.org >= FIT_ORG && b.routing == 0
                })
                .collect();
            if fit.is_empty() {
                break;
            }

            let exclude: BTreeSet<usize> = self.strikes.keys().copied().collect();
            let Some((town, need, allow_solo)) =
                self.pick_best_target(v, &snap, &fit, &exclude, total_bats, max_commit)
            else {
                break;
            };
            let t = &v.towns[town];
            let mut pool: Vec<&Bat> = fit
                .into_iter()
                .filter(|b| {
                    let Some(step) = Self::safe_hop(v, b, town) else {
                        return false;
                    };
                    if step == town {
                        !Self::corridor_blocked(v, &snap, b.at, town)
                    } else {
                        !Self::corridor_blocked(v, &snap, v.towns[step].at, town)
                    }
                })
                .collect();
            pool.sort_by_key(|b| (hex_distance(b.at, t.at), b.id));
            pool.truncate(max_commit);

            let target_men = if allow_solo {
                need * 1.05
            } else {
                need * 1.12
            };
            let mut chosen = Vec::new();
            let mut sum = 0.0;
            for b in pool {
                if sum >= target_men {
                    break;
                }
                sum += b.men;
                chosen.push(b.id);
            }
            if sum < need || (!allow_solo && chosen.len() < 2) {
                break;
            }
            for id in &chosen {
                free_ids.remove(id);
            }
            let instant_launch = chosen.len() == 1;
            self.strikes.insert(
                town,
                Strike {
                    started_day: v.day,
                    engaged_day: None,
                    launched: instant_launch,
                    bats: chosen,
                    need,
                },
            );
        }

        // 7. 下达突袭协同与同步进军指令
        let strike_keys: Vec<usize> = self.strikes.keys().copied().collect();
        for town in strike_keys {
            let s = self.strikes.get_mut(&town).unwrap();
            let goal = v.towns[town].at;
            let bats: Vec<&Bat> = s.bats.iter().map(|id| bat_map[id]).collect();
            if bats.is_empty() {
                continue;
            }

            if !s.launched {
                let min_d = bats.iter().map(|b| hex_distance(b.at, goal)).min().unwrap_or(0);
                let max_d = bats.iter().map(|b| hex_distance(b.at, goal)).max().unwrap_or(0);
                let camp = (0..v.towns.len())
                    .filter(|&k| v.ours(k) && snap.foes_16[k] < 2.0)
                    .min_by_key(|&k| (hex_distance(v.towns[k].at, goal), k));
                let ready_men: f64 = bats
                    .iter()
                    .filter(|b| {
                        hex_distance(b.at, goal) <= 28
                            || camp.is_some_and(|c| hex_distance(b.at, v.towns[c].at) <= 14)
                    })
                    .map(|b| b.men)
                    .sum();

                if max_d - min_d <= 18 || ready_men >= s.need {
                    s.launched = true;
                } else if let Some(camp_i) = camp {
                    for b in &bats {
                        if hex_distance(b.at, v.towns[camp_i].at) > 10 {
                            if let Some(step) = Self::safe_hop(v, b, camp_i) {
                                let step_at = v.towns[step].at;
                                if b.goal != Some(step_at) {
                                    let is_long = hex_distance(b.at, step_at) > 40;
                                    if !is_long || route_budget > 0 {
                                        if is_long {
                                            route_budget = route_budget.saturating_sub(1);
                                        }
                                        out.push(v.go(&[b.id], step));
                                    }
                                }
                            }
                        } else if b.goal.is_some_and(|g| g != v.towns[camp_i].at) {
                            out.push(Cmd::Halt(vec![b.id]));
                        }
                    }
                    continue;
                } else {
                    s.launched = true;
                }
            }

            if s.launched {
                let mut by_step: BTreeMap<usize, Vec<u16>> = BTreeMap::new();
                for b in &bats {
                    if let Some(step) = Self::safe_hop(v, b, town) {
                        if b.goal != Some(v.towns[step].at) {
                            by_step.entry(step).or_default().push(b.id);
                        }
                    }
                }
                for (step, ids) in by_step {
                    let is_long = ids
                        .iter()
                        .any(|id| hex_distance(bat_map[id].at, v.towns[step].at) > 40);
                    if !is_long || route_budget > 0 {
                        if is_long {
                            route_budget = route_budget.saturating_sub(1);
                        }
                        out.push(v.go(&ids, step));
                    }
                }
            }
        }

        // 8. 其余营：伤残回家补满，健康前出守卫薄弱新占县防偷家
        let rest_bats: Vec<&Bat> = free_ids.iter().map(|id| bat_map[id]).collect();
        self.rest_and_picket(v, &snap, &rest_bats, &mut route_budget, &mut out);

        out
    }
}
