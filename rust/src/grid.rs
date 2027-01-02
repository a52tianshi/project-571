//! 大地图用的分块存储：全图按格子序号每 64 格一块，没碰过的块不占内存，读出来是默认值。
//! 全国地图（约 9000 万格）上只有千分之一的格子有部队，整张表铺开会吃掉几十 GB。
use crate::engine::{offset_to_axial, Axial, Faction};
use serde::ser::{Serialize, SerializeSeq, Serializer};

const BITS: usize = 6;
const PAGE: usize = 1 << BITS;

#[derive(Clone)]
pub struct Paged<T> {
    pages: Vec<Option<Box<[T; PAGE]>>>,
    len: usize,
    zero: T,
    used: usize,
}

impl<T: Copy + Default> Default for Paged<T> {
    fn default() -> Self {
        Paged::new(0)
    }
}

impl<T: Copy + Default> Paged<T> {
    pub fn new(len: usize) -> Self {
        Paged { pages: vec![None; len.div_ceil(PAGE)], len, zero: T::default(), used: 0 }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 实际占着内存的块数。
    pub fn used(&self) -> usize {
        self.used
    }

    #[inline]
    pub fn get(&self, i: usize) -> &T {
        match &self.pages[i >> BITS] {
            Some(p) => &p[i & (PAGE - 1)],
            None => &self.zero,
        }
    }

    #[inline]
    pub fn get_mut(&mut self, i: usize) -> &mut T {
        let slot = &mut self.pages[i >> BITS];
        if slot.is_none() {
            *slot = Some(Box::new([self.zero; PAGE]));
            self.used += 1;
        }
        &mut slot.as_mut().unwrap()[i & (PAGE - 1)]
    }

    /// 全部还原成默认值，内存也还回去。
    pub fn wipe(&mut self) {
        *self = Paged::new(self.len);
    }
}

/// 一格的完整信息（按需拼出来的，不是存储格式）。
#[derive(Clone, serde::Serialize)]
pub struct Tile {
    pub pos: Axial,
    pub col: i32,
    pub row: i32,
    pub controller: Faction,
    /// 这一格的工事：是地图属性，有朝向，跟谁占着无关。`dug[d]` = 朝第 d 个方向（AXIAL_DIRS 顺序）
    /// 累计挖了多少回合。朝 d 的工事护住从 d 及左右相邻两个方向（正面 120°）来的攻击，背后不护。
    /// 谁停在这格谁就能用；格子易手工事照样在——缴获的阵地正面朝着原主人的敌人，原主人反攻多半从背面来。
    pub dug: [i32; 6],
}

/// 全图格子：归属和工事。没打过仗的地方不占内存。
#[derive(Clone)]
pub struct Tiles {
    cols: i32,
    rows: i32,
    /// 开局归谁：None = 左半蓝、右半红。
    base: Option<Faction>,
    /// 0 = 还是开局的主人，否则是势力编号 + 1。
    ctrl: Paged<u16>,
    dug: Paged<[u8; 6]>,
}

impl Tiles {
    pub fn new(cols: i32, rows: i32) -> Tiles {
        let n = cols as usize * rows as usize;
        Tiles { cols, rows, base: None, ctrl: Paged::new(n), dug: Paged::new(n) }
    }

