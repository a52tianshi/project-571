//! 线格式：protobuf（`proto/p571.proto`，生成代码在 `pb.rs`），每条消息前面是 varint 长度，不压缩。
//!
//! 程序内部仍用 `arena` 里的 `ClientMsg` / `ServerMsg` / `Observation` / `WatchFrame` 等类型，
//! 只在收发时经这里转换。局面与观战画面只发变化：
//! - `ServerEncoder`（每条连接一个，放在写线程里）记住上次实际发出去的内容，这次只编码变了的单位与字段；
//!   读得慢被跳过的回合不影响正确性，因为增量总是相对“上次发出去的”。
//! - `ServerDecoder`（每条连接一个）把收到的增量合并成完整的 `Observation` / `WatchFrame`。

use crate::arena::{AiClock, ClientMsg, Control, EventView, Observation, RoomInfo, Rules, ServerMsg, TemplateView, UnitView, WatchFrame, WatchUnit};
use crate::engine::*;
use crate::pb;
use prost::Message;
use std::collections::{BTreeMap, HashMap};
use std::io;

/// 单条消息的长度上限（防止对方发来离谱的长度）。
pub const MAX_FRAME: usize = 16 << 20;

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

// ---------------------------------------------------------------- 分帧

/// 从缓冲里取出一条完整的消息（varint 长度 + 本体）；不完整返回 Ok(None)，数据留在缓冲里。
pub fn take_frame(buf: &mut Vec<u8>) -> io::Result<Option<Vec<u8>>> {
    let mut len: u64 = 0;
    let mut shift = 0;
    let mut header = 0;
    loop {
        let Some(&b) = buf.get(header) else { return Ok(None) };
        len |= ((b & 0x7f) as u64) << shift;
        header += 1;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 35 {
            return Err(bad("消息长度字段损坏"));
        }
    }
    let len = len as usize;
    if len > MAX_FRAME {
        return Err(bad(format!("消息太长：{len} 字节")));
    }
    if buf.len() < header + len {
        return Ok(None);
    }
    let body = buf[header..header + len].to_vec();
    buf.drain(..header + len);
    Ok(Some(body))
}

fn framed<M: Message>(m: &M) -> Vec<u8> {
    m.encode_length_delimited_to_vec()
}

// ---------------------------------------------------------------- 基本类型

fn side(f: Faction) -> i32 {
    match f {
        Faction::Blue => pb::Side::Blue as i32,
        Faction::Red => pb::Side::Red as i32,
    }
}

fn side_opt(f: Option<Faction>) -> i32 {
    f.map(side).unwrap_or(pb::Side::None as i32)
}

fn faction(v: i32) -> Option<Faction> {
    match pb::Side::try_from(v) {
        Ok(pb::Side::Blue) => Some(Faction::Blue),
        Ok(pb::Side::Red) => Some(Faction::Red),
        _ => None,
    }
}

fn kind(k: UnitKind) -> i32 {
    match k {
        UnitKind::Infantry => pb::UnitKind::Infantry as i32,
        UnitKind::Artillery => pb::UnitKind::Artillery as i32,
        UnitKind::Cavalry => pb::UnitKind::Cavalry as i32,
        UnitKind::Transport => pb::UnitKind::Transport as i32,
    }
}

fn unit_kind(v: i32) -> UnitKind {
    match pb::UnitKind::try_from(v) {
        Ok(pb::UnitKind::Artillery) => UnitKind::Artillery,
        Ok(pb::UnitKind::Cavalry) => UnitKind::Cavalry,
        Ok(pb::UnitKind::Transport) => UnitKind::Transport,
        _ => UnitKind::Infantry,
    }
}

fn hex(a: Axial) -> pb::Hex {
    pb::Hex { q: a.q, r: a.r }
}

fn axial(h: &pb::Hex) -> Axial {
    Axial { q: h.q, r: h.r }
}

fn axial_or(h: &Option<pb::Hex>) -> Axial {
    h.as_ref().map(axial).unwrap_or_default()
}

fn hexes(v: &[Axial]) -> pb::HexList {
    pb::HexList { qr: v.iter().flat_map(|a| [a.q, a.r]).collect() }
}

fn axials(h: &pb::HexList) -> Vec<Axial> {
    h.qr.chunks_exact(2).map(|c| Axial { q: c[0], r: c[1] }).collect()
}

fn event(e: &EventView) -> pb::Event {
    pb::Event { kind: e.kind.clone(), at: Some(hex(e.at)), from: Some(hexes(&e.from)), summary: e.summary.clone(), destroyed: e.destroyed }
}

fn event_view(e: &pb::Event) -> EventView {
    EventView { kind: e.kind.clone(), at: axial_or(&e.at), from: e.from.as_ref().map(axials).unwrap_or_default(), summary: e.summary.clone(), destroyed: e.destroyed }
}

fn template(t: &TemplateView) -> pb::Template {
    pb::Template { max_strength: t.max_strength, attack: t.attack, defense: t.defense, range: t.range, speed: t.speed, max_supply: t.max_supply }
}

fn template_view(t: &Option<pb::Template>) -> TemplateView {
    let t = t.clone().unwrap_or_default();
    TemplateView { max_strength: t.max_strength, attack: t.attack, defense: t.defense, range: t.range, speed: t.speed, max_supply: t.max_supply }
}

