//! 全国地图（500 米一格，约 9000 万格）和假部队：先把规模跑起来，编制、补给线、历史都还没有。
//! 地图文件用 scripts/nation/pack.py 生成，不进 git。
use crate::campaign::{LAND, OUTSIDE, WATER};
use crate::engine::*;
use crate::terrain::Terrain;
use std::collections::HashSet;
use std::io::Read;
use std::sync::Arc;

#[derive(serde::Deserialize, Default)]
pub struct Extra {
    /// 城市：名字、列、行。
    pub cities: Vec<(String, i32, i32)>,
    /// 人力点：县名、列、行、人口（万）、所属地级市。
    #[serde(default)]
    pub counties: Vec<(String, i32, i32, f64, String)>,
    /// 每个县的真实建成区占哪些格，第一格是县城中心（2021 年卫星数据，见 scripts/nation/town.py）。
    #[serde(default)]
    pub towns: Vec<Vec<(i32, i32)>>,
    /// 各县的行政区划：（县号 + 1，连着几格）一对一对排，0 = 水面、界外（见 scripts/nation/border.py）。
    #[serde(default)]
    pub lands: Vec<u32>,
    /// 工业点：地级市、列、行、GDP（亿元）。
    #[serde(default)]
    pub works: Vec<(String, i32, i32, f64)>,
    /// 大河、铁路（今天的）：格子坐标的折线。只画出来，还不影响走路。
    pub rivers: Vec<Vec<(f32, f32)>>,
    pub rails: Vec<Vec<(f32, f32)>>,
    /// 双方大本营 [蓝, 红] 和战线都在哪些城市；全国地图没写，用下面的默认值。
    #[serde(default)]
    pub hq: Vec<String>,
    #[serde(default)]
    pub fronts: Vec<Vec<String>>,
}

pub struct Nation {
    pub terrain: Arc<Terrain>,
    pub extra: Extra,
    /// 大地图战争：每个县城占哪些格，第一格是中心。只有 `load_war` 读的图才有。
    pub towns: Vec<Vec<Axial>>,
    /// 怎么读到这张图：文件名，或者拼起来的地区 `33+36`（见 `region`）。存进复盘，下次照着读。
    pub spec: String,
    /// 拼出来的图，左上角在全局格网的哪里。
    pub corner: (i32, i32),
}

/// 数据文件在哪：先在当前目录找，再到程序旁边找（target/release 往上两层就是 rust 目录）。
pub fn find(path: &str) -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().unwrap_or_default();
    let near = exe.ancestors().skip(1).take(3).map(|d| d.join(path));
    std::iter::once(std::path::PathBuf::from(path)).chain(near).find(|p| p.exists())
}

pub const MAP_FILE: &str = "data/china.map";

/// 能打大地图战争的图：叫什么、几个县、文件。第一张是默认的。浙江那张原样嵌在三省图里。
pub const WAR_MAPS: [(&str, usize, &str); 3] = [("浙赣闽战争", 244, "data/three.map"), ("浙江战争", 80, "data/zhejiang.map"), ("全国战争", 2518, "全国")];

/// `n` 个县的图叫什么；勾选拼出来的都叫大地图战争。
pub fn war_name(n: usize) -> &'static str {
    WAR_MAPS.iter().find(|m| m.1 == n).map_or("大地图战争", |m| m.0)
}