    pub fn len(&self) -> usize {
        self.ctrl.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 整张图都归 `f`。
    pub fn give_all(&mut self, f: Faction) {
        self.base = Some(f);
        self.ctrl.wipe();
    }

    pub fn pos(&self, i: usize) -> Axial {
        offset_to_axial(i as i32 % self.cols, i as i32 / self.cols)
    }

    #[inline]
    pub fn controller(&self, i: usize) -> Faction {
        match *self.ctrl.get(i) {
            n @ 1.. => Faction(n - 1),
            0 => self.base.unwrap_or(if (i as i32 % self.cols) < self.cols / 2 { Faction::Blue } else { Faction::Red }),
        }
    }

    pub fn set_controller(&mut self, i: usize, f: Faction) {
        if self.controller(i) != f {
            *self.ctrl.get_mut(i) = f.0 + 1;
        }
    }

    #[inline]
    pub fn dug(&self, i: usize) -> [i32; 6] {
        self.dug.get(i).map(i32::from)
    }

    pub fn set_dug(&mut self, i: usize, v: [i32; 6]) {
        if self.dug(i) != v {
            *self.dug.get_mut(i) = v.map(|x| x.clamp(0, 255) as u8);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = Tile> + '_ {
        (0..self.len()).map(|i| Tile {
            pos: self.pos(i),
            col: i as i32 % self.cols,
            row: i as i32 / self.cols,
            controller: self.controller(i),
            dug: self.dug(i),
        })
    }

    pub fn rows(&self) -> i32 {
        self.rows
    }
}

/// 存档里的格子：只记动过的。
#[derive(serde::Serialize, serde::Deserialize)]
pub struct TilesSave {
    base: Option<Faction>,
    ctrl: Vec<(usize, u16)>,
    dug: Vec<(usize, [u8; 6])>,
}

impl<T: Copy + Default + PartialEq> Paged<T> {
    /// 不是默认值的格子，从小到大。
    fn touched(&self) -> Vec<(usize, T)> {
        let pages = self.pages.iter().enumerate().filter_map(|(k, p)| Some((k, p.as_ref()?)));
        pages.flat_map(|(k, p)| p.iter().enumerate().filter(|x| *x.1 != T::default()).map(move |(i, &x)| (k * PAGE + i, x))).collect()
    }

    fn lay(&mut self, v: Vec<(usize, T)>) -> Result<(), String> {
        self.wipe();
        for (i, x) in v {
            if i >= self.len {
                return Err("有格子在地图外面".into());
            }
            *self.get_mut(i) = x;
        }
        Ok(())
    }
}

impl Tiles {
    pub fn freeze(&self) -> TilesSave {
        TilesSave { base: self.base, ctrl: self.ctrl.touched(), dug: self.dug.touched() }
    }

    pub fn thaw(&mut self, s: TilesSave) -> Result<(), String> {
        self.base = s.base;
        self.ctrl.lay(s.ctrl)?;
        self.dug.lay(s.dug)
    }
}

impl Serialize for Tiles {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut q = s.serialize_seq(Some(self.len()))?;
        for t in self.iter() {
            q.serialize_element(&t)?;
        }
        q.end()
    }
}

/// 一格里有几个单位、第一个是谁（同格的按部队下标从小到大串起来）。
#[derive(Clone, Copy, Default)]
struct Cell {
    count: u32,
    /// 部队下标 + 1，0 = 没有。
    head: u32,
}

/// 粗格边长（列、行）：比最远的视野、射程都大，先看粗格就能排除没有敌人的地方。
const BLOCK: i32 = 16;

/// 占位表：谁站在哪一格。
#[derive(Default)]
pub struct Occupancy {
    cells: Paged<Cell>,
    next: Vec<u32>,
    /// 每个部队是哪一方的。
    side: Vec<Faction>,
    touched: Vec<u32>,
    block_cols: i32,
    /// 每个粗格里有哪些势力：一般只有一两个，记短名单，势力再多也不占地方。
    blocks: Vec<Vec<Faction>>,
    /// 每个粗格里有哪些部队。
    inside: Vec<Vec<u32>>,
    /// 上次重排时每个部队在哪一格、是不是战斗部队；每一方各有哪些部队。
    laid: Vec<(i32, bool)>,
    teams: Vec<Vec<u32>>,
    calm: bool,
    /// 每个势力和谁说好了不打：（对方，是不是盟友）。不在里面的都是敌人；两方对打的局是空的。
    ties: Vec<Vec<(Faction, bool)>>,
}

impl Occupancy {
    /// 换一份停战、结盟名单：（甲，乙，是不是盟友）。
    pub fn set_ties(&mut self, all: impl Iterator<Item = (Faction, Faction, bool)>) {
        self.ties.clear();
        for (a, b, ally) in all {
            for (x, y) in [(a, b), (b, a)] {
                if self.ties.len() <= x.0 as usize {
                    self.ties.resize(x.0 as usize + 1, Vec::new());
                }
                self.ties[x.0 as usize].push((y, ally));
            }
        }
    }

