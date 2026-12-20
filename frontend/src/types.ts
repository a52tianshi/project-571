export type Faction = 'blue' | 'red' | 'neutral';

export type Terrain = 'plains' | 'road' | 'forest' | 'hills' | 'marsh' | 'depot';

export type BattalionType = 'rifle' | 'assault' | 'mortar' | 'heavy_art';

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
  is_hq?: Faction;
  victory_point: number;
}

export interface DivisionTemplate {
  id: string;
  name: string;
  icon: 'inf' | 'assault' | 'art' | string;
  battalions: BattalionType[];
  max_strength: number;
  max_morale: number;
  soft_attack: number;
  hard_attack: number;
  defense: number;
  breakthrough: number;
  armor: number;
  piercing: number;
  hardness: number;
  range: number;
  speed: number;
}

export interface Unit {
  id: string;
  name: string;
  faction: Faction;
  template_id: string;
  pos: Axial;
  strength: number;
  morale: number;
  entrenchment: number;
  path: Axial[];
  bombard_target?: Axial;
  move_progress: number;
  move_required: number;
  stack_penalty: number;
}

export interface CombatEvent {
  tick: number;
  kind: 'melee' | 'ranged' | string;
  at: Axial;
  from: Axial[];
  summary: string;
  destroyed: number;
}

export interface GameState {
  match_id: string;
  scenario_title: string;
  scenario_desc: string;
  morale_active: boolean;
  cols: number;
  rows: number;
  tick: number;
  winner?: Faction;
  win_reason?: string;
  settled: boolean;
  blue_vp: number;
  red_vp: number;
  target_vp: number;
  blue_lost: number;
  red_destroyed: number;
  started_at: string;
  tiles: Tile[];
  templates: Record<string, DivisionTemplate>;
  units: Unit[];
  events: CombatEvent[];
  logs: string[];
}

export interface User {
  id: number;
  username: string;
  wins: number;
  losses: number;
  created_at: string;
}

export interface MatchRecord {
  id: string;
  user_id: number;
  scenario_title: string;
  winner: Faction;
  win_reason: string;
  ticks: number;
  units_lost: number;
  enemies_destroyed: number;
  started_at: string;
  settled_at: string;
}
