package engine

import "time"

// NewSalientScenario 创建纯内存战役沙盘：《571号演习：铁脊高地步炮协同战》（14×10 六角格）。
// 当前版本兵种全部为纯步兵编制（Hardness=0，仅软攻生效；保留士气条但暂不生效；无 BFS 补给线）：
// - 前排：主力步兵团（射程1，高防抗线）、突击步兵营（射程1，高速高突破侧翼包抄）；
// - 后排：重迫击炮支队（射程2，跨格轰击）、步兵山炮队（射程3，远距火力压制）；
// - 允许同格无限堆叠行军与集结，但同格多队交战会承受 -18%/队 拥挤惩罚，展开成扇形阵线 + 后排隔空炮击是制胜关键。
func NewSalientScenario() *World {
	const cols, rows = 14, 10

	templates := map[string]DivisionTemplate{
		"blue-inf": BuildTemplate("blue-inf", "主力步兵团", "inf", []BattalionType{
			BnRifle, BnRifle, BnRifle,
		}),
		"blue-assault": BuildTemplate("blue-assault", "突击步兵营", "assault", []BattalionType{
			BnAssault, BnAssault, BnRifle,
		}),
		"blue-mortar": BuildTemplate("blue-mortar", "重迫击炮支队", "art", []BattalionType{
			BnMortar, BnMortar,
		}),
		"blue-mtn-art": BuildTemplate("blue-mtn-art", "步兵山炮队", "art", []BattalionType{
			BnHeavyArt, BnHeavyArt,
		}),
		"red-inf": BuildTemplate("red-inf", "红方步兵团", "inf", []BattalionType{
			BnRifle, BnRifle, BnRifle,
		}),
		"red-assault": BuildTemplate("red-assault", "红方近卫突击营", "assault", []BattalionType{
			BnAssault, BnAssault, BnRifle,
		}),
		"red-mortar": BuildTemplate("red-mortar", "红方迫击炮队", "art", []BattalionType{
			BnMortar, BnMortar,
		}),
	}

	layout := [rows]string{
		"..F....F..F...",
		".===..====..F.",
		"..F..^..F..^..",
		"...^..~..~....",
		"D==D==D=D==D=D",
		"...^....===...",
		"...F..~..~.^..",
		"..^..F.....F..",
		".===..====....",
		"....F....F....",
	}

	terrainChar := map[byte]Terrain{
		'.': TerrainPlains,
		'=': TerrainRoad,
		'F': TerrainForest,
		'^': TerrainHills,
		'~': TerrainMarsh,
		'D': TerrainDepot,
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
			pos := OffsetToAxial(c, r)
			ter := terrainChar[layout[r][c]]
			ctrl := FactionRed
			if isBlueInitial(c, r) {
				ctrl = FactionBlue
			}
			tiles = append(tiles, Tile{
				Pos:        pos,
				Col:        c,
				Row:        r,
				Terrain:    ter,
				Controller: ctrl,
			})
		}
	}

	w := &World{
		MatchID:       newMatchID(),
		ScenarioTitle: "571号演习：铁脊高地步炮协同",
		ScenarioDesc:  "纯步兵步炮协同沙盘：前排步兵团卡位抗线、突击营分路包抄（避免同格过度堆叠受罚），后排迫击炮与山炮在 2–3 格外跨格轰击歼敌。",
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
		t.Terrain = TerrainDepot
		t.Name = name
		t.VictoryPoint = vp
		t.IsHQ = hq
	}
	setHub(0, 4, "蓝方大本营", 3, FactionBlue)
	setHub(3, 4, "西侧前沿镇", 2, "")
	setHub(4, 1, "北翼哨所", 1, "")
	setHub(4, 8, "南翼哨所", 1, "")
	setHub(6, 4, "中央铁脊镇", 2, "")
	setHub(8, 4, "东坡十字街", 2, "")
	setHub(11, 4, "红方预备营地", 2, "")
	setHub(13, 4, "红方总指挥部", 3, FactionRed)

	spawn := func(id, name string, faction Faction, tplID string, col, row, entrench int) {
		tpl := templates[tplID]
		w.Units = append(w.Units, Unit{
			ID:           id,
			Name:         name,
			Faction:      faction,
			TemplateID:   tplID,
			Pos:          OffsetToAxial(col, row),
			Strength:     tpl.MaxStrength,
			Morale:       tpl.MaxMorale,
			Entrenchment: entrench,
			StackPenalty: 1.0,
		})
	}

	// 蓝方：前排抗线步兵团 + 两翼突击步兵营（其中 3,4 前沿镇故意初始堆叠 2 队供玩家体验堆叠展开）+ 后排迫击炮与山炮远程支援
	spawn("b-inf-1", "第 1 步兵团", FactionBlue, "blue-inf", 4, 3, 2)
	spawn("b-inf-2", "第 2 步兵团", FactionBlue, "blue-inf", 4, 4, 3)
	spawn("b-inf-3", "第 3 步兵团", FactionBlue, "blue-inf", 4, 5, 2)
	spawn("b-asl-1", "北翼第 1 突击营", FactionBlue, "blue-assault", 4, 1, 0)
	spawn("b-asl-2", "南翼第 2 突击营", FactionBlue, "blue-assault", 4, 8, 0)
	spawn("b-mrt-1", "第 1 重迫击炮队", FactionBlue, "blue-mortar", 3, 4, 1)
	spawn("b-art-1", "独立山炮火力队", FactionBlue, "blue-mtn-art", 3, 4, 1) // 与迫击炮同驻 (3,4) 枢纽，可展开避免 -18% 堆叠惩罚

	// 红方
	spawn("r-inf-1", "红方第 11 步兵团", FactionRed, "red-inf", 5, 4, 2)
	spawn("r-asl-1", "红方近卫突击营", FactionRed, "red-assault", 5, 5, 1)
	spawn("r-mrt-1", "红方第 1 迫击炮队", FactionRed, "red-mortar", 6, 4, 1)
	spawn("r-inf-2", "红方北翼守备团", FactionRed, "red-inf", 6, 2, 2)
	spawn("r-inf-3", "红方南翼守备团", FactionRed, "red-inf", 6, 7, 2)
	spawn("r-asl-2", "红方东坡机动营", FactionRed, "red-assault", 8, 4, 1)
	spawn("r-inf-4", "红方总指挥部警卫团", FactionRed, "red-inf", 12, 4, 4)

	w.refreshStackPenalties()
	w.Logs = []string{
		"[T+00] 演习就绪（纯内存沙盘）：当前为纯步兵步炮协同阶段（近战 1 格 + 迫击炮 2 格 / 山炮 3 格跨格轰击；同格无限堆叠但多队叠加 -18%/队 拥挤惩罚；士气条暂不触发溃退）。",
	}
	return w
}
