//! 3D 战场视图：自写透视相机，把地图、兵牌、弹道投影成三角形网格交给 egui 绘制（GPU 渲染，无需额外依赖）。
//!
//! 兵牌风格参考《钢铁雄心 3》：兵牌正面朝上平躺在地图上，像一块有厚度的棋子（侧面露出厚度、地面有投影）；
//! 正面左侧为北约兵种符号（步兵 ╳、炮兵 ●，上方 I 表示连级），右侧为竖向兵力条与兵力数字；
//! 同格多个连像筹码一样叠成一摞。兵牌朝向跟随镜头，旋转后字不会倒。镜头拉远时退化为平面小牌、再远为色点。
//!
//! 操作：左键拖动 / WASD 平移，右键 / 中键拖动旋转与俯仰，滚轮缩放；Q / E 旋转，R 复位视角，F 适配全图。
//! 亲手指挥时左键归选兵、选中部队后右键归下命令；平移用 WASD / 中键，没选中部队时右键拖动照样转镜头。

use super::*;
use eframe::egui::PointerButton;
use std::ops::{Add, Mul, Neg, Sub};

// ---------------------------------------------------------------- 向量

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    x: f32,
    y: f32,
    z: f32,
}

const fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for V3 {
    type Output = V3;
    fn mul(self, k: f32) -> V3 {
        v3(self.x * k, self.y * k, self.z * k)
    }
}
impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}
impl V3 {
    fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    fn cross(self, o: V3) -> V3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    fn norm(self) -> V3 {
        let l = self.len();
        if l > 1e-6 { self * (1.0 / l) } else { self }
    }
}

fn ground(a: Axial) -> V3 {
    let c = hex_center(a);
    v3(c.x, c.y, landscape::z(a))
}

// ---------------------------------------------------------------- 相机

const FOV: f32 = 40.0;
const PITCH_MIN: f32 = 20.0;
const PITCH_MAX: f32 = 89.0;
const DEFAULT_PITCH: f32 = 52.0;

pub struct Cam3 {
    target: V3,
    yaw: f32,   // 弧度：0 = 从南往北看
    pitch: f32, // 弧度：镜头仰角（离地平线）
    dist: f32,
}

impl Default for Cam3 {
    fn default() -> Self {
        Cam3 { target: V3::default(), yaw: 0.0, pitch: DEFAULT_PITCH.to_radians(), dist: 400.0 }
    }
}

impl Cam3 {
    /// 镜头对准地面上的世界坐标 `at`（与 2D 的 `hex_center` 同一套坐标），距离拉近到不超过 `max_dist`。
    pub(crate) fn look_at(&mut self, at: Vec2, max_dist: f32) {
        self.target = v3(at.x, at.y, 0.0);
        self.dist = self.dist.min(max_dist);
    }
}

struct Proj {
    eye: V3,
    f: V3,
    r: V3,
    u: V3,
    focal: f32,
    c: Pos2,
}

const LIGHT: V3 = v3(-0.42, -0.5, 0.76);

impl Proj {
    fn new(cam: &Cam3, rect: Rect) -> Proj {
        let (sy, cy) = cam.yaw.sin_cos();
        let (sp, cp) = cam.pitch.sin_cos();
        let eye = cam.target + v3(sy * cp, cy * cp, sp) * cam.dist;
        let f = (cam.target - eye).norm();
        let r = v3(0.0, 0.0, 1.0).cross(f).norm();
        let u = f.cross(r);
        let focal = rect.height() * 0.5 / (FOV.to_radians() * 0.5).tan();
        Proj { eye, f, r, u, focal, c: rect.center() }
    }

    /// 世界坐标 → 屏幕坐标与深度；在镜头后面则返回 None。
    fn p(&self, w: V3) -> Option<(Pos2, f32)> {
        let v = w - self.eye;
        let z = v.dot(self.f);
        if z < 1.0 {
            return None;
        }
        let k = self.focal / z;
        Some((Pos2::new(self.c.x + v.dot(self.r) * k, self.c.y - v.dot(self.u) * k), z))
    }

    fn s(&self, w: V3) -> Option<Pos2> {
        self.p(w).map(|x| x.0)
    }

    /// 屏幕坐标 → 地面（z = 0）上的点。
    fn ray_ground(&self, s: Pos2) -> Option<V3> {
        let d = self.f + self.r * ((s.x - self.c.x) / self.focal) + self.u * ((self.c.y - s.y) / self.focal);
        if d.z >= -1e-4 {
            return None;
        }
        let t = -self.eye.z / d.z;
        Some(self.eye + d * t)
    }

    /// 屏幕坐标 → 起伏地面上的点（先打到平面，再按那里的海拔修几次）。
    fn pick(&self, s: Pos2) -> Option<V3> {
        let mut g = self.ray_ground(s)?;
        let d = (g - self.eye).norm();
        for _ in 0..6 {
            let z = landscape::surface(Vec2::new(g.x, g.y));
            g = self.eye + d * ((z - self.eye.z) / d.z);
        }
        Some(g)
    }

    /// 深度雾：越远越接近背景色。
    fn fog(&self, c: Color32, depth: f32, dist: f32) -> Color32 {
        let k = ((depth - dist * 0.9) / (dist * 2.5)).clamp(0.0, 0.55);
        mix(c, HAZE, k)
    }

    /// 一个世界尺寸在该深度下的屏幕像素。
    fn px(&self, size: f32, depth: f32) -> f32 {
        size * self.focal / depth
    }
}

// ---------------------------------------------------------------- 颜色

const SKY_TOP: Color32 = Color32::from_rgb(14, 19, 27);
const HAZE: Color32 = Color32::from_rgb(38, 48, 60);
const TERRAIN: Color32 = Color32::from_rgb(92, 102, 74);
const TINT_BLUE: Color32 = Color32::from_rgb(64, 104, 168);
const TINT_RED: Color32 = Color32::from_rgb(168, 72, 60);
const BOARD_SIDE: Color32 = Color32::from_rgb(52, 44, 36);
/// 牌面上北约符号的线条颜色（米白）。
const SYMBOL_LINE: Color32 = Color32::from_rgb(236, 230, 210);

