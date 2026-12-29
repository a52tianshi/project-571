// 571 对战服务器监控页：每 2 秒拉一次 /api/status，画本机指标曲线、对战服务器每帧耗时与房间列表。

interface Sample {
  t: number; cpu: number; proc_cpu: number; load1: number;
  mem_total_mb: number; mem_used_mb: number; rss_mb: number;
  rx_kbs: number; tx_kbs: number;
  rooms_playing: number; players: number;
  frames: number; frame_p95_ms: number; frame_max_ms: number;
}

interface Room {
  name: string; state: "waiting" | "playing" | "finished";
  blue: string; red: string; blue_online: boolean; red_online: boolean;
  vs_ai: string | null; size: number; tick: number; max_ticks: number;
  blue_left: number; red_left: number; winner: string | null; reason: string;
  created: number; started: number; finished: number;
  replay?: string;
  frame_last_ms: number; frame_p95_ms: number; frame_max_ms: number;
  over_budget: number; late: number;
  owner: string; tick_ms: number; paused: boolean; watchers: number;
}

interface Matcher {
  rooms_playing: number; rooms_waiting: number; players_online: number; watchers: number; lobbies: number;
  matches_total: number; connections_total: number; rejected_total: number;
  frames_total: number; over_budget_total: number; late_total: number;
  frame_p50_ms: number; frame_p95_ms: number; frame_p99_ms: number; frame_max_ms: number;
}

interface Status {
  version: string; uptime_s: number; game_addr: string; tick_ms: number; max_rooms: number;
  frame_budget_ms: number; cores: number;
  now: Sample; history: Sample[]; matcher: Matcher; rooms: Room[]; finished: Room[];
}

const $ = (id: string): HTMLElement => document.getElementById(id)!;

function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}

function fmt(n: number, d = 1): string {
  return Number.isFinite(n) ? n.toFixed(d) : "-";
}

function duration(s: number): string {
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  if (d > 0) return `${d} 天 ${h} 小时`;
  if (h > 0) return `${h} 小时 ${m} 分`;
  return `${m} 分 ${Math.floor(s % 60)} 秒`;
}

function clock(unix: number): string {
  if (!unix) return "-";
  const t = new Date(unix * 1000);
  const p = (x: number) => String(x).padStart(2, "0");
  return `${p(t.getMonth() + 1)}-${p(t.getDate())} ${p(t.getHours())}:${p(t.getMinutes())}`;
}

function cssVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

/** 画几条折线（共用纵轴，从 0 开始）；`limit` 给出时再画一条红色虚线。 */
function lines(canvas: HTMLCanvasElement, series: { data: number[]; color: string }[], limit?: number, minTop = 1): void {
  const dpr = window.devicePixelRatio || 1;
  const w = canvas.clientWidth, h = canvas.clientHeight;
  if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
    canvas.width = w * dpr;
    canvas.height = h * dpr;
  }
  const g = canvas.getContext("2d")!;
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, h);
  const all = series.flatMap((s) => s.data);
  let top = Math.max(minTop, ...all, limit ?? 0) * 1.15;
  const mag = Math.pow(10, Math.floor(Math.log10(top)));
  top = Math.ceil(top / mag) * mag;
  const left = 34, bottom = h - 4;
  const n = Math.max(2, ...series.map((s) => s.data.length));
  const x = (i: number) => left + ((w - left - 4) * i) / (n - 1);
  const y = (v: number) => bottom - ((bottom - 6) * v) / top;
  g.font = "11px -apple-system, sans-serif";
  g.fillStyle = cssVar("--muted");
  g.strokeStyle = cssVar("--line");
  g.lineWidth = 1;
  for (const v of [0, top / 2, top]) {
    g.beginPath();
    g.moveTo(left, y(v));
    g.lineTo(w, y(v));
    g.stroke();
    g.fillText(v >= 100 ? v.toFixed(0) : v.toPrecision(2), 2, y(v) + 4);
  }
  if (limit !== undefined) {
    g.setLineDash([4, 4]);
    g.strokeStyle = cssVar("--bad");
    g.beginPath();
    g.moveTo(left, y(limit));
    g.lineTo(w, y(limit));
    g.stroke();
    g.setLineDash([]);
  }
  for (const s of series) {
    g.strokeStyle = s.color;
    g.lineWidth = 1.6;
    g.beginPath();
    s.data.forEach((v, i) => (i === 0 ? g.moveTo(x(i + n - s.data.length), y(v)) : g.lineTo(x(i + n - s.data.length), y(v))));
    g.stroke();
  }
}

