//! 高度：海拔、上坡、陡崖、视线、低打高、随机地图。
use project571_rs::arena::fogged_world;
use project571_rs::engine::*;
use project571_rs::terrain::*;
use std::sync::Arc;

fn at(c: i32, r: i32) -> Axial {
    offset_to_axial(c, r)
}

/// 20×12 的小图，按列给海拔（档）。
fn by_col(f: impl Fn(i32) -> u8) -> Arc<Terrain> {
    Terrain::new(20, 12, (0..240).map(|i| f(i % 20)).collect())
}

fn unit(id: &str, f: Faction, kind: UnitKind, pos: Axial) -> Unit {
    let t = tpl(kind);
    Unit {
        id: id.into(), name: id.into(), faction: f, kind, pos, strength: t.max_strength, morale: t.max_morale, supply: t.max_supply,
        path: Vec::new(), bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0,
    }
}

fn world(t: Arc<Terrain>, mut units: Vec<Unit>) -> World {
    // 远处各放一个连，免得一方全灭提前结束
    units.push(unit("b-far", Faction::Blue, UnitKind::Infantry, at(0, 11)));
    units.push(unit("r-far", Faction::Red, UnitKind::Infantry, at(19, 0)));
    let mut w = World::from_units(GameMode::Ext, 20, 12, 0, 10, units, 1, 2);
    w.disable_variance = true;
    w.ai_external = true;
    w.terrain = t;
    w
}

fn get<'a>(w: &'a World, id: &str) -> &'a Unit {
    w.units.iter().find(|u| u.id == id).unwrap()
}

fn go(w: &mut World, id: &str, to: Axial) -> Vec<String> {
    let f = get(w, id).faction;
    w.apply_orders(f, &[Order { unit: id.into(), path: Some(vec![to]), ..Default::default() }])
}

/// 从 (8,5) 走到相邻的 (9,5) 要几回合。
fn ticks_to_step(kind: UnitKind, rise: u8) -> i32 {
    let mut w = world(by_col(|c| if c >= 9 { rise } else { 0 }), vec![unit("b", Faction::Blue, kind, at(8, 5))]);
    go(&mut w, "b", at(9, 5));
    for t in 1..30 {
        w.advance();
        if get(&w, "b").pos == at(9, 5) {
            return t;
        }
    }
    0
}

#[test]
fn climbing_costs_one_point_per_ten_metres_and_cliffs_stop_you() {
    assert_eq!(ticks_to_step(UnitKind::Infantry, 0), 2);
    assert_eq!(ticks_to_step(UnitKind::Infantry, 3), 3);
    assert_eq!(ticks_to_step(UnitKind::Infantry, 6), 4);
    assert_eq!(ticks_to_step(UnitKind::Infantry, 10), 6); // 16 点，每回合 3 点
    assert_eq!(ticks_to_step(UnitKind::Infantry, 11), 0);
    let t = by_col(|c| if c >= 9 { 6 } else { 0 });
    assert_eq!(t.extra_cost(at(8, 5), at(9, 5)), 6);
    assert_eq!(t.extra_cost(at(9, 5), at(8, 5)), 0, "下坡不加");
}

#[test]
fn orders_into_a_cliff_are_cut_and_routes_go_around() {
    // 第 9 列是 110 米的崖，只有第 0 行有缺口
    let h = (0..240).map(|i| if i % 20 >= 9 && i % 20 <= 10 && i / 20 != 0 { 11 } else { 0 }).collect();
    let mut w = world(Terrain::new(20, 12, h), vec![unit("b", Faction::Blue, UnitKind::Infantry, at(8, 5))]);
    let bad = go(&mut w, "b", at(9, 5));
    assert!(bad.iter().any(|s| s.contains("陡崖")), "{bad:?}");
    assert!(get(&w, "b").path.is_empty());
    let p = w.find_route(at(8, 5), Faction::Blue, at(12, 5));
    assert_eq!(p.last(), Some(&at(12, 5)));
    let mut cur = at(8, 5);
    for &s in &p {
        assert!(!w.terrain.cliff(cur, s));
        cur = s;
    }
}

