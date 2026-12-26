//! 联网大厅：连对战服务器（默认 571 官方服务器），看房间列表、新建房间（自己当房主）、设座位、开局、观战。
//!
//! 大厅连接每秒收到一次房间列表；建房成功拿到房主密钥，之后进房观战时带上密钥就能调速 / 暂停、改座位、开局。
//! 座位可以是：等人连入（别人的指挥官程序带房间名连进来）、服务器的三档自带 AI、或本机程序
//! （本程序在你电脑上启动你写的指挥官，让它连到服务器的这个房间）。

use super::*;
use project571_rs::arena::RoomInfo;

/// 默认服务器：571 官方对战服务器。
pub const OFFICIAL_SERVER: &str = "157.10.162.210:5710";

/// 速度档：(显示, 每回合毫秒)。
pub const SPEEDS: [(&str, u64); 6] = [("0.5×", 2000), ("1×", 1000), ("2×", 500), ("5×", 200), ("10×", 100), ("30×", 33)];

pub fn speed_label(ms: u64) -> String {
    SPEEDS.iter().find(|s| s.1 == ms).map(|s| s.0.to_string()).unwrap_or_else(|| format!("{ms} ms/回合"))
}

/// 可以当对手的自带 AI：三档难度 + 各家具体 AI（难度档背后那三个不重复列）。
pub fn opponent_ais() -> Vec<(&'static str, &'static str)> {
    let behind: Vec<&str> = project571_rs::arena::DIFFICULTY_TIERS.iter().map(|t| t.2).collect();
    project571_rs::arena::all_builtin_ais().into_iter().filter(|(id, _)| !behind.contains(id)).collect()
}

/// 单机模式：本程序在本机后台启动一个只听 127.0.0.1 的对战服务器，开一个房间，
/// 对面座位放选好的 AI，你坐进自己这边亲手指挥（画面按你这一方的视野，和联网对战完全一样）。
pub struct Solo {
    server: Child,
    /// 进单机前大厅连的服务器（回大厅时换回去）
    prev_server: String,
    prev_custom: bool,
    pub side: Faction,
    /// 房间建好后的房间名
    pub room: Option<String>,
    /// 已经自动开过局（之后的“再来一局”由你在房间面板点）
    pub started: bool,
}

impl Drop for Solo {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// 座位选择（本机程序在服务器看来也是“等人连入”，由房间面板里的“启动”按钮在本机启动）。
#[derive(Clone, PartialEq, Debug)]
pub enum SeatChoice {
    /// 等别人的指挥官连进来
    Wait,
    /// 服务器的自带 AI（见 `opponent_ais()`）
    Ai(String),
}

impl SeatChoice {
    /// 发给服务器的座位设置。
    pub fn server_ai(&self) -> Option<String> {
        match self {
            SeatChoice::Ai(id) => Some(id.clone()),
            SeatChoice::Wait => None,
        }
    }
}

#[derive(Default)]
pub struct LobbyState {
    pub rooms: Vec<RoomInfo>,
    pub finished: Vec<RoomInfo>,
    pub connected: bool,
    pub lost: Option<String>,
    pub error: Option<String>,
    /// 刚建好的房间（房间名, 房主密钥），界面线程取走。
    pub created: Option<(String, String)>,
}

pub struct LobbyConn {
    writer: TcpStream,
    pub state: Arc<Mutex<LobbyState>>,
}

impl LobbyConn {
    pub fn connect(addr: &str, name: &str, ctx: egui::Context) -> io::Result<LobbyConn> {
        let sock = addr.to_socket_addrs_first()?;
        let stream = TcpStream::connect_timeout(&sock, std::time::Duration::from_secs(5))?;
        stream.set_nodelay(true)?;
        let mut writer = stream.try_clone()?;
        writer.write_all(&project571_rs::wire::encode_client(&ClientMsg::Lobby { name: name.to_string() }))?;
        let state = Arc::new(Mutex::new(LobbyState { connected: true, ..Default::default() }));
        let st = state.clone();
        std::thread::spawn(move || {
            let mut reader = project571_rs::wire::ServerReader::new(BufReader::new(stream));
            while let Ok(Some(msg)) = reader.next() {
                let mut s = st.lock().unwrap();
                match msg {
                    ServerMsg::Rooms { rooms, finished } => {
                        s.rooms = rooms;
                        s.finished = finished;
                    }
                    ServerMsg::RoomCreated { room, key } => {
                        s.created = Some((room, key));
                        s.error = None;
                    }
                    ServerMsg::LobbyError { reason } => s.error = Some(reason),
                    ServerMsg::End { reason, .. } => s.lost = Some(reason),
                    _ => {}
                }
                drop(s);
                ctx.request_repaint();
            }
            let mut s = st.lock().unwrap();
            s.connected = false;
            if s.lost.is_none() {
                s.lost = Some("与服务器的连接断开了".into());
            }
            ctx.request_repaint();
        });
        Ok(LobbyConn { writer, state })
    }

