//! 流派名：疾风袭虚（机动袭虚·狡诈快攻派，编号 `gemini`）
//!
//! 思路：保人力、提攻速、虚实精算、外交谋算与多路快打并举——
//! 1. **虚实精算与援军剥离**：结合公开 `rumour` 与 `militia_size` 将 `Town::guard` 中混入的
//!    “外围援军估量”剥离出来；对主力外出、多线受敌、刚经恶战的势力大幅折减其未现身援军，
//!    既敢趁虚快吃，又不忘对可见重兵保持 1.25~1.35 倍兵力优势与接敌前闪避。
//! 2. **快攻扩军与减少闲置**：按军力动态放开多路突袭上限（3~8 路），前期低防小县敢用健康单营速吃
//!    抢节奏；放宽休整与征兵门槛、单回合可连征多营，并在工业富余或人力偏紧时主动编组炮营，
//!    减少闲置兵与闲置工业。
//! 3. **狡诈招数（四条）**：
//!    - **稳强吃弱·合纵抗霸（自定义 `parley` / `treat`）**：专挑强邻停战腾出手吃弱邻；面对大霸主
//!      主动找共同邻家结盟借道夹击；对已反超的停战对象到期不续（零信用损耗），绝不把自己谈死。
//!    - **择机毁约背刺与临期陈兵（`Cmd::Denounce`）**：趁停战邻家主力外出、遭第三家围攻或边城空虚，
//!      或四面停战无仗可打、后期冲刺过半时果断宣布毁约，并利用 24 小时预告期与停战到期前 2 天，
//!      提前将突袭营贴边陈兵，约满当即扑城；同时对即将到期或遭拒续约的强邻提前设防防偷家。
//!    - **精准挖墙脚、趁乱招降与削藩收权（`Cmd::Woo` / `Cmd::Reassign`）**：持续追踪各势力近 10 天
//!      份额变动与税率，一旦敌方势衰崩盘立刻零成本抢挖其手下带兵将领；平时专挑高税高怨气且我军压境
//!      的敌方下属重金策反，并第一时间招降正遭围攻的独立小军阀；收编来的低税富县趁对方无兵或低怨气
//!      时每日改派转 100% 直辖，加速统一军权。
//!    - **声东击西·分线拉扯**：进攻多县强敌时，刻意在距主攻点 32 格以上的另一翼开辟第二突袭，
//!      扯散守军防线，一翼遇重防则接敌前零损闪避、另一翼趁虚破城。
//!
//! 修订：Antigravity CLI（agy）· Gemini（2027-01-02）
use super::*;
use crate::pact::{MAX_ALLIES, RENEW_DAYS};
use std::collections::{BTreeMap, BTreeSet};

/// 出击门槛：兼顾节奏与胜率，保证总兵力达标而不空等。
const FIT_MEN: f64 = 6.5;
const FIT_FOOD: f64 = 0.48;
const FIT_ORG: f64 = 0.45;
/// 单次 think 最多发起几个新的远距离寻路目标（参谋部每回合上限为 4）。
const MAX_NEW_ROUTES: usize = 3;
/// 信用门槛（与公共规则一致：低于 50 别人不停战，低于 70 不结盟）。
const TRUST_TRUCE: f64 = 50.0;
const TRUST_ALLY: f64 = 70.0;

#[derive(Clone, Default, Serialize, Deserialize)]
struct TownIntel {
    last_owner: u16,
    /// 最近一次观测到易手的天数；< 0 表示未观测到易手。
    flipped_day: f64,
    /// 近期持续处于 contested 状态的小时数（按 v.day 增量累计）。
    contested_hours: f64,
    last_contested_day: f64,
    /// 最近看到敌军在该县附近的满员连数及时间。
    seen_foes: f64,
    seen_foes_day: f64,
    /// 避战冷却截止天数。
    avoid_until: f64,
    /// 夜间部署因“城外有敌军”被拒时记录的隐形敌情截止天数。
    hidden_threat_until: f64,
    /// 我方县最近一次触发警报的时间与威胁强度（覆盖黑夜视野收缩）。
    alarm_until: f64,
    alarm_threat: f64,
    /// 首次见到的税率，用于推测敌方是否加税导致下属怨气上升。
    #[serde(default)]
    base_law: u8,
}

#[derive(Clone, Serialize, Deserialize)]
struct Strike {
    started_day: f64,
    /// 首次逼近目标城 12 格以内的天数（用来判断真正攻城时长，不把行军算成僵持）。
    engaged_day: Option<f64>,
    launched: bool,
    bats: Vec<u16>,
    need: f64,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Gemini {
    inited: bool,
    intel: Vec<TownIntel>,
    strikes: BTreeMap<usize, Strike>,
    /// 起用时被拒绝的在野军阀（曾被我方打垮不肯来）。
    rejected_lords: BTreeSet<u16>,
    /// 上一次执行 think 的天数（用于按真实时间累计 contested_hours，不靠调用次数）。
    #[serde(default)]
    last_think_day: f64,
    /// 上一次记录各势力份额快照的整数天。
    #[serde(default)]
    last_hist_day: i32,
    /// 各首领最近 11 天的公开份额记录：(天, share)，用于识别正在崩盘/走下坡的对手。
    #[serde(default)]
    share_hist: BTreeMap<u16, Vec<(i32, f64)>>,
    /// 各首领最近一次丢县的天数。
    #[serde(default)]
    lord_lost_day: BTreeMap<u16, f64>,
    /// 上一次在 think 中主动策反/招降的天数。
    #[serde(default)]
    last_woo_day: f64,
    /// 已宣布毁约或计划趁到期突袭的停战对象（用于临期陈兵）。
    #[serde(default)]
    staging_foe: Option<u16>,
    /// 近期刚撕毁过约的邻国冷却（防刚毁约又重新签约反复掉信用）。
    #[serde(default)]
    recently_denounced: BTreeMap<u16, f64>,
}

/// 单回合预计算的公开/视野快照。
struct Snapshot {
    foes_16: Vec<f64>,
    foes_22: Vec<f64>,
    /// 各县 24 格内可见的县主正规军连数。
    vis_reg_24: Vec<f64>,
    /// 各县剥离外围援军估量后的基础守军（保安团 + 侦察记忆）。
    base_guard: Vec<f64>,
    /// 按公开 rumour 推算的各县外围可赶到援军（未现身部分）。
    unseen_relief: Vec<f64>,
    allies_16: Vec<f64>,
    /// 主力正在外出的敌方首领（正在别处插旗，或有正规军在离己方城 18 格外活动）。
    busy_owners: BTreeSet<u16>,
    /// 正在交战或被插旗的各县列表（用于判断敌方是否多线被拖住）。
    hot_towns_of: BTreeMap<u16, Vec<usize>>,
    /// 即将到期或已毁约的危险邻国（用于提前在对应边界设防）。
    imminent_threats: BTreeSet<u16>,
    front_dist: Vec<i32>,
    ours_dist: Vec<i32>,
    /// 每个我方县到最近“高价值敌县（worth>=0.014）”的距离。
    rich_front_dist: Vec<i32>,
}

impl Gemini {
    /// 我方总兵力粗估（自己可调营 + 同势力盟营）。
    fn my_force(v: &View) -> f64 {
        let own: f64 = v.bats.iter().map(|b| b.men).sum();
        let allies: f64 = v.allies.iter().map(|a| a.men).sum();
        own + allies + (v.away as f64) * 8.0
    }

    /// 敌方军力估算：结合 rumour（昨夜真实连数 ±30%）与地盘份额。
    fn foe_force(v: &View, k: u16) -> f64 {
        let l = &v.lords[k as usize];
        if l.rumour > 0.0 {
            l.rumour
        } else {
            (l.towns as f64) * 5.0
        }
    }

    /// 敌方首领 `k` 是否处于近 10 天崩盘状态（份额跌去近半）。
    fn is_collapsing(&self, v: &View, k: u16) -> bool {
        let now = v.lords[k as usize].share;
        let Some(hist) = self.share_hist.get(&k) else {
            return false;
        };
        let peak = hist.iter().map(|&(_, s)| s).fold(0.0_f64, f64::max);
        peak >= 0.03 && now < peak * 0.54
    }

