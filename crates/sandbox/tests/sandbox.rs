//! Sandbox tests with hand-written WAT bots.

use std::sync::Arc;
use supremacy_engine::*;
use supremacy_sandbox::*;

fn program(wat: &str) -> Arc<BotProgram> {
    BotProgram::new(&engine().unwrap(), wat.as_bytes()).unwrap()
}

/// Runs `a` (one tank) against an idle tank for `ticks` ticks.
fn run(a: &Arc<BotProgram>, b: &Arc<BotProgram>, units: usize, ticks: u64) -> (World, Vec<Frame>) {
    let mk = |p: &Arc<BotProgram>| -> Vec<(UnitKind, Box<dyn Brain>)> {
        (0..units)
            .map(|_| {
                (
                    UnitKind::Tank,
                    Box::new(p.brain().unwrap()) as Box<dyn Brain>,
                )
            })
            .collect()
    };
    let mut w = World::new(
        Map::open(1000),
        [
            TeamSetup {
                name: "a".into(),
                units: mk(a),
            },
            TeamSetup {
                name: "b".into(),
                units: mk(b),
            },
        ],
        3,
        Config::default(),
    );
    let frames = (0..ticks).map(|_| w.step()).collect();
    (w, frames)
}

const IDLE: &str = r#"(module (memory (export "memory") 1) (func (export "sup_tick")))"#;

