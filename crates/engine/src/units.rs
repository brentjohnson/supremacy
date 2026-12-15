//! Unit types and their stats.
//!
//! Units: millimeters, ticks (20 per second) and tenths of a degree.
//! The values follow the design document's roster and are starting points
//! for balance testing.

use serde::{Deserialize, Serialize};

/// Simulation ticks per second of game time.
pub const TICKS_PER_SECOND: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnitKind {
    Tank,
    Scout,
}

impl UnitKind {
    pub const ALL: [UnitKind; 2] = [UnitKind::Tank, UnitKind::Scout];

    /// Numeric code used across the WASM boundary.
    pub fn code(self) -> i32 {
        match self {
            UnitKind::Tank => 1,
            UnitKind::Scout => 2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            UnitKind::Tank => "tank",
            UnitKind::Scout => "scout",
        }
    }

    pub fn from_name(s: &str) -> Option<UnitKind> {
        UnitKind::ALL.into_iter().find(|k| k.name() == s)
    }

    pub fn stats(self) -> &'static Stats {
        match self {
            UnitKind::Tank => &TANK,
            UnitKind::Scout => &SCOUT,
        }
    }
}

#[derive(Debug)]
pub struct WeaponStats {
    /// Maximum shell travel distance, mm.
    pub range: i64,
    pub damage: i32,
    /// Ticks between shots.
    pub reload: u32,
    /// Shell speed, mm per tick.
    pub shell_speed: i64,
}

#[derive(Debug)]
pub struct Stats {
    /// Squad budget cost in points.
    pub cost: u32,
    pub max_hp: i32,
    /// Top speed, mm per tick.
    pub speed: i64,
    /// Maximum turn per tick, tenths of a degree.
    pub turn_rate: i32,
    /// Collision radius, mm.
    pub radius: i64,
    /// Sensor range, mm.
    pub sensor_range: i64,
    /// Full sensor arc, tenths of a degree (3600 = all around).
    pub sensor_arc: i32,
    pub weapon: WeaponStats,
}

const M: i64 = 1000;
const T: i64 = TICKS_PER_SECOND as i64;

pub static TANK: Stats = Stats {
    cost: 4,
    max_hp: 200,
    speed: 10 * M / T,
    turn_rate: 450 / TICKS_PER_SECOND as i32 + 1, // ~45 degrees per second
    radius: 3 * M,
    sensor_range: 150 * M,
    sensor_arc: 900,
    weapon: WeaponStats {
        range: 300 * M,
        damage: 25,
        reload: 30,
        shell_speed: 150 * M / T,
    },
};

pub static SCOUT: Stats = Stats {
    cost: 2,
    max_hp: 40,
    speed: 30 * M / T,
    turn_rate: 1800 / TICKS_PER_SECOND as i32, // 180 degrees per second
    radius: 3 * M / 2,
    sensor_range: 400 * M,
    sensor_arc: 3600,
    weapon: WeaponStats {
        range: 50 * M,
        damage: 3,
        reload: 5,
        shell_speed: 150 * M / T,
    },
};
