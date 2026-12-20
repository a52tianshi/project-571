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

// Terrain 地形类别（无 BFS 补给衰减，专注机动阻力与战斗防御修正）。
type Terrain string

const (
	TerrainPlains Terrain = "plains" // 开阔平原
	TerrainRoad   Terrain = "road"   // 干线道路：快速机动走廊
	TerrainForest Terrain = "forest" // 森林：掩蔽阵地
	TerrainHills  Terrain = "hills"  // 丘陵高地：核心制高点
	TerrainMarsh  Terrain = "marsh"  // 河沼湿地：严重迟滞行军
	TerrainDepot  Terrain = "depot"  // 据点城镇：战略胜利点
)

type TerrainSpec struct {
	Name         string
	MoveCost     int     // 进入该格所需机动进度
	DefenseBonus float64 // 防御乘区加成（如 0.40 表示 +40%）
}

var TerrainSpecs = map[Terrain]TerrainSpec{
	TerrainPlains: {Name: "开阔平原", MoveCost: 5, DefenseBonus: 0.00},
	TerrainRoad:   {Name: "干线道路", MoveCost: 3, DefenseBonus: 0.00},
	TerrainForest: {Name: "森林", MoveCost: 8, DefenseBonus: 0.25},
	TerrainHills:  {Name: "丘陵高地", MoveCost: 10, DefenseBonus: 0.40},
	TerrainMarsh:  {Name: "河沼湿地", MoveCost: 13, DefenseBonus: 0.15},
	TerrainDepot:  {Name: "据点城镇", MoveCost: 4, DefenseBonus: 0.35},
}

// Tile 单个六角格地块（纯内存战局状态）。
type Tile struct {
	Pos          Axial   `json:"pos"`
	Col          int     `json:"col"`
	Row          int     `json:"row"`
	Terrain      Terrain `json:"terrain"`
	Name         string  `json:"name,omitempty"`
	Controller   Faction `json:"controller"`
	IsHQ         Faction `json:"is_hq,omitempty"` // 大本营所在格
	VictoryPoint int     `json:"victory_point"`   // 战略胜利点分值
}

// StackEfficiency 计算同格堆叠惩罚乘子：
// 允许无限堆叠，但同格每多 1 支友军部队，该格全部友军的攻防战斗效率扣减 18%（最低保底 20%）。
func StackEfficiency(friendlyCount int) float64 {
	if friendlyCount <= 1 {
		return 1.0
	}
	raw := math.Max(0.20, 1.0-0.18*float64(friendlyCount-1))
	return math.Round(raw*100) / 100
}

// BattalionType 营级编制模块（当前阶段全为纯步兵，HardAttack=0、Hardness=0，预留装甲/穿深字段）。
type BattalionType string

const (
	BnRifle    BattalionType = "rifle"     // 步枪营：射程1，均衡近战与驻防
	BnAssault  BattalionType = "assault"   // 突击步兵营：射程1，高突破与近战软攻、高速
	BnMortar   BattalionType = "mortar"    // 重迫击炮步兵营：射程2，跨格曲射支援
	BnHeavyArt BattalionType = "heavy_art" // 步兵山炮营：射程3，远距跨格轰击
)

type BattalionSpec struct {
	Name         string  `json:"name"`
	Strength     float64 `json:"strength"`
	Morale       float64 `json:"morale"`
	SoftAttack   float64 `json:"soft_attack"`
	HardAttack   float64 `json:"hard_attack"`
	Defense      float64 `json:"defense"`
	Breakthrough float64 `json:"breakthrough"`
	Armor        float64 `json:"armor"`
	Piercing     float64 `json:"piercing"`
	Hardness     float64 `json:"hardness"` // 装甲化率 0..1（当前纯步兵均为 0）
	Range        int     `json:"range"`    // 射程（1=近战相邻，2..3=远程跨格轰击）
	Speed        int     `json:"speed"`
}

var BattalionSpecs = map[BattalionType]BattalionSpec{
	BnRifle: {
		Name: "步枪营", Strength: 100, Morale: 100,
		SoftAttack: 9, HardAttack: 0, Defense: 20, Breakthrough: 8,
		Armor: 0, Piercing: 1, Hardness: 0, Range: 1, Speed: 4,
	},
	BnAssault: {
		Name: "突击步兵营", Strength: 90, Morale: 100,
		SoftAttack: 13, HardAttack: 0, Defense: 13, Breakthrough: 17,
		Armor: 0, Piercing: 1, Hardness: 0, Range: 1, Speed: 5,
	},
	BnMortar: {
		Name: "重迫击炮营", Strength: 70, Morale: 100,
		SoftAttack: 15, HardAttack: 0, Defense: 7, Breakthrough: 4,
		Armor: 0, Piercing: 1, Hardness: 0, Range: 2, Speed: 3,
	},
	BnHeavyArt: {
		Name: "步兵山炮营", Strength: 60, Morale: 100,
		SoftAttack: 19, HardAttack: 0, Defense: 5, Breakthrough: 3,
		Armor: 0, Piercing: 2, Hardness: 0, Range: 3, Speed: 2,
	},
}

