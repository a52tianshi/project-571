//! Project 571 的 Rust 版服务端：接口与 `backend/main.go` 的对局部分一致，
//! 直接复用同一份前端（`frontend/dist`）。账号/SQLite 战绩暂未移植。
//! 默认端口 5711（与 Go 版 5710 并存），可用环境变量 `P571_PORT` 修改。

use axum::{
    body::Bytes,
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use project571_rs::engine::*;
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use tower_http::services::{ServeDir, ServeFile};

type Shared = Arc<Mutex<World>>;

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

async fn get_state(State(s): State<Shared>) -> Response {
    let mut w = s.lock().unwrap();
    let st = w.snapshot();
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
    let mut w = s.lock().unwrap();
    for _ in 0..steps {
        w.advance();
        if w.winner.is_some() {
            break;
        }
    }
    let st = w.snapshot();
    ok(&st)
}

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
    let mut w = s.lock().unwrap();
    match w.issue_order(&ids, Axial { q: req.q, r: req.r }, req.hold) {
        Ok(st) => ok(&st),
        Err(e) => err(StatusCode::BAD_REQUEST, &e),
    }
}

#[derive(Deserialize, Default)]
struct AiReq {
    #[serde(default)]
    blue_ai: String,
    #[serde(default)]
    red_ai: String,
}

async fn post_ai(State(s): State<Shared>, body: Bytes) -> Response {
    let Ok(req) = decode::<AiReq>(&body) else {
        return err(StatusCode::BAD_REQUEST, "请求参数解析失败");
    };
    let mut w = s.lock().unwrap();
    let st = w.set_doctrines(&req.blue_ai, &req.red_ai);
    ok(&st)
}

async fn post_surrender(State(s): State<Shared>) -> Response {
    let mut w = s.lock().unwrap();
    let st = w.surrender();
    ok(&st)
}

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
    let mut w = s.lock().unwrap();
    let mode = match req.mode.as_str() {
        "pve" => GameMode::Pve,
        "eve" => GameMode::Eve,
        _ => w.mode,
    };
    let blue = Doctrine::normalize(&req.blue_ai, w.blue_ai);
    let red = Doctrine::normalize(&req.red_ai, w.red_ai);
    let size = if req.units_per_side > 0 { req.units_per_side } else { w.per_side_count() };
    *w = World::new_scaled(mode, blue, red, size);
    let st = w.snapshot();
    ok(&st)
}

async fn auth_me() -> Response {
    ok(&serde_json::json!({ "user": null }))
}

async fn auth_unsupported() -> Response {
    err(StatusCode::NOT_IMPLEMENTED, "Rust 版暂未实现账号与战绩存档，请使用 Go 版（端口 5710）")
}

async fn history() -> Response {
    ok(&serde_json::json!({ "records": [] }))
}

async fn api_not_found() -> Response {
    err(StatusCode::NOT_FOUND, "未知接口")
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
    let world: Shared = Arc::new(Mutex::new(World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Dispersed)));
    let dist = dist_root();
    let index = format!("{}/index.html", dist);
    let static_files = ServeDir::new(&dist).not_found_service(ServeFile::new(index));

    let app = Router::new()
        .route("/api/state", get(get_state))
        .route("/api/tick", post(post_tick))
        .route("/api/order", post(post_order))
        .route("/api/ai", post(post_ai))
        .route("/api/surrender", post(post_surrender))
        .route("/api/reset", post(post_reset))
        .route("/api/auth/me", get(auth_me))
        .route("/api/auth/register", post(auth_unsupported))
        .route("/api/auth/login", post(auth_unsupported))
        .route("/api/auth/logout", post(auth_me))
        .route("/api/matches/history", get(history))
        .route("/api/{*rest}", get(api_not_found).post(api_not_found))
        .fallback_service(static_files)
        .with_state(world);

    let port = std::env::var("P571_PORT").unwrap_or_else(|_| "5711".to_string());
    let addr = format!("127.0.0.1:{port}");
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    println!("Project 571 Tactical Server (Rust): http://{addr}  (static: {dist})");
    axum::serve(listener, app).await.unwrap();
}
