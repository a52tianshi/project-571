//! 对战竞技场：游戏本体（`run_match`）与指挥官（`run_bot`）通过 TCP 按行收发 JSON。
//! 协议说明见 `docs/protocol.md`。任何语言写的程序，只要遵守协议就能接入，人机、PvP、机机都走同一套流程。

use crate::engine::*;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{self, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const PROTOCOL_VERSION: u32 = 5;

// ---------------------------------------------------------------- 消息

/// 指挥官 → 游戏本体。
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// 连上后第一条：报名字，可选指定阵营（"blue" / "red"），不指定则先到先得蓝方。
    Hello {
        name: String,
        #[serde(default)]
        side: Option<Faction>,
        /// 仅对战服务器（`p571-server`）使用：要进的房间名。不给就自动配对（进一个正在等人的房间，没有就新开一个）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        room: Option<String>,
        /// 仅对战服务器使用：新开房间时请服务器派自带 AI 当对手（AI ID，见 `all_builtin_ais()`）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vs: Option<String>,
        /// 仅对战服务器使用：新开房间时的每方连数（服务器会限制在允许范围内）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<i32>,
    },
    /// 对第 `tick` 回合局面的应答（可以是空列表）。
    /// `think_us`：指挥官算出这批命令用了多少微秒（自报，0 = 未报告）。
    Orders {
        tick: i32,
        orders: Vec<Order>,
        #[serde(default)]
        think_us: u32,
    },
    /// 观众连上后的第一条（代替 hello）：只看不指挥。主机模式下每回合收到一份完整局面 `frame`。
    /// 连对战服务器时用 `room` 指定看哪个房间；带上建房时拿到的 `key` 就是房主，可以调速 / 暂停。
    Watch {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        room: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        /// 对战服务器上比赛中的观战视角（服务器按这一方的视野过滤）；不填按蓝方。
        #[serde(default)]
        side: Option<Faction>,
    },
    /// 对战服务器大厅：连上后的第一条。之后服务器每秒推一次房间列表 `rooms`，客户端可发下面几条大厅命令。
    Lobby { name: String },
    /// 大厅：新建房间，自己当房主。`blue` / `red` 是两边的座位：省略 = 等人连入，或自带 AI 的 ID（见 `all_builtin_ais()`）。
    CreateRoom {
        #[serde(default)]
        room: Option<String>,
        #[serde(default)]
        size: Option<i32>,
        #[serde(default)]
        tick_ms: Option<u64>,
        #[serde(default)]
        blue: Option<String>,
        #[serde(default)]
        red: Option<String>,
    },
    /// 大厅（房主）：开局前改某一边的座位。
    SetSeat {
        room: String,
        key: String,
        side: Faction,
        #[serde(default)]
        ai: Option<String>,
    },
    /// 大厅（房主）：开始对战，可同时设定每回合毫秒数。
    StartRoom {
        room: String,
        key: String,
        #[serde(default)]
        tick_ms: Option<u64>,
    },
    /// 大厅（房主）：关闭房间（对局中关闭则对局作废）。
    CloseRoom { room: String, key: String },
    /// 大厅（房主）：开局前改房间设置（每方连数）。
    ConfigRoom {
        room: String,
        key: String,
        #[serde(default)]
        size: Option<i32>,
    },
    /// 观众发给主机模式游戏本体的控制命令（暂停、倍速、单步、重开、换流派）。
    Control { cmd: Control },
}

/// 观众的控制命令（仅主机模式 `p571-match --host` 响应）。
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Control {
    Pause,
    Resume,
    /// 每回合间隔（毫秒）。
    Speed { tick_ms: u64 },
    /// 暂停并推进 n 回合。
    Step { n: u32 },
    /// 重开一局；省略的字段沿用当前设置。流派为自带 AI 的英文 ID。
    Reset {
        #[serde(default)]
        size: Option<i32>,
        #[serde(default)]
        blue: Option<String>,
        #[serde(default)]
        red: Option<String>,
    },
    /// 对局中把某一方换成指定流派的自带 AI。
    Doctrine { side: Faction, doctrine: String },
}

/// 游戏本体 → 指挥官。
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Welcome {
        protocol: u32,
        side: Faction,
        opponent: String,
        cols: i32,
        rows: i32,
        units_per_side: i32,
        rules: Rules,
        /// 全图海拔（档，按行优先），空 = 平地图
        #[serde(default)]
        heights: Vec<u8>,
        /// 每格地面，空 = 全是陆地
        #[serde(default)]
        ground: Vec<u8>,
        /// 战役 ID，空 = 普通对战
        #[serde(default)]
        campaign: String,
    },
    Observe(Observation),
    End {
        tick: i32,
        winner: Option<Faction>,
        reason: String,
    },
    /// 发给观众的完整局面（双方意图都可见），观众读得慢时只保留最新一份。
    Frame(WatchFrame),
    /// 对战服务器大厅：房间列表（每秒一次）。
    Rooms {
        rooms: Vec<RoomInfo>,
        #[serde(default)]
        finished: Vec<RoomInfo>,
    },
    /// 大厅：房间建好了，`key` 是房主密钥（观战、改座位、开局、调速时带上）。
    RoomCreated { room: String, key: String },
    /// 大厅：命令失败的原因。
    LobbyError { reason: String },
    /// 对战服务器：观战连接的身份（是否房主）。
    WatchRole { room: String, owner: bool, side: Option<Faction> },
}

/// 对战服务器上一个房间的概况（大厅列表与后台共用，不含局面细节）。
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct RoomInfo {
    pub name: String,
    /// waiting / playing / finished
    pub state: String,
    /// 房主昵称；指挥官程序自动配对开的房间为空（凑齐两方自动开打）。
    pub owner: String,
    /// 坐在两边的指挥官名字（空 = 空位）。
    pub blue: String,
    pub red: String,
    /// 两边的座位设置：空 = 等人连入，否则为自带 AI 的 ID。
    #[serde(default)]
    pub blue_seat: String,
    #[serde(default)]
    pub red_seat: String,
    pub blue_online: bool,
    pub red_online: bool,
    pub size: i32,
    pub tick: i32,
    pub max_ticks: i32,
    #[serde(default)]
    pub tick_ms: u64,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub watchers: usize,
    pub blue_left: usize,
    pub red_left: usize,
    pub winner: Option<String>,
    pub reason: String,
    /// 给房主看的提示（如“还有空位”）。
    #[serde(default)]
    pub error: Option<String>,
    pub created: u64,
    pub started: u64,
    pub finished: u64,
    /// 本房间每帧（游戏本体一回合）耗时：最近一帧 / 最近 60 秒 P95 / 整局最大（毫秒）。
    pub frame_last_ms: f64,
    pub frame_p95_ms: f64,
    pub frame_max_ms: f64,
    /// 超过 10 ms 预算的帧数、比预定时刻晚了半个回合以上才开始的帧数。
    pub over_budget: u64,
    pub late: u64,
    /// 已结束的对局：复盘文件名，从后台端口（5711）GET /replays/<replay> 下载。
    #[serde(default)]
    pub replay: String,
}

/// 观众看到的完整局面。
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct WatchFrame {
    pub tick: i32,
    pub cols: i32,
    pub rows: i32,
    pub per_side: i32,
    pub title: String,
    pub blue_name: String,
    pub red_name: String,
    /// 双方自带 AI 的流派 ID（外部指挥官时为空）。
    pub blue_doctrine: String,
    pub red_doctrine: String,
    pub paused: bool,
    pub tick_ms: u64,
    pub winner: Option<Faction>,
    pub win_reason: String,
    pub blue_lost: i32,
    pub red_destroyed: i32,
    pub units: Vec<WatchUnit>,
    /// 每格归属，按行优先，`b` 蓝 / `r` 红。
    pub tile_ctrl: String,
    /// 每格工事（按行优先，`trench_code` 打包的 6 个方向数值）。
    #[serde(default)]
    pub tile_trench: Vec<u64>,
    pub events: Vec<EventView>,
    /// 最新的在前。
    pub logs: Vec<String>,
    /// 最近一回合游戏本体耗时（毫秒）。
    pub engine_ms: f64,
    /// 主机侧的错误提示（如启动指挥官失败）。
    #[serde(default)]
    pub error: Option<String>,
    /// 双方大本营与视野半径（观战程序画迷雾用）。
    #[serde(default)]
    pub hq_blue: Axial,
    #[serde(default)]
    pub hq_red: Axial,
    #[serde(default)]
    pub vision_range: i32,
    /// 双方指挥官的计算时间：[蓝, 红]。
    #[serde(default)]
    pub ai: [AiClock; 2],
    /// 全图高度；旧复盘没有，按平地。
    #[serde(skip)]
    pub terrain: Option<Arc<Terrain>>,
}

