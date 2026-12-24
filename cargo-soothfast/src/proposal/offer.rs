//! What the verdict offers a comment to accept.

use std::fs;
use std::path::{Path, PathBuf};

use super::{checksum, read};
use crate::init::bot::accept_enabled;

/// The pull request a proposal is for, and where its file goes.
pub struct Target {
    pub pull_request: u64,
    pub head: String,
    pub dir: PathBuf,
}

/// Writes `proposal.json` for what the lanes under `results` recorded and
/// returns its checksum. Nothing is offered unless `config` turns accepting
/// on, nor past the contract's caps.
pub fn offer(results: &Path, target: &Target, config: &str) -> Result<Option<String>, String> {
    // A typo in the key must not cost the pull request its verdict.
    let enabled = accept_enabled(config).unwrap_or_else(|e| {
        eprintln!("soothfast: warning: soothfast.toml: {e}");
        false
    });
    let found = if enabled {
        read(results)
    } else {
        Default::default()
    };
    if found.is_empty() {
        return Ok(None);
    }
    let Some(file) = found.file(target.pull_request, &target.head) else {
        return Ok(None);
    };
    let path = target.dir.join("proposal.json");
    fs::create_dir_all(&target.dir)
        .and_then(|()| fs::write(&path, &file))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(checksum(&file)))
}

#[cfg(test)]
mod tests;
