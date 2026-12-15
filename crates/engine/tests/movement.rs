mod common;
use common::*;
use supremacy_engine::math::Vec2;
use supremacy_engine::*;

#[test]
fn spawns_are_mirrored_and_ids_interleaved() {
    let map = Map::open(1000);
    let w = World::new(
        map.clone(),
        [
            team(
                "a",
                vec![(UnitKind::Tank, idle()), (UnitKind::Scout, idle())],
            ),
            team(
                "b",
                vec![(UnitKind::Tank, idle()), (UnitKind::Scout, idle())],
            ),
        ],
        1,
        Config::default(),
    );
    let u: Vec<_> = w.units().cloned().collect();
    assert_eq!(u.iter().map(|u| u.team).collect::<Vec<_>>(), [0, 1, 0, 1]);
    assert_eq!(u[1].pos, map.size - u[0].pos);
    assert_eq!(u[3].pos, map.size - u[2].pos);
    assert_eq!((u[0].heading, u[1].heading), (0, 1800));
    assert!(map.spawn.contains(u[0].pos) && map.spawn.contains(u[2].pos));
}

#[test]
fn unit_drives_turns_and_reaches_target() {
    // Drive north at full speed: the tank must turn 90 degrees at its turn
    // rate, then move 0.5 m per tick.
    let mut w = World::new(
        Map::open(1000),
        [
            team(
                "a",
                vec![(UnitKind::Tank, brain(|api| api.drive(900, 10_000)))],
            ),
            team("b", vec![(UnitKind::Tank, idle())]),
        ],
        1,
        Config::default(),
    );
    place(&mut w, 0, 500, 100, 0);
    let turn = UnitKind::Tank.stats().turn_rate;
    let turn_ticks = (900 + turn - 1) / turn;
    for _ in 0..turn_ticks {
        w.step();
    }
    assert_eq!(w.unit(0).heading, 900);
    let (x0, y0) = (w.unit(0).pos.x, w.unit(0).pos.y);
    assert!(x0 > 500_000, "it moves forward while turning");
    for _ in 0..100 {
        w.step();
    }
    assert_eq!(w.unit(0).pos.y - y0, 100 * UnitKind::Tank.stats().speed);
    assert_eq!(w.unit(0).pos.x, x0);
}

#[test]
fn walls_and_bounds_stop_units() {
    let map = Map::from_toml(
        "name='w'\nsize=[1000,1000]\nspawn=[50,300,200,700]\nwalls=[[600,0,620,1000],[380,0,400,1000]]",
    )
    .unwrap();
    let mut w = World::new(
        map,
        [
            team(
                "a",
                vec![(UnitKind::Scout, brain(|api| api.drive(0, 99_999)))],
            ),
            team(
                "b",
                vec![(UnitKind::Scout, brain(|api| api.drive(0, 99_999)))],
            ),
        ],
        1,
        Config::default(),
    );
    place(&mut w, 0, 500, 500, 0); // drives east into the wall at x=600
    place(&mut w, 1, 900, 500, 0); // drives east into the arena edge
    for _ in 0..400 {
        w.step();
    }
    let r = UnitKind::Scout.stats().radius;
    let a = w.unit(0).pos.x;
    assert!(
        a < 600_000 - r && a > 600_000 - r - UnitKind::Scout.stats().speed,
        "a={a}"
    );
    let b = w.unit(1).pos.x;
    assert!(
        b <= 1_000_000 - r && b > 1_000_000 - r - UnitKind::Scout.stats().speed,
        "b={b}"
    );
    assert_eq!(w.unit(0).speed, 0);
}

#[test]
fn units_do_not_overlap() {
    let mut w = World::new(
        Map::open(1000),
        [
            team("a", vec![(UnitKind::Tank, brain(|api| api.drive(0, 999)))]),
            team("b", vec![(UnitKind::Tank, idle())]),
        ],
        1,
        Config::default(),
    );
    place(&mut w, 0, 400, 500, 0);
    place(&mut w, 1, 450, 500, 0);
    for _ in 0..300 {
        w.step();
    }
    let gap = w.unit(1).pos.x - w.unit(0).pos.x;
    assert!(gap >= 2 * UnitKind::Tank.stats().radius, "gap={gap}");
}

fn wanderer() -> Box<dyn Brain> {
    brain(|api| {
        let h = (api.rand() % 3600) as i32;
        if api.tick() % 40 == 0 {
            api.drive(h, 99_999);
        }
    })
}

fn run_wander(seed: u64) -> (u64, Vec2) {
    let mut w = World::new(
        Map::from_toml(include_str!("../../../maps/pillars.toml")).unwrap(),
        [
            team("a", (0..3).map(|_| (UnitKind::Scout, wanderer())).collect()),
            team("b", (0..3).map(|_| (UnitKind::Tank, wanderer())).collect()),
        ],
        seed,
        Config {
            max_ticks: 1000,
            ..Config::default()
        },
    );
    w.run();
    (w.hash(), w.unit(0).pos)
}

#[test]
fn same_seed_same_match() {
    assert_eq!(run_wander(7), run_wander(7));
    assert_ne!(run_wander(7).0, run_wander(8).0);
}

#[test]
fn timeout_scores_survivors() {
    let mut w = World::new(
        Map::open(1000),
        [
            team(
                "a",
                vec![(UnitKind::Tank, idle()), (UnitKind::Scout, idle())],
            ),
            team("b", vec![(UnitKind::Tank, idle())]),
        ],
        1,
        Config {
            max_ticks: 10,
            ..Config::default()
        },
    );
    w.run();
    let r = w.result().unwrap();
    assert!(r.timeout);
    assert_eq!(r.scores, [6000, 4000]);
    assert_eq!(r.outcome, Outcome::Win(0));
    assert_eq!(r.ticks, 10);
}
