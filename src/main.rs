// twice: re-run a published claim before you believe it.
//
// A claim bundle is a directory with claim.json, the command that produces the
// result, and whatever inputs the command needs. `twice check` runs the command
// N times in a scrubbed, resource-capped environment, collects per-task results,
// and reports whether the claimed number survives the reruns.
//
// Exit codes: 0 reproduced, 1 not reproduced, 2 underpowered, 3 usage or error.

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const SCHEMA: u32 = 1;
const MIN_REPEATS: usize = 3;
const MIN_TASKS: usize = 20;

fn main() {
    // Rust ignores SIGPIPE by default, which turns `twice ... | head` into a panic.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        usage();
        std::process::exit(3);
    }
    let code = match args[0].as_str() {
        "check" => cmd_check(&args[1..]),
        "verify" => cmd_verify(&args[1..]),
        "mcp" => cmd_mcp(),
        "version" | "--version" | "-V" => {
            println!("twice {}", VERSION);
            0
        }
        "help" | "--help" | "-h" => {
            usage();
            0
        }
        other => {
            eprintln!("twice: unknown command '{}'", other);
            usage();
            3
        }
    };
    std::process::exit(code);
}

fn usage() {
    eprintln!(
        "twice {}\n\
         re-run a published claim before you believe it\n\n\
         USAGE\n  \
         twice check <bundle-dir> [--repeats N] [--json] [--quiet]\n  \
         twice verify <report.json>\n  \
         twice mcp\n\n\
         A bundle is a directory with claim.json and the command that produces the result.\n\
         The command writes one JSON object per task to $TWICE_RESULTS: {{\"task\":\"t1\",\"pass\":true}}\n\n\
         EXIT\n  \
         0 reproduced   1 not reproduced   2 underpowered   3 error",
        VERSION
    );
}

// ---------------------------------------------------------------- claim

struct Claim {
    name: String,
    command: String,
    tasks: usize,
    claimed: f64,
    repeats: usize,
    timeout_secs: u64,
    memory_mb: u64,
}

fn read_claim(dir: &Path) -> Result<Claim, String> {
    let path = dir.join("claim.json");
    let raw = fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let v: Value = serde_json::from_str(&raw).map_err(|e| format!("claim.json is not valid JSON: {}", e))?;
    let name = v.get("name").and_then(Value::as_str).unwrap_or("unnamed").to_string();
    let command = v
        .get("command")
        .and_then(Value::as_str)
        .ok_or("claim.json needs a \"command\" string")?
        .to_string();
    let tasks = v.get("tasks").and_then(Value::as_u64).unwrap_or(0) as usize;
    if tasks == 0 {
        return Err("claim.json needs \"tasks\" as a positive integer".into());
    }
    let claimed = v
        .get("claimed")
        .and_then(Value::as_f64)
        .ok_or("claim.json needs \"claimed\" as a number")?;
    let repeats = v.get("repeats").and_then(Value::as_u64).unwrap_or(5) as usize;
    let timeout_secs = v.get("timeout_secs").and_then(Value::as_u64).unwrap_or(300);
    let memory_mb = v.get("memory_mb").and_then(Value::as_u64).unwrap_or(1024);
    Ok(Claim { name, command, tasks, claimed, repeats, timeout_secs, memory_mb })
}

