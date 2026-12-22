//! 生成 rust/src/pb.rs：用 prost-build（需要 protoc）把 proto/p571.proto 编译成 Rust 代码。
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (proto, out) = (&args[0], &args[1]);
    let dir = std::env::temp_dir().join("p571-protogen");
    std::fs::create_dir_all(&dir).unwrap();
    let include = std::path::Path::new(proto).parent().unwrap();
    prost_build::Config::new().out_dir(&dir).compile_protos(&[proto], &[include]).expect("protoc 编译失败");
    let code = std::fs::read_to_string(dir.join("p571.rs")).unwrap();
    let header = "// 由 proto/p571.proto 自动生成（scripts/gen-proto.sh），不要手改。\n#![allow(clippy::all)]\n\n";
    std::fs::write(out, format!("{header}{code}")).unwrap();
}
