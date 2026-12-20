package engine

// NewSalientScenario 构建默认战役剧本：《571号作战：铁砧突出部》（14×10 战区沙盘）。
// 战场态势：
// - 红方重兵集团向西突入中央突出部（卢茨克枢纽 6,4），企图撕开蓝方中央防线；
// - 红方突出部完全依赖东侧（8,4 杜布诺枢纽 — 11,4 罗夫诺枢纽）一条东西向干线公路输血；
// - 蓝方（玩家）正面拥有步炮师依托丘陵森林顶住突出部，南北两翼各配属精锐装甲师与摩步旅，
//   最经典的打法是以南北双钳穿插 (8,4) 锁死补给走廊，完成一次教科书式的“包饺子”合围歼灭战。
func NewSalientScenario() *World {
	const cols, rows = 14, 10

	templates := map[string]DivisionTemplate{
		"blue-arm": BuildTemplate("blue-arm", "装甲突击师", "arm", []BattalionType{
			BnArmor, BnArmor, BnArmor, BnMotorized, BnMotorized,
		}),
		"blue-mot": BuildTemplate("blue-mot", "摩托化步兵旅", "mot", []BattalionType{
			BnMotorized, BnMotorized, BnMotorized, BnArtillery,
		}),
		"blue-inf": BuildTemplate("blue-inf", "主力步兵师", "inf", []BattalionType{
			BnInfantry, BnInfantry, BnInfantry, BnInfantry, BnArtillery,
		}),
		"red-shock": BuildTemplate("red-shock", "近卫突击师", "inf", []BattalionType{
			BnInfantry, BnInfantry, BnInfantry, BnArtillery, BnArtillery,
		}),
		"red-arm": BuildTemplate("red-arm", "红旗坦克旅", "arm", []BattalionType{
			BnArmor, BnArmor, BnMotorized, BnMotorized,
		}),
		"red-rifle": BuildTemplate("red-rifle", "步兵守备旅", "inf", []BattalionType{
			BnInfantry, BnInfantry, BnInfantry,
		}),
	}

	// 10 行 × 14 列地形字符图：
	// '.' 平原, '=' 干线公路, 'F' 森林, '^' 丘陵高地, '~' 河沼湿地, 'D' 枢纽城镇
	layout := [rows]string{
		"..F....F..F...", // row 0：北翼外围平原走廊
		".===..====..F.", // row 1：北线迂回公路
		"..F..F..F..^..", // row 2
		"...^..~..~....", // row 3：突出部北肩河沼与高地掩护
		"D==D==D=D==D=D", // row 4：中央主干道（西大本营 -> 前沿站 -> 卢茨克 -> 杜布诺 -> 罗夫诺 -> 东大本营）
		"...^....===...", // row 5：中央副公路
		"...F..~..~.^..", // row 6：突出部南肩河沼屏障
		"..^..F.....F..", // row 7
		".===..====....", // row 8：南线迂回开阔走廊（天然装甲突击通道）
		"....F....F....", // row 9
	}

	terrainChar := map[byte]Terrain{
		'.': TerrainPlains,
		'=': TerrainRoad,
		'F': TerrainForest,
		'^': TerrainHills,
		'~': TerrainMarsh,
		'D': TerrainDepot,
	}

	// 初始前线控制区：红方在中间 row 3..6 向西鼓出一个深达 col 5 的突出部！
	isBlueInitial := func(col, row int) bool {
		if row >= 3 && row <= 6 {
			return col <= 4
		}
		return col <= 6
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
		ScenarioTitle: "571号作战：铁砧突出部",
		ScenarioDesc:  "正面步炮军依托高地顶住敌突击集团，指挥南北两翼装甲集群穿插后方公路枢纽，切断补给完成合围歼灭。",
		Cols:          cols,
		Rows:          rows,
		TargetVP:      10,
		Tiles:         tiles,
		Templates:     templates,
	}
	w.rebuildIndex()

	// 标注关键战略枢纽城镇、胜利点与双方后方总补给源
	setHub := func(col, row int, name string, vp int, root Faction) {
		t := w.tileAt(OffsetToAxial(col, row))
		if t == nil {
			return
		}
		t.Terrain = TerrainDepot
		t.Name = name
		t.VictoryPoint = vp
		t.SupplyRoot = root
	}
	setHub(0, 4, "西线大本营", 3, FactionBlue)
	setHub(3, 4, "西线前沿站", 2, "")
	setHub(4, 1, "北翼集结镇", 1, "")
	setHub(4, 8, "南翼集结镇", 1, "")
	setHub(6, 4, "卢茨克枢纽", 2, "")
	setHub(8, 4, "杜布诺咽喉", 2, "")
	setHub(11, 4, "罗夫诺基地", 2, "")
	setHub(13, 4, "东线总司令部", 3, FactionRed)

	spawn := func(id, name string, faction Faction, tplID string, col, row, entrench int) {
		tpl := templates[tplID]
		w.Units = append(w.Units, Unit{
			ID:           id,
			Name:         name,
			Faction:      faction,
			TemplateID:   tplID,
			Pos:          OffsetToAxial(col, row),
			Strength:     tpl.MaxStrength,
			Org:          tpl.MaxOrg,
			Entrenchment: entrench,
		})
	}

	// 蓝方（西线集团军）：北翼装甲钳 + 中央铁砧步兵 + 南翼装甲钳
	spawn("b-arm-1", "第 1 装甲突击师", FactionBlue, "blue-arm", 5, 1, 0)
	spawn("b-mot-1", "第 11 摩步旅", FactionBlue, "blue-mot", 4, 1, 0)
	spawn("b-inf-1", "第 101 步兵师", FactionBlue, "blue-inf", 4, 3, 3)
	spawn("b-inf-2", "第 102 步兵师", FactionBlue, "blue-inf", 4, 4, 4)
	spawn("b-inf-3", "第 103 步兵师", FactionBlue, "blue-inf", 4, 5, 3)
	spawn("b-arm-2", "第 2 装甲突击师", FactionBlue, "blue-arm", 5, 8, 0)
	spawn("b-mot-2", "第 12 摩步旅", FactionBlue, "blue-mot", 4, 8, 0)

	// 红方（东线突出部集团）：3 个前线主力挤在突出部尖端，南北肩部守备单薄，后方留有 1 支坦克预备队
	spawn("r-shk-1", "近卫第 1 突击师", FactionRed, "red-shock", 5, 4, 2)
	spawn("r-shk-2", "近卫第 2 突击师", FactionRed, "red-shock", 5, 5, 1)
	spawn("r-arm-1", "红旗第 4 坦克旅", FactionRed, "red-arm", 6, 4, 0)
	spawn("r-rif-1", "北翼第 21 守备旅", FactionRed, "red-rifle", 7, 2, 2)
	spawn("r-rif-2", "南翼第 22 守备旅", FactionRed, "red-rifle", 7, 7, 2)
	spawn("r-arm-2", "预备第 9 坦克旅", FactionRed, "red-arm", 10, 4, 1)
	spawn("r-rif-3", "大本营警卫旅", FactionRed, "red-rifle", 12, 4, 4)

	w.RecomputeSupply()
	w.Logs = []string{
		"[T+00] 战役推演就绪：当前处于【评定暂停】阶段。点击蓝方师旅再右键（或直接点击目标格）下达进军路线，按空格键开始 1秒/回合 脉冲推进。",
	}
	return w
}
