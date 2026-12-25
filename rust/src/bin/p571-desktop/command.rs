//! 亲手指挥（钢铁雄心式）：客户端以玩家身份坐进对战服务器房间的一个座位，用鼠标指挥本方部队。
//!
//! - 左键点选 / 拖框选己方部队，Shift 加选，Ctrl(⌘)+A 全选，Esc 取消；
//! - 右键空地：选中的部队开过去，自动铺开到目标周围不同的格子（不挤一格，避免堆叠惩罚）；
//! - 右键敌军：步兵冲上去打（引擎寻路到相邻格发起近战），炮兵在射程内直接炮击、射程外先开过去；
//! - H：原地固守。
//!
//! 画面用观战连接（服务器按本方视野过滤的画面），命令走另一条指挥官连接（与 AI 程序用的协议完全一样）。

use super::*;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// 坐在座位上的指挥官连接。
pub struct CommandSeat {
    pub side: Faction,
    pub room: String,
    writer: TcpStream,
    /// 最新收到的局面回合号（命令里要带上）
    tick: Arc<AtomicI32>,
    /// 服务器说明被拒的命令（最新的在后）
    pub rejected: Arc<Mutex<VecDeque<String>>>,
    /// 连接已经结束（对局结束或断开）及原因
    pub ended: Arc<Mutex<Option<String>>>,
    pub welcomed: Arc<AtomicBool>,
}

impl CommandSeat {
    pub fn connect(addr: &str, name: &str, room: &str, side: Faction) -> io::Result<CommandSeat> {
        use std::net::ToSocketAddrs;
        let sock = addr.to_socket_addrs()?.next().ok_or_else(|| io::Error::other(format!("解析不了地址 {addr}")))?;
        let stream = TcpStream::connect_timeout(&sock, std::time::Duration::from_secs(5))?;
        stream.set_nodelay(true)?;
        let mut writer = stream.try_clone()?;
        writer.write_all(&project571_rs::wire::encode_client(&ClientMsg::Hello { name: name.to_string(), side: Some(side), room: Some(room.to_string()), vs: None, size: None }))?;
        let tick = Arc::new(AtomicI32::new(0));
        let rejected = Arc::new(Mutex::new(VecDeque::new()));
        let ended = Arc::new(Mutex::new(None));
        let welcomed = Arc::new(AtomicBool::new(false));
        let (t, rj, en, wl) = (tick.clone(), rejected.clone(), ended.clone(), welcomed.clone());
        std::thread::spawn(move || {
            let mut reader = project571_rs::wire::ServerReader::new(BufReader::new(stream));
            let reason = loop {
                match reader.next() {
                    Ok(Some(ServerMsg::Welcome { .. })) => wl.store(true, Ordering::Relaxed),
                    Ok(Some(ServerMsg::Observe(o))) => {
                        t.store(o.tick, Ordering::Relaxed);
                        if !o.rejected.is_empty() {
                            let mut q = rj.lock().unwrap();
                            for r in o.rejected {
                                q.push_back(format!("[{}] {r}", battle_clock(o.tick)));
                            }
                            while q.len() > 8 {
                                q.pop_front();
                            }
                        }
                    }
                    Ok(Some(ServerMsg::End { reason, .. })) => break reason,
                    Ok(Some(_)) => {}
                    Ok(None) => break "与服务器的指挥连接断开了".to_string(),
                    Err(e) => break format!("指挥连接出错：{e}"),
                }
            };
            *en.lock().unwrap() = Some(reason);
        });
        Ok(CommandSeat { side, room: room.to_string(), writer, tick, rejected, ended, welcomed })
    }

    pub fn send(&mut self, orders: Vec<Order>) {
        if orders.is_empty() {
            return;
        }
        let tick = self.tick.load(Ordering::Relaxed);
        let _ = self.writer.write_all(&project571_rs::wire::encode_client(&ClientMsg::Orders { tick, orders }));
    }

    pub fn is_over(&self) -> bool {
        self.ended.lock().unwrap().is_some()
    }
}

impl Drop for CommandSeat {
    fn drop(&mut self) {
        let _ = self.writer.shutdown(std::net::Shutdown::Both);
    }
}

/// 指挥状态（选中的部队、下过的目的地、框选）。
#[derive(Default)]
pub struct Command {
    pub seat: Option<CommandSeat>,
    pub picked: HashSet<String>,
    /// 下过命令的部队要去的地方（画连线用）
    pub dest: HashMap<String, Axial>,
    /// 框选：按下的屏幕位置
    pub box_start: Option<Pos2>,
}

