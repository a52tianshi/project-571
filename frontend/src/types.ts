export type Faction = 'blue' | 'red' | 'neutral';

export type Terrain = 'plains' | 'road' | 'forest' | 'hills' | 'marsh' | 'depot';

export type BattalionType = 'infantry' | 'motorized' | 'armor' | 'artillery';

export interface Axial {
  q: number;
  r: number;
}

export interface Tile {
  pos: Axial;
  col: number;
  row: number;
  terrain: Terrain;
  name?: string;
  controller: Faction;
  supply_root?: Faction;
  victory_point: number;
  supply_blue: number;
  supply_red: number;
}

export interface DivisionTemplate {
  id: string;
  name: string;
  icon: 'inf' | 'mot' | 'arm' | string;
  battalions: BattalionType[];
  max_strength: number;
  max_org: number;
  soft_attack: number;
  hard_attack: number;
  defense: number;
  breakthrough: number;
  armor_ratio: number;
  speed: number;
  supply_use: number;
}

export interface Unit {
  id: string;
  name: string;
  faction: Faction;
  template_id: string;
  pos: Axial;
  strength: number;
  org: number;
  supply: number;
  entrenchment: number;
  path: Axial[];
  move_progress: number;
  move_required: number;
  engaged_with?: Axial;
}

export interface CombatEvent {
  tick: number;
  at: Axial;
  from: Axial[];
  summary: string;
  flanking: number;
  shattered: boolean;
  retreated: boolean;
}

export interface StaffAdvice {
  level: 'info' | 'warn' | 'opportunity' | string;
  title: string;
  detail: string;
  focus_at?: Axial;
}

export interface GameState {
  scenario_title: string;
  scenario_desc: string;
  cols: number;
  rows: number;
  tick: number;
  winner?: Faction;
  win_reason?: string;
  blue_vp: number;
  red_vp: number;
  target_vp: number;
  tiles: Tile[];
  templates: Record<string, DivisionTemplate>;
  units: Unit[];
  events: CombatEvent[];
  logs: string[];
  advice: StaffAdvice[];
}