// DivisionTemplate 部队编制模板：保留钢四完整软硬攻 + 装甲穿深字段。
type DivisionTemplate struct {
	ID           string          `json:"id"`
	Name         string          `json:"name"`
	Icon         string          `json:"icon"` // "inf" | "assault" | "art"
	Battalions   []BattalionType `json:"battalions"`
	MaxStrength  float64         `json:"max_strength"`
	MaxMorale    float64         `json:"max_morale"`
	SoftAttack   float64         `json:"soft_attack"`
	HardAttack   float64         `json:"hard_attack"`
	Defense      float64         `json:"defense"`
	Breakthrough float64         `json:"breakthrough"`
	Armor        float64         `json:"armor"`
	Piercing     float64         `json:"piercing"`
	Hardness     float64         `json:"hardness"` // 装甲化率 0..1（当前纯步兵为 0）
	Range        int             `json:"range"`    // 有效交战射程（全远程营构成时为 2 或 3，混编步枪营时为 1）
	Speed        int             `json:"speed"`
}

// BuildTemplate 由营级模块合成部队完整战斗属性。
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
	var totalMorale, totalHardness, maxArmor, maxPiercing float64
	minSpeed := 999
	minRange := 999
	for _, bn := range bns {
		spec := BattalionSpecs[bn]
		t.MaxStrength += spec.Strength
		totalMorale += spec.Morale
		t.SoftAttack += spec.SoftAttack
		t.HardAttack += spec.HardAttack
		t.Defense += spec.Defense
		t.Breakthrough += spec.Breakthrough
		totalHardness += spec.Hardness
		if spec.Armor > maxArmor {
			maxArmor = spec.Armor
		}
		if spec.Piercing > maxPiercing {
			maxPiercing = spec.Piercing
		}
		if spec.Speed < minSpeed {
			minSpeed = spec.Speed
		}
		if spec.Range < minRange {
			minRange = spec.Range
		}
	}
	n := float64(len(bns))
	t.MaxMorale = totalMorale / n
	t.Hardness = totalHardness / n
	t.Armor = 0.4*maxArmor + 0.6*(maxArmor/n)
	t.Piercing = maxPiercing
	t.Speed = minSpeed
	t.Range = minRange
	return t
}

// Unit 战场上的部队实例（同格允许无限支友军堆叠）。
type Unit struct {
	ID            string  `json:"id"`
	Name          string  `json:"name"`
	Faction       Faction `json:"faction"`
	TemplateID    string  `json:"template_id"`
	Pos           Axial   `json:"pos"`
	Strength      float64 `json:"strength"`                // 兵力值（归零即歼灭）
	Morale        float64 `json:"morale"`                  // 士气/组织度（本版本保留展示，暂不扣减与触发溃退）
	Entrenchment  int     `json:"entrenchment"`            // 堑壕度 0..5（驻守原地每回合+1，最高+25%防御）
	Path          []Axial `json:"path"`                    // 行军路线
	BombardTarget *Axial  `json:"bombard_target,omitempty"` // 远程部队锁定的轰击目标格
	MoveProgress  int     `json:"move_progress"`
	MoveRequired  int     `json:"move_required"`
	StackPenalty  float64 `json:"stack_penalty"` // 当前所在格堆叠效率乘子 0.20..1.00（1.00 表示无惩罚）
}

// CombatEvent 单回合发生的近战或远程轰击事件（用于前端动画与战报）。
type CombatEvent struct {
	Tick      int     `json:"tick"`
	Kind      string  `json:"kind"` // "melee" | "ranged"
	At        Axial   `json:"at"`
	From      []Axial `json:"from"`
	Summary   string  `json:"summary"`
	Destroyed int     `json:"destroyed"` // 本次交战歼灭敌军部队数
}

// GameState 完整单局内存快照。
type GameState struct {
	MatchID          string                      `json:"match_id"`
	ScenarioTitle    string                      `json:"scenario_title"`
	ScenarioDesc     string                      `json:"scenario_desc"`
	MoraleActive     bool                        `json:"morale_active"` // 本版本为 false（明确告知前端士气暂不生效）
	Cols             int                         `json:"cols"`
	Rows             int                         `json:"rows"`
	Tick             int                         `json:"tick"`
	Winner           Faction                     `json:"winner,omitempty"`
	WinReason        string                      `json:"win_reason,omitempty"`
	Settled          bool                        `json:"settled"`
	BlueVP           int                         `json:"blue_vp"`
	RedVP            int                         `json:"red_vp"`
	TargetVP         int                         `json:"target_vp"`
	BlueLost         int                         `json:"blue_lost"`
	RedDestroyed     int                         `json:"red_destroyed"`
	StartedAt        time.Time                   `json:"started_at"`
	Tiles            []Tile                      `json:"tiles"`
	Templates        map[string]DivisionTemplate `json:"templates"`
	Units            []Unit                      `json:"units"`
	Events           []CombatEvent               `json:"events"`
	Logs             []string                    `json:"logs"`
}
