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
    /// 0 = 还是开局的主人，1 = 蓝，2 = 红。
    ctrl: Paged<u8>,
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
            1 => Faction::Blue,
            2 => Faction::Red,
            _ => self.base.unwrap_or(if (i as i32 % self.cols) < self.cols / 2 { Faction::Blue } else { Faction::Red }),
        }
    }

    pub fn set_controller(&mut self, i: usize, f: Faction) {
        if self.controller(i) != f {
            *self.ctrl.get_mut(i) = if f == Faction::Blue { 1 } else { 2 };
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

impl Serialize for Tiles {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut q = s.serialize_seq(Some(self.len()))?;
        for t in self.iter() {
            q.serialize_element(&t)?;
        }
        q.end()
    }
}

/// 一格里双方各有几个单位、第一个是谁（同格的按部队下标从小到大串起来）。
#[derive(Clone, Copy, Default)]
pub struct Cell {
    pub count: [u32; 2],
    /// 部队下标 + 1，0 = 没有。
    head: [u32; 2],
}

/// 粗格边长（列、行）：比最远的视野、射程都大，先看粗格就能排除没有敌人的地方。
const BLOCK: i32 = 16;

/// 占位表：谁站在哪一格。
#[derive(Default)]
pub struct Occupancy {
    cells: Paged<Cell>,
    next: Vec<u32>,
    touched: Vec<u32>,
    block_cols: i32,
    /// 每个粗格里双方有没有部队。
    blocks: [Vec<bool>; 2],
}

impl Occupancy {
    /// 按 (格子, 是不是红方) 重排；格子为负的（阵亡、越界）不进表。
    pub fn rebuild(&mut self, cols: i32, rows: i32, units: impl DoubleEndedIterator<Item = (i32, bool)> + ExactSizeIterator) {
        let n = cols as usize * rows as usize;
        if self.cells.len() != n || self.cells.used() > 4 * units.len() + 1024 {
            self.cells = Paged::new(n);
            self.block_cols = cols / BLOCK + 1;
            self.blocks = [(); 2].map(|_| vec![false; (self.block_cols * (rows / BLOCK + 1)) as usize]);
        } else {
            for &c in &self.touched {
                *self.cells.get_mut(c as usize) = Cell::default();
                let b = ((c as i32 / cols / BLOCK) * self.block_cols + c as i32 % cols / BLOCK) as usize;
                self.blocks[0][b] = false;
                self.blocks[1][b] = false;
            }
        }
        self.touched.clear();
        self.next.clear();
        self.next.resize(units.len(), 0);
        for (i, (c, red)) in units.enumerate().rev() {
            if c < 0 {
                continue;
            }
            let (cell, s) = (self.cells.get_mut(c as usize), red as usize);
            if cell.count == [0, 0] {
                self.touched.push(c as u32);
            }
            cell.count[s] += 1;
            self.next[i] = cell.head[s];
            cell.head[s] = i as u32 + 1;
            self.blocks[s][((c / cols / BLOCK) * self.block_cols + c % cols / BLOCK) as usize] = true;
        }
    }

    pub fn ready(&self) -> bool {
        !self.cells.is_empty()
    }

    pub fn cells(&self) -> &Paged<Cell> {
        &self.cells
    }

    #[inline]
    pub fn count(&self, c: usize, side: usize) -> i32 {
        self.cells.get(c).count[side] as i32
    }

    /// 一格里某方的部队下标，从小到大。
    pub fn at(&self, c: usize, side: usize) -> impl Iterator<Item = usize> + '_ {
        let mut k = self.cells.get(c).head[side];
        std::iter::from_fn(move || {
            let i = (k as usize).checked_sub(1)?;
            k = self.next[i];
            Some(i)
        })
    }

    /// (列, 行) 周围一个粗格以内有没有某方的部队：没有就不用一圈圈找了。
    pub fn near(&self, col: i32, row: i32, side: usize) -> bool {
        let b = &self.blocks[side];
        let rows = b.len() as i32 / self.block_cols.max(1);
        let (x, y) = (col / BLOCK, row / BLOCK);
        (y - 1..=y + 1).any(|y| (x - 1..=x + 1).any(|x| x >= 0 && y >= 0 && x < self.block_cols && y < rows && b[(y * self.block_cols + x) as usize]))
    }
}
