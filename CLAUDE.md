# CLAUDE.md

## Project

Supremacy is a programming game that grows out of Crobots. Players write code for a team of robot units of different types, and the units fight another team on their own. The design is in `docs/game-design.md`, and its diagrams are in `docs/images/`. Phase 0 (the prototype) is built; progress is tracked in `docs/implementation-plan.md`, and judgment calls are recorded in `docs/decisions-log.md`.

Remote: `git@github.com:brentjohnson/supremacy.git` (public).

## Layout

Three separate Cargo workspaces:

- Root workspace: `crates/engine`, `crates/sandbox`, `crates/cli` (native).
- `sdk/rust`: the bot SDK (native tests; bots compile it for WASM).
- `bots/`: sample bots, built for `wasm32-unknown-unknown` via `bots/.cargo/config.toml`.

## Commands

Rust is installed with rustup under `~/.cargo`, which is not on the default PATH. Use `PATH="$HOME/.cargo/bin:$PATH"` for cargo commands (the scripts already do).

- Build bots: `./scripts/build-bots.sh`
- Full check before committing (bots, fmt, clippy `-D warnings`, all tests): `./scripts/check.sh`
- Play a match: `./target/release/supremacy run bots/spotter_pair/team.toml bots/lone_wolf/team.toml --map pillars --html replay.html`
- Bench: `./target/release/supremacy bench <teamA.toml> <teamB.toml> -n 100`

## Conventions

- The engine is integer-only and deterministic (mm, tenths of a degree); keep floats out of `crates/engine`.
- When the bot ABI changes, update `crates/sandbox` (`ABI_IMPORTS` and linker), `sdk/rust`, and `docs/bot-abi.md` together.
- Log ambiguous design calls in `docs/decisions-log.md`.

## Git workflow

- Always work directly on the `main` branch. Do not create feature branches unless the user asks for one.
- Run `./scripts/check.sh` before each commit.
