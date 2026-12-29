//! 营级策略小实验场：小地图上 1 营（4 步 + 1 炮）对 1 营，12 种预置策略两两循环，看胜率排名。
//! 用法：cargo run --release --no-default-features --example bn_eval
use project571_rs::engine::*;

pub const POLICIES: [&str; 18] = [
    "固守哨位", "弹性防御", "反冲击", "刺猬", "伏击", "迟滞撤退", "侦察", "渗透", "集火3方向", "屏护炮兵", "整补", "炮火协同",
    "正面强攻", "三面夹击", "钳形", "弹性进攻", "诱敌反冲击", "穿插纵深",
];

fn mk(id: &str, f: Faction, k: UnitKind, c: i32, r: i32) -> Unit {
    Unit {
        id: id.into(), name: id.into(), faction: f, kind: k, pos: offset_to_axial(c, r), strength: 100.0, morale: 100.0, supply: tpl(k).max_supply,
        path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0,
        entrench: 0, dug_ticks: 0, still: 0,
    }
}

fn setup(seed: u64) -> World {
    let mut w = World::new_scaled_seeded(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead, 10, seed, seed + 7);
    w.units.clear();
    let cb = (w.cols * 30 / 100).max(2);
    let cr = (w.cols * 70 / 100).min(w.cols - 3);
    for k in 0..4 {
        let r = (w.rows / 2 - 2 + k).clamp(1, w.rows - 2);
        w.units.push(mk(&format!("b-inf-{k}"), Faction::Blue, UnitKind::Infantry, cb, r));
        w.units.push(mk(&format!("r-inf-{k}"), Faction::Red, UnitKind::Infantry, cr, r));
    }
    w.units.push(mk("b-art-0", Faction::Blue, UnitKind::Artillery, cb - 4, w.rows / 2));
    w.units.push(mk("r-art-0", Faction::Red, UnitKind::Artillery, cr + 4, w.rows / 2));
    w.rebuild_occupancy();
    w
}

fn centroid(ps: &[Axial]) -> (i32, i32) {
    let (mut c, mut r) = (0, 0);
    for &p in ps {
        let (a, b) = axial_to_offset(p);
        c += a;
        r += b;
    }
    (c / ps.len().max(1) as i32, r / ps.len().max(1) as i32)
}

pub const TARGETS: [&str; 6] = ["最近", "炮兵优先", "弱敌", "强敌", "集群", "孤立"];
pub const MOVES: [&str; 4] = ["自由移动", "有限反击", "原地固守", "隔回合"];

fn pick_target<'a>(foes: &[&'a Unit], u: &Unit, rule: usize) -> &'a Unit {
    let nearest = |f: &&&Unit| hex_distance(f.pos, u.pos);
    match rule {
        1 => foes.iter().filter(|f| f.kind == UnitKind::Artillery).min_by_key(nearest).copied()
            .unwrap_or_else(|| foes.iter().min_by_key(nearest).copied().unwrap()),
        2 => foes.iter().min_by_key(|f| (f.strength as i64, hex_distance(f.pos, u.pos))).copied().unwrap(),
        3 => foes.iter().max_by_key(|f| (f.strength as i64, -hex_distance(f.pos, u.pos))).copied().unwrap(),
        4 => foes.iter().max_by_key(|f| {
            let n = foes.iter().filter(|g| g.pos == f.pos).count();
            (n as i64, -hex_distance(f.pos, u.pos) as i64)
        }).copied().unwrap(),
        5 => foes.iter().filter(|f| {
            !foes.iter().any(|g| g.pos != f.pos && hex_distance(g.pos, f.pos) == 1)
        }).min_by_key(nearest).copied().unwrap_or_else(|| foes.iter().min_by_key(nearest).copied().unwrap()),
        _ => foes.iter().min_by_key(nearest).copied().unwrap(),
    }
}

