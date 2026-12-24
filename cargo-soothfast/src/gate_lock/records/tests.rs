use super::*;
use crate::test::fixture::TempDir;

fn folder_with(name: &str, text: &str, tag: &str) -> TempDir {
    let root = TempDir::new(tag);
    std::fs::create_dir_all(root.join(DIR)).unwrap();
    std::fs::write(root.join(DIR).join(name), text).unwrap();
    root
}

#[test]
fn a_record_is_read_from_its_file() {
    let name = "pkg.bench@0000000000000000.json";
    let text = r#"{"version":1,"item":"pkg::bench","base_fingerprint":"base",
        "head_fingerprint":"head","metrics":{"ir":120.0},"reference":{"ir":100.0},
        "justifications":[{"text":"why","accepted_unix":7}],"supersedes":["a"]}"#;
    let root = folder_with(name, text, "records-read");
    let expected = Record {
        name: name.into(),
        item: "pkg::bench".into(),
        base_fingerprint: "base".into(),
        head_fingerprint: "head".into(),
        metrics: [("ir".to_string(), 120.0)].into(),
        reference: [("ir".to_string(), 100.0)].into(),
        justifications: vec![Justification {
            text: "why".into(),
            accepted_unix: 7,
        }],
        supersedes: vec!["a".into()],
    };
    assert_eq!(read(&root).unwrap(), vec![expected]);
}

#[test]
fn a_missing_folder_holds_nothing_and_dotfiles_are_skipped() {
    let empty = TempDir::new("records-missing");
    assert_eq!(read(&empty).unwrap(), Vec::new());
    let root = folder_with(".gitkeep", "", "records-dotfiles");
    assert_eq!(read(&root).unwrap(), Vec::new());
}

#[test]
fn an_unreadable_file_is_an_error_naming_it() {
    for (name, text) in [
        ("a@0000000000000000.json", "not json"),
        ("b@0000000000000000.json", r#"{"version":1}"#),
        ("c@0000000000000000.json", r#"{"version":2,"item":"i"}"#),
        ("notes.txt", "{}"),
    ] {
        let root = folder_with(name, text, "records-bad");
        let error = read(&root).unwrap_err();
        assert!(error.contains(name), "{error}");
    }
}
