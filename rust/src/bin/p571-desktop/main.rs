//! Project 571 桌面观战程序（egui / eframe，跨平台：macOS / Windows / Linux）。
//!
//! 本程序只负责显示与操作，不运行游戏规则。启动后默认进入联网大厅（连 571 官方对战服务器，可换服务器）：
//! 看房间列表、新建房间（房主设座位：等人 / 服务器 AI / 本机程序，定速度后开局）、进房观战（房主可调速 / 暂停）。
//! 大厅里也可以选“本机对战”，即下面的本机模式：
//!   - 游戏本体是独立进程 `p571-match --host`（由本程序启动，也可用 --connect 连接已在运行的本体）；
//!   - 蓝红双方各由一个独立的指挥官进程指挥（由本体启动）；
//!   - 本程序以“观众”身份连入本体：每回合收到完整局面，暂停 / 倍速 / 单步 / 重开 / 换流派作为控制命令发给本体。
//!
//! 编译与运行：
//!   cargo build --release
//!   ./target/release/p571-desktop
//!
//! 视图：默认 3D 战场（钢铁雄心 3 风格立体兵牌，见 view3d.rs），顶栏可切回 2D。
//! 操作：左键拖动平移，右键拖动旋转 / 俯仰（3D；2D 里亲手指挥时是平移），滚轮 / 触控板捏合缩放，点击格子查看驻军；
//! WASD / 方向键平移，Q / E 旋转、R 复位视角（3D），空格暂停 / 继续，N 单步，F 适配全图。
//! 亲手指挥（单机模式或坐进服务器座位）：左键点选 / 框选己方部队，选中后右键下命令；没选中时右键拖动照样转镜头。
//!
//! 启动参数（都可省略）：
//!   --size 100 --blue encircle --red counter（自带 AI 的 ID） --speed 100（每回合毫秒）--play（启动即开始）
//!   --blue-cmd "<命令>" / --red-cmd "<命令>"：该方改由你自己的指挥官程序指挥
//!   --2d：启动时用 2D 视图
//!   --view blue|red：以某一方视角（战争迷雾）启动，默认全知
//!   --record 演示.mp4 [--record-secs 45] [--record-size 1920x1080] [--record-until-end] [--window 1512x850]：把窗口画面录成视频（需要 ffmpeg），录完自动退出
//!   --demo：自动演示（启动即开打，镜头自动巡游；动鼠标即交还手动控制）
//!   --cam-hq：镜头站在（--view 那一方）己方大本营身后往敌方看；--cam-yaw <度>：自定镜头朝向
//!   --connect 127.0.0.1:5800：不启动本体，连接一个已在运行的 `p571-match --host`
//!   --server 地址:端口：大厅默认连的对战服务器（默认 571 官方服务器）
//!   --watch 房间名：启动后直接进对战服务器的这个房间观战（配合 --view red 以红方视角）
//!   --replay 文件.p571：打开复盘（可配 --speed 每回合毫秒、--record 录成视频；对局中点“导出复盘”存下的文件，默认在 ~/Documents/p571复盘）
//!   --solo <AI>：启动直接进单机模式（你亲手指挥，对手是这个 AI；--view red 打红方，--size 规模）
//!   --solo-me <AI>：配合 --solo，单机观战：我方也交给这个 AI（全知画面 + 右边显示双方指挥链）
//!   --replay-tick <回合>：配合 --replay，打开后跳到该回合并暂停（配合 --screenshot 截关键回合）
//!   --chain-pick <编队名>：启动后在指挥链面板里选中蓝方的这个编队，地图上高亮它的部队（右边面板也可以直接点）
//!   --rules：启动时打开规则窗口（规则页编译在程序里，不联网也能看）
//!   --local：跳过大厅，直接本机对战（给了 --play / --demo / --record / --connect / --blue-cmd 等本机参数时也是）

