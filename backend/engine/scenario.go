package engine

import (
	crand "crypto/rand"
	"encoding/binary"
	"fmt"
	"math"
	mrand "math/rand/v2"
	"time"
)

func randomSeedPair() (uint64, uint64) {
	var buf [16]byte
	_, _ = crand.Read(buf[:])
	s1 := binary.LittleEndian.Uint64(buf[:8])
	s2 := binary.LittleEndian.Uint64(buf[8:])
	if s1 == 0 && s2 == 0 {
		s1 = uint64(time.Now().UnixNano())
		s2 = 571
	}
	return s1, s2
}

// 地图留白（单位：格，1 格约 0.5 km）。炮兵射程 10 格，所以开局两军之间要远大于 10 格，
// 让双方有一段机动、接敌、炮兵抢射程的过程；南北走廊留给迂回包抄。
const (
	FrontGapCols   = 24 // 基础地图：两军前沿之间的接敌带
	FlankRows      = 6  // 基础地图：南北各留的包抄走廊行数
	RearMarginCols = 6  // 基础地图：东西两端炮线后方的空地
	// MapScale：在基础地图上把长、宽各放大的倍数。阵型大小不变，多出的行平分给南北走廊，
	// 后方空地同样放大，其余列全部加到两军之间的接敌带。
	MapScale = 2
)

// DefaultUnitsPerSide 是标准会战的每方兵力（80 步兵连 + 20 炮兵连）。
const DefaultUnitsPerSide = 100

// MaxUnitsPerSide 限制可配置规模的上限，防止一次请求拖垮服务端内存与单步耗时。
const MaxUnitsPerSide = 2500

// NewBattleScenario 创建标准 100 vs 100 师级会战沙盘（32×24 六角格，全场 200 个连）。
// 每个牌子 = 1 个连（步兵连 / 炮兵连）；格宽约 500 m，一回合约 5 分钟。
func NewBattleScenario(mode GameMode, blueAI, redAI AIDoctrine) *World {
	return NewScaledScenario(mode, blueAI, redAI, DefaultUnitsPerSide)
}

// EchelonName 按每方连数给出相当的建制层级（1 个连约 100~150 人；粗略经验值）：
// ≤40 连约一个团，≤150 连约一个师，≤500 连约一个军，更多则为集团军级。
func EchelonName(perSide int) string {
	switch {
	case perSide <= 40:
		return "团级"
	case perSide <= 150:
		return "师级"
	case perSide <= 500:
		return "军级"
	default:
		return "集团军级"
	}
}

// scenarioLayout 依据每方兵力推导棋盘与阵型：
// 部署带 depRows 行（100 时为 20），步兵占若干纵深列，炮兵在其后占若干列；
// 南北各留 FlankRows 行包抄走廊，两军之间留 FrontGapCols 列接敌带，东西各留 RearMarginCols 列后方空地。
type scenarioLayout struct {
	perSide, inf, art         int
	depRows, infCols, artCols int
	cols, rows                int
	rearCols, flankRows       int // 放大后实际的后方空地列数、南北走廊行数
}

func newScenarioLayout(perSide int) scenarioLayout {
	if perSide < 10 {
		perSide = 10
	}
	if perSide > MaxUnitsPerSide {
		perSide = MaxUnitsPerSide
	}
	art := perSide / 5
	inf := perSide - art
	depRows := int(math.Round(20 * math.Sqrt(float64(perSide)/DefaultUnitsPerSide)))
	if depRows < 4 {
		depRows = 4
	}
	// 行数必须为偶数：奇数行右移半格的六角格只有在偶数行时才能做精确的 180° 中心对称部署。
	if depRows%2 == 1 {
		depRows++
	}
	infCols := (inf + depRows - 1) / depRows
	artCols := (art + depRows - 1) / depRows
	baseCols := 2*(RearMarginCols+artCols+infCols) + FrontGapCols
	baseRows := depRows + 2*FlankRows
	rows := baseRows * MapScale
	return scenarioLayout{
		perSide: perSide, inf: inf, art: art,
		depRows: depRows, infCols: infCols, artCols: artCols,
		cols:      baseCols * MapScale,
		rows:      rows,
		rearCols:  RearMarginCols * MapScale,
		flankRows: (rows - depRows) / 2,
	}
}

// NewScaledScenario 创建每方 perSide 个连（80% 步兵连 + 20% 炮兵连）的对称会战沙盘。
// perSide = 100 时与标准 NewBattleScenario 的部署逐格一致。
func NewScaledScenario(mode GameMode, blueAI, redAI AIDoctrine, perSide int) *World {
	s1, s2 := randomSeedPair()
	return NewScaledScenarioSeeded(mode, blueAI, redAI, perSide, s1, s2)
}