fn room(r: &RoomInfo) -> pb::RoomInfo {
    pb::RoomInfo {
        name: r.name.clone(),
        state: r.state.clone(),
        owner: r.owner.clone(),
        blue: r.blue.clone(),
        red: r.red.clone(),
        blue_seat: r.blue_seat.clone(),
        red_seat: r.red_seat.clone(),
        blue_online: r.blue_online,
        red_online: r.red_online,
        size: r.size,
        tick: r.tick,
        max_ticks: r.max_ticks,
        tick_ms: r.tick_ms,
        paused: r.paused,
        watchers: r.watchers as u32,
        blue_left: r.blue_left as u32,
        red_left: r.red_left as u32,
        winner: r.winner.clone(),
        reason: r.reason.clone(),
        error: r.error.clone(),
        created: r.created,
        started: r.started,
        finished: r.finished,
        frame_last_ms: r.frame_last_ms,
        frame_p95_ms: r.frame_p95_ms,
        frame_max_ms: r.frame_max_ms,
        over_budget: r.over_budget,
        late: r.late,
        replay: r.replay.clone(),
    }
}

fn room_info(r: pb::RoomInfo) -> RoomInfo {
    RoomInfo {
        name: r.name,
        state: r.state,
        owner: r.owner,
        blue: r.blue,
        red: r.red,
        blue_seat: r.blue_seat,
        red_seat: r.red_seat,
        blue_online: r.blue_online,
        red_online: r.red_online,
        size: r.size,
        tick: r.tick,
        max_ticks: r.max_ticks,
        tick_ms: r.tick_ms,
        paused: r.paused,
        watchers: r.watchers as usize,
        blue_left: r.blue_left as usize,
        red_left: r.red_left as usize,
        winner: r.winner,
        reason: r.reason,
        error: r.error,
        created: r.created,
        started: r.started,
        finished: r.finished,
        frame_last_ms: r.frame_last_ms,
        frame_p95_ms: r.frame_p95_ms,
        frame_max_ms: r.frame_max_ms,
        over_budget: r.over_budget,
        late: r.late,
        replay: r.replay.clone(),
    }
}

// ---------------------------------------------------------------- 客户端消息（无状态）

pub fn encode_client(m: &ClientMsg) -> Vec<u8> {
    use pb::client_msg::Msg;
    let msg = match m.clone() {
        ClientMsg::Hello { name, side: s, room, vs, size } => Msg::Hello(pb::Hello { name, side: side_opt(s), room, vs, size }),
        ClientMsg::Orders { tick, orders, think_us } => Msg::Orders(pb::Orders {
            tick,
            think_us,
            orders: orders
                .iter()
                .map(|o| pb::Order { unit: o.unit.clone(), hold: o.hold, bombard: o.bombard.map(hex), path: o.path.as_deref().map(hexes), move_to: o.move_to.map(hex), dig: o.dig, deliver: o.deliver.clone() })
                .collect(),
        }),
        ClientMsg::Watch { name, room, key, side: s } => Msg::Watch(pb::Watch { name, room, key, side: side_opt(s) }),
        ClientMsg::Control { cmd } => {
            use pb::control::Cmd;
            let cmd = match cmd {
                Control::Pause => Cmd::Pause(pb::Empty {}),
                Control::Resume => Cmd::Resume(pb::Empty {}),
                Control::Speed { tick_ms } => Cmd::SpeedTickMs(tick_ms),
                Control::Step { n } => Cmd::Step(n),
                Control::Reset { size, blue, red } => Cmd::Reset(pb::Reset { size, blue, red }),
                Control::Doctrine { side: s, doctrine } => Cmd::Doctrine(pb::SetDoctrine { side: side(s), doctrine }),
            };
            Msg::Control(pb::Control { cmd: Some(cmd) })
        }
        ClientMsg::Lobby { name } => Msg::Lobby(pb::Lobby { name }),
        ClientMsg::CreateRoom { room, size, tick_ms, blue, red } => Msg::CreateRoom(pb::CreateRoom { room, size, tick_ms, blue, red }),
        ClientMsg::SetSeat { room, key, side: s, ai } => Msg::SetSeat(pb::SetSeat { room, key, side: side(s), ai }),
        ClientMsg::StartRoom { room, key, tick_ms } => Msg::StartRoom(pb::StartRoom { room, key, tick_ms }),
        ClientMsg::CloseRoom { room, key } => Msg::CloseRoom(pb::CloseRoom { room, key }),
        ClientMsg::ConfigRoom { room, key, size } => Msg::ConfigRoom(pb::ConfigRoom { room, key, size }),
    };
    framed(&pb::ClientMsg { msg: Some(msg) })
}