fn orders_for(w: &World, me: Faction, pol: usize, tgt: usize, mv: usize) -> Vec<Order> {
    let foe = me.enemy();
    let inf: Vec<&Unit> = w.units.iter().filter(|u| u.faction == me && u.kind == UnitKind::Infantry && u.strength > 0.0).collect();
    let art: Vec<&Unit> = w.units.iter().filter(|u| u.faction == me && u.kind == UnitKind::Artillery && u.strength > 0.0).collect();
    let foes: Vec<&Unit> = w.units.iter().filter(|u| u.faction == foe && u.strength > 0.0).collect();
    let mut out = vec![];
    if inf.is_empty() || foes.is_empty() {
        return out;
    }
    let (ic, ir) = centroid(&inf.iter().map(|u| u.pos).collect::<Vec<_>>());
    let dir = if axial_to_offset(inf[0].pos).0 < axial_to_offset(foes[0].pos).0 { 1 } else { -1 };
    // 炮兵统一策略：射程内挑敌堆最多的一格炮击；没有目标就退到己方步兵后 8 列
    for a in &art {
        let mut best: Option<(f64, Axial)> = None;
        for e in &foes {
            let d = hex_distance(a.pos, e.pos);
            if d < 2 || d > 10 {
                continue;
            }
            let s: f64 = foe_cell(w, e.pos).iter().map(|u| u.strength).sum();
            if best.is_none_or(|(b, _)| s > b) {
                best = Some((s, e.pos));
            }
        }
        match best {
            Some((_, tgt)) => out.push(Order { unit: a.id.clone(), bombard: Some(tgt), ..Default::default() }),
            None => {
                let (ac, ar) = axial_to_offset(a.pos);
                let post = offset_to_axial((ac - dir * 8).clamp(1, w.cols - 2), ar);
                if a.pos != post {
                    out.push(Order { unit: a.id.clone(), move_to: Some(post), ..Default::default() });
                } else {
                    out.push(Order { unit: a.id.clone(), hold: true, ..Default::default() });
                }
            }
        }
    }
    // 步兵按策略
    for (k, u) in inf.iter().enumerate() {
        let near = pick_target(&foes, u, tgt);
        let d = hex_distance(near.pos, u.pos);
        let (uc, ur) = axial_to_offset(u.pos);
        let mut target: Option<Axial> = None;
        let mut hold = false;
        match pol {
            0 => { // 固守哨位
                if d <= 1 { target = Some(near.pos); } else { hold = true; }
            }
            1 => { // 弹性防御：贴脸打，2~3 格退一格
                if d <= 1 { target = Some(near.pos); }
                else if d <= 3 { target = Some(offset_to_axial((uc - dir).clamp(1, w.cols - 2), ur)); }
                else { hold = true; }
            }
            2 => { // 反冲击
                if d <= 5 { target = Some(near.pos); } else { hold = true; }
            }
            3 => { // 刺猬：往营中心叠
                let c = offset_to_axial(ic, ir);
                if u.pos != c && d > 1 { target = Some(c); } else if d <= 1 { target = Some(near.pos); } else { hold = true; }
            }
            4 => { // 伏击：不动，进来才打
                if d <= 1 { target = Some(near.pos); } else { hold = true; }
            }
            5 => { // 迟滞撤退
                if d <= 1 { target = Some(near.pos); }
                else if d <= 6 { target = Some(offset_to_axial((uc - dir).clamp(1, w.cols - 2), ur)); }
                else { hold = true; }
            }
            6 => { // 侦察：敌近 5 就退
                if d <= 5 { target = Some(offset_to_axial((uc - dir * 2).clamp(1, w.cols - 2), ur)); } else { hold = true; }
            }
            7 => { // 渗透：沿边绕到敌后
                let (ec, _) = axial_to_offset(near.pos);
                let lane = if ur < w.rows / 2 { 2 } else { w.rows - 3 };
                if (uc - ec).abs() <= 3 { target = Some(near.pos); }
                else if ur != lane { target = Some(offset_to_axial(uc, lane)); }
                else { target = Some(offset_to_axial((ec + dir * 3).clamp(1, w.cols - 2), lane)); }
            }
            8 => { // 集火 3 方向：每连去一个不同的相邻格
                let nbs = near.pos.neighbors();
                let pick = nbs[(k * 2) % 6];
                let (pc, pr) = axial_to_offset(pick);
                target = Some(offset_to_axial(pc.clamp(1, w.cols - 2), pr.clamp(1, w.rows - 2)));
            }
            9 => { // 屏护炮兵：贴着炮站，敌近 4 就打
                if let Some(a) = art.first() {
                    if hex_distance(near.pos, a.pos) <= 4 { target = Some(near.pos); }
                    else if hex_distance(u.pos, a.pos) > 1 {
                        let (ac, ar) = axial_to_offset(a.pos);
                        target = Some(offset_to_axial(ac.clamp(1, w.cols - 2), (ar + (k as i32 - 2)).clamp(1, w.rows - 2)));
                    } else { hold = true; }
                } else { hold = true; }
            }
            10 => { // 整补：退回后方
                let post = offset_to_axial((ic - dir * 4).clamp(1, w.cols - 2), ir);
                if u.pos != post { target = Some(post); } else { hold = true; }
            }
            12 => { // 正面强攻：直接朝最近的敌人压上
                target = Some(near.pos);
            }
            13 => { // 三面夹击：三个连分别去三个不同相邻格
                let nbs = near.pos.neighbors();
                let pick = nbs[(k * 2 + 1) % 6];
                let (pc, pr) = axial_to_offset(pick);
                target = Some(offset_to_axial(pc.clamp(1, w.cols - 2), pr.clamp(1, w.rows - 2)));
            }
            14 => { // 钳形：一半走北侧、一半走南侧
                let lane = if k % 2 == 0 { (ur - 4).clamp(1, w.rows - 2) } else { (ur + 4).clamp(1, w.rows - 2) };
                if d <= 2 { target = Some(near.pos); } else { target = Some(offset_to_axial((uc + dir).clamp(1, w.cols - 2), lane)); }
            }
            15 => { // 弹性进攻：前进一步停两回合
                if w.tick % 3 == (k as i32) % 3 { target = Some(offset_to_axial((uc + dir).clamp(1, w.cols - 2), ur)); } else { hold = true; }
            }
            16 => { // 诱敌反冲击：距 2~4 退一格，贴脸打
                if d <= 1 { target = Some(near.pos); }
                else if d <= 4 { target = Some(offset_to_axial((uc - dir).clamp(1, w.cols - 2), ur)); }
                else { hold = true; }
            }
            17 => { // 穿插纵深：直奔敌后方 4 列
                let (ec, _) = axial_to_offset(near.pos);
                target = Some(offset_to_axial((ec + dir * 4).clamp(1, w.cols - 2), ur));
            }
            _ => { // 炮火协同：等炮击该格再上；简化：贴脸才打，否则向敌靠近 2 格
                if d <= 2 { target = Some(near.pos); }
                else { target = Some(offset_to_axial((uc + dir).clamp(1, w.cols - 2), ur)); }
            }
        }
        // 移动策略：有限反击 = 只有贴脸才动；原地固守 = 只打 1 格；隔回合 = 奇数回合不动
        match mv {
            1 => { if d > 1 { target = None; hold = true; } }
            2 => { if d > 1 { target = None; hold = true; } else { target = Some(near.pos); hold = false; } }
            3 => { if w.tick % 2 == 1 { target = None; hold = true; } }
            _ => {}
        }
        if let Some(t) = target {
            out.push(Order { unit: u.id.clone(), move_to: Some(t), ..Default::default() });
        } else if hold {
            out.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
        }
    }
    out
}

