//! 大地图战争：每个县城开局有一个独立军阀。军阀有上级，顺着往上找到的首领代表一个势力；引擎里的 `Faction` 就是首领的编号。
//! 县归哪个势力、税交给哪个军阀是两回事。城镇出人力和工业，攒够了手动部署新部队；占城要插旗，插满几小时才易手。
//! 每个县有保安团守城；要把整片城区里的别家部队都清掉，才能插旗。
//! 引擎管走路、坐船和打仗；这里管城镇、部署和胜负，以及替营一级行军的参谋、会抢城的 AI。
use crate::brains::{self, Brain};
use crate::campaign::{OUTSIDE, WATER};
use crate::court::{Job, Joined, Offer, Reply, Task};
use crate::engine::*;
use crate::nation::{muster, Nation};
use crate::pact::{Bid, Pact};
use crate::revolt::LAW_STEP;
use crate::room::Cmd;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// 一天多少回合。
/// 开局是第几回合（早上 8 点）。
pub const START: i32 = 128;
pub const DAY: f64 = (86_400 / SECONDS_PER_TICK) as f64;
/// 开局时离上一个零点有多少回合。
pub const MIDNIGHT: i32 = BATTLE_START_HOUR * 3600 / SECONDS_PER_TICK;
/// 一个营：9 个步兵连 + 1 个炮兵连。
pub const BATTALION: usize = 10;
/// 一个连要多少 [人力, 工业]：步兵连 150 人，炮兵连 30 人但炮很贵。1 点人力就是 1 个兵。
pub fn cost(kind: UnitKind) -> [f64; 2] {
    if kind == UnitKind::Artillery { [30.0, 600.0] } else { [150.0, 150.0] }
}
/// 一个营合计。
pub const COST_MEN: f64 = 9.0 * 150.0 + 30.0;
pub const COST_IND: f64 = 9.0 * 150.0 + 600.0;
/// 工业点的总水平：每亿元 GDP 每天折这么多点。1.0 时钱多得花不完，减半后大约够养兵加偶尔造炮营。
pub const INDUSTRY: f64 = 0.5;
/// 炮营：也是 10 个连，其中 4 个炮兵连。省人力、费工业。
pub const BATTERY: usize = 4;
/// 一个营合计多少 [人力, 工业]，`guns` 是其中几个炮兵连。
pub fn price(guns: usize) -> [f64; 2] {
    let (g, i) = (cost(UnitKind::Artillery), cost(UnitKind::Infantry));
    [0, 1].map(|k| guns as f64 * g[k] + (BATTALION - guns) as f64 * i[k])
}
/// 补充老部队时，掉的人有一半是伤兵，能归队：人力只收这么多。武器要新造，工业照新编收。
pub const WOUNDED: f64 = 0.5;
/// 补给：消耗照引擎的规则（静止、行军、交战各不同），补 1 点花 1 点工业，出自军阀自己的金库。
/// 离自己这边的县城这么多格以内（100 格 = 50 公里）才送得到，每小时送一次。
pub const SUPPLY_RANGE: i32 = 100;
/// 嫡系营在后方，每隔这么多小时补满一个连的缺额，或者重建一个打光的连。
pub const REFILL_HOURS: i32 = 6;
/// 人力从部署点周围这么多格以内的本方县里抽（100 格 = 50 公里），近的先出。
pub const LEVY: i32 = 100;
/// 每个县的人力最多攒这么多天的产出（小县至少够部署一个营）；开局先有一半。
pub const CAP_DAYS: f64 = 20.0;
/// 敌军离部署点这么近就不能部署。
pub const DEPLOY_CLEAR: i32 = 8;
/// 离县城中心这么近算市中心：插旗要有人站在这里；这一圈也并进控制区。
pub const CENTER: i32 = 5;
/// 保安团：每县一个步兵团，没有炮；大县满编 3 个营 × 4 个连，小县人少，见 [`militia_size`]。
pub const MILITIA_SIZE: usize = 12;
/// 最少几个连；人口（万）不到 `SMALL_TOWN` 的县就这么多，到了 `BIG_TOWN` 满编，中间按直线算。
pub const MILITIA_LEAST: usize = 3;
pub const SMALL_TOWN: f64 = 6.0;
pub const BIG_TOWN: f64 = 100.0;
/// 人口 `men` 万的县，保安团满编几个连。
pub fn militia_size(men: f64) -> usize {
    let part = ((men - SMALL_TOWN) / (BIG_TOWN - SMALL_TOWN)).clamp(0.0, 1.0);
    MILITIA_LEAST + (part * (MILITIA_SIZE - MILITIA_LEAST) as f64).round() as usize
}
/// 每隔多少小时补一次：补满一个残连，或者新建一个连。人力从本县出，和征兵同价；本县人力攒过一半才动用，留一半给部署。
pub const MILITIA_HOURS: i32 = 6;
/// 保安团不满编时，先分走本县每天人力的这么多。
pub const GUARD_SHARE: f64 = 0.5;
/// 营号从这里起是保安团：9000 + 第几个县。
pub const MILITIA: u16 = 30000;
/// 占住市中心、兵力是残敌这么多倍时，残敌的位置藏不住。
pub const REVEAL: usize = 5;
/// 插旗要多少小时：控制区里只有自己的战斗部队，连续占住才易手。
pub const FLAG_HOURS: i32 = 6;
pub const FLAG_TICKS: i32 = FLAG_HOURS * 3600 / SECONDS_PER_TICK;
/// 一个军阀最多直接管几个交税的县、几个下属军阀；一个团最多几个营。
pub const MAX_SITES: usize = 4;
/// 每过这么多天，每人直接收税的县上限加 1。
pub const MORE_SITES: i32 = 60;
/// 第 `tick` 回合时，一个军阀最多直接收几个县的税。
pub fn most_sites(tick: i32) -> usize {
    MAX_SITES + (tick / (MORE_SITES * DAY as i32)).max(0) as usize
}
/// 直属下属：起步几个；自己这一支（连同手下）收税的县到了这些数，各多一个。
pub const MAX_SUBS: usize = 4;
pub const MORE_SUBS: [usize; 2] = [16, 32];
/// 别家总兵力的传说最多差几成，隔几天换一次说法。
pub const RUMOUR: f64 = 0.3;
pub const RUMOUR_DAYS: u64 = 10;
/// 改隶以后多少天内不能再调。
pub const SHIFT_DAYS: i32 = 10;

/// 一支管着 `clan` 个县，能带几个直属下属。
pub fn most_subs(clan: usize) -> usize {
    MAX_SUBS + MORE_SUBS.iter().filter(|&&n| clan >= n).count()
}
pub const CORPS_SIZE: usize = 4;
/// 一个军阀起码能有几个嫡系营；手下每有一个 100% 上缴的县多一个，最多几个。见 [`Grand::quota`]。
pub const BASE_BATS: usize = 16;
pub const MOST_BATS: usize = 128;
/// 全局最多多少个军阀（引擎的编号上限）。
pub const MAX_LORDS: usize = Faction::MOST;
/// 下属打下来的县，几天里归他自己处置。
pub const PRIZE_DAYS: i32 = 3;
/// 税率 1～100：收税的军阀把税的百分之几交给直属上级，上级再按同样的税率往上交。开局的税率。
pub const LAW: u8 = 30;
/// 收编来的军阀默认只象征性上缴。
pub const TOKEN: u8 = 1;
/// 全部上缴：下属没钱养兵，军权归了首领，这样的县才算直辖。
pub const FULL: u8 = 100;
/// 一个县的法律改过以后，多少天内不能再改。
pub const LAW_DAYS: i32 = 10;
/// 收不走的税最多存多少天的。
pub const HOLD_DAYS: f64 = 30.0;

/// 首领直辖的资源超过全图这么多就赢（人力、工业各算份额再平均）。只是名义上归顺的不算。
pub const WIN_DIRECT: f64 = 0.5;

/// 一座县城：人力、工业都出在这里。
#[derive(Clone, Serialize, Deserialize)]
pub struct Site {
    pub name: String,
    /// 城区中心，以及城区的全部格子。
    pub at: Axial,
    #[serde(skip)]
    pub cells: Vec<Axial>,
    /// 控制区：城区加上市中心一圈。里面只剩一家才能插旗。
    #[serde(skip)]
    pub zone: Vec<Axial>,
    /// 每天产出：人力（万人）、工业（亿元 × `INDUSTRY`）。
    pub men: f64,
    pub ind: f64,
    /// 归哪个势力（首领的编号）。
    pub owner: Faction,
    /// 税交给哪个军阀；易手时不变。他不在 `owner` 这边，税就存在县里。
    pub lord: u16,
    /// 税率（百分之几），哪一回合改的。
    pub law: u8,
    /// 派人时讲好的税率：不超过它，收税人没有怨言。
    pub deal: u8,
    pub law_at: Option<i32>,
    /// 还没收走的税（工业）：平时攒到零点结一次。
    pub tax: f64,
    /// 攒下的人力，到 `cap` 为止。
    pub pool: f64,
    /// 留给保安团的人力：不满编时，本县每天产出的 `GUARD_SHARE` 先进这里，征兵动不了。
    pub guard_pool: f64,
    /// 保安团不满编。
    pub short: bool,
    /// 谁在插旗、插了几回合。
    pub flag: Option<(Faction, i32)>,
    /// 控制区里有外来部队，而且不止一家在里面。
    pub contested: bool,
    /// 控制区里有外来部队（保安团不再补人）。
    pub invaded: bool,
    /// 哪一回合换的主人；0 = 开局到现在没换过。
    pub taken: i32,
    /// 是哪个下属打下来的；首领亲自打下的是 None。见 [`Grand::prize`]。
    pub won: Option<u16>,
}

pub fn is_militia(u: &Unit) -> bool {
    unit_battalion(&u.id) >= MILITIA
}

pub fn men_cap(men: f64) -> f64 {
    (men * CAP_DAYS).max(COST_MEN)
}

impl Site {
    /// 外人估计这里的保安团有几个连：没换过主人的是满编，换过的按人口推算补了多少。
    pub fn guess(&self, tick: i32) -> f64 {
        let all = self.militia() as f64;
        if self.taken == 0 { all } else { ((tick - self.taken) as f64 / DAY * self.men * GUARD_SHARE / cost(UnitKind::Infantry)[0]).min(all) }
    }

    /// 本县的保安团满编几个连。
    pub fn militia(&self) -> usize {
        militia_size(self.men)
    }

    pub fn cap(&self) -> f64 {
        men_cap(self.men)
    }
}

/// 一个军阀。开局的 80 个编号和起家的县一样。
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Lord {
    /// 显示的全名：地名 + 官职 + 姓名，见 `titles`。
    pub name: String,
    pub person: String,
    /// 在哪个县起家。
    pub home: usize,
    /// 这个位子第几次有人上任：变了，参谋就从头想，不接着办前任的事。
    pub term: u32,
    /// 官职第几级（`RANKS`）：照带过的最多的营算，只升不降，下野清零。
    pub rank: usize,
    /// 现在的全名是照什么起的（在不在野、官职、哪个县）：没变就不用重起。
    titled: Option<(bool, usize, usize)>,
    /// 直属上级；None = 自己就是首领。
    pub up: Option<u16>,
    /// 在野：没兵也没县。
    pub out: bool,
    /// 有玩家坐过这个位子：AI 不替他拿主意。
    pub human: bool,
    /// 最后一次丢县，是输给哪个首领。
    pub beaten: Option<u16>,
    /// 金库（工业）；上次结税收进多少、交给上级多少。
    pub industry: f64,
    pub got: f64,
    pub gave: f64,
    /// 哪一天换过现任收税人：首领一天只能换一个。
    acted: Option<i32>,
    /// 开战以来部署了多少个营、损失多少个嫡系连、补保安团用掉多少人力。
    pub raised: u32,
    pub lost: u32,
    pub guard_men: f64,
    /// 嫡系的开销 [人力, 工业]：征兵、补充；今天补充了多少；要不要自动补充。
    pub spent: [f64; 2],
    pub refilled: [f64; 2],
    /// 补给花掉的工业：开战以来、昨天、今天。
    pub fed: f64,
    pub fed_day: f64,
    fed_now: f64,
    refill_day: [f64; 2],
    pub no_refill: bool,
    /// 上级交代的差事；None = 自便。
    pub task: Option<Task>,
    /// 对直属上级的怨气（0～100），各种原因加起来各多少；今天已经被拨款消了多少。
    pub grudge: f64,
    #[serde(deserialize_with = "crate::save::worded")]
    pub why: BTreeMap<&'static str, f64>,
    pub(crate) eased: f64,
    /// 信用（0～100）：换一次旗扣 20，每天回 1。
    pub trust: f64,
    /// 哪一回合换的旗、请求减税、立誓要反。
    pub moved: Option<i32>,
    /// 哪一回合被首领改隶过。
    pub(crate) shifted: Option<i32>,
    pub plea: Option<i32>,
    /// 上次请求减税是哪一回合：隔 `LAW_DAYS` 天才能再求。
    pub(crate) pleaded: Option<i32>,
    pub oath: Option<i32>,
    /// 各团的名字。
    pub corps: Vec<String>,
}

/// 一个嫡系营：归哪个军阀、编在他的第几团、是他的第几营、上回合还剩几个连。
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Bat {
    pub lord: u16,
    pub corps: u16,
    pub nth: u16,
    /// 编制里有几个炮兵连（排在前面的几个连号）。
    pub guns: u8,
    left: u32,
}

pub struct Grand {
    /// 名册，见 `team`、`army`。
    roster: std::sync::Mutex<Arc<Army>>,
    pub(crate) stirred: u32,
    /// 每个县 `NIGH` 格以内还有哪些县（不含自己），从小到大。城不会动，开局算一次。
    pub(crate) nigh: std::sync::Arc<Vec<Vec<u16>>>,
    pub world: World,
    pub sites: Vec<Site>,
    pub lords: Vec<Lord>,
    /// 现有的嫡系营。营号全局不重复，换了主人也不变。
    pub bats: BTreeMap<u16, Bat>,
    next: u16,
    /// 顶替过几个在野的位子，给新人起名用。
    reborn: usize,
    /// 哪张图（`Nation::spec`），存进复盘用。
    pub(crate) map: String,
    seed: u64,
    /// 各县的简称，给新军阀起名用。
    homes: Vec<String>,
    /// 最近发生的占领、征兵、任免：回合、哪个军阀、说什么、在哪。
    pub news: Vec<(i32, u16, String, Axial)>,
    pub(crate) total: [f64; 2],
    /// 开局轮流分给各县的 AI 编号（`brains`）；空 = 全部都上。
    pub lineup: Vec<&'static str>,
    /// 各军阀用哪一派 AI，顺序同 `lords`；下属跟首领一样。
    pub ai: Vec<&'static str>,
    /// 哪一格在哪个县的控制区里。
    pub(crate) zones: HashMap<Axial, usize>,
    /// 藏不住的残敌：谁看得见、第几个单位。每回合重算。
    pub revealed: Vec<(Faction, usize)>,
    /// 还没答复的收编价码；谁回绝过谁、到哪一回合才能再谈；开战以来的归顺。
    pub offers: Vec<Offer>,
    pub(crate) snubs: HashMap<(u16, u16), i32>,
    pub joined: Vec<Joined>,
    /// 首领之间的停战、结盟，按编号排；还没答复的提议；（谁，被谁）回绝过，到哪一回合才能再谈。
    pub pacts: Vec<Pact>,
    pub bids: Vec<Bid>,
    pub(crate) colds: HashMap<(u16, u16), i32>,
    /// 最近 11 天零点各势力的家底：几个县、几个嫡系连、占全图几成资源。
    pub(crate) past: std::collections::VecDeque<Vec<(usize, usize, f64)>>,
}

