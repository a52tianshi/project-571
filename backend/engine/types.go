package engine

import (
	"math"
	"time"
)

// Faction 阵营标识。
type Faction string

const (
	FactionBlue    Faction = "blue"
	FactionRed     Faction = "red"
	FactionNeutral Faction = "neutral"
)

func (f Faction) Enemy() Faction {
	switch f {
	case FactionBlue:
		return FactionRed
	case FactionRed:
		return FactionBlue
	default:
		return FactionNeutral
	}
}

// GameMode 对局模式：人打 AI (pve) 或 AI 打 AI 观战推演 (eve)。
type GameMode string

const (
	ModePvE GameMode = "pve" // 玩家控制蓝方 vs AI 控制红方
	ModeEvE GameMode = "eve" // AI 控制蓝方 vs AI 控制红方
)

// HexMoveCost 全图每格统一机动距离（步兵速度 3 需 2 回合/格，炮兵速度 2 需 3 回合/格）。
const HexMoveCost = 6

// Tile 纯净六角格（无地形、无据点）。
type Tile struct {
	Pos        Axial   `json:"pos"`
	Col        int     `json:"col"`
	Row        int     `json:"row"`
	Controller Faction `json:"controller"`
}

// StackAttackEfficiency 计算同格堆叠对【攻击力】的衰减乘子（蓝红双方一致）：
// 允许无限堆叠；同格每多 1 支己方部队，该格己方部队的攻击力扣减 18%（最低保底 20%），防御力完全不受影响（保持 100%）。
func StackAttackEfficiency(friendlyCount int) float64 {
	if friendlyCount <= 1 {
		return 1.0
	}
	raw := math.Max(0.20, 1.0-0.18*float64(friendlyCount-1))
	return math.Round(raw*100) / 100
}

// UnitKind 仅保留两种纯粹兵种：普通步兵与普通炮兵。
type UnitKind string

const (
	UnitInfantry  UnitKind = "infantry"  // 普通步兵（近战 1 格）
	UnitArtillery UnitKind = "artillery" // 普通炮兵（远程 3 格）
)

// UnitTemplate 兵种固定模板属性。
type UnitTemplate struct {
	ID          UnitKind `json:"id"`
	Name        string   `json:"name"`
	Icon        string   `json:"icon"` // "inf" | "art"
	MaxStrength float64  `json:"max_strength"`
	MaxMorale   float64  `json:"max_morale"`
	Attack      float64  `json:"attack"`
	Defense     float64  `json:"defense"`
	Range       int      `json:"range"` // 1=相邻近战，3=跨格远程轰击
	Speed       int      `json:"speed"`
}

func DefaultTemplates() map[UnitKind]UnitTemplate {
	return map[UnitKind]UnitTemplate{
		UnitInfantry: {
			ID:          UnitInfantry,
			Name:        "普通步兵",
			Icon:        "inf",
			MaxStrength: 100,
			MaxMorale:   100,
			Attack:      18,
			Defense:     24,
			Range:       1,
			Speed:       3,
		},
		UnitArtillery: {
			ID:          UnitArtillery,
			Name:        "普通炮兵",
			Icon:        "art",
			MaxStrength: 60,
			MaxMorale:   100,
			Attack:      26,
			Defense:     10,
			Range:       3,
			Speed:       2,
		},
	}
}

// Unit 战场上的单支部队实例（同格允许无限堆叠）。
type Unit struct {
	ID            string   `json:"id"`
	Name          string   `json:"name"`
	Faction       Faction  `json:"faction"`
	Kind          UnitKind `json:"kind"`
	Pos           Axial    `json:"pos"`
	Strength      float64  `json:"strength"`                // 兵力值（归零即歼灭）
	Morale        float64  `json:"morale"`                  // 士气值（本版本保留展示，暂不生效）
	Path          []Axial  `json:"path"`                    // 行军路线
	BombardTarget *Axial   `json:"bombard_target,omitempty"` // 炮兵锁定的轰击目标格
	MoveProgress  int      `json:"move_progress"`
	MoveRequired  int      `json:"move_required"`
	AttackPenalty float64  `json:"attack_penalty"` // 当前所在格堆叠攻击效率乘子 0.20..1.00（防御不变！）
}

// CombatEvent 单回合发生的近战或远程轰击事件。
type CombatEvent struct {
	Tick      int     `json:"tick"`
	Kind      string  `json:"kind"` // "melee" | "ranged"
	At        Axial   `json:"at"`
	From      []Axial `json:"from"`
	Summary   string  `json:"summary"`
	Destroyed int     `json:"destroyed"`
}

// GameState 完整单局内存快照。
type GameState struct {
	MatchID       string                    `json:"match_id"`
	Mode          GameMode                  `json:"mode"` // "pve" | "eve"
	ScenarioTitle string                    `json:"scenario_title"`
	ScenarioDesc  string                    `json:"scenario_desc"`
	MoraleActive  bool                      `json:"morale_active"`
	Cols          int                       `json:"cols"`
	Rows          int                       `json:"rows"`
	Tick          int                       `json:"tick"`
	Winner        Faction                   `json:"winner,omitempty"`
	WinReason     string                    `json:"win_reason,omitempty"`
	Settled       bool                      `json:"settled"`
	BlueUnits     int                       `json:"blue_units"`
	RedUnits      int                       `json:"red_units"`
	BlueStrength  int                       `json:"blue_strength"`
	RedStrength   int                       `json:"red_strength"`
	BlueLost      int                       `json:"blue_lost"`
	RedDestroyed  int                       `json:"red_destroyed"`
	StartedAt     time.Time                 `json:"started_at"`
	Tiles         []Tile                    `json:"tiles"`
	Templates     map[UnitKind]UnitTemplate `json:"templates"`
	Units         []Unit                    `json:"units"`
	Events        []CombatEvent             `json:"events"`
	Logs          []string                  `json:"logs"`
}