fn foe_cell<'a>(w: &'a World, p: Axial) -> Vec<&'a Unit> {
    w.units.iter().filter(|u| u.pos == p && u.strength > 0.0).collect()
}

/// 返回 Some(winner) 或 None（平）
fn play(a: (usize, usize, usize), b: (usize, usize, usize), seed: u64) -> Option<bool> {
    let mut w = setup(seed);
    let mut t = 0;
    while t < 400 {
        let ob = orders_for(&w, Faction::Blue, a.0, a.1, a.2);
        let or = orders_for(&w, Faction::Red, b.0, b.1, b.2);
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
        t += 1;
        let lb = w.units.iter().filter(|u| u.faction == Faction::Blue && u.strength > 0.0).count();
        let lr = w.units.iter().filter(|u| u.faction == Faction::Red && u.strength > 0.0).count();
        if lb == 0 || lr == 0 { break; }
    }
    let sb: f64 = w.units.iter().filter(|u| u.faction == Faction::Blue).map(|u| u.strength).sum();
    let sr: f64 = w.units.iter().filter(|u| u.faction == Faction::Red).map(|u| u.strength).sum();
    if sb <= 1.0 && sr <= 1.0 { return None; }
    let mid = offset_to_axial(w.cols / 2, w.rows / 2);
    let cb: f64 = w.units.iter().filter(|u| u.faction == Faction::Blue && hex_distance(u.pos, mid) <= 6).map(|u| u.strength).sum();
    let cr: f64 = w.units.iter().filter(|u| u.faction == Faction::Red && hex_distance(u.pos, mid) <= 6).map(|u| u.strength).sum();
    if (cb - cr).abs() >= 5.0 { return Some(cb > cr); }
    if (sb - sr).abs() < 5.0 { None } else { Some(sb > sr) }
}

