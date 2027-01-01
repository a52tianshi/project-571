//! 地形高度：每格海拔、走一格的代价、视线遮挡、随机地图。整局不变，用 `Arc` 共享。
//! 规则见 docs/rules.md「高度」。

use crate::engine::{axial_to_offset, hex_distance, offset_to_axial, Axial, Pcg, VISION_RANGE};
use crate::campaign::{Campaign, CITY, LAND, OUTSIDE, PADDY, SCRUB, TOWN, WATER, WOOD};
use crate::engine::Faction;
use std::sync::{Arc, OnceLock};

/// 海拔一档多少米；高度一律按档存。
pub const HEIGHT_STEP_M: i32 = 10;
/// 最高海拔（档）：30 = 300 米。
pub const HEIGHT_MAX: u8 = 30;
/// 上坡每升一档多要的行军进度（平地一格 6 点）。
pub const CLIMB_COST: i32 = 1;
/// 相邻两格差超过几档算陡崖：走不过去、不能近战、控制区不延伸。
pub const CLIFF_STEPS: i32 = 10;
/// 中间的格子比视线高出几档以上才算挡住。
pub const SIGHT_MARGIN: i32 = 1;
/// 往高处打（近战、直射、近战反击），目标每高一档伤害减多少，以及最多减多少。
pub const UPHILL_PENALTY: f64 = 0.03;
pub const UPHILL_PENALTY_MAX: f64 = 0.30;
/// 打城区里的部队（近战、直射、炮击），伤害乘这个数。
pub const CITY_COVER: f64 = 0.7;
/// 走进水田、灌丛疏林、密林，各多要多少行军进度。
pub const PADDY_COST: i32 = 3;
/// 装船、下船各要多少行军进度：步兵 96 / 3 = 32 回合 = 2 小时。到了水上照平地走。
pub const EMBARK_COST: i32 = 96;
pub const SCRUB_COST: i32 = 1;
pub const WOOD_COST: i32 = 3;
/// 打灌丛疏林、密林里的部队，伤害乘这个数。
pub const SCRUB_COVER: f64 = 0.9;
pub const WOOD_COVER: f64 = 0.8;
/// 灌丛疏林、密林里的部队，最远几格才被发现。
pub const SCRUB_HIDE: i32 = 6;
pub const WOOD_HIDE: i32 = 4;
/// 密林有几档高（20 米），会挡住后面；视线两头的树不算。
pub const WOOD_TALL: u8 = 2;
/// 走路用的高度表里水面的高度：和任何陆地都差出陡崖，所以走不进去。
const WALL: u8 = 255;

const R: i32 = VISION_RANGE;
const SPAN: usize = (2 * R + 1) as usize;
/// 半径 R 内除自己外的格子数（3R(R+1) = 330），位图用 6 个 u64。
const WORDS: usize = 6;

/// 半径 R 内每个相对位置：序号，以及视线逐步经过的格子（正好从两格之间穿过时有两个，两个都挡住才算挡）。
struct Rays {
    index: [[u16; SPAN]; SPAN],
    list: Vec<(Axial, Vec<[Axial; 2]>)>,
}

fn rays() -> &'static Rays {
    static RAYS: OnceLock<Rays> = OnceLock::new();
    RAYS.get_or_init(|| {
        let zero = Axial { q: 0, r: 0 };
        let mut list = Vec::new();
        let mut index = [[u16::MAX; SPAN]; SPAN];
        for q in -R..=R {
            for r in -R..=R {
                let d = Axial { q, r };
                let n = hex_distance(zero, d);
                if n == 0 || n > R {
                    continue;
                }
                index[(q + R) as usize][(r + R) as usize] = list.len() as u16;
                // 往两边各偏一点点取整：落在格子里时两次一样，压在边上时得到两侧的两格
                let steps = (1..n)
                    .map(|i| {
                        let at = |e: f64| {
                            let t = i as f64 / n as f64;
                            round(q as f64 * t + e, r as f64 * t + 2.0 * e)
                        };
                        [at(1e-6), at(-1e-6)]
                    })
                    .collect();
                list.push((d, steps));
            }
        }
        Rays { index, list }
    })
}

