import './style.css';
import {
  axialToPixel,
  boardDimensions,
  EDGE_NEIGHBORS,
  hexPolygonPoints,
  hexVertices,
  sameAxial,
  type Point,
} from './hex.ts';
import type { AIDoctrine, Axial, GameMode, GameState, Tile, Unit } from './types.ts';
// 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
// import type { MatchRecord, User } from './types.ts';

const HEX_SIZE = 19;
const PAD_X = 32;
const PAD_Y = 30;

const FILL_NEUTRAL = '#1d2734';
const FILL_BLUE = '#213652';
const FILL_RED = '#3e242c';

let state: GameState | null = null;
// 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
// let currentUser: User | null = null;
let selectedUnitIds: string[] = [];
let selectedHex: Axial | null = null;

let paused = true;
let tickIntervalMs = 1000;
let pulseElapsedMs = 0;
let lastFrameTs = performance.now();
let tickInFlight = false;

// 拖拽框选状态（支持鼠标拉框一次圈选几十个连）
let dragStart: Point | null = null;
let dragCurrent: Point | null = null;
let suppressClickOnce = false;

// 768 格静态 SVG 底图缓存（避免 10× 倍速下每秒重建上千个 polygon DOM 节点）
let cachedGridKey = '';
let gridCols = 0;
let tilePolys: SVGPolygonElement[] = [];
let tileCtrl = new Uint8Array(0); // 已绘制的控制方：0 中立 / 1 蓝 / 2 红（只在变化时才写 DOM）
let tileNbr = new Int32Array(0); // 格下标*6+边号 → 邻格下标（边号顺序同 EDGE_NEIGHBORS），越界 -1
const frontSegCache = new Map<number, string>();
const counterEls = new Map<number, CounterEl>();
let currentStacks = new Map<number, Unit[]>();

interface CounterEl {
  g: SVGGElement;
  bar: SVGRectElement;
  sig: string;
  barW: number;
}

/** 轴向坐标 → 格下标（row*cols+col，与服务端 tiles 顺序一致）；越界返回 -1。 */
function tileIdx(pos: Axial): number {
  const row = pos.r;
  const col = pos.q + (row - (row & 1)) / 2;
  if (col < 0 || col >= gridCols || row < 0) return -1;
  return row * gridCols + col;
}
let frontLayer!: SVGGElement;
let selectionLayer!: SVGGElement;
let rangeLayer!: SVGGElement;
let routeLayer!: SVGGElement;
let combatLayer!: SVGGElement;
let unitLayer!: SVGGElement;
let dragLayer!: SVGGElement;

function hexDistance(a: Axial, b: Axial): number {
  const dq = Math.abs(a.q - b.q);
  const dr = Math.abs(a.r - b.r);
  const ds = Math.abs(-a.q - a.r - (-b.q - b.r));
  return (dq + dr + ds) / 2;
}

const px = (pos: Axial) => axialToPixel(pos, HEX_SIZE, PAD_X, PAD_Y);

const app = document.querySelector<HTMLDivElement>('#app')!;
app.innerHTML = `
  <header class="topbar">
    <div class="brand-group">
      <span class="code-badge" id="code-badge">PROJECT 571 · 100v100</span>
      <!-- 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
      <div class="speed-group" id="mode-group" title="切换对战模式并重开 100v100 沙盘">
        <button type="button" data-mode="pve" class="active">人打 AI</button>
        <button type="button" data-mode="eve">AI 打 AI</button>
      </div>
      -->
      <div class="vp-bar">
        <span>兵力</span>
        <span class="vp-blue" id="force-blue">蓝 100队 (9200)</span>
        <span>vs</span>
        <span class="vp-red" id="force-red">红 100队 (9200)</span>
        <span style="color:var(--border)">|</span>
        <span id="casualty-stat" style="color:var(--muted)">蓝歼 0 · 红歼 0</span>
      </div>
    </div>
    <div class="clock-controls">
      <div class="tick-readout" id="tick-box">
        <div><strong id="tick-num">T+00</strong><span class="mode-tag" id="mode-tag">评定暂停</span></div>
        <div class="pulse-progress" id="pulse-bar"></div>
      </div>
      <div class="speed-group" id="speed-group">
        <button type="button" data-action="pause" class="active" title="空格键 暂停/继续">⏸ 暂停</button>
        <button type="button" data-speed="2000">0.5×</button>
        <button type="button" data-speed="1000">1× (1s)</button>
        <button type="button" data-speed="500">2×</button>
        <button type="button" data-speed="250">4×</button>
        <button type="button" data-speed="100" title="超频极速：每秒推进 10 回合">10×</button>
      </div>
      <button type="button" id="btn-step" title="单步推进 1 回合 (快捷键 N)">⏭ +1</button>
      <!-- 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
      <button type="button" id="btn-surrender" title="主动结束当前人机局并写入 SQLite 结算战绩">收兵结算</button>
      -->
      <select id="scale-select" title="每方兵力（80% 步兵 + 20% 炮兵）；规模越大单步越慢">
        <option value="50">50 vs 50</option>
        <option value="100" selected>100 vs 100</option>
        <option value="250">250 vs 250</option>
        <option value="500">500 vs 500</option>
        <option value="1000">1000 vs 1000</option>
        <option value="2500">2500 vs 2500</option>
      </select>
      <button type="button" id="btn-reset">重开新局</button>
      <!-- 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
      <div class="auth-bar" id="auth-bar"></div>
      -->
    </div>
  </header>
  <div class="workspace">
    <div class="board-stage">
      <div id="victory-banner" class="victory-banner" hidden></div>
      <svg id="hex-svg" xmlns="http://www.w3.org/2000/svg"></svg>
      <div class="board-hint" id="board-hint"></div>
    </div>
    <aside class="inspector">
      <section class="card" id="batch-card"></section>
      <section class="card" id="selection-card"></section>
      <section class="card">
        <h3><span id="rules-title">核心规则 (100 vs 100)</span><span id="rules-units">200 UNITS</span></h3>
        <div style="font-size:12px;color:var(--muted);line-height:1.55;">
          • <strong id="rules-scale">师级会战</strong>：每牌 1 个连，<code id="rules-board">32×24</code> 棋盘，双方各 <strong id="rules-comp">80 步兵 + 20 炮兵</strong>（共 200 队），支持 <code>10×</code> 超频推演。<br/>
          • <strong>堆叠仅降攻击、防御不变</strong>：同格每多 1 队攻击 <code>-18%</code>，<strong>防御 100% 不变</strong>；分格多路围攻享 <code>+20%/路</code> 夹击加成。<br/>
          • <strong>可选 AI 流派</strong>：上方可随时切换蓝/红 AI 战术风格与每局独立随机种子。
        </div>
      </section>
      <section class="card">
        <h3><span>前线电讯战报</span><span>IN-MEMORY</span></h3>
        <ul class="log-list" id="log-list"></ul>
      </section>
    </aside>
  </div>

  <!-- 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
  登录/注册弹窗
  <div class="modal-backdrop" id="auth-modal" hidden>
    <div class="modal">
      <h2>指挥官登录 / 注册</h2>
      <p style="margin:0 0 12px;font-size:12px;color:var(--muted);">登录后，【人打 AI】单局结束时会自动将胜负与战绩结算归档至 SQLite。</p>
      <div class="form-field">
        <label for="auth-username">指挥官代号（2–24 字符）</label>
        <input id="auth-username" type="text" autocomplete="username" placeholder="例如：marshal_571" />
      </div>
      <div class="form-field">
        <label for="auth-password">口令（至少 4 位）</label>
        <input id="auth-password" type="password" autocomplete="current-password" placeholder="输入密码" />
      </div>
      <div class="form-error" id="auth-error"></div>
      <div class="modal-actions">
        <button type="button" id="auth-cancel">关闭</button>
        <button type="button" id="auth-register-btn">注册新账号</button>
        <button type="button" id="auth-login-btn" style="background:rgba(74,144,226,0.3);border-color:var(--blue-bright);">登录</button>
      </div>
    </div>
  </div>

  SQLite 历史对局结算档案弹窗
  <div class="modal-backdrop" id="history-modal" hidden>
    <div class="modal" style="width:560px;">
      <h2>人机战役结算档案（SQLite）</h2>
      <div id="history-content"></div>
      <div class="modal-actions" style="margin-top:12px;">
        <button type="button" id="history-close">关闭</button>
      </div>
    </div>
  </div>
  -->
`;

