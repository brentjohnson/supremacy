#!/usr/bin/env bash
# Build the sample bots to WebAssembly (needs the wasm32-unknown-unknown target).
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/../bots"
cargo build --release "$@"
