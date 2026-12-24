//! From a failing gate and an unlocked bind to the accept a comment offers:
//! the run's own verdict and the rendering `comment.yml` makes for a fork
//! name the same proposal.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use support::Project;

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

const GH: &str = r#"#!/bin/sh
case "$*" in
*"--jq .head.sha") printf '%s\n' "$HEAD_SHA" ;;
*/pulls/*) printf 'open\t%s\tfork/repo\tfeature\n' "$HEAD_SHA" ;;
*"-X POST"*)
  for a; do case $a in body=@*) cp "${a#body=@}" "$STUB_POSTED" ;; esac; done ;;
esac
"#;

/// A run whose gate lane fails and whose docs lane finds an unlocked bind.
fn failing_run(tag: &str, config: &str) -> Project {
    let project = Project::new(tag);
    project.put("soothfast.toml", config);
    project.folder_lock();
    project.page("docs/a.md", "src/util.py#parse");
    let lane = project.root.join("results/soothfast-result-rust-attempt-1");
    std::fs::create_dir_all(&lane).unwrap();
    let lanes: [(&str, &dyn Fn() -> support::Ran); 2] = [
        ("pyperf", &|| project.gate(0.0013)),
        ("docs", &|| project.docs_check()),
    ];
    for (name, run) in lanes {
        let out = run();
        assert_eq!(out.code, 1, "{}", out.stdout);
        std::fs::rename(project.sink(), lane.join(format!("{name}.accept"))).unwrap();
        let record = serde_json::json!({
            "name": name, "kind": "import", "verdict": "regressed",
            "tail": out.stdout, "seconds": 1,
        });
        std::fs::write(lane.join(format!("{name}.json")), record.to_string()).unwrap();
    }
    project.put("bin/gh", GH);
    Command::new("chmod")
        .arg("+x")
        .arg(project.root.join("bin/gh"))
        .status()
        .unwrap();
    project.put("artifact/pr-number", "7\n");
    project
}

struct Posted {
    body: String,
    stdout: String,
}

/// Runs `action/NAME` the way its workflow does.
fn script(project: &Project, name: &str, more: &[(&str, &Path)]) -> Posted {
    let root = &project.root;
    let posted = root.join(format!("{name}.posted"));
    let action = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../action")
        .join(name);
    let out = Command::new("bash")
        .arg(action)
        .current_dir(root)
        .env_clear()
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("CLI", env!("CARGO_BIN_EXE_cargo-soothfast"))
        .env("RESULTS", root.join("results"))
        .env("HEAD_SHA", HEAD)
        .env("GH_TOKEN", "t")
        .env("GITHUB_REPOSITORY", "base/repo")
        .env("STUB_POSTED", &posted)
        .envs(more.iter().copied())
        .output()
        .unwrap();
    Posted {
        body: std::fs::read_to_string(&posted).unwrap_or_default(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
    }
}

/// The run's verdict job, and the step output it leaves the upload.
fn verdict(project: &Project) -> (Posted, PathBuf, String) {
    let temp = project.root.join("own");
    std::fs::create_dir_all(&temp).unwrap();
    let output = temp.join("output");
    let proposal = temp.join("soothfast-accept");
    let posted = script(
        project,
        "verdict.sh",
        &[
            ("RUNNER_TEMP", &temp),
            ("GITHUB_OUTPUT", &output),
            ("PROPOSAL", &proposal),
            ("PR_NUMBER", Path::new("7")),
            ("BASE_REF", Path::new("main")),
        ],
    );
    let output = std::fs::read_to_string(output).unwrap_or_default();
    (posted, proposal.join("proposal.json"), output)
}

fn fork(project: &Project) -> (Posted, PathBuf) {
    let temp = project.root.join("fork");
    std::fs::create_dir_all(&temp).unwrap();
    let artifact = project.root.join("artifact");
    let posted = script(
        project,
        "fork-comment.sh",
        &[
            ("RUNNER_TEMP", &temp),
            ("ARTIFACT_DIR", &artifact),
            ("HEAD_REPO", Path::new("fork/repo")),
            ("HEAD_BRANCH", Path::new("feature")),
            ("RUN_ID", Path::new("9")),
            ("RUN_ATTEMPT", Path::new("1")),
            ("RUN_CONCLUSION", Path::new("failure")),
            (
                "RUN_URL",
                Path::new("https://github.com/base/repo/actions/runs/9"),
            ),
        ],
    );
    (posted, temp.join("soothfast-accept/proposal.json"))
}

fn section(body: &str) -> &str {
    let from = body
        .find("<!-- soothfast-accept -->")
        .unwrap_or_else(|| panic!("{body}"));
    &body[from..=body.find("<!-- /soothfast-accept -->").unwrap()]
}

#[test]
fn the_fork_rendering_names_the_proposal_the_run_uploads() {
    let project = failing_run("fork", "[bot]\naccept = true\n");
    let (own, file, output) = verdict(&project);
    let checksum = output
        .strip_prefix("accept_checksum=")
        .unwrap_or_else(|| panic!("{output:?} {}", own.stdout))
        .trim();
    assert_eq!(checksum.len(), 32, "{checksum}");
    let want = format!("/soothfast accept 0123456789ab {checksum}\ngate pyperf::b\nreason: \n");
    assert!(own.body.contains(&want), "{}", own.body);
    assert!(
        own.body
            .contains("\ndocs src/util.py#parse\n    docs/a.md:3\n"),
        "{}",
        own.body
    );
    assert!(own.body.find("soothfast-accept").unwrap() < own.body.find("### `pyperf`").unwrap());
    let written = std::fs::read(&file).unwrap();
    let proposal: serde_json::Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(proposal["pull_request"], 7);
    assert_eq!(proposal["head"], HEAD);
    assert_eq!(proposal["gate"][0]["item"], "pyperf::b");
    assert_eq!(proposal["docs"][0]["item"], "src/util.py#parse");

    let (forked, forked_file) = fork(&project);
    assert_eq!(section(&forked.body), section(&own.body));
    assert_eq!(std::fs::read(forked_file).unwrap(), written);
}

#[test]
fn without_the_key_nothing_is_offered_or_handed_to_the_upload() {
    let project = failing_run("off", "[bot]\nlabels = true\n");
    let (own, file, output) = verdict(&project);
    assert!(own.body.contains("## soothfast verdict"), "{}", own.body);
    assert!(!own.body.contains("soothfast-accept"), "{}", own.body);
    assert!(!file.exists());
    assert_eq!(output, "");
}
