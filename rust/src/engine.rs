//! Project 571 战斗规则引擎。
//! 随机数为 PCG-DXSM（最初移植自 Go math/rand/v2，保持位级一致）；结算顺序、浮点运算顺序与同分取舍都是确定的，
//! 因此相同种子必得相同对局（见 tests/engine.rs）。

use serde::{Deserialize, Serialize};
use crate::campaign::WATER;
use crate::terrain::EMBARK_COST;
use std::collections::{BTreeMap, HashMap, HashSet};

// ---------------------------------------------------------------- 随机数

/// PCG-DXSM 随机数（128 位 LCG + DXSM 输出），与 Go math/rand/v2 的 PCG 位级一致。
#[derive(Clone, Serialize, Deserialize)]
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

/// 势力编号。平地、战役只有 0 蓝、1 红两方；大地图战争可以有很多个（最多 `Faction::MOST`），编号不同就是敌人。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Faction(pub u16);

#[allow(non_upper_case_globals)]
impl Faction {
    pub const Blue: Faction = Faction(0);
    pub const Red: Faction = Faction(1);
    /// 占位表用位图（`Sides`）记「这一片有谁」，位数就是这么多。
    pub const MOST: usize = 4096;

    /// 两方对局里的对手。势力多于两个时没有「唯一的对手」，别用。
    pub fn enemy(self) -> Faction {
        if self == Faction::Blue { Faction::Red } else { Faction::Blue }
    }

    fn key(self) -> String {
        match self {
            Faction::Blue => "blue".into(),
            Faction::Red => "red".into(),
            Faction(n) => format!("p{n:03}"),
        }
    }

    fn label(self) -> String {
        match self {
            Faction::Blue => "蓝方".into(),
            Faction::Red => "红方".into(),
            Faction(n) => format!("{n} 号势力"),
        }
    }
}

impl Serialize for Faction {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.key())
    }
}

impl<'de> Deserialize<'de> for Faction {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Faction, D::Error> {
        match String::deserialize(d)?.as_str() {
            "blue" => Ok(Faction::Blue),
            "red" => Ok(Faction::Red),
            x => x.strip_prefix('p').and_then(|n| n.parse().ok()).filter(|&n| (n as usize) < Faction::MOST).map(Faction).ok_or_else(|| serde::de::Error::custom("不认识的势力")),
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
    Spearhead,
    Dispersed,
    Attrition,
    Counter,
}

impl Doctrine {
    pub fn parse(s: &str) -> Option<Doctrine> {
        match s {
            "spearhead" => Some(Doctrine::Spearhead),
            "dispersed" => Some(Doctrine::Dispersed),
            "attrition" => Some(Doctrine::Attrition),
            "counter" => Some(Doctrine::Counter),
            _ => None,
        }
    }
    /// 全部流派（界面列表用）。
    pub const ALL: [Doctrine; 4] = [Doctrine::Spearhead, Doctrine::Dispersed, Doctrine::Attrition, Doctrine::Counter];