    pub fn send(&mut self, msg: &ClientMsg) {
        let _ = self.writer.write_all(&project571_rs::wire::encode_client(msg));
    }
}

impl Drop for LobbyConn {
    fn drop(&mut self) {
        let _ = self.writer.shutdown(std::net::Shutdown::Both);
    }
}

trait FirstAddr {
    fn to_socket_addrs_first(&self) -> io::Result<std::net::SocketAddr>;
}

impl FirstAddr for &str {
    fn to_socket_addrs_first(&self) -> io::Result<std::net::SocketAddr> {
        use std::net::ToSocketAddrs;
        self.to_socket_addrs()?.next().ok_or_else(|| io::Error::other(format!("解析不了地址 {self}")))
    }
}

/// 大厅界面的状态。
pub struct LobbyUi {
    pub conn: Option<LobbyConn>,
    pub server: String,
    pub custom: bool,
    pub nickname: String,
    pub connect_error: Option<String>,
    /// 我建的房间：房间名 → 房主密钥
    pub my_rooms: HashMap<String, String>,
    // 新建房间与房间面板
    pub new_name: String,
    pub new_speed: u64,
    pub local_cmd: [String; 2],
    /// 本机程序座位启动的进程
    pub children: Vec<Child>,
    // 单机模式
    pub solo: Option<Solo>,
    pub solo_ai: String,
    pub solo_side: Faction,
    pub solo_size: i32,
}

impl LobbyUi {
    pub fn new(server: Option<String>) -> LobbyUi {
        let nickname = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_else(|_| "玩家".into());
        let custom = server.as_deref().is_some_and(|s| s != OFFICIAL_SERVER);
        LobbyUi {
            conn: None,
            server: server.unwrap_or_else(|| OFFICIAL_SERVER.to_string()),
            custom,
            nickname,
            connect_error: None,
            my_rooms: HashMap::new(),
            new_name: String::new(),
            new_speed: 200,
            local_cmd: [String::new(), String::new()],
            children: Vec::new(),
            solo: None,
            solo_ai: "hard".into(),
            solo_side: Faction::Blue,
            solo_size: 100,
        }
    }

    /// 离开单机模式：关掉本机服务器，大厅换回原来的服务器。
    pub fn end_solo(&mut self) {
        if let Some(s) = self.solo.take() {
            self.conn = None;
            if let Some(r) = &s.room {
                self.my_rooms.remove(r);
            }
            self.server = s.prev_server.clone();
            self.custom = s.prev_custom;
        }
    }

    pub fn connect(&mut self, ctx: &egui::Context) {
        self.conn = None;
        match LobbyConn::connect(&self.server, &self.nickname, ctx.clone()) {
            Ok(c) => {
                self.conn = Some(c);
                self.connect_error = None;
            }
            Err(e) => self.connect_error = Some(format!("连不上服务器 {}：{e}", self.server)),
        }
    }

    pub fn send(&mut self, msg: ClientMsg) {
        if let Some(c) = self.conn.as_mut() {
            c.send(&msg);
        }
    }

