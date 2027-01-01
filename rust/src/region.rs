//! 勾选几个地区拼成一张大地图。每个地区一块（scripts/nation/region.py 生成），都在同一个全局格网上，拼起来严丝合缝。
use crate::campaign::{OUTSIDE, WATER};
use crate::engine::{Axial, Faction};
use crate::nation::{find, Extra, Nation};
use crate::terrain::Terrain;
use std::io::{Error, ErrorKind, Read, Result};

/// 目录里的一个地区（data/regions/index.json）。
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Region {
    pub id: String,
    pub name: String,
    /// 几个县，也就是开局几家军阀。
    pub counties: usize,
    /// 分组：华东、华北……，或者“可选”（台湾、朝鲜、韩国、外蒙古）。
    pub group: String,
}

const DIR: &str = "data/regions";
const NATION: &str = "全国";

fn bad(m: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidData, m.into())
}

/// 有哪些地区；没生成过就是空的。
pub fn catalogue() -> Vec<Region> {
    find(&format!("{DIR}/index.json")).and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// `浙江+江西`、`330000+360000`，或者 `全国`（不含可选的几块）→ 目录里的地区，按目录的顺序，去掉重复的。
pub fn choose(spec: &str) -> Result<Vec<Region>> {
    let all = catalogue();
    let want: Vec<&str> = spec.split('+').map(str::trim).filter(|x| !x.is_empty()).collect();
    for w in want.iter().filter(|w| **w != NATION) {
        if !all.iter().any(|r| r.id == *w || r.name == *w) {
            return Err(bad(format!("没有“{w}”这个地区")));
        }
    }
    Ok(all.into_iter().filter(|r| want.iter().any(|w| r.id == *w || r.name == *w || *w == NATION && r.group != "可选")).collect())
}

/// 统一的写法，存进复盘：`330000+360000`。
pub fn spec(v: &[Region]) -> String {
    v.iter().map(|r| r.id.as_str()).collect::<Vec<_>>().join("+")
}

/// 一块文件解压以后：魔数后面四个数（左上角在全局格网的列、行，宽、高）和剩下的字节。
pub fn open(id: &str, kind: &str, magic: &[u8; 4]) -> Result<([i32; 4], Vec<u8>)> {
    let (at, mut rest) = head(id, kind, magic)?;
    // 大省解压以后有几百兆，先按大小要好地方，免得边读边搬家
    let mut b = Vec::with_capacity(at[2] as usize * at[3] as usize * if kind == "relief" { 5 } else { 4 } + (1 << 20));
    rest.read_to_end(&mut b)?;
    Ok((at, b))
}

/// 只读开头：在哪、多大；后面的等要用再解压。
fn head(id: &str, kind: &str, magic: &[u8; 4]) -> Result<([i32; 4], impl Read)> {
    let path = find(&format!("{DIR}/{id}.{kind}")).ok_or_else(|| bad(format!("缺少地区文件 {id}.{kind}")))?;
    let mut rest = flate2::read::GzDecoder::new(std::fs::File::open(path)?).take(1 << 30);
    let mut b = [0u8; 20];
    rest.read_exact(&mut b)?;
    if &b[..4] != magic {
        return Err(bad(format!("{id}.{kind} 格式不对")));
    }
    let at = std::array::from_fn(|i| i32::from_le_bytes(b[4 + i * 4..8 + i * 4].try_into().unwrap()));
    if !(1..=40_000).contains(&at[2]) || !(1..=40_000).contains(&at[3]) {
        return Err(bad(format!("{id}.{kind} 大小不对")));
    }
    Ok((at, rest))
}

pub fn compose(v: &[Region]) -> Result<Nation> {
    let total: usize = v.iter().map(|r| r.counties).sum();
    if v.is_empty() || total > Faction::MOST {
        return Err(bad(format!("选了 {total} 个县，一张图要 1～{} 个", Faction::MOST)));
    }
    let pieces = v.iter().map(|r| Ok(head(&r.id, "map", b"RGN1")?.0)).collect::<Result<Vec<_>>>()?;
    let low = |k: usize| pieces.iter().map(|p| p[k]).min().unwrap();
    let high = |k: usize| pieces.iter().map(|p| p[k] + p[k + 2]).max().unwrap();
    // 行要从偶数起，不然奇偶行错开的半格就反了
    let (c0, r0) = (low(0), low(1) & !1);
    let (cols, rows) = (high(0) - c0, high(1) - r0);
    if cols > 20_000 || rows > 20_000 {
        return Err(bad("选的地区隔得太远了"));
    }
    let n = cols as usize * rows as usize;
    let (mut h, mut ground, mut own) = (vec![0u8; n], vec![OUTSIDE; n], vec![0u16; n]);
    let mut all = Extra::default();
    for a in v {
        let ([dc, dr, c, r], b) = open(&a.id, "map", b"RGN1")?;
        let m = c as usize * r as usize;
        let rest = b.get(4 * m..).ok_or_else(|| bad("地区文件不完整"))?;
        let (x, y, first) = (dc - c0, dr - r0, all.counties.len());
        for i in 0..m {
            let to = (i / c as usize + y as usize) * cols as usize + i % c as usize + x as usize;
            let who = u16::from_le_bytes([b[2 * m + 2 * i], b[2 * m + 2 * i + 1]]);
            let g = b[m + i];
            // 自己的地说了算；水面只填还没人认的
            if who > 0 {
                (h[to], ground[to], own[to]) = (b[i], g, who + first as u16);
            } else if g == WATER && ground[to] == OUTSIDE {
                (h[to], ground[to]) = (b[i], g);
            }
        }
        let e: Extra = serde_json::from_slice(rest).map_err(|e| bad(e.to_string()))?;
        if e.towns.len() != e.counties.len() {
            return Err(bad("地区文件里的城区和县对不上"));
        }
        all.counties.extend(e.counties.into_iter().map(|t| (t.0, t.1 + x, t.2 + y, t.3, t.4)));
        all.towns.extend(e.towns.into_iter().map(|t| t.into_iter().map(|p| (p.0 + x, p.1 + y)).collect::<Vec<_>>()));
        all.cities.extend(e.cities.into_iter().map(|t| (t.0, t.1 + x, t.2 + y)));
        all.works.extend(e.works.into_iter().map(|t| (t.0, t.1 + x, t.2 + y, t.3)));
        let shift = |l: Vec<Vec<(f32, f32)>>| l.into_iter().map(|l| l.into_iter().map(|p| (p.0 + x as f32, p.1 + y as f32)).collect::<Vec<_>>()).collect::<Vec<_>>();
        all.rivers.extend(shift(e.rivers));
        all.rails.extend(shift(e.rails));
    }
    for run in own.chunk_by(|a, b| a == b) {
        all.lands.extend([run[0] as u32, run.len() as u32]);
    }
    // 大本营只有两方对打的老玩法用，随便放
    let hq = [Axial { q: 0, r: 0 }; 2];
    Ok(Nation { terrain: Terrain::wide(cols, rows, h, ground, hq), extra: all, towns: Vec::new(), spec: spec(v), corner: (c0, r0) })
}