pub fn decode_client(body: &[u8]) -> io::Result<ClientMsg> {
    use pb::client_msg::Msg;
    let m = pb::ClientMsg::decode(body).map_err(|e| bad(format!("无法解析的消息：{e}")))?;
    Ok(match m.msg.ok_or_else(|| bad("空消息"))? {
        Msg::Hello(h) => ClientMsg::Hello { name: h.name, side: faction(h.side), room: h.room, vs: h.vs, size: h.size },
        Msg::Orders(o) => ClientMsg::Orders {
            tick: o.tick,
            think_us: o.think_us,
            orders: o
                .orders
                .into_iter()
                .map(|o| Order { unit: o.unit, hold: o.hold, bombard: o.bombard.as_ref().map(axial), path: o.path.as_ref().map(axials), move_to: o.move_to.as_ref().map(axial), dig: o.dig, deliver: o.deliver })
                .collect(),
        },
        Msg::Watch(w) => ClientMsg::Watch { name: w.name, room: w.room, key: w.key, side: faction(w.side) },
        Msg::Control(c) => {
            use pb::control::Cmd;
            let cmd = match c.cmd.ok_or_else(|| bad("空控制命令"))? {
                Cmd::Pause(_) => Control::Pause,
                Cmd::Resume(_) => Control::Resume,
                Cmd::SpeedTickMs(tick_ms) => Control::Speed { tick_ms },
                Cmd::Step(n) => Control::Step { n },
                Cmd::Reset(r) => Control::Reset { size: r.size, blue: r.blue, red: r.red },
                Cmd::Doctrine(d) => Control::Doctrine { side: faction(d.side).ok_or_else(|| bad("缺少阵营"))?, doctrine: d.doctrine },
            };
            ClientMsg::Control { cmd }
        }
        Msg::Lobby(l) => ClientMsg::Lobby { name: l.name },
        Msg::CreateRoom(c) => ClientMsg::CreateRoom { room: c.room, size: c.size, tick_ms: c.tick_ms, blue: c.blue, red: c.red },
        Msg::SetSeat(s) => ClientMsg::SetSeat { room: s.room, key: s.key, side: faction(s.side).ok_or_else(|| bad("缺少阵营"))?, ai: s.ai },
        Msg::StartRoom(s) => ClientMsg::StartRoom { room: s.room, key: s.key, tick_ms: s.tick_ms },
        Msg::CloseRoom(c) => ClientMsg::CloseRoom { room: c.room, key: c.key },
        Msg::ConfigRoom(c) => ClientMsg::ConfigRoom { room: c.room, key: c.key, size: c.size },
    })
}

// ---------------------------------------------------------------- 服务器消息（局面与画面为增量）

/// 单位编号表：每个单位 ID 在本连接内分到一个固定的 handle。
#[derive(Default)]
struct Handles {
    ids: HashMap<String, u32>,
}

impl Handles {
    fn get(&mut self, id: &str) -> u32 {
        let n = self.ids.len() as u32;
        *self.ids.entry(id.to_string()).or_insert(n)
    }
}

#[derive(Default)]
struct FrameEnc {
    handles: Handles,
    units: HashMap<u32, WatchUnit>,
    strings: Option<[String; 7]>,
    terrain: Option<std::sync::Arc<Terrain>>,
    tiles: Vec<u8>,
    trench: Vec<u64>,
    logs: Vec<String>,
}

/// 服务器侧编码器（每条连接一个）。
#[derive(Default)]
pub struct ServerEncoder {
    obs_handles: Handles,
    obs_units: HashMap<u32, UnitView>,
    obs_trench: Vec<u64>,
    frame: FrameEnc,
}

/// 工事增量：`now` 里与上次发过的不同、且不是 TRENCH_UNKNOWN 的格子。
fn trench_delta(prev: &mut Vec<u64>, now: &[u64]) -> Vec<u64> {
    if prev.len() != now.len() {
        *prev = vec![0; now.len()];
    }
    let mut out = Vec::new();
    for (i, &c) in now.iter().enumerate() {
        if c != TRENCH_UNKNOWN && c != prev[i] {
            out.push(((i as u64) << 48) | c);
            prev[i] = c;
        }
    }
    out
}

/// 把工事增量合并进记忆。
fn trench_apply(state: &mut Vec<u64>, n: usize, delta: &[u64]) {
    if state.len() != n {
        *state = vec![0; n];
    }
    for &v in delta {
        let i = (v >> 48) as usize;
        if i < n {
            state[i] = v & 0xFFFF_FFFF_FFFF;
        }
    }
}

fn f32_ne(a: f64, b: f64) -> bool {
    (a as f32) != (b as f32)
}

impl ServerEncoder {
    pub fn new() -> ServerEncoder {
        ServerEncoder::default()
    }

