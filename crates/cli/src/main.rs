use anyhow::Context;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use supremacy_cli::*;
use supremacy_engine::Replay;
use supremacy_sandbox::{Team, engine};

/// Supremacy: program a robot squad and watch it fight.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Directory to look up maps by name (default: ./maps, or the repo's maps).
    #[arg(long, global = true)]
    maps_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Play one match and print the result.
    Run {
        /// Team manifest (team.toml) for team 0.
        a: PathBuf,
        /// Team manifest (team.toml) for team 1.
        b: PathBuf,
        /// Map name or path.
        #[arg(long, default_value = "pillars")]
        map: String,
        /// Random seed; the same seed and teams replay the same match.
        /// Default: a new random seed each run (printed with the result).
        #[arg(long)]
        seed: Option<u64>,
        /// Time limit in ticks (20 per second).
        #[arg(long, default_value_t = 6000)]
        ticks: u64,
        /// Write the replay as JSON.
        #[arg(long)]
        replay: Option<PathBuf>,
        /// Write a self-contained HTML page that plays the replay.
        #[arg(long)]
        html: Option<PathBuf>,
    },
    /// Play many matches between two teams and report win rates for team A.
    Bench {
        a: PathBuf,
        b: PathBuf,
        /// Seeds per map; every seed is played once from each side.
        #[arg(short, long, default_value_t = 20)]
        n: u64,
        /// Comma-separated map names (default: every map).
        #[arg(long, value_delimiter = ',')]
        maps: Vec<String>,
        #[arg(long, default_value_t = 6000)]
        ticks: u64,
        /// Worker threads (default: all cores).
        #[arg(long)]
        threads: Option<usize>,
    },
    /// Round-robin: bench every pair of teams and rank them.
    League {
        /// Team manifests (at least two).
        #[arg(required = true, num_args = 2..)]
        teams: Vec<PathBuf>,
        /// Seeds per map for each pair; every seed is played from both sides.
        #[arg(short, long, default_value_t = 20)]
        n: u64,
        /// Comma-separated map names (default: every map).
        #[arg(long, value_delimiter = ',')]
        maps: Vec<String>,
        #[arg(long, default_value_t = 6000)]
        ticks: u64,
        /// Worker threads (default: all cores).
        #[arg(long)]
        threads: Option<usize>,
    },
    /// Validate team manifests: squad budget, bot loads.
    Check {
        #[arg(required = true)]
        teams: Vec<PathBuf>,
    },
    /// Create a new bot project with a starter bot.
    New {
        /// Bot name: the new directory, the crate and the team name.
        name: String,
        /// Where to create the project (default: the current directory).
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Path to the Rust SDK (default: the one in this repository, or else
        /// the SDK on GitHub).
        #[arg(long)]
        sdk: Option<PathBuf>,
    },
    /// Turn a JSON replay into a self-contained HTML page.
    View {
        replay: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
    },
}

fn main() {
    if let Err(e) = run(Cli::parse()) {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

/// A fresh seed from the OS's hash randomness, kept below a million so it is
/// easy to retype.
fn random_seed() -> u64 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(std::time::SystemTime::now()) % 1_000_000
}

/// The maps named on the command line, or every map.
fn pick_maps(
    names: &[String],
    maps_dir: &std::path::Path,
) -> anyhow::Result<Vec<supremacy_engine::Map>> {
    if names.is_empty() {
        all_maps(maps_dir)
    } else {
        names.iter().map(|m| load_map(m, maps_dir)).collect()
    }
}

fn pick_threads(threads: Option<usize>) -> usize {
    threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()))
}

