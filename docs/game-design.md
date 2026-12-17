# Supremacy — Game design document

Draft of December 14, 2026

## Vision

Supremacy is a programming game. Players write code for a squad of different robots, then watch them fight on their own. Once a match starts, no human touches the controls.

Crobots gave every player one tank. Supremacy gives every player a team: scouts that see far, artillery that cannot see at all, and engineers that repair and build. The skill moves from tuning one tank to designing a team that works together. That means splitting roles, sharing information, and adapting when a teammate dies.

**One-line pitch:** Program a robot squad, send it into the arena, and watch your code fight someone else's.

**Target players:**

- Programmers who like competitive puzzles, such as Screeps, Battlecode, Robocode and Advent of Code fans.
- Students and teachers using it to learn programming, AI and distributed systems.
- Spectators who enjoy watching tournaments and replays, even if they never write a bot.

## Lineage: from Crobots to Supremacy

Supremacy keeps what made Crobots fun: a small, fixed API and battles decided entirely by code. It adds teams, distinct unit types and communication.

Crobots (Tom Poindexter, 1985) gave each robot a 1000 m arena, a few primitives (`scan`, `cannon`, `drive`, `damage`, `speed`, `loc_x`/`loc_y`) and a subset of C that ran in a virtual machine. Up to four robots fought free-for-all. A small API meant anyone could write a bot in an afternoon. The depth came from how those few calls combined.

| Aspect | Crobots | Supremacy |
| --- | --- | --- |
| Units per player | 1 tank | A squad of 3 to 12 units of several types |
| Unit variety | None | Scout, tank, artillery, engineer, drone and others |
| Information | Each robot scans for itself | Each unit senses differently and must share what it sees |
| Communication | None | Radio messages with range, bandwidth and jamming |
| Language | A subset of C on a custom VM | Several languages compiled to WebAssembly, run in a sandbox |
| Arena | Empty square with walls | Terrain, obstacles, cover, objectives |
| Fairness | Instruction-count time slicing | Fixed fuel per tick for each unit, deterministic simulation |
| Watching | ASCII screen | Web viewer, replays, debug overlays |

**Keep:** a small API, no human input once the match starts, deterministic outcomes, and a short path from a blank file to a working bot.

**Change:** add teams and roles, put a price on information, and make the setup something people can watch.

## Design pillars

Every feature has to support at least one of these five pillars. Any feature that works against one gets cut.

1. **Teamwork beats individual strength.** No single unit type should win alone. Each role covers another role's weak spot, so a well-coordinated squad beats a squad of stronger units that act alone.
2. **Information is a resource.** Units only know what they sense or what teammates tell them. Radio has a range, a bandwidth limit and a cost. Seeing the enemy, and stopping them from seeing you, is half the game.
3. **Easy to start, hard to master.** A first bot fits in 20 lines. The best bots use formations, roles that change mid-match, and code shared across unit types.
4. **Deterministic and fair.** The same code, seed and map always give the same match. Compute time is capped per unit per tick, so a faster server never decides a result.
5. **Fun to watch.** Matches last 2 to 5 minutes. Replays show what each unit sees and says, so viewers can follow the plan as it plays out.

## Unit roster

The launch roster has six unit types. Each one is clearly good at one job and clearly bad at another. The numbers below are starting values for balance testing, not final.

| Unit | Role | Cost (pts) | HP | Speed (m/s) | Sensor range (m) | Weapon | Weakness |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Scout | Find the enemy, report positions | 2 | 40 | 30 | 400, 360° | Light gun, 50 m | Dies quickly when caught |
| Tank | Hold ground, absorb damage | 4 | 200 | 10 | 150, 90° cone | Cannon, 300 m, direct fire | Slow, narrow view |
| Artillery | Long-range fire on known coordinates | 5 | 80 | 6 | 80, 360° | Shell, 800 m, 2 s flight | Cannot see its own targets, must stop to fire |
| Engineer | Repair, build walls and mines | 3 | 70 | 15 | 150, 360° | None | No attack |
| Drone | Fast aerial spotting and jamming | 3 | 25 | 40 | 300 looking down, ignores walls | None, or a jammer | Limited fuel, must return to the Commander |
| Commander | Radio hub, team-wide buffs | 6 | 150 | 8 | 200, 360° | Light gun | One per team. Losing it shrinks radio range |

**How the roles depend on each other:**

- Artillery is useless without spotters. A scout or drone has to send it coordinates.
- Tanks have a narrow view and get flanked unless scouts cover their sides.
- Engineers keep tanks alive in long fights, but need protecting.
- The Commander extends radio range. Killing it first is a valid strategy, so it needs guarding.