use eframe::egui::{self, epaint::Mesh, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use project571_rs::arena::{all_builtin_ais, builtin_ai_name, ClientMsg, Control, ServerMsg, WatchFrame, WatchUnit};
use project571_rs::engine::*;
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

mod command;
mod hud;
mod lobby;
mod replay;
mod commentary_ui;
mod flag;
mod landscape;
mod overlay;
mod rules;
mod solo;
mod view3d;
use lobby::{speed_label, LobbyUi, SPEEDS};
use std::sync::atomic::{AtomicBool, Ordering};

const HEX: f32 = 10.0; // 世界坐标里一格的“半径”（尖顶六角格中心到顶点）
const SQRT3: f32 = 1.732_050_8;

const BG: Color32 = Color32::from_rgb(13, 17, 23);
const TILE_BLUE: Color32 = Color32::from_rgb(33, 54, 82);
const TILE_RED: Color32 = Color32::from_rgb(62, 36, 44);
/// 谁的势力范围都不算（离双方都太远、或两边一样近）的格子。
const TILE_NEUTRAL: Color32 = Color32::from_rgb(40, 42, 46);
/// 势力范围（像领海）：每方从自己的战斗单位向外辐射这么多格；两边都够得着的格子归更近的一方，一样近算中间线。
const TERRITORY_RANGE: i32 = VISION_RANGE;

/// 地图归属按「领海」算，不看谁踩过：每格到双方最近战斗单位的距离，近的一方占，等距或都超出 TERRITORY_RANGE 为中立。
/// 视角模式下只用这一方看得见的敌军。返回每格 b'b' / b'r'、b't'（两边一样近的中间线）、b'n'（谁都够不着）。
fn territory(w: &WatchFrame, mask: &Option<Vec<bool>>, persp: Option<Faction>) -> Vec<u8> {
    let (cols, rows) = (w.cols, w.rows);
    let n = (cols * rows).max(0) as usize;
    let cap = TERRITORY_RANGE + 1;
    let mut dist = [vec![cap; n], vec![cap; n]];
    for (k, f) in [Faction::Blue, Faction::Red].into_iter().enumerate() {
        let mut q = std::collections::VecDeque::new();
        for u in w.units.iter().filter(|u| u.faction == f && is_combat(u.kind) && unit_shown(mask, persp, cols, rows, u)) {
            let (c, r) = axial_to_offset(u.pos);
            if c >= 0 && r >= 0 && c < cols && r < rows {
                let i = (r * cols + c) as usize;
                if dist[k][i] != 0 {
                    dist[k][i] = 0;
                    q.push_back(u.pos);
                }
            }
        }
        while let Some(p) = q.pop_front() {
            let (c, r) = axial_to_offset(p);
            let d = dist[k][(r * cols + c) as usize];
            if d + 1 >= cap {
                continue;
            }
            for nb in p.neighbors() {
                let (nc, nr) = axial_to_offset(nb);
                if nc < 0 || nr < 0 || nc >= cols || nr >= rows {
                    continue;
                }
                let i = (nr * cols + nc) as usize;
                if dist[k][i] > d + 1 {
                    dist[k][i] = d + 1;
                    q.push_back(nb);
                }
            }
        }
    }
    (0..n)
        .map(|i| {
            let (b, r) = (dist[0][i], dist[1][i]);
            if b < r && b < cap {
                b'b'
            } else if r < b && r < cap {
                b'r'
            } else if b == r && b < cap {
                b't'
            } else {
                b'n'
            }
        })
        .collect()
}
const GRID: Color32 = Color32::from_rgb(40, 54, 72);
const FRONT: Color32 = Color32::from_rgb(248, 250, 252);
const ART: Color32 = Color32::from_rgb(253, 186, 116);
const ORANGE: Color32 = Color32::from_rgb(249, 115, 22);
const YELLOW: Color32 = Color32::from_rgb(250, 204, 21);
const SELECT: Color32 = Color32::from_rgb(253, 224, 71);
/// 组织度条的绿色。
const ORG_GREEN: Color32 = Color32::from_rgb(74, 222, 128);
/// 补给条的黄色。
const SUPPLY_YELLOW: Color32 = Color32::from_rgb(234, 179, 8);
/// 指挥链面板里点中的编队：地图上高亮它的全部部队
const CHAIN_HL: Color32 = Color32::from_rgb(90, 225, 255);
const ERROR: Color32 = Color32::from_rgb(255, 120, 120);

// ---------------------------------------------------------------- 补间动画

/// 一个连的显示状态：插值后的位置（世界坐标）与兵力、透明度（阵亡淡出）。
pub(crate) struct Disp {
    pub u: WatchUnit,
    pub at: Vec2,
    pub alpha: f32,
    /// 正在两格之间（不在格心），单独画，不与同格部队叠在一起
    pub moving: bool,
}

/// 局面每回合才来一份；两份之间按“上次显示的状态 → 新目标状态”插值，让移动、掉血、阵亡都连续。
#[derive(Default)]
struct Anim {
    prev: HashMap<String, (Vec2, f64)>,
    dying: Vec<(WatchUnit, Vec2)>,
    start: Option<Instant>,
    len: f32,
    last_arrival: Option<Instant>,
    interval: f32,
}

/// 按行军进度把兵牌放在当前格与下一格之间。
fn target_pos(u: &WatchUnit) -> Vec2 {
    let c = hex_center(u.pos);
    match u.next {
        Some(n) if u.bombard_target.is_none() && hex_distance(u.pos, n) == 1 => {
            c + (hex_center(n) - c) * (u.move_progress as f32 / HEX_MOVE_COST as f32).clamp(0.0, 0.92)
        }
        _ => c,
    }
}

impl Anim {
    /// 本次过渡的进度 0..1。
    fn t(&self) -> f32 {
        match self.start {
            Some(s) => (s.elapsed().as_secs_f32() / self.len.max(0.01)).clamp(0.0, 1.0),
            None => 1.0,
        }
    }

    fn visual(&self, u: &WatchUnit, t: f32) -> (Vec2, f64) {
        let (tp, ts) = (target_pos(u), u.strength);
        match self.prev.get(&u.id) {
            Some(&(p, s)) => (p + (tp - p) * t, s + (ts - s) * t as f64),
            None => (tp, ts),
        }
    }

    /// 新局面到达：以当前显示状态为起点开始下一段过渡。
    fn on_frame(&mut self, old: Option<&WatchFrame>, new: &WatchFrame) {
        // 同一回合的补发画面（如下令后单机回传的一帧）：不重启动画，也不计入回合间隔，否则兵牌会走走停停
        if old.is_some_and(|o| o.tick == new.tick && o.cols == new.cols && o.rows == new.rows) {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.last_arrival {
            let dt = (now - last).as_secs_f32();
            self.interval = if self.interval == 0.0 { dt } else { self.interval * 0.7 + dt * 0.3 };
        }
        self.last_arrival = Some(now);
        let t = self.t();
        let mut prev = HashMap::new();
        let mut dying = Vec::new();
        if let Some(old) = old.filter(|o| o.cols == new.cols && o.rows == new.rows && new.tick >= o.tick) {
            let alive: std::collections::HashSet<&str> = new.units.iter().map(|u| u.id.as_str()).collect();
            for u in &old.units {
                let (p, st) = self.visual(u, t);
                if alive.contains(u.id.as_str()) {
                    prev.insert(u.id.clone(), (p, st));
                } else {
                    dying.push((u.clone(), p));
                }
            }
        }
        self.prev = prev;
        self.dying = dying;
        let tick_s = (new.tick_ms as f32 / 1000.0).max(0.03);
        let measured = if self.interval > 0.0 { self.interval } else { tick_s };
        self.len = measured.min(tick_s).clamp(0.03, 1.0);
        self.start = Some(now);
    }

    fn animating(&self) -> bool {
        self.t() < 1.0
    }
}

impl App {
    /// 本帧要画的全部部队（插值后），含正在淡出的阵亡部队。
    pub(crate) fn display_units(&self) -> Vec<Disp> {
        let Some(w) = &self.frame else { return Vec::new() };
        let t = self.anim.t();
        let mut v: Vec<Disp> = w
            .units
            .iter()
            .map(|u| {
                let (at, st) = self.anim.visual(u, t);
                let moving = (at - hex_center(u.pos)).length() > 0.8;
                Disp { u: WatchUnit { strength: st, ..u.clone() }, at, alpha: 1.0, moving }
            })
            .collect();
        if t < 1.0 {
            for (u, p) in &self.anim.dying {
                v.push(Disp { u: WatchUnit { strength: 0.0, ..u.clone() }, at: *p, alpha: 1.0 - t, moving: true });
            }
        }
        v
    }
}

/// 当前视角下的视野掩码（全知视角返回 None）。
fn sight_mask(w: &WatchFrame, persp: Option<Faction>) -> Option<Vec<bool>> {
    Some(w.seen_by(persp?))
}

/// 指挥官的显示名：自带 AI 写它的原名，外部指挥官写它自报的名字。
fn commander_name(id: &str, reported: &str) -> String {
    match builtin_ai_name(id) {
        Some(name) => name.to_string(),
        _ if !reported.is_empty() => builtin_ai_name(reported).unwrap_or(reported).to_string(),
        _ => "未连接".to_string(),
    }
}

#[cfg(test)]
mod commander_name_tests {
    use super::commander_name;

    #[test]
    fn shows_concrete_commander() {
        // 外部指挥官：写自报的名字，不写“自定义指挥官”
        assert_eq!(commander_name("", "Gemini"), "Gemini");
        // 自带 AI 写原名；旧难度档 ID 也显示原名
        assert_eq!(commander_name("counter", ""), "机动防御·集火反击");
        assert_eq!(commander_name("hard", ""), "合围歼灭");
        assert_eq!(commander_name("", ""), "未连接");
    }
}

/// 某格在当前视角下是否看得见。
fn seen_at(mask: &Option<Vec<bool>>, cols: i32, rows: i32, a: Axial) -> bool {
    match mask {
        None => true,
        Some(m) => {
            let (c, r) = axial_to_offset(a);
            c >= 0 && r >= 0 && c < cols && r < rows && m[(r * cols + c) as usize]
        }
    }
}

/// 某个连在当前视角下是否显示：己方总显示，敌方只在视野内显示。
fn unit_shown(mask: &Option<Vec<bool>>, persp: Option<Faction>, cols: i32, rows: i32, u: &WatchUnit) -> bool {
    persp.is_none_or(|f| u.faction == f) || seen_at(mask, cols, rows, u.pos)
}

/// 迷雾里的格子压暗。
/// 画面是不是在夜里：看录像里记的视野，旧录像（没有昼夜）一直是 10 格，按白天画。
fn at_night(w: &WatchFrame) -> bool {
    w.vision_range > 0 && w.vision_range < VISION_RANGE
}

/// 夜里的地面：压暗、偏蓝。
fn moonlit(c: Color32) -> Color32 {
    Color32::from_rgb((c.r() as f32 * 0.50) as u8, (c.g() as f32 * 0.56) as u8, (c.b() as f32 * 0.78) as u8)
}

/// 如“夜晚，视野 4 格”。
fn daylight(w: &WatchFrame) -> String {
    format!("{}，视野 {} 格", if at_night(w) { "夜晚" } else { "白天" }, w.vision_range)
}

fn fogged(c: Color32) -> Color32 {
    Color32::from_rgb((c.r() as f32 * 0.42) as u8, (c.g() as f32 * 0.42) as u8, (c.b() as f32 * 0.46) as u8)
}

/// 6 个邻格方向，与 `corner(k)`、`corner(k+1)` 构成的边一一对应。
const EDGE_DIRS: [(i32, i32); 6] = [(1, 0), (0, 1), (-1, 1), (-1, 0), (0, -1), (1, -1)];

fn hex_center(a: Axial) -> Vec2 {
    Vec2::new(HEX * SQRT3 * (a.q as f32 + a.r as f32 / 2.0), HEX * 1.5 * a.r as f32)
}

fn corner(k: usize) -> Vec2 {
    let ang = (60.0 * k as f32 - 30.0).to_radians();
    Vec2::new(ang.cos(), ang.sin())
}

/// 世界坐标 → 最近的六角格（立方坐标取整）。
fn pixel_to_axial(p: Vec2) -> Axial {
    let q = (SQRT3 / 3.0 * p.x - p.y / 3.0) / HEX;
    let r = (2.0 / 3.0 * p.y) / HEX;
    let s = -q - r;
    let (mut rq, mut rr, rs) = (q.round(), r.round(), s.round());
    let (dq, dr, ds) = ((rq - q).abs(), (rr - r).abs(), (rs - s).abs());
    if dq > dr && dq > ds {
        rq = -rr - rs;
    } else if dr > ds {
        rr = -rq - rs;
    }
    Axial { q: rq as i32, r: rr as i32 }
}

struct Camera {
    /// 战役图：列是南→北，画面转 90° 变成上北下南
    north_up: bool,
    center: Vec2, // 视口中心对应的世界坐标
    zoom: f32,    // 每个世界单位对应多少屏幕像素
}

impl Camera {
    fn to_screen(&self, rect: Rect, w: Vec2) -> Pos2 {
        rect.center() + self.turn(w - self.center) * self.zoom
    }
    fn to_world(&self, rect: Rect, s: Pos2) -> Vec2 {
        self.unturn((s - rect.center()) / self.zoom) + self.center
    }
    /// 世界方向 → 屏幕方向，以及反过来。
    fn turn(&self, v: Vec2) -> Vec2 {
        if self.north_up { Vec2::new(v.y, -v.x) } else { v }
    }
    fn unturn(&self, v: Vec2) -> Vec2 {
        if self.north_up { Vec2::new(-v.y, v.x) } else { v }
    }
}

// ---------------------------------------------------------------- 与游戏本体的连接

/// 与本程序同目录的另一个程序（如 p571-match）。
fn sibling(name: &str) -> io::Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    let p = exe.with_file_name(if cfg!(windows) { format!("{name}.exe") } else { name.to_string() });
    if p.exists() {
        Ok(p)
    } else {
        Err(io::Error::new(io::ErrorKind::NotFound, format!("找不到 {}，请先在 rust/ 下运行 cargo build --release", p.display())))
    }
}

/// 启动游戏本体（主机模式），读第一行 `P571_HOST <地址>` 得到观众端口。
fn spawn_host(o: &Opts) -> io::Result<(Child, String)> {
    let mut cmd = Command::new(sibling("p571-match")?);
    cmd.args(["--host", "--port", "0", "--exit-when-alone"])
        .args(["--size", &o.size.to_string(), "--tick-ms", &(o.speed_ms as u64).to_string()])
        .args(["--blue-ai", o.blue.as_str(), "--red-ai", o.red.as_str()]);
    if let Some(c) = &o.blue_cmd {
        cmd.args(["--blue", c]);
    }
    if let Some(c) = &o.red_cmd {
        cmd.args(["--red", c]);
    }
    if let Some(c) = o.campaign {
        cmd.args(["--campaign", c.id]);
    }
    if o.play {
        cmd.arg("--play");
    }
    let mut child = cmd.stdout(Stdio::piped()).spawn()?;
    let mut out = BufReader::new(child.stdout.take().expect("stdout"));
    let mut line = String::new();
    out.read_line(&mut line)?;
    let Some(addr) = line.trim().strip_prefix("P571_HOST ").map(str::to_string) else {
        let _ = child.kill();
        return Err(io::Error::other(format!("游戏本体没有报告端口：{line:?}")));
    };
    // 继续转发本体（和它启动的指挥官）的输出，避免管道写满卡住它们
    std::thread::spawn(move || {
        let mut l = String::new();
        while out.read_line(&mut l).map(|n| n > 0).unwrap_or(false) {
            print!("{l}");
            l.clear();
        }
    });
    Ok((child, addr))
}

/// 观众连接：读线程把最新局面放进 `latest`，界面线程取用；控制命令直接写 socket。
struct Link {
    addr: String,
    /// 连游戏本体 / 服务器时是 socket；放复盘时为 None，控制命令改发给复盘线程
    writer: Option<TcpStream>,
    /// 录下收到的每一帧，用来导出复盘和战报
    tape: Arc<Mutex<replay::Tape>>,
    /// 放复盘：控制通道与进度
    replay: Option<(std::sync::mpsc::Sender<replay::Cmd>, Arc<Mutex<replay::Progress>>)>,
    latest: Arc<Mutex<Option<Arc<WatchFrame>>>>,
    lost: Arc<Mutex<Option<String>>>,
    child: Option<Child>,
    /// 对战服务器的房间里，本连接是不是房主（本机模式下恒为真：随便控制）。
    owner: Arc<AtomicBool>,
    /// 对战服务器上观战所选的视角
    side: Faction,
    /// 单机模式：控制命令发给本程序里的单机线程
    solo: Option<std::sync::mpsc::Sender<solo::SoloMsg>>,
}

impl Link {
    fn connect(addr: &str, child: Option<Child>, ctx: egui::Context) -> io::Result<Link> {
        let link = Link::open(addr, &ClientMsg::Watch { name: "桌面观战".into(), room: None, key: None, side: None }, child, ctx)?;
        link.owner.store(true, Ordering::Relaxed);
        Ok(link)
    }

    /// 观战对战服务器上的一个房间；带房主密钥就能调速 / 暂停。
    fn connect_room(addr: &str, name: &str, room: &str, key: Option<String>, side: Faction, ctx: egui::Context) -> io::Result<Link> {
        Link::open(addr, &ClientMsg::Watch { name: name.to_string(), room: Some(room.to_string()), key, side: Some(side) }, None, ctx)
    }

    fn is_owner(&self) -> bool {
        self.owner.load(Ordering::Relaxed)
    }

    fn open(addr: &str, hello: &ClientMsg, child: Option<Child>, ctx: egui::Context) -> io::Result<Link> {
        use std::net::ToSocketAddrs;
        let sock = addr.to_socket_addrs()?.next().ok_or_else(|| io::Error::other(format!("解析不了地址 {addr}")))?;
        let stream = TcpStream::connect_timeout(&sock, std::time::Duration::from_secs(5))?;
        stream.set_nodelay(true)?;
        let mut writer = stream.try_clone()?;
        writer.write_all(&project571_rs::wire::encode_client(hello))?;
        let latest = Arc::new(Mutex::new(None));
        let lost = Arc::new(Mutex::new(None));
        let owner = Arc::new(AtomicBool::new(false));
        let tape = Arc::new(Mutex::new(replay::Tape::default()));
        let (latest_r, lost_r, owner_r, tape_r) = (latest.clone(), lost.clone(), owner.clone(), tape.clone());
        std::thread::spawn(move || {
            let mut reader = project571_rs::wire::ServerReader::new(BufReader::with_capacity(1 << 20, stream));
            loop {
                match reader.next_raw().map(|o| o.map(|(body, m)| (Some(body), m))) {
                    Ok(Some((body, ServerMsg::Frame(f)))) => {
                        if let Some(body) = body {
                            tape_r.lock().unwrap().push(body, f.tick);
                        }
                        *latest_r.lock().unwrap() = Some(Arc::new(f));
                        ctx.request_repaint();
                    }
                    Ok(Some((_, ServerMsg::WatchRole { owner, .. }))) => owner_r.store(owner, Ordering::Relaxed),
                    Ok(Some((_, ServerMsg::End { reason, .. }))) => *lost_r.lock().unwrap() = Some(reason),
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(e) => {
                        *lost_r.lock().unwrap() = Some(format!("连接出错：{e}"));
                        break;
                    }
                }
            }
            let mut l = lost_r.lock().unwrap();
            if l.is_none() {
                *l = Some("与游戏本体的连接已断开".into());
            }
            drop(l);
            ctx.request_repaint();
        });
        let side = match hello {
            ClientMsg::Watch { side: Some(f), .. } => *f,
            _ => Faction::Blue,
        };
        Ok(Link { addr: addr.to_string(), writer: Some(writer), tape, replay: None, latest, lost, child, owner, side, solo: None })
    }

    /// 打开一个复盘文件来放。
    fn replay(path: &std::path::Path, ctx: egui::Context) -> io::Result<Link> {
        let (bodies, start) = replay::decode(&std::fs::read(path)?)?;
        let latest = Arc::new(Mutex::new(None));
        let progress = Arc::new(Mutex::new(replay::Progress::default()));
        let (tx, rx) = std::sync::mpsc::channel();
        let tape = Arc::new(Mutex::new(replay::Tape::default()));
        {
            let mut t = tape.lock().unwrap();
            t.bodies = bodies.clone();
            t.start = start;
        }
        replay::spawn_player(replay::Player::new(bodies, start), latest.clone(), progress.clone(), rx, ctx);
        Ok(Link {
            addr: path.display().to_string(),
            writer: None,
            tape,
            replay: Some((tx, progress)),
            latest,
            lost: Arc::new(Mutex::new(None)),
            child: None,
            owner: Arc::new(AtomicBool::new(true)),
            side: Faction::Blue,
            solo: None,
        })
    }

    fn is_replay(&self) -> bool {
        self.replay.is_some()
    }

    fn send(&mut self, cmd: Control) {
        if let Some(tx) = &self.solo {
            let _ = tx.send(solo::SoloMsg::Control(cmd));
            return;
        }
        if let Some((tx, _)) = &self.replay {
            let c = match cmd {
                Control::Pause => replay::Cmd::Pause,
                Control::Resume => replay::Cmd::Resume,
                Control::Speed { tick_ms } => replay::Cmd::Speed(tick_ms),
                Control::Step { n } => replay::Cmd::Step(n),
                Control::Reset { .. } => replay::Cmd::Seek(0),
                _ => return,
            };
            let _ = tx.send(c);
            return;
        }
        if let Some(w) = self.writer.as_mut() {
            let _ = w.write_all(&project571_rs::wire::encode_client(&ClientMsg::Control { cmd }));
        }
    }

    /// 导出最近一局的复盘和战报。
    fn export(&self) -> io::Result<(std::path::PathBuf, std::path::PathBuf)> {
        let t = self.tape.lock().unwrap();
        if t.frames() == 0 {
            return Err(io::Error::other("还没有录到画面"));
        }
        replay::export(&t.bodies, t.start)
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Some(w) = self.writer.as_ref() {
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
        if let Some(mut c) = self.child.take() {
            let _ = c.kill(); // 本体关闭时会一并关掉它启动的指挥官进程
            let _ = c.wait();
        }
    }
}

// ---------------------------------------------------------------- 界面

#[derive(PartialEq, Clone, Copy)]
enum Screen {
    Lobby,
    Game,
}

struct App {
    screen: Screen,
    /// 客户端自带的规则窗口
    rules: rules::RulesView,
    lobby: LobbyUi,
    /// 正在看的对战服务器房间；None = 本机对战
    room: Option<String>,
    opts: Opts,
    link: Option<Link>,
    frame: Option<Arc<WatchFrame>>,
    anim: Anim,
    error: Option<String>,
    /// 一般提示（如导出复盘成功，文件在哪）
    notice: Option<String>,
    size: i32,
    cam: Camera,
    fit_pending: bool,
    /// 用户还没手动平移 / 缩放时，窗口尺寸变化或换地图就自动重新适配全图。
    auto_fit: bool,
    last_board_size: Vec2,
    last_map: (i32, i32),
    selected: Option<Axial>,
    /// 3D 视图（默认）或 2D 俯视
    view3d: bool,
    /// 观战视角：None = 全知；Some(阵营) = 只看该方视野内的敌军（战争迷雾）
    perspective: Option<Faction>,
    cam3: view3d::Cam3,
    fit3: bool,
    last_map3: (i32, i32),
    /// 调试：首次适配时镜头距离的倍数（<1 拉近）
    cam_zoom: f32,
    /// 3D 镜头的基准朝向（弧度，0 = 从南往北看）；--cam-hq / --cam-yaw 设置
    cam_yaw: f32,
    /// 最近若干帧的平均帧间隔（毫秒）
    frame_ms: f32,
    /// 自动演示镜头（--demo），用户一动鼠标即关闭
    demo: bool,
    recorder: Option<Recorder>,
    started_at: Instant,
    screenshot: Option<(String, f32)>,
    /// 蓝 / 红两个视角各自记得的地图归属：视野内实时更新，视野外保持最后看到的样子（不泄露视野外的敌军动向）。
    ctrl_memory: [Vec<u8>; 2],
    ctrl_tick: i32,
    /// 亲手指挥（坐在对战服务器房间的一个座位上，或单机模式）
    cmd: command::Command,
    /// 单机模式（游戏在本程序里跑）
    solo: Option<solo::SoloShared>,
    /// --autoplay：单机开局后由客户端自动锁敌接管全军（全军猎杀 + 步兵敌炮优先），用来演示
    autoplay: bool,
    /// 回放侧车指挥链：tick -> 该回合的指挥链树文本行（读 `<复盘>.chain.txt`）
    chain_blocks: Option<std::collections::BTreeMap<i32, Vec<String>>>,
    /// 指挥链面板里点中的编队：(第几方的块, 编队名)；为空就不高亮
    chain_pick: Option<(usize, String)>,
    /// 当前回合点中编队的全部连 id（地图上高亮）
    chain_hl: std::collections::HashSet<String>,
    /// 复盘解说面板（commentary_ui.rs）
    commentary: commentary_ui::CommentaryView,
}

impl App {
    /// 新局面到达时更新两个视角的归属记忆。
    fn remember_ctrl(&mut self, w: &WatchFrame) {
        let n = (w.cols * w.rows).max(0) as usize;
        let ctrl = w.tile_ctrl.as_bytes();
        if ctrl.len() != n {
            return;
        }
        // 新开一局（回合倒退或地图变了）：从开局的一分为二重新记起
        if w.tick < self.ctrl_tick || self.ctrl_memory[0].len() != n {
            let init: Vec<u8> = (0..n).map(|i| if (i as i32 % w.cols) < w.cols / 2 { b'b' } else { b'r' }).collect();
            self.ctrl_memory = [init.clone(), init];
        }
        self.ctrl_tick = w.tick;
        for (k, f) in [Faction::Blue, Faction::Red].into_iter().enumerate() {
            if let Some(mask) = sight_mask(w, Some(f)) {
                for i in 0..n {
                    if mask[i] {
                        self.ctrl_memory[k][i] = ctrl[i];
                    }
                }
            }
        }
    }

    /// 当前视角下显示的地图归属：按双方单位辐射的势力范围（领海式），不是谁踩过。
    fn ctrl_view(&self, w: &WatchFrame) -> Vec<u8> {
        territory(w, &sight_mask(w, self.perspective), self.perspective)
    }
    fn new(cc: &eframe::CreationContext<'_>, opts: &Opts) -> App {
        install_cjk_font(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let local = opts.local_mode() || opts.replay.is_some();
        let (link, error) = if let Some(path) = &opts.replay {
            match Link::replay(std::path::Path::new(path), ctx.clone()) {
                Ok(l) => {
                    if let (Some(ms), Some((tx, _))) = (opts.speed_set, l.replay.as_ref()) {
                        let _ = tx.send(replay::Cmd::Speed(ms));
                    }
                    if let (Some(t), Some((tx, _))) = (opts.replay_tick, l.replay.as_ref()) {
                        let _ = tx.send(replay::Cmd::SeekTick(t));
                    }
                    (Some(l), None)
                }
                Err(e) => (None, Some(format!("打不开复盘 {path}：{e}"))),
            }
        } else if local {
            let link = match &opts.connect {
                Some(addr) => Link::connect(addr, None, ctx.clone()),
                None => spawn_host(opts).and_then(|(child, addr)| Link::connect(&addr, Some(child), ctx.clone())),
            };
            match link {
                Ok(l) => (Some(l), None),
                Err(e) => (None, Some(format!("无法连接游戏本体：{e}"))),
            }
        } else {
            (None, None)
        };
        let mut lobby = LobbyUi::new(opts.server.clone());
        if !local && opts.solo.is_none() {
            lobby.connect(&ctx);
        }
        let mut app = App {
            rules: { let mut r = rules::RulesView::new(); r.open = opts.rules; r },
            screen: if local { Screen::Game } else { Screen::Lobby },
            lobby,
            room: None,
            opts: opts.clone(),
            link,
            frame: None,
            anim: Anim::default(),
            error,
            notice: None,
            size: opts.size,
            cam: Camera { north_up: false, center: Vec2::ZERO, zoom: 1.0 },
            fit_pending: true,
            auto_fit: true,
            last_board_size: Vec2::ZERO,
            last_map: (0, 0),
            selected: None,
            view3d: !opts.flat,
            perspective: opts.view,
            cam3: view3d::Cam3::default(),
            fit3: true,
            last_map3: (0, 0),
            cam_zoom: opts.cam_zoom,
            cam_yaw: if opts.cam_hq {
                // 站在己方大本营身后往敌方看：红方大本营在东，镜头放东边朝西看；蓝方反之
                match opts.view.unwrap_or(Faction::Red) {
                    Faction::Red => std::f32::consts::FRAC_PI_2,
                    Faction::Blue => -std::f32::consts::FRAC_PI_2,
                }
            } else {
                opts.cam_yaw
            },
            frame_ms: 0.0,
            demo: opts.demo,
            recorder: opts.record.clone().map(|(path, secs)| Recorder::new(path, secs, opts.record_size, opts.record_until_end)),
            started_at: Instant::now(),
            screenshot: opts.screenshot.clone().filter(|(p, _)| !p.is_empty()),
            ctrl_memory: [Vec::new(), Vec::new()],
            ctrl_tick: 0,
            cmd: command::Command::default(),
            solo: None,
            autoplay: opts.autoplay,
            chain_blocks: opts.replay.as_deref().and_then(|p| load_chain(std::path::Path::new(p))),
            chain_pick: opts.chain_pick.clone().map(|n| (1, n)),
            chain_hl: Default::default(),
            commentary: commentary_ui::CommentaryView::for_replay(opts.replay.as_deref().map(std::path::Path::new), &ctx),
        };
        if let (false, Some(room)) = (local, opts.watch.clone()) {
            app.enter_room_as(&room, opts.view.unwrap_or(Faction::Blue), &ctx);
        }
        if let (false, Some(ai)) = (local, opts.solo.clone()) {
            app.lobby.solo_ai = ai;
            app.lobby.solo_map = opts.campaign;
            app.lobby.solo_side = opts.view.unwrap_or(Faction::Blue);
            app.lobby.solo_size = opts.size;
            app.lobby.solo_me_ai = opts.solo_me.clone();
            if opts.autoplay {
                app.lobby.solo_deploy = false;
            }
            if opts.autoplay || opts.solo_me.is_some() {
                app.lobby.new_speed = opts.speed_ms as u64;
            }
            app.start_solo(&ctx);
            if opts.autoplay {
                app.send(Control::Resume);
            }
        }
        app
    }

    fn send(&mut self, cmd: Control) {
        if let Some(l) = self.link.as_mut() {
            l.send(cmd);
        }
    }

    /// 能不能控制对局（本机对战，或对战服务器上自己当房主的房间）。
    fn can_control(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.is_owner())
    }

    fn reset_view(&mut self) {
        self.frame = None;
        self.anim = Anim::default();
        self.selected = None;
        self.fit_pending = true;
        self.auto_fit = true;
        self.fit3 = true;
        self.error = None;
        self.ctrl_memory = [Vec::new(), Vec::new()];
        self.ctrl_tick = 0;
    }

    /// 打开一个复盘文件来看。
    fn open_replay(&mut self, path: &std::path::Path, ctx: &egui::Context) {
        self.reset_view();
        self.cmd = command::Command::default();
        self.solo = None;
        self.chain_blocks = load_chain(path);
        self.commentary = commentary_ui::CommentaryView::for_replay(Some(path), ctx);
        match Link::replay(path, ctx.clone()) {
            Ok(l) => {
                self.link = Some(l);
                self.room = None;
                self.perspective = None;
                self.screen = Screen::Game;
            }
            Err(e) => self.error = Some(format!("打不开复盘 {}：{e}", path.display())),
        }
    }

    /// 大厅里点“本机对战”：在本机启动游戏本体。
    fn start_local(&mut self, ctx: &egui::Context) {
        self.reset_view();
        self.cmd = command::Command::default();
        self.solo = None;
        match spawn_host(&self.opts).and_then(|(child, addr)| Link::connect(&addr, Some(child), ctx.clone())) {
            Ok(l) => {
                self.link = Some(l);
                self.room = None;
                self.screen = Screen::Game;
            }
            Err(e) => self.error = Some(format!("无法启动本机游戏本体：{e}")),
        }
    }

    fn back_to_lobby(&mut self, ctx: &egui::Context) {
        self.cmd = command::Command::default();
        self.link = None;
        self.room = None;
        self.solo = None;
        self.reset_view();
        self.screen = Screen::Lobby;
        if self.lobby.conn.as_ref().is_none_or(|c| !c.state.lock().unwrap().connected) {
            self.lobby.connect(ctx);
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let (paused, tick_ms) = self.frame.as_ref().map(|f| (f.paused, f.tick_ms)).unwrap_or((true, 0));
        let mut cmds = Vec::new();
        let online = self.room.is_some();
        let control = self.can_control();
        // 对战服务器的房间：开局前不能调速（开局速度在房间面板里选）
        let playing = !online || self.room.as_deref().and_then(|r| self.lobby.room(r)).is_some_and(|r| r.state == "playing");
        let mut back = false;
        let mut switch_side: Option<Faction> = None;
        let replaying = self.link.as_ref().is_some_and(|l| l.is_replay());
        let mut seek: Option<usize> = None;
        let mut export = false;
        ui.horizontal_wrapped(|ui| {
            if ui.button("← 大厅").clicked() {
                back = true;
            }
            if ui.selectable_label(self.rules.open, "规则").clicked() {
                self.rules.open = !self.rules.open;
            }
            ui.heading("PROJECT 571");
            if let Some(r) = &self.room {
                ui.label(format!("房间 {r}"));
                if !control {
                    ui.weak("（观战中，只有房主能调速）");
                }
            }
            ui.separator();
            ui.add_enabled_ui(control && playing, |ui| {
                let deploying = self.solo.as_ref().is_some_and(|s| s.deploying.load(Ordering::Relaxed));
                if ui.button(if deploying { "▶ 开始战斗" } else if paused { "▶ 继续" } else { "⏸ 暂停" }).clicked() {
                    cmds.push(if paused { Control::Resume } else { Control::Pause });
                }
                for (label, ms) in SPEEDS {
                    if ui.selectable_label(!paused && tick_ms == ms, label).clicked() {
                        cmds.push(Control::Speed { tick_ms: ms });
                        // 单机布阵中只改速度，不顺带开打
                        if !self.solo.as_ref().is_some_and(|s| s.deploying.load(Ordering::Relaxed)) {
                            cmds.push(Control::Resume);
                        }
                    }
                }
            });
            if online {
                ui.weak(speed_label(tick_ms));
            }
            let solo = self.solo.is_some();
            // 单机打完之前不能导出（复盘是全知画面，导出来等于开全图）
            let solo_running = solo && self.frame.as_ref().is_none_or(|f| f.winner.is_none() && f.tick < solo::SOLO_MAX_TICKS);
            if !online && !solo && ui.button("⏭ +1").clicked() {
                cmds.push(Control::Step { n: 1 });
            }
            ui.separator();
            if replaying {
                // 复盘进度条：拖动跳到任意时刻
                let p = self.link.as_ref().and_then(|l| l.replay.as_ref()).map(|(_, p)| *p.lock().unwrap()).unwrap_or_default();
                let mut pos = p.pos;
                ui.label("复盘");
                let max = p.total.saturating_sub(1).max(1);
                if ui.add(egui::Slider::new(&mut pos, 0..=max).show_value(false)).changed() {
                    seek = Some(pos);
                }
                let clock = format!("{} / {}", battle_clock(p.tick), battle_clock(p.last_tick));
                ui.weak(self.frame.as_ref().map_or(clock.clone(), |w| w.say(&clock)));
                if ui.button("⏮ 从头").clicked() {
                    seek = Some(0);
                }
                if ui.button("导出战报").on_hover_text("把这个复盘生成 Markdown 战报，存在复盘文件旁边").clicked() {
                    export = true;
                }
            } else if ui
                .add_enabled(!solo_running, egui::Button::new("导出复盘"))
                .on_hover_text(format!("把这一局存成复盘文件和 Markdown 战报，放在 {}", replay::replay_dir().display()))
                .on_disabled_hover_text("单机打完才能导出（复盘是全知画面）；打完会自动存一份")
                .clicked()
            {
                export = true;
            }
            ui.separator();
            if !online && !replaying && !solo {
            ui.label("规模");
            egui::ComboBox::from_id_salt("size").selected_text(format!("{0} vs {0}", self.size)).show_ui(ui, |ui| {
                for n in [50, 100, 250, 500, 1000, 2500] {
                    ui.selectable_value(&mut self.size, n, format!("{n} vs {n}"));
                }
            });
            if ui.button("重开新局").clicked() {
                cmds.push(Control::Reset { size: Some(self.size), blue: None, red: None });
                self.selected = None;
                self.fit3 = true;
                self.fit_pending = true;
                self.auto_fit = true;
            }
            }
            if ui.button("适配全图 (F)").clicked() {
                self.fit_pending = true;
                self.auto_fit = true;
                self.fit3 = true;
            }
            ui.separator();
            ui.selectable_value(&mut self.view3d, true, "3D");
            ui.selectable_value(&mut self.view3d, false, "2D");
            ui.separator();
            ui.label("视角");
            if online {
                // 对战服务器：比赛中服务器只发所选一方看得见的东西，换视角要重新连；全知只在开局前 / 打完后
                let watch_side = self.link.as_ref().map(|l| l.side).unwrap_or(Faction::Blue);
                ui.add_enabled_ui(!playing, |ui| {
                    if ui.selectable_label(self.perspective.is_none(), "全知").on_disabled_hover_text("比赛中不能看全知，防止开全图作弊").clicked() {
                        self.perspective = None;
                    }
                });
                // 坐在座位上指挥时，比赛中不能切到对方视角看
                let seated = self.cmd.seat.as_ref().map(|s| s.side);
                for (f, l) in [(Faction::Blue, "蓝方"), (Faction::Red, "红方")] {
                    let l = self.frame.as_ref().map_or(l.to_string(), |w| w.say(l));
                    let allowed = !(playing && seated.is_some_and(|me| me != f));
                    if ui.add_enabled(allowed, egui::Button::selectable(self.perspective == Some(f), l)).on_disabled_hover_text("你在指挥另一方，比赛中不能看对方视角").clicked() {
                        if f != watch_side {
                            switch_side = Some(f);
                        } else {
                            self.perspective = Some(f);
                        }
                    }
                }
            } else if let (Some(_), Some(me)) = (&self.solo, self.cmd.side()) {
                // 单机：只发来我方视野内的东西，视角固定是我方
                self.perspective = Some(me);
                ui.add_enabled(false, egui::Button::selectable(true, self.frame.as_ref().map_or(String::new(), |w| w.say(if me == Faction::Blue { "蓝方" } else { "红方" })))).on_disabled_hover_text("单机模式只有你这一方的视野");
            } else {
                ui.selectable_value(&mut self.perspective, None, "全知");
                ui.selectable_value(&mut self.perspective, Some(Faction::Blue), self.frame.as_ref().map_or("蓝方".into(), |w| w.say("蓝方")));
                ui.selectable_value(&mut self.perspective, Some(Faction::Red), self.frame.as_ref().map_or("红方".into(), |w| w.say("红方")));
            }
        });
        for c in cmds {
            self.send(c);
        }
        if let Some(k) = seek {
            if let Some((tx, _)) = self.link.as_ref().and_then(|l| l.replay.as_ref()) {
                let _ = tx.send(replay::Cmd::Seek(k));
            }
        }
        if export {
            if let Some(l) = self.link.as_ref() {
                let r = if l.is_replay() {
                    replay::export_report_for(std::path::Path::new(&l.addr)).map(|p| format!("战报已导出：{}", p.display()))
                } else {
                    l.export().map(|(a, b)| format!("复盘已导出：{}\n战报：{}", a.display(), b.display()))
                };
                match r {
                    Ok(msg) => self.notice = Some(msg),
                    Err(e) => self.error = Some(format!("导出失败：{e}")),
                }
            }
        }
        if back {
            let ctx = ui.ctx().clone();
            self.back_to_lobby(&ctx);
        }
        if let (Some(f), Some(room)) = (switch_side, self.room.clone()) {
            let ctx = ui.ctx().clone();
            self.enter_room_as(&room, f, &ctx);
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        // 亲手指挥：右边只放时间和指挥链
        if self.cmd.seat.is_some() {
            self.command_panel(ui);
            return;
        }
        let mut change: Option<(Faction, &'static str)> = None;
        commentary_ui::panel(self, ui);
        // 指挥链（回放时读同名 .chain.txt 侧车文件，放最上面，不用滚到战报后面找）
        if self.chain_blocks.is_some() {
            ui.separator();
            let tick = self.frame.as_ref().map(|f| f.tick).unwrap_or(0);
            ui.heading(format!("指挥链 · 回合 {tick}"));
            let lines = self.chain_lines_at(tick);
            if self.chain_pick.is_some() {
                ui.weak("点编队名高亮它的部队，再点一次取消");
            } else {
                ui.weak("点编队名：地图上高亮它的全部部队");
            }
            let mut hl: std::collections::HashSet<String> = Default::default();
            let mut clicked: Option<(usize, String)> = None;
            egui::ScrollArea::vertical().id_salt("chainscroll").max_height(340.0).show(ui, |ui| {
                let mut block = 0usize;
                for line in &lines {
                    // 「【蓝方 …】」「【红方 …】」分出两方的块
                    if line.trim_start().starts_with('【') {
                        block += 1;
                    }
                    // 行尾「｜连:a,b,c」是这个编队（含下属）的全部连，显示时藏起来
                    let (shown, ids) = match line.split_once("｜连:") {
                        Some((a, b)) => (a, b),
                        None => (line.as_str(), ""),
                    };
                    let depth = shown.chars().take_while(|c| *c == ' ').count() / 2;
                    let body = shown.trim_start();
                    let parts: Vec<&str> = body.splitn(2, " (L").collect();
                    let (name, rest) = if parts.len() == 2 { (parts[0], parts[1]) } else { (body, "") };
                    // rest: "0,上级None) [固守] 步15/15 炮0/0 锚点(69,19)"
                    let st = rest.split('[').nth(1).and_then(|x| x.split(']').next()).unwrap_or("");
                    let cnt = rest.split(']').nth(1).unwrap_or("").split("锚点").next().unwrap_or("").trim();
                    // 上级给它的命令：「策略=固守哨位」
                    let order = rest.split("策略=").nth(1).unwrap_or("").trim();
                    let color = state_color(st);
                    let picked = self.chain_pick.as_ref().is_some_and(|(b, n)| *b == block && n == name);
                    if picked {
                        hl.extend(ids.split(',').filter(|x| !x.is_empty()).map(|x| x.to_string()));
                    }
                    ui.horizontal(|ui| {
                        ui.add_space(depth as f32 * 14.0);
                        let text = egui::RichText::new(name).size(12.0).strong();
                        let text = if picked { text.color(CHAIN_HL) } else { text };
                        if !ids.is_empty() {
                            let r = ui.selectable_label(picked, text).on_hover_text("点一下：地图上高亮这个编队的全部部队");
                            if r.clicked() {
                                clicked = Some((block, name.to_string()));
                            }
                        } else {
                            ui.label(text);
                        }
                        ui.label(egui::RichText::new(st).size(11.0).color(color));
                        if !order.is_empty() {
                            ui.label(egui::RichText::new(format!("令：{order}")).size(11.0).color(egui::Color32::from_rgb(214, 190, 120)));
                        }
                        ui.label(egui::RichText::new(cnt).size(11.0).color(egui::Color32::from_rgb(150, 165, 180)));
                    });
                }
            });
            if let Some(c) = clicked {
                self.chain_pick = if self.chain_pick.as_ref() == Some(&c) { None } else { Some(c) };
            }
            self.chain_hl = hl;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            if let Some(err) = &self.error {
                ui.colored_label(ERROR, err);
                ui.separator();
            }
            if let Some(n) = self.notice.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(Color32::from_rgb(120, 200, 140), n);
                    if ui.small_button("✕").clicked() {
                        self.notice = None;
                    }
                });
                ui.separator();
            }
            if let Some(room) = self.room.clone() {
                self.room_panel(ui, &room);
                ui.separator();
            }
            if let Some(seat) = self.cmd.seat.as_ref() {
                let (label, color) = if seat.side == Faction::Blue { ("蓝方", flag::edge(Faction::Blue)) } else { ("红方", flag::edge(Faction::Red)) };
                ui.colored_label(color, format!("你在指挥{label}"));
                let (mut inf, mut art) = (0, 0);
                if let Some(w) = &self.frame {
                    for u in w.units.iter().filter(|u| self.cmd.picked.contains(&u.id)) {
                        if u.kind == UnitKind::Infantry { inf += 1 } else { art += 1 }
                    }
                }
                ui.label(format!("选中 {} 个连（步兵 {inf}，炮兵 {art}）", inf + art));
                if !self.cmd.active() {
                    ui.weak(if seat.is_over() { "本局已结束，等房主开下一局" } else { "已就位，等房主开局" });
                }
                ui.weak("左键点选 / 拖框选 · Shift 加选 · ⌘/Ctrl+A 全选 · Esc 取消\n右键空地：开过去（自动铺开）· 右键敌军：进攻 / 炮击 · H 固守 · T 朝鼠标那面挖战壕\n只选运输队：右键部队送货 · 右键空地停过去 · Y 交回自动\n镜头：WASD 平移 · Q/E 旋转 · 滚轮缩放 · 中键拖动平移\n没选中部队时按住右键拖动转镜头");
                let rj: Vec<String> = seat.rejected.lock().unwrap().iter().rev().take(4).cloned().collect();
                for r in rj {
                    ui.colored_label(ERROR, egui::RichText::new(r).size(12.0));
                }
                ui.separator();
            }
            let Some(w) = self.frame.clone() else {
                ui.weak("正在等待游戏本体……");
                return;
            };
            if let Some(err) = &w.error {
                ui.colored_label(ERROR, err);
                ui.separator();
            }
            if self.room.is_none() {
            ui.heading("双方指挥官");
            // 回放里换不了 AI：只写名字；实时对局才给下拉框
            let replaying = self.link.as_ref().is_some_and(|l| l.is_replay());
            for (side, label, color, id, name) in [(Faction::Blue, "蓝方", flag::edge(Faction::Blue), &w.blue_doctrine, &w.blue_name), (Faction::Red, "红方", flag::edge(Faction::Red), &w.red_doctrine, &w.red_name)] {
                ui.horizontal(|ui| {
                    if flag::war() {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(27.0, 18.0), Sense::hover());
                        ui.painter().add(Shape::mesh(flag::mesh(side, r, 1.0)));
                    }
                    ui.colored_label(color, w.say(label));
                    let text = commander_name(id, name);
                    if replaying {
                        ui.label(egui::RichText::new(text).strong());
                        return;
                    }
                    egui::ComboBox::from_id_salt(label).selected_text(text).width(200.0).show_ui(ui, |ui| {
                        for (aid, _) in all_builtin_ais() {
                            if ui.selectable_label(aid == id.as_str(), commander_name(aid, "")).clicked() && aid != id.as_str() {
                                change = Some((side, aid));
                            }
                        }
                    });
                });
            }
            ui.separator();
            }

            let (mut bu, mut ru, mut bs, mut rs) = (0, 0, 0.0, 0.0);
            let mut trn = [0; 2]; // 运输队单独数，不算进“连”
            for u in &w.units {
                if !is_combat(u.kind) {
                    trn[if u.faction == Faction::Blue { 0 } else { 1 }] += 1;
                    continue;
                }
                if u.faction == Faction::Blue {
                    bu += 1;
                    bs += u.strength;
                } else {
                    ru += 1;
                    rs += u.strength;
                }
            }
            ui.heading(format!("{}（开战 {}）  ·  {}", w.say(&battle_clock(w.tick)), w.elapsed(), w.title.trim_start_matches("571号")));
            ui.colored_label(if at_night(&w) { Color32::from_rgb(150, 175, 235) } else { YELLOW }, daylight(&w));
            if let Some(c) = w.campaign().filter(|_| w.winner.is_none()) {
                ui.colored_label(SELECT, format!("离历史上的结束时刻 {} 还有 {}", c.clock(c.deadline), battle_elapsed(c.deadline - w.tick)));
            }
            // 对战服务器比赛中只收到一方视野内的敌军：敌方数字只是“看得见的”
            let fog_side = if self.room.is_some() && self.lobby.room(self.room.as_deref().unwrap_or("")).is_some_and(|r| r.state == "playing") { self.link.as_ref().map(|l| l.side) } else { None };
            let tag = |f: Faction| if fog_side.is_some_and(|s| s != f) { "看得见 " } else { "" };
            ui.colored_label(flag::edge(Faction::Blue), format!("{} {}{bu} 连（兵力 {bs:.0}）+ 运输队 {} · 战损 {}", w.say("蓝方"), tag(Faction::Blue), trn[0], w.blue_lost));
            ui.colored_label(flag::edge(Faction::Red), format!("{} {}{ru} 连（兵力 {rs:.0}）+ 运输队 {} · 战损 {}", w.say("红方"), tag(Faction::Red), trn[1], w.red_destroyed));
            // 对战服务器的房间里上面没有“双方指挥官”一栏，在这里写
            if self.room.is_some() {
                ui.label(format!("指挥官：{} / {}", w.blue_name, w.red_name));
            }
            ui.label(format!("地图 {} × {}，每回合本体耗时 {:.2} ms", w.cols, w.rows, w.engine_ms));
            // 双方指挥官每回合的计算时间（指挥官自报：还原局面 + 出招）；命令晚到 = 比它依据的局面晚了几回合生效
            for (k, (color, side)) in [(flag::edge(Faction::Blue), "蓝方"), (flag::edge(Faction::Red), "红方")].into_iter().enumerate() {
                let c = w.ai[k];
                let side = w.say(side);
                let late = if c.lag > 0 { format!("，命令晚 {} 回合生效", c.lag) } else { String::new() };
                if c.reported {
                    ui.colored_label(color, format!("{side} AI 计算 {:.1} ms（平均 {:.1}，最慢 {:.1}）{late}", c.last_ms, c.avg_ms, c.max_ms));
                } else if w.tick > 0 {
                    ui.colored_label(color, format!("{side} AI 计算时间：未报告{late}"));
                }
            }
            ui.weak(format!("画面 {:.0} 帧/秒（{:.1} ms/帧）", 1000.0 / self.frame_ms.max(0.1), self.frame_ms));
            {
                let (bc, br) = axial_to_offset(w.hq_blue);
                let (rc, rr) = axial_to_offset(w.hq_red);
                ui.label(w.say(&format!("大本营：蓝方 ({bc},{br}) / 红方 ({rc},{rr})")));
            }
            if let Some(l) = &self.link {
                if l.is_replay() {
                    // 只写文件名：完整路径带用户名，录视频 / 截图发出去会泄露
                    let name = std::path::Path::new(&l.addr).file_name().map_or(l.addr.clone(), |n| n.to_string_lossy().into_owned());
                    ui.weak(format!("复盘文件 {name}")).on_hover_text(&l.addr);
                } else {
                    ui.weak(format!("游戏本体 {}{}", l.addr, if l.child.is_some() { "（由本程序启动）" } else { "" }));
                }
            }
            if let Some(f) = w.winner {
                ui.colored_label(SELECT, format!("{} 胜：{}", w.say(if f == Faction::Blue { "蓝方" } else { "红方" }), w.win_reason));
            } else if !w.win_reason.is_empty() {
                ui.colored_label(SELECT, &w.win_reason);
            }
            ui.separator();

            ui.heading("选中格");
            match self.selected {
                None => {
                    ui.weak("点击地图上的格子查看驻军");
                }
                Some(a) => {
                    let mask = sight_mask(&w, self.perspective);
                    let here: Vec<&WatchUnit> = w.units.iter().filter(|u| u.pos == a && unit_shown(&mask, self.perspective, w.cols, w.rows, u)).collect();
                    let (c, r) = axial_to_offset(a);
                    ui.label(format!("格子 ({c}, {r})，驻军 {} 个连", here.len()));
                    if let Some(s) = w.terrain.as_ref().and_then(|t| landscape::describe(t, a)) {
                        ui.label(s);
                    }
                    if !here.is_empty() {
                        let dep = here.iter().filter(|u| u.deployed).count();
                        if dep > 0 {
                            ui.colored_label(Color32::from_rgb(150, 200, 150), format!("已展开 {dep} 个：相邻 6 格是控制区，直射使敌减速，挨炮 ×{DEPLOYED_ART_FACTOR}"));
                        } else {
                            ui.weak(format!("行军队形（停满 {DEPLOY_TICKS} 回合 = 15 分钟自动展开）"));
                        }
                    }
                    // 工事（地图属性、有朝向）
                    let code = w.tile_trench.get((r * w.cols + c) as usize).copied().unwrap_or(0);
                    const DIR_NAMES: [&str; 6] = ["东", "东北", "西北", "西", "西南", "东南"];
                    if code == 0 {
                        ui.weak("工事：无");
                    } else {
                        let dug: Vec<String> = (0..6).filter(|&d| trench_code_value(code, d) > 0).map(|d| format!("朝{} {}", DIR_NAMES[d], trench_code_value(code, d))).collect();
                        ui.colored_label(Color32::from_rgb(214, 186, 120), format!("工事：{}{}", dug.join("、"), if here.is_empty() { "（空阵地）" } else { "" }));
                        // 按来袭方向：朝 d 的工事护住 d 及左右相邻两个方向
                        let vs = |d: usize| (0..3).map(|k| trench_code_value(code, (d + 5 + k) % 6)).max().unwrap_or(0);
                        let cover: Vec<String> = (0..6).map(|d| format!("{} {}", DIR_NAMES[d], vs(d))).collect();
                        ui.label(egui::RichText::new(format!("来袭方向的工事（满值 {ENTRENCH_MAX}）：{}", cover.join(" · "))).size(12.0));
                        let best = (0..6).map(|d| trench_code_value(code, d)).max().unwrap_or(0);
                        ui.label(egui::RichText::new(format!(
                            "正面挨打减伤：近战 {:.0}%、步兵火力 {:.0}%；炮击（不分方向）{:.0}%；背面不吃工事",
                            100.0 * (1.0 - entrench_factor(best)),
                            100.0 * (1.0 - entrench_factor_fire(best)),
                            100.0 * (1.0 - entrench_factor_art(best))
                        )).size(12.0));
                    }
                    for u in here {
                        let t = tpl(u.kind);
                        let color = if u.faction == Faction::Blue { flag::edge(Faction::Blue) } else { flag::edge(Faction::Red) };
                        let doing = if let Some(b) = u.bombard_target {
                            let (bc, br) = axial_to_offset(b);
                            format!("炮击 ({bc},{br})")
                        } else if let Some(n) = u.next {
                            let (nc, nr) = axial_to_offset(n);
                            format!("前往 ({nc},{nr})，剩余 {} 步", u.path_len)
                        } else {
                            "待命".to_string()
                        };
                        let rout = if u.routing { "  【溃退】" } else { "" };
                        let org = if t.max_morale > 0.0 { format!("  组织 {:.1}/{:.0}", u.org, t.max_morale) } else { String::new() };
                        ui.colored_label(color, format!("{}  {:.0}/{:.0}{}  补给 {:.0}/{:.0}  {}{}", u.name, u.strength, t.max_strength, org, u.supply, supply_cap(u.kind, u.strength), doing, rout));
                    }
                }
            }
            ui.separator();
            ui.heading("战报");
            for line in w.logs.iter().map(|l| w.say(l)) {
                let line = &line;
                ui.label(egui::RichText::new(line).size(12.0));
            }
        });
        if let Some((side, d)) = change {
            self.send(Control::Doctrine { side, doctrine: d.to_string() });
        }
    }

    fn chain_lines_at(&self, tick: i32) -> Vec<String> {
        let Some(map) = &self.chain_blocks else { return Vec::new() };
        let key = map.range(..=tick + 4).next_back().map(|(k, _)| *k);
        key.and_then(|k| map.get(&k)).cloned().unwrap_or_default()
    }

    fn board(&mut self, ui: &mut egui::Ui) {
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        painter.rect_filled(rect, 0.0, BG);
        let Some(w) = self.frame.clone() else {
            painter.text(rect.center(), Align2::CENTER_CENTER, "正在连接游戏本体……", FontId::proportional(18.0), Color32::GRAY);
            return;
        };
        self.orient(&w);
        let (cols, rows) = (w.cols, w.rows);
        let ctrl_v = self.ctrl_view(&w);
        let ctrl = ctrl_v.as_slice();
        if ctrl.len() != (cols * rows) as usize {
            return;
        }
        let blue_at = |c: i32, r: i32| ctrl[(r * cols + c) as usize] == b'b';
        let persp = self.perspective;
        let mask = sight_mask(&w, persp);
        let disp = self.display_units();
        let anim_t = self.anim.t();
        let world_size = Vec2::new(HEX * SQRT3 * (cols as f32 + 0.5), HEX * (1.5 * rows as f32 + 0.5));

        // ---- 相机：适配全图 / 拖动 / 缩放
        if (cols, rows) != self.last_map {
            self.last_map = (cols, rows);
            self.fit_pending = true;
        }
        if self.auto_fit && (rect.size() - self.last_board_size).length() > 0.5 {
            self.fit_pending = true;
        }
        self.last_board_size = rect.size();
        if self.fit_pending {
            let shown = if self.cam.north_up { Vec2::new(world_size.y, world_size.x) } else { world_size };
            self.cam.zoom = (rect.width() / shown.x).min(rect.height() / shown.y) * 0.96;
            self.cam.center = Vec2::new(world_size.x / 2.0 - HEX * SQRT3 / 2.0, world_size.y / 2.0 - HEX);
            self.fit_pending = false;
        }
        // 亲手指挥时：左键框选 / 点选，右键单击下命令；平移改用中键 / 右键拖动
        let commanding = self.cmd.seat.is_some();
        // 选中了部队时右键归下命令；没选中时右键拖动照样平移
        let ordering = commanding && !self.cmd.picked.is_empty();
        let panning = if commanding { resp.dragged_by(egui::PointerButton::Middle) || (resp.dragged_by(egui::PointerButton::Secondary) && !ordering) } else { resp.dragged() };
        if panning {
            self.cam.center -= self.cam.unturn(resp.drag_delta()) / self.cam.zoom;
            self.auto_fit = false;
        }
        // WASD / 方向键平移（在输入框里打字时不算）
        if !ui.ctx().egui_wants_keyboard_input() {
            let (kw, ka, ks, kd) = ui.input(|i| {
                (
                    i.key_down(egui::Key::W) || i.key_down(egui::Key::ArrowUp),
                    (i.key_down(egui::Key::A) && !i.modifiers.command) || i.key_down(egui::Key::ArrowLeft),
                    i.key_down(egui::Key::S) || i.key_down(egui::Key::ArrowDown),
                    i.key_down(egui::Key::D) || i.key_down(egui::Key::ArrowRight),
                )
            });
            if kw || ka || ks || kd {
                let dt = ui.input(|i| i.stable_dt).min(0.1);
                let step = rect.height() * 0.9 * dt / self.cam.zoom;
                let mv = Vec2::new((kd as i32 - ka as i32) as f32, (ks as i32 - kw as i32) as f32);
                self.cam.center += self.cam.unturn(mv) * step;
                self.auto_fit = false;
                ui.ctx().request_repaint();
            }
        }
        if let Some(hover) = resp.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let factor = pinch * (scroll * 0.002).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let before = self.cam.to_world(rect, hover);
                self.cam.zoom = (self.cam.zoom * factor).clamp(0.05, 12.0);
                let after = self.cam.to_world(rect, hover);
                self.cam.center += before - after;
                self.auto_fit = false;
            }
        }
        let shift = ui.input(|i| i.modifiers.shift);
        let in_map = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            c >= 0 && c < cols && r >= 0 && r < rows
        };
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let a = pixel_to_axial(self.cam.to_world(rect, p));
                self.selected = if in_map(a) { Some(a) } else { None };
                if commanding && in_map(a) {
                    self.cmd.pick_hex(&w, a, shift);
                }
            }
        }
        // 选中部队后：右键单击 = 移动 / 进攻；右键按住拖动 = 拉阵线布阵
        if commanding && resp.clicked_by(egui::PointerButton::Secondary) {
            if let Some(p) = resp.interact_pointer_pos() {
                let a = pixel_to_axial(self.cam.to_world(rect, p));
                if in_map(a) && self.cmd.active() {
                    self.cmd.order_to(&w, a);
                }
            }
        }
        if commanding && self.cmd.active() && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::T)) {
            if let Some(a) = resp.hover_pos().map(|p| pixel_to_axial(self.cam.to_world(rect, p))).filter(|&a| in_map(a)) {
                self.cmd.dig_toward(&w, a);
            }
        }
        if ordering && resp.drag_started_by(egui::PointerButton::Secondary) {
            self.cmd.line_start = ui.input(|i| i.pointer.press_origin()).map(|p| self.cam.to_world(rect, p));
        }
        if let Some(a) = self.cmd.line_start {
            let b = resp.interact_pointer_pos().or(resp.hover_pos()).map(|p| self.cam.to_world(rect, p));
            if resp.drag_stopped_by(egui::PointerButton::Secondary) || !ordering {
                if let (Some(b), true) = (b, ordering && self.cmd.active()) {
                    if (b - a).length() < HEX * 2.0 {
                        self.cmd.order_to(&w, pixel_to_axial(b));
                    } else {
                        self.cmd.order_line(&w, a, b);
                    }
                }
                self.cmd.line_start = None;
                self.cmd.preview.clear();
            } else if let Some(b) = b {
                self.cmd.preview = if (b - a).length() < HEX * 2.0 { Vec::new() } else { self.cmd.line_plan(&w, a, b).into_iter().map(|(_, c)| c).collect() };
            }
        }
        if commanding {
            if resp.drag_started_by(egui::PointerButton::Primary) {
                self.cmd.box_start = resp.interact_pointer_pos();
            }
            if let (Some(a), Some(b)) = (self.cmd.box_start, resp.interact_pointer_pos().or(resp.hover_pos())) {
                let r = Rect::from_two_pos(a, b);
                if resp.drag_stopped_by(egui::PointerButton::Primary) {
                    if let Some(side) = self.cmd.side() {
                        if !shift {
                            self.cmd.picked.clear();
                        }
                        for d in disp.iter().filter(|d| d.u.faction == side) {
                            if r.contains(self.cam.to_screen(rect, d.at)) {
                                self.cmd.picked.insert(d.u.id.clone());
                            }
                        }
                    }
                    self.cmd.box_start = None;
                } else if resp.dragged_by(egui::PointerButton::Primary) {
                    painter.rect(r, 0.0, Color32::from_rgba_unmultiplied(253, 224, 71, 24), Stroke::new(1.2, SELECT), egui::StrokeKind::Inside);
                } else {
                    self.cmd.box_start = None;
                }
            }
        }

        let cam = &self.cam;
        let px = HEX * cam.zoom; // 一格在屏幕上的像素半径
        let (p1, p2) = (cam.to_world(rect, rect.min), cam.to_world(rect, rect.max));
        let (tl, br) = (p1.min(p2), p1.max(p2));
        let row_lo = ((tl.y / (1.5 * HEX)).floor() as i32 - 1).max(0);
        let row_hi = ((br.y / (1.5 * HEX)).ceil() as i32 + 1).min(rows - 1);
        let col_lo = ((tl.x / (SQRT3 * HEX)).floor() as i32 - 1).max(0);
        let col_hi = ((br.x / (SQRT3 * HEX)).ceil() as i32 + 1).min(cols - 1);
        let visible = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            c >= col_lo && c <= col_hi && r >= row_lo && r <= row_hi
        };

        let night = at_night(&w);
        // ---- 底图：只画可见格子，整片合成一个网格（Mesh）一次提交给 GPU
        let shrink = if px > 6.0 { 0.94 } else { 1.0 };
        let corners: Vec<Vec2> = (0..6).map(|k| corner(k) * HEX * shrink).collect();
        let mut mesh = Mesh::default();
        if row_lo <= row_hi && col_lo <= col_hi {
            let n = ((row_hi - row_lo + 1) * (col_hi - col_lo + 1)) as usize;
            mesh.reserve_vertices(n * 6);
            mesh.reserve_triangles(n * 4);
        }
        let relief = w.terrain.as_ref().filter(|t| !t.is_flat());
        for r in row_lo..=row_hi {
            for c in col_lo..=col_hi {
                let own = ctrl[(r * cols + c) as usize];
                let color = match (relief, own) {
                    (Some(t), _) => landscape::tile2d(t, offset_to_axial(c, r), own, cam.north_up),
                    (_, b'b') => TILE_BLUE,
                    (_, b'r') => TILE_RED,
                    _ => TILE_NEUTRAL,
                };
                let color = if night { moonlit(color) } else { color };
                let color = if seen_at(&mask, cols, rows, offset_to_axial(c, r)) { color } else { fogged(color) };
                let base = mesh.vertices.len() as u32;
                let center = hex_center(offset_to_axial(c, r));
                for k in 0..6 {
                    mesh.colored_vertex(cam.to_screen(rect, center + corners[k]), color);
                }
                for (a, b, cc) in [(0, 1, 2), (0, 2, 3), (0, 3, 4), (0, 4, 5)] {
                    mesh.add_triangle(base + a, base + b, base + cc);
                }
            }
        }
        painter.add(Shape::mesh(mesh));
        if px > 14.0 {
            // 放大后画格线
            for r in row_lo..=row_hi {
                for c in col_lo..=col_hi {
                    let center = hex_center(offset_to_axial(c, r));
                    let pts: Vec<Pos2> = (0..6).map(|k| cam.to_screen(rect, center + corner(k) * HEX)).collect();
                    painter.add(Shape::closed_line(pts, Stroke::new(0.6, GRID)));
                }
            }
        }

        // ---- 等高线：每 50 米一道，画在跨档的两格之间；战役图再画公路、地名
        if let Some(t) = relief.filter(|_| px > 4.0) {
            let band = |a: Axial| t.height(a) / 5;
            for r in row_lo..=row_hi {
                for c in col_lo..=col_hi {
                    let pos = offset_to_axial(c, r);
                    for (k, (dq, dr)) in EDGE_DIRS.iter().enumerate() {
                        let nb = Axial { q: pos.q + dq, r: pos.r + dr };
                        if t.cell(nb).is_some() && band(pos) > band(nb) {
                            let center = hex_center(pos);
                            let (a, b) = (cam.to_screen(rect, center + corner(k) * HEX), cam.to_screen(rect, center + corner((k + 1) % 6) * HEX));
                            painter.line_segment([a, b], Stroke::new(1.0, Color32::from_rgba_unmultiplied(58, 40, 22, 150)));
                        }
                    }
                }
            }
        }
        if let Some(c) = w.campaign() {
            landscape::draw_map_marks(&painter, &w, c, px, &|p| Some(cam.to_screen(rect, p)));
        }

        // ---- 工事（地图属性、有朝向）：朝哪个方向挖的，就在那条边上画沙袋墙，等级越高越粗；
        //      有部队守着的亮一些，空阵地暗一些
        if w.tile_trench.len() == (cols * rows) as usize && px > 3.0 {
            const AXIAL: [(i32, i32); 6] = [(1, 0), (1, -1), (0, -1), (-1, 0), (-1, 1), (0, 1)];
            let held: HashSet<Axial> = w.units.iter().map(|u| u.pos).collect();
            for r in row_lo..=row_hi {
                for c in col_lo..=col_hi {
                    let code = w.tile_trench[(r * cols + c) as usize];
                    if code == 0 {
                        continue;
                    }
                    let pos = offset_to_axial(c, r);
                    let center = cam.to_screen(rect, hex_center(pos));
                    let alpha = if held.contains(&pos) { 1.0 } else { 0.55 };
                    for (d, dir) in AXIAL.iter().enumerate() {
                        let v = trench_code_value(code, d);
                        if v == 0 {
                            continue;
                        }
                        let Some(k) = EDGE_DIRS.iter().position(|e| e == dir) else { continue };
                        let rr = px * 0.86;
                        let (a, b) = (center + cam.turn(corner(k)) * rr, center + cam.turn(corner((k + 1) % 6)) * rr);
                        let st = Stroke::new((px * 0.21 * v as f32 / ENTRENCH_MAX as f32).max(1.0), Color32::from_rgb(214, 186, 120).gamma_multiply(alpha));
                        painter.line_segment([a, b], st);
                    }
                }
            }
        }

        // ---- 战线：蓝格与红格之间的边
        let front_w = (1.2 + px * 0.08).min(3.0);
        for r in row_lo..=row_hi {
            for c in col_lo..=col_hi {
                if !blue_at(c, r) {
                    continue;
                }
                let pos = offset_to_axial(c, r);
                for (k, (dq, dr)) in EDGE_DIRS.iter().enumerate() {
                    let nb = Axial { q: pos.q + dq, r: pos.r + dr };
                    let (nc, nr) = axial_to_offset(nb);
                    if nc < 0 || nc >= cols || nr < 0 || nr >= rows {
                        continue;
                    }
                    // 战线画在蓝方势力范围和红方（或两边等距的中间线）相接的地方；谁都够不着的空白处不画
                    if matches!(ctrl[(nr * cols + nc) as usize], b'r' | b't') {
                        let center = hex_center(pos);
                        let a = cam.to_screen(rect, center + corner(k) * HEX);
                        let b = cam.to_screen(rect, center + corner((k + 1) % 6) * HEX);
                        painter.line_segment([a, b], Stroke::new(front_w, FRONT.gamma_multiply(0.8)));
                    }
                }
            }
        }

        // ---- 行军箭头与炮击瞄准线（放大到一定程度才画，避免一片乱线）
        if px > 5.0 {
            for d in disp.iter().filter(|d| d.alpha >= 1.0 && visible(d.u.pos) && unit_shown(&mask, persp, cols, rows, &d.u)) {
                let u = &d.u;
                let from = cam.to_screen(rect, d.at);
                if let Some(b) = u.bombard_target {
                    let to = cam.to_screen(rect, hex_center(b));
                    painter.line_segment([from, to], Stroke::new(1.0, ORANGE.gamma_multiply(0.45)));
                } else if let Some(n) = u.next {
                    let to = cam.to_screen(rect, hex_center(n));
                    let col = if u.faction == Faction::Blue { flag::edge(Faction::Blue) } else { flag::edge(Faction::Red) };
                    painter.line_segment([from, from + (to - from) * 0.8], Stroke::new(1.0, col.gamma_multiply(0.55)));
                }
            }
        }

        // ---- 本回合战斗
        for e in w.events.iter().filter(|e| seen_at(&mask, cols, rows, e.at)) {
            let at = cam.to_screen(rect, hex_center(e.at));
            if e.kind == "ranged" {
                // 炮弹在这一段过渡时间里从射手飞向目标
                for f in e.from.iter().filter(|&&f| seen_at(&mask, cols, rows, f)) {
                    let a = cam.to_screen(rect, hex_center(*f));
                    let tip = a + (at - a) * (anim_t / 0.85).min(1.0);
                    painter.line_segment([a + (tip - a) * 0.6, tip], Stroke::new(1.2, ORANGE.gamma_multiply(0.7)));
                    painter.circle_filled(tip, 2.0, Color32::from_rgb(255, 220, 150));
                }
                if anim_t > 0.8 {
                    let k = (anim_t - 0.8) / 0.2;
                    painter.circle_stroke(at, (px * (0.3 + 0.5 * k)).max(2.0), Stroke::new(1.4, ORANGE.gamma_multiply(1.0 - 0.5 * k)));
                }
            } else {
                painter.circle_stroke(at, (px * 0.6).max(2.0), Stroke::new(1.2, YELLOW));
            }
        }

        // ---- 兵牌：按格合并成一摞，缩得很小时退化成色块
        // 停在格心的同格部队叠成一摞；正在两格之间行军的单独画
        let mut stacks: HashMap<(i32, i32, usize), Vec<&Disp>> = HashMap::new();
        for (k, d) in disp.iter().enumerate().filter(|(_, d)| visible(d.u.pos) && unit_shown(&mask, persp, cols, rows, &d.u)) {
            let key = if d.moving { (0, 0, k + 1) } else { (d.u.pos.q, d.u.pos.r, 0) };
            stacks.entry(key).or_default().push(d);
        }
        for stack in stacks.values_mut() {
            // 战斗单位压在运输队上面；同类按兵力
            stack.sort_by(|a, b| is_combat(b.u.kind).cmp(&is_combat(a.u.kind)).then(b.u.strength.total_cmp(&a.u.strength)).then(a.u.id.cmp(&b.u.id)));
        }
        for stack in stacks.values() {
            let top = &stack[0].u;
            // 溃退中的连：兵牌一闪一闪（亮度在 25% 和 100% 之间来回）
            let fade = if stack.iter().any(|d| d.u.routing) {
                painter.ctx().request_repaint();
                let t = painter.ctx().input(|i| i.time) as f32;
                stack[0].alpha * (0.25 + 0.75 * (0.5 + 0.5 * (t * 7.0).sin()))
            } else {
                stack[0].alpha
            };
            let blue = top.faction == Faction::Blue;
            let c = cam.to_screen(rect, stack[0].at);
            let (blue_edge, red_edge, blue_body, red_body) = (flag::edge(Faction::Blue).gamma_multiply(fade), flag::edge(Faction::Red).gamma_multiply(fade), flag::body(Faction::Blue).gamma_multiply(fade), flag::body(Faction::Red).gamma_multiply(fade));
            if px < 4.0 {
                let s = (px * 1.4).max(1.5);
                painter.rect_filled(Rect::from_center_size(c, Vec2::splat(s)), 0.0, if blue { blue_edge } else { red_edge });
                continue;
            }
            // 只有运输队的一摞画成小一号的牌子（辅助兵种）
            let size = Vec2::new(px * 1.25, px * 0.92) * if top.kind == UnitKind::Transport { 0.55 } else { 1.0 };
            let body = Rect::from_center_size(c, size);
            if stack.len() > 1 {
                painter.rect_filled(body.translate(Vec2::new(px * 0.1, -px * 0.12)), px * 0.12, if blue { blue_edge.gamma_multiply(0.5) } else { red_edge.gamma_multiply(0.5) });
            }
            painter.rect_filled(body, px * 0.12, if blue { blue_body } else { red_body });
            let picked = stack.iter().any(|d| self.cmd.picked.contains(&d.u.id));
            painter.rect_stroke(body, px * 0.12, if picked { Stroke::new(2.2, flag::picked(SELECT)) } else { Stroke::new(1.0, if blue { blue_edge } else { red_edge }) }, egui::StrokeKind::Inside);
            // 战役：牌子左边画国旗，兵种符号挪到右半边
            let flagged = flag::war() && px > 7.0;
            if flagged {
                let fw = body.width() * 0.44;
                let fr = Rect::from_min_size(body.left_top() + Vec2::splat(px * 0.07), Vec2::new(fw, fw * 0.66));
                painter.add(Shape::mesh(flag::mesh(top.faction, fr, fade)));
            }
            {
                let k = if flagged { 0.62 } else { 1.0 };
                let (dx, dy) = (px * 0.34 * k, px * 0.28 * k);
                let c = if flagged { c + Vec2::new(size.x * 0.24, px * 0.08) } else { c };
                let o = c + Vec2::new(0.0, -px * 0.1);
                let st = Stroke::new(1.0, flag::ink(Color32::from_rgb(226, 232, 240)));
                match top.kind {
                    UnitKind::Artillery => {
                        painter.circle_filled(c + Vec2::new(0.0, -px * 0.15), px * 0.14, flag::ink(ART));
                    }
                    UnitKind::Infantry => {
                        painter.line_segment([o + Vec2::new(-dx, -dy), o + Vec2::new(dx, dy)], st);
                        painter.line_segment([o + Vec2::new(dx, -dy), o + Vec2::new(-dx, dy)], st);
                    }
                    // 骑兵：北约骑兵符号，左下到右上一道斜线
                    UnitKind::Cavalry => {
                        painter.line_segment([o + Vec2::new(-dx, dy), o + Vec2::new(dx, -dy)], st);
                    }
                    // 运输队：一道横线（车身）加两个小轮子
                    UnitKind::Transport => {
                        painter.line_segment([o + Vec2::new(-dx, 0.0), o + Vec2::new(dx, 0.0)], st);
                        painter.circle_filled(o + Vec2::new(-dx * 0.5, dy * 0.6), px * 0.07, st.color);
                        painter.circle_filled(o + Vec2::new(dx * 0.5, dy * 0.6), px * 0.07, st.color);
                    }
                }
            }
            if stack.len() > 1 && px > 10.0 {
                painter.text(Pos2::new(body.right(), body.top()), Align2::RIGHT_BOTTOM, format!("×{}", stack.len()), FontId::proportional((px * 0.55).clamp(8.0, 14.0)), YELLOW);
            }
            // 组织度条（兵牌下沿，按最上面那个连）；溃退中的连插白旗
            // 组织度条（绿，运输队没有）+ 补给条（黄，运输队是车上的货）
            if px > 8.0 {
                let h = (px * 0.2).clamp(3.0, 6.0);
                let mut y = body.bottom() + 1.0;
                let mut bar = |ratio: f64, col: Color32| {
                    let r = Rect::from_min_size(Pos2::new(body.left(), y), Vec2::new(body.width(), h));
                    painter.rect_filled(r, 0.0, Color32::from_gray(40).gamma_multiply(fade));
                    let mut f = r;
                    f.set_width(r.width() * ratio.clamp(0.0, 1.0) as f32);
                    painter.rect_filled(f, 0.0, col.gamma_multiply(fade));
                    y += h + 1.0;
                };
                if org_max(top.kind) > 0.0 {
                    bar(top.org / org_max(top.kind), ORG_GREEN);
                }
                bar(top.supply / tpl(top.kind).max_supply, SUPPLY_YELLOW);
            }
            if stack.iter().any(|d| d.u.routing) {
                painter.text(Pos2::new(body.left(), body.top()), Align2::LEFT_BOTTOM, "⚑", FontId::proportional((px * 0.7).clamp(9.0, 18.0)), Color32::WHITE.gamma_multiply(fade));
            }
        }

        // ---- 指挥链面板点中的编队：它的部队所在格画青色圈
        if !self.chain_hl.is_empty() {
            let mut cells: Vec<Axial> = disp.iter().filter(|d| self.chain_hl.contains(&d.u.id)).map(|d| d.u.pos).collect();
            cells.sort_by_key(|a| (a.q, a.r));
            cells.dedup();
            for a in cells {
                let pts: Vec<Pos2> = (0..6).map(|k| cam.to_screen(rect, hex_center(a) + corner(k) * HEX * 0.92)).collect();
                painter.add(Shape::closed_line(pts, Stroke::new(2.2, CHAIN_HL)));
            }
        }

        // ---- 大本营
        for (hq, col) in [(w.hq_blue, flag::edge(Faction::Blue)), (w.hq_red, flag::edge(Faction::Red))] {
            let c = cam.to_screen(rect, hex_center(hq));
            let pts: Vec<Pos2> = (0..6).map(|k| cam.to_screen(rect, hex_center(hq) + corner(k) * HEX * 0.95)).collect();
            painter.add(Shape::closed_line(pts, Stroke::new(2.0, col)));
            if flag::war() {
                let f = if hq == w.hq_blue { Faction::Blue } else { Faction::Red };
                let fw = (px * 1.5).clamp(12.0, 42.0);
                // 旗子插在格子上方，不挡兵牌
                let foot = c - Vec2::new(0.0, px * 0.5);
                let fr = Rect::from_min_size(foot - Vec2::new(0.0, fw * 1.1), Vec2::new(fw, fw * 0.66));
                painter.line_segment([foot, fr.left_top()], Stroke::new(1.6, Color32::from_rgb(210, 200, 170)));
                painter.add(Shape::mesh(flag::mesh(f, fr, 1.0)));
            } else {
                painter.text(c, Align2::CENTER_CENTER, "★", FontId::proportional((px * 1.2).clamp(10.0, 28.0)), col);
            }
        }

        // ---- 亲手指挥：选中部队到目的地的连线
        if commanding {
            for d in disp.iter().filter(|d| self.cmd.picked.contains(&d.u.id)) {
                if let Some(&t) = self.cmd.dest.get(&d.u.id) {
                    painter.line_segment([cam.to_screen(rect, d.at), cam.to_screen(rect, hex_center(t))], Stroke::new(1.2, Color32::from_rgba_unmultiplied(253, 224, 71, 150)));
                }
            }
        }

        // ---- 布阵：部署区边界
        if let (Some(sh), Some(me)) = (&self.solo, self.cmd.side()) {
            if sh.deploying.load(Ordering::Relaxed) {
                let pts: Vec<Pos2> = solo::deploy_border(cols, rows, me).into_iter().map(|p| cam.to_screen(rect, p)).collect();
                painter.add(Shape::line(pts, Stroke::new(2.5, Color32::from_rgb(120, 220, 140))));
            }
        }
        // ---- 拉阵线的预览
        if let Some(a) = self.cmd.line_start {
            if let Some(pb) = resp.interact_pointer_pos() {
                painter.line_segment([cam.to_screen(rect, a), pb], Stroke::new(2.0, Color32::from_rgba_unmultiplied(120, 220, 140, 200)));
            }
        }
        for &c in &self.cmd.preview {
            let pts: Vec<Pos2> = (0..6).map(|k| cam.to_screen(rect, hex_center(c) + corner(k) * HEX * 0.85)).collect();
            painter.add(Shape::closed_line(pts, Stroke::new(2.0, Color32::from_rgb(120, 220, 140))));
        }

        // ---- 选中格
        if let Some(a) = self.selected {
            let center = hex_center(a);
            let pts: Vec<Pos2> = (0..6).map(|k| cam.to_screen(rect, center + corner(k) * HEX * 0.92)).collect();
            painter.add(Shape::closed_line(pts, Stroke::new(2.0, SELECT)));
        }

        if let Some(c) = w.campaign() {
            landscape::draw_frame_marks(&painter, rect, c, cam.turn(landscape::north(c)));
        }
        // ---- 浮窗：选中部队的属性卡片、复盘解说弹框
        overlay::draw(self, ui, rect, &w, &|a: Axial| {
            let p = cam.to_screen(rect, hex_center(a));
            rect.contains(p).then_some(p)
        });

        // ---- 悬停坐标
        if let Some(h) = resp.hover_pos() {
            let a = pixel_to_axial(cam.to_world(rect, h));
            let (c, r) = axial_to_offset(a);
            if c >= 0 && c < cols && r >= 0 && r < rows {
                painter.text(rect.left_bottom() + Vec2::new(8.0, -8.0), Align2::LEFT_BOTTOM, format!("({c}, {r})  缩放 {:.2}×", cam.zoom), FontId::proportional(13.0), Color32::GRAY);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        flag::set_war(self.frame.as_ref().and_then(|w| w.campaign()));
        if let Some((path, after)) = self.screenshot.clone() {
            if self.started_at.elapsed().as_secs_f32() >= after {
                self.screenshot = None;
                eprintln!("[p571-desktop] 画面 {:.0} 帧/秒（{:.1} ms/帧）", 1000.0 / self.frame_ms.max(0.1), self.frame_ms);
                ui.ctx().request_screenshot(move |img| {
                    let [w, h] = img.resolution();
                    let mut rgba = Vec::with_capacity(w * h * 4);
                    for p in img.pixels() {
                        rgba.extend_from_slice(&p.to_array());
                    }
                    match std::fs::write(&path, encode_png(w as u32, h as u32, &rgba)) {
                        Ok(_) => eprintln!("[p571-desktop] 已保存截图 {path}（{w}×{h}）"),
                        Err(e) => eprintln!("[p571-desktop] 保存截图失败：{e}"),
                    }
                    std::process::exit(0);
                });
            }
            ui.ctx().request_repaint();
        }

        self.rules.show(ui.ctx());
        if self.screen == Screen::Lobby {
            egui::CentralPanel::default().show(ui, |ui| self.lobby_screen(ui));
            // 房间列表每秒更新一次
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            return;
        }
        // 键盘
        let (fresh, lost) = match self.link.as_ref() {
            Some(l) => (l.latest.lock().unwrap().take(), l.lost.lock().unwrap().clone()),
            None => (None, None),
        };
        if let Some(f) = fresh {
            self.anim.on_frame(self.frame.as_deref(), &f);
            self.remember_ctrl(&f);
            // 自动锁敌：每个新回合替各连下命令（布阵中时钟没走，不动）
            let new_tick = f.tick != self.cmd.last_tick;
            self.cmd.prune(&f);
            let deploying = self.solo.as_ref().is_some_and(|s| s.deploying.load(Ordering::Relaxed));
            if new_tick && self.cmd.active() && !deploying && f.winner.is_none() {
                if self.autoplay && self.cmd.side().is_some() {
                    self.autoplay = false;
                    let mine: Vec<String> = f.units.iter().filter(|u| Some(u.faction) == self.cmd.side()).map(|u| u.id.clone()).collect();
                    let keep = std::mem::replace(&mut self.cmd.picked, mine.into_iter().collect());
                    self.cmd.set_engage(None, Some(command::ArtPriority::EnemyArtillery), Some(command::InfPriority::EnemyArtillery));
                    self.cmd.picked = keep;
                    self.cmd.all_hunt(&f);
                }
                self.cmd.auto(&f);
            }
            self.frame = Some(f);
        }
        // 单机观战：双方 AI 的指挥链实时显示在右边（亲手指挥时不显示对手的，只进复盘侧车文件）
        if let Some(sh) = self.solo.as_ref().filter(|s| s.watch) {
            let c = sh.chain.lock().unwrap();
            if self.chain_blocks.as_ref().map(|m| m.len()) != Some(c.len()) {
                self.chain_blocks = Some(c.clone());
            }
        }
        // 亲手指挥：对局结束后服务器会断开指挥连接；房间回到等人状态时自动重新坐回原来的位置
        if let (Some(seat), Some(room)) = (self.cmd.seat.as_ref(), self.room.clone()) {
            if seat.is_over() && self.lobby.room(&room).is_some_and(|r| r.state == "waiting") {
                let side = seat.side;
                self.cmd.seat = command::CommandSeat::connect(&self.lobby.server, &self.lobby.nickname, &room, side).ok();
                self.cmd.dest.clear();
            }
        }
        if self.cmd.seat.is_some() {
            let (h, esc, all) = ui.input(|i| (i.key_pressed(egui::Key::H), i.key_pressed(egui::Key::Escape), i.modifiers.command && i.key_pressed(egui::Key::A)));
            if esc {
                self.cmd.picked.clear();
            }
            if let Some(w) = self.frame.clone() {
                if all {
                    self.cmd.pick_all(&w);
                }
            }
            if self.cmd.active() && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Y)) {
                if let Some(w) = self.frame.clone() {
                    self.cmd.cart_auto(&w);
                }
            }
            if self.cmd.active() && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::G)) {
                if let Some(w) = self.frame.clone() {
                    self.cmd.widen(&w);
                }
            }
            if h && self.cmd.active() {
                if let Some(w) = self.frame.clone() {
                    self.cmd.hold(&w);
                }
            }
            // 编队：Ctrl(⌘)+数字编队，数字选队（Shift 加选）
            if !ui.ctx().egui_wants_keyboard_input() {
                const KEYS: [egui::Key; 9] = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5, egui::Key::Num6, egui::Key::Num7, egui::Key::Num8, egui::Key::Num9];
                for (k, key) in KEYS.iter().enumerate() {
                    let (pressed, cmd, shift) = ui.input(|i| (i.key_pressed(*key), i.modifiers.command || i.modifiers.ctrl, i.modifiers.shift));
                    if pressed {
                        if cmd {
                            self.cmd.assign_group(k);
                        } else {
                            self.cmd.select_group(k, shift);
                        }
                    }
                }
            }
        }
        if let Some(msg) = lost {
            self.error = Some(msg);
        }
        if self.anim.animating() || self.frame.as_ref().is_some_and(|f| !f.paused && f.winner.is_none()) {
            ui.ctx().request_repaint();
        }
        let udt = ui.input(|i| i.unstable_dt) * 1000.0;
        self.frame_ms = if self.frame_ms == 0.0 { udt } else { self.frame_ms * 0.95 + udt * 0.05 };
        let (space, n_key, f_key) = ui.input(|i| (i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::N), i.key_pressed(egui::Key::F)));
        let (space, n_key) = (space && self.can_control(), n_key && self.can_control() && self.room.is_none());
        if space {
            let paused = self.frame.as_ref().map(|f| f.paused).unwrap_or(true);
            self.send(if paused { Control::Resume } else { Control::Pause });
        }
        if n_key {
            self.send(Control::Step { n: 1 });
        }
        if f_key {
            self.fit3 = true;
            self.fit_pending = true;
            self.auto_fit = true;
        }

        if let Some(rec) = self.recorder.as_mut() {
            let over = self.frame.as_ref().is_some_and(|f| f.winner.is_some());
            if rec.tick(ui.ctx(), over) {
                self.recorder = None;
            }
            ui.ctx().request_repaint();
        }
        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui));
        egui::Panel::right("side").resizable(true).default_size(360.0).show(ui, |ui| self.side_panel(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let board = ui.max_rect();
            if self.view3d {
                view3d::board(self, ui)
            } else {
                self.board(ui)
            }
            if self.cmd.seat.is_some() {
                self.command_hud(ui, board);
            }
        });
    }
}

