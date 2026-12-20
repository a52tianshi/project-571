package engine

import "container/heap"

type supplyNode struct {
	pos    Axial
	supply int
	index  int
}

type maxSupplyHeap []*supplyNode

func (h maxSupplyHeap) Len() int           { return len(h) }
func (h maxSupplyHeap) Less(i, j int) bool { return h[i].supply > h[j].supply }
func (h maxSupplyHeap) Swap(i, j int) {
	h[i], h[j] = h[j], h[i]
	h[i].index = i
	h[j].index = j
}
func (h *maxSupplyHeap) Push(x any) {
	n := x.(*supplyNode)
	n.index = len(*h)
	*h = append(*h, n)
}
func (h *maxSupplyHeap) Pop() any {
	old := *h
	n := len(old)
	item := old[n-1]
	old[n-1] = nil
	item.index = -1
	*h = old[:n-1]
	return item
}

// RecomputeSupply 计算双方在全图的补给投射：
// 1. 补给只能从己方后方主补给源（SupplyRoot）出发，沿己方受控且无敌军占据的地块传播；
// 2. 若前线枢纽城镇（TerrainDepot）与主补给源之间有不间断的己方控制走廊连通，该枢纽将作为前线二级补给站把补给拉升至 90；
// 3. 敌军控制区（ZOC：敌军相邻格且无己方部队驻守掩护）会额外干扰补给线（衰减 +18），一旦唯一交通线被敌军穿插踩断，包围圈内部队补给立即归零（“包饺子”）。
func (w *World) RecomputeSupply() {
	blueMap := w.computeFactionSupply(FactionBlue)
	redMap := w.computeFactionSupply(FactionRed)

	for i := range w.Tiles {
		pos := w.Tiles[i].Pos
		w.Tiles[i].SupplyBlue = blueMap[pos]
		w.Tiles[i].SupplyRed = redMap[pos]
	}
	for i := range w.Units {
		pos := w.Units[i].Pos
		if w.Units[i].Faction == FactionBlue {
			w.Units[i].Supply = blueMap[pos]
		} else {
			w.Units[i].Supply = redMap[pos]
		}
	}
}

func (w *World) computeFactionSupply(faction Faction) map[Axial]int {
	enemy := faction.Enemy()

	// 第一步：BFS 找出所有与己方后方 SupplyRoot 保持陆路连通的己方地块（用于判定前线枢纽是否没被切断）。
	connected := make(map[Axial]bool)
	var queue []Axial
	for _, t := range w.Tiles {
		if t.SupplyRoot == faction && t.Controller == faction && w.unitAt(t.Pos, enemy) == nil {
			connected[t.Pos] = true
			queue = append(queue, t.Pos)
		}
	}
	for len(queue) > 0 {
		curr := queue[0]
		queue = queue[1:]
		for _, nb := range curr.Neighbors() {
			tile := w.tileAt(nb)
			if tile == nil || connected[nb] {
				continue
			}
			if tile.Controller != faction || w.unitAt(nb, enemy) != nil {
				continue
			}
			connected[nb] = true
			queue = append(queue, nb)
		}
	}

	// 第二步：Dijkstra 从主补给源（100）及已连通的前线枢纽城镇（90）向外辐射补给。
	best := make(map[Axial]int)
	pq := &maxSupplyHeap{}
	heap.Init(pq)

	for _, t := range w.Tiles {
		if !connected[t.Pos] {
			continue
		}
		seed := 0
		if t.SupplyRoot == faction {
			seed = 100
		} else if t.Terrain == TerrainDepot {
			seed = 90
		}
		if seed > 0 {
			best[t.Pos] = seed
			heap.Push(pq, &supplyNode{pos: t.Pos, supply: seed})
		}
	}

	for pq.Len() > 0 {
		curr := heap.Pop(pq).(*supplyNode)
		if curr.supply < best[curr.pos] {
			continue
		}
		for _, nb := range curr.pos.Neighbors() {
			tile := w.tileAt(nb)
			if tile == nil || tile.Controller != faction || w.unitAt(nb, enemy) != nil {
				continue
			}
			cost := TerrainSpecs[tile.Terrain].SupplyCost
			// 若该格处于敌军相邻 ZOC 且无己方部队驻防护路，补给运输受敌军袭扰额外衰减。
			if w.unitAt(nb, faction) == nil && w.hasAdjacentUnit(nb, enemy) {
				cost += 18
			}
			nextSupply := curr.supply - cost
			if nextSupply <= 0 {
				continue
			}
			if nextSupply > best[nb] {
				best[nb] = nextSupply
				heap.Push(pq, &supplyNode{pos: nb, supply: nextSupply})
			}
		}
	}
	return best
}

func (w *World) hasAdjacentUnit(pos Axial, faction Faction) bool {
	for _, nb := range pos.Neighbors() {
		if w.unitAt(nb, faction) != nil {
			return true
		}
	}
	return false
}