**Shared hardware.** Every unit has a chassis (HP, speed, turn rate), a sensor (range, arc), a radio (range, bandwidth), a CPU (fuel per tick) and up to one weapon or tool. Later versions could let players build custom units from parts within a budget (see Brainstorm backlog).

## Programming model

A team is one submitted program, compiled to WebAssembly. Every unit runs its own isolated copy of it. A unit only sees what it senses and what it is told over the radio. No memory is shared across the team.

**Languages.** Bots are written in Rust, using the official Rust SDK. Other languages that compile to WASM (C, Zig, AssemblyScript and others) could follow once the game itself is proven, but none is planned for now.

**Entry points.** The engine calls a few functions the player exports:

- `init(unit_type, unit_id, team_size)` runs once, when the unit spawns.
- `tick()` runs once per simulation tick. The default rate is 20 ticks per second.
- `on_message(sender, bytes)` runs for each radio message received.
- `on_death()` is optional. It gives the unit a last chance to broadcast.

**Fuel, not wall-clock time.** Each unit gets a fixed instruction budget per tick, for example 50,000 WASM instructions. Unspent fuel does not carry over. A unit that runs out stops for the rest of that tick, and its actions so far still count. This keeps matches deterministic on any hardware and rewards efficient code.

**Actions are intents.** Calls like `move_to`, `fire_at` or `build` queue an intent. The engine resolves every unit's intents at the same moment at the end of the tick. Nobody gets an advantage from running first.

**Core API sketch:**

| Group | Calls |
| --- | --- |
| Self | `my_pos()`, `my_hp()`, `my_heading()`, `my_type()`, `my_fuel_left()` |
| Movement | `drive(heading, speed)`, `move_to(x, y)`, `stop()` |
| Sensing | `scan(direction, arc)` returns contacts. `terrain_at(x, y)`. `sense_noise()` returns a rough bearing to nearby firing |
| Combat | `aim(heading)`, `fire(range)`, `fire_at(x, y)` for artillery |
| Radio | `send(to, bytes)`, `broadcast(bytes)`, `inbox_size()` |
| Tools | `repair(target_id)`, `build(kind, x, y)`, `jam(radius)` |
| Memory | `store(key, bytes)` and `load(key)`: a few KB of private, persistent memory per unit |

**A first bot (Rust, sketch):**

```rust
fn tick(&mut self, me: &Me) {
    match me.kind {
        Kind::Scout => {
            for c in scan(me.heading, 360.0).iter().filter(|c| c.enemy) {
                broadcast(&spot(c.pos, c.kind));
            }
            self.wander(me);
        }
        Kind::Artillery => {
            if let Some(target) = self.closest_known_enemy(me.pos) {
                fire_at(target.pos);
            }
        }
        _ => {}
    }
}

fn on_message(&mut self, _from: u32, data: &[u8]) {
    if let Some((pos, kind)) = read_spot(data) {
        self.remember_enemy(pos, kind);
    }
}
```

## Coordination and communication

Units coordinate only through radio messages, which have a range, a bandwidth limit, a delay and a cost. There is no shared memory or hidden channel, so coordination is something players have to build.

**Radio rules (starting values):**

| Property | Value | Why it matters |
| --- | --- | --- |
| Range | 300 m for most units, 600 m for the Commander | Units out of range must relay messages or regroup |
| Delivery delay | 1 tick | Reports are slightly stale, so units must predict where enemies will be |
| Bandwidth | 64 bytes per message, 4 messages per unit per tick | Players must design compact protocols |
| Energy cost | Each send uses a little fuel | Chatty bots think less |
| Broadcast leak | Enemies within range sense a broadcast's bearing, but not its content | Talking can give your position away |
| Jamming | Drones can block radio inside a radius for a few seconds | Teams need to cope when messages stop arriving |

**Messages are raw bytes.** The engine never reads them, so teams design their own protocols. SDKs ship optional helpers for message encoding, relay routing and a shared map of known enemies, but none of them are required.

**Coordination patterns the design should reward:**

- **Spotter and artillery:** scouts report coordinates and artillery fires at where the target will be. This is the core combo.
- **Shared threat map:** each unit merges teammates' reports into its own map of the battlefield.
- **Leader election:** units pick a leader, and choose a new one if it dies. The Commander is the default leader, but it can be killed.
- **Relay chains:** units spread out to carry messages beyond normal range.
- **Role switching:** a scout turns into a decoy when the tank line breaks.
- **Formations:** tanks in front, engineers behind, artillery at the back, with scouts on the flanks.

**Out of scope:** messages between teams. Bluffing by spoofing enemy radio is in the backlog.

## Arena, sensing and match rules

Matches take place on a continuous top-down 2D map, 1500 × 1500 m by default, with fixed-point coordinates rather than a grid, and with terrain that changes how units move and what they can see. Simple 2D physics keeps the simulation fast and deterministic. Height is handled as gameplay rules, not modeled in 3D.

