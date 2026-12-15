//! Deterministic simulation core for Supremacy.
//!
//! The engine knows nothing about WebAssembly: units are driven by
//! [`world::Brain`] implementations, which the sandbox crate provides for bots.

pub mod map;
pub mod math;
pub mod replay;
mod trig_table;
pub mod units;
pub mod world;

pub use map::{Map, Rect};
pub use math::Vec2;
pub use replay::{Event, Frame, MatchResult, Outcome, Replay};
pub use units::UnitKind;
pub use world::{Brain, Config, Contact, Fault, RadioError, TeamSetup, UnitApi, World};