impl WatchFrame {
    pub fn campaign(&self) -> Option<&'static crate::campaign::Campaign> {
        self.terrain.as_ref().and_then(|t| t.campaign)
    }

    /// 给人看的文字：战役里把蓝红方、第几天换成日军国军、几月几日。
    pub fn say(&self, s: &str) -> String {
        self.campaign().map_or_else(|| s.to_string(), |c| c.local(s))
    }

    /// 开战到现在过了多久。
    pub fn elapsed(&self) -> String {
        battle_elapsed(self.tick - self.campaign().map_or(0, |c| c.start_tick))
    }

    /// `f` 一方现在看得见哪些格（按行优先）。
    pub fn seen_by(&self, f: Faction) -> Vec<bool> {
        let range = if self.vision_range > 0 { self.vision_range } else { VISION_RANGE };
        let eyes = self.units.iter().filter(|u| u.faction == f).map(|u| u.pos);
        match &self.terrain {
            Some(t) => t.seen_mask(eyes, range),
            None => vision_mask(self.cols, self.rows, eyes, range),
        }
    }
}

/// 一方指挥官的计算时间（指挥官自报，毫秒）与命令晚到的回合数。
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq)]
pub struct AiClock {
    pub last_ms: f64,
    pub avg_ms: f64,
    pub max_ms: f64,
    /// 最近一批命令比它依据的局面晚了几回合。
    pub lag: i32,
    /// 指挥官有没有自报计算时间。
    pub reported: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct WatchUnit {
    pub id: String,
    pub name: String,
    pub faction: Faction,
    pub kind: UnitKind,
    pub pos: Axial,
    pub strength: f64,
    /// 下一步要去的格子与剩余步数。
    #[serde(default)]
    pub next: Option<Axial>,
    #[serde(default)]
    pub path_len: usize,
    #[serde(default)]
    pub bombard_target: Option<Axial>,
    /// 向 `next` 行军的进度（满 HEX_MOVE_COST 进入下一格），观战程序用来平滑显示移动。
    #[serde(default)]
    pub move_progress: i32,
    /// 战壕等级（0..=3）。
    #[serde(default)]
    pub entrench: i32,
    /// 已展开（停满 DEPLOY_TICKS 回合）。
    #[serde(default)]
    pub deployed: bool,
    /// 组织度（0..=兵种上限，步兵 20、炮兵 10）；旧录像没有这个字段，按满算。
    #[serde(default = "full_org")]
    pub org: f64,
    /// 组织度归零、溃退中（引擎接管，不听指挥）。
    #[serde(default)]
    pub routing: bool,
    /// 补给（运输队是车上的货）；观众全都看得到。旧录像没有这个字段，按步兵满值。
    #[serde(default = "full_supply")]
    pub supply: f64,
}

/// 固定规则参数，开局发一次，方便指挥官自己估算。
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Rules {
    pub hex_move_cost: i32,
    pub infantry: TemplateView,
    pub artillery: TemplateView,
    #[serde(default)]
    pub cavalry: Option<TemplateView>,
    #[serde(default)]
    pub transport: Option<TemplateView>,
    pub max_ticks: i32,
    /// 每回合间隔（毫秒）。游戏本体按此节奏实时推进，不等任何一方。
    pub tick_ms: u64,
    /// 战争迷雾：每个单位的视野（格）。局面里只包含己方任一单位视野内的敌军。
    #[serde(default = "default_vision")]
    pub vision_range: i32,
    /// 夜里的视野（格）与夜晚的起止钟点；开战是第 1 天 06:00，每回合 225 秒。
    #[serde(default)]
    pub night_vision_range: i32,
    #[serde(default)]
    pub night_start_hour: i32,
    #[serde(default)]
    pub night_end_hour: i32,
    /// 炮兵自己看不见目标、靠友军报位置时的炮击伤害倍数。
    #[serde(default)]
    pub spotted_fire_factor: f64,
    /// 高度：上坡每升 10 米多要的行军进度；差几个 10 米以上是陡崖；往高处打每 10 米减多少、最多减多少
    #[serde(default)]
    pub climb_cost: i32,
    #[serde(default)]
    pub cliff_steps: i32,
    #[serde(default)]
    pub uphill_penalty: f64,
    #[serde(default)]
    pub uphill_penalty_max: f64,
    /// 双方大本营（位置公开）。任何一个连开进敌方大本营即获胜。
    #[serde(default)]
    pub hq_blue: Axial,
    #[serde(default)]
    pub hq_red: Axial,
    /// 战壕：数值 0..=entrench_max，停着每回合 +1；满值时减免 entrench_reduction（近战）/ _fire / _art 的伤害，不满按比例。entrench_levels 已不用（空）。
    #[serde(default)]
    pub entrench_levels: Vec<i32>,
    #[serde(default)]
    pub entrench_max: i32,
    #[serde(default)]
    pub entrench_reduction: f64,
    /// 步兵直射火力、炮击各自每级战壕减伤比例；每被炮击命中一次挖掘进度倒退的回合数。
    #[serde(default)]
    pub entrench_reduction_fire: f64,
    #[serde(default)]
    pub entrench_reduction_art: f64,
    #[serde(default)]
    pub bombard_dig_loss: i32,
}

fn default_vision() -> i32 {
    VISION_RANGE
}

/// 视野掩码：`sources` 周围 `range` 格内的格子为 true（多源 BFS，网格内 BFS 距离即六角距离）。
pub fn vision_mask(cols: i32, rows: i32, sources: impl Iterator<Item = Axial>, range: i32) -> Vec<bool> {
    let n = (cols * rows).max(0) as usize;
    let cell = |a: Axial| {
        let (c, r) = axial_to_offset(a);
        if c < 0 || r < 0 || c >= cols || r >= rows { None } else { Some((r * cols + c) as usize) }
    };
    let mut dist = vec![i32::MAX; n];
    let mut queue = VecDeque::new();
    for a in sources {
        if let Some(c) = cell(a) {
            if dist[c] != 0 {
                dist[c] = 0;
                queue.push_back(a);
            }
        }
    }
    while let Some(a) = queue.pop_front() {
        let d = dist[cell(a).unwrap()];
        if d >= range {
            continue;
        }
        for b in a.neighbors() {
            if let Some(c) = cell(b) {
                if dist[c] == i32::MAX {
                    dist[c] = d + 1;
                    queue.push_back(b);
                }
            }
        }
    }
    dist.into_iter().map(|d| d <= range).collect()
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TemplateView {
    pub max_strength: f64,
    pub attack: f64,
    pub defense: f64,
    pub range: i32,
    pub speed: i32,
    #[serde(default)]
    pub max_supply: f64,
}

/// 每回合发给一方的局面。双方都能看到全部部队的位置与兵力；只有己方部队带路线和炮击目标。
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Observation {
    pub tick: i32,
    pub you: Faction,
    pub units: Vec<UnitView>,
    pub events: Vec<EventView>,
    /// 上一回合你的命令中被拒绝或被截断的说明。
    pub rejected: Vec<String>,
    /// 每格工事（按行优先，`trench_code` 打包的 6 个方向数值）。发送方：视野外为 `TRENCH_UNKNOWN`；
    /// 接收方解码后是记忆中的最新情况（没见过的格子为 0）。
    #[serde(default)]
    pub trench: Vec<u64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UnitView {
    pub id: String,
    pub faction: Faction,
    pub kind: UnitKind,
    pub pos: Axial,
    pub strength: f64,
    #[serde(default)]
    pub path: Vec<Axial>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bombard_target: Option<Axial>,
    #[serde(default)]
    pub move_progress: i32,
    /// 战壕等级（0..=3）。
    #[serde(default)]
    pub entrench: i32,
    /// 已展开（停满 DEPLOY_TICKS 回合）。
    #[serde(default)]
    pub deployed: bool,
    /// 组织度（0..=兵种上限，步兵 20、炮兵 10）；旧录像没有这个字段，按满算。
    #[serde(default = "full_org")]
    pub org: f64,
    /// 组织度归零、溃退中（引擎接管，不听指挥）。
    #[serde(default)]
    pub routing: bool,
    /// 补给（运输队是车上的货）：己方和侦察距离内的敌军为 Some，侦察距离外的敌军为 None。
    #[serde(default)]
    pub supply: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct EventView {
    pub kind: String,
    pub at: Axial,
    pub from: Vec<Axial>,
    pub summary: String,
    pub destroyed: i32,
}

/// JSON 里缺 supply 时的默认值（看不到兵种，按步兵满值）。
fn full_supply() -> f64 {
    INFANTRY.max_supply
}

/// JSON 里缺 org 时的默认值（看不到兵种，按步兵满值）。
fn full_org() -> f64 {
    INFANTRY.max_morale
}

fn tpl_view(t: &UnitTemplate) -> TemplateView {
    TemplateView { max_strength: t.max_strength, attack: t.attack, defense: t.defense, range: t.range, speed: t.speed, max_supply: t.max_supply }
}

/// 生成发给 `you` 的局面（战争迷雾 + 隐藏敌方意图），与游戏本体发给指挥官的完全一致。
pub fn observe(w: &World, you: Faction, rejected: Vec<String>) -> Observation {
    Frame::from_world(w).to_observation(you, rejected)
}

/// 指挥官按局面在自己进程里还原的世界（只含看得见的部队）。
pub fn world_from_observation(obs: &Observation, terrain: &Arc<Terrain>, per_side: i32, seed: u64) -> World {
    let (cols, rows) = (terrain.cols, terrain.rows);
    let units: Vec<Unit> = obs
        .units
        .iter()
        .map(|v| Unit {
            id: v.id.clone(),
            name: v.id.clone(),
            faction: v.faction,
            kind: v.kind,
            pos: v.pos,
            strength: v.strength,
            morale: v.org,
            supply: v.supply.unwrap_or(tpl(v.kind).max_supply),
            path: v.path.clone(),
            bombard_target: v.bombard_target,
            move_progress: v.move_progress,
            move_required: if v.path.is_empty() { 0 } else { HEX_MOVE_COST },
            attack_penalty: 1.0,
            entrench: v.entrench,
            dug_ticks: v.entrench,
            still: if v.deployed { DEPLOY_TICKS } else { 0 },
        })
        .collect();
    let mut w = World::from_units(GameMode::Ext, cols, rows, obs.tick, per_side, units, seed ^ obs.tick as u64, seed.rotate_left(13));
    w.terrain = terrain.clone();
    w.routing = obs.units.iter().filter(|v| v.routing).map(|v| v.id.clone()).collect();
    if obs.trench.len() == w.tiles.len() {
        for (t, &code) in w.tiles.iter_mut().zip(&obs.trench) {
            if code != TRENCH_UNKNOWN {
                for d in 0..6 {
                    t.dug[d] = trench_code_value(code, d);
                }
            }
        }
    }
    w
}

/// `me` 一方在迷雾下看到的世界（评估工具用；与真实对局中指挥官看到的一致）。
pub fn fogged_world(w: &World, me: Faction, seed: u64) -> World {
    world_from_observation(&observe(w, me, Vec::new()), &w.terrain, w.per_side, seed)
}

/// 战役图上隔着江海、陆路走不到的敌军不交给 AI 当目标（不然会隔江对峙一整天）；
/// 离我方 2 格以内、能互相直射的照样算。只用公开的地图和已经看得见的敌军。
fn ignore_unreachable(local: &mut World, me: Faction) {
    if local.terrain.campaign.is_none() {
        return;
    }
    let mine: Vec<Axial> = local.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.pos).collect();
    let t = local.terrain.clone();
    let n = local.units.len();
    local.units.retain(|u| u.faction == me || mine.iter().any(|&p| t.connected(p, u.pos) || hex_distance(p, u.pos) <= 2));
    if local.units.len() != n {
        local.rebuild_occupancy();
    }
}

/// 战役的行军令（`Campaign::march`）：攻方没碰上敌人的部队沿路往目标城走。各家 AI 习惯先铺开战线再推进，
/// 在一边是江、一边是山的窄路上会堵在原地；附近看得见敌人以后仍由 AI 自己打。
fn march_on(local: &mut World, me: Faction, mut orders: Vec<Order>) -> Vec<Order> {
    let r = local.terrain.campaign.map_or(0, |c| c.march);
    if r == 0 || me != Faction::Blue {
        return orders;
    }
    let goal = local.terrain.hq(me.enemy());
    let foes: Vec<Axial> = local.units.iter().filter(|u| u.faction != me && u.strength > 0.0).map(|u| u.pos).collect();
    let go: Vec<usize> = (0..local.units.len())
        .filter(|&i| {
            let u = &local.units[i];
            u.faction == me && u.strength > 0.0 && is_combat(u.kind) && !local.is_routing(&u.id) && u.pos != goal && foes.iter().all(|&f| hex_distance(f, u.pos) > r)
        })
        .collect();
    for i in go {
        let (id, pos) = (local.units[i].id.clone(), local.units[i].pos);
        orders.retain(|o| o.unit != id);
        if local.units[i].path.last() != Some(&goal) {
            let path = local.find_route(pos, me, goal);
            if !path.is_empty() {
                orders.push(Order { unit: id, path: Some(path), ..Default::default() });
            }
        }
    }
    orders
}

/// 内置流派在迷雾下的出招：看得见敌军就按流派打；一个都看不见时，全军保持横向队形向敌方大本营推进，
/// 到达大本营所在列后再向大本营靠拢。（只是外面加的一层，流派本身的代码不变。）
pub fn plan_doctrine(local: &mut World, me: Faction, d: Doctrine) -> Vec<Order> {
    if local.units.iter().any(|u| u.faction != me && u.strength > 0.0) {
        return local.plan_ai_orders(me, d);
    }
    let hq = local.terrain.hq(me.enemy());
    let (hq_col, _) = axial_to_offset(hq);
    let mut orders = Vec::new();
    let mine: Vec<usize> = (0..local.units.len()).filter(|&i| local.units[i].faction == me && local.units[i].strength > 0.0).collect();
    for i in mine {
        let (pos, path_end) = (local.units[i].pos, local.units[i].path.last().copied());
        let (c, r) = axial_to_offset(pos);
        let goal = if (c - hq_col).abs() <= 1 { hq } else { offset_to_axial(hq_col, r) };
        if path_end == Some(goal) || pos == goal {
            continue;
        }
        let path = local.find_route(pos, me, goal);
        if !path.is_empty() {
            orders.push(Order { unit: local.units[i].id.clone(), path: Some(path), ..Default::default() });
        }
    }
    orders
}

// ---------------------------------------------------------------- 收发（指挥官侧与握手用）：protobuf，varint 长度前缀，见 wire.rs

pub(crate) struct Conn {
    pub(crate) reader: BufReader<TcpStream>,
    pub(crate) writer: TcpStream,
}

impl Conn {
    pub(crate) fn new(stream: TcpStream) -> io::Result<Conn> {
        stream.set_nodelay(true)?;
        let writer = stream.try_clone()?;
        Ok(Conn { reader: BufReader::new(stream), writer })
    }

    pub(crate) fn send_client(&mut self, msg: &ClientMsg) -> io::Result<()> {
        self.writer.write_all(&crate::wire::encode_client(msg))
    }

    /// 发一条不需要增量的服务器消息（welcome / end / 大厅消息）。
    pub(crate) fn send_server(&mut self, msg: &ServerMsg) -> io::Result<()> {
        self.writer.write_all(&crate::wire::ServerEncoder::new().encode(msg))
    }

    /// 不阻塞：把套接字里已经到达的数据全部读进缓冲，返回其中所有完整的消息。
    fn drain_frames(&mut self, buf: &mut Vec<u8>) -> io::Result<Vec<Vec<u8>>> {
        self.reader.get_ref().set_nonblocking(true)?;
        let mut eof = false;
        let mut failure = None;
        loop {
            let mut chunk = [0u8; 65536];
            match self.reader.read(&mut chunk) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        self.reader.get_ref().set_nonblocking(false)?;
        if let Some(e) = failure {
            return Err(e);
        }
        let mut frames = Vec::new();
        while let Some(f) = crate::wire::take_frame(buf)? {
            frames.push(f);
        }
        if eof && frames.is_empty() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "对方断开连接"));
        }
        Ok(frames)
    }

    /// 读一条消息（原始字节）；超过 `deadline` 返回 Ok(None)。读到一半的消息保留在缓冲里，下次继续读。
    pub(crate) fn recv_frame(&mut self, buf: &mut Vec<u8>, deadline: Instant) -> io::Result<Option<Vec<u8>>> {
        loop {
            if let Some(f) = crate::wire::take_frame(buf)? {
                return Ok(Some(f));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            self.reader.get_ref().set_read_timeout(Some((deadline - now).max(Duration::from_millis(1))))?;
            let mut chunk = [0u8; 65536];
            match self.reader.read(&mut chunk) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "对方断开连接")),
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }

    /// 读一条客户端消息；超时返回 Ok(None)，解析失败返回错误。
    pub(crate) fn recv_client(&mut self, buf: &mut Vec<u8>, deadline: Instant) -> io::Result<Option<ClientMsg>> {
        match self.recv_frame(buf, deadline)? {
            Some(f) => crate::wire::decode_client(&f).map(Some),
            None => Ok(None),
        }
    }
}

// ---------------------------------------------------------------- 游戏本体侧：每个连接一个读线程 + 一个写线程
//
// 游戏本体线程每回合只做“取命令 → 结算 → 生成局面数据”，JSON 的解析与序列化、网络收发全部在连接线程里，
// 因此本体每回合的耗时与指挥官发来多少命令、读得多快都无关。

/// 一回合的局面数据（不区分阵营）。写线程按各自阵营遮掉敌方意图后再序列化。
struct Frame {
    terrain: Arc<Terrain>,
    tick: i32,
    cols: i32,
    rows: i32,
    units: Vec<UnitView>,
    events: Vec<EventView>,
    trench: Vec<u64>,
}

impl Frame {
    fn from_world(w: &World) -> Frame {
        Frame {
            terrain: w.terrain.clone(),
            trench: w.tiles.iter().map(|t| trench_code(&t.dug)).collect(),
            tick: w.tick,
            cols: w.cols,
            rows: w.rows,
            units: w
                .units
                .iter()
                .filter(|u| u.strength > 0.0)
                .map(|u| UnitView {
                    id: u.id.clone(),
                    faction: u.faction,
                    kind: u.kind,
                    pos: u.pos,
                    strength: u.strength,
                    path: u.path.clone(),
                    bombard_target: u.bombard_target,
                    move_progress: u.move_progress,
                    entrench: u.entrench,
                    deployed: u.deployed(),
                    org: u.morale,
                    routing: w.is_routing(&u.id),
                    supply: Some(u.supply),
                })
                .collect(),
            events: w
                .events
                .iter()
                .map(|e| EventView { kind: e.kind.to_string(), at: e.at, from: e.from.clone(), summary: e.summary.clone(), destroyed: e.destroyed })
                .collect(),
        }
    }

