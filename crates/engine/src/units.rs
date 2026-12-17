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
    Artillery,
}

impl UnitKind {
    pub const ALL: [UnitKind; 3] = [UnitKind::Tank, UnitKind::Scout, UnitKind::Artillery];

    /// Numeric code used across the WASM boundary.
    pub fn code(self) -> i32 {
        match self {
            UnitKind::Tank => 1,
            UnitKind::Scout => 2,
            UnitKind::Artillery => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            UnitKind::Tank => "tank",
            UnitKind::Scout => "scout",
            UnitKind::Artillery => "artillery",
        }
    }

    pub fn from_name(s: &str) -> Option<UnitKind> {
        UnitKind::ALL.into_iter().find(|k| k.name() == s)
    }

    pub fn stats(self) -> &'static Stats {
        match self {
            UnitKind::Tank => &TANK,
            UnitKind::Scout => &SCOUT,
            UnitKind::Artillery => &ARTILLERY,
        }
    }
}

/// Points a team may spend on its squad.
pub const SQUAD_BUDGET: u32 = 12;
/// Most units of one kind in a squad.
pub const MAX_PER_KIND: usize = 4;

/// Checks a squad against the budget rules and returns its cost.
pub fn check_squad(squad: &[UnitKind]) -> Result<u32, String> {
    if squad.is_empty() {
        return Err("a squad needs at least one unit".into());
    }
    for kind in UnitKind::ALL {
        let n = squad.iter().filter(|&&k| k == kind).count();
        if n > MAX_PER_KIND {
            return Err(format!(
                "{n} {}s: at most {MAX_PER_KIND} of each kind",
                kind.name()
            ));
        }
    }
    let cost: u32 = squad.iter().map(|k| k.stats().cost).sum();
    if cost > SQUAD_BUDGET {
        return Err(format!(
            "squad costs {cost} points; the budget is {SQUAD_BUDGET}"
        ));
    }
    Ok(cost)
}

#[derive(Debug)]
pub struct WeaponStats {
    /// Maximum shell travel distance, mm.
    pub range: i64,
    /// Damage of a direct hit, or at the center of a blast.
    pub damage: i32,
    /// Ticks between shots.
    pub reload: u32,
    /// Shell speed, mm per tick (direct fire only).
    pub shell_speed: i64,
    /// Lobbed weapons fire at a point with `lob`, over walls and units;
    /// direct-fire weapons fire along the aim heading with `fire`.
    pub lobbed: bool,
    /// Closest point a lobbed shell can target, mm.
    pub min_range: i64,
    /// Ticks a lobbed shell is in the air, whatever the distance.
    pub flight_ticks: u32,
    /// Blast radius of a lobbed shell, mm, measured from the blast to the
    /// edge of a unit. Damage falls linearly from full at 0 to none here.
    pub blast_radius: i64,
}

impl WeaponStats {
    const fn direct(range: i64, damage: i32, reload: u32, shell_speed: i64) -> WeaponStats {
        WeaponStats {
            range,
            damage,
            reload,
            shell_speed,
            lobbed: false,
            min_range: 0,
            flight_ticks: 0,
            blast_radius: 0,
        }
    }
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
    weapon: WeaponStats::direct(300 * M, 25, 30, 150 * M / T),
};

pub static SCOUT: Stats = Stats {
    cost: 2,
    max_hp: 40,
    speed: 30 * M / T,
    turn_rate: 1800 / TICKS_PER_SECOND as i32, // 180 degrees per second
    radius: 3 * M / 2,
    sensor_range: 400 * M,
    sensor_arc: 3600,
    weapon: WeaponStats::direct(50 * M, 3, 5, 150 * M / T),
};

pub static ARTILLERY: Stats = Stats {
    cost: 5,
    max_hp: 80,
    speed: 6 * M / T,
    turn_rate: 300 / TICKS_PER_SECOND as i32, // 30 degrees per second
    radius: 5 * M / 2,
    sensor_range: 80 * M,
    sensor_arc: 3600,
    weapon: WeaponStats {
        range: 800 * M,
        damage: 40,
        reload: 5 * TICKS_PER_SECOND,
        shell_speed: 0,
        lobbed: true,
        min_range: 100 * M,
        flight_ticks: 2 * TICKS_PER_SECOND,
        blast_radius: 12 * M,
    },
};

#[cfg(test)]
mod tests {
    use super::*;
    use UnitKind::*;

    #[test]
    fn squad_budget() {
        assert_eq!(check_squad(&[Tank, Tank, Scout, Scout]), Ok(12));
        assert_eq!(check_squad(&[Tank, Tank, Tank]), Ok(12));
        assert!(
            check_squad(&[Tank, Tank, Tank, Scout])
                .unwrap_err()
                .contains("budget")
        );
        assert!(check_squad(&[Scout; 5]).unwrap_err().contains("at most 4"));
        assert!(check_squad(&[]).is_err());
        assert_eq!(check_squad(&[Artillery, Tank, Scout]), Ok(11));
        assert_eq!(check_squad(&[Artillery, Artillery, Scout]), Ok(12));
        assert!(check_squad(&[Artillery, Artillery, Tank]).is_err());
    }
}