    /// 编码一条消息（带长度前缀）。局面与画面相对本编码器上次发出的内容做增量。
    pub fn encode(&mut self, m: &ServerMsg) -> Vec<u8> {
        use pb::server_msg::Msg;
        let msg = match m {
            ServerMsg::Welcome { protocol, side: s, opponent, cols, rows, units_per_side, rules, heights, ground, campaign } => Msg::Welcome(pb::Welcome {
                heights: heights.clone(),
                ground: ground.clone(),
                campaign: campaign.clone(),
                protocol: *protocol,
                side: side(*s),
                opponent: opponent.clone(),
                cols: *cols,
                rows: *rows,
                units_per_side: *units_per_side,
                rules: Some(pb::Rules {
                    hex_move_cost: rules.hex_move_cost,
                    infantry: Some(template(&rules.infantry)),
                    artillery: Some(template(&rules.artillery)),
                    cavalry: rules.cavalry.as_ref().map(template),
                    transport: rules.transport.as_ref().map(template),
                    max_ticks: rules.max_ticks,
                    tick_ms: rules.tick_ms,
                    vision_range: rules.vision_range,
                    night_vision_range: rules.night_vision_range,
                    night_start_hour: rules.night_start_hour,
                    night_end_hour: rules.night_end_hour,
                    spotted_fire_factor: rules.spotted_fire_factor,
                    climb_cost: rules.climb_cost,
                    cliff_steps: rules.cliff_steps,
                    uphill_penalty: rules.uphill_penalty,
                    uphill_penalty_max: rules.uphill_penalty_max,
                    hq_blue: Some(hex(rules.hq_blue)),
                    hq_red: Some(hex(rules.hq_red)),
                    entrench_levels: rules.entrench_levels.clone(),
                    entrench_max: rules.entrench_max,
                    entrench_reduction: rules.entrench_reduction,
                    entrench_reduction_fire: rules.entrench_reduction_fire,
                    entrench_reduction_art: rules.entrench_reduction_art,
                    bombard_dig_loss: rules.bombard_dig_loss,
                }),
            }),
            ServerMsg::Observe(o) => Msg::Observe(self.observe(o)),
            ServerMsg::End { tick, winner, reason } => Msg::End(pb::End { tick: *tick, winner: side_opt(*winner), reason: reason.clone() }),
            ServerMsg::Frame(f) => Msg::Frame(self.frame(f)),
            ServerMsg::Rooms { rooms, finished } => Msg::Rooms(pb::Rooms { rooms: rooms.iter().map(room).collect(), finished: finished.iter().map(room).collect() }),
            ServerMsg::RoomCreated { room, key } => Msg::RoomCreated(pb::RoomCreated { room: room.clone(), key: key.clone() }),
            ServerMsg::LobbyError { reason } => Msg::LobbyError(pb::LobbyError { reason: reason.clone() }),
            ServerMsg::WatchRole { room, owner, side: s } => Msg::WatchRole(pb::WatchRole { room: room.clone(), owner: *owner, side: side_opt(*s) }),
        };
        framed(&pb::ServerMsg { msg: Some(msg) })
    }

    /// 编码一份局面（增量）。
    pub fn encode_observe(&mut self, o: &Observation) -> Vec<u8> {
        let m = pb::server_msg::Msg::Observe(self.observe(o));
        framed(&pb::ServerMsg { msg: Some(m) })
    }

    /// 编码一份观战画面（增量）。
    pub fn encode_frame(&mut self, f: &WatchFrame) -> Vec<u8> {
        let m = pb::server_msg::Msg::Frame(self.frame(f));
        framed(&pb::ServerMsg { msg: Some(m) })
    }

    fn observe(&mut self, o: &Observation) -> pb::Observe {
        let mut deltas = Vec::new();
        let mut now: HashMap<u32, UnitView> = HashMap::with_capacity(o.units.len());
        for u in &o.units {
            let h = self.obs_handles.get(&u.id);
            let mut d = pb::UnitDelta { handle: h, ..Default::default() };
            match self.obs_units.get(&h) {
                None => {
                    d.id = Some(u.id.clone());
                    d.faction = Some(side(u.faction));
                    d.kind = Some(kind(u.kind));
                    d.pos = Some(hex(u.pos));
                    d.strength = Some(u.strength as f32);
                    if !u.path.is_empty() {
                        d.path = Some(hexes(&u.path));
                    }
                    d.bombard_target = u.bombard_target.map(hex);
                    if u.move_progress != 0 {
                        d.move_progress = Some(u.move_progress);
                    }
                    if u.entrench != 0 {
                        d.entrench = Some(u.entrench);
                    }
                    if u.deployed {
                        d.deployed = Some(true);
                    }
                    if f32_ne(org_max(u.kind), u.org) {
                        d.org = Some(u.org as f32);
                    }
                    if u.routing {
                        d.routing = Some(true);
                    }
                    match u.supply {
                        None => d.supply = Some(-1.0),
                        Some(v) if f32_ne(tpl(u.kind).max_supply, v) => d.supply = Some(v as f32),
                        _ => {}
                    }
                    deltas.push(d);
                }
                Some(p) => {
                    let mut changed = false;
                    if p.pos != u.pos {
                        d.pos = Some(hex(u.pos));
                        changed = true;
                    }
                    if f32_ne(p.strength, u.strength) {
                        d.strength = Some(u.strength as f32);
                        changed = true;
                    }
                    if p.path != u.path {
                        // 只是沿原路线走了几步：发“去掉开头几格”，不重发整条路线
                        let k = p.path.len().saturating_sub(u.path.len());
                        if k > 0 && p.path[k..] == u.path[..] {
                            d.path_pop = k as u32;
                        } else {
                            d.path = Some(hexes(&u.path));
                        }
                        changed = true;
                    }
                    if p.bombard_target != u.bombard_target {
                        match u.bombard_target {
                            Some(b) => d.bombard_target = Some(hex(b)),
                            None => d.clear_bombard = true,
                        }
                        changed = true;
                    }
                    if p.move_progress != u.move_progress {
                        d.move_progress = Some(u.move_progress);
                        changed = true;
                    }
                    if p.entrench != u.entrench {
                        d.entrench = Some(u.entrench);
                        changed = true;
                    }
                    if p.deployed != u.deployed {
                        d.deployed = Some(u.deployed);
                        changed = true;
                    }
                    if f32_ne(p.org, u.org) {
                        d.org = Some(u.org as f32);
                        changed = true;
                    }
                    if p.routing != u.routing {
                        d.routing = Some(u.routing);
                        changed = true;
                    }
                    if p.supply.map(|v| v as f32) != u.supply.map(|v| v as f32) {
                        d.supply = Some(u.supply.map(|v| v as f32).unwrap_or(-1.0));
                        changed = true;
                    }
                    if changed {
                        deltas.push(d);
                    }
                }
            }
            now.insert(h, u.clone());
        }
        let mut removed: Vec<u32> = self.obs_units.keys().filter(|h| !now.contains_key(h)).copied().collect();
        removed.sort_unstable();
        self.obs_units = now;
        let trench = trench_delta(&mut self.obs_trench, &o.trench);
        pb::Observe { tick: o.tick, you: side(o.you), units: deltas, removed, events: o.events.iter().map(event).collect(), rejected: o.rejected.clone(), trench, vision_range: crate::engine::vision_range(o.tick) }
    }