/// 走进这种地面多要的行军进度。
#[inline]
pub fn rough(g: u8) -> i32 {
    match g {
        PADDY => PADDY_COST,
        SCRUB => SCRUB_COST,
        WOOD => WOOD_COST,
        _ => 0,
    }
}

fn round(q: f64, r: f64) -> Axial {
    let s = -q - r;
    let (mut rq, mut rr, rs) = (q.round(), r.round(), s.round());
    let (dq, dr, ds) = ((rq - q).abs(), (rr - r).abs(), (rs - s).abs());
    if dq > dr && dq > ds {
        rq = -rr - rs;
    } else if dr > ds {
        rr = -rq - rs;
    }
    Axial { q: rq as i32, r: rr as i32 }
}

pub struct Terrain {
    pub cols: i32,
    pub rows: i32,
    /// 每格海拔（档，按行优先）；空 = 平地图。
    h: Vec<u8>,
    /// 每格能看到半径 R 内的哪些格（不算距离限制）；平地图为空。
    vis: Vec<[u64; WORDS]>,
    /// 每格地面（campaign::LAND / WATER / CITY / TOWN）；空 = 全是陆地。
    ground: Vec<u8>,
    /// 走路用的高度表：同 `h`，水面是一堵墙。
    walk: Vec<u8>,
    /// 每格属于哪一片走得通的陆地（同片互相走得到）；平地图为空。
    land: Vec<u16>,
    pub campaign: Option<&'static Campaign>,
    /// 全国级的大地图：视线现算不存，双方大本营单独给。
    wide: Option<[Axial; 2]>,
    /// 可以装船过水。
    naval: bool,
}

impl PartialEq for Terrain {
    fn eq(&self, o: &Terrain) -> bool {
        (self.cols, self.rows, &self.h, &self.ground, self.campaign_id()) == (o.cols, o.rows, &o.h, &o.ground, o.campaign_id())
    }
}

impl std::fmt::Debug for Terrain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Terrain({}×{}, 平={}, 战役={:?})", self.cols, self.rows, self.is_flat(), self.campaign_id())
    }
}

impl Terrain {
    pub fn flat(cols: i32, rows: i32) -> Arc<Terrain> {
        Arc::new(Terrain { cols, rows, h: Vec::new(), vis: Vec::new(), ground: Vec::new(), walk: Vec::new(), land: Vec::new(), campaign: None, wide: None, naval: false })
    }

    /// 按给定海拔建地形（全平或长度不对时当平地图）。
    pub fn new(cols: i32, rows: i32, h: Vec<u8>) -> Arc<Terrain> {
        Terrain::build(cols, rows, h, Vec::new(), None)
    }

    /// 海拔 + 地面（空 = 全是陆地）+ 所属战役。
    pub fn build(cols: i32, rows: i32, mut h: Vec<u8>, mut ground: Vec<u8>, campaign: Option<&'static Campaign>) -> Arc<Terrain> {
        let n = (cols * rows).max(0) as usize;
        if ground.len() != n || ground.iter().all(|&g| g == LAND) {
            ground = Vec::new();
        }
        if h.len() != n || h.iter().all(|&x| x == h[0]) {
            if ground.is_empty() {
                return Terrain::flat(cols, rows);
            }
            h = vec![0; n];
        }
        let walk = walls(&h, &ground);
        let mut t = Terrain { cols, rows, h, vis: Vec::new(), ground, walk, land: Vec::new(), campaign, wide: None, naval: false };
        t.land = t.lands();
        let mut vis = vec![[0u64; WORDS]; t.h.len()];
        for (i, v) in vis.iter_mut().enumerate() {
            let from = offset_to_axial(i as i32 % cols, i as i32 / cols);
            for (k, (d, steps)) in rays().list.iter().enumerate() {
                if t.clear_line(i, from, *d, steps) {
                    v[k / 64] |= 1 << (k % 64);
                }
            }
        }
        t.vis = vis;
        Arc::new(t)
    }

