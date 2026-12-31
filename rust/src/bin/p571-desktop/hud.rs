//! 亲手指挥时的界面（全面战争式）：左下角编队栏 + 阵型按钮，右边只放时间和指挥链（各队在干什么）。

use super::command::{status_color, unit_status, ArtPriority, Formation, InfPriority, Stance, GROUPS, STATUS_ORDER};
use super::*;

/// 一批部队的锁敌档位：都一样就是那一档，不一样是 None（混合）。
fn common<T: PartialEq + Copy>(mut it: impl Iterator<Item = T>) -> Option<T> {
    let first = it.next()?;
    it.all(|x| x == first).then_some(first)
}

fn stance_label(st: Option<Stance>) -> String {
    match st {
        Some(s) => format!("锁敌：{}", s.name()),
        None => "锁敌：混合".to_string(),
    }
}

/// 一批部队的统计：步兵数、炮兵数、兵力占满编的比例、各状态的连数。
struct Tally {
    inf: usize,
    art: usize,
    ratio: f64,
    status: [usize; 5],
}

fn tally<'a>(units: impl Iterator<Item = &'a WatchUnit>, foes: &HashSet<Axial>) -> Tally {
    let (mut inf, mut art, mut s, mut m) = (0, 0, 0.0, 0.0);
    let mut status = [0usize; 5];
    for u in units {
        match u.kind {
            UnitKind::Artillery => art += 1,
            UnitKind::Transport => {}
            _ => inf += 1,
        }
        s += u.strength;
        m += tpl(u.kind).max_strength;
        let st = unit_status(u, foes);
        if let Some(k) = STATUS_ORDER.iter().position(|x| *x == st) {
            status[k] += 1;
        }
    }
    Tally { inf, art, ratio: if m > 0.0 { s / m } else { 0.0 }, status }
}

/// "交战3 · 行军5" 这样的状态串（按显示顺序，只列有的）。
fn status_line(ui: &mut egui::Ui, st: &[usize; 5], size: f32) {
    for (k, n) in st.iter().enumerate() {
        if *n > 0 {
            ui.label(egui::RichText::new(format!("{}{n}", STATUS_ORDER[k])).size(size).color(status_color(STATUS_ORDER[k])));
        }
    }
}

fn strength_bar(ui: &mut egui::Ui, ratio: f64, width: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, 4.0), Sense::hover());
    ui.painter().rect_filled(r, 1.0, Color32::from_gray(60));
    let mut f = r;
    f.set_width(r.width() * ratio.clamp(0.0, 1.0) as f32);
    let col = if ratio > 0.6 { Color32::from_rgb(110, 190, 120) } else if ratio > 0.3 { Color32::from_rgb(220, 180, 80) } else { Color32::from_rgb(220, 90, 70) };
    ui.painter().rect_filled(f, 1.0, col);
}

/// 指挥链里的一个单位：纵队 → 师 → 团，部队都记在各级上。
#[derive(Default)]
struct Node<'a> {
    name: String,
    units: Vec<&'a WatchUnit>,
    subs: Vec<Node<'a>>,
}

impl<'a> Node<'a> {
    fn add(&mut self, u: &'a WatchUnit, path: &[&str]) {
        self.units.push(u);
        let Some((first, rest)) = path.split_first() else { return };
        let k = self.subs.iter().position(|n| n.name == *first).unwrap_or_else(|| {
            self.subs.push(Node { name: first.to_string(), ..Default::default() });
            self.subs.len() - 1
        });
        self.subs[k].add(u, rest);
    }

    /// 名字按番号排（"9纵" 在 "10纵" 前面）。
    fn sort(&mut self) {
        self.subs.sort_by_key(|n| {
            let num: String = n.name.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
            (num.parse::<u32>().unwrap_or(u32::MAX), n.name.clone())
        });
        self.subs.iter_mut().for_each(Node::sort);
    }
}

/// 在指挥链里点了什么：选中这些部队（加选 / 顺便把镜头拉过去）。
struct Clicked {
    ids: Vec<String>,
    add: bool,
    look: bool,
}