    /// 敌方首领 `k` 是否近期刚丢城（3 天内）。
    fn recently_hurt(&self, v: &View, k: u16) -> bool {
        self.lord_lost_day
            .get(&k)
            .is_some_and(|&d| v.day - d <= 3.5)
    }

    fn build_snapshot(&self, v: &View) -> Snapshot {
        let n = v.towns.len();
        let mut foes_16 = vec![0.0; n];
        let mut foes_22 = vec![0.0; n];
        let mut vis_reg_24 = vec![0.0; n];
        let mut allies_16 = vec![0.0; n];
        let mut busy_owners = BTreeSet::new();
        let mut hot_towns_of: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
        let mut front_dist = vec![999; n];
        let mut ours_dist = vec![999; n];
        let mut rich_front_dist = vec![999; n];

        for (i, t) in v.towns.iter().enumerate() {
            if let Some((flagger, _)) = t.flag {
                if flagger != v.head {
                    busy_owners.insert(flagger);
                }
                hot_towns_of.entry(t.owner).or_default().push(i);
            } else if t.contested {
                hot_towns_of.entry(t.owner).or_default().push(i);
            }
        }

        for f in &v.foes {
            for (i, t) in v.towns.iter().enumerate() {
                let d = hex_distance(f.at, t.at);
                if d <= 24 {
                    if !f.militia && f.who == t.owner {
                        vis_reg_24[i] += f.men;
                    }
                    if d <= 22 {
                        foes_22[i] += f.men;
                        if d <= 16 {
                            foes_16[i] += f.men;
                        }
                    }
                }
            }
            if !f.militia {
                let homes = &v.seats[f.who as usize];
                if !homes.is_empty()
                    && homes.iter().all(|&i| hex_distance(f.at, v.towns[i].at) > 18)
                {
                    busy_owners.insert(f.who);
                }
            }
        }

        // 用公开信息反算 Common::relief，将 t.guard 拆分为基础守军 + 未现身援军
        let mut edge = vec![false; n];
        let mut edges_of = vec![0usize; v.lords.len()];
        for i in 0..n {
            let o = v.towns[i].owner;
            if v.nigh[i].iter().any(|&j| v.towns[j as usize].owner != o) {
                edge[i] = true;
                edges_of[o as usize] += 1;
            }
        }
        let mut base_guard = vec![0.0; n];
        let mut unseen_relief = vec![0.0; n];
        for i in 0..n {
            let t = &v.towns[i];
            if t.owner == v.head {
                base_guard[i] = t.guard;
                continue;
            }
            let o = t.owner as usize;
            let near = std::iter::once(i)
                .chain(v.nigh[i].iter().map(|&j| j as usize))
                .filter(|&j| edge[j] && v.towns[j].owner as usize == o)
                .count();
            let raw_relief =
                v.lords[o].rumour * (near as f64 / edges_of[o].max(1) as f64).min(1.0);
            let added = (raw_relief - vis_reg_24[i]).max(0.0);
            unseen_relief[i] = added;
            base_guard[i] = (t.guard - added).max(0.0);
        }

        for a in &v.allies {
            for (i, t) in v.towns.iter().enumerate() {
                if hex_distance(a.at, t.at) <= 16 {
                    allies_16[i] += a.men;
                }
            }
        }

        // 即将到期或已宣布毁约的邻国（提前算作前线，防停战一到期就被强邻偷空核心）
        let mut imminent_threats = BTreeSet::new();
        let my_share = v.share(v.head);
        let my_men = Self::my_force(v);
        let mut tie_keys: Vec<u16> = v.ties.keys().copied().collect();
        tie_keys.sort_unstable();
        for k in tie_keys {
            let tie = v.ties[&k];
            let dangerous =
                v.share(k) >= my_share * 0.50 || Self::foe_force(v, k) >= my_men * 0.70;
            if tie.broken || (tie.left <= 3 && (v.cold.contains(&k) || dangerous)) {
                imminent_threats.insert(k);
            }
        }

        let mut our_towns = Vec::new();
        let mut foe_towns = Vec::new();
        let mut rich_foes = Vec::new();
        for i in 0..n {
            if v.ours(i) {
                our_towns.push(i);
            } else if v.foe(i) || imminent_threats.contains(&v.towns[i].owner) {
                foe_towns.push(i);
                if v.towns[i].worth >= 0.014 {
                    rich_foes.push(i);
                }
            }
        }
        for (i, t) in v.towns.iter().enumerate() {
            if !v.ours(i) {
                front_dist[i] = 0;
            } else if !foe_towns.is_empty() {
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
            vis_reg_24,
            base_guard,
            unseen_relief,
            allies_16,
            busy_owners,
            hot_towns_of,
            imminent_threats,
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
                    let full_m = militia_size(t.men) as f64;
                    TownIntel {
                        last_owner: t.owner,
                        flipped_day: if snap.base_guard[i] < full_m - 0.5 {
                            v.day - 1.5
                        } else {
                            -1.0
                        },
                        contested_hours: 0.0,
                        last_contested_day: -10.0,
                        seen_foes: 0.0,
                        seen_foes_day: -10.0,
                        avoid_until: -1.0,
                        hidden_threat_until: -1.0,
                        alarm_until: -1.0,
                        alarm_threat: 0.0,
                        base_law: t.law,
                    }
                })
                .collect();
            self.last_think_day = v.day;
            self.last_hist_day = -1;
            self.last_woo_day = -1.0;
            self.inited = true;
        }

        let dt_hours = ((v.day - self.last_think_day) * 24.0).clamp(0.5, 12.0);
        self.last_think_day = v.day;

        // 每天记录一次各首领份额（公开信息），识别崩盘势力
        let today = v.day.floor() as i32;
        if today > self.last_hist_day {
            self.last_hist_day = today;
            for (k, l) in v.lords.iter().enumerate() {
                if !l.out && l.up.is_none() && l.share > 0.0 {
                    let entry = self.share_hist.entry(k as u16).or_default();
                    entry.push((today, l.share));
                    if entry.len() > 11 {
                        entry.remove(0);
                    }
                }
            }
            self.share_hist
                .retain(|&k, _| (k as usize) < v.lords.len() && !v.lords[k as usize].out);
        }

        // 若陈兵对象已解除停战或下野，清除标记；清理过期毁约冷却
        if let Some(sf) = self.staging_foe {
            if !v.ties.contains_key(&sf) || v.lords[sf as usize].out {
                self.staging_foe = None;
            }
        }
        self.recently_denounced.retain(|_, &mut until| until > v.day);

        for (cmd, why) in v.refused {
            match cmd {
                Cmd::Send(_, col, row) if why.contains("走不到") => {
                    let p = offset_to_axial(*col, *row);
                    if let Some(i) = v.towns.iter().position(|t| t.at == p) {
                        self.intel[i].avoid_until = self.intel[i].avoid_until.max(v.day + 18.0);
                        self.strikes.remove(&i);
                    }
                }
                Cmd::Deploy(i, _) | Cmd::Battery(i, _) if why.contains("有敌军") && *i < n => {
                    self.intel[*i].hidden_threat_until = v.day + 0.25;
                }
                Cmd::Appoint(_, _, Some(who), _) => {
                    self.rejected_lords.insert(*who);
                }
                _ => {}
            }
        }

