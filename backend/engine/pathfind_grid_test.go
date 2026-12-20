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

// 基于占位计数表的快速 A* 必须与原 FindPath 逐点给出相同路径。
func TestFindPathCellsMatchesFindPath(t *testing.T) {
	const cols, rows = 32, 24
	rng := mrand.New(mrand.NewPCG(571, 101))
	enemy := make([]int, cols*rows)
	own := make([]int, cols*rows)
	for i := range enemy {
		if rng.IntN(6) == 0 {
			enemy[i] = 1 + rng.IntN(3)
		}
		if rng.IntN(4) == 0 {
			own[i] = rng.IntN(5)
		}
	}
	exists := func(a Axial) bool { return gridCell(a, cols, rows) >= 0 }
	var scratch PathScratch
	for _, crowd := range []int{0, 4, 14} {
		for i := 0; i < 300; i++ {
			a := OffsetToAxial(rng.IntN(cols), rng.IntN(rows))
			b := OffsetToAxial(rng.IntN(cols), rng.IntN(rows))
			want := FindPath(a, b, exists, func(from, to Axial) int {
				c := HexMoveCost
				idx := gridCell(to, cols, rows)
				if to != b && enemy[idx] > 0 {
					c += 24
				}
				if crowd > 0 && to != b {
					c += own[idx] * crowd
				}
				return c
			})
			got := scratch.FindPathCells(cols, rows, a, b, enemy, own, crowd, 0)
			if len(want) != len(got) {
				t.Fatalf("crowd=%d %v->%v: len want=%d got=%d", crowd, a, b, len(want), len(got))
			}
			for k := range want {
				if want[k] != got[k] {
					t.Fatalf("crowd=%d %v->%v step %d: want=%v got=%v", crowd, a, b, k, want[k], got[k])
				}
			}
		}
	}
}