    fn frame(&mut self, f: &WatchFrame) -> pb::Frame {
        let st = &mut self.frame;
        let first = st.strings.is_none();
        // 很少变的文字：变了才发
        let strings = [f.title.clone(), f.blue_name.clone(), f.red_name.clone(), f.blue_doctrine.clone(), f.red_doctrine.clone(), f.win_reason.clone(), f.error.clone().unwrap_or_default()];
        let old = st.strings.clone().unwrap_or_default();
        let pick = |k: usize| (first || old[k] != strings[k]).then(|| strings[k].clone());
        let mut out = pb::Frame {
            tick: f.tick,
            cols: f.cols,
            rows: f.rows,
            per_side: f.per_side,
            title: pick(0),
            blue_name: pick(1),
            red_name: pick(2),
            blue_doctrine: pick(3),
            red_doctrine: pick(4),
            paused: f.paused,
            tick_ms: f.tick_ms,
            winner: side_opt(f.winner),
            win_reason: pick(5),
            blue_lost: f.blue_lost,
            red_destroyed: f.red_destroyed,
            events: f.events.iter().map(event).collect(),
            engine_ms: f.engine_ms,
            ai: f.ai.iter().map(|c| pb::AiClock { last_ms: c.last_ms, avg_ms: c.avg_ms, max_ms: c.max_ms, lag: c.lag, reported: c.reported }).collect(),
            error: pick(6),
            hq_blue: Some(hex(f.hq_blue)),
            hq_red: Some(hex(f.hq_red)),
            vision_range: f.vision_range,
            ..Default::default()
        };
        st.strings = Some(strings);
        if let Some(t) = &f.terrain {
            if !st.terrain.as_ref().is_some_and(|old| std::sync::Arc::ptr_eq(old, t)) {
                if st.terrain.is_some() || !t.is_flat() {
                    out.heights = Some(t.heights().to_vec());
                    out.ground = t.ground_map().to_vec();
                    out.campaign = t.campaign_id().to_string();
                }
                st.terrain = Some(t.clone());
            }
        }
        // 单位
        let mut now: HashMap<u32, WatchUnit> = HashMap::with_capacity(f.units.len());
        for u in &f.units {
            let h = st.handles.get(&u.id);
            let mut d = pb::WatchUnitDelta { handle: h, ..Default::default() };
            match st.units.get(&h) {
                None => {
                    d.id = Some(u.id.clone());
                    d.name = Some(u.name.clone());
                    d.faction = Some(side(u.faction));
                    d.kind = Some(kind(u.kind));
                    d.pos = Some(hex(u.pos));
                    d.strength = Some(u.strength as f32);
                    d.next = u.next.map(hex);
                    if u.path_len != 0 {
                        d.path_len = Some(u.path_len as u32);
                    }
                    d.bombard_target = u.bombard_target.map(hex);
                    if u.move_progress != 0 {
                        d.move_progress = Some(u.move_progress);
                    }
                    if u.entrench != 0 {
                        d.entrench = Some(u.entrench);
                    }
                    if u.deployed {
                        d.deployed = Some(true);
                    }
                    if f32_ne(org_max(u.kind), u.org) {
                        d.org = Some(u.org as f32);
                    }
                    if u.routing {
                        d.routing = Some(true);
                    }
                    if f32_ne(tpl(u.kind).max_supply, u.supply) {
                        d.supply = Some(u.supply as f32);
                    }
                    out.units.push(d);
                }
                Some(p) => {
                    let mut changed = false;
                    if p.pos != u.pos {
                        d.pos = Some(hex(u.pos));
                        changed = true;
                    }
                    if f32_ne(p.strength, u.strength) {
                        d.strength = Some(u.strength as f32);
                        changed = true;
                    }
                    if p.next != u.next {
                        match u.next {
                            Some(n) => d.next = Some(hex(n)),
                            None => d.clear_next = true,
                        }
                        changed = true;
                    }
                    if p.path_len != u.path_len {
                        d.path_len = Some(u.path_len as u32);
                        changed = true;
                    }
                    if p.bombard_target != u.bombard_target {
                        match u.bombard_target {
                            Some(b) => d.bombard_target = Some(hex(b)),
                            None => d.clear_bombard = true,
                        }
                        changed = true;
                    }
                    if p.move_progress != u.move_progress {
                        d.move_progress = Some(u.move_progress);
                        changed = true;
                    }
                    if p.entrench != u.entrench {
                        d.entrench = Some(u.entrench);
                        changed = true;
                    }
                    if p.deployed != u.deployed {
                        d.deployed = Some(u.deployed);
                        changed = true;
                    }
                    if f32_ne(p.org, u.org) {
                        d.org = Some(u.org as f32);
                        changed = true;
                    }
                    if p.routing != u.routing {
                        d.routing = Some(u.routing);
                        changed = true;
                    }
                    if f32_ne(p.supply, u.supply) {
                        d.supply = Some(u.supply as f32);
                        changed = true;
                    }
                    if p.name != u.name {
                        d.name = Some(u.name.clone());
                        changed = true;
                    }
                    if changed {
                        out.units.push(d);
                    }
                }
            }
            now.insert(h, u.clone());
        }
        out.removed = st.units.keys().filter(|h| !now.contains_key(h)).copied().collect();
        out.removed.sort_unstable();
        st.units = now;
        // 地图归属：第一帧发位图，之后只发翻转的格子
        let tiles = f.tile_ctrl.as_bytes();
        if st.tiles.len() != tiles.len() {
            let mut bits = vec![0u8; tiles.len().div_ceil(8)];
            for (i, &c) in tiles.iter().enumerate() {
                if c == b'r' {
                    bits[i / 8] |= 1 << (i % 8);
                }
            }
            out.tile_ctrl = bits;
        } else {
            out.tile_flips = tiles.iter().zip(&st.tiles).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i as u32).collect();
        }
        st.tiles = tiles.to_vec();
        out.trench = trench_delta(&mut st.trench, &f.tile_trench);
        // 战报：只发新增的（最新的在前）
        let fresh = match st.logs.first() {
            None => f.logs.len(),
            Some(top) => f.logs.iter().position(|l| l == top).unwrap_or(f.logs.len()),
        };
        out.new_logs = f.logs[..fresh].to_vec();
        st.logs = f.logs.clone();
        out
    }
}

