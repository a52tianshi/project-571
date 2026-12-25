//! Project 571 战斗规则引擎。
//! 随机数为 PCG-DXSM（最初移植自 Go math/rand/v2，保持位级一致）；结算顺序、浮点运算顺序与同分取舍都是确定的，
//! 因此相同种子必得相同对局（见 tests/engine.rs）。

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

// ---------------------------------------------------------------- 随机数

/// PCG-DXSM 随机数（128 位 LCG + DXSM 输出），与 Go math/rand/v2 的 PCG 位级一致。
#[derive(Clone)]
pub struct Pcg {
    hi: u64,
    lo: u64,
}

impl Pcg {
    pub fn new(seed1: u64, seed2: u64) -> Self {
        Pcg { hi: seed1, lo: seed2 }
    }

    fn next(&mut self) -> (u64, u64) {
        const MUL_HI: u64 = 2549297995355413924;
        const MUL_LO: u64 = 4865540595714422341;
        const INC_HI: u64 = 6364136223846793005;
        const INC_LO: u64 = 1442695040888963407;
        let prod = (self.lo as u128).wrapping_mul(MUL_LO as u128);
        let mut hi = (prod >> 64) as u64;
        let lo = prod as u64;
        hi = hi
            .wrapping_add(self.hi.wrapping_mul(MUL_LO))
            .wrapping_add(self.lo.wrapping_mul(MUL_HI));
        let (lo, c) = lo.overflowing_add(INC_LO);
        let hi = hi.wrapping_add(INC_HI).wrapping_add(c as u64);
        self.lo = lo;
        self.hi = hi;
        (hi, lo)
    }

    pub fn uint64(&mut self) -> u64 {
        let (mut hi, lo) = self.next();
        const CHEAP_MUL: u64 = 0xda942042e4dd58b5;
        hi ^= hi >> 32;
        hi = hi.wrapping_mul(CHEAP_MUL);
        hi ^= hi >> 48;
        hi = hi.wrapping_mul(lo | 1);
        hi
    }

    pub fn float64(&mut self) -> f64 {
        ((self.uint64() << 11) >> 11) as f64 / (1u64 << 53) as f64
    }
}

// ---------------------------------------------------------------- 六角格

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, Default)]
pub struct Axial {
    pub q: i32,
    pub r: i32,
}

pub fn offset_to_axial(col: i32, row: i32) -> Axial {
    Axial { q: col - (row - (row & 1)) / 2, r: row }
}

pub fn axial_to_offset(a: Axial) -> (i32, i32) {
    (a.q + (a.r - (a.r & 1)) / 2, a.r)
}

const AXIAL_DIRS: [Axial; 6] = [
    Axial { q: 1, r: 0 },
    Axial { q: 1, r: -1 },
    Axial { q: 0, r: -1 },
    Axial { q: -1, r: 0 },
    Axial { q: -1, r: 1 },
    Axial { q: 0, r: 1 },
];

impl Axial {
    pub fn neighbors(self) -> [Axial; 6] {
        let mut out = [Axial::default(); 6];
        for (i, d) in AXIAL_DIRS.iter().enumerate() {
            out[i] = Axial { q: self.q + d.q, r: self.r + d.r };
        }
        out
    }
}

/// 按阵营定序的 6 个邻格：红方用蓝方顺序旋转 180°。
pub fn neighbors_for(a: Axial, f: Faction) -> [Axial; 6] {
    let nb = a.neighbors();
    if f == Faction::Red {
        [nb[3], nb[4], nb[5], nb[0], nb[1], nb[2]]
    } else {
        nb
    }
}

pub fn hex_distance(a: Axial, b: Axial) -> i32 {
    let dq = (a.q - b.q).abs();
    let dr = (a.r - b.r).abs();
    let ds = ((-a.q - a.r) - (-b.q - b.r)).abs();
    (dq + dr + ds) / 2
}

// ---------------------------------------------------------------- 类型

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Faction {
    Blue,
    Red,
}

impl Faction {
    pub fn enemy(self) -> Faction {
        match self {
            Faction::Blue => Faction::Red,
            Faction::Red => Faction::Blue,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Faction::Blue => "blue",
            Faction::Red => "red",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GameMode {
    Pve,
    Eve,
    /// 外部对战：双方都由独立进程通过协议下令，引擎内不运行任何 AI。
    Ext,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Doctrine {
    Balanced,
    Spearhead,
    Dispersed,
    Attrition,
    Counter,
}

impl Doctrine {
    pub fn parse(s: &str) -> Option<Doctrine> {
        match s {
            "balanced" => Some(Doctrine::Balanced),
            "spearhead" => Some(Doctrine::Spearhead),
            "dispersed" => Some(Doctrine::Dispersed),
            "attrition" => Some(Doctrine::Attrition),
            "counter" => Some(Doctrine::Counter),
            _ => None,
        }
    }
    /// 全部流派（界面列表用）。
    pub const ALL: [Doctrine; 5] = [Doctrine::Spearhead, Doctrine::Dispersed, Doctrine::Attrition, Doctrine::Counter, Doctrine::Balanced];

    /// 协议与命令行里用的英文 ID。
    pub fn id(self) -> &'static str {
        match self {
            Doctrine::Balanced => "balanced",
            Doctrine::Spearhead => "spearhead",
            Doctrine::Dispersed => "dispersed",
            Doctrine::Attrition => "attrition",
            Doctrine::Counter => "counter",
        }
    }

    pub fn normalize(s: &str, fallback: Doctrine) -> Doctrine {
        Doctrine::parse(s).unwrap_or(fallback)
    }
    pub fn name(self) -> &'static str {
        match self {
            Doctrine::Spearhead => "弱点突破",
            Doctrine::Dispersed => "严禁堆叠·扇形包抄",
            Doctrine::Attrition => "稳扎护炮·集火残血",
            Doctrine::Counter => "机动防御·集火反击",
            Doctrine::Balanced => "均衡协同",
        }
    }
}

#[derive(Serialize, Clone)]
pub struct DoctrineSpec {
    pub id: Doctrine,
    pub name: &'static str,
    pub description: &'static str,
}

pub fn all_doctrines() -> Vec<DoctrineSpec> {
    vec![
        DoctrineSpec { id: Doctrine::Spearhead, name: "弱点突破", description: "侦测敌军兵力最薄弱的地段，集中兵力分格展开打穿，再向纵深扩张" },
        DoctrineSpec { id: Doctrine::Dispersed, name: "严禁堆叠·扇形包抄", description: "极力避免同格拥挤，两翼大范围散开打多路夹击" },
        DoctrineSpec { id: Doctrine::Attrition, name: "稳扎护炮·集火残血", description: "步兵贴近己方炮阵结阵防守反击，极高优先级收割残血" },
        DoctrineSpec { id: Doctrine::Counter, name: "机动防御·集火反击", description: "以逸待劳：敌军逼近己方炮阵前原地待命，炮兵专轰敌军扎堆的格子，敌军进入炮阵 12 格内再出击护炮" },
        DoctrineSpec { id: Doctrine::Balanced, name: "均衡协同", description: "兼顾阵线展开、残血集火与切后排" },
    ]
}

pub const HEX_MOVE_COST: i32 = 6;

/// 一回合的战场时间（秒）：步兵每小时行军 4 km、一格 500 m，走一格 7.5 分钟；步兵 2 回合走一格，所以一回合 3 分 45 秒。
pub const SECONDS_PER_TICK: i32 = 225;
/// 开战时刻：第 1 天 06:00。
pub const BATTLE_START_HOUR: i32 = 6;

/// 第 `tick` 回合的战场时钟，如 `第1天 18:26`。
pub fn battle_clock(tick: i32) -> String {
    let mins = BATTLE_START_HOUR * 60 + tick.max(0) * SECONDS_PER_TICK / 60;
    format!("第{}天 {:02}:{:02}", mins / 1440 + 1, mins % 1440 / 60, mins % 60)
}

/// 开战到第 `tick` 回合过了多久，如 `12小时26分`。
pub fn battle_elapsed(tick: i32) -> String {
    let mins = tick.max(0) * SECONDS_PER_TICK / 60;
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m}分"),
        (h, m) => format!("{h}小时{m}分"),
    }
}

/// 步兵远程火力相对其近战攻击力的折扣。
pub const INFANTRY_FIRE_FACTOR: f64 = 0.5;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnitKind {
    Infantry,
    Artillery,
}

#[derive(Clone, Serialize)]
pub struct UnitTemplate {
    pub id: UnitKind,
    pub name: &'static str,
    pub icon: &'static str,
    pub max_strength: f64,
    pub max_morale: f64,
    pub attack: f64,
    pub defense: f64,
    pub range: i32,
    pub speed: i32,
}

pub const INFANTRY: UnitTemplate = UnitTemplate {
    id: UnitKind::Infantry,
    name: "普通步兵",
    icon: "inf",
    max_strength: 100.0,
    max_morale: 100.0,
    attack: 18.0,
    defense: 24.0,
    range: 2, // 约 1 km：2 格距离可火力压制，相邻格仍为近战
    speed: 3,
};
pub const ARTILLERY: UnitTemplate = UnitTemplate {
    id: UnitKind::Artillery,
    name: "普通炮兵",
    icon: "art",
    max_strength: 20.0, // 由 60 下调
    max_morale: 100.0,
    attack: 10.0, // 由 16 下调：炮兵主要用来压制、拆工事，歼灭靠步兵冲锋
    defense: 10.0,
    range: 10, // 约 5 km（1 格约 0.5 km）
    speed: 2,
};

pub fn tpl(kind: UnitKind) -> &'static UnitTemplate {
    match kind {
        UnitKind::Infantry => &INFANTRY,
        UnitKind::Artillery => &ARTILLERY,
    }
}

pub fn stack_attack_efficiency(friendly: i32) -> f64 {
    if friendly <= 1 {
        return 1.0;
    }
    let raw = f64::max(0.20, 1.0 - 0.18 * (friendly - 1) as f64);
    (raw * 100.0).round() / 100.0
}

#[derive(Clone, Serialize)]
pub struct Tile {
    pub pos: Axial,
    pub col: i32,
    pub row: i32,
    pub controller: Faction,
    /// 这一格的工事：是地图属性，有朝向，跟谁占着无关。`dug[d]` = 朝第 d 个方向（AXIAL_DIRS 顺序）
    /// 累计挖了多少回合。朝 d 的工事护住从 d 及左右相邻两个方向（正面 120°）来的攻击，背后不护。
    /// 谁停在这格谁就能用；格子易手工事照样在——缴获的阵地正面朝着原主人的敌人，原主人反攻多半从背面来。
    pub dug: [i32; 6],
}

#[derive(Clone, Serialize)]
pub struct Unit {
    pub id: String,
    pub name: String,
    pub faction: Faction,
    pub kind: UnitKind,
    pub pos: Axial,
    pub strength: f64,
    pub morale: f64,
    pub path: Vec<Axial>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bombard_target: Option<Axial>,
    pub move_progress: i32,
    pub move_required: i32,
    pub attack_penalty: f64,
    /// 所在格工事的数值（0..=ENTRENCH_MAX，取最深的一面；行军中为 0）。显示与 AI 估算用，实际结算按来袭方向。
    #[serde(default)]
    pub entrench: i32,
    /// 同 `entrench`（旧字段，保留兼容）。
    #[serde(default)]
    pub dug_ticks: i32,
    /// 连续停着（没有行军路线）的回合数；满 `DEPLOY_TICKS` 就算展开。一动就清零。
    #[serde(default)]
    pub still: i32,
}

impl Unit {
    /// 是否已展开成战斗队形（停满 `DEPLOY_TICKS` 回合）。
    pub fn deployed(&self) -> bool {
        self.path.is_empty() && self.still >= DEPLOY_TICKS
    }
}

/// 展开：停着满这么多回合（4 回合 = 15 分钟）自动由行军纵队展开成战斗队形，一动就变回行军。
pub const DEPLOY_TICKS: i32 = 4;
/// 展开的步兵连用火力控制相邻 6 格（控制区）：从一个敌方控制区格走到另一个敌方控制区格，
/// 行军进度要这么多倍（2 倍 = 12 点）。
pub const ZOC_MOVE_MULT: i32 = 2;
/// 展开后挨炮击的伤害倍率：人散开、卧倒、躲进弹坑（与工事减伤相乘）。
pub const DEPLOYED_ART_FACTOR: f64 = 0.7;

/// 战壕是一个数值 0..=ENTRENCH_MAX（每个方向一个）：有部队停着就每回合 +1，满值 240 回合（一回合 3 分 45 秒，15 小时挖成完整阵地）。
pub const ENTRENCH_MAX: i32 = 240;
/// 工事满值时减免的伤害比例，按伤害类型不同；数值不满时按比例线性折算：
/// - 近战突击：满值减 45%（冲进壕沟肉搏，守方有利但挡不住）；
/// - 步兵直射火力（2 格）：满值减 75%（壕沟本来就是防枪弹的）；
/// - 炮击：满值减 15%（炮击是对付壕沟的手段，壕沟对炮弹帮助有限）。
pub const ENTRENCH_REDUCTION: f64 = 0.45;
pub const ENTRENCH_REDUCTION_FIRE: f64 = 0.75;
pub const ENTRENCH_REDUCTION_ART: f64 = 0.65;
/// 炮击破坏工事：每轮炮击使目标格各个方向的工事数值减少这么多。
pub const BOMBARD_DIG_LOSS: i32 = 3;

