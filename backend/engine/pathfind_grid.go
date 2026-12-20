package engine

// PathScratch 复用 A* 寻路的全部临时内存（节点池、开放表、最优代价表），
// 避免 100v100 每回合上百次寻路反复分配 map 与节点对象。
// 非并发安全：由 World 在持锁状态下独占使用。
type PathScratch struct {
	stamp []uint32 // stamp[i] == gen 表示 bestG[i] 在本次寻路中有效
	bestG []int32
	gen   uint32
	nodes []gridNode
	open  []int32 // 小根堆，元素为 nodes 下标；排序与堆算法与 container/heap 完全一致
}

type gridNode struct {
	pos      Axial
	g        int32
	f        int32
	cameFrom int32 // -1 表示起点
}

func (s *PathScratch) less(a, b int32) bool { return s.nodes[a].f < s.nodes[b].f }

func (s *PathScratch) push(n int32) {
	s.open = append(s.open, n)
	j := len(s.open) - 1
	for {
		i := (j - 1) / 2
		if i == j || !s.less(s.open[j], s.open[i]) {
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
		if j2 := j1 + 1; j2 < n && s.less(s.open[j2], s.open[j1]) {
			j = j2
		}
		if !s.less(s.open[j], s.open[i]) {
			break
		}
		s.open[i], s.open[j] = s.open[j], s.open[i]
		i = j
	}
	item := s.open[n]
	s.open = s.open[:n]
	return item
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
