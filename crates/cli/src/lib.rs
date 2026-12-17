//! Library side of the `supremacy` CLI: playing matches, collecting stats
//! and benchmarking teams against each other.

use anyhow::{Context, bail};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use supremacy_engine::*;
use supremacy_sandbox::Team;

mod new;
pub use new::*;

/// The self-contained replay viewer page. `__REPLAY_JSON__` is replaced with
/// the replay data.
pub const VIEWER_HTML: &str = include_str!("../../../viewer/index.html");

/// Finds the `maps` directory: `./maps`, or one next to an ancestor of the
/// executable (so `target/release/supremacy` works from anywhere in the repo).
pub fn default_maps_dir() -> PathBuf {
    let cwd = PathBuf::from("maps");
    if cwd.is_dir() {
        return cwd;
    }
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1) {
            let m = dir.join("maps");
            if m.is_dir() {
                return m;
            }
        }
    }
    cwd
}

/// Loads a map by file path, or by name from `maps_dir`.
pub fn load_map(name_or_path: &str, maps_dir: &Path) -> anyhow::Result<Map> {
    let direct = PathBuf::from(name_or_path);
    let path = if direct.is_file() {
        direct
    } else {
        maps_dir.join(format!("{name_or_path}.toml"))
    };
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("reading map {}", path.display()))?;
    Map::from_toml(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

/// Every map in `maps_dir`, sorted by name.
pub fn all_maps(maps_dir: &Path) -> anyhow::Result<Vec<Map>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(maps_dir)
        .with_context(|| format!("reading {}", maps_dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    paths.sort();
    if paths.is_empty() {
        bail!("no maps in {}", maps_dir.display());
    }
    paths
        .iter()
        .map(|p| load_map(&p.to_string_lossy(), maps_dir))
        .collect()
}

/// Plays one match to the end.
pub fn play(
    teams: [&Team; 2],
    map: Map,
    seed: u64,
    max_ticks: u64,
) -> anyhow::Result<(World, Vec<Frame>)> {
    let config = Config {
        max_ticks,
        ..Config::default()
    };
    let mut world = World::new(map, [teams[0].setup()?, teams[1].setup()?], seed, config);
    let frames = world.run();
    Ok((world, frames))
}

/// What a team did during a match.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TeamStats {
    pub shots: u32,
    /// Shells that hit an enemy.
    pub hits: u32,
    /// Shells that hit a teammate.
    pub friendly_hits: u32,
    pub damage_dealt: i32,
    pub units_lost: u32,
    pub crashes: u32,
    /// Ticks on which a unit ran out of fuel.
    pub fuel_outs: u32,
    pub messages: u32,
}

pub fn team_stats(world: &World, frames: &[Frame]) -> [TeamStats; 2] {
    let mut s = [TeamStats::default(), TeamStats::default()];
    let team = |id: u32| world.unit(id).team as usize;
    for e in frames.iter().flat_map(|f| &f.events) {
        match e {
            Event::Shot { unit, .. } => s[team(*unit)].shots += 1,
            Event::Hit {
                shooter,
                target,
                damage,
                ..
            } => {
                let t = team(*shooter);
                if t == team(*target) {
                    s[t].friendly_hits += 1;
                } else {
                    s[t].hits += 1;
                    s[t].damage_dealt += damage;
                }
            }
            Event::Death { unit } => s[team(*unit)].units_lost += 1,
            Event::Crash { unit, .. } => s[team(*unit)].crashes += 1,
            Event::FuelOut { unit } => s[team(*unit)].fuel_outs += 1,
            Event::Radio { from, .. } => s[team(*from)].messages += 1,
            _ => {}
        }
    }
    s
}

/// One line describing how a match ended.
pub fn describe_result(world: &World) -> String {
    let r = world.result().expect("match is over");
    let names = &world.team_names;
    let how = if r.timeout {
        format!(
            "on points at the time limit ({} : {})",
            r.scores[0], r.scores[1]
        )
    } else {
        format!("by destroying every enemy at tick {}", r.ticks)
    };
    match r.outcome {
        Outcome::Win(t) => format!(
            "{} beats {} {how}",
            names[t as usize],
            names[1 - t as usize]
        ),
        Outcome::Draw => format!("{} and {} draw {how}", names[0], names[1]),
    }
}

/// Win/draw/loss counts from team A's point of view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
    pub timeouts: u32,
}

impl Record {
    pub fn games(&self) -> u32 {
        self.wins + self.draws + self.losses
    }

    /// Wins plus half the draws, as a fraction of games.
    pub fn score(&self) -> f64 {
        if self.games() == 0 {
            return 0.0;
        }
        (self.wins as f64 + 0.5 * self.draws as f64) / self.games() as f64
    }

    fn add(&mut self, outcome: Outcome, a_side: u8, timeout: bool) {
        match outcome {
            Outcome::Win(t) if t == a_side => self.wins += 1,
            Outcome::Win(_) => self.losses += 1,
            Outcome::Draw => self.draws += 1,
        }
        self.timeouts += timeout as u32;
    }
}

/// Results of [`bench`], per map, from team A's point of view.
pub struct BenchReport {
    pub per_map: Vec<(String, Record)>,
    /// Crashes and fuel-outs summed over all matches, for [team A, team B].
    pub crashes: [u32; 2],
    pub fuel_outs: [u32; 2],
}