/// 存档里的大局：会变的全在这，见 `save`。
#[derive(Serialize, Deserialize)]
pub struct GrandSave {
    world: WorldSave,
    stirred: u32,
    sites: Vec<Site>,
    lords: Vec<Lord>,
    bats: BTreeMap<u16, Bat>,
    next: u16,
    reborn: usize,
    news: Vec<(i32, u16, String, Axial)>,
    revealed: Vec<(Faction, usize)>,
    offers: Vec<Offer>,
    #[serde(with = "crate::save::pairs")]
    snubs: HashMap<(u16, u16), i32>,
    joined: Vec<Joined>,
    #[serde(default)]
    pacts: Vec<Pact>,
    #[serde(default)]
    bids: Vec<Bid>,
    #[serde(default, with = "crate::save::pairs")]
    colds: HashMap<(u16, u16), i32>,
    past: std::collections::VecDeque<Vec<(usize, usize, f64)>>,
    lineup: Vec<String>,
    ai: Vec<String>,
}

impl Grand {
    pub fn freeze(&self) -> GrandSave {
        // 一项项列出来：以后加了新的一项，这里不写就编译不过
        let Grand { world, stirred, sites, lords, bats, next, reborn, news, revealed, offers, snubs, joined, pacts, bids, colds, past, lineup, ai, roster: _, nigh: _, map: _, seed: _, homes: _, total: _, zones: _ } = self;
        let names = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        GrandSave { world: world.freeze(), stirred: *stirred, sites: sites.clone(), lords: lords.clone(), bats: bats.clone(), next: *next, reborn: *reborn, news: news.clone(), revealed: revealed.clone(), offers: offers.clone(), snubs: snubs.clone(), joined: joined.clone(), pacts: pacts.clone(), bids: bids.clone(), colds: colds.clone(), past: past.clone(), lineup: names(lineup), ai: names(ai) }
    }

    /// 照同一张图、同一个种子开一局，再把存档铺上去。
    pub fn thaw(map: &Nation, seed: u64, s: GrandSave) -> Result<Grand, String> {
        let mut g = Grand::new(map, seed);
        let GrandSave { world, stirred, mut sites, lords, bats, next, reborn, news, revealed, offers, snubs, joined, pacts, bids, colds, past, lineup, ai } = s;
        if sites.len() != g.sites.len() || sites.iter().zip(&g.sites).any(|(a, b)| a.name != b.name || a.at != b.at) {
            return Err("地图变过了，县对不上".into());
        }
        let n = lords.len();
        let who = |k: u16| (k as usize) < n;
        if n < sites.len() || n > MAX_LORDS || ai.len() > n || lords.iter().any(|l| l.home >= g.homes.len() || l.up.is_some_and(|u| !who(u))) || sites.iter().any(|s| !who(s.lord) || !who(s.owner.0)) || bats.values().any(|b| !who(b.lord)) {
            return Err("存档坏了：军阀对不上".into());
        }
        for (a, b) in sites.iter_mut().zip(&mut g.sites) {
            a.cells = std::mem::take(&mut b.cells);
            a.zone = std::mem::take(&mut b.zone);
        }
        let school = |x: String| brains::ids().into_iter().find(|i| *i == x).ok_or(format!("没有“{x}”这派 AI"));
        if pacts.iter().any(|p| !who(p.a) || !who(p.b)) || bids.iter().any(|b| !who(b.from) || !who(b.to)) {
            return Err("存档坏了：停战名单对不上".into());
        }
        g.world.thaw(world)?;
        g.world.occ.set_ties(pacts.iter().map(|p| (Faction(p.a), Faction(p.b), p.ally)));
        Ok(Grand { stirred, sites, lords, bats, next, reborn, news, revealed, offers, snubs, joined, pacts, bids, colds, past, lineup: lineup.into_iter().map(school).collect::<Result<_, _>>()?, ai: ai.into_iter().map(school).collect::<Result<_, _>>()?, roster: Default::default(), ..g })
    }
}

/// 从 `at` 一圈圈往外找第一个合适的格；附近实在没有就留在原地。
pub(crate) fn nearest_free(at: Axial, ok: impl Fn(Axial) -> bool) -> Axial {
    let (mut line, mut seen, mut n) = (vec![at], HashSet::from([at]), 0);
    while let Some(&p) = line.get(n).filter(|_| n < 4000) {
        if ok(p) {
            return p;
        }
        line.extend(p.neighbors().into_iter().filter(|q| seen.insert(*q)));
        n += 1;
    }
    at
}

/// 官职：本人加上手下各级军阀一共带到几个嫡系营，就是什么长。没带过兵的叫守备长。
pub const RANKS: [(usize, &str); 5] = [(0, "守备长"), (1, "团长"), (5, "旅长"), (9, "师长"), (17, "军长")];

/// 第 `k` 个军阀姓甚名谁。
fn lord_name(k: usize, seed: u64) -> String {
    const FAMILY: [&str; 41] = ["陈", "林", "周", "叶", "王", "徐", "潘", "黄", "吴", "郑", "金", "胡", "朱", "夏", "方", "沈", "杨", "章", "蔡", "俞", "钱", "许", "施", "杜", "卢", "曹", "孙", "邵", "倪", "余", "戴", "童", "姚", "洪", "董", "项", "谢", "傅", "范", "汪", "严"];
    const GIVEN: [&str; 37] = ["定邦", "鸿声", "伯年", "仲衡", "季良", "振武", "景明", "子安", "汉卿", "维城", "占魁", "国梁", "耀庭", "慕唐", "启元", "怀远", "敬之", "守成", "克俭", "承泽", "少川", "松年", "德润", "玉堂", "世昌", "云亭", "锡九", "绍文", "培基", "鼎臣", "翰章", "兆麟", "树人", "宗岳", "延龄", "秉钧", "履安"];
    let k = k as u64 + seed % 997;
    format!("{}{}", FAMILY[(k * 7 % 41) as usize], GIVEN[(k * 11 % 37) as usize])
}

/// 部队编号 `f012-0003-07` = 第 12 个军阀建的、全局第 3 营、第 8 连。
pub fn unit_battalion(id: &str) -> u16 {
    // 每回合要问几十万次，直接数字节
    let mut n = 0u32;
    let mut digits = 0;
    for c in id.bytes().skip_while(|&c| c != b'-').skip(1).take_while(|&c| c != b'-') {
        if !c.is_ascii_digit() || digits == 5 {
            return 0;
        }
        n = n * 10 + (c - b'0') as u32;
        digits += 1;
    }
    u16::try_from(n).unwrap_or(0)
}

/// 建这个营的军阀。
fn unit_founder(id: &str) -> u16 {
    id[1..].split('-').next().and_then(|x| x.parse().ok()).unwrap_or(0)
}

pub fn unit_company(id: &str) -> u8 {
    id.split('-').nth(2).and_then(|x| x.parse().ok()).unwrap_or(0)
}

fn company(f: Faction, name: &str, g: u16, nth: u16, k: usize, guns: usize, pos: Axial) -> Unit {
    let kind = if k < guns { UnitKind::Artillery } else { UnitKind::Infantry };
    let s = tpl(kind);
    Unit {
        id: format!("f{:03}-{g:04}-{k:02}", f.0),
        name: format!("{name}{nth}营{}连", k + 1),
        faction: f,
        kind,
        pos,
        strength: s.max_strength,
        morale: s.max_morale,
        supply: s.max_supply,
        path: Vec::new(),
        bombard_target: None,
        move_progress: 0,
        move_required: 0,
        attack_penalty: 1.0,
        entrench: 0,
        dug_ticks: 0,
        still: 0,
    }
}

impl Grand {
    /// 开局：每个县一个独立军阀，只有保安团。`map` 要用 `Nation::load_war` 读。
    /// 工业 = 所属地级市的 GDP 按人口分到各县。
    pub fn new(map: &Nation, seed: u64) -> Grand {
        let t = &map.terrain;
        let mut people: HashMap<&str, f64> = HashMap::new();
        for c in &map.extra.counties {
            *people.entry(&c.4).or_default() += c.3;
        }
        let gdp: HashMap<&str, f64> = map.extra.works.iter().map(|w| (w.0.as_str(), w.3)).collect();
        let sites: Vec<Site> = map
            .extra
            .counties
            .iter()
            .zip(&map.towns)
            .enumerate()
            .map(|(i, (c, cells))| Site {
                name: c.0.clone(),
                at: cells[0],
                cells: cells.clone(),
                zone: map.zone(i, CENTER),
                men: c.3,
                ind: INDUSTRY * gdp.get(c.4.as_str()).copied().unwrap_or(0.0) * c.3 / people[c.4.as_str()],
                owner: Faction(i as u16),
                lord: i as u16,
                law: LAW,
                deal: LAW,
                law_at: None,
                tax: 0.0,
                pool: men_cap(c.3) / 2.0,
                guard_pool: 0.0,
                short: false,
                flag: None,
                contested: false,
                invaded: false,
                taken: 0,
                won: None,
            })
            .collect();
        let nigh = sites.iter().map(|a| (0..sites.len()).filter(|&j| (1..=brains::NIGH).contains(&hex_distance(a.at, sites[j].at))).map(|j| j as u16).collect()).collect();
        let total = [sites.iter().map(|s| s.men).sum(), sites.iter().map(|s| s.ind).sum()];
        let homes: Vec<String> = (0..sites.len()).map(|i| map.power_name(i)).collect();
        let lords = (0..homes.len()).map(|i| Lord { person: lord_name(i, seed), home: i, corps: vec!["第1团".into()], trust: 100.0, ..Default::default() }).collect();
        let mut world = World::from_units(GameMode::Ext, t.cols, t.rows, START, 0, Vec::new(), seed, seed ^ 0x571);
        world.terrain = t.clone();
        world.ai_external = true;
        world.many = true;
        let zones = sites.iter().enumerate().flat_map(|(i, s)| s.zone.iter().map(move |&c| (c, i))).collect();
        let mut g = Grand { roster: Default::default(), stirred: 0, nigh: std::sync::Arc::new(nigh), world, sites, lords, bats: BTreeMap::new(), next: 1, reborn: 0, map: map.spec.clone(), seed, homes, news: Vec::new(), total, zones, revealed: Vec::new(), offers: Vec::new(), snubs: HashMap::new(), joined: Vec::new(), pacts: Vec::new(), bids: Vec::new(), colds: HashMap::new(), past: Default::default(), lineup: Vec::new(), ai: Vec::new() };
        g.titles();
        // 开局只有保安团；军阀的嫡系部队要自己攒人力、工业去造
        for i in 0..g.sites.len() {
            for k in 0..g.sites[i].militia() {
                let u = g.guard(i, k);
                g.world.units.push(u);
            }
        }
        g.world.rebuild_occupancy();
        g
    }

    /// 顺着上级找到的首领，也就是他在引擎里的势力。
    pub fn head(&self, k: u16) -> Faction {
        let mut k = k;
        // 不许成环；步数封顶只是保险
        for _ in 0..MAX_LORDS {
            match self.lords[k as usize].up {
                Some(u) => k = u,
                None => break,
            }
        }
        Faction(k)
    }

    /// 谁在收第 `i` 个县的税；None = 收税的军阀不在控制方这边，税存在县里。
    pub fn taxed(&self, i: usize) -> Option<u16> {
        let s = &self.sites[i];
        (!self.lords[s.lord as usize].out && self.head(s.lord) == s.owner).then_some(s.lord)
    }

    /// 第 `i` 个县是谁的战利品：下属打下来、还没人收税的，`PRIZE_DAYS` 天里由他自己处置。
    pub fn prize(&self, i: usize) -> Option<u16> {
        let s = &self.sites[i];
        let fresh = self.world.tick - s.taken < PRIZE_DAYS * DAY as i32;
        s.won.filter(|&w| fresh && !self.lords[w as usize].out && w != s.owner.0 && self.head(w) == s.owner && self.taxed(i).is_none())
    }

    /// `k` 是不是 `me` 手下的（隔几层都算，自己不算）。
    pub fn under(&self, k: u16, me: u16) -> bool {
        std::iter::successors(self.lords[k as usize].up, |&x| self.lords[x as usize].up).take(MAX_LORDS).any(|x| x == me)
    }

    /// 谁能在第 `i` 个县征兵：收税的军阀；没人收税就是首领。
    pub fn recruiter(&self, i: usize) -> u16 {
        self.taxed(i).unwrap_or(self.sites[i].owner.0)
    }

    /// 每个军阀的兵力：[直辖嫡系, 各级下属的嫡系, 保安团]，每项是（连数，人数）。
    /// 保安团算在本县征兵的军阀头上，再逐级算给他的上级；首领的就是全势力的。
    pub fn forces(&self) -> Vec<[(u32, f64); 3]> {
        let mut v = vec![[(0, 0.0); 3]; self.lords.len()];
        for u in self.world.units.iter().filter(|u| u.strength > 0.0) {
            let (b, men) = (unit_battalion(&u.id), u.strength / tpl(u.kind).max_strength * cost(u.kind)[0]);
            let guard = b >= MILITIA;
            let who = if guard { Some(self.recruiter((b - MILITIA) as usize)) } else { self.bats.get(&b).map(|x| x.lord) };
            let mut at = who.map(|k| (k, if guard { 2 } else { 0 }));
            while let Some((k, n)) = at {
                let x = &mut v[k as usize][n];
                (x.0, x.1) = (x.0 + 1, x.1 + men);
                at = self.lords[k as usize].up.map(|up| (up, n.max(1)));
            }
        }
        v
    }

    /// 直属几个县、几个下属军阀、几个嫡系营。
    pub fn holds(&self, k: u16) -> usize {
        (0..self.sites.len()).filter(|&i| self.taxed(i) == Some(k)).count()
    }

    pub fn subs(&self, k: u16) -> usize {
        self.lords.iter().filter(|l| l.up == Some(k)).count()
    }

    /// 名册：一回合记一次；中途征了兵、换了旗（`stir`）就重记。
    pub(crate) fn army(&self) -> Arc<Army> {
        let key = (self.world.tick, self.world.units.len(), self.stirred);
        let mut r = self.roster.lock().unwrap();
        if r.key != Some(key) {
            let n = self.lords.len();
            let mut a = Army { key: Some(key), teams: vec![Vec::new(); n], of: vec![Vec::new(); n], members: HashMap::new() };
            for (b, x) in &self.bats {
                a.of[x.lord as usize].push(*b);
            }
            for (i, u) in self.world.units.iter().enumerate() {
                a.teams[u.faction.0 as usize].push(i);
                if !is_militia(u) {
                    a.members.entry(unit_battalion(&u.id)).or_default().push(i);
                }
            }
            *r = Arc::new(a);
        }
        r.clone()
    }

    pub fn battalions(&self, k: u16) -> usize {
        self.army().of.get(k as usize).map_or(0, Vec::len)
    }