const svgEl = document.getElementById('hex-svg') as unknown as SVGSVGElement;

async function api<T>(url: string, body?: unknown): Promise<T> {
  const res = await fetch(url, {
    method: body !== undefined ? 'POST' : 'GET',
    headers: body !== undefined ? { 'Content-Type': 'application/json' } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const data = await res.json();
  if (!res.ok) {
    throw new Error(data?.error || `请求失败 (${res.status})`);
  }
  return data as T;
}

function setPaused(nextPaused: boolean) {
  paused = nextPaused;
  pulseElapsedMs = 0;
  updateClockUI();
}

function setSpeed(ms: number) {
  tickIntervalMs = ms;
  paused = false;
  pulseElapsedMs = 0;
  updateClockUI();
}

function updateClockUI() {
  const box = document.getElementById('tick-box')!;
  const tag = document.getElementById('mode-tag')!;
  const bar = document.getElementById('pulse-bar')!;
  box.classList.toggle('running', !paused);
  tag.textContent = paused ? '评定暂停' : `${(tickIntervalMs / 1000).toFixed(2).replace(/\.?0+$/, '')}s/回合`;
  if (paused) bar.style.width = '0%';

  document.querySelectorAll<HTMLButtonElement>('#speed-group button').forEach((btn) => {
    if (btn.dataset.action === 'pause') {
      btn.classList.toggle('active', paused);
    } else {
      btn.classList.toggle('active', !paused && Number(btn.dataset.speed) === tickIntervalMs);
    }
  });
}

/* 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
async function refreshUser() {
  const res = await api<{ user: User | null }>('/api/auth/me');
  currentUser = res.user;
  renderAuthBar();
}

function renderAuthBar() {
  const bar = document.getElementById('auth-bar')!;
  bar.replaceChildren();
  if (currentUser) {
    const badge = document.createElement('span');
    badge.className = 'commander-badge';
    badge.textContent = `★ ${currentUser.username} (${currentUser.wins}胜 ${currentUser.losses}负)`;
    const histBtn = document.createElement('button');
    histBtn.textContent = '结算档案';
    histBtn.onclick = () => void openHistoryModal();
    const outBtn = document.createElement('button');
    outBtn.textContent = '登出';
    outBtn.onclick = async () => {
      await api('/api/auth/logout', {});
      currentUser = null;
      state = await api<GameState>('/api/state');
      renderAuthBar();
      render();
    };
    bar.append(badge, histBtn, outBtn);
  } else {
    const btn = document.createElement('button');
    btn.textContent = '登录 / 注册';
    btn.onclick = () => {
      document.getElementById('auth-error')!.textContent = '';
      document.getElementById('auth-modal')!.hidden = false;
    };
    bar.append(btn);
  }
}

async function openHistoryModal() {
  const modal = document.getElementById('history-modal')!;
  const box = document.getElementById('history-content')!;
  box.textContent = '正在读取 SQLite 结算记录…';
  modal.hidden = false;
  try {
    const res = await api<{ records: MatchRecord[] }>('/api/matches/history');
    if (res.records.length === 0) {
      box.innerHTML = '<p style="font-size:13px;color:var(--muted);">暂无已结算的人机战役。</p>';
      return;
    }
    const table = document.createElement('table');
    table.className = 'history-table';
    table.innerHTML = `<thead><tr><th>剧本</th><th>结果</th><th>回合</th><th>歼敌/战损</th><th>结算时间</th></tr></thead>`;
    const tbody = document.createElement('tbody');
    for (const r of res.records) {
      const tr = document.createElement('tr');
      const winText = r.winner === 'blue' ? '<span style="color:var(--green)">胜利</span>' : '<span style="color:var(--red-bright)">失利</span>';
      const dt = new Date(r.settled_at).toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' });
      tr.innerHTML = `<td>${r.scenario_title}</td><td>${winText}</td><td>T+${r.ticks}</td><td>${r.enemies_destroyed} / ${r.units_lost}</td><td>${dt}</td>`;
      tbody.append(tr);
    }
    table.append(tbody);
    box.replaceChildren(table);
  } catch (err) {
    box.textContent = err instanceof Error ? err.message : '加载失败';
  }
}

*/
/** 推进回合的响应只带每格控制方（tile_ctrl），在本地已有的格子数据上原地更新，省去每回合重传全部格子。 */
async function withTiles(next: GameState): Promise<GameState> {
  if (next.tiles && next.tiles.length) return next;
  const prev = state;
  if (next.tile_ctrl && prev?.tiles?.length && prev.cols === next.cols && prev.rows === next.rows && prev.tiles.length === next.tile_ctrl.length) {
    const tiles = prev.tiles;
    const ctrl = next.tile_ctrl;
    for (let i = 0; i < tiles.length; i++) {
      tiles[i].controller = ctrl.charCodeAt(i) === 98 /* 'b' */ ? 'blue' : 'red';
    }
    next.tiles = tiles;
    return next;
  }
  // 本地还没有格子数据（或地图变了）：取一次完整快照
  return api<GameState>('/api/state');
}

async function advanceTick(steps = 1) {
  if (tickInFlight || !state) return;
  if (state.winner) {
    setPaused(true);
    return;
  }
  tickInFlight = true;
  try {
    // 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
    // const wasFinished = !!state.winner;
    state = await withTiles(await api<GameState>('/api/tick', { steps }));
    const aliveSet = new Set(state.units.map((u) => u.id));
    selectedUnitIds = selectedUnitIds.filter((id) => aliveSet.has(id));
    if (state.winner) {
      setPaused(true);
      // 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
      // if (!wasFinished && currentUser && state.mode === 'pve') {
      //   await refreshUser();
      // }
    }
    render();
  } finally {
    tickInFlight = false;
  }
}

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
async function issueOrder(unitIds: string[], target: Axial, hold = false) {
  if (!state || state.mode === 'eve' || unitIds.length === 0) return;
  state = await api<GameState>('/api/order', {
    unit_ids: unitIds,
    q: target.q,
    r: target.r,
    hold,
  });
  render();
}

function firstBlueArtillery(st: GameState): string[] {
  const art = st.units.find((u) => u.faction === 'blue' && u.kind === 'artillery');
  return art ? [art.id] : [];
}

*/
async function startMode(mode?: GameMode) {
  setPaused(true);
  const payload: Record<string, string | number> = {};
  if (mode) payload.mode = mode;
  const scaleSel = document.getElementById('scale-select') as HTMLSelectElement | null;
  if (scaleSel) payload.units_per_side = Number(scaleSel.value);
  if (state) {
    payload.blue_ai = state.blue_ai;
    payload.red_ai = state.red_ai;
  }
  state = await api<GameState>('/api/reset', payload);
  // 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
  // selectedUnitIds = state.mode === 'pve' ? firstBlueArtillery(state) : [];
  selectedUnitIds = [];
  selectedHex = null;
  render();
}

async function updateDoctrines(blueAI: AIDoctrine, redAI: AIDoctrine) {
  state = await api<GameState>('/api/ai', { blue_ai: blueAI, red_ai: redAI });
  render();
}

function svgNode<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attrs: Record<string, string | number> = {},
  text?: string,
): SVGElementTagNameMap[K] {
  const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [k, v] of Object.entries(attrs)) {
    el.setAttribute(k, String(v));
  }
  if (text !== undefined) el.textContent = text;
  return el;
}

