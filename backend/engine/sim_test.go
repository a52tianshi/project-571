package engine

import "testing"

func TestScenarioInitialArmyComposition20Inf4Art(t *testing.T) {
	w := NewBattleScenario(ModePvE, AISpearhead, AIDispersed)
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
	runDefenseTrial := func(defenderStack int) float64 {
		w := NewBattleScenario(ModePvE, AIBalanced, AIBalanced)
		w.DisableVariance = true // 关闭随机浮动以精确核对防御不变性质
		artPos := OffsetToAxial(4, 4)
		defPos := OffsetToAxial(7, 4)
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
}

func TestSpearheadVsDispersedDoctrinesAndMatchVariance(t *testing.T) {
	// 验证两次独立开局的 AI vs AI 推演具有随机浮动（不会完全帧级复刻同一兵力数字）
	w1 := NewBattleScenario(ModeEvE, AISpearhead, AIDispersed)
	w2 := NewBattleScenario(ModeEvE, AISpearhead, AIDispersed)
	for step := 0; step < 8; step++ {
		w1.Step()
		w2.Step()
	}
	s1 := w1.Snapshot()
	s2 := w2.Snapshot()
	if s1.BlueStrength == s2.BlueStrength && s1.RedStrength == s2.RedStrength {
		// 极小概率巧合相等时再推进 5 步检查
		for step := 0; step < 5; step++ {
			w1.Step()
			w2.Step()
		}
		s1 = w1.Snapshot()
		s2 = w2.Snapshot()
		if s1.BlueStrength == s2.BlueStrength && s1.RedStrength == s2.RedStrength {
			t.Fatalf("expected stochastic variance across independent EvE matches, both got blue=%d red=%d", s1.BlueStrength, s1.RedStrength)
		}
	}
}