// ---------------------------------------------------------------- hashing

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn bundle_hash(dir: &Path) -> Result<String, String> {
    let mut files: Vec<PathBuf> = Vec::new();
    collect_files(dir, &mut files).map_err(|e| format!("cannot walk bundle: {}", e))?;
    files.sort();
    let mut acc: u64 = 0xcbf29ce484222325;
    for f in files {
        let rel = f.strip_prefix(dir).unwrap_or(&f).to_string_lossy().to_string();
        let mut buf = Vec::new();
        fs::File::open(&f)
            .and_then(|mut fh| fh.read_to_end(&mut buf))
            .map_err(|e| format!("cannot read {}: {}", f.display(), e))?;
        acc ^= fnv1a(rel.as_bytes());
        acc = acc.wrapping_mul(0x100000001b3);
        acc ^= fnv1a(&buf);
        acc = acc.wrapping_mul(0x100000001b3);
    }
    Ok(format!("fnv1a64:{:016x}", acc))
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "target" || name == "report.json" || name == "report.md" {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_dir() {
            collect_files(&path, out)?;
        } else if ft.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- running

struct RunResult {
    index: usize,
    passed: usize,
    total: usize,
    duration_ms: u128,
    tasks: Vec<(String, bool)>,
    error: Option<String>,
    exit_code: Option<i32>,
}

fn run_once(claim: &Claim, bundle: &Path, work: &Path, index: usize) -> RunResult {
    let started = Instant::now();
    let rundir = work.join(format!("run{}", index));
    if let Err(e) = copy_dir(bundle, &rundir) {
        return RunResult {
            index,
            passed: 0,
            total: claim.tasks,
            duration_ms: started.elapsed().as_millis(),
            tasks: Vec::new(),
            error: Some(format!("cannot prepare run dir: {}", e)),
            exit_code: None,
        };
    }
    let results_path = rundir.join("twice-results.jsonl");
    let mem_bytes = claim.memory_mb * 1024 * 1024;

    let mut cmd = Command::new("prlimit");
    cmd.arg(format!("--as={}", mem_bytes))
        .arg(format!("--cpu={}", claim.timeout_secs))
        .arg("--")
        .arg("sh")
        .arg("-c")
        .arg(&claim.command)
        .current_dir(&rundir)
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", &rundir)
        .env("TMPDIR", &rundir)
        .env("TZ", "UTC")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("SOURCE_DATE_EPOCH", "0")
        .env("PYTHONHASHSEED", "0")
        .env("TWICE_RUN", index.to_string())
        .env("TWICE_RESULTS", &results_path)
        .stdout(Stdio::from(
            fs::File::create(rundir.join("stdout.log")).unwrap_or_else(|_| fs::File::create("/dev/null").unwrap()),
        ))
        .stderr(Stdio::from(
            fs::File::create(rundir.join("stderr.log")).unwrap_or_else(|_| fs::File::create("/dev/null").unwrap()),
        ));

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return RunResult {
                index,
                passed: 0,
                total: claim.tasks,
                duration_ms: started.elapsed().as_millis(),
                tasks: Vec::new(),
                error: Some(format!("cannot start command: {}", e)),
                exit_code: None,
            }
        }
    };

    let deadline = started + Duration::from_secs(claim.timeout_secs + 5);
    let mut timed_out = false;
    let mut exit_code: Option<i32> = None;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                return RunResult {
                    index,
                    passed: 0,
                    total: claim.tasks,
                    duration_ms: started.elapsed().as_millis(),
                    tasks: Vec::new(),
                    error: Some(format!("wait failed: {}", e)),
                    exit_code: None,
                }
            }
        }
    }

    let (tasks, parse_err) = match parse_results(&results_path) {
        Ok(t) => (t, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let passed = tasks.iter().filter(|(_, p)| *p).count();
    let error = if timed_out {
        Some(format!("timed out after {}s", claim.timeout_secs))
    } else {
        parse_err
    };
    RunResult {
        index,
        passed,
        total: if tasks.is_empty() { claim.tasks } else { tasks.len() },
        duration_ms: started.elapsed().as_millis(),
        tasks,
        error,
        exit_code,
    }
}

fn parse_results(path: &Path) -> Result<Vec<(String, bool)>, String> {
    let f = fs::File::open(path).map_err(|e| format!("no results file at {}: {}", path.display(), e))?;
    let reader = io::BufReader::new(f);
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for line in reader.lines() {
        let line = line.map_err(|e| format!("read error: {}", e))?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(line).map_err(|e| format!("bad results line: {}", e))?;
        let task = v.get("task").and_then(Value::as_str).filter(|s| !s.trim().is_empty())
            .ok_or("result row needs a nonempty task ID")?.to_string();
        let pass = v.get("pass").and_then(Value::as_bool)
            .ok_or("result row needs a boolean pass field")?;
        if !seen.insert(task.clone()) {
            return Err("duplicate task ID in results".into());
        }
        out.push((task, pass));
    }
    if out.is_empty() {
        return Err("results file had no task rows".into());
    }
    Ok(out)
}

fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "target" || name == "report.json" || name == "report.md" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_dir(&from, &to)?;
        } else if ft.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- statistics

struct Stats {
    mean: f64,
    sd: f64,
    se: f64,
    ci_low: f64,
    ci_high: f64,
    noise_band: f64,
    pooled: f64,
    wilson_low: f64,
    wilson_high: f64,
    unstable: usize,
}