function ensureStaticGrid(st: GameState) {
  const gridKey = `${st.cols}x${st.rows}`;
  if (cachedGridKey === gridKey) return;
  cachedGridKey = gridKey;
  gridCols = st.cols;
  tilePolys = [];
  frontSegCache.clear();
  counterEls.clear();
  currentStacks = new Map();

  const { width, height } = boardDimensions(st.cols, st.rows, HEX_SIZE, PAD_X, PAD_Y);
  svgEl.setAttribute('viewBox', `0 0 ${width} ${height}`);
  svgEl.replaceChildren();

  const defs = svgNode('defs');
  const makeMarker = (id: string, color: string) => {
    const m = svgNode('marker', {
      id,
      viewBox: '0 0 10 10',
      refX: 8,
      refY: 5,
      markerWidth: 4.5,
      markerHeight: 4.5,
      orient: 'auto-start-reverse',
    });
    m.append(svgNode('path', { d: 'M 0 1 L 10 5 L 0 9 z', fill: color }));
    return m;
  };
  defs.append(
    makeMarker('arrow-blue', '#6fb1ff'),
    makeMarker('arrow-red', '#ff7b7b'),
    makeMarker('arrow-art', '#fb923c'),
  );
  // 兵牌图标 + 兵力条底槽：每个牌子只用 <use> 引用，DOM 节点从 ~8 个降到 4 个
  for (const kind of ['inf', 'art'] as const) {
    const sym = svgNode('symbol', { id: `ctr-${kind}`, overflow: 'visible' });
    if (kind === 'art') {
      sym.append(svgNode('circle', { cx: 0, cy: -3.2, r: 2.6, fill: '#fdba74' }));
    } else {
      sym.append(
        svgNode('line', { x1: -6.5, y1: -6.5, x2: 6.5, y2: 0.2, stroke: '#e2e8f0', 'stroke-width': 0.9 }),
        svgNode('line', { x1: 6.5, y1: -6.5, x2: -6.5, y2: 0.2, stroke: '#e2e8f0', 'stroke-width': 0.9 }),
      );
    }
    sym.append(svgNode('rect', { x: -9, y: 3, width: 18, height: 2.2, fill: '#0f172a' }));
    defs.append(sym);
  }

  const tileLayer = svgNode('g');
  const n = st.tiles.length;
  tileCtrl = new Uint8Array(n); // 初始多边形底色为中立，对应 0
  for (let i = 0; i < n; i++) {
    const tile = st.tiles[i];
    if (tileIdx(tile.pos) !== i) console.warn('tile order mismatch at', i);
    const center = px(tile.pos);
    const poly = svgNode('polygon', {
      class: 'hex-poly hex-cell',
      points: hexPolygonPoints(center, HEX_SIZE - 0.35),
      fill: FILL_NEUTRAL,
      stroke: '#283648',
      'stroke-width': 0.8,
    });
    poly.dataset.i = String(i);
    tilePolys.push(poly);
    tileLayer.append(poly);
  }
  // 邻格表（边号顺序同 EDGE_NEIGHBORS，与 hexVertices 的边一一对应）
  tileNbr = new Int32Array(n * 6);
  for (let i = 0; i < n; i++) {
    const pos = st.tiles[i].pos;
    for (let k = 0; k < 6; k++) {
      const d = EDGE_NEIGHBORS[k];
      tileNbr[i * 6 + k] = tileIdx({ q: pos.q + d.q, r: pos.r + d.r });
    }
  }
  // 事件委托：整张底图只挂 2 个监听，而不是每格 2 个
  tileLayer.addEventListener('click', (ev) => {
    const poly = (ev.target as Element).closest<SVGPolygonElement>('polygon.hex-cell');
    if (!poly) return;
    ev.preventDefault();
    if (suppressClickOnce) {
      suppressClickOnce = false;
      return;
    }
    const tile = state?.tiles[Number(poly.dataset.i)];
    if (tile) handleHexClick(tile);
  });
/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
  tileLayer.addEventListener('contextmenu', (ev) => {
    const poly = (ev.target as Element).closest<SVGPolygonElement>('polygon.hex-cell');
    if (!poly) return;
    ev.preventDefault();
    const tile = state?.tiles[Number(poly.dataset.i)];
    if (tile && state && state.mode === 'pve' && selectedUnitIds.length > 0) {
      void issueOrder(selectedUnitIds, tile.pos);
    }
  });
*/

  frontLayer = svgNode('g');
  rangeLayer = svgNode('g');
  selectionLayer = svgNode('g');
  routeLayer = svgNode('g');
  combatLayer = svgNode('g');
  unitLayer = svgNode('g');
  dragLayer = svgNode('g');
  attachCounterHandlers(unitLayer);

  svgEl.append(defs, tileLayer, frontLayer, rangeLayer, selectionLayer, routeLayer, combatLayer, unitLayer, dragLayer);
}

function renderDragBox() {
  if (!dragLayer) return;
  dragLayer.replaceChildren();
  if (!dragStart || !dragCurrent) return;
  const x = Math.min(dragStart.x, dragCurrent.x);
  const y = Math.min(dragStart.y, dragCurrent.y);
  const w = Math.abs(dragCurrent.x - dragStart.x);
  const h = Math.abs(dragCurrent.y - dragStart.y);
  if (w < 4 && h < 4) return;
  dragLayer.append(
    svgNode('rect', {
      x,
      y,
      width: w,
      height: h,
      fill: 'rgba(111, 177, 255, 0.16)',
      stroke: '#6fb1ff',
      'stroke-width': 1.4,
      'stroke-dasharray': '4 3',
      'pointer-events': 'none',
    }),
  );
}

