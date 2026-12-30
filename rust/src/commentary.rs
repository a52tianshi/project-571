//! 复盘解说：把一局录像的逐帧画面（`WatchFrame`）读一遍，挑出关键时刻，写成一条条中文解说。
//!
//! 只用帧里本来就有的数据：各连的兵种、位置、兵力、组织度、溃退、补给，交战事件、战报日志、地图归属、胜负。
//! 不碰规则和 AI，同一份录像每次算出来都一样（只按顺序遍历，不依赖哈希表的遍历顺序）。
//!
//! 用法：`Commentator::new()`，逐帧 `push(&frame)`，最后 `finish()` 得到按时间排好的解说；
//! 或者手里已有全部帧时直接 `analyze(&frames)`。
//!
//! 挑的时刻（门槛都按时间窗口算，同类同方挨得近的合并，整局控制在 10–30 条左右）：
//! - 开战、第一次交火、双方炮兵都开火（炮战打响）；
//! - 炮兵折损过半、被打垮（“X 小时内从 20 门打到 5 门”）；
//! - 成批被围投降（包围圈）、大溃退、短时间内大量战损；
//! - 某一路（北翼 / 中路 / 南翼）战线被撕开（几小时内大片地盘易手）；
//! - 运输队接连被打掉、运输线被掐断；补给告急（大批连补给不足一半）；
//! - 大本营受威胁、被开进、被收复；
//! - 转折点（此后胜方兵力一直领先）与终局总结。
use crate::arena::WatchFrame;
use crate::engine::{axial_to_offset, battle_clock, battle_elapsed, hex_distance, offset_to_axial, tpl, Axial, Faction, UnitKind, SECONDS_PER_TICK};
use std::collections::{HashSet, VecDeque};

/// 一个战场小时有几个回合（一回合 225 秒 = 16 回合 / 小时）。
pub const TICKS_PER_HOUR: i32 = 3600 / SECONDS_PER_TICK;

/// 解说条目的分量。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Importance {
    /// 一般：交代背景
    Minor = 1,
    /// 重要：局部大事
    Major = 2,
    /// 关键：左右胜负
    Critical = 3,
}

impl Importance {
    pub fn label(self) -> &'static str {
        match self {
            Importance::Minor => "一般",
            Importance::Major => "重要",
            Importance::Critical => "关键",
        }
    }
    pub fn stars(self) -> &'static str {
        match self {
            Importance::Minor => "★",
            Importance::Major => "★★",
            Importance::Critical => "★★★",
        }
    }
}

/// 一条解说。
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// 回合数（点一下跳到这里）
    pub tick: i32,
    /// 战场时钟，如 `第1天 10:00`
    pub clock: String,
    pub importance: Importance,
    /// 类别（交火 / 炮战 / 包围 / 溃退 / 突破 / 运输 / 补给 / 大本营 / 转折 / 终局 …）
    pub tag: &'static str,
    /// 主角是哪一方（吃亏的一方或得手的一方，见各类说明；开战、终局等为空）
    pub side: Option<Faction>,
    pub text: String,
    /// 镜头对准的格子
    pub focus: Axial,
}

pub fn side_name(f: Faction) -> &'static str {
    if f == Faction::Blue { "蓝方" } else { "红方" }
}

fn si(f: Faction) -> usize {
    if f == Faction::Blue { 0 } else { 1 }
}

const SIDES: [Faction; 2] = [Faction::Blue, Faction::Red];

fn is_combat(k: UnitKind) -> bool {
    k != UnitKind::Transport
}

/// 偏移坐标文字 `(列,行)`，和战报日志一致。
pub fn hex_text(a: Axial) -> String {
    let (c, r) = axial_to_offset(a);
    format!("({c},{r})")
}

/// 几个回合是多久：不足 1 小时按分钟，否则按（四舍五入的）小时。
fn span_text(ticks: i32) -> String {
    let mins = ticks.max(0) * SECONDS_PER_TICK / 60;
    if mins < 60 { format!("{mins} 分钟") } else { format!("{} 小时", (mins + 30) / 60) }
}

/// 一堆格子的“代表格”：离重心最近的那个（并列取先出现的，保证确定）。
fn center_of(pts: &[Axial]) -> Option<Axial> {
    if pts.is_empty() {
        return None;
    }
    let n = pts.len() as f64;
    let (mq, mr) = (pts.iter().map(|p| p.q as f64).sum::<f64>() / n, pts.iter().map(|p| p.r as f64).sum::<f64>() / n);
    let c = Axial { q: mq.round() as i32, r: mr.round() as i32 };
    pts.iter().copied().min_by_key(|p| hex_distance(*p, c))
}

/// 一堆格子里“最密集”的那个：5 格内同伴最多的（并列取先出现的）。
fn densest(pts: &[Axial]) -> Option<Axial> {
    let mut best: Option<(usize, Axial)> = None;
    for &p in pts {
        let k = pts.iter().filter(|o| hex_distance(**o, p) <= 5).count();
        if best.is_none_or(|(b, _)| k > b) {
            best = Some((k, p));
        }
    }
    best.map(|b| b.1)
}

/// 地图分三路（按行）：北翼 / 中路 / 南翼。
const BANDS: usize = 3;
const BAND_NAMES: [&str; BANDS] = ["北翼", "中路", "南翼"];

fn band_of(row: i32, rows: i32) -> usize {
    (0..BANDS).find(|&b| row < band_rows(b, rows).1).unwrap_or(BANDS - 1)
}

/// 日志里第一个 `(列,行)`。
fn coord_in(line: &str) -> Option<Axial> {
    let mut rest = line;
    while let Some(i) = rest.find('(') {
        let after = &rest[i + 1..];
        if let Some(j) = after.find(')') {
            if let Some((a, b)) = after[..j].split_once(',') {
                if let (Ok(c), Ok(r)) = (a.trim().parse::<i32>(), b.trim().parse::<i32>()) {
                    return Some(offset_to_axial(c, r));
                }
            }
        }
        rest = after;
    }
    None
}

#[derive(Clone)]
struct Lite {
    faction: Faction,
    kind: UnitKind,
    pos: Axial,
}

#[derive(Default, Clone, Copy)]
struct Counts {
    combat: usize,
    art: usize,
    transports: usize,
    strength: f64,
}

/// 溃退潮：1 小时内新溃退的连数过门槛开始，回落到门槛一半以下为止；记最猛的那 1 小时。
struct RoutWave {
    start: i32,
    total: usize,
    /// 最猛那 1 小时从哪个回合开始、几个连
    peak_from: i32,
    peak: usize,
    peak_focus: Axial,
    /// 最多同时几个连在溃退
    concurrent: usize,
}

/// 一路战线被撕开：从窗口里的最低点算起，跟到不再扩大为止。
struct Breach {
    trig: i32,
    base_tick: i32,
    base_ctrl: Vec<u8>,
    base: usize,
    peak: usize,
    peak_tick: i32,
    focus: Axial,
    tiles: usize,
}

fn band_rows(b: usize, rows: i32) -> (i32, i32) {
    ((b as i32 * rows) / BANDS as i32, ((b as i32 + 1) * rows) / BANDS as i32)
}

