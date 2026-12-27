//! 桌面客户端放复盘：后台线程按速度驱动 `Player`（格式、解码、战报在库里的 `project571_rs::replay`）。
pub use project571_rs::replay::*;
use project571_rs::arena::WatchFrame;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub fn spawn_player(mut p: Player, latest: Arc<Mutex<Option<Arc<WatchFrame>>>>, progress: Arc<Mutex<Progress>>, rx: Receiver<Cmd>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let publish = |p: &Player| {
            *latest.lock().unwrap() = p.shown();
            *progress.lock().unwrap() = p.progress();
            ctx.request_repaint();
        };
        publish(&p);
        let mut due = Instant::now() + Duration::from_millis(p.tick_ms);
        loop {
            let wait = if p.playing { due.saturating_duration_since(Instant::now()) } else { Duration::from_secs(3600) };
            match rx.recv_timeout(wait) {
                Ok(cmd) => {
                    match cmd {
                        Cmd::Pause => p.playing = false,
                        Cmd::Resume => {
                            if p.at_end() {
                                p.seek(0); // 放完了再点继续：从头放
                            }
                            p.playing = true;
                            due = Instant::now() + Duration::from_millis(p.tick_ms);
                        }
                        Cmd::Speed(ms) => p.tick_ms = ms.max(10),
                        Cmd::Step(n) => {
                            p.playing = false;
                            for _ in 0..n {
                                p.step();
                            }
                        }
                        Cmd::Seek(k) => p.seek(k),
                        Cmd::SeekTick(t) => {
                            p.playing = false;
                            p.seek(0);
                            while p.frame().is_none_or(|f| f.tick < t) && p.step() {}
                        }
                    }
                    publish(&p);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if !p.step() {
                        p.playing = false;
                    }
                    due += Duration::from_millis(p.tick_ms);
                    if due < Instant::now() {
                        due = Instant::now();
                    }
                    publish(&p);
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}
