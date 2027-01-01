//! 大地图战争的复盘档案。一局一个文件夹：
//! - `回放.p571w`：每 [`FRAME`] 回合一张全图快照，窗口用 `--replay` 放；
//! - `每日.csv`：每天每个势力的县、资源、兵力、钱；
//! - `攻城.csv`：每一次攻城，谁打谁、各有多少连、打了多久、成没成；
//! - `决策.jsonl`：AI 下过的每条命令、没办成的原因；
//! - `总结.md`：排名、各派 AI 的战绩、大事记。后四样是文本，给 AI 学习用。
use crate::brains;
use crate::engine::*;
use crate::revolt::How;
use crate::grand::*;
use crate::room::{photograph, Cmd, Dot, Shot};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

/// 隔多少回合存一张快照（32 回合 = 2 小时）。
pub const FRAME: i32 = 32;
const MAGIC: &[u8; 8] = b"p571war2";
/// 势力不超过 256 家时的老格式，编号只有一个字节。
const MAGIC_1: &[u8; 8] = b"p571war1";

/// 一次攻城，从有外人进控制区到没有外人或者易手。
struct Siege {
    town: usize,
    from: i32,
    last: i32,
    owner: u16,
    /// 攻方里人最多的一家和它最多时的连数；守方最多时的连数。
    foe: u16,
    most: usize,
    guard: usize,
    /// 被谁拿下了。
    fell: Option<u16>,
}

pub struct Chronicle {
    dir: PathBuf,
    seed: u64,
    frames: BufWriter<File>,
    /// 还没写进文件的快照（攒够一天一起压）。
    held: Vec<Shot>,
    decisions: BufWriter<File>,
    days: String,
    sieges: Vec<Siege>,
    open: BTreeMap<usize, Siege>,
    owners: Vec<u16>,
    /// 开局各派几家；每派被拒的命令。
    began: BTreeMap<&'static str, usize>,
    refused: BTreeMap<&'static str, BTreeMap<String, usize>>,
    orders: BTreeMap<&'static str, usize>,
    /// 每 10 天各势力的资源份额。
    course: Vec<(i32, Vec<f64>)>,
    /// 各派拿下、丢掉的县次。
    won: BTreeMap<&'static str, [usize; 2]>,
}

fn day(tick: i32) -> f64 {
    tick as f64 / DAY + 1.0
}

impl Chronicle {
    pub fn new(dir: &Path, g: &mut Grand, seed: u64) -> io::Result<Chronicle> {
        std::fs::create_dir_all(dir)?;
        let mut frames = BufWriter::new(File::create(dir.join("回放.p571w"))?);
        frames.write_all(MAGIC)?;
        let mut began = BTreeMap::new();
        for &a in &g.ai {
            *began.entry(a).or_default() += 1;
        }
        Ok(Chronicle {
            dir: dir.into(),
            seed,
            frames,
            held: vec![photograph(g, None, None, "", 0.0)],
            decisions: BufWriter::new(File::create(dir.join("决策.jsonl"))?),
            days: "天,编号,势力,AI,县,资源占比,直辖占比,军阀数,嫡系营,嫡系人数,保安团人数,首领金库,首领日收入,累计征兵营,累计损失连\n".into(),
            sieges: Vec::new(),
            open: BTreeMap::new(),
            owners: g.sites.iter().map(|s| s.owner.0).collect(),
            began,
            refused: BTreeMap::new(),
            orders: BTreeMap::new(),
            course: Vec::new(),
            won: BTreeMap::new(),
        })
    }

