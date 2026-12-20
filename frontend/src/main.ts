import './style.css';
import {
  axialKey,
  axialToPixel,
  boardDimensions,
  EDGE_NEIGHBORS,
  hexPolygonPoints,
  hexVertices,
  sameAxial,
} from './hex.ts';
import type { Axial, BattalionType, GameState, Terrain, Tile, Unit } from './types.ts';

const HEX_SIZE = 37;

const TERRAIN_META: Record<Terrain, { label: string; fill: string; def: string }> = {
  plains: { label: '开阔平原', fill: '#354233', def: '+0%' },
  road: { label: '干线公路', fill: '#474b41', def: '+0% (高速/补给走廊)' },
  forest: { label: '森林', fill: '#223427', def: '+25% (装甲受限)' },
  hills: { label: '丘陵高地', fill: '#4d4639', def: '+40%' },
  marsh: { label: '河沼湿地', fill: '#233b42', def: '+20% (重装受阻)' },
  depot: { label: '枢纽城镇', fill: '#575045', def: '+35% (补给站)' },
};

const BN_LABEL: Record<BattalionType, string> = {
  infantry: '步兵营',
  motorized: '摩步营',
  armor: '中坦营',
  artillery: '炮兵营',
};

let state: GameState | null = null;
let selectedUnitId: string | null = null;
let selectedHex: Axial | null = null;
let showSupplyOverlay = false;

// 信长之野望式可调脉冲时钟：paused = true 为评定暂停；tickIntervalMs 默认 1000ms (1秒1回合)
let paused = true;
let tickIntervalMs = 1000;
let pulseElapsedMs = 0;
let lastFrameTs = performance.now();
let tickInFlight = false;