fn wilson(p: f64, n: f64) -> (f64, f64) {
    if n <= 0.0 {
        return (0.0, 1.0);
    }
    let z = 1.96;
    let denom = 1.0 + z * z / n;
    let centre = (p + z * z / (2.0 * n)) / denom;
    let half = (z / denom) * ((p * (1.0 - p) / n) + z * z / (4.0 * n * n)).sqrt();
    ((centre - half).max(0.0), (centre + half).min(1.0))
}

fn compute_stats(runs: &[RunResult]) -> Stats {
    let counts: Vec<f64> = runs.iter().map(|r| r.passed as f64).collect();
    let n = counts.len() as f64;
    let mean = counts.iter().sum::<f64>() / n;
    let var = if counts.len() > 1 {
        counts.iter().map(|c| (c - mean).powi(2)).sum::<f64>() / (n - 1.0)
    } else {
        0.0
    };
    let sd = var.sqrt();
    let se = if n > 0.0 { sd / n.sqrt() } else { 0.0 };

    // per-task stability across runs
    let mut per_task: BTreeMap<String, Vec<bool>> = BTreeMap::new();
    for r in runs {
        for (t, p) in &r.tasks {
            per_task.entry(t.clone()).or_default().push(*p);
        }
    }
    let unstable = per_task
        .values()
        .filter(|v| v.iter().any(|x| *x) && v.iter().any(|x| !*x))
        .count();

    let total_tasks: usize = runs.iter().map(|r| r.total).sum();
    let total_pass: usize = runs.iter().map(|r| r.passed).sum();
    let pooled = if total_tasks > 0 { total_pass as f64 / total_tasks as f64 } else { 0.0 };
    let (wl, wh) = wilson(pooled, total_tasks as f64);

    Stats {
        mean,
        sd,
        se,
        ci_low: (mean - 1.96 * se).max(0.0),
        ci_high: mean + 1.96 * se,
        noise_band: 1.96 * sd,
        pooled,
        wilson_low: wl,
        wilson_high: wh,
        unstable,
    }
}

fn verdict(claim: &Claim, runs: &[RunResult], s: &Stats) -> (String, String) {
    let failed: Vec<&RunResult> = runs.iter().filter(|r| r.error.is_some()).collect();
    if !failed.is_empty() {
        let codes: Vec<String> = failed
            .iter()
            .map(|r| match r.exit_code {
                Some(c) => format!("exit {}", c),
                None => "no exit status".to_string(),
            })
            .collect();
        let nonzero = failed
            .iter()
            .filter(|r| matches!(r.exit_code, Some(c) if c != 0))
            .count();
        let reason = if nonzero == failed.len() {
            format!(
                "{} of {} runs exited non-zero ({}) and wrote no results: the command is broken, not underpowered",
                failed.len(),
                runs.len(),
                codes.join(", ")
            )
        } else {
            format!(
                "{} of {} runs produced no results ({}): the command ran but did not report tasks",
                failed.len(),
                runs.len(),
                codes.join(", ")
            )
        };
        return ("underpowered".into(), reason);
    }
    if runs.len() < MIN_REPEATS {
        return (
            "underpowered".into(),
            format!("{} repeats is below the minimum of {}", runs.len(), MIN_REPEATS),
        );
    }
    if claim.tasks < MIN_TASKS {
        return (
            "underpowered".into(),
            format!("{} tasks is below the minimum of {}", claim.tasks, MIN_TASKS),
        );
    }
    let claimed = claim.claimed;
    if s.sd == 0.0 && (claimed - s.mean).abs() < 1e-9 {
        return (
            "reproduced".into(),
            format!(
                "all {} runs produced the same count, {:.0} of {}",
                runs.len(),
                s.mean,
                claim.tasks
            ),
        );
    }
    if claimed < s.ci_low - 1e-9 || claimed > s.ci_high + 1e-9 {
        return (
            "not-reproduced".into(),
            format!(
                "claimed {:.2} sits outside the rerun interval {:.2} to {:.2}",
                claimed, s.ci_low, s.ci_high
            ),
        );
    }
    (
        "reproduced".into(),
        format!(
            "claimed {:.2} sits inside the rerun interval {:.2} to {:.2}",
            claimed, s.ci_low, s.ci_high
        ),
    )
}

// ---------------------------------------------------------------- report

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

struct Outcome {
    code: i32,
    report: Value,
    markdown: String,
}

