//! Team manifests (`team.toml`): a name, a squad and the bot to run.
//!
//! ```toml
//! name = "spotter-pair"
//! wasm = "../target/wasm32-unknown-unknown/release/spotter_pair.wasm"
//! squad = ["tank", "tank", "scout", "scout"]
//! ```
//!
//! `wasm` is relative to the manifest's directory.

use crate::BotProgram;
use anyhow::{Context, bail};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use supremacy_engine::UnitKind;
use supremacy_engine::units::check_squad;
use supremacy_engine::world::{Brain, TeamSetup};
use wasmtime::Engine;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamFile {
    name: String,
    wasm: PathBuf,
    squad: Vec<String>,
}

/// A loaded, validated team.
pub struct Team {
    pub name: String,
    pub squad: Vec<UnitKind>,
    pub cost: u32,
    pub wasm_path: PathBuf,
    pub program: Arc<BotProgram>,
}

impl Team {
    /// Reads a manifest, checks the squad against the budget and compiles the bot.
    pub fn load(engine: &Engine, manifest: &Path) -> anyhow::Result<Team> {
        let text = std::fs::read_to_string(manifest)
            .with_context(|| format!("reading {}", manifest.display()))?;
        let file: TeamFile =
            toml::from_str(&text).with_context(|| format!("parsing {}", manifest.display()))?;
        let mut squad = Vec::new();
        for s in &file.squad {
            match UnitKind::from_name(s) {
                Some(k) => squad.push(k),
                None => bail!(
                    "{}: unknown unit kind {s:?} (expected tank or scout)",
                    manifest.display()
                ),
            }
        }
        let cost =
            check_squad(&squad).map_err(|e| anyhow::anyhow!("{}: {e}", manifest.display()))?;
        let wasm_path = manifest.parent().unwrap_or(Path::new(".")).join(&file.wasm);
        let bytes = std::fs::read(&wasm_path).with_context(|| {
            format!(
                "reading bot {} (did you build it? try scripts/build-bots.sh)",
                wasm_path.display()
            )
        })?;
        let program = BotProgram::new(engine, &bytes)
            .with_context(|| format!("loading bot {}", wasm_path.display()))?;
        // Fail early if the bot cannot even start.
        program
            .brain()
            .with_context(|| format!("instantiating bot {}", wasm_path.display()))?;
        Ok(Team {
            name: file.name,
            squad,
            cost,
            wasm_path,
            program,
        })
    }

    /// Fresh brains for a new match.
    pub fn setup(&self) -> anyhow::Result<TeamSetup> {
        let mut units = Vec::new();
        for &kind in &self.squad {
            units.push((kind, Box::new(self.program.brain()?) as Box<dyn Brain>));
        }
        Ok(TeamSetup {
            name: self.name.clone(),
            units,
        })
    }
}