/// 这一路里从 `old` 到 `now` 变成 `side` 的格子的代表格。
fn gained_center(old: &[u8], now: &[u8], cols: i32, r0: i32, r1: i32, side: Faction) -> Option<Axial> {
    let mine = if side == Faction::Blue { b'b' } else { b'r' };
    let mut pts = Vec::new();
    for r in r0..r1 {
        for c in 0..cols {
            let i = (r * cols + c) as usize;
            if old.get(i) != Some(&mine) && now.get(i) == Some(&mine) {
                pts.push(offset_to_axial(c, r));
            }
        }
    }
    center_of(&pts)
}

/// 一串挨得近（间隔不超过 1 小时）的被围投降。
struct Pocket {
    first: i32,
    last: i32,
    at: Vec<Axial>,
}

/// 逐帧喂进来，最后 `finish()` 出解说。
pub struct Commentator {
    campaign: Option<&'static crate::campaign::Campaign>,
    raw: Vec<Entry>,
    frames: usize,
    cols: i32,
    rows: i32,
    hq: [Axial; 2],
    names: [String; 2],
    init: Option<[Counts; 2]>,
    first_tick: i32,
    prev: Vec<(String, Lite)>,
    log_head: Option<String>,
    // 交火
    contact_tick: Option<i32>,
    bombard_seen: [bool; 2],
    duel: bool,
    /// 最近的交战地点（转折点、终局的镜头用）
    last_action: Vec<(i32, Axial)>,
    // 炮兵
    art_first_loss: [Option<i32>; 2],
    art_last_loss: [Axial; 2],
    art_half: [bool; 2],
    art_crushed: [bool; 2],
    // 战损潮：最近 2 小时的战斗单位战损
    losses: [VecDeque<(i32, Axial)>; 2],
    loss_cool: [i32; 2],
    // 包围
    pocket: [Option<Pocket>; 2],
    // 溃退
    rout: [Option<RoutWave>; 2],
    /// 上一帧在溃退的连
    routing_prev: HashSet<String>,
    /// 最近 1 小时新溃退的连（回合、位置）
    new_routs: [VecDeque<(i32, Axial)>; 2],
    // 运输
    tr_losses: [VecDeque<(i32, Axial)>; 2],
    tr_cool: [i32; 2],
    tr_first: [bool; 2],
    tr_cut: [bool; 2],
    // 补给（0 正常 / 1 告急 / 2 崩溃）
    supply_level: [u8; 2],
    // 大本营：上次有敌军在 8 格内的回合；当前是否已报“受威胁”
    hq_near_tick: [i32; 2],
    hq_warned: [bool; 2],
    // 地盘：最近 3 小时的归属快照（回合、每格归属、每路双方格数）
    ctrl: VecDeque<(i32, Vec<u8>, [[usize; 2]; BANDS])>,
    breach: [[Option<Breach>; 2]; BANDS],
    band_cool: [[i32; 2]; BANDS],
    // 兵力曲线（转折点）
    series: Vec<(i32, [f64; 2])>,
    // 结尾
    last_tick: i32,
    winner: Option<Faction>,
    win_reason: String,
    lost: [i32; 2],
    end_counts: [Counts; 2],
}

impl Default for Commentator {
    fn default() -> Self {
        Self::new()
    }
}

const BREACH_WINDOW: i32 = 3 * TICKS_PER_HOUR;
const LOSS_WINDOW: i32 = 2 * TICKS_PER_HOUR;

impl Commentator {
    pub fn new() -> Commentator {
        Commentator {
            raw: Vec::new(),
            campaign: None,
            frames: 0,
            cols: 0,
            rows: 0,
            hq: [Axial::default(); 2],
            names: [String::new(), String::new()],
            init: None,
            first_tick: 0,
            prev: Vec::new(),
            log_head: None,
            contact_tick: None,
            bombard_seen: [false; 2],
            duel: false,
            last_action: Vec::new(),
            art_first_loss: [None; 2],
            art_last_loss: [Axial::default(); 2],
            art_half: [false; 2],
            art_crushed: [false; 2],
            losses: [VecDeque::new(), VecDeque::new()],
            loss_cool: [i32::MIN; 2],
            pocket: [None, None],
            rout: [None, None],
            routing_prev: HashSet::new(),
            new_routs: [VecDeque::new(), VecDeque::new()],
            tr_losses: [VecDeque::new(), VecDeque::new()],
            tr_cool: [i32::MIN; 2],
            tr_first: [false; 2],
            tr_cut: [false; 2],
            supply_level: [0; 2],
            hq_near_tick: [i32::MIN / 2; 2],
            hq_warned: [false; 2],
            ctrl: VecDeque::new(),
            breach: Default::default(),
            band_cool: [[i32::MIN; 2]; BANDS],
            series: Vec::new(),
            last_tick: 0,
            winner: None,
            win_reason: String::new(),
            lost: [0; 2],
            end_counts: [Counts::default(); 2],
        }
    }

    fn add(&mut self, tick: i32, importance: Importance, tag: &'static str, side: Option<Faction>, focus: Axial, text: String) {
        self.raw.push(Entry { tick, clock: battle_clock(tick), importance, tag, side, text, focus });
    }

    fn map_center(&self) -> Axial {
        offset_to_axial(self.cols / 2, self.rows / 2)
    }

    fn init(&self, f: Faction) -> Counts {
        self.init.map(|c| c[si(f)]).unwrap_or_default()
    }

    pub fn push(&mut self, f: &WatchFrame) {
        // 回合倒退 = 录像里重开了新局：从头算
        if self.frames > 0 && f.tick < self.last_tick {
            *self = Commentator::new();
        }
        self.frames += 1;
        let t = f.tick;
        self.last_tick = t;
        self.cols = f.cols;
        self.campaign = f.campaign();
        self.rows = f.rows;
        self.hq = [f.hq_blue, f.hq_red];
        self.names = [f.blue_name.clone(), f.red_name.clone()];
        self.winner = f.winner;
        self.win_reason = f.win_reason.clone();
        self.lost = [f.blue_lost, f.red_destroyed];

        // 本帧统计
        let mut counts = [Counts::default(); 2];
        for u in f.units.iter().filter(|u| u.strength > 0.0) {
            let c = &mut counts[si(u.faction)];
            match u.kind {
                UnitKind::Transport => c.transports += 1,
                k => {
                    c.combat += 1;
                    c.strength += u.strength;
                    if k == UnitKind::Artillery {
                        c.art += 1;
                    }
                }
            }
        }
        self.end_counts = counts;
        if self.init.is_none() {
            self.init = Some(counts);
            self.first_tick = t;
            let (b, r) = (counts[0], counts[1]);
            let text = format!(
                "开战：蓝方 {} 对 红方 {}。蓝方 {} 个战斗连（炮兵 {} 门）、运输队 {} 队；红方 {} 个战斗连（炮兵 {} 门）、运输队 {} 队。",
                f.blue_name, f.red_name, b.combat, b.art, b.transports, r.combat, r.art, r.transports
            );
            let c = self.map_center();
            self.add(t, Importance::Minor, "开战", None, c, text);
        }
        self.series.push((t, [counts[0].strength, counts[1].strength]));

        self.scan_events(f);
        let fresh = self.fresh_logs(f);
        self.scan_logs(t, &fresh);
        self.scan_removed(f, &counts);
        self.scan_artillery(t, &counts);
        self.scan_rout(f);
        self.scan_supply(f, &counts);
        self.scan_hq(f);
        self.scan_ctrl(f);
    }

