//! 新建、保存、载入：工具栏上的三个按钮和它们的小窗。
use super::*;
use project571_rs::grand::START;
use project571_rs::save::{self, Card};
use std::path::PathBuf;

/// 存档放在“文稿/p571复盘/存档”。
fn cellar() -> PathBuf {
    shelf().join("存档")
}

/// 一个存档：文件、说明（读不了就是原因）、几兆、什么时候存的。
pub struct Entry {
    file: PathBuf,
    card: Result<Card, String>,
    mb: f64,
    when: std::time::SystemTime,
}

/// 存档小窗。
pub enum Desk {
    Shut,
    /// 起名字。
    Save(String),
    /// 正在写。
    Busy,
    /// 说一句话。
    Said(String),
    Load(Vec<Entry>),
}

/// 离开这一局去哪。
#[derive(Clone)]
pub enum Leave {
    New,
    Load(PathBuf),
}

/// 多久以前。
fn ago(t: std::time::SystemTime) -> String {
    match t.elapsed().map_or(0, |d| d.as_secs()) {
        0..60 => "刚刚".into(),
        s @ 60..3600 => format!("{} 分钟前", s / 60),
        s @ 3600..86400 => format!("{} 小时前", s / 3600),
        s => format!("{} 天前", s / 86400),
    }
}

fn list() -> Vec<Entry> {
    let mut v: Vec<Entry> = std::fs::read_dir(cellar())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "p571s"))
        .filter_map(|file| {
            let m = file.metadata().ok()?;
            Some(Entry { card: save::peek(&file).map_err(|e| e.to_string()), mb: m.len() as f64 / 1e6, when: m.modified().ok()?, file })
        })
        .collect();
    v.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.file.cmp(&b.file)));
    v
}

/// 名字里不能当文件名的字换掉。
fn clean(s: &str) -> String {
    let s: String = s.trim().chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).take(80).collect();
    s.trim_matches('.').trim().to_string()
}

impl App {
    pub fn desk_buttons(&mut self, ui: &mut egui::Ui, s: &Shot) {
        if !self.choosing && ui.button("新建").on_hover_text("回到开局，重新挑地图和县").clicked() {
            self.leave(ui.ctx(), Leave::New, s);
        }
        // 联机的局在服务器上，录像没有局可存
        let can = !self.choosing && !self.film && !self.online;
        if can && ui.button("保存").clicked() {
            let who = self.me.map_or("观战".into(), |k| self.name(k));
            self.desk = Desk::Save(format!("{}_{who}_种子{}_第{}天", war_name(self.map.towns.len()), self.seed, s.tick / DAY as i32 + 1));
        }
        if ui.button("载入").clicked() {
            self.desk = Desk::Load(list());
        }
    }

    /// 这一局有没有还没存的进展。
    fn unsaved(&self, s: &Shot) -> bool {
        !self.choosing && !self.film && !self.online && s.over.is_empty() && self.kept != Some(s.tick) && s.tick > START
    }

    fn leave(&mut self, ctx: &egui::Context, to: Leave, s: &Shot) {
        if self.unsaved(s) {
            self.send(Cmd::Play(false));
            self.leaving = Some(to);
        } else {
            self.go(ctx, to);
        }
    }