    /// 协议与命令行里用的英文 ID。
    pub fn id(self) -> &'static str {
        match self {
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
    /// 骑兵：属性同步兵，只是快（每回合 1 格）、补给上限 150。
    Cavalry,
    /// 运输队：没有攻击、组织度和自身消耗，由引擎自动在大本营和各连之间运补给。
    Transport,
}

/// 是不是战斗单位（运输队不是：不算堆叠、不算全歼、不能攻占大本营）。
pub fn is_combat(kind: UnitKind) -> bool {
    kind != UnitKind::Transport
}

/// 溃退时的行军速度：原来的 1.5 倍（步兵 4、5 交替，炮兵 3，骑兵 9 = 2 回合 3 格）。
pub fn rout_speed(kind: UnitKind, tick: i32) -> i32 {
    let base = tpl(kind).speed;
    (base * 3 + if tick % 2 == 0 { 1 } else { 0 }) / 2
}

/// 这一回合的行军速度：运输队奇数回合 4、偶数回合 5（平均 4.5 = 步兵 1.5 倍），其他兵种按模板。
pub fn move_speed(kind: UnitKind, tick: i32) -> i32 {
    if kind == UnitKind::Transport {
        if tick % 2 == 0 { 5 } else { 4 }
    } else {
        tpl(kind).speed
    }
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
    /// 补给上限（运输队是载重）。
    pub max_supply: f64,
}

pub const INFANTRY: UnitTemplate = UnitTemplate {
    id: UnitKind::Infantry,
    name: "普通步兵",
    icon: "inf",
    max_strength: 100.0,
    max_morale: 20.0, // 组织度上限：兵力上限的 1/5

    attack: 18.0,
    defense: 24.0,
    range: 2, // 约 1 km：2 格距离可火力压制，相邻格仍为近战
    speed: 3,
    max_supply: 100.0,
};
pub const ARTILLERY: UnitTemplate = UnitTemplate {
    id: UnitKind::Artillery,
    name: "普通炮兵",
    icon: "art",
    max_strength: 20.0, // 由 60 下调
    max_morale: 10.0, // 组织度上限
    attack: 10.0, // 由 16 下调：炮兵主要用来压制、拆工事，歼灭靠步兵冲锋
    defense: 10.0,
    range: 10, // 约 5 km（1 格约 0.5 km）
    speed: 2,
    max_supply: 500.0,
};
pub const CAVALRY: UnitTemplate = UnitTemplate {
    id: UnitKind::Cavalry,
    name: "骑兵",
    icon: "cav",
    max_strength: 100.0,
    max_morale: 20.0,
    attack: 18.0,
    defense: 24.0,
    range: 2,
    speed: 6, // 每回合 1 格，步兵的 2 倍
    max_supply: 150.0,
};
pub const TRANSPORT: UnitTemplate = UnitTemplate {
    id: UnitKind::Transport,
    name: "运输队",
    icon: "trn",
    max_strength: 100.0,
    max_morale: 0.0, // 没有组织度
    attack: 0.0,
    defense: 4.0,
    range: 0,
    speed: 4, // 实际按 move_speed：4、5 交替
    max_supply: 500.0, // 满兵力时的载重，见 supply_cap
};

pub fn tpl(kind: UnitKind) -> &'static UnitTemplate {
    match kind {
        UnitKind::Infantry => &INFANTRY,
        UnitKind::Artillery => &ARTILLERY,
        UnitKind::Cavalry => &CAVALRY,
        UnitKind::Transport => &TRANSPORT,
    }
}

pub fn stack_attack_efficiency(friendly: i32) -> f64 {
    if friendly <= 1 {
        return 1.0;
    }
    let raw = f64::max(0.20, 1.0 - 0.18 * (friendly - 1) as f64);
    (raw * 100.0).round() / 100.0
}

pub use crate::grid::{Occupancy, Paged, Tile, Tiles};

#[derive(Clone, Serialize, Deserialize)]
pub struct Unit {
    pub id: String,
    pub name: String,
    pub faction: Faction,
    pub kind: UnitKind,
    pub pos: Axial,
    pub strength: f64,
    pub morale: f64,
    /// 补给（0..=模板 max_supply）；运输队是车上的货。只影响攻击。
    #[serde(default)]
    pub supply: f64,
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

/// 近战进攻方的代价：进攻方挨的反击 × 这个倍数。没有工事时一对一（双方数值对称），
/// 打到进攻方折损一半时累计战损比约 1.5 : 1（兵力相等时每回合 1.37 : 1，进攻方越打越弱、比例逐渐上升）。
pub const ATTACKER_LOSS_FACTOR: f64 = 1.37;

// 组织度（钢铁雄心式）：存在 `Unit::morale` 里，上限是兵种模板的 `max_morale`（步兵 20、炮兵 10）。
// 掉多少兵力就扣多少组织度（炮击、直射、近战一样）。下面三个都按各自上限的比例算。
/// 本回合没挨打：停着每回合恢复上限的这么多，行军中减半（步兵 0.3）。
pub const ORG_REGAIN_FRAC: f64 = 0.015;
/// 组织度低于上限的这么多不能发起近战进攻（步兵 6）。
pub const ORG_ATTACK_MIN_FRAC: f64 = 0.3;
/// 溃退的连组织度回到上限的这么多以上、附近没有敌军就归队（步兵 6）。
pub const ORG_RALLY_FRAC: f64 = 0.3;

/// 这个兵种的组织度上限。
pub fn org_max(kind: UnitKind) -> f64 {
    tpl(kind).max_morale
}
/// 溃退的连挨近战时的反击系数。
pub const ROUT_RETURN_FIRE: f64 = 0.5;
/// 溃退要撤到这么多格内没有敌军的地方。
pub const ROUT_SAFE: i32 = 1;
/// 撤退路线最多搜这么多步；搜不到就算被围、投降。
pub const ROUT_SEARCH: i32 = 10;

// 补给（只一种资源，只影响攻击）：补给比例不低于 SUPPLY_FULL_ATTACK 时攻击不打折，
// 0 ~ SUPPLY_FULL_ATTACK 之间线性从 SUPPLY_MIN_ATTACK 升到 1。
pub const SUPPLY_FULL_ATTACK: f64 = 0.5;
pub const SUPPLY_MIN_ATTACK: f64 = 0.25;
/// 运输队：这么多格内有敌方战斗单位就往后撤（步兵直射射程；正在给这么近的目标送货时不撤）。
pub const TRANSPORT_FLEE_RANGE: i32 = 2;
/// 每方运输队数 = 档位的这个百分比（100 档 15 支）。
pub const TRANSPORT_PERCENT: i32 = 15;
/// 运输队只给缺口不小于补给上限这个比例的连送。
pub const TRANSPORT_MIN_NEED: f64 = 0.2;
/// 侦察距离：离我方任一单位这么多格内的敌军，看得到它的补给。
pub const SUPPLY_SCOUT_RANGE: i32 = 2;

/// 这个单位现在最多能有多少补给：运输队的载重和兵力成正比（用户定），战斗单位固定是模板上限。
pub fn supply_cap(kind: UnitKind, strength: f64) -> f64 {
    let t = tpl(kind);
    if is_combat(kind) { t.max_supply } else { t.max_supply * (strength / t.max_strength).clamp(0.0, 1.0) }
}

/// 补给对攻击的系数（`max_supply` 为 0 时不打折）。
pub fn supply_factor(supply: f64, max_supply: f64) -> f64 {
    if max_supply <= 0.0 {
        return 1.0;
    }
    let s = (supply / max_supply).clamp(0.0, 1.0);
    if s >= SUPPLY_FULL_ATTACK {
        1.0
    } else {
        SUPPLY_MIN_ATTACK + (1.0 - SUPPLY_MIN_ATTACK) * s / SUPPLY_FULL_ATTACK
    }
}

/// 一个连这一回合的交战状态（决定补给消耗）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SupplyState {
    /// 静止：没开火、没挨打、没有行军路线
    Rest,
    /// 行军：有行军路线、没交战
    March,
    /// 普通战斗：开过火（炮击或直射）或挨了打
    Fight,
    /// 激烈战斗：打了近战（进攻或防守）
    Heavy,
}

/// 军阀战争里，静止的部队只吃平时的几成（用户定）。
pub const IDLE_USE: f64 = 0.1;

/// 每小时补给消耗（用户定）：静止 / 行军 / 普通战斗 / 激烈战斗。运输队不消耗。
pub fn supply_use_per_hour(kind: UnitKind, st: SupplyState) -> f64 {
    let t = match kind {
        UnitKind::Infantry => [1.0, 2.0, 5.0, 15.0],
        UnitKind::Artillery => [1.0, 3.0, 100.0, 200.0],
        UnitKind::Cavalry => [2.0, 4.0, 8.0, 20.0],
        UnitKind::Transport => return 0.0,
    };
    t[match st {
        SupplyState::Rest => 0,
        SupplyState::March => 1,
        SupplyState::Fight => 2,
        SupplyState::Heavy => 3,
    }]
}

fn unit_supply_factor(u: &Unit) -> f64 {
    supply_factor(u.supply, tpl(u.kind).max_supply)
}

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

/// 离原点 1..=n 格的各圈格子（相对坐标）。
fn hex_rings(n: i32) -> Vec<Vec<Axial>> {
    let mut rings = vec![Vec::new(); n.max(0) as usize];
    for q in -n..=n {
        for r in -n..=n {
            let d = hex_distance(Axial { q: 0, r: 0 }, Axial { q, r });
            if (1..=n).contains(&d) {
                rings[d as usize - 1].push(Axial { q, r });
            }
        }
    }
    rings
}

/// 从 `from` 看 `to` 落在哪个方向（0..6，AXIAL_DIRS 顺序；同格返回 None）：取夹角最小的，正好在两个方向中间取靠前的。
/// 不能按「走哪一步离得更近」选：夹在两个方向之间的目标两步一样近，会偏出去将近 60°。
pub fn hex_dir_toward(from: Axial, to: Axial) -> Option<usize> {
    if from == to {
        return None;
    }
    let (q, r) = (to.q - from.q, to.r - from.r);
    // 六个方向一样长，夹角最小 = 点积最大（轴坐标下的点积 ×2，全是整数）
    (0..6).max_by_key(|&d| (2 * (AXIAL_DIRS[d].q * q + AXIAL_DIRS[d].r * r) + AXIAL_DIRS[d].q * r + AXIAL_DIRS[d].r * q, std::cmp::Reverse(d)))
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

#[derive(Deserialize)]
struct EventSave {
    tick: i32,
    kind: String,
    at: Axial,
    from: Vec<Axial>,
    summary: String,
    destroyed: i32,
}

impl<'de> Deserialize<'de> for CombatEvent {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<CombatEvent, D::Error> {
        let e = EventSave::deserialize(d)?;
        Ok(CombatEvent { tick: e.tick, kind: crate::save::word(e.kind), at: e.at, from: e.from, summary: e.summary, destroyed: e.destroyed })
    }
}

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
    pub tiles: Option<&'a Tiles>,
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
    /// 每格：(第几次搜索写的, 目前最小代价)
    best: Paged<(u32, i32)>,
    epoch: u32,
    nodes: Vec<GridNode>,
    open: Vec<(i32, i32)>, // (f, 节点下标)：f 缓存在堆项里，免去间接访问
}

/// 大地图上一次寻路最多展开多少格：目标走不到时不至于搜遍全国。
const WIDE_SEARCH: usize = 200_000;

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
        // 换了地图，或者大地图上搜过的地方攒得太多：整个重来
        if self.best.len() != cells || self.best.used() > 32_768 && cells > 64 * 65_536 {
            self.best = Paged::new(cells);
            self.epoch = 0;
        }
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.best.wipe();
            self.epoch = 1;
        }
        self.nodes.clear();
        self.open.clear();
    }

    /// 从某处走到第 `c` 格的代价 `g` 比以前搜到的都小：记下来。
    #[inline]
    fn improve(&mut self, c: usize, g: i32) -> bool {
        let b = self.best.get_mut(c);
        let better = b.0 != self.epoch || g < b.1;
        if better {
            *b = (self.epoch, g);
        }
        better
    }

    /// 第 `c` 格有没有比 `g` 更便宜的走法（有的话这个节点已经过时）。
    #[inline]
    fn stale(&self, c: usize, g: i32) -> bool {
        let b = self.best.get(c);
        b.0 == self.epoch && g > b.1
    }

    /// 与 `find_path` 给出完全相同的路径，但步进代价直接由两张占位计数表算出：
    /// 进入非终点格时，敌方占用 +24，己方占用 +crowd×己方数；基础代价 `HEX_MOVE_COST`。
    pub fn find_path_cells(
        &mut self,
        cols: i32,
        rows: i32,
        start: Axial,
        goal: Axial,
        occ: &Occupancy,
        side: Faction, // 自己是哪一方
        crowd: i32,
        rot: usize, // 邻格遍历起始偏移：红方用 3（方向顺序旋转 180°）
        terrain: &Terrain,
    ) -> Vec<Axial> {
        let start_cell = grid_cell(start, cols, rows);
        let goal_cell = grid_cell(goal, cols, rows);
        if start == goal || start_cell < 0 || goal_cell < 0 {
            return Vec::new();
        }
        self.reset(cols as usize * rows as usize);
        let (h_at, ground) = (terrain.walk_heights(), terrain.ground_map());
        let (limit, naval) = (if terrain.is_wide() { WIDE_SEARCH } else { usize::MAX }, terrain.is_naval());

        self.nodes.push(GridNode { pos: start, cell: start_cell, g: 0, f: hex_distance(start, goal), came_from: -1 });
        self.push(0);
        self.improve(start_cell as usize, 0);

        while !self.open.is_empty() && self.nodes.len() < limit {
            let ci = self.pop();
            let curr = self.nodes[ci as usize];
            if curr.cell == goal_cell {
                let mut path = Vec::new();
                let mut p = ci;
                while self.nodes[p as usize].came_from >= 0 {
                    path.push(self.nodes[p as usize].pos);
                    p = self.nodes[p as usize].came_from;
                }
                path.reverse();
                return path;
            }
            let cc = curr.cell as usize;
            if self.stale(cc, curr.g) {
                continue;
            }
            for kk in 0..6 {
                let d = AXIAL_DIRS[(kk + rot) % 6];
                let pos = Axial { q: curr.pos.q + d.q, r: curr.pos.r + d.r };
                let nc = grid_cell(pos, cols, rows);
                if nc < 0 {
                    continue;
                }
                let ncu = nc as usize;
                let mut cost = HEX_MOVE_COST;
                if !h_at.is_empty() {
                    let up = h_at[ncu] as i32 - h_at[cc] as i32;
                    if up.abs() > CLIFF_STEPS {
                        continue;
                    }
                    cost += up.max(0) * CLIMB_COST;
                    if !ground.is_empty() {
                        cost += crate::terrain::rough(ground[ncu]);
                        if naval && (ground[cc] == WATER) != (ground[ncu] == WATER) {
                            cost += EMBARK_COST;
                        }
                    }
                }
                if nc != goal_cell {
                    let (own, foe) = occ.tread(ncu, side);
                    if foe {
                        cost += 24;
                    }
                    if crowd > 0 {
                        cost += own * crowd;
                    }
                }
                let ng = curr.g + cost;
                if self.improve(ncu, ng) {
                    self.nodes.push(GridNode { pos, cell: nc, g: ng, f: ng + hex_distance(pos, goal) * 2, came_from: ci });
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
        self.improve(start_cell as usize, 0);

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
            if self.stale(cc, curr.g) {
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
                if self.improve(nc as usize, ng) {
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

/// 把一批互不相干的计算分到几个线程上，结果按原来的次序排好（和一个个算完全一样）。活少就不开线程。
fn spread<T: Sync, R: Send>(work: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    spread_if(2000, work, f)
}

/// 活够 `enough` 件才分给几个核；结果按原来的次序排好，和用几个核无关。
pub(crate) fn spread_if<T: Sync, R: Send>(enough: usize, work: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    use rayon::prelude::*;
    if work.len() < enough.max(2) {
        return work.iter().map(f).collect();
    }
    work.par_iter().with_min_len((enough / 16).max(1)).map(f).collect()
}

/// 各改各的、互不相干：连多就分给几个核。
fn each_mut<T: Send>(work: &mut [T], f: impl Fn(&mut T) + Sync + Send) {
    use rayon::prelude::*;
    if work.len() < 2000 {
        work.iter_mut().for_each(f);
    } else {
        work.par_iter_mut().with_min_len(125).for_each(f);
    }
}

/// 敌军战斗单位的位置快照。
struct FoeDistance {
    f: Faction,
    at: std::sync::Arc<Board>,
    /// 说好了不打的各家。
    pals: Vec<u16>,
    cols: i32,
    rows: i32,
    rings: Vec<Vec<Axial>>,
}

/// 一格里站着谁的战斗部队：第一家的编号 + 1（0 = 没人）、还有没有别家。
type Who = (u16, bool);
/// 每格站着谁；用过哪些格；站着不止一家的格里都有谁（编号 + 1）。
type Board = (Paged<Who>, Vec<u32>, HashMap<u32, Vec<u16>>);

impl FoeDistance {
    fn foe(&self, c: i32) -> bool {
        let (who, more) = *self.at.0.get(c as usize);
        let foe = |w: u16| w > 0 && w != self.f.0 + 1 && !self.pals.contains(&(w - 1));
        foe(who) || more && self.at.2[&(c as u32)].iter().any(|&w| foe(w))
    }

    /// 第 `c` 格离最近的敌军几格；超出关心的范围就返回范围 + 1。
    fn get(&self, c: i32) -> i32 {
        if self.foe(c) {
            return 0;
        }
        let p = offset_to_axial(c % self.cols, c / self.cols);
        let near = self.rings.iter().position(|ring| {
            ring.iter().any(|o| {
                let k = grid_cell(Axial { q: p.q + o.q, r: p.r + o.r }, self.cols, self.rows);
                k >= 0 && self.foe(k)
            })
        });
        near.unwrap_or(self.rings.len()) as i32 + 1
    }
}

/// 外部指挥官的一条命令。hold / bombard / path / move 只取其一（按这个优先级）；dig 可以单独下，也可以和它们一起下。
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
    /// 战壕朝哪面挖：0..=5（`AXIAL_DIRS` 的序号），-1 = 交回引擎自动。一直有效，直到改令或离开这一格。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dig: Option<i32>,
    /// 只给运输队：送货给这个己方连；和 path 一起下 = 走这条路去送；空字符串 = 交回引擎自动调度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliver: Option<String>,
}

/// 运输队身上的命令；没有命令的由引擎自动调度。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Haul {
    /// 照给定的路线走，走完停在那里等下一条命令。
    Park,
    /// 送货给这个连，送到就交回自动。`via` = 正照指挥官给的路线走，走完了再由引擎寻路。
    Deliver { to: String, via: bool },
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
    /// 大地图战争：势力可以多于两个，没有大本营和红蓝之分，胜负由外面判。
    pub many: bool,
    /// 各势力损失了几个连（只在 `many` 时记）。
    pub losses: HashMap<Faction, i32>,
    /// 双方各自已连续占住敌方大本营多少回合（蓝, 红）；守满 HQ_HOLD_TICKS 才算攻占。
    pub hq_hold: [i32; 2],
    /// 围歼对解围的战役：援军断了联系多少回合、会师后保持了多少回合。
    pub cut: i32,
    pub linked: i32,
    /// 合围那一刻已经在被围部队身边的友军：自己也被圈住了，不算援军。
    pub trapped: std::collections::HashSet<String>,
    /// 哪些补给点丢了（第 k 位 = 战役的第 k 个补给点）。
    pub depots_lost: u32,
    pub started_at: String,
    pub tiles: Tiles,
    pub units: Vec<Unit>,
    pub events: Vec<CombatEvent>,
    pub logs: Vec<String>,
    pub rng: Option<Pcg>,
    pub disable_variance: bool,
    /// 为真时引擎内不运行任何 AI，双方命令全部来自外部（指挥官进程或网页玩家）；`mode` 仍可是 pve / eve 供界面显示。
    pub ai_external: bool,
    /// 上回合在近战里当进攻方的连（攻防方：已经先发起的进攻不受“挨打不能进攻”限制）
    pub attacking: HashSet<String>,
    /// 组织度归零、正在溃退（由引擎接管、不听指挥）的连的 id。
    pub routing: HashSet<String>,
    /// 指挥官下令的挖掘朝向：连 id →（在哪一格下的令, 朝哪面）。离开那一格就作废。
    pub dig_face: std::collections::HashMap<String, (Axial, usize)>,
    /// 统计：每方溃退次数、投降连数、溃退那一刻的兵力之和（下标 0 = 蓝）。
    pub routs: [i32; 2],
    pub surrendered: [i32; 2],
    pub rout_strength_sum: [f64; 2],
    /// 运输队当前要送货的对象（运输队 id → 连 id）。
    pub transport_target: std::collections::HashMap<String, String>,
    /// 指挥官给运输队下的命令（运输队 id → 命令）；不在里面的由引擎自动调度。
    pub hauls: std::collections::HashMap<String, Haul>,
    /// 统计：每方被歼灭的运输队数。
    pub transports_lost: [i32; 2],
    /// 全图高度与视线（整局不变，复制世界时共用）；默认平地，`raise_hills` 换成随机起伏。
    pub terrain: std::sync::Arc<Terrain>,
    /// 双方打出去的伤害倍数 [蓝, 红]（战役用，平时都是 1）。
    pub attack_mul: [f64; 2],
    /// 还没到场的部队和到场回合（战役的登陆时间表）。
    pub pending: Vec<(i32, Unit)>,

    /// 谁站在哪一格（`rebuild_occupancy` 时重排）。
    pub(crate) occ: Occupancy,
    /// 多线程寻路时每个线程一份草稿。
    /// 每格站着谁的战斗部队，见 `standing`；留着反复用，全国图每回合新开一张太贵。
    board: std::sync::Arc<Board>,
}

/// 存档里的世界：会变的全在这。地形、图多大、谁是 AI 这些开局就定了的，读档时照开局重来。
#[derive(Serialize, Deserialize)]
pub struct WorldSave {
    match_id: String,
    scenario_title: String,
    scenario_desc: String,
    tick: i32,
    winner: Option<Faction>,
    win_reason: String,
    settled: bool,
    blue_lost: i32,
    red_destroyed: i32,
    losses: HashMap<Faction, i32>,
    hq_hold: [i32; 2],
    cut: i32,
    linked: i32,
    #[serde(serialize_with = "crate::save::sorted::serialize")]
    trapped: HashSet<String>,
    depots_lost: u32,
    started_at: String,
    tiles: crate::grid::TilesSave,
    units: Vec<Unit>,
    events: Vec<CombatEvent>,
    logs: Vec<String>,
    rng: Option<Pcg>,
    disable_variance: bool,
    #[serde(serialize_with = "crate::save::sorted::serialize")]
    attacking: HashSet<String>,
    #[serde(serialize_with = "crate::save::sorted::serialize")]
    routing: HashSet<String>,
    dig_face: HashMap<String, (Axial, usize)>,
    routs: [i32; 2],
    surrendered: [i32; 2],
    rout_strength_sum: [f64; 2],
    transport_target: HashMap<String, String>,
    hauls: HashMap<String, Haul>,
    transports_lost: [i32; 2],
    attack_mul: [f64; 2],
    pending: Vec<(i32, Unit)>,
}

impl World {
    pub fn freeze(&self) -> WorldSave {
        // 一项项列出来：以后加了新的一项，这里不写就编译不过
        let World { match_id, scenario_title, scenario_desc, tick, winner, win_reason, settled, blue_lost, red_destroyed, losses, hq_hold, cut, linked, trapped, depots_lost, started_at, tiles, units, events, logs, rng, disable_variance, attacking, routing, dig_face, routs, surrendered, rout_strength_sum, transport_target, hauls, transports_lost, attack_mul, pending, mode: _, blue_ai: _, red_ai: _, per_side: _, cols: _, rows: _, many: _, ai_external: _, terrain: _, occ: _, board: _ } = self;
        WorldSave { match_id: match_id.clone(), scenario_title: scenario_title.clone(), scenario_desc: scenario_desc.clone(), tick: tick.clone(), winner: winner.clone(), win_reason: win_reason.clone(), settled: settled.clone(), blue_lost: blue_lost.clone(), red_destroyed: red_destroyed.clone(), losses: losses.clone(), hq_hold: hq_hold.clone(), cut: cut.clone(), linked: linked.clone(), trapped: trapped.clone(), depots_lost: depots_lost.clone(), started_at: started_at.clone(), tiles: tiles.freeze(), units: units.clone(), events: events.clone(), logs: logs.clone(), rng: rng.clone(), disable_variance: disable_variance.clone(), attacking: attacking.clone(), routing: routing.clone(), dig_face: dig_face.clone(), routs: routs.clone(), surrendered: surrendered.clone(), rout_strength_sum: rout_strength_sum.clone(), transport_target: transport_target.clone(), hauls: hauls.clone(), transports_lost: transports_lost.clone(), attack_mul: attack_mul.clone(), pending: pending.clone() }
    }

    /// 把存档铺到一个刚开局的世界上。
    pub fn thaw(&mut self, s: WorldSave) -> Result<(), String> {
        let WorldSave { match_id, scenario_title, scenario_desc, tick, winner, win_reason, settled, blue_lost, red_destroyed, losses, hq_hold, cut, linked, trapped, depots_lost, started_at, tiles, units, events, logs, rng, disable_variance, attacking, routing, dig_face, routs, surrendered, rout_strength_sum, transport_target, hauls, transports_lost, attack_mul, pending } = s;
        if units.iter().any(|u| grid_cell(u.pos, self.cols, self.rows) < 0) {
            return Err("有部队在地图外面".into());
        }
        self.tiles.thaw(tiles)?;
        *self = World { match_id, scenario_title, scenario_desc, tick, winner, win_reason, settled, blue_lost, red_destroyed, losses, hq_hold, cut, linked, trapped, depots_lost, started_at, units, events, logs, rng, disable_variance, attacking, routing, dig_face, routs, surrendered, rout_strength_sum, transport_target, hauls, transports_lost, attack_mul, pending, tiles: std::mem::replace(&mut self.tiles, Tiles::new(0, 0)), occ: Occupancy::default(), board: std::sync::Arc::new((Paged::new(0), Vec::new(), HashMap::new())), terrain: self.terrain.clone(), mode: self.mode, blue_ai: self.blue_ai, red_ai: self.red_ai, per_side: self.per_side, cols: self.cols, rows: self.rows, many: self.many, ai_external: self.ai_external };
        self.rebuild_occupancy();
        Ok(())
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

/// 寻路时避开己方拥挤处的力度：每有一个己方连加这么多代价。
const ROUTE_CROWD: i32 = 4;

/// 一组步兵下同一命令时，每个目标格最多分配的连数。
pub const GROUP_SLOT_CAP: i32 = 2;
/// 右键敌占格时整组进攻的敌军范围。
pub const GROUP_ASSAULT_RADIUS: i32 = 3;

/// 内置四个流派的战术 AI：代码在 `src/ai/ai-doctrines/`，
/// 作为本模块的子模块编进来（要直接读 `World` 的内部状态）。
#[path = "ai/ai-doctrines/mod.rs"]
mod doctrines;
pub use crate::terrain::Terrain;
use crate::terrain::{CLIFF_STEPS, CLIMB_COST};
pub use doctrines::{BREACH_DIST_WEIGHT, BREACH_RADIUS, BREACH_SECTOR_RADIUS, COUNTER_DENSITY_BONUS, COUNTER_HOLD_RADIUS, COUNTER_HOLD_TICKS};

/// 地图留白（单位：格）。
pub const FRONT_GAP_COLS: i32 = 12;
pub const FLANK_ROWS: i32 = 4;
pub const REAR_MARGIN_COLS: i32 = 6;
/// 基础地图长宽各放大的倍数。
pub const MAP_SCALE: i32 = 2;
pub const MAX_UNITS_PER_SIDE: i32 = 10000;

/// 战争迷雾：每个单位能看到周围这么多格（10 格 ≈ 5 km）内的敌军。
pub const VISION_RANGE: i32 = 10;
/// 夜里的视野（4 格 ≈ 2 km）。
pub const NIGHT_VISION_RANGE: i32 = 4;
/// 夜晚：每天 NIGHT_START_HOUR 点到次日 NIGHT_END_HOUR 点。
pub const NIGHT_START_HOUR: i32 = 20;
pub const NIGHT_END_HOUR: i32 = 6;
/// 炮兵自己看不见目标、靠友军报位置时的炮击伤害倍数。乘在伤害上：降攻击力会被伤害公式的保底吃掉。
pub const SPOTTED_FIRE_FACTOR: f64 = 0.7;

/// 第 `tick` 回合是不是夜晚。
pub fn is_night(tick: i32) -> bool {
    let hour = (BATTLE_START_HOUR * 3600 + tick.max(0) * SECONDS_PER_TICK) / 3600 % 24;
    hour >= NIGHT_START_HOUR || hour < NIGHT_END_HOUR
}

/// 第 `tick` 回合每个单位看得到多远（格）。
pub fn vision_range(tick: i32) -> i32 {
    if is_night(tick) { NIGHT_VISION_RANGE } else { VISION_RANGE }
}

/// 攻占大本营要连续守住这么多回合才算赢：96 回合 = 6 小时。中途被赶走（格上没有己方部队）就从头算。
pub const HQ_HOLD_TICKS: i32 = 96;

/// 单局上限：战场时间 7 天（2688 回合），到了还没分胜负算平局。服务器、`p571-match`、单机、循环赛的默认值都用它。
pub const MATCH_MAX_TICKS: i32 = 7 * 24 * 3600 / SECONDS_PER_TICK;

/// 打满上限时的说明，例如“打满 7 天（2688 回合），未分胜负”。
pub fn limit_reason(max_ticks: i32) -> String {
    let secs = max_ticks as i64 * SECONDS_PER_TICK as i64;
    if secs > 0 && secs % 86400 == 0 {
        format!("打满 {} 天（{max_ticks} 回合），未分胜负", secs / 86400)
    } else {
        format!("达到回合上限 {max_ticks}，未分胜负")
    }
}

/// 大本营位置：己方后方正中（与地图中心点对称）。战斗单位开进敌方大本营并连续守满 HQ_HOLD_TICKS 回合即获胜。
/// 蓝 0、红 1。
#[inline]
pub fn side_no(f: Faction) -> usize {
    if f == Faction::Blue { 0 } else { 1 }
}

pub fn headquarters(cols: i32, rows: i32, f: Faction) -> Axial {
    let col = REAR_MARGIN_COLS * MAP_SCALE / 2;
    match f {
        Faction::Blue => offset_to_axial(col, rows / 2),
        _ => offset_to_axial(cols - 1 - col, rows - 1 - rows / 2),
    }
}

fn go_round_div(a: i32, b: i32) -> i32 {
    // 仅用于非负整数的 ceil 除法
    (a + b - 1) / b
}

pub fn random_u64() -> u64 {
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
    cav: i32,
    trn: i32,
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
        cav: per_side / 25,
        trn: (per_side * TRANSPORT_PERCENT + 50) / 100, // 四舍五入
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
            many: false,
            losses: HashMap::new(),
            hq_hold: [0, 0],
            cut: 0,
            linked: 0,
            trapped: Default::default(),
            depots_lost: 0,
            started_at: now_rfc3339(),
            tiles: Tiles::new(cols, rows),
            units: Vec::with_capacity((lay.per_side * 2) as usize),
            events: Vec::new(),
            logs: Vec::new(),
            rng: Some(Pcg::new(s1, s2)),
            disable_variance: false,
            ai_external: false,
            attacking: HashSet::new(),
            routing: HashSet::new(),
            dig_face: Default::default(),
            routs: [0; 2],
            surrendered: [0; 2],
            rout_strength_sum: [0.0; 2],
            transport_target: std::collections::HashMap::new(),
            hauls: Default::default(),
            transports_lost: [0; 2],
            terrain: Terrain::flat(cols, rows),
            attack_mul: [1.0; 2],
            pending: Vec::new(),
            occ: Occupancy::default(),
            board: std::sync::Arc::new((Paged::new(0), Vec::new(), HashMap::new())),
        };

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
            // 骑兵、运输队：紧挨炮兵后面的后方列，先骑兵后运输队，排满一列（dep_rows 个）往后挪一列。
            // 最大规模（每方 10000）时正好填满 rear_cols 列。
            let mut extra = 0;
            for (kind, n, short, label) in [(UnitKind::Cavalry, lay.cav, "cav", "骑兵连"), (UnitKind::Transport, lay.trn, "trn", "运输队")] {
                let width = (n.to_string().len()).max(2);
                for k in 0..n {
                    let c = lay.rear_cols - 1 - extra / lay.dep_rows;
                    let row = lay.flank_rows + extra % lay.dep_rows;
                    extra += 1;
                    w.spawn(
                        format!("{}-{}-{:0width$}", id_prefix, short, k + 1, width = width),
                        format!("{}{} #{:0width$}", tag, label, k + 1, width = width),
                        faction,
                        kind,
                        col_of(c),
                        row_of(row),
                    );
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
            supply: t.max_supply,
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

    pub fn rebuild_occupancy(&mut self) {
        // 各家轮流下令的时候谁也没动，不必每次都核对一遍；征了兵（个数变了）照样重排
        if self.occ.is_calm() && self.occ.known() == self.units.len() {
            return;
        }
        let (cols, rows) = (self.cols, self.rows);
        if !self.occ.rebuild(cols, rows, self.units.iter().map(|u| (if u.strength > 0.0 { grid_cell(u.pos, cols, rows) } else { -1 }, u.faction, is_combat(u.kind)))) {
            return;
        }
        let crowd = spread(&self.units, |u| {
            let idx = grid_cell(u.pos, cols, rows);
            if u.strength <= 0.0 || idx < 0 {
                return 1.0;
            }
            // 堆叠效率只按同格的战斗单位算（运输队不挤占）
            stack_attack_efficiency(self.occ.at(idx as usize, u.faction).filter(|&k| is_combat(self.units[k].kind)).count() as i32)
        });
        for (u, x) in self.units.iter_mut().zip(crowd) {
            u.attack_penalty = x;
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
        self.occ.tally(idx as usize, faction).0
    }

    /// `pos` 格里有没有 `f` 的敌人。
    fn foe_at(&self, pos: Axial, f: Faction) -> bool {
        let idx = self.grid_index(pos);
        idx >= 0 && self.occ.tally(idx as usize, f).1
    }

    /// `pos` 格里 `f` 的敌人（下标，从小到大）。
    fn foes_at(&self, pos: Axial, f: Faction) -> Vec<usize> {
        let idx = self.grid_index(pos);
        if idx < 0 { Vec::new() } else { self.occ.foes(idx as usize, f).collect() }
    }

    /// 在船上：只能挨打，不能攻击，也没有控制区。
    fn afloat(&self, pos: Axial) -> bool {
        self.terrain.is_naval() && self.terrain.ground(pos) == WATER
    }

    fn units_at(&self, pos: Axial, faction: Faction) -> Vec<usize> {
        let idx = self.grid_index(pos);
        if idx < 0 {
            return Vec::new();
        }
        self.occ.at(idx as usize, faction).collect()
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
                _ => {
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

    /// 只看占位表和地形，不改局面：几个核可以同时找。草稿纸每个线程一份，反复用。
    fn plan_path(&self, pos: Axial, faction: Faction, goal: Axial, crowd_weight: i32) -> Vec<Axial> {
        thread_local!(static SCRATCH: std::cell::RefCell<PathScratch> = std::cell::RefCell::default());
        SCRATCH.with_borrow_mut(|s| self.path_with(s, pos, faction, goal, crowd_weight))
    }

    fn path_with(&self, scratch: &mut PathScratch, pos: Axial, faction: Faction, goal: Axial, crowd_weight: i32) -> Vec<Axial> {
        scratch.find_path_cells(self.cols, self.rows, pos, goal, &self.occ, faction, crowd_weight, 3 * side_no(faction), &self.terrain)
    }

    /// 供外部指挥官使用的寻路（与引擎内部同一套 A*：绕开敌占格、避开己方拥挤处）。
    pub fn find_route(&self, pos: Axial, faction: Faction, goal: Axial) -> Vec<Axial> {
        self.plan_path(pos, faction, goal, ROUTE_CROWD)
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
        // 运输队、溃退的连由引擎接管，不听手动命令
        let engine_owned: HashSet<&str> = self.units.iter().filter(|u| !is_combat(u.kind) || self.routing.contains(&u.id)).map(|u| u.id.as_str()).collect();
        let id_set: HashSet<&str> = unit_ids.iter().map(|s| s.as_str()).filter(|s| !engine_owned.contains(s)).collect();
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

    /// 炮兵打得着那一格：下令去那里就是炮击。
    fn can_shell(&self, i: usize, target: Axial) -> bool {
        let u = &self.units[i];
        let d = hex_distance(u.pos, target);
        u.kind == UnitKind::Artillery && self.foe_at(target, u.faction) && d >= 2 && d <= tpl(u.kind).range && self.can_spot(i, target)
    }

    fn assign_target(&mut self, i: usize, target: Axial) {
        self.assign_way(i, target, None);
    }

    /// 同上；`way` = 已经找好的路。
    fn assign_way(&mut self, i: usize, target: Axial, way: Option<Vec<Axial>>) {
        if self.can_shell(i, target) {
            let u = &mut self.units[i];
            u.bombard_target = Some(target);
            u.path.clear();
            u.move_progress = 0;
            u.move_required = 0;
            return;
        }
        self.units[i].bombard_target = None;
        let path = way.unwrap_or_else(|| self.plan_path(self.units[i].pos, self.units[i].faction, target, 0));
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
        let mut w = World {
            match_id: String::new(),
            mode,
            blue_ai: Doctrine::Spearhead,
            red_ai: Doctrine::Spearhead,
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
            many: false,
            losses: HashMap::new(),
            hq_hold: [0, 0],
            cut: 0,
            linked: 0,
            trapped: Default::default(),
            depots_lost: 0,
            started_at: String::new(),
            tiles: Tiles::new(cols, rows),
            units,
            events: Vec::new(),
            logs: Vec::new(),
            rng: Some(Pcg::new(s1, s2)),
            disable_variance: false,
            ai_external: false,
            attacking: HashSet::new(),
            routing: HashSet::new(),
            dig_face: Default::default(),
            routs: [0; 2],
            surrendered: [0; 2],
            rout_strength_sum: [0.0; 2],
            transport_target: std::collections::HashMap::new(),
            hauls: Default::default(),
            transports_lost: [0; 2],
            terrain: Terrain::flat(cols, rows),
            attack_mul: [1.0; 2],
            pending: Vec::new(),
            occ: Occupancy::default(),
            board: std::sync::Arc::new((Paged::new(0), Vec::new(), HashMap::new())),
        };
        w.rebuild_occupancy();
        w
    }

    /// 现在每个单位看得到多远（格）：白天 VISION_RANGE、夜里 NIGHT_VISION_RANGE。
    pub fn vision(&self) -> i32 {
        vision_range(self.tick)
    }

    /// `f` 一方现在看得见哪些格（按行优先）：离任一单位在视野内、没被地形挡住。
    pub fn seen_by(&self, f: Faction) -> Vec<bool> {
        self.terrain.seen_mask(self.units.iter().filter(|u| u.faction == f && u.strength > 0.0).map(|u| u.pos), self.vision())
    }

    /// 开一局战役：地图、编制、登陆时间表都来自 `c`。
    pub fn new_campaign(c: &'static crate::campaign::Campaign, s1: u64, s2: u64) -> World {
        let terrain = c.terrain();
        let mut units = Vec::new();
        let mut pending = Vec::new();
        for g in c.groups {
            // 从登陆点往外找陆地格，一格一个牌子
            let mut spots = vec![offset_to_axial(g.at.0, g.at.1)];
            let mut k = 0;
            while spots.len() < g.n && k < spots.len() {
                for nb in spots[k].neighbors() {
                    if terrain.cell(nb).is_some() && !terrain.cliff(spots[k], nb) && !spots.contains(&nb) {
                        spots.push(nb);
                    }
                }
                k += 1;
            }
            for (i, &pos) in spots.iter().take(g.n).enumerate() {
                let t = tpl(g.kind);
                let u = Unit {
                    id: format!("{}{:02}", g.id, i + 1),
                    name: if g.n == 1 { g.name.to_string() } else { format!("{} {}连", g.name, i + 1) },
                    faction: g.faction,
                    kind: g.kind,
                    pos,
                    strength: g.strength.min(t.max_strength),
                    morale: t.max_morale,
                    supply: t.max_supply,
                    path: Vec::new(),
                    bombard_target: None,
                    move_progress: 0,
                    move_required: 0,
                    attack_penalty: 1.0,
                    entrench: 0,
                    dug_ticks: 0,
                    still: 0,
                };
                if g.tick > c.start_tick { pending.push((g.tick, u)) } else { units.push(u) }
            }
        }
        let count = |f: Faction| c.groups.iter().filter(|g| g.faction == f && is_combat(g.kind)).map(|g| g.n as i32).sum::<i32>();
        let mut w = World::from_units(GameMode::Ext, c.cols, c.rows, c.start_tick, count(Faction::Blue).max(count(Faction::Red)), units, s1, s2);
        w.match_id = format!("m-{:016x}", random_u64());
        w.started_at = now_rfc3339();
        w.scenario_title = c.title.to_string();
        w.scenario_desc = c.desc.to_string();
        w.attack_mul = c.attack;
        w.pending = pending;
        w.terrain = terrain;
        // 开战前全境都在守方手里，进攻方只有登陆点
        w.tiles.give_all(Faction::Red);
        for d in c.depots {
            let k = grid_cell(offset_to_axial(d.at.0, d.at.1), c.cols, c.rows) as usize;
            w.tiles.set_controller(k, d.faction);
        }
        let city = c.goal == crate::campaign::Goal::City;
        for i in 0..w.units.len() {
            if w.units[i].faction == Faction::Blue {
                let k = grid_cell(w.units[i].pos, c.cols, c.rows) as usize;
                w.tiles.set_controller(k, Faction::Blue);
            } else if city && is_combat(w.units[i].kind) {
                // 开战时已经在位的守军早就挖好了环形阵地；后来赶到的没有
                let k = grid_cell(w.units[i].pos, c.cols, c.rows) as usize;
                w.tiles.set_dug(k, [ENTRENCH_MAX; 6]);
            }
        }
        w.refresh_unit_entrench();
        w.add_log(format!("{} 开战。{}", c.clock(c.start_tick), c.desc));
        w
    }

    /// 换成随机起伏的地图（同种子同地图，红蓝对称）。开局时调用。
    pub fn raise_hills(&mut self, seed: u64) {
        let lay = scenario_layout(self.per_side);
        self.terrain = Terrain::hills(self.cols, self.rows, lay.rear_cols + lay.art_cols + lay.inf_cols - 1, seed);
    }

    /// `f` 一方现在有没有单位看得见 `target`。
    pub fn sees(&self, f: Faction, target: Axial) -> bool {
        let r = self.vision();
        self.units.iter().any(|u| u.faction == f && u.strength > 0.0 && self.terrain.sees(u.pos, target, r))
    }

    /// 第 `i` 个单位炮击 `target` 时有没有眼睛：自己看得见，或者有友军看得见。
    /// 用占位表，要先核对过。
    fn can_spot(&self, i: usize, target: Axial) -> bool {
        self.terrain.sees(self.units[i].pos, target, self.vision()) || self.seen_from_rings(self.units[i].faction, target, &hex_rings(self.vision()))
    }

    /// 核对第 `i` 个单位的指定路线：在第一个不合法的步之前截断。
    fn check_path(&self, i: usize, p: &[Axial], rejected: &mut Vec<String>) -> Vec<Axial> {
        let id = &self.units[i].id;
        let mut cur = self.units[i].pos;
        // 命令迟到时部队可能已沿这条路线走了几步：若路线里含当前位置，跳过已走过的那一段
        let p: &[Axial] = match p.iter().position(|&x| x == cur) {
            Some(k) => &p[k + 1..],
            None => p,
        };
        let mut ok: Vec<Axial> = Vec::with_capacity(p.len());
        let zone = self.zone_of(&self.units[i]);
        for &step in p {
            if zone.is_some_and(|(c, r)| hex_distance(c, step) > r) {
                rejected.push(format!("{}：驻防部队，不能离开防区，已截断", id));
                break;
            }
            if hex_distance(cur, step) != 1 || self.grid_index(step) < 0 {
                rejected.push(format!("{}：路线第 {} 步 ({},{}) 不相邻或越界，已截断", id, ok.len() + 1, step.q, step.r));
                break;
            }
            if self.terrain.cliff(cur, step) {
                rejected.push(format!("{}：路线第 {} 步 ({},{}) 是陡崖，已截断", id, ok.len() + 1, step.q, step.r));
                break;
            }
            ok.push(step);
            cur = step;
        }
        ok
    }

    /// 给运输队下命令：hold / path / move = 听指挥，停着等下一条；deliver = 送货给某个连。
    fn order_transport(&mut self, i: usize, o: &Order, index: &std::collections::HashMap<String, usize>, rejected: &mut Vec<String>) {
        let id = o.unit.clone();
        if o.bombard.is_some() || o.dig.is_some() {
            rejected.push(format!("{id}：运输队不能炮击、挖战壕"));
            return;
        }
        let haul = match o.deliver.as_deref() {
            Some("") => {
                self.hauls.remove(&id);
                return;
            }
            Some(to) => {
                let ok = index.get(to).is_some_and(|&k| {
                    let (t, u) = (&self.units[k], &self.units[i]);
                    t.faction == u.faction && t.strength > 0.0 && is_combat(t.kind) && self.same_line(t, u)
                });
                if !ok {
                    rejected.push(format!("{id}：不能送货给 {to}（要是己方存活、同一补给线的战斗部队）"));
                    return;
                }
                // 空车先回去装货，指定的路线用不上
                Haul::Deliver { to: to.to_string(), via: o.path.is_some() && self.units[i].supply > 0.0 }
            }
            None => Haul::Park,
        };
        let path = if o.hold {
            Some(Vec::new())
        } else if let Some(p) = &o.path {
            Some(self.check_path(i, p, rejected))
        } else if let Some(t) = o.move_to {
            if self.grid_index(t) < 0 {
                rejected.push(format!("{id}：目标 ({},{}) 越界", t.q, t.r));
                return;
            }
            Some(self.find_route(self.units[i].pos, self.units[i].faction, t))
        } else if haul == Haul::Park {
            rejected.push(format!("{id}：空命令（运输队要 hold / path / move / deliver 之一）"));
            return;
        } else {
            None
        };
        self.hauls.insert(id, haul);
        // 只说送给谁、没给路线：旧路线作废，由引擎重新寻路
        self.set_safe_path(i, path.unwrap_or_default());
    }

    /// `a` 格的别家部队（盟友除外）挡不挡第 `i` 个单位的路。运输队挡不住溃退的连：被围、断退路只看战斗部队。
    fn blocked_for(&self, i: usize, a: Axial) -> bool {
        let (u, k) = (&self.units[i], self.grid_index(a));
        if k < 0 {
            return false;
        }
        self.occ.tread(k as usize, u.faction).1 && (!self.routing.contains(&u.id) || self.occ.barring(k as usize, u.faction).any(|e| is_combat(self.units[e].kind)))
    }

    /// 换路线，在第一个敌占格之前停下。
    fn set_safe_path(&mut self, i: usize, mut path: Vec<Axial>) {
        if let Some(k) = path.iter().position(|&a| self.blocked_for(i, a)) {
            path.truncate(k);
        }
        self.set_path(i, path);
    }

    /// 换路线：第一步没变就保留行军进度。
    fn set_path(&mut self, i: usize, path: Vec<Axial>) {
        let u = &mut self.units[i];
        if u.path.first() != path.first() {
            u.move_progress = 0;
        }
        u.move_required = if path.is_empty() { 0 } else { HEX_MOVE_COST };
        u.path = path;
    }

    /// 手里的路线上有了敌军：在它前一格停下。
    fn trim_path(&mut self, i: usize) {
        if let Some(k) = self.units[i].path.iter().position(|&a| self.blocked_for(i, a)) {
            let u = &mut self.units[i];
            u.path.truncate(k);
            if k == 0 {
                u.move_progress = 0;
                u.move_required = 0;
            }
        }
    }

    /// 有专门补给点的战役：运输队只给自己这一系的部队送。
    pub fn same_line(&self, a: &Unit, b: &Unit) -> bool {
        self.terrain.campaign.filter(|c| !c.depots.is_empty()).is_none_or(|c| c.depot_class(a.faction, &a.id) == c.depot_class(b.faction, &b.id))
    }

    /// 执行外部指挥官给 `faction` 下达的命令；只能指挥本方存活部队。返回被拒绝或被截断的命令说明。
    /// 战役里的驻防部队只能在防区内活动；被打散逃出防区的不再受限。
    pub fn zone_of(&self, u: &Unit) -> Option<(Axial, i32)> {
        self.terrain.campaign.and_then(|c| c.zone(&u.id)).filter(|&(c, r)| hex_distance(c, u.pos) <= r)
    }

    pub fn apply_orders(&mut self, faction: Faction, orders: &[Order]) -> Vec<String> {
        self.rebuild_occupancy();
        let mut rejected = Vec::new();
        // 一般只查自己的部队；编号找不到、或者运输队要送货时才翻全图
        let mut index: HashMap<String, usize> = self.occ.team(faction).iter().map(|&i| (self.units[i as usize].id.clone(), i as usize)).collect();
        if orders.iter().any(|o| o.deliver.is_some() || !index.contains_key(&o.unit)) {
            index = self.units.iter().enumerate().map(|(i, u)| (u.id.clone(), i)).collect();
        }
        self.carry_out(faction, orders, &index, Vec::new(), &mut rejected);
        rejected
    }

    /// 同上，已经知道每道命令给的是第几个单位：不用把本方部队翻一遍。不能有送货命令。
    /// `ways` = [`World::scout`] 先找好的路。
    pub(crate) fn apply_known(&mut self, faction: Faction, who: &[usize], orders: &[Order], ways: Vec<Option<Vec<Axial>>>) {
        self.rebuild_occupancy();
        let index = who.iter().zip(orders).map(|(&i, o)| (o.unit.clone(), i)).collect();
        self.carry_out(faction, orders, &index, ways, &mut Vec::new());
    }

    /// 替要赶路的单位先把路找好，不改局面。占位表要先核对过；下令之前局面不能再变。
    pub(crate) fn scout(&self, who: &[usize], orders: &[Order]) -> Vec<Option<Vec<Axial>>> {
        let jobs: Vec<(usize, &Order)> = who.iter().copied().zip(orders).collect();
        spread_if(8, &jobs, |&(i, o)| {
            let u = &self.units[i];
            let t = o.move_to.filter(|&t| !o.hold && o.bombard.is_none() && o.path.is_none() && self.grid_index(t) >= 0 && t != u.pos)?;
            (is_combat(u.kind) && !self.routing.contains(&u.id) && !self.can_shell(i, t)).then(|| self.plan_path(u.pos, u.faction, t, 0))
        })
    }

    fn carry_out(&mut self, faction: Faction, orders: &[Order], index: &HashMap<String, usize>, mut ways: Vec<Option<Vec<Axial>>>, rejected: &mut Vec<String>) {
        ways.resize(orders.len(), None);
        for (o, way) in orders.iter().zip(ways) {
            let Some(&i) = index.get(&o.unit) else {
                rejected.push(format!("{}：部队不存在或已覆没", o.unit));
                continue;
            };
            if self.units[i].faction != faction || self.units[i].strength <= 0.0 {
                rejected.push(format!("{}：不是本方存活部队", o.unit));
                continue;
            }
            if self.routing.contains(&o.unit) {
                rejected.push(format!("{}：溃退中，不听指挥", o.unit));
                continue;
            }
            if !is_combat(self.units[i].kind) {
                self.order_transport(i, o, index, rejected);
                continue;
            }
            if let Some(d) = o.dig {
                match d {
                    0..=5 => {
                        self.dig_face.insert(o.unit.clone(), (self.units[i].pos, d as usize));
                    }
                    -1 => {
                        self.dig_face.remove(&o.unit);
                    }
                    _ => rejected.push(format!("{}：挖掘朝向 {} 不在 -1..=5 内", o.unit, d)),
                }
            }
            if o.deliver.is_some() {
                rejected.push(format!("{}：只有运输队能送货", o.unit));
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
                } else if !self.foe_at(b, faction) {
                    rejected.push(format!("{}：目标格没有敌军", o.unit));
                } else if !self.can_spot(i, b) {
                    rejected.push(format!("{}：目标格看不见", o.unit));
                } else {
                    let u = &mut self.units[i];
                    u.bombard_target = Some(b);
                    u.path.clear();
                    u.move_progress = 0;
                    u.move_required = 0;
                }
            } else if let Some(p) = &o.path {
                let ok = self.check_path(i, p, rejected);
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
                    self.assign_way(i, t, way);
                }
            } else if o.dig.is_none() {
                rejected.push(format!("{}：空命令（hold / bombard / path / move / dig 至少给一个）", o.unit));
            }
        }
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
            if u.faction != faction || u.strength <= 0.0 || !is_combat(u.kind) {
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
        self.occ.calm(false);
        if self.winner.is_some() {
            return;
        }
        self.tick += 1;
        if is_night(self.tick) != is_night(self.tick - 1) {
            self.add_log(if is_night(self.tick) { format!("【入夜】视野降到 {NIGHT_VISION_RANGE} 格") } else { format!("【天亮】视野恢复到 {VISION_RANGE} 格") });
        }
        self.events.clear();
        self.arrive();
        self.rebuild_occupancy();

        if !self.ai_external && self.mode != GameMode::Ext {
            // 内置 AI 直接改路线、不走 apply_orders：溃退中的连、运输队不听它的，跑完 AI 把它们的行军状态还原
            let keep: Vec<(String, Vec<Axial>, i32, i32, Option<Axial>)> = self
                .units
                .iter()
                .filter(|u| self.routing.contains(&u.id) || !is_combat(u.kind))
                .map(|u| (u.id.clone(), u.path.clone(), u.move_progress, u.move_required, u.bombard_target))
                .collect();
            if self.mode == GameMode::Eve {
                self.run_faction_ai(Faction::Blue, self.blue_ai);
            }
            self.run_faction_ai(Faction::Red, self.red_ai);
            for (id, path, mp, mr, bt) in keep {
                if let Some(u) = self.units.iter_mut().find(|u| u.id == id) {
                    u.path = path;
                    u.move_progress = mp;
                    u.move_required = mr;
                    u.bombard_target = bt;
                }
            }
        }

        let mut surrendered_now = self.update_routing();
        self.dispatch_transports();
        self.check_ranged_standoff();
        self.rebuild_occupancy();
        let dig = self.plan_entrenchment();

        let mut engaged = vec![false; self.units.len()];
        let mut suppressed = vec![false; self.units.len()];
        let mut slowed = vec![false; self.units.len()];
        let before: Vec<f64> = self.units.iter().map(|u| u.strength).collect();
        let mut fired = vec![false; self.units.len()];
        let mut melee = vec![false; self.units.len()];
        self.refresh_unit_entrench(); // 刚下令走的连已经出了壕，刚进壕的已经有掩护
        self.resolve_ranged_bombardments(&mut engaged, &mut suppressed, &mut slowed, &mut fired);
        self.refresh_unit_entrench(); // 炮击拆掉的工事本回合近战就生效
        self.resolve_melee_combats(&mut engaged, &suppressed, &mut melee);
        // 交战的格本回合不挖：这一回合有己方连掉了兵力（打了近战、挨了步兵直射或炮击）
        let fought: std::collections::HashSet<(usize, Faction)> = self
            .units
            .iter()
            .zip(before.iter())
            .filter(|(u, b)| u.strength < **b)
            .filter_map(|(u, _)| self.tile_idx(u.pos).map(|ti| (ti, u.faction)))
            .collect();
        self.apply_org(&before);
        self.apply_supply(&before, &fired, &melee);
        surrendered_now.extend(self.start_routs());
        self.prune_destroyed_units(&mut engaged, &mut suppressed, &mut slowed, &surrendered_now);
        self.dig_entrenchment(&dig, &fought);
        self.rebuild_occupancy();
        self.resolve_movement(&engaged, &suppressed, &slowed);
        self.rebuild_occupancy();
        self.check_victory();
    }

    pub fn is_routing(&self, id: &str) -> bool {
        self.routing.contains(id)
    }

    /// 现在 `f` 的敌军战斗单位都站在哪些格，用来问「离最近的敌军几格」。用引擎全知信息，不看迷雾。
    fn enemy_distance_map(&mut self, f: Faction) -> FoeDistance {
        let at = self.standing();
        self.distance_from(f, &at)
    }

    /// 每格站着谁的战斗部队。几方都要问距离时只做一张，大家共用。
    fn standing(&mut self) -> std::sync::Arc<Board> {
        let (n, mut board) = (self.tiles.len(), std::mem::replace(&mut self.board, std::sync::Arc::new((Paged::new(0), Vec::new(), HashMap::new()))));
        // 上回合问完的人都还回来了，就擦干净接着用
        if board.0.len() != n || std::sync::Arc::get_mut(&mut board).is_none() {
            board = std::sync::Arc::new((Paged::new(n), Vec::new(), HashMap::new()));
        }
        let (at, used, mixed) = std::sync::Arc::get_mut(&mut board).unwrap();
        mixed.clear();
        used.drain(..).for_each(|c| *at.get_mut(c as usize) = (0, false));
        for u in self.units.iter().filter(|u| u.strength > 0.0 && is_combat(u.kind)) {
            let c = grid_cell(u.pos, self.cols, self.rows);
            if c >= 0 {
                let (w, me) = (at.get_mut(c as usize), u.faction.0 + 1);
                if w.0 == 0 {
                    used.push(c as u32);
                }
                if w.0 > 0 && w.0 != me {
                    mixed.entry(c as u32).or_default().push(me);
                }
                *w = if w.0 == 0 { (me, false) } else { (w.0, w.1 || w.0 != me) };
            }
        }
        self.board = board.clone();
        board
    }

    fn distance_from(&self, f: Faction, at: &std::sync::Arc<Board>) -> FoeDistance {
        FoeDistance { f, at: at.clone(), pals: self.occ.pals(f), cols: self.cols, rows: self.rows, rings: hex_rings(ROUT_SAFE.max(TRANSPORT_FLEE_RANGE)) }
    }

    /// 溃退的撤退路线（不含起点）：广度优先，不进敌占格、不进挨着敌军的格（第一步除外），
    /// 最多 ROUT_SEARCH 步，找第一个 ROUT_SAFE 格内没有敌军的格；同层取离己方大本营近的。
    /// 已经安全返回空路线；搜不到（被围）返回 None。
    fn rout_path(&self, i: usize, dist: &FoeDistance) -> Option<Vec<Axial>> {
        let start = self.units[i].pos;
        let cell = |a: Axial| grid_cell(a, self.cols, self.rows);
        let safe = |c: i32| dist.get(c) > ROUT_SAFE;
        let sc = cell(start);
        if sc >= 0 && safe(sc) {
            return Some(Vec::new());
        }
        let hq = self.home(&self.units[i]);
        let mut prev: std::collections::HashMap<i32, Axial> = std::collections::HashMap::new();
        prev.insert(sc, start);
        let mut layer = vec![start];
        for depth in 1..=ROUT_SEARCH {
            let mut next = Vec::new();
            for &p in &layer {
                for nb in p.neighbors() {
                    let c = cell(nb);
                    if c < 0 || self.terrain.cliff(p, nb) || self.afloat(nb) && !self.afloat(p) || prev.contains_key(&c) || dist.get(c) == 0 || (depth > 1 && dist.get(c) <= 1) {
                        continue;
                    }
                    prev.insert(c, p);
                    next.push(nb);
                }
            }
            if next.is_empty() {
                return None;
            }
            if let Some(&goal) = next.iter().filter(|&&a| safe(cell(a))).min_by_key(|&&a| (hex_distance(a, hq), cell(a))) {
                let mut path = vec![goal];
                let mut cur = goal;
                while let Some(&p) = prev.get(&cell(cur)) {
                    if p == start {
                        break;
                    }
                    path.push(p);
                    cur = p;
                }
                path.reverse();
                return Some(path);
            }
            layer = next;
        }
        None
    }

    /// 投降：兵力清零（随后按阵亡清点），计数。
    fn give_up(&mut self, i: usize) -> String {
        let side = side_no(self.units[i].faction);
        self.units[i].strength = 0.0;
        self.surrendered[side] += 1;
        self.units[i].id.clone()
    }

    /// 给溃退的连设撤退路线；被围就投降（返回投降的连）。要长途寻路回家的记进 `far`，攒一批一起算。
    /// `escape` 是 `rout_path` 找好的退路。
    fn set_rout_path(&mut self, i: usize, escape: Option<Vec<Axial>>, far: &mut Vec<(usize, Axial)>) -> Option<String> {
        let Some(escape) = escape else { return Some(self.give_up(i)) };
        self.units[i].bombard_target = None;
        // 有退路就一直往己方大本营跑（撤到安全处也不停）：先按退路脱离接触，脱离后直奔大本营
        if !escape.is_empty() {
            self.set_path(i, escape);
        } else if self.terrain.is_wide() {
            // 全国地图：大本营在几百公里外，脱离接触后就地收拢
            self.set_path(i, Vec::new());
        } else {
            let home = self.home(&self.units[i]);
            if self.wants_route(i, home) {
                far.push((i, home));
            } else if !self.units[i].path.is_empty() {
                self.units[i].move_required = HEX_MOVE_COST;
            }
        }
        None
    }

    /// 伤害结算后：组织度归零的连进入溃退。返回当场被围投降的连。
    fn start_routs(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let mut dists: HashMap<Faction, FoeDistance> = HashMap::new();
        let mut at = None;
        let mut far = Vec::new();
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.strength <= 0.0 || u.morale > 0.0 || self.routing.contains(&u.id) || !is_combat(u.kind) {
                continue;
            }
            let (side, f) = (side_no(u.faction), u.faction);
            self.routing.insert(u.id.clone());
            self.routs[side] += 1;
            self.rout_strength_sum[side] += u.strength;
            if at.is_none() {
                at = Some(self.standing());
            }
            let d = dists.remove(&f).unwrap_or_else(|| self.distance_from(f, at.as_ref().unwrap()));
            let escape = self.rout_path(i, &d);
            out.extend(self.set_rout_path(i, escape, &mut far));
            dists.insert(f, d);
        }
        self.route_all(&far);
        out
    }

    /// 每回合开头（双方下令之后）：溃退的连归队，或重算撤退路线（被围就投降）。返回投降的连。
    fn update_routing(&mut self) -> Vec<String> {
        if self.routing.is_empty() {
            return Vec::new();
        }
        let mut dists: HashMap<Faction, FoeDistance> = HashMap::new();
        let at = self.standing();
        let mut out = Vec::new();
        let mut far = Vec::new();
        let fled = spread(&self.units, |u| u.strength > 0.0 && self.routing.contains(&u.id));
        let who: Vec<usize> = (0..fled.len()).filter(|&i| fled[i]).collect();
        for &i in &who {
            let f = self.units[i].faction;
            dists.entry(f).or_insert_with(|| self.distance_from(f, &at));
        }
        // 退路只看回合开头敌军站在哪，各连互不影响，分给几个核找
        let ways = spread_if(64, &who, |&i| self.rout_path(i, &dists[&self.units[i].faction]));
        for (i, way) in who.into_iter().zip(ways) {
            let d = &dists[&self.units[i].faction];
            let c = grid_cell(self.units[i].pos, self.cols, self.rows);
            if self.units[i].morale >= org_max(self.units[i].kind) * ORG_RALLY_FRAC && c >= 0 && d.get(c) > ROUT_SAFE {
                let id = self.units[i].id.clone();
                self.routing.remove(&id);
                let u = &mut self.units[i];
                u.path.clear();
                u.move_progress = 0;
                u.move_required = 0;
                continue;
            }
            out.extend(self.set_rout_path(i, way, &mut far));
        }
        self.route_all(&far);
        out
    }

    /// 补给点还在自己手里。
    pub fn depot_open(&self, d: &crate::campaign::Depot) -> bool {
        let c = grid_cell(offset_to_axial(d.at.0, d.at.1), self.cols, self.rows);
        c >= 0 && self.tiles.controller(c as usize) == d.faction
    }

    /// 离 `u` 最近、还开着的己方仓库；没有专门补给点的对局就是大本营，全丢了返回 None。
    pub fn depot_for(&self, u: &Unit) -> Option<Axial> {
        match self.terrain.campaign.filter(|c| !c.depots.is_empty()) {
            None => Some(self.terrain.hq(u.faction)),
            Some(c) => c
                .depots_of(u.faction, &u.id)
                .filter(|d| self.depot_open(d))
                .map(|d| offset_to_axial(d.at.0, d.at.1))
                .min_by_key(|&p| (hex_distance(p, u.pos), p.q, p.r)),
        }
    }

    /// 溃退往哪跑：有专门补给点的战役里，被围部队以外的都往自己的补给点跑，其余往大本营跑。
    pub fn home(&self, u: &Unit) -> Axial {
        let hq = self.terrain.hq(u.faction);
        match self.terrain.campaign.map(|c| c.goal) {
            Some(crate::campaign::Goal::Encircle { target, .. }) if !u.id.starts_with(target) => self.depot_for(u).unwrap_or(hq),
            _ => hq,
        }
    }

    /// 运输队闲着时停的地方：大本营往己方后方挪 2 列（不占大本营那一格，免得当肉盾）。
    pub fn transport_park(&self, f: Faction) -> Axial {
        let hq = self.terrain.hq(f);
        let (c, r) = axial_to_offset(hq);
        let c = if f == Faction::Blue { (c - 2).max(0) } else { (c + 2).min(self.cols - 1) };
        let p = offset_to_axial(c, r);
        // 后方是水就停在大本营
        if self.terrain.ground(p) == crate::campaign::WATER { hq } else { p }
    }

    /// 运输队调度，每回合按单位下标顺序（结果确定）。指挥官下过命令的照命令走（见 `Haul`），其余引擎自动：
    /// 1. 在己方大本营：瞬间装满（载重随兵力，见 `supply_cap`）；
    /// 2. 贴着目标（同格或相邻）：瞬间交付，有货接着选下一个——挨着敌人也照样送；
    /// 3. TRANSPORT_FLEE_RANGE 格内有敌方战斗单位、又不是在给近处的目标送货：往停车点撤；
    /// 4. 有货就从缺口不小于上限 TRANSPORT_MIN_NEED 的连里挑（缺口比例大的先，再看近；一个连只派一队），
    ///    没货回大本营，闲着停在停车点。路线不穿过敌占格。
    fn dispatch_transports(&mut self) {
        if !self.units.iter().any(|u| u.kind == UnitKind::Transport && u.strength > 0.0) {
            return;
        }
        let n = self.units.len();
        let idx_of: std::collections::HashMap<&str, usize> = (0..n).filter(|&i| self.units[i].strength > 0.0).map(|i| (self.units[i].id.as_str(), i)).collect();
        let needs = |u: &Unit| {
            let max = tpl(u.kind).max_supply;
            u.strength > 0.0 && is_combat(u.kind) && max > 0.0 && (max - u.supply) >= max * TRANSPORT_MIN_NEED
        };
        // 失效的派单：运输队或目标没了、目标不缺了
        let mut target: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (t, c) in &self.transport_target {
            if let (Some(_), Some(&ci)) = (idx_of.get(t.as_str()), idx_of.get(c.as_str())) {
                if needs(&self.units[ci]) {
                    target.insert(t.clone(), ci);
                }
            }
        }
        // 指挥官的命令优先：点名送货的占住目标，停着的不派单；要送的连没了就交回自动
        self.hauls.retain(|t, h| idx_of.contains_key(t.as_str()) && !matches!(h, Haul::Deliver { to, .. } if !idx_of.contains_key(to.as_str())));
        let named: Vec<(String, usize)> = self.hauls.iter().filter_map(|(t, h)| if let Haul::Deliver { to, .. } = h { Some((t.clone(), idx_of[to.as_str()])) } else { None }).collect();
        let claimed: HashSet<usize> = named.iter().map(|x| x.1).collect();
        target.retain(|t, ci| !self.hauls.contains_key(t) && !claimed.contains(ci));
        target.extend(named);
        drop(idx_of);
        // 有专门补给点的战役：运输队只给自己这一系的部队送
        let lines = self.terrain.campaign.filter(|c| !c.depots.is_empty());
        let dists = [self.enemy_distance_map(Faction::Blue), self.enemy_distance_map(Faction::Red)];
        let mut taken: HashSet<usize> = target.values().copied().collect();
        // 每方缺补给的连，一次排好
        let mut needy: [Vec<(f64, usize)>; 2] = [Vec::new(), Vec::new()];
        for (k, u) in self.units.iter().enumerate() {
            if needs(u) {
                let max = tpl(u.kind).max_supply;
                needy[if u.faction == Faction::Blue { 0 } else { 1 }].push(((max - u.supply) / max, k));
            }
        }
        let mut routes = Vec::new();
        for i in 0..n {
            if self.units[i].strength <= 0.0 || self.units[i].kind != UnitKind::Transport {
                continue;
            }
            let (pos, faction, id) = (self.units[i].pos, self.units[i].faction, self.units[i].id.clone());
            let side = if faction == Faction::Blue { 0 } else { 1 };
            let depot = self.depot_for(&self.units[i]);
            if depot == Some(pos) {
                self.units[i].supply = supply_cap(UnitKind::Transport, self.units[i].strength);
            }
            let c = grid_cell(pos, self.cols, self.rows);
            let threat = c >= 0 && dists[side].get(c) <= TRANSPORT_FLEE_RANGE;
            if self.hauls.get(&id) == Some(&Haul::Park) {
                if !threat {
                    self.trim_path(i);
                    continue;
                }
                // 运输队不能拿来堵路填线：敌人一靠近就跑，命令作废
                self.hauls.remove(&id);
            }
            // 送货：贴着目标就交付，有货接着挑下一个
            loop {
                let Some(&ci) = target.get(&id) else {
                    if self.units[i].supply <= 0.0 {
                        break;
                    }
                    let mut best: Option<(f64, i32, usize)> = None;
                    for &(gap, k) in &needy[side] {
                        if taken.contains(&k) || !needs(&self.units[k]) || !self.same_line(&self.units[i], &self.units[k]) {
                            continue;
                        }
                        let d = hex_distance(self.units[k].pos, pos);
                        let better = match best {
                            None => true,
                            Some((bg, bd, _)) => gap > bg + 1e-9 || ((gap - bg).abs() <= 1e-9 && d < bd),
                        };
                        if better {
                            best = Some((gap, d, k));
                        }
                    }
                    match best {
                        Some((_, _, k)) => {
                            target.insert(id.clone(), k);
                            taken.insert(k);
                            continue;
                        }
                        None => break,
                    }
                };
                if hex_distance(self.units[ci].pos, pos) > 1 || self.hauls.contains_key(&id) && self.units[i].supply <= 0.0 {
                    break;
                }
                let give = f64::min(self.units[i].supply, tpl(self.units[ci].kind).max_supply - self.units[ci].supply).max(0.0);
                self.units[ci].supply += give;
                self.units[i].supply -= give;
                target.remove(&id);
                if self.hauls.remove(&id).is_some() {
                    self.units[i].path.clear();
                }
            }
            // 指挥官指定了路线：先走完它
            if let Some(Haul::Deliver { via: true, .. }) = self.hauls.get(&id) {
                self.trim_path(i);
                if !self.units[i].path.is_empty() && !threat {
                    continue;
                }
                if let Some(Haul::Deliver { via, .. }) = self.hauls.get_mut(&id) {
                    *via = false;
                }
            }
            let near_target = target.get(&id).is_some_and(|&ci| hex_distance(self.units[ci].pos, pos) <= TRANSPORT_FLEE_RANGE);
            // 仓库全丢了就停在原地
            let park = if lines.is_some() { depot.unwrap_or(pos) } else { self.transport_park(faction) };
            let goal = if threat && !near_target {
                park
            } else if let (Some(&ci), true) = (target.get(&id), self.units[i].supply > 0.0) {
                self.units[ci].pos
            } else if self.units[i].supply <= 0.0 {
                depot.unwrap_or(pos)
            } else {
                park
            };
            if self.wants_route(i, goal) {
                routes.push((i, goal));
            }
        }
        self.route_all(&routes);
        self.transport_target = target.into_iter().map(|(t, ci)| (t, self.units[ci].id.clone())).collect();
    }

    /// 运输队 `i` 要去 `goal`，用不用重新寻路：终点没变、路上也没有敌军就沿用（不然每回合清零行军进度）；已经到了就停下。
    fn wants_route(&mut self, i: usize, goal: Axial) -> bool {
        if self.units[i].pos == goal {
            let u = &mut self.units[i];
            u.path.clear();
            u.move_progress = 0;
            u.move_required = 0;
            return false;
        }
        let u = &self.units[i];
        u.path.last() != Some(&goal) || u.path.iter().any(|&a| self.blocked_for(i, a))
    }

    /// 给一批单位（运输队、溃退的连）寻路，在第一个敌占格之前停下（不穿过敌占格）。
    /// 每条路只看本回合的占位表，互不影响，所以分到几个线程上算，结果和一条条算完全一样。
    fn route_all(&mut self, jobs: &[(usize, Axial)]) {
        let paths = spread_if(16, jobs, |&(i, goal)| self.plan_path(self.units[i].pos, self.units[i].faction, goal, ROUTE_CROWD));
        for (&(i, _), path) in jobs.iter().zip(paths) {
            self.set_safe_path(i, path);
        }
    }

    /// 一格守军里谁当主守军：兵力最高的战斗单位；整格只有运输队才轮到运输队。
    fn pick_lead(&self, idxs: &[usize]) -> usize {
        let mut lead = idxs[0];
        for &idx in &idxs[1..] {
            let (a, b) = (&self.units[idx], &self.units[lead]);
            let better = match (is_combat(a.kind), is_combat(b.kind)) {
                (true, false) => true,
                (false, true) => false,
                _ => a.strength > b.strength,
            };
            if better {
                lead = idx;
            }
        }
        lead
    }

    /// 补给：按这一回合的交战状态扣（每小时消耗 × 一回合的时长），最低到 0。
    /// 运输队不消耗，但掉了兵力载重就变小，装不下的货当场丢掉。
    fn apply_supply(&mut self, before: &[f64], fired: &[bool], melee: &[bool]) {
        let hours = SECONDS_PER_TICK as f64 / 3600.0;
        // 全国地图还没做补给线：不扣；浙江战争（many）照扣，由战争层花工业补
        if self.terrain.is_wide() && !self.many {
            return;
        }
        for (i, u) in self.units.iter_mut().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            if !is_combat(u.kind) {
                u.supply = f64::min(u.supply, supply_cap(u.kind, u.strength));
                continue;
            }
            let st = if melee[i] {
                SupplyState::Heavy
            } else if fired[i] || u.strength < before[i] {
                SupplyState::Fight
            } else if !u.path.is_empty() {
                SupplyState::March
            } else {
                SupplyState::Rest
            };
            let idle = if self.many && st == SupplyState::Rest { IDLE_USE } else { 1.0 };
            u.supply = f64::max(0.0, u.supply - supply_use_per_hour(u.kind, st) * idle * hours);
        }
        // 驻防部队在防区里有自己的仓库
        if self.terrain.campaign.is_some() {
            for i in 0..self.units.len() {
                if self.units[i].strength > 0.0 && self.zone_of(&self.units[i]).is_some() {
                    self.units[i].supply = tpl(self.units[i].kind).max_supply;
                }
            }
        }
        if self.many {
            return;
        }
        // 大本营是无限仓库：站在己方大本营或紧挨着的格子里，直接补满
        // （有专门补给点的战役改认自己的补给点）
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.strength > 0.0 && is_combat(u.kind) && self.depot_for(u).is_some_and(|d| hex_distance(u.pos, d) <= 1) {
                self.units[i].supply = tpl(self.units[i].kind).max_supply;
            }
        }
    }

    /// 组织度：本回合实际掉了多少兵力，就扣多少组织度；没挨打就恢复（行军中减半）。
    fn apply_org(&mut self, before: &[f64]) {
        for (u, &b) in self.units.iter_mut().zip(before.iter()) {
            // 运输队没有组织度
            if u.strength <= 0.0 || !is_combat(u.kind) {
                continue;
            }
            let loss = b - u.strength;
            let cap = org_max(u.kind);
            if loss > 0.0 {
                u.morale = f64::max(0.0, f64::min(cap, u.morale) - loss);
            } else {
                let regain = cap * ORG_REGAIN_FRAC * if u.path.is_empty() { 1.0 } else { 0.5 };
                u.morale = f64::min(cap, u.morale + regain);
            }
        }
    }

    /// 战壕（地图属性、有朝向）：格子里有部队停着不动（没有行军路线）就往深里挖，每回合每格 +1。跟谁占着无关，易手不清零。
    /// 朝哪面由指挥官下令（`Order::dig`）；同格几个连的命令不一样，先挖其中最浅的那面。没下令的格子引擎自动选：
    /// 视野距离内、己方看得见的最近的敌军战斗单位（几面一样近先挖最浅的），看不到就朝敌方大本营。
    /// 本回合交战的格不挖（见 `dig_entrenchment`）：这里只记下停着的连、要挖哪格朝哪面。
    fn plan_entrenchment(&mut self) -> Vec<(usize, usize, Faction)> {
        each_mut(&mut self.units, |u| u.still = if u.path.is_empty() { (u.still + 1).min(1_000_000) } else { 0 });
        // 有部队停着的格子 → (哪一方, 下令挖的那面)；按格子序号排，结果和部队次序无关
        let mut stopped: Vec<(usize, Faction, Option<usize>)> = Vec::new();
        let mut orders = std::mem::take(&mut self.dig_face);
        orders.retain(|id, _| !self.routing.contains(id));
        let mut keep = std::collections::HashMap::with_capacity(orders.len());
        // 每个连：(在哪格, 是不是停着, 有没有下令挖哪面)，分给几个核看，再按次序记
        let seats = spread(&self.units, |u| {
            let ti = self.tile_idx(u.pos).filter(|_| u.strength > 0.0)?;
            // 大地图上没下令挖、附近又没有别家的人：不会动土，绝大多数守军都是这样
            if self.many && orders.is_empty() {
                let (col, row) = axial_to_offset(u.pos);
                if !u.path.is_empty() || !self.occ.foe_near(col, row, u.faction) {
                    return None;
                }
            }
            Some((ti, u.path.is_empty() && !self.afloat(u.pos), !orders.is_empty() && orders.contains_key(&u.id)))
        });
        for (u, seat) in self.units.iter().zip(seats) {
            let Some((ti, stop, told)) = seat else { continue };
            let face = if told { orders.remove_entry(&u.id).filter(|(_, (at, _))| *at == u.pos) } else { None };
            if stop {
                stopped.push((ti, u.faction, face.as_ref().map(|x| x.1.1)));
            }
            keep.extend(face);
        }
        self.dig_face = keep;
        stopped.sort_by_key(|x| x.0);
        let mut digging: Vec<(usize, (Faction, Option<usize>))> = Vec::with_capacity(stopped.len());
        for (ti, f, face) in stopped {
            if digging.last().is_none_or(|x| x.0 != ti) {
                digging.push((ti, (f, None)));
            }
            let e = &mut digging.last_mut().unwrap().1;
            e.0 = f;
            if let Some(d) = face {
                let dug = self.tiles.dug(ti);
                e.1 = Some(e.1.map_or(d, |o| if (dug[d], d) < (dug[o], o) { d } else { o }));
            }
        }
        let rings = hex_rings(self.vision());
        // 己方看得见的敌军战斗单位在哪些格：每方每回合只算一次，没人要自动选朝向就不算
        let who: std::collections::BTreeSet<Faction> = digging.iter().map(|x| &x.1).filter(|d| d.1.is_none() && !self.many).map(|d| d.0).collect();
        let foes: HashMap<Faction, Paged<bool>> = who.into_iter().map(|f| (f, self.spotted(f, &rings))).collect();
        // 大地图势力多、地方大，给每家建一张全图的表太慢：敌军按 16 格一块分好，只查附近几块
        let mut blocks: HashMap<(i32, i32), Vec<(Axial, Faction)>> = HashMap::new();
        if self.many {
            // 附近全是自己人的，谁也用不着查到他
            let edge = spread(&self.units, |u| {
                let (col, row) = axial_to_offset(u.pos);
                u.strength > 0.0 && is_combat(u.kind) && self.tile_idx(u.pos).is_some() && self.occ.foe_near(col, row, u.faction)
            });
            for (u, _) in self.units.iter().zip(edge).filter(|x| x.1) {
                let b = blocks.entry((u.pos.q >> 4, u.pos.r >> 4)).or_default();
                if !b.contains(&(u.pos, u.faction)) {
                    b.push((u.pos, u.faction));
                }
            }
        }
        let (range, near) = (self.vision(), self.vision() / 16 + 1);
        // 每格只看本回合的局面，互不影响，可以分给几个线程算
        spread(&digging, |&(ti, (f, ordered))| {
            if let Some(d) = ordered {
                return Some((ti, d, f));
            }
            let pos = self.tiles.pos(ti);
            if self.many {
                // 附近没有别家的人就不用找了，绝大多数守军都是这样
                let (col, row) = axial_to_offset(pos);
                if !self.occ.foe_near(col, row, f) {
                    return None;
                }
            }
            let dug = self.tiles.dug(ti);
            if self.many {
                let (a, b) = (pos.q >> 4, pos.r >> 4);
                let mut at: Vec<(i32, i32, i32, i32)> = (a - near..=a + near)
                    .flat_map(|x| (b - near..=b + near).map(move |y| (x, y)))
                    .filter_map(|k| blocks.get(&k))
                    .flatten()
                    .filter(|x| self.occ.hostile(f, x.1) && (1..=range).contains(&hex_distance(x.0, pos)))
                    .map(|x| (hex_distance(x.0, pos), hex_dir_toward(pos, x.0).map_or(0, |d| dug[d]), x.0.q, x.0.r))
                    .collect();
                at.sort_unstable();
                at.dedup();
                let foe = at.into_iter().map(|x| Axial { q: x.2, r: x.3 }).find(|&p| self.seen_from_rings(f, p, &rings))?;
                return hex_dir_toward(pos, foe).map(|d| (ti, d, f));
            }
            let (col, row) = axial_to_offset(pos);
            let seen = foes.get(&f).filter(|_| self.occ.foe_near(col, row, f));
            let foe = seen.and_then(|seen| {
                rings.iter().find_map(|ring| {
                    ring.iter()
                        .map(|o| Axial { q: pos.q + o.q, r: pos.r + o.r })
                        .filter(|&p| self.tile_idx(p).is_some_and(|k| *seen.get(k)))
                        .min_by_key(|&p| (hex_dir_toward(pos, p).map_or(0, |d| dug[d]), p.q, p.r))
                })
            });
            // 势力多于两个时没有「敌方大本营」，看不见敌人就先不挖
            let toward = foe.or_else(|| (!self.many).then(|| self.terrain.hq(f.enemy())))?;
            hex_dir_toward(pos, toward).map(|d| (ti, d, f))
        })
        .into_iter()
        .flatten()
        .collect()
    }

    /// `f` 一方现在看得见的别家战斗单位（下标），停战的、盟友的也在里面。玩家画面用。
    pub fn visible_foes(&mut self, f: Faction) -> Vec<usize> {
        self.rebuild_occupancy();
        self.in_sight(f, true)
    }

    /// 看得见的敌军。占位表要先核对过（`rebuild_occupancy`）。几家同时看的时候用。
    pub(crate) fn foes_in_sight(&self, f: Faction) -> Vec<usize> {
        self.in_sight(f, false)
    }

    fn in_sight(&self, f: Faction, all: bool) -> Vec<usize> {
        let near: Vec<(usize, usize)> = self.occ.close_foes(f, self.cols, all).into_iter().filter(|&i| is_combat(self.units[i].kind)).filter_map(|i| Some((i, self.tile_idx(self.units[i].pos)?))).collect();
        let mut at: Vec<usize> = near.iter().map(|x| x.1).collect();
        at.sort_unstable();
        at.dedup();
        let rings = hex_rings(self.vision());
        let seen = spread(&at, |&k| self.seen_from_rings(f, self.tiles.pos(k), &rings));
        near.into_iter().filter(|(_, k)| seen[at.binary_search(k).unwrap()]).map(|x| x.0).collect()
    }

    /// `f` 一方看得见的敌军战斗单位都在哪些格（`rings` = 视野内的各圈）。用占位表。
    fn spotted(&self, f: Faction, rings: &[Vec<Axial>]) -> Paged<bool> {
        let mut out = Paged::new(self.tiles.len());
        let close = |u: &Unit| {
            let (c, r) = axial_to_offset(u.pos);
            self.occ.near(c, r, f)
        };
        let mut at: Vec<usize> = self.units.iter().filter(|u| u.strength > 0.0 && u.faction != f && is_combat(u.kind) && close(u)).filter_map(|u| self.tile_idx(u.pos)).collect();
        at.sort_unstable();
        at.dedup();
        for (&k, seen) in at.iter().zip(spread(&at, |&k| self.seen_from_rings(f, self.tiles.pos(k), rings))) {
            if seen {
                *out.get_mut(k) = true;
            }
        }
        out
    }

    /// `f` 一方有没有单位看得见 `at`：从近到远一圈圈找。
    fn seen_from_rings(&self, f: Faction, at: Axial, rings: &[Vec<Axial>]) -> bool {
        let (col, row) = axial_to_offset(at);
        if !self.occ.near(col, row, f) {
            return false;
        }
        let stands = |p: Axial| {
            let c = self.grid_index(p);
            c >= 0 && self.occ.at(c as usize, f).any(|k| self.units[k].strength > 0.0)
        };
        stands(at)
            || rings.iter().enumerate().any(|(k, ring)| {
                ring.iter().any(|o| {
                    let p = Axial { q: at.q + o.q, r: at.r + o.r };
                    stands(p) && self.terrain.sees(p, at, k as i32 + 1)
                })
            })
    }

    /// 近战、直射、炮击都结算完以后再挖：本回合这一格有己方连掉了兵力（交战中）就不挖。
    fn dig_entrenchment(&mut self, plan: &[(usize, usize, Faction)], fought: &std::collections::HashSet<(usize, Faction)>) {
        for &(ti, d, f) in plan {
            if fought.contains(&(ti, f)) {
                continue;
            }
            let mut dug = self.tiles.dug(ti);
            let most = if self.terrain.ground(self.tiles.pos(ti)) == crate::campaign::ROCK { ENTRENCH_MAX / 2 } else { ENTRENCH_MAX };
            dug[d] = (dug[d] + 1).min(most.max(dug[d]));
            self.tiles.set_dug(ti, dug);
        }
        self.refresh_unit_entrench();
    }

    /// 每个连的战壕等级（显示、AI 估算用）= 所在格工事最深的一级（停着才算）。
    /// 实际结算按来袭方向：近战、步兵直射看攻击方从哪面来，炮击不分方向。
    fn refresh_unit_entrench(&mut self) {
        let (cols, rows, tiles) = (self.cols, self.rows, &self.tiles);
        each_mut(&mut self.units, |u| {
            if u.strength <= 0.0 {
                return;
            }
            u.entrench = match grid_cell(u.pos, cols, rows) {
                c if c >= 0 && u.path.is_empty() => trench_max(&tiles.dug(c as usize)),
                _ => 0,
            };
            u.dug_ticks = u.entrench;
        });
    }

    /// 守在 `pos` 的连（停着）对从 `from` 来的攻击有几级工事。
    fn trench_vs(&self, unit: usize, from: Axial) -> i32 {
        let u = &self.units[unit];
        if !u.path.is_empty() {
            return 0;
        }
        match (self.tile_idx(u.pos), hex_dir_toward(u.pos, from)) {
            (Some(ti), Some(d)) => trench_from(&self.tiles.dug(ti), d),
            _ => 0,
        }
    }

    /// 直接设定某一格的工事，四面都挖（测试与工具用）。
    pub fn fortify(&mut self, pos: Axial, ticks: i32) {
        if let Some(ti) = self.tile_idx(pos) {
            self.tiles.set_dug(ti, [ticks; 6]);
        }
        self.refresh_unit_entrench();
    }

    /// 直接设定某一格朝某个方向的工事（测试与工具用）。
    pub fn fortify_dir(&mut self, pos: Axial, dir: usize, ticks: i32) {
        if let Some(ti) = self.tile_idx(pos) {
            let mut dug = [0; 6];
            dug[dir % 6] = ticks;
            self.tiles.set_dug(ti, dug);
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
            if dist >= 2 && dist <= t.range && self.foe_at(goal, faction) && self.can_spot(i, goal) {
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
        if !u.path.is_empty() && hex_distance(u.pos, u.path[0]) == 1 && self.foe_at(u.path[0], u.faction) && !self.terrain.cliff(u.pos, u.path[0]) {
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
                if d < 1 || d > rng || d >= best_dist || (d == 1 && !self.terrain.cliff(u.pos, p)) {
                    continue;
                }
                if self.foe_at(p, u.faction) && self.terrain.sees(u.pos, p, rng) {
                    best_dist = d;
                    best = Some(p);
                }
            }
        }
        best
    }

    /// 被炮击命中的部队记入 suppressed（压制：本回合行军速度 -1），而不是 engaged（原地不动）。
    fn resolve_ranged_bombardments(&mut self, engaged: &mut [bool], suppressed: &mut [bool], slowed: &mut [bool], fired: &mut [bool]) {
        struct Group {
            target: Axial,
            shooters: Vec<usize>,
            shooter_faction: Faction,
            fire: bool, // 步兵火力（2 格压制射击，不使射手停步、威力打折）
        }
        let mut groups: BTreeMap<String, Group> = BTreeMap::new();
        let (rings, gun_rings) = (hex_rings(self.vision()), hex_rings(ARTILLERY.range));

        // 每个连打谁只看这一刻的局面，互不影响，分给几个核找；下面再按次序记账
        let aim = |i: usize| -> Option<(Option<Axial>, bool)> {
            // 附近没有别家的人，不用找目标；有指定目标的炮兵要往下走，好把失效的目标清掉
            if self.units[i].bombard_target.is_none() {
                let (col, row) = axial_to_offset(self.units[i].pos);
                if !self.occ.foe_near(col, row, self.units[i].faction) {
                    return None;
                }
            }
            // 溃退中的连不开火
            if self.units[i].strength <= 0.0 || self.routing.contains(&self.units[i].id) {
                return None;
            }
            let t = tpl(self.units[i].kind);
            if t.range < 2 || self.afloat(self.units[i].pos) {
                return None;
            }
            let mut lost = false;
            let (upos, ufaction) = (self.units[i].pos, self.units[i].faction);
            let is_inf = self.units[i].kind != UnitKind::Artillery;
            let mut target_pos: Option<Axial> = None;
            if is_inf {
                target_pos = self.infantry_fire_target(i, t.range);
            } else if let Some(bt) = self.units[i].bombard_target {
                let d = hex_distance(upos, bt);
                if d >= 2 && d <= t.range && self.foe_at(bt, ufaction) && self.can_spot(i, bt) {
                    target_pos = Some(bt);
                } else {
                    lost = true;
                }
            }
            if !is_inf && target_pos.is_none() && self.units[i].path.is_empty() {
                let (col, row) = axial_to_offset(upos);
                if self.occ.foe_near(col, row, ufaction) {
                    // 最近的一圈里，看得见的敌军中下标最小的
                    target_pos = gun_rings[1..t.range as usize].iter().find_map(|ring| {
                        ring.iter()
                            .map(|o| Axial { q: upos.q + o.q, r: upos.r + o.r })
                            .filter_map(|p| Some((self.occ.foes(self.tile_idx(p)?, ufaction).next()?, p)))
                            .filter(|&(_, p)| self.terrain.sees(upos, p, self.vision()) || self.seen_from_rings(ufaction, p, &rings))
                            .min_by_key(|x| x.0)
                            .map(|x| x.1)
                    });
                }
            }
            Some((target_pos, lost))
        };
        let all: Vec<usize> = (0..self.units.len()).collect();
        let aims = spread(&all, |&i| aim(i));
        for (i, aimed) in aims.into_iter().enumerate() {
            let Some((target_pos, lost)) = aimed else { continue };
            if lost {
                self.units[i].bombard_target = None;
            }
            let Some(tp) = target_pos else { continue };
            let (ufaction, is_inf) = (self.units[i].faction, self.units[i].kind != UnitKind::Artillery);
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
                .foes_at(g.target, g.shooter_faction)
                .into_iter()
                .filter(|&idx| self.units[idx].strength > 0.0)
                .collect();
            if alive_defs.is_empty() {
                continue;
            }
            for &k in &g.shooters {
                fired[k] = true;
            }
            let def_tile = self.tile_idx(g.target).map(|_| axial_to_offset(g.target));
            let lead = self.pick_lead(&alive_defs);
            let lead_tpl = tpl(self.units[lead].kind);

            // 远程火力逐门结算：每门炮单独与目标防御比、各算一份伤害再相加。
            let mut shot_atk: Vec<f64> = Vec::with_capacity(g.shooters.len());
            let mut spot: Vec<f64> = Vec::with_capacity(g.shooters.len()); // 炮兵自己看不见目标时打折
            let mut from_list: Vec<Axial> = Vec::new();
            let mut from_set: HashSet<Axial> = HashSet::new();
            for &s_idx in &g.shooters {
                let sh = &self.units[s_idx];
                let sh_tpl = tpl(sh.kind);
                let str_ratio = f64::max(0.30, sh.strength / f64::max(1.0, sh_tpl.max_strength));
                if g.fire {
                    shot_atk.push(sh_tpl.attack * str_ratio * sh.attack_penalty * INFANTRY_FIRE_FACTOR * unit_supply_factor(sh));
                } else {
                    shot_atk.push(sh_tpl.attack * str_ratio * sh.attack_penalty * unit_supply_factor(sh));
                }
                spot.push(if self.terrain.sees(sh.pos, g.target, self.vision()) { 1.0 } else { SPOTTED_FIRE_FACTOR });
                if from_set.insert(sh.pos) {
                    from_list.push(sh.pos);
                }
            }

            let def_str_ratio = f64::max(0.25, self.units[lead].strength / f64::max(1.0, lead_tpl.max_strength));
            let eff_def = lead_tpl.defense * def_str_ratio;
            let mut hits: Vec<(usize, f64)> = Vec::new();
            let mut dmg = 0.0;
            let (cover, mul) = (self.terrain.cover(g.target), self.attack_mul[side_no(g.shooter_faction)]);
            if g.fire {
                let mut sum = 0.0;
                for (k, &a) in shot_atk.iter().enumerate() {
                    let lvl = self.trench_vs(lead, self.units[g.shooters[k]].pos);
                    let up = self.terrain.uphill_factor(self.units[g.shooters[k]].pos, g.target);
                    sum += compute_casualties(a, eff_def) * entrench_factor_fire(lvl) * up * cover * mul;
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
                    for (&a, &k) in shot_atk.iter().zip(&spot) {
                        sum += compute_casualties(a, eff) * k;
                    }
                    let spread = if du.deployed() { DEPLOYED_ART_FACTOR } else { 1.0 };
                    let d = sum * factor * entrench_factor_art(du.entrench) * spread * cover * mul;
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
                    let dug = self.tiles.dug(ti).map(|x| (x - BOMBARD_DIG_LOSS).max(0));
                    self.tiles.set_dug(ti, dug);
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

            let side = v.faction.label();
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

    fn resolve_melee_combats(&mut self, engaged: &mut [bool], suppressed: &[bool], melee: &mut [bool]) {
        struct Clash {
            target_pos: Axial,
            attacker_faction: Faction,
            attackers: Vec<usize>,
        }
        let mut clashes: BTreeMap<String, Clash> = BTreeMap::new();

        for i in 0..self.units.len() {
            let u = &self.units[i];
            // 组织度太低：不能发起（或继续）近战进攻
            if u.strength <= 0.0 || u.path.is_empty() || !is_combat(u.kind) || u.morale < org_max(u.kind) * ORG_ATTACK_MIN_FRAC || self.routing.contains(&u.id) {
                continue;
            }
            let next = u.path[0];
            if hex_distance(u.pos, next) != 1 || self.terrain.cliff(u.pos, next) || self.afloat(u.pos) {
                continue;
            }
            let faction = u.faction;
            if self.foe_at(next, faction) {
                engaged[i] = true;
                let key = format!("{}:{},{}", faction.key(), next.q, next.r);
                clashes
                    .entry(key)
                    .or_insert(Clash { target_pos: next, attacker_faction: faction, attackers: Vec::new() })
                    .attackers
                    .push(i);
            }
        }

        // 攻防方（钢铁雄心式）：所在格正被进攻的连只能防守，不能再主动发起新的进攻。
        // 已经在进攻的（上回合就是进攻方）照常；两个连同时互相发起进攻时两边都算进攻方
        // （只有“先手”的一方——在继续进攻、或自己没挨打——才能把对方压成守方）。
        {
            let mut onto: HashMap<Axial, Vec<&Clash>> = HashMap::new();
            for c in clashes.values() {
                onto.entry(c.target_pos).or_default().push(c);
            }
            // 正在进攻 `pos` 格里 `f` 一方的各路敌人
            let (onto, occ) = (&onto, &self.occ);
            let under_attack = |pos: Axial, f: Faction| onto.get(&pos).into_iter().flatten().filter(move |c| occ.hostile(f, c.attacker_faction));
            let mut cancel: HashSet<usize> = HashSet::new();
            for c in clashes.values() {
                for &i in &c.attackers {
                    let u = &self.units[i];
                    if self.attacking.contains(&u.id) {
                        continue;
                    }
                    let pressed = under_attack(u.pos, u.faction).flat_map(|c| &c.attackers).any(|&v| {
                        let vu = &self.units[v];
                        self.attacking.contains(&vu.id) || under_attack(vu.pos, vu.faction).next().is_none()
                    });
                    if pressed {
                        cancel.insert(i);
                    }
                }
            }
            if !cancel.is_empty() {
                for c in clashes.values_mut() {
                    c.attackers.retain(|i| !cancel.contains(i));
                }
                clashes.retain(|_, c| !c.attackers.is_empty());
            }
        }
        let mut attacking_now: HashSet<String> = HashSet::new();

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
                .foes_at(c.target_pos, c.attacker_faction)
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

            let lead = self.pick_lead(&def_indices);
            for &k in def_indices.iter().chain(valid_att.iter()) {
                melee[k] = true;
            }
            let lead_tpl = tpl(self.units[lead].kind);

            // 每个连用自己的攻防结算，不先把攻击或防御加总再套公式（同炮击逐门、直射逐连）：
            // ① 每个攻方连各自的攻击（乘自己的堆叠效率与夹击加成）对守方主守军的防御算一份杀伤，相加；
            //    工事按这个连自己来袭的方向算。
            // ② 守方每个连的反击分别打每一个冲上来的攻方连，各自对它自己的防御算。挤上来的连越多，挨打的也越多。
            let mut def_fire: Vec<f64> = Vec::with_capacity(def_indices.len());
            for &d_idx in &def_indices {
                engaged[d_idx] = true;
                // 行军中挨打：行军中断（攒的进度清零），防御不打折
                // （溃退中的连不算：它挨着打也在撤）
                if !self.units[d_idx].path.is_empty() && !self.attacking.contains(&self.units[d_idx].id) && !self.routing.contains(&self.units[d_idx].id) && is_combat(self.units[d_idx].kind) {
                    self.units[d_idx].move_progress = 0;
                }
                let d = &self.units[d_idx];
                let dt = tpl(d.kind);
                let d_ratio = f64::max(0.25, d.strength / f64::max(1.0, dt.max_strength));
                let pinned = if suppressed.get(d_idx).copied().unwrap_or(false) { SUPPRESSED_RETURN_FIRE } else { 1.0 };
                let routed = if self.routing.contains(&d.id) { ROUT_RETURN_FIRE } else { 1.0 };
                let sea = if self.afloat(d.pos) { 0.0 } else { 1.0 };
                def_fire.push(dt.attack * d_ratio * d.attack_penalty * pinned * routed * unit_supply_factor(d) * sea);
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
                let atk = at.attack * str_ratio * att.attack_penalty * flank_bonus * unit_supply_factor(att);
                raw_to_def += compute_casualties(atk, eff_def) * entrench_factor(self.trench_vs(lead, att.pos)) * self.terrain.uphill_factor(att.pos, c.target_pos) * self.terrain.cover(c.target_pos) * self.attack_mul[side_no(att.faction)];
                let my_def = at.defense * str_ratio;
                // 守方每个连的反击按冲上来的连数平分（一个连没法同时对六个方向都打出全力），进攻方再多挨 ATTACKER_LOSS_FACTOR 倍
                let n_att = valid_att.len() as f64;
                raw_to_att.push(def_fire.iter().map(|&f| compute_casualties(f, my_def)).sum::<f64>() / n_att * ATTACKER_LOSS_FACTOR * self.terrain.uphill_factor(c.target_pos, att.pos) * self.terrain.cover(att.pos) * self.attack_mul[side_no(self.units[lead].faction)]);
            }
            for &idx in &valid_att {
                attacking_now.insert(self.units[idx].id.clone());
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

        self.attacking = attacking_now;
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

        // 几方同时清空一格：只有头一个开得进去
        let mut entered: HashMap<Axial, Faction> = HashMap::new();
        for r in results {
            let def_tile = self
                .tile_idx(r.target_pos)
                .map(|ti| (ti, axial_to_offset(r.target_pos).0, axial_to_offset(r.target_pos).1));
            let any_def_left = r.def_indices.iter().any(|&d| self.units[d].strength > 0.0);
            let (dcol, drow) = def_tile.map(|(_, c, r)| (c, r)).unwrap_or((0, 0));
            if !any_def_left {
                let mut advanced = 0;
                let open = !self.afloat(r.target_pos) && *entered.entry(r.target_pos).or_insert(r.attacker_faction) == r.attacker_faction;
                for &a_idx in r.valid_att.iter().filter(|_| open) {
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
                        self.tiles.set_controller(ti, r.attacker_faction);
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

    fn prune_destroyed_units(&mut self, engaged: &mut Vec<bool>, suppressed: &mut Vec<bool>, slowed: &mut Vec<bool>, surrendered: &[String]) {
        // 多数回合一个连也没少，名册原样留着
        if self.units.iter().all(|u| u.strength > 0.0) {
            return;
        }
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
                Some(_) => axial_to_offset(u.pos),
                None => (0, 0),
            };
            self.routing.remove(&u.id);
            self.transport_target.remove(&u.id);
            self.hauls.remove(&u.id);
            if u.kind == UnitKind::Transport {
                self.transports_lost[side_no(u.faction)] += 1;
            }
            let gave_up = surrendered.contains(&u.id);
            let side = u.faction.label();
            if self.many {
                *self.losses.entry(u.faction).or_default() += 1;
            }
            if u.faction == Faction::Blue {
                self.blue_lost += 1;
            } else {
                self.red_destroyed += 1;
            }
            if gave_up {
                self.add_log(format!("【{}投降】{} 在 ({},{}) 被围投降！", side, u.name, col, row));
            } else if u.faction == Faction::Blue {
                self.add_log(format!("【蓝方战损】{} 在 ({},{}) 覆没！", u.name, col, row));
            } else {
                self.add_log(format!("【红方战损】{} 在 ({},{}) 被全歼！", u.name, col, row));
            }
        }
        self.units = alive;
    }

    /// 一回合最多走 2 格，分两步：第一步人人都走；第二步只给速度超过 HEX_MOVE_COST 的单位（目前只有溃退的骑兵），
    /// 走完第一格贴上了敌方战斗单位就停下，不会一口气穿过防线。
    fn resolve_movement(&mut self, engaged: &[bool], suppressed: &[bool], slowed: &[bool]) {
        let moved = self.movement_step(engaged, suppressed, slowed, None);
        let fast: Vec<usize> = moved.into_iter().filter(|&i| self.current_speed(i) > HEX_MOVE_COST).collect();
        if fast.is_empty() {
            return;
        }
        self.rebuild_occupancy();
        let go: Vec<usize> = fast.iter().copied().filter(|&i| !self.next_to_enemy(i)).collect();
        if !go.is_empty() {
            self.movement_step(engaged, suppressed, slowed, Some(&go));
        }
        // 没走成第二步的，进度不留到下一回合攒成一大截
        for i in fast {
            let u = &mut self.units[i];
            u.move_progress = u.move_progress.min(HEX_MOVE_COST - 1);
        }
    }

    /// 单位这一回合的行军速度（溃退的按溃退速度）。
    fn current_speed(&self, i: usize) -> i32 {
        let u = &self.units[i];
        if self.routing.contains(&u.id) { rout_speed(u.kind, self.tick) } else { move_speed(u.kind, self.tick) }
    }

    /// 相邻 6 格里有没有敌方战斗单位。
    fn next_to_enemy(&self, i: usize) -> bool {
        let u = &self.units[i];
        u.pos.neighbors().iter().any(|&p| self.foes_at(p, u.faction).iter().any(|&e| is_combat(self.units[e].kind)) && !self.terrain.cliff(p, u.pos))
    }

    /// 同时移动一步，每个单位最多进 1 格，返回进了格的单位下标。敌方占用判断与重新寻路都基于本步开始时的占位；
    /// 同一步敌我双方都要进入的同一空格，双方都不进。`second` = 第二步：只动这些单位，不再加进度。
    fn movement_step(&mut self, engaged: &[bool], suppressed: &[bool], slowed: &[bool], second: Option<&[usize]>) -> Vec<usize> {
        // 控制区：展开的步兵连相邻 6 格（本格不算，本格有它就是敌占格）。谁展开着按这一步开始时算
        let holds: Vec<bool> = self.units.iter().map(|u| u.strength > 0.0 && matches!(u.kind, UnitKind::Infantry | UnitKind::Cavalry) && u.deployed()).collect();
        let mut moves: Vec<(usize, Axial, i32)> = Vec::new();
        let who: Vec<usize> = second.map_or_else(|| (0..self.units.len()).collect(), |s| s.to_vec());
        for i in who {
            // 溃退中的连挨打也照样撤
            let pinned = engaged[i] && !self.routing.contains(&self.units[i].id) && is_combat(self.units[i].kind);
            if self.units[i].strength <= 0.0 || pinned || self.units[i].path.is_empty() {
                continue;
            }
            let mut next = self.units[i].path[0];
            let (pos, faction) = (self.units[i].pos, self.units[i].faction);
            if hex_distance(pos, next) != 1 || self.terrain.cliff(pos, next) {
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
            if self.blocked_for(i, next) {
                continue;
            }
            // 在敌方控制区里挪到另一个敌方控制区格：要挤过去，行军进度翻倍
            let in_zoc = |a: Axial| {
                a.neighbors().iter().any(|&p| {
                    let c = grid_cell(p, self.cols, self.rows);
                    c >= 0 && self.occ.tally(c as usize, faction).1 && self.occ.foes(c as usize, faction).any(|k| holds[k] && !self.afloat(self.units[k].pos)) && !self.terrain.cliff(p, a)
                })
            };
            let (col, row) = axial_to_offset(pos);
            let cost = if self.occ.foe_near(col, row, faction) && in_zoc(pos) && in_zoc(next) { HEX_MOVE_COST * ZOC_MOVE_MULT } else { HEX_MOVE_COST } + self.terrain.extra_cost(pos, next);
            let speed = self.current_speed(i);
            let u = &mut self.units[i];
            u.move_required = cost;
            // 炮火压制、展开步兵的火力：减速而不钉死（步兵 3→2，炮兵 2→1）
            if second.is_none() {
                u.move_progress += if suppressed[i] || slowed[i] { speed - 1 } else { speed };
            }
            if u.move_progress >= cost {
                moves.push((i, next, grid_cell(next, self.cols, self.rows)));
            }
        }

        // 每格有哪些势力要进，战斗部队和运输队分开记：第一家是谁、还有没有别家
        // 两个盟友可以一起进；掺进第三家就算争抢
        type Want = Option<(Faction, Faction, bool)>;
        let mut claim: HashMap<i32, (Want, Want)> = HashMap::with_capacity(moves.len());
        for &(i, _, cell) in &moves {
            let (e, f) = (claim.entry(cell).or_default(), self.units[i].faction);
            let w = if is_combat(self.units[i].kind) { &mut e.0 } else { &mut e.1 };
            *w = Some(w.map_or((f, f, false), |(a, b, more)| if f == a || f == b { (a, b, more) } else if a == b && !self.occ.bars(a, f) { (a, f, more) } else { (a, b, true) }));
        }
        let mut moved = Vec::with_capacity(moves.len());
        for (i, next, cell) in moves {
            let faction = self.units[i].faction;
            // 和敌方战斗部队争一格时，运输队只有让的份
            let (fight, carts) = claim[&cell];
            let clash = if is_combat(self.units[i].kind) {
                fight.is_some_and(|w| w.2)
            } else {
                [fight, carts].into_iter().flatten().any(|(a, b, more)| more || a != faction || b != faction)
            };
            if clash {
                self.units[i].move_progress = (self.units[i].move_required - self.current_speed(i)).max(0);
                continue;
            }
            {
                let u = &mut self.units[i];
                u.pos = next;
                u.move_progress -= u.move_required;
                u.path.remove(0);
                if !u.path.is_empty() {
                    u.move_required = HEX_MOVE_COST + self.terrain.extra_cost(next, u.path[0]);
                } else {
                    u.move_progress = 0;
                    u.move_required = 0;
                }
            }
            if let Some(ti) = self.tile_idx(next) {
                // 运输队走过不算占领
                if is_combat(self.units[i].kind) {
                    self.tiles.set_controller(ti, faction);
                }
            }
            moved.push(i);
        }
        let carts = self.units.iter().any(|u| !is_combat(u.kind));
        for &i in moved.iter().filter(|_| carts) {
            if self.routing.contains(&self.units[i].id) {
                self.make_way(self.units[i].pos, self.units[i].faction.enemy());
            }
        }
        moved
    }

    /// 溃退的连冲进 `at`：站在那里的 `side` 方运输队让到旁边没有对方部队的格子；没处可让就被冲散。
    fn make_way(&mut self, at: Axial, side: Faction) {
        let carts: Vec<usize> = (0..self.units.len()).filter(|&k| self.units[k].pos == at && self.units[k].faction == side && self.units[k].strength > 0.0).collect();
        if carts.is_empty() {
            return;
        }
        let taken: HashSet<Axial> = self.units.iter().filter(|u| u.faction != side && u.strength > 0.0).map(|u| u.pos).collect();
        let spot = at.neighbors().into_iter().find(|&p| self.terrain.cell(p).is_some() && self.grid_index(p) >= 0 && !self.terrain.cliff(at, p) && !taken.contains(&p));
        for k in carts {
            let u = &mut self.units[k];
            u.path.clear();
            u.move_progress = 0;
            u.move_required = 0;
            match spot {
                Some(p) => u.pos = p,
                None => u.strength = 0.0,
            }
        }
    }

    /// 战役里到点的部队进场。
    fn arrive(&mut self) {
        let now = self.tick;
        let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|(t, _)| *t <= now);
        self.pending = rest;
        if let (Some((_, u)), Some(c)) = (due.first(), self.terrain.campaign) {
            let near = c.places.iter().min_by_key(|p| hex_distance(offset_to_axial(p.1, p.2), u.pos)).map_or("", |p| p.0);
            let who = c.side_name(u.faction);
            if c.goal == crate::campaign::Goal::City {
                self.add_log(format!("【登陆】{who} {} 个连在{near}上岸", due.len()));
            } else {
                let (x, y) = axial_to_offset(u.pos);
                let ew = if x * 3 < c.cols { "西" } else if x * 3 > c.cols * 2 { "东" } else { "" };
                let ns = if y * 3 < c.rows { "北" } else if y * 3 > c.rows * 2 { "南" } else { "" };
                let n = due.iter().filter(|(_, u)| is_combat(u.kind)).count();
                self.add_log(format!("【增援】{who} {n} 个连从{ew}{ns}边 ({x},{y}) 一带进入战场"));
            }
        }
        self.units.extend(due.into_iter().map(|(_, u)| u));
    }

    /// 有几个援军的连已经和被围部队挨上：`LINK` 格内有至少 `LINK_UNITS` 个被围的连。
    pub fn relief_near(&self, target: &str) -> usize {
        self.beside(target).filter(|u| !self.trapped.contains(&u.id)).count()
    }

    /// 被围部队身边的友军战斗单位：`LINK` 格内有至少 `LINK_UNITS` 个被围的连。
    fn beside<'a>(&'a self, target: &'a str) -> impl Iterator<Item = &'a Unit> + 'a {
        use crate::campaign::{LINK, LINK_UNITS};
        let blue = move |inside: bool| self.units.iter().filter(move |u| u.faction == Faction::Blue && u.strength > 0.0 && is_combat(u.kind) && u.id.starts_with(target) == inside);
        let ring: Vec<Axial> = blue(true).map(|u| u.pos).collect();
        blue(false).filter(move |u| ring.iter().filter(|&&p| hex_distance(p, u.pos) <= LINK).count() >= LINK_UNITS)
    }

    /// 被围部队有没有出路：从师部出发、不进挨着敌军战斗部队的格子，能不能走到任何一个还开着的援军补给点。
    pub fn corridor_open(&self, c: &'static crate::campaign::Campaign, target: &str) -> bool {
        let n = self.tiles.len();
        let mut shut = vec![false; n];
        for u in self.units.iter().filter(|u| u.faction == Faction::Red && u.strength > 0.0 && is_combat(u.kind)) {
            for p in std::iter::once(u.pos).chain(u.pos.neighbors()) {
                let k = grid_cell(p, self.cols, self.rows);
                if k >= 0 {
                    shut[k as usize] = true;
                }
            }
        }
        let goals: Vec<Axial> = c.depots.iter().filter(|d| d.faction == Faction::Blue && d.prefix != target && self.depot_open(d)).map(|d| offset_to_axial(d.at.0, d.at.1)).collect();
        // 师部本身哪怕贴着敌人也从这里出发
        let hq = self.terrain.hq(Faction::Blue);
        let mut queue = vec![hq];
        let mut k = 0;
        while k < queue.len() {
            let p = queue[k];
            k += 1;
            if goals.contains(&p) {
                return true;
            }
            for nb in p.neighbors() {
                let c = grid_cell(nb, self.cols, self.rows);
                if c >= 0 && !shut[c as usize] && self.terrain.cell(nb).is_some() && !self.terrain.cliff(p, nb) {
                    shut[c as usize] = true;
                    queue.push(nb);
                }
            }
        }
        false
    }

    /// 补给点易手写进战报（几系部队共用的只写一次）。
    fn note_depots(&mut self, c: &'static crate::campaign::Campaign) {
        for (k, d) in c.depots.iter().enumerate() {
            let (was, lost) = (self.depots_lost >> k & 1 == 1, !self.depot_open(d));
            if was == lost {
                continue;
            }
            self.depots_lost ^= 1 << k;
            if c.depots[..k].iter().any(|e| e.at == d.at) {
                continue;
            }
            let who = c.side_name(d.faction);
            self.add_log(if lost {
                let others = c.depots.iter().any(|e| e.faction == d.faction && e.prefix == d.prefix && self.depot_open(e));
                let then = if others { "只能改从别处补给" } else { "靠它补给的部队只剩随身的存量" };
                format!("【补给点失守】{who}丢了{} ({},{})，{then}", d.name, d.at.0, d.at.1)
            } else {
                format!("【补给点夺回】{who}夺回{} ({},{})，恢复补给", d.name, d.at.0, d.at.1)
            });
        }
    }

    /// 围歼对解围的胜负。
    fn check_encircle(&mut self, c: &'static crate::campaign::Campaign, target: &str, left: f64, hold: i32) {
        let alive: f64 = self.units.iter().filter(|u| u.id.starts_with(target) && is_combat(u.kind)).map(|u| u.strength.max(0.0)).sum();
        let share = alive / c.muster(target);
        if self.corridor_open(c, target) {
            if self.cut < crate::campaign::CUT_TICKS {
                self.cut = 0;
            } else if self.relief_near(target) < crate::campaign::LINK_UNITS {
                self.linked = 0;
            } else {
                if self.linked == 0 {
                    self.add_log(format!("【会师】援军打到被围部队身边，再保持 {} 就解围！", battle_elapsed(hold)));
                }
                self.linked += 1;
            }
        } else {
            self.cut += 1;
            self.linked = 0;
            if self.cut == crate::campaign::CUT_TICKS {
                self.trapped = self.beside(target).map(|u| u.id.clone()).collect();
                self.add_log("【合围】所有出路被切断已满 6 小时，被围部队陷入包围".to_string());
            }
        }
        let (b, r) = (c.side_name(Faction::Blue), c.side_name(Faction::Red));
        let now = c.clock(self.tick);
        let (w, why) = if share <= left {
            (Faction::Red, format!("{r}在 {now} 吃掉了被围部队，比历史早 {}，{r}胜！", battle_elapsed((c.deadline - self.tick).max(0))))
        } else if self.linked >= hold {
            (Faction::Blue, format!("{b}援军在 {now} 打通包围圈会师，{b}胜！"))
        } else if self.tick >= c.deadline {
            (Faction::Blue, format!("被围部队撑过了历史上的覆没时刻（{}），还剩 {:.0}% 兵力，{b}胜！", c.clock(c.deadline), share * 100.0))
        } else {
            return;
        };
        self.winner = Some(w);
        self.win_reason = why.clone();
        self.add_log(why);
    }

    /// 战役的胜负：目标城区里没有守军、且进攻方占住中心格 = 蓝胜；守过期限 = 红胜。
    fn check_campaign(&mut self, c: &'static crate::campaign::Campaign) {
        let center = self.terrain.hq(Faction::Red);
        let alive = |f: Faction| self.units.iter().filter(move |u| u.faction == f && u.strength > 0.0 && is_combat(u.kind));
        let held = alive(Faction::Red).any(|u| self.terrain.ground(u.pos) == crate::campaign::CITY);
        let taken = !held && alive(Faction::Blue).any(|u| u.pos == center);
        let broken = alive(Faction::Blue).next().is_none() && self.pending.is_empty();
        let early = battle_elapsed((c.deadline - self.tick).max(0));
        let (a, d) = (c.side_name(Faction::Blue), c.side_name(Faction::Red));
        let (w, why) = if self.tick >= c.deadline {
            (Faction::Red, format!("{d}守过了历史上的失守时刻（{}），{d}胜！", c.clock(c.deadline)))
        } else if taken {
            (Faction::Blue, format!("{a}在 {} 攻占城区，比历史早 {early}，{a}胜！", c.clock(self.tick)))
        } else if broken {
            (Faction::Red, format!("{a}战斗部队全部覆没，{d}守住城区，{d}胜！"))
        } else {
            return;
        };
        self.winner = Some(w);
        self.win_reason = why.clone();
        self.add_log(why);
    }

    fn check_victory(&mut self) {
        if self.many {
            return;
        }
        if let Some(c) = self.terrain.campaign {
            self.note_depots(c);
            return match c.goal {
                crate::campaign::Goal::City => self.check_campaign(c),
                crate::campaign::Goal::Encircle { target, left, hold } => self.check_encircle(c, target, left, hold),
            };
        }
        // 攻占大本营：有部队站在敌方大本营上（守军被清空后才能开进去），并连续守满 HQ_HOLD_TICKS 回合
        let hq_b = self.terrain.hq(Faction::Blue);
        let hq_r = self.terrain.hq(Faction::Red);
        let blue_on = self.units.iter().any(|u| u.faction == Faction::Blue && u.pos == hq_r && is_combat(u.kind));
        let red_on = self.units.iter().any(|u| u.faction == Faction::Red && u.pos == hq_b && is_combat(u.kind));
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
        // 全歼只数战斗单位：只剩运输队也算被全歼
        for u in self.units.iter().filter(|u| is_combat(u.kind)) {
            match u.faction {
                Faction::Blue => blue_alive += 1,
                _ => red_alive += 1,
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
}

#[cfg(test)]
mod second_step_tests {
    use super::*;

    /// 攒够两格进度的溃退骑兵向东走，返回这一回合走了几格；`foe` 是敌军位置。
    fn steps(foe: Option<Axial>) -> i32 {
        let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
        let c = offset_to_axial(40, 30);
        let mut cav = w.units.iter().find(|u| u.kind == UnitKind::Cavalry && u.faction == Faction::Blue).unwrap().clone();
        let mut inf = w.units.iter().find(|u| u.kind == UnitKind::Infantry && u.faction == Faction::Red).unwrap().clone();
        cav.pos = c;
        cav.path = (1..=4).map(|k| Axial { q: c.q + k, r: c.r }).collect();
        cav.move_progress = 3; // 本回合 +9 = 12，够走两格
        w.routing.insert(cav.id.clone());
        w.units = vec![cav];
        if let Some(p) = foe {
            inf.pos = p;
            w.units.push(inf);
        }
        w.rebuild_occupancy();
        let f = vec![false; w.units.len()];
        w.resolve_movement(&f, &f, &f);
        hex_distance(w.units[0].pos, c)
    }

    #[test]
    fn stops_after_first_step_when_next_to_enemy() {
        let c = offset_to_axial(40, 30);
        assert_eq!(steps(None), 2);
        // 敌军贴着第一格、不挡路：走完第一格就停
        assert_eq!(steps(Some(Axial { q: c.q + 1, r: c.r + 1 })), 1);
        // 敌军离得远：照走两格
        assert_eq!(steps(Some(Axial { q: c.q + 1, r: c.r + 6 })), 2);
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;

    /// 一批运输队分到几个线程上寻路，每条路都和单独算的一样
    #[test]
    fn threaded_routes_match_single_routes() {
        let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 200, 11, 12);
        w.rebuild_occupancy();
        let n = w.units.len();
        let jobs: Vec<(usize, Axial)> = (0..n).step_by(3).map(|i| (i, w.units[(i * 7 + 31) % n].pos)).filter(|&(i, g)| w.units[i].pos != g).collect();
        assert!(jobs.len() > 64);
        let single: Vec<Vec<Axial>> = jobs
            .iter()
            .map(|&(i, g)| {
                let (pos, f) = (w.units[i].pos, w.units[i].faction);
                let mut p = w.find_route(pos, f, g);
                if let Some(k) = p.iter().position(|&a| w.foe_at(a, f)) {
                    p.truncate(k);
                }
                p
            })
            .collect();
        for _ in 0..3 {
            w.route_all(&jobs);
            for (k, &(i, _)) in jobs.iter().enumerate() {
                assert_eq!(w.units[i].path, single[k]);
            }
        }
    }
}