        for (i, t) in v.towns.iter().enumerate() {
            let info = &mut self.intel[i];
            if info.base_law == 0 {
                info.base_law = t.law;
            }
            if t.owner != info.last_owner {
                let old_owner = info.last_owner;
                self.lord_lost_day.insert(old_owner, v.day);
                info.last_owner = t.owner;
                info.flipped_day = v.day;
                info.contested_hours = 0.0;
                info.base_law = t.law;
                if info.avoid_until < v.day + 10.0 {
                    info.avoid_until = -1.0;
                }
            }
            if t.contested {
                info.contested_hours = (info.contested_hours + dt_hours).min(72.0);
                info.last_contested_day = v.day;
            } else if v.day - info.last_contested_day > 0.25 {
                info.contested_hours = (info.contested_hours - 0.12 * dt_hours).max(0.0);
            }
            if snap.foes_16[i] > 0.0 {
                info.seen_foes = snap.foes_16[i];
                info.seen_foes_day = v.day;
            }
            if v.ours(i) {
                let vis = snap.foes_22[i];
                let full_m = militia_size(t.men) as f64;
                let real_threat = t.flag.is_some()
                    || t.contested
                    || info.hidden_threat_until > v.day
                    || vis > 4.5
                    || (vis > 2.2 && t.guard < full_m * 0.8);
                if real_threat {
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

    /// 推算单县独立军阀在家的嫡系营数（用于首日~前 10 天 rumour 尚未更新时防盲撞）。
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

    /// 走廊净空检测：从 `from` 前往目标县 `to` 的直线走廊上，是否横亘着其他有守军的敌县或停战堵路县？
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
            // 盟友县可以借道，不算挡路；敌县和停战县（有兵站格进不去）算潜在障碍
            if v.ties.get(&tk.owner).is_some_and(|tie| tie.ally) {
                continue;
            }
            if snap.base_guard[k] < 4.0 && snap.foes_16[k] < 4.0 {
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
    fn assess_target(
        &self,
        v: &View,
        snap: &Snapshot,
        i: usize,
        total_bats: usize,
    ) -> (f64, f64, f64, bool) {
        let t = &v.towns[i];
        let info = &self.intel[i];
        let vis = snap.foes_16[i];
        let vis_reg = snap.vis_reg_24[i];
        let base_g = snap.base_guard[i];
        let full_m = militia_size(t.men) as f64;
        let age = v.day - info.seen_foes_day;
        let mem_foes = if age < 1.8 {
            info.seen_foes * (1.0 - 0.30 * age).max(0.0)
        } else {
            0.0
        };

        let owner_power = &v.lords[t.owner as usize];
        let owner_busy = snap.busy_owners.contains(&t.owner);
        // 敌方是否正在别处（距本县 >=30 格）被围攻或激战
        let pinned_elsewhere = snap.hot_towns_of.get(&t.owner).is_some_and(|list| {
            list.iter()
                .any(|&j| j != i && hex_distance(t.at, v.towns[j].at) >= 30)
        });
        let hurt_owner = self.recently_hurt(v, t.owner) || self.is_collapsing(v, t.owner);

        // 未现身外围援军折减系数：主力外出/多线受敌时折减以便趁虚快吃，平时留足安全余量防以少打多
        let relief_factor = if owner_power.towns <= 1 {
            if owner_busy { 0.30 } else { 0.90 }
        } else if pinned_elsewhere && vis_reg < 0.5 {
            0.34
        } else if owner_busy {
            0.40
        } else if hurt_owner {
            0.48
        } else if owner_power.towns >= 5 {
            0.52
        } else {
            0.68
        };
        let eff_relief = snap.unseen_relief[i] * relief_factor;

        let mut opp_mult = 1.0;
        let mut allow_solo = false;
        let mut est_def;

        if let Some((flagger, prog)) = t.flag {
            if flagger != v.head {
                // 别家正在插旗：原保安团已清零，只剩插旗方部队，速派兵反杀抢城
                est_def = if vis > 0.0 {
                    vis
                } else {
                    11.0_f64.max(mem_foes)
                };
                opp_mult *= if prog > 0.50 { 1.95 } else { 1.45 };
            } else {
                est_def = vis.max(base_g);
            }
        } else if base_g < (full_m * 0.55).min(6.0) && !t.contested && info.flipped_day >= 0.0 {
            // 刚易手的低防县：尤其高价值富城易手后是全场最大肥肉！
            let since_flip = v.day - info.flipped_day;
            if since_flip < 0.70 && !owner_busy && !pinned_elsewhere {
                est_def = (base_g + 10.0 + eff_relief * 0.45).max(vis).max(mem_foes);
                opp_mult *= if t.worth >= 0.020 { 2.25 } else { 1.55 };
            } else if since_flip < 1.5 && !owner_busy && !pinned_elsewhere {
                est_def = (base_g + 5.5 + eff_relief * 0.55).max(vis).max(mem_foes);
                opp_mult *= if t.worth >= 0.020 { 2.95 } else { 2.30 };
            } else {
                // 已过主力逗留期或原主正忙：极品空壳！
                est_def = (base_g + 1.5 + eff_relief * 0.65).max(vis).max(mem_foes);
                opp_mult *= if base_g < 3.0 {
                    if t.worth >= 0.020 { 3.60 } else { 2.85 }
                } else {
                    2.25
                };
                if base_g < 2.2
                    && est_def <= 5.2
                    && vis < 2.0
                    && mem_foes < 2.5
                    && total_bats >= 3
                    && since_flip >= 1.2
                    && (owner_power.rumour == 0.0 || owner_busy || pinned_elsewhere)
                {
                    allow_solo = true;
                }
            }
        } else if t.contested {
            if info.contested_hours >= 9.0 {
                est_def = (base_g * 0.65 + 5.5 + eff_relief * 0.40)
                    .max(vis)
                    .max(mem_foes);
                opp_mult *= 1.90;
            } else {
                est_def = (base_g + 8.5 + eff_relief * 0.45).max(vis).max(mem_foes);
                opp_mult *= 0.85;
            }
        } else if info.contested_hours >= 8.0 && v.day - info.last_contested_day <= 2.5 {
            // 刚打完恶战、守军残血：趁残收割！
            let worn = (base_g - 3.0).max(base_g.min(6.5));
            est_def = (worn + vis_reg + eff_relief * 0.65).max(vis).max(mem_foes);
            opp_mult *= 1.85;
        } else {
            est_def = (base_g + vis_reg + eff_relief).max(vis).max(mem_foes);
        }

        // 趁火打劫加成：主力外出、多线受敌、刚丢城/崩盘
        if owner_busy {
            opp_mult *= 1.38;
        }
        if pinned_elsewhere {
            opp_mult *= 1.45;
        }
        if hurt_owner {
            opp_mult *= 1.30;
        }

        // 单县独立军阀识别：利用 rumour == 0 与人力/工业产出精确区分纯保安团软县和囤兵硬骨头
        if owner_power.towns == 1 && !owner_busy && !t.contested && t.flag.is_none() {
            let home_bats = Self::est_home_bats(v, t);
            let zero_reg = owner_power.rumour == 0.0 && vis_reg < 0.5;
            if zero_reg && home_bats < 0.5 {
                // 确认零嫡系纯保安团软柿子！小县（<=6 连）可健康单营速吃抢节奏！
                est_def = base_g.max(vis).max(mem_foes);
                opp_mult *= 1.65;
                if est_def <= 6.0 && vis < 5.0 && mem_foes < 5.0 {
                    allow_solo = true;
                }
            } else if zero_reg && home_bats < 1.5 && v.day <= 9.0 {
                // 当天刚可能攒出一营，保守估半营防硬撞
                est_def = est_def.max(base_g + 5.5);
                opp_mult *= 1.05;
            } else if owner_power.rumour >= 16.0 || (v.day <= 11.0 && home_bats >= 1.5) {
                // 囤了双营的乌龟：攒够三营再啃
                est_def = est_def.max(base_g + 13.5);
                opp_mult *= 0.65;
            } else if owner_power.rumour > 0.0 {
                opp_mult *= 0.80;
            }
        } else if owner_power.towns >= 3 && base_g < full_m * 0.85 {
            opp_mult *= 1.38;
        }

        let ally_help = snap.allies_16[i] * 0.75;

        let raw_need = if allow_solo {
            (est_def * 1.48).max(8.2)
        } else if est_def <= 8.5 {
            15.2
        } else if est_def <= 13.0 {
            (est_def * 1.34).max(16.0)
        } else if est_def <= 19.0 {
            (est_def * 1.28).max(18.5)
        } else {
            (est_def * 1.24).max(26.5)
        };
        let min_cap = if allow_solo { 8.0 } else { 15.0 };
        let need = (raw_need - ally_help).max(min_cap);

        (est_def, need, opp_mult, allow_solo)
    }

    /// 检查我方势力内是否还有能收下属的空位（避免发出必被拒的 Woo 命令）。
    fn has_sub_room(v: &View) -> bool {
        (0..v.lords.len() as u16).any(|k| {
            let l = &v.lords[k as usize];
            !l.out && l.head == v.head && l.subs < l.most
        })
    }

    /// 狡诈招数之三：精准策反高怨气/崩盘下属，以及趁火立即招降受攻独立小军阀。
    fn maybe_woo(&mut self, v: &View, snap: &Snapshot, spent_ind: f64, out: &mut Vec<Cmd>) {
        if !v.is_head() || v.day - self.last_woo_day < 0.24 || !Self::has_sub_room(v) {
            return;
        }
        self.last_woo_day = v.day;
        let my_share = v.share(v.me);
        let my_trust = v.lords[v.me as usize].trust;
        let mut avail_ind = (v.industry - spent_ind).max(0.0);
        let reserve = COST_IND + self.larder_needed(v, snap);
        let mut spare = (avail_ind - reserve).max(0.0);
        let mut sent_targets: BTreeSet<u16> = BTreeSet::new();

        // A. 趁敌方势衰崩盘，零成本抢挖其手下带兵将领（`falling` 时不看怨气直接倒戈）
        let mut collapse_poach: Vec<(f64, u16)> = Vec::new();
        for k in 0..v.lords.len() as u16 {
            let l = &v.lords[k as usize];
            if l.out || l.up.is_none() || l.head == v.head || l.settled || l.holds == 0 {
                continue;
            }
            if v.closed.contains(&k) {
                continue;
            }
            let boss = l.head;
            if my_share <= v.share(boss) || !self.is_collapsing(v, boss) {
                continue;
            }
            if v.gap(v.me, boss) <= 100 {
                let held_worth: f64 = v.held_by(k).iter().map(|&i| v.towns[i].worth).sum();
                collapse_poach.push((held_worth + 0.01 * l.holds as f64, k));
            }
        }
        collapse_poach.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, k) in collapse_poach.into_iter().take(2) {
            out.push(Cmd::Woo(k, 0.0, None));
            sent_targets.insert(k);
        }

        // B. 平时专挖高税/加税/被我军压境的敌方大将（比共用 court 更积极，愿意开 2 营重金拿满 +10 分）
        let mut poach_cands: Vec<(f64, u16, f64)> = Vec::new();
        for k in 0..v.lords.len() as u16 {
            if sent_targets.contains(&k) || v.closed.contains(&k) {
                continue;
            }
            let l = &v.lords[k as usize];
            if l.out || l.up.is_none() || l.head == v.head || l.settled || l.holds == 0 {
                continue;
            }
            let boss = l.head;
            if v.gap(v.me, boss) > 100 {
                continue;
            }
            let own = v.held_by(k);
            if own.is_empty() {
                continue;
            }
            let avg_rate = v.rate(k);
            let raised_tax = own
                .iter()
                .any(|&i| self.intel[i].base_law > 0 && v.towns[i].law > self.intel[i].base_law);
            let our_pressure: f64 = v
                .bats
                .iter()
                .filter(|b| own.iter().any(|&i| hex_distance(b.at, v.towns[i].at) <= 95))
                .map(|b| b.men)
                .sum();
            let boss_hurt = self.recently_hurt(v, boss) || snap.hot_towns_of.contains_key(&boss);
            // 只挑真可能挖动的：高税（怨气攒得快）、被加过税、或上级正挨打且我军在附近撑腰
            if avg_rate < 32.0 && !raised_tax && !(boss_hurt && our_pressure >= 12.0) {
                continue;
            }
            let held_worth: f64 = own.iter().map(|&i| v.towns[i].worth).sum();
            let score = (avg_rate + if raised_tax { 25.0 } else { 0.0 }
                + if boss_hurt { 20.0 } else { 0.0 }
                + our_pressure.min(30.0))
                * (0.5 + held_worth * 20.0);
            let want_gift = if spare >= 2.0 * COST_IND && (avg_rate >= 45.0 || held_worth >= 0.025)
            {
                2.0 * COST_IND
            } else if spare >= COST_IND {
                COST_IND
            } else {
                0.0
            };
            poach_cands.push((score, k, want_gift));
        }
        poach_cands.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        if let Some(&(_, k, gift)) = poach_cands.first() {
            if avail_ind >= gift {
                out.push(Cmd::Woo(k, gift, None));
                sent_targets.insert(k);
                avail_ind -= gift;
                spare = (spare - gift).max(0.0);
            }
        }

        // C. 趁火即时招降正在挨打的独立小军阀（不等每天一次的 court，趁别人插旗前一口吞下）
        let mut quick_woo: Vec<(f64, u16, f64)> = Vec::new();
        for k in 0..v.lords.len() as u16 {
            if k == v.me || sent_targets.contains(&k) || v.closed.contains(&k) {
                continue;
            }
            let l = &v.lords[k as usize];
            if l.out || l.up.is_some() || l.share <= 0.0 || l.share >= 0.08 {
                continue;
            }
            if my_share < 2.5 * l.share {
                continue;
            }
            let gap = v.gap(v.me, k);
            if gap > 80 {
                continue;
            }
            let pressed = v.seats[k as usize].iter().any(|&i| {
                v.towns[i].flag.is_some()
                    || v.towns[i].contested
                    || !v.going(i).is_empty()
                    || snap.foes_16[i] > snap.base_guard[i] * 0.5
            });
            if !pressed {
                continue;
            }
            // 按公开账估算最低必成礼金
            let ratio_score = 10.0 * (my_share / l.share.max(1e-4)).log2().clamp(-2.0, 4.0)
                - 300.0 * l.share
                - (100.0 - my_trust) * 0.2
                + 20.0
                - (l.rumour * 0.4).min(8.0);
            let max_step = (spare / COST_IND).floor().clamp(0.0, 2.0) as i32;
            let gift = (0..=max_step)
                .map(|n| n as f64 * COST_IND)
                .find(|&g| {
                    my_share >= 32.0 * l.share
                        || ratio_score + (5.0 * g / COST_IND).min(10.0) >= 45.0
                });
            if let Some(g) = gift {
                quick_woo.push((l.share / (gap as f64 + 35.0), k, g));
            }
        }
        quick_woo.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, k, g) in quick_woo.into_iter().take(2) {
            if g <= avail_ind {
                out.push(Cmd::Woo(k, g, None));
                avail_ind -= g;
            }
        }
    }

    /// 狡诈招数之二：择机毁约背刺（`Cmd::Denounce`），打破停战困局或趁停战邻家空虚反手吞并。
    fn maybe_denounce(
        &mut self,
        v: &View,
        snap: &Snapshot,
        all_fit: &[&Bat],
        idle_fit: &[&Bat],
        out: &mut Vec<Cmd>,
    ) {
        if !v.is_head() || v.day < 10.0 || v.ties.is_empty() {
            return;
        }
        // 同时只背刺一家，且自家不被压着打
        if v.ties.values().any(|t| t.broken) || !v.pressed_by().is_empty() {
            return;
        }
        let total_fit_men: f64 = all_fit.iter().map(|b| b.men).sum();
        let idle_fit_men: f64 = idle_fit.iter().map(|b| b.men).sum();
        if all_fit.len() < 2 || total_fit_men < 16.5 {
            return;
        }

        let my_share = v.share(v.me);
        let my_trust = v.lords[v.me as usize].trust;
        let my_force = Self::my_force(v);

        let around = v.next_to(v.me);
        let mut tie_keys: Vec<u16> = v.ties.keys().copied().collect();
        tie_keys.sort_unstable();

        // 若正挨着一个明显更强的敌对大霸主，不要随便撕毁侧翼停战给自己树双线强敌
        let big_hostile = around
            .iter()
            .copied()
            .filter(|&x| !v.ties.contains_key(&x))
            .map(|x| v.share(x))
            .fold(0.0_f64, f64::max);
        if big_hostile >= my_share * 1.15 && my_share < 0.34 {
            return;
        }

        let has_hostile_target = (0..v.towns.len()).any(|i| {
            v.foe(i)
                && snap.ours_dist[i] <= FAR
                && self.intel[i].avoid_until <= v.day
                && idle_fit.iter().any(|b| Self::safe_hop(v, b, i).is_some())
        });

        let mut best: Option<(f64, u16)> = None;
        for k in tie_keys {
            let tie = v.ties[&k];
            // 剩 1~2 天自然到期，不必白白花 30 信用；留到到期直接动手
            if tie.broken || tie.left <= 2 || !around.contains(&k) {
                continue;
            }
            let his_share = v.share(k);
            let his_force = Self::foe_force(v, k);

            // 若是盟友，仅在收官冲刺（我方占优）或彻底无敌可打时才背刺
            if tie.ally
                && !(my_share >= 0.34 && my_share >= his_share * 1.15)
                && has_hostile_target
            {
                continue;
            }

            // 找对方最肥且靠得近的边境县
            let mut soft_rich = 0.0_f64;
            let mut near_all_men = 0.0_f64;
            let mut near_idle_men = 0.0_f64;
            let mut best_border_worth = 0.0_f64;
            for &i in &v.seats[k as usize] {
                if snap.ours_dist[i] > 75 {
                    continue;
                }
                let t = &v.towns[i];
                let local_all: f64 = all_fit
                    .iter()
                    .filter(|b| {
                        hex_distance(b.at, t.at) <= 90 && Self::safe_hop(v, b, i).is_some()
                    })
                    .map(|b| b.men)
                    .sum();
                let local_idle: f64 = idle_fit
                    .iter()
                    .filter(|b| {
                        hex_distance(b.at, t.at) <= 90 && Self::safe_hop(v, b, i).is_some()
                    })
                    .map(|b| b.men)
                    .sum();
                near_all_men = near_all_men.max(local_all);
                near_idle_men = near_idle_men.max(local_idle);
                best_border_worth = best_border_worth.max(t.worth);
                let full_m = militia_size(t.men) as f64;
                if snap.base_guard[i] < (full_m * 0.70).min(7.5) || t.contested || t.flag.is_some()
                {
                    soft_rich = soft_rich.max(t.worth);
                }
            }
            if near_all_men < 16.0 || best_border_worth <= 0.0 {
                continue;
            }

            let exposed = snap.busy_owners.contains(&k)
                || snap.hot_towns_of.contains_key(&k)
                || self.recently_hurt(v, k)
                || self.is_collapsing(v, k)
                || soft_rich >= 0.014;
            let outgun = my_force >= his_force * 1.08 || near_all_men >= his_force * 0.85;
            let can_pivot = near_idle_men >= 15.0 || (self.strikes.len() <= 1 && near_all_men >= 17.0);

            let mut score = 0.0;
            // 情况 1：趁火打劫 / 袭虚背刺（对方正忙、被第三家围攻或边城空虚，且我方信用充裕）
            if !tie.ally && exposed && outgun && can_pivot && my_trust >= 70.0 {
                score = 80.0
                    + best_border_worth * 1200.0
                    + soft_rich * 1500.0
                    + if snap.hot_towns_of.contains_key(&k) { 35.0 } else { 0.0 }
                    + if self.is_collapsing(v, k) { 45.0 } else { 0.0 };
            }
            // 情况 2：无仗可打防闲置（四面停战被困，主动撕约破局）
            else if !has_hostile_target
                && idle_fit_men >= 16.0
                && (outgun || my_share >= his_share * 0.95)
                && my_trust >= if my_share >= 0.25 { 35.0 } else { 52.0 }
            {
                score = 60.0 + best_border_worth * 1000.0 + if tie.ally { -20.0 } else { 10.0 };
            }
            // 情况 3：冲刺 50% 直辖收官破约
            else if my_share >= 0.34
                && my_share >= his_share * 1.18
                && outgun
                && can_pivot
                && my_trust >= 35.0
            {
                score = 95.0 + best_border_worth * 1500.0;
            }
            // 情况 4：养肥反超背刺（当初稳住的邻国如今已被我方大幅反超、信用 >=80 毁约后仍能谈停战）
            else if !tie.ally
                && tie.left >= 4
                && my_trust >= 80.0
                && my_share >= his_share * 1.45
                && my_force >= his_force * 1.35
                && best_border_worth >= 0.014
                && can_pivot
            {
                score = 72.0 + best_border_worth * 1100.0;
            }

            if score > 0.0 {
                let better = match best {
                    None => true,
                    Some((bs, bk)) => score > bs || (score == bs && k < bk),
                };
                if better {
                    best = Some((score, k));
                }
            }
        }

        if let Some((_, k)) = best {
            out.push(Cmd::Denounce(k));
            self.staging_foe = Some(k);
            self.recently_denounced.insert(k, v.day + 15.0);
        }
    }

    /// 找出需要“临期陈兵”的停战/毁约目标县（在约满前提前把闲置精锐压到对方软肋对面）。
    fn pick_staging_camp(&self, v: &View, snap: &Snapshot) -> Option<usize> {
        let mut target_lord = self.staging_foe;
        if target_lord.is_none() {
            let my_share = v.share(v.head);
            let my_force = Self::my_force(v);
            let mut tie_keys: Vec<u16> = v.ties.keys().copied().collect();
            tie_keys.sort_unstable();
            for k in tie_keys {
                let tie = v.ties[&k];
                // 已毁约，或剩 <= 2 天到期且我方强于对方（打算到期立刻动手）
                if tie.broken
                    || (!tie.ally
                        && tie.left <= 2
                        && (my_share >= v.share(k) * 0.95 || my_force >= Self::foe_force(v, k)))
                {
                    target_lord = Some(k);
                    break;
                }
            }
        }
        let k = target_lord?;
        // 挑对方靠我方最近、最肥软的边境县
        let enemy_town = v.seats[k as usize]
            .iter()
            .copied()
            .filter(|&i| snap.ours_dist[i] <= 75)
            .max_by(|&a, &b| {
                let sa = v.towns[a].worth * 100.0 / (snap.base_guard[a] + 4.0);
                let sb = v.towns[b].worth * 100.0 / (snap.base_guard[b] + 4.0);
                sa.total_cmp(&sb).then(b.cmp(&a))
            })?;
        // 挑离该目标最近的我方安全县作为出发阵地
        let goal = v.towns[enemy_town].at;
        v.seats[v.head as usize]
            .iter()
            .copied()
            .filter(|&c| {
                !v.towns[c].contested && v.towns[c].flag.is_none() && snap.foes_16[c] < 2.0
            })
            .min_by_key(|&c| (hex_distance(v.towns[c].at, goal), c))
    }

    fn govern_smart(&self, v: &View, busy_bats: &BTreeSet<u16>) -> (Vec<Cmd>, Option<u16>) {
        let mut out = Vec::new();
        let mut given_bat = None;
        let mut holds_of: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
        for (i, t) in v.towns.iter().enumerate() {
            if t.taxed {
                holds_of.entry(t.lord).or_default().push(i);
            }
        }
        let family: Vec<u16> = (0..v.lords.len() as u16)
            .filter(|&k| !v.lords[k as usize].out && v.lords[k as usize].head == v.head)
            .collect();

        let idle: Vec<usize> = (0..v.towns.len())
            .filter(|&i| v.ours(i) && !v.towns[i].taxed && v.towns[i].prize.is_none())
            .collect();
        if idle.is_empty() {
            // 削藩收权：把收编来的低税（1%～99%）富县改派成 100% 直辖（每天最多换 1 县），
            // 优先收无兵下属（反不了）或低怨气下属的县，加速直辖冲过 50% 胜线！
            if v.is_head() && v.can_reassign {
                let sprint = v.lords[v.me as usize].share >= 0.46
                    && v.lords[v.me as usize].direct < WIN_DIRECT;
                let most = v.most_sites();
                let mut targets: Vec<(u8, f64, usize, u16)> = Vec::new();
                for (i, t) in v.towns.iter().enumerate() {
                    if !v.ours(i) || !t.taxed || t.law >= FULL || t.lord == v.me || t.prize.is_some()
                    {
                        continue;
                    }
                    let holder = &v.lords[t.lord as usize];
                    if holder.out {
                        continue;
                    }
                    let bats = holder.bats.unwrap_or(1);
                    let grudge = holder.grudge.unwrap_or(50.0);
                    let safe = bats == 0 || grudge <= 28.0 || sprint;
                    if !safe {
                        continue;
                    }
                    let prio_tier = if bats == 0 { 0u8 } else { 1u8 };
                    targets.push((prio_tier, t.worth * (100.0 - t.law as f64), i, t.lord));
                }
                targets.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2)));
                for (_, _, i, old_lord) in targets {
                    let receiver = family
                        .iter()
                        .copied()
                        .filter(|&k| k != old_lord && v.lords[k as usize].holds < most)
                        .min_by_key(|&k| {
                            let far = holds_of
                                .get(&k)
                                .into_iter()
                                .flatten()
                                .map(|&j| hex_distance(v.towns[j].at, v.towns[i].at))
                                .min()
                                .unwrap_or(999);
                            (k != v.me, far, k)
                        });
                    if let Some(to) = receiver {
                        out.push(Cmd::Reassign(i, to, FULL));
                        break;
                    }
                }
            }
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

        let pick_appoint_who = || -> Option<Option<u16>> {
            if v.can_promote {
                Some(None)
            } else {
                (0..v.lords.len() as u16)
                    .find(|&k| {
                        v.lords[k as usize].out
                            && !v.lords[k as usize].human
                            && !v.lords[k as usize].sulky
                            && !self.rejected_lords.contains(&k)
                    })
                    .map(Some)
            }
        };

        if v.is_head() {
            if me_info.holds < v.most_sites() {
                return (v.fill(idle, &family), given_bat);
            }
            if me_info.subs < me_info.most && v.bats.len() >= 4 && !my_towns.is_empty() {
                let poorest = *my_towns
                    .iter()
                    .min_by(|&&a, &&b| v.towns[a].ind.total_cmp(&v.towns[b].ind).then(a.cmp(&b)))
                    .unwrap();
                if v.towns[best_idle].ind > v.towns[poorest].ind * 1.35 {
                    if let (Some(bat_id), Some(who)) =
                        (pick_appoint_bat(poorest), pick_appoint_who())
                    {
                        out.push(Cmd::Appoint(poorest, bat_id, who, FULL));
                        given_bat = Some(bat_id);
                        return (out, given_bat);
                    }
                }
            }
            out = v.fill(idle.clone(), &family);
            if !out.is_empty() {
                return (out, given_bat);
            }
        }

        let room: usize = family
            .iter()
            .map(|&k| v.most_sites() - v.lords[k as usize].holds.min(v.most_sites()))
            .sum();
        if idle.len() > room
            && me_info.holds >= v.most_sites()
            && me_info.subs < me_info.most
            && v.bats.len() >= 3
            && !my_towns.is_empty()
        {
            let poorest = *my_towns
                .iter()
                .min_by(|&&a, &&b| v.towns[a].ind.total_cmp(&v.towns[b].ind).then(a.cmp(&b)))
                .unwrap();
            if let (Some(bat_id), Some(who)) = (pick_appoint_bat(poorest), pick_appoint_who()) {
                out.push(Cmd::Appoint(
                    poorest,
                    bat_id,
                    who,
                    if v.is_head() {
                        FULL
                    } else {
                        v.towns[poorest].law
                    },
                ));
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
            if b.food < 0.55 {
                hungry += 1;
            }
        }
        let idle = n - active;
        let base = active as f64 * 190.0 + idle as f64 * 60.0 + hungry as f64 * 150.0;
        let by_fed = v.fed * 0.52;
        let raw = base.max(by_fed) - v.income[0] * 0.35;
        let floor = if n < 2 { 80.0 } else { 85.0 * n as f64 };
        raw.clamp(floor, 280.0 * n as f64)
    }

    /// 积极征兵（单回合最多连征 3 营）+ 工业富余/人力偏紧时主动造炮营，返回本回合预计消耗的工业。
    fn maybe_deploy(&self, v: &View, snap: &Snapshot, out: &mut Vec<Cmd>) -> f64 {
        let mut cur_bats = v.bats.len() + v.away;
        if cur_bats >= v.quota {
            return 0.0;
        }
        let mut rem_ind = v.industry;
        let mut spent = 0.0;
        let larder = self.larder_needed(v, snap);
        let [bat_men, bat_ind] = price(BATTERY);
        let mut gun_bats = v.bats.iter().filter(|b| b.guns > 1).count();
        let mut corps_load = v.corps.clone();
        // 模拟本回合连续征兵消耗掉的各县人力，防止发出被拒命令
        let mut pools: Vec<f64> = v.towns.iter().map(|t| t.pool.max(0.0)).collect();

        let my_towns: Vec<usize> = v
            .mine()
            .into_iter()
            .filter(|&i| {
                self.intel[i].hidden_threat_until <= v.day
                    && v.foes_near(v.towns[i].at, DEPLOY_CLEAR) == 0.0
            })
            .collect();
        if my_towns.is_empty() {
            return 0.0;
        }

        let pick_corps = |corps_load: &mut Vec<usize>, town_at: Axial| -> Option<u16> {
            let mut room: Vec<u16> = (0..corps_load.len() as u16)
                .filter(|&c| corps_load[c as usize] < CORPS_SIZE)
                .collect();
            room.sort_by_key(|&c| {
                (
                    v.bats
                        .iter()
                        .filter(|b| b.corps == c)
                        .map(|b| hex_distance(b.at, town_at))
                        .min()
                        .unwrap_or(500),
                    c,
                )
            });
            if let Some(&c) = room.first() {
                corps_load[c as usize] += 1;
                Some(c)
            } else {
                corps_load.push(1);
                None
            }
        };

        for _ in 0..3 {
            if cur_bats >= v.quota {
                break;
            }
            let keep = larder + (cur_bats.saturating_sub(v.bats.len() + v.away)) as f64 * 140.0;
            if rem_ind < COST_IND + keep {
                break;
            }
            let mut candidates: Vec<(i32, usize, bool)> = Vec::new();
            for &i in &my_towns {
                let t = &v.towns[i];
                let avail_men: f64 = v
                    .towns
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.owner == v.head && hex_distance(x.at, t.at) <= LEVY)
                    .map(|(j, _)| pools[j])
                    .sum();
                let want_battery = cur_bats >= 2
                    && (gun_bats + 1) * 3 <= cur_bats + 1
                    && rem_ind >= bat_ind + keep
                    && (avail_men < COST_MEN || rem_ind >= bat_ind + keep + 1200.0);
                let use_battery = if want_battery && avail_men >= bat_men {
                    true
                } else if avail_men >= COST_MEN {
                    false
                } else {
                    continue;
                };
                let mut score = (snap.front_dist[i] + snap.rich_front_dist[i]) / 2;
                let full_m = militia_size(t.men) as f64;
                if t.guard < full_m * 0.55 && snap.front_dist[i] <= 65 {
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
                candidates.push((score, i, use_battery));
            }
            candidates.sort_by_key(|&(sc, i, _)| (sc, i));
            let Some(&(_, i, use_battery)) = candidates.first() else {
                break;
            };
            let (need_men, need_ind) = if use_battery {
                (bat_men, bat_ind)
            } else {
                (COST_MEN, COST_IND)
            };
            let t_at = v.towns[i].at;
            // 按引擎抽人顺序（近的先出）扣减模拟人力池
            let mut levy_list: Vec<(i32, usize)> = v
                .towns
                .iter()
                .enumerate()
                .filter(|(_, x)| x.owner == v.head && hex_distance(x.at, t_at) <= LEVY)
                .map(|(j, x)| (hex_distance(x.at, t_at), j))
                .collect();
            levy_list.sort_unstable();
            let mut left_men = need_men;
            for (_, j) in levy_list {
                let take = pools[j].min(left_men);
                pools[j] -= take;
                left_men -= take;
                if left_men <= 1e-6 {
                    break;
                }
            }
            rem_ind -= need_ind;
            spent += need_ind;
            cur_bats += 1;
            let corps = pick_corps(&mut corps_load, t_at);
            if use_battery {
                gun_bats += 1;
                out.push(Cmd::Battery(i, corps));
            } else {
                out.push(Cmd::Deploy(i, corps));
            }
        }
        spent
    }

    fn safe_hop(v: &View, b: &Bat, to: usize) -> Option<usize> {
        let step = v.hop(b, to)?;
        (hex_distance(b.at, v.towns[step].at) <= FAR - 2).then_some(step)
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
            if !v.foe(i) || exclude.contains(&i) || snap.ours_dist[i] > FAR {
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

            // 声东击西加成：若已在打这个多县强敌的另一处（距本城 >=32 格），开第二翼拉扯其守军！
            if v.lords[t.owner as usize].towns >= 3
                && self.strikes.keys().any(|&s| {
                    v.towns[s].owner == t.owner && hex_distance(v.towns[s].at, t.at) >= 32
                })
            {
                opp_mult *= 1.32;
            }

            let mut candidates: Vec<(i32, &Bat, bool)> = fit
                .iter()
                .copied()
                .filter_map(|b| {
                    if allow_solo && b.men < 8.0 {
                        return None;
                    }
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
            if allow_solo && max_d > 50 {
                continue;
            }
            if !direct_any && max_d > FAR + 30 {
                continue;
            }
            if snap.ours_dist[i] <= 42 {
                opp_mult *= 1.28;
            } else if snap.ours_dist[i] > SUPPLY_RANGE {
                opp_mult *= 0.65;
            }

            let held_bonus = if t.held > 0.0 {
                (t.held / 3500.0).min(2.0)
            } else {
                0.0
            };
            let men_bonus = (t.men / 120.0).min(2.5) * 0.45;
            let value = t.worth.max(0.001).powf(1.22) * 240.0 + men_bonus + held_bonus;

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
        staging_camp: Option<usize>,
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
        let mut fragile: Vec<(f64, usize)> = safe_towns
            .iter()
            .copied()
            .filter(|&k| {
                let full_m = militia_size(v.towns[k].men) as f64;
                v.towns[k].guard < (full_m * 0.65).min(6.5) && snap.front_dist[k] <= 65
            })
            .map(|k| {
                let prio = v.towns[k].worth.powf(1.2)
                    * 200.0
                    * (7.5 - v.towns[k].guard).max(1.0)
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
        let mut staged_count = 0usize;

        for b in bats {
            let worn = b.men < 7.4 || b.food < 0.45 || b.org < 0.46 || b.routing > 0;

            if !worn {
                // 优先把 2~3 个健康闲营提前陈兵到毁约/即将到期停战的出发阵地！
                if let Some(camp) = staging_camp {
                    if staged_count < 3 && hex_distance(v.towns[camp].at, b.at) <= FAR {
                        staged_count += 1;
                        if hex_distance(v.towns[camp].at, b.at) <= 6 {
                            if b.goal.is_some_and(|g| g != v.towns[camp].at) {
                                out.push(Cmd::Halt(vec![b.id]));
                            }
                            continue;
                        }
                        if let Some(step) = Self::safe_hop(v, b, camp) {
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
                        continue;
                    }
                }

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
    keeps!();

    /// 狡诈外交（答复）：稳强吃弱、合纵抗霸、拒绝给肥肉续命、冲刺期少签停战。
    fn treat(&self, v: &View, from: u16, ally: bool) -> Result<(), &'static str> {
        let (mine, his) = (v.share(v.me), v.share(from));
        if v.lords[from as usize].trust < if ally { TRUST_ALLY } else { TRUST_TRUCE } {
            return Err("信不过你");
        }
        let around = v.next_to(v.me);
        if !around.contains(&from) {
            return Err("隔得太远，没什么好谈");
        }
        // 刚被我方撕约翻脸的对手，短时间内绝不重签停战/结盟
        if self
            .recently_denounced
            .get(&from)
            .is_some_and(|&until| v.day < until)
        {
            return Err("刚撕破脸，没得谈");
        }
        let pressed = v.pressed_by();
        let my_force = Self::my_force(v);
        let his_force = Self::foe_force(v, from);

        if ally {
            if mine >= 0.36 {
                return Err("大势已定，不必结盟");
            }
            let his_side = v.next_to(from);
            let big = mine.max(his) * 1.15;
            let common = around.iter().any(|x| {
                *x != from
                    && his_side.contains(x)
                    && !v.ties.contains_key(x)
                    && (v.share(*x) >= big || v.share(*x) >= 0.14)
            });
            if !common {
                return Err("没有共同的大敌");
            }
            return if his < mine * 0.25 {
                Err("你帮不上忙")
            } else {
                Ok(())
            };
        }

        // 正打着他、又没被他打疼，不停战
        let hitting_him = v.bats.iter().any(|b| {
            b.goal.is_some_and(|p| {
                v.seats[from as usize]
                    .iter()
                    .any(|&i| v.towns[i].at == p)
            })
        });
        if hitting_him && !pressed.contains(&from) {
            return Err("正打在兴头上");
        }
        // 肥肉 / 纸老虎 / 正崩盘的对手，不停战！
        if !pressed.contains(&from) {
            if his < mine * 0.65 {
                return Err("你还不够格");
            }
            if self.is_collapsing(v, from) {
                return Err("趁你病要你命");
            }
            if his_force < my_force * 0.55 && his < mine * 1.15 {
                return Err("外强中干，留着吃");
            }
            if mine >= 0.34 && his < mine * 0.85 {
                return Err("快统一了，不停战");
            }
        }
        // 必须留至少一个能吃得下的敌对邻国，绝不把自己谈死
        let left: Vec<u16> = around
            .iter()
            .copied()
            .filter(|x| *x != from && !v.ties.contains_key(x))
            .collect();
        if left.is_empty() {
            return Err("别处没仗可打");
        }
        let has_prey = left
            .iter()
            .any(|&x| v.share(x) <= mine * 1.35 || Self::foe_force(v, x) <= my_force * 1.25);
        if !has_prey && !pressed.contains(&from) {
            return Err("别处啃不动");
        }
        if !pressed.contains(&from) && left.len() < around.len() / 2 {
            return Err("停战的已经够多了");
        }
        Ok(())
    }

    /// 狡诈外交（主动找谁谈）：优先找共同大敌的邻家结盟借道；稳住最强威胁腾出手吃弱邻；对已反超对象到期不续。
    fn parley(&self, v: &View) -> Vec<Cmd> {
        if !v.is_head() {
            return Vec::new();
        }
        let around = v.next_to(v.me);
        if around.is_empty() {
            return Vec::new();
        }
        let mine = v.share(v.me);
        let my_force = Self::my_force(v);
        let pressed = v.pressed_by();

        // 找全图/周边最强敌对大霸主
        let top_boss = around
            .iter()
            .copied()
            .filter(|&x| !v.ties.contains_key(&x))
            .max_by(|&a, &b| v.share(a).total_cmp(&v.share(b)).then(b.cmp(&a)));

        let open = |k: u16, ally: bool| {
            !v.cold.contains(&k)
                && !v.bids.iter().any(|&(from, _)| from == k)
                && !self
                    .recently_denounced
                    .get(&k)
                    .is_some_and(|&until| v.day < until)
                && match v.ties.get(&k) {
                    None => true,
                    Some(t) => {
                        if t.broken {
                            return false;
                        }
                        if ally && !t.ally {
                            return true;
                        }
                        if t.ally == ally && t.left <= RENEW_DAYS {
                            // 算准到期不续：已经反超对方且没被他压着打，就自然到期反手吞！
                            let stronger = mine >= v.share(k) * 1.12
                                && my_force >= Self::foe_force(v, k) * 1.05;
                            let endgame = mine >= 0.30;
                            !(stronger || endgame) || pressed.contains(&k)
                        } else {
                            false
                        }
                    }
                }
        };

        // 1. 合纵抗霸：若有大霸主，优先找同挨着他的邻家结盟（可借道夹击）
        let ally = if mine < 0.36 {
            let boss_big = top_boss.is_some_and(|b| v.share(b) >= mine * 1.15 || v.share(b) >= 0.14);
            if boss_big {
                let boss = top_boss.unwrap();
                let boss_side = v.next_to(boss);
                around
                    .iter()
                    .copied()
                    .filter(|&k| {
                        k != boss
                            && boss_side.contains(&k)
                            && open(k, true)
                            && self.treat(v, k, true).is_ok()
                            && ((v.lords[k as usize].allies < MAX_ALLIES
                                && v.lords[v.me as usize].allies < MAX_ALLIES)
                                || v.ties.get(&k).is_some_and(|t| t.ally))
                    })
                    .max_by(|&a, &b| v.share(a).total_cmp(&v.share(b)).then(b.cmp(&a)))
            } else {
                None
            }
        } else {
            None
        };

        // 2. 稳强吃弱：只和强邻或正在打我的谈停战，把弱邻留着一口吃掉
        let truce = around
            .iter()
            .copied()
            .filter(|&k| Some(k) != ally && open(k, false) && self.treat(v, k, false).is_ok())
            // 对方太大看不上我（共用规则 PREY=0.6，免得白白被拒）
            .filter(|&k| mine >= 0.6 * v.share(k) || pressed.contains(&k))
            // 优先稳住正打我的，或军力/体量最危险的强邻
            .max_by(|&a, &b| {
                pressed
                    .contains(&a)
                    .cmp(&pressed.contains(&b))
                    .then(Self::foe_force(v, a).total_cmp(&Self::foe_force(v, b)))
                    .then(v.share(a).total_cmp(&v.share(b)))
                    .then(b.cmp(&a))
            });

        ally.map(|k| Cmd::Parley(k, true))
            .into_iter()
            .chain(truce.map(|k| Cmd::Parley(k, false)))
            .collect()
    }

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
        // 2. 积极征兵与炮营编组
        let spent_ind = self.maybe_deploy(v, &snap, &mut out);
        // 3. 精准策反高怨气/崩盘下属与趁火招降
        self.maybe_woo(v, &snap, spent_ind, &mut out);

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

        // 4. 紧急防抄家（22 格预警 + 夜间警报记忆，核心大城遭重兵围攻时从更远抽援并可放弃低价值攻城）
        let mut alarms: Vec<(f64, usize, bool)> = Vec::new();
        for (i, t) in v.towns.iter().enumerate() {
            if !v.ours(i) {
                continue;
            }
            let vis = snap.foes_22[i];
            let full_m = militia_size(t.men) as f64;
            let urgent_flag = t.flag.is_some();
            let in_fight = t.contested;
            let hidden = self.intel[i].hidden_threat_until > v.day;
            let sticky = self.intel[i].alarm_until > v.day;
            let militia_can_hold = !urgent_flag
                && !hidden
                && !sticky
                && t.guard >= full_m * 0.85
                && vis > 0.0
                && vis <= t.guard * 0.65;
            if urgent_flag || in_fight || hidden || sticky || (vis > 2.8 && !militia_can_hold) {
                let mut prio = t.worth.powf(1.2) * 200.0;
                if t.recruiter == v.me {
                    prio *= 2.5;
                }
                let eff_threat = vis.max(self.intel[i].alarm_threat);
                let existential = (urgent_flag && t.recruiter == v.me && t.worth >= 0.012)
                    || (t.worth >= 0.020 && (in_fight || eff_threat >= 12.0));
                if urgent_flag {
                    prio *= 3.2;
                } else if t.guard < full_m * 0.55 {
                    prio *= 2.0;
                }
                alarms.push((prio, i, existential));
            }
        }
        alarms.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));

        for (_, i, existential) in alarms {
            let t = &v.towns[i];
            let max_range = if existential {
                FAR
            } else if t.recruiter == v.me || t.worth >= 0.020 {
                95
            } else {
                65
            };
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
                .max(if t.flag.is_some() || t.worth >= 0.020 { 7.5 } else { 4.5 });

            let gather = |allow_committed: bool| -> Vec<&Bat> {
                let mut near: Vec<&Bat> = free_ids
                    .iter()
                    .filter(|id| allow_committed || !committed_bats.contains(id))
                    .filter_map(|id| bat_map.get(id).copied())
                    .filter(|b| {
                        b.men >= 3.5
                            && b.org >= 0.30
                            && hex_distance(b.at, t.at) <= max_range
                            && Self::safe_hop(v, b, i).is_some()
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
                let mut by_step: BTreeMap<usize, Vec<u16>> = BTreeMap::new();
                for id in send {
                    if let Some(step) = Self::safe_hop(v, bat_map[&id], i) {
                        if bat_map[&id].goal != Some(v.towns[step].at) {
                            by_step.entry(step).or_default().push(id);
                        }
                    }
                }
                for (step, ids) in by_step {
                    out.push(v.go(&ids, step));
                }
            }
        }

        // 5. 维护现有突袭任务：接敌前闪避硬仗，接敌后齐进齐退、不误杀胜局
        let mut to_remove = Vec::new();
        let strike_towns: Vec<usize> = self.strikes.keys().copied().collect();

        for town in strike_towns {
            if !v.foe(town) {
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
                !flagging_by_us && !in_melee && vis >= 8.0 && our_total < vis * 1.08;
            let lost_partner = !flagging_by_us
                && !in_melee
                && s.bats.len() < orig_len
                && our_total < s.need * 0.82;
            let hopeless_melee = !flagging_by_us
                && in_melee
                && ((vis >= 8.0 && our_total < vis * 0.82) || (vis >= 5.0 && our_men < 6.5));

            if pre_contact_ambush || lost_partner || hopeless_melee {
                let target_req = if vis >= 8.0 {
                    vis * 1.30
                } else {
                    s.need * 1.02
                };
                let mut reinforced = false;
                if vis <= 24.0 && !hopeless_melee {
                    let mut extra: Vec<&Bat> = free_ids
                        .iter()
                        .filter(|id| !s.bats.contains(id))
                        .filter_map(|id| bat_map.get(id).copied())
                        .filter(|b| {
                            b.men >= FIT_MEN
                                && b.food >= FIT_FOOD
                                && b.org >= FIT_ORG
                                && hex_distance(b.at, t.at) <= 48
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
                        self.intel[town].avoid_until = v.day + 4.5;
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

        // 6. 新占特大富城护城留守：刚打下 2.4%+ 富城且保安团极虚、敌人近在咫尺时，就地留 1 营防反偷！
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
            if let Some(&(_, k)) = rich_fragile.first() {
                if let Some(guard_bat) = free_ids
                    .iter()
                    .filter_map(|id| bat_map.get(id).copied())
                    .filter(|b| b.men >= 6.0 && hex_distance(b.at, v.towns[k].at) <= 14)
                    .min_by_key(|b| (hex_distance(b.at, v.towns[k].at), b.id))
                {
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

        // 保存开路前的全体可用精锐，供择机毁约评估
        let pre_strike_fit: Vec<&Bat> = free_ids
            .iter()
            .filter_map(|id| bat_map.get(id).copied())
            .filter(|b| {
                b.men >= FIT_MEN && b.food >= FIT_FOOD && b.org >= FIT_ORG && b.routing == 0
            })
            .collect();

        // 7. 动态多路突袭（随兵力扩至 3~8 路，减少大军闲置；留适度机动预备队）
        let max_strikes = (2 + total_bats / 4).clamp(3, 8);
        let has_front = (0..v.towns.len()).any(|i| v.ours(i) && snap.front_dist[i] <= 65);
        let reserve_count = if !snap.imminent_threats.is_empty() && total_bats >= 4 {
            (total_bats / 4).clamp(1, 2)
        } else if total_bats >= 6 && has_front {
            (total_bats / 5).min(2)
        } else {
            0
        };

        while self.strikes.len() < max_strikes {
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
                    if allow_solo && b.men < 8.0 {
                        return false;
                    }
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

            let target_men = if allow_solo { need * 1.05 } else { need * 1.12 };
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

        // 8. 择机毁约背刺（结合全体精锐与剩余闲营评估是否翻脸）
        let idle_fit: Vec<&Bat> = free_ids
            .iter()
            .filter_map(|id| bat_map.get(id).copied())
            .filter(|b| {
                b.men >= FIT_MEN && b.food >= FIT_FOOD && b.org >= FIT_ORG && b.routing == 0
            })
            .collect();
        self.maybe_denounce(v, &snap, &pre_strike_fit, &idle_fit, &mut out);

        // 9. 下达突袭协同与同步进军指令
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

                if max_d - min_d <= 12 || ready_men >= s.need {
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

        // 10. 其余营：伤残回家补满，健康优先临期陈兵或前出守卫薄弱新占县
        let staging_camp = self.pick_staging_camp(v, &snap);
        let rest_bats: Vec<&Bat> = free_ids.iter().map(|id| bat_map[id]).collect();
        self.rest_and_picket(v, &snap, &rest_bats, staging_camp, &mut route_budget, &mut out);

        out
    }
}
