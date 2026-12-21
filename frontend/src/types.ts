export type Faction = 'blue' | 'red' | 'neutral';

export type GameMode = 'pve' | 'eve';

export type AIDoctrine = 'spearhead' | 'dispersed' | 'attrition' | 'balanced' | 'counter';

export interface AIDoctrineSpec {
  id: AIDoctrine;
  name: string;
  description: string;
}

export type UnitKind = 'infantry' | 'artillery';

export interface Axial {
  q: number;
  r: number;
}

export interface Tile {
  pos: Axial;
  col: number;
  row: number;
  controller: Faction;
}

export interface UnitTemplate {
  id: UnitKind;
  name: string;
  icon: 'inf' | 'art' | string;
  max_strength: number;
  max_morale: number;
  attack: number;
  defense: number;
  range: number;
  speed: number;
}

export interface Unit {
  id: string;
  name: string;
  faction: Faction;
  kind: UnitKind;
  pos: Axial;
  strength: number;
  morale: number;
  path: Axial[];
  bombard_target?: Axial;
  move_progress: number;
  move_required: number;
  attack_penalty: number;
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
  mode: GameMode;
  blue_ai: AIDoctrine;
  red_ai: AIDoctrine;
  doctrines: AIDoctrineSpec[];
  scenario_title: string;
  units_per_side: number;
  /** 轻量快照（推进回合的响应）里每格控制方，一格一个字母：b 蓝 / r 红；此时不带 tiles。 */
  tile_ctrl?: string;
  scenario_desc: string;
  morale_active: boolean;
  cols: number;
  rows: number;
  tick: number;
  winner?: Faction;
  win_reason?: string;
  settled: boolean;
  blue_units: number;
  red_units: number;
  blue_strength: number;
  red_strength: number;
  blue_lost: number;
  red_destroyed: number;
  started_at: string;
  tiles: Tile[];
  templates: Record<UnitKind, UnitTemplate>;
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
