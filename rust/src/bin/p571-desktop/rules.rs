//! 客户端自带的规则页：把 docs/rules.md 编译进程序，在窗口里渲染（不联网也能看）。
//! 只支持 rules.md 用到的 Markdown：标题、段落、列表、表格、代码块、引用、分隔线，行内代码 / 粗体 / 链接。
use eframe::egui::{self, text::LayoutJob, Color32, FontId, RichText, TextFormat};

const RULES_MD: &str = include_str!("../../../../docs/rules.md");

enum Block {
    Heading(usize, String),
    Para(String),
    List(Vec<(usize, String)>), // (缩进层级, 文本)；有序列表的序号写在文本里
    Table(Vec<String>, Vec<bool>, Vec<Vec<String>>),
    Code(String),
    Quote(String),
    Rule,
}

fn cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').map(|c| c.trim().to_string()).collect()
}

fn is_ordered(l: &str) -> bool {
    let d = l.chars().take_while(|c| c.is_ascii_digit()).count();
    d > 0 && l[d..].starts_with(". ")
}

fn strip_comments(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(a) = rest.find("<!--") {
        out.push_str(&rest[..a]);
        match rest[a..].find("-->") {
            Some(b) => rest = &rest[a + b + 3..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn parse(md: &str) -> Vec<Block> {
    let src = strip_comments(md);
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let starts_block = |l: &str| {
        l.starts_with('#') || l.starts_with('|') || l.trim_start().starts_with("- ") || l.starts_with("> ") || l.starts_with("```") || l.trim() == "---" || is_ordered(l)
    };
    while i < lines.len() {
        let l = lines[i];
        if l.starts_with("```") {
            let mut buf = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].starts_with("```") {
                buf.push(lines[i]);
                i += 1;
            }
            i += 1;
            out.push(Block::Code(buf.join("\n")));
        } else if l.starts_with('#') {
            let n = l.chars().take_while(|&c| c == '#').count();
            out.push(Block::Heading(n, l[n..].trim().to_string()));
            i += 1;
        } else if l.trim() == "---" {
            out.push(Block::Rule);
            i += 1;
        } else if l.starts_with('|') && i + 1 < lines.len() && lines[i + 1].starts_with('|') && lines[i + 1].chars().all(|c| "|:- ".contains(c)) {
            let head = cells(l);
            let right: Vec<bool> = cells(lines[i + 1]).iter().map(|a| a.ends_with(':')).collect();
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].starts_with('|') {
                rows.push(cells(lines[i]));
                i += 1;
            }
            out.push(Block::Table(head, right, rows));
        } else if l.trim_start().starts_with("- ") || is_ordered(l) {
            let mut items = Vec::new();
            while i < lines.len() && (lines[i].trim_start().starts_with("- ") || is_ordered(lines[i])) {
                let indent = (lines[i].len() - lines[i].trim_start().len()) / 2;
                let t = lines[i].trim_start();
                let t = t.strip_prefix("- ").map(|s| format!("•  {s}")).unwrap_or_else(|| t.to_string());
                items.push((indent, t));
                i += 1;
            }
            out.push(Block::List(items));
        } else if l.starts_with("> ") {
            let mut buf = Vec::new();
            while i < lines.len() && lines[i].starts_with("> ") {
                buf.push(&lines[i][2..]);
                i += 1;
            }
            out.push(Block::Quote(buf.join("")));
        } else if l.trim().is_empty() {
            i += 1;
        } else {
            let mut buf = String::new();
            while i < lines.len() && !lines[i].trim().is_empty() && !starts_block(lines[i]) {
                buf.push_str(lines[i]);
                i += 1;
            }
            out.push(Block::Para(buf));
        }
    }
    out
}

/// 行内格式：`代码`、**粗体**、[文字](链接)（客户端里链接打不开，只显示文字）。
fn inline(ui: &egui::Ui, text: &str, size: f32, base: Color32) -> LayoutJob {
    let strong = ui.visuals().strong_text_color();
    let code_bg = ui.visuals().extreme_bg_color;
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    let plain = TextFormat { font_id: FontId::proportional(size), color: base, ..Default::default() };
    let mut rest = text;
    while !rest.is_empty() {
        let next = ["`", "**", "["].iter().filter_map(|m| rest.find(m).map(|p| (p, *m))).min();
        let Some((p, m)) = next else {
            job.append(rest, 0.0, plain.clone());
            break;
        };
        job.append(&rest[..p], 0.0, plain.clone());
        let after = &rest[p + m.len()..];
        let (shown, fmt, consumed) = match m {
            "`" => match after.find('`') {
                Some(e) => (&after[..e], TextFormat { font_id: FontId::monospace(size - 1.0), color: base, background: code_bg, ..Default::default() }, e + 1),
                None => (m, plain.clone(), 0),
            },
            "**" => match after.find("**") {
                Some(e) => (&after[..e], TextFormat { color: strong, ..plain.clone() }, e + 2),
                None => (m, plain.clone(), 0),
            },
            _ => match (after.find("]("), after.find(')')) {
                (Some(a), Some(b)) if a < b => (&after[..a], TextFormat { color: strong, ..plain.clone() }, b + 1),
                _ => (m, plain.clone(), 0),
            },
        };
        job.append(shown, 0.0, fmt);
        rest = &after[consumed..];
    }
    job
}

pub struct RulesView {
    blocks: Vec<Block>,
    pub open: bool,
}

impl RulesView {
    pub fn new() -> RulesView {
        RulesView { blocks: parse(RULES_MD), open: false }
    }

    /// 规则窗口（`open` 为假时什么都不画）。
    pub fn show(&mut self, ctx: &egui::Context) {
        let mut open = self.open;
        egui::Window::new("规则总览")
            .open(&mut open)
            .default_size([760.0, 680.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.body(ui));
            });
        self.open = open;
    }

    fn body(&self, ui: &mut egui::Ui) {
        let text = ui.visuals().text_color();
        let weak = ui.visuals().weak_text_color();
        for b in &self.blocks {
            match b {
                Block::Heading(n, t) => {
                    ui.add_space(if *n <= 2 { 14.0 } else { 8.0 });
                    let size = match n {
                        1 => 22.0,
                        2 => 18.0,
                        _ => 15.5,
                    };
                    ui.label(RichText::new(t).size(size).strong());
                    if *n == 2 {
                        ui.separator();
                    }
                }
                Block::Para(t) => {
                    ui.label(inline(ui, t, 14.0, text));
                    ui.add_space(4.0);
                }
                Block::List(items) => {
                    for (indent, t) in items {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(8.0 + 18.0 * *indent as f32);
                            ui.label(inline(ui, t, 14.0, text));
                        });
                    }
                    ui.add_space(4.0);
                }
                Block::Table(head, right, rows) => {
                    egui::ScrollArea::horizontal().id_salt(head.join("|")).show(ui, |ui| {
                        egui::Grid::new(head.join("|")).striped(true).spacing([18.0, 6.0]).show(ui, |ui| {
                            for (k, h) in head.iter().enumerate() {
                                cell(ui, inline(ui, h, 13.0, weak), right.get(k).copied().unwrap_or(false));
                            }
                            ui.end_row();
                            for r in rows {
                                for (k, c) in r.iter().enumerate() {
                                    let mut job = inline(ui, c, 14.0, text);
                                    job.wrap.max_width = 340.0;
                                    cell(ui, job, right.get(k).copied().unwrap_or(false));
                                }
                                ui.end_row();
                            }
                        });
                    });
                    ui.add_space(6.0);
                }
                Block::Code(t) => {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.label(RichText::new(t).monospace());
                    });
                    ui.add_space(4.0);
                }
                Block::Quote(t) => {
                    ui.label(inline(ui, t, 13.5, weak));
                }
                Block::Rule => {
                    ui.add_space(4.0);
                    ui.separator();
                }
            }
        }
    }
}

fn cell(ui: &mut egui::Ui, job: LayoutJob, right: bool) {
    if right {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(job);
        });
    } else {
        ui.label(job);
    }
}
