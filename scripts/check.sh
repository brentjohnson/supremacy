#!/usr/bin/env bash
# Format check, lint and test everything. Run from anywhere.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
if [ -d bots ] && [ -f bots/Cargo.toml ]; then
  (cd bots && cargo fmt --all --check && cargo clippy --target wasm32-unknown-unknown -- -D warnings)
fi