    /// 停战 = Some(false)，盟友 = Some(true)，都不是 = None。
    #[inline]
    pub fn tie(&self, a: Faction, b: Faction) -> Option<bool> {
        self.ties.get(a.0 as usize)?.iter().find(|x| x.0 == b).map(|x| x.1)
    }

    /// `f` 说好了不打的各家。
    pub fn pals(&self, f: Faction) -> Vec<u16> {
        self.ties.get(f.0 as usize).map_or(Vec::new(), |v| v.iter().map(|x| x.0.0).collect())
    }

    /// 见面就打。
    #[inline]
    pub fn hostile(&self, a: Faction, b: Faction) -> bool {
        a != b && self.tie(a, b).is_none()
    }

    /// `b` 站着的格子，`a` 进不去：除了自己人和盟友。
    #[inline]
    pub fn bars(&self, a: Faction, b: Faction) -> bool {
        a != b && self.tie(a, b) != Some(true)
    }

    /// 一格里 `f` 有几个单位、有没有挡路的别家。
    #[inline]
    pub fn tread(&self, c: usize, f: Faction) -> (i32, bool) {
        let all = self.cells.get(c).count as i32;
        if all == 0 {
            return (0, false);
        }
        let own = self.at(c, f).count() as i32;
        (own, own < all && self.barring(c, f).next().is_some())
    }

    /// 一格里挡着 `f` 的部队，从小到大。
    pub fn barring(&self, c: usize, f: Faction) -> impl Iterator<Item = usize> + '_ {
        self.all(c).filter(move |&i| self.bars(f, self.side[i]))
    }

    /// 按 (格子, 哪一方, 是不是战斗部队) 重排；格子为负的（阵亡、越界）不进表。和上次一模一样就不动，返回 false。
    pub fn rebuild(&mut self, cols: i32, rows: i32, units: impl DoubleEndedIterator<Item = (i32, Faction, bool)> + ExactSizeIterator + Clone) -> bool {
        let n = cols as usize * rows as usize;
        if self.cells.len() == n && self.laid.len() == units.len() && units.clone().zip(self.laid.iter().zip(&self.side)).all(|((c, f, x), (l, s))| (c, x) == *l && f == *s) {
            return false;
        }
        self.laid.clear();
        self.laid.extend(units.clone().map(|(c, _, x)| (c, x)));
        self.teams.iter_mut().for_each(Vec::clear);
        for (i, (_, f, _)) in units.clone().enumerate() {
            if self.teams.len() <= f.0 as usize {
                self.teams.resize(f.0 as usize + 1, Vec::new());
            }
            self.teams[f.0 as usize].push(i as u32);
        }
        if self.cells.len() != n || self.cells.used() > 4 * units.len() + 1024 {
            self.cells = Paged::new(n);
            self.block_cols = cols / BLOCK + 1;
            self.blocks = vec![Vec::new(); (self.block_cols * (rows / BLOCK + 1)) as usize];
            self.inside = vec![Vec::new(); self.blocks.len()];
        } else {
            for &c in &self.touched {
                *self.cells.get_mut(c as usize) = Cell::default();
                let b = ((c as i32 / cols / BLOCK) * self.block_cols + c as i32 % cols / BLOCK) as usize;
                self.blocks[b].clear();
                self.inside[b].clear();
            }
        }
        self.touched.clear();
        self.next.clear();
        self.next.resize(units.len(), 0);
        self.side.clear();
        self.side.resize(units.len(), Faction::Blue);
        for (i, (c, f, _)) in units.enumerate().rev() {
            self.side[i] = f;
            if c < 0 {
                continue;
            }
            let cell = self.cells.get_mut(c as usize);
            if cell.count == 0 {
                self.touched.push(c as u32);
            }
            cell.count += 1;
            self.next[i] = cell.head;
            cell.head = i as u32 + 1;
            let b = ((c / cols / BLOCK) * self.block_cols + c % cols / BLOCK) as usize;
            self.inside[b].push(i as u32);
            let here = &mut self.blocks[b];
            if !here.contains(&f) {
                here.push(f);
            }
        }
        true
    }

