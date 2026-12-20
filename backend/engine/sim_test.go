package engine

import (
	"strings"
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
	t.Logf("100v100 (200 units, %dx%d grid) average Step() latency: %v", w1.Cols, w1.Rows, avgPerTick)

	if avgPerTick > 25*time.Millisecond {
		t.Fatalf("100v100 Step() too slow: %v per tick", avgPerTick)
	}

	s1 := w1.Snapshot()
	s2 := w2.Snapshot()
	if s1.BlueStrength == s2.BlueStrength && s1.RedStrength == s2.RedStrength {
		t.Fatalf("expected stochastic variance across independent 100v100 EvE matches, both got blue=%d red=%d", s1.BlueStrength, s2.RedStrength)
	}
}

func TestScaledScenarioDeploysSymmetricallyAtEverySize(t *testing.T) {
	// 100 档必须与标准会战逐格一致。
	std := NewBattleScenario(ModeEvE, AIBalanced, AIBalanced)
	sc := NewScaledScenario(ModeEvE, AIBalanced, AIBalanced, 100)
	if std.Cols != sc.Cols || std.Rows != sc.Rows || len(std.Units) != len(sc.Units) {
		t.Fatalf("size mismatch: %dx%d/%d vs %dx%d/%d", std.Cols, std.Rows, len(std.Units), sc.Cols, sc.Rows, len(sc.Units))
	}
	if std.Cols != 46 || std.Rows != 32 {
		t.Fatalf("standard board must be 46x32, got %dx%d", std.Cols, std.Rows)
	}

	for _, n := range []int{10, 50, 100, 250, 400, 1000, 2500} {
		w := NewScaledScenario(ModeEvE, AIBalanced, AIBalanced, n)
		if w.Rows%2 != 0 {
			t.Fatalf("n=%d: rows must be even for exact point symmetry, got %d", n, w.Rows)
		}
		if len(w.Units) != 2*n {
			t.Fatalf("n=%d: want %d units, got %d", n, 2*n, len(w.Units))
		}
		seen := make(map[Axial]string, len(w.Units))
		ids := make(map[string]bool, len(w.Units))
		blue, red, art := 0, 0, 0
		for _, u := range w.Units {
			if ids[u.ID] {
				t.Fatalf("n=%d: duplicate id %s", n, u.ID)
			}
			ids[u.ID] = true
			if prev, dup := seen[u.Pos]; dup {
				t.Fatalf("n=%d: %s and %s share %v at start", n, prev, u.ID, u.Pos)
			}
			seen[u.Pos] = u.ID
			col, row := AxialToOffset(u.Pos)
			if col < 0 || col >= w.Cols || row < FlankRows || row >= w.Rows-FlankRows {
				t.Fatalf("n=%d: %s out of deployment zone (%d,%d) on %dx%d", n, u.ID, col, row, w.Cols, w.Rows)
			}
			if u.Faction == FactionBlue {
				blue++
				if col >= w.Cols/2 {
					t.Fatalf("n=%d: blue unit %s on red half", n, u.ID)
				}
			} else {
				red++
				if col < w.Cols/2 {
					t.Fatalf("n=%d: red unit %s on blue half", n, u.ID)
				}
			}
			if u.Kind == UnitArtillery {
				art++
			}
		}
		if blue != n || red != n || art != 2*(n/5) {
			t.Fatalf("n=%d: blue=%d red=%d art=%d", n, blue, red, art)
		}
		// 中心对称：每个单位绕棋盘中心旋转 180° 的格子上必有一个敌方单位。
		mirror := make(map[[2]int]Faction)
		for _, u := range w.Units {
			c, r := AxialToOffset(u.Pos)
			mirror[[2]int{c, r}] = u.Faction
		}
		for _, u := range w.Units {
			c, r := AxialToOffset(u.Pos)
			if mirror[[2]int{w.Cols - 1 - c, w.Rows - 1 - r}] != u.Faction.Enemy() {
				t.Fatalf("n=%d: unit %s has no point-symmetric enemy at (%d,%d)", n, u.ID, w.Cols-1-c, w.Rows-1-r)
			}
		}
	}
}

func TestScenarioIsCompanyLevelDivisionTitle(t *testing.T) {
	w := NewBattleScenario(ModeEvE, AIBalanced, AIBalanced)
	st := w.Snapshot()
	if st.ScenarioTitle != "571号师级会战 · 100 vs 100 步炮全歼" {
		t.Fatalf("unexpected title: %q", st.ScenarioTitle)
	}
	for _, u := range st.Units {
		if u.ID == "b-inf-001" && u.Name != "蓝步兵连 #001" {
			t.Fatalf("unexpected unit name %q", u.Name)
		}
		if u.ID == "r-art-20" && u.Name != "红炮兵连 #20" {
			t.Fatalf("unexpected unit name %q", u.Name)
		}
	}
	for n, want := range map[int]string{10: "团级", 40: "团级", 41: "师级", 100: "师级", 150: "师级", 151: "军级", 500: "军级", 501: "集团军级", 2500: "集团军级"} {
		if got := EchelonName(n); got != want {
			t.Fatalf("EchelonName(%d)=%q want %q", n, got, want)
		}
	}
}

