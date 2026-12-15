//! Runs the sample bots (built by scripts/build-bots.sh) in real matches.

use std::path::PathBuf;
use supremacy_engine::*;
use supremacy_sandbox::{Team, engine};

fn manifest(bot: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../bots")
        .join(bot)
        .join("team.toml")
}

fn map(name: &str) -> Map {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../maps")
        .join(format!("{name}.toml"));
    Map::from_toml(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn sample_bots_play_a_full_match() {
    let e = engine().unwrap();
    let a = Team::load(&e, &manifest("spotter_pair")).unwrap();
    let b = Team::load(&e, &manifest("lone_wolf")).unwrap();
    assert_eq!((a.cost, b.cost), (12, 12));
    let mut w = World::new(
        map("pillars"),
        [a.setup().unwrap(), b.setup().unwrap()],
        1,
        Config::default(),
    );
    let frames = w.run();
    let result = w.result().unwrap().clone();
    let events: Vec<&Event> = frames.iter().flat_map(|f| &f.events).collect();
    let count = |f: fn(&Event) -> bool| events.iter().filter(|e| f(e)).count();
    let crashes: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, Event::Crash { .. }))
        .collect();
    assert!(crashes.is_empty(), "bots crashed: {crashes:?}");
    assert!(
        count(|e| matches!(e, Event::Shot { .. })) > 0,
        "nobody fired"
    );
    assert!(
        count(|e| matches!(e, Event::Radio { .. })) > 0,
        "spotter pair never used the radio"
    );
    assert!(
        events
            .iter()
            .all(|e| !matches!(e, Event::Radio { from, .. } if w.unit(*from).team == 1)),
        "lone wolf used the radio"
    );
    println!(
        "result: {result:?}, shots {}, hits {}",
        count(|e| matches!(e, Event::Shot { .. })),
        count(|e| matches!(e, Event::Hit { .. }))
    );
}

#[test]
fn bad_manifests_are_rejected() {
    let e = engine().unwrap();
    let dir = std::env::temp_dir().join(format!("supremacy-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wasm = manifest("lone_wolf")
        .parent()
        .unwrap()
        .join("../target/wasm32-unknown-unknown/release/lone_wolf.wasm");
    let write = |name: &str, squad: &str| {
        let p = dir.join(name);
        std::fs::write(
            &p,
            format!(
                "name = 't'\nwasm = {:?}\nsquad = {squad}\n",
                wasm.canonicalize().unwrap()
            ),
        )
        .unwrap();
        p
    };
    let over = Team::load(
        &e,
        &write("over.toml", r#"["tank", "tank", "tank", "scout"]"#),
    )
    .err()
    .unwrap();
    assert!(format!("{over:#}").contains("budget"), "{over:#}");
    let unknown = Team::load(&e, &write("unknown.toml", r#"["mech"]"#))
        .err()
        .unwrap();
    assert!(
        format!("{unknown:#}").contains("unknown unit kind"),
        "{unknown:#}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
