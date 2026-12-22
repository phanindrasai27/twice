#![cfg(target_os = "linux")]

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("twice-cli-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_twice")).args(args).output().unwrap()
}
fn check(dir: &Path) -> Output {
    cli(&["check", dir.to_str().unwrap(), "--json", "--quiet"])
}
fn seed_example(name: &str, dir: &Temp) {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(name);
    for name in ["claim.json", "run.py"] {
        fs::copy(example.join(name), dir.0.join(name)).unwrap();
    }
}
fn authored_bundle(dir: &Temp, script: &str) {
    let claim = json!({"command":"python3 run.py","claimed":1,"tasks":20,"repeats":3,"timeout_secs":5});
    fs::write(dir.0.join("claim.json"), claim.to_string()).unwrap();
    fs::write(dir.0.join("run.py"), script).unwrap();
}

#[test]
fn reproducible_example_and_report_round_trip() {
    let dir = Temp::new();
    seed_example("stable", &dir);
    let run = check(&dir.0);
    assert_eq!(run.status.code(), Some(0));
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(report["verdict"], "reproduced");
    assert_eq!(report["claim"]["tasks"], 20);
    assert_eq!(report["runs"].as_array().unwrap().len(), 5);
    assert_eq!(report["stats"]["mean"].as_f64(), Some(14.0));
    assert!(cli(&["verify", dir.0.join("report.json").to_str().unwrap()]).status.success());
}

#[test]
fn flaky_claim_returns_one_and_records_disagreement() {
    let dir = Temp::new();
    seed_example("flaky", &dir);
    let run = check(&dir.0);
    assert_eq!(run.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(report["verdict"], "not-reproduced");
    assert_eq!(report["stats"]["mean"].as_f64(), Some(11.0));
    assert_eq!(report["stats"]["unstable_tasks"], 19);
}

#[test]
fn underpowered_claim_returns_two() {
    let dir = Temp::new();
    seed_example("underpowered", &dir);
    let run = check(&dir.0);
    assert_eq!(run.status.code(), Some(2));
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(report["verdict"], "underpowered");
    assert_eq!(report["runs"].as_array().unwrap().len(), 2);
}

#[test]
fn partial_result_cannot_be_called_reproduced() {
    let dir = Temp::new();
    authored_bundle(&dir, "import os, json\nwith open(os.environ['TWICE_RESULTS'], 'w') as f:\n    print(json.dumps({'task':'t1','pass':True}), file=f)\n");
    let run = check(&dir.0);
    assert_eq!(run.status.code(), Some(3));
    assert!(run.stdout.is_empty());
    assert!(String::from_utf8_lossy(&run.stderr).contains("reported 1 tasks; claim declares 20"));
}

#[test]
fn duplicate_ids_cannot_be_called_reproduced() {
    let dir = Temp::new();
    authored_bundle(&dir, "import os, json\nwith open(os.environ['TWICE_RESULTS'], 'w') as f:\n    for i in range(20):\n        print(json.dumps({'task':'t1','pass':i==0}), file=f)\n");
    let run = check(&dir.0);
    assert_eq!(run.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&run.stderr).contains("duplicate task ID"));
}

#[test]
fn task_sets_must_match_across_runs() {
    let dir = Temp::new();
    authored_bundle(&dir, "import os, json\nwith open(os.environ['TWICE_RESULTS'], 'w') as f:\n    for i in range(20):\n        print(json.dumps({'task':f\"{i}-{os.environ['TWICE_RUN']}\",'pass':i==0}), file=f)\n");
    let run = check(&dir.0);
    assert_eq!(run.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&run.stderr).contains("different set of task IDs"));
}
