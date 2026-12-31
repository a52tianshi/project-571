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
/// 裸岩：挖不深，工事最多一半。
pub const ROCK: u8 = 7;
/// 国界以外：不在战场里，走不进去（全国地图用）。
pub const OUTSIDE: u8 = 8;

/// 地面叫什么（界面用）。
pub fn ground_name(g: u8) -> &'static str {
    ["旱地", "水面", "城区", "城镇", "水田", "灌丛疏林", "密林", "裸岩"].get(g as usize).copied().unwrap_or("旱地")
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

/// 怎么分胜负。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goal {
    /// 蓝方到期前攻占红方城区算蓝胜，守过期限算红胜。
    City,
    /// 围歼对解围：蓝方编号以 `target` 开头的部队被围。到期前战斗兵力只剩开战时的 `left` 倍以下算红胜；
    /// 撑过期限，或者合围以后援军又打通出路会师（见 `World::corridor_open`、`relief_near`）并保持 `hold` 回合，算蓝胜。
    Encircle { target: &'static str, left: f64, hold: i32 },
}

/// 补给点：编号以 `prefix` 开头的部队到这里补满、装货；格子被敌人占着就关，夺回来再开。
pub struct Depot {
    pub faction: Faction,
    pub prefix: &'static str,
    pub name: &'static str,
    pub at: (i32, i32),
}

pub struct Campaign {
    pub goal: Goal,
    /// 空 = 大本营就是仓库。
    pub depots: &'static [Depot],
    pub id: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub cols: i32,
    pub rows: i32,
    /// 列号从南往北数的地图（攻方从南往北打）：画的时候转成上北下南。
    pub turned: bool,
    /// 开局回合（战场时钟从第 1 天 06:00 = 0 起算）和分胜负的回合。
    pub start_tick: i32,
    pub deadline: i32,
    /// 第 1 天是几月几日，界面显示日期用。
    pub month: i32,
    pub day1: i32,
    /// 蓝、红大本营（列、行）；红方的就是目标城区的中心格。
    pub hq: [(i32, i32); 2],
    /// 行军令：交给 AI 的蓝方部队，这么多格内看不见敌人就沿路往城里走，不停下来排队形；0 = 不用。
    pub march: i32,
    /// 双方打出去的伤害倍数 [蓝, 红]：日军训练和火力占优，国军一律 1.0；按战损比约 3:1 调。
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

/// 会师：援军的连 `LINK` 格内有至少 `LINK_UNITS` 个被围部队的连才算数，这样的援军也要有 `LINK_UNITS` 个。
pub const LINK: i32 = 5;
pub const LINK_UNITS: usize = 5;
/// 所有出路连续被堵这么多回合（6 小时）才算合围；合围以后再打通才算解围。
pub const CUT_TICKS: i32 = 96;

impl Campaign {
    /// 这支部队认哪一系的补给点：前缀最长的那一系。
    pub fn depot_class(&self, f: Faction, id: &str) -> &'static str {
        self.depots.iter().filter(|d| d.faction == f && id.starts_with(d.prefix)).map(|d| d.prefix).max_by_key(|p| p.len()).unwrap_or("")
    }

    pub fn depots_of(&self, f: Faction, id: &str) -> impl Iterator<Item = &'static Depot> {
        let class = self.depot_class(f, id);
        self.depots.iter().filter(move |d| d.faction == f && d.prefix == class)
    }

    /// 开战时一批部队的满编兵力之和（只算战斗单位）。
    pub fn muster(&self, prefix: &str) -> f64 {
        self.groups.iter().filter(|g| g.id.starts_with(prefix) && crate::engine::is_combat(g.kind)).map(|g| g.n as f64 * g.strength.min(crate::engine::tpl(g.kind).max_strength)).sum()
    }

    pub fn heights(&self) -> &'static [u8] {
        &self.data[..(self.cols * self.rows) as usize]
    }

    pub fn ground(&self) -> &'static [u8] {
        &self.data[(self.cols * self.rows) as usize..]
    }

    /// 本战役的地形（整个进程共用一份，视线表只算一次）。
    pub fn terrain(&'static self) -> Arc<Terrain> {
        static T: [OnceLock<Arc<Terrain>>; 8] = [const { OnceLock::new() }; 8];
        let k = archived().position(|c| c.id == self.id).unwrap();
        T[k].get_or_init(|| Terrain::build(self.cols, self.rows, self.heights().to_vec(), self.ground().to_vec(), Some(self))).clone()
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

/// 归档的战役（温州三场、孟良崮）：2026-12-31 起大厅不再放入口，代码、地图、复盘都保留，
/// 命令行 `--campaign <id>` 还能开。
pub fn archived() -> impl Iterator<Item = &'static Campaign> {
    ALL.iter().chain(LARGE)
}

