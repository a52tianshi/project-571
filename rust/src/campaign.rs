//! 战役：真实地图 + 编制 + 登陆时间表 + 胜负时刻。一个战役就是一份数据，加新战役只加数据。
//! 规则见 docs/superpowers/specs/2026-12-30-wenzhou-campaign-design.md。

use crate::engine::{offset_to_axial, Axial, Faction, UnitKind};
use crate::terrain::Terrain;
use std::sync::{Arc, OnceLock};

/// 地面：陆地、水（走不过去，不挡视线）、目标城区、其他城区。
pub const LAND: u8 = 0;
pub const WATER: u8 = 1;
pub const CITY: u8 = 2;
pub const TOWN: u8 = 3;
/// 水田、灌丛疏林、密林。
pub const PADDY: u8 = 4;
pub const SCRUB: u8 = 5;
pub const WOOD: u8 = 6;

/// 地面叫什么（界面用）。
pub fn ground_name(g: u8) -> &'static str {
    ["旱地", "水面", "城区", "城镇", "水田", "灌丛疏林", "密林"].get(g as usize).copied().unwrap_or("旱地")
}

/// 一批部队：到 `tick` 时出现在 `at`（列、行）附近，每格一个牌子。兵力 100 = 150 人。
pub struct Group {
    pub tick: i32,
    pub faction: Faction,
    pub kind: UnitKind,
    pub n: usize,
    pub strength: f64,
    pub id: &'static str,
    pub name: &'static str,
    pub at: (i32, i32),
    /// 防区半径（格）：只能在 `at` 周围这么远内活动；0 = 随便走。
    pub zone: i32,
}

pub struct Campaign {
    pub id: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub cols: i32,
    pub rows: i32,
    /// 开局回合（战场时钟从第 1 天 06:00 = 0 起算）和分胜负的回合。
    pub start_tick: i32,
    pub deadline: i32,
    /// 第 1 天是几月几日，界面显示日期用。
    pub month: i32,
    pub day1: i32,
    /// 蓝、红大本营（列、行）；红方的就是目标城区的中心格。
    pub hq: [(i32, i32); 2],
    /// 双方打出去的伤害倍数 [蓝, 红]（编制、素质、弹药的差别都折在这里）。
    pub attack: [f64; 2],
    pub side_names: [&'static str; 2],
    pub groups: &'static [Group],
    pub places: &'static [(&'static str, i32, i32)],
    /// 地图数据来源，界面角落要写出来。
    pub credit: &'static str,
    /// 公路（只画线，不影响走路）。
    pub roads: &'static [&'static [(i32, i32)]],
    data: &'static [u8],
}

impl std::fmt::Debug for Campaign {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Campaign({})", self.id)
    }
}

impl Campaign {
    pub fn heights(&self) -> &'static [u8] {
        &self.data[..(self.cols * self.rows) as usize]
    }

    pub fn ground(&self) -> &'static [u8] {
        &self.data[(self.cols * self.rows) as usize..]
    }

    /// 本战役的地形（整个进程共用一份，视线表只算一次）。
    pub fn terrain(&'static self) -> Arc<Terrain> {
        static T: OnceLock<Vec<Arc<Terrain>>> = OnceLock::new();
        let all = T.get_or_init(|| ALL.iter().map(|c| Terrain::build(c.cols, c.rows, c.heights().to_vec(), c.ground().to_vec(), Some(c))).collect());
        all[ALL.iter().position(|c| c.id == self.id).unwrap()].clone()
    }

    /// 「4月19日 03:00」
    pub fn clock(&self, tick: i32) -> String {
        let mins = crate::engine::BATTLE_START_HOUR * 60 + tick.max(0) * crate::engine::SECONDS_PER_TICK / 60;
        format!("{}月{}日 {:02}:{:02}", self.month, self.day1 + mins / 1440, mins / 60 % 24, mins % 60)
    }

    /// 把通用说法换成本战役的：蓝方 → 日军、红方 → 国军、「第2天 03:00」→「4月19日 03:00」。
    pub fn local(&self, s: &str) -> String {
        let s = s.replace("蓝方", self.side_names[0]).replace("红方", self.side_names[1]);
        let mut out = String::with_capacity(s.len());
        let mut rest = s.as_str();
        while let Some(i) = rest.find('第') {
            let tail = &rest[i + '第'.len_utf8()..];
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            out.push_str(&rest[..i]);
            match (tail[..digits].parse::<i32>(), tail[digits..].strip_prefix("天 ")) {
                (Ok(d), Some(after)) if after.as_bytes().first().is_some_and(u8::is_ascii_digit) => {
                    out.push_str(&format!("{}月{}日 ", self.month, self.day1 + d - 1));
                    rest = after;
                }
                _ => {
                    out.push('第');
                    rest = tail;
                }
            }
        }
        out + rest
    }

    /// 这支部队的防区（中心、半径）；没有限制返回 None。牌子编号 = 批次编号 + 两位序号。
    pub fn zone(&self, unit_id: &str) -> Option<(Axial, i32)> {
        let batch = unit_id.get(..unit_id.len().checked_sub(2)?)?;
        self.groups.iter().find(|g| g.id == batch && g.zone > 0).map(|g| (offset_to_axial(g.at.0, g.at.1), g.zone))
    }

    pub fn side_name(&self, f: Faction) -> &'static str {
        self.side_names[if f == Faction::Blue { 0 } else { 1 }]
    }
}

pub fn by_id(id: &str) -> Option<&'static Campaign> {
    ALL.iter().find(|c| c.id == id)
}

const B: Faction = Faction::Blue;
const R: Faction = Faction::Red;
const INF: UnitKind = UnitKind::Infantry;
const ART: UnitKind = UnitKind::Artillery;
const TRN: UnitKind = UnitKind::Transport;