/// 客户端侧解码器（每条连接一个）：把增量合并成完整的局面 / 画面。
/// 可以 clone：复盘拖动进度时从最近的存档点接着解码。
#[derive(Default, Clone)]
pub struct ServerDecoder {
    obs_ids: HashMap<u32, String>,
    obs_units: BTreeMap<u32, UnitView>,
    obs_trench: Vec<u64>,
    /// 地图格子数（Welcome 里给出）
    obs_n: usize,
    frame_ids: HashMap<u32, String>,
    frame_units: BTreeMap<u32, WatchUnit>,
    frame: WatchFrame,
}

impl ServerDecoder {
    pub fn new() -> ServerDecoder {
        ServerDecoder::default()
    }

    pub fn decode(&mut self, body: &[u8]) -> io::Result<ServerMsg> {
        use pb::server_msg::Msg;
        let m = pb::ServerMsg::decode(body).map_err(|e| bad(format!("无法解析的消息：{e}")))?;
        Ok(match m.msg.ok_or_else(|| bad("空消息"))? {
            Msg::Welcome(w) => {
                self.obs_n = (w.cols * w.rows).max(0) as usize;
                let r = w.rules.unwrap_or_default();
                ServerMsg::Welcome {
                    protocol: w.protocol,
                    side: faction(w.side).ok_or_else(|| bad("welcome 缺少阵营"))?,
                    opponent: w.opponent,
                    cols: w.cols,
                    rows: w.rows,
                    units_per_side: w.units_per_side,
                    heights: w.heights,
                    ground: w.ground,
                    campaign: w.campaign,
                    rules: Rules {
                        hex_move_cost: r.hex_move_cost,
                        infantry: template_view(&r.infantry),
                        artillery: template_view(&r.artillery),
                        cavalry: r.cavalry.as_ref().map(|_| template_view(&r.cavalry)),
                        transport: r.transport.as_ref().map(|_| template_view(&r.transport)),
                        max_ticks: r.max_ticks,
                        tick_ms: r.tick_ms,
                        vision_range: r.vision_range,
                        night_vision_range: r.night_vision_range,
                        night_start_hour: r.night_start_hour,
                        night_end_hour: r.night_end_hour,
                        spotted_fire_factor: r.spotted_fire_factor,
                        climb_cost: r.climb_cost,
                        cliff_steps: r.cliff_steps,
                        uphill_penalty: r.uphill_penalty,
                        uphill_penalty_max: r.uphill_penalty_max,
                        hq_blue: axial_or(&r.hq_blue),
                        hq_red: axial_or(&r.hq_red),
                        entrench_levels: r.entrench_levels,
                        entrench_max: r.entrench_max,
                        entrench_reduction: r.entrench_reduction,
                        entrench_reduction_fire: r.entrench_reduction_fire,
                        entrench_reduction_art: r.entrench_reduction_art,
                        bombard_dig_loss: r.bombard_dig_loss,
                    },
                }
            }
            Msg::Observe(o) => ServerMsg::Observe(self.observe(o)?),
            Msg::End(e) => ServerMsg::End { tick: e.tick, winner: faction(e.winner), reason: e.reason },
            Msg::Frame(f) => ServerMsg::Frame(self.frame(f)?),
            Msg::Rooms(r) => ServerMsg::Rooms { rooms: r.rooms.into_iter().map(room_info).collect(), finished: r.finished.into_iter().map(room_info).collect() },
            Msg::RoomCreated(r) => ServerMsg::RoomCreated { room: r.room, key: r.key },
            Msg::LobbyError(e) => ServerMsg::LobbyError { reason: e.reason },
            Msg::WatchRole(w) => ServerMsg::WatchRole { room: w.room, owner: w.owner, side: faction(w.side) },
        })
    }

