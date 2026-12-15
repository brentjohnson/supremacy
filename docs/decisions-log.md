# Decisions log

These are the assumptions made during implementation wherever the design left something open. Newest entries are at the bottom. Each one can be revisited.

| # | Area | Decision | Why |
| --- | --- | --- | --- |
| 1 | Toolchain | Install rustup locally (`~/.rustup`, `~/.cargo`, PATH unchanged) to get the `wasm32-unknown-unknown` target. `scripts/check.sh` puts `~/.cargo/bin` first on PATH, so the rustup toolchain (with clippy and rustfmt) builds everything. | Fedora's Rust lacks the wasm32 standard library, and installing it needs sudo. |
| 2 | SDK language | Phase 0 ships a **Rust** guest SDK instead of Python. | Python needs an embedded interpreter compiled to WASM, which is a large project of its own. Rust compiles to WASM directly. Python moves to Phase 1. |
| 3 | Units | Phase 0 has no Commander. The 12-point budget buys tanks (4) and scouts (2), at most 4 of each. | The design's Phase 0 scope is tank and scout only. |
| 4 | Number formats | Engine state uses integers: positions in millimeters (i64), headings in tenths of a degree (0 to 3599), sin/cos from a generated lookup table. The host API passes i32 millimeters and tenths of a degree. The SDK converts to f32 meters and degrees. | Determinism across CPUs without floating point in the engine. Guests may use floats, because Wasmtime runs with NaN canonicalization. |
| 5 | Unit ids | Every unit has a global id that is unique in the match. `init` gives the unit its own id, and scan contacts and radio use the same ids. | Simplest to implement and to reason about. |
| 6 | Maps | Phase 0 maps are 1000 × 1000 m (the Crobots arena size) instead of 1500 m. Three maps: `open`, `pillars` and `ridge`. Maps must be point-symmetric, and team 1 spawns at the mirror image of team 0. | Smaller maps give more action in a 5-minute match with only 4 units a side. Mirroring makes every map fair. |
| 7 | Movement | Units move one at a time in id order, and a move that would overlap a wall, the arena edge or another unit is cancelled (speed drops to 0). Ids alternate between teams so neither team always moves first. Speed changes instantly, and turning is limited by turn rate. | Simple and deterministic. Acceleration and sliding along walls can come later. |
| 8 | Combat simplifications | Phase 0 turrets aim instantly, armor facing is ignored, and scan contacts have no position error. | These add depth but aren't needed to test whether coordination wins. They are tracked for Phase 1. |
| 9 | Radio | Range is measured between the sender's and receiver's positions at the start of the sending tick. Messages to dead or disabled units are dropped. A send to an enemy id or to oneself fails with "no such teammate". The broadcast bearing leak and the fuel cost per send are left for later (the sandbox charges fuel for every host call instead). | Keeps delivery deterministic and simple. |
