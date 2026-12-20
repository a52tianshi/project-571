package engine

import (
	"fmt"
	"time"
)

// NewBattleScenario 创建 24 vs 24 规模会战沙盘（18×12 六角格）：
// 蓝红双方各配置【20 支普通步兵 + 4 支普通炮兵】：
// - 20 支普通步兵排成前后两列规整战线（各 10 排，上下留出第 0 行与第 11 行侧翼包抄通道）；
// - 4 支普通炮兵部署在战线后方（射程 3，可直接越过己方双排步兵轰击接敌阵线）。
func NewBattleScenario(mode GameMode) *World {
	if mode != ModeEvE {
		mode = ModePvE
	}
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

	modeTitle := "人机对战 (PvE)"
	if mode == ModeEvE {
		modeTitle = "AI 自动推演 (AI vs AI)"
	}

	w := &World{
		MatchID:       newMatchID(),
		Mode:          mode,
		ScenarioTitle: fmt.Sprintf("571号会战 · 24v24 步炮全歼 (%s)", modeTitle),
		ScenarioDesc:  "双方各 20 支普通步兵 + 4 支普通炮兵。同格堆叠仅降低攻击力、防御力不变；全歼对手全部部队即获胜。",
		Cols:          cols,
		Rows:          rows,
		StartedAt:     time.Now().UTC(),
		Tiles:         tiles,
		Templates:     templates,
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

	// 蓝方：20 支普通步兵（第 5 列前排 10 支，第 4 列二线 10 支） + 4 支普通炮兵（第 3 列后排）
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

	// 红方：对称部署 20 支普通步兵（第 12 列前排 10 支，第 13 列二线 10 支） + 4 支普通炮兵（第 14 列后排）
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
			"[T+00] AI vs AI 观战沙盘就绪（双方各 20 步兵 + 4 炮兵）：按空格键或点顶栏倍率即可观看双边战术 AI 全歼会战。",
		}
	} else {
		w.Logs = []string{
			"[T+00] 人机对战就绪（双方各 20 步兵 + 4 炮兵）：支持 Shift 多选或一键全选步兵/炮兵下令，按空格键开始 1秒/回合 推进。",
		}
	}
	return w
}
