//! The match simulation: units, brains, intents and the tick loop.
//!
//! Each tick runs in phases so that no unit gains anything by running first:
//!
//! 1. Every living brain runs (`init` if needed, queued radio messages, then
//!    `tick`) against the same frozen snapshot of the world, and queues
//!    intents.
//! 2. Intents are applied: steering, firing, radio.
//! 3. Units move, shells fly, damage lands, dead units are removed.
//! 4. The match checks for an end condition.

use crate::map::Map;
use crate::math::{Rng, Vec2, angle_diff, normalize_angle, within_arc};
use crate::replay::{Event, Frame, FrameShell, FrameUnit, MatchResult, Outcome, Replay, UnitInfo};
use crate::units::TICKS_PER_SECOND;
use crate::units::{Stats, UnitKind};
use std::rc::Rc;

/// Rules that are fixed for a match.
#[derive(Clone, Debug)]
pub struct Config {
    /// The match ends with a score decision after this many ticks.
    pub max_ticks: u64,
    /// Ticks a unit stays disabled after its brain crashes.
    pub crash_penalty_ticks: u64,
    /// Radio range, mm.
    pub radio_range: i64,
    /// Largest radio message, bytes.
    pub radio_max_len: usize,
    /// Messages a unit may send per tick.
    pub radio_max_per_tick: u32,
    /// Log lines a unit may write per tick (more are dropped).
    pub log_max_per_tick: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            max_ticks: 6000,
            crash_penalty_ticks: 60,
            radio_range: 300_000,
            radio_max_len: 64,
            radio_max_per_tick: 4,
            log_max_per_tick: 8,
        }
    }
}

/// A brain failed (a WASM trap, for example). The unit is disabled and its
/// brain restarted after [`Config::crash_penalty_ticks`].
#[derive(Debug, Clone)]
pub struct Fault(pub String);

/// The program controlling one unit. The sandbox crate implements this for
/// WASM bots; tests implement it directly in Rust.
pub trait Brain {
    /// Called at the start of every tick the unit is active, before any other
    /// call in that tick (the sandbox uses it to refill fuel).
    fn begin_tick(&mut self) {}
    /// Called once when the unit spawns and again after each restart.
    fn init(&mut self, api: &mut UnitApi) -> Result<(), Fault>;
    /// Called once per radio message delivered this tick, before `tick`.
    fn on_message(&mut self, api: &mut UnitApi, from: u32, data: &[u8]) -> Result<(), Fault>;
    /// Called once per tick.
    fn tick(&mut self, api: &mut UnitApi) -> Result<(), Fault>;
    /// Throws away all brain state after a crash.
    fn reset(&mut self) -> Result<(), Fault> {
        Ok(())
    }
}

/// What everyone may know about a unit, frozen at the start of a tick.
#[derive(Clone, Debug)]
pub struct UnitPublic {
    pub id: u32,
    pub team: u8,
    pub kind: UnitKind,
    pub pos: Vec2,
    pub heading: i32,
    pub speed: i64,
    pub hp: i32,
    pub alive: bool,
    pub reload: u32,
    pub aim: i32,
}

/// The world as brains see it during one tick.
#[derive(Debug)]
pub struct Snapshot {
    pub tick: u64,
    pub map: Rc<Map>,
    pub units: Vec<UnitPublic>,
    pub team_ids: [Vec<u32>; 2],
    pub config: Rc<Config>,
}

/// Things a unit asked for during a tick; applied after every brain ran.
#[derive(Clone, Debug, Default)]
pub struct Intents {
    pub drive: Option<(i32, i64)>,
    pub aim: Option<i32>,
    pub fire: Option<i64>,
    pub lob: Option<Vec2>,
}

/// One scan contact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    pub id: u32,
    pub kind: UnitKind,
    pub pos: Vec2,
    pub heading: i32,
    pub enemy: bool,
}

