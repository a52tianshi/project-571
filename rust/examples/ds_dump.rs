use project571_rs::replay::{decode, Player};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("usage: ds_dump <replay.p571> [step] [out.json]");
    let step: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(8);
    let out = args.get(3).cloned().unwrap_or_else(|| "frames.json".to_string());
    let bytes = std::fs::read(path).expect("read");
    let (bodies, start) = decode(&bytes).expect("decode");
    let mut p = Player::new(bodies, start);
    let mut frames = Vec::new();
    let mut k = 0usize;
    loop {
        if k % step == 0 {
            if let Some(f) = p.frame() {
                frames.push(serde_json::to_value(f).unwrap());
            }
        }
        k += 1;
        if !p.step() {
            break;
        }
    }
    std::fs::write(&out, serde_json::to_string(&frames).unwrap()).unwrap();
    eprintln!("{} frames -> {}", frames.len(), out);
}
