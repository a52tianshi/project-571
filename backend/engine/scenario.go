package engine

import "time"

// NewSalientScenario 创建纯净六角格沙盘：《571号演习：步炮协同对决》（14×10 无地形网格）。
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
		ScenarioTitle: "571号演习：步炮协同对决",
		ScenarioDesc:  "纯净网格沙盘（无地形干扰）：前排步兵近战卡位、两翼突击营包抄夹击，后排迫击炮/山炮跨格轰击；注意同格多队会触发拥挤惩罚。",
		Cols:          cols,
		Rows:          rows,
		TargetVP:      10,
		StartedAt:     time.Now().UTC(),
		Tiles:         tiles,
		Templates:     templates,
	}
	w.rebuildIndex()

	setHub := func(col, row int, name string, vp int, hq Faction) {
		t := w.tileAt(OffsetToAxial(col, row))
		if t == nil {
			return
		}
		t.Name = name
		t.VictoryPoint = vp
		t.IsHQ = hq
	}
	setHub(0, 4, "蓝方大本营", 3, FactionBlue)
	setHub(3, 4, "西侧据点", 2, "")
	setHub(4, 1, "北翼据点", 1, "")
	setHub(4, 8, "南翼据点", 1, "")
	setHub(6, 4, "中央据点", 2, "")
	setHub(8, 4, "东侧据点", 2, "")
	setHub(11, 4, "红方前哨", 2, "")
	setHub(13, 4, "红方大本营", 3, FactionRed)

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

	spawn("b-inf-1", "第 1 步兵团", FactionBlue, "blue-inf", 4, 3)
	spawn("b-inf-2", "第 2 步兵团", FactionBlue, "blue-inf", 4, 4)
	spawn("b-inf-3", "第 3 步兵团", FactionBlue, "blue-inf", 4, 5)
	spawn("b-asl-1", "北翼突击营", FactionBlue, "blue-assault", 4, 1)
	spawn("b-asl-2", "南翼突击营", FactionBlue, "blue-assault", 4, 8)
	spawn("b-mrt-1", "第 1 迫击炮队", FactionBlue, "blue-mortar", 3, 4)
	spawn("b-art-1", "远程山炮队", FactionBlue, "blue-mtn-art", 3, 4)

	spawn("r-inf-1", "红方第 11 步兵团", FactionRed, "red-inf", 5, 4)
	spawn("r-asl-1", "红方突击营", FactionRed, "red-assault", 5, 5)
	spawn("r-mrt-1", "红方迫击炮队", FactionRed, "red-mortar", 6, 4)
	spawn("r-inf-2", "红方北翼团", FactionRed, "red-inf", 6, 2)
	spawn("r-inf-3", "红方南翼团", FactionRed, "red-inf", 6, 7)
	spawn("r-asl-2", "红方机动营", FactionRed, "red-assault", 8, 4)
	spawn("r-inf-4", "红方警卫团", FactionRed, "red-inf", 12, 4)

	w.refreshStackPenalties()
	w.Logs = []string{
		"[T+00] 沙盘就绪：仅保留核心【攻击 / 防御 / 射程 / 速度 / 兵力】与同格堆叠惩罚，无地形干扰。按空格键开始 1秒/回合 推进。",
	}
	return w
}
