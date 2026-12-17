# Your first bot

This walkthrough takes about 20 minutes. You'll create a bot from the starter, watch it fight, measure it, and make one change that turns it from an average bot into a strong one.

A bot is one program that drives every unit in your squad. The game calls it once per unit every tick (20 times a second of game time), and the units fight on their own. Units can only coordinate by radio.

## 1. Set up

You need [Rust](https://rustup.rs) installed with rustup. Clone the repository, build the sample bots and the `supremacy` tool, and put the tool on your `PATH`:

```sh
git clone https://github.com/brentjohnson/supremacy.git
cd supremacy
rustup target add wasm32-unknown-unknown
./scripts/build-bots.sh
cargo build --release
export PATH="$PWD/target/release:$PATH"
cd ..
```

The `export` lasts for this terminal only. In a new terminal, run it again from the `supremacy` folder, or call the tool by its full path.

## 2. Create a bot

From the folder that holds `supremacy` (not inside it), create a bot called `my_bot`:

```sh
supremacy new my_bot
cd my_bot
```

| File | What it is |
| --- | --- |
| `src/lib.rs` | Your bot's program. It starts as the starter bot. |
| `team.toml` | Your team's name, the compiled program, and your squad. |
| `Cargo.toml` | The Rust project. It uses the SDK from your `supremacy` clone. |
| `.cargo/config.toml` | Builds for WebAssembly, which is how bots run in the game. |

Bot names use lowercase letters, digits, `-` and `_`.

## 3. Build and check

```sh
cargo build --release
supremacy check team.toml
```

`check` should print:

```
ok    team.toml: my_bot (12 points: tank, tank, scout, scout)
```

Always build from inside the bot's folder. Cargo looks for `.cargo/config.toml` in the folder you run it from, so a build started elsewhere makes a native library instead of WebAssembly, and `check` then can't find the bot.

## 4. Watch it fight

Play one match against `lone_wolf`, the sample bot that never uses its radio, and save a replay:

```sh
supremacy run team.toml ../supremacy/bots/lone_wolf/team.toml --html replay.html
```

The first line names the map, the seed and who won. Open `replay.html` in a browser (`xdg-open replay.html` on Linux, `open replay.html` on macOS).

- **Space** plays and pauses. The arrow keys step one tick, or 20 ticks with **Shift**.
- Shaded wedges are sensors, dashed lines are radio messages, and dots are shells.
- The event log on the right lists shots, hits, kills, radio messages and anything your bot logs.

Each run uses a new random seed and prints it. To watch the same match again, add `--seed <n>`. Matches are deterministic: the same bots, map and seed always play out the same way. Pick a map with `--map open`, `--map pillars` or `--map ridge`.

## 5. How the starter works

Open `src/lib.rs`. Every tick, each unit:

1. **Looks.** `scan` returns the units its sensor can see, nearest first. Tanks see 150 m across a 90° arc, so the starter sweeps their sensor around. Scouts see 400 m all around.
2. **Shares.** When a unit sees an enemy, it remembers it and broadcasts its position every 5 ticks. Teammates within 300 m hear it on the next tick in `on_message`.
3. **Shoots** at the nearest enemy it knows about, if it's in range and no teammate or wall is in the way. Units can shoot at positions their teammates report, even ones they can't see.
4. **Moves** toward that enemy until it's `keep_away` meters away, or explores when it knows of none.

These are the SDK calls you'll use most:

| Call | What it does |
| --- | --- |
| `me()` | This unit: `id`, `kind`, `pos`, `heading`, `speed`, `hp`, `reload` |
| `tick()`, `arena()` | The current tick, and the arena's size in meters |
| `scan(heading, arc)` | Units in sensor range: `id`, `kind`, `pos`, `heading`, `enemy` |
| `fire_at(pos)` | Turns the gun and fires (tanks and scouts) |
| `lob(pos)` | Fires a shell over walls at a point (artillery, standing still) |
| `broadcast(bytes)`, `send(id, bytes)` | Radio: up to 64 bytes, 4 messages per tick |
| `nav.go(&me, goal, speed, tick)` | Drives toward `goal`, routing around walls |
| `stop()`, `drive(heading, speed)` | Direct control of movement |
| `log!("...")` | A line in the replay's event log |
| `util::Writer`, `util::Reader` | Pack and unpack radio messages |
| `util::Track`, `util::lead` | Follow a moving enemy and aim ahead of it |

Distances are in meters, speeds in meters per second, and angles in degrees counterclockwise from east.

## 6. Measure it

One match proves little. `bench` plays many, on every map and from both sides:

```sh
supremacy bench team.toml ../supremacy/bots/lone_wolf/team.toml -n 50
supremacy bench team.toml ../supremacy/bots/spotter_pair/team.toml -n 50
```

The starter wins about 79% against `lone_wolf` but only about 1% against `spotter_pair`, whose scouts and tanks work closely together. The score counts a win as 1 and a draw as ½.

## 7. Your first change: fight from beyond their sight

Look at the numbers: a tank's gun reaches 300 m, but its sensor sees only 150 m. The starter's tanks drive in to 120 m, where enemy tanks can see them and shoot back. A tank 210 m away can still hit an enemy that its scouts report, while the enemy tank can't see it at all.

In `src/lib.rs`, find step 4 at the end of `tick` and change it to:

```rust
        // 4. Move. TRY: different distances per kind, or flanking.
        let keep_away = match me.kind {
            Kind::Tank => 210.0,
            Kind::Scout => 190.0,
            Kind::Artillery => 300.0,
        };
        if distance > keep_away {
            self.nav.go(&me, target, me.kind.top_speed(), now);
        } else if distance < keep_away - 50.0 {
            // Too close: back away from the target.
            let away = me.pos + (me.pos - target) * (50.0 / distance.max(1.0));
            self.nav.go(&me, away, me.kind.top_speed(), now);
        } else {
            stop();
        }
```

Tanks now hold at 210 m. Scouts hold at 190 m, where they can still see the enemy but stay out of reach of its guns. Both back off when an enemy comes closer.

Rebuild and compare it with the bot you started from, `bots/starter`, which is the same program `supremacy new` copied:

```sh
cargo build --release
supremacy league team.toml ../supremacy/bots/starter/team.toml ../supremacy/bots/lone_wolf/team.toml -n 50
```

`league` plays every pair of teams and ranks them. Your bot should now beat the starter nearly every time and `lone_wolf` about 92% of the time. Against `spotter_pair` it still loses almost every match, so there's plenty left to win.

## 8. Change your squad

Edit `squad` in `team.toml`. Squads cost at most 12 points, with up to 4 units of each kind:

| Kind | Cost | HP | Speed | Sensor | Weapon |
| --- | --- | --- | --- | --- | --- |
| Tank | 4 | 200 | 10 m/s | 150 m, 90° | 300 m, 25 damage, 1.5 s reload |
| Scout | 2 | 40 | 30 m/s | 400 m, all around | 50 m, 3 damage, 0.25 s reload |
| Artillery | 5 | 80 | 6 m/s | 80 m, all around | 100–800 m over walls, 40 damage in a 12 m blast, 5 s reload, must stand still |

For example, `squad = ["artillery", "tank", "scout"]` costs 11 points. You don't need to rebuild after changing the squad, but run `supremacy check team.toml` to make sure it fits the budget.

## 9. When things go wrong

- **Logging.** `log!("saw {} enemies", n)` adds a line to the replay's event log, tagged with the unit's id.
- **Crashes.** If your bot panics or reads memory it shouldn't, that unit is disabled for 3 seconds and then restarted with fresh memory. The replay shows the crash, and `run` and `bench` count crashes per team.
- **Fuel.** Each unit gets about 50,000 WebAssembly instructions per tick. A unit that runs out stops thinking for the rest of the tick, and the replay shows a fuel-out. Check `fuel_left()` before expensive work, and spread big jobs over several ticks.
- **Reproducing a match.** Note the seed and map from `run`, then play them again with `--seed` and `--map`.

## 10. Rules worth knowing

- Friendly fire is on: your shells hurt your own units, so check the line of fire (the starter uses `util::line_clear`).
- Radio messages take one tick to arrive and only reach teammates within 300 m.
- Walls block movement, sensors and direct fire. Artillery shells fly over them.
- A match ends when one team has no units left, or after 5 minutes (6,000 ticks). On a timeout, each surviving unit counts its cost times the share of its health left, and the higher total wins.

## Where next

Ideas to try, roughly from easiest to hardest:

- **Lead moving targets.** Keep a `util::Track` for the enemy you see and aim with `util::lead`.
- **Share more.** Send every enemy you see with its id and kind, so the whole team picks the same target and focuses fire.
- **Keep scouts near the tanks.** The radio only reaches 300 m, so a scout that wanders off can't report.
- **Use artillery.** Scouts spot for it, and it shells reported positions from far behind the line.

Read `bots/spotter_pair/src/lib.rs` to see one way to do all of these. The [bot ABI](bot-abi.md) documents the raw interface, and the [game design](game-design.md) describes where the game is heading.