    /// 每回合推进以后叫一次。
    pub fn step(&mut self, g: &mut Grand, staff: &mut [Staff]) -> io::Result<()> {
        let t = g.world.tick;
        for s in staff.iter_mut() {
            let ai = g.ai[s.me as usize];
            for (at, cmd, err) in s.log.drain(..) {
                *self.orders.entry(ai).or_default() += 1;
                let row = serde_json::json!({ "tick": at, "day": (day(at) * 100.0).round() / 100.0, "lord": s.me, "name": g.lords[s.me as usize].name, "ai": ai, "order": told(g, &cmd), "cmd": cmd, "refused": err });
                writeln!(self.decisions, "{row}")?;
                if let Some(e) = err {
                    // 只留原因，去掉具体的县名和数字
                    let why = e.split(['：', '，']).next().unwrap_or("").trim_start_matches(|c: char| g.sites.iter().any(|s| s.name.contains(c)));
                    *self.refused.entry(ai).or_default().entry(why.chars().filter(|c| !c.is_ascii_digit()).collect()).or_default() += 1;
                }
            }
        }
        for i in 0..g.sites.len() {
            let now = g.sites[i].owner.0;
            if now != self.owners[i] {
                let old = std::mem::replace(&mut self.owners[i], now);
                // 归顺改的旗不算打下来的
                if g.sites[i].taken != t {
                    self.sieges.extend(self.open.remove(&i));
                    continue;
                }
                self.won.entry(g.ai[now as usize]).or_default()[0] += 1;
                self.won.entry(g.ai[old as usize]).or_default()[1] += 1;
                let mut s = self.open.remove(&i).unwrap_or(Siege { town: i, from: t, last: t, owner: old, foe: now, most: 0, guard: 0, fell: None });
                (s.last, s.fell) = (t, Some(now));
                self.sieges.push(s);
            }
        }
        if t % 16 == 0 {
            self.watch(g);
        }
        let over = g.world.winner.is_some();
        if t % FRAME == 0 || over {
            self.held.push(photograph(g, None, None, "", 0.0));
        }
        if t % DAY as i32 == 0 || over {
            self.daily(g);
            self.flush()?;
        }
        Ok(())
    }

    fn watch(&mut self, g: &Grand) {
        let t = g.world.tick;
        for (i, s) in g.sites.iter().enumerate().filter(|(_, s)| s.invaded) {
            let mut here: BTreeMap<u16, usize> = BTreeMap::new();
            for u in g.world.units.iter().filter(|u| u.strength > 0.0 && is_combat(u.kind) && hex_distance(u.pos, s.at) <= 24 && s.zone.contains(&u.pos)) {
                *here.entry(u.faction.0).or_default() += 1;
            }
            let guard = here.remove(&s.owner.0).unwrap_or(0);
            let Some((&foe, &n)) = here.iter().max_by_key(|x| (*x.1, std::cmp::Reverse(*x.0))) else { continue };
            let e = self.open.entry(i).or_insert(Siege { town: i, from: t, last: t, owner: s.owner.0, foe, most: n, guard, fell: None });
            (e.last, e.guard) = (t, e.guard.max(guard));
            if n > e.most {
                (e.foe, e.most) = (foe, n);
            }
        }
        // 半天没有外人了，就算打退了
        let done: Vec<usize> = self.open.iter().filter(|(_, e)| t - e.last > DAY as i32 / 2).map(|(&i, _)| i).collect();
        for i in done {
            self.sieges.extend(self.open.remove(&i));
        }
    }

    fn daily(&mut self, g: &Grand) {
        let (t, share, direct, force, income) = (g.world.tick, g.shares(), g.direct(), g.forces(), g.daily());
        for k in (0..g.lords.len()).filter(|&k| g.lords[k].up.is_none() && !g.lords[k].out) {
            let fam = (0..g.lords.len()).filter(|&x| !g.lords[x].out && g.head(x as u16).0 as usize == k);
            let (mut n, mut bats, mut raised, mut lost) = (0, 0, 0, 0);
            for x in fam {
                (n, bats, raised, lost) = (n + 1, bats + g.battalions(x as u16), raised + g.lords[x].raised, lost + g.lords[x].lost);
            }
            let f = &force[k];
            let _ = writeln!(self.days, "{:.0},{k},{},{},{},{:.4},{:.4},{n},{bats},{:.0},{:.0},{:.0},{:.0},{raised},{lost}", t as f64 / DAY, g.lords[k].name, g.ai[k], g.sites.iter().filter(|s| s.owner.0 as usize == k).count(), share[k], direct[k], f[0].1 + f[1].1, f[2].1, g.lords[k].industry, income[k][0]);
        }
        if (t as f64 / DAY).round() as i32 % 10 == 0 {
            self.course.push((t, share));
        }
    }

