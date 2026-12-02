#!/usr/bin/env bash
# Builds the gateway and the WASM codec used by the web page.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release -p vmdash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked   # once; version must match the wasm-bindgen crate in Cargo.lock
cargo build --release -p vmdash-wasm --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-dir web/pkg \
  target/wasm32-unknown-unknown/release/vmdash_wasm.wasm
echo "done: target/release/vmdash and web/pkg/"