/// Why a radio send was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioError {
    TooLong,
    QuotaExceeded,
    NoSuchTeammate,
}

#[derive(Clone, Debug)]
pub(crate) struct Outgoing {
    pub to: Option<u32>,
    pub data: Vec<u8>,
}

/// A brain's window into the world during one call: read the snapshot,
/// queue intents. Brains never touch the world directly.
pub struct UnitApi {
    snap: Rc<Snapshot>,
    me: usize,
    pub(crate) intents: Intents,
    pub(crate) outbox: Vec<Outgoing>,
    pub(crate) logs: Vec<String>,
    pub(crate) scans: Vec<(i32, i32, u32)>,
    pub(crate) fuel_out: bool,
    rng: Rng,
}

impl UnitApi {
    fn new(snap: Rc<Snapshot>, me: usize, rng: Rng) -> Self {
        UnitApi {
            snap,
            me,
            intents: Intents::default(),
            outbox: vec![],
            logs: vec![],
            scans: vec![],
            fuel_out: false,
            rng,
        }
    }

    pub fn me(&self) -> &UnitPublic {
        &self.snap.units[self.me]
    }

    pub fn stats(&self) -> &'static Stats {
        self.me().kind.stats()
    }

    pub fn tick(&self) -> u64 {
        self.snap.tick
    }

    pub fn arena_size(&self) -> Vec2 {
        self.snap.map.size
    }

    /// The map, including its walls. Maps are public: every bot may know them.
    pub fn map(&self) -> &Map {
        &self.snap.map
    }

    /// Ids of this unit's team, including itself, in spawn order.
    pub fn team(&self) -> &[u32] {
        &self.snap.team_ids[self.me().team as usize]
    }

    /// Steer toward `heading` (tenths of a degree) at `speed` mm per tick
    /// (clamped to the unit's top speed).
    pub fn drive(&mut self, heading: i32, speed: i64) {
        self.intents.drive = Some((normalize_angle(heading), speed.clamp(0, self.stats().speed)));
    }

    /// Point the weapon. Phase 0 turrets turn instantly.
    pub fn aim(&mut self, heading: i32) {
        self.intents.aim = Some(normalize_angle(heading));
    }

    /// Fire along the aim heading; the shell flies at most `range` mm.
    /// Returns false (and does nothing) while reloading.
    pub fn fire(&mut self, range: i64) -> bool {
        if self.me().reload > 0 || self.stats().weapon.lobbed {
            return false;
        }
        self.intents.fire = Some(range.clamp(0, self.stats().weapon.range));
        true
    }

    /// Fire a lobbed shell at `target`. It flies over walls and units and
    /// bursts there after the weapon's flight time. Returns false (and does
    /// nothing) for units without a lobbed weapon, while reloading, while
    /// moving (speed above 0 at the start of the tick), or when the target is
    /// outside the arena or the weapon's minimum and maximum range.
    pub fn lob(&mut self, target: Vec2) -> bool {
        let me = self.me();
        let w = &me.kind.stats().weapon;
        let size = self.snap.map.size;
        let inside = target.x >= 0 && target.y >= 0 && target.x <= size.x && target.y <= size.y;
        let d2 = me.pos.dist2(target);
        let in_range = d2 >= (w.min_range as i128).pow(2) && d2 <= (w.range as i128).pow(2);
        if !w.lobbed || me.reload > 0 || me.speed != 0 || !inside || !in_range {
            return false;
        }
        self.intents.lob = Some(target);
        true
    }

    /// Looks along `heading` across `arc` (both tenths of a degree; the arc is
    /// limited to the unit's sensor arc) and returns every unit within sensor
    /// range that no wall hides, nearest first.
    pub fn scan(&mut self, heading: i32, arc: i32) -> Vec<Contact> {
        let me = self.me().clone();
        let stats = me.kind.stats();
        let arc = arc.clamp(1, stats.sensor_arc);
        let range2 = (stats.sensor_range as i128).pow(2);
        let mut found: Vec<(i128, Contact)> = self
            .snap
            .units
            .iter()
            .filter(|o| o.alive && o.id != me.id)
            .filter(|o| me.pos.dist2(o.pos) <= range2)
            .filter(|o| within_arc(heading, arc / 2, o.pos - me.pos))
            .filter(|o| self.snap.map.line_of_sight(me.pos, o.pos))
            .map(|o| {
                let c = Contact {
                    id: o.id,
                    kind: o.kind,
                    pos: o.pos,
                    heading: o.heading,
                    enemy: o.team != me.team,
                };
                (me.pos.dist2(o.pos), c)
            })
            .collect();
        found.sort_by_key(|(d, c)| (*d, c.id));
        self.scans
            .push((normalize_angle(heading), arc, found.len() as u32));
        found.into_iter().map(|(_, c)| c).collect()
    }

    /// Sends `data` to one teammate. It arrives next tick if the teammate is
    /// within radio range of this unit now.
    pub fn send(&mut self, to: u32, data: &[u8]) -> Result<(), RadioError> {
        if to == self.me().id || !self.team().contains(&to) {
            return Err(RadioError::NoSuchTeammate);
        }
        self.queue(Some(to), data)
    }

    /// Sends `data` to every teammate within radio range; it arrives next tick.
    pub fn broadcast(&mut self, data: &[u8]) -> Result<(), RadioError> {
        self.queue(None, data)
    }

    fn queue(&mut self, to: Option<u32>, data: &[u8]) -> Result<(), RadioError> {
        let c = &self.snap.config;
        if data.len() > c.radio_max_len {
            return Err(RadioError::TooLong);
        }
        if self.outbox.len() >= c.radio_max_per_tick as usize {
            return Err(RadioError::QuotaExceeded);
        }
        self.outbox.push(Outgoing {
            to,
            data: data.to_vec(),
        });
        Ok(())
    }

    /// Up to `log_max_per_tick` short debug lines per tick, kept in the replay.
    pub fn log(&mut self, text: &str) {
        if self.logs.len() < self.snap.config.log_max_per_tick as usize {
            self.logs.push(text.chars().take(200).collect());
        }
    }

    /// Called by the sandbox when the brain ran out of fuel this tick.
    pub fn report_fuel_out(&mut self) {
        self.fuel_out = true;
    }

    /// A deterministic random number from this unit's own stream.
    pub fn rand(&mut self) -> u32 {
        (self.rng.next_u64() >> 32) as u32
    }
}

