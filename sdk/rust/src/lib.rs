//! Write Supremacy bots in Rust.
//!
//! Implement [`Bot`] and register it with [`bot!`]. Build the crate as a
//! `cdylib` for `wasm32-unknown-unknown`. Every unit runs its own copy of the
//! bot; a unit only knows what it senses and what teammates tell it.
//!
//! The SDK speaks meters, meters per second and degrees (0 = east,
//! counterclockwise). The raw ABI underneath uses millimeters and tenths of a
//! degree; see `docs/bot-abi.md`.
//!
//! ```ignore
//! use supremacy_sdk::*;
//!
//! struct Charger;
//! impl Bot for Charger {
//!     fn new(_me: &Me) -> Self { Charger }
//!     fn tick(&mut self) {
//!         let me = me();
//!         if let Some(e) = scan(me.heading, 360.0).into_iter().find(|c| c.enemy) {
//!             move_to(e.pos);
//!             fire_at(e.pos);
//!         }
//!     }
//! }
//! bot!(Charger);
//! ```

pub mod nav;
pub mod util;

use std::cell::UnsafeCell;

/// Raw host functions. Prefer the safe wrappers in this crate.
pub mod sys {
    #[link(wasm_import_module = "sup")]
    unsafe extern "C" {
        pub fn me_id() -> i32;
        pub fn me_kind() -> i32;
        pub fn me_x() -> i32;
        pub fn me_y() -> i32;
        pub fn me_heading() -> i32;
        pub fn me_speed() -> i32;
        pub fn me_hp() -> i32;
        pub fn me_reload() -> i32;
        pub fn tick() -> i32;
        pub fn arena_w() -> i32;
        pub fn arena_h() -> i32;
        pub fn team_size() -> i32;
        pub fn team_member(i: i32) -> i32;
        pub fn drive(heading: i32, speed: i32);
        pub fn aim(heading: i32);
        pub fn fire(range: i32) -> i32;
        pub fn lob(x: i32, y: i32) -> i32;
        pub fn scan(heading: i32, arc: i32, out: *mut u8, max: i32) -> i32;
        pub fn send(to: i32, ptr: *const u8, len: i32) -> i32;
        pub fn broadcast(ptr: *const u8, len: i32) -> i32;
        pub fn log(ptr: *const u8, len: i32);
        pub fn rand() -> i32;
        pub fn wall_count() -> i32;
        pub fn fuel_left() -> i32;
        pub fn wall(i: i32, out: *mut u8) -> i32;
    }
}

/// Simulation ticks per second.
pub const TICKS_PER_SECOND: f32 = 20.0;
/// Largest radio message, bytes.
pub const MAX_MESSAGE: usize = 64;
/// Radio range, meters.
pub const RADIO_RANGE: f32 = 300.0;

/// A point or offset in meters. +x is east, +y is north.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Vec2 { x, y }
    }

    /// A vector of length `len` pointing along `heading` degrees.
    pub fn from_heading(heading: f32, len: f32) -> Self {
        let r = heading.to_radians();
        Vec2::new(r.cos() * len, r.sin() * len)
    }

    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub fn dist(self, o: Vec2) -> f32 {
        (o - self).length()
    }

    /// Heading in degrees (0..360) from `self` toward `to`.
    pub fn heading_to(self, to: Vec2) -> f32 {
        let d = to - self;
        d.y.atan2(d.x).to_degrees().rem_euclid(360.0)
    }

    pub fn dot(self, o: Vec2) -> f32 {
        self.x * o.x + self.y * o.y
    }
}

impl std::ops::Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x - o.x, self.y - o.y)
    }
}

impl std::ops::Mul<f32> for Vec2 {
    type Output = Vec2;
    fn mul(self, k: f32) -> Vec2 {
        Vec2::new(self.x * k, self.y * k)
    }
}

/// Signed smallest difference `to - from` in degrees, in -180..=180.
pub fn angle_diff(from: f32, to: f32) -> f32 {
    let d = (to - from).rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Tank,
    Scout,
    /// Fires lobbed shells at points with [`lob`]; cannot use [`fire`].
    Artillery,
}

