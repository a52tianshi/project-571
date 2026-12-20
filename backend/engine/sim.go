package engine

import (
	"fmt"
	"math"
	"sort"
	"sync"
)

// World 封装战役状态与确定性脉冲推演器。
type World struct {
	mu            sync.Mutex
	ScenarioTitle string
	ScenarioDesc  string
	Cols          int
	Rows          int
	Tick          int
	Winner        Faction
	WinReason     string
	TargetVP      int
	Tiles         []Tile
	tileIndex     map[Axial]int
	Templates     map[string]DivisionTemplate
	Units         []Unit
	Events        []CombatEvent
	Logs          []string
}

func (w *World) rebuildIndex() {
	w.tileIndex = make(map[Axial]int, len(w.Tiles))
	for i := range w.Tiles {
		w.tileIndex[w.Tiles[i].Pos] = i
	}
}

func (w *World) tileAt(pos Axial) *Tile {
	idx, ok := w.tileIndex[pos]
	if !ok {
		return nil
	}
	return &w.Tiles[idx]
}

func (w *World) unitAt(pos Axial, faction Faction) *Unit {
	for i := range w.Units {
		if w.Units[i].Pos == pos && (faction == "" || w.Units[i].Faction == faction) {
			return &w.Units[i]
		}
	}
	return nil
}

func (w *World) anyUnitAt(pos Axial) *Unit {
	for i := range w.Units {
		if w.Units[i].Pos == pos {
			return &w.Units[i]
		}
	}
	return nil
}

func (w *World) addLog(msg string) {
	entry := fmt.Sprintf("[T+%02d] %s", w.Tick, msg)
	w.Logs = append([]string{entry}, w.Logs...)
	if len(w.Logs) > 40 {
		w.Logs = w.Logs[:40]
	}
}

// Snapshot 返回线程安全的当前战局快照（供前端渲染）。
func (w *World) Snapshot() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.snapshotLocked()
}

func (w *World) snapshotLocked() GameState {
	tiles := make([]Tile, len(w.Tiles))
	copy(tiles, w.Tiles)

	templates := make(map[string]DivisionTemplate, len(w.Templates))
	for k, v := range w.Templates {
		cp := v
		cp.Battalions = append([]BattalionType(nil), v.Battalions...)
		templates[k] = cp
	}

	units := make([]Unit, len(w.Units))
	for i, u := range w.Units {
		cp := u
		cp.Path = append([]Axial(nil), u.Path...)
		if u.EngagedWith != nil {
			p := *u.EngagedWith
			cp.EngagedWith = &p
		}
		units[i] = cp
	}

	events := make([]CombatEvent, len(w.Events))
	for i, e := range w.Events {
		cp := e
		cp.From = append([]Axial(nil), e.From...)
		events[i] = cp
	}

	logs := make([]string, len(w.Logs))
	copy(logs, w.Logs)

	blueVP, redVP := w.countVP()
	return GameState{
		ScenarioTitle: w.ScenarioTitle,
		ScenarioDesc:  w.ScenarioDesc,
		Cols:          w.Cols,
		Rows:          w.Rows,
		Tick:          w.Tick,
		Winner:        w.Winner,
		WinReason:     w.WinReason,
		BlueVP:        blueVP,
		RedVP:         redVP,
		TargetVP:      w.TargetVP,
		Tiles:         tiles,
		Templates:     templates,
		Units:         units,
		Events:        events,
		Logs:          logs,
		Advice:        w.generateStaffAdvice(),
	}
}

func (w *World) countVP() (blueVP, redVP int) {
	for _, t := range w.Tiles {
		if t.VictoryPoint <= 0 {
			continue
		}
		switch t.Controller {
		case FactionBlue:
			blueVP += t.VictoryPoint
		case FactionRed:
			redVP += t.VictoryPoint
		}
	}
	return blueVP, redVP
}