    /// 本帧新出现的日志（每帧带最近若干条、新的在前），按时间顺序。
    fn fresh_logs(&mut self, f: &WatchFrame) -> Vec<String> {
        let fresh: Vec<String> = match self.log_head.as_ref().and_then(|h| f.logs.iter().position(|l| l == h)) {
            Some(k) => f.logs[..k].iter().rev().cloned().collect(),
            None => f.logs.iter().rev().cloned().collect(),
        };
        if let Some(h) = f.logs.first() {
            self.log_head = Some(h.clone());
        }
        fresh
    }

    fn scan_events(&mut self, f: &WatchFrame) {
        let t = f.tick;
        if let Some(e) = f.events.first() {
            if self.last_action.last().is_none_or(|a| a.0 != t) {
                self.last_action.push((t, e.at));
            }
        }
        if self.contact_tick.is_none() {
            if let Some(e) = f.events.first() {
                self.contact_tick = Some(t);
                let who = if e.summary.contains("【蓝方") {
                    Some(Faction::Blue)
                } else if e.summary.contains("【红方") {
                    Some(Faction::Red)
                } else {
                    None
                };
                let what = e.summary.split('】').nth(1).unwrap_or(&e.summary).split('，').next().unwrap_or("").trim().to_string();
                let text = match who {
                    Some(s) if !what.is_empty() => format!("第一次交火：{}率先开火（{what}），双方在 {} 一带接触。", side_name(s), hex_text(e.at)),
                    _ => format!("第一次交火：双方在 {} 一带接触。", hex_text(e.at)),
                };
                self.add(t, Importance::Major, "交火", who, e.at, text);
            }
        }
        if !self.duel {
            for e in &f.events {
                if e.summary.contains("炮击】") {
                    if e.summary.contains("【蓝方") {
                        self.bombard_seen[0] = true;
                    } else if e.summary.contains("【红方") {
                        self.bombard_seen[1] = true;
                    }
                    if self.bombard_seen == [true, true] {
                        self.duel = true;
                        self.add(t, Importance::Minor, "炮战", None, e.at, format!("炮战打响：双方炮兵都已开火，这一炮落在 {}。", hex_text(e.at)));
                        break;
                    }
                }
            }
        }
    }

    fn scan_logs(&mut self, t: i32, fresh: &[String]) {
        for line in fresh {
            // 被围投降（包围圈）
            if line.contains("投降】") && line.contains("被围投降") {
                let side = if line.contains("【蓝方投降】") { Faction::Blue } else { Faction::Red };
                let at = coord_in(line).unwrap_or(self.hq[si(side)]);
                let k = si(side);
                let close = self.pocket[k].as_ref().is_some_and(|p| t - p.last <= TICKS_PER_HOUR);
                if !close {
                    self.close_pocket(k);
                    self.pocket[k] = Some(Pocket { first: t, last: t, at: Vec::new() });
                }
                if let Some(p) = self.pocket[k].as_mut() {
                    p.last = t;
                    p.at.push(at);
                }
            } else if line.contains("【大本营告急】") {
                // “红方部队开进蓝方大本营，再守 6小时0分 即获胜！”
                let body = line.split("【大本营告急】").nth(1).unwrap_or("").trim().to_string();
                let attacker = if body.starts_with("蓝方") { Faction::Blue } else { Faction::Red };
                let victim = attacker.enemy();
                let at = self.hq[si(victim)];
                self.add(t, Importance::Critical, "大本营", Some(victim), at, format!("{}大本营失守：{body}", side_name(victim)));
            } else if let Some(tag) = ["补给点失守", "补给点夺回", "合围", "会师", "增援"].into_iter().find(|t| line.contains(&format!("【{t}】"))) {
                let body = line.split('】').next_back().unwrap_or("").trim().to_string();
                let at = coord_in(line).unwrap_or(self.hq[0]);
                let imp = if tag == "增援" || tag == "补给点夺回" { Importance::Major } else { Importance::Critical };
                self.add(t, imp, tag, None, at, format!("{body}。"));
            } else if line.contains("【大本营收复】") {
                let body = line.split("【大本营收复】").nth(1).unwrap_or("").trim().to_string();
                let owner = if body.starts_with("蓝方") { Faction::Blue } else { Faction::Red };
                let at = self.hq[si(owner)];
                self.add(t, Importance::Major, "大本营", Some(owner), at, format!("大本营收复：{body}"));
            }
        }
    }

    fn close_pocket(&mut self, k: usize) {
        let Some(p) = self.pocket[k].take() else { return };
        let side = SIDES[k];
        let n = p.at.len();
        let init = self.init(side).combat.max(1);
        if n < 3.max(init * 3 / 100) {
            return;
        }
        let at = densest(&p.at).unwrap_or(self.hq[k]);
        let imp = if n >= 10.max(init / 10) { Importance::Critical } else { Importance::Major };
        let when = if p.last > p.first { format!("{}内", span_text(p.last - p.first + 1)) } else { "同一时刻".to_string() };
        let text = format!("{}被围：{when}有 {n} 个连被围投降，最集中的一处在 {} 一带。", side_name(side), hex_text(at));
        self.add(p.first, imp, "包围", Some(side), at, text);
    }

