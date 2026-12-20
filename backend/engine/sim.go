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
	Mode          GameMode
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
	Templates     map[UnitKind]UnitTemplate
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

	// AI 决策：人机模式仅运行红方 AI；AI 对决模式（EvE）蓝红双方同步运行战术 AI！
	if w.Mode == ModeEvE {
		w.runFactionAI(FactionBlue)
	}
	w.runFactionAI(FactionRed)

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

// computeCasualties 攻防伤害分段公式：
// 防御以内的攻击造成 0.14 常规消耗，超出防御的溢出火力造成 0.38 突破杀伤。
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
			// 堆叠仅衰减发射方的攻击力！
			totalRangedAtk += shTpl.Attack * strRatio * sh.AttackPenalty
			if !fromSet[sh.Pos] {
				fromSet[sh.Pos] = true
				fromList = append(fromList, sh.Pos)
			}
		}

		// 防御力完全不受同格堆叠惩罚影响！且无额外溅射扣血。
		defStrRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * defStrRatio
		dmg := computeCasualties(totalRangedAtk, effDef)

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
		msg := fmt.Sprintf("【%s炮击】%d 支炮兵轰击 (%d,%d)，杀伤 %.0f 兵力",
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
			// 堆叠仅降低攻击力，攻方自身防御力不变！
			totalAtkPower += attTpl.Attack * strRatio * att.AttackPenalty * flankBonus
			totalAttDef += attTpl.Defense * strRatio
		}

		var totalDefFire float64
		for _, dIdx := range defIndices {
			dUnit := &w.Units[dIdx]
			engaged[dUnit.ID] = true
			dTpl := w.Templates[dUnit.Kind]
			dRatio := math.Max(0.25, dUnit.Strength/math.Max(1, dTpl.MaxStrength))
			// 守方若同格堆叠，其反击攻击力同样受 AttackPenalty 衰减！
			totalDefFire += dTpl.Attack * dRatio * dUnit.AttackPenalty
		}

		// 守方防御力不受同格堆叠惩罚影响！
		leadDefRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * leadDefRatio

		dmgToDef := computeCasualties(totalAtkPower, effDef)
		dmgToAtt := computeCasualties(totalDefFire, totalAttDef)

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
		w.WinReason = "蓝方全歼红方全部 24 支部队，赢得会战胜利！"
		w.addLog(w.WinReason)
		return
	}
	if blueAlive == 0 {
		w.Winner = FactionRed
		w.WinReason = "红方全歼蓝方全部 24 支部队，赢得会战胜利！"
		w.addLog(w.WinReason)
	}
}

// runFactionAI 通用阵营战术 AI（供 PvE 红方，以及 AI vs AI 模式下蓝红双边共同使用）：
// - 全图索敌，按距离 + 残血优先收割 + 优先打击脆皮炮兵评分；
// - 步兵自动预订目标周围不同的相邻进攻格，避免同格堆叠掉攻击力，并形成多向夹击；
// - 炮兵若被近战贴脸到 1 格则优先后撤拉扯，射程内集火轰击，射程外保持队形跟进。
func (w *World) runFactionAI(faction Faction) {
	enemyFaction := faction.Enemy()
	var enemyIndices []int
	for i := range w.Units {
		if w.Units[i].Faction == enemyFaction && w.Units[i].Strength > 0 {
			enemyIndices = append(enemyIndices, i)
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

	scoreEnemy := func(from Axial, enemy Unit) float64 {
		eTpl := w.Templates[enemy.Kind]
		dist := HexDistance(from, enemy.Pos)
		hpRatio := enemy.Strength / math.Max(1, eTpl.MaxStrength)
		score := 130.0 - float64(dist*13) + (1.0-hpRatio)*48.0
		if eTpl.Range >= 2 {
			score += 24.0 // 优先切敌方普通炮兵
		}
		return score
	}

	for i := range w.Units {
		u := &w.Units[i]
		if u.Faction != faction || u.Strength <= 0 {
			continue
		}
		tpl := w.Templates[u.Kind]

		// ---------------- 普通炮兵（射程 3）：拉扯风筝 + 集火轰击 ----------------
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
					sc := minDist*20 - slotLoad[nb]*18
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
				u.Path = w.planPathForUnit(*u, *bestFar, true)
				if len(u.Path) > 0 {
					u.MoveRequired = HexMoveCost
				}
			}
			continue
		}

		// ---------------- 普通步兵（射程 1）：分格展开战线 + 多路包抄 ----------------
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
			if slotLoad[u.Pos] > 1 {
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
		bestSlotCost := 999999
		for _, nb := range targetPos.Neighbors() {
			if w.tileAt(nb) == nil || len(w.unitsAt(nb, enemyFaction)) > 0 {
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