fn logs(frames: &[Frame], unit: u32) -> Vec<String> {
    frames
        .iter()
        .flat_map(|f| &f.events)
        .filter_map(|e| match e {
            Event::Log { unit: u, text } if *u == unit => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn bot_reads_state_and_drives() {
    // Logs "init" once, then drives north at full speed.
    let p = program(
        r#"(module
          (import "sup" "drive" (func $drive (param i32 i32)))
          (import "sup" "log" (func $log (param i32 i32)))
          (import "sup" "me_kind" (func $kind (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "init")
          (func (export "sup_init") (param i32 i32 i32)
            ;; kind arrives as the first parameter and matches me_kind
            (if (i32.eq (local.get 0) (call $kind)) (then (call $log (i32.const 0) (i32.const 4)))))
          (func (export "sup_tick") (call $drive (i32.const 900) (i32.const 1000000))))"#,
    );
    let (w, frames) = run(&p, &program(IDLE), 1, 100);
    assert_eq!(logs(&frames, 0), ["init"]);
    assert_eq!(w.unit(0).heading, 900);
    assert!(w.unit(0).speed == UnitKind::Tank.stats().speed);
}

#[test]
fn running_out_of_fuel_ends_the_turn_but_keeps_intents() {
    // Drives, then spins forever. Every tick runs out of fuel; it is not a crash.
    let p = program(
        r#"(module
          (import "sup" "drive" (func $drive (param i32 i32)))
          (memory (export "memory") 1)
          (func (export "sup_tick")
            (call $drive (i32.const 0) (i32.const 500))
            (loop $l (br $l))))"#,
    );
    let (w, frames) = run(&p, &program(IDLE), 1, 50);
    assert!(
        frames
            .iter()
            .flat_map(|f| &f.events)
            .all(|e| !matches!(e, Event::Crash { .. }))
    );
    assert_eq!(w.unit(0).speed, 500);
}

#[test]
fn trap_disables_then_restarts() {
    // Logs "init" on every start, then traps on its third tick.
    let p = program(
        r#"(module
          (import "sup" "log" (func $log (param i32 i32)))
          (import "sup" "drive" (func $drive (param i32 i32)))
          (memory (export "memory") 1)
          (global $n (mut i32) (i32.const 0))
          (data (i32.const 0) "init")
          (func (export "sup_init") (param i32 i32 i32) (call $log (i32.const 0) (i32.const 4)))
          (func (export "sup_tick")
            (call $drive (i32.const 0) (i32.const 500))
            (global.set $n (i32.add (global.get $n) (i32.const 1)))
            (if (i32.eq (global.get $n) (i32.const 3)) (then unreachable))))"#,
    );
    let (_, frames) = run(&p, &program(IDLE), 1, 100);
    let crashes: Vec<u64> = frames
        .iter()
        .filter(|f| {
            f.events
                .iter()
                .any(|e| matches!(e, Event::Crash { unit: 0, .. }))
        })
        .map(|f| f.tick)
        .collect();
    // Crash on tick 3 (frame tick 3 = after the 3rd step), restart 60 ticks later,
    // crash again 3 ticks after that (globals were reset).
    assert_eq!(crashes, [3, 3 + 60 + 2]);
    assert_eq!(logs(&frames, 0), ["init", "init"]);
    let disabled = frames.iter().find(|f| f.tick == 30).unwrap();
    assert!(disabled.units[0].disabled);
}

#[test]
fn memory_is_capped() {
    // Tries to grow memory to 32 MB; logs "denied" if the grow fails.
    let p = program(
        r#"(module
          (import "sup" "log" (func $log (param i32 i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "denied")
          (func (export "sup_tick")
            (if (i32.eq (memory.grow (i32.const 512)) (i32.const -1))
              (then (call $log (i32.const 0) (i32.const 6))))))"#,
    );
    let (_, frames) = run(&p, &program(IDLE), 1, 1);
    assert_eq!(logs(&frames, 0), ["denied"]);
}

#[test]
fn radio_messages_arrive_in_guest_memory() {
    // Every unit broadcasts "ping" on tick 0 and logs whatever it receives.
    let p = program(
        r#"(module
          (import "sup" "broadcast" (func $bc (param i32 i32) (result i32)))
          (import "sup" "log" (func $log (param i32 i32)))
          (import "sup" "tick" (func $tick (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "ping")
          (func (export "sup_msg_buf") (result i32) (i32.const 100))
          (func (export "sup_on_message") (param i32 i32) (call $log (i32.const 100) (local.get 1)))
          (func (export "sup_tick")
            (if (i32.eqz (call $tick)) (then (drop (call $bc (i32.const 0) (i32.const 4)))))))"#,
    );
    let (_, frames) = run(&p, &program(IDLE), 2, 3);
    // Units 0 and 2 are teammates; spawn slots are within radio range.
    assert_eq!(logs(&frames, 0), ["ping"]);
    assert_eq!(logs(&frames, 2), ["ping"]);
}

#[test]
fn scan_writes_contacts() {
    // Scans all around into address 200 and logs the raw 16-byte contact
    // count as a single letter ('a' + count).
    let p = program(
        r#"(module
          (import "sup" "scan" (func $scan (param i32 i32 i32 i32) (result i32)))
          (import "sup" "log" (func $log (param i32 i32)))
          (memory (export "memory") 1)
          (func (export "sup_tick")
            (i32.store8 (i32.const 0) (i32.add (i32.const 97) (call $scan (i32.const 0) (i32.const 3600) (i32.const 200) (i32.const 8))))
            (call $log (i32.const 0) (i32.const 1))))"#,
    );
    let (_, frames) = run(&p, &program(IDLE), 2, 1);
    // A tank's sensor arc is 90 degrees and 150 m; it sees its teammate at most.
    let l = logs(&frames, 0);
    assert_eq!(l.len(), 1);
    assert!(l[0] == "a" || l[0] == "b", "{l:?}");
}

#[test]
fn unknown_imports_and_missing_exports_are_rejected() {
    let e = engine().unwrap();
    let bad_import = r#"(module (import "wasi" "fd_write" (func)) (memory (export "memory") 1) (func (export "sup_tick")))"#;
    assert!(BotProgram::new(&e, bad_import.as_bytes()).is_err());
    let no_tick = r#"(module (memory (export "memory") 1))"#;
    assert!(BotProgram::new(&e, no_tick.as_bytes()).is_err());
}

#[test]
fn artillery_lobs_through_the_sandbox() {
    // Lobs at a point 300 m east of itself every tick; logs "ok" when queued.
    let p = program(
        r#"(module
          (import "sup" "lob" (func $lob (param i32 i32) (result i32)))
          (import "sup" "me_x" (func $x (result i32)))
          (import "sup" "me_y" (func $y (result i32)))
          (import "sup" "log" (func $log (param i32 i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "ok")
          (func (export "sup_tick")
            (if (call $lob (i32.add (call $x) (i32.const 300000)) (call $y))
              (then (call $log (i32.const 0) (i32.const 2))))))"#,
    );
    let mut w = World::new(
        Map::open(1000),
        [
            TeamSetup {
                name: "a".into(),
                units: vec![(
                    UnitKind::Artillery,
                    Box::new(p.brain().unwrap()) as Box<dyn Brain>,
                )],
            },
            TeamSetup {
                name: "b".into(),
                units: vec![(
                    UnitKind::Tank,
                    Box::new(program(IDLE).brain().unwrap()) as Box<dyn Brain>,
                )],
            },
        ],
        3,
        Config::default(),
    );
    let frames: Vec<Frame> = (0..130).map(|_| w.step()).collect();
    // Queued on the first tick and again once the 5 s reload is over.
    assert_eq!(logs(&frames, 0).len(), 2);
    let blasts = frames
        .iter()
        .flat_map(|f| &f.events)
        .filter(|e| matches!(e, Event::Blast { .. }))
        .count();
    assert_eq!(blasts, 1, "the second shell is still in the air");
}