    /// 比上一帧少了的单位（被歼灭或投降）。
    fn scan_removed(&mut self, f: &WatchFrame, counts: &[Counts; 2]) {
        let t = f.tick;
        let alive: HashSet<&str> = f.units.iter().filter(|u| u.strength > 0.0).map(|u| u.id.as_str()).collect();
        let mut gone: Vec<Lite> = Vec::new();
        for (id, u) in &self.prev {
            if !alive.contains(id.as_str()) {
                gone.push(u.clone());
            }
        }
        self.prev = f.units.iter().filter(|u| u.strength > 0.0).map(|u| (u.id.clone(), Lite { faction: u.faction, kind: u.kind, pos: u.pos })).collect();
        for g in gone {
            let k = si(g.faction);
            match g.kind {
                UnitKind::Transport => {
                    if !self.tr_first[k] {
                        self.tr_first[k] = true;
                        let text = format!("{}第一支运输队在 {} 被打掉，补给线开始吃紧。", side_name(g.faction), hex_text(g.pos));
                        self.add(t, Importance::Minor, "运输", Some(g.faction), g.pos, text);
                    }
                    self.tr_losses[k].push_back((t, g.pos));
                }
                kind => {
                    if kind == UnitKind::Artillery {
                        self.art_last_loss[k] = g.pos;
                        if self.art_first_loss[k].is_none() {
                            self.art_first_loss[k] = Some(t);
                        }
                    }
                    self.losses[k].push_back((t, g.pos));
                }
            }
        }
        for k in 0..2 {
            let side = SIDES[k];
            while self.losses[k].front().is_some_and(|x| x.0 <= t - LOSS_WINDOW) {
                self.losses[k].pop_front();
            }
            while self.tr_losses[k].front().is_some_and(|x| x.0 <= t - LOSS_WINDOW) {
                self.tr_losses[k].pop_front();
            }
            let init = self.init(side);
            // 战损潮：2 小时内折损 ≥ 开局战斗连的 8%（至少 6 个）
            let n = self.losses[k].len();
            if n >= 6.max(init.combat * 8 / 100) && t >= self.loss_cool[k] {
                let pts: Vec<Axial> = self.losses[k].iter().map(|x| x.1).collect();
                let at = densest(&pts).unwrap_or(self.hq[k]);
                let start = self.losses[k].front().map(|x| x.0).unwrap_or(t);
                let text = format!("{}损失惨重：{}内折损 {n} 个连（还剩 {} 个），伤亡最重的是 {} 一带。", side_name(side), span_text(t - start + 1), counts[k].combat, hex_text(at));
                self.add(start, Importance::Major, "战损", Some(side), at, text);
                self.loss_cool[k] = t + 4 * TICKS_PER_HOUR;
                self.losses[k].clear();
            }
            // 运输队接连被打掉
            let n = self.tr_losses[k].len();
            if n >= 3 && t >= self.tr_cool[k] {
                let pts: Vec<Axial> = self.tr_losses[k].iter().map(|x| x.1).collect();
                let at = densest(&pts).unwrap_or(self.hq[k]);
                let start = self.tr_losses[k].front().map(|x| x.0).unwrap_or(t);
                let text = format!("{}运输队接连被截：{}内损失 {n} 队（还剩 {} 队），多在 {} 附近遭袭。", side_name(side), span_text(t - start + 1), counts[k].transports, hex_text(at));
                self.add(start, Importance::Major, "运输", Some(side), at, text);
                self.tr_cool[k] = t + 4 * TICKS_PER_HOUR;
                self.tr_losses[k].clear();
            }
            // 运输线被掐断：运输队只剩开局的 30% 以下
            if !self.tr_cut[k] && init.transports >= 3 && counts[k].transports * 10 <= init.transports * 3 {
                self.tr_cut[k] = true;
                let text = format!("{}运输线被掐断：运输队从 {} 队打到只剩 {} 队，前线补给难以为继。", side_name(side), init.transports, counts[k].transports);
                let at = self.tr_losses[k].back().map(|x| x.1).unwrap_or(self.hq[k]);
                self.add(t, Importance::Critical, "运输", Some(side), at, text);
            }
        }
    }

    fn scan_artillery(&mut self, t: i32, counts: &[Counts; 2]) {
        for k in 0..2 {
            let side = SIDES[k];
            let a0 = self.init(side).art;
            if a0 < 4 {
                continue;
            }
            let now = counts[k].art;
            let enemy = counts[1 - k].art;
            let since = self.art_first_loss[k].unwrap_or(self.first_tick);
            let at = self.art_last_loss[k];
            if !self.art_crushed[k] && now * 4 <= a0 {
                self.art_crushed[k] = true;
                self.art_half[k] = true;
                let text = format!("{}炮兵被打垮：{}内从 {a0} 门打到 {now} 门（{}还有 {enemy} 门），炮战胜负已分。", side_name(side), span_text(t - since), side_name(side.enemy()));
                self.add(t, Importance::Critical, "炮战", Some(side), at, text);
            } else if !self.art_half[k] && now * 2 <= a0 {
                self.art_half[k] = true;
                let text = format!("{}炮兵折损过半：{}内从 {a0} 门打到 {now} 门（{}还有 {enemy} 门）。", side_name(side), span_text(t - since), side_name(side.enemy()));
                self.add(t, Importance::Major, "炮战", Some(side), at, text);
            }
        }
    }

    fn scan_rout(&mut self, f: &WatchFrame) {
        let t = f.tick;
        let now: HashSet<String> = f.units.iter().filter(|u| u.routing && is_combat(u.kind) && u.strength > 0.0).map(|u| u.id.clone()).collect();
        let mut fresh = [0usize; 2];
        for u in f.units.iter().filter(|u| u.routing && is_combat(u.kind) && u.strength > 0.0 && !self.routing_prev.contains(&u.id)) {
            self.new_routs[si(u.faction)].push_back((t, u.pos));
            fresh[si(u.faction)] += 1;
        }
        self.routing_prev = now;
        for k in 0..2 {
            let side = SIDES[k];
            while self.new_routs[k].front().is_some_and(|x| x.0 <= t - TICKS_PER_HOUR) {
                self.new_routs[k].pop_front();
            }
            let concurrent = f.units.iter().filter(|u| u.faction == side && u.routing && is_combat(u.kind) && u.strength > 0.0).count();
            let n = self.new_routs[k].len();
            let init = self.init(side).combat.max(1);
            let th = 5.max(init * 12 / 100);
            let window = || {
                let pts: Vec<Axial> = self.new_routs[k].iter().map(|x| x.1).collect();
                (self.new_routs[k].front().map(|x| x.0).unwrap_or(t), densest(&pts).unwrap_or(self.hq[k]))
            };
            match self.rout[k].as_ref() {
                None if n >= th => {
                    let (from, at) = window();
                    self.rout[k] = Some(RoutWave { start: from, total: n, peak_from: from, peak: n, peak_focus: at, concurrent });
                }
                Some(w) if n * 2 < th && t - w.start > TICKS_PER_HOUR => self.close_rout(k, t),
                Some(w) => {
                    let better = n > w.peak;
                    let (from, at) = window();
                    if let Some(w) = self.rout[k].as_mut() {
                        w.total += fresh[k];
                        w.concurrent = w.concurrent.max(concurrent);
                        if better {
                            w.peak = n;
                            w.peak_from = from;
                            w.peak_focus = at;
                        }
                    }
                }
                None => {}
            }
        }
    }

    fn close_rout(&mut self, k: usize, end: i32) {
        let Some(w) = self.rout[k].take() else { return };
        let side = SIDES[k];
        let init = self.init(side).combat.max(1);
        let imp = if w.peak * 100 >= init * 20 { Importance::Critical } else { Importance::Major };
        let text = format!(
            "{}大溃退：{}内先后 {} 个连组织度崩溃掉头溃退，最猛的 1 小时里就有 {} 个，最多同时 {} 个在跑，集中在 {} 一带。",
            side_name(side),
            span_text(end - w.start),
            w.total,
            w.peak,
            w.concurrent,
            hex_text(w.peak_focus)
        );
        self.add(w.peak_from, imp, "溃退", Some(side), w.peak_focus, text);
    }