// IssueOrder 给指定部队规划前往 target 的行军/进攻路线（暂停状态下可随时调整）。
func (w *World) IssueOrder(unitID string, target Axial, hold bool) (GameState, error) {
	w.mu.Lock()
	defer w.mu.Unlock()

	var unit *Unit
	for i := range w.Units {
		if w.Units[i].ID == unitID {
			unit = &w.Units[i]
			break
		}
	}
	if unit == nil {
		return GameState{}, fmt.Errorf("未找到部队 %s", unitID)
	}
	if unit.Faction != FactionBlue {
		return GameState{}, fmt.Errorf("只能向蓝方部队下达作战训令")
	}
	if hold || target == unit.Pos {
		unit.Path = nil
		unit.MoveProgress = 0
		unit.MoveRequired = 0
		unit.EngagedWith = nil
		return w.snapshotLocked(), nil
	}
	if w.tileAt(target) == nil {
		return GameState{}, fmt.Errorf("目标坐标超出战区范围")
	}

	path := w.planPathForUnit(*unit, target)
	if len(path) == 0 {
		return GameState{}, fmt.Errorf("无法规划通往该格的路线")
	}
	// 如果首格不变则保留已攒下的行军进度，否则重置进度。
	if len(unit.Path) == 0 || unit.Path[0] != path[0] {
		unit.MoveProgress = 0
	}
	unit.Path = path
	unit.MoveRequired = w.moveCostInto(path[0])
	return w.snapshotLocked(), nil
}

// UpdateTemplate 允许玩家在师旅编制器中调整蓝方模板的营级构成并实时同步面板属性。
func (w *World) UpdateTemplate(id, name string, battalions []BattalionType) (GameState, error) {
	w.mu.Lock()
	defer w.mu.Unlock()

	old, ok := w.Templates[id]
	if !ok {
		return GameState{}, fmt.Errorf("未知编制模板 %s", id)
	}
	if len(battalions) < 2 || len(battalions) > 8 {
		return GameState{}, fmt.Errorf("每个师旅编制需包含 2 至 8 个营")
	}
	for _, b := range battalions {
		if _, valid := BattalionSpecs[b]; !valid {
			return GameState{}, fmt.Errorf("未知营种 %s", b)
		}
	}
	if name == "" {
		name = old.Name
	}
	updated := BuildTemplate(id, name, old.Icon, battalions)
	w.Templates[id] = updated

	// 按比例夹紧在编部队的当前兵力与组织度上限。
	for i := range w.Units {
		if w.Units[i].TemplateID != id {
			continue
		}
		if w.Units[i].Strength > updated.MaxStrength {
			w.Units[i].Strength = updated.MaxStrength
		}
		if w.Units[i].Org > updated.MaxOrg {
			w.Units[i].Org = updated.MaxOrg
		}
	}
	w.addLog(fmt.Sprintf("参谋部改组编制【%s】（共 %d 营，速度 %d，软攻 %.0f / 硬攻 %.0f）",
		updated.Name, len(updated.Battalions), updated.Speed, updated.SoftAttack, updated.HardAttack))
	return w.snapshotLocked(), nil
}

func (w *World) planPathForUnit(u Unit, goal Axial) []Axial {
	return FindPath(
		u.Pos,
		goal,
		func(a Axial) bool { return w.tileAt(a) != nil },
		func(from, to Axial) int {
			base := w.moveCostInto(to)
			if base <= 0 {
				return 0
			}
			occ := w.anyUnitAt(to)
			if occ != nil {
				if occ.Faction == u.Faction {
					if to == goal {
						// 终点已被友军占领时仍允许寻路靠近，到跟前再待命
						return base + 12
					}
					return base + 10 // 优先绕开友军避免道路拥堵
				}
				if to != goal {
					// 中途格有敌军阻挡，除非它本身是进攻目标，否则倾向绕行穿插！
					return base + 28
				}
			}
			return base
		},
	)
}

func (w *World) moveCostInto(pos Axial) int {
	t := w.tileAt(pos)
	if t == nil {
		return 0
	}
	return TerrainSpecs[t.Terrain].MoveCost
}

// Step 推进 1 个脉冲回合（1 Tick）：
// 红方参谋 AI 下令 -> 双方同步结算多向夹击战斗 -> 同步推进机动占领 -> 重算全图补给线与断补损耗 -> 判定战役胜负。
func (w *World) Step() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()

	if w.Winner != "" {
		return w.snapshotLocked()
	}

	w.Tick++
	w.Events = nil
	for i := range w.Units {
		w.Units[i].EngagedWith = nil
	}

	// 1. 红方战役 AI 根据当前补给线与战线态势调整命令
	w.runRedAI()

	// 2. 结算所有接触交战（支持多方向钳形夹击加成）
	engagedAttackers := w.resolveCombats()

	// 3. 结算非交战部队的机动推进与领土涂色控制
	w.resolveMovement(engagedAttackers)

	// 4. 重算双方补给网，并结算补给恢复 / 合围断补衰减 / 堑壕构筑
	w.RecomputeSupply()
	w.resolveUpkeep(engagedAttackers)

	// 5. 判定胜利条件
	w.checkVictory()

	return w.snapshotLocked()
}

