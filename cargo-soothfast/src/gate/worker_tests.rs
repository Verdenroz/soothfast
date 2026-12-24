//! An accept soothfast-bot's Worker wrote raises the gate's ceiling.

use std::path::Path;

use serde_json::{Value, json};

use super::test_support::{ctx, gate_failures_with};
use crate::gate_lock;
use crate::invoke::{ItemMetrics, Run};
use crate::test::fixture::TempDir;

#[test]
fn the_workers_gate_file_waives_the_regression_it_accepted() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bot/test/fixtures/lock-files.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let item = "demo::Wrapper<T, U>::get";
    let entry = (fixture["gate"].as_array().unwrap().iter())
        .find(|e| e["item"] == item)
        .unwrap();
    let root = TempDir::new("worker-gate");
    let file = root.join(entry["path"].as_str().unwrap());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, entry["content"].as_str().unwrap()).unwrap();

    let reference = json!({ "version": 1, "items": { item: {
        "fingerprint": entry["base_fingerprint"],
        "perfcnt": { "instructions": entry["reference"]["instructions"].as_f64().unwrap() as u64 },
    } } });
    let mut current = Run::default();
    let accepted = entry["metrics"]["instructions"].as_f64().unwrap() as u64;
    current.items.insert(
        item.into(),
        ItemMetrics {
            instructions: Some(accepted),
            ..ItemMetrics::default()
        },
    );
    let failures = |accepts| {
        let mut ctx = ctx();
        ctx.accepts = accepts;
        gate_failures_with(&reference, &current, ctx).0
    };
    assert_eq!(failures(gate_lock::Accepts::default()), 1);
    assert_eq!(failures(gate_lock::load(&root).unwrap()), 0);
}