impl BenchReport {
    pub fn total(&self) -> Record {
        let mut t = Record::default();
        for (_, r) in &self.per_map {
            t.wins += r.wins;
            t.draws += r.draws;
            t.losses += r.losses;
            t.timeouts += r.timeouts;
        }
        t
    }
}

/// Plays `a` against `b` on every map for seeds `0..n`, once from each side
/// of the map, using `threads` threads.
pub fn bench(
    a: &Team,
    b: &Team,
    maps: &[Map],
    n: u64,
    max_ticks: u64,
    threads: usize,
) -> anyhow::Result<BenchReport> {
    // Jobs: (map index, seed, side A plays on).
    let jobs: Vec<(usize, u64, u8)> = (0..maps.len())
        .flat_map(|m| (0..n).flat_map(move |seed| [(m, seed, 0u8), (m, seed, 1u8)]))
        .collect();
    let next = AtomicUsize::new(0);
    let records = Mutex::new(vec![Record::default(); maps.len()]);
    let health = Mutex::new(([0u32; 2], [0u32; 2]));
    let error: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(m, seed, side)) = jobs.get(i) else {
                        break;
                    };
                    let teams = if side == 0 { [a, b] } else { [b, a] };
                    match play(teams, maps[m].clone(), seed, max_ticks) {
                        Ok((world, frames)) => {
                            let r = world.result().expect("match is over");
                            records.lock().unwrap()[m].add(r.outcome, side, r.timeout);
                            let stats = team_stats(&world, &frames);
                            let mut h = health.lock().unwrap();
                            for (t, s) in stats.iter().enumerate() {
                                // Index by team A / team B, not by map side.
                                let who = if t as u8 == side { 0 } else { 1 };
                                h.0[who] += s.crashes;
                                h.1[who] += s.fuel_outs;
                            }
                        }
                        Err(e) => {
                            *error.lock().unwrap() = Some(e);
                            break;
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = error.into_inner().unwrap() {
        return Err(e);
    }
    let records = records.into_inner().unwrap();
    let (crashes, fuel_outs) = health.into_inner().unwrap();
    Ok(BenchReport {
        per_map: maps.iter().map(|m| m.name.clone()).zip(records).collect(),
        crashes,
        fuel_outs,
    })
}

impl Record {
    /// The same games from the other team's point of view.
    pub fn flipped(&self) -> Record {
        Record {
            wins: self.losses,
            losses: self.wins,
            ..self.clone()
        }
    }

    fn merge(&mut self, o: &Record) {
        self.wins += o.wins;
        self.draws += o.draws;
        self.losses += o.losses;
        self.timeouts += o.timeouts;
    }
}

/// Results of [`league`]: every pair of teams benched against each other.
pub struct LeagueReport {
    pub names: Vec<String>,
    /// `records[i][j]`: team i against team j, from i's point of view. The
    /// diagonal is empty.
    pub records: Vec<Vec<Record>>,
    /// Crashes and fuel-outs per team, summed over all its matches.
    pub crashes: Vec<u32>,
    pub fuel_outs: Vec<u32>,
}

impl LeagueReport {
    /// Team i's score averaged over its opponents, each weighted equally.
    pub fn average(&self, i: usize) -> f64 {
        let others = self.names.len().saturating_sub(1).max(1);
        (0..self.names.len())
            .filter(|&j| j != i)
            .map(|j| self.records[i][j].score())
            .sum::<f64>()
            / others as f64
    }

    /// Team i's games against everyone.
    pub fn overall(&self, i: usize) -> Record {
        let mut r = Record::default();
        for (j, rec) in self.records[i].iter().enumerate() {
            if j != i {
                r.merge(rec);
            }
        }
        r
    }

    /// Team indexes, best average score first (ties by name).
    pub fn ranking(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.names.len()).collect();
        order.sort_by(|&a, &b| {
            self.average(b)
                .total_cmp(&self.average(a))
                .then_with(|| self.names[a].cmp(&self.names[b]))
        });
        order
    }
}

/// A round-robin: [`bench`] between every pair of teams.
pub fn league(
    teams: &[Team],
    maps: &[Map],
    n: u64,
    max_ticks: u64,
    threads: usize,
) -> anyhow::Result<LeagueReport> {
    if teams.len() < 2 {
        bail!("a league needs at least two teams");
    }
    for (i, t) in teams.iter().enumerate() {
        if teams[..i].iter().any(|o| o.name == t.name) {
            bail!(
                "two teams are named {:?}; give each team its own name",
                t.name
            );
        }
    }
    let k = teams.len();
    let mut report = LeagueReport {
        names: teams.iter().map(|t| t.name.clone()).collect(),
        records: vec![vec![Record::default(); k]; k],
        crashes: vec![0; k],
        fuel_outs: vec![0; k],
    };
    for i in 0..k {
        for j in i + 1..k {
            let b = bench(&teams[i], &teams[j], maps, n, max_ticks, threads)?;
            let total = b.total();
            report.records[j][i] = total.flipped();
            report.records[i][j] = total;
            for (t, who) in [i, j].into_iter().enumerate() {
                report.crashes[who] += b.crashes[t];
                report.fuel_outs[who] += b.fuel_outs[t];
            }
        }
    }
    Ok(report)
}

/// Builds a self-contained HTML page that plays back `replay`.
pub fn replay_html(replay: &Replay) -> anyhow::Result<String> {
    let json = serde_json::to_string(replay)?;
    // Keep the JSON from closing the <script> element early.
    let json = json.replace("</", "<\\/");
    Ok(VIEWER_HTML.replacen("__REPLAY_JSON__", &json, 1))
}