#[test]
fn line_of_sight_follows_heights() {
    let ridge = by_col(|c| if c == 8 { 4 } else { 0 });
    assert!(!ridge.sees(at(5, 5), at(11, 5), 10), "平地看平地，中间隔 40 米山脊");
    assert!(ridge.sees(at(5, 5), at(8, 5), 10), "看得见山脊本身");
    let high = by_col(|c| match c { 5 => 10, 8 => 4, _ => 0 });
    assert!(high.sees(at(5, 5), at(11, 5), 10), "100 米高地越过正中间的 40 米山脊");
    let behind = by_col(|c| match c { 5 => 10, 10 => 4, _ => 0 });
    assert!(!behind.sees(at(5, 5), at(11, 5), 10), "紧贴山脊背后");
    let plateau = by_col(|c| if c <= 7 { 10 } else { 0 });
    assert!(!plateau.sees(at(3, 5), at(9, 5), 10), "站在高原里面看不到崖下");
    assert!(plateau.sees(at(7, 5), at(12, 5), 10), "站到边缘就看得见");
    let bump = by_col(|c| if c == 8 { 1 } else { 0 });
    assert!(bump.sees(at(5, 5), at(11, 5), 10), "10 米的起伏不挡");
    assert!(!bump.sees(at(5, 5), at(11, 5), 4), "夜里仍然只看 4 格");
}

#[test]
fn sight_is_mutual_and_mask_agrees() {
    let t = Terrain::hills(68, 56, 16, 7);
    for i in (0..68 * 56).step_by(37) {
        let a = at(i % 68, i / 68);
        for range in [4, 10] {
            let mask = t.seen_mask([a].into_iter(), range);
            for j in 0..68 * 56 {
                let b = at(j % 68, j / 68);
                assert_eq!(t.sees(a, b, range), t.sees(b, a, range));
                assert_eq!(t.sees(a, b, range), mask[j as usize]);
            }
        }
    }
}

#[test]
fn enemy_behind_a_ridge_is_hidden_and_cannot_be_shelled() {
    let mut w = world(by_col(|c| if c == 8 { 5 } else { 0 }), vec![unit("g", Faction::Blue, UnitKind::Artillery, at(5, 5)), unit("r", Faction::Red, UnitKind::Infantry, at(9, 5))]);
    assert!(!fogged_world(&w, Faction::Blue, 1).units.iter().any(|u| u.id == "r"));
    let shell = [Order { unit: "g".into(), bombard: Some(at(9, 5)), ..Default::default() }];
    assert!(w.apply_orders(Faction::Blue, &shell)[0].contains("看不见"));
    // 山脊上有友军看着就能打，伤害 ×0.7
    w.units.push(unit("eye", Faction::Blue, UnitKind::Artillery, at(8, 7)));
    assert!(w.apply_orders(Faction::Blue, &shell).is_empty());
}

fn melee_loss(rise: u8) -> (f64, f64) {
    let mut w = world(by_col(|c| if c >= 9 { rise } else { 0 }), vec![unit("b", Faction::Blue, UnitKind::Infantry, at(8, 5)), unit("r", Faction::Red, UnitKind::Infantry, at(9, 5))]);
    go(&mut w, "b", at(9, 5));
    w.advance();
    (100.0 - get(&w, "r").strength, 100.0 - get(&w, "b").strength)
}

#[test]
fn fighting_uphill_hurts_less() {
    let (d0, a0) = melee_loss(0);
    let (d5, a5) = melee_loss(5);
    let (d10, _) = melee_loss(10);
    assert!(d0 > 0.0);
    assert!((d5 / d0 - 0.85).abs() < 1e-9, "50 米：{}", d5 / d0);
    assert!((d10 / d0 - 0.70).abs() < 1e-9, "100 米封顶：{}", d10 / d0);
    assert!((a5 - a0).abs() < 1e-9, "往低处反击没有加成");
}

#[test]
fn no_melee_across_a_cliff_but_rifles_can_fire() {
    let (up, down) = melee_loss(11);
    let fire = 1.5 * LETHALITY_FACTOR; // 直射垫在伤害保底上
    assert!((up - fire * 0.7).abs() < 1e-9, "往崖上直射 ×0.7：{up}");
    assert!((down - fire).abs() < 1e-9, "往崖下直射：{down}");
    let (_, near) = melee_loss(10);
    assert!(near > down, "100 米还能近战");
}

