#!/bin/sh
set -eu
cd "$(dirname "$0")"
export CC_wasm32_wasip1="$WASI_SDK_PATH/bin/clang"
export AR_wasm32_wasip1="$WASI_SDK_PATH/bin/llvm-ar"
cargo build --locked --release --target wasm32-wasip1
install -m 644 target/wasm32-wasip1/release/image_guest.wasm image.wasm
