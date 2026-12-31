//! 大地图战争（500 米一格）：占县城攒人力、占工业点攒工业，攒够了手动部署新的营。半实时，可暂停、可调速。
//! 用法：cargo run --release --bin p571-nation -- [--map 地图文件] [--side blue|red|watch] [--speed 每秒几回合] [--seed 种子] [--at 城市] [--zoom 每格几像素] [--shot 文件.ppm 第几秒]
//! 地图：data/zhejiang.map（浙江，默认）、data/china.map（全国，用 scripts/nation/pack.py 生成）。
use eframe::egui::{self, epaint::Mesh, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use project571_rs::campaign::{CITY, OUTSIDE, WATER};
use project571_rs::engine::*;
use project571_rs::grand::{unit_battalion, Grand, Kind, Staff, BATTALION, CAP_DAYS, COST_IND, COST_MEN, LEVY, WIN_SHARE};
use project571_rs::nation::Nation;
use project571_rs::terrain::Terrain;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BLUE: Color32 = Color32::from_rgb(70, 135, 235);
const RED: Color32 = Color32::from_rgb(225, 65, 55);
/// 行距 / 列距。
const ROW: f32 = 0.866_025_4;
/// 底图一块多少像素。
const BLOCK: usize = 256;
/// 拉近到每格多少像素开始画格子、画兵牌。
const HEX_ZOOM: f32 = 10.0;
const CARD_ZOOM: f32 = 5.0;
/// 拉近到这么多才画各县，再远只画工业点。
const COUNTY_ZOOM: f32 = 0.5;

#[derive(Clone, Copy)]
struct Dot {
    col: u16,
    row: u16,
    red: bool,
    gun: bool,
    routing: bool,
    marching: bool,
    dug: u8,
    strength: u8,
    org: u8,
    group: u16,
    no: u8,
}

/// 模拟线程每回合交出来的一张照片。
#[derive(Default)]
struct Shot {
    tick: i32,
    dots: Vec<Dot>,
    /// 交火的格子。
    fights: Vec<(u16, u16)>,
    count: [usize; 2],
    lost: [i32; 2],
    routing: usize,
    engine_ms: f32,
    over: String,
    /// 每个资源点归谁（true = 红）、攒了多少人力。先是各县，再是各工业点，顺序同地图文件。
    owner: Vec<(bool, f32)>,
    /// 我方各军团的名字；每个营归哪个军团。
    corps: Vec<String>,
    corps_of: HashMap<u16, u8>,
    share: [f64; 2],
    income: [[f64; 2]; 2],
    industry: [f64; 2],
    raised: [u32; 2],
    news: Vec<(i32, bool, String, i32, i32)>,
    /// 我方各营的目标。
    goals: Vec<(u16, i32, i32)>,
    note: String,
}

/// 玩家在窗口里下的命令，交给模拟线程执行。
enum Cmd {
    Send(Vec<u16>, i32, i32),
    Halt(Vec<u16>),
    Release(Vec<u16>),
    Auto(bool),
    /// 在第几个县部署、编进第几军团（None = 新建一个）。
    Deploy(usize, Option<u8>),
}

struct Shared {
    shot: Mutex<Arc<Shot>>,
    cmds: Mutex<Vec<Cmd>>,
    playing: AtomicBool,
    /// 每秒几回合。
    speed: AtomicU32,
}

fn photograph(g: &mut Grand, me: Option<Faction>, staff: Option<&Staff>, note: &str, engine_ms: f32) -> Shot {
    // 亲手指挥时只画看得见的敌军
    let seen: Option<HashSet<usize>> = me.map(|f| g.world.visible_foes(f).into_iter().collect());
    let w = &g.world;
    let mut s = Shot { tick: w.tick, lost: [w.blue_lost, w.red_destroyed], routing: w.routing.len(), engine_ms, over: w.win_reason.clone(), note: note.into(), ..Default::default() };
    let show = |i: usize, u: &Unit| me.is_none_or(|f| f == u.faction) || seen.as_ref().is_some_and(|v| v.contains(&i));
    for (i, u) in w.units.iter().enumerate() {
        let ((c, r), t, red) = (axial_to_offset(u.pos), tpl(u.kind), u.faction == Faction::Red);
        s.count[red as usize] += 1;
        if show(i, u) {
            s.dots.push(Dot {
                col: c as u16,
                row: r as u16,
                red,
                gun: u.kind == UnitKind::Artillery,
                routing: w.is_routing(&u.id),
                marching: !u.path.is_empty(),
                dug: (u.entrench * 100 / ENTRENCH_MAX) as u8,
                strength: (u.strength / t.max_strength * 100.0).ceil() as u8,
                org: (u.morale / t.max_morale * 100.0).ceil() as u8,
                group: unit_battalion(&u.id),
                no: u.id[6..].parse().unwrap_or(0),
            });
        }
    }
    let known: Option<HashSet<(u16, u16)>> = me.map(|_| s.dots.iter().map(|d| (d.col, d.row)).collect());
    s.fights = w.events.iter().map(|e| axial_to_offset(e.at)).map(|(c, r)| (c as u16, r as u16)).filter(|k| known.as_ref().is_none_or(|v| v.contains(k))).collect();
    s.owner = g.sites.iter().map(|x| (x.owner == Faction::Red, x.pool as f32)).collect();
    if let Some(f) = me {
        (s.corps, s.corps_of) = (g.corps[side_no(f)].clone(), g.corps_of[side_no(f)].clone());
    }
    let both = [Faction::Blue, Faction::Red];
    (s.share, s.income) = (both.map(|f| g.share(f)), both.map(|f| g.income(f)));
    (s.industry, s.raised) = (g.industry, g.raised);
    // 占领是公开消息；部署只告诉自己人
    let open = |f: Faction, t: &str| me.is_none_or(|m| m == f) || t.starts_with("占领");
    s.news = g.news.iter().rev().filter(|n| open(n.1, &n.2)).take(6).map(|n| (n.0, n.1 == Faction::Red, n.2.clone(), axial_to_offset(n.3).0, axial_to_offset(n.3).1)).collect();
    if let Some(st) = staff {
        let mine: HashSet<u16> = s.dots.iter().filter(|d| (d.red as usize) == side_no(st.me)).map(|d| d.group).collect();
        s.goals = mine.into_iter().filter_map(|b| st.goal_of(b).map(axial_to_offset).map(|(c, r)| (b, c, r))).collect();
    }
    s
}

fn simulate(mut g: Grand, me: Option<Faction>, auto: bool, shared: Arc<Shared>, ctx: egui::Context) {
    let mut staff = [Faction::Blue, Faction::Red].map(|f| {
        let mut s = Staff::new(f, me != Some(f) || auto);
        s.deploys = me != Some(f);
        s
    });
    let mut note = String::new();
    loop {
        let t = Instant::now();
        // 暂停时也能下令
        let cmds = std::mem::take(&mut *shared.cmds.lock().unwrap());
        let ordered = !cmds.is_empty();
        if let Some(f) = me {
            let st = &mut staff[side_no(f)];
            for c in cmds {
                match c {
                    Cmd::Send(b, c, r) => {
                        let ok = st.send(&mut g, &b, offset_to_axial(c, r));
                        note = if ok == b.len() { format!("{ok} 个营出发") } else { format!("{ok} 个营出发，{} 个营走不到那里", b.len() - ok) };
                    }
                    Cmd::Halt(b) => {
                        st.halt(&mut g, &b);
                        note = format!("{} 个营原地固守", b.len());
                    }
                    Cmd::Release(b) => {
                        st.release(&b);
                        note = format!("{} 个营交回参谋", b.len());
                    }
                    Cmd::Auto(v) => st.auto = v,
                    Cmd::Deploy(i, c) => {
                        let c = c.unwrap_or_else(|| g.new_corps(f));
                        note = match g.deploy(f, i, c) {
                            Ok(b) => format!("{}部署了{b}营，编入{}", g.sites[i].name, g.corps[side_no(f)][c as usize]),
                            Err(e) => e,
                        };
                    }
                }
            }
        }
        let run = shared.playing.load(Relaxed) && g.world.winner.is_none();
        if run {
            for s in &mut staff {
                s.command(&mut g);
            }
            g.advance();
        }
        if run || ordered {
            let ms = t.elapsed().as_secs_f32() * 1e3;
            let shot = photograph(&mut g, me, me.map(|f| &staff[side_no(f)]), &note, ms);
            *shared.shot.lock().unwrap() = Arc::new(shot);
            ctx.request_repaint();
        }
        let beat = if run { Duration::from_secs_f32(1.0 / shared.speed.load(Relaxed).max(1) as f32) } else { Duration::from_millis(30) };
        std::thread::sleep(beat.saturating_sub(t.elapsed()));
    }
}

struct App {
    map: Arc<Nation>,
    shared: Arc<Shared>,
    /// 屏幕中心对着哪（列、行 × ROW），每格几像素。
    at: Vec2,
    zoom: f32,
    /// 底图块：(每像素几格的级别, 横, 纵) → 贴图、最近用到的帧。
    blocks: HashMap<(u32, i32, i32), (TextureHandle, u64)>,
    frame: u64,
    picked: Option<(bool, u16, u8)>,
    me: Option<Faction>,
    auto: bool,
    /// 选中的我方各营；正在拉的选框起点。
    chosen: HashSet<u16>,
    boxing: Option<Pos2>,
    /// 点中的资源点；部署到哪个军团（None = 新建）。
    site: Option<usize>,
    corps: Option<u8>,
    /// 势力图：每 LAND_STEP 格一个像素，存离得最近的城市；归属变了就重新上色。
    near: Vec<u16>,
    land: Option<(Vec<bool>, TextureHandle)>,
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
    fn new(cc: &eframe::CreationContext<'_>, o: Opts) -> App {
        fonts(&cc.egui_ctx);
        let map = Arc::new(Nation::load(&o.map).unwrap_or_else(|e| {
            eprintln!("读不了 {}：{e}\n先运行 scripts/nation/pack.py 生成地图，并在 rust 目录下启动。", o.map);
            std::process::exit(1)
        }));
        let mut g = Grand::new(&map, o.seed);
        let first = photograph(&mut g, o.me, None, "", 0.0);
        // 亲手指挥：先停着，看清形势、下完令再开打
        let shared = Arc::new(Shared { shot: Mutex::new(Arc::new(first)), cmds: Mutex::default(), playing: AtomicBool::new(o.me.is_none()), speed: AtomicU32::new(o.speed) });
        let (s, ctx) = (shared.clone(), cc.egui_ctx.clone());
        std::thread::spawn(move || simulate(g, o.me, false, s, ctx));
        let at = map.extra.cities.iter().find(|c| c.0 == o.at).map_or(Vec2::new(map.terrain.cols as f32 / 2.0, map.terrain.rows as f32 * ROW / 2.0), |c| Vec2::new(c.1 as f32, c.2 as f32 * ROW));
        let near = nearest(&map);
        App { zoom: if o.zoom > 0.0 { o.zoom } else { fit(&map.terrain) }, map, shared, at, blocks: HashMap::new(), frame: 0, picked: None, me: o.me, auto: false, chosen: HashSet::new(), boxing: None, site: None, corps: Some(0), near, land: None, shot: o.shot, began: Instant::now(), ms: 16.0 }
    }

    fn send(&self, c: Cmd) {
        self.shared.cmds.lock().unwrap().push(c);
    }

    /// 势力范围：每块陆地跟着离得最近的县走。
    fn territory(&mut self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let own: Vec<bool> = s.owner[..self.map.extra.counties.len()].iter().map(|o| o.0).collect();
        let (w, h) = land_size(&self.map.terrain);
        if self.land.as_ref().is_none_or(|l| l.0 != own) {
            let px = self.near.iter().map(|&k| own.get(k as usize).map_or(Color32::TRANSPARENT, |&red| (if red { RED } else { BLUE }).gamma_multiply(0.26))).collect();
            let tex = ui.ctx().load_texture("land", egui::ColorImage::new([w, h], px), egui::TextureOptions::NEAREST);
            self.land = Some((own, tex));
        }
        let k = land_step(&self.map.terrain) as f32;
        let to = Rect::from_min_max(self.screen(rect, 0.0, 0.0), self.screen(rect, w as f32 * k, h as f32 * k));
        ui.painter().image(self.land.as_ref().unwrap().1.id(), to, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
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
        rect.center() + (Vec2::new(c, r * ROW) - self.at) * self.zoom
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

    fn units(&self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let view = rect.expand(self.zoom);
        let p = ui.painter();
        let color = |red: bool| if red { RED } else { BLUE };
        let mut mesh = Mesh::default();
        for d in &s.dots {
            let at = self.center(rect, d.col as i32, d.row as i32);
            if !view.contains(at) {
                continue;
            }
            if self.zoom < CARD_ZOOM {
                // 远看：一个连一个小点，叠在一起自然成片
                let size = (self.zoom * 0.9).max(2.2);
                let c = if d.routing { color(d.red).gamma_multiply(0.45) } else { color(d.red) };
                mesh.add_colored_rect(Rect::from_center_size(at, Vec2::splat(size)), c);
                continue;
            }
            let z = self.zoom;
            let card = Rect::from_center_size(at, Vec2::new(z * 0.78, z * 0.52));
            let c = if d.routing { Color32::from_rgb(235, 235, 235) } else { color(d.red) };
            mesh.add_colored_rect(card.expand(0.06 * z), Color32::from_black_alpha(if d.dug > 0 { 90 + d.dug } else { 60 }));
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
        if self.zoom >= 16.0 {
            for d in &s.dots {
                let at = self.center(rect, d.col as i32, d.row as i32);
                if view.contains(at) {
                    let c = if d.routing { color(d.red) } else { Color32::WHITE };
                    let (z, up) = (self.zoom, Vec2::new(0.0, -0.06 * self.zoom));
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

    /// 第几个资源点：名字、列、行、数值、是不是工业点。
    fn point(&self, i: usize) -> (&str, i32, i32, f64, bool) {
        let e = &self.map.extra;
        match e.counties.get(i) {
            Some(p) => (&p.0, p.1, p.2, p.3, false),
            None => {
                let p = &e.works[i - e.counties.len()];
                (&p.0, p.1, p.2, p.3, true)
            }
        }
    }

    /// 离鼠标最近的资源点（12 像素以内，只算画出来的）。
    fn point_at(&self, rect: Rect, m: Pos2) -> Option<usize> {
        let n = self.map.extra.counties.len();
        let from = if self.zoom >= COUNTY_ZOOM { 0 } else { n };
        (from..n + self.map.extra.works.len())
            .map(|i| {
                let p = self.point(i);
                (self.center(rect, p.1, p.2).distance(m), i)
            })
            .filter(|d| d.0 < 12.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|d| d.1)
    }

    /// 圆 = 县（人力），方 = 工业点；大小看数值，颜色看归谁。县下面的小条是攒了多少人力。
    /// 名字太挤就先写大的；远看只画工业点。
    fn cities(&self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let p = ui.painter();
        let n = self.map.extra.counties.len();
        let all = self.zoom >= COUNTY_ZOOM;
        let mut order: Vec<(f64, usize)> = (if all { 0 } else { n }..n + self.map.extra.works.len())
            .filter(|&i| rect.expand(40.0).contains(self.center(rect, self.point(i).1, self.point(i).2)))
            .map(|i| (if i < n { self.point(i).3 } else { self.point(i).3 / 12.0 }, i))
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut used: Vec<Rect> = Vec::new();
        let grow = (self.zoom * 1.5).clamp(0.7, 1.6);
        for (w, i) in order {
            let (name, c, r, v, works) = self.point(i);
            let at = self.center(rect, c, r);
            let color = if s.owner[i].0 { RED } else { BLUE };
            let size = ((w as f32).sqrt() * 0.34 * grow).clamp(2.4, 10.0);
            let edge = if self.site == Some(i) { Stroke::new(3.0, Color32::YELLOW) } else { Stroke::new(1.2, Color32::WHITE) };
            if works {
                p.rect(Rect::from_center_size(at, Vec2::splat(size * 1.7)), 0.0, color, edge, egui::StrokeKind::Outside);
            } else {
                p.circle(at, size, color, edge);
                // 人力进度条：只看得见自己的
                if self.me.is_none_or(|f| (f == Faction::Red) == s.owner[i].0) {
                    let bar = Rect::from_min_size(at + Vec2::new(-11.0, size + 3.0), Vec2::new(22.0, 4.0));
                    let full = (s.owner[i].1 / (v * CAP_DAYS) as f32).clamp(0.0, 1.0);
                    p.rect_filled(bar, 0.0, Color32::from_black_alpha(170));
                    p.rect_filled(Rect::from_min_size(bar.min, Vec2::new(22.0 * full, 4.0)), 0.0, if full > 0.99 { Color32::from_rgb(255, 190, 60) } else { Color32::from_rgb(120, 230, 120) });
                }
            }
            let label = match (works, self.zoom >= 1.6) {
                (true, true) => format!("{name}工业 {v:.0}"),
                (false, true) => format!("{name} {v:.0}万"),
                (true, false) if all => continue,
                _ => name.to_string(),
            };
            let g = p.layout_no_wrap(label, FontId::proportional(13.0), Color32::WHITE);
            let spot = Rect::from_min_size(at + Vec2::new(size + 4.0, -g.size().y / 2.0), g.size());
            if used.iter().all(|u| !u.intersects(spot)) {
                p.galley_with_override_text_color(spot.min + Vec2::splat(1.0), g.clone(), Color32::from_black_alpha(210));
                p.galley(spot.min, g, Color32::WHITE);
                used.push(spot.expand(2.0));
            }
        }
        // 部署范围：点中自己的县时，画出能抽人力的一圈
        if let Some(i) = self.site.filter(|&i| i < n && self.me.is_some_and(|f| (f == Faction::Red) == s.owner[i].0)) {
            let (_, c, r, ..) = self.point(i);
            p.circle_stroke(self.center(rect, c, r), LEVY as f32 * self.zoom, Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 225, 80, 150)));
        }
    }

    /// 在第 `i` 个县部署能用上的人力。
    fn men_near(&self, s: &Shot, i: usize) -> f32 {
        let at = |i: usize| offset_to_axial(self.point(i).1, self.point(i).2);
        (0..self.map.extra.counties.len()).filter(|&k| s.owner[k].0 == s.owner[i].0 && hex_distance(at(k), at(i)) <= LEVY).map(|k| s.owner[k].1).sum()
    }

    /// 中等远近：每个营一块小兵牌，挤在一起就往下错开。返回 (营, 红方, 位置, 连数, 有没有溃退的)。
    fn flags(&self, rect: Rect, s: &Shot) -> Vec<(u16, bool, Rect, usize, bool)> {
        if !(COUNTY_ZOOM..CARD_ZOOM).contains(&self.zoom) {
            return Vec::new();
        }
        let mut sum: std::collections::BTreeMap<(bool, u16), (Vec2, usize, usize)> = Default::default();
        for d in &s.dots {
            let e = sum.entry((d.red, d.group)).or_default();
            *e = (e.0 + self.center(rect, d.col as i32, d.row as i32).to_vec2(), e.1 + 1, e.2 + d.routing as usize);
        }
        let mut used: HashMap<(i32, i32), Vec<Rect>> = HashMap::new();
        let mut out = Vec::new();
        for ((red, b), (at, n, rout)) in sum {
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
            out.push((b, red, r, n, rout * 2 > n));
        }
        out
    }

    fn draw_flags(&self, ui: &egui::Ui, flags: &[(u16, bool, Rect, usize, bool)]) {
        let p = ui.painter();
        for &(b, red, r, n, rout) in flags {
            let mine = self.me.is_some_and(|f| (f == Faction::Red) == red);
            let side = if red { RED } else { BLUE };
            let (fill, ink) = if rout { (Color32::from_gray(235), side) } else { (side, Color32::WHITE) };
            let edge = if mine && self.chosen.contains(&b) { Stroke::new(2.0, Color32::from_rgb(255, 225, 80)) } else { Stroke::new(1.0, Color32::BLACK) };
            p.rect(r, 0.0, fill, edge, egui::StrokeKind::Outside);
            p.text(r.center(), Align2::CENTER_CENTER, n, FontId::proportional(10.0), ink);
        }
    }

    /// 选中的营：描边、目标线。
    fn selection(&self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let Some(me) = self.me.map(|f| f == Faction::Red) else { return };
        let (p, gold) = (ui.painter(), Color32::from_rgb(255, 225, 80));
        let mut mid: HashMap<u16, (Vec2, f32)> = HashMap::new();
        for d in s.dots.iter().filter(|d| d.red == me && self.chosen.contains(&d.group)) {
            let at = self.center(rect, d.col as i32, d.row as i32);
            if self.zoom >= CARD_ZOOM {
            p.rect_stroke(Rect::from_center_size(at, Vec2::new(0.9, 0.66) * self.zoom.max(4.0)), 0.0, Stroke::new(1.4, gold), egui::StrokeKind::Outside);
            }
            let e = mid.entry(d.group).or_default();
            *e = (e.0 + at.to_vec2(), e.1 + 1.0);
        }
        for (b, c, r) in &s.goals {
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
                    let on = self.shared.playing.load(Relaxed);
                    if ui.button(if on { "暂停" } else { "播放" }).clicked() {
                        self.shared.playing.store(!on, Relaxed);
                    }
                    for v in [2, 5, 10, 60] {
                        if ui.selectable_label(self.shared.speed.load(Relaxed) == v, if v == 60 { "最快".into() } else { format!("{v} 回合/秒") }).clicked() {
                            self.shared.speed.store(v, Relaxed);
                        }
                    }
                    let min = s.tick as i64 * SECONDS_PER_TICK as i64 / 60;
                    ui.strong(format!("第 {} 天 {:02}:{:02}", min / 1440 + 1, min / 60 % 24, min % 60));
                    ui.label(if is_night(s.tick) { "夜" } else { "昼" });
                    ui.weak(format!("一回合 {:.0} 毫秒 · 画面 {:.0} 帧", s.engine_ms, 1000.0 / self.ms.max(0.1)));
                    if ui.small_button("全图").clicked() {
                        self.at = Vec2::new(self.map.terrain.cols as f32 / 2.0, self.map.terrain.rows as f32 * ROW / 2.0);
                        self.zoom = fit(&self.map.terrain);
                    }
                });
                // 资源对比条：两头各有一条胜利线
                let (bar, _) = ui.allocate_exact_size(Vec2::new(760.0, 16.0), Sense::hover());
                let cut = bar.left() + bar.width() * s.share[0] as f32;
                ui.painter().rect_filled(bar, 0.0, RED);
                ui.painter().rect_filled(Rect::from_min_max(bar.min, Pos2::new(cut, bar.bottom())), 0.0, BLUE);
                for v in [WIN_SHARE, 1.0 - WIN_SHARE] {
                    let x = bar.left() + bar.width() * v as f32;
                    ui.painter().vline(x, bar.y_range(), Stroke::new(2.0, Color32::WHITE));
                }
                ui.painter().text(bar.center(), Align2::CENTER_CENTER, format!("控制资源 蓝 {:.0}% : 红 {:.0}%（到 {:.0}% 获胜）", s.share[0] * 100.0, s.share[1] * 100.0, WIN_SHARE * 100.0), FontId::proportional(12.0), Color32::WHITE);
                for k in 0..2 {
                    let mine = self.me.is_none_or(|f| side_no(f) == k);
                    let (c, n) = [(BLUE, "蓝"), (RED, "红")][k];
                    let army = if mine { format!("{} 连 · 工业库存 {:.0}（够 {:.0} 个营）· 已部署 {} 营 · ", s.count[k], s.industry[k], (s.industry[k] / COST_IND).floor(), s.raised[k]) } else { String::new() };
                    ui.colored_label(c, format!("{n}{}：{army}每天产人力 {:.0}、工业 {:.0} · 损失 {} 连", if self.me.is_some() && mine { "（你）" } else { "" }, s.income[k][0], s.income[k][1], s.lost[k]));
                }
                if !s.over.is_empty() {
                    ui.strong(&s.over);
                }
                if self.me.is_some() {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut self.auto, "闲着的营交给参谋自动指挥").changed() {
                            self.send(Cmd::Auto(self.auto));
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
                    ui.weak("左键点选一个营的兵牌（牌上是剩几个连；⌘/Ctrl 加选），Shift+左键拖动框选，右键派去目标，点自己的县可以部署；左键拖动平移，滚轮缩放，空格暂停。");
                } else {
                    ui.weak("观战。左键拖动平移，滚轮缩放，空格暂停，点城市或兵牌看详情。");
                }
                for (t, red, what, c, r) in &s.news {
                    let min = *t as i64 * SECONDS_PER_TICK as i64 / 60;
                    let line = egui::RichText::new(format!("第{}天{:02}:{:02} {}{what}", min / 1440 + 1, min / 60 % 24, min % 60, if *red { "红方" } else { "蓝方" })).color(if *red { RED } else { BLUE }).small();
                    if ui.add(egui::Label::new(line).sense(Sense::click())).clicked() {
                        self.at = Vec2::new(*c as f32, *r as f32 * ROW);
                        self.zoom = self.zoom.max(4.0);
                    }
                }
                if self.me.is_some() && !s.corps.is_empty() {
                    // 军团：点一下选中整个军团
                    ui.horizontal_wrapped(|ui| {
                        ui.set_max_width(760.0);
                        for (c, name) in s.corps.iter().enumerate() {
                            let b: HashSet<u16> = s.dots.iter().filter(|d| Some(d.red) == self.me.map(|f| f == Faction::Red) && s.corps_of.get(&d.group) == Some(&(c as u8))).map(|d| d.group).collect();
                            if ui.selectable_label(!b.is_empty() && b.is_subset(&self.chosen), format!("{name} {}营", b.len())).clicked() {
                                self.chosen = b;
                                self.corps = Some(c as u8);
                            }
                        }
                    });
                }
                if let Some(i) = self.site {
                    let (n, _, _, v, works) = self.point(i);
                    let (n, who) = (n.to_string(), if s.owner[i].0 { "红方" } else { "蓝方" });
                    let mine = self.me.is_none_or(|f| (f == Faction::Red) == s.owner[i].0);
                    ui.separator();
                    if works {
                        ui.strong(format!("{n}工业点（{who}）"));
                        ui.label(format!("GDP {v:.0} 亿元，每天产 {v:.0} 工业，直接进全国总库"));
                    } else {
                        ui.strong(format!("{n}（{}，{who}）", self.map.extra.counties[i].4));
                        let (have, cap) = (s.owner[i].1, (v * CAP_DAYS) as f32);
                        ui.label(format!("人口 {v:.0} 万，每天攒 {v:.0} 人力"));
                        if mine {
                            ui.add(egui::ProgressBar::new(have / cap).desired_width(300.0).text(format!("本县人力 {have:.0} / {cap:.0}")));
                        }
                    }
                    if self.me.is_some() && mine && !works {
                        let (near, side) = (self.men_near(s, i), side_no(self.me.unwrap()));
                        ui.add(egui::ProgressBar::new((near / COST_MEN as f32).min(1.0)).desired_width(300.0).text(format!("附近 {} 公里人力 {near:.0} / {COST_MEN:.0}", LEVY / 2)));
                        ui.add(egui::ProgressBar::new((s.industry[side] / COST_IND).min(1.0) as f32).desired_width(300.0).text(format!("全国工业 {:.0} / {COST_IND:.0}", s.industry[side])));
                        ui.horizontal(|ui| {
                            let name = self.corps.and_then(|c| s.corps.get(c as usize)).cloned().unwrap_or_else(|| "新建军团".into());
                            egui::ComboBox::from_id_salt("corps").selected_text(name).show_ui(ui, |ui| {
                                for (c, name) in s.corps.iter().enumerate() {
                                    ui.selectable_value(&mut self.corps, Some(c as u8), name);
                                }
                                ui.selectable_value(&mut self.corps, None, "新建军团");
                            });
                            let ready = near as f64 >= COST_MEN && s.industry[side] >= COST_IND;
                            if ui.add_enabled(ready, egui::Button::new(format!("部署一个营（{BATTALION} 个连）"))).clicked() {
                                self.send(Cmd::Deploy(i, self.corps));
                            }
                        });
                    }
                }
                if let Some(d) = self.picked.and_then(|(red, g, k)| s.dots.iter().find(|d| d.red == red && d.group == g && d.no == k)) {
                    ui.separator();
                    ui.colored_label(if d.red { RED } else { BLUE }, format!("{}{}营{}连（{}）", if d.red { "红" } else { "蓝" }, d.group, d.no + 1, if d.gun { "炮兵" } else { "步兵" }));
                    ui.label(format!("兵力 {}% · 组织度 {}% · 战壕 {}% · {}", d.strength, d.org, d.dug, if d.routing { "溃退中" } else if d.marching { "行军中" } else { "停着" }));
                }
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame += 1;
        self.ms = self.ms * 0.95 + ui.input(|i| i.unstable_dt) * 1e3 * 0.05;
        let s = self.shared.shot.lock().unwrap().clone();
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        // 等着截图的时候不听鼠标
        let free = self.shot.is_none();
        let (wheel, pinch, mouse, shift, cmd) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta(), i.pointer.hover_pos(), i.modifiers.shift, i.modifiers.command));
        let red = self.me.map(|f| f == Faction::Red);
        if free && red.is_some() && shift && resp.drag_started_by(egui::PointerButton::Primary) {
            self.boxing = ui.input(|i| i.pointer.press_origin());
        }
        if self.boxing.is_none() && free {
            self.at -= resp.drag_delta() / self.zoom;
        }
        if let Some(a) = self.boxing.filter(|_| ui.input(|i| i.pointer.any_released())) {
            let zone = Rect::from_two_pos(a, mouse.unwrap_or(a));
            self.chosen = s.dots.iter().filter(|d| Some(d.red) == red && zone.contains(self.center(rect, d.col as i32, d.row as i32))).map(|d| d.group).collect();
            self.boxing = None;
        }
        let (space, hold, back) = ui.input(|i| (i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::H), i.key_pressed(egui::Key::Y)));
        if space {
            self.shared.playing.fetch_xor(true, Relaxed);
        }
        let live: HashSet<u16> = s.dots.iter().filter(|d| Some(d.red) == red).map(|d| d.group).collect();
        self.chosen.retain(|b| live.contains(b));
        let chosen: Vec<u16> = self.chosen.iter().copied().collect();
        if !chosen.is_empty() {
            if hold {
                self.send(Cmd::Halt(chosen.clone()));
            } else if back {
                self.send(Cmd::Release(chosen.clone()));
            }
            if let Some(m) = resp.interact_pointer_pos().filter(|_| resp.secondary_clicked()) {
                // 点在资源点附近就直接去那个点
                let near = self.point_at(rect, m).map(|i| (self.point(i).1, self.point(i).2));
                let v = (m - rect.center()) / self.zoom + self.at;
                let row = (v.y / ROW) as i32;
                let (c, r) = near.map_or(((v.x - 0.5 * (row & 1) as f32) as i32, row), |n| n);
                self.send(Cmd::Send(chosen, c, r));
            }
        }
        if free && resp.hovered() && (wheel != 0.0 || pinch != 1.0) {
            let m = mouse.unwrap_or(rect.center()) - rect.center();
            let before = self.at + m / self.zoom;
            self.zoom = (self.zoom * (wheel * 0.004).exp() * pinch).clamp(0.05, 60.0);
            self.at = before - m / self.zoom;
        }
        self.at = self.at.clamp(Vec2::ZERO, Vec2::new(self.map.terrain.cols as f32, self.map.terrain.rows as f32 * ROW));
        let flags = self.flags(rect, &s);
        if let Some(m) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
            let near = |d: &&Dot| self.center(rect, d.col as i32, d.row as i32).distance(m);
            self.picked = s.dots.iter().min_by(|a, b| near(a).total_cmp(&near(b))).filter(|d| near(d) < self.zoom.max(6.0)).map(|d| (d.red, d.group, d.no));
            if let Some(f) = flags.iter().rev().find(|f| f.2.contains(m)) {
                self.picked = s.dots.iter().find(|d| d.red == f.1 && d.group == f.0).map(|d| (d.red, d.group, d.no));
            }
            match self.picked.filter(|p| Some(p.0) == red) {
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
            self.site = self.point_at(rect, m);
        }
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(40, 43, 41));
        let clip = ui.painter().clip_rect();
        ui.set_clip_rect(rect);
        if self.zoom >= HEX_ZOOM {
            self.hexes(ui, rect);
        } else {
            self.base(ui, rect);
        }
        self.territory(ui, rect, &s);
        self.lines(ui, rect);
        let close = self.zoom >= CARD_ZOOM;
        if close {
            self.cities(ui, rect, &s);
        }
        self.units(ui, rect, &s);
        if !close {
            self.cities(ui, rect, &s);
        }
        self.draw_flags(ui, &flags);
        self.selection(ui, rect, &s);
        ui.set_clip_rect(clip);
        self.panel(ui, &s);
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

/// 每个像素离哪个县最近；水面、界外不算。
fn nearest(map: &Nation) -> Vec<u16> {
    let (t, k) = (&map.terrain, land_step(&map.terrain));
    let (w, h) = land_size(t);
    let mut out = vec![u16::MAX; w * h];
    let rows = h.div_ceil(8);
    std::thread::scope(|s| {
        for (n, part) in out.chunks_mut(rows * w).enumerate() {
            s.spawn(move || {
                for (i, px) in part.iter_mut().enumerate() {
                    let (c, r) = ((i % w * k + k / 2) as i32, ((n * rows + i / w) * k + k / 2) as i32);
                    if !matches!(t.ground_map()[r as usize * t.cols as usize + c as usize], WATER | OUTSIDE) {
                        let d = |p: &(String, i32, i32, f64, String)| ((p.1 - c) as f32).hypot((p.2 - r) as f32 * ROW);
                        *px = map.extra.counties.iter().enumerate().min_by(|a, b| d(a.1).total_cmp(&d(b.1))).map_or(u16::MAX, |x| x.0 as u16);
                    }
                }
            });
        }
    });
    out
}

/// 整张图刚好放进窗口的缩放。
fn fit(t: &Terrain) -> f32 {
    (1450.0 / t.cols as f32).min(860.0 / (t.rows as f32 * ROW))
}

struct Opts {
    map: String,
    me: Option<Faction>,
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
    let mut o = Opts { me: None, seed: project571_rs::engine::random_u64() % 1_000_000, speed: 5, at: String::new(), zoom: 0.0, shot: None, map: "data/zhejiang.map".into() };
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < a.len() {
        let v = a.get(i + 1).cloned().unwrap_or_default();
        match a[i].as_str() {
            "--map" => o.map = v,
            "--seed" => o.seed = v.parse().expect("--seed"),
            "--side" => {
                o.me = match v.as_str() {
                    "blue" => Some(Faction::Blue),
                    "red" => Some(Faction::Red),
                    _ => None,
                }
            }
            "--speed" => o.speed = v.parse().expect("--speed"),
            "--at" => o.at = v,
            "--zoom" => o.zoom = v.parse().expect("--zoom"),
            "--shot" => {
                o.shot = Some((v, a.get(i + 2).and_then(|x| x.parse().ok()).unwrap_or(5.0)));
                i += 1;
            }
            x => {
                eprintln!("不认识的参数：{x}");
                std::process::exit(2);
            }
        }
        i += 2;
    }
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_title("Project 571 · 大地图战争").with_inner_size([1500.0, 950.0]), ..Default::default() };
    eframe::run_native("Project 571 Nation", options, Box::new(move |cc| Ok(Box::new(App::new(cc, o)))))
}
