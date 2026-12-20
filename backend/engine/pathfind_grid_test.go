package engine

import (
	mrand "math/rand/v2"
	"testing"
)

// 零分配 A* 必须与原 FindPath 逐点给出相同路径（含同分时的取舍）。
func TestFindPathGridMatchesFindPath(t *testing.T) {
	const cols, rows = 32, 24
	rng := mrand.New(mrand.NewPCG(571, 100))
	crowd := make([]int, cols*rows)
	for i := range crowd {
		if rng.IntN(5) == 0 {
			crowd[i] = rng.IntN(4)
		}
	}
	cost := func(from, to Axial) int {
		c := HexMoveCost
		if idx := gridCell(to, cols, rows); idx >= 0 {
			c += crowd[idx] * 7
			if crowd[idx] == 3 {
				c += 24
			}
		}
		return c
	}
	exists := func(a Axial) bool { return gridCell(a, cols, rows) >= 0 }

	var scratch PathScratch
	for i := 0; i < 400; i++ {
		a := OffsetToAxial(rng.IntN(cols), rng.IntN(rows))
		b := OffsetToAxial(rng.IntN(cols), rng.IntN(rows))
		want := FindPath(a, b, exists, cost)
		got := scratch.FindPathGrid(cols, rows, a, b, cost)
		if len(want) != len(got) {
			t.Fatalf("case %d %v->%v: len want=%d got=%d", i, a, b, len(want), len(got))
		}
		for k := range want {
			if want[k] != got[k] {
				t.Fatalf("case %d %v->%v: step %d want=%v got=%v", i, a, b, k, want[k], got[k])
			}
		}
	}
}
