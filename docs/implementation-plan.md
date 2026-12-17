# Implementation plan: Phase 0 prototype

Goal: build the Phase 0 milestone from the [game design document](game-design.md). The result is a deterministic engine, a WASM sandbox, tanks and scouts, radio, sample bots, a CLI that writes replays, a viewer, and a playtest showing whether coordination wins.

Each step lists what gets built and how it is verified. A step is checked off only when its verification passes. Each step ends with a commit and push to `main`. Assumptions made along the way are in the [decisions log](decisions-log.md).

## Repository layout

```
Cargo.toml            workspace: engine, sandbox, cli (native)
crates/engine         deterministic simulation, no WASM, no floats in game state
crates/sandbox        Wasmtime host: runs bot WASM as engine brains
crates/cli            the `supremacy` binary
sdk/rust              guest SDK crate for bots (wasm32-unknown-unknown)
bots/                 separate workspace of sample bots built to WASM
maps/                 map files (TOML)
viewer/index.html     single-file replay viewer
scripts/              build and check scripts
```

## Steps

- [x] **0. Toolchain.** Make a `wasm32-unknown-unknown` Rust target available.
  - Verify: a trivial `cdylib` compiles to a `.wasm` file.
- [x] **1. Workspace scaffold.** Cargo workspace with `engine`, `sandbox` and `cli`, plus `scripts/check.sh` (fmt, clippy, tests).
  - Verify: `scripts/check.sh` passes on the empty crates.
- [x] **2. Fixed-point math.** Integer vectors (mm), angles (tenths of a degree), sin/cos lookup table, integer square root, deterministic RNG.
  - Verify: unit tests for table accuracy against known values, `isqrt` exactness on many values, RNG reproducibility.
- [x] **3. World and movement.** Map (bounds, rectangular walls, spawn zones), tank and scout stats, intents, turn-rate-limited driving, collisions with walls, bounds and other units. Brains are a Rust trait so the engine can be tested without WASM.
  - Verify: tests that a unit reaches a target, stops at a wall, and that two runs with the same seed give identical state hashes.
- [x] **4. Sensing and combat.** `scan` with arc and range limits and wall line of sight. Direct-fire shells that hit the first unit or wall in their path, friendly fire at full damage, reload times, death, match end and timeout scoring.
  - Verify: tests that walls block sight and shells, a shell hits the nearest unit even if friendly, reload is enforced, and scoring at timeout is correct.
- [x] **5. Radio.** `send` and `broadcast` with 300 m range, 1-tick delay, 64-byte messages and 4 messages per unit per tick.
  - Verify: tests for out-of-range drops, delivery on the next tick, oversize and over-quota rejection.
- [x] **6. WASM sandbox.** Wasmtime brain: host API imports, `init`/`tick`/`on_message` exports, 50,000 fuel per tick, 16 MB memory cap, NaN canonicalization, crash handling (disabled 3 s, then restarted).
  - Verify: tests with WAT bots for fuel exhaustion (unit keeps running next tick), trap and restart, memory cap, and message delivery into guest memory.
- [x] **7. Rust SDK and sample bots.** Guest SDK with a `Bot` trait and `bot!` macro, f32 helpers in meters and degrees, plus two bots with the same squad (2 tanks, 2 scouts, 12 points): `lone_wolf` (no radio) and `spotter_pair` (scouts report, tanks fire on reports). `team.toml` manifests with budget checks.
  - Verify: both bots build to WASM, and a match between them runs to a result in a test.
- [x] **8. CLI and replays.** `supremacy run`, `supremacy bench` (parallel, both sides of the map) and `supremacy check`. JSON replay with per-tick unit state and events, plus a match hash.
  - Verify: running the same match twice gives the same hash, `check` rejects an over-budget team, and `bench` prints win rates.
- [x] **9. Viewer.** Single-file HTML canvas viewer: play/pause, speed, scrubbing, step, overlays for sensor ranges, radio messages and shells, unit list with HP. `supremacy run --html` writes a self-contained replay page.
  - Verify: a headless Chromium screenshot of an exported replay shows the arena, units and overlays, with no console errors.
