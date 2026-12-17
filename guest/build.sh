#!/bin/sh
set -eu
cd "$(dirname "$0")"
export CC_wasm32_wasip1_threads="$WASI_SDK_PATH/bin/clang"
export AR_wasm32_wasip1_threads="$WASI_SDK_PATH/bin/llvm-ar"
export CFLAGS_wasm32_wasip1_threads="-pthread -matomics -mbulk-memory"
export CARGO_TARGET_WASM32_WASIP1_THREADS_RUSTFLAGS="-C link-arg=--max-memory=2147483648"
cargo build --locked --release --target wasm32-wasip1-threads
install -m 644 target/wasm32-wasip1-threads/release/reg-guest.wasm reg.wasm