    /// 把攒着的快照压成一块写出去，文本也重写一遍：中途关掉最多丢一天。
    fn flush(&mut self) -> io::Result<()> {
        if !self.held.is_empty() {
            let b = pack(&std::mem::take(&mut self.held))?;
            self.frames.write_all(&(b.len() as u32).to_le_bytes())?;
            self.frames.write_all(&b)?;
        }
        self.frames.flush()?;
        self.decisions.flush()?;
        std::fs::write(self.dir.join("每日.csv"), &self.days)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 打过的和正在打的攻城，按开始的先后。
    fn all_sieges(&self) -> Vec<&Siege> {
        let mut v: Vec<&Siege> = self.sieges.iter().chain(self.open.values()).collect();
        v.sort_by_key(|s| (s.from, s.town));
        v
    }

    /// 写攻城表和总结；打到一半也能写。
    pub fn report(&mut self, g: &Grand) -> io::Result<()> {
        self.flush()?;
        let (who, ai) = (|k: u16| g.lords[k as usize].name.as_str(), |k: u16| g.ai[k as usize]);
        let mut t = String::from("开始天,历时小时,县,守方,守方AI,守方最多连,攻方,攻方AI,攻方最多连,结果,得手的,得手的AI\n");
        for s in self.all_sieges() {
            let end = match s.fell { Some(k) if k == s.foe => "攻下", Some(_) => "被第三家拿下", None => "没打下" };
            let _ = writeln!(t, "{:.2},{:.0},{},{},{},{},{},{},{},{end},{},{}", day(s.from), (s.last - s.from) as f64 / 16.0, g.sites[s.town].name, who(s.owner), ai(s.owner), s.guard, who(s.foe), ai(s.foe), s.most, s.fell.map_or("", who), s.fell.map_or("", ai));
        }
        std::fs::write(self.dir.join("攻城.csv"), t)?;
        std::fs::write(self.dir.join("总结.md"), self.summary(g))
    }

    /// 各派 AI 现在占多少资源。
    pub fn by_school(g: &Grand) -> BTreeMap<&'static str, f64> {
        let mut m = BTreeMap::new();
        for &a in &g.ai {
            m.entry(a).or_insert(0.0);
        }
        for (k, v) in g.shares().into_iter().enumerate() {
            *m.get_mut(g.ai[k]).unwrap() += v;
        }
        m
    }