    fn scan_supply(&mut self, f: &WatchFrame, counts: &[Counts; 2]) {
        let t = f.tick;
        for k in 0..2 {
            let side = SIDES[k];
            let low: Vec<Axial> = f.units.iter().filter(|u| u.faction == side && is_combat(u.kind) && u.strength > 0.0 && u.supply < tpl(u.kind).max_supply * 0.5).map(|u| u.pos).collect();
            let (n, total) = (low.len(), counts[k].combat.max(1));
            let pct = n * 100 / total;
            let at = || center_of(&low).unwrap_or(Axial::default());
            if self.supply_level[k] < 2 && n >= 5 && pct >= 50 {
                self.supply_level[k] = 2;
                let text = format!("{}补给全面崩溃：{n} 个连（{pct}%）补给不足一半，攻击大打折扣；运输队还剩 {} 队。", side_name(side), counts[k].transports);
                self.add(t, Importance::Critical, "补给", Some(side), at(), text);
            } else if self.supply_level[k] < 1 && n >= 5 && pct >= 25 {
                self.supply_level[k] = 1;
                let text = format!("{}补给告急：{n} 个连（{pct}%）补给不足一半，攻击开始打折；运输队还剩 {} 队。", side_name(side), counts[k].transports);
                self.add(t, Importance::Major, "补给", Some(side), at(), text);
            } else if self.supply_level[k] > 0 && pct < 10 {
                self.supply_level[k] = 0;
            }
        }
    }

    fn scan_hq(&mut self, f: &WatchFrame) {
        let t = f.tick;
        for k in 0..2 {
            let side = SIDES[k];
            let hq = self.hq[k];
            let near: Vec<Axial> = f.units.iter().filter(|u| u.faction != side && is_combat(u.kind) && u.strength > 0.0 && hex_distance(u.pos, hq) <= 4).map(|u| u.pos).collect();
            if f.units.iter().any(|u| u.faction != side && is_combat(u.kind) && hex_distance(u.pos, hq) <= 8) {
                self.hq_near_tick[k] = t;
            }
            if near.len() >= 2 && !self.hq_warned[k] {
                self.hq_warned[k] = true;
                let text = format!("{}大本营受威胁：{} {} 个连已逼近到 4 格以内。", side_name(side), side_name(side.enemy()), near.len());
                self.add(t, Importance::Major, "大本营", Some(side), hq, text);
            } else if self.hq_warned[k] && t - self.hq_near_tick[k] > 6 * TICKS_PER_HOUR {
                self.hq_warned[k] = false;
            }
        }
    }

    /// 战线被撕开：某一路几小时内大片地盘易手（交火之后才算，开局的前出不算）。
    /// 从窗口里的最低点算起净增 ≥ 这一路 10% 的格子就算撕开；之后只要还在涨就一直跟着，1 小时没再涨才收口出一条。
    fn scan_ctrl(&mut self, f: &WatchFrame) {
        let t = f.tick;
        let (cols, rows) = (f.cols, f.rows);
        let n = (cols * rows).max(0) as usize;
        let now = f.tile_ctrl.as_bytes();
        if n == 0 || now.len() != n {
            return;
        }
        let mut owned = [[0usize; 2]; BANDS];
        for r in 0..rows {
            let b = band_of(r, rows);
            for c in 0..cols {
                match now[(r * cols + c) as usize] {
                    b'b' => owned[b][0] += 1,
                    _ => owned[b][1] += 1,
                }
            }
        }
        while self.ctrl.front().is_some_and(|c| c.0 < t - BREACH_WINDOW) {
            self.ctrl.pop_front();
        }
        self.ctrl.push_back((t, now.to_vec(), owned));
        let Some(since) = self.contact_tick else { return };
        for b in 0..BANDS {
            let (r0, r1) = band_rows(b, rows);
            let tiles = ((r1 - r0) * cols).max(1) as usize;
            for k in 0..2 {
                let count = owned[b][k];
                if let Some(br) = self.breach[b][k].as_mut() {
                    if count > br.peak {
                        br.peak = count;
                        br.peak_tick = t;
                        br.focus = gained_center(&br.base_ctrl, now, cols, r0, r1, SIDES[k]).unwrap_or(br.focus);
                    } else if t - br.peak_tick > TICKS_PER_HOUR {
                        self.close_breach(b, k);
                    }
                    continue;
                }
                if t < self.band_cool[b][k] {
                    continue;
                }
                // 窗口里（交火之后）的最低点，取最晚的那次
                let mut low: Option<(usize, usize)> = None;
                for (i, s) in self.ctrl.iter().enumerate() {
                    if s.0 >= since && low.is_none_or(|(_, c)| s.2[b][k] <= c) {
                        low = Some((i, s.2[b][k]));
                    }
                }
                let Some((i, base)) = low else { continue };
                if count.saturating_sub(base) * 100 >= tiles * 10 {
                    let (base_tick, base_ctrl) = (self.ctrl[i].0, self.ctrl[i].1.clone());
                    let focus = gained_center(&base_ctrl, now, cols, r0, r1, SIDES[k]).unwrap_or(self.map_center());
                    self.breach[b][k] = Some(Breach { trig: t, base_tick, base_ctrl, base, peak: count, peak_tick: t, focus, tiles });
                }
            }
        }
    }

    fn close_breach(&mut self, b: usize, k: usize) {
        let Some(br) = self.breach[b][k].take() else { return };
        let side = SIDES[k];
        let (r0, r1) = band_rows(b, self.rows);
        let net = br.peak - br.base;
        let depth = net as f64 / (r1 - r0).max(1) as f64;
        let imp = if net * 100 >= br.tiles * 20 { Importance::Critical } else { Importance::Major };
        let text = format!(
            "{}在{}撕开战线：{}内净夺下 {net} 格，整路平均推进约 {:.0} 格，突破口在 {} 一带。",
            side_name(side),
            BAND_NAMES[b],
            span_text(br.peak_tick - br.base_tick),
            depth,
            hex_text(br.focus)
        );
        self.add(br.trig, imp, "突破", Some(side), br.focus, text);
        self.band_cool[b][k] = br.peak_tick + 4 * TICKS_PER_HOUR;
    }

    /// 收尾：补上还没结束的溃退 / 包围，算转折点与终局，合并、精简、按时间排好。
    pub fn finish(mut self) -> Vec<Entry> {
        if self.frames == 0 {
            return Vec::new();
        }
        let end = self.last_tick;
        for k in 0..2 {
            self.close_rout(k, end);
            self.close_pocket(k);
            for b in 0..BANDS {
                self.close_breach(b, k);
            }
        }
        self.turning_point();
        self.final_summary();
        let mut v = std::mem::take(&mut self.raw);
        // 先按时间排（同一回合按发现顺序），保证确定
        v.sort_by_key(|e| e.tick);
        let mut v = trim(merge(v), 30);
        if let Some(c) = self.campaign {
            for e in &mut v {
                e.text = c.local(&e.text);
                e.clock = c.local(&e.clock);
            }
        }
        v
    }

    fn action_near(&self, t: i32) -> Option<Axial> {
        self.last_action.iter().rev().find(|a| a.0 <= t).or(self.last_action.first()).map(|a| a.1)
    }

