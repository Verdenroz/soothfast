//! `gate` and `docs check` record what an accept would write in the file
//! `SOOTHFAST_ACCEPTABLE` names, and print and exit as they do without it.

#[allow(dead_code)]
mod support;

use serde_json::Value;
use support::Project;

#[test]
fn a_failing_imported_gate_records_the_accept_it_would_take() {
    let project = Project::new("gate");
    let out = project.gate(0.0013);
    assert_eq!(out.code, 1, "{}", out.stdout);
    let lines = project.acceptable();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let entry: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(entry["gate"]["item"], "pyperf::b");
    assert_eq!(entry["gate"]["base_fingerprint"], "");
    assert_eq!(entry["gate"]["supersedes"], serde_json::json!([]));
    assert_eq!(entry["gate"]["metrics"]["walltime_median_ns"], 1_300_000.0);
    assert_eq!(
        entry["gate"]["reference"]["walltime_median_ns"],
        1_000_000.0
    );
    assert_eq!(out.stdout, project.gate_unrecorded(0.0013).stdout);
}

#[test]
fn a_passing_gate_records_nothing() {
    let project = Project::new("gate-pass");
    assert_eq!(project.gate(0.001).code, 0);
    assert!(!project.sink().exists());
}

#[test]
fn an_unwritable_sink_is_a_warning_and_not_a_failure() {
    let project = Project::new("unwritable");
    std::fs::create_dir_all(project.sink()).unwrap();
    let out = project.gate(0.0013);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("warning"), "{}", out.stderr);
}

#[test]
fn unlocked_and_stale_binds_are_recorded_with_every_page_line() {
    let project = Project::new("docs");
    project.folder_lock();
    project.page("docs/a.md", "src/util.py#parse");
    project.page("docs/b.md", "src/util.py#parse");
    let out = project.docs_check();
    assert_eq!(out.code, 1, "{}", out.stdout);
    let lines = project.acceptable();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let entry: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(entry["docs"]["item"], "src/util.py#parse");
    assert_eq!(
        entry["docs"]["at"],
        serde_json::json!(["docs/a.md:3", "docs/b.md:3"])
    );
    assert_eq!(entry["docs"]["fingerprint"].as_str().unwrap().len(), 16);
}

#[test]
fn a_lock_off_the_folder_layout_records_nothing() {
    let project = Project::new("docs-old");
    project.put("soothfast.lock", "{\"version\":2,\"binds\":{}}\n");
    project.page("docs/a.md", "src/util.py#parse");
    assert_eq!(project.docs_check().code, 1);
    assert!(!project.sink().exists());
}
