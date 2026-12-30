//! 地形的样子：按海拔、江海、城区上色，3D 里按海拔隆起，战役图的公路、地名、指北针。
//! 平地图没有这些，照旧画。

use super::*;
use project571_rs::campaign::{CITY, Campaign, PADDY, ROCK, SCRUB, TOWN, WATER, WOOD};
use project571_rs::terrain::Terrain;
use std::cell::RefCell;

/// 海拔一档（10 米）在 3D 里多高：一格 500 米宽是 HEX·√3，山再夸张到 1.8 倍才看得出来。
const STEP_Z: f32 = HEX * SQRT3 / 50.0 * 1.8;

thread_local! {
    /// 当前画面的地形（None = 平地）。`ground()` 等到处都要用高度，放这里省得层层传。
    static LAND: RefCell<Option<Arc<Terrain>>> = const { RefCell::new(None) };
}

/// 每帧画之前调一次。
pub fn set(w: &WatchFrame) {
    LAND.with(|l| *l.borrow_mut() = w.terrain.clone().filter(|t| !t.is_flat()));
}

/// 一格中心的 3D 高度。
pub fn z(a: Axial) -> f32 {
    LAND.with(|l| l.borrow().as_ref().map_or(0.0, |t| t.height(a) as f32 * STEP_Z))
}

/// 地面上任意一点的 3D 高度：格心正好是该格海拔，两格之间平滑过渡。
pub fn surface(p: Vec2) -> f32 {
    LAND.with(|l| {
        let l = l.borrow();
        let Some(t) = l.as_ref() else { return 0.0 };
        let a = pixel_to_axial(p);
        let (mut sum, mut total) = (0.0, 0.0);
        for n in std::iter::once(a).chain(a.neighbors()) {
            if t.cell(n).is_none() {
                continue;
            }
            let k = (1.0 - (hex_center(n) - p).length() / (HEX * SQRT3)).max(0.0);
            sum += k * t.height(n) as f32;
            total += k;
        }
        if total > 0.0 { sum / total * STEP_Z } else { 0.0 }
    })
}

/// 第 k 个角的 3D 高度：共用这个角的三格取平均，相邻格子接得上。
pub fn corner_z(a: Axial, k: usize) -> f32 {
    LAND.with(|l| {
        let l = l.borrow();
        let Some(t) = l.as_ref() else { return 0.0 };
        let (d1, d2) = (EDGE_DIRS[(k + 5) % 6], EDGE_DIRS[k]);
        let around = [a, Axial { q: a.q + d1.0, r: a.r + d1.1 }, Axial { q: a.q + d2.0, r: a.r + d2.1 }];
        let hs: Vec<f32> = around.iter().filter(|&&p| t.cell(p).is_some()).map(|&p| t.height(p) as f32).collect();
        hs.iter().sum::<f32>() / hs.len().max(1) as f32 * STEP_Z
    })
}