    /// `f` 一方有哪些部队（阵亡的也算），从小到大。
    pub fn team(&self, f: Faction) -> &[u32] {
        self.teams.get(f.0 as usize).map_or(&[], |v| v)
    }

    /// `f` 的部队周围一个粗格以内的别家部队，从小到大；`all` = 停战的、盟友的也算，不然只算敌人。`cols` = 地图宽。
    pub fn close_foes(&self, f: Faction, cols: i32, all: bool) -> Vec<usize> {
        let rows = self.blocks.len() as i32 / self.block_cols.max(1);
        let mut near: Vec<i32> = self.team(f).iter().map(|&i| self.laid[i as usize].0).filter(|&c| c >= 0).map(|c| (c / cols / BLOCK) * self.block_cols + c % cols / BLOCK).collect();
        near.sort_unstable();
        near.dedup();
        let mut round: Vec<usize> = near.iter().flat_map(|&b| {
            let (x, y) = (b % self.block_cols, b / self.block_cols);
            ((y - 1).max(0)..=(y + 1).min(rows - 1)).flat_map(move |y| ((x - 1).max(0)..=(x + 1).min(self.block_cols - 1)).map(move |x| (y * self.block_cols + x) as usize))
        }).collect();
        round.sort_unstable();
        round.dedup();
        let mut out: Vec<usize> = round.into_iter().flat_map(|b| &self.inside[b]).map(|&i| i as usize).filter(|&i| if all { self.side[i] != f } else { self.hostile(f, self.side[i]) }).collect();
        out.sort_unstable();
        out
    }

    /// 上次重排时一共几个部队。
    pub fn known(&self) -> usize {
        self.laid.len()
    }

    /// 把占位表标成“没动过”或“可能动过”，见 `World::rebuild_occupancy`。
    pub fn calm(&mut self, v: bool) {
        self.calm = v;
    }

    pub fn is_calm(&self) -> bool {
        self.calm
    }

    pub fn ready(&self) -> bool {
        !self.cells.is_empty()
    }

    /// 一格里 `f` 有几个单位、有没有它的敌人。
    #[inline]
    pub fn tally(&self, c: usize, f: Faction) -> (i32, bool) {
        let all = self.cells.get(c).count as i32;
        if all == 0 {
            return (0, false);
        }
        let own = self.at(c, f).count() as i32;
        (own, own < all && self.foes(c, f).next().is_some())
    }

    fn all(&self, c: usize) -> impl Iterator<Item = usize> + '_ {
        let mut k = self.cells.get(c).head;
        std::iter::from_fn(move || {
            let i = (k as usize).checked_sub(1)?;
            k = self.next[i];
            Some(i)
        })
    }

    /// 一格里 `f` 的部队下标，从小到大。
    pub fn at(&self, c: usize, f: Faction) -> impl Iterator<Item = usize> + '_ {
        self.all(c).filter(move |&i| self.side[i] == f)
    }

    /// 一格里 `f` 的敌人，从小到大。
    pub fn foes(&self, c: usize, f: Faction) -> impl Iterator<Item = usize> + '_ {
        self.all(c).filter(move |&i| self.hostile(f, self.side[i]))
    }

    /// (列, 行) 周围一个粗格以内有没有这样的势力：没有就不用一圈圈找了。
    fn around(&self, col: i32, row: i32, want: impl Fn(Faction) -> bool) -> bool {
        let rows = self.blocks.len() as i32 / self.block_cols.max(1);
        let (x, y) = (col / BLOCK, row / BLOCK);
        ((y - 1).max(0)..=(y + 1).min(rows - 1)).any(|y| {
            let at = |x: i32| (y * self.block_cols + x) as usize;
            self.blocks[at((x - 1).max(0))..=at((x + 1).min(self.block_cols - 1))].iter().flatten().any(|&f| want(f))
        })
    }

    pub fn near(&self, col: i32, row: i32, f: Faction) -> bool {
        self.around(col, row, |x| x == f)
    }

    pub fn foe_near(&self, col: i32, row: i32, f: Faction) -> bool {
        self.around(col, row, |x| self.hostile(f, x))
    }
}
