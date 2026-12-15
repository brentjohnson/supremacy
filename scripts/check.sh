#!/usr/bin/env bash
# Format check, lint and test everything. Run from anywhere.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/.."
scripts/build-bots.sh --quiet
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
(cd sdk/rust && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --quiet)
(cd bots && cargo fmt --all --check && cargo clippy --release -- -D warnings)