const CTRL_CODE = { blue: 1, red: 2, neutral: 0 } as const;
const CTRL_FILL = [FILL_NEUTRAL, FILL_BLUE, FILL_RED];

function frontSegment(i: number, k: number, st: GameState): string {
  const key = i * 6 + k;
  let seg = frontSegCache.get(key);
  if (seg === undefined) {
    const verts = hexVertices(px(st.tiles[i].pos), HEX_SIZE - 0.3);
    const v1 = verts[k];
    const v2 = verts[(k + 1) % 6];
    seg = `M${v1.x.toFixed(1)},${v1.y.toFixed(1)}L${v2.x.toFixed(1)},${v2.y.toFixed(1)}`;
    frontSegCache.set(key, seg);
  }
  return seg;
}

/** 以 (tip 前方 fwd、后方 back、半宽 half) 构造箭头三角形的路径，等价于 marker 的箭头形状。 */
function arrowHead(x: number, y: number, dx: number, dy: number, scale: number): string {
  const len = Math.hypot(dx, dy);
  if (len < 1e-6) return '';
  const ux = dx / len;
  const uy = dy / len;
  const nx = -uy;
  const ny = ux;
  const tipX = x + ux * 2 * scale;
  const tipY = y + uy * 2 * scale;
  const b1x = x - ux * 8 * scale + nx * 4 * scale;
  const b1y = y - uy * 8 * scale + ny * 4 * scale;
  const b2x = x - ux * 8 * scale - nx * 4 * scale;
  const b2y = y - uy * 8 * scale - ny * 4 * scale;
  return `M${tipX.toFixed(1)},${tipY.toFixed(1)}L${b1x.toFixed(1)},${b1y.toFixed(1)}L${b2x.toFixed(1)},${b2y.toFixed(1)}Z`;
}

function circlePath(cx: number, cy: number, r: number): string {
  return `M${(cx - r).toFixed(1)},${cy.toFixed(1)}a${r},${r} 0 1 0 ${2 * r},0a${r},${r} 0 1 0 ${-2 * r},0`;
}

function mergedPath(d: string, attrs: Record<string, string | number>) {
  return d ? svgNode('path', { d, 'pointer-events': 'none', ...attrs }) : null;
}

function buildCounter(idx: number, top: Unit, stackLen: number, hasSelected: boolean, tpl: { max_strength: number } | undefined): CounterEl {
  const c = px(top.pos);
  const isBlue = top.faction === 'blue';
  const g = svgNode('g', {
    class: 'unit-counter',
    transform: `translate(${c.x.toFixed(1)}, ${c.y.toFixed(1)})`,
  });
  g.dataset.i = String(idx);

  const w = 23;
  const h = 17;
  if (stackLen > 1) {
    g.append(
      svgNode('rect', {
        x: -w / 2 + 2,
        y: -h / 2 - 2.5,
        width: w,
        height: h,
        rx: 2.5,
        fill: isBlue ? '#13315c' : '#5c1515',
        stroke: isBlue ? '#60a5fa' : '#f87171',
        'stroke-width': 0.8,
      }),
    );
  }
  g.append(
    svgNode('rect', {
      class: 'counter-body',
      x: -w / 2,
      y: -h / 2 - 0.5,
      width: w,
      height: h,
      rx: 2.5,
      fill: isBlue ? '#1d4d8c' : '#8c2323',
      stroke: hasSelected ? '#fde047' : isBlue ? '#7cb8ff' : '#ff9494',
      'stroke-width': hasSelected ? 1.8 : 0.95,
    }),
    svgNode('use', { href: top.kind === 'artillery' ? '#ctr-art' : '#ctr-inf' }),
  );
  const bar = svgNode('rect', { x: -9, y: 3, width: 0, height: 2.2, fill: '#f59e0b' });
  g.append(bar);

  if (stackLen > 1) {
    g.append(
      svgNode('rect', { x: 3, y: -14.5, width: 12, height: 7.5, rx: 2, fill: '#eab308' }),
      svgNode('text', { x: 9, y: -8.6, 'text-anchor': 'middle', fill: '#111', 'font-size': 6.2, 'font-weight': '800' }, `×${stackLen}`),
    );
  }
  void tpl;
  return { g, bar, sig: '', barW: -1 };
}

/** 兵牌点击 / 右键走事件委托：整层只挂 2 个监听，处理时读取最新的 state 与 currentStacks。 */
function attachCounterHandlers(layer: SVGGElement) {
  layer.addEventListener('click', (ev) => {
    const g = (ev.target as Element).closest<SVGGElement>('g.unit-counter');
    const st = state;
    if (!g || !st) return;
    ev.stopPropagation();
    if (suppressClickOnce) {
      suppressClickOnce = false;
      return;
    }
    const stack = currentStacks.get(Number(g.dataset.i));
    if (!stack || stack.length === 0) return;
    const selectedSet = new Set(selectedUnitIds);
    const topUnit = stack.find((u) => selectedSet.has(u.id)) ?? stack[0];
    selectedUnitIds = [];
    selectedHex = topUnit.pos;
    render();
    /* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
    const isBlue = topUnit.faction === 'blue';
    if (st.mode === 'eve') {
      selectedUnitIds = [];
      selectedHex = topUnit.pos;
      render();
      return;
    }
    if (isBlue) {
      if ((ev as MouseEvent).shiftKey) {
        const idsInHex = stack.map((u) => u.id);
        const allSelected = idsInHex.every((id) => selectedUnitIds.includes(id));
        if (allSelected) {
          selectedUnitIds = selectedUnitIds.filter((id) => !idsInHex.includes(id));
        } else {
          selectedUnitIds = [...new Set([...selectedUnitIds, ...idsInHex])];
        }
      } else {
        const idxInStack = stack.findIndex((u) => selectedUnitIds.length === 1 && u.id === selectedUnitIds[0]);
        const nextUnit = idxInStack >= 0 ? stack[(idxInStack + 1) % stack.length] : stack[0];
        selectedUnitIds = [nextUnit.id];
      }
      selectedHex = topUnit.pos;
      render();
    } else if (selectedUnitIds.length > 0) {
      void issueOrder(selectedUnitIds, topUnit.pos);
    } else {
      selectedUnitIds = [];
      selectedHex = topUnit.pos;
      render();
    }
    */
  });
/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
  layer.addEventListener('contextmenu', (ev) => {
    const g = (ev.target as Element).closest<SVGGElement>('g.unit-counter');
    const st = state;
    if (!g || !st) return;
    ev.preventDefault();
    ev.stopPropagation();
    const stack = currentStacks.get(Number(g.dataset.i));
    if (!stack || stack.length === 0) return;
    const selectedSet = new Set(selectedUnitIds);
    const topUnit = stack.find((u) => selectedSet.has(u.id)) ?? stack[0];
    if (st.mode === 'pve' && selectedUnitIds.length > 0) {
      void issueOrder(selectedUnitIds, topUnit.pos);
    }
  });
*/
}

