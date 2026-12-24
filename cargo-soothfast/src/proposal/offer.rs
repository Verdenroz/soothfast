//! What the verdict offers a comment to accept.

use std::fs;
use std::path::{Path, PathBuf};

use super::section::section;
use super::{Proposal, checksum, read};
use crate::init::bot::accept_enabled;
use crate::verdict::BODY_LIMIT;

const TOO_MUCH: &str = "\nThere is too much to accept from a comment; \
    run `cargo soothfast gate accept` or `cargo soothfast docs accept` instead.\n";

/// The pull request a proposal is for, and where its file goes.
pub struct Target {
    pub pull_request: u64,
    pub head: String,
    pub dir: PathBuf,
}

/// What the comment says, and the checksum of the file written beside it
/// when there is one.
#[derive(Debug, PartialEq)]
pub struct Offer {
    pub section: String,
    pub checksum: Option<String>,
}

/// Writes `proposal.json` for what the lanes under `results` recorded and
/// returns the section offering it. Nothing is offered unless `config` turns
/// accepting on. Past the contract's caps, or half the comment, the section
/// only points at the CLI.
pub fn offer(results: &Path, target: &Target, config: &str) -> Result<Option<Offer>, String> {
    // A typo in the key must not cost the pull request its verdict.
    let enabled = accept_enabled(config).unwrap_or_else(|e| {
        eprintln!("soothfast: warning: soothfast.toml: {e}");
        false
    });
    let found = if enabled {
        read(results)
    } else {
        Proposal::default()
    };
    if found.is_empty() {
        return Ok(None);
    }
    let Some((file, section)) = fitting(&found, target) else {
        return Ok(Some(Offer {
            section: TOO_MUCH.into(),
            checksum: None,
        }));
    };
    let path = target.dir.join("proposal.json");
    fs::create_dir_all(&target.dir)
        .and_then(|()| fs::write(&path, &file))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(Offer {
        section,
        checksum: Some(checksum(&file)),
    }))
}

/// The proposal's file and section, when both are within their limits.
fn fitting(found: &Proposal, target: &Target) -> Option<(Vec<u8>, String)> {
    let file = found.file(target.pull_request, &target.head)?;
    let section = section(found, &target.head, &checksum(&file));
    (section.chars().count() <= BODY_LIMIT / 2).then_some((file, section))
}

#[cfg(test)]
mod tests;