fn mix(a: Color32, b: Color32, k: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

fn scale(c: Color32, k: f32) -> Color32 {
    let l = |x: u8| (x as f32 * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(l(c.r()), l(c.g()), l(c.b()), c.a())
}

fn shade(c: Color32, n: V3) -> Color32 {
    scale(c, 0.52 + 0.55 * n.dot(LIGHT.norm()).max(0.0))
}

/// 每格固定的明暗噪声（纯装饰，规则里没有地形）。
fn noise(c: i32, r: i32) -> f32 {
    let mut h = (c as u32).wrapping_mul(0x9E37_79B1) ^ (r as u32).wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xffff) as f32 / 65535.0
}


// ---------------------------------------------------------------- 网格辅助

fn quad(m: &mut Mesh, p: [Pos2; 4], c: Color32) {
    let b = m.vertices.len() as u32;
    for q in p {
        m.colored_vertex(q, c);
    }
    m.add_triangle(b, b + 1, b + 2);
    m.add_triangle(b, b + 2, b + 3);
}

fn quad3(m: &mut Mesh, pr: &Proj, p: [V3; 4], c: Color32) {
    if let (Some(a), Some(b), Some(cc), Some(d)) = (pr.s(p[0]), pr.s(p[1]), pr.s(p[2]), pr.s(p[3])) {
        quad(m, [a, b, cc, d], c);
    }
}

/// 屏幕空间粗线（画成四边形，和兵牌同属一个网格，前后遮挡顺序正确）。
fn seg(m: &mut Mesh, a: Pos2, b: Pos2, w: f32, c: Color32) {
    let d = b - a;
    let l = d.length();
    if l < 1e-3 {
        return;
    }
    let n = Vec2::new(-d.y, d.x) / l * (w * 0.5);
    quad(m, [a + n, b + n, b - n, a - n], c);
}

pub fn fan(m: &mut Mesh, pts: &[Pos2], c: Color32) {
    if pts.len() < 3 {
        return;
    }
    let b = m.vertices.len() as u32;
    for &p in pts {
        m.colored_vertex(p, c);
    }
    for k in 1..pts.len() as u32 - 1 {
        m.add_triangle(b, b + k, b + k + 1);
    }
}

// ---------------------------------------------------------------- 兵牌

/// 兵牌尺寸（世界单位；一格宽约 17.3）。
const CW: f32 = 13.0;
const CH: f32 = 8.4;
const CD: f32 = 2.0;
/// 一摞里每层的高度。
const LAYER: f32 = CD + 0.25;

/// 兵牌朝向（平躺）：宽度方向 a（屏幕右）、正面“上方”方向 wv（远离镜头）、正面法线 n（竖直向上）。
struct CounterAxes {
    a: V3,
    wv: V3,
    n: V3,
    lift: f32,
}

impl CounterAxes {
    fn new(pr: &Proj) -> CounterAxes {
        let a = v3(pr.r.x, pr.r.y, 0.0).norm();
        let b = v3(-pr.f.x, -pr.f.y, 0.0).norm(); // 水平指向镜头
        CounterAxes { a, wv: -b, n: v3(0.0, 0.0, 1.0), lift: CD + 0.3 }
    }
}

struct Label {
    at: Pos2,
    text: String,
    size: f32,
    color: Color32,
}

/// 画一个立体兵牌；`labels` 收集需要的文字（按画的顺序稍后统一绘制在这块兵牌之上）。
#[allow(clippy::too_many_arguments)]
const SANDBAG: Color32 = Color32::from_rgb(214, 186, 120);
const DITCH: Color32 = Color32::from_rgb(52, 40, 28);

/// 战壕工事：朝哪一面挖的就在那条边上画沙袋墙（外侧）+ 壕沟（内侧深色），挖得越深墙越高。
/// `code` 是这一格 6 个方向的工事（`trench_code`），和 2D 用的是同一份数据。
fn trench(m: &mut Mesh, pr: &Proj, center: V3, code: u64, fog: f32) {
    if code == 0 {
        return;
    }
    let at = |k: usize, r: f32, z: f32| {
        let c = super::corner(k % 6);
        center + v3(c.x * r, c.y * r, z)
    };
    let (r_out, r_top, r_in) = (HEX * 0.95, HEX * 0.86, HEX * 0.66);
    let sand = mix(SANDBAG, HAZE, fog);
    let ditch = mix(DITCH, HAZE, fog);
    for k in 0..6 {
        let v = trench_on_edge(code, k);
        if v == 0 {
            continue;
        }
        let berm_h = 0.8 + 2.0 * v as f32 / ENTRENCH_MAX as f32;
        // 壕沟（深色，贴地）
        quad3(m, pr, [at(k, r_top, 0.25), at(k + 1, r_top, 0.25), at(k + 1, r_in, 0.25), at(k, r_in, 0.25)], ditch);
        // 沙袋墙：外坡 + 内侧立面
        quad3(m, pr, [at(k, r_out, 0.2), at(k + 1, r_out, 0.2), at(k + 1, r_top, berm_h), at(k, r_top, berm_h)], shade(sand, v3(0.0, 0.0, 1.0)));
        quad3(m, pr, [at(k, r_top, berm_h), at(k + 1, r_top, berm_h), at(k + 1, r_top - 0.6, 0.25), at(k, r_top - 0.6, 0.25)], scale(sand, 0.72));
    }
}

/// 第 k 条边（`EDGE_DIRS` 顺序）朝外那一面的工事深度。
fn trench_on_edge(code: u64, k: usize) -> i32 {
    let (q, r) = super::EDGE_DIRS[k];
    let d = hex_dir_toward(Axial { q: 0, r: 0 }, Axial { q, r }).unwrap();
    trench_code_value(code, d)
}

fn counter(m: &mut Mesh, pr: &Proj, ax: &CounterAxes, base: V3, u: &WatchUnit, fog: f32, selected: bool, top: bool, labels: &mut Vec<Label>) {
    // 正面（顶面）以格心为中心
    let base = base + v3(0.0, 0.0, ax.lift) - ax.wv * (CH * 0.5);
    {
        // 投影：顶面四角沿光线方向落到地面
        let l = LIGHT.norm();
        let to_ground = |p: V3| p - l * (p.z / l.z);
        let pts = [
            to_ground(base + ax.a * (-CW * 0.5)),
            to_ground(base + ax.a * (CW * 0.5)),
            to_ground(base + ax.a * (CW * 0.5) + ax.wv * CH),
            to_ground(base + ax.a * (-CW * 0.5) + ax.wv * CH),
        ];
        let flat = |p: V3| v3(p.x, p.y, 0.15);
        quad3(m, pr, [flat(pts[0]), flat(pts[1]), flat(pts[2]), flat(pts[3])], Color32::from_rgba_unmultiplied(0, 0, 0, (90.0 * (1.0 - fog)) as u8));
    }
    let at = |fu: f32, fv: f32, back: bool| base + ax.a * (fu - CW * 0.5) + ax.wv * fv - if back { ax.n * CD } else { V3::default() };
    let body = if u.faction == Faction::Blue { flag::block(Faction::Blue) } else { flag::block(Faction::Red) };
    let body = mix(body, HAZE, fog);
    // 六个面：可见的才画（凸体，无需排序）
    let faces: [([(f32, f32, bool); 4], V3); 6] = [
        ([(0.0, 0.0, false), (CW, 0.0, false), (CW, CH, false), (0.0, CH, false)], ax.n),
        ([(CW, 0.0, true), (0.0, 0.0, true), (0.0, CH, true), (CW, CH, true)], -ax.n),
        ([(0.0, CH, false), (CW, CH, false), (CW, CH, true), (0.0, CH, true)], ax.wv),
        ([(0.0, 0.0, true), (CW, 0.0, true), (CW, 0.0, false), (0.0, 0.0, false)], -ax.wv),
        ([(CW, 0.0, false), (CW, 0.0, true), (CW, CH, true), (CW, CH, false)], ax.a),
        ([(0.0, 0.0, true), (0.0, 0.0, false), (0.0, CH, false), (0.0, CH, true)], -ax.a),
    ];
    let mut front_visible = false;
    for (k, (pts, nrm)) in faces.iter().enumerate() {
        let w: Vec<V3> = pts.iter().map(|&(fu, fv, b)| at(fu, fv, b)).collect();
        let center = (w[0] + w[2]) * 0.5;
        if (pr.eye - center).dot(*nrm) <= 0.0 {
            continue;
        }
        let col = if k == 0 { shade(body, *nrm) } else { scale(shade(body, *nrm), 0.8) };
        quad3(m, pr, [w[0], w[1], w[2], w[3]], col);
        if k == 0 {
            front_visible = true;
        }
    }
    let Some((c0, depth)) = pr.p(at(CW * 0.5, CH * 0.5, false)) else { return };
    let s = |fu: f32, fv: f32| pr.s(at(fu, fv, false));
    // 正面在屏幕上的实际高度（平躺时随俯仰角缩短）
    let hpx = match (s(CW * 0.5, 0.0), s(CW * 0.5, CH)) {
        (Some(p), Some(q)) => (q - p).length(),
        _ => pr.px(CH, depth),
    };
    // 外框
    let edge = if selected { flag::picked(SELECT) } else { scale(body, 1.45) };
    let ew = if selected { 2.2 } else { (hpx * 0.04).clamp(0.6, 1.6) };
    let corners = [s(0.0, 0.0), s(CW, 0.0), s(CW, CH), s(0.0, CH)];
    if let [Some(p0), Some(p1), Some(p2), Some(p3)] = corners {
        for (a, b) in [(p0, p1), (p1, p2), (p2, p3), (p3, p0)] {
            seg(m, a, b, ew, edge);
        }
    }
    // 一摞里只有最上面一块画符号，下面的只露厚度和边
    if !front_visible || hpx < 8.0 || !top {
        return;
    }
    // 整块牌面就是一个北约兵种符号：内框 + 步兵 ╳ / 炮兵实心圆点，上方一道竖线表示连级。不显示兵力。
    let lw = (hpx * 0.05).clamp(0.8, 2.6);
    let ink = mix(flag::ink(SYMBOL_LINE), HAZE, fog);
    // 战役：左边一面国旗，兵种符号缩到右边
    let (x0, x1, y0, y1) = if flag::war() { (CW * 0.54, CW * 0.93, CH * 0.18, CH * 0.66) } else { (CW * 0.16, CW * 0.84, CH * 0.14, CH * 0.72) };
    if flag::war() {
        let (l, r, b, t) = (CW * 0.06, CW * 0.48, CH * 0.24, CH * 0.24 + CW * 0.42 * 0.66);
        flag::draw(m, u.faction, 1.5, 1.0 - fog, |a, d| s(l + (r - l) * a, t + (b - t) * d));
    }
    if let (Some(a), Some(b), Some(c), Some(d)) = (s(x0, y0), s(x1, y0), s(x1, y1), s(x0, y1)) {
        for (p, q) in [(a, b), (b, c), (c, d), (d, a)] {
            seg(m, p, q, lw, ink);
        }
        let dot = |m: &mut Mesh, rr: f32| {
            let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
            let ring: Vec<Pos2> = (0..16).filter_map(|k| {
                let t = k as f32 / 16.0 * std::f32::consts::TAU;
                s(cx + rr * t.cos(), cy + rr * t.sin())
            }).collect();
            fan(m, &ring, ink);
        };
        match u.kind {
            // 步兵 ╳、骑兵 ╱（北约骑兵）、炮兵实心圆点、运输队一道横线加小圆点
            UnitKind::Infantry => {
                seg(m, a, c, lw, ink);
                seg(m, b, d, lw, ink);
            }
            UnitKind::Cavalry => seg(m, d, b, lw, ink),
            UnitKind::Artillery => dot(m, (y1 - y0) * 0.26),
            UnitKind::Transport => {
                if let (Some(l), Some(r)) = (s(x0, (y0 + y1) * 0.5), s(x1, (y0 + y1) * 0.5)) {
                    seg(m, l, r, lw, ink);
                }
                dot(m, (y1 - y0) * 0.14);
            }
        }
        // 连级标记：符号框上方一道竖线
        if let (Some(p), Some(q)) = (s((x0 + x1) * 0.5, y1 + CH * 0.06), s((x0 + x1) * 0.5, CH * 0.93)) {
            seg(m, p, q, lw, ink);
        }
    }
    let _ = (c0, labels);
}

// ---------------------------------------------------------------- 自动演示

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 演示镜头：全图 → 推近交战区 → 环绕并压低视角 → 俯视 → 拉回全图，40 秒一轮。
fn demo_camera(app: &mut App, w: &WatchFrame, rect: Rect, world_w: f32, world_h: f32, map_center: V3, dt: f32) {
    let t = (app.started_at.elapsed().as_secs_f32() - 1.0).max(0.0) % 40.0;
    let half = (FOV.to_radians() * 0.5).tan();
    let aspect = rect.width() / rect.height().max(1.0);
    let (across, depth) = view_extent(app.cam_yaw, world_w, world_h);
    let fit = (across / (2.0 * half * aspect)).max(depth * 0.92 / (2.0 * half)) * 1.12;
    // 关注点：本回合交战最密的地方（偏向镜头正看着的一带，免得来回跳）；没有交战就看双方部队的中心
    // 某方视角下只跟随这一方看得见的交战（不把镜头带进迷雾）
    let mask = sight_mask(w, app.perspective);
    let (cols, rows) = (w.cols, w.rows);
    let ev: Vec<V3> = w.events.iter().filter(|e| seen_at(&mask, cols, rows, e.at)).map(|e| ground(e.at)).collect();
    let fighting = !ev.is_empty();
    let pts: Vec<V3> = if fighting {
        ev
    } else {
        w.units.iter().filter(|u| unit_shown(&mask, app.perspective, cols, rows, u)).map(|u| ground(u.pos)).collect()
    };
    let gap = |a: V3, b: V3| { let d = a + b * -1.0; (d.x * d.x + d.y * d.y + d.z * d.z).sqrt() };
    let reach = HEX * SQRT3 * 5.0;
    let hot = |p: V3| pts.iter().filter(|&&q| gap(p, q) <= reach).count() as f32 - gap(p, app.cam3.target) / (reach * 2.0);
    let pts: Vec<V3> = match fighting.then(|| pts.iter().copied().max_by(|&a, &b| hot(a).total_cmp(&hot(b)))).flatten() {
        Some(c) => pts.iter().copied().filter(|&q| gap(c, q) <= reach).collect(),
        None => pts,
    };
    let focus = if pts.is_empty() { map_center } else { pts.iter().fold(V3::default(), |a, &b| a + b) * (1.0 / pts.len() as f32) };
    let near = (fit * 0.27).max(90.0);
    let (p_def, p_low, p_top) = (DEFAULT_PITCH.to_radians(), 34f32.to_radians(), 82f32.to_radians());
    // 总览机位：默认俯瞰全图；镜头转过朝向（--cam-hq）时改成站在己方大本营身后、压低视角往敌方看
    let (ov_center, ov_dist, ov_pitch) = if app.cam_yaw != 0.0 && w.campaign().is_none() {
        let hq = ground(if app.cam_yaw > 0.0 { w.hq_red } else { w.hq_blue });
        (hq + (map_center - hq) * 0.5, fit * 0.62, 32f32.to_radians())
    } else {
        (map_center, fit, p_def)
    };
    let (dist, pitch, yaw, tgt_k) = if t < 6.0 {
        (ov_dist, ov_pitch, 0.0, 0.0)
    } else if t < 13.0 {
        let k = smooth((t - 6.0) / 7.0);
        (ov_dist + (near - ov_dist) * k, ov_pitch + (p_def - ov_pitch) * k, 0.0, k)
    } else if t < 25.0 {
        let k = smooth((t - 13.0) / 12.0);
        (near, p_def + (p_low - p_def) * k, 0.9 * k, 1.0)
    } else if t < 32.0 {
        let k = smooth((t - 25.0) / 7.0);
        (near * (1.0 + 0.6 * k), p_low + (p_top - p_low) * k, 0.9 * (1.0 - k), 1.0)
    } else {
        let k = smooth((t - 32.0) / 8.0);
        (near * 1.6 + (ov_dist - near * 1.6) * k, p_top + (ov_pitch - p_top) * k, 0.0, 1.0 - k)
    };
    let want = ov_center + (focus - ov_center) * tgt_k;
    // 关注点平滑跟随，避免随交战位置跳动
    let a = (dt * 1.5).min(1.0);
    app.cam3.target = app.cam3.target + (want - app.cam3.target) * a;
    app.cam3.dist = dist;
    app.cam3.pitch = pitch;
    app.cam3.yaw = app.cam_yaw + yaw;
}

/// 地图在屏幕上横向与纵深方向的世界尺寸（镜头转 90° 时两者互换）。
fn view_extent(yaw: f32, world_w: f32, world_h: f32) -> (f32, f32) {
    if yaw.sin().abs() > 0.7 { (world_h, world_w) } else { (world_w, world_h) }
}

/// 起伏地面：每格 6 个三角形，按坡向打明暗；没有深度缓冲，所以按远近排好再画，近处的山自然挡住远处。
#[allow(clippy::too_many_arguments)]
fn relief_tiles(m: &mut Mesh, pr: &Proj, t: &project571_rs::terrain::Terrain, ctrl: &[u8], (row_lo, row_hi, col_lo, col_hi): (i32, i32, i32, i32), screen: Rect, dist: f32, light: &dyn Fn(Axial, Color32) -> Color32) {
    let mut cells: Vec<(f32, Axial, u8)> = Vec::new();
    for r in row_lo..=row_hi {
        for c in col_lo..=col_hi {
            let a = offset_to_axial(c, r);
            let Some((sc, depth)) = pr.p(ground(a)) else { continue };
            if screen.expand(pr.px(HEX, depth) * 2.0).contains(sc) {
                cells.push((depth, a, ctrl[(r * t.cols + c) as usize]));
            }
        }
    }
    cells.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (depth, a, own) in cells {
        let center = ground(a);
        let v: [V3; 6] = std::array::from_fn(|k| {
            let c = hex_center(a) + super::corner(k) * HEX;
            v3(c.x, c.y, landscape::corner_z(a, k))
        });
        let (c, r) = axial_to_offset(a);
        let base = landscape::tint(t, a, scale(landscape::color(t, a), 0.95 + 0.1 * noise(c, r)), own, 0.18);
        let base = light(a, base);
        let ps: Vec<Pos2> = v.iter().filter_map(|&p| pr.s(p)).collect();
        let (6, Some(pc)) = (ps.len(), pr.s(center)) else { continue };
        for k in 0..6 {
            let j = (k + 1) % 6;
            // 图边：把侧面补到底板
            let nb = Axial { q: a.q + EDGE_DIRS[k].0, r: a.r + EDGE_DIRS[k].1 };
            if t.cell(nb).is_none() && v[k].z.max(v[j].z) > 0.1 {
                quad3(m, pr, [v[k], v[j], v3(v[j].x, v[j].y, 0.0), v3(v[k].x, v[k].y, 0.0)], pr.fog(BOARD_SIDE, depth, dist));
            }
            let n = (v[k] - center).cross(v[j] - center).norm();
            let n = if n.z < 0.0 { -n } else { n };
            let col = pr.fog(shade(base, n), depth, dist);
            fan(m, &[pc, ps[k], ps[j]], col);
        }
        let tpx = pr.px(HEX, depth);
        if tpx > 7.0 {
            let gc = Color32::from_rgba_unmultiplied(10, 14, 18, ((tpx - 7.0) * 7.0).clamp(0.0, 60.0) as u8);
            for k in 0..6 {
                seg(m, ps[k], ps[(k + 1) % 6], 0.8, gc);
            }
        }
    }
}

// ---------------------------------------------------------------- 绘制

enum Obj<'a> {
    /// 一摞兵牌：显示位置、所在格（判断选中）、按兵力从强到弱的部队
    Stack(V3, Axial, Vec<&'a Disp>),
    Hq(Axial, Faction),
    /// 弹道；`shell` 给出时为本回合交火：炮弹沿弹道飞行的进度 0..1
    Arc { from: V3, to: V3, color: Color32, width: f32, shell: Option<f32> },
    Clash(Axial),
}

pub(super) fn board(app: &mut App, ui: &mut egui::Ui) {
    let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    let rect = resp.rect;
    // 天空渐变
    {
        let mut m = Mesh::default();
        let (t, b) = (rect.top(), rect.bottom());
        let top = [rect.left_top(), rect.right_top()];
        let bot = [Pos2::new(rect.right(), b), Pos2::new(rect.left(), b)];
        let bi = m.vertices.len() as u32;
        m.colored_vertex(top[0], SKY_TOP);
        m.colored_vertex(top[1], SKY_TOP);
        m.colored_vertex(bot[0], HAZE);
        m.colored_vertex(bot[1], HAZE);
        m.add_triangle(bi, bi + 1, bi + 2);
        m.add_triangle(bi, bi + 2, bi + 3);
        let _ = t;
        painter.add(Shape::mesh(m));
    }
    let Some(w) = app.frame.clone() else {
        painter.text(rect.center(), Align2::CENTER_CENTER, "正在连接游戏本体……", FontId::proportional(18.0), Color32::GRAY);
        return;
    };
    app.orient(&w);
    let relief = w.terrain.clone().filter(|t| !t.is_flat());
    let (cols, rows) = (w.cols, w.rows);
    let ctrl_v = app.ctrl_view(&w);
    let ctrl = ctrl_v.as_slice();
    if ctrl.len() != (cols * rows) as usize {
        return;
    }
    let night = at_night(&w);
    let blue_at = |c: i32, r: i32| ctrl[(r * cols + c) as usize] == b'b';
    let persp = app.perspective;
    let mask = sight_mask(&w, persp);
    let seen = |a: Axial| seen_at(&mask, cols, rows, a);
    let shown = |u: &WatchUnit| unit_shown(&mask, persp, cols, rows, u);
    let disp = app.display_units();
    let anim_t = app.anim.t();
    let at3 = |d: &Disp| v3(d.at.x, d.at.y, landscape::surface(d.at));
    let inside = |c: i32, r: i32| c >= 0 && r >= 0 && c < cols && r < rows;
    let world_w = HEX * SQRT3 * (cols as f32 + 0.5);
    let world_h = HEX * (1.5 * rows as f32 + 0.5);
    let map_center = v3(world_w * 0.5 - HEX * SQRT3 * 0.5, world_h * 0.5 - HEX, 0.0);

    // ---- 相机：适配 / 键盘 / 鼠标
    if (cols, rows) != app.last_map3 {
        app.last_map3 = (cols, rows);
        app.fit3 = true;
    }
    // 键盘镜头：QE 旋转、WASD 平移、R 复位（在输入框里打字时不算）
    let typing = ui.ctx().egui_wants_keyboard_input();
    let (q, e, r_key) = if typing { (false, false, false) } else { ui.input(|i| (i.key_down(egui::Key::Q), i.key_down(egui::Key::E), i.key_pressed(egui::Key::R))) };
    if r_key {
        app.fit3 = true;
    }
    if app.fit3 {
        let half = (FOV.to_radians() * 0.5).tan();
        let aspect = rect.width() / rect.height().max(1.0);
        let (across, depth) = view_extent(app.cam_yaw, world_w, world_h);
        app.cam3 = Cam3 {
            target: map_center,
            yaw: app.cam_yaw,
            pitch: DEFAULT_PITCH.to_radians(),
            dist: (across / (2.0 * half * aspect)).max(depth * 0.92 / (2.0 * half)) * 1.12 * app.cam_zoom,
        };
        app.cam_zoom = 1.0;
        app.fit3 = false;
    }
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    // 自动演示：镜头按脚本巡游；用户一动鼠标就交还手动控制
    if app.demo {
        let touched = resp.dragged() || ui.input(|i| i.smooth_scroll_delta.y.abs() > 0.5 || i.zoom_delta() != 1.0 || i.key_down(egui::Key::Q) || i.key_down(egui::Key::E));
        if touched {
            app.demo = false;
        } else {
            demo_camera(app, &w, rect, world_w, world_h, map_center, dt);
            ui.ctx().request_repaint();
        }
    }
    if q || e {
        app.cam3.yaw += if q { -1.6 } else { 1.6 } * dt;
        ui.ctx().request_repaint();
    }
    let mut pr = Proj::new(&app.cam3, rect);
    // 亲手指挥时：左键框选 / 点选，选中部队后右键下命令；平移改用中键拖动或 WASD / 方向键，
    // 没选中部队时按住右键拖动照样转镜头
    let commanding = app.cmd.seat.is_some();
    let ordering = commanding && !app.cmd.picked.is_empty();
    let pan_button = if commanding { PointerButton::Middle } else { PointerButton::Primary };
    if resp.dragged_by(pan_button) {
        if let Some(cur) = resp.interact_pointer_pos() {
            let prev = cur - resp.drag_delta();
            if let (Some(g0), Some(g1)) = (pr.ray_ground(prev), pr.ray_ground(cur)) {
                app.cam3.target = app.cam3.target + (g0 - g1);
            }
        }
    }
    if !typing {
        let (kw, ka, ks, kd) = ui.input(|i| {
            (
                i.key_down(egui::Key::W) || i.key_down(egui::Key::ArrowUp),
                (i.key_down(egui::Key::A) && !i.modifiers.command) || i.key_down(egui::Key::ArrowLeft),
                i.key_down(egui::Key::S) || i.key_down(egui::Key::ArrowDown),
                i.key_down(egui::Key::D) || i.key_down(egui::Key::ArrowRight),
            )
        });
        if kw || ka || ks || kd {
            let fwd = v3(pr.f.x, pr.f.y, 0.0).norm();
            let right = v3(fwd.y, -fwd.x, 0.0);
            let step = app.cam3.dist * 0.9 * dt;
            let mut mv = v3(0.0, 0.0, 0.0);
            if kw { mv = mv + fwd; }
            if ks { mv = mv - fwd; }
            if kd { mv = mv - right; }
            if ka { mv = mv + right; }
            app.cam3.target = app.cam3.target + mv * step;
            ui.ctx().request_repaint();
        }
    }
    if (resp.dragged_by(PointerButton::Secondary) && !ordering) || (!commanding && resp.dragged_by(PointerButton::Middle)) {
        let d = resp.drag_delta();
        app.cam3.yaw += d.x * 0.006;
        app.cam3.pitch = (app.cam3.pitch - d.y * 0.005).clamp(PITCH_MIN.to_radians(), PITCH_MAX.to_radians());
    }
    if let Some(hover) = resp.hover_pos() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let factor = pinch * (scroll * 0.002).exp();
        if (factor - 1.0).abs() > 1e-4 {
            let before = Proj::new(&app.cam3, rect).ray_ground(hover);
            app.cam3.dist = (app.cam3.dist / factor).clamp(25.0, (world_w.max(world_h)) * 3.0);
            let after = Proj::new(&app.cam3, rect).ray_ground(hover);
            if let (Some(b), Some(a)) = (before, after) {
                app.cam3.target = app.cam3.target + (b - a);
            }
        }
    }
    // 镜头中心不离开地图太远
    app.cam3.target.x = app.cam3.target.x.clamp(-world_w * 0.2, world_w * 1.2);
    app.cam3.target.y = app.cam3.target.y.clamp(-world_h * 0.2, world_h * 1.2);
    pr = Proj::new(&app.cam3, rect);
    let shift = ui.input(|i| i.modifiers.shift);
    if resp.clicked() {
        if let Some(g) = resp.interact_pointer_pos().and_then(|p| pr.pick(p)) {
            let a = pixel_to_axial(Vec2::new(g.x, g.y));
            let (c, r) = axial_to_offset(a);
            app.selected = if inside(c, r) { Some(a) } else { None };
            if commanding && inside(c, r) {
                app.cmd.pick_hex(&w, a, shift);
            }
        }
    }
    // 选中部队后：右键单击 = 移动 / 进攻；右键按住拖动 = 拉阵线布阵（全面战争式）
    if commanding && resp.clicked_by(PointerButton::Secondary) {
        if let Some(g) = resp.interact_pointer_pos().and_then(|p| pr.pick(p)) {
            let a = pixel_to_axial(Vec2::new(g.x, g.y));
            let (c, r) = axial_to_offset(a);
            if inside(c, r) && app.cmd.active() {
                app.cmd.order_to(&w, a);
            }
        }
    }
    if commanding && app.cmd.active() && !typing && ui.input(|i| i.key_pressed(egui::Key::T)) {
        if let Some(g) = resp.hover_pos().and_then(|p| pr.pick(p)) {
            let a = pixel_to_axial(Vec2::new(g.x, g.y));
            let (c, r) = axial_to_offset(a);
            if inside(c, r) {
                app.cmd.dig_toward(&w, a);
            }
        }
    }
    if ordering && resp.drag_started_by(PointerButton::Secondary) {
        let origin = ui.input(|i| i.pointer.press_origin());
        app.cmd.line_start = origin.and_then(|p| pr.pick(p)).map(|g| Vec2::new(g.x, g.y));
    }
    if let Some(a) = app.cmd.line_start {
        let b = resp.interact_pointer_pos().or(resp.hover_pos()).and_then(|p| pr.pick(p)).map(|g| Vec2::new(g.x, g.y));
        if resp.drag_stopped_by(PointerButton::Secondary) || !ordering {
            if let (Some(b), true) = (b, ordering && app.cmd.active()) {
                if (b - a).length() < HEX * 2.0 {
                    app.cmd.order_to(&w, pixel_to_axial(b));
                } else {
                    app.cmd.order_line(&w, a, b);
                }
            }
            app.cmd.line_start = None;
            app.cmd.preview.clear();
        } else if let Some(b) = b {
            app.cmd.preview = if (b - a).length() < HEX * 2.0 { Vec::new() } else { app.cmd.line_plan(&w, a, b).into_iter().map(|(_, c)| c).collect() };
        }
    }
    // 框选
    if commanding {
        if resp.drag_started_by(PointerButton::Primary) {
            app.cmd.box_start = resp.interact_pointer_pos();
        }
        if let (Some(a), Some(b)) = (app.cmd.box_start, resp.interact_pointer_pos().or(resp.hover_pos())) {
            let r = Rect::from_two_pos(a, b);
            if resp.drag_stopped_by(PointerButton::Primary) {
                if let Some(side) = app.cmd.side() {
                    if !shift {
                        app.cmd.picked.clear();
                    }
                    for d in disp.iter().filter(|d| d.u.faction == side) {
                        if pr.s(at3(d)).is_some_and(|p| r.contains(p)) {
                            app.cmd.picked.insert(d.u.id.clone());
                        }
                    }
                }
                app.cmd.box_start = None;
            } else if resp.dragged_by(PointerButton::Primary) {
                painter.rect(r, 0.0, Color32::from_rgba_unmultiplied(253, 224, 71, 24), Stroke::new(1.2, SELECT), egui::StrokeKind::Inside);
            } else {
                app.cmd.box_start = None;
            }
        }
    }
    let dist = app.cam3.dist;

    // ---- 可见范围：屏幕四角与边中点打到地面的范围（打不到地面的方向取远处）
    let mut lo = v3(f32::MAX, f32::MAX, 0.0);
    let mut hi = v3(f32::MIN, f32::MIN, 0.0);
    let far = app.cam3.target + v3(pr.f.x, pr.f.y, 0.0).norm() * (dist * 6.0);
    for sp in [rect.left_top(), rect.center_top(), rect.right_top(), rect.left_center(), rect.right_center(), rect.left_bottom(), rect.center_bottom(), rect.right_bottom()] {
        let g = pr.ray_ground(sp).unwrap_or(far);
        let g = if (g - app.cam3.target).len() > dist * 6.0 { far } else { g };
        lo = v3(lo.x.min(g.x), lo.y.min(g.y), 0.0);
        hi = v3(hi.x.max(g.x), hi.y.max(g.y), 0.0);
    }
    let row_lo = ((lo.y / (1.5 * HEX)).floor() as i32 - 2).max(0);
    let row_hi = ((hi.y / (1.5 * HEX)).ceil() as i32 + 2).min(rows - 1);
    let col_lo = ((lo.x / (SQRT3 * HEX)).floor() as i32 - 2).max(0);
    let col_hi = ((hi.x / (SQRT3 * HEX)).ceil() as i32 + 2).min(cols - 1);
    let screen = rect.expand(40.0);

    // ---- 地图板侧面（厚度）
    {
        let mut m = Mesh::default();
        let thick = v3(0.0, 0.0, -7.0);
        let (x0, x1, y0, y1) = (-HEX * SQRT3 * 0.5, world_w - HEX * SQRT3 * 0.5, -HEX, world_h - HEX);
        let step = HEX * SQRT3;
        let mut edge = |a: V3, b: V3, nrm: V3| {
            if (pr.eye - a).dot(nrm) <= 0.0 {
                return;
            }
            let n = ((b - a).len() / step).ceil().max(1.0) as i32;
            for k in 0..n {
                let p = a + (b - a) * (k as f32 / n as f32);
                let q2 = a + (b - a) * ((k + 1) as f32 / n as f32);
                let col = pr.p(p).map(|x| pr.fog(shade(BOARD_SIDE, nrm), x.1, dist)).unwrap_or(BOARD_SIDE);
                quad3(&mut m, &pr, [p, q2, q2 + thick, p + thick], col);
            }
        };
        edge(v3(x0, y1, 0.0), v3(x1, y1, 0.0), v3(0.0, 1.0, 0.0));
        edge(v3(x1, y0, 0.0), v3(x0, y0, 0.0), v3(0.0, -1.0, 0.0));
        edge(v3(x0, y0, 0.0), v3(x0, y1, 0.0), v3(-1.0, 0.0, 0.0));
        edge(v3(x1, y1, 0.0), v3(x1, y0, 0.0), v3(1.0, 0.0, 0.0));
        painter.add(Shape::mesh(m));
    }

    // ---- 地面六角格
    let corners: Vec<V3> = (0..6).map(|k| {
        let c = corner(k) * HEX;
        v3(c.x, c.y, 0.0)
    }).collect();
    // 某格第 k 个角在地面上的位置（起伏地面上三格共用一个角）
    let vert = |a: Axial, k: usize| {
        let c = hex_center(a) + corner(k) * HEX;
        v3(c.x, c.y, landscape::corner_z(a, k))
    };
    let mut tiles = Mesh::default();
    let mut grid = Mesh::default();
    if let Some(t) = &relief {
        relief_tiles(&mut tiles, &pr, t, ctrl, (row_lo, row_hi, col_lo, col_hi), screen, dist, &|a, c| {
            let c = if night { moonlit(c) } else { c };
            if seen(a) { c } else { fogged(c) }
        });
    }
    for r in row_lo..=row_hi {
        for c in col_lo..=col_hi {
            if relief.is_some() {
                break;
            }
            let center = ground(offset_to_axial(c, r));
            let Some((sc, depth)) = pr.p(center) else { continue };
            let tpx = pr.px(HEX, depth);
            if !screen.expand(tpx * 2.0).contains(sc) {
                continue;
            }
            let pts: Vec<Option<Pos2>> = corners.iter().map(|&k| pr.s(center + k)).collect();
            if pts.iter().any(|p| p.is_none()) {
                continue;
            }
            let pts: Vec<Pos2> = pts.into_iter().flatten().collect();
            let own = ctrl[(r * cols + c) as usize];
            let nz = noise(c, r);
            let base = match own {
                b'b' => scale(mix(TERRAIN, TINT_BLUE, 0.42), 0.9 + 0.16 * nz),
                b'r' => scale(mix(TERRAIN, TINT_RED, 0.42), 0.9 + 0.16 * nz),
                _ => scale(TERRAIN, 0.9 + 0.16 * nz),
            };
            let base = if night { moonlit(base) } else { base };
            let base = if seen(offset_to_axial(c, r)) { base } else { fogged(base) };
            fan(&mut tiles, &pts, pr.fog(base, depth, dist));
            if tpx > 7.0 {
                let gc = Color32::from_rgba_unmultiplied(10, 14, 18, ((tpx - 7.0) * 9.0).clamp(0.0, 90.0) as u8);
                for k in 0..6 {
                    seg(&mut grid, pts[k], pts[(k + 1) % 6], 0.8, gc);
                }
            }
        }
    }
    painter.add(Shape::mesh(tiles));
    painter.add(Shape::mesh(grid));
    if let Some(c) = w.campaign() {
        let px = pr.px(HEX, dist);
        landscape::draw_map_marks(&painter, &w, c, px, &|p| pr.s(v3(p.x, p.y, landscape::surface(p) + 0.4)).filter(|s| screen.contains(*s)));
    }

    // ---- 战线：发光的立墙
    {
        let mut m = Mesh::default();
        for r in row_lo..=row_hi {
            for c in col_lo..=col_hi {
                if !blue_at(c, r) {
                    continue;
                }
                let pos = offset_to_axial(c, r);
                for (k, (dq, dr)) in EDGE_DIRS.iter().enumerate() {
                    let nb = Axial { q: pos.q + dq, r: pos.r + dr };
                    let (nc, nr) = axial_to_offset(nb);
                    // 战线画在蓝方势力范围和红方（或两边等距的中间线）相接的地方
                    if !inside(nc, nr) || !matches!(ctrl[(nr * cols + nc) as usize], b'r' | b't') {
                        continue;
                    }
                    let a = vert(pos, k);
                    let b = vert(pos, (k + 1) % 6);
                    let h = v3(0.0, 0.0, 2.4);
                    if let (Some(pa), Some(pb), Some(pha), Some(phb)) = (pr.s(a), pr.s(b), pr.s(a + h), pr.s(b + h)) {
                        let bi = m.vertices.len() as u32;
                        let glow = Color32::from_rgba_unmultiplied(255, 236, 160, 190);
                        let fade = Color32::from_rgba_unmultiplied(255, 236, 160, 0);
                        m.colored_vertex(pa, glow);
                        m.colored_vertex(pb, glow);
                        m.colored_vertex(phb, fade);
                        m.colored_vertex(pha, fade);
                        m.add_triangle(bi, bi + 1, bi + 2);
                        m.add_triangle(bi, bi + 2, bi + 3);
                        seg(&mut m, pa, pb, 1.6, Color32::from_rgb(255, 244, 200));
                    }
                }
            }
        }
        painter.add(Shape::mesh(m));
    }

    let visible = |a: Axial| {
        let (c, r) = axial_to_offset(a);
        c >= col_lo && c <= col_hi && r >= row_lo && r <= row_hi
    };

    // ---- 行军箭头（贴地）
    {
        let mut m = Mesh::default();
        for d in disp.iter().filter(|d| d.alpha >= 1.0 && visible(d.u.pos) && d.u.bombard_target.is_none() && shown(&d.u)) {
            let u = &d.u;
            let Some(n) = u.next else { continue };
            let (a, b) = (at3(d), ground(n));
            if (b - a).len() < 5.0 {
                continue;
            }
            let Some((_, depth)) = pr.p(a) else { continue };
            if pr.px(HEX, depth) < 5.0 {
                continue;
            }
            let dir = (b - a).norm();
            let side = v3(-dir.y, dir.x, 0.0);
            let col = flag::edge(u.faction).gamma_multiply(0.8);
            let z = v3(0.0, 0.0, 0.3);
            let s0 = a + dir * 4.0 + z;
            let s1 = a + dir * 11.0 + z;
            let tip = a + dir * 15.5 + z;
            quad3(&mut m, &pr, [s0 + side * 0.9, s1 + side * 0.9, s1 - side * 0.9, s0 - side * 0.9], col);
            if let (Some(p1), Some(p2), Some(p3)) = (pr.s(s1 + side * 2.6), pr.s(tip), pr.s(s1 - side * 2.6)) {
                fan(&mut m, &[p1, p2, p3], col);
            }
        }
        painter.add(Shape::mesh(m));
    }

    // ---- 选中格 / 悬停格（贴地）
    let ring = |a: Axial, col: Color32, wd: f32| {
        let center = ground(a);
        let pts: Vec<Pos2> = (0..6).filter_map(|k| pr.s(center + (vert(a, k) - center) * 0.92 + v3(0.0, 0.0, 0.2))).collect();
        if pts.len() == 6 {
            painter.add(Shape::closed_line(pts, Stroke::new(wd, col)));
        }
    };
    let hover_hex = resp.hover_pos().and_then(|h| pr.pick(h)).map(|g| pixel_to_axial(Vec2::new(g.x, g.y)));
    if let Some(h) = hover_hex {
        let (c, r) = axial_to_offset(h);
        if inside(c, r) {
            ring(h, Color32::from_rgba_unmultiplied(255, 255, 255, 90), 1.2);
        }
    }
    if let Some(a) = app.selected {
        ring(a, SELECT, 2.4);
    }
    // 指挥链面板点中的编队：它的部队所在格画青色圈
    if !app.chain_hl.is_empty() {
        let mut cells: Vec<Axial> = disp.iter().filter(|d| app.chain_hl.contains(&d.u.id)).map(|d| d.u.pos).collect();
        cells.sort_by_key(|a| (a.q, a.r));
        cells.dedup();
        for a in cells {
            ring(a, CHAIN_HL, 2.2);
        }
    }
    // 亲手指挥：选中部队到目的地的连线与目标格
    if commanding {
        let mut m = Mesh::default();
        let mut targets: Vec<Axial> = Vec::new();
        for d in disp.iter().filter(|d| app.cmd.picked.contains(&d.u.id)) {
            if let Some(&t) = app.cmd.dest.get(&d.u.id) {
                if let (Some(a), Some(b)) = (pr.s(at3(d) + v3(0.0, 0.0, 0.4)), pr.s(ground(t) + v3(0.0, 0.0, 0.4))) {
                    seg(&mut m, a, b, 1.4, Color32::from_rgba_unmultiplied(253, 224, 71, 150));
                }
                if !targets.contains(&t) {
                    targets.push(t);
                }
            }
        }
        painter.add(Shape::mesh(m));
        for t in targets {
            ring(t, Color32::from_rgba_unmultiplied(253, 224, 71, 200), 1.6);
        }
        // 布阵：部署区边界
        if let (Some(sh), Some(me)) = (&app.solo, app.cmd.side()) {
            if sh.deploying.load(std::sync::atomic::Ordering::Relaxed) {
                let pts: Vec<Pos2> = super::solo::deploy_border(cols, rows, me).into_iter().filter_map(|p| pr.s(v3(p.x, p.y, landscape::surface(p) + 0.3))).collect();
                painter.add(Shape::line(pts, Stroke::new(3.0, Color32::from_rgb(120, 220, 140))));
            }
        }
        // 拉阵线的预览
        if let Some(a) = app.cmd.line_start {
            if let (Some(pa), Some(pb)) = (pr.s(v3(a.x, a.y, 0.3)), resp.interact_pointer_pos()) {
                painter.line_segment([pa, pb], Stroke::new(2.0, Color32::from_rgba_unmultiplied(120, 220, 140, 200)));
            }
        }
        for &c in &app.cmd.preview {
            ring(c, Color32::from_rgb(120, 220, 140), 2.0);
        }
    }

    // ---- 立体物体：按深度从远到近
    let mut objs: Vec<(f32, Obj)> = Vec::new();
    for (hq, f) in [(w.hq_blue, Faction::Blue), (w.hq_red, Faction::Red)] {
        if let Some((_, depth)) = pr.p(ground(hq)) {
            objs.push((depth + 0.5, Obj::Hq(hq, f)));
        }
    }
    // 停在格心的同格部队叠成一摞；正在两格之间行军的、正在淡出的单独画
    let mut stacks: HashMap<(i32, i32, usize), Vec<&Disp>> = HashMap::new();
    for (k, d) in disp.iter().enumerate().filter(|(_, d)| visible(d.u.pos) && shown(&d.u)) {
        let key = if d.moving { (0, 0, k + 1) } else { (d.u.pos.q, d.u.pos.r, 0) };
        stacks.entry(key).or_default().push(d);
    }
    for (_, mut v) in stacks {
        let base = at3(v[0]);
        let Some((sc, depth)) = pr.p(base) else { continue };
        if !screen.contains(sc) {
            continue;
        }
        // 战斗单位压在运输队上面；同类按兵力
        v.sort_by(|a, b| is_combat(b.u.kind).cmp(&is_combat(a.u.kind)).then(b.u.strength.total_cmp(&a.u.strength)).then(a.u.id.cmp(&b.u.id)));
        let hex = v[0].u.pos;
        objs.push((depth, Obj::Stack(base, hex, v)));
    }
    // 炮兵持续炮击：细弹道；本回合交火：炮弹沿弹道飞行
    for d in disp.iter().filter(|d| d.alpha >= 1.0 && visible(d.u.pos) && shown(&d.u)) {
        if let Some(t) = d.u.bombard_target {
            if let Some((_, depth)) = pr.p(at3(d)) {
                objs.push((depth, Obj::Arc { from: at3(d), to: ground(t), color: Color32::from_rgba_unmultiplied(255, 150, 60, 34), width: 0.8, shell: None }));
            }
        }
    }
    for e in w.events.iter().filter(|e| seen(e.at)) {
        let Some((_, depth)) = pr.p(ground(e.at)) else { continue };
        if e.kind == "ranged" {
            for f in e.from.iter().filter(|&&f| seen(f)) {
                objs.push((depth - 0.5, Obj::Arc { from: ground(*f), to: ground(e.at), color: Color32::from_rgba_unmultiplied(255, 170, 70, 150), width: 1.6, shell: Some(anim_t) }));
            }
        } else {
            objs.push((depth - 1.0, Obj::Clash(e.at)));
        }
    }
    objs.sort_by(|a, b| b.0.total_cmp(&a.0));

    let ax = CounterAxes::new(&pr);
    let blink = (ui.input(|i| i.time) * 4.0).sin() as f32 * 0.5 + 0.5;
    let trench_at = |a: Axial| {
        let (c, r) = axial_to_offset(a);
        w.tile_trench.get((r * w.cols + c) as usize).copied().unwrap_or(0)
    };
    for (depth, obj) in &objs {
        match obj {
            Obj::Stack(base, hex, v) => {
                let base = *base;
                let hpx = pr.px(CH, *depth) * app.cam3.pitch.sin();
                let fade = v[0].alpha;
                let blue = v[0].u.faction == Faction::Blue;
                // 溃退中的连：兵牌一闪一闪（在亮和发灰之间来回）
                let routing = v.iter().any(|d| d.u.routing);
                let blink = if routing {
                    painter.ctx().request_repaint();
                    let t = painter.ctx().input(|i| i.time) as f32;
                    0.5 + 0.5 * (t * 7.0).sin()
                } else {
                    0.0
                };
                // 只有运输队的一摞画成小一号的牌子（辅助兵种）
                let small = v[0].u.kind == UnitKind::Transport;
                let body = if blue { flag::block(Faction::Blue) } else { flag::block(Faction::Red) };
                let body = mix(body, HAZE, (1.0 - fade).max(blink * 0.8));
                let selected = app.selected == Some(*hex) || v.iter().any(|d| app.cmd.picked.contains(&d.u.id));
                if hpx < 3.0 {
                    let p = pr.s(base).unwrap();
                    painter.rect_filled(Rect::from_center_size(p, Vec2::splat(2.4)), 0.0, if blue { flag::edge(Faction::Blue) } else { flag::edge(Faction::Red) });
                    continue;
                }
                if hpx < 10.0 {
                    let dug = if v.iter().any(|d| d.u.entrench > 0) { trench_at(*hex) } else { 0 };
                    if dug > 0 {
                        let mut tm = Mesh::default();
                        trench(&mut tm, &pr, ground(*hex), dug, 0.0);
                        painter.add(Shape::mesh(tm));
                    }
                    // 平面小牌：色块 + 白边 + 兵力条
                    let p = pr.s(base + v3(0.0, 0.0, 3.0)).unwrap();
                    let sz = Vec2::new(hpx * 1.5, hpx) * if small { 0.55 } else { 1.0 };
                    let rr = Rect::from_center_size(p, sz);
                    painter.rect_filled(rr, 1.0, body);
                    painter.rect_stroke(rr, 1.0, Stroke::new(if selected { 2.0 } else { 1.0 }, if selected { flag::picked(SELECT) } else { scale(body, 1.5) }), egui::StrokeKind::Outside);
                    // 小牌上也只画北约符号
                    if hpx >= 6.0 {
                        let mut ir = rr.shrink2(Vec2::new(sz.x * 0.18, sz.y * 0.2));
                        if flag::war() {
                            let fw = sz.x * 0.46;
                            let fr = Rect::from_center_size(Pos2::new(rr.left() + sz.x * 0.27, rr.center().y), Vec2::new(fw, fw * 0.66));
                            painter.add(Shape::mesh(flag::mesh(v[0].u.faction, fr, 1.0)));
                            ir.set_left(rr.left() + sz.x * 0.57);
                            ir.set_right(rr.right() - sz.x * 0.07);
                        }
                        let st = Stroke::new(1.0, flag::ink(SYMBOL_LINE));
                        painter.rect_stroke(ir, 0.0, st, egui::StrokeKind::Middle);
                        match v[0].u.kind {
                            UnitKind::Infantry => {
                                painter.line_segment([ir.left_top(), ir.right_bottom()], st);
                                painter.line_segment([ir.right_top(), ir.left_bottom()], st);
                            }
                            UnitKind::Cavalry => {
                                painter.line_segment([ir.left_bottom(), ir.right_top()], st);
                            }
                            UnitKind::Artillery => {
                                painter.circle_filled(ir.center(), ir.height() * 0.25, flag::ink(SYMBOL_LINE));
                            }
                            UnitKind::Transport => {
                                painter.line_segment([ir.left_center(), ir.right_center()], st);
                                painter.circle_filled(ir.center(), ir.height() * 0.15, flag::ink(SYMBOL_LINE));
                            }
                        }
                    }
                    continue;
                }
                // 阵亡的连在这一段过渡里淡出
                let fog = ((depth - dist * 0.9) / (dist * 2.5)).clamp(0.0, 0.5).max(1.0 - fade).max(blink * 0.8);
                let small_ax = CounterAxes { a: ax.a * 0.55, wv: ax.wv * 0.55, n: ax.n, lift: ax.lift };
                let ax = if small { &small_ax } else { &ax };
                let mut m = Mesh::default();
                let mut labels = Vec::new();
                trench(&mut m, &pr, ground(*hex), if v.iter().any(|d| d.u.entrench > 0) { trench_at(*hex) } else { 0 }, fog);
                // 像筹码一样往上叠：兵力最强的连在最上面，每层略微错开露出下面的边
                let shown = v.len().min(3);
                for level in 0..shown {
                    let k = shown - 1 - level;
                    let off = ax.n * (level as f32 * LAYER) + ax.a * (level as f32 * 0.7) + ax.wv * (level as f32 * 0.9);
                    counter(&mut m, &pr, ax, base + off, &v[k].u, fog, selected && k == 0, k == 0 && fade >= 1.0, &mut labels);
                }
                painter.add(Shape::mesh(m));
                for l in labels {
                    painter.text(l.at, Align2::CENTER_CENTER, l.text, FontId::proportional(l.size), l.color);
                }
                // 溃退中的连：在这摞上方插白旗
                if v.iter().any(|d| d.u.routing) {
                    if let Some(p) = pr.s(base + v3(0.0, 0.0, ax.lift + shown as f32 * LAYER + 2.0)) {
                        painter.text(p, Align2::CENTER_BOTTOM, "⚑", FontId::proportional((hpx * 0.6).clamp(10.0, 20.0)), Color32::WHITE);
                    }
                }
                if v.len() > 1 && hpx >= 14.0 {
                    let top = (shown - 1) as f32;
                    if let Some(p) = pr.s(base + v3(0.0, 0.0, ax.lift + top * LAYER) + ax.a * (CW * 0.5 + top * 0.7) + ax.wv * (CH * 0.5 + top * 0.9)) {
                        let rad = (hpx * 0.22).clamp(6.0, 12.0);
                        painter.circle_filled(p, rad, Color32::from_rgb(24, 26, 30));
                        painter.circle_stroke(p, rad, Stroke::new(1.0, YELLOW));
                        painter.text(p, Align2::CENTER_CENTER, format!("{}", v.len()), FontId::proportional(rad * 1.2), YELLOW);
                    }
                }
            }
            Obj::Arc { from, to, color, width, shell } => {
                let span = (*to - *from).len();
                let h = span * 0.22 + 4.0;
                let at = |t: f32| *from + (*to - *from) * t + v3(0.0, 0.0, 6.0 * (1.0 - t) + 4.0 * h * t * (1.0 - t));
                match shell {
                    None => {
                        let pts: Vec<Pos2> = (0..=16).filter_map(|k| pr.s(at(k as f32 / 16.0))).collect();
                        if pts.len() >= 2 {
                            painter.add(Shape::line(pts, Stroke::new(*width, *color)));
                        }
                    }
                    Some(t) => {
                        // 炮弹在过渡时间的前 85% 飞完全程，拖一段渐隐的尾迹；落地后冲击圈扩散
                        let s = (t / 0.85).min(1.0);
                        if s < 1.0 {
                            let tail = (s - 0.28).max(0.0);
                            let pts: Vec<Pos2> = (0..=10).filter_map(|k| pr.s(at(tail + (s - tail) * k as f32 / 10.0))).collect();
                            if pts.len() >= 2 {
                                painter.add(Shape::line(pts, Stroke::new(*width, *color)));
                            }
                            if let Some((p, d)) = pr.p(at(s)) {
                                let r = pr.px(0.9, d).clamp(1.5, 4.0);
                                painter.circle_filled(p, r * 1.8, Color32::from_rgba_unmultiplied(255, 170, 70, 60));
                                painter.circle_filled(p, r, Color32::from_rgb(255, 236, 190));
                            }
                        } else if let Some((p, d)) = pr.p(*to + v3(0.0, 0.0, 0.3)) {
                            let k = ((t - 0.85) / 0.15).clamp(0.0, 1.0);
                            let rad = pr.px(HEX * (0.25 + 0.6 * k), d);
                            painter.circle_filled(p, rad * 0.6, Color32::from_rgba_unmultiplied(255, 200, 120, (140.0 * (1.0 - k)) as u8));
                            painter.circle_stroke(p, rad, Stroke::new(1.6, Color32::from_rgba_unmultiplied(255, 140, 40, (220.0 * (1.0 - k * 0.7)) as u8)));
                        }
                    }
                }
            }
            Obj::Hq(at, f) => {
                let base = ground(*at);
                let col = if *f == Faction::Blue { flag::edge(Faction::Blue) } else { flag::edge(Faction::Red) };
                let cloth = if *f == Faction::Blue { flag::block(Faction::Blue) } else { flag::block(Faction::Red) };
                // 地面双圈
                for (k, wd) in [(0.95f32, 2.4f32), (0.75, 1.2)] {
                    let pts: Vec<Pos2> = corners.iter().filter_map(|&c| pr.s(base + c * k + v3(0.0, 0.0, 0.25))).collect();
                    if pts.len() == 6 {
                        painter.add(Shape::closed_line(pts, Stroke::new(wd, col)));
                    }
                }
                // 旗杆与旗（旗面朝向镜头的右方）
                let top = base + v3(0.0, 0.0, 22.0);
                let side = v3(pr.r.x, pr.r.y, 0.0).norm();
                if let (Some(p0), Some(p1)) = (pr.s(base), pr.s(top)) {
                    let mut m = Mesh::default();
                    let d = pr.p(base).map(|x| x.1).unwrap_or(dist);
                    seg(&mut m, p0, p1, pr.px(0.6, d).clamp(1.2, 4.0), Color32::from_rgb(210, 200, 170));
                    let f0 = top;
                    let f1 = top + side * 11.0 + v3(0.0, 0.0, -1.5);
                    let f2 = top + side * 11.0 + v3(0.0, 0.0, -7.5);
                    let f3 = top + v3(0.0, 0.0, -7.0);
                    quad3(&mut m, &pr, [f0, f1, f2, f3], shade(cloth, -pr.f));
                    if flag::war() {
                        flag::draw(&mut m, *f, 1.5, 1.0, |a, d| pr.s(f0 + (f1 - f0) * a + (f3 - f0) * d));
                    }
                    if let (Some(a), Some(b), Some(c), Some(e)) = (pr.s(f0), pr.s(f1), pr.s(f2), pr.s(f3)) {
                        for (x, y) in [(a, b), (b, c), (c, e), (e, a)] {
                            seg(&mut m, x, y, 1.2, col);
                        }
                        let star = Pos2::new((a.x + b.x + c.x + e.x) / 4.0, (a.y + b.y + c.y + e.y) / 4.0);
                        painter.add(Shape::mesh(m));
                        let size = (b - a).length().clamp(8.0, 30.0) * 0.55;
                        if !flag::war() {
                            painter.text(star, Align2::CENTER_CENTER, "★", FontId::proportional(size), Color32::from_rgb(250, 226, 120));
                        }
                        if size > 9.0 {
                            painter.text(p1 + Vec2::new(0.0, -6.0), Align2::CENTER_BOTTOM, "大本营", FontId::proportional((size * 0.7).clamp(10.0, 16.0)), col);
                        }
                    } else {
                        painter.add(Shape::mesh(m));
                    }
                }
            }
            Obj::Clash(at) => {
                // 交叉刀剑（悬浮在接战格上方）
                if let Some((p, d)) = pr.p(ground(*at) + v3(0.0, 0.0, CH + 6.0)) {
                    let s = pr.px(4.0, d).clamp(4.0, 18.0);
                    let col = Color32::from_rgb(255, 214, 90);
                    let st = Stroke::new((s * 0.22).max(1.2), col);
                    painter.circle_filled(p, s * 1.25, Color32::from_rgba_unmultiplied(30, 24, 10, 170));
                    painter.line_segment([p + Vec2::new(-s, -s), p + Vec2::new(s, s)], st);
                    painter.line_segment([p + Vec2::new(s, -s), p + Vec2::new(-s, s)], st);
                    painter.line_segment([p + Vec2::new(-s * 0.9, s * 0.4), p + Vec2::new(-s * 0.4, s * 0.9)], st);
                    painter.line_segment([p + Vec2::new(s * 0.9, s * 0.4), p + Vec2::new(s * 0.4, s * 0.9)], st);
                }
                if let Some((p, d)) = pr.p(ground(*at) + v3(0.0, 0.0, 0.3)) {
                    painter.circle_stroke(p, pr.px(HEX * 0.7, d), Stroke::new(1.4, Color32::from_rgba_unmultiplied(255, 214, 90, (120.0 + 120.0 * blink) as u8)));
                }
            }
        }
    }
    if !w.events.is_empty() {
        ui.ctx().request_repaint(); // 弹着点 / 接战标记有呼吸动画
    }

    if let Some(c) = w.campaign() {
        landscape::draw_frame_marks(&painter, rect, c, {
            let n = landscape::north(c);
            Vec2::new(pr.r.x * n.x + pr.r.y * n.y, -(pr.u.x * n.x + pr.u.y * n.y))
        });
    }
    // ---- 浮窗：选中部队的属性卡片、复盘解说弹框
    overlay::draw(app, ui, rect, &w, &|a: Axial| pr.s(ground(a)).filter(|p| rect.contains(*p)));

    // ---- 角落提示
    let hint = match hover_hex {
        Some(h) if inside(axial_to_offset(h).0, axial_to_offset(h).1) => {
            let (c, r) = axial_to_offset(h);
            format!("({c}, {r})  ")
        }
        _ => String::new(),
    };
    painter.text(
        rect.left_bottom() + Vec2::new(8.0, -8.0),
        Align2::LEFT_BOTTOM,
        if app.cmd.seat.is_some() {
            format!("{hint}WASD 平移 · Q/E 旋转 · 滚轮缩放 · 右键拖动转镜头（没选中部队时）· R 复位")
        } else {
            format!("{hint}左键 / WASD 平移 · 右键旋转/俯仰 · 滚轮缩放 · Q/E 旋转 · R 复位")
        },
        FontId::proportional(12.0),
        Color32::from_gray(150),
    );
}

#[cfg(test)]
mod trench_tests {
    use super::*;

    /// 朝哪个方向挖的，沙袋就画在朝那个方向的边上，和阵营无关
    #[test]
    fn sandbags_are_drawn_on_the_side_that_was_dug() {
        let me = offset_to_axial(5, 5);
        for d in 0..6 {
            let mut dug = [0; 6];
            dug[d] = 100;
            let code = trench_code(&dug);
            let edges: Vec<usize> = (0..6).filter(|&k| trench_on_edge(code, k) > 0).collect();
            assert_eq!(edges.len(), 1);
            let mid = (corner(edges[0]) + corner((edges[0] + 1) % 6)) * 0.5;
            let to = hex_center(me.neighbors()[d]) - hex_center(me);
            assert!(mid.normalized().dot(to.normalized()) > 0.99, "方向 {d} 画到了第 {} 条边", edges[0]);
        }
    }
}