fn blend(a: Color32, b: Color32, k: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// 这一格地面的颜色（没算归属、昼夜、迷雾）。
pub fn color(t: &Terrain, a: Axial) -> Color32 {
    const RAMP: [(f32, Color32); 5] = [
        (0.0, Color32::from_rgb(172, 160, 116)),
        (5.0, Color32::from_rgb(162, 146, 102)),
        (12.0, Color32::from_rgb(142, 124, 82)),
        (22.0, Color32::from_rgb(130, 102, 74)),
        (40.0, Color32::from_rgb(112, 90, 76)),
    ];
    match t.ground(a) {
        WATER => Color32::from_rgb(50, 92, 130),
        CITY => Color32::from_rgb(190, 150, 112),
        TOWN => Color32::from_rgb(170, 146, 116),
        PADDY => Color32::from_rgb(116, 158, 142),
        g => {
            let h = (t.height(a) as f32).min(40.0);
            let i = (1..RAMP.len() - 1).find(|&i| h <= RAMP[i].0).unwrap_or(RAMP.len() - 1);
            let ((h0, c0), (h1, c1)) = (RAMP[i - 1], RAMP[i]);
            let c = blend(c0, c1, (h - h0) / (h1 - h0));
            match g {
                WOOD => blend(Color32::from_rgb(38, 84, 46), c, 0.12),
                SCRUB => blend(Color32::from_rgb(124, 140, 66), c, 0.3),
                ROCK => blend(Color32::from_rgb(150, 146, 138), c, 0.35),
                _ => c,
            }
        }
    }
}

/// 2D 的格子颜色：海拔颜色 + 西北来光的明暗 + 归属淡淡一层。
pub fn tile2d(t: &Terrain, a: Axial, own: u8, north_up: bool) -> Color32 {
    let c = blend(color(t, a), Color32::BLACK, 0.2);
    // 屏幕左上方向的邻格
    let d = if north_up { (1, -1) } else { (0, -1) };
    let up = Axial { q: a.q + d.0, r: a.r + d.1 };
    let slope = if t.cell(up).is_some() && t.ground(a) != WATER { (t.height(a) - t.height(up)) as f32 } else { 0.0 };
    let c = if slope > 0.0 { blend(c, Color32::WHITE, (slope * 0.035).min(0.22)) } else { blend(c, Color32::BLACK, (-slope * 0.045).min(0.35)) };
    tint(t, a, c, own, 0.2)
}

pub fn tint(t: &Terrain, a: Axial, c: Color32, own: u8, k: f32) -> Color32 {
    let k = if t.ground(a) == WATER { k * 0.35 } else { k };
    match own {
        b'b' => blend(c, super::flag::land(Faction::Blue), k),
        b'r' => blend(c, super::flag::land(Faction::Red), k),
        _ => c,
    }
}

/// 世界坐标里哪边是北：列号从南往北数的图是 +x，其余是 −y。
pub fn north(c: &Campaign) -> Vec2 {
    if c.turned { Vec2::new(1.0, 0.0) } else { Vec2::new(0.0, -1.0) }
}

/// 公路：把航点之间切成小段，贴着地面走。返回一串世界坐标折线。
pub fn roads(c: &Campaign) -> Vec<Vec<Vec2>> {
    c.roads
        .iter()
        .map(|r| {
            let p: Vec<Vec2> = r.iter().map(|&(x, y)| hex_center(offset_to_axial(x, y))).collect();
            let mut out = vec![p[0]];
            for s in p.windows(2) {
                out.extend((1..=8).map(|k| s[0] + (s[1] - s[0]) * (k as f32 / 8.0)));
            }
            out
        })
        .collect()
}

pub const ROAD: Color32 = Color32::from_rgb(226, 196, 130);

/// 公路和地名。`at` 把世界坐标变成屏幕坐标，`px` 是一格的屏幕像素半径。
pub fn draw_map_marks(painter: &egui::Painter, w: &project571_rs::arena::WatchFrame, c: &Campaign, px: f32, at: &dyn Fn(Vec2) -> Option<Pos2>) {
    for r in roads(c) {
        let pts: Vec<Pos2> = r.into_iter().filter_map(at).collect();
        if pts.len() > 1 {
            painter.add(Shape::line(pts.clone(), Stroke::new((px * 0.3).clamp(1.8, 6.0), Color32::from_rgba_unmultiplied(40, 30, 16, 150))));
            painter.add(Shape::line(pts, Stroke::new((px * 0.16).clamp(1.0, 3.4), ROAD)));
        }
    }
    if px > 9.0 {
        plants(painter, px, at);
    }
    // 补给点：开着画小仓库，丢了画红叉
    let mut seen = Vec::new();
    for d in c.depots {
        if seen.contains(&d.at) {
            continue;
        }
        seen.push(d.at);
        let Some(p) = at(hex_center(offset_to_axial(d.at.0, d.at.1))) else { continue };
        let owner = w.tile_ctrl.as_bytes().get((d.at.1 * c.cols + d.at.0) as usize).copied();
        let open = owner.is_none_or(|o| (o == b'b') == (d.faction == project571_rs::engine::Faction::Blue));
        let k = (px * 0.5).clamp(4.0, 12.0);
        let col = if open { crate::flag::edge(d.faction) } else { Color32::from_rgb(120, 120, 120) };
        let body = [(-1.0, 0.8), (-1.0, -0.2), (0.0, -1.0), (1.0, -0.2), (1.0, 0.8)].map(|(x, y)| p + Vec2::new(x, y) * k);
        painter.add(Shape::convex_polygon(body.to_vec(), col, Stroke::new(1.5, Color32::from_black_alpha(220))));
        if !open {
            let red = Stroke::new((k * 0.4).max(2.0), Color32::from_rgb(240, 60, 50));
            painter.line_segment([p + Vec2::new(-k, -k), p + Vec2::new(k, k)], red);
            painter.line_segment([p + Vec2::new(k, -k), p + Vec2::new(-k, k)], red);
        }
        if !c.places.iter().any(|q| (q.1, q.2) == d.at) && px >= 4.0 {
            halo(painter, p + Vec2::new(0.0, px * 0.9), Align2::CENTER_TOP, d.name, (px * 1.1).clamp(10.0, 15.0), Color32::from_rgb(232, 232, 222));
        }
    }
    for &(name, x, y) in c.places {
        let main = matches!(name, "温州城" | "瑞安县城") || c.hq.contains(&(x, y));
        if px < 4.0 && !main {
            continue;
        }
        let Some(p) = at(hex_center(offset_to_axial(x, y))) else { continue };
        let size = if main { (px * 1.5).clamp(13.0, 20.0) } else { (px * 1.1).clamp(10.0, 15.0) };
        let p = p + Vec2::new(0.0, px * 0.9);
        halo(painter, p, Align2::CENTER_TOP, name, size, if main { Color32::from_rgb(255, 240, 200) } else { Color32::from_rgb(232, 232, 222) });
    }
}

/// 放大后画上小树、灌丛和秧田线，不用只靠颜色认。
fn plants(painter: &egui::Painter, px: f32, at: &dyn Fn(Vec2) -> Option<Pos2>) {
    let Some(t) = LAND.with(|l| l.borrow().clone()) else { return };
    let clip = painter.clip_rect().expand(px * 2.0);
    let k = px * 0.2;
    for (i, &g) in t.ground_map().iter().enumerate() {
        if !matches!(g, PADDY | SCRUB | WOOD) {
            continue;
        }
        let i = i as i32;
        let Some(p) = at(hex_center(offset_to_axial(i % t.cols, i / t.cols))).filter(|p| clip.contains(*p)) else { continue };
        match g {
            WOOD => {
                for (x, y) in [(-1.9, 0.6), (0.0, -1.3), (1.9, 0.6)] {
                    let o = p + Vec2::new(x, y) * k;
                    painter.add(Shape::convex_polygon(vec![o + Vec2::new(0.0, -1.5) * k, o + Vec2::new(0.9, 0.9) * k, o + Vec2::new(-0.9, 0.9) * k], Color32::from_rgba_unmultiplied(16, 48, 24, 210), Stroke::NONE));
                }
            }
            SCRUB => {
                for (x, y) in [(-1.6, 0.8), (1.3, -0.9)] {
                    painter.circle_filled(p + Vec2::new(x, y) * k, k * 0.55, Color32::from_rgba_unmultiplied(66, 84, 30, 190));
                }
            }
            _ => {
                for y in [-1.2, 1.2] {
                    painter.line_segment([p + Vec2::new(-1.8, y) * k, p + Vec2::new(1.8, y) * k], Stroke::new((px * 0.05).max(0.8), Color32::from_rgba_unmultiplied(206, 232, 226, 90)));
                }
            }
        }
    }
}

/// 「密林，海拔 320 米：走进去 +3，挨打 ×0.8，4 格内才被发现」；平地图返回 None。
pub fn describe(t: &Terrain, a: Axial) -> Option<String> {
    use project571_rs::terrain::{rough, HEIGHT_STEP_M, SCRUB_HIDE, WOOD_HIDE};
    if t.is_flat() {
        return None;
    }
    let g = t.ground(a);
    let mut s = format!("{}，海拔 {} 米", project571_rs::campaign::ground_name(g), t.height(a) * HEIGHT_STEP_M);
    let mut fx = Vec::new();
    if g == WATER {
        fx.push("走不进去".to_string());
    }
    if rough(g) > 0 {
        fx.push(format!("走进去多要 {} 点", rough(g)));
    }
    if t.cover(a) < 1.0 {
        fx.push(format!("里面挨打 ×{}", t.cover(a)));
    }
    match g {
        ROCK => fx.push("石头山，工事最多挖一半".to_string()),
        WOOD => fx.push(format!("{WOOD_HIDE} 格内才被发现，挡视线")),
        SCRUB => fx.push(format!("{SCRUB_HIDE} 格内才被发现")),
        _ => {}
    }
    if !fx.is_empty() {
        s += &format!("：{}", fx.join("，"));
    }
    Some(s)
}

/// 带黑边的字，压在地图上也看得清。
fn halo(painter: &egui::Painter, p: Pos2, al: Align2, text: &str, size: f32, col: Color32) {
    for d in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        painter.text(p + Vec2::new(d.0, d.1), al, text, FontId::proportional(size), Color32::from_black_alpha(190));
    }
    painter.text(p, al, text, FontId::proportional(size), col);
}