/// 录像：每帧读回窗口画面，按时间戳补齐成恒定 30 帧/秒，缩小一半后交给 ffmpeg 编码成 H.264。
struct Recorder {
    /// 发送端放在共享槽里：结束时置空，尚未执行的截图回调就不会再拖住编码线程。
    tx: Arc<Mutex<Option<std::sync::mpsc::Sender<(Arc<egui::ColorImage>, f32)>>>>,
    start: Instant,
    secs: f32,
    /// 录到分出胜负后再多录几秒就停
    until_end: bool,
    end_at: Option<f32>,
    writer: Option<std::thread::JoinHandle<()>>,
    requested: usize,
    next_slot: usize,
    received: Arc<std::sync::atomic::AtomicUsize>,
}

impl Recorder {
    const FPS: f32 = 30.0;

    fn new(path: String, secs: f32, size: Option<(usize, usize)>, until_end: bool) -> Recorder {
        let (tx, rx) = std::sync::mpsc::channel::<(Arc<egui::ColorImage>, f32)>();
        let writer = std::thread::spawn(move || {
            let mut ff: Option<(Child, usize, usize)> = None;
            let mut written = 0usize;
            let mut last: Option<Vec<u8>> = None;
            for (img, t) in rx {
                let [w, h] = img.resolution();
                let (ow, oh) = size.unwrap_or((w / 2 / 2 * 2, h / 2 / 2 * 2));
                let buf = resample(img.pixels(), w, h, ow, oh);
                if ff.is_none() {
                    let child = Command::new("ffmpeg")
                        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{ow}x{oh}"), "-r", "30", "-i", "-"])
                        .args(["-c:v", "libx264", "-preset", "medium", "-crf", "20", "-pix_fmt", "yuv420p", "-movflags", "+faststart", &path])
                        .stdin(Stdio::piped())
                        .spawn();
                    match child {
                        Ok(c) => ff = Some((c, ow, oh)),
                        Err(e) => {
                            eprintln!("[p571-desktop] 无法启动 ffmpeg：{e}");
                            return;
                        }
                    }
                }
                let Some((child, fw, fh)) = ff.as_mut() else { return };
                if (ow, oh) != (*fw, *fh) {
                    continue; // 录制中窗口尺寸变了：丢弃这一帧
                }
                let stdin = child.stdin.as_mut().unwrap();
                // 按时间戳补帧，保证视频时长与实际一致
                let due = (t * Recorder::FPS) as usize + 1;
                while written + 1 < due {
                    if let Some(prev) = &last {
                        let _ = stdin.write_all(prev);
                    } else {
                        let _ = stdin.write_all(&buf);
                    }
                    written += 1;
                }
                if written < due {
                    let _ = stdin.write_all(&buf);
                    written += 1;
                }
                last = Some(buf);
            }
            if let Some((mut child, _, _)) = ff {
                drop(child.stdin.take());
                let _ = child.wait();
                eprintln!("[p571-desktop] 视频已保存 {path}（{written} 帧，{:.1} 秒）", written as f32 / Recorder::FPS);
            }
        });
        Recorder { tx: Arc::new(Mutex::new(Some(tx))), start: Instant::now(), secs, until_end, end_at: None, writer: Some(writer), requested: 0, next_slot: 0, received: Arc::new(std::sync::atomic::AtomicUsize::new(0)) }
    }