    fn summary(&self, g: &Grand) -> String {
        let (share, force, sieges) = (g.shares(), g.forces(), self.all_sieges());
        let mut top: Vec<usize> = (0..share.len()).filter(|&k| share[k] > 0.0).collect();
        top.sort_by(|&a, &b| share[b].total_cmp(&share[a]).then(a.cmp(&b)));
        let mut t = format!("# {}复盘（种子 {}）\n\n打了 {:.1} 天。{}\n\n首领直辖（自己收税，或者下属 100% 上缴）超过全图 50% 的资源才算赢，名义上归顺的不算。编号、命令的含义见 `rust/src/brains/mod.rs`。\n\n## 各派 AI\n\n", crate::nation::war_name(g.sites.len()), self.seed, g.world.tick as f64 / DAY, if g.world.win_reason.is_empty() { "到时间了，没有分出胜负。" } else { &g.world.win_reason });
        t += "| AI | 编号 | 开局几家 | 还剩几家 | 资源 | 拿下县次 | 丢掉县次 | 攻城次数 | 攻下 | 征兵营 | 损失连 | 下令 | 没办成 |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n";
        let all = Self::by_school(g);
        let mut rank: Vec<_> = all.iter().collect();
        rank.sort_by(|a, b| b.1.total_cmp(a.1));
        for (a, v) in rank {
            let mine = |k: usize| g.ai[k] == *a;
            let tries: Vec<&Siege> = sieges.iter().copied().filter(|s| mine(s.foe as usize)).collect();
            let [w, l] = self.won.get(a).copied().unwrap_or_default();
            let (raised, lost) = (0..g.lords.len()).filter(|&k| mine(k)).fold((0, 0), |x, k| (x.0 + g.lords[k].raised, x.1 + g.lords[k].lost));
            let _ = writeln!(t, "| {} | {a} | {} | {} | {:.1}% | {w} | {l} | {} | {} | {raised} | {lost} | {} | {} |", brains::title(a), self.began.get(a).unwrap_or(&0), top.iter().filter(|&&k| mine(k)).count(), v * 100.0, tries.len(), tries.iter().filter(|s| s.fell == Some(s.foe)).count(), self.orders.get(a).unwrap_or(&0), self.refused.get(a).map_or(0, |m| m.values().sum::<usize>()));
        }
        t += "\n## 最后的实力排名\n\n| 名次 | 势力 | AI | 县 | 资源 | 其中直辖 | 直辖人数 | 下属人数 | 保安团人数 |\n|---:|---|---|---:|---:|---:|---:|---:|---:|\n";
        for (n, &k) in top.iter().take(20).enumerate() {
            let _ = writeln!(t, "| {} | {} | {} | {} | {:.1}% | {:.1}% | {:.0} | {:.0} | {:.0} |", n + 1, g.lords[k].name, brains::title(g.ai[k]), g.sites.iter().filter(|s| s.owner.0 as usize == k).count(), share[k] * 100.0, g.direct()[k] * 100.0, force[k][0].1, force[k][1].1, force[k][2].1);
        }
        t += "\n## 前几名怎么走过来的（每 10 天的资源占比）\n\n| 势力 |";
        for (at, _) in &self.course {
            let _ = write!(t, " {:.0} 天 |", *at as f64 / DAY);
        }
        t += &format!("\n|---|{}\n", "---:|".repeat(self.course.len()));
        for &k in top.iter().take(8) {
            let _ = write!(t, "| {} |", g.lords[k].name);
            for (_, v) in &self.course {
                let _ = write!(t, " {:.0}% |", v.get(k).unwrap_or(&0.0) * 100.0);
            }
            t += "\n";
        }
        t += "\n## 攻城时兵力比和胜率\n\n攻方最多连数 ÷ 守方最多连数：\n\n| AI | 不到 1 倍 | 1～2 倍 | 2 倍以上 |\n|---|---|---|---|\n";
        for a in all.keys() {
            let _ = write!(t, "| {} |", brains::title(a));
            for (lo, hi) in [(0.0, 1.0), (1.0, 2.0), (2.0, f64::MAX)] {
                let v: Vec<&Siege> = sieges.iter().copied().filter(|s| g.ai[s.foe as usize] == *a && (lo..hi).contains(&(s.most as f64 / s.guard.max(1) as f64))).collect();
                let _ = write!(t, " {} 次攻下 {} |", v.len(), v.iter().filter(|s| s.fell == Some(s.foe)).count());
            }
            t += "\n";
        }
        let n = |h: How| g.joined.iter().filter(|j| j.how == h).count();
        let _ = writeln!(t, "\n## 换旗（收编 {} 次，倒戈 {} 次，独立 {} 次，叛乱 {} 人次）\n", n(How::Join), n(How::Turn), n(How::Secede), n(How::Revolt));
        for j in &g.joined {
            let _ = writeln!(t, "- 第 {:.1} 天 {}：{}（原属{}）归{}（{}），{} 个县，送 {:.0} 工业", day(j.at), j.how.title(), g.lords[j.who as usize].person, g.lords[j.old as usize].person, g.lords[j.head as usize].person, brains::title(g.ai[j.head as usize]), j.towns, j.gift);
        }
        t += "\n## 没办成的命令\n\n";
        for (a, m) in &self.refused {
            let mut v: Vec<_> = m.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            let _ = writeln!(t, "- {}：{}", brains::title(a), v.iter().take(5).map(|(e, n)| format!("{e} {n} 次")).collect::<Vec<_>>().join("；"));
        }
        t += "\n## 大事记（易手的县）\n\n";
        let mut fell: Vec<&Siege> = sieges.iter().copied().filter(|s| s.fell.is_some()).collect();
        fell.sort_by_key(|s| s.last);
        for s in fell {
            let k = s.fell.unwrap();
            let _ = writeln!(t, "- 第 {:.1} 天 {}（{}）从{}（{}）手里拿下{}：攻方 {} 连，守方 {} 连", day(s.last), g.lords[k as usize].name, brains::title(g.ai[k as usize]), g.lords[s.owner as usize].name, brains::title(g.ai[s.owner as usize]), g.sites[s.town].name, s.most, s.guard);
        }
        t
    }
}