**Terrain types:**

- **Open ground:** normal speed, no cover.
- **Rough ground:** half speed for wheeled units. Drones are not affected.
- **Forest:** blocks line of sight beyond 50 m and halves the range at which units inside are seen.
- **Walls and rock:** block movement, line of sight and direct fire. Artillery shells fly over them.
- **High ground:** adds 25% to sensor range and gives direct fire a bonus.
- **Objectives:** control points, supply caches or a flag, depending on the game mode.

**Sensing.** A unit only knows about an enemy it can see now, or one a teammate reported. Contacts at the edge of sensor range come with position error. Every shot makes noise that nearby units can hear as a rough bearing. There is no global map of enemy positions.

**Combat.** Direct-fire shells travel in a straight line and hit the first thing they meet, including friendly units. Friendly fire is always on, at full damage. Artillery shells land after a flight time and deal damage in a radius. Damage depends on armor facing: hits from the side or rear do more.

**Match flow:**

1. Both teams spawn in mirrored zones. The map and seed are revealed when the match starts.
2. `init()` runs, then ticks run at 20 per second of game time. Simulation runs faster than real time on the server.
3. The match ends when a team is wiped out, the mode's objective is met, or 6,000 ticks (5 minutes) pass.
4. On timeout, the higher score wins. Score counts surviving unit value plus objective points.

**Faults.** A unit that crashes (WASM trap) or uses too much memory is disabled for 3 seconds, then restarted with `init()`. Its persistent `store` memory survives. Code that keeps crashing still loses, but one bug does not end the match.

## Team building

Each team spends a fixed budget of 30 points on units, using the costs in the unit roster. Picking a team is part of the strategy. The same code can do well or badly depending on which units it controls.

**Rules:**

- Exactly one Commander. It costs 6 points, leaving 24 for everything else.
- At most 12 units in total.
- At most 4 of any one non-Commander type, so nobody can field 12 scouts.
- The squad is declared in a `team.toml` manifest next to the code. The engine checks the manifest before a match starts.

**Example squads within 30 points:**

| Squad | Units | Plan |
| --- | --- | --- |
| Balanced | Commander, 2 tanks, 1 artillery, 1 engineer, 2 scouts | Learn the API with every role |
| Artillery park | Commander, 2 artillery, 2 scouts, 1 drone, 1 engineer | Spot and shell from far away, avoid close fighting |
| Steamroller | Commander, 4 tanks, 1 engineer, 1 scout | Push forward with repairs, little scouting |
| Swarm | Commander, 4 scouts, 3 drones, 1 engineer | Fast, blinds and harasses the enemy, but fragile |

The cap of 4 per type, plus a Commander that must be guarded, should stop one squad from dominating. Balance passes will adjust costs, not add rules.

## Game modes and competition

The launch modes are Annihilation and King of the Hill. Both are one team against another. A ranked ladder runs matches between submitted teams nonstop.

| Mode | Win condition | What it tests | When |
| --- | --- | --- | --- |
| Annihilation | Destroy every enemy unit, or have the higher score at timeout | Basic combat and coordination | Launch |
| King of the Hill | Hold the center zone for 60 s in total | Holding ground, formations | Launch |
| Capture the Flag | Bring the enemy flag back to your base | Splitting into raiding and defending groups | Later |
| Escort | Move a slow convoy across the map, or stop it | Protecting a target, ambushes | Later |
| Free-for-all | Last team standing among 3 to 4 teams | Choosing whom to fight, when to retreat | Later |
| Fog duel | No radio allowed | Pure individual AI, a nod to Crobots | Later |

**Ladder.** Players upload a team version to the server. The server runs matches all the time and ranks teams with Glicko-2. Every ladder match picks a map from the current pool, and each pairing plays both sides of the map. Every match has a public replay. Team code always stays private: the server never publishes it, and replays contain only code hashes.

**Tournaments.** Seasons run for 8 weeks with a fixed rule set and map pool. A season ends with a bracket tournament streamed with commentary. The rules can change between seasons, for example a new unit or new radio limits, so strategies stay fresh.

**Challenges.** Single-player puzzles teach the API, for example "destroy the bunker with only artillery and one scout" or "survive 3 minutes against the house AI". They double as a tutorial.

## Player tooling

Players run the exact ladder engine locally, so a match on their machine plays out the same way as on the server. The toolkit is a single command-line program plus a web viewer.

**The `supremacy` command:**

- `supremacy new --lang rust` creates a starter team with sample code and a `team.toml`.
- `supremacy run my_team house/balanced --map ridge --seed 42` runs a local match and opens the viewer.
- `supremacy bench my_team --vs house/* -n 200` runs many matches and reports the win rate per opponent and per map.
- `supremacy submit` uploads the team to the ladder.

