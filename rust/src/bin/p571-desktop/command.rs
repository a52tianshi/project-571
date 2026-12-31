//! 亲手指挥（全面战争式）：客户端以玩家身份坐进对战服务器房间的一个座位（单机模式就是本机服务器的房间），用鼠标指挥本方部队。
//!
//! - 左键点选 / 拖框选己方部队，Shift 加选，Ctrl(⌘)+A 全选，Esc 取消；
//! - 右键单击空地：选中的部队按当前阵型开过去（阵线朝行进方向，一格一个连，不挤一格）；
//! - 右键按住拖动：拉出一条阵线，松手后部队按阵型沿这条线展开（线越长越宽越薄），正面朝敌方大本营一侧；
//! - 右键敌军：步兵冲上去打（引擎寻路到相邻格发起近战），炮兵在射程内直接炮击、射程外先开过去；
//! - 阵型按选中部队的组成给几种（纯步兵 / 步炮混编 / 纯炮兵）；
//! - 编队：Ctrl(⌘)+数字把选中的部队编成第几队，按数字选中那一队；开局自动按南北分成四个团 + 炮兵群；
//! - 自动锁敌（每个连单独设，五档：手动 / 只开火 / 就地反击 / 有限追击 / 自由猎杀），炮兵挑目标的规则另选
//!   （最近 / 敌炮优先 / 集火配合 / 残兵优先）。只是替你自动下命令，只用你看得见的敌人，不改游戏规则；
//!   你下的命令优先，走到了以新位置为阵位再按档位干活；
//! - H：原地固守。
//! - T：选中的部队朝鼠标指着的格子挖战壕（一直有效，直到改令或离开那一格）。
//! - 运输队：平时引擎自动送货；只选中运输队时，右键己方部队 = 送货给它，右键空地 = 开过去停着，H = 停在原地，Y = 交回自动。
//!   和战斗部队一起选中时自动剔除运输队，免得大部队一动把送货的也带走。
//!
//! 画面用观战连接（服务器按本方视野过滤的画面），命令走另一条指挥官连接（与 AI 程序用的协议完全一样）。

use super::*;
use project571_rs::campaign::echelons;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// 坐在座位上的指挥官连接。
pub struct CommandSeat {
    pub side: Faction,
    pub room: String,
    /// 联网：指挥官连接；单机：None，命令交给本程序里的单机线程
    writer: Option<TcpStream>,
    local: Option<std::sync::mpsc::Sender<super::solo::SoloMsg>>,
    /// 最新收到的局面回合号（命令里要带上）
    tick: Arc<AtomicI32>,
    /// 服务器说明被拒的命令（最新的在后）
    pub rejected: Arc<Mutex<VecDeque<String>>>,
    /// 连接已经结束（对局结束或断开）及原因
    pub ended: Arc<Mutex<Option<String>>>,
    pub welcomed: Arc<AtomicBool>,
}

impl CommandSeat {
    pub fn connect(addr: &str, name: &str, room: &str, side: Faction) -> io::Result<CommandSeat> {
        use std::net::ToSocketAddrs;
        let sock = addr.to_socket_addrs()?.next().ok_or_else(|| io::Error::other(format!("解析不了地址 {addr}")))?;
        let stream = TcpStream::connect_timeout(&sock, std::time::Duration::from_secs(5))?;
        stream.set_nodelay(true)?;
        let mut writer = stream.try_clone()?;
        writer.write_all(&project571_rs::wire::encode_client(&ClientMsg::Hello { name: name.to_string(), side: Some(side), room: Some(room.to_string()), vs: None, size: None }))?;
        let tick = Arc::new(AtomicI32::new(0));
        let rejected = Arc::new(Mutex::new(VecDeque::new()));
        let ended = Arc::new(Mutex::new(None));
        let welcomed = Arc::new(AtomicBool::new(false));
        let (t, rj, en, wl) = (tick.clone(), rejected.clone(), ended.clone(), welcomed.clone());
        std::thread::spawn(move || {
            let mut reader = project571_rs::wire::ServerReader::new(BufReader::new(stream));
            let reason = loop {
                match reader.next() {
                    Ok(Some(ServerMsg::Welcome { .. })) => wl.store(true, Ordering::Relaxed),
                    Ok(Some(ServerMsg::Observe(o))) => {
                        t.store(o.tick, Ordering::Relaxed);
                        if !o.rejected.is_empty() {
                            let mut q = rj.lock().unwrap();
                            for r in o.rejected {
                                q.push_back(format!("[{}] {r}", battle_clock(o.tick)));
                            }
                            while q.len() > 8 {
                                q.pop_front();
                            }
                        }
                    }
                    Ok(Some(ServerMsg::End { reason, .. })) => break reason,
                    Ok(Some(_)) => {}
                    Ok(None) => break "与服务器的指挥连接断开了".to_string(),
                    Err(e) => break format!("指挥连接出错：{e}"),
                }
            };
            *en.lock().unwrap() = Some(reason);
        });
        Ok(CommandSeat { side, room: room.to_string(), writer: Some(writer), local: None, tick, rejected, ended, welcomed })
    }

    /// 单机模式的座位：命令直接交给本程序里的单机线程。
    pub fn local(side: Faction, tx: std::sync::mpsc::Sender<super::solo::SoloMsg>, rejected: Arc<Mutex<VecDeque<String>>>, ended: Arc<Mutex<Option<String>>>) -> CommandSeat {
        CommandSeat { side, room: String::new(), writer: None, local: Some(tx), tick: Arc::new(AtomicI32::new(0)), rejected, ended, welcomed: Arc::new(AtomicBool::new(true)) }
    }

    pub fn send(&mut self, orders: Vec<Order>) {
        if orders.is_empty() {
            return;
        }
        if let Some(tx) = &self.local {
            let _ = tx.send(super::solo::SoloMsg::Orders(orders));
            return;
        }
        let tick = self.tick.load(Ordering::Relaxed);
        let Some(writer) = self.writer.as_mut() else { return };
        let _ = writer.write_all(&project571_rs::wire::encode_client(&ClientMsg::Orders { tick, orders, think_us: 0 }));
    }

    pub fn is_over(&self) -> bool {
        self.ended.lock().unwrap().is_some()
    }
}

impl Drop for CommandSeat {
    fn drop(&mut self) {
        if let Some(w) = &self.writer {
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// 阵型。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Formation {
    /// 两列横队：正面宽
    #[default]
    Line,
    /// 四列纵深：正面窄、后排顶上
    Deep,
    /// 单列散开：隔一格一个连，正面最宽、怕被突破
    Loose,
    /// 步兵两列在前，炮兵在后面隔两排
    InfFront,
    /// 炮兵隔一格一门排成一线
    ArtLine,
}

impl Formation {
    pub fn name(self) -> &'static str {
        match self {
            Formation::Line => "横队",
            Formation::Deep => "纵深",
            Formation::Loose => "散开",
            Formation::InfFront => "步前炮后",
            Formation::ArtLine => "炮兵线",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Formation::Line => "两列横队：正面宽，适合守一条线",
            Formation::Deep => "四列纵深：正面窄，前排打残了后排顶上，适合突破",
            Formation::Loose => "单列、隔一格一个连：正面最宽，挨炮少，但薄、容易被突破",
            Formation::InfFront => "步兵两列在前挡着，炮兵在后面隔两排开炮",
            Formation::ArtLine => "炮兵隔一格一门排成一线，挨炮少",
        }
    }

    /// 按部队组成能选的阵型（第一个是默认）。
    pub fn options(inf: usize, art: usize) -> Vec<Formation> {
        match (inf > 0, art > 0) {
            (true, false) => vec![Formation::Line, Formation::Deep, Formation::Loose],
            (true, true) => vec![Formation::InfFront, Formation::Line, Formation::Deep],
            (false, true) => vec![Formation::ArtLine, Formation::Deep],
            _ => vec![],
        }
    }

    /// 不给阵线宽度时（右键单击）排几列
    fn ranks(self) -> usize {
        match self {
            Formation::Deep => 4,
            Formation::Loose | Formation::ArtLine => 1,
            _ => 2,
        }
    }

    /// 同一列里相邻两个连隔几格
    fn gap(self) -> f32 {
        match self {
            Formation::Loose | Formation::ArtLine => 2.0,
            _ => 1.0,
        }
    }
}

/// 一个编队（键盘 1..9）。
#[derive(Clone, Default)]
pub struct Group {
    pub name: String,
    pub ids: Vec<String>,
}

/// 番号的前 `depth` 级（不够深就到底）。
fn head(name: &str, depth: usize) -> Vec<&str> {
    let mut e = echelons(name);
    e.truncate(depth);
    e
}

/// 编队数（键盘 1..9）
pub const GROUPS: usize = 9;

/// 指挥状态（选中的部队、下过的目的地、框选、编队、阵型）。
#[derive(Default)]
pub struct Command {
    pub seat: Option<CommandSeat>,
    pub picked: HashSet<String>,
    /// 下过命令的部队要去的地方（画连线用）
    pub dest: HashMap<String, Axial>,
    /// 框选：按下的屏幕位置
    pub box_start: Option<Pos2>,
    /// 右键拉阵线：按下的地面位置（世界坐标）
    pub line_start: Option<Vec2>,
    /// 拉阵线时预览的格子
    pub preview: Vec<Axial>,
    /// 选的阵型（没选过、或选中部队的组成不支持时，用它能用的第一个）
    pub formation: Option<Formation>,
    pub groups: [Group; GROUPS],
    /// 这一局已经自动编过队
    pub auto_grouped: bool,
    /// 按纵队 / 师自动编队时已经编过的部队（后到的援军补进来，你改过的编队不动）
    pub seen: HashSet<String>,
    /// 每个连的锁敌设置（没设过的用默认：只开火、打最近的）
    pub engage: HashMap<String, Engage>,
    /// 每个连的阵位（自动锁敌出去打完回到这里）
    pub post: HashMap<String, Axial>,
    /// 你手动下命令的回合（命令执行中不自动接管）
    pub manual_at: HashMap<String, i32>,
    /// 自动锁敌上次给每个连下的命令（目标格, 回合），避免每回合重复发
    pub auto_sent: HashMap<String, (Axial, bool, i32)>,
    /// 自动锁敌给每个步兵连定的攻击目标（敌占格）
    pub auto_target: HashMap<String, Axial>,
    /// 包围：每个步兵连分到的进攻位置（目标, 目标旁边的格子）
    pub approach: HashMap<String, (Axial, Axial)>,
    /// 手动右键打敌军时分头包抄的连：到位后自动发起进攻
    pub manual_attack: HashMap<String, Axial>,
    /// 最新画面的回合
    pub last_tick: i32,
    /// 测试用：不连服务器时当作哪一方
    #[cfg(test)]
    pub test_side: Option<Faction>,
}

/// 一个连现在在干什么（指挥链和编队卡片用）。
pub fn unit_status(u: &WatchUnit, foes: &HashSet<Axial>) -> &'static str {
    if u.bombard_target.is_some() {
        "炮击"
    } else if u.kind == UnitKind::Infantry && (foes.contains(&u.pos) || u.pos.neighbors().iter().any(|n| foes.contains(n))) {
        "交战"
    } else if u.next.is_some() || u.path_len > 0 {
        "行军"
    } else if u.deployed {
        "固守"
    } else {
        "待命"
    }
}

