//! 指挥链骨架：**编制表 + 指挥权**，从代码上杜绝越级指挥。
//!
//! - 编制表 [`Org`] 是「哪个连归哪个编队」的唯一记录：每个连只属于一个编队（不会双重隶属），
//!   字段对模块外私有，外面只能读。
//! - 改编制只能走 [`Org::transfer`]：发令方必须是原编队和目标编队的**共同上级**
//!   （同团两营之间由团调，跨团由师调），营不能自己去别的营拿人。
//! - 定 Policy 只能走 [`Org::set_policy`]：发令方必须是下级的**直属上级**。
//! - 给连下命令必须凭指挥权 [`Co`]：只有这个连的**直属编队**能领到它的指挥权
//!   （[`Leaf::co`] 会核对编制表），[`Co`] 的字段私有，模块外造不出来；[`Leaf`] 只接受本编队的指挥权。
//!   所以任何编队都没法给不归自己直接指挥的连下命令。
//! - 每回合的命令只能经 [`Leaf`] 写进 [`Orders`]，最后由 [`Orders::into_vec`] 交给游戏。

use crate::engine::{is_combat, tpl, Axial, Order, Unit, UnitKind, World};

/// 组织度低于上限的这个比例就不再主动发起近战（只守不攻）
pub const ATTACK_ORG: f64 = 0.5;
use std::collections::HashMap;

/// 编队编号（Ai::forms 的下标）
pub type Fid = usize;

/// 编制表：每个编队的直属上级、直属的连（有序）、当前 Policy。
pub struct Org<P: Copy> {
    parent: Vec<Option<Fid>>,
    members: Vec<Vec<String>>,
    of: HashMap<String, Fid>,
    policy: Vec<P>,
    /// 被拒绝的越级操作（应当永远是 0；测试会核查）
    refused: u64,
}

impl<P: Copy> Default for Org<P> {
    fn default() -> Self {
        Org { parent: Vec::new(), members: Vec::new(), of: HashMap::new(), policy: Vec::new(), refused: 0 }
    }
}

impl<P: Copy> Org<P> {
    /// 按指挥关系建空编制：`parent[f]` 是编队 f 的直属上级，`policy[f]` 是初始 Policy
    pub fn new(parent: Vec<Option<Fid>>, policy: Vec<P>) -> Self {
        let n = parent.len();
        assert_eq!(policy.len(), n);
        Org { parent, members: vec![Vec::new(); n], of: HashMap::new(), policy, refused: 0 }
    }

    pub fn parent(&self, f: Fid) -> Option<Fid> {
        self.parent.get(f).copied().flatten()
    }