/// Engine-side state of a unit.
struct Unit {
    public: UnitPublic,
    desired_heading: i32,
    desired_speed: i64,
    brain: Box<dyn Brain>,
    rng: Rng,
    needs_init: bool,
    disabled_until: Option<u64>,
}

/// A shell in flight.
#[derive(Clone, Debug)]
struct Shell {
    owner: u32,
    origin: Vec2,
    heading: i32,
    traveled: i64,
    range: i64,
    speed: i64,
    damage: i32,
    lob: Option<Lob>,
}

/// The arc of a lobbed shell: it lands at `target` after `flight` ticks.
#[derive(Clone, Debug)]
struct Lob {
    target: Vec2,
    flight: u32,
    age: u32,
    blast_radius: i64,
}

impl Shell {
    /// The shell's position over the ground.
    fn pos(&self) -> Vec2 {
        match &self.lob {
            None => self.origin + Vec2::from_heading(self.heading, self.traveled),
            Some(l) => {
                let (a, f) = (l.age as i64, l.flight as i64);
                Vec2::new(
                    self.origin.x + (l.target.x - self.origin.x) * a / f,
                    self.origin.y + (l.target.y - self.origin.y) * a / f,
                )
            }
        }
    }
}

/// Distance between shell collision checks, mm. Smaller than any unit's
/// radius, so a shell cannot skip over a unit.
const SHELL_SUBSTEP: i64 = 500;