function card(label: string, value: string, sub: string, cls = ""): string {
  return `<div class="card"><div class="label">${label}</div><div class="value ${cls}">${value}</div><div class="sub">${sub}</div></div>`;
}

function renderKpis(st: Status): void {
  const s = st.now, m = st.matcher;
  const memPct = s.mem_total_mb > 0 ? (100 * s.mem_used_mb) / s.mem_total_mb : 0;
  const frameCls = m.frame_p95_ms > st.frame_budget_ms ? "bad" : m.frame_p95_ms > st.frame_budget_ms / 2 ? "warn" : "good";
  const reliability = m.frames_total > 0 ? 100 * (1 - (m.over_budget_total + m.late_total) / m.frames_total) : 100;
  const relCls = reliability >= 99.9 ? "good" : reliability >= 99 ? "warn" : "bad";
  $("kpis").innerHTML = [
    card("CPU", `${fmt(s.cpu)}%`, `本服务 ${fmt(s.proc_cpu)}% · ${st.cores} 核 · 负载 ${fmt(s.load1, 2)}`, s.cpu > 85 ? "bad" : s.cpu > 60 ? "warn" : ""),
    card("内存", `${fmt(memPct, 0)}%`, `${fmt(s.mem_used_mb, 0)} / ${fmt(s.mem_total_mb, 0)} MB · 本服务 ${fmt(s.rss_mb)} MB`, memPct > 90 ? "bad" : memPct > 75 ? "warn" : ""),
    card("网络", `↓${fmt(s.rx_kbs)} ↑${fmt(s.tx_kbs)}`, "KB/s（整机，不含回环）"),
    card("每帧耗时 P95", `${fmt(m.frame_p95_ms, 2)} ms`, `P50 ${fmt(m.frame_p50_ms, 2)} · P99 ${fmt(m.frame_p99_ms, 2)} · 最大 ${fmt(m.frame_max_ms, 2)}（近 60 秒，预算 ${st.frame_budget_ms} ms）`, frameCls),
    card("可靠性", `${fmt(reliability, 2)}%`, `共 ${m.frames_total} 帧 · 超预算 ${m.over_budget_total} · 晚开始 ${m.late_total}`, relCls),
    card("对战", `${m.rooms_playing} 局进行中`, `等人 ${m.rooms_waiting} · 指挥官 ${m.players_online} · 观众 ${m.watchers} · 大厅 ${m.lobbies} 人 · 累计 ${m.matches_total} 局`),
  ].join("");
}

function side(name: string, online: boolean, cls: string): string {
  if (!name) return `<span class="meta">等待加入…</span>`;
  return `<span class="${cls}${online ? "" : " off"}">${esc(name)}</span>`;
}

function renderRooms(st: Status): void {
  if (st.rooms.length === 0) {
    $("rooms").innerHTML = `<div class="empty">现在没有房间。指挥官连上 <code>${esc(st.game_addr.replace("0.0.0.0", location.hostname))}</code> 就会自动配对。</div>`;
    return;
  }
  const rows = st.rooms.map((r) => {
    const pct = r.max_ticks > 0 ? Math.min(100, (100 * r.tick) / r.max_ticks) : 0;
    const state = r.state === "playing" ? `<span class="tag playing">对战中</span>` : `<span class="tag waiting">等人</span>`;
    const frame = r.state === "playing" ? `${fmt(r.frame_p95_ms, 2)} / ${fmt(r.frame_max_ms, 2)}` : "-";
    const issues = r.state === "playing" ? `<span class="${r.over_budget + r.late > 0 ? "warn" : "meta"}">${r.over_budget} / ${r.late}</span>` : "-";
    return `<tr>
      <td>${esc(r.name)}${r.vs_ai ? ` <span class="meta">vs AI</span>` : ""}</td>
      <td>${state}</td>
      <td>${side(r.blue, r.state !== "playing" || r.blue_online, "b")} <span class="meta">vs</span> ${side(r.red, r.state !== "playing" || r.red_online, "r")}</td>
      <td>${r.state === "playing" ? `第 ${r.tick} 回合<div class="bar"><div style="width:${pct}%"></div></div>` : "-"}</td>
      <td>每方 ${r.size} 连${r.state === "playing" ? `<span class="meta">（比赛中不公开剩余）</span>` : ""}</td>
      <td>${frame}</td>
      <td>${issues}</td>
      <td>${r.tick_ms ? `${r.tick_ms} ms${r.paused ? " · 暂停" : ""}` : "-"}</td>
      <td>${r.watchers ?? 0}</td>
      <td>${r.owner ? esc(r.owner) : `<span class="meta">自动配对</span>`}</td>
      <td class="meta">${clock(r.started || r.created)}</td>
    </tr>`;
  });
  $("rooms").innerHTML = `<table><thead><tr><th>房间</th><th>状态</th><th>蓝方 vs 红方</th><th>进度</th><th>规模</th><th>帧 P95 / 最大 (ms)</th><th>超预算 / 晚开始</th><th>每回合</th><th>观众</th><th>房主</th><th>开始</th></tr></thead><tbody>${rows.join("")}</tbody></table>`;
}