    /// 外界传说势力 `f` 一共有几个嫡系连：按昨夜零点的实数，误差 `RUMOUR` 以内，每 `RUMOUR_DAYS` 天换一次说法。
    /// 同一段时间里谁来打听都一样，打听多少次也不会更准。
    pub fn rumour(&self, f: u16) -> f64 {
        let n = self.past.back().and_then(|p| p.get(f as usize)).map_or(0, |x| x.1);
        let spell = self.world.tick as u64 / (RUMOUR_DAYS * DAY as u64);
        let mut h = self.seed ^ (f as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (spell + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 30)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        n as f64 * (1.0 + RUMOUR * ((h % 2001) as f64 / 1000.0 - 1.0))
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    fn today(&self) -> i32 {
        (self.world.tick + MIDNIGHT) / DAY as i32
    }

    /// 一笔税 `x` 由 `k` 收下，按 `rate` 逐级上缴。`put(谁, 留下多少, 交出多少)`。
    fn pass_up(&self, k: u16, x: f64, rate: f64, mut put: impl FnMut(u16, f64, f64)) {
        let (mut k, mut x) = (k, x);
        while let Some(u) = self.lords[k as usize].up {
            put(k, x * (1.0 - rate), x * rate);
            (k, x) = (u, x * rate);
        }
        put(k, x, 0.0);
    }

    /// 照现在的样子，各军阀每天留下多少税、交给上级多少。
    pub fn daily(&self) -> Vec<[f64; 2]> {
        let mut out = vec![[0.0; 2]; self.lords.len()];
        for (i, s) in self.sites.iter().enumerate() {
            if let Some(k) = self.taxed(i) {
                self.pass_up(k, s.ind, s.law as f64 / 100.0, |k, keep, give| {
                    out[k as usize][0] += keep;
                    out[k as usize][1] += give;
                });
            }
        }
        out
    }

    /// 零点结税：能收的连同存着的一次收走，逐级上缴；收不走的存在县里。
    fn settle(&mut self) {
        let mut first: HashMap<u16, Axial> = HashMap::new();
        for u in &self.world.units {
            first.entry(unit_battalion(&u.id)).or_insert(u.pos);
        }
        for k in 0..self.lords.len() {
            let l = &mut self.lords[k];
            (l.got, l.gave) = (0.0, 0.0);
            l.fed_day = std::mem::take(&mut l.fed_now);
            let [men, ind] = std::mem::take(&mut l.refill_day);
            if men > 0.0 {
                let at = self.bats.iter().find(|(_, b)| b.lord as usize == k).and_then(|(n, _)| first.get(n).copied()).unwrap_or(self.sites[0].at);
                self.told(k as u16, format!("昨天征兵补充老部队：用 {men:.0} 人力、{ind:.0} 工业"), at);
            }
        }
        for i in 0..self.sites.len() {
            let Some(k) = self.taxed(i) else {
                let s = &mut self.sites[i];
                s.tax = s.tax.min(s.ind * HOLD_DAYS);
                continue;
            };
            let (x, rate) = (std::mem::take(&mut self.sites[i].tax), self.sites[i].law as f64 / 100.0);
            let mut flow = Vec::new();
            self.pass_up(k, x, rate, |k, keep, give| flow.push((k, keep, give)));
            for (k, keep, give) in flow {
                let l = &mut self.lords[k as usize];
                l.industry += keep;
                l.got += keep;
                l.gave += give;
            }
        }
    }

    pub(crate) fn told(&mut self, k: u16, what: String, at: Axial) {
        self.news.push((self.world.tick, k, what, at));
    }

    /// 首领 `me` 今天还能不能换掉现任收税人：一天只能换一个。空着的县随时能派人，不算在内。
    pub fn can_reassign(&self, me: u16) -> bool {
        self.lords[me as usize].acted != Some(self.today())
    }

    /// 首领 `me` 把自己控制的第 `i` 个县改派给 `to` 收税，当场定下税率。
    /// 下属刚打下来的县，由他自己收、或者派给他自己的下属，税率不低于 `LAW`；首领抢先派给别人，他记仇。
    pub fn reassign(&mut self, me: u16, i: usize, to: u16, rate: u8) -> Result<(), String> {
        let s = self.sites.get(i).ok_or("没有这个地方")?;
        let l = self.lords.get(to as usize).ok_or("没有这个军阀")?;
        if !(1..=FULL).contains(&rate) {
            return Err("税率只能是 1%～100%".into());
        }
        let prize = self.prize(i);
        let mine = prize == Some(me);
        if s.owner != Faction(me) && !mine {
            return Err("只有控制这个县的首领能改派收税人".into());
        }
        if mine && to != me && !self.under(to, me) {
            return Err("打下来的县只能自己收，或者派给自己的下属".into());
        }
        if mine && rate < LAW {
            return Err(format!("税率不能低于 {LAW}%"));
        }
        if l.out || self.head(to) != s.owner {
            return Err(format!("{}不在你这边", l.name));
        }
        if self.taxed(i) == Some(to) {
            return Err(format!("本来就是{}收税", l.name));
        }
        let most = most_sites(self.world.tick);
        if self.holds(to) >= most {
            return Err(format!("{}已经直接管着 {most} 个县了", l.name));
        }
        // 换下现任的才算一次；空着没人收税的县随时能派
        let swap = !mine && self.taxed(i).is_some();
        if swap && !self.can_reassign(me) {
            return Err("今天已经换过一个县的收税人了，零点以后再来".into());
        }
        let (what, at) = (if to == me { format!("自己收{}的税", s.name) } else { format!("派{}收{}的税，上缴 {rate}%", l.name, s.name) }, s.at);
        if let Some(k) = self.taxed(i) {
            self.sour(k, 15.0, "收走县");
        } else if let Some(k) = prize.filter(|&k| k != me && k != to && !self.under(to, k)) {
            self.sour(k, 15.0, "战果被拿走");
        }
        self.sites[i].lord = to;
        self.terms(i, rate);
        if swap {
            self.lords[me as usize].acted = Some(self.today());
        }
        self.told(me, what, at);
        Ok(())
    }

    /// 派人时讲好的税率。
    fn terms(&mut self, i: usize, rate: u8) {
        let s = &mut self.sites[i];
        (s.law, s.deal, s.law_at) = (rate, rate, Some(self.world.tick));
    }

    /// 第 `i` 个县的法律还要几天才能改。
    pub fn law_wait(&self, i: usize) -> i32 {
        (self.sites[i].law_at.map_or(0, |t| LAW_DAYS * DAY as i32 - (self.world.tick - t)).max(0) as f64 / DAY).ceil() as i32
    }

    /// 改税率。只有收税军阀的直属上级能改。
    pub fn set_law(&mut self, me: u16, i: usize, law: u8) -> Result<(), String> {
        let s = self.sites.get(i).ok_or("没有这个地方")?;
        if !(1..=FULL).contains(&law) {
            return Err("税率只能是 1%～100%".into());
        }
        let Some(k) = self.taxed(i) else { return Err("收税的军阀不在你这边，先改派收税人".into()) };
        if self.lords[k as usize].up != Some(me) {
            return Err("只有收税军阀的直属上级能改".into());
        }
        if s.law == law {
            return Err("本来就是这个税率".into());
        }
        let wait = self.law_wait(i);
        if law > s.law && wait > 0 {
            return Err(format!("刚改过，还要等 {wait} 天才能加税"));
        }
        if law > s.law.saturating_add(LAW_STEP) {
            return Err(format!("税率每 {LAW_DAYS} 天最多加 {LAW_STEP} 个点"));
        }
        let points = law as f64 - s.law as f64;
        let (what, at) = (format!("把{}的税率从 {}% 改成 {law}%，由{}上缴", s.name, s.law, self.lords[k as usize].name), s.at);
        (self.sites[i].law, self.sites[i].law_at) = (law, Some(self.world.tick));
        self.taxed_more(k, points);
        self.told(me, what, at);
        Ok(())
    }

    /// 哪个在野的位子可以腾给新人。
    pub fn vacant(&self) -> Option<u16> {
        (self.sites.len() as u16..self.lords.len() as u16).find(|&k| self.lords[k as usize].out && !self.lords[k as usize].human && self.sites.iter().all(|s| s.lord != k && s.flag.is_none_or(|f| f.0.0 != k)))
    }

    /// 这张图上最多几个军阀：给开局的人留六成新位子（浙江 80 个县是 128），总数不超过 `MAX_LORDS`。
    pub fn most_lords(&self) -> usize {
        (self.sites.len() * 8 / 5).clamp(128, MAX_LORDS)
    }

    /// 还能不能提拔新人。
    pub fn can_promote(&self) -> bool {
        self.lords.len() < self.most_lords() || self.vacant().is_some()
    }

    /// `me` 拨出自己收税的第 `i` 个县和自己的第 `b` 营，新建一个直属军阀（`who` = None），或者起用一个在野的；当场定下税率。
    pub fn appoint(&mut self, me: u16, i: usize, b: u16, who: Option<u16>, rate: u8) -> Result<u16, String> {
        if !(1..=FULL).contains(&rate) {
            return Err("税率只能是 1%～100%".into());
        }
        if i >= self.sites.len() || self.taxed(i) != Some(me) {
            return Err("只能拨出自己收税的县".into());
        }
        if self.lords[me as usize].up.is_some() && rate < self.sites[i].law {
            return Err(format!("上级定的税率是 {}%，不能往下压", self.sites[i].law));
        }
        if self.bats.get(&b).is_none_or(|x| x.lord != me) {
            return Err("要拨给他一个自己的营".into());
        }
        if self.subs(me) >= self.sub_cap(me) {
            return Err(format!("直属的军阀已经有 {} 个了", self.subs(me)));
        }
        let f = self.head(me);
        let id = match who {
            // 位子满了：新人顶替一个早已下野、名下没有税籍的（只动后来提拔的，开局的人留着）
            None if self.lords.len() >= self.most_lords() => {
                let k = self.vacant().ok_or(format!("已经有 {} 个军阀了，只能起用在野的", self.most_lords()))?;
                self.reborn += 1;
                let person = lord_name(self.most_lords() + self.reborn, self.seed);
                self.lords[k as usize] = Lord { person, term: self.lords[k as usize].term, ..Default::default() };
                self.sites.iter_mut().filter(|s| s.won == Some(k)).for_each(|s| s.won = None);
                self.snubs.retain(|x, _| x.0 != k && x.1 != k);
                for l in self.lords.iter_mut().filter(|l| l.beaten == Some(k)) {
                    l.beaten = None;
                }
                k
            }
            None => {
                let person = lord_name(self.lords.len(), self.seed);
                self.lords.push(Lord { person, ..Default::default() });
                (self.lords.len() - 1) as u16
            }
            Some(k) => {
                let l = self.lords.get(k as usize).ok_or("没有这个军阀")?;
                if !l.out {
                    return Err(format!("{}没有在野", l.name));
                }
                if l.beaten.is_some_and(|x| self.head(x) == f) {
                    return Err(format!("{}是被你们打垮的，不肯来", l.name));
                }
                k
            }
        };
        let l = &mut self.lords[id as usize];
        (l.up, l.out, l.beaten, l.corps) = (Some(me), false, None, vec!["第1团".into()]);
        (l.home, l.rank, l.term, l.shifted) = (i, 0, l.term + 1, None);
        (l.grudge, l.trust, l.moved, l.plea, l.oath) = (0.0, 100.0, None, None, None);
        l.why.clear();
        let what = format!("{}{}，把{}和一个营交给他，上缴 {rate}%", if who.is_some() { "起用" } else { "提拔" }, l.person, self.sites[i].name);
        self.sites[i].lord = id;
        self.terms(i, rate);
        let nth = self.numbered(id);
        let x = self.bats.get_mut(&b).unwrap();
        (x.lord, x.corps, x.nth) = (id, 0, nth);
        self.stirred += 1;
        let at = self.sites[i].at;
        self.told(me, what, at);
        self.titles();
        Ok(id)
    }

    /// `k` 的下一个营是他的第几营：空着的最小号。
    pub(crate) fn numbered(&self, k: u16) -> u16 {
        (1..).find(|n| self.bats.values().all(|b| b.lord != k || b.nth != *n)).unwrap()
    }

    /// 点兵：营打光了就除名；没兵也没县的军阀变成在野，他的下属归他的上级，没有上级就各自独立。
    fn census(&mut self) {
        let mut left: BTreeMap<u16, (u16, u32)> = BTreeMap::new();
        let nos = spread_if(2000, &self.world.units, |u| Some(unit_battalion(&u.id)).filter(|&b| b < MILITIA && u.strength > 0.0));
        for (u, b) in self.world.units.iter().zip(nos) {
            if let Some(b) = b {
                left.entry(b).or_insert_with(|| (unit_founder(&u.id), 0)).1 += 1;
            }
        }
        for (&b, &(k, n)) in &left {
            self.bats.entry(b).or_insert(Bat { lord: k, corps: 0, nth: 1, guns: 1, left: n });
        }
        let mut hurt = Vec::new();
        for (b, x) in &mut self.bats {
            let n = left.get(b).map_or(0, |v| v.1);
            let down = x.left.saturating_sub(n);
            self.lords[x.lord as usize].lost += down;
            if down > 0 {
                hurt.push((x.lord, down));
            }
            x.left = n;
        }
        for (k, n) in hurt {
            if self.lords[k as usize].task.as_ref().is_some_and(|t| matches!(t.job, Job::Take(_)) && t.reply == Reply::Yes) {
                self.sour(k, 0.5 * n as f64, "奉命打仗损失");
            }
        }
        self.bats.retain(|_, x| x.left > 0);
        self.stirred += 1;
        let mut live = vec![false; self.lords.len()];
        for b in self.bats.values() {
            live[b.lord as usize] = true;
        }
        for i in 0..self.sites.len() {
            live[self.sites[i].owner.0 as usize] = true;
            live[self.recruiter(i) as usize] = true;
        }
        let gone: Vec<u16> = (0..self.lords.len() as u16).filter(|&k| !live[k as usize] && !self.lords[k as usize].out).collect();
        let mut split = false;
        for k in gone {
            let l = &mut self.lords[k as usize];
            (l.out, l.industry, l.got, l.gave) = (true, 0.0, 0.0, 0.0);
            l.task = None;
            let up = l.up.take();
            for x in self.lords.iter_mut().filter(|x| x.up == Some(k)) {
                x.up = up;
                split |= up.is_none();
            }
            let home = self.sites.get(k as usize).map_or(self.sites[0].at, |s| s.at);
            self.told(k, "没兵也没县，下野了".into(), home);
        }
        if split {
            self.regroup();
        }
        self.titles();
    }

    /// 照手下的营数定官职：瑞安市守备长许仲衡 → 瑞安团长许仲衡 → 瑞安旅长许仲衡……
    pub(crate) fn titles(&mut self) {
        let mut men = vec![0usize; self.lords.len()];
        for b in self.bats.values() {
            let mut k = Some(b.lord);
            while let Some(x) = k {
                men[x as usize] += 1;
                k = self.lords[x as usize].up;
            }
        }
        for (k, n) in men.into_iter().enumerate() {
            let l = &mut self.lords[k];
            let now = RANKS.iter().rposition(|r| n >= r.0).unwrap();
            l.rank = if l.out { 0 } else { l.rank.max(now) };
            let titled = Some((l.out, l.rank, l.home));
            if l.titled == titled {
                continue;
            }
            l.titled = titled;
            let (short, town) = (&self.homes[l.home], &self.sites[l.home].name);
            l.name = if l.out {
                format!("{short}{}", l.person)
            } else if l.rank == 0 {
                let town = if town.ends_with("自治县") { format!("{short}县") } else { town.replace("市区", "市") };
                format!("{town}{}{}", RANKS[0].1, l.person)
            } else {
                format!("{short}{}{}", RANKS[l.rank].1, l.person)
            };
        }
    }

    /// 测试用：手工改了县的归属以后，让保安团跟上。
    pub fn regroup_now(&mut self) {
        self.regroup();
    }

    /// 换了首领的部队改旗号；和别家挤在一格的，退到最近的空格。
    pub(crate) fn regroup(&mut self) {
        self.stirred += 1;
        self.world.occ.calm(false);
        let heads: Vec<Faction> = (0..self.lords.len() as u16).map(|k| self.head(k)).collect();
        let mut on: HashMap<Axial, Faction> = HashMap::new();
        let mut moved = Vec::new();
        for (x, u) in self.world.units.iter_mut().enumerate() {
            let f = if is_militia(u) { self.sites[(unit_battalion(&u.id) - MILITIA) as usize].owner } else { heads[self.bats[&unit_battalion(&u.id)].lord as usize] };
            if f != u.faction {
                (u.faction, u.bombard_target) = (f, None);
                u.path.clear();
                moved.push(x);
            } else {
                on.insert(u.pos, f);
            }
        }
        for x in moved {
            let (at, f) = (self.world.units[x].pos, self.world.units[x].faction);
            let wet = self.world.terrain.ground(at) == WATER;
            let t = &self.world.terrain;
            let ok = |p: Axial| t.cell(p).is_some() && t.ground(p) != OUTSIDE && (t.ground(p) == WATER) == wet;
            let spot = nearest_free(at, |p| ok(p) && on.get(&p).is_none_or(|&o| o == f));
            self.world.units[x].pos = spot;
            on.insert(spot, f);
        }
        self.world.rebuild_occupancy();
    }

    /// 各势力控制了全图多少资源（0～1）。
    pub fn shares(&self) -> Vec<f64> {
        let mut out = vec![0.0; self.lords.len()];
        for s in &self.sites {
            out[s.owner.0 as usize] += (s.men / self.total[0] + s.ind / self.total[1]) / 2.0;
        }
        out
    }

    /// 第 `i` 个县是不是首领直辖：他自己收税，或者下属全部上缴。没人收税的不算。
    pub fn is_direct(&self, i: usize) -> bool {
        self.taxed(i).is_some_and(|k| Faction(k) == self.sites[i].owner || self.sites[i].law == FULL)
    }

    /// 各势力的首领直辖全图多少资源（0～1）。
    pub fn direct(&self) -> Vec<f64> {
        let mut out = vec![0.0; self.lords.len()];
        for s in (0..self.sites.len()).filter(|&i| self.is_direct(i)).map(|i| &self.sites[i]) {
            out[s.owner.0 as usize] += (s.men / self.total[0] + s.ind / self.total[1]) / 2.0;
        }
        out
    }

    /// `f` 有没有没人收税、也不等下属处置的县。
    fn has_idle(&self, f: Faction) -> bool {
        (0..self.sites.len()).any(|i| self.sites[i].owner == f && self.taxed(i).is_none() && self.prize(i).is_none())
    }

    /// `k` 最多能有几个嫡系营：看他手下（隔几层都算，不算他自己收的）有几个 100% 上缴的县。
    /// 后来县丢了、减税了，多出来的营留着，只是不能再征。
    pub fn quota(&self, k: u16) -> usize {
        let paid = |i: &usize| self.sites[*i].law == FULL && self.taxed(*i).is_some_and(|x| self.under(x, k));
        (BASE_BATS + (0..self.sites.len()).filter(paid).count()).min(MOST_BATS)
    }

    /// `k` 的嫡系营满了没有。
    pub fn at_quota(&self, k: u16) -> bool {
        let n = self.battalions(k);
        n >= BASE_BATS && n >= self.quota(k)
    }

    /// `k` 新建一个团，返回编号。
    pub fn new_corps(&mut self, k: u16) -> Result<u16, String> {
        let n = self.lords[k as usize].corps.len();
        if n >= BASE_BATS / CORPS_SIZE && n >= self.quota(k).div_ceil(CORPS_SIZE) {
            return Err(format!("最多 {n} 个团"));
        }
        let v = &mut self.lords[k as usize].corps;
        v.push(format!("第{}团", v.len() + 1));
        Ok((v.len() - 1) as u16)
    }

    /// `k` 的第 `c` 团有几个营。
    pub fn corps_load(&self, k: u16, c: u16) -> usize {
        self.army().of[k as usize].iter().filter(|b| self.bats[b].corps == c).count()
    }

    /// 第 `i` 个县保安团的第 `k` 个连，站在市中心自己的岗位上。
    fn guard(&self, i: usize, k: usize) -> Unit {
        let s = &self.sites[i];
        let mut u = company(s.owner, "", 0, 0, k + 1, 1, self.post(i, k));
        u.id = format!("f{i:03}-{}-{k:02}", MILITIA as usize + i);
        u.name = format!("{}保安团{}连", s.name, k + 1);
        u
    }

    /// `p` 离第 `i` 个县城最近，就算在这个县里。
    fn inside(&self, i: usize, p: Axial) -> bool {
        self.zones.get(&p) == Some(&i) || {
            let d = hex_distance(p, self.sites[i].at);
            self.sites.iter().all(|s| hex_distance(p, s.at) >= d)
        }
    }

    /// 岗位：控制区里离市中心第 `k` 近的格。
    fn post(&self, i: usize, k: usize) -> Axial {
        let s = &self.sites[i];
        s.zone[k.min(s.zone.len() - 1)]
    }

    /// 保安团只守本县：被打散跑开的，收拢后回岗位；没有敌人时用本县人力慢慢补。
    fn drill(&mut self) {
        let tick = self.world.tick;
        let every = MILITIA_HOURS * 3600 / SECONDS_PER_TICK;
        let due: Vec<usize> = (0..self.sites.len()).filter(|&i| (tick + i as i32) % 16 == 0).collect();
        if due.is_empty() {
            return;
        }
        let mut team: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        // 只点这回合轮到的县
        let roll = spread_if(2000, &self.world.units, |u| {
            let i = unit_battalion(&u.id).checked_sub(MILITIA)? as usize;
            (u.strength > 0.0 && (tick + i as i32) % 16 == 0).then(|| (i, unit_company(&u.id) as usize))
        });
        for (x, r) in roll.into_iter().enumerate() {
            if let Some((i, k)) = r {
                team.entry(i).or_default().push((k, x));
            }
        }
        let full = tpl(UnitKind::Infantry).max_strength;
        let per = cost(UnitKind::Infantry)[0] / full;
        // 收拢只改路线，不挪人，占位表核对一次就够
        self.settle_down();
        for i in due {
            let mine = team.remove(&i).unwrap_or_default();
            let f = self.sites[i].owner;
            let (mut who, mut back) = (Vec::new(), Vec::new());
            for &(k, x) in &mine {
                let (u, post) = (&self.world.units[x], self.post(i, k));
                if u.pos != post && !self.world.is_routing(&u.id) && u.path.last() != Some(&post) {
                    who.push(x);
                    back.push(Order { unit: u.id.clone(), move_to: Some(post), ..Default::default() });
                }
            }
            if !back.is_empty() {
                self.world.apply_known(f, &who, &back, Vec::new());
            }
            // 满编了，留的人力用不着，还给征兵
            let most = self.sites[i].militia();
            let lack = most as f64 - mine.iter().map(|m| self.world.units[m.1].strength / full).sum::<f64>();
            // 残连补人有伤兵归队，从零重建的连没有
            let bill = (most.saturating_sub(mine.len()) as f64 + mine.iter().map(|m| 1.0 - self.world.units[m.1].strength / full).sum::<f64>() * WOUNDED) * full * per;
            let s = &mut self.sites[i];
            s.short = lack > 1e-6;
            let spare = (s.guard_pool - bill.max(0.0)).max(0.0);
            s.guard_pool -= spare;
            s.pool = (s.pool + spare).min(s.cap());
            if (tick + i as i32) % every != 0 || self.sites[i].invaded || self.sites[i].flag.is_some() {
                continue;
            }
            // 先补残连，再建新连
            let hurt = mine.iter().map(|m| m.1).filter(|&x| self.world.units[x].strength < full).min_by(|&a, &b| self.world.units[a].strength.total_cmp(&self.world.units[b].strength));
            let free = (0..most).find(|k| mine.iter().all(|m| m.0 != *k));
            let want = hurt.map_or(if free.is_some() { full } else { 0.0 }, |x| full - self.world.units[x].strength);
            let pay = want * per * if hurt.is_some() { WOUNDED } else { 1.0 };
            if want <= 0.0 || self.sites[i].guard_pool < pay {
                continue;
            }
            self.sites[i].guard_pool -= pay;
            let k = self.recruiter(i);
            self.lords[k as usize].guard_men += pay;
            match (hurt, free) {
                (Some(x), _) => self.world.units[x].strength = full,
                (None, Some(k)) => {
                    let u = self.guard(i, k);
                    self.world.units.push(u);
                }
                _ => {}
            }
        }
        self.world.occ.calm(false);
    }

    /// `k` 在第 `i` 个县放一个营，编进他的第 `c` 团。只管放人，不算账。
    fn raise(&mut self, k: u16, i: usize, c: u16, guns: usize, taken: &mut HashSet<Axial>) -> Option<u16> {
        let (at, f) = (self.sites[i].at, self.sites[i].owner);
        let (col, row) = axial_to_offset(at);
        let cells = muster(&self.world.terrain, (col as f64, row as f64), BATTALION, taken);
        if cells.len() < BATTALION || self.next >= MILITIA {
            return None;
        }
        let (g, nth) = (self.next, self.numbered(k));
        self.next += 1;
        taken.extend(cells.iter().copied());
        let l = &mut self.lords[k as usize];
        l.raised += 1;
        // 步兵先占靠近县城的格子，炮兵放最外面
        for (n, &pos) in cells.iter().rev().enumerate() {
            let mut u = company(Faction(k), &l.name, g, nth, n, guns, pos);
            u.faction = f;
            self.world.units.push(u);
        }
        self.stirred += 1;
        self.bats.insert(g, Bat { lord: k, corps: c, nth, guns: guns as u8, left: BATTALION as u32 });
        let [men, ind] = price(guns);
        let what = format!("在{}征兵：新建{nth}营 {BATTALION} 个连{}，用 {men:.0} 人力、{ind:.0} 工业（{}）", self.sites[i].name, if guns > 1 { format!("（炮营，{guns} 个炮兵连）") } else { String::new() }, l.corps.get(c as usize).map_or("", |s| s));
        self.told(k, what, at);
        Some(g)
    }

    /// 在第 `i` 个县部署能抽到的县：由近到远。
    fn levy(&self, i: usize) -> Vec<usize> {
        let (at, f) = (self.sites[i].at, self.sites[i].owner);
        let mut v: Vec<(i32, usize)> = self.sites.iter().enumerate().filter(|(_, s)| s.owner == f && s.pool > 0.0).map(|(k, s)| (hex_distance(s.at, at), k)).filter(|x| x.0 <= LEVY).collect();
        v.sort_unstable();
        v.into_iter().map(|x| x.1).collect()
    }

    /// 从这几个县由近到远抽 `men` 个人。
    fn draft(&mut self, from: &[usize], mut men: f64) {
        for &x in from {
            let take = self.sites[x].pool.min(men);
            self.sites[x].pool -= take;
            men -= take;
        }
    }

    /// 送补给：每小时一次，按缺多少付工业；金库不够就按比例少送。保安团在本县吃本县的，不花钱。
    fn feed(&mut self) {
        let hour = 3600 / SECONDS_PER_TICK;
        let tick = self.world.tick;
        let mut need: BTreeMap<u16, (f64, Vec<usize>)> = BTreeMap::new();
        let mut seats = vec![Vec::new(); self.lords.len()];
        self.sites.iter().for_each(|s| seats[s.owner.0 as usize].push(s.at));
        for (n, u) in self.world.units.iter_mut().enumerate().filter(|(_, u)| u.strength > 0.0) {
            let (b, max) = (unit_battalion(&u.id), tpl(u.kind).max_supply);
            if b >= MILITIA {
                u.supply = max;
                continue;
            }
            if (tick + b as i32) % hour != 0 || !seats[u.faction.0 as usize].iter().any(|&p| hex_distance(p, u.pos) <= SUPPLY_RANGE) {
                continue;
            }
            let Some(x) = self.bats.get(&b) else { continue };
            let e = need.entry(x.lord).or_default();
            e.0 += max - u.supply;
            e.1.push(n);
        }
        for (k, (want, units)) in need {
            let l = &mut self.lords[k as usize];
            let pay = want.min(l.industry);
            if pay <= 0.0 {
                continue;
            }
            l.industry -= pay;
            l.fed += pay;
            l.fed_now += pay;
            for n in units {
                let u = &mut self.world.units[n];
                u.supply += (tpl(u.kind).max_supply - u.supply) * pay / want;
            }
        }
    }

    /// 嫡系营补充：在自己这边的县里、附近没有敌军，就先补残连，再重建打光的连。价钱和新建一样，按缺多少算。
    fn refill(&mut self) {
        let (tick, every) = (self.world.tick, REFILL_HOURS * 3600 / SECONDS_PER_TICK);
        let due: Vec<(u16, Bat)> = self.bats.iter().filter(|(b, x)| (tick + **b as i32 * 7) % every == 0 && !self.lords[x.lord as usize].no_refill).map(|(&b, &x)| (b, x)).collect();
        if due.is_empty() {
            return;
        }
        // 各营有哪些连（补充只动自己营，新连都加在最后，不影响后面的营）
        let army = self.army();
        self.world.rebuild_occupancy();
        for (b, x) in due {
            let team: Vec<usize> = army.members.get(&b).into_iter().flatten().copied().filter(|&n| self.world.units[n].strength > 0.0).collect();
            let Some(&first) = team.first() else { continue };
            let (f, n) = (self.world.units[first].faction, team.len() as i32);
            let sum = team.iter().fold((0, 0), |a, &n| (a.0 + self.world.units[n].pos.q, a.1 + self.world.units[n].pos.r));
            let mid = Axial { q: sum.0 / n, r: sum.1 / n };
            let near = (0..self.sites.len()).min_by_key(|&i| (hex_distance(self.sites[i].at, mid), i)).unwrap();
            let ground = self.world.terrain.ground(mid);
            if self.sites[near].owner != f || ground == WATER || ground == OUTSIDE || team.iter().any(|&n| self.world.is_routing(&self.world.units[n].id)) {
                continue;
            }
            let (col, row) = axial_to_offset(mid);
            if self.world.occ.foe_near(col, row, f) && self.world.units.iter().any(|u| self.world.occ.hostile(f, u.faction) && is_combat(u.kind) && hex_distance(u.pos, mid) <= DEPLOY_CLEAR) {
                continue;
            }
            let part = |u: &Unit| u.strength / tpl(u.kind).max_strength;
            let hurt = team.iter().copied().filter(|&n| part(&self.world.units[n]) < 0.999).min_by(|&a, &b| part(&self.world.units[a]).total_cmp(&part(&self.world.units[b])));
            let free = (0..BATTALION as u8).find(|k| team.iter().all(|&n| unit_company(&self.world.units[n].id) != *k));
            let (kind, want) = match (hurt, free) {
                (Some(n), _) => (self.world.units[n].kind, 1.0 - part(&self.world.units[n])),
                (None, Some(k)) if k < x.guns => (UnitKind::Artillery, 1.0),
                (None, Some(_)) => (UnitKind::Infantry, 1.0),
                _ => continue,
            };
            let [men, ind] = cost(kind).map(|v| v * want);
            let men = men * WOUNDED;
            let from = self.levy(near);
            if self.lords[x.lord as usize].industry < ind || from.iter().map(|&i| self.sites[i].pool).sum::<f64>() < men {
                continue;
            }
            if let Some(n) = hurt {
                let u = &mut self.world.units[n];
                u.strength = tpl(kind).max_strength;
            } else {
                let on: HashSet<Axial> = self.world.units.iter().map(|u| u.pos).collect();
                let t = &self.world.terrain;
                let at = nearest_free(mid, |p| t.cell(p).is_some() && t.ground(p) != OUTSIDE && t.ground(p) != WATER && !on.contains(&p));
                let mut u = company(Faction(unit_founder(&self.world.units[first].id)), &self.lords[x.lord as usize].name, b, x.nth, free.unwrap() as usize, x.guns as usize, at);
                u.faction = f;
                self.world.units.push(u);
                self.world.rebuild_occupancy();
            }
            self.draft(&from, men);
            let l = &mut self.lords[x.lord as usize];
            l.industry -= ind;
            for v in [&mut l.spent, &mut l.refilled, &mut l.refill_day] {
                *v = [v[0] + men, v[1] + ind];
            }
        }
    }

    /// `k` 部署一个营到第 `i` 个县，编进第 `c` 团（None = 新建一个）：扣本势力附近各县的人力、他自己金库里的工业。
    pub fn deploy(&mut self, k: u16, i: usize, c: Option<u16>) -> Result<u16, String> {
        self.deploy_with(k, i, c, 1)
    }

    /// 同上，营里有 `guns` 个炮兵连。
    pub fn deploy_with(&mut self, k: u16, i: usize, c: Option<u16>, guns: usize) -> Result<u16, String> {
        let [men, ind] = price(guns);
        let s = self.sites.get(i).ok_or("没有这个地方")?;
        let f = self.head(k);
        if s.owner != f {
            return Err("只能部署到自己这边的县".into());
        }
        let r = self.recruiter(i);
        if r != k {
            return Err(format!("{}由{}征兵", s.name, self.lords[r as usize].name));
        }
        let l = &self.lords[k as usize];
        if c.is_some_and(|c| c as usize >= l.corps.len()) {
            return Err("没有这个团".into());
        }
        if self.at_quota(k) {
            return Err(format!("嫡系最多 {} 个营，想要更多兵，得靠下属，或者让更多下属的县 100% 上缴", self.quota(k)));
        }
        if c.is_some_and(|c| self.corps_load(k, c) >= CORPS_SIZE) {
            return Err(format!("这个团满了，一个团最多 {CORPS_SIZE} 个营"));
        }
        if l.industry < ind {
            return Err(format!("工业不够：{:.0} / {ind:.0}", l.industry));
        }
        let from = self.levy(i);
        let have: f64 = from.iter().map(|&k| self.sites[k].pool).sum();
        if have < men {
            return Err(format!("{}附近 {} 公里的人力不够：{have:.0} / {men:.0}", s.name, LEVY / 2));
        }
        if self.world.units.iter().any(|u| self.world.occ.hostile(f, u.faction) && is_combat(u.kind) && hex_distance(u.pos, s.at) <= DEPLOY_CLEAR) {
            return Err(format!("{}城外有敌军，不能部署", s.name));
        }
        let at = s.at;
        let mut taken: HashSet<Axial> = self.world.units.iter().map(|u| u.pos).filter(|&p| hex_distance(p, at) < 200).collect();
        let fresh = c.is_none();
        let c = match c {
            Some(c) => c,
            None => self.new_corps(k)?,
        };
        let Some(b) = self.raise(k, i, c, guns, &mut taken) else {
            if fresh {
                self.lords[k as usize].corps.pop();
            }
            return Err("附近没有空地".into());
        };
        self.draft(&from, men);
        let l = &mut self.lords[k as usize];
        l.industry -= ind;
        l.spent = [l.spent[0] + men, l.spent[1] + ind];
        self.world.rebuild_occupancy();
        Ok(b)
    }

    /// 推进一回合：打仗 → 插旗 → 点兵 → 产出、零点结税 → 判胜负。
    /// 轮到各家下令之前叫一次：从现在到 `advance`，部队只会因为征兵、换旗变，占位表不用反复核对。
    pub fn settle_down(&mut self) {
        self.world.rebuild_occupancy();
        self.world.occ.calm(true);
    }

    pub fn advance(&mut self) {
        self.world.occ.calm(false);
        if self.world.winner.is_some() {
            return;
        }
        self.drill();
        self.feed();
        self.refill();
        self.world.advance();
        // 保安团不离开本县：溃逃跑出县界的就散了
        let mut stay = spread_if(2000, &self.world.units, |u| !is_militia(u) || self.inside((unit_battalion(&u.id) - MILITIA) as usize, u.pos)).into_iter();
        if stay.as_slice().contains(&false) {
            self.world.units.retain(|_| stay.next().unwrap());
            self.world.rebuild_occupancy();
        }
        self.plant_flags();
        self.census();
        self.tidy();
        self.tidy_pacts();
        for s in &mut self.sites {
            let kept = if s.short { s.men / DAY * GUARD_SHARE } else { 0.0 };
            s.guard_pool += kept;
            s.pool = (s.pool + s.men / DAY - kept).min(s.cap());
            s.tax += s.ind / DAY;
        }
        if (self.world.tick + MIDNIGHT) % DAY as i32 == 0 {
            self.settle();
            self.mood();
        }
        if let Some((k, v)) = self.direct().into_iter().enumerate().find(|x| x.1 > WIN_DIRECT) {
            self.world.winner = Some(Faction(k as u16));
            self.world.win_reason = format!("{}直辖全图 {:.0}% 的资源，统一了军权，赢得战争！", self.lords[k].name, v * 100.0);
        }
        let old = self.news.len().saturating_sub(200);
        self.news.drain(..old);
    }

    /// 整片控制区里只剩一家外来的战斗部队，而且市中心有他的人：旗往上插，插满就易手。
    /// 主人（包括保安团）或者帮他守的还在、或者几家外来的都在、或者市中心没人：停住。外来的走光了：旗一点点落回去。溃退的不算。
    /// 和县主停战、结盟的不算外来的。
    fn plant_flags(&mut self) {
        // 每个县：各家几个连、谁在市中心、都是第几个单位
        #[derive(Clone, Default)]
        struct Here {
            count: Vec<(Faction, usize)>,
            center: Vec<Faction>,
            units: Vec<usize>,
            /// 各军阀的嫡系有多少兵力在里面。
            whose: Vec<(u16, f64)>,
        }
        /// 一个县里只有一两家，挨个找就行。
        fn tally<K: PartialEq, V: Default>(list: &mut Vec<(K, V)>, k: K) -> &mut V {
            let at = list.iter().position(|x| x.0 == k).unwrap_or_else(|| {
                list.push((k, V::default()));
                list.len() - 1
            });
            &mut list[at].1
        }
        let mut on = vec![Here::default(); self.sites.len()];
        let mut foreign = vec![false; self.sites.len()];
        // 每个连：(在哪个县, 是不是在市中心)
        let town = spread_if(2000, &self.world.units, |u| {
            if u.strength <= 0.0 || !is_combat(u.kind) {
                return None;
            }
            let i = *self.zones.get(&u.pos)?;
            (!self.world.is_routing(&u.id)).then(|| (i, hex_distance(u.pos, self.sites[i].at) <= CENTER))
        });
        for (u, t) in self.world.units.iter().zip(&town) {
            if let Some((i, _)) = t {
                foreign[*i] |= u.faction != self.sites[*i].owner;
            }
        }
        for ((x, u), t) in self.world.units.iter().enumerate().zip(town) {
            // 没有外人的县不用点人数
            let Some((i, center)) = t.filter(|t| foreign[t.0]) else { continue };
            let h = &mut on[i];
            *tally(&mut h.count, u.faction) += 1;
            if center {
                h.center.push(u.faction);
            }
            h.units.push(x);
            if let Some(k) = self.bats.get(&unit_battalion(&u.id)).map(|b| b.lord) {
                *tally(&mut h.whose, k) += u.strength;
            }
        }
        self.revealed.clear();
        let (mut fallen, mut settled) = (Vec::new(), Vec::new());
        for (i, s) in self.sites.iter_mut().enumerate() {
            let mut h = std::mem::take(&mut on[i]);
            h.count.sort_unstable_by_key(|x| x.0);
            let occ = &self.world.occ;
            let strangers: Vec<Faction> = h.count.iter().map(|x| x.0).filter(|&f| occ.hostile(s.owner, f)).collect();
            s.invaded = !strangers.is_empty();
            s.contested = s.invaded && h.count.iter().enumerate().any(|(n, a)| h.count[n + 1..].iter().any(|b| occ.hostile(a.0, b.0)));
            for &(f, n) in h.count.iter().filter(|x| h.center.contains(&x.0)) {
                let foes = || h.units.iter().filter(|&&x| occ.hostile(f, self.world.units[x].faction));
                if n >= REVEAL * foes().count() {
                    self.revealed.extend(foes().map(|&x| (f, x)));
                }
            }
            if strangers.is_empty() {
                s.flag = s.flag.map(|(f, n)| (f, n - 1)).filter(|x| x.1 > 0);
            } else if let Some(f) = s.flag.map(|x| x.0).into_iter().chain(strangers.iter().copied()).find(|f| !s.contested && strangers.contains(f) && h.center.contains(f)) {
                let n = s.flag.filter(|x| x.0 == f).map_or(0, |x| x.1) + 1;
                s.flag = Some((f, n));
                if n >= FLAG_TICKS {
                    let old = std::mem::replace(&mut s.owner, f);
                    self.lords[s.lord as usize].beaten = Some(f.0);
                    // 换了主人，攒下的人力就散了；税籍、法律、存着的税都不变
                    (s.flag, s.pool, s.taken) = (None, 0.0, self.world.tick);
                    // 出兵最多的算打下来的人
                    s.won = h.whose.iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))).map(|x| x.0).filter(|&k| k != f.0);
                    settled.push(i);
                    (s.guard_pool, s.short) = (0.0, true);
                    fallen.push(MILITIA + i as u16);
                    self.news.push((self.world.tick, f.0, format!("从{}手里占领{}", self.lords[old.0 as usize].name, s.name), s.at));
                }
            }
        }
        // 谁打下来归谁：还有空位就当场归他收税，满了等他派给自己的下属
        for i in settled {
            if let Some(w) = self.prize(i).filter(|&w| self.holds(w) < most_sites(self.world.tick)) {
                let _ = self.reassign(w, i, w, LAW);
            }
        }
        if !fallen.is_empty() {
            // 旧保安团里还在外面溃逃的，就地散掉；新主人从零重建
            self.world.units.retain(|u| !fallen.contains(&unit_battalion(&u.id)));
            self.world.rebuild_occupancy();
            self.revealed.clear();
        }
    }
}