    /// 编队 f 的直属连（有序）
    pub fn members(&self, f: Fid) -> &[String] {
        self.members.get(f).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// 这个连归哪个编队直接指挥
    pub fn form_of(&self, id: &str) -> Option<Fid> {
        self.of.get(id).copied()
    }

    pub fn policy(&self, f: Fid) -> P {
        self.policy[f]
    }

    /// a 是不是 f 本身或 f 的上级（任意层）
    pub fn above_or_self(&self, a: Fid, mut f: Fid) -> bool {
        loop {
            if f == a {
                return true;
            }
            match self.parent(f) {
                Some(p) => f = p,
                None => return false,
            }
        }
    }

    /// 被拒绝的越级操作次数
    pub fn refused(&self) -> u64 {
        self.refused
    }

    /// 新兵入编（只在开局组建时用）：连还没有编制，发令方必须是目标编队本身或其上级
    pub fn enlist(&mut self, by: Fid, id: &str, to: Fid) -> bool {
        if self.of.contains_key(id) || !self.above_or_self(by, to) {
            self.refused += 1;
            return false;
        }
        self.members[to].push(id.to_string());
        self.of.insert(id.to_string(), to);
        true
    }

    /// 改编制：把连从原编队调到 `to`。发令方 `by` 必须同时是原编队和 `to` 的上级（或就是其中之一的本身，
    /// 前提是另一个在它下面）——也就是共同上级。不合规就拒绝（返回 false，并记一次越级）。
    pub fn transfer(&mut self, by: Fid, id: &str, to: Fid) -> bool {
        let Some(from) = self.form_of(id) else {
            self.refused += 1;
            return false;
        };
        if from == to {
            return true;
        }
        if !self.above_or_self(by, from) || !self.above_or_self(by, to) {
            self.refused += 1;
            return false;
        }
        self.members[from].retain(|x| x != id);
        self.members[to].push(id.to_string());
        self.of.insert(id.to_string(), to);
        true
    }

    /// 阵亡的连从编制里注销
    pub fn discharge<F: Fn(&str) -> bool>(&mut self, alive: F) {
        for m in self.members.iter_mut() {
            m.retain(|id| alive(id));
        }
        self.of.retain(|id, _| alive(id));
    }

    /// 下 Policy：只有直属上级能给下级定（编队给自己定也行：比如师定自己的姿态）
    pub fn set_policy(&mut self, by: Fid, to: Fid, p: P) -> bool {
        if by != to && self.parent(to) != Some(by) {
            self.refused += 1;
            return false;
        }
        self.policy[to] = p;
        true
    }
}

/// 一个连的指挥权：只能由它的直属编队通过 [`Leaf::co`] 领取，字段私有、模块外造不出来。
pub struct Co {
    i: usize,
    f: Fid,
}

impl Co {
    /// 这个连在 `World::units` 里的下标
    pub fn i(&self) -> usize {
        self.i
    }
}

/// 本回合的命令簿（只能经 [`Leaf`] 写入）
#[derive(Default)]
pub struct Orders {
    list: Vec<Order>,
}

impl Orders {
    /// 以编队 f 的名义下命令
    pub fn leaf(&mut self, f: Fid) -> Leaf<'_> {
        Leaf { f, out: self }
    }
    /// 以发出这张指挥权的编队的名义下命令（指挥权只能由连的直属编队领取，所以命令仍出自直属编队）
    pub fn by(&mut self, c: &Co) -> Leaf<'_> {
        Leaf { f: c.f, out: self }
    }
    pub fn into_vec(self) -> Vec<Order> {
        self.list
    }
}

/// 某个编队的发令口：只能给本编队直属的连下命令。
pub struct Leaf<'a> {
    f: Fid,
    out: &'a mut Orders,
}

impl<'a> Leaf<'a> {
    /// 领取本编队直属连 `id` 的指挥权（不归本编队直接指挥就领不到）
    pub fn co<P: Copy>(&self, org: &Org<P>, own_idx: &HashMap<&str, usize>, id: &str) -> Option<Co> {
        if org.form_of(id) != Some(self.f) {
            return None;
        }
        own_idx.get(id).map(|&i| Co { i, f: self.f })
    }

    /// 本编队所有活着的直属连的指挥权（按编制表顺序）
    pub fn cos<P: Copy>(&self, org: &Org<P>, own_idx: &HashMap<&str, usize>) -> Vec<Co> {
        org.members(self.f).iter().filter_map(|id| own_idx.get(id.as_str()).map(|&i| Co { i, f: self.f })).collect()
    }

    fn mine(&self, c: &Co) -> bool {
        // Co 只能由 co()/cos() 发出，且带着编队号：拿别的编队的指挥权来这里下令一律无效
        c.f == self.f
    }

    /// 能不能给这个连下令：溃退中的连引擎接管、运输队不受令，都不发
    fn can(&self, w: &World, c: &Co) -> bool {
        let u = &w.units[c.i];
        self.mine(c) && is_combat(u.kind) && !w.is_routing(&u.id)
    }

    /// 组织度够不够主动发起近战（不够就改为原地固守）
    fn fit(w: &World, c: &Co) -> bool {
        let u = &w.units[c.i];
        let m = tpl(u.kind).max_morale;
        m <= 0.0 || u.morale >= ATTACK_ORG * m
    }