type attackGroup struct {
	targetPos Axial
	attackers []int // indices in w.Units
}

func (w *World) resolveCombats() map[string]bool {
	engaged := make(map[string]bool)
	groups := make(map[Axial]*attackGroup)
	var targets []Axial

	for i := range w.Units {
		u := &w.Units[i]
		if len(u.Path) == 0 || u.Org < 5 {
			continue
		}
		next := u.Path[0]
		if HexDistance(u.Pos, next) != 1 {
			continue
		}
		def := w.anyUnitAt(next)
		if def != nil && def.Faction != u.Faction {
			engaged[u.ID] = true
			posCopy := next
			u.EngagedWith = &posCopy
			u.Entrenchment = 0
			g, exists := groups[next]
			if !exists {
				g = &attackGroup{targetPos: next}
				groups[next] = g
				targets = append(targets, next)
			}
			g.attackers = append(g.attackers, i)
		}
	}

	// 按坐标固定顺序结算，保证 100% 确定性推演。
	sort.Slice(targets, func(i, j int) bool {
		if targets[i].R != targets[j].R {
			return targets[i].R < targets[j].R
		}
		return targets[i].Q < targets[j].Q
	})

	shatteredIDs := make(map[string]bool)

	for _, targetPos := range targets {
		g := groups[targetPos]
		def := w.anyUnitAt(targetPos)
		if def == nil || shatteredIDs[def.ID] {
			continue
		}
		engaged[def.ID] = true

		defTile := w.tileAt(targetPos)
		terrainSpec := TerrainSpecs[defTile.Terrain]
		defTpl := w.Templates[def.TemplateID]

		// 统计不同进攻方向数量，计算钳形夹击加成（每多一个方向 +25%）。
		dirSet := make(map[Axial]bool)
		var fromPositions []Axial
		var validAttackerIndices []int
		for _, idx := range g.attackers {
			if idx >= len(w.Units) || shatteredIDs[w.Units[idx].ID] {
				continue
			}
			validAttackerIndices = append(validAttackerIndices, idx)
			if !dirSet[w.Units[idx].Pos] {
				dirSet[w.Units[idx].Pos] = true
				fromPositions = append(fromPositions, w.Units[idx].Pos)
			}
		}
		if len(validAttackerIndices) == 0 {
			continue
		}

		flankCount := len(fromPositions)
		flankMult := 1.0 + 0.25*float64(flankCount-1)

		// 计算攻方合力（考虑补给、兵力完整度、装甲地形惩罚与多路夹击）
		var totalAtkPower float64
		var totalBreakthrough float64
		for _, idx := range validAttackerIndices {
			att := &w.Units[idx]
			attTpl := w.Templates[att.TemplateID]
			strRatio := math.Max(0.25, att.Strength/math.Max(1, attTpl.MaxStrength))
			supMult := supplyCombatMult(att.Supply)
			armorPen := 1.0 - attTpl.ArmorRatio*terrainSpec.ArmorPenalty

			// 针对守方装甲比例混合软攻与硬攻
			rawFire := attTpl.SoftAttack*(1.0-defTpl.ArmorRatio) + attTpl.HardAttack*defTpl.ArmorRatio
			totalAtkPower += rawFire * strRatio * supMult * armorPen * flankMult
			totalBreakthrough += attTpl.Breakthrough * strRatio * supMult
		}

		// 计算守方火力与防御韧性（地形 + 堑壕 + 补给）
		defStrRatio := math.Max(0.25, def.Strength/math.Max(1, defTpl.MaxStrength))
		defSupMult := supplyCombatMult(def.Supply)
		defTerrainMult := 1.0 + terrainSpec.DefenseBonus + 0.05*float64(def.Entrenchment)
		effectiveDef := defTpl.Defense * defStrRatio * defSupMult * defTerrainMult

		// 攻方对守方造成的伤害：超出守方防御韧性的火力造成双倍穿透伤害（经典钢四攻防检定简化版）
		var atkHit float64
		if totalAtkPower <= effectiveDef {
			atkHit = totalAtkPower * 0.22
		} else {
			atkHit = effectiveDef*0.22 + (totalAtkPower-effectiveDef)*0.48
		}
		// 若攻方缺乏反装甲硬攻而守方有坦克，装甲减伤
		defOrgLoss := math.Max(2.5, atkHit*0.85)
		defStrLoss := math.Max(1.0, atkHit*0.32)
		def.Org = math.Max(0, def.Org-defOrgLoss)
		def.Strength = math.Max(0, def.Strength-defStrLoss)

		// 守方反击分摊到参与进攻的各师
		leadAttTpl := w.Templates[w.Units[validAttackerIndices[0]].TemplateID]
		defRawFire := (defTpl.SoftAttack*(1.0-leadAttTpl.ArmorRatio) + defTpl.HardAttack*leadAttTpl.ArmorRatio) *
			defStrRatio * defSupMult * (1.0 + 0.5*terrainSpec.DefenseBonus)
		var defHit float64
		if defRawFire <= totalBreakthrough {
			defHit = defRawFire * 0.18
		} else {
			defHit = totalBreakthrough*0.18 + (defRawFire-totalBreakthrough)*0.38
		}
		perAttOrg := math.Max(1.2, (defHit*0.75)/float64(len(validAttackerIndices)))
		perAttStr := math.Max(0.6, (defHit*0.28)/float64(len(validAttackerIndices)))
		for _, idx := range validAttackerIndices {
			att := &w.Units[idx]
			att.Org = math.Max(0, att.Org-perAttOrg)
			att.Strength = math.Max(10, att.Strength-perAttStr)
			if att.Org < 5 {
				// 攻势受挫，停止强攻
				att.Path = nil
				att.MoveProgress = 0
			}
		}

		// 检查守军是否组织度崩溃或兵力耗尽
		if def.Org <= 0 || def.Strength <= 15 {
			retreatHex, canRetreat := w.findRetreatHex(*def, fromPositions)
			leadAtt := &w.Units[validAttackerIndices[0]]

			if !canRetreat || def.Strength <= 15 {
				// 无路可退：包饺子整编歼灭！
				shatteredIDs[def.ID] = true
				msg := fmt.Sprintf("【合围歼灭】%s 在 (%d,%d) 被 %d 路夹击且无路可退，全师溃散被歼！",
					def.Name, defTile.Col, defTile.Row, flankCount)
				w.addLog(msg)
				w.Events = append(w.Events, CombatEvent{
					Tick:      w.Tick,
					At:        targetPos,
					From:      fromPositions,
					Summary:   msg,
					Flanking:  flankCount,
					Shattered: true,
				})
				// 先将守军移出棋盘坐标，腾出格子让突击师推进占领
				def.Pos = Axial{Q: -999, R: -999}
				w.advanceAfterCombat(leadAtt, targetPos)
			} else {
				// 强制溃退一格，让出阵地
				oldCol, oldRow := defTile.Col, defTile.Row
				def.Pos = retreatHex
				def.Org = math.Min(defTpl.MaxOrg*0.25, 16)
				def.Entrenchment = 0
				def.Path = nil
				def.MoveProgress = 0

				msg := fmt.Sprintf("%s 击退守军 %s（%d 路进击），夺取阵地 (%d,%d)！",
					leadAtt.Name, def.Name, flankCount, oldCol, oldRow)
				w.addLog(msg)
				w.Events = append(w.Events, CombatEvent{
					Tick:      w.Tick,
					At:        targetPos,
					From:      fromPositions,
					Summary:   msg,
					Flanking:  flankCount,
					Retreated: true,
				})
				w.advanceAfterCombat(leadAtt, targetPos)
			}
		} else {
			w.Events = append(w.Events, CombatEvent{
				Tick:     w.Tick,
				At:       targetPos,
				From:     fromPositions,
				Summary:  fmt.Sprintf("激战 (%d,%d)：%d 路围攻 %s", defTile.Col, defTile.Row, flankCount, def.Name),
				Flanking: flankCount,
			})
		}
	}

	if len(shatteredIDs) > 0 {
		alive := w.Units[:0]
		for _, u := range w.Units {
			if !shatteredIDs[u.ID] {
				alive = append(alive, u)
			}
		}
		w.Units = alive
	}
	return engaged
}

