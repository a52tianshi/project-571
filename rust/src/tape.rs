//! 每回合都记的录像：每 [`FRAME`] 回合一张完整的照片，中间每回合只记变了的兵牌、城和消息。
//!
//! 文件 = 魔数，然后一块接一块：`块长 u32 | 第一回合 i32 | 几回合 u32 | 几个势力份额 u32 | 份额 f32… | gzip(照片 + 每回合的变化)`。
//! 放的时候只解压正在看的那一块，所以再长的局也不占多少内存。
use crate::chronicle::{load_old, read_shot, write_shot, FRAME};
use crate::grand::Grand;
use crate::room::{dots, photograph, town, Dot, Shot, Town};
use std::collections::HashMap;
use std::io::{self, Error, ErrorKind, Read, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender};

pub const MAGIC: &[u8; 8] = b"p571war4";
/// 一个兵牌几个字节。
pub const DOT: usize = 20;
pub type Row = [u8; DOT];

pub fn row(d: &Dot) -> Row {
    let (c, r, n, g) = (d.col.to_le_bytes(), d.row.to_le_bytes(), d.nth.to_le_bytes(), d.group.to_le_bytes());
    [c[0], c[1], r[0], r[1], d.who as u8, d.lord as u8, n[0], n[1], d.gun as u8, d.routing as u8, d.marching as u8, d.dug, d.strength, d.org, d.supply, g[0], g[1], d.no, (d.who >> 8) as u8, (d.lord >> 8) as u8]
}

pub fn dot(v: &Row) -> Dot {
    let two = |a: usize, b: usize| u16::from_le_bytes([v[a], v[b]]);
    Dot { col: two(0, 1), row: two(2, 3), who: two(4, 18), lord: two(5, 19), nth: two(6, 7), gun: v[8] > 0, routing: v[9] > 0, marching: v[10] > 0, dug: v[11], strength: v[12], org: v[13], supply: v[14], group: two(15, 16), no: v[17] }
}

fn bad(e: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidData, e.into())
}

/// 一列一列地写，压得更小。
pub fn write_rows(z: &mut impl Write, rows: &[Row]) -> io::Result<()> {
    z.write_all(&(rows.len() as u32).to_le_bytes())?;
    (0..DOT).try_for_each(|k| z.write_all(&rows.iter().map(|r| r[k]).collect::<Vec<u8>>()))
}

fn word(z: &mut impl Read) -> io::Result<u32> {
    let mut w = [0; 4];
    z.read_exact(&mut w)?;
    Ok(u32::from_le_bytes(w))
}

fn bytes(z: &mut impl Read, n: usize) -> io::Result<Vec<u8>> {
    let mut v = Vec::new();
    z.take(n as u64).read_to_end(&mut v)?;
    if v.len() == n { Ok(v) } else { Err(bad("录像不完整")) }
}

pub fn read_rows(z: &mut impl Read) -> io::Result<Vec<Row>> {
    let n = word(z)? as usize;
    let v = bytes(z, n * DOT)?;
    Ok((0..n).map(|i| std::array::from_fn(|k| v[k * n + i])).collect())
}

fn write_marks(z: &mut impl Write, v: &[u32]) -> io::Result<()> {
    z.write_all(&(v.len() as u32).to_le_bytes())?;
    // 存和前一个的差，多半很小
    let gaps: Vec<[u8; 4]> = v.iter().scan(0, |old, &x| Some((x - std::mem::replace(old, x)).to_le_bytes())).collect();
    (0..4).try_for_each(|k| z.write_all(&gaps.iter().map(|g| g[k]).collect::<Vec<u8>>()))
}

fn read_marks(z: &mut impl Read) -> io::Result<Vec<u32>> {
    let n = word(z)? as usize;
    let v = bytes(z, n * 4)?;
    Ok((0..n).scan(0u32, |old, i| { *old = old.wrapping_add(u32::from_le_bytes(std::array::from_fn(|k| v[k * n + i]))); Some(*old) }).collect())
}

