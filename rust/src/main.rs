//! Project 571 网页服务：提供前端页面与 /api/* 接口，
//! 直接复用同一份前端（`frontend/dist`）。账号/SQLite 战绩暂未移植。
//! 对局由游戏本体（`arena::Session`）推进；AI 方是独立的 `p571-bot` 进程，经 TCP 协议下令（见 docs/protocol.md）。
//! 默认端口 5711，可用环境变量 `P571_PORT` 修改。

use axum::{
    body::Bytes,
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use project571_rs::arena::Session;
use project571_rs::engine::*;
use std::time::Duration;
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use tower_http::services::{ServeDir, ServeFile};

type Shared = Arc<Mutex<Game>>;

fn json_response(status: StatusCode, body: Vec<u8>) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response()
}

fn ok<T: serde::Serialize>(v: &T) -> Response {
    match serde_json::to_vec(v) {
        Ok(b) => json_response(StatusCode::OK, b),
        Err(_) => json_response(StatusCode::INTERNAL_SERVER_ERROR, r#"{"error":"序列化失败"}"#.as_bytes().to_vec()),
    }
}

fn err(status: StatusCode, msg: &str) -> Response {
    json_response(status, serde_json::to_vec(&serde_json::json!({ "error": msg })).unwrap())
}

fn decode<T: for<'de> Deserialize<'de>>(body: &Bytes) -> Result<T, ()> {
    if body.len() > 1 << 16 {
        return Err(());
    }
    serde_json::from_slice(body).map_err(|_| ())
}

/// 网页对局：游戏本体（`Session`）+ 双方指挥官。AI 方是独立的 `p571-bot` 进程，人打 AI 时蓝方由网页玩家直接下令。
struct Game {
    sess: Session,
}

fn bot_path() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let p = exe.with_file_name("p571-bot");
    if p.exists() {
        Ok(p)
    } else {
        Err(format!("找不到指挥官程序 {}，请先在 rust/ 下运行 cargo build --release", p.display()))
    }
}

fn push_log(w: &mut World, msg: String) {
    w.logs.insert(0, format!("[T+{:02}] {}", w.tick, msg));
    w.logs.truncate(60);
}

fn side_name(f: Faction) -> &'static str {
    if f == Faction::Blue { "蓝方" } else { "红方" }
}

/// 给 `side` 启动一个指定流派的指挥官进程并接入。
fn launch_bot(sess: &mut Session, side: Faction, doctrine: Doctrine) -> Result<(), String> {
    let bot = bot_path()?;
    let cmd = format!("'{}' --doctrine {} --name '自带AI·{}'", bot.display(), doctrine_id(doctrine), doctrine.name());
    let who = sess.launch(side, &cmd, Duration::from_secs(10)).map_err(|e| format!("{}指挥官进程启动失败：{e}", side_name(side)))?;
    let addr = sess.addr();
    push_log(&mut sess.world, format!("{}指挥官已接入：{}，经 {} 按协议下令", side_name(side), who, addr));
    Ok(())
}

fn doctrine_id(d: Doctrine) -> &'static str {
    match d {
        Doctrine::Balanced => "balanced",
        Doctrine::Spearhead => "spearhead",
        Doctrine::Dispersed => "dispersed",
        Doctrine::Attrition => "attrition",
        Doctrine::Counter => "counter",
    }
}

fn new_game(mode: GameMode, blue: Doctrine, red: Doctrine, size: i32) -> Result<Game, String> {
    let world = World::new_scaled(mode, blue, red, size);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    // 实时：网页按倍速推进回合，本体每回合只执行已送到的命令，不等指挥官；AI 慢了是 AI 自己的问题
    let mut sess = Session::new(world, listener, 1000, i32::MAX);
    launch_bot(&mut sess, Faction::Blue, blue)?;
    /* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
    if mode == GameMode::Eve {
        launch_bot(&mut sess, Faction::Blue, blue)?;
    } else {
        sess.set_local(Faction::Blue, "网页玩家");
    }
    */
    launch_bot(&mut sess, Faction::Red, red)?;
    sess.start();
    Ok(Game { sess })
}

