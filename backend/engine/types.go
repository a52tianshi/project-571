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

// HexMoveCost 无地形差异，每进入相邻一格统一需要的机动点数（例如速度 3 需 2 回合/格，速度 6 需 1 回合/格）。
const HexMoveCost = 6

// Tile 单个六角格（无地形修正，仅记录控制权与战略据点）。
type Tile struct {
	Pos          Axial   `json:"pos"`
	Col          int     `json:"col"`
	Row          int     `json:"row"`
	Name         string  `json:"name,omitempty"`
	Controller   Faction `json:"controller"`
	IsHQ         Faction `json:"is_hq,omitempty"` // 大本营所在格
	VictoryPoint int     `json:"victory_point"`   // 战略据点分值
}

// StackEfficiency 计算同格堆叠效率乘子：
// 允许无限堆叠，但同格每多 1 支友军部队，该格全部友军的攻防效率扣减 18%（最低保底 20%）。
func StackEfficiency(friendlyCount int) float64 {
	if friendlyCount <= 1 {
		return 1.0
	}
	raw := math.Max(0.20, 1.0-0.18*float64(friendlyCount-1))
	return math.Round(raw*100) / 100
}

// BattalionType 基础步兵营模块（极简属性：兵力、攻击、防御、射程、速度）。
type BattalionType string

const (
	BnRifle    BattalionType = "rifle"     // 步枪营：射程1，均衡近战与驻防
	BnAssault  BattalionType = "assault"   // 突击步兵营：射程1，高攻高速
	BnMortar   BattalionType = "mortar"    // 迫击炮营：射程2，跨格支援
	BnHeavyArt BattalionType = "heavy_art" // 山炮营：射程3，远距轰击
)

type BattalionSpec struct {
	Name     string  `json:"name"`
	Strength float64 `json:"strength"`
	Morale   float64 `json:"morale"`
	Attack   float64 `json:"attack"`
	Defense  float64 `json:"defense"`
	Range    int     `json:"range"` // 1=近战相邻，2..3=远程跨格轰击
	Speed    int     `json:"speed"`
}

var BattalionSpecs = map[BattalionType]BattalionSpec{
	BnRifle:    {Name: "步枪营", Strength: 100, Morale: 100, Attack: 10, Defense: 18, Range: 1, Speed: 3},
	BnAssault:  {Name: "突击营", Strength: 90, Morale: 100, Attack: 14, Defense: 12, Range: 1, Speed: 6},
	BnMortar:   {Name: "迫击炮营", Strength: 70, Morale: 100, Attack: 15, Defense: 7, Range: 2, Speed: 3},
	BnHeavyArt: {Name: "山炮营", Strength: 60, Morale: 100, Attack: 19, Defense: 5, Range: 3, Speed: 2},
}

// DivisionTemplate 部队编制模板（单一攻击、防御、射程、速度）。
type DivisionTemplate struct {
	ID          string          `json:"id"`
	Name        string          `json:"name"`
	Icon        string          `json:"icon"` // "inf" | "assault" | "art"
	Battalions  []BattalionType `json:"battalions"`
	MaxStrength float64         `json:"max_strength"`
	MaxMorale   float64         `json:"max_morale"`
	Attack      float64         `json:"attack"`
	Defense     float64         `json:"defense"`
	Range       int             `json:"range"`
	Speed       int             `json:"speed"`
}

// BuildTemplate 由营级列表合成部队属性。
func BuildTemplate(id, name, icon string, bns []BattalionType) DivisionTemplate {
	t := DivisionTemplate{
		ID:         id,
		Name:       name,
		Icon:       icon,
		Battalions: append([]BattalionType(nil), bns...),
	}
	if len(bns) == 0 {
		return t
	}
	var totalMorale float64
	minSpeed := 999
	minRange := 999
	for _, bn := range bns {
		spec := BattalionSpecs[bn]
		t.MaxStrength += spec.Strength
		totalMorale += spec.Morale
		t.Attack += spec.Attack
		t.Defense += spec.Defense
		if spec.Speed < minSpeed {
			minSpeed = spec.Speed
		}
		if spec.Range < minRange {
			minRange = spec.Range
		}
	}
	t.MaxMorale = totalMorale / float64(len(bns))
	t.Speed = minSpeed
	t.Range = minRange
	return t
}

// Unit 战场上的部队实例（同格允许无限堆叠）。
type Unit struct {
	ID            string  `json:"id"`
	Name          string  `json:"name"`
	Faction       Faction `json:"faction"`
	TemplateID    string  `json:"template_id"`
	Pos           Axial   `json:"pos"`
	Strength      float64 `json:"strength"`                // 兵力值（归零即歼灭）
	Morale        float64 `json:"morale"`                  // 士气值（本版本保留展示，暂不生效）
	Path          []Axial `json:"path"`                    // 行军路线
	BombardTarget *Axial  `json:"bombard_target,omitempty"` // 远程部队锁定的轰击目标格
	MoveProgress  int     `json:"move_progress"`
	MoveRequired  int     `json:"move_required"`
	StackPenalty  float64 `json:"stack_penalty"` // 当前所在格堆叠效率乘子 0.20..1.00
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
	MatchID       string                      `json:"match_id"`
	ScenarioTitle string                      `json:"scenario_title"`
	ScenarioDesc  string                      `json:"scenario_desc"`
	MoraleActive  bool                        `json:"morale_active"`
	Cols          int                         `json:"cols"`
	Rows          int                         `json:"rows"`
	Tick          int                         `json:"tick"`
	Winner        Faction                     `json:"winner,omitempty"`
	WinReason     string                      `json:"win_reason,omitempty"`
	Settled       bool                        `json:"settled"`
	BlueVP        int                         `json:"blue_vp"`
	RedVP         int                         `json:"red_vp"`
	TargetVP      int                         `json:"target_vp"`
	BlueLost      int                         `json:"blue_lost"`
	RedDestroyed  int                         `json:"red_destroyed"`
	StartedAt     time.Time                   `json:"started_at"`
	Tiles         []Tile                      `json:"tiles"`
	Templates     map[string]DivisionTemplate `json:"templates"`
	Units         []Unit                      `json:"units"`
	Events        []CombatEvent               `json:"events"`
	Logs          []string                    `json:"logs"`
}