    /// 发给 `you` 的局面（战争迷雾）：只含己方任一单位视野内的敌军，且隐藏其路线、炮击目标与行军进度；
    /// 交战事件只保留发生在视野内的，射击来源只保留视野内的位置（被视野外的炮击中时，知道挨打但看不到炮位）。
    fn to_observation(&self, you: Faction, rejected: Vec<String>) -> Observation {
        let seen = self.terrain.seen_mask(self.units.iter().filter(|u| u.faction == you).map(|u| u.pos), vision_range(self.tick));
        let visible = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            c >= 0 && r >= 0 && c < self.cols && r < self.rows && seen[(r * self.cols + c) as usize]
        };
        let trench = self.trench.iter().enumerate().map(|(i, &c)| if seen.get(i).copied().unwrap_or(false) { c } else { TRENCH_UNKNOWN }).collect();
        let scout = vision_mask(self.cols, self.rows, self.units.iter().filter(|u| u.faction == you).map(|u| u.pos), SUPPLY_SCOUT_RANGE);
        let scouted_at = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            c >= 0 && r >= 0 && c < self.cols && r < self.rows && scout[(r * self.cols + c) as usize]
        };
        Observation {
            trench,
            tick: self.tick,
            you,
            units: self
                .units
                .iter()
                .filter(|u| u.faction == you || visible(u.pos))
                .map(|u| {
                    if u.faction == you {
                        u.clone()
                    } else {
                        // 敌军补给只在侦察距离内看得到
                        UnitView { path: Vec::new(), bombard_target: None, move_progress: 0, supply: if scouted_at(u.pos) { u.supply } else { None }, ..u.clone() }
                    }
                })
                .collect(),
            events: self
                .events
                .iter()
                .filter(|e| visible(e.at))
                .map(|e| EventView { from: e.from.iter().copied().filter(|&f| visible(f)).collect(), ..e.clone() })
                .collect(),
            rejected,
        }
    }
}