/// 一回合里除了兵牌以外变了什么。
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Light {
    tick: i32,
    fights: Vec<(u16, u16)>,
    towns: Vec<(u16, Town)>,
    news: Vec<(i32, u16, String, i32, i32)>,
}

/// 一回合要记的东西，从战局里抄出来以后就和战局无关了。
pub enum Page {
    /// 完整照片。
    Whole(Shot),
    /// 各兵牌、各城，和这一回合的交火、消息。
    Turn(Vec<Row>, Vec<Town>, Light),
}

/// 抄 [`Page`] 的。
#[derive(Default)]
pub struct Camera {
    open: bool,
}

impl Camera {
    /// 抄下这一回合。`whole` = 一定要完整照片。
    pub fn snap(&mut self, g: &mut Grand, whole: bool) -> Page {
        let t = g.world.tick;
        if !self.open || t % FRAME == 0 || whole {
            self.open = true;
            return Page::Whole(photograph(g, None, None, "", 0.0));
        }
        let rows = dots(g, |_, _| true, None).iter().map(row).collect();
        let all: Vec<usize> = (0..g.sites.len()).collect();
        let towns = crate::engine::spread_if(500, &all, |&i| town(g, i, None));
        let mut l = Light { tick: t, ..Default::default() };
        l.fights = g.world.events.iter().map(|e| crate::engine::axial_to_offset(e.at)).map(|(c, r)| (c as u16, r as u16)).collect();
        l.news = g.news.iter().rev().take_while(|n| n.0 >= t - 1).filter(|n| n.0 == t).map(|n| { let p = crate::engine::axial_to_offset(n.3); (n.0, n.1, n.2.clone(), p.0, p.1) }).collect();
        Page::Turn(rows, towns, l)
    }

    /// 这一块收尾了，下一张要完整照片。
    pub fn close(&mut self) {
        self.open = false;
    }
}

enum Job {
    Page(Page),
    /// 把手上这一块收尾，写完回个话。
    Finish,
}

/// 在另一个线程上压缩、写文件，不耽误打仗。丢掉它的时候会等它写完。
pub struct Writer {
    jobs: Option<SyncSender<Job>>,
    done: Receiver<io::Result<()>>,
    hand: Option<std::thread::JoinHandle<()>>,
}

impl Writer {
    pub fn new(mut file: impl Write + Send + 'static) -> io::Result<Writer> {
        file.write_all(MAGIC)?;
        // 写得慢的时候最多攒这么多回合，再多就等它
        let (jobs, todo) = std::sync::mpsc::sync_channel(64);
        let (tell, done) = std::sync::mpsc::channel();
        let hand = std::thread::spawn(move || {
            let mut r = Recorder::default();
            let mut put = |b: Option<Vec<u8>>| b.map_or(Ok(()), |b| file.write_all(&b));
            let mut work = |j: Job| -> io::Result<bool> {
                match j {
                    Job::Page(p) => put(r.take(p)?).map(|_| false),
                    Job::Finish => put(r.finish()?).map(|_| true),
                }
            };
            for j in todo {
                match work(j) {
                    Ok(false) => {}
                    Ok(true) => drop(tell.send(Ok(()))),
                    Err(e) => return drop(tell.send(Err(e))),
                }
            }
        });
        Ok(Writer { jobs: Some(jobs), done, hand: Some(hand) })
    }

    fn send(&self, j: Job) -> io::Result<()> {
        self.jobs.as_ref().unwrap().send(j).or_else(|_| self.done.recv().unwrap_or_else(|_| Err(bad("录像线程停了"))))
    }

    pub fn page(&self, p: Page) -> io::Result<()> {
        self.send(Job::Page(p))
    }

    /// 把手上的收尾、写进磁盘，等它写完。
    pub fn finish(&self) -> io::Result<()> {
        self.send(Job::Finish)?;
        self.done.recv().unwrap_or_else(|_| Err(bad("录像线程停了")))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(h) = self.hand.take() {
            let _ = h.join();
        }
    }
}