impl Kind {
    fn from_code(c: i32) -> Kind {
        match c {
            2 => Kind::Scout,
            3 => Kind::Artillery,
            _ => Kind::Tank,
        }
    }

    /// Squad budget cost, points.
    pub fn cost(self) -> u32 {
        match self {
            Kind::Tank => 4,
            Kind::Scout => 2,
            Kind::Artillery => 5,
        }
    }

    /// Top speed, m/s.
    pub fn top_speed(self) -> f32 {
        match self {
            Kind::Tank => 10.0,
            Kind::Scout => 30.0,
            Kind::Artillery => 6.0,
        }
    }

    /// Weapon range, m.
    pub fn weapon_range(self) -> f32 {
        match self {
            Kind::Tank => 300.0,
            Kind::Scout => 50.0,
            Kind::Artillery => 800.0,
        }
    }

    /// Closest a target may be, m (only artillery has a minimum).
    pub fn min_range(self) -> f32 {
        match self {
            Kind::Artillery => 100.0,
            _ => 0.0,
        }
    }

    /// Sensor range, m.
    pub fn sensor_range(self) -> f32 {
        match self {
            Kind::Tank => 150.0,
            Kind::Scout => 400.0,
            Kind::Artillery => 80.0,
        }
    }

    /// Full sensor arc, degrees.
    pub fn sensor_arc(self) -> f32 {
        match self {
            Kind::Tank => 90.0,
            Kind::Scout | Kind::Artillery => 360.0,
        }
    }

    /// Collision radius, m.
    pub fn radius(self) -> f32 {
        match self {
            Kind::Tank => 3.0,
            Kind::Scout => 1.5,
            Kind::Artillery => 2.5,
        }
    }
}

/// Seconds between firing a lobbed shell and its blast.
pub const LOB_FLIGHT: f32 = 2.0;
/// Blast radius of a lobbed shell, m, measured to the edge of a unit.
/// Damage falls from 60 at the center to 0 here, friends included.
pub const BLAST_RADIUS: f32 = 15.0;

/// Direct-fire shell speed, m/s (tank and scout).
pub const SHELL_SPEED: f32 = 150.0;

/// This unit's state at the start of the tick.
#[derive(Clone, Copy, Debug)]
pub struct Me {
    pub id: u32,
    pub kind: Kind,
    pub pos: Vec2,
    /// Degrees.
    pub heading: f32,
    /// m/s.
    pub speed: f32,
    pub hp: i32,
    /// Ticks until the weapon can fire again.
    pub reload: u32,
}

fn mm(v: i32) -> f32 {
    v as f32 / 1000.0
}

fn to_mm(m: f32) -> i32 {
    (m * 1000.0).round() as i32
}

fn to_dd(deg: f32) -> i32 {
    (deg.rem_euclid(360.0) * 10.0).round() as i32
}

pub fn me() -> Me {
    unsafe {
        Me {
            id: sys::me_id() as u32,
            kind: Kind::from_code(sys::me_kind()),
            pos: Vec2::new(mm(sys::me_x()), mm(sys::me_y())),
            heading: sys::me_heading() as f32 / 10.0,
            speed: mm(sys::me_speed()) * TICKS_PER_SECOND,
            hp: sys::me_hp(),
            reload: sys::me_reload() as u32,
        }
    }
}

/// The current tick, starting at 0.
pub fn tick() -> u32 {
    unsafe { sys::tick() as u32 }
}

/// Arena size in meters.
pub fn arena() -> Vec2 {
    unsafe { Vec2::new(mm(sys::arena_w()), mm(sys::arena_h())) }
}

/// Ids of every unit on this team (including this one and dead ones).
pub fn team() -> Vec<u32> {
    unsafe {
        (0..sys::team_size())
            .map(|i| sys::team_member(i) as u32)
            .collect()
    }
}

