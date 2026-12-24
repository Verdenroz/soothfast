use super::*;
use crate::test::fixture::TempRepo;
use std::cell::{Cell, RefCell};

struct Fake {
    calls: RefCell<Vec<String>>,
    tag: Option<&'static str>,
    fail_on: Option<&'static str>,
    changed: bool,
    asked_about: RefCell<Vec<String>>,
    hook_ran: Cell<bool>,
    restored: RefCell<Vec<String>>,
    warnings: RefCell<Vec<String>>,
    removed_accepts: Vec<String>,
}

impl Fake {
    fn new() -> Fake {
        Fake {
            calls: RefCell::new(Vec::new()),
            tag: None,
            fail_on: None,
            changed: false,
            asked_about: RefCell::new(Vec::new()),
            hook_ran: Cell::new(false),
            restored: RefCell::new(Vec::new()),
            removed_accepts: Vec::new(),
            warnings: RefCell::new(Vec::new()),
        }
    }

    fn record(&self, call: String) -> i32 {
        let code = i32::from(self.fail_on.is_some_and(|f| call.starts_with(f)));
        self.calls.borrow_mut().push(call);
        code
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl Host for Fake {
    fn cli(&self, args: &[String]) -> i32 {
        self.record(args.join(" "))
    }

    fn hook(&self, script: &str) -> i32 {
        self.hook_ran.set(true);
        self.record(format!("hook {script}"))
    }

    fn latest_tag(&self) -> Option<String> {
        self.tag.map(String::from)
    }

    fn changed(&self, paths: &[String]) -> bool {
        *self.asked_about.borrow_mut() = paths.to_vec();
        self.changed
    }

    fn removed_accepts(&self) -> Option<Vec<String>> {
        Some(self.removed_accepts.clone())
    }

    fn stageable(&self, _: &str) -> bool {
        true
    }

    fn restore(&self, paths: &[String]) {
        self.restored.borrow_mut().extend(paths.iter().cloned());
    }

    fn warn(&self, message: &str) {
        self.warnings.borrow_mut().push(message.to_string());
    }
}

fn steps(inputs: &Inputs) -> Vec<Step> {
    plan(inputs).into_iter().map(|(step, _)| step).collect()
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn inputs() -> Inputs {
    Inputs {
        baseline: "base".into(),
        changelog: true,
        ..Inputs::default()
    }
}

fn everything() -> Inputs {
    Inputs {
        gated: strings(&["core", "docs", "tools"]),
        changelog_packages: strings(&["core", "docs"]),
        specs: strings(&["api"]),
        sdks: vec![Sdk {
            package: "api".into(),
            paths: strings(&["api/sdk/python"]),
        }],
        captures: vec![Regenerated {
            package: "api".into(),
            paths: strings(&["README.md"]),
            pages: strings(&["README.md", "docs/guide.md"]),
        }],
        hook: Some(Hook {
            run: "make gen".into(),
            paths: strings(&["gen", "extra.txt"]),
        }),
        ..inputs()
    }
}

#[test]
fn removed_accepts_are_landed_by_path() {
    let removed = strings(&["soothfast-gate.lock", "soothfast.lock.d/gate/a@0.json"]);
    let host = Fake {
        removed_accepts: removed,
        changed: true,
        ..Fake::new()
    };
    let report = regenerate(&inputs(), &host).unwrap();
    assert_eq!(
        report,
        "paths=soothfast-gate.lock soothfast.lock.d/gate/a@0.json\nchanged=true\n"
    );
    let kept = Fake::new();
    assert_eq!(
        regenerate(&inputs(), &kept).unwrap(),
        "paths=\nchanged=false\n"
    );
}

#[test]
fn nothing_configured_runs_nothing_and_changes_nothing() {
    let host = Fake::new();
    let report = regenerate(&inputs(), &host).unwrap();
    assert_eq!(report, "paths=\nchanged=false\n");
    assert!(host.calls().is_empty());
    assert!(host.asked_about.borrow().is_empty());
}

#[test]
fn each_step_runs_only_when_its_input_is_configured() {
    let only = |inputs: Inputs| steps(&inputs);
    assert_eq!(
        only(Inputs {
            gated: strings(&["core", "tools"]),
            changelog_packages: strings(&["core"]),
            ..inputs()
        }),
        [
            Step::Measure("core".into()),
            Step::Measure("tools".into()),
            Step::Changelog(strings(&["core"]))
        ]
    );
    assert_eq!(
        only(Inputs {
            specs: strings(&["api"]),
            ..inputs()
        }),
        [Step::SpecGen("api".into())]
    );
    assert_eq!(
        only(Inputs {
            sdks: vec![Sdk {
                package: "api".into(),
                paths: strings(&["sdk"])
            }],
            ..inputs()
        }),
        [Step::SdkGen("api".into())]
    );
    assert_eq!(
        only(Inputs {
            captures: vec![Regenerated {
                package: "api".into(),
                ..Regenerated::default()
            }],
            ..inputs()
        }),
        [Step::Capture {
            package: "api".into(),
            paths: Vec::new()
        }]
    );
    assert_eq!(
        only(Inputs {
            hook: Some(Hook {
                run: "x".into(),
                paths: strings(&["p"])
            }),
            ..inputs()
        }),
        [Step::Hook("x".into())]
    );
}

#[test]
fn steps_run_in_order_with_capture_after_the_sdks_and_the_hook_last() {
    let host = Fake {
        tag: Some("v1.2.0"),
        ..Fake::new()
    };
    regenerate(&everything(), &host).unwrap();
    assert_eq!(
        host.calls(),
        [
            "measure -p core --save-baseline base",
            "measure -p docs --save-baseline base",
            "measure -p tools --save-baseline base",
            "report changelog -p core -p docs --against-ref v1.2.0 --baseline base",
            "spec gen -p api",
            "sdk gen -p api",
            "docs capture -p api README.md",
            "hook make gen",
        ]
    );
}

#[test]
fn a_changelog_with_no_tag_lists_the_initial_surface() {
    let host = Fake::new();
    let inputs = Inputs {
        gated: strings(&["core"]),
        baseline: "main".into(),
        ..inputs()
    };
    regenerate(&inputs, &host).unwrap();
    assert_eq!(host.calls()[1], "report changelog -p core --baseline main");
}

#[test]
fn the_changelog_covers_the_gated_packages_unless_it_lists_its_own() {
    let gated = Inputs {
        gated: strings(&["core", "tools"]),
        ..inputs()
    };
    assert_eq!(
        steps(&gated).last(),
        Some(&Step::Changelog(strings(&["core", "tools"])))
    );
    let listed = Inputs {
        changelog_packages: strings(&["core"]),
        ..gated
    };
    assert_eq!(
        steps(&listed).last(),
        Some(&Step::Changelog(strings(&["core"])))
    );
}

#[test]
fn no_changelog_skips_measuring_and_the_changelog() {
    let off = Inputs {
        changelog: false,
        ..everything()
    };
    assert!(
        !steps(&off)
            .iter()
            .any(|s| matches!(s, Step::Measure(_) | Step::Changelog(_)))
    );
    let report = regenerate(&off, &Fake::new()).unwrap();
    assert!(!report.contains("CHANGELOG.md"));
}

#[test]
fn a_repository_with_nothing_gated_or_listed_has_no_changelog_step() {
    assert!(steps(&inputs()).is_empty());
    let listed = Inputs {
        changelog_packages: strings(&["core"]),
        ..inputs()
    };
    assert_eq!(steps(&listed), [Step::Changelog(strings(&["core"]))]);
}

#[test]
fn the_changed_paths_are_printed_for_the_landing_step() {
    let host = Fake {
        changed: true,
        ..Fake::new()
    };
    let report = regenerate(&everything(), &host).unwrap();
    assert_eq!(
        report,
        "paths=CHANGELOG.md *.yaml *.yml *.json api/sdk/python README.md docs/guide.md gen extra.txt\nchanged=true\n"
    );
    assert_eq!(host.asked_about.borrow().len(), 9);
}

#[test]
fn a_failing_step_stops_the_run_and_reports_nothing() {
    let host = Fake {
        fail_on: Some("spec gen"),
        ..Fake::new()
    };
    assert_eq!(regenerate(&everything(), &host), None);
    assert!(!host.hook_ran.get());
    assert_eq!(host.calls().last().unwrap(), "spec gen -p api");
}

#[test]
fn a_failing_capture_warns_and_the_rest_still_lands() {
    let host = Fake {
        fail_on: Some("docs capture -p api"),
        ..Fake::new()
    };
    let mut inputs = everything();
    inputs.captures.push(Regenerated {
        package: "web".into(),
        pages: strings(&["web/README.md"]),
        ..Regenerated::default()
    });
    let report = regenerate(&inputs, &host).unwrap();
    assert_eq!(
        report,
        "paths=CHANGELOG.md *.yaml *.yml *.json api/sdk/python web/README.md gen extra.txt\nchanged=false\n"
    );
    assert_eq!(
        host.calls()[host.calls().len() - 2..],
        ["docs capture -p web", "hook make gen"]
    );
    assert_eq!(*host.restored.borrow(), ["README.md", "docs/guide.md"]);
    let warnings = host.warnings.borrow();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("docs capture -p api failed"));
}

#[test]
fn a_captured_page_with_a_space_in_its_name_stays_one_path() {
    let spaced = Inputs {
        captures: vec![Regenerated {
            package: "api".into(),
            pages: strings(&["docs/Getting Started.md"]),
            ..Regenerated::default()
        }],
        ..inputs()
    };
    let report = regenerate(&spaced, &Fake::new()).unwrap();
    assert!(report.starts_with("paths=docs/Getting?Started.md\n"));
}

#[test]
fn the_hook_needs_paths_to_land() {
    let vars = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(hook(&vars(&[])), Ok(None));
    assert!(hook(&vars(&[("REGEN_RUN", "make")])).is_err());
    let set = hook(&vars(&[("REGEN_RUN", "make"), ("REGEN_PATHS", "a  b")]));
    assert_eq!(
        set,
        Ok(Some(Hook {
            run: "make".into(),
            paths: strings(&["a", "b"])
        }))
    );
}

#[test]
fn arguments_take_a_paths_file_a_baseline_and_no_changelog() {
    let flags = |paths_out: Option<&str>, baseline: &str, changelog| Flags {
        paths_out: paths_out.map(Into::into),
        baseline: baseline.into(),
        changelog,
        probe: false,
    };
    assert_eq!(parse(&[]), Ok(flags(None, "base", true)));
    let args = strings(&["--paths-out", "out.txt", "--baseline", "main"]);
    assert_eq!(parse(&args), Ok(flags(Some("out.txt"), "main", true)));
    let off = strings(&["--no-changelog"]);
    assert_eq!(parse(&off), Ok(flags(None, "base", false)));
    assert!(parse(&strings(&["--probe"])).unwrap().probe);
    assert!(parse(&strings(&["--nope"])).is_err());
    assert!(parse(&strings(&["--paths-out"])).is_err());
}

#[test]
fn sdk_paths_are_relative_to_the_repository_root() {
    let cfg = sdk_config::parse(
        "[[sdk]]\nspec = \"openapi.yaml\"\nlang = \"python\"\nout = \"sdk/py\"\npackage = \"x\"\n",
    )
    .unwrap();
    let paths = sdk_paths(Path::new("/repo"), Path::new("/repo/crates/api"), &cfg);
    assert_eq!(paths, ["crates/api/sdk/py"]);
}

/// [`Fake`] steps, with the accepts and paths read from a real repository.
struct InRepo<'a> {
    fake: Fake,
    root: &'a Path,
}

impl Host for InRepo<'_> {
    fn cli(&self, args: &[String]) -> i32 {
        self.fake.cli(args)
    }
    fn hook(&self, script: &str) -> i32 {
        self.fake.hook(script)
    }
    fn latest_tag(&self) -> Option<String> {
        None
    }
    fn changed(&self, _: &[String]) -> bool {
        true
    }
    fn restore(&self, _: &[String]) {}
    fn removed_accepts(&self) -> Option<Vec<String>> {
        removed_accepts(self.root)
    }
    fn stageable(&self, path: &str) -> bool {
        stageable(self.root, path)
    }
    fn warn(&self, message: &str) {
        self.fake.warn(message)
    }
}

