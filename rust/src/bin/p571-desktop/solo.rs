//! 单机模式：游戏本体和对手 AI 都在本程序里跑（不联网、不启动任何服务器），你亲手指挥一方。
//!
//! - 后台线程持有世界：每回合先让 AI 按它那一方的战争迷雾出招，再执行你的命令，然后推进一回合；
//! - 发给界面的画面先按你这一方的视野过滤（视野外的敌军、工事、战报都看不到），和联网对战一样；
//! - 布阵模式：开打前时钟停住，你的命令不走路、直接把部队摆到己方部署区里的目标格（全面战争式部署），
//!   摆好点“开始战斗”才开始走时间。对手 AI 用开局默认阵地。
//! - 每回合录一份全知画面，打完自动存复盘（和服务器复盘同一格式）。

use super::*;
use project571_rs::arena::{brain_by_id, fogged_world, EventView};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};

/// 一局最多多少回合（和对战服务器一样）
pub const SOLO_MAX_TICKS: i32 = MATCH_MAX_TICKS;

/// 界面发给单机线程的消息。
pub enum SoloMsg {
    Control(Control),
    Orders(Vec<Order>),
}

/// 部署区：己方这一侧最靠边的三成地图（列）。
pub fn in_deploy_zone(cols: i32, side: Faction, a: Axial) -> bool {
    let c = axial_to_offset(a).0;
    let depth = (cols as f32 * 0.3).round() as i32;
    if side == Faction::Blue { c < depth } else { c >= cols - depth }
}

/// 部署区边界线（世界坐标折线，沿区内最外一列格子靠敌方那一侧的边）。
pub fn deploy_border(cols: i32, rows: i32, side: Faction) -> Vec<Vec2> {
    let depth = (cols as f32 * 0.3).round() as i32;
    let (edge, dx) = if side == Faction::Blue { (depth - 1, 1.0) } else { (cols - depth, -1.0) };
    (0..rows).map(|r| hex_center(offset_to_axial(edge, r)) + Vec2::new(dx * HEX * SQRT3 / 2.0, 0.0)).collect()
}

/// 单机线程和界面共享的状态。
#[derive(Clone)]
pub struct SoloShared {
    /// 还在布阵（时钟没走）
    pub deploying: Arc<AtomicBool>,
    /// 观战模式：两边都是 AI，画面全知
    pub watch: bool,
    /// 双方 AI 的指挥链快照：回合 -> 文本行（每 CHAIN_EVERY 回合一份；没有编制的 AI 只有一行说明）
    pub chain: Arc<Mutex<std::collections::BTreeMap<i32, Vec<String>>>>,
}

/// 指挥链快照间隔（回合）
pub const CHAIN_EVERY: i32 = 8;

/// 按某一方视野过滤画面（同对战服务器的做法：视野外的格子保持上次看到的样子）。
struct SideView {
    side: Faction,
    ctrl: Vec<u8>,
    trench: Vec<u64>,
    logs: VecDeque<String>,
    last_tick: i32,
}

impl SideView {
    fn observe(&mut self, full: &WatchFrame) -> WatchFrame {
        let (cols, rows) = (full.cols, full.rows);
        let mask = full.seen_by(self.side);
        let seen = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            c >= 0 && r >= 0 && c < cols && r < rows && mask[(r * cols + c) as usize]
        };
        let tiles = full.tile_ctrl.as_bytes();
        if self.ctrl.len() != tiles.len() {
            self.ctrl = tiles.to_vec(); // 开局：双方各占一半，公开信息
        }
        for (i, &t) in tiles.iter().enumerate() {
            if mask.get(i).copied().unwrap_or(false) {
                self.ctrl[i] = t;
            }
        }
        if self.trench.len() != full.tile_trench.len() {
            self.trench = vec![0; full.tile_trench.len()];
        }
        for (i, &t) in full.tile_trench.iter().enumerate() {
            if mask.get(i).copied().unwrap_or(false) {
                self.trench[i] = t;
            }
        }
        let events: Vec<EventView> = full.events.iter().filter(|e| seen(e.at)).map(|e| EventView { from: e.from.iter().copied().filter(|&f| seen(f)).collect(), ..e.clone() }).collect();
        if full.tick != self.last_tick {
            for e in &events {
                self.logs.push_front(format!("[{}] {}", battle_clock(full.tick), e.summary));
            }
            self.logs.truncate(40);
        }
        self.last_tick = full.tick;
        let units = full
            .units
            .iter()
            .filter(|u| u.faction == self.side || seen(u.pos))
            .map(|u| if u.faction == self.side { u.clone() } else { WatchUnit { next: None, path_len: 0, bombard_target: None, move_progress: 0, ..u.clone() } })
            .collect();
        WatchFrame { units, events, tile_ctrl: String::from_utf8_lossy(&self.ctrl).into_owned(), tile_trench: self.trench.clone(), logs: self.logs.iter().cloned().collect(), ..full.clone() }
    }
}