/// 右上角指北针 + 右下角数据来源。`north` 是屏幕上朝北的方向。
pub fn draw_frame_marks(painter: &egui::Painter, rect: Rect, c: &Campaign, north: Vec2) {
    let n = north.normalized();
    let o = rect.right_top() + Vec2::new(-34.0, 40.0);
    let side = Vec2::new(-n.y, n.x);
    painter.circle(o, 21.0, Color32::from_black_alpha(130), Stroke::new(1.0, Color32::from_gray(150)));
    painter.add(Shape::convex_polygon(vec![o + n * 13.0, o + side * 5.0, o - side * 5.0], Color32::from_rgb(226, 84, 70), Stroke::NONE));
    painter.add(Shape::convex_polygon(vec![o - n * 13.0, o + side * 5.0, o - side * 5.0], Color32::from_gray(205), Stroke::NONE));
    halo(painter, o + n * 29.0, Align2::CENTER_CENTER, "北", 13.0, Color32::WHITE);
    halo(painter, rect.right_bottom() + Vec2::new(-8.0, -8.0), Align2::RIGHT_BOTTOM, c.credit, 10.5, Color32::from_gray(175));
}

impl App {
    /// 新画面到了先调：记下地形；战役图转成上北下南，换回普通图时转回来。
    pub(crate) fn orient(&mut self, w: &WatchFrame) {
        set(w);
        let north_up = w.campaign().is_some_and(|c| c.turned);
        if north_up != self.cam.north_up {
            self.cam.north_up = north_up;
            self.cam_yaw = if north_up { -std::f32::consts::FRAC_PI_2 } else { 0.0 };
            self.fit_pending = true;
            self.fit3 = true;
        }
    }
}
