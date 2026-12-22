# twice

`twice` reruns an evaluation command and checks whether its published task-pass count agrees with the reruns. It is for maintainers and reviewers who already have a runnable evaluation. The useful difference from rerunning by hand is the claim bundle: one command records the count, the spread across runs, and which task IDs changed verdict, then returns an exit code CI can use.

## Try it locally

On Linux, install Rust stable, `prlimit` (util-linux), and Python 3. The checker itself does not call models or need API keys. The examples use Python and work offline after the Rust dependencies have downloaded.

```sh
cargo build --locked
./target/debug/twice check examples/stable
./target/debug/twice check examples/flaky       # exit 1: the claim falls outside the interval
./target/debug/twice check examples/underpowered # exit 2: too few repeats
./target/debug/twice verify examples/stable/report.json
cargo test --locked
```

The [offline benchmark](BENCHMARK.md) records the three included synthetic cases and how to reproduce the evidence. They test the checker, not real-world model reliability.

## Bring a claim

Put `claim.json` and the files its command needs in one directory. Each run gets a fresh copy and writes one JSON line per task to `$TWICE_RESULTS`:

```json
{"task":"t01","pass":true}
```

Give the same task IDs in every run. Read [the bundle and report spec](SPEC.md) for limits, output and exit codes. `twice check <bundle> --json` prints a machine-readable report. `twice verify <report.json>` checks consistency between a saved report's outcomes, verdict, and checksum. It cannot authenticate who wrote it or prove the underlying evaluation ran.

## What it does not do

- It checks a task-pass count, not whether the task set, model, evaluator or study design is good.
- The interval is a normal approximation over run means, not proof of agreement. A small rerun set can miss real variation; independent runs and a fixed task set matter. The examples do not establish performance or scale on large evaluations.
- **A claim bundle is executable code.** Run trusted bundles only. Temporary directories, a scrubbed environment and Linux resource limits are not a security sandbox. The checker does not block network or filesystem access.

[Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [MIT license](LICENSE)