// ------------------------------------------------------------ 参谋：把“这个营去哪”变成每个连的命令

/// 每个营隔多少回合重新下一次命令。
const THINK: i32 = 16;
/// 太平的军阀隔几小时想一次。
const CALM: i32 = 4;
/// 走不通的路，隔 6 小时再试。
const STUCK: i32 = 96;
/// 派出去打别人的营，要留几分之一机动（守城靠保安团）。
const RESERVE: usize = 4;
/// 攻城至少要有守军的几倍才去。
const ODDS: f64 = 1.2;
/// AI 手头至少留够每个营这么多工业当补给，再谈征兵（大约两天的量）。
const LARDER: f64 = 200.0;
/// 只剩这么几成兵力的营，先歇着补充，不去攻城。
const WORN: f64 = 0.6;
/// 行军时一次往前走多少格。
const STRIDE: usize = 20;
/// 比这远的目标分几站走（格）。
const FAR: i32 = 130;
/// 同势力别的军阀的县告急，这么近才去帮。
const HELP: i32 = 80;
/// 敌人这么近就打。
const CONTACT: i32 = 6;

#[derive(Serialize, Deserialize)]
struct Mission {
    goal: Axial,
    #[serde(with = "crate::save::trail")]
    route: Arc<Vec<Axial>>,
    /// 进过市中心了：接着分头清城。
    arrived: bool,
}

