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
import type { Axial, BattalionType, GameState, MatchRecord, Terrain, Tile, Unit, User } from './types.ts';

const HEX_SIZE = 37;

const TERRAIN_META: Record<Terrain, { label: string; fill: string; def: string }> = {
  plains: { label: '开阔平原', fill: '#354233', def: '+0%' },
  road: { label: '干线道路', fill: '#474b41', def: '+0% (快速行军)' },
  forest: { label: '森林', fill: '#223427', def: '+25%' },
  hills: { label: '丘陵高地', fill: '#4d4639', def: '+40%' },
  marsh: { label: '河沼湿地', fill: '#233b42', def: '+15% (迟滞机动)' },
  depot: { label: '据点城镇', fill: '#575045', def: '+35%' },
};

const BN_LABEL: Record<BattalionType, string> = {
  rifle: '步枪营(近1)',
  assault: '突击营(近1)',
  mortar: '迫击炮营(远2)',
  heavy_art: '山炮营(远3)',
};

let state: GameState | null = null;
let currentUser: User | null = null;
let selectedUnitIds: string[] = []; // 支持单选某支部队，或一键全选同格堆叠编队
let selectedHex: Axial | null = null;

// 信长式脉冲时钟：默认评定暂停，启动后 1000ms (1秒 = 1回合)
let paused = true;
let tickIntervalMs = 1000;
let pulseElapsedMs = 0;
let lastFrameTs = performance.now();
let tickInFlight = false;

function hexDistance(a: Axial, b: Axial): number {
  const dq = Math.abs(a.q - b.q);
  const dr = Math.abs(a.r - b.r);
  const ds = Math.abs(-a.q - a.r - (-b.q - b.r));
  return (dq + dr + ds) / 2;
}