function renderFinished(st: Status): void {
  if (st.finished.length === 0) {
    $("finished").innerHTML = `<div class="empty">还没有结束的对局。</div>`;
    return;
  }
  const rows = st.finished.map((r) => {
    const mins = r.started && r.finished ? duration(r.finished - r.started) : "-";
    return `<tr>
      <td class="meta">${clock(r.finished)}</td>
      <td>${esc(r.name)}</td>
      <td><span class="b">${esc(r.blue || "-")}</span> <span class="meta">vs</span> <span class="r">${esc(r.red || "-")}</span></td>
      <td>${r.winner ? esc(r.winner) : `<span class="meta">无</span>`}</td>
      <td>${r.started ? `${r.tick} 回合 · ${mins}` : "-"}</td>
      <td>${r.started ? `<span class="b">${r.blue_left}</span> : <span class="r">${r.red_left}</span>` : "-"}</td>
      <td class="meta">${esc(r.reason)}</td>
      <td>${r.replay ? `<a href="./replays/${encodeURIComponent(r.replay)}" download>下载</a>` : `<span class="meta">-</span>`}</td>
    </tr>`;
  });
  $("finished").innerHTML = `<table><thead><tr><th>结束</th><th>房间</th><th>对阵</th><th>胜方</th><th>时长</th><th>剩余</th><th>结果</th><th>复盘</th></tr></thead><tbody>${rows.join("")}</tbody></table>`;
}

function renderCharts(st: Status): void {
  const h = st.history;
  const c = (id: string) => $(id) as HTMLCanvasElement;
  const s1 = cssVar("--s1"), s2 = cssVar("--s2");
  lines(c("c-cpu"), [{ data: h.map((s) => s.cpu), color: s1 }, { data: h.map((s) => s.proc_cpu), color: s2 }], undefined, 10);
  lines(c("c-mem"), [{ data: h.map((s) => s.mem_used_mb), color: s1 }, { data: h.map((s) => s.rss_mb), color: s2 }], st.now.mem_total_mb || undefined, 10);
  lines(c("c-net"), [{ data: h.map((s) => s.rx_kbs), color: s1 }, { data: h.map((s) => s.tx_kbs), color: s2 }], undefined, 1);
  lines(c("c-frame"), [{ data: h.map((s) => s.frame_p95_ms), color: s1 }, { data: h.map((s) => s.frame_max_ms), color: s2 }], st.frame_budget_ms, 1);
}

let last: Status | null = null;
/** 曲线数据留在本地，之后每次只取新增的采样点（整段历史有 100 多 KB，每 2 秒全拉一遍太费流量）。 */
let samples: Sample[] = [];

async function tick(): Promise<void> {
  try {
    const since = samples.length > 0 ? `?since=${samples[samples.length - 1].t}` : "";
    const res = await fetch(`/api/status${since}`, { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const st = (await res.json()) as Status;
    samples = samples.concat(st.history).slice(-600);
    st.history = samples;
    last = st;
    $("dot").className = "dot ok";
    $("meta").textContent = `v${st.version} · 已运行 ${duration(st.uptime_s)} · 对战端口 ${st.game_addr.replace("0.0.0.0", location.hostname)} · 每回合 ${st.tick_ms} ms · ${new Date().toLocaleTimeString()}`;
    renderKpis(st);
    renderCharts(st);
    renderRooms(st);
    renderFinished(st);
    $("howto").innerHTML = `指挥官接入：TCP 连 <code>${esc(st.game_addr.replace("0.0.0.0", location.hostname))}</code>，第一行发 <code>{"type":"hello","name":"你的名字"}</code> 自动配对；加 <code>"room":"房间名"</code> 进指定房间，加 <code>"vs":"encircle"</code> 跟服务器自带的合围歼灭 AI 打（换别的 AI 就换 ID，见 <a href="/rules">规则</a>第 10 节）。`;
  } catch (e) {
    $("dot").className = "dot bad";
    $("meta").textContent = `连不上服务器：${(e as Error).message}`;
  }
}

window.addEventListener("resize", () => last && renderCharts(last));
tick();
setInterval(tick, 2000);
