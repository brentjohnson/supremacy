# Supremacy

A programming game where you write code for a squad of robots — scouts, tanks, artillery, engineers, drones and a commander — then watch them fight another team on their own. It grows out of the classic [Crobots](https://en.wikipedia.org/wiki/Crobots), adding several unit types and radio-based coordination.

Read the [game design document](docs/game-design.md). **Phase 0**, the prototype, is playable now: a deterministic engine, a WebAssembly sandbox for bots, a Rust bot SDK, two sample bots, a command-line tool and a replay viewer. Units so far: tanks, scouts and artillery.

![Replay viewer](docs/images/viewer.png)

## Quickstart

You need [Rust](https://rustup.rs) with the WebAssembly target:

```sh
rustup target add wasm32-unknown-unknown
```

Build the sample bots and the `supremacy` tool:

```sh
./scripts/build-bots.sh
cargo build --release
```

Play one match and open the replay in a browser:

```sh
./target/release/supremacy run bots/spotter_pair/team.toml bots/lone_wolf/team.toml \
    --map pillars --html replay.html
xdg-open replay.html   # or open replay.html on macOS
```

Each run uses a new random seed and prints it; pass `--seed <n>` to replay the same match.

Compare two teams over many matches, on every map and from both sides:

```sh
./target/release/supremacy bench bots/spotter_pair/team.toml bots/lone_wolf/team.toml -n 50
```

Check that a team's squad fits the budget and its bot loads:

```sh
./target/release/supremacy check bots/lone_wolf/team.toml
```

## Write your own bot

**[Your first bot](docs/first-bot.md)** walks through it in about 20 minutes. In short, from the folder that holds your clone:

```sh
export PATH="$PWD/supremacy/target/release:$PATH"
supremacy new my_bot
cd my_bot
cargo build --release
supremacy check team.toml
supremacy bench team.toml ../supremacy/bots/lone_wolf/team.toml -n 50
```

`supremacy league a/team.toml b/team.toml c/team.toml` ranks any number of teams in a round-robin.

One program runs on every unit; each unit checks its own kind. The SDK (`sdk/rust`) has helpers for movement, aiming with lead, target tracking, radio messages and path finding around walls (`nav::Nav`). The low-level interface between bots and the engine is in [docs/bot-abi.md](docs/bot-abi.md).

## Project layout

| Path | What it is |
| --- | --- |
| `crates/engine` | Deterministic simulation: movement, sensors, combat, radio, replays |
| `crates/sandbox` | Runs bots as WebAssembly with fuel and memory limits |
| `crates/cli` | The `supremacy` command |
| `sdk/rust` | Rust SDK for writing bots |
| `bots/` | Sample bots: `lone_wolf` (no radio), `spotter_pair` (scouts spot for tanks and artillery), and `starter` (what `supremacy new` creates); `barrage` runs `spotter_pair` with an artillery squad |
| `maps/` | Arena maps: `open`, `pillars`, `ridge` |
| `viewer/` | Single-file HTML replay viewer |
| `docs/` | Design, first-bot tutorial, implementation plan, decisions log, bot ABI |

## Development

`./scripts/check.sh` builds the bots and runs formatting, lints and all tests. See the [implementation plan](docs/implementation-plan.md) for progress and the [decisions log](docs/decisions-log.md) for choices made along the way.

## License

Open source; a license file has not been chosen yet.
