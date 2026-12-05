//! The registry's functions hashed in a real bench binary with no mocks,
//! routes or fixtures, whose empty `linkme_*` sections all end where
//! `__stop_linkme_MEASURED` points.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use super::{Binary, EXE, command_text, strip_llvm};

fn build(root: &Path) -> std::path::PathBuf {
    let soothfast = Path::new(env!("CARGO_MANIFEST_DIR")).join("../soothfast");
    let files = [
        (
            "Cargo.toml",
            format!(
                "[package]\nname = \"nobins\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nsoothfast = {{ path = {:?}, features = [\"runner\"] }}\n\n[[bench]]\nname = \"b\"\nharness = false\n\n[workspace]\n",
                soothfast.canonicalize().unwrap()
            ),
        ),
        (
            "benches/b.rs",
            "soothfast::bench_main!();\n\n#[soothfast::bench(group = \"g\")]\nfn one() {\n    soothfast::keep(1 + 1);\n}\n".to_string(),
        ),
    ];
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let out = Command::new(env!("CARGO"))
        .args([
            "build",
            "--bench",
            "b",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(root.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once("\"executable\":\"")?.1.split_once('"'))
        .map(|(path, _)| path.into())
        .next_back()
        .unwrap()
}

#[test]
fn every_function_of_a_bench_without_mocks_routes_or_fixtures_is_hashed() {
    let root = std::env::temp_dir().join(format!("soothfast-benchbin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let exe = build(&root);
    let listing = command_text("nm", &["-S", "--defined-only"], &exe).unwrap();
    let wanted: BTreeSet<String> = listing
        .lines()
        .filter_map(|l| l.split_whitespace().last())
        .filter(|n| n.contains("measured_items") || n.contains("3one"))
        .map(|n| strip_llvm(n).into_owned())
        .collect();
    assert!(wanted.len() >= 2, "{wanted:?}");
    let binary = Binary::open(&exe, &wanted, &[]).unwrap();
    let functions: Vec<(String, String)> = wanted.iter().map(|n| (EXE.into(), n.clone())).collect();
    assert_eq!(binary.first_unhashed(&functions), None);
    assert!(binary.code_key(&functions).is_some());
    std::fs::remove_dir_all(root).unwrap();
}