/// 写线程的信箱：必达消息（welcome / end）按序发送；局面只保留最新一份，旧的未发出就被替换。
enum Latest {
    /// 指挥官的局面（按阵营遮掉敌方意图）+ 被拒绝的命令说明
    Obs(Arc<Frame>, Vec<String>),
    /// 观众的完整局面，在写线程里序列化
    Watch(Arc<WatchFrame>),
}

struct Outbox {
    must: VecDeque<ServerMsg>,
    latest: Option<Latest>,
    closed: bool,
    skipped: usize,
}

pub struct Remote {
    inbox: mpsc::Receiver<ClientMsg>,
    out: Arc<(Mutex<Outbox>, Condvar)>,
    alive: Arc<AtomicBool>,
    stream: TcpStream,
    threads: Vec<JoinHandle<()>>,
}

impl Remote {
    pub(crate) fn spawn(conn: Conn, leftover: Vec<u8>, side: Faction) -> io::Result<Remote> {
        let stream = conn.writer.try_clone()?;
        let alive = Arc::new(AtomicBool::new(true));
        let (tx, inbox) = mpsc::channel::<ClientMsg>();
        let out = Arc::new((Mutex::new(Outbox { must: VecDeque::new(), latest: None, closed: false, skipped: 0 }), Condvar::new()));

        // 读线程：逐条解析命令，放进队列
        let mut reader = conn.reader;
        let alive_r = alive.clone();
        let reader_t = std::thread::spawn(move || {
            let mut pending = leftover;
            let mut chunk = vec![0u8; 65536];
            'outer: loop {
                loop {
                    match crate::wire::take_frame(&mut pending) {
                        Ok(Some(f)) => match crate::wire::decode_client(&f) {
                            Ok(m) => {
                                if tx.send(m).is_err() {
                                    break 'outer;
                                }
                            }
                            Err(e) => eprintln!("[arena] {e}"),
                        },
                        Ok(None) => break,
                        Err(e) => {
                            eprintln!("[arena] {e}，断开连接");
                            break 'outer;
                        }
                    }
                }
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => pending.extend_from_slice(&chunk[..n]),
                }
            }
            alive_r.store(false, Ordering::Relaxed);
        });

        // 写线程：序列化并发送；对方读得慢只会让这里阻塞，不影响游戏本体
        let mut writer = conn.writer;
        let out_w = out.clone();
        let alive_w = alive.clone();
        let writer_t = std::thread::spawn(move || {
            // 每条连接一个编码器：局面与画面相对上次实际发出去的内容做增量
            let mut enc = crate::wire::ServerEncoder::new();
            loop {
                let job = {
                    let (lock, cv) = &*out_w;
                    let mut ob = lock.lock().unwrap();
                    while ob.must.is_empty() && ob.latest.is_none() && !ob.closed {
                        ob = cv.wait(ob).unwrap();
                    }
                    if let Some(msg) = ob.must.pop_front() {
                        drop(ob);
                        Some(enc.encode(&msg))
                    } else if let Some(latest) = ob.latest.take() {
                        drop(ob);
                        Some(match latest {
                            Latest::Obs(frame, rejected) => enc.encode_observe(&frame.to_observation(side, rejected)),
                            Latest::Watch(wf) => enc.encode_frame(&wf),
                        })
                    } else {
                        None // closed 且已发完
                    }
                };
                match job {
                    Some(bytes) => {
                        if writer.write_all(&bytes).is_err() {
                            alive_w.store(false, Ordering::Relaxed);
                            break;
                        }
                    }
                    None => break,
                }
            }
        });
        Ok(Remote { inbox, out, alive, stream, threads: vec![reader_t, writer_t] })
    }

    /// 必达消息（welcome / end 等），按顺序发送。
    pub(crate) fn send_must(&self, msg: &ServerMsg) {
        let (lock, cv) = &*self.out;
        lock.lock().unwrap().must.push_back(msg.clone());
        cv.notify_one();
    }

    /// 投递本回合局面。上一份还没发出就被替换（计为跳过），其中的 rejected 合并到新的一份里，不会丢。
    fn post_observe(&self, frame: Arc<Frame>, mut rejected: Vec<String>) {
        let (lock, cv) = &*self.out;
        let mut ob = lock.lock().unwrap();
        if let Some(old) = ob.latest.take() {
            ob.skipped += 1;
            if let Latest::Obs(_, mut old) = old {
                old.append(&mut rejected);
                rejected = old;
            }
        }
        ob.latest = Some(Latest::Obs(frame, rejected));
        cv.notify_one();
    }

    /// 投递给观众的完整局面（只保留最新一份）。
    pub(crate) fn post_watch(&self, frame: Arc<WatchFrame>) {
        let (lock, cv) = &*self.out;
        let mut ob = lock.lock().unwrap();
        if ob.latest.replace(Latest::Watch(frame)).is_some() {
            ob.skipped += 1;
        }
        cv.notify_one();
    }

    pub(crate) fn drain(&self) -> Vec<ClientMsg> {
        self.inbox.try_iter().collect()
    }

    fn skipped(&self) -> usize {
        self.out.0.lock().unwrap().skipped
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// 送完已排队的必达消息后关闭连接、回收线程。
    pub(crate) fn close(mut self) {
        {
            let (lock, cv) = &*self.out;
            let mut ob = lock.lock().unwrap();
            ob.latest = None;
            ob.closed = true;
            cv.notify_one();
        }
        let threads = std::mem::take(&mut self.threads);
        let mut it = threads.into_iter();
        let reader_t = it.next();
        if let Some(w) = it.next() {
            let _ = w.join(); // 写线程把 end 发完后退出
        }
        let _ = self.stream.shutdown(Shutdown::Both); // 唤醒读线程
        if let Some(r) = reader_t {
            let _ = r.join();
        }
    }
}

