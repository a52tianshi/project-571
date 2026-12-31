//! 全国地图观战：500 米一格，双方各几万个假连。远看是底图加部队色块，拉近才画格子和兵牌。
//! 用法：cargo run --release --bin p571-nation -- [--map 地图文件] [--units 每方连数] [--speed 每秒几回合] [--at 城市] [--zoom 每格几像素] [--shot 文件.ppm 第几秒]
//! 地图文件 data/china.map 用 scripts/nation/pack.py 生成。
use eframe::egui::{self, epaint::Mesh, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use project571_rs::campaign::{CITY, OUTSIDE, WATER};
use project571_rs::engine::*;
use project571_rs::nation::{mock_world, MockBrain, Nation, MAP_FILE};
use project571_rs::terrain::Terrain;
use std::collections::HashMap;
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
}

struct Shared {
    shot: Mutex<Arc<Shot>>,
    playing: AtomicBool,
    /// 每秒几回合。
    speed: AtomicU32,
}

fn photograph(w: &World, engine_ms: f32) -> Shot {
    let mut s = Shot { tick: w.tick, lost: [w.blue_lost, w.red_destroyed], routing: w.routing.len(), engine_ms, over: w.win_reason.clone(), ..Default::default() };
    s.dots = w
        .units
        .iter()
        .map(|u| {
            let ((c, r), t, red) = (axial_to_offset(u.pos), tpl(u.kind), u.faction == Faction::Red);
            s.count[red as usize] += 1;
            Dot {
                col: c as u16,
                row: r as u16,
                red,
                gun: u.kind == UnitKind::Artillery,
                routing: w.is_routing(&u.id),
                marching: !u.path.is_empty(),
                dug: (u.entrench * 100 / ENTRENCH_MAX) as u8,
                strength: (u.strength / t.max_strength * 100.0).ceil() as u8,
                org: (u.morale / t.max_morale * 100.0).ceil() as u8,
                group: u.id[1..5].parse().unwrap_or(0),
                no: u.id[6..].parse().unwrap_or(0),
            }
        })
        .collect();
    s.fights = w.events.iter().map(|e| axial_to_offset(e.at)).map(|(c, r)| (c as u16, r as u16)).collect();
    s
}

