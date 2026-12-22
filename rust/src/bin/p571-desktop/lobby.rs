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

/// 座位选择。
#[derive(Clone, PartialEq, Debug)]
pub enum SeatChoice {
    /// 等别人的指挥官连进来
    Wait,
    /// 服务器的自带 AI（easy / medium / hard）
    Ai(&'static str),
    /// 本机程序：在本机启动这条命令，让它连到服务器的这个房间
    Local,
}

impl SeatChoice {
    pub fn label(&self) -> String {
        match self {
            SeatChoice::Wait => "等人连入".into(),
            SeatChoice::Ai(id) => format!("服务器 {}", builtin_ai_name(id).unwrap_or(id)),
            SeatChoice::Local => "本机程序".into(),
        }
    }

    pub fn all() -> Vec<SeatChoice> {
        let mut v = vec![SeatChoice::Wait];
        v.extend(builtin_ais().into_iter().map(|(id, _)| SeatChoice::Ai(id)));
        v.push(SeatChoice::Local);
        v
    }

    /// 发给服务器的座位设置（本机程序在服务器看来也是“等人连入”）。
    pub fn server_ai(&self) -> Option<String> {
        match self {
            SeatChoice::Ai(id) => Some(id.to_string()),
            _ => None,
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
        let hello = serde_json::to_string(&ClientMsg::Lobby { name: name.to_string() }).unwrap();
        writer.write_all(format!("{hello}\n").as_bytes())?;
        let state = Arc::new(Mutex::new(LobbyState { connected: true, ..Default::default() }));
        let st = state.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let mut s = st.lock().unwrap();
                        match serde_json::from_str::<ServerMsg>(&line) {
                            Ok(ServerMsg::Rooms { rooms, finished }) => {
                                s.rooms = rooms;
                                s.finished = finished;
                            }
                            Ok(ServerMsg::RoomCreated { room, key }) => {
                                s.created = Some((room, key));
                                s.error = None;
                            }
                            Ok(ServerMsg::LobbyError { reason }) => s.error = Some(reason),
                            Ok(ServerMsg::End { reason, .. }) => s.lost = Some(reason),
                            _ => {}
                        }
                        drop(s);
                        ctx.request_repaint();
                    }
                }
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
        if let Ok(s) = serde_json::to_string(msg) {
            let _ = self.writer.write_all(format!("{s}\n").as_bytes());
        }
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
    // 新建房间表单
    pub new_name: String,
    pub new_size: i32,
    pub new_speed: u64,
    pub seats: [SeatChoice; 2],
    pub local_cmd: [String; 2],
    /// 本机程序座位启动的进程
    pub children: Vec<Child>,
    /// 等建房结果，拿到后要在本机启动的程序：[(阵营, 命令)]
    pending_local: Vec<(Faction, String)>,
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
            new_size: 100,
            new_speed: 200,
            seats: [SeatChoice::Wait, SeatChoice::Ai("hard")],
            local_cmd: [String::new(), String::new()],
            children: Vec::new(),
            pending_local: Vec::new(),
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
            self.lobby.my_rooms.insert(room.clone(), key.clone());
            for (side, cmd) in std::mem::take(&mut self.lobby.pending_local) {
                if let Err(e) = self.lobby.launch_local(&room, side, &cmd) {
                    self.error = Some(e);
                }
            }
            self.enter_room(&room, &ctx);
            return;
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
            ui.heading("PROJECT 571 · 对战大厅");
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
            });
            if let Some(e) = &lobby_err {
                ui.colored_label(ERROR, e);
            }
            if let Some(e) = &self.error {
                ui.colored_label(ERROR, e);
            }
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
                        ui.label(if r.state == "playing" { format!("第 {} 回合 · {}:{}", r.tick, r.blue_left, r.red_left) } else { format!("每方 {} 连", r.size) });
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
                        });
                    }
                }

                // ---- 新建房间
                let ui = &mut cols[1];
                ui.heading("新建房间");
                ui.weak("你当房主：设好两边座位，人齐了点“开始对战”。别人的指挥官程序连服务器时在 hello 里带上房间名就能坐进“等人连入”的座位。");
                egui::Grid::new("create").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label("房间名");
                    ui.add(egui::TextEdit::singleline(&mut self.lobby.new_name).hint_text("可不填，自动起名").desired_width(200.0));
                    ui.end_row();
                    ui.label("规模");
                    egui::ComboBox::from_id_salt("new_size").selected_text(format!("{0} vs {0}", self.lobby.new_size)).show_ui(ui, |ui| {
                        for n in [50, 100, 250] {
                            ui.selectable_value(&mut self.lobby.new_size, n, format!("{n} vs {n}"));
                        }
                    });
                    ui.end_row();
                    for (k, (label, color)) in [("蓝方", BLUE_EDGE), ("红方", RED_EDGE)].into_iter().enumerate() {
                        ui.colored_label(color, label);
                        ui.vertical(|ui| {
                            egui::ComboBox::from_id_salt(format!("seat{k}")).selected_text(self.lobby.seats[k].label()).width(200.0).show_ui(ui, |ui| {
                                for c in SeatChoice::all() {
                                    let l = c.label();
                                    ui.selectable_value(&mut self.lobby.seats[k], c, l);
                                }
                            });
                            if self.lobby.seats[k] == SeatChoice::Local {
                                ui.add(egui::TextEdit::singleline(&mut self.lobby.local_cmd[k]).hint_text("启动命令，如 python3 my_bot.py").desired_width(260.0));
                            }
                        });
                        ui.end_row();
                    }
                    ui.label("速度");
                    ui.horizontal(|ui| {
                        for (l, ms) in SPEEDS {
                            ui.selectable_value(&mut self.lobby.new_speed, ms, l);
                        }
                    });
                    ui.end_row();
                });
                ui.add_space(6.0);
                if ui.add_enabled(connected, egui::Button::new("创建并进入房间")).clicked() {
                    let mut ok = true;
                    let mut local = Vec::new();
                    for (k, f) in [Faction::Blue, Faction::Red].into_iter().enumerate() {
                        if self.lobby.seats[k] == SeatChoice::Local {
                            if self.lobby.local_cmd[k].trim().is_empty() {
                                self.error = Some("选了本机程序，请填上启动命令".into());
                                ok = false;
                            }
                            local.push((f, self.lobby.local_cmd[k].clone()));
                        }
                    }
                    if ok {
                        self.error = None;
                        self.lobby.pending_local = local;
                        let name = self.lobby.new_name.trim().to_string();
                        self.lobby.send(ClientMsg::CreateRoom {
                            room: (!name.is_empty()).then_some(name),
                            size: Some(self.lobby.new_size),
                            tick_ms: Some(self.lobby.new_speed),
                            blue: self.lobby.seats[0].server_ai(),
                            red: self.lobby.seats[1].server_ai(),
                        });
                    }
                }
            });
        });
    }

    /// 进某个房间观战（自己建的房间带上房主密钥）。
    pub fn enter_room(&mut self, room: &str, ctx: &egui::Context) {
        let key = self.lobby.my_rooms.get(room).cloned();
        match Link::connect_room(&self.lobby.server, &self.lobby.nickname, room, key, ctx.clone()) {
            Ok(l) => {
                self.reset_view();
                self.link = Some(l);
                self.room = Some(room.to_string());
                self.screen = Screen::Game;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("进不了房间 {room}：{e}")),
        }
    }

    /// 房间面板（观战界面右侧）：座位、开局、关房。
    pub fn room_panel(&mut self, ui: &mut egui::Ui, room: &str) {
        let info = self.lobby.room(room);
        let key = self.lobby.my_rooms.get(room).cloned();
        let owner = self.link.as_ref().is_some_and(|l| l.is_owner()) && key.is_some();
        ui.heading(format!("房间 {room}{}", if owner { "（你是房主）" } else { "" }));
        let Some(info) = info else {
            ui.weak("房间信息加载中，或房间已关闭。");
            return;
        };
        if !info.owner.is_empty() {
            ui.weak(format!("房主 {} · 每方 {} 连 · {} · 观众 {}", info.owner, info.size, speed_label(info.tick_ms), info.watchers));
        }
        if let Some(e) = &info.error {
            ui.colored_label(ERROR, e);
        }
        if info.state != "waiting" {
            return;
        }
        let key = key.unwrap_or_default();
        for (k, (side, label, color)) in [(Faction::Blue, "蓝方", BLUE_EDGE), (Faction::Red, "红方", RED_EDGE)].into_iter().enumerate() {
            let (name, seat) = if k == 0 { (&info.blue, &info.blue_seat) } else { (&info.red, &info.red_seat) };
            ui.horizontal(|ui| {
                ui.colored_label(color, label);
                ui.label(if name.is_empty() { if seat.is_empty() { "空位，等人连入".to_string() } else { "AI 启动中".to_string() } } else { format!("{name} 已就位") });
            });
            if owner {
                ui.horizontal(|ui| {
                    ui.weak("改成");
                    for c in [SeatChoice::Wait, SeatChoice::Ai("easy"), SeatChoice::Ai("medium"), SeatChoice::Ai("hard")] {
                        let cur = if seat.is_empty() { SeatChoice::Wait } else { SeatChoice::Ai(match seat.as_str() { "easy" => "easy", "medium" => "medium", _ => "hard" }) };
                        let short = match &c {
                            SeatChoice::Ai(id) => builtin_ai_name(id).unwrap_or(id).trim_end_matches(" AI").to_string(),
                            _ => "等人".to_string(),
                        };
                        if ui.selectable_label(cur == c, short).clicked() && cur != c {
                            let ai = c.server_ai();
                            self.lobby.send(ClientMsg::SetSeat { room: room.to_string(), key: key.clone(), side, ai });
                        }
                    }
                });
                if seat.is_empty() && name.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.lobby.local_cmd[k]).hint_text("本机程序启动命令").desired_width(190.0));
                        if ui.button("启动").clicked() {
                            let cmd = self.lobby.local_cmd[k].clone();
                            if let Err(e) = self.lobby.launch_local(room, side, &cmd) {
                                self.error = Some(e);
                            }
                        }
                    });
                }
            }
        }
        if owner {
            ui.horizontal(|ui| {
                ui.label("开局速度");
                for (l, ms) in SPEEDS {
                    ui.selectable_value(&mut self.lobby.new_speed, ms, l);
                }
            });
            let ready = !info.blue.is_empty() && !info.red.is_empty();
            ui.horizontal(|ui| {
                if ui.add_enabled(ready, egui::Button::new("▶ 开始对战")).on_disabled_hover_text("两边都就位后才能开始").clicked() {
                    self.lobby.send(ClientMsg::StartRoom { room: room.to_string(), key: key.clone(), tick_ms: Some(self.lobby.new_speed) });
                }
                if ui.button("关闭房间").clicked() {
                    self.lobby.send(ClientMsg::CloseRoom { room: room.to_string(), key: key.clone() });
                }
            });
        } else {
            ui.weak(format!("让你的指挥官程序连 {}，hello 里带 \"room\":\"{room}\" 就能坐进空位。", self.lobby.server));
        }
    }
}
