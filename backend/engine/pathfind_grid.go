package engine

// PathScratch 复用 A* 寻路的全部临时内存（节点池、开放表、最优代价表），
// 避免 100v100 每回合上百次寻路反复分配 map 与节点对象。
// 非并发安全：由 World 在持锁状态下独占使用。
type PathScratch struct {
	stamp []uint32 // stamp[i] == gen 表示 bestG[i] 在本次寻路中有效
	bestG []int32
	gen   uint32
	nodes []gridNode
	// FindPathCells 用的静态网格表（按 cols×rows 懒建）
	gridCols, gridRows int
	cq, cr, cs         []int32
	nbr                []int32
	open               []heapItem // 小根堆；排序与堆算法与 container/heap 完全一致（f 缓存在堆项里，免去间接访问）
}

type heapItem struct{ f, n int32 }

type gridNode struct {
	pos      Axial
	cell     int32 // FindPathCells 使用
	g        int32
	f        int32
	cameFrom int32 // -1 表示起点
}

func (s *PathScratch) push(n int32) {
	s.open = append(s.open, heapItem{f: s.nodes[n].f, n: n})
	j := len(s.open) - 1
	for {
		i := (j - 1) / 2
		if i == j || !(s.open[j].f < s.open[i].f) {
			break
		}
		s.open[i], s.open[j] = s.open[j], s.open[i]
		j = i
	}
}

func (s *PathScratch) pop() int32 {
	n := len(s.open) - 1
	s.open[0], s.open[n] = s.open[n], s.open[0]
	i := 0
	for {
		j1 := 2*i + 1
		if j1 >= n || j1 < 0 {
			break
		}
		j := j1
		if j2 := j1 + 1; j2 < n && s.open[j2].f < s.open[j1].f {
			j = j2
		}
		if !(s.open[j].f < s.open[i].f) {
			break
		}
		s.open[i], s.open[j] = s.open[j], s.open[i]
		i = j
	}
	item := s.open[n]
	s.open = s.open[:n]
	return item.n
}

func (s *PathScratch) reset(cells int) {
	if len(s.stamp) != cells {
		s.stamp = make([]uint32, cells)
		s.bestG = make([]int32, cells)
		s.gen = 0
	}
	s.gen++
	if s.gen == 0 { // 回绕：清零重来
		for i := range s.stamp {
			s.stamp[i] = 0
		}
		s.gen = 1
	}
	s.nodes = s.nodes[:0]
	s.open = s.open[:0]
}

func gridCell(pos Axial, cols, rows int) int {
	col, row := AxialToOffset(pos)
	if col < 0 || col >= cols || row < 0 || row >= rows {
		return -1
	}
	return row*cols + col
}

// FindPathGrid 是 FindPath 在 cols×rows 矩形战场上的零分配版本：
// 搜索顺序、启发函数（H×2）、同分时的出堆次序均与 FindPath 保持一致，因此给出相同路径。
func (s *PathScratch) FindPathGrid(cols, rows int, start, goal Axial, stepCost func(from, to Axial) int) []Axial {
	startCell := gridCell(start, cols, rows)
	goalCell := gridCell(goal, cols, rows)
	if start == goal || startCell < 0 || goalCell < 0 {
		return nil
	}
	s.reset(cols * rows)

	s.nodes = append(s.nodes, gridNode{pos: start, g: 0, f: int32(HexDistance(start, goal)), cameFrom: -1})
	s.push(0)
	s.stamp[startCell] = s.gen
	s.bestG[startCell] = 0

	for len(s.open) > 0 {
		ci := s.pop()
		curr := s.nodes[ci]
		if curr.pos == goal {
			length := 0
			for p := ci; p >= 0 && s.nodes[p].pos != start; p = s.nodes[p].cameFrom {
				length++
			}
			path := make([]Axial, length)
			p := ci
			for k := length - 1; k >= 0; k-- {
				path[k] = s.nodes[p].pos
				p = s.nodes[p].cameFrom
			}
			return path
		}
		cc := gridCell(curr.pos, cols, rows)
		if s.stamp[cc] == s.gen && curr.g > s.bestG[cc] {
			continue
		}
		for _, next := range curr.pos.Neighbors() {
			nc := gridCell(next, cols, rows)
			if nc < 0 {
				continue
			}
			cost := stepCost(curr.pos, next)
			if cost <= 0 {
				continue
			}
			ng := curr.g + int32(cost)
			if s.stamp[nc] != s.gen || ng < s.bestG[nc] {
				s.stamp[nc] = s.gen
				s.bestG[nc] = ng
				s.nodes = append(s.nodes, gridNode{
					pos:      next,
					g:        ng,
					f:        ng + int32(HexDistance(next, goal)*2),
					cameFrom: ci,
				})
				s.push(int32(len(s.nodes) - 1))
			}
		}
	}
	return nil
}

