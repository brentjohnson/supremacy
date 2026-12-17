//! End-to-end tests of the `supremacy` binary with the sample bots.

use std::path::PathBuf;
use std::process::Command;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn supremacy(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_supremacy"))
        .args(args)
        .current_dir(repo())
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

const A: &str = "bots/spotter_pair/team.toml";
const B: &str = "bots/lone_wolf/team.toml";

fn hash_of(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("hash "))
        .expect("hash line")
        .to_string()
}

#[test]
fn same_match_same_hash() {
    let args = [
        "run", A, B, "--map", "ridge", "--seed", "4", "--ticks", "1500",
    ];
    let (ok1, out1) = supremacy(&args);
    let (ok2, out2) = supremacy(&args);
    assert!(ok1 && ok2, "{out1}\n{out2}");
    assert_eq!(hash_of(&out1), hash_of(&out2));
    let (_, other_seed) = supremacy(&[
        "run", A, B, "--map", "ridge", "--seed", "5", "--ticks", "1500",
    ]);
    assert_ne!(hash_of(&out1), hash_of(&other_seed));
}

#[test]
fn run_picks_and_prints_a_random_seed() {
    let seed_of = |out: &str| {
        out.lines()
            .next()
            .and_then(|l| l.split("seed ").nth(1))
            .and_then(|s| s.split(':').next())
            .and_then(|s| s.parse::<u64>().ok())
            .expect("seed in first line")
    };
    let (ok1, out1) = supremacy(&["run", A, B, "--ticks", "100"]);
    let (ok2, out2) = supremacy(&["run", A, B, "--ticks", "100"]);
    assert!(ok1 && ok2, "{out1}\n{out2}");
    let (s1, s2) = (seed_of(&out1), seed_of(&out2));
    assert_ne!(s1, s2, "two runs should get different seeds");
    // The printed seed reproduces the match.
    let (_, again) = supremacy(&["run", A, B, "--ticks", "100", "--seed", &s1.to_string()]);
    assert_eq!(hash_of(&out1), hash_of(&again));
}

#[test]
fn replay_file_round_trips() {
    let dir = std::env::temp_dir().join(format!("supremacy-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let replay = dir.join("r.json");
    let html = dir.join("r.html");
    let (ok, out) = supremacy(&[
        "run",
        A,
        B,
        "--ticks",
        "200",
        "--replay",
        replay.to_str().unwrap(),
    ]);
    assert!(ok, "{out}");
    let r: supremacy_engine::Replay =
        serde_json::from_slice(&std::fs::read(&replay).unwrap()).unwrap();
    assert_eq!(r.frames.len(), 201);
    assert_eq!(r.result.hash, hash_of(&out));
    let (ok, out) = supremacy(&[
        "view",
        replay.to_str().unwrap(),
        "--out",
        html.to_str().unwrap(),
    ]);
    assert!(ok, "{out}");
    let page = std::fs::read_to_string(&html).unwrap();
    assert!(page.contains("\"frames\"") && !page.contains("__REPLAY_JSON__"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn check_accepts_good_and_rejects_bad_teams() {
    let (ok, out) = supremacy(&["check", A, B]);
    assert!(ok, "{out}");
    assert!(out.contains("12 points"));
    let dir = std::env::temp_dir().join(format!("supremacy-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("team.toml");
    let wasm = repo()
        .join("bots/target/wasm32-unknown-unknown/release/lone_wolf.wasm")
        .canonicalize()
        .unwrap();
    std::fs::write(
        &bad,
        format!("name='big'\nwasm={wasm:?}\nsquad=['tank','tank','tank','tank']\n"),
    )
    .unwrap();
    let (ok, out) = supremacy(&["check", A, bad.to_str().unwrap()]);
    assert!(!ok);
    assert!(out.contains("FAIL") && out.contains("budget"), "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bench_reports_win_rates() {
    let (ok, out) = supremacy(&[
        "bench",
        A,
        B,
        "-n",
        "1",
        "--maps",
        "open,pillars",
        "--ticks",
        "600",
    ]);
    assert!(ok, "{out}");
    assert!(
        out.contains("open") && out.contains("pillars") && out.contains("total"),
        "{out}"
    );
    assert!(out.contains("4 matches"), "{out}");
}

#[test]
fn new_creates_a_bot_project() {
    let dir = std::env::temp_dir().join(format!("supremacy-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let parent = dir.to_str().unwrap();
    let (ok, out) = supremacy(&["new", "my-bot", "--dir", parent]);
    assert!(ok, "{out}");
    let proj = dir.join("my-bot");
    for f in [
        "Cargo.toml",
        "team.toml",
        "src/lib.rs",
        ".cargo/config.toml",
        "rust-toolchain.toml",
        ".gitignore",
        "README.md",
    ] {
        assert!(proj.join(f).is_file(), "missing {f}");
    }
    // The starter is the bot every check builds as bots/starter.
    let starter = std::fs::read_to_string(repo().join("bots/starter/src/lib.rs")).unwrap();
    assert_eq!(
        std::fs::read_to_string(proj.join("src/lib.rs")).unwrap(),
        starter
    );
    // Built in this repo, the binary points new projects at its own SDK.
    let cargo = std::fs::read_to_string(proj.join("Cargo.toml")).unwrap();
    let sdk = repo().join("sdk/rust").canonicalize().unwrap();
    assert!(
        cargo.contains(&format!("path = {:?}", sdk.to_str().unwrap())),
        "{cargo}"
    );
    // A second run refuses to overwrite the project; bad names are refused.
    let (ok, out) = supremacy(&["new", "my-bot", "--dir", parent]);
    assert!(!ok && out.contains("not empty"), "{out}");
    let (ok, out) = supremacy(&["new", "My Bot", "--dir", parent]);
    assert!(!ok && out.contains("bad bot name"), "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn league_ranks_every_team() {
    let (ok, out) = supremacy(&[
        "league",
        A,
        B,
        "bots/starter/team.toml",
        "-n",
        "1",
        "--maps",
        "open",
        "--ticks",
        "600",
    ]);
    assert!(ok, "{out}");
    for name in ["spotter-pair", "lone-wolf", "starter", "head to head"] {
        assert!(out.contains(name), "{name}: {out}");
    }
    // 3 pairs x 1 map x 1 seed x 2 sides.
    assert!(out.contains("6 matches"), "{out}");
    let (ok, out) = supremacy(&["league", A, A]);
    assert!(!ok && out.contains("two teams are named"), "{out}");
}