- [x] **10. Playtest gate.** Bench `spotter_pair` against `lone_wolf` over 100+ matches on every map. Gate: the spotter pair wins at least 70%. If not, tune bots or rules and log why.
  - Verify: bench results recorded in this plan.
  - Result: **passed on every map.** `supremacy bench bots/spotter_pair/team.toml bots/lone_wolf/team.toml -n 100` (100 seeds, both sides, 200 matches per map):

    | Map | Wins | Draws | Losses | Timeouts | Score |
    | --- | --- | --- | --- | --- | --- |
    | open | 200 | 0 | 0 | 0 | 100.0% |
    | pillars | 198 | 0 | 2 | 6 | 99.0% |
    | ridge | 200 | 0 | 0 | 3 | 100.0% |
    | total | 598 | 0 | 2 | 9 | 99.7% |

    No crashes or fuel-outs on either team. 600 matches take 2.2 s.
  - History: the first bench passed overall (88.6%) but `pillars` scored 66.7% with 24 draws and 58 timeouts. Units got stuck on walls, and bots had no way to know where the walls were. The fix (decision #13) gave bots the map's walls and the SDK a navigator, used by **both** bots so the comparison stays fair. Two bugs found on the way: path planning ran out of fuel mid-tick and corrupted the bots' heaps (out-of-bounds traps), and old sightings sent tanks chasing positions extrapolated far past any wall. The coordination gap is still very large; a stronger radio-free house bot is worth adding before tuning unit stats.
- [x] **11. Docs.** README quickstart, CLAUDE.md build commands, final plan and log updates.
  - Verify: following the quickstart from a clean clone works.
  - Result: in a fresh clone, `build-bots.sh`, `cargo build --release`, `run --html`, `bench -n 50` (300 matches, 100%) and `check` all worked as written.

## Artillery

Decided in the 2026-12-16 decision review (log #14): Artillery is the next unit. It follows the design's roster row: long-range fire on known coordinates, unable to see its own targets, and it has to stop to fire. Starting numbers and other judgment calls are in the decisions log (#16).

- [x] **A1. Engine: artillery and lobbed shells.** New unit kind with its stats and squad cost. `lob(target)` fires a shell at a point: it fails while reloading, while the unit is moving, outside the minimum and maximum range, or for units without a lobbed weapon. The shell flies over walls and units for a fixed time, then bursts at the target and damages every unit in the blast radius, friends included, with damage falling off toward the edge. Tanks and scouts cannot lob; artillery cannot use direct fire. Replays record the shot, the blast and the shell's landing point.
  - Verify: tests that a shell clears a wall and lands at the target after the flight time, that blast damage falls off and hits friends, that `lob` is refused while moving, reloading and out of range, that other kinds cannot lob, and that squads with artillery pass the budget check.
- [x] **A2. Sandbox and ABI.** `lob(x, y)` host call and kind code 3, documented in `docs/bot-abi.md`.
  - Verify: a WAT bot fires a lobbed shell through the sandbox.
- [x] **A3. Rust SDK.** `Kind::Artillery` with its stats, `lob(pos)`, and a helper to aim where a moving target will be when the shell lands.
  - Verify: SDK unit tests.
- [x] **A4. Viewer.** Artillery units, lobbed shells with their landing point, and blasts.
  - Verify: a headless Chromium screenshot of a replay with artillery fire, no console errors.
- [x] **A5. Sample bot and playtest.** A `barrage` bot (artillery, tank and scout; scouts spot, artillery shells the reports, the tank guards the artillery). Bench it against `lone_wolf` and `spotter_pair` on every map.
  - Verify: `barrage` beats `lone_wolf` at least 70% on every map, and scores between 30% and 70% against `spotter_pair` overall, so artillery is worth having without being dominant. Results recorded here; tuning logged.
  - Result: **passed.** 100 seeds per map, both sides (200 matches per map), after tuning (decision #18):

    | Matchup | open | pillars | ridge | Overall |
    | --- | --- | --- | --- | --- |
    | `barrage` vs `lone_wolf` | 100.0% | 92.0% | 97.0% | 96.3% |
    | `barrage` vs `spotter_pair` | 53.5% | 38.0% | 53.0% | 48.2% |
    | Control: same squad run by `lone_wolf` (no radio) vs `lone_wolf` | 6.0% | 9.0% | 8.0% | 7.7% |
    | `spotter_pair` vs `lone_wolf` (unchanged) | 100.0% | 99.0% | 100.0% | 99.7% |

    No crashes or fuel-outs. With the design's starting numbers (60 damage, 4 s reload, 15 m blast) `barrage` beat `spotter_pair` 78.9%: its artillery did about 450 damage a match, nearly the enemy's whole 480 HP, because tanks holding a standoff distance are easy targets. The control shows the design's intent holds: artillery without spotters is nearly worthless. `pillars` favors the tank-heavy squad, likely because walls break up the scouts' view and radio relays.

## Your first bot

Next after Artillery (chosen 2026-12-16): make it easy for a new player to write a bot and see how it does, so playtests with human-written bots can answer whether coordinating a team is fun. Judgment calls are logged from decision #19 on.

- [x] **F1. `supremacy new`.** Creates a ready-to-build bot project: `Cargo.toml` (the SDK as a dependency, built for WebAssembly), `team.toml`, and a short, commented starter bot that scans, shoots, and shares sightings over the radio. The starter lives in the repo as `bots/starter`, so every check compiles and lints it.
  - Verify: a CLI test creates a project and checks its files; a project created outside the repo builds, passes `supremacy check`, and plays a match with no crashes or fuel-outs.
  - Result: **passed.** The CLI test checks every file, that `src/lib.rs` is `bots/starter`'s source, the SDK path, and that existing directories and bad names are refused. A project created in a scratch directory built in under a second, passed `check`, and beat `lone_wolf` 82.1% over 120 matches with no crashes or fuel-outs. A copy of the binary outside the repo fell back to the GitHub SDK, and that project built too. Starter vs sample bots (50 seeds, both sides): 78.7% against `lone_wolf`, 1.3% against `spotter_pair`.
- [x] **F2. `supremacy league`.** A round-robin between any number of teams: every pair plays a bench (every map, both sides), and teams are ranked by their average score against the others, with a head-to-head table.
  - Verify: a CLI test runs a small league; a league of the four sample teams gives results consistent with the earlier bench numbers.
  - Result: **passed.** The CLI test runs a three-team league and checks that duplicate team names are refused. `supremacy league` with the four sample teams, 50 seeds per map, both sides (1,800 matches in 6.8 s):

    | Rank | Team | Score | vs `spotter_pair` | vs `barrage` | vs `starter` | vs `lone_wolf` |
    | --- | --- | --- | --- | --- | --- | --- |
    | 1 | `spotter_pair` | 82.8% | - | 49.7% | 98.7% | 100.0% |
    | 2 | `barrage` | 82.0% | 50.3% | - | 98.0% | 97.7% |
    | 3 | `starter` | 27.3% | 1.3% | 2.0% | - | 78.7% |
    | 4 | `lone_wolf` | 7.9% | 0.0% | 2.3% | 21.3% | - |

    These agree with the step 10, A5 and F1 benches (99.7%, 48.2% and 78.7%). No crashes or fuel-outs.
- [x] **F3. Tutorial.** `docs/first-bot.md`: install, create a bot, build, check, watch a match, change the strategy, measure it with `bench` and `league`. Linked from the README.
  - Verify: following the tutorial from a clean clone works as written, including its example change.
  - Result: **passed.** In a fresh clone every command ran as written. The new bot scored 78.7% against `lone_wolf` and 1.3% against `spotter_pair`. After pasting the tutorial's change, `league` gave it 99.7% against the starter and 92.0% against `lone_wolf`, still 1.8% against `spotter_pair`. The artillery squad from step 8 passed `check` and played. The first change was chosen by measurement (decision #22).