    pub fn room(&self, name: &str) -> Option<RoomInfo> {
        self.conn.as_ref().and_then(|c| c.state.lock().unwrap().rooms.iter().find(|r| r.name == name).cloned())
    }

    /// 在本机启动一个指挥官程序，让它连到服务器的 `room` 房间、指挥 `side`。
    pub fn launch_local(&mut self, room: &str, side: Faction, cmd: &str) -> Result<(), String> {
        let cmd = cmd.trim();
        if cmd.is_empty() {
            return Err("本机程序的启动命令是空的".into());
        }
        let child = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .env("P571_ADDR", &self.server)
            .env("P571_ROOM", room)
            .env("P571_SIDE", if side == Faction::Blue { "blue" } else { "red" })
            .spawn()
            .map_err(|e| format!("启动本机程序失败：{e}"))?;
        self.children.push(child);
        Ok(())
    }
}

impl Drop for LobbyUi {
    fn drop(&mut self) {
        for c in self.children.iter_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn state_text(r: &RoomInfo) -> egui::RichText {
    match r.state.as_str() {
        "playing" => egui::RichText::new(if r.paused { "暂停" } else { "对战中" }).color(Color32::from_rgb(80, 200, 120)),
        "waiting" => egui::RichText::new("等人").color(YELLOW),
        _ => egui::RichText::new("已结束").weak(),
    }
}

fn seat_text(name: &str, seat: &str) -> String {
    if !name.is_empty() {
        name.to_string()
    } else if !seat.is_empty() {
        format!("{}（启动中）", builtin_ai_name(seat).unwrap_or(seat))
    } else {
        "空位".to_string()
    }
}

impl App {
    /// 大厅界面（中央面板）。
    pub fn lobby_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // 建房成功：记下密钥，启动本机程序，进房
        let created = self.lobby.conn.as_ref().and_then(|c| c.state.lock().unwrap().created.take());
        if let Some((room, key)) = created {
            self.lobby.my_rooms.insert(room.clone(), key);
            if let Some(side) = self.lobby.solo.as_mut().filter(|s| s.room.is_none()).map(|s| {
                s.room = Some(room.clone());
                s.side
            }) {
                // 单机：以我方视角进房，坐进我方座位
                self.enter_room_as(&room, side, &ctx);
                match super::command::CommandSeat::connect(&self.lobby.server, &self.lobby.nickname, &room, side) {
                    Ok(c) => self.cmd = super::command::Command { seat: Some(c), ..Default::default() },
                    Err(e) => self.error = Some(format!("坐不进我方座位：{e}")),
                }
            } else {
                self.enter_room(&room, &ctx);
            }
            return;
        }
        if self.lobby.solo.as_ref().is_some_and(|s| s.room.is_none()) {
            // 单机：等本机服务器回“房间建好了”
            if let Some(e) = self.lobby.conn.as_ref().and_then(|c| c.state.lock().unwrap().error.clone()) {
                self.error = Some(format!("单机模式开房失败：{e}"));
                self.lobby.end_solo();
                self.lobby.connect(&ctx);
            } else {
                ui.centered_and_justified(|ui| ui.heading("单机模式启动中……"));
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
        }
        let (rooms, finished, lobby_err, lost, connected) = match self.lobby.conn.as_ref() {
            Some(c) => {
                let s = c.state.lock().unwrap();
                (s.rooms.clone(), s.finished.clone(), s.error.clone(), s.lost.clone(), s.connected)
            }
            None => (Vec::new(), Vec::new(), None, None, false),
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.heading("PROJECT 571 · 对战大厅");
                if ui.selectable_label(self.rules.open, "规则").clicked() {
                    self.rules.open = !self.rules.open;
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("服务器");
                let text = if self.lobby.custom { "自定义".to_string() } else { format!("571 官方服务器（{OFFICIAL_SERVER}）") };
                egui::ComboBox::from_id_salt("server").selected_text(text).width(260.0).show_ui(ui, |ui| {
                    if ui.selectable_label(!self.lobby.custom, format!("571 官方服务器（{OFFICIAL_SERVER}）")).clicked() {
                        self.lobby.custom = false;
                        self.lobby.server = OFFICIAL_SERVER.to_string();
                    }
                    if ui.selectable_label(self.lobby.custom, "自定义").clicked() {
                        self.lobby.custom = true;
                    }
                });
                if self.lobby.custom {
                    ui.add(egui::TextEdit::singleline(&mut self.lobby.server).desired_width(180.0).hint_text("地址:端口"));
                }
                ui.label("昵称");
                ui.add(egui::TextEdit::singleline(&mut self.lobby.nickname).desired_width(120.0));
                if ui.button(if connected { "重新连接" } else { "连接" }).clicked() {
                    self.lobby.connect(&ctx);
                }
                if connected {
                    ui.colored_label(Color32::from_rgb(80, 200, 120), format!("● 已连接 {}", self.lobby.server));
                } else if let Some(e) = self.lobby.connect_error.clone().or(lost) {
                    ui.colored_label(ERROR, e);
                }
                ui.separator();
                if ui.button("本机对战（不联网）").on_hover_text("在本机启动游戏本体，双方由本机的自带 AI 或你的程序指挥").clicked() {
                    self.start_local(&ctx);
                }
                ui.menu_button("打开复盘", |ui| {
                    let files = super::replay::recent_replays(20);
                    if files.is_empty() {
                        ui.weak(format!("还没有复盘。对局中点“导出复盘”，文件会存在 {}", super::replay::replay_dir().display()));
                    }
                    for f in files {
                        let name = f.file_stem().and_then(|s| s.to_str()).unwrap_or("?").to_string();
                        let label = match super::replay::read_meta(&f) {
                            Some(m) => format!("{}　{}", m.line(), m.saved.chars().take(10).collect::<String>()),
                            None => name,
                        };
                        if ui.button(label).clicked() {
                            self.open_replay(&f, &ctx);
                            ui.close();
                        }
                    }
                });
            });
            if let Some(e) = &lobby_err {
                ui.colored_label(ERROR, e);
            }
            if let Some(e) = &self.error {
                ui.colored_label(ERROR, e);
            }
            ui.separator();
            self.solo_box(ui, &ctx);
            ui.separator();

            ui.columns(2, |cols| {
                // ---- 房间列表
                let ui = &mut cols[0];
                ui.heading(format!("房间（{}）", rooms.len()));
                if rooms.is_empty() {
                    ui.weak(if connected { "现在没有房间，右边新建一个。" } else { "还没连上服务器。" });
                }
                let mut enter: Option<String> = None;
                egui::Grid::new("rooms").striped(true).num_columns(7).spacing([12.0, 6.0]).show(ui, |ui| {
                    if !rooms.is_empty() {
                        for h in ["房间", "状态", "蓝方 vs 红方", "进度", "速度", "观众", ""] {
                            ui.label(egui::RichText::new(h).weak());
                        }
                        ui.end_row();
                    }
                    for r in &rooms {
                        let mine = self.lobby.my_rooms.contains_key(&r.name);
                        ui.label(format!("{}{}", r.name, if mine { " ★" } else { "" })).on_hover_text(if r.owner.is_empty() { "指挥官程序自动配对的房间".to_string() } else { format!("房主 {}", r.owner) });
                        ui.label(state_text(r));
                        ui.horizontal(|ui| {
                            ui.colored_label(BLUE_EDGE, seat_text(&r.blue, &r.blue_seat));
                            ui.weak("vs");
                            ui.colored_label(RED_EDGE, seat_text(&r.red, &r.red_seat));
                        });
                        ui.label(if r.state == "playing" { format!("开战 {}", project571_rs::engine::battle_elapsed(r.tick)) } else { format!("每方 {} 连", r.size) });
                        ui.label(speed_label(r.tick_ms));
                        ui.label(r.watchers.to_string());
                        if ui.button(if mine { "进入" } else { "观战" }).clicked() {
                            enter = Some(r.name.clone());
                        }
                        ui.end_row();
                    }
                });
                if let Some(room) = enter {
                    self.enter_room(&room, &ctx);
                }
                let mut download: Option<String> = None;
                if !finished.is_empty() {
                    ui.add_space(12.0);
                    ui.heading("最近结束");
                    for r in finished.iter().take(10) {
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(&r.name);
                            ui.colored_label(BLUE_EDGE, if r.blue.is_empty() { "-" } else { &r.blue });
                            ui.weak("vs");
                            ui.colored_label(RED_EDGE, if r.red.is_empty() { "-" } else { &r.red });
                            ui.label(r.winner.clone().map(|w| format!("{w} 胜")).unwrap_or_default());
                            ui.weak(&r.reason);
                            if !r.replay.is_empty() && ui.small_button("下载复盘").on_hover_text("从服务器下载这局的复盘（全知画面），存到本机复盘目录并打开").clicked() {
                                download = Some(r.replay.clone());
                            }
                        });
                    }
                }

                if let Some(file) = download {
                    match download_replay(&self.lobby.server, &file) {
                        Ok(path) => self.open_replay(&path, &ctx),
                        Err(e) => self.error = Some(format!("下载复盘失败：{e}")),
                    }
                }

                // ---- 新建房间：只起个名字，进房后再设座位、规模、速度
                let ui = &mut cols[1];
                ui.heading("新建房间");
                ui.weak("你当房主。进房后设两边座位（等人 / 服务器 AI / 本机程序）、规模和速度，人齐了点“开始对战”。");
                ui.horizontal(|ui| {
                    ui.label("房间名");
                    ui.add(egui::TextEdit::singleline(&mut self.lobby.new_name).hint_text("可不填，自动起名").desired_width(200.0));
                });
                ui.add_space(6.0);
                if ui.add_enabled(connected, egui::Button::new("新建房间")).clicked() {
                    self.error = None;
                    let name = self.lobby.new_name.trim().to_string();
                    self.lobby.send(ClientMsg::CreateRoom { room: (!name.is_empty()).then_some(name), size: Some(100), tick_ms: Some(self.lobby.new_speed), blue: None, red: None });
                }
            });
        });
    }

    /// 进某个房间观战（自己建的房间带上房主密钥）。
    pub fn enter_room(&mut self, room: &str, ctx: &egui::Context) {
        self.enter_room_as(room, Faction::Blue, ctx);
    }

    /// 以某一方的视角进房（比赛中服务器只发这一方看得见的东西）；换视角就重新连一次。
    pub fn enter_room_as(&mut self, room: &str, side: Faction, ctx: &egui::Context) {
        let key = self.lobby.my_rooms.get(room).cloned();
        match Link::connect_room(&self.lobby.server, &self.lobby.nickname, room, key, side, ctx.clone()) {
            Ok(l) => {
                self.reset_view();
                self.perspective = Some(side);
                self.link = Some(l);
                self.room = Some(room.to_string());
                self.screen = Screen::Game;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("进不了房间 {room}：{e}")),
        }
    }

    /// 房间面板（观战界面右侧）：房主在这里设座位、规模、速度，开局、关房。
    pub fn room_panel(&mut self, ui: &mut egui::Ui, room: &str) {
        let info = self.lobby.room(room);
        let key = self.lobby.my_rooms.get(room).cloned();
        let owner = self.link.as_ref().is_some_and(|l| l.is_owner()) && key.is_some();
        let solo = self.lobby.solo.as_ref().is_some_and(|s| s.room.as_deref() == Some(room));
        if solo {
            ui.heading("单机对战");
        } else {
            ui.heading(format!("房间 {room}{}", if owner { "（你是房主）" } else { "" }));
        }
        let Some(info) = info else {
            ui.weak("房间信息加载中，或房间已关闭。");
            return;
        };
        ui.weak(format!(
            "{}每方 {} 连 · {} · 观众 {}",
            if info.owner.is_empty() { String::new() } else { format!("房主 {} · ", info.owner) },
            info.size,
            speed_label(info.tick_ms),
            info.watchers
        ));
        if info.state == "playing" {
            ui.weak(if solo { "比赛中只有你这一方的视野，打完后可以看全知。暂停 / 调速在顶栏。" } else { "比赛中只能看一方的视角（顶栏切换蓝方 / 红方），打完后可以看全知。" });
        }
        if let Some(e) = &info.error {
            ui.colored_label(ERROR, e);
        }
        if info.state != "waiting" {
            return;
        }
        if info.reason.starts_with("上一局") {
            ui.colored_label(SELECT, &info.reason);
            if let Some(w) = &info.winner {
                ui.colored_label(SELECT, format!("{w} 胜，剩余 {}:{}", info.blue_left, info.red_left));
            }
        }
        let key = key.unwrap_or_default();
        let mut switch_to: Option<Faction> = None;
        for (k, (side, label, color)) in [(Faction::Blue, "蓝方", BLUE_EDGE), (Faction::Red, "红方", RED_EDGE)].into_iter().enumerate() {
            let (name, seat) = if k == 0 { (&info.blue, &info.blue_seat) } else { (&info.red, &info.red_seat) };
            ui.add_space(4.0);
            let mine = self.cmd.seat.as_ref().is_some_and(|s| s.side == side && s.room == room);
            ui.horizontal(|ui| {
                ui.colored_label(color, label);
                ui.label(if mine { "你在指挥这边".to_string() } else if name.is_empty() { if seat.is_empty() { "空位，等人连入".to_string() } else { "AI 启动中".to_string() } } else { format!("{name} 已就位") });
                if mine {
                    if ui.button("离开座位").clicked() {
                        self.cmd = super::command::Command::default();
                    }
                } else if seat.is_empty() && name.is_empty() && self.cmd.seat.is_none() && ui.button("我来指挥").on_hover_text("你亲手指挥这一方（钢铁雄心式：框选部队、右键下命令）").clicked() {
                    match super::command::CommandSeat::connect(&self.lobby.server, &self.lobby.nickname, room, side) {
                        Ok(c) => {
                            self.cmd = super::command::Command { seat: Some(c), ..Default::default() };
                            switch_to = Some(side);
                        }
                        Err(e) => self.error = Some(format!("坐不进去：{e}")),
                    }
                }
            });
            if !owner {
                // 不是房主也能把自己的程序带进空着的“等人连入”座位
                if seat.is_empty() && name.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.lobby.local_cmd[k]).hint_text("你的指挥官程序启动命令").desired_width(200.0));
                        if ui.button("用本机程序加入").clicked() {
                            let cmd = self.lobby.local_cmd[k].clone();
                            if let Err(e) = self.lobby.launch_local(room, side, &cmd) {
                                self.error = Some(e);
                            }
                        }
                    });
                }
                continue;
            }
            ui.horizontal(|ui| {
                let cur = if seat.is_empty() { SeatChoice::Wait } else { SeatChoice::Ai(seat.clone()) };
                let label = |c: &SeatChoice| match c {
                    SeatChoice::Ai(id) => builtin_ai_name(id).unwrap_or(id).to_string(),
                    SeatChoice::Wait => "等人 / 本机程序".to_string(),
                };
                let mut pick: Option<SeatChoice> = None;
                egui::ComboBox::from_id_salt(("seat", k)).selected_text(label(&cur)).width(180.0).show_ui(ui, |ui| {
                    let all = std::iter::once(SeatChoice::Wait).chain(opponent_ais().into_iter().map(|(id, _)| SeatChoice::Ai(id.to_string())));
                    for c in all {
                        if ui.selectable_label(cur == c, label(&c)).clicked() && cur != c {
                            pick = Some(c);
                        }
                    }
                });
                if let Some(c) = pick {
                    self.lobby.send(ClientMsg::SetSeat { room: room.to_string(), key: key.clone(), side, ai: c.server_ai() });
                }
            });
            if seat.is_empty() && name.is_empty() {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.lobby.local_cmd[k]).hint_text("本机程序：启动命令").desired_width(200.0));
                    if ui.button("启动").on_hover_text("在本机启动你的指挥官程序，让它坐进这个座位").clicked() {
                        let cmd = self.lobby.local_cmd[k].clone();
                        if let Err(e) = self.lobby.launch_local(room, side, &cmd) {
                            self.error = Some(e);
                        }
                    }
                });
            }
        }
        // 坐进座位后，观战视角切到这一方
        if let Some(f) = switch_to {
            if self.link.as_ref().is_some_and(|l| l.side != f) {
                let ctx = ui.ctx().clone();
                self.enter_room_as(room, f, &ctx);
            }
        }
        if owner {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("规模");
                for n in [50, 100, 250] {
                    if ui.selectable_label(info.size == n, format!("{n} vs {n}")).clicked() && info.size != n {
                        self.lobby.send(ClientMsg::ConfigRoom { room: room.to_string(), key: key.clone(), size: Some(n) });
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("速度");
                for (l, ms) in SPEEDS {
                    ui.selectable_value(&mut self.lobby.new_speed, ms, l);
                }
            });
            let ready = !info.blue.is_empty() && !info.red.is_empty();
            // 单机：两边都就位就自动开第一局
            if let Some(solo) = self.lobby.solo.as_mut().filter(|s| s.room.as_deref() == Some(room) && !s.started) {
                if ready {
                    solo.started = true;
                    self.lobby.send(ClientMsg::StartRoom { room: room.to_string(), key: key.clone(), tick_ms: Some(self.lobby.new_speed) });
                } else {
                    ui.weak("等 AI 就位，马上自动开局……");
                }
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(ready, egui::Button::new(if info.reason.starts_with("上一局") { "▶ 再来一局" } else { "▶ 开始对战" })).on_disabled_hover_text("两边都就位后才能开始").clicked() {
                    self.lobby.send(ClientMsg::StartRoom { room: room.to_string(), key: key.clone(), tick_ms: Some(self.lobby.new_speed) });
                }
                if ui.button("关闭房间").clicked() {
                    self.lobby.send(ClientMsg::CloseRoom { room: room.to_string(), key: key.clone() });
                }
            });
        } else {
            ui.weak(format!("也可以在别处启动你的程序：连 {}，hello 里带 room = \"{room}\"。人齐后由房主开局。", self.lobby.server));
        }
    }
}