    /// 全国级的大地图：视线不预先算（算出来要几 GB），用到才算。`hq` = 双方大本营。
    pub fn wide(cols: i32, rows: i32, h: Vec<u8>, ground: Vec<u8>, hq: [Axial; 2]) -> Arc<Terrain> {
        assert!(h.len() == cols as usize * rows as usize && ground.len() == h.len(), "地形长度不对");
        let walk = walls(&h, &ground);
        Arc::new(Terrain { cols, rows, h, vis: Vec::new(), ground, walk, land: Vec::new(), campaign: None, wide: Some(hq), naval: false })
    }

    /// 大地图战争用的同一张图：水面可以坐船走，`towns` 这些格是城区。
    pub fn for_war(&self, towns: &[Axial]) -> Arc<Terrain> {
        let (mut ground, hq) = (self.ground.clone(), self.wide.expect("只有大地图能这样用"));
        for c in towns.iter().filter_map(|&a| self.cell(a)) {
            ground[c] = CITY;
        }
        let walk = self.h.iter().zip(&ground).map(|(&h, &g)| if g == OUTSIDE { WALL } else { h }).collect();
        Arc::new(Terrain { cols: self.cols, rows: self.rows, h: self.h.clone(), vis: Vec::new(), ground, walk, land: Vec::new(), campaign: None, wide: Some(hq), naval: true })
    }

    pub fn is_naval(&self) -> bool {
        self.naval
    }

    pub fn is_wide(&self) -> bool {
        self.wide.is_some()
    }

    /// 挡视线的高度：密林比地面高出一截。
    fn top(&self, c: usize) -> i32 {
        let z = self.h[c];
        (if self.ground.get(c) == Some(&WOOD) { z.saturating_add(WOOD_TALL) } else { z }) as i32
    }

    fn clear_line(&self, i: usize, from: Axial, d: Axial, steps: &[[Axial; 2]]) -> bool {
        let Some(j) = self.cell(Axial { q: from.q + d.q, r: from.r + d.r }) else { return false };
        let n = steps.len() as i32 + 1;
        let hide = match self.ground.get(j) {
            Some(&WOOD) => WOOD_HIDE,
            Some(&SCRUB) => SCRUB_HIDE,
            _ => R,
        };
        if n > hide {
            return false;
        }
        let (ha, hb) = (self.h[i] as i32, self.h[j] as i32);
        !steps.iter().enumerate().any(|(k, pair)| {
            let line = ha * (n - 1 - k as i32) + hb * (k as i32 + 1) + SIGHT_MARGIN * n;
            // 图外的格子不挡
            pair.iter().all(|p| self.cell(Axial { q: from.q + p.q, r: from.r + p.r }).is_some_and(|c| self.top(c) * n > line))
        })
    }

    pub fn is_flat(&self) -> bool {
        self.h.is_empty()
    }

    /// 全图海拔（档，按行优先）；平地图为空。
    pub fn heights(&self) -> &[u8] {
        &self.h
    }

    /// 走路用的高度表（水面 = 255，和陆地之间必是陡崖）；平地图为空。
    pub fn walk_heights(&self) -> &[u8] {
        &self.walk
    }

    /// 每格地面；空 = 全是陆地。
    pub fn ground_map(&self) -> &[u8] {
        &self.ground
    }

    pub fn ground(&self, a: Axial) -> u8 {
        if self.ground.is_empty() { LAND } else { self.cell(a).map_or(LAND, |c| self.ground[c]) }
    }

