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

// World 表示单场对局的纯内存状态机，针对 100v100 (200+ 部队) 配备 O(1) 扁平网格空间索引。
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
	PerSide         int // 每方开局兵力，用于胜负文案
	StartedAt       time.Time
	Tiles           []Tile
	Templates       map[UnitKind]UnitTemplate
	Units           []Unit
	Events          []CombatEvent
	Logs            []string
	rng             *mrand.PCG // 直接持有 PCG，避免 rand.Rand 的接口调用；Float64 构造与标准库一致
	tplInf, tplArt  UnitTemplate
	DisableVariance bool

	// O(1) 扁平网格索引（下标 = row*Cols + col），彻底消除高频 map 哈希与全量扫描
	blueCount []int
	redCount  []int
	blueUnits [][]int
	redUnits  [][]int

	pathScratch PathScratch // A* 复用内存，由 w.mu 保护
}

func newMatchID() string {
	var b [8]byte
	_, _ = crand.Read(b[:])
	return "m-" + hex.EncodeToString(b[:])
}

// float64 等价于 rand.Rand.Float64：取 Uint64 的低 53 位除以 2^53。
func (w *World) float64() float64 {
	return float64(w.rng.Uint64()<<11>>11) / (1 << 53)
}

// tplOf 按兵种取模板（数组式查表，替代热路径上以字符串为键的 map 查找）。
func (w *World) tplOf(k UnitKind) *UnitTemplate {
	if k == UnitInfantry {
		return &w.tplInf
	}
	return &w.tplArt
}

func (w *World) rollDamageFactor() float64 {
	if w.DisableVariance || w.rng == nil {
		return 1.0
	}
	return 0.90 + w.float64()*0.20
}

func (w *World) rollJitter(scale float64) float64 {
	if w.DisableVariance || w.rng == nil {
		return 0
	}
	return (w.float64()*2.0 - 1.0) * scale
}

func (w *World) gridIndex(pos Axial) int {
	col, row := AxialToOffset(pos)
	if col < 0 || col >= w.Cols || row < 0 || row >= w.Rows {
		return -1
	}
	return row*w.Cols + col
}

func (w *World) rebuildIndex() {
	n := w.Cols * w.Rows
	w.blueCount = make([]int, n)
	w.redCount = make([]int, n)
	w.blueUnits = make([][]int, n)
	w.redUnits = make([][]int, n)
}

// rebuildOccupancy 在 O(U + H) 内刷新全图空间占用表与同格堆叠攻击效率。
func (w *World) rebuildOccupancy() {
	n := w.Cols * w.Rows
	if len(w.blueCount) != n {
		w.rebuildIndex()
	}
	for i := 0; i < n; i++ {
		w.blueCount[i] = 0
		w.redCount[i] = 0
		w.blueUnits[i] = w.blueUnits[i][:0]
		w.redUnits[i] = w.redUnits[i][:0]
	}
	for i := range w.Units {
		if w.Units[i].Strength <= 0 {
			continue
		}
		idx := w.gridIndex(w.Units[i].Pos)
		if idx < 0 {
			continue
		}
		if w.Units[i].Faction == FactionBlue {
			w.blueCount[idx]++
			w.blueUnits[idx] = append(w.blueUnits[idx], i)
		} else {
			w.redCount[idx]++
			w.redUnits[idx] = append(w.redUnits[idx], i)
		}
	}
	for i := range w.Units {
		if w.Units[i].Strength <= 0 {
			w.Units[i].AttackPenalty = 1.0
			continue
		}
		idx := w.gridIndex(w.Units[i].Pos)
		if idx < 0 {
			w.Units[i].AttackPenalty = 1.0
			continue
		}
		if w.Units[i].Faction == FactionBlue {
			w.Units[i].AttackPenalty = StackAttackEfficiency(w.blueCount[idx])
		} else {
			w.Units[i].AttackPenalty = StackAttackEfficiency(w.redCount[idx])
		}
	}
}

func (w *World) tileAt(pos Axial) *Tile {
	idx := w.gridIndex(pos)
	if idx < 0 || idx >= len(w.Tiles) {
		return nil
	}
	return &w.Tiles[idx]
}

func (w *World) factionCountAt(pos Axial, faction Faction) int {
	idx := w.gridIndex(pos)
	if idx < 0 {
		return 0
	}
	if faction == FactionBlue {
		return w.blueCount[idx]
	}
	return w.redCount[idx]
}

func (w *World) unitsAt(pos Axial, faction Faction) []int {
	idx := w.gridIndex(pos)
	if idx < 0 {
		return nil
	}
	if faction == FactionBlue {
		return w.blueUnits[idx]
	}
	if faction == FactionRed {
		return w.redUnits[idx]
	}
	var both []int
	both = append(both, w.blueUnits[idx]...)
	both = append(both, w.redUnits[idx]...)
	return both
}

func (w *World) addLog(msg string) {
	entry := fmt.Sprintf("[T+%02d] %s", w.Tick, msg)
	w.Logs = append([]string{entry}, w.Logs...)
	if len(w.Logs) > 60 {
		w.Logs = w.Logs[:60]
	}
}

