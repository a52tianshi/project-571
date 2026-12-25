//! 平衡性对照实验：某个 AI 对另一个 AI（或一条命令都不下的“挂机方” idle），双方都在迷雾下，统计胜负、攻占大本营、剩余兵力与歼灭来源。
//! 用法：cargo run --release --example balance_probe -- <ai> <idle 或对手 ai> <每组局数> [每方连数=100]
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
// 用法：zz_probe <ai> <对手: idle|ai id> <局数> [size]
fn main(){
  let a: Vec<String> = std::env::args().skip(1).collect();
  let (ai, foe, games, n) = (a[0].clone(), a[1].clone(), a[2].parse::<u64>().unwrap(), a.get(3).and_then(|s|s.parse().ok()).unwrap_or(100));
  let (mut win, mut loss, mut draw, mut hq, mut ticks) = (0,0,0,0,0);
  let (mut k_art, mut k_fire, mut k_melee) = (0usize,0usize,0usize);
  let mut left = (0usize,0usize);
  for s in 0..games { for side in [Faction::Blue, Faction::Red] {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, n, 1000+s, 7*s+3);
    w.ai_external = true;
    let mut b = brain_by_id(&ai).unwrap();
    let mut f = if foe=="idle" { None } else { Some(brain_by_id(&foe).unwrap()) };
    while w.winner.is_none() && w.tick < 1500 {
      let o = b.plan(&mut fogged_world(&w, side, 11), side); w.apply_orders(side, &o);
      if let Some(fb) = f.as_mut() { let o2 = fb.plan(&mut fogged_world(&w, side.enemy(), 29), side.enemy()); w.apply_orders(side.enemy(), &o2); }
      w.advance();
      for e in &w.events { if e.destroyed>0 { let k=e.destroyed as usize; match e.kind { "melee" => k_melee+=k, _ => if e.summary.contains("炮") { k_art+=k } else { k_fire+=k } } } }
    }
    ticks += w.tick;
    match w.winner { Some(x) if x==side => win+=1, None => draw+=1, _ => loss+=1 }
    if w.win_reason.contains("大本营") { hq+=1 }
    left.0 += w.units.iter().filter(|u|u.faction==side).count(); left.1 += w.units.iter().filter(|u|u.faction!=side).count();
  }}
  let g=(games*2) as f64; let kt=(k_art+k_fire+k_melee).max(1) as f64;
  println!("{ai} vs {foe}（{n} 档，{} 局）：胜 {win} 负 {loss} 平 {draw}，攻占大本营结束 {hq}，平均 {:.0} 回合，剩余 我 {:.0} / 敌 {:.0}；歼灭来源 炮击 {:.0}% 步兵火力 {:.0}% 近战 {:.0}%",
    games*2, ticks as f64/g, left.0 as f64/g, left.1 as f64/g, 100.0*k_art as f64/kt, 100.0*k_fire as f64/kt, 100.0*k_melee as f64/kt);
}