/// One side of a match.
pub struct TeamSetup {
    pub name: String,
    pub units: Vec<(UnitKind, Box<dyn Brain>)>,
}

/// A match in progress.
pub struct World {
    pub seed: u64,
    pub config: Rc<Config>,
    pub map: Rc<Map>,
    pub tick: u64,
    pub team_names: [String; 2],
    units: Vec<Unit>,
    shells: Vec<Shell>,
    /// Messages to deliver at the start of the next tick, per unit.
    inboxes: Vec<Vec<(u32, Vec<u8>)>>,
    team_ids: [Vec<u32>; 2],
    events: Vec<Event>,
    result: Option<MatchResult>,
    hash: u64,
}

/// Minimum distance between spawn points, mm.
const SPAWN_SPACING: i64 = 20_000;

impl World {
    pub fn new(map: Map, teams: [TeamSetup; 2], seed: u64, config: Config) -> World {
        let mut rng = Rng::new(seed);
        let [t0, t1] = teams;
        let team_names = [t0.name, t1.name];
        let slots = spawn_slots(&map, t0.units.len().max(t1.units.len()), &mut rng);

        // Interleave ids across teams (0 = team 0's first unit, 1 = team 1's
        // first unit, ...) so movement order favors neither team.
        let mut units = Vec::new();
        let mut team_ids = [vec![], vec![]];
        let mut lists = [t0.units.into_iter(), t1.units.into_iter()];
        loop {
            let mut any = false;
            for team in 0..2u8 {
                if let Some((kind, brain)) = lists[team as usize].next() {
                    any = true;
                    let slot = team_ids[team as usize].len();
                    let (pos, heading) = if team == 0 {
                        (slots[slot], 0)
                    } else {
                        (map.size - slots[slot], 1800)
                    };
                    let id = units.len() as u32;
                    team_ids[team as usize].push(id);
                    units.push(Unit {
                        public: UnitPublic {
                            id,
                            team,
                            kind,
                            pos,
                            heading,
                            speed: 0,
                            hp: kind.stats().max_hp,
                            alive: true,
                            reload: 0,
                            aim: heading,
                        },
                        desired_heading: heading,
                        desired_speed: 0,
                        brain,
                        rng: Rng::new(seed ^ (0xA5A5_0000_0000 + id as u64 * 0x1_0001)),
                        needs_init: true,
                        disabled_until: None,
                    });
                }
            }
            if !any {
                break;
            }
        }

        let units_len = units.len();
        World {
            seed,
            config: Rc::new(config),
            map: Rc::new(map),
            tick: 0,
            team_names,
            units,
            shells: vec![],
            inboxes: vec![vec![]; units_len],
            team_ids,
            events: vec![],
            result: None,
            hash: 0xCBF2_9CE4_8422_2325,
        }
    }

    pub fn result(&self) -> Option<&MatchResult> {
        self.result.as_ref()
    }

    pub fn units(&self) -> impl Iterator<Item = &UnitPublic> {
        self.units.iter().map(|u| &u.public)
    }

    pub fn unit(&self, id: u32) -> &UnitPublic {
        &self.units[id as usize].public
    }

    /// Packages a finished match and its frames as a replay.
    pub fn replay(&self, frames: Vec<Frame>) -> Replay {
        Replay {
            format: 1,
            seed: self.seed,
            map: (*self.map).clone(),
            teams: self.team_names.clone(),
            units: self
                .units
                .iter()
                .map(|u| {
                    let s = u.public.kind.stats();
                    UnitInfo {
                        id: u.public.id,
                        team: u.public.team,
                        kind: u.public.kind,
                        radius: s.radius,
                        sensor_range: s.sensor_range,
                        sensor_arc: s.sensor_arc,
                        max_hp: s.max_hp,
                    }
                })
                .collect(),
            ticks_per_second: TICKS_PER_SECOND,
            radio_range: self.config.radio_range,
            result: self.result.clone().expect("match is over"),
            frames,
        }
    }

