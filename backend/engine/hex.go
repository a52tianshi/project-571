package engine

import (
	"container/heap"
)

// Axial 表示尖顶（Pointy-Top）六角格的轴向坐标 (Q, R)。
// 隐含第三坐标 S = -Q - R。
type Axial struct {
	Q int `json:"q"`
	R int `json:"r"`
}

// OffsetToAxial 将奇行右偏（odd-r）矩形网格坐标 (col, row) 转为轴向坐标。
// 这样地图在屏幕上呈规整矩形战区，而底层距离与邻格运算保持纯正轴向代数。
func OffsetToAxial(col, row int) Axial {
	q := col - (row-(row&1))/2
	return Axial{Q: q, R: row}
}

// AxialToOffset 将轴向坐标还原为 (col, row) 矩形网格坐标。
func AxialToOffset(a Axial) (col, row int) {
	col = a.Q + (a.R-(a.R&1))/2
	row = a.R
	return col, row
}

var axialDirs = [6]Axial{
	{Q: +1, R: 0},  // 东 (E)
	{Q: +1, R: -1}, // 东北 (NE)
	{Q: 0, R: -1},  // 西北 (NW)
	{Q: -1, R: 0},  // 西 (W)
	{Q: -1, R: +1}, // 西南 (SW)
	{Q: 0, R: +1},  // 东南 (SE)
}

// Neighbors 返回六角格周围 6 个相邻坐标。
func (a Axial) Neighbors() [6]Axial {
	var out [6]Axial
	for i, d := range axialDirs {
		out[i] = Axial{Q: a.Q + d.Q, R: a.R + d.R}
	}
	return out
}

func absInt(x int) int {
	if x < 0 {
		return -x
	}
	return x
}

// HexDistance 计算两个六角格之间的最短格数距离。
func HexDistance(a, b Axial) int {
	dq := absInt(a.Q - b.Q)
	dr := absInt(a.R - b.R)
	ds := absInt((-a.Q - a.R) - (-b.Q - b.R))
	return (dq + dr + ds) / 2
}

type pathNode struct {
	pos      Axial
	g        int
	f        int
	index    int
	cameFrom *pathNode
}

type priorityQueue []*pathNode

func (pq priorityQueue) Len() int           { return len(pq) }
func (pq priorityQueue) Less(i, j int) bool { return pq[i].f < pq[j].f }
func (pq priorityQueue) Swap(i, j int) {
	pq[i], pq[j] = pq[j], pq[i]
	pq[i].index = i
	pq[j].index = j
}
func (pq *priorityQueue) Push(x any) {
	n := x.(*pathNode)
	n.index = len(*pq)
	*pq = append(*pq, n)
}
func (pq *priorityQueue) Pop() any {
	old := *pq
	n := len(old)
	item := old[n-1]
	old[n-1] = nil
	item.index = -1
	*pq = old[:n-1]
	return item
}

// FindPath 使用 A* 计算从 start 到 goal 的行军/进攻路线（不含起点，含终点）。
// stepCost 返回进入目标格的机动代价；若不可通行则返回 <= 0。
func FindPath(start, goal Axial, exists func(Axial) bool, stepCost func(from, to Axial) int) []Axial {
	if start == goal || !exists(start) || !exists(goal) {
		return nil
	}
	pq := &priorityQueue{}
	heap.Init(pq)
	startNode := &pathNode{pos: start, g: 0, f: HexDistance(start, goal)}
	heap.Push(pq, startNode)

	bestG := map[Axial]int{start: 0}

	for pq.Len() > 0 {
		curr := heap.Pop(pq).(*pathNode)
		if curr.pos == goal {
			var rev []Axial
			for p := curr; p != nil && p.pos != start; p = p.cameFrom {
				rev = append(rev, p.pos)
			}
			for i, j := 0, len(rev)-1; i < j; i, j = i+1, j-1 {
				rev[i], rev[j] = rev[j], rev[i]
			}
			return rev
		}
		if curr.g > bestG[curr.pos] {
			continue
		}
		for _, next := range curr.pos.Neighbors() {
			if !exists(next) {
				continue
			}
			cost := stepCost(curr.pos, next)
			if cost <= 0 {
				continue
			}
			ng := curr.g + cost
			if prev, seen := bestG[next]; !seen || ng < prev {
				bestG[next] = ng
				heap.Push(pq, &pathNode{
					pos:      next,
					g:        ng,
					f:        ng + HexDistance(next, goal)*2,
					cameFrom: curr,
				})
			}
		}
	}
	return nil
}