func (w *World) Snapshot() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.snapshotLocked()
}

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
	w.rebuildOccupancy()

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
		UnitsPerSide:  w.perSideCount(),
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

	w.rebuildOccupancy()

	idSet := make(map[string]bool, len(unitIDs))
	for _, id := range unitIDs {
		idSet[id] = true
	}

	ordered := 0
	var infIdx []int
	for i := range w.Units {
		u := &w.Units[i]
		if !idSet[u.ID] || u.Strength <= 0 {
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
		if u.Kind == UnitInfantry {
			infIdx = append(infIdx, i)
			continue
		}
		w.assignTargetLocked(u, target)
	}
	if len(infIdx) == 1 {
		w.assignTargetLocked(&w.Units[infIdx[0]], target)
	} else if len(infIdx) > 1 {
		w.assignGroupSlots(infIdx, target)
	}
	if ordered == 0 {
		return GameState{}, fmt.Errorf("未找到指定的存活部队")
	}
	return w.snapshotLocked(), nil
}

// GroupSlotCap 是一组步兵下同一命令时，每个目标格最多分配的连数；
// GroupAssaultRadius 是右键敌占格时，整组进攻的敌军范围（目标周围几格内的敌占格都算）。
const (
	GroupSlotCap       = 2
	GroupAssaultRadius = 3
)

// assignGroupSlots 一组步兵下同一命令时自动分散站位：按离目标由近到远，把各连分配到目标周围的不同格子
// （每格最多 GroupSlotCap 个连）。目标格有敌军时，紧挨目标的一圈会从多个方向同时进攻（吃夹击加成），
// 外圈的连在 2 格处用火力支援；目标格无敌军时，从目标格本身开始向外铺开。
func (w *World) assignGroupSlots(idxs []int, target Axial) {
	enemy := FactionRed
	enemyAt := w.factionCountAt(target, enemy) > 0
	type slot struct {
		pos    Axial
		load   int
		adj    bool
		attack Axial // adj 为真时：从这个格子进攻的敌占格
		pref   int   // 进攻格离玩家所点目标的距离（越近越优先）
	}
	need := (len(idxs) + GroupSlotCap - 1) / GroupSlotCap
	var slots []slot
	if enemyAt {
		// 进攻“那一片”：目标周围 GroupAssaultRadius 格内所有敌占格都是进攻对象，
		// 每个敌占格旁的空格都是一个进攻位置（同一个进攻位置只记第一次遇到的敌格）。
		seen := make(map[Axial]bool)
		for ring := 0; ring <= GroupAssaultRadius; ring++ {
			for dq := -ring; dq <= ring; dq++ {
				lo, hi := max(-ring, -dq-ring), min(ring, -dq+ring)
				for dr := lo; dr <= hi; dr++ {
					e := Axial{Q: target.Q + dq, R: target.R + dr}
					if HexDistance(target, e) != ring || w.factionCountAt(e, enemy) == 0 {
						continue
					}
					for _, nb := range e.Neighbors() {
						if seen[nb] || w.gridIndex(nb) < 0 || w.factionCountAt(nb, enemy) > 0 {
							continue
						}
						seen[nb] = true
						slots = append(slots, slot{pos: nb, adj: true, attack: e, pref: ring})
					}
				}
			}
		}
	}
	startRing := 0
	if enemyAt {
		startRing = GroupAssaultRadius + 1
	}
	for ring := startRing; len(slots) < need && ring <= 12; ring++ {
		for dq := -ring; dq <= ring; dq++ {
			lo, hi := max(-ring, -dq-ring), min(ring, -dq+ring)
			for dr := lo; dr <= hi; dr++ {
				p := Axial{Q: target.Q + dq, R: target.R + dr}
				if HexDistance(target, p) != ring || w.gridIndex(p) < 0 || w.factionCountAt(p, enemy) > 0 {
					continue
				}
				slots = append(slots, slot{pos: p, pref: ring})
			}
		}
	}
	if len(slots) == 0 {
		for _, i := range idxs {
			w.assignTargetLocked(&w.Units[i], target)
		}
		return
	}
	// 离目标近的连先挑格子
	order := append([]int(nil), idxs...)
	sort.SliceStable(order, func(a, b int) bool {
		return HexDistance(w.Units[order[a]].Pos, target) < HexDistance(w.Units[order[b]].Pos, target)
	})
	for _, i := range order {
		u := &w.Units[i]
		best, bestCost := -1, 1<<30
		for k := range slots {
			if slots[k].load >= GroupSlotCap {
				continue
			}
			if c := HexDistance(u.Pos, slots[k].pos)*10 + slots[k].load*15 + slots[k].pref*8; c < bestCost {
				best, bestCost = k, c
			}
		}
		if best < 0 { // 格子都满了：放进最空的那格
			for k := range slots {
				if best < 0 || slots[k].load < slots[best].load {
					best = k
				}
			}
		}
		slots[best].load++
		sl := slots[best]
		path := w.planPathWithCrowdWeight(*u, sl.pos, 0)
		if sl.adj {
			path = append(path, sl.attack)
		}
		u.BombardTarget = nil
		if len(path) == 0 {
			u.Path = nil
			u.MoveProgress = 0
			u.MoveRequired = 0
			continue
		}
		if len(u.Path) == 0 || u.Path[0] != path[0] {
			u.MoveProgress = 0
		}
		u.Path = path
		u.MoveRequired = HexMoveCost
	}
}