    /// 开头留给窗口完成布局的时间（这段时间窗口尺寸还在变）。
    const WARMUP: f32 = 1.0;

    /// 每帧调用；录完后等编码完成并退出程序。
    fn tick(&mut self, ctx: &egui::Context, game_over: bool) -> bool {
        let t = self.start.elapsed().as_secs_f32() - Recorder::WARMUP;
        if t < 0.0 {
            return false;
        }
        if self.until_end && game_over && self.end_at.is_none() {
            self.end_at = Some(t + 4.0);
        }
        if t >= self.secs || self.end_at.is_some_and(|e| t >= e) {
            eprintln!("[p571-desktop] 录制：请求 {} 次截图，收到 {} 张", self.requested, self.received.load(std::sync::atomic::Ordering::Relaxed));
            self.tx.lock().unwrap().take();
            if let Some(w) = self.writer.take() {
                let _ = w.join();
            }
            std::process::exit(0);
        }
        // 按 30 帧/秒节流：到了下一个时间槽才读回画面
        let slot_now = (t * Recorder::FPS) as usize;
        if slot_now < self.next_slot {
            return false;
        }
        self.next_slot = slot_now + 1;
        let slot = self.tx.clone();
        self.requested += 1;
        let got = self.received.clone();
        ctx.request_screenshot(move |img| {
            got.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(tx) = slot.lock().unwrap().as_ref() {
                let _ = tx.send((img, t));
            }
        });
        false
    }
}