function renderBoard(st: GameState) {
  ensureStaticGrid(st);

  frontLayer.replaceChildren();
  rangeLayer.replaceChildren();
  selectionLayer.replaceChildren();
  routeLayer.replaceChildren();
  combatLayer.replaceChildren();

  // 底图只在控制方变化的格子上写 DOM
  const nTiles = st.tiles.length;
  for (let i = 0; i < nTiles; i++) {
    const code = CTRL_CODE[st.tiles[i].controller as keyof typeof CTRL_CODE] ?? 0;
    if (tileCtrl[i] !== code) {
      tileCtrl[i] = code;
      tilePolys[i].setAttribute('fill', CTRL_FILL[code]);
    }
  }

  // 蓝红交界战线合并为单条 <path>：全程用格下标与邻格表，边段字符串按需缓存
  const frontParts: string[] = [];
  for (let i = 0; i < nTiles; i++) {
    if (tileCtrl[i] !== 1) continue;
    for (let k = 0; k < 6; k++) {
      const j = tileNbr[i * 6 + k];
      if (j >= 0 && tileCtrl[j] === 2) frontParts.push(frontSegment(i, k, st));
    }
  }
  if (frontParts.length > 0) {
    frontLayer.append(
      svgNode('path', {
        d: frontParts.join(''),
        fill: 'none',
        stroke: '#f8fafc',
        'stroke-width': 1.9,
        'stroke-opacity': 0.82,
        'pointer-events': 'none',
      }),
    );
  }

  const selectedSet = new Set(selectedUnitIds);
  const primarySelected = st.units.find((u) => u.id === selectedUnitIds[0]) ?? null;
  const primaryTpl = primarySelected ? st.templates[primarySelected.kind] : null;

  // 单选 1 门炮兵时绘制射程圈（合并为一条 path，射程 10 格时也只有 1 个节点）
  if (selectedUnitIds.length === 1 && primarySelected && primaryTpl && primaryTpl.range >= 2) {
    let rangeD = '';
    for (const tile of st.tiles) {
      const d = hexDistance(primarySelected.pos, tile.pos);
      if (d >= 2 && d <= primaryTpl.range) {
        const v = hexVertices(px(tile.pos), HEX_SIZE - 1.8);
        rangeD += `M${v.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join('L')}Z`;
      }
    }
    const rangePath = mergedPath(rangeD, {
      fill: 'rgba(251, 146, 60, 0.11)',
      stroke: 'rgba(251, 146, 60, 0.6)',
      'stroke-width': 1,
    });
    if (rangePath) rangeLayer.append(rangePath);
  }

  // 高亮已选中部队所在格
  const highlighted = new Set<number>();
  if (selectedHex) highlighted.add(tileIdx(selectedHex));
  if (selectedSet.size > 0) {
    for (const u of st.units) {
      if (selectedSet.has(u.id)) highlighted.add(tileIdx(u.pos));
    }
  }
  for (const i of highlighted) {
    if (i < 0 || i >= nTiles) continue;
    selectionLayer.append(
      svgNode('polygon', {
        points: hexPolygonPoints(px(st.tiles[i].pos), HEX_SIZE - 1.4),
        fill: 'none',
        stroke: '#fde047',
        'stroke-width': 1.8,
        'pointer-events': 'none',
      }),
    );
  }

  // 行军路线与炮击瞄准线：选中部队逐个绘制完整路径（带 marker 箭头）；
  // 未选中部队按"阵营 / 炮击"合并成少数几条 <path>，箭头改为同形状的三角形一并合并。
  let blueD = '';
  let redD = '';
  let artD = '';
  let blueHead = '';
  let redHead = '';
  let artHead = '';
  for (const u of st.units) {
    const showFullIntel = u.faction === 'blue' || st.mode === 'eve';
    const isSel = selectedSet.has(u.id);
    if (u.bombard_target && showFullIntel) {
      const p1 = px(u.pos);
      const p2 = px(u.bombard_target);
      const midX = (p1.x + p2.x) / 2;
      const midY = (p1.y + p2.y) / 2 - 15;
      const d = `M ${p1.x.toFixed(1)} ${p1.y.toFixed(1)} Q ${midX.toFixed(1)} ${midY.toFixed(1)} ${p2.x.toFixed(1)} ${p2.y.toFixed(1)}`;
      if (isSel) {
        routeLayer.append(
          svgNode('path', {
            d,
            fill: 'none',
            stroke: '#fb923c',
            'stroke-width': 1.8,
            'stroke-opacity': 0.95,
            'stroke-dasharray': '4 3',
            'marker-end': 'url(#arrow-art)',
            'pointer-events': 'none',
          }),
        );
      } else {
        artD += d;
        artHead += arrowHead(p2.x, p2.y, p2.x - midX, p2.y - midY, 0.495);
      }
    }
    if (!u.path || u.path.length === 0) continue;
    if (isSel) {
      const pts = [px(u.pos), ...u.path.map((p) => px(p))];
      routeLayer.append(
        svgNode('polyline', {
          points: pts.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' '),
          fill: 'none',
          stroke: u.faction === 'blue' ? '#93c5fd' : '#ff7b7b',
          'stroke-width': 2.2,
          'stroke-opacity': 0.95,
          'marker-end': u.faction === 'blue' ? 'url(#arrow-blue)' : 'url(#arrow-red)',
          'pointer-events': 'none',
        }),
      );
    } else {
      const a = px(u.pos);
      const b = px(u.path[0]);
      const seg = `M${a.x.toFixed(1)},${a.y.toFixed(1)}L${b.x.toFixed(1)},${b.y.toFixed(1)}`;
      const head = arrowHead(b.x, b.y, b.x - a.x, b.y - a.y, 0.5625);
      if (u.faction === 'blue') {
        blueD += seg;
        blueHead += head;
      } else {
        redD += seg;
        redHead += head;
      }
    }
  }
  const routeParts = [
    mergedPath(artD, { fill: 'none', stroke: '#fb923c', 'stroke-width': 1.1, 'stroke-opacity': 0.45, 'stroke-dasharray': '4 3' }),
    mergedPath(artHead, { fill: '#fb923c', 'fill-opacity': 0.45 }),
    mergedPath(blueD, { fill: 'none', stroke: '#4a90e2', 'stroke-width': 1.25, 'stroke-opacity': 0.58 }),
    mergedPath(blueHead, { fill: '#4a90e2', 'fill-opacity': 0.58 }),
    mergedPath(redD, { fill: 'none', stroke: '#ff7b7b', 'stroke-width': 1.25, 'stroke-opacity': 0.58 }),
    mergedPath(redHead, { fill: '#ff7b7b', 'fill-opacity': 0.58 }),
  ];
  for (const el of routeParts) if (el) routeLayer.append(el);

  // 战斗事件：炮击弧线与圈标各合并为一条 <path>
  let arcD = '';
  let rangedCircles = '';
  let meleeCircles = '';
  for (const ev of st.events) {
    const cTarget = px(ev.at);
    if (ev.kind === 'ranged') {
      for (const src of ev.from) {
        const cSrc = px(src);
        const mx = (cSrc.x + cTarget.x) / 2;
        const my = (cSrc.y + cTarget.y) / 2 - 18;
        arcD += `M ${cSrc.x.toFixed(1)} ${cSrc.y.toFixed(1)} Q ${mx.toFixed(1)} ${my.toFixed(1)} ${cTarget.x.toFixed(1)} ${cTarget.y.toFixed(1)}`;
      }
      rangedCircles += circlePath(cTarget.x, cTarget.y, 12.5);
    } else {
      meleeCircles += circlePath(cTarget.x, cTarget.y, 10.5);
    }
  }
  const combatParts = [
    mergedPath(arcD, { fill: 'none', stroke: '#f97316', 'stroke-width': 1.6, 'stroke-opacity': 0.78 }),
    mergedPath(rangedCircles, { fill: 'none', stroke: '#fb923c', 'stroke-width': 1.6, 'stroke-dasharray': '3 2' }),
    mergedPath(meleeCircles, { fill: 'none', stroke: '#facc15', 'stroke-width': 1.6, 'stroke-dasharray': '3 2' }),
  ];
  for (const el of combatParts) if (el) combatLayer.append(el);

  // 兵牌：按格下标做差量更新（同格同签名只改兵力条宽度；其余新建/删除），点击走事件委托
  const stacks = new Map<number, Unit[]>();
  for (const u of st.units) {
    const idx = tileIdx(u.pos);
    const arr = stacks.get(idx);
    if (arr) arr.push(u);
    else stacks.set(idx, [u]);
  }
  currentStacks = stacks;

  for (const [idx, stack] of stacks) {
    const topUnit = stack.find((u) => selectedSet.has(u.id)) ?? stack[0];
    const hasSelectedInStack = stack.some((u) => selectedSet.has(u.id));
    const sig = `${topUnit.faction}|${topUnit.kind}|${stack.length}|${hasSelectedInStack ? 1 : 0}`;
    let ce = counterEls.get(idx);
    if (!ce || ce.sig !== sig) {
      ce?.g.remove();
      ce = buildCounter(idx, topUnit, stack.length, hasSelectedInStack, st.templates[topUnit.kind]);
      ce.sig = sig;
      counterEls.set(idx, ce);
      unitLayer.append(ce.g);
    }
    const maxStr = Math.max(1, st.templates[topUnit.kind]?.max_strength ?? 100);
    const strRatio = Math.max(0, Math.min(1, topUnit.strength / maxStr));
    const barW = Math.round(18 * strRatio * 10) / 10;
    if (ce.barW !== barW) {
      ce.barW = barW;
      ce.bar.setAttribute('width', String(barW));
    }
  }
  for (const [idx, ce] of counterEls) {
    if (!stacks.has(idx)) {
      ce.g.remove();
      counterEls.delete(idx);
    }
  }

  renderDragBox();
}

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
// SVG 坐标转换（用于鼠标拖拽拉框选兵）
function clientToSvgPoint(clientX: number, clientY: number): Point | null {
  const ctm = svgEl.getScreenCTM();
  if (!ctm) return null;
  const pt = svgEl.createSVGPoint();
  pt.x = clientX;
  pt.y = clientY;
  const res = pt.matrixTransform(ctm.inverse());
  return { x: res.x, y: res.y };
}

