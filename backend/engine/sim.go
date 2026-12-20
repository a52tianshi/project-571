package engine

import (
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"math"
	"sort"
	"sync"
	"time"
)

// World 表示单场对局的纯内存状态机（推演期间零数据库 I/O）。
type World struct {
	mu            sync.Mutex
	MatchID       string
	ScenarioTitle string
	ScenarioDesc  string
	Cols          int
	Rows          int
	Tick          int
	Winner        Faction
	WinReason     string
	Settled       bool
	TargetVP      int
	BlueLost      int
	RedDestroyed  int
	StartedAt     time.Time
	Tiles         []Tile
	tileIndex     map[Axial]int
	Templates     map[string]DivisionTemplate
	Units         []Unit
	Events        []CombatEvent
	Logs          []string
}

func newMatchID() string {
	var b [8]byte
	_, _ = rand.Read(b[:])
	return "m-" + hex.EncodeToString(b[:])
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

// unitsAt 返回某六角格上某阵营（或全部，当 faction==""）的所有存活部队下标。
func (w *World) unitsAt(pos Axial, faction Faction) []int {
	var out []int
	for i := range w.Units {
		if w.Units[i].Strength <= 0 {
			continue
		}
		if w.Units[i].Pos == pos && (faction == "" || w.Units[i].Faction == faction) {
			out = append(out, i)
		}
	}
	return out
}

func (w *World) refreshStackPenalties() {
	counts := make(map[Axial]int)
	for i := range w.Units {
		if w.Units[i].Strength > 0 {
			counts[w.Units[i].Pos]++
		}
	}
	for i := range w.Units {
		w.Units[i].StackPenalty = StackEfficiency(counts[w.Units[i].Pos])
	}
}

func (w *World) addLog(msg string) {
	entry := fmt.Sprintf("[T+%02d] %s", w.Tick, msg)
	w.Logs = append([]string{entry}, w.Logs...)
	if len(w.Logs) > 45 {
		w.Logs = w.Logs[:45]
	}
}

func (w *World) Snapshot() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.snapshotLocked()
}

// MarkSettled 将内存对局标记为已写入 SQLite 结算库，返回用于落库的摘要（仅首次返回 shouldPersist=true）。
func (w *World) MarkSettled() (state GameState, shouldPersist bool) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.Winner == "" || w.Settled {
		return w.snapshotLocked(), false
	}
	w.Settled = true
	return w.snapshotLocked(), true
}

// Surrender 允许玩家主动结束当前内存对局并触发结算。
func (w *World) Surrender() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.Winner == "" {
		w.Winner = FactionRed
		w.WinReason = "蓝方指挥部主动收兵停战，本局按失利归档结算。"
		w.addLog(w.WinReason)
	}
	return w.snapshotLocked()
}