/// 一个军阀的参谋部，只动他自己的嫡系营。玩家只给营定目标；`auto` 打开时，闲着的营由 AI 派去抢点、守点。
#[derive(Serialize, Deserialize)]
pub struct Staff {
    pub me: u16,
    pub auto: bool,
    /// AI 自己决定在哪部署、派谁收税；玩家的参谋不会替玩家拿主意。
    pub deploys: bool,
    missions: BTreeMap<u16, Mission>,
    /// 玩家亲自下过令的营，AI 不碰。
    #[serde(serialize_with = "crate::save::sorted::serialize")]
    manual: HashSet<u16>,
    /// 正在给上级办差、或者被悄悄调回自己县的营。
    #[serde(serialize_with = "crate::save::sorted::serialize")]
    duty: HashSet<u16>,
    /// 走不通的路：哪个连、从哪到哪、哪一回合发现的。过 `STUCK` 回合再试。
    #[serde(default)]
    stuck: BTreeMap<String, (Axial, Axial, i32)>,
    /// 去帮盟友守城的营：哪个县、哪一回合去的。
    #[serde(default)]
    aid: BTreeMap<u16, (usize, i32)>,
    /// 从哪一回合开始收兵准备反；上次看时跟的是哪个首领。
    plot: Option<i32>,
    side: u16,
    /// 县到县的路线；空 = 走不通。
    #[serde(with = "crate::save::trail::roads")]
    roads: HashMap<(usize, usize), Arc<Vec<Axial>>>,
    /// 看着近、其实过不去的（隔着海或者断崖）。
    #[serde(serialize_with = "crate::save::sorted::serialize")]
    dead: HashSet<(usize, usize)>,
    /// 这一派 AI 的脑子和编号；None = 用内置的老参谋。
    #[serde(skip)]
    brain: Option<Box<dyn Brain>>,
    #[serde(skip)]
    school: &'static str,
    /// 我是第几任（`Lord::term`）。
    term: u32,
    refused: Vec<(Cmd, String)>,
    /// 别家的县里见过多少守军：（当时的县主，满员连数，哪一回合）。
    scouted: BTreeMap<usize, (Faction, f64, i32)>,
    /// 这一回合想好、还没下的命令。
    ready: Vec<Cmd>,
    /// AI 下过的命令（回合、命令、没办成的原因），复盘用；谁取走谁清空。
    pub log: Vec<(i32, Cmd, Option<String>)>,
}

/// 各家参谋走一回合。同一回合要想的 AI 看的是同一个局面，谁也不占先。
pub fn turn(staff: &mut [Staff], g: &mut Grand) {
    use rayon::prelude::*;
    g.settle_down();
    // 打下过县的才可能有战利品要处置
    let won: HashSet<u16> = g.sites.iter().filter_map(|s| s.won).collect();
    // 有人改动了局面，共用的那份就重抄
    let mut common = None;
    staff.iter_mut().for_each(|s| s.greet(g, &won, &mut common));
    g.settle_down();
    let seen = &*g;
    let common = brains::Common::of(seen);
    staff.par_iter_mut().for_each(|s| s.ponder(seen, &common));
    // 下令只改自己各连的路线，不碍着别家挑目标、找路：攒到有人要改动大局，再一起算、按次序下
    let mut from = 0;
    for i in 0..staff.len() {
        if staff[i].stirs(g) {
            march_all(&mut staff[from..i], g);
            staff[i].manage(g);
            from = i;
        }
    }
    march_all(&mut staff[from..], g);
}

/// 一个军阀这回合要下的赶路、接敌的命令，和已经找好的路。
struct Marching {
    f: Faction,
    who: Vec<usize>,
    orders: Vec<Order>,
    ways: Vec<Option<Vec<Axial>>>,
}

fn march_all(staff: &mut [Staff], g: &mut Grand) {
    use rayon::prelude::*;
    if staff.is_empty() {
        return;
    }
    g.world.rebuild_occupancy();
    let (seen, army) = (&*g, g.army());
    let all: Vec<Option<Marching>> = staff.par_iter_mut().map(|s| s.plan(seen, &army)).collect();
    for m in all.into_iter().flatten() {
        g.world.apply_known(m.f, &m.who, &m.orders, m.ways);
    }
}

/// 名册：各势力有哪些部队、各军阀有哪些营、各营有哪些连。都从小到大。
#[derive(Default)]
pub(crate) struct Army {
    key: Option<(i32, usize, u32)>,
    pub(crate) teams: Vec<Vec<usize>>,
    pub(crate) of: Vec<Vec<u16>>,
    members: HashMap<u16, Vec<usize>>,
}

#[derive(Default, Clone)]
struct Group {
    members: Vec<usize>,
    q: i64,
    r: i64,
    org: f64,
    /// 加起来还有几个满员的连。
    men: f64,
    /// 各连补给比例之和。
    food: f64,
    routing: usize,
}

impl Group {
    fn mid(&self) -> Axial {
        let n = self.members.len().max(1) as i64;
        Axial { q: (self.q / n) as i32, r: (self.r / n) as i32 }
    }
}

/// 按 16 格一块分好的敌军位置，找附近的敌人不用查全场。
struct Foes(HashMap<(i32, i32), Vec<Axial>>);

impl Foes {
    fn new(at: impl Iterator<Item = Axial>) -> Foes {
        let mut m: HashMap<(i32, i32), Vec<Axial>> = HashMap::new();
        for p in at {
            m.entry((p.q >> 4, p.r >> 4)).or_default().push(p);
        }
        Foes(m)
    }

    fn within(&self, at: Axial, d: i32) -> impl Iterator<Item = Axial> + '_ {
        let k = (d >> 4) + 1;
        let (a, b) = (at.q >> 4, at.r >> 4);
        (a - k..=a + k).flat_map(move |x| (b - k..=b + k).map(move |y| (x, y))).filter_map(|c| self.0.get(&c)).flatten().copied().filter(move |&p| hex_distance(p, at) <= d)
    }
}

/// 见过的守军过多久就不作数：十天里慢慢淡掉。
const RECALL: f64 = 10.0;

fn faded(men: f64, ticks: i32) -> f64 {
    men * (1.0 - ticks as f64 / DAY / RECALL).max(0.0)
}

/// 记下在第 `i` 个县看见 `men` 个连的守军；没有记得的多就不改。
fn recall(seen: &mut BTreeMap<usize, (Faction, f64, i32)>, i: usize, owner: Faction, men: f64, tick: i32) {
    let e = seen.entry(i).or_insert((owner, 0.0, tick));
    if e.0 != owner || men >= faded(e.1, tick - e.2) {
        *e = (owner, men, tick);
    }
}

