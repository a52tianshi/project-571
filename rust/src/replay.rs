//! 复盘与战报。
//!
//! - 录：观战时把收到的每一帧（增量编码的 protobuf）原样存进 `Tape`，开销很小（每帧几 KB）。
//! - 导出复盘：`.p571` 文件 = 文件头 + 开局帧号 + 逐帧数据（长度前缀）。同一条连接里本机“重开新局”过，
//!   就从最近一局的第一帧开始放（前面的帧只用来把增量解码到位）。
//! - 放：`Player` 按顺序解码（桌面客户端用后台线程驱动它）、按设定速度把画面交给界面；可暂停、调速、单步、拖动进度（每 64 帧存一个解码存档点）。
//! - 战报：把录像从头解一遍，生成 Markdown：对阵、结果、兵力随时间变化、完整战报日志。
use crate::arena::{ServerMsg, WatchFrame};
use crate::engine::{battle_clock, battle_elapsed, Faction, UnitKind};
use crate::wire::ServerDecoder;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAGIC: &[u8] = b"P571REPLAY1\n";
/// 每隔多少帧存一个解码存档点（拖动进度时从这里接着解）。
const CHECKPOINT_EVERY: usize = 64;

/// 录下来的帧。
#[derive(Default)]
pub struct Tape {
    pub bodies: Vec<Vec<u8>>,
    /// 最近一局从第几帧开始（回合倒退 = 本机重开了新局）。
    pub start: usize,
    last_tick: i32,
}

impl Tape {
    pub fn push(&mut self, body: Vec<u8>, tick: i32) {
        if tick < self.last_tick {
            self.start = self.bodies.len();
        }
        self.last_tick = tick;
        self.bodies.push(body);
    }

    /// 最近一局录了多少帧。
    pub fn frames(&self) -> usize {
        self.bodies.len() - self.start
    }
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn get_varint(buf: &[u8], at: &mut usize) -> io::Result<u64> {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let b = *buf.get(*at).ok_or_else(|| io::Error::other("复盘文件被截断"))?;
        *at += 1;
        v |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Ok(v);
        }
        shift += 7;
        if shift > 63 {
            return Err(io::Error::other("复盘文件格式不对"));
        }
    }
}

pub fn encode(bodies: &[Vec<u8>], start: usize) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    put_varint(&mut out, start as u64);
    for b in bodies {
        put_varint(&mut out, b.len() as u64);
        out.extend_from_slice(b);
    }
    out
}

pub fn decode(bytes: &[u8]) -> io::Result<(Vec<Vec<u8>>, usize)> {
    if !bytes.starts_with(MAGIC) {
        return Err(io::Error::other("不是 Project 571 复盘文件"));
    }
    let mut at = MAGIC.len();
    let start = get_varint(bytes, &mut at)? as usize;
    let mut bodies = Vec::new();
    while at < bytes.len() {
        let n = get_varint(bytes, &mut at)? as usize;
        let end = at.checked_add(n).filter(|&e| e <= bytes.len()).ok_or_else(|| io::Error::other("复盘文件被截断"))?;
        bodies.push(bytes[at..end].to_vec());
        at = end;
    }
    if bodies.is_empty() {
        return Err(io::Error::other("复盘文件里没有画面"));
    }
    let start = start.min(bodies.len() - 1);
    Ok((bodies, start))
}

/// 复盘、战报默认存放的目录：~/Documents/p571复盘
pub fn replay_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Documents").join("p571复盘")
}

/// 最近的复盘文件（新的在前）。
pub fn recent_replays(limit: usize) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(replay_dir()) else { return Vec::new() };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "p571"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(limit).map(|(_, p)| p).collect()
}

fn file_stem(f: &WatchFrame) -> String {
    let stamp: String = crate::engine::now_rfc3339().chars().take(19).map(|c| if c == ':' { '-' } else if c == 'T' { '_' } else { c }).collect();
    let clean = |s: &str| s.chars().filter(|c| !"/\\:*?\"<>| ".contains(*c)).take(24).collect::<String>();
    format!("{stamp}_{}对{}", clean(&f.blue_name), clean(&f.red_name))
}

/// 存到指定路径（旁边生成同名的 `_战报.md`），返回战报路径。
pub fn save(bodies: &[Vec<u8>], start: usize, path: &Path) -> io::Result<PathBuf> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, encode(bodies, start))?;
    let report = path.with_file_name(format!("{}_战报.md", path.file_stem().and_then(|s| s.to_str()).unwrap_or("复盘")));
    std::fs::write(&report, Report::build(bodies, start)?.markdown())?;
    Ok(report)
}