/// An axis-aligned rectangle in meters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }

    /// The rectangle grown by `m` on every side.
    pub fn inflate(&self, m: f32) -> Rect {
        Rect {
            min: Vec2::new(self.min.x - m, self.min.y - m),
            max: Vec2::new(self.max.x + m, self.max.y + m),
        }
    }

    /// True if the segment `a..b` touches the rectangle.
    pub fn hits_segment(&self, a: Vec2, b: Vec2) -> bool {
        // Cheap bounding-box rejection first.
        if a.x.max(b.x) < self.min.x
            || a.x.min(b.x) > self.max.x
            || a.y.max(b.y) < self.min.y
            || a.y.min(b.y) > self.max.y
        {
            return false;
        }
        let d = b - a;
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for (p, dp, min, max) in [
            (a.x, d.x, self.min.x, self.max.x),
            (a.y, d.y, self.min.y, self.max.y),
        ] {
            if dp.abs() < 1e-9 {
                if p < min || p > max {
                    return false;
                }
                continue;
            }
            let (t0, t1) = ((min - p) / dp, (max - p) / dp);
            lo = lo.max(t0.min(t1));
            hi = hi.min(t0.max(t1));
            if lo > hi {
                return false;
            }
        }
        true
    }
}

/// The map's walls. They never change during a match.
pub fn walls() -> Vec<Rect> {
    let n = unsafe { sys::wall_count() };
    (0..n)
        .filter_map(|i| {
            let mut b = [0i32; 4];
            let ok = unsafe { sys::wall(i, b.as_mut_ptr() as *mut u8) } == 0;
            ok.then(|| Rect {
                min: Vec2::new(mm(b[0]), mm(b[1])),
                max: Vec2::new(mm(b[2]), mm(b[3])),
            })
        })
        .collect()
}

/// Steer toward `heading` degrees at `speed` m/s (clamped to top speed).
pub fn drive(heading: f32, speed: f32) {
    unsafe { sys::drive(to_dd(heading), to_mm(speed.max(0.0) / TICKS_PER_SECOND)) }
}

/// Drive at full speed toward `target`, slowing down to stop on it.
pub fn move_to(target: Vec2) {
    let m = me();
    let d = m.pos.dist(target);
    let speed = (d * TICKS_PER_SECOND).min(m.kind.top_speed());
    drive(m.pos.heading_to(target), speed);
}

pub fn stop() {
    drive(me().heading, 0.0);
}

/// Point the weapon (turrets turn instantly in Phase 0).
pub fn aim(heading: f32) {
    unsafe { sys::aim(to_dd(heading)) }
}

/// Fire along the aim heading; the shell flies at most `range` meters.
/// Returns false while reloading.
pub fn fire(range: f32) -> bool {
    unsafe { sys::fire(to_mm(range.max(0.0))) == 1 }
}

/// Aim at `target` and fire a shell that stops just past it.
pub fn fire_at(target: Vec2) -> bool {
    let m = me();
    aim(m.pos.heading_to(target));
    fire(m.pos.dist(target) + 5.0)
}

/// Artillery: fire a shell at `target`. It flies over walls and units and
/// bursts [`LOB_FLIGHT`] seconds later. Returns false for other kinds, while
/// reloading, while moving (stop a tick before firing), outside the arena,
/// or outside the weapon's minimum and maximum range.
pub fn lob(target: Vec2) -> bool {
    unsafe { sys::lob(to_mm(target.x), to_mm(target.y)) == 1 }
}

/// Another unit seen by [`scan`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub id: u32,
    pub kind: Kind,
    pub pos: Vec2,
    /// Degrees.
    pub heading: f32,
    pub enemy: bool,
}

const MAX_CONTACTS: usize = 32;

/// Looks along `heading` across `arc` degrees (limited to the sensor arc) and
/// returns the units in sensor range that no wall hides, nearest first.
pub fn scan(heading: f32, arc: f32) -> Vec<Contact> {
    let mut buf = [0u8; MAX_CONTACTS * 16];
    let n = unsafe {
        sys::scan(
            to_dd(heading),
            (arc * 10.0).round() as i32,
            buf.as_mut_ptr(),
            MAX_CONTACTS as i32,
        )
    };
    let n = (n.max(0) as usize).min(MAX_CONTACTS);
    buf.as_chunks::<16>()
        .0
        .iter()
        .take(n)
        .map(|c| {
            let i32_at = |o: usize| i32::from_le_bytes([c[o], c[o + 1], c[o + 2], c[o + 3]]);
            Contact {
                id: i32_at(0) as u32,
                pos: Vec2::new(mm(i32_at(4)), mm(i32_at(8))),
                heading: i16::from_le_bytes([c[12], c[13]]) as f32 / 10.0,
                kind: Kind::from_code(c[14] as i32),
                enemy: c[15] == 1,
            }
        })
        .collect()
}

