//! 浙江战争（500 米一格）：每个县城是一个独立势力。占城插旗、攒人力和工业，攒够了手动部署新的营。半实时，可暂停、可调速。
//! 用法：cargo run --release --bin p571-nation -- [--as 县名 | --watch] [--report 一开始就打开战报] [--speed 每秒几回合] [--seed 种子] [--join 服务器地址 --room 暗号] [--at 县名] [--zoom 每格几像素] [--shot 文件.ppm 第几秒] [--map 地图文件]
//! 不写 --as 就先在地图上挑一个县。
use eframe::egui::{self, epaint::Mesh, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use project571_rs::campaign::{CITY, OUTSIDE, WATER};
use project571_rs::engine::*;
use project571_rs::grand::{men_cap, BATTALION, CENTER, COST_IND, COST_MEN, FLAG_HOURS, LEVY, MILITIA, MILITIA_SIZE, WIN_SHARE};
use project571_rs::room::{self, Cmd, Dot, Mail, Shot};
use project571_rs::nation::Nation;
use project571_rs::terrain::Terrain;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

const GOLD: Color32 = Color32::from_rgb(255, 225, 80);

/// 每个势力一个颜色：色相按黄金分割跳，编号挨着的也分得开。
fn power_color(k: u8) -> Color32 {
    let (sat, val) = [(0.72, 0.86), (0.55, 0.74), (0.85, 0.66)][k as usize % 3];
    egui::epaint::Hsva::new((k as f32 * 0.618_034) % 1.0, sat, val, 1.0).into()
}

/// 盾牌图标 = 保安团。`r` 是半高。
fn shield(p: &egui::Painter, c: Pos2, r: f32, fill: Color32, edge: Stroke) {
    let pts = [(-0.85, -0.9), (0.85, -0.9), (0.85, 0.1), (0.5, 0.65), (0.0, 1.0), (-0.5, 0.65), (-0.85, 0.1)];
    p.add(egui::Shape::convex_polygon(pts.iter().map(|&(x, y)| c + Vec2::new(x, y) * r).collect(), fill, edge));
}

/// 第几天几点。
fn clock(tick: i32) -> String {
    let min = tick as i64 * SECONDS_PER_TICK as i64 / 60;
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

struct App {
    map: Arc<Nation>,
    mail: Arc<Mail>,
    /// 屏幕中心对着哪（列、行 × ROW），每格几像素。
    at: Vec2,
    zoom: f32,
    /// 底图块：(每像素几格的级别, 横, 纵) → 贴图、最近用到的帧。
    blocks: HashMap<(u32, i32, i32), (TextureHandle, u64)>,
    frame: u64,
    picked: Option<(u8, u16, u8)>,
    me: Option<Faction>,
    /// 全程战报：回合、谁、什么事、在哪。`seen` 用来去重。
    diary: Vec<(i32, u8, String, i32, i32)>,
    seen: HashSet<(i32, u8, String)>,
    report: bool,
    /// 战报存到哪了。
    saved: Option<String>,
    /// 战报只看征兵。
    only_raise: bool,
    /// 还在挑县；联机时填的服务器和暗号。
    choosing: bool,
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
    corps: Option<u8>,
    /// 势力图：每 LAND_STEP 格一个像素，存离得最近的县；归属变了就重新上色。
    near: Vec<u16>,
    land: Option<(Vec<u8>, TextureHandle)>,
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
        let near = nearest(&map);
        let look = find(&o.at).or(who).map(|i| &map.extra.counties[i]);
        let at = look.map_or(Vec2::new(map.terrain.cols as f32 / 2.0, map.terrain.rows as f32 * ROW / 2.0), |c| Vec2::new(c.1 as f32, c.2 as f32 * ROW));
        let mail = room::solo(&map, None, o.seed, o.speed, o.watch);
        let zoom = if o.zoom > 0.0 { o.zoom } else { fit(&map.terrain) };
        let mut app = App { zoom, map, mail, error: None, online: false, room: o.room, at, blocks: HashMap::new(), frame: 0, picked: None, me: None, diary: Vec::new(), seen: HashSet::new(), report: o.report, saved: None, only_raise: false, choosing: !o.watch && who.is_none(), server: o.join.unwrap_or_default(), seed: o.seed, speed: o.speed, auto: false, chosen: HashSet::new(), boxing: None, site: None, corps: Some(0), near, land: None, shot: o.shot, began: Instant::now(), ms: 16.0 };
        if let Some(k) = who {
            app.start(k);
        }
        app
    }

    /// 就当第 `k` 个县的势力：填了服务器就联机，没填就单机。
    fn start(&mut self, k: usize) {
        let (me, addr) = (Faction(k as u8), self.server.trim().to_string());
        self.online = !addr.is_empty();
        let mail = if self.online { room::join(&self.map, &addr, self.room.trim(), me) } else { Ok(room::solo(&self.map, Some(me), self.seed, self.speed, false)) };
        match mail {
            Ok(m) => {
                let c = &self.map.extra.counties[k];
                (self.at, self.zoom) = (Vec2::new(c.1 as f32, c.2 as f32 * ROW), self.zoom.max(2.6));
                (self.mail, self.me, self.choosing, self.error, self.site, self.land) = (m, Some(me), false, None, None, None);
                self.diary.clear();
                self.seen.clear();
            }
            Err(e) => self.error = Some(format!("进不了 {addr} 的房间“{}”：{e}", self.room)),
        }
    }

    /// 势力叫什么。
    fn name(&self, k: u8) -> String {
        self.map.power_name(k as usize)
    }

    fn send(&self, c: Cmd) {
        self.mail.send(c);
    }

    /// 势力范围：每块陆地跟着离得最近的县走。
    fn territory(&mut self, ui: &egui::Ui, rect: Rect, s: &Shot) {
        let own: Vec<u8> = s.towns.iter().map(|t| t.owner).collect();
        let (w, h) = land_size(&self.map.terrain);
        if self.land.as_ref().is_none_or(|l| l.0 != own) {
            let px = self.near.iter().map(|&k| own.get(k as usize).map_or(Color32::TRANSPARENT, |&k| power_color(k).gamma_multiply(if self.me == Some(Faction(k)) { 0.52 } else { 0.36 }))).collect();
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
        let mut mesh = Mesh::default();
        for d in &s.dots {
            let at = self.center(rect, d.col as i32, d.row as i32);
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
            let z = self.zoom;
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
        for d in s.dots.iter().filter(|d| d.group >= MILITIA) {
            let at = self.center(rect, d.col as i32, d.row as i32);
            if view.contains(at) {
                shield(p, at - Vec2::new(0.0, self.zoom * 0.05), self.zoom * 0.17, Color32::WHITE, Stroke::new(1.0, power_color(d.who)));
            }
        }
        if self.zoom >= 16.0 {
            for d in s.dots.iter().filter(|d| d.group < MILITIA) {
                let at = self.center(rect, d.col as i32, d.row as i32);
                if view.contains(at) {
                    let c = if d.routing { power_color(d.who) } else { Color32::WHITE };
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
        let grow = (self.zoom * 1.5).clamp(0.7, 1.6);
        for i in order {
            let (t, c) = (&s.towns[i], &towns[i]);
            let at = self.center(rect, c.1, c.2);
            let size = ((c.3 as f32).sqrt() * 0.42 * grow).clamp(3.0, 10.0);
            let edge = if self.site == Some(i) { Stroke::new(3.0, GOLD) } else { Stroke::new(1.2, Color32::WHITE) };
            p.circle(at, size, power_color(t.owner), edge);
            let bar = |y: f32, full: f32, color: Color32| {
                let b = Rect::from_min_size(at + Vec2::new(-11.0, size + y), Vec2::new(22.0, 4.0));
                p.rect_filled(b, 0.0, Color32::from_black_alpha(190));
                p.rect_filled(Rect::from_min_size(b.min, Vec2::new(22.0 * full.clamp(0.0, 1.0), 4.0)), 0.0, color);
            };
            if self.me == Some(Faction(t.owner)) {
                let full = t.pool / men_cap(c.3) as f32;
                bar(3.0, full, if full > 0.99 { Color32::from_rgb(255, 190, 60) } else { Color32::from_rgb(120, 230, 120) });
            }
            if let Some((who, full)) = t.flag {
                bar(8.0, full, power_color(who));
                let pole = at + Vec2::new(size * 0.6, -size);
                p.line_segment([pole, pole - Vec2::new(0.0, 16.0)], Stroke::new(1.6, Color32::WHITE));
                p.rect(Rect::from_min_size(pole - Vec2::new(0.0, 16.0), Vec2::new(13.0, 8.0)), 0.0, power_color(who), Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Outside);
            }
            let label = if self.zoom >= 1.6 { format!("{} {:.0}万", c.0, c.3) } else { c.0.clone() };
            let g = p.layout_no_wrap(label, FontId::proportional(13.0), Color32::WHITE);
            let spot = Rect::from_min_size(at + Vec2::new(size + 4.0, -g.size().y / 2.0), g.size());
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
        if let Some(c) = self.site.filter(|&i| self.me == Some(Faction(s.towns[i].owner))).map(|i| &towns[i]) {
            p.circle_stroke(self.center(rect, c.1, c.2), LEVY as f32 * self.zoom, Stroke::new(1.5, GOLD.gamma_multiply(0.6)));
        }
    }

    /// 在第 `i` 个县部署能用上的人力。
    fn men_near(&self, s: &Shot, i: usize) -> f32 {
        let at = |i: usize| self.map.towns[i][0];
        (0..s.towns.len()).filter(|&k| s.towns[k].owner == s.towns[i].owner && hex_distance(at(k), at(i)) <= LEVY).map(|k| s.towns[k].pool).sum()
    }

    /// 中等远近：每个营一块小兵牌，挤在一起就往下错开。返回 (营, 势力, 位置, 连数, 是不是大半在溃退)。
    fn flags(&self, rect: Rect, s: &Shot) -> Vec<(u16, u8, Rect, usize, bool)> {
        if !(COUNTY_ZOOM..CARD_ZOOM).contains(&self.zoom) {
            return Vec::new();
        }
        let mut sum: std::collections::BTreeMap<(u8, u16), (Vec2, usize, usize)> = Default::default();
        for d in s.dots.iter().filter(|d| d.group < MILITIA || self.zoom >= 2.4) {
            let e = sum.entry((d.who, d.group)).or_default();
            *e = (e.0 + self.center(rect, d.col as i32, d.row as i32).to_vec2(), e.1 + 1, e.2 + d.routing as usize);
        }
        let mut used: HashMap<(i32, i32), Vec<Rect>> = HashMap::new();
        let mut out = Vec::new();
        for ((who, b), (at, n, rout)) in sum {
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
            out.push((b, who, r, n, rout * 2 > n));
        }
        out
    }

    fn draw_flags(&self, ui: &egui::Ui, flags: &[(u16, u8, Rect, usize, bool)]) {
        let p = ui.painter();
        for &(b, who, r, n, rout) in flags {
            let mine = self.me == Some(Faction(who));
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
        let Some(me) = self.me.map(|f| f.0) else { return };
        let (p, gold) = (ui.painter(), GOLD);
        let mut mid: HashMap<u16, (Vec2, f32)> = HashMap::new();
        for d in s.dots.iter().filter(|d| d.who == me && self.chosen.contains(&d.group)) {
            let at = self.center(rect, d.col as i32, d.row as i32);
            if self.zoom >= CARD_ZOOM {
            p.rect_stroke(Rect::from_center_size(at, Vec2::new(0.9, 0.66) * self.zoom.max(4.0)), 0.0, Stroke::new(1.4, gold), egui::StrokeKind::Outside);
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
                    for v in [2, 5, 10, 60] {
                        if ui.selectable_label(s.speed == v, if v == 60 { "最快".into() } else { format!("{v} 回合/秒") }).clicked() {
                            self.send(Cmd::Speed(v));
                        }
                    }
                    let min = s.tick as i64 * SECONDS_PER_TICK as i64 / 60;
                    ui.strong(format!("第 {} 天 {:02}:{:02}", min / 1440 + 1, min / 60 % 24, min % 60));
                    ui.label(if is_night(s.tick) { "夜" } else { "昼" });
                    ui.weak(format!("一回合 {:.0} 毫秒 · 画面 {:.0} 帧", s.engine_ms, 1000.0 / self.ms.max(0.1)));
                    if !self.choosing && ui.selectable_label(self.report, "战报").clicked() {
                        self.report = !self.report;
                    }
                    if ui.small_button("全图").clicked() {
                        self.at = Vec2::new(self.map.terrain.cols as f32 / 2.0, self.map.terrain.rows as f32 * ROW / 2.0);
                        self.zoom = fit(&self.map.terrain);
                    }
                });
                if self.choosing {
                    return self.choose(ui, s);
                }
                // 前几名各占多少资源，竖线是胜利线
                let mut top: Vec<usize> = (0..s.powers.len()).filter(|&k| s.powers[k].share > 0.0).collect();
                top.sort_by(|&a, &b| s.powers[b].share.total_cmp(&s.powers[a].share).then(a.cmp(&b)));
                let (bar, _) = ui.allocate_exact_size(Vec2::new(760.0, 16.0), Sense::hover());
                let mut x = bar.left();
                for &k in &top {
                    let w = bar.width() * s.powers[k].share;
                    ui.painter().rect_filled(Rect::from_min_size(Pos2::new(x, bar.top()), Vec2::new(w, 16.0)), 0.0, power_color(k as u8));
                    if w > 60.0 {
                        ui.painter().text(Pos2::new(x + w / 2.0, bar.center().y), Align2::CENTER_CENTER, format!("{} {:.0}%", self.name(k as u8), s.powers[k].share * 100.0), FontId::proportional(12.0), Color32::WHITE);
                    }
                    x += w;
                }
                ui.painter().vline(bar.left() + bar.width() * WIN_SHARE as f32, bar.y_range(), Stroke::new(2.0, Color32::WHITE));
                ui.horizontal(|ui| {
                    ui.label(format!("还剩 {} 家，谁先控制 {:.0}% 的资源谁赢。", s.powers.iter().filter(|p| p.alive).count(), WIN_SHARE * 100.0));
                    for &k in top.iter().take(6) {
                        ui.colored_label(power_color(k as u8), format!("{} {:.0}%（{} 城）", self.name(k as u8), s.powers[k].share * 100.0, s.powers[k].towns));
                    }
                });
                if let Some(f) = self.me {
                    let (b, v) = (&s.books, &s.powers[f.0 as usize]);
                    ui.colored_label(GOLD, format!("{}（你）：{} 城，{:.1}% 资源 · {} 连 · 工业库存 {:.0}（够 {:.0} 个营）· 每天产人力 {:.0}、工业 {:.0} · 已部署 {} 营 · 损失 {} 连", self.name(f.0), v.towns, v.share * 100.0, b.units, b.industry, (b.industry / COST_IND).floor(), b.income[0], b.income[1], b.raised, b.lost));
                    if !v.alive {
                        ui.colored_label(Color32::from_rgb(255, 120, 90), "你的势力已经覆灭。");
                    }
                }
                if self.online {
                    let others: Vec<String> = s.powers.iter().enumerate().filter(|(k, _)| self.me != Some(Faction(*k as u8))).filter_map(|(k, p)| p.player.map(|on| format!("{}{}", self.name(k as u8), if on { "" } else { "（掉线）" }))).collect();
                    let who = if others.is_empty() { "还没有别的玩家，让朋友填同样的服务器和暗号、另选一个县".into() } else { format!("其他玩家：{}", others.join("、")) };
                    ui.colored_label(Color32::from_rgb(150, 215, 255), format!("联机房间“{}”。{who}", self.room));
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
                    ui.weak("左键点选一个营的兵牌（牌上是剩几个连；⌘/Ctrl 加选），Shift+左键拖动框选，右键派去目标，点自己的县可以部署；派到县城的营会自己清城；去海岛会自己装船；左键拖动平移，滚轮缩放，空格暂停。");
                } else {
                    ui.weak("观战。左键拖动平移，滚轮缩放，空格暂停，点县城或兵牌看详情。");
                }
                for (t, who, what, c, r) in s.news.iter().take(6) {
                    let min = *t as i64 * SECONDS_PER_TICK as i64 / 60;
                    let line = egui::RichText::new(format!("第{}天{:02}:{:02} {}{what}", min / 1440 + 1, min / 60 % 24, min % 60, self.name(*who))).color(power_color(*who)).small();
                    if ui.add(egui::Label::new(line).sense(Sense::click())).clicked() {
                        self.at = Vec2::new(*c as f32, *r as f32 * ROW);
                        self.zoom = self.zoom.max(4.0);
                    }
                }
                if self.me.is_some() && !s.books.corps.is_empty() {
                    // 军团：点一下选中整个军团
                    ui.horizontal_wrapped(|ui| {
                        ui.set_max_width(760.0);
                        for (c, name) in s.books.corps.iter().enumerate() {
                            let b: HashSet<u16> = s.dots.iter().filter(|d| self.me == Some(Faction(d.who)) && s.books.corps_of.get(&d.group) == Some(&(c as u8))).map(|d| d.group).collect();
                            if ui.selectable_label(!b.is_empty() && b.is_subset(&self.chosen), format!("{name} {}营", b.len())).clicked() {
                                self.chosen = b;
                                self.corps = Some(c as u8);
                            }
                        }
                    });
                }
                if let Some(i) = self.site {
                    let (c, t) = (&self.map.extra.counties[i], &s.towns[i]);
                    let mine = self.me == Some(Faction(t.owner));
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong(format!("{}（{}）", c.0, c.4));
                        ui.colored_label(power_color(t.owner), format!("归{}", self.name(t.owner)));
                    });
                    ui.label(format!("每天产人力 {:.0}、工业 {:.0}；城区 {} 格（金框是控制区）", c.3, self.industry(i), self.map.towns[i].len()));
                    let guards = s.dots.iter().filter(|d| d.group == MILITIA + i as u16).count();
                    if mine || self.me.is_none() {
                        ui.label(format!("保安团 {guards} / {} 个连，只守本县；本县人力过半时自己慢慢补", MILITIA_SIZE));
                    } else {
                        ui.label(format!("保安团满编 {} 个连，看得见 {guards} 个", MILITIA_SIZE));
                    }
                    if t.contested {
                        ui.colored_label(Color32::from_rgb(255, 150, 90), "控制区里不止一家，清干净才能插旗");
                    }
                    if let Some((who, full)) = t.flag {
                        ui.add(egui::ProgressBar::new(full).desired_width(300.0).fill(power_color(who)).text(format!("{}正在插旗 {:.0}%（满 {FLAG_HOURS} 小时易手）", self.name(who), full * 100.0)));
                    }
                    if mine {
                        let cap = men_cap(c.3) as f32;
                        ui.add(egui::ProgressBar::new(t.pool / cap).desired_width(300.0).text(format!("本县人力 {:.0} / {cap:.0}", t.pool)));
                        let (near, have) = (self.men_near(s, i), s.books.industry);
                        ui.add(egui::ProgressBar::new((near / COST_MEN as f32).min(1.0)).desired_width(300.0).text(format!("附近 {} 公里人力 {near:.0} / {COST_MEN:.0}", LEVY / 2)));
                        ui.add(egui::ProgressBar::new((have / COST_IND).min(1.0) as f32).desired_width(300.0).text(format!("全势力工业 {have:.0} / {COST_IND:.0}")));
                        ui.horizontal(|ui| {
                            let name = self.corps.and_then(|c| s.books.corps.get(c as usize)).cloned().unwrap_or_else(|| "新建军团".into());
                            egui::ComboBox::from_id_salt("corps").selected_text(name).show_ui(ui, |ui| {
                                for (c, name) in s.books.corps.iter().enumerate() {
                                    ui.selectable_value(&mut self.corps, Some(c as u8), name);
                                }
                                ui.selectable_value(&mut self.corps, None, "新建军团");
                            });
                            let ready = near as f64 >= COST_MEN && have >= COST_IND;
                            if ui.add_enabled(ready, egui::Button::new(format!("部署一个营（{BATTALION} 个连）"))).clicked() {
                                self.send(Cmd::Deploy(i, self.corps));
                            }
                        });
                    }
                }
                if let Some(d) = self.picked.and_then(|(who, g, k)| s.dots.iter().find(|d| d.who == who && d.group == g && d.no == k)) {
                    ui.separator();
                    ui.colored_label(power_color(d.who), if d.group >= MILITIA { format!("{}保安团{}连（归{}，不能调走）", self.map.extra.counties[(d.group - MILITIA) as usize].0, d.no + 1, self.name(d.who)) } else { format!("{}{}营{}连（{}）", self.name(d.who), d.group, d.no + 1, if d.gun { "炮兵" } else { "步兵" }) });
                    ui.label(format!("兵力 {}% · 组织度 {}% · 战壕 {}% · {}", d.strength, d.org, d.dug, if d.routing { "溃退中" } else if self.map.terrain.ground(offset_to_axial(d.col as i32, d.row as i32)) == WATER { "在船上，不能攻击" } else if d.marching { "行军中" } else { "停着" }));
                }
            });
        });
    }

    /// 每张照片里的新消息攒进全程战报。
    fn note_down(&mut self, s: &Shot) {
        for n in s.news.iter().rev() {
            if self.seen.insert((n.0, n.1, n.2.clone())) {
                self.diary.push(n.clone());
            }
        }
    }

    /// 各家征兵、损失的总账：（势力, 征了几个营, 损失几个连, 资源份额），多的在前。
    fn ledger(&self, s: &Shot) -> Vec<(u8, u32, i32, f32)> {
        let mut v: Vec<_> = s.powers.iter().enumerate().filter_map(|(k, p)| p.tally.map(|t| (k as u8, t.0, t.1, p.share))).filter(|x| x.1 > 0 || x.2 > 0).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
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
                for (k, raised, lost, share) in self.ledger(s) {
                    let n = raised as f64;
                    ui.colored_label(power_color(k), format!("{}：征兵 {raised} 营 {} 连，用 {:.0} 人力、{:.0} 工业；损失 {lost} 连；资源 {:.0}%", self.name(k), raised as usize * BATTALION, n * COST_MEN, n * COST_IND, share * 100.0));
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
                    let text = egui::RichText::new(format!("{} {}{what}", clock(*t), self.name(*who))).color(power_color(*who)).small();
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
        let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join("Documents/p571复盘");
        std::fs::create_dir_all(&dir)?;
        let who = self.me.map_or("观战".into(), |f| self.name(f.0));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let path = dir.join(format!("浙江战争_{who}_{now}.md"));
        std::fs::write(&path, self.report_text(s))?;
        Ok(path.display().to_string())
    }

    fn report_text(&self, s: &Shot) -> String {
        let mut t = format!("# 浙江战争战报（到{}）\n\n{}\n\n## 征兵总账\n\n| 势力 | 征兵（营） | 连 | 人力 | 工业 | 损失（连） | 资源 |\n|---|---:|---:|---:|---:|---:|---:|\n", clock(s.tick), s.over);
        for (k, n, lost, share) in self.ledger(s) {
            t += &format!("| {} | {n} | {} | {:.0} | {:.0} | {lost} | {:.0}% |\n", self.name(k), n as usize * BATTALION, n as f64 * COST_MEN, n as f64 * COST_IND, share * 100.0);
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
        e.works.iter().find(|w| w.0 == c.4).map_or(0.0, |w| w.3) * c.3 / all
    }

    /// 开局挑县。
    fn choose(&mut self, ui: &mut egui::Ui, s: &Shot) {
        ui.strong(format!("挑一个县开局。全省 {} 个县，每个都是独立势力，其余的由 AI 指挥。", s.towns.len()));
        ui.horizontal(|ui| {
            ui.label("联机（不填就是单机）：服务器");
            ui.add(egui::TextEdit::singleline(&mut self.server).desired_width(150.0).hint_text("地址"));
            ui.label("房间暗号");
            ui.add(egui::TextEdit::singleline(&mut self.room).desired_width(110.0).hint_text("和朋友填一样的"));
        });
        match self.site {
            None => {
                ui.weak("在地图上点一个县城。滚轮缩放，左键拖动。");
            }
            Some(i) => {
                let c = &self.map.extra.counties[i];
                ui.label(format!("{}（{}）：人口 {:.0} 万，每天产工业 {:.0}，开局只有保安团 {} 个连；嫡系要自己造，攒够第一个营的工业要 {:.0} 天", c.0, c.4, c.3, self.industry(i), MILITIA_SIZE, (COST_IND / self.industry(i)).ceil()));
                if ui.button(egui::RichText::new(format!("▶ 就当{}", self.name(i as u8))).strong()).clicked() {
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
        self.ms = self.ms * 0.95 + ui.input(|i| i.unstable_dt) * 1e3 * 0.05;
        let s = self.mail.shot.lock().unwrap().clone();
        // 画面在别的线程里更新，每秒至少看 30 次
        ui.ctx().request_repaint_after(Duration::from_millis(33));
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        // 等着截图的时候不听鼠标
        let free = self.shot.is_none();
        let (wheel, pinch, mouse, shift, cmd) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta(), i.pointer.hover_pos(), i.modifiers.shift, i.modifiers.command));
        let me = self.me.map(|f| f.0);
        if free && me.is_some() && shift && resp.drag_started_by(egui::PointerButton::Primary) {
            self.boxing = ui.input(|i| i.pointer.press_origin());
        }
        if self.boxing.is_none() && free {
            self.at -= resp.drag_delta() / self.zoom;
        }
        if let Some(a) = self.boxing.filter(|_| ui.input(|i| i.pointer.any_released())) {
            let zone = Rect::from_two_pos(a, mouse.unwrap_or(a));
            self.chosen = s.dots.iter().filter(|d| Some(d.who) == me && d.group < MILITIA && zone.contains(self.center(rect, d.col as i32, d.row as i32))).map(|d| d.group).collect();
            self.boxing = None;
        }
        let (space, hold, back) = ui.input(|i| (i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::H), i.key_pressed(egui::Key::Y)));
        // 正在输入框里打字时，空格和字母不当快捷键
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        let (space, hold, back) = (space && !typing && !self.choosing, hold && !typing, back && !typing);
        if space {
            self.send(Cmd::Play(!s.playing));
        }
        let live: HashSet<u16> = s.dots.iter().filter(|d| Some(d.who) == me).map(|d| d.group).collect();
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
            self.picked = s.dots.iter().min_by(|a, b| near(a).total_cmp(&near(b))).filter(|d| near(d) < self.zoom.max(6.0)).map(|d| (d.who, d.group, d.no));
            if let Some(f) = flags.iter().rev().find(|f| f.2.contains(m)) {
                self.picked = s.dots.iter().find(|d| d.who == f.1 && d.group == f.0).map(|d| (d.who, d.group, d.no));
            }
            match self.picked.filter(|p| Some(p.0) == me && p.1 < MILITIA) {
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
        self.note_down(&s);
        self.panel(ui, &s);
        if self.report && !self.choosing {
            self.report(ui.ctx(), &s);
        }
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
    who: Option<String>,
    watch: bool,
    report: bool,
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
    let mut o = Opts { who: None, watch: false, report: false, join: None, room: String::new(), seed: project571_rs::engine::random_u64() % 1_000_000, speed: 5, at: String::new(), zoom: 0.0, shot: None, map: "data/zhejiang.map".into() };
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
            "--watch" => {
                o.watch = true;
                i += 1;
                continue;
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
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_title("Project 571 · 浙江战争").with_inner_size([1500.0, 950.0]), ..Default::default() };
    eframe::run_native("Project 571 Nation", options, Box::new(move |cc| Ok(Box::new(App::new(cc, o)))))
}
