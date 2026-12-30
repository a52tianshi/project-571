//! 阵营配色与国旗：普通对战蓝对红；战役里日军黄色、国军淡蓝色，兵牌和大本营画国旗。
use eframe::egui::{epaint::Mesh, Color32, Pos2, Rect};
use project571_rs::engine::Faction;
use std::sync::atomic::{AtomicBool, Ordering};

static WAR: AtomicBool = AtomicBool::new(false);

/// 每帧开头调用：现在画的是不是战役。
pub fn set_war(on: bool) {
    WAR.store(on, Ordering::Relaxed);
}

pub fn war() -> bool {
    WAR.load(Ordering::Relaxed)
}

fn pick(war_color: Color32, plain: Color32) -> Color32 {
    if war() { war_color } else { plain }
}

const JP_EDGE: Color32 = Color32::from_rgb(255, 216, 92);
const CN_EDGE: Color32 = Color32::from_rgb(172, 222, 255);

/// 线条、文字用的亮色（`war` 指定按不按战役配色，大厅里选地图时用）。
pub fn edge_of(f: Faction, war: bool) -> Color32 {
    match (f, war) {
        (Faction::Blue, true) => JP_EDGE,
        (Faction::Red, true) => CN_EDGE,
        (Faction::Blue, false) => Color32::from_rgb(124, 184, 255),
        (Faction::Red, false) => Color32::from_rgb(255, 148, 148),
    }
}

pub fn edge(f: Faction) -> Color32 {
    edge_of(f, war())
}

/// 平面地图兵牌底色。
pub fn body(f: Faction) -> Color32 {
    match f {
        Faction::Blue => pick(Color32::from_rgb(214, 168, 38), Color32::from_rgb(29, 77, 140)),
        Faction::Red => pick(Color32::from_rgb(120, 184, 226), Color32::from_rgb(140, 35, 35)),
    }
}

/// 立体地图兵牌底色。
pub fn block(f: Faction) -> Color32 {
    match f {
        Faction::Blue => pick(Color32::from_rgb(222, 174, 44), Color32::from_rgb(70, 104, 150)),
        Faction::Red => pick(Color32::from_rgb(128, 190, 230), Color32::from_rgb(150, 62, 52)),
    }
}

/// 控制区底色。
pub fn land(f: Faction) -> Color32 {
    match f {
        Faction::Blue => pick(Color32::from_rgb(222, 176, 40), Color32::from_rgb(64, 104, 178)),
        Faction::Red => pick(Color32::from_rgb(110, 176, 226), Color32::from_rgb(178, 68, 58)),
    }
}

/// 兵种符号：黄底、淡蓝底上用深色才看得清。
pub fn ink(plain: Color32) -> Color32 {
    pick(Color32::from_rgb(28, 30, 36), plain)
}

/// 选中兵牌的描边：黄底上不能再用黄色。
pub fn picked(plain: Color32) -> Color32 {
    pick(Color32::WHITE, plain)
}

/// 画国旗。`at(u, v)` 把旗面坐标（左上 0,0，右下 1,1）换成屏幕位置，`aspect` = 旗面宽 / 高。
pub fn draw(m: &mut Mesh, f: Faction, aspect: f32, fade: f32, at: impl Fn(f32, f32) -> Option<Pos2>) {
    let mut poly = |pts: Vec<(f32, f32)>, c: Color32| {
        let p: Option<Vec<Pos2>> = pts.into_iter().map(|(u, v)| at(u, v)).collect();
        if let Some(p) = p {
            super::view3d::fan(m, &p, c.gamma_multiply(fade));
        }
    };
    let quad = |u0: f32, v0: f32, u1: f32, v1: f32| vec![(u0, v0), (u1, v0), (u1, v1), (u0, v1)];
    let disc = |u: f32, v: f32, r: f32| -> Vec<(f32, f32)> {
        (0..20).map(|k| (k as f32 / 20.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| (u + r * c / aspect, v + r * s)).collect()
    };
    match f {
        // 日章旗
        Faction::Blue => {
            poly(quad(0.0, 0.0, 1.0, 1.0), Color32::from_rgb(250, 250, 248));
            poly(disc(0.5, 0.5, 0.3), Color32::from_rgb(196, 20, 44));
        }
        // 青天白日满地红
        Faction::Red => {
            let blue = Color32::from_rgb(12, 36, 132);
            let white = Color32::from_rgb(250, 250, 248);
            poly(quad(0.0, 0.0, 1.0, 1.0), Color32::from_rgb(214, 24, 36));
            poly(quad(0.0, 0.0, 0.5, 0.5), blue);
            for k in 0..12 {
                let ray = |deg: f32, r: f32| {
                    let (s, c) = (k as f32 * 30.0 + deg).to_radians().sin_cos();
                    (0.25 + r * c / aspect, 0.25 + r * s)
                };
                poly(vec![ray(-15.0, 0.125), ray(0.0, 0.2), ray(15.0, 0.125)], white);
            }
            poly(disc(0.25, 0.25, 0.13), blue);
            poly(disc(0.25, 0.25, 0.108), white);
        }
    }
}

/// 在一个矩形里画国旗。
pub fn mesh(f: Faction, r: Rect, fade: f32) -> Mesh {
    let mut m = Mesh::default();
    draw(&mut m, f, r.width() / r.height().max(0.1), fade, |u, v| Some(Pos2::new(r.left() + r.width() * u, r.top() + r.height() * v)));
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn campaign_colours_are_yellow_and_light_blue() {
        let (j, c) = (edge_of(Faction::Blue, true), edge_of(Faction::Red, true));
        assert!(j.r() > 200 && j.g() > 180 && j.b() < 120, "日军黄色 {j:?}");
        assert!(c.b() > 230 && c.g() > 200 && c.r() < 200, "国军淡蓝色 {c:?}");
        assert_ne!(edge_of(Faction::Blue, false), j);
    }

    #[test]
    fn flags_stay_inside_their_box() {
        let r = Rect::from_min_size(Pos2::new(10.0, 20.0), eframe::egui::Vec2::new(30.0, 20.0));
        for f in [Faction::Blue, Faction::Red] {
            let m = mesh(f, r, 1.0);
            assert!(m.vertices.len() > 20 && m.vertices.iter().all(|v| r.expand(0.01).contains(v.pos)));
        }
    }
}