fn eval_variants(label: &str, variants: &[(String, (usize, usize, usize))], base: (usize, usize, usize)) {
    let mut rows: Vec<(String, i32, i32, i32)> = Vec::new();
    for (name, v) in variants {
        let (mut w, mut l, mut d) = (0i32, 0i32, 0i32);
        for (seed, swap) in [(1u64, false), (2, false), (3, false), (4, false), (1, true), (2, true), (3, true), (4, true)] {
            let (ba, bt) = if swap { (*v, base) } else { (base, *v) };
            // 返回是否「蓝方赢」：解析为 v 是否赢
            let res = play(ba, bt, seed);
            let v_wins = match res { Some(t) => if swap { !t } else { t }, None => { d += 1; continue } };
            if v_wins { w += 1 } else { l += 1 }
        }
        rows.push((name.clone(), w, l, d));
    }
    rows.sort_by_key(|r| -(r.1 * 2 + r.3));
    println!("\n## {}（对手 = 固守哨位/最近/自由移动）", label);
    println!("| 策略 | 胜 | 负 | 平 | 得分率 |");
    println!("|---|---:|---:|---:|---:|");
    for (n, w, l, d) in rows {
        let tot = w + l + d;
        println!("| {} | {} | {} | {} | {:.0}% |", n, w, l, d, if tot > 0 { (w * 2 + d) as f64 * 100.0 / (2 * tot) as f64 } else { 0.0 });
    }
}

fn main() {
    let base = (0usize, 0usize, 0usize); // 固守哨位 / 最近 / 自由移动
    // A：18 种走位策略（固定 索敌=最近、移动=自由）对基准
    let mut va = Vec::new();
    for i in 0..POLICIES.len() {
        if i == 0 { continue; }
        va.push((POLICIES[i].to_string(), (i, 0, 0)));
    }
    eval_variants("A. 走位策略 18 种 对 基准（固守哨位/最近/自由移动）", &va, base);
    // B：索敌规则（固定走位=正面强攻，才看得出差别）对基准
    let base2 = (12usize, 0usize, 0usize);
    let mut vb = Vec::new();
    for t in 1..TARGETS.len() {
        vb.push((format!("索敌：{}", TARGETS[t]), (12, t, 0)));
    }
    eval_variants("B. 索敌规则（走位=正面强攻） 对 基准（正面强攻/最近/自由）", &vb, base2);
    // C：移动策略（走位=正面强攻）对基准
    let mut vc = Vec::new();
    for m in 1..MOVES.len() {
        vc.push((format!("移动：{}", MOVES[m]), (12, 0, m)));
    }
    eval_variants("C. 移动策略（走位=正面强攻） 对 基准（正面强攻/最近/自由）", &vc, base2);
}
