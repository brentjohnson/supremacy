mod common;
use common::*;
use std::cell::RefCell;
use std::rc::Rc;
use supremacy_engine::*;

fn walled() -> Map {
    Map::from_toml("name='w'\nsize=[1000,1000]\nspawn=[50,300,200,700]\nwalls=[[480,600,520,640],[480,360,520,400]]").unwrap()
}

/// Team 0: one scanner. Team 1: idle scouts placed by the test.
fn scan_world(map: Map, heading: i32, arc: i32, seen: Rc<RefCell<Vec<Contact>>>) -> World {
    World::new(
        map,
        [
            team(
                "a",
                vec![
                    (
                        UnitKind::Scout,
                        brain(move |api| *seen.borrow_mut() = api.scan(heading, arc)),
                    ),
                    (UnitKind::Scout, idle()),
                ],
            ),
            team("b", (0..4).map(|_| (UnitKind::Scout, idle())).collect()),
        ],
        1,
        Config::default(),
    )
}

#[test]
fn scan_respects_arc_range_and_walls() {
    let seen = Rc::new(RefCell::new(vec![]));
    // Scanner at (500, 500) looking east with a 90 degree arc.
    let mut w = scan_world(walled(), 0, 900, seen.clone());
    // Ids: 0 = scanner, 2 = friend, 1, 3, 4, 5 = enemies.
    place(&mut w, 0, 500, 500, 0);
    place(&mut w, 1, 700, 520, 0); // east, in arc, in range: seen
    place(&mut w, 2, 600, 480, 0); // friend, in arc: seen, not enemy
    place(&mut w, 3, 300, 500, 0); // behind: outside arc
    place(&mut w, 5, 950, 500, 0); // in arc but 450 m away: out of range (scout 400 m)
    place(&mut w, 4, 500, 800, 0); // north: outside arc
    w.step();
    let ids: Vec<_> = seen.borrow().iter().map(|c| (c.id, c.enemy)).collect();
    assert_eq!(ids, [(2, false), (1, true)], "nearest first");

    // Full circle: sees ids 3 and 4 too, but a wall hides one placed behind it.
    let seen = Rc::new(RefCell::new(vec![]));
    let mut w = scan_world(walled(), 0, 3600, seen.clone());
    place(&mut w, 0, 500, 500, 0);
    place(&mut w, 1, 500, 700, 0); // behind the wall at y 600..640: hidden
    place(&mut w, 2, 900, 900, 0); // friend, 565 m: out of range
    place(&mut w, 3, 300, 500, 0);
    place(&mut w, 5, 500, 250, 0); // behind the wall at y 360..400: hidden
    place(&mut w, 4, 650, 650, 0);
    w.step();
    let ids: Vec<_> = seen.borrow().iter().map(|c| c.id).collect();
    assert_eq!(ids, [3, 4]); // 200 m, then 212 m
}

/// A tank that aims along `heading` and fires every tick it can.
fn gunner(heading: i32, range: i64) -> Box<dyn Brain> {
    brain(move |api| {
        api.aim(heading);
        api.fire(range);
    })
}

#[test]
fn shells_hit_the_first_unit_even_a_friend() {
    let mut w = World::new(
        Map::open(1000),
        [
            team(
                "a",
                vec![
                    (UnitKind::Tank, gunner(0, 300_000)),
                    (UnitKind::Tank, idle()),
                ],
            ),
            team("b", vec![(UnitKind::Tank, idle())]),
        ],
        1,
        Config::default(),
    );
    place(&mut w, 0, 300, 500, 0);
    place(&mut w, 2, 400, 500, 0); // friend in the line of fire
    place(&mut w, 1, 500, 500, 0); // enemy behind it
    for _ in 0..20 {
        w.step();
    }
    assert_eq!(w.unit(2).hp, 200 - 25);
    assert_eq!(w.unit(1).hp, 200);
}

#[test]
fn walls_stop_shells_and_range_limits_them() {
    let mut w = World::new(
        walled(),
        [
            team(
                "a",
                vec![
                    (UnitKind::Tank, gunner(900, 300_000)),
                    (UnitKind::Tank, gunner(0, 100_000)),
                ],
            ),
            team(
                "b",
                vec![(UnitKind::Tank, idle()), (UnitKind::Tank, idle())],
            ),
        ],
        1,
        Config::default(),
    );
    place(&mut w, 0, 500, 500, 0); // fires north into the wall at y=600
    place(&mut w, 1, 500, 700, 0); // enemy behind that wall
    place(&mut w, 2, 100, 200, 0); // fires east, range 100 m
    place(&mut w, 3, 250, 200, 0); // enemy 150 m away: out of range
    let mut ends = vec![];
    for _ in 0..40 {
        let f = w.step();
        for e in f.events {
            if let Event::ShellEnd { x, y } = e {
                ends.push((x / 1000, y / 1000));
            }
        }
    }
    assert_eq!(w.unit(1).hp, 200);
    assert_eq!(w.unit(3).hp, 200);
    assert!(ends.contains(&(500, 600)), "{ends:?}");
    assert!(ends.contains(&(200, 200)), "{ends:?}");
}

#[test]
fn reload_limits_fire_rate_and_kills_end_the_match() {
    let mut w = World::new(
        Map::open(1000),
        [
            team("a", vec![(UnitKind::Tank, gunner(0, 300_000))]),
            team("b", vec![(UnitKind::Scout, idle())]),
        ],
        1,
        Config::default(),
    );
    place(&mut w, 0, 300, 500, 0);
    place(&mut w, 1, 400, 500, 0);
    let mut shots = vec![];
    while w.result().is_none() {
        let f = w.step();
        for e in &f.events {
            if matches!(e, Event::Shot { .. }) {
                shots.push(f.tick);
            }
        }
    }
    // Scout has 40 HP and the cannon does 25: two hits.
    assert_eq!(shots.len(), 2);
    assert_eq!(
        shots[1] - shots[0],
        UnitKind::Tank.stats().weapon.reload as u64
    );
    let r = w.result().unwrap();
    assert_eq!(r.outcome, Outcome::Win(0));
    assert!(!r.timeout);
    assert!(!w.unit(1).alive);
}