/// 世界 → 全知画面。
fn full_frame(w: &World, names: &[String; 2], ids: &[String; 2], tick_ms: u64, paused: bool, engine_ms: f64) -> WatchFrame {
    let over = w.winner.is_some() || w.tick >= SOLO_MAX_TICKS;
    WatchFrame {
        tick: w.tick,
        cols: w.cols,
        rows: w.rows,
        per_side: w.per_side,
        title: w.scenario_title.clone(),
        blue_name: names[0].clone(),
        red_name: names[1].clone(),
        blue_doctrine: ids[0].clone(),
        red_doctrine: ids[1].clone(),
        paused,
        tick_ms,
        winner: w.winner,
        win_reason: if w.winner.is_some() { w.win_reason.clone() } else if over { limit_reason(SOLO_MAX_TICKS) } else { String::new() },
        blue_lost: w.blue_lost,
        red_destroyed: w.red_destroyed,
        units: w
            .units
            .iter()
            .filter(|u| u.strength > 0.0)
            .map(|u| WatchUnit {
                id: u.id.clone(),
                name: u.name.clone(),
                faction: u.faction,
                kind: u.kind,
                pos: u.pos,
                strength: u.strength,
                next: u.path.first().copied(),
                path_len: u.path.len(),
                bombard_target: u.bombard_target,
                move_progress: u.move_progress,
                entrench: u.entrench,
                deployed: u.deployed(),
                org: u.morale,
                routing: w.is_routing(&u.id),
                supply: u.supply,
            })
            .collect(),
        tile_ctrl: w.tiles.iter().map(|t| if t.controller == Faction::Blue { 'b' } else { 'r' }).collect(),
        tile_trench: w.tiles.iter().map(|t| trench_code(&t.dug)).collect(),
        events: w.events.iter().map(|e| EventView { kind: e.kind.to_string(), at: e.at, from: e.from.clone(), summary: e.summary.clone(), destroyed: e.destroyed }).collect(),
        logs: w.logs.iter().take(40).cloned().collect(),
        engine_ms,
        hq_blue: w.terrain.hq(Faction::Blue),
        hq_red: w.terrain.hq(Faction::Red),
        vision_range: w.vision(),
        terrain: Some(w.terrain.clone()),
        ..Default::default()
    }
}

/// 布阵：把命令里的部队直接摆到目标格（部署区内、没被占的最近一格）。
fn place(w: &mut World, side: Faction, orders: &[Order]) {
    let moving: HashSet<&str> = orders.iter().filter(|o| o.move_to.is_some()).map(|o| o.unit.as_str()).collect();
    let mut taken: HashSet<Axial> = w.units.iter().filter(|u| u.strength > 0.0 && !(u.faction == side && moving.contains(u.id.as_str()))).map(|u| u.pos).collect();
    let (cols, rows) = (w.cols, w.rows);
    let ok = |a: Axial, taken: &HashSet<Axial>| {
        let (c, r) = axial_to_offset(a);
        c >= 0 && r >= 0 && c < cols && r < rows && in_deploy_zone(cols, side, a) && !taken.contains(&a)
    };
    for o in orders {
        let Some(t) = o.move_to else { continue };
        let Some(u) = w.units.iter_mut().find(|u| u.faction == side && u.strength > 0.0 && u.id == o.unit) else { continue };
        let mut best = None;
        'ring: for rad in 0..40 {
            for dq in -rad..=rad {
                for dr in -rad..=rad {
                    let a = Axial { q: t.q + dq, r: t.r + dr };
                    if hex_distance(a, t) == rad && ok(a, &taken) {
                        best = Some(a);
                        break 'ring;
                    }
                }
            }
        }
        // 摆不下（部署区满了）就留在原地
        let to = best.unwrap_or(u.pos);
        taken.insert(to);
        u.pos = to;
        u.path.clear();
        u.bombard_target = None;
        u.move_progress = 0;
    }
}

