#!/usr/bin/env bash
# 由 proto/p571.proto 生成 Rust（rust/src/pb.rs，prost）与 Python（bots/python/p571_pb2.py）代码。
# 生成结果已提交，平时编译不需要 protoc；只有改了 .proto 才需要运行本脚本（需要 protoc）。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
( cd "$ROOT/rust" && cargo run --quiet --manifest-path tools/protogen/Cargo.toml -- "$ROOT/proto/p571.proto" "$ROOT/rust/src/pb.rs" )
protoc -I "$ROOT/proto" --python_out="$ROOT/bots/python" "$ROOT/proto/p571.proto"
# 去掉生成代码里“运行库版本不能比 protoc 旧”的严格检查：生成代码只用序列化描述符建类型，
# 老一些的 protobuf 运行库（4.21 起）也能用，免得写 AI 的人被迫升级。
python3 - "$ROOT/bots/python/p571_pb2.py" <<'PY'
import re, sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
s = re.sub(r"from google\.protobuf import runtime_version as _runtime_version\n", "", s)
s = re.sub(r"_runtime_version\.ValidateProtobufRuntimeVersion\([^)]*\)\n", "", s)
open(p, "w", encoding="utf-8").write(s)
PY
echo "已生成 rust/src/pb.rs 与 bots/python/p571_pb2.py"
