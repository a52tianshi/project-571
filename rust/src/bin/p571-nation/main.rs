//! 大地图战争（浙江、江西、福建，或者只有浙江；500 米一格）：每个县城开局有一个独立军阀。占城插旗、攒人力和工业，攒够了手动部署新的营。半实时，可暂停、可调速。
//! 用法：cargo run --release --bin p571-nation -- [--as 县名 | --watch | --replay 复盘文件夹] [--ranks 势力/军阀/流派] [--dye 按流派上色] [--report 一开始就打开战报] [--tree 一开始就打开军阀表] [--speed 每秒几回合] [--seed 种子] [--join 服务器地址 --room 暗号] [--at 县名] [--zoom 每格几像素] [--flat 平面图] [--yaw 朝向] [--pitch 俯角] [--shot 文件.ppm 第几秒] [--film 分镜.txt 输出.mp4] [--map 地图文件]
//! 不写 --as 就先在地图上挑一个县。
mod film;
mod saves;
mod relief;

use eframe::egui::{self, epaint::Mesh, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use project571_rs::campaign::{CITY, OUTSIDE, WATER};
use project571_rs::engine::*;
use project571_rs::court::{Job, Task};
use project571_rs::pact::{BREAK_TRUST, MAX_ALLIES, NOTICE_HOURS, PACT_DAYS, RENEW_DAYS};
use project571_rs::grand::{most_subs, MORE_SUBS, men_cap, price, BATTALION, BATTERY, INDUSTRY, LAW, PRIZE_DAYS, TOKEN, CENTER, CORPS_SIZE, COST_IND, COST_MEN, DAY, FLAG_HOURS, HOLD_DAYS, FULL, LAW_DAYS, LEVY, BASE_BATS, MOST_BATS, MAX_LORDS, MORE_SITES, most_sites, MAX_SUBS, MILITIA, militia_size, SUPPLY_RANGE, WIN_DIRECT};
use project571_rs::revolt::LAW_STEP;
use project571_rs::room::{self, Cmd, Dot, LordView, Mail, Shot, Tally};
use project571_rs::nation::{war_name, Nation, WAR_MAPS};
use project571_rs::region::{self, Region};
use project571_rs::tape::Tape;
use project571_rs::terrain::Terrain;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const GOLD: Color32 = Color32::from_rgb(255, 225, 80);

/// 每个势力一个颜色：色相按黄金分割跳，编号挨着的也分得开。
/// 派人时讲好的税率，各县共用一个；默认全归中央。
fn terms(ui: &mut egui::Ui) -> u8 {
    let id = ui.id().with("terms");
    let mut r = ui.data(|d| d.get_temp::<u8>(id)).unwrap_or(FULL);
    ui.label("讲好上缴");
    ui.add(egui::DragValue::new(&mut r).range(1..=FULL).suffix("%")).on_hover_text("派人时定下的税率，他不会因此记仇。100% = 税全归你，算直辖，但他的军饷要你拨");
    ui.data_mut(|d| d.insert_temp(id, r));
    r
}

/// 怨气的颜色：平静、不满、要反。
fn anger(x: f32) -> Color32 {
    if x >= 60.0 { Color32::from_rgb(255, 90, 80) } else if x >= 40.0 { Color32::from_rgb(255, 170, 80) } else { Color32::GRAY }
}

fn power_color(k: u16) -> Color32 {
    let (sat, val) = [(0.72, 0.86), (0.55, 0.74), (0.85, 0.66)][k as usize % 3];
    egui::epaint::Hsva::new((k as f32 * 0.618_034) % 1.0, sat, val, 1.0).into()
}

/// 盾牌图标 = 保安团。`r` 是半高。
fn shield(p: &egui::Painter, c: Pos2, r: f32, fill: Color32, edge: Stroke) {
    let pts = [(-0.85, -0.9), (0.85, -0.9), (0.85, 0.1), (0.5, 0.65), (0.0, 1.0), (-0.5, 0.65), (-0.85, 0.1)];
    p.add(egui::Shape::convex_polygon(pts.iter().map(|&(x, y)| c + Vec2::new(x, y) * r).collect(), fill, edge));
}

/// 第几派 AI 的颜色：彼此分得开，也和地图底色分得开。
fn school_color(n: u8) -> Color32 {
    const C: [(u8, u8, u8); 8] = [(230, 90, 80), (70, 150, 235), (245, 185, 60), (95, 200, 110), (185, 110, 225), (60, 200, 200), (240, 130, 190), (170, 170, 170)];
    let c = C[n as usize % C.len()];
    Color32::from_rgb(c.0, c.1, c.2)
}

/// 记下这一天各军阀的资源份额。
fn keep_past(past: &mut BTreeMap<i32, Vec<f32>>, s: &Shot) {
    if !s.lords.is_empty() {
        past.entry(s.tick / DAY as i32).or_insert_with(|| s.lords.iter().map(|l| l.share).collect());
    }
}

/// 第几天几点。
fn clock(tick: i32) -> String {
    let min = tick as i64 * SECONDS_PER_TICK as i64 / 60 + BATTLE_START_HOUR as i64 * 60;
    format!("第{}天{:02}:{:02}", min / 1440 + 1, min / 60 % 24, min % 60)
}

/// 行距 / 列距。
const ROW: f32 = 0.866_025_4;
/// 底图一块多少像素。
const BLOCK: usize = 256;
/// 拉近到每格多少像素开始画格子、画兵牌。
const HEX_ZOOM: f32 = 10.0;
const CARD_ZOOM: f32 = 9.0;
/// 拉近到这么多才画各营的兵牌。
const COUNTY_ZOOM: f32 = 0.5;

/// 排名按什么看。
#[derive(Clone, Copy, PartialEq)]
enum By {
    Power,
    Lord,
    School,
}

/// 复盘和战报都放在“文稿/p571复盘”。
fn shelf() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into())).join("Documents/p571复盘")
}

fn new_record(map: &Nation, seed: u64) -> std::path::PathBuf {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    shelf().join(format!("{}_种子{seed}_{now}", war_name(map.towns.len())))
}

struct App {
    /// 存档、读档的小窗；这一局存到哪一回合了；要离开这一局，等着确认。
    desk: saves::Desk,
    kept: Option<i32>,
    leaving: Option<saves::Leave>,
    /// 3D：细地形、开着没有、朝向和俯仰（弧度）、这一帧的镜头、各县的颜色。
    land3: Option<Arc<relief::Relief>>,
    deep: bool,
    yaw: f32,
    pitch: f32,
    lens: Option<relief::Lens>,
    dyes: Arc<Vec<[u8; 4]>>,
    /// 白天 1、黑夜 0；慢慢变。
    day: f32,
    format: Option<eframe::wgpu::TextureFormat>,
    /// 拍片：胶片、片里的时刻、各连离自己格子多远。
    reel: Option<film::Film>,
    clock: Option<f32>,
    drift: HashMap<(u16, u16, u8), Vec2>,
    map: Arc<Nation>,
    mail: Arc<Mail>,
    /// 屏幕中心对着哪（列、行 × ROW），每格几像素。
    at: Vec2,
    zoom: f32,
    /// 底图块：(每像素几格的级别, 横, 纵) → 贴图、最近用到的帧。
    blocks: HashMap<(u32, i32, i32), (TextureHandle, u64)>,
    frame: u64,
    picked: Option<(u16, u16, u8)>,
    /// 我是哪个军阀；各军阀的名字和首领（每帧从画面里抄）。
    me: Option<u16>,
    names: Vec<(String, u16)>,
    /// 全程战报：回合、谁、什么事、在哪。`seen` 用来去重。
    diary: Vec<(i32, u16, String, i32, i32)>,
    seen: HashSet<(i32, u16, String)>,
    report: bool,
    /// 军阀表开着没有。
    tree: bool,
    /// 排名开着没有、按什么看、看前几名。
    ranks: bool,
    by: By,
    most: usize,
    /// 每天各军阀的资源份额，画走势、算涨跌用。
    past: BTreeMap<i32, Vec<f32>>,
    /// 势力图按 AI 流派上色。
    dye: bool,
    /// 各县每天产多少工业。
    works: Vec<f64>,
    /// 在放复盘；这一局的复盘存在哪。
    film: bool,
    record: Option<std::path::PathBuf>,
    /// 战报存到哪了。
    saved: Option<String>,
    /// 战报只看征兵。
    only_raise: bool,
    /// 还在挑县；联机时填的服务器和暗号。
    choosing: bool,
    /// 能勾选的地区，勾了没有。
    regions: Vec<(Region, bool)>,
    server: String,
    seed: u64,
    speed: u32,
    error: Option<String>,
    online: bool,
    room: String,
    auto: bool,
    /// 选中的我方各营；正在拉的选框起点。
    chosen: HashSet<u16>,
    boxing: Option<Pos2>,
    /// 点中的县城；部署到哪个军团（None = 新建）。
    site: Option<usize>,
    corps: Option<u16>,
    /// 势力图：每 LAND_STEP 格一个像素，存离得最近的县；归属变了就重新上色。
    near: Vec<u16>,
    edges: HashMap<(i32, i32), Vec<Edge>>,
    /// 正停在“全图”：窗口变大变小时跟着放满；一拖动、一缩放就作罢。
    home: Option<(Vec2, f32)>,
    land: Option<(Vec<u16>, TextureHandle)>,
    shot: Option<(String, f32)>,
    began: Instant,
    ms: f32,
}