    fn observe(&mut self, o: pb::Observe) -> io::Result<Observation> {
        let n = self.obs_n.max(self.obs_trench.len()).max(o.trench.iter().map(|&v| (v >> 48) as usize + 1).max().unwrap_or(0));
        trench_apply(&mut self.obs_trench, n, &o.trench);
        for h in &o.removed {
            self.obs_units.remove(h);
        }
        for d in o.units {
            if let Some(id) = &d.id {
                self.obs_ids.insert(d.handle, id.clone());
            }
            let u = match self.obs_units.get_mut(&d.handle) {
                Some(u) => u,
                None => {
                    let id = self.obs_ids.get(&d.handle).cloned().ok_or_else(|| bad(format!("未知单位编号 {}", d.handle)))?;
                    self.obs_units.entry(d.handle).or_insert(UnitView { id, faction: Faction::Blue, kind: UnitKind::Infantry, pos: Axial::default(), strength: 0.0, path: Vec::new(), bombard_target: None, move_progress: 0, entrench: 0, deployed: false, org: f64::NAN, routing: false, supply: Some(f64::NAN) })
                }
            };
            if let Some(f) = d.faction.and_then(faction) {
                u.faction = f;
            }
            if let Some(k) = d.kind {
                u.kind = unit_kind(k);
            }
            // 首次下发不带 org = 满组织度（满值看兵种，所以等兵种定了再填）
            if u.org.is_nan() {
                u.org = org_max(u.kind);
            }
            if u.supply.is_some_and(|v| v.is_nan()) {
                u.supply = Some(tpl(u.kind).max_supply);
            }
            if let Some(p) = &d.pos {
                u.pos = axial(p);
            }
            if let Some(s) = d.strength {
                u.strength = s as f64;
            }
            if let Some(p) = &d.path {
                u.path = axials(p);
            } else if d.path_pop > 0 {
                let k = (d.path_pop as usize).min(u.path.len());
                u.path.drain(..k);
            }
            if let Some(b) = &d.bombard_target {
                u.bombard_target = Some(axial(b));
            }
            if d.clear_bombard {
                u.bombard_target = None;
            }
            if let Some(m) = d.move_progress {
                u.move_progress = m;
            }
            if let Some(e) = d.entrench {
                u.entrench = e;
            }
            if let Some(dp) = d.deployed {
                u.deployed = dp;
            }
            if let Some(o) = d.org {
                u.org = o as f64;
            }
            if let Some(r) = d.routing {
                u.routing = r;
            }
            if let Some(v) = d.supply {
                u.supply = if v < 0.0 { None } else { Some(v as f64) };
            }
        }
        Ok(Observation {
            tick: o.tick,
            you: faction(o.you).unwrap_or(Faction::Blue),
            units: self.obs_units.values().cloned().collect(),
            events: o.events.iter().map(event_view).collect(),
            rejected: o.rejected,
            trench: self.obs_trench.clone(),
        })
    }