async fn get_state(State(s): State<Shared>) -> Response {
    let mut g = s.lock().unwrap();
    let st = g.sess.world.snapshot();
    ok(&st)
}

#[derive(Deserialize, Default)]
struct TickReq {
    #[serde(default)]
    steps: i64,
}

async fn post_tick(State(s): State<Shared>, body: Bytes) -> Response {
    let req: TickReq = decode(&body).unwrap_or_default();
    let steps = if req.steps <= 0 { 1 } else { req.steps.min(20) };
    let mut g = s.lock().unwrap();
    for _ in 0..steps {
        if g.sess.world.winner.is_some() {
            break;
        }
        g.sess.round();
    }
    // 推进回合的响应用轻量快照：格子只给控制方字符串，完整格子数据由 /api/state 与开局时提供
    let st = g.sess.world.snapshot_lite();
    ok(&st)
}

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
#[derive(Deserialize, Default)]
struct OrderReq {
    #[serde(default)]
    unit_id: String,
    #[serde(default)]
    unit_ids: Vec<String>,
    #[serde(default)]
    q: i32,
    #[serde(default)]
    r: i32,
    #[serde(default)]
    hold: bool,
}

async fn post_order(State(s): State<Shared>, body: Bytes) -> Response {
    let Ok(req) = decode::<OrderReq>(&body) else {
        return err(StatusCode::BAD_REQUEST, "请求参数解析失败");
    };
    let mut ids = req.unit_ids;
    if ids.is_empty() && !req.unit_id.trim().is_empty() {
        ids = vec![req.unit_id.trim().to_string()];
    }
    if ids.is_empty() {
        return err(StatusCode::BAD_REQUEST, "需要指定 unit_id 或 unit_ids");
    }
    let mut g = s.lock().unwrap();
    match g.sess.world.issue_order(&ids, Axial { q: req.q, r: req.r }, req.hold) {
        Ok(st) => ok(&st),
        Err(e) => err(StatusCode::BAD_REQUEST, &e),
    }
}

*/

#[derive(Deserialize, Default)]
struct AiReq {
    #[serde(default)]
    blue_ai: String,
    #[serde(default)]
    red_ai: String,
}

/// 对局中更换流派：关掉该方旧的指挥官进程，换一个新流派的进程接入。
async fn post_ai(State(s): State<Shared>, body: Bytes) -> Response {
    let Ok(req) = decode::<AiReq>(&body) else {
        return err(StatusCode::BAD_REQUEST, "请求参数解析失败");
    };
    let mut g = s.lock().unwrap();
    let w = &g.sess.world;
    let (old_b, old_r, mode) = (w.blue_ai, w.red_ai, w.mode);
    let new_b = Doctrine::normalize(&req.blue_ai, old_b);
    let new_r = Doctrine::normalize(&req.red_ai, old_r);
    if mode == GameMode::Eve && new_b != old_b {
        if let Err(e) = launch_bot(&mut g.sess, Faction::Blue, new_b) {
            return err(StatusCode::INTERNAL_SERVER_ERROR, &e);
        }
    }
    if new_r != old_r {
        if let Err(e) = launch_bot(&mut g.sess, Faction::Red, new_r) {
            return err(StatusCode::INTERNAL_SERVER_ERROR, &e);
        }
    }
    let st = g.sess.world.set_doctrines(doctrine_id(new_b), doctrine_id(new_r));
    ok(&st)
}

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
async fn post_surrender(State(s): State<Shared>) -> Response {
    let mut g = s.lock().unwrap();
    let st = g.sess.world.surrender();
    ok(&st)
}

*/