/// 一格的底色：按海拔分层设色，西北方向打光。
fn ground_color(t: &Terrain, c: i32, r: i32, step: i32) -> Color32 {
    let k = |c: i32, r: i32| r.clamp(0, t.rows - 1) as usize * t.cols as usize + c.clamp(0, t.cols - 1) as usize;
    let here = k(c, r);
    match t.ground_map()[here] {
        WATER => return Color32::from_rgb(58, 84, 114),
        OUTSIDE => return Color32::from_rgb(40, 43, 41),
        CITY => return Color32::from_rgb(196, 176, 150),
        _ => {}
    }
    let h = t.heights();
    let z = h[here] as f32;
    const STOPS: [(f32, [f32; 3]); 6] = [(0.0, [122.0, 152.0, 96.0]), (20.0, [150.0, 166.0, 106.0]), (60.0, [176.0, 164.0, 114.0]), (120.0, [160.0, 134.0, 96.0]), (200.0, [138.0, 112.0, 88.0]), (254.0, [206.0, 204.0, 206.0])];
    let i = STOPS.iter().rposition(|s| s.0 <= z).unwrap_or(0).min(STOPS.len() - 2);
    let f = (z - STOPS[i].0) / (STOPS[i + 1].0 - STOPS[i].0);
    let slope = (h[k(c - step, r - step)] as f32 - h[k(c + step, r + step)] as f32) / (step as f32).powf(0.6);
    let lit = (1.0 - slope * 0.03).clamp(0.6, 1.3);
    let [x, y, w] = std::array::from_fn(|j| ((STOPS[i].1[j] + (STOPS[i + 1].1[j] - STOPS[i].1[j]) * f) * lit).clamp(0.0, 255.0) as u8);
    Color32::from_rgb(x, y, w)
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, mut o: Opts) -> App {
        fonts(&cc.egui_ctx);
        // 复盘是在哪张图上打的：老复盘没写，看有几个县。给文件夹也行
        let mut tape = o.replay.as_ref().map(|p| {
            let p = std::path::Path::new(p);
            let file = if p.is_dir() { p.join("回放.p571w") } else { p.to_path_buf() };
            Tape::open(&file).unwrap_or_else(|e| {
                eprintln!("读不了 {}：{e}", file.display());
                std::process::exit(1)
            })
        });
        if let Some(s) = tape.as_mut().and_then(|t| t.at(t.span().0).ok()) {
            let old = WAR_MAPS.iter().find(|m| m.1 == s.towns.len()).map(|m| m.2.to_string());
            o.map = Some(s.map.clone()).filter(|m| !m.is_empty()).or(old).unwrap_or(o.map);
        }
        let old = o.load.as_ref().map(|p| {
            let c = project571_rs::save::peek(Path::new(p)).unwrap_or_else(|e| {
                eprintln!("读不了 {p}：{e}");
                std::process::exit(1)
            });
            o.map = c.map;
            std::path::PathBuf::from(p)
        });
        let map = Arc::new(Nation::load_war(&o.map).unwrap_or_else(|e| {
            eprintln!("读不了 {}：{e}\n先运行 scripts/nation/pack.py 生成地图，并在 rust 目录下启动。", o.map);
            std::process::exit(1)
        }));
        let find = |name: &str| map.extra.counties.iter().position(|c| !name.is_empty() && c.0.contains(name));
        let who = o.who.as_ref().map(|n| {
            find(n).unwrap_or_else(|| {
                eprintln!("地图上没有“{n}”这个县");
                std::process::exit(2)
            })
        });
        let (near, edges) = (counties(&map), edges(&map));
        let land3 = cc.wgpu_render_state.is_some().then(|| relief::Relief::of(&map)).flatten().map(Arc::new);
        let deep = land3.is_some() && !o.flat;
        let look = find(&o.at).or(who).map(|i| &map.extra.counties[i]);
        let at = look.map_or(Vec2::new(map.terrain.cols as f32 / 2.0, map.terrain.rows as f32 * ROW / 2.0), |c| Vec2::new(c.1 as f32, c.2 as f32 * ROW));
        let mut past = BTreeMap::new();
        let record = (o.watch && o.replay.is_none()).then(|| new_record(&map, o.seed));
        let mut reel = None;
        let mail = match tape {
            Some(mut tape) => {
                for (t, v) in std::mem::take(&mut tape.shares) {
                    past.entry(t / DAY as i32).or_insert(v);
                }
                if let Some((script, out)) = &o.reel {
                    let file = Path::new(o.replay.as_ref().unwrap());
                    let file = if file.is_dir() { file.join("回放.p571w") } else { file.to_path_buf() };
                    reel = Some(film::Film::new(&map, script, out, project571_rs::chronicle::load(&file).expect("读录像")));
                }
                room::replay(tape, o.speed.max(200), true)
            }
            None => room::solo(&map, None, o.seed, o.speed, o.watch, record.clone()),
        };
        let zoom = if o.zoom > 0.0 { o.zoom } else { 1.0 };
        let home = (o.zoom <= 0.0 && look.is_none()).then_some((at, zoom));
        let regions = region::catalogue().into_iter().map(|r| { let on = map.spec.split('+').any(|x| x == r.id); (r, on) }).collect();
        let mut app = App { desk: saves::Desk::Shut, kept: None, leaving: None, regions, reel, clock: None, drift: HashMap::new(), land3, deep, yaw: o.yaw.to_radians(), pitch: o.pitch.to_radians(), lens: None, dyes: Default::default(), day: 1.0, format: cc.wgpu_render_state.as_ref().map(|r| r.target_format), home, edges, zoom, map, mail, error: None, online: false, room: o.room, at, blocks: HashMap::new(), frame: 0, picked: None, me: None, names: Vec::new(), diary: Vec::new(), seen: HashSet::new(), report: o.report, tree: o.tree, ranks: o.ranks, by: match o.by.as_str() { "军阀" => By::Lord, "流派" => By::School, _ => By::Power }, most: 10, past, dye: o.dye, film: o.replay.is_some(), record, works: Vec::new(), saved: None, only_raise: false, choosing: o.replay.is_none() && !o.watch && who.is_none(), server: o.join.unwrap_or_default(), seed: o.seed, speed: o.speed, auto: false, chosen: HashSet::new(), boxing: None, site: None, corps: Some(0), near, land: None, shot: o.shot, began: Instant::now(), ms: 16.0 };
        if let Some(k) = who {
            app.start(k);
        }
        if let Some(p) = old {
            app.resume(&p);
        }
        app.works = (0..app.map.extra.counties.len()).map(|i| app.industry(i)).collect();
        app
    }

    /// 就当第 `k` 个县的势力：填了服务器就联机，没填就单机。
    fn start(&mut self, k: usize) {
        let (me, addr) = (k as u16, self.server.trim().to_string());
        self.online = !addr.is_empty();
        self.record = (!self.online).then(|| new_record(&self.map, self.seed));
        let mail = if self.online { room::join(&self.map, &addr, self.room.trim(), me) } else { Ok(room::solo(&self.map, Some(me), self.seed, self.speed, false, self.record.clone())) };
        match mail {
            Ok(m) => self.sit(m, Some(me)),
            Err(e) => self.error = Some(format!("进不了 {addr} 的房间“{}”：{e}", self.room)),
        }
    }

    /// 换了一局：坐到 `me` 的位子上，上一局的东西都清掉。
    fn sit(&mut self, mail: Arc<Mail>, me: Option<u16>) {
        if let Some(c) = me.and_then(|k| self.map.extra.counties.get(k as usize)) {
            (self.at, self.zoom) = (Vec2::new(c.1 as f32, c.2 as f32 * ROW), self.zoom.max(2.6));
        } else {
            self.home = Some((self.at, self.zoom));
        }
        (self.mail, self.me, self.choosing, self.error, self.site, self.land) = (mail, me, false, None, None, None);
        (self.film, self.picked, self.auto, self.corps, self.saved, self.kept) = (false, None, false, Some(0), None, None);
        self.chosen.clear();
        self.past.clear();
        self.diary.clear();
        self.seen.clear();
    }

    /// 军阀叫什么；势力用首领的名字。
    fn name(&self, k: u16) -> String {
        self.names.get(k as usize).map_or_else(String::new, |n| n.0.clone())
    }

    /// 军阀 `k` 用他首领的颜色。
    fn color(&self, k: u16) -> Color32 {
        power_color(self.names.get(k as usize).map_or(k, |n| n.1))
    }

    /// 我这边的首领。
    fn side(&self) -> Option<u16> {
        self.me.map(|k| self.names.get(k as usize).map_or(k, |n| n.1))
    }

    fn send(&self, c: Cmd) {
        self.mail.send(c);
    }

    /// 势力范围：县城归谁，整个县（按行政区划）就是谁的颜色。
    fn territory(&mut self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let (dye, side) = (self.dye, self.side());
        // 按流派上色时，颜色号换成流派号（从 `DYED` 起，不和军阀撞）
        const DYED: u16 = project571_rs::grand::MAX_LORDS as u16;
        let mut own: Vec<u16> = s.towns.iter().map(|t| if dye { DYED + self.school_no(s, t.owner) as u16 } else { t.owner }).collect();
        // 深浅：直辖最深，税率越低越浅，没人收税的最浅。分十级，免得老重画
        let n = own.len();
        own.extend(s.towns.iter().map(|t| if !t.taxed { 0 } else if t.lord == t.owner || t.rate == FULL { 10 } else { 1 + t.rate as u16 / 15 }));
        let (w, h) = land_size(&self.map.terrain);
        if self.land.as_ref().is_none_or(|l| l.0 != own) {
            let px = self.near.iter().map(|&i| own[..n].get(i as usize).map_or(Color32::TRANSPARENT, |&k| {
                let deep = own[n + i as usize] as f32 / 10.0;
                if k >= DYED { school_color((k - DYED) as u8).gamma_multiply(0.5) } else { power_color(k).gamma_multiply(0.2 + 0.32 * deep + if side == Some(k) { 0.08 } else { 0.0 }) }
            })).collect();
            let tex = ui.ctx().load_texture("land", egui::ColorImage::new([w, h], px), egui::TextureOptions::NEAREST);
            self.land = Some((own, tex));
        }
        let k = land_step(&self.map.terrain) as f32;
        let to = Rect::from_min_max(self.screen(rect, 0.0, 0.0), self.screen(rect, w as f32 * k, h as f32 * k));
        ui.painter().image(self.land.as_ref().unwrap().1.id(), to, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    }

    /// 边界三档：势力之间最粗，同一势力里各军阀之间细一些，同一个军阀的县界最淡。
    fn borders(&self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let half = rect.size() / 2.0 / self.zoom;
        let (x0, x1) = ((self.at.x - half.x) as i32 / 64 - 1, (self.at.x + half.x) as i32 / 64 + 1);
        let (y0, y1) = (((self.at.y - half.y) / ROW) as i32 / 64 - 1, ((self.at.y + half.y) / ROW) as i32 / 64 + 1);
        let grow = self.zoom.sqrt().clamp(0.45, 2.2);
        let kinds = [(0.7 * grow, Color32::from_black_alpha(70)), (1.5 * grow, Color32::from_rgba_unmultiplied(255, 250, 235, 190)), (3.0 * grow, Color32::from_rgb(28, 24, 22))];
        let lord = |i: u16| s.towns.get(i as usize).map(|t| (t.owner, t.taxed.then_some(t.lord)));
        let mut mesh = [Mesh::default(), Mesh::default(), Mesh::default()];
        let shown: Vec<&Vec<Edge>> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).filter_map(|k| self.edges.get(&k)).collect();
        // 缩得很小时一条边不到一个像素，隔几条画一条；一次最多画十五万条，再多显卡装不下
        let skip = ((0.8 / self.zoom) as usize).max(shown.iter().map(|v| v.len()).sum::<usize>() / 150_000).max(1);
        for v in shown {
            for &(c, r, k, a, b) in v.iter().step_by(skip) {
                let (Some(a), Some(b)) = (lord(a), lord(b)) else { continue };
                let n = if a.0 != b.0 { 2 } else if a.1 != b.1 { 1 } else { 0 };
                let (p, m, w) = (self.center(rect, c as i32, r as i32), &mut mesh[n], kinds[n].0 / 2.0);
                let corner = |k: f32| p + Vec2::angled((k * 60.0 + 30.0).to_radians()) * 0.5774 * self.zoom;
                let (u, v) = (corner(k as f32 - 1.0), corner(k as f32));
                let along = (v - u).normalized() * w * if skip > 1 { 1.0 } else { 0.6 };
                let side = along.rot90().normalized() * w;
                let i = m.vertices.len() as u32;
                for q in [u - along - side, u - along + side, v + along + side, v + along - side] {
                    m.colored_vertex(q, kinds[n].1);
                }
                m.add_triangle(i, i + 1, i + 2);
                m.add_triangle(i, i + 2, i + 3);
            }
        }
        for m in mesh {
            ui.painter().add(m);
        }
    }

    fn base(&mut self, ui: &egui::Ui, rect: Rect) {
        // 每个贴图像素盖 2^level 格
        let level = (1.0 / self.zoom).log2().ceil().clamp(0.0, 6.0) as u32;
        let span = (BLOCK as i32) << level;
        let t = self.map.terrain.clone();
        let half = rect.size() / 2.0 / self.zoom;
        let (x0, x1) = (((self.at.x - half.x) as i32).max(0) / span, ((self.at.x + half.x) as i32).min(t.cols - 1) / span);
        let (y0, y1) = (((self.at.y - half.y) / ROW) as i32, ((self.at.y + half.y) / ROW) as i32);
        let (y0, y1) = (y0.max(0) / span, y1.min(t.rows - 1) / span);
        let mut budget = 24;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let key = (level, x, y);
                if !self.blocks.contains_key(&key) {
                    if budget == 0 {
                        ui.ctx().request_repaint();
                        continue;
                    }
                    budget -= 1;
                    let step = 1 << level;
                    let px = (0..BLOCK * BLOCK)
                        .map(|i| {
                            let (c, r) = (x * span + (i % BLOCK) as i32 * step + step / 2, y * span + (i / BLOCK) as i32 * step + step / 2);
                            if c >= t.cols || r >= t.rows { Color32::from_rgb(40, 43, 41) } else { ground_color(&t, c, r, step) }
                        })
                        .collect();
                    let img = egui::ColorImage::new([BLOCK, BLOCK], px);
                    let tex = ui.ctx().load_texture("base", img, if level == 0 { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR });
                    self.blocks.insert(key, (tex, 0));
                }
                let e = self.blocks.get_mut(&key).unwrap();
                e.1 = self.frame;
                let a = self.screen(rect, (x * span) as f32, (y * span) as f32);
                let b = self.screen(rect, ((x + 1) * span) as f32, ((y + 1) * span) as f32);
                ui.painter().image(self.blocks[&key].0.id(), Rect::from_min_max(a, b), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
        }
        if self.blocks.len() > 400 {
            let old = self.frame.saturating_sub(120);
            self.blocks.retain(|_, b| b.1 >= old);
        }
    }

    /// (列、行) → 屏幕。
    fn screen(&self, rect: Rect, c: f32, r: f32) -> Pos2 {
        if let (Some(l), Some(g)) = (&self.lens, &self.land3) {
            return l.see([c, r * ROW, g.alt(c, r * ROW)]);
        }
        rect.center() + (Vec2::new(c, r * ROW) - self.at) * self.zoom
    }

    /// 屏幕 → 地图上哪（列、行 × ROW）。
    fn ground(&self, rect: Rect, m: Pos2) -> Vec2 {
        match (&self.lens, &self.land3) {
            (Some(l), Some(g)) => l.pick(g, m),
            _ => (m - rect.center()) / self.zoom + self.at,
        }
    }

    /// 势力色、深浅、归谁，交给着色器。
    fn dye_up(&mut self, s: &Shot) {
        let mut v = vec![[0u8; 4]; 2 * relief::DYES];
        for (i, t) in s.towns.iter().enumerate().take(relief::DYES - 1) {
            let c = if self.dye { school_color(self.school_no(s, t.owner)) } else { power_color(t.owner) };
            let deep = if !t.taxed { 0.30 } else if t.lord == t.owner || t.rate == FULL { 0.66 } else { 0.36 + 0.24 * t.rate as f32 / 100.0 };
            v[i + 1] = [c.r(), c.g(), c.b(), (deep * 255.0) as u8];
            let ([a, b], [c, d]) = (t.owner.to_le_bytes(), if t.taxed { t.lord } else { u16::MAX }.to_le_bytes());
            v[relief::DYES + 1 + i] = [a, b, c, d];
        }
        if *self.dyes != v {
            self.dyes = Arc::new(v);
        }
    }

    /// 一格中心在屏幕上的位置。
    fn center(&self, rect: Rect, c: i32, r: i32) -> Pos2 {
        self.screen(rect, c as f32 + 0.5 + 0.5 * (r & 1) as f32, r as f32 + 0.5)
    }

    fn hexes(&self, ui: &egui::Ui, rect: Rect) {
        let t = &self.map.terrain;
        let half = rect.size() / 2.0 / self.zoom;
        let mut mesh = Mesh::default();
        let line = Color32::from_black_alpha(40);
        let corner = |p: Pos2, k: usize, s: f32| p + Vec2::angled((k as f32 * 60.0 + 30.0).to_radians()) * s;
        for r in (((self.at.y - half.y) / ROW) as i32 - 1).max(0)..=(((self.at.y + half.y) / ROW) as i32 + 1).min(t.rows - 1) {
            for c in ((self.at.x - half.x) as i32 - 1).max(0)..=((self.at.x + half.x) as i32 + 1).min(t.cols - 1) {
                let (p, col) = (self.center(rect, c, r), ground_color(t, c, r, 1));
                // 先铺一层格线色，再盖上小一圈的格子
                for (color, s) in [(col.lerp_to_gamma(Color32::BLACK, line.a() as f32 / 255.0), 0.5774), (col, 0.5774 - 0.6 / self.zoom)] {
                    let n = mesh.vertices.len() as u32;
                    for k in 0..6 {
                        mesh.colored_vertex(corner(p, k, s * self.zoom), color);
                    }
                    for k in 1..5 {
                        mesh.add_triangle(n, n + k, n + k + 1);
                    }
                }
            }
        }
        ui.painter().add(mesh);
    }

    fn lines(&self, ui: &egui::Ui, rect: Rect) {
        let view = rect.expand(20.0);
        for (set, color, w) in [(&self.map.extra.rivers, Color32::from_rgb(74, 122, 172), 1.6), (&self.map.extra.rails, Color32::from_rgba_unmultiplied(35, 30, 30, 150), 0.8)] {
            for l in set {
                // 整条线都在画面外的不画；远看时隔几个点取一个
                let skip = ((1.5 / self.zoom / 6.0) as usize).max(1);
                let pts: Vec<Pos2> = l.iter().step_by(skip).chain(l.last()).map(|p| self.screen(rect, p.0, p.1)).collect();
                if Rect::from_points(&pts).intersects(view) {
                    ui.painter().add(egui::Shape::line(pts, Stroke::new(w, color)));
                }
            }
        }
    }

    /// 地图和上面的一切，不含面板。
    fn world(&mut self, ui: &egui::Ui, rect: Rect, s: &Shot, flags: &[(u16, u16, Rect, usize, bool, bool)]) {
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(40, 43, 41));
        if let (Some(lens), Some(land), Some(format)) = (self.lens, self.land3.clone(), self.format) {
            self.dye_up(s);
            let scene = relief::Scene { land, lens, dye: self.dyes.clone(), time: self.clock.unwrap_or_else(|| self.began.elapsed().as_secs_f32()), day: self.day, ppp: ui.ctx().pixels_per_point(), format };
            relief::draw(ui, rect, scene);
        } else {
            if self.zoom >= HEX_ZOOM {
                self.hexes(ui, rect);
            } else {
                self.base(ui, rect);
            }
            self.territory(ui, rect, s);
            self.borders(ui, rect, s);
        }
        self.lines(ui, rect);
        let close = self.zoom >= CARD_ZOOM;
        if close {
            self.cities(ui, rect, s);
        }
        self.units(ui, rect, s);
        if !close {
            self.cities(ui, rect, s);
        }
        self.draw_flags(ui, flags);
    }

    /// 一个连的牌子画在哪、多大：平面图就在格子中间；3D 里立在地上，近大远小。
    fn stand(&self, rect: Rect, d: &Dot) -> (Pos2, f32) {
        let (c, r) = (d.col as i32, d.row as i32);
        let go = self.drift.get(&(d.lord, d.group, d.no)).copied().unwrap_or_default();
        let at = if go == Vec2::ZERO { self.center(rect, c, r) } else { self.screen(rect, c as f32 + 0.5 + 0.5 * (r & 1) as f32 + go.x, r as f32 + 0.5 + go.y / ROW) };
        match (&self.lens, &self.land3) {
            (Some(l), Some(g)) if self.zoom >= CARD_ZOOM => {
                let (x, y) = (c as f32 + 0.5 + 0.5 * (r & 1) as f32 + go.x, (r as f32 + 0.5) * ROW + go.y);
                let z = self.zoom * l.scale([x, y, g.alt(x, y)]).clamp(0.35, 2.2);
                (at - Vec2::new(0.0, z * 0.45), z)
            }
            _ => (at, self.zoom),
        }
    }

    fn units(&self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let view = rect.expand(self.zoom);
        let p = ui.painter();
        let mut mesh = Mesh::default();
        // 3D 里近的压住远的
        let mut dots: Vec<(&Dot, Pos2, f32)> = s.dots.iter().map(|d| { let (at, z) = self.stand(rect, d); (d, at, z) }).collect();
        if self.lens.is_some() && self.zoom >= CARD_ZOOM {
            dots.retain(|d| view.contains(d.1));
            dots.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
        }
        for &(d, at, z) in &dots {
            if !view.contains(at) {
                continue;
            }
            if self.zoom < CARD_ZOOM {
                // 远看：一个连一个小点，叠在一起自然成片
                let size = (self.zoom * 0.9).max(2.2);
                let c = if d.routing { power_color(d.who).gamma_multiply(0.45) } else { power_color(d.who) };
                mesh.add_colored_rect(Rect::from_center_size(at, Vec2::splat(size)), c);
                continue;
            }
            if self.lens.is_some() {
                // 牌子插在一根短杆上，杆脚就是它站的格子
                let foot = at + Vec2::new(0.0, z * 0.45);
                mesh.add_colored_rect(Rect::from_center_size(foot, Vec2::new(z * 0.34, z * 0.12)), Color32::from_black_alpha(90));
                mesh.add_colored_rect(Rect::from_two_pos(at - Vec2::new(z * 0.025, 0.0), foot + Vec2::new(z * 0.025, 0.0)), Color32::from_rgb(70, 56, 44));
            }
            let card = Rect::from_center_size(at, Vec2::new(z * 0.78, z * 0.52));
            let c = if d.routing { Color32::from_rgb(235, 235, 235) } else { power_color(d.who) };
            mesh.add_colored_rect(card.expand(0.06 * z), Color32::from_black_alpha(if d.dug > 0 { 90 + d.dug } else { 60 }));
            if self.map.terrain.ground_map()[d.row as usize * self.map.terrain.cols as usize + d.col as usize] == WATER {
                // 在船上：牌子下面垫一条船
                mesh.add_colored_rect(Rect::from_center_size(card.center_bottom() + Vec2::new(0.0, z * 0.05), Vec2::new(z * 0.95, z * 0.14)), Color32::from_rgb(120, 82, 50));
            }
            mesh.add_colored_rect(card, c);
            if z >= HEX_ZOOM {
                // 兵力（绿）和组织度（黄）
                for (k, (v, bar)) in [(d.strength, Color32::from_rgb(110, 225, 110)), (d.org, Color32::from_rgb(245, 205, 70))].into_iter().enumerate() {
                    let y = card.bottom() - z * (0.16 - 0.08 * k as f32);
                    mesh.add_colored_rect(Rect::from_min_size(Pos2::new(card.left(), y), Vec2::new(card.width() * v as f32 / 100.0, z * 0.06)), bar);
                }
            }
        }
        p.add(mesh);
        // 保安团：牌子上画一面盾
        for &(_, at, z) in dots.iter().filter(|d| self.zoom >= CARD_ZOOM && d.0.group >= MILITIA) {
            if view.contains(at) {
                shield(p, at - Vec2::new(0.0, z * 0.05), z * 0.17, Color32::WHITE, Stroke::new(1.0, Color32::from_black_alpha(120)));
            }
        }
        if self.zoom >= 16.0 {
            for &(d, at, z) in dots.iter().filter(|d| d.0.group < MILITIA) {
                if view.contains(at) {
                    let c = if d.routing { power_color(d.who) } else { Color32::WHITE };
                    let up = Vec2::new(0.0, -0.06 * z);
                    if d.gun {
                        p.circle_filled(at + up, z * 0.09, c);
                    } else {
                        let (w, h) = (z * 0.16, z * 0.09);
                        p.line_segment([at + up + Vec2::new(-w, -h), at + up + Vec2::new(w, h)], Stroke::new(z * 0.035, c));
                        p.line_segment([at + up + Vec2::new(-w, h), at + up + Vec2::new(w, -h)], Stroke::new(z * 0.035, c));
                    }
                }
            }
        }
        let mut sparks = Mesh::default();
        for &(c, r) in &s.fights {
            let at = self.center(rect, c as i32, r as i32);
            if view.contains(at) {
                if self.zoom < CARD_ZOOM {
                    sparks.add_colored_rect(Rect::from_center_size(at, Vec2::splat((self.zoom * 1.5).max(2.2))), Color32::from_rgb(255, 225, 110));
                } else {
                    p.circle_stroke(at, self.zoom * 0.48, Stroke::new((self.zoom * 0.06).max(1.0), Color32::from_rgb(255, 215, 90)));
                }
            }
        }
        p.add(sparks);
    }

    /// 离鼠标最近的县城（14 像素以内）。
    fn town_at(&self, rect: Rect, m: Pos2) -> Option<usize> {
        let d = self.map.extra.counties.iter().enumerate().map(|(i, p)| (self.center(rect, p.1, p.2).distance(m), i));
        d.filter(|d| d.0 < 14.0).min_by(|a, b| a.0.total_cmp(&b.0)).map(|d| d.1)
    }

    /// 圆 = 县城，大小看人口，颜色看归谁；下面的小条：自己的城是攒了多少人力，正在被插旗的城是插了几成。
    /// 名字太挤就先写大的。
    fn cities(&self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let p = ui.painter();
        let towns = &self.map.extra.counties;
        let mut order: Vec<usize> = (0..towns.len()).filter(|&i| rect.expand(40.0).contains(self.center(rect, towns[i].1, towns[i].2))).collect();
        order.sort_by(|&a, &b| towns[b].3.total_cmp(&towns[a].3));
        let mut used: Vec<Rect> = Vec::new();
        // 全国图上县城挤成一团：大的先画，挤不下的只点个小点
        let (crowd, mut taken) = (self.zoom < 0.5, HashSet::new());
        let grow = (self.zoom * 1.5).clamp(0.7, 1.6);
        for i in order {
            let (t, c) = (&s.towns[i], &towns[i]);
            let at = self.center(rect, c.1, c.2);
            let size = ((c.3 as f32).sqrt() * 0.42 * grow).clamp(3.0, 10.0);
            let edge = if self.site == Some(i) { Stroke::new(3.0, GOLD) } else { Stroke::new(1.2, Color32::WHITE) };
            if crowd && self.site != Some(i) && self.side() != Some(t.owner) {
                let cell = ((at.x / 15.0) as i32, (at.y / 15.0) as i32);
                if (-1..=1).any(|x| (-1..=1).any(|y| taken.contains(&(cell.0 + x, cell.1 + y)))) {
                    p.circle_filled(at, 1.6, power_color(t.owner));
                    continue;
                }
                taken.insert(cell);
            }
            p.circle(at, size, power_color(t.owner), edge);
            let bar = |y: f32, full: f32, color: Color32| {
                let b = Rect::from_min_size(at + Vec2::new(-11.0, size + y), Vec2::new(22.0, 4.0));
                p.rect_filled(b, 0.0, Color32::from_black_alpha(190));
                p.rect_filled(Rect::from_min_size(b.min, Vec2::new(22.0 * full.clamp(0.0, 1.0), 4.0)), 0.0, color);
            };
            if self.side() == Some(t.owner) {
                let full = t.pool / men_cap(c.3) as f32;
                bar(3.0, full, if full > 0.99 { Color32::from_rgb(255, 190, 60) } else { Color32::from_rgb(120, 230, 120) });
            }
            if !t.taxed {
                // 占着却收不到税：县城里画个叉
                let d = size * 0.55;
                for k in [-1.0, 1.0] {
                    p.line_segment([at + Vec2::new(-d, -d * k), at + Vec2::new(d, d * k)], Stroke::new(1.8, Color32::WHITE));
                }
            }
            if let Some((who, full)) = t.flag {
                bar(8.0, full, power_color(who));
                let pole = at + Vec2::new(size * 0.6, -size);
                p.line_segment([pole, pole - Vec2::new(0.0, 16.0)], Stroke::new(1.6, Color32::WHITE));
                p.rect(Rect::from_min_size(pole - Vec2::new(0.0, 16.0), Vec2::new(13.0, 8.0)), 0.0, power_color(who), Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Outside);
            }
            let label = if self.zoom >= 1.6 { format!("{} {:.0}万", c.0, c.3) } else { c.0.clone() };
            let g = p.layout_no_wrap(label, FontId::proportional(13.0), Color32::WHITE);
            let spot = if self.lens.is_some() && self.zoom >= CARD_ZOOM {
                // 城里站满了部队，名字挑高
                let top = at - Vec2::new(0.0, self.zoom * 3.4);
                p.line_segment([at, top], Stroke::new(1.5, Color32::from_white_alpha(170)));
                Rect::from_center_size(top - Vec2::new(0.0, g.size().y / 2.0), g.size())
            } else {
                Rect::from_min_size(at + Vec2::new(size + 4.0, -g.size().y / 2.0), g.size())
            };
            if used.iter().all(|u| !u.intersects(spot)) {
                p.galley_with_override_text_color(spot.min + Vec2::splat(1.0), g.clone(), Color32::from_black_alpha(210));
                p.galley(spot.min, g, Color32::WHITE);
                used.push(spot.expand(2.0));
            }
        }
        // 点中的县：描出控制区，要把里面别家的部队都清掉才能插旗
        if let Some(i) = self.site {
            let zone: HashSet<Axial> = self.map.zone(i, CENTER).into_iter().collect();
            let z = self.zoom;
            let mut mesh = Mesh::default();
            for &a in &zone {
                if a.neighbors().iter().all(|n| zone.contains(n)) && z < 6.0 {
                    continue;
                }
                let (c, r) = axial_to_offset(a);
                mesh.add_colored_rect(Rect::from_center_size(self.center(rect, c, r), Vec2::new(z, z * ROW)), GOLD.gamma_multiply(if z < 6.0 { 0.75 } else { 0.18 }));
            }
            p.add(mesh);
        }
        // 部署范围：点中自己的县时，画出能抽人力的一圈
        if let Some(c) = self.site.filter(|&i| self.me == Some(s.towns[i].recruiter)).map(|i| &towns[i]) {
            let (x, y) = (c.1 as f32 + 0.5 + 0.5 * (c.2 & 1) as f32, c.2 as f32 + 0.5);
            let ring: Vec<Pos2> = (0..=96).map(|i| { let a = i as f32 * std::f32::consts::TAU / 96.0; self.screen(rect, x + LEVY as f32 * a.cos(), y + LEVY as f32 * a.sin() / ROW) }).collect();
            p.add(egui::Shape::line(ring, Stroke::new(1.5, GOLD.gamma_multiply(0.6))));
        }
    }

    /// 在第 `i` 个县部署能用上的人力。
    fn men_near(&self, s: &Shot, i: usize) -> f32 {
        let at = |i: usize| self.map.towns[i][0];
        (0..s.towns.len()).filter(|&k| s.towns[k].owner == s.towns[i].owner && hex_distance(at(k), at(i)) <= LEVY).map(|k| s.towns[k].pool).sum()
    }

    /// 中等远近：每个营一块小兵牌，挤在一起就往下错开。返回 (营, 势力, 位置, 连数, 是不是大半在溃退, 是不是我的嫡系)。
    fn flags(&self, rect: Rect, s: &Shot) -> Vec<(u16, u16, Rect, usize, bool, bool)> {
        if !(COUNTY_ZOOM..CARD_ZOOM).contains(&self.zoom) {
            return Vec::new();
        }
        let mut sum: std::collections::BTreeMap<(u16, u16), (Vec2, usize, usize, bool)> = Default::default();
        for d in s.dots.iter().filter(|d| d.group < MILITIA || self.zoom >= 2.4) {
            let e = sum.entry((d.who, d.group)).or_default();
            *e = (e.0 + self.stand(rect, d).0.to_vec2(), e.1 + 1, e.2 + d.routing as usize, self.mine(d));
        }
        let mut used: HashMap<(i32, i32), Vec<Rect>> = HashMap::new();
        let mut out = Vec::new();
        for ((who, b), (at, n, rout, mine)) in sum {
            let mut r = Rect::from_center_size((at / n as f32).to_pos2() + Vec2::new(-15.0, -12.0), Vec2::new(18.0, 12.0));
            if !rect.expand(30.0).contains(r.center()) {
                continue;
            }
            let cell = |r: &Rect| ((r.center().x / 40.0) as i32, (r.center().y / 40.0) as i32);
            for _ in 0..6 {
                let (x, y) = cell(&r);
                if (-1..=1).flat_map(|a| (-1..=1).map(move |b| (x + a, y + b))).filter_map(|k| used.get(&k)).flatten().any(|u| u.shrink(3.0).intersects(r)) {
                    r = r.translate(Vec2::new(4.0, -9.0));
                }
            }
            used.entry(cell(&r)).or_default().push(r);
            out.push((b, who, r, n, rout * 2 > n, mine));
        }
        out
    }

    /// 是不是我的嫡系（只有嫡系听我指挥）。
    fn mine(&self, d: &Dot) -> bool {
        d.group < MILITIA && self.me == Some(d.lord)
    }

    fn draw_flags(&self, ui: &egui::Ui, flags: &[(u16, u16, Rect, usize, bool, bool)]) {
        let p = ui.painter();
        for &(b, who, r, n, rout, mine) in flags {
            let side = power_color(who);
            let (fill, ink) = if rout { (Color32::from_gray(235), side) } else { (side, Color32::WHITE) };
            let edge = if mine && self.chosen.contains(&b) { Stroke::new(2.0, GOLD) } else if mine { Stroke::new(1.4, Color32::WHITE) } else { Stroke::new(1.0, Color32::BLACK) };
            if b >= MILITIA {
                shield(p, r.center(), r.height() * 0.72, fill, edge);
                p.text(r.center() - Vec2::new(0.0, 1.0), Align2::CENTER_CENTER, n, FontId::proportional(9.0), ink);
                continue;
            }
            p.rect(r, 0.0, fill, edge, egui::StrokeKind::Outside);
            p.text(r.center(), Align2::CENTER_CENTER, n, FontId::proportional(10.0), ink);
        }
    }

    /// 选中的营：描边、目标线。
    fn selection(&self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let (p, gold) = (ui.painter(), GOLD);
        let mut mid: HashMap<u16, (Vec2, f32)> = HashMap::new();
        for d in s.dots.iter().filter(|d| self.chosen.contains(&d.group)) {
            let (at, z) = self.stand(rect, d);
            if self.zoom >= CARD_ZOOM {
                p.rect_stroke(Rect::from_center_size(at, Vec2::new(0.9, 0.66) * z.max(4.0)), 0.0, Stroke::new(1.4, gold), egui::StrokeKind::Outside);
            }
            let e = mid.entry(d.group).or_default();
            *e = (e.0 + at.to_vec2(), e.1 + 1.0);
        }
        for (b, c, r) in &s.books.goals {
            if let Some((sum, n)) = mid.get(b) {
                let to = self.center(rect, *c, *r);
                p.line_segment([(*sum / *n).to_pos2(), to], Stroke::new(1.4, gold.gamma_multiply(0.7)));
                p.circle_stroke(to, 6.0, Stroke::new(1.6, gold));
            }
        }
        if let (Some(a), Some(b)) = (self.boxing, ui.input(|i| i.pointer.hover_pos())) {
            p.rect(Rect::from_two_pos(a, b), 0.0, gold.gamma_multiply(0.15), Stroke::new(1.0, gold), egui::StrokeKind::Inside);
        }
    }

    fn panel(&mut self, ui: &mut egui::Ui, s: &Shot) {
        let area = egui::Area::new(egui::Id::unique("top")).fixed_pos(Pos2::new(12.0, 12.0));
        area.show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let on = s.playing;
                    if ui.button(if on { "暂停" } else { "播放" }).clicked() {
                        self.send(Cmd::Play(!on));
                    }
                    for v in if self.film { vec![5, 30, 100, 200, 800, 3200] } else { vec![2, 5, 10, 60] } {
                        if ui.selectable_label(s.speed == v, if v == 60 { "最快".into() } else if self.film && v >= 100 { format!("{:.1} 天/秒", v as f64 / DAY) } else { format!("{v} 回合/秒") }).clicked() {
                            self.send(Cmd::Speed(v));
                        }
                    }
                    ui.strong(clock(s.tick));
                    ui.label(if is_night(s.tick) { "夜" } else { "昼" });
                    ui.weak(format!("一回合 {:.0} 毫秒 · 画面 {:.0} 帧", s.engine_ms, 1000.0 / self.ms.max(0.1)));
                    if !self.choosing && ui.selectable_label(self.report, "战报").clicked() {
                        self.report = !self.report;
                    }
                    if !self.choosing && ui.selectable_label(self.tree, "军阀").clicked() {
                        self.tree = !self.tree;
                    }
                    if !self.choosing && ui.selectable_label(self.ranks, "排名").clicked() {
                        self.ranks = !self.ranks;
                    }
                    if self.land3.is_some() && ui.selectable_label(self.deep, "3D").on_hover_text("V 切换；右键拖动或 Q、E 转向，R 转回来").clicked() {
                        self.deep = !self.deep;
                    }
                    ui.separator();
                    self.desk_buttons(ui, s);
                    if ui.small_button("全图").clicked() {
                        self.home = Some((self.at, self.zoom));
                    }
                });
                if self.choosing {
                    return self.choose(ui, s);
                }
                if let Some((a, b)) = s.span {
                    let mut t = s.tick;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().slider_width = 640.0;
                        ui.label("复盘");
                        if ui.add(egui::Slider::new(&mut t, a..=b).show_value(false)).changed() {
                            self.send(Cmd::Seek(t));
                        }
                        ui.weak(format!("第 {:.1} / {:.1} 天", s.tick as f64 / DAY + 1.0, b as f64 / DAY + 1.0));
                    });
                }
                // 前几名各占多少资源，竖线是胜利线
                let mut top: Vec<usize> = (0..s.lords.len()).filter(|&k| s.lords[k].share > 0.0).collect();
                top.sort_by(|&a, &b| s.lords[b].share.total_cmp(&s.lords[a].share).then(a.cmp(&b)));
                let (bar, _) = ui.allocate_exact_size(Vec2::new(760.0, 16.0), Sense::hover());
                let mut x = bar.left();
                for &k in &top {
                    let w = bar.width() * s.lords[k].share;
                    // 深色是直辖，浅色是名义归顺
                    let deep = bar.width() * s.lords[k].direct;
                    ui.painter().rect_filled(Rect::from_min_size(Pos2::new(x, bar.top()), Vec2::new(w, 16.0)), 0.0, power_color(k as u16).lerp_to_gamma(Color32::from_gray(30), 0.6));
                    ui.painter().rect_filled(Rect::from_min_size(Pos2::new(x, bar.top()), Vec2::new(deep, 16.0)), 0.0, power_color(k as u16));
                    if w > 170.0 {
                        ui.painter().text(Pos2::new(x + w / 2.0, bar.center().y), Align2::CENTER_CENTER, format!("{} 直辖 {:.0}% / {:.0}%", self.name(k as u16), s.lords[k].direct * 100.0, s.lords[k].share * 100.0), FontId::proportional(12.0), Color32::WHITE);
                    }
                    x += w;
                }
                ui.painter().vline(bar.left() + bar.width() * WIN_DIRECT as f32, bar.y_range(), Stroke::new(2.0, Color32::WHITE));
                ui.horizontal(|ui| {
                    ui.label(format!("还剩 {} 家，首领直辖（深色）超过 {:.0}% 就赢，名义归顺（浅色）不算。", s.lords.iter().filter(|l| !l.out && l.up.is_none()).count(), WIN_DIRECT * 100.0));
                    for &k in top.iter().take(4) {
                        ui.colored_label(power_color(k as u16), format!("{} 直辖 {:.0}% / {:.0}%", self.name(k as u16), s.lords[k].direct * 100.0, s.lords[k].share * 100.0));
                    }
                });
                if let Some(k) = self.me {
                    let (b, l) = (&s.books, &s.lords[k as usize]);
                    let Tally { bats, raised, lost, .. } = l.tally.unwrap_or_default();
                    let boss = l.up.map_or("首领".into(), |u| format!("上级是{}", self.name(u)));
                    ui.colored_label(GOLD, format!("{}（你，{boss}）：直辖 {:.1}% / 势力 {:.1}% · 直接收税 {} / {} 县 · 下属军阀 {} / {MAX_SUBS} · 嫡系 {bats} / {} 营 {} 连（征过 {raised} 营，损失 {lost} 连）", l.name, s.lords[l.head as usize].direct * 100.0, s.lords[l.head as usize].share * 100.0, l.holds, most_sites(s.tick), s.lords.iter().filter(|x| x.up == Some(k)).count(), b.quota, b.units));
                    if let Some(t) = &l.tally {
                        ui.colored_label(GOLD, Self::force(t));
                    }
                    ui.colored_label(GOLD, format!("金库：工业 {:.0}（够 {:.0} 个营），每天零点结税，约 +{:.0}{}", b.industry, (b.industry / COST_IND).floor(), b.income[0], if b.income[1] > 0.0 { format!("，另上缴 {:.0}", b.income[1]) } else { String::new() }));
                    ui.weak(format!("昨天补给花了 {:.0} 工业。嫡系离自己这边的县城 {} 公里以内才有补给；补给不到一半，攻击就打折。", b.fed, SUPPLY_RANGE / 2));
                    let idle = s.towns.iter().filter(|t| Some(t.owner) == self.me && !t.taxed).count();
                    if idle > 0 {
                        ui.colored_label(Color32::from_rgb(255, 150, 90), format!("有 {idle} 个县占着却收不到税（县城上打叉）：点开它，{}", "派人去收"));
                    }
                    if l.out {
                        ui.colored_label(Color32::from_rgb(255, 120, 90), "你没兵也没县，已经下野。");
                    }
                }
                if self.online {
                    let others: Vec<String> = s.lords.iter().enumerate().filter(|(k, _)| self.me != Some(*k as u16)).filter_map(|(k, p)| p.player.map(|on| format!("{}{}", self.name(k as u16), if on { "" } else { "（掉线）" }))).collect();
                    let who = if others.is_empty() { "还没有别的玩家，让朋友填同样的服务器和暗号、另选一个县".into() } else { format!("其他玩家：{}", others.join("、")) };
                    ui.colored_label(Color32::from_rgb(150, 215, 255), format!("联机房间“{}”。{who}", self.room));
                }
                if !s.over.is_empty() {
                    ui.strong(&s.over);
                }
                self.inbox(ui, s);
                if self.me.is_some() {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut self.auto, "闲着的营交给参谋自动指挥").changed() {
                            self.send(Cmd::Auto(self.auto));
                        }
                        let mut fill = s.books.refill;
                        if ui.checkbox(&mut fill, "嫡系自动补充").on_hover_text("在自己这边的县里、附近没有敌军时，每 6 小时补满一个残连或重建一个连").changed() {
                            self.send(Cmd::Refill(fill));
                        }
                        let b: Vec<u16> = self.chosen.iter().copied().collect();
                        if !b.is_empty() {
                            ui.strong(format!("选中 {} 个营", b.len()));
                            if ui.button("固守 (H)").clicked() {
                                self.send(Cmd::Halt(b.clone()));
                            }
                            if ui.button("交回参谋 (Y)").clicked() {
                                self.send(Cmd::Release(b));
                            }
                        }
                        ui.weak(&s.note);
                    });
                    ui.weak("只能指挥自己的嫡系（白框的兵牌），下属军阀自己打。左键点选一个营（牌上是剩几个连；⌘/Ctrl 加选），Shift+左键拖动框选，右键派去目标，点自己的县可以部署；派到县城的营会自己清城；去海岛会自己装船；左键拖动平移，滚轮缩放，空格暂停。");
                } else {
                    if let Some(p) = self.record.as_ref().and_then(|p| p.file_name()) {
                        ui.weak(format!("复盘自动存在 文稿/p571复盘/{}", p.to_string_lossy()));
                    }
                    ui.weak("观战。左键拖动平移，滚轮缩放，空格暂停，点县城或兵牌看详情。");
                }
                for (t, who, what, c, r) in s.news.iter().take(6) {
                    let line = egui::RichText::new(format!("{} {}{what}", clock(*t), self.name(*who))).color(self.color(*who)).small();
                    if ui.add(egui::Label::new(line).sense(Sense::click())).clicked() {
                        self.at = Vec2::new(*c as f32, *r as f32 * ROW);
                        self.zoom = self.zoom.max(4.0);
                    }
                }
                if self.me.is_some() && !s.books.corps.is_empty() {
                    // 团：点一下选中整个团
                    ui.horizontal_wrapped(|ui| {
                        ui.set_max_width(760.0);
                        for (c, name) in s.books.corps.iter().enumerate() {
                            let b: HashSet<u16> = s.books.corps_of.iter().filter(|(_, x)| **x == c as u16).map(|(&b, _)| b).collect();
                            if ui.selectable_label(!b.is_empty() && b.is_subset(&self.chosen), format!("{name} {}/{CORPS_SIZE} 营", b.len())).clicked() {
                                self.chosen = b;
                                self.corps = Some(c as u16);
                            }
                        }
                    });
                }
                if let Some(i) = self.site {
                    let (c, t) = (&self.map.extra.counties[i], &s.towns[i]);
                    let (mine, ours) = (self.me == Some(t.recruiter), self.side() == Some(t.owner));
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong(format!("{}（{}）", c.0, c.4));
                        ui.colored_label(power_color(t.owner), format!("归{}", self.name(t.owner)));
                    });
                    ui.label(format!("每天产人力 {:.0}、工业 {:.0}；城区 {} 格（金框是控制区）", c.3, self.industry(i), self.map.towns[i].len()));
                    let guards = s.dots.iter().filter(|d| d.group == MILITIA + i as u16).count();
                    self.taxes(ui, s, i);
                    self.dealings(ui, s, i);
                    if ours || self.me.is_none() {
                        ui.label(format!("保安团 {guards} / {} 个连，只守本县；不满编时先分走本县一半人力来补", militia_size(c.3)));
                    } else {
                        ui.label(format!("保安团满编 {} 个连，看得见 {guards} 个", militia_size(c.3)));
                    }
                    if t.contested {
                        ui.colored_label(Color32::from_rgb(255, 150, 90), "控制区里不止一家，清干净才能插旗");
                    }
                    if let Some((who, full)) = t.flag {
                        ui.add(egui::ProgressBar::new(full).desired_width(300.0).fill(power_color(who)).text(format!("{}正在插旗 {:.0}%（满 {FLAG_HOURS} 小时易手）", self.name(who), full * 100.0)));
                    }
                    if ours {
                        let cap = men_cap(c.3) as f32;
                        if !mine {
                            ui.weak(format!("这里由{}征兵", self.name(t.recruiter)));
                        }
                        ui.add(egui::ProgressBar::new(t.pool / cap).desired_width(300.0).text(format!("本县人力 {:.0} / {cap:.0}", t.pool)));
                        if !mine {
                            return;
                        }
                        let (near, have) = (self.men_near(s, i), s.books.industry);
                        ui.add(egui::ProgressBar::new((near / COST_MEN as f32).min(1.0)).desired_width(300.0).text(format!("附近 {} 公里人力 {near:.0} / {COST_MEN:.0}", LEVY / 2)));
                        ui.add(egui::ProgressBar::new((have / COST_IND).min(1.0) as f32).desired_width(300.0).text(format!("你的金库：工业 {have:.0} / {COST_IND:.0}")));
                        ui.horizontal(|ui| {
                            let name = self.corps.and_then(|c| s.books.corps.get(c as usize)).cloned().unwrap_or_else(|| "新建一个团".into());
                            egui::ComboBox::from_id_salt("corps").selected_text(name).show_ui(ui, |ui| {
                                for (c, name) in s.books.corps.iter().enumerate() {
                                    ui.selectable_value(&mut self.corps, Some(c as u16), name);
                                }
                                if s.books.corps.len() < s.books.quota.div_ceil(CORPS_SIZE) {
                                    ui.selectable_value(&mut self.corps, None, "新建一个团");
                                }
                            });
                            let ready = near as f64 >= COST_MEN && have >= COST_IND;
                            if ui.add_enabled(ready, egui::Button::new(format!("部署一个营（{BATTALION} 个连）"))).clicked() {
                                self.send(Cmd::Deploy(i, self.corps));
                            }
                            let [men, ind] = price(BATTERY);
                            if ui.add_enabled(near as f64 >= men && have >= ind, egui::Button::new(format!("部署炮营（{BATTERY} 个炮兵连）"))).on_hover_text(format!("用 {men:.0} 人力、{ind:.0} 工业：省人力，费工业")).clicked() {
                                self.send(Cmd::Battery(i, self.corps));
                            }
                        });
                    }
                }
                if let Some(d) = self.picked.and_then(|(who, g, k)| s.dots.iter().find(|d| d.who == who && d.group == g && d.no == k)) {
                    ui.separator();
                    ui.colored_label(power_color(d.who), if d.group >= MILITIA { format!("{}保安团{}连（归{}，不能调走）", self.map.extra.counties[(d.group - MILITIA) as usize].0, d.no + 1, self.name(d.who)) } else { format!("{}{}营{}连（{}）", self.name(d.lord), d.nth, d.no + 1, if d.gun { "炮兵" } else { "步兵" }) });
                    ui.label(format!("兵力 {}% · 组织度 {}% · {} · 战壕 {}% · {}", d.strength, d.org, if d.supply > 100 { "补给看不出".into() } else { format!("补给 {}%", d.supply) }, d.dug, if d.routing { "溃退中" } else if self.map.terrain.ground(offset_to_axial(d.col as i32, d.row as i32)) == WATER { "在船上，不能攻击" } else if d.marching { "行军中" } else { "停着" }));
                }
            });
        });
    }

    /// `x` 是不是 `k` 本人或他手下的。
    fn beneath(s: &Shot, x: u16, k: u16) -> bool {
        std::iter::successors(Some(x), |&y| s.lords[y as usize].up).take(MAX_LORDS).any(|y| y == k)
    }

    /// `k` 现在最多能带几个直属下属。
    fn most(s: &Shot, k: u16) -> usize {
        most_subs(s.towns.iter().filter(|t| t.taxed && Self::beneath(s, t.lord, k)).count())
    }

    /// `k` 还能不能再带一个直属下属。
    fn room(s: &Shot, k: u16) -> bool {
        s.lords.iter().filter(|l| l.up == Some(k)).count() < Self::most(s, k)
    }

    /// 和这个县的人打交道：劝独立的归顺；派下属来打、来守；给这里的下属拨钱拨兵。
    fn dealings(&self, ui: &mut egui::Ui, s: &Shot, i: usize) {
        let Some(me) = self.me else { return };
        let (t, b) = (&s.towns[i], &s.books);
        let head = s.lords[me as usize].head;
        if t.owner != head && me == head {
            self.treaty(ui, s, t.owner);
        }
        if t.owner != head {
            // 来了挂在谁名下：自己，或者手下有空位的
            let id = egui::Id::new("under");
            let mut under: Option<u16> = ui.data(|d| d.get_temp(id)).flatten();
            under = under.filter(|&u| Self::beneath(s, u, me) && Self::room(s, u));
            ui.horizontal(|ui| {
                ui.label(format!("劝{}归顺（上缴 {TOKEN}%）", s.lords[t.owner as usize].name));
                ui.menu_button(format!("挂在{}名下", under.map_or("自己（满了自动挑）", |u| s.lords[u as usize].name.as_str())), |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        if ui.button("自己（满了自动挑）").clicked() {
                            under = None;
                            ui.close();
                        }
                        for k in (0..s.lords.len() as u16).filter(|&k| k != me && !s.lords[k as usize].out && Self::beneath(s, k, me) && Self::room(s, k)) {
                            if ui.button(&s.lords[k as usize].name).clicked() {
                                under = Some(k);
                                ui.close();
                            }
                        }
                    });
                });
                if b.offers.iter().any(|o| o.from != o.to && s.lords[o.from as usize].head == head && o.to == t.owner) {
                    ui.weak("已经派人去了，等他答复");
                } else if let Some((_, d)) = b.snubs.iter().find(|x| x.0 == t.owner) {
                    ui.weak(format!("刚被回绝，{d} 天后再谈"));
                } else {
                    for n in 0..3 {
                        let gift = n as f64 * COST_IND;
                        if ui.add_enabled(b.industry >= gift, egui::Button::new(if n == 0 { "空口劝".into() } else { format!("送 {gift:.0} 工业") })).clicked() {
                            self.send(Cmd::Woo(t.owner, gift, under));
                        }
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(id, under));
        }
        let him = &s.lords[t.lord as usize];
        if t.owner != head && s.lords[me as usize].up.is_none() && t.taxed && him.up.is_some() {
            ui.horizontal(|ui| {
                ui.label(format!("策反{}（税率 {}%，投过来只收 {TOKEN}%）", him.name, t.rate));
                if b.offers.iter().any(|o| o.from != o.to && s.lords[o.from as usize].head == head && o.to == t.lord) {
                    ui.weak("已经派人去了，等他答复");
                } else if let Some((_, d)) = b.snubs.iter().find(|x| x.0 == t.lord) {
                    ui.weak(format!("刚被回绝，{d} 天后再谈"));
                } else if him.loyal > 0 {
                    ui.weak(format!("他刚换过旗，{} 天后再谈", him.loyal));
                } else {
                    for n in 0..3 {
                        let gift = n as f64 * COST_IND;
                        if ui.add_enabled(b.industry >= gift, egui::Button::new(if n == 0 { "空口劝".into() } else { format!("送 {gift:.0} 工业") })).clicked() {
                            self.send(Cmd::Woo(t.lord, gift, None));
                        }
                    }
                }
            });
        }
        // 首领改隶：把这个县的收税人调到自己直属，或者调给别人
        if me == head && t.taxed && t.lord != me && him.head == me {
            ui.horizontal(|ui| {
                let wait = s.books.fixed.iter().find(|x| x.0 == t.lord).map_or(0, |x| x.1);
                ui.label(format!("{}现在归{}管", him.name, him.up.map_or("", |u| s.lords[u as usize].name.as_str())));
                if wait > 0 {
                    ui.weak(format!("刚调过，{wait} 天后才能再调"));
                    return;
                }
                if him.up != Some(me) && ui.add_enabled(Self::room(s, me), egui::Button::new("调到我直属")).on_hover_text("他消气 10，原上级怨气 +15；你自己要有空位").clicked() {
                    self.send(Cmd::Shift(t.lord, me));
                }
                ui.menu_button("调给别人", |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for k in (0..s.lords.len() as u16).filter(|&k| k != me && him.up != Some(k) && !s.lords[k as usize].out && s.lords[k as usize].head == me && !Self::beneath(s, k, t.lord) && Self::room(s, k)) {
                            if ui.button(&s.lords[k as usize].name).on_hover_text("他怨气 +10，原上级怨气 +15").clicked() {
                                self.send(Cmd::Shift(t.lord, k));
                                ui.close();
                            }
                        }
                    });
                });
            });
        }
        let subs: Vec<u16> = (0..s.lords.len() as u16).filter(|&k| s.lords[k as usize].up == Some(me) && !s.lords[k as usize].out).collect();
        if !subs.is_empty() {
            ui.horizontal(|ui| {
                let job = if t.owner == head { Job::Hold(i) } else { Job::Take(i) };
                ui.label(if t.owner == head { "派下属来守：" } else { "派下属来打：" });
                for &k in &subs {
                    let on = s.lords[k as usize].task.as_ref().is_some_and(|x| x.job == job);
                    if ui.selectable_label(on, &s.lords[k as usize].name).on_hover_text("再点一次收回命令").clicked() {
                        self.send(Cmd::Task(k, (!on).then_some(job)));
                    }
                }
            });
        }
        if t.taxed && subs.contains(&t.lord) {
            let k = t.lord;
            ui.horizontal(|ui| {
                ui.label(format!("给{}：", s.lords[k as usize].name));
                if ui.add_enabled(b.industry >= COST_IND, egui::Button::new(format!("拨 {COST_IND:.0} 工业"))).clicked() {
                    self.send(Cmd::Give(k, COST_IND));
                }
                let one = (self.chosen.len() == 1).then(|| *self.chosen.iter().next().unwrap());
                if ui.add_enabled(one.is_some(), egui::Button::new("把选中的营拨给他")).clicked() {
                    self.send(Cmd::Lend(k, one.unwrap()));
                }
                ui.menu_button("派别的下属增援他", |ui| {
                    for &x in subs.iter().filter(|&&x| x != k) {
                        if ui.button(&s.lords[x as usize].name).clicked() {
                            self.send(Cmd::Task(x, Some(Job::Help(k))));
                            ui.close();
                        }
                    }
                });
                if s.lords[k as usize].task.is_some() && ui.button("让他自便").clicked() {
                    self.send(Cmd::Task(k, None));
                }
            });
        }
    }

    /// 首领和首领谈停战、结盟。
    fn treaty(&self, ui: &mut egui::Ui, s: &Shot, k: u16) {
        let Some(me) = self.me else { return };
        let name = &s.lords[k as usize].name;
        let pact = s.pacts.iter().find(|p| p.other(me) == Some(k));
        ui.horizontal(|ui| {
            let left = pact.map_or(0, |p| p.left(s.tick));
            match pact {
                None => ui.label(format!("和{name}：交战")),
                Some(p) if p.broken.is_some() => ui.colored_label(Color32::from_rgb(255, 130, 110), format!("和{name}：已经宣布毁约，不到一天就开战")),
                Some(p) => ui.colored_label(GOLD, format!("和{name}：{}，还剩 {left} 天", if p.ally { "盟友" } else { "停战" })),
            };
            if pact.is_some_and(|p| p.broken.is_some()) {
                return;
            }
            if s.books.bids.iter().any(|b| b.from == me && b.to == k) {
                ui.weak("已经派人去谈了，等他答复");
            } else if let Some((_, d)) = s.books.colds.iter().find(|x| x.0 == k) {
                ui.weak(format!("刚被回绝，{d} 天后再谈"));
            } else {
                let ally = pact.is_some_and(|p| p.ally);
                let renew = pact.is_none() || left <= RENEW_DAYS;
                if !ally && renew && ui.button(if pact.is_some() { "续停战" } else { "求停战" }).on_hover_text(format!("{PACT_DAYS} 天互不攻打，他的城你进不去，到期前 {RENEW_DAYS} 天可以续")).clicked() {
                    self.send(Cmd::Parley(k, false));
                }
                if (!ally || renew) && ui.button(if ally { "续盟约" } else { "求结盟" }).on_hover_text(format!("{PACT_DAYS} 天互不攻打，可以借道、帮着守城；每家最多 {MAX_ALLIES} 个盟友。盟友的县不算你的")).clicked() {
                    self.send(Cmd::Parley(k, true));
                }
            }
            if pact.is_some() && ui.button("宣布毁约").on_hover_text(format!("{NOTICE_HOURS} 小时后才能打，信用当场掉 {BREAK_TRUST:.0}")).clicked() {
                self.send(Cmd::Denounce(k));
            }
        });
    }

    /// 一件差事说成话。
    fn job(&self, s: &Shot, t: &Task) -> String {
        let what = match t.job {
            Job::Take(i) => format!("进攻{}", self.map.power_name(i)),
            Job::Hold(i) => format!("防守{}", self.map.power_name(i)),
            Job::Help(k) => format!("增援{}", s.lords[k as usize].name),
        };
        format!("{what}：{}{}{}", t.reply.title(), if t.why.is_empty() { "" } else { "，" }, t.why)
    }

    /// 等我答复的事：谁在劝我、上级派了什么差事。
    fn inbox(&self, ui: &mut egui::Ui, s: &Shot) {
        let Some(me) = self.me else { return };
        for b in s.books.bids.iter().filter(|b| b.to == me) {
            ui.horizontal(|ui| {
                ui.colored_label(GOLD, format!("{}想和你{}{PACT_DAYS} 天", s.lords[b.from as usize].name, if b.ally { "结盟 " } else { "停战 " }));
                for (yes, name) in [(true, "答应"), (false, "回绝")] {
                    if ui.button(name).clicked() {
                        self.send(Cmd::Treat(b.from, yes));
                    }
                }
            });
        }
        for o in s.books.offers.iter().filter(|o| o.to == me) {
            ui.horizontal(|ui| {
                ui.colored_label(GOLD, format!("{}劝你{}：送 {:.0} 工业，只上缴 {TOKEN}%。{}", s.lords[o.from as usize].name, if s.lords[me as usize].up.is_some() { "倒戈" } else { "归顺" }, o.gift, if s.lords[me as usize].up.is_some() { "只有你的营守着的县会跟着改旗" } else { "当了下属就不算赢" }));
                if ui.button("答应").clicked() {
                    self.send(Cmd::Answer(o.from, true));
                }
                if ui.button("回绝").clicked() {
                    self.send(Cmd::Answer(o.from, false));
                }
            });
        }
        if let Some(t) = &s.lords[me as usize].task {
            ui.horizontal(|ui| {
                ui.colored_label(GOLD, format!("上级命你{}", self.job(s, t)));
                for (yes, name) in [(true, "照办"), (false, "推脱")] {
                    if ui.button(name).clicked() {
                        self.send(Cmd::Reply(yes));
                    }
                }
            });
        }
        let l = &s.lords[me as usize];
        if let (Some(up), Some(x)) = (l.up, l.grudge) {
            ui.horizontal(|ui| {
                ui.colored_label(anger(x), format!("你对{}的怨气 {x:.0} / 100", s.lords[up as usize].name)).on_hover_text(Self::reasons(l));
                if ui.add_enabled(!l.plea, egui::Button::new(if l.plea { "已请求减税" } else { "请求减税" })).clicked() {
                    self.send(Cmd::Plead);
                }
                if l.loyal > 0 {
                    ui.weak(format!("刚换过旗，{} 天后才能再换", l.loyal));
                    return;
                }
                if ui.button("独立").on_hover_text("马上脱离上级，自己当首领。控制区里有你的营、没有原势力别人的营的县，跟着你改旗；手下怨气到 50 的不跟你走").clicked() {
                    self.send(Cmd::Secede);
                }
                if ui.selectable_label(l.oath, if l.oath { "已立誓，点一下反悔" } else { "和同僚一起反" }).on_hover_text("立誓以后，下一个零点，同一个上级手下至少两人立了誓，就一起反").clicked() {
                    self.send(Cmd::Swear(!l.oath));
                }
            });
        }
    }

    /// 怨气是怎么来的。
    fn reasons(l: &LordView) -> String {
        let mut v: Vec<&(String, f32)> = l.why.iter().collect();
        v.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        if v.is_empty() { "还没有恩怨".into() } else { v.iter().map(|(w, x)| format!("{w} {x:+.0}")).collect::<Vec<_>>().join("\n") }
    }

    /// 一个县的税：谁收、上缴几成、存着多少；首领可以改派，直属上级可以改法，收税人自己可以拨给新人。
    fn taxes(&self, ui: &mut egui::Ui, s: &Shot, i: usize) {
        let t = &s.towns[i];
        let who = &s.lords[t.lord as usize];
        if t.taxed {
            let you = if self.me == Some(t.lord) { "（你）" } else { "" };
            ui.label(if who.up.is_none() { format!("收税人：{}{you}。首领直辖", who.name) } else { format!("收税人：{}{you}。税率 {}%：{}", who.name, t.rate, if t.rate == FULL { "全部上缴，算首领直辖" } else { "只是名义归顺，不算直辖" }) });
        } else {
            let held = if t.held >= 0.0 { format!("，已经存了 {:.0}（最多 {HOLD_DAYS:.0} 天的）", t.held) } else { String::new() };
            ui.colored_label(Color32::from_rgb(255, 150, 90), format!("税籍还是{}的{}，税没人收，存在县里{held}", who.name, if who.out { "（已下野）" } else { "" }));
        }
        if let Some(w) = t.prize {
            ui.colored_label(Color32::from_rgb(255, 210, 120), format!("{}打下来的，{PRIZE_DAYS} 天里由他自己处置；首领抢先派给别人，他会记仇", s.lords[w as usize].name));
        }
        let Some(me) = self.me else { return };
        let prize = t.prize == Some(me);
        if t.owner == me || prize {
            ui.horizontal(|ui| {
                let rate = terms(ui);
                let rate = if prize { rate.max(LAW) } else { rate };
                ui.label("改派给");
                let chain = |k: usize| std::iter::successors(Some(k as u16), |&x| s.lords[x as usize].up).take(MAX_LORDS).any(|x| x == me);
                let can = |k: usize| chain(k) && !s.lords[k].out && (s.lords[k].holds as usize) < most_sites(s.tick) && !(t.taxed && t.lord as usize == k);
                for k in (0..s.lords.len()).filter(|&k| can(k)).take(8) {
                    if ui.add_enabled(prize || !t.taxed || s.books.can_reassign, egui::Button::new(if k as u16 == me { "自己".into() } else { s.lords[k].name.clone() })).clicked() {
                        self.send(Cmd::Reassign(i, k as u16, rate));
                    }
                }
                if !prize && t.taxed && !s.books.can_reassign {
                    ui.weak("今天换过一个县的收税人了，零点以后再来");
                } else if !(0..s.lords.len()).any(can) {
                    ui.weak("没人有空位：先提拔一个新军阀");
                }
            });
        }
        if t.taxed && who.up == Some(me) {
            ui.horizontal(|ui| {
                // 拖到想要的税率再点“改”
                let id = ui.id().with(("rate", i));
                let mut r = ui.data(|d| d.get_temp::<u8>(id)).unwrap_or(t.rate);
                ui.label("税率");
                ui.add_enabled_ui(true, |ui| {
                    ui.spacing_mut().slider_width = 220.0;
                    let most = if t.law_wait == 0 { t.rate.saturating_add(LAW_STEP).min(FULL) } else { t.rate };
                    r = r.min(most);
                    ui.add(egui::Slider::new(&mut r, 1..=most.max(2)).suffix("%")).on_hover_text(format!("减税随时可以；加税每 {LAW_DAYS} 天最多 {LAW_STEP} 个点"));
                    ui.data_mut(|d| d.insert_temp(id, r));
                    if ui.add_enabled(r != t.rate && r <= most, egui::Button::new("改")).clicked() {
                        self.send(Cmd::Law(i, r));
                    }
                });
                if t.law_wait > 0 {
                    ui.weak(format!("{} 天后才能加税（减税随时可以）", t.law_wait));
                }
            });
        }
        if t.taxed && t.lord == me {
            ui.horizontal(|ui| {
                let one = (self.chosen.len() == 1).then(|| *self.chosen.iter().next().unwrap());
                let free = Self::room(s, me);
                let ok = one.is_some() && free;
                let rate = terms(ui);
                let seat = s.lords.len() < MAX_LORDS || s.lords[s.towns.len()..].iter().any(|l| l.out);
                if ui.add_enabled(ok && seat, egui::Button::new("提拔新军阀，把本县和选中的营交给他")).clicked() {
                    self.send(Cmd::Appoint(i, one.unwrap(), None, rate));
                }
                ui.add_enabled_ui(ok, |ui| {
                    ui.menu_button("起用在野的", |ui| {
                        let side = self.side();
                        for (k, l) in s.lords.iter().enumerate().filter(|(_, l)| l.out && !l.beaten.is_some_and(|x| Some(s.lords[x as usize].head) == side)).take(20) {
                            if ui.button(&l.name).clicked() {
                                self.send(Cmd::Appoint(i, one.unwrap(), Some(k as u16), rate));
                                ui.close();
                            }
                        }
                    });
                });
                if !free {
                    ui.weak(format!("直属军阀已经有 {} 个了", Self::most(s, me)));
                } else if one.is_none() {
                    ui.weak("先选中一个营");
                }
            });
        }
    }

    /// 兵力一行字：合计 = 直辖 + 下属 + 保安团。
    fn force(t: &Tally) -> String {
        let (n, men) = t.force.iter().fold((0, 0.0), |a, x| (a.0 + x.0, a.1 + x.1));
        let part = |name: &str, x: (u32, f32)| format!("{name} {} 连 {:.0} 人", x.0, x.1);
        format!("总兵力 {n} 连 {men:.0} 人：{} · {} · {}", part("直辖", t.force[0]), part("下属", t.force[1]), part("保安团", t.force[2]))
    }

    /// 军阀表：点中的县属于谁，就列谁那一家的上下级；没点就列自己家（观战时列最大的一家）。
    fn family(&mut self, ctx: &egui::Context, s: &Shot) {
        let big = (0..s.lords.len()).max_by(|&a, &b| s.lords[a].share.total_cmp(&s.lords[b].share)).unwrap_or(0) as u16;
        let head = self.site.map(|i| s.towns[i].owner).or(self.side()).unwrap_or(big);
        let (mut open, mut go) = (self.tree, None);
        egui::Window::new("军阀").open(&mut open).default_pos(Pos2::new(12.0, 480.0)).default_size(Vec2::new(580.0, 380.0)).show(ctx, |ui| {
            let n = s.lords.iter().filter(|l| l.head == head && !l.out).count();
            ui.strong(format!("{}一家：{n} 个军阀，控制 {} 县，占 {:.0}% 资源，其中直辖 {:.0}%", self.name(head), s.lords[head as usize].towns, s.lords[head as usize].share * 100.0, s.lords[head as usize].direct * 100.0));
            ui.weak(format!("每人最多直接收 {} 个县的税（每 {MORE_SITES} 天多一个）、带 {MAX_SUBS} 个下属军阀（自己这一支满 {} 个县多一个，满 {} 个县再多一个）、{BASE_BATS} 个嫡系营；手下每有一个 100% 上缴的县多一个营，最多 {MOST_BATS} 个。点县名跳过去。", most_sites(s.tick), MORE_SUBS[0], MORE_SUBS[1]));
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let mut todo = vec![(head, 0)];
                while let Some((k, deep)) = todo.pop() {
                    let l = &s.lords[k as usize];
                    ui.horizontal(|ui| {
                        ui.add_space(deep as f32 * 22.0);
                        let mut t = format!("{}{}", l.name, if self.me == Some(k) { "（你）" } else if l.player.is_some() { "（玩家）" } else { "" });
                        if let Some(x) = l.tally {
                            t += &format!(" {} 营", x.bats);
                        }
                        ui.colored_label(power_color(head), t);
                        for (i, x) in s.towns.iter().enumerate().filter(|(_, x)| x.taxed && x.lord == k) {
                            let t = if l.up.is_some() { format!("{} {}%", self.map.power_name(i), x.rate) } else { self.map.power_name(i) };
                            if ui.small_button(t).clicked() {
                                go = Some(i);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(deep as f32 * 22.0);
                        ui.label(l.tally.as_ref().map_or("兵力不明".into(), Self::force));
                        if let Some(x) = l.grudge {
                            ui.colored_label(anger(x), format!("怨气 {x:.0}{}", if l.plea { "，求减税" } else { "" })).on_hover_text(Self::reasons(l));
                        }
                        if l.oath {
                            ui.colored_label(anger(100.0), "准备造反");
                        }
                        if let Some(t) = &l.task {
                            ui.colored_label(GOLD, self.job(s, t));
                        }
                    });
                    todo.extend((0..s.lords.len() as u16).rev().filter(|&x| s.lords[x as usize].up == Some(k)).map(|x| (x, deep + 1)));
                }
                let idle: Vec<usize> = (0..s.towns.len()).filter(|&i| s.towns[i].owner == head && !s.towns[i].taxed).collect();
                if !idle.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(Color32::from_rgb(255, 150, 90), "没人收税：");
                        for i in idle {
                            if ui.small_button(self.map.power_name(i)).clicked() {
                                go = Some(i);
                            }
                        }
                    });
                }
            });
        });
        self.tree = open;
        if let Some(i) = go {
            let c = &self.map.extra.counties[i];
            (self.site, self.at) = (Some(i), Vec2::new(c.1 as f32, c.2 as f32 * ROW));
        }
    }

    /// 各派 AI 的名字，按名字排好，位置就是流派号。
    fn schools(s: &Shot) -> Vec<&str> {
        let v: std::collections::BTreeSet<&str> = s.lords.iter().map(|l| l.ai.as_str()).collect();
        v.into_iter().collect()
    }

    fn school_no(&self, s: &Shot, k: u16) -> u8 {
        Self::schools(s).iter().position(|a| *a == s.lords[k as usize].ai).unwrap_or(0) as u8
    }

    /// 实力排名：势力、军阀、AI 流派三种看法，带涨跌和走势图。别的势力的兵力看不见。
    fn ranking(&mut self, ctx: &egui::Context, s: &Shot) {
        let (mut open, mut go) = (self.ranks, None);
        egui::Window::new("实力排名").open(&mut open).default_pos(Pos2::new(12.0, 240.0)).default_size(Vec2::new(640.0, 600.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (b, t) in [(By::Power, "势力"), (By::Lord, "军阀"), (By::School, "AI 流派")] {
                    ui.selectable_value(&mut self.by, b, t);
                }
                ui.separator();
                if self.by != By::School {
                    for (n, t) in [(10, "前 10"), (20, "前 20"), (200, "全部")] {
                        ui.selectable_value(&mut self.most, n, t);
                    }
                    ui.separator();
                }
                ui.checkbox(&mut self.dye, "地图按流派上色");
            });
            let men = |t: &Tally| t.force.iter().map(|x| x.1).sum::<f32>();
            let head = |k: usize| !s.lords[k].out && s.lords[k].up.is_none();
            // 各军阀自己收税的县占多少资源，只好按县城公开的产出算：势力排名用现成的份额
            let (mut all, mut ind) = ([0.0; 2], vec![0.0f32; s.towns.len()]);
            for (i, x) in ind.iter_mut().enumerate() {
                *x = self.works[i] as f32;
                all = [all[0] + self.map.extra.counties[i].3 as f32, all[1] + *x];
            }
            let worth = |i: usize| (self.map.extra.counties[i].3 as f32 / all[0] + ind[i] / all[1]) / 2.0;
            let day = s.tick / DAY as i32;
            let old = |n: i32| self.past.range(..=day - n).next_back().map(|x| x.1);
            let change = |now: f32, was: Option<f32>| match was {
                Some(w) if (now - w).abs() >= 0.0005 => egui::RichText::new(format!("{:+.1}", (now - w) * 100.0)).color(if now > w { Color32::from_rgb(120, 220, 120) } else { Color32::from_rgb(255, 130, 110) }),
                _ => egui::RichText::new("—").weak(),
            };
            let table = |ui: &mut egui::Ui, id: &str, titles: &[&str], f: &mut dyn FnMut(&mut egui::Ui)| {
                egui::ScrollArea::vertical().id_salt(id).max_height(330.0).show(ui, |ui| {
                    egui::Grid::new(id).striped(true).spacing(Vec2::new(14.0, 5.0)).show(ui, |ui| {
                        for t in titles {
                            ui.strong(*t);
                        }
                        ui.end_row();
                        f(ui);
                    });
                });
            };
            match self.by {
                By::Power => {
                    let mut v: Vec<usize> = (0..s.lords.len()).filter(|&k| head(k)).collect();
                    v.sort_by(|&a, &b| s.lords[b].share.total_cmp(&s.lords[a].share).then(a.cmp(&b)));
                    table(ui, "powers", &["名次", "势力", "AI", "盟友", "停战", "县", "直辖 %", "资源 %", "比昨天", "比十天前", "营", "总兵力", "日收入"], &mut |ui| {
                        for (n, &k) in v.iter().take(self.most).enumerate() {
                            let l = &s.lords[k];
                            ui.label(format!("{}", n + 1));
                            if ui.add(egui::Label::new(egui::RichText::new(format!("{}{}", l.name, if self.me == Some(k as u16) { "（你）" } else { "" })).color(power_color(k as u16))).sense(Sense::click())).clicked() {
                                go = s.towns.iter().position(|t| t.owner as usize == k);
                            }
                            ui.label(if l.player.is_some() { "玩家" } else { &l.ai });
                            let with: Vec<(bool, &str)> = s.pacts.iter().filter_map(|p| Some((p.ally, s.lords[p.other(k as u16)? as usize].name.as_str()))).collect();
                            let names = |ally: bool| with.iter().filter(|x| x.0 == ally).map(|x| x.1).collect::<Vec<_>>();
                            ui.label(names(true).join("、"));
                            let truce = names(false);
                            ui.label(if truce.is_empty() { String::new() } else { format!("{} 家", truce.len()) }).on_hover_text(truce.join("、"));
                            ui.label(l.towns.to_string());
                            ui.strong(format!("{:.1}", l.direct * 100.0));
                            ui.label(format!("{:.1}", l.share * 100.0));
                            for d in [1, 10] {
                                ui.label(change(l.share, old(d).map(|p| p.get(k).copied().unwrap_or(0.0))));
                            }
                            let fam: Vec<&Tally> = s.lords.iter().filter(|x| x.head as usize == k && !x.out).filter_map(|x| x.tally.as_ref()).collect();
                            match &l.tally {
                                Some(t) => {
                                    ui.label(fam.iter().map(|x| x.bats as u32).sum::<u32>().to_string());
                                    ui.label(format!("{:.0} 人", men(t)));
                                    ui.label(format!("{:.0}", fam.iter().map(|x| x.income).sum::<f32>()));
                                }
                                None => {
                                    ui.weak(if l.rumour < 0.05 { "没听说有兵".into() } else { format!("约 {:.0}", l.rumour.max(1.0)) }).on_hover_text("外界的传说，误差三成以内，十天换一次说法");
                                    (0..2).for_each(|_| { ui.weak("不明"); });
                                }
                            }
                            ui.end_row();
                        }
                    });
                }
                By::Lord => {
                    let own = |k: usize| (0..s.towns.len()).filter(|&i| s.towns[i].taxed && s.towns[i].lord as usize == k).map(worth).sum::<f32>();
                    let mut v: Vec<(f32, usize)> = (0..s.lords.len()).filter(|&k| !s.lords[k].out).map(|k| (own(k), k)).collect();
                    v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
                    table(ui, "lords", &["名次", "军阀", "上级", "AI", "收税县", "资源 %", "嫡系营", "直辖人数", "金库"], &mut |ui| {
                        for (n, &(w, k)) in v.iter().take(self.most).enumerate() {
                            let l = &s.lords[k];
                            ui.label(format!("{}", n + 1));
                            if ui.add(egui::Label::new(egui::RichText::new(&l.name).color(self.color(k as u16))).sense(Sense::click())).clicked() {
                                go = s.towns.iter().position(|t| t.taxed && t.lord as usize == k);
                            }
                            ui.label(l.up.map_or("独立".into(), |u| self.name(u)));
                            ui.label(if l.player.is_some() { "玩家" } else { &l.ai });
                            ui.label(l.holds.to_string());
                            ui.label(format!("{:.1}", w * 100.0));
                            match &l.tally {
                                Some(t) => {
                                    ui.label(t.bats.to_string());
                                    ui.label(format!("{:.0}", t.force[0].1));
                                    ui.label(format!("{:.0}", t.chest));
                                }
                                None => (0..3).for_each(|_| { ui.weak("不明"); }),
                            }
                            ui.end_row();
                        }
                    });
                }
                By::School => {
                    let names = Self::schools(s);
                    let sum = |a: &str, p: &[f32]| (0..p.len().min(s.lords.len())).filter(|&k| s.lords[k].ai == a).map(|k| p[k]).sum::<f32>();
                    let now: Vec<f32> = s.lords.iter().map(|l| l.share).collect();
                    let mut v: Vec<(f32, usize)> = names.iter().enumerate().map(|(n, a)| (sum(a, &now), n)).collect();
                    v.sort_by(|a, b| b.0.total_cmp(&a.0));
                    table(ui, "schools", &["名次", "AI 流派", "势力数", "县", "资源 %", "比昨天", "比十天前", "最强的一家"], &mut |ui| {
                        for (n, &(share, a)) in v.iter().enumerate() {
                            let mine: Vec<usize> = (0..s.lords.len()).filter(|&k| head(k) && s.lords[k].ai == names[a]).collect();
                            ui.label(format!("{}", n + 1));
                            ui.colored_label(school_color(a as u8), names[a]);
                            ui.label(mine.len().to_string());
                            ui.label(mine.iter().map(|&k| s.lords[k].towns as u32).sum::<u32>().to_string());
                            ui.label(format!("{:.1}", share * 100.0));
                            for d in [1, 10] {
                                ui.label(change(share, old(d).map(|p| sum(names[a], p))));
                            }
                            match mine.iter().max_by(|&&a, &&b| s.lords[a].share.total_cmp(&s.lords[b].share)) {
                                Some(&k) => ui.colored_label(power_color(k as u16), format!("{} {:.1}%", s.lords[k].name, s.lords[k].share * 100.0)),
                                None => ui.weak("全灭"),
                            };
                            ui.end_row();
                        }
                    });
                }
            }
            ui.separator();
            self.chart(ui, s);
        });
        self.ranks = open;
        if let Some(i) = go {
            let c = &self.map.extra.counties[i];
            (self.site, self.at) = (Some(i), Vec2::new(c.1 as f32, c.2 as f32 * ROW));
        }
    }

    /// 资源份额走势：看流派时画各派，否则画现在的前 5 名。
    fn chart(&self, ui: &mut egui::Ui, s: &Shot) {
        let day = s.tick / DAY as i32;
        let lines: Vec<(String, Color32, Vec<(i32, f32)>)> = if self.by == By::School {
            Self::schools(s).iter().enumerate().map(|(n, a)| (a.to_string(), school_color(n as u8), self.past.range(..=day).map(|(&d, p)| (d, (0..p.len().min(s.lords.len())).filter(|&k| s.lords[k].ai == *a).map(|k| p[k]).sum())).collect())).collect()
        } else {
            let mut v: Vec<usize> = (0..s.lords.len()).filter(|&k| s.lords[k].share > 0.0).collect();
            v.sort_by(|&a, &b| s.lords[b].share.total_cmp(&s.lords[a].share).then(a.cmp(&b)));
            v.into_iter().take(5).map(|k| (s.lords[k].name.clone(), power_color(k as u16), self.past.range(..=day).map(|(&d, p)| (d, p.get(k).copied().unwrap_or(0.0))).collect())).collect()
        };
        ui.strong(if self.by == By::School { "各派资源走势" } else { "前 5 名资源走势" });
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(420.0), 150.0), Sense::hover());
        let r = Rect::from_min_max(r.min + Vec2::new(34.0, 6.0), r.max - Vec2::new(130.0, 18.0));
        let most = lines.iter().flat_map(|l| &l.2).fold(0.05f32, |m, x| m.max(x.1)) * 1.1;
        let first = self.past.keys().next().copied().unwrap_or(0);
        let p = ui.painter();
        let small = FontId::proportional(11.0);
        let grey = ui.visuals().weak_text_color();
        for k in 0..=3 {
            let y = r.bottom() - r.height() * k as f32 / 3.0;
            p.hline(r.x_range(), y, Stroke::new(0.5, grey.gamma_multiply(0.5)));
            p.text(Pos2::new(r.left() - 4.0, y), Align2::RIGHT_CENTER, format!("{:.0}%", most * k as f32 / 3.0 * 100.0), small.clone(), grey);
        }
        p.text(r.left_bottom() + Vec2::new(0.0, 4.0), Align2::LEFT_TOP, format!("第 {} 天", first + 1), small.clone(), grey);
        p.text(r.right_bottom() + Vec2::new(0.0, 4.0), Align2::RIGHT_TOP, format!("第 {} 天", day + 1), small.clone(), grey);
        let mut ends: Vec<(f32, String, Color32)> = Vec::new();
        for (name, c, v) in lines {
            let pts: Vec<Pos2> = v.iter().map(|&(d, x)| Pos2::new(r.left() + r.width() * (d - first) as f32 / (day - first).max(1) as f32, r.bottom() - r.height() * x / most)).collect();
            if let Some(e) = pts.last() {
                ends.push((e.y, name, c));
            }
            p.add(egui::Shape::line(pts, Stroke::new(2.0, c)));
        }
        // 名字标在线尾，挤在一起就往下让
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut y = r.top() - 14.0;
        for (at, name, c) in ends {
            y = at.max(y + 14.0);
            p.text(Pos2::new(r.right() + 6.0, y), Align2::LEFT_CENTER, name, small.clone(), c);
        }
    }

    /// 每张照片里的新消息攒进全程战报。
    fn note_down(&mut self, s: &Shot) {
        keep_past(&mut self.past, s);
        for n in s.news.iter().rev() {
            if self.seen.insert((n.0, n.1, n.2.clone())) {
                self.diary.push(n.clone());
            }
        }
    }

    /// 各家征兵、损失的总账：（军阀, 开销, 资源份额），征兵多的在前。
    fn ledger(&self, s: &Shot) -> Vec<(u16, Tally, f32)> {
        let mut v: Vec<_> = s.lords.iter().enumerate().filter_map(|(k, l)| l.tally.map(|t| (k as u16, t, l.share))).filter(|x| x.1.raised > 0 || x.1.lost > 0).collect();
        v.sort_by(|a, b| b.1.raised.cmp(&a.1.raised).then(a.0.cmp(&b.0)));
        v
    }

    fn report(&mut self, ctx: &egui::Context, s: &Shot) {
        let mut open = self.report;
        egui::Window::new("战报").open(&mut open).default_pos(Pos2::new(930.0, 20.0)).default_size(Vec2::new(430.0, 520.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.only_raise, "只看征兵");
                if ui.button("存成文件").clicked() {
                    self.mail_note(self.save_report(s));
                }
            });
            if let Some(t) = &self.saved {
                ui.weak(t);
            }
            ui.strong("征兵总账");
            egui::ScrollArea::vertical().id_salt("ledger").max_height(130.0).show(ui, |ui| {
                for (k, t, share) in self.ledger(s) {
                    ui.colored_label(self.color(k), format!("{}：征兵 {} 营，连补充共用 {:.0} 人力、{:.0} 工业（补充 {:.0}、{:.0}）；补给 {:.0} 工业；损失 {} 连；资源 {:.0}%", self.name(k), t.raised, t.spent[0], t.spent[1], t.refilled[0], t.refilled[1], t.fed, t.lost, share * 100.0));
                }
            });
            if self.me.is_some() {
                ui.label(format!("保安团补员另用 {:.0} 人力", s.books.guard_men));
            }
            ui.separator();
            let rows: Vec<usize> = (0..self.diary.len()).rev().filter(|&i| !self.only_raise || self.diary[i].2.contains("征兵")).collect();
            let mut go = None;
            egui::ScrollArea::vertical().id_salt("diary").auto_shrink(false).show_rows(ui, 16.0, rows.len(), |ui, range| {
                for &i in &rows[range] {
                    let (t, who, what, c, r) = &self.diary[i];
                    let text = egui::RichText::new(format!("{} {}{what}", clock(*t), self.name(*who))).color(self.color(*who)).small();
                    if ui.add(egui::Label::new(text).truncate().sense(Sense::click())).on_hover_text("点一下，地图跳过去").clicked() {
                        go = Some(Vec2::new(*c as f32, *r as f32 * ROW));
                    }
                }
            });
            if let Some(at) = go {
                self.at = at;
            }
        });
        self.report = open;
    }

    fn mail_note(&mut self, r: std::io::Result<String>) {
        self.saved = Some(r.map_or_else(|e| format!("没存成：{e}"), |p| format!("已存到 {p}")));
    }

    /// 战报写成 md，放在“文稿/p571复盘”。
    fn save_report(&self, s: &Shot) -> std::io::Result<String> {
        let dir = shelf();
        std::fs::create_dir_all(&dir)?;
        let who = self.me.map_or("观战".into(), |k| self.name(k));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let path = dir.join(format!("{}_{who}_{now}.md", war_name(self.map.towns.len())));
        std::fs::write(&path, self.report_text(s))?;
        Ok(path.display().to_string())
    }

    fn report_text(&self, s: &Shot) -> String {
        let mut t = format!("# {}战报（到{}）\n\n{}\n\n## 征兵总账\n\n| 军阀 | 征兵（营） | 人力 | 工业 | 其中补充：人力 | 工业 | 补给：工业 | 损失（连） | 资源 |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|\n", war_name(self.map.towns.len()), clock(s.tick), s.over);
        for (k, x, share) in self.ledger(s) {
            t += &format!("| {} | {} | {:.0} | {:.0} | {:.0} | {:.0} | {:.0} | {} | {:.0}% |\n", self.name(k), x.raised, x.spent[0], x.spent[1], x.refilled[0], x.refilled[1], x.fed, x.lost, share * 100.0);
        }
        t += "\n## 经过\n\n";
        for (at, who, what, _, _) in &self.diary {
            t += &format!("- {} {}{what}\n", clock(*at), self.name(*who));
        }
        t
    }

    /// 这个县每天产多少工业：地级市的 GDP 按人口分。
    fn industry(&self, i: usize) -> f64 {
        let e = &self.map.extra;
        let c = &e.counties[i];
        let all: f64 = e.counties.iter().filter(|x| x.4 == c.4).map(|x| x.3).sum();
        e.works.iter().find(|w| w.0 == c.4).map_or(0.0, |w| w.3) * INDUSTRY * c.3 / all
    }

    /// 换图要重新读地形，另开一个窗口最省事。
    fn reopen(&mut self, ctx: &egui::Context, map: &str) {
        match std::env::current_exe().and_then(|p| std::process::Command::new(p).args(["--map", map]).spawn()) {
            Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.error = Some(format!("打不开另一张图：{e}")),
        }
    }

    /// 勾几个地区，拼成一张图。
    fn pick_regions(&mut self, ui: &mut egui::Ui) {
        if self.regions.is_empty() {
            return;
        }
        let mut open = false;
        egui::CollapsingHeader::new("自己勾选地区拼一张图").default_open(!self.map.spec.ends_with(".map")).show(ui, |ui| {
            let mut groups: Vec<String> = Vec::new();
            for (r, _) in &self.regions {
                if !groups.contains(&r.group) {
                    groups.push(r.group.clone());
                }
            }
            for g in groups {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(&g);
                    for (r, on) in self.regions.iter_mut().filter(|(r, _)| r.group == g) {
                        ui.checkbox(on, format!("{} {}", r.name, r.counties));
                    }
                });
            }
            let n: usize = self.regions.iter().filter(|x| x.1).map(|x| x.0.counties).sum();
            let most = project571_rs::engine::Faction::MOST;
            ui.horizontal(|ui| {
                ui.label(format!("共 {n} 个县，最多 {most} 个"));
                open = ui.add_enabled((1..=most).contains(&n), egui::Button::new("打开这张图")).clicked();
                if ui.button("全国").on_hover_text("大陆和港澳，不含可选的几块").clicked() {
                    self.regions.iter_mut().for_each(|x| x.1 = x.0.group != "可选");
                }
                if ui.button("全不选").clicked() {
                    self.regions.iter_mut().for_each(|x| x.1 = false);
                }
            });
        });
        if open {
            let v: Vec<Region> = self.regions.iter().filter(|x| x.1).map(|x| x.0.clone()).collect();
            self.reopen(ui.ctx(), &region::spec(&v));
        }
    }

    /// 开局挑县。
    fn choose(&mut self, ui: &mut egui::Ui, s: &Shot) {
        ui.strong(format!("挑一个县开局。全图 {} 个县，每个都有一个独立军阀，其余的由 AI 指挥。", s.towns.len()));
        ui.horizontal(|ui| {
            ui.label("地图");
            // 全国图要有地区文件才能拼
            let whole = !self.regions.is_empty();
            for (name, n, file) in WAR_MAPS.into_iter().filter(|m| whole || m.2.ends_with(".map")) {
                let here = self.map.spec == file || !file.ends_with(".map") && s.towns.len() == n;
                if ui.selectable_label(here, format!("{name}（{n} 个县）")).clicked() && !here {
                    self.reopen(ui.ctx(), file);
                }
            }
        });
        self.pick_regions(ui);
        ui.horizontal(|ui| {
            ui.label("联机（不填就是单机）：服务器");
            ui.add(egui::TextEdit::singleline(&mut self.server).desired_width(150.0).hint_text("地址"));
            ui.label("房间暗号");
            ui.add(egui::TextEdit::singleline(&mut self.room).desired_width(110.0).hint_text("和朋友填一样的"));
        });
        match self.site {
            None => {
                ui.weak("在地图上点一个县城。滚轮缩放，左键拖动。");
                if self.server.trim().is_empty() && ui.button("▶ 全交给 AI，我只看").clicked() {
                    self.watch();
                }
            }
            Some(i) => {
                let c = &self.map.extra.counties[i];
                ui.label(format!("{}（{}）：人口 {:.0} 万，每天产工业 {:.0}，开局只有保安团 {} 个连；嫡系要自己造，攒够第一个营的工业要 {:.0} 天", c.0, c.4, c.3, self.industry(i), militia_size(c.3), (COST_IND / self.industry(i)).ceil()));
                if ui.button(egui::RichText::new(format!("▶ 就当{}", self.name(i as u16))).strong()).clicked() {
                    self.start(i);
                }
            }
        }
        if let Some(e) = &self.error {
            ui.colored_label(Color32::from_rgb(255, 120, 90), e);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame += 1;
        if self.reel.is_some() {
            return self.roll(ui);
        }
        self.ms = self.ms * 0.95 + ui.input(|i| i.unstable_dt) * 1e3 * 0.05;
        let s = self.mail.shot.lock().unwrap().clone();
        // 画面在别的线程里更新，每秒至少看 30 次
        ui.ctx().request_repaint_after(Duration::from_millis(33));
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if self.home.take() == Some((self.at, self.zoom)) {
            (self.at, self.zoom) = fit(&self.map.terrain, rect.size());
            if self.deep {
                // 斜着看，近处的南边更占地方，留点余量
                self.zoom *= 0.88;
            }
            self.home = Some((self.at, self.zoom));
        }
        // 等着截图的时候不听鼠标
        let free = self.shot.is_none();
        let (wheel, pinch, mouse, shift, cmd) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta(), i.pointer.hover_pos(), i.modifiers.shift, i.modifiers.command));
        if self.names.len() != s.lords.len() || self.names.iter().zip(&s.lords).any(|(n, l)| n.1 != l.head || n.0 != l.name) {
            self.names = s.lords.iter().map(|l| (l.name.clone(), l.head)).collect();
        }
        let me = self.me;
        if free && me.is_some() && shift && resp.drag_started_by(egui::PointerButton::Primary) {
            self.boxing = ui.input(|i| i.pointer.press_origin());
        }
        if self.boxing.is_none() && free {
            let now = resp.interact_pointer_pos().unwrap_or(rect.center());
            match (&self.lens, &self.land3) {
                (Some(l), Some(g)) => {
                    if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) {
                        self.yaw -= resp.drag_delta().x * 0.005;
                        self.pitch = (self.pitch + resp.drag_delta().y * 0.004).clamp(0.30, 1.50);
                    } else if resp.dragged() {
                        let z = g.alt(self.at.x, self.at.y);
                        if let (Some(a), Some(b)) = (l.slide(now - resp.drag_delta(), z), l.slide(now, z)) {
                            self.at += a - b;
                        }
                    }
                }
                _ => self.at -= resp.drag_delta() / self.zoom,
            }
        }
        if let Some(a) = self.boxing.filter(|_| ui.input(|i| i.pointer.any_released())) {
            let zone = Rect::from_two_pos(a, mouse.unwrap_or(a));
            self.chosen = s.dots.iter().filter(|d| self.mine(d) && zone.contains(self.center(rect, d.col as i32, d.row as i32))).map(|d| d.group).collect();
            self.boxing = None;
        }
        let (space, hold, back) = ui.input(|i| (i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::H), i.key_pressed(egui::Key::Y)));
        // 正在输入框里打字时，空格和字母不当快捷键
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        if !typing && self.land3.is_some() {
            let (flip, l, r, reset) = ui.input(|i| (i.key_pressed(egui::Key::V), i.key_down(egui::Key::Q), i.key_down(egui::Key::E), i.key_pressed(egui::Key::R)));
            self.deep ^= flip;
            self.yaw += (l as i32 - r as i32) as f32 * 0.025;
            if reset {
                (self.yaw, self.pitch) = (0.0, TILT.to_radians());
            }
        }
        let (space, hold, back) = (space && !typing && !self.choosing, hold && !typing, back && !typing);
        if space {
            self.send(Cmd::Play(!s.playing));
        }
        let live: HashSet<u16> = s.dots.iter().filter(|d| self.mine(d)).map(|d| d.group).collect();
        self.chosen.retain(|b| live.contains(b));
        let chosen: Vec<u16> = self.chosen.iter().copied().collect();
        if !chosen.is_empty() {
            if hold {
                self.send(Cmd::Halt(chosen.clone()));
            } else if back {
                self.send(Cmd::Release(chosen.clone()));
            }
            if let Some(m) = resp.interact_pointer_pos().filter(|_| resp.secondary_clicked()) {
                // 点在县城附近就直接进城
                let near = self.town_at(rect, m).map(|i| axial_to_offset(self.map.towns[i][0]));
                let v = self.ground(rect, m);
                let row = (v.y / ROW) as i32;
                let (c, r) = near.map_or(((v.x - 0.5 * (row & 1) as f32) as i32, row), |n| n);
                self.send(Cmd::Send(chosen, c, r));
            }
        }
        if free && resp.hovered() && (wheel != 0.0 || pinch != 1.0) {
            let m = mouse.unwrap_or(rect.center());
            let (old, before) = (self.zoom, self.ground(rect, m));
            self.zoom = (self.zoom * (wheel * 0.004).exp() * pinch).clamp(if self.lens.is_some() { 0.5 } else { 0.05 }, 60.0);
            // 鼠标指着的地方不动
            self.at = before + (self.at - before) * (old / self.zoom);
        }
        self.at = self.at.clamp(Vec2::ZERO, Vec2::new(self.map.terrain.cols as f32, self.map.terrain.rows as f32 * ROW));
        self.lens = self.land3.as_ref().filter(|_| self.deep).map(|g| relief::Lens::new(g, rect, self.at, self.zoom, self.yaw, self.pitch));
        let flags = self.flags(rect, &s);
        if let Some(m) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
            let near = |d: &&Dot| self.stand(rect, d).0.distance(m);
            self.picked = s.dots.iter().min_by(|a, b| near(a).total_cmp(&near(b))).filter(|d| near(d) < self.zoom.max(6.0)).map(|d| (d.who, d.group, d.no));
            if let Some(f) = flags.iter().rev().find(|f| f.2.contains(m)) {
                self.picked = s.dots.iter().find(|d| d.who == f.1 && d.group == f.0).map(|d| (d.who, d.group, d.no));
            }
            match self.picked.filter(|p| live.contains(&p.1)) {
                Some((_, b, _)) => {
                    if !cmd {
                        self.chosen.clear();
                    }
                    if !self.chosen.insert(b) {
                        self.chosen.remove(&b);
                    }
                }
                None if !cmd => self.chosen.clear(),
                None => {}
            }
            self.site = self.town_at(rect, m);
        }
        // 放得慢才分昼夜，不然一直闪
        let dusk = if s.speed <= 60 && is_night(s.tick) { 0.0 } else { 1.0 };
        self.day += (dusk - self.day) * 0.04;
        let clip = ui.painter().clip_rect();
        ui.set_clip_rect(rect);
        self.world(ui, rect, &s, &flags);
        self.selection(ui, rect, &s);
        ui.set_clip_rect(clip);
        self.note_down(&s);
        self.panel(ui, &s);
        if self.report && !self.choosing {
            self.report(ui.ctx(), &s);
        }
        if self.ranks && !self.choosing {
            self.ranking(ui.ctx(), &s);
        }
        if self.tree && !self.choosing {
            self.family(ui.ctx(), &s);
        }
        self.desk(ui.ctx(), &s);
        if let Some((path, after)) = self.shot.clone() {
            ui.ctx().request_repaint();
            if self.began.elapsed().as_secs_f32() >= after {
                self.shot = None;
                eprintln!("画面 {:.0} 帧/秒，第 {} 回合，一回合 {:.0} 毫秒", 1000.0 / self.ms, s.tick, s.engine_ms);
                ui.ctx().request_screenshot(move |img| {
                    let [w, h] = img.resolution();
                    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
                    out.extend(img.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]));
                    let _ = std::fs::write(&path, out);
                    std::process::exit(0);
                });
            }
        }
    }
}