/// 一条命令说成人话。
fn told(g: &Grand, c: &Cmd) -> String {
    let town = |i: usize| g.sites.get(i).map_or("？", |s| s.name.as_str());
    let lord = |k: u16| g.lords.get(k as usize).map_or("？", |l| l.name.as_str());
    match c {
        Cmd::Send(b, x, y) => {
            let p = offset_to_axial(*x, *y);
            let i = (0..g.sites.len()).min_by_key(|&i| hex_distance(g.sites[i].at, p)).unwrap_or(0);
            format!("派 {} 个营去{}{}", b.len(), town(i), if g.sites[i].at == p { "" } else { "附近" })
        }
        Cmd::Halt(b) => format!("{} 个营固守", b.len()),
        Cmd::Deploy(i, _) => format!("在{}部署一个营", town(*i)),
        Cmd::Battery(i, _) => format!("在{}部署一个炮营", town(*i)),
        Cmd::Refill(v) => format!("{}自动补充", if *v { "打开" } else { "关掉" }),
        Cmd::Reassign(i, k, r) => format!("{}改由{}收税，上缴 {r}%", town(*i), lord(*k)),
        Cmd::Law(i, l) => format!("{}税率改成 {l}%", town(*i)),
        Cmd::Appoint(i, b, _, r) => format!("拨出{}和第 {b} 营，提拔军阀，上缴 {r}%", town(*i)),
        Cmd::Woo(k, x) => format!("劝{}归顺，送 {x:.0} 工业", lord(*k)),
        Cmd::Answer(k, yes) => format!("{}{}的劝说", if *yes { "答应" } else { "回绝" }, lord(*k)),
        Cmd::Task(k, j) => format!("命{}{}", lord(*k), j.map_or("自便".into(), |j| g.says(j))),
        Cmd::Secede => "脱离上级，独立".into(),
        Cmd::Swear(yes) => if *yes { "立誓和同僚一起反" } else { "作罢，不反了" }.into(),
        Cmd::Plead => "请求减税".into(),
        Cmd::Give(k, x) => format!("拨给{} {x:.0} 工业", lord(*k)),
        Cmd::Lend(k, b) => format!("把第 {b} 营拨给{}", lord(*k)),
        x => format!("{x:?}"),
    }
}

/// 一个兵牌几个字节；老格式没有最后两个（势力、军阀编号的高位）。
const DOT: usize = 20;

fn pack(shots: &[Shot]) -> io::Result<Vec<u8>> {
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&(shots.len() as u32).to_le_bytes())?;
    for s in shots {
        let dots = &s.dots;
        // 兵牌单独存成定长的，一列一列放，压得更小
        let bare = Shot { dots: Vec::new(), ..s.clone() };
        let j = serde_json::to_vec(&bare)?;
        z.write_all(&(j.len() as u32).to_le_bytes())?;
        z.write_all(&j)?;
        z.write_all(&(dots.len() as u32).to_le_bytes())?;
        let rows: Vec<[u8; DOT]> = dots.iter().map(|d| {
            let (c, r, n, g) = (d.col.to_le_bytes(), d.row.to_le_bytes(), d.nth.to_le_bytes(), d.group.to_le_bytes());
            [c[0], c[1], r[0], r[1], d.who as u8, d.lord as u8, n[0], n[1], d.gun as u8, d.routing as u8, d.marching as u8, d.dug, d.strength, d.org, d.supply, g[0], g[1], d.no, (d.who >> 8) as u8, (d.lord >> 8) as u8]
        }).collect();
        for k in 0..DOT {
            z.write_all(&rows.iter().map(|r| r[k]).collect::<Vec<u8>>())?;
        }
    }
    z.finish()
}