    /// 这一步是不是走进敌占格（= 发起近战）
    fn hostile(w: &World, c: &Co, to: Axial) -> bool {
        let me = w.units[c.i].faction;
        w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && e.pos == to && is_combat(e.kind))
    }

    /// 沿路线行军（路线为空或与现有路线相同则不发）
    pub fn go(&mut self, w: &World, c: &Co, path: &[Axial]) {
        if !self.can(w, c) || path.is_empty() {
            return;
        }
        if !Self::fit(w, c) && Self::hostile(w, c, path[0]) {
            return self.hold(w, c);
        }
        let u: &Unit = &w.units[c.i];
        if u.path.as_slice() == path {
            return;
        }
        self.out.list.push(Order { unit: u.id.clone(), path: Some(path.to_vec()), ..Default::default() });
    }

    /// 原地固守（清掉行军和炮击）
    pub fn hold(&mut self, w: &World, c: &Co) {
        if !self.can(w, c) {
            return;
        }
        let u = &w.units[c.i];
        if !u.path.is_empty() || u.bombard_target.is_some() {
            self.out.list.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
        }
    }

    /// 打相邻格
    pub fn attack(&mut self, w: &World, c: &Co, target: Axial) {
        if !self.can(w, c) {
            return;
        }
        if !Self::fit(w, c) && Self::hostile(w, c, target) {
            return self.hold(w, c);
        }
        let u = &w.units[c.i];
        if u.path.len() != 1 || u.path[0] != target || u.bombard_target.is_some() {
            self.out.list.push(Order { unit: u.id.clone(), path: Some(vec![target]), ..Default::default() });
        }
    }

    /// 走一步（不比较现有路线，原样下发）
    pub fn step(&mut self, w: &World, c: &Co, to: Axial) {
        if !self.can(w, c) {
            return;
        }
        if !Self::fit(w, c) && Self::hostile(w, c, to) {
            return self.hold(w, c);
        }
        let u = &w.units[c.i];
        if u.path.len() != 1 || u.path[0] != to {
            self.out.list.push(Order { unit: u.id.clone(), path: Some(vec![to]), ..Default::default() });
        }
    }

    /// 炮击
    pub fn bombard(&mut self, w: &World, c: &Co, target: Axial) {
        if !self.can(w, c) || w.units[c.i].kind != UnitKind::Artillery {
            return;
        }
        let u = &w.units[c.i];
        self.out.list.push(Order { unit: u.id.clone(), bombard: Some(target), ..Default::default() });
    }

    /// 撤销本回合已经给这个连下过的命令（本编队改主意时用）
    pub fn cancel(&mut self, w: &World, c: &Co) {
        if !self.mine(c) {
            return;
        }
        let id = &w.units[c.i].id;
        self.out.list.retain(|o| &o.unit != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn org() -> Org<u8> {
        // 0 师 → 1 团A(→ 3 营a, 4 营b) / 2 团B(→ 5 营c)；6 预备营直属师
        Org::new(vec![None, Some(0), Some(0), Some(1), Some(1), Some(2), Some(0)], vec![0; 7])
    }

    #[test]
    fn transfer_needs_common_superior() {
        let mut o = org();
        assert!(o.enlist(0, "x", 3));
        assert!(o.enlist(0, "y", 6));
        // 营 b 不能自己去营 a 拿人；团 A 能在本团两营之间调
        assert!(!o.transfer(4, "x", 4));
        assert!(o.transfer(1, "x", 4));
        assert_eq!(o.form_of("x"), Some(4));
        // 团 A 不能把人调到团 B 的营；师能
        assert!(!o.transfer(1, "x", 5));
        assert!(o.transfer(0, "x", 5));
        // 团 B 不能去预备营拿人；师能
        assert!(!o.transfer(2, "y", 5));
        assert!(o.transfer(0, "y", 5));
        assert_eq!(o.members(5), &["x".to_string(), "y".to_string()]);
        assert_eq!(o.refused(), 3);
    }

    #[test]
    fn policy_only_from_direct_superior() {
        let mut o = org();
        assert!(o.set_policy(1, 3, 7));
        assert!(!o.set_policy(0, 3, 9));
        assert_eq!(o.policy(3), 7);
        assert!(o.set_policy(0, 0, 5));
    }

    #[test]
    fn leaf_only_commands_own_members() {
        let mut o = org();
        o.enlist(0, "x", 3);
        o.enlist(0, "y", 4);
        let own: HashMap<&str, usize> = [("x", 0usize), ("y", 1usize)].into_iter().collect();
        let mut book = Orders::default();
        let a = book.leaf(3);
        assert!(a.co(&o, &own, "x").is_some());
        assert!(a.co(&o, &own, "y").is_none());
        assert_eq!(a.cos(&o, &own).len(), 1);
    }
}