/// 势力图一个像素盖几格。
fn land_step(t: &Terrain) -> usize {
    (t.cols.max(t.rows) as usize / 1000).max(1)
}

fn land_size(t: &Terrain) -> (usize, usize) {
    let k = land_step(t);
    (t.cols as usize / k, t.rows as usize / k)
}

/// 每个像素归哪个县（行政区划）；水面、界外不算。
fn counties(map: &Nation) -> Vec<u16> {
    let (t, k, all) = (&map.terrain, land_step(&map.terrain), map.lands());
    let (w, h) = land_size(t);
    (0..w * h).map(|i| all[(i / w * k + k / 2) * t.cols as usize + i % w * k + k / 2]).collect()
}

/// 县界：两个县之间的每条格边，（列、行、朝哪边、这边的县、那边的县），按 64 格一块分好，看不见的整块跳过。
type Edge = (u16, u16, u8, u16, u16);
fn edges(map: &Nation) -> HashMap<(i32, i32), Vec<Edge>> {
    let (t, all) = (&map.terrain, map.lands());
    let at = |c: i32, r: i32| if c < 0 || c >= t.cols || r >= t.rows { u16::MAX } else { all[(r * t.cols + c) as usize] };
    let mut out: HashMap<(i32, i32), Vec<Edge>> = HashMap::new();
    for r in 0..t.rows {
        for c in 0..t.cols {
            let a = at(c, r);
            // 右下、左下、右：角的编号和 `hexes` 一样，第 k 条边在第 k 角和前一角之间
            for (k, b) in [(1u8, at(c + (r & 1), r + 1)), (2, at(c - 1 + (r & 1), r + 1)), (0, at(c + 1, r))] {
                if a != b && a != u16::MAX && b != u16::MAX {
                    out.entry((c / 64, r / 64)).or_default().push((c as u16, r as u16, k, a, b));
                }
            }
        }
    }
    out
}

