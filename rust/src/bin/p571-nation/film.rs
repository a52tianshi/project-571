//! 拍宣传片：按分镜走镜头、放复盘，一帧一帧交给 ffmpeg。
//! 用法：--replay 复盘 --film 分镜.txt 输出.mp4
//!
//! 分镜一行一个镜头，用 | 隔开：几秒 | 从 县名 缩放 朝向 俯角 | 到 县名 缩放 朝向 俯角 | 第几天 到第几天 | 昼或夜 | 大字 | 小字 | 看板。
//! 县名写“全省”就是地图正中；最后一栏写“榜”就显示天数和前三名，写“题”就是片头片尾的大标题。# 开头的行不算。

use super::*;
use std::io::Write;

pub const FPS: f32 = 30.0;

struct Cut {
    secs: f32,
    from: (Vec2, f32, f32, f32),
    to: (Vec2, f32, f32, f32),
    days: (f32, f32),
    night: bool,
    big: String,
    small: String,
    board: bool,
    title: bool,
}

pub struct Film {
    cuts: Vec<Cut>,
    shots: Vec<Arc<Shot>>,
    n: u32,
    send: Option<std::sync::mpsc::SyncSender<Arc<egui::ColorImage>>>,
    work: Option<std::thread::JoinHandle<()>>,
}

impl Film {
    pub fn new(map: &Nation, script: &str, out: &str, shots: Vec<Shot>) -> Film {
        let text = std::fs::read_to_string(script).expect("读不了分镜");
        let spot = |s: &str| {
            let v: Vec<&str> = s.split_whitespace().collect();
            let num = |i: usize| v.get(i).and_then(|x| x.parse::<f32>().ok()).unwrap_or_else(|| panic!("分镜里这一段不对：{s}"));
            let t = &map.terrain;
            let at = if v[0] == "全省" { Vec2::new(t.cols as f32 * 0.5, t.rows as f32 * 0.5 * ROW) } else {
                let c = map.extra.counties.iter().find(|c| c.0.contains(v[0])).unwrap_or_else(|| panic!("没有“{}”这个县", v[0]));
                Vec2::new(c.1 as f32, c.2 as f32 * ROW)
            };
            (at, num(1), num(2).to_radians(), num(3).to_radians())
        };
        let cuts = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).map(|l| {
            let f: Vec<&str> = l.split('|').map(str::trim).collect();
            assert!(f.len() >= 8, "分镜少了栏：{l}");
            let d: Vec<f32> = f[3].split_whitespace().map(|x| x.parse().expect("天数")).collect();
            Cut { secs: f[0].parse().expect("秒数"), from: spot(f[1]), to: spot(f[2]), days: (d[0], d[1]), night: f[4] == "夜", big: f[5].into(), small: f[6].into(), board: f[7] == "榜", title: f[7] == "题" }
        }).collect();
        let (send, get) = std::sync::mpsc::sync_channel::<Arc<egui::ColorImage>>(4);
        let out = out.to_string();
        let work = std::thread::spawn(move || {
            let mut pipe: Option<std::process::Child> = None;
            for img in get {
                let [w, h] = img.resolution();
                let p = pipe.get_or_insert_with(|| {
                    eprintln!("画面 {w}×{h}");
                    std::process::Command::new("ffmpeg")
                        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &FPS.to_string(), "-i", "-"])
                        .args(["-vf", "scale=1920:1080:flags=lanczos", "-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart", &out])
                        .stdin(std::process::Stdio::piped())
                        .spawn()
                        .expect("没有 ffmpeg")
                });
                let raw: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
                p.stdin.as_mut().unwrap().write_all(&raw).expect("ffmpeg 停了");
            }
            if let Some(mut p) = pipe {
                drop(p.stdin.take());
                eprintln!("拍完了：{}", p.wait().is_ok_and(|s| s.success()));
            }
        });
        Film { cuts, shots: shots.into_iter().map(Arc::new).collect(), n: 0, send: Some(send), work: Some(work) }
    }
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// 大字压在暗影上。
fn words(p: &egui::Painter, at: Pos2, align: Align2, text: &str, size: f32, c: Color32, a: f32) {
    let f = FontId::proportional(size);
    for (x, y) in [(0.0, 2.0), (2.0, 0.0), (-2.0, 0.0), (0.0, -2.0), (3.0, 4.0)] {
        p.text(at + Vec2::new(x, y) * size / 40.0, align, text, f.clone(), Color32::BLACK.gamma_multiply(0.55 * a));
    }
    p.text(at, align, text, f, c.gamma_multiply(a));
}

