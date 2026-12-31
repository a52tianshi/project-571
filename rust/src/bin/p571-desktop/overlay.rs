//! 大地图上的浮窗：
//! - 选中部队的属性卡片（贴在选中格旁边）：兵种、兵力、组织度、补给、状态、工事；
//! - 放复盘时，播到解说里的关键时刻，在对应的格子旁边弹出解说框（几个小时后淡出）。
use super::*;
use project571_rs::commentary::{Entry, Importance};

/// 解说框在地图上停留多少回合（48 回合 = 3 个战场小时），最后 1/3 淡出。
const TOAST_TICKS: i32 = 48;
/// 属性卡片最多列几个连。
const CARD_MAX: usize = 6;

fn kind_name(k: UnitKind) -> &'static str {
    match k {
        UnitKind::Infantry => "步兵",
        UnitKind::Artillery => "炮兵",
        UnitKind::Cavalry => "骑兵",
        UnitKind::Transport => "运输队",
    }
}

fn status(u: &WatchUnit) -> String {
    if u.routing {
        "溃退中（引擎接管，往大本营跑）".into()
    } else if let Some(b) = u.bombard_target {
        let (c, r) = axial_to_offset(b);
        format!("炮击 ({c},{r})")
    } else if let Some(n) = u.next {
        let (c, r) = axial_to_offset(n);
        format!("行军 → ({c},{r})，剩 {} 步", u.path_len)
    } else if u.deployed {
        "已展开".into()
    } else {
        "待命".into()
    }
}

/// 把一个比例画成一条小进度条。
fn bar(ui: &mut egui::Ui, ratio: f64, col: Color32, label: String) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(70.0, 6.0), Sense::hover());
        ui.painter().rect_filled(r, 1.0, Color32::from_gray(50));
        let mut f = r;
        f.set_width(r.width() * ratio.clamp(0.0, 1.0) as f32);
        ui.painter().rect_filled(f, 1.0, col);
        ui.label(egui::RichText::new(label).size(11.0));
    });
}

fn card_body(ui: &mut egui::Ui, u: &WatchUnit) {
    let t = tpl(u.kind);
    let side = if u.faction == Faction::Blue { flag::edge(Faction::Blue) } else { flag::edge(Faction::Red) };
    ui.label(egui::RichText::new(format!("{} · {}", u.name, kind_name(u.kind))).strong().color(side).size(12.5));
    bar(ui, u.strength / t.max_strength, Color32::from_rgb(110, 190, 120), format!("兵力 {:.0}/{:.0}", u.strength, t.max_strength));
    if t.max_morale > 0.0 {
        bar(ui, u.org / t.max_morale, Color32::from_rgb(74, 222, 128), format!("组织 {:.1}/{:.0}", u.org, t.max_morale));
    }
    let sup_label = if u.kind == UnitKind::Transport { "载货" } else { "补给" };
    let cap = supply_cap(u.kind, u.strength).max(1.0);
    bar(ui, u.supply / cap, Color32::from_rgb(234, 179, 8), format!("{sup_label} {:.0}/{:.0}", u.supply, cap));
    let mut line = status(u);
    if u.entrench > 0 {
        line.push_str(&format!(" · 工事 {}", u.entrench));
    }
    if u.kind != UnitKind::Transport && t.max_supply > 0.0 && u.supply / t.max_supply < SUPPLY_FULL_ATTACK {
        line.push_str(&format!(" · 补给不足，攻击 ×{:.2}", supply_factor(u.supply, t.max_supply)));
    }
    ui.label(egui::RichText::new(line).size(11.0).weak());
}

/// 画大地图浮窗。`proj` 把格子换成屏幕坐标（2D、3D 各自给），看不见就返回 None。
pub fn draw(app: &App, ui: &egui::Ui, rect: Rect, w: &WatchFrame, proj: &dyn Fn(Axial) -> Option<Pos2>) {
    unit_card(app, ui, rect, w, proj);
    commentary_toast(app, ui, rect, w, proj);
}