    /// 转折点：此后胜方（没分胜负就是兵力领先的一方）兵力一直领先，且领先至少拉开到开局兵力的 3%。
    fn turning_point(&mut self) {
        let Some(&(_, last)) = self.series.last() else { return };
        let lead = match self.winner {
            Some(w) => w,
            None if last[0] > last[1] => Faction::Blue,
            None if last[1] > last[0] => Faction::Red,
            None => return,
        };
        let k = si(lead);
        let diff = |s: &[f64; 2]| s[k] - s[1 - k];
        if diff(&last) <= 0.0 {
            return;
        }
        let init = self.init(lead).strength.max(1.0);
        let max_after = |from: usize| self.series[from..].iter().map(|x| diff(&x.1)).fold(f64::MIN, f64::max);
        // 最后一次“没领先”之后的那一帧
        let Some(i) = self.series.iter().rposition(|x| diff(&x.1) <= 0.0).map(|i| i + 1) else { return };
        if i >= self.series.len() || max_after(i) < init * 0.03 {
            return;
        }
        let (t, s) = self.series[i];
        let at = self.action_near(t).unwrap_or(self.map_center());
        let (me, other) = (s[k], s[1 - k]);
        let text = format!(
            "转折点：从这时起{}兵力反超并一直领先（{:.0} 对 {:.0}），到终局拉开到 {:.0} 对 {:.0}。",
            side_name(lead),
            me,
            other,
            last[k],
            last[1 - k]
        );
        self.add(t, Importance::Critical, "转折", Some(lead), at, text);
    }

    fn final_summary(&mut self) {
        let t = self.last_tick;
        let (b, r) = (self.end_counts[0], self.end_counts[1]);
        let (ib, ir) = (self.init(Faction::Blue), self.init(Faction::Red));
        let rest = format!(
            "历时 {}。蓝方（{}）战损 {} 个连，剩 {} 个战斗连、炮 {}/{} 门、运输队 {} 队；红方（{}）战损 {} 个连，剩 {} 个战斗连、炮 {}/{} 门、运输队 {} 队。",
            battle_elapsed(t - self.first_tick),
            self.names[0],
            self.lost[0],
            b.combat,
            b.art,
            ib.art,
            b.transports,
            self.names[1],
            self.lost[1],
            r.combat,
            r.art,
            ir.art,
            r.transports
        );
        let (head, at) = match self.winner {
            Some(w) => {
                let at = if self.win_reason.contains("大本营") { self.hq[si(w.enemy())] } else { self.action_near(t).unwrap_or(self.map_center()) };
                (format!("终局：{}胜——{}", side_name(w), self.win_reason), at)
            }
            None if !self.win_reason.is_empty() => (format!("终局：{}", self.win_reason), self.map_center()),
            None => ("录像结束：尚未分出胜负。".to_string(), self.action_near(t).unwrap_or(self.map_center())),
        };
        // 胜负说明末尾没有标点时补一个句号，免得和后面的“历时……”连在一起
        let head = if head.ends_with(['。', '！', '？', '.', '!']) { head } else { format!("{head}。") };
        self.add(t, Importance::Critical, "终局", self.winner, at, format!("{head}{rest}"));
    }
}

/// 同类同方、1 小时内的重复条目只留一条（分量高的；一样高留先出现的）。
/// 另外：同一方 2 小时内已有“包围”时，不再单列“战损”；“炮兵折半”和“被打垮”隔得近只留后者。
fn merge(v: Vec<Entry>) -> Vec<Entry> {
    let near = |a: &Entry, b: &Entry, w: i32| (a.tick - b.tick).abs() <= w && a.side == b.side;
    let mut keep = vec![true; v.len()];
    for i in 0..v.len() {
        for j in 0..v.len() {
            if i == j || !keep[i] || !keep[j] {
                continue;
            }
            let (a, b) = (&v[i], &v[j]);
            // 同类重复
            if a.tag == b.tag && near(a, b, TICKS_PER_HOUR) && a.tag != "终局" && a.tag != "开战" {
                let drop_i = b.importance > a.importance || (b.importance == a.importance && j < i);
                if drop_i {
                    keep[i] = false;
                }
                continue;
            }
            // 战损潮被包围盖住
            if a.tag == "战损" && b.tag == "包围" && near(a, b, 2 * TICKS_PER_HOUR) {
                keep[i] = false;
            }
            if a.tag == "炮战" && b.tag == "炮战" && a.importance < b.importance && near(a, b, 2 * TICKS_PER_HOUR) {
                keep[i] = false;
            }
        }
    }
    v.into_iter().zip(keep).filter(|(_, k)| *k).map(|(e, _)| e).collect()
}

/// 每类最多留几条（免得一种事铺满整个解说）。
const PER_TAG: usize = 5;

/// 精简：先让每类不超过 `PER_TAG` 条，再让总数不超过 `max` 条；都是先删“一般”、再删“重要”，同分量先删后面的。开战和终局总保留。
fn trim(mut v: Vec<Entry>, max: usize) -> Vec<Entry> {
    loop {
        let over = |tag: &str| v.iter().filter(|e| e.tag == tag).count() > PER_TAG;
        let victim = v
            .iter()
            .enumerate()
            .filter(|(_, e)| over(e.tag))
            .min_by_key(|(i, e)| (e.importance, std::cmp::Reverse(*i)))
            .map(|(i, _)| i);
        match victim {
            Some(i) => {
                v.remove(i);
            }
            None => break,
        }
    }
    while v.len() > max {
        let victim = v
            .iter()
            .enumerate()
            .filter(|(_, e)| e.tag != "开战" && e.tag != "终局")
            .min_by_key(|(i, e)| (e.importance, std::cmp::Reverse(*i)))
            .map(|(i, _)| i);
        match victim {
            Some(i) => {
                v.remove(i);
            }
            None => break,
        }
    }
    v
}

/// 一次分析全部帧。
pub fn analyze(frames: &[WatchFrame]) -> Vec<Entry> {
    let mut c = Commentator::new();
    for f in frames {
        c.push(f);
    }
    c.finish()
}

/// 解说写成 Markdown（战报里的“## 解说”一节）。
pub fn markdown(entries: &[Entry]) -> String {
    let mut s = String::from("## 解说\n\n");
    if entries.is_empty() {
        s.push_str("（录像太短，没有可解说的时刻）\n");
        return s;
    }
    for e in entries {
        s.push_str(&format!("- **[{}]** 第 {} 回合 · {} {}〔{}〕{}（镜头 {}）\n", e.clock, e.tick, e.importance.stars(), e.importance.label(), e.tag, e.text, hex_text(e.focus)));
    }
    s
}