impl App {
    /// 拍一帧。拍完就退出。
    pub fn roll(&mut self, ui: &mut egui::Ui) {
        let Some(mut film) = self.reel.take() else { return };
        ui.ctx().request_repaint();
        ui.ctx().set_zoom_factor(1.3);
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        // 头几帧等窗口铺好、地形进显卡
        let warm = 20;
        let n = film.n.saturating_sub(warm);
        let (mut t, mut i) = (n as f32 / FPS, 0);
        while i < film.cuts.len() && t >= film.cuts[i].secs {
            t -= film.cuts[i].secs;
            i += 1;
        }
        let Some(c) = film.cuts.get(i) else {
            // 最后几张截图还在路上，交齐了再收工
            film.send.take();
            if film.work.as_ref().is_none_or(|w| w.is_finished()) {
                std::process::exit(0);
            }
            self.reel = Some(film);
            return;
        };
        let (k, e) = (t / c.secs, ease(t / c.secs));
        let mix = |a: f32, b: f32| a + (b - a) * e;
        self.at = c.from.0 + (c.to.0 - c.from.0) * e;
        // 以 1080 行的画面为准，窗口多大拍出来都一样
        self.zoom = (c.from.1.ln() + (c.to.1.ln() - c.from.1.ln()) * e).exp() * rect.height() / 1080.0;
        (self.yaw, self.pitch) = (mix(c.from.2, c.to.2), mix(c.from.3, c.to.3));
        self.deep = true;
        self.day = if c.night { 0.0 } else { 1.0 };
        self.clock = Some(n as f32 / FPS);
        let tick = (c.days.0 + (c.days.1 - c.days.0) * k) * DAY as f32;
        let j = film.shots.partition_point(|s| s.tick as f32 <= tick).clamp(1, film.shots.len()) - 1;
        let (s, next) = (film.shots[j].clone(), film.shots.get(j + 1).cloned());
        // 两张画面之间，部队平着挪过去
        self.drift.clear();
        if let Some(b) = next {
            let f = ((tick - s.tick as f32) / (b.tick - s.tick).max(1) as f32).clamp(0.0, 1.0);
            let spot = |d: &Dot| Vec2::new(d.col as f32 + 0.5 + 0.5 * (d.row & 1) as f32, (d.row as f32 + 0.5) * ROW);
            let to: HashMap<(u16, u16, u8), Vec2> = b.dots.iter().map(|d| ((d.lord, d.group, d.no), spot(d))).collect();
            for d in &s.dots {
                if let Some(q) = to.get(&(d.lord, d.group, d.no)) {
                    let v = *q - spot(d);
                    if v != Vec2::ZERO && v.length() < 20.0 {
                        self.drift.insert((d.lord, d.group, d.no), v * f);
                    }
                }
            }
        }
        self.names = s.lords.iter().map(|l| (l.name.clone(), l.head)).collect();
        self.lens = self.land3.as_ref().map(|g| relief::Lens::new(g, rect, self.at, self.zoom, self.yaw, self.pitch));
        let flags = self.flags(rect, &s);
        self.world(ui, rect, &s, &flags);

        let (p, h) = (ui.painter(), rect.height() / 1080.0);
        let show = (t / 0.6).min((c.secs - t) / 0.5).clamp(0.0, 1.0);
        // 上下压暗一点，字才清楚
        let mut dim = Mesh::default();
        for (y0, y1, a0, a1) in [(0.0, 200.0, 120, 0), (720.0, 1080.0, 0, 190)] {
            let b = dim.vertices.len() as u32;
            for (y, a) in [(y0, a0), (y1, a1)] {
                dim.colored_vertex(Pos2::new(rect.left(), rect.top() + y * h), Color32::from_black_alpha(a));
                dim.colored_vertex(Pos2::new(rect.right(), rect.top() + y * h), Color32::from_black_alpha(a));
            }
            dim.add_triangle(b, b + 1, b + 2);
            dim.add_triangle(b + 1, b + 2, b + 3);
        }
        p.add(dim);
        let cx = rect.center().x;
        if c.title {
            words(p, Pos2::new(cx, rect.top() + 430.0 * h), Align2::CENTER_CENTER, &c.big, 170.0 * h, Color32::WHITE, show);
            words(p, Pos2::new(cx, rect.top() + 590.0 * h), Align2::CENTER_CENTER, &c.small, 44.0 * h, Color32::from_rgb(240, 222, 170), show);
        } else if c.small.is_empty() {
            words(p, Pos2::new(cx, rect.top() + 930.0 * h), Align2::CENTER_CENTER, &c.big, 62.0 * h, Color32::WHITE, show);
        } else {
            words(p, Pos2::new(cx, rect.top() + 890.0 * h), Align2::CENTER_CENTER, &c.big, 62.0 * h, Color32::WHITE, show);
            words(p, Pos2::new(cx, rect.top() + 968.0 * h), Align2::CENTER_CENTER, &c.small, 32.0 * h, Color32::from_rgb(232, 218, 178), show);
        }
        if c.board {
            let x = rect.left() + 60.0 * h;
            words(p, Pos2::new(x, rect.top() + 46.0 * h), Align2::LEFT_TOP, &{ let c = clock(tick as i32); c.split('天').next().unwrap_or("").to_string() + "天" }, 46.0 * h, GOLD, 1.0);
            let mut top: Vec<&LordView> = s.lords.iter().filter(|l| l.up.is_none() && !l.out).collect();
            top.sort_by(|a, b| b.share.total_cmp(&a.share));
            for (i, l) in top.iter().take(3).enumerate() {
                let y = rect.top() + (122.0 + 50.0 * i as f32) * h;
                let bar = |w: f32, c: Color32| { p.rect_filled(Rect::from_min_size(Pos2::new(x, y + 30.0 * h), Vec2::new(w * 460.0 * h, 9.0 * h)), 0.0, c); };
                let c = power_color(l.head);
                bar(1.0, Color32::from_black_alpha(120));
                bar(l.share, c.gamma_multiply(0.55));
                bar(l.direct, c);
                words(p, Pos2::new(x, y), Align2::LEFT_TOP, &format!("{}　{:.0}%　直辖 {:.0}%", l.name, l.share * 100.0, l.direct * 100.0), 23.0 * h, Color32::WHITE, 1.0);
            }
        }
        // 镜头之间黑场过渡
        let dark = (1.0 - t / 0.4).max(1.0 - (c.secs - t) / 0.4).clamp(0.0, 1.0);
        p.rect_filled(rect, 0.0, Color32::from_black_alpha((dark * 255.0) as u8));
        if film.n >= warm {
            let send = film.send.clone().unwrap();
            ui.ctx().request_screenshot(move |img| { let _ = send.send(img); });
        }
        film.n += 1;
        self.reel = Some(film);
    }
}