func (w *World) advanceAfterCombat(att *Unit, capturedPos Axial) {
	if att.Org < 8 || w.anyUnitAt(capturedPos) != nil {
		return
	}
	att.Pos = capturedPos
	att.Entrenchment = 0
	att.MoveProgress = 0
	if len(att.Path) > 0 && att.Path[0] == capturedPos {
		att.Path = att.Path[1:]
	}
	if len(att.Path) > 0 {
		att.MoveRequired = w.moveCostInto(att.Path[0])
	} else {
		att.MoveRequired = 0
	}
	if tile := w.tileAt(capturedPos); tile != nil {
		tile.Controller = att.Faction
	}
}

func (w *World) findRetreatHex(def Unit, attackers []Axial) (Axial, bool) {
	attackerSet := make(map[Axial]bool, len(attackers))
	for _, p := range attackers {
		attackerSet[p] = true
	}

	bestScore := -999999
	var bestPos Axial
	found := false

	for _, nb := range def.Pos.Neighbors() {
		tile := w.tileAt(nb)
		if tile == nil || w.anyUnitAt(nb) != nil || attackerSet[nb] {
			continue
		}
		// 不能退入敌方控制区，否则即构成战略合围（包饺子）！
		if tile.Controller != def.Faction {
			continue
		}
		sup := tile.SupplyBlue
		if def.Faction == FactionRed {
			sup = tile.SupplyRed
		}
		// 评分：优先退向补给高、远离攻方且非敌军相邻 ZOC 的安全后方格
		score := sup * 3
		if !w.hasAdjacentUnit(nb, def.Faction.Enemy()) {
			score += 50
		}
		for _, attPos := range attackers {
			score += HexDistance(nb, attPos) * 10
		}
		if !found || score > bestScore {
			bestScore = score
			bestPos = nb
			found = true
		}
	}
	return bestPos, found
}