/// 把最近一局导出成复盘文件和战报，返回两个文件的路径。
pub fn export(bodies: &[Vec<u8>], start: usize) -> io::Result<(PathBuf, PathBuf)> {
    let rep = Report::build(bodies, start)?;
    let dir = replay_dir();
    std::fs::create_dir_all(&dir)?;
    let stem = file_stem(&rep.last);
    let replay = dir.join(format!("{stem}.p571"));
    let report = dir.join(format!("{stem}_战报.md"));
    std::fs::write(&replay, encode(bodies, start))?;
    std::fs::write(&report, rep.markdown())?;
    Ok((replay, report))
}

fn frame_of(dec: &mut ServerDecoder, body: &[u8]) -> Option<WatchFrame> {
    match dec.decode(body) {
        Ok(ServerMsg::Frame(f)) => Some(f),
        _ => None,
    }
}

// ---------------------------------------------------------------- 战报

struct Sample {
    tick: i32,
    side: [(usize, usize, f64); 2], // 步兵连数、炮兵连数、总兵力
}

pub struct Report {
    first: WatchFrame,
    last: WatchFrame,
    samples: Vec<Sample>,
    logs: Vec<String>,
    frames: usize,
}

fn sample(f: &WatchFrame) -> Sample {
    let mut side = [(0, 0, 0.0); 2];
    for u in &f.units {
        let s = &mut side[if u.faction == Faction::Blue { 0 } else { 1 }];
        if u.kind == UnitKind::Infantry { s.0 += 1 } else { s.1 += 1 }
        s.2 += u.strength;
    }
    Sample { tick: f.tick, side }
}

impl Report {
    pub fn build(bodies: &[Vec<u8>], start: usize) -> io::Result<Report> {
        let mut dec = ServerDecoder::new();
        let mut first: Option<WatchFrame> = None;
        let mut last: Option<WatchFrame> = None;
        let mut samples: Vec<Sample> = Vec::new();
        let mut logs: Vec<String> = Vec::new();
        let mut frames = 0;
        for (i, b) in bodies.iter().enumerate() {
            let Some(f) = frame_of(&mut dec, b) else { continue };
            if i < start {
                continue;
            }
            frames += 1;
            // 战报：每帧带最近 40 条（新的在前），按上一帧的最新一条找出新增的
            let head = logs.last().cloned();
            let fresh: Vec<&String> = match head.and_then(|h| f.logs.iter().position(|l| *l == h)) {
                Some(k) => f.logs[..k].iter().collect(),
                None => f.logs.iter().collect(),
            };
            logs.extend(fresh.into_iter().rev().cloned());
            // 兵力：开局一次，之后每个战场小时（16 回合）一次
            if samples.last().is_none_or(|s| f.tick >= s.tick + 16) {
                samples.push(sample(&f));
            }
            if first.is_none() {
                first = Some(f.clone());
            }
            last = Some(f);
        }
        let (Some(first), Some(last)) = (first, last) else { return Err(io::Error::other("录像里没有画面")) };
        if samples.last().is_some_and(|s| s.tick != last.tick) {
            samples.push(sample(&last));
        }
        Ok(Report { first, last, samples, logs, frames })
    }

    pub fn markdown(&self) -> String {
        let (f, l) = (&self.first, &self.last);
        let mut s = String::new();
        s.push_str(&format!("# 战报：{}\n\n", l.title));
        s.push_str(&format!("- 对阵：蓝方 **{}** 对 红方 **{}**\n", l.blue_name, l.red_name));
        s.push_str(&format!("- 地图：{} × {}，每方 {} 个连\n", l.cols, l.rows, l.per_side));
        let result = match l.winner {
            Some(w) => format!("{}胜：{}", if w == Faction::Blue { "蓝方" } else { "红方" }, l.win_reason),
            None if !l.win_reason.is_empty() => l.win_reason.clone(),
            None => "录像结束时尚未分出胜负".into(),
        };
        s.push_str(&format!("- 结果：{result}\n"));
        s.push_str(&format!("- 时间：{} 开战，{} 结束（第 {} 回合，历时 {}）\n", battle_clock(f.tick), battle_clock(l.tick), l.tick, battle_elapsed(l.tick)));
        s.push_str(&format!("- 战损：蓝方 {} 个连，红方 {} 个连\n", l.blue_lost, l.red_destroyed));
        let ai = |k: usize, name: &str| {
            let c = l.ai[k];
            if c.reported { format!("{name} 平均 {:.1} ms、最慢 {:.1} ms", c.avg_ms, c.max_ms) } else { format!("{name} 未报告") }
        };
        s.push_str(&format!("- AI 每回合计算时间：{}；{}\n", ai(0, "蓝方"), ai(1, "红方")));
        s.push_str(&format!("- 录像：{} 帧\n\n", self.frames));

        s.push_str("## 兵力变化（每个战场小时）\n\n| 战场时钟 | 回合 | 蓝方 步兵 / 炮兵 | 蓝方总兵力 | 红方 步兵 / 炮兵 | 红方总兵力 |\n|---|---:|---:|---:|---:|---:|\n");
        for x in &self.samples {
            let (b, r) = (x.side[0], x.side[1]);
            s.push_str(&format!("| {} | {} | {} / {} | {:.0} | {} / {} | {:.0} |\n", battle_clock(x.tick), x.tick, b.0, b.1, b.2, r.0, r.1, r.2));
        }
        s.push_str("\n## 战报日志\n\n");
        for line in &self.logs {
            s.push_str(&format!("- {line}\n"));
        }
        s
    }
}