    pub fn campaign_id(&self) -> &'static str {
        self.campaign.map_or("", |c| c.id)
    }

    /// `f` 一方的大本营：战役图由战役指定，其他图按固定公式。
    pub fn hq(&self, f: Faction) -> Axial {
        match self.campaign {
            Some(c) => {
                let (x, y) = c.hq[if f == Faction::Blue { 0 } else { 1 }];
                offset_to_axial(x, y)
            }
            None => self.wide.map_or_else(|| crate::engine::headquarters(self.cols, self.rows, f), |hq| hq[(f == Faction::Red) as usize]),
        }
    }

    /// 打 `a` 格里的部队，伤害因房屋、树林打几折。
    #[inline]
    pub fn cover(&self, a: Axial) -> f64 {
        match self.ground(a) {
            CITY | TOWN => CITY_COVER,
            WOOD => WOOD_COVER,
            SCRUB => SCRUB_COVER,
            _ => 1.0,
        }
    }

    #[inline]
    pub fn cell(&self, a: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(a);
        (c >= 0 && r >= 0 && c < self.cols && r < self.rows).then(|| (r * self.cols + c) as usize)
    }

    /// 海拔（档）；图外当 0。
    #[inline]
    pub fn height(&self, a: Axial) -> i32 {
        if self.h.is_empty() { 0 } else { self.cell(a).map_or(0, |c| self.h[c] as i32) }
    }

    /// 按「走不过去」把地图分成一片片陆地。
    fn lands(&self) -> Vec<u16> {
        let mut out = vec![0u16; self.h.len()];
        let mut id = 0;
        for s in 0..out.len() {
            if out[s] != 0 {
                continue;
            }
            id = u16::saturating_add(id, 1);
            out[s] = id;
            let mut todo = vec![offset_to_axial(s as i32 % self.cols, s as i32 / self.cols)];
            while let Some(p) = todo.pop() {
                for nb in p.neighbors() {
                    if let Some(c) = self.cell(nb).filter(|&c| out[c] == 0 && !self.cliff(p, nb)) {
                        out[c] = id;
                        todo.push(nb);
                    }
                }
            }
        }
        out
    }

    /// 从 a 走不走得到 b（不管敌军）。
    pub fn connected(&self, a: Axial, b: Axial) -> bool {
        match (self.cell(a), self.cell(b)) {
            (Some(x), Some(y)) => self.land.is_empty() || self.land[x] == self.land[y],
            _ => false,
        }
    }

    /// 相邻两格之间是不是走不过去：陡崖，或者一边是水。
    #[inline]
    pub fn cliff(&self, a: Axial, b: Axial) -> bool {
        if self.walk.is_empty() {
            return false;
        }
        let at = |p: Axial| self.cell(p).map_or(0, |c| self.walk[c] as i32);
        (at(a) - at(b)).abs() > CLIFF_STEPS
    }

    /// 从 a 走到相邻的 b，因上坡和 b 的地貌多要的行军进度；下坡、旱地为 0。
    #[inline]
    pub fn extra_cost(&self, a: Axial, b: Axial) -> i32 {
        (self.height(b) - self.height(a)).max(0) * CLIMB_COST + if self.ground.is_empty() { 0 } else { rough(self.ground(b)) }
            + if self.naval && (self.ground(a) == WATER) != (self.ground(b) == WATER) { EMBARK_COST } else { 0 }
    }

    /// 从 from 打到 to 的伤害倍数：目标更高就打折，往低处打没有加成。
    pub fn uphill_factor(&self, from: Axial, to: Axial) -> f64 {
        1.0 - (UPHILL_PENALTY * (self.height(to) - self.height(from)).max(0) as f64).min(UPHILL_PENALTY_MAX)
    }

    /// a 在 range 格内看不看得见 b（range 最多 VISION_RANGE）。地势上互相看得见，但藏在树林里的一方能看见别人、别人要走近才看得见它。
    #[inline]
    pub fn sees(&self, a: Axial, b: Axial, range: i32) -> bool {
        let d = hex_distance(a, b);
        if d > range {
            return false;
        }
        if d <= 1 || self.h.is_empty() || d > R {
            return true;
        }
        let k = rays().index[(b.q - a.q + R) as usize][(b.r - a.r + R) as usize] as usize;
        if self.vis.is_empty() {
            let (step, line) = &rays().list[k];
            return self.cell(a).is_none_or(|c| self.clear_line(c, a, *step, line));
        }
        self.cell(a).is_none_or(|c| self.vis[c][k / 64] >> (k % 64) & 1 == 1)
    }

    /// `sources` 合起来看得见哪些格。平地图等于「离任一单位 range 格内」。
    pub fn seen_mask(&self, sources: impl Iterator<Item = Axial>, range: i32) -> Vec<bool> {
        if self.vis.is_empty() {
            return crate::arena::vision_mask(self.cols, self.rows, sources, range);
        }
        let mut out = vec![false; self.h.len()];
        let mut done = vec![false; self.h.len()];
        for a in sources {
            let Some(c) = self.cell(a) else { continue };
            if std::mem::replace(&mut done[c], true) {
                continue;
            }
            out[c] = true;
            for (k, (d, steps)) in rays().list.iter().enumerate() {
                if steps.len() as i32 + 1 <= range && self.vis[c][k / 64] >> (k % 64) & 1 == 1 {
                    if let Some(t) = self.cell(Axial { q: a.q + d.q, r: a.r + d.r }) {
                        out[t] = true;
                    }
                }
            }
        }
        out
    }

    /// 随机起伏地图：同种子同地图，绕中心旋转 180° 对称。`front` = 蓝方前沿那一列（0..=front 是平的）。
    /// 保证：处处走得到；南北两半各有一条至少 3 格宽、每格坡度不超过 30 米的通路。
    pub fn hills(cols: i32, rows: i32, front: i32, seed: u64) -> Arc<Terrain> {
        let mut h = Vec::new();
        for k in 0..20 {
            h = raw_hills(cols, rows, front, seed.wrapping_add(k * 0x9E37_79B9_7F4A_7C15));
            if passable(cols, rows, front, &h) {
                return Terrain::new(cols, rows, h);
            }
        }
        // 20 次都不行：整张图一点点压低，直到走得通
        while !passable(cols, rows, front, &h) {
            h.iter_mut().for_each(|x| *x = (*x as u32 * 4 / 5) as u8);
        }
        Terrain::new(cols, rows, h)
    }
}