svgEl.addEventListener('mousedown', (ev) => {
  if (ev.button !== 0 || !state || state.mode !== 'pve') return;
  const p = clientToSvgPoint(ev.clientX, ev.clientY);
  if (!p) return;
  dragStart = p;
  dragCurrent = p;
});

window.addEventListener('mousemove', (ev) => {
  if (!dragStart) return;
  const p = clientToSvgPoint(ev.clientX, ev.clientY);
  if (!p) return;
  dragCurrent = p;
  renderDragBox();
});

window.addEventListener('mouseup', (ev) => {
  if (!dragStart || !dragCurrent || !state) {
    dragStart = null;
    dragCurrent = null;
    return;
  }
  const minX = Math.min(dragStart.x, dragCurrent.x);
  const maxX = Math.max(dragStart.x, dragCurrent.x);
  const minY = Math.min(dragStart.y, dragCurrent.y);
  const maxY = Math.max(dragStart.y, dragCurrent.y);
  const movedEnough = maxX - minX >= 8 || maxY - minY >= 8;

  dragStart = null;
  dragCurrent = null;
  renderDragBox();

  if (!movedEnough || state.mode !== 'pve') return;
  suppressClickOnce = true;

  const hits = state.units
    .filter((u) => {
      if (u.faction !== 'blue') return false;
      const c = px(u.pos);
      return c.x >= minX && c.x <= maxX && c.y >= minY && c.y <= maxY;
    })
    .map((u) => u.id);

  if (hits.length > 0) {
    selectedUnitIds = ev.shiftKey ? [...new Set([...selectedUnitIds, ...hits])] : hits;
    render();
  }
});

*/
function handleHexClick(tile: Tile) {
  if (!state) return;
  selectedUnitIds = [];
  selectedHex = tile.pos;
  render();
}

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
function handleHexClickPve(tile: Tile) {
  if (!state) return;
  if (state.mode === 'eve') {
    selectedUnitIds = [];
    selectedHex = tile.pos;
    render();
    return;
  }

  const friendlyAtTile = state.units.filter((u) => u.faction === 'blue' && sameAxial(u.pos, tile.pos));
  if (selectedUnitIds.length > 0) {
    const allAtSameTile = selectedUnitIds.every((id) => {
      const u = state!.units.find((x) => x.id === id);
      return u && sameAxial(u.pos, tile.pos);
    });
    if (!allAtSameTile) {
      void issueOrder(selectedUnitIds, tile.pos);
      return;
    }
  }

  if (friendlyAtTile.length > 0) {
    selectedUnitIds = [friendlyAtTile[0].id];
    selectedHex = tile.pos;
    render();
    return;
  }

  selectedUnitIds = [];
  selectedHex = tile.pos;
  render();
}

*/

