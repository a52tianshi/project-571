package engine

import (
	"encoding/json"
	"os"
	"testing"
)

type goldenUnit struct {
	ID       string  `json:"id"`
	Q        int     `json:"q"`
	R        int     `json:"r"`
	Strength float64 `json:"strength"`
	Path     []Axial `json:"path"`
	Bombard  *Axial  `json:"bombard"`
	MP       int     `json:"mp"`
	MR       int     `json:"mr"`
	Pen      float64 `json:"pen"`
}

type goldenCheckpoint struct {
	Tick         int          `json:"tick"`
	BlueLost     int          `json:"blue_lost"`
	RedDestroyed int          `json:"red_destroyed"`
	Winner       string       `json:"winner"`
	WinReason    string       `json:"win_reason"`
	Units        []goldenUnit `json:"units"`
	Events       []string     `json:"events"`
	Logs         []string     `json:"logs"`
}

type goldenCase struct {
	Mode        string             `json:"mode"`
	Blue        string             `json:"blue"`
	Red         string             `json:"red"`
	N           int                `json:"n"`
	S1          uint64             `json:"s1"`
	S2          uint64             `json:"s2"`
	Checkpoints []goldenCheckpoint `json:"checkpoints"`
}

// 生成跨语言一致性基准：P571_GOLDEN_OUT=path go test ./engine -run TestDumpGolden
// 为避免 arm64 上 Go 编译器把 x*y+z 融合成 FMA（Rust 不融合），请用 GOARCH=amd64 运行。
func TestDumpGolden(t *testing.T) {
	out := os.Getenv("P571_GOLDEN_OUT")
	if out == "" {
		t.Skip("set P571_GOLDEN_OUT to dump golden file")
	}
	docs := []AIDoctrine{AIBalanced, AISpearhead, AIDispersed, AIAttrition}
	type spec struct {
		blue, red AIDoctrine
		n         int
		s1, s2    uint64
		ticks     []int
	}
	var specs []spec
	for i, b := range docs {
		specs = append(specs, spec{b, docs[(i+1)%4], 100, uint64(571 + i), uint64(1000 + 7*i), []int{1, 10, 40, 120, 400}})
	}
	specs = append(specs,
		spec{AICounter, AISpearhead, 100, 99, 199, []int{1, 30, 90, 200, 400}},
		spec{AISpearhead, AICounter, 100, 98, 198, []int{1, 30, 90, 200, 400}},
		spec{AISpearhead, AIDispersed, 30, 7, 9, []int{1, 25, 100, 300}},
		spec{AIBalanced, AIAttrition, 250, 42, 4242, []int{1, 30, 90}},
	)

	var cases []goldenCase
	for _, sp := range specs {
		w := NewScaledScenarioSeeded(ModeEvE, sp.blue, sp.red, sp.n, sp.s1, sp.s2)
		gc := goldenCase{Mode: "eve", Blue: string(sp.blue), Red: string(sp.red), N: sp.n, S1: sp.s1, S2: sp.s2}
		want := make(map[int]bool)
		maxTick := 0
		for _, k := range sp.ticks {
			want[k] = true
			if k > maxTick {
				maxTick = k
			}
		}
		for tick := 1; tick <= maxTick; tick++ {
			st := w.Step()
			if !want[tick] && st.Winner == "" && os.Getenv("P571_GOLDEN_ALL") == "" {
				continue
			}
			cp := goldenCheckpoint{
				Tick: st.Tick, BlueLost: st.BlueLost, RedDestroyed: st.RedDestroyed,
				Winner: string(st.Winner), WinReason: st.WinReason,
				Logs: append([]string(nil), st.Logs...),
			}
			for _, e := range st.Events {
				cp.Events = append(cp.Events, e.Summary)
			}
			for _, u := range st.Units {
				cp.Units = append(cp.Units, goldenUnit{
					ID: u.ID, Q: u.Pos.Q, R: u.Pos.R, Strength: u.Strength,
					Path: append([]Axial{}, u.Path...), Bombard: u.BombardTarget,
					MP: u.MoveProgress, MR: u.MoveRequired, Pen: u.AttackPenalty,
				})
			}
			gc.Checkpoints = append(gc.Checkpoints, cp)
			if st.Winner != "" {
				break
			}
		}
		cases = append(cases, gc)
	}
	data, err := json.Marshal(cases)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(out, data, 0o644); err != nil {
		t.Fatal(err)
	}
}