// 步兵 2 格火力：隔一格的敌军会挨打，且开火的步兵不因此停步（行军进度照常累加）。
func TestInfantryFiresAtTwoHexesWhileAdvancing(t *testing.T) {
	w := NewBattleScenario(ModePvE, AIBalanced, AIBalanced)
	w.DisableVariance = true
	bluePos := OffsetToAxial(14, 12)
	redPos := OffsetToAxial(16, 12)
	if HexDistance(bluePos, redPos) != 2 {
		t.Fatalf("setup: distance must be 2")
	}
	w.Units = []Unit{
		{ID: "b-inf", Name: "蓝步", Faction: FactionBlue, Kind: UnitInfantry, Pos: bluePos, Strength: 100, Morale: 100},
		{ID: "r-inf", Name: "红步", Faction: FactionRed, Kind: UnitInfantry, Pos: redPos, Strength: 100, Morale: 100},
	}
	// 蓝步兵朝红步兵相邻格前进（远离南北边界，避免触发其他分支）
	if _, err := w.IssueOrder([]string{"b-inf"}, OffsetToAxial(15, 12), false); err != nil {
		t.Fatal(err)
	}
	st := w.Step()
	var red, blue *Unit
	for i := range st.Units {
		switch st.Units[i].ID {
		case "r-inf":
			red = &st.Units[i]
		case "b-inf":
			blue = &st.Units[i]
		}
	}
	if red == nil || red.Strength >= 100 {
		t.Fatalf("red infantry 2 hexes away should take fire damage, got %+v", red)
	}
	fired := false
	for _, e := range st.Events {
		if e.Kind == "ranged" && strings.Contains(e.Summary, "火力") {
			fired = true
		}
	}
	if !fired {
		t.Fatalf("expected an infantry fire event, got %+v", st.Events)
	}
	if blue == nil || blue.MoveProgress == 0 {
		t.Fatalf("firing infantry must keep advancing (move progress > 0), got %+v", blue)
	}
}

// 炮火压制只减速不钉死：被炮击的步兵本回合行军进度仍增加（速度 3→2）。
func TestArtilleryFireSuppressesButDoesNotPin(t *testing.T) {
	w := NewBattleScenario(ModePvE, AIBalanced, AIBalanced)
	w.DisableVariance = true
	artPos := OffsetToAxial(30, 16)
	infPos := OffsetToAxial(22, 16) // 距离 8：在炮兵射程内、步兵火力射程外
	w.Units = []Unit{
		{ID: "r-art", Name: "红炮", Faction: FactionRed, Kind: UnitArtillery, Pos: artPos, Strength: 60, Morale: 100},
		{ID: "b-inf", Name: "蓝步", Faction: FactionBlue, Kind: UnitInfantry, Pos: infPos, Strength: 100, Morale: 100},
	}
	if _, err := w.IssueOrder([]string{"b-inf"}, artPos, false); err != nil {
		t.Fatal(err)
	}
	st := w.Step()
	for _, u := range st.Units {
		if u.ID != "b-inf" {
			continue
		}
		if u.Strength >= 100 {
			t.Fatalf("infantry should be shelled, strength=%v", u.Strength)
		}
		if u.MoveProgress != 2 {
			t.Fatalf("suppressed infantry should gain 2 move progress (speed 3-1), got %d", u.MoveProgress)
		}
	}
}

// 一组步兵下同一命令会自动分散站位：每个目的格最多 GroupSlotCap 个连；打有敌军的格子时紧挨目标的一圈会多方向进攻。
func TestGroupOrderSpreadsInfantry(t *testing.T) {
	w := NewBattleScenario(ModePvE, AIBalanced, AIBalanced)
	var ids []string
	for _, u := range w.Units {
		if u.Faction == FactionBlue && u.Kind == UnitInfantry && len(ids) < 20 {
			ids = append(ids, u.ID)
		}
	}
	// 打红方前沿某个有敌军的格子
	var target Axial
	for _, u := range w.Units {
		if u.Faction == FactionRed && u.Kind == UnitInfantry {
			target = u.Pos
			break
		}
	}
	st, err := w.IssueOrder(ids, target, false)
	if err != nil {
		t.Fatal(err)
	}
	dest := map[Axial]int{}
	dirs := map[Axial]bool{}
	for _, u := range st.Units {
		if u.Faction != FactionBlue || u.Kind != UnitInfantry || len(u.Path) == 0 {
			continue
		}
		last := u.Path[len(u.Path)-1]
		if HexDistance(last, target) <= GroupAssaultRadius && len(u.Path) >= 1 {
			stand := u.Pos
			if len(u.Path) >= 2 {
				stand = u.Path[len(u.Path)-2]
			}
			dest[stand]++
			dirs[stand] = true
		} else {
			dest[last]++
		}
	}
	for p, n := range dest {
		if n > GroupSlotCap {
			t.Fatalf("slot %v got %d companies, cap %d", p, n, GroupSlotCap)
		}
	}
	if len(dirs) < 3 {
		t.Fatalf("expected the assault to come from several adjacent hexes, got %d", len(dirs))
	}
}

// 冲垮炮兵：满编步兵连贴脸近战一个落单的满编炮兵连，2 回合内应将其消灭。
func TestInfantryOverrunsArtilleryInTwoTicks(t *testing.T) {
	w := NewBattleScenario(ModePvE, AIBalanced, AIBalanced)
	w.DisableVariance = true
	artPos := OffsetToAxial(30, 16)
	infPos := OffsetToAxial(29, 16)
	w.Units = []Unit{
		{ID: "r-art", Name: "红炮", Faction: FactionRed, Kind: UnitArtillery, Pos: artPos, Strength: 60, Morale: 100},
		{ID: "b-inf", Name: "蓝步", Faction: FactionBlue, Kind: UnitInfantry, Pos: infPos, Strength: 100, Morale: 100},
	}
	alive := true
	for tick := 0; tick < 2 && alive; tick++ {
		if _, err := w.IssueOrder([]string{"b-inf"}, w.Units[0].Pos, false); err != nil {
			break
		}
		st := w.Step()
		alive = false
		for _, u := range st.Units {
			if u.ID == "r-art" {
				alive = true
			}
		}
	}
	if alive {
		t.Fatalf("artillery in melee contact should be overrun within 2 ticks")
	}
}
