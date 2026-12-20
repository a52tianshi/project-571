package engine

import (
	crand "crypto/rand"
	"encoding/hex"
	"fmt"
	"math"
	mrand "math/rand/v2"
	"sort"
	"sync"
	"time"
)

// World 表示单场对局的纯内存状态机。
type World struct {
	mu              sync.Mutex
	MatchID         string
	Mode            GameMode
	BlueAI          AIDoctrine
	RedAI           AIDoctrine
	ScenarioTitle   string
	ScenarioDesc    string
	Cols            int
	Rows            int
	Tick            int
	Winner          Faction
	WinReason       string
	Settled         bool
	BlueLost        int
	RedDestroyed    int
	StartedAt       time.Time
	Tiles           []Tile
	tileIndex       map[Axial]int
	Templates       map[UnitKind]UnitTemplate
	Units           []Unit
	Events          []CombatEvent
	Logs            []string
	rng             *mrand.Rand
	DisableVariance bool // 仅用于需要精确比对无随机伤害的单元测试
}

func newMatchID() string {
	var b [8]byte
	_, _ = crand.Read(b[:])
	return "m-" + hex.EncodeToString(b[:])
}

func (w *World) rollDamageFactor() float64 {
	if w.DisableVariance || w.rng == nil {
		return 1.0
	}
	// ±10% 战场伤害随机浮动（0.90 ~ 1.10），让每局交锋走势自然分化但仍由战术主导
	return 0.90 + w.rng.Float64()*0.20
}

func (w *World) rollJitter(scale float64) float64 {
	if w.DisableVariance || w.rng == nil {
		return 0
	}
	return (w.rng.Float64()*2.0 - 1.0) * scale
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
		w.Units[i].AttackPenalty = StackAttackEfficiency(counts[w.Units[i].Pos])
	}
}

func (w *World) addLog(msg string) {
	entry := fmt.Sprintf("[T+%02d] %s", w.Tick, msg)
	w.Logs = append([]string{entry}, w.Logs...)
	if len(w.Logs) > 50 {
		w.Logs = w.Logs[:50]
	}
}

func (w *World) Snapshot() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.snapshotLocked()
}

// SetDoctrines 允许在对局中或开局前随时热切换蓝红双方的 AI 战术流派。
func (w *World) SetDoctrines(blueAI, redAI AIDoctrine) GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	if blueAI != "" {
		w.BlueAI = NormalizeDoctrine(blueAI, w.BlueAI)
	}
	if redAI != "" {
		w.RedAI = NormalizeDoctrine(redAI, w.RedAI)
	}
	if w.Mode == ModeEvE {
		w.addLog(fmt.Sprintf("战术流派更新：蓝方【%s】 vs 红方【%s】", DoctrineName(w.BlueAI), DoctrineName(w.RedAI)))
	} else {
		w.addLog(fmt.Sprintf("红方 AI 战术切换为：【%s】", DoctrineName(w.RedAI)))
	}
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
		w.WinReason = "蓝方主动收兵停战，本局结束。"
		w.addLog(w.WinReason)
	}
	return w.snapshotLocked()
}