    /// Moves a unit instantly. For tests and scenario setup only.
    pub fn debug_place(&mut self, id: u32, pos: Vec2, heading: i32) {
        let u = &mut self.units[id as usize];
        u.public.pos = pos;
        u.public.heading = normalize_angle(heading);
        u.public.aim = u.public.heading;
        u.desired_heading = u.public.heading;
    }

    /// Running hash of every tick's state: equal hashes mean identical matches.
    pub fn hash(&self) -> u64 {
        self.hash
    }

    fn snapshot(&self) -> Rc<Snapshot> {
        Rc::new(Snapshot {
            tick: self.tick,
            map: self.map.clone(),
            units: self.units.iter().map(|u| u.public.clone()).collect(),
            team_ids: self.team_ids.clone(),
            config: self.config.clone(),
        })
    }

    /// Runs one tick and returns its frame for the replay.
    pub fn step(&mut self) -> Frame {
        assert!(self.result.is_none(), "match is over");
        let snap = self.snapshot();
        let mut apis = self.run_brains(&snap);
        self.apply_intents(&snap, &mut apis);
        self.move_units();
        self.move_shells();
        self.resolve_deaths();
        self.tick += 1;
        let frame = self.frame();
        self.hash_frame(&frame);
        self.check_end();
        frame
    }

    /// Runs the match to the end, collecting frames.
    pub fn run(&mut self) -> Vec<Frame> {
        let mut frames = vec![self.frame()];
        while self.result.is_none() {
            frames.push(self.step());
        }
        frames
    }

    fn run_brains(&mut self, snap: &Rc<Snapshot>) -> Vec<Option<UnitApi>> {
        let mut apis = Vec::with_capacity(self.units.len());
        let mut inboxes = std::mem::replace(&mut self.inboxes, vec![vec![]; self.units.len()]);
        for i in 0..self.units.len() {
            let inbox = std::mem::take(&mut inboxes[i]);
            let tick = self.tick;
            let u = &mut self.units[i];
            if !u.public.alive {
                apis.push(None);
                continue;
            }
            if let Some(until) = u.disabled_until {
                if tick < until {
                    apis.push(None);
                    continue;
                }
                u.disabled_until = None;
                u.needs_init = true;
                if let Err(f) = u.brain.reset() {
                    self.crash(i, f);
                    apis.push(None);
                    continue;
                }
            }
            let mut api = UnitApi::new(snap.clone(), i, u.rng.clone());
            u.brain.begin_tick();
            let mut outcome = Ok(());
            if u.needs_init {
                u.needs_init = false;
                outcome = u.brain.init(&mut api);
            }
            for (from, data) in &inbox {
                if outcome.is_err() {
                    break;
                }
                outcome = u.brain.on_message(&mut api, *from, data);
            }
            if outcome.is_ok() {
                outcome = u.brain.tick(&mut api);
            }
            u.rng = api.rng.clone();
            for &(heading, arc, contacts) in &api.scans {
                self.events.push(Event::Scan {
                    unit: i as u32,
                    heading,
                    arc,
                    contacts,
                });
            }
            if api.fuel_out {
                self.events.push(Event::FuelOut { unit: i as u32 });
            }
            for text in api.logs.drain(..) {
                self.events.push(Event::Log {
                    unit: i as u32,
                    text,
                });
            }
            match outcome {
                Ok(()) => apis.push(Some(api)),
                Err(f) => {
                    self.crash(i, f);
                    apis.push(None);
                }
            }
        }
        apis
    }

    fn crash(&mut self, i: usize, f: Fault) {
        let u = &mut self.units[i];
        u.disabled_until = Some(self.tick + self.config.crash_penalty_ticks);
        u.desired_speed = 0;
        self.events.push(Event::Crash {
            unit: i as u32,
            reason: f.0,
        });
    }