**Viewer and replays:**

- A timeline to scrub through, with speeds from 0.25× to 16×, and step-by-step ticks.
- Overlays that can be toggled: sensor cones, what each unit knows, radio messages drawn as lines, and shell paths.
- Click a unit to see its HP, fuel use per tick, inbox and the last 50 lines of its log.
- A `debug_draw(shape)` call lets bots draw their own markers, such as planned paths or guessed enemy positions. Only the owner sees them, and they cost no fuel.
- A replay file is just the seed plus both teams' code hashes. Anyone with the code can replay a match exactly.

**House bots.** Five built-in opponents from easy to hard, with open source code, so new players have something to beat and learn from.

## Technical architecture

One deterministic engine, written in Rust, runs every match. The CLI on a player's machine and the workers on the ladder use the same engine. Bot code reaches the engine only as WebAssembly, inside a sandbox.

![System architecture: local tools, ladder service, match engine](images/architecture.png)

Bot code flows down from the player's machine to the ladder. Every match runs in the highlighted engine, which writes results and a replay.

**Key technical choices:**

- **Determinism:** fixed-point math, a seeded random number generator, and units processed in a fixed order. No floating-point numbers in game state, so results are the same on any CPU.
- **Sandbox:** Wasmtime with fuel metering and no system access. Each unit is capped at 16 MB of memory. Bots cannot use files, the network or a clock.
- **Speed:** a 5-minute match of 6,000 ticks with 24 units should simulate in under 2 seconds on one core. This lets `bench` run hundreds of matches.
- **Replays:** stored as the seed, code hashes and a compressed event log. The viewer can jump to any point without re-running the code.
- **Viewer:** TypeScript with Canvas or WebGL, shared by the local viewer and the website.
- **Open source:** the engine, SDKs, CLI and viewer are open source, like Crobots. The project runs the official ladder server.

## Brainstorm backlog and open questions

These ideas are not part of the core game yet. Each should be tested in a prototype before it is added.

**Ideas:**

- **Build your own units:** design a unit from a chassis, a sensor, a weapon and a CPU within a points budget, instead of picking from fixed types.
- **Economy mode:** start with a few units and an engineer that collects resources and builds more during the match. This is closer to an RTS.
- **Electronic warfare:** decoy signals that look like units, fake radio traffic, and hacking an enemy unit's sensors for a few seconds.
- **Memory between matches:** a team keeps a small notebook across ladder matches against the same opponent, so it can learn their habits.
- **Asymmetric scenarios:** attacker against defender, with different budgets and goals.
- **Commander with more CPU:** the Commander gets 3× fuel, which encourages a central planner that tells other units what to do.
- **Fog duel nod to Crobots:** an "original rules" mode with one tank, no radio and the classic API.
- **Spectator predictions:** viewers predict the winner and see a live win-probability graph.
- **Teaching packs:** lesson plans that cover pathfinding, consensus algorithms and protocol design using the game.

**Decisions:**

| Question | Decision |
| --- | --- |
| One program for all unit types, or one per type? | One program per team. Each unit checks `my_type()` to decide how to act. |
| Continuous arena or grid? | Continuous 2D, with fixed-point coordinates. |
| Tick rate | 20 ticks per second of game time. |
| Is team code on the ladder public? | Always private. The server never publishes team code. |
| Friendly fire | On by default, at full damage. |
| Open source or closed? | Open source engine, SDKs, CLI and viewer. The project runs the official ladder server. |

**Open questions:**

- [ ] Is "Supremacy" the final name?

## Roadmap and MVP scope

The MVP is Phase 0 and Phase 1: a game people can download and play offline, with no server. The online ladder is built only after playtests show that coordinating a team is fun.

![Roadmap: 4 phases, 3 gates, not to scale](images/roadmap.png)

Each phase starts only after the gate before it passes. No dates are set yet.

**First milestone (Phase 0):**

- [x] Deterministic Rust engine: a 2D arena, walls, movement and direct fire.
- [x] Wasmtime sandbox with fuel metering, plus `init`, `tick` and `on_message`.
- [x] Two unit types, tank and scout, with a 12-point budget.
- [x] Radio with range, a 1-tick delay and a 64-byte limit.
- [x] A Rust SDK and two sample bots: a "lone wolf" and a "spotter pair".
- [x] A `supremacy run` command that writes a replay, and a basic viewer that plays it back.
- [x] A playtest that checks whether the spotter pair reliably beats the lone wolf. If it doesn't, coordination needs to be worth more before Phase 1.

Phase 0 is done; see `docs/implementation-plan.md` for results. Next comes Artillery, the first unit added after Phase 0.

**Left out of the MVP:** accounts, the ladder, custom units, an in-match economy and team-against-team bluffing.