const app = document.querySelector<HTMLDivElement>('#app')!;
app.innerHTML = `
  <header class="topbar">
    <div class="brand-group">
      <span class="code-badge">PROJECT 571</span>
      <div>
        <h1 class="scenario-title" id="scenario-title">战役沙盘加载中…</h1>
      </div>
      <div class="vp-bar">
        <span>战略点</span>
        <span class="vp-blue" id="vp-blue">蓝 0</span>
        <span>:</span>
        <span class="vp-red" id="vp-red">红 0</span>
        <span id="vp-target" style="color:var(--muted)">/ 10</span>
      </div>
    </div>
    <div class="clock-controls">
      <div class="tick-readout" id="tick-box">
        <div><strong id="tick-num">T+00</strong><span class="mode-tag" id="mode-tag">评定暂停</span></div>
        <div class="pulse-progress" id="pulse-bar"></div>
      </div>
      <div class="speed-group" id="speed-group">
        <button type="button" data-action="pause" class="active" title="空格键 暂停/继续">⏸ 暂停</button>
        <button type="button" data-speed="2000">0.5× (2s)</button>
        <button type="button" data-speed="1000">1× (1s)</button>
        <button type="button" data-speed="500">2× (0.5s)</button>
        <button type="button" data-speed="250">4× (0.25s)</button>
      </div>
      <button type="button" id="btn-step" title="单步推进 1 回合 (快捷键 N)">⏭ +1回合</button>
      <button type="button" id="btn-supply" title="显示补给投射与断补包围圈 (快捷键 S)">补给网 (S)</button>
      <button type="button" id="btn-reset">重置战役</button>
    </div>
  </header>
  <div class="workspace">
    <div class="board-stage">
      <div id="victory-banner" class="victory-banner" hidden></div>
      <svg id="hex-svg" xmlns="http://www.w3.org/2000/svg"></svg>
      <div class="board-hint">
        操作：点击<strong>蓝方兵牌</strong>选中 → <strong>右键或左键点击目标格</strong>规划行军/钳形夹击路线 · <code>Space</code> 开始/暂停脉冲 · <code>N</code> 单步 · <code>H</code> 原地固守 · <code>S</code> 补给网
      </div>
    </div>
    <aside class="inspector">
      <section class="card" id="selection-card"></section>
      <section class="card">
        <h3><span>参谋部态势评估</span><span>HQ STAFF</span></h3>
        <div id="advice-list"></div>
      </section>
      <section class="card">
        <h3><span>前线电讯战报</span><span>TELETYPE</span></h3>
        <ul class="log-list" id="log-list"></ul>
      </section>
      <section class="card">
        <h3><span>地形图例</span></h3>
        <div class="legend-row">
          <span class="legend-swatch"><i style="background:#354233"></i>平原</span>
          <span class="legend-swatch"><i style="background:#c49a45"></i>干线公路</span>
          <span class="legend-swatch"><i style="background:#223427"></i>森林(+25%)</span>
          <span class="legend-swatch"><i style="background:#4d4639"></i>高地(+40%)</span>
          <span class="legend-swatch"><i style="background:#233b42"></i>河沼(+20%)</span>
          <span class="legend-swatch"><i style="background:#eab308"></i>补给枢纽</span>
        </div>
      </section>
    </aside>
  </div>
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

async function advanceTick() {
  if (tickInFlight || !state) return;
  if (state.winner) {
    setPaused(true);
    return;
  }
  tickInFlight = true;
  try {
    state = await api<GameState>('/api/tick', { steps: 1 });
    if (selectedUnitId && !state.units.some((u) => u.id === selectedUnitId)) {
      selectedUnitId = null;
    }
    if (state.winner) {
      setPaused(true);
    }
    render();
  } finally {
    tickInFlight = false;
  }
}

async function issueOrder(unitId: string, target: Axial, hold = false) {
  state = await api<GameState>('/api/order', {
    unit_id: unitId,
    q: target.q,
    r: target.r,
    hold,
  });
  render();
}

async function updateTemplate(id: string, name: string, battalions: BattalionType[]) {
  state = await api<GameState>('/api/template', { id, name, battalions });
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

function renderBoard(st: GameState) {
  const { width, height } = boardDimensions(st.cols, st.rows, HEX_SIZE);
  svgEl.setAttribute('viewBox', `0 0 ${width} ${height}`);
  svgEl.replaceChildren();

  // SVG 箭头标记定义
  const defs = svgNode('defs');
  const makeMarker = (id: string, color: string) => {
    const m = svgNode('marker', {
      id,
      viewBox: '0 0 10 10',
      refX: 8,
      refY: 5,
      markerWidth: 5.5,
      markerHeight: 5.5,
      orient: 'auto-start-reverse',
    });
    m.append(svgNode('path', { d: 'M 0 1 L 10 5 L 0 9 z', fill: color }));
    return m;
  };
  defs.append(makeMarker('arrow-blue', '#6fb1ff'), makeMarker('arrow-red', '#ff7b7b'));
  svgEl.append(defs);

  const tileMap = new Map<string, Tile>();
  for (const t of st.tiles) tileMap.set(axialKey(t.pos), t);

  const unitByHex = new Map<string, Unit>();
  for (const u of st.units) unitByHex.set(axialKey(u.pos), u);

  const selectedUnit = st.units.find((u) => u.id === selectedUnitId) ?? null;

  const tileLayer = svgNode('g');
  const roadLayer = svgNode('g');
  const frontLayer = svgNode('g');
  const routeLayer = svgNode('g');
  const combatLayer = svgNode('g');
  const unitLayer = svgNode('g');

  // 1. 绘制六角格地形、控制权底色、补给热力与前线分界线
  for (const tile of st.tiles) {
    const center = axialToPixel(tile.pos, HEX_SIZE);
    const g = svgNode('g', { class: 'hex-cell' });

    const baseFill = TERRAIN_META[tile.terrain].fill;
    const poly = svgNode('polygon', {
      class: 'hex-poly',
      points: hexPolygonPoints(center, HEX_SIZE - 0.6),
      fill: baseFill,
      stroke: '#1c2632',
      'stroke-width': 1.1,
    });
    g.append(poly);

    // 阵营控制权染色覆盖
    if (tile.controller === 'blue' || tile.controller === 'red') {
      const tint = tile.controller === 'blue' ? 'rgba(74, 144, 226, 0.17)' : 'rgba(224, 86, 86, 0.17)';
      g.append(
        svgNode('polygon', {
          points: hexPolygonPoints(center, HEX_SIZE - 1),
          fill: tint,
          'pointer-events': 'none',
        }),
      );
    }

    // 补给热力图层（按当前选中阵营或默认蓝方展示）
    if (showSupplyOverlay) {
      const sup = tile.controller === 'red' ? tile.supply_red : tile.supply_blue;
      const overlayColor =
        sup === 0
          ? 'rgba(239, 68, 68, 0.40)'
          : sup < 50
            ? 'rgba(234, 179, 8, 0.25)'
            : 'rgba(52, 211, 153, 0.22)';
      g.append(
        svgNode('polygon', {
          points: hexPolygonPoints(center, HEX_SIZE - 2),
          fill: overlayColor,
          'pointer-events': 'none',
        }),
      );
      g.append(
        svgNode(
          'text',
          {
            x: center.x,
            y: center.y - 19,
            'text-anchor': 'middle',
            fill: sup === 0 ? '#fecaca' : '#d1fae5',
            'font-size': 9.5,
            'font-family': 'monospace',
            'pointer-events': 'none',
          },
          `${sup}%`,
        ),
      );
    }

    // 地形简明视觉符号
    if (tile.terrain === 'forest') {
      g.append(
        svgNode(
          'text',
          { x: center.x, y: center.y + 25, 'text-anchor': 'middle', fill: '#52795c', 'font-size': 10, 'pointer-events': 'none' },
          '▲▲',
        ),
      );
    } else if (tile.terrain === 'hills') {
      g.append(
        svgNode('path', {
          d: `M ${center.x - 11} ${center.y + 24} L ${center.x - 3} ${center.y + 16} L ${center.x + 4} ${center.y + 23} L ${center.x + 10} ${center.y + 17} L ${center.x + 15} ${center.y + 24}`,
          fill: 'none',
          stroke: '#9b8e78',
          'stroke-width': 1.4,
          'pointer-events': 'none',
        }),
      );
    } else if (tile.terrain === 'marsh') {
      g.append(
        svgNode(
          'text',
          { x: center.x, y: center.y + 24, 'text-anchor': 'middle', fill: '#5ea3b5', 'font-size': 10, 'pointer-events': 'none' },
          '≈≈',
        ),
      );
    } else if (tile.terrain === 'depot') {
      const starColor = tile.supply_root ? '#facc15' : '#e2e8f0';
      g.append(
        svgNode('circle', {
          cx: center.x,
          cy: center.y - 21,
          r: tile.supply_root ? 5 : 3.8,
          fill: starColor,
          stroke: '#111',
          'stroke-width': 1,
          'pointer-events': 'none',
        }),
      );
      if (tile.name) {
        g.append(
          svgNode(
            'text',
            {
              x: center.x,
              y: center.y + 27,
              'text-anchor': 'middle',
              fill: '#fef08a',
              'font-size': 9.5,
              'font-weight': '700',
              'pointer-events': 'none',
            },
            `${tile.name}${tile.victory_point ? ` ★${tile.victory_point}` : ''}`,
          ),
        );
      }
    }

    // 选中高亮框
    const isSelectedHex = sameAxial(selectedHex, tile.pos) || (selectedUnit && sameAxial(selectedUnit.pos, tile.pos));
    if (isSelectedHex) {
      g.append(
        svgNode('polygon', {
          points: hexPolygonPoints(center, HEX_SIZE - 2.2),
          fill: 'none',
          stroke: '#fde047',
          'stroke-width': 2.4,
          'pointer-events': 'none',
        }),
      );
    }

    g.addEventListener('click', (ev) => {
      ev.preventDefault();
      handleHexLeftClick(tile);
    });
    g.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      handleHexRightClick(tile);
    });

    tileLayer.append(g);

    // 干线公路连通线（连接相邻的 road 或 depot）
    if (tile.terrain === 'road' || tile.terrain === 'depot') {
      for (const delta of [EDGE_NEIGHBORS[0], EDGE_NEIGHBORS[1], EDGE_NEIGHBORS[2]]) {
        const nb = tileMap.get(axialKey({ q: tile.pos.q + delta.q, r: tile.pos.r + delta.r }));
        if (nb && (nb.terrain === 'road' || nb.terrain === 'depot')) {
          const c2 = axialToPixel(nb.pos, HEX_SIZE);
          roadLayer.append(
            svgNode('line', {
              x1: center.x,
              y1: center.y,
              x2: c2.x,
              y2: c2.y,
              stroke: 'rgba(218, 176, 92, 0.52)',
              'stroke-width': 4,
              'stroke-linecap': 'round',
              'pointer-events': 'none',
            }),
          );
        }
      }
    }

    // 蓝红交界战线（Frontline Border，仅在蓝方地块向红方邻格方向画一次）
    if (tile.controller === 'blue') {
      const verts = hexVertices(center, HEX_SIZE - 0.5);
      EDGE_NEIGHBORS.forEach((delta, edgeIdx) => {
        const nb = tileMap.get(axialKey({ q: tile.pos.q + delta.q, r: tile.pos.r + delta.r }));
        if (nb && nb.controller === 'red') {
          const v1 = verts[edgeIdx];
          const v2 = verts[(edgeIdx + 1) % 6];
          frontLayer.append(
            svgNode('line', {
              x1: v1.x,
              y1: v1.y,
              x2: v2.x,
              y2: v2.y,
              stroke: '#f8fafc',
              'stroke-width': 2.6,
              'stroke-opacity': 0.82,
              'pointer-events': 'none',
            }),
          );
        }
      });
    }
  }

  // 2. 绘制行军/进攻规划路线箭头（信长之野望风多格进军箭头）
  for (const u of st.units) {
    if (!u.path || u.path.length === 0) continue;
    // 红方只显示与前线接触的一步进攻箭头（保留敌后调度迷雾感）；蓝方完整显示全路径
    const steps = u.faction === 'blue' ? u.path : u.path.slice(0, 1);
    const pts = [axialToPixel(u.pos, HEX_SIZE), ...steps.map((p) => axialToPixel(p, HEX_SIZE))];
    const polyPts = pts.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' ');
    const isSel = u.id === selectedUnitId;
    routeLayer.append(
      svgNode('polyline', {
        points: polyPts,
        fill: 'none',
        stroke: u.faction === 'blue' ? (isSel ? '#93c5fd' : '#4a90e2') : '#ff7b7b',
        'stroke-width': isSel ? 3.2 : 2.2,
        'stroke-dasharray': u.engaged_with ? 'none' : '6 4',
        'marker-end': u.faction === 'blue' ? 'url(#arrow-blue)' : 'url(#arrow-red)',
        'pointer-events': 'none',
      }),
    );
  }

  // 3. 绘制本回合交战火花标记
  for (const ev of st.events) {
    const c = axialToPixel(ev.at, HEX_SIZE);
    combatLayer.append(
      svgNode('circle', {
        cx: c.x,
        cy: c.y,
        r: ev.shattered ? 26 : 21,
        fill: 'none',
        stroke: ev.shattered ? '#ef4444' : '#facc15',
        'stroke-width': ev.shattered ? 3 : 2,
        'stroke-dasharray': '4 3',
        'pointer-events': 'none',
      }),
    );
  }

  // 4. 绘制 NATO 战术兵牌（Unit Counters）
  for (const u of st.units) {
    const c = axialToPixel(u.pos, HEX_SIZE);
    const tpl = st.templates[u.template_id];
    const isBlue = u.faction === 'blue';
    const isSel = u.id === selectedUnitId;

    const g = svgNode('g', {
      class: 'unit-counter',
      transform: `translate(${c.x.toFixed(1)}, ${c.y.toFixed(1)})`,
    });

    const w = 42;
    const h = 30;
    g.append(
      svgNode('rect', {
        class: 'counter-body',
        x: -w / 2,
        y: -h / 2 - 2,
        width: w,
        height: h,
        rx: 4,
        fill: isBlue ? '#1d4d8c' : '#8c2323',
        stroke: isSel ? '#fde047' : isBlue ? '#7cb8ff' : '#ff9494',
        'stroke-width': isSel ? 2.4 : 1.3,
      }),
    );

    // NATO 兵种框符号（步兵 X、装甲 椭圆履带、摩步 X+双轮）
    const symBox = { x: -13, y: -13, w: 26, h: 13 };
    g.append(
      svgNode('rect', {
        x: symBox.x,
        y: symBox.y,
        width: symBox.w,
        height: symBox.h,
        fill: 'rgba(10, 15, 22, 0.32)',
        stroke: '#e2e8f0',
        'stroke-width': 1,
      }),
    );
    const icon = tpl?.icon ?? 'inf';
    if (icon === 'inf' || icon === 'mot') {
      g.append(
        svgNode('line', { x1: symBox.x, y1: symBox.y, x2: symBox.x + symBox.w, y2: symBox.y + symBox.h, stroke: '#e2e8f0', 'stroke-width': 1 }),
        svgNode('line', { x1: symBox.x + symBox.w, y1: symBox.y, x2: symBox.x, y2: symBox.y + symBox.h, stroke: '#e2e8f0', 'stroke-width': 1 }),
      );
      if (icon === 'mot') {
        g.append(
          svgNode('circle', { cx: -6, cy: 2.2, r: 1.7, fill: '#e2e8f0' }),
          svgNode('circle', { cx: 6, cy: 2.2, r: 1.7, fill: '#e2e8f0' }),
        );
      }
    } else if (icon === 'arm') {
      g.append(
        svgNode('rect', {
          x: -9,
          y: -10.5,
          width: 18,
          height: 8,
          rx: 4,
          fill: 'none',
          stroke: '#fde047',
          'stroke-width': 1.3,
        }),
      );
    }

    // 组织度条 (绿) 与 兵力条 (橙)
    const maxOrg = Math.max(1, tpl?.max_org ?? 60);
    const maxStr = Math.max(1, tpl?.max_strength ?? 400);
    const orgRatio = Math.max(0, Math.min(1, u.org / maxOrg));
    const strRatio = Math.max(0, Math.min(1, u.strength / maxStr));
    const barW = 34;

    g.append(
      svgNode('rect', { x: -barW / 2, y: 4.5, width: barW, height: 3, fill: '#0f172a' }),
      svgNode('rect', { x: -barW / 2, y: 4.5, width: barW * orgRatio, height: 3, fill: '#34d399' }),
      svgNode('rect', { x: -barW / 2, y: 8.5, width: barW, height: 2.6, fill: '#0f172a' }),
      svgNode('rect', { x: -barW / 2, y: 8.5, width: barW * strRatio, height: 2.6, fill: '#f59e0b' }),
    );

    // 行军推进进度细条（底部蓝色亮条）
    if (u.move_required > 0 && u.move_progress > 0) {
      const mvRatio = Math.min(1, u.move_progress / u.move_required);
      g.append(svgNode('rect', { x: -barW / 2, y: 12, width: barW * mvRatio, height: 2, fill: '#38bdf8' }));
    }

    // 断补合围警告角标！
    if (u.supply === 0) {
      const badge = svgNode('g', { class: 'cutoff-tag' });
      badge.append(
        svgNode('rect', { x: -17, y: -26, width: 34, height: 11, rx: 3, fill: '#dc2626', stroke: '#fecaca', 'stroke-width': 0.8 }),
        svgNode('text', { x: 0, y: -17.8, 'text-anchor': 'middle', fill: '#fff', 'font-size': 8.5, 'font-weight': '700' }, '断补!'),
      );
      g.append(badge);
    } else if (u.entrenchment > 0) {
      g.append(
        svgNode('text', { x: 18, y: -10, 'text-anchor': 'end', fill: '#cbd5e1', 'font-size': 8.5, 'font-family': 'monospace' }, `+${u.entrenchment}`),
      );
    }

    g.addEventListener('click', (ev) => {
      ev.stopPropagation();
      const tile = tileMap.get(axialKey(u.pos));
      if (isBlue) {
        selectedUnitId = u.id;
        selectedHex = u.pos;
        render();
      } else if (selectedUnitId && tile) {
        // 已选中蓝方部队时，直接左键点击敌军即可发起进攻训令
        void issueOrder(selectedUnitId, u.pos);
      } else {
        selectedUnitId = null;
        selectedHex = u.pos;
        render();
      }
    });

    g.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      if (selectedUnitId && u.id !== selectedUnitId) {
        void issueOrder(selectedUnitId, u.pos);
      }
    });

    unitLayer.append(g);
  }

  svgEl.append(tileLayer, roadLayer, frontLayer, routeLayer, combatLayer, unitLayer);
}

function handleHexLeftClick(tile: Tile) {
  if (!state) return;
  const occ = state.units.find((u) => sameAxial(u.pos, tile.pos));
  if (occ && occ.faction === 'blue') {
    selectedUnitId = occ.id;
    selectedHex = tile.pos;
    render();
    return;
  }
  if (selectedUnitId) {
    // 选中蓝方师旅时，左键点击任意空地或敌占格直接下达机动/进攻路线
    void issueOrder(selectedUnitId, tile.pos);
    return;
  }
  selectedHex = tile.pos;
  render();
}

function handleHexRightClick(tile: Tile) {
  if (!state || !selectedUnitId) return;
  void issueOrder(selectedUnitId, tile.pos);
}

function renderInspector(st: GameState) {
  const box = document.getElementById('selection-card')!;
  const unit =
    st.units.find((u) => u.id === selectedUnitId) ??
    (selectedHex ? st.units.find((u) => sameAxial(u.pos, selectedHex)) : null) ??
    null;
  const hexPos = unit ? unit.pos : selectedHex ?? st.units[0]?.pos;
  const tile = st.tiles.find((t) => sameAxial(t.pos, hexPos)) ?? st.tiles[0];

  box.replaceChildren();
  const h3 = document.createElement('h3');
  h3.innerHTML = `<span>${unit ? '部队与师旅编制' : '战区地块侦察'}</span><span>(${tile.col}, ${tile.row})</span>`;
  box.append(h3);

  if (unit) {
    const tpl = st.templates[unit.template_id];
    const header = document.createElement('div');
    header.className = 'unit-header';
    header.innerHTML = `<strong>${unit.name}</strong><span class="faction-pill ${unit.faction}">${unit.faction === 'blue' ? '蓝方主力' : '红方敌军'}</span>`;
    box.append(header);

    const supStatus =
      unit.supply === 0 ? '断绝（被合围! 攻防-55%）' : unit.supply < 50 ? `${unit.supply}%（补给受阻）` : `${unit.supply}%（畅通）`;

    const stats = document.createElement('div');
    stats.className = 'stat-grid';
    for (const [k, v] of [
      ['编制模板', tpl.name],
      ['所在地形', `${TERRAIN_META[tile.terrain].label} ${tile.name ? `· ${tile.name}` : ''}`],
      ['组织度 (Org)', `${unit.org.toFixed(0)} / ${tpl.max_org.toFixed(0)}`],
      ['兵力装备', `${unit.strength.toFixed(0)} / ${tpl.max_strength.toFixed(0)}`],
      ['补给状态', supStatus],
      ['机动速度', `${tpl.speed} 点/回合`],
      ['软攻 / 硬攻', `${tpl.soft_attack.toFixed(0)} / ${tpl.hard_attack.toFixed(0)}`],
      ['防御 / 突破', `${tpl.defense.toFixed(0)} / ${tpl.breakthrough.toFixed(0)}`],
      ['装甲化率', `${(tpl.armor_ratio * 100).toFixed(0)}%`],
      ['堑壕工事', `+${unit.entrenchment * 5}%`],
    ]) {
      const row = document.createElement('div');
      row.className = 'stat-row';
      row.innerHTML = `<span>${k}</span><b>${v}</b>`;
      stats.append(row);
    }
    box.append(stats);

    if (unit.faction === 'blue') {
      const actions = document.createElement('div');
      actions.className = 'unit-actions';
      const holdBtn = document.createElement('button');
      holdBtn.textContent = '原地固守 / 取消行军 (H)';
      holdBtn.disabled = unit.path.length === 0;
      holdBtn.onclick = () => void issueOrder(unit.id, unit.pos, true);
      actions.append(holdBtn);
      box.append(actions);

      // 营级师旅编制实时改装（类钢四师设计器）
      const designerTitle = document.createElement('div');
      designerTitle.style.cssText = 'margin-top:12px;font-size:11px;color:var(--muted);';
      designerTitle.textContent = `师旅下辖营级编制（${tpl.battalions.length}/8 营，点击 × 裁撤或下方增编）：`;
      box.append(designerTitle);

      const chips = document.createElement('div');
      chips.className = 'battalion-chips';
      tpl.battalions.forEach((bn, idx) => {
        const chip = document.createElement('span');
        chip.className = 'bn-chip';
        chip.append(BN_LABEL[bn]);
        if (tpl.battalions.length > 2) {
          const rm = document.createElement('button');
          rm.textContent = '×';
          rm.title = '裁撤该营';
          rm.onclick = () => {
            const next = tpl.battalions.filter((_, i) => i !== idx);
            void updateTemplate(tpl.id, tpl.name, next);
          };
          chip.append(rm);
        }
        chips.append(chip);
      });
      box.append(chips);

      if (tpl.battalions.length < 8) {
        const addRow = document.createElement('div');
        addRow.className = 'bn-add-row';
        (['infantry', 'motorized', 'armor', 'artillery'] as BattalionType[]).forEach((bn) => {
          const btn = document.createElement('button');
          btn.textContent = `+ ${BN_LABEL[bn]}`;
          btn.onclick = () => void updateTemplate(tpl.id, tpl.name, [...tpl.battalions, bn]);
          addRow.append(btn);
        });
        box.append(addRow);
      }
    }
  } else {
    const info = document.createElement('div');
    info.className = 'stat-grid';
    for (const [k, v] of [
      ['地形', `${TERRAIN_META[tile.terrain].label}${tile.name ? ` · ${tile.name}` : ''}`],
      ['防御修正', TERRAIN_META[tile.terrain].def],
      ['当前控制', tile.controller === 'blue' ? '蓝方控制' : '红方控制'],
      ['战略分值', tile.victory_point ? `★ ${tile.victory_point} VP` : '—'],
      ['蓝方补给投射', `${tile.supply_blue}%`],
      ['红方补给投射', `${tile.supply_red}%`],
    ]) {
      const row = document.createElement('div');
      row.className = 'stat-row';
      row.innerHTML = `<span>${k}</span><b>${v}</b>`;
      info.append(row);
    }
    box.append(info);
  }
}

function render() {
  if (!state) return;
  document.getElementById('scenario-title')!.textContent = state.scenario_title;
  document.getElementById('vp-blue')!.textContent = `蓝 ${state.blue_vp}`;
  document.getElementById('vp-red')!.textContent = `红 ${state.red_vp}`;
  document.getElementById('vp-target')!.textContent = `/ 目标 ${state.target_vp}`;
  document.getElementById('tick-num')!.textContent = `T+${String(state.tick).padStart(2, '0')}`;

  const banner = document.getElementById('victory-banner')!;
  if (state.winner) {
    banner.hidden = false;
    banner.textContent = state.win_reason || (state.winner === 'blue' ? '蓝方战役胜利！' : '红方获胜');
  } else {
    banner.hidden = true;
  }

  document.getElementById('btn-supply')!.classList.toggle('toggle-on', showSupplyOverlay);

  renderBoard(state);
  renderInspector(state);

  // 参谋部简报
  const adviceList = document.getElementById('advice-list')!;
  adviceList.replaceChildren();
  for (const item of state.advice) {
    const div = document.createElement('div');
    div.className = `advice-item ${item.level}`;
    const strong = document.createElement('strong');
    strong.textContent = item.title;
    const p = document.createElement('p');
    p.textContent = item.detail;
    div.append(strong, p);
    if (item.focus_at) {
      div.onclick = () => {
        selectedUnitId = null;
        selectedHex = item.focus_at!;
        render();
      };
    }
    adviceList.append(div);
  }

  // 战报列表
  const logList = document.getElementById('log-list')!;
  logList.replaceChildren();
  for (const line of state.logs.slice(0, 18)) {
    const li = document.createElement('li');
    li.textContent = line;
    logList.append(li);
  }
}

// 顶栏按钮与键盘快捷键绑定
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

document.getElementById('btn-supply')!.addEventListener('click', () => {
  showSupplyOverlay = !showSupplyOverlay;
  render();
});

document.getElementById('btn-reset')!.addEventListener('click', async () => {
  setPaused(true);
  state = await api<GameState>('/api/reset', {});
  selectedUnitId = 'b-arm-1';
  selectedHex = null;
  render();
});

window.addEventListener('keydown', (ev) => {
  if (ev.target instanceof HTMLInputElement || ev.target instanceof HTMLTextAreaElement) return;
  if (ev.code === 'Space') {
    ev.preventDefault();
    if (paused) setPaused(false);
    else setPaused(true);
  } else if (ev.key === 'n' || ev.key === 'N') {
    setPaused(true);
    void advanceTick();
  } else if (ev.key === 's' || ev.key === 'S') {
    showSupplyOverlay = !showSupplyOverlay;
    render();
  } else if ((ev.key === 'h' || ev.key === 'H') && selectedUnitId && state) {
    const u = state.units.find((x) => x.id === selectedUnitId);
    if (u) void issueOrder(u.id, u.pos, true);
  } else if (ev.key === 'Escape') {
    selectedUnitId = null;
    render();
  }
});

// 脉冲主循环（1秒1回合或其他选定倍率）
function loop(now: number) {
  const dt = Math.min(250, Math.max(0, now - lastFrameTs));
  lastFrameTs = now;

  if (!paused && state && !state.winner) {
    pulseElapsedMs += dt;
    const pct = Math.min(100, (pulseElapsedMs / tickIntervalMs) * 100);
    document.getElementById('pulse-bar')!.style.width = `${pct.toFixed(1)}%`;

    if (pulseElapsedMs >= tickIntervalMs && !tickInFlight) {
      pulseElapsedMs = 0;
      void advanceTick();
    }
  }
  requestAnimationFrame(loop);
}

(async () => {
  state = await api<GameState>('/api/state');
  selectedUnitId = 'b-arm-1';
  updateClockUI();
  render();
  lastFrameTs = performance.now();
  requestAnimationFrame(loop);
})();