/// 双线性缩放 RGBA 画面（缩小倍数大时先按整数倍做盒式平均，避免锯齿）。
fn resample(px: &[Color32], w: usize, h: usize, ow: usize, oh: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(ow * oh * 4);
    if (ow, oh) == (w, h) {
        for p in px {
            out.extend_from_slice(&p.to_array());
        }
        return out;
    }
    let (sx, sy) = (w as f32 / ow as f32, h as f32 / oh as f32);
    let get = |x: usize, y: usize| px[y.min(h - 1) * w + x.min(w - 1)].to_array();
    for y in 0..oh {
        let fy = ((y as f32 + 0.5) * sy - 0.5).max(0.0);
        let (y0, ty) = (fy as usize, fy.fract());
        for x in 0..ow {
            let fx = ((x as f32 + 0.5) * sx - 0.5).max(0.0);
            let (x0, tx) = (fx as usize, fx.fract());
            let (a, b, c, d) = (get(x0, y0), get(x0 + 1, y0), get(x0, y0 + 1), get(x0 + 1, y0 + 1));
            for k in 0..4 {
                let top = a[k] as f32 + (b[k] as f32 - a[k] as f32) * tx;
                let bot = c[k] as f32 + (d[k] as f32 - c[k] as f32) * tx;
                out.push((top + (bot - top) * ty).round() as u8);
            }
        }
    }
    out
}