#[test]
fn random_maps_are_fair_and_passable() {
    for seed in 0..200 {
        let t = Terrain::hills(68, 56, 16, seed);
        let h = t.heights();
        assert_eq!(h.len(), 68 * 56, "种子 {seed} 不该是平地图");
        let n = h.len();
        assert!((0..n).all(|i| h[i] == h[n - 1 - i]), "种子 {seed} 不对称");
        assert!((0..n).all(|i| h[i] <= HEIGHT_MAX && (i % 68 > 16 || h[i] == 0)), "种子 {seed} 部署区不平");
        assert!(*h.iter().max().unwrap() >= 6, "种子 {seed} 没有山");
    }
    assert_eq!(Terrain::hills(68, 56, 16, 5), Terrain::hills(68, 56, 16, 5));
}

#[test]
fn heights_reach_watchers_and_old_frames_stay_flat() {
    use project571_rs::arena::{ServerMsg, WatchFrame};
    use project571_rs::wire::{take_frame, ServerDecoder, ServerEncoder};
    let t = by_col(|c| if c == 8 { 5 } else { 0 });
    let (mut enc, mut dec) = (ServerEncoder::new(), ServerDecoder::new());
    let mut send = |terrain: Option<Arc<Terrain>>| {
        let mut b = enc.encode_frame(&WatchFrame { cols: 20, rows: 12, terrain, ..Default::default() });
        let size = b.len();
        match dec.decode(&take_frame(&mut b).unwrap().unwrap()).unwrap() {
            ServerMsg::Frame(f) => (f.terrain, size),
            other => panic!("{other:?}"),
        }
    };
    let (got, first) = send(Some(t.clone()));
    assert_eq!(got.as_deref(), Some(&*t));
    let (got, second) = send(Some(t.clone()));
    assert_eq!(got.as_deref(), Some(&*t), "之后的帧不重发，仍然记得");
    assert!(second + 200 < first);
}

mod vegetation {
    use super::*;
    use project571_rs::campaign::{LAND, PADDY, SCRUB, WOOD};

    fn with(cells: &[(i32, i32, u8)]) -> std::sync::Arc<Terrain> {
        let mut g = vec![LAND; 20 * 12];
        for &(c, r, v) in cells {
            g[(r * 20 + c) as usize] = v;
        }
        Terrain::build(20, 12, Vec::new(), g, None)
    }

    #[test]
    fn rough_ground_costs_more_to_enter_not_to_leave() {
        let t = with(&[(5, 5, PADDY), (6, 5, SCRUB), (7, 5, WOOD)]);
        assert_eq!(t.extra_cost(at(4, 5), at(5, 5)), 3);
        assert_eq!(t.extra_cost(at(5, 5), at(6, 5)), 1);
        assert_eq!(t.extra_cost(at(6, 5), at(7, 5)), 3);
        assert_eq!(t.extra_cost(at(7, 5), at(8, 5)), 0);
    }

    #[test]
    fn woods_give_cover_paddies_do_not() {
        let t = with(&[(5, 5, PADDY), (6, 5, SCRUB), (7, 5, WOOD)]);
        assert_eq!([4, 5, 6, 7].map(|c| t.cover(at(c, 5))), [1.0, 1.0, 0.9, 0.8]);
    }

    #[test]
    fn troops_in_woods_are_only_seen_close_up_but_see_out() {
        let t = with(&[(8, 5, WOOD), (8, 8, SCRUB), (8, 2, PADDY)]);
        for (row, near) in [(5, 4), (8, 6), (2, 10)] {
            assert!(t.sees(at(8 - near.min(8), row), at(8, row), 10));
            if near < 8 {
                assert!(!t.sees(at(8 - near - 1, row), at(8, row), 10), "第 {row} 行");
                assert!(t.sees(at(8, row), at(8 - near - 1, row), 10), "林子里往外看不受影响");
            }
            let mask = t.seen_mask([at(0, row)].into_iter(), 10);
            assert_eq!(mask[(row * 20 + 8) as usize], t.sees(at(0, row), at(8, row), 10));
        }
    }

    #[test]
    fn only_dense_woods_block_the_view_behind() {
        assert!(!with(&[(5, 5, WOOD)]).sees(at(3, 5), at(7, 5), 10));
        assert!(with(&[(5, 5, SCRUB)]).sees(at(3, 5), at(7, 5), 10));
        assert!(with(&[(5, 5, PADDY)]).sees(at(3, 5), at(7, 5), 10));
    }
}
