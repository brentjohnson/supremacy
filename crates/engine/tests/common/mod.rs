//! Test brains and helpers shared by the engine's integration tests.
#![allow(dead_code)]

use std::cell::RefCell;
use std::rc::Rc;
use supremacy_engine::*;

/// A brain built from a closure that runs every tick.
pub struct FnBrain<F: FnMut(&mut UnitApi)>(pub F);

impl<F: FnMut(&mut UnitApi)> Brain for FnBrain<F> {
    fn init(&mut self, _: &mut UnitApi) -> Result<(), Fault> {
        Ok(())
    }
    fn on_message(&mut self, _: &mut UnitApi, _: u32, _: &[u8]) -> Result<(), Fault> {
        Ok(())
    }
    fn tick(&mut self, api: &mut UnitApi) -> Result<(), Fault> {
        (self.0)(api);
        Ok(())
    }
}

/// A brain that does nothing.
pub fn idle() -> Box<dyn Brain> {
    Box::new(FnBrain(|_| {}))
}

pub fn brain(f: impl FnMut(&mut UnitApi) + 'static) -> Box<dyn Brain> {
    Box::new(FnBrain(f))
}

pub fn team(name: &str, units: Vec<(UnitKind, Box<dyn Brain>)>) -> TeamSetup {
    TeamSetup {
        name: name.into(),
        units,
    }
}

/// Shared log of received radio messages: (tick, me, from, bytes).
pub type Inbox = Rc<RefCell<Vec<(u64, u32, u32, Vec<u8>)>>>;

/// A brain that records every radio message and runs a closure each tick.
pub struct Listener<F: FnMut(&mut UnitApi)> {
    pub inbox: Inbox,
    pub f: F,
}

impl<F: FnMut(&mut UnitApi)> Brain for Listener<F> {
    fn init(&mut self, _: &mut UnitApi) -> Result<(), Fault> {
        Ok(())
    }
    fn on_message(&mut self, api: &mut UnitApi, from: u32, data: &[u8]) -> Result<(), Fault> {
        self.inbox
            .borrow_mut()
            .push((api.tick(), api.me().id, from, data.to_vec()));
        Ok(())
    }
    fn tick(&mut self, api: &mut UnitApi) -> Result<(), Fault> {
        (self.f)(api);
        Ok(())
    }
}

/// Sets a unit's position and heading directly (tests only).
pub fn place(w: &mut World, id: u32, x_m: i64, y_m: i64, heading: i32) {
    w.debug_place(id, Vec2::new(x_m * 1000, y_m * 1000), heading);
}