func (w *World) resolveMovement(engaged map[string]bool) {
	for i := range w.Units {
		u := &w.Units[i]
		if engaged[u.ID] || len(u.Path) == 0 {
			continue
		}
		next := u.Path[0]
		if HexDistance(u.Pos, next) != 1 {
			// 路径失效时重新寻路
			goal := u.Path[len(u.Path)-1]
			u.Path = w.planPathForUnit(*u, goal)
			u.MoveProgress = 0
			if len(u.Path) == 0 {
				u.MoveRequired = 0
				continue
			}
			next = u.Path[0]
		}

		occ := w.anyUnitAt(next)
		if occ != nil {
			if occ.Faction == u.Faction {
				// 下一格有友军挡路：若目标在更远处，尝试绕路
				goal := u.Path[len(u.Path)-1]
				if goal == next {
					u.Path = nil
					u.MoveProgress = 0
					u.MoveRequired = 0
					continue
				}
				reroute := FindPath(
					u.Pos,
					goal,
					func(a Axial) bool { return w.tileAt(a) != nil },
					func(from, to Axial) int {
						if from == u.Pos && w.anyUnitAt(to) != nil && w.anyUnitAt(to).Faction == u.Faction {
							return 0 // 首步严格避开当前堵塞格
						}
						return w.moveCostInto(to)
					},
				)
				if len(reroute) > 0 {
					u.Path = reroute
					next = u.Path[0]
					u.MoveProgress = 0
				} else {
					continue
				}
			} else {
				// 敌军刚退入或占领该格，留待下一 Tick 交战
				continue
			}
		}

		tpl := w.Templates[u.TemplateID]
		req := w.moveCostInto(next)
		u.MoveRequired = req

		speed := tpl.Speed
		if u.Supply == 0 {
			speed = maxInt(1, speed/2) // 断油断粮行军速度减半
		} else if u.Supply < 40 {
			speed = maxInt(2, (speed*3)/4)
		}
		u.MoveProgress += speed

		if u.MoveProgress >= req && w.anyUnitAt(next) == nil {
			u.Pos = next
			u.Entrenchment = 0
			u.MoveProgress -= req
			u.Path = u.Path[1:]
			if len(u.Path) > 0 {
				u.MoveRequired = w.moveCostInto(u.Path[0])
			} else {
				u.MoveProgress = 0
				u.MoveRequired = 0
			}
			if tile := w.tileAt(next); tile != nil && tile.Controller != u.Faction {
				prevCtrl := tile.Controller
				tile.Controller = u.Faction
				if tile.Terrain == TerrainDepot && prevCtrl != u.Faction {
					label := tile.Name
					if label == "" {
						label = fmt.Sprintf("(%d,%d)", tile.Col, tile.Row)
					}
					w.addLog(fmt.Sprintf("【夺取枢纽】%s 占领战略要地 %s！", u.Name, label))
				}
			}
		}
	}
}