/// 正在录的一块。
#[derive(Default)]
pub struct Recorder {
    first: i32,
    count: u32,
    shares: Vec<f32>,
    body: Vec<u8>,
    rows: Vec<Row>,
    at: HashMap<(u16, u8), u32>,
    towns: Vec<Town>,
    day: Option<i32>,
}

/// 城的这些变了才值得每回合记；存的税、攒的人力一直在涨，等下一张完整照片就行。
fn face(t: &Town) -> (u16, u16, bool, Option<u16>, u16, u8, Option<(u16, u32)>, bool) {
    (t.owner, t.lord, t.taxed, t.prize, t.recruiter, t.rate, t.flag.map(|f| (f.0, f.1.to_bits())), t.contested)
}

impl Recorder {
    /// 记下这一回合。返回写满的一块（要接着写进文件）。
    pub fn take(&mut self, p: Page) -> io::Result<Option<Vec<u8>>> {
        let (now, towns, mut l) = match p {
            Page::Turn(..) if self.count == 0 => return Err(bad("录像要从完整照片开始")),
            Page::Turn(r, t, l) => (r, t, l),
            Page::Whole(s) => return self.start(s),
        };
        self.count += 1;
        let mut kept = vec![false; self.rows.len()];
        let (mut moved, mut fresh) = (Vec::new(), Vec::new());
        for r in now {
            match self.at.get(&key(&r)) {
                Some(&i) => {
                    kept[i as usize] = true;
                    if self.rows[i as usize] != r {
                        moved.push((i, r));
                    }
                }
                None => fresh.push(r),
            }
        }
        moved.sort_unstable_by_key(|x| x.0);
        let diff: Vec<Row> = moved.iter().map(|(i, r)| std::array::from_fn(|k| r[k] ^ self.rows[*i as usize][k])).collect();
        let gone: Vec<u32> = (0..kept.len() as u32).filter(|&i| !kept[i as usize]).collect();
        for (i, x) in towns.into_iter().enumerate() {
            if face(&x) != face(&self.towns[i]) {
                self.towns[i] = x;
                l.towns.push((i as u16, x));
            }
        }
        let j = serde_json::to_vec(&l)?;
        let z = &mut self.body;
        z.write_all(&(j.len() as u32).to_le_bytes())?;
        z.write_all(&j)?;
        write_marks(z, &moved.iter().map(|x| x.0).collect::<Vec<_>>())?;
        write_rows(z, &diff)?;
        write_marks(z, &gone)?;
        write_rows(z, &fresh)?;
        for (i, r) in moved {
            self.rows[i as usize] = r;
        }
        if !gone.is_empty() || !fresh.is_empty() {
            let mut k = kept.iter();
            self.rows.retain(|_| *k.next().unwrap());
            self.rows.extend(fresh);
            self.index();
        }
        Ok(None)
    }

    fn start(&mut self, s: Shot) -> io::Result<Option<Vec<u8>>> {
        let out = self.finish()?;
        let t = s.tick;
        let day = t.div_euclid(crate::grand::DAY as i32);
        self.shares = if self.day.replace(day) != Some(day) { s.lords.iter().map(|l| l.share).collect() } else { Vec::new() };
        (self.first, self.count) = (t, 1);
        write_shot(&mut self.body, &s)?;
        self.rows = s.dots.iter().map(row).collect();
        self.towns = s.towns;
        self.index();
        Ok(out)
    }

    fn index(&mut self) {
        self.at = self.rows.iter().enumerate().map(|(i, r)| (key(r), i as u32)).collect();
    }

    /// 把手上这一块收尾。
    pub fn finish(&mut self) -> io::Result<Option<Vec<u8>>> {
        if self.count == 0 {
            return Ok(None);
        }
        let mut b = Vec::new();
        b.extend(self.first.to_le_bytes());
        b.extend(self.count.to_le_bytes());
        b.extend((self.shares.len() as u32).to_le_bytes());
        self.shares.iter().for_each(|x| b.extend(x.to_le_bytes()));
        let mut z = flate2::write::GzEncoder::new(b, flate2::Compression::default());
        z.write_all(&self.body)?;
        self.body.clear();
        self.count = 0;
        let b = z.finish()?;
        Ok(Some([&(b.len() as u32).to_le_bytes()[..], &b].concat()))
    }
}