fn run(cli: Cli) -> anyhow::Result<()> {
    let maps_dir = cli.maps_dir.unwrap_or_else(default_maps_dir);
    match cli.command {
        Command::Run {
            a,
            b,
            map,
            seed,
            ticks,
            replay,
            html,
        } => {
            let e = engine()?;
            let (a, b) = (Team::load(&e, &a)?, Team::load(&e, &b)?);
            let map = load_map(&map, &maps_dir)?;
            let map_name = map.name.clone();
            let seed = seed.unwrap_or_else(random_seed);
            let (world, frames) = play([&a, &b], map, seed, ticks)?;
            let result = world.result().expect("match is over").clone();
            println!("{map_name}, seed {seed}: {}", describe_result(&world));
            println!("hash {}", result.hash);
            let stats = team_stats(&world, &frames);
            println!(
                "{:<16} {:>6} {:>5} {:>9} {:>7} {:>5} {:>8} {:>6}",
                "team", "shots", "hits", "friendly", "damage", "lost", "crashes", "radio"
            );
            for (name, s) in world.team_names.iter().zip(&stats) {
                println!(
                    "{:<16} {:>6} {:>5} {:>9} {:>7} {:>5} {:>8} {:>6}",
                    name,
                    s.shots,
                    s.hits,
                    s.friendly_hits,
                    s.damage_dealt,
                    s.units_lost,
                    s.crashes,
                    s.messages
                );
            }
            if replay.is_some() || html.is_some() {
                let r = world.replay(frames);
                if let Some(path) = replay {
                    std::fs::write(&path, serde_json::to_vec(&r)?)
                        .with_context(|| format!("writing {}", path.display()))?;
                    println!("replay written to {}", path.display());
                }
                if let Some(path) = html {
                    std::fs::write(&path, replay_html(&r)?)
                        .with_context(|| format!("writing {}", path.display()))?;
                    println!("viewer written to {}", path.display());
                }
            }
        }
        Command::Bench {
            a,
            b,
            n,
            maps,
            ticks,
            threads,
        } => {
            let e = engine()?;
            let (a, b) = (Team::load(&e, &a)?, Team::load(&e, &b)?);
            let maps = pick_maps(&maps, &maps_dir)?;
            let threads = pick_threads(threads);
            let started = std::time::Instant::now();
            let report = bench(&a, &b, &maps, n, ticks, threads)?;
            println!("{} vs {}: {} seeds per map, both sides", a.name, b.name, n);
            println!(
                "{:<12} {:>5} {:>6} {:>6} {:>9} {:>7}",
                "map", "wins", "draws", "losses", "timeouts", "score"
            );
            let mut rows = report.per_map.clone();
            rows.push(("total".into(), report.total()));
            for (name, r) in rows {
                println!(
                    "{:<12} {:>5} {:>6} {:>6} {:>9} {:>6.1}%",
                    name,
                    r.wins,
                    r.draws,
                    r.losses,
                    r.timeouts,
                    r.score() * 100.0
                );
            }
            println!(
                "crashes: {} {}, {} {}; fuel-outs: {} {}, {} {}",
                a.name,
                report.crashes[0],
                b.name,
                report.crashes[1],
                a.name,
                report.fuel_outs[0],
                b.name,
                report.fuel_outs[1]
            );
            println!(
                "{} matches in {:.1} s",
                report.total().games(),
                started.elapsed().as_secs_f64()
            );
        }
        Command::League {
            teams,
            n,
            maps,
            ticks,
            threads,
        } => {
            let e = engine()?;
            let teams = teams
                .iter()
                .map(|p| Team::load(&e, p))
                .collect::<anyhow::Result<Vec<_>>>()?;
            let maps = pick_maps(&maps, &maps_dir)?;
            let threads = pick_threads(threads);
            let started = std::time::Instant::now();
            let report = league(&teams, &maps, n, ticks, threads)?;
            let map_names: Vec<&str> = maps.iter().map(|m| m.name.as_str()).collect();
            println!(
                "league of {} teams: {} seeds per map ({}), both sides",
                teams.len(),
                n,
                map_names.join(", ")
            );
            let w = report
                .names
                .iter()
                .map(|n| n.len())
                .max()
                .unwrap_or(4)
                .max(4);
            println!(
                "{:<4} {:<w$} {:>6} {:>5} {:>6} {:>6} {:>8} {:>9}",
                "rank", "team", "score", "wins", "draws", "losses", "crashes", "fuel-outs"
            );
            let order = report.ranking();
            for (rank, &i) in order.iter().enumerate() {
                let r = report.overall(i);
                println!(
                    "{:<4} {:<w$} {:>5.1}% {:>5} {:>6} {:>6} {:>8} {:>9}",
                    rank + 1,
                    report.names[i],
                    report.average(i) * 100.0,
                    r.wins,
                    r.draws,
                    r.losses,
                    report.crashes[i],
                    report.fuel_outs[i]
                );
            }
            println!();
            println!("head to head (the row team's score against the column team):");
            let cw = w.max(6);
            print!("{:<w$}", "");
            for &j in &order {
                print!(" {:>cw$}", report.names[j]);
            }
            println!();
            for &i in &order {
                print!("{:<w$}", report.names[i]);
                for &j in &order {
                    if i == j {
                        print!(" {:>cw$}", "-");
                    } else {
                        let pct = format!("{:.1}%", report.records[i][j].score() * 100.0);
                        print!(" {pct:>cw$}");
                    }
                }
                println!();
            }
            let games: u32 = (0..teams.len())
                .map(|i| report.overall(i).games())
                .sum::<u32>()
                / 2;
            println!(
                "{games} matches in {:.1} s",
                started.elapsed().as_secs_f64()
            );
        }
        Command::Check { teams } => {
            let e = engine()?;
            let mut failed = false;
            for path in teams {
                match Team::load(&e, &path) {
                    Ok(t) => {
                        let squad: Vec<&str> = t.squad.iter().map(|k| k.name()).collect();
                        println!(
                            "ok    {}: {} ({} points: {})",
                            path.display(),
                            t.name,
                            t.cost,
                            squad.join(", ")
                        );
                    }
                    Err(err) => {
                        println!("FAIL  {}: {err:#}", path.display());
                        failed = true;
                    }
                }
            }
            if failed {
                anyhow::bail!("some teams failed the check");
            }
        }
        Command::New { name, dir, sdk } => {
            let sdk = match sdk {
                Some(p) => SdkSource::Path(
                    p.canonicalize()
                        .with_context(|| format!("finding the SDK at {}", p.display()))?,
                ),
                None => SdkSource::find(),
            };
            let made = new_project(&dir, &name, &sdk)?;
            match &sdk {
                SdkSource::Path(p) => println!("using the SDK at {}", p.display()),
                SdkSource::Git => println!("using the SDK from {REPO_URL}"),
            }
            println!("created {}", made.display());
            println!();
            println!("next:");
            println!("  cd {}", made.display());
            println!("  cargo build --release");
            println!("  supremacy check team.toml");
        }
        Command::View { replay, out } => {
            let bytes =
                std::fs::read(&replay).with_context(|| format!("reading {}", replay.display()))?;
            let r: Replay = serde_json::from_slice(&bytes).context("parsing replay")?;
            std::fs::write(&out, replay_html(&r)?)
                .with_context(|| format!("writing {}", out.display()))?;
            println!("viewer written to {}", out.display());
        }
    }
    Ok(())
}