/// 步炮协同：本回合挨了炮击的守军（被压制）在近战中的反击倍率——挨着炮的人抬不起头还手。
pub const SUPPRESSED_RETURN_FIRE: f64 = 0.5;

fn trench_frac(v: i32) -> f64 {
    v.clamp(0, ENTRENCH_MAX) as f64 / ENTRENCH_MAX as f64
}

/// 工事数值 `v` 下近战实际承受的伤害倍率。
pub fn entrench_factor(v: i32) -> f64 {
    1.0 - ENTRENCH_REDUCTION * trench_frac(v)
}

/// 工事数值 `v` 下步兵直射火力实际承受的伤害倍率。
pub fn entrench_factor_fire(v: i32) -> f64 {
    1.0 - ENTRENCH_REDUCTION_FIRE * trench_frac(v)
}

/// 工事数值 `v` 下炮击实际承受的伤害倍率。
pub fn entrench_factor_art(v: i32) -> f64 {
    1.0 - ENTRENCH_REDUCTION_ART * trench_frac(v)
}

/// 从 `from` 看 `to` 落在哪个方向（0..6，AXIAL_DIRS 顺序；同格返回 None）。
pub fn hex_dir_toward(from: Axial, to: Axial) -> Option<usize> {
    if from == to {
        return None;
    }
    let nb = from.neighbors();
    (0..6).min_by_key(|&d| (hex_distance(nb[d], to), d))
}

/// 一格工事对从方向 `d` 来的攻击的数值：取朝 d、d±1 的工事中最深的。
pub fn trench_from(dug: &[i32; 6], d: usize) -> i32 {
    dug[d].max(dug[(d + 1) % 6]).max(dug[(d + 5) % 6])
}

/// 一格工事最深的一面（炮弹从天上来，不分正反面；也用于显示）。
pub fn trench_max(dug: &[i32; 6]) -> i32 {
    *dug.iter().max().unwrap_or(&0)
}

/// 一格工事的 6 个方向数值打包成 48 位（每个方向 1 字节 0..=240，方向 0 在最低字节），协议与显示用。
pub fn trench_code(dug: &[i32; 6]) -> u64 {
    (0..6).fold(0u64, |acc, d| acc | ((dug[d].clamp(0, ENTRENCH_MAX) as u64) << (8 * d)))
}

/// `trench_code` 的反过程：第 d 个方向的数值。
pub fn trench_code_value(code: u64, d: usize) -> i32 {
    ((code >> (8 * d)) & 0xFF) as i32
}

/// 迷雾里看不到的格子（协议内部用，不会发出去）。
pub const TRENCH_UNKNOWN: u64 = u64::MAX;

#[derive(Clone, Serialize)]
pub struct CombatEvent {
    pub tick: i32,
    pub kind: &'static str,
    pub at: Axial,
    pub from: Vec<Axial>,
    pub summary: String,
    pub destroyed: i32,
}

/// 对局快照：大块数据（格子、部队、事件、日志）直接借用世界内部存储，序列化时才逐项写出，
/// 省去每回合克隆全部部队（含两个 String）的开销。借用期间世界不可变更。
#[derive(Serialize)]
pub struct GameState<'a> {
    pub match_id: String,
    pub mode: GameMode,
    pub blue_ai: Doctrine,
    pub red_ai: Doctrine,
    pub doctrines: Vec<DoctrineSpec>,
    pub scenario_title: String,
    pub units_per_side: i32,
    pub scenario_desc: String,
    pub morale_active: bool,
    pub cols: i32,
    pub rows: i32,
    pub tick: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winner: Option<Faction>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub win_reason: String,
    pub settled: bool,
    pub blue_units: i32,
    pub red_units: i32,
    pub blue_strength: i64,
    pub red_strength: i64,
    pub blue_lost: i32,
    pub red_destroyed: i32,
    pub started_at: String,
    /// 完整格子数据；轻量快照（推进回合的响应）里省略，只给 `tile_ctrl`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tiles: Option<&'a [Tile]>,
    /// 每格控制方，一格一个字母（b 蓝 / r 红），顺序同 tiles。只在轻量快照里给出。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tile_ctrl: Option<String>,
    pub templates: BTreeMap<&'static str, UnitTemplate>,
    pub units: &'a [Unit],
    pub events: &'a [CombatEvent],
    pub logs: &'a [String],
}

// ---------------------------------------------------------------- A*（零分配网格版）

#[derive(Default)]
pub struct PathScratch {
    stamp: Vec<u32>,
    best_g: Vec<i32>,
    epoch: u32,
    nodes: Vec<GridNode>,
    // find_path_cells 用的静态网格表（按 cols×rows 懒建）
    grid_cols: i32,
    grid_rows: i32,
    cq: Vec<i32>,
    cr: Vec<i32>,
    cs: Vec<i32>,
    nbr: Vec<i32>,
    open: Vec<(i32, i32)>, // (f, 节点下标)：f 缓存在堆项里，免去间接访问
}

#[derive(Clone, Copy)]
struct GridNode {
    pos: Axial,
    cell: i32,
    g: i32,
    f: i32,
    came_from: i32,
}

fn grid_cell(pos: Axial, cols: i32, rows: i32) -> i32 {
    let (col, row) = axial_to_offset(pos);
    if col < 0 || col >= cols || row < 0 || row >= rows {
        -1
    } else {
        row * cols + col
    }
}

impl PathScratch {
    // 二叉堆（同分时的出堆次序固定，保证寻路结果确定）。
    fn push(&mut self, n: i32) {
        let f = self.nodes[n as usize].f;
        self.open.push((f, n));
        let mut j = self.open.len() - 1;
        loop {
            if j == 0 {
                break;
            }
            let i = (j - 1) / 2;
            if !(self.open[j].0 < self.open[i].0) {
                break;
            }
            self.open.swap(i, j);
            j = i;
        }
    }

    fn pop(&mut self) -> i32 {
        let n = self.open.len() - 1;
        self.open.swap(0, n);
        let mut i = 0usize;
        loop {
            let j1 = 2 * i + 1;
            if j1 >= n {
                break;
            }
            let mut j = j1;
            let j2 = j1 + 1;
            if j2 < n && self.open[j2].0 < self.open[j1].0 {
                j = j2;
            }
            if !(self.open[j].0 < self.open[i].0) {
                break;
            }
            self.open.swap(i, j);
            i = j;
        }
        self.open.pop().unwrap().1
    }

    fn reset(&mut self, cells: usize) {
        if self.stamp.len() != cells {
            self.stamp = vec![0; cells];
            self.best_g = vec![0; cells];
            self.epoch = 0;
        }
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.epoch = 1;
        }
        self.nodes.clear();
        self.open.clear();
    }

    /// 预计算每格轴向坐标与 6 个邻格（顺序同 `Axial::neighbors`，越界为 -1），A* 全程在格下标上运算。
    fn ensure_grid(&mut self, cols: i32, rows: i32) {
        if self.grid_cols == cols && self.grid_rows == rows && self.cq.len() == (cols * rows) as usize {
            return;
        }
        let n = (cols * rows) as usize;
        self.cq = vec![0; n];
        self.cr = vec![0; n];
        self.cs = vec![0; n];
        self.nbr = vec![-1; n * 6];
        for row in 0..rows {
            for col in 0..cols {
                let idx = (row * cols + col) as usize;
                let a = offset_to_axial(col, row);
                self.cq[idx] = a.q;
                self.cr[idx] = a.r;
                self.cs[idx] = -a.q - a.r;
                for (k, nb) in a.neighbors().iter().enumerate() {
                    self.nbr[idx * 6 + k] = grid_cell(*nb, cols, rows);
                }
            }
        }
        self.grid_cols = cols;
        self.grid_rows = rows;
    }

    /// 与 `find_path` 给出完全相同的路径，但步进代价直接由两张占位计数表算出：
    /// 进入非终点格时，敌方占用 +24，己方占用 +crowd×己方数；基础代价 `HEX_MOVE_COST`。
    pub fn find_path_cells(
        &mut self,
        cols: i32,
        rows: i32,
        start: Axial,
        goal: Axial,
        enemy_cnt: &[i32],
        own_cnt: &[i32],
        crowd: i32,
        rot: usize, // 邻格遍历起始偏移：红方用 3（方向顺序旋转 180°）
    ) -> Vec<Axial> {
        let start_cell = grid_cell(start, cols, rows);
        let goal_cell = grid_cell(goal, cols, rows);
        if start == goal || start_cell < 0 || goal_cell < 0 {
            return Vec::new();
        }
        self.ensure_grid(cols, rows);
        self.reset((cols * rows) as usize);

        let (gq, gr, gs) = (self.cq[goal_cell as usize], self.cr[goal_cell as usize], self.cs[goal_cell as usize]);
        let h = |cq: &[i32], cr: &[i32], cs: &[i32], cell: i32| -> i32 {
            let c = cell as usize;
            ((cq[c] - gq).abs() + (cr[c] - gr).abs() + (cs[c] - gs).abs()) / 2
        };

        let f0 = h(&self.cq, &self.cr, &self.cs, start_cell);
        self.nodes.push(GridNode { pos: start, cell: start_cell, g: 0, f: f0, came_from: -1 });
        self.push(0);
        self.stamp[start_cell as usize] = self.epoch;
        self.best_g[start_cell as usize] = 0;

        while !self.open.is_empty() {
            let ci = self.pop();
            let curr = self.nodes[ci as usize];
            if curr.cell == goal_cell {
                let mut length = 0usize;
                let mut p = ci;
                while p >= 0 && self.nodes[p as usize].came_from >= 0 {
                    length += 1;
                    p = self.nodes[p as usize].came_from;
                }
                let mut path = vec![Axial::default(); length];
                let mut p = ci;
                for k in (0..length).rev() {
                    let c = self.nodes[p as usize].cell as usize;
                    path[k] = Axial { q: self.cq[c], r: self.cr[c] };
                    p = self.nodes[p as usize].came_from;
                }
                return path;
            }
            let cc = curr.cell as usize;
            if self.stamp[cc] == self.epoch && curr.g > self.best_g[cc] {
                continue;
            }
            let base = cc * 6;
            for kk in 0..6 {
                let nc = self.nbr[base + (kk + rot) % 6];
                if nc < 0 {
                    continue;
                }
                let ncu = nc as usize;
                let mut cost = HEX_MOVE_COST;
                if nc != goal_cell {
                    if enemy_cnt[ncu] > 0 {
                        cost += 24;
                    }
                    if crowd > 0 {
                        cost += own_cnt[ncu] * crowd;
                    }
                }
                let ng = curr.g + cost;
                if self.stamp[ncu] != self.epoch || ng < self.best_g[ncu] {
                    self.stamp[ncu] = self.epoch;
                    self.best_g[ncu] = ng;
                    let f = ng + h(&self.cq, &self.cr, &self.cs, nc) * 2;
                    self.nodes.push(GridNode { pos: Axial::default(), cell: nc, g: ng, f, came_from: ci });
                    let idx = (self.nodes.len() - 1) as i32;
                    self.push(idx);
                }
            }
        }
        Vec::new()
    }

    pub fn find_path(
        &mut self,
        cols: i32,
        rows: i32,
        start: Axial,
        goal: Axial,
        mut step_cost: impl FnMut(Axial, Axial) -> i32,
    ) -> Vec<Axial> {
        let start_cell = grid_cell(start, cols, rows);
        let goal_cell = grid_cell(goal, cols, rows);
        if start == goal || start_cell < 0 || goal_cell < 0 {
            return Vec::new();
        }
        self.reset((cols * rows) as usize);
        self.nodes.push(GridNode { pos: start, cell: 0, g: 0, f: hex_distance(start, goal), came_from: -1 });
        self.push(0);
        self.stamp[start_cell as usize] = self.epoch;
        self.best_g[start_cell as usize] = 0;

        while !self.open.is_empty() {
            let ci = self.pop();
            let curr = self.nodes[ci as usize];
            if curr.pos == goal {
                let mut length = 0usize;
                let mut p = ci;
                while p >= 0 && self.nodes[p as usize].pos != start {
                    length += 1;
                    p = self.nodes[p as usize].came_from;
                }
                let mut path = vec![Axial::default(); length];
                let mut p = ci;
                for k in (0..length).rev() {
                    path[k] = self.nodes[p as usize].pos;
                    p = self.nodes[p as usize].came_from;
                }
                return path;
            }
            let cc = grid_cell(curr.pos, cols, rows) as usize;
            if self.stamp[cc] == self.epoch && curr.g > self.best_g[cc] {
                continue;
            }
            for next in curr.pos.neighbors() {
                let nc = grid_cell(next, cols, rows);
                if nc < 0 {
                    continue;
                }
                let cost = step_cost(curr.pos, next);
                if cost <= 0 {
                    continue;
                }
                let ng = curr.g + cost;
                let ncu = nc as usize;
                if self.stamp[ncu] != self.epoch || ng < self.best_g[ncu] {
                    self.stamp[ncu] = self.epoch;
                    self.best_g[ncu] = ng;
                    self.nodes.push(GridNode {
                        pos: next,
                        cell: 0,
                        g: ng,
                        f: ng + hex_distance(next, goal) * 2,
                        came_from: ci,
                    });
                    let idx = (self.nodes.len() - 1) as i32;
                    self.push(idx);
                }
            }
        }
        Vec::new()
    }
}