/// 自动锁敌的档位。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Stance {
    /// 只按命令走（引擎自带的步兵 2 格开火照常）
    Manual,
    /// 不离开阵位；炮兵射程内自动挑目标开炮
    #[default]
    FireOnly,
    /// 敌人贴到相邻格就冲上去打，打完回阵位；炮兵同“只开火”
    Retaliate,
    /// 阵位周围 PURSUE_LEASH 格内的敌人主动去打，没有就收兵回阵位；炮兵可往前挪着打
    Pursue,
    /// 去打视野里最近的敌人，不回阵位；炮兵跟着推进
    Hunt,
}

/// 右键一个敌军格时，最多几个连直接包抄它（六面各两个）
const STORM: usize = 12;

/// 有限追击的范围（离阵位几格）
pub const PURSUE_LEASH: i32 = 4;

impl Stance {
    pub const ALL: [Stance; 5] = [Stance::Manual, Stance::FireOnly, Stance::Retaliate, Stance::Pursue, Stance::Hunt];
    pub fn name(self) -> &'static str {
        match self {
            Stance::Manual => "手动",
            Stance::FireOnly => "只开火",
            Stance::Retaliate => "就地反击",
            Stance::Pursue => "有限追击",
            Stance::Hunt => "自由猎杀",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Stance::Manual => "只按你的命令走。步兵 2 格内照样自动开火（引擎自带），炮兵只打你指定的目标",
            Stance::FireOnly => "不离开阵位。炮兵射程内自动挑目标开炮，打光了自动换下一个；步兵不冲锋",
            Stance::Retaliate => "敌人贴到相邻格，步兵就冲上去打，打完回阵位；炮兵同“只开火”",
            Stance::Pursue => "阵位周围 4 格内的敌人主动去打，没有了就收兵回阵位；炮兵够不着时往前挪着打",
            Stance::Hunt => "去打视野里最近的敌人，不回阵位；看不到敌人就往敌方大本营推进找人；炮兵跟着推进，保持在射程内",
        }
    }
}

/// 炮兵挑目标的规则（锁敌“只开火”及以上生效）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum ArtPriority {
    #[default]
    Nearest,
    EnemyArtillery,
    Support,
    Weakest,
}

impl ArtPriority {
    pub const ALL: [ArtPriority; 4] = [ArtPriority::Nearest, ArtPriority::EnemyArtillery, ArtPriority::Support, ArtPriority::Weakest];
    pub fn name(self) -> &'static str {
        match self {
            ArtPriority::Nearest => "打最近的",
            ArtPriority::EnemyArtillery => "敌炮优先",
            ArtPriority::Support => "集火配合",
            ArtPriority::Weakest => "残兵优先",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            ArtPriority::Nearest => "射程内离得最近的敌人",
            ArtPriority::EnemyArtillery => "射程内有敌方炮兵就先打炮兵（反炮兵），没有再打最近的",
            ArtPriority::Support => "先打正贴着我方步兵的那一格（步炮协同，被炮压着的敌人还手弱），没有再打最近的",
            ArtPriority::Weakest => "先打兵力最少的一格（收割残兵），同样少的打近的",
        }
    }
}

/// 步兵挑目标的规则（锁敌“就地反击”及以上生效）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum InfPriority {
    #[default]
    Nearest,
    Weakest,
    EnemyArtillery,
    Outnumber,
    Shelled,
}

impl InfPriority {
    pub const ALL: [InfPriority; 5] = [InfPriority::Nearest, InfPriority::Weakest, InfPriority::EnemyArtillery, InfPriority::Outnumber, InfPriority::Shelled];
    pub fn name(self) -> &'static str {
        match self {
            InfPriority::Nearest => "打最近的",
            InfPriority::Weakest => "残兵优先",
            InfPriority::EnemyArtillery => "敌炮优先",
            InfPriority::Outnumber => "以多打少",
            InfPriority::Shelled => "跟着炮火冲",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            InfPriority::Nearest => "够得着的敌人里离得最近的",
            InfPriority::Weakest => "先打兵力最少的一格（收割残兵），同样少的打近的",
            InfPriority::EnemyArtillery => "先冲敌方炮兵（炮兵近战很弱，端掉一门少挨很多炮），没有再打最近的",
            InfPriority::Outnumber => "先打我方已经围上去最多的那一格（几个连一起打一个点，最多 6 个），新目标挑周围我方多的",
            InfPriority::Shelled => "先冲我方炮兵正在轰的格子（被炮压着的敌人还手弱），没有再打最近的",
        }
    }
}

/// 一个目标同时最多派几个步兵连去打（“以多打少”放宽到两倍）；多出来的去打别的
pub const MAX_ATTACKERS: usize = 3;
/// 不送死：目标格敌军兵力超过（我这个连 + 目标附近 SUPPORT_R 格内的友军步兵）这么多倍就不主动去打
pub const SUICIDE_ODDS: f64 = 2.5;
/// 算支援时看目标周围几格内的友军（赶得过来一起打）
pub const SUPPORT_R: i32 = 3;
/// 自由猎杀时，先在身边几格内按规则挑；都没有再去最近的
pub const HUNT_SCAN: i32 = 8;

/// 一个连的锁敌设置。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Engage {
    pub stance: Stance,
    pub art: ArtPriority,
    pub inf: InfPriority,
}

/// 目标格 `target` 对从 `from` 方向来的攻击有几级工事（朝 d、d±1 的工事护住 d 方向；看得见的最新样子）。
fn trench_toward(w: &WatchFrame, target: Axial, from: Axial) -> i32 {
    let (c, r) = axial_to_offset(target);
    if c < 0 || r < 0 || c >= w.cols || r >= w.rows {
        return 0;
    }
    let code = w.tile_trench.get((r * w.cols + c) as usize).copied().unwrap_or(0);
    let Some(d) = hex_dir_toward(target, from) else { return 0 };
    [(d + 5) % 6, d, (d + 1) % 6].into_iter().map(|k| trench_code_value(code, k)).max().unwrap_or(0)
}

/// 包围：给去打 `target` 的连挑一个目标旁边的空格当进攻位置——没被占（`taken`）、没有敌军、在图内；
/// 先挑对方工事最薄的那一面（背面不吃工事），同样薄的挑离自己近的。没空位返回 None（直接正面打）。
fn surround_slot(w: &WatchFrame, foe: &HashMap<Axial, (f64, bool)>, taken: &HashSet<Axial>, me: Axial, target: Axial) -> Option<Axial> {
    target
        .neighbors()
        .into_iter()
        .filter(|n| {
            let (c, r) = axial_to_offset(*n);
            c >= 0 && r >= 0 && c < w.cols && r < w.rows && !foe.contains_key(n) && !taken.contains(n)
        })
        .min_by_key(|n| (trench_toward(w, target, *n) / 40, hex_distance(me, *n), n.q, n.r))
}

/// 状态的显示顺序
pub const STATUS_ORDER: [&str; 5] = ["交战", "炮击", "行军", "固守", "待命"];

pub fn status_color(st: &str) -> Color32 {
    match st {
        "交战" => Color32::from_rgb(235, 110, 80),
        "炮击" => Color32::from_rgb(235, 170, 80),
        "行军" => Color32::from_rgb(160, 200, 240),
        "固守" => Color32::from_rgb(120, 190, 140),
        _ => Color32::from_rgb(150, 160, 170),
    }
}

impl Command {
    pub fn side(&self) -> Option<Faction> {
        #[cfg(test)]
        if self.test_side.is_some() {
            return self.test_side;
        }
        self.seat.as_ref().map(|s| s.side)
    }

    /// 能不能下命令（坐在座位上，对局在进行）。
    pub fn active(&self) -> bool {
        self.seat.as_ref().is_some_and(|s| s.welcomed.load(Ordering::Relaxed) && !s.is_over())
    }

    /// 点选：某格上的己方部队（shift 加选）。
    pub fn pick_hex(&mut self, w: &WatchFrame, a: Axial, add: bool) {
        let Some(side) = self.side() else { return };
        if !add {
            self.picked.clear();
        }
        for u in w.units.iter().filter(|u| u.faction == side && u.pos == a) {
            self.picked.insert(u.id.clone());
        }
    }