    fn apply_intents(&mut self, snap: &Snapshot, apis: &mut [Option<UnitApi>]) {
        for (i, api) in apis.iter_mut().enumerate() {
            let Some(api) = api else { continue };
            self.deliver_radio(snap, i, std::mem::take(&mut api.outbox));
            let u = &mut self.units[i];
            if let Some((h, s)) = api.intents.drive {
                u.desired_heading = h;
                u.desired_speed = s;
            }
            if let Some(a) = api.intents.aim {
                u.public.aim = a;
            }
            if let Some(range) = api.intents.fire
                && u.public.reload == 0
            {
                let w = &u.public.kind.stats().weapon;
                u.public.reload = w.reload;
                self.shells.push(Shell {
                    owner: u.public.id,
                    origin: u.public.pos,
                    heading: u.public.aim,
                    traveled: 0,
                    range,
                    speed: w.shell_speed,
                    damage: w.damage,
                    lob: None,
                });
                self.events.push(Event::Shot {
                    unit: u.public.id,
                    x: u.public.pos.x,
                    y: u.public.pos.y,
                    heading: u.public.aim,
                    range,
                });
            }
            if let Some(target) = api.intents.lob
                && u.public.reload == 0
            {
                let w = &u.public.kind.stats().weapon;
                u.public.reload = w.reload;
                self.shells.push(Shell {
                    owner: u.public.id,
                    origin: u.public.pos,
                    heading: 0,
                    traveled: 0,
                    range: 0,
                    speed: 0,
                    damage: w.damage,
                    lob: Some(Lob {
                        target,
                        flight: w.flight_ticks.max(1),
                        age: 0,
                        blast_radius: w.blast_radius,
                    }),
                });
                self.events.push(Event::Lob {
                    unit: u.public.id,
                    x: u.public.pos.x,
                    y: u.public.pos.y,
                    tx: target.x,
                    ty: target.y,
                });
            }
        }
    }

    /// A lobbed shell bursts: every living unit whose edge is within the
    /// blast radius takes damage, falling linearly to 0 at the radius.
    fn blast(&mut self, owner: u32, at: Vec2, damage: i32, radius: i64) {
        self.events.push(Event::Blast {
            shooter: owner,
            x: at.x,
            y: at.y,
        });
        for u in self.units.iter_mut().filter(|u| u.public.alive) {
            let edge = (u.public.pos.dist2(at).max(0) as u128).isqrt() as i64
                - u.public.kind.stats().radius;
            let d = edge.max(0);
            if d >= radius {
                continue;
            }
            let dmg = (damage as i64 * (radius - d) / radius) as i32;
            if dmg <= 0 {
                continue;
            }
            u.public.hp -= dmg;
            self.events.push(Event::Hit {
                shooter: owner,
                target: u.public.id,
                damage: dmg,
                x: at.x,
                y: at.y,
            });
        }
    }

    /// Queues a unit's messages for teammates in range (positions as of the
    /// start of this tick). Delivery happens next tick.
    fn deliver_radio(&mut self, snap: &Snapshot, from: usize, outbox: Vec<Outgoing>) {
        let me = &snap.units[from];
        let range2 = (self.config.radio_range as i128).pow(2);
        for msg in outbox {
            let delivered: Vec<u32> = snap
                .units
                .iter()
                .filter(|o| o.alive && o.team == me.team && o.id != me.id)
                .filter(|o| msg.to.is_none_or(|t| t == o.id))
                .filter(|o| me.pos.dist2(o.pos) <= range2)
                .map(|o| o.id)
                .collect();
            for &r in &delivered {
                self.inboxes[r as usize].push((me.id, msg.data.clone()));
            }
            self.events.push(Event::Radio {
                from: me.id,
                to: msg.to,
                len: msg.data.len() as u32,
                delivered,
            });
        }
    }