// ---------------------------------------------------------------- 游戏本体

#[derive(Clone, Debug)]
pub struct MatchConfig {
    pub units_per_side: i32,
    pub max_ticks: i32,
    /// 每回合的固定间隔：游戏本体按这个节奏实时推进，不等任何一方。
    pub tick_ms: u64,
    /// 等待两名指挥官连入的时限。
    pub connect_timeout: Duration,
    pub seed: Option<(u64, u64)>,
    /// 给了就把整局录成复盘文件（旁边再生成一份 Markdown 战报）。
    pub replay: Option<std::path::PathBuf>,
    /// 用随机起伏的地图（测试 AI 用；默认平地）。
    pub hills: bool,
    /// 打战役（按编制和时间表开局，忽略 units_per_side；上限是战役的期限）。
    pub campaign: Option<&'static crate::campaign::Campaign>,
}

impl Default for MatchConfig {
    fn default() -> Self {
        MatchConfig { units_per_side: DEFAULT_UNITS_PER_SIDE, max_ticks: MATCH_MAX_TICKS, tick_ms: 100, connect_timeout: Duration::from_secs(60), seed: None, replay: None, hills: false, campaign: None }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SideStats {
    pub name: String,
    pub orders: usize,
    pub rejected: usize,
    /// 发给引擎接管的单位（溃退中的连、运输队）、被拒收的命令数。不算进 `rejected`：旧 AI 不认得这两样，是正常现象。
    pub engine_rejected: usize,
    /// 这一回合没有送到任何命令的回合数。
    pub idle_rounds: usize,
    /// 收到的命令批次数、命令生效时比它依据的局面晚了几回合（合计 / 最大）。
    pub batches: usize,
    pub lag_sum: i64,
    pub lag_max: i32,
    /// 因对方还没读完上一份而被替换掉、没发出去的局面数。
    pub skipped_observations: usize,
    /// 指挥官自报的计算时间（微秒）：最近一批、合计、批次数、最慢；最近一批命令晚到的回合数。
    pub think_last_us: u32,
    pub think_sum_us: u64,
    pub think_n: u64,
    pub think_max_us: u32,
    pub lag_last: i32,
}

impl SideStats {
    pub fn lag_avg(&self) -> f64 {
        if self.batches == 0 { 0.0 } else { self.lag_sum as f64 / self.batches as f64 }
    }

    pub fn ai_clock(&self) -> AiClock {
        AiClock {
            last_ms: self.think_last_us as f64 / 1000.0,
            avg_ms: if self.think_n == 0 { 0.0 } else { self.think_sum_us as f64 / self.think_n as f64 / 1000.0 },
            max_ms: self.think_max_us as f64 / 1000.0,
            lag: self.lag_last,
            reported: self.think_n > 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MatchSummary {
    pub tick: i32,
    pub winner: Option<Faction>,
    pub reason: String,
    pub blue: SideStats,
    pub red: SideStats,
    pub blue_left: usize,
    pub red_left: usize,
    pub timing: RoundTiming,
}

/// 一方的指挥者：经 TCP 连入的指挥官进程。
struct SideSlot {
    remote: Option<Remote>,
    stats: SideStats,
    child: Option<Child>,
    rejected: Vec<String>,
}

/// 游戏本体每回合各阶段的累计耗时（纳秒）。
#[derive(Clone, Debug, Default)]
pub struct RoundTiming {
    pub rounds: u64,
    /// 从队列取出已解析好的命令
    pub collect_ns: u128,
    /// 执行命令
    pub apply_ns: u128,
    /// 纯结算：推进一回合
    pub advance_ns: u128,
    /// 生成局面数据并投递给写线程
    pub publish_ns: u128,
    /// 每回合游戏本体自身耗时，用于看分位数与最坏情况。
    pub engine_ns: Vec<u64>,
}

impl RoundTiming {
    /// 本体每回合耗时的分位数（毫秒）：(中位数, P95, P99, 最大)。
    pub fn engine_percentiles_ms(&self) -> (f64, f64, f64, f64) {
        if self.engine_ns.is_empty() {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let mut v = self.engine_ns.clone();
        v.sort_unstable();
        let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize] as f64 / 1e6;
        (at(0.5), at(0.95), at(0.99), *v.last().unwrap() as f64 / 1e6)
    }
}

/// 一场实时推进的对战：每次 `round()` = 取已送到的命令 → 执行 → 推进一回合 → 投递新局面。
/// 不等任何一方：命令晚了就晚几回合生效，AI 慢是 AI 自己的问题。
/// 命令行 `run_match` 按固定间隔调用 `round()`；主机模式（`host::run_host`）按观众设定的倍速 / 单步调用。
pub struct Session {
    pub world: World,
    /// 命令行与主机模式自己监听端口、接指挥官；对战服务器统一接入后用 `seat` 放进来，这里为 None。
    listener: Option<TcpListener>,
    sides: [SideSlot; 2],
    pub tick_ms: u64,
    pub max_ticks: i32,
    ended: bool,
    started: bool,
    pub timing: RoundTiming,
    /// 非正常结束的原因（房主关房、断线、长时间没动静等）；结束消息里用它代替“达到回合上限”。
    pub(crate) note: Option<String>,
}

fn side_idx(f: Faction) -> usize {
    if f == Faction::Blue { 0 } else { 1 }
}

impl Session {
    /// `world` 会被设为外部指挥（引擎内不跑 AI）。
    pub fn new(mut world: World, listener: TcpListener, tick_ms: u64, max_ticks: i32) -> Session {
        world.ai_external = true;
        let empty = || SideSlot { remote: None, stats: SideStats::default(), child: None, rejected: Vec::new() };
        Session { world, listener: Some(listener), sides: [empty(), empty()], tick_ms, max_ticks, ended: false, started: false, timing: RoundTiming::default(), note: None }
    }

    /// 不自带监听端口的对局（对战服务器用）：指挥官由调用方接入后通过 `seat` 放进来。
    pub(crate) fn detached(mut world: World, tick_ms: u64, max_ticks: i32) -> Session {
        world.ai_external = true;
        let empty = || SideSlot { remote: None, stats: SideStats::default(), child: None, rejected: Vec::new() };
        Session { world, listener: None, sides: [empty(), empty()], tick_ms, max_ticks, ended: false, started: false, timing: RoundTiming::default(), note: None }
    }

    pub fn addr(&self) -> String {
        self.listener.as_ref().and_then(|l| l.local_addr().ok()).map(|a| a.to_string()).unwrap_or_default()
    }

    fn rules(&self) -> Rules {
        Rules {
            hex_move_cost: HEX_MOVE_COST,
            infantry: tpl_view(&INFANTRY),
            artillery: tpl_view(&ARTILLERY),
            cavalry: Some(tpl_view(&CAVALRY)),
            transport: Some(tpl_view(&TRANSPORT)),
            max_ticks: self.max_ticks,
            tick_ms: self.tick_ms,
            vision_range: VISION_RANGE,
            night_vision_range: NIGHT_VISION_RANGE,
            night_start_hour: NIGHT_START_HOUR,
            night_end_hour: NIGHT_END_HOUR,
            spotted_fire_factor: SPOTTED_FIRE_FACTOR,
            climb_cost: crate::terrain::CLIMB_COST,
            cliff_steps: crate::terrain::CLIFF_STEPS,
            uphill_penalty: crate::terrain::UPHILL_PENALTY,
            uphill_penalty_max: crate::terrain::UPHILL_PENALTY_MAX,
            hq_blue: self.world.terrain.hq(Faction::Blue),
            hq_red: self.world.terrain.hq(Faction::Red),
            entrench_levels: Vec::new(),
            entrench_max: ENTRENCH_MAX,
            entrench_reduction: ENTRENCH_REDUCTION,
            entrench_reduction_fire: ENTRENCH_REDUCTION_FIRE,
            entrench_reduction_art: ENTRENCH_REDUCTION_ART,
            bombard_dig_loss: BOMBARD_DIG_LOSS,
        }
    }

    /// 等一个指挥官连入并发来 hello；返回连接、hello 之后已读到的数据、名字与它要求的阵营。
    fn accept_one(&self, timeout: Duration) -> io::Result<(Conn, Vec<u8>, String, Option<Faction>)> {
        let deadline = Instant::now() + timeout;
        let listener = self.listener.as_ref().ok_or_else(|| io::Error::other("这个对局没有自己的监听端口"))?;
        listener.set_nonblocking(true)?;
        loop {
            if Instant::now() >= deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "等待指挥官连入超时"));
            }
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    let mut conn = Conn::new(stream)?;
                    let mut buf = Vec::new();
                    let msg = conn.recv_client(&mut buf, Instant::now() + Duration::from_secs(10)).ok().flatten();
                    conn.reader.get_ref().set_read_timeout(None)?;
                    match msg {
                        Some(ClientMsg::Hello { name, side, .. }) => return Ok((conn, buf, name, side)),
                        Some(ClientMsg::Watch { .. }) => eprintln!("[arena] 观众请连接主机模式（p571-match --host）的端口，已忽略"),
                        _ => eprintln!("[arena] 一个连接没有按协议发送 hello，已忽略"),
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => return Err(e),
            }
        }
    }

    /// 把一个已连入的指挥官放到 `side`：起读写线程、发 welcome；对局已开始则立刻补发当前局面。
    pub(crate) fn seat(&mut self, side: Faction, conn: Conn, leftover: Vec<u8>, name: String, opponent: String) -> io::Result<()> {
        let remote = Remote::spawn(conn, leftover, side)?;
        remote.send_must(&ServerMsg::Welcome {
            protocol: PROTOCOL_VERSION,
            side,
            opponent,
            cols: self.world.cols,
            rows: self.world.rows,
            units_per_side: self.world.per_side,
            rules: self.rules(),
            heights: self.world.terrain.heights().to_vec(),
            ground: self.world.terrain.ground_map().to_vec(),
            campaign: self.world.terrain.campaign_id().to_string(),
        });
        if self.started {
            remote.post_observe(Arc::new(Frame::from_world(&self.world)), Vec::new());
        }
        let slot = &mut self.sides[side_idx(side)];
        if let Some(old) = slot.remote.take() {
            old.close();
        }
        slot.remote = Some(remote);
        slot.stats.name = name;
        Ok(())
    }

    fn drop_side(&mut self, i: usize) {
        if let Some(old) = self.sides[i].remote.take() {
            old.close();
        }
        if let Some(mut c) = self.sides[i].child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// 启动一个指挥官进程（`sh -c cmd`，带 P571_ADDR / P571_SIDE），等它连入后坐到 `side`。
    /// 若该方已有指挥官，先关掉旧的（用于对局中途更换流派）。
    pub fn launch(&mut self, side: Faction, cmd: &str, timeout: Duration) -> io::Result<String> {
        let i = side_idx(side);
        self.drop_side(i);
        let side_s = if side == Faction::Blue { "blue" } else { "red" };
        let child = Command::new("sh").arg("-c").arg(cmd).env("P571_ADDR", self.addr()).env("P571_SIDE", side_s).spawn()?;
        let pid = child.id();
        self.sides[i].child = Some(child);
        let (conn, buf, name, _) = self.accept_one(timeout)?;
        let opponent = self.sides[1 - i].stats.name.clone();
        self.seat(side, conn, buf, name.clone(), opponent)?;
        Ok(format!("{name}（进程 {pid}）"))
    }

    /// 启动一个自带 AI 指挥官进程（与本程序同目录的 `p571-bot`）指挥 `side`。`ai` 为 `all_builtin_ais()` 里的 ID。
    pub fn launch_builtin(&mut self, side: Faction, ai: &str) -> io::Result<String> {
        let bot = bot_path()?;
        let name = builtin_ai_name(ai).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("未知 AI {ai}")))?;
        let cmd = format!("'{}' --doctrine {} --name '自带AI·{}'", bot.display(), ai, name);
        self.launch(side, &cmd, Duration::from_secs(10))
    }

    /// 生成观众看到的完整局面。
    pub fn watch_frame(&self) -> WatchFrame {
        let w = &self.world;
        WatchFrame {
            tick: w.tick,
            cols: w.cols,
            rows: w.rows,
            per_side: w.per_side,
            title: w.scenario_title.clone(),
            blue_name: self.side_name(Faction::Blue).to_string(),
            red_name: self.side_name(Faction::Red).to_string(),
            winner: w.winner,
            win_reason: if w.winner.is_some() || self.is_over() { self.reason() } else { String::new() },
            blue_lost: w.blue_lost,
            red_destroyed: w.red_destroyed,
            units: w
                .units
                .iter()
                .filter(|u| u.strength > 0.0)
                .map(|u| WatchUnit {
                    id: u.id.clone(),
                    name: u.name.clone(),
                    faction: u.faction,
                    kind: u.kind,
                    pos: u.pos,
                    strength: u.strength,
                    next: u.path.first().copied(),
                    path_len: u.path.len(),
                    bombard_target: u.bombard_target,
                    move_progress: u.move_progress,
                    entrench: u.entrench,
                    deployed: u.deployed(),
                    org: u.morale,
                    routing: w.is_routing(&u.id),
                    supply: u.supply,
                })
                .collect(),
            tile_ctrl: w.tiles.iter().map(|t| if t.controller == Faction::Blue { 'b' } else { 'r' }).collect(),
            tile_trench: w.tiles.iter().map(|t| trench_code(&t.dug)).collect(),
            events: w.events.iter().map(|e| EventView { kind: e.kind.to_string(), at: e.at, from: e.from.clone(), summary: e.summary.clone(), destroyed: e.destroyed }).collect(),
            logs: w.logs.iter().take(40).cloned().collect(),
            engine_ms: self.timing.engine_ns.last().map(|&n| n as f64 / 1e6).unwrap_or(0.0),
            tick_ms: self.tick_ms,
            hq_blue: w.terrain.hq(Faction::Blue),
            hq_red: w.terrain.hq(Faction::Red),
            vision_range: w.vision(),
            terrain: Some(w.terrain.clone()),
            ai: [self.sides[0].stats.ai_clock(), self.sides[1].stats.ai_clock()],
            ..Default::default()
        }
    }

    /// 当前指挥 `side` 的指挥官名字。
    pub fn side_name(&self, side: Faction) -> &str {
        &self.sides[side_idx(side)].stats.name
    }

    /// 双方累计送到的命令批次数（判断有没有人在下命令）。
    pub(crate) fn batches_total(&self) -> usize {
        self.sides.iter().map(|s| s.stats.batches).sum()
    }

    /// 断开两边指挥官（先送完已排队的消息，如结束消息）。
    pub(crate) fn release_sides(&mut self) {
        for i in 0..2 {
            self.drop_side(i);
        }
    }

    /// 是否已经发出第一份局面（开局）。
    pub fn started(&self) -> bool {
        self.started
    }

    pub fn is_over(&self) -> bool {
        self.world.winner.is_some() || self.world.tick >= self.max_ticks
    }

    fn publish(&mut self) {
        let frame = Arc::new(Frame::from_world(&self.world));
        for slot in self.sides.iter_mut() {
            if let Some(r) = slot.remote.as_ref() {
                r.post_observe(frame.clone(), std::mem::take(&mut slot.rejected));
            }
        }
    }

    /// 发出第一份局面，让指挥官提前开始思考。
    pub fn start(&mut self) {
        if !self.started {
            self.started = true;
            self.publish();
        }
    }

    /// 推进一回合：取出已送到的全部命令（按到达顺序，后到的覆盖先到的）→ 执行 → 推进 → 投递新局面。
    pub fn round(&mut self) {
        if self.is_over() {
            self.finish();
            return;
        }
        self.start();
        let sides = [Faction::Blue, Faction::Red];
        let t0 = Instant::now();
        let mut batches: [Vec<(i32, Vec<Order>, u32)>; 2] = [Vec::new(), Vec::new()];
        for k in 0..2 {
            if let Some(r) = self.sides[k].remote.as_ref() {
                for m in r.drain() {
                    if let ClientMsg::Orders { tick, orders, think_us } = m {
                        batches[k].push((tick, orders, think_us));
                    }
                }
                if batches[k].is_empty() {
                    self.sides[k].stats.idle_rounds += 1;
                }
            }
        }
        let t1 = Instant::now();
        for k in 0..2 {
            for (tick, orders, think_us) in std::mem::take(&mut batches[k]) {
                let lag = (self.world.tick - tick).max(0);
                let rej = self.world.apply_orders(sides[k], &orders);
                let slot = &mut self.sides[k];
                slot.stats.lag_last = lag;
                if think_us > 0 {
                    slot.stats.think_last_us = think_us;
                    slot.stats.think_sum_us += think_us as u64;
                    slot.stats.think_n += 1;
                    slot.stats.think_max_us = slot.stats.think_max_us.max(think_us);
                }
                slot.stats.batches += 1;
                slot.stats.lag_sum += lag as i64;
                slot.stats.lag_max = slot.stats.lag_max.max(lag);
                slot.stats.orders += orders.len();
                let routed = rej.iter().filter(|r| r.contains("溃退中") || r.contains("运输队由引擎调度")).count();
                slot.stats.engine_rejected += routed;
                slot.stats.rejected += rej.len() - routed;
                slot.rejected.extend(rej);
            }
        }
        let t2 = Instant::now();
        self.world.advance();
        let t3 = Instant::now();
        if self.is_over() {
            self.finish();
        } else {
            self.publish();
        }
        let t4 = Instant::now();
        let tm = &mut self.timing;
        tm.rounds += 1;
        tm.collect_ns += (t1 - t0).as_nanos();
        tm.apply_ns += (t2 - t1).as_nanos();
        tm.advance_ns += (t3 - t2).as_nanos();
        tm.publish_ns += (t4 - t3).as_nanos();
        tm.engine_ns.push((t4 - t0).as_nanos() as u64);
    }

    fn reason(&self) -> String {
        if let Some(n) = &self.note {
            return n.clone();
        }
        if self.world.winner.is_some() {
            self.world.win_reason.clone()
        } else {
            limit_reason(self.max_ticks)
        }
    }

    pub(crate) fn finish(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        let msg = ServerMsg::End { tick: self.world.tick, winner: self.world.winner, reason: self.reason() };
        for slot in self.sides.iter() {
            if let Some(r) = slot.remote.as_ref() {
                r.send_must(&msg);
            }
        }
    }

    pub fn summary(&self) -> MatchSummary {
        let stats = |k: usize| {
            let mut st = self.sides[k].stats.clone();
            if let Some(r) = self.sides[k].remote.as_ref() {
                st.skipped_observations = r.skipped();
            }
            st
        };
        MatchSummary {
            tick: self.world.tick,
            winner: self.world.winner,
            reason: self.reason(),
            blue: stats(0),
            red: stats(1),
            blue_left: self.world.units.iter().filter(|u| u.faction == Faction::Blue && is_combat(u.kind)).count(),
            red_left: self.world.units.iter().filter(|u| u.faction == Faction::Red && is_combat(u.kind)).count(),
            timing: self.timing.clone(),
        }
    }

    /// 某一方的连接是否还在。
    pub fn side_connected(&self, side: Faction) -> bool {
        self.sides[side_idx(side)].remote.as_ref().map(|r| r.is_alive()).unwrap_or(false)
    }

    /// 等待自己启动的指挥官进程退出（命令行用，避免留下僵尸进程）。
    pub fn wait_children(&mut self) {
        for slot in self.sides.iter_mut() {
            if let Some(r) = slot.remote.take() {
                r.close();
            }
            if let Some(mut c) = slot.child.take() {
                let _ = c.wait();
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.finish();
        for i in 0..2 {
            self.drop_side(i);
        }
    }
}

/// 自带 AI 指挥官程序 `p571-bot` 的路径：与当前可执行文件同目录。
pub fn bot_path() -> io::Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    let p = exe.with_file_name(if cfg!(windows) { "p571-bot.exe" } else { "p571-bot" });
    if p.exists() {
        Ok(p)
    } else {
        Err(io::Error::new(io::ErrorKind::NotFound, format!("找不到指挥官程序 {}，请先在 rust/ 下运行 cargo build --release", p.display())))
    }
}

/// 命令行对战：等两名指挥官连入（尊重各自要求的阵营，冲突时按连入顺序补位）→ 按 `tick_ms` 实时推进到结束。
pub fn run_match(listener: TcpListener, cfg: &MatchConfig) -> io::Result<MatchSummary> {
    let (s1, s2) = cfg.seed.unwrap_or_else(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(571);
        (t, t.rotate_left(17) ^ 0x571)
    });
    let mut world = match cfg.campaign {
        Some(c) => World::new_campaign(c, s1, s2),
        None => World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, cfg.units_per_side, s1, s2),
    };
    world.mode = GameMode::Ext;
    if cfg.hills {
        world.raise_hills(s1);
    }
    let mut sess = Session::new(world, listener, cfg.tick_ms, cfg.campaign.map_or(cfg.max_ticks, |c| c.deadline));