    fn frame(&mut self, f: pb::Frame) -> io::Result<WatchFrame> {
        for h in &f.removed {
            self.frame_units.remove(h);
        }
        for d in f.units {
            if let Some(id) = &d.id {
                self.frame_ids.insert(d.handle, id.clone());
            }
            let u = match self.frame_units.get_mut(&d.handle) {
                Some(u) => u,
                None => {
                    let id = self.frame_ids.get(&d.handle).cloned().ok_or_else(|| bad(format!("未知单位编号 {}", d.handle)))?;
                    self.frame_units.entry(d.handle).or_insert(WatchUnit { id, name: String::new(), faction: Faction::Blue, kind: UnitKind::Infantry, pos: Axial::default(), strength: 0.0, next: None, path_len: 0, bombard_target: None, move_progress: 0, entrench: 0, deployed: false, org: f64::NAN, routing: false, supply: f64::NAN })
                }
            };
            if let Some(n) = d.name {
                u.name = n;
            }
            if let Some(x) = d.faction.and_then(faction) {
                u.faction = x;
            }
            if let Some(k) = d.kind {
                u.kind = unit_kind(k);
            }
            // 首次下发不带 org = 满组织度（满值看兵种，所以等兵种定了再填）
            if u.org.is_nan() {
                u.org = org_max(u.kind);
            }
            if u.supply.is_nan() {
                u.supply = tpl(u.kind).max_supply;
            }
            if let Some(p) = &d.pos {
                u.pos = axial(p);
            }
            if let Some(s) = d.strength {
                u.strength = s as f64;
            }
            if let Some(n) = &d.next {
                u.next = Some(axial(n));
            }
            if d.clear_next {
                u.next = None;
            }
            if let Some(l) = d.path_len {
                u.path_len = l as usize;
            }
            if let Some(b) = &d.bombard_target {
                u.bombard_target = Some(axial(b));
            }
            if d.clear_bombard {
                u.bombard_target = None;
            }
            if let Some(m) = d.move_progress {
                u.move_progress = m;
            }
            if let Some(e) = d.entrench {
                u.entrench = e;
            }
            if let Some(dp) = d.deployed {
                u.deployed = dp;
            }
            if let Some(o) = d.org {
                u.org = o as f64;
            }
            if let Some(r) = d.routing {
                u.routing = r;
            }
            if let Some(v) = d.supply {
                u.supply = v as f64;
            }
        }
        let w = &mut self.frame;
        w.tick = f.tick;
        w.cols = f.cols;
        w.rows = f.rows;
        w.per_side = f.per_side;
        if let Some(s) = f.title {
            w.title = s;
        }
        if let Some(s) = f.blue_name {
            w.blue_name = s;
        }
        if let Some(s) = f.red_name {
            w.red_name = s;
        }
        if let Some(s) = f.blue_doctrine {
            w.blue_doctrine = s;
        }
        if let Some(s) = f.red_doctrine {
            w.red_doctrine = s;
        }
        if let Some(s) = f.win_reason {
            w.win_reason = s;
        }
        if let Some(s) = f.error {
            w.error = (!s.is_empty()).then_some(s);
        }
        w.paused = f.paused;
        w.tick_ms = f.tick_ms;
        w.winner = faction(f.winner);
        w.blue_lost = f.blue_lost;
        w.red_destroyed = f.red_destroyed;
        w.engine_ms = f.engine_ms;
        for (k, c) in f.ai.iter().take(2).enumerate() {
            w.ai[k] = AiClock { last_ms: c.last_ms, avg_ms: c.avg_ms, max_ms: c.max_ms, lag: c.lag, reported: c.reported };
        }
        w.hq_blue = axial_or(&f.hq_blue);
        w.hq_red = axial_or(&f.hq_red);
        w.vision_range = f.vision_range;
        if let Some(h) = f.heights {
            w.terrain = Some(Terrain::build(f.cols, f.rows, h, f.ground, crate::campaign::by_id(&f.campaign)));
        }
        w.units = self.frame_units.values().cloned().collect();
        w.events = f.events.iter().map(event_view).collect();
        // 地图归属
        let n = (f.cols * f.rows).max(0) as usize;
        if !f.tile_ctrl.is_empty() {
            w.tile_ctrl = (0..n).map(|i| if f.tile_ctrl.get(i / 8).is_some_and(|b| b >> (i % 8) & 1 == 1) { 'r' } else { 'b' }).collect();
        } else if !f.tile_flips.is_empty() {
            let mut t = w.tile_ctrl.clone().into_bytes();
            for &i in &f.tile_flips {
                if let Some(c) = t.get_mut(i as usize) {
                    *c = if *c == b'r' { b'b' } else { b'r' };
                }
            }
            w.tile_ctrl = String::from_utf8(t).unwrap_or_default();
        }
        trench_apply(&mut w.tile_trench, n, &f.trench);
        // 战报：新增的放在最前，最多留 40 条
        if !f.new_logs.is_empty() {
            let mut logs = f.new_logs;
            logs.extend(std::mem::take(&mut w.logs));
            logs.truncate(40);
            w.logs = logs;
        }
        Ok(w.clone())
    }
}

/// 客户端阻塞读：逐条读出服务器消息（增量已合并成完整局面 / 画面）。对方关闭连接返回 Ok(None)。
pub struct ServerReader<R: io::Read> {
    inner: R,
    buf: Vec<u8>,
    dec: ServerDecoder,
}

impl<R: io::Read> ServerReader<R> {
    pub fn new(inner: R) -> ServerReader<R> {
        ServerReader { inner, buf: Vec::new(), dec: ServerDecoder::new() }
    }

    pub fn next(&mut self) -> io::Result<Option<ServerMsg>> {
        Ok(self.next_raw()?.map(|(_, m)| m))
    }

    /// 同 `next`，另外返回这条消息的原始字节（不含长度前缀），录复盘用。
    pub fn next_raw(&mut self) -> io::Result<Option<(Vec<u8>, ServerMsg)>> {
        let mut chunk = [0u8; 65536];
        loop {
            if let Some(f) = take_frame(&mut self.buf)? {
                let m = self.dec.decode(&f)?;
                return Ok(Some((f, m)));
            }
            let n = self.inner.read(&mut chunk)?;
            if n == 0 {
                return Ok(None);
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }
}