function renderBatchCard(st: GameState) {
  const card = document.getElementById('batch-card')!;
  card.replaceChildren();
  const h3 = document.createElement('h3');
  h3.innerHTML = `<span>AI 战术流派与大兵团编组</span><span>${st.mode === 'eve' ? 'AI VS AI' : 'PVE'}</span>`;
  card.append(h3);

  const docBox = document.createElement('div');
  docBox.className = 'doctrine-row';

  const makeSelect = (label: string, color: string, current: AIDoctrine, onChange: (val: AIDoctrine) => void) => {
    const field = document.createElement('div');
    field.className = 'doctrine-field';
    const lbl = document.createElement('span');
    lbl.style.cssText = `font-weight:700;color:${color};`;
    lbl.textContent = label;
    const sel = document.createElement('select');
    sel.className = 'doctrine-select';
    for (const d of st.doctrines) {
      const opt = document.createElement('option');
      opt.value = d.id;
      opt.textContent = d.name;
      opt.title = d.description;
      if (d.id === current) opt.selected = true;
      sel.append(opt);
    }
    sel.onchange = () => onChange(sel.value as AIDoctrine);
    field.append(lbl, sel);
    return field;
  };

  if (st.mode === 'eve') {
    docBox.append(
      makeSelect('蓝方 AI', 'var(--blue-bright)', st.blue_ai, (val) => void updateDoctrines(val, st.red_ai)),
      makeSelect('红方 AI', 'var(--red-bright)', st.red_ai, (val) => void updateDoctrines(st.blue_ai, val)),
    );
    card.append(docBox);

    const p = document.createElement('div');
    p.style.cssText = 'font-size:11.5px;color:var(--muted);line-height:1.45;';
    p.innerHTML = `${st.units_per_side} vs ${st.units_per_side} 推演（每牌 1 个连）：按 <code>Space</code> 或开启顶栏 <code>4× / 10×</code> 超频，观察 ${st.units_per_side * 2} 个连阵线对撞！`;
    card.append(p);
    return;
  }

  docBox.append(makeSelect('红方 AI', 'var(--red-bright)', st.red_ai, (val) => void updateDoctrines(st.blue_ai, val)));
  card.append(docBox);

  const row = document.createElement('div');
  row.className = 'bn-add-row';
  const blueInf = st.units.filter((u) => u.faction === 'blue' && u.kind === 'infantry').map((u) => u.id);
  const blueArt = st.units.filter((u) => u.faction === 'blue' && u.kind === 'artillery').map((u) => u.id);
  const blueAll = st.units.filter((u) => u.faction === 'blue').map((u) => u.id);

  const mkBtn = (label: string, ids: string[]) => {
    const b = document.createElement('button');
    b.textContent = label;
    b.disabled = ids.length === 0;
    b.onclick = () => {
      selectedUnitIds = ids;
      render();
    };
    return b;
  };
  row.append(
    mkBtn(`全选步兵 (${blueInf.length})`, blueInf),
    mkBtn(`全选炮兵 (${blueArt.length})`, blueArt),
    mkBtn(`全选全军 (${blueAll.length})`, blueAll),
  );
  card.append(row);
}

function renderInspector(st: GameState) {
  const box = document.getElementById('selection-card')!;
  const primary =
    st.units.find((u) => u.id === selectedUnitIds[0]) ??
    (selectedHex ? st.units.find((u) => sameAxial(u.pos, selectedHex)) : null) ??
    null;
  const hexPos = primary ? primary.pos : selectedHex ?? st.units[0]?.pos;
  if (!hexPos) {
    box.textContent = '场上已无部队。';
    return;
  }
  const tile = st.tiles.find((t) => sameAxial(t.pos, hexPos)) ?? st.tiles[0];
  const stack = st.units.filter((u) => sameAxial(u.pos, tile.pos));

  box.replaceChildren();
  const h3 = document.createElement('h3');
  h3.innerHTML = `<span>${selectedUnitIds.length > 1 ? `已框选集团 (${selectedUnitIds.length} 队)` : stack.length > 0 ? `同格驻军 (${stack.length} 队)` : '网格信息'}</span><span>(${tile.col}, ${tile.row})</span>`;
  box.append(h3);

  if (stack.length > 1) {
    const debuffPct = Math.round((1 - stack[0].attack_penalty) * 100);
    const warn = document.createElement('div');
    warn.className = 'stack-warn';
    warn.textContent = `同格堆叠 ${stack.length} 队：攻击力 -${debuffPct}%（剩余 ${Math.round(stack[0].attack_penalty * 100)}%），防御力 100% 不变。`;
    box.append(warn);
  }

  const unit = primary ?? stack[0] ?? null;
  if (unit) {
    const tpl = st.templates[unit.kind];
    const header = document.createElement('div');
    header.className = 'unit-header';
    header.innerHTML = `<strong>${selectedUnitIds.length > 1 ? `框选编队 (${selectedUnitIds.length} 个连)` : unit.name}</strong><span class="faction-pill ${unit.faction}">${unit.faction === 'blue' ? '蓝方' : '红方'}</span>`;
    box.append(header);

    const rangeDesc =
      unit.kind === 'artillery'
        ? `${tpl.range} 格（约 ${tpl.range * 0.5} km，跨格炮击）`
        : `${tpl.range} 格（约 ${tpl.range * 0.5} km）：相邻近战 + 隔格火力`;
    const atkEffDesc = `${Math.round(unit.attack_penalty * 100)}%（防御 100%）`;

    const stats = document.createElement('div');
    stats.className = 'stat-grid';
    for (const [k, v] of [
      ['兵种', tpl.name],
      ['射程', rangeDesc],
      ['兵力', `${unit.strength.toFixed(0)} / ${tpl.max_strength.toFixed(0)}`],
      ['士气 (暂冻结)', `${unit.morale.toFixed(0)} / ${tpl.max_morale.toFixed(0)}`],
      ['攻击 / 防御', `${tpl.attack.toFixed(0)} / ${tpl.defense.toFixed(0)}`],
      ['速度 / 堆叠攻效', `${tpl.speed} / ${atkEffDesc}`],
    ]) {
      const row = document.createElement('div');
      row.className = 'stat-row';
      row.innerHTML = `<span>${k}</span><b>${v}</b>`;
      stats.append(row);
    }
    box.append(stats);

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
    if (st.mode === 'pve' && unit.faction === 'blue') {
      const actions = document.createElement('div');
      actions.className = 'unit-actions';
      const holdBtn = document.createElement('button');
      holdBtn.textContent = '原地固守 / 停火 (H)';
      holdBtn.onclick = () => void issueOrder(selectedUnitIds.length ? selectedUnitIds : [unit.id], unit.pos, true);
      actions.append(holdBtn);
      box.append(actions);
    }
*/
  }
}

// 渲染耗时（毫秒）：供性能回归与无头浏览器测量读取，开销可忽略。
const perfStats = { boardMs: 0, renderMs: 0, renders: 0 };
(window as unknown as { __p571Perf: typeof perfStats }).__p571Perf = perfStats;