const app = document.querySelector<HTMLDivElement>('#app')!;
app.innerHTML = `
  <header class="topbar">
    <div class="brand-group">
      <span class="code-badge">PROJECT 571</span>
      <h1 class="scenario-title" id="scenario-title">战役沙盘加载中…</h1>
      <div class="vp-bar">
        <span>据点分</span>
        <span class="vp-blue" id="vp-blue">蓝 0</span>
        <span>:</span>
        <span class="vp-red" id="vp-red">红 0</span>
        <span id="vp-target" style="color:var(--muted)">/ 10</span>
        <span style="color:var(--border)">|</span>
        <span id="casualty-stat" style="color:var(--muted)">歼敌 0 · 战损 0</span>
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
      <button type="button" id="btn-surrender" title="主动结束本局并写入 SQLite 结算战绩">收兵结算</button>
      <button type="button" id="btn-reset">新开一局</button>
      <div class="auth-bar" id="auth-bar"></div>
    </div>
  </header>
  <div class="workspace">
    <div class="board-stage">
      <div id="victory-banner" class="victory-banner" hidden></div>
      <svg id="hex-svg" xmlns="http://www.w3.org/2000/svg"></svg>
      <div class="board-hint">
        操作：点<strong>蓝方兵牌</strong>选中（同格多队可在右侧切换单队或全栈） → 点目标格下达<strong>行军 / 近战 / 跨格炮击</strong> · <code>Space</code> 1秒脉冲 · <code>N</code> 单步 · <code>H</code> 固守
      </div>
    </div>
    <aside class="inspector">
      <section class="card" id="selection-card"></section>
      <section class="card">
        <h3><span>本版战斗规则摘要</span><span>RULES v0.2</span></h3>
        <div style="font-size:12px;color:var(--muted);line-height:1.55;">
          • <strong>近战 + 远程</strong>：步兵团/突击营相邻 1 格近战互射；迫击炮(2格)、山炮(3格)橙圈内跨格单向轰击不吃反击。<br/>
          • <strong>无限堆叠惩罚</strong>：同格允许任意多支友军通行驻扎，但每多 1 队攻防效率 <code>-18%</code>（保底 20%），分路合击则享 <code>+20%/路</code> 夹击加成。<br/>
          • <strong>纯步兵软攻</strong>：保留钢四软硬攻+穿深公式与双血条，当前全纯步兵仅软攻生效，<strong>士气条暂不触发溃退</strong>（兵力归零全歼）。
        </div>
      </section>
      <section class="card">
        <h3><span>前线电讯战报</span><span>IN-MEMORY</span></h3>
        <ul class="log-list" id="log-list"></ul>
      </section>
      <section class="card">
        <h3><span>地形图例</span></h3>
        <div class="legend-row">
          <span class="legend-swatch"><i style="background:#354233"></i>平原</span>
          <span class="legend-swatch"><i style="background:#c49a45"></i>道路</span>
          <span class="legend-swatch"><i style="background:#223427"></i>森林(+25%)</span>
          <span class="legend-swatch"><i style="background:#4d4639"></i>高地(+40%)</span>
          <span class="legend-swatch"><i style="background:#233b42"></i>河沼(+15%)</span>
          <span class="legend-swatch"><i style="background:#eab308"></i>据点</span>
        </div>
      </section>
    </aside>
  </div>

  <!-- 登录/注册弹窗（SQLite 低频持久化） -->
  <div class="modal-backdrop" id="auth-modal" hidden>
    <div class="modal">
      <h2 id="auth-modal-title">指挥官登录 / 注册</h2>
      <p style="margin:0 0 12px;font-size:12px;color:var(--muted);">登录后，单局结束时会自动将胜负与歼敌战绩结算归档至 SQLite。</p>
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

  <!-- SQLite 历史对局结算档案弹窗 -->
  <div class="modal-backdrop" id="history-modal" hidden>
    <div class="modal" style="width:560px;">
      <h2>战役结算档案（SQLite）</h2>
      <div id="history-content"></div>
      <div class="modal-actions" style="margin-top:12px;">
        <button type="button" id="history-close">关闭</button>
      </div>
    </div>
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
    btn.textContent = '指挥官登录 / 注册';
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
      box.innerHTML = '<p style="font-size:13px;color:var(--muted);">暂无已结算战役。完成或收兵结算一局后将自动记录在此。</p>';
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

async function advanceTick() {
  if (tickInFlight || !state) return;
  if (state.winner) {
    setPaused(true);
    return;
  }
  tickInFlight = true;
  try {
    const wasFinished = !!state.winner;
    state = await api<GameState>('/api/tick', { steps: 1 });
    selectedUnitIds = selectedUnitIds.filter((id) => state!.units.some((u) => u.id === id));
    if (state.winner) {
      setPaused(true);
      if (!wasFinished && currentUser) {
        // 对局刚结束触发了一次 SQLite 结算，同步刷新顶栏胜负场次
        await refreshUser();
      }
    }
    render();
  } finally {
    tickInFlight = false;
  }
}

async function issueOrder(unitIds: string[], target: Axial, hold = false) {
  if (unitIds.length === 0) return;
  state = await api<GameState>('/api/order', {
    unit_ids: unitIds,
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
  defs.append(
    makeMarker('arrow-blue', '#6fb1ff'),
    makeMarker('arrow-red', '#ff7b7b'),
    makeMarker('arrow-art', '#fb923c'),
  );
  svgEl.append(defs);

  const tileMap = new Map<string, Tile>();
  for (const t of st.tiles) tileMap.set(axialKey(t.pos), t);

  // 按六角格聚合部队栈（支持无限堆叠展示）
  const stacksByHex = new Map<string, Unit[]>();
  for (const u of st.units) {
    const key = axialKey(u.pos);
    const arr = stacksByHex.get(key) ?? [];
    arr.push(u);
    stacksByHex.set(key, arr);
  }

  const primarySelected = st.units.find((u) => u.id === selectedUnitIds[0]) ?? null;
  const primaryTpl = primarySelected ? st.templates[primarySelected.template_id] : null;

  const tileLayer = svgNode('g');
  const roadLayer = svgNode('g');
  const frontLayer = svgNode('g');
  const rangeLayer = svgNode('g');
  const routeLayer = svgNode('g');
  const combatLayer = svgNode('g');
  const unitLayer = svgNode('g');

  for (const tile of st.tiles) {
    const center = axialToPixel(tile.pos, HEX_SIZE);
    const g = svgNode('g', { class: 'hex-cell' });

    g.append(
      svgNode('polygon', {
        class: 'hex-poly',
        points: hexPolygonPoints(center, HEX_SIZE - 0.6),
        fill: TERRAIN_META[tile.terrain].fill,
        stroke: '#1c2632',
        'stroke-width': 1.1,
      }),
    );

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

    // 选中远程部队（射程 >= 2）时，高亮其跨格轰击有效射程环（2..Range 格）
    if (primarySelected && primaryTpl && primaryTpl.range >= 2) {
      const d = hexDistance(primarySelected.pos, tile.pos);
      if (d >= 2 && d <= primaryTpl.range) {
        rangeLayer.append(
          svgNode('polygon', {
            points: hexPolygonPoints(center, HEX_SIZE - 3),
            fill: 'rgba(251, 146, 60, 0.08)',
            stroke: 'rgba(251, 146, 60, 0.55)',
            'stroke-width': 1.3,
            'stroke-dasharray': '4 3',
            'pointer-events': 'none',
          }),
        );
      }
    }

    if (tile.terrain === 'forest') {
      g.append(svgNode('text', { x: center.x, y: center.y + 25, 'text-anchor': 'middle', fill: '#52795c', 'font-size': 10, 'pointer-events': 'none' }, '▲▲'));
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
      g.append(svgNode('text', { x: center.x, y: center.y + 24, 'text-anchor': 'middle', fill: '#5ea3b5', 'font-size': 10, 'pointer-events': 'none' }, '≈≈'));
    } else if (tile.terrain === 'depot') {
      g.append(
        svgNode('circle', {
          cx: center.x,
          cy: center.y - 21,
          r: tile.is_hq ? 5 : 3.8,
          fill: tile.is_hq ? '#facc15' : '#e2e8f0',
          stroke: '#111',
          'stroke-width': 1,
          'pointer-events': 'none',
        }),
      );
      if (tile.name) {
        g.append(
          svgNode(
            'text',
            { x: center.x, y: center.y + 27, 'text-anchor': 'middle', fill: '#fef08a', 'font-size': 9.5, 'font-weight': '700', 'pointer-events': 'none' },
            `${tile.name}${tile.victory_point ? ` ★${tile.victory_point}` : ''}`,
          ),
        );
      }
    }

    const isSelectedHex =
      sameAxial(selectedHex, tile.pos) || (primarySelected && sameAxial(primarySelected.pos, tile.pos));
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
      handleHexClick(tile);
    });
    g.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      if (selectedUnitIds.length > 0) {
        void issueOrder(selectedUnitIds, tile.pos);
      }
    });

    tileLayer.append(g);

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
              stroke: 'rgba(218, 176, 92, 0.50)',
              'stroke-width': 4,
              'stroke-linecap': 'round',
              'pointer-events': 'none',
            }),
          );
        }
      }
    }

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
              'stroke-width': 2.5,
              'stroke-opacity': 0.82,
              'pointer-events': 'none',
            }),
          );
        }
      });
    }
  }

  // 行军箭头与远程炮兵瞄准弧线
  for (const u of st.units) {
    if (u.bombard_target && u.faction === 'blue') {
      const p1 = axialToPixel(u.pos, HEX_SIZE);
      const p2 = axialToPixel(u.bombard_target, HEX_SIZE);
      const midX = (p1.x + p2.x) / 2;
      const midY = (p1.y + p2.y) / 2 - 26;
      routeLayer.append(
        svgNode('path', {
          d: `M ${p1.x.toFixed(1)} ${p1.y.toFixed(1)} Q ${midX.toFixed(1)} ${midY.toFixed(1)} ${p2.x.toFixed(1)} ${p2.y.toFixed(1)}`,
          fill: 'none',
          stroke: '#fb923c',
          'stroke-width': 2.3,
          'stroke-dasharray': '5 4',
          'marker-end': 'url(#arrow-art)',
          'pointer-events': 'none',
        }),
      );
    }
    if (!u.path || u.path.length === 0) continue;
    const steps = u.faction === 'blue' ? u.path : u.path.slice(0, 1);
    const pts = [axialToPixel(u.pos, HEX_SIZE), ...steps.map((p) => axialToPixel(p, HEX_SIZE))];
    const isSel = selectedUnitIds.includes(u.id);
    routeLayer.append(
      svgNode('polyline', {
        points: pts.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' '),
        fill: 'none',
        stroke: u.faction === 'blue' ? (isSel ? '#93c5fd' : '#4a90e2') : '#ff7b7b',
        'stroke-width': isSel ? 3.1 : 2.1,
        'stroke-dasharray': '6 4',
        'marker-end': u.faction === 'blue' ? 'url(#arrow-blue)' : 'url(#arrow-red)',
        'pointer-events': 'none',
      }),
    );
  }

  // 本回合近战与远程轰击弹道特效
  for (const ev of st.events) {
    const cTarget = axialToPixel(ev.at, HEX_SIZE);
    if (ev.kind === 'ranged') {
      for (const src of ev.from) {
        const cSrc = axialToPixel(src, HEX_SIZE);
        const mx = (cSrc.x + cTarget.x) / 2;
        const my = (cSrc.y + cTarget.y) / 2 - 30;
        combatLayer.append(
          svgNode('path', {
            d: `M ${cSrc.x.toFixed(1)} ${cSrc.y.toFixed(1)} Q ${mx.toFixed(1)} ${my.toFixed(1)} ${cTarget.x.toFixed(1)} ${cTarget.y.toFixed(1)}`,
            fill: 'none',
            stroke: '#f97316',
            'stroke-width': 2.6,
            'pointer-events': 'none',
          }),
        );
      }
    }
    combatLayer.append(
      svgNode('circle', {
        cx: cTarget.x,
        cy: cTarget.y,
        r: ev.kind === 'ranged' ? 24 : 20,
        fill: 'none',
        stroke: ev.kind === 'ranged' ? '#fb923c' : '#facc15',
        'stroke-width': 2.4,
        'stroke-dasharray': '4 3',
        'pointer-events': 'none',
      }),
    );
  }

  // 按六角格绘制兵牌栈（同格多队时显示底层叠影、×N 数量角标与 -18% 堆叠惩罚角标）
  for (const [, stack] of stacksByHex.entries()) {
    const topUnit = stack.find((u) => selectedUnitIds.includes(u.id)) ?? stack[0];
    const c = axialToPixel(topUnit.pos, HEX_SIZE);
    const tpl = st.templates[topUnit.template_id];
    const isBlue = topUnit.faction === 'blue';
    const hasSelectedInStack = stack.some((u) => selectedUnitIds.includes(u.id));

    const g = svgNode('g', {
      class: 'unit-counter',
      transform: `translate(${c.x.toFixed(1)}, ${c.y.toFixed(1)})`,
    });

    const w = 42;
    const h = 30;
    // 若同格堆叠多支友军，先画一层错位叠牌底影体现兵力堆叠
    if (stack.length > 1) {
      g.append(
        svgNode('rect', {
          x: -w / 2 + 3.5,
          y: -h / 2 - 5.5,
          width: w,
          height: h,
          rx: 4,
          fill: isBlue ? '#13315c' : '#5c1515',
          stroke: isBlue ? '#60a5fa' : '#f87171',
          'stroke-width': 1,
        }),
      );
    }

    g.append(
      svgNode('rect', {
        class: 'counter-body',
        x: -w / 2,
        y: -h / 2 - 2,
        width: w,
        height: h,
        rx: 4,
        fill: isBlue ? '#1d4d8c' : '#8c2323',
        stroke: hasSelectedInStack ? '#fde047' : isBlue ? '#7cb8ff' : '#ff9494',
        'stroke-width': hasSelectedInStack ? 2.4 : 1.3,
      }),
    );

    // NATO 战术符号（inf: 步兵交叉X; assault: 步兵X+突击箭头; art: 实心圆炮兵点）
    const sym = { x: -13, y: -13, w: 26, h: 13 };
    g.append(
      svgNode('rect', {
        x: sym.x,
        y: sym.y,
        width: sym.w,
        height: sym.h,
        fill: 'rgba(10, 15, 22, 0.34)',
        stroke: '#e2e8f0',
        'stroke-width': 1,
      }),
    );
    const icon = tpl?.icon ?? 'inf';
    if (icon === 'art') {
      g.append(svgNode('circle', { cx: 0, cy: -6.5, r: 3.4, fill: '#fdba74' }));
    } else {
      g.append(
        svgNode('line', { x1: sym.x, y1: sym.y, x2: sym.x + sym.w, y2: sym.y + sym.h, stroke: '#e2e8f0', 'stroke-width': 1 }),
        svgNode('line', { x1: sym.x + sym.w, y1: sym.y, x2: sym.x, y2: sym.y + sym.h, stroke: '#e2e8f0', 'stroke-width': 1 }),
      );
      if (icon === 'assault') {
        g.append(svgNode('circle', { cx: 0, cy: -6.5, r: 2.1, fill: '#fde047' }));
      }
    }

    // 双血条：兵力条（橙色主生效血条） + 士气条（青灰，本版本恒定满条暂不生效）
    const maxStr = Math.max(1, tpl?.max_strength ?? 300);
    const maxMor = Math.max(1, tpl?.max_morale ?? 100);
    const strRatio = Math.max(0, Math.min(1, topUnit.strength / maxStr));
    const morRatio = Math.max(0, Math.min(1, topUnit.morale / maxMor));
    const barW = 34;

    g.append(
      svgNode('rect', { x: -barW / 2, y: 4.2, width: barW, height: 3.2, fill: '#0f172a' }),
      svgNode('rect', { x: -barW / 2, y: 4.2, width: barW * strRatio, height: 3.2, fill: '#f59e0b' }),
      svgNode('rect', { x: -barW / 2, y: 8.5, width: barW, height: 2.4, fill: '#0f172a' }),
      svgNode('rect', { x: -barW / 2, y: 8.5, width: barW * morRatio, height: 2.4, fill: '#5eead4', opacity: 0.55 }),
    );

    if (topUnit.move_required > 0 && topUnit.move_progress > 0) {
      const mvRatio = Math.min(1, topUnit.move_progress / topUnit.move_required);
      g.append(svgNode('rect', { x: -barW / 2, y: 11.8, width: barW * mvRatio, height: 2, fill: '#38bdf8' }));
    }

    // 同格多队堆叠角标 ×N 与 -XX% 拥挤惩罚标签
    if (stack.length > 1) {
      const debuffPct = Math.round((1 - topUnit.stack_penalty) * 100);
      g.append(
        svgNode('rect', { x: 8, y: -26, width: 18, height: 11, rx: 3, fill: '#eab308' }),
        svgNode('text', { x: 17, y: -17.8, 'text-anchor': 'middle', fill: '#111', 'font-size': 8.5, 'font-weight': '800' }, `×${stack.length}`),
        svgNode('rect', { x: -24, y: -26, width: 30, height: 11, rx: 3, fill: '#dc2626' }),
        svgNode('text', { x: -9, y: -17.8, 'text-anchor': 'middle', fill: '#fff', 'font-size': 8, 'font-weight': '700' }, `-${debuffPct}%`),
      );
    }

    g.addEventListener('click', (ev) => {
      ev.stopPropagation();
      if (isBlue) {
        // 若已在当前格选中了其中一队，再次点击自动在栈内轮换选中下一队；否则默认选中栈顶第一队
        const idxInStack = stack.findIndex((u) => selectedUnitIds.length === 1 && u.id === selectedUnitIds[0]);
        const nextUnit = idxInStack >= 0 ? stack[(idxInStack + 1) % stack.length] : stack[0];
        selectedUnitIds = [nextUnit.id];
        selectedHex = topUnit.pos;
        render();
      } else if (selectedUnitIds.length > 0) {
        void issueOrder(selectedUnitIds, topUnit.pos);
      } else {
        selectedUnitIds = [];
        selectedHex = topUnit.pos;
        render();
      }
    });

    g.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      if (selectedUnitIds.length > 0) {
        void issueOrder(selectedUnitIds, topUnit.pos);
      }
    });

    unitLayer.append(g);
  }

  svgEl.append(tileLayer, roadLayer, frontLayer, rangeLayer, routeLayer, combatLayer, unitLayer);
}

function handleHexClick(tile: Tile) {
  if (!state) return;
  const friendlyAtTile = state.units.filter((u) => u.faction === 'blue' && sameAxial(u.pos, tile.pos));

  // 若已选中蓝方部队，点击非当前所在格（包括已有友军的其他格！因为允许无限堆叠）直接下达行军/集结或进攻命令！
  if (selectedUnitIds.length > 0) {
    const first = state.units.find((u) => u.id === selectedUnitIds[0]);
    if (first && !sameAxial(first.pos, tile.pos)) {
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

function renderInspector(st: GameState) {
  const box = document.getElementById('selection-card')!;
  const primary =
    st.units.find((u) => u.id === selectedUnitIds[0]) ??
    (selectedHex ? st.units.find((u) => sameAxial(u.pos, selectedHex)) : null) ??
    null;
  const hexPos = primary ? primary.pos : selectedHex ?? st.units[0]?.pos;
  const tile = st.tiles.find((t) => sameAxial(t.pos, hexPos)) ?? st.tiles[0];
  const stack = st.units.filter((u) => sameAxial(u.pos, tile.pos));

  box.replaceChildren();
  const h3 = document.createElement('h3');
  h3.innerHTML = `<span>${stack.length > 0 ? `同格驻军 (${stack.length} 队)` : '战区地块侦察'}</span><span>(${tile.col}, ${tile.row})</span>`;
  box.append(h3);

  // 同格堆叠切换器（支持单选某队单独撤开消惩罚，或全栈一起行动）
  if (stack.length > 1) {
    const debuffPct = Math.round((1 - stack[0].stack_penalty) * 100);
    const warn = document.createElement('div');
    warn.className = 'stack-warn';
    warn.textContent = `拥挤堆叠警告：当前格堆叠 ${stack.length} 支部队，全栈攻防效率 -${debuffPct}%（仅剩 ${Math.round(stack[0].stack_penalty * 100)}%）。建议分格展开！`;
    box.append(warn);

    const tabs = document.createElement('div');
    tabs.className = 'stack-tabs';
    for (const u of stack) {
      const btn = document.createElement('button');
      btn.className = `stack-tab ${selectedUnitIds.length === 1 && selectedUnitIds[0] === u.id ? 'active' : ''}`;
      btn.textContent = u.name;
      btn.onclick = () => {
        selectedUnitIds = u.faction === 'blue' ? [u.id] : [];
        selectedHex = u.pos;
        render();
      };
      tabs.append(btn);
    }
    if (stack[0].faction === 'blue') {
      const allBtn = document.createElement('button');
      allBtn.className = `stack-tab ${selectedUnitIds.length === stack.length ? 'active' : ''}`;
      allBtn.textContent = `全栈合编 (${stack.length}队)`;
      allBtn.onclick = () => {
        selectedUnitIds = stack.map((u) => u.id);
        render();
      };
      tabs.append(allBtn);
    }
    box.append(tabs);
  }

  const unit = primary ?? stack[0] ?? null;
  if (unit) {
    const tpl = st.templates[unit.template_id];
    const header = document.createElement('div');
    header.className = 'unit-header';
    header.innerHTML = `<strong>${selectedUnitIds.length > 1 ? `已选全栈 (${selectedUnitIds.length} 支部队)` : unit.name}</strong><span class="faction-pill ${unit.faction}">${unit.faction === 'blue' ? '蓝方' : '红方'}</span>`;
    box.append(header);

    const rangeDesc = tpl.range >= 2 ? `${tpl.range} 格（跨格轰击）` : '1 格（相邻近战）';
    const stackEffDesc = `${Math.round(unit.stack_penalty * 100)}%${stack.length > 1 ? ` (${stack.length}队同格)` : ''}`;

    const stats = document.createElement('div');
    stats.className = 'stat-grid';
    for (const [k, v] of [
      ['编制模板', tpl.name],
      ['交战射程', rangeDesc],
      ['兵力 (生效)', `${unit.strength.toFixed(0)} / ${tpl.max_strength.toFixed(0)}`],
      ['士气 (暂冻结)', `${unit.morale.toFixed(0)} / ${tpl.max_morale.toFixed(0)}`],
      ['堆叠效率', stackEffDesc],
      ['行军速度', `${tpl.speed} 点/秒`],
      ['软攻 / 硬攻', `${tpl.soft_attack.toFixed(0)} / ${tpl.hard_attack.toFixed(0)}`],
      ['防御 / 突破', `${tpl.defense.toFixed(0)} / ${tpl.breakthrough.toFixed(0)}`],
      ['装甲 / 穿深', `${tpl.armor.toFixed(0)} / ${tpl.piercing.toFixed(0)} (纯步兵)`],
      ['地形 / 堑壕', `${TERRAIN_META[tile.terrain].def} / +${unit.entrenchment * 5}%`],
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
      holdBtn.textContent = '原地固守 / 停火待命 (H)';
      holdBtn.onclick = () => void issueOrder(selectedUnitIds.length ? selectedUnitIds : [unit.id], unit.pos, true);
      actions.append(holdBtn);
      box.append(actions);

      const designerTitle = document.createElement('div');
      designerTitle.style.cssText = 'margin-top:11px;font-size:11px;color:var(--muted);';
      designerTitle.textContent = `纯步兵营级编制（${tpl.battalions.length}/8 营；全远程营时自动拥有 2–3 格跨格射程）：`;
      box.append(designerTitle);

      const chips = document.createElement('div');
      chips.className = 'battalion-chips';
      tpl.battalions.forEach((bn, idx) => {
        const chip = document.createElement('span');
        chip.className = 'bn-chip';
        chip.append(BN_LABEL[bn]);
        if (tpl.battalions.length > 1) {
          const rm = document.createElement('button');
          rm.textContent = '×';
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
        (['rifle', 'assault', 'mortar', 'heavy_art'] as BattalionType[]).forEach((bn) => {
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
  document.getElementById('vp-target')!.textContent = `/ ${state.target_vp}`;
  document.getElementById('casualty-stat')!.textContent = `歼敌 ${state.red_destroyed} · 战损 ${state.blue_lost}`;
  document.getElementById('tick-num')!.textContent = `T+${String(state.tick).padStart(2, '0')}`;
  (document.getElementById('btn-surrender') as HTMLButtonElement).disabled = !!state.winner;

  const banner = document.getElementById('victory-banner')!;
  if (state.winner) {
    const settleTip = currentUser
      ? state.settled
        ? '（已写入 SQLite 结算档案）'
        : ''
      : '（未登录游客局，不写入 SQLite 战绩）';
    banner.hidden = false;
    banner.textContent = `${state.win_reason || '战役结束'} ${settleTip}`;
  } else {
    banner.hidden = true;
  }

  renderBoard(state);
  renderInspector(state);

  const logList = document.getElementById('log-list')!;
  logList.replaceChildren();
  for (const line of state.logs.slice(0, 20)) {
    const li = document.createElement('li');
    li.textContent = line;
    logList.append(li);
  }
}

// 顶栏与弹窗交互事件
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

document.getElementById('btn-surrender')!.addEventListener('click', async () => {
  if (!state || state.winner) return;
  setPaused(true);
  state = await api<GameState>('/api/surrender', {});
  if (currentUser) await refreshUser();
  render();
});

document.getElementById('btn-reset')!.addEventListener('click', async () => {
  setPaused(true);
  state = await api<GameState>('/api/reset', {});
  selectedUnitIds = ['b-art-1'];
  selectedHex = null;
  render();
});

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

window.addEventListener('keydown', (ev) => {
  if (ev.target instanceof HTMLInputElement || ev.target instanceof HTMLTextAreaElement) return;
  if (ev.code === 'Space') {
    ev.preventDefault();
    setPaused(!paused);
  } else if (ev.key === 'n' || ev.key === 'N') {
    setPaused(true);
    void advanceTick();
  } else if ((ev.key === 'h' || ev.key === 'H') && selectedUnitIds.length > 0 && state) {
    const u = state.units.find((x) => x.id === selectedUnitIds[0]);
    if (u) void issueOrder(selectedUnitIds, u.pos, true);
  } else if (ev.key === 'Escape') {
    document.getElementById('auth-modal')!.hidden = true;
    document.getElementById('history-modal')!.hidden = true;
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

    if (pulseElapsedMs >= tickIntervalMs && !tickInFlight) {
      pulseElapsedMs = 0;
      void advanceTick();
    }
  }
  requestAnimationFrame(loop);
}

(async () => {
  await refreshUser();
  state = await api<GameState>('/api/state');
  selectedUnitIds = ['b-art-1']; // 默认选中 (3,4) 堆叠中的山炮队，直接展示射程圈与同格堆叠切换提示
  updateClockUI();
  render();
  lastFrameTs = performance.now();
  requestAnimationFrame(loop);
})();
