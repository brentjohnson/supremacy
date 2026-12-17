//! Replay data: one frame per tick plus the match result. Serialized as JSON
//! by the CLI and read by the viewer.

use crate::map::Map;
use crate::units::UnitKind;
use serde::{Deserialize, Serialize};

/// Something that happened during a tick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// A unit fired a shell.
    Shot {
        unit: u32,
        x: i64,
        y: i64,
        heading: i32,
        range: i64,
    },
    /// A shell hit a unit.
    Hit {
        shooter: u32,
        target: u32,
        damage: i32,
        x: i64,
        y: i64,
    },
    /// An artillery unit lobbed a shell at (tx, ty).
    Lob {
        unit: u32,
        x: i64,
        y: i64,
        tx: i64,
        ty: i64,
    },
    /// A lobbed shell burst at (x, y). Each unit it damaged gets a `Hit`.
    Blast { shooter: u32, x: i64, y: i64 },
    /// A shell hit a wall or reached its range.
    ShellEnd { x: i64, y: i64 },
    /// A unit was destroyed.
    Death { unit: u32 },
    /// A unit scanned an arc.
    Scan {
        unit: u32,
        heading: i32,
        arc: i32,
        contacts: u32,
    },
    /// A radio message was sent. `to` is `None` for broadcasts.
    /// `delivered` lists the units that will receive it next tick.
    Radio {
        from: u32,
        to: Option<u32>,
        len: u32,
        delivered: Vec<u32>,
    },
    /// A brain crashed and its unit is disabled.
    Crash { unit: u32, reason: String },
    /// A brain used up its fuel for the tick; its turn ended early.
    FuelOut { unit: u32 },
    /// A debug line from a brain.
    Log { unit: u32, text: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameUnit {
    pub id: u32,
    pub x: i64,
    pub y: i64,
    pub heading: i32,
    pub aim: i32,
    pub hp: i32,
    pub alive: bool,
    pub disabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameShell {
    pub x: i64,
    pub y: i64,
    pub heading: i32,
    /// Landing point of a lobbed shell; absent for direct fire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<[i64; 2]>,
}

/// The state after a tick, plus the events of that tick.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Frame {
    pub tick: u64,
    pub units: Vec<FrameUnit>,
    pub shells: Vec<FrameShell>,
    pub events: Vec<Event>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The team with this index (0 or 1) won.
    Win(u8),
    Draw,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchResult {
    pub outcome: Outcome,
    pub ticks: u64,
    /// See `World::score`.
    pub scores: [i64; 2],
    /// True if the match ran out of time instead of ending in a wipeout.
    pub timeout: bool,
    /// Hash of every tick's state; equal hashes mean identical matches.
    pub hash: String,
}

/// Static facts about a unit, written once in the replay header.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UnitInfo {
    pub id: u32,
    pub team: u8,
    pub kind: UnitKind,
    pub radius: i64,
    pub sensor_range: i64,
    pub sensor_arc: i32,
    pub max_hp: i32,
}

/// A whole match, as written to disk.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Replay {
    pub format: u32,
    pub seed: u64,
    pub map: Map,
    pub teams: [String; 2],
    pub units: Vec<UnitInfo>,
    pub ticks_per_second: u32,
    pub radio_range: i64,
    pub result: MatchResult,
    pub frames: Vec<Frame>,
}