    let deadline = Instant::now() + cfg.connect_timeout;
    let first = sess.accept_one(deadline.saturating_duration_since(Instant::now()))?;
    let second = sess.accept_one(deadline.saturating_duration_since(Instant::now()))?;
    let first_blue = match (first.3, second.3) {
        (Some(Faction::Red), _) => false,
        (f, Some(Faction::Blue)) if f != Some(Faction::Blue) => false,
        _ => true,
    };
    let (b, r) = if first_blue { (first, second) } else { (second, first) };
    let (bname, rname) = (b.2.clone(), r.2.clone());
    sess.seat(Faction::Blue, b.0, b.1, bname.clone(), rname.clone())?;
    sess.seat(Faction::Red, r.0, r.1, rname, bname)?;

    sess.start();
    let interval = Duration::from_millis(cfg.tick_ms);
    let mut next = Instant::now() + interval;
    // 录复盘：每回合按观众看到的画面编码一帧（和桌面客户端“导出复盘”的格式一样）
    let mut tape = cfg.replay.as_ref().map(|_| (crate::wire::ServerEncoder::new(), crate::replay::Tape::default()));
    let mut record = |sess: &Session| {
        if let Some((enc, t)) = tape.as_mut() {
            let f = sess.watch_frame();
            let mut bytes = enc.encode_frame(&f);
            if let Ok(Some(body)) = crate::wire::take_frame(&mut bytes) {
                t.push(body, f.tick);
            }
        }
    };
    record(&sess);
    while !sess.is_over() {
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        }
        next += interval;
        sess.round();
        record(&sess);
    }
    sess.finish();
    record(&sess);
    if let (Some(path), Some((_, t))) = (cfg.replay.as_ref(), tape.as_ref()) {
        crate::replay::save(&t.bodies, t.start, path)?;
    }
    let summary = sess.summary();
    sess.wait_children();
    Ok(summary)
}