fn simulate(mut w: World, shared: Arc<Shared>, ctx: egui::Context) {
    let (mut b, mut r) = (MockBrain::new(Faction::Blue), MockBrain::new(Faction::Red));
    loop {
        if !shared.playing.load(Relaxed) || w.winner.is_some() {
            std::thread::sleep(Duration::from_millis(30));
            continue;
        }
        let t = Instant::now();
        let (ob, or) = (b.plan(&w), r.plan(&w));
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
        let shot = photograph(&w, t.elapsed().as_secs_f32() * 1e3);
        *shared.shot.lock().unwrap() = Arc::new(shot);
        ctx.request_repaint();
        let beat = Duration::from_secs_f32(1.0 / shared.speed.load(Relaxed).max(1) as f32);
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
        let w = mock_world(&map, o.units, 1);
        let shared = Arc::new(Shared { shot: Mutex::new(Arc::new(photograph(&w, 0.0))), playing: AtomicBool::new(true), speed: AtomicU32::new(o.speed) });
        let (s, ctx) = (shared.clone(), cc.egui_ctx.clone());
        std::thread::spawn(move || simulate(w, s, ctx));
        let at = map.extra.cities.iter().find(|c| c.0 == o.at).map_or(Vec2::new(map.terrain.cols as f32 / 2.0, map.terrain.rows as f32 * ROW / 2.0), |c| Vec2::new(c.1 as f32, c.2 as f32 * ROW));
        App { zoom: if o.zoom > 0.0 { o.zoom } else { fit(&map.terrain) }, map, shared, at, blocks: HashMap::new(), frame: 0, picked: None, shot: o.shot, began: Instant::now(), ms: 16.0 }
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
                let size = (self.zoom * 0.9).max(1.6);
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

    fn cities(&self, ui: &egui::Ui, rect: Rect) {
        let p = ui.painter();
        for (name, c, r) in &self.map.extra.cities {
            let at = self.center(rect, *c, *r);
            if rect.contains(at) {
                p.circle(at, 3.5, Color32::WHITE, Stroke::new(1.2, Color32::BLACK));
                for (d, col) in [(Vec2::new(1.0, 1.0), Color32::from_black_alpha(200)), (Vec2::ZERO, Color32::WHITE)] {
                    p.text(at + Vec2::new(7.0, 0.0) + d, Align2::LEFT_CENTER, name, FontId::proportional(14.0), col);
                }
            }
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
                    ui.colored_label(BLUE, format!("蓝 {} 连（损失 {}）", s.count[0], s.lost[0]));
                    ui.colored_label(RED, format!("红 {} 连（损失 {}）", s.count[1], s.lost[1]));
                    ui.label(format!("交火 {} 处 · 溃退 {} 连", s.fights.len(), s.routing));
                    ui.weak(format!("一回合 {:.0} 毫秒 · 画面 {:.0} 帧", s.engine_ms, 1000.0 / self.ms.max(0.1)));
                });
                ui.weak(if s.over.is_empty() { "拖动平移，滚轮缩放，点城市名跳过去，点兵牌看属性。假部队，不是史实编制。" } else { &s.over });
                ui.horizontal_wrapped(|ui| {
                    ui.set_max_width(900.0);
                    let names: Vec<(String, i32, i32)> = self.map.extra.cities.iter().filter(|c| c.0 == "孟良崮" || self.map.extra.fronts.iter().flatten().any(|f| *f == c.0)).cloned().collect();
                    if ui.small_button("全图").clicked() {
                        self.at = Vec2::new(self.map.terrain.cols as f32 / 2.0, self.map.terrain.rows as f32 * ROW / 2.0);
                        self.zoom = fit(&self.map.terrain);
                    }
                    for (n, c, r) in names {
                        if ui.small_button(&n).clicked() {
                            self.at = Vec2::new(c as f32, r as f32 * ROW);
                            self.zoom = self.zoom.max(4.0);
                        }
                    }
                });
                if let Some(d) = self.picked.and_then(|(red, g, k)| s.dots.iter().find(|d| d.red == red && d.group == g && d.no == k)) {
                    ui.separator();
                    ui.colored_label(if d.red { RED } else { BLUE }, format!("{}{}团{}连（{}）", if d.red { "红" } else { "蓝" }, d.group + 1, d.no + 1, if d.gun { "炮兵" } else { "步兵" }));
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
        self.at -= if free { resp.drag_delta() / self.zoom } else { Vec2::ZERO };
        let (wheel, pinch, mouse) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta(), i.pointer.hover_pos()));
        if free && resp.hovered() && (wheel != 0.0 || pinch != 1.0) {
            let m = mouse.unwrap_or(rect.center()) - rect.center();
            let before = self.at + m / self.zoom;
            self.zoom = (self.zoom * (wheel * 0.004).exp() * pinch).clamp(0.05, 60.0);
            self.at = before - m / self.zoom;
        }
        self.at = self.at.clamp(Vec2::ZERO, Vec2::new(self.map.terrain.cols as f32, self.map.terrain.rows as f32 * ROW));
        if let Some(m) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
            let near = |d: &&Dot| self.center(rect, d.col as i32, d.row as i32).distance(m);
            self.picked = s.dots.iter().min_by(|a, b| near(a).total_cmp(&near(b))).filter(|d| near(d) < self.zoom.max(6.0)).map(|d| (d.red, d.group, d.no));
        }
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(40, 43, 41));
        let clip = ui.painter().clip_rect();
        ui.set_clip_rect(rect);
        if self.zoom >= HEX_ZOOM {
            self.hexes(ui, rect);
        } else {
            self.base(ui, rect);
        }
        self.lines(ui, rect);
        self.units(ui, rect, &s);
        self.cities(ui, rect);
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

/// 整张图刚好放进窗口的缩放。
fn fit(t: &Terrain) -> f32 {
    (1450.0 / t.cols as f32).min(860.0 / (t.rows as f32 * ROW))
}

struct Opts {
    map: String,
    units: usize,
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
    let mut o = Opts { units: 50_000, speed: 5, at: String::new(), zoom: 0.0, shot: None, map: MAP_FILE.into() };
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < a.len() {
        let v = a.get(i + 1).cloned().unwrap_or_default();
        match a[i].as_str() {
            "--map" => o.map = v,
            "--units" => o.units = v.parse().expect("--units"),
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
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_title("Project 571 · 大地图").with_inner_size([1500.0, 950.0]), ..Default::default() };
    eframe::run_native("Project 571 Nation", options, Box::new(move |cc| Ok(Box::new(App::new(cc, o)))))
}
