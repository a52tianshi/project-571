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

// World 表示单场对局的纯内存状态机（推演期间零数据库 I/O，唯一胜负条件为全歼对手）。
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

func (w *World) MarkSettled() (state GameState, shouldPersist bool) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.Winner == "" || w.Settled {
		return w.snapshotLocked(), false
	}
	w.Settled = true
	return w.snapshotLocked(), true
}

func (w *World) Surrender() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.Winner == "" {
		w.Winner = FactionRed
		w.WinReason = "蓝方主动收兵停战，本局按失利归档结算。"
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

	var blueUnits, redUnits int
	var blueStr, redStr float64
	units := make([]Unit, len(w.Units))
	for i, u := range w.Units {
		cp := u
		cp.Path = append([]Axial(nil), u.Path...)
		if u.BombardTarget != nil {
			t := *u.BombardTarget
			cp.BombardTarget = &t
		}
		units[i] = cp
		if u.Faction == FactionBlue {
			blueUnits++
			blueStr += u.Strength
		} else if u.Faction == FactionRed {
			redUnits++
			redStr += u.Strength
		}
	}

	events := make([]CombatEvent, len(w.Events))
	for i, e := range w.Events {
		cp := e
		cp.From = append([]Axial(nil), e.From...)
		events[i] = cp
	}

	logs := make([]string, len(w.Logs))
	copy(logs, w.Logs)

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
		BlueUnits:     blueUnits,
		RedUnits:      redUnits,
		BlueStrength:  int(math.Round(blueStr)),
		RedStrength:   int(math.Round(redStr)),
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

	if tpl.Range >= 2 && hasEnemyAtTarget && dist >= 2 && dist <= tpl.Range {
		tCopy := target
		u.BombardTarget = &tCopy
		u.Path = nil
		u.MoveProgress = 0
		u.MoveRequired = 0
		return
	}

	u.BombardTarget = nil
	path := w.planPathForUnit(*u, target, false)
	if len(path) == 0 {
		return
	}
	if len(u.Path) == 0 || u.Path[0] != path[0] {
		u.MoveProgress = 0
	}
	u.Path = path
	u.MoveRequired = HexMoveCost
}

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
	w.addLog(fmt.Sprintf("调整编制【%s】（%d 营，射程 %d，速度 %d，攻击 %.0f，防御 %.0f）",
		updated.Name, len(updated.Battalions), updated.Range, updated.Speed, updated.Attack, updated.Defense))
	return w.snapshotLocked(), nil
}

// planPathForUnit：友军可无限堆叠通行；当 avoidFriendlyCrowding=true（AI 战术寻路）时偏好绕开友军密集格以自动展开阵形。
func (w *World) planPathForUnit(u Unit, goal Axial, avoidFriendlyCrowding bool) []Axial {
	enemy := u.Faction.Enemy()
	return FindPath(
		u.Pos,
		goal,
		func(a Axial) bool { return w.tileAt(a) != nil },
		func(from, to Axial) int {
			cost := HexMoveCost
			if to != goal && len(w.unitsAt(to, enemy)) > 0 {
				cost += 24
			}
			if avoidFriendlyCrowding && to != goal {
				friendlyCnt := len(w.unitsAt(to, u.Faction))
				cost += friendlyCnt * 4
			}
			return cost
		},
	)
}

// Step 推进 1 个脉冲回合（1 秒 = 1 Tick）。
func (w *World) Step() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()

	if w.Winner != "" {
		return w.snapshotLocked()
	}

	w.Tick++
	w.Events = nil

	w.runRedAI()
	w.checkRangedStandoff()
	w.refreshStackPenalties()

	engaged := make(map[string]bool)
	w.resolveRangedBombardments(engaged)
	w.resolveMeleeCombats(engaged)
	w.pruneDestroyedUnits()
	w.resolveMovement(engaged)
	w.refreshStackPenalties()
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

func computeCasualties(attackPower, defensePower float64) float64 {
	if attackPower <= 0 {
		return 0
	}
	if attackPower <= defensePower {
		return math.Max(1.5, attackPower*0.12)
	}
	return math.Max(1.5, defensePower*0.12+(attackPower-defensePower)*0.36)
}