pub fn by_id(id: &str) -> Option<&'static Campaign> {
    archived().find(|c| c.id == id)
}

/// 从部队名字拆出各级番号（从大到小，不含连）："4纵10师1团 3连" → ["4纵", "10师", "1团"]。
/// 在“数字 + 纵 / 军 / 师 / 旅 / 团”后面断开；没有这种番号的整个算一级。
pub fn echelons(unit: &str) -> Vec<&str> {
    let name = unit.rsplit_once(' ').filter(|(_, c)| c.ends_with('连')).map_or(unit, |(b, _)| b);
    let mut out = Vec::new();
    let (mut from, mut digit) = (0, false);
    let mut it = name.char_indices().peekable();
    while let Some((i, ch)) = it.next() {
        if digit && "纵军师旅团".contains(ch) {
            let mut end = i + ch.len_utf8();
            if ch == '师' && it.peek().is_some_and(|x| x.1 == '团') {
                end = it.next().map_or(end, |(j, c)| j + c.len_utf8()); // 日军的“师团”是一个词
            }
            // 后面只剩括号里的地点说明就不断开
            if !name[end..].starts_with('（') {
                out.push(&name[from..end]);
                from = end;
            }
        }
        digit = ch.is_ascii_digit();
    }
    if from < name.len() {
        out.push(&name[from..]);
    }
    out
}

#[path = "campaigns/menglianggu.rs"]
mod menglianggu;

const B: Faction = Faction::Blue;
const R: Faction = Faction::Red;
const INF: UnitKind = UnitKind::Infantry;
const ART: UnitKind = UnitKind::Artillery;
const TRN: UnitKind = UnitKind::Transport;

/// 第 `day` 天 `hour` 点是第几回合：第 1 天 06:00 是第 0 回合，一小时 16 回合。
const fn hm(day: i32, hour: i32) -> i32 {
    ((day - 1) * 24 + hour - 6) * 16
}

/// 第一次温州战役：4 月 18 日是第 1 天。
const fn at(day: i32, hour: i32) -> i32 {
    hm(day - 17, hour)
}

/// 第二、三次温州战役共用的地图：藤桥、瞿溪到永强，列从西往东，行从北往南。
const WEST: &[u8] = include_bytes!("campaigns/wenzhou_west.bin");
const CREDIT: &str = "海拔 AWS Terrain Tiles · 江河 © OpenStreetMap 贡献者 · 海岸、城墙、公路、水田据 1944 年美军测绘局 1:25 万图 · 树林按 © ESA WorldCover 2021 推测";
const WEST_PLACES: &[(&str, i32, i32)] = &[
    ("温州城", 40, 32), ("藤桥", 10, 19), ("宝昌岭头", 18, 19), ("天长岭", 16, 29), ("馒头处", 16, 27), ("上戍", 12, 11), ("岩门", 27, 22), ("瞿溪", 16, 40), ("白塔地", 21, 38), ("郭溪", 24, 38), ("任桥", 22, 41), ("阳岙", 32, 40), ("渚浦岭", 32, 36), ("莲花心", 34, 36), ("潘桥", 24, 49), ("白象", 46, 54), ("状元桥", 61, 43), ("寺前街", 73, 55), ("宁村所城", 78, 56),
];
const WEST_ROADS: &[&[(i32, i32)]] = &[
    &[(0, 2), (2, 2), (6, 3), (12, 4), (15, 2), (18, 2), (20, 4), (20, 7), (20, 11), (22, 11), (22, 13), (25, 15), (26, 17), (26, 21), (27, 26), (28, 28), (29, 30), (32, 32), (34, 31), (37, 31)],
    &[(6, 3), (7, 6), (8, 9), (9, 11), (10, 13), (11, 15), (10, 19), (13, 19), (17, 19), (18, 22), (17, 25), (16, 27), (15, 29), (13, 31), (14, 34), (14, 37), (16, 40), (18, 39), (20, 41), (22, 41), (23, 43), (25, 46), (26, 46), (27, 44), (30, 42), (31, 41), (33, 38), (35, 38), (36, 37), (38, 34)],
    &[(46, 56), (47, 51), (46, 48), (45, 43), (43, 37), (41, 34)],
];

