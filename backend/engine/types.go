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
	ModePvE GameMode = "pve"
	ModeEvE GameMode = "eve"
)

// AIDoctrine AI 战术流派标识。
type AIDoctrine string

const (
	AIBalanced  AIDoctrine = "balanced"  // 均衡协同：兼顾距离、残血、切炮与反堆叠
	AISpearhead AIDoctrine = "spearhead" // 弱点突破：侦测敌军最薄弱地段，集中兵力分格展开打穿
	AIDispersed AIDoctrine = "dispersed" // 严禁堆叠·扇形包抄：极度排斥同格堆叠，宽正面散开两翼夹击
	AIAttrition AIDoctrine = "attrition" // 稳扎护炮·集火残血：步兵护卫己方炮阵前线，专盯突前与残血敌军点名
	AICounter   AIDoctrine = "counter"   // 机动防御·集火反击：以逸待劳，炮兵专轰扎堆，敌军逼近炮阵再出击（克制弱点突破）
)

type AIDoctrineSpec struct {
	ID          AIDoctrine `json:"id"`
	Name        string     `json:"name"`
	Description string     `json:"description"`
}

func AllDoctrines() []AIDoctrineSpec {
	return []AIDoctrineSpec{
		{ID: AISpearhead, Name: "弱点突破", Description: "侦测敌军兵力最薄弱的地段，集中兵力分格展开打穿，再向纵深扩张"},
		{ID: AIDispersed, Name: "严禁堆叠·扇形包抄", Description: "极力避免同格拥挤，两翼大范围散开打多路夹击"},
		{ID: AIAttrition, Name: "稳扎护炮·集火残血", Description: "步兵贴近己方炮阵结阵防守反击，极高优先级收割残血"},
		{ID: AICounter, Name: "机动防御·集火反击", Description: "以逸待劳：敌军逼近己方炮阵前原地待命，炮兵专轰敌军扎堆的格子，敌军进入炮阵 12 格内再出击护炮"},
		{ID: AIBalanced, Name: "均衡协同", Description: "兼顾阵线展开、残血集火与切后排"},
	}
}

func NormalizeDoctrine(d AIDoctrine, fallback AIDoctrine) AIDoctrine {
	switch d {
	case AIBalanced, AISpearhead, AIDispersed, AIAttrition, AICounter:
		return d
	default:
		return fallback
	}
}

func DoctrineName(d AIDoctrine) string {
	for _, spec := range AllDoctrines() {
		if spec.ID == d {
			return spec.Name
		}
	}
	return "均衡协同"
}

// HexMoveCost 全图每格统一机动距离。
const HexMoveCost = 6

// Tile 纯净六角格。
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
	UnitInfantry  UnitKind = "infantry"
	UnitArtillery UnitKind = "artillery"
)

type UnitTemplate struct {
	ID          UnitKind `json:"id"`
	Name        string   `json:"name"`
	Icon        string   `json:"icon"`
	MaxStrength float64  `json:"max_strength"`
	MaxMorale   float64  `json:"max_morale"`
	Attack      float64  `json:"attack"`
	Defense     float64  `json:"defense"`
	Range       int      `json:"range"`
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
			Range:       2, // 约 1 km：2 格距离可火力压制，相邻格仍为近战
			Speed:       3,
		},
		UnitArtillery: {
			ID:          UnitArtillery,
			Name:        "普通炮兵",
			Icon:        "art",
			MaxStrength: 20, // 由 60 下调：炮兵脆，贴脸和挨炮都更快被打掉
			MaxMorale:   100,
			Attack:      16, // 由 26 下调：炮击改为覆盖整格后单发威力降低
			Defense:     10,
			Range:       10, // 约 5 km（1 格约 0.5 km）
			Speed:       2,
		},
	}
}

type Unit struct {
	ID            string   `json:"id"`
	Name          string   `json:"name"`
	Faction       Faction  `json:"faction"`
	Kind          UnitKind `json:"kind"`
	Pos           Axial    `json:"pos"`
	Strength      float64  `json:"strength"`
	Morale        float64  `json:"morale"`
	Path          []Axial  `json:"path"`
	BombardTarget *Axial   `json:"bombard_target,omitempty"`
	MoveProgress  int      `json:"move_progress"`
	MoveRequired  int      `json:"move_required"`
	AttackPenalty float64  `json:"attack_penalty"`
}

type CombatEvent struct {
	Tick      int     `json:"tick"`
	Kind      string  `json:"kind"`
	At        Axial   `json:"at"`
	From      []Axial `json:"from"`
	Summary   string  `json:"summary"`
	Destroyed int     `json:"destroyed"`
}

type GameState struct {
	MatchID       string                    `json:"match_id"`
	Mode          GameMode                  `json:"mode"`
	BlueAI        AIDoctrine                `json:"blue_ai"`
	RedAI         AIDoctrine                `json:"red_ai"`
	Doctrines     []AIDoctrineSpec          `json:"doctrines"`
	ScenarioTitle string                    `json:"scenario_title"`
	UnitsPerSide  int                       `json:"units_per_side"`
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