fn validate_runs(claim: &Claim, runs: &[RunResult]) -> Result<(), String> {
    let mut expected: Option<BTreeSet<&str>> = None;
    for run in runs {
        let n = run.index + 1;
        if let Some(err) = &run.error {
            return Err(format!("run {} failed: {}", n, err));
        }
        if run.exit_code != Some(0) {
            return Err(format!("run {} did not exit successfully: {:?}", n, run.exit_code));
        }
        if run.total != claim.tasks {
            return Err(format!("run {} reported {} tasks; claim declares {}", n, run.total, claim.tasks));
        }
        let ids = run.tasks.iter().map(|(id, _)| id.as_str()).collect();
        if let Some(set) = &expected {
            if *set != ids {
                return Err(format!("run {} reported a different set of task IDs", n));
            }
        } else {
            expected = Some(ids);
        }
    }
    Ok(())
}

fn run_check(bundle: &Path, repeats_override: Option<usize>, quiet: bool) -> Result<Outcome, String> {
    let mut claim = read_claim(bundle)?;
    if let Some(r) = repeats_override {
        claim.repeats = r;
    }
    if claim.repeats == 0 {
        return Err("repeats must be positive".into());
    }
    let hash = bundle_hash(bundle)?;
    let work = env::temp_dir().join(format!("twice-{}-{}", std::process::id(), now_unix()));
    fs::create_dir_all(&work).map_err(|e| format!("cannot create work dir: {}", e))?;

    let mut runs = Vec::new();
    for i in 0..claim.repeats {
        if !quiet {
            eprintln!("twice: run {}/{}", i + 1, claim.repeats);
        }
        runs.push(run_once(&claim, bundle, &work, i));
    }

    if let Err(err) = validate_runs(&claim, &runs) {
        let _ = fs::remove_dir_all(&work);
        return Err(err);
    }
    let stats = compute_stats(&runs);
    let (v, reason) = verdict(&claim, &runs, &stats);

    let tasks_json: Vec<Value> = {
        let mut per_task: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for r in &runs {
            for (t, p) in &r.tasks {
                per_task.entry(t.clone()).or_default().push(json!(p));
            }
        }
        per_task
            .into_iter()
            .map(|(t, v)| json!({"task": t, "runs": v}))
            .collect()
    };

    let runs_json: Vec<Value> = runs
        .iter()
        .map(|r| {
            json!({
                "index": r.index,
                "passed": r.passed,
                "total": r.total,
                "duration_ms": r.duration_ms,
                "exit": r.exit_code,
                "error": r.error,
            })
        })
        .collect();

    let mut report = json!({
        "schema": SCHEMA,
        "tool": format!("twice/{}", VERSION),
        "bundle": claim.name,
        "bundle_hash": hash,
        "claim": {
            "claimed": claim.claimed,
            "tasks": claim.tasks,
            "repeats": claim.repeats,
            "command": claim.command,
        },
        "runs": runs_json,
        "tasks": tasks_json,
        "stats": {
            "mean": stats.mean,
            "sd": stats.sd,
            "se": stats.se,
            "ci_low": stats.ci_low,
            "ci_high": stats.ci_high,
            "noise_band": stats.noise_band,
            "pooled": stats.pooled,
            "wilson_low": stats.wilson_low,
            "wilson_high": stats.wilson_high,
            "unstable_tasks": stats.unstable,
        },
        "verdict": v,
        "verdict_reason": reason,
        "generated_at_unix": now_unix(),
    });

    // content hash over everything except the timestamp, the durations and the hash itself
    let mut canon = report.clone();
    if let Some(o) = canon.as_object_mut() {
        o.remove("generated_at_unix");
        if let Some(rs) = o.get_mut("runs").and_then(Value::as_array_mut) {
            for r in rs {
                if let Some(ro) = r.as_object_mut() {
                    ro.remove("duration_ms");
                }
            }
        }
    }
    let canon_str = serde_json::to_string(&canon).unwrap_or_default();
    let content_hash = format!("fnv1a64:{:016x}", fnv1a(canon_str.as_bytes()));
    if let Some(o) = report.as_object_mut() {
        o.insert("report_hash".into(), json!(content_hash));
    }

    let md = render_markdown(&claim, &runs, &stats, &v, &reason, &content_hash);
    let _ = fs::write(bundle.join("report.json"), serde_json::to_string_pretty(&report).unwrap_or_default());
    let _ = fs::write(bundle.join("report.md"), &md);
    let _ = fs::remove_dir_all(&work);

    let code = match v.as_str() {
        "reproduced" => 0,
        "not-reproduced" => 1,
        _ => 2,
    };
    Ok(Outcome { code, report, markdown: md })
}