/// 当前回合对应哪一条（最后一条 tick ≤ 当前回合的）。
pub fn current_index(entries: &[Entry], tick: i32) -> Option<usize> {
    entries.iter().rposition(|e| e.tick <= tick)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::{EventView, WatchUnit};

    fn unit(id: &str, f: Faction, kind: UnitKind, col: i32, row: i32) -> WatchUnit {
        WatchUnit {
            id: id.into(),
            name: id.into(),
            faction: f,
            kind,
            pos: offset_to_axial(col, row),
            strength: 100.0,
            next: None,
            path_len: 0,
            bombard_target: None,
            move_progress: 0,
            entrench: 0,
            deployed: false,
            org: 20.0,
            routing: false,
            supply: tpl(kind).max_supply,
        }
    }

    /// 40×30 的地图，各 20 步兵 + 8 炮兵 + 6 运输队；归属左蓝右红。
    fn base() -> WatchFrame {
        let (cols, rows) = (40, 30);
        let mut units = Vec::new();
        for i in 0..20 {
            units.push(unit(&format!("bi{i}"), Faction::Blue, UnitKind::Infantry, 15, i));
            units.push(unit(&format!("ri{i}"), Faction::Red, UnitKind::Infantry, 25, i));
        }
        for i in 0..8 {
            units.push(unit(&format!("ba{i}"), Faction::Blue, UnitKind::Artillery, 10, i * 3));
            units.push(unit(&format!("ra{i}"), Faction::Red, UnitKind::Artillery, 30, i * 3));
        }
        for i in 0..6 {
            units.push(unit(&format!("bt{i}"), Faction::Blue, UnitKind::Transport, 5, 10 + i));
            units.push(unit(&format!("rt{i}"), Faction::Red, UnitKind::Transport, 35, 10 + i));
        }
        let tile_ctrl: String = (0..rows).flat_map(|_| (0..cols).map(|c| if c < cols / 2 { 'b' } else { 'r' })).collect();
        WatchFrame {
            terrain: None,
            tick: 0,
            cols,
            rows,
            per_side: 34,
            title: "测试".into(),
            blue_name: "甲".into(),
            red_name: "乙".into(),
            blue_doctrine: String::new(),
            red_doctrine: String::new(),
            paused: false,
            tick_ms: 100,
            winner: None,
            win_reason: String::new(),
            blue_lost: 0,
            red_destroyed: 0,
            units,
            tile_ctrl,
            tile_trench: Vec::new(),
            events: Vec::new(),
            logs: Vec::new(),
            engine_ms: 0.0,
            error: None,
            hq_blue: offset_to_axial(3, 15),
            hq_red: offset_to_axial(36, 14),
            vision_range: 10,
            ai: Default::default(),
        }
    }

    fn ev(summary: &str, col: i32, row: i32) -> EventView {
        EventView { kind: "ranged".into(), at: offset_to_axial(col, row), from: Vec::new(), summary: summary.into(), destroyed: 0 }
    }

    fn run(frames: Vec<WatchFrame>) -> Vec<Entry> {
        analyze(&frames)
    }

    fn quiet(n: i32) -> Vec<WatchFrame> {
        (0..n).map(|t| WatchFrame { tick: t, ..base() }).collect()
    }

    #[test]
    fn quiet_game_has_only_opening_and_end() {
        let v = run(quiet(50));
        let tags: Vec<&str> = v.iter().map(|e| e.tag).collect();
        assert_eq!(tags, vec!["开战", "终局"]);
        assert!(v[1].text.contains("尚未分出胜负"));
        assert_eq!(v[0].clock, battle_clock(0));
    }

    #[test]
    fn empty_input() {
        assert!(analyze(&[]).is_empty());
    }

    #[test]
    fn first_contact_and_duel() {
        let mut fs = quiet(30);
        fs[10].events = vec![ev("【红方火力】3 个连齐射 (20,5)，杀伤 2", 20, 5)];
        fs[12].events = vec![ev("【蓝方炮击】2 门炮轰击 (25,7)，杀伤 1", 25, 7), ev("【红方火力】1 个连齐射 (20,5)，杀伤 0", 20, 5)];
        fs[15].events = vec![ev("【红方炮击】4 门炮轰击 (10,3)，杀伤 3", 10, 3)];
        let v = run(fs);
        let c = v.iter().find(|e| e.tag == "交火").expect("交火");
        assert_eq!(c.tick, 10);
        assert_eq!(c.side, Some(Faction::Red));
        assert!(c.text.contains("红方率先开火"), "{}", c.text);
        assert_eq!(c.focus, offset_to_axial(20, 5));
        let d = v.iter().find(|e| e.tag == "炮战").expect("炮战");
        assert_eq!(d.tick, 15);
        assert_eq!(d.focus, offset_to_axial(10, 3));
    }

    #[test]
    fn artillery_crushed_reports_span_and_counts() {
        // 蓝炮从第 16 回合起每 16 回合（1 小时）丢一门，8 门 → 2 门
        let mut fs = Vec::new();
        let mut dead = 0;
        for t in 0..=120 {
            if t >= 16 && t % 16 == 0 && dead < 6 {
                dead += 1;
            }
            let mut f = WatchFrame { tick: t, ..base() };
            f.units.retain(|u| !(u.faction == Faction::Blue && u.kind == UnitKind::Artillery && u.id[2..].parse::<usize>().unwrap() < dead));
            fs.push(f);
        }
        let v = run(fs);
        let crushed = v.iter().find(|e| e.tag == "炮战" && e.importance == Importance::Critical).expect("被打垮");
        assert_eq!(crushed.side, Some(Faction::Blue));
        assert_eq!(crushed.tick, 96);
        assert!(crushed.text.contains("从 8 门打到 2 门"), "{}", crushed.text);
        assert!(crushed.text.contains("5 小时内"), "{}", crushed.text);
        // 最后丢的那门炮在 (10,15)
        assert_eq!(crushed.focus, offset_to_axial(10, 15));
        // 折半（第 64 回合）离被打垮只差 2 小时：并进“被打垮”那一条
        assert!(!v.iter().any(|e| e.tag == "炮战" && e.importance == Importance::Major));
    }

    #[test]
    fn surrender_pocket_is_one_entry_at_densest_spot() {
        let mut fs = quiet(100);
        let mut logs: Vec<String> = Vec::new();
        for (k, t) in [20, 24, 30, 31, 40].iter().enumerate() {
            let (c, r) = if k == 4 { (2, 28) } else { (16, 4 + k as i32) };
            logs.insert(0, format!("[{}] 【蓝方投降】蓝步兵连 #{k} 在 ({c},{r}) 被围投降！", battle_clock(*t)));
            for f in fs.iter_mut().filter(|f| f.tick >= *t) {
                f.logs = logs.clone();
                f.units.retain(|u| u.id != format!("bi{k}"));
            }
        }
        let v = run(fs);
        let p: Vec<&Entry> = v.iter().filter(|e| e.tag == "包围").collect();
        assert_eq!(p.len(), 1, "{v:#?}");
        assert_eq!(p[0].tick, 20);
        assert!(p[0].text.contains("5 个连被围投降"), "{}", p[0].text);
        assert_eq!(axial_to_offset(p[0].focus).0, 16);
        // 5 个战损也到不了战损潮门槛（6 个），且有包围时不重复
        assert!(!v.iter().any(|e| e.tag == "战损"));
    }

    #[test]
    fn rout_wave_reports_peak() {
        let mut fs = quiet(200);
        for f in fs.iter_mut() {
            let n = match f.tick {
                50..=59 => 3,
                60..=79 => 6,
                80..=89 => 4,
                _ => 0,
            };
            for u in f.units.iter_mut().filter(|u| u.faction == Faction::Red && u.kind == UnitKind::Infantry).take(n) {
                u.routing = true;
            }
        }
        let v = run(fs);
        let r: Vec<&Entry> = v.iter().filter(|e| e.tag == "溃退").collect();
        assert_eq!(r.len(), 1, "{v:#?}");
        assert_eq!(r[0].side, Some(Faction::Red));
        // 最猛的 1 小时从第 50 回合开始（50 回合 3 个、60 回合又 3 个）
        assert_eq!(r[0].tick, 50);
        assert!(r[0].text.contains("先后 6 个连") && r[0].text.contains("最多同时 6 个"), "{}", r[0].text);
    }

    #[test]
    fn supply_crisis_and_transport_cut() {
        let mut fs = quiet(200);
        for f in fs.iter_mut() {
            let t = f.tick;
            // 红方运输队每 10 回合丢一队（从第 100 回合起）
            let dead = if t >= 100 { (((t - 100) / 10) + 1).min(6) as usize } else { 0 };
            f.units.retain(|u| !(u.faction == Faction::Red && u.kind == UnitKind::Transport && u.id[2..].parse::<usize>().unwrap() < dead));
            if t >= 150 {
                for u in f.units.iter_mut().filter(|u| u.faction == Faction::Red && u.kind == UnitKind::Infantry).take(16) {
                    u.supply = 20.0;
                }
            }
        }
        let v = run(fs);
        let tr: Vec<&Entry> = v.iter().filter(|e| e.tag == "运输").collect();
        assert!(tr.iter().any(|e| e.importance == Importance::Critical && e.text.contains("从 6 队打到只剩 1 队")), "{tr:#?}");
        assert!(tr.iter().any(|e| e.text.contains("接连被截")), "{tr:#?}");
        let s = v.iter().find(|e| e.tag == "补给").expect("补给");
        assert_eq!(s.tick, 150);
        assert_eq!(s.side, Some(Faction::Red));
        // 16 / 28 = 57% → 直接是“全面崩溃”
        assert_eq!(s.importance, Importance::Critical);
        assert!(s.text.contains("16 个连（57%）"), "{}", s.text);
    }

    #[test]
    fn breakthrough_in_a_band() {
        let mut fs = quiet(120);
        fs[5].events = vec![ev("【蓝方火力】1 个连齐射 (20,1)，杀伤 0", 20, 1)];
        // 第 40–80 回合，红方把北翼（0..10 行）的地盘一路推到第 10 列
        for f in fs.iter_mut() {
            let t = f.tick;
            if t < 40 {
                continue;
            }
            let reach = 20 - ((t - 40) / 4).min(10);
            let mut b = f.tile_ctrl.clone().into_bytes();
            for r in 0..10 {
                for c in reach..20 {
                    b[(r * f.cols + c) as usize] = b'r';
                }
            }
            f.tile_ctrl = String::from_utf8(b).unwrap();
        }
        let v = run(fs);
        let br: Vec<&Entry> = v.iter().filter(|e| e.tag == "突破").collect();
        assert_eq!(br.len(), 1, "{v:#?}");
        assert_eq!(br[0].side, Some(Faction::Red));
        assert!(br[0].text.contains("北翼"), "{}", br[0].text);
        assert!(band_of(axial_to_offset(br[0].focus).1, 30) == 0);
    }

    #[test]
    fn hq_logs_turning_point_and_end() {
        let mut fs = quiet(300);
        fs[3].events = vec![ev("【红方火力】1 个连齐射 (20,1)，杀伤 0", 20, 1)];
        for f in fs.iter_mut() {
            let t = f.tick;
            // 前 100 回合蓝方略占优，之后红方一路占优
            for u in f.units.iter_mut().filter(|u| u.kind == UnitKind::Infantry) {
                if t < 100 && u.faction == Faction::Red {
                    u.strength = 99.0;
                }
                if t >= 100 && u.faction == Faction::Blue {
                    u.strength = (100.0 - (t - 99) as f64 * 0.3).max(1.0);
                }
            }
            // 第 180 回合逼近到 2 格内，第 200 回合开进蓝方大本营
            if t >= 200 {
                f.logs = vec![format!("[{}] 【大本营告急】红方部队开进蓝方大本营，再守 6小时0分 即获胜！", battle_clock(200))];
                f.units.push(unit("rx", Faction::Red, UnitKind::Infantry, 3, 15));
            } else if t >= 180 {
                f.units.push(unit("rx", Faction::Red, UnitKind::Infantry, 5, 15));
            }
            if t >= 180 {
                f.units.push(unit("ry", Faction::Red, UnitKind::Infantry, 6, 16));
            }
        }
        let last = fs.last_mut().unwrap();
        last.winner = Some(Faction::Red);
        last.win_reason = "红方攻占蓝方大本营并守住 6小时0分，赢得会战！".into();
        last.blue_lost = 3;
        let v = run(fs);
        let hq: Vec<&Entry> = v.iter().filter(|e| e.tag == "大本营").collect();
        assert!(hq.iter().any(|e| e.importance == Importance::Critical && e.tick == 200 && e.focus == offset_to_axial(3, 15)), "{hq:#?}");
        assert!(hq.iter().any(|e| e.text.contains("受威胁") && e.tick == 180), "{hq:#?}");
        let tp = v.iter().find(|e| e.tag == "转折").expect("转折");
        assert_eq!(tp.tick, 100);
        assert_eq!(tp.side, Some(Faction::Red));
        let end = v.last().unwrap();
        assert_eq!(end.tag, "终局");
        assert!(end.text.contains("红方胜"), "{}", end.text);
        assert_eq!(end.focus, offset_to_axial(3, 15));
        // 按时间排好
        assert!(v.windows(2).all(|w| w[0].tick <= w[1].tick));
    }

    #[test]
    fn deterministic_and_capped() {
        // 很多零碎事件：每 20 回合一次运输队被截（各自过不了“接连被截”门槛就只剩首条），加大量包围
        let mut fs = quiet(2000);
        let mut logs: Vec<String> = Vec::new();
        for k in 0..60 {
            let t = 10 + k * 30;
            for j in 0..3 {
                logs.insert(0, format!("[{}] 【红方投降】红步兵连 #{k}-{j} 在 (24,{}) 被围投降！", battle_clock(t), k % 30));
            }
            for f in fs.iter_mut().filter(|f| f.tick >= t) {
                f.logs = logs.iter().take(40).cloned().collect();
            }
        }
        let a = run(fs.clone());
        let b = run(fs);
        assert_eq!(a, b);
        assert!(a.len() <= 30, "{}", a.len());
        assert_eq!(a.first().unwrap().tag, "开战");
        assert_eq!(a.last().unwrap().tag, "终局");
    }

    #[test]
    fn current_index_picks_last_started() {
        let v = run(quiet(10));
        assert_eq!(current_index(&v, 0), Some(0));
        assert_eq!(current_index(&v, 9), Some(1));
        assert_eq!(current_index(&v, -1), None);
    }

    #[test]
    fn coord_parsing() {
        assert_eq!(coord_in("[第1天 10:00] 【蓝方投降】蓝步兵连 #057 在 (34,34) 被围投降！"), Some(offset_to_axial(34, 34)));
        assert_eq!(coord_in("无坐标 (abc)"), None);
        assert!(markdown(&[]).contains("## 解说"));
    }
}