// ensureGrid 预计算 cols×rows 战场每格的轴向坐标与 6 个邻格（顺序同 Axial.Neighbors，越界为 -1），
// 使 A* 全程在格下标上运算，不再做坐标换算与边界判断。
func (s *PathScratch) ensureGrid(cols, rows int) {
	if s.gridCols == cols && s.gridRows == rows && len(s.cq) == cols*rows {
		return
	}
	n := cols * rows
	s.cq = make([]int32, n)
	s.cr = make([]int32, n)
	s.cs = make([]int32, n)
	s.nbr = make([]int32, n*6)
	for row := 0; row < rows; row++ {
		for col := 0; col < cols; col++ {
			idx := row*cols + col
			a := OffsetToAxial(col, row)
			s.cq[idx], s.cr[idx], s.cs[idx] = int32(a.Q), int32(a.R), int32(-a.Q-a.R)
			for k, nb := range a.Neighbors() {
				s.nbr[idx*6+k] = int32(gridCell(nb, cols, rows))
			}
		}
	}
	s.gridCols, s.gridRows = cols, rows
}

func abs32(x int32) int32 {
	if x < 0 {
		return -x
	}
	return x
}

// FindPathCells 与 FindPathGrid 给出完全相同的路径，但步进代价直接由两张占位计数表算出：
// 进入非终点格时，敌方占用 +24，己方占用 +crowd×己方数；基础代价 HexMoveCost。
// rot 为邻格遍历的起始偏移（0 或 3）：红方用 3，相当于把方向顺序旋转 180°。
func (s *PathScratch) FindPathCells(cols, rows int, start, goal Axial, enemyCnt, ownCnt []int, crowd int, rot int) []Axial {
	startCell := gridCell(start, cols, rows)
	goalCell := gridCell(goal, cols, rows)
	if start == goal || startCell < 0 || goalCell < 0 {
		return nil
	}
	s.ensureGrid(cols, rows)
	s.reset(cols * rows)

	gq, gr, gs := s.cq[goalCell], s.cr[goalCell], s.cs[goalCell]
	h := func(cell int32) int32 {
		return (abs32(s.cq[cell]-gq) + abs32(s.cr[cell]-gr) + abs32(s.cs[cell]-gs)) / 2
	}

	s.nodes = append(s.nodes, gridNode{cell: int32(startCell), g: 0, f: h(int32(startCell)), cameFrom: -1})
	s.push(0)
	s.stamp[startCell] = s.gen
	s.bestG[startCell] = 0
	goalC := int32(goalCell)

	for len(s.open) > 0 {
		ci := s.pop()
		curr := s.nodes[ci]
		if curr.cell == goalC {
			length := 0
			for p := ci; p >= 0 && s.nodes[p].cameFrom >= 0; p = s.nodes[p].cameFrom {
				length++
			}
			path := make([]Axial, length)
			p := ci
			for k := length - 1; k >= 0; k-- {
				c := s.nodes[p].cell
				path[k] = Axial{Q: int(s.cq[c]), R: int(s.cr[c])}
				p = s.nodes[p].cameFrom
			}
			return path
		}
		if s.stamp[curr.cell] == s.gen && curr.g > s.bestG[curr.cell] {
			continue
		}
		base := int(curr.cell) * 6
		for kk := 0; kk < 6; kk++ {
			nc := s.nbr[base+(kk+rot)%6]
			if nc < 0 {
				continue
			}
			cost := int32(HexMoveCost)
			if nc != goalC {
				if enemyCnt[nc] > 0 {
					cost += 24
				}
				if crowd > 0 {
					cost += int32(ownCnt[nc] * crowd)
				}
			}
			ng := curr.g + cost
			if s.stamp[nc] != s.gen || ng < s.bestG[nc] {
				s.stamp[nc] = s.gen
				s.bestG[nc] = ng
				s.nodes = append(s.nodes, gridNode{cell: nc, g: ng, f: ng + h(nc)*2, cameFrom: ci})
				s.push(int32(len(s.nodes) - 1))
			}
		}
	}
	return nil
}