impl Nation {
    /// 大地图战争用的地图：县城铺成城区（真实建成区），水面可以坐船。
    /// `path` 是地图文件，或者用 + 连起来的地区，例如 `浙江+江西`。
    pub fn load_war(path: &str) -> std::io::Result<Nation> {
        let mut n = if path.ends_with(".map") { Self::load(path)? } else { crate::region::compose(&crate::region::choose(path)?)? };
        if n.extra.counties.is_empty() || n.extra.counties.len() > Faction::MOST {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("这张图有 {} 个县，大地图战争只支持 1～{} 个", n.extra.counties.len(), Faction::MOST)));
        }
        if n.extra.towns.len() != n.extra.counties.len() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "这张图没有各县的建成区，不能打大地图战争"));
        }
        n.towns = n.extra.towns.iter().map(|t| t.iter().map(|&(c, r)| offset_to_axial(c, r)).collect()).collect();
        n.terrain = n.terrain.for_war(&n.towns.concat());
        Ok(n)
    }

    /// 第 `i` 个县的控制区：整片城区，加上县城中心 `near` 格以内的陆地；离中心近的在前。
    pub fn zone(&self, i: usize, near: i32) -> Vec<Axial> {
        let (town, at) = (&self.towns[i], self.towns[i][0]);
        let has: HashSet<Axial> = town.iter().copied().collect();
        let t = &self.terrain;
        let ring = (-near..=near).flat_map(|q| (-near..=near).map(move |r| Axial { q: at.q + q, r: at.r + r }));
        let ring = ring.filter(|&p| hex_distance(p, at) <= near && !has.contains(&p) && t.cell(p).is_some() && !matches!(t.ground(p), WATER | OUTSIDE));
        let mut all: Vec<Axial> = town.iter().copied().chain(ring).collect();
        all.sort_by_key(|&p| (hex_distance(p, at), p.q, p.r));
        all
    }

    /// 第 `i` 个县的势力叫什么：县名去掉「市区」「县」之类。
    pub fn power_name(&self, i: usize) -> String {
        let full = &self.extra.counties[i].0;
        let short = ["市区", "畲族自治县", "自治县", "市", "县", "区"].iter().find_map(|x| full.strip_suffix(x)).unwrap_or(full);
        if short.chars().count() < 2 { full.clone() } else { short.into() }
    }

    /// 每格归哪个县，`u16::MAX` = 水面、界外。图里没有县界就按离哪个县城最近分。
    pub fn lands(&self) -> Vec<u16> {
        let t = &self.terrain;
        let n = t.cols as usize * t.rows as usize;
        let mut out = Vec::with_capacity(n);
        for x in self.extra.lands.chunks_exact(2) {
            let k = (x[0] as usize).checked_sub(1).filter(|&k| k < self.extra.counties.len()).map_or(u16::MAX, |k| k as u16);
            out.resize((out.len() + x[1] as usize).min(n), k);
        }
        if out.len() == n {
            return out;
        }
        let d = |p: &(String, i32, i32, f64, String), i: usize| {
            let (c, r) = ((i % t.cols as usize) as f32, (i / t.cols as usize) as f32);
            (p.1 as f32 - c).hypot((p.2 as f32 - r) * 0.866)
        };
        let near = |i: usize| self.extra.counties.iter().enumerate().min_by(|a, b| d(a.1, i).total_cmp(&d(b.1, i))).map_or(u16::MAX, |x| x.0 as u16);
        t.ground_map().iter().enumerate().map(|(i, g)| if matches!(*g, WATER | OUTSIDE) { u16::MAX } else { near(i) }).collect()
    }

    /// 读地图文件，找法见 `find`。
    pub fn load(path: &str) -> std::io::Result<Nation> {
        let spec = path.to_string();
        let path = find(path).unwrap_or_else(|| path.into());
        let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
        let mut z = flate2::read::GzDecoder::new(std::io::BufReader::new(std::fs::File::open(path)?));
        let mut head = [0u8; 8];
        z.read_exact(&mut head)?;
        let int = |k: usize| u32::from_le_bytes(head[k..k + 4].try_into().unwrap()) as i32;
        let (cols, rows) = (int(0), int(4));
        if !(1..=20_000).contains(&cols) || !(1..=20_000).contains(&rows) {
            return Err(bad("地图大小不对"));
        }
        let n = cols as usize * rows as usize;
        let (mut h, mut ground) = (vec![0u8; n], vec![0u8; n]);
        z.read_exact(&mut h)?;
        z.read_exact(&mut ground)?;
        let mut rest = Vec::new();
        z.read_to_end(&mut rest)?;
        let mut extra: Extra = serde_json::from_slice(&rest).map_err(|e| bad(&e.to_string()))?;
        if extra.hq.len() != 2 {
            extra.hq = ["南京", "北京"].map(String::from).to_vec();
        }
        if extra.fronts.is_empty() {
            extra.fronts = FRONTS.iter().map(|f| f.iter().map(|c| c.to_string()).collect()).collect();
        }
        let at = |name: &str| extra.cities.iter().find(|c| c.0 == name).map(|c| offset_to_axial(c.1, c.2)).ok_or_else(|| bad("缺少城市"));
        let hq = [at(&extra.hq[0])?, at(&extra.hq[1])?];
        Ok(Nation { terrain: Terrain::wide(cols, rows, h, ground, hq), extra, towns: Vec::new(), spec, corner: (0, 0) })
    }

    fn city(&self, name: &str) -> (f64, f64) {
        self.extra.cities.iter().find(|c| c.0 == name).map(|c| (c.1 as f64, c.2 as f64)).expect("地图上没有这个城市")
    }
}