/// 走路用的高度表：水面、国界外是一堵墙。
fn walls(h: &[u8], ground: &[u8]) -> Vec<u8> {
    let mut walk = h.to_vec();
    for (w, &g) in walk.iter_mut().zip(ground) {
        if g == WATER || g == OUTSIDE {
            *w = WALL;
        }
    }
    walk
}

fn raw_hills(cols: i32, rows: i32, front: i32, seed: u64) -> Vec<u8> {
    let mut rng = Pcg::new(seed, seed.rotate_left(29) ^ 0x7E44);
    let mut rnd = |lo: f64, hi: f64| lo + (hi - lo) * (rng.uint64() >> 11) as f64 / (1u64 << 53) as f64;
    let n = (cols * rows) as usize;
    let xy = |i: usize| {
        let (c, r) = (i as i32 % cols, i as i32 / cols);
        (c as f64 + if r % 2 == 1 { 0.5 } else { 0.0 }, r as f64 * 0.866)
    };
    // 缓起伏：几道长波叠加，0～3 档
    let waves: Vec<(f64, f64, f64)> = (0..5)
        .map(|_| {
            let (a, len) = (rnd(0.0, std::f64::consts::TAU), rnd(12.0, 30.0));
            (a.cos() * std::f64::consts::TAU / len, a.sin() * std::f64::consts::TAU / len, rnd(0.0, std::f64::consts::TAU))
        })
        .collect();
    let mut g: Vec<f64> = (0..n)
        .map(|i| {
            let (x, y) = xy(i);
            let s: f64 = waves.iter().map(|w| (w.0 * x + w.1 * y + w.2).sin()).sum::<f64>() / waves.len() as f64;
            (1.5 + 3.0 * s).clamp(0.0, 3.0)
        })
        .collect();
    // 山丘：峰高 60～300 米（矮的多），坡度、长短轴各不相同，重叠时取高的，自然连成山脊
    let (w, tall) = (cols as f64, rows as f64 * 0.866);
    for _ in 0..(n / 500).max(1) {
        let (cx, cy) = (rnd(front as f64 + 1.0, w - front as f64 - 1.0), rnd(0.0, tall));
        let peak = 6.0 + 24.0 * rnd(0.0, 1.0).powf(1.6);
        let short = (peak / rnd(2.0, 7.0)).clamp(2.0, 9.0);
        let long = short * rnd(1.0, 2.6);
        let (sin, cos) = rnd(0.0, std::f64::consts::PI).sin_cos();
        let cut = if rnd(0.0, 1.0) < 0.25 { Some(rnd(0.0, 0.3) * short) } else { None };
        for (i, z) in g.iter_mut().enumerate() {
            let (x, y) = xy(i);
            let (dx, dy) = (x - cx, y - cy);
            let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
            let d = ((u / long).powi(2) + (v / short).powi(2)).sqrt();
            if d < 1.0 && !cut.is_some_and(|c| v > c) {
                *z = z.max(peak * (0.5 + 0.5 * (std::f64::consts::PI * d).cos()));
            }
        }
    }
    // 旋转 180° 对称（格子 i 的对面是 n-1-i，行数是偶数）；双方部署区是平地，往外 6 格渐渐过渡
    (0..n)
        .map(|i| {
            let c = i as i32 % cols;
            let d = (c - front).min(cols - 1 - c - front).max(0) as f64;
            (g[i].max(g[n - 1 - i]) * (d / 6.0).min(1.0)).round().clamp(0.0, HEIGHT_MAX as f64) as u8
        })
        .collect()
}

