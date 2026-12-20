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
	path := w.planPathForUnit(Unit{Faction: FactionBlue, Pos: a}, b)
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

func TestRangedBombardmentAndMoraleInactive(t *testing.T) {
	w := NewSalientScenario()
	for i := range w.Units {
		if w.Units[i].ID == "b-art-1" {
			w.Units[i].Pos = OffsetToAxial(2, 4)
		}
	}

	redTarget := OffsetToAxial(5, 4)
	if _, err := w.IssueOrder([]string{"b-art-1"}, redTarget, false); err != nil {
		t.Fatalf("IssueOrder ranged failed: %v", err)
	}

	var beforeRedStr, beforeArtStr, beforeRedMorale float64
	for _, u := range w.Units {
		if u.ID == "r-inf-1" {
			beforeRedStr = u.Strength
			beforeRedMorale = u.Morale
		}
		if u.ID == "b-art-1" {
			beforeArtStr = u.Strength
		}
	}

	st := w.Step()

	var afterRedStr, afterArtStr, afterRedMorale float64
	for _, u := range st.Units {
		if u.ID == "r-inf-1" {
			afterRedStr = u.Strength
			afterRedMorale = u.Morale
		}
		if u.ID == "b-art-1" {
			afterArtStr = u.Strength
		}
	}

	if afterRedStr >= beforeRedStr {
		t.Fatalf("expected ranged bombardment to reduce red strength: before=%.1f after=%.1f", beforeRedStr, afterRedStr)
	}
	if afterArtStr != beforeArtStr {
		t.Fatalf("expected 3-hex ranged artillery to take zero melee counterattack: before=%.1f after=%.1f", beforeArtStr, afterArtStr)
	}
	if afterRedMorale != beforeRedMorale {
		t.Fatalf("morale must remain inactive in this version: before=%.1f after=%.1f", beforeRedMorale, afterRedMorale)
	}
}
