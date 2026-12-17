mod common;
use common::*;
use std::cell::RefCell;
use std::rc::Rc;
use supremacy_engine::*;

const M: i64 = 1000;

fn walled() -> Map {
    Map::from_toml("name='w'\nsize=[1000,1000]\nspawn=[50,300,200,700]\nwalls=[[480,600,520,640],[480,360,520,400]]").unwrap()
}

/// Team 0: an artillery unit running `gun` plus a scout, team 1: two idle
/// scouts. Ids: 0 = artillery, 2 = friendly scout, 1 and 3 = enemies.
fn world(map: Map, gun: Box<dyn Brain>) -> World {
    World::new(
        map,
        [
            team(
                "a",
                vec![(UnitKind::Artillery, gun), (UnitKind::Scout, idle())],
            ),
            team(
                "b",
                vec![(UnitKind::Scout, idle()), (UnitKind::Tank, idle())],
            ),
        ],
        1,
        Config::default(),
    )
}

/// Fires at `target` (meters) whenever it can; records each `lob` result.
fn lobber(x: i64, y: i64, results: Rc<RefCell<Vec<bool>>>) -> Box<dyn Brain> {
    brain(move |api| {
        let ok = api.lob(Vec2::new(x * M, y * M));
        results.borrow_mut().push(ok);
    })
}

fn events(frames: &[Frame]) -> Vec<(u64, Event)> {
    frames
        .iter()
        .flat_map(|f| f.events.iter().map(move |e| (f.tick, e.clone())))
        .collect()
}

#[test]
fn shell_flies_over_a_wall_and_bursts_at_the_target_after_its_flight() {
    let results = Rc::new(RefCell::new(vec![]));
    let mut w = world(walled(), lobber(500, 700, results.clone()));
    place(&mut w, 0, 500, 300, 900); // south of both walls
    place(&mut w, 2, 100, 100, 0);
    place(&mut w, 1, 500, 700, 0); // enemy scout behind the north wall
    place(&mut w, 3, 900, 900, 0);
    let frames: Vec<Frame> = (0..45).map(|_| w.step()).collect();
    let ev = events(&frames);
    let lob_tick = ev
        .iter()
        .find(|(_, e)| matches!(e, Event::Lob { .. }))
        .unwrap()
        .0;
    let (blast_tick, blast) = ev
        .iter()
        .find(|(_, e)| matches!(e, Event::Blast { .. }))
        .unwrap();
    assert_eq!(
        *blast,
        Event::Blast {
            shooter: 0,
            x: 500 * M,
            y: 700 * M
        }
    );
    let flight = UnitKind::Artillery.stats().weapon.flight_ticks as u64;
    assert_eq!(blast_tick - lob_tick, flight);
    // In flight, the frame shows the shell over the ground with its target.
    let mid = frames
        .iter()
        .find(|f| f.tick == lob_tick + flight / 2)
        .unwrap();
    let s = &mid.shells[0];
    assert_eq!(s.target, Some([500 * M, 700 * M]));
    assert!(s.y > 300 * M && s.y < 700 * M, "{s:?}");
    // A direct hit on the scout kills it outright.
    assert!(ev.iter().any(|(_, e)| *e == Event::Death { unit: 1 }));
    // Reloading refuses until the reload is over.
    let r = results.borrow();
    assert!(r[0]);
    assert!(!r[1]);
}

#[test]
fn blast_damage_falls_off_and_hits_friends() {
    let results = Rc::new(RefCell::new(vec![]));
    let mut w = world(Map::open(1000), lobber(500, 500, results.clone()));
    place(&mut w, 0, 500, 200, 900);
    place(&mut w, 2, 500, 505, 0); // friend 5 m away (3.5 m from its edge)
    place(&mut w, 1, 500, 490, 0); // enemy scout 10 m away (8.5 m from its edge)
    place(&mut w, 3, 520, 500, 0); // enemy tank 20 m away: 17 m from its edge, outside
    let frames: Vec<Frame> = (0..45).map(|_| w.step()).collect();
    let hits: Vec<(u32, i32)> = events(&frames)
        .into_iter()
        .filter_map(|(_, e)| match e {
            Event::Hit { target, damage, .. } => Some((target, damage)),
            _ => None,
        })
        .collect();
    // 60 * (15 - d) / 15 for edge distance d in meters.
    assert_eq!(hits, [(1, 26), (2, 46)]);
    assert_eq!(w.unit(3).hp, UnitKind::Tank.stats().max_hp);
}

#[test]
fn lob_is_refused_while_moving_out_of_range_or_outside_the_arena() {
    let attempts = Rc::new(RefCell::new(vec![]));
    let a = attempts.clone();
    let gun = brain(move |api| {
        let t = api.tick();
        let p = api.me().pos;
        let at = |dx: i64, dy: i64| Vec2::new(p.x + dx * M, p.y + dy * M);
        let r = match t {
            // Too close, too far, outside the arena.
            0 => vec![
                api.lob(at(50, 0)),
                api.lob(at(0, 801)),
                api.lob(Vec2::new(-1, p.y)),
            ],
            // Drive for a tick, then try while moving.
            1 => {
                api.drive(0, 10_000);
                vec![]
            }
            2 => {
                api.drive(0, 0);
                vec![api.lob(at(300, 0))]
            }
            // Stopped since last tick: allowed.
            3 => vec![api.lob(at(300, 0))],
            _ => vec![],
        };
        a.borrow_mut().extend(r);
    });
    let mut w = world(Map::open(1000), gun);
    place(&mut w, 0, 200, 100, 0);
    for _ in 0..5 {
        w.step();
    }
    assert_eq!(*attempts.borrow(), [false, false, false, false, true]);
}

#[test]
fn only_artillery_lobs_and_artillery_cannot_fire_directly() {
    let tried = Rc::new(RefCell::new(vec![]));
    let (t1, t2) = (tried.clone(), tried.clone());
    let mut w = World::new(
        Map::open(1000),
        [
            team(
                "a",
                vec![
                    (
                        UnitKind::Tank,
                        brain(move |api| {
                            t1.borrow_mut().push(api.lob(Vec2::new(500 * M, 500 * M)))
                        }),
                    ),
                    (
                        UnitKind::Artillery,
                        brain(move |api| t2.borrow_mut().push(api.fire(100 * M))),
                    ),
                ],
            ),
            team("b", vec![(UnitKind::Scout, idle())]),
        ],
        1,
        Config::default(),
    );
    place(&mut w, 0, 100, 100, 0);
    place(&mut w, 2, 900, 100, 0);
    w.step();
    assert_eq!(*tried.borrow(), [false, false]);
}