impl App {
    /// 大厅里的单机模式面板。
    fn solo_box(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("单机模式（你 vs AI）");
        ui.weak("不联网：你亲手指挥一方，对手从自带 AI 里选。画面只有你这一方的视野。左键点选 / 框选部队；选中后右键单击移动（点敌军就是进攻），按住右键拖动拉出阵线布阵，左下角选阵型；⌘/Ctrl+数字编队、数字选队，H 原地固守。镜头：WASD 平移、QE 旋转、滚轮缩放，没选中部队时按住右键拖动也能转镜头。");
        ui.horizontal_wrapped(|ui| {
            ui.label("对手");
            let ais = opponent_ais();
            let cur = builtin_ai_name(&self.lobby.solo_ai).unwrap_or(&self.lobby.solo_ai).to_string();
            egui::ComboBox::from_id_salt("solo_ai").selected_text(cur).width(180.0).show_ui(ui, |ui| {
                for (id, name) in ais {
                    ui.selectable_value(&mut self.lobby.solo_ai, id.to_string(), name);
                }
            });
            ui.label("我方");
            ui.selectable_value(&mut self.lobby.solo_side, Faction::Blue, egui::RichText::new("蓝方").color(BLUE_EDGE));
            ui.selectable_value(&mut self.lobby.solo_side, Faction::Red, egui::RichText::new("红方").color(RED_EDGE));
            ui.label("规模");
            for n in [50, 100, 250] {
                ui.selectable_value(&mut self.lobby.solo_size, n, format!("{n} vs {n}"));
            }
            ui.label("速度");
            for (l, ms) in SPEEDS {
                ui.selectable_value(&mut self.lobby.new_speed, ms, l);
            }
            if ui.button(egui::RichText::new("▶ 开始单机").strong()).clicked() {
                self.start_solo(ctx);
            }
        });
    }