// ---------------------------------------------------------------- 世界

/// 外部指挥官的一条命令。四个字段只取其一，优先级：hold > bombard > path > move。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Order {
    /// 部队 ID，如 `b-inf-001`。
    pub unit: String,
    /// 原地固守：清空路线与炮击目标。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    /// 炮击某格（仅炮兵；目标格须有敌军且距离在 2..=射程 内）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bombard: Option<Axial>,
    /// 按指定路线走：每一步必须与上一步相邻；遇到第一个非法步即截断。最后一步可以是敌占格（发起近战）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<Axial>>,
    /// 前往某格，由引擎寻路（目标有敌军时：炮兵在射程内直接炮击，步兵走到相邻格后进攻）。
    #[serde(default, rename = "move", skip_serializing_if = "Option::is_none")]
    pub move_to: Option<Axial>,
}

pub struct World {
    pub match_id: String,
    pub mode: GameMode,
    pub blue_ai: Doctrine,
    pub red_ai: Doctrine,
    pub per_side: i32,
    pub scenario_title: String,
    pub scenario_desc: String,
    pub cols: i32,
    pub rows: i32,
    pub tick: i32,
    pub winner: Option<Faction>,
    pub win_reason: String,
    pub settled: bool,
    pub blue_lost: i32,
    pub red_destroyed: i32,
    /// 双方各自已连续占住敌方大本营多少回合（蓝, 红）；守满 HQ_HOLD_TICKS 才算攻占。
    pub hq_hold: [i32; 2],
    pub started_at: String,
    pub tiles: Vec<Tile>,
    pub units: Vec<Unit>,
    pub events: Vec<CombatEvent>,
    pub logs: Vec<String>,
    pub rng: Option<Pcg>,
    pub disable_variance: bool,
    /// 为真时引擎内不运行任何 AI，双方命令全部来自外部（指挥官进程或网页玩家）；`mode` 仍可是 pve / eve 供界面显示。
    pub ai_external: bool,

    blue_count: Vec<i32>,
    red_count: Vec<i32>,
    blue_units: Vec<Vec<usize>>,
    red_units: Vec<Vec<usize>>,
    scratch: PathScratch,
}

struct DoctrineWeights {
    dist_penalty: f64,
    wounded_bonus: f64,
    artillery_bonus: f64,
    slot_crowd_cost: i32,
    path_crowd_weight: i32,
    protect_own_art: bool,
    focus_single_point: bool,
    density_bonus: f64,  // 炮兵选目标时，目标格每多一个敌连的额外加分
    hold_defense: bool,  // 机动防御：敌军未逼近己方炮阵前，步兵与炮兵原地待命
}

fn doctrine_weights(d: Doctrine) -> DoctrineWeights {
    match d {
        Doctrine::Spearhead => DoctrineWeights {
            dist_penalty: 9.0,
            wounded_bonus: 28.0,
            artillery_bonus: 40.0,
            slot_crowd_cost: 35,
            path_crowd_weight: 4,
            protect_own_art: false,
            focus_single_point: true,
            density_bonus: 0.0,
            hold_defense: false,
        },
        Doctrine::Dispersed => DoctrineWeights {
            dist_penalty: 12.0,
            wounded_bonus: 42.0,
            artillery_bonus: 24.0,
            slot_crowd_cost: 85,
            path_crowd_weight: 14,
            protect_own_art: false,
            focus_single_point: false,
            density_bonus: 0.0,
            hold_defense: false,
        },
        Doctrine::Attrition => DoctrineWeights {
            dist_penalty: 15.0,
            wounded_bonus: 88.0,
            artillery_bonus: 18.0,
            slot_crowd_cost: 40,
            path_crowd_weight: 5,
            protect_own_art: true,
            focus_single_point: false,
            density_bonus: 0.0,
            hold_defense: false,
        },
        Doctrine::Counter => DoctrineWeights {
            dist_penalty: 13.0,
            wounded_bonus: 48.0,
            artillery_bonus: 28.0,
            slot_crowd_cost: 35,
            path_crowd_weight: 4,
            protect_own_art: true,
            focus_single_point: false,
            density_bonus: COUNTER_DENSITY_BONUS,
            hold_defense: true,
        },
        Doctrine::Balanced => DoctrineWeights {
            dist_penalty: 13.0,
            wounded_bonus: 48.0,
            artillery_bonus: 28.0,
            slot_crowd_cost: 35,
            path_crowd_weight: 4,
            protect_own_art: false,
            focus_single_point: false,
            density_bonus: 0.0,
            hold_defense: false,
        },
    }
}

/// 全局杀伤系数：所有伤害统一乘以它。
pub const LETHALITY_FACTOR: f64 = 0.15;

fn compute_casualties(attack_power: f64, defense_power: f64) -> f64 {
    if attack_power <= 0.0 {
        return 0.0;
    }
    if attack_power <= defense_power {
        return f64::max(1.5, attack_power * 0.14) * LETHALITY_FACTOR;
    }
    f64::max(1.5, defense_power * 0.14 + (attack_power - defense_power) * 0.38) * LETHALITY_FACTOR
}

pub const DEFAULT_UNITS_PER_SIDE: i32 = 100;

/// 一组步兵下同一命令时，每个目标格最多分配的连数。
pub const GROUP_SLOT_CAP: i32 = 2;
/// 右键敌占格时整组进攻的敌军范围。
pub const GROUP_ASSAULT_RADIUS: i32 = 3;

/// 弱点突破参数：局部兵力统计半径、离己方中心距离的权重、突破口加分扇区半径。
pub const BREACH_RADIUS: i32 = 3;
pub const BREACH_DIST_WEIGHT: f64 = 4.0;
pub const BREACH_SECTOR_RADIUS: i32 = 2;
/// 机动防御：炮兵目标格每多一个敌连的加分。
pub const COUNTER_DENSITY_BONUS: f64 = 12.0;
/// 机动防御：待命的判定半径（离己方炮阵中心几格内出现敌军就出击）与最长待命回合数。
pub const COUNTER_HOLD_RADIUS: i32 = 12;
pub const COUNTER_HOLD_TICKS: i32 = 90;

/// 地图留白（单位：格）。
pub const FRONT_GAP_COLS: i32 = 24;
pub const FLANK_ROWS: i32 = 6;
pub const REAR_MARGIN_COLS: i32 = 6;
/// 基础地图长宽各放大的倍数。
pub const MAP_SCALE: i32 = 2;
pub const MAX_UNITS_PER_SIDE: i32 = 10000;

/// 战争迷雾：每个单位能看到周围这么多格（10 格 ≈ 5 km）内的敌军。
pub const VISION_RANGE: i32 = 10;

/// 攻占大本营要连续守住这么多回合才算赢：96 回合 = 6 小时。中途被赶走（格上没有己方部队）就从头算。
pub const HQ_HOLD_TICKS: i32 = 96;

/// 大本营位置：己方后方正中（与地图中心点对称）。任何一个连开进敌方大本营即获胜。
pub fn headquarters(cols: i32, rows: i32, f: Faction) -> Axial {
    let col = REAR_MARGIN_COLS * MAP_SCALE / 2;
    match f {
        Faction::Blue => offset_to_axial(col, rows / 2),
        Faction::Red => offset_to_axial(cols - 1 - col, rows - 1 - rows / 2),
    }
}

fn go_round_div(a: i32, b: i32) -> i32 {
    // 仅用于非负整数的 ceil 除法
    (a + b - 1) / b
}

fn random_u64() -> u64 {
    use std::io::Read;
    let mut buf = [0u8; 8];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if f.read_exact(&mut buf).is_ok() {
            return u64::from_le_bytes(buf);
        }
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(571)
}

pub fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // Howard Hinnant 的 civil_from_days
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// 按每方连数给出相当的建制层级。
pub fn echelon_name(per_side: i32) -> &'static str {
    match per_side {
        n if n <= 40 => "团级",
        n if n <= 150 => "师级",
        n if n <= 500 => "军级",
        _ => "集团军级",
    }
}

struct ScenarioLayout {
    per_side: i32,
    inf: i32,
    art: i32,
    dep_rows: i32,
    inf_cols: i32,
    art_cols: i32,
    cols: i32,
    rows: i32,
    rear_cols: i32,
    flank_rows: i32,
}

fn scenario_layout(per_side: i32) -> ScenarioLayout {
    let per_side = per_side.clamp(10, MAX_UNITS_PER_SIDE);
    let art = per_side / 5;
    let inf = per_side - art;
    let mut dep_rows = (20.0 * (per_side as f64 / DEFAULT_UNITS_PER_SIDE as f64).sqrt()).round() as i32;
    if dep_rows < 4 {
        dep_rows = 4;
    }
    // 行数必须为偶数，才能做精确的 180° 中心对称部署。
    if dep_rows % 2 == 1 {
        dep_rows += 1;
    }
    let inf_cols = go_round_div(inf, dep_rows);
    let art_cols = go_round_div(art, dep_rows);
    ScenarioLayout {
        per_side,
        inf,
        art,
        dep_rows,
        inf_cols,
        art_cols,
        cols: (2 * (REAR_MARGIN_COLS + art_cols + inf_cols) + FRONT_GAP_COLS) * MAP_SCALE,
        rows: (dep_rows + 2 * FLANK_ROWS) * MAP_SCALE,
        rear_cols: REAR_MARGIN_COLS * MAP_SCALE,
        flank_rows: ((dep_rows + 2 * FLANK_ROWS) * MAP_SCALE - dep_rows) / 2,
    }
}

impl World {
    pub fn new_battle(mode: GameMode, blue_ai: Doctrine, red_ai: Doctrine) -> World {
        World::new_scaled(mode, blue_ai, red_ai, DEFAULT_UNITS_PER_SIDE)
    }

    pub fn new_scaled(mode: GameMode, blue_ai: Doctrine, red_ai: Doctrine, per_side: i32) -> World {
        World::new_scaled_seeded(mode, blue_ai, red_ai, per_side, random_u64(), random_u64())
    }