pub static ALL: &[Campaign] = &[
    Campaign {
    goal: Goal::City,
    depots: &[],
    id: "wenzhou1941",
    title: "温州第一次沦陷 · 1941 年 4 月",
    desc: "日军在瑞安一带登陆，分两路北犯温州。4 月 20 日 13:00 之前攻占城区算日军胜，守过这个时刻算国军胜。",
    cols: 86,
    rows: 90,
    turned: true,
    start_tick: at(19, 3),
    deadline: at(20, 13),
    month: 4,
    day1: 18,
    hq: [(15, 33), (71, 35)],
    march: 0,
    attack: [2.1, 1.0],
    side_names: ["日军", "国军"],
    groups: &[
            Group { tick: at(19, 3), faction: B, kind: INF, n: 4, strength: 100.0, id: "b-inf-1", name: "日军第21联队第2大队", at: (16, 33), zone: 0 },
            Group { tick: at(19, 3), faction: B, kind: INF, n: 4, strength: 83.4, id: "b-inf-3", name: "日军陆战队", at: (15, 34), zone: 0 },
            Group { tick: at(19, 3), faction: B, kind: ART, n: 2, strength: 100.0, id: "b-art-1", name: "日军炮兵", at: (15, 33), zone: 0 },
            Group { tick: at(19, 3), faction: B, kind: TRN, n: 3, strength: 100.0, id: "b-trn-1", name: "日军辎重", at: (15, 33), zone: 0 },
            Group { tick: at(19, 5), faction: B, kind: INF, n: 8, strength: 100.0, id: "b-inf-2", name: "日军第21联队主力", at: (33, 20), zone: 0 },
            // 温州城防：不足千人
            Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-1", name: "暂33师第3团第1营", at: (71, 35), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-2", name: "暂33师第3团第1营（景山）", at: (68, 28), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-3", name: "永嘉警察大队", at: (70, 36), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: TRN, n: 2, strength: 100.0, id: "r-trn-1", name: "国军辎重", at: (72, 34), zone: 0 },
            // 瑞安、莘塍、塘下：可以边打边撤
            Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-4", name: "暂33师第3团第2营（瑞安）", at: (20, 30), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 1, strength: 100.0, id: "r-inf-5", name: "暂33师莘塍守备", at: (20, 40), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-6", name: "暂33师第2团（塘下）", at: (31, 44), zone: 0 },
            // 其余各营分守江岸海岸；隔着江的离不开防区，这一岸的能回援
            Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-07", name: "暂33师寺前街守备", at: (52, 74), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 1, strength: 100.0, id: "r-inf-08", name: "暂33师宁村守备", at: (51, 79), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 1, strength: 100.0, id: "r-inf-09", name: "暂33师梅头守备", at: (31, 61), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-10", name: "暂33师状元桥守备", at: (62, 59), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-11", name: "暂33师瞿溪守备", at: (65, 7), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 7, strength: 100.0, id: "r-inf-12", name: "暂33师沙园守备", at: (8, 32), zone: 4 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 4, strength: 100.0, id: "r-inf-13", name: "暂33师仙降守备", at: (21, 11), zone: 4 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 8, strength: 100.0, id: "r-inf-14", name: "暂33师飞云江南岸守备", at: (12, 20), zone: 4 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 7, strength: 100.0, id: "r-inf-15", name: "暂33师瓯江北岸守备", at: (78, 35), zone: 4 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 4, strength: 100.0, id: "r-inf-16", name: "暂33师第3团第3营（白门）", at: (48, 32), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: INF, n: 4, strength: 100.0, id: "r-inf-17", name: "永嘉自卫大队（白象）", at: (54, 42), zone: 0 },
            Group { tick: at(19, 3), faction: R, kind: ART, n: 1, strength: 100.0, id: "r-art-1", name: "海军炮台", at: (50, 78), zone: 1 },
        ],
        places: &[
        ("温州城", 71, 35), ("瑞安县城", 20, 30), ("东山村", 15, 33), ("莘塍", 20, 40), ("塘下", 31, 44), ("白象", 51, 41), ("白门", 48, 32),
        ("老竹", 50, 19), ("半浦", 33, 20), ("沙园城", 8, 32), ("瞿溪", 65, 7), ("状元桥", 62, 59), ("寺前街", 52, 74), ("宁村所城", 51, 79),
        ("梅头所城", 31, 61), ("海安所城", 30, 54), ("桐溪", 42, 10), ("仙降", 21, 11), ("景山（莲花心）", 68, 28),
    ],
    credit: CREDIT,
    roads: &[
        &[(19, 31), (17, 39), (18, 41), (23, 44), (26, 45), (32, 44), (37, 42), (43, 40), (49, 38), (51, 42), (55, 43), (58, 42), (62, 41), (67, 39), (70, 36)],
        &[(21, 30), (26, 31), (30, 35), (32, 35), (35, 30), (37, 30), (40, 31), (43, 31), (47, 32), (51, 35), (53, 34), (57, 35), (61, 35), (63, 33), (65, 33), (67, 35), (70, 36)],
    ],
    data: include_bytes!("campaigns/wenzhou.bin"),
},
    Campaign {
        goal: Goal::City,
    depots: &[],
        id: "wenzhou1942",
        title: "温州第二次沦陷 · 1942 年 7 月",
        desc: "浙赣会战末尾，日军小薗江旅团夜渡瓯江，从西面打温州，陆战队在寺前街登陆策应。7 月 11 日 22:30 之前攻占城区算日军胜，守过这个时刻算国军胜。",
        cols: 84,
        rows: 62,
        turned: false,
        start_tick: hm(2, 5),
        deadline: hm(2, 22) + 8,
        month: 7,
        day1: 10,
        hq: [(18, 2), (40, 32)],
        march: 8,
        attack: [1.8, 1.0],
        side_names: ["日军", "国军"],
        groups: &[
            Group { tick: hm(2, 5), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-01", name: "日军步兵第1大队", at: (18, 2), zone: 0 },
            Group { tick: hm(2, 7), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-02", name: "日军步兵第2大队", at: (20, 4), zone: 0 },
            Group { tick: hm(2, 8), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-03", name: "日军步兵第3大队", at: (20, 7), zone: 0 },
            Group { tick: hm(2, 9), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-07", name: "日军步兵第4大队", at: (20, 4), zone: 0 },
            Group { tick: hm(2, 8), faction: B, kind: ART, n: 4, strength: 100.0, id: "b-art-01", name: "日军山炮兵", at: (20, 5), zone: 0 },
            Group { tick: hm(2, 8), faction: B, kind: TRN, n: 4, strength: 100.0, id: "b-trn-01", name: "日军辎重", at: (18, 2), zone: 0 },
            Group { tick: hm(2, 5), faction: B, kind: INF, n: 1, strength: 100.0, id: "b-inf-04", name: "日军先头队", at: (10, 19), zone: 0 },
            Group { tick: hm(2, 8), faction: B, kind: INF, n: 1, strength: 100.0, id: "b-inf-05", name: "日军陆战队", at: (74, 54), zone: 0 },
            Group { tick: hm(2, 8), faction: B, kind: INF, n: 2, strength: 100.0, id: "b-inf-06", name: "日军工兵队", at: (20, 8), zone: 0 },
            // 城里只有第 1 团第 3 营，师部直属连在城南
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-01", name: "暂33师第1团第3营", at: (40, 32), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-02", name: "暂33师第1团第3营（莲花心）", at: (33, 36), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 3, strength: 100.0, id: "r-inf-03", name: "暂33师师部直属连", at: (45, 37), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: TRN, n: 2, strength: 100.0, id: "r-trn-01", name: "国军辎重", at: (41, 33), zone: 0 },
            // 城西：第 1 团第 2 营、第 2 团第 1 营，可以边打边撤
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 3, strength: 100.0, id: "r-inf-04", name: "暂33师第1团第2营", at: (21, 38), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 4, strength: 100.0, id: "r-inf-08", name: "暂33师第2团第1营", at: (24, 38), zone: 0 },
            // 其余沿江分散，一部分能机动回援（位置和人数是推测）
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 1, strength: 100.0, id: "r-inf-05", name: "暂33师第1团第2营（寺前街）", at: (72, 54), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 6, strength: 100.0, id: "r-inf-06", name: "暂33师第1团第1营", at: (46, 54), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 4, strength: 100.0, id: "r-inf-10", name: "暂33师第2团第2营（潘桥）", at: (24, 49), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 6, strength: 100.0, id: "r-inf-11", name: "暂33师第2团第3营（状元桥）", at: (60, 43), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 12, strength: 100.0, id: "r-inf-12", name: "暂33师第3团（瞿溪以西）", at: (8, 38), zone: 4 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 10, strength: 100.0, id: "r-inf-13", name: "暂33师第3团（泽雅方向）", at: (6, 46), zone: 4 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 3, strength: 100.0, id: "r-inf-14", name: "浙江保安团（沿江）", at: (26, 17), zone: 4 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 3, strength: 100.0, id: "r-inf-15", name: "浙江保安团（任桥）", at: (23, 43), zone: 0 },
            Group { tick: hm(2, 5), faction: R, kind: INF, n: 8, strength: 100.0, id: "r-inf-16", name: "浙江保安团（永强）", at: (72, 50), zone: 4 },
            Group { tick: hm(2, 5), faction: R, kind: ART, n: 1, strength: 100.0, id: "r-art-01", name: "海军瓯江炮台", at: (77, 56), zone: 1 },
        ],
        places: WEST_PLACES,
        credit: CREDIT,
        roads: WEST_ROADS,
        data: WEST,
    },
    Campaign {
        goal: Goal::City,
    depots: &[],
        id: "wenzhou1944",
        title: "温州第三次沦陷 · 1944 年 9 月",
        desc: "日军甲支队渡过瓯江，翻天长岭东进，国军守备部队在城西沿途堵截。9 月 9 日 08:00 之前攻占城区算日军胜，守过这个时刻算国军胜。",
        cols: 84,
        rows: 62,
        turned: false,
        start_tick: hm(1, 15),
        deadline: hm(2, 8),
        month: 9,
        day1: 8,
        hq: [(10, 15), (40, 32)],
        march: 8,
        attack: [1.6, 1.0],
        side_names: ["日军", "国军"],
        groups: &[
            Group { tick: hm(1, 15), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-01", name: "日军独立步兵第47大队", at: (10, 19), zone: 0 },
            Group { tick: hm(1, 15), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-02", name: "日军第61师团抽调大队", at: (10, 16), zone: 0 },
            Group { tick: hm(1, 15), faction: B, kind: INF, n: 2, strength: 100.0, id: "b-inf-05", name: "日军工兵队", at: (10, 13), zone: 0 },
            Group { tick: hm(1, 15), faction: B, kind: ART, n: 2, strength: 100.0, id: "b-art-01", name: "日军炮兵", at: (10, 15), zone: 0 },
            Group { tick: hm(1, 15), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-03", name: "日军独立步兵第50大队", at: (20, 7), zone: 0 },
            Group { tick: hm(1, 15), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-04", name: "日军甲支队另一大队", at: (20, 4), zone: 0 },
            Group { tick: hm(1, 17), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-07", name: "日军第70师团第1大队", at: (10, 16), zone: 0 },
            Group { tick: hm(1, 17), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-08", name: "日军第70师团第2大队", at: (20, 7), zone: 0 },
            Group { tick: hm(1, 19), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-09", name: "日军第70师团第3大队", at: (10, 16), zone: 0 },
            Group { tick: hm(1, 19), faction: B, kind: INF, n: 5, strength: 100.0, id: "b-inf-10", name: "日军第70师团第4大队", at: (20, 7), zone: 0 },
            Group { tick: hm(1, 17), faction: B, kind: INF, n: 4, strength: 100.0, id: "b-inf-11", name: "日军第70师团工兵、辎重兵", at: (10, 13), zone: 0 },
            Group { tick: hm(1, 17), faction: B, kind: ART, n: 4, strength: 100.0, id: "b-art-03", name: "日军第70师团炮兵", at: (10, 15), zone: 0 },
            Group { tick: hm(1, 15), faction: B, kind: ART, n: 2, strength: 100.0, id: "b-art-02", name: "日军炮兵（沿江）", at: (20, 5), zone: 0 },
            Group { tick: hm(1, 15), faction: B, kind: INF, n: 2, strength: 100.0, id: "b-inf-06", name: "日军陆战队", at: (20, 8), zone: 0 },
            Group { tick: hm(1, 15), faction: B, kind: TRN, n: 6, strength: 100.0, id: "b-trn-01", name: "日军辎重", at: (9, 11), zone: 0 },
            // 守备部队大多西调，城里空虚
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-01", name: "温州城防部队", at: (40, 32), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: TRN, n: 2, strength: 100.0, id: "r-trn-01", name: "国军辎重", at: (41, 33), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-02", name: "浙保四团（天长岭）", at: (16, 27), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 3, strength: 100.0, id: "r-inf-03", name: "浙保四团（瞿溪）", at: (14, 35), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-04", name: "浙保独立第8大队", at: (26, 17), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 1, strength: 100.0, id: "r-inf-05", name: "暂33师（渚浦岭）", at: (32, 36), zone: 0 },
            // 外围守备部队和地方团队：能机动回援（位置和人数是推测）
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 3, strength: 100.0, id: "r-inf-06", name: "暂33师桐岭守备", at: (24, 49), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 2, strength: 100.0, id: "r-inf-08", name: "浙保四团（郭溪）", at: (24, 40), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 5, strength: 100.0, id: "r-inf-09", name: "暂33师（白象）", at: (46, 54), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 3, strength: 100.0, id: "r-inf-11", name: "地方团队（状元桥）", at: (60, 43), zone: 0 },
            Group { tick: hm(1, 15), faction: R, kind: INF, n: 6, strength: 100.0, id: "r-inf-12", name: "地方团队（永强）", at: (72, 50), zone: 0 },
            // 从丽水追来的增援：夜里陆续到城西，没赶上堵住日军
            Group { tick: hm(1, 21), faction: R, kind: INF, n: 8, strength: 100.0, id: "r-inf-07", name: "突击总队第3突击队", at: (12, 22), zone: 4 },
            Group { tick: hm(1, 23), faction: R, kind: INF, n: 3, strength: 100.0, id: "r-inf-13", name: "第79师一部", at: (6, 46), zone: 4 },
            Group { tick: hm(2, 2), faction: R, kind: INF, n: 6, strength: 100.0, id: "r-inf-14", name: "新21师第61团", at: (8, 38), zone: 4 },
            Group { tick: hm(2, 4), faction: R, kind: INF, n: 7, strength: 100.0, id: "r-inf-15", name: "新21师第62团", at: (4, 26), zone: 4 },
            Group { tick: hm(2, 6), faction: R, kind: INF, n: 5, strength: 100.0, id: "r-inf-16", name: "新21师第63团", at: (4, 18), zone: 4 },
        ],
        places: WEST_PLACES,
        credit: CREDIT,
        roads: WEST_ROADS,
        data: WEST,
    },
];

/// 上千个连的大战役（`Goal::Encircle`），编制和规则见设计文档，不走温州那套测试。
pub static LARGE: &[Campaign] = &[Campaign {
    goal: Goal::Encircle { target: "b74-", left: 0.1, hold: 32 },
    depots: menglianggu::DEPOTS,
    id: "menglianggu",
    title: "孟良崮 · 1947 年 5 月",
    desc: "解放军围歼整编 74 师。5 月 16 日 16:30 之前吃掉它算解放军胜；74 师撑过这个时刻，或者援军打进来会师，算国军胜。",
    cols: 156,
    rows: 188,
    turned: false,
    start_tick: hm(1, 19),
    deadline: hm(4, 16) + 8,
    month: 5,
    day1: 13,
    hq: menglianggu::HQ,
    march: 0,
    attack: [1.5, 1.0],
    side_names: ["国军", "解放军"],
    groups: menglianggu::GROUPS,
    places: menglianggu::PLACES,
    credit: "海拔 AWS Terrain Tiles · 地名 © OpenStreetMap 贡献者 · 部队位置和部分人数为推测",
    roads: &[],
    data: menglianggu::DATA,
}];