func (w *World) assignTargetLocked(u *Unit, target Axial) {
	tpl := w.tplOf(u.Kind)
	hasEnemyAtTarget := w.factionCountAt(target, u.Faction.Enemy()) > 0
	dist := HexDistance(u.Pos, target)

	if u.Kind == UnitArtillery && hasEnemyAtTarget && dist >= 2 && dist <= tpl.Range {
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

// planPathWithCrowdWeight 使用 O(1) 网格计数数组完成高速 A* 寻路。
func (w *World) planPathWithCrowdWeight(u Unit, goal Axial, crowdWeight int) []Axial {
	enemyCnt, ownCnt := w.redCount, w.blueCount
	if u.Faction == FactionRed {
		enemyCnt, ownCnt = w.blueCount, w.redCount
	}
	rot := 0
	if u.Faction == FactionRed {
		rot = 3
	}
	return w.pathScratch.FindPathCells(w.Cols, w.Rows, u.Pos, goal, enemyCnt, ownCnt, crowdWeight, rot)
}

// Step 推进 1 个脉冲回合（1 秒 = 1 Tick）。
func (w *World) Step() GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.advanceLocked()
	return w.snapshotLocked()
}

// Advance 连续推进至多 steps 个回合（一方全灭则提前停止），只在最后生成一次快照。
// 结果与逐回合调用 Step 并取最后一份快照完全一致，但省去中间快照的拷贝。
func (w *World) Advance(steps int) GameState {
	w.mu.Lock()
	defer w.mu.Unlock()
	for i := 0; i < steps; i++ {
		w.advanceLocked()
		if w.Winner != "" {
			break
		}
	}
	return w.snapshotLocked()
}

func (w *World) advanceLocked() {
	if w.Winner != "" {
		return
	}

	w.Tick++
	w.Events = nil
	w.rebuildOccupancy()

	if w.Mode == ModeEvE {
		w.runFactionAI(FactionBlue, w.BlueAI)
	}
	w.runFactionAI(FactionRed, w.RedAI)

	w.checkRangedStandoff()
	w.rebuildOccupancy()

	engaged := make(map[string]bool, len(w.Units))
	suppressed := make(map[string]bool)
	w.resolveRangedBombardments(engaged, suppressed)
	w.resolveMeleeCombats(engaged)
	w.pruneDestroyedUnits()
	w.rebuildOccupancy()
	w.resolveMovement(engaged, suppressed)
	w.rebuildOccupancy()
	w.checkVictory()
}

func (w *World) checkRangedStandoff() {
	for i := range w.Units {
		u := &w.Units[i]
		if u.Strength <= 0 || len(u.Path) == 0 {
			continue
		}
		tpl := w.tplOf(u.Kind)
		if u.Kind != UnitArtillery {
			continue
		}
		goal := u.Path[len(u.Path)-1]
		dist := HexDistance(u.Pos, goal)
		if dist >= 2 && dist <= tpl.Range && w.factionCountAt(goal, u.Faction.Enemy()) > 0 {
			gCopy := goal
			u.BombardTarget = &gCopy
			u.Path = nil
			u.MoveProgress = 0
			u.MoveRequired = 0
		}
	}
}

// LethalityFactor 是全局杀伤系数：所有伤害（炮击、步兵火力、近战）统一乘以它。
// 按 1 回合≈5 分钟，原数值下一个连从受伤到覆没中位数只要约 50 分钟，下调到 40%。
const LethalityFactor = 0.4

func computeCasualties(attackPower, defensePower float64) float64 {
	if attackPower <= 0 {
		return 0
	}
	if attackPower <= defensePower {
		return math.Max(1.5, attackPower*0.14) * LethalityFactor
	}
	return math.Max(1.5, defensePower*0.14+(attackPower-defensePower)*0.38) * LethalityFactor
}

// InfantryFireFactor 是步兵远程火力相对其近战攻击力的折扣。
const InfantryFireFactor = 0.5

// infantryFireTarget 返回步兵在 [2, rng] 格内最近的敌占格（同距取遍历序靠前者）；
// 若本回合即将在相邻格发起近战（下一步就是敌占相邻格），则不开火。
func (w *World) infantryFireTarget(u *Unit, rng int) *Axial {
	enemy := u.Faction.Enemy()
	if len(u.Path) > 0 && HexDistance(u.Pos, u.Path[0]) == 1 && w.factionCountAt(u.Path[0], enemy) > 0 {
		return nil
	}
	bestDist := 999
	var best Axial
	// 红方逆序扫描（相对偏移取反），与中心对称部署配合使双方取舍对称
	sgn := 1
	if u.Faction == FactionRed {
		sgn = -1
	}
	for dq0 := -rng; dq0 <= rng; dq0++ {
		lo, hi := max(-rng, -dq0-rng), min(rng, -dq0+rng)
		for dr0 := lo; dr0 <= hi; dr0++ {
			dq, dr := sgn*dq0, sgn*dr0
			p := Axial{Q: u.Pos.Q + dq, R: u.Pos.R + dr}
			d := HexDistance(u.Pos, p)
			if d < 2 || d > rng || d >= bestDist {
				continue
			}
			if w.factionCountAt(p, enemy) > 0 {
				bestDist = d
				best = p
			}
		}
	}
	if bestDist == 999 {
		return nil
	}
	return &best
}

// 被炮击命中的部队记入 suppressed（压制：本回合行军速度 -1），而不是 engaged（原地不动）。
func (w *World) resolveRangedBombardments(engaged, suppressed map[string]bool) {
	type bombardGroup struct {
		target         Axial
		shooters       []int
		shooterFaction Faction
		fire           bool // 步兵火力（射程 2 格内的压制射击，不使射手停步、威力打折）
	}
	groups := make(map[string]*bombardGroup)
	var keys []string

	for i := range w.Units {
		u := &w.Units[i]
		if u.Strength <= 0 {
			continue
		}
		tpl := w.tplOf(u.Kind)
		if tpl.Range < 2 {
			continue
		}

		isInf := u.Kind != UnitArtillery
		var targetPos *Axial
		if isInf {
			targetPos = w.infantryFireTarget(u, tpl.Range)
		} else if u.BombardTarget != nil {
			d := HexDistance(u.Pos, *u.BombardTarget)
			if d >= 2 && d <= tpl.Range && w.factionCountAt(*u.BombardTarget, u.Faction.Enemy()) > 0 {
				targetPos = u.BombardTarget
			} else {
				u.BombardTarget = nil
			}
		}
		if !isInf && targetPos == nil && len(u.Path) == 0 {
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

		if !isInf {
			engaged[u.ID] = true
		}
		key := fmt.Sprintf("%s:%d,%d", u.Faction, targetPos.Q, targetPos.R)
		if isInf {
			key += ":i"
		}
		g, ok := groups[key]
		if !ok {
			g = &bombardGroup{target: *targetPos, shooterFaction: u.Faction, fire: isInf}
			groups[key] = g
			keys = append(keys, key)
		}
		g.shooters = append(g.shooters, i)
	}

	// 同时开火：先按本阶段开始时的兵力算出每一轮齐射的伤害（随机数按键序抽取），再统一扣血。
	// 这样先结算的一方不会在同一回合里先打掉对方、让对方还不了手（否则蓝方因键序在前而占优）。
	// 炮击覆盖整格：格内每个存活的连都按自己的防御各吃一份伤害（惩罚堆叠）；
	// 步兵火力只打格内兵力最高的那个连。
	type hit struct {
		idx int
		dmg float64
	}
	type volley struct {
		g        *bombardGroup
		hits     []hit
		dmg      float64
		fromList []Axial
		col, row int
	}
	sort.Strings(keys)
	volleys := make([]volley, 0, len(keys))
	for _, key := range keys {
		g := groups[key]
		var aliveDefs []int
		for _, idx := range w.unitsAt(g.target, g.shooterFaction.Enemy()) {
			if w.Units[idx].Strength > 0 {
				aliveDefs = append(aliveDefs, idx)
			}
		}
		if len(aliveDefs) == 0 {
			continue
		}
		defTile := w.tileAt(g.target)

		leadDefIdx := aliveDefs[0]
		for _, idx := range aliveDefs[1:] {
			if w.Units[idx].Strength > w.Units[leadDefIdx].Strength {
				leadDefIdx = idx
			}
		}
		leadDef := &w.Units[leadDefIdx]
		leadDefTpl := w.tplOf(leadDef.Kind)

		// 远程火力逐门结算：每门炮（每个开火的连）单独与目标防御比、各算一份伤害再相加，
		// 而不是先把攻击力加总再比——否则集中的炮越多每门炮越“打得穿”，伤害随炮数超线性放大。
		var shotAtk []float64
		fromSet := make(map[Axial]bool)
		var fromList []Axial
		for _, sIdx := range g.shooters {
			sh := &w.Units[sIdx]
			shTpl := w.tplOf(sh.Kind)
			strRatio := math.Max(0.30, sh.Strength/math.Max(1, shTpl.MaxStrength))
			if g.fire {
				shotAtk = append(shotAtk, shTpl.Attack*strRatio*sh.AttackPenalty*InfantryFireFactor)
			} else {
				shotAtk = append(shotAtk, shTpl.Attack*strRatio*sh.AttackPenalty)
			}
			if !fromSet[sh.Pos] {
				fromSet[sh.Pos] = true
				fromList = append(fromList, sh.Pos)
			}
		}

		var hits []hit
		var total float64
		if g.fire {
			defStrRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
			effDef := leadDefTpl.Defense * defStrRatio
			sum := 0.0
			for _, a := range shotAtk {
				sum += computeCasualties(a, effDef)
			}
			dmg := sum * w.rollDamageFactor()
			hits = []hit{{idx: leadDefIdx, dmg: dmg}}
			total = dmg
		} else {
			factor := w.rollDamageFactor() // 一次齐射只抽一次随机浮动，整格共用
			for _, dIdx := range aliveDefs {
				d := &w.Units[dIdx]
				dTpl := w.tplOf(d.Kind)
				dStrRatio := math.Max(0.25, d.Strength/math.Max(1, dTpl.MaxStrength))
				effDef := dTpl.Defense * dStrRatio
				sum := 0.0
				for _, a := range shotAtk {
					sum += computeCasualties(a, effDef)
				}
				dmg := sum * factor
				hits = append(hits, hit{idx: dIdx, dmg: dmg})
				total += dmg
			}
		}
		volleys = append(volleys, volley{g: g, hits: hits, dmg: total, fromList: fromList, col: defTile.Col, row: defTile.Row})
	}

	for _, v := range volleys {
		g := v.g
		destroyedNow := 0
		for _, h := range v.hits {
			d := &w.Units[h.idx]
			if !g.fire {
				suppressed[d.ID] = true
			}
			prev := d.Strength
			d.Strength = math.Max(0, d.Strength-h.dmg)
			if prev > 0 && d.Strength <= 0 {
				destroyedNow++
			}
		}

		sideName := "蓝方"
		if g.shooterFaction == FactionRed {
			sideName = "红方"
		}
		msg := fmt.Sprintf("【%s炮击】%d 门炮轰击 (%d,%d)，杀伤 %.0f",
			sideName, len(g.shooters), v.col, v.row, v.dmg)
		if g.fire {
			msg = fmt.Sprintf("【%s火力】%d 个连齐射 (%d,%d)，杀伤 %.0f",
				sideName, len(g.shooters), v.col, v.row, v.dmg)
		}
		if destroyedNow > 0 {
			msg += fmt.Sprintf("（歼灭 %d 队！）", destroyedNow)
		}
		w.Events = append(w.Events, CombatEvent{
			Tick:      w.Tick,
			Kind:      "ranged",
			At:        g.target,
			From:      v.fromList,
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
		if w.factionCountAt(next, u.Faction.Enemy()) > 0 {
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

	// 同时结算：① 按本阶段开始时的兵力算出每处交战的双向伤害（随机数按键序抽取）；
	// ② 统一扣血；③ 再判断各处守军是否被清空并推进。避免键序在前的一方先打残对方。
	type clashResult struct {
		c             *meleeClash
		defIndices    []int
		validAtt      []int
		fromPositions []Axial
		lead          int
		dmgToDef      float64
		dmgToAtt      float64
		destroyedDef  int
	}
	sort.Strings(keys)
	results := make([]clashResult, 0, len(keys))
	for _, key := range keys {
		c := clashes[key]
		var defIndices []int
		for _, idx := range w.unitsAt(c.targetPos, c.attackerFaction.Enemy()) {
			if w.Units[idx].Strength > 0 {
				defIndices = append(defIndices, idx)
			}
		}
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

		leadDefIdx := defIndices[0]
		for _, idx := range defIndices[1:] {
			if w.Units[idx].Strength > w.Units[leadDefIdx].Strength {
				leadDefIdx = idx
			}
		}
		leadDef := &w.Units[leadDefIdx]
		leadDefTpl := w.tplOf(leadDef.Kind)

		var totalAtkPower, totalAttDef float64
		for _, idx := range validAtt {
			att := &w.Units[idx]
			attTpl := w.tplOf(att.Kind)
			strRatio := math.Max(0.25, att.Strength/math.Max(1, attTpl.MaxStrength))
			totalAtkPower += attTpl.Attack * strRatio * att.AttackPenalty * flankBonus
			totalAttDef += attTpl.Defense * strRatio
		}

		var totalDefFire float64
		for _, dIdx := range defIndices {
			dUnit := &w.Units[dIdx]
			engaged[dUnit.ID] = true
			dTpl := w.tplOf(dUnit.Kind)
			dRatio := math.Max(0.25, dUnit.Strength/math.Max(1, dTpl.MaxStrength))
			totalDefFire += dTpl.Attack * dRatio * dUnit.AttackPenalty
		}

		leadDefRatio := math.Max(0.25, leadDef.Strength/math.Max(1, leadDefTpl.MaxStrength))
		effDef := leadDefTpl.Defense * leadDefRatio

		dmgToDef := computeCasualties(totalAtkPower, effDef) * w.rollDamageFactor()
		dmgToAtt := computeCasualties(totalDefFire, totalAttDef) * w.rollDamageFactor()
		results = append(results, clashResult{
			c: c, defIndices: defIndices, validAtt: validAtt, fromPositions: fromPositions,
			lead: leadDefIdx, dmgToDef: dmgToDef, dmgToAtt: dmgToAtt,
		})
	}

	for k := range results {
		r := &results[k]
		leadDef := &w.Units[r.lead]
		prev := leadDef.Strength
		leadDef.Strength = math.Max(0, leadDef.Strength-r.dmgToDef)
		if prev > 0 && leadDef.Strength <= 0 {
			r.destroyedDef = 1
		}
		perAttHit := r.dmgToAtt / float64(len(r.validAtt))
		for _, aIdx := range r.validAtt {
			att := &w.Units[aIdx]
			att.Strength = math.Max(0, att.Strength-perAttHit)
		}
	}

	for k := range results {
		r := &results[k]
		c := r.c
		defTile := w.tileAt(c.targetPos)
		anyDefLeft := false
		for _, dIdx := range r.defIndices {
			if w.Units[dIdx].Strength > 0 {
				anyDefLeft = true
				break
			}
		}
		if !anyDefLeft {
			advancedCount := 0
			for _, aIdx := range r.validAtt {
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
				len(r.fromPositions), defTile.Col, defTile.Row)
			w.addLog(msg)
			w.Events = append(w.Events, CombatEvent{
				Tick:      w.Tick,
				Kind:      "melee",
				At:        c.targetPos,
				From:      r.fromPositions,
				Summary:   msg,
				Destroyed: r.destroyedDef,
			})
		} else {
			w.Events = append(w.Events, CombatEvent{
				Tick:      w.Tick,
				Kind:      "melee",
				At:        c.targetPos,
				From:      r.fromPositions,
				Summary:   fmt.Sprintf("近战 (%d,%d)：杀伤 %.0f / 反击 %.0f", defTile.Col, defTile.Row, r.dmgToDef, r.dmgToAtt),
				Destroyed: r.destroyedDef,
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

// resolveMovement 同时移动：敌方占用判断与重新寻路都基于本阶段开始时的占位，与单位处理先后无关；
// 同一回合敌我双方都要进入的同一空格，双方都不进（行军进度停在下回合刚好够的位置）。
func (w *World) resolveMovement(engaged, suppressed map[string]bool) {
	type move struct {
		i    int
		next Axial
		cell int
	}
	var moves []move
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

		if w.factionCountAt(next, u.Faction.Enemy()) > 0 {
			continue
		}

		tpl := w.tplOf(u.Kind)
		u.MoveRequired = HexMoveCost
		speed := tpl.Speed
		if suppressed[u.ID] {
			speed-- // 炮火压制：减速而不钉死（步兵 3→2，炮兵 2→1）
		}
		u.MoveProgress += speed
		if u.MoveProgress >= HexMoveCost {
			moves = append(moves, move{i: i, next: next, cell: w.gridIndex(next)})
		}
	}

	claim := make(map[int]uint8, len(moves))
	for _, m := range moves {
		if w.Units[m.i].Faction == FactionBlue {
			claim[m.cell] |= 1
		} else {
			claim[m.cell] |= 2
		}
	}
	for _, m := range moves {
		u := &w.Units[m.i]
		if claim[m.cell] == 3 {
			u.MoveProgress = HexMoveCost - w.tplOf(u.Kind).Speed
			continue
		}
		u.Pos = m.next
		u.MoveProgress -= HexMoveCost
		u.Path = u.Path[1:]
		if len(u.Path) > 0 {
			u.MoveRequired = HexMoveCost
		} else {
			u.MoveProgress = 0
			u.MoveRequired = 0
		}
		if tile := w.tileAt(m.next); tile != nil && tile.Controller != u.Faction {
			tile.Controller = u.Faction
		}
	}
}

// neighborsFor 返回按阵营定序的 6 个邻格：红方用蓝方顺序旋转 180°（西、西南、东南、东、东北、西北），
// 配合中心对称部署，使"同分取第一个"的决策对双方完全对称。
func neighborsFor(a Axial, f Faction) [6]Axial {
	nb := a.Neighbors()
	if f == FactionRed {
		return [6]Axial{nb[3], nb[4], nb[5], nb[0], nb[1], nb[2]}
	}
	return nb
}

func (w *World) perSideCount() int {
	if w.PerSide > 0 {
		return w.PerSide
	}
	return len(w.Units) / 2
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
		w.WinReason = fmt.Sprintf("蓝方【%s】全歼红方全部 %d 个连，赢得会战！", DoctrineName(w.BlueAI), w.perSideCount())
		if w.Mode == ModePvE {
			w.WinReason = fmt.Sprintf("蓝方全歼红方全部 %d 个连，赢得会战胜利！", w.perSideCount())
		}
		w.addLog(w.WinReason)
		return
	}
	if blueAlive == 0 {
		w.Winner = FactionRed
		w.WinReason = fmt.Sprintf("红方【%s】全歼蓝方全部 %d 个连，赢得会战！", DoctrineName(w.RedAI), w.perSideCount())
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
	densityBonus     float64 // 炮兵选目标时，目标格每多一个敌连的额外加分
	holdDefense      bool    // 机动防御：敌军未逼近己方炮阵前，步兵与炮兵原地待命
}

// 机动防御参数：炮兵目标格每多一个敌连的加分；待命判定半径（离己方炮阵中心几格内出现敌军就出击）；最长待命回合数。
const (
	CounterDensityBonus = 12.0
	CounterHoldRadius   = 12
	CounterHoldTicks    = 90
)

// 弱点突破参数：统计敌方局部兵力的半径、离己方中心距离的权重、突破口周围加分的扇区半径。
const (
	BreachRadius       = 3
	BreachDistWeight   = 4.0
	BreachSectorRadius = 2
)

func getDoctrineWeights(d AIDoctrine) doctrineWeights {
	switch d {
	case AISpearhead:
		return doctrineWeights{
			distPenalty:      9.0,
			woundedBonus:     28.0,
			artilleryBonus:   40.0,
			slotCrowdCost:    35,
			pathCrowdWeight:  4,
			focusSinglePoint: true, // 弱点突破：按敌方局部兵力找突破口
		}
	case AIDispersed:
		return doctrineWeights{
			distPenalty:     12.0,
			woundedBonus:    42.0,
			artilleryBonus:  24.0,
			slotCrowdCost:   85,
			pathCrowdWeight: 14,
		}
	case AICounter:
		return doctrineWeights{
			distPenalty:     13.0,
			woundedBonus:    48.0,
			artilleryBonus:  28.0,
			slotCrowdCost:   35,
			pathCrowdWeight: 4,
			protectOwnArt:   true,
			densityBonus:    CounterDensityBonus,
			holdDefense:     true,
		}
	case AIAttrition:
		return doctrineWeights{
			distPenalty:     15.0,
			woundedBonus:    88.0,
			artilleryBonus:  18.0,
			slotCrowdCost:   40,
			pathCrowdWeight: 5,
			protectOwnArt:   true,
		}
	default:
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

	// O(1) 扁平数组记录各格落位负载
	slotLoad := make([]int, w.Cols*w.Rows)
	for i := range w.Units {
		if w.Units[i].Faction == faction && w.Units[i].Strength > 0 {
			if idx := w.gridIndex(w.Units[i].Pos); idx >= 0 {
				slotLoad[idx]++
			}
		}
	}

	// 弱点突破：对每个敌军统计其周围 BreachRadius 格内的敌方总兵力，选“最薄弱且离己方中心近”的位置为突破口。
	var spearheadAnchor *Axial
	if cfg.focusSinglePoint {
		var sumQ, sumR, cnt int
		for i := range w.Units {
			if w.Units[i].Faction == faction && w.Units[i].Strength > 0 {
				sumQ += w.Units[i].Pos.Q
				sumR += w.Units[i].Pos.R
				cnt++
			}
		}
		// 四舍五入（而非向零截断），使中心在 180° 中心对称下也对称
		center := Axial{Q: int(math.Round(float64(sumQ) / float64(max(1, cnt)))), R: int(math.Round(float64(sumR) / float64(max(1, cnt))))}
		enemyStr := make([]float64, w.Cols*w.Rows)
		for _, eIdx := range enemyIndices {
			if c := w.gridIndex(w.Units[eIdx].Pos); c >= 0 {
				enemyStr[c] += w.Units[eIdx].Strength
			}
		}
		const rad = BreachRadius
		bestAnchorScore := -1e18
		for _, eIdx := range enemyIndices {
			e := &w.Units[eIdx]
			local := 0.0
			for dq := -rad; dq <= rad; dq++ {
				lo, hi := max(-rad, -dq-rad), min(rad, -dq+rad)
				for dr := lo; dr <= hi; dr++ {
					if c := w.gridIndex(Axial{Q: e.Pos.Q + dq, R: e.Pos.R + dr}); c >= 0 {
						local += enemyStr[c]
					}
				}
			}
			sc := -local - float64(HexDistance(center, e.Pos))*BreachDistWeight
			if sc > bestAnchorScore {
				bestAnchorScore = sc
				p := e.Pos
				spearheadAnchor = &p
			}
		}
	}

	// 为保护己方炮阵预先计算炮阵中心，把 O(U * Art) 降为 O(U)
	var artCenter Axial
	hasOwnArt := len(ownArtPositions) > 0
	if hasOwnArt {
		var sq, sr int
		for _, ap := range ownArtPositions {
			sq += ap.Q
			sr += ap.R
		}
		artCenter = Axial{Q: int(math.Round(float64(sq) / float64(len(ownArtPositions)))), R: int(math.Round(float64(sr) / float64(len(ownArtPositions))))}
	}

	// 机动防御：开战 CounterHoldTicks 回合内，若没有敌军进入己方炮阵 CounterHoldRadius 格内，就原地待命
	holding := false
	if cfg.holdDefense && w.Tick <= CounterHoldTicks && hasOwnArt {
		holding = true
		for _, eIdx := range enemyIndices {
			if HexDistance(w.Units[eIdx].Pos, artCenter) <= CounterHoldRadius {
				holding = false
				break
			}
		}
	}

	// 敌军紧凑视图：把与"打分点"无关的各项预先算好（浮点运算顺序与原 scoreEnemy 完全一致，
	// 未命中的加项为 0，x+0.0 恒等于 x），热循环只剩距离、一次随机抖动和三次加法。
	type enemyView struct {
		pos           Axial
		q, r, s       int
		wound         float64
		art, anc, prt float64
		dens          float64 // 炮兵用：目标格扎堆加分
	}
	enemies := make([]enemyView, len(enemyIndices))
	for k, eIdx := range enemyIndices {
		e := &w.Units[eIdx]
		eTpl := w.tplOf(e.Kind)
		hpRatio := e.Strength / math.Max(1, eTpl.MaxStrength)
		ev := enemyView{pos: e.Pos, q: e.Pos.Q, r: e.Pos.R, s: -e.Pos.Q - e.Pos.R}
		ev.wound = (1.0 - hpRatio) * cfg.woundedBonus
		if e.Kind == UnitArtillery {
			ev.art = cfg.artilleryBonus
		}
		if spearheadAnchor != nil && HexDistance(e.Pos, *spearheadAnchor) <= BreachSectorRadius {
			ev.anc = 65.0
		}
		if cfg.protectOwnArt && hasOwnArt {
			artDist := HexDistance(artCenter, e.Pos)
			if artDist <= 5 {
				ev.prt = float64(6-artDist) * 18.0
			} else if artDist > 9 {
				ev.prt = -(float64(artDist-9) * 9.0)
			}
		}
		ev.dens = float64(max(0, w.factionCountAt(e.Pos, enemyFaction)-1)) * cfg.densityBonus
		enemies[k] = ev
	}
	variance := !w.DisableVariance && w.rng != nil
	scoreEnemy := func(uq, ur, us int, ev *enemyView) float64 {
		dq, dr, ds := uq-ev.q, ur-ev.r, us-ev.s
		if dq < 0 {
			dq = -dq
		}
		if dr < 0 {
			dr = -dr
		}
		if ds < 0 {
			ds = -ds
		}
		jit := 0.0
		if variance {
			jit = (w.float64()*2.0 - 1.0) * 2.5
		}
		score := 160.0 - float64((dq+dr+ds)/2)*cfg.distPenalty + ev.wound + jit
		score += ev.art
		score += ev.anc
		score += ev.prt
		return score
	}

	// ord：单位在己方内部的序号，用于错峰重寻路（若用全局下标，红方下标整体偏移 100，会与蓝方错开一拍）
	ord := -1
	for i := range w.Units {
		u := &w.Units[i]
		if u.Faction != faction || u.Strength <= 0 {
			continue
		}
		ord++
		tpl := w.tplOf(u.Kind)
		uIdx := w.gridIndex(u.Pos)

		// ---------------- 普通炮兵（射程 10 格） ----------------
		if u.Kind == UnitArtillery {
			var adjacentThreats []Axial
			for _, nb := range u.Pos.Neighbors() {
				if w.factionCountAt(nb, enemyFaction) > 0 {
					adjacentThreats = append(adjacentThreats, nb)
				}
			}
			if len(adjacentThreats) > 0 {
				var bestRetreat *Axial
				bestRetreatScore := -9999
				for _, nb := range neighborsFor(u.Pos, faction) {
					nbIdx := w.gridIndex(nb)
					if nbIdx < 0 || w.factionCountAt(nb, enemyFaction) > 0 {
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
					sc := minDist*20 - slotLoad[nbIdx]*22
					if sc > bestRetreatScore {
						bestRetreatScore = sc
						nbCopy := nb
						bestRetreat = &nbCopy
					}
				}
				if bestRetreat != nil {
					if uIdx >= 0 {
						slotLoad[uIdx]--
					}
					if rIdx := w.gridIndex(*bestRetreat); rIdx >= 0 {
						slotLoad[rIdx]++
					}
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
			uq, ur, us := u.Pos.Q, u.Pos.R, -u.Pos.Q-u.Pos.R
			for k := range enemies {
				e := &enemies[k]
				d := HexDistance(u.Pos, e.pos)
				if d >= 2 && d <= tpl.Range {
					if sc := scoreEnemy(uq, ur, us, e) + e.dens; sc > bestInRangeScore {
						bestInRangeScore = sc
						p := e.pos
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
			for k := range enemies {
				e := &enemies[k]
				if sc := scoreEnemy(uq, ur, us, e); sc > bestFarScore {
					bestFarScore = sc
					p := e.pos
					bestFar = &p
				}
			}
			// 按部队下标错峰重寻路（(w.Tick + i) % 3 == 0），把 200 部队并发 A* 负载均摊为 1/3！
			if bestFar != nil && !holding && (len(u.Path) == 0 || (w.Tick+ord)%3 == 0) {
				u.BombardTarget = nil
				u.Path = w.planPathWithCrowdWeight(*u, *bestFar, max(4, cfg.pathCrowdWeight))
				if len(u.Path) > 0 {
					u.MoveRequired = HexMoveCost
				}
			}
			continue
		}

		// ---------------- 普通步兵（射程 2） ----------------
		if holding {
			u.Path = nil
			u.MoveProgress = 0
			u.MoveRequired = 0
			continue
		}
		var targetPos *Axial
		bestScore := -999999.0
		uq, ur, us := u.Pos.Q, u.Pos.R, -u.Pos.Q-u.Pos.R
		for k := range enemies {
			e := &enemies[k]
			if sc := scoreEnemy(uq, ur, us, e); sc > bestScore {
				bestScore = sc
				p := e.pos
				targetPos = &p
			}
		}
		if targetPos == nil {
			continue
		}

		dist := HexDistance(u.Pos, *targetPos)
		if dist == 1 {
			if uIdx >= 0 && slotLoad[uIdx] > 1 {
				var flankStep *Axial
				for _, nb := range neighborsFor(*targetPos, faction) {
					nbIdx := w.gridIndex(nb)
					if nbIdx < 0 || HexDistance(u.Pos, nb) != 1 {
						continue
					}
					if w.factionCountAt(nb, enemyFaction) == 0 && slotLoad[nbIdx] == 0 {
						nbCopy := nb
						flankStep = &nbCopy
						break
					}
				}
				if flankStep != nil {
					slotLoad[uIdx]--
					slotLoad[w.gridIndex(*flankStep)]++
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

		// 错峰重规划路径（(w.Tick + i) % 3 == 0），无路径的单位则立即寻路
		if len(u.Path) > 0 && (w.Tick+ord)%3 != 0 {
			continue
		}
		var bestSlot *Axial
		bestSlotCost := 999999.0
		for _, nb := range neighborsFor(*targetPos, faction) {
			nbIdx := w.gridIndex(nb)
			if nbIdx < 0 || w.factionCountAt(nb, enemyFaction) > 0 {
				continue
			}
			c := float64(HexDistance(u.Pos, nb)*10+slotLoad[nbIdx]*cfg.slotCrowdCost) + w.rollJitter(1.8)
			if c < bestSlotCost {
				bestSlotCost = c
				nbCopy := nb
				bestSlot = &nbCopy
			}
		}

		if bestSlot != nil {
			if uIdx >= 0 {
				slotLoad[uIdx]--
			}
			slotLoad[w.gridIndex(*bestSlot)]++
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
