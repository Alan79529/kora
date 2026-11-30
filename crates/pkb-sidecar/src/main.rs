use std::io::{stdin, stdout};
use std::path::PathBuf;

use anyhow::{Context, Result};
use pkb_engine::paths::Paths;
use pkb_engine::Engine;

fn main() -> Result<()> {
    let paths = vault_paths()?;
    paths
        .ensure_layout()
        .with_context(|| format!("failed to create vault layout at {}", paths.root.display()))?;
    let engine = Engine::open(paths).context("failed to open PKB engine")?;
    pkb_rpc::serve(stdin().lock(), stdout().lock(), engine).context("rpc serve failed")?;
    Ok(())
}

fn vault_paths() -> Result<Paths> {
    if let Some(root) = std::env::var_os("PKB_VAULT") {
        return Ok(Paths {
            root: PathBuf::from(root),
        });
    }
    if let Some(project) = std::env::var_os("PKB_PROJECT_ROOT") {
        return Ok(Paths::project(project));
    }
    if let Some(home) = std::env::var_os("DSH_HOME") {
        return Ok(Paths::global(home));
    }
    let cwd = std::env::current_dir().context("failed to read current directory")?;
    Ok(Paths::project(cwd))
}