fn unpack(b: &[u8], dot: usize) -> io::Result<Vec<Shot>> {
    let mut z = BufReader::new(flate2::read::GzDecoder::new(b).take(1 << 30));
    let mut word = [0; 4];
    let bad = |e: &str| io::Error::new(io::ErrorKind::InvalidData, e.to_string());
    z.read_exact(&mut word)?;
    let n = u32::from_le_bytes(word);
    let mut out = Vec::new();
    for _ in 0..n {
        z.read_exact(&mut word)?;
        let mut j = Vec::new();
        (&mut z).take(u32::from_le_bytes(word) as u64).read_to_end(&mut j)?;
        let mut s: Shot = serde_json::from_slice(&j).map_err(|e| bad(&e.to_string()))?;
        for t in s.towns.iter_mut().filter(|t| t.rate == 0) {
            t.rate = [10, 30, 50, 1][t.law.min(3) as usize];
        }
        z.read_exact(&mut word)?;
        let m = u32::from_le_bytes(word) as usize;
        let mut v = Vec::new();
        (&mut z).take((m * dot) as u64).read_to_end(&mut v)?;
        if v.len() != m * dot {
            return Err(bad("快照不完整"));
        }
        let at = |k: usize, i: usize| v[k * m + i];
        let wide = |k: usize, high: usize, i: usize| u16::from_le_bytes([at(k, i), if high < dot { at(high, i) } else { 0 }]);
        let two = |k: usize, i: usize| u16::from_le_bytes([at(k, i), at(k + 1, i)]);
        s.dots = (0..m).map(|i| Dot { col: two(0, i), row: two(2, i), who: wide(4, 18, i), lord: wide(5, 19, i), nth: two(6, i), gun: at(8, i) > 0, routing: at(9, i) > 0, marching: at(10, i) > 0, dug: at(11, i), strength: at(12, i), org: at(13, i), supply: at(14, i), group: two(15, i), no: at(17, i) }).collect();
        out.push(s);
    }
    Ok(out)
}

/// 读回放：全部快照，按回合排好。文件尾巴不完整就读到最后一块完整的。
pub fn load(path: &Path) -> io::Result<Vec<Shot>> {
    let b = std::fs::read(path)?;
    let old = b.starts_with(MAGIC_1);
    let mut at = b.strip_prefix(if old { MAGIC_1 } else { MAGIC }).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "不是大地图战争的回放文件"))?;
    let mut out = Vec::new();
    while at.len() >= 4 {
        let n = u32::from_le_bytes(at[..4].try_into().unwrap()) as usize;
        let Some(x) = at.get(4..4 + n) else { break };
        out.extend(unpack(x, if old { DOT - 2 } else { DOT })?);
        at = &at[4 + n..];
    }
    if out.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "回放是空的"));
    }
    Ok(out)
}

/// 跑一整局 AI 对打。`days` 到了还没分胜负就停。`dir` 给了就存复盘。
pub fn play(map: &crate::nation::Nation, seed: u64, days: f64, lineup: &[&'static str], dir: Option<&Path>, mut tell: impl FnMut(&Grand)) -> io::Result<Grand> {
    let mut g = Grand::new(map, seed);
    g.lineup = lineup.to_vec();
    let mut staff = Vec::new();
    enlist(&mut staff, &mut g);
    let mut c = dir.map(|d| Chronicle::new(d, &mut g, seed)).transpose()?;
    while g.world.winner.is_none() && (g.world.tick as f64) < days * DAY {
        enlist(&mut staff, &mut g);
        for s in &mut staff {
            s.command(&mut g);
        }
        g.advance();
        match &mut c {
            Some(c) => c.step(&mut g, &mut staff)?,
            None => staff.iter_mut().for_each(|s| s.log.clear()),
        }
        if g.world.tick % DAY as i32 == 0 {
            tell(&g);
        }
    }
    if let Some(c) = &mut c {
        c.report(&g)?;
    }
    Ok(g)
}

/// 各派在几局里的平均成绩（资源占比 ÷ 开局家数占比；1 = 平均水平）。
pub fn score(games: &[Grand]) -> HashMap<&'static str, f64> {
    let mut m: HashMap<&'static str, f64> = HashMap::new();
    for g in games {
        let n = g.sites.len() as f64;
        for (a, v) in Chronicle::by_school(g) {
            let began = g.ai[..g.sites.len()].iter().filter(|x| **x == a).count() as f64 / n;
            *m.entry(a).or_default() += v / began.max(1e-9) / games.len() as f64;
        }
    }
    m
}
