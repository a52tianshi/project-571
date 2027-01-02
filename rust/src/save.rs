//! 存档：把一局大地图战争整个写进文件，读出来接着打，和没停过一模一样。
//! 地图、县城位置这些不变的不存，读档时照存档里写的那张图重新读；会变的全存，连各家 AI 正在盘算的也存。
//! 文件 = 一行说明（`Card`，列存档时只读这一行）+ gzip 压缩的 JSON。
use crate::grand::{Grand, GrandSave, Staff, DAY};
use crate::nation::Nation;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Error, ErrorKind, Read, Write};
use std::path::Path;

/// 存的东西变了、旧存档读不了时加 1；只是多了几项就给新的一项配默认值，不用加。
pub const FORMAT: u32 = 1;
const MAGIC: &str = "p571save ";
/// 说明那一行最长多少字节；解压以后最多多少字节。
const MAX_CARD: u64 = 64 << 10;
const MAX_BODY: u64 = 4 << 30;

/// 存档的说明。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub format: u32,
    /// 哪张图（`Nation::spec`）、几个县。
    pub map: String,
    pub towns: usize,
    pub seed: u64,
    pub tick: i32,
    /// 玩家是哪个军阀、叫什么；None = 只看不玩。
    pub me: Option<u16>,
    pub name: String,
}

impl Card {
    pub fn day(&self) -> i32 {
        (self.tick as f64 / DAY) as i32 + 1
    }
}

#[derive(Deserialize)]
struct In {
    grand: GrandSave,
    staff: Vec<(Staff, Option<serde_json::Value>)>,
    handed: HashMap<u16, bool>,
}

/// 读出来的一局。`handed` = 玩家有没有把闲着的营交给参谋。
pub struct Game {
    pub card: Card,
    pub g: Grand,
    pub staff: Vec<Staff>,
    pub handed: HashMap<u16, bool>,
}

impl Game {
    /// 存档时最近十来天各军阀的资源份额：第几天（同 `tick / DAY`）→ 各家几成。画走势用。
    pub fn shares(&self) -> std::collections::BTreeMap<i32, Vec<f32>> {
        let today = self.card.tick / DAY as i32;
        let n = self.g.past.len() as i32;
        self.g.past.iter().enumerate().map(|(i, v)| (today - n + 1 + i as i32, v.iter().map(|x| x.2 as f32).collect())).collect()
    }
}

fn bad(e: impl ToString) -> Error {
    Error::new(ErrorKind::InvalidData, e.to_string())
}

/// 把这一局抄成 JSON（还没压缩）。
pub fn freeze(g: &Grand, staff: &[Staff], handed: &HashMap<u16, bool>) -> io::Result<Vec<u8>> {
    use rayon::prelude::*;
    // 参谋们记的路线最多（全国图几百兆），分给几个核写，再照次序接起来；和 `In` 对应
    let staff: Vec<Vec<u8>> = staff.par_iter().map(|s| serde_json::to_vec(&(s, s.mind()))).collect::<Result<_, _>>()?;
    let (grand, handed) = (serde_json::to_vec(&g.freeze())?, serde_json::to_vec(handed)?);
    Ok([&b"{\"grand\":"[..], &grand, b",\"staff\":[", &staff.join(&b','), b"],\"handed\":", &handed, b"}"].concat())
}

pub fn card(g: &Grand, me: Option<u16>) -> Card {
    Card { format: FORMAT, map: g.map.clone(), towns: g.sites.len(), seed: g.seed(), tick: g.world.tick, me, name: me.map_or(String::new(), |k| g.lords[k as usize].name.clone()) }
}

/// 写进文件。先写到旁边，写完再改名：中途断电、磁盘满了，原来的存档还在。
pub fn write(file: &Path, card: &Card, body: &[u8]) -> io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let side = file.with_extension("tmp");
    let put = || {
        let mut f = std::fs::File::create(&side)?;
        writeln!(f, "{MAGIC}{}", serde_json::to_string(card)?)?;
        let mut z = flate2::write::GzEncoder::new(io::BufWriter::new(f), flate2::Compression::fast());
        z.write_all(body)?;
        z.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&side, file)
    };
    put().inspect_err(|_| drop(std::fs::remove_file(&side)))
}

fn head(f: &mut impl BufRead) -> io::Result<Card> {
    let mut line = Vec::new();
    f.take(MAX_CARD).read_until(b'\n', &mut line)?;
    let card: Card = line.strip_prefix(MAGIC.as_bytes()).and_then(|x| serde_json::from_slice(x).ok()).ok_or_else(|| bad("这不是存档，或者文件坏了"))?;
    if card.format != FORMAT {
        return Err(bad(format!("这个存档是别的版本存的（格式 {}，这个程序读 {FORMAT}）", card.format)));
    }
    Ok(card)
}

/// 只看说明。
pub fn peek(file: &Path) -> io::Result<Card> {
    head(&mut BufReader::new(std::fs::File::open(file)?))
}

/// 读档。`map` 必须是 `Card::map` 那张图。
pub fn read(file: &Path, map: &Nation) -> io::Result<Game> {
    let mut f = BufReader::new(std::fs::File::open(file)?);
    let card = head(&mut f)?;
    let mut body = Vec::new();
    flate2::bufread::GzDecoder::new(f).take(MAX_BODY).read_to_end(&mut body).map_err(|e| bad(format!("存档坏了：{e}")))?;
    thaw(card, &body, map)
}

