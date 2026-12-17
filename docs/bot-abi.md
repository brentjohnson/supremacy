# Bot ABI (Phase 0)

A bot is a WebAssembly module with no WASI. Every unit runs its own instance of the team's module. Most bot authors use an SDK (`sdk/rust`) and never touch this layer directly.

## Units of measure

| Quantity | Unit |
| --- | --- |
| Position, distance, range | millimeters (i32) |
| Heading, arc | tenths of a degree, 0 = east, counterclockwise, 0 to 3599 |
| Speed | millimeters per tick |
| Time | ticks, 20 per second |

## Exports

| Export | Signature | Required | Called |
| --- | --- | --- | --- |
| `memory` | memory | yes | |
| `sup_tick` | `() -> ()` | yes | once per tick |
| `sup_init` | `(kind, id, team_size: i32) -> ()` | no | at spawn and after each restart |
| `sup_on_message` | `(from, len: i32) -> ()` | no | once per message received, before `sup_tick` |
| `sup_msg_buf` | `() -> i32` | with `sup_on_message` | once per instance; returns the address of a 64-byte buffer the host writes each message into |

Unit kinds: 1 = tank, 2 = scout, 3 = artillery.

## Imports (module `sup`)

| Import | Signature | Notes |
| --- | --- | --- |
| `me_id`, `me_kind`, `me_x`, `me_y`, `me_heading`, `me_speed`, `me_hp`, `me_reload` | `() -> i32` | This unit's state at the start of the tick. `me_reload` is ticks until the weapon can fire. |
| `tick` | `() -> i32` | Current tick, starting at 0. |
| `arena_w`, `arena_h` | `() -> i32` | Arena size. |
| `team_size` | `() -> i32` | Units on this team, including dead ones. |
| `team_member` | `(i: i32) -> i32` | Id of the team's i-th unit, or -1. |
| `drive` | `(heading, speed: i32)` | Steer toward a heading at a speed (clamped to top speed). Turning is limited by turn rate. |
| `aim` | `(heading: i32)` | Point the weapon. |
| `fire` | `(range: i32) -> i32` | Fire along the aim heading. Returns 1 if the shot is queued, 0 while reloading or for artillery (which can only lob). |
| `lob` | `(x, y: i32) -> i32` | Artillery only: fire a shell at the point (x, y) in mm. It flies over walls and units and bursts 2 s later, damaging every unit within 12 m of the point (40 at the center, falling to 0), friends included. Returns 1 if queued; 0 for other kinds, while reloading, while moving (speed above 0 at the start of the tick), outside the arena, or closer than 100 m or farther than 800 m. |
| `scan` | `(heading, arc, out, max: i32) -> i32` | Writes up to `max` contacts to `out`, nearest first, and returns how many were found. |
| `send` | `(to, ptr, len: i32) -> i32` | Message one teammate. |
| `broadcast` | `(ptr, len: i32) -> i32` | Message all teammates in range. |
| `log` | `(ptr, len: i32)` | A debug line (UTF-8, up to 256 bytes) recorded in the replay. |
| `rand` | `() -> i32` | Deterministic random bits from this unit's own stream. |
| `fuel_left` | `() -> i32` | Fuel left for this tick. Running out mid-call can leave a bot's memory half-updated (for example inside the allocator), so check before expensive work. |
| `wall_count` | `() -> i32` | Number of walls on the map. Maps are public knowledge. |
| `wall` | `(i, out: i32) -> i32` | Writes wall i as four i32 values (x0, y0, x1, y1) to `out`. Returns 0, or -1 if there is no such wall. |

Radio results: 0 = queued, -1 = too long (over 64 bytes), -2 = more than 4 messages this tick, -3 = not a teammate.

Contact record (16 bytes, little-endian):

| Offset | Type | Field |
| --- | --- | --- |
| 0 | i32 | id |
| 4 | i32 | x |
| 8 | i32 | y |
| 12 | i16 | heading |
| 14 | u8 | kind |
| 15 | u8 | 1 if enemy |

## Limits

- **Fuel:** 50,000 per tick (about one per WASM instruction) shared by `sup_on_message` and `sup_tick`. Every host call costs 20 more, and `scan` costs 520. Running out ends the unit's turn for that tick. Whatever it queued so far still happens. `sup_init` gets 1,000,000.
- **Memory:** 16 MB. `memory.grow` past that fails.
- **Crashes:** any trap other than running out of fuel disables the unit for 60 ticks (3 seconds). The instance is then thrown away, and a fresh one runs `sup_init`.
- **Determinism:** NaN results are canonicalized, so floating-point math inside a bot is deterministic too.