    /// Advances shells in small steps. A shell stops at the first wall, arena
    /// edge or unit (other than its shooter) it touches, friend or foe.
    fn move_shells(&mut self) {
        let mut shells = std::mem::take(&mut self.shells);
        let mut blasts = vec![];
        shells.retain_mut(|s| {
            if let Some(l) = &mut s.lob {
                // A shell fired this tick moves this tick too, so it bursts
                // `flight` ticks after the one it was fired on.
                l.age += 1;
                if l.age > l.flight {
                    blasts.push((s.owner, l.target, s.damage, l.blast_radius));
                    return false;
                }
                return true;
            }
            let end = (s.traveled + s.speed).min(s.range);
            while s.traveled < end {
                s.traveled = (s.traveled + SHELL_SUBSTEP).min(end);
                let p = s.pos();
                let outside = p.x < 0 || p.y < 0 || p.x > self.map.size.x || p.y > self.map.size.y;
                if outside || self.map.walls.iter().any(|w| w.contains(p)) {
                    self.events.push(Event::ShellEnd { x: p.x, y: p.y });
                    return false;
                }
                let hit = self
                    .units
                    .iter()
                    .filter(|u| u.public.alive && u.public.id != s.owner)
                    .map(|u| {
                        (
                            p.dist2(u.public.pos),
                            u.public.id,
                            u.public.kind.stats().radius,
                        )
                    })
                    .filter(|&(d2, _, r)| d2 <= (r as i128) * (r as i128))
                    .min();
                if let Some((_, target, _)) = hit {
                    self.units[target as usize].public.hp -= s.damage;
                    self.events.push(Event::Hit {
                        shooter: s.owner,
                        target,
                        damage: s.damage,
                        x: p.x,
                        y: p.y,
                    });
                    return false;
                }
            }
            if s.traveled >= s.range {
                let p = s.pos();
                self.events.push(Event::ShellEnd { x: p.x, y: p.y });
                return false;
            }
            true
        });
        self.shells = shells;
        for (owner, at, damage, radius) in blasts {
            self.blast(owner, at, damage, radius);
        }
    }

    /// Removes units with no HP left and counts down reloads. Units that die
    /// in a tick still block shells for the rest of that tick.
    fn resolve_deaths(&mut self) {
        for u in &mut self.units {
            if u.public.alive && u.public.hp <= 0 {
                u.public.hp = 0;
                u.public.alive = false;
                u.public.speed = 0;
                self.events.push(Event::Death { unit: u.public.id });
            }
            u.public.reload = u.public.reload.saturating_sub(1);
        }
    }

