//! 复盘解说面板：放复盘时在右侧栏最上面列出关键时刻（分析在库里的 `project571_rs::commentary`）。
//!
//! - 打开复盘时在后台线程把录像解一遍算出解说，算好前显示“正在分析”；
//! - 当前回合所在的那一条高亮，放复盘时自动滚到它；
//! - 点一条：复盘跳到那个回合并暂停，镜头（2D / 3D）对准它的格子，并选中那一格。
use super::*;
use project571_rs::commentary::{current_index, hex_text, Entry, Importance};
use std::sync::mpsc::{Receiver, TryRecvError};

/// 解说面板的状态（每打开一个复盘重建一次）。
#[derive(Default)]
pub struct CommentaryView {
    pending: Option<Receiver<Result<Vec<Entry>, String>>>,
    entries: Option<Result<Vec<Entry>, String>>,
    /// 只看“重要”以上
    major_only: bool,
    /// 上一帧高亮的是哪一条（变了才自动滚动）
    last_current: Option<usize>,
}

impl CommentaryView {
    /// 放复盘：后台分析这个文件；不是复盘就是空的。
    pub fn for_replay(path: Option<&std::path::Path>, ctx: &egui::Context) -> CommentaryView {
        let Some(path) = path.map(|p| p.to_path_buf()) else { return CommentaryView::default() };
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = replay::commentary_for(&path).map_err(|e| e.to_string());
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        CommentaryView { pending: Some(rx), ..Default::default() }
    }

    /// 算好的解说（还没算好或出错时为 None）。
    pub fn entries(&self) -> Option<&[Entry]> {
        match &self.entries {
            Some(Ok(v)) => Some(v.as_slice()),
            _ => None,
        }
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(r) => {
                    self.entries = Some(r);
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.entries = Some(Err("分析线程意外退出".into()));
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }
}

fn side_color(e: &Entry) -> Color32 {
    match e.side {
        Some(Faction::Blue) => flag::edge(Faction::Blue),
        Some(Faction::Red) => flag::edge(Faction::Red),
        None => Color32::from_rgb(200, 205, 215),
    }
}

fn importance_color(i: Importance) -> Color32 {
    match i {
        Importance::Critical => SELECT,
        Importance::Major => Color32::from_rgb(230, 170, 90),
        Importance::Minor => Color32::from_rgb(150, 160, 175),
    }
}

/// 右侧栏里的解说区（只在放复盘时出现）。
pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    if !app.link.as_ref().is_some_and(|l| l.is_replay()) {
        return;
    }
    app.commentary.poll();
    let tick = app.frame.as_ref().map(|f| f.tick).unwrap_or(0);
    let mut jump: Option<(i32, Axial)> = None;
    egui::CollapsingHeader::new(egui::RichText::new("复盘解说").heading()).id_salt("commentary").default_open(true).show(ui, |ui| {
        let view = &mut app.commentary;
        let entries = match &view.entries {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("正在分析录像……");
                });
                return;
            }
            Some(Err(e)) => {
                ui.colored_label(ERROR, format!("解说生成失败：{e}"));
                return;
            }
            Some(Ok(v)) => v,
        };
        if entries.is_empty() {
            ui.weak("录像太短，没有可解说的时刻");
            return;
        }
        ui.horizontal(|ui| {
            ui.weak(format!("{} 条关键时刻 · 点一条跳过去", entries.len()));
            ui.checkbox(&mut view.major_only, "只看重要");
        });
        let current = current_index(entries, tick);
        let follow = current != view.last_current;
        view.last_current = current;
        egui::ScrollArea::vertical().id_salt("commentary_scroll").max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
            for (i, e) in entries.iter().enumerate() {
                let is_current = Some(i) == current;
                if view.major_only && e.importance == Importance::Minor && !is_current {
                    continue;
                }
                let fill = if is_current { Color32::from_rgba_unmultiplied(253, 224, 71, 38) } else { Color32::TRANSPARENT };
                let stroke = if is_current { egui::Stroke::new(1.0, SELECT) } else { egui::Stroke::NONE };
                let resp = egui::Frame::new().fill(fill).stroke(stroke).corner_radius(4.0).inner_margin(5.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&e.clock).size(11.5).color(if is_current { SELECT } else { Color32::from_rgb(160, 170, 185) }));
                        ui.label(egui::RichText::new(e.importance.stars()).size(11.0).color(importance_color(e.importance)));
                        ui.label(egui::RichText::new(format!("〔{}〕", e.tag)).size(11.5).strong().color(side_color(e)));
                    });
                    let text = egui::RichText::new(&e.text).size(12.5);
                    let text = if e.importance == Importance::Critical { text.strong() } else { text };
                    ui.add(egui::Label::new(text).wrap());
                });
                let r = resp.response.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("跳到第 {} 回合，镜头对准 {}", e.tick, hex_text(e.focus)));
                if r.clicked() {
                    jump = Some((e.tick, e.focus));
                }
                if is_current && follow {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
            }
        });
    });
    if let Some((t, at)) = jump {
        seek_and_focus(app, t, at);
    }
    ui.separator();
}

/// 复盘跳到第 `tick` 回合（并暂停），2D / 3D 镜头都对准 `at`，选中那一格。
fn seek_and_focus(app: &mut App, tick: i32, at: Axial) {
    if let Some((tx, _)) = app.link.as_ref().and_then(|l| l.replay.as_ref()) {
        let _ = tx.send(replay::Cmd::SeekTick(tick));
    }
    center_on(app, hex_center(at));
    app.selected = Some(at);
}

/// 2D / 3D 镜头都对准世界坐标 `w`，并拉近一些。
pub fn center_on(app: &mut App, w: Vec2) {
    app.cam.center = w;
    app.cam.zoom = app.cam.zoom.max(1.8);
    app.auto_fit = false;
    app.fit_pending = false;
    app.fit3 = false;
    app.demo = false;
    app.cam3.look_at(w, HEX * 45.0);
}