fn render_markdown(
    claim: &Claim,
    runs: &[RunResult],
    s: &Stats,
    verdict: &str,
    reason: &str,
    hash: &str,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("# twice: {}\n\n", claim.name));
    out.push_str(&format!("**Verdict: {}.** {}\n\n", verdict, reason));
    out.push_str("| | |\n|---|---|\n");
    out.push_str(&format!("| claimed | {} of {} |\n", claim.claimed, claim.tasks));
    out.push_str(&format!(
        "| rerun mean | {:.2} of {} (sd {:.2}, n = {}) |\n",
        s.mean, claim.tasks, s.sd, runs.len()
    ));
    out.push_str(&format!(
        "| rerun interval | {:.2} to {:.2} (95%) |\n",
        s.ci_low, s.ci_high
    ));
    out.push_str(&format!(
        "| single-run noise | +/- {:.2} |\n",
        s.noise_band
    ));
    out.push_str(&format!("| unstable tasks | {} of {} |\n", s.unstable, claim.tasks));
    out.push_str(&format!(
        "| pooled | {:.3} (Wilson {:.3} to {:.3}) |\n",
        s.pooled, s.wilson_low, s.wilson_high
    ));
    out.push_str(&format!("| report hash | {} |\n\n", hash));
    out.push_str("| run | passed | exit | duration | error |\n|---|---|---|---|---|\n");
    for r in runs {
        out.push_str(&format!(
            "| {} | {}/{} | {} | {:.1}s | {} |\n",
            r.index,
            r.passed,
            r.total,
            r.exit_code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
            r.duration_ms as f64 / 1000.0,
            r.error.clone().unwrap_or_else(|| "-".into())
        ));
    }
    out
}

fn cmd_check(args: &[String]) -> i32 {
    let mut bundle: Option<PathBuf> = None;
    let mut repeats: Option<usize> = None;
    let mut quiet = false;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--repeats" => {
                i += 1;
                repeats = args.get(i).and_then(|s| s.parse().ok());
                if repeats.is_none() {
                    eprintln!("twice: --repeats needs a number");
                    return 3;
                }
            }
            "--quiet" => quiet = true,
            "--json" => json_out = true,
            other => bundle = Some(PathBuf::from(other)),
        }
        i += 1;
    }
    let bundle = match bundle {
        Some(b) => b,
        None => {
            eprintln!("twice: check needs a bundle directory");
            return 3;
        }
    };
    match run_check(&bundle, repeats, quiet) {
        Ok(o) => {
            if json_out {
                println!("{}", serde_json::to_string_pretty(&o.report).unwrap_or_default());
            } else {
                println!("{}", o.markdown);
            }
            o.code
        }
        Err(e) => {
            eprintln!("twice: {}", e);
            3
        }
    }
}