// ---------------------------------------------------------------- 自带 AI 指挥官

#[derive(Clone, Debug)]
pub struct BotSummary {
    pub side: Faction,
    pub ticks: i32,
    pub winner: Option<Faction>,
    pub reason: String,
    pub orders_sent: usize,
}

/// 自带 AI 的“大脑”：内置四个流派之一，或独立实现的新 AI。
pub enum Brain {
    Doctrine(Doctrine),
    Encircle(crate::ai::encircle::Encircle),
    Recon(Box<crate::ai::recon::Recon>),
    AiClaude(Box<crate::ai::claude::Ai>),
    AiGpt(Box<crate::ai::gpt::Ai>),
    AiGemini(Box<crate::ai::gemini::Ai>),
    AiHermes(Box<crate::ai::hermes::Ai>),
    AiZhihuilian(Box<crate::ai::zhihuilian::Ai>),
    AiPaotai(Box<crate::ai::paotai::Ai>),
    /// 战役专用
    AiShoucheng(Box<crate::ai::shoucheng::Ai>),
    AiJiewei(Box<crate::ai::jiewei::Ai>),
    AiWeijian(Box<crate::ai::weijian::Ai>),
    /// 上面某个 AI，骑兵交给公共骑兵队指挥（见 ai/cavalry.rs）
    WithCavalry(Box<Brain>, crate::ai::cavalry::Corps),
}

impl Brain {
    /// 按 `local`（指挥官在迷雾下还原的局面）为 `me` 出招。
    pub fn plan(&mut self, local: &mut World, me: Faction) -> Vec<Order> {
        ignore_unreachable(local, me);
        let orders = self.think(local, me);
        march_on(local, me, orders)
    }