func (w *World) resolveUpkeep(engaged map[string]bool) {
	for i := range w.Units {
		u := &w.Units[i]
		tpl := w.Templates[u.TemplateID]

		if u.Supply == 0 {
			// 被切断补给线（饺子馅）：持续流失组织度与非战斗减员
			u.Org = math.Max(4, u.Org-4.5)
			u.Strength = math.Max(20, u.Strength-1.5)
			continue
		}

		if !engaged[u.ID] {
			// 未交战且补给畅通时恢复组织度，驻守原地构筑堑壕
			rec := 3.5 * (float64(u.Supply) / 100.0)
			u.Org = math.Min(tpl.MaxOrg, u.Org+rec)
			if u.Supply >= 65 && u.Strength < tpl.MaxStrength {
				u.Strength = math.Min(tpl.MaxStrength, u.Strength+1.2)
			}
			if len(u.Path) == 0 && u.Entrenchment < 5 {
				u.Entrenchment++
			}
		}
	}
}

func (w *World) checkVictory() {
	blueUnits, redUnits := 0, 0
	for _, u := range w.Units {
		if u.Faction == FactionBlue {
			blueUnits++
		} else if u.Faction == FactionRed {
			redUnits++
		}
	}

	// 检查任一方主大本营（SupplyRoot）是否被攻占
	for _, t := range w.Tiles {
		if t.SupplyRoot == FactionRed && t.Controller == FactionBlue {
			w.Winner = FactionBlue
			w.WinReason = "蓝方装甲锋线攻占红方东线总司令部，战役大获全胜！"
			w.addLog(w.WinReason)
			return
		}
		if t.SupplyRoot == FactionBlue && t.Controller == FactionRed {
			w.Winner = FactionRed
			w.WinReason = "红方突破防线占领蓝方西线大本营，战役失利。"
			w.addLog(w.WinReason)
			return
		}
	}

	if redUnits == 0 {
		w.Winner = FactionBlue
		w.WinReason = "红方战区野战军团已被悉数合围歼灭！"
		w.addLog(w.WinReason)
		return
	}
	if blueUnits == 0 {
		w.Winner = FactionRed
		w.WinReason = "蓝方野战主力损失殆尽，防线崩溃。"
		w.addLog(w.WinReason)
		return
	}

	blueVP, redVP := w.countVP()
	if blueVP >= w.TargetVP {
		w.Winner = FactionBlue
		w.WinReason = fmt.Sprintf("蓝方控制关键战略枢纽（胜利点 %d/%d），锁定胜局！", blueVP, w.TargetVP)
		w.addLog(w.WinReason)
	} else if redVP >= w.TargetVP {
		w.Winner = FactionRed
		w.WinReason = fmt.Sprintf("红方夺取多数战略枢纽（胜利点 %d/%d）。", redVP, w.TargetVP)
		w.addLog(w.WinReason)
	}
}

// runRedAI 红方战役指挥官 AI：
// - 补给被切断或濒临合围的突出部部队会尝试向东突围打通公路；
// - 预备队会主动反击穿插到红方补给走廊上的蓝方装甲部队；
// - 正面健康的突击师向蓝方薄弱阵地或胜利点施压。
func (w *World) runRedAI() {
	// 找出威胁红方中央公路走廊（col >= 6, row 3..6）的蓝方穿插部队
	var corridorThreat *Axial
	for _, u := range w.Units {
		if u.Faction == FactionBlue {
			col, row := AxialToOffset(u.Pos)
			if col >= 6 && row >= 2 && row <= 7 {
				pos := u.Pos
				corridorThreat = &pos
				break
			}
		}
	}

	// 找红方东线核心枢纽（用于突围回撤锚点）
	eastAnchor := OffsetToAxial(10, 4)

	for i := range w.Units {
		u := &w.Units[i]
		if u.Faction != FactionRed {
			continue
		}
		// 组织度过低时原地休整构筑防线
		if u.Org < 18 && u.Supply > 0 {
			u.Path = nil
			u.MoveProgress = 0
			continue
		}

		// 若被切断补给，立即向东突围抢回补给通道！
		if u.Supply == 0 {
			if len(u.Path) == 0 {
				u.Path = w.planPathForUnit(*u, eastAnchor)
			}
			continue
		}

		// 已有有效行军指令且每隔 3 Tick 才重评估一次，避免反复横跳
		if len(u.Path) > 0 && w.Tick%3 != 0 {
			continue
		}

		col, _ := AxialToOffset(u.Pos)
		// 后方机动预备队（col >= 8）优先反击突入后方的蓝军穿插箭头
		if col >= 7 && corridorThreat != nil {
			path := w.planPathForUnit(*u, *corridorThreat)
			if len(path) > 0 {
				u.Path = path
				continue
			}
		}

		// 前线部队：寻找相邻或 3 格内组织度最低的蓝方目标施压
		var bestTarget *Axial
		bestScore := -999999.0
		for _, enemy := range w.Units {
			if enemy.Faction != FactionBlue {
				continue
			}
			dist := HexDistance(u.Pos, enemy.Pos)
			if dist > 4 {
				continue
			}
			score := 100.0 - float64(dist*18) - enemy.Org*0.6
			if score > bestScore {
				bestScore = score
				pos := enemy.Pos
				bestTarget = &pos
			}
		}
		// 只有自身组织度充沛时才主动进攻
		if bestTarget != nil && u.Org >= 34 {
			u.Path = w.planPathForUnit(*u, *bestTarget)
		}
	}
}