impl Staff {
    pub fn new(me: u16, auto: bool) -> Staff {
        Staff { me, auto, deploys: auto, missions: BTreeMap::new(), manual: HashSet::new(), duty: HashSet::new(), aid: BTreeMap::new(), stuck: BTreeMap::new(), plot: None, side: me, roads: HashMap::new(), dead: HashSet::new(), brain: None, school: brains::OLD, term: 0, refused: Vec::new(), scouted: BTreeMap::new(), ready: Vec::new(), log: Vec::new() }
    }

    /// 这一派 AI 脑子里记着的事，存档用。
    pub(crate) fn mind(&self) -> Option<serde_json::Value> {
        self.brain.as_ref().map(|b| b.save())
    }

    /// 读档：按 `school` 造一个脑子，把存下的记忆装回去。
    pub(crate) fn recall_mind(&mut self, school: &'static str, mind: Option<serde_json::Value>) -> Result<(), String> {
        self.school = school;
        self.brain = brains::school(school).map(|s| (s.make)());
        match (&mut self.brain, mind) {
            (Some(b), Some(m)) => b.load(m).map_err(|e| e.to_string()),
            (None, None) => Ok(()),
            _ => Err("AI 对不上".into()),
        }
    }

    /// 玩家命令：这些营去 `goal`。返回有几个营走得到。
    pub fn send(&mut self, g: &mut Grand, battalions: &[u16], goal: Axial) -> usize {
        let (groups, f) = (self.groups(g), g.head(self.me));
        let mut ok = 0;
        for &b in battalions {
            let Some(at) = groups.get(&b).map(Group::mid) else { continue };
            let start = groups[&b].members.iter().map(|&i| g.world.units[i].pos).min_by_key(|&p| (hex_distance(p, at), p.q, p.r)).unwrap();
            let route = g.world.find_route(start, f, goal);
            if !route.is_empty() {
                self.missions.insert(b, Mission { goal, route: Arc::new(route), arrived: false });
                self.manual.insert(b);
                ok += 1;
            }
        }
        ok
    }

    /// 目标是停战方的县城：进不去，不用白跑。
    fn truce_at(&self, g: &Grand, goal: Axial) -> Result<(), String> {
        if g.pacts.is_empty() {
            return Ok(());
        }
        match g.sites.iter().find(|s| s.at == goal && g.world.occ.tie(g.head(self.me), s.owner) == Some(false)) {
            Some(s) => Err(format!("和{}停战了，不能去{}", g.lords[s.owner.0 as usize].name, s.name)),
            None => Ok(()),
        }
    }

    /// 玩家命令：停下固守。
    pub fn halt(&mut self, g: &mut Grand, battalions: &[u16]) {
        let mut out = Vec::new();
        for u in &g.world.units {
            if battalions.contains(&unit_battalion(&u.id)) {
                out.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
            }
        }
        for b in battalions {
            self.missions.remove(b);
            self.manual.insert(*b);
        }
        g.world.apply_orders(g.head(self.me), &out);
    }

    /// 交回参谋自动指挥。
    pub fn release(&mut self, battalions: &[u16]) {
        for b in battalions {
            self.manual.remove(b);
        }
    }

    pub fn goal_of(&self, b: u16) -> Option<Axial> {
        self.missions.get(&b).map(|m| m.goal)
    }

    fn groups(&self, g: &Grand) -> BTreeMap<u16, Group> {
        let (w, f) = (&g.world, g.head(self.me));
        let mut out: BTreeMap<u16, Group> = BTreeMap::new();
        let army = g.army();
        for (b, i) in army.of[self.me as usize].iter().filter_map(|b| Some((*b, army.members.get(b)?))).flat_map(|(b, v)| v.iter().map(move |&i| (b, i))) {
            let u = &w.units[i];
            if u.strength <= 0.0 || u.faction != f {
                continue;
            }
            let g = out.entry(b).or_default();
            g.members.push(i);
            g.q += u.pos.q as i64;
            g.r += u.pos.r as i64;
            g.org += u.morale / tpl(u.kind).max_morale;
            g.food += u.supply / tpl(u.kind).max_supply;
            g.men += u.strength / tpl(u.kind).max_strength;
            g.routing += w.is_routing(&u.id) as usize;
        }
        out
    }

    /// 每回合调用一次：派目标、赶路、接敌。只用本方看得见的敌军；各城归谁、谁在插旗是公开的。
    /// 只有一家时用；好几家一起用 `turn`。
    pub fn command(&mut self, g: &mut Grand) {
        turn(std::slice::from_mut(self), g);
    }

    /// 第一步，按次序来：人情往来、给新兵安排炮。
    fn greet(&mut self, g: &mut Grand, won: &HashSet<u16>, common: &mut Option<brains::Common>) {
        if !self.deploys || g.lords[self.me as usize].out {
            return;
        }
        self.court(g, won, common);
        if (g.world.tick + self.me as i32 * 3) % THINK == 0 && self.arm(g) {
            *common = None;
        }
    }

    /// 第二步，各家同时来：看一眼局势，想好命令先记着。只看不改，所以和用几个核、谁先谁后都无关。
    fn ponder(&mut self, g: &Grand, c: &brains::Common) {
        if !self.deploys || g.lords[self.me as usize].out || (g.world.tick + self.me as i32 * 5) % brains::EVERY != 0 {
            return;
        }
        if self.brain.is_none() {
            return;
        }
        // 太平的时候隔几小时才想一次，各家错开
        let hour = (g.world.tick + self.me as i32 * 5) / brains::EVERY;
        if hour % CALM != 0 && self.at_peace(g, c) {
            return;
        }
        let Some(brain) = &mut self.brain else { return };
        let goals: HashMap<u16, Axial> = self.missions.iter().map(|(&b, m)| (b, m.goal)).collect();
        let refused = std::mem::take(&mut self.refused);
        let mut v = brains::look(g, c, self.me, &goals, &self.duty, &refused, &self.dead);
        // 见过的守军记着：人家缩回城里、天黑看不见了，也不当它没有
        for &(i, all, _) in &v.garrisons {
            recall(&mut self.scouted, i, g.sites[i].owner, all, v.tick);
        }
        let now: HashMap<usize, f64> = v.garrisons.iter().map(|x| (x.0, x.2)).collect();
        for (&i, &(f, men, at)) in &self.scouted {
            if g.sites[i].owner == f {
                let t = &mut v.towns[i];
                // 看得见的嫡系各派自己会加，这里只补看不见的
                t.guard = t.guard.max(faded(men, v.tick - at) - now.get(&i).copied().unwrap_or(0.0));
            }
        }
        // 外面的兵会赶回来救：照传说的总兵力估，看得见的不重复算
        for i in 0..v.towns.len() {
            if v.towns[i].owner != v.head {
                let x = c.relief[i] - now.get(&i).copied().unwrap_or(0.0);
                v.towns[i].guard += x.max(0.0);
            }
        }
        self.ready = brain.think(&v);
        v.forward(&mut self.ready);
    }

    /// 眼下没仗打：没有营在去打别人的路上，自己的营和收税的县附近没有敌人，也没人来插旗。
    fn at_peace(&self, g: &Grand, c: &brains::Common) -> bool {
        let f = g.head(self.me);
        let quiet = |i: usize| {
            let (s, (col, row)) = (&g.sites[i], axial_to_offset(g.sites[i].at));
            s.owner == f && !s.contested && s.flag.is_none() && !g.world.occ.foe_near(col, row, f)
        };
        c.held_by(self.me).all(quiet)
            && self.missions.values().all(|m| g.sites.iter().position(|s| s.at == m.goal).is_some_and(quiet))
    }

    /// 这回合会不会改动大局（征兵、调县……）；只派营赶路的不算。
    fn stirs(&self, g: &Grand) -> bool {
        if g.lords[self.me as usize].out {
            return false;
        }
        self.ready.iter().any(|c| !matches!(c, Cmd::Send(..)))
            || self.deploys && self.brain.is_none() && (g.world.tick + self.me as i32) % THINK == 0 && (self.can_build(g) || g.has_idle(g.head(self.me)))
    }

    /// 第三步里改动大局的部分，只能按次序来。
    fn manage(&mut self, g: &mut Grand) {
        let cmds = std::mem::take(&mut self.ready);
        self.carry_out(g, cmds);
        if self.deploys && self.brain.is_none() && (g.world.tick + self.me as i32) % THINK == 0 {
            self.govern(g);
            self.build(g);
        }
    }

    /// 第三步的其余部分：挑目标、赶路、接敌。只看局面，写好命令、找好路，由 [`turn`] 按次序下。
    fn plan(&mut self, g: &Grand, army: &Army) -> Option<Marching> {
        let cmds = std::mem::take(&mut self.ready);
        if g.lords[self.me as usize].out {
            return None;
        }
        // 一个营都没有的最多，不用往下算
        if cmds.is_empty() && army.of[self.me as usize].is_empty() {
            self.missions.clear();
            self.manual.clear();
            return None;
        }
        let groups = self.groups(g);
        let mut budget = 4;
        for c in cmds.into_iter().take(64) {
            let Cmd::Send(b, x, y) = &c else { unreachable!("别的命令在 manage 里办") };
            let r = self.dispatch_known(g, &groups, b, *x, *y, &mut budget);
            self.note(g.world.tick, c, r);
        }
        self.stand_down(g);
        let (tick, f) = (g.world.tick, g.head(self.me));
        // 各军阀、各营错开想，免得都挤在同一回合
        let shift = self.me as i32 * 7 + tick;
        let due = |b: u16| (b as i32 * 5 + shift) % THINK == 0;
        self.missions.retain(|b, _| groups.contains_key(b));
        self.manual.retain(|b| groups.contains_key(b));
        if !groups.keys().any(|&b| due(b)) {
            return None;
        }
        let mut seen = g.world.foes_in_sight(f);
        seen.extend(g.revealed.iter().filter(|x| x.0 == f).map(|x| x.1));
        let seen: Vec<Axial> = seen.into_iter().map(|i| g.world.units[i].pos).collect();
        let foes = Foes::new(seen.into_iter());
        let due: Vec<u16> = groups.keys().copied().filter(|&b| due(b)).collect();
        if self.auto && !(self.deploys && self.brain.is_some()) {
            self.assign(g, &groups, &due, &foes);
        }
        let mut out = Vec::new();
        for b in due {
            let grp = &groups[&b];
            let Some(m) = self.missions.get_mut(&b) else { continue };
            m.arrived |= hex_distance(grp.mid(), m.goal) <= CENTER;
            // 到了市中心，城里还不干净：分头去清
            let city = g.sites.iter().find(|s| m.arrived && s.at == m.goal && s.contested);
            match city {
                Some(s) => self.sweep(&g.world, b, grp, s, &foes, &mut out),
                None => self.march(&g.world, b, grp, &foes, &mut out),
            }
        }
        let (who, orders): (Vec<usize>, Vec<Order>) = out.into_iter().unzip();
        let ways = g.world.scout(&who, &orders);
        self.stuck.retain(|_, x| tick - x.2 < STUCK);
        for ((&i, o), way) in who.iter().zip(&orders).zip(&ways) {
            if let (Some(to), Some(true)) = (o.move_to, way.as_ref().map(|w| w.is_empty())) {
                self.stuck.insert(o.unit.clone(), (g.world.units[i].pos, to, tick));
            }
        }
        Some(Marching { f, who, orders, ways })
    }

    /// 人情往来（各派共用）：答复劝说、劝人归顺、给下属派差事、办上级的差事。一小时看一次，平时没事就不看。
    fn court(&mut self, g: &mut Grand, won: &HashSet<u16>, common: &mut Option<brains::Common>) {
        let (me, slot) = (self.me, g.world.tick + self.me as i32 * 5);
        if slot % brains::EVERY != 0 {
            return;
        }
        let side = g.head(me).0;
        if std::mem::replace(&mut self.side, side) != side {
            // 换了首领，原来的打算都作废
            self.missions.clear();
            self.duty.clear();
            self.plot = None;
        }
        let (head, job) = (g.lords[me as usize].up.is_none(), g.lords[me as usize].task.as_ref().map(|t| t.job));
        let woo = slot % DAY as i32 == 0;
        let boss = slot % (DAY as i32 / 4) == 0 && g.subs(me) > 0;
        // 有怨气的下属四小时盘算一次
        let brew = !head && slot % (DAY as i32 / 6) == 0 && (self.plot.is_some() || g.lords[me as usize].grudge >= 40.0);
        self.recall_aid(g);
        let sos = head && slot % (DAY as i32 / 6) == 0 && g.allies(me) > 0;
        self.duty.retain(|b| (job.is_some() || self.plot.is_some() || self.aid.contains_key(b)) && g.bats.get(b).is_some_and(|x| x.lord == me));
        if !woo && !boss && !brew && !sos && job.is_none() && !g.offers.iter().any(|o| o.to == me) && !g.bids.iter().any(|b| b.to == me) && !(won.contains(&me) && (0..g.sites.len()).any(|i| g.prize(i) == Some(me))) {
            return;
        }
        let goals: HashMap<u16, Axial> = self.missions.iter().map(|(&b, m)| (b, m.goal)).collect();
        g.world.rebuild_occupancy();
        let v = brains::look(g, common.get_or_insert_with(|| brains::Common::of(g)), me, &goals, &HashSet::new(), &[], &self.dead);
        let mut said: Vec<(u16, Result<f64, &str>)> = v.offers.iter().map(|&(k, gift)| (k, v.weigh(k, gift))).collect();
        // 最好的价码先答
        said.sort_by(|a, b| b.1.unwrap_or(-1.0).total_cmp(&a.1.unwrap_or(-1.0)).then(a.0.cmp(&b.0)));
        let replies: Vec<(u16, Result<(), &str>)> = v.bids.iter().map(|&(k, ally)| (k, self.brain.as_ref().map_or_else(|| v.weigh_pact(k, ally), |b| b.treat(&v, k, ally)))).collect();
        let aid = if sos { v.rescue(self.aid.len()) } else { Vec::new() };
        let mut cmds = if woo { v.court().into_iter().chain(self.brain.as_ref().map_or_else(|| v.parley(), |b| b.parley(&v))).collect() } else { Vec::new() };
        if boss {
            cmds.extend(v.instruct());
            cmds.extend(v.squeeze());
            cmds.extend(v.pay());
        }
        cmds.extend(v.spoils());
        let plan = brew.then(|| v.brew(self.plot));
        if brew && v.beg() {
            cmds.push(Cmd::Plead);
        }
        let mut work = job.map(|j| v.comply(j, &self.duty));
        drop(v);
        match plan {
            Some(brains::Plan::Calm) => {
                self.plot = None;
                if g.lords[me as usize].oath.is_some() {
                    cmds.push(Cmd::Swear(false));
                }
            }
            Some(brains::Plan::Gather(go)) => {
                self.plot.get_or_insert(g.world.tick);
                self.duty.extend(go.iter().map(|x| x.0));
                let mut budget = 4;
                for (b, i) in go {
                    let (c, r) = axial_to_offset(g.sites[i].at);
                    let _ = self.dispatch(g, &[b], c, r, &mut budget);
                }
            }
            Some(brains::Plan::Ready) => {
                self.plot.get_or_insert(g.world.tick);
            }
            Some(brains::Plan::Act(c)) => {
                self.plot.get_or_insert(g.world.tick);
                // 已经立过誓的不用再说
                if c != Cmd::Swear(true) || g.lords[me as usize].oath.is_none() {
                    cmds.push(c);
                }
            }
            None => {}
        }
        // 正在收兵的，嘴上答复，兵不动
        if self.plot.is_some() {
            if let Some(w) = &mut work {
                w.2.clear();
            }
        }
        if !said.is_empty() || !cmds.is_empty() || !replies.is_empty() {
            *common = None;
        }
        for (from, x) in replies {
            let done = g.treat(me, from, x.is_ok(), x.err().unwrap_or(""));
            self.log.push((g.world.tick, Cmd::Treat(from, x.is_ok()), done.err()));
        }
        let mut budget = 4;
        for (b, i) in aid {
            let (c, r) = axial_to_offset(g.sites[i].at);
            if self.dispatch(g, &[b], c, r, &mut budget) == Ok(true) {
                self.aid.insert(b, (i, g.world.tick));
                self.duty.insert(b);
            }
        }
        for (from, x) in said {
            let yes = x.is_ok();
            let done = g.answer(me, from, yes, x.err().unwrap_or(""));
            self.log.push((g.world.tick, Cmd::Answer(from, yes), done.as_ref().err().cloned()));
            if yes && done.is_ok() {
                return;
            }
        }
        for c in cmds {
            let e = self.obey(g, c.clone()).err();
            self.log.push((g.world.tick, c, e));
        }
        if let Some((r, why, go)) = work {
            let _ = g.reply(me, r, why);
            if self.plot.is_none() {
                self.duty = go.iter().map(|x| x.0).collect();
            }
            let mut budget = 4;
            for (b, i) in go {
                let (c, r) = axial_to_offset(g.sites[i].at);
                let _ = self.dispatch(g, &[b], c, r, &mut budget);
            }
        }
    }

