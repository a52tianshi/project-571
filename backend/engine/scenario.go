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

// NewBattleScenario 创建 24 vs 24 规模会战沙盘（18×12 六角格）：
// 蓝红双方各配置【20 支普通步兵 + 4 支普通炮兵】，支持为蓝红双方分别指定不同的 AI 战术流派，且每局带有独立随机种子。
func NewBattleScenario(mode GameMode, blueAI, redAI AIDoctrine) *World {
	if mode != ModeEvE {
		mode = ModePvE
	}
	blueAI = NormalizeDoctrine(blueAI, AISpearhead)
	redAI = NormalizeDoctrine(redAI, AIDispersed)

	const cols, rows = 18, 12
	templates := DefaultTemplates()

	var tiles []Tile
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
		ScenarioTitle: "571号会战 · 24v24 步炮全歼",
		ScenarioDesc:  "双方各 20 支普通步兵 + 4 支普通炮兵。同格堆叠仅降低攻击力、防御力不变；每局含 ±10% 战场伤害浮动与可选 AI 战术流派。",
		Cols:          cols,
		Rows:          rows,
		StartedAt:     time.Now().UTC(),
		Tiles:         tiles,
		Templates:     templates,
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

	blueInfNo := 1
	for _, col := range []int{5, 4} {
		for row := 1; row <= 10; row++ {
			spawn(
				fmt.Sprintf("b-inf-%02d", blueInfNo),
				fmt.Sprintf("蓝步兵 #%02d", blueInfNo),
				FactionBlue, UnitInfantry, col, row,
			)
			blueInfNo++
		}
	}
	for idx, row := range []int{2, 4, 7, 9} {
		no := idx + 1
		spawn(
			fmt.Sprintf("b-art-%02d", no),
			fmt.Sprintf("蓝炮兵 #%02d", no),
			FactionBlue, UnitArtillery, 3, row,
		)
	}

	redInfNo := 1
	for _, col := range []int{12, 13} {
		for row := 1; row <= 10; row++ {
			spawn(
				fmt.Sprintf("r-inf-%02d", redInfNo),
				fmt.Sprintf("红步兵 #%02d", redInfNo),
				FactionRed, UnitInfantry, col, row,
			)
			redInfNo++
		}
	}
	for idx, row := range []int{2, 4, 7, 9} {
		no := idx + 1
		spawn(
			fmt.Sprintf("r-art-%02d", no),
			fmt.Sprintf("红炮兵 #%02d", no),
			FactionRed, UnitArtillery, 14, row,
		)
	}

	w.refreshStackPenalties()
	if mode == ModeEvE {
		w.Logs = []string{
			fmt.Sprintf("[T+00] AI vs AI 推演就绪：蓝方【%s】 vs 红方【%s】（带每局随机战场浮动，每次交锋走势不同）。",
				DoctrineName(blueAI), DoctrineName(redAI)),
		}
	} else {
		w.Logs = []string{
			fmt.Sprintf("[T+00] 人机对战就绪：对手红方采用【%s】流派。可在顶栏随时切换对手流派，按空格开始推进。",
				DoctrineName(redAI)),
		}
	}
	return w
}