/// 一个团多少个连，其中多少个炮兵连。
pub const REGIMENT: usize = 50;
const GUNS: usize = 5;
/// 全国的三条战线，从西往东；红方在北，蓝方在南。只是为了把部队摆开，不是史实。
const FRONTS: [&[&str]; 3] = [&["承德", "锦州", "沈阳"], &["延安", "太原", "石家庄", "济南", "青岛"], &["兰州", "宝鸡", "西安", "洛阳", "郑州", "徐州", "蚌埠", "南京"]];

/// 双方各 `per_side` 个连，沿三条战线面对面摆开。
pub fn mock_world(map: &Nation, per_side: usize, seed: u64) -> World {
    let t = &map.terrain;
    let regiments = per_side.div_ceil(REGIMENT);
    // 战线上均匀取点
    let lines: Vec<Vec<(f64, f64)>> = map.extra.fronts.iter().map(|f| f.iter().map(|c| map.city(c)).collect()).collect();
    let seg = |a: (f64, f64), b: (f64, f64)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let total: f64 = lines.iter().flat_map(|l| l.windows(2)).map(|w| seg(w[0], w[1])).sum();
    let mut spots = Vec::new();
    let (mut walked, step) = (0.0, total / regiments as f64);
    for w in lines.iter().flat_map(|l| l.windows(2)) {
        let len = seg(w[0], w[1]);
        while (spots.len() as f64 + 0.5) * step < walked + len && spots.len() < regiments {
            let k = ((spots.len() as f64 + 0.5) * step - walked) / len;
            let (dx, dy) = ((w[1].0 - w[0].0) / len, (w[1].1 - w[0].1) / len);
            spots.push((w[0].0 + (w[1].0 - w[0].0) * k, w[0].1 + (w[1].1 - w[0].1) * k, -dy, dx));
        }
        walked += len;
    }
    let mut taken: HashSet<Axial> = HashSet::new();
    let mut units = Vec::with_capacity(per_side * 2);
    for (faction, tag, side, sign) in [(Faction::Blue, "蓝", "b", 1.0), (Faction::Red, "红", "r", -1.0)] {
        let mut left = per_side;
        for (g, &(x, y, nx, ny)) in spots.iter().enumerate() {
            let cells = muster(t, (x + nx * 12.0 * sign, y + ny * 12.0 * sign), REGIMENT.min(left), &taken);
            left -= cells.len();
            for (k, &pos) in cells.iter().enumerate() {
                taken.insert(pos);
                let kind = if k < GUNS { UnitKind::Artillery } else { UnitKind::Infantry };
                let s = tpl(kind);
                units.push(Unit {
                    id: format!("{side}{g:04}-{k:02}"),
                    name: format!("{tag}{}团{}连", g + 1, k + 1),
                    faction,
                    kind,
                    pos,
                    strength: s.max_strength,
                    morale: s.max_morale,
                    supply: s.max_supply,
                    path: Vec::new(),
                    bombard_target: None,
                    move_progress: 0,
                    move_required: 0,
                    attack_penalty: 1.0,
                    entrench: 0,
                    dug_ticks: 0,
                    still: 0,
                });
            }
        }
    }
    let mut w = World::from_units(GameMode::Ext, t.cols, t.rows, 128, per_side as i32, units, seed, seed ^ 0x571);
    w.terrain = t.clone();
    w.ai_external = true;
    w
}