/// 画一级单位（可展开）；点名字 = 选中整个单位，双击 = 镜头也过去。
fn node_ui(ui: &mut egui::Ui, n: &Node, key: &str, picked: &HashSet<String>, foes: &HashSet<Axial>, out: &mut Option<Clicked>) {
    let key = format!("{key}/{}", n.name);
    let t = tally(n.units.iter().copied(), foes);
    let mut men = n.units.iter().filter(|u| u.kind != UnitKind::Transport).peekable();
    let carts = men.peek().is_none();
    let selected = if carts { n.units.iter().all(|u| picked.contains(&u.id)) } else { men.all(|u| picked.contains(&u.id)) };
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), ui.make_persistent_id(&key), false)
        .show_header(ui, |ui| {
            let r = ui.selectable_label(selected, egui::RichText::new(&n.name).strong()).on_hover_text("点击选中整个单位（Shift 加选），双击把镜头移过去");
            if r.clicked() || r.double_clicked() {
                *out = Some(Clicked { ids: n.units.iter().map(|u| u.id.clone()).collect(), add: ui.input(|i| i.modifiers.shift), look: r.double_clicked() });
            }
            let mix = if carts { format!("运输队{}", n.units.len()) } else if t.inf == 0 { format!("炮{}", t.art) } else if t.art > 0 { format!("步{} 炮{}", t.inf, t.art) } else { format!("步{}", t.inf) };
            ui.label(egui::RichText::new(format!("{mix} · {:.0}%", t.ratio * 100.0)).size(11.0));
            ui.spacing_mut().item_spacing.x = 4.0;
            let rout = n.units.iter().filter(|u| u.routing).count();
            if rout > 0 {
                ui.label(egui::RichText::new(format!("溃{rout}")).size(10.5).strong());
            }
            if t.status[0] > 0 {
                status_line(ui, &[t.status[0], 0, 0, 0, 0], 10.5);
            }
        })
        .body(|ui| {
            for s in &n.subs {
                node_ui(ui, s, &key, picked, foes, out);
            }
            if n.subs.is_empty() {
                for u in &n.units {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(picked.contains(&u.id), egui::RichText::new(u.name.rsplit(' ').next().unwrap_or(&u.name)).size(11.0)).clicked() {
                            *out = Some(Clicked { ids: vec![u.id.clone()], add: ui.input(|i| i.modifiers.shift), look: false });
                        }
                        let st = if u.routing { "溃退" } else { unit_status(u, foes) };
                        ui.label(egui::RichText::new(st).size(11.0).color(status_color(st)));
                        ui.label(egui::RichText::new(format!("{:.0}/{:.0}", u.strength, tpl(u.kind).max_strength)).size(11.0).weak());
                        if org_max(u.kind) > 0.0 {
                            ui.label(egui::RichText::new(format!("组织 {:.0}", u.org)).size(11.0).color(ORG_GREEN));
                        }
                        ui.label(egui::RichText::new(format!("补给 {:.0}", u.supply)).size(11.0).color(SUPPLY_YELLOW));
                    });
                }
            }
        });
}

impl App {
    fn foes_seen(&self, w: &WatchFrame) -> HashSet<Axial> {
        let side = self.cmd.side().unwrap_or(Faction::Blue);
        w.units.iter().filter(|u| u.faction != side).map(|u| u.pos).collect()
    }