    /// 盟友那边没事了、散了伙、或者去得太久：把帮忙的营收回来。
    fn recall_aid(&mut self, g: &Grand) {
        if self.aid.is_empty() {
            return;
        }
        let back: Vec<u16> = self.aid.iter().filter(|(b, (i, at))| {
            let s = &g.sites[*i];
            !g.bats.contains_key(b) || g.world.occ.tie(g.head(self.me), s.owner) != Some(true) || !s.contested && s.flag.is_none() || g.world.tick - at > 5 * DAY as i32
        }).map(|x| *x.0).collect();
        for b in back {
            self.aid.remove(&b);
            self.duty.remove(&b);
            self.missions.remove(&b);
        }
    }

    /// 刚停战、结盟：去打他的都作罢。玩家亲自派去盟友那边的、去帮忙守的照旧。
    fn stand_down(&mut self, g: &Grand) {
        if g.pacts.is_empty() || self.missions.is_empty() {
            return;
        }
        let f = g.head(self.me);
        let (manual, aid) = (&self.manual, &self.aid);
        self.missions.retain(|b, m| {
            let tie = g.sites.iter().find(|s| s.at == m.goal).and_then(|s| g.world.occ.tie(f, s.owner));
            tie.is_none_or(|ally| ally && (manual.contains(b) || aid.contains_key(b)))
        });
    }

    /// 照自己这一派 AI 想好的办。局势可能刚被别家改过，办不到的照样会被驳回。
    fn carry_out(&mut self, g: &mut Grand, cmds: Vec<Cmd>) {
        // 找长路很慢：一次最多新找几条
        let mut budget = 4;
        for c in cmds.into_iter().take(64) {
            let r = match &c {
                Cmd::Send(b, x, y) => self.dispatch(g, b, *x, *y, &mut budget),
                Cmd::Halt(_) | Cmd::Deploy(..) | Cmd::Battery(..) | Cmd::Refill(_) | Cmd::Reassign(..) | Cmd::Law(..) | Cmd::Appoint(..) | Cmd::Woo(..) | Cmd::Shift(..) | Cmd::Task(..) | Cmd::Give(..) | Cmd::Lend(..) | Cmd::Parley(..) | Cmd::Denounce(_) => self.obey(g, c.clone()).map(|_| true),
                _ => Err("AI 不能下这种命令".into()),
            };
            self.note(g.world.tick, c, r);
        }
    }

    /// 记下一条命令办成没有；没办成的告诉 AI。
    fn note(&mut self, tick: i32, c: Cmd, r: Result<bool, String>) {
        match r {
            Ok(true) => self.log.push((tick, c, None)),
            Ok(false) => {}
            Err(e) => {
                self.log.push((tick, c.clone(), Some(e.clone())));
                self.refused.push((c, e));
            }
        }
    }

    /// AI 派营：目标没变就什么也不做（返回 false）。去县城的长路线查县到县的老路线。
    fn dispatch(&mut self, g: &Grand, bats: &[u16], c: i32, r: i32, budget: &mut i32) -> Result<bool, String> {
        let groups = self.groups(g);
        self.dispatch_known(g, &groups, bats, c, r, budget)
    }

    /// 同上，`groups` = 现在的 [`Staff::groups`]：局面没变时连着派几次，不用每次重新点兵。
    fn dispatch_known(&mut self, g: &Grand, groups: &BTreeMap<u16, Group>, bats: &[u16], c: i32, r: i32, budget: &mut i32) -> Result<bool, String> {
        if !(0..g.world.cols).contains(&c) || !(0..g.world.rows).contains(&r) {
            return Err("目标在地图外".into());
        }
        let goal = offset_to_axial(c, r);
        self.truce_at(g, goal)?;
        let (mut any, mut bad) = (false, None);
        for b in bats {
            let Some(grp) = groups.get(b) else {
                bad = Some("没有这个营".to_string());
                continue;
            };
            if self.missions.get(b).is_some_and(|m| m.goal == goal) {
                continue;
            }
            let at = grp.mid();
            if hex_distance(at, goal) > brains::FAR {
                bad = Some("太远，先去顺路的自家县".into());
                continue;
            }
            let from = (0..g.sites.len()).min_by_key(|&i| (hex_distance(g.sites[i].at, at), i)).unwrap();
            let to = g.sites.iter().position(|s| s.at == goal).filter(|_| hex_distance(at, goal) > 40);
            let route = match to {
                Some(i) => {
                    if !self.roads.contains_key(&(from, i)) {
                        if *budget == 0 {
                            bad = Some("这回合找的路太多，下次再派".into());
                            continue;
                        }
                        *budget -= 1;
                    }
                    let r = self.route(g, from, i, at, goal);
                    if r.is_empty() {
                        self.dead.insert((from, i));
                    }
                    r
                }
                None => {
                    let start = grp.members.iter().map(|&i| g.world.units[i].pos).min_by_key(|&p| (hex_distance(p, at), p.q, p.r)).unwrap();
                    let r = g.world.find_route(start, g.head(self.me), goal);
                    if let Some(i) = g.sites.iter().position(|s| s.at == goal).filter(|_| r.is_empty() && start != goal) {
                        self.dead.insert((from, i));
                    }
                    if r.is_empty() && start == goal { Arc::new(vec![goal]) } else { Arc::new(r) }
                }
            };
            if route.is_empty() {
                bad = Some("走不到那里".into());
                continue;
            }
            self.missions.insert(*b, Mission { goal, route, arrived: false });
            any = true;
        }
        match bad {
            Some(e) => Err(e),
            None => Ok(any),
        }
    }

    /// 照玩家（或 AI）的命令办，返回给人看的回话。暂停、调速归房间管。
    pub fn obey(&mut self, g: &mut Grand, c: Cmd) -> Result<String, String> {
        let k = self.me;
        // 只认自己现有的营，编号重复的只算一次
        let own = |b: Vec<u16>, g: &Grand| -> Vec<u16> {
            let ask: std::collections::BTreeSet<u16> = b.into_iter().filter(|b| g.bats.get(b).is_some_and(|x| x.lord == k)).collect();
            ask.into_iter().collect()
        };
        match c {
            Cmd::Send(b, c, r) => {
                let b = own(b, g);
                if !(0..g.world.cols).contains(&c) || !(0..g.world.rows).contains(&r) {
                    return Err("目标在地图外".into());
                }
                self.truce_at(g, offset_to_axial(c, r))?;
                let ok = self.send(g, &b, offset_to_axial(c, r));
                Ok(if ok == b.len() { format!("{ok} 个营出发") } else { format!("{ok} 个营出发，{} 个营走不到那里", b.len() - ok) })
            }
            Cmd::Halt(b) => {
                let b = own(b, g);
                self.halt(g, &b);
                Ok(format!("{} 个营原地固守", b.len()))
            }
            Cmd::Release(b) => {
                let b = own(b, g);
                self.release(&b);
                Ok(format!("{} 个营交回参谋", b.len()))
            }
            Cmd::Auto(v) => {
                self.auto = v;
                Ok(if v { "闲着的营交给参谋" } else { "全部由你指挥" }.into())
            }
            Cmd::Deploy(i, c) => g.deploy(k, i, c).map(|b| format!("{}部署了{}营，编入{}", g.sites[i].name, g.bats[&b].nth, g.lords[k as usize].corps[g.bats[&b].corps as usize])),
            Cmd::Battery(i, c) => g.deploy_with(k, i, c, BATTERY).map(|b| format!("{}部署了{}营（炮营）", g.sites[i].name, g.bats[&b].nth)),
            Cmd::Refill(v) => {
                g.lords[k as usize].no_refill = !v;
                Ok(if v { "嫡系回到后方会自动补充" } else { "嫡系不再补充，省下人力和工业造新营" }.into())
            }
            Cmd::Reassign(i, to, rate) => g.reassign(k, i, to, rate).map(|_| format!("{}的税改由{}收", g.sites[i].name, g.lords[to as usize].name)),
            Cmd::Law(i, law) => g.set_law(k, i, law).map(|_| format!("{}的税率改成 {law}%", g.sites[i].name)),
            Cmd::Appoint(i, b, who, rate) => g.appoint(k, i, b, who, rate).map(|n| format!("{}成了你的直属军阀，掌管{}", g.lords[n as usize].name, g.sites[i].name)),
            Cmd::Woo(to, gift, under) => g.woo_for(k, to, gift, under).map(|_| format!("派人去劝{}了，两天内会有答复", g.lords[to as usize].name)),
            Cmd::Answer(from, yes) => g.answer(k, from, yes, "").map(|_| if yes { format!("归顺了{}", g.lords[from as usize].name) } else { "回绝了".into() }),
            Cmd::Parley(to, ally) => g.parley(k, to, ally).map(|_| format!("派人去找{}谈{}了，两天内会有答复", g.lords[to as usize].name, if ally { "结盟" } else { "停战" })),
            Cmd::Treat(from, yes) => g.treat(k, from, yes, "").map(|_| if yes { "谈成了" } else { "回绝了" }.into()),
            Cmd::Denounce(to) => g.denounce(k, to).map(|_| format!("宣布和{}毁约，一天后开战", g.lords[to as usize].name)),
            Cmd::Task(to, job) => g.order(k, to, job).map(|_| format!("命令送到{}了", g.lords[to as usize].name)),
            Cmd::Reply(yes) => g.reply(k, if yes { Reply::Yes } else { Reply::No }, "").map(|_| "答复送回去了".into()),
            Cmd::Give(to, x) => g.give(k, to, x).map(|_| format!("拨给{} {x:.0} 工业", g.lords[to as usize].name)),
            Cmd::Lend(to, b) => g.lend(k, to, b).map(|_| format!("一个营归{}了", g.lords[to as usize].name)),
            Cmd::Shift(who, to) => g.shift(k, who, to).map(|_| format!("{}改归{}", g.lords[who as usize].name, if to == k { "你直属" } else { &g.lords[to as usize].name })),
            Cmd::Secede => g.secede(k).map(|_| "你独立了".into()),
            Cmd::Swear(yes) => g.swear(k, yes).map(|_| if yes { "立了誓：零点时，同一个上级手下立了誓的人一起反" } else { "作罢了" }.into()),
            Cmd::Plead => g.plead(k).map(|_| "减税的请求送上去了".into()),
            Cmd::Play(_) | Cmd::Speed(_) | Cmd::Seek(_) => Err("这里办不了".into()),
        }
    }

    /// AI 当家：首领给没人收税的县派收税人；一家子都管不过来了，就拨一个县、一个营提拔新人。
    fn govern(&mut self, g: &mut Grand) {
        let (me, f) = (self.me, g.head(self.me));
        let most = most_sites(g.world.tick);
        let idle: Vec<usize> = (0..g.sites.len()).filter(|&i| g.sites[i].owner == f && g.taxed(i).is_none() && g.prize(i).is_none()).collect();
        if idle.is_empty() {
            return;
        }
        let mut held: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
        for i in 0..g.sites.len() {
            if let Some(k) = g.taxed(i) {
                held.entry(k).or_default().push(i);
            }
        }
        let family: Vec<u16> = (0..g.lords.len() as u16).filter(|&k| !g.lords[k as usize].out && g.head(k) == f).collect();
        if f.0 == me {
            // 最值钱的先派；自己有空位就自己收，没有就给地盘最近的下属。派到没人有空位为止
            let rich = |i: usize| g.sites[i].tax + 5.0 * g.sites[i].ind;
            let mut order = idle.clone();
            order.sort_by(|&a, &b| rich(b).total_cmp(&rich(a)).then(a.cmp(&b)));
            let mut given = false;
            for i in order {
                let count = |k: u16| held.get(&k).map_or(0, Vec::len);
                let far = |k: u16| held.get(&k).into_iter().flatten().map(|&j| hex_distance(g.sites[j].at, g.sites[i].at)).min().unwrap_or(999);
                let to = if count(me) < most { Some(me) } else { family.iter().copied().filter(|&k| count(k) < most).min_by_key(|&k| (far(k), k)) };
                let Some(k) = to else { break };
                given |= g.reassign(me, i, k, FULL).is_ok();
                held.entry(k).or_default().push(i);
            }
            if given {
                return;
            }
        }
        let count = |k: u16| held.get(&k).map_or(0, Vec::len);
        let room: usize = family.iter().map(|&k| most - count(k).min(most)).sum();
        if idle.len() <= room || count(me) < most || g.subs(me) >= g.sub_cap(me) {
            return;
        }
        let groups = self.groups(g);
        if groups.len() < 2 {
            return;
        }
        // 拨出去的是最穷的县，和离它最近的营
        let i = *held[&me].iter().min_by(|&&a, &&b| g.sites[a].ind.total_cmp(&g.sites[b].ind).then(a.cmp(&b))).unwrap();
        let b = *groups.iter().min_by_key(|(b, x)| (hex_distance(x.mid(), g.sites[i].at), **b)).unwrap().0;
        let who = if g.can_promote() { None } else { (0..g.lords.len() as u16).find(|&k| g.lords[k as usize].out && !g.lords[k as usize].human && g.lords[k as usize].beaten.is_none_or(|x| g.head(x) != f)) };
        let _ = g.appoint(me, i, b, who, if f.0 == me { FULL } else { g.sites[i].law });
    }

    fn can_build(&self, g: &Grand) -> bool {
        g.lords[self.me as usize].industry >= COST_IND + LARDER * g.battalions(self.me) as f64 && !g.at_quota(self.me)
    }

    /// AI 部署：工业够就在人力攒够的县里，挑离别人最近的部署，编进最近的、有空位的团。
    fn build(&mut self, g: &mut Grand) {
        let (me, f) = (self.me, g.head(self.me));
        let keep = COST_IND + LARDER * g.battalions(me) as f64;
        if !self.can_build(g) {
            return;
        }
        let foe: Vec<Axial> = g.sites.iter().filter(|s| g.world.occ.hostile(f, s.owner)).map(|s| s.at).collect();
        let mut own: Vec<(i32, usize)> = (0..g.sites.len()).filter(|&i| g.sites[i].owner == f && g.recruiter(i) == me && g.sites[i].pool > 0.3 * g.sites[i].cap()).map(|i| (foe.iter().map(|&p| hex_distance(p, g.sites[i].at)).min().unwrap_or(0), i)).collect();
        own.sort_unstable();
        let groups = self.groups(g);
        for (_, i) in own {
            if g.lords[me as usize].industry < keep {
                break;
            }
            let at = g.sites[i].at;
            let room = |c: u16| g.corps_load(me, c) < CORPS_SIZE;
            let near = groups.iter().filter(|(b, _)| room(g.bats[b].corps)).min_by_key(|(b, x)| (hex_distance(x.mid(), at), **b)).map(|(b, _)| g.bats[b].corps);
            let c = near.or_else(|| (0..g.lords[me as usize].corps.len() as u16).find(|&c| room(c)));
            let _ = g.deploy(me, i, c);
        }
    }