func (w *World) resolveRangedBombardments(engaged map[string]bool) {
	type bombardGroup struct {
		target         Axial
		shooters       []int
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

		var targetPos *Axial
		if u.BombardTarget != nil {
			d := HexDistance(u.Pos, *u.BombardTarget)
			if d >= 2 && d <= tpl.Range && len(w.unitsAt(*u.BombardTarget, u.Faction.Enemy())) > 0 {
				targetPos = u.BombardTarget
			} else {
				u.BombardTarget = nil
			}
		}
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
		defStackEff := StackEfficiency(len(defIndices))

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
			totalRangedAtk += shTpl.Attack * strRatio * sh.StackPenalty
			if !fromSet[sh.Pos] {
				fromSet[sh.Pos] = true
				fromList = append(fromList, sh.Pos)
			}
		}

		defStrRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * defStrRatio * defStackEff
		dmg := computeCasualties(totalRangedAtk, effDef)

		destroyedNow := 0
		for _, dIdx := range defIndices {
			dUnit := &w.Units[dIdx]
			engaged[dUnit.ID] = true
			hit := dmg * 0.35
			if dIdx == leadDefIdx {
				hit = dmg
			}
			prev := dUnit.Strength
			dUnit.Strength = math.Max(0, dUnit.Strength-hit)
			if prev > 0 && dUnit.Strength <= 0 {
				destroyedNow++
			}
		}

		msg := fmt.Sprintf("【远程轰击】%d 支火炮队跨格轰击 (%d,%d)，杀伤 %.0f 兵力",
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
		targetPos       Axial
		attackerFaction Faction
		attackers       []int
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

		flankBonus := 1.0 + 0.20*float64(len(fromPositions)-1)
		defTile := w.tileAt(c.targetPos)
		defStackEff := StackEfficiency(len(defIndices))

		leadDefIdx := defIndices[0]
		for _, idx := range defIndices[1:] {
			if w.Units[idx].Strength > w.Units[leadDefIdx].Strength {
				leadDefIdx = idx
			}
		}
		leadDef := &w.Units[leadDefIdx]
		leadDefTpl := w.Templates[leadDef.TemplateID]

		var totalAtkPower, totalAttDef float64
		for _, idx := range validAtt {
			att := &w.Units[idx]
			attTpl := w.Templates[att.TemplateID]
			strRatio := math.Max(0.25, att.Strength/math.Max(1, attTpl.MaxStrength))
			totalAtkPower += attTpl.Attack * strRatio * att.StackPenalty * flankBonus
			totalAttDef += attTpl.Defense * strRatio * att.StackPenalty
		}

		var totalDefFire float64
		for _, dIdx := range defIndices {
			dUnit := &w.Units[dIdx]
			engaged[dUnit.ID] = true
			dTpl := w.Templates[dUnit.TemplateID]
			dRatio := math.Max(0.25, dUnit.Strength/math.Max(1, dTpl.MaxStrength))
			totalDefFire += dTpl.Attack * dRatio * defStackEff
		}

		leadDefRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * leadDefRatio * defStackEff

		dmgToDef := computeCasualties(totalAtkPower, effDef)
		dmgToAtt := computeCasualties(totalDefFire, totalAttDef)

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

		perAttHit := dmgToAtt / float64(len(validAtt))
		for _, aIdx := range validAtt {
			att := &w.Units[aIdx]
			att.Strength = math.Max(0, att.Strength-perAttHit)
		}

		if len(w.unitsAt(c.targetPos, c.attackerFaction.Enemy())) == 0 {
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
					att.MoveRequired = HexMoveCost
				} else {
					att.MoveRequired = 0
				}
				advancedCount++
			}
			if advancedCount > 0 && defTile != nil {
				defTile.Controller = c.attackerFaction
			}
			msg := fmt.Sprintf("【突破全歼】%d 路部队全歼 (%d,%d) 守军并推进占格！",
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
				Summary:   fmt.Sprintf("近战 (%d,%d)：杀伤 %.0f / 反击战损 %.0f", defTile.Col, defTile.Row, dmgToDef, dmgToAtt),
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
			w.addLog(fmt.Sprintf("【战损通报】我方 %s 在 (%d,%d) 兵力耗尽覆没！", u.Name, col, row))
		} else {
			w.RedDestroyed++
			w.addLog(fmt.Sprintf("【歼敌战报】敌方 %s 在 (%d,%d) 被全歼！", u.Name, col, row))
		}
	}
	w.Units = alive
}

func (w *World) resolveMovement(engaged map[string]bool) {
	for i := range w.Units {
		u := &w.Units[i]
		if u.Strength <= 0 || engaged[u.ID] || len(u.Path) == 0 {
			continue
		}

		next := u.Path[0]
		if HexDistance(u.Pos, next) != 1 {
			goal := u.Path[len(u.Path)-1]
			u.Path = w.planPathForUnit(*u, goal, false)
			u.MoveProgress = 0
			if len(u.Path) == 0 {
				u.MoveRequired = 0
				continue
			}
			next = u.Path[0]
		}

		if len(w.unitsAt(next, u.Faction.Enemy())) > 0 {
			continue
		}

		tpl := w.Templates[u.TemplateID]
		u.MoveRequired = HexMoveCost
		u.MoveProgress += tpl.Speed

		if u.MoveProgress >= HexMoveCost {
			u.Pos = next
			u.MoveProgress -= HexMoveCost
			u.Path = u.Path[1:]
			if len(u.Path) > 0 {
				u.MoveRequired = HexMoveCost
			} else {
				u.MoveProgress = 0
				u.MoveRequired = 0
			}
			if tile := w.tileAt(next); tile != nil && tile.Controller != u.Faction {
				tile.Controller = u.Faction
			}
		}
	}
}