    /// 启动单机模式：本机后台起对战服务器 → 大厅连过去 → 开房（对面放 AI）；房间建好后由 `lobby_screen` 坐进我方座位。
    pub fn start_solo(&mut self, ctx: &egui::Context) {
        self.error = None;
        self.lobby.end_solo();
        let r = (|| -> io::Result<(Child, String)> {
            // 先同时占两个空闲端口拿到端口号，再放开给服务器用
            let (l1, l2) = (std::net::TcpListener::bind("127.0.0.1:0")?, std::net::TcpListener::bind("127.0.0.1:0")?);
            let (game, admin) = (l1.local_addr()?.to_string(), l2.local_addr()?.to_string());
            drop((l1, l2));
            let dir = super::replay::replay_dir();
            let mut child = Command::new(sibling("p571-server")?)
                .args(["--game", &game, "--admin", &admin, "--wait", "86400", "--max-rooms", "2", "--max-size", "250"])
                .arg("--replays")
                .arg(&dir)
                .args(["--replay-keep", "100000", "--exit-with-parent"])
                // 管道一直开着；本程序不管怎么退出（包括崩溃），管道一关服务器就跟着退
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            // 等服务器开好端口
            let sock: std::net::SocketAddr = game.parse().map_err(io::Error::other)?;
            let t0 = Instant::now();
            while TcpStream::connect_timeout(&sock, std::time::Duration::from_millis(200)).is_err() {
                if t0.elapsed().as_secs() >= 5 || child.try_wait()?.is_some() {
                    let _ = child.kill();
                    return Err(io::Error::other("本机服务器没能启动"));
                }
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            Ok((child, game))
        })();
        let (child, addr) = match r {
            Ok(x) => x,
            Err(e) => {
                self.error = Some(format!("单机模式启动失败：{e}"));
                return;
            }
        };
        let solo = Solo { server: child, prev_server: self.lobby.server.clone(), prev_custom: self.lobby.custom, side: self.lobby.solo_side, room: None, started: false };
        self.lobby.server = addr;
        self.lobby.custom = true;
        self.lobby.solo = Some(solo);
        self.lobby.connect(ctx);
        if self.lobby.conn.is_none() {
            self.error = self.lobby.connect_error.clone();
            self.lobby.end_solo();
            return;
        }
        let ai = Some(self.lobby.solo_ai.clone());
        let (blue, red) = if self.lobby.solo_side == Faction::Blue { (None, ai) } else { (ai, None) };
        let size = self.lobby.solo_size;
        let tick_ms = self.lobby.new_speed;
        self.lobby.send(ClientMsg::CreateRoom { room: Some("单机".into()), size: Some(size), tick_ms: Some(tick_ms), blue, red });
        self.screen = Screen::Lobby;
    }
}

/// 从对战服务器的后台端口（与对战端口同一主机的 5711）下载复盘，存进本机复盘目录，返回本地路径。
pub fn download_replay(server: &str, file: &str) -> std::io::Result<std::path::PathBuf> {
    use std::io::{Read, Write};
    let host = server.rsplit_once(':').map(|(h, _)| h).unwrap_or(server);
    let addr = format!("{host}:5711");
    let sock = std::net::ToSocketAddrs::to_socket_addrs(&addr)?.next().ok_or_else(|| std::io::Error::other(format!("解析不了 {addr}")))?;
    let mut s = std::net::TcpStream::connect_timeout(&sock, std::time::Duration::from_secs(5))?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
    write!(s, "GET /replays/{file} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n")?;
    let mut resp = Vec::new();
    s.read_to_end(&mut resp)?;
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| std::io::Error::other("服务器回应不完整"))?;
    let head = String::from_utf8_lossy(&resp[..split]);
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
        return Err(std::io::Error::other(head.lines().next().unwrap_or("下载失败").to_string()));
    }
    let body = &resp[split + 4..];
    super::replay::decode(body)?; // 先确认是能放的复盘
    let dir = super::replay::replay_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("服务器_{file}"));
    std::fs::write(&path, body)?;
    Ok(path)
}