    fn go(&mut self, ctx: &egui::Context, to: Leave) {
        self.leaving = None;
        self.desk = Desk::Shut;
        match to {
            Leave::New => {
                self.seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs() % 100_000);
                let mail = room::solo(&self.map, None, self.seed, self.speed, false, None);
                self.sit(mail, None);
                (self.choosing, self.online, self.record) = (true, false, None);
            }
            Leave::Load(p) => match save::peek(&p) {
                Ok(c) if c.map == self.map.spec => self.resume(&p),
                // 换图要重新读地形，另开一个窗口
                Ok(_) => match std::env::current_exe().and_then(|x| std::process::Command::new(x).arg("--load").arg(&p).spawn()) {
                    Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(e) => self.desk = Desk::Said(format!("打不开另一张图：{e}")),
                },
                Err(e) => self.desk = Desk::Said(format!("载入不了：{e}")),
            },
        }
    }

    /// 全是 AI，只看。
    pub fn watch(&mut self) {
        let record = new_record(&self.map, self.seed);
        let mail = room::solo(&self.map, None, self.seed, self.speed, true, Some(record.clone()));
        self.sit(mail, None);
        (self.online, self.record) = (false, Some(record));
    }

    /// 接着打这个存档（地图已经是它那张）。
    pub fn resume(&mut self, file: &Path) {
        match save::read(file, &self.map) {
            Ok(x) => {
                let (c, past) = (x.card.clone(), x.shares());
                let auto = c.me.is_some_and(|k| x.handed.get(&k) == Some(&true));
                let record = new_record(&self.map, c.seed);
                let mail = room::resume(x, self.speed, Some(record.clone()));
                self.sit(mail, c.me);
                (self.seed, self.kept, self.past, self.auto, self.online, self.record) = (c.seed, Some(c.tick), past, auto, false, Some(record));
                self.desk = Desk::Said(format!("载入好了：第 {} 天，{}。现在停着，按空格继续。", c.day(), if c.me.is_some() { format!("你是{}", c.name) } else { "观战".into() }));
            }
            Err(e) => self.desk = Desk::Said(format!("载入不了：{e}")),
        }
    }

    pub fn desk(&mut self, ctx: &egui::Context, s: &Shot) {
        if let Some(r) = self.mail.filed() {
            self.desk = Desk::Said(match r {
                Ok(p) => {
                    self.kept = save::peek(&p).ok().map(|c| c.tick);
                    format!("存好了：{}", p.display())
                }
                Err(e) => format!("没存成：{e}"),
            });
        }
        let boxed = |title: &str| egui::Window::new(title.to_string()).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO);
        if let Some(to) = self.leaving.clone() {
            boxed("这一局还没存").show(ctx, |ui| {
                ui.label("最近的进展没有存档，离开就接不回来了（复盘还在，只能看）。");
                ui.horizontal(|ui| {
                    if ui.button("先不走").clicked() {
                        self.leaving = None;
                    }
                    if ui.button("不存了，离开").clicked() {
                        self.go(ctx, to);
                    }
                });
            });
            return;
        }
        let mut open = true;
        match std::mem::replace(&mut self.desk, Desk::Shut) {
            Desk::Shut => return,
            Desk::Busy => {
                boxed("保存").show(ctx, |ui| ui.label("正在写……"));
                self.desk = Desk::Busy;
            }
            Desk::Said(t) => {
                boxed("存档").open(&mut open).show(ctx, |ui| ui.label(&t));
                if open {
                    self.desk = Desk::Said(t);
                }
            }
            Desk::Save(mut name) => {
                let mut go = false;
                boxed("保存").open(&mut open).show(ctx, |ui| {
                    ui.label("名字");
                    let box_ = ui.add(egui::TextEdit::singleline(&mut name).desired_width(420.0));
                    let file = cellar().join(format!("{}.p571s", clean(&name)));
                    let (some, old) = (!clean(&name).is_empty(), file.exists());
                    if old {
                        ui.colored_label(GOLD, "已经有同名的存档，会盖掉它");
                    }
                    let enter = box_.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.add_enabled(some, egui::Button::new(if old { "盖掉它" } else { "保存" })).clicked() || enter && some && !old {
                        self.mail.save(file);
                        go = true;
                    }
                });
                self.desk = if go { Desk::Busy } else if open { Desk::Save(name) } else { Desk::Shut };
            }
            Desk::Load(v) => {
                let mut pick = None;
                boxed("载入").open(&mut open).show(ctx, |ui| {
                    if v.is_empty() {
                        ui.label("还没有存档。");
                    }
                    egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
                        egui::Grid::new("saves").num_columns(6).striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
                            for e in &v {
                                ui.strong(e.file.file_stem().unwrap_or_default().to_string_lossy());
                                match &e.card {
                                    Ok(c) => {
                                        ui.label(format!("{}（{} 个县）", war_name(c.towns), c.towns));
                                        ui.label(format!("第 {} 天", c.day()));
                                        ui.label(if c.me.is_some() { c.name.as_str() } else { "观战" });
                                        ui.weak(format!("{}，{:.1} 兆", ago(e.when), e.mb));
                                        if ui.button("载入").clicked() {
                                            pick = Some(e.file.clone());
                                        }
                                    }
                                    Err(w) => {
                                        ui.weak(w);
                                    }
                                }
                                ui.end_row();
                            }
                        });
                    });
                    ui.weak(format!("都放在 {}，不要的直接删文件。", cellar().display()));
                });
                match pick {
                    Some(p) => self.leave(ctx, Leave::Load(p), s),
                    None if open => self.desk = Desk::Load(v),
                    None => {}
                }
            }
        }
    }
}
