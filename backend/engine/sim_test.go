package engine

import "testing"

func TestScenarioInitialArmyComposition20Inf4Art(t *testing.T) {
	w := NewBattleScenario(ModePvE)
	st := w.Snapshot()

	blueInf, blueArt, redInf, redArt := 0, 0, 0, 0
	for _, u := range st.Units {
		switch {
		case u.Faction == FactionBlue && u.Kind == UnitInfantry:
			blueInf++
		case u.Faction == FactionBlue && u.Kind == UnitArtillery:
			blueArt++
		case u.Faction == FactionRed && u.Kind == UnitInfantry:
			redInf++
		case u.Faction == FactionRed && u.Kind == UnitArtillery:
			redArt++
		}
	}
	if blueInf != 20 || blueArt != 4 || redInf != 20 || redArt != 4 {
		t.Fatalf("expected 20 inf + 4 art per side, got blue=(%d,%d) red=(%d,%d)", blueInf, blueArt, redInf, redArt)
	}
}

func TestStackingReducesAttackOnlyNotDefense(t *testing.T) {
	// 对比：单支红方步兵被轰击 vs 3 支红方步兵同格堆叠被同一门炮轰击 —— 守方防御不变，主目标所受伤害应完全相同！
	runDefenseTrial := func(defenderStack int) float64 {
		w := NewBattleScenario(ModePvE)
		artPos := OffsetToAxial(4, 4)
		defPos := OffsetToAxial(7, 4) // 距离 3 格，在炮兵射程内
		w.Units = []Unit{
			{ID: "b-art", Name: "蓝炮", Faction: FactionBlue, Kind: UnitArtillery, Pos: artPos, Strength: 60, Morale: 100},
		}
		for k := 0; k < defenderStack; k++ {
			w.Units = append(w.Units, Unit{
				ID:       "r-def-" + string(rune('a'+k)),
				Name:     "红步",
				Faction:  FactionRed,
				Kind:     UnitInfantry,
				Pos:      defPos,
				Strength: 100,
				Morale:   100,
			})
		}
		if _, err := w.IssueOrder([]string{"b-art"}, defPos, false); err != nil {
			t.Fatal(err)
		}
		// 单独验证蓝炮轰击对守军造成伤害（红方在 3 格远处近战够不着）
		st := w.Step()
		for _, u := range st.Units {
			if u.ID == "r-def-a" {
				return 100 - u.Strength
			}
		}
		return 100
	}

	dmgSingleDef := runDefenseTrial(1)
	dmgStackedDef := runDefenseTrial(3)
	if dmgSingleDef != dmgStackedDef {
		t.Fatalf("stacking must NOT change defense: singleDefDmg=%.2f, stackedDefDmg=%.2f", dmgSingleDef, dmgStackedDef)
	}

	// 再验证进攻方堆叠时：2 门炮挤在同一格开火总伤害 < 2 门炮分站两个格子开火总伤害！
	runAttackStackTrial := func(sameHex bool) float64 {
		w := NewBattleScenario(ModePvE)
		defPos := OffsetToAxial(7, 4)
		pos1 := OffsetToAxial(4, 4)
		pos2 := OffsetToAxial(4, 4)
		if !sameHex {
			pos2 = OffsetToAxial(4, 5) // 距 (7,4) 同样在射程 3 内
		}
		w.Units = []Unit{
			{ID: "b-art-1", Name: "蓝炮1", Faction: FactionBlue, Kind: UnitArtillery, Pos: pos1, Strength: 60, Morale: 100},
			{ID: "b-art-2", Name: "蓝炮2", Faction: FactionBlue, Kind: UnitArtillery, Pos: pos2, Strength: 60, Morale: 100},
			{ID: "r-def", Name: "红步", Faction: FactionRed, Kind: UnitInfantry, Pos: defPos, Strength: 100, Morale: 100},
		}
		if _, err := w.IssueOrder([]string{"b-art-1", "b-art-2"}, defPos, false); err != nil {
			t.Fatal(err)
		}
		st := w.Step()
		for _, u := range st.Units {
			if u.ID == "r-def" {
				return 100 - u.Strength
			}
		}
		return 100
	}

	dmgStackedAtk := runAttackStackTrial(true)
	dmgSpreadAtk := runAttackStackTrial(false)
	if dmgStackedAtk >= dmgSpreadAtk {
		t.Fatalf("expected stacked attackers to suffer attack debuff: stacked=%.2f, spread=%.2f", dmgStackedAtk, dmgSpreadAtk)
	}
}

func TestAIvsAIModeCommandsBothSides(t *testing.T) {
	w := NewBattleScenario(ModeEvE)
	if _, err := w.IssueOrder([]string{"b-inf-01"}, OffsetToAxial(8, 4), false); err == nil {
		t.Fatalf("expected manual order to be rejected in AI vs AI mode")
	}
	st := w.Step()
	blueMoving, redMoving := 0, 0
	for _, u := range st.Units {
		if len(u.Path) > 0 || u.BombardTarget != nil {
			if u.Faction == FactionBlue {
				blueMoving++
			} else {
				redMoving++
			}
		}
	}
	if blueMoving == 0 || redMoving == 0 {
		t.Fatalf("expected both AI sides to issue orders in EvE mode, got blue=%d red=%d", blueMoving, redMoving)
	}
}
