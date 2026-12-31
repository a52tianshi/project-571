//! docs/rules.md 末尾的「常量对照表」必须和源码一致：改了数值没改文档，这里就会失败。
use project571_rs::engine::*;
use project571_rs::terrain;

#[test]
fn rules_doc_matches_constants() {
    let doc = include_str!("../../docs/rules.md");
    let body = doc.split("<!-- consts:begin -->").nth(1).and_then(|s| s.split("<!-- consts:end -->").next()).expect("rules.md 缺少常量对照表标记");
    let actual: Vec<(&str, f64)> = vec![
        ("SECONDS_PER_TICK", SECONDS_PER_TICK as f64),
        ("BATTLE_START_HOUR", BATTLE_START_HOUR as f64),
        ("INFANTRY.max_strength", INFANTRY.max_strength),
        ("INFANTRY.attack", INFANTRY.attack),
        ("INFANTRY.defense", INFANTRY.defense),
        ("INFANTRY.range", INFANTRY.range as f64),
        ("INFANTRY.speed", INFANTRY.speed as f64),
        ("ARTILLERY.max_strength", ARTILLERY.max_strength),
        ("ARTILLERY.attack", ARTILLERY.attack),
        ("ARTILLERY.defense", ARTILLERY.defense),
        ("ARTILLERY.range", ARTILLERY.range as f64),
        ("ARTILLERY.speed", ARTILLERY.speed as f64),
        ("HEX_MOVE_COST", HEX_MOVE_COST as f64),
        ("INFANTRY_FIRE_FACTOR", INFANTRY_FIRE_FACTOR),
        ("LETHALITY_FACTOR", LETHALITY_FACTOR),
        ("HEIGHT_STEP_M", terrain::HEIGHT_STEP_M as f64),
        ("CLIMB_COST", terrain::CLIMB_COST as f64),
        ("CLIFF_STEPS", terrain::CLIFF_STEPS as f64),
        ("SIGHT_MARGIN", terrain::SIGHT_MARGIN as f64),
        ("UPHILL_PENALTY", terrain::UPHILL_PENALTY),
        ("UPHILL_PENALTY_MAX", terrain::UPHILL_PENALTY_MAX),
        ("CITY_COVER", terrain::CITY_COVER),
        ("PADDY_COST", terrain::PADDY_COST as f64),
        ("SCRUB_COST", terrain::SCRUB_COST as f64),
        ("WOOD_COST", terrain::WOOD_COST as f64),
        ("SCRUB_COVER", terrain::SCRUB_COVER),
        ("WOOD_COVER", terrain::WOOD_COVER),
        ("SCRUB_HIDE", terrain::SCRUB_HIDE as f64),
        ("WOOD_HIDE", terrain::WOOD_HIDE as f64),
        ("WOOD_TALL", terrain::WOOD_TALL as f64),
        ("VISION_RANGE", VISION_RANGE as f64),
        ("NIGHT_VISION_RANGE", NIGHT_VISION_RANGE as f64),
        ("NIGHT_START_HOUR", NIGHT_START_HOUR as f64),
        ("NIGHT_END_HOUR", NIGHT_END_HOUR as f64),
        ("SPOTTED_FIRE_FACTOR", SPOTTED_FIRE_FACTOR),
        ("ENTRENCH_MAX", ENTRENCH_MAX as f64),
        ("ENTRENCH_REDUCTION", ENTRENCH_REDUCTION),
        ("ENTRENCH_REDUCTION_FIRE", ENTRENCH_REDUCTION_FIRE),
        ("ENTRENCH_REDUCTION_ART", ENTRENCH_REDUCTION_ART),
        ("BOMBARD_DIG_LOSS", BOMBARD_DIG_LOSS as f64),
        ("SUPPRESSED_RETURN_FIRE", SUPPRESSED_RETURN_FIRE),
        ("ATTACKER_LOSS_FACTOR", ATTACKER_LOSS_FACTOR),
        ("DEPLOY_TICKS", DEPLOY_TICKS as f64),
        ("ZOC_MOVE_MULT", ZOC_MOVE_MULT as f64),
        ("DEPLOYED_ART_FACTOR", DEPLOYED_ART_FACTOR),
        ("HQ_HOLD_TICKS", HQ_HOLD_TICKS as f64),
        ("MATCH_MAX_TICKS", MATCH_MAX_TICKS as f64),
        ("DEFAULT_UNITS_PER_SIDE", DEFAULT_UNITS_PER_SIDE as f64),
        ("MAX_UNITS_PER_SIDE", MAX_UNITS_PER_SIDE as f64),
        ("INFANTRY.max_morale", INFANTRY.max_morale),
        ("ARTILLERY.max_morale", ARTILLERY.max_morale),
        ("ORG_REGAIN_FRAC", ORG_REGAIN_FRAC),
        ("ORG_ATTACK_MIN_FRAC", ORG_ATTACK_MIN_FRAC),
        ("ORG_RALLY_FRAC", ORG_RALLY_FRAC),
        ("ROUT_RETURN_FIRE", ROUT_RETURN_FIRE),
        ("ROUT_SAFE", ROUT_SAFE as f64),
        ("ROUT_SEARCH", ROUT_SEARCH as f64),
        ("CAVALRY.speed", CAVALRY.speed as f64),
        ("CAVALRY.max_supply", CAVALRY.max_supply),
        ("TRANSPORT.speed", TRANSPORT.speed as f64),
        ("TRANSPORT.defense", TRANSPORT.defense),
        ("TRANSPORT.max_supply", TRANSPORT.max_supply),
        ("INFANTRY.max_supply", INFANTRY.max_supply),
        ("ARTILLERY.max_supply", ARTILLERY.max_supply),
        ("SUPPLY_FULL_ATTACK", SUPPLY_FULL_ATTACK),
        ("SUPPLY_MIN_ATTACK", SUPPLY_MIN_ATTACK),
        ("TRANSPORT_FLEE_RANGE", TRANSPORT_FLEE_RANGE as f64),
        ("TRANSPORT_MIN_NEED", TRANSPORT_MIN_NEED),
        ("TRANSPORT_PERCENT", TRANSPORT_PERCENT as f64),
        ("SUPPLY_SCOUT_RANGE", SUPPLY_SCOUT_RANGE as f64),
    ];
    let mut seen = 0;
    for line in body.lines() {
        let cells: Vec<&str> = line.split('|').map(|c| c.trim()).collect();
        if cells.len() < 4 || !cells[1].starts_with('`') {
            continue;
        }
        let name = cells[1].trim_matches('`');
        let v: f64 = cells[2].parse().unwrap_or_else(|_| panic!("{name} 的值不是数字：{}", cells[2]));
        let (_, a) = actual.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("表里的 {name} 测试里没有对应常量"));
        assert!((v - a).abs() < 1e-9, "docs/rules.md 写 {name} = {v}，源码是 {a}");
        seen += 1;
    }
    assert_eq!(seen, actual.len(), "常量对照表应列出全部 {} 项", actual.len());
    // 战场时钟
    assert_eq!(battle_clock(199), "第1天 18:26");
    assert_eq!(battle_elapsed(199), "12小时26分");
    // 堆叠效率表
    assert_eq!(stack_attack_efficiency(5), 0.28);
    assert_eq!(stack_attack_efficiency(6), 0.20);
    // 大本营位置（默认规模）
    let w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1, 2);
    assert_eq!((w.cols, w.rows), (68, 56));
    assert_eq!(axial_to_offset(headquarters(w.cols, w.rows, Faction::Blue)), (6, 28));
    assert_eq!(axial_to_offset(headquarters(w.cols, w.rows, Faction::Red)), (61, 27));
}

