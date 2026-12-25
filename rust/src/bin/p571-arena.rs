//! 本机 AI 上服务器对战：以房主身份在对战服务器开一个房间（两边座位都是“等人连入”），
//! 在本机启动两个 p571-bot 指挥官连进这个房间，两边都到齐就开局；打完打印结果，可连打多局。
//! 观众用桌面客户端进大厅、点这个房间观战。
//!
//! 用法：p571-arena --blue lab-gpt --red lab-claude [--server 157.10.162.210:5710] [--room 名字]
//!       [--size 300] [--tick-ms 200] [--games 1]
use project571_rs::arena::{builtin_ai_name, ClientMsg, ServerMsg};
use project571_rs::wire::{encode_client, ServerReader};
use std::io::{BufReader, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let server = get("--server").unwrap_or_else(|| "157.10.162.210:5710".into());
    let blue = get("--blue").expect("--blue <AI ID>");
    let red = get("--red").expect("--red <AI ID>");
    let size: i32 = get("--size").and_then(|v| v.parse().ok()).unwrap_or(project571_rs::engine::DEFAULT_UNITS_PER_SIDE);
    let tick_ms: u64 = get("--tick-ms").and_then(|v| v.parse().ok()).unwrap_or(200);
    let games: u32 = get("--games").and_then(|v| v.parse().ok()).unwrap_or(1);
    let name = |id: &str| builtin_ai_name(id).unwrap_or(id).to_string();
    let room = get("--room").unwrap_or_else(|| format!("{}-vs-{}", name(&blue), name(&red)));
    if let Err(e) = run(&server, &room, &blue, &red, size, tick_ms, games) {
        eprintln!("[p571-arena] 出错：{e}");
        std::process::exit(1);
    }
}

fn spawn_bot(server: &str, room: &str, id: &str, side: &str) -> std::io::Result<Child> {
    let exe = std::env::current_exe()?.with_file_name("p571-bot");
    let label = format!("{}（本机）", builtin_ai_name(id).unwrap_or(id));
    Command::new(exe)
        .args(["--addr", server, "--side", side, "--doctrine", id, "--name", &label])
        .env("P571_ROOM", room)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

fn run(server: &str, room_req: &str, blue: &str, red: &str, size: i32, tick_ms: u64, games: u32) -> std::io::Result<()> {
    let mut room_name = room_req.to_string();
    let stream = TcpStream::connect(server)?;
    stream.set_nodelay(true)?;
    let mut w = stream.try_clone()?;
    let send = |w: &mut TcpStream, m: ClientMsg| w.write_all(&encode_client(&m));
    send(&mut w, ClientMsg::Lobby { name: "本机AI擂台".into() })?;
    send(&mut w, ClientMsg::CreateRoom { room: Some(room_req.into()), size: Some(size), tick_ms: Some(tick_ms), blue: None, red: None })?;
    let (tx, rx) = mpsc::channel::<ServerMsg>();
    std::thread::spawn(move || {
        let mut r = ServerReader::new(BufReader::new(stream));
        while let Ok(Some(m)) = r.next() {
            if tx.send(m).is_err() {
                break;
            }
        }
    });
    let mut key: Option<String> = None;
    let mut bots: Vec<Child> = Vec::new();
    let mut played = 0u32;
    let mut playing = false;
    let mut start_sent = Instant::now() - Duration::from_secs(60);
    let mut done_at: Option<Instant> = None;
    loop {
        let msg = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(m) => m,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return Err(std::io::Error::other("与服务器的连接断开了")),
        };
        match msg {
            ServerMsg::RoomCreated { room: r, key: k } => {
                room_name = r; // 服务器可能改写房间名（去掉空格等）
                let room = room_name.as_str();
                println!("[p571-arena] 已在 {server} 开房间「{room}」，本机启动 蓝 {blue} / 红 {red}");
                key = Some(k);
                bots.push(spawn_bot(server, room, blue, "blue")?);
                bots.push(spawn_bot(server, room, red, "red")?);
            }
            ServerMsg::LobbyError { reason } => {
                eprintln!("[p571-arena] 服务器：{reason}");
                if key.is_none() {
                    return Err(std::io::Error::other(reason));
                }
            }
            ServerMsg::Rooms { rooms, .. } => {
                let Some(k) = key.clone() else { continue };
                let room = room_name.as_str();
                let Some(info) = rooms.iter().find(|r| r.name == room) else {
                    return Err(std::io::Error::other("房间被关掉了"));
                };
                match info.state.as_str() {
                    "playing" => playing = true,
                    _ if playing => {
                        playing = false;
                        played += 1;
                        println!(
                            "[p571-arena] 第 {played} 局：{}（{}，开战 {}，剩余 蓝 {} / 红 {}）",
                            if info.reason.is_empty() { "结束" } else { &info.reason },
                            project571_rs::engine::battle_clock(info.tick),
                            project571_rs::engine::battle_elapsed(info.tick),
                            info.blue_left,
                            info.red_left
                        );
                        for b in bots.iter_mut() {
                            let _ = b.wait();
                        }
                        bots.clear();
                        if played >= games {
                            done_at = Some(Instant::now());
                        } else {
                            bots.push(spawn_bot(server, room, blue, "blue")?);
                            bots.push(spawn_bot(server, room, red, "red")?);
                        }
                    }
                    _ => {
                        if let Some(t) = done_at {
                            // 结果画面留 60 秒给观众，然后关房退出
                            if t.elapsed() > Duration::from_secs(60) {
                                send(&mut w, ClientMsg::CloseRoom { room: room.into(), key: k })?;
                                return Ok(());
                            }
                            continue;
                        }
                        let ready = !info.blue.is_empty() && !info.red.is_empty(); // 等人座位开局前不算 online，看名字
                        if ready && start_sent.elapsed() > Duration::from_secs(5) {
                            send(&mut w, ClientMsg::StartRoom { room: room.into(), key: k, tick_ms: Some(tick_ms) })?;
                            start_sent = Instant::now();
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