/// Why a radio message was not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioError {
    TooLong,
    QuotaExceeded,
    NotATeammate,
}

fn radio(code: i32) -> Result<(), RadioError> {
    match code {
        0 => Ok(()),
        -1 => Err(RadioError::TooLong),
        -2 => Err(RadioError::QuotaExceeded),
        _ => Err(RadioError::NotATeammate),
    }
}

/// Sends up to 64 bytes to one teammate; it arrives next tick if in range.
pub fn send(to: u32, data: &[u8]) -> Result<(), RadioError> {
    radio(unsafe { sys::send(to as i32, data.as_ptr(), data.len() as i32) })
}

/// Sends up to 64 bytes to all teammates in range; it arrives next tick.
pub fn broadcast(data: &[u8]) -> Result<(), RadioError> {
    radio(unsafe { sys::broadcast(data.as_ptr(), data.len() as i32) })
}

/// Writes a debug line into the replay.
pub fn log(text: &str) {
    unsafe { sys::log(text.as_ptr(), text.len() as i32) }
}

/// `format!`-style [`log`].
#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log(&format!($($t)*)) };
}

/// Fuel left this tick (about one per WASM instruction). Running out ends the
/// unit's turn immediately, possibly in the middle of updating memory, so
/// check this before expensive work.
pub fn fuel_left() -> u32 {
    unsafe { sys::fuel_left().max(0) as u32 }
}

/// Deterministic random bits.
pub fn rand() -> u32 {
    unsafe { sys::rand() as u32 }
}

/// Random float in `0.0..1.0`.
pub fn rand_f32() -> f32 {
    (rand() >> 8) as f32 / (1u32 << 24) as f32
}

/// A bot: one instance per unit.
pub trait Bot {
    /// Called when the unit spawns (and after a crash restart).
    fn new(me: &Me) -> Self;
    /// Called once per tick, after this tick's messages.
    fn tick(&mut self);
    /// Called for each radio message received this tick.
    fn on_message(&mut self, _from: u32, _data: &[u8]) {}
}

/// Storage for the bot instance. WASM bots are single-threaded.
#[doc(hidden)]
pub struct Slot<T>(UnsafeCell<Option<T>>);

unsafe impl<T> Sync for Slot<T> {}

impl<T> Slot<T> {
    pub const fn new() -> Self {
        Slot(UnsafeCell::new(None))
    }

    /// # Safety
    /// Only call from the single WASM thread, and never hold two results.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get(&self) -> &mut Option<T> {
        unsafe { &mut *self.0.get() }
    }
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[doc(hidden)]
pub static MSG_BUF: Slot<[u8; MAX_MESSAGE]> = Slot::new();

/// Exports the ABI entry points for a [`Bot`] type.
#[macro_export]
macro_rules! bot {
    ($t:ty) => {
        static BOT: $crate::Slot<$t> = $crate::Slot::new();

        #[unsafe(no_mangle)]
        pub extern "C" fn sup_init(_kind: i32, _id: i32, _team_size: i32) {
            let me = $crate::me();
            unsafe { *BOT.get() = Some(<$t as $crate::Bot>::new(&me)) };
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn sup_tick() {
            if let Some(b) = unsafe { BOT.get() } {
                <$t as $crate::Bot>::tick(b);
            }
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn sup_msg_buf() -> i32 {
            let buf = unsafe { $crate::MSG_BUF.get() };
            buf.get_or_insert([0u8; $crate::MAX_MESSAGE]).as_ptr() as i32
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn sup_on_message(from: i32, len: i32) {
            let data = match unsafe { $crate::MSG_BUF.get() } {
                Some(buf) => buf[..(len.max(0) as usize).min($crate::MAX_MESSAGE)].to_vec(),
                None => return,
            };
            if let Some(b) = unsafe { BOT.get() } {
                <$t as $crate::Bot>::on_message(b, from as u32, &data);
            }
        }
    };
}
