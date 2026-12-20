package engine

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

// Terrain 地形类别。
type Terrain string

const (
	TerrainPlains Terrain = "plains" // 开阔平原：适合装甲突击
	TerrainRoad   Terrain = "road"   // 干线公路：快速机动与远程补给走廊
	TerrainForest Terrain = "forest" // 密林：迟滞装甲，提供掩蔽
	TerrainHills  Terrain = "hills"  // 丘陵高地：易守难攻
	TerrainMarsh  Terrain = "marsh"  // 河网沼泽：严重阻碍机动与装甲冲击
	TerrainDepot  Terrain = "depot"  // 城镇补给枢纽/胜利点
)

type TerrainSpec struct {
	Name         string
	MoveCost     int     // 基础行军阻力（每 Tick 部队按 Speed 积累行军进度）
	SupplyCost   int     // 补给衰减代价
	DefenseBonus float64 // 防御乘区加成（如 0.35 表示 +35%）
	ArmorPenalty float64 // 对装甲部队进攻惩罚
}

var TerrainSpecs = map[Terrain]TerrainSpec{
	TerrainPlains: {Name: "平原", MoveCost: 6, SupplyCost: 14, DefenseBonus: 0.00, ArmorPenalty: 0.00},
	TerrainRoad:   {Name: "干线公路", MoveCost: 4, SupplyCost: 7, DefenseBonus: 0.00, ArmorPenalty: 0.00},
	TerrainForest: {Name: "森林", MoveCost: 9, SupplyCost: 20, DefenseBonus: 0.25, ArmorPenalty: 0.25},
	TerrainHills:  {Name: "丘陵高地", MoveCost: 11, SupplyCost: 24, DefenseBonus: 0.40, ArmorPenalty: 0.20},
	TerrainMarsh:  {Name: "河沼湿地", MoveCost: 14, SupplyCost: 30, DefenseBonus: 0.20, ArmorPenalty: 0.40},
	TerrainDepot:  {Name: "枢纽城镇", MoveCost: 5, SupplyCost: 6, DefenseBonus: 0.35, ArmorPenalty: 0.15},
}

// Tile 单个六角格地块状态。
type Tile struct {
	Pos          Axial   `json:"pos"`
	Col          int     `json:"col"`
	Row          int     `json:"row"`
	Terrain      Terrain `json:"terrain"`
	Name         string  `json:"name,omitempty"`
	Controller   Faction `json:"controller"`
	SupplyRoot   Faction `json:"supply_root,omitempty"` // 地图后方主补给源所属阵营
	VictoryPoint int     `json:"victory_point"`         // 战略胜利点分值
	SupplyBlue   int     `json:"supply_blue"`           // 蓝方在此格的补给充沛度 0..100
	SupplyRed    int     `json:"supply_red"`            // 红方在此格的补给充沛度 0..100
}

// BattalionType 营级编制模块（类《钢铁雄心》师设计器基础单元）。
type BattalionType string

const (
	BnInfantry  BattalionType = "infantry"  // 步兵营：高组织度、稳固防御、低耗给
	BnMotorized BattalionType = "motorized" // 摩步营：高速伴随装甲、保持组织度
	BnArmor     BattalionType = "armor"     // 坦克营：高突破、高软硬攻、装甲减伤、高耗油
	BnArtillery BattalionType = "artillery" // 炮兵营：强力软攻火力支援
)

type BattalionSpec struct {
	Name         string  `json:"name"`
	Strength     float64 `json:"strength"`
	Org          float64 `json:"org"`
	SoftAttack   float64 `json:"soft_attack"`
	HardAttack   float64 `json:"hard_attack"`
	Defense      float64 `json:"defense"`
	Breakthrough float64 `json:"breakthrough"`
	Speed        int     `json:"speed"`
	SupplyUse    float64 `json:"supply_use"`
	IsArmored    bool    `json:"is_armored"`
	SupportSpeed bool    `json:"support_speed"` // 支援火炮随主力机动速度挂钩
}

var BattalionSpecs = map[BattalionType]BattalionSpec{
	BnInfantry: {
		Name: "步兵营", Strength: 100, Org: 72,
		SoftAttack: 7, HardAttack: 2, Defense: 22, Breakthrough: 5,
		Speed: 3, SupplyUse: 1.0,
	},
	BnMotorized: {
		Name: "摩托化步兵营", Strength: 100, Org: 68,
		SoftAttack: 8, HardAttack: 3, Defense: 20, Breakthrough: 9,
		Speed: 6, SupplyUse: 1.8,
	},
	BnArmor: {
		Name: "中型坦克营", Strength: 100, Org: 36,
		SoftAttack: 17, HardAttack: 16, Defense: 10, Breakthrough: 26,
		Speed: 6, SupplyUse: 3.0, IsArmored: true,
	},
	BnArtillery: {
		Name: "牵引/自行炮兵营", Strength: 80, Org: 15,
		SoftAttack: 22, HardAttack: 4, Defense: 7, Breakthrough: 4,
		Speed: 0, SupplyUse: 1.7, SupportSpeed: true,
	},
}

