//! 打印一个复盘文件的解说：`cargo run --release --example commentary -- 文件.p571 [--report]`
//! 带 `--report` 时顺便在复盘文件旁边重新生成 `_战报.md`（含“## 解说”一节）。
fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("用法：commentary <复盘.p571> [--report]");
    let path = std::path::Path::new(&path);
    let v = project571_rs::replay::commentary_for(path).expect("读复盘失败");
    print!("{}", project571_rs::commentary::markdown(&v));
    eprintln!("共 {} 条", v.len());
    if args.next().as_deref() == Some("--report") {
        let out = project571_rs::replay::export_report_for(path).expect("生成战报失败");
        eprintln!("战报：{}", out.display());
    }
}
