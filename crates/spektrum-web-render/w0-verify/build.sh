#!/usr/bin/env bash
# W0 阶段 spektrum-web-render WASM 构建脚本（D-42：锁死 wasm-bindgen-cli + wasm-opt，不依赖 wasm-pack）。
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../../.." && pwd)"
OUT_DIR="$ROOT_DIR/crates/spektrum-web-render/w0-verify/pkg"

echo "==> 检查工具链版本..."
wasm-bindgen --version
wasm-opt --version

echo "==> 编译 spektrum-web-render (wasm32-unknown-unknown --release)..."
cargo build \
  --manifest-path "$ROOT_DIR/Cargo.toml" \
  -p spektrum-web-render \
  --release \
  --target wasm32-unknown-unknown

RAW_WASM="$ROOT_DIR/target/wasm32-unknown-unknown/release/spektrum_web_render.wasm"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"

echo "==> 生成 JS/WASM 绑定 (wasm-bindgen --target web)..."
wasm-bindgen \
  --target web \
  --no-typescript \
  --out-dir "$OUT_DIR" \
  "$RAW_WASM"

BG_WASM="$OUT_DIR/spektrum_web_render_bg.wasm"
RAW_SIZE="$(stat -f%z "$BG_WASM" 2>/dev/null || stat -c%s "$BG_WASM")"

echo "==> 使用 wasm-opt -O3 优化 WASM..."
wasm-opt -O3 --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
  "$BG_WASM" -o "$BG_WASM.opt"
mv "$BG_WASM.opt" "$BG_WASM"

OPT_SIZE="$(stat -f%z "$BG_WASM" 2>/dev/null || stat -c%s "$BG_WASM")"
GZIP_SIZE="$(gzip -9 -c "$BG_WASM" | wc -c | tr -d ' ')"

echo "==> 构建完成：$BG_WASM"
echo "    wasm-bindgen 后：${RAW_SIZE} B"
echo "    wasm-opt -O3 后：${OPT_SIZE} B"
echo "    gzip -9 体积：   ${GZIP_SIZE} B"