/// 开一局单机：返回给界面的连接（画面 + 控制）和你的指挥座位。
///
/// `me_ai` 给了就是观战模式：`side` 这一方也交给这个 AI，画面全知，界面发来的命令不执行。
pub fn start(map: Option<&'static project571_rs::campaign::Campaign>, ai: &str, side: Faction, size: i32, tick_ms: u64, deploy: bool, nickname: &str, me_ai: Option<&str>, ctx: egui::Context) -> io::Result<(Link, command::CommandSeat, SoloShared)> {
    let mut brain = brain_by_id(ai).ok_or_else(|| io::Error::other(format!("未知 AI {ai}")))?;
    let mut my_brain = match me_ai {
        Some(id) => Some(brain_by_id(id).ok_or_else(|| io::Error::other(format!("未知 AI {id}")))?),
        None => None,
    };
    let watch = my_brain.is_some();
    let deploy = deploy && !watch;
    let me_name = me_ai.map(|id| format!("{}（AI）", builtin_ai_name(id).unwrap_or(id)));
    let nickname = me_name.as_deref().unwrap_or(nickname);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(571);
    let mut world = match map {
        Some(c) => World::new_campaign(c, t, t.rotate_left(17) ^ 0x571),
        None => World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, size, t, t.rotate_left(17) ^ 0x571),
    };
    world.ai_external = true;
    let ai_side = side.enemy();
    let ai_name = format!("{}（AI）", builtin_ai_name(ai).unwrap_or(ai));
    let mut names = [nickname.to_string(), ai_name.clone()];
    let mut ids = [me_ai.unwrap_or("").to_string(), ai.to_string()];
    if side == Faction::Red {
        names.swap(0, 1);
        ids.swap(0, 1);
    }
    let n = world.per_side;
    let opening = if let Some(c) = map {
        format!("[{}] {}：{}【{}】对{}【{}】。{}", c.clock(c.start_tick), c.title, c.side_names[0], names[0], c.side_names[1], names[1], c.desc)
    } else if watch {
        format!("[T+00] {n} vs {n} {}单机观战：蓝方【{}】对红方【{}】。", echelon_name(n), names[0], names[1])
    } else {
        format!("[T+00] {n} vs {n} {}单机：你指挥{}，对手【{ai_name}】。{}", echelon_name(n), if side == Faction::Blue { "蓝方" } else { "红方" }, if deploy { "布阵中：把部队摆进己方部署区，摆好点“开始战斗”。" } else { "" })
    };
    match world.logs.first_mut() {
        Some(l) => *l = opening,
        None => world.logs.push(opening),
    }

    let (tx, rx): (Sender<SoloMsg>, Receiver<SoloMsg>) = std::sync::mpsc::channel();
    let latest = Arc::new(Mutex::new(None));
    let lost = Arc::new(Mutex::new(None));
    let tape = Arc::new(Mutex::new(replay::Tape::default()));
    let ended = Arc::new(Mutex::new(None));
    let rejected = Arc::new(Mutex::new(VecDeque::new()));
    let shared = SoloShared { deploying: Arc::new(AtomicBool::new(deploy)), watch, chain: Arc::new(Mutex::new(Default::default())) };
    let (latest_t, tape_t, ended_t, rejected_t, sh) = (latest.clone(), tape.clone(), ended.clone(), rejected.clone(), shared.clone());
    let seed = t;
    std::thread::Builder::new().name("单机对局".into()).spawn(move || {
        let mut view = SideView { side, ctrl: Vec::new(), trench: Vec::new(), logs: VecDeque::new(), last_tick: -1 };
        let mut enc = project571_rs::wire::ServerEncoder::new();
        let mut tick_ms = tick_ms;
        // 布阵时停着等你点“开始战斗”；不布阵就直接开打
        // 上千个连的大战役先停着，让你看清局面、下完第一轮命令再按空格开打
        let mut paused = deploy || (!watch && map.is_some_and(|c| c.goal != project571_rs::campaign::Goal::City));
        let mut pending: Vec<Order> = Vec::new();
        let mut next = Instant::now();
        let mut dirty = true;
        let mut engine_ms = 0.0;
        let mut saved = false;
        loop {
            let over = world.winner.is_some() || world.tick >= SOLO_MAX_TICKS;
            // 等消息，最多等到下一回合
            let wait = if paused || over { std::time::Duration::from_millis(100) } else { next.saturating_duration_since(Instant::now()) };
            let first = match rx.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return, // 界面关了这一局
            };
            for m in first.into_iter().chain(rx.try_iter()) {
                dirty = true;
                match m {
                    SoloMsg::Control(Control::Pause) => paused = true,
                    SoloMsg::Control(Control::Resume) => {
                        paused = false;
                        sh.deploying.store(false, Ordering::Relaxed);
                        next = Instant::now();
                    }
                    SoloMsg::Control(Control::Speed { tick_ms: ms }) => {
                        tick_ms = ms.clamp(10, 60_000);
                        next = Instant::now();
                    }
                    SoloMsg::Control(_) => {}
                    SoloMsg::Orders(_) if watch => {}
                    SoloMsg::Orders(v) => {
                        if sh.deploying.load(Ordering::Relaxed) {
                            place(&mut world, side, &v);
                        } else {
                            pending.extend(v);
                        }
                    }
                }
            }
            if !paused && !over && Instant::now() >= next {
                let t0 = Instant::now();
                let mut ai_view = fogged_world(&world, ai_side, seed ^ world.tick as u64);
                let ai_orders = brain.plan(&mut ai_view, ai_side);
                let mut my_view = my_brain.as_ref().map(|_| fogged_world(&world, side, seed.rotate_left(7) ^ world.tick as u64));
                if let (Some(b), Some(v)) = (my_brain.as_mut(), my_view.as_mut()) {
                    pending = b.plan(v, side);
                }
                // 指挥链快照（按各自迷雾局面；观战时界面实时显示，你亲手指挥时只进复盘侧车文件）
                if world.tick % CHAIN_EVERY == 0 {
                    let mut lines = Vec::new();
                    let mut add = |label: &str, b: Option<&project571_rs::arena::Brain>, v: Option<&World>| {
                        let Some(b) = b else { return };
                        lines.push(format!("【{label}】"));
                        match v.and_then(|v| b.chain(v)) {
                            Some(t) => lines.extend(t.lines().filter(|l| !l.trim().is_empty()).map(|l| format!("  {l}"))),
                            None => lines.push("  （这家 AI 没有编制，各连单独决策）".into()),
                        }
                    };
                    let (bl, rl) = (format!("蓝方 {}", names[0]), format!("红方 {}", names[1]));
                    let (ai_l, my_l) = if ai_side == Faction::Blue { (bl.clone(), rl.clone()) } else { (rl.clone(), bl.clone()) };
                    let ai_first = ai_side == Faction::Blue;
                    if ai_first {
                        add(&ai_l, Some(&brain), Some(&ai_view));
                        add(&my_l, my_brain.as_ref(), my_view.as_ref());
                    } else {
                        add(&my_l, my_brain.as_ref(), my_view.as_ref());
                        add(&ai_l, Some(&brain), Some(&ai_view));
                    }
                    sh.chain.lock().unwrap().insert(world.tick, lines);
                }
                world.apply_orders(ai_side, &ai_orders);
                if !pending.is_empty() {
                    let rj = world.apply_orders(side, &pending);
                    pending.clear();
                    if !rj.is_empty() {
                        let mut q = rejected_t.lock().unwrap();
                        for r in rj.into_iter().take(4) {
                            q.push_back(format!("[{}] {r}", battle_clock(world.tick)));
                        }
                        while q.len() > 8 {
                            q.pop_front();
                        }
                    }
                }
                world.advance();
                engine_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let interval = std::time::Duration::from_millis(tick_ms);
                next += interval;
                if next + interval * 20 < Instant::now() {
                    next = Instant::now() + interval;
                }
                dirty = true;
            }
            if dirty {
                dirty = false;
                let full = full_frame(&world, &names, &ids, tick_ms, paused, engine_ms);
                // 录全知画面（打完存复盘）
                let mut bytes = enc.encode_frame(&full);
                if let Ok(Some(body)) = project571_rs::wire::take_frame(&mut bytes) {
                    tape_t.lock().unwrap().push(body, full.tick);
                }
                let mine = if watch { full } else { view.observe(&full) };
                *latest_t.lock().unwrap() = Some(Arc::new(mine));
                ctx.request_repaint();
            }
            let over = world.winner.is_some() || world.tick >= SOLO_MAX_TICKS;
            if over && !saved {
                saved = true;
                let t = tape_t.lock().unwrap();
                let note = match replay::export(&t.bodies, t.start) {
                    Ok((p, _)) => {
                        // 指挥链侧车文件：回放时右边显示（格式见 main.rs load_chain）
                        let chain = sh.chain.lock().unwrap();
                        if !chain.is_empty() {
                            let mut text = String::new();
                            for (t, lines) in chain.iter() {
                                text.push_str(&format!("=== {t} ===\n"));
                                for l in lines {
                                    text.push_str(l);
                                    text.push('\n');
                                }
                            }
                            let _ = std::fs::write(format!("{}.chain.txt", p.display()), text);
                        }
                        format!("本局结束，复盘已存：{}", p.display())
                    }
                    Err(e) => format!("本局结束（复盘没存成：{e}）"),
                };
                *ended_t.lock().unwrap() = Some(note);
                ctx.request_repaint();
            }
        }
    })?;

    let link = Link {
        addr: "单机".into(),
        writer: None,
        tape,
        replay: None,
        latest,
        lost,
        child: None,
        owner: Arc::new(AtomicBool::new(true)),
        side,
        solo: Some(tx.clone()),
    };
    let seat = command::CommandSeat::local(side, tx, rejected, ended);
    Ok((link, seat, shared))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_stays_in_zone_and_unique() {
        let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1, 2);
        let mine: Vec<String> = w.units.iter().filter(|u| u.faction == Faction::Blue).take(30).map(|u| u.id.clone()).collect();
        // 全部摆到地图正中（部署区外）同一格：应被收进部署区、各占一格
        let target = offset_to_axial(w.cols / 2, w.rows / 2);
        let orders: Vec<Order> = mine.iter().map(|id| Order { unit: id.clone(), move_to: Some(target), ..Default::default() }).collect();
        place(&mut w, Faction::Blue, &orders);
        let cells: HashSet<Axial> = w.units.iter().filter(|u| u.strength > 0.0).map(|u| u.pos).collect();
        assert_eq!(cells.len(), w.units.iter().filter(|u| u.strength > 0.0).count(), "有部队叠在一格");
        for id in &mine {
            let u = w.units.iter().find(|u| &u.id == id).unwrap();
            assert!(in_deploy_zone(w.cols, Faction::Blue, u.pos), "{id} 摆到了部署区外");
            assert!(u.path.is_empty());
        }
        // 红方部署区在右边
        assert!(in_deploy_zone(w.cols, Faction::Red, offset_to_axial(w.cols - 1, 0)));
        assert!(!in_deploy_zone(w.cols, Faction::Red, offset_to_axial(0, 0)));
    }

    fn latest(link: &Link) -> Arc<WatchFrame> {
        link.latest.lock().unwrap().clone().expect("还没有画面")
    }

    #[test]
    fn deploy_then_fight() {
        let (mut link, mut seat, sh) = start(None, "counter", Faction::Blue, 50, 5, true, "测试", None, egui::Context::default()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let f0 = latest(&link);
        assert_eq!(f0.tick, 0);
        assert!(sh.deploying.load(Ordering::Relaxed));
        // 只看得见我方视野内的敌军（开局两军相距很远：一个都看不见）
        assert!(f0.units.iter().all(|u| u.faction == Faction::Blue), "布阵时看见了敌军");
        // 布阵：把一个连摆到部署区里另一个地方，时钟不走
        let u = f0.units[0].clone();
        let to = offset_to_axial(2, 2);
        seat.send(vec![Order { unit: u.id.clone(), move_to: Some(to), ..Default::default() }]);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let f1 = latest(&link);
        assert_eq!(f1.tick, 0, "布阵时时钟走了");
        let moved = f1.units.iter().find(|x| x.id == u.id).unwrap();
        assert!(hex_distance(moved.pos, to) <= 1, "没摆到位：{:?}", moved.pos);
        // 开始战斗：时钟走起来，AI 在动
        link.send(Control::Resume);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let f2 = latest(&link);
        assert!(!sh.deploying.load(Ordering::Relaxed));
        assert!(f2.tick > 20, "开打后回合没走：{}", f2.tick);
    }

    #[test]
    fn watch_mode_shows_both_sides_and_chains() {
        let (link, _seat, sh) = start(None, "ai-claude", Faction::Red, 50, 2, true, "测试", Some("ai-指挥链"), egui::Context::default()).unwrap();
        assert!(sh.watch);
        let t0 = Instant::now();
        while sh.chain.lock().unwrap().range(CHAIN_EVERY..).next().is_none() {
            assert!(t0.elapsed().as_secs() < 20, "观战没开打或没录指挥链");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // 全知画面：两边部队都在（开局两军相距很远，我方视野里本来看不到敌军）
        let f = latest(&link);
        assert!(f.units.iter().any(|u| u.faction == Faction::Blue) && f.units.iter().any(|u| u.faction == Faction::Red));
        assert!(!sh.deploying.load(Ordering::Relaxed), "观战不该停在布阵");
        let c = sh.chain.lock().unwrap();
        let lines = c.range(CHAIN_EVERY..).next().unwrap().1;
        let text = lines.join("\n");
        assert!(text.contains("【蓝方") && text.contains("【红方"), "{text}");
        assert!(text.contains("师"), "DeepSeek 的编制没出来：{text}");
        assert!(text.contains("没有编制"), "Claude 应标明没有编制：{text}");
    }

    /// 实测：玩家一个命令不下，只靠自动锁敌（某一档）打完一局。cargo test --release --bin p571-desktop auto_engage_bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn auto_engage_bench() {
        use super::command::Stance;
        use super::command::InfPriority;
        // P571_BENCH=ai:档:规则（逗号分隔）、P571_BENCH_N=每组局数；不给就全跑一遍
        let n: usize = std::env::var("P571_BENCH_N").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        let combos: Vec<(String, Stance, InfPriority)> = match std::env::var("P571_BENCH") {
            Ok(v) => v
                .split(',')
                .map(|c| {
                    let p: Vec<&str> = c.split(':').collect();
                    let st = Stance::ALL.into_iter().find(|s| s.name() == p[1]).expect("档位名");
                    let ip = InfPriority::ALL.into_iter().find(|s| s.name() == p[2]).expect("规则名");
                    (p[0].to_string(), st, ip)
                })
                .collect(),
            Err(_) => ["counter", "encircle", "ai-gpt"].iter().flat_map(|ai| [Stance::Pursue, Stance::Hunt].into_iter().flat_map(move |s| InfPriority::ALL.into_iter().map(move |p| (ai.to_string(), s, p)))).collect(),
        };
        for (ai, st, ip) in combos.iter().flat_map(|c| std::iter::repeat_n(c.clone(), n)) {
            let ai = ai.as_str();
            {
                let me = if std::env::var("P571_BENCH_SIDE").as_deref() == Ok("red") { Faction::Red } else { Faction::Blue };
                // P571_BENCH_MS：每回合毫秒数（默认 2；太快时自动锁敌收不齐画面，约每 8 回合才下一次命令，比真人开着它弱）
                let ms: u64 = std::env::var("P571_BENCH_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
                let (_link, seat, _sh) = start(None, ai, me, 100, ms, false, "测试", None, egui::Context::default()).unwrap();
                let mut cmd = command::Command { seat: Some(seat), ..Default::default() };
                let link = _link;
                let mut last = -1;
                let mut armed = false;
                let t0 = Instant::now();
                let f = loop {
                    let f = link.latest.lock().unwrap().clone();
                    if let Some(f) = f {
                        if f.tick != last {
                            last = f.tick;
                            cmd.prune(&f);
                            if !armed {
                                armed = true;
                                let ids: Vec<String> = f.units.iter().filter(|u| u.faction == me).map(|u| u.id.clone()).collect();
                                for id in ids {
                                    cmd.engage.insert(id, command::Engage { stance: st, inf: ip, ..Default::default() });
                                }
                            }
                            cmd.auto(&f);
                        }
                        if f.winner.is_some() || f.tick >= SOLO_MAX_TICKS || t0.elapsed().as_secs() > 120 + 4 * ms {
                            break f;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_micros(300));
                };
                let mine = f.units.iter().filter(|u| u.faction == me).count();
                let foe = f.units.iter().filter(|u| u.faction != me).count();
                let res = match f.winner { Some(x) if x == me => "自动锁敌胜", Some(_) => "AI 胜", None => "平局" };
                println!("对手 {ai:8} 锁敌 {:6} 步兵 {:6} 执{} → 第 {:4} 回合 {res}  自动锁敌剩 {mine} 连，AI 剩 {foe} 连（AI 视野内）", st.name(), ip.name(), if me == Faction::Blue { "蓝" } else { "红" }, f.tick);
            }
        }
    }
}