/// 整张图刚好放进窗口：看哪里、放多大。窗口够宽就靠右放，左边留给面板。
fn fit(t: &Terrain, size: Vec2) -> (Vec2, f32) {
    let (w, h) = (t.cols as f32, t.rows as f32 * ROW);
    let zoom = (size.x / w).min(size.y / h).max(0.01);
    (Vec2::new(w - size.x / zoom / 2.0, h / 2.0), zoom)
}

/// 3D 默认俯角。
const TILT: f32 = 52.0;

struct Opts {
    reel: Option<(String, String)>,
    flat: bool,
    yaw: f32,
    pitch: f32,
    map: String,
    who: Option<String>,
    watch: bool,
    report: bool,
    tree: bool,
    ranks: bool,
    by: String,
    dye: bool,
    replay: Option<String>,
    /// 接着打哪个存档。
    load: Option<String>,
    join: Option<String>,
    room: String,
    seed: u64,
    speed: u32,
    at: String,
    zoom: f32,
    shot: Option<(String, f32)>,
}

fn fonts(ctx: &egui::Context) {
    for p in ["/System/Library/Fonts/Hiragino Sans GB.ttc", "/System/Library/Fonts/STHeiti Medium.ttc", "C:\\Windows\\Fonts\\msyh.ttc", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"] {
        if let Ok(bytes) = std::fs::read(p) {
            use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
            let family = |f| InsertFontFamily { family: f, priority: FontPriority::Lowest };
            ctx.add_font(FontInsert::new("cjk", egui::FontData::from_owned(bytes), vec![family(egui::FontFamily::Proportional), family(egui::FontFamily::Monospace)]));
            return;
        }
    }
}

