//! `supremacy new`: create a ready-to-build bot project.

use anyhow::{Context, bail};
use std::path::{Path, PathBuf};

/// The starter bot. It is also built and linted as `bots/starter`, so every
/// check proves that a new project compiles.
pub const STARTER_BOT: &str = include_str!("../../../bots/starter/src/lib.rs");

/// The repository, for a Git dependency on the SDK when no local copy is found.
pub const REPO_URL: &str = "https://github.com/brentjohnson/supremacy";

/// Where a new project gets the Rust SDK from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SdkSource {
    /// A local copy, by absolute path.
    Path(PathBuf),
    /// The SDK in the GitHub repository.
    Git,
}

impl SdkSource {
    /// A local `sdk/rust` next to an ancestor of the executable (the repo this
    /// binary was built in), or else the GitHub repository.
    pub fn find() -> SdkSource {
        if let Ok(exe) = std::env::current_exe() {
            for dir in exe.ancestors().skip(1) {
                let sdk = dir.join("sdk/rust");
                if sdk.join("Cargo.toml").is_file() {
                    return SdkSource::Path(sdk.canonicalize().unwrap_or(sdk));
                }
            }
        }
        SdkSource::Git
    }

    fn dependency(&self) -> String {
        match self {
            SdkSource::Path(p) => {
                format!("{{ path = {} }}", toml_string(&p.to_string_lossy()))
            }
            SdkSource::Git => format!("{{ git = {} }}", toml_string(REPO_URL)),
        }
    }
}

fn toml_string(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// Checks a bot name: it becomes the directory, the crate and the team name.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    let ok_chars = name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if name.is_empty()
        || name.len() > 32
        || !ok_chars
        || !name.starts_with(|c: char| c.is_ascii_lowercase())
    {
        bail!(
            "bad bot name {name:?}: use up to 32 lowercase letters, digits, '-' and '_', \
             starting with a letter"
        );
    }
    Ok(())
}

/// The files of a new project, as (relative path, contents).
pub fn project_files(name: &str, sdk: &SdkSource) -> Vec<(&'static str, String)> {
    let crate_name = name.replace('-', "_");
    let cargo = format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

# Bots are WebAssembly libraries.
[lib]
crate-type = ["cdylib"]

[dependencies]
supremacy-sdk = {dep}

# Small, fast WebAssembly: bots run on a fuel budget every tick.
[profile.release]
opt-level = 3
lto = true
codegen-units = 1
panic = "abort"

[profile.dev]
panic = "abort"

# A bot is a project of its own, even when it sits inside another one.
[workspace]
"#,
        dep = sdk.dependency()
    );
    let team = format!(
        r#"# Your team: the bot program and the squad it drives.
name = "{name}"
wasm = "target/wasm32-unknown-unknown/release/{crate_name}.wasm"
# Squads cost at most 12 points, with up to 4 units of each kind:
# tank 4, artillery 5, scout 2.
squad = ["tank", "tank", "scout", "scout"]
"#
    );
    let readme = format!(
        r#"# {name}

A Supremacy bot. The program is in `src/lib.rs`, the squad in `team.toml`.

```sh
cargo build --release
supremacy check team.toml
supremacy run team.toml <other-team>/team.toml --html replay.html
```

See `docs/first-bot.md` in the Supremacy repository for a walkthrough.
"#
    );
    vec![
        ("Cargo.toml", cargo),
        ("team.toml", team),
        ("src/lib.rs", STARTER_BOT.to_string()),
        (
            ".cargo/config.toml",
            "# Build for WebAssembly by default.\n[build]\ntarget = \"wasm32-unknown-unknown\"\n"
                .to_string(),
        ),
        (
            "rust-toolchain.toml",
            "# rustup installs the WebAssembly target on first build.\n[toolchain]\nchannel = \"stable\"\ntargets = [\"wasm32-unknown-unknown\"]\n"
                .to_string(),
        ),
        (".gitignore", "/target\nreplay.html\n*.replay.json\n".to_string()),
        ("README.md", readme),
    ]
}

/// Creates the project `parent/name`. Refuses to touch a directory that
/// already exists and is not empty.
pub fn new_project(parent: &Path, name: &str, sdk: &SdkSource) -> anyhow::Result<PathBuf> {
    check_name(name)?;
    let dir = parent.join(name);
    if dir.exists()
        && std::fs::read_dir(&dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .next()
            .is_some()
    {
        bail!("{} already exists and is not empty", dir.display());
    }
    for (rel, text) in project_files(name, sdk) {
        let path = dir.join(rel);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).with_context(|| format!("creating {}", p.display()))?;
        }
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["a", "my_bot", "tank-rush-2"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "2fast", "My", "a b", "../x", "-x", &"a".repeat(33)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn manifests_parse() {
        for sdk in [SdkSource::Path("/x/\"sdk\"".into()), SdkSource::Git] {
            let files = project_files("my-bot", &sdk);
            let get = |n: &str| files.iter().find(|(p, _)| *p == n).unwrap().1.clone();
            let cargo: toml::Table = toml::from_str(&get("Cargo.toml")).unwrap();
            let dep = &cargo["dependencies"]["supremacy-sdk"];
            match &sdk {
                SdkSource::Path(p) => assert_eq!(dep["path"].as_str(), p.to_str()),
                SdkSource::Git => assert_eq!(dep["git"].as_str(), Some(REPO_URL)),
            }
            let team: toml::Table = toml::from_str(&get("team.toml")).unwrap();
            assert_eq!(
                team["wasm"].as_str(),
                Some("target/wasm32-unknown-unknown/release/my_bot.wasm")
            );
        }
    }
}