/// 最小 PNG 编码（不压缩的 deflate 块），只用于调试截图，避免引入图片库。
fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }
    let mut raw = Vec::with_capacity((w as usize * 4 + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * w as usize * 4..(y + 1) * w as usize * 4]);
    }
    let mut z = vec![0x78, 0x01];
    for (i, block) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(if last { 1 } else { 0 });
        z.extend_from_slice(&(block.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// 加载系统里的中文字体（egui 自带字体不含中文）。按平台依次尝试常见字体文件。
/// 界面主题：军事地图风格——深橄榄灰面板、米白文字、黄铜色强调。
fn load_chain(path: &std::path::Path) -> Option<std::collections::BTreeMap<i32, Vec<String>>> {
    let side = format!("{}.chain.txt", path.display());
    let text = std::fs::read_to_string(side).ok()?;
    let mut map: std::collections::BTreeMap<i32, Vec<String>> = std::collections::BTreeMap::new();
    let mut cur: Option<i32> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("=== ") {
            if let Some(num) = rest.strip_suffix(" ===") {
                if let Ok(t) = num.trim().parse::<i32>() {
                    cur = Some(t);
                    map.insert(t, Vec::new());
                    continue;
                }
            }
        }
        if let Some(t) = cur {
            if !line.trim().is_empty() {
                map.entry(t).or_default().push(line.to_string());
            }
        }
    }
    if map.is_empty() { None } else { Some(map) }
}

fn state_color(st: &str) -> egui::Color32 {
    match st {
        "接敌" | "反击" | "强攻" | "总攻" | "出击" => egui::Color32::from_rgb(235, 130, 80),
        "迂回" | "集结" | "重整" => egui::Color32::from_rgb(160, 130, 230),
        "整补" | "休整" | "增援" | "反冲击" => egui::Color32::from_rgb(110, 200, 150),
        "守备" | "固守" | "预备" => egui::Color32::from_rgb(120, 170, 220),
        _ => egui::Color32::from_rgb(150, 165, 180),
    }
}

fn apply_theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    let cream = Color32::from_rgb(228, 220, 196);
    let brass = Color32::from_rgb(196, 162, 92);
    v.override_text_color = Some(cream);
    v.panel_fill = Color32::from_rgb(30, 33, 28);
    v.window_fill = Color32::from_rgb(34, 37, 31);
    v.extreme_bg_color = Color32::from_rgb(20, 22, 19);
    v.faint_bg_color = Color32::from_rgb(38, 41, 34);
    v.hyperlink_color = brass;
    v.selection.bg_fill = Color32::from_rgb(120, 98, 52);
    v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(240, 214, 150));
    v.window_stroke = Stroke::new(1.0, Color32::from_rgb(86, 82, 62));
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = Color32::from_rgb(30, 33, 28);
    w.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(70, 72, 58));
    w.noninteractive.fg_stroke = Stroke::new(1.0, cream);
    w.inactive.bg_fill = Color32::from_rgb(54, 57, 46);
    w.inactive.weak_bg_fill = Color32::from_rgb(48, 51, 41);
    w.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(88, 86, 66));
    w.inactive.fg_stroke = Stroke::new(1.0, cream);
    w.hovered.bg_fill = Color32::from_rgb(74, 76, 58);
    w.hovered.weak_bg_fill = Color32::from_rgb(68, 70, 54);
    w.hovered.bg_stroke = Stroke::new(1.0, brass);
    w.hovered.fg_stroke = Stroke::new(1.5, Color32::from_rgb(246, 238, 214));
    w.active.bg_fill = Color32::from_rgb(110, 92, 52);
    w.active.weak_bg_fill = Color32::from_rgb(110, 92, 52);
    w.active.bg_stroke = Stroke::new(1.0, Color32::from_rgb(240, 214, 150));
    w.open.bg_fill = Color32::from_rgb(60, 62, 50);
    for wv in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        wv.corner_radius = egui::CornerRadius::same(2);
    }
    ctx.set_visuals(v);
    ctx.all_styles_mut(|st| {
        st.spacing.item_spacing = Vec2::new(8.0, 6.0);
        st.spacing.button_padding = Vec2::new(8.0, 3.0);
    });
}