    fn move_units(&mut self) {
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if !u.public.alive {
                continue;
            }
            let stats = u.public.kind.stats();
            let disabled = u.disabled_until.is_some();
            let turn = angle_diff(u.public.heading, u.desired_heading)
                .clamp(-stats.turn_rate, stats.turn_rate);
            let heading = normalize_angle(u.public.heading + if disabled { 0 } else { turn });
            let speed = if disabled {
                0
            } else {
                u.desired_speed.min(stats.speed)
            };
            let target = u.public.pos + Vec2::from_heading(heading, speed);
            let blocked = speed > 0
                && (!self.map.is_free(target, stats.radius)
                    || self.overlaps_unit(i, target, stats.radius));
            let u = &mut self.units[i];
            u.public.heading = heading;
            if blocked {
                u.public.speed = 0;
            } else {
                u.public.pos = target;
                u.public.speed = speed;
            }
        }
    }

    fn overlaps_unit(&self, me: usize, pos: Vec2, r: i64) -> bool {
        self.units.iter().enumerate().any(|(j, o)| {
            if j == me || !o.public.alive {
                return false;
            }
            let rr = (r + o.public.kind.stats().radius) as i128;
            pos.dist2(o.public.pos) < rr * rr
        })
    }

    fn frame(&mut self) -> Frame {
        Frame {
            tick: self.tick,
            units: self
                .units
                .iter()
                .map(|u| FrameUnit {
                    id: u.public.id,
                    x: u.public.pos.x,
                    y: u.public.pos.y,
                    heading: u.public.heading,
                    aim: u.public.aim,
                    hp: u.public.hp,
                    alive: u.public.alive,
                    disabled: u.disabled_until.is_some(),
                })
                .collect(),
            shells: self
                .shells
                .iter()
                .map(|s| {
                    let p = s.pos();
                    FrameShell {
                        x: p.x,
                        y: p.y,
                        heading: s.heading,
                        target: s.lob.as_ref().map(|l| [l.target.x, l.target.y]),
                    }
                })
                .collect(),
            events: std::mem::take(&mut self.events),
        }
    }

    fn hash_frame(&mut self, f: &Frame) {
        let mut h = self.hash;
        let mut mix = |v: i64| {
            for b in v.to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01B3);
            }
        };
        mix(f.tick as i64);
        for u in &f.units {
            for v in [
                u.id as i64,
                u.x,
                u.y,
                u.heading as i64,
                u.aim as i64,
                u.hp as i64,
                u.alive as i64,
            ] {
                mix(v);
            }
        }
        for s in &f.shells {
            for v in [s.x, s.y, s.heading as i64] {
                mix(v);
            }
            if let Some([tx, ty]) = s.target {
                mix(tx);
                mix(ty);
            }
        }
        self.hash = h;
    }

    fn alive_on(&self, team: u8) -> usize {
        self.units
            .iter()
            .filter(|u| u.public.alive && u.public.team == team)
            .count()
    }

    /// Score of a team: each surviving unit is worth its cost scaled by the
    /// fraction of HP it has left (cost 4 at full HP = 4000 points).
    pub fn score(&self, team: u8) -> i64 {
        self.units
            .iter()
            .filter(|u| u.public.alive && u.public.team == team)
            .map(|u| {
                let s = u.public.kind.stats();
                s.cost as i64 * 1000 * u.public.hp as i64 / s.max_hp as i64
            })
            .sum()
    }

    fn check_end(&mut self) {
        let (a, b) = (self.alive_on(0), self.alive_on(1));
        let outcome = if a == 0 && b == 0 {
            Some(Outcome::Draw)
        } else if b == 0 {
            Some(Outcome::Win(0))
        } else if a == 0 {
            Some(Outcome::Win(1))
        } else if self.tick >= self.config.max_ticks {
            let (s0, s1) = (self.score(0), self.score(1));
            Some(match s0.cmp(&s1) {
                std::cmp::Ordering::Greater => Outcome::Win(0),
                std::cmp::Ordering::Less => Outcome::Win(1),
                std::cmp::Ordering::Equal => Outcome::Draw,
            })
        } else {
            None
        };
        if let Some(outcome) = outcome {
            self.result = Some(MatchResult {
                outcome,
                ticks: self.tick,
                scores: [self.score(0), self.score(1)],
                timeout: a > 0 && b > 0,
                hash: format!("{:016x}", self.hash),
            });
        }
    }
}

/// Spawn points for team 0, at least [`SPAWN_SPACING`] apart, inside the
/// spawn zone. Team 1 uses their mirror images.
fn spawn_slots(map: &Map, n: usize, rng: &mut Rng) -> Vec<Vec2> {
    let z = map.spawn;
    let margin = 5_000;
    let mut slots: Vec<Vec2> = Vec::new();
    let mut attempts = 0;
    while slots.len() < n {
        attempts += 1;
        let p = Vec2::new(
            rng.range(z.min.x + margin, z.max.x - margin),
            rng.range(z.min.y + margin, z.max.y - margin),
        );
        let spaced = slots
            .iter()
            .all(|s| s.dist2(p) >= (SPAWN_SPACING as i128).pow(2));
        if (spaced || attempts > 10_000) && map.is_free(p, margin) {
            slots.push(p);
        }
    }
    slots
}