// checkVictory 唯一胜负条件：全歼敌方全部部队！
func (w *World) checkVictory() {
	blueAlive, redAlive := 0, 0
	for _, u := range w.Units {
		if u.Faction == FactionBlue {
			blueAlive++
		} else if u.Faction == FactionRed {
			redAlive++
		}
	}

	if redAlive == 0 && blueAlive == 0 {
		w.Winner = FactionRed
		w.WinReason = "双方同归于尽，无存活部队。"
		w.addLog(w.WinReason)
		return
	}
	if redAlive == 0 {
		w.Winner = FactionBlue
		w.WinReason = "敌军全部有生力量已被全歼，战役大捷！"
		w.addLog(w.WinReason)
		return
	}
	if blueAlive == 0 {
		w.Winner = FactionRed
		w.WinReason = "蓝方部队全部阵亡，战役失利。"
		w.addLog(w.WinReason)
	}
}

// runRedAI 全歼战术 AI：
// 1. 全图协同推进（无 5 格发呆限制）；
// 2. 集火评分：综合距离、残血收割优先级、以及敌方脆皮火炮高威胁度挑选目标；
// 3. 反堆叠分格包抄：近战部队自动预订目标周围不同的相邻进攻格，最大化 +20%/路 夹击加成并避免同格 -18% 堆叠惩罚；
// 4. 远程火炮拉扯（Kiting）：迫击炮若被蓝方贴脸到 1 格，优先后撤一步拉开 2 格安全射程再开火。
func (w *World) runRedAI() {
	var blueIndices []int
	for i := range w.Units {
		if w.Units[i].Faction == FactionBlue && w.Units[i].Strength > 0 {
			blueIndices = append(blueIndices, i)
		}
	}
	if len(blueIndices) == 0 {
		return
	}

	// 记录红方各格预计落位占用数，用于近战分格包抄与反堆叠
	slotLoad := make(map[Axial]int)
	for i := range w.Units {
		if w.Units[i].Faction == FactionRed && w.Units[i].Strength > 0 {
			slotLoad[w.Units[i].Pos]++
		}
	}

	scoreEnemy := func(from Axial, enemy Unit) float64 {
		eTpl := w.Templates[enemy.TemplateID]
		dist := HexDistance(from, enemy.Pos)
		hpRatio := enemy.Strength / math.Max(1, eTpl.MaxStrength)
		score := 120.0 - float64(dist*14) + (1.0-hpRatio)*45.0
		if eTpl.Range >= 2 {
			score += 22.0 // 优先切脆皮远程炮兵
		}
		if enemy.StackPenalty < 1.0 {
			score += 15.0 // 趁敌军堆叠受罚时重拳集火
		}
		return score
	}

	for i := range w.Units {
		u := &w.Units[i]
		if u.Faction != FactionRed || u.Strength <= 0 {
			continue
		}
		tpl := w.Templates[u.TemplateID]

		// ---------------- 远程部队逻辑（拉扯风筝 + 集火轰击） ----------------
		if tpl.Range >= 2 {
			// 检查是否被蓝方近战贴脸（dist == 1）
			var adjacentThreats []Axial
			for _, bIdx := range blueIndices {
				if HexDistance(u.Pos, w.Units[bIdx].Pos) == 1 {
					adjacentThreats = append(adjacentThreats, w.Units[bIdx].Pos)
				}
			}
			if len(adjacentThreats) > 0 {
				// 寻找远离所有贴脸敌军（距离 >= 2）且友军最少的后撤格拉扯一步
				var bestRetreat *Axial
				bestRetreatScore := -9999
				for _, nb := range u.Pos.Neighbors() {
					if w.tileAt(nb) == nil || len(w.unitsAt(nb, FactionBlue)) > 0 {
						continue
					}
					minDist := 999
					for _, th := range adjacentThreats {
						if d := HexDistance(nb, th); d < minDist {
							minDist = d
						}
					}
					if minDist < 2 {
						continue
					}
					sc := minDist*20 - slotLoad[nb]*15
					if sc > bestRetreatScore {
						bestRetreatScore = sc
						nbCopy := nb
						bestRetreat = &nbCopy
					}
				}
				if bestRetreat != nil {
					slotLoad[u.Pos]--
					slotLoad[*bestRetreat]++
					u.BombardTarget = nil
					if len(u.Path) == 0 || u.Path[0] != *bestRetreat {
						u.MoveProgress = 0
						u.Path = []Axial{*bestRetreat}
						u.MoveRequired = HexMoveCost
					}
					continue
				}
			}

			// 射程内挑选集火分最高的蓝方目标直接轰击
			var bestInRange *Axial
			bestInRangeScore := -999999.0
			for _, bIdx := range blueIndices {
				e := w.Units[bIdx]
				d := HexDistance(u.Pos, e.Pos)
				if d >= 2 && d <= tpl.Range {
					if sc := scoreEnemy(u.Pos, e); sc > bestInRangeScore {
						bestInRangeScore = sc
						p := e.Pos
						bestInRange = &p
					}
				}
			}
			if bestInRange != nil {
				u.BombardTarget = bestInRange
				u.Path = nil
				u.MoveProgress = 0
				u.MoveRequired = 0
				continue
			}

			// 射程外：向最高价值目标推进（带防拥挤寻路，进射程后 checkRangedStandoff 自动停步）
			var bestFar *Axial
			bestFarScore := -999999.0
			for _, bIdx := range blueIndices {
				e := w.Units[bIdx]
				if sc := scoreEnemy(u.Pos, e); sc > bestFarScore {
					bestFarScore = sc
					p := e.Pos
					bestFar = &p
				}
			}
			if bestFar != nil && (len(u.Path) == 0 || w.Tick%2 == 0) {
				u.BombardTarget = nil
				u.Path = w.planPathForUnit(*u, *bestFar, true)
				if len(u.Path) > 0 {
					u.MoveRequired = HexMoveCost
				}
			}
			continue
		}

		// ---------------- 近战部队逻辑（全图索敌 + 反堆叠分格包抄夹击） ----------------
		var targetPos *Axial
		bestScore := -999999.0
		for _, bIdx := range blueIndices {
			e := w.Units[bIdx]
			sc := scoreEnemy(u.Pos, e)
			// 高速突击营额外偏好切敌方远程火炮后排
			if tpl.Speed >= 5 && w.Templates[e.TemplateID].Range >= 2 {
				sc += 18.0
			}
			if sc > bestScore {
				bestScore = sc
				p := e.Pos
				targetPos = &p
			}
		}
		if targetPos == nil {
			continue
		}

		dist := HexDistance(u.Pos, *targetPos)
		if dist == 1 {
			// 已贴脸：若当前格堆叠了多支红军，且目标旁边有空的侧翼邻格（同时与自己相邻），横移一步散开打夹击！
			if slotLoad[u.Pos] > 1 {
				var flankStep *Axial
				for _, nb := range targetPos.Neighbors() {
					if w.tileAt(nb) == nil || HexDistance(u.Pos, nb) != 1 {
						continue
					}
					if len(w.unitsAt(nb, FactionBlue)) == 0 && slotLoad[nb] == 0 {
						nbCopy := nb
						flankStep = &nbCopy
						break
					}
				}
				if flankStep != nil {
					slotLoad[u.Pos]--
					slotLoad[*flankStep]++
					u.Path = []Axial{*flankStep, *targetPos}
					u.MoveRequired = HexMoveCost
					continue
				}
			}
			u.Path = []Axial{*targetPos}
			u.MoveProgress = 0
			u.MoveRequired = HexMoveCost
			continue
		}

		// 距离 > 1：为该近战单位在目标周围 6 个相邻格中挑选“最不拥挤 + 离自己最近”的包抄阵位
		if len(u.Path) > 0 && w.Tick%2 != 0 {
			continue
		}
		var bestSlot *Axial
		bestSlotCost := 999999
		for _, nb := range targetPos.Neighbors() {
			if w.tileAt(nb) == nil || len(w.unitsAt(nb, FactionBlue)) > 0 {
				continue
			}
			c := HexDistance(u.Pos, nb)*10 + slotLoad[nb]*35
			if c < bestSlotCost {
				bestSlotCost = c
				nbCopy := nb
				bestSlot = &nbCopy
			}
		}

		if bestSlot != nil {
			slotLoad[u.Pos]--
			slotLoad[*bestSlot]++
			path := w.planPathForUnit(*u, *bestSlot, true)
			path = append(path, *targetPos)
			if len(u.Path) == 0 || (len(path) > 0 && u.Path[0] != path[0]) {
				u.MoveProgress = 0
			}
			u.Path = path
			u.MoveRequired = HexMoveCost
		} else {
			path := w.planPathForUnit(*u, *targetPos, true)
			if len(path) > 0 {
				u.Path = path
				u.MoveRequired = HexMoveCost
			}
		}
	}
}