fn unit_card(app: &App, ui: &egui::Ui, rect: Rect, w: &WatchFrame, proj: &dyn Fn(Axial) -> Option<Pos2>) {
    let mask = sight_mask(w, app.perspective);
    let shown = |u: &WatchUnit| unit_shown(&mask, app.perspective, w.cols, w.rows, u);
    // 先看框选 / 点选的部队，没有就看选中格上的部队
    let mut units: Vec<&WatchUnit> = w.units.iter().filter(|u| app.cmd.picked.contains(&u.id) && shown(u)).collect();
    if units.is_empty() {
        if let Some(a) = app.selected {
            units = w.units.iter().filter(|u| u.pos == a && shown(u)).collect();
        }
    }
    if units.is_empty() {
        return;
    }
    units.sort_by(|a, b| is_combat(b.kind).cmp(&is_combat(a.kind)).then(b.strength.total_cmp(&a.strength)).then(a.id.cmp(&b.id)));
    if units.len() > CARD_MAX {
        return summary_card(app, ui, rect, w, &units);
    }
    let Some(p) = proj(units[0].pos) else { return };
    // 卡片放在格子右边，靠近屏幕边缘时往里收
    let est = Vec2::new(230.0, 18.0 + 74.0 * units.len().min(CARD_MAX) as f32);
    let mut at = p + Vec2::new(24.0, -20.0);
    if at.x + est.x > rect.right() {
        at.x = p.x - 24.0 - est.x;
    }
    at.y = at.y.clamp(rect.top() + 4.0, (rect.bottom() - est.y).max(rect.top() + 4.0));
    egui::Area::new(egui::Id::new("unit_card")).order(egui::Order::Foreground).fixed_pos(at).interactable(false).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_max_width(230.0);
            let (c, r) = axial_to_offset(units[0].pos);
            let title = if units.len() > 1 { format!("({c},{r}) · {} 个单位", units.len()) } else { format!("({c},{r})") };
            ui.label(egui::RichText::new(title).size(11.0).weak());
            for (k, u) in units.iter().enumerate() {
                if k > 0 {
                    ui.separator();
                }
                card_body(ui, u);
            }
        });
    });
}

/// 选中一大批部队（团、师、纵队）：左上角一张汇总卡，不挡地图。
fn summary_card(app: &App, ui: &egui::Ui, rect: Rect, w: &WatchFrame, units: &[&WatchUnit]) {
    let fight: Vec<&&WatchUnit> = units.iter().filter(|u| is_combat(u.kind)).collect();
    let all = if fight.is_empty() { units.iter().collect() } else { fight };
    let share = |now: &dyn Fn(&WatchUnit) -> f64, max: &dyn Fn(&WatchUnit) -> f64| all.iter().map(|u| now(u)).sum::<f64>() / all.iter().map(|u| max(u)).sum::<f64>().max(1.0);
    let foes: HashSet<Axial> = w.units.iter().filter(|u| u.faction != units[0].faction).map(|u| u.pos).collect();
    let count = |k: UnitKind| all.iter().filter(|u| u.kind == k).count();
    let mix: Vec<String> = [UnitKind::Infantry, UnitKind::Cavalry, UnitKind::Artillery, UnitKind::Transport].iter().filter(|k| count(**k) > 0).map(|k| format!("{} {}", kind_name(*k), count(*k))).collect();
    let mut doing: Vec<String> = command::STATUS_ORDER.iter().filter_map(|s| {
        let n = all.iter().filter(|u| !u.routing && command::unit_status(u, &foes) == *s).count();
        (n > 0).then(|| format!("{s} {n}"))
    }).collect();
    let rout = all.iter().filter(|u| u.routing).count();
    if rout > 0 {
        doing.push(format!("溃退 {rout}"));
    }
    let hungry = all.iter().filter(|u| is_combat(u.kind) && u.supply / tpl(u.kind).max_supply.max(1.0) < SUPPLY_FULL_ATTACK).count();
    egui::Area::new(egui::Id::unique("unit_summary")).order(egui::Order::Foreground).fixed_pos(rect.left_top() + Vec2::new(10.0, 10.0)).interactable(false).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_max_width(260.0);
            let name = app.cmd.picked_name(w).filter(|_| w.campaign().is_some()).unwrap_or_else(|| "选中的部队".into());
            ui.label(egui::RichText::new(name).strong().color(flag::edge(units[0].faction)).size(14.0));
            ui.label(egui::RichText::new(mix.join(" · ")).size(11.5));
            let pct = |x: f64| format!("{:.0}%", x * 100.0);
            let s = share(&|u| u.strength, &|u| tpl(u.kind).max_strength);
            bar(ui, s, Color32::from_rgb(110, 190, 120), format!("兵力 {}", pct(s)));
            let carts = all.iter().all(|u| u.kind == UnitKind::Transport);
            if !carts {
                let o = share(&|u| u.org, &|u| tpl(u.kind).max_morale);
                bar(ui, o, Color32::from_rgb(74, 222, 128), format!("组织 {}", pct(o)));
            }
            let s = share(&|u| u.supply, &|u| supply_cap(u.kind, u.strength));
            bar(ui, s, Color32::from_rgb(234, 179, 8), format!("{} {}", if carts { "载货" } else { "补给" }, pct(s)));
            ui.label(egui::RichText::new(doing.join(" · ")).size(11.0).weak());
            if hungry > 0 {
                ui.label(egui::RichText::new(format!("{hungry} 个连补给不足，攻击打折")).size(11.0).color(Color32::from_rgb(234, 179, 8)));
            }
        });
    });
}

