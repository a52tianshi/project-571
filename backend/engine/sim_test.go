package engine

import (
	"testing"
	"time"
)

func TestScenarioInitialArmyComposition100vs100(t *testing.T) {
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
	if blueInf != 80 || blueArt != 20 || redInf != 80 || redArt != 20 {
		t.Fatalf("expected 80 inf + 20 art (100) per side, got blue=(%d,%d) red=(%d,%d)", blueInf, blueArt, redInf, redArt)
	}
}

func TestStackingReducesAttackOnlyNotDefense(t *testing.T) {
	runDefenseTrial := func(defenderStack int) float64 {
		w := NewBattleScenario(ModePvE, AIBalanced, AIBalanced)
		w.DisableVariance = true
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

func Test100vs100PerformanceAndVariance(t *testing.T) {
	w1 := NewBattleScenario(ModeEvE, AISpearhead, AIDispersed)
	w2 := NewBattleScenario(ModeEvE, AISpearhead, AIDispersed)

	start := time.Now()
	const steps = 25
	for step := 0; step < steps; step++ {
		w1.Step()
		w2.Step()
	}
	elapsed := time.Since(start)
	avgPerTick := elapsed / (steps * 2)
	t.Logf("100v100 (200 units on 32x24 grid) average Step() latency: %v", avgPerTick)

	if avgPerTick > 25*time.Millisecond {
		t.Fatalf("100v100 Step() too slow: %v per tick", avgPerTick)
	}

	s1 := w1.Snapshot()
	s2 := w2.Snapshot()
	if s1.BlueStrength == s2.BlueStrength && s1.RedStrength == s2.RedStrength {
		t.Fatalf("expected stochastic variance across independent 100v100 EvE matches, both got blue=%d red=%d", s1.BlueStrength, s2.RedStrength)
	}
}
