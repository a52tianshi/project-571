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
	a := OffsetToAxial(2, 4)
	b := OffsetToAxial(6, 4)
	if d := HexDistance(a, b); d != 4 {
		t.Fatalf("expected distance 4, got %d", d)
	}

	w := NewSalientScenario()
	path := FindPath(a, b, func(p Axial) bool { return w.tileAt(p) != nil }, func(from, to Axial) int {
		return w.moveCostInto(to)
	})
	if len(path) != 4 || path[len(path)-1] != b {
		t.Fatalf("unexpected path: %+v", path)
	}
}

func TestDivisionTemplateStats(t *testing.T) {
	motArt := BuildTemplate("mot", "摩步旅", "mot", []BattalionType{BnMotorized, BnMotorized, BnArtillery})
	if motArt.Speed != 6 {
		t.Fatalf("support artillery should not slow motorized brigade: got speed %d, want 6", motArt.Speed)
	}
	infArm := BuildTemplate("mixed", "步坦混编", "arm", []BattalionType{BnArmor, BnInfantry})
	if infArm.Speed != 3 {
		t.Fatalf("leg infantry should cap mixed division speed at 3, got %d", infArm.Speed)
	}
	if infArm.ArmorRatio != 0.5 {
		t.Fatalf("expected armor ratio 0.5, got %v", infArm.ArmorRatio)
	}
}

func TestSupplyCutoffAndEncirclementShatter(t *testing.T) {
	w := NewSalientScenario()

	// 初始时红方前线近卫第 1 突击师 (5,4) 拥有公路补给
	var front *Unit
	for i := range w.Units {
		if w.Units[i].ID == "r-shk-1" {
			front = &w.Units[i]
			break
		}
	}
	if front == nil || front.Supply <= 0 {
		t.Fatalf("expected frontline red unit to start in supply, got %+v", front)
	}

	// 将第 8 列整列涂成蓝方控制，彻底掐断突出部与东线总司令部 (13,4) 的陆路联系
	for i := range w.Tiles {
		if w.Tiles[i].Col == 8 {
			w.Tiles[i].Controller = FactionBlue
		}
	}
	w.RecomputeSupply()

	for _, u := range w.Units {
		if u.ID == "r-shk-1" && u.Supply != 0 {
			t.Fatalf("expected encircled unit r-shk-1 supply to drop to 0, got %d", u.Supply)
		}
	}

	// 将 (5,4) 周围 6 个邻格全部设为蓝方控制，使其彻底失去退路（构成死包围圈），并把守军组织度压低后发起致命一击
	targetPos := OffsetToAxial(5, 4)
	for _, nb := range targetPos.Neighbors() {
		if tile := w.tileAt(nb); tile != nil {
			tile.Controller = FactionBlue
		}
	}
	for i := range w.Units {
		if w.Units[i].ID == "r-shk-1" {
			w.Units[i].Org = 1.0
		}
	}

	if _, err := w.IssueOrder("b-inf-2", targetPos, false); err != nil {
		t.Fatalf("IssueOrder failed: %v", err)
	}
	state := w.Step()

	for _, u := range state.Units {
		if u.ID == "r-shk-1" {
			t.Fatalf("expected surrounded zero-org unit r-shk-1 to be shattered and removed")
		}
	}
	foundShatterEvent := false
	for _, ev := range state.Events {
		if ev.Shattered && ev.At == targetPos {
			foundShatterEvent = true
		}
	}
	if !foundShatterEvent {
		t.Fatalf("expected shattered combat event at %+v, got %+v", targetPos, state.Events)
	}
}

func TestMultiDirectionPincerDealsMoreDamage(t *testing.T) {
	runTrial := func(twoProng bool) float64 {
		w := NewSalientScenario()
		target := OffsetToAxial(5, 4)
		if _, err := w.IssueOrder("b-inf-2", target, false); err != nil {
			t.Fatal(err)
		}
		if twoProng {
			if _, err := w.IssueOrder("b-inf-1", target, false); err != nil {
				t.Fatal(err)
			}
		}
		state := w.Step()
		for _, u := range state.Units {
			if u.ID == "r-shk-1" {
				return u.Org
			}
		}
		return 0
	}

	singleOrg := runTrial(false)
	pincerOrg := runTrial(true)
	if pincerOrg >= singleOrg {
		t.Fatalf("two-direction pincer should reduce defender org further: single=%.2f, pincer=%.2f", singleOrg, pincerOrg)
	}
}