/// 单局上限 = 战场时间 7 天；各入口的默认值都用同一个常量
#[test]
fn match_limit_is_seven_days_everywhere() {
    assert_eq!(MATCH_MAX_TICKS * SECONDS_PER_TICK, 7 * 24 * 3600);
    assert_eq!(project571_rs::arena::MatchConfig::default().max_ticks, MATCH_MAX_TICKS);
    assert_eq!(project571_rs::server::ServerConfig::default().max_ticks, MATCH_MAX_TICKS);
}

/// 默认开局的部署位置和文档写的一样（规则总览第 9 节、兵种与开局第 2 节）
#[test]
fn default_deployment_matches_docs() {
    let w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1, 2);
    let span = |f: Faction, k: UnitKind| {
        let p: Vec<(i32, i32)> = w.units.iter().filter(|u| u.faction == f && u.kind == k).map(|u| axial_to_offset(u.pos)).collect();
        let (c, r): (Vec<i32>, Vec<i32>) = p.iter().copied().unzip();
        (p.len(), *c.iter().min().unwrap(), *c.iter().max().unwrap(), *r.iter().min().unwrap(), *r.iter().max().unwrap())
    };
    assert_eq!(span(Faction::Blue, UnitKind::Infantry), (80, 13, 16, 18, 37));
    assert_eq!(span(Faction::Red, UnitKind::Infantry), (80, 51, 54, 18, 37));
    assert_eq!(span(Faction::Blue, UnitKind::Artillery), (20, 12, 12, 18, 37));
    assert_eq!(span(Faction::Red, UnitKind::Artillery), (20, 55, 55, 18, 37));
    assert_eq!(span(Faction::Blue, UnitKind::Cavalry).0, 4);
    assert_eq!(span(Faction::Blue, UnitKind::Transport).0, 15);
    for (doc, words) in [
        (include_str!("../../docs/rules.md"), ["前沿之间空 34 列", "南北各留 18 行", "(6,28)", "(61,27)"]),
        (include_str!("../../docs/units-and-templates.md"), ["第 13 ~ 16 列", "第 51 ~ 54 列", "(6, 28)", "(61, 27)"]),
    ] {
        for x in words {
            assert!(doc.contains(x), "文档里找不到「{x}」");
        }
    }
}