#[test]
fn changed_accepts_stay_unstaged_and_a_spec_file_is_staged() {
    let repo = TempRepo::new("regen-added-record");
    repo.write("openapi.yaml", "one\n");
    repo.write(gate_lock::LOCKFILE, "{}\n");
    repo.commit_all();
    repo.write("openapi.yaml", "two\n");
    let entry = gate_lock::Entry::default();
    gate_lock::write(&repo.root, &[("pkg::b".to_string(), entry)].into()).unwrap();
    let record = gate_lock::Record {
        item: "pkg::a".into(),
        ..gate_lock::Record::default()
    };
    let record = gate_lock::add(&repo.root, record).unwrap();
    let host = InRepo {
        fake: Fake::new(),
        root: &repo.root,
    };
    let inputs = Inputs {
        specs: strings(&["api"]),
        hook: Some(Hook {
            run: "make gen".into(),
            paths: strings(&["."]),
        }),
        ..inputs()
    };
    let report = regenerate(&inputs, &host).unwrap();
    let paths = report
        .lines()
        .next()
        .unwrap()
        .strip_prefix("paths=")
        .unwrap();
    let mut add = vec!["add", "--"];
    add.extend(paths.split(' '));
    repo.git(&add);
    let status = repo.git(&["status", "--porcelain", "--untracked-files=all"]);
    let record = format!("?? {}/{}", gate_lock::DIR, record.name);
    let lock = format!(" M {}", gate_lock::LOCKFILE);
    assert_eq!(status, format!("M  openapi.yaml\n{lock}\n{record}"));
}