impl Command {
    pub fn side(&self) -> Option<Faction> {
        self.seat.as_ref().map(|s| s.side)
    }

    /// 能不能下命令（坐在座位上，对局在进行）。
    pub fn active(&self) -> bool {
        self.seat.as_ref().is_some_and(|s| s.welcomed.load(Ordering::Relaxed) && !s.is_over())
    }

    /// 点选：某格上的己方部队（shift 加选）。
    pub fn pick_hex(&mut self, w: &WatchFrame, a: Axial, add: bool) {
        let Some(side) = self.side() else { return };
        if !add {
            self.picked.clear();
        }
        for u in w.units.iter().filter(|u| u.faction == side && u.pos == a) {
            self.picked.insert(u.id.clone());
        }
    }

    pub fn pick_all(&mut self, w: &WatchFrame) {
        let Some(side) = self.side() else { return };
        self.picked = w.units.iter().filter(|u| u.faction == side).map(|u| u.id.clone()).collect();
    }

    /// 去掉已经阵亡的；到了目的地的不再画连线。
    pub fn prune(&mut self, w: &WatchFrame) {
        let alive: HashMap<&str, Axial> = w.units.iter().map(|u| (u.id.as_str(), u.pos)).collect();
        self.picked.retain(|id| alive.contains_key(id.as_str()));
        self.dest.retain(|id, d| alive.get(id.as_str()).is_some_and(|p| p != d));
    }

    /// 右键：对目标格下命令。
    pub fn order_to(&mut self, w: &WatchFrame, target: Axial) {
        let Some(side) = self.side() else { return };
        let mut mine: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side && self.picked.contains(&u.id)).collect();
        if mine.is_empty() {
            return;
        }
        let enemy_here = w.units.iter().any(|u| u.faction != side && u.pos == target);
        let mut orders = Vec::new();
        if enemy_here {
            // 攻击：引擎会让炮兵在射程内直接炮击、步兵走到相邻格发起近战
            for u in &mine {
                orders.push(Order { unit: u.id.clone(), move_to: Some(target), ..Default::default() });
                self.dest.insert(u.id.clone(), target);
            }
        } else {
            // 开进：目标周围一圈圈铺开，每格一个连（3 个排）；离目标近的格子先分给离得近的排
            let inside = |a: Axial| {
                let (c, r) = axial_to_offset(a);
                c >= 0 && r >= 0 && c < w.cols && r < w.rows
            };
            let enemy: HashSet<Axial> = w.units.iter().filter(|u| u.faction != side).map(|u| u.pos).collect();
            let mut cells: Vec<Axial> = Vec::new();
            let mut radius = 0;
            let per_cell = project571_rs::engine::PLATOONS_PER_COMPANY as usize;
            let need = mine.len().div_ceil(per_cell);
            while cells.len() < need && radius < 30 {
                for dq in -radius..=radius {
                    for dr in -radius..=radius {
                        let a = Axial { q: target.q + dq, r: target.r + dr };
                        if hex_distance(a, target) == radius && inside(a) && !enemy.contains(&a) {
                            cells.push(a);
                        }
                    }
                }
                radius += 1;
            }
            cells.sort_by_key(|&a| (hex_distance(a, target), a.q, a.r));
            cells.truncate(need);
            let mut slots: Vec<Axial> = cells.iter().flat_map(|&c| std::iter::repeat_n(c, per_cell)).collect();
            slots.truncate(mine.len());
            // 外圈的格子先挑最近的排，减少交叉
            mine.sort_by_key(|u| (hex_distance(u.pos, target), u.id.clone()));
            let mut free: Vec<&WatchUnit> = mine.clone();
            for &cell in slots.iter().rev() {
                let Some(k) = (0..free.len()).min_by_key(|&k| (hex_distance(free[k].pos, cell), k)) else { break };
                let u = free.remove(k);
                orders.push(Order { unit: u.id.clone(), move_to: Some(cell), ..Default::default() });
                self.dest.insert(u.id.clone(), cell);
            }
        }
        if let Some(seat) = self.seat.as_mut() {
            seat.send(orders);
        }
    }

    pub fn hold(&mut self) {
        let orders: Vec<Order> = self.picked.iter().map(|id| Order { unit: id.clone(), hold: true, ..Default::default() }).collect();
        for id in &self.picked {
            self.dest.remove(id);
        }
        if let Some(seat) = self.seat.as_mut() {
            seat.send(orders);
        }
    }
}