    /// 左下角：阵型按钮（按选中部队的组成）+ 编队卡片。
    pub fn command_hud(&mut self, ui: &mut egui::Ui, board: Rect) {
        let Some(w) = self.frame.clone() else { return };
        let Some(side) = self.cmd.side() else { return };
        self.cmd.drop_carts(&w);
        let foes = self.foes_seen(&w);
        let by_id: HashMap<&str, &WatchUnit> = w.units.iter().filter(|u| u.faction == side).map(|u| (u.id.as_str(), u)).collect();
        let (inf, art) = self.cmd.picked_mix(&w);
        let mut reform = false;
        let mut pick: Option<(usize, bool)> = None;
        let mut assign: Option<usize> = None;
        let deploying = self.solo.as_ref().is_some_and(|s| s.deploying.load(std::sync::atomic::Ordering::Relaxed));
        let mut go = false;
        let mut set_stance: Option<Stance> = None;
        let mut set_art: Option<ArtPriority> = None;
        let mut set_inf: Option<InfPriority> = None;
        let mut hunt_all = false;
        let picked_ids: Vec<String> = self.cmd.picked.iter().cloned().collect();
        let cur_stance = common(picked_ids.iter().map(|id| self.cmd.engage_of(id).stance));
        let art_ids: Vec<&String> = picked_ids.iter().filter(|id| by_id.get(id.as_str()).is_some_and(|u| u.kind == UnitKind::Artillery)).collect();
        let cur_art = common(art_ids.iter().map(|id| self.cmd.engage_of(id).art));
        let inf_ids: Vec<&String> = picked_ids.iter().filter(|id| by_id.get(id.as_str()).is_some_and(|u| u.kind == UnitKind::Infantry)).collect();
        let cur_inf = common(inf_ids.iter().map(|id| self.cmd.engage_of(id).inf));
        egui::Area::new(egui::Id::unique("command_hud"))
            .order(egui::Order::Foreground)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(board.left_bottom() + Vec2::new(10.0, -26.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).inner_margin(8.0).show(ui, |ui| {
                    ui.set_max_width(board.width() - 40.0);
                    // ---- 布阵
                    if deploying {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("布阵中").strong().color(Color32::from_rgb(120, 220, 140)));
                            ui.label("时钟停着：右键单击 / 按住右键拉线，部队直接摆到位（绿线以内是部署区），点阵型就地重排");
                            if ui.button(egui::RichText::new("▶ 开始战斗").strong()).clicked() {
                                go = true;
                            }
                        });
                        ui.add_space(4.0);
                    }
                    // ---- 阵型
                    ui.horizontal(|ui| {
                        if inf + art == 0 && !self.cmd.picked.is_empty() {
                            ui.label(format!("选中 运输队{}", self.cmd.picked.len()));
                            ui.weak("· 右键己方部队 = 送给它 · 右键空地 = 开过去停着 · H 停下 · Y 交回自动");
                        } else if inf + art == 0 {
                            ui.weak("选中部队后可选阵型 · 右键单击移动 · 右键按住拖动拉阵线");
                        } else {
                            let who = self.cmd.picked_name(&w).filter(|_| w.campaign().is_some()).unwrap_or_default();
                            ui.label(format!("选中 {who} 步{inf} 炮{art}　阵型"));
                            let cur = self.cmd.effective_formation(&w);
                            for f in Formation::options(inf, art) {
                                if ui.selectable_label(cur == f, f.name()).on_hover_text(format!("{}\n点一下：选中的部队就地按这个阵型重排", f.hint())).clicked() {
                                    self.cmd.formation = Some(f);
                                    reform = true;
                                }
                            }
                            ui.weak("· 右键单击移动 · 按住右键拖动拉阵线 · H 固守 · T 朝鼠标那面挖 · G 扩大到上一级");
                        }
                        ui.separator();
                        if ui
                            .add_enabled(!deploying, egui::Button::new(egui::RichText::new("⚔ 全军猎杀").strong().color(Color32::from_rgb(235, 110, 80))))
                            .on_hover_text("全军所有连切到“自由猎杀”：各自去打视野里最近的敌人，炮兵跟着推进")
                            .on_disabled_hover_text("布阵中不能用，先开始战斗")
                            .clicked()
                        {
                            hunt_all = true;
                        }
                    });
                    // ---- 自动锁敌
                    if inf + art > 0 {
                        ui.horizontal(|ui| {
                            ui.label("自动锁敌");
                            for st in Stance::ALL {
                                if ui.selectable_label(cur_stance == Some(st), st.name()).on_hover_text(st.hint()).clicked() {
                                    set_stance = Some(st);
                                }
                            }
                            if inf > 0 {
                                ui.separator();
                                let label = format!("步兵：{} ▾", cur_inf.map(|a| a.name()).unwrap_or("混合"));
                                ui.menu_button(label, |ui| {
                                    for a in InfPriority::ALL {
                                        if ui.selectable_label(cur_inf == Some(a), a.name()).on_hover_text(a.hint()).clicked() {
                                            set_inf = Some(a);
                                            ui.close();
                                        }
                                    }
                                })
                                .response
                                .on_hover_text("步兵挑目标的规则（锁敌“就地反击”及以上生效）。都会避开强太多的敌人（不送死），一个目标最多派 3 个连（以多打少 6 个）");
                            }
                            if art > 0 {
                                ui.separator();
                                let label = format!("炮兵：{} ▾", cur_art.map(|a| a.name()).unwrap_or("混合"));
                                ui.menu_button(label, |ui| {
                                    for a in ArtPriority::ALL {
                                        if ui.selectable_label(cur_art == Some(a), a.name()).on_hover_text(a.hint()).clicked() {
                                            set_art = Some(a);
                                            ui.close();
                                        }
                                    }
                                })
                                .response
                                .on_hover_text("炮兵挑目标的规则（锁敌“只开火”及以上生效）");
                            }
                        });
                    }
                    ui.add_space(4.0);
                    // ---- 编队卡片
                    ui.horizontal(|ui| {
                        for k in 0..GROUPS {
                            let g = &self.cmd.groups[k];
                            if g.ids.is_empty() {
                                continue;
                            }
                            let t = tally(g.ids.iter().filter_map(|id| by_id.get(id.as_str()).copied()), &foes);
                            let selected = g.ids.iter().all(|id| self.cmd.picked.contains(id));
                            let fill = if selected { Color32::from_rgb(92, 78, 44) } else { Color32::from_rgb(40, 44, 38) };
                            let stroke = if selected { Stroke::new(1.5, SELECT) } else { Stroke::new(1.0, Color32::from_gray(80)) };
                            let resp = egui::Frame::new().fill(fill).stroke(stroke).corner_radius(3.0).inner_margin(6.0).show(ui, |ui| {
                                ui.set_width(104.0);
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(format!("{}", k + 1)).strong().color(SELECT));
                                        ui.label(egui::RichText::new(&g.name).strong().size(12.0));
                                    });
                                    ui.label(egui::RichText::new(format!("步{} 炮{} · {:.0}%", t.inf, t.art, t.ratio * 100.0)).size(11.0));
                                    strength_bar(ui, t.ratio, 100.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        status_line(ui, &t.status, 10.5);
                                    });
                                    ui.label(egui::RichText::new(stance_label(common(g.ids.iter().map(|id| self.cmd.engage_of(id).stance)))).size(10.5).weak());
                                });
                            });
                            let r = resp.response.interact(Sense::click()).on_hover_text(format!("点击选中第 {} 队（Shift 加选），键盘 {} 同效；⌘/Ctrl+{} 把选中的部队编进这一队", k + 1, k + 1, k + 1));
                            if r.clicked() {
                                pick = Some((k, ui.input(|i| i.modifiers.shift)));
                            }
                        }
                        if inf + art > 0 {
                            if let Some(k) = (0..GROUPS).find(|&k| self.cmd.groups[k].ids.is_empty()) {
                                if ui.button(format!("＋ 编为第 {} 队", k + 1)).on_hover_text("把选中的部队编成新的一队（⌘/Ctrl+数字也行）").clicked() {
                                    assign = Some(k);
                                }
                            }
                        }
                    });
                });
            });
        if set_stance.is_some() || set_art.is_some() || set_inf.is_some() {
            self.cmd.set_engage(set_stance, set_art, set_inf);
        }
        if hunt_all {
            self.cmd.all_hunt(&w);
        }
        if let Some((k, add)) = pick {
            self.cmd.select_group(k, add);
        }
        if let Some(k) = assign {
            self.cmd.assign_group(k);
        }
        if reform && self.cmd.active() {
            self.cmd.reform(&w);
        }
        if go {
            self.send(Control::Resume);
        }
    }

    /// 战役的指挥链：按番号分级（纵队 → 师 → 团 → 连），点哪级就指挥哪级。
    fn echelon_tree(&mut self, ui: &mut egui::Ui, mine: &[&WatchUnit], foes: &HashSet<Axial>) {
        let mut root = Node::default();
        for u in mine {
            root.add(u, &project571_rs::campaign::echelons(&u.name));
        }
        root.sort();
        let mut hit = None;
        egui::ScrollArea::vertical().id_salt("chain").auto_shrink([false, true]).show(ui, |ui| {
            for n in &root.subs {
                node_ui(ui, n, "echelon", &self.cmd.picked, foes, &mut hit);
            }
        });
        let Some(hit) = hit else { return };
        if !hit.add {
            self.cmd.picked.clear();
        }
        if hit.look {
            let at: Vec<Vec2> = mine.iter().filter(|u| hit.ids.contains(&u.id)).map(|u| hex_center(u.pos)).collect();
            if !at.is_empty() {
                commentary_ui::center_on(self, at.iter().fold(Vec2::ZERO, |a, b| a + *b) / at.len() as f32);
            }
        }
        self.cmd.picked.extend(hit.ids);
    }

    /// 右边：时间 + 指挥链（师部 → 各队 → 各连），别的都不放。
    pub fn command_panel(&mut self, ui: &mut egui::Ui) {
        if let Some(err) = &self.error {
            ui.colored_label(ERROR, err);
        }
        // 开局前 / 打完后：房间面板（再来一局等）
        if let Some(room) = self.room.clone() {
            if self.lobby.room(&room).is_some_and(|r| r.state != "playing") {
                self.room_panel(ui, &room);
                ui.separator();
            }
        }
        let Some(w) = self.frame.clone() else {
            ui.weak("正在等待对局……");
            return;
        };
        let Some(side) = self.cmd.side() else { return };
        // ---- 时间
        ui.label(egui::RichText::new(w.say(&battle_clock(w.tick))).size(26.0).strong());
        ui.horizontal(|ui| {
            ui.label(format!("开战 {} · {}", w.elapsed(), daylight(&w)));
            if w.paused && w.winner.is_none() {
                ui.colored_label(YELLOW, "⏸ 暂停中");
            }
        });
        if let Some(c) = w.campaign().filter(|_| w.winner.is_none()) {
            ui.colored_label(SELECT, format!("离历史上的结束时刻 {} 还有 {}", c.clock(c.deadline), battle_elapsed(c.deadline - w.tick)));
        }
        if let Some(f) = w.winner {
            let win = f == side;
            ui.colored_label(if win { Color32::from_rgb(120, 220, 140) } else { ERROR }, egui::RichText::new(format!("{}：{}", if win { "胜利" } else { "战败" }, w.win_reason)).size(18.0).strong());
        }
        if let Some(seat) = self.cmd.seat.as_ref() {
            if self.solo.is_some() {
                if let Some(note) = seat.ended.lock().unwrap().clone() {
                    ui.weak(egui::RichText::new(note).size(11.0));
                }
            }
            let rj: Vec<String> = seat.rejected.lock().unwrap().iter().rev().take(3).cloned().collect();
            for r in rj {
                ui.colored_label(ERROR, egui::RichText::new(r).size(11.0));
            }
        }
        ui.separator();

        // ---- 指挥链
        let foes = self.foes_seen(&w);
        let mine: Vec<&WatchUnit> = w.units.iter().filter(|u| u.faction == side).collect();
        let by_id: HashMap<&str, &WatchUnit> = mine.iter().map(|u| (u.id.as_str(), *u)).collect();
        let all = tally(mine.iter().copied(), &foes);
        let (color, label) = if side == Faction::Blue { (flag::edge(Faction::Blue), "蓝方") } else { (flag::edge(Faction::Red), "红方") };
        let lost = if side == Faction::Blue { w.blue_lost } else { w.red_destroyed };
        ui.horizontal(|ui| {
            ui.colored_label(color, egui::RichText::new(if w.campaign().is_some() { format!("全军（{}）", w.say(label)) } else { format!("师部（{label}）") }).strong());
            ui.label(egui::RichText::new(format!("步{} 炮{} · 兵力 {:.0}% · 战损 {lost}", all.inf, all.art, all.ratio * 100.0)).size(12.0));
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_space(14.0);
            status_line(ui, &all.status, 12.0);
        });
        if w.campaign().is_some() {
            ui.label(egui::RichText::new("点单位名选中整个单位（Shift 加选），双击镜头过去；地图上点一个连，按 G 逐级扩大到团、师").size(11.0).weak());
            self.echelon_tree(ui, &mine, &foes);
            return;
        }
        let mut pick: Option<(usize, bool)> = None;
        let mut pick_unit: Option<String> = None;
        let mut grouped: HashSet<String> = HashSet::new();
        egui::ScrollArea::vertical().id_salt("chain").show(ui, |ui| {
            let mut rows: Vec<(Option<usize>, String, Vec<&WatchUnit>)> = Vec::new();
            for k in 0..GROUPS {
                let g = &self.cmd.groups[k];
                let us: Vec<&WatchUnit> = g.ids.iter().filter_map(|id| by_id.get(id.as_str()).copied()).collect();
                if us.is_empty() {
                    continue;
                }
                grouped.extend(g.ids.iter().cloned());
                rows.push((Some(k), format!("{} · {}", k + 1, g.name), us));
            }
            let loose: Vec<&WatchUnit> = mine.iter().copied().filter(|u| !grouped.contains(&u.id)).collect();
            if !loose.is_empty() {
                rows.push((None, "未编队".to_string(), loose));
            }
            for (k, name, us) in rows {
                let t = tally(us.iter().copied(), &foes);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let selected = us.iter().all(|u| self.cmd.picked.contains(&u.id));
                    let r = ui.selectable_label(selected, egui::RichText::new(&name).strong());
                    if r.clicked() {
                        if let Some(k) = k {
                            pick = Some((k, ui.input(|i| i.modifiers.shift)));
                        } else {
                            self.cmd.picked = us.iter().map(|u| u.id.clone()).collect();
                        }
                    }
                    ui.label(egui::RichText::new(format!("步{} 炮{} · {:.0}%", t.inf, t.art, t.ratio * 100.0)).size(11.5));
                    ui.label(egui::RichText::new(stance_label(common(us.iter().map(|u| self.cmd.engage_of(&u.id).stance)))).size(11.0).weak());
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(28.0);
                    status_line(ui, &t.status, 11.5);
                });
                egui::CollapsingHeader::new(egui::RichText::new("各连").size(11.0)).id_salt(("chain_units", k)).show(ui, |ui| {
                    let mut us = us.clone();
                    us.sort_by_key(|u| (u.kind != UnitKind::Infantry, u.name.clone()));
                    for u in us {
                        ui.horizontal(|ui| {
                            ui.add_space(20.0);
                            let st = unit_status(u, &foes);
                            if ui.selectable_label(self.cmd.picked.contains(&u.id), egui::RichText::new(&u.name).size(11.0)).clicked() {
                                pick_unit = Some(u.id.clone());
                            }
                            ui.label(egui::RichText::new(st).size(11.0).color(status_color(st)));
                            ui.label(egui::RichText::new(format!("{:.0}/{:.0}", u.strength, tpl(u.kind).max_strength)).size(11.0).weak());
                            if org_max(u.kind) > 0.0 {
                                ui.label(egui::RichText::new(format!("组织 {:.1}", u.org)).size(11.0).color(ORG_GREEN));
                            }
                            ui.label(egui::RichText::new(format!("补给 {:.0}", u.supply)).size(11.0).color(SUPPLY_YELLOW));
                            if u.routing {
                                ui.label(egui::RichText::new("溃退").size(11.0).color(Color32::WHITE).strong());
                            }
                        });
                    }
                });
            }
        });
        if let Some((k, add)) = pick {
            self.cmd.select_group(k, add);
        }
        if let Some(id) = pick_unit {
            self.cmd.picked.clear();
            self.cmd.picked.insert(id);
        }
    }
}