// DivisionTemplate 师旅编制模板，所有面板战斗力由下辖营级模块实时合成。
type DivisionTemplate struct {
	ID           string          `json:"id"`
	Name         string          `json:"name"`
	Icon         string          `json:"icon"` // "inf" | "mot" | "arm"
	Battalions   []BattalionType `json:"battalions"`
	MaxStrength  float64         `json:"max_strength"`
	MaxOrg       float64         `json:"max_org"`
	SoftAttack   float64         `json:"soft_attack"`
	HardAttack   float64         `json:"hard_attack"`
	Defense      float64         `json:"defense"`
	Breakthrough float64         `json:"breakthrough"`
	ArmorRatio   float64         `json:"armor_ratio"` // 装甲化比例 0..1
	Speed        int             `json:"speed"`       // 每 Tick 行军点数（取决于最慢主力战斗营）
	SupplyUse    float64         `json:"supply_use"`
}

// BuildTemplate 根据营级列表自动计算师旅面板数值。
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
	var totalOrg float64
	var armoredCount int
	minSpeed := 999
	for _, bn := range bns {
		spec := BattalionSpecs[bn]
		t.MaxStrength += spec.Strength
		totalOrg += spec.Org
		t.SoftAttack += spec.SoftAttack
		t.HardAttack += spec.HardAttack
		t.Defense += spec.Defense
		t.Breakthrough += spec.Breakthrough
		t.SupplyUse += spec.SupplyUse
		if spec.IsArmored {
			armoredCount++
		}
		if !spec.SupportSpeed && spec.Speed < minSpeed {
			minSpeed = spec.Speed
		}
	}
	if minSpeed == 999 {
		minSpeed = 3
	}
	t.MaxOrg = totalOrg / float64(len(bns))
	t.ArmorRatio = float64(armoredCount) / float64(len(bns))
	t.Speed = minSpeed
	return t
}

// Unit 战场上的作战师/旅实例。
type Unit struct {
	ID           string  `json:"id"`
	Name         string  `json:"name"`
	Faction      Faction `json:"faction"`
	TemplateID   string  `json:"template_id"`
	Pos          Axial   `json:"pos"`
	Strength     float64 `json:"strength"`      // 当前兵力/装备值
	Org          float64 `json:"org"`           // 当前组织度（打空则溃退；若被包围无路可退则全歼）
	Supply       int     `json:"supply"`        // 当前所在格补给充沛度 0..100
	Entrenchment int     `json:"entrenchment"`  // 堑壕度 0..5（驻守原地每回合+1，最高+25%防御）
	Path         []Axial `json:"path"`          // 规划行军/进攻路线（信长之野望式多格箭头）
	MoveProgress int     `json:"move_progress"` // 向下一格推进的累积进度
	MoveRequired int     `json:"move_required"` // 进入下一格所需进度
	EngagedWith  *Axial  `json:"engaged_with,omitempty"`
}

// CombatEvent 当回合发生的交战、断补或歼灭事件，用于前端态势动画与战报。
type CombatEvent struct {
	Tick       int     `json:"tick"`
	At         Axial   `json:"at"`
	From       []Axial `json:"from"`
	Summary    string  `json:"summary"`
	Flanking   int     `json:"flanking"` // 参与夹击的方向数
	Shattered  bool    `json:"shattered"`
	Retreated  bool    `json:"retreated"`
}

// StaffAdvice 参谋部态势简报条目（为后续直接接入大模型参谋预留统一结构）。
type StaffAdvice struct {
	Level   string `json:"level"` // "info" | "warn" | "opportunity"
	Title   string `json:"title"`
	Detail  string `json:"detail"`
	FocusAt *Axial `json:"focus_at,omitempty"`
}

// GameState 完整战役沙盘快照。
type GameState struct {
	ScenarioTitle string                      `json:"scenario_title"`
	ScenarioDesc  string                      `json:"scenario_desc"`
	Cols          int                         `json:"cols"`
	Rows          int                         `json:"rows"`
	Tick          int                         `json:"tick"`
	Winner        Faction                     `json:"winner,omitempty"`
	WinReason     string                      `json:"win_reason,omitempty"`
	BlueVP        int                         `json:"blue_vp"`
	RedVP         int                         `json:"red_vp"`
	TargetVP      int                         `json:"target_vp"`
	Tiles         []Tile                      `json:"tiles"`
	Templates     map[string]DivisionTemplate `json:"templates"`
	Units         []Unit                      `json:"units"`
	Events        []CombatEvent               `json:"events"`
	Logs          []string                    `json:"logs"`
	Advice        []StaffAdvice               `json:"advice"`
}