pub fn thaw(card: Card, body: &[u8], map: &Nation) -> io::Result<Game> {
    if card.map != map.spec {
        return Err(bad("存档是在另一张图上打的"));
    }
    let x: In = serde_json::from_slice(body).map_err(|e| bad(format!("存档坏了：{e}")))?;
    let g = Grand::thaw(map, card.seed, x.grand).map_err(bad)?;
    let n = g.lords.len();
    if x.staff.len() > n || x.staff.iter().enumerate().any(|(i, s)| s.0.me as usize != i) || card.me.is_some_and(|k| k as usize >= x.staff.len()) {
        return Err(bad("存档坏了：军阀对不上"));
    }
    let mut staff = Vec::new();
    for (mut s, mind) in x.staff {
        s.recall_mind(g.ai[s.me as usize], mind).map_err(|e| bad(format!("存档坏了：{e}")))?;
        staff.push(s);
    }
    Ok(Game { card, g, staff, handed: x.handed })
}

// ------------------------------------------------------------ 各种东西怎么写成 JSON

/// 键不是一个词的表：写成按键排好的一对一对。
pub(crate) mod pairs {
    use super::*;
    use serde::{de::DeserializeOwned, Deserializer, Serializer};
    use std::hash::Hash;
    pub fn serialize<K: Serialize + Ord, V: Serialize, S: Serializer>(m: &HashMap<K, V>, s: S) -> Result<S::Ok, S::Error> {
        let mut v: Vec<(&K, &V)> = m.iter().collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        v.serialize(s)
    }
    pub fn deserialize<'de, K: DeserializeOwned + Eq + Hash, V: DeserializeOwned, D: Deserializer<'de>>(d: D) -> Result<HashMap<K, V>, D::Error> {
        Ok(Vec::<(K, V)>::deserialize(d)?.into_iter().collect())
    }
}

/// 集合：排好再写，同样的局面写出来一样。
pub(crate) mod sorted {
    use super::*;
    use serde::Serializer;
    use std::collections::HashSet;
    pub fn serialize<K: Serialize + Ord, S: Serializer>(m: &HashSet<K>, s: S) -> Result<S::Ok, S::Error> {
        let mut v: Vec<&K> = m.iter().collect();
        v.sort();
        v.serialize(s)
    }
}

/// 程序里写死的词：读回来要变回 `&'static str`。同一个词只留一份。
pub(crate) fn word(s: String) -> &'static str {
    static ALL: std::sync::Mutex<std::collections::BTreeSet<&'static str>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut all = ALL.lock().unwrap();
    if let Some(x) = all.get(s.as_str()) {
        return x;
    }
    let x: &'static str = Box::leak(s.into_boxed_str());
    all.insert(x);
    x
}

pub(crate) fn worded<'de, D: serde::Deserializer<'de>>(d: D) -> Result<std::collections::BTreeMap<&'static str, f64>, D::Error> {
    Ok(std::collections::BTreeMap::<String, f64>::deserialize(d)?.into_iter().map(|(k, v)| (word(k), v)).collect())
}

/// 路线：起点加上一步步往哪边走，`列,行:方向…`；中间断开就另起一段，用分号隔开。
pub(crate) mod trail {
    use super::*;
    use crate::engine::Axial;
    use serde::{Deserializer, Serializer};
    use std::sync::Arc;

    pub fn write(v: &[Axial]) -> String {
        let (mut s, mut last) = (String::new(), None::<Axial>);
        for &p in v {
            match last.and_then(|a| a.neighbors().iter().position(|&x| x == p)) {
                Some(d) => s.push((b'0' + d as u8) as char),
                None => s += &format!("{}{},{}:", if last.is_some() { ";" } else { "" }, p.q, p.r),
            }
            last = Some(p);
        }
        s
    }

    pub fn read(s: &str) -> Option<Vec<Axial>> {
        let mut out = Vec::new();
        for leg in s.split(';').filter(|x| !x.is_empty()) {
            let (at, steps) = leg.split_once(':')?;
            let (q, r) = at.split_once(',')?;
            let mut p = Axial { q: q.parse().ok()?, r: r.parse().ok()? };
            out.push(p);
            for d in steps.bytes() {
                p = *p.neighbors().get(d.checked_sub(b'0')? as usize)?;
                out.push(p);
            }
        }
        Some(out)
    }

    pub fn serialize<S: Serializer>(v: &Arc<Vec<Axial>>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&write(v))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<Axial>>, D::Error> {
        read(&String::deserialize(d)?).map(Arc::new).ok_or_else(|| serde::de::Error::custom("路线不对"))
    }

    /// 县到县的路线表。
    pub mod roads {
        use super::*;
        type Roads = HashMap<(usize, usize), Arc<Vec<Axial>>>;
        pub fn serialize<S: Serializer>(m: &Roads, s: S) -> Result<S::Ok, S::Error> {
            let mut v: Vec<(&(usize, usize), String)> = m.iter().map(|(k, r)| (k, write(r))).collect();
            v.sort();
            v.serialize(s)
        }
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Roads, D::Error> {
            let v = Vec::<((usize, usize), String)>::deserialize(d)?;
            v.into_iter().map(|(k, r)| Some((k, Arc::new(read(&r)?)))).collect::<Option<_>>().ok_or_else(|| serde::de::Error::custom("路线不对"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Axial;

    #[test]
    fn routes_read_back() {
        let a = Axial { q: -3, r: 8 };
        let mut v = vec![a];
        for d in [0, 5, 2, 2, 1] {
            v.push(v.last().unwrap().neighbors()[d]);
        }
        v.extend([Axial { q: 40, r: 1 }, Axial { q: 40, r: 1 }]);
        assert_eq!(trail::read(&trail::write(&v)).unwrap(), v);
        assert_eq!(trail::read("").unwrap(), vec![]);
        assert!(trail::read("1,2:9").is_none() && trail::read("1:0").is_none());
    }
}