function render() {
  if (!state) return;
  const renderT0 = performance.now();
  const scaleSel = document.getElementById('scale-select') as HTMLSelectElement | null;
  if (scaleSel && scaleSel.value !== String(state.units_per_side)) scaleSel.value = String(state.units_per_side);
  {
    const n = state.units_per_side;
    const art = Math.floor(n / 5);
    document.getElementById('rules-title')!.textContent = `核心规则 (${n} vs ${n})`;
    document.getElementById('rules-units')!.textContent = `${n * 2} UNITS`;
    document.getElementById('rules-board')!.textContent = `${state.cols}×${state.rows}`;
    document.getElementById('rules-comp')!.textContent = `${n - art} 步兵 + ${art} 炮兵`;
    document.getElementById('rules-scale')!.textContent = state.scenario_title.replace(/^571号/, '').split(' · ')[0];
  }
  document.getElementById('code-badge')!.textContent = `PROJECT 571 · ${state.units_per_side}v${state.units_per_side}`;
  document.getElementById('force-blue')!.textContent = `蓝 ${state.blue_units}队 (${state.blue_strength})`;
  document.getElementById('force-red')!.textContent = `红 ${state.red_units}队 (${state.red_strength})`;
  document.getElementById('casualty-stat')!.textContent = `蓝歼 ${state.red_destroyed} · 红歼 ${state.blue_lost}`;
  document.getElementById('tick-num')!.textContent = `T+${String(state.tick).padStart(2, '0')}`;

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
  document.querySelectorAll<HTMLButtonElement>('#mode-group button').forEach((btn) => {
    btn.classList.toggle('active', btn.dataset.mode === state!.mode);
  });

  const surrenderBtn = document.getElementById('btn-surrender') as HTMLButtonElement;
  surrenderBtn.hidden = state.mode === 'eve';
  surrenderBtn.disabled = !!state.winner;
*/

  const hintEl = document.getElementById('board-hint')!;
  hintEl.innerHTML = `${state.units_per_side} vs ${state.units_per_side} 观战推演：右侧可分别切换蓝/红 AI 战术流派 · 按 <code>Space</code> 或点 <code>10×</code> 超频观战`;
  /* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
  if (state.mode !== 'eve') {
    hintEl.innerHTML = `${state.units_per_side} vs ${state.units_per_side} 人打 AI：<strong>按住鼠标左键拖拽拉框</strong>圈选成片部队 → 右键或左键点击目标格进军/炮击 · <code>Space</code> 推进`;
  }
  */

  const banner = document.getElementById('victory-banner')!;
  if (state.winner) {
    /* 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
    const settleTip =
      state.mode === 'eve'
        ? '（AI 自动推演局，不计入个人战绩）'
        : currentUser
          ? state.settled
            ? '（已写入 SQLite 结算档案）'
            : ''
          : '（未登录游客局，不写入 SQLite）';
    */
    banner.hidden = false;
    banner.textContent = state.win_reason || '会战结束';
  } else {
    banner.hidden = true;
  }

  const boardT0 = performance.now();
  renderBoard(state);
  perfStats.boardMs = performance.now() - boardT0;
  renderBatchCard(state);
  renderInspector(state);

  const logList = document.getElementById('log-list')!;
  logList.replaceChildren();
  for (const line of state.logs.slice(0, 22)) {
    const li = document.createElement('li');
    li.textContent = line;
    logList.append(li);
  }
  perfStats.renderMs = performance.now() - renderT0;
  perfStats.renders++;
}

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
document.getElementById('mode-group')!.addEventListener('click', (ev) => {
  const btn = (ev.target as HTMLElement).closest<HTMLButtonElement>('button');
  if (!btn || !btn.dataset.mode) return;
  void startMode(btn.dataset.mode as GameMode);
});
*/

document.getElementById('speed-group')!.addEventListener('click', (ev) => {
  const btn = (ev.target as HTMLElement).closest<HTMLButtonElement>('button');
  if (!btn) return;
  if (btn.dataset.action === 'pause') {
    setPaused(!paused);
  } else if (btn.dataset.speed) {
    setSpeed(Number(btn.dataset.speed));
  }
});

document.getElementById('btn-step')!.addEventListener('click', () => {
  setPaused(true);
  void advanceTick();
});

/* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
document.getElementById('btn-surrender')!.addEventListener('click', async () => {
  if (!state || state.winner || state.mode === 'eve') return;
  setPaused(true);
  state = await api<GameState>('/api/surrender', {});
  if (currentUser) await refreshUser();
  render();
});
*/

document.getElementById('btn-reset')!.addEventListener('click', () => void startMode());

/* 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
async function submitAuth(mode: 'login' | 'register') {
  const username = (document.getElementById('auth-username') as HTMLInputElement).value.trim();
  const password = (document.getElementById('auth-password') as HTMLInputElement).value;
  const errEl = document.getElementById('auth-error')!;
  errEl.textContent = '';
  try {
    const res = await api<{ user: User }>(`/api/auth/${mode}`, { username, password });
    currentUser = res.user;
    document.getElementById('auth-modal')!.hidden = true;
    state = await api<GameState>('/api/state');
    renderAuthBar();
    render();
  } catch (err) {
    errEl.textContent = err instanceof Error ? err.message : '请求失败';
  }
}

document.getElementById('auth-login-btn')!.addEventListener('click', () => void submitAuth('login'));
document.getElementById('auth-register-btn')!.addEventListener('click', () => void submitAuth('register'));
document.getElementById('auth-cancel')!.addEventListener('click', () => {
  document.getElementById('auth-modal')!.hidden = true;
});
document.getElementById('history-close')!.addEventListener('click', () => {
  document.getElementById('history-modal')!.hidden = true;
});

*/
window.addEventListener('keydown', (ev) => {
  if (ev.target instanceof HTMLInputElement || ev.target instanceof HTMLTextAreaElement || ev.target instanceof HTMLSelectElement) return;
  if (ev.code === 'Space') {
    ev.preventDefault();
    setPaused(!paused);
  } else if (ev.key === 'n' || ev.key === 'N') {
    setPaused(true);
    void advanceTick();
  /* 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
  } else if ((ev.key === 'h' || ev.key === 'H') && selectedUnitIds.length > 0 && state && state.mode === 'pve') {
    const u = state.units.find((x) => x.id === selectedUnitIds[0]);
    if (u) void issueOrder(selectedUnitIds, u.pos, true);
  */
  } else if (ev.key === 'Escape') {
    // 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
    // document.getElementById('auth-modal')!.hidden = true;
    // document.getElementById('history-modal')!.hidden = true;
    selectedUnitIds = [];
    render();
  }
});

function loop(now: number) {
  const dt = Math.min(250, Math.max(0, now - lastFrameTs));
  lastFrameTs = now;

  if (!paused && state && !state.winner) {
    pulseElapsedMs += dt;
    const pct = Math.min(100, (pulseElapsedMs / tickIntervalMs) * 100);
    document.getElementById('pulse-bar')!.style.width = `${pct.toFixed(1)}%`;

    // 按“应推进到第几回合”累计：保留余数，不因请求往返和帧对齐丢时间；
    // 上一个请求没回来期间欠下的回合，下一次一并推进，保证平均速度准确（例如 10× 就是每秒 10 回合）。
    if (pulseElapsedMs > tickIntervalMs * 20) pulseElapsedMs = tickIntervalMs * 20;
    if (pulseElapsedMs >= tickIntervalMs && !tickInFlight) {
      const due = Math.min(20, Math.floor(pulseElapsedMs / tickIntervalMs));
      pulseElapsedMs -= due * tickIntervalMs;
      void advanceTick(due);
    }
  }
  requestAnimationFrame(loop);
}

(async () => {
  // 已停用：注册 / 登录与战绩档案。恢复时去掉本注释即可。
  // await refreshUser();
  state = await api<GameState>('/api/state');
  // 已停用：人机对战（人打 AI）。恢复时去掉本注释即可。
  // selectedUnitIds = state.mode === 'pve' ? firstBlueArtillery(state) : [];
  selectedUnitIds = [];
  updateClockUI();
  render();
  lastFrameTs = performance.now();
  requestAnimationFrame(loop);
})();