    /// 各派共用：工业有富余就造炮营，省人力。先有两个普通营，炮营不超过三分之一。
    fn arm(&mut self, g: &mut Grand) -> bool {
        let (me, f) = (self.me, g.head(self.me));
        let army = g.army();
        let (n, guns) = (g.battalions(me), army.of[me as usize].iter().filter(|b| g.bats[b].guns > 1).count());
        let [men, ind] = price(BATTERY);
        if (guns + 1) * 3 > n + 1 || g.at_quota(me) || g.lords[me as usize].industry < ind + LARDER * (n + 1) as f64 {
            return false;
        }
        // 离前线最近、人力够的县
        let front = |p: Axial| g.sites.iter().filter(|s| g.world.occ.hostile(f, s.owner)).map(|s| hex_distance(s.at, p)).min().unwrap_or(0);
        let mut own: Vec<(i32, usize)> = (0..g.sites.len()).filter(|&i| g.sites[i].owner == f && g.recruiter(i) == me).map(|i| (front(g.sites[i].at), i)).collect();
        own.sort_unstable();
        for (_, i) in own {
            if g.levy(i).iter().map(|&k| g.sites[k].pool).sum::<f64>() < men {
                continue;
            }
            let c = (0..g.lords[me as usize].corps.len() as u16).find(|&c| g.corps_load(me, c) < CORPS_SIZE);
            if g.deploy_with(me, i, c, BATTERY).is_ok() {
                self.log.push((g.world.tick, Cmd::Battery(i, c), None));
                return true;
            }
        }
        false
    }

    /// 给闲着的营派目标：几个营凑在一起抢最近、最值钱的城；自家的城告急就回防；总留一部分看家。
    fn assign(&mut self, g: &Grand, groups: &BTreeMap<u16, Group>, due: &[u16], foes: &Foes) {
        let f = g.head(self.me);
        // 同势力别人管的县，只帮近处的
        let others: Vec<bool> = (0..g.sites.len()).map(|i| g.sites[i].owner == f && g.recruiter(i) != self.me).collect();
        let spots: Vec<(usize, Axial)> = g.sites.iter().enumerate().map(|(i, s)| (i, s.at)).collect();
        // 自家的城有人在插旗，就当那里至少来了半个营
        let threats: Vec<usize> = spots.iter().map(|&(i, p)| foes.within(p, 16).count().max(if g.sites[i].owner == f && g.sites[i].flag.is_some() { 5 } else { 0 })).collect();
        for &(i, _) in spots.iter().filter(|x| threats[x.0] > 0 && g.sites[x.0].owner != f) {
            recall(&mut self.scouted, i, g.sites[i].owner, threats[i] as f64, g.world.tick);
        }
        let mut going: HashMap<Axial, usize> = HashMap::new();
        for m in self.missions.values() {
            *going.entry(m.goal).or_default() += 1;
        }
        let worth = |s: &Site| (s.men / g.total[0] + s.ind / g.total[1]) / 2.0 * g.sites.len() as f64;
        let value: Vec<f64> = g.sites.iter().map(|s| worth(s).clamp(0.3, 4.0).sqrt()).collect();
        let held: HashSet<Axial> = g.sites.iter().filter(|s| s.owner == f).map(|s| s.at).collect();
        let ours = |p: Axial| held.contains(&p);
        let mut raids = self.missions.values().filter(|m| !ours(m.goal)).count();
        // 有钱补充才歇着，没钱就带伤上
        let rich = g.lords[self.me as usize].industry >= cost(UnitKind::Infantry)[1] && !g.lords[self.me as usize].no_refill;
        let worn = |x: &Group| rich && x.men < WORN * BATTALION as f64 || x.food < SUPPLY_FULL_ATTACK * x.members.len() as f64;
        let most = groups.len() - groups.len() / RESERVE;
        // 手头还能派出去几个营
        let mut idle = groups.iter().filter(|(b, x)| !self.missions.contains_key(b) && !self.manual.contains(b) && !self.duty.contains(b) && !worn(x) && x.org >= 0.5 * x.members.len() as f64).count();
        // 找长路很慢：一回合最多新找几条，没轮到的营下次再说
        let mut budget = 4;
        for &b in due {
            if self.duty.contains(&b) {
                continue;
            }
            let grp = &groups[&b];
            let at = grp.mid();
            // 目标还没拿下、或者还有敌人在附近，就继续
            if let Some(m) = self.missions.get(&b) {
                let mine = spots.iter().any(|&(i, p)| p == m.goal && g.sites[i].owner == f);
                if self.manual.contains(&b) || !mine || foes.within(m.goal, 12).next().is_some() {
                    continue;
                }
                let goal = m.goal;
                self.missions.remove(&b);
                going.entry(goal).and_modify(|n| *n -= 1);
                raids = raids.saturating_sub(!mine as usize);
            }
            if self.manual.contains(&b) || grp.org < 0.5 * grp.members.len() as f64 {
                continue;
            }
            let mut options: Vec<(f64, usize, Axial)> = spots
                .iter()
                .filter_map(|&(i, p)| {
                    let (s, threat) = (&g.sites[i], threats[i]);
                    let mine = s.owner == f;
                    if others[i] && hex_distance(at, p) > HELP {
                        return None;
                    }
                    if !mine && !g.world.occ.hostile(f, s.owner) {
                        return None;
                    }
                    if mine && threat == 0 || !mine && (raids >= most || worn(grp)) {
                        return None;
                    }
                    let crowd = going.get(&p).copied().unwrap_or(0) as f64;
                    // 打别人的城至少凑两个营；看得见的守军越多，派得越多
                    let known = self.scouted.get(&i).filter(|x| x.0 == s.owner).map_or(0.0, |x| faded(x.1, g.world.tick - x.2));
                    let guard = s.guess(g.world.tick).max(threat as f64).max(known);
                    let need = if mine { 1.0 + threat as f64 / 8.0 } else { (guard * ODDS / BATTALION as f64).ceil().max(2.0) };
                    // 凑不够就先攒着，不零敲碎打
                    if !mine && crowd + (idle.min(most.saturating_sub(raids)) as f64) < need {
                        return None;
                    }
                    let d = hex_distance(at, p) as f64 + 20.0;
                    let join = if crowd == 0.0 { 1.0 } else if crowd < need { 0.6 } else { (crowd / need + 1.0).powi(2) };
                    Some((d * join / value[i] * if mine { 0.5 } else { 1.0 }, i, p))
                })
                .collect();
            options.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.2.q, a.2.r).cmp(&(b.2.q, b.2.r))));
            let home = (0..g.sites.len()).min_by_key(|&i| (hex_distance(g.sites[i].at, at), i)).unwrap();
            for &(_, i, p) in options.iter().take(6) {
                // 目标太远：先去顺路的自家县，一站一站往前走；没有就不去了
                let (mut i, mut p) = (i, p);
                if hex_distance(at, p) > FAR {
                    let far = hex_distance(g.sites[home].at, p);
                    let hop = (0..g.sites.len())
                        .filter(|&k| g.sites[k].owner == f && k != home && hex_distance(g.sites[k].at, g.sites[home].at) <= FAR)
                        .filter(|&k| hex_distance(g.sites[k].at, p) < far - 10 && !self.roads.get(&(home, k)).is_some_and(|r| r.is_empty()))
                        .min_by_key(|&k| (hex_distance(g.sites[k].at, p), k));
                    let Some(k) = hop else { continue };
                    (i, p) = (k, g.sites[k].at);
                }
                let near = hex_distance(at, p) <= 40 && !self.dead.contains(&(home, i));
                if !near && !self.roads.contains_key(&(home, i)) {
                    if budget == 0 {
                        break;
                    }
                    budget -= 1;
                }
                let route = self.route(g, home, i, at, p);
                if !route.is_empty() {
                    *going.entry(p).or_default() += 1;
                    raids += !ours(p) as usize;
                    idle = idle.saturating_sub(1);
                    self.missions.insert(b, Mission { goal: p, route, arrived: false });
                    let (c, r) = axial_to_offset(p);
                    self.log.push((g.world.tick, Cmd::Send(vec![b], c, r), None));
                    break;
                }
            }
        }
    }

    /// 从 `at` 去 `goal`（第 `to` 个县）。离得远就先查县到县的老路线，不用每个营都找一遍。
    fn route(&mut self, g: &Grand, from: usize, to: usize, at: Axial, goal: Axial) -> Arc<Vec<Axial>> {
        if hex_distance(at, goal) <= 40 && !self.dead.contains(&(from, to)) {
            let r = g.world.find_route(at, g.head(self.me), goal);
            if r.is_empty() && at != goal {
                self.dead.insert((from, to));
            }
            return Arc::new(r);
        }
        let me = g.head(self.me);
        let (a, b) = (g.sites[from].at, g.sites[to].at);
        let road = self.roads.entry((from, to)).or_insert_with(|| Arc::new(g.world.find_route(a, me, b))).clone();
        road
    }

    /// 清城：头三个连守住市中心，其余各连分头去找；看得见的敌人先打，看不见就在城区里一片片搜。
    fn sweep(&self, w: &World, b: u16, grp: &Group, s: &Site, foes: &Foes, out: &mut Vec<(usize, Order)>) {
        let zone: HashSet<Axial> = s.zone.iter().copied().collect();
        let known: Vec<Axial> = foes.within(s.at, 60).filter(|p| zone.contains(p)).collect();
        for (n, &i) in grp.members.iter().enumerate() {
            let u = &w.units[i];
            if w.is_routing(&u.id) || u.bombard_target.is_some() {
                continue;
            }
            let near = known.iter().copied().min_by_key(|&p| (hex_distance(p, u.pos), p.q, p.r));
            let close = near.is_some_and(|p| hex_distance(p, u.pos) <= CONTACT);
            let weak = u.morale < 0.35 * tpl(u.kind).max_morale;
            if weak || u.kind == UnitKind::Artillery && close {
                out.push((i, Order { unit: u.id.clone(), hold: true, ..Default::default() }));
                continue;
            }
            let to = if n < 3 && !close {
                s.at.neighbors()[n]
            } else if let Some(p) = near {
                p
            } else if !u.path.is_empty() {
                continue;
            } else {
                // 每个连搜不同的地方，走到了再换下一处
                s.zone[(n * 37 + b as usize * 101 + (w.tick / THINK) as usize * 53) % s.zone.len()]
            };
            if to != u.pos && u.path.last() != Some(&to) {
                out.push((i, Order { unit: u.id.clone(), move_to: Some(to), ..Default::default() }));
            }
        }
    }

    fn march(&self, w: &World, b: u16, grp: &Group, foes: &Foes, out: &mut Vec<(usize, Order)>) {
        let Some(m) = self.missions.get(&b) else { return };
        let at = grp.mid();
        let tired = grp.org < 0.35 * grp.members.len() as f64;
        // 路线上离本营最近的一点往前 STRIDE 格，就是这一程的集合点
        let k = (0..m.route.len()).min_by_key(|&k| (hex_distance(m.route[k], at), std::cmp::Reverse(k))).unwrap_or(0);
        let next = m.route.get(k + STRIDE).copied().unwrap_or(m.goal);
        let sea = |p: Axial| w.terrain.ground(p) == WATER;
        // 集合点在岸上就都上岸，在水上才可以散在水上
        let ok = |p: Axial| w.terrain.cell(p).is_some() && w.terrain.ground(p) != OUTSIDE && (!sea(p) || sea(next));
        for (n, &i) in grp.members.iter().enumerate() {
            let u = &w.units[i];
            if w.is_routing(&u.id) || u.bombard_target.is_some() {
                continue;
            }
            // 在船上打不了人，只管靠岸
            let foe = foes.within(u.pos, if sea(u.pos) { -1 } else { CONTACT }).min_by_key(|&p| (hex_distance(p, u.pos), p.q, p.r));
            let gun = u.kind == UnitKind::Artillery;
            if tired && !sea(u.pos) || gun && foe.is_some() || foe.is_some_and(sea) {
                out.push((i, Order { unit: u.id.clone(), hold: true, ..Default::default() }));
                continue;
            }
            let to = match foe {
                Some(p) => p,
                // 一个连占目标格，其余在周围散开；炮兵跟在后面
                None if n == grp.members.len() - 1 => next,
                None => {
                    let ring = next.neighbors();
                    let p = ring[n % 6];
                    let q = if n < 6 { p } else { Axial { q: next.q + (p.q - next.q) * 2, r: next.r + (p.r - next.r) * 2 } };
                    if ok(q) { q } else { next }
                }
            };
            let blocked = self.stuck.get(&u.id).is_some_and(|x| (x.0, x.1) == (u.pos, to) && w.tick - x.2 < STUCK);
            if to != u.pos && u.path.last() != Some(&to) && !blocked {
                out.push((i, Order { unit: u.id.clone(), move_to: Some(to), ..Default::default() }));
            }
        }
    }
}

/// 给每个军阀配上参谋和一派 AI。开局按 `lineup` 分：富县穷县分层，每层里各派摊得一样多；下属一律跟首领用同一派。
pub fn enlist(staff: &mut Vec<Staff>, g: &mut Grand) {
    let start = g.sites.len();
    if g.ai.is_empty() {
        let line = if g.lineup.is_empty() { brains::ids() } else { g.lineup.clone() };
        g.ai = vec![brains::OLD; start];
        let mut order: Vec<usize> = (0..start).collect();
        order.sort_by(|&a, &b| g.sites[b].ind.total_cmp(&g.sites[a].ind).then(a.cmp(&b)));
        let mut dice = g.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        for layer in order.chunks(line.len()) {
            let mut deck = line.clone();
            for &i in layer {
                // xorshift：同一个种子永远分得一样
                dice ^= dice << 13;
                dice ^= dice >> 7;
                dice ^= dice << 17;
                g.ai[i] = deck.swap_remove((dice >> 32) as usize % deck.len());
            }
        }
    }
    for k in g.ai.len()..g.lords.len() {
        g.ai.push(g.ai[g.head(k as u16).0 as usize]);
    }
    for k in 0..g.lords.len() {
        let head = g.head(k as u16).0 as usize;
        if head != k && !g.lords[k].human {
            g.ai[k] = g.ai[head];
        }
        if staff.len() == k {
            staff.push(Staff::new(k as u16, true));
        }
        if staff[k].term != g.lords[k].term {
            let old = &mut staff[k];
            let log = std::mem::take(&mut old.log);
            *old = Staff { term: g.lords[k].term, log, deploys: old.deploys, ..Staff::new(k as u16, old.auto) };
        }
        if staff[k].school != g.ai[k] {
            staff[k].school = g.ai[k];
            staff[k].brain = brains::school(g.ai[k]).map(|s| (s.make)());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 别家总兵力的传说：误差三成以内，十天里打听多少次都一样；没兵就是没兵
    #[test]
    fn rumours_are_rough_but_steady() {
        let mut g = Grand::new(&crate::nation::Nation::load_war("data/zhejiang.map").unwrap(), 7);
        assert_eq!(g.rumour(0), 0.0);
        g.world.tick = 0;
        g.past.push_back((0..80).map(|k| (1, if k == 79 { 0 } else { 100 }, 0.0)).collect());
        let all = |g: &Grand| (0..80).map(|k| g.rumour(k)).collect::<Vec<_>>();
        let a = all(&g);
        assert!(a[..79].iter().all(|x| (69.9..=130.1).contains(x)) && a[79] == 0.0);
        assert!(a.iter().any(|&x| x < 85.0) && a[..79].iter().any(|&x| x > 115.0), "不能都差不多准");
        g.world.tick += RUMOUR_DAYS as i32 * DAY as i32 - 1;
        assert_eq!(all(&g), a);
        g.world.tick += 1;
        assert_ne!(all(&g), a);
    }

    /// 见过的守军慢慢淡忘；看见的少了不急着改小，县易了主就重记
    #[test]
    fn garrisons_once_seen_fade_slowly() {
        let (day, mut seen) = (DAY as i32, BTreeMap::new());
        recall(&mut seen, 3, Faction(1), 20.0, 0);
        recall(&mut seen, 3, Faction(1), 5.0, day);
        assert_eq!(seen[&3], (Faction(1), 20.0, 0));
        assert!((faded(20.0, 5 * day) - 10.0).abs() < 1e-9 && faded(20.0, 11 * day) == 0.0);
        recall(&mut seen, 3, Faction(1), 12.0, 5 * day);
        assert_eq!(seen[&3], (Faction(1), 12.0, 5 * day));
        recall(&mut seen, 3, Faction(2), 1.0, 5 * day);
        assert_eq!(seen[&3], (Faction(2), 1.0, 5 * day));
    }
}