// NewScaledScenarioSeeded 与 NewScaledScenario 相同，但使用指定随机种子，
// 供跨语言（Go / Rust）一致性比对与可复现推演使用。
func NewScaledScenarioSeeded(mode GameMode, blueAI, redAI AIDoctrine, perSide int, s1, s2 uint64) *World {
	if mode != ModeEvE {
		mode = ModePvE
	}
	blueAI = NormalizeDoctrine(blueAI, AISpearhead)
	redAI = NormalizeDoctrine(redAI, AIDispersed)

	lay := newScenarioLayout(perSide)
	cols, rows := lay.cols, lay.rows
	templates := DefaultTemplates()

	tiles := make([]Tile, 0, cols*rows)
	for r := 0; r < rows; r++ {
		for c := 0; c < cols; c++ {
			ctrl := FactionRed
			if c < cols/2 {
				ctrl = FactionBlue
			}
			tiles = append(tiles, Tile{
				Pos:        OffsetToAxial(c, r),
				Col:        c,
				Row:        r,
				Controller: ctrl,
			})
		}
	}

	w := &World{
		MatchID:       newMatchID(),
		Mode:          mode,
		BlueAI:        blueAI,
		RedAI:         redAI,
		PerSide:       lay.perSide,
		ScenarioTitle: fmt.Sprintf("571号%s会战 · %d vs %d 步炮全歼", EchelonName(lay.perSide), lay.perSide, lay.perSide),
		ScenarioDesc: fmt.Sprintf("%d×%d 战场，每个牌子为 1 个连（格宽约 500 m，一回合约 5 分钟）。双方各 %d 个步兵连 + %d 个炮兵连（共 %d 个连）。堆叠仅降攻击、防御不变；全歼对手获胜。",
			cols, rows, lay.inf, lay.art, lay.perSide*2),
		Cols:      cols,
		Rows:      rows,
		StartedAt: time.Now().UTC(),
		Tiles:     tiles,
		Templates: templates,
		Units:     make([]Unit, 0, lay.perSide*2),
		rng:       mrand.NewPCG(s1, s2),
		tplInf:    templates[UnitInfantry],
		tplArt:    templates[UnitArtillery],
	}
	w.rebuildIndex()

	spawn := func(id, name string, faction Faction, kind UnitKind, col, row int) {
		tpl := templates[kind]
		w.Units = append(w.Units, Unit{
			ID:            id,
			Name:          name,
			Faction:       faction,
			Kind:          kind,
			Pos:           OffsetToAxial(col, row),
			Strength:      tpl.MaxStrength,
			Morale:        tpl.MaxMorale,
			AttackPenalty: 1.0,
		})
	}

	// 蓝方：步兵由最前列（最靠近中线）向后逐列填充，炮兵占据最靠后的若干列；红方按棋盘中心镜像。
	frontCol := lay.rearCols + lay.artCols + lay.infCols - 1
	idWidth := len(fmt.Sprint(lay.inf))
	if idWidth < 3 {
		idWidth = 3
	}
	artWidth := len(fmt.Sprint(lay.art))
	if artWidth < 2 {
		artWidth = 2
	}
	type side struct {
		faction Faction
		tag     string
		mirror  bool
	}
	for _, sd := range []side{{FactionBlue, "蓝", false}, {FactionRed, "红", true}} {
		// 红方取蓝方部署绕棋盘中心旋转 180° 的位置（奇数行右移的六角格无法精确左右镜像，
		// 左右镜像会让一方在奇数行上更近，实测西侧胜率可达 60%~80%）。
		rowOf := func(r int) int {
			if sd.mirror {
				return rows - 1 - r
			}
			return r
		}
		colOf := func(c int) int {
			if sd.mirror {
				return cols - 1 - c
			}
			return c
		}
		idPrefix := "b"
		if sd.mirror {
			idPrefix = "r"
		}
		infNo := 1
	infLoop:
		for c := frontCol; c > frontCol-lay.infCols; c-- {
			for row := lay.flankRows; row < lay.flankRows+lay.depRows; row++ {
				if infNo > lay.inf {
					break infLoop
				}
				spawn(
					fmt.Sprintf("%s-inf-%0*d", idPrefix, idWidth, infNo),
					fmt.Sprintf("%s步兵连 #%0*d", sd.tag, idWidth, infNo),
					sd.faction, UnitInfantry, colOf(c), rowOf(row),
				)
				infNo++
			}
		}
		artNo := 1
	artLoop:
		for c := lay.rearCols + lay.artCols - 1; c >= lay.rearCols; c-- {
			for row := lay.flankRows; row < lay.flankRows+lay.depRows; row++ {
				if artNo > lay.art {
					break artLoop
				}
				spawn(
					fmt.Sprintf("%s-art-%0*d", idPrefix, artWidth, artNo),
					fmt.Sprintf("%s炮兵连 #%0*d", sd.tag, artWidth, artNo),
					sd.faction, UnitArtillery, colOf(c), rowOf(row),
				)
				artNo++
			}
		}
	}

	w.rebuildOccupancy()
	if mode == ModeEvE {
		w.Logs = []string{
			fmt.Sprintf("[T+00] %d vs %d %s推演就绪（共 %d 个连）：蓝方【%s】 vs 红方【%s】。可开启 4× 或 10× 超频观战！",
				lay.perSide, lay.perSide, EchelonName(lay.perSide), lay.perSide*2, DoctrineName(blueAI), DoctrineName(redAI)),
		}
	} else {
		w.Logs = []string{
			fmt.Sprintf("[T+00] %d vs %d %s会战就绪：支持在空白处【按住鼠标左键拖拽框选】成片部队下令！对手红方为【%s】。",
				lay.perSide, lay.perSide, EchelonName(lay.perSide), DoctrineName(redAI)),
		}
	}
	return w
}
