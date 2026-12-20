package engine

import "time"

// NewSalientScenario 创建纯净歼灭战沙盘：《571号演习：全歼会战》（14×10 无地形、无据点）。
func NewSalientScenario() *World {
	const cols, rows = 14, 10

	templates := map[string]DivisionTemplate{
		"blue-inf": BuildTemplate("blue-inf", "主力步兵团", "inf", []BattalionType{
			BnRifle, BnRifle, BnRifle,
		}),
		"blue-assault": BuildTemplate("blue-assault", "突击步兵营", "assault", []BattalionType{
			BnAssault, BnAssault, BnRifle,
		}),
		"blue-mortar": BuildTemplate("blue-mortar", "迫击炮支队", "art", []BattalionType{
			BnMortar, BnMortar,
		}),
		"blue-mtn-art": BuildTemplate("blue-mtn-art", "远程山炮队", "art", []BattalionType{
			BnHeavyArt, BnHeavyArt,
		}),
		"red-inf": BuildTemplate("red-inf", "红方步兵团", "inf", []BattalionType{
			BnRifle, BnRifle, BnRifle,
		}),
		"red-assault": BuildTemplate("red-assault", "红方突击营", "assault", []BattalionType{
			BnAssault, BnAssault, BnRifle,
		}),
		"red-mortar": BuildTemplate("red-mortar", "红方迫击炮队", "art", []BattalionType{
			BnMortar, BnMortar,
		}),
	}

	isBlueInitial := func(col, row int) bool {
		if row >= 3 && row <= 6 {
			return col <= 4
		}
		return col <= 5
	}

	var tiles []Tile
	for r := 0; r < rows; r++ {
		for c := 0; c < cols; c++ {
			ctrl := FactionRed
			if isBlueInitial(c, r) {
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

	w := &World{
		MatchID:       newMatchID(),
		ScenarioTitle: "571号演习：步炮全歼会战",
		ScenarioDesc:  "唯一目标：全歼敌方全部有生力量（无据点抢分）。展开阵线避免堆叠惩罚，利用多路夹击与后排火炮歼敌。",
		Cols:          cols,
		Rows:          rows,
		StartedAt:     time.Now().UTC(),
		Tiles:         tiles,
		Templates:     templates,
	}
	w.rebuildIndex()

	spawn := func(id, name string, faction Faction, tplID string, col, row int) {
		tpl := templates[tplID]
		w.Units = append(w.Units, Unit{
			ID:           id,
			Name:         name,
			Faction:      faction,
			TemplateID:   tplID,
			Pos:          OffsetToAxial(col, row),
			Strength:     tpl.MaxStrength,
			Morale:       tpl.MaxMorale,
			StackPenalty: 1.0,
		})
	}

	// 蓝方 7 支部队
	spawn("b-inf-1", "第 1 步兵团", FactionBlue, "blue-inf", 4, 3)
	spawn("b-inf-2", "第 2 步兵团", FactionBlue, "blue-inf", 4, 4)
	spawn("b-inf-3", "第 3 步兵团", FactionBlue, "blue-inf", 4, 5)
	spawn("b-asl-1", "北翼突击营", FactionBlue, "blue-assault", 4, 1)
	spawn("b-asl-2", "南翼突击营", FactionBlue, "blue-assault", 4, 8)
	spawn("b-mrt-1", "第 1 迫击炮队", FactionBlue, "blue-mortar", 3, 4)
	spawn("b-art-1", "远程山炮队", FactionBlue, "blue-mtn-art", 3, 4)

	// 红方 7 支部队
	spawn("r-inf-1", "红方第 11 步兵团", FactionRed, "red-inf", 6, 3)
	spawn("r-inf-2", "红方第 12 步兵团", FactionRed, "red-inf", 6, 4)
	spawn("r-asl-1", "红方中央突击营", FactionRed, "red-assault", 6, 5)
	spawn("r-mrt-1", "红方第 1 迫击炮队", FactionRed, "red-mortar", 7, 4)
	spawn("r-mrt-2", "红方第 2 迫击炮队", FactionRed, "red-mortar", 8, 5)
	spawn("r-asl-2", "红方北翼突击营", FactionRed, "red-assault", 7, 1)
	spawn("r-inf-3", "红方南翼步兵团", FactionRed, "red-inf", 7, 8)

	w.refreshStackPenalties()
	w.Logs = []string{
		"[T+00] 歼灭战就绪：已移除所有据点，全歼敌军全部部队即获胜！红方战术 AI 已启用集火、反堆叠散开包抄与火炮拉扯。",
	}
	return w
}
