package engine

import (
	crand "crypto/rand"
	"encoding/binary"
	"fmt"
	mrand "math/rand/v2"
	"time"
)

func randomSeedPair() (uint64, uint64) {
	var buf [16]byte
	_, _ = crand.Read(buf[:])
	s1 := binary.LittleEndian.Uint64(buf[:8])
	s2 := binary.LittleEndian.Uint64(buf[8:])
	if s1 == 0 && s2 == 0 {
		s1 = uint64(time.Now().UnixNano())
		s2 = 571
	}
	return s1, s2
}

// NewBattleScenario 创建 100 vs 100 集团军级会战沙盘（32×24 六角格，全场 200 支部队）：
// 蓝红双方各配置【80 支普通步兵 + 20 支普通炮兵】：
// - 80 支普通步兵在中央第 2..21 行排成 4 列 × 20 行纵深战线（上下留出第 0..1 行与第 22..23 行双车道包抄走廊）；
// - 20 支普通炮兵在步兵方阵后方一字排开（射程 3）。
func NewBattleScenario(mode GameMode, blueAI, redAI AIDoctrine) *World {
	if mode != ModeEvE {
		mode = ModePvE
	}
	blueAI = NormalizeDoctrine(blueAI, AISpearhead)
	redAI = NormalizeDoctrine(redAI, AIDispersed)

	const cols, rows = 32, 24
	templates := DefaultTemplates()

	tiles := make([]Tile, 0, cols*rows)
	for r := 0; r < rows; r++ {
		for c := 0; c < cols; c++ {
			ctrl := FactionRed
			if c < cols/2 {
				ctrl = FactionBlue
			}
			tiles = append(tiles, Tile{
				Pos:        OffsetToAxial(c, r),
				Col:        c,
				Row:        r,
				Controller: ctrl,
			})
		}
	}

	s1, s2 := randomSeedPair()
	w := &World{
		MatchID:       newMatchID(),
		Mode:          mode,
		BlueAI:        blueAI,
		RedAI:         redAI,
		ScenarioTitle: "571号大会战 · 100 vs 100 步炮全歼",
		ScenarioDesc:  "32×24 宏大棋盘，双方各 80 支普通步兵 + 20 支普通炮兵（共 200 支部队）。堆叠仅降攻击、防御不变；全歼对手获胜。",
		Cols:          cols,
		Rows:          rows,
		StartedAt:     time.Now().UTC(),
		Tiles:         tiles,
		Templates:     templates,
		Units:         make([]Unit, 0, 200),
		rng:           mrand.New(mrand.NewPCG(s1, s2)),
	}
	w.rebuildIndex()

	spawn := func(id, name string, faction Faction, kind UnitKind, col, row int) {
		tpl := templates[kind]
		w.Units = append(w.Units, Unit{
			ID:            id,
			Name:          name,
			Faction:       faction,
			Kind:          kind,
			Pos:           OffsetToAxial(col, row),
			Strength:      tpl.MaxStrength,
			Morale:        tpl.MaxMorale,
			AttackPenalty: 1.0,
		})
	}

	// 蓝方 100 支部队：80 支普通步兵（第 9、8、7、6 列 × 第 2..21 行） + 20 支普通炮兵（第 5 列 × 第 2..21 行）
	blueInfNo := 1
	for _, col := range []int{9, 8, 7, 6} {
		for row := 2; row <= 21; row++ {
			spawn(
				fmt.Sprintf("b-inf-%03d", blueInfNo),
				fmt.Sprintf("蓝步兵 #%03d", blueInfNo),
				FactionBlue, UnitInfantry, col, row,
			)
			blueInfNo++
		}
	}
	blueArtNo := 1
	for row := 2; row <= 21; row++ {
		spawn(
			fmt.Sprintf("b-art-%02d", blueArtNo),
			fmt.Sprintf("蓝炮兵 #%02d", blueArtNo),
			FactionBlue, UnitArtillery, 5, row,
		)
		blueArtNo++
	}

	// 红方 100 支部队：对称部署 80 支普通步兵（第 22、23、24、25 列 × 第 2..21 行） + 20 支普通炮兵（第 26 列 × 第 2..21 行）
	redInfNo := 1
	for _, col := range []int{22, 23, 24, 25} {
		for row := 2; row <= 21; row++ {
			spawn(
				fmt.Sprintf("r-inf-%03d", redInfNo),
				fmt.Sprintf("红步兵 #%03d", redInfNo),
				FactionRed, UnitInfantry, col, row,
			)
			redInfNo++
		}
	}
	redArtNo := 1
	for row := 2; row <= 21; row++ {
		spawn(
			fmt.Sprintf("r-art-%02d", redArtNo),
			fmt.Sprintf("红炮兵 #%02d", redArtNo),
			FactionRed, UnitArtillery, 26, row,
		)
		redArtNo++
	}

	w.rebuildOccupancy()
	if mode == ModeEvE {
		w.Logs = []string{
			fmt.Sprintf("[T+00] 100 vs 100 军团级推演就绪（共 200 支部队）：蓝方【%s】 vs 红方【%s】。可开启 4× 或 10× 超频观战！",
				DoctrineName(blueAI), DoctrineName(redAI)),
		}
	} else {
		w.Logs = []string{
			fmt.Sprintf("[T+00] 100 vs 100 大会战就绪：支持在空白处【按住鼠标左键拖拽框选】成片部队下令！对手红方为【%s】。",
				DoctrineName(redAI)),
		}
	}
	return w
}
