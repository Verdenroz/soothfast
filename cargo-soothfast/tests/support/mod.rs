//! A project with no cargo workspace, gated from imported results.

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Project {
    pub root: PathBuf,
}

pub struct Ran {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

fn pyperf(seconds: f64) -> String {
    let runs = serde_json::json!([{ "values": [seconds, seconds, seconds] }]);
    serde_json::json!({ "benchmarks": [{ "metadata": { "name": "b" }, "runs": runs }] }).to_string()
}

impl Project {
    pub fn new(tag: &str) -> Project {
        let root =
            std::env::temp_dir().join(format!("soothfast-accept-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = Project { root };
        project.put("soothfast.toml", "");
        project.put("src/util.py", "def parse():\n    return 1\n");
        project
    }

    pub fn put(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub fn page(&self, rel: &str, target: &str) {
        self.put(
            rel,
            &format!(
                "# Page\n\n<!-- soothfast:bind {target} -->\nprose\n<!-- /soothfast:bind -->\n"
            ),
        );
    }

    /// The lockfile of a repository that locks binds one file each.
    pub fn folder_lock(&self) {
        self.put("soothfast.lock", "{\"version\":3,\"binds\":{}}\n");
    }

    pub fn sink(&self) -> PathBuf {
        self.root.join("out/job.accept")
    }

    pub fn acceptable(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.sink()).unwrap();
        text.lines().map(String::from).collect()
    }

    pub fn soothfast(&self, args: &[&str], sink: Option<&Path>) -> Ran {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-soothfast"));
        cmd.arg("soothfast")
            .args(args)
            .current_dir(&self.root)
            .env_remove("SOOTHFAST_ACCEPTABLE")
            .envs(sink.map(|s| ("SOOTHFAST_ACCEPTABLE", s)));
        let out = cmd.output().unwrap();
        Ran {
            code: out.status.code().unwrap(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn gate_to(&self, seconds: f64, sink: Option<&Path>) -> Ran {
        self.put("ref.json", &pyperf(0.001));
        self.put("cur.json", &pyperf(seconds));
        std::fs::create_dir_all(self.sink().parent().unwrap()).unwrap();
        let args = [
            "gate",
            "--import",
            "pyperf",
            "cur.json",
            "--reference-import",
            "pyperf",
            "ref.json",
        ];
        self.soothfast(&args, sink)
    }

    pub fn gate(&self, seconds: f64) -> Ran {
        self.gate_to(seconds, Some(&self.sink()))
    }

    pub fn gate_unrecorded(&self, seconds: f64) -> Ran {
        self.gate_to(seconds, None)
    }

    pub fn docs_check(&self) -> Ran {
        std::fs::create_dir_all(self.sink().parent().unwrap()).unwrap();
        self.soothfast(&["docs", "check"], Some(&self.sink()))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