    pub fn new_scaled_seeded(
        mode: GameMode,
        blue_ai: Doctrine,
        red_ai: Doctrine,
        per_side: i32,
        s1: u64,
        s2: u64,
    ) -> World {
        let lay = scenario_layout(per_side);
        let (cols, rows) = (lay.cols, lay.rows);
        let mut tiles = Vec::with_capacity((cols * rows) as usize);
        for r in 0..rows {
            for c in 0..cols {
                tiles.push(Tile {
                    pos: offset_to_axial(c, r),
                    col: c,
                    row: r,
                    controller: if c < cols / 2 { Faction::Blue } else { Faction::Red },
                    dug: [0; 6],
                });
            }
        }
        let mut w = World {
            match_id: format!("m-{:016x}", random_u64()),
            mode,
            blue_ai,
            red_ai,
            per_side: lay.per_side,
            scenario_title: format!("571号{}会战 · {} vs {} 攻占大本营或全歼", echelon_name(lay.per_side), lay.per_side, lay.per_side),
            scenario_desc: format!(
                "{}×{} 战场，每个牌子为 1 个连（格宽约 500 m，一回合 3 分 45 秒）。双方各 {} 个步兵连 + {} 个炮兵连（共 {} 个连）。堆叠仅降攻击、防御不变；攻占敌方大本营或全歼对手获胜。",
                cols, rows, lay.inf, lay.art, lay.per_side * 2
            ),
            cols,
            rows,
            tick: 0,
            winner: None,
            win_reason: String::new(),
            settled: false,
            blue_lost: 0,
            red_destroyed: 0,
            hq_hold: [0, 0],
            started_at: now_rfc3339(),
            tiles,
            units: Vec::with_capacity((lay.per_side * 2) as usize),
            events: Vec::new(),
            logs: Vec::new(),
            rng: Some(Pcg::new(s1, s2)),
            disable_variance: false,
            ai_external: false,
            blue_count: Vec::new(),
            red_count: Vec::new(),
            blue_units: Vec::new(),
            red_units: Vec::new(),
            scratch: PathScratch::default(),
        };
        w.rebuild_index();

        let front_col = lay.rear_cols + lay.art_cols + lay.inf_cols - 1;
        let id_width = (lay.inf.to_string().len()).max(3);
        let art_width = (lay.art.to_string().len()).max(2);
        for (faction, tag, id_prefix, mirror) in
            [(Faction::Blue, "蓝", "b", false), (Faction::Red, "红", "r", true)]
        {
            let col_of = |c: i32| if mirror { cols - 1 - c } else { c };
            let row_of = |r: i32| if mirror { rows - 1 - r } else { r };
            let mut inf_no = 1;
            'inf: for c in ((front_col - lay.inf_cols + 1)..=front_col).rev() {
                for row in lay.flank_rows..(lay.flank_rows + lay.dep_rows) {
                    if inf_no > lay.inf {
                        break 'inf;
                    }
                    w.spawn(
                        format!("{}-inf-{:0width$}", id_prefix, inf_no, width = id_width),
                        format!("{}步兵连 #{:0width$}", tag, inf_no, width = id_width),
                        faction,
                        UnitKind::Infantry,
                        col_of(c),
                        row_of(row),
                    );
                    inf_no += 1;
                }
            }
            let mut art_no = 1;
            'art: for c in (lay.rear_cols..(lay.rear_cols + lay.art_cols)).rev() {
                for row in lay.flank_rows..(lay.flank_rows + lay.dep_rows) {
                    if art_no > lay.art {
                        break 'art;
                    }
                    w.spawn(
                        format!("{}-art-{:0width$}", id_prefix, art_no, width = art_width),
                        format!("{}炮兵连 #{:0width$}", tag, art_no, width = art_width),
                        faction,
                        UnitKind::Artillery,
                        col_of(c),
                        row_of(row),
                    );
                    art_no += 1;
                }
            }
        }

        w.rebuild_occupancy();
        let total = lay.per_side * 2;
        if mode == GameMode::Eve {
            w.logs = vec![format!(
                "[第1天 06:00] {} vs {} {}推演就绪（共 {} 个连）：蓝方【{}】 vs 红方【{}】。",
                lay.per_side, lay.per_side, echelon_name(lay.per_side), total, blue_ai.name(), red_ai.name()
            )];
        } else {
            w.logs = vec![format!(
                "[第1天 06:00] {} vs {} {}会战就绪：对手红方为【{}】。",
                lay.per_side, lay.per_side, echelon_name(lay.per_side), red_ai.name()
            )];
        }
        w
    }

    fn spawn(&mut self, id: String, name: String, faction: Faction, kind: UnitKind, col: i32, row: i32) {
        let t = tpl(kind);
        self.units.push(Unit {
            id,
            name,
            faction,
            kind,
            pos: offset_to_axial(col, row),
            strength: t.max_strength,
            morale: t.max_morale,
            path: Vec::new(),
            bombard_target: None,
            move_progress: 0,
            move_required: 0,
            attack_penalty: 1.0,
            entrench: 0,
            dug_ticks: 0,
            still: 0,
        });
    }

    // ------------------------------------------------------------ 空间索引

    fn grid_index(&self, pos: Axial) -> i32 {
        grid_cell(pos, self.cols, self.rows)
    }

    fn rebuild_index(&mut self) {
        let n = (self.cols * self.rows) as usize;
        self.blue_count = vec![0; n];
        self.red_count = vec![0; n];
        self.blue_units = vec![Vec::new(); n];
        self.red_units = vec![Vec::new(); n];
    }

    pub fn rebuild_occupancy(&mut self) {
        let n = (self.cols * self.rows) as usize;
        if self.blue_count.len() != n {
            self.rebuild_index();
        }
        for i in 0..n {
            self.blue_count[i] = 0;
            self.red_count[i] = 0;
            self.blue_units[i].clear();
            self.red_units[i].clear();
        }
        for i in 0..self.units.len() {
            if self.units[i].strength <= 0.0 {
                continue;
            }
            let idx = grid_cell(self.units[i].pos, self.cols, self.rows);
            if idx < 0 {
                continue;
            }
            let idx = idx as usize;
            if self.units[i].faction == Faction::Blue {
                self.blue_count[idx] += 1;
                self.blue_units[idx].push(i);
            } else {
                self.red_count[idx] += 1;
                self.red_units[idx].push(i);
            }
        }
        for i in 0..self.units.len() {
            if self.units[i].strength <= 0.0 {
                self.units[i].attack_penalty = 1.0;
                continue;
            }
            let idx = grid_cell(self.units[i].pos, self.cols, self.rows);
            if idx < 0 {
                self.units[i].attack_penalty = 1.0;
                continue;
            }
            let idx = idx as usize;
            self.units[i].attack_penalty = if self.units[i].faction == Faction::Blue {
                stack_attack_efficiency(self.blue_count[idx])
            } else {
                stack_attack_efficiency(self.red_count[idx])
            };
        }
    }

    fn tile_idx(&self, pos: Axial) -> Option<usize> {
        let idx = self.grid_index(pos);
        if idx < 0 || idx as usize >= self.tiles.len() {
            None
        } else {
            Some(idx as usize)
        }
    }

    fn faction_count_at(&self, pos: Axial, faction: Faction) -> i32 {
        let idx = self.grid_index(pos);
        if idx < 0 {
            return 0;
        }
        match faction {
            Faction::Blue => self.blue_count[idx as usize],
            Faction::Red => self.red_count[idx as usize],
        }
    }

    fn units_at(&self, pos: Axial, faction: Faction) -> Vec<usize> {
        let idx = self.grid_index(pos);
        if idx < 0 {
            return Vec::new();
        }
        match faction {
            Faction::Blue => self.blue_units[idx as usize].clone(),
            Faction::Red => self.red_units[idx as usize].clone(),
        }
    }

    // ------------------------------------------------------------ 随机

    fn roll_damage_factor(&mut self) -> f64 {
        if self.disable_variance {
            return 1.0;
        }
        match self.rng.as_mut() {
            None => 1.0,
            Some(r) => 0.90 + r.float64() * 0.20,
        }
    }

    fn roll_jitter(&mut self, scale: f64) -> f64 {
        if self.disable_variance {
            return 0.0;
        }
        match self.rng.as_mut() {
            None => 0.0,
            Some(r) => (r.float64() * 2.0 - 1.0) * scale,
        }
    }

    fn add_log(&mut self, msg: String) {
        let entry = format!("[{}] {}", battle_clock(self.tick), msg);
        self.logs.insert(0, entry);
        if self.logs.len() > 60 {
            self.logs.truncate(60);
        }
    }

    // ------------------------------------------------------------ 快照

    pub fn per_side_count(&self) -> i32 {
        if self.per_side > 0 {
            self.per_side
        } else {
            (self.units.len() / 2) as i32
        }
    }

    pub fn snapshot(&mut self) -> GameState<'_> {
        self.snapshot_with(false)
    }

    /// 轻量快照：不带完整格子数据，只带每格控制方字符串（网页推进回合时用，体积小很多）。
    pub fn snapshot_lite(&mut self) -> GameState<'_> {
        self.snapshot_with(true)
    }

    fn snapshot_with(&mut self, lite: bool) -> GameState<'_> {
        self.rebuild_occupancy();
        let mut blue_units = 0;
        let mut red_units = 0;
        let mut blue_str = 0.0;
        let mut red_str = 0.0;
        for u in &self.units {
            match u.faction {
                Faction::Blue => {
                    blue_units += 1;
                    blue_str += u.strength;
                }
                Faction::Red => {
                    red_units += 1;
                    red_str += u.strength;
                }
            }
        }
        let mut templates = BTreeMap::new();
        templates.insert("infantry", INFANTRY.clone());
        templates.insert("artillery", ARTILLERY.clone());
        GameState {
            match_id: self.match_id.clone(),
            mode: self.mode,
            blue_ai: self.blue_ai,
            red_ai: self.red_ai,
            doctrines: all_doctrines(),
            scenario_title: self.scenario_title.clone(),
            units_per_side: self.per_side_count(),
            scenario_desc: self.scenario_desc.clone(),
            morale_active: false,
            cols: self.cols,
            rows: self.rows,
            tick: self.tick,
            winner: self.winner,
            win_reason: self.win_reason.clone(),
            settled: self.settled,
            blue_units,
            red_units,
            blue_strength: (blue_str as f64).round() as i64,
            red_strength: (red_str as f64).round() as i64,
            blue_lost: self.blue_lost,
            red_destroyed: self.red_destroyed,
            started_at: self.started_at.clone(),
            tiles: if lite { None } else { Some(&self.tiles) },
            tile_ctrl: if lite {
                Some(self.tiles.iter().map(|t| if t.controller == Faction::Blue { 'b' } else { 'r' }).collect())
            } else {
                None
            },
            templates,
            units: &self.units,
            events: &self.events,
            logs: &self.logs,
        }
    }

    pub fn set_doctrines(&mut self, blue: &str, red: &str) -> GameState<'_> {
        if !blue.is_empty() {
            self.blue_ai = Doctrine::normalize(blue, self.blue_ai);
        }
        if !red.is_empty() {
            self.red_ai = Doctrine::normalize(red, self.red_ai);
        }
        if self.mode == GameMode::Eve {
            self.add_log(format!("战术流派更新：蓝方【{}】 vs 红方【{}】", self.blue_ai.name(), self.red_ai.name()));
        } else {
            self.add_log(format!("红方 AI 战术切换为：【{}】", self.red_ai.name()));
        }
        self.snapshot()
    }

    pub fn surrender(&mut self) -> GameState<'_> {
        if self.winner.is_none() {
            self.winner = Some(Faction::Red);
            self.win_reason = "蓝方主动收兵停战，本局结束。".to_string();
            self.add_log(self.win_reason.clone());
        }
        self.snapshot()
    }

    // ------------------------------------------------------------ 寻路与命令

    fn plan_path(&mut self, pos: Axial, faction: Faction, goal: Axial, crowd_weight: i32) -> Vec<Axial> {
        let (enemy_cnt, own_cnt) = if faction == Faction::Blue {
            (&self.red_count, &self.blue_count)
        } else {
            (&self.blue_count, &self.red_count)
        };
        self.scratch
            .find_path_cells(self.cols, self.rows, pos, goal, enemy_cnt, own_cnt, crowd_weight, if faction == Faction::Red { 3 } else { 0 })
    }

    /// 供外部指挥官使用的寻路（与引擎内部同一套 A*：绕开敌占格、避开己方拥挤处）。
    pub fn find_route(&mut self, pos: Axial, faction: Faction, goal: Axial) -> Vec<Axial> {
        self.plan_path(pos, faction, goal, 4)
    }

    pub fn issue_order(&mut self, unit_ids: &[String], target: Axial, hold: bool) -> Result<GameState<'_>, String> {
        if self.mode == GameMode::Eve {
            return Err("当前为 AI vs AI 观战模式，部队由双方 AI 自动指挥".into());
        }
        if unit_ids.is_empty() {
            return Err("未指定任何部队".into());
        }
        if !hold && self.tile_idx(target).is_none() {
            return Err("目标坐标超出战区范围".into());
        }
        self.rebuild_occupancy();
        let id_set: HashSet<&str> = unit_ids.iter().map(|s| s.as_str()).collect();
        let mut ordered = 0;
        let mut inf_idx: Vec<usize> = Vec::new();
        for i in 0..self.units.len() {
            if !id_set.contains(self.units[i].id.as_str()) || self.units[i].strength <= 0.0 {
                continue;
            }
            if self.units[i].faction != Faction::Blue {
                return Err("只能指挥蓝方部队".into());
            }
            ordered += 1;
            if hold || target == self.units[i].pos {
                let u = &mut self.units[i];
                u.path.clear();
                u.bombard_target = None;
                u.move_progress = 0;
                u.move_required = 0;
                continue;
            }
            if self.units[i].kind == UnitKind::Infantry {
                inf_idx.push(i);
                continue;
            }
            self.assign_target(i, target);
        }
        if inf_idx.len() == 1 {
            self.assign_target(inf_idx[0], target);
        } else if inf_idx.len() > 1 {
            self.assign_group_slots(&inf_idx, target);
        }
        if ordered == 0 {
            return Err("未找到指定的存活部队".into());
        }
        Ok(self.snapshot())
    }

    /// 一组步兵下同一命令时自动分散站位。
    fn assign_group_slots(&mut self, idxs: &[usize], target: Axial) {
        let enemy = Faction::Red;
        let enemy_at = self.faction_count_at(target, enemy) > 0;
        struct Slot {
            pos: Axial,
            load: i32,
            adj: bool,
            attack: Axial,
            pref: i32,
        }
        let need = (idxs.len() as i32 + GROUP_SLOT_CAP - 1) / GROUP_SLOT_CAP;
        let mut slots: Vec<Slot> = Vec::new();
        if enemy_at {
            // 进攻“那一片”
            let mut seen: HashSet<Axial> = HashSet::new();
            for ring in 0..=GROUP_ASSAULT_RADIUS {
                for dq in -ring..=ring {
                    let lo = i32::max(-ring, -dq - ring);
                    let hi = i32::min(ring, -dq + ring);
                    for dr in lo..=hi {
                        let e = Axial { q: target.q + dq, r: target.r + dr };
                        if hex_distance(target, e) != ring || self.faction_count_at(e, enemy) == 0 {
                            continue;
                        }
                        for nb in e.neighbors() {
                            if seen.contains(&nb) || self.grid_index(nb) < 0 || self.faction_count_at(nb, enemy) > 0 {
                                continue;
                            }
                            seen.insert(nb);
                            slots.push(Slot { pos: nb, load: 0, adj: true, attack: e, pref: ring });
                        }
                    }
                }
            }
        }
        let start_ring = if enemy_at { GROUP_ASSAULT_RADIUS + 1 } else { 0 };
        let mut ring = start_ring;
        while (slots.len() as i32) < need && ring <= 12 {
            for dq in -ring..=ring {
                let lo = i32::max(-ring, -dq - ring);
                let hi = i32::min(ring, -dq + ring);
                for dr in lo..=hi {
                    let p = Axial { q: target.q + dq, r: target.r + dr };
                    if hex_distance(target, p) != ring || self.grid_index(p) < 0 || self.faction_count_at(p, enemy) > 0 {
                        continue;
                    }
                    slots.push(Slot { pos: p, load: 0, adj: false, attack: p, pref: ring });
                }
            }
            ring += 1;
        }
        if slots.is_empty() {
            for &i in idxs {
                self.assign_target(i, target);
            }
            return;
        }
        let mut order: Vec<usize> = idxs.to_vec();
        order.sort_by_key(|&i| hex_distance(self.units[i].pos, target)); // 稳定排序
        for i in order {
            let upos = self.units[i].pos;
            let mut best: i32 = -1;
            let mut best_cost = i32::MAX;
            for (k, sl) in slots.iter().enumerate() {
                if sl.load >= GROUP_SLOT_CAP {
                    continue;
                }
                let c = hex_distance(upos, sl.pos) * 10 + sl.load * 15 + sl.pref * 8;
                if c < best_cost {
                    best = k as i32;
                    best_cost = c;
                }
            }
            if best < 0 {
                for (k, sl) in slots.iter().enumerate() {
                    if best < 0 || sl.load < slots[best as usize].load {
                        best = k as i32;
                    }
                }
            }
            let b = best as usize;
            slots[b].load += 1;
            let (spos, adj, attack) = (slots[b].pos, slots[b].adj, slots[b].attack);
            let faction = self.units[i].faction;
            let mut path = self.plan_path(upos, faction, spos, 0);
            if adj {
                path.push(attack);
            }
            let u = &mut self.units[i];
            u.bombard_target = None;
            if path.is_empty() {
                u.path.clear();
                u.move_progress = 0;
                u.move_required = 0;
                continue;
            }
            if u.path.is_empty() || u.path[0] != path[0] {
                u.move_progress = 0;
            }
            u.path = path;
            u.move_required = HEX_MOVE_COST;
        }
    }

    fn assign_target(&mut self, i: usize, target: Axial) {
        let (kind, faction, pos) = (self.units[i].kind, self.units[i].faction, self.units[i].pos);
        let t = tpl(kind);
        let has_enemy = self.faction_count_at(target, faction.enemy()) > 0;
        let dist = hex_distance(pos, target);
        if kind == UnitKind::Artillery && has_enemy && dist >= 2 && dist <= t.range {
            let u = &mut self.units[i];
            u.bombard_target = Some(target);
            u.path.clear();
            u.move_progress = 0;
            u.move_required = 0;
            return;
        }
        self.units[i].bombard_target = None;
        let path = self.plan_path(pos, faction, target, 0);
        if path.is_empty() {
            return;
        }
        let u = &mut self.units[i];
        if u.path.is_empty() || u.path[0] != path[0] {
            u.move_progress = 0;
        }
        u.path = path;
        u.move_required = HEX_MOVE_COST;
    }

    // ------------------------------------------------------------ 外部指挥（对战进程）

    /// 由一组部队直接构造世界（外部指挥官用它在自己进程里还原局面、运行 AI）。
    pub fn from_units(mode: GameMode, cols: i32, rows: i32, tick: i32, per_side: i32, units: Vec<Unit>, s1: u64, s2: u64) -> World {
        let mut tiles = Vec::with_capacity((cols * rows) as usize);
        for r in 0..rows {
            for c in 0..cols {
                tiles.push(Tile {
                    pos: offset_to_axial(c, r),
                    col: c,
                    row: r,
                    controller: if c < cols / 2 { Faction::Blue } else { Faction::Red },
                    dug: [0; 6],
                });
            }
        }
        let mut w = World {
            match_id: String::new(),
            mode,
            blue_ai: Doctrine::Balanced,
            red_ai: Doctrine::Balanced,
            per_side,
            scenario_title: String::new(),
            scenario_desc: String::new(),
            cols,
            rows,
            tick,
            winner: None,
            win_reason: String::new(),
            settled: false,
            blue_lost: 0,
            red_destroyed: 0,
            hq_hold: [0, 0],
            started_at: String::new(),
            tiles,
            units,
            events: Vec::new(),
            logs: Vec::new(),
            rng: Some(Pcg::new(s1, s2)),
            disable_variance: false,
            ai_external: false,
            blue_count: Vec::new(),
            red_count: Vec::new(),
            blue_units: Vec::new(),
            red_units: Vec::new(),
            scratch: PathScratch::default(),
        };
        w.rebuild_index();
        w.rebuild_occupancy();
        w
    }

    /// 执行外部指挥官给 `faction` 下达的命令；只能指挥本方存活部队。返回被拒绝或被截断的命令说明。
    pub fn apply_orders(&mut self, faction: Faction, orders: &[Order]) -> Vec<String> {
        self.rebuild_occupancy();
        let mut rejected = Vec::new();
        let index: std::collections::HashMap<String, usize> =
            self.units.iter().enumerate().map(|(i, u)| (u.id.clone(), i)).collect();
        for o in orders {
            let Some(&i) = index.get(&o.unit) else {
                rejected.push(format!("{}：部队不存在或已覆没", o.unit));
                continue;
            };
            if self.units[i].faction != faction || self.units[i].strength <= 0.0 {
                rejected.push(format!("{}：不是本方存活部队", o.unit));
                continue;
            }
            if o.hold {
                let u = &mut self.units[i];
                u.path.clear();
                u.bombard_target = None;
                u.move_progress = 0;
                u.move_required = 0;
            } else if let Some(b) = o.bombard {
                let (kind, pos) = (self.units[i].kind, self.units[i].pos);
                let d = hex_distance(pos, b);
                if kind != UnitKind::Artillery {
                    rejected.push(format!("{}：只有炮兵能炮击", o.unit));
                } else if d < 2 || d > tpl(kind).range {
                    rejected.push(format!("{}：目标距离 {} 不在 2..={} 内", o.unit, d, tpl(kind).range));
                } else if self.faction_count_at(b, faction.enemy()) == 0 {
                    rejected.push(format!("{}：目标格没有敌军", o.unit));
                } else {
                    let u = &mut self.units[i];
                    u.bombard_target = Some(b);
                    u.path.clear();
                    u.move_progress = 0;
                    u.move_required = 0;
                }
            } else if let Some(p) = &o.path {
                let mut cur = self.units[i].pos;
                // 命令迟到时部队可能已沿这条路线走了几步：若路线里含当前位置，跳过已走过的那一段
                let p: &[Axial] = match p.iter().position(|&x| x == cur) {
                    Some(k) => &p[k + 1..],
                    None => p,
                };
                let mut ok: Vec<Axial> = Vec::with_capacity(p.len());
                for &step in p {
                    if hex_distance(cur, step) != 1 || self.grid_index(step) < 0 {
                        rejected.push(format!("{}：路线第 {} 步 ({},{}) 不相邻或越界，已截断", o.unit, ok.len() + 1, step.q, step.r));
                        break;
                    }
                    ok.push(step);
                    cur = step;
                }
                let u = &mut self.units[i];
                u.bombard_target = None;
                if ok.is_empty() {
                    u.path.clear();
                    u.move_progress = 0;
                    u.move_required = 0;
                } else {
                    if u.path.is_empty() || u.path[0] != ok[0] {
                        u.move_progress = 0;
                    }
                    u.path = ok;
                    u.move_required = HEX_MOVE_COST;
                }
            } else if let Some(t) = o.move_to {
                if self.grid_index(t) < 0 {
                    rejected.push(format!("{}：目标 ({},{}) 越界", o.unit, t.q, t.r));
                } else if t == self.units[i].pos {
                    let u = &mut self.units[i];
                    u.path.clear();
                    u.bombard_target = None;
                    u.move_progress = 0;
                    u.move_required = 0;
                } else {
                    self.assign_target(i, t);
                }
            } else {
                rejected.push(format!("{}：空命令（hold / bombard / path / move 至少给一个）", o.unit));
            }
        }
        rejected
    }

    /// 在本世界里为 `faction` 运行内置 AI 流派，并把它对路线 / 炮击目标的改动翻译成外部命令。
    /// 自带 AI 指挥官进程就是用它出招的。
    pub fn plan_ai_orders(&mut self, faction: Faction, doctrine: Doctrine) -> Vec<Order> {
        self.rebuild_occupancy();
        let before: Vec<(Vec<Axial>, Option<Axial>)> =
            self.units.iter().map(|u| (u.path.clone(), u.bombard_target)).collect();
        self.run_faction_ai(faction, doctrine);
        let mut orders = Vec::new();
        for (i, u) in self.units.iter().enumerate() {
            if u.faction != faction || u.strength <= 0.0 {
                continue;
            }
            let (bp, bb) = &before[i];
            if u.bombard_target.is_some() {
                if u.bombard_target != *bb {
                    orders.push(Order { unit: u.id.clone(), bombard: u.bombard_target, ..Default::default() });
                }
            } else if u.path != *bp || bb.is_some() {
                if u.path.is_empty() {
                    orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
                } else {
                    orders.push(Order { unit: u.id.clone(), path: Some(u.path.clone()), ..Default::default() });
                }
            }
        }
        orders
    }

    // ------------------------------------------------------------ 推进一回合

    /// 推进 1 回合并返回完整快照。
    pub fn step(&mut self) -> GameState<'_> {
        self.advance();
        self.snapshot()
    }

    /// 只推进、不生成快照；连续推进多回合时只需在最后取一次快照。
    pub fn advance(&mut self) {
        if self.winner.is_some() {
            return;
        }
        self.tick += 1;
        self.events.clear();
        self.rebuild_occupancy();

        if !self.ai_external && self.mode != GameMode::Ext {
            if self.mode == GameMode::Eve {
                self.run_faction_ai(Faction::Blue, self.blue_ai);
            }
            self.run_faction_ai(Faction::Red, self.red_ai);
        }

        self.check_ranged_standoff();
        self.update_entrenchment();
        self.rebuild_occupancy();

        let mut engaged = vec![false; self.units.len()];
        let mut suppressed = vec![false; self.units.len()];
        let mut slowed = vec![false; self.units.len()];
        self.resolve_ranged_bombardments(&mut engaged, &mut suppressed, &mut slowed);
        self.refresh_unit_entrench(); // 炮击拆掉的工事本回合近战就生效
        self.resolve_melee_combats(&mut engaged, &suppressed);
        self.prune_destroyed_units(&mut engaged, &mut suppressed, &mut slowed);
        self.rebuild_occupancy();
        self.resolve_movement(&engaged, &suppressed, &slowed);
        self.rebuild_occupancy();
        self.check_victory();
    }

    /// 战壕（地图属性、有朝向）：格子里有部队停着不动（没有行军路线），就朝最近的敌军方向
    /// （看不到敌军就朝敌方大本营）往深里挖，每回合每格 +1。跟谁占着无关，易手不清零。
    fn update_entrenchment(&mut self) {
        for u in self.units.iter_mut() {
            u.still = if u.path.is_empty() { (u.still + 1).min(1_000_000) } else { 0 };
        }
        let cap = ENTRENCH_MAX;
        let mut digging: Vec<Option<Faction>> = vec![None; self.tiles.len()];
        for u in self.units.iter().filter(|u| u.strength > 0.0 && u.path.is_empty()) {
            if let Some(ti) = self.tile_idx(u.pos) {
                digging[ti] = Some(u.faction);
            }
        }
        for ti in 0..self.tiles.len() {
            let Some(f) = digging[ti] else { continue };
            let pos = self.tiles[ti].pos;
            let foe = self
                .units
                .iter()
                .filter(|e| e.faction != f && e.strength > 0.0)
                .min_by_key(|e| (hex_distance(e.pos, pos), e.pos.q, e.pos.r))
                .map(|e| e.pos)
                .unwrap_or_else(|| headquarters(self.cols, self.rows, f.enemy()));
            if let Some(d) = hex_dir_toward(pos, foe) {
                let t = &mut self.tiles[ti];
                t.dug[d] = (t.dug[d] + 1).min(cap);
            }
        }
        self.refresh_unit_entrench();
    }

    /// 每个连的战壕等级（显示、AI 估算用）= 所在格工事最深的一级（停着才算）。
    /// 实际结算按来袭方向：近战、步兵直射看攻击方从哪面来，炮击不分方向。
    fn refresh_unit_entrench(&mut self) {
        let cols = self.cols;
        let rows = self.rows;
        for u in self.units.iter_mut() {
            if u.strength <= 0.0 {
                continue;
            }
            let (c, r) = axial_to_offset(u.pos);
            let t = (c >= 0 && r >= 0 && c < cols && r < rows).then(|| &self.tiles[(r * cols + c) as usize]);
            match t {
                Some(t) if u.path.is_empty() => {
                    u.entrench = trench_max(&t.dug);
                    u.dug_ticks = u.entrench;
                }
                _ => {
                    u.dug_ticks = 0;
                    u.entrench = 0;
                }
            }
        }
    }

    /// 守在 `pos` 的连（停着）对从 `from` 来的攻击有几级工事。
    fn trench_vs(&self, unit: usize, from: Axial) -> i32 {
        let u = &self.units[unit];
        if !u.path.is_empty() {
            return 0;
        }
        match (self.tile_idx(u.pos), hex_dir_toward(u.pos, from)) {
            (Some(ti), Some(d)) => trench_from(&self.tiles[ti].dug, d),
            _ => 0,
        }
    }

    /// 直接设定某一格的工事，四面都挖（测试与工具用）。
    pub fn fortify(&mut self, pos: Axial, ticks: i32) {
        if let Some(ti) = self.tile_idx(pos) {
            self.tiles[ti].dug = [ticks; 6];
        }
        self.refresh_unit_entrench();
    }

    /// 直接设定某一格朝某个方向的工事（测试与工具用）。
    pub fn fortify_dir(&mut self, pos: Axial, dir: usize, ticks: i32) {
        if let Some(ti) = self.tile_idx(pos) {
            self.tiles[ti].dug = [0; 6];
            self.tiles[ti].dug[dir % 6] = ticks;
        }
        self.refresh_unit_entrench();
    }

    fn check_ranged_standoff(&mut self) {
        for i in 0..self.units.len() {
            let (strength, kind, faction, pos) =
                (self.units[i].strength, self.units[i].kind, self.units[i].faction, self.units[i].pos);
            if strength <= 0.0 || self.units[i].path.is_empty() {
                continue;
            }
            let t = tpl(kind);
            if kind != UnitKind::Artillery {
                continue;
            }
            let goal = *self.units[i].path.last().unwrap();
            let dist = hex_distance(pos, goal);
            if dist >= 2 && dist <= t.range && self.faction_count_at(goal, faction.enemy()) > 0 {
                let u = &mut self.units[i];
                u.bombard_target = Some(goal);
                u.path.clear();
                u.move_progress = 0;
                u.move_required = 0;
            }
        }
    }

    /// 步兵在 [2, rng] 格内最近的敌占格（同距取遍历序靠前者）；
    /// 若本回合即将在相邻格发起近战（下一步就是敌占相邻格），则不开火。
    fn infantry_fire_target(&self, i: usize, rng: i32) -> Option<Axial> {
        let u = &self.units[i];
        let enemy = u.faction.enemy();
        if !u.path.is_empty() && hex_distance(u.pos, u.path[0]) == 1 && self.faction_count_at(u.path[0], enemy) > 0 {
            return None;
        }
        let mut best_dist = 999;
        let mut best = None;
        // 红方逆序扫描（相对偏移取反），与中心对称部署配合使双方取舍对称
        let sgn = if u.faction == Faction::Red { -1 } else { 1 };
        for dq0 in -rng..=rng {
            let lo = i32::max(-rng, -dq0 - rng);
            let hi = i32::min(rng, -dq0 + rng);
            for dr0 in lo..=hi {
                let (dq, dr) = (sgn * dq0, sgn * dr0);
                let p = Axial { q: u.pos.q + dq, r: u.pos.r + dr };
                let d = hex_distance(u.pos, p);
                if d < 2 || d > rng || d >= best_dist {
                    continue;
                }
                if self.faction_count_at(p, enemy) > 0 {
                    best_dist = d;
                    best = Some(p);
                }
            }
        }
        best
    }

    /// 被炮击命中的部队记入 suppressed（压制：本回合行军速度 -1），而不是 engaged（原地不动）。
    fn resolve_ranged_bombardments(&mut self, engaged: &mut [bool], suppressed: &mut [bool], slowed: &mut [bool]) {
        struct Group {
            target: Axial,
            shooters: Vec<usize>,
            shooter_faction: Faction,
            fire: bool, // 步兵火力（2 格压制射击，不使射手停步、威力打折）
        }
        let mut groups: BTreeMap<String, Group> = BTreeMap::new();

        for i in 0..self.units.len() {
            if self.units[i].strength <= 0.0 {
                continue;
            }
            let t = tpl(self.units[i].kind);
            if t.range < 2 {
                continue;
            }
            let (upos, ufaction) = (self.units[i].pos, self.units[i].faction);
            let is_inf = self.units[i].kind != UnitKind::Artillery;
            let mut target_pos: Option<Axial> = None;
            if is_inf {
                target_pos = self.infantry_fire_target(i, t.range);
            } else if let Some(bt) = self.units[i].bombard_target {
                let d = hex_distance(upos, bt);
                if d >= 2 && d <= t.range && self.faction_count_at(bt, ufaction.enemy()) > 0 {
                    target_pos = Some(bt);
                } else {
                    self.units[i].bombard_target = None;
                }
            }
            if !is_inf && target_pos.is_none() && self.units[i].path.is_empty() {
                let mut best_dist = 999;
                for e in &self.units {
                    if e.strength <= 0.0 || e.faction == ufaction {
                        continue;
                    }
                    let d = hex_distance(upos, e.pos);
                    if d >= 2 && d <= t.range && d < best_dist {
                        best_dist = d;
                        target_pos = Some(e.pos);
                    }
                }
            }
            let Some(tp) = target_pos else { continue };
            if !is_inf {
                engaged[i] = true;
            }
            let mut key = format!("{}:{},{}", ufaction.key(), tp.q, tp.r);
            if is_inf {
                key.push_str(":i");
            }
            groups
                .entry(key)
                .or_insert(Group { target: tp, shooters: Vec::new(), shooter_faction: ufaction, fire: is_inf })
                .shooters
                .push(i);
        }

        // 同时开火：先按本阶段开始时的兵力算出每一轮齐射的伤害（随机数按键序抽取），再统一扣血。
        struct Volley {
            target: Axial,
            shooters: usize,
            faction: Faction,
            fire: bool,
            hits: Vec<(usize, f64)>, // 炮击：格内每个存活的连各吃一份；步兵火力：只打兵力最高的连
            /// 步兵火力里有展开的射手：目标本回合减速 1（不影响近战反击）
            slowing: bool,
            dmg: f64,
            from_list: Vec<Axial>,
            col: i32,
            row: i32,
        }
        let mut volleys: Vec<Volley> = Vec::with_capacity(groups.len());
        for (_key, g) in groups {
            let alive_defs: Vec<usize> = self
                .units_at(g.target, g.shooter_faction.enemy())
                .into_iter()
                .filter(|&idx| self.units[idx].strength > 0.0)
                .collect();
            if alive_defs.is_empty() {
                continue;
            }
            let def_tile = self.tile_idx(g.target).map(|ti| (self.tiles[ti].col, self.tiles[ti].row));
            let mut lead = alive_defs[0];
            for &idx in &alive_defs[1..] {
                if self.units[idx].strength > self.units[lead].strength {
                    lead = idx;
                }
            }
            let lead_tpl = tpl(self.units[lead].kind);

            // 远程火力逐门结算：每门炮单独与目标防御比、各算一份伤害再相加。
            let mut shot_atk: Vec<f64> = Vec::with_capacity(g.shooters.len());
            let mut from_list: Vec<Axial> = Vec::new();
            let mut from_set: HashSet<Axial> = HashSet::new();
            for &s_idx in &g.shooters {
                let sh = &self.units[s_idx];
                let sh_tpl = tpl(sh.kind);
                let str_ratio = f64::max(0.30, sh.strength / f64::max(1.0, sh_tpl.max_strength));
                if g.fire {
                    shot_atk.push(sh_tpl.attack * str_ratio * sh.attack_penalty * INFANTRY_FIRE_FACTOR);
                } else {
                    shot_atk.push(sh_tpl.attack * str_ratio * sh.attack_penalty);
                }
                if from_set.insert(sh.pos) {
                    from_list.push(sh.pos);
                }
            }

            let def_str_ratio = f64::max(0.25, self.units[lead].strength / f64::max(1.0, lead_tpl.max_strength));
            let eff_def = lead_tpl.defense * def_str_ratio;
            let mut hits: Vec<(usize, f64)> = Vec::new();
            let mut dmg = 0.0;
            if g.fire {
                let mut sum = 0.0;
                for (k, &a) in shot_atk.iter().enumerate() {
                    let lvl = self.trench_vs(lead, self.units[g.shooters[k]].pos);
                    sum += compute_casualties(a, eff_def) * entrench_factor_fire(lvl);
                }
                let d = sum * self.roll_damage_factor();
                hits.push((lead, d));
                dmg = d;
            } else {
                let factor = self.roll_damage_factor(); // 一次齐射只抽一次随机浮动，整格共用
                for &d_idx in &alive_defs {
                    let du = &self.units[d_idx];
                    let dt = tpl(du.kind);
                    let ratio = f64::max(0.25, du.strength / f64::max(1.0, dt.max_strength));
                    let eff = dt.defense * ratio;
                    let mut sum = 0.0;
                    for &a in &shot_atk {
                        sum += compute_casualties(a, eff);
                    }
                    let spread = if du.deployed() { DEPLOYED_ART_FACTOR } else { 1.0 };
                    let d = sum * factor * entrench_factor_art(du.entrench) * spread;
                    hits.push((d_idx, d));
                    dmg += d;
                }
            }
            let (col, row) = def_tile.unwrap_or((0, 0));
            let slowing = g.fire && g.shooters.iter().any(|&k| self.units[k].deployed());
            volleys.push(Volley {
                target: g.target,
                shooters: g.shooters.len(),
                faction: g.shooter_faction,
                fire: g.fire,
                slowing,
                hits,
                dmg,
                from_list,
                col,
                row,
            });
        }

        for v in volleys {
            let mut destroyed_now = 0;
            // 炮击破坏工事：每轮炮击使这一格的挖掘进度倒退 BOMBARD_DIG_LOSS 回合
            if !v.fire {
                if let Some(ti) = self.tile_idx(v.target) {
                    for x in self.tiles[ti].dug.iter_mut() {
                        *x = (*x - BOMBARD_DIG_LOSS).max(0);
                    }
                }
            }
            for &(idx, d) in &v.hits {
                if !v.fire {
                    suppressed[idx] = true;
                }
                if v.slowing {
                    slowed[idx] = true;
                }
                let prev = self.units[idx].strength;
                self.units[idx].strength = f64::max(0.0, self.units[idx].strength - d);
                if prev > 0.0 && self.units[idx].strength <= 0.0 {
                    destroyed_now += 1;
                }
            }

            let side = if v.faction == Faction::Red { "红方" } else { "蓝方" };
            let (dc, dr, dmg) = (v.col, v.row, v.dmg);
            let mut msg = if v.fire {
                format!("【{}火力】{} 个连齐射 ({},{})，杀伤 {:.0}", side, v.shooters, dc, dr, dmg)
            } else {
                format!("【{}炮击】{} 门炮轰击 ({},{})，杀伤 {:.0}", side, v.shooters, dc, dr, dmg)
            };
            if destroyed_now > 0 {
                msg.push_str(&format!("（歼灭 {} 队！）", destroyed_now));
            }
            self.events.push(CombatEvent {
                tick: self.tick,
                kind: "ranged",
                at: v.target,
                from: v.from_list,
                summary: msg.clone(),
                destroyed: destroyed_now,
            });
            if destroyed_now > 0 {
                self.add_log(msg);
            }
        }
    }

    fn resolve_melee_combats(&mut self, engaged: &mut [bool], suppressed: &[bool]) {
        struct Clash {
            target_pos: Axial,
            attacker_faction: Faction,
            attackers: Vec<usize>,
        }
        let mut clashes: BTreeMap<String, Clash> = BTreeMap::new();

        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.strength <= 0.0 || u.path.is_empty() {
                continue;
            }
            let next = u.path[0];
            if hex_distance(u.pos, next) != 1 {
                continue;
            }
            let faction = u.faction;
            if self.faction_count_at(next, faction.enemy()) > 0 {
                engaged[i] = true;
                let key = format!("{}:{},{}", faction.key(), next.q, next.r);
                clashes
                    .entry(key)
                    .or_insert(Clash { target_pos: next, attacker_faction: faction, attackers: Vec::new() })
                    .attackers
                    .push(i);
            }
        }

        // 同时结算：① 按本阶段开始时的兵力算出每处交战的双向伤害（随机数按键序抽取）；
        // ② 统一扣血；③ 再判断各处守军是否被清空并推进。
        struct ClashResult {
            target_pos: Axial,
            attacker_faction: Faction,
            def_indices: Vec<usize>,
            valid_att: Vec<usize>,
            from_positions: Vec<Axial>,
            lead: usize,
            dmg_to_def: f64,
            /// 反击总杀伤（战报用）与每个攻方连各自挨的反击（与 valid_att 一一对应）
            dmg_to_att: f64,
            att_hits: Vec<f64>,
            destroyed_def: i32,
            /// 守军本回合挨了炮击（被压制，反击减半）
            pinned: bool,
        }
        let mut results: Vec<ClashResult> = Vec::with_capacity(clashes.len());
        for (_key, c) in clashes {
            let def_indices: Vec<usize> = self
                .units_at(c.target_pos, c.attacker_faction.enemy())
                .into_iter()
                .filter(|&idx| self.units[idx].strength > 0.0)
                .collect();
            if def_indices.is_empty() {
                continue;
            }
            let mut valid_att: Vec<usize> = Vec::new();
            let mut from_positions: Vec<Axial> = Vec::new();
            let mut dir_set: HashSet<Axial> = HashSet::new();
            for &idx in &c.attackers {
                if self.units[idx].strength > 0.0 {
                    valid_att.push(idx);
                    if dir_set.insert(self.units[idx].pos) {
                        from_positions.push(self.units[idx].pos);
                    }
                }
            }
            if valid_att.is_empty() {
                continue;
            }

            let flank_bonus = 1.0 + 0.20 * (from_positions.len() as f64 - 1.0);

            let mut lead = def_indices[0];
            for &idx in &def_indices[1..] {
                if self.units[idx].strength > self.units[lead].strength {
                    lead = idx;
                }
            }
            let lead_tpl = tpl(self.units[lead].kind);

            // 每个连用自己的攻防结算，不先把攻击或防御加总再套公式（同炮击逐门、直射逐连）：
            // ① 每个攻方连各自的攻击（乘自己的堆叠效率与夹击加成）对守方主守军的防御算一份杀伤，相加；
            //    工事按这个连自己来袭的方向算。
            // ② 守方每个连的反击分别打每一个冲上来的攻方连，各自对它自己的防御算。挤上来的连越多，挨打的也越多。
            let mut def_fire: Vec<f64> = Vec::with_capacity(def_indices.len());
            for &d_idx in &def_indices {
                engaged[d_idx] = true;
                let d = &self.units[d_idx];
                let dt = tpl(d.kind);
                let d_ratio = f64::max(0.25, d.strength / f64::max(1.0, dt.max_strength));
                let pinned = if suppressed.get(d_idx).copied().unwrap_or(false) { SUPPRESSED_RETURN_FIRE } else { 1.0 };
                def_fire.push(dt.attack * d_ratio * d.attack_penalty * pinned);
            }
            let pinned_def = def_indices.iter().any(|&d| suppressed.get(d).copied().unwrap_or(false));

            let lead_def_ratio = f64::max(0.25, self.units[lead].strength / f64::max(1.0, lead_tpl.max_strength));
            let eff_def = lead_tpl.defense * lead_def_ratio;

            let mut raw_to_def = 0.0;
            let mut raw_to_att: Vec<f64> = Vec::with_capacity(valid_att.len());
            for &idx in &valid_att {
                let att = &self.units[idx];
                let at = tpl(att.kind);
                let str_ratio = f64::max(0.25, att.strength / f64::max(1.0, at.max_strength));
                let atk = at.attack * str_ratio * att.attack_penalty * flank_bonus;
                raw_to_def += compute_casualties(atk, eff_def) * entrench_factor(self.trench_vs(lead, att.pos));
                let my_def = at.defense * str_ratio;
                raw_to_att.push(def_fire.iter().map(|&f| compute_casualties(f, my_def)).sum::<f64>());
            }
            let dmg_to_def = raw_to_def * self.roll_damage_factor();
            let back = self.roll_damage_factor();
            let att_hits: Vec<f64> = raw_to_att.iter().map(|x| x * back).collect();
            let dmg_to_att: f64 = att_hits.iter().sum();
            results.push(ClashResult {
                target_pos: c.target_pos,
                attacker_faction: c.attacker_faction,
                def_indices,
                valid_att,
                from_positions,
                lead,
                dmg_to_def,
                dmg_to_att,
                att_hits,
                destroyed_def: 0,
                pinned: pinned_def,
            });
        }

        for r in results.iter_mut() {
            let prev = self.units[r.lead].strength;
            self.units[r.lead].strength = f64::max(0.0, self.units[r.lead].strength - r.dmg_to_def);
            if prev > 0.0 && self.units[r.lead].strength <= 0.0 {
                r.destroyed_def = 1;
            }
            for (k, &a_idx) in r.valid_att.iter().enumerate() {
                let att = &mut self.units[a_idx];
                att.strength = f64::max(0.0, att.strength - r.att_hits[k] * entrench_factor(att.entrench));
            }
        }

        for r in results {
            let def_tile = self
                .tile_idx(r.target_pos)
                .map(|ti| (ti, self.tiles[ti].col, self.tiles[ti].row));
            let any_def_left = r.def_indices.iter().any(|&d| self.units[d].strength > 0.0);
            let (dcol, drow) = def_tile.map(|(_, c, r)| (c, r)).unwrap_or((0, 0));
            if !any_def_left {
                let mut advanced = 0;
                for &a_idx in &r.valid_att {
                    let att = &mut self.units[a_idx];
                    if att.strength <= 0.0 {
                        continue;
                    }
                    att.pos = r.target_pos;
                    att.move_progress = 0;
                    if !att.path.is_empty() && att.path[0] == r.target_pos {
                        att.path.remove(0);
                    }
                    att.move_required = if !att.path.is_empty() { HEX_MOVE_COST } else { 0 };
                    advanced += 1;
                }
                if advanced > 0 {
                    if let Some((ti, _, _)) = def_tile {
                        self.tiles[ti].controller = r.attacker_faction;
                    }
                }
                let msg = format!("【突破夺格】{} 路步兵清空 ({},{}) 守军并推进！", r.from_positions.len(), dcol, drow);
                self.add_log(msg.clone());
                self.events.push(CombatEvent {
                    tick: self.tick,
                    kind: "melee",
                    at: r.target_pos,
                    from: r.from_positions,
                    summary: msg,
                    destroyed: r.destroyed_def,
                });
            } else {
                let lvl = r.from_positions.iter().map(|&p| self.trench_vs(r.lead, p)).max().unwrap_or(0);
                let mut trench = if lvl > 0 { format!("，守军据壕固守（工事 {}）", lvl) } else { String::new() };
                if r.pinned {
                    trench.push_str("，守军被炮火压制、反击减半");
                }
                self.events.push(CombatEvent {
                    tick: self.tick,
                    kind: "melee",
                    at: r.target_pos,
                    from: r.from_positions,
                    summary: format!("近战 ({},{})：杀伤 {:.0} / 反击 {:.0}{}", dcol, drow, r.dmg_to_def, r.dmg_to_att, trench),
                    destroyed: r.destroyed_def,
                });
            }
        }
    }

    fn prune_destroyed_units(&mut self, engaged: &mut Vec<bool>, suppressed: &mut Vec<bool>, slowed: &mut Vec<bool>) {
        let old_units = std::mem::take(&mut self.units);
        let old_engaged = std::mem::take(engaged);
        let old_suppressed = std::mem::take(suppressed);
        let old_slowed = std::mem::take(slowed);
        let mut alive: Vec<Unit> = Vec::with_capacity(old_units.len());
        for (i, u) in old_units.into_iter().enumerate() {
            if u.strength > 0.0 {
                alive.push(u);
                engaged.push(old_engaged[i]);
                suppressed.push(old_suppressed[i]);
                slowed.push(old_slowed[i]);
                continue;
            }
            let (col, row) = match self.tile_idx(u.pos) {
                Some(ti) => (self.tiles[ti].col, self.tiles[ti].row),
                None => (0, 0),
            };
            if u.faction == Faction::Blue {
                self.blue_lost += 1;
                self.add_log(format!("【蓝方战损】{} 在 ({},{}) 覆没！", u.name, col, row));
            } else {
                self.red_destroyed += 1;
                self.add_log(format!("【红方战损】{} 在 ({},{}) 被全歼！", u.name, col, row));
            }
        }
        self.units = alive;
    }

    /// 同时移动：敌方占用判断与重新寻路都基于本阶段开始时的占位；
    /// 同一回合敌我双方都要进入的同一空格，双方都不进。
    fn resolve_movement(&mut self, engaged: &[bool], suppressed: &[bool], slowed: &[bool]) {
        // 控制区：展开的步兵连相邻 6 格（本格不算，本格有它就是敌占格），按阵营记
        let n = (self.cols * self.rows) as usize;
        let mut zoc = [vec![false; n], vec![false; n]];
        for u in self.units.iter().filter(|u| u.strength > 0.0 && u.kind == UnitKind::Infantry && u.deployed()) {
            let side = if u.faction == Faction::Blue { 0 } else { 1 };
            for d in AXIAL_DIRS.iter() {
                let c = grid_cell(Axial { q: u.pos.q + d.q, r: u.pos.r + d.r }, self.cols, self.rows);
                if c >= 0 {
                    zoc[side][c as usize] = true;
                }
            }
        }
        let mut moves: Vec<(usize, Axial, i32)> = Vec::new();
        for i in 0..self.units.len() {
            if self.units[i].strength <= 0.0 || engaged[i] || self.units[i].path.is_empty() {
                continue;
            }
            let mut next = self.units[i].path[0];
            let (pos, faction, kind) = (self.units[i].pos, self.units[i].faction, self.units[i].kind);
            if hex_distance(pos, next) != 1 {
                let goal = *self.units[i].path.last().unwrap();
                let path = self.plan_path(pos, faction, goal, 0);
                let u = &mut self.units[i];
                u.path = path;
                u.move_progress = 0;
                if u.path.is_empty() {
                    u.move_required = 0;
                    continue;
                }
                next = u.path[0];
            }
            if self.faction_count_at(next, faction.enemy()) > 0 {
                continue;
            }
            let t = tpl(kind);
            // 在敌方控制区里挪到另一个敌方控制区格：要挤过去，行军进度翻倍
            let foe = if faction == Faction::Blue { 1 } else { 0 };
            let in_zoc = |a: Axial| {
                let c = grid_cell(a, self.cols, self.rows);
                c >= 0 && zoc[foe][c as usize]
            };
            let cost = if in_zoc(pos) && in_zoc(next) { HEX_MOVE_COST * ZOC_MOVE_MULT } else { HEX_MOVE_COST };
            let u = &mut self.units[i];
            u.move_required = cost;
            // 炮火压制、展开步兵的火力：减速而不钉死（步兵 3→2，炮兵 2→1）
            u.move_progress += if suppressed[i] || slowed[i] { t.speed - 1 } else { t.speed };
            if u.move_progress >= cost {
                moves.push((i, next, grid_cell(next, self.cols, self.rows)));
            }
        }

        let mut claim: std::collections::HashMap<i32, u8> = std::collections::HashMap::with_capacity(moves.len());
        for &(i, _, cell) in &moves {
            let bit = if self.units[i].faction == Faction::Blue { 1 } else { 2 };
            *claim.entry(cell).or_insert(0) |= bit;
        }
        for (i, next, cell) in moves {
            let faction = self.units[i].faction;
            if claim.get(&cell).copied() == Some(3) {
                let speed = tpl(self.units[i].kind).speed;
                self.units[i].move_progress = self.units[i].move_required - speed;
                continue;
            }
            {
                let u = &mut self.units[i];
                u.pos = next;
                u.move_progress -= u.move_required;
                u.path.remove(0);
                if !u.path.is_empty() {
                    u.move_required = HEX_MOVE_COST;
                } else {
                    u.move_progress = 0;
                    u.move_required = 0;
                }
            }
            if let Some(ti) = self.tile_idx(next) {
                if self.tiles[ti].controller != faction {
                    self.tiles[ti].controller = faction;
                }
            }
        }
    }

    fn check_victory(&mut self) {
        // 攻占大本营：有部队站在敌方大本营上（守军被清空后才能开进去），并连续守满 HQ_HOLD_TICKS 回合
        let hq_b = headquarters(self.cols, self.rows, Faction::Blue);
        let hq_r = headquarters(self.cols, self.rows, Faction::Red);
        let blue_on = self.units.iter().any(|u| u.faction == Faction::Blue && u.pos == hq_r);
        let red_on = self.units.iter().any(|u| u.faction == Faction::Red && u.pos == hq_b);
        for (k, on, who, whose) in [(0usize, blue_on, "蓝方", "红方"), (1, red_on, "红方", "蓝方")] {
            let before = self.hq_hold[k];
            self.hq_hold[k] = if on { before + 1 } else { 0 };
            if on && before == 0 {
                self.add_log(format!("【大本营告急】{who}部队开进{whose}大本营，再守 {} 即获胜！", battle_elapsed(HQ_HOLD_TICKS)));
            } else if !on && before > 0 {
                self.add_log(format!("【大本营收复】{whose}夺回大本营（{who}守了 {}）", battle_elapsed(before)));
            }
        }
        let blue_took = self.hq_hold[0] >= HQ_HOLD_TICKS;
        let red_took = self.hq_hold[1] >= HQ_HOLD_TICKS;
        if blue_took != red_took {
            let f = if blue_took { Faction::Blue } else { Faction::Red };
            let (who, whose) = if blue_took { ("蓝方", "红方") } else { ("红方", "蓝方") };
            self.winner = Some(f);
            self.win_reason = format!("{who}攻占{whose}大本营并守住 {}，赢得会战！", battle_elapsed(HQ_HOLD_TICKS));
            self.add_log(self.win_reason.clone());
            return;
        }
        let mut blue_alive = 0;
        let mut red_alive = 0;
        for u in &self.units {
            match u.faction {
                Faction::Blue => blue_alive += 1,
                Faction::Red => red_alive += 1,
            }
        }
        let n = self.per_side_count();
        if red_alive == 0 && blue_alive == 0 {
            self.winner = Some(Faction::Red);
            self.win_reason = "双方同归于尽，场上无存活部队。".to_string();
            self.add_log(self.win_reason.clone());
            return;
        }
        if red_alive == 0 {
            self.winner = Some(Faction::Blue);
            self.win_reason = format!("蓝方【{}】全歼红方全部 {} 个连，赢得会战！", self.blue_ai.name(), n);
            if self.mode == GameMode::Pve || self.mode == GameMode::Ext {
                self.win_reason = format!("蓝方全歼红方全部 {} 个连，赢得会战胜利！", n);
            }
            self.add_log(self.win_reason.clone());
            return;
        }
        if blue_alive == 0 {
            self.winner = Some(Faction::Red);
            self.win_reason = if self.mode == GameMode::Ext {
                format!("红方全歼蓝方全部 {} 个连，赢得会战！", n)
            } else {
                format!("红方【{}】全歼蓝方全部 {} 个连，赢得会战！", self.red_ai.name(), n)
            };
            self.add_log(self.win_reason.clone());
        }
    }

    // ------------------------------------------------------------ 战术 AI

    fn run_faction_ai(&mut self, faction: Faction, doctrine: Doctrine) {
        let cfg = doctrine_weights(doctrine);
        let enemy_faction = faction.enemy();

        let mut enemy_indices: Vec<usize> = Vec::new();
        let mut own_art_positions: Vec<Axial> = Vec::new();
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.strength <= 0.0 {
                continue;
            }
            if u.faction == enemy_faction {
                enemy_indices.push(i);
            } else if u.faction == faction && u.kind == UnitKind::Artillery {
                own_art_positions.push(u.pos);
            }
        }
        if enemy_indices.is_empty() {
            return;
        }

        let mut slot_load = vec![0i32; (self.cols * self.rows) as usize];
        for u in &self.units {
            if u.faction == faction && u.strength > 0.0 {
                let idx = grid_cell(u.pos, self.cols, self.rows);
                if idx >= 0 {
                    slot_load[idx as usize] += 1;
                }
            }
        }

        // 弱点突破：对每个敌军统计其周围 BREACH_RADIUS 格内的敌方总兵力，
        // 选“最薄弱且离己方中心近”的位置为突破口。
        let mut spearhead_anchor: Option<Axial> = None;
        if cfg.focus_single_point {
            let (mut sum_q, mut sum_r, mut cnt) = (0i32, 0i32, 0i32);
            for u in &self.units {
                if u.faction == faction && u.strength > 0.0 {
                    sum_q += u.pos.q;
                    sum_r += u.pos.r;
                    cnt += 1;
                }
            }
            let c = cnt.max(1);
            let center = Axial { q: (sum_q as f64 / c as f64).round() as i32, r: (sum_r as f64 / c as f64).round() as i32 };
            let mut enemy_str = vec![0.0f64; (self.cols * self.rows) as usize];
            for &e_idx in &enemy_indices {
                let cell = self.grid_index(self.units[e_idx].pos);
                if cell >= 0 {
                    enemy_str[cell as usize] += self.units[e_idx].strength;
                }
            }
            let rad = BREACH_RADIUS;
            let mut best_anchor_score = -1e18f64;
            for &e_idx in &enemy_indices {
                let epos = self.units[e_idx].pos;
                let mut local = 0.0f64;
                for dq in -rad..=rad {
                    let lo = i32::max(-rad, -dq - rad);
                    let hi = i32::min(rad, -dq + rad);
                    for dr in lo..=hi {
                        let cell = self.grid_index(Axial { q: epos.q + dq, r: epos.r + dr });
                        if cell >= 0 {
                            local += enemy_str[cell as usize];
                        }
                    }
                }
                let sc = -local - hex_distance(center, epos) as f64 * BREACH_DIST_WEIGHT;
                if sc > best_anchor_score {
                    best_anchor_score = sc;
                    spearhead_anchor = Some(epos);
                }
            }
        }

        let has_own_art = !own_art_positions.is_empty();
        let mut art_center = Axial::default();
        if has_own_art {
            let (mut sq, mut sr) = (0i32, 0i32);
            for ap in &own_art_positions {
                sq += ap.q;
                sr += ap.r;
            }
            let n = own_art_positions.len() as i32;
            art_center = Axial { q: (sq as f64 / n as f64).round() as i32, r: (sr as f64 / n as f64).round() as i32 };
        }

        // 机动防御：开战 COUNTER_HOLD_TICKS 回合内，若没有敌军进入己方炮阵 COUNTER_HOLD_RADIUS 格内，就原地待命
        let holding = cfg.hold_defense
            && self.tick <= COUNTER_HOLD_TICKS
            && has_own_art
            && !enemy_indices.iter().any(|&e| hex_distance(self.units[e].pos, art_center) <= COUNTER_HOLD_RADIUS);

        // 敌军紧凑视图：与"打分点"无关的各项预先算好（浮点运算顺序与逐项计算时完全一致，
        // 未命中的加项为 0，x+0.0 恒等于 x），热循环只剩距离、一次随机抖动和三次加法。
        struct EnemyView {
            pos: Axial,
            q: i32,
            r: i32,
            s: i32,
            wound: f64,
            art: f64,
            anc: f64,
            prt: f64,
            dens: f64, // 炮兵用：目标格扎堆加分
        }
        let enemies: Vec<EnemyView> = enemy_indices
            .iter()
            .map(|&i| {
                let e = &self.units[i];
                let e_tpl = tpl(e.kind);
                let hp_ratio = e.strength / f64::max(1.0, e_tpl.max_strength);
                let mut prt = 0.0;
                if cfg.protect_own_art && has_own_art {
                    let art_dist = hex_distance(art_center, e.pos);
                    if art_dist <= 5 {
                        prt = (6 - art_dist) as f64 * 18.0;
                    } else if art_dist > 9 {
                        prt = -((art_dist - 9) as f64 * 9.0);
                    }
                }
                EnemyView {
                    pos: e.pos,
                    q: e.pos.q,
                    r: e.pos.r,
                    s: -e.pos.q - e.pos.r,
                    wound: (1.0 - hp_ratio) * cfg.wounded_bonus,
                    art: if e.kind == UnitKind::Artillery { cfg.artillery_bonus } else { 0.0 },
                    anc: match spearhead_anchor { Some(a) if hex_distance(e.pos, a) <= BREACH_SECTOR_RADIUS => 65.0, _ => 0.0 },
                    prt,
                    dens: (self.faction_count_at(e.pos, enemy_faction) - 1).max(0) as f64 * cfg.density_bonus,
                }
            })
            .collect();

        let score_enemy = |jitter: f64, uq: i32, ur: i32, us: i32, e: &EnemyView| -> f64 {
            let dist = ((uq - e.q).abs() + (ur - e.r).abs() + (us - e.s).abs()) / 2;
            let mut score = 160.0 - dist as f64 * cfg.dist_penalty + e.wound + jitter;
            score += e.art;
            score += e.anc;
            score += e.prt;
            score
        };

        let mut ord: i32 = -1;
        for i in 0..self.units.len() {
            if self.units[i].faction != faction || self.units[i].strength <= 0.0 {
                continue;
            }
            // 己方内部序号，用于错峰重寻路
            ord += 1;
            let kind = self.units[i].kind;
            let t = tpl(kind);
            let upos = self.units[i].pos;
            let u_idx = self.grid_index(upos);

            // ---------------- 普通炮兵（射程 10 格 ≈ 5 km） ----------------
            if kind == UnitKind::Artillery {
                let mut adjacent_threats: Vec<Axial> = Vec::new();
                for nb in upos.neighbors() {
                    if self.faction_count_at(nb, enemy_faction) > 0 {
                        adjacent_threats.push(nb);
                    }
                }
                if !adjacent_threats.is_empty() {
                    let mut best_retreat: Option<Axial> = None;
                    let mut best_retreat_score = -9999;
                    for nb in neighbors_for(upos, faction) {
                        let nb_idx = self.grid_index(nb);
                        if nb_idx < 0 || self.faction_count_at(nb, enemy_faction) > 0 {
                            continue;
                        }
                        let mut min_dist = 999;
                        for th in &adjacent_threats {
                            let d = hex_distance(nb, *th);
                            if d < min_dist {
                                min_dist = d;
                            }
                        }
                        if min_dist < 2 {
                            continue;
                        }
                        let sc = min_dist * 20 - slot_load[nb_idx as usize] * 22;
                        if sc > best_retreat_score {
                            best_retreat_score = sc;
                            best_retreat = Some(nb);
                        }
                    }
                    if let Some(br) = best_retreat {
                        if u_idx >= 0 {
                            slot_load[u_idx as usize] -= 1;
                        }
                        let r_idx = self.grid_index(br);
                        if r_idx >= 0 {
                            slot_load[r_idx as usize] += 1;
                        }
                        let u = &mut self.units[i];
                        u.bombard_target = None;
                        if u.path.is_empty() || u.path[0] != br {
                            u.move_progress = 0;
                            u.path = vec![br];
                            u.move_required = HEX_MOVE_COST;
                        }
                        continue;
                    }
                }

                let mut best_in_range: Option<Axial> = None;
                let mut best_in_range_score = -999999.0f64;
                let (uq, ur, us) = (upos.q, upos.r, -upos.q - upos.r);
                for e in &enemies {
                    let d = hex_distance(upos, e.pos);
                    if d >= 2 && d <= t.range {
                        let jitter = self.roll_jitter(2.5);
                        let sc = score_enemy(jitter, uq, ur, us, e) + e.dens;
                        if sc > best_in_range_score {
                            best_in_range_score = sc;
                            best_in_range = Some(e.pos);
                        }
                    }
                }
                if let Some(b) = best_in_range {
                    let u = &mut self.units[i];
                    u.bombard_target = Some(b);
                    u.path.clear();
                    u.move_progress = 0;
                    u.move_required = 0;
                    continue;
                }

                let mut best_far: Option<Axial> = None;
                let mut best_far_score = -999999.0f64;
                for e in &enemies {
                    let jitter = self.roll_jitter(2.5);
                    let sc = score_enemy(jitter, uq, ur, us, e);
                    if sc > best_far_score {
                        best_far_score = sc;
                        best_far = Some(e.pos);
                    }
                }
                if let (Some(bf), false) = (best_far, holding) {
                    if self.units[i].path.is_empty() || (self.tick + ord) % 3 == 0 {
                        self.units[i].bombard_target = None;
                        let path = self.plan_path(upos, faction, bf, i32::max(4, cfg.path_crowd_weight));
                        let u = &mut self.units[i];
                        u.path = path;
                        if !u.path.is_empty() {
                            u.move_required = HEX_MOVE_COST;
                        }
                    }
                }
                continue;
            }

            // ---------------- 普通步兵（射程 2） ----------------
            if holding {
                let u = &mut self.units[i];
                u.path.clear();
                u.move_progress = 0;
                u.move_required = 0;
                continue;
            }
            let (uq, ur, us) = (upos.q, upos.r, -upos.q - upos.r);
            let mut target_pos: Option<Axial> = None;
            let mut best_score = -999999.0f64;
            for e in &enemies {
                let jitter = self.roll_jitter(2.5);
                let sc = score_enemy(jitter, uq, ur, us, e);
                if sc > best_score {
                    best_score = sc;
                    target_pos = Some(e.pos);
                }
            }
            let Some(tp) = target_pos else { continue };

            let dist = hex_distance(upos, tp);
            if dist == 1 {
                if u_idx >= 0 && slot_load[u_idx as usize] > 1 {
                    let mut flank_step: Option<Axial> = None;
                    for nb in neighbors_for(tp, faction) {
                        let nb_idx = self.grid_index(nb);
                        if nb_idx < 0 || hex_distance(upos, nb) != 1 {
                            continue;
                        }
                        if self.faction_count_at(nb, enemy_faction) == 0 && slot_load[nb_idx as usize] == 0 {
                            flank_step = Some(nb);
                            break;
                        }
                    }
                    if let Some(fs) = flank_step {
                        slot_load[u_idx as usize] -= 1;
                        let fi = self.grid_index(fs);
                        slot_load[fi as usize] += 1;
                        let u = &mut self.units[i];
                        u.path = vec![fs, tp];
                        u.move_required = HEX_MOVE_COST;
                        continue;
                    }
                }
                let u = &mut self.units[i];
                u.path = vec![tp];
                u.move_progress = 0;
                u.move_required = HEX_MOVE_COST;
                continue;
            }

            if !self.units[i].path.is_empty() && (self.tick + ord) % 3 != 0 {
                continue;
            }
            let mut best_slot: Option<Axial> = None;
            let mut best_slot_cost = 999999.0f64;
            for nb in neighbors_for(tp, faction) {
                let nb_idx = self.grid_index(nb);
                if nb_idx < 0 || self.faction_count_at(nb, enemy_faction) > 0 {
                    continue;
                }
                let base = (hex_distance(upos, nb) * 10 + slot_load[nb_idx as usize] * cfg.slot_crowd_cost) as f64;
                let c = base + self.roll_jitter(1.8);
                if c < best_slot_cost {
                    best_slot_cost = c;
                    best_slot = Some(nb);
                }
            }

            if let Some(bs) = best_slot {
                if u_idx >= 0 {
                    slot_load[u_idx as usize] -= 1;
                }
                let bi = self.grid_index(bs);
                slot_load[bi as usize] += 1;
                let mut path = self.plan_path(upos, faction, bs, cfg.path_crowd_weight);
                path.push(tp);
                let u = &mut self.units[i];
                if u.path.is_empty() || (!path.is_empty() && u.path[0] != path[0]) {
                    u.move_progress = 0;
                }
                u.path = path;
                u.move_required = HEX_MOVE_COST;
            } else {
                let path = self.plan_path(upos, faction, tp, cfg.path_crowd_weight);
                if !path.is_empty() {
                    let u = &mut self.units[i];
                    u.path = path;
                    u.move_required = HEX_MOVE_COST;
                }
            }
        }
    }
}