/// 4 月 18 日 06:00 是第 0 回合；一小时 16 回合。
const fn at(day: i32, hour: i32) -> i32 {
    ((day - 18) * 24 + hour - 6) * 16
}

pub static ALL: &[Campaign] = &[Campaign {
    id: "wenzhou1941",
    title: "温州第一次沦陷 · 1941 年 4 月",
    desc: "日军在瑞安一带登陆，分两路北犯温州。4 月 20 日 13:00 之前攻占城区算日军胜，守过这个时刻算国军胜。",
    cols: 86,
    rows: 90,
    start_tick: at(19, 3),
    deadline: at(20, 13),
    month: 4,
    day1: 18,
    hq: [(15, 33), (71, 35)],
    // 国军 1.6：8 家 AI 打日军、ai-守城 打国军实测，按时破城约一半（见 docs/rules.md 12.4）
    attack: [1.0, 1.6],
    side_names: ["日军", "国军"],
    groups: &[
        Group { tick: at(19, 3), faction: B, kind: INF, n: 4, strength: 100.0, id: "b-inf-1", name: "日军步兵第1大队", at: (16, 33), zone: 0 },
        Group { tick: at(19, 3), faction: B, kind: INF, n: 4, strength: 100.0, id: "b-inf-3", name: "日军陆战队", at: (15, 34), zone: 0 },
        Group { tick: at(19, 3), faction: B, kind: ART, n: 2, strength: 100.0, id: "b-art-1", name: "日军炮兵", at: (15, 33), zone: 0 },
        Group { tick: at(19, 3), faction: B, kind: TRN, n: 3, strength: 100.0, id: "b-trn-1", name: "日军辎重", at: (15, 33), zone: 0 },
        Group { tick: at(19, 5), faction: B, kind: INF, n: 4, strength: 100.0, id: "b-inf-2", name: "日军步兵第2大队", at: (33, 20), zone: 0 },
        // 温州城防：不足千人
        Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 75.0, id: "r-inf-1", name: "国军第1营", at: (71, 35), zone: 0 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 75.0, id: "r-inf-2", name: "国军第1营（景山）", at: (68, 28), zone: 0 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 80.0, id: "r-inf-3", name: "永嘉警察大队", at: (70, 36), zone: 0 },
        Group { tick: at(19, 3), faction: R, kind: TRN, n: 2, strength: 100.0, id: "r-trn-1", name: "国军辎重", at: (72, 34), zone: 0 },
        // 瑞安、塘下警戒部队：可以边打边撤
        Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 75.0, id: "r-inf-4", name: "暂33师瑞安守备", at: (20, 30), zone: 0 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 1, strength: 75.0, id: "r-inf-5", name: "暂33师莘塍守备", at: (20, 40), zone: 0 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 1, strength: 75.0, id: "r-inf-6", name: "暂33师塘下守备", at: (31, 44), zone: 0 },
        // 其余各营分守江岸海岸，离不开防区
        Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 75.0, id: "r-inf-07", name: "暂33师寺前街守备", at: (52, 74), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 1, strength: 75.0, id: "r-inf-08", name: "暂33师宁村守备", at: (51, 79), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 1, strength: 75.0, id: "r-inf-09", name: "暂33师梅头守备", at: (31, 61), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 75.0, id: "r-inf-10", name: "暂33师状元桥守备", at: (62, 59), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 75.0, id: "r-inf-11", name: "暂33师瞿溪守备", at: (65, 7), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 3, strength: 75.0, id: "r-inf-12", name: "暂33师沙园守备", at: (8, 32), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 75.0, id: "r-inf-13", name: "暂33师仙降守备", at: (21, 11), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 3, strength: 75.0, id: "r-inf-14", name: "暂33师飞云江南岸守备", at: (12, 20), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 4, strength: 75.0, id: "r-inf-15", name: "暂33师瓯江北岸守备", at: (78, 35), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: INF, n: 4, strength: 75.0, id: "r-inf-16", name: "暂33师乐清方向守备", at: (81, 70), zone: 4 },
        Group { tick: at(19, 3), faction: R, kind: ART, n: 1, strength: 100.0, id: "r-art-1", name: "海军炮台", at: (50, 78), zone: 1 },
    ],
    places: &[
        ("温州城", 71, 35), ("瑞安县城", 20, 30), ("东山村", 15, 33), ("莘塍", 20, 40), ("塘下", 31, 44), ("白象", 51, 41), ("白门", 48, 32),
        ("老竹", 50, 19), ("半浦", 33, 20), ("沙园城", 8, 32), ("瞿溪", 65, 7), ("状元桥", 62, 59), ("寺前街", 52, 74), ("宁村所城", 51, 79),
        ("梅头所城", 31, 61), ("海安所城", 30, 54), ("桐溪", 42, 10), ("仙降", 21, 11), ("景山（莲花心）", 68, 28),
    ],
    credit: "海拔 AWS Terrain Tiles · 江河 © OpenStreetMap 贡献者 · 海岸、城墙、公路、水田据 1944 年美军测绘局 1:25 万图 · 树林按 © ESA WorldCover 2021 推测",
    roads: &[
        &[(19, 31), (17, 39), (18, 41), (23, 44), (26, 45), (32, 44), (37, 42), (43, 40), (49, 38), (51, 42), (55, 43), (58, 42), (62, 41), (67, 39), (70, 36)],
        &[(21, 30), (26, 31), (30, 35), (32, 35), (35, 30), (37, 30), (40, 31), (43, 31), (47, 32), (51, 35), (53, 34), (57, 35), (61, 35), (63, 33), (65, 33), (67, 35), (70, 36)],
    ],
    data: include_bytes!("campaigns/wenzhou.bin"),
}];
