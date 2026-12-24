//! `gate migrate`: moves the entries of `soothfast-gate.lock` into records.

use std::path::Path;

use super::outcome::err;
use crate::gate_lock;
use crate::invoke;

pub(super) fn migrate_cmd(args: &[String]) -> i32 {
    if let Some(arg) = args.first() {
        return err(&format!("unknown gate migrate arg {arg:?}"));
    }
    let migrated = invoke::workspace_root()
        .map_err(|e| format!("failed to resolve workspace root: {e}"))
        .and_then(|root| migrate(&root));
    match migrated {
        Ok(()) => 0,
        Err(e) => err(&e),
    }
}

fn migrate(root: &Path) -> Result<(), String> {
    let Some(moves) = gate_lock::migrate(root)? else {
        println!("gate migrate: no {}, nothing to move", gate_lock::LOCKFILE);
        return Ok(());
    };
    for (id, record) in moves {
        match record {
            Some(name) => println!("gate migrate: {id} moved to {name}"),
            None => println!("gate migrate: {id} is already held by records"),
        }
    }
    println!("gate migrate: deleted {}", gate_lock::LOCKFILE);
    Ok(())
}