    fn think(&mut self, local: &mut World, me: Faction) -> Vec<Order> {
        match self {
            Brain::Doctrine(d) => plan_doctrine(local, me, *d),
            Brain::Encircle(e) => e.plan(local, me),
            Brain::Recon(r) => r.plan(local, me),
            Brain::AiClaude(a) => a.plan(local, me),
            Brain::AiGpt(a) => a.plan(local, me),
            Brain::AiGemini(a) => a.plan(local, me),
            Brain::AiHermes(a) => a.plan(local, me),
            Brain::AiZhihuilian(a) => a.plan(local, me),
            Brain::AiPaotai(a) => a.plan(local, me),
            Brain::AiShoucheng(a) => a.plan(local, me),
            Brain::AiJiewei(a) => a.plan(local, me),
            Brain::AiWeijian(a) => a.plan(local, me),
            Brain::WithCavalry(b, corps) => {
                let orders = b.think(local, me);
                corps.take_over(local, me, orders)
            }
        }
    }

    /// 这个 AI 当前的指挥链（树形文本，每行一个编队，两个空格一层，格式同 `<复盘>.chain.txt`）。
    /// 没有编制的 AI 返回 None。`local` 是它自己那一方的迷雾局面（与 plan 收到的一致）。
    pub fn chain(&self, local: &World) -> Option<String> {
        match self {
            Brain::AiZhihuilian(a) => Some(a.chain_report(local)),
            _ => None,
        }
    }
}

impl From<Doctrine> for Brain {
    fn from(d: Doctrine) -> Brain {
        Brain::Doctrine(d)
    }
}

/// 全部自带 AI（ID, 名称）：合围歼灭、侦察集中、内置四个流派、擂台选手。界面下拉框和命令行 `--doctrine` 都用这一份。
pub fn all_builtin_ais() -> Vec<(&'static str, &'static str)> {
    let mut v = Vec::new();
    v.push((crate::ai::encircle::ID, crate::ai::encircle::NAME));
    v.push((crate::ai::recon::ID, crate::ai::recon::NAME));
    v.push((crate::ai::claude::ID, crate::ai::claude::NAME));
    v.push((crate::ai::gpt::ID, crate::ai::gpt::NAME));
    v.push((crate::ai::gemini::ID, crate::ai::gemini::NAME));
    v.push((crate::ai::hermes::ID, crate::ai::hermes::NAME));
    v.push((crate::ai::zhihuilian::ID, crate::ai::zhihuilian::NAME));
    v.push((crate::ai::paotai::ID, crate::ai::paotai::NAME));
    v.extend(Doctrine::ALL.iter().map(|d| (d.id(), d.name())));
    v
}

/// 按 ID 取自带 AI 的大脑；未知 ID 返回 None。
pub fn brain_by_id(id: &str) -> Option<Brain> {
    let id = crate::ai::canonical_id(id);
    let brain = bare_brain(id)?;
    if crate::ai::cavalry::USERS.contains(&id) {
        return Some(Brain::WithCavalry(Box::new(brain), Default::default()));
    }
    Some(brain)
}

/// 不带骑兵队的 AI 本体。
fn bare_brain(id: &str) -> Option<Brain> {
    if id == crate::ai::encircle::ID {
        return Some(Brain::Encircle(crate::ai::encircle::Encircle::new()));
    }
    if id == crate::ai::recon::ID {
        return Some(Brain::Recon(Box::new(crate::ai::recon::Recon::new())));
    }
    match id {
        crate::ai::claude::ID => return Some(Brain::AiClaude(Box::default())),
        crate::ai::gpt::ID => return Some(Brain::AiGpt(Box::default())),
        crate::ai::gemini::ID => return Some(Brain::AiGemini(Box::default())),
        crate::ai::hermes::ID => return Some(Brain::AiHermes(Box::default())),
        crate::ai::zhihuilian::ID => return Some(Brain::AiZhihuilian(Box::default())),
        crate::ai::shoucheng::ID => return Some(Brain::AiShoucheng(Box::default())),
        crate::ai::jiewei::ID => return Some(Brain::AiJiewei(Box::default())),
        crate::ai::weijian::ID => return Some(Brain::AiWeijian(Box::default())),
        crate::ai::paotai::ID => return Some(Brain::AiPaotai(Box::default())),
        _ => {}
    }
    Doctrine::parse(id).map(Brain::Doctrine)
}

/// 自带 AI 的显示名称（含具体实现的 ID）。
pub fn builtin_ai_name(id: &str) -> Option<&'static str> {
    let id = crate::ai::canonical_id(id);
    if id == crate::ai::shoucheng::ID {
        return Some(crate::ai::shoucheng::NAME);
    }
    if id == crate::ai::jiewei::ID {
        return Some(crate::ai::jiewei::NAME);
    }
    if id == crate::ai::weijian::ID {
        return Some(crate::ai::weijian::NAME);
    }
    all_builtin_ais().into_iter().find(|(i, _)| *i == id).map(|(_, n)| n)
}

/// 自带 AI 指挥官：连上游戏本体后，每回合在自己进程里还原局面、运行指定的 AI，把结果作为命令发回。
pub fn run_bot(addr: &str, name: &str, side: Option<Faction>, brain: impl Into<Brain>, seed: u64) -> io::Result<BotSummary> {
    let mut brain = brain.into();
    let stream = TcpStream::connect(addr)?;
    let mut conn = Conn::new(stream)?;
    // 连对战服务器时由服务器通过环境变量 P571_ROOM 指定房间
    let room = std::env::var("P571_ROOM").ok().filter(|r| !r.is_empty());
    conn.send_client(&ClientMsg::Hello { name: name.to_string(), side, room, vs: None, size: None })?;
    let mut buf = Vec::new();
    let mut dec = crate::wire::ServerDecoder::new();
    let far = || Instant::now() + Duration::from_secs(3600);
    let welcome = loop {
        let Some(f) = conn.recv_frame(&mut buf, far())? else { continue };
        match dec.decode(&f)? {
            ServerMsg::Welcome { side, cols, rows, units_per_side, heights, ground, campaign, .. } => break (side, Terrain::build(cols, rows, heights, ground, crate::campaign::by_id(&campaign)), units_per_side),
            ServerMsg::End { tick, winner, reason } => return Ok(BotSummary { side: side.unwrap_or(Faction::Blue), ticks: tick, winner, reason, orders_sent: 0 }),
            _ => {}
        }
    };
    let (me, terrain, per_side) = welcome;
    let mut sent = 0usize;
    // 录像时每 8 回合记一份指挥链（没有编制的 AI 不写）
    let mut chain_log = std::env::var(crate::replay::CHAIN_ENV).ok().and_then(|p| std::fs::File::create(p).ok());
    let mut chain_next = 0;
    loop {
        let Some(f) = conn.recv_frame(&mut buf, far())? else { continue };
        // 局面是增量：每一条都要按顺序解码；积压了多份时只按最新的一份出招
        let mut msg = dec.decode(&f);
        if matches!(msg, Ok(ServerMsg::Observe(_))) {
            for newer in conn.drain_frames(&mut buf)? {
                let m = dec.decode(&newer)?;
                let is_end = matches!(m, ServerMsg::End { .. });
                msg = Ok(m);
                if is_end {
                    break;
                }
            }
        }
        match msg {
            Ok(ServerMsg::Observe(obs)) => {
                // 计时从拿到局面开始：还原局面 + 出招，就是这一方 AI 每回合的计算时间
                let t0 = Instant::now();
                let mut local = world_from_observation(&obs, &terrain, per_side, seed);
                let orders = brain.plan(&mut local, me);
                let think_us = t0.elapsed().as_micros().clamp(1, u32::MAX as u128) as u32;
                sent += orders.len();
                conn.send_client(&ClientMsg::Orders { tick: obs.tick, orders, think_us })?;
                if obs.tick >= chain_next {
                    if let (Some(f), Some(text)) = (chain_log.as_mut(), brain.chain(&local)) {
                        use std::io::Write;
                        let _ = f.write_all(format!("=== {} ===\n{text}", obs.tick).as_bytes());
                    }
                    chain_next = obs.tick + 8;
                }
            }
            Ok(ServerMsg::End { tick, winner, reason }) => {
                return Ok(BotSummary { side: me, ticks: tick, winner, reason, orders_sent: sent });
            }
            _ => {}
        }
    }
}

/// 仅供命令行工具读参数用。
pub fn parse_side(s: &str) -> Option<Faction> {
    match s {
        "blue" => Some(Faction::Blue),
        "red" => Some(Faction::Red),
        _ => None,
    }
}