func (w *World) snapshotLocked() GameState {
	w.refreshStackPenalties()

	tiles := make([]Tile, len(w.Tiles))
	copy(tiles, w.Tiles)

	templates := make(map[UnitKind]UnitTemplate, len(w.Templates))
	for k, v := range w.Templates {
		templates[k] = v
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
		Mode:          w.Mode,
		BlueAI:        w.BlueAI,
		RedAI:         w.RedAI,
		Doctrines:     AllDoctrines(),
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

	if w.Mode == ModeEvE {
		return GameState{}, fmt.Errorf("当前为 AI vs AI 观战模式，部队由双方 AI 自动指挥")
	}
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
	tpl := w.Templates[u.Kind]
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
	path := w.planPathWithCrowdWeight(*u, target, 0)
	if len(path) == 0 {
		return
	}
	if len(u.Path) == 0 || u.Path[0] != path[0] {
		u.MoveProgress = 0
	}
	u.Path = path
	u.MoveRequired = HexMoveCost
}

func (w *World) planPathWithCrowdWeight(u Unit, goal Axial, crowdWeight int) []Axial {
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
			if crowdWeight > 0 && to != goal {
				friendlyCnt := len(w.unitsAt(to, u.Faction))
				cost += friendlyCnt * crowdWeight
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

	if w.Mode == ModeEvE {
		w.runFactionAI(FactionBlue, w.BlueAI)
	}
	w.runFactionAI(FactionRed, w.RedAI)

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
		tpl := w.Templates[u.Kind]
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
		return math.Max(1.5, attackPower*0.14)
	}
	return math.Max(1.5, defensePower*0.14+(attackPower-defensePower)*0.38)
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
		tpl := w.Templates[u.Kind]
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

		leadDefIdx := defIndices[0]
		for _, idx := range defIndices[1:] {
			if w.Units[idx].Strength > w.Units[leadDefIdx].Strength {
				leadDefIdx = idx
			}
		}
		leadDef := &w.Units[leadDefIdx]
		leadDefTpl := w.Templates[leadDef.Kind]

		var totalRangedAtk float64
		fromSet := make(map[Axial]bool)
		var fromList []Axial
		for _, sIdx := range g.shooters {
			sh := &w.Units[sIdx]
			shTpl := w.Templates[sh.Kind]
			strRatio := math.Max(0.30, sh.Strength/math.Max(1, shTpl.MaxStrength))
			totalRangedAtk += shTpl.Attack * strRatio * sh.AttackPenalty
			if !fromSet[sh.Pos] {
				fromSet[sh.Pos] = true
				fromList = append(fromList, sh.Pos)
			}
		}

		defStrRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * defStrRatio
		dmg := computeCasualties(totalRangedAtk, effDef) * w.rollDamageFactor()

		engaged[leadDef.ID] = true
		prev := leadDef.Strength
		leadDef.Strength = math.Max(0, leadDef.Strength-dmg)
		destroyedNow := 0
		if prev > 0 && leadDef.Strength <= 0 {
			destroyedNow = 1
		}

		sideName := "蓝方"
		if g.shooterFaction == FactionRed {
			sideName = "红方"
		}
		msg := fmt.Sprintf("【%s炮击】%d 门炮兵轰击 (%d,%d)，杀伤 %.0f",
			sideName, len(g.shooters), defTile.Col, defTile.Row, dmg)
		if destroyedNow > 0 {
			msg += "（歼灭 1 队！）"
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

		leadDefIdx := defIndices[0]
		for _, idx := range defIndices[1:] {
			if w.Units[idx].Strength > w.Units[leadDefIdx].Strength {
				leadDefIdx = idx
			}
		}
		leadDef := &w.Units[leadDefIdx]
		leadDefTpl := w.Templates[leadDef.Kind]

		var totalAtkPower, totalAttDef float64
		for _, idx := range validAtt {
			att := &w.Units[idx]
			attTpl := w.Templates[att.Kind]
			strRatio := math.Max(0.25, att.Strength/math.Max(1, attTpl.MaxStrength))
			totalAtkPower += attTpl.Attack * strRatio * att.AttackPenalty * flankBonus
			totalAttDef += attTpl.Defense * strRatio
		}

		var totalDefFire float64
		for _, dIdx := range defIndices {
			dUnit := &w.Units[dIdx]
			engaged[dUnit.ID] = true
			dTpl := w.Templates[dUnit.Kind]
			dRatio := math.Max(0.25, dUnit.Strength/math.Max(1, dTpl.MaxStrength))
			totalDefFire += dTpl.Attack * dRatio * dUnit.AttackPenalty
		}

		leadDefRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * leadDefRatio

		dmgToDef := computeCasualties(totalAtkPower, effDef) * w.rollDamageFactor()
		dmgToAtt := computeCasualties(totalDefFire, totalAttDef) * w.rollDamageFactor()

		prev := leadDef.Strength
		leadDef.Strength = math.Max(0, leadDef.Strength-dmgToDef)
		destroyedDef := 0
		if prev > 0 && leadDef.Strength <= 0 {
			destroyedDef = 1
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
			msg := fmt.Sprintf("【突破夺格】%d 路步兵清空 (%d,%d) 守军并推进！",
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
				Summary:   fmt.Sprintf("近战 (%d,%d)：杀伤 %.0f / 反击 %.0f", defTile.Col, defTile.Row, dmgToDef, dmgToAtt),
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
			w.addLog(fmt.Sprintf("【蓝方战损】%s 在 (%d,%d) 覆没！", u.Name, col, row))
		} else {
			w.RedDestroyed++
			w.addLog(fmt.Sprintf("【红方战损】%s 在 (%d,%d) 被全歼！", u.Name, col, row))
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
			u.Path = w.planPathWithCrowdWeight(*u, goal, 0)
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

		tpl := w.Templates[u.Kind]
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
		w.WinReason = "双方同归于尽，场上无存活部队。"
		w.addLog(w.WinReason)
		return
	}
	if redAlive == 0 {
		w.Winner = FactionBlue
		w.WinReason = fmt.Sprintf("蓝方【%s】全歼红方全部 24 支部队，赢得会战！", DoctrineName(w.BlueAI))
		if w.Mode == ModePvE {
			w.WinReason = "蓝方全歼红方全部 24 支部队，赢得会战胜利！"
		}
		w.addLog(w.WinReason)
		return
	}
	if blueAlive == 0 {
		w.Winner = FactionRed
		w.WinReason = fmt.Sprintf("红方【%s】全歼蓝方全部 24 支部队，赢得会战！", DoctrineName(w.RedAI))
		w.addLog(w.WinReason)
	}
}

type doctrineWeights struct {
	distPenalty      float64
	woundedBonus     float64
	artilleryBonus   float64
	slotCrowdCost    int
	pathCrowdWeight  int
	protectOwnArt    bool
	focusSinglePoint bool
}

func getDoctrineWeights(d AIDoctrine) doctrineWeights {
	switch d {
	case AISpearhead:
		// 集中突破·直扑炮兵：不惧同格堆叠，全军抱团锁死主攻点强行撕裂阵线直扑敌方炮兵
		return doctrineWeights{
			distPenalty:      9.0,
			woundedBonus:     28.0,
			artilleryBonus:   105.0,
			slotCrowdCost:    5,
			pathCrowdWeight:  0,
			focusSinglePoint: true,
		}
	case AIDispersed:
		// 严禁堆叠·扇形包抄：极度厌恶同格堆叠，宁绕大外圈也要分格散开打 100% 攻效 + 多路夹击
		return doctrineWeights{
			distPenalty:     12.0,
			woundedBonus:    42.0,
			artilleryBonus:  24.0,
			slotCrowdCost:   85,
			pathCrowdWeight: 14,
		}
	case AIAttrition:
		// 稳扎护炮·集火残血：步兵围绕己方炮兵结成防线拦截突前敌军，极高权重集火秒残血
		return doctrineWeights{
			distPenalty:     15.0,
			woundedBonus:    88.0,
			artilleryBonus:  18.0,
			slotCrowdCost:   40,
			pathCrowdWeight: 5,
			protectOwnArt:   true,
		}
	default: // AIBalanced
		return doctrineWeights{
			distPenalty:     13.0,
			woundedBonus:    48.0,
			artilleryBonus:  28.0,
			slotCrowdCost:   35,
			pathCrowdWeight: 4,
		}
	}
}

func (w *World) runFactionAI(faction Faction, doctrine AIDoctrine) {
	cfg := getDoctrineWeights(doctrine)
	enemyFaction := faction.Enemy()

	var enemyIndices []int
	var ownArtPositions []Axial
	for i := range w.Units {
		if w.Units[i].Strength <= 0 {
			continue
		}
		if w.Units[i].Faction == enemyFaction {
			enemyIndices = append(enemyIndices, i)
		} else if w.Units[i].Faction == faction && w.Units[i].Kind == UnitArtillery {
			ownArtPositions = append(ownArtPositions, w.Units[i].Pos)
		}
	}
	if len(enemyIndices) == 0 {
		return
	}

	slotLoad := make(map[Axial]int)
	for i := range w.Units {
		if w.Units[i].Faction == faction && w.Units[i].Strength > 0 {
			slotLoad[w.Units[i].Pos]++
		}
	}

	// 若为【集中突破·直扑炮兵】流派，先选出一个全军共享的主突破锚点（优先挑选敌方存活炮兵；若敌炮兵已死光则挑残血敌军）
	var spearheadAnchor *Axial
	if cfg.focusSinglePoint {
		bestAnchorScore := -999999.0
		// 取己方存活部队的平均中心作为距离参考
		var sumQ, sumR, cnt int
		for i := range w.Units {
			if w.Units[i].Faction == faction && w.Units[i].Strength > 0 {
				sumQ += w.Units[i].Pos.Q
				sumR += w.Units[i].Pos.R
				cnt++
			}
		}
		center := Axial{Q: sumQ / max(1, cnt), R: sumR / max(1, cnt)}
		for _, eIdx := range enemyIndices {
			e := w.Units[eIdx]
			eTpl := w.Templates[e.Kind]
			hpRatio := e.Strength / math.Max(1, eTpl.MaxStrength)
			sc := 150.0 - float64(HexDistance(center, e.Pos))*8.0 + (1.0-hpRatio)*35.0
			if e.Kind == UnitArtillery {
				sc += 140.0
			}
			if sc > bestAnchorScore {
				bestAnchorScore = sc
				p := e.Pos
				spearheadAnchor = &p
			}
		}
	}

	scoreEnemy := func(from Axial, enemy Unit) float64 {
		eTpl := w.Templates[enemy.Kind]
		dist := HexDistance(from, enemy.Pos)
		hpRatio := enemy.Strength / math.Max(1, eTpl.MaxStrength)
		score := 140.0 - float64(dist)*cfg.distPenalty + (1.0-hpRatio)*cfg.woundedBonus + w.rollJitter(2.5)
		if enemy.Kind == UnitArtillery {
			score += cfg.artilleryBonus
		}
		if spearheadAnchor != nil && enemy.Pos == *spearheadAnchor {
			score += 65.0 // 全军协同向主突破口靠拢猛攻
		}
		if cfg.protectOwnArt && len(ownArtPositions) > 0 {
			minArtDist := 999
			for _, ap := range ownArtPositions {
				if d := HexDistance(ap, enemy.Pos); d < minArtDist {
					minArtDist = d
				}
			}
			if minArtDist <= 3 {
				score += float64(4-minArtDist) * 26.0 // 优先拦截逼近己方炮阵的敌军！
			} else if minArtDist > 6 {
				score -= float64(minArtDist-6) * 10.0 // 不轻易脱离己方炮兵掩护孤军深入
			}
		}
		return score
	}

	for i := range w.Units {
		u := &w.Units[i]
		if u.Faction != faction || u.Strength <= 0 {
			continue
		}
		tpl := w.Templates[u.Kind]

		// ---------------- 普通炮兵（射程 3） ----------------
		if tpl.Range >= 2 {
			var adjacentThreats []Axial
			for _, eIdx := range enemyIndices {
				if HexDistance(u.Pos, w.Units[eIdx].Pos) == 1 {
					adjacentThreats = append(adjacentThreats, w.Units[eIdx].Pos)
				}
			}
			if len(adjacentThreats) > 0 {
				var bestRetreat *Axial
				bestRetreatScore := -9999
				for _, nb := range u.Pos.Neighbors() {
					if w.tileAt(nb) == nil || len(w.unitsAt(nb, enemyFaction)) > 0 {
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
					sc := minDist*20 - slotLoad[nb]*22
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

			var bestInRange *Axial
			bestInRangeScore := -999999.0
			for _, eIdx := range enemyIndices {
				e := w.Units[eIdx]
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

			var bestFar *Axial
			bestFarScore := -999999.0
			for _, eIdx := range enemyIndices {
				e := w.Units[eIdx]
				if sc := scoreEnemy(u.Pos, e); sc > bestFarScore {
					bestFarScore = sc
					p := e.Pos
					bestFar = &p
				}
			}
			if bestFar != nil && (len(u.Path) == 0 || w.Tick%2 == 0) {
				u.BombardTarget = nil
				u.Path = w.planPathWithCrowdWeight(*u, *bestFar, max(4, cfg.pathCrowdWeight))
				if len(u.Path) > 0 {
					u.MoveRequired = HexMoveCost
				}
			}
			continue
		}

		// ---------------- 普通步兵（射程 1） ----------------
		var targetPos *Axial
		bestScore := -999999.0
		for _, eIdx := range enemyIndices {
			e := w.Units[eIdx]
			if sc := scoreEnemy(u.Pos, e); sc > bestScore {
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
			// 非集中突破流派在同格拥挤时会主动横移展开；集中突破流派则直接原地强攻不耽误回合！
			if !cfg.focusSinglePoint && slotLoad[u.Pos] > 1 {
				var flankStep *Axial
				for _, nb := range targetPos.Neighbors() {
					if w.tileAt(nb) == nil || HexDistance(u.Pos, nb) != 1 {
						continue
					}
					if len(w.unitsAt(nb, enemyFaction)) == 0 && slotLoad[nb] == 0 {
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

		if len(u.Path) > 0 && w.Tick%2 != 0 {
			continue
		}
		var bestSlot *Axial
		bestSlotCost := 999999.0
		for _, nb := range targetPos.Neighbors() {
			if w.tileAt(nb) == nil || len(w.unitsAt(nb, enemyFaction)) > 0 {
				continue
			}
			c := float64(HexDistance(u.Pos, nb)*10+slotLoad[nb]*cfg.slotCrowdCost) + w.rollJitter(1.8)
			if c < bestSlotCost {
				bestSlotCost = c
				nbCopy := nb
				bestSlot = &nbCopy
			}
		}

		if bestSlot != nil {
			slotLoad[u.Pos]--
			slotLoad[*bestSlot]++
			path := w.planPathWithCrowdWeight(*u, *bestSlot, cfg.pathCrowdWeight)
			path = append(path, *targetPos)
			if len(u.Path) == 0 || (len(path) > 0 && u.Path[0] != path[0]) {
				u.MoveProgress = 0
			}
			u.Path = path
			u.MoveRequired = HexMoveCost
		} else {
			path := w.planPathWithCrowdWeight(*u, *targetPos, cfg.pathCrowdWeight)
			if len(path) > 0 {
				u.Path = path
				u.MoveRequired = HexMoveCost
			}
		}
	}
}