/// 规则总览第 10 节列全了自带 AI
#[test]
fn every_builtin_ai_is_listed() {
    let doc = include_str!("../../docs/rules.md");
    for (id, _) in project571_rs::arena::all_builtin_ais() {
        assert!(doc.contains(&format!("| `{id}` |")), "规则总览缺 {id}");
    }
}

/// 规则总览第 12 节的战役兵力、时刻、倍数和数据一致
#[test]
fn campaign_section_matches_data() {
    let doc = include_str!("../../docs/rules.md");
    let c = project571_rs::campaign::by_id("wenzhou1941").unwrap();
    let n = |f: Faction, k: UnitKind| c.groups.iter().filter(|g| g.faction == f && g.kind == k).map(|g| g.n).sum::<usize>();
    assert_eq!((n(Faction::Blue, UnitKind::Infantry), n(Faction::Blue, UnitKind::Artillery), n(Faction::Blue, UnitKind::Transport)), (16, 2, 3));
    assert_eq!((n(Faction::Red, UnitKind::Infantry), n(Faction::Red, UnitKind::Transport)), (53, 2));
    assert!(doc.contains(&format!("伤害 ×{:.1}", c.attack[1])) && doc.contains(&format!("第 {} 回合", c.deadline)));
    assert_eq!((c.clock(c.start_tick).as_str(), c.clock(c.deadline).as_str()), ("4月19日 03:00", "4月20日 13:00"));
}

/// 三个战役的倍数、期限回合都和规则总览对得上
#[test]
fn every_campaign_is_documented() {
    let doc = include_str!("../../docs/rules.md");
    let big = project571_rs::campaign::by_id("menglianggu").unwrap();
    assert!(doc.contains(&format!("第 {} 回合", big.deadline)) && doc.contains(&format!("国军伤害 ×{:.1}，解放军伤害 ×{:.1}", big.attack[0], big.attack[1])), "孟良崮 {}", big.deadline);
    for c in project571_rs::campaign::ALL {
        let at = doc.find(&format!("（`{}`）", c.id)).unwrap_or_else(|| panic!("规则总览缺 {}", c.id));
        let part = doc[at..].split("\n### ").next().unwrap();
        assert!(part.contains(&format!("日军伤害 ×{:.1}，国军伤害 ×{:.1}", c.attack[0], c.attack[1])), "{} 倍数", c.id);
        assert!(part.contains(&format!("第 {} 回合", c.deadline)), "{} 期限 {}", c.id, c.deadline);
    }
}