    pub fn pick_all(&mut self, w: &WatchFrame) {
        let Some(side) = self.side() else { return };
        self.picked = w.units.iter().filter(|u| u.faction == side).map(|u| u.id.clone()).collect();
    }

    /// 选中的里面有战斗部队，就把运输队剔出去；只选了运输队才给它们下命令。
    pub fn drop_carts(&mut self, w: &WatchFrame) {
        let carts: HashSet<&str> = w.units.iter().filter(|u| u.kind == UnitKind::Transport).map(|u| u.id.as_str()).collect();
        if self.picked.iter().any(|id| !carts.contains(id.as_str())) {
            self.picked.retain(|id| !carts.contains(id.as_str()));
        }
    }

    /// 只选中了运输队：右键 `target` 该下什么命令（有己方战斗部队就轮流送给它们，没有就开过去停着）。选了别的返回 None。
    pub fn cart_orders(&self, w: &WatchFrame, target: Axial) -> Option<Vec<Order>> {
        let side = self.side()?;
        let mine: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side && self.picked.contains(&u.id)).collect();
        if mine.is_empty() || mine.iter().any(|u| u.kind != UnitKind::Transport) {
            return None;
        }
        let mut to: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side && u.pos == target && u.kind != UnitKind::Transport).collect();
        to.sort_by(|a, b| a.supply.total_cmp(&b.supply).then(a.id.cmp(&b.id)));
        Some(
            mine.iter()
                .enumerate()
                .map(|(k, u)| match to.get(k % to.len().max(1)) {
                    Some(t) => Order { unit: u.id.clone(), deliver: Some(t.id.clone()), ..Default::default() },
                    None => Order { unit: u.id.clone(), move_to: Some(target), ..Default::default() },
                })
                .collect(),
        )
    }

    /// Y：选中的运输队交回引擎自动送货。
    pub fn cart_auto(&mut self, w: &WatchFrame) {
        let orders: Vec<Order> = w
            .units
            .iter()
            .filter(|u| u.kind == UnitKind::Transport && self.picked.contains(&u.id))
            .map(|u| Order { unit: u.id.clone(), deliver: Some(String::new()), ..Default::default() })
            .collect();
        if let (Some(seat), false) = (self.seat.as_mut(), orders.is_empty()) {
            seat.send(orders);
        }
    }

    /// 去掉已经阵亡的；到了目的地的不再画连线。开局时自动编队。
    pub fn prune(&mut self, w: &WatchFrame) {
        self.last_tick = w.tick;
        let alive: HashMap<&str, Axial> = w.units.iter().map(|u| (u.id.as_str(), u.pos)).collect();
        self.picked.retain(|id| alive.contains_key(id.as_str()));
        self.drop_carts(w);
        self.dest.retain(|id, d| alive.get(id.as_str()).is_some_and(|p| p != d));
        for g in self.groups.iter_mut() {
            g.ids.retain(|id| alive.contains_key(id.as_str()));
        }
        if self.active() {
            if w.campaign().is_some_and(|c| c.goal != project571_rs::campaign::Goal::City) {
                self.group_by_echelon(w);
            } else if !self.auto_grouped {
                self.auto_group(w);
            }
        }
    }

    /// 大战役：每个纵队 / 整编师自动编成一队，满 9 队为止（其余在右边的指挥链里选）。后到的援军随到随编。
    pub fn group_by_echelon(&mut self, w: &WatchFrame) {
        let Some(side) = self.side() else { return };
        for u in w.units.iter().filter(|u| u.faction == side && u.kind != UnitKind::Transport) {
            if !self.seen.insert(u.id.clone()) {
                continue;
            }
            let Some(&top) = echelons(&u.name).first() else { continue };
            let k = (0..GROUPS).find(|&k| self.groups[k].name == top).or_else(|| (0..GROUPS).find(|&k| self.groups[k].name.is_empty()));
            if let Some(k) = k {
                self.groups[k].name = top.to_string();
                self.groups[k].ids.push(u.id.clone());
            }
        }
    }

    /// 把选中的部队扩大一级：连 → 团 → 师（旅）→ 纵队（整编师）。
    pub fn widen(&mut self, w: &WatchFrame) {
        let Some(side) = self.side() else { return };
        let mine: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side && u.kind != UnitKind::Transport).collect();
        // 从最小的一级往上试，第一个能多选进部队的就是上一级
        let deepest = mine.iter().filter(|u| self.picked.contains(&u.id)).map(|u| echelons(&u.name).len()).max().unwrap_or(0);
        for depth in (1..=deepest).rev() {
            let heads: HashSet<Vec<&str>> = mine.iter().filter(|u| self.picked.contains(&u.id)).map(|u| head(&u.name, depth)).collect();
            let more: HashSet<String> = mine.iter().filter(|u| heads.contains(&head(&u.name, depth))).map(|u| u.id.clone()).collect();
            if more.len() > self.picked.len() {
                self.picked = more;
                return;
            }
        }
    }

    /// 选中部队共同的番号（"4纵10师"）；不属于同一个单位就是 None。
    pub fn picked_name(&self, w: &WatchFrame) -> Option<String> {
        let mut it = w.units.iter().filter(|u| self.picked.contains(&u.id)).map(|u| echelons(&u.name));
        let mut common = it.next()?;
        for e in it {
            let n = common.iter().zip(&e).take_while(|(a, b)| a == b).count();
            common.truncate(n);
        }
        (!common.is_empty()).then(|| common.concat())
    }

    /// 自动编队：炮兵全部编进第 9 队“炮兵群”，步兵按南北位置平分成四个团（1..4 队）。
    pub fn auto_group(&mut self, w: &WatchFrame) {
        let Some(side) = self.side() else { return };
        let mut inf: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side && u.kind == UnitKind::Infantry).collect();
        if inf.is_empty() {
            return;
        }
        self.auto_grouped = true;
        self.groups = Default::default();
        inf.sort_by_key(|u| (axial_to_offset(u.pos).1, axial_to_offset(u.pos).0, u.id.clone()));
        let names = ["一团（北）", "二团", "三团", "四团（南）"];
        let per = inf.len().div_ceil(4);
        for (k, chunk) in inf.chunks(per.max(1)).enumerate().take(4) {
            self.groups[k] = Group { name: names[k].to_string(), ids: chunk.iter().map(|u| u.id.clone()).collect() };
        }
        let art: Vec<String> = w.units.iter().filter(|u| u.faction == side && u.kind == UnitKind::Artillery).map(|u| u.id.clone()).collect();
        if !art.is_empty() {
            self.groups[8] = Group { name: "炮兵群".into(), ids: art };
        }
    }

    /// 把选中的部队编成第 k 队（从别的队里拿出来）。
    pub fn assign_group(&mut self, k: usize) {
        if self.picked.is_empty() {
            return;
        }
        for g in self.groups.iter_mut() {
            g.ids.retain(|id| !self.picked.contains(id));
        }
        let mut ids: Vec<String> = self.picked.iter().cloned().collect();
        ids.sort();
        let name = if self.groups[k].name.is_empty() { format!("第{}队", k + 1) } else { self.groups[k].name.clone() };
        self.groups[k] = Group { name, ids };
    }

    /// 选中第 k 队（shift 加选）。
    pub fn select_group(&mut self, k: usize, add: bool) {
        if !add {
            self.picked.clear();
        }
        self.picked.extend(self.groups[k].ids.iter().cloned());
    }

    /// 选中部队的组成（步兵数, 炮兵数）。
    pub fn picked_mix(&self, w: &WatchFrame) -> (usize, usize) {
        let mut n = (0, 0);
        for u in w.units.iter().filter(|u| self.picked.contains(&u.id)) {
            match u.kind {
                UnitKind::Artillery => n.1 += 1,
                UnitKind::Transport => {}
                _ => n.0 += 1,
            }
        }
        n
    }

    /// 选中部队实际用的阵型：选的阵型这批部队用不了就用它能用的第一个。
    pub fn effective_formation(&self, w: &WatchFrame) -> Formation {
        let (i, a) = self.picked_mix(w);
        let opts = Formation::options(i, a);
        match self.formation {
            Some(f) if opts.contains(&f) => f,
            _ => opts.first().copied().unwrap_or_default(),
        }
    }

    /// 敌方大本营方向（从 `from` 看过去，单位向量）。
    fn toward_enemy(&self, w: &WatchFrame, from: Vec2) -> Vec2 {
        let side = self.side().unwrap_or(Faction::Blue);
        let hq = if side == Faction::Blue { w.hq_red } else { w.hq_blue };
        let d = hex_center(hq) - from;
        if d.length() > 1e-3 { d.normalized() } else { Vec2::new(if side == Faction::Blue { 1.0 } else { -1.0 }, 0.0) }
    }

    /// 布阵：选中的部队按阵型排在以 `center`（世界坐标）为中心、正面朝 `facing` 的阵线上。
    /// `width`：阵线长度（世界坐标，右键拉线时给）；不给就按阵型默认的列数。返回（部队, 目标格）。
    pub fn plan(&self, w: &WatchFrame, center: Vec2, facing: Vec2, width: Option<f32>) -> Vec<(String, Axial)> {
        let Some(side) = self.side() else { return Vec::new() };
        let f = self.effective_formation(w);
        let mine: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side && self.picked.contains(&u.id)).collect();
        let (inf, art): (Vec<&WatchUnit>, Vec<&WatchUnit>) = mine.iter().partition(|u| u.kind != UnitKind::Artillery);
        // 步前炮后：步兵是前一块、炮兵是后一块；其它阵型所有部队一起排（步兵排前面几列）
        let blocks: Vec<(Vec<&WatchUnit>, f32, usize)> = match f {
            Formation::InfFront => vec![(inf, 1.0, 2), (art, 1.0, 1)],
            _ => {
                let mut all = inf;
                all.extend(art);
                vec![(all, f.gap(), f.ranks())]
            }
        };
        let along = Vec2::new(-facing.y, facing.x);
        // 相邻两格中心不管朝哪个方向都隔 √3·HEX，排与排、列与列都按这个间距
        let col_step = HEX * SQRT3;
        let row_step = col_step;
        let inside = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            c >= 0 && r >= 0 && c < w.cols && r < w.rows && w.terrain.as_ref().is_none_or(|t| t.ground(a) != project571_rs::campaign::WATER)
        };
        let enemy: HashSet<Axial> = w.units.iter().filter(|u| u.faction != side).map(|u| u.pos).collect();
        let mut taken: HashSet<Axial> = HashSet::new();
        let mut out = Vec::new();
        let mut row0 = 0.0f32;
        for (units, gap, ranks) in blocks {
            if units.is_empty() {
                continue;
            }
            let n = units.len();
            let cols = match width {
                Some(wd) => ((wd / (col_step * gap)).round() as usize + 1).clamp(1, n),
                // 团以上一起走：别拉成几十公里的长线，正面最多是纵深的三倍
                None if n > 30 => n.div_ceil(ranks).min(((n * 3) as f32).sqrt().ceil() as usize),
                None => n.div_ceil(ranks).max(1),
            };
            let rows = n.div_ceil(cols);
            let mut slots: Vec<Axial> = Vec::new();
            for i in 0..n {
                let (row, col) = (i / cols, i % cols);
                let in_row = if row + 1 == rows { n - row * cols } else { cols };
                let off = (col as f32 - (in_row as f32 - 1.0) / 2.0) * col_step * gap;
                let p = center + along * off - facing * ((row0 + row as f32) * row_step * gap.max(1.0));
                // 落到格子上；被占了 / 在图外 / 有敌军就往外找最近的空格
                let want = pixel_to_axial(p);
                let mut best: Option<Axial> = None;
                'ring: for rad in 0..12 {
                    for dq in -rad..=rad {
                        for dr in -rad..=rad {
                            let a = Axial { q: want.q + dq, r: want.r + dr };
                            if hex_distance(a, want) == rad && inside(a) && !enemy.contains(&a) && !taken.contains(&a) {
                                best = Some(a);
                                break 'ring;
                            }
                        }
                    }
                }
                if let Some(a) = best {
                    taken.insert(a);
                    slots.push(a);
                }
            }
            // 每个格子挑离它最近、还没分到的连（从两翼往中间分，减少交叉）
            let mut free: Vec<&WatchUnit> = units.clone();
            let mid = center;
            slots.sort_by(|a, b| (hex_center(*b) - mid).length().total_cmp(&(hex_center(*a) - mid).length()));
            for cell in slots {
                let Some(k) = (0..free.len()).min_by_key(|&k| (hex_distance(free[k].pos, cell), k)) else { break };
                let u = free.remove(k);
                out.push((u.id.clone(), cell));
            }
            row0 += rows as f32 + if f == Formation::InfFront { 2.0 } else { 0.0 };
        }
        out
    }

    fn send_plan(&mut self, plan: Vec<(String, Axial)>) {
        let mut orders = Vec::new();
        for (id, cell) in plan {
            orders.push(Order { unit: id.clone(), move_to: Some(cell), ..Default::default() });
            self.manual_at.insert(id.clone(), self.last_tick);
            self.auto_sent.remove(&id);
            self.post.insert(id.clone(), cell);
            self.dest.insert(id, cell);
        }
        if let Some(seat) = self.seat.as_mut() {
            seat.send(orders);
        }
    }

    /// 选中部队的中心（世界坐标）。
    fn picked_center(&self, w: &WatchFrame) -> Option<Vec2> {
        let ps: Vec<Vec2> = w.units.iter().filter(|u| self.picked.contains(&u.id)).map(|u| hex_center(u.pos)).collect();
        if ps.is_empty() {
            return None;
        }
        Some(ps.iter().fold(Vec2::ZERO, |a, b| a + *b) / ps.len() as f32)
    }

    /// 右键拉阵线 a → b（世界坐标）：阵线方向沿 a→b，正面朝敌方大本营那一侧。
    pub fn line_plan(&self, w: &WatchFrame, a: Vec2, b: Vec2) -> Vec<(String, Axial)> {
        let d = b - a;
        if d.length() < 1e-3 {
            return Vec::new();
        }
        let mid = (a + b) / 2.0;
        let mut facing = Vec2::new(d.y, -d.x).normalized();
        if facing.dot(self.toward_enemy(w, mid)) < 0.0 {
            facing = -facing;
        }
        self.plan(w, mid, facing, Some(d.length()))
    }

    pub fn order_line(&mut self, w: &WatchFrame, a: Vec2, b: Vec2) {
        self.drop_carts(w);
        let p = self.line_plan(w, a, b);
        self.send_plan(p);
    }

    /// 就地换阵型：在现在的位置按新阵型重排，正面朝敌。
    pub fn reform(&mut self, w: &WatchFrame) {
        let Some(c) = self.picked_center(w) else { return };
        let facing = self.toward_enemy(w, c);
        let p = self.plan(w, c, facing, None);
        self.send_plan(p);
    }

    /// 右键：对目标格下命令。
    pub fn order_to(&mut self, w: &WatchFrame, target: Axial) {
        self.drop_carts(w);
        if let Some(orders) = self.cart_orders(w, target) {
            if let Some(seat) = self.seat.as_mut() {
                seat.send(orders);
            }
            return;
        }
        let Some(side) = self.side() else { return };
        let mine: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side && self.picked.contains(&u.id)).collect();
        if mine.is_empty() {
            return;
        }
        let enemy_here = w.units.iter().any(|u| u.faction != side && u.pos == target);
        let mut orders = Vec::new();
        if enemy_here {
            // 攻击：引擎会让炮兵在射程内直接炮击、步兵走到相邻格发起近战
            // 步兵分头包抄：贴着的直接打，其余各占目标旁边一面（先挑工事薄的背面），到位后自动进攻
            let mut foe: HashMap<Axial, (f64, bool)> = HashMap::new();
            for e in w.units.iter().filter(|e| e.faction != side) {
                let x = foe.entry(e.pos).or_default();
                x.0 += e.strength;
                x.1 |= e.kind == UnitKind::Artillery;
            }
            let mut taken: HashSet<Axial> = w.units.iter().filter(|x| x.faction == side && !self.picked.contains(&x.id)).map(|x| x.pos).collect();
            let mut mine = mine;
            mine.sort_by_key(|u| (hex_distance(u.pos, target), u.id.clone()));
            // 一整个团、师去打一个点：近的几个连包抄，其余在目标周围展开，不挤在一格后面
            if mine.len() > STORM {
                let far: HashSet<String> = mine.split_off(STORM).iter().map(|u| u.id.clone()).collect();
                let to = hex_center(target);
                let from = self.picked_center(w).unwrap_or(to);
                let facing = if (to - from).length() > 1e-3 { (to - from).normalized() } else { self.toward_enemy(w, to) };
                let all = std::mem::replace(&mut self.picked, far);
                let plan = self.plan(w, to, facing, None);
                self.picked = all;
                self.send_plan(plan);
            }
            for u in &mine {
                let goal = if u.kind == UnitKind::Infantry && hex_distance(u.pos, target) > 1 {
                    match surround_slot(w, &foe, &taken, u.pos, target) {
                        Some(s) => {
                            taken.insert(s);
                            self.manual_attack.insert(u.id.clone(), target);
                            s
                        }
                        None => target,
                    }
                } else {
                    if u.kind == UnitKind::Infantry {
                        taken.insert(u.pos);
                    }
                    target
                };
                orders.push(Order { unit: u.id.clone(), move_to: Some(goal), ..Default::default() });
                self.manual_at.insert(u.id.clone(), self.last_tick);
                self.auto_sent.remove(&u.id);
                self.dest.insert(u.id.clone(), goal);
            }
        } else {
            // 开进：按阵型排开，正面朝行进方向（走得很近时朝敌方大本营）
            let to = hex_center(target);
            let from = self.picked_center(w).unwrap_or(to);
            let facing = if (to - from).length() > HEX * SQRT3 * 3.0 { (to - from).normalized() } else { self.toward_enemy(w, to) };
            let plan = self.plan(w, to, facing, None);
            self.send_plan(plan);
            return;
        }
        if let Some(seat) = self.seat.as_mut() {
            seat.send(orders);
        }
    }

    /// 选中的、停着的连朝 `target` 那面挖战壕。
    pub fn dig_orders(&self, w: &WatchFrame, target: Axial) -> Vec<Order> {
        w.units
            .iter()
            .filter(|u| self.picked.contains(&u.id) && u.path_len == 0)
            .filter_map(|u| hex_dir_toward(u.pos, target).map(|d| Order { unit: u.id.clone(), dig: Some(d as i32), ..Default::default() }))
            .collect()
    }

    pub fn dig_toward(&mut self, w: &WatchFrame, target: Axial) {
        let orders = self.dig_orders(w, target);
        if let (Some(seat), false) = (self.seat.as_mut(), orders.is_empty()) {
            seat.send(orders);
        }
    }

    pub fn hold(&mut self, w: &WatchFrame) {
        self.drop_carts(w);
        let orders: Vec<Order> = self.picked.iter().map(|id| Order { unit: id.clone(), hold: true, ..Default::default() }).collect();
        for id in &self.picked {
            self.dest.remove(id);
            self.manual_at.insert(id.clone(), self.last_tick);
            self.auto_sent.remove(id);
            if let Some(u) = w.units.iter().find(|u| &u.id == id) {
                self.post.insert(id.clone(), u.pos);
            }
        }
        if let Some(seat) = self.seat.as_mut() {
            seat.send(orders);
        }
    }

    /// 步兵去打 `target` 的这一步该往哪走：已经贴着就直接打；否则走到分给它的包围位置（到了再打）。
    fn approach_goal(&mut self, w: &WatchFrame, foe: &HashMap<Axial, (f64, bool)>, taken: &mut HashSet<Axial>, u: &WatchUnit, target: Axial) -> Axial {
        if hex_distance(u.pos, target) <= 1 {
            self.approach.remove(&u.id);
            return target;
        }
        // 沿用上回合分到的位置（还空着就不换，免得来回跑）
        if let Some(&(t, s)) = self.approach.get(&u.id) {
            if t == target && !foe.contains_key(&s) {
                return s;
            }
            taken.remove(&s);
        }
        taken.remove(&u.pos);
        let slot = surround_slot(w, foe, taken, u.pos, target);
        taken.insert(u.pos);
        match slot {
            Some(s) => {
                taken.insert(s);
                self.approach.insert(u.id.clone(), (target, s));
                s
            }
            None => {
                self.approach.remove(&u.id);
                target
            }
        }
    }

    /// 给选中的部队设锁敌档位 / 炮兵规则。
    pub fn set_engage(&mut self, stance: Option<Stance>, art: Option<ArtPriority>, inf: Option<InfPriority>) {
        for id in &self.picked {
            let e = self.engage.entry(id.clone()).or_default();
            if let Some(s) = stance {
                e.stance = s;
            }
            if let Some(a) = art {
                e.art = a;
            }
            if let Some(i) = inf {
                e.inf = i;
            }
            self.auto_sent.remove(id);
        }
    }

    /// 全军猎杀：所有连切到“自由猎杀”，正在执行的手动命令也交给自动接管。
    pub fn all_hunt(&mut self, w: &WatchFrame) {
        let Some(side) = self.side() else { return };
        for u in w.units.iter().filter(|u| u.faction == side) {
            self.engage.entry(u.id.clone()).or_default().stance = Stance::Hunt;
            self.manual_at.remove(&u.id);
            self.dest.remove(&u.id);
            self.auto_sent.remove(&u.id);
        }
    }

    pub fn engage_of(&self, id: &str) -> Engage {
        self.engage.get(id).copied().unwrap_or_default()
    }

    /// 自动锁敌：每来一回合新画面调用一次，替各连下命令（只用画面里看得见的敌人）。
    pub fn auto(&mut self, w: &WatchFrame) {
        let Some(side) = self.side() else { return };
        let orders = self.auto_orders(w, side);
        if !orders.is_empty() {
            if let Some(seat) = self.seat.as_mut() {
                seat.send(orders);
            }
        }
    }

    pub fn auto_orders(&mut self, w: &WatchFrame, side: Faction) -> Vec<Order> {
        let art_range = tpl(UnitKind::Artillery).range;
        // 看得见的敌军：每格的兵力、有没有炮兵
        let mut foe: HashMap<Axial, (f64, bool)> = HashMap::new();
        for u in w.units.iter().filter(|u| u.faction != side) {
            let e = foe.entry(u.pos).or_default();
            e.0 += u.strength;
            e.1 |= u.kind == UnitKind::Artillery;
        }
        let my_inf: HashSet<Axial> = w.units.iter().filter(|u| u.faction == side && u.kind == UnitKind::Infantry).map(|u| u.pos).collect();
        // 我方炮兵正在轰的格子
        let shelled: HashSet<Axial> = w.units.iter().filter(|u| u.faction == side).filter_map(|u| u.bombard_target).collect();
        // 每个敌占格：贴着它的我方步兵兵力、已经派去打它的步兵连数（含正在打的）
        let mut near_str: HashMap<Axial, f64> = HashMap::new();
        let mut near_n: HashMap<Axial, usize> = HashMap::new();
        let my_inf_units: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side && u.kind == UnitKind::Infantry).collect();
        for c in foe.keys() {
            for u in &my_inf_units {
                let d = hex_distance(u.pos, *c);
                if d <= SUPPORT_R {
                    *near_str.entry(*c).or_default() += u.strength;
                }
                if d == 1 {
                    *near_n.entry(*c).or_default() += 1;
                }
            }
        }
        let mut assigned: HashMap<Axial, usize> = HashMap::new();
        self.auto_target.retain(|_, c| foe.contains_key(c));
        for c in self.auto_target.values() {
            *assigned.entry(*c).or_default() += 1;
        }
        // 包围：已经被我方部队占着的格子（贴着目标的从那一面打，别人另找一面）
        let mut taken: HashSet<Axial> = w.units.iter().filter(|u| u.faction == side).map(|u| u.pos).collect();
        let my_ids: HashSet<&str> = w.units.iter().filter(|u| u.faction == side).map(|u| u.id.as_str()).collect();
        self.approach.retain(|id, (t, _)| my_ids.contains(id.as_str()) && foe.contains_key(t));
        for (_, s) in self.approach.values() {
            taken.insert(*s);
        }
        let tick = w.tick;
        let mut out = Vec::new();
        let mine: Vec<WatchUnit> = w.units.iter().filter(|u| u.faction == side).cloned().collect();
        for u in &mine {
            let e = self.engage_of(&u.id);
            let post = *self.post.entry(u.id.clone()).or_insert(u.pos);
            let busy = u.next.is_some() || u.path_len > 0;
            // 手动包抄的连：到位了就发起进攻（目标没了就算完）
            if let Some(&t) = self.manual_attack.get(&u.id) {
                let mt = self.manual_at.get(&u.id).copied().unwrap_or(0);
                if !foe.contains_key(&t) {
                    self.manual_attack.remove(&u.id);
                } else if !busy && tick > mt + 3 {
                    self.manual_attack.remove(&u.id);
                    if hex_distance(u.pos, t) == 1 {
                        out.push(Order { unit: u.id.clone(), move_to: Some(t), ..Default::default() });
                        self.manual_at.insert(u.id.clone(), tick);
                        self.dest.insert(u.id.clone(), t);
                        continue;
                    }
                }
            }
            // 你手动下的命令还在执行：不接管（下完命令几回合内画面可能还没反映出来，也先不动）
            if let Some(&t) = self.manual_at.get(&u.id) {
                if busy || (u.bombard_target.is_some() && self.dest.get(&u.id) == u.bombard_target.as_ref()) || tick <= t + 3 {
                    continue;
                }
                self.manual_at.remove(&u.id);
                self.dest.remove(&u.id);
            }
            if e.stance == Stance::Manual {
                continue;
            }
            // 想要的动作：Some((目标格, 是不是炮击))；None = 不用动
            let want: Option<(Axial, bool)> = if u.kind == UnitKind::Artillery {
                // 射程内按规则挑目标
                let key = |c: Axial, d: i32| -> (i32, i64) {
                    let (st, art) = foe[&c];
                    let class = match e.art {
                        ArtPriority::Nearest => 0,
                        ArtPriority::EnemyArtillery => (!art) as i32,
                        ArtPriority::Support => (!c.neighbors().iter().any(|n| my_inf.contains(n))) as i32,
                        ArtPriority::Weakest => st as i32,
                    };
                    (class, d as i64 * 1000 + (c.q * 131 + c.r) as i64 % 1000)
                };
                let in_range = |c: &Axial| (2..=art_range).contains(&hex_distance(u.pos, *c));
                let best = foe.keys().filter(|c| in_range(c)).min_by_key(|c| key(**c, hex_distance(u.pos, **c))).copied();
                // 正在打的目标还在、而且不比最好的差一档：接着打，不来回换
                let cur = u.bombard_target.filter(|c| foe.contains_key(c) && in_range(c));
                let pick = match (cur, best) {
                    (Some(c), Some(b)) if key(c, 0).0 <= key(b, 0).0 => Some(c),
                    (_, b) => b,
                };
                match pick {
                    Some(c) => Some((c, true)),
                    None => {
                        // 射程内没有：追击 / 猎杀档往前挪
                        let reach = match e.stance {
                            Stance::Pursue => Some(PURSUE_LEASH + art_range),
                            Stance::Hunt => Some(i32::MAX),
                            _ => None,
                        };
                        let near = reach.and_then(|r| foe.keys().filter(|c| hex_distance(post, **c) <= r).min_by_key(|c| (hex_distance(u.pos, **c), c.q, c.r)).copied());
                        match near {
                            Some(c) => Some((c, false)), // 引擎会让炮兵走到射程内就开炮
                            None if e.stance == Stance::Pursue && u.pos != post => Some((post, false)),
                            None if e.stance == Stance::Hunt => Some((if side == Faction::Blue { w.hq_red } else { w.hq_blue }, false)),
                            None => None,
                        }
                    }
                }
            } else {
                // 够得着的目标：反击 = 相邻格；追击 = 阵位 4 格内；猎杀 = 身边 8 格内（都没有就最近的）
                let reach = |c: &Axial| match e.stance {
                    Stance::Retaliate => hex_distance(u.pos, *c) == 1,
                    Stance::Pursue => hex_distance(post, *c) <= PURSUE_LEASH,
                    Stance::Hunt => hex_distance(u.pos, *c) <= HUNT_SCAN,
                    _ => false,
                };
                let mine_cur = self.auto_target.get(&u.id).copied();
                // 不送死：敌军比（我 + 已经贴上去的友军）强太多就不主动去（已经贴着的照打，引擎反正会打起来）
                let sane = |c: &Axial| {
                    let friends = near_str.get(c).copied().unwrap_or(0.0) - if hex_distance(u.pos, *c) <= SUPPORT_R { u.strength } else { 0.0 };
                    foe[c].0 <= SUICIDE_ODDS * (u.strength + friends.max(0.0)) || hex_distance(u.pos, *c) == 1
                };
                let key = |c: &Axial| -> (i64, i32, i32, i32, i32) {
                    let (st, art) = foe[c];
                    let class = match e.inf {
                        InfPriority::Nearest => 0,
                        InfPriority::Weakest => (st / 10.0) as i64,
                        InfPriority::EnemyArtillery => (!art) as i64,
                        InfPriority::Outnumber => -((near_n.get(c).copied().unwrap_or(0) + assigned.get(c).copied().unwrap_or(0)) as i64),
                        InfPriority::Shelled => (!shelled.contains(c)) as i64,
                    };
                    // 自己正在打的不算挤占；别人已经派满了的往后排（以多打少放宽到两倍）
                    let cap = if e.inf == InfPriority::Outnumber { MAX_ATTACKERS * 2 } else { MAX_ATTACKERS };
                    let crowded = Some(*c) != mine_cur && assigned.get(c).copied().unwrap_or(0) >= cap;
                    (class, crowded as i32, hex_distance(u.pos, *c), c.q, c.r)
                };
                let mut target = foe.keys().filter(|c| reach(c) && sane(c)).min_by_key(|c| key(c)).copied();
                // 正在打的目标还在、而且不比最好的差一档：接着打，不来回换
                if let (Some(cur), Some(best)) = (mine_cur, target) {
                    if reach(&cur) && key(&cur).0 <= key(&best).0 {
                        target = Some(cur);
                    }
                }
                if target.is_none() && e.stance == Stance::Hunt {
                    target = foe.keys().filter(|c| sane(c)).min_by_key(|c| (hex_distance(u.pos, **c), c.q, c.r)).copied();
                }
                if let Some(c) = target {
                    if Some(c) != mine_cur {
                        if let Some(old) = mine_cur {
                            if let Some(n) = assigned.get_mut(&old) {
                                *n = n.saturating_sub(1);
                            }
                        }
                        *assigned.entry(c).or_default() += 1;
                    }
                }
                match target {
                    Some(c) => {
                        self.auto_target.insert(u.id.clone(), c);
                        Some((self.approach_goal(w, &foe, &mut taken, u, c), false))
                    }
                    None if matches!(e.stance, Stance::Retaliate | Stance::Pursue) && u.pos != post => Some((post, false)),
                    // 自由猎杀：一个敌人都看不到就往敌方大本营去找；看得见但单独打不过，先到离它 SUPPORT_R 格的地方集结，人够了再上
                    None if e.stance == Stance::Hunt => match foe.keys().min_by_key(|c| (hex_distance(u.pos, **c), c.q, c.r)).copied() {
                        None => Some((if side == Faction::Blue { w.hq_red } else { w.hq_blue }, false)),
                        Some(c) if hex_distance(u.pos, c) > SUPPORT_R => {
                            let mut stage = c;
                            for dq in -SUPPORT_R..=SUPPORT_R {
                                for dr in -SUPPORT_R..=SUPPORT_R {
                                    let a = Axial { q: c.q + dq, r: c.r + dr };
                                    if hex_distance(a, c) == SUPPORT_R && !foe.contains_key(&a) && (stage == c || (hex_distance(a, u.pos), a.q, a.r) < (hex_distance(stage, u.pos), stage.q, stage.r)) {
                                        stage = a;
                                    }
                                }
                            }
                            (stage != c).then_some((stage, false))
                        }
                        Some(_) => None,
                    },
                    None => None,
                }
            };
            if u.kind == UnitKind::Infantry && want.is_none_or(|(c, _)| !foe.contains_key(&c) && self.approach.get(&u.id).is_none_or(|(_, s)| *s != c)) {
                self.auto_target.remove(&u.id);
            }
            let Some((cell, fire)) = want else {
                self.auto_sent.remove(&u.id);
                continue;
            };
            // 已经在做这件事就不重复发；同一命令发了没动静，隔几回合再发一次
            let doing = if fire { u.bombard_target == Some(cell) } else { busy || u.pos == cell };
            if let Some(&(c, f, t)) = self.auto_sent.get(&u.id) {
                if c == cell && f == fire && (doing || tick < t + 5) {
                    continue;
                }
            } else if doing {
                continue;
            }
            self.auto_sent.insert(u.id.clone(), (cell, fire, tick));
            out.push(if fire { Order { unit: u.id.clone(), bombard: Some(cell), ..Default::default() } } else { Order { unit: u.id.clone(), move_to: Some(cell), ..Default::default() } });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(inf: usize, art: usize) -> WatchFrame {
        let mut w = WatchFrame { cols: 92, rows: 64, hq_blue: offset_to_axial(6, 32), hq_red: offset_to_axial(85, 31), ..Default::default() };
        for i in 0..inf + art {
            let kind = if i < inf { UnitKind::Infantry } else { UnitKind::Artillery };
            w.units.push(WatchUnit { id: format!("u{i}"), name: format!("u{i}"), faction: Faction::Blue, kind, pos: offset_to_axial(10 + (i % 5) as i32, 20 + (i / 5) as i32), strength: 100.0, next: None, path_len: 0, bombard_target: None, move_progress: 0, entrench: 0, deployed: false, org: org_max(kind), routing: false, supply: tpl(kind).max_supply });
        }
        w
    }

    fn cmd(w: &WatchFrame) -> Command {
        Command { test_side: Some(Faction::Blue), picked: w.units.iter().map(|u| u.id.clone()).collect(), ..Default::default() }
    }

    /// 每个连一个格子，不重复，全在图内
    fn check(w: &WatchFrame, p: &[(String, Axial)]) {
        assert_eq!(p.len(), w.units.len());
        let cells: HashSet<Axial> = p.iter().map(|x| x.1).collect();
        assert_eq!(cells.len(), p.len(), "有两个连分到同一格");
        let ids: HashSet<&String> = p.iter().map(|x| &x.0).collect();
        assert_eq!(ids.len(), p.len());
    }

    #[test]
    fn options_follow_mix() {
        assert_eq!(Formation::options(5, 0)[0], Formation::Line);
        assert_eq!(Formation::options(5, 2)[0], Formation::InfFront);
        assert_eq!(Formation::options(0, 3)[0], Formation::ArtLine);
        let w = frame(0, 4);
        let mut c = cmd(&w);
        c.formation = Some(Formation::Loose); // 纯炮兵用不了散开 → 退回炮兵线
        assert_eq!(c.effective_formation(&w), Formation::ArtLine);
    }

    #[test]
    fn line_drag_width_sets_columns() {
        let w = frame(12, 0);
        let c = cmd(&w);
        // 竖着拉一条 12 格长的线（蓝方朝东）：应排成一列 12 个，都在同一个 q 附近、正面朝东
        let a = hex_center(offset_to_axial(40, 20));
        let b = hex_center(offset_to_axial(40, 31));
        let p = c.line_plan(&w, a, b);
        check(&w, &p);
        let cols: HashSet<i32> = p.iter().map(|x| axial_to_offset(x.1).0).collect();
        assert!(cols.len() <= 2, "竖线应基本在同一列：{cols:?}");
        // 短线：变成多排
        let p2 = c.line_plan(&w, a, hex_center(offset_to_axial(40, 23)));
        check(&w, &p2);
        let cols2: HashSet<i32> = p2.iter().map(|x| axial_to_offset(x.1).0).collect();
        assert!(cols2.len() >= 3, "短线应排成好几排：{cols2:?}");
    }

    #[test]
    fn artillery_behind_infantry() {
        let w = frame(10, 5);
        let c = cmd(&w);
        let p = c.plan(&w, hex_center(offset_to_axial(40, 30)), Vec2::new(1.0, 0.0), None);
        check(&w, &p);
        let col = |id: &str| axial_to_offset(p.iter().find(|x| x.0 == id).unwrap().1).0;
        let inf_min = (0..10).map(|i| col(&format!("u{i}"))).min().unwrap();
        let art_max = (10..15).map(|i| col(&format!("u{i}"))).max().unwrap();
        assert!(art_max + 2 <= inf_min, "炮兵应在步兵后面（西边）至少两格：炮 {art_max} 步 {inf_min}");
    }

    /// 点一个连，按 G 逐级扩大到团、师、纵队；番号显示跟着变
    #[test]
    fn widen_climbs_the_chain() {
        let mut us = Vec::new();
        for (z, s, t) in [(4, 10, 1), (4, 10, 2), (4, 11, 1), (9, 25, 1)] {
            for k in 1..=3 {
                let mut u = unit(&format!("{z}-{s}-{t}-{k}"), Faction::Blue, UnitKind::Infantry, 10 + k, s + t, 100.0);
                u.name = format!("{z}纵{s}师{t}团 {k}连");
                us.push(u);
            }
        }
        let mut w = world(us);
        let mut c = cmd(&w);
        c.picked = ["4-10-1-2".to_string()].into_iter().collect();
        for (n, name) in [(3, "4纵10师1团"), (6, "4纵10师"), (9, "4纵"), (9, "4纵")] {
            c.widen(&w);
            assert_eq!((c.picked.len(), c.picked_name(&w).as_deref()), (n, Some(name)));
        }
        c.group_by_echelon(&w);
        assert_eq!((c.groups[0].name.as_str(), c.groups[0].ids.len(), c.groups[1].name.as_str()), ("4纵", 9, "9纵"));
        // 后到的连补进原来的队；你拿走的不会被塞回去
        c.groups[0].ids.clear();
        let mut late = unit("4-12-1-1", Faction::Blue, UnitKind::Infantry, 20, 20, 100.0);
        late.name = "4纵12师1团 1连".into();
        w.units.push(late);
        c.group_by_echelon(&w);
        assert_eq!(c.groups[0].ids, ["4-12-1-1"]);
    }

    /// 一个纵队一起走不拉成长线；一起打一个点时大部分在周围展开，不全挤向一格
    #[test]
    fn a_whole_column_moves_as_a_block() {
        let w = frame(135, 0);
        let mut c = cmd(&w);
        let p = c.plan(&w, hex_center(offset_to_axial(50, 32)), Vec2::new(1.0, 0.0), None);
        check(&w, &p);
        let rows: Vec<i32> = p.iter().map(|x| axial_to_offset(x.1).1).collect();
        assert!(rows.iter().max().unwrap() - rows.iter().min().unwrap() < 30);
        let mut w = w;
        w.units.push(unit("e", Faction::Red, UnitKind::Infantry, 50, 32, 100.0));
        c.order_to(&w, offset_to_axial(50, 32));
        let cells: HashSet<Axial> = c.dest.values().copied().collect();
        assert!(c.dest.len() == 135 && cells.len() >= 125, "{} 个目的地", cells.len());
    }

    #[test]
    fn auto_group_splits() {
        let w = frame(17, 3);
        let mut c = cmd(&w);
        c.auto_group(&w);
        let n: usize = c.groups[..4].iter().map(|g| g.ids.len()).sum();
        assert_eq!(n, 17);
        assert_eq!(c.groups[8].ids.len(), 3);
        c.picked = ["u0".to_string()].into_iter().collect();
        c.assign_group(5);
        assert_eq!(c.groups[5].ids, vec!["u0".to_string()]);
        assert_eq!(c.groups[..4].iter().map(|g| g.ids.len()).sum::<usize>(), 16);
    }

    fn unit(id: &str, f: Faction, kind: UnitKind, c: i32, r: i32, st: f64) -> WatchUnit {
        WatchUnit { id: id.into(), name: id.into(), faction: f, kind, pos: offset_to_axial(c, r), strength: st, next: None, path_len: 0, bombard_target: None, move_progress: 0, entrench: 0, deployed: false, org: org_max(kind), routing: false, supply: tpl(kind).max_supply }
    }

    fn world(units: Vec<WatchUnit>) -> WatchFrame {
        WatchFrame { tick: 100, cols: 92, rows: 64, hq_blue: offset_to_axial(6, 32), hq_red: offset_to_axial(85, 31), units, ..Default::default() }
    }

    fn cmd_for(st: Stance, art: ArtPriority, w: &WatchFrame) -> Command {
        let mut c = Command { test_side: Some(Faction::Blue), ..Default::default() };
        for u in w.units.iter().filter(|u| u.faction == Faction::Blue) {
            c.engage.insert(u.id.clone(), Engage { stance: st, art, ..Default::default() });
        }
        c
    }

    /// 这个连是不是在去打 `t`：直接冲 `t`，或者走向 `t` 旁边分到的包围位置
    fn attacks(c: &Command, o: &[Order], id: &str, t: Axial) -> bool {
        match target_of(o, id) {
            Some((None, Some(m))) => m == t || (hex_distance(m, t) == 1 && c.auto_target.get(id) == Some(&t)),
            _ => false,
        }
    }

    fn target_of(o: &[Order], id: &str) -> Option<(Option<Axial>, Option<Axial>)> {
        o.iter().find(|x| x.unit == id).map(|x| (x.bombard, x.move_to))
    }

    #[test]
    fn artillery_priorities() {
        // 我炮在 (20,30)；敌：近处步兵 (24,30) 兵力 100、远一点的炮兵 (27,30)、贴着我步兵的 (26,32)、残兵 (28,30) 兵力 5
        let w = world(vec![
            unit("gun", Faction::Blue, UnitKind::Artillery, 20, 30, 20.0),
            unit("my_inf", Faction::Blue, UnitKind::Infantry, 25, 32, 100.0),
            unit("e_near", Faction::Red, UnitKind::Infantry, 24, 30, 100.0),
            unit("e_art", Faction::Red, UnitKind::Artillery, 27, 30, 20.0),
            unit("e_fight", Faction::Red, UnitKind::Infantry, 26, 32, 80.0),
            unit("e_weak", Faction::Red, UnitKind::Infantry, 28, 30, 5.0),
        ]);
        let cases = [
            (ArtPriority::Nearest, offset_to_axial(24, 30)),
            (ArtPriority::EnemyArtillery, offset_to_axial(27, 30)),
            (ArtPriority::Support, offset_to_axial(26, 32)),
            (ArtPriority::Weakest, offset_to_axial(28, 30)),
        ];
        for (p, want) in cases {
            let mut c = cmd_for(Stance::FireOnly, p, &w);
            let o = c.auto_orders(&w, Faction::Blue);
            assert_eq!(target_of(&o, "gun"), Some((Some(want), None)), "{p:?}");
            // 只开火：步兵不冲
            assert!(target_of(&o, "my_inf").is_none());
        }
        // 手动档：炮兵也不动
        let mut c = cmd_for(Stance::Manual, ArtPriority::Nearest, &w);
        assert!(c.auto_orders(&w, Faction::Blue).is_empty());
    }

    #[test]
    fn retaliate_and_return() {
        let mut w = world(vec![unit("i", Faction::Blue, UnitKind::Infantry, 30, 30, 100.0), unit("e", Faction::Red, UnitKind::Infantry, 31, 30, 50.0)]);
        let mut c = cmd_for(Stance::Retaliate, ArtPriority::Nearest, &w);
        let o = c.auto_orders(&w, Faction::Blue);
        assert_eq!(target_of(&o, "i"), Some((None, Some(offset_to_axial(31, 30)))), "贴脸的敌人应该冲上去打");
        // 打赢推进到 (31,30)、敌人没了：回阵位 (30,30)
        w.units = vec![unit("i", Faction::Blue, UnitKind::Infantry, 31, 30, 90.0)];
        w.tick += 1;
        let o = c.auto_orders(&w, Faction::Blue);
        assert_eq!(target_of(&o, "i"), Some((None, Some(offset_to_axial(30, 30)))), "打完应回阵位");
        // 敌人在 3 格外：就地反击不追
        let w2 = world(vec![unit("i", Faction::Blue, UnitKind::Infantry, 30, 30, 100.0), unit("e", Faction::Red, UnitKind::Infantry, 33, 30, 50.0)]);
        let mut c2 = cmd_for(Stance::Retaliate, ArtPriority::Nearest, &w2);
        assert!(c2.auto_orders(&w2, Faction::Blue).is_empty());
        // 有限追击：4 格内追，6 格外不追
        let mut c3 = cmd_for(Stance::Pursue, ArtPriority::Nearest, &w2);
        let o3 = c3.auto_orders(&w2, Faction::Blue);
        assert!(attacks(&c3, &o3, "i", offset_to_axial(33, 30)));
        let w3 = world(vec![unit("i", Faction::Blue, UnitKind::Infantry, 30, 30, 100.0), unit("e", Faction::Red, UnitKind::Infantry, 36, 30, 50.0)]);
        let mut c4 = cmd_for(Stance::Pursue, ArtPriority::Nearest, &w3);
        assert!(c4.auto_orders(&w3, Faction::Blue).is_empty());
        // 自由猎杀：多远都去
        let mut c5 = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w3);
        let o5 = c5.auto_orders(&w3, Faction::Blue);
        assert!(attacks(&c5, &o5, "i", offset_to_axial(36, 30)));
    }

    /// 运输队：和战斗部队一起选中就剔除；单独选中时右键部队送货、右键空地停过去
    #[test]
    fn transports_take_their_own_orders() {
        let w = world(vec![
            unit("b1", Faction::Blue, UnitKind::Infantry, 10, 20, 100.0),
            unit("t1", Faction::Blue, UnitKind::Transport, 5, 20, 100.0),
            unit("t2", Faction::Blue, UnitKind::Transport, 5, 21, 100.0),
        ]);
        let mut c = cmd(&w);
        c.pick_all(&w);
        c.drop_carts(&w);
        assert_eq!(c.picked.iter().collect::<Vec<_>>(), ["b1"]);
        assert!(c.cart_orders(&w, offset_to_axial(12, 20)).is_none());
        c.picked = ["t1", "t2"].iter().map(|s| s.to_string()).collect();
        c.drop_carts(&w);
        assert_eq!(c.picked.len(), 2);
        let o = c.cart_orders(&w, offset_to_axial(10, 20)).unwrap();
        assert!(o.len() == 2 && o.iter().all(|x| x.deliver.as_deref() == Some("b1")));
        let o = c.cart_orders(&w, offset_to_axial(7, 20)).unwrap();
        assert!(o.iter().all(|x| x.deliver.is_none() && x.move_to == Some(offset_to_axial(7, 20))));
    }

    /// T：停着的连各自朝鼠标那格挖，走着的不下令
    #[test]
    fn dig_key_faces_the_cursor() {
        let mut moving = unit("b2", Faction::Blue, UnitKind::Infantry, 12, 20, 100.0);
        moving.path_len = 3;
        let w = world(vec![unit("b1", Faction::Blue, UnitKind::Infantry, 10, 20, 100.0), moving]);
        let mut c = cmd(&w);
        c.picked = ["b1", "b2"].iter().map(|s| s.to_string()).collect();
        let t = offset_to_axial(5, 20);
        let o = c.dig_orders(&w, t);
        assert_eq!(o.len(), 1);
        assert_eq!((o[0].unit.as_str(), o[0].dig), ("b1", hex_dir_toward(offset_to_axial(10, 20), t).map(|d| d as i32)));
    }

    #[test]
    fn manual_order_wins() {
        let mut w = world(vec![unit("i", Faction::Blue, UnitKind::Infantry, 30, 30, 100.0), unit("e", Faction::Red, UnitKind::Infantry, 31, 30, 50.0)]);
        let mut c = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w);
        c.last_tick = w.tick;
        c.picked = ["i".to_string()].into_iter().collect();
        // 手动让它往回走（不打）：执行中自动不接管
        c.order_to(&w, offset_to_axial(20, 30));
        w.units[0].next = Some(offset_to_axial(29, 30));
        w.units[0].path_len = 9;
        w.tick += 5;
        assert!(c.auto_orders(&w, Faction::Blue).is_empty(), "手动命令执行中不该被接管");
        // 走到了：以新位置为阵位，猎杀档接着去打
        w.units[0].pos = offset_to_axial(20, 30);
        w.units[0].next = None;
        w.units[0].path_len = 0;
        w.tick += 5;
        let o = c.auto_orders(&w, Faction::Blue);
        assert!(attacks(&c, &o, "i", offset_to_axial(31, 30)));
        assert_eq!(c.post.get("i"), Some(&offset_to_axial(20, 30)));
        // 全军猎杀：所有连都切过去
        let mut c2 = cmd_for(Stance::FireOnly, ArtPriority::Nearest, &w);
        c2.all_hunt(&w);
        assert_eq!(c2.engage_of("i").stance, Stance::Hunt);
    }

    #[test]
    fn infantry_priorities() {
        // 我步兵在 (30,30)，猎杀档；敌：近处 (32,30) 80、残兵 (34,30) 10、炮兵 (35,30)、被我炮轰的 (33,33) 80
        let mut gun = unit("gun", Faction::Blue, UnitKind::Artillery, 25, 33, 20.0);
        gun.bombard_target = Some(offset_to_axial(33, 33));
        let base = vec![
            unit("i", Faction::Blue, UnitKind::Infantry, 30, 30, 100.0),
            gun,
            unit("e_near", Faction::Red, UnitKind::Infantry, 32, 30, 80.0),
            unit("e_weak", Faction::Red, UnitKind::Infantry, 34, 30, 10.0),
            unit("e_art", Faction::Red, UnitKind::Artillery, 35, 30, 20.0),
            unit("e_shell", Faction::Red, UnitKind::Infantry, 33, 33, 80.0),
        ];
        let w = world(base.clone());
        for (p, want) in [
            (InfPriority::Nearest, (32, 30)),
            (InfPriority::Weakest, (34, 30)),
            (InfPriority::EnemyArtillery, (35, 30)),
            (InfPriority::Shelled, (33, 33)),
        ] {
            let mut c = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w);
            for e in c.engage.values_mut() {
                e.inf = p;
            }
            let o = c.auto_orders(&w, Faction::Blue);
            assert!(attacks(&c, &o, "i", offset_to_axial(want.0, want.1)), "{p:?}：{:?}", target_of(&o, "i"));
        }
        // 以多打少：两个友军已经贴着 (34,30)，就去那里
        let mut v = base.clone();
        let tw = offset_to_axial(34, 30).neighbors();
        for (k, n) in [tw[1], tw[5]].into_iter().enumerate() {
            let mut f = unit(&format!("f{k}"), Faction::Blue, UnitKind::Infantry, 0, 0, 100.0);
            f.pos = n;
            v.push(f);
        }
        let w2 = world(v);
        let mut c = cmd_for(Stance::Manual, ArtPriority::Nearest, &w2);
        c.engage.insert("i".into(), Engage { stance: Stance::Hunt, inf: InfPriority::Outnumber, ..Default::default() });
        let o = c.auto_orders(&w2, Faction::Blue);
        let _ = &o;
        let t = *c.auto_target.get("i").expect("应该有目标");
        let best = w2.units.iter().filter(|u| u.faction == Faction::Red).map(|u| near_count(&w2, u.pos)).max().unwrap();
        assert!(best >= 2 && near_count(&w2, t) == best, "以多打少应去友军围得最多的格：{t:?}（围了 {}，最多 {best}）", near_count(&w2, t));
    }

    fn near_count(w: &WatchFrame, c: Axial) -> usize {
        w.units.iter().filter(|u| u.faction == Faction::Blue && u.kind == UnitKind::Infantry && hex_distance(u.pos, c) == 1).count()
    }

    #[test]
    fn crowding_and_no_suicide() {
        // 5 个步兵、两个敌人：最多 3 个打同一个，其余去另一个
        let mut v: Vec<WatchUnit> = (0..5).map(|k| unit(&format!("i{k}"), Faction::Blue, UnitKind::Infantry, 30, 26 + k * 2, 100.0)).collect();
        v.push(unit("a", Faction::Red, UnitKind::Infantry, 33, 30, 50.0));
        v.push(unit("b", Faction::Red, UnitKind::Infantry, 36, 30, 50.0));
        let w = world(v);
        let mut c = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w);
        let o = c.auto_orders(&w, Faction::Blue);
        let on_a = o.iter().filter(|x| x.move_to == Some(offset_to_axial(33, 30))).count();
        assert!(on_a <= MAX_ATTACKERS, "一个目标派了 {on_a} 个连");
        assert_eq!(o.len(), 5);
        // 不送死：一个残连（20）不去打 3 格外的满编堆（300）
        let w2 = world(vec![
            unit("i", Faction::Blue, UnitKind::Infantry, 30, 30, 20.0),
            unit("e1", Faction::Red, UnitKind::Infantry, 33, 30, 100.0),
            unit("e2", Faction::Red, UnitKind::Infantry, 33, 30, 100.0),
            unit("e3", Faction::Red, UnitKind::Infantry, 33, 30, 100.0),
        ]);
        let mut c2 = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w2);
        let o2 = c2.auto_orders(&w2, Faction::Blue);
        assert!(target_of(&o2, "i").is_none_or(|t| t.1 != Some(offset_to_axial(33, 30))), "残连不该去送死");
        // 远处的强敌：先到 3 格外集结，不贴上去
        let w3 = world(vec![
            unit("i", Faction::Blue, UnitKind::Infantry, 20, 30, 20.0),
            unit("e1", Faction::Red, UnitKind::Infantry, 33, 30, 300.0),
        ]);
        let mut c3 = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w3);
        let t3 = target_of(&c3.auto_orders(&w3, Faction::Blue), "i").and_then(|t| t.1).expect("应该去集结");
        assert_eq!(hex_distance(t3, offset_to_axial(33, 30)), SUPPORT_R);
        // 一个敌人都看不到：往敌方大本营去找
        let w4 = world(vec![unit("i", Faction::Blue, UnitKind::Infantry, 20, 30, 100.0)]);
        let mut c4 = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w4);
        assert_eq!(target_of(&c4.auto_orders(&w4, Faction::Blue), "i"), Some((None, Some(w4.hq_red))));
    }

    #[test]
    fn surround_spreads_and_flanks() {
        // 敌人在 (40,30)，正面（西）挖满工事；4 个步兵从西边来：应各占一面，优先绕到东边没工事的背面
        let target = offset_to_axial(40, 30);
        let mut v: Vec<WatchUnit> = (0..4).map(|k| unit(&format!("i{k}"), Faction::Blue, UnitKind::Infantry, 34, 27 + k * 2, 100.0)).collect();
        v.push(unit("e", Faction::Red, UnitKind::Infantry, 40, 30, 60.0));
        let mut w = world(v);
        w.tile_trench = vec![0; (w.cols * w.rows) as usize];
        let (c, r) = axial_to_offset(target);
        let west = hex_dir_toward(target, offset_to_axial(39, 30)).unwrap();
        w.tile_trench[(r * w.cols + c) as usize] = (ENTRENCH_MAX as u64) << (8 * west);
        let mut cmd = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w);
        let o = cmd.auto_orders(&w, Faction::Blue);
        let goals: Vec<Axial> = o.iter().filter_map(|x| x.move_to).collect();
        assert_eq!(goals.len(), 4);
        let set: HashSet<Axial> = goals.iter().copied().collect();
        assert_eq!(set.len(), goals.len(), "包围位置重复了：{goals:?}");
        for g in &goals {
            assert_eq!(hex_distance(*g, target), 1, "应该去目标旁边：{g:?}");
        }
        // 背面（工事护不到的）只有 3 格：先占满背面，第 4 个才去正面
        let back = goals.iter().filter(|g| trench_toward(&w, target, **g) == 0).count();
        assert_eq!(back, 3, "应该先绕到工事背面：{goals:?}");
        // 到位了（贴着目标）就直接打
        let mut w2 = w.clone();
        w2.units[0].pos = goals[0];
        w2.tick += 1;
        let mut cmd2 = cmd_for(Stance::Hunt, ArtPriority::Nearest, &w2);
        let o2 = cmd2.auto_orders(&w2, Faction::Blue);
        assert_eq!(target_of(&o2, "i0"), Some((None, Some(target))));
        // 手动右键打：步兵分头包抄，到位后自动进攻
        let mut m = cmd_for(Stance::Manual, ArtPriority::Nearest, &w);
        m.picked = (0..4).map(|k| format!("i{k}")).collect();
        m.order_to(&w, target);
        let slot = m.dest["i0"];
        assert_eq!(hex_distance(slot, target), 1);
        let mut w3 = w.clone();
        w3.units[0].pos = slot;
        w3.tick += 10;
        let o3 = m.auto_orders(&w3, Faction::Blue);
        assert_eq!(target_of(&o3, "i0"), Some((None, Some(target))), "到位后应自动进攻");
    }
}