fn cmd_verify(args: &[String]) -> i32 {
    let path = match args.first() {
        Some(p) => PathBuf::from(p),
        None => {
            eprintln!("twice: verify needs a report.json");
            return 3;
        }
    };
    let raw = match fs::read_to_string(&path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("twice: cannot read {}: {}", path.display(), e);
            return 3;
        }
    };
    let v: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("twice: {} is not valid JSON: {}", path.display(), e);
            return 3;
        }
    };

    // rebuild run results from the recorded per-task matrix
    let repeats = v.get("claim").and_then(|c| c.get("repeats")).and_then(Value::as_u64).unwrap_or(0) as usize;
    let mut per_run: Vec<Vec<(String, bool)>> = vec![Vec::new(); repeats];
    if let Some(tasks) = v.get("tasks").and_then(Value::as_array) {
        for t in tasks {
            let name = t.get("task").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(rs) = t.get("runs").and_then(Value::as_array) {
                for (i, r) in rs.iter().enumerate() {
                    if i < repeats {
                        per_run[i].push((name.clone(), r.as_bool().unwrap_or(false)));
                    }
                }
            }
        }
    }
    let exits: Vec<Option<i32>> = v
        .get("runs")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| r.get("exit").and_then(Value::as_i64).map(|x| x as i32))
                .collect()
        })
        .unwrap_or_default();
    let runs: Vec<RunResult> = per_run
        .into_iter()
        .enumerate()
        .map(|(i, tasks)| {
            let passed = tasks.iter().filter(|(_, p)| *p).count();
            let empty = tasks.is_empty();
            RunResult {
                index: i,
                passed,
                total: tasks.len(),
                duration_ms: 0,
                tasks,
                error: if empty { Some("no results recorded".to_string()) } else { None },
                exit_code: exits.get(i).copied().flatten(),
            }
        })
        .collect();

    let claim = Claim {
        name: v.get("bundle").and_then(Value::as_str).unwrap_or("unnamed").into(),
        command: String::new(),
        tasks: v.get("claim").and_then(|c| c.get("tasks")).and_then(Value::as_u64).unwrap_or(0) as usize,
        claimed: v.get("claim").and_then(|c| c.get("claimed")).and_then(Value::as_f64).unwrap_or(0.0),
        repeats,
        timeout_secs: 0,
        memory_mb: 0,
    };
    let s = compute_stats(&runs);
    let (verdict, reason) = verdict(&claim, &runs, &s);
    let recorded = v.get("verdict").and_then(Value::as_str).unwrap_or("");

    // recompute the content hash over everything the report claims
    let mut canon = v.clone();
    if let Some(o) = canon.as_object_mut() {
        o.remove("generated_at_unix");
        o.remove("report_hash");
        if let Some(rs) = o.get_mut("runs").and_then(Value::as_array_mut) {
            for r in rs {
                if let Some(ro) = r.as_object_mut() {
                    ro.remove("duration_ms");
                }
            }
        }
    }
    let recomputed = format!(
        "fnv1a64:{:016x}",
        fnv1a(serde_json::to_string(&canon).unwrap_or_default().as_bytes())
    );
    let recorded_hash = v.get("report_hash").and_then(Value::as_str).unwrap_or("");

    println!("recorded verdict: {}", recorded);
    println!("recomputed verdict: {} ({})", verdict, reason);
    println!("recorded hash:   {}", recorded_hash);
    println!("recomputed hash: {}", recomputed);

    let verdict_ok = recorded == verdict;
    let hash_ok = recorded_hash == recomputed;
    if verdict_ok {
        println!("MATCH: the report's data supports its verdict");
    } else {
        println!("MISMATCH: the report says one thing and its data says another");
    }
    if hash_ok {
        println!("MATCH: the report's contents match its hash");
    } else {
        println!("MISMATCH: the report's contents were changed after it was written");
    }
    if verdict_ok && hash_ok {
        0
    } else {
        1
    }
}

// ---------------------------------------------------------------- MCP

fn cmd_mcp() -> i32 {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let response = match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "twice", "version": VERSION}
                }
            })),
            "notifications/initialized" => None,
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": [{
                    "name": "twice_check",
                    "description": "Re-run an agent-eval claim bundle N times and report whether the claimed number survives the reruns.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "bundle": {"type": "string", "description": "Path to the bundle directory containing claim.json"},
                            "repeats": {"type": "integer", "description": "Override the repeat count"}
                        },
                        "required": ["bundle"]
                    }
                }]}
            })),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(Value::Null);
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                if name != "twice_check" {
                    Some(json!({"jsonrpc": "2.0", "id": id,
                        "error": {"code": -32601, "message": format!("unknown tool: {}", name)}}))
                } else {
                    let args = params.get("arguments").cloned().unwrap_or(Value::Null);
                    let bundle = args.get("bundle").and_then(Value::as_str).unwrap_or("");
                    let repeats = args.get("repeats").and_then(Value::as_u64).map(|r| r as usize);
                    match run_check(Path::new(bundle), repeats, true) {
                        Ok(o) => Some(json!({"jsonrpc": "2.0", "id": id,
                            "result": {"content": [{"type": "text", "text": o.markdown}], "isError": o.code != 0}})),
                        Err(e) => Some(json!({"jsonrpc": "2.0", "id": id,
                            "result": {"content": [{"type": "text", "text": format!("error: {}", e)}], "isError": true}})),
                    }
                }
            }
            _ => Some(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": format!("unknown method: {}", method)}})),
        };
        if let Some(r) = response {
            let _ = writeln!(stdout, "{}", serde_json::to_string(&r).unwrap_or_default());
            let _ = stdout.flush();
        }
    }
    0
}