pub fn export_report_for(path: &Path) -> io::Result<PathBuf> {
    let (bodies, start) = decode(&std::fs::read(path)?)?;
    let out = path.with_file_name(format!("{}_战报.md", path.file_stem().and_then(|s| s.to_str()).unwrap_or("复盘")));
    std::fs::write(&out, Report::build(&bodies, start)?.markdown())?;
    Ok(out)
}

// ---------------------------------------------------------------- 放

pub enum Cmd {
    Pause,
    Resume,
    Speed(u64),
    Step(u32),
    /// 跳到最近一局的第几帧（0 = 开局）
    Seek(usize),
}

#[derive(Clone, Copy, Default)]
pub struct Progress {
    /// 最近一局里的当前帧 / 总帧数
    pub pos: usize,
    pub total: usize,
    pub tick: i32,
    pub last_tick: i32,
}

pub struct Player {
    bodies: Vec<Vec<u8>>,
    start: usize,
    dec: ServerDecoder,
    /// 下一条要解的帧（全局序号）
    next: usize,
    checkpoints: Vec<(usize, ServerDecoder)>,
    current: Option<WatchFrame>,
    pub playing: bool,
    pub tick_ms: u64,
    last_tick: i32,
}

impl Player {
    pub fn new(bodies: Vec<Vec<u8>>, start: usize) -> Player {
        let mut p = Player { bodies, start, dec: ServerDecoder::new(), next: 0, checkpoints: Vec::new(), current: None, playing: true, tick_ms: 100, last_tick: 0 };
        // 最后一帧的回合数（进度条上显示总时长）
        let mut d = ServerDecoder::new();
        for b in &p.bodies {
            if let Some(f) = frame_of(&mut d, b) {
                p.last_tick = f.tick;
            }
        }
        p.seek_global(start);
        p
    }

    /// 前进一帧；已经是最后一帧时返回 false。
    pub fn step(&mut self) -> bool {
        self.decode_next()
    }

    /// 跳到最近一局的第 `k` 帧（0 = 开局）。
    pub fn seek(&mut self, k: usize) {
        self.seek_global(self.start + k);
    }

    pub fn at_end(&self) -> bool {
        self.next >= self.bodies.len()
    }

    /// 当前画面（原始录像里的样子）。
    pub fn frame(&self) -> Option<&WatchFrame> {
        self.current.as_ref()
    }

    fn total(&self) -> usize {
        self.bodies.len() - self.start
    }

    /// 解码第 `next` 帧，前进一格。
    fn decode_next(&mut self) -> bool {
        if self.next >= self.bodies.len() {
            return false;
        }
        if self.next % CHECKPOINT_EVERY == 0 && self.checkpoints.last().is_none_or(|c| c.0 < self.next) {
            self.checkpoints.push((self.next, self.dec.clone()));
        }
        if let Some(f) = frame_of(&mut self.dec, &self.bodies[self.next]) {
            self.current = Some(f);
        }
        self.next += 1;
        true
    }

    /// 让“当前画面”变成全局第 `i` 帧。
    fn seek_global(&mut self, i: usize) {
        let i = i.min(self.bodies.len() - 1);
        if i + 1 < self.next || self.next == 0 {
            // 往回跳：从不晚于 i 的最近存档点重新解
            let (at, dec) = self.checkpoints.iter().rev().find(|c| c.0 <= i).cloned().unwrap_or((0, ServerDecoder::new()));
            self.next = at;
            self.dec = dec;
        }
        while self.next <= i {
            self.decode_next();
        }
    }

    pub fn progress(&self) -> Progress {
        Progress { pos: self.next.saturating_sub(self.start + 1), total: self.total(), tick: self.current.as_ref().map(|f| f.tick).unwrap_or(0), last_tick: self.last_tick }
    }

    /// 交给界面的画面：暂停 / 速度按复盘自己的状态显示。
    pub fn shown(&self) -> Option<Arc<WatchFrame>> {
        self.current.as_ref().map(|f| {
            let mut f = f.clone();
            f.paused = !self.playing || self.next >= self.bodies.len();
            f.tick_ms = self.tick_ms;
            Arc::new(f)
        })
    }
}