/// 从 `at` 附近找 `n` 个连成一片、还没人的格子，近的在前。
pub(crate) fn muster(t: &Terrain, at: (f64, f64), n: usize, taken: &HashSet<Axial>) -> Vec<Axial> {
    let start = offset_to_axial(at.0 as i32, at.1 as i32);
    let ok = |p: Axial| t.cell(p).is_some() && !matches!(t.ground(p), WATER | OUTSIDE);
    let mut out = Vec::new();
    let mut seen = HashSet::from([start]);
    let mut queue = vec![start];
    let mut k = 0;
    while k < queue.len() && out.len() < n && k < 20_000 {
        let p = queue[k];
        k += 1;
        if ok(p) && !taken.contains(&p) {
            out.push(p);
        }
        for q in p.neighbors() {
            // 落在海里、国界外的先摸到岸上，上岸以后就只走得通的路
            if (ok(q) && ok(p) && !t.cliff(p, q) || out.is_empty() && !ok(p)) && seen.insert(q) {
                queue.push(q);
            }
        }
    }
    out
}

/// 假指挥官：每个团盯住对面最近的团，一部分团进攻，其余固守。
/// 只为了制造「处处在打仗」的负载：它知道敌方每个团的大致位置，不受迷雾限制，也不讲战术。
pub struct MockBrain {
    me: Faction,
}

/// 每个团隔多少回合想一次。
const THINK: i32 = 16;

impl MockBrain {
    pub fn new(me: Faction) -> Self {
        MockBrain { me }
    }

    pub fn plan(&mut self, w: &World) -> Vec<Order> {
        let group = |u: &Unit| u.id[1..5].parse::<usize>().unwrap_or(0);
        // 双方各团的重心
        let mut sum: [Vec<(i64, i64, i64)>; 2] = [Vec::new(), Vec::new()];
        for u in &w.units {
            let (g, v) = (group(u), &mut sum[(u.faction != self.me) as usize]);
            if v.len() <= g {
                v.resize(g + 1, (0, 0, 0));
            }
            v[g].0 += u.pos.q as i64;
            v[g].1 += u.pos.r as i64;
            v[g].2 += 1;
        }
        let mid = |&(q, r, n): &(i64, i64, i64)| (n > 0).then(|| Axial { q: (q / n) as i32, r: (r / n) as i32 });
        let foes: Vec<Axial> = sum[1].iter().filter_map(mid).collect();
        let due = |g: usize| (g as i32 + w.tick) % THINK == 0;
        // 轮到的团：进攻方向（最近的敌团）；每天换一批团进攻
        let aim: Vec<Option<Axial>> = sum[0]
            .iter()
            .enumerate()
            .map(|(g, s)| {
                let attack = (g / 10 + (w.tick / 384) as usize + (self.me == Faction::Red) as usize) % 3 == 0;
                let at = mid(s).filter(|_| due(g) && attack)?;
                foes.iter().copied().min_by_key(|&f| (hex_distance(f, at), f.q, f.r))
            })
            .collect();
        let mut out = Vec::new();
        for u in w.units.iter().filter(|u| u.faction == self.me && u.kind == UnitKind::Infantry && u.path.is_empty()) {
            let Some(to) = aim.get(group(u)).copied().flatten() else { continue };
            // 一次只走一段：往敌团重心方向 8 格以内
            let d = hex_distance(u.pos, to);
            let k = (d.min(8)) as f64 / d.max(1) as f64;
            let (dq, dr) = (((to.q - u.pos.q) as f64 * k).round() as i32, ((to.r - u.pos.r) as f64 * k).round() as i32);
            let goal = Axial { q: u.pos.q + dq, r: u.pos.r + dr };
            if goal != u.pos && matches!(w.terrain.ground(goal), g if g != WATER && g != OUTSIDE) {
                out.push(Order { unit: u.id.clone(), move_to: Some(goal), ..Default::default() });
            }
        }
        out
    }
}

/// 地图上有多少陆地格（报告用）。
pub fn land_cells(t: &Terrain) -> usize {
    t.ground_map().iter().filter(|&&g| g == LAND || g > WATER && g != OUTSIDE).count()
}