fn key(r: &Row) -> (u16, u8) {
    (u16::from_le_bytes([r[15], r[16]]), r[17])
}

struct Block {
    first: i32,
    last: i32,
    from: usize,
    to: usize,
}

/// 正放到哪儿。
struct Head {
    block: usize,
    rest: std::io::Cursor<Vec<u8>>,
    shot: Shot,
    rows: Vec<Row>,
}

/// 一盘录像。
pub struct Tape {
    /// 老格式：一张张照片，全在内存里。
    loose: Vec<Shot>,
    b: Vec<u8>,
    blocks: Vec<Block>,
    head: Option<Head>,
    /// 每天零点各势力的资源份额。
    pub shares: Vec<(i32, Vec<f32>)>,
}

impl Tape {
    /// 文件尾巴不完整就放到最后一块完整的。
    pub fn open(path: &Path) -> io::Result<Tape> {
        let b = std::fs::read(path)?;
        let mut t = Tape { loose: Vec::new(), b, blocks: Vec::new(), head: None, shares: Vec::new() };
        if !t.b.starts_with(MAGIC) {
            t.loose = load_old(&t.b)?;
            t.b = Vec::new();
            t.shares = t.loose.iter().filter(|s| !s.lords.is_empty()).map(|s| (s.tick, s.lords.iter().map(|l| l.share).collect())).collect();
            return Ok(t);
        }
        let at = |i: usize| t.b.get(i..i + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
        let mut i = MAGIC.len();
        while let Some(n) = at(i) {
            let end = i + 4 + n as usize;
            if end > t.b.len() {
                break;
            }
            let (Some(first), Some(count), Some(m)) = (at(i + 4), at(i + 8), at(i + 12)) else { break };
            let from = i + 16 + 4 * m as usize;
            if count == 0 || from > end {
                return Err(bad("录像坏了"));
            }
            if m > 0 {
                t.shares.push((first as i32, t.b[i + 16..from].chunks(4).map(|x| f32::from_le_bytes(x.try_into().unwrap())).collect()));
            }
            t.blocks.push(Block { first: first as i32, last: first as i32 + count as i32 - 1, from, to: end });
            i = end;
        }
        if t.blocks.is_empty() { Err(bad("回放是空的")) } else { Ok(t) }
    }

    /// 从第几回合到第几回合。
    pub fn span(&self) -> (i32, i32) {
        match self.blocks.last() {
            Some(b) => (self.blocks[0].first, b.last),
            None => (self.loose[0].tick, self.loose[self.loose.len() - 1].tick),
        }
    }

    fn start(&mut self, k: usize) -> io::Result<()> {
        let b = &self.blocks[k];
        let mut body = Vec::new();
        flate2::read::GzDecoder::new(&self.b[b.from..b.to]).take(1 << 30).read_to_end(&mut body)?;
        let mut rest = std::io::Cursor::new(body);
        let shot = read_shot(&mut rest, DOT)?;
        self.head = Some(Head { block: k, rows: shot.dots.iter().map(row).collect(), rest, shot });
        Ok(())
    }

    /// 第 `tick` 回合的样子。往后放很快，往回跳要从那一块的开头解起。
    pub fn at(&mut self, tick: i32) -> io::Result<Shot> {
        if self.blocks.is_empty() {
            let i = self.loose.partition_point(|s| s.tick <= tick).saturating_sub(1);
            return Ok(self.loose[i].clone());
        }
        let k = self.blocks.partition_point(|b| b.first <= tick).saturating_sub(1);
        if self.head.as_ref().is_none_or(|h| h.block != k || h.shot.tick > tick) {
            self.start(k)?;
        }
        let (h, last) = (self.head.as_mut().unwrap(), self.blocks[k].last.min(tick));
        while h.shot.tick < last {
            h.next()?;
        }
        h.shot.dots = h.rows.iter().map(dot).collect();
        Ok(h.shot.clone())
    }

    /// 只要那些完整的照片，按回合排好。
    pub fn stills(mut self) -> io::Result<Vec<Shot>> {
        if self.blocks.is_empty() {
            return Ok(self.loose);
        }
        let ticks: Vec<i32> = self.blocks.iter().map(|b| b.first).collect();
        ticks.into_iter().map(|t| self.at(t)).collect()
    }
}

impl Head {
    fn next(&mut self) -> io::Result<()> {
        let z = &mut self.rest;
        let n = word(z)? as usize;
        let l: Light = serde_json::from_slice(&bytes(z, n)?).map_err(|e| bad(e.to_string()))?;
        let (marks, diff) = (read_marks(z)?, read_rows(z)?);
        for (i, d) in marks.iter().zip(diff) {
            let r = self.rows.get_mut(*i as usize).ok_or_else(|| bad("录像坏了"))?;
            (0..DOT).for_each(|k| r[k] ^= d[k]);
        }
        let gone: std::collections::HashSet<u32> = read_marks(z)?.into_iter().collect();
        if !gone.is_empty() {
            let mut i = 0;
            self.rows.retain(|_| { i += 1; !gone.contains(&(i - 1)) });
        }
        self.rows.extend(read_rows(z)?);
        for (i, t) in l.towns {
            *self.shot.towns.get_mut(i as usize).ok_or_else(|| bad("录像坏了"))? = t;
        }
        (self.shot.tick, self.shot.fights) = (l.tick, l.fights);
        // 新消息在前
        self.shot.news.splice(0..0, l.news);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grand::enlist;
    use crate::nation::Nation;

    /// 录下来的每一回合都和当时拍的照片一样；随便跳到哪一回合也一样。
    #[test]
    fn every_tick_reads_back() {
        let mut g = Grand::new(&Nation::load_war("data/zhejiang.map").unwrap(), 5);
        let (mut staff, mut cam, mut rec) = (Vec::new(), Camera::default(), Recorder::default());
        let (mut file, mut truth) = (MAGIC.to_vec(), Vec::new());
        let n = 8 * crate::grand::DAY as usize;
        for i in 0..n {
            enlist(&mut staff, &mut g);
            crate::grand::turn(&mut staff, &mut g);
            g.advance();
            file.extend(rec.take(cam.snap(&mut g, false)).unwrap().unwrap_or_default());
            if i % 7 == 0 || i > n - 40 {
                truth.push(photograph(&mut g, None, None, "", 0.0));
            }
        }
        file.extend(rec.finish().unwrap().unwrap());
        let path = std::env::temp_dir().join(format!("p571-tape-{}.p571w", std::process::id()));
        std::fs::write(&path, file).unwrap();
        let mut t = Tape::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(t.span().1, g.world.tick);
        assert!(truth.iter().any(|s| !s.fights.is_empty()) && truth.iter().any(|s| s.towns.iter().any(|t| t.flag.is_some())), "这一局没打起来，测不出什么");
        let same = |t: &mut Tape, s: &Shot| {
            let x = t.at(s.tick).unwrap();
            let sorted = |s: &Shot| { let mut v: Vec<Row> = s.dots.iter().map(row).collect(); v.sort_by_key(key); v };
            assert!(x.tick == s.tick && sorted(&x) == sorted(s), "第 {} 回合的兵牌不一样", s.tick);
            assert!(x.towns.iter().zip(&s.towns).all(|(a, b)| face(a) == face(b)) && x.fights == s.fights, "第 {} 回合的城或交火不一样", s.tick);
        };
        truth.iter().for_each(|s| same(&mut t, s));
        truth.iter().rev().step_by(41).for_each(|s| same(&mut t, s));
    }
}