fn install_cjk_font(ctx: &egui::Context) {
    let candidates = [
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            ctx.add_font(egui::epaint::text::FontInsert::new(
                "cjk",
                egui::FontData::from_owned(bytes),
                vec![
                    egui::epaint::text::InsertFontFamily { family: egui::FontFamily::Proportional, priority: egui::epaint::text::FontPriority::Lowest },
                    egui::epaint::text::InsertFontFamily { family: egui::FontFamily::Monospace, priority: egui::epaint::text::FontPriority::Lowest },
                ],
            ));
            return;
        }
    }
    eprintln!("[p571-desktop] 没找到中文字体，中文可能显示为方块");
}

#[derive(Clone)]
struct Opts {
    size: i32,
    blue: String,
    red: String,
    speed_ms: f64,
    /// 明确给了 --speed 才有值（看回放时用它定播放速度）
    speed_set: Option<u64>,
    /// 启动时打开规则窗口
    rules: bool,
    play: bool,
    blue_cmd: Option<String>,
    red_cmd: Option<String>,
    connect: Option<String>,
    flat: bool,
    view: Option<Faction>,
    demo: bool,
    /// 录像：输出路径与时长（秒）
    record: Option<(String, f32)>,
    record_size: Option<(usize, usize)>,
    record_until_end: bool,
    window: Option<(f32, f32)>,
    cam_zoom: f32,
    cam_yaw: f32,
    cam_hq: bool,
    /// 调试用：运行若干秒后把窗口画面存成 PNG 并退出。
    screenshot: Option<(String, f32)>,
    /// 大厅默认连的对战服务器
    server: Option<String>,
    /// 跳过大厅，直接本机对战
    local: bool,
    /// 启动后直接进这个房间观战
    watch: Option<String>,
    /// 启动即打开这个复盘文件
    replay: Option<String>,
    /// 启动即进单机模式，对手是这个 AI（我方用 --view，默认蓝方）
    solo: Option<String>,
    /// 打哪个战役（None = 平地对杀）
    campaign: Option<&'static project571_rs::campaign::Campaign>,
    autoplay: bool,
    solo_me: Option<String>,
    replay_tick: Option<i32>,
    chain_pick: Option<String>,
}