fn passable(cols: i32, rows: i32, front: i32, h: &[u8]) -> bool {
    let n = h.len();
    let nbr = |i: usize| {
        offset_to_axial(i as i32 % cols, i as i32 / cols).neighbors().map(|a| {
            let (c, r) = axial_to_offset(a);
            (c >= 0 && r >= 0 && c < cols && r < rows).then(|| (r * cols + c) as usize)
        })
    };
    let diff = |a: usize, b: usize| (h[a] as i32 - h[b] as i32).abs();
    let flood = |start: Vec<usize>, ok: &dyn Fn(usize, usize) -> bool| {
        let mut seen = vec![false; n];
        start.iter().for_each(|&i| seen[i] = true);
        let mut todo = start;
        while let Some(i) = todo.pop() {
            for j in nbr(i).into_iter().flatten() {
                if !seen[j] && ok(i, j) {
                    seen[j] = true;
                    todo.push(j);
                }
            }
        }
        seen
    };
    // 处处走得到
    if flood(vec![0], &|a, b| diff(a, b) <= CLIFF_STEPS).contains(&false) {
        return false;
    }
    // 北半边一条 3 格宽的缓坡通路（南半边与它旋转对称）
    let wide: Vec<bool> = (0..n).map(|i| nbr(i).iter().all(|j| j.is_some_and(|j| diff(i, j) <= 3))).collect();
    let start: Vec<usize> = (0..rows / 2).map(|r| (r * cols + front) as usize).filter(|&i| wide[i]).collect();
    let seen = flood(start, &|_, j| wide[j] && (j as i32) < rows / 2 * cols);
    (0..rows / 2).any(|r| seen[(r * cols + cols - 1 - front) as usize])
}