fn commentary_toast(app: &App, ui: &egui::Ui, rect: Rect, w: &WatchFrame, proj: &dyn Fn(Axial) -> Option<Pos2>) {
    if !app.link.as_ref().is_some_and(|l| l.is_replay()) {
        return;
    }
    let Some(entries) = app.commentary.entries() else { return };
    // 最近一条“重要”以上、刚播过不久的解说
    let Some(e) = entries.iter().rev().find(|e| e.tick <= w.tick && e.importance != Importance::Minor) else { return };
    let age = w.tick - e.tick;
    if age > TOAST_TICKS {
        return;
    }
    let fade = if age * 3 > TOAST_TICKS * 2 { 1.0 - (age * 3 - TOAST_TICKS * 2) as f32 / TOAST_TICKS as f32 } else { 1.0 };
    let Some(p) = proj(e.focus) else { return };
    toast(ui, rect, e, p, fade.clamp(0.0, 1.0));
}

fn toast(ui: &egui::Ui, rect: Rect, e: &Entry, p: Pos2, fade: f32) {
    let width = 300.0;
    // 框放在格子上方偏右，引一条线指过去；靠边时往里收
    let mut at = p + Vec2::new(30.0, -110.0);
    at.x = at.x.clamp(rect.left() + 4.0, rect.right() - width - 12.0);
    at.y = at.y.clamp(rect.top() + 4.0, rect.bottom() - 90.0);
    let accent = match e.importance {
        Importance::Critical => SELECT,
        _ => Color32::from_rgb(230, 170, 90),
    }
    .gamma_multiply(fade);
    let stars = match e.importance {
        Importance::Critical => "★★★",
        Importance::Major => "★★",
        Importance::Minor => "★",
    };
    let resp = egui::Area::new(egui::Id::new("commentary_toast")).order(egui::Order::Foreground).fixed_pos(at).interactable(false).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style())
            .fill(Color32::from_rgba_unmultiplied(18, 22, 30, (235.0 * fade) as u8))
            .stroke(Stroke::new(1.5, accent))
            .show(ui, |ui| {
                ui.set_max_width(width);
                ui.label(egui::RichText::new(format!("{} {}  〔{}〕", e.clock, stars, e.tag)).size(11.5).color(accent));
                ui.label(egui::RichText::new(&e.text).size(13.0).color(Color32::from_gray(230).gamma_multiply(fade)));
            });
    });
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("commentary_toast_line")));
    let r = resp.response.rect;
    let from = Pos2::new(r.left().max(p.x.min(r.right())), r.bottom());
    painter.line_segment([from, p], Stroke::new(1.5, accent));
    painter.circle_stroke(p, 9.0, Stroke::new(2.0, accent));
}