#[derive(Deserialize, Default)]
struct ResetReq {
    #[serde(default)]
    mode: String,
    #[serde(default)]
    blue_ai: String,
    #[serde(default)]
    red_ai: String,
    #[serde(default)]
    units_per_side: i32,
}

async fn post_reset(State(s): State<Shared>, body: Bytes) -> Response {
    let req: ResetReq = decode(&body).unwrap_or_default();
    let mut g = s.lock().unwrap();
    let w = &g.sess.world;
    let mode = GameMode::Eve;
    /* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
    let mode = match req.mode.as_str() {
        "pve" => GameMode::Pve,
        "eve" => GameMode::Eve,
        _ => w.mode,
    };
    */
    let _ = &req.mode;
    let blue = Doctrine::normalize(&req.blue_ai, w.blue_ai);
    let red = Doctrine::normalize(&req.red_ai, w.red_ai);
    let size = if req.units_per_side > 0 { req.units_per_side } else { w.per_side_count() };
    match new_game(mode, blue, red, size) {
        Ok(ng) => {
            *g = ng; // 旧对局的指挥官进程随旧 Session 一起关闭
            let st = g.sess.world.snapshot();
            ok(&st)
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

/* 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
async fn auth_me() -> Response {
    ok(&serde_json::json!({ "user": null }))
}

async fn auth_unsupported() -> Response {
    err(StatusCode::NOT_IMPLEMENTED, "暂未实现账号与战绩存档")
}

async fn history() -> Response {
    ok(&serde_json::json!({ "records": [] }))
}

*/

async fn api_not_found() -> Response {
    err(StatusCode::NOT_FOUND, "未知接口")
}

/// 静态文件（页面入口与脚本）默认要求浏览器每次向服务端确认是否有新版本，
/// 避免前端更新后浏览器仍用缓存里的旧脚本（旧脚本与新接口不兼容时画面会停住不动）。
async fn no_cache_static(mut res: Response) -> Response {
    res.headers_mut().entry(header::CACHE_CONTROL).or_insert(header::HeaderValue::from_static("no-cache"));
    res
}

fn dist_root() -> String {
    if let Ok(p) = std::env::var("P571_DIST") {
        return p;
    }
    for c in ["frontend/dist", "../frontend/dist"] {
        if std::path::Path::new(c).join("index.html").exists() {
            return c.to_string();
        }
    }
    "../frontend/dist".to_string()
}

#[tokio::main]
async fn main() {
    let game = new_game(GameMode::Eve, Doctrine::Spearhead, Doctrine::Dispersed, DEFAULT_UNITS_PER_SIDE).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let world: Shared = Arc::new(Mutex::new(game));
    let dist = dist_root();
    let index = format!("{}/index.html", dist);
    let static_files = ServeDir::new(&dist).not_found_service(ServeFile::new(index));

    let app = Router::new()
        .route("/api/state", get(get_state))
        .route("/api/tick", post(post_tick))
        // 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
        // .route("/api/order", post(post_order))
        .route("/api/ai", post(post_ai))
        // 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
        // .route("/api/surrender", post(post_surrender))
        .route("/api/reset", post(post_reset))
        // 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
        // .route("/api/auth/me", get(auth_me))
        // .route("/api/auth/register", post(auth_unsupported))
        // .route("/api/auth/login", post(auth_unsupported))
        // .route("/api/auth/logout", post(auth_me))
        // .route("/api/matches/history", get(history))
        .route("/api/{*rest}", get(api_not_found).post(api_not_found))
        .fallback_service(static_files)
        .layer(axum::middleware::map_response(no_cache_static))
        .with_state(world);

    let port = std::env::var("P571_PORT").unwrap_or_else(|_| "5711".to_string());
    let addr = format!("127.0.0.1:{port}");
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    println!("Project 571 Tactical Server (Rust): http://{addr}  (static: {dist})");
    axum::serve(listener, app).await.unwrap();
}