// generateStaffAdvice 实时生成参谋部战术简报（识别断补危机、包饺子战机与钳形穿插节点）。
func (w *World) generateStaffAdvice() []StaffAdvice {
	var list []StaffAdvice

	// 1. 预警蓝方自身断补或低组织度部队
	for _, u := range w.Units {
		if u.Faction != FactionBlue {
			continue
		}
		tile := w.tileAt(u.Pos)
		if u.Supply == 0 {
			pos := u.Pos
			list = append(list, StaffAdvice{
				Level:   "warn",
				Title:   fmt.Sprintf("紧急：%s 补给线被切断！", u.Name),
				Detail:  fmt.Sprintf("位于 (%d,%d) 的部队已断粮断油，组织度持续流失，需立即派友军打通后方走廊或突围。", tile.Col, tile.Row),
				FocusAt: &pos,
			})
		}
	}

	// 2. 识别已被合围断补的红方“饺子馅”目标
	var trappedRed []Unit
	for _, u := range w.Units {
		if u.Faction == FactionRed && u.Supply == 0 {
			trappedRed = append(trappedRed, u)
		}
	}
	if len(trappedRed) > 0 {
		pos := trappedRed[0].Pos
		tile := w.tileAt(pos)
		list = append(list, StaffAdvice{
			Level:   "opportunity",
			Title:   fmt.Sprintf("合围成型：%d 个红方师已断绝补给！", len(trappedRed)),
			Detail:  fmt.Sprintf("包围圈内敌军（如 (%d,%d) 的 %s）攻防减半且无法补充，从多方向发起夹击即可整编歼灭！", tile.Col, tile.Row, trappedRed[0].Name),
			FocusAt: &pos,
		})
	} else {
		// 3. 提示钳形攻势关键锁喉点（杜布诺公路枢纽 col 8, row 4）
		choke := OffsetToAxial(8, 4)
		if t := w.tileAt(choke); t != nil && t.Controller == FactionRed {
			list = append(list, StaffAdvice{
				Level:   "opportunity",
				Title:   "参谋部建议：南北钳形穿插【杜布诺枢纽】",
				Detail:  "红方主力集中在中央突出部（5–6 列），其唯一补给干线经过 (8,4) 杜布诺公路枢纽。以正面步兵牵制，令南北两翼装甲师向 (8,4) 穿插合拢即可一举切断前线红军补给！",
				FocusAt: &choke,
			})
		}
	}

	if len(list) == 0 {
		hq := OffsetToAxial(13, 4)
		list = append(list, StaffAdvice{
			Level:   "info",
			Title:   "乘胜东进，夺取东线总司令部",
			Detail:  "保持公路补给线畅通，集中装甲集群向东推进夺取剩余胜利点与 (13,4) 红方大本营。",
			FocusAt: &hq,
		})
	}
	return list
}

func supplyCombatMult(supply int) float64 {
	switch {
	case supply == 0:
		return 0.45
	case supply < 50:
		return 0.72
	default:
		return 1.0
	}
}

func maxInt(a, b int) int {
	if a > b {
		return a
	}
	return b
}
