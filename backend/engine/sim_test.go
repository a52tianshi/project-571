package engine

import "testing"

func TestAxialOffsetRoundTripAndPath(t *testing.T) {
	for r := 0; r < 10; r++ {
		for c := 0; c < 14; c++ {
			ax := OffsetToAxial(c, r)
			gotC, gotR := AxialToOffset(ax)
			if gotC != c || gotR != r {
				t.Fatalf("roundtrip (%d,%d) -> %+v -> (%d,%d)", c, r, ax, gotC, gotR)
			}
		}
	}
	w := NewSalientScenario()
	a := OffsetToAxial(2, 4)
	b := OffsetToAxial(4, 4)
	path := w.planPathForUnit(Unit{Faction: FactionBlue, Pos: a}, b, false)
	if len(path) != 2 || path[1] != b {
		t.Fatalf("expected direct path through friendly stacked hex, got %+v", path)
	}
}

func TestInfiniteStackingAndDebuff(t *testing.T) {
	if eff := StackEfficiency(1); eff != 1.0 {
		t.Fatalf("1 unit should have 1.0 efficiency, got %v", eff)
	}
	if eff := StackEfficiency(2); eff != 0.82 {
		t.Fatalf("2 stacked units should have 0.82 efficiency, got %v", eff)
	}
	if eff := StackEfficiency(10); eff != 0.20 {
		t.Fatalf("heavy stack should clamp at 0.20 floor, got %v", eff)
	}
}

func TestAnnihilationOnlyVictoryAndSmartAI(t *testing.T) {
	w := NewSalientScenario()
	// 即使把全图所有地块都涂成蓝方，只要红方还有 1 支部队存活，绝不能提前判胜！
	for i := range w.Tiles {
		w.Tiles[i].Controller = FactionBlue
	}
	st := w.Step()
	if st.Winner != "" {
		t.Fatalf("must NOT win by territory/points while red units remain alive, got winner=%s (%s)", st.Winner, st.WinReason)
	}

	// 验证远在 8 格外的红方部队也会被 AI 调度进军（不再原地罚站）
	w2 := NewSalientScenario()
	w2.Units = []Unit{
		{ID: "b-1", Name: "蓝1", Faction: FactionBlue, TemplateID: "blue-inf", Pos: OffsetToAxial(1, 4), Strength: 300, Morale: 100},
		{ID: "r-far", Name: "红远距团", Faction: FactionRed, TemplateID: "red-inf", Pos: OffsetToAxial(12, 4), Strength: 300, Morale: 100},
	}
	st2 := w2.Step()
	for _, u := range st2.Units {
		if u.ID == "r-far" && len(u.Path) == 0 {
			t.Fatalf("expected far red AI unit at (12,4) to actively path toward blue unit instead of idling")
		}
	}

	// 当红方最后 1 支部队阵亡时，才判定蓝方全歼获胜
	w2.Units = w2.Units[:1]
	w2.checkVictory()
	if w2.Winner != FactionBlue {
		t.Fatalf("expected blue victory upon total annihilation of red units, got %q", w2.Winner)
	}
}