func (w *World) snapshotLocked() GameState {
	w.refreshStackPenalties()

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
		if u.BombardTarget != nil {
			t := *u.BombardTarget
			cp.BombardTarget = &t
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
		MatchID:       w.MatchID,
		ScenarioTitle: w.ScenarioTitle,
		ScenarioDesc:  w.ScenarioDesc,
		MoraleActive:  false,
		Cols:          w.Cols,
		Rows:          w.Rows,
		Tick:          w.Tick,
		Winner:        w.Winner,
		WinReason:     w.WinReason,
		Settled:       w.Settled,
		BlueVP:        blueVP,
		RedVP:         redVP,
		TargetVP:      w.TargetVP,
		BlueLost:      w.BlueLost,
		RedDestroyed:  w.RedDestroyed,
		StartedAt:     w.StartedAt,
		Tiles:         tiles,
		Templates:     templates,
		Units:         units,
		Events:        events,
		Logs:          logs,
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

// IssueOrder 向一或多支蓝方部队（如单支部队或同格堆叠编队）下达行军 / 近战进攻 / 远程轰击训令。
func (w *World) IssueOrder(unitIDs []string, target Axial, hold bool) (GameState, error) {
	w.mu.Lock()
	defer w.mu.Unlock()

	if len(unitIDs) == 0 {
		return GameState{}, fmt.Errorf("未指定任何部队")
	}
	if !hold && w.tileAt(target) == nil {
		return GameState{}, fmt.Errorf("目标坐标超出战区范围")
	}

	ordered := 0
	for _, id := range unitIDs {
		var u *Unit
		for i := range w.Units {
			if w.Units[i].ID == id {
				u = &w.Units[i]
				break
			}
		}
		if u == nil {
			continue
		}
		if u.Faction != FactionBlue {
			return GameState{}, fmt.Errorf("只能指挥蓝方部队")
		}
		ordered++

		if hold || target == u.Pos {
			u.Path = nil
			u.BombardTarget = nil
			u.MoveProgress = 0
			u.MoveRequired = 0
			continue
		}

		w.assignTargetLocked(u, target)
	}
	if ordered == 0 {
		return GameState{}, fmt.Errorf("未找到指定的存活部队")
	}
	return w.snapshotLocked(), nil
}

func (w *World) assignTargetLocked(u *Unit, target Axial) {
	tpl := w.Templates[u.TemplateID]
	hasEnemyAtTarget := len(w.unitsAt(target, u.Faction.Enemy())) > 0
	dist := HexDistance(u.Pos, target)

	// 远程部队（射程 >= 2）且敌军已在射程内：原地架炮锁定远程轰击，无需贴脸送死！
	if tpl.Range >= 2 && hasEnemyAtTarget && dist >= 2 && dist <= tpl.Range {
		tCopy := target
		u.BombardTarget = &tCopy
		u.Path = nil
		u.MoveProgress = 0
		u.MoveRequired = 0
		return
	}

	u.BombardTarget = nil
	path := w.planPathForUnit(*u, target)
	if len(path) == 0 {
		return
	}
	if len(u.Path) == 0 || u.Path[0] != path[0] {
		u.MoveProgress = 0
	}
	u.Path = path
	u.MoveRequired = w.moveCostInto(path[0])
}

// UpdateTemplate 更新纯步兵营级编制模板。
func (w *World) UpdateTemplate(id, name string, battalions []BattalionType) (GameState, error) {
	w.mu.Lock()
	defer w.mu.Unlock()

	old, ok := w.Templates[id]
	if !ok {
		return GameState{}, fmt.Errorf("未知编制模板 %s", id)
	}
	if len(battalions) < 1 || len(battalions) > 8 {
		return GameState{}, fmt.Errorf("每个编制需包含 1 至 8 个营")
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

	for i := range w.Units {
		if w.Units[i].TemplateID != id {
			continue
		}
		if w.Units[i].Strength > updated.MaxStrength {
			w.Units[i].Strength = updated.MaxStrength
		}
		w.Units[i].Morale = updated.MaxMorale
	}
	w.addLog(fmt.Sprintf("参谋部调整编制【%s】（%d 营，射程 %d，速度 %d，软攻 %.0f）",
		updated.Name, len(updated.Battalions), updated.Range, updated.Speed, updated.SoftAttack))
	return w.snapshotLocked(), nil
}

// planPathForUnit：友军允许无限同格堆叠，因此友军占据格不会阻碍寻路；非终点敌占格赋予绕行惩罚。
func (w *World) planPathForUnit(u Unit, goal Axial) []Axial {
	enemy := u.Faction.Enemy()
	return FindPath(
		u.Pos,
		goal,
		func(a Axial) bool { return w.tileAt(a) != nil },
		func(from, to Axial) int {
			base := w.moveCostInto(to)
			if base <= 0 {
				return 0
			}
			if to != goal && len(w.unitsAt(to, enemy)) > 0 {
				return base + 25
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

// Step 推进 1 个脉冲回合（1 秒 = 1 Tick）：
// 1. 红方 AI 调度 -> 2. 刷新同格堆叠惩罚 -> 3. 结算远程跨格轰击（单向无反击）
// -> 4. 结算相邻格近战交锋（双向互扣兵力） -> 5. 清理阵亡部队并让近战胜者推进占格 -> 6. 非交战部队行军推进 -> 7. 胜负判定。
func (w *World) Step() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()

	if w.Winner != "" {
		return w.snapshotLocked()
	}

	w.Tick++
	w.Events = nil

	// 1. 红方战役 AI 下令
	w.runRedAI()

	// 2. 先校验远程部队在行军途中是否已进入射程（自动停步转入跨格轰击）
	w.checkRangedStandoff()
	w.refreshStackPenalties()

	engaged := make(map[string]bool)

	// 3. 远程跨格轰击结算（2 <= dist <= Range，单向火力投射，不吃近战反击）
	w.resolveRangedBombardments(engaged)

	// 4. 近战相邻格接触结算（dist == 1，攻守互射，歼灭守军后推进占格）
	w.resolveMeleeCombats(engaged)

	// 5. 移除本回合兵力打光（Strength <= 0）的被歼灭部队（本版士气恒定不触发溃退）
	w.pruneDestroyedUnits()

	// 6. 非交战部队推进机动与堑壕构筑
	w.resolveMovementAndEntrench(engaged)
	w.refreshStackPenalties()

	// 7. 判定胜负
	w.checkVictory()

	return w.snapshotLocked()
}

func (w *World) checkRangedStandoff() {
	for i := range w.Units {
		u := &w.Units[i]
		if u.Strength <= 0 || len(u.Path) == 0 {
			continue
		}
		tpl := w.Templates[u.TemplateID]
		if tpl.Range < 2 {
			continue
		}
		goal := u.Path[len(u.Path)-1]
		dist := HexDistance(u.Pos, goal)
		if dist >= 2 && dist <= tpl.Range && len(w.unitsAt(goal, u.Faction.Enemy())) > 0 {
			gCopy := goal
			u.BombardTarget = &gCopy
			u.Path = nil
			u.MoveProgress = 0
			u.MoveRequired = 0
		}
	}
}

// evalSteelFirepower 钢四式软硬攻 + 装甲穿深检定：
// 当前版本全为纯步兵（Hardness=0, Armor=0, HardAttack=0），公式自然退化为纯 SoftAttack，
// 后续解锁装甲营时无需重写核心结算函数。
func evalSteelFirepower(attTpl, defTpl DivisionTemplate) float64 {
	raw := attTpl.SoftAttack*(1.0-defTpl.Hardness) + attTpl.HardAttack*defTpl.Hardness
	if defTpl.Armor > attTpl.Piercing {
		// 未击穿敌方装甲：伤害折半（当前纯步兵 Armor=0 不触发）
		raw *= 0.5
	}
	return raw
}

// computeCasualties 根据攻方有效火力与守方有效防御/突破计算兵力（Strength）杀伤：
// 防御值以内的火力仅造成低幅擦伤（0.11），超出防御值的溢出火力造成近 3.5 倍致命杀伤（0.36）。
func computeCasualties(attackPower, defensePower float64) float64 {
	if attackPower <= 0 {
		return 0
	}
	if attackPower <= defensePower {
		return math.Max(1.5, attackPower*0.11)
	}
	return math.Max(1.5, defensePower*0.11+(attackPower-defensePower)*0.36)
}

func (w *World) resolveRangedBombardments(engaged map[string]bool) {
	type bombardGroup struct {
		target    Axial
		shooters  []int
		shooterFaction Faction
	}
	groups := make(map[string]*bombardGroup)
	var keys []string

	for i := range w.Units {
		u := &w.Units[i]
		if u.Strength <= 0 {
			continue
		}
		tpl := w.Templates[u.TemplateID]
		if tpl.Range < 2 {
			continue
		}

		// 若尚未指定目标或原目标敌军已清空，自动搜索射程内最近敌军
		var targetPos *Axial
		if u.BombardTarget != nil {
			d := HexDistance(u.Pos, *u.BombardTarget)
			if d >= 2 && d <= tpl.Range && len(w.unitsAt(*u.BombardTarget, u.Faction.Enemy())) > 0 {
				targetPos = u.BombardTarget
			} else {
				u.BombardTarget = nil
			}
		}
		// 原地待命的远程炮兵自动向射程内敌军支援射击
		if targetPos == nil && len(u.Path) == 0 {
			bestDist := 999
			for j := range w.Units {
				e := &w.Units[j]
				if e.Strength <= 0 || e.Faction == u.Faction {
					continue
				}
				d := HexDistance(u.Pos, e.Pos)
				if d >= 2 && d <= tpl.Range && d < bestDist {
					bestDist = d
					posCopy := e.Pos
					targetPos = &posCopy
				}
			}
		}
		if targetPos == nil {
			continue
		}

		engaged[u.ID] = true
		key := fmt.Sprintf("%s:%d,%d", u.Faction, targetPos.Q, targetPos.R)
		g, ok := groups[key]
		if !ok {
			g = &bombardGroup{target: *targetPos, shooterFaction: u.Faction}
			groups[key] = g
			keys = append(keys, key)
		}
		g.shooters = append(g.shooters, i)
	}

	sort.Strings(keys)
	for _, key := range keys {
		g := groups[key]
		defIndices := w.unitsAt(g.target, g.shooterFaction.Enemy())
		if len(defIndices) == 0 {
			continue
		}
		defTile := w.tileAt(g.target)
		terrainBonus := TerrainSpecs[defTile.Terrain].DefenseBonus
		defStackEff := StackEfficiency(len(defIndices))

		// 选目标格内当前兵力最高的部队作为主受击目标，其余堆叠部队承受炮火溅射！
		leadDefIdx := defIndices[0]
		for _, idx := range defIndices[1:] {
			if w.Units[idx].Strength > w.Units[leadDefIdx].Strength {
				leadDefIdx = idx
			}
		}
		leadDef := &w.Units[leadDefIdx]
		leadDefTpl := w.Templates[leadDef.TemplateID]

		var totalRangedAtk float64
		fromSet := make(map[Axial]bool)
		var fromList []Axial
		for _, sIdx := range g.shooters {
			sh := &w.Units[sIdx]
			shTpl := w.Templates[sh.TemplateID]
			strRatio := math.Max(0.30, sh.Strength/math.Max(1, shTpl.MaxStrength))
			// 乘以发射格自身的堆叠效率乘子（同格塞太多炮兵同样受拥挤惩罚）
			totalRangedAtk += evalSteelFirepower(shTpl, leadDefTpl) * strRatio * sh.StackPenalty
			if !fromSet[sh.Pos] {
				fromSet[sh.Pos] = true
				fromList = append(fromList, sh.Pos)
			}
		}

		defStrRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * defStrRatio * (1.0 + terrainBonus + 0.05*float64(leadDef.Entrenchment)) * defStackEff
		dmg := computeCasualties(totalRangedAtk, effDef)

		destroyedNow := 0
		for _, dIdx := range defIndices {
			dUnit := &w.Units[dIdx]
			engaged[dUnit.ID] = true
			hit := dmg * 0.35 // 同格堆叠多队时，炮火破片对格内其余堆叠部队造成额外溅射！
			if dIdx == leadDefIdx {
				hit = dmg
			}
			prev := dUnit.Strength
			dUnit.Strength = math.Max(0, dUnit.Strength-hit)
			if prev > 0 && dUnit.Strength <= 0 {
				destroyedNow++
			}
		}

		msg := fmt.Sprintf("【远程轰击】%d 支火炮/迫击炮队跨格轰击 (%d,%d)，重创守军 %.0f 兵力",
			len(g.shooters), defTile.Col, defTile.Row, dmg)
		if destroyedNow > 0 {
			msg += fmt.Sprintf("（歼灭 %d 队！）", destroyedNow)
		}
		w.Events = append(w.Events, CombatEvent{
			Tick:      w.Tick,
			Kind:      "ranged",
			At:        g.target,
			From:      fromList,
			Summary:   msg,
			Destroyed: destroyedNow,
		})
		if destroyedNow > 0 {
			w.addLog(msg)
		}
	}
}

func (w *World) resolveMeleeCombats(engaged map[string]bool) {
	type meleeClash struct {
		targetPos      Axial
		attackerFaction Faction
		attackers      []int
	}
	clashes := make(map[string]*meleeClash)
	var keys []string

	for i := range w.Units {
		u := &w.Units[i]
		if u.Strength <= 0 || len(u.Path) == 0 {
			continue
		}
		next := u.Path[0]
		if HexDistance(u.Pos, next) != 1 {
			continue
		}
		if len(w.unitsAt(next, u.Faction.Enemy())) > 0 {
			engaged[u.ID] = true
			u.Entrenchment = 0
			key := fmt.Sprintf("%s:%d,%d", u.Faction, next.Q, next.R)
			c, exists := clashes[key]
			if !exists {
				c = &meleeClash{targetPos: next, attackerFaction: u.Faction}
				clashes[key] = c
				keys = append(keys, key)
			}
			c.attackers = append(c.attackers, i)
		}
	}

	sort.Strings(keys)
	for _, key := range keys {
		c := clashes[key]
		defIndices := w.unitsAt(c.targetPos, c.attackerFaction.Enemy())
		if len(defIndices) == 0 {
			continue
		}

		// 过滤本回合仍在场的近战攻方
		var validAtt []int
		dirSet := make(map[Axial]bool)
		var fromPositions []Axial
		for _, idx := range c.attackers {
			if w.Units[idx].Strength > 0 {
				validAtt = append(validAtt, idx)
				if !dirSet[w.Units[idx].Pos] {
					dirSet[w.Units[idx].Pos] = true
					fromPositions = append(fromPositions, w.Units[idx].Pos)
				}
			}
		}
		if len(validAtt) == 0 {
			continue
		}

		// 从多个不同六角格分进合击同一目标有 +20%/方向 夹击加成（与单格无脑堆叠受惩罚形成鲜明战术对比！）
		flankBonus := 1.0 + 0.20*float64(len(fromPositions)-1)
		defTile := w.tileAt(c.targetPos)
		terrainBonus := TerrainSpecs[defTile.Terrain].DefenseBonus
		defStackEff := StackEfficiency(len(defIndices))

		leadDefIdx := defIndices[0]
		for _, idx := range defIndices[1:] {
			if w.Units[idx].Strength > w.Units[leadDefIdx].Strength {
				leadDefIdx = idx
			}
		}
		leadDef := &w.Units[leadDefIdx]
		leadDefTpl := w.Templates[leadDef.TemplateID]

		var totalAtkPower, totalBreakthrough float64
		for _, idx := range validAtt {
			att := &w.Units[idx]
			attTpl := w.Templates[att.TemplateID]
			strRatio := math.Max(0.25, att.Strength/math.Max(1, attTpl.MaxStrength))
			// 攻方伤害受其出发格堆叠效率 att.StackPenalty 制约，受多格分进合击 flankBonus 奖励
			totalAtkPower += evalSteelFirepower(attTpl, leadDefTpl) * strRatio * att.StackPenalty * flankBonus
			totalBreakthrough += attTpl.Breakthrough * strRatio * att.StackPenalty
		}

		// 守方总反击火力与主守军有效防御
		var totalDefFire float64
		leadAttTpl := w.Templates[w.Units[validAtt[0]].TemplateID]
		for _, dIdx := range defIndices {
			dUnit := &w.Units[dIdx]
			engaged[dUnit.ID] = true
			dTpl := w.Templates[dUnit.TemplateID]
			dRatio := math.Max(0.25, dUnit.Strength/math.Max(1, dTpl.MaxStrength))
			totalDefFire += evalSteelFirepower(dTpl, leadAttTpl) * dRatio * defStackEff * (1.0 + 0.5*terrainBonus)
		}

		leadDefRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * leadDefRatio * (1.0 + terrainBonus + 0.05*float64(leadDef.Entrenchment)) * defStackEff

		dmgToDef := computeCasualties(totalAtkPower, effDef)
		dmgToAtt := computeCasualties(totalDefFire, totalBreakthrough)

		// 分配守方伤亡（主扛线部队承受主力伤害，同格其余堆叠部队分摊 25% 附带伤亡）
		destroyedDef := 0
		for _, dIdx := range defIndices {
			dUnit := &w.Units[dIdx]
			hit := dmgToDef * 0.25
			if dIdx == leadDefIdx {
				hit = dmgToDef
			}
			prev := dUnit.Strength
			dUnit.Strength = math.Max(0, dUnit.Strength-hit)
			if prev > 0 && dUnit.Strength <= 0 {
				destroyedDef++
			}
		}

		// 分配近战攻方反击伤亡
		perAttHit := dmgToAtt / float64(len(validAtt))
		for _, aIdx := range validAtt {
			att := &w.Units[aIdx]
			att.Strength = math.Max(0, att.Strength-perAttHit)
		}

		// 若目标格守军已被全部全歼，存活的近战进攻部队推进占领该格！
		remainingDef := len(w.unitsAt(c.targetPos, c.attackerFaction.Enemy()))
		if remainingDef == 0 {
			advancedCount := 0
			for _, aIdx := range validAtt {
				att := &w.Units[aIdx]
				if att.Strength <= 0 {
					continue
				}
				att.Pos = c.targetPos
				att.MoveProgress = 0
				if len(att.Path) > 0 && att.Path[0] == c.targetPos {
					att.Path = att.Path[1:]
				}
				if len(att.Path) > 0 {
					att.MoveRequired = w.moveCostInto(att.Path[0])
				} else {
					att.MoveRequired = 0
				}
				advancedCount++
			}
			if advancedCount > 0 && defTile != nil {
				defTile.Controller = c.attackerFaction
			}
			msg := fmt.Sprintf("【阵地突破】%d 路步兵协同全歼 (%d,%d) 守军并占领阵地！",
				len(fromPositions), defTile.Col, defTile.Row)
			w.addLog(msg)
			w.Events = append(w.Events, CombatEvent{
				Tick:      w.Tick,
				Kind:      "melee",
				At:        c.targetPos,
				From:      fromPositions,
				Summary:   msg,
				Destroyed: destroyedDef,
			})
		} else {
			w.Events = append(w.Events, CombatEvent{
				Tick:      w.Tick,
				Kind:      "melee",
				At:        c.targetPos,
				From:      fromPositions,
				Summary:   fmt.Sprintf("近战交锋 (%d,%d)：杀伤守军 %.0f / 反击战损 %.0f", defTile.Col, defTile.Row, dmgToDef, dmgToAtt),
				Destroyed: destroyedDef,
			})
		}
	}
}

func (w *World) pruneDestroyedUnits() {
	alive := w.Units[:0]
	for _, u := range w.Units {
		if u.Strength > 0 {
			alive = append(alive, u)
			continue
		}
		tile := w.tileAt(u.Pos)
		col, row := 0, 0
		if tile != nil {
			col, row = tile.Col, tile.Row
		}
		if u.Faction == FactionBlue {
			w.BlueLost++
			w.addLog(fmt.Sprintf("【战损通报】我方 %s 在 (%d,%d) 兵力耗尽，建制覆没！", u.Name, col, row))
		} else {
			w.RedDestroyed++
			w.addLog(fmt.Sprintf("【歼敌战报】敌方 %s 在 (%d,%d) 被彻底歼灭！", u.Name, col, row))
		}
	}
	w.Units = alive
}

func (w *World) resolveMovementAndEntrench(engaged map[string]bool) {
	for i := range w.Units {
		u := &w.Units[i]
		if u.Strength <= 0 || engaged[u.ID] {
			continue
		}
		if len(u.Path) == 0 {
			if u.Entrenchment < 5 {
				u.Entrenchment++
			}
			continue
		}

		next := u.Path[0]
		if HexDistance(u.Pos, next) != 1 {
			goal := u.Path[len(u.Path)-1]
			u.Path = w.planPathForUnit(*u, goal)
			u.MoveProgress = 0
			if len(u.Path) == 0 {
				u.MoveRequired = 0
				continue
			}
			next = u.Path[0]
		}

		// 若下一格已有敌军驻守，停止踏入，下一脉冲直接触发近战交锋
		if len(w.unitsAt(next, u.Faction.Enemy())) > 0 {
			continue
		}

		// 友军允许无限同格堆叠，可畅通行进踏入！
		tpl := w.Templates[u.TemplateID]
		req := w.moveCostInto(next)
		u.MoveRequired = req
		u.MoveProgress += tpl.Speed

		if u.MoveProgress >= req {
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
				tile.Controller = u.Faction
				if tile.Terrain == TerrainDepot && tile.Name != "" {
					w.addLog(fmt.Sprintf("【夺取据点】%s 占领 %s！", u.Name, tile.Name))
				}
			}
		}
	}
}

func (w *World) checkVictory() {
	blueAlive, redAlive := 0, 0
	for _, u := range w.Units {
		if u.Faction == FactionBlue {
			blueAlive++
		} else if u.Faction == FactionRed {
			redAlive++
		}
	}

	for _, t := range w.Tiles {
		if t.IsHQ == FactionRed && t.Controller == FactionBlue {
			w.Winner = FactionBlue
			w.WinReason = "蓝方步兵主力攻占红方东线总指挥部，战役胜利！"
			w.addLog(w.WinReason)
			return
		}
		if t.IsHQ == FactionBlue && t.Controller == FactionRed {
			w.Winner = FactionRed
			w.WinReason = "红方攻陷蓝方西线大本营，战役失利。"
			w.addLog(w.WinReason)
			return
		}
	}

	if redAlive == 0 {
		w.Winner = FactionBlue
		w.WinReason = "敌方战区全部野战部队已被悉数歼灭！"
		w.addLog(w.WinReason)
		return
	}
	if blueAlive == 0 {
		w.Winner = FactionRed
		w.WinReason = "蓝方参战部队全军覆没，战役失败。"
		w.addLog(w.WinReason)
		return
	}

	blueVP, redVP := w.countVP()
	if blueVP >= w.TargetVP {
		w.Winner = FactionBlue
		w.WinReason = fmt.Sprintf("蓝方夺取关键战略据点（胜利点 %d/%d），赢得战役！", blueVP, w.TargetVP)
		w.addLog(w.WinReason)
	} else if redVP >= w.TargetVP {
		w.Winner = FactionRed
		w.WinReason = fmt.Sprintf("红方控制多数战略据点（胜利点 %d/%d）。", redVP, w.TargetVP)
		w.addLog(w.WinReason)
	}
}

// runRedAI 红方战术 AI：
// - 远程迫击炮/山炮支队保持在 2–3 格距离对蓝方密集堆叠或前沿部队跨格轰击；
// - 近战步兵团避免过度拥挤堆叠，主动向最近蓝方部队或据点推进。
func (w *World) runRedAI() {
	for i := range w.Units {
		u := &w.Units[i]
		if u.Faction != FactionRed || u.Strength <= 0 {
			continue
		}
		tpl := w.Templates[u.TemplateID]

		// 找最近蓝方目标
		var nearest *Axial
		bestDist := 999
		for j := range w.Units {
			e := &w.Units[j]
			if e.Faction != FactionBlue || e.Strength <= 0 {
				continue
			}
			d := HexDistance(u.Pos, e.Pos)
			if d < bestDist {
				bestDist = d
				posCopy := e.Pos
				nearest = &posCopy
			}
		}
		if nearest == nil {
			continue
		}

		// 远程火力队：射程内直接锁定轰击；射程外推进至射程边缘
		if tpl.Range >= 2 {
			if bestDist >= 2 && bestDist <= tpl.Range {
				u.BombardTarget = nearest
				u.Path = nil
				continue
			}
			if bestDist > tpl.Range && (len(u.Path) == 0 || w.Tick%3 == 0) {
				u.BombardTarget = nil
				u.Path = w.planPathForUnit(*u, *nearest)
			}
			continue
		}

		// 近战步兵：5 格内有蓝方目标则每隔 3 Tick 更新接敌路线
		if bestDist <= 5 && (len(u.Path) == 0 || w.Tick%3 == 0) {
			u.Path = w.planPathForUnit(*u, *nearest)
		}
	}
}