impl Opts {
    /// 给了本机对战相关的参数时跳过大厅。
    fn local_mode(&self) -> bool {
        self.local || self.connect.is_some() || self.demo || self.record.is_some() || self.blue_cmd.is_some() || self.red_cmd.is_some() || self.play
    }
}

fn parse_opts() -> Opts {
    let mut o = Opts { size: 100, blue: "encircle".into(), red: "counter".into(), speed_ms: 1000.0, speed_set: None, play: false, blue_cmd: None, red_cmd: None, connect: None, flat: false, view: None, demo: false, record: None, record_size: None, record_until_end: false, window: None, cam_zoom: 1.0, cam_yaw: 0.0, cam_hq: false, screenshot: None, server: None, local: false, watch: None, replay: None, rules: false, solo: None, campaign: None, autoplay: false, solo_me: None, replay_tick: None, chain_pick: None };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--size" => o.size = v.parse().unwrap_or(100),
            "--blue" => o.blue = v,
            "--red" => o.red = v,
            "--speed" => {
                o.speed_ms = v.parse().unwrap_or(1000.0);
                o.speed_set = Some(o.speed_ms as u64);
            }
            "--blue-cmd" => o.blue_cmd = Some(v),
            "--red-cmd" => o.red_cmd = Some(v),
            "--connect" => o.connect = Some(v),
            "--server" => o.server = Some(v),
            "--watch" => o.watch = Some(v),
            "--replay" => o.replay = Some(v),
            "--solo" => o.solo = Some(v),
            "--campaign" => {
                o.campaign = project571_rs::campaign::by_id(&v);
                if o.campaign.is_none() {
                    eprintln!("没有战役 {v}");
                }
            }
            "--autoplay" => o.autoplay = v != "0",
            "--solo-me" => o.solo_me = Some(v),
            "--replay-tick" => o.replay_tick = v.parse().ok(),
            "--chain-pick" => o.chain_pick = Some(v),
            "--rules" => {
                o.rules = true;
                i += 1;
                continue;
            }
            "--local" => {
                o.local = true;
                i += 1;
                continue;
            }
            "--record" => o.record = Some((v, o.record.as_ref().map(|r| r.1).unwrap_or(45.0))),
            "--record-size" => {
                let p: Vec<usize> = v.split('x').filter_map(|x| x.parse().ok()).collect();
                if p.len() == 2 {
                    o.record_size = Some((p[0] / 2 * 2, p[1] / 2 * 2));
                }
            }
            "--window" => {
                let p: Vec<f32> = v.split('x').filter_map(|x| x.parse().ok()).collect();
                if p.len() == 2 {
                    o.window = Some((p[0], p[1]));
                }
            }
            "--record-until-end" => {
                o.record_until_end = true;
                i += 1;
                continue;
            }
            "--record-secs" => {
                let secs = v.parse().unwrap_or(45.0);
                o.record = o.record.take().map(|(p, _)| (p, secs));
            }
            "--view" => o.view = project571_rs::arena::parse_side(&v),
            "--cam-zoom" => o.cam_zoom = v.parse().unwrap_or(1.0),
            "--cam-yaw" => o.cam_yaw = v.parse::<f32>().unwrap_or(0.0).to_radians(),
            "--cam-hq" => {
                o.cam_hq = true;
                i += 1;
                continue;
            }
            "--screenshot" => o.screenshot = Some((v, o.screenshot.as_ref().map(|s| s.1).unwrap_or(5.0))),
            "--after" => {
                let secs = v.parse().unwrap_or(5.0);
                o.screenshot = o.screenshot.take().map(|(p, _)| (p, secs)).or(Some((String::new(), secs)));
            }
            "--demo" => {
                o.demo = true;
                o.play = true;
                i += 1;
                continue;
            }
            "--2d" => {
                o.flat = true;
                i += 1;
                continue;
            }
            "--play" => {
                o.play = true;
                i += 1;
                continue;
            }
            _ => {}
        }
        i += 2;
    }
    if let Some(c) = o.campaign {
        let ais = lobby::campaign_ais(c);
        for (flag, slot, id) in [("--blue", &mut o.blue, ais[0]), ("--red", &mut o.red, ais[1])] {
            if !args.iter().any(|a| a == flag) {
                *slot = id.into();
            }
        }
    }
    o
}

fn main() -> eframe::Result {
    let opts = parse_opts();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Project 571 · 观战").with_inner_size({
            let (w, h) = opts.window.unwrap_or((1600.0, 1000.0));
            [w, h]
        }).with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native("Project 571", options, Box::new(move |cc| Ok(Box::new(App::new(cc, &opts)))))
}