fn main() -> eframe::Result {
    let mut o = Opts { reel: None, flat: false, yaw: 0.0, pitch: TILT, who: None, watch: false, report: false, tree: false, ranks: false, by: String::new(), dye: false, replay: None, load: None, join: None, room: String::new(), seed: project571_rs::engine::random_u64() % 1_000_000, speed: 5, at: String::new(), zoom: 0.0, shot: None, map: WAR_MAPS[0].2.into() };
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < a.len() {
        let v = a.get(i + 1).cloned().unwrap_or_default();
        match a[i].as_str() {
            "--map" => o.map = v,
            "--join" => o.join = Some(v),
            "--room" => o.room = v,
            "--seed" => o.seed = v.parse().expect("--seed"),
            "--as" => o.who = Some(v),
            "--report" => {
                o.report = true;
                i += 1;
                continue;
            }
            "--tree" => {
                o.tree = true;
                i += 1;
                continue;
            }
            "--dye" => {
                o.dye = true;
                i += 1;
                continue;
            }
            // --ranks 势力 / 军阀 / 流派
            "--ranks" => (o.ranks, o.by) = (true, v),
            "--replay" => o.replay = Some(v),
            "--load" => o.load = Some(v),
            "--flat" => {
                o.flat = true;
                i += 1;
                continue;
            }
            "--watch" => {
                o.watch = true;
                i += 1;
                continue;
            }
            "--speed" => o.speed = v.parse().expect("--speed"),
            "--at" => o.at = v,
            "--yaw" => o.yaw = v.parse().expect("--yaw"),
            "--pitch" => o.pitch = v.parse().expect("--pitch"),
            "--zoom" => o.zoom = v.parse().expect("--zoom"),
            "--shot" => {
                o.shot = Some((v, a.get(i + 2).and_then(|x| x.parse().ok()).unwrap_or(5.0)));
                i += 1;
            }
            "--film" => {
                o.reel = Some((v, a.get(i + 2).cloned().expect("--film 分镜 输出.mp4")));
                i += 1;
            }
            x => {
                eprintln!("不认识的参数：{x}");
                std::process::exit(2);
            }
        }
        i += 2;
    }
    let view = egui::ViewportBuilder::default().with_title("Project 571 · 大地图战争");
    let view = if o.reel.is_some() { view.with_inner_size([1920.0, 1080.0]).with_decorations(false) } else { view.with_inner_size([1500.0, 950.0]).with_maximized(true) };
    let options = eframe::NativeOptions { viewport: view, ..Default::default() };
    eframe::run_native("Project 571 Nation", options, Box::new(move |cc| Ok(Box::new(App::new(cc, o)))))
}
